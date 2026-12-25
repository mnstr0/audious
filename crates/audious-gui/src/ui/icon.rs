//! The app's icons: a name for each one, and an element that draws it.
//!
//! The icons are SVG files, mostly from the Lucide set (see
//! `crates/audious-gui/assets/icons/README.md`), built into the program by
//! [`super::assets::Assets`]. GPUI draws SVGs on the GPU and tints them with the text color,
//! so an icon picks up whatever color the text around it has.

use gpui::{AbsoluteLength, App, Hsla, IntoElement, RenderOnce, SharedString, Styled, Window, svg};

use super::rems_from_px;

/// Writes [`IconName`] and its methods from one list of `Name => "file.svg"` pairs, so adding
/// an icon is one line. (`macro_rules!` defines a macro: code that writes code while compiling.)
macro_rules! icons {
	($($(#[$doc:meta])* $name:ident => $file:literal,)*) => {
		/// Every icon the app uses. To add one, put its SVG in
		/// `crates/audious-gui/assets/icons/` and add a line to the list below this macro.
		#[derive(Clone, Copy, Debug, PartialEq, Eq, IntoElement)]
		pub enum IconName {
			$($(#[$doc])* $name,)*
		}

		impl IconName {
			/// Every icon.
			pub const ALL: &[IconName] = &[$(IconName::$name,)*];

			/// The SVG file's name inside `assets/icons/`.
			pub fn file(self) -> &'static str {
				match self {
					$(IconName::$name => $file,)*
				}
			}

			/// The path GPUI asks the asset source for, e.g. `"icons/play.svg"`. Built while
			/// compiling, so drawing an icon doesn't build a new string.
			pub fn path(self) -> SharedString {
				match self {
					$(IconName::$name => SharedString::new_static(concat!("icons/", $file)),)*
				}
			}

			/// The SVG file's contents. `include_bytes!` copies the file into the program while
			/// compiling, so nothing has to be installed next to it; a missing file is a
			/// compile error.
			pub fn svg(self) -> &'static [u8] {
				match self {
					$(IconName::$name => include_bytes!(concat!("../../assets/icons/", $file)),)*
				}
			}
		}
	};
}

icons! {
	Check => "check.svg",
	ChevronDown => "chevron-down.svg",
	ChevronRight => "chevron-right.svg",
	Close => "close.svg",
	/// Three dots: a menu of more options.
	Ellipsis => "ellipsis.svg",
	/// A clock with a counter-clockwise arrow, like a browser's history button.
	History => "history.svg",
	/// Arrows pointing outwards: enter full screen.
	Maximize2 => "maximize-2.svg",
	/// Arrows pointing inwards: leave full screen.
	Minimize2 => "minimize-2.svg",
	Music => "music.svg",
	PanelLeftClose => "panel-left-close.svg",
	PanelLeftOpen => "panel-left-open.svg",
	PanelRightClose => "panel-right-close.svg",
	PanelRightOpen => "panel-right-open.svg",
	Pause => "pause.svg",
	/// An eyedropper, for picking a color.
	Pipette => "pipette.svg",
	/// An eyedropper crossed out: stop using the picked color.
	PipetteOff => "pipette-off.svg",
	Play => "play.svg",
	Plus => "plus.svg",
	Repeat => "repeat.svg",
	Repeat1 => "repeat-1.svg",
	Shuffle => "shuffle.svg",
	SkipBack => "skip-back.svg",
	SkipForward => "skip-forward.svg",
	SortAscending => "sort-ascending.svg",
	SortDescending => "sort-descending.svg",
	/// A loudspeaker box: choose where the music plays.
	Speaker => "speaker.svg",
	Square => "square.svg",
	Volume1 => "volume-1.svg",
	Volume2 => "volume-2.svg",
	VolumeX => "volume-x.svg",
	WindowClose => "window-close.svg",
	WindowMaximize => "window-maximize.svg",
	WindowMinimize => "window-minimize.svg",
	WindowRestore => "window-restore.svg",
}

/// Lets an icon name be used directly as a child element (`.child(IconName::Music)`): it is
/// drawn at the current text size and in the current text color.
impl RenderOnce for IconName {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		Icon::new(self).render(window, cx)
	}
}

/// An icon with an optional fixed size and color.
///
/// ```ignore
/// Icon::new(IconName::Music).small().text_color(theme.muted_foreground)
/// ```
#[derive(IntoElement)]
pub struct Icon {
	name: IconName,
	size: Option<AbsoluteLength>,
	color: Option<Hsla>,
}

impl Icon {
	/// An icon at the current text size and color.
	pub fn new(name: IconName) -> Self {
		Self {
			name,
			size: None,
			color: None,
		}
	}

	/// A fixed size, in pixels or rems (the icon is square).
	pub fn size(mut self, size: impl Into<AbsoluteLength>) -> Self {
		self.size = Some(size.into());
		self
	}

	/// 14 pixels at the default size, for small buttons and list rows.
	pub fn small(self) -> Self {
		self.size(rems_from_px(14.))
	}

	/// Draw the icon in `color` instead of the surrounding text color.
	pub fn text_color(mut self, color: impl Into<Hsla>) -> Self {
		self.color = Some(color.into());
		self
	}
}

impl RenderOnce for Icon {
	fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
		let text = window.text_style();
		let size = self
			.size
			.unwrap_or(text.font_size)
			.to_pixels(window.rem_size());
		svg()
			.path(self.name.path())
			.flex_shrink_0()
			.size(size)
			.text_color(self.color.unwrap_or(text.color))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn paths_point_into_the_icons_folder() {
		assert_eq!(IconName::Play.path().as_ref(), "icons/play.svg");
		assert_eq!(IconName::Repeat1.path().as_ref(), "icons/repeat-1.svg");
	}

	#[test]
	fn every_icon_has_its_own_file() {
		let mut files: Vec<&str> = IconName::ALL.iter().map(|i| i.file()).collect();
		files.sort();
		files.dedup();
		assert_eq!(files.len(), IconName::ALL.len());
	}
}
