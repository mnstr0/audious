//! Extra stereo and mono: make the stereo image wider by pushing the left and right channels
//! further apart, or fold it into one sound that both channels play.
//!
//! Extra stereo is the same effect as Audacious's "Extra Stereo" plugin. For every frame it takes the
//! average of the two channels (the "middle" of the sound) and then moves each channel away from
//! that middle by `intensity` times its distance. An intensity of 1 changes nothing and anything
//! above 1 pushes the channels further apart (wider). The user can't set it below 1.
//!
//! Mono is the same sum with an intensity of 0: both channels play the middle. It wins over extra
//! stereo when both are on. Treating the two as one number, the "width", lets the sound glide
//! from any of them to any other, so switching them doesn't click.
//!
//! The engine runs it on the output stream, after resampling, like the equalizer. It only works
//! on stereo streams; any other channel count passes through untouched.
//!
//! Pushing the channels apart can take loud, wide music past full scale. Like Audacious, the effect
//! leaves those peaks alone. The limiter ([`crate::limiter`]) runs later and sees them coming, so it
//! turns them down smoothly if the user has it on; otherwise the output cuts them off flat, which
//! can be heard as crackling. (A small limiter in here was tried: it dropped the volume without
//! warning and took the peaks away before the real limiter could see them.)

use crate::glide::Glide;

/// The width that leaves the channels as they are.
const UNCHANGED: f32 = 1.0;
/// The width that puts the same sound on both channels.
const MONO: f32 = 0.0;

/// Lowest intensity the effect allows: 1 changes nothing.
pub const MIN_INTENSITY: f32 = 1.0;

/// Highest intensity the effect allows.
pub const MAX_INTENSITY: f32 = 5.0;

/// The intensity a freshly enabled effect starts at (Audacious's default).
pub const DEFAULT_INTENSITY: f32 = 2.5;

/// What the user chose for the extra stereo effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtraStereoSettings {
	/// Off means the samples pass through untouched, whatever the intensity says.
	pub enabled: bool,
	/// How far apart the channels are pushed: `1.0` is unchanged, and [`MAX_INTENSITY`] is the
	/// widest. Never below [`MIN_INTENSITY`].
	pub intensity: f32,
}

impl Default for ExtraStereoSettings {
	fn default() -> Self {
		Self {
			enabled: false,
			intensity: DEFAULT_INTENSITY,
		}
	}
}

impl ExtraStereoSettings {
	/// True if the effect changes the samples: it is on and the intensity is not exactly 1.
	/// When this is false the samples are not touched at all, so bit-perfect playback is kept.
	pub fn alters_audio(&self) -> bool {
		self.enabled && self.clamped_intensity() != 1.0
	}

	/// The intensity limited to `MIN_INTENSITY..=MAX_INTENSITY` (and nonsense such as NaN treated as 1,
	/// which changes nothing).
	fn clamped_intensity(&self) -> f32 {
		if self.intensity.is_finite() {
			self.intensity.clamp(MIN_INTENSITY, MAX_INTENSITY)
		} else {
			1.0
		}
	}
}

/// Runs the effect on interleaved samples of one stream. Create one per output stream.
pub(crate) struct ExtraStereo {
	channels: usize,
	/// How far apart the channels are: the intensity, [`UNCHANGED`] or [`MONO`].
	width: Glide,
}

impl ExtraStereo {
	/// An effect for a stream with `channels` interleaved channels at `sample_rate` Hz. It starts
	/// with the settings in place, without a glide.
	pub(crate) fn new(
		settings: ExtraStereoSettings,
		mono: bool,
		sample_rate: u32,
		channels: usize,
	) -> Self {
		Self {
			channels,
			width: Glide::new(width_for(settings, mono), sample_rate),
		}
	}

	/// Change the settings. The sound glides to them from the next sample processed.
	pub(crate) fn set(&mut self, settings: ExtraStereoSettings, mono: bool) {
		self.width.set(width_for(settings, mono));
	}

	/// Finish a glide still under way, for when the stream is cut (a seek or a skip): what plays
	/// next has nothing to be smooth with.
	pub(crate) fn reset(&mut self) {
		self.width.finish();
	}

	/// Whether samples pass through untouched: the width is back to normal.
	fn is_idle(&self) -> bool {
		!self.width.is_moving() && self.width.target() == UNCHANGED
	}

	/// Apply the effect to `samples` in place. Does nothing unless the effect is on (or was just
	/// switched off) and the stream is stereo.
	pub(crate) fn process(&mut self, samples: &mut [f32]) {
		if self.channels != 2 {
			return;
		}
		let (frames, _) = samples.as_chunks_mut::<2>();
		for [left, right] in frames {
			if self.is_idle() {
				return;
			}
			let width = self.width.next_frame();
			let middle = (*left + *right) / 2.0;
			*left = middle + (*left - middle) * width;
			*right = middle + (*right - middle) * width;
		}
	}
}

/// The width the settings ask for.
fn width_for(settings: ExtraStereoSettings, mono: bool) -> f32 {
	if mono {
		MONO
	} else if settings.enabled {
		settings.clamped_intensity()
	} else {
		UNCHANGED
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::glide::sharpest_corner;
	use crate::limiter::Limiter;

	const RATE: u32 = 44_100;

	fn on(intensity: f32) -> ExtraStereoSettings {
		ExtraStereoSettings {
			enabled: true,
			intensity,
		}
	}

	#[test]
	fn off_leaves_samples_alone() {
		let mut effect = ExtraStereo::new(ExtraStereoSettings::default(), false, RATE, 2);
		let mut samples = [0.5, -0.25, 0.1, 0.9];
		effect.process(&mut samples);
		assert_eq!(samples, [0.5, -0.25, 0.1, 0.9]);
	}

	#[test]
	fn intensity_one_changes_nothing_and_is_not_reported_as_altering() {
		assert!(!on(1.0).alters_audio());
		let mut effect = ExtraStereo::new(on(1.0), false, RATE, 2);
		let mut samples = [0.5, -0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.5, -0.25]);
	}

	#[test]
	fn higher_intensity_pushes_the_channels_apart() {
		// Middle is 0.375; each channel is 0.125 away, so doubling moves them 0.25 away.
		let mut effect = ExtraStereo::new(on(2.0), false, RATE, 2);
		let mut samples = [0.5, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.625, 0.125]);
	}

	#[test]
	fn loud_wide_music_is_widened_in_full() {
		// Past full scale, and left there for the limiter. The quiet frame after it keeps its
		// volume.
		let mut effect = ExtraStereo::new(on(2.5), false, RATE, 2);
		let mut samples = [1.0, 0.0, 0.5, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [1.75, -0.75, 0.6875, 0.0625]);
	}

	#[test]
	fn the_limiter_makes_loud_wide_music_fit() {
		let mut samples = [1.0, 0.0].repeat(RATE as usize / 10);
		ExtraStereo::new(on(2.5), false, RATE, 2).process(&mut samples);
		let mut limiter = Limiter::new(true, RATE, 2);
		let ready = limiter.process(&mut samples);
		assert!(ready > 0);
		let loudest = samples[..ready].iter().fold(0.0f32, |m, s| m.max(s.abs()));
		assert!((0.99..=1.0).contains(&loudest), "loudest is {loudest}");
	}

	#[test]
	fn reset_finishes_a_glide() {
		let mut effect = ExtraStereo::new(on(2.5), false, RATE, 2);
		effect.set(ExtraStereoSettings::default(), false);
		assert!(!effect.is_idle());
		effect.reset();
		assert!(effect.is_idle());
	}

	#[test]
	fn intensity_below_one_never_narrows_the_image_or_makes_mono() {
		let mut effect = ExtraStereo::new(on(0.0), false, RATE, 2);
		assert!(effect.is_idle(), "treated as 1, which changes nothing");
		let mut samples = [0.75, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.75, 0.25]);
	}

	#[test]
	fn identical_channels_stay_identical() {
		let mut effect = ExtraStereo::new(on(4.0), false, RATE, 2);
		let mut samples = [0.3, 0.3];
		effect.process(&mut samples);
		assert_eq!(samples, [0.3, 0.3]);
	}

	#[test]
	fn only_stereo_streams_are_touched() {
		for channels in [1, 6] {
			let mut effect = ExtraStereo::new(on(3.0), false, RATE, channels);
			let mut samples = [0.8, 0.2, 0.4, 0.6, 0.1, 0.9];
			effect.process(&mut samples);
			assert_eq!(samples, [0.8, 0.2, 0.4, 0.6, 0.1, 0.9]);
		}
	}

	#[test]
	fn intensity_is_limited_and_nonsense_is_ignored() {
		let mut effect = ExtraStereo::new(on(99.0), false, RATE, 2);
		assert_eq!(effect.width.target(), MAX_INTENSITY);
		effect.set(on(-3.0), false);
		assert_eq!(effect.width.target(), UNCHANGED);
		effect.set(on(f32::NAN), false);
		assert_eq!(effect.width.target(), UNCHANGED);
	}

	#[test]
	fn can_be_switched_off_again() {
		let mut effect = ExtraStereo::new(on(2.0), false, RATE, 2);
		effect.set(ExtraStereoSettings::default(), false);
		// A tenth of a second is well past the end of the glide.
		effect.process(&mut [0.75, 0.25].repeat(RATE as usize / 10));
		let mut samples = [0.75, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.75, 0.25]);
	}

	/// Mono with extra stereo off, on a stream of `channels` channels.
	fn mono(channels: usize) -> ExtraStereo {
		ExtraStereo::new(ExtraStereoSettings::default(), true, RATE, channels)
	}

	#[test]
	fn mono_plays_the_average_on_both_channels() {
		let mut samples = [0.75, 0.25, -0.5, 0.5];
		mono(2).process(&mut samples);
		assert_eq!(samples, [0.5, 0.5, 0.0, 0.0]);

		// It wins over extra stereo.
		let mut samples = [0.75, 0.25, -0.5, 0.5];
		ExtraStereo::new(on(3.0), true, RATE, 2).process(&mut samples);
		assert_eq!(samples, [0.5, 0.5, 0.0, 0.0]);
	}

	#[test]
	fn mono_only_touches_stereo_streams() {
		for channels in [1, 6] {
			let mut samples = [0.8, 0.2, 0.4, 0.6, 0.1, 0.9];
			mono(channels).process(&mut samples);
			assert_eq!(samples, [0.8, 0.2, 0.4, 0.6, 0.1, 0.9]);
		}
	}

	#[test]
	fn switching_does_not_click_wherever_the_chunks_split() {
		let off = ExtraStereoSettings::default();
		// A 100 Hz tone, the right channel quieter and a quarter turn behind.
		let tone: Vec<f32> = (0..RATE)
			.flat_map(|i| {
				let turn = std::f32::consts::TAU * (i % (RATE / 100)) as f32 / (RATE / 100) as f32;
				[0.4 * turn.sin(), -0.2 * turn.cos()]
			})
			.collect();
		let left = |samples: &[f32]| -> Vec<f32> { samples.iter().step_by(2).copied().collect() };
		let smooth = sharpest_corner(&left(&tone));
		for (name, before, after) in [
			("mono on", (off, false), (off, true)),
			("mono off", (off, true), (off, false)),
			("extra stereo on", (off, false), (on(2.5), false)),
			("extra stereo off", (on(2.5), false), (off, false)),
			("extra stereo to mono", (on(2.5), false), (on(2.5), true)),
		] {
			for frame in (4_410..4_851).step_by(40) {
				let [small, large] = [14, 2_000].map(|chunk| {
					let mut samples = tone.clone();
					let mut effect = ExtraStereo::new(before.0, before.1, RATE, 2);
					let (first, second) = samples.split_at_mut(2 * frame);
					effect.process(first);
					effect.set(after.0, after.1);
					second.chunks_mut(chunk).for_each(|c| effect.process(c));
					samples
				});
				assert_eq!(small, large, "{name}");
				// The tone gets at most 2.5 times louder, corners included.
				let corner = sharpest_corner(&left(&small));
				assert!(corner < smooth * 4.0, "{name}: {corner} against {smooth}");
			}
		}
	}
}
