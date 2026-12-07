//! The app's icons: a name for each one, and an element that draws it.
//!
//! The icons are SVG files, mostly from the Lucide set (see
//! `crates/audious-gui/assets/icons/README.md`), built into the program by
//! [`super::assets::Assets`]. GPUI draws SVGs on the GPU and tints them with the text colour,
//! so an icon picks up whatever colour the text around it has.

use gpui::{App, Hsla, IntoElement, Pixels, RenderOnce, SharedString, Styled, Window, px, svg};

/// Every icon the app uses. To add one, put its SVG in `crates/audious-gui/assets/icons/` and
/// add it here, in [`IconName::file`] and in [`super::assets::ICON_FILES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, IntoElement)]
pub enum IconName {
	Check,
	ChevronDown,
	ChevronRight,
	Close,
	/// Arrows pointing outwards: enter full screen.
	Maximize2,
	/// Arrows pointing inwards: leave full screen.
	Minimize2,
	Music,
	PanelLeftClose,
	PanelLeftOpen,
	PanelRightClose,
	PanelRightOpen,
	Pause,
	Play,
	Plus,
	Repeat,
	Repeat1,
	Shuffle,
	SkipBack,
	SkipForward,
	SortAscending,
	SortDescending,
	Square,
	Volume1,
	Volume2,
	VolumeX,
	WindowClose,
	WindowMaximize,
	WindowMinimize,
	WindowRestore,
}

impl IconName {
	/// Every icon, for tests.
	#[cfg(test)]
	pub const ALL: [IconName; 29] = [
		Self::Check,
		Self::ChevronDown,
		Self::ChevronRight,
		Self::Close,
		Self::Maximize2,
		Self::Minimize2,
		Self::Music,
		Self::PanelLeftClose,
		Self::PanelLeftOpen,
		Self::PanelRightClose,
		Self::PanelRightOpen,
		Self::Pause,
		Self::Play,
		Self::Plus,
		Self::Repeat,
		Self::Repeat1,
		Self::Shuffle,
		Self::SkipBack,
		Self::SkipForward,
		Self::SortAscending,
		Self::SortDescending,
		Self::Square,
		Self::Volume1,
		Self::Volume2,
		Self::VolumeX,
		Self::WindowClose,
		Self::WindowMaximize,
		Self::WindowMinimize,
		Self::WindowRestore,
	];

	/// The SVG file's name inside `assets/icons/`.
	pub fn file(self) -> &'static str {
		match self {
			Self::Check => "check.svg",
			Self::ChevronDown => "chevron-down.svg",
			Self::ChevronRight => "chevron-right.svg",
			Self::Close => "close.svg",
			Self::Maximize2 => "maximize-2.svg",
			Self::Minimize2 => "minimize-2.svg",
			Self::Music => "music.svg",
			Self::PanelLeftClose => "panel-left-close.svg",
			Self::PanelLeftOpen => "panel-left-open.svg",
			Self::PanelRightClose => "panel-right-close.svg",
			Self::PanelRightOpen => "panel-right-open.svg",
			Self::Pause => "pause.svg",
			Self::Play => "play.svg",
			Self::Plus => "plus.svg",
			Self::Repeat => "repeat.svg",
			Self::Repeat1 => "repeat-1.svg",
			Self::Shuffle => "shuffle.svg",
			Self::SkipBack => "skip-back.svg",
			Self::SkipForward => "skip-forward.svg",
			Self::SortAscending => "sort-ascending.svg",
			Self::SortDescending => "sort-descending.svg",
			Self::Square => "square.svg",
			Self::Volume1 => "volume-1.svg",
			Self::Volume2 => "volume-2.svg",
			Self::VolumeX => "volume-x.svg",
			Self::WindowClose => "window-close.svg",
			Self::WindowMaximize => "window-maximize.svg",
			Self::WindowMinimize => "window-minimize.svg",
			Self::WindowRestore => "window-restore.svg",
		}
	}

	/// The path GPUI asks the asset source for, e.g. `"icons/play.svg"`.
	pub fn path(self) -> SharedString {
		format!("icons/{}", self.file()).into()
	}
}

/// Lets an icon name be used directly as a child element (`.child(IconName::Music)`): it is
/// drawn at the current text size and in the current text colour.
impl RenderOnce for IconName {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		Icon::new(self).render(window, cx)
	}
}

/// An icon with an optional fixed size and colour.
///
/// ```ignore
/// Icon::new(IconName::Music).small().text_color(theme.muted_foreground)
/// ```
#[derive(IntoElement)]
pub struct Icon {
	name: IconName,
	size: Option<Pixels>,
	color: Option<Hsla>,
}

impl Icon {
	/// An icon at the current text size and colour.
	pub fn new(name: IconName) -> Self {
		Self {
			name,
			size: None,
			color: None,
		}
	}

	/// A fixed size in pixels (the icon is square).
	pub fn size(mut self, size: Pixels) -> Self {
		self.size = Some(size);
		self
	}

	/// 14px, for small buttons and list rows.
	pub fn small(self) -> Self {
		self.size(px(14.))
	}

	/// Draw the icon in `color` instead of the surrounding text colour.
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
			.unwrap_or_else(|| text.font_size.to_pixels(window.rem_size()));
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
