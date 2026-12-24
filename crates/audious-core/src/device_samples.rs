//! What the two outputs that talk to a sound card directly have in common: ALSA on Linux
//! (`alsa_out.rs`) and WASAPI on Windows (`wasapi_exclusive.rs`). Choosing a rate and channel
//! count the card supports, and turning samples into the bytes it expects.

use cpal::{I24, Sample};

use crate::output::{self, OutputFormat, SampleFormat, Shared};

/// The usual sample rates, highest first. Each belongs to the 44.1 kHz family (CD and its
/// multiples) or the 48 kHz family (video, DAT and their multiples).
const STANDARD_RATES: [u32; 12] = [
	768_000, 705_600, 384_000, 352_800, 192_000, 176_400, 96_000, 88_200, 48_000, 44_100, 32_000,
	22_050,
];

/// True if `a` and `b` belong to the same family: one is a whole multiple of the other (e.g.
/// 88.2 kHz and 44.1 kHz). Converting within a family is a simpler, cleaner ratio.
fn same_family(a: u32, b: u32) -> bool {
	a > 0 && b > 0 && (a.is_multiple_of(b) || b.is_multiple_of(a))
}

/// The rate to open the card at for a file at `want` Hz. When the card can't run at `want`
/// the engine resamples, so the choice keeps as much of the file as it can:
///
/// 1. `want` itself;
/// 2. the highest supported rate of the same family at or below `want` (a 176.4 kHz file on a
///    card that tops out at 96 kHz gets 88.2 kHz, half the rate);
/// 3. the nearest supported rate of the same family above it;
/// 4. the highest supported standard rate at or below `want`;
/// 5. the card's highest rate.
pub(crate) fn choose_rate(want: u32, max: u32, supports: impl Fn(u32) -> bool) -> u32 {
	if supports(want) {
		return want;
	}
	let supported: Vec<u32> = STANDARD_RATES
		.into_iter()
		.filter(|&rate| supports(rate))
		.collect();
	let family_below = supported
		.iter()
		.find(|&&rate| rate <= want && same_family(rate, want));
	let family_above = supported
		.iter()
		.rev()
		.find(|&&rate| rate > want && same_family(rate, want));
	let any_below = supported.iter().find(|&&rate| rate <= want);
	family_below
		.or(family_above)
		.or(any_below)
		.copied()
		.unwrap_or(max)
}

/// The wanted channel count if supported; otherwise the next larger supported count; otherwise
/// the card's maximum.
pub(crate) fn choose_channels(want: u32, max: u32, supports: impl Fn(u32) -> bool) -> u32 {
	if supports(want) {
		return want;
	}
	((want + 1)..=max.min(64))
		.find(|&count| supports(count))
		.unwrap_or(max)
}

/// Write 16-bit samples as little-endian bytes into `out`, replacing its contents.
pub fn encode_i16(samples: &[i16], out: &mut Vec<u8>) {
	out.clear();
	for sample in samples {
		out.extend_from_slice(&sample.to_le_bytes());
	}
}

/// Write 32-bit samples as little-endian bytes into `out`, replacing its contents.
pub fn encode_i32(samples: &[i32], out: &mut Vec<u8>) {
	out.clear();
	for sample in samples {
		out.extend_from_slice(&sample.to_le_bytes());
	}
}

/// Write 24-bit samples as little-endian bytes into `out`, replacing its contents.
///
/// `packed` gives 3 bytes per sample (`S24_3LE`); otherwise 4 bytes, sign-extended (`S24_LE`).
pub fn encode_i24(samples: &[I24], packed: bool, out: &mut Vec<u8>) {
	out.clear();
	for sample in samples {
		let bytes = sample.inner().to_le_bytes();
		if packed {
			// The lowest three bytes hold the whole 24-bit value.
			out.extend_from_slice(&bytes[..3]);
		} else {
			out.extend_from_slice(&bytes);
		}
	}
}

/// Write 24-bit samples into the *upper* three of 4 bytes, the lowest one zero. That is how
/// Windows wants 24-bit samples in 4 bytes, where ALSA's `S24_LE` uses the lower three.
pub(crate) fn encode_i24_high(samples: &[I24], out: &mut Vec<u8>) {
	out.clear();
	for sample in samples {
		out.extend_from_slice(&(sample.inner() << 8).to_le_bytes());
	}
}

/// One period of samples in the device's type, reused for every write.
pub(crate) enum Scratch {
	I16(Vec<i16>),
	I24(Vec<I24>),
	I32(Vec<i32>),
}

impl Scratch {
	pub(crate) fn new(format: SampleFormat, samples: usize) -> Option<Self> {
		match format {
			SampleFormat::I16 => Some(Scratch::I16(vec![0; samples])),
			SampleFormat::I24 => Some(Scratch::I24(vec![I24::EQUILIBRIUM; samples])),
			SampleFormat::I32 => Some(Scratch::I32(vec![0; samples])),
			_ => None,
		}
	}

	/// Fetch one period from the ring buffer and turn it into the bytes the card expects.
	pub(crate) fn fill(
		&mut self,
		consumer: &mut rtrb::Consumer<f32>,
		shared: &Shared,
		state: &mut output::PeriodState,
		format: &OutputFormat,
		bytes: &mut Vec<u8>,
	) {
		let channels = format.channels as usize;
		match self {
			Scratch::I16(data) => {
				output::fill_period(consumer, shared, state, data, channels);
				encode_i16(data, bytes);
			}
			Scratch::I24(data) => {
				output::fill_period(consumer, shared, state, data, channels);
				if cfg!(target_os = "windows") && !format.packed {
					encode_i24_high(data, bytes);
				} else {
					encode_i24(data, format.packed, bytes);
				}
			}
			Scratch::I32(data) => {
				output::fill_period(consumer, shared, state, data, channels);
				encode_i32(data, bytes);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn i24(value: i32) -> I24 {
		I24::new(value).expect("value fits in 24 bits")
	}

	#[test]
	fn encodes_24_bit_packed_and_unpacked() {
		let samples = [i24(8_388_607), i24(-8_388_608), i24(-1)];
		let mut bytes = vec![0xAA]; // old contents must be replaced
		encode_i24(&samples, true, &mut bytes);
		assert_eq!(
			bytes,
			[0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x80, 0xFF, 0xFF, 0xFF]
		);
		encode_i24(&samples, false, &mut bytes);
		assert_eq!(
			bytes,
			[
				0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x00, 0x80, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
			]
		);
	}

	#[test]
	fn encodes_24_bit_for_windows_in_the_upper_bytes() {
		let mut bytes = vec![0xAA];
		encode_i24_high(&[i24(8_388_607), i24(-8_388_608), i24(-1)], &mut bytes);
		assert_eq!(
			bytes,
			[
				0x00, 0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x00, 0x80, 0x00, 0xFF, 0xFF, 0xFF
			]
		);
	}

	#[test]
	fn encodes_16_and_32_bit() {
		let mut bytes = Vec::new();
		encode_i16(&[258, -2, i16::MIN], &mut bytes);
		assert_eq!(bytes, [0x02, 0x01, 0xFE, 0xFF, 0x00, 0x80]);
		encode_i32(&[0x0102_0304, -1, i32::MIN], &mut bytes);
		assert_eq!(
			bytes,
			[
				0x04, 0x03, 0x02, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x80
			]
		);
	}

	#[test]
	fn picks_rate_and_channels() {
		let rates = [44_100, 48_000, 96_000];
		let rate = |want| choose_rate(want, 96_000, |r| rates.contains(&r));
		assert_eq!(rate(96_000), 96_000);
		// Half the rate, rather than the 48 kHz this used to fall back to.
		assert_eq!(rate(192_000), 96_000);
		assert_eq!(choose_rate(192_000, 32_000, |r| r == 32_000), 32_000);
		assert_eq!(choose_rate(88_200, 44_100, |r| r == 44_100), 44_100);

		// A card with only the two base rates: stay in the file's family.
		let base = [44_100, 48_000];
		let base_rate = |want| choose_rate(want, 48_000, |r| base.contains(&r));
		assert_eq!(base_rate(88_200), 44_100);
		assert_eq!(base_rate(176_400), 44_100);
		assert_eq!(base_rate(96_000), 48_000);

		// A card that tops out at 192 kHz keeps as much of a higher-rate file as it can.
		let hires = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
		let hires_rate = |want| choose_rate(want, 192_000, |r| hires.contains(&r));
		assert_eq!(hires_rate(384_000), 192_000);
		assert_eq!(hires_rate(352_800), 176_400);
		assert_eq!(hires_rate(705_600), 176_400);

		// No rate of the file's family below it: the nearest one above.
		assert_eq!(
			choose_rate(22_050, 88_200, |r| r == 44_100 || r == 88_200),
			44_100
		);
		// No family match at all: the highest standard rate below the file's.
		assert_eq!(choose_rate(96_000, 44_100, |r| r == 44_100), 44_100);

		assert_eq!(choose_channels(2, 8, |c| c == 2 || c == 8), 2);
		assert_eq!(choose_channels(1, 8, |c| c == 2 || c == 8), 2);
		assert_eq!(choose_channels(6, 8, |c| c == 2 || c == 8), 8);
		assert_eq!(choose_channels(6, 2, |c| c == 2), 2);
	}
}
