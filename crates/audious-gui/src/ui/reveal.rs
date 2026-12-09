//! Keeps whatever the keyboard moves to inside a scrolling area in view.
//!
//! [`reveal_when_focused`] scrolls the least that shows an element when it receives focus:
//! nothing at all if it is already in view, otherwise just far enough to show it (with a
//! small margin). Lists whose items are direct children of the scrolling element can use
//! GPUI's `ScrollHandle::scroll_to_item` instead; this is for anything nested deeper.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
	App, Div, ElementId, FocusHandle, IntoElement, ParentElement, ScrollHandle, Stateful, Styled,
	Window, canvas, point, prelude::FluentBuilder, px,
};

/// Scrolls `scroll` to show `element` whenever it receives keyboard focus through `focus`.
/// `key` must be unique among the elements in view; it remembers whether the element had focus
/// last time, so the scroll happens once, when focus arrives, and doesn't then fight the mouse
/// wheel. `element` gets a covering layer, so it is made `relative`.
pub fn reveal_when_focused(
	element: Stateful<Div>,
	key: impl Into<ElementId>,
	focus: &FocusHandle,
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> Stateful<Div> {
	let focused = focus.is_focused(window);
	let was_focused = window
		.use_keyed_state((key.into(), "was-focused"), cx, |_, _| {
			Rc::new(Cell::new(false))
		})
		.read(cx)
		.clone();
	let arrived = focus_arrived(&was_focused, focused);
	element.when(arrived, |element| {
		element
			.relative()
			.child(reveal_when_painted(scroll.clone()))
	})
}

/// Space kept between an element the keyboard moved to and the edge of the scrolling area, so
/// a border around it (a settings group's, say) stays visible too.
const REVEAL_MARGIN: f32 = 12.;

/// Whether focus has just arrived: `focused` now but not last time. `was_focused` remembers
/// this time's answer for the next. (It must be updated even when not focused, so that coming
/// back later counts as arriving again.)
fn focus_arrived(was_focused: &Cell<bool>, focused: bool) -> bool {
	let before = was_focused.replace(focused);
	focused && !before
}

/// An invisible layer covering an element that has just received keyboard focus. Once the
/// element has been laid out, it scrolls `scroll` the least that brings all of it into view.
///
/// (GPUI's own `ScrollAnchor` always puts the element at the very top, which made a page jump
/// with every step, and hid its heading.)
fn reveal_when_painted(scroll: ScrollHandle) -> impl IntoElement {
	canvas(
		move |row, window, cx| {
			// The scrolling area's own size and position are final only once this frame is
			// drawn, so the scroll is worked out right after it. (Not at the start of the next
			// frame: in an idle window that frame may not come until the next key press.)
			window.defer(cx, move |window, _| {
				let view = scroll.bounds();
				let offset = scroll.offset();
				let new_y = reveal_offset(
					RowSpan {
						top: row.top().into(),
						bottom: row.bottom().into(),
					},
					RowSpan {
						top: view.top().into(),
						bottom: view.bottom().into(),
					},
					offset.y.into(),
					scroll.max_offset().height.into(),
				);
				if new_y != f32::from(offset.y) {
					scroll.set_offset(point(offset.x, px(new_y)));
					window.refresh();
				}
			});
		},
		|_, _, _, _| {},
	)
	.absolute()
	.size_full()
}

/// The top and bottom edge of something on screen, in pixels.
#[derive(Clone, Copy, Debug)]
struct RowSpan {
	top: f32,
	bottom: f32,
}

/// The page's new scroll offset so `row` is fully visible in `view`, keeping
/// [`REVEAL_MARGIN`] clear at the edges. `offset_y` is the current offset (0 at the top,
/// negative further down) and `max_scroll` how far the page can scroll. The page moves only
/// if the row is not already in view, and only as far as needed. If the row would still be
/// in view with the page scrolled right to the top, it goes to the top, so the heading shows.
fn reveal_offset(row: RowSpan, view: RowSpan, offset_y: f32, max_scroll: f32) -> f32 {
	// Where the row sits when the page isn't scrolled, measured from the top of the page.
	let row_top = row.top - view.top - offset_y;
	let row_bottom = row.bottom - view.top - offset_y;
	let height = view.bottom - view.top;
	let visible_from = -offset_y;
	let new_from = if row_top < visible_from + REVEAL_MARGIN {
		if row_bottom <= height - REVEAL_MARGIN {
			0.
		} else {
			row_top - REVEAL_MARGIN
		}
	} else if row_bottom > visible_from + height - REVEAL_MARGIN {
		// A row taller than the page shows its top.
		(row_bottom + REVEAL_MARGIN - height).min(row_top - REVEAL_MARGIN)
	} else {
		visible_from
	};
	-new_from.clamp(0., max_scroll.max(0.))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn focus_arrives_again_after_leaving() {
		let was_focused = Cell::new(false);
		assert!(focus_arrived(&was_focused, true), "first arrival");
		assert!(!focus_arrived(&was_focused, true), "still focused");
		assert!(!focus_arrived(&was_focused, false), "left");
		assert!(focus_arrived(&was_focused, true), "came back");
	}

	/// A page 400 px tall starting at y = 100, which can scroll 1000 px.
	const VIEW: RowSpan = RowSpan {
		top: 100.,
		bottom: 500.,
	};
	const MAX: f32 = 1000.;

	fn span(top: f32, bottom: f32) -> RowSpan {
		RowSpan { top, bottom }
	}

	#[test]
	fn a_row_in_view_does_not_scroll() {
		assert_eq!(reveal_offset(span(200., 250.), VIEW, -300., MAX), -300.);
	}

	#[test]
	fn a_row_below_scrolls_just_enough_to_show_its_bottom() {
		// Unscrolled, the row runs from 580 to 630; scrolled 100 px, the page shows 100 to 500.
		let offset = reveal_offset(span(580., 630.), VIEW, -100., MAX);
		assert_eq!(offset, -(630. + REVEAL_MARGIN - 400.));
	}

	#[test]
	fn a_row_above_scrolls_just_enough_to_show_its_top() {
		// Unscrolled, the row runs from 600 to 650; the page shows 620 to 1020.
		let offset = reveal_offset(span(80., 130.), VIEW, -620., MAX);
		assert_eq!(offset, -(600. - REVEAL_MARGIN));
	}

	#[test]
	fn a_row_near_the_top_scrolls_to_the_very_top() {
		// The row (40 to 90 unscrolled) would show with the page at the top, heading and all.
		assert_eq!(reveal_offset(span(40., 90.), VIEW, -100., MAX), 0.);
	}

	#[test]
	fn a_row_taller_than_the_page_shows_its_top() {
		let offset = reveal_offset(span(300., 1000.), VIEW, -100., MAX);
		assert_eq!(offset, -(300. - REVEAL_MARGIN));
	}

	#[test]
	fn the_offset_never_passes_the_end_of_the_page() {
		let offset = reveal_offset(span(1500., 1550.), VIEW, 0., MAX);
		assert_eq!(offset, -MAX);
	}
}
