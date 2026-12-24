//! The window's outer frame: shadow, border and resize edges.
//!
//! The window draws its own decorations (`WindowDecorations::Client` in `main.rs`), so on
//! desktops that honour that, the app must also provide what a frame does: a thin border, a
//! soft shadow, and edges and corners that resize the window when dragged. Adapted from the
//! `window_shadow.rs` example that ships with Zed's GPUI (Apache-2.0).
//!
//! When the desktop draws the frame itself (`Decorations::Server`), this adds nothing.

use gpui::{
	AnyView, Bounds, Context, CursorStyle, Decorations, HitboxBehavior, Hsla, InteractiveElement,
	IntoElement, MouseButton, ParentElement, Pixels, Point, Render, ResizeEdge, Size, Styled,
	Tiling, Window, WindowBackgroundAppearance, canvas, div, point, prelude::FluentBuilder, px,
	transparent_black,
};

use super::ActiveTheme;

/// Width of the shadow around the window, in pixels. The same strip is where the mouse resizes
/// the window.
pub const SHADOW: f32 = 10.0;

/// Wraps the window's content in the frame. Use it as the window's root view.
pub struct WindowFrame {
	content: AnyView,
	/// The background last asked of the desktop, so it is only changed when the theme changes.
	background: Option<WindowBackgroundAppearance>,
}

impl WindowFrame {
	/// A frame around `content` (any view, e.g. the workspace).
	pub fn new(content: impl Into<AnyView>) -> Self {
		Self {
			content: content.into(),
			background: None,
		}
	}
}

/// Which edge or corner `pos` is on, for a window `size` big with an `inset`-wide frame.
/// `None` in the middle.
fn resize_edge(pos: Point<Pixels>, inset: Pixels, size: Size<Pixels>) -> Option<ResizeEdge> {
	let top = pos.y < inset;
	let bottom = pos.y > size.height - inset;
	let left = pos.x < inset;
	let right = pos.x > size.width - inset;
	Some(match (top, bottom, left, right) {
		(true, _, true, _) => ResizeEdge::TopLeft,
		(true, _, _, true) => ResizeEdge::TopRight,
		(_, true, true, _) => ResizeEdge::BottomLeft,
		(_, true, _, true) => ResizeEdge::BottomRight,
		(true, ..) => ResizeEdge::Top,
		(_, true, ..) => ResizeEdge::Bottom,
		(_, _, true, _) => ResizeEdge::Left,
		(_, _, _, true) => ResizeEdge::Right,
		_ => return None,
	})
}

/// Whether `edge` can be dragged. A side the window is snapped to (e.g. every side when
/// maximised) has no frame, so it can't be grabbed.
fn edge_is_free(edge: ResizeEdge, tiling: Tiling) -> bool {
	let (top, bottom, left, right) = match edge {
		ResizeEdge::Top => (true, false, false, false),
		ResizeEdge::Bottom => (false, true, false, false),
		ResizeEdge::Left => (false, false, true, false),
		ResizeEdge::Right => (false, false, false, true),
		ResizeEdge::TopLeft => (true, false, true, false),
		ResizeEdge::TopRight => (true, false, false, true),
		ResizeEdge::BottomLeft => (false, true, true, false),
		ResizeEdge::BottomRight => (false, true, false, true),
	};
	!(top && tiling.top || bottom && tiling.bottom || left && tiling.left || right && tiling.right)
}

/// The mouse pointer for resizing from `edge`.
fn resize_cursor(edge: ResizeEdge) -> CursorStyle {
	match edge {
		ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
		ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
		ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
		ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
	}
}

/// The resize edge under the mouse right now, if it can be dragged.
fn grabbable_edge(position: Point<Pixels>, tiling: Tiling, window: &Window) -> Option<ResizeEdge> {
	let size = window.window_bounds().get_bounds().size;
	resize_edge(position, px(SHADOW), size).filter(|edge| edge_is_free(*edge, tiling))
}

impl Render for WindowFrame {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let (border, window_background) = (cx.theme().border, cx.theme().window_background);
		// See-through outside the frame so its shadow shows; blurred behind as well when the
		// theme asks for it (as Zed does), so translucent themes look the same as in Zed.
		let background = if cx.theme().blurred {
			WindowBackgroundAppearance::Blurred
		} else if cfg!(target_os = "windows") && window_background.a >= 1.0 {
			// Windows draws the shadow itself, outside the window: nothing to see through.
			WindowBackgroundAppearance::Opaque
		} else {
			WindowBackgroundAppearance::Transparent
		};
		if self.background != Some(background) {
			window.set_background_appearance(background);
			self.background = Some(background);
		}
		let decorations = window.window_decorations();
		window.set_client_inset(px(SHADOW));

		let content = div()
			.size_full()
			// The window color behind everything; see-through panels in translucent themes
			// show it (over the desktop blur), as Zed does.
			.bg(window_background)
			.overflow_hidden()
			.cursor(CursorStyle::Arrow)
			.map(|d| match decorations {
				Decorations::Server => d,
				Decorations::Client { tiling } => d
					.border_color(border)
					.when(!tiling.top, |d| d.border_t_1())
					.when(!tiling.bottom, |d| d.border_b_1())
					.when(!tiling.left, |d| d.border_l_1())
					.when(!tiling.right, |d| d.border_r_1())
					.when(!tiling.is_tiled(), |d| d.shadow(vec![window_shadow()])),
			})
			// Moves over the content don't need the frame to redraw its resize cursor.
			.on_mouse_move(|_, _, cx| cx.stop_propagation())
			.child(self.content.clone());

		div()
			.id("window-frame")
			.size_full()
			.bg(transparent_black())
			.map(|d| match decorations {
				Decorations::Server => d,
				Decorations::Client { tiling } => d
					// The frame strip on each side that isn't snapped to a screen edge.
					.when(!tiling.top, |d| d.pt(px(SHADOW)))
					.when(!tiling.bottom, |d| d.pb(px(SHADOW)))
					.when(!tiling.left, |d| d.pl(px(SHADOW)))
					.when(!tiling.right, |d| d.pr(px(SHADOW)))
					// Show the resize pointer over the frame strip.
					.child(
						canvas(
							|_, window, _| {
								let size = window.window_bounds().get_bounds().size;
								window.insert_hitbox(
									Bounds::new(point(px(0.), px(0.)), size),
									HitboxBehavior::Normal,
								)
							},
							move |_, hitbox, window, _| {
								let mouse = window.mouse_position();
								if let Some(edge) = grabbable_edge(mouse, tiling, window) {
									window.set_cursor_style(resize_cursor(edge), &hitbox);
								}
							},
						)
						.size_full()
						.absolute(),
					)
					.on_mouse_move(|_, window, _| window.refresh())
					.on_mouse_down(MouseButton::Left, move |event, window, _| {
						if let Some(edge) = grabbable_edge(event.position, tiling, window) {
							window.start_window_resize(edge);
						}
					}),
			})
			.child(content)
	}
}

/// The soft shadow around a floating window.
fn window_shadow() -> gpui::BoxShadow {
	gpui::BoxShadow {
		color: Hsla {
			h: 0.,
			s: 0.,
			l: 0.,
			a: 0.4,
		},
		blur_radius: px(SHADOW / 2.),
		spread_radius: px(0.),
		inset: false,
		offset: point(px(0.), px(0.)),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::size;

	fn edge_at(x: f32, y: f32) -> Option<ResizeEdge> {
		resize_edge(point(px(x), px(y)), px(10.), size(px(800.), px(600.)))
	}

	#[test]
	fn corners_win_over_sides() {
		assert_eq!(edge_at(2., 2.), Some(ResizeEdge::TopLeft));
		assert_eq!(edge_at(798., 2.), Some(ResizeEdge::TopRight));
		assert_eq!(edge_at(2., 598.), Some(ResizeEdge::BottomLeft));
		assert_eq!(edge_at(798., 598.), Some(ResizeEdge::BottomRight));
	}

	#[test]
	fn sides_and_middle() {
		assert_eq!(edge_at(400., 2.), Some(ResizeEdge::Top));
		assert_eq!(edge_at(400., 598.), Some(ResizeEdge::Bottom));
		assert_eq!(edge_at(2., 300.), Some(ResizeEdge::Left));
		assert_eq!(edge_at(798., 300.), Some(ResizeEdge::Right));
		assert_eq!(edge_at(400., 300.), None);
	}

	#[test]
	fn snapped_sides_cannot_be_grabbed() {
		let maximised = Tiling {
			top: true,
			bottom: true,
			left: true,
			right: true,
		};
		assert!(!edge_is_free(ResizeEdge::Left, maximised));
		let snapped_left = Tiling {
			left: true,
			..Tiling::default()
		};
		assert!(!edge_is_free(ResizeEdge::TopLeft, snapped_left));
		assert!(edge_is_free(ResizeEdge::Right, snapped_left));
		assert!(edge_is_free(ResizeEdge::Top, Tiling::default()));
	}
}
