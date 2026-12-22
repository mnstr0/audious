//! Decodes a frame of Monkey's Audio: reads its numbers and passes them on to `predict.rs`,
//! which turns them into samples.

use std::sync::Arc;

use symphonia::core::errors::{Result, decode_error, unsupported_error};

use super::super::{full_scale, to_f32};
use super::predict::{Arithmetic, Calculator, LearningFilter, Predictor};

/// What is the same for every frame of a file.
pub(super) struct FrameSettings {
	version: u16,
	/// How hard the encoder tried: 1 (fast) to 5 (insane).
	level: usize,
	pub(super) bits: u32,
	pub(super) channels: usize,
}

impl FrameSettings {
	pub(super) fn new(version: u16, level: u16, bits: u32, channels: usize) -> Result<Self> {
		if !matches!(level, 1000 | 2000 | 3000 | 4000 | 5000) {
			return unsupported_error("ape: unknown compression level");
		}
		if !matches!(bits, 8 | 16 | 24) || !matches!(channels, 1 | 2) {
			return unsupported_error("ape: more than 24 bits or two channels");
		}
		Ok(Self {
			version,
			level: usize::from(level / 1000),
			bits,
			channels,
		})
	}

	/// The filters of a channel, in the order they are undone.
	fn filters(&self) -> Vec<LearningFilter> {
		// How many earlier samples each looks at, and how precise its weights are.
		let sizes: &[(usize, u32)] = match self.level {
			1 => &[],
			2 => &[(16, 11)],
			3 => &[(64, 11)],
			4 => &[(32, 10), (256, 13)],
			_ => &[(16, 11), (256, 13), (1280, 15)],
		};
		let filters = sizes.iter();
		filters
			.map(|&(len, precision)| LearningFilter::new(len, precision, self.version))
			.collect()
	}
}

// What is special about a frame.
const LEFT_SILENT: u32 = 1;
const RIGHT_SILENT: u32 = 2;
const SAME_CHANNELS: u32 = 4;

/// A frame being decoded.
#[derive(Clone)]
pub(super) struct FrameDecoder {
	bits: u32,
	channels: usize,
	flags: u32,
	reader: NumberReader,
	sizes: [NumberSize; 2],
	filters: [Vec<LearningFilter>; 2],
	predictor: Predictor,
	calculator: Calculator,
	/// Samples per channel still to decode.
	left: usize,
	checksum: Checksum,
	wanted_checksum: u32,
}

impl FrameDecoder {
	/// Get ready to decode `len` samples per channel from `data`, starting at byte `skip`.
	pub(super) fn new(
		settings: &FrameSettings,
		mut data: Vec<u8>,
		skip: usize,
		len: usize,
		arithmetic: Arithmetic,
	) -> Result<Self> {
		// The bytes of each group of four are in the opposite order.
		data.resize(data.len().next_multiple_of(4), 0);
		for group in data.as_chunks_mut::<4>().0 {
			group.reverse();
		}
		let mut position = skip;
		let mut next_number = || {
			let bytes = data.get(position..)?.first_chunk::<4>()?;
			position += 4;
			Some(u32::from_be_bytes(*bytes))
		};
		let Some(first) = next_number() else {
			return decode_error("ape: empty frame");
		};
		// The highest bit says that there are flags as well.
		let flags = if first >> 31 == 1 {
			next_number().unwrap_or(0)
		} else {
			0
		};
		Ok(Self {
			bits: settings.bits,
			channels: settings.channels,
			flags,
			// One byte is unused.
			reader: NumberReader::new(data.into(), position + 1, settings.version),
			sizes: [NumberSize::new(), NumberSize::new()],
			filters: [settings.filters(), settings.filters()],
			predictor: Predictor::new(settings.version),
			calculator: Calculator {
				arithmetic,
				matters: false,
			},
			left: len,
			checksum: Checksum::new(),
			wanted_checksum: first & 0x7FFF_FFFF,
		})
	}

	pub(super) fn is_finished(&self) -> bool {
		self.left == 0
	}

	/// Whether the two ways of calculating have led to different results so far.
	pub(super) fn arithmetic_matters(&self) -> bool {
		self.calculator.matters
	}

	/// Decode the whole frame with [`Arithmetic::Wrapping`], and switch to that if the checksum at the end
	/// says that it is the right one. Returns which way it is.
	pub(super) fn settle_arithmetic(&mut self) -> Arithmetic {
		let mut trial = self.clone();
		trial.calculator.arithmetic = Arithmetic::Wrapping;
		while !trial.is_finished() {
			if trial.decode(super::FRAMES_AT_ONCE).is_err() {
				break;
			}
		}
		if trial.is_finished() && trial.checksum_is_right() {
			self.calculator.arithmetic = Arithmetic::Wrapping;
		}
		self.calculator.arithmetic
	}

	/// Whether the samples are what the encoder was given. Only known at the end of the frame.
	pub(super) fn checksum_is_right(&self) -> bool {
		self.checksum.result() == self.wanted_checksum
	}

	/// Decode up to `max` more samples per channel. They come out interleaved.
	pub(super) fn decode(&mut self, max: usize) -> Result<Vec<f32>> {
		let count = max.min(self.left);
		let full_scale = full_scale(self.bits);
		let mut out = Vec::with_capacity(count * self.channels);
		for _ in 0..count {
			let frame = self.next_frame()?;
			for &sample in &frame[..self.channels] {
				self.checksum.add(sample, self.bits);
				out.push(to_f32(sample, full_scale));
			}
		}
		self.left -= count;
		Ok(out)
	}

	/// One sample for each channel (or the same twice).
	fn next_frame(&mut self) -> Result<[i32; 2]> {
		let silent = if self.channels == 1 {
			LEFT_SILENT
		} else {
			LEFT_SILENT | RIGHT_SILENT
		};
		if self.flags & silent == silent {
			return Ok([0; 2]);
		}
		if self.channels == 1 || self.flags & SAME_CHANNELS != 0 {
			let number = self.next_filtered(0)?;
			let sample = self.predictor.undo_mono(number, &mut self.calculator);
			return Ok([sample; 2]);
		}
		let first = self.next_filtered(0)?;
		let second = self.next_filtered(1)?;
		let [difference, middle] = self
			.predictor
			.undo_stereo([first, second], &mut self.calculator);
		let left = middle.wrapping_sub(difference / 2);
		Ok([left, left.wrapping_add(difference)])
	}

	/// Read a number of `channel` and undo its filters.
	fn next_filtered(&mut self, channel: usize) -> Result<i32> {
		let number = self.reader.next(&mut self.sizes[channel])?;
		let filters = self.filters[channel].iter_mut();
		Ok(filters.fold(number, |number, filter| {
			filter.undo(number, &mut self.calculator)
		}))
	}
}

/// Keeps track of how large the numbers of a channel usually are.
#[derive(Clone)]
struct NumberSize {
	/// How many bits they need.
	bits: u32,
	/// 32 times the recent average of half the number.
	average: u32,
}

impl NumberSize {
	fn new() -> Self {
		Self {
			bits: 10,
			average: 1 << 14,
		}
	}

	fn learn(&mut self, number: u32) {
		let decay = self.average.wrapping_add(16) >> 5;
		let half = number / 2 + number % 2;
		self.average = self.average.wrapping_add(half).wrapping_sub(decay);
		if self.bits > 0 && self.average < 16 << self.bits {
			self.bits -= 1;
		} else if self.bits < 24 && self.average >= 32 << self.bits {
			self.bits += 1;
		}
	}
}

/// How likely the numbers 0 to 20 are, out of 65536: each entry is where the share of that number
/// starts. Part of the format; the second table is for version 3.99 and later.
const SHARES_OLD: [u32; 22] = [
	0, 14824, 28224, 39348, 47855, 53994, 58171, 60926, 62682, 63786, 64463, 64878, 65126, 65276,
	65365, 65419, 65450, 65469, 65480, 65487, 65491, 65493,
];
const SHARES: [u32; 22] = [
	0, 19578, 36160, 48417, 56323, 60899, 63265, 64435, 64971, 65232, 65351, 65416, 65447, 65466,
	65476, 65482, 65485, 65488, 65490, 65491, 65492, 65493,
];
/// Numbers above 20 have a share of 1 each. The highest one means "larger than that".
const LARGE_NUMBER: u32 = 63;

/// Reads numbers with a "range decoder". Think of the whole frame as one huge fraction between 0
/// and 1. Every possible number has a share of that range, as large as the number is likely; the
/// one whose share the fraction falls in is the next number, and its share is the new range.
#[derive(Clone)]
struct NumberReader {
	/// Shared, so that a copy of the decoder doesn't copy the data.
	data: Arc<[u8]>,
	position: usize,
	/// The last bytes read; one bit of them hasn't been used yet.
	last_bytes: u32,
	/// Where in the range the fraction is, and how large the range is.
	low: u32,
	range: u32,
	shares: &'static [u32; 22],
	is_old: bool,
}

impl NumberReader {
	fn new(data: Arc<[u8]>, position: usize, version: u16) -> Self {
		let first = data.get(position).copied().unwrap_or(0);
		let is_old = version < 3990;
		Self {
			data,
			position: position + 1,
			last_bytes: first.into(),
			low: u32::from(first) >> 1,
			range: 1 << 7,
			shares: if is_old { &SHARES_OLD } else { &SHARES },
			is_old,
		}
	}

	/// Split the range into `parts` and return which one the fraction is in.
	fn part(&mut self, parts: u32) -> Result<u32> {
		// Take in more bytes while the range is too small to split well.
		while self.range <= 1 << 23 {
			let byte = match self.data.get(self.position) {
				Some(&byte) => byte,
				// The last numbers may look a few bytes past the end.
				None if self.position < self.data.len() + 8 => 0,
				None => return decode_error("ape: the audio data ends too early"),
			};
			self.position += 1;
			self.last_bytes = self.last_bytes << 8 | u32::from(byte);
			self.low = self.low << 8 | (self.last_bytes >> 1 & 0xFF);
			self.range <<= 8;
		}
		self.range /= parts;
		if self.range == 0 {
			return decode_error("ape: damaged audio data");
		}
		Ok(self.low / self.range)
	}

	/// Go on with `size` parts from number `start`, out of those `part` made.
	fn choose(&mut self, start: u32, size: u32) {
		self.low = self.low.wrapping_sub(self.range.wrapping_mul(start));
		self.range = self.range.wrapping_mul(size);
	}

	/// A number below `parts` where every one is as likely.
	fn even(&mut self, parts: u32) -> Result<u32> {
		let number = self.part(parts)?;
		self.choose(number, 1);
		Ok(number)
	}

	/// A number where small ones are more likely, following `shares`.
	fn small(&mut self) -> Result<u32> {
		let part = self.part(1 << 16)?;
		let last = self.shares[21];
		if part >= last {
			if part > 0xFFFF {
				return decode_error("ape: damaged audio data");
			}
			self.choose(part, 1);
			return Ok(part - last + 21);
		}
		let number = self.shares.partition_point(|&start| start <= part) - 1;
		let start = self.shares[number];
		self.choose(start, self.shares[number + 1] - start);
		Ok(number as u32)
	}

	/// The next number of a channel, of about the size its others have.
	fn next(&mut self, size: &mut NumberSize) -> Result<i32> {
		let number = if self.is_old {
			self.next_old(size)?
		} else {
			self.next_new(size)?
		};
		size.learn(number);
		// Odd numbers are positive and even ones negative: 0, 1, -1, 2, -2, ...
		let half = (number >> 1) as i32;
		Ok(if number & 1 == 1 { half + 1 } else { -half })
	}

	fn next_old(&mut self, size: &NumberSize) -> Result<u32> {
		let mut high = self.small()?;
		let mut bits = size.bits.saturating_sub(1);
		if high == LARGE_NUMBER {
			bits = self.even(1 << 5)?;
			high = 0;
		}
		let mut low = self.even(1 << bits.min(16))?;
		if bits > 16 {
			low |= self.even(1 << (bits - 16))? << 16;
		}
		Ok(low.wrapping_add(high << bits))
	}

	fn next_new(&mut self, size: &NumberSize) -> Result<u32> {
		let step = (size.average >> 5).max(1);
		let mut high = self.small()?;
		if high == LARGE_NUMBER {
			high = self.even(1 << 16)? << 16;
			high |= self.even(1 << 16)?;
		}
		let low = if step < 1 << 16 {
			self.even(step)?
		} else {
			// Too large to split the range that often, so do it in two goes.
			let low_bits = step.ilog2() - 15;
			let top = self.even((step >> low_bits) + 1)?;
			(top << low_bits) + self.even(1 << low_bits)?
		};
		Ok(low.wrapping_add(high.wrapping_mul(step)))
	}
}

/// The usual CRC-32, of the samples as a WAV file stores them.
#[derive(Clone)]
struct Checksum(u32);

/// The CRC-32 of every possible byte.
const CRC_TABLE: [u32; 256] = {
	let mut table = [0; 256];
	let mut i = 0;
	while i < 256 {
		let mut crc = i as u32;
		let mut bit = 0;
		while bit < 8 {
			crc = if crc & 1 == 1 {
				crc >> 1 ^ 0xEDB8_8320
			} else {
				crc >> 1
			};
			bit += 1;
		}
		table[i] = crc;
		i += 1;
	}
	table
};

impl Checksum {
	fn new() -> Self {
		Self(u32::MAX)
	}

	fn add(&mut self, sample: i32, bits: u32) {
		// 8-bit samples are stored without a sign.
		let sample = if bits == 8 {
			sample.wrapping_add(0x80)
		} else {
			sample
		};
		for byte in &sample.to_le_bytes()[..bits as usize / 8] {
			self.0 = CRC_TABLE[(self.0 as u8 ^ byte) as usize] ^ self.0 >> 8;
		}
	}

	/// The checksum as the file has it: without its lowest bit.
	fn result(&self) -> u32 {
		!self.0 >> 1
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn checksum_is_the_usual_one() {
		let mut checksum = Checksum::new();
		for &byte in b"123456789" {
			checksum.add(i32::from(byte) - 0x80, 8);
		}
		assert_eq!(checksum.result(), 0xCBF4_3926 >> 1);
	}
}
