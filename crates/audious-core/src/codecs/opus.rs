//! Opus decoder backed by libopus, plugged into symphonia's codec registry.
//!
//! Symphonia demuxes Ogg Opus (and Opus in MKV/WebM) itself but has no Opus decoder. This
//! wraps the system libopus so those packets decode like any other codec. Surround sound is a
//! few mono and stereo Opus streams side by side in each packet; libopus's "multistream" decoder
//! takes those apart, and plain mono and stereo (a single stream) as well.

use symphonia::core::audio::{
	AsGenericAudioBufferRef, AudioBuffer, AudioMut, AudioSpec, GenericAudioBufferRef,
};
use symphonia::core::codecs::CodecInfo;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{
	AudioCodecParameters, AudioDecoder, AudioDecoderOptions, FinalizeResult,
};
use symphonia::core::codecs::registry::{RegisterableAudioDecoder, SupportedAudioCodec};
use symphonia::core::errors::{Error, Result, decode_error, unsupported_error};
use symphonia::core::packet::PacketRef;

/// Opus always decodes at 48 kHz.
const RATE: u32 = 48_000;
/// Longest Opus packet: 120 ms at 48 kHz.
const MAX_FRAMES: usize = 5760;

/// Minimal safe wrapper over a libopus decoder handle.
struct LibOpus(std::ptr::NonNull<opusic_sys::OpusMSDecoder>);

// SAFETY: a libopus decoder has no thread affinity; we only access it through `&mut self`.
unsafe impl Send for LibOpus {}
unsafe impl Sync for LibOpus {}

impl LibOpus {
	fn new(layout: &Layout) -> Option<Self> {
		let mut err = 0;
		// SAFETY: `mapping` has an entry for each of the channels passed, and libopus copies it
		// and turns down numbers that make no sense; `err` is a valid out-pointer.
		let ptr = unsafe {
			opusic_sys::opus_multistream_decoder_create(
				RATE as i32,
				layout.mapping.len() as i32,
				i32::from(layout.streams),
				i32::from(layout.coupled),
				layout.mapping.as_ptr(),
				&mut err,
			)
		};
		if err != opusic_sys::OPUS_OK {
			return None;
		}
		std::ptr::NonNull::new(ptr).map(LibOpus)
	}

	/// Decode one packet into interleaved `out`. Returns frames per channel.
	fn decode_float(&mut self, packet: &[u8], out: &mut [f32], channels: usize) -> Option<usize> {
		let max_frames = (out.len() / channels) as i32;
		// SAFETY: `packet` and `out` are valid for the lengths passed; `out` holds
		// `max_frames * channels` samples.
		let n = unsafe {
			opusic_sys::opus_multistream_decode_float(
				self.0.as_ptr(),
				packet.as_ptr(),
				packet.len() as i32,
				out.as_mut_ptr(),
				max_frames,
				0,
			)
		};
		(n >= 0).then_some(n as usize)
	}

	fn set_gain(&mut self, q8_db: i32) {
		// SAFETY: OPUS_SET_GAIN takes one opus_int32 argument.
		unsafe {
			opusic_sys::opus_multistream_decoder_ctl(
				self.0.as_ptr(),
				opusic_sys::OPUS_SET_GAIN_REQUEST,
				q8_db,
			)
		};
	}

	fn reset(&mut self) {
		// SAFETY: OPUS_RESET_STATE takes no arguments.
		unsafe {
			opusic_sys::opus_multistream_decoder_ctl(self.0.as_ptr(), opusic_sys::OPUS_RESET_STATE)
		};
	}
}

impl Drop for LibOpus {
	fn drop(&mut self) {
		// SAFETY: the pointer came from opus_multistream_decoder_create and is destroyed exactly
		// once.
		unsafe { opusic_sys::opus_multistream_decoder_destroy(self.0.as_ptr()) };
	}
}

pub struct OpusDecoder {
	inner: LibOpus,
	params: AudioCodecParameters,
	channels: usize,
	gapless: bool,
	/// Frames libopus produces at the very start of the stream that aren't part of the audio
	/// (the "pre-skip" from the OpusHead header, usually 312 = 6.5 ms). RFC 7845 says a player
	/// must throw them away; otherwise every Opus track starts 6.5 ms late, which leaves a gap
	/// in gapless albums.
	pre_skip: usize,
	/// Pre-skip frames still to drop from the next packets.
	pre_skip_left: usize,
	/// True until the first packet after opening or a seek has been decoded. That packet tells
	/// whether we are at the start of the stream, where the pre-skip applies.
	at_new_position: bool,
	buf: AudioBuffer<f32>,
	interleaved: Vec<f32>,
}

impl OpusDecoder {
	pub fn try_new(params: &AudioCodecParameters, opts: &AudioDecoderOptions) -> Result<Self> {
		if params.codec != CODEC_ID_OPUS {
			return unsupported_error("opus: invalid codec");
		}
		let channels = params
			.channels
			.clone()
			.ok_or(Error::Unsupported("opus: unknown channels"))?;
		let n = channels.count();
		let layout = Layout::new(n, params.extra_data.as_deref().unwrap_or_default())
			.ok_or(Error::Unsupported("opus: unknown surround layout"))?;
		let mut inner =
			LibOpus::new(&layout).ok_or(Error::Unsupported("opus: failed to create decoder"))?;

		let head = params
			.extra_data
			.as_deref()
			.and_then(OpusHead::parse)
			.unwrap_or_default();
		// The output gain must be applied by the player.
		if head.output_gain != 0 {
			inner.set_gain(i32::from(head.output_gain));
		}

		let mut params = params.clone();
		params.sample_rate = Some(RATE);
		Ok(Self {
			inner,
			params,
			channels: n,
			gapless: opts.gapless,
			pre_skip: head.pre_skip,
			pre_skip_left: 0,
			at_new_position: true,
			buf: AudioBuffer::new(AudioSpec::new(RATE, channels), MAX_FRAMES),
			interleaved: vec![0.0; MAX_FRAMES * n],
		})
	}

	fn decode_inner(&mut self, packet: &PacketRef<'_>) -> Result<()> {
		let frames = self
			.inner
			.decode_float(packet.data, &mut self.interleaved, self.channels)
			.map_or_else(|| decode_error("opus: invalid packet"), Ok)?;

		self.buf.clear();
		self.buf.render_uninit(Some(frames));
		for ch in 0..self.channels {
			let plane = self.buf.plane_mut(ch).expect("channel exists");
			for (i, s) in plane.iter_mut().enumerate() {
				*s = self.interleaved[i * self.channels + ch];
			}
		}
		if self.at_new_position {
			// The pre-skip belongs to the start of the stream only. After a seek into the middle
			// there is nothing to drop; after a seek back to the start there is again.
			self.at_new_position = false;
			self.pre_skip_left = if packet.pts.get() <= 0 {
				self.pre_skip
			} else {
				0
			};
		}
		// It can be longer than one packet (packets can be as short as 2.5 ms).
		let skip = self.pre_skip_left.min(frames);
		self.pre_skip_left -= skip;

		let (mut start, mut end) = (skip, 0);
		if self.gapless {
			start += packet.trim_start.get() as usize;
			end = packet.trim_end.get() as usize;
		}
		self.buf.trim(start, end);
		Ok(())
	}
}

/// How the channels are spread over the Opus streams inside a packet.
#[derive(Debug, PartialEq, Eq)]
struct Layout {
	/// How many streams a packet holds.
	streams: u8,
	/// How many of those are stereo. They come first.
	coupled: u8,
	/// For each channel we want out, in order, the decoded channel it is.
	mapping: Vec<u8>,
}

impl Layout {
	/// The layout for `channels` channels, given the OpusHead header `head`. Mono and stereo are
	/// always one stream unless the header says otherwise. `None` if it doesn't add up.
	fn new(channels: usize, head: &[u8]) -> Option<Self> {
		let family = head.get(18).copied().unwrap_or(0);
		if family == 0 {
			return match channels {
				1 | 2 => Some(Self {
					streams: 1,
					coupled: channels as u8 - 1,
					mapping: (0..channels as u8).collect(),
				}),
				_ => None,
			};
		}
		// Opus stores surround in Vorbis's order (front left, centre, front right, ...). The rest
		// of the program uses the WAV order (front left, front right, centre, ...).
		let order: &[usize] = match channels {
			1 => &[0],
			2 => &[0, 1],
			3 => &[0, 2, 1],
			4 => &[0, 1, 2, 3],
			5 => &[0, 2, 1, 3, 4],
			6 => &[0, 2, 1, 5, 3, 4],
			7 => &[0, 2, 1, 6, 5, 3, 4],
			8 => &[0, 2, 1, 7, 5, 6, 3, 4],
			_ => return None,
		};
		// Family 1 is surround. The others are for channels that aren't speakers.
		let mapping = head.get(21..21 + channels).filter(|_| family == 1)?;
		Some(Self {
			streams: head[19],
			coupled: head[20],
			mapping: order.iter().map(|&channel| mapping[channel]).collect(),
		})
	}
}

/// Make the header in `params` say there is no pre-skip, for a caller that drops it itself.
pub(crate) fn clear_pre_skip(params: &mut AudioCodecParameters) {
	if let Some(head) = params.extra_data.as_deref_mut()
		&& let Some(pre_skip) = head.get_mut(10..12)
	{
		pre_skip.fill(0);
	}
}

/// The parts of the OpusHead header (RFC 7845, section 5.1) the decoder needs.
#[derive(Debug, Default, PartialEq, Eq)]
struct OpusHead {
	/// Frames to drop from the start of the stream.
	pre_skip: usize,
	/// Gain to apply, in Q7.8 dB (1/256 dB steps).
	output_gain: i16,
}

impl OpusHead {
	/// Read the header, or `None` if `bytes` isn't one. Layout: `OpusHead` (8 bytes), version,
	/// channel count, pre-skip (little-endian u16 at byte 10), input rate (u32 at 12), output
	/// gain (little-endian i16 at byte 16).
	fn parse(bytes: &[u8]) -> Option<Self> {
		if bytes.len() < 18 || !bytes.starts_with(b"OpusHead") {
			return None;
		}
		Some(Self {
			pre_skip: usize::from(u16::from_le_bytes([bytes[10], bytes[11]])),
			output_gain: i16::from_le_bytes([bytes[16], bytes[17]]),
		})
	}
}

impl AudioDecoder for OpusDecoder {
	fn reset(&mut self) {
		self.inner.reset();
		self.at_new_position = true;
	}

	fn codec_info(&self) -> &CodecInfo {
		&Self::supported_codecs()[0].info
	}

	fn codec_params(&self) -> &AudioCodecParameters {
		&self.params
	}

	fn decode_ref(&mut self, packet: &PacketRef<'_>) -> Result<GenericAudioBufferRef<'_>> {
		if let Err(e) = self.decode_inner(packet) {
			self.buf.clear();
			return Err(e);
		}
		Ok(self.buf.as_generic_audio_buffer_ref())
	}

	fn finalize(&mut self) -> FinalizeResult {
		Default::default()
	}

	fn last_decoded(&self) -> GenericAudioBufferRef<'_> {
		self.buf.as_generic_audio_buffer_ref()
	}
}

impl RegisterableAudioDecoder for OpusDecoder {
	fn try_registry_new(
		params: &AudioCodecParameters,
		opts: &AudioDecoderOptions,
	) -> Result<Box<dyn AudioDecoder>> {
		Ok(Box::new(OpusDecoder::try_new(params, opts)?))
	}

	fn supported_codecs() -> &'static [SupportedAudioCodec] {
		// Spelled out because symphonia's `support_audio_codec!` macro assumes a direct
		// `symphonia_core` dependency.
		const CODECS: &[SupportedAudioCodec] = &[SupportedAudioCodec {
			id: CODEC_ID_OPUS,
			info: CodecInfo {
				short_name: "opus",
				long_name: "Opus (libopus)",
				profiles: &[],
			},
		}];
		CODECS
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The header ffmpeg writes: pre-skip 312, output gain -1.5 dB (-384 in Q7.8).
	fn header() -> Vec<u8> {
		let mut head = b"OpusHead".to_vec();
		head.extend_from_slice(&[1, 2]); // version, channels
		head.extend_from_slice(&312u16.to_le_bytes());
		head.extend_from_slice(&48_000u32.to_le_bytes());
		head.extend_from_slice(&(-384i16).to_le_bytes());
		head.push(0); // channel mapping family
		head
	}

	#[test]
	fn reads_pre_skip_and_gain_from_the_header() {
		assert_eq!(
			OpusHead::parse(&header()),
			Some(OpusHead {
				pre_skip: 312,
				output_gain: -384
			})
		);
	}

	#[test]
	fn the_pre_skip_can_be_cleared() {
		let mut params = AudioCodecParameters::new();
		params.with_extra_data(header().into());
		clear_pre_skip(&mut params);
		let head = params.extra_data.as_deref().and_then(OpusHead::parse);
		let head = head.expect("still a header");
		assert_eq!((head.pre_skip, head.output_gain), (0, -384));
	}

	#[test]
	fn surround_comes_out_in_wav_order() {
		// The usual 5.1 header: streams (left, right), (rear left, rear right), centre, LFE.
		let mut head = header();
		head[9] = 6;
		head[18] = 1;
		head.extend([4, 2, 0, 4, 1, 2, 3, 5]);
		let layout = Layout::new(6, &head).expect("valid");
		assert_eq!((layout.streams, layout.coupled), (4, 2));
		assert_eq!(layout.mapping, [0, 1, 4, 5, 2, 3], "FL FR C LFE RL RR");

		assert_eq!(Layout::new(6, &head[..26]), None, "cut short");
		assert_eq!(Layout::new(6, &header()), None, "a stereo header");
	}

	#[test]
	fn stereo_needs_no_layout_in_the_header() {
		let expected = Layout {
			streams: 1,
			coupled: 1,
			mapping: vec![0, 1],
		};
		assert_eq!(Layout::new(2, &header()), Some(expected));
		assert_eq!(Layout::new(1, &[]).expect("mono").coupled, 0);
	}

	#[test]
	fn rejects_what_is_not_a_header() {
		assert_eq!(OpusHead::parse(&header()[..17]), None, "too short");
		let mut wrong = header();
		wrong[0] = b'X';
		assert_eq!(OpusHead::parse(&wrong), None, "wrong magic");
	}
}
