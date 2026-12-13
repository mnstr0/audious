//! The list of recently played tracks, newest first.
//!
//! Kept in its own file ([`paths::history_file`](crate::paths::history_file)), apart from the
//! settings, because it changes every time a track starts.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::paths::{parse_json, read_if_exists, write_json};

/// Bump when the file format changes; older files are discarded.
const HISTORY_VERSION: u32 = 1;

/// How many plays are kept unless the settings say otherwise.
pub const DEFAULT_HISTORY_LIMIT: usize = 100;

/// One play: which file, and when it started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
	pub path: PathBuf,
	/// When the track started, in seconds since 1 January 1970 (UTC).
	pub played_at: u64,
}

/// The recent plays, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
	version: u32,
	entries: Vec<HistoryEntry>,
}

impl History {
	/// Load the history. A missing file, or one in an older format, gives an empty history.
	pub fn load(path: &Path) -> Result<Self> {
		let Some(text) = read_if_exists(path)? else {
			return Ok(Self::default());
		};
		let history: Self = parse_json(path, &text)?;
		if history.version != HISTORY_VERSION {
			log::info!("history format changed; starting again");
			return Ok(Self::default());
		}
		Ok(history)
	}

	/// Write the history to `path`.
	pub fn save(&self, path: &Path) -> Result<()> {
		let disk = Self {
			version: HISTORY_VERSION,
			entries: self.entries.clone(),
		};
		write_json(path, &disk)
	}

	/// Add a play at the front, then drop the oldest plays beyond `limit`.
	pub fn record(&mut self, path: PathBuf, played_at: u64, limit: usize) {
		self.entries.insert(0, HistoryEntry { path, played_at });
		self.trim(limit);
	}

	/// Drop the oldest plays beyond `limit` (e.g. after the limit is lowered in Settings).
	pub fn trim(&mut self, limit: usize) {
		self.entries.truncate(limit);
	}

	/// The plays, newest first.
	pub fn entries(&self) -> &[HistoryEntry] {
		&self.entries
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn trim_keeps_only_the_newest_plays() {
		let mut history = History::default();
		for (i, name) in ["a.flac", "b.flac", "c.flac"].into_iter().enumerate() {
			history.record(name.into(), i as u64, 100);
		}
		history.trim(2);
		let paths: Vec<&Path> = history.entries().iter().map(|e| e.path.as_path()).collect();
		assert_eq!(paths, [Path::new("c.flac"), Path::new("b.flac")]);
	}

	#[test]
	fn newest_play_comes_first() {
		let mut history = History::default();
		history.record("a.flac".into(), 10, 100);
		history.record("b.flac".into(), 20, 100);
		let paths: Vec<&Path> = history.entries().iter().map(|e| e.path.as_path()).collect();
		assert_eq!(paths, [Path::new("b.flac"), Path::new("a.flac")]);
	}

	#[test]
	fn oldest_plays_are_dropped_beyond_the_limit() {
		let mut history = History::default();
		for i in 0..5 {
			history.record(format!("{i}.flac").into(), i, 3);
		}
		assert_eq!(history.entries().len(), 3);
		assert_eq!(history.entries()[0].path, Path::new("4.flac"));
		assert_eq!(history.entries()[2].path, Path::new("2.flac"));
	}

	#[test]
	fn the_same_song_played_twice_appears_twice() {
		let mut history = History::default();
		history.record("a.flac".into(), 1, 100);
		history.record("a.flac".into(), 2, 100);
		assert_eq!(history.entries().len(), 2);
	}

	#[test]
	fn survives_a_save_and_load() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("history.json");
		let mut history = History::default();
		history.record("a.flac".into(), 10, 100);
		history.save(&file).unwrap();
		let loaded = History::load(&file).unwrap();
		assert_eq!(loaded.entries(), history.entries());
	}

	#[test]
	fn a_missing_file_gives_an_empty_history() {
		let dir = tempfile::tempdir().unwrap();
		let loaded = History::load(&dir.path().join("nope.json")).unwrap();
		assert!(loaded.entries().is_empty());
	}

	#[test]
	fn a_file_in_another_format_version_is_ignored() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("history.json");
		std::fs::write(&file, r#"{"version":99,"entries":[]}"#).unwrap();
		assert!(History::load(&file).unwrap().entries().is_empty());
	}

	#[test]
	fn a_corrupt_file_is_an_error_for_the_caller_to_handle() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("history.json");
		std::fs::write(&file, "not json").unwrap();
		assert!(History::load(&file).is_err());
	}
}
