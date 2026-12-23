//! ReplayGain: evens out loudness between tracks using gain values stored in the file's tags.
//!
//! A ReplayGain scanner measures how loud each track (and each whole album) is and writes tags
//! such as `REPLAYGAIN_TRACK_GAIN = -6.54 dB` and `REPLAYGAIN_TRACK_PEAK = 0.988`. The player
//! multiplies the samples by that gain while playing, so quiet and loud recordings come out at
//! about the same volume.
//!
//! The rules follow Audacious (`apply_replay_gain` in its `output.cc`):
//! - "Track" uses each track's own gain; "Album" uses the album's gain, which keeps the
//!   loudness differences between songs of one album as the artist intended.
//! - If only one of the two gains is tagged, it is used for both.
//! - The pre-amp is added to every file's gain. ReplayGain aims quieter than most modern
//!   music is mastered, so a few dB of pre-amp brings everything back up evenly.
//! - Files without ReplayGain tags get the "untagged" gain instead of a tag value (plus the
//!   pre-amp), so they can be brought down to sit alongside tagged files.
//! - With clipping prevention on, the gain is lowered when it would push the loudest sample
//!   (the "peak") above full scale, which would otherwise be heard as distortion.
//! - Opus files have their own tags, `R128_TRACK_GAIN` and `R128_ALBUM_GAIN`. They are converted
//!   to ReplayGain values (see [`parse_r128_gain`]) and win over ordinary gain tags in the same
//!   file, because they are what the Opus standard asks for.

/// Which ReplayGain value to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReplayGainMode {
	/// Play files at their recorded level.
	#[default]
	Off,
	/// Use each track's own gain: every song comes out at about the same loudness.
	Track,
	/// Use the album's gain: whole albums match, songs within one keep their differences.
	Album,
}

/// The user's ReplayGain choices, sent to the engine with
/// [`Command::SetReplayGain`](crate::Command::SetReplayGain).
///
/// (No `Eq` here: `f32` can't promise it, because NaN is not equal to itself.)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayGainSettings {
	pub mode: ReplayGainMode,
	/// Lower the gain when it would make the track's peak clip.
	pub prevent_clipping: bool,
	/// Extra gain in dB added to every file (Audacious: "Amplify all files").
	pub preamp_db: f32,
	/// Gain in dB for files without ReplayGain tags, used in place of a tag value
	/// (Audacious: "Amplify untagged files").
	pub untagged_db: f32,
}

impl ReplayGainSettings {
	/// The pre-amp and untagged gain are kept within ±this many dB, so a mistyped settings file
	/// can't make playback painfully loud. Audacious's controls have the same range.
	pub const MAX_ADJUST_DB: f32 = 15.0;
}

impl Default for ReplayGainSettings {
	/// Off, with clipping prevention ready for when it is turned on, and no extra gain (as in
	/// Audacious).
	fn default() -> Self {
		Self {
			mode: ReplayGainMode::Off,
			prevent_clipping: true,
			preamp_db: 0.0,
			untagged_db: 0.0,
		}
	}
}

/// The ReplayGain values read from one file's tags. Each is `None` when the file doesn't
/// have that tag (or its value can't be read).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ReplayGainTags {
	/// Track gain in decibels, e.g. `-6.54`.
	pub track_gain: Option<f32>,
	/// Loudest sample of the track, where `1.0` is full scale.
	pub track_peak: Option<f32>,
	/// Album gain in decibels.
	pub album_gain: Option<f32>,
	/// Loudest sample of the whole album.
	pub album_peak: Option<f32>,
}

/// Which of a file's ReplayGain values came from the library's ReplayGain scan rather than the
/// file's tags: the track pair (gain and peak) and the album pair, separately, because a file
/// can have one pair tagged and the other measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeasuredParts {
	/// The track gain or track peak was measured.
	pub track: bool,
	/// The album gain or album peak was measured.
	pub album: bool,
}

impl ReplayGainTags {
	/// Fill in each value this file's tags lack from `measured` (values worked out by the
	/// library's ReplayGain scan). Tagged values are always kept. Returns which values were
	/// filled in.
	pub fn fill_missing(&mut self, measured: &ReplayGainTags) -> MeasuredParts {
		// Fills one value if it's empty and there is a measurement; says whether it did.
		fn fill(value: &mut Option<f32>, from: Option<f32>) -> bool {
			let filled = value.is_none() && from.is_some();
			if filled {
				*value = from;
			}
			filled
		}
		// `|` (not `||`) so both values are always filled, even when the first one was.
		let track = fill(&mut self.track_gain, measured.track_gain)
			| fill(&mut self.track_peak, measured.track_peak);
		let album = fill(&mut self.album_gain, measured.album_gain)
			| fill(&mut self.album_peak, measured.album_peak);
		MeasuredParts { track, album }
	}

	/// The number to multiply every sample by. Exactly `1.0` means "leave the samples alone".
	pub fn factor(&self, settings: ReplayGainSettings) -> f32 {
		self.applied(settings).map_or(1.0, |a| a.factor)
	}

	/// How ReplayGain treats this file with `settings`: which gain was picked, the pre-amp, and
	/// whether clipping prevention lowered the result. `None` when ReplayGain is off.
	pub fn applied(&self, settings: ReplayGainSettings) -> Option<AppliedGain> {
		// `?` inside this small closure means "no gain tag at all: give up and return None".
		let pick = || -> Option<(GainSource, f32, Option<f32>)> {
			match settings.mode {
				ReplayGainMode::Off => None,
				ReplayGainMode::Track => match self.track_gain {
					Some(gain) => {
						Some((GainSource::Track, gain, self.track_peak.or(self.album_peak)))
					}
					None => Some((
						GainSource::Album,
						self.album_gain?,
						self.album_peak.or(self.track_peak),
					)),
				},
				ReplayGainMode::Album => match self.album_gain {
					Some(gain) => {
						Some((GainSource::Album, gain, self.album_peak.or(self.track_peak)))
					}
					None => Some((
						GainSource::Track,
						self.track_gain?,
						self.track_peak.or(self.album_peak),
					)),
				},
			}
		};
		if settings.mode == ReplayGainMode::Off {
			return None;
		}
		let (source, gain_db, peak) = match pick() {
			Some(picked) => picked,
			// No gain tags: use the untagged gain. There is no peak to protect.
			None => (
				GainSource::Untagged,
				clamp_adjust(settings.untagged_db),
				None,
			),
		};

		let preamp_db = clamp_adjust(settings.preamp_db);
		let mut factor = db_to_factor(preamp_db + gain_db);
		let mut limited_by_peak = false;
		if settings.prevent_clipping
			&& let Some(peak) = peak.filter(|&p| p > 0.0)
			&& peak * factor > 1.0
		{
			factor = 1.0 / peak;
			limited_by_peak = true;
		}
		Some(AppliedGain {
			source,
			gain_db,
			preamp_db,
			limited_by_peak,
			factor,
		})
	}
}

/// Where the gain used for a track came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GainSource {
	/// The track's own gain.
	Track,
	/// The album's gain.
	Album,
	/// The file has no gain tag: the "untagged" setting was used instead.
	Untagged,
}

/// What ReplayGain does to one track, as worked out by [`ReplayGainTags::applied`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppliedGain {
	/// Which value `gain_db` is.
	pub source: GainSource,
	/// The gain picked, in dB (the untagged gain for [`GainSource::Untagged`]).
	pub gain_db: f32,
	/// The pre-amp added to it, in dB.
	pub preamp_db: f32,
	/// Clipping prevention lowered the result so the track's peak stays at full scale.
	pub limited_by_peak: bool,
	/// The number every sample is multiplied by.
	pub factor: f32,
}

impl AppliedGain {
	/// The final gain in dB (what `factor` is, after any clipping limit).
	pub fn total_db(&self) -> f32 {
		20.0 * self.factor.log10()
	}
}

/// Keep a user-chosen gain within ±[`ReplayGainSettings::MAX_ADJUST_DB`]. Anything that
/// isn't a number counts as 0 dB.
fn clamp_adjust(db: f32) -> f32 {
	if db.is_finite() {
		let max = ReplayGainSettings::MAX_ADJUST_DB;
		db.clamp(-max, max)
	} else {
		0.0
	}
}

/// Decibels to a linear multiplier: +6 dB is about ×2, -6 dB about ×0.5, 0 dB is ×1.
fn db_to_factor(db: f32) -> f32 {
	10f32.powf(db / 20.0)
}

/// Read a gain tag such as `-6.54 dB`, `+1.2 dB` or `-6.54`. `None` if it isn't a number.
pub fn parse_gain(text: &str) -> Option<f32> {
	let text = text.trim();
	// Drop a trailing "dB" in any letter case.
	let number = match text.len().checked_sub(2) {
		Some(cut) if text.is_char_boundary(cut) && text[cut..].eq_ignore_ascii_case("db") => {
			&text[..cut]
		}
		_ => text,
	};
	parse_finite(number)
}

/// How much louder ReplayGain 2.0 aims (-18 LUFS) than the Opus R128 tags do (-23 LUFS), in dB.
const R128_TO_REPLAY_GAIN_DB: f32 = 5.0;

/// Read an Opus `R128_TRACK_GAIN` or `R128_ALBUM_GAIN` tag as a ReplayGain value in dB. The tag
/// is a whole number of 1/256 dB, so `-2560` is -10 dB, which is -5 dB as ReplayGain. `None` if
/// it isn't a whole number in the range the standard (RFC 7845) allows, that of an `i16`.
pub fn parse_r128_gain(text: &str) -> Option<f32> {
	let steps: i16 = text.trim().parse().ok()?;
	Some(f32::from(steps) / 256.0 + R128_TO_REPLAY_GAIN_DB)
}

/// Read a peak tag such as `0.988547`. `None` if it isn't a positive number.
pub fn parse_peak(text: &str) -> Option<f32> {
	parse_finite(text).filter(|&p| p > 0.0)
}

/// A plain number, rejecting "inf" and "NaN" (which `f32::from_str` accepts).
fn parse_finite(text: &str) -> Option<f32> {
	let text = text.trim();
	let text = text.strip_prefix('+').unwrap_or(text);
	text.parse::<f32>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn on(mode: ReplayGainMode, prevent_clipping: bool) -> ReplayGainSettings {
		ReplayGainSettings {
			mode,
			prevent_clipping,
			..Default::default()
		}
	}

	/// Track mode, no clipping prevention, with the given pre-amp and untagged gain.
	fn adjusted(preamp_db: f32, untagged_db: f32) -> ReplayGainSettings {
		ReplayGainSettings {
			mode: ReplayGainMode::Track,
			prevent_clipping: false,
			preamp_db,
			untagged_db,
		}
	}

	fn close(a: f32, b: f32) -> bool {
		(a - b).abs() < 1e-4
	}

	#[test]
	fn reads_gain_tags_in_common_spellings() {
		assert_eq!(parse_gain("-6.54 dB"), Some(-6.54));
		assert_eq!(parse_gain("+1.20 dB"), Some(1.2));
		assert_eq!(parse_gain(" -3.00 DB "), Some(-3.0));
		assert_eq!(parse_gain("-3.00dB"), Some(-3.0));
		assert_eq!(parse_gain("2.5"), Some(2.5));
		assert_eq!(parse_gain("loud"), None);
		assert_eq!(parse_gain("inf dB"), None);
		assert_eq!(parse_gain(""), None);
	}

	#[test]
	fn reads_opus_r128_gain_tags() {
		assert_eq!(parse_r128_gain("0"), Some(5.0));
		assert_eq!(parse_r128_gain("-2560"), Some(-5.0));
		assert_eq!(parse_r128_gain(" +128 "), Some(5.5));
		assert_eq!(parse_r128_gain("-32768"), Some(-123.0));
		assert_eq!(parse_r128_gain("32768"), None, "out of range");
		assert_eq!(parse_r128_gain("-6.54 dB"), None, "not a whole number");
		assert_eq!(parse_r128_gain(""), None);
	}

	#[test]
	fn reads_peak_tags() {
		assert_eq!(parse_peak("0.988547"), Some(0.988547));
		assert_eq!(parse_peak("0"), None, "a zero peak would divide by zero");
		assert_eq!(parse_peak("-1"), None);
		assert_eq!(parse_peak("NaN"), None);
	}

	#[test]
	fn off_or_untagged_leaves_samples_alone() {
		let tags = ReplayGainTags {
			track_gain: Some(-6.0),
			..Default::default()
		};
		assert_eq!(tags.factor(on(ReplayGainMode::Off, true)), 1.0);
		let untagged = ReplayGainTags::default();
		assert_eq!(untagged.factor(on(ReplayGainMode::Track, true)), 1.0);
		assert_eq!(untagged.factor(on(ReplayGainMode::Album, true)), 1.0);
	}

	#[test]
	fn preamp_adds_to_the_tag_gain() {
		let tags = ReplayGainTags {
			track_gain: Some(-10.0),
			..Default::default()
		};
		// -10 dB + 4 dB = -6 dB.
		assert!(close(tags.factor(adjusted(4.0, 0.0)), 0.501_187));
	}

	#[test]
	fn untagged_files_get_the_untagged_gain_plus_the_preamp() {
		let untagged = ReplayGainTags::default();
		assert!(close(untagged.factor(adjusted(0.0, -6.0)), 0.501_187));
		// -10 dB untagged + 4 dB pre-amp = -6 dB.
		assert!(close(untagged.factor(adjusted(4.0, -10.0)), 0.501_187));
		// The untagged gain is ignored for files that do have tags.
		let tagged = ReplayGainTags {
			track_gain: Some(0.0),
			..Default::default()
		};
		assert_eq!(tagged.factor(adjusted(0.0, -6.0)), 1.0);
	}

	#[test]
	fn off_ignores_preamp_and_untagged_gain() {
		let settings = ReplayGainSettings {
			mode: ReplayGainMode::Off,
			..adjusted(6.0, -6.0)
		};
		assert_eq!(ReplayGainTags::default().factor(settings), 1.0);
	}

	#[test]
	fn clipping_prevention_also_caps_the_preamp() {
		let tags = ReplayGainTags {
			track_gain: Some(0.0),
			track_peak: Some(0.8),
			..Default::default()
		};
		let settings = ReplayGainSettings {
			prevent_clipping: true,
			..adjusted(6.0, 0.0)
		};
		assert!(close(tags.factor(settings), 1.25));
	}

	#[test]
	fn applied_says_which_gain_was_picked() {
		let both = ReplayGainTags {
			track_gain: Some(-6.0),
			album_gain: Some(-7.0),
			..Default::default()
		};
		let album = both.applied(on(ReplayGainMode::Album, false)).unwrap();
		assert_eq!((album.source, album.gain_db), (GainSource::Album, -7.0));
		// Only the album is tagged, but track gain was asked for: it falls back to the album's.
		let only_album = ReplayGainTags {
			album_gain: Some(-7.0),
			..Default::default()
		};
		let fallback = only_album
			.applied(on(ReplayGainMode::Track, false))
			.unwrap();
		assert_eq!(fallback.source, GainSource::Album);
		let none = ReplayGainTags::default();
		let untagged = none.applied(on(ReplayGainMode::Track, false)).unwrap();
		assert_eq!(untagged.source, GainSource::Untagged);
		assert!(both.applied(on(ReplayGainMode::Off, false)).is_none());
	}

	#[test]
	fn applied_reports_the_clipping_limit() {
		let tags = ReplayGainTags {
			track_gain: Some(0.0),
			track_peak: Some(0.8),
			..Default::default()
		};
		let limited = tags
			.applied(ReplayGainSettings {
				prevent_clipping: true,
				..adjusted(6.0, 0.0)
			})
			.unwrap();
		assert!(limited.limited_by_peak);
		assert!(close(limited.factor, 1.25));
		let free = tags.applied(adjusted(-6.0, 0.0)).unwrap();
		assert!(!free.limited_by_peak);
	}

	#[test]
	fn extreme_adjustments_are_kept_within_range() {
		let untagged = ReplayGainTags::default();
		// +100 dB from a mistyped file is treated as the +15 dB maximum.
		assert!(close(untagged.factor(adjusted(100.0, 0.0)), 5.623_413));
		assert!(close(untagged.factor(adjusted(0.0, -100.0)), 0.177_828));
		assert_eq!(untagged.factor(adjusted(f32::NAN, 0.0)), 1.0);
	}

	#[test]
	fn track_and_album_modes_pick_their_own_gain() {
		let tags = ReplayGainTags {
			track_gain: Some(-6.0),
			album_gain: Some(-12.0),
			..Default::default()
		};
		assert!(close(
			tags.factor(on(ReplayGainMode::Track, true)),
			0.501_187
		));
		assert!(close(
			tags.factor(on(ReplayGainMode::Album, true)),
			0.251_189
		));
	}

	#[test]
	fn fill_missing_keeps_tags_and_fills_the_gaps() {
		let measured = ReplayGainTags {
			track_gain: Some(-8.0),
			track_peak: Some(0.9),
			album_gain: Some(-7.0),
			album_peak: Some(1.0),
		};

		let both = MeasuredParts {
			track: true,
			album: true,
		};
		let mut untagged = ReplayGainTags::default();
		assert_eq!(untagged.fill_missing(&measured), both);
		assert_eq!(
			untagged, measured,
			"an untagged file takes every measured value"
		);

		let mut track_only = ReplayGainTags {
			track_gain: Some(-3.0),
			track_peak: Some(0.5),
			..Default::default()
		};
		assert_eq!(
			track_only.fill_missing(&measured),
			MeasuredParts {
				track: false,
				album: true
			},
			"only the album pair was measured"
		);
		assert_eq!(track_only.track_gain, Some(-3.0), "tag kept");
		assert_eq!(track_only.track_peak, Some(0.5), "tag kept");
		assert_eq!(track_only.album_gain, Some(-7.0), "filled in");
		assert_eq!(track_only.album_peak, Some(1.0), "filled in");

		let mut complete = measured;
		complete.track_gain = Some(-1.0);
		let before = complete;
		assert_eq!(
			complete.fill_missing(&measured),
			MeasuredParts::default(),
			"nothing missing"
		);
		assert_eq!(complete, before);

		let mut empty = ReplayGainTags::default();
		assert_eq!(
			empty.fill_missing(&ReplayGainTags::default()),
			MeasuredParts::default(),
			"nothing to fill from"
		);
		assert_eq!(empty, ReplayGainTags::default());
	}

	#[test]
	fn a_missing_gain_falls_back_to_the_other_one() {
		let track_only = ReplayGainTags {
			track_gain: Some(-6.0),
			..Default::default()
		};
		assert!(close(
			track_only.factor(on(ReplayGainMode::Album, true)),
			0.501_187
		));
		let album_only = ReplayGainTags {
			album_gain: Some(-12.0),
			..Default::default()
		};
		assert!(close(
			album_only.factor(on(ReplayGainMode::Track, true)),
			0.251_189
		));
	}

	#[test]
	fn clipping_prevention_caps_a_boost_at_the_peak() {
		// +6 dB would double the samples; a peak of 0.8 would then reach 1.6 and clip.
		let tags = ReplayGainTags {
			track_gain: Some(6.0),
			track_peak: Some(0.8),
			..Default::default()
		};
		assert!(close(tags.factor(on(ReplayGainMode::Track, true)), 1.25));
		assert!(close(
			tags.factor(on(ReplayGainMode::Track, false)),
			1.995_262
		));
	}

	#[test]
	fn clipping_prevention_uses_the_album_peak_in_album_mode() {
		let tags = ReplayGainTags {
			track_gain: Some(6.0),
			track_peak: Some(0.25),
			album_gain: Some(6.0),
			album_peak: Some(0.8),
		};
		// Track peak 0.25 × 2 = 0.5: fine. Album peak 0.8 × 2 = 1.6: capped.
		assert!(close(
			tags.factor(on(ReplayGainMode::Track, true)),
			1.995_262
		));
		assert!(close(tags.factor(on(ReplayGainMode::Album, true)), 1.25));
	}
}
