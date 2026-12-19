//! A slider, used for volume, the seek bar and the equalizer bands. Horizontal by default;
//! [`SliderState::vertical`] stands it upright, with the lowest value at the bottom.
//!
//! It has two parts:
//! - [`SliderState`] lives in its own entity and remembers the value, its range and whether
//!   it is being dragged. It sends a [`SliderEvent`] when the user moves it.
//! - [`Slider`] draws that state and turns mouse presses, drags and the scroll wheel into new
//!   values.
//!
//! ```ignore
//! let volume = cx.new(|_| SliderState::new().min(0.0).max(100.0).step(1.0));
//! cx.subscribe(&volume, |this, _, event: &SliderEvent, cx| { /* react */ }).detach();
//! // in render:
//! Slider::new(&self.volume)
//! ```

use std::time::Duration;

use gpui::{
	Animation, AnimationExt, AnyElement, App, Bounds, Context, DispatchPhase, Entity, EventEmitter,
	Hsla, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
	ParentElement, Pixels, Point, RenderOnce, ScrollDelta, Styled, Window, canvas, div,
	ease_in_out, prelude::FluentBuilder, px, relative,
};

use super::{ActiveTheme, h_flex, mix, rems_from_px, v_flex};

/// How long the filled part takes to fade when playback starts or pauses (the same as the
/// elapsed time's fade next to the seek bar).
const FILL_FADE: Duration = Duration::from_millis(400);

/// What a slider reports to whoever subscribes to its state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SliderEvent {
	/// The value changed while the mouse button is still held down.
	Change(f32),
	/// The mouse button was released; this is the final value.
	Release(f32),
}

/// A slider's value and range. Keep it in an entity (`cx.new(|_| SliderState::new())`) so the
/// slider remembers its value between frames.
pub struct SliderState {
	min: f32,
	max: f32,
	step: f32,
	value: f32,
	/// Set from mouse-down on the slider until the button is released.
	drag: Option<Drag>,
	/// Where the slider was drawn last frame, to turn mouse positions into values.
	bounds: Bounds<Pixels>,
	/// How much one notch of the mouse wheel moves the value. 0 turns the wheel off.
	wheel_step: f32,
	/// Scrolling not yet turned into a whole notch (touchpads scroll in small pieces).
	wheel_rest: f32,
	/// Upright, with `min` at the bottom, instead of left to right.
	vertical: bool,
}

impl Default for SliderState {
	fn default() -> Self {
		Self::new()
	}
}

impl SliderState {
	/// A slider from 0 to 100 in steps of 1, starting at 0.
	pub fn new() -> Self {
		Self {
			min: 0.0,
			max: 100.0,
			step: 1.0,
			value: 0.0,
			drag: None,
			bounds: Bounds::default(),
			wheel_step: 0.0,
			wheel_rest: 0.0,
			vertical: false,
		}
	}

	/// Stand the slider upright: `min` at the bottom, `max` at the top. It fills the height it
	/// is given.
	pub fn vertical(mut self) -> Self {
		self.vertical = true;
		self
	}

	/// The lowest value (slider at the far left).
	pub fn min(mut self, min: f32) -> Self {
		self.min = min;
		self
	}

	/// The highest value (slider at the far right).
	pub fn max(mut self, max: f32) -> Self {
		self.max = max;
		self
	}

	/// Values snap to multiples of `step` above `min`. Use 0 for no snapping.
	pub fn step(mut self, step: f32) -> Self {
		self.step = step;
		self
	}

	/// How much one notch of the mouse wheel moves the value (0, the default, turns it off).
	pub fn wheel_step(mut self, wheel_step: f32) -> Self {
		self.wheel_step = wheel_step;
		self
	}

	/// Change how much one wheel notch moves the value, e.g. when the track length changes.
	pub fn set_wheel_step(&mut self, wheel_step: f32) {
		self.wheel_step = wheel_step;
	}

	/// The starting value.
	pub fn default_value(mut self, value: f32) -> Self {
		self.value = value.clamp(self.min, self.max);
		self
	}

	/// The current value.
	pub fn value(&self) -> f32 {
		self.value
	}

	/// Move the slider from code (e.g. as the song plays). Sends no event.
	pub fn set_value(&mut self, value: f32, cx: &mut Context<Self>) {
		let value = value.clamp(self.min, self.max);
		if value != self.value {
			self.value = value;
			cx.notify();
		}
	}

	/// Move the value one step up or down from the keyboard. Reports the new value as final.
	pub fn nudge(&mut self, up: bool, cx: &mut Context<Self>) {
		let delta = if up { self.step } else { -self.step };
		let value = (self.value + delta).clamp(self.min, self.max);
		if value != self.value {
			self.value = value;
			cx.emit(SliderEvent::Release(value));
			cx.notify();
		}
	}

	/// How far `position` is along the slider from its low end (left, or bottom when
	/// vertical), and the slider's length, both in pixels.
	fn along(&self, position: Point<Pixels>) -> (f32, f32) {
		let b = self.bounds;
		if self.vertical {
			(f32::from(b.bottom() - position.y), f32::from(b.size.height))
		} else {
			(f32::from(position.x - b.origin.x), f32::from(b.size.width))
		}
	}

	/// Set the value from the mouse position, and report it if it changed.
	fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
		let (offset, length) = self.along(position);
		let value = value_at(offset, 0.0, length, self.min, self.max, self.step);
		if value != self.value {
			self.value = value;
			cx.emit(SliderEvent::Change(value));
			cx.notify();
		}
	}

	/// The mouse button went down on the slider: jump to that spot.
	fn press(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
		self.drag = Some(Drag::new(self.along(position).0));
		self.drag_to(position, cx);
		cx.notify();
	}

	/// The mouse moved with the button held. Follows it only once it has moved far enough to
	/// be a drag, so a click doesn't wobble away from where it landed.
	fn follow(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
		let offset = self.along(position).0;
		let Some(drag) = self.drag.as_mut() else {
			return;
		};
		if drag.follows(offset) {
			self.drag_to(position, cx);
		}
	}

	/// The mouse moved anywhere in the window. While the left button is held it drags (see
	/// [`SliderState::follow`]). If a drag is still recorded but the button is up, the
	/// mouse-up was lost (released outside the window, say), so end the drag now. Otherwise
	/// the slider would stay stuck in "dragging" and ignore the mouse wheel.
	fn mouse_moved(&mut self, position: Point<Pixels>, left_held: bool, cx: &mut Context<Self>) {
		if left_held {
			self.follow(position, cx);
		} else if drag_was_lost(self.drag.is_some(), left_held) {
			self.release(cx);
		}
	}

	/// The mouse wheel turned over the slider by `notches` (positive raises the value, see
	/// [`wheel_notches`]). Each whole notch moves the value by the wheel step and reports it as
	/// final.
	fn scroll(&mut self, notches: f32, cx: &mut Context<Self>) {
		// A drag in progress owns the value; don't fight it.
		if self.drag.is_some() || self.wheel_step <= 0.0 {
			return;
		}
		let total = self.wheel_rest + notches;
		let whole = total.trunc();
		self.wheel_rest = total - whole;
		if whole == 0.0 {
			return;
		}
		// Never move by less than one step, or snapping would put the value straight back.
		let by = whole * self.wheel_step.max(self.step);
		let value = snap(self.value + by, self.min, self.max, self.step);
		if value != self.value {
			self.value = value;
			cx.emit(SliderEvent::Release(value));
			cx.notify();
		}
	}

	/// The mouse button was released. Reports the final value once, if a press started here.
	fn release(&mut self, cx: &mut Context<Self>) {
		if self.drag.take().is_some() {
			cx.emit(SliderEvent::Release(self.value));
			cx.notify();
		}
	}
}

/// How far (in pixels) the mouse must move from where it was pressed before the slider follows
/// it. Hands are rarely perfectly still while clicking; without this, a click could nudge the
/// value by a step or two just after landing.
const DRAG_THRESHOLD: f32 = 4.0;

/// Whether a recorded drag is stale: the slider thinks it is being dragged, but the left
/// button is no longer held, so the mouse-up never arrived.
fn drag_was_lost(dragging: bool, left_held: bool) -> bool {
	dragging && !left_held
}

/// One press-and-drag on a slider. Positions are measured along the slider (see
/// [`SliderState::along`]), so this works the same either way up.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drag {
	/// Where the mouse went down.
	press_x: f32,
	/// Whether the mouse has moved far enough to count as a drag.
	started: bool,
}

impl Drag {
	fn new(press_x: f32) -> Self {
		Self {
			press_x,
			started: false,
		}
	}

	/// Whether the slider should follow the mouse at `x`. False until the mouse has moved
	/// [`DRAG_THRESHOLD`] pixels from the press; true from then on.
	fn follows(&mut self, x: f32) -> bool {
		if !self.started && (x - self.press_x).abs() >= DRAG_THRESHOLD {
			self.started = true;
		}
		self.started
	}
}

/// Lets other code subscribe to the slider's events with `cx.subscribe(&state, ...)`.
impl EventEmitter<SliderEvent> for SliderState {}

/// The value for a mouse at `x`, on a slider whose track starts at `left` and is `width` wide.
/// Positions past either end give `min` or `max`; the result snaps to `step`.
fn value_at(x: f32, left: f32, width: f32, min: f32, max: f32, step: f32) -> f32 {
	if width <= 0.0 || max <= min {
		return min;
	}
	let fraction = ((x - left) / width).clamp(0.0, 1.0);
	snap(min + fraction * (max - min), min, max, step)
}

/// `raw` snapped to the nearest multiple of `step` above `min`, kept within `min..=max`.
fn snap(raw: f32, min: f32, max: f32, step: f32) -> f32 {
	let snapped = if step > 0.0 {
		min + ((raw - min) / step).round() * step
	} else {
		raw
	};
	snapped.clamp(min, max)
}

/// How many pixels of smooth (touchpad) scrolling count as one wheel notch.
const PIXELS_PER_NOTCH: f32 = 20.0;

/// How many lines GPUI reports for one notch of a mouse wheel on Linux.
const LINES_PER_NOTCH: f32 = 3.0;

/// How many wheel notches a scroll event is worth; positive raises the slider's value.
///
/// The sign is the reverse of the one GPUI reports, which gave the opposite of the direction
/// we want (checked by hand on KDE Plasma, Wayland).
///
/// A mouse wheel reports lines: GPUI gives 3 per notch, and the desktop's own scroll speed
/// setting (KDE's "Scrolling speed") can multiply that further. So one event never counts as
/// more than one notch, and the slider moves the same amount whatever that setting is. A
/// high-resolution wheel sends fractions of a notch, which still add up. A touchpad reports
/// pixels, which are converted.
fn wheel_notches(delta: &ScrollDelta) -> f32 {
	match delta {
		ScrollDelta::Lines(lines) => (-lines.y / LINES_PER_NOTCH).clamp(-1.0, 1.0),
		ScrollDelta::Pixels(pixels) => -f32::from(pixels.y) / PIXELS_PER_NOTCH,
	}
}

/// How far along the track `value` is, from 0.0 (left) to 1.0 (right).
fn fraction(value: f32, min: f32, max: f32) -> f32 {
	if max <= min {
		return 0.0;
	}
	((value - min) / (max - min)).clamp(0.0, 1.0)
}

/// Draws a [`SliderState`] and lets the user drag it.
#[derive(IntoElement)]
pub struct Slider {
	state: Entity<SliderState>,
	disabled: bool,
	/// `Some(playing)`: the filled part dims while not playing. `None`: it never dims.
	playing: Option<bool>,
}

impl Slider {
	/// A slider showing `state`.
	pub fn new(state: &Entity<SliderState>) -> Self {
		Self {
			state: state.clone(),
			disabled: false,
			playing: None,
		}
	}

	/// Makes the filled part fade halfway between its colour and the unfilled part's when
	/// `playing` is false, and back when it is true (like the seek bar's elapsed time).
	pub fn dim_unless_playing(mut self, playing: bool) -> Self {
		self.playing = Some(playing);
		self
	}

	/// A disabled slider shows its value but has no handle and ignores the mouse.
	pub fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}
}

impl RenderOnce for Slider {
	fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
		let theme = cx.theme();
		let (bar, thumb, rest) = (theme.primary, theme.foreground, theme.primary_track);
		let s = self.state.read(cx);
		let filled = fraction(s.value, s.min, s.max);
		let track = if s.vertical {
			vertical_track(filled, bar, rest, thumb, self.disabled)
		} else {
			horizontal_track(filled, bar, rest, thumb, self.disabled, self.playing)
		};
		let slider = if s.vertical {
			v_flex()
				.relative()
				.h_full()
				.w(rems_from_px(24.))
				.items_center()
		} else {
			h_flex().relative().w_full().h(rems_from_px(24.))
		};

		let measure = self.state.clone();
		let follow = self.state.clone();
		let press = self.state.clone();
		let wheel = self.state.clone();
		slider
			.child(track)
			// An invisible layer that records where the slider is on screen and, while
			// dragging, follows the mouse even when it leaves the slider.
			.child(
				canvas(
					move |bounds, _, cx| measure.update(cx, |s, _| s.bounds = bounds),
					move |_, _, window, _| follow_mouse(&follow, window),
				)
				.absolute()
				.size_full(),
			)
			.when(!self.disabled, |slider| {
				slider
					.on_mouse_down(MouseButton::Left, move |event, window, cx| {
						press.update(cx, |s, cx| s.press(event.position, cx));
						// The press belongs to the slider: don't let it also start a window drag or
						// reach the panel underneath.
						cx.stop_propagation();
						window.refresh();
					})
					.on_scroll_wheel(move |event, window, cx| {
						let notches = wheel_notches(&event.delta);
						wheel.update(cx, |s, cx| s.scroll(notches, cx));
						// The wheel was meant for the slider, not for a panel scrolling behind it.
						cx.stop_propagation();
						window.refresh();
					})
			})
	}
}

/// The round handle: a faint ring around a solid dot. 16 pixels across at the default size.
fn handle(bar: Hsla, thumb: Hsla) -> gpui::Div {
	div()
		.absolute()
		.size(rems_from_px(16.))
		.p(px(1.))
		.rounded_full()
		.bg(bar.opacity(0.5))
		.child(div().size_full().rounded_full().bg(thumb))
}

/// A left-to-right track, filled up to `filled` (0.0 to 1.0), with the handle on the value.
fn horizontal_track(
	filled: f32,
	bar: Hsla,
	rest: Hsla,
	thumb: Hsla,
	disabled: bool,
	playing: Option<bool>,
) -> AnyElement {
	let fill = div()
		.absolute()
		.left_0()
		.top_0()
		.h_full()
		.w(relative(filled))
		.rounded_full()
		.bg(bar);
	// Dimmed is halfway between the bar and the unplayed track.
	let dimmed = mix(bar, rest, 0.5);
	let fill = match playing {
		None => fill.into_any_element(),
		Some(playing) => {
			let (from, to) = if playing {
				(dimmed, bar)
			} else {
				(bar, dimmed)
			};
			// A new id on each play/pause switch restarts the fade from the other colour; the
			// position moving every frame keeps the same id, so it doesn't.
			fill.with_animation(
				("slider-fill-fade", usize::from(playing)),
				Animation::new(FILL_FADE).with_easing(ease_in_out),
				move |d, progress| d.bg(mix(from, to, progress)),
			)
			.into_any_element()
		}
	};
	div()
		.relative()
		.w_full()
		.h(rems_from_px(6.))
		.rounded_full()
		.bg(rest)
		// The part left of the handle.
		.child(fill)
		// Centred on the value: start at the value, then move back half the handle's width.
		.when(!disabled, |track| {
			track.child(
				handle(bar, thumb)
					.top(rems_from_px(-5.))
					.left(relative(filled))
					.ml(rems_from_px(-8.)),
			)
		})
		.into_any_element()
}

/// A bottom-to-top track, filled up to `filled` (0.0 to 1.0), with the handle on the value.
fn vertical_track(filled: f32, bar: Hsla, rest: Hsla, thumb: Hsla, disabled: bool) -> AnyElement {
	div()
		.relative()
		.h_full()
		.w(rems_from_px(6.))
		.rounded_full()
		.bg(rest)
		// The part below the handle.
		.child(
			div()
				.absolute()
				.left_0()
				.bottom_0()
				.w_full()
				.h(relative(filled))
				.rounded_full()
				.bg(bar),
		)
		.when(!disabled, |track| {
			track.child(
				handle(bar, thumb)
					.left(rems_from_px(-5.))
					.bottom(relative(filled))
					.mb(rems_from_px(-8.)),
			)
		})
		.into_any_element()
}

/// Listen to every mouse move and release in the window, not just those over the slider, so a
/// drag keeps working when the mouse strays off it. They are added on every frame (GPUI clears
/// them each frame) and do nothing unless a press started on this slider, so even a click
/// released before the next frame is drawn is caught.
fn follow_mouse(state: &Entity<SliderState>, window: &mut Window) {
	let moving = state.clone();
	window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
		if phase == DispatchPhase::Bubble {
			let left_held = event.pressed_button == Some(MouseButton::Left);
			let dragging = moving.read(cx).drag.is_some();
			// Plain mouse moves with no drag involved change nothing: skip the redraw.
			if left_held || dragging {
				moving.update(cx, |s, cx| s.mouse_moved(event.position, left_held, cx));
				window.refresh();
			}
		}
	});
	let releasing = state.clone();
	window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
		if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
			releasing.update(cx, |s, cx| s.release(cx));
			window.refresh();
		}
	});
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_drag_with_the_button_up_is_stale() {
		assert!(drag_was_lost(true, false));
		assert!(!drag_was_lost(true, true), "still dragging");
		assert!(!drag_was_lost(false, false), "nothing to end");
	}

	#[test]
	fn small_wobbles_after_a_click_are_ignored() {
		let mut drag = Drag::new(100.0);
		assert!(!drag.follows(101.5));
		assert!(!drag.follows(97.0));
	}

	#[test]
	fn a_real_drag_is_followed_from_then_on() {
		let mut drag = Drag::new(100.0);
		assert!(drag.follows(105.0));
		// Once started, even moving back near the press point keeps following.
		assert!(drag.follows(100.5));
	}

	#[test]
	fn middle_of_the_track_is_the_middle_value() {
		assert_eq!(value_at(150.0, 100.0, 100.0, 0.0, 100.0, 1.0), 50.0);
	}

	#[test]
	fn positions_past_the_ends_clamp() {
		assert_eq!(value_at(0.0, 100.0, 100.0, 0.0, 100.0, 1.0), 0.0);
		assert_eq!(value_at(999.0, 100.0, 100.0, 0.0, 100.0, 1.0), 100.0);
	}

	#[test]
	fn values_snap_to_the_step() {
		// 33.3% of 0..100 snaps to 33 with step 1, and to 30 with step 10.
		assert_eq!(value_at(133.3, 100.0, 100.0, 0.0, 100.0, 1.0), 33.0);
		assert_eq!(value_at(133.3, 100.0, 100.0, 0.0, 100.0, 10.0), 30.0);
	}

	#[test]
	fn zero_step_means_no_snapping() {
		let v = value_at(133.0, 100.0, 100.0, 0.0, 1.0, 0.0);
		assert!((v - 0.33).abs() < 1e-5);
	}

	#[test]
	fn a_track_with_no_width_gives_the_minimum() {
		assert_eq!(value_at(50.0, 0.0, 0.0, 10.0, 20.0, 1.0), 10.0);
	}

	#[test]
	fn snap_rounds_to_the_step_and_clamps() {
		assert_eq!(snap(47.4, 0.0, 100.0, 5.0), 45.0);
		assert_eq!(snap(47.6, 0.0, 100.0, 5.0), 50.0);
		assert_eq!(snap(120.0, 0.0, 100.0, 5.0), 100.0);
		assert_eq!(snap(-3.0, 0.0, 100.0, 5.0), 0.0);
	}

	#[test]
	fn a_wheel_notch_is_three_lines_or_twenty_pixels() {
		use gpui::point;
		// GPUI's sign is reversed: a negative delta raises the value.
		assert_eq!(wheel_notches(&ScrollDelta::Lines(point(0.0, -3.0))), 1.0);
		assert_eq!(wheel_notches(&ScrollDelta::Lines(point(0.0, 3.0))), -1.0);
		// A high-resolution wheel's quarter notch.
		assert_eq!(wheel_notches(&ScrollDelta::Lines(point(0.0, -0.75))), 0.25);
		assert_eq!(
			wheel_notches(&ScrollDelta::Pixels(point(px(0.), px(-40.)))),
			2.0
		);
	}

	#[test]
	fn a_faster_desktop_scroll_speed_still_moves_one_notch() {
		use gpui::point;
		// KDE's scroll speed at 3x turns one notch into 9 lines.
		assert_eq!(wheel_notches(&ScrollDelta::Lines(point(0.0, -9.0))), 1.0);
		assert_eq!(wheel_notches(&ScrollDelta::Lines(point(0.0, 9.0))), -1.0);
	}

	#[test]
	fn a_vertical_slider_measures_from_the_bottom() {
		use gpui::{point, size};
		let mut slider = SliderState::new().vertical();
		slider.bounds = Bounds::new(point(px(10.), px(100.)), size(px(24.), px(200.)));
		// The bottom edge is the low end, the top edge the high end, whatever the x position.
		assert_eq!(slider.along(point(px(0.), px(300.))), (0.0, 200.0));
		assert_eq!(slider.along(point(px(99.), px(100.))), (200.0, 200.0));
		assert_eq!(slider.along(point(px(10.), px(250.))), (50.0, 200.0));

		let mut flat = SliderState::new();
		flat.bounds = slider.bounds;
		assert_eq!(flat.along(point(px(16.), px(0.))), (6.0, 24.0));
	}

	#[test]
	fn fraction_maps_the_range_to_0_to_1() {
		assert_eq!(fraction(25.0, 0.0, 100.0), 0.25);
		assert_eq!(fraction(-5.0, 0.0, 100.0), 0.0);
		assert_eq!(fraction(500.0, 0.0, 100.0), 1.0);
		assert_eq!(fraction(5.0, 5.0, 5.0), 0.0);
	}
}
