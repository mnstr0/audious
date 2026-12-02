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

		// OpusHead output gain (Q7.8 dB, little-endian i16 at byte 16) must be applied by the player.
		if let Some(head) = params.extra_data.as_deref()
			&& head.len() >= 18
			&& head.starts_with(b"OpusHead")
		{
			let gain = i16::from_le_bytes([head[16], head[17]]);
			if gain != 0 {
				inner.set_gain(i32::from(gain));
			}
		}

		let mut params = params.clone();
		params.sample_rate = Some(RATE);
		Ok(Self {
			inner,
			params,
			channels: n,
			gapless: opts.gapless,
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
		if self.gapless {
			self.buf.trim(
				packet.trim_start.get() as usize,
				packet.trim_end.get() as usize,
			);
		}
		Ok(())
	}
}

impl AudioDecoder for OpusDecoder {
	fn reset(&mut self) {
		self.inner.reset();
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
