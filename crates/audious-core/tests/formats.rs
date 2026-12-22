//! Tests for the formats Audious reads with its own code (`src/formats/`) that ffmpeg can't make
//! files of. The others are in `decode.rs` and `bit_perfect.rs` with all the rest.

use std::path::{Path, PathBuf};
use std::time::Duration;

mod common;
use common::test_file;

use audious_core::Decoder;

/// Write `bytes` to a file called `name` that is only for tests.
fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
	let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
	std::fs::write(&path, bytes).expect("write test file");
	path
}

fn decode_rest(dec: &mut Decoder) -> Vec<f32> {
	let mut samples = Vec::new();
	while let Some(chunk) = dec.next_chunk().expect("decode") {
		samples.extend_from_slice(chunk.samples);
	}
	samples
}

/// Writes the bits of a Shorten file, the highest of each byte first.
#[derive(Default)]
struct BitWriter {
	bytes: Vec<u8>,
	count: usize,
}

impl BitWriter {
	fn bit(&mut self, bit: bool) {
		if self.count.is_multiple_of(8) {
			self.bytes.push(0);
		}
		let last = self.bytes.last_mut().expect("a byte was added");
		*last |= u8::from(bit) << (7 - self.count % 8);
		self.count += 1;
	}

	/// How often 2^`low_bits` fits in `number`, as that many zeros and a one, and the remainder.
	fn number(&mut self, number: u32, low_bits: u32) {
		(0..number >> low_bits).for_each(|_| self.bit(false));
		self.bit(true);
		(0..low_bits)
			.rev()
			.for_each(|i| self.bit(number >> i & 1 == 1));
	}

	fn signed(&mut self, number: i32, low_bits: u32) {
		let folded = if number < 0 {
			!number * 2 + 1
		} else {
			number * 2
		};
		self.number(folded as u32, low_bits + 1);
	}

	fn sized(&mut self, number: u32) {
		let low_bits = 32 - number.leading_zeros();
		self.number(low_bits, 2);
		self.number(number, low_bits);
	}
}

const SHORTEN_BLOCK: usize = 256;

/// Two channels of 16-bit music, more or less: a slow wave and a faster one.
fn stereo_wave(frames: usize) -> Vec<[i32; 2]> {
	let wave = |i: usize, speed: f64| ((i as f64 * speed).sin() * 9000.0) as i32;
	(0..frames)
		.map(|i| [wave(i, 0.01), wave(i, 0.037)])
		.collect()
}

/// Make a Shorten file. The left channel is guessed from three samples, and the right one from
/// two with the general kind of guess.
fn shorten(frames: &[[i32; 2]]) -> Vec<u8> {
	let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
	wav.extend(44_100u32.to_le_bytes());
	wav.extend(176_400u32.to_le_bytes());
	wav.extend(b"\x04\0\x10\0data");
	wav.extend((frames.len() as u32 * 4).to_le_bytes());

	let mut bits = BitWriter::default();
	// 16-bit, two channels, block size, two weights at most, no averages, nothing to skip.
	for setting in [5, 2, SHORTEN_BLOCK as u32, 2, 0, 0] {
		bits.sized(setting);
	}
	bits.number(9, 2);
	bits.number(wav.len() as u32, 5);
	wav.iter().for_each(|&b| bits.number(b.into(), 8));

	for start in (0..frames.len()).step_by(SHORTEN_BLOCK) {
		let sample = |channel: usize, i: usize, back: usize| {
			let i = (start + i).checked_sub(back);
			i.and_then(|i| frames.get(i)).map_or(0, |f| f[channel])
		};
		bits.number(3, 2);
		bits.number(6, 3);
		for i in 0..SHORTEN_BLOCK {
			let [now, a, b, c] = [0, 1, 2, 3].map(|back| sample(0, i, back));
			bits.signed(now - (3 * a - 3 * b + c), 6);
		}
		bits.number(7, 2);
		bits.number(6, 3);
		bits.number(2, 2);
		bits.signed(63, 5);
		bits.signed(-31, 5);
		for i in 0..SHORTEN_BLOCK {
			let [now, a, b] = [0, 1, 2].map(|back| sample(1, i, back));
			bits.signed(now - ((32 + 63 * a - 31 * b) >> 5), 6);
		}
	}
	bits.number(4, 2);
	[b"ajkg\x02".to_vec(), bits.bytes].concat()
}

#[test]
fn shorten_decodes_and_seeks_exactly() {
	// Long enough for the decoder to note places to go back to, and not a whole number of blocks.
	let frames = stereo_wave(1_200_100);
	let expected: Vec<f32> = frames
		.iter()
		.flatten()
		.map(|&s| s as f32 / 32768.0)
		.collect();
	let path = temp_file("wave.shn", &shorten(&frames));
	let mut dec = Decoder::open(&path).expect("open");
	let info = dec.info().clone();
	assert_eq!((info.spec.sample_rate, info.spec.channels), (44_100, 2));
	assert_eq!(info.total_frames, Some(1_200_100));
	assert!(info.lossless);
	assert!(decode_rest(&mut dec) == expected, "different samples");

	// Back, forwards, and back to the start.
	for seconds in [25, 3, 13, 14, 0] {
		dec.seek(Duration::from_secs(seconds)).expect("seek");
		let chunk = dec.next_chunk().expect("decode").expect("audio");
		let start = seconds as usize * 44_100 * 2;
		let wanted = &expected[start..start + chunk.samples.len()];
		assert!(chunk.samples == wanted, "after seeking to {seconds} s");
	}
}

/// The header of a Monkey's Audio file, and frames that say they are silent.
#[test]
fn monkeys_audio_finds_its_frames() {
	const FRAME_LEN: u32 = 73_728;
	let mut file = b"MAC \x96\x0f\0\0".to_vec();
	// The sizes of: this part, the next one, the table, the WAV header, the audio (two numbers)
	// and what comes after it.
	for number in [52u32, 24, 12, 0, 36, 0, 0] {
		file.extend(number.to_le_bytes());
	}
	file.extend([0; 16]);
	file.extend(2000u16.to_le_bytes());
	file.extend(0u16.to_le_bytes());
	for number in [FRAME_LEN, 1000, 3] {
		file.extend(number.to_le_bytes());
	}
	file.extend(16u16.to_le_bytes());
	file.extend(2u16.to_le_bytes());
	file.extend(44_100u32.to_le_bytes());
	for start in [88u32, 100, 112] {
		file.extend(start.to_le_bytes());
	}
	for _ in 0..3 {
		// A checksum with its highest bit set, both channels silent, and unused bytes.
		file.extend(0x8000_0000u32.to_le_bytes());
		file.extend(3u32.to_le_bytes());
		file.extend([0; 4]);
	}

	let mut dec = Decoder::open(temp_file("silence.ape", &file)).expect("open");
	assert_eq!(dec.info().codec, "Monkey's Audio");
	assert_eq!(dec.info().spec.bits_per_sample, Some(16));
	let frames = FRAME_LEN as usize * 2 + 1000;
	assert_eq!(dec.info().total_frames, Some(frames as u64));
	assert_eq!(decode_rest(&mut dec), vec![0.0; frames * 2]);
	dec.seek(Duration::from_secs(2)).expect("seek");
	assert_eq!(decode_rest(&mut dec).len(), (frames - 88_200) * 2);
}

/// A number that changes if any of the samples does (FNV-1a).
fn fingerprint(samples: &[f32]) -> u64 {
	let bytes = samples.iter().flat_map(|s| s.to_le_bytes());
	bytes.fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
		(hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
	})
}

/// Files made by the original encoders. The fingerprints are of samples that were compared with
/// FFmpeg's, or with the checksums FFmpeg publishes for these files, and found identical.
///
/// Needs `scripts/get-reference-audio.sh`; skipped (with a note) without the files.
#[test]
fn reference_files_decode_exactly() {
	// The "luckynight" files are the same song, so they have the same fingerprint.
	let cases: [(&str, usize, u64); 11] = [
		(
			"luckynight-mac394b1-c4000.ape",
			102400,
			0xB694_8D09_8D6A_9622,
		),
		("luckynight-partial.ape", 102400, 0xB694_8D09_8D6A_9622),
		("24bit-interim-mono-fast.ape", 128, 0x8A3E_6CC3_FB44_9B25),
		(
			"24bit-interim-mono-continuation.ape",
			4612,
			0xD88C_719E_72D4_72CC,
		),
		("24bit-interim-stereo.ape", 2304, 0x2D2E_6A01_9EE7_1FFC),
		("sine-24bit-mac1326-c5000.ape", 63945, 0xFDA3_22CD_7F54_A556),
		("luckynight-partial.shn", 102400, 0xB694_8D09_8D6A_9622),
		("32bit_float-partial.wv", 110250, 0xB974_B230_0958_360A),
		(
			"panslab_sample_5.1_16bit-partial.wv",
			120000,
			0x7F62_BF24_1CBF_FAE2,
		),
		("clipping.wv", 128000, 0x3FD2_11F1_26AC_99CA),
		("false_stereo.wv", 110250, 0x59C7_A181_0FCF_96E1),
	];
	for (name, frames, wanted) in cases {
		let Some(path) = test_file(&format!("reference/{name}")) else {
			continue;
		};
		let mut dec = Decoder::open(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
		let channels = usize::from(dec.info().spec.channels);
		// A few seconds are enough, and these decoders are slow without optimisation.
		let mut samples = Vec::new();
		while samples.len() < 100_000 * channels
			&& let Some(chunk) = dec.next_chunk().unwrap_or_else(|e| panic!("{name}: {e}"))
		{
			samples.extend_from_slice(chunk.samples);
		}
		let found = (samples.len() / channels, fingerprint(&samples));
		assert_eq!(found, (frames, wanted), "{name}");
	}
}
