//! Measuring loudness to work out ReplayGain values for files that have no ReplayGain tags.
//!
//! This follows ReplayGain 2.0, which uses the ITU-R BS.1770 loudness measurement (the same one
//! as EBU R128), done here by the `ebur128` crate:
//! - The audio is filtered to roughly match how the ear hears ("K-weighting"), cut into
//!   overlapping 400 ms blocks, and the quietest blocks (silence, fade-outs) are left out
//!   ("gating"). What's left gives the track's loudness in LUFS (roughly "dB, as heard").
//! - The gain is how far that is from the ReplayGain 2.0 target, [`REFERENCE_LUFS`].
//! - Album loudness pools the blocks of every track on the album and gates them together, as if
//!   the album were one long track. It is not the average of the track gains.
//! - The peak is the largest sample value (`1.0` = full scale). It is the plain sample peak,
//!   not the "true peak" between samples, which would need 4× oversampling and roughly double
//!   the work.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ebur128::{EbuR128, Mode};

use crate::error::{Error, Result};
use crate::tags::TrackReplayGain;

/// The loudness ReplayGain 2.0 aims for, in LUFS. A track measured at -9.4 LUFS gets a gain of
/// -8.6 dB.
pub const REFERENCE_LUFS: f64 = -18.0;

/// One track's loudness measurement. Keeps the meter so the album's loudness can be worked out
/// from all of its tracks together (see [`measure_album`]).
pub struct TrackLoudness {
	meter: EbuR128,
}

impl TrackLoudness {
	/// The track's ReplayGain in dB, or `None` if it has no measurable loudness (silent, or
	/// too short for a single 400 ms block).
	pub fn gain_db(&self) -> Option<f32> {
		gain_from_lufs(self.meter.loudness_global().ok()?)
	}

	/// The loudest sample on any channel (`1.0` = full scale), or `None` for pure silence.
	pub fn peak(&self) -> Option<f32> {
		let peak = (0..self.meter.channels())
			.filter_map(|ch| self.meter.sample_peak(ch).ok())
			.fold(0.0, f64::max);
		(peak > 0.0).then_some(peak as f32)
	}
}

/// Decode the file at `path` and measure its loudness.
///
/// Returns `Ok(None)` if `cancel` was set part-way. `cancel` is checked after every decoded
/// chunk, so cancelling takes effect within a fraction of a second.
pub fn measure_track(path: &Path, cancel: &AtomicBool) -> Result<Option<TrackLoudness>> {
	let fail = |message: String| Error::Loudness {
		path: path.to_owned(),
		message,
	};
	let mut decoder = audious_core::Decoder::open(path).map_err(|e| fail(e.to_string()))?;
	let spec = decoder.info().spec;
	let mut meter = EbuR128::new(
		u32::from(spec.channels),
		spec.sample_rate,
		Mode::I | Mode::SAMPLE_PEAK,
	)
	.map_err(|e| fail(format!("can't measure this audio format: {e}")))?;

	while let Some(chunk) = decoder.next_chunk().map_err(|e| fail(e.to_string()))? {
		if cancel.load(Ordering::Relaxed) {
			return Ok(None);
		}
		meter
			.add_frames_f32(chunk.samples)
			.map_err(|e| fail(e.to_string()))?;
	}
	Ok(Some(TrackLoudness { meter }))
}

/// The result of measuring one album: each file with either its ReplayGain values or the reason
/// it couldn't be measured.
pub type AlbumMeasurement = Vec<(PathBuf, Result<TrackReplayGain>)>;

/// Measure every file of one album and work out all four ReplayGain values for each: track
/// gain and peak from the file itself, album gain and peak from all the album's files that
/// could be read.
///
/// Files that fail to decode are reported with their error and left out of the album values.
/// `on_file` is called after each file, for progress. Returns `None` if `cancel` was set
/// part-way.
pub fn measure_album(
	paths: &[PathBuf],
	cancel: &AtomicBool,
	mut on_file: impl FnMut(),
) -> Option<AlbumMeasurement> {
	// Measure each file first; the album values need every track before they can be worked out.
	let mut measured: Vec<(PathBuf, Result<TrackLoudness>)> = Vec::with_capacity(paths.len());
	for path in paths {
		let result = match measure_track(path, cancel) {
			Ok(Some(loudness)) => Ok(loudness),
			Ok(None) => return None,
			Err(e) => Err(e),
		};
		measured.push((path.clone(), result));
		on_file();
	}

	// Borrow the tracks that could be read; the album values come from them alone.
	let ok: Vec<&TrackLoudness> = measured
		.iter()
		.filter_map(|(_, r)| r.as_ref().ok())
		.collect();
	let album_gain = pooled_gain(&ok);
	let album_peak = ok.iter().filter_map(|t| t.peak()).reduce(f32::max);

	let results = measured
		.into_iter()
		.map(|(path, result)| {
			let gain = result.map(|track| TrackReplayGain {
				track_gain_db: track.gain_db(),
				track_peak: track.peak(),
				album_gain_db: album_gain,
				album_peak,
			});
			(path, gain)
		})
		.collect();
	Some(results)
}

/// The album's ReplayGain in dB, from all of its tracks' blocks pooled and gated together.
/// `None` if there are no tracks or none of them has measurable loudness.
fn pooled_gain(tracks: &[&TrackLoudness]) -> Option<f32> {
	if tracks.is_empty() {
		return None;
	}
	let lufs = EbuR128::loudness_global_multiple(tracks.iter().map(|t| &t.meter)).ok()?;
	gain_from_lufs(lufs)
}

/// ReplayGain in dB for a loudness in LUFS. `None` for silence, which measures as minus
/// infinity: no gain is better than an enormous boost.
fn gain_from_lufs(lufs: f64) -> Option<f32> {
	lufs.is_finite().then_some((REFERENCE_LUFS - lufs) as f32)
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	const RATE: u32 = 48_000;

	/// Write a 16-bit stereo WAV holding a 1 kHz sine whose peak is `dbfs` below full scale
	/// (or silence when `dbfs` is `None`), `seconds` long. Also used by `measured.rs` tests.
	pub(crate) fn write_tone(path: &Path, dbfs: Option<f64>, seconds: u32) {
		let amplitude = dbfs.map_or(0.0, |db| 10f64.powf(db / 20.0));
		let frames = RATE * seconds;
		let mut samples = Vec::with_capacity(frames as usize * 2);
		for i in 0..frames {
			let t = f64::from(i) / f64::from(RATE);
			let value = amplitude * (2.0 * std::f64::consts::PI * 1000.0 * t).sin();
			let sample = (value * f64::from(i16::MAX)).round() as i16;
			samples.push(sample); // left
			samples.push(sample); // right
		}
		std::fs::write(path, wav_bytes(&samples, 2)).expect("write test WAV");
	}

	/// A minimal WAV file: RIFF header, `fmt ` chunk (16-bit PCM) and `data` chunk.
	fn wav_bytes(samples: &[i16], channels: u16) -> Vec<u8> {
		let data_len = (samples.len() * 2) as u32;
		let mut out = Vec::with_capacity(44 + data_len as usize);
		out.extend_from_slice(b"RIFF");
		out.extend_from_slice(&(36 + data_len).to_le_bytes());
		out.extend_from_slice(b"WAVEfmt ");
		out.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
		out.extend_from_slice(&1u16.to_le_bytes()); // PCM
		out.extend_from_slice(&channels.to_le_bytes());
		out.extend_from_slice(&RATE.to_le_bytes());
		out.extend_from_slice(&(RATE * u32::from(channels) * 2).to_le_bytes()); // bytes/s
		out.extend_from_slice(&(channels * 2).to_le_bytes()); // bytes per frame
		out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
		out.extend_from_slice(b"data");
		out.extend_from_slice(&data_len.to_le_bytes());
		for s in samples {
			out.extend_from_slice(&s.to_le_bytes());
		}
		out
	}

	fn assert_close(actual: Option<f32>, expected: f32, what: &str) {
		let actual = actual.unwrap_or_else(|| panic!("{what}: no value"));
		assert!(
			(actual - expected).abs() < 0.1,
			"{what}: expected {expected}, got {actual}"
		);
	}

	/// EBU Tech 3341 test 1: a stereo 1 kHz sine at -23 dBFS measures -23 LUFS, so its
	/// ReplayGain is -18 - (-23) = +5 dB.
	#[test]
	fn ebu_reference_tone_measures_minus_23_lufs() {
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("tone.wav");
		write_tone(&path, Some(-23.0), 5);
		let cancel = AtomicBool::new(false);
		let track = measure_track(&path, &cancel)
			.expect("measure")
			.expect("not cancelled");
		assert_close(track.gain_db(), 5.0, "track gain");
		assert_close(track.peak(), 10f32.powf(-23.0 / 20.0), "track peak");
	}

	/// Album loudness pools the tracks' blocks: tones at -23 and -33 dBFS (gains +5 and +15)
	/// pool to about -25.6 LUFS, a gain of +7.6 dB, not the +10 dB average of the two.
	#[test]
	fn album_gain_pools_tracks_instead_of_averaging() {
		let dir = tempfile::tempdir().expect("temp dir");
		let loud = dir.path().join("loud.wav");
		let quiet = dir.path().join("quiet.wav");
		write_tone(&loud, Some(-23.0), 5);
		write_tone(&quiet, Some(-33.0), 5);
		let cancel = AtomicBool::new(false);
		let results =
			measure_album(&[loud.clone(), quiet.clone()], &cancel, || {}).expect("not cancelled");

		assert_eq!(results.len(), 2);
		let gain = |i: usize| results[i].1.as_ref().expect("measured");
		assert_close(gain(0).track_gain_db, 5.0, "loud track gain");
		assert_close(gain(1).track_gain_db, 15.0, "quiet track gain");
		for i in 0..2 {
			// Both files get all four values, and share the album's.
			assert_close(gain(i).album_gain_db, 7.6, "album gain");
			assert_close(gain(i).album_peak, 10f32.powf(-23.0 / 20.0), "album peak");
			assert!(gain(i).track_peak.is_some(), "track peak");
		}
	}

	/// A lone track's album gain is its own track gain.
	#[test]
	fn single_track_album_gain_equals_track_gain() {
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("only.wav");
		write_tone(&path, Some(-20.0), 3);
		let cancel = AtomicBool::new(false);
		let results =
			measure_album(std::slice::from_ref(&path), &cancel, || {}).expect("not cancelled");
		let gain = results[0].1.as_ref().expect("measured");
		assert_close(gain.track_gain_db, 2.0, "track gain");
		assert_close(gain.album_gain_db, 2.0, "album gain");
	}

	#[test]
	fn silence_gets_no_gain_or_peak() {
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("silence.wav");
		write_tone(&path, None, 2);
		let cancel = AtomicBool::new(false);
		let results =
			measure_album(std::slice::from_ref(&path), &cancel, || {}).expect("not cancelled");
		let gain = results[0].1.as_ref().expect("readable");
		assert_eq!(
			*gain,
			TrackReplayGain::default(),
			"silence has nothing to measure"
		);
	}

	/// An unreadable file is reported, and the album values come from the files that worked.
	#[test]
	fn unreadable_file_is_reported_and_left_out_of_the_album() {
		let dir = tempfile::tempdir().expect("temp dir");
		let good = dir.path().join("good.wav");
		let bad = dir.path().join("bad.flac");
		write_tone(&good, Some(-23.0), 3);
		std::fs::write(&bad, b"not audio").expect("write");
		let cancel = AtomicBool::new(false);
		let mut files_done = 0;
		let results =
			measure_album(&[good, bad], &cancel, || files_done += 1).expect("not cancelled");
		assert_eq!(
			files_done, 2,
			"progress reported for every file, readable or not"
		);
		assert_close(
			results[0].1.as_ref().expect("good file").album_gain_db,
			5.0,
			"album gain from the good file only",
		);
		assert!(results[1].1.is_err(), "bad file reported");
	}

	#[test]
	fn cancelling_stops_the_measurement() {
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("tone.wav");
		write_tone(&path, Some(-23.0), 3);
		let cancel = AtomicBool::new(true);
		assert!(measure_track(&path, &cancel).expect("readable").is_none());
		assert!(measure_album(&[path], &cancel, || {}).is_none());
	}
}
