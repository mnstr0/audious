//! A ten-band graphic equalizer: each band turns one range of frequencies up or down.
//!
//! Every band is a "peaking" filter (from Robert Bristow-Johnson's Audio EQ Cookbook) centred on
//! one of [`BAND_FREQUENCIES`] and about one octave wide. The filters run one after another on
//! each channel. A preamp in front lowers the whole signal, to leave room for bands that boost.
//!
//! The engine runs the equalizer on the output stream, after resampling, so every sample passes
//! through it exactly once and in order, gapless joins and crossfades included.

/// How many bands the equalizer has.
pub const BAND_COUNT: usize = 10;

/// The centre frequency of each band, in Hz, lowest first.
pub const BAND_FREQUENCIES: [f32; BAND_COUNT] = [
	31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];

/// The most a band (or the preamp) can boost or cut, in dB.
pub const MAX_GAIN_DB: f32 = 12.0;

/// How narrow each band is. `√2` makes a band one octave wide, so neighbouring bands meet.
const BAND_Q: f64 = std::f64::consts::SQRT_2;

/// Bands this close to half the sample rate (the highest frequency the stream can hold) are
/// left out: the filter maths breaks down there. Only matters for unusually low sample rates.
const MAX_BAND_FRACTION_OF_RATE: f64 = 0.45;

/// Filter memory smaller than this is set to zero, so it never decays into "subnormal" numbers
/// (tiny floats the CPU handles very slowly) during long silences.
const DENORMAL_LIMIT: f64 = 1e-25;

/// A named set of band gains the user can pick instead of moving every slider.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
	/// The name shown in the preset menu.
	pub name: &'static str,
	/// Gain of each band in dB, in the order of [`BAND_FREQUENCIES`].
	pub gains_db: [f32; BAND_COUNT],
}

/// The built-in presets, in menu order. "Flat" comes first and changes nothing.
pub const PRESETS: &[Preset] = &[
	Preset {
		name: "Flat",
		gains_db: [0.0; BAND_COUNT],
	},
	Preset {
		name: "Bass Boost",
		gains_db: [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
	},
	Preset {
		name: "Treble Boost",
		gains_db: [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 4.0, 5.0, 6.0],
	},
	Preset {
		name: "Loudness",
		gains_db: [5.0, 4.0, 1.0, 0.0, -1.0, 0.0, 0.0, 1.0, 4.0, 5.0],
	},
	Preset {
		name: "Vocal",
		gains_db: [-2.0, -2.0, -1.0, 0.0, 2.0, 4.0, 4.0, 2.0, 0.0, -1.0],
	},
	Preset {
		name: "Rock",
		gains_db: [4.0, 3.0, 2.0, 0.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0],
	},
	Preset {
		name: "Pop",
		gains_db: [-1.0, 0.0, 2.0, 3.0, 4.0, 3.0, 2.0, 0.0, -1.0, -1.0],
	},
	Preset {
		name: "Classical",
		gains_db: [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -2.0, -3.0, -3.0, -4.0],
	},
];

/// The preset whose gains are exactly `gains_db`, if there is one. Used to show which preset
/// is selected; once a slider is moved away from it, there is none ("Custom").
pub fn matching_preset(gains_db: &[f32; BAND_COUNT]) -> Option<&'static Preset> {
	PRESETS.iter().find(|p| p.gains_db == *gains_db)
}

/// What the user has set on the equalizer.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EqualizerSettings {
	/// Off means the samples pass through untouched, whatever the sliders say.
	pub enabled: bool,
	/// Gain applied before the bands, in dB.
	pub preamp_db: f32,
	/// Gain of each band in dB, in the order of [`BAND_FREQUENCIES`].
	pub gains_db: [f32; BAND_COUNT],
}

impl EqualizerSettings {
	/// True if the equalizer changes the samples: it is on, and the preamp or at least one band
	/// is away from 0 dB. When this is false the samples are not touched at all, so bit-perfect
	/// playback is kept.
	pub fn alters_audio(&self) -> bool {
		self.enabled && (self.preamp_db != 0.0 || self.gains_db.iter().any(|&g| g != 0.0))
	}

	/// The same settings with every gain limited to ±[`MAX_GAIN_DB`] (and nonsense values such
	/// as NaN treated as 0 dB).
	fn clamped(mut self) -> Self {
		self.preamp_db = clamp_db(self.preamp_db);
		for g in &mut self.gains_db {
			*g = clamp_db(*g);
		}
		self
	}
}

fn clamp_db(db: f32) -> f32 {
	if db.is_finite() {
		db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB)
	} else {
		0.0
	}
}

/// The five numbers that define one band's filter (a "biquad"), already divided by `a0`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Coefficients {
	b0: f64,
	b1: f64,
	b2: f64,
	a1: f64,
	a2: f64,
}

impl Coefficients {
	/// A filter that leaves the signal unchanged.
	const IDENTITY: Self = Self {
		b0: 1.0,
		b1: 0.0,
		b2: 0.0,
		a1: 0.0,
		a2: 0.0,
	};

	/// A peaking filter: `gain_db` at `freq` Hz, fading back to 0 dB about an octave either
	/// side. Gives [`Coefficients::IDENTITY`] for 0 dB or a band too high for `sample_rate`.
	fn peaking(freq: f32, gain_db: f32, sample_rate: u32) -> Self {
		let rate = f64::from(sample_rate);
		let freq = f64::from(freq);
		if gain_db == 0.0 || freq >= rate * MAX_BAND_FRACTION_OF_RATE {
			return Self::IDENTITY;
		}
		let a = 10f64.powf(f64::from(gain_db) / 40.0);
		let w0 = std::f64::consts::TAU * freq / rate;
		let alpha = w0.sin() / (2.0 * BAND_Q);
		let cos_w0 = w0.cos();
		let a0 = 1.0 + alpha / a;
		Self {
			b0: (1.0 + alpha * a) / a0,
			b1: (-2.0 * cos_w0) / a0,
			b2: (1.0 - alpha * a) / a0,
			a1: (-2.0 * cos_w0) / a0,
			a2: (1.0 - alpha / a) / a0,
		}
	}
}

/// One band's filter memory for one channel: the two values the filter carries from one sample
/// to the next.
#[derive(Debug, Clone, Copy, Default)]
struct BandState {
	z1: f64,
	z2: f64,
}

/// Runs the equalizer on interleaved samples of one stream. Create one per output stream; it
/// keeps filter memory between calls, so a stream can be fed in chunks of any size.
pub(crate) struct Equalizer {
	sample_rate: u32,
	channels: usize,
	settings: EqualizerSettings,
	/// The preamp as a plain multiplier (`1.0` = 0 dB).
	preamp: f64,
	coefficients: [Coefficients; BAND_COUNT],
	/// The bands that change the sound, in order: `active[..active_count]`. A band at 0 dB
	/// passes samples through unchanged, so `process` skips it.
	active: [usize; BAND_COUNT],
	active_count: usize,
	/// Filter memory, `BAND_COUNT` entries per channel: channel 0's bands, then channel 1's...
	state: Vec<BandState>,
}

impl Equalizer {
	/// An equalizer for a stream with `channels` interleaved channels at `sample_rate` Hz.
	pub(crate) fn new(settings: EqualizerSettings, sample_rate: u32, channels: usize) -> Self {
		let channels = channels.max(1);
		let mut eq = Self {
			sample_rate,
			channels,
			settings: EqualizerSettings::default(),
			preamp: 1.0,
			coefficients: [Coefficients::IDENTITY; BAND_COUNT],
			active: [0; BAND_COUNT],
			active_count: 0,
			state: vec![BandState::default(); BAND_COUNT * channels],
		};
		eq.set(settings);
		eq
	}

	/// Change the settings. The filter memory is kept, so a slider moved during playback
	/// doesn't click.
	pub(crate) fn set(&mut self, settings: EqualizerSettings) {
		let settings = settings.clamped();
		// Memory left over from before the equalizer was bypassed belongs to old audio.
		if !self.settings.alters_audio() {
			self.reset();
		}
		self.settings = settings;
		self.preamp = 10f64.powf(f64::from(settings.preamp_db) / 20.0);
		for (c, (&freq, &gain)) in self
			.coefficients
			.iter_mut()
			.zip(BAND_FREQUENCIES.iter().zip(settings.gains_db.iter()))
		{
			*c = Coefficients::peaking(freq, gain, self.sample_rate);
		}
		self.active_count = 0;
		for band in 0..BAND_COUNT {
			if self.coefficients[band] == Coefficients::IDENTITY {
				// Skipped from now on: clear its memory, so nothing stale comes back with it
				// when it is turned up again.
				for ch in 0..self.channels {
					self.state[ch * BAND_COUNT + band] = BandState::default();
				}
			} else {
				self.active[self.active_count] = band;
				self.active_count += 1;
			}
		}
	}

	/// Forget the filter memory, e.g. after a seek, so the old audio doesn't ring on into the new.
	pub(crate) fn reset(&mut self) {
		self.state.fill(BandState::default());
	}

	/// Equalize `samples` in place. Does nothing (the samples stay bit for bit the same) when
	/// the settings don't alter audio.
	pub(crate) fn process(&mut self, samples: &mut [f32]) {
		if !self.settings.alters_audio() {
			return;
		}
		for frame in samples.chunks_mut(self.channels) {
			for (ch, sample) in frame.iter_mut().enumerate() {
				let states = &mut self.state[ch * BAND_COUNT..(ch + 1) * BAND_COUNT];
				let mut x = f64::from(*sample) * self.preamp;
				for &band in &self.active[..self.active_count] {
					let (c, s) = (&self.coefficients[band], &mut states[band]);
					// "Transposed direct form II": the usual way to run a biquad with little
					// rounding error.
					let y = c.b0 * x + s.z1;
					s.z1 = c.b1 * x - c.a1 * y + s.z2;
					s.z2 = c.b2 * x - c.a2 * y;
					x = y;
				}
				*sample = x as f32;
			}
		}
		for s in &mut self.state {
			if s.z1.abs() < DENORMAL_LIMIT {
				s.z1 = 0.0;
			}
			if s.z2.abs() < DENORMAL_LIMIT {
				s.z2 = 0.0;
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn skipping_flat_bands_gives_the_same_samples() {
		let mut gains_db = [0.0; BAND_COUNT];
		gains_db[1] = 6.0;
		gains_db[7] = -4.0;
		let settings = EqualizerSettings {
			enabled: true,
			preamp_db: -2.0,
			gains_db,
		};
		let input: Vec<f32> = (0..4000).map(|i| ((i as f32) * 0.05).sin() * 0.5).collect();

		let mut skipping = Equalizer::new(settings, 44_100, 2);
		let mut fast = input.clone();
		skipping.process(&mut fast);

		// The same settings with every band run, flat ones included.
		let mut every_band = Equalizer::new(settings, 44_100, 2);
		every_band.active = std::array::from_fn(|band| band);
		every_band.active_count = BAND_COUNT;
		let mut slow = input;
		every_band.process(&mut slow);

		assert_eq!(fast, slow);
	}

	const RATE: u32 = 48_000;

	/// `seconds` of a sine wave at `freq` Hz and amplitude 0.25, `channels` interleaved copies.
	fn sine(freq: f32, seconds: f32, channels: usize) -> Vec<f32> {
		let frames = (RATE as f32 * seconds) as usize;
		let mut out = Vec::with_capacity(frames * channels);
		for i in 0..frames {
			let t = i as f32 / RATE as f32;
			let v = 0.25 * (std::f32::consts::TAU * freq * t).sin();
			out.extend(std::iter::repeat_n(v, channels));
		}
		out
	}

	/// Root-mean-square level of the second half of mono `samples` (the first half lets the
	/// filters settle).
	fn rms_tail(samples: &[f32]) -> f64 {
		let tail = &samples[samples.len() / 2..];
		let sum: f64 = tail.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
		(sum / tail.len() as f64).sqrt()
	}

	/// How much louder (as a ratio) the equalizer makes a mono sine at `freq`.
	fn gain_at(settings: EqualizerSettings, freq: f32) -> f64 {
		let input = sine(freq, 0.5, 1);
		let mut output = input.clone();
		Equalizer::new(settings, RATE, 1).process(&mut output);
		rms_tail(&output) / rms_tail(&input)
	}

	fn db_to_ratio(db: f64) -> f64 {
		10f64.powf(db / 20.0)
	}

	/// Settings that are on, with one band set and everything else flat.
	fn one_band(band: usize, db: f32) -> EqualizerSettings {
		let mut s = EqualizerSettings {
			enabled: true,
			..Default::default()
		};
		s.gains_db[band] = db;
		s
	}

	#[test]
	fn off_or_flat_leaves_samples_bit_for_bit() {
		let input = sine(440.0, 0.1, 2);

		let mut off = one_band(5, 12.0);
		off.enabled = false;
		let flat = EqualizerSettings {
			enabled: true,
			..Default::default()
		};
		for settings in [off, flat] {
			assert!(!settings.alters_audio());
			let mut output = input.clone();
			Equalizer::new(settings, RATE, 2).process(&mut output);
			assert_eq!(output, input);
		}
	}

	#[test]
	fn a_boosted_band_boosts_its_own_frequency() {
		// Band 5 is 1 kHz. +12 dB is about 4 times louder.
		let ratio = gain_at(one_band(5, 12.0), 1_000.0);
		assert!(
			(ratio / db_to_ratio(12.0) - 1.0).abs() < 0.02,
			"got {ratio}"
		);
	}

	#[test]
	fn a_cut_band_cuts_its_own_frequency() {
		// Band 1 is 62 Hz.
		let ratio = gain_at(one_band(1, -6.0), 62.0);
		assert!(
			(ratio / db_to_ratio(-6.0) - 1.0).abs() < 0.02,
			"got {ratio}"
		);
	}

	#[test]
	fn a_boosted_band_leaves_far_frequencies_alone() {
		// Boosting 1 kHz by 12 dB changes 62 Hz and 16 kHz by well under 1 dB.
		for freq in [62.0, 16_000.0] {
			let ratio = gain_at(one_band(5, 12.0), freq);
			assert!(
				(ratio - 1.0).abs() < db_to_ratio(1.0) - 1.0,
				"{freq} Hz changed by {ratio}"
			);
		}
	}

	#[test]
	fn preamp_scales_everything() {
		let settings = EqualizerSettings {
			enabled: true,
			preamp_db: -6.0,
			gains_db: [0.0; BAND_COUNT],
		};
		for freq in [100.0, 1_000.0, 10_000.0] {
			let ratio = gain_at(settings, freq);
			assert!(
				(ratio / db_to_ratio(-6.0) - 1.0).abs() < 0.001,
				"got {ratio}"
			);
		}
	}

	/// The engine feeds audio in chunks of any size; the result must not depend on where the
	/// chunks split.
	#[test]
	fn chunk_size_does_not_change_the_result() {
		let input = sine(250.0, 0.2, 2);
		let settings = one_band(3, 9.0);

		let mut whole = input.clone();
		Equalizer::new(settings, RATE, 2).process(&mut whole);

		let mut pieces = input;
		let mut eq = Equalizer::new(settings, RATE, 2);
		// 2 channels, so every piece holds whole frames.
		for piece in pieces.chunks_mut(2 * 37) {
			eq.process(piece);
		}
		assert_eq!(pieces, whole);
	}

	#[test]
	fn channels_are_filtered_separately() {
		// Left plays a tone, right is silent: the right channel must stay silent.
		let mut stereo: Vec<f32> = sine(1_000.0, 0.1, 1)
			.into_iter()
			.flat_map(|v| [v, 0.0])
			.collect();
		Equalizer::new(one_band(5, 12.0), RATE, 2).process(&mut stereo);
		assert!(stereo.iter().skip(1).step_by(2).all(|&s| s == 0.0));
		assert!(stereo.iter().step_by(2).any(|&s| s.abs() > 0.5));
	}

	#[test]
	fn gains_are_limited_to_the_slider_range() {
		let mut wild = EqualizerSettings {
			enabled: true,
			preamp_db: -40.0,
			gains_db: [0.0; BAND_COUNT],
		};
		wild.gains_db[0] = 30.0;
		wild.gains_db[1] = f32::NAN;
		let c = wild.clamped();
		assert_eq!(c.preamp_db, -MAX_GAIN_DB);
		assert_eq!(c.gains_db[0], MAX_GAIN_DB);
		assert_eq!(c.gains_db[1], 0.0);
	}

	#[test]
	fn bands_too_high_for_the_sample_rate_are_skipped() {
		// At 22.05 kHz the stream can't hold 16 kHz (or even 10 kHz), so that band does nothing.
		assert_eq!(
			Coefficients::peaking(16_000.0, 12.0, 22_050),
			Coefficients::IDENTITY
		);
		assert_ne!(
			Coefficients::peaking(16_000.0, 12.0, 44_100),
			Coefficients::IDENTITY
		);
	}

	#[test]
	fn presets_start_with_flat_and_stay_in_range() {
		assert_eq!(PRESETS[0].name, "Flat");
		assert_eq!(PRESETS[0].gains_db, [0.0; BAND_COUNT]);
		for p in PRESETS {
			assert!(
				p.gains_db.iter().all(|g| g.abs() <= MAX_GAIN_DB),
				"{} is out of range",
				p.name
			);
		}
	}

	#[test]
	fn preset_names_and_gains_are_unique() {
		for (i, a) in PRESETS.iter().enumerate() {
			for b in &PRESETS[i + 1..] {
				assert_ne!(a.name, b.name);
				assert_ne!(a.gains_db, b.gains_db, "{} and {} match", a.name, b.name);
			}
		}
	}

	#[test]
	fn matching_preset_finds_exact_gains_only() {
		let rock = PRESETS
			.iter()
			.find(|p| p.name == "Rock")
			.expect("Rock preset");
		assert_eq!(
			matching_preset(&rock.gains_db).map(|p| p.name),
			Some("Rock")
		);
		let mut moved = rock.gains_db;
		moved[4] += 1.0;
		assert_eq!(matching_preset(&moved), None);
	}

	#[test]
	fn reset_clears_the_filter_memory() {
		let mut eq = Equalizer::new(one_band(0, 12.0), RATE, 1);
		let mut tone = sine(31.0, 0.1, 1);
		eq.process(&mut tone);
		assert!(eq.state.iter().any(|s| s.z1 != 0.0));
		eq.reset();
		assert!(eq.state.iter().all(|s| s.z1 == 0.0 && s.z2 == 0.0));
	}
}
