//! Sun and NeXT audio (`.au`, `.snd`): a short header and then plain samples, which symphonia's
//! own decoder understands.

use std::io::{Seek, SeekFrom};

use symphonia::core::codecs::audio::well_known::*;
use symphonia::core::common::FourCc;
use symphonia::core::errors::{Result, decode_error, unsupported_error};
use symphonia::core::formats::probe::{ProbeDataMatchSpec, ProbeFormatData};
use symphonia::core::formats::{FormatId, FormatInfo};
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadBytes};

use super::{Block, Layout, Source, channels, read_up_to, sample_rate};

/// The size the header gives when the program that wrote it didn't know.
const UNKNOWN_SIZE: u32 = u32::MAX;
/// How many samples per channel to read at a time.
const BLOCK_FRAMES: u64 = 2048;

pub(super) struct Au {
	/// Where the samples are in the file.
	start: u64,
	end: u64,
	bytes_per_frame: u64,
}

impl Source for Au {
	const PROBE_DATA: &'static [ProbeFormatData] = &[ProbeFormatData {
		spec: ProbeDataMatchSpec {
			extensions: &["au", "snd"],
			mime_types: &["audio/basic"],
			markers: &[b".snd"],
		},
		info: FormatInfo {
			format: FormatId::new(FourCc::new(*b".snd")),
			short_name: "au",
			long_name: "Sun/NeXT AU",
		},
	}];

	fn matches(file: &mut dyn ReadBytes) -> Result<bool> {
		file.ignore_bytes(4)?;
		Ok(file.read_be_u32()? >= 24)
	}

	fn open(file: &mut MediaSourceStream<'_>) -> Result<(Self, Layout)> {
		let file_start = file.pos();
		file.ignore_bytes(4)?;
		let header_len = file.read_be_u32()?;
		let size = file.read_be_u32()?;
		let (codec, bits_per_sample) = match file.read_be_u32()? {
			1 => (CODEC_ID_PCM_MULAW, 8),
			2 => (CODEC_ID_PCM_S8, 8),
			3 => (CODEC_ID_PCM_S16BE, 16),
			4 => (CODEC_ID_PCM_S24BE, 24),
			5 => (CODEC_ID_PCM_S32BE, 32),
			6 => (CODEC_ID_PCM_F32BE, 32),
			7 => (CODEC_ID_PCM_F64BE, 64),
			27 => (CODEC_ID_PCM_ALAW, 8),
			_ => return unsupported_error("au: unknown kind of samples"),
		};
		let sample_rate = sample_rate(file.read_be_u32()?)?;
		let channels = channels(file.read_be_u32()? as usize)?;
		let bytes_per_frame = channels.count() as u64 * u64::from(bits_per_sample / 8);

		let start = file_start + u64::from(header_len);
		let file_end = file.byte_len().unwrap_or(u64::MAX);
		let end = if size == UNKNOWN_SIZE {
			file_end
		} else {
			file_end.min(start + u64::from(size))
		};
		if end < start {
			return decode_error("au: the file is cut off");
		}
		file.seek(SeekFrom::Start(start))?;

		let layout = Layout {
			codec,
			sample_rate,
			channels,
			// Mu-law and A-law hold 16-bit sound squeezed into 8 bits.
			bits_per_sample: match codec {
				CODEC_ID_PCM_MULAW | CODEC_ID_PCM_ALAW => 16,
				_ => bits_per_sample,
			},
			frames: (end != u64::MAX).then(|| (end - start) / bytes_per_frame),
			max_block_frames: BLOCK_FRAMES as usize,
		};
		let this = Self {
			start,
			end,
			bytes_per_frame,
		};
		Ok((this, layout))
	}

	fn next_block(&mut self, file: &mut MediaSourceStream<'_>) -> Result<Option<Block>> {
		let position = file.pos();
		let wanted = (BLOCK_FRAMES * self.bytes_per_frame).min(self.end.saturating_sub(position));
		let mut data = read_up_to(file, wanted)?;
		let frames = data.len() as u64 / self.bytes_per_frame;
		// Leave out half a frame at the end of a file that was cut off.
		data.truncate((frames * self.bytes_per_frame) as usize);
		Ok((frames > 0).then(|| Block {
			start: (position - self.start) / self.bytes_per_frame,
			frames,
			data,
		}))
	}

	fn seek(&mut self, file: &mut MediaSourceStream<'_>, frame: u64) -> Result<()> {
		file.seek(SeekFrom::Start(self.start + frame * self.bytes_per_frame))?;
		Ok(())
	}
}
