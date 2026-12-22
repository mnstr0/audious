//! CRI ADX (`.adx`), the lossy format of many console games' music.
//!
//! The channels take turns with blocks of 18 bytes: how loud the block is, and 32 samples of four
//! bits. Each of those corrects a guess made from the two samples before it.

use std::io::{Seek, SeekFrom};

use symphonia::core::common::FourCc;
use symphonia::core::errors::{Result, decode_error, unsupported_error};
use symphonia::core::formats::probe::{ProbeDataMatchSpec, ProbeFormatData};
use symphonia::core::formats::{FormatId, FormatInfo};
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadBytes};

use super::samples::CODEC_ID_ADX;
use super::{
	Block, Layout, MAX_CHANNELS, Source, channels, full_scale, read_up_to, sample_rate, to_f32,
};

/// Bytes and samples in a block of one channel.
const BLOCK_BYTES: usize = 18;
const BLOCK_FRAMES: usize = 32;
/// How many blocks per channel to decode at a time.
const BLOCKS_AT_ONCE: usize = 64;

pub(super) struct Adx {
	/// Where in the file the first block is.
	start: u64,
	total_frames: u64,
	/// How much the last sample and the one before it count for the guess, in 1/4096.
	weights: [i32; 2],
	/// The last two samples of each channel.
	history: Vec<[i32; 2]>,
	/// The next frame to decode.
	position: u64,
}

impl Source for Adx {
	const PROBE_DATA: &'static [ProbeFormatData] = &[ProbeFormatData {
		spec: ProbeDataMatchSpec {
			extensions: &["adx"],
			mime_types: &["audio/x-adx"],
			markers: &[&[0x80, 0x00]],
		},
		info: FormatInfo {
			format: FormatId::new(FourCc::new(*b"adx ")),
			short_name: "adx",
			long_name: "CRI ADX",
		},
	}];

	fn matches(file: &mut dyn ReadBytes) -> Result<bool> {
		// Two bytes are easily found by chance, so look closely at the rest.
		file.ignore_bytes(2)?;
		let notice_end = u64::from(file.read_be_u16()?);
		let [kind, block_bytes, bits, channels] = file.read_quad_bytes()?;
		let rate = file.read_be_u32()?;
		let plausible = matches!(kind, 2..=4)
			&& usize::from(block_bytes) == BLOCK_BYTES
			&& bits == 4
			&& (1..=MAX_CHANNELS).contains(&usize::from(channels))
			&& (1000..=192_000).contains(&rate)
			&& (18..8192).contains(&notice_end);
		if !plausible {
			return Ok(false);
		}
		// 12 bytes are read. The notice ends where the audio starts, 4 bytes after `notice_end`.
		file.ignore_bytes(notice_end - 2 - 12)?;
		let mut notice = [0; 6];
		file.read_buf_exact(&mut notice)?;
		Ok(notice == *b"(c)CRI")
	}

	fn open(file: &mut MediaSourceStream<'_>) -> Result<(Self, Layout)> {
		let file_start = file.pos();
		file.ignore_bytes(2)?;
		let start = file_start + u64::from(file.read_be_u16()?) + 4;
		let [kind, _, _, channel_count] = file.read_quad_bytes()?;
		if kind != 3 {
			return unsupported_error("adx: unknown variant");
		}
		let channels = channels(usize::from(channel_count))?;
		let sample_rate = sample_rate(file.read_be_u32()?)?;
		let total_frames = u64::from(file.read_be_u32()?);
		let cutoff = file.read_be_u16()?;
		let _version = file.read_u8()?;
		if file.read_u8()? & 0x18 != 0 {
			return unsupported_error("adx: the file is encrypted");
		}
		file.seek(SeekFrom::Start(start))?;

		let this = Self {
			start,
			total_frames,
			weights: weights(f64::from(cutoff), f64::from(sample_rate)),
			history: vec![[0; 2]; usize::from(channel_count)],
			position: 0,
		};
		let layout = Layout {
			codec: CODEC_ID_ADX,
			sample_rate,
			channels,
			bits_per_sample: 16,
			frames: Some(total_frames),
			max_block_frames: BLOCK_FRAMES * BLOCKS_AT_ONCE,
		};
		Ok((this, layout))
	}

	fn next_block(&mut self, file: &mut MediaSourceStream<'_>) -> Result<Option<Block>> {
		let channels = self.history.len();
		let start = self.position;
		let left = self.total_frames.saturating_sub(start);
		let data = read_up_to(file, (BLOCK_BYTES * channels * BLOCKS_AT_ONCE) as u64)?;
		let mut samples = Vec::new();
		for blocks in data.chunks_exact(BLOCK_BYTES * channels) {
			// The highest bit marks the end of the audio.
			if blocks[0] & 0x80 != 0 {
				break;
			}
			let first = samples.len();
			samples.resize(first + BLOCK_FRAMES * channels, 0.0);
			for (channel, block) in blocks.as_chunks::<BLOCK_BYTES>().0.iter().enumerate() {
				let out = samples[first + channel..].iter_mut().step_by(channels);
				decode_block(block, self.weights, &mut self.history[channel], out);
			}
		}
		let frames = left.min((samples.len() / channels) as u64);
		samples.truncate(frames as usize * channels);
		self.position += frames;
		Ok((frames > 0).then(|| Block::new(start, channels, &samples)))
	}

	fn seek(&mut self, file: &mut MediaSourceStream<'_>, _: u64) -> Result<()> {
		// Every sample depends on the ones before it, so start again. These files are small and
		// quick to decode, so skipping up to the right place takes no noticeable time.
		if self.start > file.byte_len().unwrap_or(u64::MAX) {
			return decode_error("adx: the file is cut off");
		}
		file.seek(SeekFrom::Start(self.start))?;
		self.position = 0;
		self.history.fill([0; 2]);
		Ok(())
	}
}

/// The weights that go with a filter that leaves out what is below `cutoff` Hz.
fn weights(cutoff: f64, rate: f64) -> [i32; 2] {
	use std::f64::consts::{SQRT_2, TAU};
	let a = SQRT_2 - (TAU * cutoff / rate).cos();
	let b = SQRT_2 - 1.0;
	let c = (a - ((a + b) * (a - b)).sqrt()) / b;
	[c * 2.0, -c * c].map(|weight| (weight * 4096.0).round() as i32)
}

fn decode_block<'a>(
	block: &[u8; BLOCK_BYTES],
	weights: [i32; 2],
	history: &mut [i32; 2],
	mut out: impl Iterator<Item = &'a mut f32>,
) {
	let scale = i32::from(u16::from_be_bytes([block[0], block[1]]));
	for &byte in &block[2..] {
		for four_bits in [byte >> 4, byte & 0xF] {
			// The highest of the four bits is the sign.
			let correction = i32::from((four_bits << 4) as i8 >> 4) * scale;
			let guess = weights[0] * history[0] + weights[1] * history[1];
			let sample = (guess >> 12) + correction;
			let sample = sample.clamp(i16::MIN.into(), i16::MAX.into());
			*history = [sample, history[0]];
			if let Some(out) = out.next() {
				*out = to_f32(sample, full_scale(16));
			}
		}
	}
}
