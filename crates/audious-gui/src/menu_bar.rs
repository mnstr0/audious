//! The menu row at the top of the window: File, Playlist, Output, View, Help, About
//! (Audacious-style).
//!
//! It behaves like a desktop menu bar:
//! - Clicking a menu title opens that menu; clicking it again (or Esc, or clicking elsewhere)
//!   closes it.
//! - While a menu is open, moving the mouse over another title switches to that menu. Before
//!   any menu has been clicked open, hovering does nothing.
//!
//! An entry runs an existing action (the same ones the keyboard and command palette use).
//! Entries for features that don't exist yet are greyed out and run the do-nothing
//! `Placeholder` action.

use crate::ui::button::Button;
use crate::ui::h_flex;
use crate::ui::menu::PopupMenu;
use gpui::{
	AnyElement, App, Context, Corner, DismissEvent, Entity, FocusHandle, Focusable,
	InteractiveElement, IntoElement, MouseButton, ParentElement, Render,
	StatefulInteractiveElement, Styled, Subscription, Window, anchored, deferred, div,
	prelude::FluentBuilder, px,
};

use crate::actions::*;
use crate::layout::LayoutClass;
use crate::state::AppState;
use crate::workspace::current_layout;
use audious_library::settings::Repeat;

/// The six menus, in the order they appear.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
	File,
	Playlist,
	Output,
	View,
	Help,
	About,
}

impl MenuKind {
	const ALL: [MenuKind; 6] = [
		MenuKind::File,
		MenuKind::Playlist,
		MenuKind::Output,
		MenuKind::View,
		MenuKind::Help,
		MenuKind::About,
	];

	fn label(self) -> &'static str {
		match self {
			MenuKind::File => "File",
			MenuKind::Playlist => "Playlist",
			MenuKind::Output => "Output",
			MenuKind::View => "View",
			MenuKind::About => "About",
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
}

impl MenuBar {
	pub fn new(state: Entity<AppState>, action_target: FocusHandle) -> Self {
		Self {
			state,
			action_target,
			open: None,
		}
	}

	fn open_kind(&self) -> Option<MenuKind> {
		self.open.as_ref().map(|open| open.kind)
	}

	/// A menu title was clicked: open that menu, or close it if it was already open.
	fn toggle(&mut self, kind: MenuKind, window: &mut Window, cx: &mut Context<Self>) {
		if self.open_kind() == Some(kind) {
			self.close(window, cx);
		} else {
			self.show(kind, window, cx);
		}
	}

	/// The mouse moved onto a menu title. Only switches menus if one is already open.
	fn hover(&mut self, kind: MenuKind, window: &mut Window, cx: &mut Context<Self>) {
		if self.open.is_some() && self.open_kind() != Some(kind) {
			self.show(kind, window, cx);
		}
	}

	/// Opens `kind`, replacing any open menu. The entries are built fresh each time, so check
	/// marks (Shuffle, panels, ...) always show the current state.
	fn show(&mut self, kind: MenuKind, window: &mut Window, cx: &mut Context<Self>) {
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
		popup.focus_handle(cx).focus(window);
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
			window.focus(&self.action_target);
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
						.anchor(Corner::TopLeft)
						.snap_to_window_with_margin(px(8.))
						.child(div().occlude().top_1().child(open.popup.clone())),
				))
			})
			.into_any_element()
	}
}

impl Render for MenuBar {
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		h_flex()
			.gap_0p5()
			.children(MenuKind::ALL.map(|kind| self.render_menu(kind, cx)))
	}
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
		MenuKind::Playlist => playlist_menu(menu),
		MenuKind::Output => output_menu(menu, state, cx),
		MenuKind::View => view_menu(menu, state, window, cx),
		MenuKind::About => about_menu(menu),
		MenuKind::Help => help_menu(menu),
	}
}

/// Adds a greyed-out entry for a feature that isn't built yet.
fn placeholder(menu: PopupMenu, label: &'static str) -> PopupMenu {
	menu.menu_with_disabled(label, Box::new(Placeholder), true)
}

fn file_menu(menu: PopupMenu) -> PopupMenu {
	let menu = menu.menu("Open Files…", Box::new(OpenFiles));
	let menu = placeholder(menu, "Open URL…");
	let menu = placeholder(menu, "Import Playlist…");
	let menu = placeholder(menu, "Export Playlist…");
	menu.separator()
		.menu("Settings…", Box::new(OpenSettings))
		.separator()
		.menu("Quit", Box::new(Quit))
}

fn playlist_menu(menu: PopupMenu) -> PopupMenu {
	let menu = menu
		.menu("New Playlist", Box::new(NewPlaylist))
		.menu("Rename Playlist…", Box::new(RenamePlaylist))
		.menu("Close Playlist", Box::new(ClosePlaylist))
		.menu("Reopen Closed Playlist", Box::new(ReopenClosedPlaylist))
		.separator()
		.menu("Next Playlist", Box::new(NextPlaylist))
		.menu("Previous Playlist", Box::new(PreviousPlaylist))
		.menu("Find Playlist…", Box::new(FindPlaylist))
		.separator()
		.menu("Scroll to Playing Track", Box::new(ScrollToPlaying))
		.menu("Find Track…", Box::new(FindTrack))
		.menu("Remove Selected Tracks", Box::new(RemoveSelected))
		.separator();
	let menu = placeholder(menu, "Sort By…");
	let menu = placeholder(menu, "Remove Duplicates");
	menu.separator()
		.menu("Rescan Library", Box::new(RescanLibrary))
}

fn output_menu(menu: PopupMenu, state: &Entity<AppState>, cx: &App) -> PopupMenu {
	let exclusive_on = state.read(cx).exclusive.is_some();
	menu.menu("Volume Up", Box::new(VolumeUp))
		.menu("Volume Down", Box::new(VolumeDown))
		.menu("Mute", Box::new(ToggleMute))
		.separator()
		.menu_with_check(
			"Exclusive (Bit-Perfect) Output",
			exclusive_on,
			Box::new(ToggleExclusive),
		)
		.menu("Choose Exclusive Device…", Box::new(ChooseExclusiveCard))
		.separator()
		.menu("Equalizer…", Box::new(OpenEqualizer))
		.menu("ReplayGain…", Box::new(OpenReplayGain))
		.menu("Effects…", Box::new(OpenEffects))
}

/// The View menu. "Now Playing at Bottom" only appears in portrait windows, the only layout
/// where the now-playing strip can move.
fn view_menu(menu: PopupMenu, state: &Entity<AppState>, window: &Window, cx: &App) -> PopupMenu {
	let s = &state.read(cx).settings;
	let portrait = current_layout(window) == LayoutClass::Portrait;
	menu.menu_with_check(
		"Library Panel",
		s.left_dock.visible,
		Box::new(ToggleLibrary),
	)
	.menu_with_check(
		"Now Playing Panel",
		s.right_dock.visible,
		Box::new(ToggleNowPlaying),
	)
	.when(portrait, |menu| {
		menu.menu_with_check(
			"Now Playing at Bottom",
			s.now_playing_at_bottom,
			Box::new(ToggleNowPlayingPosition),
		)
	})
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
	.separator()
	.menu_with_check("Shuffle", s.shuffle, Box::new(ToggleShuffle))
	.menu(repeat_label(s.repeat), Box::new(CycleRepeat))
	.separator()
	.menu("Select Theme…", Box::new(SelectTheme))
	.menu("Command Palette…", Box::new(CommandPalette))
}

fn about_menu(menu: PopupMenu) -> PopupMenu {
	menu.menu("About Audious…", Box::new(OpenAbout))
}

fn help_menu(menu: PopupMenu) -> PopupMenu {
	menu.menu("View Keybinds…", Box::new(OpenKeybinds))
}

/// The Repeat entry shows the current mode, e.g. "Repeat: Playlist".
fn repeat_label(repeat: Repeat) -> &'static str {
	match repeat {
		Repeat::Off => "Repeat: Off",
		Repeat::All => "Repeat: Playlist",
		Repeat::One => "Repeat: Track",
	}
}
