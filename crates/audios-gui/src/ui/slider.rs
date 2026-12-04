//! A horizontal slider, used for volume and the seek bar.
//!
//! It has two parts:
//! - [`SliderState`] lives in its own entity and remembers the value, its range and whether
//!   it is being dragged. It sends a [`SliderEvent`] when the user moves it.
//! - [`Slider`] draws that state and turns mouse presses and drags into new values.
//!
//! ```ignore
//! let volume = cx.new(|_| SliderState::new().min(0.0).max(100.0).step(1.0));
//! cx.subscribe(&volume, |this, _, event: &SliderEvent, cx| { /* react */ }).detach();
//! // in render:
//! Slider::new(&self.volume)
//! ```

use gpui::{
	App, Bounds, Context, DispatchPhase, Entity, EventEmitter, InteractiveElement, IntoElement,
	MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderOnce, Styled, Window,
	canvas, div, prelude::FluentBuilder, px, relative,
};

use super::{ActiveTheme, h_flex};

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
		}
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

	/// Set the value from the mouse's x position, and report it if it changed.
	fn drag_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
		let left = f32::from(self.bounds.origin.x);
		let width = f32::from(self.bounds.size.width);
		let value = value_at(f32::from(x), left, width, self.min, self.max, self.step);
		if value != self.value {
			self.value = value;
			cx.emit(SliderEvent::Change(value));
			cx.notify();
		}
	}

	/// The mouse button went down on the slider: jump to that spot.
	fn press(&mut self, x: Pixels, cx: &mut Context<Self>) {
		self.drag = Some(Drag::new(f32::from(x)));
		self.drag_to(x, cx);
		cx.notify();
	}

	/// The mouse moved with the button held. Follows it only once it has moved far enough to
	/// be a drag, so a click doesn't wobble away from where it landed.
	fn follow(&mut self, x: Pixels, cx: &mut Context<Self>) {
		let Some(drag) = self.drag.as_mut() else {
			return;
		};
		if drag.follows(f32::from(x)) {
			self.drag_to(x, cx);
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

/// One press-and-drag on a slider.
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
	let raw = min + fraction * (max - min);
	let snapped = if step > 0.0 {
		min + ((raw - min) / step).round() * step
	} else {
		raw
	};
	snapped.clamp(min, max)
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
}

impl Slider {
	/// A slider showing `state`.
	pub fn new(state: &Entity<SliderState>) -> Self {
		Self {
			state: state.clone(),
			disabled: false,
		}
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
		let (bar, thumb) = (theme.primary, theme.foreground);
		let s = self.state.read(cx);
		let filled = fraction(s.value, s.min, s.max);
		let track = div()
			.relative()
			.w_full()
			.h(px(6.))
			.rounded_full()
			.bg(bar.opacity(0.2))
			// The part left of the handle.
			.child(
				div()
					.absolute()
					.left_0()
					.top_0()
					.h_full()
					.w(relative(filled))
					.rounded_full()
					.bg(bar),
			)
			// The round handle: a faint ring around a solid dot, centred on the value.
			.when(!self.disabled, |track| {
				track.child(
					div()
						.absolute()
						.top(px(-5.))
						.left(relative(filled))
						.ml(px(-8.))
						.size(px(16.))
						.p(px(1.))
						.rounded_full()
						.bg(bar.opacity(0.5))
						.child(div().size_full().rounded_full().bg(thumb)),
				)
			});

		let measure = self.state.clone();
		let follow = self.state.clone();
		let press = self.state.clone();
		h_flex()
			.relative()
			.w_full()
			.h(px(24.))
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
				slider.on_mouse_down(MouseButton::Left, move |event, window, cx| {
					press.update(cx, |s, cx| s.press(event.position.x, cx));
					// The press belongs to the slider: don't let it also start a window drag or
					// reach the panel underneath.
					cx.stop_propagation();
					window.refresh();
				})
			})
	}
}

/// Listen to every mouse move and release in the window, not just those over the slider, so a
/// drag keeps working when the mouse strays off it. They are added on every frame (GPUI clears
/// them each frame) and do nothing unless a press started on this slider, so even a click
/// released before the next frame is drawn is caught.
fn follow_mouse(state: &Entity<SliderState>, window: &mut Window) {
	let moving = state.clone();
	window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
		if phase == DispatchPhase::Bubble && event.pressed_button == Some(MouseButton::Left) {
			moving.update(cx, |s, cx| s.follow(event.position.x, cx));
			window.refresh();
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
	fn fraction_maps_the_range_to_0_to_1() {
		assert_eq!(fraction(25.0, 0.0, 100.0), 0.25);
		assert_eq!(fraction(-5.0, 0.0, 100.0), 0.0);
		assert_eq!(fraction(500.0, 0.0, 100.0), 1.0);
		assert_eq!(fraction(5.0, 5.0, 5.0), 0.0);
	}
}
