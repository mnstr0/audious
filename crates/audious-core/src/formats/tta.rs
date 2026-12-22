//! True Audio (`.tta`), a lossless format.
//!
//! After a header and a table with the size of every frame come the frames, each about a second
//! long and decodable by itself. A sample is stored as the difference between it and a guess made
//! from the samples before it, in as few bits as fit.

use std::io::{Seek, SeekFrom};

use symphonia::core::codecs::audio::well_known::CODEC_ID_TTA;
use symphonia::core::common::FourCc;
use symphonia::core::errors::{Result, decode_error, unsupported_error};
use symphonia::core::formats::probe::{ProbeDataMatchSpec, ProbeFormatData};
use symphonia::core::formats::{FormatId, FormatInfo};
use symphonia::core::io::{MediaSourceStream, ReadBytes};

use super::bits::BitReader;
use super::{
	Block, Layout, Source, bytes_left, channels, full_scale, read_up_to, sample_rate, to_f32,
};

pub(super) struct TrueAudio {
	channels: usize,
	bytes_per_sample: u32,
	/// Samples per channel in the whole file.
	total_frames: u64,
	/// Samples per channel in every frame but the last.
	frame_len: u64,
	/// Where in the file each frame starts, and at the end where the last one stops.
	offsets: Vec<u64>,
	/// The frame to decode next.
	next: usize,
}

impl Source for TrueAudio {
	const PROBE_DATA: &'static [ProbeFormatData] = &[ProbeFormatData {
		spec: ProbeDataMatchSpec {
			extensions: &["tta"],
			mime_types: &["audio/x-tta"],
			markers: &[b"TTA1"],
		},
		info: FormatInfo {
			format: FormatId::new(FourCc::new(*b"TTA1")),
			short_name: "tta",
			long_name: "True Audio",
		},
	}];

	fn matches(file: &mut dyn ReadBytes) -> Result<bool> {
		file.ignore_bytes(4)?;
		// Audio, or audio that is locked with a password.
		Ok(matches!(file.read_u16()?, 1 | 2))
	}

	fn open(file: &mut MediaSourceStream<'_>) -> Result<(Self, Layout)> {
		file.ignore_bytes(4)?;
		if file.read_u16()? != 1 {
			return unsupported_error("tta: the file is locked with a password");
		}
		let channel_count = usize::from(file.read_u16()?);
		let channels = channels(channel_count)?;
		let bits = u32::from(file.read_u16()?);
		if !(1..=24).contains(&bits) {
			return unsupported_error("tta: unknown sample size");
		}
		let rate = sample_rate(file.read_u32()?)?;
		let total_frames = u64::from(file.read_u32()?);
		let _header_checksum = file.read_u32()?;

		// The format fixes the length of a frame at 256/245 of a second.
		let frame_len = (u64::from(rate) * 256 / 245).max(1);
		let count = total_frames.div_ceil(frame_len);
		if count * 4 > bytes_left(file) {
			return decode_error("tta: the file is cut off");
		}
		let sizes = read_up_to(file, count * 4)?;
		let _table_checksum = file.read_u32()?;
		let mut offsets = vec![file.pos()];
		let mut end = file.pos();
		for size in sizes.as_chunks::<4>().0 {
			end += u64::from(u32::from_le_bytes(*size));
			offsets.push(end);
		}

		let this = Self {
			channels: channel_count,
			bytes_per_sample: bits.div_ceil(8),
			total_frames,
			frame_len,
			offsets,
			next: 0,
		};
		let layout = Layout {
			codec: CODEC_ID_TTA,
			sample_rate: rate,
			channels,
			bits_per_sample: bits,
			frames: Some(total_frames),
			max_block_frames: frame_len as usize,
		};
		Ok((this, layout))
	}

	fn next_block(&mut self, file: &mut MediaSourceStream<'_>) -> Result<Option<Block>> {
		let Some(&[from, to]) = self.offsets.get(self.next..).and_then(<[u64]>::first_chunk) else {
			return Ok(None);
		};
		let start = self.next as u64 * self.frame_len;
		self.next += 1;
		if file.pos() != from {
			file.seek(SeekFrom::Start(from))?;
		}
		let data = read_up_to(file, to - from)?;
		if data.is_empty() {
			return Ok(None);
		}
		let frames = self.frame_len.min(self.total_frames - start) as usize;
		let samples = decode_frame(&data, frames, self.channels, self.bytes_per_sample)?;
		Ok(Some(Block::new(start, self.channels, &samples)))
	}

	fn seek(&mut self, _: &mut MediaSourceStream<'_>, frame: u64) -> Result<()> {
		// `next_block` moves to the right place in the file.
		self.next = (frame / self.frame_len) as usize;
		Ok(())
	}
}

fn decode_frame(data: &[u8], frames: usize, channels: usize, bytes: u32) -> Result<Vec<f32>> {
	// The last four bytes are a checksum.
	let Some((data, _)) = data.split_last_chunk::<4>() else {
		return decode_error("tta: empty frame");
	};
	let mut bits = BitReader::new(data);
	let mut decoders: Vec<_> = (0..channels).map(|_| ChannelDecoder::new(bytes)).collect();
	let full_scale = full_scale(bytes * 8);
	let mut samples = Vec::with_capacity(frames * channels);
	let mut frame = vec![0i32; channels];
	for _ in 0..frames {
		for (sample, decoder) in frame.iter_mut().zip(&mut decoders) {
			*sample = decoder.next(&mut bits)?;
		}
		undo_channel_differences(&mut frame);
		samples.extend(frame.iter().map(|&s| to_f32(s, full_scale)));
	}
	Ok(samples)
}

/// Channels are stored as the difference to the one after them, and the last as the average of
/// itself and the one before.
fn undo_channel_differences(frame: &mut [i32]) {
	let Some((last, others)) = frame.split_last_mut() else {
		return;
	};
	if let Some(difference) = others.last() {
		*last = last.wrapping_add(difference / 2);
	}
	let mut next = *last;
	for sample in others.iter_mut().rev() {
		*sample = next.wrapping_sub(*sample);
		next = *sample;
	}
}

/// What is remembered between the samples of a channel.
struct ChannelDecoder {
	/// For numbers that are small for this channel, and for what larger ones have on top.
	small: BitWidth,
	large: BitWidth,
	filter: Filter,
	/// How much of the previous sample goes into the guess: all of it but one part in 2^this.
	/// `None` for all of it.
	decay: Option<u32>,
	previous: i32,
}

impl ChannelDecoder {
	fn new(bytes_per_sample: u32) -> Self {
		let (filter_shift, decay) = match bytes_per_sample {
			1 => (10, Some(4)),
			2 => (9, Some(5)),
			_ => (10, Some(5)),
		};
		Self {
			small: BitWidth::new(),
			large: BitWidth::new(),
			filter: Filter::new(filter_shift),
			decay,
			previous: 0,
		}
	}

	fn next(&mut self, bits: &mut BitReader<'_>) -> Result<i32> {
		let difference = self.read_difference(bits)?;
		let sample = self.filter.undo(difference);
		let previous = i64::from(self.previous);
		let guess = match self.decay {
			Some(shift) => ((previous << shift) - previous) >> shift,
			None => previous,
		};
		self.previous = sample.wrapping_add(guess as i32);
		Ok(self.previous)
	}

	/// Read one number: how often a power of two fits in it, as a row of ones, and the remainder.
	fn read_difference(&mut self, bits: &mut BitReader<'_>) -> Result<i32> {
		let ones = bits.ones(u32::MAX)?;
		let value = if ones == 0 {
			bits.bits(self.small.bits)?
		} else {
			let bits_wide = self.large.bits;
			let high = u64::from(ones - 1) << bits_wide;
			let Ok(high) = u32::try_from(high) else {
				return decode_error("tta: impossible sample");
			};
			let extra = high | bits.bits(bits_wide)?;
			self.large.learn(extra);
			extra.wrapping_add(1 << self.small.bits)
		};
		self.small.learn(value);
		// Odd numbers are positive and even ones negative: 0, 1, -1, 2, -2, ...
		let half = (value >> 1) as i32;
		Ok(if value & 1 == 1 { half + 1 } else { -half })
	}
}

/// Keeps track of how many bits the numbers of a channel usually need.
struct BitWidth {
	bits: u32,
	/// 16 times the average of recent numbers.
	average: u32,
}

impl BitWidth {
	fn new() -> Self {
		Self {
			bits: 10,
			average: 1 << 14,
		}
	}

	fn learn(&mut self, value: u32) {
		self.average = (self.average - (self.average >> 4)).wrapping_add(value);
		if self.bits > 0 && self.average < 16 << self.bits {
			self.bits -= 1;
		} else if self.bits < 27 && self.average > 32 << self.bits {
			self.bits += 1;
		}
	}
}

/// Guesses a sample from eight numbers that describe the ones before it, and learns from every
/// mistake.
struct Filter {
	shift: u32,
	/// How much each of the numbers counts.
	weights: [i32; 8],
	/// The numbers: older samples, and how they changed.
	history: [i32; 8],
	/// How far to move each weight when a guess is wrong.
	steps: [i32; 8],
	last_error: i32,
}

impl Filter {
	fn new(shift: u32) -> Self {
		Self {
			shift,
			weights: [0; 8],
			history: [0; 8],
			steps: [0; 8],
			last_error: 0,
		}
	}

	fn undo(&mut self, error: i32) -> i32 {
		let mut sum = 1i32 << (self.shift - 1);
		let direction = self.last_error.signum();
		for i in 0..8 {
			self.weights[i] = self.weights[i].wrapping_add(self.steps[i] * direction);
			sum = sum.wrapping_add(self.history[i].wrapping_mul(self.weights[i]));
		}
		self.last_error = error;
		let sample = error.wrapping_add(sum >> self.shift);

		let [.., a, b, c, d] = self.history;
		self.steps.copy_within(1..5, 0);
		for (step, (value, size)) in
			self.steps[4..]
				.iter_mut()
				.zip([(a, 1), (b, 2), (c, 2), (d, 4)])
		{
			*step = if value < 0 { -size } else { size };
		}
		self.history.copy_within(1..5, 0);
		// The newest sample, and how it changed once, twice and three times over.
		let change = sample.wrapping_sub(d);
		let change2 = change.wrapping_sub(c);
		let change3 = change2.wrapping_sub(b);
		self.history[4..].copy_from_slice(&[change3, change2, change, sample]);
		sample
	}
}
