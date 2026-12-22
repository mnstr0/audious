//! The menu row at the top of the window: File, Playlist, Output, View, Help
//! (Audacious-style).
//!
//! It behaves like a desktop menu bar:
//! - Clicking a menu title opens that menu; clicking it again (or Esc, or clicking elsewhere)
//!   closes it.
//! - While a menu is open, moving the mouse over another title switches to that menu. Before
//!   any menu has been clicked open, hovering does nothing.
//! - From the keyboard, F10 or Alt+F opens the first menu (the workspace handles those keys
//!   and calls [`MenuBar::toggle_from_keyboard`]). While a menu is open, A/D or ←/→ switch
//!   to the menu on the left or right, and the menu's own keys (W/S, F, Enter, Esc) work.
//!
//! An entry runs an existing action (the same ones the keyboard and command palette use).

use std::cell::Cell;
use std::rc::Rc;

use crate::ui::button::Button;
use crate::ui::h_flex;
use crate::ui::keys::bind;
use crate::ui::menu::PopupMenu;
use gpui::{
	Anchor, AnyElement, App, Context, DismissEvent, Entity, FocusHandle, Focusable,
	InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Render,
	StatefulInteractiveElement, Styled, Subscription, Window, actions, anchored, canvas, deferred,
	div, prelude::FluentBuilder, px,
};

use crate::actions::*;
use crate::sound_server::exclusive_output_supported;
use crate::state::{AppState, rescan_blocked};
use audious_library::settings::{LeftPanel, Repeat};

actions!(audious_menu_bar, [PreviousMenu, NextMenu]);

/// The key context of the menu bar. An open menu sits inside it, so these keys reach the bar
/// while the menu has the keyboard.
const MENU_BAR_CONTEXT: &str = "AudiousMenuBar";

/// Binds A/D and ←/→ to switch to the neighbouring menu while one is open. Call once at
/// startup.
pub fn init(cx: &mut App) {
	let context = Some(MENU_BAR_CONTEXT);
	cx.bind_keys([
		bind("a", PreviousMenu, context),
		bind("left", PreviousMenu, context),
		bind("d", NextMenu, context),
		bind("right", NextMenu, context),
	]);
}

/// The five menus, in the order they appear.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
	File,
	Playlist,
	Output,
	View,
	Help,
}

impl MenuKind {
	const ALL: [MenuKind; 5] = [
		MenuKind::File,
		MenuKind::Playlist,
		MenuKind::Output,
		MenuKind::View,
		MenuKind::Help,
	];

	/// The menu to the right of this one (or to the left, if `!forward`), wrapping round from
	/// the last menu to the first and back.
	fn neighbour(self, forward: bool) -> MenuKind {
		let count = Self::ALL.len();
		let index = Self::ALL.iter().position(|&kind| kind == self).unwrap_or(0);
		let next = if forward {
			(index + 1) % count
		} else {
			(index + count - 1) % count
		};
		Self::ALL[next]
	}

	fn label(self) -> &'static str {
		match self {
			MenuKind::File => "File",
			MenuKind::Playlist => "Playlist",
			MenuKind::Output => "Output",
			MenuKind::View => "View",
			MenuKind::Help => "Help",
		}
	}
}

/// The menu that is currently open, and its popup.
struct OpenMenu {
	kind: MenuKind,
	popup: Entity<PopupMenu>,
	/// Keeps listening for the popup closing itself. Dropping it stops listening.
	_dismiss: Subscription,
}

/// The menu bar. It lives as long as the window and remembers which menu is open.
pub struct MenuBar {
	state: Entity<AppState>,
	/// Receives the menus' actions (the playlist), so they reach the workspace's handlers.
	action_target: FocusHandle,
	open: Option<OpenMenu>,
	/// How wide the menu titles are together, measured as they are drawn. `Rc<Cell<_>>` lets
	/// the title bar read the same value.
	width: Rc<Cell<Pixels>>,
}

impl MenuBar {
	pub fn new(state: Entity<AppState>, action_target: FocusHandle) -> Self {
		Self {
			state,
			action_target,
			open: None,
			width: Rc::default(),
		}
	}

	/// A shared handle to how wide the menu titles are together, for the title bar.
	pub fn width(&self) -> Rc<Cell<Pixels>> {
		self.width.clone()
	}

	fn open_kind(&self) -> Option<MenuKind> {
		self.open.as_ref().map(|open| open.kind)
	}

	/// Whether a menu is open.
	pub fn is_open(&self) -> bool {
		self.open.is_some()
	}

	/// F10 / Alt+F: open the first menu with its first entry highlighted, or close the open
	/// menu.
	pub fn toggle_from_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.is_open() {
			self.close(window, cx);
		} else {
			self.show(MenuKind::File, true, window, cx);
		}
	}

	/// A/D or ←/→ while a menu is open: open the menu beside it instead.
	fn step_menu(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
		if let Some(kind) = self.open_kind() {
			self.show(kind.neighbour(forward), true, window, cx);
		}
	}

	/// A menu title was clicked: open that menu, or close it if it was already open.
	fn toggle(&mut self, kind: MenuKind, window: &mut Window, cx: &mut Context<Self>) {
		if self.open_kind() == Some(kind) {
			self.close(window, cx);
		} else {
			self.show(kind, false, window, cx);
		}
	}

	/// The mouse moved onto a menu title. Only switches menus if one is already open.
	fn hover(&mut self, kind: MenuKind, window: &mut Window, cx: &mut Context<Self>) {
		if self.open.is_some() && self.open_kind() != Some(kind) {
			self.show(kind, false, window, cx);
		}
	}

	/// Opens `kind`, replacing any open menu. The entries are built fresh each time, so check
	/// marks (Shuffle, panels, ...) always show the current state. `from_keyboard` highlights
	/// the first entry, so W/S and F act on the menu straight away.
	fn show(
		&mut self,
		kind: MenuKind,
		from_keyboard: bool,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let state = self.state.clone();
		let target = self.action_target.clone();
		let popup = PopupMenu::build(window, cx, move |menu, window, cx| {
			let menu = menu.action_context(target.clone());
			build_menu(kind, menu, &state, window, cx)
		});
		// The popup closes itself (Esc, an entry clicked, a click elsewhere): forget it.
		let dismiss = cx.subscribe_in(
			&popup,
			window,
			|this, popup, _: &DismissEvent, window, cx| {
				// Ignore a popup that was already replaced by another menu.
				if this.open.as_ref().is_some_and(|open| &open.popup == popup) {
					this.close(window, cx);
				}
			},
		);
		if from_keyboard {
			popup.update(cx, |menu, _| menu.select_first());
		}
		popup.focus_handle(cx).focus(window, cx);
		self.open = Some(OpenMenu {
			kind,
			popup,
			_dismiss: dismiss,
		});
		cx.notify();
	}

	fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.open = None;
		// After switching menus, the popup that would get focus back is gone. Give it to the
		// playlist so keyboard shortcuts keep working. (If an entry opened something that took
		// focus, such as the command palette, leave it there.)
		if window.focused(cx).is_none() {
			window.focus(&self.action_target, cx);
		}
		cx.notify();
	}

	/// One menu title, plus its popup when it's the open one.
	fn render_menu(&self, kind: MenuKind, cx: &mut Context<Self>) -> AnyElement {
		let is_open = self.open_kind() == Some(kind);
		div()
			.id(kind.label())
			.child(
				Button::new("menu-title")
					.label(kind.label())
					.ghost()
					.xsmall()
					.selected(is_open)
					.on_mouse_down(
						MouseButton::Left,
						cx.listener(move |this, _, window, cx| {
							// Don't let the click start dragging the window.
							window.prevent_default();
							cx.stop_propagation();
							this.toggle(kind, window, cx);
						}),
					),
			)
			.on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
				if *hovered {
					this.hover(kind, window, cx);
				}
			}))
			.when_some(self.open.as_ref().filter(|_| is_open), |d, open| {
				// Drawn on top of everything, just below the title.
				d.child(deferred(
					anchored()
						.anchor(Anchor::TopLeft)
						.snap_to_window_with_margin(px(8.))
						.child(div().occlude().top_1().child(open.popup.clone())),
				))
			})
			.into_any_element()
	}
}

impl Render for MenuBar {
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		// Full height, so the titles are centred in the title bar. The workspace draws this view
		// cached, and a cached view's content is laid out in a box of the cached size.
		h_flex()
			.h_full()
			.key_context(MENU_BAR_CONTEXT)
			.on_action(
				cx.listener(|this, _: &PreviousMenu, window, cx| this.step_menu(false, window, cx)),
			)
			.on_action(
				cx.listener(|this, _: &NextMenu, window, cx| this.step_menu(true, window, cx)),
			)
			.child(
				// Never squeezed, so that it measures what the titles need.
				h_flex()
					.relative()
					.flex_none()
					.gap_0p5()
					.children(MenuKind::ALL.map(|kind| self.render_menu(kind, cx)))
					.child(measure_width(self.width.clone())),
			)
	}
}

/// An invisible layer that keeps `width` at the width of the element it is in. When that has
/// changed, the window is drawn again, for whoever arranges things by it.
fn measure_width(width: Rc<Cell<Pixels>>) -> impl IntoElement {
	canvas(
		move |bounds, window, cx| {
			if width.replace(bounds.size.width) != bounds.size.width {
				// Not from inside the drawing itself, where it would be ignored.
				window.defer(cx, |window, _| window.refresh());
			}
		},
		|_, _, _, _| {},
	)
	.absolute()
	.inset_0()
}

/// Fills `menu` with the entries of `kind`.
fn build_menu(
	kind: MenuKind,
	menu: PopupMenu,
	state: &Entity<AppState>,
	window: &Window,
	cx: &App,
) -> PopupMenu {
	match kind {
		MenuKind::File => file_menu(menu),
		MenuKind::Playlist => playlist_menu(menu, state, cx),
		MenuKind::Output => output_menu(menu, state, cx),
		MenuKind::View => view_menu(menu, state, window, cx),
		MenuKind::Help => help_menu(menu),
	}
}

fn file_menu(menu: PopupMenu) -> PopupMenu {
	let menu = menu.menu("Open Files…", Box::new(OpenFiles));
	let menu = menu
		.menu("Import Playlist…", Box::new(ImportPlaylist))
		.menu(
			"Import Audacious Playlists and Library",
			Box::new(ImportFromAudacious),
		);
	let menu = menu
		.menu("Export Playlist…", Box::new(ExportPlaylist))
		.menu("Export All Playlists…", Box::new(ExportAllPlaylists));
	menu.separator()
		.menu("Settings…", Box::new(OpenSettings))
		.separator()
		.menu("Quit", Box::new(Quit))
}

fn playlist_menu(menu: PopupMenu, state: &Entity<AppState>, cx: &App) -> PopupMenu {
	let menu = menu
		.menu("New Playlist", Box::new(NewPlaylist))
		.menu("Rename Playlist…", Box::new(RenamePlaylist))
		.menu("Close Playlist", Box::new(ClosePlaylist))
		.menu("Reopen Closed Playlist", Box::new(ReopenClosedPlaylist))
		.separator()
		.menu("Next Playlist", Box::new(NextPlaylist))
		.menu("Previous Playlist", Box::new(PreviousPlaylist))
		.menu("Find Playlist…", Box::new(FindPlaylist))
		.menu("Move Playlist Left", Box::new(MovePlaylistLeft))
		.menu("Move Playlist Right", Box::new(MovePlaylistRight))
		.separator()
		.menu("Scroll to Playing Track", Box::new(ScrollToPlaying))
		.menu("Find Track…", Box::new(FindTrack))
		.menu("Find Release…", Box::new(FindRelease))
		.menu("Remove Selected Tracks", Box::new(RemoveSelected))
		.menu("Undo", Box::new(UndoRemove))
		.menu("Redo", Box::new(RedoRemove))
		.menu("Copy Selected Tracks", Box::new(CopyTracks))
		.menu("Paste Tracks", Box::new(PasteTracks))
		.menu(
			"Move Selected Tracks to Previous Playlist",
			Box::new(MoveToPreviousPlaylist),
		)
		.menu(
			"Move Selected Tracks to Next Playlist",
			Box::new(MoveToNextPlaylist),
		)
		.separator()
		.menu("Sort…", Box::new(SortMenu))
		.menu("Remove Duplicates", Box::new(RemoveDuplicates));
	// Greyed out while a library or ReplayGain scan runs (see `rescan_blocked`).
	menu.separator().menu_with_disabled(
		"Rescan Library",
		Box::new(RescanLibrary),
		rescan_blocked(state.read(cx)).is_some(),
	)
}

fn output_menu(menu: PopupMenu, state: &Entity<AppState>, cx: &App) -> PopupMenu {
	let exclusive_on = state.read(cx).exclusive.is_some();
	let bit_perfect_on = state.read(cx).settings.bit_perfect_mode();
	menu.menu("Volume Up", Box::new(VolumeUp))
		.menu("Volume Down", Box::new(VolumeDown))
		.menu("Mute", Box::new(ToggleMute))
		.separator()
		.when(exclusive_output_supported(), |menu| {
			menu.menu_with_check(
				"Exclusive (Bit-Perfect) Output",
				exclusive_on,
				Box::new(ToggleExclusive),
			)
			.menu("Choose Exclusive Device…", Box::new(ChooseExclusiveCard))
		})
		.menu_with_check(
			"Bit-Perfect (Effects and ReplayGain Off)",
			bit_perfect_on,
			Box::new(ToggleBitPerfect),
		)
		.separator()
		.menu("Equalizer…", Box::new(OpenEqualizer))
		.menu("ReplayGain…", Box::new(OpenReplayGain))
		.menu("Effects…", Box::new(OpenEffects))
}

/// The View menu.
fn view_menu(menu: PopupMenu, state: &Entity<AppState>, window: &Window, cx: &App) -> PopupMenu {
	let s = &state.read(cx).settings;
	menu.menu_with_check(
		"Library Panel",
		s.left_dock.visible && s.left_panel == LeftPanel::Library,
		Box::new(ToggleLibrary),
	)
	.menu_with_check(
		"Playlists Panel",
		s.left_dock.visible && s.left_panel == LeftPanel::Playlists,
		Box::new(TogglePlaylists),
	)
	.menu_with_check(
		"Now Playing Panel",
		s.right_dock.visible,
		Box::new(ToggleNowPlaying),
	)
	.menu_with_check(
		"Seek Bar at Top",
		s.seek_bar_at_top,
		Box::new(ToggleSeekBarPosition),
	)
	.menu_with_check("Visualizer", s.visualizer, Box::new(ToggleVisualizer))
	// Greyed out while the visualizer is hidden: there is nothing to change.
	.menu_with_disabled(
		"Change Visualizer…",
		Box::new(ChangeVisualizer),
		!s.visualizer,
	)
	.menu_with_check(
		"Limit Visualizer to 60 FPS",
		s.visualizer_60fps,
		Box::new(ToggleVisualizerFpsLimit),
	)
	.separator()
	.menu_with_check(
		"Full Screen",
		window.is_fullscreen(),
		Box::new(ToggleFullScreen),
	)
	.menu(
		"Full-Screen Visualizer",
		Box::new(ToggleVisualizerFullScreen),
	)
	.menu("Miniplayer", Box::new(ToggleMiniPlayer))
	.menu("Lyrics", Box::new(ToggleLyrics))
	.separator()
	.menu_with_check("Shuffle", s.shuffle, Box::new(ToggleShuffle))
	.menu(repeat_label(s.repeat), Box::new(CycleRepeat))
	.separator()
	.menu("Select Theme…", Box::new(SelectTheme))
	.menu("Command Palette…", Box::new(CommandPalette))
}

fn help_menu(menu: PopupMenu) -> PopupMenu {
	menu.menu("View Keybinds…", Box::new(OpenKeybinds))
		.separator()
		.menu("About Audious…", Box::new(OpenAbout))
}

/// The Repeat entry shows the current mode, e.g. "Repeat: Playlist". Also used by the macOS
/// menu bar (`native_menus.rs`).
pub(crate) fn repeat_label(repeat: Repeat) -> &'static str {
	match repeat {
		Repeat::Off => "Repeat: Off",
		Repeat::All => "Repeat: Playlist",
		Repeat::One => "Repeat: Track",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn neighbouring_menus_are_the_ones_beside_it() {
		assert_eq!(MenuKind::File.neighbour(true), MenuKind::Playlist);
		assert_eq!(MenuKind::Output.neighbour(false), MenuKind::Playlist);
	}

	#[test]
	fn neighbouring_menus_wrap_round_the_ends() {
		assert_eq!(MenuKind::Help.neighbour(true), MenuKind::File);
		assert_eq!(MenuKind::File.neighbour(false), MenuKind::Help);
	}
}
