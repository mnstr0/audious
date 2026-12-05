//! Decode tests against files produced by `scripts/gen-test-audio.sh`.
//! Tests are skipped (with a note) when `test-audio/` hasn't been generated.

use std::path::PathBuf;

use audios_core::Decoder;

const DURATION_SECS: f64 = 5.0;

fn test_file(name: &str) -> Option<PathBuf> {
	let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("../../test-audio")
		.join(name);
	if path.exists() {
		Some(path)
	} else {
		eprintln!(
			"skipping: {} missing (run scripts/gen-test-audio.sh)",
			path.display()
		);
		None
	}
}

/// Decode a whole file, returning (rate, channels, bits, interleaved samples).
fn decode_all(name: &str) -> Option<(u32, u16, Option<u32>, Vec<f32>)> {
	let path = test_file(name)?;
	let mut dec = Decoder::open(&path).unwrap_or_else(|e| panic!("{name}: open failed: {e}"));
	let spec = dec.info().spec;
	let mut samples = Vec::new();
	while let Some(chunk) = dec.next_chunk().unwrap_or_else(|e| panic!("{name}: {e}")) {
		samples.extend_from_slice(chunk.samples);
	}
	Some((
		spec.sample_rate,
		spec.channels,
		spec.bits_per_sample,
		samples,
	))
}

#[test]
fn every_format_decodes_with_expected_spec_and_length() {
	// (file, rate, channels, bits, lossy)
	let cases: &[(&str, u32, u16, Option<u32>, bool)] = &[
		("wav_16_44k.wav", 44_100, 2, Some(16), false),
		("wav_24_96k.wav", 96_000, 2, Some(24), false),
		("wav_24_192k.wav", 192_000, 2, Some(24), false),
		("wav_f32_192k.wav", 192_000, 2, Some(32), false),
		("flac_16_44k.flac", 44_100, 2, Some(16), false),
		("flac_24_96k.flac", 96_000, 2, Some(24), false),
		("flac_24_192k.flac", 192_000, 2, Some(24), false),
		("flac_mono_44k.flac", 44_100, 1, Some(24), false),
		("aiff_24_192k.aiff", 192_000, 2, Some(24), false),
		("alac_24_96k.m4a", 96_000, 2, None, false),
		("alac_24_192k.m4a", 192_000, 2, None, false),
		("mkv_24_96k.mka", 96_000, 2, Some(24), false),
		("caf_16_48k.caf", 48_000, 2, Some(16), false),
		("mp3_320_44k.mp3", 44_100, 2, None, true),
		("vorbis_48k.ogg", 48_000, 2, None, true),
		("opus_48k.opus", 48_000, 2, None, true),
		("aac_44k.m4a", 44_100, 2, None, true),
		("aac_adts_44k.aac", 44_100, 2, None, true),
	];
	for &(name, rate, channels, bits, lossy) in cases {
		let Some((r, ch, b, samples)) = decode_all(name) else {
			continue;
		};
		assert_eq!((r, ch), (rate, channels), "{name}: spec");
		if bits.is_some() {
			assert_eq!(b, bits, "{name}: bit depth");
		}
		let frames = samples.len() / ch as usize;
		let expected = (DURATION_SECS * rate as f64) as usize;
		// Lossless must be sample-exact; lossy codecs without full gapless info may be off by
		// up to a couple of codec frames.
		let tolerance = if lossy { 4096 } else { 0 };
		assert!(
			frames.abs_diff(expected) <= tolerance,
			"{name}: {frames} frames, expected {expected}"
		);
		let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
		assert!(
			(0.2..=0.3).contains(&peak),
			"{name}: peak {peak} (expected ~0.25)"
		);
	}
}

/// The bit-perfect label relies on telling lossless codecs from lossy ones. Bit depth can't be
/// used for that: ALAC is lossless but doesn't report one.
#[test]
fn lossless_flag_matches_codec() {
	let cases = [
		("wav_16_44k.wav", true),
		("wav_f32_192k.wav", true),
		("flac_24_96k.flac", true),
		("aiff_24_192k.aiff", true),
		("alac_24_96k.m4a", true),
		("mkv_24_96k.mka", true),
		("caf_16_48k.caf", true),
		("mp3_320_44k.mp3", false),
		("vorbis_48k.ogg", false),
		("opus_48k.opus", false),
		("aac_44k.m4a", false),
		("aac_adts_44k.aac", false),
	];
	for (name, lossless) in cases {
		let Some(path) = test_file(name) else {
			continue;
		};
		let dec = Decoder::open(&path).unwrap_or_else(|e| panic!("{name}: open failed: {e}"));
		assert_eq!(dec.info().lossless, lossless, "{name}: lossless flag");
	}
}

/// The same 24-bit/192 kHz signal stored as WAV, FLAC and AIFF must decode to identical samples.
#[test]
fn hires_lossless_formats_are_bit_identical() {
	let Some((_, _, _, wav)) = decode_all("wav_24_192k.wav") else {
		return;
	};
	for other in ["flac_24_192k.flac", "aiff_24_192k.aiff"] {
		let Some((_, _, _, samples)) = decode_all(other) else {
			continue;
		};
		assert_eq!(samples.len(), wav.len(), "{other}: length");
		let mismatches = samples
			.iter()
			.zip(&wav)
			.filter(|(a, b)| a.to_bits() != b.to_bits())
			.count();
		assert_eq!(
			mismatches, 0,
			"{other}: differs from WAV in {mismatches} samples"
		);
	}
}

/// Seeking must be sample-accurate: the audio after a seek equals the same span of a full decode.
#[test]
fn seek_is_sample_accurate() {
	for name in ["flac_24_192k.flac", "wav_24_96k.wav", "alac_24_96k.m4a"] {
		let Some((rate, ch, _, full)) = decode_all(name) else {
			continue;
		};
		let mut dec = Decoder::open(test_file(name).unwrap()).unwrap();
		let target = std::time::Duration::from_millis(2_345);
		dec.seek(target).unwrap();
		let chunk = dec.next_chunk().unwrap().expect("audio after seek");
		let start = (target.as_secs_f64() * rate as f64).round() as usize * ch as usize;
		let n = chunk.samples.len().min(256);
		assert_eq!(
			chunk.samples[..n],
			full[start..start + n],
			"{name}: audio after seek"
		);
	}
}

#[test]
fn seek_lands_near_target() {
	let Some(path) = test_file("flac_24_192k.flac") else {
		return;
	};
	let mut dec = Decoder::open(&path).unwrap();
	let target = std::time::Duration::from_secs_f64(2.5);
	let actual = dec.seek(target).unwrap();
	assert!(
		actual.abs_diff(target).as_secs_f64() < 0.1,
		"seeked to {actual:?}"
	);
	let chunk = dec.next_chunk().unwrap().expect("audio after seek");
	let pos = chunk.position.expect("position");
	assert!(
		pos.abs_diff(target).as_secs_f64() < 0.1,
		"first chunk at {pos:?}"
	);
}

/// Seeking to the very end of a track (where the seek bar's far right lands) or past it must
/// not fail: it used to give "unexpected end of file" and skip to the next track.
#[test]
fn seek_to_the_end_or_past_it_succeeds() {
	let names = [
		"flac_16_44k.flac",
		"flac_24_96k.flac",
		"alac_24_96k.m4a",
		"vorbis_48k.ogg",
		"mp3_320_44k.mp3",
		"wav_16_44k.wav",
	];
	for name in names {
		let Some(path) = test_file(name) else {
			continue;
		};
		let mut dec = Decoder::open(&path).unwrap_or_else(|e| panic!("{name}: open failed: {e}"));
		let end = dec.info().duration.expect("test files have a known length");
		for target in [end, end + std::time::Duration::from_secs(10)] {
			dec.seek(target)
				.unwrap_or_else(|e| panic!("{name}: seek to {target:?} failed: {e}"));
			dec.next_chunk()
				.unwrap_or_else(|e| panic!("{name}: decode after seek to {target:?} failed: {e}"));
		}
	}
}
