//! Reading key names such as `secondary-shift-p`, where `secondary` is the system's main
//! shortcut key: ⌘ on macOS and Ctrl elsewhere.

use std::borrow::Cow;

use gpui::{Action, InvalidKeystrokeError, KeyBinding, Keystroke, OperatingSystem};

/// The system this program was built for, as GPUI names it. Only "Mac or not" matters here.
const SYSTEM: OperatingSystem = if cfg!(target_os = "macos") {
	OperatingSystem::Mac
} else {
	OperatingSystem::Linux
};

/// Reads one key press, e.g. `secondary-o`.
pub fn parse_key(key: &str) -> Result<Keystroke, InvalidKeystrokeError> {
	Keystroke::parse_with_os(key, SYSTEM)
}

/// Makes `keys` (one press, or several with spaces between them) run `action`, everywhere or
/// only in `context`. Panics if the keys can't be read, which is a typo in our own tables.
pub fn bind(keys: &'static str, action: impl Action, context: Option<&str>) -> KeyBinding {
	let keys = match name_main_key(keys, cfg!(target_os = "macos")) {
		Cow::Borrowed(keys) => keys,
		// GPUI wants text that lives as long as the program, which `leak` gives by never
		// freeing it. Bindings are made once, at startup, so this is a few hundred bytes.
		Cow::Owned(keys) => keys.leak(),
	};
	KeyBinding::new(keys, action, context)
}

/// `keys` with `secondary-` replaced by the key it stands for: `KeyBinding::new` can't read it.
/// A `Cow` is either the borrowed original or a new, owned text, so keys that need no change
/// aren't copied.
fn name_main_key(keys: &str, mac: bool) -> Cow<'_, str> {
	if keys.contains("secondary-") {
		Cow::Owned(keys.replace("secondary-", if mac { "cmd-" } else { "ctrl-" }))
	} else {
		Cow::Borrowed(keys)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_main_key_is_command_on_a_mac_and_ctrl_elsewhere() {
		let keys = "secondary-k secondary-shift-t";
		assert_eq!(name_main_key(keys, true), "cmd-k cmd-shift-t");
		assert_eq!(name_main_key(keys, false), "ctrl-k ctrl-shift-t");
		assert_eq!(name_main_key("shift-a", true), "shift-a");
	}
}
