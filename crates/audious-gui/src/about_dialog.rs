//! The About popup (About → About Audious…): what the app is, that it's vibecoded, and the two
//! projects it's built on (Audacious and Zed), plus the licence notices for code taken from
//! other projects.
//!
//! The same content is also shown as the About page of the Settings window (see
//! `settings_dialog.rs`), through [`body`].
//!
//! The text lives in the constants below so it's easy to edit.

use crate::ui::{ActiveTheme, WindowExt, v_flex};
use gpui::{
	App, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
	Styled, Window, div, px,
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
	panels that dock, a command palette (Ctrl+Shift+P), quick search, and Zed's colour themes.";

const LICENCES_URL: &str = "https://github.com/mnstr0/audious/blob/main/THIRD-PARTY-NOTICES.md";
const LICENCES_TITLE: &str = "Licences";
/// The copyright lines of code taken from other projects. The full licence texts are in
/// `THIRD-PARTY-NOTICES.md`, which the link below this text opens.
const LICENCES_TEXT: &str = "Audious is licensed under MIT or Apache-2.0. It includes the \
	Background Music effect from audacious-plugins (Copyright 2023 Michel Fleur, BSD 2-clause), \
	colours from Zed's One Dark theme (Copyright (c) 2014 GitHub Inc., MIT), GPUI (Copyright \
	2022 - 2025 Zed Industries, Inc., Apache-2.0) and Lucide icons (ISC). Full notices:";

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
		.child(project_section(
			"licences-link",
			LICENCES_TITLE,
			LICENCES_TEXT,
			LICENCES_URL,
			cx,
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
	fn licences_name_the_copied_work_and_link_to_the_notices() {
		assert!(LICENCES_TEXT.contains("Copyright 2023 Michel Fleur"));
		assert!(LICENCES_TEXT.contains("Copyright (c) 2014 GitHub Inc."));
		assert!(LICENCES_URL.ends_with("/THIRD-PARTY-NOTICES.md"));
	}
}
