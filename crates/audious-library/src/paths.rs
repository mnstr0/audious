//! Standard file locations (XDG on Linux).

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result, io_err};

/// `~/.config/audious`
pub fn config_dir() -> PathBuf {
	dirs::config_dir()
		.unwrap_or_else(|| PathBuf::from(".config"))
		.join("audious")
}

/// `~/.cache/audious`
pub fn cache_dir() -> PathBuf {
	dirs::cache_dir()
		.unwrap_or_else(|| PathBuf::from(".cache"))
		.join("audious")
}

/// `~/.local/share/audious`
pub fn data_dir() -> PathBuf {
	dirs::data_dir()
		.unwrap_or_else(|| PathBuf::from(".local/share"))
		.join("audious")
}

pub fn settings_file() -> PathBuf {
	config_dir().join("settings.json")
}

pub fn library_cache_file() -> PathBuf {
	cache_dir().join("library.json")
}

/// ReplayGain values measured by the ReplayGain scan. Kept in the data folder rather than the
/// cache: measuring takes hours for a big library, and the cache may be cleared at any time.
pub fn measured_gains_file() -> PathBuf {
	data_dir().join("replaygain.json")
}

/// `~/.config/audious/themes`: the user's own theme files, added to the built-in ones.
pub fn themes_dir() -> PathBuf {
	config_dir().join("themes")
}

pub fn playlists_dir() -> PathBuf {
	data_dir().join("playlists")
}

/// The text of the file at `path`, or `None` if there is no such file.
pub(crate) fn read_if_exists(path: &Path) -> Result<Option<String>> {
	match std::fs::read_to_string(path) {
		Ok(text) => Ok(Some(text)),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
		Err(e) => Err(io_err(path)(e)),
	}
}

/// Parse `text`, read from `path`, as JSON. An error names the file.
pub(crate) fn parse_json<T: DeserializeOwned>(path: &Path, text: &str) -> Result<T> {
	serde_json::from_str(text).map_err(|source| Error::Json {
		path: path.to_owned(),
		source,
	})
}

/// Save `value` to `path` as compact JSON, atomically (see [`write_atomic`]).
pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
	let json = serde_json::to_vec(value).map_err(|source| Error::Json {
		path: path.to_owned(),
		source,
	})?;
	write_atomic(path, &json)
}

/// Write `contents` to `path` atomically (temp file + rename), creating parent directories.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
	if let Some(dir) = path.parent() {
		std::fs::create_dir_all(dir).map_err(io_err(dir))?;
	}
	let tmp = path.with_extension("tmp");
	std::fs::write(&tmp, contents).map_err(io_err(&tmp))?;
	std::fs::rename(&tmp, path).map_err(io_err(path))
}
