//! Remembering how long the engine loop's recent passes took, for the underrun warning.
//!
//! The engine keeps only about half a second of audio buffered. If one pass of its loop (handling
//! commands, decoding, housekeeping) takes longer than that, for example because a read from a
//! network share stalled, the buffer runs dry and the listener hears silence. When that happens,
//! the warning reports the longest recent pass, so the log shows whether the engine stalled.

use std::time::{Duration, Instant};

/// How long one window of passes lasts. The longest pass is remembered for between one and two
/// windows, which covers the stall behind an underrun noticed a moment later.
const WINDOW: Duration = Duration::from_secs(1);

/// The longest engine pass in roughly the last second (see [`WINDOW`]).
///
/// Passes are collected in two windows: the current one and the one before it. Starting a new
/// window forgets the older one, so a stall is reported for one to two seconds, then dropped.
#[derive(Debug)]
pub struct SlowestPass {
	window_start: Instant,
	current: Duration,
	previous: Duration,
}

impl SlowestPass {
	/// Start with no passes recorded, the first window beginning at `now`.
	pub fn new(now: Instant) -> Self {
		SlowestPass {
			window_start: now,
			current: Duration::ZERO,
			previous: Duration::ZERO,
		}
	}

	/// Note a pass that took `took` and ended at `now`.
	pub fn record(&mut self, took: Duration, now: Instant) {
		self.roll(now);
		self.current = self.current.max(took);
	}

	/// The longest pass recorded in the current or the previous window, as of `now`.
	pub fn longest(&mut self, now: Instant) -> Duration {
		self.roll(now);
		self.current.max(self.previous)
	}

	/// Start a new window if the current one is over. If more than a whole window went by
	/// without one starting, the previous window had no passes at all.
	fn roll(&mut self, now: Instant) {
		let elapsed = now.saturating_duration_since(self.window_start);
		if elapsed < WINDOW {
			return;
		}
		self.previous = if elapsed < 2 * WINDOW {
			self.current
		} else {
			Duration::ZERO
		};
		self.current = Duration::ZERO;
		self.window_start = now;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ms(n: u64) -> Duration {
		Duration::from_millis(n)
	}

	#[test]
	fn nothing_recorded_is_zero() {
		let start = Instant::now();
		let mut passes = SlowestPass::new(start);
		assert_eq!(passes.longest(start), Duration::ZERO);
	}

	#[test]
	fn keeps_the_longest_pass() {
		let start = Instant::now();
		let mut passes = SlowestPass::new(start);
		passes.record(ms(5), start + ms(10));
		passes.record(ms(640), start + ms(700));
		passes.record(ms(3), start + ms(710));
		assert_eq!(passes.longest(start + ms(720)), ms(640));
	}

	#[test]
	fn a_long_pass_is_still_reported_in_the_next_window() {
		let start = Instant::now();
		let mut passes = SlowestPass::new(start);
		passes.record(ms(640), start + ms(900));
		passes.record(ms(5), start + ms(1100));
		assert_eq!(passes.longest(start + ms(1200)), ms(640));
	}

	#[test]
	fn a_long_pass_is_forgotten_after_two_windows() {
		let start = Instant::now();
		let mut passes = SlowestPass::new(start);
		passes.record(ms(640), start + ms(900));
		passes.record(ms(5), start + ms(1100));
		passes.record(ms(7), start + ms(2200));
		assert_eq!(passes.longest(start + ms(2300)), ms(7));
	}

	#[test]
	fn a_quiet_gap_longer_than_a_window_forgets_everything() {
		let start = Instant::now();
		let mut passes = SlowestPass::new(start);
		passes.record(ms(640), start + ms(100));
		assert_eq!(passes.longest(start + ms(2500)), Duration::ZERO);
	}
}
