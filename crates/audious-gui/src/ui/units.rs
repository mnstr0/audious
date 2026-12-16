//! Lengths that grow with the UI's base text size.
//!
//! A rem is one "root font size". GPUI starts every window at 16 pixels per rem, so at normal
//! size `rems_from_px(32.)` draws exactly like `px(32.)`. The Magnification setting
//! (Settings → Appearance) raises the rem size (see `Workspace::render`): widget sizes and
//! spacing given in rems grow with it, while lengths given in pixels (borders, shadows, the
//! window frame) stay put.

use gpui::{Pixels, Rems, Window};

/// Pixels in one rem at GPUI's default size.
pub const BASE_REM_PX: f32 = 16.0;

/// A length designed in pixels at the default size, as rems, e.g. `rems_from_px(32.)` for a
/// button that is 32 pixels tall at the default size.
pub const fn rems_from_px(pixels: f32) -> Rems {
	Rems(pixels / BASE_REM_PX)
}

/// A length designed in pixels at the default size, in pixels at the window's current
/// magnification, e.g. a popup's width (`Dialog::w` takes pixels, not rems).
pub fn scaled_px(pixels: f32, window: &Window) -> Pixels {
	rems_from_px(pixels).to_pixels(window.rem_size())
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::px;

	#[test]
	fn matches_pixels_at_the_default_rem_size() {
		assert_eq!(rems_from_px(32.).to_pixels(px(BASE_REM_PX)), px(32.));
		assert_eq!(rems_from_px(-8.).to_pixels(px(BASE_REM_PX)), px(-8.));
	}

	#[test]
	fn grows_with_the_rem_size() {
		assert_eq!(rems_from_px(32.).to_pixels(px(20.)), px(40.));
	}
}
