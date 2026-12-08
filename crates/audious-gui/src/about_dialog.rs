//! The About popup (About → About Audious…): what the app is, that it's vibecoded, and the two
//! projects it's built on (Audacious and Zed), the built-in colour themes with their licences,
//! plus the licence notices for code taken from other projects. "Show licence texts" opens the
//! full licence text of every theme and of everything in [`NOTICES`].
//!
//! The same content is also shown as the About page of the Settings window (see
//! `settings_dialog.rs`), through [`body`].
//!
//! The text lives in the constants below so it's easy to edit.

use std::cell::Cell;
use std::rc::Rc;

use crate::theme::BUILT_IN_THEMES;
use crate::ui::{ActiveTheme, Scrollbar, WindowExt, h_flex, v_flex};
use gpui::{
	App, FontWeight, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
	StatefulInteractiveElement, Styled, Window, div, px,
};

/// Width of the popup, in pixels.
const ABOUT_WIDTH: f32 = 520.0;

/// The big line at the top of the popup.
const VIBECODED_TITLE: &str = "This app is vibecoded.";
const VIBECODED_DETAIL: &str = "Every line of code was written by an AI (Claude Code), with a \
	human describing what they wanted and testing the result.";

const SUMMARY: &str = "A music player for Linux that plays your local audio files, shows track \
	info and album art, and works with KDE's media controls.";

const BUILT_ON_HEADING: &str = "Built on two projects";

const AUDACIOUS_URL: &str = "https://github.com/audacious-media-player/audacious";
const AUDACIOUS_TITLE: &str = "Audacious (music player)";
const AUDACIOUS_TEXT: &str = "Audious borrows how a music player should work from Audacious: the \
	classic menu bar (File, Playlist, Output, View), playlists in tabs, the Settings window \
	layout, and playback features such as shuffle, repeat and bit-perfect output.";

const ZED_URL: &str = "https://github.com/zed-industries/zed";
const ZED_TITLE: &str = "Zed (code editor)";
const ZED_TEXT: &str = "Audious is built with GPUI, the GPU-powered UI toolkit made for Zed, so \
	the whole window is drawn on your graphics card. It also takes Zed's look and feel: side \
	panels that dock, a command palette (Ctrl+Shift+P) and quick search.";

const THEMES_HEADING: &str = "Built-in themes";
const THEMES_TEXT: &str = "These colour themes come with Audious, converted from their \
	versions for the Zed editor to Audious's own theme format. Each is used under the MIT \
	licence, which allows copying and changing it as long as its copyright notice and licence \
	text come along.";
const SHOW_LICENCES_LABEL: &str = "Show licence texts";

/// Width of the licence texts popup, in pixels.
const LICENCE_TEXTS_WIDTH: f32 = 600.0;
/// Height of the scrollable area in the licence texts popup, in pixels.
const LICENCE_TEXTS_HEIGHT: f32 = 420.0;
/// Space kept clear on the right of the licence texts for the scrollbar, in pixels.
const SCROLLBAR_ROOM: f32 = 16.0;

const LICENCES_URL: &str = "https://github.com/mnstr0/audious/blob/main/THIRD-PARTY-NOTICES.md";
const LICENCES_TITLE: &str = "Licences";
/// The copyright lines of code taken from other projects. The full licence texts are in
/// [`NOTICES`] (shown by "Show licence texts") and in `THIRD-PARTY-NOTICES.md`, which the link
/// below this text opens.
const LICENCES_TEXT: &str = "Audious is licensed under MIT or Apache-2.0. It includes the \
	Background Music effect from audacious-plugins (Copyright 2023 Michel Fleur, BSD-style \
	licence), the built-in themes listed above (MIT), GPUI (Copyright 2022 - 2025 Zed \
	Industries, Inc., Apache-2.0), Lucide icons (ISC), a patched copy of xattr (Copyright \
	(c) 2015 Steven Allen, MIT) and Symphonia, mpris-server, nucleo-matcher and option-ext \
	(MPL-2.0; their source, with Audious's changes to two Symphonia crates, is linked in the \
	licence texts). Full notices:";

const CRATES_URL: &str = "https://github.com/mnstr0/audious/blob/main/THIRD-PARTY-CRATES.md";
/// Introduces the list of every Rust crate's licence (`THIRD-PARTY-CRATES.md`, made by
/// `scripts/update-crate-licences.sh`), which the link below this text opens.
const CRATES_TEXT: &str = "Audious is also built from more than 500 Rust crates, each under its \
	own open-source licence (mostly MIT or Apache-2.0). All of them, with their licence texts:";

/// Work from another project that is built into the program (other than the themes, which are
/// in [`BUILT_IN_THEMES`]), with the credit and licence text its licence asks to come along.
struct Notice {
	/// What it is, as shown in the licence texts popup.
	name: &'static str,
	/// Who holds the copyright, and where its source can be found.
	credit: &'static str,
	/// The full licence text.
	licence: &'static str,
}

/// Everything from other projects that the licence texts popup lists after the themes.
const NOTICES: &[Notice] = &[
	Notice {
		name: "Background Music effect (from audacious-plugins)",
		credit: "Copyright 2023 Michel Fleur. Ported to Rust in \
			crates/audious-core/src/background_music.rs. \
			https://github.com/audacious-media-player/audacious-plugins",
		licence: include_str!("../assets/licences/LICENSE-background-music"),
	},
	Notice {
		name: "GPUI (from Zed)",
		credit: "Copyright 2022 - 2025 Zed Industries, Inc. Used as the gpui crate 0.2.2; the \
			text field (ui/text_input.rs) and window frame (ui/window_frame.rs) are adapted \
			from its input.rs and window_shadow.rs examples. \
			https://github.com/zed-industries/zed",
		licence: include_str!("../assets/licences/LICENSE-gpui"),
	},
	Notice {
		name: "Lucide icons",
		credit: "Copyright (c) 2026 Lucide Icons and Contributors; icons from Feather \
			Copyright (c) 2013-present Cole Bemis. https://lucide.dev",
		licence: include_str!("../assets/icons/LICENSE-LUCIDE"),
	},
	Notice {
		name: "xattr",
		credit: "Copyright (c) 2015 Steven Allen. A copy with a small fix is in Audious's \
			vendor/xattr folder; also available under Apache-2.0. \
			https://github.com/Stebalien/xattr",
		licence: include_str!("../assets/licences/LICENSE-xattr"),
	},
	Notice {
		name: "Symphonia, mpris-server, nucleo-matcher and option-ext",
		credit: "Symphonia: Copyright (c) 2019-2026 The Project Symphonia Developers, \
			https://github.com/pdeljanov/Symphonia. Audious changes symphonia-format-isomp4 and \
			symphonia-codec-aac; the changed source is in Audious's vendor folder, \
			https://github.com/mnstr0/audious/tree/main/vendor. \
			mpris-server: Dave Patrick Caberto, https://github.com/SeaDve/mpris-server. \
			nucleo-matcher: Pascal Kuthe, https://github.com/helix-editor/nucleo. \
			option-ext: Simon Ochsenreither, https://github.com/soc/option-ext. \
			All are under the Mozilla Public License 2.0, below.",
		licence: include_str!("../assets/licences/LICENSE-MPL-2.0"),
	},
];

/// Opens the About popup, centred over `window`. Esc or a click outside closes it.
pub fn open(window: &mut Window, cx: &mut App) {
	window.open_dialog(cx, |dialog, _, cx| {
		dialog
			.title("About Audious")
			.w(px(ABOUT_WIDTH))
			.max_w(px(ABOUT_WIDTH))
			.child(body(cx))
	});
}

/// Everything inside the popup, top to bottom. Also used for the About page in Settings.
pub fn body(cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	v_flex()
		.gap_4()
		.child(vibecoded_banner(cx))
		.child(
			v_flex()
				.gap_1()
				.child(
					div()
						.text_lg()
						.font_weight(FontWeight::SEMIBOLD)
						.child(format!("Audious {}", env!("CARGO_PKG_VERSION"))),
				)
				.child(div().text_sm().child(SUMMARY)),
		)
		.child(
			v_flex()
				.gap_3()
				.child(
					div()
						.text_sm()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(theme.muted_foreground)
						.child(BUILT_ON_HEADING),
				)
				.child(project_section(
					"audacious-link",
					AUDACIOUS_TITLE,
					AUDACIOUS_TEXT,
					AUDACIOUS_URL,
					cx,
				))
				.child(project_section(
					"zed-link", ZED_TITLE, ZED_TEXT, ZED_URL, cx,
				)),
		)
		.child(themes_section(cx))
		.child(
			v_flex()
				.gap_1()
				.child(project_section(
					"licences-link",
					LICENCES_TITLE,
					LICENCES_TEXT,
					LICENCES_URL,
					cx,
				))
				.child(show_licences_link("show-all-licences", cx)),
		)
		.child(
			v_flex()
				.gap_0p5()
				.child(div().text_sm().child(CRATES_TEXT))
				.child(link("crates-link", CRATES_URL, cx)),
		)
}

/// The built-in themes, each with its copyright line, licence and project link, then a link
/// that opens their full licence texts.
fn themes_section(cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	// One line per theme: its name (a link to its project), then its copyright.
	let mut list = v_flex().gap_1();
	for family in BUILT_IN_THEMES {
		list = list.child(
			h_flex()
				.gap_2()
				.text_sm()
				.child(
					div()
						.id(family.name)
						.font_weight(FontWeight::MEDIUM)
						.text_color(theme.primary)
						.underline()
						.cursor_pointer()
						.hover(|style| style.opacity(0.8))
						.on_click(move |_, _, cx| cx.open_url(family.url))
						.child(family.name),
				)
				.child(format!("{}, MIT", family.copyright)),
		);
	}
	v_flex()
		.gap_2()
		.child(
			div()
				.text_sm()
				.font_weight(FontWeight::SEMIBOLD)
				.text_color(theme.muted_foreground)
				.child(THEMES_HEADING),
		)
		.child(div().text_sm().child(THEMES_TEXT))
		.child(list)
		.child(show_licences_link("show-theme-licences", cx))
}

/// The "Show licence texts" link; clicking it opens the licence texts popup.
fn show_licences_link(id: &'static str, cx: &App) -> impl IntoElement + use<> {
	div()
		.id(id)
		.text_sm()
		.text_color(cx.theme().primary)
		.underline()
		.cursor_pointer()
		.hover(|style| style.opacity(0.8))
		.on_click(|_, window, cx| open_licence_texts(window, cx))
		.child(SHOW_LICENCES_LABEL)
}

/// Opens a popup with the full licence text of every built-in theme and of everything else
/// from other projects ([`NOTICES`]), in a scrollable area.
/// It replaces the About popup; Esc or a click outside closes it.
fn open_licence_texts(window: &mut Window, cx: &mut App) {
	// Made once here, not on every redraw, so the scroll position and the scrollbar's state
	// last as long as the popup. The closure below gets its own handles to them (`move`).
	let scroll = ScrollHandle::new();
	let dragging = Rc::new(Cell::new(false));
	window.open_dialog(cx, move |dialog, _, cx| {
		dialog
			.title("Licences")
			.w(px(LICENCE_TEXTS_WIDTH))
			.max_w(px(LICENCE_TEXTS_WIDTH))
			.child(licence_texts(&scroll, &dragging, cx))
	});
}

/// Each built-in theme's name above its licence, then each of [`NOTICES`] with its credit
/// line, the licences in a monospace font, one after another, in a scrolling area with the
/// player's usual scrollbar over its right edge.
fn licence_texts(
	scroll: &ScrollHandle,
	dragging: &Rc<Cell<bool>>,
	cx: &App,
) -> impl IntoElement + use<> {
	let theme = cx.theme();
	let mut texts = v_flex()
		.id("theme-licence-texts")
		.size_full()
		.overflow_y_scroll()
		.track_scroll(scroll)
		.gap_4()
		// Room for the scrollbar, so it never covers the text.
		.pr(px(SCROLLBAR_ROOM));
	for family in BUILT_IN_THEMES {
		texts = texts.child(
			v_flex()
				.gap_1()
				.child(div().font_weight(FontWeight::MEDIUM).child(family.name))
				.child(
					div()
						.text_xs()
						.font_family(theme.mono_font_family.clone())
						.child(family.licence),
				),
		);
	}
	for notice in NOTICES {
		texts = texts.child(
			v_flex()
				.gap_1()
				.child(div().font_weight(FontWeight::MEDIUM).child(notice.name))
				.child(div().text_sm().child(notice.credit))
				.child(
					div()
						.text_xs()
						.font_family(theme.mono_font_family.clone())
						.child(notice.licence),
				),
		);
	}
	div()
		.relative()
		.h(px(LICENCE_TEXTS_HEIGHT))
		.child(texts)
		.child(Scrollbar::for_scroll_handle(
			"theme-licence-scrollbar",
			scroll,
			dragging,
		))
}

/// The tinted box at the top that says the app is vibecoded. It uses the theme's warning
/// colour so it stands out in any theme.
fn vibecoded_banner(cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	v_flex()
		.gap_1()
		.p_4()
		.rounded_md()
		.border_1()
		.border_color(theme.warning)
		.bg(theme.warning.opacity(0.15))
		.child(
			div()
				.text_xl()
				.font_weight(FontWeight::BOLD)
				.child(VIBECODED_TITLE),
		)
		.child(div().text_sm().child(VIBECODED_DETAIL))
}

/// A bold title with a paragraph under it, then a clickable link to the project's page.
fn project_section(
	id: &'static str,
	title: &'static str,
	text: &'static str,
	url: &'static str,
	cx: &App,
) -> impl IntoElement + use<> {
	v_flex()
		.gap_0p5()
		.child(div().font_weight(FontWeight::MEDIUM).child(title))
		.child(div().text_sm().child(text))
		.child(link(id, url, cx))
}

/// The address as underlined text; clicking it opens it in the default web browser.
fn link(id: &'static str, url: &'static str, cx: &App) -> impl IntoElement + use<> {
	div()
		.id(id)
		.text_sm()
		.text_color(cx.theme().primary)
		.underline()
		.cursor_pointer()
		.hover(|style| style.opacity(0.8))
		.on_click(move |_, _, cx| cx.open_url(url))
		.child(url)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn credits_every_built_in_theme() {
		let names: Vec<&str> = BUILT_IN_THEMES.iter().map(|f| f.name).collect();
		for name in [
			"Catppuccin",
			"Dracula",
			"Nightfox",
			"One Dark and One Light",
			"Tokyo Night",
		] {
			assert!(names.contains(&name), "{name} is not credited");
		}
		assert!(THEMES_TEXT.contains("MIT"));
	}

	#[test]
	fn top_line_says_vibecoded() {
		assert!(VIBECODED_TITLE.to_lowercase().contains("vibecoded"));
	}

	#[test]
	fn mentions_both_projects() {
		assert!(AUDACIOUS_TITLE.contains("Audacious") && AUDACIOUS_TEXT.contains("Audacious"));
		assert!(ZED_TITLE.contains("Zed") && ZED_TEXT.contains("Zed"));
	}

	#[test]
	fn links_point_to_the_two_projects() {
		assert_eq!(
			AUDACIOUS_URL,
			"https://github.com/audacious-media-player/audacious"
		);
		assert_eq!(ZED_URL, "https://github.com/zed-industries/zed");
	}

	#[test]
	fn every_notice_carries_its_credit_and_full_licence() {
		for notice in NOTICES {
			assert!(!notice.credit.is_empty(), "{} has no credit", notice.name);
			assert!(
				notice.licence.len() > 500,
				"{}: licence text looks incomplete",
				notice.name
			);
		}
		let names: Vec<&str> = NOTICES.iter().map(|n| n.name).collect();
		for name in ["audacious-plugins", "GPUI", "Lucide", "xattr", "Symphonia"] {
			assert!(
				names.iter().any(|n| n.contains(name)),
				"{name} is not credited"
			);
		}
		assert!(NOTICES[0].licence.contains("Copyright 2023 Michel Fleur"));
	}

	#[test]
	fn licences_name_the_copied_work_and_link_to_the_notices() {
		assert!(LICENCES_TEXT.contains("Copyright 2023 Michel Fleur"));
		assert!(LICENCES_TEXT.contains("built-in themes"));
		assert!(LICENCES_URL.ends_with("/THIRD-PARTY-NOTICES.md"));
		assert!(CRATES_URL.ends_with("/THIRD-PARTY-CRATES.md"));
	}
}
