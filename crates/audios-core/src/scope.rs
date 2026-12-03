//! A small window onto the audio being played, for visualizers.
//!
//! The real-time output callback copies every frame it plays into a [`Scope`] (mixed down to
//! mono), and the UI reads the newest samples whenever it draws. Both sides only use atomics:
//! the callback never waits for the UI and never allocates, so the visualizer cannot cause
//! audio glitches. If the UI happens to read while the callback is writing, it may see a mix of
//! old and new samples for one frame, which is invisible in a moving waveform.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// How many mono samples a [`Scope`] remembers (about 46 ms at 44.1 kHz).
pub const SCOPE_LEN: usize = 2048;

/// The most recent mono samples sent to the sound card, oldest overwritten first.
#[derive(Debug)]
pub struct Scope {
	/// Each sample is an `f32` stored as its raw bits, because there is no atomic `f32`.
	samples: Box<[AtomicU32]>,
	/// Total samples ever written. The newest sample is at `(write - 1) % SCOPE_LEN`.
	write: AtomicUsize,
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
		}
	}

	/// Add interleaved audio with `channels` channels. Each frame is averaged to one mono
	/// sample. A trailing partial frame is ignored.
	pub fn push(&self, samples: impl IntoIterator<Item = f32>, channels: usize) {
		let channels = channels.max(1);
		let mut pos = self.write.load(Ordering::Relaxed);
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
		// `Release` pairs with the `Acquire` in `snapshot`: a reader that sees the new position
		// also sees the samples written before it.
		self.write.store(pos, Ordering::Release);
	}

	/// Copy the newest samples into `out`, oldest first. At most [`SCOPE_LEN`] samples are
	/// copied; if `out` is longer, the rest is filled with silence.
	pub fn snapshot(&self, out: &mut [f32]) {
		let n = out.len().min(SCOPE_LEN);
		let end = self.write.load(Ordering::Acquire);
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
	}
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
	fn clear_silences_everything() {
		let scope = Scope::new();
		scope.push([0.5; 16], 1);
		scope.clear();
		let mut out = [1.0; 16];
		scope.snapshot(&mut out);
		assert_eq!(out, [0.0; 16]);
	}
}
