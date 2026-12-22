//! Limiter: turns the volume down for a moment when a peak is too loud to fit, instead of
//! letting the sound card cut it off flat, which is heard as harsh crackling.
//!
//! Peaks go past full scale when the equalizer, a ReplayGain pre-amp or background music turns
//! the music up, and in many loud MP3 and AAC files as they are. The limiter holds the audio
//! back by [`LOOK_AHEAD_SECONDS`], so it sees each peak coming. The volume glides down to just
//! where the peak fits, reaches that as the peak arrives, and recovers over about
//! [`RELEASE_SECONDS`]. All channels are turned down together, so the stereo image stays put.
//! Music that fits is not changed at all, not even in its last bit.
//!
//! Like background music, it hands over what it holds back when the stream ends or it is
//! switched off, so nothing is lost or added.

use std::collections::VecDeque;

/// The loudest sample that still fits.
const FULL_SCALE: f32 = 1.0;
/// How far ahead the limiter looks, which is also how long the volume takes to go down.
const LOOK_AHEAD_SECONDS: f64 = 0.005;
/// How long the volume takes to recover most of the way after a peak.
const RELEASE_SECONDS: f64 = 0.1;
/// Once the volume is this close to 1.0, the rest is far too little to hear.
const NEARLY_FULL: f64 = 0.999_99;

/// The limiter for one output stream. Runs on interleaved `f32` samples.
pub(crate) struct Limiter {
	enabled: bool,
	channels: usize,
	/// How many frames the look-ahead holds once it is full.
	look_ahead: usize,
	/// Audio waiting for its peaks to be seen, interleaved.
	held: VecDeque<f32>,
	/// Frames seen so far, to tell how old the entries of `peaks` are.
	seen: u64,
	/// The peaks within the look-ahead that may still decide the volume: when each was seen, and
	/// the volume at which it fits. A peak followed by a louder one doesn't matter any more, so
	/// it is dropped; the volumes therefore only go up from front to back.
	peaks: VecDeque<(u64, f64)>,
	/// The volume the peaks ask for: it drops at once and climbs back slowly.
	level: f64,
	/// `level` for each of the last `look_ahead + 1` frames, and their sum. The volume used is
	/// their average, which turns the sudden drops into slopes.
	levels: VecDeque<f64>,
	sum: f64,
	/// How many of `levels` are below 1.0. With none, samples pass through untouched.
	lowered: usize,
	/// The volume last used.
	volume: f64,
	/// How much of the way back to 1.0 the volume climbs on each frame.
	recovery: f64,
}

impl Limiter {
	/// A limiter for a stream with this sample rate and channel count, on or off.
	pub(crate) fn new(enabled: bool, sample_rate: u32, channels: usize) -> Self {
		let rate = f64::from(sample_rate.max(1));
		let look_ahead = (LOOK_AHEAD_SECONDS * rate).round() as usize;
		let mut limiter = Self {
			enabled,
			channels: channels.max(1),
			look_ahead,
			held: VecDeque::new(),
			seen: 0,
			peaks: VecDeque::new(),
			level: 1.0,
			levels: VecDeque::new(),
			sum: 0.0,
			lowered: 0,
			volume: 1.0,
			recovery: 1.0 - (-1.0 / (RELEASE_SECONDS * rate)).exp(),
		};
		limiter.start_at(1.0);
		limiter
	}

	/// Turn the limiter on or off. Turning it off moves the audio it is holding back onto the
	/// end of `out`, so nothing is lost. If it was turning the music down, the volume then
	/// climbs back gradually, so it doesn't click.
	pub(crate) fn set_enabled(&mut self, on: bool, out: &mut Vec<f32>) {
		if on == self.enabled {
			return;
		}
		if on {
			self.start_at(self.volume);
		} else {
			self.drain(out);
		}
		self.enabled = on;
	}

	/// Throw away the audio being held back (after a seek or track change), and the volume with
	/// it: what plays next has nothing to be smooth with.
	pub(crate) fn reset(&mut self) {
		self.held.clear();
		self.start_at(1.0);
	}

	/// How many frames of audio the limiter is holding back.
	pub(crate) fn held_frames(&self) -> u64 {
		(self.held.len() / self.channels) as u64
	}

	/// Start afresh, as if the volume had been at `volume` for a while.
	fn start_at(&mut self, volume: f64) {
		let count = self.look_ahead + 1;
		self.peaks.clear();
		self.volume = volume;
		self.level = volume;
		self.levels.clear();
		self.levels.resize(count, volume);
		self.sum = volume * count as f64;
		self.lowered = if volume < 1.0 { count } else { 0 };
	}

	/// Process `samples` in place and return how many of them are ready. The rest of the slice
	/// is left over: the caller drops it. While the look-ahead fills up, fewer samples come out
	/// than went in; after that, as many. When the limiter is off, every sample is ready.
	pub(crate) fn process(&mut self, samples: &mut [f32]) -> usize {
		if !self.enabled {
			self.recover(samples);
			return samples.len();
		}
		let ch = self.channels;
		let whole_frames = samples.len() - samples.len() % ch;
		let mut written = 0;
		for start in (0..whole_frames).step_by(ch) {
			let frame = &samples[start..start + ch];
			self.look_at(frame);
			self.held.extend(frame);
			if self.held.len() > self.look_ahead * ch {
				// `written` never passes `start`, so this only overwrites samples already moved
				// into `held`.
				let volume = self.volume;
				let slots = &mut samples[written..written + ch];
				for (slot, sample) in slots.iter_mut().zip(self.held.drain(..ch)) {
					*slot = scaled(sample, volume);
				}
				written += ch;
			}
		}
		written
	}

	/// Move the audio being held back onto the end of `out`, as if silence followed it. Used
	/// when the stream ends.
	pub(crate) fn drain(&mut self, out: &mut Vec<f32>) {
		let silence = vec![0.0; self.channels];
		// The oldest frame goes out when the look-ahead is full, so fill it up first if a very
		// short stream never did.
		for _ in self.held.len() / self.channels..self.look_ahead {
			self.look_at(&silence);
		}
		while self.held.len() >= self.channels {
			self.look_at(&silence);
			let volume = self.volume;
			out.extend(self.held.drain(..self.channels).map(|s| scaled(s, volume)));
		}
	}

	/// Take in the newest frame, and work out the volume for the frame the look-ahead lets go.
	fn look_at(&mut self, frame: &[f32]) {
		let peak = frame.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
		if peak > FULL_SCALE && peak.is_finite() {
			let fits = f64::from(FULL_SCALE) / f64::from(peak);
			while self.peaks.back().is_some_and(|&(_, other)| other >= fits) {
				self.peaks.pop_back();
			}
			self.peaks.push_back((self.seen, fits));
		}
		let oldest = self.seen.saturating_sub(self.look_ahead as u64);
		while self.peaks.front().is_some_and(|&(seen, _)| seen < oldest) {
			self.peaks.pop_front();
		}
		self.seen += 1;

		let fits = self.peaks.front().map_or(1.0, |&(_, fits)| fits);
		// While the look-ahead fills up nothing comes out, so the volume waits before climbing.
		let filling = self.held.len() < self.look_ahead * self.channels;
		self.level = if fits < self.level {
			fits
		} else if filling {
			self.level
		} else {
			climb(self.level, self.recovery).min(fits)
		};
		self.levels.push_back(self.level);
		let gone = self.levels.pop_front().unwrap_or(1.0);
		self.sum += self.level - gone;
		self.lowered += usize::from(self.level < 1.0);
		self.lowered -= usize::from(gone < 1.0);
		if self.lowered == 0 {
			// All are 1.0. Say so exactly, without the rounding errors of all that adding.
			self.sum = self.levels.len() as f64;
		}
		// Every level in the average was worked out with the frame now leaving in sight, so none
		// of them, nor their average, is too loud for it.
		self.volume = (self.sum / self.levels.len() as f64).min(1.0);
	}

	/// After switching off: let the volume climb back to 1.0. Then samples are left untouched.
	fn recover(&mut self, samples: &mut [f32]) {
		for frame in samples.chunks_mut(self.channels) {
			if self.volume == 1.0 {
				return;
			}
			self.volume = climb(self.volume, self.recovery);
			for s in frame {
				*s = scaled(*s, self.volume);
			}
		}
	}
}

/// `volume` one frame further on its way back to 1.0.
fn climb(volume: f64, recovery: f64) -> f64 {
	let volume = volume + (1.0 - volume) * recovery;
	if volume > NEARLY_FULL { 1.0 } else { volume }
}

fn scaled(sample: f32, volume: f64) -> f32 {
	(f64::from(sample) * volume) as f32
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::glide::sharpest_corner;

	const RATE: u32 = 48_000;
	const LOOK_AHEAD: usize = 240;

	/// One second of a 100 Hz tone.
	fn tone(amplitude: f32) -> Vec<f32> {
		let turn = |i: u32| std::f32::consts::TAU * (i % 480) as f32 / 480.0;
		(0..RATE).map(|i| amplitude * turn(i).sin()).collect()
	}

	/// Everything that comes out for `samples`, fed in chunks of `chunk` samples.
	fn run(channels: usize, samples: &[f32], chunk: usize) -> Vec<f32> {
		let mut limiter = Limiter::new(true, RATE, channels);
		let mut out = Vec::new();
		for piece in samples.chunks(chunk) {
			let mut piece = piece.to_vec();
			let ready = limiter.process(&mut piece);
			out.extend(&piece[..ready]);
		}
		limiter.drain(&mut out);
		assert_eq!(limiter.held_frames(), 0);
		out
	}

	#[test]
	fn music_that_fits_is_untouched_bit_for_bit() {
		let mut music = tone(1.0);
		music[100] = -1.0;
		assert_eq!(run(1, &music, 1_000), music);
	}

	#[test]
	fn nothing_leaves_too_loud_and_nothing_is_lost() {
		// Loud tones with some lone spikes, near each other and near both ends.
		let mut music = tone(1.8);
		for (at, spike) in [(0, 3.0), (5_000, -4.0), (5_100, 6.0), (47_990, 5.0)] {
			music[at] = spike;
		}
		for chunk in [7, 1_000] {
			let out = run(1, &music, chunk);
			assert_eq!(out.len(), music.len());
			let loudest = out.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
			assert!(loudest <= 1.000_001, "{loudest}");
			assert!(loudest > 0.999, "no lower than it has to be: {loudest}");
		}
		assert_eq!(run(1, &music, 7), run(1, &music, 1_000));
	}

	#[test]
	fn a_steady_loud_tone_keeps_its_shape() {
		// 1.41 is 3 dB too loud. Cut off flat, this tone would be 13% harmonics.
		let out = run(1, &tone(1.41), 1_000);
		let settled = &out[RATE as usize / 2..][..4_800];
		let peak = settled.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
		let pure = tone(peak);
		let furthest = settled
			.iter()
			.zip(&pure)
			.fold(0.0f32, |far, (a, b)| far.max((a - b).abs()));
		assert!(furthest < 0.01, "{furthest} away from a pure tone");
	}

	#[test]
	fn all_channels_are_turned_down_together() {
		let mut music = [0.4, -0.2].repeat(2_000);
		music[2_000] = 2.0;
		let out = run(2, &music, 1_000);
		let quietest = out[1_000..2_000].iter().step_by(2);
		assert!(quietest.fold(1.0f32, |low, &s| low.min(s)) < 0.21);
		for (i, [left, right]) in out.as_chunks::<2>().0.iter().enumerate() {
			assert!(i == 1_000 || (left + 2.0 * right).abs() < 1e-6, "{i}");
		}
	}

	#[test]
	fn a_stream_shorter_than_the_look_ahead_still_comes_out() {
		assert_eq!(run(1, &[0.5, 2.0, 0.5], 3).len(), 3);
		assert!(run(1, &[0.5, 2.0, 0.5], 3)[1] <= 1.0);
		assert_eq!(run(2, &[], 2), []);
	}

	#[test]
	fn switching_on_and_off_does_not_click_or_lose_audio() {
		let quiet = tone(0.5);
		let mut limiter = Limiter::new(false, RATE, 1);
		let mut out = Vec::new();
		let feed = |limiter: &mut Limiter, samples: &[f32], out: &mut Vec<f32>| {
			let mut samples = samples.to_vec();
			let ready = limiter.process(&mut samples);
			out.extend(&samples[..ready]);
		};
		feed(&mut limiter, &quiet[..9_000], &mut out);
		limiter.set_enabled(true, &mut out);
		feed(&mut limiter, &quiet[9_000..12_000], &mut out);
		assert_eq!(limiter.held_frames(), LOOK_AHEAD as u64);
		// A spike turns the music down; switch off while it still is, and on again.
		feed(&mut limiter, &[2.0], &mut out);
		feed(&mut limiter, &quiet[12_001..13_000], &mut out);
		limiter.set_enabled(false, &mut out);
		assert!(limiter.volume < 1.0);
		feed(&mut limiter, &quiet[13_000..13_500], &mut out);
		limiter.set_enabled(true, &mut out);
		feed(&mut limiter, &quiet[13_500..14_000], &mut out);
		limiter.set_enabled(false, &mut out);
		assert_eq!(out.len(), 14_000);
		out[12_000] = (out[11_999] + out[12_001]) / 2.0; // leave the spike itself out of it
		let corner = sharpest_corner(&out);
		assert!(corner < sharpest_corner(&quiet) * 4.0, "{corner}");

		// Once the volume is back, in just over a second, samples are untouched.
		let mut rest = quiet.repeat(3);
		limiter.process(&mut rest);
		assert!(rest[2 * RATE as usize..] == quiet);
	}

	#[test]
	fn reset_forgets_the_audio_and_the_volume() {
		let mut limiter = Limiter::new(true, RATE, 1);
		limiter.process(&mut tone(2.0));
		limiter.reset();
		assert_eq!(limiter.held_frames(), 0);
		let mut quiet = tone(0.5);
		let ready = limiter.process(&mut quiet);
		assert_eq!(quiet[..ready], tone(0.5)[..ready]);
	}
}
