//! Standard file locations (XDG on Linux).

use std::path::{Path, PathBuf};

use crate::error::{Result, io_err};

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

/// The folder name the app used before it was renamed to "audious".
const LEGACY_NAME: &str = "audios";

/// Move the config, cache and data folders left by the app's old name ("audios") to the
/// new ones, so settings, playlists and the library cache carry over. Call once at startup,
/// before anything is loaded. Failures are logged; the app then simply starts fresh.
pub fn migrate_legacy_dirs() {
	let pairs = [
		(dirs::config_dir(), config_dir()),
		(dirs::cache_dir(), cache_dir()),
		(dirs::data_dir(), data_dir()),
	];
	for (base, new) in pairs {
		let Some(base) = base else { continue };
		let old = base.join(LEGACY_NAME);
		match migrate_dir(&old, &new) {
			Ok(true) => log::info!("moved {} to {}", old.display(), new.display()),
			Ok(false) => {}
			Err(e) => log::warn!("could not move {} to {}: {e}", old.display(), new.display()),
		}
	}
}

/// Move the folder `old` to `new`, but only if `old` exists and `new` doesn't yet.
/// Returns `Ok(true)` when it moved something.
fn migrate_dir(old: &Path, new: &Path) -> std::io::Result<bool> {
	if !old.is_dir() || new.exists() {
		return Ok(false);
	}
	if let Some(parent) = new.parent() {
		std::fs::create_dir_all(parent)?;
	}
	std::fs::rename(old, new)?;
	Ok(true)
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

pub fn playlists_dir() -> PathBuf {
	data_dir().join("playlists")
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

#[cfg(test)]
mod tests {
	use super::*;

	/// A fresh, empty folder under the system temp folder, unique to one test.
	fn scratch(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("audious-paths-{}-{name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("create scratch folder");
		dir
	}

	#[test]
	fn moves_old_folder_when_new_one_is_missing() {
		let root = scratch("moves");
		let old = root.join("audios");
		let new = root.join("audious");
		std::fs::create_dir_all(&old).expect("create old folder");
		std::fs::write(old.join("settings.json"), "{}").expect("write file");

		assert!(migrate_dir(&old, &new).expect("migrate"));
		assert!(!old.exists());
		assert_eq!(
			std::fs::read_to_string(new.join("settings.json")).expect("read file"),
			"{}"
		);
		let _ = std::fs::remove_dir_all(&root);
	}

	#[test]
	fn leaves_both_alone_when_new_folder_exists() {
		let root = scratch("both");
		let old = root.join("audios");
		let new = root.join("audious");
		std::fs::create_dir_all(&old).expect("create old folder");
		std::fs::create_dir_all(&new).expect("create new folder");
		std::fs::write(old.join("settings.json"), "old").expect("write file");

		assert!(!migrate_dir(&old, &new).expect("migrate"));
		assert!(old.join("settings.json").exists());
		assert!(!new.join("settings.json").exists());
		let _ = std::fs::remove_dir_all(&root);
	}

	#[test]
	fn does_nothing_when_old_folder_is_missing() {
		let root = scratch("none");
		let new = root.join("audious");

		assert!(!migrate_dir(&root.join("audios"), &new).expect("migrate"));
		assert!(!new.exists());
		let _ = std::fs::remove_dir_all(&root);
	}
}
