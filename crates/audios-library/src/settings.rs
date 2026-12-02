//! User settings, `~/.config/audios/settings.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result, io_err};
use crate::paths::write_atomic;

/// Every field has a default, and unknown fields are ignored, so settings files survive
/// upgrades in both directions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
	/// Folders scanned into the library.
	pub music_roots: Vec<PathBuf>,
	/// Zed theme name. `None` follows the theme in Zed's own settings.
	pub theme: Option<String>,
	pub volume: f32,
	/// Output device selector (see `audios devices`). `None` = system default.
	pub output_device: Option<String>,
	/// ALSA card for exclusive mode (e.g. `USB`). Remembered even when exclusive mode is off.
	pub exclusive_card: Option<String>,
	pub exclusive: bool,
	pub shuffle: bool,
	pub repeat: Repeat,
	pub left_dock: Dock,
	pub right_dock: Dock,
	pub window: Option<WindowSize>,
	/// Playlist column widths in pixels, by column id.
	pub columns: Vec<(String, f32)>,
	/// Where playback was when the app last closed.
	pub resume: Option<Resume>,
}

/// Repeat mode, saved as `"off"`, `"all"` or `"one"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
	#[default]
	Off,
	All,
	One,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Dock {
	pub visible: bool,
	pub width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
	pub width: f32,
	pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resume {
	/// Playlist tab index.
	pub playlist: usize,
	/// Track index within it.
	pub track: usize,
	pub position_ms: u64,
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			music_roots: dirs::audio_dir()
				.or_else(|| dirs::home_dir().map(|h| h.join("Music")))
				.into_iter()
				.collect(),
			theme: None,
			volume: 1.0,
			output_device: None,
			exclusive_card: None,
			exclusive: false,
			shuffle: false,
			repeat: Repeat::Off,
			left_dock: Dock {
				visible: true,
				width: 260.0,
			},
			right_dock: Dock {
				visible: true,
				width: 300.0,
			},
			window: None,
			columns: Vec::new(),
			resume: None,
		}
	}
}

impl Settings {
	/// Load settings. A missing file gives defaults. A corrupt file is moved aside (to
	/// `settings.json.bad`) and defaults are used, so a typo doesn't lose the next save.
	pub fn load(path: &Path) -> Self {
		match Self::try_load(path) {
			Ok(s) => s,
			Err(e) => {
				log::warn!("{e}; using default settings");
				let _ = std::fs::rename(path, path.with_extension("json.bad"));
				Self::default()
			}
		}
	}

	fn try_load(path: &Path) -> Result<Self> {
		let text = match std::fs::read_to_string(path) {
			Ok(t) => t,
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
			Err(e) => return Err(io_err(path)(e)),
		};
		serde_json::from_str(&text).map_err(|source| Error::Json {
			path: path.to_owned(),
			source,
		})
	}

	pub fn save(&self, path: &Path) -> Result<()> {
		let json = serde_json::to_vec_pretty(self).map_err(|source| Error::Json {
			path: path.to_owned(),
			source,
		})?;
		write_atomic(path, &json)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn defaults_round_trip_and_partial_files() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		assert_eq!(Settings::load(&path), Settings::default());

		let s = Settings {
			theme: Some("Dracula".into()),
			exclusive_card: Some("USB".into()),
			repeat: Repeat::All,
			resume: Some(Resume {
				playlist: 1,
				track: 3,
				position_ms: 47_000,
			}),
			..Default::default()
		};
		s.save(&path).unwrap();
		assert_eq!(Settings::load(&path), s);

		// Older/newer files: missing fields get defaults, unknown ones are ignored.
		std::fs::write(&path, r#"{ "volume": 0.5, "from_the_future": true }"#).unwrap();
		let s = Settings::load(&path);
		assert_eq!(s.volume, 0.5);
		assert_eq!(s.left_dock, Settings::default().left_dock);
	}

	#[test]
	fn corrupt_file_is_moved_aside() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		std::fs::write(&path, "{ not json").unwrap();
		assert_eq!(Settings::load(&path), Settings::default());
		assert!(path.with_extension("json.bad").exists());
		assert!(!path.exists());
	}
}
