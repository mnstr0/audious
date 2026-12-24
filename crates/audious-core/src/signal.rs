//! The signal path: what happens to a track's samples between the file and the device.
//!
//! This is the one place that decides whether playback is bit-perfect. The engine builds a
//! [`SignalPath`] for every track; the GUI and CLI only display it.

use std::fmt;

use crate::display::rate;
use crate::format::{StreamSpec, downmixes_to_stereo};
use crate::output::{ASSUMED_SOURCE_BITS, DeviceCheck, OutputFormat, PIPELINE_BITS, format_bits};

/// Everything the player does (or doesn't do) to one track's samples on their way to the device.
///
/// Each field is one reason the output can differ from the file. Printing it with `{}` gives the
/// short status label, e.g. `bit-perfect` or `resampling 44.1 kHz → 48 kHz`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalPath {
	/// The file uses a lossy codec (MP3, AAC, Vorbis, Opus), so it has no original samples to
	/// preserve.
	pub lossy_source: bool,
	/// `Some((from, to))` in Hz when the device can't run at the file's sample rate.
	pub resampling: Option<(u32, u32)>,
	/// `Some((from, to))` in bits when the output holds fewer bits than the file has.
	pub reduced_precision: Option<(u32, u32)>,
	/// `Some((from, to))` when the device has fewer channels than the file. Surround on a stereo
	/// device is mixed down (see [`crate::format::downmixes_to_stereo`]); otherwise the extra
	/// channels aren't played.
	pub dropped_channels: Option<(u16, u16)>,
	/// Volume is below 100%, so every sample is multiplied.
	pub volume_scaled: bool,
	/// ReplayGain is changing this track's loudness, so every sample is multiplied. `new` sets
	/// it to `false`; the engine fills it in, since only it knows the ReplayGain settings.
	pub replay_gain: bool,
	/// The equalizer is changing the sound, so every sample is filtered. `new` sets it to
	/// `false`; the engine fills it in, since only it knows the equalizer settings.
	pub equalizer: bool,
	/// Extra stereo is changing the sound, so every sample is mixed with its other channel. `new`
	/// sets it to `false`; the engine fills it in.
	pub extra_stereo: bool,
	/// Mono is on, so each stereo frame is replaced by the average of its two channels. `new` sets
	/// it to `false`; the engine fills it in.
	pub mono: bool,
	/// Background music is evening out the volume, so every sample is multiplied. `new` sets it
	/// to `false`; the engine fills it in.
	pub background_music: bool,
	/// The limiter is on, so the volume dips for peaks that are too loud. `new` sets it to
	/// `false`; the engine fills it in.
	pub limiter: bool,
	/// The previous track is being mixed in during a crossfade. `new` sets it to `false`; the
	/// engine sets it for as long as the fade is heard.
	pub crossfade: bool,
	/// `Some((from, to))` in Hz when the sound server resamples what we send it, because it runs
	/// the sound card at another rate (shared mode). This isn't our doing, so
	/// [`SignalPath::is_unaltered`] ignores it. `new` sets it to `None`; the engine fills it in
	/// where the system tells (Linux).
	pub server_resampling: Option<(u32, u32)>,
	/// Playing straight to the sound card, with no sound server in between.
	pub exclusive: bool,
	/// Whether the kernel confirmed the sound card's settings (exclusive mode only).
	pub device: DeviceCheck,
}

impl SignalPath {
	/// Work out the path for a track with layout `source` played through `output`.
	///
	/// `lossless` says whether the track's codec is lossless (see `TrackInfo::lossless`), `volume`
	/// is the linear gain (`1.0` = 100%) and `exclusive` whether the sound server is bypassed.
	pub fn new(
		source: &StreamSpec,
		lossless: bool,
		output: &OutputFormat,
		volume: f32,
		exclusive: bool,
	) -> Self {
		// Samples travel as `f32` and are then converted to the device format, so the narrower
		// of the two limits what survives.
		let kept_bits = PIPELINE_BITS.min(format_bits(output.sample_format));
		let source_bits = source.bits_per_sample.unwrap_or(ASSUMED_SOURCE_BITS);
		Self {
			lossy_source: !lossless,
			resampling: (source.sample_rate != output.sample_rate)
				.then_some((source.sample_rate, output.sample_rate)),
			// A lossy decoder produces floating-point samples: there is no bit depth to lose.
			reduced_precision: (lossless && source_bits > kept_bits)
				.then_some((source_bits, kept_bits)),
			// Extra device channels are fine (mono is duplicated, the rest stay silent).
			dropped_channels: (output.channels < source.channels)
				.then_some((source.channels, output.channels)),
			volume_scaled: volume != 1.0,
			replay_gain: false,
			equalizer: false,
			extra_stereo: false,
			mono: false,
			background_music: false,
			limiter: false,
			crossfade: false,
			server_resampling: None,
			exclusive,
			device: output.check,
		}
	}

	/// True if the player itself changes nothing: the decoded samples are handed to the output
	/// exactly as they came out of the decoder, and the sound card wasn't found running with
	/// other settings than the ones asked for.
	pub fn is_unaltered(&self) -> bool {
		self.resampling.is_none()
			&& self.reduced_precision.is_none()
			&& self.dropped_channels.is_none()
			&& !self.volume_scaled
			&& !self.replay_gain
			&& !self.equalizer
			&& !self.extra_stereo
			&& !self.mono
			&& !self.background_music
			&& !self.limiter
			&& !self.crossfade
			&& self.device != DeviceCheck::Mismatch
	}

	/// True if the file's samples reach the sound card bit for bit: a lossless file, nothing
	/// changed by the player, and no sound server in between that could resample or mix.
	///
	/// `device` says whether the kernel also confirmed the card's settings; a mismatch there
	/// makes this false.
	pub fn is_bit_perfect(&self) -> bool {
		self.is_unaltered() && !self.lossy_source && self.exclusive
	}
}

impl fmt::Display for SignalPath {
	/// Every effect that is changing the sound, plus the state of the path without them, e.g.
	/// `ReplayGain · resampling 44.1 kHz → 48 kHz · equalizer · limiter`.
	///
	/// ReplayGain goes first, then the rest of the path (see [`SignalPath::base_label`]), then
	/// the other effects in the order they are applied. The exception is a path that would be
	/// bit-perfect without the effects: that isn't a change, so it goes last, as "otherwise
	/// bit-perfect".
	///
	/// During a crossfade the label is only "crossfading", for the few seconds the fade lasts.
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.crossfade {
			return f.write_str("crossfading");
		}
		let effects = self.effect_names();
		let base = self.without_effects();
		let mut parts = Vec::new();
		if self.replay_gain {
			parts.push("ReplayGain");
		}
		let base_label = base.base_label();
		if !base.is_bit_perfect() {
			parts.push(&base_label);
		}
		parts.extend(&effects);
		if base.is_bit_perfect() {
			parts.push(if parts.is_empty() {
				"bit-perfect"
			} else {
				"otherwise bit-perfect"
			});
		}
		f.write_str(&parts.join(" · "))
	}
}

impl SignalPath {
	/// The names of the effects changing the sound, apart from ReplayGain, in the order they are
	/// applied. The crossfade isn't among them: while it lasts, it is the whole label.
	fn effect_names(&self) -> Vec<&'static str> {
		[
			(self.equalizer, "equalizer"),
			(self.extra_stereo, "extra stereo"),
			(self.mono, "mono"),
			(self.background_music, "background music"),
			(self.limiter, "limiter"),
		]
		.into_iter()
		.filter_map(|(active, name)| active.then_some(name))
		.collect()
	}

	/// This path as it would be with ReplayGain and every effect switched off.
	fn without_effects(&self) -> Self {
		Self {
			replay_gain: false,
			equalizer: false,
			extra_stereo: false,
			mono: false,
			background_music: false,
			limiter: false,
			crossfade: false,
			..*self
		}
	}

	/// The most important thing to know about the path apart from the effects, biggest change
	/// first.
	fn base_label(&self) -> String {
		if self.device == DeviceCheck::Mismatch {
			"device mismatch".into()
		} else if let Some((from, to)) = self.resampling {
			format!("resampling {} → {}", rate(from), rate(to))
		} else if self.reduced_precision.is_some() {
			"reduced precision".into()
		} else if let Some((from, to)) = self.dropped_channels {
			if downmixes_to_stereo(usize::from(from), usize::from(to)) {
				"downmixed to stereo".into()
			} else {
				"channels dropped".into()
			}
		} else if self.volume_scaled {
			"volume scaled".into()
		} else {
			self.quality()
		}
	}

	/// What the path is like when the player changes nothing: `lossy source`, `bit-perfect`
	/// (exclusive mode) or, in shared mode, [`LOSSLESS_TO_SHARED`] or what the sound server is
	/// known to do.
	fn quality(&self) -> String {
		if self.lossy_source {
			"lossy source".into()
		} else if self.exclusive {
			"bit-perfect".into()
		} else if let Some((from, to)) = self.server_resampling {
			format!("{SHARED_OUTPUT} resampling {} → {}", rate(from), rate(to))
		} else {
			// Our samples are untouched, but the sound server may still mix them.
			LOSSLESS_TO_SHARED.into()
		}
	}
}

/// The sound system shared (non-exclusive) output plays through, as named in labels: PipeWire
/// on Linux, Core Audio on macOS, Windows' own mixer on Windows.
pub const SHARED_OUTPUT: &str = if cfg!(target_os = "macos") {
	"Core Audio"
} else if cfg!(target_os = "windows") {
	"Windows audio"
} else {
	"PipeWire"
};

/// The signal-path quality in shared mode when the player changes nothing (see
/// [`SHARED_OUTPUT`]).
const LOSSLESS_TO_SHARED: &str = if cfg!(target_os = "macos") {
	"lossless to Core Audio"
} else if cfg!(target_os = "windows") {
	"lossless to Windows audio"
} else {
	"lossless to PipeWire"
};

#[cfg(test)]
mod tests {
	use super::*;
	use crate::output::SampleFormat;

	fn source(sample_rate: u32, channels: u16, bits: Option<u32>) -> StreamSpec {
		StreamSpec {
			sample_rate,
			channels,
			bits_per_sample: bits,
		}
	}

	fn output(sample_rate: u32, channels: u16, sample_format: SampleFormat) -> OutputFormat {
		OutputFormat {
			sample_rate,
			channels,
			sample_format,
			period_frames: None,
			check: DeviceCheck::Unverified,
			packed: false,
		}
	}

	/// A lossless source at full volume in exclusive mode.
	fn exclusive_path(bits: u32, src_ch: u16, fmt: SampleFormat, dev_ch: u16) -> SignalPath {
		SignalPath::new(
			&source(44_100, src_ch, Some(bits)),
			true,
			&output(44_100, dev_ch, fmt),
			1.0,
			true,
		)
	}

	#[test]
	fn bit_perfect_needs_enough_bits_and_channels() {
		assert!(exclusive_path(16, 2, SampleFormat::I16, 2).is_bit_perfect());
		assert!(exclusive_path(24, 2, SampleFormat::I32, 2).is_bit_perfect());
		assert!(
			exclusive_path(24, 1, SampleFormat::F32, 2).is_bit_perfect(),
			"mono duplicated is fine"
		);

		let narrow = exclusive_path(24, 2, SampleFormat::I16, 2);
		assert_eq!(narrow.reduced_precision, Some((24, 16)));
		assert!(!narrow.is_bit_perfect());
		assert_eq!(narrow.to_string(), "reduced precision");

		let wide = exclusive_path(32, 2, SampleFormat::I32, 2);
		assert_eq!(
			wide.reduced_precision,
			Some((32, 24)),
			"f32 pipeline holds 24 bits"
		);

		let surround = exclusive_path(24, 6, SampleFormat::I32, 2);
		assert_eq!(surround.dropped_channels, Some((6, 2)));
		assert!(!surround.is_bit_perfect());
		assert_eq!(surround.to_string(), "downmixed to stereo");

		// No downmix for a layout we don't know: the extra channels are dropped.
		let unknown = exclusive_path(24, 10, SampleFormat::I32, 2);
		assert!(!unknown.is_bit_perfect());
		assert_eq!(unknown.to_string(), "channels dropped");
	}

	/// The gapless case: one 16-bit output stream plays a 16-bit track, then a 24-bit one. Each
	/// track gets its own verdict.
	#[test]
	fn each_track_is_judged_against_the_open_output() {
		let out = output(44_100, 2, SampleFormat::I16);
		let first = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, true);
		let second = SignalPath::new(&source(44_100, 2, Some(24)), true, &out, 1.0, true);
		assert_eq!(first.to_string(), "bit-perfect");
		assert_eq!(second.to_string(), "reduced precision");
	}

	#[test]
	fn shared_mode_is_lossless_but_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, false);
		assert!(path.is_unaltered());
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), LOSSLESS_TO_SHARED);
	}

	#[test]
	fn says_when_the_sound_server_resamples() {
		let out = output(44_100, 2, SampleFormat::F32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, false);
		path.server_resampling = Some((44_100, 48_000));
		let label = format!("{SHARED_OUTPUT} resampling 44.1 kHz → 48 kHz");
		assert_eq!(path.to_string(), label);
		assert!(path.is_unaltered(), "we changed nothing ourselves");

		path.replay_gain = true;
		assert_eq!(path.to_string(), format!("ReplayGain · {label}"));

		path.replay_gain = false;
		path.lossy_source = true;
		assert_eq!(path.to_string(), "lossy source", "the bigger change");
	}

	#[test]
	fn replay_gain_is_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, true);
		path.replay_gain = true;
		assert!(!path.is_unaltered());
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), "ReplayGain · otherwise bit-perfect");
	}

	/// With ReplayGain on, the label still says whether the source is lossy or lossless.
	#[test]
	fn replay_gain_keeps_the_source_quality() {
		let out = output(44_100, 2, SampleFormat::I32);

		let mut lossy = SignalPath::new(&source(44_100, 2, None), false, &out, 1.0, true);
		lossy.replay_gain = true;
		assert_eq!(lossy.to_string(), "ReplayGain · lossy source");

		let mut shared = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, false);
		shared.replay_gain = true;
		assert_eq!(
			shared.to_string(),
			format!("ReplayGain · {LOSSLESS_TO_SHARED}")
		);
	}

	#[test]
	fn equalizer_is_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 0.5, true);
		path.equalizer = true;
		assert!(!path.is_unaltered());
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), "volume scaled · equalizer");
	}

	#[test]
	fn extra_stereo_is_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, true);
		assert!(!path.extra_stereo, "off unless the engine says otherwise");
		path.extra_stereo = true;
		assert!(!path.is_unaltered());
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), "extra stereo · otherwise bit-perfect");
	}

	#[test]
	fn extra_stereo_comes_after_replay_gain_and_before_background_music() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, true);
		path.extra_stereo = true;
		path.replay_gain = true;
		assert_eq!(
			path.to_string(),
			"ReplayGain · extra stereo · otherwise bit-perfect"
		);
		path.background_music = true;
		assert_eq!(
			path.to_string(),
			"ReplayGain · extra stereo · background music · otherwise bit-perfect"
		);

		// Shared mode and lossy files say so in the same place.
		let shared = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, false);
		let lossy = SignalPath::new(&source(44_100, 2, None), false, &out, 1.0, true);
		for (mut path, quality) in [(shared, LOSSLESS_TO_SHARED), (lossy, "lossy source")] {
			path.replay_gain = true;
			path.extra_stereo = true;
			assert_eq!(
				path.to_string(),
				format!("ReplayGain · {quality} · extra stereo")
			);
		}
	}

	#[test]
	fn background_music_is_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 0.5, true);
		assert!(
			!path.background_music,
			"off unless the engine says otherwise"
		);
		path.background_music = true;
		assert!(!path.is_unaltered());
		assert!(!path.is_bit_perfect());
		// What else changes the samples comes before it, here the volume.
		assert_eq!(path.to_string(), "volume scaled · background music");
	}

	#[test]
	fn background_music_comes_after_replay_gain_and_the_bit_perfect_state() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, true);
		path.background_music = true;
		assert_eq!(path.to_string(), "background music · otherwise bit-perfect");
		path.replay_gain = true;
		assert_eq!(
			path.to_string(),
			"ReplayGain · background music · otherwise bit-perfect"
		);
		// The limiter goes last.
		path.limiter = true;
		assert_eq!(
			path.to_string(),
			"ReplayGain · background music · limiter · otherwise bit-perfect"
		);

		// Shared mode and lossy files say so in the same place.
		let shared = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, false);
		let lossy = SignalPath::new(&source(44_100, 2, None), false, &out, 1.0, true);
		for (mut path, quality) in [(shared, LOSSLESS_TO_SHARED), (lossy, "lossy source")] {
			path.replay_gain = true;
			path.background_music = true;
			assert_eq!(
				path.to_string(),
				format!("ReplayGain · {quality} · background music")
			);
		}

		// The limiter goes last on a lossy file and in shared mode too.
		let mut lossy = lossy;
		lossy.replay_gain = true;
		lossy.background_music = true;
		lossy.limiter = true;
		assert_eq!(
			lossy.to_string(),
			"ReplayGain · lossy source · background music · limiter"
		);
		let mut shared = shared;
		shared.replay_gain = true;
		shared.background_music = true;
		shared.limiter = true;
		assert_eq!(
			shared.to_string(),
			format!("ReplayGain · {LOSSLESS_TO_SHARED} · background music · limiter")
		);
	}

	#[test]
	fn limiter_is_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, true);
		assert!(!path.limiter, "off unless the engine says otherwise");
		assert!(path.is_bit_perfect());
		path.limiter = true;
		assert!(!path.is_unaltered());
		assert!(!path.is_bit_perfect());
		// Alone, it is named, so the label says why it isn't plain "bit-perfect".
		assert_eq!(path.to_string(), "limiter · otherwise bit-perfect");

		// With ReplayGain on too, both reasons are named.
		path.replay_gain = true;
		assert_eq!(
			path.to_string(),
			"ReplayGain · limiter · otherwise bit-perfect"
		);

		// Shared mode was never bit-perfect, but the limiter is still named.
		let mut shared = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, false);
		shared.limiter = true;
		assert_eq!(
			shared.to_string(),
			format!("{LOSSLESS_TO_SHARED} · limiter")
		);
	}

	/// A lossy file names the limiter last, as a bit-perfect path does.
	#[test]
	fn limiter_is_named_on_a_lossy_source() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, None), false, &out, 1.0, true);
		path.limiter = true;
		assert_eq!(path.to_string(), "lossy source · limiter");

		path.replay_gain = true;
		assert_eq!(path.to_string(), "ReplayGain · lossy source · limiter");

		path.extra_stereo = true;
		assert_eq!(
			path.to_string(),
			"ReplayGain · lossy source · extra stereo · limiter"
		);

		// A bigger change to the path doesn't hide the limiter.
		let mut resampled = SignalPath::new(&source(48_000, 2, None), false, &out, 1.0, true);
		resampled.limiter = true;
		assert_eq!(
			resampled.to_string(),
			"resampling 48 kHz → 44.1 kHz · limiter"
		);

		// The same in shared mode: the source is what is lossy.
		let mut shared = SignalPath::new(&source(44_100, 2, None), false, &out, 1.0, false);
		shared.limiter = true;
		assert_eq!(shared.to_string(), "lossy source · limiter");
	}

	/// Whatever else is true of the path, every active effect is named, in every combination.
	/// Only a crossfade hides them, for as long as it lasts.
	#[test]
	fn every_active_effect_is_always_named() {
		let cd = source(44_100, 2, Some(16));
		let wide = output(44_100, 2, SampleFormat::I32);
		let mut mismatch = wide;
		mismatch.check = DeviceCheck::Mismatch;
		let bases = [
			SignalPath::new(&cd, true, &wide, 1.0, true),
			SignalPath::new(&cd, true, &wide, 1.0, false),
			SignalPath::new(&cd, true, &wide, 0.5, true),
			SignalPath::new(&cd, false, &wide, 1.0, true),
			SignalPath::new(&cd, true, &mismatch, 1.0, true),
			SignalPath::new(&source(48_000, 2, Some(16)), true, &wide, 1.0, true),
			SignalPath::new(&source(44_100, 6, Some(16)), true, &wide, 1.0, true),
			exclusive_path(24, 2, SampleFormat::I16, 2),
		];
		let names = [
			"ReplayGain",
			"equalizer",
			"extra stereo",
			"mono",
			"background music",
			"limiter",
		];
		for base in bases {
			// Each bit of `combination` switches one effect on or off.
			for combination in 0..1_u32 << names.len() {
				let on = |effect: usize| combination & (1 << effect) != 0;
				let path = SignalPath {
					replay_gain: on(0),
					equalizer: on(1),
					extra_stereo: on(2),
					mono: on(3),
					background_music: on(4),
					limiter: on(5),
					..base
				};
				let fading = SignalPath {
					crossfade: true,
					..path
				};
				assert_eq!(fading.to_string(), "crossfading");

				let label = path.to_string();
				let parts: Vec<&str> = label.split(" · ").collect();
				for (effect, name) in names.iter().enumerate() {
					assert_eq!(parts.contains(name), on(effect), "{name} in {label:?}");
				}
				// The state of the path itself is always there too, as one more part.
				assert_eq!(
					parts.len(),
					combination.count_ones() as usize + 1,
					"{label:?}"
				);
			}
		}
	}

	#[test]
	fn crossfade_is_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let mut path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 1.0, true);
		assert!(path.is_bit_perfect());
		path.crossfade = true;
		assert!(!path.is_unaltered());
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), "crossfading");
	}

	#[test]
	fn volume_below_full_is_not_bit_perfect() {
		let out = output(44_100, 2, SampleFormat::I32);
		let path = SignalPath::new(&source(44_100, 2, Some(16)), true, &out, 0.5, true);
		assert!(path.volume_scaled);
		assert!(!path.is_unaltered());
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), "volume scaled");
	}

	#[test]
	fn lossy_source_is_never_bit_perfect() {
		// Even into a 16-bit device: a lossy file has no bit depth to reduce.
		let out = output(44_100, 2, SampleFormat::I16);
		let path = SignalPath::new(&source(44_100, 2, None), false, &out, 1.0, true);
		assert!(path.is_unaltered(), "the player changes nothing");
		assert_eq!(path.reduced_precision, None);
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), "lossy source");
	}

	/// Some lossless files (ALAC) don't report a bit depth; they are assumed to be 24-bit.
	#[test]
	fn lossless_source_with_unknown_depth() {
		let src = source(96_000, 2, None);
		let wide = output(96_000, 2, SampleFormat::I32);
		assert!(SignalPath::new(&src, true, &wide, 1.0, true).is_bit_perfect());
		let narrow = output(96_000, 2, SampleFormat::I16);
		let path = SignalPath::new(&src, true, &narrow, 1.0, true);
		assert_eq!(path.reduced_precision, Some((24, 16)));
	}

	/// The kernel's report on the card's real settings feeds into the verdict.
	#[test]
	fn device_check_can_confirm_or_veto() {
		let src = source(44_100, 2, Some(16));
		let mut out = output(44_100, 2, SampleFormat::I32);

		out.check = DeviceCheck::Confirmed;
		let confirmed = SignalPath::new(&src, true, &out, 1.0, true);
		assert_eq!(confirmed.device, DeviceCheck::Confirmed);
		assert!(confirmed.is_bit_perfect());
		assert_eq!(confirmed.to_string(), "bit-perfect");

		out.check = DeviceCheck::Mismatch;
		let mismatch = SignalPath::new(&src, true, &out, 1.0, true);
		assert!(!mismatch.is_bit_perfect());
		assert!(!mismatch.is_unaltered());
		assert_eq!(mismatch.to_string(), "device mismatch");
	}

	#[test]
	fn resampling_is_reported_first() {
		let out = output(48_000, 2, SampleFormat::I16);
		let path = SignalPath::new(&source(44_100, 2, Some(24)), true, &out, 0.5, true);
		assert_eq!(path.resampling, Some((44_100, 48_000)));
		assert!(!path.is_bit_perfect());
		assert_eq!(path.to_string(), "resampling 44.1 kHz → 48 kHz");

		let hi = SignalPath::new(
			&source(192_000, 2, Some(24)),
			true,
			&output(48_000, 2, SampleFormat::I32),
			1.0,
			false,
		);
		assert_eq!(hi.to_string(), "resampling 192 kHz → 48 kHz");
	}

	#[test]
	fn shared_output_is_named_for_the_platform() {
		if cfg!(target_os = "macos") {
			assert_eq!(SHARED_OUTPUT, "Core Audio");
			assert_eq!(LOSSLESS_TO_SHARED, "lossless to Core Audio");
		} else if cfg!(target_os = "windows") {
			assert_eq!(SHARED_OUTPUT, "Windows audio");
			assert_eq!(LOSSLESS_TO_SHARED, "lossless to Windows audio");
		} else {
			assert_eq!(SHARED_OUTPUT, "PipeWire");
			assert_eq!(LOSSLESS_TO_SHARED, "lossless to PipeWire");
		}
	}
}
