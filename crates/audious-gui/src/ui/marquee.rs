//! A cell for text that may be wider than the room it has. While it is drawn, text that doesn't
//! fit slides to its end and back again, so the whole name can be read.

use gpui::{
	AnyElement, App, Bounds, ContentMask, Display, Element, ElementId, GlobalElementId,
	InspectorElementId, IntoElement, LayoutId, Overflow, Pixels, Style, Window, point, px,
};
use std::time::{Duration, Instant};

/// How fast the text slides, in pixels per second.
const SPEED: f32 = 30.0;
/// How long the text waits after the row is hovered or highlighted, before its first slide.
const FIRST_WAIT: Duration = Duration::from_millis(700);
/// How long the text rests at each end between slides.
const PAUSE: Duration = Duration::from_millis(1400);

/// Wraps `child` (the text, which must not wrap or shrink) in a cell that takes the free space
/// of its row and clips what doesn't fit. `started` is when the sliding began.
pub fn marquee(child: impl IntoElement, started: Instant) -> Marquee {
	Marquee {
		child: child.into_any_element(),
		started,
	}
}

/// See [`marquee`].
pub struct Marquee {
	child: AnyElement,
	started: Instant,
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
		None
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
		let mut style = Style {
			display: Display::Flex,
			flex_grow: 1.0,
			flex_shrink: 1.0,
			..Style::default()
		};
		style.min_size.width = px(0.).into();
		style.overflow.x = Overflow::Hidden;
		(window.request_layout(style, [child], cx), child)
	}

	fn prepaint(
		&mut self,
		_: Option<&GlobalElementId>,
		_: Option<&InspectorElementId>,
		bounds: Bounds<Pixels>,
		child: &mut LayoutId,
		window: &mut Window,
		cx: &mut App,
	) {
		let overflow = window.layout_bounds(*child).size.width - bounds.size.width;
		let shift = if overflow > px(0.) {
			// Keep drawing, so the text keeps moving while the mouse is still.
			window.request_animation_frame();
			slide(self.started.elapsed(), f32::from(overflow))
		} else {
			0.0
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
			self.child.paint(window, cx)
		});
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
}
