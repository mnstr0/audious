//! Crossfade: the end of one track is mixed into the start of the next, one fading out while
//! the other fades in.
//!
//! The engine decodes one track at a time, so it can't play two at once. Instead, near the end
//! of a track a [`TailHold`] keeps its last few seconds back rather than playing them. When the
//! track ends and the next one starts, a [`Fade`] mixes that held tail into the next track's
//! first samples.
//!
//! Both work on samples after channel remapping and ReplayGain (each track keeps its own gain)
//! and before resampling, so the outgoing and incoming tracks must share a sample rate.

use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::time::Duration;

/// Holding starts this long before the fade is due. The exact end of a track is only known once
/// it has been decoded, and the duration in the file can be a little off, so the hold starts
/// early; holding longer than needed just lets the oldest frames through, which costs nothing.
const HOLD_MARGIN: Duration = Duration::from_secs(10);

/// Holding never starts before this much of the track has been decoded. Holding back audio at
/// the very start would delay the first note, since the output has to wait for the held
/// seconds to be decoded first.
const MIN_HOLD_START: Duration = Duration::from_secs(3);

/// Number of frames in `time` at `sample_rate`.
fn frames(time: Duration, sample_rate: u32) -> u64 {
	(time.as_secs_f64() * f64::from(sample_rate)) as u64
}

/// Keeps the last part of one track's samples back, so it can be faded into the next track.
/// Create one per track (and again after a seek).
pub(crate) struct TailHold {
	channels: usize,
	sample_rate: u32,
	/// Fade length in frames: at most this many frames are held. `0` means crossfade is off.
	fade_frames: u64,
	/// Frames seen so far, counted from the start of the file.
	position: u64,
	/// The track's length in frames, if the file says.
	duration: Option<u64>,
	/// Held samples (interleaved), oldest first.
	held: VecDeque<f32>,
	/// Reused output buffer, so a new one isn't allocated for every chunk.
	scratch: Vec<f32>,
}

impl TailHold {
	/// A hold for a track of `duration` with `channels` channels at `sample_rate`, decoded from
	/// `start` onwards. `fade` is the crossfade length, `None` when crossfade is off.
	pub(crate) fn new(
		fade: Option<Duration>,
		start: Duration,
		duration: Option<Duration>,
		channels: usize,
		sample_rate: u32,
	) -> Self {
		Self {
			channels: channels.max(1),
			sample_rate,
			fade_frames: fade.map_or(0, |f| frames(f, sample_rate)),
			position: frames(start, sample_rate),
			duration: duration.map(|d| frames(d, sample_rate)),
			held: VecDeque::new(),
			scratch: Vec::new(),
		}
	}

	/// Change the fade length part-way through a track (`None` turns crossfade off). When
	/// turned off, anything held comes out with the next chunk, so no audio is lost.
	pub(crate) fn set_fade(&mut self, fade: Option<Duration>) {
		self.fade_frames = fade.map_or(0, |f| frames(f, self.sample_rate));
	}

	/// The frame from which samples are held: [`HOLD_MARGIN`] before the fade is due, but never
	/// in the first [`MIN_HOLD_START`]. Without a known duration, holding starts at that minimum.
	fn hold_from(&self) -> u64 {
		let earliest = frames(MIN_HOLD_START, self.sample_rate);
		let margin = frames(HOLD_MARGIN, self.sample_rate);
		match self.duration {
			Some(duration) => duration
				.saturating_sub(self.fade_frames + margin)
				.max(earliest),
			None => earliest,
		}
	}

	/// Take back the samples (interleaved) that might be the track's tail, in place. Older held
	/// samples come out as newer ones replace them, so at most the fade length is held.
	pub(crate) fn apply(&mut self, samples: &mut Vec<f32>) {
		let max_held = self.fade_frames as usize * self.channels;
		let hold_from = self.hold_from();
		self.scratch.clear();
		// Crossfade was turned off while samples were held: they go first.
		if max_held == 0 {
			self.scratch.extend(self.held.drain(..));
		}
		for frame in samples.chunks(self.channels) {
			self.position += 1;
			// Once holding has begun it carries on, so samples never come out of order.
			let holding = max_held > 0 && (self.position > hold_from || !self.held.is_empty());
			if !holding {
				self.scratch.extend_from_slice(frame);
				continue;
			}
			self.held.extend(frame);
			while self.held.len() > max_held {
				self.scratch.extend(self.held.drain(..self.channels));
			}
		}
		std::mem::swap(samples, &mut self.scratch);
	}

	/// The held tail, once the track has ended. Empty if nothing was held (crossfade off, or
	/// the track ended before holding started).
	pub(crate) fn take(&mut self) -> Vec<f32> {
		self.held.drain(..).collect()
	}
}

/// Mixes an outgoing track's tail into the start of the incoming one.
pub(crate) struct Fade {
	/// The outgoing track's tail (interleaved).
	tail: Vec<f32>,
	channels: usize,
	/// Frames of the tail already mixed.
	done: usize,
}

impl Fade {
	/// A fade over the whole of `tail`, which has `channels` channels.
	pub(crate) fn new(tail: Vec<f32>, channels: usize) -> Self {
		Self {
			tail,
			channels: channels.max(1),
			done: 0,
		}
	}

	fn total(&self) -> usize {
		self.tail.len() / self.channels
	}

	/// Mix the next part of the tail into `incoming` (the next track's samples, same channel
	/// count), fading the tail out and `incoming` in. Frames past the end of the fade are left
	/// untouched.
	pub(crate) fn mix(&mut self, incoming: &mut [f32]) {
		let total = self.total();
		for frame in incoming.chunks_mut(self.channels) {
			if self.done >= total {
				break;
			}
			let (fade_out, fade_in) = gains(self.done, total);
			let tail = &self.tail[self.done * self.channels..][..self.channels];
			for (sample, &old) in frame.iter_mut().zip(tail) {
				*sample = *sample * fade_in + old * fade_out;
			}
			self.done += 1;
		}
	}

	/// True once the whole tail has been mixed in.
	pub(crate) fn is_done(&self) -> bool {
		self.done >= self.total()
	}

	/// The part of the tail not yet mixed, still fading out. Used when the incoming track ends
	/// before the fade does (a very short track), so the rest plays after it.
	pub(crate) fn finish(self) -> Vec<f32> {
		let total = self.total();
		let mut rest = Vec::with_capacity((total - self.done.min(total)) * self.channels);
		for frame in self.done..total {
			let (fade_out, _) = gains(frame, total);
			let tail = &self.tail[frame * self.channels..][..self.channels];
			rest.extend(tail.iter().map(|s| s * fade_out));
		}
		rest
	}
}

/// Gains `(fade_out, fade_in)` for frame `frame` of a `total`-frame fade. This is an
/// "equal-power" curve (a quarter of a cosine and a sine): the combined loudness stays even
/// through the fade, where straight lines would dip in the middle.
fn gains(frame: usize, total: usize) -> (f32, f32) {
	let t = (frame as f32 + 0.5) / total as f32;
	let angle = t * FRAC_PI_2;
	(angle.cos(), angle.sin())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Run `input` through `hold` and return what comes out.
	fn run(hold: &mut TailHold, input: &[f32]) -> Vec<f32> {
		let mut samples = input.to_vec();
		hold.apply(&mut samples);
		samples
	}

	/// Mono samples 1.0, 2.0, … `n`.
	fn ramp(n: usize) -> Vec<f32> {
		(1..=n).map(|i| i as f32).collect()
	}

	#[test]
	fn nothing_is_held_when_crossfade_is_off() {
		let mut hold = TailHold::new(None, Duration::ZERO, None, 1, 1);
		let input = ramp(20);
		assert_eq!(run(&mut hold, &input), input);
		assert!(hold.take().is_empty());
	}

	#[test]
	fn the_last_fade_length_is_held_back() {
		// 1 Hz mono, 2 s fade, no known duration: holding starts after 3 s.
		let fade = Some(Duration::from_secs(2));
		let mut hold = TailHold::new(fade, Duration::ZERO, None, 1, 1);
		let out = run(&mut hold, &ramp(10));
		assert_eq!(
			out,
			ramp(8),
			"everything but the last two frames comes out, in order"
		);
		assert_eq!(hold.take(), [9.0, 10.0]);
	}

	#[test]
	fn the_start_of_a_track_is_never_held() {
		// A 4 s track with a 2 s fade would want to hold from 0 s, but the first 3 s always
		// play straight away.
		let fade = Some(Duration::from_secs(2));
		let duration = Some(Duration::from_secs(4));
		let mut hold = TailHold::new(fade, Duration::ZERO, duration, 1, 1);
		assert_eq!(run(&mut hold, &[1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
		assert!(run(&mut hold, &[4.0]).is_empty());
		assert_eq!(hold.take(), [4.0]);
	}

	#[test]
	fn holding_starts_ten_seconds_before_the_fade() {
		// 30 s track, 5 s fade: holding starts at 15 s.
		let fade = Some(Duration::from_secs(5));
		let duration = Some(Duration::from_secs(30));
		let hold = TailHold::new(fade, Duration::ZERO, duration, 1, 1);
		assert_eq!(hold.hold_from(), 15);
	}

	#[test]
	fn a_seek_counts_from_the_new_position() {
		let fade = Some(Duration::from_secs(2));
		let start = Duration::from_secs(5);
		let mut hold = TailHold::new(fade, start, None, 1, 1);
		// Already past the 3 s minimum, so holding starts at once.
		assert_eq!(run(&mut hold, &[1.0, 2.0, 3.0]), [1.0]);
	}

	#[test]
	fn turning_crossfade_off_releases_the_held_tail_first() {
		let fade = Some(Duration::from_secs(2));
		let mut hold = TailHold::new(fade, Duration::ZERO, None, 1, 1);
		run(&mut hold, &ramp(5));
		hold.set_fade(None);
		assert_eq!(run(&mut hold, &[6.0]), [4.0, 5.0, 6.0]);
	}

	#[test]
	fn stereo_frames_are_held_whole() {
		let fade = Some(Duration::from_secs(1));
		let mut hold = TailHold::new(fade, Duration::ZERO, None, 2, 1);
		let input = [1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0, 5.0, -5.0];
		assert_eq!(run(&mut hold, &input), input[..8]);
		assert_eq!(hold.take(), [5.0, -5.0]);
	}

	#[test]
	fn the_fade_moves_from_the_old_track_to_the_new() {
		let mut fade = Fade::new(vec![1.0; 4], 1);
		let mut incoming = vec![0.0; 6];
		fade.mix(&mut incoming);
		assert!(fade.is_done());
		// The old track fades out over the four frames…
		assert!(incoming[..4].windows(2).all(|w| w[0] > w[1]));
		assert!(incoming[0] > 0.9 && incoming[3] < 0.3);
		// …and frames after the fade are the new track alone.
		assert_eq!(incoming[4..], [0.0, 0.0]);

		let mut fade = Fade::new(vec![0.0; 4], 1);
		let mut incoming = vec![1.0; 4];
		fade.mix(&mut incoming);
		assert!(
			incoming.windows(2).all(|w| w[0] < w[1]),
			"the new track fades in"
		);
	}

	#[test]
	fn equal_power_gains_keep_the_total_power_level() {
		for frame in 0..10 {
			let (out, inc) = gains(frame, 10);
			assert!((out * out + inc * inc - 1.0).abs() < 1e-5);
		}
	}

	#[test]
	fn a_fade_can_span_several_chunks() {
		let mut whole = vec![0.5; 6];
		Fade::new(ramp(6), 1).mix(&mut whole);

		let mut fade = Fade::new(ramp(6), 1);
		let mut first = vec![0.5; 4];
		let mut second = vec![0.5; 2];
		fade.mix(&mut first);
		assert!(!fade.is_done());
		fade.mix(&mut second);
		assert!(fade.is_done());
		first.extend(second);
		assert_eq!(first, whole);
	}

	#[test]
	fn an_unfinished_fade_hands_back_the_rest_faded_out() {
		let mut fade = Fade::new(vec![1.0; 4], 1);
		fade.mix(&mut [0.0, 0.0]);
		let rest = fade.finish();
		assert_eq!(rest.len(), 2);
		assert!(rest[0] > rest[1] && rest[1] > 0.0);
	}
}
