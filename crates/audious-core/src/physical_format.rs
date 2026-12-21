//! Choosing a DAC's physical sample format for exclusive mode on macOS, as plain logic.
//!
//! On a Mac, a sound card offers a list of "physical formats": the sample layouts its hardware
//! really runs at (say 16, 24 or 32-bit integers, at a range of sample rates). In exclusive mode
//! Audious picks the best one for each track, and afterwards reads back what the card actually
//! runs at. Talking to Core Audio needs macOS (`coreaudio_exclusive.rs`); the choices themselves
//! live here so they are compiled and tested on Linux too.

use crate::output::{SampleFormat, format_bits};

/// One physical format a sound card offers, reduced to what matters for picking one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalFormat {
	/// The sample rates it runs at, in Hz (often a single rate, so `min_rate == max_rate`).
	pub min_rate: f64,
	pub max_rate: f64,
	pub channels: u32,
	/// Bits per sample, e.g. 24.
	pub bits: u32,
	/// Floating-point samples rather than integers.
	pub float: bool,
}

impl PhysicalFormat {
	/// Whether this format runs at `rate` with at least `channels` channels.
	fn fits(&self, rate: u32, channels: u16) -> bool {
		let rate = f64::from(rate);
		self.min_rate <= rate && rate <= self.max_rate && self.channels >= u32::from(channels)
	}

	/// The sample format that holds the same precision, if it's one Audious knows.
	pub fn sample_format(&self) -> Option<SampleFormat> {
		match (self.float, self.bits) {
			(true, 32) => Some(SampleFormat::F32),
			(false, 32) => Some(SampleFormat::I32),
			(false, 24) => Some(SampleFormat::I24),
			(false, 16) => Some(SampleFormat::I16),
			_ => None,
		}
	}
}

/// The best of `formats` for a track at `rate` with `channels` channels, as an index into
/// `formats`. `None` if none of them runs at that rate.
///
/// Best means: the most bits, then integer over float (the DAC's own format, with nothing for
/// the driver to convert), then the fewest extra channels.
pub fn pick_best(formats: &[PhysicalFormat], rate: u32, channels: u16) -> Option<usize> {
	formats
		.iter()
		.enumerate()
		.filter(|(_, f)| f.fits(rate, channels) && f.sample_format().is_some())
		// `max_by_key` keeps the last of equal scores; `Reverse` on the channels makes fewer
		// channels score higher.
		.max_by_key(|(_, f)| (f.bits, !f.float, std::cmp::Reverse(f.channels)))
		.map(|(i, _)| i)
}

/// Whether the card runs at the `rate` and (at least) the `channels` we asked for. The card
/// may have more channels than the track: the extra ones stay silent and the track's samples
/// are untouched.
pub fn runs_at(actual_rate: f64, actual: &PhysicalFormat, rate: u32, channels: u16) -> bool {
	let rate = f64::from(rate);
	(actual_rate - rate).abs() < 1.0
		&& (actual.min_rate - rate).abs() < 1.0
		&& actual.channels >= u32::from(channels)
}

/// The sample format to report for a track sent as `sent` to a card running at `physical`: the
/// narrower of the two, since the narrower one limits how many bits reach the DAC.
///
/// Audious hands macOS 32-bit float samples (which keep 24 bits exactly). A card running at
/// 16 bits keeps only 16 of them, so a 24-bit file isn't bit-perfect there; a card running at
/// 32-bit integers still only gets the float's 24.
pub fn narrower(sent: SampleFormat, physical: SampleFormat) -> SampleFormat {
	if format_bits(physical) <= format_bits(sent) {
		physical
	} else {
		sent
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn format(rate: f64, channels: u32, bits: u32, float: bool) -> PhysicalFormat {
		PhysicalFormat {
			min_rate: rate,
			max_rate: rate,
			channels,
			bits,
			float,
		}
	}

	/// What a typical USB DAC offers: 16, 24 and 32-bit integers at 44.1 and 96 kHz.
	fn usb_dac() -> Vec<PhysicalFormat> {
		vec![
			format(44_100.0, 2, 16, false),
			format(44_100.0, 2, 24, false),
			format(44_100.0, 2, 32, false),
			format(96_000.0, 2, 16, false),
			format(96_000.0, 2, 24, false),
		]
	}

	#[test]
	fn picks_the_most_bits_at_the_tracks_rate() {
		assert_eq!(
			pick_best(&usb_dac(), 44_100, 2),
			Some(2),
			"32-bit at 44.1 kHz"
		);
		assert_eq!(
			pick_best(&usb_dac(), 96_000, 2),
			Some(4),
			"24-bit at 96 kHz"
		);
	}

	#[test]
	fn nothing_fits_a_rate_the_card_cant_run_at() {
		assert_eq!(pick_best(&usb_dac(), 192_000, 2), None);
		assert_eq!(pick_best(&[], 44_100, 2), None);
	}

	#[test]
	fn a_rate_range_counts_as_every_rate_inside_it() {
		let range = PhysicalFormat {
			min_rate: 8_000.0,
			max_rate: 192_000.0,
			..format(0.0, 2, 24, false)
		};
		assert_eq!(pick_best(&[range], 88_200, 2), Some(0));
		assert_eq!(pick_best(&[range], 384_000, 2), None);
	}

	#[test]
	fn integer_wins_over_float_of_the_same_size() {
		let both = [
			format(48_000.0, 2, 32, true),
			format(48_000.0, 2, 32, false),
		];
		assert_eq!(pick_best(&both, 48_000, 2), Some(1));
		let reversed = [
			format(48_000.0, 2, 32, false),
			format(48_000.0, 2, 32, true),
		];
		assert_eq!(pick_best(&reversed, 48_000, 2), Some(0));
	}

	#[test]
	fn too_few_channels_never_fit_and_fewer_extra_channels_win() {
		let formats = [
			format(48_000.0, 1, 32, false),
			format(48_000.0, 8, 24, false),
			format(48_000.0, 2, 24, false),
		];
		assert_eq!(
			pick_best(&formats, 48_000, 2),
			Some(2),
			"not mono, not 8 ch"
		);
		assert_eq!(
			pick_best(&formats[..2], 48_000, 2),
			Some(1),
			"8 ch is fine alone"
		);
	}

	#[test]
	fn unknown_layouts_are_skipped() {
		let formats = [
			format(48_000.0, 2, 20, false),
			format(48_000.0, 2, 16, false),
		];
		assert_eq!(pick_best(&formats, 48_000, 2), Some(1), "no 20-bit samples");
	}

	#[test]
	fn sample_formats_match_bits_and_kind() {
		let f = |bits, float| format(48_000.0, 2, bits, float).sample_format();
		assert_eq!(f(32, true), Some(SampleFormat::F32));
		assert_eq!(f(32, false), Some(SampleFormat::I32));
		assert_eq!(f(24, false), Some(SampleFormat::I24));
		assert_eq!(f(16, false), Some(SampleFormat::I16));
		assert_eq!(f(64, true), None);
		assert_eq!(f(24, true), None);
	}

	#[test]
	fn runs_at_needs_the_rate_and_enough_channels() {
		let card = format(96_000.0, 2, 24, false);
		assert!(runs_at(96_000.0, &card, 96_000, 2));
		assert!(runs_at(96_000.0, &card, 96_000, 1), "mono on a stereo card");
		assert!(
			!runs_at(44_100.0, &card, 96_000, 2),
			"device clock elsewhere"
		);
		assert!(!runs_at(96_000.0, &card, 44_100, 2), "wrong rate");
		assert!(!runs_at(96_000.0, &card, 96_000, 6), "too few channels");
	}

	#[test]
	fn the_narrower_format_is_reported() {
		use SampleFormat::*;
		assert_eq!(narrower(F32, I16), I16, "a 16-bit card keeps 16 bits");
		assert_eq!(narrower(F32, I24), I24, "same 24 bits: show the card's");
		assert_eq!(narrower(F32, I32), F32, "float only carries 24 bits");
		assert_eq!(narrower(F32, F32), F32);
	}
}
