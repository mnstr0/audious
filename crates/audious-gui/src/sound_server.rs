//! Which sound server shared output goes through, for display.

use std::path::Path;
use std::sync::OnceLock;

/// The sound server's name: `PipeWire`, `PulseAudio`, or `ALSA` if neither is running; on
/// macOS always `Core Audio`, the Mac's only audio system, and on Windows `Windows audio`. Looked
/// up once, since the server doesn't change while the player runs.
pub fn name() -> &'static str {
	// `cfg!` (unlike `#[cfg]`) still compiles the Linux code below on a Mac, it just never runs
	// it, so the compiler checks both paths on either platform.
	if cfg!(any(target_os = "macos", target_os = "windows")) {
		return audious_core::signal::SHARED_OUTPUT;
	}
	static NAME: OnceLock<&'static str> = OnceLock::new();
	NAME.get_or_init(|| {
		let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
		detect(Path::new(&runtime_dir))
	})
}

/// Whether exclusive (bit-perfect) output is available here: on Linux through ALSA and the
/// D-Bus device reservation, on macOS through Core Audio's hog mode, on Windows through WASAPI. On other systems its menu
/// entries, shortcuts, settings and status-bar button are hidden.
pub fn exclusive_output_supported() -> bool {
	cfg!(any(
		target_os = "linux",
		target_os = "macos",
		target_os = "windows"
	))
}

/// Looks for the servers' sockets in `runtime_dir` (normally `/run/user/<uid>`). PipeWire is
/// checked first because it also offers a PulseAudio-compatible socket (`pipewire-pulse`), so
/// the `pulse` folder alone doesn't prove PulseAudio is the real server.
fn detect(runtime_dir: &Path) -> &'static str {
	if runtime_dir.join("pipewire-0").exists() {
		"PipeWire"
	} else if runtime_dir.join("pulse").join("native").exists() {
		"PulseAudio"
	} else {
		"ALSA"
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;

	/// A fresh, empty folder to stand in for `/run/user/<uid>`.
	fn temp_dir(name: &str) -> std::path::PathBuf {
		let dir = std::env::temp_dir().join(format!("audious-sound-server-{name}"));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).expect("create temp dir");
		dir
	}

	#[test]
	fn pipewire_wins_over_its_pulse_compatibility_socket() {
		let dir = temp_dir("both");
		fs::write(dir.join("pipewire-0"), "").expect("write");
		fs::create_dir_all(dir.join("pulse")).expect("mkdir");
		fs::write(dir.join("pulse").join("native"), "").expect("write");
		assert_eq!(detect(&dir), "PipeWire");
	}

	#[test]
	fn pulse_alone_is_pulseaudio() {
		let dir = temp_dir("pulse");
		fs::create_dir_all(dir.join("pulse")).expect("mkdir");
		fs::write(dir.join("pulse").join("native"), "").expect("write");
		assert_eq!(detect(&dir), "PulseAudio");
	}

	#[test]
	fn neither_falls_back_to_alsa() {
		assert_eq!(detect(&temp_dir("none")), "ALSA");
	}
}
