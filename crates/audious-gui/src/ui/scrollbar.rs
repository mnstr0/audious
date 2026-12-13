//! A scrollbar for a [`UniformListScrollHandle`] list (the playlist and the library), or for
//! any scrolling `div` that tracks a [`ScrollHandle`] (the licence texts popup).
//!
//! It is laid over the right edge of the list. The thumb is as tall as the share of the list
//! that is visible, so it shrinks as the list grows ("dynamic"), and the whole bar disappears
//! when everything fits. It uses the faded accent colour of the unplayed part of the seek bar
//! and the volume slider.
//!
//! ```ignore
//! div().relative().flex_1()
//!     .child(uniform_list(...).track_scroll(handle.clone()).size_full())
//!     .child(Scrollbar::new("library-scrollbar", &handle, &dragging))
//!
//! div().relative().h(px(400.))
//!     .child(div().id("texts").size_full().overflow_y_scroll().track_scroll(&scroll)...)
//!     .child(Scrollbar::for_scroll_handle("texts-scrollbar", &scroll, &dragging))
//! ```

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
	Animation, AnimationExt, App, Bounds, DispatchPhase, Div, ElementId, Entity, HitboxBehavior,
	Hsla, InteractiveElement, IntoElement, MouseButton, MouseExitEvent, MouseMoveEvent,
	MouseUpEvent, ParentElement, Pixels, RenderOnce, ScrollHandle, ScrollWheelEvent, Styled,
	UniformListScrollHandle, Window, canvas, div, point, px,
};

use super::ActiveTheme;

/// How wide the clickable strip is, in pixels.
const BAR_WIDTH: f32 = 16.0;

/// How far the thumb's centre sits from the right edge, in pixels. Kept apart from
/// [`BAR_WIDTH`] so widening the hover strip doesn't move the thumb.
const THUMB_CENTRE: f32 = 5.0;

/// How wide the thumb is while the bar is showing, in pixels.
const THUMB_WIDTH: f32 = 6.0;

/// How wide the thumb is while the mouse is right over the strip (or holding it), in pixels.
const HOVER_THUMB_WIDTH: f32 = 9.0;

/// How wide the thumb is while faded away, in pixels. It grows as it appears.
const THIN_THUMB_WIDTH: f32 = 2.0;

/// How strong the thumb's colour is while the mouse is on the strip or holding it, from 0.0 to
/// 1.0. Stronger than the faded accent the thumb normally has.
const HOVER_ALPHA: f32 = 0.55;

/// How strong the groove the thumb slides in is, compared with the thumb itself (0.0 to 1.0).
const RUT_SHARE: f32 = 0.4;

/// How long the bar takes to fade in or out.
const FADE: Duration = Duration::from_millis(150);

/// The "fade" used before the mouse has been over the list: short enough to look instant.
/// Never zero: GPUI divides the time since an animation started by its length, and on a
/// clock that can read no time passed at all (as macOS's can) 0 / 0 isn't a number, which
/// makes GPUI's debug check panic ("delta should always be between 0 and 1").
const NO_FADE: Duration = Duration::from_millis(1);

/// How long a change of look takes: [`FADE`] once the mouse has been over the list
/// (`touched`), otherwise [`NO_FADE`].
fn fade_length(touched: bool) -> Duration {
	if touched { FADE } else { NO_FADE }
}

/// How long the list can go without the mouse moving or the wheel scrolling over it before
/// the bar fades away again.
const IDLE: Duration = Duration::from_millis(1200);

/// The shortest the thumb gets, so it stays easy to grab in a very long list.
const MIN_THUMB: f32 = 24.0;

/// Where the thumb sits: its distance from the top and its height, both in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Thumb {
	top: f32,
	len: f32,
}

/// The thumb for a list `viewport` pixels tall that can scroll `max_scroll` pixels, currently
/// scrolled down by `scrolled`. `None` when the list fits and there is nothing to scroll.
fn thumb_for(viewport: f32, max_scroll: f32, scrolled: f32) -> Option<Thumb> {
	if viewport <= 0.0 || max_scroll <= 0.0 {
		return None;
	}
	let content = viewport + max_scroll;
	let len = (viewport * viewport / content).clamp(MIN_THUMB.min(viewport), viewport);
	let progress = (scrolled / max_scroll).clamp(0.0, 1.0);
	Some(Thumb {
		top: progress * (viewport - len),
		len,
	})
}

/// How far the list must be scrolled for the thumb's top edge to sit `thumb_top` pixels down.
fn scroll_for_thumb_top(thumb_top: f32, viewport: f32, max_scroll: f32, thumb_len: f32) -> f32 {
	let room = viewport - thumb_len;
	if room <= 0.0 {
		return 0.0;
	}
	(thumb_top / room).clamp(0.0, 1.0) * max_scroll
}

/// What the scrollbar remembers between frames.
#[derive(Default)]
struct DragState {
	/// While dragging: how far below the thumb's top edge the mouse grabbed it.
	grab: Option<f32>,
	/// Whether the mouse is over the strip.
	hovered: bool,
	/// Whether the mouse moved or the wheel scrolled over the list recently (see [`IDLE`]).
	active: bool,
	/// When the mouse last moved or the wheel last scrolled over the list.
	last_activity: Option<Instant>,
	/// Whether the mouse has been over the list yet. Until then the bar is simply hidden,
	/// instead of fading out when the list first appears.
	touched: bool,
	/// How the thumb looks now (where the last fade was heading)...
	level: Level,
	/// ...and how it looked before that, which the current fade starts from.
	from: Level,
}

impl DragState {
	/// Whether the bar should be showing: the mouse moved or the wheel scrolled over the list
	/// lately, the mouse is over the strip, or the thumb is held.
	fn shown(&self) -> bool {
		self.active || self.hovered || self.grab.is_some()
	}

	/// Records whether the mouse is over the strip. Returns true if that changed, so the caller
	/// knows the bar needs redrawing.
	fn set_hovered(&mut self, hovered: bool) -> bool {
		if self.hovered == hovered {
			return false;
		}
		self.hovered = hovered;
		self.touched = true;
		true
	}

	/// The level the thumb should be heading for.
	fn target(&self) -> Level {
		if !self.shown() {
			Level::Hidden
		} else if self.hovered || self.grab.is_some() {
			Level::Big
		} else {
			Level::Shown
		}
	}
}

/// How prominent the thumb is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Level {
	/// Faded away: thin and see-through.
	#[default]
	Hidden,
	/// Showing, because the mouse moved or the wheel scrolled over the list.
	Shown,
	/// Showing and slightly wider, because the mouse is on the strip or holding the thumb.
	Big,
}

impl Level {
	/// How wide the thumb is at this level, in pixels.
	fn width(self) -> f32 {
		match self {
			Level::Hidden => THIN_THUMB_WIDTH,
			Level::Shown => THUMB_WIDTH,
			Level::Big => HOVER_THUMB_WIDTH,
		}
	}

	/// How strong the thumb's colour is at this level, from 0.0 (invisible) to 1.0. `base` is the
	/// strength of the theme's faded accent colour, which is what a showing thumb uses.
	fn alpha(self, base: f32) -> f32 {
		match self {
			Level::Hidden => 0.0,
			Level::Shown => base,
			Level::Big => base.max(HOVER_ALPHA),
		}
	}

	/// A name for the animation's id: each level gets its own, so changing level restarts it.
	fn name(self) -> &'static str {
		match self {
			Level::Hidden => "hidden",
			Level::Shown => "shown",
			Level::Big => "big",
		}
	}
}

/// Sets `element`'s width, position and colour for a fade `progress` of the way from the look
/// `from` to the look `to`. `share` scales the colour's strength: 1.0 for the thumb, less for
/// the groove behind it. Until the mouse has first been over the list (`touched`) the fade is
/// skipped and the end look is used at once.
fn styled_like_thumb(
	element: Div,
	from: Level,
	to: Level,
	color: Hsla,
	progress: f32,
	touched: bool,
	share: f32,
) -> Div {
	let progress = if touched { progress } else { 1.0 };
	let width = blend(from.width(), to.width(), progress);
	element
		.w(px(width))
		.right(px(THUMB_CENTRE - width / 2.0))
		.bg(Hsla {
			a: blend(from.alpha(color.a), to.alpha(color.a), progress) * share,
			..color
		})
}

/// The value `progress` of the way (0.0 to 1.0) from `from` to `to`.
fn blend(from: f32, to: f32, progress: f32) -> f32 {
	from + (to - from) * progress
}

/// The mouse moved or the wheel scrolled over the list: show the bar, and start a timer that
/// hides it again once neither has happened for [`IDLE`]. Only one timer runs at a time.
fn wake(state: &Entity<DragState>, cx: &mut App) {
	let start_timer = state.update(cx, |s, cx| {
		s.last_activity = Some(Instant::now());
		let was_active = s.active;
		if !was_active {
			s.active = true;
			s.touched = true;
			cx.notify();
		}
		!was_active
	});
	if !start_timer {
		return;
	}
	let state = state.clone();
	cx.spawn(async move |cx| {
		loop {
			cx.background_executor().timer(IDLE).await;
			let finished = state.update(cx, |s, cx| {
				let still = s.last_activity.is_some_and(|at| at.elapsed() < IDLE);
				if !still {
					s.active = false;
					cx.notify();
				}
				!still
			});
			// Stop when the bar was hidden, or the window is gone and the update failed.
			if finished.unwrap_or(true) {
				break;
			}
		}
	})
	.detach();
}

/// Record whether the mouse is over the strip, redrawing the bar only when that changed.
fn update_hover(state: &Entity<DragState>, hovered: bool, cx: &mut App) {
	state.update(cx, |s, cx| {
		if s.set_hovered(hovered) {
			// Without this the window isn't redrawn, and the bar wouldn't fade.
			cx.notify();
		}
	});
}

/// Scroll `base` so the thumb's top edge is at `thumb_top` pixels.
fn scroll_to_thumb_top(base: &ScrollHandle, thumb_top: f32) {
	let viewport = f32::from(base.bounds().size.height);
	let max_scroll = f32::from(base.max_offset().height);
	if let Some(thumb) = thumb_for(viewport, max_scroll, 0.0) {
		let scrolled = scroll_for_thumb_top(thumb_top, viewport, max_scroll, thumb.len);
		base.set_offset(point(base.offset().x, px(-scrolled)));
	}
}

/// A draggable scrollbar for a list or scrolling area.
#[derive(IntoElement)]
pub struct Scrollbar {
	id: ElementId,
	/// The scroll position, size and limits of what the bar scrolls. A `ScrollHandle` is a
	/// shared handle: clones all point at the same scroll state.
	scroll: ScrollHandle,
	dragging: Rc<Cell<bool>>,
}

impl Scrollbar {
	/// A scrollbar for `list`. `id` must be unique among the scrollbars in the window.
	///
	/// `dragging` is set to true while the thumb is held, so the list can stop highlighting the
	/// row under the mouse meanwhile. It is an `Rc<Cell<bool>>`: a shared, single-threaded
	/// box the list and the scrollbar both hold a handle to.
	pub fn new(
		id: impl Into<ElementId>,
		list: &UniformListScrollHandle,
		dragging: &Rc<Cell<bool>>,
	) -> Self {
		// A uniform list keeps its scroll state in a plain `ScrollHandle` inside its own
		// handle, created once with the list, so the bar can work with that alone.
		let scroll = list.0.borrow().base_handle.clone();
		Self::for_scroll_handle(id, &scroll, dragging)
	}

	/// A scrollbar for a scrolling `div` that calls `.track_scroll(scroll)`. Lay it over the
	/// area in a `relative()` parent, like the list version. `dragging` works as in [`new`].
	///
	/// [`new`]: Scrollbar::new
	pub fn for_scroll_handle(
		id: impl Into<ElementId>,
		scroll: &ScrollHandle,
		dragging: &Rc<Cell<bool>>,
	) -> Self {
		Self {
			id: id.into(),
			scroll: scroll.clone(),
			dragging: dragging.clone(),
		}
	}
}

impl RenderOnce for Scrollbar {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		let state = window.use_keyed_state(self.id.clone(), cx, |_, _| DragState::default());
		let base = self.scroll.clone();
		let viewport_bounds: Bounds<Pixels> = base.bounds();
		let viewport = f32::from(viewport_bounds.size.height);
		let max_scroll = f32::from(base.max_offset().height);
		let scrolled = -f32::from(base.offset().y);

		let Some(thumb) = thumb_for(viewport, max_scroll, scrolled) else {
			return div().into_any_element();
		};
		let color = cx.theme().primary_track;
		// If the target changed, remember where the fade now starts from. This only records
		// bookkeeping for drawing, so it doesn't ask for another redraw.
		let (from, to, touched) = state.update(cx, |s, _| {
			let target = s.target();
			if target != s.level {
				s.from = s.level;
				s.level = target;
			}
			(s.from, s.level, s.touched)
		});
		let fade = fade_length(touched);
		let top_of_list = viewport_bounds.top();

		let press_list = self.scroll.clone();
		let press_state = state.clone();
		let move_list = self.scroll.clone();
		let move_state = state.clone();
		let up_state = state.clone();
		let press_flag = self.dragging.clone();
		let up_flag = self.dragging;

		div()
			.id(self.id.clone())
			.absolute()
			.top_0()
			.right_0()
			.bottom_0()
			.w(px(BAR_WIDTH))
			// The rows under the strip get no hover or clicks, but the wheel still scrolls.
			.block_mouse_except_scroll()
			.on_mouse_down(MouseButton::Left, move |event, window, cx| {
				let y = f32::from(event.position.y - top_of_list);
				// Grabbing the thumb keeps it under the mouse; clicking the empty track
				// centres the thumb on the click.
				let on_thumb = y >= thumb.top && y <= thumb.top + thumb.len;
				let grab = if on_thumb {
					y - thumb.top
				} else {
					thumb.len / 2.0
				};
				press_flag.set(true);
				press_state.update(cx, |s, cx| {
					s.grab = Some(grab);
					cx.notify();
				});
				scroll_to_thumb_top(&press_list, y - grab);
				cx.stop_propagation();
				window.refresh();
			})
			// The groove the thumb slides in: full height, fainter than the thumb, and faded
			// and widened in step with it.
			.child(
				div()
					.absolute()
					.top_0()
					.bottom_0()
					.rounded_full()
					.with_animation(
						(ElementId::from((self.id.clone(), "rut")), to.name()),
						Animation::new(fade),
						move |rut, progress| {
							styled_like_thumb(rut, from, to, color, progress, touched, RUT_SHARE)
						},
					),
			)
			.child(
				div()
					.absolute()
					.top(px(thumb.top))
					.h(px(thumb.len))
					.rounded_full()
					.with_animation(
						// A new id each time the level changes, which restarts the fade.
						(self.id, to.name()),
						Animation::new(fade),
						move |thumb_div, progress| {
							styled_like_thumb(thumb_div, from, to, color, progress, touched, 1.0)
						},
					),
			)
			// An invisible layer the size of the strip. It tracks whether the mouse is over the
			// strip, and follows the mouse anywhere in the window while dragging.
			.child(
				canvas(
					// A hitbox reports whether the mouse is over the strip and nothing in front
					// of it (such as a dialog) is covering it.
					|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
					move |_, strip, window, _| {
						let move_state = move_state.clone();
						let move_list = move_list.clone();
						// GPUI's own `on_hover` only checks when the mouse moves inside the
						// window, so it never notices the mouse leaving the window (to another
						// display, say) and the bar would stay up. Track hovering here instead,
						// and clear it when the mouse leaves.
						let hover_state = move_state.clone();
						window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
							if phase == DispatchPhase::Bubble {
								let hovered = strip.is_hovered(window) && !cx.has_active_drag();
								update_hover(&hover_state, hovered, cx);
							}
						});
						let exit_state = move_state.clone();
						window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
							if phase == DispatchPhase::Bubble {
								update_hover(&exit_state, false, cx);
							}
						});
						let wake_state = move_state.clone();
						let list_bounds = move_list.clone();
						// Any mouse movement over the list brings the bar up.
						window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
							if phase == DispatchPhase::Capture
								&& list_bounds.bounds().contains(&event.position)
							{
								wake(&wake_state, cx);
							}
						});
						// So does scrolling the wheel over it, even with the mouse held still,
						// and the bar stays up for as long as the scrolling goes on.
						let wheel_state = move_state.clone();
						let wheel_bounds = move_list.clone();
						window.on_mouse_event(move |event: &ScrollWheelEvent, phase, _, cx| {
							if phase == DispatchPhase::Capture
								&& wheel_bounds.bounds().contains(&event.position)
							{
								wake(&wheel_state, cx);
							}
						});
						window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
							if phase != DispatchPhase::Bubble
								|| event.pressed_button != Some(MouseButton::Left)
							{
								return;
							}
							if let Some(grab) = move_state.read(cx).grab {
								let y = f32::from(event.position.y - top_of_list);
								scroll_to_thumb_top(&move_list, y - grab);
								window.refresh();
							}
						});
						let up_state = up_state.clone();
						window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
							if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
								up_flag.set(false);
								up_state.update(cx, |s, cx| {
									s.grab = None;
									cx.notify();
								});
							}
						});
					},
				)
				.absolute()
				.size_full(),
			)
			.into_any_element()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fades_are_never_zero_length() {
		// A zero-length animation crashed debug builds on macOS (see NO_FADE).
		assert!(!fade_length(false).is_zero());
		assert!(!fade_length(true).is_zero());
		assert!(fade_length(false) < fade_length(true));
	}

	#[test]
	fn blend_runs_from_start_to_end() {
		assert_eq!(blend(2.0, 10.0, 0.0), 2.0);
		assert_eq!(blend(2.0, 10.0, 0.5), 6.0);
		assert_eq!(blend(2.0, 10.0, 1.0), 10.0);
	}

	#[test]
	fn the_thumb_is_widest_when_hovered() {
		let mut state = DragState::default();
		assert_eq!(state.target(), Level::Hidden);
		state.active = true;
		assert_eq!(state.target(), Level::Shown);
		state.hovered = true;
		assert_eq!(state.target(), Level::Big);
		state.hovered = false;
		state.grab = Some(1.0);
		assert_eq!(state.target(), Level::Big);
		assert!(Level::Big.width() > Level::Shown.width());
		assert!(Level::Shown.width() > Level::Hidden.width());
	}

	#[test]
	fn the_thumb_is_strongest_when_hovered() {
		assert_eq!(Level::Hidden.alpha(0.2), 0.0);
		assert_eq!(Level::Shown.alpha(0.2), 0.2);
		assert_eq!(Level::Big.alpha(0.2), HOVER_ALPHA);
		// A theme whose faded accent is already stronger is never made weaker.
		assert_eq!(Level::Big.alpha(0.9), 0.9);
	}

	#[test]
	fn held_or_hovered_bars_are_shown() {
		let mut state = DragState::default();
		assert!(!state.shown());
		state.hovered = true;
		assert!(state.shown());
		state.hovered = false;
		state.active = true;
		assert!(state.shown());
		state.hovered = false;
		state.grab = Some(3.0);
		assert!(state.shown());
	}

	#[test]
	fn leaving_the_strip_lets_the_bar_fade() {
		let mut state = DragState::default();
		assert!(state.set_hovered(true));
		assert_eq!(state.target(), Level::Big);
		// Hovering again is no change, so nothing needs redrawing.
		assert!(!state.set_hovered(true));
		// The mouse leaves (for example out of the window): with no recent activity the bar
		// heads back to hidden.
		assert!(state.set_hovered(false));
		assert_eq!(state.target(), Level::Hidden);
		assert!(state.touched);
	}

	#[test]
	fn no_thumb_when_everything_fits() {
		assert_eq!(thumb_for(400.0, 0.0, 0.0), None);
		assert_eq!(thumb_for(0.0, 100.0, 0.0), None);
	}

	#[test]
	fn thumb_is_the_visible_share_of_the_list() {
		// 400 visible out of 1600 total: a quarter of the track.
		let thumb = thumb_for(400.0, 1200.0, 0.0).expect("list scrolls");
		assert_eq!(
			thumb,
			Thumb {
				top: 0.0,
				len: 100.0
			}
		);
	}

	#[test]
	fn thumb_reaches_the_bottom_at_the_end() {
		let thumb = thumb_for(400.0, 1200.0, 1200.0).expect("list scrolls");
		assert_eq!(thumb.top + thumb.len, 400.0);
	}

	#[test]
	fn thumb_never_gets_too_small() {
		let thumb = thumb_for(400.0, 400_000.0, 0.0).expect("list scrolls");
		assert_eq!(thumb.len, MIN_THUMB);
	}

	#[test]
	fn dragging_the_thumb_maps_back_to_a_scroll_position() {
		// Thumb of 100 in a 400 track: 300 pixels of room for 1200 pixels of scrolling.
		assert_eq!(scroll_for_thumb_top(150.0, 400.0, 1200.0, 100.0), 600.0);
		assert_eq!(scroll_for_thumb_top(-20.0, 400.0, 1200.0, 100.0), 0.0);
		assert_eq!(scroll_for_thumb_top(999.0, 400.0, 1200.0, 100.0), 1200.0);
	}
}
