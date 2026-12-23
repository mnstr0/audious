//! Turns the bits of a WavPack block into samples, in three steps:
//!
//! 1. [`Entropy`] reads the numbers. Small ones take few bits; what counts as small follows the
//!    music.
//! 2. Each [`Pass`] adds back a guess made from earlier samples (or the other channel).
//! 3. [`Finish`] puts back what was taken off samples of an unusual kind, such as `f32`.

use std::sync::OnceLock;

use symphonia::core::errors::{Result, decode_error};

use super::super::bits::BitReader;
use super::super::{full_scale, to_f32};
use super::{
	FALSE_STEREO, FLOAT, HYBRID, HYBRID_BALANCE, HYBRID_BITRATE, Header, JOINT_STEREO, part, parts,
};

/// The most passes the format allows.
const MAX_PASSES: usize = 16;

/// Decode a block, given its header and what follows it. The samples come out interleaved.
pub(super) fn block(header: &Header, body: &[u8]) -> Result<Vec<f32>> {
	let two = header.stores_two();
	let mut passes: Vec<Pass> = Vec::new();
	let mut entropy = Entropy::new(header);
	let mut finish = Finish::new(header);
	let mut bits = None;
	for part in parts(body) {
		match part.id {
			part::TERMS => passes = read_terms(part.data, two)?,
			part::WEIGHTS => read_weights(&mut passes, part.data, two),
			part::HISTORY => read_history(&mut passes, part.data, two),
			part::MEDIANS => entropy.read_medians(part.data),
			part::HYBRID_PROFILE => entropy.read_profile(part.data),
			part::FLOAT_INFO => finish.read_float_info(part.data),
			part::INT32_INFO => finish.read_int32_info(part.data),
			part::SAMPLES => bits = Some(BitReader::new(part.data)),
			part::EXTRA_BITS => finish.read_extra_bits(part.data),
			_ => {}
		}
	}
	let Some(mut bits) = bits else {
		return decode_error("wavpack: a block without samples");
	};

	let mut samples = Vec::with_capacity(header.frames as usize * header.channels());
	let mut checksum = u32::MAX;
	for frame in 0..header.frames as usize {
		let mut left = entropy.next(&mut bits, 0)?;
		if two {
			let mut right = entropy.next(&mut bits, 1)?;
			for pass in &mut passes {
				(left, right) = pass.undo_stereo(left, right, frame);
			}
			if header.has(JOINT_STEREO) {
				right = right.wrapping_sub(left >> 1);
				left = left.wrapping_add(right);
			}
			checksum = add_to_checksum(add_to_checksum(checksum, left), right);
			samples.push(finish.sample(left)?);
			samples.push(finish.sample(right)?);
		} else {
			for pass in &mut passes {
				left = pass.undo_mono(left, frame);
			}
			checksum = add_to_checksum(checksum, left);
			let sample = finish.sample(left)?;
			samples.push(sample);
			if header.has(FALSE_STEREO) {
				samples.push(sample);
			}
		}
	}
	if checksum != header.checksum {
		return decode_error("wavpack: wrong checksum");
	}
	Ok(samples)
}

fn add_to_checksum(checksum: u32, sample: i32) -> u32 {
	checksum.wrapping_mul(3).wrapping_add(sample as u32)
}

/// The signed 16-bit numbers in `data`.
fn numbers(data: &[u8]) -> impl Iterator<Item = i32> {
	let pairs = data.as_chunks::<2>().0.iter();
	pairs.map(|&pair| i32::from(i16::from_le_bytes(pair)))
}

/// WavPack stores large numbers as their logarithm: 8 bits before and 8 bits after the point,
/// counted from 1/256. These are the 8 bits after the point, for going there and back.
struct LogTables {
	/// `256 * log2(1 + i / 256)`
	log: [u8; 256],
	/// `256 * 2^(i / 256) - 256`
	exp: [u8; 256],
}

fn log_tables() -> &'static LogTables {
	static TABLES: OnceLock<LogTables> = OnceLock::new();
	TABLES.get_or_init(|| {
		let step = |i: usize| i as f64 / 256.0;
		LogTables {
			log: std::array::from_fn(|i| (256.0 * (1.0 + step(i)).log2()).round() as u8),
			exp: std::array::from_fn(|i| (256.0 * (step(i).exp2() - 1.0)).round() as u8),
		}
	})
}

/// Back from a stored logarithm to the number.
fn from_log(log: i32) -> i32 {
	let size = log.unsigned_abs();
	let digits = u64::from(log_tables().exp[size as usize & 0xFF]) | 0x100;
	let power = (size >> 8).min(32);
	let number = if power > 9 {
		digits << (power - 9)
	} else {
		digits >> (9 - power)
	};
	let number = number as i32;
	if log < 0 {
		number.wrapping_neg()
	} else {
		number
	}
}

/// The logarithm of `number`, as WavPack stores it.
fn to_log(number: u32) -> i32 {
	if number == 0 {
		return 0;
	}
	let number = u64::from(number) + u64::from(number >> 9);
	let digits = number.ilog2() + 1;
	// The eight digits after the first.
	let rest = if digits < 9 {
		number << (9 - digits)
	} else {
		number >> (digits - 9)
	};
	((digits << 8) + u32::from(log_tables().log[rest as usize & 0xFF])) as i32
}

/// What is remembered about the size of a channel's numbers.
#[derive(Default)]
struct ChannelSize {
	/// Three typical sizes, times 16. Half of the numbers are below the first, half of the rest
	/// less than the second above that, and so on.
	medians: [u32; 3],
	/// Hybrid only: the recent average of the logarithm, times 256.
	average_log: i32,
	/// Hybrid only: how precise to be, and how that changes with every sample.
	precision: i32,
	precision_change: i32,
	/// Hybrid only: how far off a number may be. 0 for not at all.
	allowed_error: u32,
}

impl ChannelSize {
	fn median(&self, which: usize) -> u32 {
		(self.medians[which] >> 4) + 1
	}

	/// The number was above this median: move it up by 5 steps.
	fn raise(&mut self, which: usize) {
		let median = &mut self.medians[which];
		let step = 128 >> which;
		*median = median.wrapping_add((median.wrapping_add(step) / step).wrapping_mul(5));
	}

	/// The number was below this median: move it down by 2 steps.
	fn lower(&mut self, which: usize) {
		let median = &mut self.medians[which];
		let step = 128 >> which;
		*median = median.wrapping_sub((median.wrapping_add(step - 2) / step).wrapping_mul(2));
	}

	/// The recent average of the logarithm, rounded.
	fn level(&self) -> i32 {
		self.average_log.wrapping_add(0x80) >> 8
	}

	/// The smallest number of size class `class`, and how much larger it can be.
	fn range(&mut self, class: u32) -> (u32, u32) {
		let mut start = 0u32;
		for which in 0..class.min(2) as usize {
			start = start.wrapping_add(self.median(which));
			self.raise(which);
		}
		let which = class.min(2) as usize;
		let size = self.median(which);
		if class > 2 {
			start = start.wrapping_add(size.wrapping_mul(class - 2));
			self.raise(2);
		} else {
			self.lower(which);
		}
		(start, size - 1)
	}
}

/// Reads the numbers.
struct Entropy {
	hybrid: bool,
	/// Hybrid only: whether `precision` is about the size of the file rather than the error.
	by_bitrate: bool,
	balance: bool,
	two: bool,
	channels: [ChannelSize; 2],
	/// How many more numbers of a run of zeros to hand out.
	zeros: u32,
	/// One bit of the size class is shared with the next number: it was a 1, or a 0.
	carried_one: bool,
	carried_zero: bool,
}

impl Entropy {
	fn new(header: &Header) -> Self {
		Self {
			hybrid: header.has(HYBRID),
			by_bitrate: header.has(HYBRID_BITRATE),
			balance: header.has(HYBRID_BALANCE),
			two: header.stores_two(),
			channels: Default::default(),
			zeros: 0,
			carried_one: false,
			carried_zero: false,
		}
	}

	fn read_medians(&mut self, data: &[u8]) {
		let medians = self.channels.iter_mut().flat_map(|c| &mut c.medians);
		for (median, number) in medians.zip(numbers(data)) {
			*median = from_log(number) as u32;
		}
	}

	fn read_profile(&mut self, data: &[u8]) {
		let count = if self.two { 2 } else { 1 };
		let mut numbers = numbers(data);
		let channels = &mut self.channels[..count];
		if self.by_bitrate {
			for (channel, number) in channels.iter_mut().zip(numbers.by_ref().take(count)) {
				channel.average_log = from_log(number);
			}
		}
		for (channel, number) in channels.iter_mut().zip(numbers.by_ref().take(count)) {
			channel.precision = number << 16;
		}
		for (channel, number) in channels.iter_mut().zip(numbers) {
			channel.precision_change = from_log(number);
		}
	}

	/// Hybrid only: work out how precise the next number of each channel is.
	fn update_allowed_error(&mut self) {
		let mut precision = [0; 2];
		for (precision, channel) in precision.iter_mut().zip(&mut self.channels) {
			channel.precision = channel.precision.wrapping_add(channel.precision_change);
			*precision = channel.precision >> 16;
		}
		let levels = [self.channels[0].level(), self.channels[1].level()];
		if self.two && self.by_bitrate && self.balance {
			// Spend more bits on the louder channel, out of the same total.
			let [first, second] = precision;
			let shift = (levels[1] - levels[0] + second + 1) >> 1;
			precision = if shift > first {
				[0, first * 2]
			} else if -shift > first {
				[first * 2, 0]
			} else {
				[first - shift, first + shift]
			};
		}
		for ((channel, precision), level) in self.channels.iter_mut().zip(precision).zip(levels) {
			let log = if self.by_bitrate {
				level - precision + 0x100
			} else {
				precision
			};
			channel.allowed_error = if self.by_bitrate && log <= 0 {
				0
			} else {
				from_log(log) as u32
			};
		}
	}

	/// Read a count: up to 1 as it is, and above that as a power of two and the rest.
	fn read_count(bits: &mut BitReader<'_>) -> Result<u32> {
		match bits.ones(33)? {
			small @ 0..=1 => Ok(small),
			digits @ 2..=32 => Ok(1 << (digits - 1) | bits.bits(digits - 1)?),
			_ => decode_error("wavpack: impossible number"),
		}
	}

	/// In silence: whether the next number is one of a run of zeros.
	fn in_zeros(&mut self, bits: &mut BitReader<'_>) -> Result<bool> {
		let quiet = self.channels.iter().all(|channel| channel.medians[0] < 2);
		if !quiet || self.carried_zero || self.carried_one {
			return Ok(false);
		}
		if self.zeros > 0 {
			self.zeros -= 1;
			return Ok(self.zeros > 0);
		}
		self.zeros = Self::read_count(bits)?;
		if self.zeros > 0 {
			for channel in &mut self.channels {
				channel.medians = [0; 3];
			}
		}
		Ok(self.zeros > 0)
	}

	/// Which of the ranges between the medians the next number is in.
	fn read_class(&mut self, bits: &mut BitReader<'_>) -> Result<u32> {
		if std::mem::take(&mut self.carried_zero) {
			return Ok(0);
		}
		let mut ones = bits.ones(17)?;
		if ones == 17 {
			return decode_error("wavpack: impossible number");
		}
		if ones == 16 {
			ones += Self::read_count(bits)?;
		}
		// The lowest bit says something about the number after this one.
		let class = ones / 2 + u32::from(self.carried_one);
		self.carried_one = ones % 2 == 1;
		self.carried_zero = !self.carried_one;
		Ok(class)
	}

	/// The next number, for channel number `channel`.
	fn next(&mut self, bits: &mut BitReader<'_>, channel: usize) -> Result<i32> {
		if self.in_zeros(bits)? {
			let channel = &mut self.channels[channel];
			channel.average_log -= channel.level();
			return Ok(0);
		}
		let class = self.read_class(bits)?;
		if self.hybrid && channel == 0 {
			self.update_allowed_error();
		}
		let channel = &mut self.channels[channel];
		let (mut low, mut extent) = channel.range(class);
		let number = if channel.allowed_error == 0 {
			low.wrapping_add(read_up_to_number(bits, extent)?)
		} else {
			// Halve the range until it is as small as the error may be; then take the middle.
			loop {
				let half = extent.wrapping_add(1) >> 1;
				if extent <= channel.allowed_error {
					break low.wrapping_add(half);
				}
				if bits.bit()? {
					low = low.wrapping_add(half);
					extent -= half;
				} else {
					extent = half - 1;
				}
			}
		};
		let negative = bits.bit()?;
		if self.by_bitrate {
			channel.average_log += to_log(number) - channel.level();
		}
		Ok(if negative { !number } else { number } as i32)
	}
}

/// Read a number from 0 to `max`, with one bit less for the small ones if there are bits to spare.
fn read_up_to_number(bits: &mut BitReader<'_>, max: u32) -> Result<u32> {
	if max == 0 {
		return Ok(0);
	}
	let digits = max.ilog2();
	let spare = ((2u64 << digits) - u64::from(max) - 1) as u32;
	let number = bits.bits(digits)?;
	if number < spare {
		return Ok(number);
	}
	Ok((number << 1)
		.wrapping_sub(spare)
		.wrapping_add(bits.bits(1)?))
}

/// Adds back one guess that was taken off the samples.
struct Pass {
	/// What the guess is made from. 1 to 8: the sample that long ago. 17 and 18: the last two.
	/// Negative: the other channel.
	term: i32,
	/// How fast to learn from mistakes.
	delta: i32,
	/// How much the guess counts, for each channel, in 1/1024.
	weights: [i32; 2],
	/// Earlier samples of each channel. A ring for terms 1 to 8, or else the newest first.
	history: [[i32; 8]; 2],
}

fn read_terms(data: &[u8], two: bool) -> Result<Vec<Pass>> {
	if data.len() > MAX_PASSES {
		return decode_error("wavpack: too many passes");
	}
	// The last one done while encoding is the first to undo.
	let passes = data.iter().rev().map(|&byte| {
		let term = i32::from(byte & 0x1F) - 5;
		// The negative ones need another channel.
		if !matches!(term, -3..=-1 | 1..=8 | 17 | 18) || (term < 0 && !two) {
			return decode_error("wavpack: unknown kind of guess");
		}
		Ok(Pass {
			term,
			delta: i32::from(byte >> 5),
			weights: [0; 2],
			history: [[0; 8]; 2],
		})
	});
	passes.collect()
}

fn read_weights(passes: &mut [Pass], data: &[u8], two: bool) {
	let count = if two { 2 } else { 1 };
	for (pass, stored) in passes.iter_mut().rev().zip(data.chunks_exact(count)) {
		for (weight, &byte) in pass.weights.iter_mut().zip(stored) {
			let coarse = i32::from(byte as i8) * 8;
			let correction = if coarse > 0 { (coarse + 64) >> 7 } else { 0 };
			*weight = coarse + correction;
		}
	}
}

fn read_history(passes: &mut [Pass], data: &[u8], two: bool) {
	let mut numbers = numbers(data).map(from_log);
	for pass in passes.iter_mut().rev() {
		// Terms 17 and 18 store all of one channel first, and the others take turns.
		let places: Vec<(usize, usize)> = match pass.term {
			17 | 18 if two => vec![(0, 0), (0, 1), (1, 0), (1, 1)],
			17 | 18 => vec![(0, 0), (0, 1)],
			term if term < 0 => vec![(0, 0), (1, 0)],
			term if two => (0..term as usize).flat_map(|i| [(0, i), (1, i)]).collect(),
			term => (0..term as usize).map(|i| (0, i)).collect(),
		};
		for (channel, place) in places {
			let Some(number) = numbers.next() else {
				return;
			};
			pass.history[channel][place] = number;
		}
	}
}

/// `weight` 1024ths of `sample`, rounded.
fn weighted(weight: i32, sample: i32) -> i32 {
	((i64::from(weight) * i64::from(sample) + 512) >> 10) as i32
}

impl Pass {
	fn undo_mono(&mut self, sample: i32, frame: usize) -> i32 {
		self.undo_from_same_channel(0, sample, frame)
	}

	fn undo_stereo(&mut self, left: i32, right: i32, frame: usize) -> (i32, i32) {
		if self.term > 0 {
			return (
				self.undo_from_same_channel(0, left, frame),
				self.undo_from_same_channel(1, right, frame),
			);
		}
		// `history[0][0]` is the last right sample and `history[1][0]` the last left one.
		let [last_right, last_left] = [self.history[0][0], self.history[1][0]];
		let (left, right) = if self.term == -1 {
			let left = self.undo_from_other_channel(0, left, last_right);
			(left, self.undo_from_other_channel(1, right, left))
		} else {
			let right = self.undo_from_other_channel(1, right, last_left);
			let guess = if self.term == -2 { right } else { last_right };
			(self.undo_from_other_channel(0, left, guess), right)
		};
		self.history[0][0] = right;
		self.history[1][0] = left;
		(left, right)
	}

	fn undo_from_same_channel(&mut self, channel: usize, stored: i32, frame: usize) -> i32 {
		let history = &mut self.history[channel];
		let weight = &mut self.weights[channel];
		let guess = if self.term > 8 {
			// Go on in the same direction, or half as much.
			let [last, before] = [i64::from(history[0]), i64::from(history[1])];
			let guess = if self.term == 17 {
				2 * last - before
			} else {
				(3 * last - before) >> 1
			};
			guess as i32
		} else {
			history[frame % 8]
		};
		let sample = stored.wrapping_add(weighted(*weight, guess));
		if guess != 0 && stored != 0 {
			*weight += if (guess ^ stored) < 0 {
				-self.delta
			} else {
				self.delta
			};
		}
		if self.term > 8 {
			history[1] = history[0];
			history[0] = sample;
		} else {
			history[(frame + self.term as usize) % 8] = sample;
		}
		sample
	}

	fn undo_from_other_channel(&mut self, channel: usize, stored: i32, guess: i32) -> i32 {
		let weight = &mut self.weights[channel];
		let sample = stored.wrapping_add(weighted(*weight, guess));
		if guess != 0 && stored != 0 {
			let step = if (guess ^ stored) < 0 {
				-self.delta
			} else {
				self.delta
			};
			*weight = (*weight + step).clamp(-1024, 1024);
		}
		sample
	}
}

/// How the lowest bits of samples that are wider than 24 bits were left out.
#[derive(Default)]
struct Int32Info {
	/// This many are stored apart from the rest.
	stored: u32,
	/// This many are always 0, always 1, or always like the lowest bit above them.
	zeros: u32,
	ones: u32,
	repeats: u32,
}

/// How to make `f32` samples out of whole numbers.
#[derive(Default)]
struct FloatInfo {
	flags: u8,
	shift: u32,
	/// The exponent (the power of two) of the loudest sample.
	max_exponent: i32,
	/// The exponent that stands for full volume; 127 is usual.
	full_volume: i32,
}

// Bits of `FloatInfo::flags`: what to do with the bits a sample is short of.
const FILL_WITH_ONES: u8 = 1;
const FILL_WITH_SAME: u8 = 2;
const FILL_WITH_STORED: u8 = 4;
/// Samples that became 0 only because they were so quiet are stored apart.
const TINY_STORED: u8 = 8;
const NEGATIVE_ZERO: u8 = 16;

/// Turns whole numbers into samples from -1.0 to 1.0.
struct Finish<'a> {
	full_scale: f64,
	/// Zeros to add at the end.
	shift: u32,
	/// Only lossy samples can go out of range, by being rounded.
	lossy: bool,
	bytes: u32,
	float: Option<FloatInfo>,
	int32: Int32Info,
	/// The bits that samples wider than 24 bits have on top.
	extra_bits: Option<BitReader<'a>>,
}

impl<'a> Finish<'a> {
	fn new(header: &Header) -> Self {
		let bytes = header.bytes_per_sample();
		Self {
			full_scale: full_scale(bytes * 8),
			shift: header.shift(),
			lossy: header.has(HYBRID),
			bytes,
			float: header.has(FLOAT).then(FloatInfo::default),
			int32: Int32Info::default(),
			extra_bits: None,
		}
	}

	fn read_float_info(&mut self, data: &[u8]) {
		if let (Some(float), &[flags, shift, max, full]) = (&mut self.float, data) {
			*float = FloatInfo {
				flags,
				shift: u32::from(shift).min(31),
				max_exponent: i32::from(max),
				full_volume: i32::from(full),
			};
		}
	}

	fn read_int32_info(&mut self, data: &[u8]) {
		if let &[stored, zeros, ones, repeats] = data {
			let [stored, zeros, ones, repeats] =
				[stored, zeros, ones, repeats].map(|bits| u32::from(bits).min(31));
			self.int32 = Int32Info {
				stored,
				zeros,
				ones,
				repeats,
			};
		}
	}

	fn read_extra_bits(&mut self, data: &'a [u8]) {
		// A checksum comes first.
		self.extra_bits = data.get(4..).map(BitReader::new);
	}

	fn sample(&mut self, number: i32) -> Result<f32> {
		if let Some(float) = &self.float {
			return float_sample(float, number, self.extra_bits.as_mut());
		}
		let mut number = i64::from(number);
		let info = &self.int32;
		if info.stored > 0 {
			number <<= info.stored;
			if let Some(bits) = &mut self.extra_bits {
				number |= i64::from(bits.bits(info.stored)?);
			}
		}
		if info.zeros > 0 {
			number <<= info.zeros;
		} else if info.ones > 0 {
			number = ((number + 1) << info.ones) - 1;
		} else if info.repeats > 0 {
			let lowest = number & 1;
			number = ((number + lowest) << info.repeats) - lowest;
		}
		let mut number = number << self.shift;
		if self.lossy {
			// The largest that has `shift` zeros at the end.
			let limit = 1i64 << (self.bytes * 8 - 1);
			let largest = ((limit - 1) >> self.shift) << self.shift;
			number = number.clamp(-limit, largest);
		}
		Ok(to_f32(number as i32, self.full_scale))
	}
}

/// Put an `f32` together out of its sign, exponent and digits.
fn float_sample(
	info: &FloatInfo,
	number: i32,
	mut extra: Option<&mut BitReader<'_>>,
) -> Result<f32> {
	let has = |flag: u8| info.flags & flag != 0;
	let mut negative = number < 0;
	let mut digits = number.unsigned_abs().wrapping_shl(info.shift);
	let mut exponent = 0;
	if number == 0 {
		if let Some(bits) = extra.filter(|_| has(TINY_STORED)) {
			if bits.bit()? {
				digits = bits.bits(23)?;
				if info.max_exponent >= 25 {
					exponent = bits.bits(8)?;
				}
				negative = bits.bit()?;
			} else if has(NEGATIVE_ZERO) {
				negative = bits.bit()?;
			}
		}
	} else if digits >= 1 << 24 {
		// Infinity, or not a number.
		exponent = 255;
		digits = 0;
		if let Some(bits) = extra
			&& bits.bit()?
		{
			digits = bits.bits(23)?;
		}
	} else if info.max_exponent > 0 {
		// Digits below the lowest were cut off so that every sample has the same exponent. Move
		// up until the first digit is in its place, and fill in the rest.
		let missing = 23 - digits.max(1).ilog2() as i32;
		let mut filled = missing;
		let mut result = info.max_exponent;
		if result <= missing {
			result -= 1;
			filled = result;
		}
		result -= filled;
		exponent = result as u32;
		if filled > 0 {
			digits <<= filled;
			let ones = (1 << filled) - 1;
			let filled = filled as u32;
			digits |= if has(FILL_WITH_ONES) {
				ones
			} else {
				match &mut extra {
					Some(bits) if has(FILL_WITH_SAME) => u32::from(bits.bit()?) * ones,
					Some(bits) if has(FILL_WITH_STORED) => bits.bits(filled)?,
					_ => 0,
				}
			};
		}
	}
	let sign = u32::from(negative) << 31;
	let sample = f32::from_bits(sign | exponent << 23 | digits & 0x7F_FFFF);
	if !sample.is_finite() {
		return Ok(0.0);
	}
	Ok(match info.full_volume {
		127 => sample,
		full => sample * 2f32.powi(127 - full),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The tables are worked out with floating point, which may differ a little from one system
	/// to the next. This shows that no entry is close enough to the next number to be affected.
	#[test]
	fn log_tables_cannot_round_differently() {
		for i in 0..256 {
			let step = f64::from(i) / 256.0;
			for exact in [256.0 * (1.0 + step).log2(), 256.0 * (step.exp2() - 1.0)] {
				assert!((exact.fract() - 0.5).abs() > 1e-6, "{i}: {exact}");
			}
		}
	}

	#[test]
	fn logarithms_go_there_and_back() {
		for number in [0, 1, 2, 3, 100, 255, 256, 5000, 1 << 20, 0x7F00_0000] {
			let back = from_log(to_log(number)) as u32;
			assert!(back.abs_diff(number) <= number / 200, "{number}: {back}");
		}
		assert_eq!(from_log(-256), -1);
	}
}
