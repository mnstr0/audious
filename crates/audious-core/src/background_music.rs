//! Background music: keeps the volume even, within a track and from one track to the next, so
//! quiet passages are turned up and loud ones down. Handy for music playing in the background,
//! where nothing should get lost and nothing should jump out.
//!
//! This is a port of the "Background Music" effect from audacious-plugins
//! (`src/background_music/`), Copyright 2023 Michel Fleur, used under its licence:
//!
//! > Redistribution and use in source and binary forms, with or without modification, are
//! > permitted provided that the following conditions are met:
//! > 1. Redistributions of source code must retain the above copyright notice, this list of
//! >    conditions, and the following disclaimer.
//! > 2. Redistributions in binary form must reproduce the above copyright notice, this list of
//! >    conditions, and the following disclaimer in the documentation provided with the
//! >    distribution.
//! >
//! > This software is provided "as is" and without any warranty, express or implied. In no
//! > event shall the authors be liable for any damages arising from the use of this software.
//!
//! It uses the plugin's default settings. For every frame (one sample per channel) it:
//!
//! 1. measures how loud the music sounds, from many windows at once (400 ms down to 1 ms, the
//!    short ones counting for less), plus a long-term average over several seconds;
//! 2. follows rises in that loudness at once, and drops slowly and smoothly;
//! 3. sets the gain that brings that loudness to the target level, boosting by at most
//!    [`MAX_AMPLIFICATION_DB`].
//!
//! The audio is held back by up to [`MAX_PREDICTION_SECONDS`] while the loudness is measured
//! ahead of it (the "look-ahead"), so the volume is already going down when a loud passage
//! arrives, instead of a peak getting through first. The engine treats that held-back audio
//! like the resampler's: it is handed over when the stream ends or the effect is switched off,
//! so nothing is lost or added.

use std::collections::VecDeque;

/// The loudness the effect aims for, in dB.
const TARGET_LEVEL_DB: f32 = -12.0;
/// The most quiet music is turned up, in dB.
const MAX_AMPLIFICATION_DB: f32 = 10.0;
/// How much the long-term average counts compared to the fast loudness measurement, from 0 to 2.
/// Lower sounds more like the radio (quiet passages are pulled up quickly); higher sounds less
/// compressed.
const SLOW_WEIGHT: f32 = 0.5;

/// How quickly the gain recovers after a loud passage, in seconds.
const RELEASE_SECONDS: f64 = 0.4;
/// Length of the long-term loudness average, in seconds.
const LONG_TERM_SECONDS: f64 = 6.3;
/// Scale factors the original uses so its measurements match the Audacious level meter.
const SLOW_FUDGE: f32 = 2.0;
const FAST_FUDGE: f32 = 3.0;

/// The longest loudness window, in seconds. Windows this long count fully.
const LONGEST_WINDOW_SECONDS: f32 = 0.400;
/// The shortest loudness window, in seconds.
const SHORTEST_WINDOW_SECONDS: f32 = 0.001;
/// The length given to a single sample when working out how much it counts, in seconds.
const PEAK_SECONDS: f32 = 0.000_01;
/// How fast a window's weight falls as it gets shorter (weight = relative length ^ this).
const WEIGHT_POWER: f32 = 0.25;
/// The longest look-ahead, in seconds.
const MAX_PREDICTION_SECONDS: f32 = 0.03;
/// How many windows there are between the longest and shortest, not counting the longest.
const WINDOW_STEPS: usize = 24;

/// Squared samples are summed as whole numbers, multiplied by this first, so long running sums
/// don't drift the way floating-point sums do.
const INPUT_SCALE: f32 = 4e9;

/// Smoothing twice in a row makes the release slower than the time asked for; this corrects
/// for it.
const DOUBLE_SMOOTHING_CORRECTION: f64 = 0.465_941_272_863;

/// What the effect has learned about how loud the music has been: the values that describe the
/// music rather than the sample rate. Handed from one output stream to the next when the sample
/// rate changes, so the levelling carries on instead of starting over (as Audacious does).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LoudnessMemory {
	/// The long-term loudness average.
	long_term: f64,
	/// The two smoothing stages of the release envelope (how far the volume has recovered
	/// since the last loud passage).
	release_first: f64,
	release_second: f64,
}

/// The background music effect for one output stream. Runs on interleaved `f32` samples.
pub(crate) struct BackgroundMusic {
	enabled: bool,
	sample_rate: u32,
	channels: usize,
	detector: Detector,
	/// Audio waiting for the loudness measurement to get ahead of it, interleaved.
	read_ahead: VecDeque<f32>,
	/// How many frames the look-ahead holds once it is full.
	read_ahead_frames: usize,
}

impl BackgroundMusic {
	/// The effect for a stream with this sample rate and channel count, on or off.
	pub(crate) fn new(enabled: bool, sample_rate: u32, channels: usize) -> Self {
		let detector = Detector::new(sample_rate);
		let read_ahead_frames = detector.loudness.latency();
		Self {
			enabled,
			sample_rate,
			channels: channels.max(1),
			detector,
			read_ahead: VecDeque::new(),
			read_ahead_frames,
		}
	}

	/// Turn the effect on or off. Turning it off moves the audio it is holding back onto the end
	/// of `out`, so nothing is lost. Turning it on starts measuring afresh.
	pub(crate) fn set_enabled(&mut self, on: bool, out: &mut Vec<f32>) {
		if on == self.enabled {
			return;
		}
		if on {
			self.detector = Detector::new(self.sample_rate);
		} else {
			self.drain(out);
		}
		self.enabled = on;
	}

	/// True if the effect is on (and so changes the samples).
	pub(crate) fn is_enabled(&self) -> bool {
		self.enabled
	}

	/// What the effect has learned about the music's loudness, to pass on to the effect of the
	/// next output stream. `None` while it is off, since it isn't measuring then.
	pub(crate) fn memory(&self) -> Option<LoudnessMemory> {
		self.enabled.then(|| self.detector.memory())
	}

	/// Carry on from `memory`, taken from the previous stream's effect, instead of starting
	/// afresh. The measurements tied to the sample rate (the loudness windows) still start over;
	/// they fill within a fraction of a second. Does nothing while the effect is off.
	pub(crate) fn carry_on_from(&mut self, memory: LoudnessMemory) {
		if self.enabled {
			self.detector.restore(memory);
		}
	}

	/// Throw away the audio being held back (after a seek or track change). The loudness
	/// measured so far is kept, so the volume carries on smoothly.
	pub(crate) fn reset(&mut self) {
		self.read_ahead.clear();
	}

	/// How many frames of audio the effect is holding back.
	pub(crate) fn held_frames(&self) -> u64 {
		(self.read_ahead.len() / self.channels) as u64
	}

	/// Process `samples` in place and return how many of them are ready. The rest of the slice
	/// is left over: the caller drops it. While the look-ahead fills up, fewer samples come out
	/// than went in; after that, as many. When the effect is off, every sample is ready and
	/// untouched.
	pub(crate) fn process(&mut self, samples: &mut [f32]) -> usize {
		if !self.enabled {
			return samples.len();
		}
		let ch = self.channels;
		let full = self.read_ahead_frames * ch;
		let whole_frames = samples.len() - samples.len() % ch;
		let mut written = 0;
		for start in (0..whole_frames).step_by(ch) {
			let frame = &samples[start..start + ch];
			let gain = self.detector.gain(frame);
			self.read_ahead.extend(frame);
			if self.read_ahead.len() > full {
				// The oldest frame gets the gain measured on the newest one: that is the
				// look-ahead. `written` never passes `start`, so this only overwrites samples
				// already moved into `read_ahead`.
				let slots = &mut samples[written..written + ch];
				for (slot, sample) in slots.iter_mut().zip(self.read_ahead.drain(..ch)) {
					*slot = sample * gain;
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
		while self.read_ahead.len() >= self.channels {
			let gain = self.detector.gain(&silence);
			out.extend(self.read_ahead.drain(..self.channels).map(|s| s * gain));
		}
	}
}

/// Works out the gain for each frame from how loud the music is.
struct Detector {
	/// The target level as a linear value.
	target: f32,
	/// Loudness below this gets the maximum gain rather than more.
	minimum_detection: f32,
	loudness: PerceivedLoudness,
	long_term: Smoothing,
	long_term_value: f64,
	release: Envelope,
}

impl Detector {
	fn new(sample_rate: u32) -> Self {
		let target = db_to_linear(TARGET_LEVEL_DB);
		let rate = f64::from(sample_rate);
		let slow_weight = (2.0 * SLOW_WEIGHT * SLOW_FUDGE).powi(2);
		// Start both measurements as if the music had been at the target level, so switching on
		// leaves the volume where it is. The original passes the target as a mean square to the
		// release (which follows an RMS) and as an RMS to the loudness (which takes a mean
		// square); that made the effect turn the music down for the first second or so.
		let mut release = Envelope::new(RELEASE_SECONDS * rate, 0);
		release.set_output(f64::from(target));
		Self {
			target,
			minimum_detection: target / db_to_linear(MAX_AMPLIFICATION_DB),
			loudness: PerceivedLoudness::new(sample_rate, target * target),
			// Averaging squared samples follows rises twice as fast as drops, and the drop is
			// what decides how long the gain takes to come back, so the time is halved.
			long_term: Smoothing::new(LONG_TERM_SECONDS / 2.0 * rate, f64::from(slow_weight)),
			long_term_value: 0.0,
			release,
		}
	}

	fn memory(&self) -> LoudnessMemory {
		LoudnessMemory {
			long_term: self.long_term_value,
			release_first: self.release.first,
			release_second: self.release.second,
		}
	}

	fn restore(&mut self, memory: LoudnessMemory) {
		self.long_term_value = memory.long_term;
		self.release.first = memory.release_first;
		self.release.second = memory.release_second;
	}

	/// Measure one frame and return the gain for the audio the look-ahead is holding back.
	fn gain(&mut self, frame: &[f32]) -> f32 {
		let mut square_sum = 0.0_f32;
		let mut square_max = 0.0_f32;
		for &sample in frame {
			let square = sample * sample;
			square_max = square_max.max(square);
			square_sum += square;
		}
		let squared = square_sum / frame.len() as f32 + square_max;

		let perceived = FAST_FUDGE * self.loudness.mean_squared(squared);
		self.long_term
			.apply(&mut self.long_term_value, f64::from(squared));
		let rms = self.long_term_value.max(f64::from(perceived)).sqrt();
		let detected = self.release.follow(rms) as f32;
		self.target / self.minimum_detection.max(detected)
	}
}

/// Smoothing like a simple RC filter: each step moves the value part of the way towards the
/// input, so a sudden change fades in over about `samples` steps.
#[derive(Debug, Clone, Copy)]
struct Smoothing {
	keep: f64,
	take: f64,
}

impl Smoothing {
	/// Smoothing over about `samples` steps, with the input multiplied by `scale`.
	fn new(samples: f64, scale: f64) -> Self {
		let count = samples.abs();
		let keep = if count > 0.0 {
			(-1.0 / count).exp()
		} else {
			0.0
		};
		Self {
			keep,
			take: scale.abs() * (1.0 - keep),
		}
	}

	/// Move `value` one step towards `input`.
	fn apply(&self, value: &mut f64, input: f64) {
		*value = self.keep * *value + self.take * input;
	}
}

/// Follows rises in its input at once; when the input falls, optionally holds for a while, then
/// glides down smoothly (smoothed twice, so there is no corner where the glide starts).
struct Envelope {
	smoothing: Smoothing,
	first: f64,
	second: f64,
	hold_samples: u32,
	hold_left: u32,
}

impl Envelope {
	/// An envelope that glides down over about `samples` steps after holding for
	/// `hold_samples`.
	fn new(samples: f64, hold_samples: u32) -> Self {
		Self {
			smoothing: Smoothing::new(samples * DOUBLE_SMOOTHING_CORRECTION, 1.0),
			first: 0.0,
			second: 0.0,
			hold_samples,
			hold_left: 0,
		}
	}

	fn set_output(&mut self, value: f64) {
		self.first = value;
		self.second = value;
		self.hold_left = self.hold_samples;
	}

	/// Take one input step and return the envelope.
	fn follow(&mut self, signal: f64) -> f64 {
		if signal > self.second {
			self.set_output(signal);
		} else if self.hold_left > 0 {
			self.hold_left -= 1;
		} else {
			self.smoothing.apply(&mut self.first, signal);
			self.smoothing.apply(&mut self.second, self.first);
		}
		self.second
	}
}

/// One loudness window: a running sum of squared samples.
struct Window {
	sum: u64,
	/// How far back the sample that leaves the sum is, counted from the newest (0 = newest).
	delay: usize,
	scale: f32,
}

impl Window {
	fn new(metrics: &Metrics) -> Self {
		Self {
			sum: 0,
			delay: metrics.latency_samples.saturating_sub(1),
			scale: metrics.weight * metrics.weight / metrics.window_samples as f32,
		}
	}

	/// Add the newest value, remove the one leaving the window, and return the weighted mean.
	/// Wrapping arithmetic matches the original's unsigned sums; everything removed was added
	/// earlier, so the sum never really goes below zero.
	fn add_and_take(&mut self, add: u64, take: u64) -> f32 {
		self.sum = self.sum.wrapping_add(add).wrapping_sub(take);
		self.scale * self.sum as f32
	}
}

/// Length, look-ahead and weight of one loudness window.
struct Metrics {
	window_samples: usize,
	latency_samples: usize,
	weight: f32,
}

impl Metrics {
	/// Window `step` of [`WINDOW_STEPS`]: step 0 is the longest, the last step the shortest,
	/// spaced evenly on a log scale.
	fn for_step(step: usize, sample_rate: u32) -> Self {
		let ratio = SHORTEST_WINDOW_SECONDS / LONGEST_WINDOW_SECONDS;
		let position = step.min(WINDOW_STEPS) as f32 / WINDOW_STEPS as f32;
		let seconds = LONGEST_WINDOW_SECONDS * ratio.powf(position);
		let latency = seconds.min(MAX_PREDICTION_SECONDS);
		Self {
			window_samples: seconds_to_samples(seconds, sample_rate),
			latency_samples: seconds_to_samples(latency, sample_rate),
			weight: window_weight(seconds),
		}
	}
}

/// How much a window of `seconds` counts: 1 for the longest, less for shorter ones, since a
/// short burst doesn't sound as loud as a sustained sound at the same level.
fn window_weight(seconds: f32) -> f32 {
	let relative = seconds.clamp(PEAK_SECONDS, LONGEST_WINDOW_SECONDS) / LONGEST_WINDOW_SECONDS;
	relative.powf(WEIGHT_POWER)
}

/// `seconds` as a whole number of samples, at least 1.
fn seconds_to_samples(seconds: f32, sample_rate: u32) -> usize {
	((seconds * sample_rate as f32).round() as usize).max(1)
}

/// How loud the music sounds: the loudest of all the weighted windows, followed by an envelope
/// that rises at once and falls slowly.
struct PerceivedLoudness {
	/// The last [`Self::latency`] squared values, oldest first.
	history: VecDeque<u64>,
	/// The longest window first.
	windows: Vec<Window>,
	latency: usize,
	envelope: Envelope,
	peak_weight: f32,
}

impl PerceivedLoudness {
	/// Measurement at `sample_rate`, started as if the mean square `initial_squared` had been
	/// measured for a while.
	fn new(sample_rate: u32, initial_squared: f32) -> Self {
		let longest = Metrics::for_step(0, sample_rate);
		let latency = longest.latency_samples;
		let windows = (0..=WINDOW_STEPS)
			.map(|step| Window::new(&Metrics::for_step(step, sample_rate)))
			.collect();
		let hold = u32::try_from(longest.window_samples).unwrap_or(u32::MAX);
		let mut loudness = Self {
			history: VecDeque::from(vec![0; latency]),
			windows,
			latency,
			envelope: Envelope::new(longest.window_samples as f64, hold),
			peak_weight: window_weight(0.0),
		};
		for _ in 0..=latency {
			loudness.mean_squared(initial_squared);
		}
		loudness
	}

	/// How many samples ahead the measurement looks.
	fn latency(&self) -> usize {
		self.latency
	}

	/// Add one squared value and return the perceived mean square.
	fn mean_squared(&mut self, squared: f32) -> f32 {
		// A float-to-integer `as` cast saturates, so NaN becomes 0 rather than garbage.
		let value = (squared * INPUT_SCALE).round().abs() as u64;
		let oldest = self.history.pop_front().unwrap_or(0);
		self.history.push_back(value);

		let (longest, others) = self
			.windows
			.split_first_mut()
			.expect("there is always at least one window");
		let mut loudest = longest.add_and_take(value, oldest);
		loudest = loudest.max(value as f32 * self.peak_weight);
		let newest = self.history.len() - 1;
		for window in others {
			// `delay` is below `latency`, the history's length, so this is in range.
			let leaving = self.history[newest - window.delay];
			loudest = loudest.max(window.add_and_take(value, leaving));
		}
		self.envelope.follow(f64::from(loudest / INPUT_SCALE)) as f32
	}
}

fn db_to_linear(db: f32) -> f32 {
	10.0_f32.powf(db / 20.0)
}

#[cfg(test)]
mod tests {
	use super::*;

	const RATE: u32 = 44_100;

	/// `seconds` of a 440 Hz stereo sine with peak `amplitude`, at [`RATE`].
	fn sine(amplitude: f32, seconds: f32) -> Vec<f32> {
		sine_at(RATE, amplitude, seconds)
	}

	/// `seconds` of a 440 Hz stereo sine with peak `amplitude`, at `rate`.
	fn sine_at(rate: u32, amplitude: f32, seconds: f32) -> Vec<f32> {
		let frames = (seconds * rate as f32) as usize;
		(0..frames)
			.flat_map(|i| {
				let t = i as f32 / rate as f32;
				let s = amplitude * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
				[s, s]
			})
			.collect()
	}

	/// Run `input` through a fresh effect, then drain it, giving one output sample per input.
	fn run(input: &[f32]) -> Vec<f32> {
		let mut effect = BackgroundMusic::new(true, RATE, 2);
		let mut out = input.to_vec();
		let kept = effect.process(&mut out);
		out.truncate(kept);
		effect.drain(&mut out);
		out
	}

	fn peak(samples: &[f32]) -> f32 {
		samples.iter().fold(0.0, |m, s| m.max(s.abs()))
	}

	#[test]
	fn off_leaves_samples_untouched() {
		let input = sine(0.3, 0.5);
		let mut out = input.clone();
		let mut effect = BackgroundMusic::new(false, RATE, 2);
		assert_eq!(effect.process(&mut out), input.len());
		assert_eq!(out, input);
	}

	#[test]
	fn nothing_is_lost_or_added() {
		let input = sine(0.3, 0.5);
		let mut effect = BackgroundMusic::new(true, RATE, 2);
		let mut out = input.clone();
		let kept = effect.process(&mut out);
		let held = (input.len() - kept) / 2;
		assert_eq!(held, effect.held_frames() as usize);
		assert_eq!(
			held,
			(0.03 * RATE as f32).round() as usize,
			"30 ms look-ahead"
		);
		out.truncate(kept);
		effect.drain(&mut out);
		assert_eq!(out.len(), input.len());
		assert_eq!(effect.held_frames(), 0);
	}

	#[test]
	fn chunk_size_does_not_change_the_result() {
		let input = sine(0.2, 1.0);
		let whole = run(&input);

		let mut effect = BackgroundMusic::new(true, RATE, 2);
		let mut out = Vec::new();
		for chunk in input.chunks(2 * 333) {
			let mut chunk = chunk.to_vec();
			let kept = effect.process(&mut chunk);
			out.extend_from_slice(&chunk[..kept]);
		}
		effect.drain(&mut out);
		assert_eq!(out, whole);
	}

	#[test]
	fn quiet_music_is_turned_up_by_at_most_the_maximum() {
		let input = sine(0.01, 3.0);
		let out = run(&input);
		let gain = peak(&out[out.len() / 2..]) / peak(&input[input.len() / 2..]);
		let max = db_to_linear(MAX_AMPLIFICATION_DB);
		assert!((gain - max).abs() < 0.01, "gain {gain}, max {max}");
	}

	#[test]
	fn loud_music_is_turned_down() {
		let input = sine(0.9, 3.0);
		let out = run(&input);
		let late = peak(&out[out.len() / 2..]);
		assert!(late < 0.5, "loud sine still peaks at {late}");
		assert!(late > 0.05, "loud sine nearly silenced: {late}");
	}

	#[test]
	fn quiet_and_loud_music_end_up_closer_in_level() {
		let quiet = run(&sine(0.05, 3.0));
		let loud = run(&sine(0.8, 3.0));
		let before = 0.8 / 0.05;
		let after = peak(&loud[loud.len() / 2..]) / peak(&quiet[quiet.len() / 2..]);
		assert!(after < before / 4.0, "level ratio {after}, was {before}");
	}

	#[test]
	fn the_volume_goes_down_before_a_loud_passage_arrives() {
		let mut input = sine(0.05, 2.0);
		let step = input.len();
		input.extend(sine(0.8, 0.5));
		let out = run(&input);
		// Output frame `i` is input frame `i`, so the gain is a plain ratio.
		let gain_at = |frames_before_step: usize| {
			let i = step - 2 * frames_before_step;
			let window = i - 2 * 200..i;
			peak(&out[window.clone()]) / peak(&input[window])
		};
		let long_before = gain_at(RATE as usize / 10);
		let just_before = gain_at(RATE as usize / 200);
		assert!(
			just_before < long_before * 0.9,
			"gain {just_before} just before the loud part, {long_before} earlier"
		);
	}

	#[test]
	fn switching_on_does_not_dip_the_volume() {
		// Quiet music, which the effect should only ever turn up. The original plugin started
		// its measurements from a level far louder than the target, so the first second or so
		// came out at about half volume.
		let input = sine(0.05, 1.0);
		let out = run(&input);
		let tenth = 2 * RATE as usize / 10;
		for step in 0..10 {
			let gain = gain_over(&out, &input, step * tenth..(step + 1) * tenth);
			assert!(
				gain > 0.95,
				"gain {gain} between {} and {} ms",
				step * 100,
				(step + 1) * 100
			);
		}
	}

	#[test]
	fn turning_off_hands_back_the_held_audio() {
		let input = sine(0.3, 0.5);
		let mut effect = BackgroundMusic::new(true, RATE, 2);
		let mut out = input.clone();
		let kept = effect.process(&mut out);
		out.truncate(kept);
		effect.set_enabled(false, &mut out);
		assert_eq!(out.len(), input.len());
		assert!(!effect.is_enabled());

		let mut more = input.clone();
		assert_eq!(effect.process(&mut more), input.len());
		assert_eq!(more, input, "off again: untouched");
	}

	#[test]
	fn reset_drops_the_held_audio() {
		let mut effect = BackgroundMusic::new(true, RATE, 2);
		let mut out = sine(0.3, 0.5);
		effect.process(&mut out);
		assert!(effect.held_frames() > 0);
		effect.reset();
		assert_eq!(effect.held_frames(), 0);
		let mut drained = Vec::new();
		effect.drain(&mut drained);
		assert!(drained.is_empty());
	}

	/// Gain over a stretch of output: output peak over input peak.
	fn gain_over(out: &[f32], input: &[f32], range: std::ops::Range<usize>) -> f32 {
		peak(&out[range.clone()]) / peak(&input[range])
	}

	#[test]
	fn levelling_carries_on_across_a_sample_rate_change() {
		// A loud passage at 44.1 kHz, long enough for the long-term average to build up.
		let first = sine(0.8, 8.0);
		let mut before = BackgroundMusic::new(true, RATE, 2);
		let mut out = first.clone();
		let kept = before.process(&mut out);
		let settled = gain_over(&out[..kept], &first, kept - 2 * 4410..kept);
		let memory = before.memory().expect("the effect is on");

		// The same music continues on a new 96 kHz stream: the first 200 ms of it.
		let rate = 96_000;
		let next = sine_at(rate, 0.8, 1.0);
		let start = |carry: bool| {
			let mut effect = BackgroundMusic::new(true, rate, 2);
			if carry {
				effect.carry_on_from(memory);
			}
			let mut out = next.clone();
			let kept = effect.process(&mut out);
			gain_over(&out[..kept], &next, 0..2 * 19_200)
		};
		let carried = start(true);
		let fresh = start(false);

		assert!(
			(carried - settled).abs() < (fresh - settled).abs(),
			"carried {carried}, fresh {fresh}, settled {settled}"
		);
		assert!(
			(carried - settled).abs() < settled * 0.1,
			"carried {carried} should be close to settled {settled}"
		);
	}

	#[test]
	fn an_effect_that_is_off_has_nothing_to_pass_on() {
		let mut effect = BackgroundMusic::new(false, RATE, 2);
		assert_eq!(effect.memory(), None);

		let memory = BackgroundMusic::new(true, RATE, 2)
			.memory()
			.expect("the effect is on");
		effect.carry_on_from(memory);
		let input = sine(0.3, 0.5);
		let mut out = input.clone();
		assert_eq!(effect.process(&mut out), input.len());
		assert_eq!(out, input, "still off: untouched");
	}
}
