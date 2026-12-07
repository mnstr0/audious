//! Opus decoder backed by libopus, plugged into symphonia's codec registry.
//!
//! Symphonia demuxes Ogg Opus (and Opus in MKV/WebM) itself but has no Opus decoder. This
//! wraps the system libopus so those packets decode like any other codec.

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
struct LibOpus(std::ptr::NonNull<opusic_sys::OpusDecoder>);

// SAFETY: a libopus decoder has no thread affinity; we only access it through `&mut self`.
unsafe impl Send for LibOpus {}
unsafe impl Sync for LibOpus {}

impl LibOpus {
	fn new(channels: usize) -> Option<Self> {
		let mut err = 0;
		// SAFETY: valid rate/channel arguments; `err` is a valid out-pointer.
		let ptr =
			unsafe { opusic_sys::opus_decoder_create(RATE as i32, channels as i32, &mut err) };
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
			opusic_sys::opus_decode_float(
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
			opusic_sys::opus_decoder_ctl(self.0.as_ptr(), opusic_sys::OPUS_SET_GAIN_REQUEST, q8_db)
		};
	}

	fn reset(&mut self) {
		// SAFETY: OPUS_RESET_STATE takes no arguments.
		unsafe { opusic_sys::opus_decoder_ctl(self.0.as_ptr(), opusic_sys::OPUS_RESET_STATE) };
	}
}

impl Drop for LibOpus {
	fn drop(&mut self) {
		// SAFETY: the pointer came from opus_decoder_create and is destroyed exactly once.
		unsafe { opusic_sys::opus_decoder_destroy(self.0.as_ptr()) };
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
		if !(1..=2).contains(&n) {
			return unsupported_error("opus: only mono/stereo streams are supported");
		}
		let mut inner =
			LibOpus::new(n).ok_or(Error::Unsupported("opus: failed to create decoder"))?;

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
	fn rejects_what_is_not_a_header() {
		assert_eq!(OpusHead::parse(&header()[..17]), None, "too short");
		let mut wrong = header();
		wrong[0] = b'X';
		assert_eq!(OpusHead::parse(&wrong), None, "wrong magic");
	}
}
