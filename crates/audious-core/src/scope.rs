//! A small window onto the audio being played, for visualizers.
//!
//! The real-time output callback copies every frame it plays into a [`Scope`] (mixed down to
//! mono), and the UI reads the newest samples whenever it draws. Both sides only use atomics:
//! the callback never waits for the UI and never allocates, so the visualizer cannot cause
//! audio glitches. If the UI happens to read while the callback is writing, it may see a mix of
//! old and new samples for one frame, which is invisible in a moving waveform.
//!
//! The callback hands over audio in blocks of about 20 ms, but the screen redraws every 7 to
//! 17 ms. [`Scope::snapshot_smoothed`] therefore estimates how far into the newest block the
//! sound card has got, so a visualizer's waveform glides forward on every frame instead of
//! jumping once per block.
//!
//! Those samples are not heard yet: the sound system still has a queue to play first, often close to a
//! tenth of a second. The output tells the scope how long that queue is
//! ([`Scope::set_delay`]), so [`Scope::snapshot_heard`] can give a visualizer the sound that is
//! coming out of the speakers right now.

use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// How many mono samples a [`Scope`] remembers (about a third of a second at
/// 192 kHz). Enough for a visualizer's samples plus the sound system's whole queue, even at high
/// sample rates.
pub const SCOPE_LEN: usize = 65_536;

/// Delays longer than this are not believed (see [`Scope::set_delay`]).
const MAX_DELAY: Duration = Duration::from_millis(500);

/// A new measurement of the delay moves the estimate this share of the way (one over this), so the
/// picture doesn't tremble. One further off than `JUMP_NS` (50 ms) is taken over at once.
const DELAY_SMOOTHING: i64 = 8;
const JUMP_NS: i64 = 50_000_000;

/// Pauses between blocks longer than this (after pause or a stall) are not real block timing,
/// so [`Scope::push`] leaves them out of its estimate. In nanoseconds (200 ms).
const MAX_BLOCK_GAP_NS: u64 = 200_000_000;

/// The most recent mono samples sent to the sound card, oldest overwritten first.
#[derive(Debug)]
pub struct Scope {
	/// Each sample is an `f32` stored as its raw bits, because there is no atomic `f32`.
	samples: Box<[AtomicU32]>,
	/// Total samples ever written. The newest sample is at `(write - 1) % SCOPE_LEN`.
	write: AtomicUsize,
	/// A fixed moment the times below are counted from (an `Instant` can't be stored in an
	/// atomic, but a number of nanoseconds since it can).
	origin: Instant,
	/// When the newest block arrived, in nanoseconds since `origin` (0 = no block yet).
	last_push_ns: AtomicU64,
	/// The usual time between blocks, in nanoseconds (0 = not known yet).
	block_interval_ns: AtomicU64,
	/// How many mono samples the newest block had.
	block_len: AtomicUsize,
	/// When sample number 0 was heard, had everything since played without a break, in
	/// nanoseconds since `origin` (often negative). While music plays this stays the same, so it
	/// is all that is needed to know which sample is heard at any moment.
	start_ns: AtomicI64,
	/// The sample rate `start_ns` was worked out with (0 = the delay isn't known yet).
	rate: AtomicU32,
}

impl Default for Scope {
	fn default() -> Self {
		Self::new()
	}
}

impl Scope {
	/// An empty (silent) scope.
	pub fn new() -> Self {
		Self {
			samples: (0..SCOPE_LEN).map(|_| AtomicU32::new(0)).collect(),
			write: AtomicUsize::new(0),
			origin: Instant::now(),
			last_push_ns: AtomicU64::new(0),
			block_interval_ns: AtomicU64::new(0),
			block_len: AtomicUsize::new(0),
			start_ns: AtomicI64::new(0),
			rate: AtomicU32::new(0),
		}
	}

	/// Add interleaved audio with `channels` channels. Each frame is averaged to one mono
	/// sample. A trailing partial frame is ignored.
	pub fn push(&self, samples: impl IntoIterator<Item = f32>, channels: usize) {
		let channels = channels.max(1);
		let start = self.write.load(Ordering::Relaxed);
		let mut pos = start;
		let mut sum = 0.0;
		let mut count = 0;
		for sample in samples {
			sum += sample;
			count += 1;
			if count == channels {
				let mono = sum / channels as f32;
				self.samples[pos % SCOPE_LEN].store(mono.to_bits(), Ordering::Relaxed);
				pos = pos.wrapping_add(1);
				sum = 0.0;
				count = 0;
			}
		}
		self.note_block(pos.wrapping_sub(start));
		// `Release` pairs with the `Acquire` in `snapshot`: a reader that sees the new position
		// also sees the samples written before it.
		self.write.store(pos, Ordering::Release);
	}

	/// Remember when a block of `len` mono samples arrived, and update the usual time between
	/// blocks. That time is averaged over the last few blocks, so one late callback barely
	/// moves it. Reading the clock doesn't wait or allocate, so this is safe in the callback.
	fn note_block(&self, len: usize) {
		if len == 0 {
			return; // nothing was queued: not a real block
		}
		// `max(1)` keeps 0 meaning "no block yet".
		let now = (self.origin.elapsed().as_nanos() as u64).max(1);
		let last = self.last_push_ns.swap(now, Ordering::Relaxed);
		let gap = now.saturating_sub(last);
		if last != 0 && gap <= MAX_BLOCK_GAP_NS {
			let old = self.block_interval_ns.load(Ordering::Relaxed);
			let average = if old == 0 { gap } else { (old * 3 + gap) / 4 };
			self.block_interval_ns.store(average, Ordering::Relaxed);
		}
		self.block_len.store(len, Ordering::Relaxed);
	}

	/// Copy the newest samples into `out`, oldest first. At most [`SCOPE_LEN`] samples are
	/// copied; if `out` is longer, the rest is filled with silence.
	pub fn snapshot(&self, out: &mut [f32]) {
		let end = self.write.load(Ordering::Acquire);
		self.copy_ending_at(end, out);
	}

	/// Like [`Scope::snapshot`], but ending where the sound card has probably got to inside the
	/// newest block, rather than at its end. Called once per screen frame, this moves the
	/// waveform forward smoothly. It runs about one block (~20 ms) behind the newest samples,
	/// which nobody can see.
	pub fn snapshot_smoothed(&self, out: &mut [f32]) {
		let write = self.write.load(Ordering::Acquire);
		let last = self.last_push_ns.load(Ordering::Relaxed);
		let now = self.origin.elapsed().as_nanos() as u64;
		let elapsed = now.saturating_sub(last);
		// Never reach back further than the samples the scope still remembers.
		let max_lag = SCOPE_LEN - out.len().min(SCOPE_LEN);
		let block_len = self.block_len.load(Ordering::Relaxed).min(max_lag);
		let interval = self.block_interval_ns.load(Ordering::Relaxed);
		let end = smoothed_end(write, block_len, elapsed, interval);
		self.copy_ending_at(end, out);
	}

	/// Tell the scope that the next sample pushed will be heard `delay` from now, at `sample_rate`.
	/// Called by the output for every block. Like [`Scope::push`] it never waits or allocates.
	pub fn set_delay(&self, delay: Duration, sample_rate: u32) {
		if sample_rate == 0 || delay > MAX_DELAY {
			return;
		}
		let next = self.write.load(Ordering::Relaxed);
		let heard_at = self.now_ns() + delay.as_nanos() as i64;
		let start = heard_at - samples_to_ns(next, sample_rate);
		let old = self.start_ns.load(Ordering::Relaxed);
		let known = self.rate.swap(sample_rate, Ordering::Relaxed) == sample_rate;
		let smoothed = if known && (start - old).abs() < JUMP_NS {
			old + (start - old) / DELAY_SMOOTHING
		} else {
			start
		};
		self.start_ns.store(smoothed, Ordering::Relaxed);
	}

	/// Like [`Scope::snapshot`], but ending at the sample that will be heard `lead` from now, so a
	/// visualizer that needs that long to show something shows it as it is heard. Until the output
	/// has said how long its queue is, this is [`Scope::snapshot_smoothed`].
	pub fn snapshot_heard(&self, out: &mut [f32], lead: Duration) {
		let rate = self.rate.load(Ordering::Relaxed);
		if rate == 0 {
			return self.snapshot_smoothed(out);
		}
		let write = self.write.load(Ordering::Acquire);
		let played_ns =
			self.now_ns() + lead.as_nanos() as i64 - self.start_ns.load(Ordering::Relaxed);
		let heard = ns_to_samples(played_ns, rate);
		let oldest = write.saturating_sub(SCOPE_LEN - out.len().min(SCOPE_LEN));
		self.copy_ending_at(heard.clamp(oldest, write), out);
	}

	/// The time now, in nanoseconds since `origin`.
	fn now_ns(&self) -> i64 {
		self.origin.elapsed().as_nanos() as i64
	}

	/// Copy the samples just before position `end` into `out`, oldest first, padding with
	/// silence past [`SCOPE_LEN`].
	fn copy_ending_at(&self, end: usize, out: &mut [f32]) {
		let n = out.len().min(SCOPE_LEN);
		let start = end.wrapping_sub(n);
		for (i, slot) in out[..n].iter_mut().enumerate() {
			let bits = self.samples[start.wrapping_add(i) % SCOPE_LEN].load(Ordering::Relaxed);
			*slot = f32::from_bits(bits);
		}
		out[n..].fill(0.0);
	}

	/// Forget everything (after a seek or stop), so old audio isn't drawn.
	pub fn clear(&self) {
		for sample in self.samples.iter() {
			sample.store(0, Ordering::Relaxed);
		}
		self.last_push_ns.store(0, Ordering::Relaxed);
		self.block_interval_ns.store(0, Ordering::Relaxed);
		self.block_len.store(0, Ordering::Relaxed);
		self.rate.store(0, Ordering::Relaxed);
	}
}

/// How long `samples` samples last at `rate` a second, in nanoseconds. (`i128` numbers are large
/// enough that multiplying first can't overflow.)
fn samples_to_ns(samples: usize, rate: u32) -> i64 {
	(samples as i128 * 1_000_000_000 / i128::from(rate)) as i64
}

/// How many samples at `rate` a second last `ns` nanoseconds (0 for a negative time).
fn ns_to_samples(ns: i64, rate: u32) -> usize {
	(i128::from(ns.max(0)) * i128::from(rate) / 1_000_000_000) as usize
}

/// Where the sound card has probably got to: `elapsed_ns` after the newest block (of
/// `block_len` samples, ending at sample `write`) arrived, given blocks usually come every
/// `interval_ns`. It moves from the block's start to its end as that time passes, and stops at
/// the end. With no timing known yet (`interval_ns` = 0) it is simply `write`.
fn smoothed_end(write: usize, block_len: usize, elapsed_ns: u64, interval_ns: u64) -> usize {
	if interval_ns == 0 {
		return write;
	}
	let progress = elapsed_ns.min(interval_ns);
	let played = (block_len as u64 * progress / interval_ns) as usize;
	write.wrapping_sub(block_len).wrapping_add(played)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn new_scope_is_silent() {
		let scope = Scope::new();
		let mut out = [1.0; 8];
		scope.snapshot(&mut out);
		assert_eq!(out, [0.0; 8]);
	}

	#[test]
	fn stereo_is_averaged_to_mono() {
		let scope = Scope::new();
		scope.push([1.0, 0.0, 0.5, 0.5, -1.0, -0.5], 2);
		let mut out = [0.0; 3];
		scope.snapshot(&mut out);
		assert_eq!(out, [0.5, 0.5, -0.75]);
	}

	#[test]
	fn partial_frame_is_ignored() {
		let scope = Scope::new();
		scope.push([0.2, 0.4, 0.6], 2);
		let mut out = [0.0; 2];
		scope.snapshot(&mut out);
		// Only one whole frame: the one before it is still silence.
		assert_eq!(out[0], 0.0);
		assert!((out[1] - 0.3).abs() < 1e-6);
	}

	#[test]
	fn snapshot_returns_newest_samples_oldest_first() {
		let scope = Scope::new();
		scope.push([1.0, 2.0, 3.0, 4.0, 5.0], 1);
		let mut out = [0.0; 3];
		scope.snapshot(&mut out);
		assert_eq!(out, [3.0, 4.0, 5.0]);
	}

	#[test]
	fn wraps_around_its_end() {
		let scope = Scope::new();
		let samples: Vec<f32> = (0..SCOPE_LEN + 10).map(|i| i as f32).collect();
		scope.push(samples, 1);
		let mut out = [0.0; 4];
		scope.snapshot(&mut out);
		let last = (SCOPE_LEN + 9) as f32;
		assert_eq!(out, [last - 3.0, last - 2.0, last - 1.0, last]);
	}

	#[test]
	fn oversized_snapshot_is_padded_with_silence() {
		let scope = Scope::new();
		scope.push([1.0], 1);
		let mut out = vec![9.0; SCOPE_LEN + 2];
		scope.snapshot(&mut out);
		assert_eq!(out[SCOPE_LEN - 1], 1.0);
		assert_eq!(out[SCOPE_LEN..], [0.0, 0.0]);
	}

	#[test]
	fn smoothed_end_starts_at_the_newest_block() {
		assert_eq!(smoothed_end(5000, 1000, 0, 20_000_000), 4000);
	}

	#[test]
	fn smoothed_end_moves_through_the_block_as_time_passes() {
		assert_eq!(smoothed_end(5000, 1000, 5_000_000, 20_000_000), 4250);
		assert_eq!(smoothed_end(5000, 1000, 10_000_000, 20_000_000), 4500);
	}

	#[test]
	fn smoothed_end_stops_at_the_newest_sample() {
		assert_eq!(smoothed_end(5000, 1000, 20_000_000, 20_000_000), 5000);
		assert_eq!(smoothed_end(5000, 1000, 90_000_000, 20_000_000), 5000);
	}

	#[test]
	fn smoothed_end_without_timing_is_the_newest_sample() {
		assert_eq!(smoothed_end(5000, 1000, 3_000_000, 0), 5000);
	}

	#[test]
	fn smoothed_snapshot_with_one_block_matches_the_plain_one() {
		// After a single block the time between blocks isn't known, so nothing is held back.
		let scope = Scope::new();
		scope.push([1.0, 2.0, 3.0, 4.0], 1);
		let mut plain = [0.0; 3];
		let mut smoothed = [0.0; 3];
		scope.snapshot(&mut plain);
		scope.snapshot_smoothed(&mut smoothed);
		assert_eq!(plain, smoothed);
	}

	#[test]
	fn clear_silences_everything() {
		let scope = Scope::new();
		scope.push([0.5; 16], 1);
		scope.clear();
		let mut out = [1.0; 16];
		scope.snapshot(&mut out);
		assert_eq!(out, [0.0; 16]);
	}

	/// The last sample a snapshot gives `lead` ahead of what is heard.
	fn heard(scope: &Scope, lead_ms: u64) -> f32 {
		let mut out = [0.0; 1];
		scope.snapshot_heard(&mut out, Duration::from_millis(lead_ms));
		out[0]
	}

	#[test]
	fn the_heard_snapshot_waits_for_the_sound_systems_queue() {
		// 1000 samples a second, each holding its own number, and 100 ms still to play after them.
		let scope = Scope::new();
		scope.push((0..400).map(|i| i as f32), 1);
		scope.set_delay(Duration::from_millis(100), 1000);
		// The newest sample heard is 100 before the end. (Running this takes a moment too.)
		let now = heard(&scope, 0);
		assert!((299.0..340.0).contains(&now), "{now}");
		let ahead = heard(&scope, 50);
		assert!((349.0..390.0).contains(&ahead), "{ahead}");
		// It can't show what the scope hasn't been given yet.
		assert_eq!(heard(&scope, 400), 399.0);
	}

	#[test]
	fn a_wobbling_delay_barely_moves_the_heard_snapshot_but_a_real_change_does() {
		let scope = Scope::new();
		scope.push((0..400).map(|i| i as f32), 1);
		scope.set_delay(Duration::from_millis(100), 1000);
		let start = scope.start_ns.load(Ordering::Relaxed);
		scope.set_delay(Duration::from_millis(120), 1000);
		let moved = (scope.start_ns.load(Ordering::Relaxed) - start) / 1_000_000;
		assert!((2..10).contains(&moved), "{moved} ms");
		scope.set_delay(Duration::from_millis(300), 1000);
		let moved = (scope.start_ns.load(Ordering::Relaxed) - start) / 1_000_000;
		assert!(moved > 190, "{moved} ms");
	}

	#[test]
	fn an_unknown_or_unbelievable_delay_falls_back_to_the_newest_samples() {
		let scope = Scope::new();
		scope.push([1.0, 2.0, 3.0], 1);
		assert_eq!(heard(&scope, 0), 3.0);
		scope.set_delay(Duration::from_secs(5), 1000);
		assert_eq!(heard(&scope, 0), 3.0);
	}
}
