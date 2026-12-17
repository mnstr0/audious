//! Popup menus: the menu bar's menus and drop-down buttons such as the library's sort button.
//!
//! A [`PopupMenu`] is a list of entries. An entry either runs an app *action* (the same named
//! commands the keyboard shortcuts run, e.g. `OpenFiles`) or calls a function. It closes itself
//! (sending a `DismissEvent`) when an entry is picked, on Esc, or on a click outside it.
//!
//! Keyboard: W/S or Up/Down move the highlight (skipping separators and greyed-out entries),
//! Enter, Space or F picks, Esc closes.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
	Action, App, AppContext, Context, Corner, DismissEvent, ElementId, Entity, EventEmitter,
	FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding, Keystroke, ParentElement,
	Render, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
	Subscription, Window, actions, anchored, deferred, div, prelude::FluentBuilder, px, relative,
};

use super::button::Button;
use super::overlay;
use super::{ActiveTheme, Icon, IconName, h_flex, rems_from_px, v_flex};

actions!(audious_menu, [SelectPrevious, SelectNext, Confirm, Dismiss]);

/// The key context that is active while a menu has keyboard focus. Named after the app so it
/// can't clash with another library's "Menu" bindings.
const MENU_CONTEXT: &str = "AudiousMenu";

/// Height of one entry, in pixels.
const ENTRY_HEIGHT: f32 = 26.0;

/// Space between the menu's border and its entries, in pixels.
const MENU_PADDING: f32 = 4.0;

/// Binds the menu keys. Call once at startup.
pub fn init(cx: &mut App) {
	let context = Some(MENU_CONTEXT);
	cx.bind_keys([
		KeyBinding::new("w", SelectPrevious, context),
		KeyBinding::new("up", SelectPrevious, context),
		KeyBinding::new("s", SelectNext, context),
		KeyBinding::new("down", SelectNext, context),
		KeyBinding::new("tab", SelectNext, context),
		KeyBinding::new("shift-tab", SelectPrevious, context),
		KeyBinding::new("enter", Confirm, context),
		KeyBinding::new("space", Confirm, context),
		KeyBinding::new("f", Confirm, context),
		KeyBinding::new("escape", Dismiss, context),
	]);
}

/// What runs when an entry made with [`PopupMenuItem`] is picked.
type ItemHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One line of a menu.
enum Entry {
	Separator,
	Item {
		label: SharedString,
		/// The action to run, for entries made with `menu(...)`.
		action: Option<Box<dyn Action>>,
		/// The function to call, for entries made with [`PopupMenuItem`].
		handler: Option<ItemHandler>,
		/// Whether this entry can show a tick (so the column for it is reserved).
		checkable: bool,
		checked: bool,
		disabled: bool,
	},
}

impl Entry {
	/// Whether the keyboard highlight may land on this entry.
	fn selectable(&self) -> bool {
		matches!(
			self,
			Entry::Item {
				disabled: false,
				..
			}
		)
	}
}

/// A menu entry that calls a function when picked, for menus not driven by actions.
///
/// ```ignore
/// menu.item(PopupMenuItem::new("By name").checked(true).on_click(|window, cx| { ... }))
/// ```
pub struct PopupMenuItem {
	label: SharedString,
	checked: bool,
	handler: Option<ItemHandler>,
}

impl PopupMenuItem {
	/// An entry with this text.
	pub fn new(label: impl Into<SharedString>) -> Self {
		Self {
			label: label.into(),
			checked: false,
			handler: None,
		}
	}

	/// Show a tick before the text.
	pub fn checked(mut self, checked: bool) -> Self {
		self.checked = checked;
		self
	}

	/// Call `handler` when the entry is picked.
	pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		self.handler = Some(Rc::new(handler));
		self
	}
}

/// A popup menu. Create it with [`PopupMenu::build`], which puts it in its own entity.
pub struct PopupMenu {
	entries: Vec<Entry>,
	/// The highlighted entry (from the mouse or the arrow keys).
	selected: Option<usize>,
	focus: FocusHandle,
	/// Where actions are sent, and where keyboard shortcuts are looked up for display.
	action_context: Option<FocusHandle>,
	/// The tallest the menu may get before it scrolls, if limited.
	max_height: Option<gpui::Pixels>,
	/// Scrolls a tall menu so the highlighted entry stays in view.
	scroll: ScrollHandle,
	/// Gets keyboard focus back when the menu closes by Esc or by picking an entry.
	return_focus: Option<FocusHandle>,
}

impl EventEmitter<DismissEvent> for PopupMenu {}

impl Focusable for PopupMenu {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

/// Lets menus be built with `.when(condition, |menu| ...)`.
impl FluentBuilder for PopupMenu {}

impl PopupMenu {
	/// Create a menu in a new entity; `build` adds the entries.
	pub fn build(
		window: &mut Window,
		cx: &mut App,
		build: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
	) -> Entity<Self> {
		cx.new(|cx| {
			let menu = Self {
				entries: Vec::new(),
				selected: None,
				focus: cx.focus_handle(),
				action_context: None,
				max_height: None,
				scroll: ScrollHandle::new(),
				return_focus: None,
			};
			build(menu, window, cx)
		})
	}

	/// Send the entries' actions to `target` (e.g. the playlist), so the handlers registered on
	/// it and its parents receive them.
	pub fn action_context(mut self, target: FocusHandle) -> Self {
		self.action_context = Some(target);
		self
	}

	/// An entry that runs `action`.
	pub fn menu(self, label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
		self.push_action(label, action, None, false)
	}

	/// An entry that runs `action`, with a tick when `checked`.
	pub fn menu_with_check(
		self,
		label: impl Into<SharedString>,
		checked: bool,
		action: Box<dyn Action>,
	) -> Self {
		self.push_action(label, action, Some(checked), false)
	}

	/// An entry that runs `action`, greyed out (and doing nothing) when `disabled`.
	pub fn menu_with_disabled(
		self,
		label: impl Into<SharedString>,
		action: Box<dyn Action>,
		disabled: bool,
	) -> Self {
		self.push_action(label, action, None, disabled)
	}

	fn push_action(
		mut self,
		label: impl Into<SharedString>,
		action: Box<dyn Action>,
		checked: Option<bool>,
		disabled: bool,
	) -> Self {
		self.entries.push(Entry::Item {
			label: label.into(),
			action: Some(action),
			handler: None,
			checkable: checked.is_some(),
			checked: checked.unwrap_or(false),
			disabled,
		});
		self
	}

	/// An entry that calls a function.
	pub fn item(mut self, item: PopupMenuItem) -> Self {
		self.entries.push(Entry::Item {
			label: item.label,
			action: None,
			handler: item.handler,
			checkable: true,
			checked: item.checked,
			disabled: false,
		});
		self
	}

	/// Scroll the entries once the menu reaches `height` (for long lists).
	pub fn max_height(mut self, height: gpui::Pixels) -> Self {
		self.max_height = Some(height);
		self
	}

	/// A thin line between groups of entries.
	pub fn separator(mut self) -> Self {
		self.entries.push(Entry::Separator);
		self
	}

	/// Move the highlight up or down one selectable entry.
	fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
		let selectable: Vec<bool> = self.entries.iter().map(Entry::selectable).collect();
		self.selected = next_selectable(&selectable, self.selected, forward);
		self.scroll_to_selected();
		cx.notify();
	}

	/// Highlight the first entry, so the arrow keys and Enter act on it straight away. Used
	/// when a menu is opened from the keyboard.
	pub fn select_first(&mut self) {
		let selectable: Vec<bool> = self.entries.iter().map(Entry::selectable).collect();
		self.selected = next_selectable(&selectable, None, true);
		self.scroll_to_selected();
	}

	/// Scroll the least that shows the highlighted entry (each entry is one row of the menu).
	fn scroll_to_selected(&self) {
		if let Some(index) = self.selected {
			self.scroll.scroll_to_item(index);
		}
	}

	/// Run entry `index` and close the menu. `by_mouse` says whether it was clicked (as opposed
	/// to picked with Enter), which decides how a dialog it opens starts out.
	fn confirm(
		&mut self,
		index: usize,
		by_mouse: bool,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let Some(Entry::Item {
			action,
			handler,
			disabled: false,
			..
		}) = self.entries.get(index)
		else {
			return;
		};
		let action = action.as_ref().map(|a| a.boxed_clone());
		let handler = handler.clone();
		cx.emit(DismissEvent);
		// Focus the target first, so the action travels from there up to its handler.
		if let Some(target) = self.action_context.as_ref().or(self.return_focus.as_ref()) {
			window.focus(target);
		}
		if by_mouse {
			overlay::mark_opened_by_mouse(cx);
		}
		if let Some(action) = action {
			window.dispatch_action(action, cx);
		}
		if by_mouse {
			// Runs after the action, so a click that opened no dialog leaves nothing behind.
			cx.defer(overlay::clear_opened_by_mouse);
		}
		if let Some(handler) = handler {
			handler(window, cx);
		}
	}

	/// The keyboard shortcut for `action`, e.g. "Ctrl+O", if it has one.
	fn shortcut(&self, action: &dyn Action, window: &Window) -> Option<SharedString> {
		let target = self.action_context.as_ref().unwrap_or(&self.focus);
		let binding = window.highest_precedence_binding_for_action_in(action, target)?;
		Some(binding_text(&binding).into())
	}
}

/// How a key binding is shown to people, e.g. "Ctrl+O" (see [`shortcut_text`]).
pub fn binding_text(binding: &KeyBinding) -> String {
	let keystrokes: Vec<Keystroke> = binding
		.keystrokes()
		.iter()
		.map(|k| k.inner().clone())
		.collect();
	shortcut_text(&keystrokes)
}

/// The next selectable entry after (or before, if `!forward`) `current`, wrapping around the
/// ends. `selectable[i]` says whether entry `i` can be highlighted.
fn next_selectable(selectable: &[bool], current: Option<usize>, forward: bool) -> Option<usize> {
	let count = selectable.len();
	if count == 0 {
		return None;
	}
	// With nothing highlighted, Down starts at the top and Up at the bottom.
	let start = match (current, forward) {
		(Some(i), _) => i,
		(None, true) => count - 1,
		(None, false) => 0,
	};
	(1..=count)
		.map(|step| {
			if forward {
				(start + step) % count
			} else {
				(start + count - step % count) % count
			}
		})
		.find(|&i| selectable[i])
}

/// Shortcut text for display, in the style of the platform we run on: `ctrl-shift-p` becomes
/// "Ctrl+Shift+P" on Linux, and `cmd-shift-p` becomes "⇧⌘P" on macOS. A two-key chord becomes
/// "Ctrl+K Ctrl+T".
pub fn shortcut_text(keystrokes: &[Keystroke]) -> String {
	let style = if cfg!(target_os = "macos") {
		ShortcutStyle::Mac
	} else {
		ShortcutStyle::Desktop
	};
	shortcut_text_in(keystrokes, style)
}

/// How modifier keys are written in shortcut labels.
#[derive(Clone, Copy)]
enum ShortcutStyle {
	/// Words joined with "+", e.g. "Ctrl+Shift+P" (Linux and Windows).
	Desktop,
	/// Apple's symbols in Apple's order (⌃ ⌥ ⇧ ⌘), no separator, e.g. "⇧⌘P".
	Mac,
}

/// [`shortcut_text`] with the style passed in, so both styles can be tested on any platform.
fn shortcut_text_in(keystrokes: &[Keystroke], style: ShortcutStyle) -> String {
	keystrokes
		.iter()
		.map(|k| {
			let m = &k.modifiers;
			let mut parts: Vec<String> = Vec::new();
			match style {
				ShortcutStyle::Desktop => {
					if m.control {
						parts.push("Ctrl".into());
					}
					if m.alt {
						parts.push("Alt".into());
					}
					if m.shift {
						parts.push("Shift".into());
					}
					if m.platform {
						parts.push("Super".into());
					}
					parts.push(key_name(&k.key));
					parts.join("+")
				}
				ShortcutStyle::Mac => {
					if m.control {
						parts.push("⌃".into());
					}
					if m.alt {
						parts.push("⌥".into());
					}
					if m.shift {
						parts.push("⇧".into());
					}
					if m.platform {
						parts.push("⌘".into());
					}
					parts.push(key_name(&k.key));
					parts.concat()
				}
			}
		})
		.collect::<Vec<_>>()
		.join(" ")
}

/// How a key is shown: arrows as symbols, named keys capitalised, letters upper-case.
fn key_name(key: &str) -> String {
	match key {
		"left" => "←".into(),
		"right" => "→".into(),
		"up" => "↑".into(),
		"down" => "↓".into(),
		"pageup" => "PgUp".into(),
		"pagedown" => "PgDn".into(),
		"escape" => "Esc".into(),
		"delete" => "Del".into(),
		key if key.chars().count() == 1 => key.to_uppercase(),
		key => {
			let mut chars = key.chars();
			match chars.next() {
				Some(first) => first.to_uppercase().chain(chars).collect(),
				None => String::new(),
			}
		}
	}
}

impl Render for PopupMenu {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		// The padding above and below the entries (in rems) plus the 1-pixel border on each side,
		// in pixels, to take off `max_height`.
		let padding_and_border =
			rems_from_px(2. * MENU_PADDING).to_pixels(window.rem_size()) + px(2.);
		let tick_column = self.entries.iter().any(|e| {
			matches!(
				e,
				Entry::Item {
					checkable: true,
					..
				}
			)
		});
		let rows: Vec<_> = self
			.entries
			.iter()
			.enumerate()
			.map(|(index, entry)| match entry {
				Entry::Separator => div().my_1().h(px(1.)).bg(theme.border).into_any_element(),
				Entry::Item {
					label,
					action,
					checked,
					disabled,
					..
				} => {
					let highlighted = self.selected == Some(index) && !disabled;
					let shortcut = action
						.as_ref()
						.and_then(|a| self.shortcut(a.as_ref(), window));
					h_flex()
						.id(("menu-entry", index))
						.h(rems_from_px(ENTRY_HEIGHT))
						.px_2()
						.gap_2()
						.rounded_sm()
						.whitespace_nowrap()
						.when(highlighted, |row| row.bg(theme.list_hover))
						.when(*disabled, |row| {
							row.text_color(theme.muted_foreground.opacity(0.6))
						})
						.when(!*disabled, |row| {
							row.on_mouse_move(cx.listener(move |this, _, _, cx| {
								if this.selected != Some(index) {
									this.selected = Some(index);
									cx.notify();
								}
							}))
							.on_click(cx.listener(
								move |this, _, window, cx| this.confirm(index, true, window, cx),
							))
						})
						.when(tick_column, |row| {
							row.child(div().size(rems_from_px(14.)).flex_shrink_0().when(
								*checked,
								|slot| {
									slot.child(Icon::new(IconName::Check).size(rems_from_px(14.)))
								},
							))
						})
						.child(div().flex_1().child(label.clone()))
						.when_some(shortcut, |row, text| {
							row.child(
								div()
									.pl_4()
									.text_xs()
									.text_color(theme.muted_foreground)
									.child(text),
							)
						})
						.into_any_element()
				}
			})
			.collect();

		v_flex()
			.id("popup-menu")
			.key_context(MENU_CONTEXT)
			.track_focus(&self.focus)
			.on_action(
				cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(false, cx)),
			)
			.on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(true, cx)))
			.on_action(cx.listener(|this, _: &Confirm, window, cx| {
				if let Some(index) = this.selected {
					this.confirm(index, false, window, cx);
				}
			}))
			.on_action(cx.listener(|this, _: &Dismiss, window, cx| {
				cx.emit(DismissEvent);
				if let Some(previous) = &this.return_focus {
					window.focus(previous);
				}
			}))
			// A click elsewhere closes the menu. It is deferred so that a click on the menu's
			// own title (which toggles it) is handled first and doesn't reopen it.
			.on_mouse_down_out(cx.listener(|_, _, window, cx| {
				cx.defer_in(window, |_, _, cx| cx.emit(DismissEvent));
			}))
			.min_w(rems_from_px(200.))
			.p(rems_from_px(MENU_PADDING))
			.bg(theme.popover)
			.text_color(theme.popover_foreground)
			.text_sm()
			.border_1()
			.border_color(theme.border)
			.rounded_md()
			.shadow_lg()
			// The entries scroll inside the padding and border, not under them, so an entry
			// scrolled to the edge isn't cut off.
			.child(
				v_flex()
					.id("popup-menu-entries")
					.track_scroll(&self.scroll)
					.when_some(self.max_height, |entries, height| {
						entries
							.max_h(height - padding_and_border)
							.overflow_y_scroll()
					})
					.children(rows),
			)
	}
}

/// What a drop-down remembers between frames: its open menu, if any.
struct DropdownState {
	menu: Option<Entity<PopupMenu>>,
	/// Listens for the menu closing itself. Dropping it stops listening.
	_dismiss: Option<Subscription>,
}

/// Builds a drop-down's menu each time it opens.
type BuildMenu = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// A button that opens a menu below it.
#[derive(IntoElement)]
pub struct DropdownMenu {
	trigger: Button,
	anchor: Corner,
	build: BuildMenu,
	/// Set from outside (e.g. by a key press on the row holding the button) to open the menu.
	open_request: Option<Rc<Cell<bool>>>,
}

impl DropdownMenu {
	/// Open the menu the next time it is drawn whenever `request` has been set to `true`.
	/// The flag is cleared again once the menu has opened.
	pub fn open_request(mut self, request: Rc<Cell<bool>>) -> Self {
		self.open_request = Some(request);
		self
	}
}

impl Button {
	/// Make this button open a menu when clicked. `anchor` says which corner of the menu lines
	/// up with the button: `Corner::TopRight` keeps the menu's right edge under the button's.
	pub fn dropdown_menu_with_anchor(
		self,
		anchor: Corner,
		build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
	) -> DropdownMenu {
		DropdownMenu {
			trigger: self,
			anchor,
			build: Rc::new(build),
			open_request: None,
		}
	}
}

/// Builds a popup menu and gives it keyboard focus; when it closes by Esc or a pick, the focus
/// goes back to whatever had it before. `from_keyboard` highlights the first entry straight
/// away (opened with the mouse, Tab does that). The caller shows the menu where it belongs and
/// drops it on its [`DismissEvent`].
pub fn open_menu(
	from_keyboard: bool,
	window: &mut Window,
	cx: &mut App,
	build: impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu,
) -> Entity<PopupMenu> {
	let previous = window.focused(cx);
	let menu = PopupMenu::build(window, cx, build);
	menu.update(cx, |menu, _| {
		menu.return_focus = previous;
		if from_keyboard {
			menu.select_first();
		}
	});
	window.focus(&menu.focus_handle(cx));
	menu
}

/// Opens a drop-down's menu and gives it keyboard focus. When it closes, the focus goes back
/// to whatever had it before.
fn open_dropdown(
	build: &BuildMenu,
	state: &Entity<DropdownState>,
	from_keyboard: bool,
	window: &mut Window,
	cx: &mut App,
) {
	let build = build.clone();
	let menu = open_menu(from_keyboard, window, cx, move |menu, window, cx| {
		build(menu, window, cx)
	});
	let closer = state.clone();
	let dismiss = cx.subscribe(&menu, move |_, _: &DismissEvent, cx| {
		closer.update(cx, |s, cx| {
			s.menu = None;
			s._dismiss = None;
			cx.notify();
		});
	});
	state.update(cx, |s, cx| {
		s.menu = Some(menu);
		s._dismiss = Some(dismiss);
		cx.notify();
	});
}

impl RenderOnce for DropdownMenu {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		let key: ElementId = (self.trigger.id.clone(), "dropdown").into();
		let state = window.use_keyed_state(key, cx, |_, _| DropdownState {
			menu: None,
			_dismiss: None,
		});
		let build = self.build;
		let requested = self.open_request.as_ref().is_some_and(|r| r.replace(false));
		if requested && state.read(cx).menu.is_none() {
			open_dropdown(&build, &state, true, window, cx);
		}
		let open_menu = state.read(cx).menu.clone();
		let opener = state.clone();
		// Pressed-in while the menu is open, or when the caller asked for it (e.g. the library's
		// sort pill while the keyboard is on it).
		let selected = self.trigger.selected || open_menu.is_some();
		let trigger = self
			.trigger
			.selected(selected)
			.on_click(move |_, window, cx| open_dropdown(&build, &opener, false, window, cx));

		// The menu hangs from a zero-size point at the button's bottom edge: its left corner
		// for a TopLeft anchor, its right corner for TopRight.
		let right_aligned = matches!(self.anchor, Corner::TopRight | Corner::BottomRight);
		div()
			.relative()
			.child(trigger)
			.when_some(open_menu, |d, menu| {
				d.child(
					div()
						.absolute()
						.top(relative(1.))
						.map(|p| {
							if right_aligned {
								p.right_0()
							} else {
								p.left_0()
							}
						})
						.child(deferred(
							anchored()
								.anchor(self.anchor)
								.snap_to_window_with_margin(px(8.))
								.child(div().occlude().mt_1().child(menu)),
						)),
				)
			})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn down_skips_unselectable_entries_and_wraps() {
		// Entries: item, separator, disabled, item
		let selectable = [true, false, false, true];
		assert_eq!(next_selectable(&selectable, Some(0), true), Some(3));
		assert_eq!(next_selectable(&selectable, Some(3), true), Some(0));
	}

	#[test]
	fn up_skips_unselectable_entries_and_wraps() {
		let selectable = [true, false, false, true];
		assert_eq!(next_selectable(&selectable, Some(3), false), Some(0));
		assert_eq!(next_selectable(&selectable, Some(0), false), Some(3));
	}

	#[test]
	fn first_press_starts_at_an_end() {
		let selectable = [false, true, true, false];
		assert_eq!(next_selectable(&selectable, None, true), Some(1));
		assert_eq!(next_selectable(&selectable, None, false), Some(2));
	}

	#[test]
	fn nothing_selectable_gives_none() {
		assert_eq!(next_selectable(&[false, false], None, true), None);
		assert_eq!(next_selectable(&[], Some(0), true), None);
	}

	fn parse(s: &'static str) -> Keystroke {
		Keystroke::parse(s).expect("valid keystroke in test")
	}

	/// Label in the Linux/Windows style, whatever platform the test runs on.
	fn desktop(keys: &[Keystroke]) -> String {
		shortcut_text_in(keys, ShortcutStyle::Desktop)
	}

	/// Label in the macOS style, whatever platform the test runs on.
	fn mac(keys: &[Keystroke]) -> String {
		shortcut_text_in(keys, ShortcutStyle::Mac)
	}

	#[test]
	fn shortcuts_read_like_the_desktop() {
		assert_eq!(desktop(&[parse("ctrl-shift-p")]), "Ctrl+Shift+P");
		assert_eq!(desktop(&[parse("ctrl-right")]), "Ctrl+→");
		assert_eq!(
			desktop(&[parse("ctrl-k"), parse("ctrl-t")]),
			"Ctrl+K Ctrl+T"
		);
		assert_eq!(desktop(&[parse("space")]), "Space");
		assert_eq!(desktop(&[parse("ctrl-.")]), "Ctrl+.");
	}

	#[test]
	fn shortcuts_read_like_a_mac() {
		assert_eq!(mac(&[parse("cmd-shift-p")]), "⇧⌘P");
		assert_eq!(mac(&[parse("cmd-q")]), "⌘Q");
		// Apple's fixed order is Control, Option, Shift, Command.
		assert_eq!(mac(&[parse("cmd-alt-shift-ctrl-a")]), "⌃⌥⇧⌘A");
		assert_eq!(mac(&[parse("alt-left")]), "⌥←");
		assert_eq!(mac(&[parse("cmd-k"), parse("cmd-t")]), "⌘K ⌘T");
		assert_eq!(mac(&[parse("space")]), "Space");
	}

	#[test]
	fn secondary_means_ctrl_off_mac_and_cmd_on_mac() {
		let label = shortcut_text(&[parse("secondary-o")]);
		if cfg!(target_os = "macos") {
			assert_eq!(label, "⌘O");
		} else {
			assert_eq!(label, "Ctrl+O");
		}
	}
}
