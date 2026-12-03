//! Shorthand for the two flex layouts almost every view uses.

use gpui::{Div, Styled, div};

/// A row: children side by side, centred vertically.
///
/// Note the difference from [`v_flex`]: a row centres its children on the cross axis, so a
/// short icon sits in the middle of a tall row rather than at the top.
pub fn h_flex() -> Div {
	div().flex().flex_row().items_center()
}

/// A column: children stacked top to bottom, each stretched to the column's full width.
pub fn v_flex() -> Div {
	div().flex().flex_col()
}
