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

/// Where a source channel's speaker sits, for mixing surround down to stereo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speaker {
	FrontLeft,
	FrontRight,
	Centre,
	/// The subwoofer channel ("low-frequency effects").
	Lfe,
	/// Back or side left.
	SurroundLeft,
	/// Back or side right.
	SurroundRight,
	BackCentre,
}

/// The speaker order of a surround file with `channels` channels, or `None` if we don't know
/// one. Files don't always say, so this assumes the standard order used by WAV and FLAC (and by
/// symphonia's decoders): front left, front right, centre, LFE, then the surrounds.
fn surround_layout(channels: usize) -> Option<&'static [Speaker]> {
	use Speaker::*;
	match channels {
		3 => Some(&[FrontLeft, FrontRight, Centre]),
		4 => Some(&[FrontLeft, FrontRight, SurroundLeft, SurroundRight]),
		5 => Some(&[FrontLeft, FrontRight, Centre, SurroundLeft, SurroundRight]),
		6 => Some(&[
			FrontLeft,
			FrontRight,
			Centre,
			Lfe,
			SurroundLeft,
			SurroundRight,
		]),
		7 => Some(&[
			FrontLeft,
			FrontRight,
			Centre,
			Lfe,
			BackCentre,
			SurroundLeft,
			SurroundRight,
		]),
		8 => Some(&[
			FrontLeft,
			FrontRight,
			Centre,
			Lfe,
			SurroundLeft,
			SurroundRight,
			SurroundLeft,
			SurroundRight,
		]),
		_ => None,
	}
}

/// How much of a speaker's channel goes into the (left, right) output, following the usual
/// ITU-R BS.775 downmix: centre and surrounds at -3 dB (`1/√2`), the back centre split between
/// both sides, and the LFE left out (stereo speakers can't do it justice, and it would muddy
/// the bass).
fn stereo_gains(speaker: Speaker) -> (f32, f32) {
	use std::f32::consts::FRAC_1_SQRT_2 as MINUS_3_DB;
	match speaker {
		Speaker::FrontLeft => (1.0, 0.0),
		Speaker::FrontRight => (0.0, 1.0),
		Speaker::Centre => (MINUS_3_DB, MINUS_3_DB),
		Speaker::Lfe => (0.0, 0.0),
		Speaker::SurroundLeft => (MINUS_3_DB, 0.0),
		Speaker::SurroundRight => (0.0, MINUS_3_DB),
		Speaker::BackCentre => (0.5, 0.5),
	}
}

/// True if [`remap_channels`] mixes `src_ch` channels down to `dst_ch` (a stereo device and a
/// surround layout we know), rather than dropping the extra channels.
pub fn downmixes_to_stereo(src_ch: usize, dst_ch: usize) -> bool {
	dst_ch == 2 && surround_layout(src_ch).is_some()
}

/// Mix interleaved surround `input` (speakers in `layout` order) down to stereo, appending to
/// `out`. The result is scaled so that even all channels at full scale at once can't go past
/// full scale (as ffmpeg does by default); that makes it a few dB quieter than the original
/// front channels, but it never clips.
fn downmix_to_stereo(input: &[f32], layout: &[Speaker], out: &mut Vec<f32>) {
	let gains: Vec<(f32, f32)> = layout.iter().map(|&s| stereo_gains(s)).collect();
	// The layouts are symmetrical, so both sides add up to the same total.
	let total: f32 = gains.iter().map(|&(left, _)| left).sum();
	let scale = 1.0 / total.max(1.0);
	out.reserve(input.len() / layout.len() * 2);
	for frame in input.chunks_exact(layout.len()) {
		let (mut left, mut right) = (0.0, 0.0);
		for (&s, &(to_left, to_right)) in frame.iter().zip(&gains) {
			left += s * to_left;
			right += s * to_right;
		}
		out.push(left * scale);
		out.push(right * scale);
	}
}

/// Re-map interleaved samples from `src_ch` channels to `dst_ch` channels, appending to `out`.
///
/// Mono is duplicated to the first two output channels. Surround played on a stereo device is
/// mixed down (see [`downmixes_to_stereo`]). Otherwise extra source channels are dropped and
/// missing ones are filled with silence. When the counts match this is a plain copy.
pub fn remap_channels(input: &[f32], src_ch: usize, dst_ch: usize, out: &mut Vec<f32>) {
	if src_ch == dst_ch {
		out.extend_from_slice(input);
		return;
	}
	if dst_ch == 2
		&& let Some(layout) = surround_layout(src_ch)
	{
		downmix_to_stereo(input, layout, out);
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

	/// One 5.1 frame (FL, FR, C, LFE, BL, BR) mixed to stereo.
	fn downmix_5_1(frame: [f32; 6]) -> (f32, f32) {
		let mut out = Vec::new();
		remap_channels(&frame, 6, 2, &mut out);
		assert_eq!(out.len(), 2);
		(out[0], out[1])
	}

	/// The 5.1 scale: front + centre + surround, all at -3 dB except the front.
	const SCALE_5_1: f32 = 1.0 / (1.0 + 2.0 * std::f32::consts::FRAC_1_SQRT_2);

	#[test]
	fn surround_on_a_stereo_device_is_mixed_down_not_dropped() {
		let h = std::f32::consts::FRAC_1_SQRT_2;
		// The centre channel (dialogue, vocals) reaches both sides; it used to be dropped.
		let (left, right) = downmix_5_1([0.0, 0.0, 0.5, 0.0, 0.0, 0.0]);
		assert!((left - 0.5 * h * SCALE_5_1).abs() < 1e-6);
		assert_eq!(left, right);
		// Each surround goes to its own side only.
		let (left, right) = downmix_5_1([0.0, 0.0, 0.0, 0.0, 0.5, 0.0]);
		assert!((left - 0.5 * h * SCALE_5_1).abs() < 1e-6);
		assert_eq!(right, 0.0);
		// The front channels keep their side, scaled.
		let (left, right) = downmix_5_1([0.5, -0.25, 0.0, 0.0, 0.0, 0.0]);
		assert!((left - 0.5 * SCALE_5_1).abs() < 1e-6);
		assert!((right + 0.25 * SCALE_5_1).abs() < 1e-6);
	}

	#[test]
	fn the_lfe_is_left_out_of_a_stereo_downmix() {
		assert_eq!(downmix_5_1([0.0, 0.0, 0.0, 1.0, 0.0, 0.0]), (0.0, 0.0));
	}

	#[test]
	fn a_downmix_never_goes_past_full_scale() {
		for channels in 3..=8 {
			let input = vec![1.0f32; channels];
			let mut out = Vec::new();
			remap_channels(&input, channels, 2, &mut out);
			for s in out {
				assert!(s <= 1.0 + 1e-6, "{channels} channels gave {s}");
				assert!(
					s > 0.99,
					"{channels} channels, all at full scale, gave only {s}"
				);
			}
		}
	}

	#[test]
	fn unknown_layouts_and_non_stereo_devices_keep_the_first_channels() {
		let ten: Vec<f32> = (1..=10).map(|v| v as f32).collect();
		let mut out = Vec::new();
		remap_channels(&ten, 10, 2, &mut out);
		assert_eq!(out, vec![1.0, 2.0], "no known layout for 10 channels");
		assert!(!downmixes_to_stereo(10, 2));

		out.clear();
		remap_channels(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 6, 4, &mut out);
		assert_eq!(
			out,
			vec![1.0, 2.0, 3.0, 4.0],
			"only stereo devices get a downmix"
		);
		assert!(downmixes_to_stereo(6, 2));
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
