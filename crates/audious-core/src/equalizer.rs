//! A ten-band graphic equalizer: each band turns one range of frequencies up or down.
//!
//! Every band is a "peaking" filter (from Robert Bristow-Johnson's Audio EQ Cookbook) centred on
//! one of [`BAND_FREQUENCIES`] and about one octave wide. The filters run one after another on
//! each channel. A preamp in front lowers the whole signal, to leave room for bands that boost;
//! [`auto_preamp_db`] works out how much room a set of bands needs.
//!
//! A change of settings glides in over [`GLIDE_SECONDS`], because changing the sound in one jump
//! puts a step in the waveform, which is heard as a click.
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

/// The lowest the preamp goes, in dB. Lower than its slider, because neighbouring bands add up:
/// with all of them at +12 dB, [`auto_preamp_db`] needs more than 12 dB of room.
pub const MIN_PREAMP_DB: f32 = -24.0;

/// How long a change of settings takes to glide in, in seconds.
const GLIDE_SECONDS: f64 = 0.04;

/// How long the filters keep running after a glide, in seconds, even those now at 0 dB. A filter
/// rings on for a moment, like a bell, and the lowest band longest. Cutting that off would itself
/// click; by this time it has died away to nothing.
const RING_OUT_SECONDS: f64 = 0.25;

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
		self.preamp_db = clamp_db(self.preamp_db, MIN_PREAMP_DB);
		for g in &mut self.gains_db {
			*g = clamp_db(*g, -MAX_GAIN_DB);
		}
		self
	}
}

fn clamp_db(db: f32, lowest: f32) -> f32 {
	if db.is_finite() {
		db.clamp(lowest, MAX_GAIN_DB)
	} else {
		0.0
	}
}

/// The preamp, in dB, that makes room for `gains_db`: minus the most these bands boost any
/// frequency, or 0 if they boost nothing. Rounded down to a tenth of a dB.
///
/// Neighbouring bands overlap and add up, so this is often a little more than the highest band.
pub fn auto_preamp_db(gains_db: &[f32; BAND_COUNT]) -> f32 {
	// The filters are a little wider or narrower at different sample rates. Checking the two
	// ends keeps one answer right for every rate in between.
	const RATES: [f64; 2] = [44_100.0, 192_000.0];
	/// Steps per octave (doubling of the frequency), from 20 Hz up.
	const STEPS: i32 = 12;
	/// Ten octaves above 20 Hz is 20 kHz.
	const OCTAVES: i32 = 10;

	if gains_db.iter().all(|&g| clamp_db(g, -MAX_GAIN_DB) <= 0.0) {
		return 0.0;
	}
	let grid = (0..=STEPS * OCTAVES).map(|i| 20.0 * 2f64.powf(f64::from(i) / f64::from(STEPS)));
	let highest = grid
		.chain(BAND_FREQUENCIES.map(f64::from))
		.flat_map(|freq| RATES.map(|rate| response_db(gains_db, freq, rate)))
		.fold(0.0, f64::max);
	// A hair less, so that rounding errors don't push an exact 6 dB up to 6.1.
	let room = (highest * 10.0 - 0.001).ceil() / 10.0;
	(-room as f32).max(MIN_PREAMP_DB)
}

/// How much the bands together change a tone of `freq` Hz, in dB, at sample rate `rate`.
fn response_db(gains_db: &[f32; BAND_COUNT], freq: f64, rate: f64) -> f64 {
	let warp = |f: f64| (std::f64::consts::PI * f / rate).tan();
	BAND_FREQUENCIES
		.iter()
		.zip(gains_db)
		.map(|(&centre, &gain)| {
			let (centre, gain) = (f64::from(centre), clamp_db(gain, -MAX_GAIN_DB));
			if gain == 0.0 || centre >= rate * MAX_BAND_FRACTION_OF_RATE {
				return 0.0;
			}
			// The formula `Coefficients::peaking` is made from, solved for the level of one tone.
			let a = 10f64.powf(f64::from(gain) / 40.0);
			let ratio = warp(freq) / warp(centre);
			let off_centre = (1.0 - ratio * ratio).powi(2);
			let boost = (ratio * a / BAND_Q).powi(2);
			let cut = (ratio / (a * BAND_Q)).powi(2);
			10.0 * ((off_centre + boost) / (off_centre + cut)).log10()
		})
		.sum()
}

/// What the equalizer does to the sound at one moment, in dB. During a glide this lies between
/// the old settings and the new ones.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Curve {
	preamp_db: f32,
	gains_db: [f32; BAND_COUNT],
}

impl Curve {
	/// Changes nothing.
	const FLAT: Self = Self {
		preamp_db: 0.0,
		gains_db: [0.0; BAND_COUNT],
	};

	/// What `settings` ask for. An equalizer that is off is a flat one, so switching it on or
	/// off glides like any other change.
	fn of(settings: &EqualizerSettings) -> Self {
		if settings.enabled {
			Self {
				preamp_db: settings.preamp_db,
				gains_db: settings.gains_db,
			}
		} else {
			Self::FLAT
		}
	}

	/// The curve `t` of the way (0 to 1) from this one to `to`.
	fn toward(&self, to: &Self, t: f32) -> Self {
		let between = |from: f32, to: f32| from + (to - from) * t;
		Self {
			preamp_db: between(self.preamp_db, to.preamp_db),
			gains_db: std::array::from_fn(|i| between(self.gains_db[i], to.gains_db[i])),
		}
	}
}

/// The preamp as a plain multiplier: 0 dB is 1.
fn preamp_factor(db: f32) -> f64 {
	10f64.powf(f64::from(db) / 20.0)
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
	/// side. Gives [`Coefficients::IDENTITY`] for a band too high for `sample_rate`. At 0 dB it
	/// leaves the signal unchanged too, but lets what the filter still remembers ring out.
	fn peaking(freq: f32, gain_db: f32, sample_rate: u32) -> Self {
		let rate = f64::from(sample_rate);
		let freq = f64::from(freq);
		if freq >= rate * MAX_BAND_FRACTION_OF_RATE {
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
	/// The curve being glided from, and the one asked for.
	from: Curve,
	target: Curve,
	/// Frames since the settings last changed, up to `change_frames`.
	done: usize,
	/// How many frames the glide takes, and how many the whole change takes with the ring-out
	/// (see [`RING_OUT_SECONDS`]) after it.
	glide_frames: usize,
	change_frames: usize,
	/// The preamp as a plain multiplier (`1.0` = 0 dB).
	preamp: f64,
	coefficients: [Coefficients; BAND_COUNT],
	/// The bands to run, in order: `active[..active_count]`. A band at 0 dB passes samples
	/// through unchanged, so it is skipped, except during a change, when it may still ring.
	active: [usize; BAND_COUNT],
	active_count: usize,
	/// Filter memory, `BAND_COUNT` entries per channel: channel 0's bands, then channel 1's...
	state: Vec<BandState>,
}

impl Equalizer {
	/// An equalizer for a stream with `channels` interleaved channels at `sample_rate` Hz. It
	/// starts with `settings` in place, without a glide.
	pub(crate) fn new(settings: EqualizerSettings, sample_rate: u32, channels: usize) -> Self {
		let channels = channels.max(1);
		let target = Curve::of(&settings.clamped());
		let frames = |seconds: f64| (f64::from(sample_rate) * seconds).round() as usize;
		let glide_frames = frames(GLIDE_SECONDS);
		let change_frames = glide_frames + frames(RING_OUT_SECONDS);
		let mut eq = Self {
			sample_rate,
			channels,
			from: target,
			target,
			done: change_frames,
			glide_frames,
			change_frames,
			preamp: 1.0,
			coefficients: [Coefficients::IDENTITY; BAND_COUNT],
			active: [0; BAND_COUNT],
			active_count: 0,
			state: vec![BandState::default(); BAND_COUNT * channels],
		};
		eq.settle();
		eq
	}

	/// Change the settings. The sound glides to them from wherever it is now, so neither moving
	/// a slider nor switching the equalizer on or off clicks.
	pub(crate) fn set(&mut self, settings: EqualizerSettings) {
		let target = Curve::of(&settings.clamped());
		if target != self.target {
			self.from = self.curve_at(self.done);
			self.target = target;
			self.done = 0;
		}
	}

	/// The curve `done` frames after the settings changed. It starts and ends gently, like the fades in
	/// `output.rs`, and ends on exactly the target.
	fn curve_at(&self, done: usize) -> Curve {
		if done >= self.glide_frames {
			return self.target;
		}
		let t = done as f32 / self.glide_frames as f32;
		self.from.toward(&self.target, t * t * (3.0 - 2.0 * t))
	}

	/// Work out the filters for `curve`, and run them all.
	fn apply(&mut self, curve: Curve) {
		self.preamp = preamp_factor(curve.preamp_db);
		for (c, (&freq, &gain)) in self
			.coefficients
			.iter_mut()
			.zip(BAND_FREQUENCIES.iter().zip(curve.gains_db.iter()))
		{
			*c = Coefficients::peaking(freq, gain, self.sample_rate);
		}
		self.active = std::array::from_fn(|band| band);
		self.active_count = BAND_COUNT;
	}

	/// The change is over: use the target from now on, and skip the bands at 0 dB. Their memory
	/// is cleared, so nothing stale comes back when they are turned up again.
	fn settle(&mut self) {
		self.done = self.change_frames;
		self.apply(self.target);
		self.active_count = 0;
		for band in 0..BAND_COUNT {
			if self.target.gains_db[band] == 0.0 {
				for ch in 0..self.channels {
					self.state[ch * BAND_COUNT + band] = BandState::default();
				}
			} else {
				self.active[self.active_count] = band;
				self.active_count += 1;
			}
		}
	}

	/// Forget the filter memory, e.g. after a seek, so the old audio doesn't ring on into the
	/// new. A change still under way is over: what plays next has nothing to be smooth with.
	pub(crate) fn reset(&mut self) {
		if self.done < self.change_frames {
			self.settle();
		}
		self.state.fill(BandState::default());
	}

	/// Equalize `samples` in place. Does nothing (the samples stay bit for bit the same) when
	/// the settings don't alter audio, once the change to them is over.
	pub(crate) fn process(&mut self, samples: &mut [f32]) {
		// While the settings are changing, frame by frame.
		let changing = (self.change_frames - self.done).min(samples.len() / self.channels);
		let (moving, steady) = samples.split_at_mut(changing * self.channels);
		for frame in moving.chunks_mut(self.channels) {
			self.done += 1;
			if self.done <= self.glide_frames {
				self.apply(self.curve_at(self.done));
			}
			self.filter(frame);
			if self.done == self.change_frames {
				self.settle();
			}
		}
		if self.target != Curve::FLAT {
			self.filter(steady);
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

	/// Run the preamp and the active bands over `samples`.
	fn filter(&mut self, samples: &mut [f32]) {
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
		assert_eq!(c.preamp_db, MIN_PREAMP_DB);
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

	fn preset(name: &str) -> [f32; BAND_COUNT] {
		let found = PRESETS.iter().find(|p| p.name == name);
		found.expect("a preset of that name").gains_db
	}

	/// The sharpest corner in a waveform. A smooth tone has only gentle ones; a click is a
	/// sharp one.
	fn sharpest_corner(samples: &[f32]) -> f32 {
		samples
			.windows(3)
			.map(|w| (w[0] - 2.0 * w[1] + w[2]).abs())
			.fold(0.0, f32::max)
	}

	#[test]
	fn changing_the_settings_does_not_click() {
		let on = |preamp_db, gains_db| EqualizerSettings {
			enabled: true,
			preamp_db,
			gains_db,
		};
		let bass = preset("Bass Boost");
		let mut off = on(-6.0, bass);
		off.enabled = false;
		for (name, before, after) in [
			("preamp", on(0.0, bass), on(-6.0, bass)),
			("band", one_band(2, 0.0), one_band(2, 12.0)),
			("switched on", off, on(-6.0, bass)),
			("switched off", on(-6.0, bass), off),
			("preset", on(0.0, bass), on(-5.0, preset("Rock"))),
		] {
			// Change the settings at different places in the wave, its peak included.
			for frame in (24_000..24_480).step_by(40) {
				let mut tone = sine(100.0, 1.0, 1);
				let smooth = sharpest_corner(&tone);
				let mut eq = Equalizer::new(before, RATE, 1);
				let (first, second) = tone.split_at_mut(frame);
				eq.process(first);
				eq.set(after);
				eq.process(second);
				// These settings make the tone at most 4 times louder, corners included.
				let corner = sharpest_corner(&tone[20_000..]);
				assert!(corner < smooth * 5.0, "{name}: {corner} against {smooth}");
			}
		}
	}

	#[test]
	fn a_glide_ends_on_the_new_settings_wherever_the_chunks_split() {
		let input = sine(250.0, 0.5, 2);
		let settings = one_band(3, 9.0);
		let mut outputs = [2 * 7, 2 * 1000].map(|chunk| {
			let mut samples = input.clone();
			let mut eq = Equalizer::new(EqualizerSettings::default(), RATE, 2);
			eq.set(settings);
			samples.chunks_mut(chunk).for_each(|c| eq.process(c));
			assert_eq!(eq.done, eq.change_frames);
			assert_eq!(
				eq.coefficients,
				Equalizer::new(settings, RATE, 2).coefficients
			);
			samples
		});
		assert_eq!(outputs[0], outputs[1]);

		// Switched off again, the samples are untouched once the glide is over.
		let mut eq = Equalizer::new(settings, RATE, 2);
		eq.set(EqualizerSettings::default());
		let samples = &mut outputs[0];
		samples.copy_from_slice(&input);
		eq.process(samples);
		let after = 2 * eq.change_frames;
		assert_ne!(samples[..after], input[..after]);
		assert_eq!(samples[after..], input[after..]);
	}

	#[test]
	fn the_automatic_preamp_makes_exactly_enough_room() {
		assert_eq!(auto_preamp_db(&[0.0; BAND_COUNT]), 0.0);
		assert_eq!(auto_preamp_db(&[-6.0; BAND_COUNT]), 0.0, "cuts need none");
		assert_eq!(auto_preamp_db(&one_band(5, 6.0).gains_db), -6.0);

		let mut curves: Vec<_> = PRESETS.iter().map(|p| p.gains_db).collect();
		curves.push([MAX_GAIN_DB; BAND_COUNT]);
		curves.push(std::array::from_fn(|band| {
			if band % 2 == 0 { 12.0 } else { -12.0 }
		}));
		for gains_db in curves {
			let preamp = f64::from(auto_preamp_db(&gains_db));
			assert!(preamp > f64::from(MIN_PREAMP_DB), "{gains_db:?}");
			for rate in [44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0] {
				for freq in (20..20_000).step_by(7) {
					let level = preamp + response_db(&gains_db, f64::from(freq), rate);
					assert!(level < 0.05, "{gains_db:?}: {level} dB at {freq} Hz");
				}
			}
		}
	}

	/// [`response_db`] is worked out on paper, so check it against the filters themselves.
	#[test]
	fn the_predicted_response_is_what_the_filters_do() {
		let settings = EqualizerSettings {
			enabled: true,
			preamp_db: 0.0,
			gains_db: preset("Rock"),
		};
		for freq in [40.0, 90.0, 700.0, 5_000.0, 14_000.0] {
			let measured = 20.0 * gain_at(settings, freq).log10();
			let predicted = response_db(&settings.gains_db, f64::from(freq), f64::from(RATE));
			assert!(
				(measured - predicted).abs() < 0.05,
				"{freq} Hz: {measured} dB, predicted {predicted} dB"
			);
		}
	}
}
