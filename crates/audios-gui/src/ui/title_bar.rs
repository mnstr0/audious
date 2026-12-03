//! The window's own title bar, drawn by the app instead of the desktop.
//!
//! The window asks for *client-side decorations* (see [`TitleBar::window_options`] and
//! `WindowDecorations::Client` in `main.rs`), so the desktop draws no frame and the app must
//! provide what a frame normally does:
//! - drag the empty part of the bar to move the window, double-click it to maximise,
//!   right-click it for the desktop's window menu;
//! - minimise, maximise/restore and close buttons on the right.
//!
//! Anything added with `.child(...)` (our menu bar) sits on the left of the bar.

use gpui::{
	AnyElement, App, Context, Decorations, Hsla, InteractiveElement, IntoElement, MouseButton,
	MouseDownEvent, MouseMoveEvent, ParentElement, Render, RenderOnce, StatefulInteractiveElement,
	Styled, TitlebarOptions, Window, WindowOptions, div, point, prelude::FluentBuilder, px, white,
};

use super::{ActiveTheme, Icon, IconName, Theme, h_flex};

/// Height of the title bar, in pixels. The window buttons are square at this size.
const TITLE_BAR_HEIGHT: f32 = 34.0;
/// Space before the first item on the left.
const LEFT_PADDING: f32 = 12.0;

/// The title bar. Use it at the top of the window's content:
///
/// ```ignore
/// TitleBar::new().child(menu_bar)
/// ```
#[derive(IntoElement, Default)]
pub struct TitleBar {
	children: Vec<AnyElement>,
}

impl TitleBar {
	/// An empty title bar.
	pub fn new() -> Self {
		Self::default()
	}

	/// Window settings for a window that draws its own title bar: no desktop title, and the
	/// content reaching up to the top edge.
	pub fn window_options() -> WindowOptions {
		WindowOptions {
			titlebar: Some(TitlebarOptions {
				title: None,
				appears_transparent: true,
				traffic_light_position: Some(point(px(9.0), px(9.0))),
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
		// Only draw window buttons if the desktop isn't drawing its own.
		let client_decorated = matches!(window.window_decorations(), Decorations::Client { .. });
		let controls = window.window_controls();
		let maximized = window.is_maximized();
		let drag = window.use_state(cx, |_, _| DragState { should_move: false });

		h_flex()
			.id("title-bar")
			.flex_shrink_0()
			.justify_between()
			.h(px(TITLE_BAR_HEIGHT))
			.pl(px(LEFT_PADDING))
			.bg(theme.title_bar)
			.border_b_1()
			.border_color(theme.border)
			.on_mouse_down(
				MouseButton::Left,
				window.listener_for(&drag, |drag, event: &MouseDownEvent, window, _| {
					if event.click_count == 2 {
						drag.should_move = false;
						window.zoom_window();
					} else {
						// A child (e.g. a menu title) can claim the press with prevent_default.
						drag.should_move = !window.default_prevented();
					}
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
			.child(h_flex().h_full().flex_1().min_w_0().children(self.children))
			.when(client_decorated, |bar| {
				bar.child(
					h_flex()
						.h_full()
						.flex_shrink_0()
						.when(controls.minimize, |b| {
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
						.child(window_button(WindowButton::Close, &theme)),
				)
			})
	}
}

/// The buttons on the right of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowButton {
	Minimize,
	Maximize,
	Restore,
	Close,
}

impl WindowButton {
	fn id(self) -> &'static str {
		match self {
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

	/// Do what the button is for.
	fn run(self, window: &mut Window) {
		match self {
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
		.size(px(TITLE_BAR_HEIGHT))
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
	let icon = match button {
		WindowButton::Minimize => IconName::WindowMinimize,
		WindowButton::Maximize => IconName::WindowMaximize,
		WindowButton::Restore => IconName::WindowRestore,
		WindowButton::Close => IconName::WindowClose,
	};
	Icon::new(icon).size(px(16.))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn theme() -> Theme {
		Theme::from_zed_colors(true, |_| None)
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
			WindowButton::Minimize,
			WindowButton::Maximize,
			WindowButton::Restore,
		] {
			assert_eq!(button.hover_colors(&theme).0, theme.list_hover);
		}
	}

	#[test]
	fn button_ids_are_unique() {
		let ids = [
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
