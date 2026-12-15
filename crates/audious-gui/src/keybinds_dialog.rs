//! The Keyboard Shortcuts popup (Help → View Keybinds…): every shortcut and what it does,
//! laid out in three columns.
//!
//! The list lives in the groups below. When you add or change a shortcut in
//! `actions::bind_keys`, update it here too; the `every_binding_is_listed` test checks they
//! still match. The "Menus and popups" group describes the keys bound in `ui/` (dialogs,
//! settings rows, menus); the test leaves it out.

use crate::native_menus::native_menu_bar;
use crate::sound_server::exclusive_output_supported;
use crate::ui::menu::shortcut_text;
use crate::ui::{ActiveTheme, WindowExt, h_flex, v_flex};
use gpui::{App, FontWeight, IntoElement, Keystroke, ParentElement, Styled, Window, div, px};

/// Width of the popup, in pixels. Wide enough for three columns side by side.
const KEYBINDS_WIDTH: f32 = 980.0;

/// One shortcut: the keys that do it, in GPUI's notation (as written in
/// `actions::bind_keys`, e.g. `"secondary-shift-s"`), and what pressing them does. Most actions
/// have a WASD key and its arrow-key twin.
struct Keybind {
	keys: &'static [&'static str],
	description: &'static str,
	/// Whether the shortcut exists on this system. Most always do; exclusive output and the
	/// in-window menu bar don't exist everywhere.
	shown: fn() -> bool,
}

/// A heading with the shortcuts listed under it.
struct Group {
	title: &'static str,
	keybinds: &'static [Keybind],
}

/// Short way to write a [`Keybind`] in the tables below.
const fn kb(keys: &'static [&'static str], description: &'static str) -> Keybind {
	Keybind {
		keys,
		description,
		shown: everywhere,
	}
}

/// A [`Keybind`] for exclusive output, hidden on systems that don't have it.
const fn exclusive_kb(keys: &'static [&'static str], description: &'static str) -> Keybind {
	Keybind {
		keys,
		description,
		shown: exclusive_output_supported,
	}
}

/// A [`Keybind`] for the in-window menu bar, hidden where the menus live in the system's menu
/// bar instead (macOS).
const fn menu_bar_kb(keys: &'static [&'static str], description: &'static str) -> Keybind {
	Keybind {
		keys,
		description,
		shown: in_window_menu_bar,
	}
}

/// For shortcuts that exist on every system.
fn everywhere() -> bool {
	true
}

/// True where the menus are drawn inside the window (everywhere but macOS).
fn in_window_menu_bar() -> bool {
	!native_menu_bar()
}

const PLAYBACK: Group = Group {
	title: "Playback",
	keybinds: &[
		kb(&["space"], "Play / pause"),
		kb(&["shift-space"], "Stop"),
		kb(&["a", "left"], "Seek backward"),
		kb(&["d", "right"], "Seek forward"),
		kb(&["shift-a", "shift-left"], "Previous track"),
		kb(&["shift-d", "shift-right"], "Next track"),
		kb(&["shift-w", "shift-up"], "Volume up"),
		kb(&["shift-s", "shift-down"], "Volume down"),
		kb(&["v"], "Mute / unmute"),
		kb(&["r"], "Repeat: off, playlist, track"),
		kb(&["shift-r"], "Shuffle on / off"),
	],
};

const PLAYLISTS: Group = Group {
	title: "Playlists",
	keybinds: &[
		kb(&["q", "secondary-pageup"], "Previous playlist"),
		kb(&["e", "secondary-pagedown"], "Next playlist"),
		kb(&["shift-q", "secondary-shift-pageup"], "Move playlist left"),
		kb(
			&["shift-e", "secondary-shift-pagedown"],
			"Move playlist right",
		),
		kb(&["secondary-t"], "New playlist"),
		kb(&["secondary-w"], "Close playlist"),
		kb(&["secondary-shift-t"], "Reopen closed playlist"),
		kb(&["f2"], "Rename playlist"),
		kb(&["secondary-e"], "Find a playlist by name"),
	],
};

const TRACKS: Group = Group {
	title: "Tracks",
	keybinds: &[
		kb(&["w", "up"], "Select the track above"),
		kb(&["s", "down"], "Select the track below"),
		kb(&["alt-w", "alt-up"], "Move selection up"),
		kb(&["alt-s", "alt-down"], "Move selection down"),
		kb(&["alt-q"], "Move to previous playlist"),
		kb(&["alt-e"], "Move to next playlist"),
		kb(&["f", "enter"], "Play the selected track"),
		kb(&["x", "delete"], "Remove selected tracks"),
		kb(&["secondary-z"], "Undo removing / pasting tracks"),
		kb(&["secondary-shift-z"], "Redo removing / pasting tracks"),
		kb(&["secondary-c"], "Copy selected tracks"),
		kb(&["secondary-v"], "Paste tracks (any playlist)"),
		kb(&["secondary-a"], "Select all (library: every row shown)"),
		kb(&["c"], "Scroll to the playing track"),
		kb(&["secondary-f"], "Find a track"),
	],
};

const LIBRARY: Group = Group {
	title: "Library (typing a letter searches)",
	keybinds: &[
		kb(&["right"], "Open artist / album"),
		kb(&["left"], "Close, or go up a level"),
		kb(&["secondary-right"], "Open all"),
		kb(&["secondary-left"], "Close all"),
		kb(&["alt-e", "secondary-enter"], "Add to playlist"),
		kb(
			&["secondary-down"],
			"Go to Add / New Playlist (several picked)",
		),
		kb(&["alt-1"], "Show artists"),
		kb(&["alt-2"], "Show releases"),
		kb(&["alt-3"], "Show tracks"),
	],
};

const VIEW: Group = Group {
	title: "Focus and view",
	keybinds: &[
		kb(&["alt-a", "alt-left"], "Focus the library"),
		kb(&["alt-d", "alt-right"], "Focus the playlist"),
		kb(&["tab"], "Focus playlist / library"),
		kb(&["shift-tab"], "Show which panel has focus"),
		kb(&["alt-o"], "Sort menu (playlist columns / library order)"),
		menu_bar_kb(&["f10", "alt-f"], "Open the menus"),
		kb(&["f1"], "Command palette"),
		kb(&["shift-f1"], "Keyboard shortcuts"),
		kb(&["secondary-b"], "Show / hide library"),
		kb(&["secondary-shift-b"], "Show / hide now playing"),
		kb(&["secondary-shift-v"], "Show / hide visualizer"),
		kb(&["f11"], "Full screen"),
		kb(&["shift-f11"], "Full-screen visualizer"),
		kb(&["escape"], "Leave the full-screen visualizer"),
		kb(&["l"], "Show / hide lyrics"),
	],
};

const APP: Group = Group {
	title: "Popups",
	keybinds: &[
		kb(&["secondary-o"], "Open files"),
		kb(&["secondary-shift-s"], "Settings"),
		kb(&["secondary-shift-e"], "Effects"),
		kb(&["secondary-shift-q"], "Equalizer"),
		kb(&["secondary-shift-g"], "ReplayGain"),
		exclusive_kb(&["secondary-shift-d"], "Choose output device"),
		exclusive_kb(&["secondary-shift-x"], "Exclusive output on / off"),
		kb(&["secondary-q"], "Quit"),
	],
};

/// Keys inside menus and popups, bound in `ui/overlay.rs`, `ui/setting.rs`, `ui/menu.rs`
/// and `menu_bar.rs`.
const POPUPS: Group = Group {
	title: "Menus and popups",
	keybinds: &[
		kb(&["w", "up"], "Previous setting / entry"),
		kb(&["s", "down"], "Next setting / entry"),
		kb(&["a", "left"], "Decrease / menu to the left"),
		kb(&["d", "right"], "Increase / menu to the right"),
		kb(&["q"], "Previous settings page"),
		kb(&["e"], "Next settings page"),
		kb(&["f", "space"], "Switch on / off, pick"),
		kb(&["escape"], "Close"),
	],
};

/// The three columns of the popup, left to right, each a stack of groups.
const COLUMNS: [&[Group]; 3] = [
	&[PLAYBACK, PLAYLISTS],
	&[TRACKS, LIBRARY],
	&[VIEW, APP, POPUPS],
];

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
		.children(
			group
				.keybinds
				.iter()
				.filter(|keybind| (keybind.shown)())
				.map(|keybind| row(keybind, cx)),
		)
}

/// What the shortcut does on the left, each of its keys in a small box on the right.
fn row(keybind: &Keybind, cx: &App) -> impl IntoElement {
	h_flex()
		.justify_between()
		.gap_3()
		.text_sm()
		.child(div().child(keybind.description))
		.child(
			h_flex()
				.flex_none()
				.gap_1()
				.children(keybind.keys.iter().map(|keys| key_box(keys, cx))),
		)
}

/// One shortcut's keys in a small box, e.g. "Shift+A".
fn key_box(keys: &str, cx: &App) -> impl IntoElement {
	let theme = cx.theme();
	// Never squeezed onto two lines ("Alt" over "+W") when the description is long.
	div()
		.flex_none()
		.whitespace_nowrap()
		.px_1p5()
		.rounded_sm()
		.border_1()
		.border_color(theme.border)
		.bg(theme.muted)
		.text_xs()
		.child(key_label(keys))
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

	/// Every app-wide key string listed in the popup, in order (the menus-and-popups group's
	/// keys come from `ui/`, not `actions::bind_keys`, so they are left out).
	fn listed_keys() -> Vec<&'static str> {
		all_groups()
			.filter(|group| group.title != POPUPS.title)
			.flat_map(|group| group.keybinds.iter())
			.flat_map(|keybind| keybind.keys.iter().copied())
			.collect()
	}

	/// Every group in the popup, the menus-and-popups one included.
	fn all_groups() -> impl Iterator<Item = &'static Group> {
		COLUMNS.iter().flat_map(|groups| groups.iter())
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

	/// Global shortcuts KDE Plasma sets up out of the box (from its default
	/// `kglobalshortcutsrc` and the shortcut files Plasma and KDE apps such as KRunner,
	/// Spectacle, Yakuake and KTorrent install). Every Meta and Ctrl+Alt combination is ruled
	/// out separately in the test, so none of those are listed here.
	const KDE_DEFAULTS: &[&str] = &[
		"alt-tab",
		"alt-shift-tab",
		"alt-`",
		"alt-~",
		"alt-space",
		"alt-f1",
		"alt-f2",
		"alt-f3",
		"alt-f4",
		"ctrl-f1",
		"ctrl-f2",
		"ctrl-f3",
		"ctrl-f4",
		"ctrl-f7",
		"ctrl-f9",
		"ctrl-f10",
		"ctrl-f12",
		"ctrl-escape",
		"f12",
		"print",
		"shift-print",
		"alt-shift-p",
		"alt-shift-t",
	];

	/// The key strings of every `KeyBinding::new("...")` in `source`.
	fn keys_in(source: &'static str) -> impl Iterator<Item = &'static str> {
		source
			.split("KeyBinding::new(\"")
			.skip(1)
			.filter_map(|rest| rest.split('"').next())
	}

	/// Every keystroke the app binds anywhere: the app-wide keys and those of the widgets.
	fn every_bound_keystroke() -> Vec<Keystroke> {
		let sources = [
			include_str!("actions.rs"),
			include_str!("menu_bar.rs"),
			include_str!("ui/overlay.rs"),
			include_str!("ui/button.rs"),
			include_str!("ui/menu.rs"),
			include_str!("ui/setting.rs"),
			include_str!("ui/text_input.rs"),
		];
		sources
			.into_iter()
			.flat_map(keys_in)
			.flat_map(str::split_whitespace)
			.map(|key| Keystroke::parse(key).expect("valid key in a binding"))
			.collect()
	}

	#[test]
	fn no_binding_clashes_with_kde() {
		let kde: Vec<Keystroke> = KDE_DEFAULTS
			.iter()
			.map(|key| Keystroke::parse(key).expect("valid KDE key"))
			.collect();
		let bound = every_bound_keystroke();
		assert!(bound.len() > 50, "found too few bindings: {}", bound.len());
		for key in bound {
			let m = &key.modifiers;
			// On macOS `secondary` means ⌘, the usual shortcut key there, so the Meta rule only
			// applies where KDE runs.
			if cfg!(target_os = "linux") {
				assert!(!m.platform, "{key:?} uses Meta, which KDE keeps for itself");
			}
			assert!(
				!(m.control && m.alt),
				"{key:?} uses Ctrl+Alt, where KDE and its apps put global shortcuts"
			);
			let clash = kde
				.iter()
				.any(|k| k.modifiers == key.modifiers && k.key == key.key);
			assert!(!clash, "{key:?} is a KDE Plasma default shortcut");
		}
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
		let every_key = all_groups()
			.flat_map(|group| group.keybinds.iter())
			.flat_map(|keybind| keybind.keys.iter());
		for keys in every_key {
			for key in keys.split_whitespace() {
				assert!(Keystroke::parse(key).is_ok(), "can't read key {key:?}");
			}
		}
	}

	#[test]
	fn labels_match_the_menus() {
		if cfg!(target_os = "macos") {
			assert_eq!(key_label("ctrl-shift-p"), "⌃⇧P");
			assert_eq!(key_label("secondary-k secondary-t"), "⌘K ⌘T");
		} else {
			assert_eq!(key_label("ctrl-shift-p"), "Ctrl+Shift+P");
			assert_eq!(key_label("secondary-k secondary-t"), "Ctrl+K Ctrl+T");
		}
	}
}
