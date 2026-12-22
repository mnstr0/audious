//! The "decoder" for formats that are decoded while reading the file: it passes the samples on.

use symphonia::core::audio::{
	AsGenericAudioBufferRef, Audio, AudioBuffer, AudioMut, AudioSpec, GenericAudioBufferRef,
};
use symphonia::core::codecs::CodecInfo;
use symphonia::core::codecs::audio::well_known::{
	CODEC_ID_MONKEYS_AUDIO, CODEC_ID_TTA, CODEC_ID_WAVPACK,
};
use symphonia::core::codecs::audio::{
	AudioCodecId, AudioCodecParameters, AudioDecoder, AudioDecoderOptions, FinalizeResult,
};
use symphonia::core::codecs::registry::{RegisterableAudioDecoder, SupportedAudioCodec};
use symphonia::core::common::FourCc;
use symphonia::core::errors::{Error, Result};
use symphonia::core::packet::PacketRef;

// Symphonia has no numbers for these.
/// Shorten.
pub(crate) const CODEC_ID_SHORTEN: AudioCodecId = AudioCodecId::new(FourCc::new(*b"shrt"));
/// WavPack in its lossy ("hybrid") mode.
pub(crate) const CODEC_ID_WAVPACK_LOSSY: AudioCodecId = AudioCodecId::new(FourCc::new(*b"wvhy"));
/// CRI ADX.
pub(crate) const CODEC_ID_ADX: AudioCodecId = AudioCodecId::new(FourCc::new(*b"adx "));

const fn codec(
	id: AudioCodecId,
	short_name: &'static str,
	long_name: &'static str,
) -> SupportedAudioCodec {
	SupportedAudioCodec {
		id,
		info: CodecInfo {
			short_name,
			long_name,
			profiles: &[],
		},
	}
}

const CODECS: &[SupportedAudioCodec] = &[
	codec(CODEC_ID_WAVPACK, "wavpack", "WavPack"),
	codec(CODEC_ID_WAVPACK_LOSSY, "wavpack_lossy", "WavPack (lossy)"),
	codec(CODEC_ID_MONKEYS_AUDIO, "ape", "Monkey's Audio"),
	codec(CODEC_ID_TTA, "tta", "True Audio"),
	codec(CODEC_ID_SHORTEN, "shorten", "Shorten"),
	codec(CODEC_ID_ADX, "adx", "CRI ADX"),
];

/// Hands on samples that are ready to play: interleaved little-endian `f32`.
pub(crate) struct ReadySamples {
	params: AudioCodecParameters,
	info: &'static CodecInfo,
	buf: AudioBuffer<f32>,
}

impl AudioDecoder for ReadySamples {
	fn reset(&mut self) {}

	fn codec_info(&self) -> &CodecInfo {
		self.info
	}

	fn codec_params(&self) -> &AudioCodecParameters {
		&self.params
	}

	fn decode_ref(&mut self, packet: &PacketRef<'_>) -> Result<GenericAudioBufferRef<'_>> {
		let channels = self.buf.spec().channels().count();
		let (samples, _) = packet.data.as_chunks::<4>();
		let frames = samples.len() / channels;
		self.buf.clear();
		self.buf.grow_capacity(frames);
		self.buf.render_silence(Some(frames));
		for channel in 0..channels {
			let plane = self.buf.plane_mut(channel).expect("channel exists");
			let samples = samples.iter().skip(channel).step_by(channels);
			for (out, bytes) in plane.iter_mut().zip(samples) {
				*out = f32::from_le_bytes(*bytes);
			}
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

impl RegisterableAudioDecoder for ReadySamples {
	fn try_registry_new(
		params: &AudioCodecParameters,
		_: &AudioDecoderOptions,
	) -> Result<Box<dyn AudioDecoder>> {
		let codec = CODECS.iter().find(|codec| codec.id == params.codec);
		let (Some(codec), Some(rate), Some(channels)) =
			(codec, params.sample_rate, params.channels.clone())
		else {
			return Err(Error::Unsupported("incomplete audio description"));
		};
		let frames = params.max_frames_per_packet.unwrap_or(0) as usize;
		Ok(Box::new(Self {
			params: params.clone(),
			info: &codec.info,
			buf: AudioBuffer::new(AudioSpec::new(rate, channels), frames),
		}))
	}

	fn supported_codecs() -> &'static [SupportedAudioCodec] {
		CODECS
	}
}
