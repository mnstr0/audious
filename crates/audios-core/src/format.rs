//! Stream descriptions and sample-level helpers.

use std::fmt;

/// The PCM layout of a decoded stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSpec {
	pub sample_rate: u32,
	pub channels: u16,
	/// Bit depth of the source, if the file reports one. `None` for lossy codecs and for some
	/// lossless ones (ALAC), so don't use it to tell the two apart: see `TrackInfo::lossless`.
	pub bits_per_sample: Option<u32>,
}

impl StreamSpec {
	/// True when two streams can be played back-to-back on the same output stream.
	pub fn is_compatible(&self, other: &StreamSpec) -> bool {
		self.sample_rate == other.sample_rate && self.channels == other.channels
	}
}

impl fmt::Display for StreamSpec {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if let Some(bits) = self.bits_per_sample {
			write!(f, "{bits}-bit / ")?;
		}
		write!(f, "{} Hz / {} ch", self.sample_rate, self.channels)
	}
}

/// Re-map interleaved samples from `src_ch` channels to `dst_ch` channels, appending to `out`.
///
/// Mono is duplicated to the first two output channels; extra source channels are dropped and
/// missing ones are filled with silence. When the counts match this is a plain copy.
pub fn remap_channels(input: &[f32], src_ch: usize, dst_ch: usize, out: &mut Vec<f32>) {
	if src_ch == dst_ch {
		out.extend_from_slice(input);
		return;
	}
	out.reserve(input.len() / src_ch * dst_ch);
	for frame in input.chunks_exact(src_ch) {
		for c in 0..dst_ch {
			let s = if src_ch == 1 && c < 2 {
				frame[0]
			} else {
				frame.get(c).copied().unwrap_or(0.0)
			};
			out.push(s);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn remap_mono_to_stereo() {
		let mut out = Vec::new();
		remap_channels(&[0.1, 0.2], 1, 2, &mut out);
		assert_eq!(out, vec![0.1, 0.1, 0.2, 0.2]);
	}

	#[test]
	fn remap_surround_to_stereo_drops_extra() {
		let mut out = Vec::new();
		remap_channels(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 6, 2, &mut out);
		assert_eq!(out, vec![1.0, 2.0]);
	}

	/// 24-bit PCM must survive the int -> f32 -> int round trip exactly, which is what makes the
	/// f32 internal pipeline bit-perfect for sources up to 24 bits.
	#[test]
	fn f32_pipeline_is_lossless_for_24_bit() {
		use cpal::{I24, Sample};
		for v in [-(1 << 23), -1234567, -1, 0, 1, 7654321, (1 << 23) - 1] {
			let f = v as f32 / (1u32 << 23) as f32;
			// Device formats we may output to.
			let as_i32 = <i32 as Sample>::from_sample(f);
			assert_eq!(as_i32, v << 8, "i32 for {v}");
			let as_i24 = <I24 as Sample>::from_sample(f);
			assert_eq!(as_i24.inner(), v, "i24 for {v}");
		}
	}
}
