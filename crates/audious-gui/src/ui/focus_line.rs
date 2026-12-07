//! A thin accent-coloured line drawn along the top of a panel when it gains keyboard focus,
//! so you can see where arrow keys and Enter will go. It fades away after a moment.

use crate::ui::ActiveTheme;
use gpui::{Animation, AnimationExt, App, IntoElement, Styled, div, px};
use std::time::Duration;

/// Height of the line, in pixels.
const FOCUS_LINE_HEIGHT: f32 = 2.0;
/// How long the line stays fully visible before it starts to fade.
const FOCUS_LINE_HOLD: Duration = Duration::from_millis(2000);
/// How long the fade itself takes.
const FOCUS_LINE_FADE: Duration = Duration::from_millis(500);

/// The focus line. Add it as the last child of a panel's root element while the panel has
/// focus; it floats on top (absolute position), so it never moves anything else.
///
/// GPUI keeps an animation's progress only while its element is drawn. The line is left out
/// while the panel is unfocused, so each time the panel gains focus the fade starts over.
/// GPUI also tells animations apart by their id, so passing a new `flash` number (the panel
/// counts up on Tab) starts the fade over while the panel keeps its focus.
pub fn focus_line(flash: usize, cx: &App) -> impl IntoElement {
	let total = FOCUS_LINE_HOLD + FOCUS_LINE_FADE;
	div()
		.absolute()
		.top_0()
		.left_0()
		.right_0()
		.h(px(FOCUS_LINE_HEIGHT))
		.bg(cx.theme().primary)
		.with_animation(
			("focus-line", flash),
			Animation::new(total),
			|line, progress| line.opacity(focus_line_opacity(progress)),
		)
}

/// The line's opacity at `progress` (0.0 = just focused, 1.0 = animation over): fully visible
/// during the hold, then fading evenly to invisible.
fn focus_line_opacity(progress: f32) -> f32 {
	let total = (FOCUS_LINE_HOLD + FOCUS_LINE_FADE).as_secs_f32();
	let hold = FOCUS_LINE_HOLD.as_secs_f32() / total;
	if progress <= hold {
		1.0
	} else {
		(1.0 - (progress - hold) / (1.0 - hold)).clamp(0.0, 1.0)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn line_holds_then_fades_out() {
		assert_eq!(focus_line_opacity(0.0), 1.0);
		assert_eq!(focus_line_opacity(0.5), 1.0, "still holding");
		let halfway_through_fade = focus_line_opacity(0.9);
		assert!(
			halfway_through_fade > 0.4 && halfway_through_fade < 0.6,
			"got {halfway_through_fade}"
		);
		assert_eq!(focus_line_opacity(1.0), 0.0, "gone at the end");
	}
}
