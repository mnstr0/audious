//! Monkey's Audio (`.ape`), a lossless format that makes small files and takes a lot of work to
//! decode. Versions 3.93 (2001) and later are supported.
//!
//! After the header comes a table with the start of every frame. A frame is several seconds long
//! and decodable by itself, but slow, so it is decoded a little at a time (`ape/frame.rs`).

mod frame;
mod predict;

use std::io::{Seek, SeekFrom};

use symphonia::core::codecs::audio::well_known::CODEC_ID_MONKEYS_AUDIO;
use symphonia::core::common::FourCc;
use symphonia::core::errors::{Result, decode_error, unsupported_error};
use symphonia::core::formats::probe::{ProbeDataMatchSpec, ProbeFormatData};
use symphonia::core::formats::{FormatId, FormatInfo};
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadBytes};

use super::{Block, Layout, Source, bytes_left, channels, read_up_to, sample_rate};
use frame::{FrameDecoder, FrameSettings};
use predict::Arithmetic;

/// How many samples per channel to decode at a time. The strongest compression takes about as
/// long as a tenth of the music it makes, so this keeps the wait short.
const FRAMES_AT_ONCE: usize = 4096;
/// More than the longest frame there is (1,179,648).
const MAX_FRAME_LEN: u32 = 1 << 24;

const OLDEST_VERSION: u16 = 3930;

// Bits of the format flags in the header.
const FLAG_8_BIT: u16 = 1;
const FLAG_HAS_PEAK: u16 = 4;
const FLAG_24_BIT: u16 = 8;
const FLAG_HAS_TABLE_SIZE: u16 = 16;
const FLAG_NO_WAV_HEADER: u16 = 32;

/// What the header says.
struct Header {
	settings: FrameSettings,
	sample_rate: u32,
	/// Samples per channel in every frame but the last, and in the last.
	frame_len: u32,
	last_frame_len: u32,
	/// Where in the file each frame starts, and at the end where the last one stops.
	offsets: Vec<u64>,
}

pub(super) struct MonkeysAudio {
	header: Header,
	/// The frame to start next.
	next: usize,
	/// The frame being decoded.
	current: Option<FrameDecoder>,
	/// Which way of calculating this file was made with, once that is certain.
	arithmetic: Option<Arithmetic>,
	/// The position of the next block.
	position: u64,
}

impl Source for MonkeysAudio {
	const PROBE_DATA: &'static [ProbeFormatData] = &[ProbeFormatData {
		spec: ProbeDataMatchSpec {
			extensions: &["ape"],
			mime_types: &["audio/x-ape", "audio/ape"],
			markers: &[b"MAC "],
		},
		info: FormatInfo {
			format: FormatId::new(FourCc::new(*b"MAC ")),
			short_name: "ape",
			long_name: "Monkey's Audio",
		},
	}];

	fn matches(file: &mut dyn ReadBytes) -> Result<bool> {
		file.ignore_bytes(4)?;
		Ok((3000..5000).contains(&file.read_u16()?))
	}

	fn open(file: &mut MediaSourceStream<'_>) -> Result<(Self, Layout)> {
		let header = read_header(file)?;
		let settings = &header.settings;
		let frames = header.offsets.len() as u64 - 1;
		let total = (frames - 1) * u64::from(header.frame_len) + u64::from(header.last_frame_len);
		let layout = Layout {
			codec: CODEC_ID_MONKEYS_AUDIO,
			sample_rate: header.sample_rate,
			channels: channels(settings.channels)?,
			bits_per_sample: settings.bits,
			frames: Some(total),
			max_block_frames: FRAMES_AT_ONCE,
		};
		// Only samples of more than 16 bits are large enough for this to matter. The version in
		// the file doesn't tell which way it was, but the checksums do.
		let arithmetic = (settings.bits <= 16).then_some(Arithmetic::Wrapping);
		let this = Self {
			header,
			next: 0,
			current: None,
			arithmetic,
			position: 0,
		};
		Ok((this, layout))
	}

	fn next_block(&mut self, file: &mut MediaSourceStream<'_>) -> Result<Option<Block>> {
		if self.current.is_none() && !self.start_frame(file)? {
			return Ok(None);
		}
		let Some(frame) = &mut self.current else {
			return Ok(None);
		};
		let before = self.arithmetic.is_none().then(|| frame.clone());
		let mut decoded = frame.decode(FRAMES_AT_ONCE);
		if let Some(before) = before
			&& frame.arithmetic_matters()
		{
			// From here on the two ways differ, so go back and find out which one is right.
			*frame = before;
			self.arithmetic = Some(frame.settle_arithmetic());
			decoded = frame.decode(FRAMES_AT_ONCE);
		}
		if decoded.is_ok() && frame.is_finished() && !frame.checksum_is_right() {
			log::warn!("ape: wrong checksum, the audio may be damaged");
		}
		if decoded.is_err() || frame.is_finished() {
			self.current = None;
		}
		let start = self.position;
		let block = Block::new(start, self.header.settings.channels, &decoded?);
		self.position += block.frames;
		Ok(Some(block))
	}

	fn seek(&mut self, _: &mut MediaSourceStream<'_>, frame: u64) -> Result<()> {
		// `start_frame` moves to the right place in the file.
		self.next = (frame / u64::from(self.header.frame_len)) as usize;
		self.current = None;
		Ok(())
	}
}

impl MonkeysAudio {
	/// Get ready to decode the next frame. `false` if there is none.
	fn start_frame(&mut self, file: &mut MediaSourceStream<'_>) -> Result<bool> {
		let header = &self.header;
		let offsets = header.offsets.get(self.next..);
		let Some(&[from, to]) = offsets.and_then(<[u64]>::first_chunk) else {
			return Ok(false);
		};
		if file.byte_len().is_some_and(|len| from >= len) {
			return Ok(false);
		}
		let is_last = self.next + 2 == header.offsets.len();
		self.position = self.next as u64 * u64::from(header.frame_len);
		self.next += 1;

		// Frames are made of groups of four bytes, counted from the first frame, but can start in
		// the middle of one.
		let skip = (from - header.offsets[0]) % 4;
		file.seek(SeekFrom::Start(from - skip))?;
		let data = read_up_to(file, (to - from + skip).next_multiple_of(4))?;
		if data.is_empty() {
			return Ok(false);
		}
		let len = if is_last {
			header.last_frame_len
		} else {
			header.frame_len
		};
		let arithmetic = self.arithmetic.unwrap_or(Arithmetic::Exact);
		let (skip, len) = (skip as usize, len as usize);
		let frame = FrameDecoder::new(&header.settings, data, skip, len, arithmetic)?;
		self.current = Some(frame);
		Ok(true)
	}
}

fn read_header(file: &mut MediaSourceStream<'_>) -> Result<Header> {
	let file_start = file.pos();
	file.ignore_bytes(4)?;
	let version = file.read_u16()?;
	if version < OLDEST_VERSION {
		return unsupported_error("ape: made by a version before 3.93");
	}
	let mut header = if version >= 3980 {
		read_new_header(file, version, file_start)?
	} else {
		read_old_header(file, version)?
	};
	// The table counts from the start of the file, without any tags in front of it.
	for offset in &mut header.offsets {
		*offset = offset.saturating_add(file_start);
	}
	// In a file that was cut off, the frames in the table can start after its end.
	if let [.., last, end] = &mut header.offsets[..] {
		*end = (*end).max(*last);
	}
	if !header.offsets.is_sorted() {
		return decode_error("ape: damaged table of frames");
	}
	Ok(header)
}

/// The header since version 3.98.
fn read_new_header(
	file: &mut MediaSourceStream<'_>,
	version: u16,
	file_start: u64,
) -> Result<Header> {
	file.ignore_bytes(2)?;
	let description_len = u64::from(file.read_u32()?);
	let header_len = u64::from(file.read_u32()?);
	let table_bytes = u64::from(file.read_u32()?);
	let wav_header_len = u64::from(file.read_u32()?);
	let audio_len = u64::from(file.read_u32()?) | u64::from(file.read_u32()?) << 32;
	let header_start = file_start + description_len;
	file.seek(SeekFrom::Start(header_start))?;

	let level = file.read_u16()?;
	let _flags = file.read_u16()?;
	let frame_len = file.read_u32()?;
	let last_frame_len = file.read_u32()?;
	let frame_count = file.read_u32()?;
	let bits = u32::from(file.read_u16()?);
	let channels = usize::from(file.read_u16()?);
	let sample_rate = sample_rate(file.read_u32()?)?;

	file.seek(SeekFrom::Start(header_start + header_len))?;
	let table_end = file.pos() + table_bytes;
	let mut offsets = read_table(file, frame_count, table_bytes / 4)?;
	let audio_start = table_end + wav_header_len;
	offsets.push((audio_start + audio_len).saturating_sub(file_start));
	Ok(Header {
		settings: FrameSettings::new(version, level, bits, channels)?,
		sample_rate,
		frame_len: check_frame_len(frame_len)?,
		last_frame_len: check_frame_len(last_frame_len)?.min(frame_len),
		offsets,
	})
}

/// The header before version 3.98.
fn read_old_header(file: &mut MediaSourceStream<'_>, version: u16) -> Result<Header> {
	let level = file.read_u16()?;
	let flags = file.read_u16()?;
	let has = |flag: u16| flags & flag != 0;
	let channels = usize::from(file.read_u16()?);
	let sample_rate = sample_rate(file.read_u32()?)?;
	let wav_header_len = u64::from(file.read_u32()?);
	let wav_end_len = u64::from(file.read_u32()?);
	let frame_count = file.read_u32()?;
	let last_frame_len = file.read_u32()?;
	if has(FLAG_HAS_PEAK) {
		file.ignore_bytes(4)?;
	}
	let table_len = if has(FLAG_HAS_TABLE_SIZE) {
		file.read_u32()?
	} else {
		frame_count
	};
	if !has(FLAG_NO_WAV_HEADER) {
		file.ignore_bytes(wav_header_len)?;
	}
	let mut offsets = read_table(file, frame_count, u64::from(table_len))?;
	let file_len = file.byte_len().unwrap_or(u64::from(u32::MAX));
	offsets.push(file_len.saturating_sub(wav_end_len));

	let bits = if has(FLAG_8_BIT) {
		8
	} else if has(FLAG_24_BIT) {
		24
	} else {
		16
	};
	let frame_len = if version >= 3950 { 73728 * 4 } else { 73728 };
	Ok(Header {
		settings: FrameSettings::new(version, level, bits, channels)?,
		sample_rate,
		frame_len,
		last_frame_len: check_frame_len(last_frame_len)?.min(frame_len),
		offsets,
	})
}

/// Read where each of the `count` frames starts, from a table of `table_len` numbers.
fn read_table(file: &mut MediaSourceStream<'_>, count: u32, table_len: u64) -> Result<Vec<u64>> {
	let count = u64::from(count);
	if count == 0 || count > table_len || table_len.saturating_mul(4) > bytes_left(file) {
		return decode_error("ape: damaged table of frames");
	}
	let table = read_up_to(file, table_len * 4)?;
	let numbers = table
		.as_chunks::<4>()
		.0
		.iter()
		.map(|b| u32::from_le_bytes(*b));
	// The numbers start again from 0 every 4 GB.
	let mut offsets = Vec::with_capacity(count as usize + 1);
	let (mut last, mut wraps) = (0, 0);
	for number in numbers.take(count as usize) {
		if number < last {
			wraps += 1;
		}
		last = number;
		offsets.push(u64::from(number) + (wraps << 32));
	}
	Ok(offsets)
}

fn check_frame_len(len: u32) -> Result<u32> {
	if (1..=MAX_FRAME_LEN).contains(&len) {
		Ok(len)
	} else {
		decode_error("ape: impossible frame length")
	}
}
