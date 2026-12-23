//! Codec registry: symphonia's built-in decoders plus our own additions.

pub(crate) mod opus;

use std::sync::OnceLock;

use symphonia::core::codecs::registry::CodecRegistry;

use crate::formats::samples::ReadySamples;

/// The codec registry used by the engine.
pub fn registry() -> &'static CodecRegistry {
	static REGISTRY: OnceLock<CodecRegistry> = OnceLock::new();
	REGISTRY.get_or_init(|| {
		let mut registry = CodecRegistry::new();
		symphonia::default::register_enabled_codecs(&mut registry);
		registry.register_audio_decoder::<opus::OpusDecoder>();
		registry.register_audio_decoder::<ReadySamples>();
		registry
	})
}
