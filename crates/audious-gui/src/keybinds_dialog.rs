//! The Keyboard Shortcuts popup (Help → View Keybinds…): every shortcut and what it does,
//! laid out in three columns.
//!
//! The list lives in the groups below. When you add or change a shortcut in
//! `actions::bind_keys`, update it here too; the `every_binding_is_listed` test checks they
//! still match. The "Menus and popups" group describes the keys bound in `ui/` (dialogs,
//! settings rows, menus), and the "Playlists panel" group what the track keys do in that
//! panel; the test leaves both out, and the "Mouse" group too (drags, not key bindings).

use crate::native_menus::native_menu_bar;
use crate::sound_server::exclusive_output_supported;
use crate::ui::keys::parse_key;
use crate::ui::menu::shortcut_text;
use crate::ui::{ActiveTheme, BASE_REM_PX, WindowExt, h_flex, scaled_px, v_flex};
use gpui::{App, FontWeight, IntoElement, Keystroke, ParentElement, Styled, Window, div};

/// Width of one column of the popup, in pixels at normal size (it grows with Magnification),
/// including the gap next to it.
const COLUMN_WIDTH: f32 = 340.0;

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
		kb(
			&["shift-f"],
			"Play the shown playlist (from its paused track)",
		),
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
		kb(
			&["secondary-e", "secondary-shift-p"],
			"Find a playlist by name",
		),
	],
};

const TRACKS: Group = Group {
	title: "Tracks",
	keybinds: &[
		kb(
			&["w", "up"],
			"Select the track above (from the top, the last)",
		),
		kb(
			&["s", "down"],
			"Select the track below (from the bottom, the first)",
		),
		kb(&["alt-shift-w", "alt-shift-up"], "Move selection up"),
		kb(&["alt-shift-s", "alt-shift-down"], "Move selection down"),
		kb(&["alt-q"], "Move to previous playlist"),
		kb(&["alt-e"], "Move to next playlist"),
		kb(&["f", "enter"], "Play the selected track"),
		kb(&["x", "delete"], "Remove selected tracks"),
		kb(
			&["secondary-z"],
			"Undo (removed / pasted tracks, moved playlists)",
		),
		kb(&["secondary-shift-z"], "Redo"),
		kb(&["secondary-c"], "Copy selected tracks"),
		kb(&["secondary-v"], "Paste tracks (any playlist)"),
		kb(&["secondary-a"], "Select all (library: every row shown)"),
		kb(&["c"], "Back to the playlist, at the playing track"),
		kb(&["secondary-f"], "Find a track"),
		kb(&["secondary-shift-f"], "Find and play a release"),
	],
};

/// Dragging tracks with the mouse, handled in `playlist_view.rs`. "drag" isn't a real key; it
/// is written like one so it shows in a key box ("Shift+Drag", "⇧Drag" on macOS).
const MOUSE: Group = Group {
	title: "Mouse",
	keybinds: &[
		kb(
			&["drag"],
			"Drag tracks: reorder, or copy to another playlist or its tab",
		),
		kb(&["shift-drag"], "Move them to the other playlist instead"),
	],
};

const LIBRARY: Group = Group {
	title: "Library",
	keybinds: &[
		kb(
			&["w"],
			"Move the highlight up (like ↑); from the top row, to the view buttons",
		),
		kb(&["s"], "Move the highlight down (like ↓)"),
		kb(&["d", "right"], "Open artist / release"),
		kb(&["a", "left"], "Close, or go up a level"),
		kb(
			&["f"],
			"Play (like Enter), or use the highlighted view button",
		),
		kb(&["alt-w"], "Go to the search box"),
		kb(&["alt-s"], "Leave the search box (like Esc)"),
		kb(&["secondary-right"], "Open all"),
		kb(&["secondary-left"], "Close all"),
		kb(&["alt-e", "secondary-enter"], "Add to playlist"),
		kb(
			&["secondary-down"],
			"Go to Add / New Playlist (several picked)",
		),
		kb(&["alt-1"], "Show releases"),
		kb(&["alt-2"], "Show artists"),
		kb(&["alt-3"], "Show tracks"),
	],
};

const PLAYLISTS_PANEL: Group = Group {
	title: "Playlists panel",
	keybinds: &[
		kb(&["w", "up"], "Move the highlight up"),
		kb(&["s", "down"], "Move the highlight down"),
		kb(
			&["alt-shift-w", "alt-shift-up"],
			"Move the playlist up (tab to the left)",
		),
		kb(
			&["alt-shift-s", "alt-shift-down"],
			"Move the playlist down (tab to the right)",
		),
		kb(
			&["f", "enter", "shift-f"],
			"Play it from where it was paused, scrolled to its tab and track",
		),
		kb(&["x", "delete"], "Delete the playlist"),
	],
};

const VIEW: Group = Group {
	title: "Focus and view",
	keybinds: &[
		kb(
			&["alt-a", "alt-left"],
			"Focus the library / playlists panel",
		),
		kb(&["alt-d", "alt-right"], "Focus the playlist"),
		kb(&["alt-w", "alt-up"], "Focus the playlist tabs"),
		kb(
			&["alt-s", "alt-down"],
			"From the tabs to the last selected track",
		),
		kb(&["tab"], "Focus playlist / side panel"),
		kb(&["shift-tab"], "Show which panel has focus"),
		kb(&["alt-o"], "Sort menu (playlist columns / library order)"),
		menu_bar_kb(&["f10", "alt-f"], "Open the menus"),
		kb(&["f1"], "Command palette"),
		kb(&["shift-f1"], "Keyboard shortcuts"),
		kb(&["secondary-b"], "Show / hide library"),
		kb(&["secondary-p"], "Show / hide playlists panel"),
		kb(&["secondary-shift-b"], "Show / hide now playing"),
		kb(&["secondary-shift-v"], "Show / hide visualizer"),
		kb(&["shift-v"], "Change visualizer"),
		kb(&["shift-t"], "Change theme"),
		kb(&["f11"], "Full screen"),
		kb(&["shift-f11"], "Full-screen visualizer"),
		kb(&["escape"], "Leave the full-screen visualizer"),
		kb(&["secondary-shift-m"], "Miniplayer"),
		kb(&["escape"], "Leave the miniplayer"),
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

/// Keys inside menus and popups, bound in `ui/overlay.rs`, `ui/setting.rs`, `ui/menu.rs`,
/// `ui/button.rs` and `menu_bar.rs`.
const POPUPS: Group = Group {
	title: "Menus and popups",
	keybinds: &[
		kb(&["w", "up"], "Previous setting / entry"),
		kb(&["s", "down"], "Next setting / entry"),
		kb(&["a", "left"], "Decrease / menu or button to the left"),
		kb(&["d", "right"], "Increase / menu or button to the right"),
		kb(&["q"], "Previous settings page"),
		kb(&["e"], "Next settings page"),
		kb(&["f", "space", "enter"], "Switch on / off, pick"),
		kb(&["tab", "shift-tab"], "Next / previous control"),
		kb(&["escape"], "Close"),
	],
};

/// Every group of the popup, in reading order.
const GROUPS: [&Group; 9] = [
	&PLAYBACK,
	&PLAYLISTS,
	&TRACKS,
	&MOUSE,
	&LIBRARY,
	&PLAYLISTS_PANEL,
	&VIEW,
	&APP,
	&POPUPS,
];

/// How many columns fit a window `window_width` pixels wide, in pixels at normal size. Wide,
/// short windows (21:9 monitors) get four, so the popup stays low enough to see without
/// scrolling.
fn column_count(window_width: f32, window_height: f32) -> usize {
	let wide_and_short = window_width / window_height >= 2.0;
	match window_width {
		w if w >= 1500.0 && wide_and_short => 4,
		w if w >= 1000.0 => 3,
		w if w >= 700.0 => 2,
		_ => 1,
	}
}

/// How tall a group is, in rows: its heading plus the shortcuts shown on this system.
fn group_rows(group: &Group) -> usize {
	1 + group
		.keybinds
		.iter()
		.filter(|keybind| (keybind.shown)())
		.count()
}

/// Splits the groups, in order, into `count` columns of about the same height, so no column
/// is much taller than the others.
fn split_into_columns(groups: &[&'static Group], count: usize) -> Vec<Vec<&'static Group>> {
	let total: usize = groups.iter().map(|group| group_rows(group)).sum();
	let mut columns: Vec<Vec<&'static Group>> = vec![Vec::new(); count];
	let mut rows_so_far = 0;
	for group in groups {
		let rows = group_rows(group);
		// The column the middle of this group falls into if all columns had the same height.
		let middle = rows_so_far + rows / 2;
		let column = (middle * count / total.max(1)).min(count - 1);
		columns[column].push(group);
		rows_so_far += rows;
	}
	columns
}

/// Opens the Keyboard Shortcuts popup, centred over `window`. Esc or a click outside closes it.
/// Its width and number of columns follow the window's size and the Magnification setting.
pub fn open(window: &mut Window, cx: &mut App) {
	// The window's size as if it were at normal size: magnified 2x, a 2000 pixel wide window
	// has room for as much as a 1000 pixel one, so it gets fewer, wider columns.
	let magnification = f32::from(window.rem_size()) / BASE_REM_PX;
	let size = window.viewport_size();
	let window_width = f32::from(size.width) / magnification;
	let window_height = f32::from(size.height).max(1.0) / magnification;
	let columns = split_into_columns(&GROUPS, column_count(window_width, window_height));
	let width = columns.len() as f32 * COLUMN_WIDTH;
	window.open_dialog(cx, move |dialog, window, cx| {
		dialog
			.title("Keyboard Shortcuts")
			.w(scaled_px(width, window))
			.max_w(scaled_px(width, window))
			.child(body(&columns, cx))
	});
}

/// The columns side by side.
fn body(columns: &[Vec<&'static Group>], cx: &App) -> impl IntoElement {
	h_flex()
		.items_start()
		.gap_6()
		.children(columns.iter().map(|groups| column(groups, cx)))
}

/// One column: its groups stacked top to bottom. `flex_1` makes the columns share the width
/// equally.
fn column(groups: &[&Group], cx: &App) -> impl IntoElement {
	v_flex()
		.flex_1()
		.min_w_0()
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

/// What the shortcut does on the left, each of its keys in a small box on the right. If the
/// column is too narrow, the description wraps onto a second line rather than running under
/// the keys.
fn row(keybind: &Keybind, cx: &App) -> impl IntoElement {
	h_flex()
		.justify_between()
		.gap_3()
		.text_sm()
		.child(div().flex_1().min_w_0().child(keybind.description))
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
	let parsed: Result<Vec<Keystroke>, _> = keys.split_whitespace().map(parse_key).collect();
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
		// Two of these describe keys bound elsewhere (the track keys, as the playlists panel and
		// popups use them), so they would list those keys twice; the mouse group lists drags.
		let described_elsewhere = [POPUPS.title, PLAYLISTS_PANEL.title, MOUSE.title];
		all_groups()
			.filter(|group| !described_elsewhere.contains(&group.title))
			.flat_map(|group| group.keybinds.iter())
			.flat_map(|keybind| keybind.keys.iter().copied())
			.collect()
	}

	/// Every group in the popup, the menus-and-popups one included.
	fn all_groups() -> impl Iterator<Item = &'static Group> {
		GROUPS.into_iter()
	}

	/// The key strings in `actions::bind_keys` and `app_bindings`, read straight from the source
	/// so the test notices when a shortcut is added there but not here.
	fn bound_keys() -> Vec<&'static str> {
		let source = include_str!("actions.rs");
		// `bind_keys` binds the keys of `app_bindings` plus the platform-dependent ones.
		["pub fn bind_keys", "fn app_bindings"]
			.into_iter()
			.flat_map(|function| {
				let start = source
					.find(function)
					.unwrap_or_else(|| panic!("actions.rs has {function}"));
				let end = start
					+ source[start..]
						.find("\n}")
						.unwrap_or_else(|| panic!("{function} has a closing brace"));
				source[start..end]
					.split("bind(\"")
					.skip(1)
					.filter_map(|rest| rest.split('"').next())
			})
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

	/// The key strings of every `bind("...")` in `source`.
	fn keys_in(source: &'static str) -> impl Iterator<Item = &'static str> {
		source
			.split("bind(\"")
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
			.map(|key| parse_key(key).expect("valid key in a binding"))
			.collect()
	}

	#[test]
	fn drags_show_like_keys() {
		if cfg!(target_os = "macos") {
			assert_eq!(key_label("drag"), "Drag");
			assert_eq!(key_label("shift-drag"), "⇧Drag");
		} else {
			assert_eq!(key_label("drag"), "Drag");
			assert_eq!(key_label("shift-drag"), "Shift+Drag");
		}
	}

	#[test]
	fn no_binding_clashes_with_kde() {
		let kde: Vec<Keystroke> = KDE_DEFAULTS
			.iter()
			.map(|key| parse_key(key).expect("valid KDE key"))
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
	fn wide_short_windows_get_four_columns() {
		// 21:9 (3440 x 1440) gets four; 16:9 (1920 x 1080) and a small window get fewer.
		assert_eq!(column_count(3440.0, 1440.0), 4);
		assert_eq!(column_count(1920.0, 1080.0), 3);
		assert_eq!(column_count(800.0, 600.0), 2);
		assert_eq!(column_count(500.0, 600.0), 1);
	}

	#[test]
	fn columns_are_balanced_and_keep_every_group() {
		for count in 1..=4 {
			let columns = split_into_columns(&GROUPS, count);
			assert_eq!(columns.len(), count);
			let in_order: Vec<&str> = columns.iter().flatten().map(|group| group.title).collect();
			let expected: Vec<&str> = GROUPS.iter().map(|group| group.title).collect();
			assert_eq!(in_order, expected);
			let heights: Vec<usize> = columns
				.iter()
				.map(|column| column.iter().map(|group| group_rows(group)).sum())
				.collect();
			let tallest = heights.iter().max().copied().unwrap_or(0);
			let total: usize = heights.iter().sum();
			// Groups can't be split, so allow the tallest column to be up to one big group
			// (16 rows) over an even share.
			assert!(tallest <= total / count + 16, "{heights:?}");
		}
	}

	#[test]
	fn every_key_string_is_valid() {
		let every_key = all_groups()
			.flat_map(|group| group.keybinds.iter())
			.flat_map(|keybind| keybind.keys.iter());
		for keys in every_key {
			for key in keys.split_whitespace() {
				assert!(parse_key(key).is_ok(), "can't read key {key:?}");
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
