//! WavPack (`.wv`): lossless, and lossy in its "hybrid" mode.
//!
//! The file is a row of blocks, each about half a second of one or two channels, with everything
//! needed to decode it. More channels are several blocks for the same stretch of time. Inside,
//! a block is a list of labelled parts: settings, and the bits of the samples.
//!
//! This file finds blocks and takes their parts apart; `wavpack/decode.rs` turns the bits into
//! samples. The layout is described in "WavPack 4 & 5 Binary File / Block Format" by David
//! Bryant, the author of WavPack.

mod decode;

use std::io::{Seek, SeekFrom};

use symphonia::core::audio::{Channels, Position};
use symphonia::core::codecs::audio::well_known::CODEC_ID_WAVPACK;
use symphonia::core::errors::{Error, Result, decode_error, unsupported_error};
use symphonia::core::formats::FormatInfo;
use symphonia::core::formats::probe::{ProbeDataMatchSpec, ProbeFormatData};
use symphonia::core::formats::well_known::FORMAT_ID_WAVPACK;
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadBytes};

use super::samples::CODEC_ID_WAVPACK_LOSSY;
use super::{Block, Layout, MAX_CHANNELS, Source, channels, read_up_to, sample_rate};

const HEADER_LEN: usize = 32;
/// Limits that no real file goes over, so a damaged one can't ask for absurd amounts of memory.
const MAX_BLOCK_BYTES: u32 = 16 << 20;
const MAX_BLOCK_FRAMES: u32 = 1 << 18;
/// How far to look for the next block after damage.
const MAX_GAP: usize = 1 << 20;
/// Once the place to seek to is known this closely, the blocks are gone through one by one.
const SEEK_CLOSE_ENOUGH: u64 = 1 << 18;

const SAMPLE_RATES: [u32; 15] = [
	6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000,
	192_000,
];

// Bits of `Header::flags`.
const MONO: u32 = 1 << 2;
const HYBRID: u32 = 1 << 3;
const JOINT_STEREO: u32 = 1 << 4;
const FLOAT: u32 = 1 << 7;
const HYBRID_BITRATE: u32 = 1 << 9;
const HYBRID_BALANCE: u32 = 1 << 10;
const FIRST_OF_FRAME: u32 = 1 << 11;
const LAST_OF_FRAME: u32 = 1 << 12;
/// Both channels are the same, and only one is stored.
const FALSE_STEREO: u32 = 1 << 30;
const DSD: u32 = 1 << 31;

/// The start of every block.
#[derive(Clone, Copy)]
struct Header {
	/// Bytes after the header.
	body_len: u32,
	/// Samples per channel in the whole file, if the encoder knew.
	total_frames: Option<u64>,
	/// Where in the track the block starts.
	index: u64,
	/// Samples per channel in the block. 0 if it only has information.
	frames: u32,
	flags: u32,
	/// Checksum of the decoded samples.
	checksum: u32,
}

impl Header {
	/// `None` if these bytes aren't the start of a block.
	fn parse(bytes: &[u8; HEADER_LEN]) -> Option<Self> {
		let u32_at = |at: usize| {
			u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
		};
		let version = u16::from_le_bytes([bytes[8], bytes[9]]);
		let body_len = u32_at(4).checked_sub(HEADER_LEN as u32 - 8)?;
		let frames = u32_at(20);
		let plausible = bytes.starts_with(b"wvpk")
			&& (0x402..=0x410).contains(&version)
			&& body_len <= MAX_BLOCK_BYTES
			&& frames <= MAX_BLOCK_FRAMES;
		// The fifth byte of these two came later. The total skips every value that would look
		// like "unknown" (all ones) in the first four.
		let (index_high, total_high) = (u64::from(bytes[10]), u64::from(bytes[11]));
		let total = u32_at(12);
		plausible.then(|| Self {
			body_len,
			total_frames: (total != u32::MAX)
				.then(|| (u64::from(total) + (total_high << 32)).saturating_sub(total_high)),
			index: u64::from(u32_at(16)) + (index_high << 32),
			frames,
			flags: u32_at(24),
			checksum: u32_at(28),
		})
	}

	fn has(&self, flag: u32) -> bool {
		self.flags & flag != 0
	}

	/// How many channels come out of the block.
	fn channels(&self) -> usize {
		if self.has(MONO) { 1 } else { 2 }
	}

	/// Whether two channels are stored in it.
	fn stores_two(&self) -> bool {
		!self.has(MONO | FALSE_STEREO)
	}

	fn bytes_per_sample(&self) -> u32 {
		(self.flags & 3) + 1
	}

	/// How many zeros were taken off the end of every sample.
	fn shift(&self) -> u32 {
		(self.flags >> 13) & 31
	}

	/// The sample rate, unless it's an unusual one stored elsewhere.
	fn sample_rate(&self) -> Option<u32> {
		SAMPLE_RATES.get((self.flags >> 23) as usize & 15).copied()
	}
}

/// One labelled part of a block.
struct Part<'a> {
	id: u8,
	data: &'a [u8],
}

mod part {
	pub(super) const TERMS: u8 = 0x02;
	pub(super) const WEIGHTS: u8 = 0x03;
	pub(super) const HISTORY: u8 = 0x04;
	pub(super) const MEDIANS: u8 = 0x05;
	pub(super) const HYBRID_PROFILE: u8 = 0x06;
	pub(super) const FLOAT_INFO: u8 = 0x08;
	pub(super) const INT32_INFO: u8 = 0x09;
	pub(super) const SAMPLES: u8 = 0x0A;
	pub(super) const EXTRA_BITS: u8 = 0x0C;
	pub(super) const CHANNEL_INFO: u8 = 0x0D;
	pub(super) const SAMPLE_RATE: u8 = 0x27;
}

/// The parts of a block, given what follows its header.
fn parts(mut body: &[u8]) -> impl Iterator<Item = Part<'_>> {
	std::iter::from_fn(move || {
		let (&label, rest) = body.split_first()?;
		// The size is in units of two bytes. Bit 7 says it takes three bytes instead of one, and
		// bit 6 that the last byte is only there to make the size even.
		let (words, rest) = if label & 0x80 != 0 {
			let (size, rest) = rest.split_first_chunk::<3>()?;
			(u32::from_le_bytes([size[0], size[1], size[2], 0]), rest)
		} else {
			let (&size, rest) = rest.split_first()?;
			(u32::from(size), rest)
		};
		let (data, rest) = rest.split_at_checked(words as usize * 2)?;
		body = rest;
		let padding = usize::from(label & 0x40 != 0).min(data.len());
		Some(Part {
			id: label & 0x3F,
			data: &data[..data.len() - padding],
		})
	})
}

/// Every channel of one stretch of time.
struct Frame {
	first: Header,
	/// Interleaved.
	samples: Vec<f32>,
	channels: usize,
	speakers: Option<Position>,
	unusual_rate: Option<u32>,
}

pub(super) struct WavPack {
	/// Where in the file the first block is.
	start: u64,
	/// The position the first block claims to have. Not 0 if the file was cut out of another.
	first_index: u64,
	channels: usize,
	/// The first stretch of audio: decoded already to learn about the file.
	first: Option<Block>,
}

impl Source for WavPack {
	const PROBE_DATA: &'static [ProbeFormatData] = &[ProbeFormatData {
		spec: ProbeDataMatchSpec {
			extensions: &["wv"],
			mime_types: &["audio/x-wavpack"],
			markers: &[b"wvpk"],
		},
		info: FormatInfo {
			format: FORMAT_ID_WAVPACK,
			short_name: "wavpack",
			long_name: "WavPack",
		},
	}];

	fn matches(file: &mut dyn ReadBytes) -> Result<bool> {
		let mut bytes = [0; HEADER_LEN];
		file.read_buf_exact(&mut bytes)?;
		Ok(Header::parse(&bytes).is_some())
	}

	fn open(file: &mut MediaSourceStream<'_>) -> Result<(Self, Layout)> {
		let start = file.pos();
		let Some(frame) = read_frame(file)? else {
			return decode_error("wavpack: no audio found");
		};
		let header = frame.first;
		let rate = frame.unusual_rate.or(header.sample_rate());
		let speakers = frame
			.speakers
			.filter(|speakers| speakers.bits().count_ones() as usize == frame.channels);
		let layout = Layout {
			codec: if header.has(HYBRID) {
				CODEC_ID_WAVPACK_LOSSY
			} else {
				CODEC_ID_WAVPACK
			},
			sample_rate: sample_rate(rate.unwrap_or(0))?,
			channels: match speakers {
				Some(speakers) => Channels::Positioned(speakers),
				None => channels(frame.channels)?,
			},
			bits_per_sample: header.bytes_per_sample() * 8,
			frames: header.total_frames,
			max_block_frames: header.frames as usize,
		};
		let this = Self {
			start,
			first_index: header.index,
			channels: frame.channels,
			first: Some(Block::new(0, frame.channels, &frame.samples)),
		};
		Ok((this, layout))
	}

	fn next_block(&mut self, file: &mut MediaSourceStream<'_>) -> Result<Option<Block>> {
		if let Some(first) = self.first.take() {
			return Ok(Some(first));
		}
		let Some(frame) = read_frame(file)? else {
			return Ok(None);
		};
		if frame.channels != self.channels {
			return decode_error("wavpack: the number of channels changes");
		}
		let start = frame.first.index.saturating_sub(self.first_index);
		Ok(Some(Block::new(start, self.channels, &frame.samples)))
	}

	fn seek(&mut self, file: &mut MediaSourceStream<'_>, frame: u64) -> Result<()> {
		self.first = None;
		let wanted = frame + self.first_index;
		// Halve the part of the file it can be in until that is small. `low` is always the start
		// of a block that isn't too late.
		let (mut low, mut high) = (self.start, file.byte_len().unwrap_or(self.start));
		while high.saturating_sub(low) > SEEK_CLOSE_ENOUGH {
			let middle = low + (high - low) / 2;
			file.seek(SeekFrom::Start(middle))?;
			match next_frame_start(file)? {
				Some((position, header)) if position < high && header.index <= wanted => {
					low = position;
				}
				_ => high = middle,
			}
		}
		file.seek(SeekFrom::Start(low))?;
		while let Some((position, header)) = next_frame_start(file)? {
			if header.index + u64::from(header.frames) > wanted {
				file.seek(SeekFrom::Start(position))?;
				break;
			}
			file.ignore_bytes(u64::from(header.body_len))?;
		}
		Ok(())
	}
}

/// Find the next block, going past anything else. Leaves `file` after its header. `None` at the
/// end of the file, or if there is only something else (tags) for a long while.
fn next_header(file: &mut MediaSourceStream<'_>) -> Result<Option<Header>> {
	let mut bytes = [0; HEADER_LEN];
	if at_end(file.read_buf_exact(&mut bytes))? {
		return Ok(None);
	}
	for _ in 0..MAX_GAP {
		if let Some(header) = Header::parse(&bytes) {
			return Ok(Some(header));
		}
		bytes.copy_within(1.., 0);
		if at_end(file.read_buf_exact(&mut bytes[HEADER_LEN - 1..]))? {
			return Ok(None);
		}
	}
	Ok(None)
}

/// Whether reading failed because the file is over. Other errors are passed on.
fn at_end(read: std::io::Result<()>) -> Result<bool> {
	match read {
		Ok(()) => Ok(false),
		Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(true),
		Err(e) => Err(Error::IoError(e)),
	}
}

/// Find the next block that starts a new stretch of time and has audio, and where it is.
fn next_frame_start(file: &mut MediaSourceStream<'_>) -> Result<Option<(u64, Header)>> {
	while let Some(header) = next_header(file)? {
		if header.has(FIRST_OF_FRAME) && header.frames > 0 {
			return Ok(Some((file.pos() - HEADER_LEN as u64, header)));
		}
		file.ignore_bytes(u64::from(header.body_len))?;
	}
	Ok(None)
}

/// Read and decode the blocks of the next stretch of time.
fn read_frame(file: &mut MediaSourceStream<'_>) -> Result<Option<Frame>> {
	let Some((_, first)) = next_frame_start(file)? else {
		return Ok(None);
	};
	let mut frame = Frame {
		first,
		samples: Vec::new(),
		channels: 0,
		speakers: None,
		unusual_rate: None,
	};
	let mut decoded: Vec<Vec<f32>> = Vec::new();
	let mut header = first;
	loop {
		if header.has(DSD) {
			return unsupported_error("wavpack: DSD audio");
		}
		if header.frames != first.frames || decoded.len() >= MAX_CHANNELS {
			return decode_error("wavpack: blocks that don't belong together");
		}
		let body = read_up_to(file, u64::from(header.body_len))?;
		for part in parts(&body) {
			match part.id {
				part::CHANNEL_INFO => frame.speakers = speakers(part.data),
				part::SAMPLE_RATE => frame.unusual_rate = Some(little_endian(part.data)),
				_ => {}
			}
		}
		decoded.push(decode::block(&header, &body)?);
		frame.channels += header.channels();
		if header.has(LAST_OF_FRAME) {
			break;
		}
		header = match next_header(file)? {
			Some(header) => header,
			None => return Ok(None),
		};
	}
	frame.samples = if decoded.len() == 1 {
		decoded.swap_remove(0)
	} else {
		interleave(&decoded, first.frames as usize)
	};
	Ok(Some(frame))
}

/// Put the channels of several blocks side by side.
fn interleave(blocks: &[Vec<f32>], frames: usize) -> Vec<f32> {
	let total = blocks.iter().map(Vec::len).sum();
	let mut samples = Vec::with_capacity(total);
	for frame in 0..frames {
		for block in blocks {
			let channels = block.len() / frames;
			samples.extend_from_slice(&block[frame * channels..][..channels]);
		}
	}
	samples
}

/// The speakers the channels are for: how many there are, and then one bit for each.
fn speakers(info: &[u8]) -> Option<Position> {
	let mask = match info {
		[_, mask @ ..] if mask.len() <= 4 => little_endian(mask),
		// More than 255 channels are possible as well, with a longer count.
		[_, _, _, mask @ ..] => little_endian(&mask[..mask.len().min(4)]),
		_ => return None,
	};
	Position::from_wave_channel_mask(mask).filter(|speakers| !speakers.is_empty())
}

/// Up to four bytes as a number, the lowest first.
fn little_endian(bytes: &[u8]) -> u32 {
	let bytes = bytes.iter().take(4).rev();
	bytes.fold(0, |number, &byte| number << 8 | u32::from(byte))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn takes_blocks_apart() {
		// A part of 3 bytes and one to make it even, then one with a long size, then a broken one.
		let body = [0x45, 2, 1, 2, 3, 0, 0x8A, 1, 0, 0, 7, 8, 0x02, 9, 1];
		let found: Vec<_> = parts(&body).map(|p| (p.id, p.data.to_vec())).collect();
		assert_eq!(found, [(5, vec![1, 2, 3]), (0x0A, vec![7, 8])]);
	}

	#[test]
	fn reads_speaker_positions() {
		let surround = Position::from_wave_channel_mask(0x3F);
		assert_eq!(speakers(&[6, 0x3F]), surround);
		assert_eq!(speakers(&[6, 0x3F, 0, 0]), surround);
		assert_eq!(speakers(&[2]), None);
		assert_eq!(speakers(&[]), None);
	}
}
