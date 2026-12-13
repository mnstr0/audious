//! The window's own title bar, drawn by the app instead of the desktop.
//!
//! The window asks for *client-side decorations* (see [`TitleBar::window_options`] and
//! `WindowDecorations::Client` in `main.rs`), so the desktop draws no frame and the app must
//! provide what a frame normally does:
//! - drag the empty part of the bar to move the window, double-click it to maximise,
//!   right-click it for the desktop's window menu;
//! - full screen, minimise, maximise/restore and close buttons on the right.
//!
//! In full screen the window can't be moved or resized, so the bar ignores drags and
//! double-clicks and hides every window button except the full screen one, which then shows
//! inward arrows and leaves full screen when clicked (as do F11 and View > Full Screen).
//!
//! Anything added with `.child(...)` (our menu bar) sits on the left of the bar. The app's name
//! is drawn in the middle of the bar, centred on the window rather than on the space left over.
//! [`TitleBar::on_title_click`] makes that name clickable.

use gpui::{
	AnyElement, App, Context, Decorations, Hsla, InteractiveElement, IntoElement, MouseButton,
	MouseDownEvent, MouseMoveEvent, ParentElement, Render, RenderOnce, StatefulInteractiveElement,
	Styled, TitlebarOptions, Window, WindowOptions, div, point, prelude::FluentBuilder, px, white,
};

use super::{ActiveTheme, Icon, IconName, Theme, h_flex, rems_from_px};

/// Height of the title bar, in pixels. The window buttons are square at this size.
const TITLE_BAR_HEIGHT: f32 = 34.0;
/// Space before the first item on the left.
const LEFT_PADDING: f32 = 12.0;
/// Space before the first item on the left on macOS, where the system draws its close,
/// minimise and zoom buttons ("traffic lights") at the bar's left end: three 14-pixel circles
/// with 6-pixel gaps, starting at [`TRAFFIC_LIGHT_INSET`], plus room to breathe.
const MAC_LEFT_PADDING: f32 = 78.0;
/// Where the traffic lights' top-left corner sits, in pixels from the window's corner.
const TRAFFIC_LIGHT_INSET: f32 = 9.0;
/// The name shown in the middle of the bar.
const APP_TITLE: &str = "Audious";
/// Space around the app's name inside its pill-shaped highlight.
const TITLE_PILL_PADDING_X: f32 = 10.0;
const TITLE_PILL_PADDING_Y: f32 = 2.0;

/// The title bar. Use it at the top of the window's content:
///
/// ```ignore
/// TitleBar::new().child(menu_bar)
/// ```
#[derive(IntoElement, Default)]
pub struct TitleBar {
	children: Vec<AnyElement>,
	on_title_click: Option<TitleClickHandler>,
}

/// What to do when the app's name is clicked.
type TitleClickHandler = Box<dyn Fn(&mut Window, &mut App)>;

impl TitleBar {
	/// An empty title bar.
	pub fn new() -> Self {
		Self::default()
	}

	/// Run `handler` when the app's name in the middle of the bar is clicked.
	pub fn on_title_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		self.on_title_click = Some(Box::new(handler));
		self
	}

	/// Window settings for a window that draws its own title bar: no desktop title, and the
	/// content reaching up to the top edge.
	pub fn window_options() -> WindowOptions {
		WindowOptions {
			titlebar: Some(TitlebarOptions {
				title: None,
				appears_transparent: true,
				traffic_light_position: Some(point(
					px(TRAFFIC_LIGHT_INSET),
					px(TRAFFIC_LIGHT_INSET),
				)),
			}),
			..Default::default()
		}
	}
}

/// Lets callers add the bar's contents with `.child(...)`.
impl ParentElement for TitleBar {
	fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
		self.children.extend(elements);
	}
}

/// Remembers, between mouse events, whether a press on the bar should turn into a window move.
///
/// The move only starts once the mouse actually moves with the button held, so a plain click
/// or a double-click on the bar doesn't hand the mouse to the desktop.
struct DragState {
	should_move: bool,
}

/// GPUI's per-window state helper needs something drawable; this state draws nothing.
impl Render for DragState {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

impl RenderOnce for TitleBar {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		let theme = cx.theme().clone();
		let fullscreen = window.is_fullscreen();
		// Only draw minimise/maximise/close if the desktop isn't drawing its own, and not in
		// full screen.
		let client_decorated = matches!(window.window_decorations(), Decorations::Client { .. });
		let show_window_buttons = client_decorated && !fullscreen;
		let controls = window.window_controls();
		let maximized = window.is_maximized();
		let drag = window.use_state(cx, |_, _| DragState { should_move: false });
		// macOS hides the traffic lights in full screen, so the gap is only needed outside it.
		let left_padding = if cfg!(target_os = "macos") && !fullscreen {
			MAC_LEFT_PADDING
		} else {
			LEFT_PADDING
		};

		h_flex()
			.id("title-bar")
			.relative()
			.flex_shrink_0()
			.justify_between()
			.h(rems_from_px(TITLE_BAR_HEIGHT))
			.pl(rems_from_px(left_padding))
			.bg(theme.title_bar)
			.border_b_1()
			.border_color(theme.border)
			.on_mouse_down(
				MouseButton::Left,
				window.listener_for(&drag, |drag, event: &MouseDownEvent, window, _| {
					if window.is_fullscreen() {
						// A full-screen window can't be moved or maximised.
						drag.should_move = false;
					} else if event.click_count == 2 {
						drag.should_move = false;
						window.zoom_window();
					} else {
						// A child (e.g. a menu title) can claim the press with prevent_default.
						drag.should_move = !window.default_prevented();
					}
					// Pressing the bar (to drag or maximise) must not move keyboard focus off
					// the playlist or library, which would hide their accent line.
					window.prevent_default();
				}),
			)
			.on_mouse_up(
				MouseButton::Left,
				window.listener_for(&drag, |drag, _, _, _| drag.should_move = false),
			)
			.on_mouse_down_out(window.listener_for(&drag, |drag, _, _, _| drag.should_move = false))
			.on_mouse_move(
				window.listener_for(&drag, |drag, event: &MouseMoveEvent, window, _| {
					if event.pressed_button != Some(MouseButton::Left) {
						drag.should_move = false;
					} else if drag.should_move {
						drag.should_move = false;
						window.start_window_move();
					}
				}),
			)
			.when(client_decorated, |bar| {
				bar.on_mouse_down(MouseButton::Right, |event, window, _| {
					window.show_window_menu(event.position)
				})
			})
			.child(app_title(&theme, self.on_title_click))
			.child(h_flex().h_full().flex_1().min_w_0().children(self.children))
			.child(
				h_flex()
					.h_full()
					.flex_shrink_0()
					// Always shown, so there is a way back out of full screen. Not on macOS: there
					// the green traffic light (and View → Enter Full Screen) does that.
					.when(!cfg!(target_os = "macos"), |b| {
						b.child(window_button(
							if fullscreen {
								WindowButton::ExitFullScreen
							} else {
								WindowButton::EnterFullScreen
							},
							&theme,
						))
					})
					.when(show_window_buttons, |b| {
						b.when(controls.minimize, |b| {
							b.child(window_button(WindowButton::Minimize, &theme))
						})
						.when(controls.maximize, |b| {
							b.child(window_button(
								if maximized {
									WindowButton::Restore
								} else {
									WindowButton::Maximize
								},
								&theme,
							))
						})
						.child(window_button(WindowButton::Close, &theme))
					}),
			)
	}
}

/// The app's name, centred in a layer laid over the whole bar, so it sits in the middle of the
/// window whatever the widths of the menus and buttons.
///
/// The layer itself has no mouse handlers, so clicks and drags on the rest of the bar pass
/// straight through it. With `on_click`, only the word itself reacts: a pill-shaped background
/// appears behind it on hover, and it claims the press, so clicking it doesn't start moving the
/// window. There is deliberately no separate pressed style: themes often make the "selected"
/// colour a strong tint (red in Duskfox), which flashed when the word was clicked.
fn app_title(theme: &Theme, on_click: Option<TitleClickHandler>) -> impl IntoElement {
	let word = div()
		.id("title-bar-app-name")
		.px(rems_from_px(TITLE_PILL_PADDING_X))
		.py(rems_from_px(TITLE_PILL_PADDING_Y))
		// A fully rounded box: a pill.
		.rounded_full()
		.text_sm()
		.text_color(theme.muted_foreground)
		.child(APP_TITLE)
		.when_some(on_click, |word, on_click| {
			word.cursor_pointer()
				.hover(|s| s.bg(theme.list_hover).text_color(theme.foreground))
				.on_mouse_down(MouseButton::Left, |_, window, cx| {
					window.prevent_default();
					cx.stop_propagation();
				})
				.on_click(move |event, window, cx| {
					cx.stop_propagation();
					// A double-click shouldn't run the handler a second time.
					if event.click_count() == 1 {
						on_click(window, cx);
					}
				})
		});
	div()
		.absolute()
		.inset_0()
		.flex()
		.items_center()
		.justify_center()
		.child(word)
}

/// The buttons on the right of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowButton {
	EnterFullScreen,
	ExitFullScreen,
	Minimize,
	Maximize,
	Restore,
	Close,
}

impl WindowButton {
	fn id(self) -> &'static str {
		match self {
			Self::EnterFullScreen => "window-enter-full-screen",
			Self::ExitFullScreen => "window-exit-full-screen",
			Self::Minimize => "window-minimize",
			Self::Maximize => "window-maximize",
			Self::Restore => "window-restore",
			Self::Close => "window-close",
		}
	}

	/// (background, text) while hovered. Close turns red, like most desktops.
	fn hover_colors(self, theme: &Theme) -> (Hsla, Hsla) {
		match self {
			Self::Close => (theme.danger, white()),
			_ => (theme.list_hover, theme.foreground),
		}
	}

	/// Background while pressed.
	fn pressed_bg(self, theme: &Theme) -> Hsla {
		match self {
			Self::Close => theme.danger.opacity(0.8),
			_ => theme.list_active,
		}
	}

	/// The icon drawn on the button.
	fn icon(self) -> IconName {
		match self {
			Self::EnterFullScreen => IconName::Maximize2,
			Self::ExitFullScreen => IconName::Minimize2,
			Self::Minimize => IconName::WindowMinimize,
			Self::Maximize => IconName::WindowMaximize,
			Self::Restore => IconName::WindowRestore,
			Self::Close => IconName::WindowClose,
		}
	}

	/// Do what the button is for.
	fn run(self, window: &mut Window) {
		match self {
			Self::EnterFullScreen | Self::ExitFullScreen => window.toggle_fullscreen(),
			Self::Minimize => window.minimize_window(),
			Self::Maximize | Self::Restore => window.zoom_window(),
			Self::Close => window.remove_window(),
		}
	}
}

/// One square window button.
fn window_button(button: WindowButton, theme: &Theme) -> impl IntoElement {
	let (hover_bg, hover_fg) = button.hover_colors(theme);
	let pressed_bg = button.pressed_bg(theme);
	div()
		.id(button.id())
		.flex()
		.flex_shrink_0()
		.items_center()
		.justify_center()
		.size(rems_from_px(TITLE_BAR_HEIGHT))
		.text_color(theme.foreground)
		.hover(|s| s.bg(hover_bg).text_color(hover_fg))
		.active(|s| s.bg(pressed_bg).text_color(hover_fg))
		// Claim the press so the bar doesn't start moving the window.
		.on_mouse_down(MouseButton::Left, |_, window, cx| {
			window.prevent_default();
			cx.stop_propagation();
		})
		.on_click(move |_, window, cx| {
			cx.stop_propagation();
			button.run(window);
		})
		.child(button_symbol(button))
}

/// The icon on a window button. It takes the button's text colour, so it turns white with the
/// close button's red hover.
fn button_symbol(button: WindowButton) -> Icon {
	Icon::new(button.icon()).size(rems_from_px(16.))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn theme() -> Theme {
		Theme::from_colors(true, |_| None)
	}

	#[test]
	fn close_turns_red_with_white_text() {
		let theme = theme();
		assert_eq!(
			WindowButton::Close.hover_colors(&theme),
			(theme.danger, white())
		);
	}

	#[test]
	fn other_buttons_use_the_normal_hover() {
		let theme = theme();
		for button in [
			WindowButton::EnterFullScreen,
			WindowButton::ExitFullScreen,
			WindowButton::Minimize,
			WindowButton::Maximize,
			WindowButton::Restore,
		] {
			assert_eq!(button.hover_colors(&theme).0, theme.list_hover);
		}
	}

	/// All the window buttons' icons must have the same line thickness, so they look like a set.
	#[test]
	fn window_button_icons_share_one_stroke_width() {
		for button in [
			WindowButton::EnterFullScreen,
			WindowButton::ExitFullScreen,
			WindowButton::Minimize,
			WindowButton::Maximize,
			WindowButton::Restore,
			WindowButton::Close,
		] {
			let file = button.icon().file();
			let svg = std::str::from_utf8(button.icon().svg()).expect("icon files are UTF-8 text");
			assert!(
				svg.contains(r#"stroke-width="1.5""#),
				"{file} should use stroke-width=\"1.5\" like the other window buttons"
			);
		}
	}

	#[test]
	fn button_ids_are_unique() {
		let ids = [
			WindowButton::EnterFullScreen.id(),
			WindowButton::ExitFullScreen.id(),
			WindowButton::Minimize.id(),
			WindowButton::Maximize.id(),
			WindowButton::Restore.id(),
			WindowButton::Close.id(),
		];
		for (i, a) in ids.iter().enumerate() {
			assert!(!ids[i + 1..].contains(a));
		}
	}
}
