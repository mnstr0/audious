//! Extra stereo: makes the stereo image wider by pushing the left and right channels further
//! apart.
//!
//! This is the same effect as Audacious's "Extra Stereo" plugin. For every frame it takes the
//! average of the two channels (the "middle" of the sound) and then moves each channel away from
//! that middle by `intensity` times its distance. An intensity of 1 changes nothing and anything
//! above 1 pushes the channels further apart (wider). It never goes below 1; collapsing the
//! channels into the middle is a separate effect (see [`crate::mono`]).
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

/// Lowest intensity the effect allows: 1 changes nothing.
pub const MIN_INTENSITY: f32 = 1.0;

/// Highest intensity the effect allows (Audacious's limit too).
pub const MAX_INTENSITY: f32 = 5.0;

/// The intensity a freshly enabled effect starts at (Audacious's default).
pub const DEFAULT_INTENSITY: f32 = 2.5;

/// How long the volume takes to recover after the limiter turned it down, in seconds.
const RELEASE_SECONDS: f32 = 0.1;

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
	/// The intensity to apply, or `None` while the effect is off or changes nothing.
	intensity: Option<f32>,
	/// The limiter's volume: `1.0` is untouched, lower means it is turning the sound down.
	gain: f32,
	/// How much of the way back to `1.0` the volume climbs on each frame.
	recovery: f32,
}

impl ExtraStereo {
	/// An effect for a stream with `channels` interleaved channels at `sample_rate` Hz.
	pub(crate) fn new(settings: ExtraStereoSettings, sample_rate: u32, channels: usize) -> Self {
		let mut effect = Self {
			channels,
			intensity: None,
			gain: 1.0,
			recovery: 1.0 - (-1.0 / (RELEASE_SECONDS * sample_rate.max(1) as f32)).exp(),
		};
		effect.set(settings);
		effect
	}

	/// Change the settings. Takes effect from the next sample processed.
	pub(crate) fn set(&mut self, settings: ExtraStereoSettings) {
		self.intensity = settings
			.alters_audio()
			.then(|| settings.clamped_intensity());
		if self.intensity.is_none() {
			self.gain = 1.0;
		}
	}

	/// Forget the limiter's volume, for when the stream is cut (a seek or a skip) so the old
	/// loud passage doesn't keep turning down the new one.
	pub(crate) fn reset(&mut self) {
		self.gain = 1.0;
	}

	/// Apply the effect to `samples` in place. Does nothing unless the effect is on and the
	/// stream is stereo.
	pub(crate) fn process(&mut self, samples: &mut [f32]) {
		let Some(intensity) = self.intensity else {
			return;
		};
		if self.channels != 2 {
			return;
		}
		let (frames, _) = samples.as_chunks_mut::<2>();
		for [left, right] in frames {
			let middle = (*left + *right) / 2.0;
			let wide_left = middle + (*left - middle) * intensity;
			let wide_right = middle + (*right - middle) * intensity;
			// The volume that would just fit this frame. 1.0 if it already fits.
			let peak = wide_left.abs().max(wide_right.abs());
			let fits = if peak > 1.0 { 1.0 / peak } else { 1.0 };
			// Turn down at once; climb back up gradually, but never above what fits.
			self.gain = if fits < self.gain {
				fits
			} else {
				(self.gain + (1.0 - self.gain) * self.recovery).min(fits)
			};
			// The clamp only guards against the last bit of rounding error.
			*left = (wide_left * self.gain).clamp(-1.0, 1.0);
			*right = (wide_right * self.gain).clamp(-1.0, 1.0);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const RATE: u32 = 44_100;

	fn on(intensity: f32) -> ExtraStereoSettings {
		ExtraStereoSettings {
			enabled: true,
			intensity,
		}
	}

	#[test]
	fn off_leaves_samples_alone() {
		let mut effect = ExtraStereo::new(ExtraStereoSettings::default(), RATE, 2);
		let mut samples = [0.5, -0.25, 0.1, 0.9];
		effect.process(&mut samples);
		assert_eq!(samples, [0.5, -0.25, 0.1, 0.9]);
	}

	#[test]
	fn intensity_one_changes_nothing_and_is_not_reported_as_altering() {
		assert!(!on(1.0).alters_audio());
		let mut effect = ExtraStereo::new(on(1.0), RATE, 2);
		let mut samples = [0.5, -0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.5, -0.25]);
	}

	#[test]
	fn higher_intensity_pushes_the_channels_apart() {
		// Middle is 0.375; each channel is 0.125 away, so doubling moves them 0.25 away.
		let mut effect = ExtraStereo::new(on(2.0), RATE, 2);
		let mut samples = [0.5, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.625, 0.125]);
	}

	#[test]
	fn loud_wide_music_never_goes_over_full_scale() {
		// Unprocessed, these would come out as 2.35 and -1.65 and be cut off flat.
		let mut effect = ExtraStereo::new(on(5.0), RATE, 2);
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
		let mut effect = ExtraStereo::new(on(2.5), RATE, 2);
		let mut samples = [1.0, 0.0];
		effect.process(&mut samples);
		assert_eq!(samples[0], 1.0);
		assert!((samples[1] - (-0.75 / 1.75)).abs() < 1e-6, "{samples:?}");
	}

	#[test]
	fn the_volume_comes_back_after_a_loud_passage() {
		let mut effect = ExtraStereo::new(on(2.5), RATE, 2);
		let mut loud = [1.0, 0.0];
		effect.process(&mut loud);
		assert!(effect.gain < 1.0);
		// Half a second of quiet music is plenty to get the volume all the way back.
		let mut quiet = [0.1, 0.05].repeat(RATE as usize / 2);
		effect.process(&mut quiet);
		assert!((effect.gain - 1.0).abs() < 0.01, "gain is {}", effect.gain);
	}

	#[test]
	fn reset_and_switching_off_forget_the_limiter() {
		let mut effect = ExtraStereo::new(on(2.5), RATE, 2);
		effect.process(&mut [1.0, 0.0]);
		assert!(effect.gain < 1.0);
		effect.reset();
		assert_eq!(effect.gain, 1.0);
		effect.process(&mut [1.0, 0.0]);
		effect.set(ExtraStereoSettings::default());
		assert_eq!(effect.gain, 1.0);
	}

	#[test]
	fn music_that_fits_is_only_widened() {
		// Nothing goes over full scale, so the limiter stays out of it.
		let mut effect = ExtraStereo::new(on(2.0), RATE, 2);
		let mut samples = [0.5, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.625, 0.125]);
	}

	#[test]
	fn intensity_below_one_never_narrows_the_image_or_makes_mono() {
		let mut effect = ExtraStereo::new(on(0.0), RATE, 2);
		assert_eq!(
			effect.intensity, None,
			"treated as 1, which changes nothing"
		);
		let mut samples = [0.75, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.75, 0.25]);
	}

	#[test]
	fn identical_channels_stay_identical() {
		let mut effect = ExtraStereo::new(on(4.0), RATE, 2);
		let mut samples = [0.3, 0.3];
		effect.process(&mut samples);
		assert_eq!(samples, [0.3, 0.3]);
	}

	#[test]
	fn only_stereo_streams_are_touched() {
		for channels in [1, 6] {
			let mut effect = ExtraStereo::new(on(3.0), RATE, channels);
			let mut samples = [0.8, 0.2, 0.4, 0.6, 0.1, 0.9];
			effect.process(&mut samples);
			assert_eq!(samples, [0.8, 0.2, 0.4, 0.6, 0.1, 0.9]);
		}
	}

	#[test]
	fn intensity_is_limited_and_nonsense_is_ignored() {
		let mut effect = ExtraStereo::new(on(99.0), RATE, 2);
		assert_eq!(effect.intensity, Some(MAX_INTENSITY));
		effect.set(on(-3.0));
		assert_eq!(effect.intensity, None);
		effect.set(on(f32::NAN));
		assert_eq!(effect.intensity, None);
	}

	#[test]
	fn can_be_switched_off_again() {
		let mut effect = ExtraStereo::new(on(2.0), RATE, 2);
		effect.set(ExtraStereoSettings::default());
		let mut samples = [0.75, 0.25];
		effect.process(&mut samples);
		assert_eq!(samples, [0.75, 0.25]);
	}
}
