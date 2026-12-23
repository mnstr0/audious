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
//! Pushing the channels apart makes loud, wide music go past full scale, and the sound card
//! would cut those peaks off flat, which is heard as harsh, "crunchy" distortion. (Rounding the
//! peaks off with a soft clipper was tried and is hardly better: it still distorts.) So the
//! effect has a small limiter: when a frame would go over full scale it turns the volume down
//! just enough to fit, at once, and lets the volume creep back up over about a tenth of a
//! second. Turning the volume down adds no distortion, and nothing happens at all while the
//! music stays within full scale.

use crate::glide::Glide;

/// The width that leaves the channels as they are.
const UNCHANGED: f32 = 1.0;
/// The width that puts the same sound on both channels.
const MONO: f32 = 0.0;

/// Once the limiter's volume is this close to 1.0, the rest is far too little to hear.
const NEARLY_FULL: f64 = 0.999_99;

/// Lowest intensity the effect allows: 1 changes nothing.
pub const MIN_INTENSITY: f32 = 1.0;

/// Highest intensity the effect allows (Audacious's limit too).
pub const MAX_INTENSITY: f32 = 5.0;

/// The intensity a freshly enabled effect starts at (Audacious's default).
pub const DEFAULT_INTENSITY: f32 = 2.5;

/// How long the volume takes to recover after the limiter turned it down, in seconds.
const RELEASE_SECONDS: f64 = 0.1;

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
	/// The limiter's volume: `1.0` is untouched, lower means it is turning the sound down.
	gain: f64,
	/// How much of the way back to `1.0` the volume climbs on each frame.
	recovery: f64,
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
		let seconds = RELEASE_SECONDS * f64::from(sample_rate.max(1));
		Self {
			channels,
			width: Glide::new(width_for(settings, mono), sample_rate),
			gain: 1.0,
			recovery: 1.0 - (-1.0 / seconds).exp(),
		}
	}

	/// Change the settings. The sound glides to them from the next sample processed.
	pub(crate) fn set(&mut self, settings: ExtraStereoSettings, mono: bool) {
		self.width.set(width_for(settings, mono));
	}

	/// Forget the limiter's volume, for when the stream is cut (a seek or a skip) so the old
	/// loud passage doesn't keep turning down the new one. A glide still under way is over too.
	pub(crate) fn reset(&mut self) {
		self.width.finish();
		self.gain = 1.0;
	}

	/// Whether samples pass through untouched: the width is back to normal and the limiter has
	/// let go.
	fn is_idle(&self) -> bool {
		!self.width.is_moving() && self.width.target() == UNCHANGED && self.gain == 1.0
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
			let wide_left = middle + (*left - middle) * width;
			let wide_right = middle + (*right - middle) * width;
			// The volume that would just fit this frame. 1.0 if it already fits. Only pushing
			// the channels apart makes the music louder, so only then is there a limit.
			let peak = wide_left.abs().max(wide_right.abs());
			let widening = width > UNCHANGED;
			let fits = if widening && peak > 1.0 {
				1.0 / f64::from(peak)
			} else {
				1.0
			};
			// Turn down at once; climb back up gradually, but never above what fits.
			self.gain = if fits < self.gain {
				fits
			} else {
				(self.gain + (1.0 - self.gain) * self.recovery).min(fits)
			};
			if width == UNCHANGED && self.gain > NEARLY_FULL {
				self.gain = 1.0;
			}
			*left = (f64::from(wide_left) * self.gain) as f32;
			*right = (f64::from(wide_right) * self.gain) as f32;
			if widening {
				// This only guards against the last bit of rounding error.
				*left = left.clamp(-1.0, 1.0);
				*right = right.clamp(-1.0, 1.0);
			}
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
	fn loud_wide_music_never_goes_over_full_scale() {
		// Unprocessed, these would come out as 2.35 and -1.65 and be cut off flat.
		let mut effect = ExtraStereo::new(on(5.0), false, RATE, 2);
		let mut samples = [0.9, -0.1, -1.0, 0.8, 0.95, 0.95];
		effect.process(&mut samples);
		for s in samples {
			assert!(s.abs() <= 1.0, "sample {s} is over full scale");
		}
	}

	#[test]
	fn the_limiter_turns_the_whole_frame_down_rather_than_bending_the_wave() {
		// Widened, the frame is [1.0, 0.0] -> [1.75, -0.75]. The limiter scales both by the same
		// factor, so the left-right balance is exactly what the effect asked for.
		let mut effect = ExtraStereo::new(on(2.5), false, RATE, 2);
		let mut samples = [1.0, 0.0];
		effect.process(&mut samples);
		assert_eq!(samples[0], 1.0);
		assert!((samples[1] - (-0.75 / 1.75)).abs() < 1e-6, "{samples:?}");
	}

	#[test]
	fn the_volume_comes_back_after_a_loud_passage() {
		let mut effect = ExtraStereo::new(on(2.5), false, RATE, 2);
		let mut loud = [1.0, 0.0];
		effect.process(&mut loud);
		assert!(effect.gain < 1.0);
		// Half a second of quiet music is plenty to get the volume all the way back.
		let mut quiet = [0.1, 0.05].repeat(RATE as usize / 2);
		effect.process(&mut quiet);
		assert!((effect.gain - 1.0).abs() < 0.01, "gain is {}", effect.gain);
	}

	#[test]
	fn reset_forgets_the_limiter_and_switching_off_lets_it_go() {
		let mut effect = ExtraStereo::new(on(2.5), false, RATE, 2);
		effect.process(&mut [1.0, 0.0]);
		assert!(effect.gain < 1.0);
		effect.reset();
		assert_eq!(effect.gain, 1.0);
		effect.process(&mut [1.0, 0.0]);
		// Jumping back to full volume would click, so it climbs, and then stops altogether.
		effect.set(ExtraStereoSettings::default(), false);
		effect.process(&mut [0.1, 0.05]);
		assert!(effect.gain < 1.0 && !effect.is_idle());
		effect.process(&mut [0.1, 0.05].repeat(2 * RATE as usize));
		assert!(effect.is_idle());
	}

	#[test]
	fn music_that_fits_is_only_widened() {
		// Nothing goes over full scale, so the limiter stays out of it.
		let mut effect = ExtraStereo::new(on(2.0), false, RATE, 2);
		let mut samples = [0.5, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.625, 0.125]);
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
