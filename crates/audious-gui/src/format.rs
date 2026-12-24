//! Text formatting shared by views.

use std::path::{Path, PathBuf};
use std::time::Duration;

use audious_core::equalizer::{self, BAND_FREQUENCIES};
use audious_core::signal::SHARED_OUTPUT;
use audious_core::{
	AppliedGain, ExclusiveInfo, GainSource, MeasuredParts, ReplayGainSettings, ReplayGainTags,
	SignalPath, TrackInfo,
};
use audious_library::Settings;
use audious_library::settings::ReplayGain;

use crate::state::NowPlaying;

// `time` (`2:52`) and `rate` (`44.1 kHz`) are shared with the terminal player.
pub use audious_core::display::{rate, time};

/// A track's length, like `4:12`, or `--:--` when it is unknown.
pub fn total_time(duration: Option<Duration>) -> String {
	duration.map(time).unwrap_or_else(|| "--:--".into())
}

/// Time left in the track, like `1:13`, or `None` when the length is unknown. The view draws
/// the minus sign separately, so the digits stay put when switching from the length. A
/// position past the end (rounding at the last moment) gives `0:00`.
pub fn remaining_time(position: Duration, duration: Option<Duration>) -> Option<String> {
	duration.map(|d| time(d.saturating_sub(position)))
}

/// `1939 kbit/s`.
pub fn bitrate(kbps: u32) -> String {
	format!("{kbps} kbit/s")
}

/// Where a track sits on its release, as a label and a value for the now-playing panel:
/// `("Track", "6 · Disc 1")`, `("Track", "6")`, or `("Disc", "2")` when only the disc is
/// tagged. `None` when neither number is known.
pub fn track_position(track: Option<u32>, disc: Option<u32>) -> Option<(&'static str, String)> {
	match (track, disc) {
		(Some(t), Some(d)) => Some(("Track", format!("{t} · Disc {d}"))),
		(Some(t), None) => Some(("Track", t.to_string())),
		(None, Some(d)) => Some(("Disc", d.to_string())),
		(None, None) => None,
	}
}

/// A file size: `850 bytes`, `512.0 KB`, `38.2 MB`, `1.40 GB`. Uses 1 KB = 1,000 bytes.
pub fn file_size(bytes: u64) -> String {
	const KB: f64 = 1_000.0;
	const MB: f64 = 1_000_000.0;
	const GB: f64 = 1_000_000_000.0;
	let b = bytes as f64;
	if b >= GB {
		format!("{:.2} GB", b / GB)
	} else if b >= MB {
		format!("{:.1} MB", b / MB)
	} else if b >= KB {
		format!("{:.1} KB", b / KB)
	} else {
		format!("{bytes} bytes")
	}
}

pub fn channels(n: u16) -> String {
	match n {
		1 => "mono".into(),
		2 => "stereo".into(),
		n => format!("{n} ch"),
	}
}

/// The track's format on one line: `FLAC · 24-bit · 88.2 kHz · 2686 kbit/s`. Parts the file
/// doesn't report (bit depth for lossy codecs, bitrate for an unknown length) are skipped. The
/// status bar and the Now Playing panel both use this, so change it here to change both.
pub fn track_format(info: &TrackInfo) -> String {
	let mut parts = vec![short_codec(&info.codec)];
	if let Some(bits) = info.spec.bits_per_sample {
		parts.push(format!("{bits}-bit"));
	}
	parts.push(rate(info.spec.sample_rate));
	if let Some(kbps) = info.bitrate_kbps {
		parts.push(bitrate(kbps));
	}
	parts.join(" · ")
}

/// `1,234,567`: a whole number with thousands separators.
pub fn thousands(n: u64) -> String {
	let digits = n.to_string();
	let mut out = String::new();
	for (i, c) in digits.chars().enumerate() {
		if i > 0 && (digits.len() - i).is_multiple_of(3) {
			out.push(',');
		}
		out.push(c);
	}
	out
}

/// `7,585,200 per channel (15,170,400 total)`; mono shows just the one number.
pub fn samples(frames: u64, channels: u16) -> String {
	if channels > 1 {
		format!(
			"{} per channel ({} total)",
			thousands(frames),
			thousands(frames * channels as u64)
		)
	} else {
		thousands(frames)
	}
}

/// The card's name without its ALSA device id: `ORA4 by Kanto (hw:CARD=3,DEV=0)` becomes
/// `ORA4 by Kanto`. Used where space is tight; the tooltip keeps the full text.
pub fn card_name(card: &str) -> &str {
	match card.rfind(" (hw:") {
		Some(i) => &card[..i],
		None => card,
	}
}

/// The first line of a message, for places with room for only one line (the status bar).
/// Some errors span two lines, e.g. "device is in use" followed by advice on fixing it.
pub fn first_line(message: &str) -> &str {
	message.lines().next().unwrap_or_default()
}

/// Short display name for symphonia's long codec names.
pub fn short_codec(long: &str) -> String {
	let l = long.to_lowercase();
	let short = if l.contains("flac") || l.contains("free lossless") {
		"FLAC"
	} else if l.contains("apple lossless") {
		"ALAC"
	} else if l.starts_with("wavpack") {
		"WavPack"
	} else if l.contains("monkey's audio") {
		"APE"
	} else if l.contains("true audio") {
		"TTA"
	} else if l.contains("adx") {
		"ADX"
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

/// Every piece of audio information we know about the playing track and how it reaches the
/// speakers, as `(label, value)` rows. Shown in the signal-path tooltip.
pub fn audio_details(
	now: &NowPlaying,
	exclusive: Option<&ExclusiveInfo>,
	volume: f32,
	music_roots: &[PathBuf],
) -> Vec<(&'static str, String)> {
	let info = &now.info;
	let out = &now.output;
	// The engine decides the status (see `audious_core::SignalPath`); we only show it.
	let mut rows = vec![("Status", now.path.to_string())];

	let short = short_codec(&info.codec);
	let codec = if short == info.codec {
		short
	} else {
		format!("{short} ({})", info.codec)
	};
	rows.push(("Codec", codec));
	rows.push(("Container", info.container.clone()));

	let mut source = vec![rate(info.spec.sample_rate)];
	if let Some(bits) = info.spec.bits_per_sample {
		source.push(format!("{bits}-bit"));
	}
	source.push(channels(info.spec.channels));
	rows.push(("Source", source.join(" · ")));
	if let Some(kbps) = info.bitrate_kbps {
		rows.push(("Bitrate", format!("{} (average)", bitrate(kbps))));
	}
	if let Some(d) = info.duration {
		rows.push(("Duration", time(d)));
	}
	if let Some(frames) = info.total_frames {
		rows.push(("Samples", samples(frames, info.spec.channels)));
	}
	replay_gain_rows(&mut rows, &info.replay_gain, info.replay_gain_measured);

	rows.push((
		"Output",
		format!(
			"{} · {}{} · {}",
			rate(out.sample_rate),
			out.sample_format,
			// 24-bit samples sent as 3 bytes each instead of 4 (some DACs only take that).
			if out.packed { " packed" } else { "" },
			channels(out.channels)
		),
	));
	rows.push(("Resampling", resampling_text(&now.path)));
	match exclusive {
		Some(x) => {
			rows.push(("Device", format!("exclusive: {}", x.card)));
			// Whether the kernel agrees the card runs at the rate and format shown under Output.
			rows.push(("Device check", now.path.device.to_string()));
		}
		None => rows.push(("Device", format!("shared ({SHARED_OUTPUT})"))),
	}
	rows.push((
		"Buffer",
		match out.period_frames {
			Some(frames) if out.sample_rate > 0 => format!(
				"{frames} frames ({:.1} ms)",
				frames as f64 * 1000.0 / out.sample_rate as f64
			),
			Some(frames) => format!("{frames} frames"),
			None => "driver default".into(),
		},
	));
	let percent = (volume * 100.0).round() as u32;
	let card_control = exclusive.and_then(|x| x.hardware_volume.as_deref());
	rows.push((
		"Volume",
		match card_control {
			_ if volume >= 1.0 => format!("{percent}%"),
			Some(_) if now.path.volume_scaled => format!(
				"{percent}% (sound card at its lowest, software does the rest: not bit-perfect)"
			),
			Some(name) => format!("{percent}% (sound card's {name} control, samples untouched)"),
			None => format!("{percent}% (scales samples, not bit-perfect)"),
		},
	));
	rows.push(("File", library_path(&info.path, music_roots)));
	rows
}

/// Who resamples this track and to what rate: Audious, the sound server after it, both or nobody.
fn resampling_text(path: &SignalPath) -> String {
	let ours = path
		.resampling
		.map(|(from, to)| format!("{} → {}", rate(from), rate(to)));
	let server = path
		.server_resampling
		.map(|(from, to)| format!("{} → {} by {SHARED_OUTPUT}", rate(from), rate(to)));
	match (ours, server) {
		(Some(ours), Some(server)) => format!("{ours}, then {server}"),
		(Some(text), None) | (None, Some(text)) => text,
		(None, None) => "none".into(),
	}
}

/// One row per sound effect that is changing this track, with its settings, as `(label, value)`
/// rows. The engine decides which effects are active (`path`); `settings` supplies the details,
/// and `gain` is what the engine was told about ReplayGain (see `AppState::replay_gain`).
/// Empty when no effect is active.
pub fn effect_rows(
	path: &SignalPath,
	settings: &Settings,
	gain: ReplayGainSettings,
	tags: &ReplayGainTags,
) -> Vec<(&'static str, String)> {
	let mut rows = Vec::new();
	if path.replay_gain {
		let mode = match settings.replay_gain {
			ReplayGain::Off => "off",
			ReplayGain::Track => "track gain",
			ReplayGain::Album => "release gain",
			ReplayGain::Automatic => "automatic (release, track when shuffling several)",
		};
		let mut text = format!(
			"{mode} · pre-amp {:+.1} dB · untagged {:+.1} dB",
			settings.replay_gain_preamp_db, settings.replay_gain_untagged_db
		);
		if settings.replay_gain_prevent_clipping {
			text.push_str(" · prevents clipping");
		}
		rows.push(("Gain mode", text));
		if let Some(applied) = tags.applied(gain) {
			rows.push(("Gain applied", applied_gain_text(&applied)));
		}
	}
	if path.equalizer {
		rows.push(("Equalizer", equalizer_text(settings)));
	}
	if path.extra_stereo {
		rows.push((
			"Extra stereo",
			format!("intensity {:.1}", settings.extra_stereo_intensity),
		));
	}
	if path.mono {
		rows.push(("Mono", "left and right averaged".into()));
	}
	if path.background_music {
		rows.push(("Background", "even volume (background music)".into()));
	}
	if path.limiter {
		rows.push(("Limiter", "on".into()));
	}
	if path.crossfade {
		rows.push(("Crossfade", format!("{} s", settings.crossfade_seconds)));
	}
	rows
}

/// What ReplayGain does to this track, e.g.
/// `release gain -7.29 dB + pre-amp +0.0 dB = -7.29 dB`. Says so when the file had no tag
/// (the untagged gain is used) or when clipping prevention lowered the result.
fn applied_gain_text(applied: &AppliedGain) -> String {
	let source = match applied.source {
		GainSource::Track => "track gain",
		GainSource::Album => "release gain",
		GainSource::Untagged => "untagged gain",
	};
	let mut text = format!(
		"{source} {:+.2} dB + pre-amp {:+.1} dB",
		applied.gain_db, applied.preamp_db
	);
	if applied.limited_by_peak {
		text.push_str(&format!(
			" · lowered by clipping prevention to {:+.2} dB",
			applied.total_db()
		));
	} else {
		text.push_str(&format!(" = {:+.2} dB", applied.total_db()));
	}
	text
}

/// The equalizer's preset name (or "custom"), preamp and every band, e.g.
/// `Rock · automatic preamp -5.1 dB · 31 Hz +6.0 · 62 Hz +5.0 · ...`.
fn equalizer_text(settings: &Settings) -> String {
	// The gains as the engine gets them (a settings file may list too few bands).
	let eq = crate::state::engine_equalizer(settings);
	let gains = eq.gains_db;
	let preset = equalizer::matching_preset(&gains).map_or("custom", |p| p.name);
	let bands: Vec<String> = BAND_FREQUENCIES
		.iter()
		.zip(gains)
		.map(|(hz, db)| format!("{} {db:+.1}", band_name(*hz)))
		.collect();
	format!(
		"{preset} · {}preamp {:+.1} dB · {}",
		if settings.equalizer_auto_preamp() {
			"automatic "
		} else {
			""
		},
		eq.preamp_db,
		bands.join(" · ")
	)
}

/// `31 Hz`, or `1 kHz` from 1000 Hz up.
fn band_name(hz: f32) -> String {
	if hz >= 1000.0 {
		format!("{} kHz", hz / 1000.0)
	} else {
		format!("{hz} Hz")
	}
}

/// Put the effect rows (see [`effect_rows`]) into the audio details just before the "Output"
/// row, so they read as what happens to the samples on their way there.
pub fn add_effect_rows(
	rows: &mut Vec<(&'static str, String)>,
	effects: Vec<(&'static str, String)>,
) {
	let at = rows
		.iter()
		.position(|(label, _)| *label == "Output")
		.unwrap_or(rows.len());
	rows.splice(at..at, effects);
}

/// `path` shown from its library folder's name down, e.g. `Music/Artist/Album/01.flac`, so
/// the library is clear when several are added. With several matching folders the deepest one
/// wins. A file in none of the folders is shown in full.
fn library_path(path: &Path, music_roots: &[PathBuf]) -> String {
	let best = music_roots
		.iter()
		.filter(|root| path.starts_with(root))
		.max_by_key(|root| root.components().count());
	match best {
		Some(root) => {
			// A root such as `/` has no name; then only the relative part is left to show.
			let name = root.file_name().map(Path::new).unwrap_or(Path::new(""));
			let relative = path.strip_prefix(root).unwrap_or(path);
			name.join(relative).display().to_string()
		}
		None => path.display().to_string(),
	}
}

/// The file's ReplayGain values: a "Track gain" and a "Release gain" row when it has them, or
/// one "ReplayGain" row saying it has none. A row whose values came from the library's
/// ReplayGain scan rather than the file's tags ends in "(measured)".
fn replay_gain_rows(
	rows: &mut Vec<(&'static str, String)>,
	values: &ReplayGainTags,
	measured: MeasuredParts,
) {
	let track = gain_and_peak(values.track_gain, values.track_peak);
	let album = gain_and_peak(values.album_gain, values.album_peak);
	if track.is_none() && album.is_none() {
		rows.push(("ReplayGain", "not tagged or measured".into()));
		return;
	}
	let mark = |text: String, was_measured: bool| {
		if was_measured {
			format!("{text} (measured)")
		} else {
			text
		}
	};
	if let Some(text) = track {
		rows.push(("Track gain", mark(text, measured.track)));
	}
	if let Some(text) = album {
		rows.push(("Release gain", mark(text, measured.album)));
	}
}

/// `-6.54 dB · peak 0.988547`. The gain always shows its sign, as ReplayGain tags do. `None`
/// when neither value is tagged.
fn gain_and_peak(gain_db: Option<f32>, peak: Option<f32>) -> Option<String> {
	let gain = gain_db.map(|db| format!("{db:+.2} dB"));
	let peak = peak.map(|p| format!("peak {p:.6}"));
	match (gain, peak) {
		(Some(gain), Some(peak)) => Some(format!("{gain} · {peak}")),
		(gain, peak) => gain.or(peak),
	}
}

/// How the signal-path label is colored. Only real bit-perfect playback gets the "all good"
/// color, so shared output never looks like a guarantee it can't give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathTone {
	/// The file reaches the DAC bit for bit (exclusive mode, nothing changed). Green.
	BitPerfect,
	/// Audious changes nothing, but it can't promise more: the sound server in between may
	/// still mix or resample (shared output), or the file is lossy to begin with. Neutral.
	Untouched,
	/// Audious changes the audio (resampling, volume, effects, ...). Amber.
	Altered,
}

/// The [`PathTone`] for `path`.
pub fn path_tone(path: &SignalPath) -> PathTone {
	if path.is_bit_perfect() {
		PathTone::BitPerfect
	} else if path.is_unaltered() {
		PathTone::Untouched
	} else {
		PathTone::Altered
	}
}

/// The signal-path label cut into its parts at the " · " separators, with the separator kept
/// at the end of every part but the last (`["ReplayGain ·", "extra stereo"]`). The Now Playing
/// dock lays the parts out so that a long label wraps between parts, never in the middle of one.
pub fn signal_path_parts(label: &str) -> Vec<String> {
	let mut parts: Vec<String> = label.split(" · ").map(str::to_string).collect();
	let last = parts.len() - 1;
	for part in &mut parts[..last] {
		part.push_str(" ·");
	}
	parts
}

/// The order a locale writes dates in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
	/// 12/31/2024 (United States).
	MonthDayYear,
	/// 31/12/2024 (most of the world).
	DayMonthYear,
	/// 2024/12/31 (Japan, China, Korea, Sweden and others).
	YearMonthDay,
}

/// The date order of the computer's locale, read from `LC_ALL`, `LC_TIME` or `LANG` (the first
/// one that is set, as the system does). Month/day/year when none is set or it isn't
/// recognised.
pub fn date_order() -> DateOrder {
	["LC_ALL", "LC_TIME", "LANG"]
		.iter()
		.filter_map(|name| std::env::var(name).ok())
		.find(|value| !value.is_empty())
		.and_then(|locale| date_order_for_locale(&locale))
		.unwrap_or(DateOrder::MonthDayYear)
}

/// The date order for a locale name like `en_GB.UTF-8`, or `None` for the plain `C`/`POSIX`
/// locale and for names that don't look like a language.
fn date_order_for_locale(locale: &str) -> Option<DateOrder> {
	// `en_GB.UTF-8@euro` -> `en_GB`
	let name = locale.split(['.', '@']).next()?;
	let (language, territory) = name.split_once('_').unwrap_or((name, ""));
	if language.len() < 2 || !language.chars().all(|c| c.is_ascii_lowercase()) {
		return None; // "C", "POSIX", or something else
	}
	Some(match (language, territory) {
		("en", "US") => DateOrder::MonthDayYear,
		("en", "CA") => DateOrder::YearMonthDay,
		("ja" | "zh" | "ko" | "hu" | "lt" | "sv", _) => DateOrder::YearMonthDay,
		_ => DateOrder::DayMonthYear,
	})
}

/// When a track was played, like `12/31/2024 18:05`: the date in `order`, then the 24-hour
/// time, in the computer's time zone. `played_at` is seconds since 1 January 1970 (UTC).
pub fn history_stamp(played_at: u64, order: DateOrder) -> String {
	stamp_for(crate::clock::local_datetime(played_at), order)
}

fn stamp_for(t: crate::clock::LocalDateTime, order: DateOrder) -> String {
	let date = match order {
		DateOrder::MonthDayYear => format!("{:02}/{:02}/{}", t.month, t.day, t.year),
		DateOrder::DayMonthYear => format!("{:02}/{:02}/{}", t.day, t.month, t.year),
		DateOrder::YearMonthDay => format!("{}/{:02}/{:02}", t.year, t.month, t.day),
	};
	format!("{date} {:02}:{:02}", t.hour, t.minute)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::state::engine_replay_gain;

	#[test]
	fn history_stamp_follows_the_date_order() {
		let t = crate::clock::LocalDateTime {
			year: 2024,
			month: 3,
			day: 9,
			hour: 7,
			minute: 5,
		};
		assert_eq!(stamp_for(t, DateOrder::MonthDayYear), "03/09/2024 07:05");
		assert_eq!(stamp_for(t, DateOrder::DayMonthYear), "09/03/2024 07:05");
		assert_eq!(stamp_for(t, DateOrder::YearMonthDay), "2024/03/09 07:05");
	}

	#[test]
	fn locale_names_pick_a_date_order() {
		let order = date_order_for_locale;
		assert_eq!(order("en_US.UTF-8"), Some(DateOrder::MonthDayYear));
		assert_eq!(order("en_GB.UTF-8"), Some(DateOrder::DayMonthYear));
		assert_eq!(order("en_CA"), Some(DateOrder::YearMonthDay));
		assert_eq!(order("de_DE@euro"), Some(DateOrder::DayMonthYear));
		assert_eq!(order("ja_JP.UTF-8"), Some(DateOrder::YearMonthDay));
		assert_eq!(order("sv_SE.UTF-8"), Some(DateOrder::YearMonthDay));
		// No real locale: the caller falls back to month/day/year.
		assert_eq!(order("C"), None);
		assert_eq!(order("POSIX"), None);
		assert_eq!(order("C.UTF-8"), None);
		assert_eq!(order(""), None);
	}
	use audious_core::{DeviceCheck, OutputFormat, SignalPath, StreamSpec};

	#[test]
	fn signal_path_parts_keep_each_separator_with_the_part_before_it() {
		assert_eq!(signal_path_parts("bit-perfect"), ["bit-perfect"]);
		assert_eq!(
			signal_path_parts("ReplayGain · extra stereo · otherwise bit-perfect"),
			["ReplayGain ·", "extra stereo ·", "otherwise bit-perfect"]
		);
		// A part is never split, even when it has spaces of its own.
		assert_eq!(
			signal_path_parts("resampling 44.1 → 96 kHz"),
			["resampling 44.1 → 96 kHz"]
		);
	}

	#[test]
	fn first_line_keeps_only_the_first_line() {
		let busy = "/music/song.flac: ORA4 by Kanto is in use.\n  Stop other apps playing to it";
		assert_eq!(
			first_line(busy),
			"/music/song.flac: ORA4 by Kanto is in use."
		);
		assert_eq!(first_line("file not found"), "file not found");
		assert_eq!(first_line(""), "");
	}

	#[test]
	fn card_name_drops_device_id() {
		assert_eq!(
			card_name("ORA4 by Kanto (hw:CARD=3,DEV=0)"),
			"ORA4 by Kanto"
		);
		assert_eq!(card_name("Card (rev 2) (hw:CARD=1,DEV=0)"), "Card (rev 2)");
		assert_eq!(card_name("USB DAC"), "USB DAC");
	}

	#[test]
	fn file_size_picks_a_readable_unit() {
		assert_eq!(file_size(850), "850 bytes");
		assert_eq!(file_size(512_000), "512.0 KB");
		assert_eq!(file_size(38_212_345), "38.2 MB");
		assert_eq!(file_size(1_400_000_000), "1.40 GB");
	}

	#[test]
	fn track_position_shows_whichever_numbers_are_tagged() {
		assert_eq!(
			track_position(Some(6), Some(1)),
			Some(("Track", "6 · Disc 1".to_string()))
		);
		assert_eq!(
			track_position(Some(6), None),
			Some(("Track", "6".to_string()))
		);
		assert_eq!(
			track_position(None, Some(2)),
			Some(("Disc", "2".to_string()))
		);
		assert_eq!(track_position(None, None), None);
	}

	#[test]
	fn track_format_skips_what_the_file_does_not_report() {
		let mut info = flac_now(clean_path(false), None).info;
		assert_eq!(
			track_format(&info),
			"FLAC · 16-bit · 44.1 kHz · 1411 kbit/s"
		);
		info.bitrate_kbps = None;
		assert_eq!(track_format(&info), "FLAC · 16-bit · 44.1 kHz");
		info.spec.bits_per_sample = None;
		assert_eq!(track_format(&info), "FLAC · 44.1 kHz");
	}

	#[test]
	fn formats() {
		assert_eq!(time(Duration::from_secs(172)), "2:52");
		assert_eq!(time(Duration::from_secs(3723)), "1:02:03");
		assert_eq!(rate(44_100), "44.1 kHz");
		assert_eq!(rate(192_000), "192 kHz");
		assert_eq!(short_codec("MPEG Audio Layer 3"), "MP3");
		assert_eq!(short_codec("WavPack (lossy)"), "WavPack");
		assert_eq!(short_codec("Monkey's Audio"), "APE");
		assert_eq!(short_codec("True Audio"), "TTA");
		assert_eq!(short_codec("Shorten"), "Shorten");
		assert_eq!(short_codec("CRI ADX"), "ADX");
		assert_eq!(thousands(0), "0");
		assert_eq!(thousands(999), "999");
		assert_eq!(thousands(1_000), "1,000");
		assert_eq!(thousands(7_585_200), "7,585,200");
		assert_eq!(samples(44_100, 1), "44,100");
		assert_eq!(bitrate(1939), "1939 kbit/s");
		assert_eq!(total_time(Some(Duration::from_secs(252))), "4:12");
		assert_eq!(total_time(None), "--:--");
		let len = Some(Duration::from_secs(265));
		assert_eq!(
			remaining_time(Duration::from_secs(192), len).as_deref(),
			Some("1:13")
		);
		assert_eq!(remaining_time(Duration::ZERO, len).as_deref(), Some("4:25"));
		assert_eq!(
			remaining_time(Duration::from_secs(300), len).as_deref(),
			Some("0:00")
		);
		assert_eq!(remaining_time(Duration::from_secs(10), None), None);
	}

	#[test]
	fn only_bit_perfect_paths_get_the_bit_perfect_tone() {
		assert_eq!(path_tone(&clean_path(true)), PathTone::BitPerfect);
		assert_eq!(
			path_tone(&clean_path(false)),
			PathTone::Untouched,
			"shared output: lossless to the sound server, not bit-perfect"
		);
		let lossy = SignalPath {
			lossy_source: true,
			..clean_path(true)
		};
		assert_eq!(path_tone(&lossy), PathTone::Untouched, "lossy source");
		let resampled = SignalPath {
			resampling: Some((44_100, 48_000)),
			..clean_path(false)
		};
		assert_eq!(path_tone(&resampled), PathTone::Altered);
		let quieter = SignalPath {
			volume_scaled: true,
			..clean_path(true)
		};
		assert_eq!(path_tone(&quieter), PathTone::Altered);
	}

	/// A signal path that changes nothing: lossless file, native rate, full volume. In exclusive
	/// mode the kernel has confirmed the card's settings.
	fn clean_path(exclusive: bool) -> SignalPath {
		SignalPath {
			lossy_source: false,
			resampling: None,
			reduced_precision: None,
			dropped_channels: None,
			volume_scaled: false,
			replay_gain: false,
			equalizer: false,
			extra_stereo: false,
			mono: false,
			background_music: false,
			limiter: false,
			crossfade: false,
			server_resampling: None,
			exclusive,
			device: if exclusive {
				DeviceCheck::Confirmed
			} else {
				DeviceCheck::Unverified
			},
		}
	}

	fn flac_now(path: SignalPath, period_frames: Option<u32>) -> NowPlaying {
		NowPlaying {
			index: 0,
			info: audious_core::TrackInfo {
				path: "/music/a.flac".into(),
				container: "FLAC".into(),
				codec: "Free Lossless Audio Codec".into(),
				lossless: true,
				spec: StreamSpec {
					sample_rate: 44_100,
					channels: 2,
					bits_per_sample: Some(16),
				},
				duration: Some(Duration::from_secs(172)),
				total_frames: Some(7_585_200),
				bitrate_kbps: Some(1411),
				title: None,
				artist: None,
				album: None,
				tags: vec![],
				replay_gain: Default::default(),
				replay_gain_measured: Default::default(),
			},
			output: OutputFormat {
				sample_rate: 44_100,
				channels: 2,
				sample_format: audious_core::output::SampleFormat::I32,
				period_frames,
				check: path.device,
				packed: false,
			},
			path,
		}
	}

	/// Looks up one row's value by its label.
	fn row<'a>(rows: &'a [(&'static str, String)], label: &str) -> Option<&'a str> {
		rows.iter()
			.find(|(l, _)| *l == label)
			.map(|(_, v)| v.as_str())
	}

	#[test]
	fn audio_details_exclusive_bit_perfect() {
		let card = ExclusiveInfo {
			card: "USB DAC".into(),
			name: "USB DAC".into(),
			hardware_volume: None,
		};
		let rows = audio_details(
			&flac_now(clean_path(true), Some(882)),
			Some(&card),
			1.0,
			&[],
		);
		assert_eq!(row(&rows, "Status"), Some("bit-perfect"));
		assert_eq!(
			row(&rows, "Codec"),
			Some("FLAC (Free Lossless Audio Codec)")
		);
		assert_eq!(row(&rows, "Source"), Some("44.1 kHz · 16-bit · stereo"));
		assert_eq!(row(&rows, "Bitrate"), Some("1411 kbit/s (average)"));
		assert_eq!(row(&rows, "Duration"), Some("2:52"));
		assert_eq!(
			row(&rows, "Samples"),
			Some("7,585,200 per channel (15,170,400 total)")
		);
		assert_eq!(row(&rows, "Resampling"), Some("none"));
		assert_eq!(row(&rows, "Device"), Some("exclusive: USB DAC"));
		// Named for who checked: the kernel's ALSA driver on Linux, Core Audio on macOS.
		let checked_by = if cfg!(target_os = "macos") {
			"confirmed by Core Audio"
		} else if cfg!(target_os = "windows") {
			"confirmed by Windows"
		} else {
			"confirmed by ALSA"
		};
		assert_eq!(row(&rows, "Device check"), Some(checked_by));
		assert_eq!(row(&rows, "Buffer"), Some("882 frames (20.0 ms)"));
		assert_eq!(row(&rows, "Volume"), Some("100%"));
		assert_eq!(row(&rows, "File"), Some("/music/a.flac"));
	}

	#[test]
	fn library_path_starts_at_its_library_folder_name() {
		let roots = [PathBuf::from("/other"), PathBuf::from("/music")];
		let path = Path::new("/music/Artist/Album/01.flac");
		// Windows puts its own separator after the folder's name.
		let shown = if cfg!(target_os = "windows") {
			"music\\Artist/Album/01.flac"
		} else {
			"music/Artist/Album/01.flac"
		};
		assert_eq!(library_path(path, &roots), shown);
	}

	#[test]
	fn library_path_keeps_full_path_outside_the_library() {
		let roots = [PathBuf::from("/music")];
		let path = Path::new("/elsewhere/a.flac");
		assert_eq!(library_path(path, &roots), "/elsewhere/a.flac");
	}

	#[test]
	fn library_path_prefers_the_deepest_folder() {
		let roots = [PathBuf::from("/music"), PathBuf::from("/music/Jazz")];
		let path = Path::new("/music/Jazz/a.flac");
		let shown = if cfg!(target_os = "windows") {
			"Jazz\\a.flac"
		} else {
			"Jazz/a.flac"
		};
		assert_eq!(library_path(path, &roots), shown);
	}

	#[test]
	fn audio_details_shared_resampled_quiet() {
		let path = SignalPath {
			resampling: Some((44_100, 48_000)),
			volume_scaled: true,
			..clean_path(false)
		};
		let rows = audio_details(&flac_now(path, None), None, 0.5, &[]);
		assert_eq!(row(&rows, "Status"), Some("resampling 44.1 kHz → 48 kHz"));
		assert_eq!(row(&rows, "Resampling"), Some("44.1 kHz → 48 kHz"));
		let shared = format!("shared ({SHARED_OUTPUT})");
		assert_eq!(row(&rows, "Device"), Some(shared.as_str()));
		assert_eq!(row(&rows, "Device check"), None, "exclusive mode only");
		assert_eq!(row(&rows, "Buffer"), Some("driver default"));
		assert_eq!(
			row(&rows, "Volume"),
			Some("50% (scales samples, not bit-perfect)")
		);
	}

	#[test]
	fn audio_details_name_the_sound_server_when_it_resamples() {
		let mut path = SignalPath {
			server_resampling: Some((44_100, 48_000)),
			..clean_path(false)
		};
		let rows = audio_details(&flac_now(path, None), None, 1.0, &[]);
		let by_server = format!("44.1 kHz → 48 kHz by {SHARED_OUTPUT}");
		assert_eq!(row(&rows, "Resampling"), Some(by_server.as_str()));

		path.resampling = Some((96_000, 44_100));
		assert_eq!(
			resampling_text(&path),
			format!("96 kHz → 44.1 kHz, then {by_server}")
		);
	}

	/// Exclusive mode below full volume: the Status row must not say "bit-perfect" while the
	/// Volume row says the opposite.
	#[test]
	fn audio_details_exclusive_quiet_is_not_bit_perfect() {
		let card = ExclusiveInfo {
			card: "USB DAC".into(),
			name: "USB DAC".into(),
			hardware_volume: None,
		};
		let path = SignalPath {
			volume_scaled: true,
			..clean_path(true)
		};
		let rows = audio_details(&flac_now(path, None), Some(&card), 0.5, &[]);
		assert_eq!(row(&rows, "Status"), Some("volume scaled"));
		assert_eq!(
			row(&rows, "Volume"),
			Some("50% (scales samples, not bit-perfect)")
		);
	}

	/// Exclusive mode on a card with its own volume control: below 100% the card turns it
	/// down, so playback stays bit-perfect and the Volume row says why.
	#[test]
	fn audio_details_exclusive_card_volume_stays_bit_perfect() {
		let card = ExclusiveInfo {
			card: "USB speakers".into(),
			name: "USB speakers".into(),
			hardware_volume: Some("PCM".into()),
		};
		let rows = audio_details(&flac_now(clean_path(true), None), Some(&card), 0.5, &[]);
		assert_eq!(row(&rows, "Status"), Some("bit-perfect"));
		assert_eq!(
			row(&rows, "Volume"),
			Some("50% (sound card's PCM control, samples untouched)")
		);

		// Below the card's range, software does the rest and the engine says so.
		let path = SignalPath {
			volume_scaled: true,
			..clean_path(true)
		};
		let rows = audio_details(&flac_now(path, None), Some(&card), 0.01, &[]);
		assert_eq!(row(&rows, "Status"), Some("volume scaled"));
		assert_eq!(
			row(&rows, "Volume"),
			Some("1% (sound card at its lowest, software does the rest: not bit-perfect)")
		);
	}

	#[test]
	fn audio_details_shows_replay_gain_tags() {
		let mut now = flac_now(clean_path(false), None);
		now.info.replay_gain = ReplayGainTags {
			track_gain: Some(-6.54),
			track_peak: Some(0.988547),
			album_gain: Some(1.2),
			album_peak: Some(1.0),
		};
		let rows = audio_details(&now, None, 1.0, &[]);
		assert_eq!(row(&rows, "Track gain"), Some("-6.54 dB · peak 0.988547"));
		assert_eq!(row(&rows, "Release gain"), Some("+1.20 dB · peak 1.000000"));
		assert_eq!(row(&rows, "ReplayGain"), None, "only for untagged files");
	}

	#[test]
	fn audio_details_untagged_file_says_so() {
		let rows = audio_details(&flac_now(clean_path(false), None), None, 1.0, &[]);
		assert_eq!(row(&rows, "ReplayGain"), Some("not tagged or measured"));
		assert_eq!(row(&rows, "Track gain"), None);
		assert_eq!(row(&rows, "Release gain"), None);
	}

	#[test]
	fn audio_details_track_gain_only() {
		let mut now = flac_now(clean_path(false), None);
		now.info.replay_gain.track_gain = Some(-3.0);
		let rows = audio_details(&now, None, 1.0, &[]);
		assert_eq!(row(&rows, "Track gain"), Some("-3.00 dB"));
		assert_eq!(row(&rows, "Release gain"), None);
	}

	#[test]
	fn audio_details_marks_measured_values() {
		let mut now = flac_now(clean_path(false), None);
		now.info.replay_gain = ReplayGainTags {
			track_gain: Some(-8.6),
			track_peak: Some(0.991203),
			album_gain: Some(-7.25),
			album_peak: Some(1.0),
		};
		now.info.replay_gain_measured = MeasuredParts {
			track: true,
			album: true,
		};
		let rows = audio_details(&now, None, 1.0, &[]);
		assert_eq!(
			row(&rows, "Track gain"),
			Some("-8.60 dB · peak 0.991203 (measured)")
		);
		assert_eq!(
			row(&rows, "Release gain"),
			Some("-7.25 dB · peak 1.000000 (measured)")
		);
	}

	/// A file tagged with only a track gain gets its album gain from the scan: only the album
	/// row says "(measured)".
	#[test]
	fn audio_details_marks_only_the_measured_row() {
		let mut now = flac_now(clean_path(false), None);
		now.info.replay_gain = ReplayGainTags {
			track_gain: Some(-3.0),
			track_peak: None,
			album_gain: Some(-4.0),
			album_peak: None,
		};
		now.info.replay_gain_measured = MeasuredParts {
			track: false,
			album: true,
		};
		let rows = audio_details(&now, None, 1.0, &[]);
		assert_eq!(row(&rows, "Track gain"), Some("-3.00 dB"), "from the tags");
		assert_eq!(row(&rows, "Release gain"), Some("-4.00 dB (measured)"));
	}

	/// The kernel reports the card running with other settings than requested.
	#[test]
	fn audio_details_device_mismatch() {
		let card = ExclusiveInfo {
			card: "USB DAC".into(),
			name: "USB DAC".into(),
			hardware_volume: None,
		};
		let path = SignalPath {
			device: DeviceCheck::Mismatch,
			..clean_path(true)
		};
		let rows = audio_details(&flac_now(path, None), Some(&card), 1.0, &[]);
		assert_eq!(row(&rows, "Status"), Some("device mismatch"));
		assert_eq!(
			row(&rows, "Device check"),
			Some("MISMATCH: the card is not running at these settings")
		);
	}

	#[test]
	fn effect_rows_empty_when_no_effect_is_active() {
		let rows = effect_rows(
			&clean_path(true),
			&Settings::default(),
			ReplayGainSettings::default(),
			&ReplayGainTags::default(),
		);
		assert!(rows.is_empty());
	}

	#[test]
	fn effect_rows_describe_each_active_effect() {
		let settings = Settings {
			equalizer_preamp_db: -3.0,
			equalizer_gains_db: vec![6.0],
			extra_stereo_intensity: 3.5,
			crossfade_seconds: 8,
			..Settings::default()
		};
		let path = SignalPath {
			equalizer: true,
			extra_stereo: true,
			crossfade: true,
			..clean_path(true)
		};
		let rows = effect_rows(
			&path,
			&settings,
			engine_replay_gain(&settings, false),
			&ReplayGainTags::default(),
		);
		let eq = row(&rows, "Equalizer").expect("equalizer row");
		assert!(eq.starts_with("custom · preamp -3.0 dB · 31 Hz +6.0 · 62 Hz +0.0"));
		assert!(eq.contains("16 kHz +0.0"));
		let automatic = Settings {
			equalizer_preamp_auto: Some(true),
			..settings.clone()
		};
		let rows = effect_rows(
			&path,
			&automatic,
			engine_replay_gain(&automatic, false),
			&ReplayGainTags::default(),
		);
		let eq = row(&rows, "Equalizer").expect("equalizer row");
		assert!(eq.starts_with("custom · automatic preamp -6.0 dB · 31 Hz +6.0"));
		let rows = effect_rows(
			&path,
			&settings,
			engine_replay_gain(&settings, false),
			&ReplayGainTags::default(),
		);
		assert_eq!(row(&rows, "Extra stereo"), Some("intensity 3.5"));
		assert_eq!(row(&rows, "Crossfade"), Some("8 s"));
		assert_eq!(row(&rows, "Limiter"), None, "inactive effects stay out");
	}

	/// Release gain picked, no clipping: the sum is shown.
	#[test]
	fn effect_rows_show_the_gain_applied() {
		let settings = Settings {
			replay_gain: ReplayGain::Album,
			..Settings::default()
		};
		let path = SignalPath {
			replay_gain: true,
			..clean_path(true)
		};
		let tags = ReplayGainTags {
			track_gain: Some(-6.48),
			track_peak: Some(0.5),
			album_gain: Some(-7.29),
			album_peak: Some(0.5),
		};
		let rows = effect_rows(
			&path,
			&settings,
			engine_replay_gain(&settings, false),
			&tags,
		);
		assert_eq!(
			row(&rows, "Gain applied"),
			Some("release gain -7.29 dB + pre-amp +0.0 dB = -7.29 dB")
		);
	}

	/// A peak above full scale makes clipping prevention lower the gain.
	#[test]
	fn effect_rows_say_when_clipping_prevention_lowered_the_gain() {
		let settings = Settings {
			replay_gain: ReplayGain::Track,
			replay_gain_preamp_db: 6.0,
			..Settings::default()
		};
		let path = SignalPath {
			replay_gain: true,
			..clean_path(true)
		};
		let tags = ReplayGainTags {
			track_gain: Some(0.0),
			track_peak: Some(0.8),
			..Default::default()
		};
		let rows = effect_rows(
			&path,
			&settings,
			engine_replay_gain(&settings, false),
			&tags,
		);
		assert_eq!(
			row(&rows, "Gain applied"),
			Some(
				"track gain +0.00 dB + pre-amp +6.0 dB · lowered by clipping prevention to +1.94 dB"
			)
		);
	}

	/// No tags: the untagged gain stands in.
	#[test]
	fn effect_rows_show_the_untagged_gain() {
		let settings = Settings {
			replay_gain: ReplayGain::Track,
			replay_gain_untagged_db: -8.0,
			..Settings::default()
		};
		let path = SignalPath {
			replay_gain: true,
			..clean_path(true)
		};
		let rows = effect_rows(
			&path,
			&settings,
			engine_replay_gain(&settings, false),
			&ReplayGainTags::default(),
		);
		assert_eq!(
			row(&rows, "Gain applied"),
			Some("untagged gain -8.00 dB + pre-amp +0.0 dB = -8.00 dB")
		);
	}

	#[test]
	fn effect_rows_go_before_the_output_row() {
		let mut rows = audio_details(&flac_now(clean_path(true), None), None, 1.0, &[]);
		add_effect_rows(&mut rows, vec![("Limiter", "on".into())]);
		let at = |label: &str| rows.iter().position(|(l, _)| *l == label);
		assert!(at("Limiter") < at("Output"));
		assert_eq!(at("Limiter").map(|i| i + 1), at("Output"));
	}
}
