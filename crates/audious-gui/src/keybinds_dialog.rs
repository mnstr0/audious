//! The Keyboard Shortcuts popup (Help → View Keybinds…): every app-wide shortcut and what it
//! does, laid out in three columns so it fits without scrolling.
//!
//! The list lives in [`COLUMNS`] below. When you add or change a shortcut in
//! `actions::bind_keys`, update it here too; the `every_binding_is_listed` test checks they
//! still match.

use crate::ui::menu::shortcut_text;
use crate::ui::{ActiveTheme, WindowExt, h_flex, v_flex};
use gpui::{App, FontWeight, IntoElement, Keystroke, ParentElement, Styled, Window, div, px};

/// Width of the popup, in pixels. Wide enough for three columns side by side.
const KEYBINDS_WIDTH: f32 = 900.0;

/// One shortcut: the keys in GPUI's notation (as written in `actions::bind_keys`, e.g.
/// `"ctrl-shift-p"`), and what pressing them does.
struct Keybind {
	keys: &'static str,
	description: &'static str,
}

/// A heading with the shortcuts listed under it.
struct Group {
	title: &'static str,
	keybinds: &'static [Keybind],
}

/// Short way to write a [`Keybind`] in the tables below.
const fn kb(keys: &'static str, description: &'static str) -> Keybind {
	Keybind { keys, description }
}

const PLAYBACK: Group = Group {
	title: "Playback",
	keybinds: &[
		kb("space", "Play / pause"),
		kb("ctrl-.", "Stop"),
		kb("ctrl-right", "Next track"),
		kb("ctrl-left", "Previous track"),
		kb("right", "Seek forward"),
		kb("left", "Seek backward"),
		kb("ctrl-up", "Volume up"),
		kb("ctrl-down", "Volume down"),
		kb("m", "Mute / unmute"),
		kb("s", "Shuffle on / off"),
		kb("r", "Repeat: off, playlist, track"),
	],
};

const APP: Group = Group {
	title: "App",
	keybinds: &[
		kb("ctrl-o", "Open files"),
		kb("ctrl-,", "Settings"),
		kb("ctrl-shift-e", "Effects"),
		kb("ctrl-shift-q", "Equalizer"),
		kb("ctrl-shift-o", "Choose output device"),
		kb("ctrl-shift-x", "Exclusive output on / off"),
		kb("ctrl-q", "Quit"),
	],
};

const TRACKS: Group = Group {
	title: "Tracks",
	keybinds: &[
		kb("enter", "Play the selected track"),
		kb("ctrl-enter", "Library: add to playlist"),
		kb("right", "Library: open artist / album"),
		kb("left", "Library: close, or go up a level"),
		kb("delete", "Remove selected tracks"),
		kb("ctrl-a", "Select all"),
		kb("up", "Select the track above"),
		kb("down", "Select the track below"),
		kb("alt-up", "Move selection up"),
		kb("alt-down", "Move selection down"),
		kb("ctrl-p", "Find a track"),
		kb("ctrl-j", "Scroll to the playing track"),
	],
};

const PLAYLISTS: Group = Group {
	title: "Playlists",
	keybinds: &[
		kb("ctrl-t", "New playlist"),
		kb("ctrl-w", "Close playlist"),
		kb("ctrl-shift-t", "Reopen closed playlist"),
		kb("f2", "Rename playlist"),
		kb("ctrl-pagedown", "Next playlist"),
		kb("ctrl-pageup", "Previous playlist"),
		kb("ctrl-e", "Find a playlist by name"),
	],
};

const VIEW: Group = Group {
	title: "View",
	keybinds: &[
		kb("ctrl-b", "Show / hide library"),
		kb("shift-tab", "Focus playlist / library"),
		kb("tab", "Show which panel has focus"),
		kb("ctrl-alt-b", "Show / hide now playing"),
		kb("ctrl-alt-v", "Show / hide visualizer"),
		kb("f11", "Full screen"),
		kb("ctrl-shift-p", "Command palette"),
		kb("ctrl-k ctrl-t", "Select theme"),
	],
};

/// The three columns of the popup, left to right, each a stack of groups.
const COLUMNS: [&[Group]; 3] = [&[PLAYBACK, APP], &[TRACKS], &[PLAYLISTS, VIEW]];

/// Opens the Keyboard Shortcuts popup, centred over `window`. Esc or a click outside closes it.
pub fn open(window: &mut Window, cx: &mut App) {
	window.open_dialog(cx, |dialog, _, cx| {
		dialog
			.title("Keyboard Shortcuts")
			.w(px(KEYBINDS_WIDTH))
			.max_w(px(KEYBINDS_WIDTH))
			.child(body(cx))
	});
}

/// The three columns side by side.
fn body(cx: &App) -> impl IntoElement {
	h_flex()
		.items_start()
		.gap_6()
		.children(COLUMNS.iter().map(|groups| column(groups, cx)))
}

/// One column: its groups stacked top to bottom. `flex_1` makes the columns share the width
/// equally.
fn column(groups: &[Group], cx: &App) -> impl IntoElement {
	v_flex()
		.flex_1()
		.gap_4()
		.children(groups.iter().map(|group| group_section(group, cx)))
}

/// A muted heading with one row per shortcut under it.
fn group_section(group: &Group, cx: &App) -> impl IntoElement {
	v_flex()
		.gap_1()
		.child(
			div()
				.text_sm()
				.font_weight(FontWeight::SEMIBOLD)
				.text_color(cx.theme().muted_foreground)
				.child(group.title),
		)
		.children(group.keybinds.iter().map(|keybind| row(keybind, cx)))
}

/// What the shortcut does on the left, its keys in a small box on the right.
fn row(keybind: &Keybind, cx: &App) -> impl IntoElement {
	let theme = cx.theme();
	h_flex()
		.justify_between()
		.gap_3()
		.text_sm()
		.child(div().child(keybind.description))
		.child(
			div()
				.flex_none()
				.px_1p5()
				.rounded_sm()
				.border_1()
				.border_color(theme.border)
				.bg(theme.muted)
				.text_xs()
				.child(key_label(keybind.keys)),
		)
}

/// Turns GPUI key notation into the text the menus show, e.g. `"ctrl-k ctrl-t"` becomes
/// "Ctrl+K Ctrl+T". If the notation can't be read (a typo in the table), the raw text is
/// shown instead of crashing.
fn key_label(keys: &str) -> String {
	let parsed: Result<Vec<Keystroke>, _> = keys.split_whitespace().map(Keystroke::parse).collect();
	match parsed {
		Ok(keystrokes) => shortcut_text(&keystrokes),
		Err(_) => keys.to_string(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Every key string listed in the popup, in order.
	fn listed_keys() -> Vec<&'static str> {
		COLUMNS
			.iter()
			.flat_map(|groups| groups.iter())
			.flat_map(|group| group.keybinds.iter())
			.map(|keybind| keybind.keys)
			.collect()
	}

	/// The key strings in `actions::bind_keys`, read straight from its source code so the test
	/// notices when a shortcut is added there but not here.
	fn bound_keys() -> Vec<&'static str> {
		let source = include_str!("actions.rs");
		let start = source
			.find("pub fn bind_keys")
			.expect("actions.rs has bind_keys");
		let end = start
			+ source[start..]
				.find("\n}")
				.expect("bind_keys has a closing brace");
		source[start..end]
			.split("KeyBinding::new(\"")
			.skip(1)
			.filter_map(|rest| rest.split('"').next())
			.collect()
	}

	#[test]
	fn every_binding_is_listed() {
		let mut listed = listed_keys();
		let mut bound = bound_keys();
		listed.sort_unstable();
		bound.sort_unstable();
		assert_eq!(listed, bound);
	}

	#[test]
	fn every_key_string_is_valid() {
		for keys in listed_keys() {
			for key in keys.split_whitespace() {
				assert!(Keystroke::parse(key).is_ok(), "can't read key {key:?}");
			}
		}
	}

	#[test]
	fn labels_match_the_menus() {
		assert_eq!(key_label("ctrl-shift-p"), "Ctrl+Shift+P");
		assert_eq!(key_label("ctrl-k ctrl-t"), "Ctrl+K Ctrl+T");
	}
}
