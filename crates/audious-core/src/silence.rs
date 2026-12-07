//! Skip silence: drop the quiet stretch at the start and end of a track, so there is no dead
//! air between songs. Quiet passages inside a track are always kept.
//!
//! Leading silence is easy: frames are dropped until the first audible one. Trailing silence
//! can only be recognised once the track ends, so silent frames are held back instead of being
//! played. If something audible follows, the held frames are let through first (it was a pause
//! inside the track); if the track ends, they are thrown away.

use std::collections::VecDeque;

/// A sample this close to zero counts as silent: -40 dBFS (`10^(-40/20)`), the default of
/// Audacious's Silence Removal effect. Low enough to keep quiet music, high enough to trim the
/// hiss and the faint end of a fade-out, so tracks follow each other without dead air.
const SILENCE_THRESHOLD: f32 = 0.01;

/// At most this many seconds of silence are held back while waiting to see if the track ends.
/// Longer silences let their oldest frames through, so only the last stretch of a very long
/// trailing silence is trimmed. This caps memory use (10 s of 192 kHz stereo is about 15 MB).
const MAX_HELD_SECONDS: usize = 10;

/// Trims silence from one track's samples as they are decoded. Create one per track.
pub(crate) struct SilenceSkipper {
	enabled: bool,
	/// True once an audible frame has been seen, so leading silence is over.
	started: bool,
	channels: usize,
	/// Silent samples held back, oldest first.
	held: VecDeque<f32>,
	max_held_samples: usize,
	/// Frames dropped as leading silence and not yet collected by
	/// [`SilenceSkipper::take_leading_skipped`].
	leading_skipped: u64,
	/// Reused output buffer, so a new one isn't allocated for every chunk.
	scratch: Vec<f32>,
}

impl SilenceSkipper {
	/// A skipper for a track with `channels` channels at `sample_rate`. With `at_start` false
	/// (the track was opened part-way in), leading silence is not trimmed.
	pub(crate) fn new(enabled: bool, at_start: bool, channels: usize, sample_rate: u32) -> Self {
		let channels = channels.max(1);
		Self {
			enabled,
			started: !at_start,
			channels,
			held: VecDeque::new(),
			max_held_samples: MAX_HELD_SECONDS * sample_rate as usize * channels,
			leading_skipped: 0,
			scratch: Vec::new(),
		}
	}

	/// Turn skipping on or off part-way through a track. Turning it on mid-track never trims
	/// leading silence (that moment has passed). Turning it off lets any held frames through
	/// with the next chunk, so nothing audible is lost.
	pub(crate) fn set_enabled(&mut self, enabled: bool) {
		if enabled && !self.enabled {
			self.started = true;
		}
		self.enabled = enabled;
	}

	/// Remove the silence to skip from `samples` (interleaved), in place. Frames that might be
	/// trailing silence are kept back and come out with a later call, if they turn out to be a
	/// pause inside the track.
	pub(crate) fn apply(&mut self, samples: &mut Vec<f32>) {
		if !self.enabled {
			if !self.held.is_empty() {
				// Skipping was just turned off: play what was held back first.
				let rest = std::mem::take(samples);
				samples.extend(self.held.drain(..));
				samples.extend(rest);
			}
			return;
		}
		self.scratch.clear();
		for frame in samples.chunks(self.channels) {
			if is_audible(frame) {
				self.started = true;
				self.scratch.extend(self.held.drain(..));
				self.scratch.extend_from_slice(frame);
			} else if !self.started {
				self.leading_skipped += 1;
			} else {
				self.held.extend(frame);
				// Too much held: the oldest frame can't be trailing silence we would trim, so
				// let it through.
				while self.held.len() > self.max_held_samples {
					self.scratch.extend(self.held.drain(..self.channels));
				}
			}
		}
		std::mem::swap(samples, &mut self.scratch);
	}

	/// How many frames were dropped as leading silence since the last call. The engine uses it
	/// to keep the reported position in step with the file.
	pub(crate) fn take_leading_skipped(&mut self) -> u64 {
		std::mem::take(&mut self.leading_skipped)
	}
}

/// True if any sample in `frame` is louder than the silence threshold.
fn is_audible(frame: &[f32]) -> bool {
	frame.iter().any(|s| s.abs() > SILENCE_THRESHOLD)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A stereo skipper at a tiny sample rate, so the hold limit is easy to reach.
	fn skipper(at_start: bool) -> SilenceSkipper {
		SilenceSkipper::new(true, at_start, 2, 1)
	}

	/// Run `input` through `s` and return what comes out.
	fn run(s: &mut SilenceSkipper, input: &[f32]) -> Vec<f32> {
		let mut samples = input.to_vec();
		s.apply(&mut samples);
		samples
	}

	#[test]
	fn leading_silence_is_dropped_and_counted() {
		let mut s = skipper(true);
		let out = run(&mut s, &[0.0, 0.0, 0.0005, 0.0, 0.5, 0.0, 0.2, 0.2]);
		assert_eq!(out, [0.5, 0.0, 0.2, 0.2]);
		assert_eq!(s.take_leading_skipped(), 2);
		assert_eq!(s.take_leading_skipped(), 0, "the count is reset once taken");
	}

	#[test]
	fn the_threshold_is_audacious_default_of_minus_40_db() {
		// -46 dB counts as silence, -34 dB as audio; the level is the same on either sign.
		assert!(!is_audible(&[0.005, -0.005]));
		assert!(is_audible(&[0.02, 0.0]));
		assert!(is_audible(&[0.0, -0.02]));
	}

	#[test]
	fn leading_silence_is_kept_when_opened_part_way_in() {
		let mut s = skipper(false);
		let out = run(&mut s, &[0.0, 0.0, 0.5, 0.5]);
		assert_eq!(out, [0.0, 0.0, 0.5, 0.5]);
		assert_eq!(s.take_leading_skipped(), 0);
	}

	#[test]
	fn a_pause_inside_the_track_is_kept_in_order() {
		let mut s = skipper(true);
		assert_eq!(run(&mut s, &[0.5, 0.5, 0.0, 0.0]), [0.5, 0.5]);
		// The silent frame was held back; audio after it releases it first.
		assert_eq!(
			run(&mut s, &[0.0, 0.0, 0.3, 0.3]),
			[0.0, 0.0, 0.0, 0.0, 0.3, 0.3]
		);
	}

	#[test]
	fn trailing_silence_never_comes_out() {
		let mut s = skipper(true);
		assert_eq!(run(&mut s, &[0.5, 0.5, 0.0, 0.0]), [0.5, 0.5]);
		assert!(run(&mut s, &[0.0, 0.0, 0.0, 0.0]).is_empty());
		// The track ends here; the held frames are simply dropped with the skipper.
	}

	#[test]
	fn holding_is_capped_and_the_oldest_frames_come_out_first() {
		// 1 Hz stereo: at most 10 frames (20 samples) are held.
		let mut s = skipper(true);
		run(&mut s, &[0.5, 0.5]);
		let silence: Vec<f32> = (1..=12).flat_map(|i| [i as f32 * 1e-5; 2]).collect();
		let out = run(&mut s, &silence);
		assert_eq!(out, silence[..4], "the two oldest frames are let through");
		assert_eq!(s.held.len(), 20);
	}

	#[test]
	fn turning_it_off_releases_held_frames_first() {
		let mut s = skipper(true);
		run(&mut s, &[0.5, 0.5, 0.0, 0.0]);
		s.set_enabled(false);
		assert_eq!(run(&mut s, &[0.0, 0.0]), [0.0, 0.0, 0.0, 0.0]);
	}

	#[test]
	fn turning_it_on_mid_track_keeps_leading_audio() {
		let mut s = SilenceSkipper::new(false, true, 2, 1);
		assert_eq!(run(&mut s, &[0.0, 0.0]), [0.0, 0.0], "off: untouched");
		s.set_enabled(true);
		assert_eq!(run(&mut s, &[0.0, 0.0, 0.5, 0.5]), [0.0, 0.0, 0.5, 0.5]);
		assert_eq!(s.take_leading_skipped(), 0);
	}
}
