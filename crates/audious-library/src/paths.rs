//! Standard file locations: XDG folders on Linux, `~/Library` folders on macOS, `AppData` on
//! Windows (via `dirs`). The paths named below are Linux's.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

/// The recently played tracks. In the data folder: it is the user's own record, not a cache.
pub fn history_file() -> PathBuf {
	data_dir().join("history.json")
}

/// `~/.config/audious/themes`: the user's own theme files, added to the built-in ones.
pub fn themes_dir() -> PathBuf {
	config_dir().join("themes")
}

pub fn playlists_dir() -> PathBuf {
	data_dir().join("playlists")
}

/// Where Audacious keeps its playlists: `$XDG_CONFIG_HOME/audacious/playlists`, or
/// `~/.config/audacious/playlists` when that isn't set. Audacious finds its folders through
/// GLib, which uses these on macOS too (not `~/Library`), so this deliberately doesn't use
/// `dirs::config_dir()`. On Windows GLib's folder is `AppData\Local`. `None` if there is no home
/// folder.
pub fn audacious_playlists_dir() -> Option<PathBuf> {
	if cfg!(target_os = "windows") {
		return Some(
			dirs::config_local_dir()?
				.join("audacious")
				.join("playlists"),
		);
	}
	audacious_playlists_dir_in(std::env::var_os("XDG_CONFIG_HOME"), dirs::home_dir())
}

/// [`audacious_playlists_dir`] for a given `$XDG_CONFIG_HOME` and home folder, so it can be
/// tested. A relative or empty `$XDG_CONFIG_HOME` is ignored, as the XDG rules say.
fn audacious_playlists_dir_in(
	xdg_config_home: Option<std::ffi::OsString>,
	home: Option<PathBuf>,
) -> Option<PathBuf> {
	let config = xdg_config_home
		.map(PathBuf::from)
		.filter(|p| p.is_absolute())
		.or_else(|| home.map(|h| h.join(".config")))?;
	Some(config.join("audacious").join("playlists"))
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
///
/// Safe to call for the same `path` from several threads or processes at once: each call writes
/// its own temporary file, and the last rename wins.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
	if let Some(dir) = path.parent() {
		std::fs::create_dir_all(dir).map_err(io_err(dir))?;
	}
	let tmp = unique_temp_path(path);
	let written = std::fs::write(&tmp, contents)
		.map_err(io_err(&tmp))
		.and_then(|()| std::fs::rename(&tmp, path).map_err(io_err(path)));
	if written.is_err() {
		// Don't leave a stray temporary file behind; it may not exist, so ignore failure.
		let _ = std::fs::remove_file(&tmp);
	}
	written
}

/// A temporary file name next to `path` that no other [`write_atomic`] call is using, e.g.
/// `cover.jpg` -> `cover.jpg.4242-7.tmp` (process id, then a per-process counter).
fn unique_temp_path(path: &Path) -> PathBuf {
	static NEXT: AtomicU64 = AtomicU64::new(0);
	let n = NEXT.fetch_add(1, Ordering::Relaxed);
	let mut name = path.file_name().unwrap_or_default().to_owned();
	name.push(format!(".{}-{n}.tmp", std::process::id()));
	path.with_file_name(name)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::Barrier;
	use std::thread;

	#[test]
	fn audacious_playlists_follow_xdg_config_home() {
		let home = Some(PathBuf::from("/home/me"));
		assert_eq!(
			audacious_playlists_dir_in(None, home.clone()),
			Some(PathBuf::from("/home/me/.config/audacious/playlists"))
		);
		// Windows only takes a path with a drive letter for a full path.
		let config = if cfg!(target_os = "windows") {
			"C:/cfg"
		} else {
			"/cfg"
		};
		assert_eq!(
			audacious_playlists_dir_in(Some(config.into()), home.clone()),
			Some(Path::new(config).join("audacious/playlists"))
		);
		// Relative or empty values are ignored.
		for ignored in ["cfg", ""] {
			assert_eq!(
				audacious_playlists_dir_in(Some(ignored.into()), home.clone()),
				Some(PathBuf::from("/home/me/.config/audacious/playlists"))
			);
		}
		assert_eq!(audacious_playlists_dir_in(None, None), None);
	}

	#[test]
	fn write_atomic_replaces_the_file() {
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("sub").join("file.txt");
		write_atomic(&path, b"first").expect("first write");
		write_atomic(&path, b"second").expect("second write");
		assert_eq!(std::fs::read(&path).expect("read"), b"second");
		let names: Vec<_> = std::fs::read_dir(path.parent().expect("parent"))
			.expect("list")
			.map(|entry| entry.expect("entry").file_name())
			.collect();
		assert_eq!(names, ["file.txt"], "no temporary files left behind");
	}

	#[test]
	fn concurrent_writes_to_the_same_file_all_succeed() {
		const THREADS: usize = 8;
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("cover.jpg");
		for _ in 0..50 {
			let barrier = Barrier::new(THREADS);
			thread::scope(|scope| {
				for _ in 0..THREADS {
					scope.spawn(|| {
						barrier.wait(); // start every write at the same moment
						write_atomic(&path, b"picture").expect("concurrent write");
					});
				}
			});
			assert_eq!(std::fs::read(&path).expect("read"), b"picture");
		}
	}
}
