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
//!
//! On Windows the desktop draws the frame's shadow and resizes the window, but no title bar. There
//! the bar tells Windows which parts of it are the caption (the part to drag) and which are its
//! buttons, with `window_control_area`. Windows then does the moving, maximising and closing
//! itself, as in any other window.
//!
//! In a window too narrow for everything, the name goes first, then the window buttons that
//! have another way to do the same (see [`Fit`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
	AnyElement, App, Context, Decorations, Hsla, InteractiveElement, IntoElement, MouseButton,
	MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Render, RenderOnce,
	StatefulInteractiveElement, Styled, TitlebarOptions, Window, WindowControlArea, WindowOptions,
	div, point, prelude::FluentBuilder, px, white,
};

use super::window_frame::SHADOW;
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
/// Room the app's name takes, in pixels, with its highlight. A little more than it measures, as
/// fonts differ.
const TITLE_WIDTH: f32 = 80.0;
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
	contents_width: Rc<Cell<Pixels>>,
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

	/// How wide the bar's contents (the menus) are, measured by whoever draws them. Without it
	/// the bar takes them to have no width.
	pub fn contents_width(mut self, width: Rc<Cell<Pixels>>) -> Self {
		self.contents_width = width;
		self
	}

	/// Window settings for a window that draws its own title bar: no desktop title, and the
	/// content reaching up to the top edge.
	pub fn window_options() -> WindowOptions {
		WindowOptions {
			titlebar: Some(TitlebarOptions {
				// Windows shows it on the taskbar and when switching windows.
				title: cfg!(target_os = "windows").then(|| APP_TITLE.into()),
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

/// What there is room for in the bar.
#[derive(Debug, PartialEq, Eq)]
struct Fit {
	title: bool,
	/// The window buttons to show, from left to right.
	buttons: Vec<WindowButton>,
}

impl Fit {
	/// Fit the app's name and `buttons` into a bar `width` wide whose menus end at `menus_end`,
	/// both in pixels at normal size. The menus come first: nothing else can replace them.
	fn new(width: f32, menus_end: f32, mut buttons: Vec<WindowButton>) -> Self {
		let buttons_start = |buttons: &[WindowButton]| {
			let buttons = buttons.len() as f32 * TITLE_BAR_HEIGHT;
			width - buttons
		};
		// The name is in the middle of the bar, so it needs room on both sides of that.
		let title_start = (width - TITLE_WIDTH) / 2.0;
		let title =
			title_start >= menus_end && title_start + TITLE_WIDTH <= buttons_start(&buttons);
		while buttons_start(&buttons) < menus_end {
			let least = (0..buttons.len()).min_by_key(|&i| buttons[i].importance());
			match least.filter(|&i| buttons[i] != WindowButton::Close) {
				Some(least) => buttons.remove(least),
				None => break,
			};
		}
		Self { title, buttons }
	}
}

/// How wide the title bar is: the window without the frame around it.
fn bar_width(window: &Window) -> Pixels {
	let frame = match window.window_decorations() {
		Decorations::Server => 0.0,
		Decorations::Client { tiling } => {
			// The shadow and the line around the window, on each side that has them.
			let sides = [tiling.left, tiling.right];
			sides.iter().filter(|&&snapped| !snapped).count() as f32 * (SHADOW + 1.0)
		}
	};
	window.viewport_size().width - px(frame)
}

impl RenderOnce for TitleBar {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		let theme = cx.theme().clone();
		let fullscreen = window.is_fullscreen();
		// Only draw minimise/maximise/close if the desktop isn't drawing its own, and not in
		// full screen. Windows reports that it draws the frame, but leaves the buttons to us.
		let client_decorated = matches!(window.window_decorations(), Decorations::Client { .. });
		let windows = cfg!(target_os = "windows");
		let show_window_buttons = (client_decorated || windows) && !fullscreen;
		let controls = window.window_controls();
		let maximized = window.is_maximized();
		let drag = window.use_state(cx, |_, _| DragState { should_move: false });
		// macOS hides the traffic lights in full screen, so the gap is only needed outside it.
		let left_padding = if cfg!(target_os = "macos") && !fullscreen {
			MAC_LEFT_PADDING
		} else {
			LEFT_PADDING
		};

		let mut buttons = Vec::new();
		// Always there, so there is a way back out of full screen. Not on macOS: there the green
		// traffic light (and View → Enter Full Screen) does that.
		if !cfg!(target_os = "macos") {
			buttons.push(if fullscreen {
				WindowButton::ExitFullScreen
			} else {
				WindowButton::EnterFullScreen
			});
		}
		if show_window_buttons {
			if controls.minimize {
				buttons.push(WindowButton::Minimize);
			}
			if controls.maximize {
				buttons.push(if maximized {
					WindowButton::Restore
				} else {
					WindowButton::Maximize
				});
			}
			buttons.push(WindowButton::Close);
		}
		let unit = rems_from_px(1.).to_pixels(window.rem_size());
		let menus_end = left_padding + self.contents_width.get() / unit;
		let fit = Fit::new(bar_width(window) / unit, menus_end, buttons);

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
			.when(windows, |bar| {
				bar.window_control_area(WindowControlArea::Drag)
			})
			.on_mouse_down(
				MouseButton::Left,
				window.listener_for(&drag, |drag, event: &MouseDownEvent, window, _| {
					if window.is_fullscreen() || cfg!(target_os = "windows") {
						// A full-screen window can't be moved or maximised, and Windows does
						// both by itself.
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
			.when(fit.title, |bar| {
				bar.child(app_title(&theme, self.on_title_click))
			})
			.child(h_flex().h_full().flex_1().min_w_0().children(self.children))
			.child(
				h_flex()
					.h_full()
					.flex_shrink_0()
					.children(fit.buttons.into_iter().map(|b| window_button(b, &theme))),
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
/// color a strong tint (red in Duskfox), which flashed when the word was clicked.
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

	/// Which buttons to keep when there isn't room for all: the higher, the longer it stays.
	/// The others can be done without, as full screen is also on F11 and in the View menu,
	/// double-clicking the bar maximises, and right-clicking it gives the desktop's window menu.
	fn importance(self) -> u8 {
		match self {
			Self::EnterFullScreen => 0,
			Self::Maximize | Self::Restore => 1,
			Self::Minimize => 2,
			Self::ExitFullScreen => 3,
			Self::Close => 4,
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

	/// The Windows title bar button this stands in for, if there is one.
	fn control_area(self) -> Option<WindowControlArea> {
		match self {
			Self::Minimize => Some(WindowControlArea::Min),
			Self::Maximize | Self::Restore => Some(WindowControlArea::Max),
			Self::Close => Some(WindowControlArea::Close),
			Self::EnterFullScreen | Self::ExitFullScreen => None,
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
	let windows = cfg!(target_os = "windows");
	// On Windows, the system's own button to act as; Windows then handles the click.
	let system_button = button.control_area().filter(|_| windows);
	let ours = system_button.is_none();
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
		// On Windows the bar behind is the part to drag, so the button has to cover it.
		.when(windows, |d| d.occlude())
		.when_some(system_button, |d, area| d.window_control_area(area))
		.when(ours, |d| {
			// Claim the press so the bar doesn't start moving the window.
			d.on_mouse_down(MouseButton::Left, |_, window, cx| {
				window.prevent_default();
				cx.stop_propagation();
			})
			.on_click(move |_, window, cx| {
				cx.stop_propagation();
				button.run(window);
			})
		})
		.child(button_symbol(button))
}

/// The icon on a window button. It takes the button's text color, so it turns white with the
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
	fn the_bar_makes_room_for_the_menus() {
		use WindowButton::*;
		let all = vec![EnterFullScreen, Minimize, Maximize, Close];
		let fit = |width, menus_end| {
			let fit = Fit::new(width, menus_end, all.clone());
			(fit.title, fit.buttons)
		};
		assert_eq!(fit(900.0, 220.0), (true, all.clone()));
		// The name would touch the menus, or the buttons.
		assert_eq!(fit(500.0, 220.0), (false, all.clone()));
		assert_eq!(fit(340.0, 0.0), (false, all.clone()));
		// Now the menus reach the buttons.
		assert_eq!(fit(356.0, 220.0), (false, all.clone()), "just fits");
		assert_eq!(fit(355.0, 220.0), (false, vec![Minimize, Maximize, Close]));
		assert_eq!(fit(300.0, 220.0), (false, vec![Minimize, Close]));
		assert_eq!(fit(260.0, 220.0), (false, vec![Close]));
		assert_eq!(fit(100.0, 220.0), (false, vec![Close]), "always there");
		// macOS draws its own buttons, and has its menus elsewhere.
		assert!(Fit::new(480.0, MAC_LEFT_PADDING, Vec::new()).title);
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
