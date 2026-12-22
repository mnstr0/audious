//! Decode tests against files produced by `scripts/gen-test-audio.sh`.
//! Tests are skipped (with a note) when `test-audio/` hasn't been generated.

mod common;
use common::test_file;

use std::time::Duration;

use audious_core::Decoder;

const DURATION_SECS: f64 = 5.0;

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
		("wavpack_16_44k.wv", 44_100, 2, Some(16), false),
		("wavpack_24_96k.wv", 96_000, 2, Some(24), false),
		("wavpack_f32_192k.wv", 192_000, 2, Some(32), false),
		("tta_16_44k.tta", 44_100, 2, Some(16), false),
		("tta_24_96k.tta", 96_000, 2, Some(24), false),
		("au_16_44k.au", 44_100, 2, Some(16), false),
		("au_24_96k.au", 96_000, 2, Some(24), false),
		("au_mulaw_44k.au", 44_100, 2, Some(16), true),
		("adx_44k.adx", 44_100, 2, Some(16), true),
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

/// Gapless playback needs lossy decoders to trim the encoder's start-up delay and end padding,
/// so a track decodes to exactly as many frames as went into the encoder. Otherwise a gapless
/// album gets a short silence (and a click) at every track change.
///
/// Not covered: raw ADTS AAC (`.aac`), which comes out 1708 frames long because the format has
/// nowhere to store the encoder delay and padding. AAC in MP4 has its own test below.
#[test]
fn lossy_formats_decode_to_the_exact_length() {
	for (name, rate) in [
		("mp3_320_44k.mp3", 44_100),
		("vorbis_48k.ogg", 48_000),
		("opus_48k.opus", 48_000),
	] {
		let Some((_, ch, _, samples)) = decode_all(name) else {
			continue;
		};
		let frames = samples.len() / ch as usize;
		let expected = (DURATION_SECS * rate as f64) as usize;
		assert_eq!(frames, expected, "{name}: decoded length");
	}
}

/// AAC in MP4/M4A: the edit list says how much encoder delay and padding to drop. symphonia
/// 0.6.1 ignores it, so this relies on our patched copies in `vendor/` (see vendor/README.md).
/// When moving to a symphonia release without those patches, this test shows whether upstream
/// now does it too: if it fails, keep the patches.
#[test]
fn aac_in_mp4_decodes_to_the_exact_length() {
	let Some((rate, ch, _, samples)) = decode_all("aac_44k.m4a") else {
		return;
	};
	let frames = samples.len() / ch as usize;
	assert_eq!(
		frames,
		(DURATION_SECS * rate as f64) as usize,
		"decoded length"
	);

	let path = test_file("aac_44k.m4a").expect("checked above");
	let dec = Decoder::open(&path).expect("open");
	assert_eq!(
		dec.info().duration,
		Some(std::time::Duration::from_secs_f64(DURATION_SECS)),
		"reported length leaves out the delay and padding"
	);
}

/// Some encoders (ffmpeg 6.1, for one) also mark the end padding by giving the last packet a
/// shorter length in the sample table (546 frames here), though an AAC packet always decodes
/// to 1024 frames. The padding must still be trimmed from the end of that last packet.
///
/// Uses a small committed file made with ffmpeg 6.1 (0.5 s of the same sweep as
/// `scripts/gen-test-audio.sh`), so it runs everywhere and doesn't depend on the local ffmpeg.
#[test]
fn aac_in_mp4_with_a_short_last_packet_decodes_to_the_exact_length() {
	let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("tests/fixtures/aac_short_last_packet.m4a");
	let mut dec = Decoder::open(&path).expect("open");
	let rate = dec.info().spec.sample_rate;
	let ch = dec.info().spec.channels as usize;
	let mut samples = Vec::new();
	while let Some(chunk) = dec.next_chunk().expect("decode") {
		samples.extend_from_slice(chunk.samples);
	}
	assert_eq!(
		samples.len() / ch,
		(0.5 * rate as f64) as usize,
		"decoded length"
	);
}

/// An MP4 atom: its length, its four-letter name, then its contents.
fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
	let mut atom = (body.len() as u32 + 8).to_be_bytes().to_vec();
	atom.extend_from_slice(name);
	atom.extend_from_slice(body);
	atom
}

/// Turn `m4a` into the kind of file older iTunes versions made: no edit list, and the encoder
/// delay and padding only in an `iTunSMPB` tag with the text `smpb`. The `moov` atom has to be
/// the last one, so that nothing the file points to moves.
fn with_itunes_gapless_tag(m4a: &[u8], smpb: &str) -> Vec<u8> {
	let mut file = m4a.to_vec();
	let find = |name: &[u8]| {
		let at = m4a.windows(4).position(|w| w == name);
		at.expect("atom not found")
	};
	// Readers skip a `free` atom, so renaming the edit list hides it.
	let edts = find(b"edts");
	file[edts..edts + 4].copy_from_slice(b"free");

	let mean = atom(b"mean", b"\0\0\0\0com.apple.iTunes");
	let name = atom(b"name", b"\0\0\0\0iTunSMPB");
	// Data type 1 is UTF-8 text; the next four bytes are the language.
	let data = atom(
		b"data",
		&[&[0, 0, 0, 1, 0, 0, 0, 0], smpb.as_bytes()].concat(),
	);
	let tags = atom(b"ilst", &atom(b"----", &[mean, name, data].concat()));
	let udta = atom(b"udta", &atom(b"meta", &[&[0; 4], &tags[..]].concat()));
	file.extend_from_slice(&udta);
	let moov = find(b"moov") - 4;
	let moov_len = (file.len() - moov) as u32;
	file[moov..moov + 4].copy_from_slice(&moov_len.to_be_bytes());
	file
}

/// Decode the MP4 file `bytes`.
fn decode_m4a(bytes: &[u8]) -> Vec<f32> {
	// Cargo's folder for files that tests make, inside `target/`.
	let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("itunes_gapless.m4a");
	std::fs::write(&path, bytes).expect("write");
	let mut dec = Decoder::open(&path).expect("open");
	decode_rest(&mut dec)
}

/// Older iTunes files give the encoder delay and padding only in an `iTunSMPB` tag. They must
/// play exactly like the same file with an edit list; a tag that makes no sense is ignored.
#[test]
fn aac_in_mp4_is_trimmed_by_the_itunes_tag() {
	let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("tests/fixtures/aac_short_last_packet.m4a");
	let original = std::fs::read(path).expect("read");
	let expected = decode_m4a(&original);

	// Hexadecimal: always 0, delay (1024), padding, length (22050), then fields we don't need.
	let good = " 00000000 00000400 000001DE 0000000000005622 00000000 00000000";
	let trimmed = decode_m4a(&with_itunes_gapless_tag(&original, good));
	assert_eq!(trimmed.len(), expected.len(), "decoded length");
	assert!(trimmed == expected, "same length but other samples");

	let too_long = " 00000000 00000400 000001DE 0000000000FFFFFF 00000000 00000000";
	for bad in [too_long, "", " 00000000 00000400", "not a number at all"] {
		let untrimmed = decode_m4a(&with_itunes_gapless_tag(&original, bad));
		assert!(untrimmed.len() > expected.len(), "tag '{bad}' was used");
	}
}

/// Open one of the small MP3s in `tests/fixtures`: 0.6 s of loud noise, then 2.4 s of a quiet
/// tone, 3 s in all. Made with `lame -m m -V5`, so the noise takes far more room than the tone.
fn open_mp3_fixture(name: &str) -> Decoder {
	let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("tests/fixtures")
		.join(name);
	Decoder::open(&path).expect("open")
}

/// Decode the rest of a mono file.
fn decode_rest(dec: &mut Decoder) -> Vec<f32> {
	let mut samples = Vec::new();
	while let Some(chunk) = dec.next_chunk().expect("decode") {
		samples.extend_from_slice(chunk.samples);
	}
	samples
}

/// The MP3s below have no usable length, so they must play to the very end, with only the
/// encoder's padding (under 0.1 s) on top.
#[track_caller]
fn assert_plays_all_3_seconds(samples: &[f32]) {
	let seconds = samples.len() as f64 / 44_100.0;
	assert!((3.0..3.1).contains(&seconds), "{seconds} s");
	// The tone is still there just before the end.
	let last = &samples[(2.8 * 44_100.0) as usize..][..4_410];
	let peak = last.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
	assert!(peak > 0.03, "only {peak} at the end");
}

/// Without a header the length is guessed from the first few frames, the loud ones here, so the
/// guess is far too short. The track used to be cut off there. (`lame -t`: no header.)
#[test]
fn an_mp3_without_a_header_is_not_cut_short() {
	let mut dec = open_mp3_fixture("mp3_vbr_no_header.mp3");
	let guess = dec.info().duration.expect("a guess").as_secs_f64();
	assert!(guess < 2.8, "the guess must be too short: {guess} s");
	assert_plays_all_3_seconds(&decode_rest(&mut dec));
}

/// Some encoders write a header that says there are zero frames. Nothing at all was heard.
#[test]
fn an_mp3_whose_header_says_zero_frames_plays_and_seeks() {
	let mut dec = open_mp3_fixture("mp3_zero_length_header.mp3");
	let length = dec.info().duration.expect("a guess").as_secs_f64();
	assert!(length > 0.5, "{length} s");
	let whole = decode_rest(&mut dec);
	assert_plays_all_3_seconds(&whole);

	let mut dec = open_mp3_fixture("mp3_zero_length_header.mp3");
	let reached = dec
		.seek(std::time::Duration::from_millis(400))
		.expect("seek");
	let from = (reached.as_secs_f64() * 44_100.0).round() as usize;
	let rest = decode_rest(&mut dec);
	assert_eq!(rest.len(), whole.len() - from);
	// The very first samples can differ a little: an MP3 frame leans on the ones before it.
	assert_eq!(rest[8_000..], whole[from + 8_000..]);
}

/// The samples of `tests/fixtures/flac_32_side_channel.flac`, interleaved, worked out by the same
/// sums that made the file: four blocks of 1024 frames, each with channels that resemble each
/// other in another way, so that the encoder picked each kind of stereo coding FLAC has.
fn side_channel_samples() -> Vec<i32> {
	const BLOCK: i64 = 1024;
	/// A triangle wave between -`peak` and `peak` that repeats every 200 frames.
	fn triangle(frame: i64, peak: i64) -> i64 {
		let at = frame % 200;
		-peak + 2 * peak * at.min(200 - at) / 100
	}
	let mut state = 0x9E37_79B9_u32;
	// Noise centred on zero, quieter the larger `shift` is.
	let mut noise = |shift: u32| {
		state ^= state << 13;
		state ^= state >> 17;
		state ^= state << 5;
		i64::from(state >> shift) - (1 << (31 - shift))
	};
	(0..4 * BLOCK)
		.flat_map(|frame| {
			let (small, large) = (noise(12), noise(4));
			let (left, right) = match frame / BLOCK {
				// Opposites, so their difference doesn't fit in 32 bits.
				0 => {
					let left = triangle(frame, 2_000_000_000);
					(left, -left)
				}
				1 => {
					let left = triangle(frame, 1_500_000_000) + small;
					(left, left.div_euclid(2) + large)
				}
				2 => {
					let right = triangle(frame, 1_500_000_000) + small;
					(right.div_euclid(2) + large, right)
				}
				_ => {
					let left = triangle(frame, 1_800_000_000) + small * 8;
					(left, left + (large >> 6))
				}
			};
			[left, right]
		})
		.map(|sample| i32::try_from(sample).expect("made to fit in 32 bits"))
		.collect()
}

/// 32-bit stereo FLAC used to come out as noise: the difference between the channels needs 33
/// bits, which the decoder cut off (see `vendor/README.md`).
#[test]
fn stereo_32_bit_flac_decodes_exactly() {
	let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("tests/fixtures/flac_32_side_channel.flac");
	let mut dec = Decoder::open(&path).expect("open");
	assert_eq!(dec.info().spec.bits_per_sample, Some(32));
	let mut samples = Vec::new();
	while let Some(chunk) = dec.next_chunk().expect("decode") {
		samples.extend_from_slice(chunk.samples);
	}
	let expected = side_channel_samples();
	assert_eq!(samples.len(), expected.len(), "decoded length");
	for (i, (&got, &want)) in samples.iter().zip(&expected).enumerate() {
		// Rounded to `f32`, which is what the player works in.
		let want = (f64::from(want) / 2f64.powi(31)) as f32;
		assert_eq!(got, want, "sample {i}");
	}
}

/// Seeking in a trimmed AAC file lands on the same audio as decoding straight through: the
/// encoder delay is accounted for in the seek too.
#[test]
fn aac_in_mp4_seeks_line_up_with_a_full_decode() {
	let Some((rate, ch, _, full)) = decode_all("aac_44k.m4a") else {
		return;
	};
	let path = test_file("aac_44k.m4a").expect("checked above");
	let ch = ch as usize;
	for target_secs in [0.0, 1.0, 2.5] {
		let mut dec = Decoder::open(&path).expect("open");
		let reached = dec
			.seek(std::time::Duration::from_secs_f64(target_secs))
			.expect("seek");
		let start = (reached.as_secs_f64() * rate as f64).round() as usize * ch;
		let mut after = Vec::new();
		while let Some(chunk) = dec.next_chunk().expect("decode") {
			after.extend_from_slice(chunk.samples);
		}
		assert_eq!(start + after.len(), full.len(), "{target_secs} s: length");
		// AAC decodes each frame with the one before it, so right after a seek the first frame
		// can't match exactly. Further in, it must be the same audio, not shifted.
		let skip = 2048 * ch;
		let largest = after[skip..]
			.iter()
			.zip(&full[start + skip..])
			.map(|(a, b)| (a - b).abs())
			.fold(0.0f32, f32::max);
		assert!(largest < 1e-3, "{target_secs} s: differs by {largest}");
	}
}

/// Opus drops its pre-skip at the start of the stream only: again after a seek back to the
/// start, but not after a seek into the middle.
#[test]
fn opus_pre_skip_is_dropped_again_after_seeking_to_the_start() {
	let Some((_, _, _, full)) = decode_all("opus_48k.opus") else {
		return;
	};
	let path = test_file("opus_48k.opus").expect("checked above");
	let mut dec = Decoder::open(&path).expect("open");
	// Play a little, then go back to the start.
	for _ in 0..10 {
		dec.next_chunk().expect("decode");
	}
	dec.seek(std::time::Duration::ZERO).expect("seek");
	let mut again = Vec::new();
	while let Some(chunk) = dec.next_chunk().expect("decode") {
		again.extend_from_slice(chunk.samples);
	}
	assert_eq!(
		again.len(),
		full.len(),
		"same length as a decode from the start"
	);
}

/// Surround Opus: every channel comes out, in the order the rest of the program expects. The
/// test file has the same tone in each, louder from one channel to the next.
#[test]
fn surround_opus_keeps_its_channels_in_order() {
	let Some((rate, channels, _, samples)) = decode_all("opus_5_1_48k.opus") else {
		return;
	};
	assert_eq!((rate, channels), (48_000, 6));
	assert_eq!(samples.len(), 5 * 48_000 * 6);
	for channel in 0..6 {
		let tone = samples.iter().skip(48_000 * 6 + channel).step_by(6);
		let peak = tone.take(48_000).fold(0.0f32, |peak, s| peak.max(s.abs()));
		let expected = 0.02 * (channel + 1) as f32;
		assert!(
			(peak - expected).abs() < 0.005,
			"channel {channel}: {peak}, expected {expected}"
		);
	}
}

/// Chained Ogg: recordings joined into one file play one after the other, with nothing lost or
/// added at the join, and count as one long track.
#[test]
fn chained_ogg_plays_every_recording() {
	for (chained, single) in [
		("chained_48k.opus", "opus_48k.opus"),
		("chained_vorbis_48k.ogg", "vorbis_48k.ogg"),
	] {
		let (Some(path), Some((_, _, _, once))) = (test_file(chained), decode_all(single)) else {
			continue;
		};
		// Both recordings in the file are of the same sound.
		let expected = [once.as_slice(), once.as_slice()].concat();
		let mut dec = Decoder::open(&path).expect("open");
		assert_eq!(dec.info().duration, Some(Duration::from_secs(10)));
		assert_eq!(dec.info().total_frames, Some(480_000), "{chained}");
		let mut played = 0;
		let mut samples = Vec::new();
		while let Some(chunk) = dec.next_chunk().expect("decode") {
			let at = chunk.position.expect("a position").as_secs_f64();
			let expected = f64::from(played) / 48_000.0;
			assert!(
				(at - expected).abs() < 1e-6,
				"{chained}: {at} at {expected}"
			);
			played += chunk.samples.len() as u32 / 2;
			samples.extend_from_slice(chunk.samples);
		}
		assert!(samples == expected, "{chained}: not the same samples");

		// Back and forth between the two, right at the join, and at the ends.
		for secs in [7.5, 2.0, 4.95, 5.0, 0.0, 4.9999, 5.0001, 9.8] {
			let target = Duration::from_secs_f64(secs);
			let reached = dec.seek(target).expect("seek").as_secs_f64();
			assert!((reached - secs).abs() < 1e-4, "{chained}: {reached}");
			let rest = decode_rest(&mut dec);
			let from = (reached * 48_000.0).round() as usize * 2;
			assert_eq!(rest.len(), expected.len() - from, "{chained}: {secs} s");
			// A decoder needs a moment to settle after a seek.
			let settled = 48_000 / 5;
			let furthest = rest
				.iter()
				.zip(&expected[from..])
				.skip(settled)
				.fold(0.0f32, |far, (a, b)| far.max((a - b).abs()));
			assert!(furthest < 0.01, "{chained}: {secs} s, {furthest} off");
		}
	}
}

/// The rest of the player can't change the channel count in the middle of a track, so a chain
/// ends before a recording with another one.
#[test]
fn chained_ogg_stops_before_another_format() {
	let Some((_, channels, _, samples)) = decode_all("chained_then_surround.opus") else {
		return;
	};
	assert_eq!((channels, samples.len()), (2, 10 * 48_000 * 2));
	let path = test_file("chained_then_surround.opus").expect("checked above");
	let dec = Decoder::open(&path).expect("open");
	assert_eq!(dec.info().duration, Some(Duration::from_secs(10)));
}

/// Opus counts its pre-skip in its time stamps, which must not shift where a seek lands.
#[test]
fn opus_seeks_line_up_with_a_full_decode() {
	let Some((_, _, _, full)) = decode_all("opus_48k.opus") else {
		return;
	};
	let path = test_file("opus_48k.opus").expect("checked above");
	let mut dec = Decoder::open(&path).expect("open");
	assert_eq!(dec.info().duration, Some(Duration::from_secs(5)));
	for secs in [0.01, 1.0, 3.3] {
		dec.seek(Duration::from_secs_f64(secs)).expect("seek");
		let rest = decode_rest(&mut dec);
		let from = (secs * 48_000.0) as usize * 2;
		assert_eq!(rest.len(), full.len() - from, "{secs} s");
		// Close to the full decode from the first moment, not only once the decoder has settled.
		let furthest = rest
			.iter()
			.zip(&full[from..])
			.fold(0.0f32, |far, (a, b)| far.max((a - b).abs()));
		assert!(furthest < 0.08, "{secs} s: {furthest} off");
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
		("wavpack_24_96k.wv", true),
		("tta_24_96k.tta", true),
		("au_24_96k.au", true),
		("au_mulaw_44k.au", false),
		("adx_44k.adx", false),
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

/// WavPack takes `f32` samples apart to store them, so check that they are put together again.
#[test]
fn wavpack_floats_are_bit_identical() {
	let files = ["wavpack_f32_192k.wv", "wav_f32_192k.wav"].map(decode_all);
	let [Some((.., wavpack)), Some((.., wav))] = files else {
		return;
	};
	assert!(wavpack == wav, "differs from WAV");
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
	for name in [
		"flac_24_192k.flac",
		"wav_24_96k.wav",
		"alac_24_96k.m4a",
		"wavpack_24_96k.wv",
		"tta_24_96k.tta",
		"au_24_96k.au",
		"adx_44k.adx",
	] {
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
