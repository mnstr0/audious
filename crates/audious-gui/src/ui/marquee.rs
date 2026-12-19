//! A cell for text that may be wider than the room it has. While it is drawn, text that doesn't
//! fit slides to its end and back again, so the whole name can be read. A looping cell
//! ([`looping_marquee`]) instead keeps sliding the same way, with a second copy following the
//! first.

use gpui::{
	AnyElement, App, Bounds, ContentMask, Display, Element, ElementId, GlobalElementId,
	InspectorElementId, IntoElement, LayoutId, Overflow, Pixels, Position, Style, Window, point,
	px,
};
use std::time::{Duration, Instant};

/// How fast the text slides, in pixels per second.
const SPEED: f32 = 30.0;
/// How long the text waits after the row is hovered or highlighted, before its first slide.
const FIRST_WAIT: Duration = Duration::from_millis(700);
/// How long the text rests at each end between slides.
const PAUSE: Duration = Duration::from_millis(1400);
/// How often the text is redrawn while it moves (about 30 times a second: one pixel a step at
/// [`SPEED`]). Redrawing on every screen refresh instead rebuilt the whole list each time and
/// cost about half a CPU core for as long as a long name was highlighted.
const MOVE_STEP: Duration = Duration::from_millis(33);
/// In a looping cell, the space between the end of the text and the start of its copy.
const LOOP_GAP: f32 = 48.0;

/// Wraps `child` (the text, which must not wrap or shrink) in a cell that takes the free space
/// of its row and clips what doesn't fit. `started` is when the sliding began. `id` must differ
/// between the sliding cells of one row.
pub fn marquee(id: impl Into<ElementId>, child: impl IntoElement, started: Instant) -> Marquee {
	Marquee {
		id: id.into(),
		child: child.into_any_element(),
		copy: None,
		started,
		passes: None,
	}
}

/// Like [`marquee`], but text that doesn't fit loops instead of sliding back: it slides left
/// until `copy` (the same text, drawn again a gap behind it) has taken its place, rests, and
/// slides on. `copy` is only drawn while the text doesn't fit.
pub fn looping_marquee(
	id: impl Into<ElementId>,
	child: impl IntoElement,
	copy: impl IntoElement,
	started: Instant,
) -> Marquee {
	Marquee {
		copy: Some(copy.into_any_element()),
		..marquee(id, child, started)
	}
}

/// See [`marquee`] and [`looping_marquee`].
pub struct Marquee {
	/// Names the cell, so it can remember when its next redraw is due between frames.
	id: ElementId,
	child: AnyElement,
	/// The second copy of the text, for a looping cell.
	copy: Option<AnyElement>,
	started: Instant,
	/// How many times the text slides to its end and back before it rests at its start for
	/// good. `None`: it keeps sliding for as long as it is drawn.
	passes: Option<u32>,
}

impl Marquee {
	/// Stop sliding after `passes` trips to the end and back (`None`: never stop), so a cell
	/// that stays on screen for a long time doesn't keep redrawing its view. Only for a
	/// [`marquee`]; a [`looping_marquee`] ignores it.
	pub fn passes(mut self, passes: Option<u32>) -> Self {
		self.passes = passes;
		self
	}
}

impl IntoElement for Marquee {
	type Element = Self;

	fn into_element(self) -> Self {
		self
	}
}

impl Element for Marquee {
	/// The layout of the text inside the cell.
	type RequestLayoutState = LayoutId;
	type PrepaintState = ();

	fn id(&self) -> Option<ElementId> {
		Some(self.id.clone())
	}

	fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
		None
	}

	fn request_layout(
		&mut self,
		_: Option<&GlobalElementId>,
		_: Option<&InspectorElementId>,
		window: &mut Window,
		cx: &mut App,
	) -> (LayoutId, LayoutId) {
		let child = self.child.request_layout(window, cx);
		let mut children = vec![child];
		if let Some(copy) = &mut self.copy {
			// Taken out of the flow (`Absolute`), so the copy doesn't make the cell want to be
			// twice as wide. It is moved into place in `prepaint`.
			let copy = copy.request_layout(window, cx);
			let style = Style {
				position: Position::Absolute,
				..Style::default()
			};
			children.push(window.request_layout(style, [copy], cx));
		}
		let mut style = Style {
			display: Display::Flex,
			flex_grow: 1.0,
			flex_shrink: 1.0,
			..Style::default()
		};
		style.min_size.width = px(0.).into();
		style.overflow.x = Overflow::Hidden;
		(window.request_layout(style, children, cx), child)
	}

	fn prepaint(
		&mut self,
		id: Option<&GlobalElementId>,
		_: Option<&InspectorElementId>,
		bounds: Bounds<Pixels>,
		child: &mut LayoutId,
		window: &mut Window,
		cx: &mut App,
	) {
		let width = window.layout_bounds(*child).size.width;
		let overflow = width - bounds.size.width;
		if overflow <= px(0.) {
			// It fits: no sliding, and no copy to draw.
			self.copy = None;
			self.child.prepaint(window, cx);
			return;
		}
		// Keep drawing, so the text keeps moving while the mouse is still.
		let elapsed = self.started.elapsed();
		let shift = match &mut self.copy {
			// Done with its passes: it rests at its start and asks for no more redraws.
			None if slid_enough(elapsed, f32::from(overflow), self.passes) => 0.0,
			None => {
				if let Some(id) = id {
					redraw_in(id, next_redraw(elapsed, f32::from(overflow)), window, cx);
				}
				slide(elapsed, f32::from(overflow))
			}
			Some(copy) => {
				let distance = f32::from(width) + LOOP_GAP;
				if let Some(id) = id {
					redraw_in(id, next_loop_redraw(elapsed, distance), window, cx);
				}
				let shift = loop_slide(elapsed, distance);
				window.with_element_offset(point(px(distance - shift), px(0.)), |window| {
					copy.prepaint(window, cx)
				});
				shift
			}
		};
		window.with_element_offset(point(px(-shift), px(0.)), |window| {
			self.child.prepaint(window, cx)
		});
	}

	fn paint(
		&mut self,
		_: Option<&GlobalElementId>,
		_: Option<&InspectorElementId>,
		bounds: Bounds<Pixels>,
		_: &mut LayoutId,
		_: &mut (),
		window: &mut Window,
		cx: &mut App,
	) {
		window.with_content_mask(Some(ContentMask { bounds }), |window| {
			self.child.paint(window, cx);
			if let Some(copy) = &mut self.copy {
				copy.paint(window, cx);
			}
		});
	}
}

/// Asks for the view to be drawn again after `wait`, unless a timer that fires no later than that
/// is already waiting for this cell (`id`). Without that check, every redraw for another reason
/// would start one more timer, and each timer would keep its own chain of redraws going.
fn redraw_in(id: &GlobalElementId, wait: Duration, window: &mut Window, cx: &mut App) {
	let due = Instant::now() + wait;
	window.with_element_state(id, |pending: Option<Instant>, window| {
		if let Some(pending) = pending
			&& pending > Instant::now()
			&& pending <= due
		{
			return ((), pending);
		}
		let view = window.current_view();
		window
			.spawn(cx, async move |cx| {
				cx.background_executor().timer(wait).await;
				cx.update(|_, cx| cx.notify(view)).ok();
			})
			.detach();
		((), due)
	});
}

/// How long until the text, `elapsed` after sliding began and `overflow` pixels wider than its
/// cell, needs drawing again: the next [`MOVE_STEP`] beat while it moves, or the end of the
/// current rest while it waits at either end, so a resting name costs nothing.
///
/// The beats are counted from when the sliding began, which all sliding cells of one row
/// share. So their timers go off together and the row is redrawn once per beat, not once per
/// cell, and each step moves the text the same distance.
fn next_redraw(elapsed: Duration, overflow: f32) -> Duration {
	let Some(moving) = elapsed.checked_sub(FIRST_WAIT) else {
		return FIRST_WAIT - elapsed;
	};
	let travel = Duration::from_secs_f32(overflow / SPEED);
	let cycle = (travel + PAUSE) * 2;
	let t = Duration::from_secs_f64(moving.as_secs_f64() % cycle.as_secs_f64());
	if t < travel || (t >= travel + PAUSE && t < travel * 2 + PAUSE) {
		let into_beat = moving.as_nanos() % MOVE_STEP.as_nanos();
		// `into_beat` is below one beat, which fits in a u64 many times over.
		MOVE_STEP - Duration::from_nanos(into_beat as u64)
	} else if t < travel + PAUSE {
		travel + PAUSE - t
	} else {
		cycle - t
	}
}

/// How many pixels the text has slid left after `elapsed`, when it is `overflow` pixels wider
/// than its cell: wait `FIRST_WAIT`, then slide to the end, rest, slide back, rest, and repeat.
fn slide(elapsed: Duration, overflow: f32) -> f32 {
	let Some(moving) = elapsed.checked_sub(FIRST_WAIT) else {
		return 0.0;
	};
	let travel = Duration::from_secs_f32(overflow / SPEED);
	let cycle = (travel + PAUSE) * 2;
	let t = Duration::from_secs_f64(moving.as_secs_f64() % cycle.as_secs_f64());
	if t < travel {
		t.as_secs_f32() * SPEED
	} else if t < travel + PAUSE {
		overflow
	} else if t < travel * 2 + PAUSE {
		overflow - (t - travel - PAUSE).as_secs_f32() * SPEED
	} else {
		0.0
	}
}

/// Whether text `overflow` pixels wider than its cell has made all of its `passes` (trips to
/// its end and back) by `elapsed` after sliding began. Each trip ends resting at the start, so
/// the text stops exactly where it began. Always `false` when `passes` is `None`.
fn slid_enough(elapsed: Duration, overflow: f32, passes: Option<u32>) -> bool {
	let (Some(passes), Some(moving)) = (passes, elapsed.checked_sub(FIRST_WAIT)) else {
		return false;
	};
	let travel = Duration::from_secs_f32(overflow / SPEED);
	let cycle = (travel + PAUSE) * 2;
	moving >= cycle * passes
}

/// The time one lap of a looping cell takes: sliding `distance` pixels (the text's width plus
/// [`LOOP_GAP`]), then resting for [`PAUSE`].
fn loop_lap(distance: f32) -> (Duration, Duration) {
	let travel = Duration::from_secs_f32(distance / SPEED);
	(travel, travel + PAUSE)
}

/// How many pixels a looping cell's text has slid left after `elapsed`, when the copy that
/// follows it starts `distance` pixels further on: wait `FIRST_WAIT`, slide until the copy is
/// where the text began (which looks the same as 0), rest, and repeat.
fn loop_slide(elapsed: Duration, distance: f32) -> f32 {
	let Some(moving) = elapsed.checked_sub(FIRST_WAIT) else {
		return 0.0;
	};
	let (travel, lap) = loop_lap(distance);
	let t = Duration::from_secs_f64(moving.as_secs_f64() % lap.as_secs_f64());
	if t < travel {
		t.as_secs_f32() * SPEED
	} else {
		0.0
	}
}

/// Like [`next_redraw`], for a looping cell (see [`loop_slide`]).
fn next_loop_redraw(elapsed: Duration, distance: f32) -> Duration {
	let Some(moving) = elapsed.checked_sub(FIRST_WAIT) else {
		return FIRST_WAIT - elapsed;
	};
	let (travel, lap) = loop_lap(distance);
	let t = Duration::from_secs_f64(moving.as_secs_f64() % lap.as_secs_f64());
	if t < travel {
		let into_beat = moving.as_nanos() % MOVE_STEP.as_nanos();
		// `into_beat` is below one beat, which fits in a u64 many times over.
		MOVE_STEP - Duration::from_nanos(into_beat as u64)
	} else {
		lap - t
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const OVERFLOW: f32 = 2.0 * SPEED; // two seconds of travel

	#[test]
	fn waits_first_then_slides_to_the_end_and_back() {
		assert_eq!(slide(Duration::ZERO, OVERFLOW), 0.0, "waits at the start");
		assert_eq!(slide(FIRST_WAIT, OVERFLOW), 0.0, "still at the start");
		let mid = slide(FIRST_WAIT + Duration::from_secs(1), OVERFLOW);
		assert!((mid - SPEED).abs() < 0.1, "halfway after one second: {mid}");
		let end = slide(FIRST_WAIT + Duration::from_millis(2700), OVERFLOW);
		assert_eq!(end, OVERFLOW, "rests at the end");
		let back = slide(
			FIRST_WAIT + Duration::from_secs(2) + PAUSE + Duration::from_secs(1),
			OVERFLOW,
		);
		assert!((back - SPEED).abs() < 0.1, "halfway back: {back}");
	}

	#[test]
	fn limited_text_stops_after_its_passes() {
		let round = (Duration::from_secs(2) + PAUSE) * 2; // travel is 2 s
		// Still on its third trip just before the third round ends, done right after.
		assert!(!slid_enough(
			FIRST_WAIT + round * 3 - Duration::from_millis(1),
			OVERFLOW,
			Some(3)
		));
		assert!(slid_enough(FIRST_WAIT + round * 3, OVERFLOW, Some(3)));
		// It stops at its start, where the last round left it.
		assert_eq!(slide(FIRST_WAIT + round * 3, OVERFLOW), 0.0);
		// Without a limit it never stops.
		assert!(!slid_enough(FIRST_WAIT + round * 100, OVERFLOW, None));
	}

	#[test]
	fn later_rounds_rest_for_the_pause_not_the_first_wait() {
		let travel = Duration::from_secs(2);
		let round = (travel + PAUSE) * 2;
		let rest_at_start = FIRST_WAIT + round - PAUSE / 2;
		assert_eq!(
			slide(rest_at_start, OVERFLOW),
			0.0,
			"resting between rounds"
		);
		let moving_again = FIRST_WAIT + round + Duration::from_secs(1);
		assert!((slide(moving_again, OVERFLOW) - SPEED).abs() < 0.1);
	}

	#[test]
	fn resting_text_sleeps_until_it_moves_again() {
		let ms = Duration::from_millis;
		// Before the first slide: one wake-up, when it starts.
		assert_eq!(next_redraw(ms(200), OVERFLOW), FIRST_WAIT - ms(200));
		// Resting at the end (travel is 2 s): until the rest is over.
		let at_end = FIRST_WAIT + ms(2000) + ms(400);
		assert_eq!(next_redraw(at_end, OVERFLOW), PAUSE - ms(400));
		// Resting back at the start: until the next round begins.
		let round = (ms(2000) + PAUSE) * 2;
		let at_start = FIRST_WAIT + round - ms(300);
		let wait = next_redraw(at_start, OVERFLOW);
		assert!(wait > ms(299) && wait <= ms(300), "{wait:?}");
	}

	#[test]
	fn moving_text_redraws_about_30_times_a_second() {
		let ms = Duration::from_millis;
		// Sliding out, and sliding back: the wake-up lands on the next beat counted from the
		// start of the sliding, never more than one beat away.
		for moving in [ms(1000), ms(2000) + PAUSE + ms(1000), MOVE_STEP * 7] {
			let wait = next_redraw(FIRST_WAIT + moving, OVERFLOW);
			assert!(wait > Duration::ZERO && wait <= MOVE_STEP, "{wait:?}");
			let landing = (moving + wait).as_nanos();
			assert_eq!(landing % MOVE_STEP.as_nanos(), 0, "off the beat: {wait:?}");
		}
		// Well below screen refresh rates, yet about a pixel a step so it still looks smooth.
		assert!(MOVE_STEP >= ms(30));
		assert!(SPEED * MOVE_STEP.as_secs_f32() <= 1.5);
	}

	#[test]
	fn looping_text_waits_then_slides_one_way_and_starts_over() {
		let distance = 2.0 * SPEED; // two seconds of travel
		let ms = Duration::from_millis;
		assert_eq!(
			loop_slide(Duration::ZERO, distance),
			0.0,
			"waits at the start"
		);
		let mid = loop_slide(FIRST_WAIT + ms(1000), distance);
		assert!((mid - SPEED).abs() < 0.1, "halfway after one second: {mid}");
		let nearly = loop_slide(FIRST_WAIT + ms(1990), distance);
		assert!(
			nearly > distance - 1.0,
			"almost a whole lap, never back: {nearly}"
		);
		// The copy is now where the text began, which looks the same as no slide at all.
		assert_eq!(loop_slide(FIRST_WAIT + ms(2000), distance), 0.0);
		assert_eq!(loop_slide(FIRST_WAIT + ms(2000) + PAUSE / 2, distance), 0.0);
		let next_lap = loop_slide(FIRST_WAIT + ms(2000) + PAUSE + ms(1000), distance);
		assert!((next_lap - SPEED).abs() < 0.1, "second lap: {next_lap}");
	}

	#[test]
	fn looping_text_sleeps_while_it_rests() {
		let distance = 2.0 * SPEED;
		let ms = Duration::from_millis;
		assert_eq!(next_loop_redraw(ms(200), distance), FIRST_WAIT - ms(200));
		let moving = next_loop_redraw(FIRST_WAIT + ms(500), distance);
		assert!(moving > Duration::ZERO && moving <= MOVE_STEP, "{moving:?}");
		let resting = FIRST_WAIT + ms(2000) + ms(400);
		assert_eq!(next_loop_redraw(resting, distance), PAUSE - ms(400));
	}
}
