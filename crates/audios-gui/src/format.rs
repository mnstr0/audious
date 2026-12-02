//! Text formatting shared by views.

use std::time::Duration;

use audios_core::{OutputFormat, StreamSpec};

/// `2:52`, or `1:02:03` past an hour.
pub fn time(d: Duration) -> String {
	let s = d.as_secs();
	if s >= 3600 {
		format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
	} else {
		format!("{}:{:02}", s / 60, s % 60)
	}
}

/// `44.1 kHz`, `192 kHz`.
pub fn rate(hz: u32) -> String {
	if hz.is_multiple_of(1000) {
		format!("{} kHz", hz / 1000)
	} else {
		format!("{:.1} kHz", hz as f64 / 1000.0)
	}
}

pub fn channels(n: u16) -> String {
	match n {
		1 => "mono".into(),
		2 => "stereo".into(),
		n => format!("{n} ch"),
	}
}

/// `FLAC · 44.1 kHz · 16-bit · stereo`
pub fn stream(codec: &str, spec: &StreamSpec) -> String {
	let mut parts = vec![short_codec(codec), rate(spec.sample_rate)];
	if let Some(bits) = spec.bits_per_sample {
		parts.push(format!("{bits}-bit"));
	}
	parts.push(channels(spec.channels));
	parts.join(" · ")
}

/// Short display name for symphonia's long codec names.
pub fn short_codec(long: &str) -> String {
	let l = long.to_lowercase();
	let short = if l.contains("flac") || l.contains("free lossless") {
		"FLAC"
	} else if l.contains("apple lossless") {
		"ALAC"
	} else if l.contains("layer 3") {
		"MP3"
	} else if l.contains("advanced audio") {
		"AAC"
	} else if l.contains("vorbis") {
		"Vorbis"
	} else if l.contains("opus") {
		"Opus"
	} else if l.contains("pcm") {
		"PCM"
	} else {
		return long.to_string();
	};
	short.to_string()
}

/// `bit-perfect`, `lossless to PipeWire`, `resampling 192 kHz → 48 kHz`, or `reduced precision`.
///
/// Only exclusive mode is truly bit-perfect: in shared mode PipeWire may still resample and mix
/// our (unchanged) samples.
pub fn output_path(
	output: &OutputFormat,
	resampling: Option<(u32, u32)>,
	exclusive: bool,
) -> String {
	match resampling {
		Some((from, to)) => format!("resampling {} → {}", rate(from), rate(to)),
		None if output.bit_perfect && exclusive => "bit-perfect".into(),
		None if output.bit_perfect => "lossless to PipeWire".into(),
		None => "reduced precision".into(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn formats() {
		assert_eq!(time(Duration::from_secs(172)), "2:52");
		assert_eq!(time(Duration::from_secs(3723)), "1:02:03");
		assert_eq!(rate(44_100), "44.1 kHz");
		assert_eq!(rate(192_000), "192 kHz");
		let spec = StreamSpec {
			sample_rate: 44_100,
			channels: 2,
			bits_per_sample: Some(16),
		};
		assert_eq!(
			stream("Free Lossless Audio Codec", &spec),
			"FLAC · 44.1 kHz · 16-bit · stereo"
		);
		assert_eq!(short_codec("MPEG Audio Layer 3"), "MP3");
	}

	#[test]
	fn output_path_labels() {
		let out = OutputFormat {
			sample_rate: 44_100,
			channels: 2,
			sample_format: audios_core::output::SampleFormat::I32,
			bit_perfect: true,
			period_frames: None,
		};
		assert_eq!(output_path(&out, None, true), "bit-perfect");
		assert_eq!(output_path(&out, None, false), "lossless to PipeWire");
		assert_eq!(
			output_path(&out, Some((44_100, 48_000)), true),
			"resampling 44.1 kHz → 48 kHz"
		);
		let reduced = OutputFormat {
			bit_perfect: false,
			..out
		};
		assert_eq!(output_path(&reduced, None, true), "reduced precision");
	}
}
