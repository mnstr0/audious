//! End-to-end proof that lossless playback is bit-perfect, without audio hardware.
//!
//! Each test file goes through the same steps the engine uses (decoder, channel mapping, ring
//! buffer, conversion to the device's sample type). The integers that would be handed to the
//! sound card are then compared with the PCM stored in a WAV file holding the same audio. The WAV
//! is read by hand here rather than by the decoder, so the two sides are independent.
//!
//! Needs the files from `scripts/gen-test-audio.sh`; cases are skipped (with a note) without them.

use std::path::{Path, PathBuf};

use audious_core::format::remap_channels;
use audious_core::output::{self, SampleFormat};
use audious_core::{Decoder, DeviceCheck, OutputFormat, SignalPath, StreamSpec};
use cpal::{FromSample, I24, SizedSample};

/// Every device sample format the player can drive.
const DEVICE_FORMATS: [SampleFormat; 4] = [
	SampleFormat::I32,
	SampleFormat::I24,
	SampleFormat::F32,
	SampleFormat::I16,
];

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

/// Integer PCM exactly as stored in a WAV file.
struct Wav {
	channels: u16,
	bits: u32,
	/// Interleaved samples, sign-extended to `i32`.
	samples: Vec<i32>,
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
	u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn read_wav(path: &Path) -> Wav {
	parse_wav(&std::fs::read(path).expect("read WAV file"))
}

/// Pick apart the bytes of a 16- or 24-bit PCM WAV file.
fn parse_wav(bytes: &[u8]) -> Wav {
	assert_eq!(&bytes[0..4], b"RIFF", "not a WAV file");
	assert_eq!(&bytes[8..12], b"WAVE", "not a WAV file");
	let mut wav = Wav {
		channels: 0,
		bits: 0,
		samples: Vec::new(),
	};
	// After the 12-byte header a WAV is a list of chunks: 4-byte name, 4-byte length, body.
	let mut pos = 12;
	while pos + 8 <= bytes.len() {
		let name = &bytes[pos..pos + 4];
		let size = u32::from_le_bytes([
			bytes[pos + 4],
			bytes[pos + 5],
			bytes[pos + 6],
			bytes[pos + 7],
		]) as usize;
		let end = (pos + 8 + size).min(bytes.len());
		let body = &bytes[pos + 8..end];
		if name == b"fmt " {
			// Format 1 is integer PCM. 0xFFFE ("extensible", used for 24-bit) keeps the real
			// format further into the chunk.
			let mut format = u16_at(body, 0);
			if format == 0xFFFE {
				format = u16_at(body, 24);
			}
			assert_eq!(format, 1, "not integer PCM");
			wav.channels = u16_at(body, 2);
			wav.bits = u16_at(body, 14) as u32;
		} else if name == b"data" {
			let (bits, width) = (wav.bits, (wav.bits / 8) as usize);
			assert!(width == 2 || width == 3, "unexpected sample size {bits}");
			wav.samples = body
				.chunks_exact(width)
				.map(|sample| {
					// Little-endian: lowest byte first.
					let mut v = 0i32;
					for (i, &byte) in sample.iter().enumerate() {
						v |= (byte as i32) << (8 * i);
					}
					// Sign-extend from `bits` to 32 bits.
					(v << (32 - bits)) >> (32 - bits)
				})
				.collect();
		}
		// Chunks are padded to an even length.
		pos = end + (size & 1);
	}
	assert!(!wav.samples.is_empty(), "no audio found");
	wav
}

/// Decode a whole file and map its channels as the engine does for an output with the same
/// channel count. Returns the stream layout, whether the codec is lossless, and the samples.
fn decode(path: &Path) -> (StreamSpec, bool, Vec<f32>) {
	let mut dec =
		Decoder::open(path).unwrap_or_else(|e| panic!("{}: open failed: {e}", path.display()));
	let (spec, lossless) = (dec.info().spec, dec.info().lossless);
	let channels = spec.channels as usize;
	let mut samples = Vec::new();
	while let Some(chunk) = dec
		.next_chunk()
		.unwrap_or_else(|e| panic!("{}: {e}", path.display()))
	{
		remap_channels(chunk.samples, channels, channels, &mut samples);
	}
	(spec, lossless, samples)
}

/// Send `samples` through a ring buffer and out through [`output::read_into`] at full volume, the
/// way the stream callback does. Returns what a device with sample type `T` would receive.
fn through_output<T>(samples: &[f32], channels: usize) -> Vec<T>
where
	T: SizedSample + FromSample<f32>,
{
	// Awkward sizes on purpose: writes straddle the end of the ring and split frames in half.
	let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(2043);
	let mut device = vec![T::EQUILIBRIUM; 480 * channels];
	let mut out = Vec::with_capacity(samples.len());
	for chunk in samples.chunks(1499) {
		let mut pending = chunk;
		while !pending.is_empty() {
			let (_, rest) = producer.push_partial_slice(pending);
			pending = rest;
			let n = output::read_into(
				&mut consumer,
				&mut device,
				channels,
				output::Level::UNTOUCHED,
			);
			out.extend_from_slice(&device[..n]);
		}
	}
	loop {
		let n = output::read_into(
			&mut consumer,
			&mut device,
			channels,
			output::Level::UNTOUCHED,
		);
		if n == 0 {
			break;
		}
		out.extend_from_slice(&device[..n]);
	}
	out
}

/// What a sound card running `format` would receive, as left-justified 32-bit integers (the
/// sample in the top bits, zeros below), so every device format can be compared on one scale.
fn card_samples(samples: &[f32], channels: usize, format: SampleFormat) -> Vec<i32> {
	match format {
		SampleFormat::I16 => through_output::<i16>(samples, channels)
			.into_iter()
			.map(|s| (s as i32) << 16)
			.collect(),
		SampleFormat::I24 => through_output::<I24>(samples, channels)
			.into_iter()
			.map(|s| s.inner() << 8)
			.collect(),
		SampleFormat::I32 => through_output::<i32>(samples, channels),
		SampleFormat::F32 => through_output::<f32>(samples, channels)
			.into_iter()
			.map(|s| {
				// Multiplying by a power of two is exact, so nothing is hidden by rounding.
				let scaled = s as f64 * 2_147_483_648.0;
				assert_eq!(scaled.fract(), 0.0, "float sample {s} is not a whole step");
				scaled as i32
			})
			.collect(),
		other => panic!("{other} isn't a format the player drives"),
	}
}

/// Position of the first sample where the two streams differ, if any.
fn first_difference(got: &[i32], expected: &[i32]) -> Option<usize> {
	got.iter().zip(expected).position(|(a, b)| a != b)
}

/// Wherever [`SignalPath`] says "bit-perfect", the sound card must receive exactly the integers
/// stored in the file. Where it says precision is reduced, the output really must differ.
#[test]
fn lossless_files_reach_the_device_bit_for_bit() {
	// (file to play, WAV file holding the same audio)
	let cases = [
		("wav_16_44k.wav", "wav_16_44k.wav"),
		("flac_16_44k.flac", "wav_16_44k.wav"),
		("wav_24_96k.wav", "wav_24_96k.wav"),
		("flac_24_96k.flac", "wav_24_96k.wav"),
		("alac_24_96k.m4a", "wav_24_96k.wav"),
		("mkv_24_96k.mka", "wav_24_96k.wav"),
		("wav_24_192k.wav", "wav_24_192k.wav"),
		("flac_24_192k.flac", "wav_24_192k.wav"),
		("alac_24_192k.m4a", "wav_24_192k.wav"),
		("aiff_24_192k.aiff", "wav_24_192k.wav"),
	];
	for (name, reference) in cases {
		let (Some(path), Some(wav_path)) = (test_file(name), test_file(reference)) else {
			continue;
		};
		let wav = read_wav(&wav_path);
		let (spec, lossless, samples) = decode(&path);
		assert_eq!(spec.channels, wav.channels, "{name}: channels");
		let expected: Vec<i32> = wav.samples.iter().map(|&v| v << (32 - wav.bits)).collect();

		let mut proven = 0;
		for format in DEVICE_FORMATS {
			let what = format!("{name} into a {format} device");
			let out = OutputFormat {
				sample_rate: spec.sample_rate,
				channels: spec.channels,
				sample_format: format,
				period_frames: None,
				check: DeviceCheck::Confirmed,
				packed: false,
			};
			let signal = SignalPath::new(&spec, lossless, &out, 1.0, true);
			let got = card_samples(&samples, spec.channels as usize, format);
			assert_eq!(got.len(), expected.len(), "{what}: number of samples");
			let difference = first_difference(&got, &expected);

			if signal.is_bit_perfect() {
				if let Some(i) = difference {
					panic!(
						"{what}: sample {i} is {:#010x} but the file has {:#010x}",
						got[i], expected[i]
					);
				}
				proven += 1;
			} else {
				// Only 24-bit audio into a 16-bit device may lose anything, and then it must.
				assert_eq!(
					(wav.bits, format),
					(24, SampleFormat::I16),
					"{what}: labelled '{signal}'"
				);
				assert!(
					difference.is_some(),
					"{what}: labelled '{signal}' but identical"
				);
			}
		}
		assert!(proven >= 3, "{name}: only {proven} device formats checked");
	}
}

/// Exclusive mode on a DAC that only takes packed 24-bit (`S24_3LE`): the bytes written to the
/// card must hold exactly the file's samples, three bytes each.
#[cfg(target_os = "linux")]
#[test]
fn packed_24_bit_bytes_match_the_file() {
	for (name, reference) in [
		("flac_24_96k.flac", "wav_24_96k.wav"),
		("alac_24_96k.m4a", "wav_24_96k.wav"),
		("flac_24_192k.flac", "wav_24_192k.wav"),
	] {
		let (Some(path), Some(wav_path)) = (test_file(name), test_file(reference)) else {
			continue;
		};
		let wav = read_wav(&wav_path);
		assert_eq!(wav.bits, 24, "{reference}");
		let (spec, _, samples) = decode(&path);
		assert_eq!(spec.channels, wav.channels, "{name}: channels");

		let device = through_output::<I24>(&samples, spec.channels as usize);
		let mut bytes = Vec::new();
		audious_core::alsa_out::encode_i24(&device, true, &mut bytes);
		assert_eq!(
			bytes.len(),
			device.len() * 3,
			"{name}: three bytes per sample"
		);

		// Unpack by hand: the three little-endian bytes become the top three bytes of an
		// `i32`, which left-justifies the sample (zeros in the lowest byte).
		let (triples, leftover) = bytes.as_chunks::<3>();
		assert!(leftover.is_empty(), "{name}: a sample was cut short");
		let got: Vec<i32> = triples
			.iter()
			.map(|b| i32::from_le_bytes([0, b[0], b[1], b[2]]))
			.collect();
		let expected: Vec<i32> = wav.samples.iter().map(|&v| v << 8).collect();
		assert_eq!(got.len(), expected.len(), "{name}: number of samples");
		if let Some(i) = first_difference(&got, &expected) {
			panic!(
				"{name}: sample {i} is {:#010x} but the file has {:#010x}",
				got[i], expected[i]
			);
		}
	}
}

/// The hand-written WAV reader is the reference for everything above, so check it on its own.
#[test]
fn wav_reader_parses_16_and_24_bit() {
	// Header, a 16-byte `fmt ` chunk, an odd-sized chunk to skip (padded), then the data:
	// the largest and the smallest 24-bit values.
	let mut bytes = Vec::new();
	bytes.extend_from_slice(b"RIFF\0\0\0\0WAVE");
	bytes.extend_from_slice(b"fmt \x10\0\0\0");
	bytes.extend_from_slice(&[1, 0, 2, 0, 0x44, 0xAC, 0, 0, 0, 0, 0, 0, 6, 0, 24, 0]);
	bytes.extend_from_slice(b"LIST\x03\0\0\0abc\0");
	bytes.extend_from_slice(b"data\x06\0\0\0");
	bytes.extend_from_slice(&[0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x80]);
	let wav = parse_wav(&bytes);
	assert_eq!((wav.channels, wav.bits), (2, 24));
	assert_eq!(wav.samples, [8_388_607, -8_388_608]);

	// The same shape with 16-bit samples: -2 and 258.
	let mut bytes = Vec::new();
	bytes.extend_from_slice(b"RIFF\0\0\0\0WAVE");
	bytes.extend_from_slice(b"fmt \x10\0\0\0");
	bytes.extend_from_slice(&[1, 0, 2, 0, 0x44, 0xAC, 0, 0, 0, 0, 0, 0, 4, 0, 16, 0]);
	bytes.extend_from_slice(b"data\x04\0\0\0");
	bytes.extend_from_slice(&[0xFE, 0xFF, 0x02, 0x01]);
	let wav = parse_wav(&bytes);
	assert_eq!((wav.channels, wav.bits), (2, 16));
	assert_eq!(wav.samples, [-2, 258]);
}
