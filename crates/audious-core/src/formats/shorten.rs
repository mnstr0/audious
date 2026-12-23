//! Shorten (`.shn`), an old lossless format still found in archives of live recordings.
//!
//! The file is one long row of bits (the highest of each byte first) with commands in it: "here
//! are 256 samples, stored this way", "samples are shifted by 2 bits from now on" and so on.
//! There is nothing to help with seeking, so places to go back to are noted while decoding.

use std::io::{Seek, SeekFrom};

use symphonia::core::common::FourCc;
use symphonia::core::errors::{Error, Result, decode_error, unsupported_error};
use symphonia::core::formats::probe::{ProbeDataMatchSpec, ProbeFormatData};
use symphonia::core::formats::{FormatId, FormatInfo};
use symphonia::core::io::{MediaSourceStream, ReadBytes};

use super::samples::CODEC_ID_SHORTEN;
use super::{Block, Layout, MAX_CHANNELS, Source, channels, full_scale, sample_rate, to_f32};

const MAX_BLOCK_FRAMES: u32 = 1 << 16;
/// How many samples per channel to collect before handing them on.
const FRAMES_AT_ONCE: usize = 4096;
/// How far apart to note places to go back to, in samples per channel.
const NOTE_EVERY: u64 = 1 << 19;

/// Reads bits, the highest of each byte first.
#[derive(Clone, Default)]
struct Bits {
	/// The byte being read, with the bits that are left at the top.
	byte: u8,
	left: u32,
}

impl Bits {
	fn refill(&mut self, file: &mut MediaSourceStream<'_>) -> Result<()> {
		if self.left == 0 {
			self.byte = file.read_byte()?;
			self.left = 8;
		}
		Ok(())
	}

	fn drop_bits(&mut self, count: u32) {
		self.byte = self.byte.checked_shl(count).unwrap_or(0);
		self.left -= count;
	}

	/// A number stored as how often 2^`low_bits` fits in it (that many zeros and a one) and the
	/// remainder.
	fn number(&mut self, file: &mut MediaSourceStream<'_>, low_bits: u32) -> Result<u32> {
		if low_bits > 31 {
			return decode_error("shorten: impossible number");
		}
		let mut number = 0u64;
		loop {
			self.refill(file)?;
			let zeros = self.byte.leading_zeros().min(self.left);
			number += u64::from(zeros);
			if zeros < self.left {
				self.drop_bits(zeros + 1);
				break;
			}
			self.left = 0;
		}
		let mut wanted = low_bits;
		while wanted > 0 {
			self.refill(file)?;
			let take = wanted.min(self.left);
			number = number << take | u64::from(self.byte >> (8 - take));
			self.drop_bits(take);
			wanted -= take;
		}
		u32::try_from(number).map_err(|_| Error::DecodeError("shorten: impossible number"))
	}

	/// A number that can be negative: the lowest bit is the sign.
	fn signed(&mut self, file: &mut MediaSourceStream<'_>, low_bits: u32) -> Result<i32> {
		let number = self.number(file, low_bits + 1)?;
		let half = (number >> 1) as i32;
		Ok(if number & 1 == 1 { !half } else { half })
	}

	/// A number with its own size in front.
	fn sized(&mut self, file: &mut MediaSourceStream<'_>) -> Result<u32> {
		let low_bits = self.number(file, 2)?;
		self.number(file, low_bits)
	}
}

/// The kinds of samples that can be stored.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SampleKind {
	Unsigned8,
	Signed16,
}

impl SampleKind {
	/// What silence is stored as.
	fn middle(self) -> i32 {
		match self {
			Self::Unsigned8 => 0x80,
			Self::Signed16 => 0,
		}
	}

	fn bits(self) -> u32 {
		match self {
			Self::Unsigned8 => 8,
			Self::Signed16 => 16,
		}
	}
}

/// What stays the same for the whole file.
struct Settings {
	version: u8,
	kind: SampleKind,
	/// How many samples before a block are needed to decode it.
	overlap: usize,
	frames: Option<u64>,
}

#[derive(Clone)]
struct Channel {
	/// The last `overlap` samples and then the current block.
	samples: Vec<i32>,
	/// The averages of the last few blocks.
	averages: Vec<i32>,
}

/// What changes while decoding. Copied to note a place to go back to.
#[derive(Clone)]
struct State {
	bits: Bits,
	block_frames: usize,
	/// Zeros that were taken off the end of every sample.
	shift: u32,
	channels: Vec<Channel>,
	/// Which channel the next block is for.
	channel: usize,
	/// The next frame to decode.
	position: u64,
}

struct Note {
	/// Where in the file to go on reading.
	file_position: u64,
	state: State,
}

pub(super) struct Shorten {
	settings: Settings,
	state: State,
	/// Places to go back to, the first at the start.
	notes: Vec<Note>,
	finished: bool,
}

impl Source for Shorten {
	const PROBE_DATA: &'static [ProbeFormatData] = &[ProbeFormatData {
		spec: ProbeDataMatchSpec {
			extensions: &["shn"],
			mime_types: &["application/x-shorten"],
			markers: &[b"ajkg"],
		},
		info: FormatInfo {
			format: FormatId::new(FourCc::new(*b"ajkg")),
			short_name: "shorten",
			long_name: "Shorten",
		},
	}];

	fn matches(file: &mut dyn ReadBytes) -> Result<bool> {
		file.ignore_bytes(4)?;
		Ok((1..=3).contains(&file.read_u8()?))
	}

	fn open(file: &mut MediaSourceStream<'_>) -> Result<(Self, Layout)> {
		file.ignore_bytes(4)?;
		let version = file.read_u8()?;
		let mut bits = Bits::default();
		let kind = match bits.sized(file)? {
			2 => SampleKind::Unsigned8,
			// Both byte orders: this only matters for turning the file back into a WAV.
			3 | 5 => SampleKind::Signed16,
			_ => return unsupported_error("shorten: unknown kind of samples"),
		};
		let channel_count = bits.sized(file)? as usize;
		if !(1..=MAX_CHANNELS).contains(&channel_count) {
			return decode_error("shorten: impossible number of channels");
		}
		let block_frames = check_block_frames(bits.sized(file)?)?;
		let max_order = bits.sized(file)? as usize;
		let averages = bits.sized(file)? as usize;
		if max_order > 1024 || averages > 1024 {
			return decode_error("shorten: damaged header");
		}
		for _ in 0..bits.sized(file)? {
			bits.number(file, 7)?;
		}

		// The header of the original WAV file comes first.
		if bits.number(file, 2)? != command::BYTES {
			return unsupported_error("shorten: no WAV header");
		}
		let header = read_bytes(&mut bits, file)?;
		let wav = WavHeader::parse(&header)
			.filter(|wav| wav.channels == channel_count && wav.bits == kind.bits())
			.ok_or(Error::Unsupported("shorten: not made from a WAV file"))?;

		let overlap = max_order.max(3);
		let state = State {
			bits,
			block_frames,
			shift: 0,
			channels: vec![
				Channel {
					samples: vec![0; overlap],
					averages: vec![kind.middle(); averages],
				};
				channel_count
			],
			channel: 0,
			position: 0,
		};
		let layout = Layout {
			codec: CODEC_ID_SHORTEN,
			sample_rate: sample_rate(wav.sample_rate)?,
			channels: channels(channel_count)?,
			bits_per_sample: kind.bits(),
			frames: wav.frames,
			max_block_frames: FRAMES_AT_ONCE + block_frames,
		};
		let this = Self {
			settings: Settings {
				version,
				kind,
				overlap,
				frames: wav.frames,
			},
			notes: vec![Note {
				file_position: file.pos(),
				state: state.clone(),
			}],
			state,
			finished: false,
		};
		Ok((this, layout))
	}

	fn next_block(&mut self, file: &mut MediaSourceStream<'_>) -> Result<Option<Block>> {
		let start = self.state.position;
		let channels = self.state.channels.len();
		let mut samples = Vec::new();
		while !self.finished && samples.len() < FRAMES_AT_ONCE * channels {
			match self.state.next_block(file, &self.settings, &mut samples) {
				Ok(more) => self.finished = !more,
				// What follows can't be understood without what was damaged. Play what there is.
				Err(Error::DecodeError(e)) => {
					log::warn!("stopping at damaged audio: {e}");
					self.finished = true;
				}
				Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
					self.finished = true;
				}
				Err(e) => return Err(e),
			}
		}
		self.note_place(file.pos());
		if samples.is_empty() {
			return Ok(None);
		}
		Ok(Some(Block::new(start, channels, &samples)))
	}

	fn seek(&mut self, file: &mut MediaSourceStream<'_>, frame: u64) -> Result<()> {
		let after = self.notes.partition_point(|n| n.state.position <= frame);
		let note = &self.notes[after.saturating_sub(1)];
		// Going on from here is quicker if that is closer than the last note before `frame`.
		let position = self.state.position;
		if self.finished || position > frame || position < note.state.position {
			file.seek(SeekFrom::Start(note.file_position))?;
			self.state = note.state.clone();
			self.finished = false;
		}
		// Skip here rather than let the player do it, which spares it the unneeded samples.
		while self.state.position + (FRAMES_AT_ONCE as u64) * 2 < frame {
			if self.next_block(file)?.is_none() {
				break;
			}
		}
		Ok(())
	}
}

impl Shorten {
	/// Remember this place if it is far enough from the last one.
	fn note_place(&mut self, file_position: u64) {
		let last = self.notes.last().map_or(0, |note| note.state.position);
		if !self.finished && self.state.position >= last + NOTE_EVERY {
			self.notes.push(Note {
				file_position,
				state: self.state.clone(),
			});
		}
	}
}

mod command {
	/// 0 to 3: samples, with a guess from that many samples before them.
	pub(super) const LAST_SIMPLE_GUESS: u32 = 3;
	pub(super) const END: u32 = 4;
	pub(super) const BLOCK_FRAMES: u32 = 5;
	pub(super) const SHIFT: u32 = 6;
	/// Samples with a guess that has its own recipe.
	pub(super) const PREDICTED: u32 = 7;
	pub(super) const SILENCE: u32 = 8;
	/// Bytes that aren't audio: the header and end of the original file.
	pub(super) const BYTES: u32 = 9;
}

impl State {
	/// Go through commands until there is a block for every channel, and add it to `out`.
	/// `false` at the end.
	fn next_block(
		&mut self,
		file: &mut MediaSourceStream<'_>,
		settings: &Settings,
		out: &mut Vec<f32>,
	) -> Result<bool> {
		loop {
			match self.bits.number(file, 2)? {
				command::END => return Ok(false),
				command::BLOCK_FRAMES => {
					self.block_frames = check_block_frames(self.bits.sized(file)?)?;
				}
				command::SHIFT => {
					self.shift = self.bits.number(file, 2)?;
					if self.shift > 31 {
						return decode_error("shorten: impossible shift");
					}
				}
				command::BYTES => {
					read_bytes(&mut self.bits, file)?;
				}
				command => {
					self.read_samples(file, settings, command)?;
					self.channel += 1;
					if self.channel == self.channels.len() {
						self.channel = 0;
						self.hand_out(settings, out);
						return Ok(true);
					}
				}
			}
		}
	}

	/// Read a block of samples for the current channel.
	fn read_samples(
		&mut self,
		file: &mut MediaSourceStream<'_>,
		settings: &Settings,
		command: u32,
	) -> Result<()> {
		let bits = &mut self.bits;
		let channel = &mut self.channels[self.channel];
		let overlap = settings.overlap;
		// Keep the end of the last block, for the guesses.
		channel.samples.drain(..channel.samples.len() - overlap);
		let average = channel.average(settings.version, self.shift);
		let samples = &mut channel.samples;
		let count = self.block_frames;

		match command {
			command::SILENCE => samples.resize(overlap + count, 0),
			0..=command::LAST_SIMPLE_GUESS => {
				let low_bits = bits.number(file, 3)?;
				for _ in 0..count {
					let error = bits.signed(file, low_bits)?;
					let [.., c, b, a] = samples[..] else {
						return decode_error("shorten: no earlier samples");
					};
					let guess = match command {
						0 => average,
						1 => a,
						2 => a.wrapping_mul(2).wrapping_sub(b),
						_ => a.wrapping_sub(b).wrapping_mul(3).wrapping_add(c),
					};
					samples.push(guess.wrapping_add(error));
				}
			}
			command::PREDICTED => {
				let low_bits = bits.number(file, 3)?;
				let order = bits.number(file, 2)? as usize;
				if order > overlap {
					return decode_error("shorten: impossible guess");
				}
				let mut weights = Vec::with_capacity(order);
				for _ in 0..order {
					weights.push(bits.signed(file, 5)?);
				}
				let rounding = if settings.version >= 2 { 1 << 5 } else { 0 };
				for _ in 0..count {
					let earlier = samples.iter().rev().zip(&weights);
					let sum = earlier.fold(rounding, |sum: i32, (sample, weight)| {
						sum.wrapping_add(sample.wrapping_sub(average).wrapping_mul(*weight))
					});
					let error = bits.signed(file, low_bits)?;
					samples.push((sum >> 5).wrapping_add(error).wrapping_add(average));
				}
			}
			_ => return decode_error("shorten: unknown command"),
		}
		channel.learn_average(settings, self.shift);
		Ok(())
	}

	/// Add the current block of every channel to `out`.
	fn hand_out(&mut self, settings: &Settings, out: &mut Vec<f32>) {
		let kind = settings.kind;
		let full_scale = full_scale(kind.bits());
		let left = settings
			.frames
			.map(|frames| frames - self.position.min(frames));
		// The last block may be longer than what is left of the track.
		let count = left.map_or(self.block_frames, |left| {
			left.min(self.block_frames as u64) as usize
		});
		for i in 0..count {
			for channel in &self.channels {
				// A block of another channel can be shorter if the size changed in between.
				let stored = channel.samples.get(settings.overlap + i).copied();
				let sample = stored.unwrap_or(0).wrapping_shl(self.shift) - kind.middle();
				out.push(to_f32(sample, full_scale));
			}
		}
		self.position += count as u64;
	}
}

impl Channel {
	/// The average of the last blocks, which samples are stored relative to.
	fn average(&self, version: u8, shift: u32) -> i32 {
		let count = self.averages.len() as i64;
		if count == 0 {
			return 0;
		}
		let rounding = if version >= 2 { count / 2 } else { 0 };
		let sum: i64 = self.averages.iter().map(|&a| i64::from(a)).sum();
		let average = (sum + rounding) / count;
		(if version >= 2 {
			average >> shift
		} else {
			average
		}) as i32
	}

	/// Work out the average of the block that was just read.
	fn learn_average(&mut self, settings: &Settings, shift: u32) {
		if self.averages.is_empty() {
			return;
		}
		let block = &self.samples[settings.overlap..];
		let count = block.len() as i64;
		let sum: i64 = block.iter().map(|&s| i64::from(s)).sum();
		let average = if settings.version >= 2 {
			((sum + count / 2) / count) << shift
		} else {
			sum / count
		};
		self.averages.remove(0);
		self.averages.push(average as i32);
	}
}

fn check_block_frames(frames: u32) -> Result<usize> {
	if (1..=MAX_BLOCK_FRAMES).contains(&frames) {
		Ok(frames as usize)
	} else {
		decode_error("shorten: impossible block size")
	}
}

/// Read bytes that aren't audio.
fn read_bytes(bits: &mut Bits, file: &mut MediaSourceStream<'_>) -> Result<Vec<u8>> {
	let count = bits.number(file, 5)?;
	let mut bytes = Vec::new();
	for _ in 0..count {
		bytes.push(bits.number(file, 8)? as u8);
	}
	Ok(bytes)
}

/// What the header of the original WAV file says.
struct WavHeader {
	channels: usize,
	sample_rate: u32,
	bits: u32,
	frames: Option<u64>,
}

impl WavHeader {
	fn parse(header: &[u8]) -> Option<Self> {
		let (riff, mut chunks) = header.split_first_chunk::<12>()?;
		if !riff.starts_with(b"RIFF") || !riff.ends_with(b"WAVE") {
			return None;
		}
		let mut wav = None;
		while let Some((name_and_size, rest)) = chunks.split_first_chunk::<8>() {
			let [a, b, c, d, size @ ..] = *name_and_size;
			let size = u32::from_le_bytes(size);
			match &[a, b, c, d] {
				b"fmt " => {
					let format = rest.first_chunk::<16>()?;
					wav = Some(Self {
						channels: u16::from_le_bytes([format[2], format[3]]).into(),
						sample_rate: u32::from_le_bytes([
							format[4], format[5], format[6], format[7],
						]),
						bits: u16::from_le_bytes([format[14], format[15]]).into(),
						frames: None,
					});
				}
				b"data" => {
					let mut wav = wav?;
					let frame_bytes = (wav.channels as u64 * u64::from(wav.bits / 8)).max(1);
					// Programs that don't know the size write 0 or the largest number.
					let known = size != 0 && size < u32::MAX - 0xFF;
					wav.frames = known.then(|| u64::from(size) / frame_bytes);
					return Some(wav);
				}
				_ => {}
			}
			chunks = rest.get((size as usize).next_multiple_of(2)..)?;
		}
		None
	}
}
