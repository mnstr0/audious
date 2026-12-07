//! Files built into the program that GPUI loads by path, such as icons.
//!
//! GPUI asks an *asset source* for files like `"icons/play.svg"`. Ours serves the icons in
//! `crates/audious-gui/assets/icons/`, copied into the program when it is compiled (see
//! [`IconName::svg`]).

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

use super::IconName;

/// The app's asset source: our embedded icons.
pub struct Assets;

/// Our embedded icon at `path` (e.g. `"icons/play.svg"`), if we have one.
fn our_icon(path: &str) -> Option<&'static [u8]> {
	let file = path.strip_prefix("icons/")?;
	IconName::ALL
		.iter()
		.find(|icon| icon.file() == file)
		.map(|icon| icon.svg())
}

impl AssetSource for Assets {
	fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
		match our_icon(path) {
			Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
			None => Ok(None),
		}
	}

	fn list(&self, path: &str) -> Result<Vec<SharedString>> {
		Ok(IconName::ALL
			.iter()
			.map(|icon| icon.path())
			.filter(|full| full.starts_with(path))
			.collect())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_icon_name_has_embedded_svg() {
		for &icon in IconName::ALL {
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
