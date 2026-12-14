//! Song lyrics: finding them and reading the LRC format.
//!
//! Lyrics are looked for in the same places the Audacious player looks:
//! 1. **inside the music file** (the `LYRICS` / `USLT` tag);
//! 2. **a file next to it** with the same name, `Song.lrc` (or `Song.txt`) for `Song.flac`.
//!
//! LRC is a plain-text format where each line can start with timestamps, e.g.
//! `[01:02.50]Hello`, so a player can show the line being sung. Lyrics without
//! timestamps are shown as plain text.

use std::path::{Path, PathBuf};
use std::time::Duration;

use lofty::file::TaggedFileExt;
use lofty::prelude::ItemKey;
use lofty::probe::Probe;

/// One line of lyrics.
#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
	/// When the line starts, for synced (timestamped) lyrics. `None` for plain lyrics.
	pub time: Option<Duration>,
	/// The words. May be empty (a pause between verses).
	pub text: String,
}

/// Where a track's lyrics were found.
#[derive(Debug, Clone, PartialEq)]
pub enum LyricsSource {
	/// Stored inside the music file's tags.
	Embedded,
	/// A lyrics file next to the music file.
	File(PathBuf),
}

/// A track's lyrics.
#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
	pub lines: Vec<LyricLine>,
	pub source: LyricsSource,
}

impl Lyrics {
	/// True when every line has a timestamp, so the current line can follow the song.
	pub fn is_synced(&self) -> bool {
		!self.lines.is_empty() && self.lines.iter().all(|line| line.time.is_some())
	}
}

/// The line being sung at `position` in synced lyrics (`lines` sorted by time, as [`parse`]
/// gives them): the last line that has started. `None` before the first line starts, or when
/// the lines have no times.
pub fn current_line(lines: &[LyricLine], position: Duration) -> Option<usize> {
	// The lines are sorted, so a binary search finds the first one that hasn't started yet;
	// the one before it is being sung.
	let not_started = lines.partition_point(|line| line.time.is_some_and(|time| time <= position));
	not_started.checked_sub(1)
}

/// The lyrics for the music file at `path`, from its tags or a file next to it.
/// `None` when there are none (or they are empty).
pub fn find_local(path: &Path) -> Option<Lyrics> {
	if let Some(lines) = embedded(path) {
		return Some(Lyrics {
			lines,
			source: LyricsSource::Embedded,
		});
	}
	let (file, lines) = sidecar(path)?;
	Some(Lyrics {
		lines,
		source: LyricsSource::File(file),
	})
}

/// Lyrics stored in the music file's tags.
fn embedded(path: &Path) -> Option<Vec<LyricLine>> {
	let file = Probe::open(path).and_then(|p| p.read()).ok()?;
	file.tags()
		.iter()
		.filter_map(|tag| tag.get_string(ItemKey::Lyrics))
		.map(parse)
		.find(|lines| !lines.is_empty())
}

/// Lyrics from `Song.lrc` or `Song.txt` next to `Song.flac`, with the file that held them.
fn sidecar(path: &Path) -> Option<(PathBuf, Vec<LyricLine>)> {
	["lrc", "txt"].iter().find_map(|extension| {
		let file = path.with_extension(extension);
		let bytes = std::fs::read(&file).ok()?;
		// Old lyrics files aren't always UTF-8; odd characters become "�" instead of failing.
		let lines = parse(&String::from_utf8_lossy(&bytes));
		(!lines.is_empty()).then_some((file, lines))
	})
}

/// LRC tags that describe the song rather than being lyrics (`[ar:Artist]`, `[ti:Title]`, ...).
const LRC_INFO_TAGS: &[&str] = &[
	"ar", "al", "ti", "au", "by", "re", "ve", "length", "tool", "version", "la", "id", "#",
];

/// Read lyrics text, with or without LRC timestamps.
///
/// If any line has a timestamp, only timestamped lines are kept and they are sorted by
/// time (a line with several stamps, `[00:10][01:20]Chorus`, appears once for each). An
/// `[offset:+500]` tag shifts every time earlier by that many milliseconds, as LRC defines.
/// Otherwise every line is kept as it is, minus blank lines at the start and end.
pub fn parse(text: &str) -> Vec<LyricLine> {
	let text = text.trim_start_matches('\u{feff}');
	let mut timed = Vec::new();
	let mut plain = Vec::new();
	let mut offset_ms: i64 = 0;
	for line in text.lines() {
		let (stamps, info, rest) = split_stamps(line);
		if let Some((key, value)) = info {
			if key == "offset" {
				offset_ms = value.trim().parse().unwrap_or(0);
			}
			continue;
		}
		let words = rest.trim().to_string();
		if stamps.is_empty() {
			plain.push(words);
		} else {
			timed.extend(stamps.into_iter().map(|time| (time, words.clone())));
		}
	}
	if !timed.is_empty() {
		// `sort_by_key` is stable, so lines with the same time keep their order.
		timed.sort_by_key(|(time, _)| *time);
		return timed
			.into_iter()
			.map(|(time, text)| LyricLine {
				time: Some(shift(time, offset_ms)),
				text,
			})
			.collect();
	}
	let first = plain.iter().position(|l| !l.is_empty());
	let last = plain.iter().rposition(|l| !l.is_empty());
	match (first, last) {
		(Some(first), Some(last)) => plain[first..=last]
			.iter()
			.map(|text| LyricLine {
				time: None,
				text: text.clone(),
			})
			.collect(),
		_ => Vec::new(),
	}
}

/// Split a line into its leading timestamps, an info tag (`[ar:Name]`, only when the line is
/// just that tag) and the rest. A bracket that is neither, like `[Chorus]`, is part of the words.
fn split_stamps(line: &str) -> (Vec<Duration>, Option<(String, String)>, &str) {
	let mut stamps = Vec::new();
	let mut rest = line.trim_start();
	while let Some(inner_and_after) = rest.strip_prefix('[') {
		let Some((inner, after)) = inner_and_after.split_once(']') else {
			break;
		};
		if let Some(time) = parse_stamp(inner) {
			stamps.push(time);
			rest = after;
			continue;
		}
		if stamps.is_empty()
			&& after.trim().is_empty()
			&& let Some((key, value)) = inner.split_once(':')
		{
			let key = key.trim().to_ascii_lowercase();
			if key == "offset" || LRC_INFO_TAGS.contains(&key.as_str()) {
				return (stamps, Some((key, value.to_string())), "");
			}
		}
		break;
	}
	(stamps, None, rest)
}

/// A timestamp such as `01:02`, `01:02.5`, `01:02.50`, `01:02.500` or `01:02:50`.
fn parse_stamp(text: &str) -> Option<Duration> {
	let (minutes, rest) = text.split_once(':')?;
	let (seconds, fraction) = match rest.split_once(['.', ':']) {
		Some((seconds, fraction)) => (seconds, fraction),
		None => (rest, ""),
	};
	let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
	if !all_digits(minutes) || !all_digits(seconds) {
		return None;
	}
	let minutes: u64 = minutes.parse().ok()?;
	let seconds: u64 = seconds.parse().ok()?;
	if seconds >= 60 {
		return None;
	}
	let millis: u64 = match fraction.len() {
		0 => 0,
		1..=3 if all_digits(fraction) => {
			// "5" is 500 ms, "50" is 500 ms, "500" is 500 ms.
			let padded = format!("{fraction:0<3}");
			padded.parse().ok()?
		}
		_ => return None,
	};
	Some(Duration::from_millis(
		(minutes * 60 + seconds) * 1000 + millis,
	))
}

/// Apply an LRC `offset` (milliseconds; positive means the lyrics come earlier), never going
/// below zero.
fn shift(time: Duration, offset_ms: i64) -> Duration {
	let millis = time.as_millis() as i64 - offset_ms;
	Duration::from_millis(millis.max(0) as u64)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ms(millis: u64) -> Option<Duration> {
		Some(Duration::from_millis(millis))
	}

	fn line(time: Option<Duration>, text: &str) -> LyricLine {
		LyricLine {
			time,
			text: text.to_string(),
		}
	}

	#[test]
	fn timestamps_in_every_form() {
		assert_eq!(parse_stamp("01:02"), ms(62_000));
		assert_eq!(parse_stamp("01:02.5"), ms(62_500));
		assert_eq!(parse_stamp("01:02.50"), ms(62_500));
		assert_eq!(parse_stamp("01:02.505"), ms(62_505));
		assert_eq!(parse_stamp("01:02:50"), ms(62_500));
		assert_eq!(parse_stamp("120:00"), ms(7_200_000));
		assert_eq!(parse_stamp("ar:Someone"), None);
		assert_eq!(parse_stamp("01:75"), None);
		assert_eq!(parse_stamp("01:02.5000"), None);
		assert_eq!(parse_stamp(":02"), None);
	}

	#[test]
	fn synced_lyrics_are_sorted_and_info_tags_dropped() {
		let text = "\u{feff}[ar:Someone]\r\n[ti:A Song]\r\n[00:10.00]First\r\n\
			[00:05.00]Intro\r\n[00:20.00][00:40.00]Chorus\r\n[00:30.00]\r\n";
		assert_eq!(
			parse(text),
			vec![
				line(ms(5_000), "Intro"),
				line(ms(10_000), "First"),
				line(ms(20_000), "Chorus"),
				line(ms(30_000), ""),
				line(ms(40_000), "Chorus"),
			]
		);
	}

	#[test]
	fn offset_moves_lines_earlier_but_not_below_zero() {
		let text = "[offset:+500]\n[00:00.20]Start\n[00:02.00]Later";
		assert_eq!(
			parse(text),
			vec![line(ms(0), "Start"), line(ms(1_500), "Later")]
		);
		let text = "[offset:-1000]\n[00:02.00]Later";
		assert_eq!(parse(text), vec![line(ms(3_000), "Later")]);
	}

	#[test]
	fn untimed_lines_are_dropped_from_synced_lyrics() {
		let text = "Some header\n[00:01.00]Sung";
		assert_eq!(parse(text), vec![line(ms(1_000), "Sung")]);
	}

	#[test]
	fn plain_lyrics_keep_their_lines_and_brackets() {
		let text = "\n\n[Chorus]\nLa la la\n\n[Verse 2: Someone]\nMore words  \n\n";
		assert_eq!(
			parse(text),
			vec![
				line(None, "[Chorus]"),
				line(None, "La la la"),
				line(None, ""),
				line(None, "[Verse 2: Someone]"),
				line(None, "More words"),
			]
		);
	}

	#[test]
	fn nothing_to_show_gives_no_lines() {
		assert!(parse("").is_empty());
		assert!(parse("\n  \n").is_empty());
		assert!(parse("[ar:Someone]\n[ti:Only info]").is_empty());
	}

	#[test]
	fn current_line_follows_the_position() {
		let lines = parse("[00:05.00]One\n[00:10.00]Two\n[00:10.00]Also two\n[00:20.00]Three");
		let at = |secs: f64| current_line(&lines, Duration::from_secs_f64(secs));
		assert_eq!(at(0.0), None);
		assert_eq!(at(4.99), None);
		assert_eq!(at(5.0), Some(0));
		assert_eq!(at(9.9), Some(0));
		// Two lines starting together: the later one in the file.
		assert_eq!(at(10.0), Some(2));
		assert_eq!(at(19.0), Some(2));
		assert_eq!(at(20.0), Some(3));
		assert_eq!(at(600.0), Some(3));
		// Plain lyrics have no times, so no line is current.
		assert_eq!(current_line(&parse("Plain"), Duration::from_secs(5)), None);
		assert_eq!(current_line(&[], Duration::from_secs(5)), None);
	}

	#[test]
	fn is_synced_needs_timestamps() {
		let synced = Lyrics {
			lines: parse("[00:01.00]A"),
			source: LyricsSource::Embedded,
		};
		let plain = Lyrics {
			lines: parse("A"),
			source: LyricsSource::Embedded,
		};
		assert!(synced.is_synced());
		assert!(!plain.is_synced());
	}

	#[test]
	fn sidecar_lrc_is_found_before_txt() {
		let dir = tempfile::tempdir().expect("temp dir");
		let song = dir.path().join("Song.flac");
		std::fs::write(&song, b"not really audio").expect("write song");
		assert_eq!(find_local(&song), None);

		std::fs::write(dir.path().join("Song.txt"), "Plain words").expect("write txt");
		let found = find_local(&song).expect("txt lyrics");
		assert_eq!(found.lines, vec![line(None, "Plain words")]);
		assert_eq!(
			found.source,
			LyricsSource::File(dir.path().join("Song.txt"))
		);

		std::fs::write(dir.path().join("Song.lrc"), "[00:01.00]Timed").expect("write lrc");
		let found = find_local(&song).expect("lrc lyrics");
		assert_eq!(found.lines, vec![line(ms(1_000), "Timed")]);
		assert_eq!(
			found.source,
			LyricsSource::File(dir.path().join("Song.lrc"))
		);
	}

	#[test]
	fn an_empty_lyrics_file_is_skipped() {
		let dir = tempfile::tempdir().expect("temp dir");
		let song = dir.path().join("Song.mp3");
		std::fs::write(dir.path().join("Song.lrc"), "[ar:Nobody]\n").expect("write lrc");
		std::fs::write(dir.path().join("Song.txt"), "Words").expect("write txt");
		let found = find_local(&song).expect("txt lyrics");
		assert_eq!(found.lines, vec![line(None, "Words")]);
	}
}
