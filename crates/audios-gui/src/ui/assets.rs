//! Files built into the program that GPUI loads by path, such as icons.
//!
//! GPUI asks an *asset source* for files like `"icons/play.svg"`. Ours serves the icons in
//! `crates/audios-gui/assets/icons/`, copied into the program when it is compiled.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

/// Embeds one icon: `icon!("play.svg")` becomes `("play.svg", <the file's bytes>)`.
///
/// `include_bytes!` reads a file while compiling and turns it into a byte array in the program,
/// so nothing has to be installed next to it. The path is relative to this source file. A
/// missing file is a compile error, so this list can't silently drift from the files on disk.
macro_rules! icon {
	($file:literal) => {
		($file, include_bytes!(concat!("../../assets/icons/", $file)))
	};
}

/// Each icon file and its contents, embedded at compile time.
pub const ICON_FILES: &[(&str, &[u8])] = &[
	icon!("check.svg"),
	icon!("chevron-down.svg"),
	icon!("chevron-right.svg"),
	icon!("close.svg"),
	icon!("music.svg"),
	icon!("panel-left-close.svg"),
	icon!("panel-left-open.svg"),
	icon!("panel-right-close.svg"),
	icon!("panel-right-open.svg"),
	icon!("pause.svg"),
	icon!("play.svg"),
	icon!("plus.svg"),
	icon!("repeat.svg"),
	icon!("repeat-1.svg"),
	icon!("shuffle.svg"),
	icon!("skip-back.svg"),
	icon!("skip-forward.svg"),
	icon!("sort-ascending.svg"),
	icon!("sort-descending.svg"),
	icon!("square.svg"),
	icon!("volume-1.svg"),
	icon!("volume-2.svg"),
	icon!("volume-x.svg"),
	icon!("window-close.svg"),
	icon!("window-maximize.svg"),
	icon!("window-minimize.svg"),
	icon!("window-restore.svg"),
];

/// The app's asset source: our own icons first.
///
/// Temporary: anything we don't have is passed on to gpui-kit's asset bundle, because
/// gpui-kit's remaining widgets (title bar buttons, menus, inputs) still draw their own icons.
/// That fallback goes when the last of those widgets is replaced.
pub struct Assets;

/// Our embedded icon at `path` (e.g. `"icons/play.svg"`), if we have one.
fn our_icon(path: &str) -> Option<&'static [u8]> {
	let file = path.strip_prefix("icons/")?;
	ICON_FILES
		.iter()
		.find(|(name, _)| *name == file)
		.map(|(_, bytes)| *bytes)
}

impl AssetSource for Assets {
	fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
		match our_icon(path) {
			Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
			None => gpui::assets::AllAssets.load(path),
		}
	}

	fn list(&self, path: &str) -> Result<Vec<SharedString>> {
		let mut names: Vec<SharedString> = ICON_FILES
			.iter()
			.map(|(name, _)| format!("icons/{name}"))
			.filter(|full| full.starts_with(path))
			.map(SharedString::from)
			.collect();
		for name in gpui::assets::AllAssets.list(path)? {
			if !names.contains(&name) {
				names.push(name);
			}
		}
		Ok(names)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ui::IconName;

	#[test]
	fn every_icon_name_has_embedded_svg() {
		for icon in IconName::ALL {
			let bytes =
				our_icon(&icon.path()).unwrap_or_else(|| panic!("{icon:?} has no embedded file"));
			assert!(bytes.starts_with(b"<svg"), "{icon:?} is not an SVG");
		}
	}

	#[test]
	fn unknown_paths_are_not_ours() {
		assert!(our_icon("icons/nope.svg").is_none());
		assert!(our_icon("play.svg").is_none());
	}
}
