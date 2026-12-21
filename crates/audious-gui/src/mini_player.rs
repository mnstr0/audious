//! The miniplayer (View → Miniplayer, Ctrl+Shift+M, or a double-click on the now-playing
//! cover): the window shrinks to a small square
//! filled by the album art, with the track's details over the top of it and the seek bar and
//! transport buttons over the bottom.
//!
//! Both overlays fade in while the mouse is moving over the window and fade away when it
//! leaves or sits still. While music is paused or stopped they stay on screen.
//!
//! The parts that need no window live here so they can be tested: when the overlays show, how
//! they fade, and which size the window should have. `workspace.rs` draws the miniplayer.

use std::time::{Duration, Instant};

use gpui::{Background, Hsla, Pixels, Size, linear_color_stop, linear_gradient, px, size};

/// Width and height of a miniplayer that hasn't been resized, in pixels, without the shadow
/// around the window.
pub const DEFAULT_SIDE: f32 = 400.0;
/// The smallest the window may be made, in pixels: room for the miniplayer's controls.
pub const MIN_SIDE: f32 = 260.0;
/// The smallest the normal window may be. The desktop only enforces [`MIN_SIDE`], because GPUI
/// can't change that limit once the window is open; [`settled_size`] looks after this one.
const NORMAL_MIN: (f32, f32) = (480.0, 420.0);
/// How long the window's size must stay the same before it is corrected (see
/// [`settled_size`]), so a resize isn't fought while the edge is being dragged.
pub const SETTLE: Duration = Duration::from_millis(250);
/// How long the overlays take to fade all the way in or out.
const FADE: Duration = Duration::from_millis(300);
/// How solid the shade behind the overlays' text is at the window's edge.
const SHADE: f32 = 0.9;

/// What to put back when the miniplayer closes.
pub struct MiniPlayer {
	/// The normal window's size (its restore size if it was maximized or full screen).
	pub normal_size: Size<Pixels>,
	pub was_maximized: bool,
	pub was_full_screen: bool,
}

/// What decides whether the overlays show.
#[derive(Clone, Copy)]
pub struct Attention {
	pub playing: bool,
	/// The mouse is over the window.
	pub mouse_over: bool,
	/// The mouse hasn't moved for a few seconds.
	pub mouse_still: bool,
	/// The seek bar is being dragged.
	pub seeking: bool,
}

impl Attention {
	/// Whether the overlays should be on screen.
	pub fn shows_overlays(self) -> bool {
		!self.playing || self.seeking || (self.mouse_over && !self.mouse_still)
	}
}

/// Fades something in and out. Changing direction halfway carries on from how visible it is at
/// that moment, so it never jumps.
#[derive(Default)]
pub struct Fader {
	shown: bool,
	/// How visible it was when the current fade started, and when that was.
	from: f32,
	since: Option<Instant>,
}

impl Fader {
	/// Fade towards shown or hidden. Does nothing if it is already going that way.
	pub fn set(&mut self, shown: bool, now: Instant) {
		if shown != self.shown {
			self.from = self.opacity(now);
			self.since = Some(now);
			self.shown = shown;
		}
	}

	/// How visible it is at `now` (0 = gone, 1 = fully).
	pub fn opacity(&self, now: Instant) -> f32 {
		let Some(since) = self.since else {
			return self.from;
		};
		let moved = now.saturating_duration_since(since).as_secs_f32() / FADE.as_secs_f32();
		if self.shown {
			(self.from + moved).min(1.0)
		} else {
			(self.from - moved).max(0.0)
		}
	}

	/// Whether it is still fading at `now`, so more frames are needed.
	pub fn is_running(&self, now: Instant) -> bool {
		self.opacity(now) != if self.shown { 1.0 } else { 0.0 }
	}
}

/// The side of the square a resized miniplayer should become. An edge drag changes only the
/// width or the height, so the one that moved furthest from the old side is the one meant.
fn square_side(old: f32, width: f32, height: f32) -> f32 {
	let side = if (width - old).abs() >= (height - old).abs() {
		width
	} else {
		height
	};
	side.round().max(MIN_SIDE)
}

/// The size the window should have once a resize to `now` is over: a square for a miniplayer
/// (`mini_side` is its side before the resize), at least [`NORMAL_MIN`] otherwise.
pub fn settled_size(mini_side: Option<f32>, now: Size<Pixels>) -> Size<Pixels> {
	match mini_side {
		Some(old) => {
			let side = px(square_side(old, now.width.into(), now.height.into()));
			size(side, side)
		}
		None => size(
			now.width.max(px(NORMAL_MIN.0)),
			now.height.max(px(NORMAL_MIN.1)),
		),
	}
}

/// The shade between the cover and an overlay's text: `color` at the window's edge, clear
/// towards the middle. `at_top` for the overlay along the top edge.
pub fn shade(color: Hsla, at_top: bool) -> Background {
	// Themes may have a see-through window color; over a picture the text needs a solid one.
	let solid = Hsla { a: SHADE, ..color };
	let clear = Hsla { a: 0.0, ..color };
	let towards_clear = if at_top { 180. } else { 0. };
	linear_gradient(
		towards_clear,
		linear_color_stop(solid, 0.),
		linear_color_stop(clear, 1.),
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	const WATCHED: Attention = Attention {
		playing: true,
		mouse_over: true,
		mouse_still: false,
		seeking: false,
	};

	#[test]
	fn overlays_show_only_while_the_mouse_is_active_over_the_window() {
		assert!(WATCHED.shows_overlays());
		let left = Attention {
			mouse_over: false,
			..WATCHED
		};
		assert!(!left.shows_overlays());
		let still = Attention {
			mouse_still: true,
			..WATCHED
		};
		assert!(!still.shows_overlays());
	}

	#[test]
	fn overlays_stay_while_paused_or_seeking() {
		let away = Attention {
			mouse_over: false,
			mouse_still: true,
			..WATCHED
		};
		assert!(!away.shows_overlays());
		let paused = Attention {
			playing: false,
			..away
		};
		assert!(paused.shows_overlays());
		let seeking = Attention {
			seeking: true,
			..away
		};
		assert!(seeking.shows_overlays());
	}

	#[test]
	fn a_fader_starts_hidden_and_needs_no_frames() {
		let now = Instant::now();
		let fader = Fader::default();
		assert_eq!(fader.opacity(now), 0.0);
		assert!(!fader.is_running(now));
	}

	#[test]
	fn a_fader_fades_in_and_then_rests() {
		let start = Instant::now();
		let mut fader = Fader::default();
		fader.set(true, start);
		assert_eq!(fader.opacity(start), 0.0);
		assert!((fader.opacity(start + FADE / 2) - 0.5).abs() < 1e-3);
		assert!(fader.is_running(start + FADE / 2));
		assert_eq!(fader.opacity(start + FADE * 2), 1.0);
		assert!(!fader.is_running(start + FADE * 2));
	}

	#[test]
	fn turning_back_halfway_through_a_fade_does_not_jump() {
		let start = Instant::now();
		let mut fader = Fader::default();
		fader.set(true, start);
		let turn = start + FADE / 2;
		let before = fader.opacity(turn);
		fader.set(false, turn);
		assert_eq!(fader.opacity(turn), before);
		assert!(fader.opacity(turn + FADE / 4) < before);
		assert_eq!(fader.opacity(turn + FADE), 0.0);
	}

	#[test]
	fn a_resized_miniplayer_becomes_square_again() {
		let settled = |w: f32, h: f32| settled_size(Some(400.0), size(px(w), px(h)));
		assert_eq!(settled(500.0, 400.0), size(px(500.0), px(500.0)));
		assert_eq!(settled(400.0, 300.0), size(px(300.0), px(300.0)));
		assert_eq!(settled(450.0, 520.0), size(px(520.0), px(520.0)));
		assert_eq!(settled(400.0, 400.0), size(px(400.0), px(400.0)));
		assert_eq!(settled(400.0, 100.0), size(px(MIN_SIDE), px(MIN_SIDE)));
	}

	#[test]
	fn the_normal_window_keeps_its_own_minimum() {
		let settled = |w: f32, h: f32| settled_size(None, size(px(w), px(h)));
		assert_eq!(settled(300.0, 800.0), size(px(480.0), px(800.0)));
		assert_eq!(settled(900.0, 300.0), size(px(900.0), px(420.0)));
		assert_eq!(settled(1280.0, 800.0), size(px(1280.0), px(800.0)));
	}
}
