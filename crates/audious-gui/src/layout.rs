//! Window shape → panel arrangement.
//!
//! The workspace asks [`LayoutClass::from_size`] which kind of window it is in (tall, normal or
//! ultrawide) every time the window is resized, and arranges its panels to suit. Everything in
//! here is plain arithmetic, so it is unit tested without opening a window.

/// Narrowest a side dock may be dragged (pixels).
pub const DOCK_MIN: f32 = 180.0;
/// Default height of the now-playing strip shown below the playlist in portrait windows
/// (pixels).
pub const PORTRAIT_STRIP_HEIGHT: f32 = 180.0;
/// Shortest the portrait now-playing strip may be dragged (pixels).
pub const PORTRAIT_STRIP_MIN: f32 = 90.0;
/// Tallest the portrait now-playing strip may be dragged, as a share of the window height.
const PORTRAIT_STRIP_MAX_SHARE: f32 = 0.4;
/// Default height of the portrait library strip, as a share of the window height.
const PORTRAIT_LIBRARY_SHARE: f32 = 0.4;
/// Shortest the portrait library strip may be dragged (pixels).
pub const PORTRAIT_LIBRARY_MIN: f32 = 120.0;
/// Tallest the portrait library strip may be dragged, as a share of the window height.
const PORTRAIT_LIBRARY_MAX_SHARE: f32 = 0.5;
/// Vertical padding inside the portrait now-playing strip (`py_3` on top and bottom).
const STRIP_PADDING: f32 = 24.0;
/// Height of the visualizer band under the toolbar in normal and ultrawide windows (pixels).
pub const VISUALIZER_HEIGHT: f32 = 140.0;
/// Height of the visualizer band in portrait windows, which have less height to spare
/// alongside the now-playing strip (pixels).
pub const PORTRAIT_VISUALIZER_HEIGHT: f32 = 110.0;
/// Shortest the visualizer band may be dragged (pixels).
pub const VISUALIZER_MIN: f32 = 60.0;
/// Tallest the visualizer band may be dragged, as a share of the window height, so the
/// playlist always keeps room.
const VISUALIZER_MAX_SHARE: f32 = 0.5;
/// Width the playlist always keeps when docks are dragged wider (pixels).
pub const PLAYLIST_MIN_WIDTH: f32 = 400.0;

/// Windows narrower than this get the portrait layout whatever their shape: two side docks
/// would leave no room for the playlist.
const NARROW_WIDTH: f32 = 600.0;
/// Width ÷ height at or above which a window counts as ultrawide (21:9 ≈ 2.33, 16:9 ≈ 1.78).
const ULTRAWIDE_RATIO: f32 = 2.0;
/// Widest a side dock may be dragged in a normal (16:9 / 16:10) window.
const DOCK_MAX_STANDARD: f32 = 600.0;
/// Widest a side dock may be dragged in an ultrawide window.
const DOCK_MAX_ULTRAWIDE: f32 = 900.0;
/// Horizontal padding inside the now-playing dock (`px_3` on both sides).
const DOCK_PADDING: f32 = 24.0;
/// Smallest and largest album cover in the now-playing dock.
const COVER_MIN: f32 = 120.0;
const COVER_MAX: f32 = 600.0;

/// The rough shape of the window, used to pick a panel arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutClass {
	/// Taller than wide (e.g. 9:21), or too narrow for side docks: panels stack vertically.
	Portrait,
	/// A normal desktop window (16:9, 16:10, 4:3): docks on the left and right.
	Standard,
	/// A very wide window (21:9, 32:9): like `Standard`, but docks may grow wider.
	Ultrawide,
}

impl LayoutClass {
	/// Classify a window by its size in pixels.
	pub fn from_size(width: f32, height: f32) -> Self {
		if height <= 0.0 {
			return Self::Standard;
		}
		let ratio = width / height;
		if ratio < 1.0 || width < NARROW_WIDTH {
			Self::Portrait
		} else if ratio >= ULTRAWIDE_RATIO {
			Self::Ultrawide
		} else {
			Self::Standard
		}
	}
}

/// The widest a side dock may be in this layout, leaving the playlist at least
/// [`PLAYLIST_MIN_WIDTH`] when both docks are open. Never less than [`DOCK_MIN`].
pub fn dock_max(class: LayoutClass, window_width: f32) -> f32 {
	let class_max = match class {
		LayoutClass::Ultrawide => DOCK_MAX_ULTRAWIDE,
		LayoutClass::Standard | LayoutClass::Portrait => DOCK_MAX_STANDARD,
	};
	let room = (window_width - PLAYLIST_MIN_WIDTH) / 2.0;
	class_max.min(room).max(DOCK_MIN)
}

/// Height of the visualizer band: the user's dragged height (`saved`) if there is one,
/// otherwise this layout's default, kept between [`VISUALIZER_MIN`] and half the window.
/// A height saved in a tall window is shown shorter in a short one, but is not forgotten.
pub fn visualizer_height(class: LayoutClass, saved: Option<f32>, window_height: f32) -> f32 {
	let default = match class {
		LayoutClass::Portrait => PORTRAIT_VISUALIZER_HEIGHT,
		LayoutClass::Standard | LayoutClass::Ultrawide => VISUALIZER_HEIGHT,
	};
	let max = (window_height * VISUALIZER_MAX_SHARE).max(VISUALIZER_MIN);
	saved.unwrap_or(default).clamp(VISUALIZER_MIN, max)
}

/// Height of the portrait now-playing strip: the user's dragged height (`saved`) if there is
/// one, otherwise the default, kept between [`PORTRAIT_STRIP_MIN`] and a share of the window
/// so the playlist always keeps room.
pub fn portrait_strip_height(saved: Option<f32>, window_height: f32) -> f32 {
	let max = (window_height * PORTRAIT_STRIP_MAX_SHARE).max(PORTRAIT_STRIP_MIN);
	saved
		.unwrap_or(PORTRAIT_STRIP_HEIGHT)
		.clamp(PORTRAIT_STRIP_MIN, max)
}

/// Height of the portrait library strip: the user's dragged height (`saved`) if there is one,
/// otherwise a share of the window, kept between [`PORTRAIT_LIBRARY_MIN`] and half the window.
pub fn portrait_library_height(saved: Option<f32>, window_height: f32) -> f32 {
	let max = (window_height * PORTRAIT_LIBRARY_MAX_SHARE).max(PORTRAIT_LIBRARY_MIN);
	saved
		.unwrap_or(window_height * PORTRAIT_LIBRARY_SHARE)
		.clamp(PORTRAIT_LIBRARY_MIN, max)
}

/// Side length of the square album cover in a portrait now-playing strip of this height.
pub fn strip_cover_size(strip_height: f32) -> f32 {
	(strip_height - STRIP_PADDING).max(0.0)
}

/// Side length of the square album cover in a now-playing dock of this width.
pub fn cover_size(dock_width: f32) -> f32 {
	(dock_width - DOCK_PADDING).clamp(COVER_MIN, COVER_MAX)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn sixteen_by_nine_is_standard() {
		assert_eq!(
			LayoutClass::from_size(1920.0, 1080.0),
			LayoutClass::Standard
		);
		assert_eq!(LayoutClass::from_size(1280.0, 800.0), LayoutClass::Standard);
	}

	#[test]
	fn twenty_one_by_nine_is_ultrawide() {
		assert_eq!(
			LayoutClass::from_size(2560.0, 1080.0),
			LayoutClass::Ultrawide
		);
		assert_eq!(
			LayoutClass::from_size(3440.0, 1440.0),
			LayoutClass::Ultrawide
		);
	}

	#[test]
	fn nine_by_twenty_one_is_portrait() {
		assert_eq!(
			LayoutClass::from_size(1080.0, 2520.0),
			LayoutClass::Portrait
		);
		assert_eq!(LayoutClass::from_size(900.0, 2100.0), LayoutClass::Portrait);
	}

	#[test]
	fn narrow_window_is_portrait_even_if_wide_shaped() {
		assert_eq!(LayoutClass::from_size(500.0, 400.0), LayoutClass::Portrait);
	}

	#[test]
	fn zero_height_does_not_divide_by_zero() {
		assert_eq!(LayoutClass::from_size(800.0, 0.0), LayoutClass::Standard);
	}

	#[test]
	fn dock_max_depends_on_class() {
		assert_eq!(dock_max(LayoutClass::Standard, 3000.0), 600.0);
		assert_eq!(dock_max(LayoutClass::Ultrawide, 3440.0), 900.0);
	}

	#[test]
	fn dock_max_leaves_room_for_the_playlist() {
		// (1200 - 400) / 2 = 400
		assert_eq!(dock_max(LayoutClass::Standard, 1200.0), 400.0);
		// Tiny windows still allow the minimum dock width.
		assert_eq!(dock_max(LayoutClass::Standard, 500.0), DOCK_MIN);
	}

	#[test]
	fn visualizer_default_is_shorter_in_portrait() {
		let h = 1000.0;
		assert_eq!(
			visualizer_height(LayoutClass::Standard, None, h),
			VISUALIZER_HEIGHT
		);
		assert_eq!(
			visualizer_height(LayoutClass::Ultrawide, None, h),
			VISUALIZER_HEIGHT
		);
		assert_eq!(
			visualizer_height(LayoutClass::Portrait, None, h),
			PORTRAIT_VISUALIZER_HEIGHT
		);
	}

	#[test]
	fn dragged_visualizer_height_is_used_in_every_layout() {
		assert_eq!(
			visualizer_height(LayoutClass::Standard, Some(250.0), 1000.0),
			250.0
		);
		assert_eq!(
			visualizer_height(LayoutClass::Portrait, Some(250.0), 1000.0),
			250.0
		);
	}

	#[test]
	fn visualizer_height_stays_within_limits() {
		// Too short: the minimum.
		assert_eq!(
			visualizer_height(LayoutClass::Standard, Some(10.0), 1000.0),
			VISUALIZER_MIN
		);
		// Too tall: half the window.
		assert_eq!(
			visualizer_height(LayoutClass::Standard, Some(900.0), 1000.0),
			500.0
		);
		// A tiny window still allows the minimum.
		assert_eq!(
			visualizer_height(LayoutClass::Standard, None, 80.0),
			VISUALIZER_MIN
		);
	}

	#[test]
	fn portrait_strip_uses_default_until_dragged() {
		assert_eq!(portrait_strip_height(None, 2000.0), PORTRAIT_STRIP_HEIGHT);
		assert_eq!(portrait_strip_height(Some(300.0), 2000.0), 300.0);
	}

	#[test]
	fn portrait_strip_height_stays_within_limits() {
		// Too short: the minimum.
		assert_eq!(
			portrait_strip_height(Some(10.0), 2000.0),
			PORTRAIT_STRIP_MIN
		);
		// Too tall: 40% of the window.
		assert_eq!(portrait_strip_height(Some(1500.0), 2000.0), 800.0);
		// A tiny window still allows the minimum.
		assert_eq!(portrait_strip_height(None, 100.0), PORTRAIT_STRIP_MIN);
	}

	#[test]
	fn portrait_library_defaults_to_a_share_of_the_window() {
		assert_eq!(portrait_library_height(None, 1000.0), 400.0);
		assert_eq!(portrait_library_height(Some(250.0), 1000.0), 250.0);
	}

	#[test]
	fn portrait_library_height_stays_within_limits() {
		assert_eq!(
			portrait_library_height(Some(10.0), 1000.0),
			PORTRAIT_LIBRARY_MIN
		);
		// Too tall: half the window.
		assert_eq!(portrait_library_height(Some(900.0), 1000.0), 500.0);
		assert_eq!(portrait_library_height(None, 100.0), PORTRAIT_LIBRARY_MIN);
	}

	#[test]
	fn strip_cover_fills_the_strip_height() {
		assert_eq!(strip_cover_size(180.0), 156.0);
		assert_eq!(strip_cover_size(10.0), 0.0);
	}

	#[test]
	fn cover_follows_dock_width_within_limits() {
		assert_eq!(cover_size(300.0), 276.0);
		assert_eq!(cover_size(100.0), COVER_MIN);
		assert_eq!(cover_size(2000.0), COVER_MAX);
	}
}
