//! The menus in the macOS menu bar at the top of the screen.
//!
//! On macOS, apps keep their menus there rather than inside the window, so Audious hands
//! GPUI the same menus as the in-window menu bar (`menu_bar.rs`) and doesn't draw that one.
//!
//! GPUI's native menus only hold a name and an action, so compared with the in-window menus:
//! - On/off entries can't show a checkmark. Instead their names say what choosing them will
//!   do, as Mac apps do ("Hide Visualizer" while it shows, "Show Visualizer" while it
//!   doesn't). [`install`] rebuilds the menus whenever one of those settings changes.
//! - Entries for features that don't exist yet are left out rather than greyed out.
//! - Full screen is left out of View: macOS adds its own "Enter Full Screen" there.
//! - Mac conventions: About, Settings and Quit sit in the app menu (the bold one titled with
//!   the app's name), and the playlist (tab) commands sit in File, like New Tab and Close
//!   Tab in Safari. Settings is also in File, where it is on Linux.
//!
//! The shortcuts shown next to each entry come from the key bindings in `actions.rs`.
//! A test checks that these menus and `menu_bar.rs` offer the same actions.

use audious_library::Settings;
use audious_library::settings::{LeftPanel, Repeat};
use gpui::{App, Entity, Menu, MenuItem, SystemMenuType};

use crate::actions::*;
use crate::menu_bar::repeat_label;
use crate::state::AppState;

/// True where the menus live in the system's menu bar instead of inside the window (macOS).
///
/// `cfg!` is a compile-time true/false, so the code on both sides of an `if` using it is
/// still compiled and checked on every platform.
pub fn native_menu_bar() -> bool {
	cfg!(target_os = "macos")
}

/// The settings the menu names depend on. When none of them changed, the menus are left alone.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MenuState {
	library: bool,
	playlists: bool,
	now_playing: bool,
	seek_bar_at_top: bool,
	visualizer: bool,
	visualizer_60fps: bool,
	shuffle: bool,
	repeat: Repeat,
	bit_perfect: bool,
	exclusive: bool,
}

impl MenuState {
	fn from_settings(s: &Settings) -> Self {
		MenuState {
			library: s.left_dock.visible && s.left_panel == LeftPanel::Library,
			playlists: s.left_dock.visible && s.left_panel == LeftPanel::Playlists,
			now_playing: s.right_dock.visible,
			seek_bar_at_top: s.seek_bar_at_top,
			visualizer: s.visualizer,
			visualizer_60fps: s.visualizer_60fps,
			shuffle: s.shuffle,
			repeat: s.repeat,
			bit_perfect: s.bit_perfect_mode(),
			exclusive: s.exclusive,
		}
	}
}

/// Puts Audious's menus in the system menu bar, and renames the on/off entries whenever their
/// setting changes. Call once at startup, on macOS only.
pub fn install(state: &Entity<AppState>, cx: &mut App) {
	let mut shown = MenuState::from_settings(&state.read(cx).settings);
	cx.set_menus(menus(shown));
	// `observe` runs this every time the app state changes (that includes playback progress,
	// many times a second), so the menus are only rebuilt when a name would change.
	cx.observe(state, move |state, cx| {
		let now = MenuState::from_settings(&state.read(cx).settings);
		if now != shown {
			shown = now;
			cx.set_menus(menus(now));
		}
	})
	.detach();
}

/// Every menu, left to right. The first is the app menu, which macOS titles with the app's name.
fn menus(state: MenuState) -> Vec<Menu> {
	vec![
		app_menu(),
		file_menu(),
		playlist_menu(),
		output_menu(state),
		view_menu(state),
		help_menu(),
	]
}

fn menu(name: &'static str, items: Vec<MenuItem>) -> Menu {
	Menu {
		name: name.into(),
		items,
		disabled: false,
	}
}

/// `on` picks the first name, otherwise the second: `show_hide(true, "Hide X", "Show X")`.
fn show_hide(on: bool, when_on: &'static str, when_off: &'static str) -> &'static str {
	if on { when_on } else { when_off }
}

fn app_menu() -> Menu {
	menu(
		"Audious",
		vec![
			MenuItem::action("About Audious", OpenAbout),
			MenuItem::separator(),
			MenuItem::action("Settings…", OpenSettings),
			MenuItem::separator(),
			MenuItem::os_submenu("Services", SystemMenuType::Services),
			MenuItem::separator(),
			MenuItem::action("Quit Audious", Quit),
		],
	)
}

fn file_menu() -> Menu {
	menu(
		"File",
		vec![
			MenuItem::action("Open Files…", OpenFiles),
			MenuItem::action("Import Playlist…", ImportPlaylist),
			MenuItem::action(
				"Import Audacious Playlists and Library",
				ImportFromAudacious,
			),
			MenuItem::action("Export Playlist…", ExportPlaylist),
			MenuItem::action("Export All Playlists…", ExportAllPlaylists),
			MenuItem::separator(),
			MenuItem::action("New Playlist", NewPlaylist),
			MenuItem::action("Close Playlist", ClosePlaylist),
			MenuItem::action("Reopen Closed Playlist", ReopenClosedPlaylist),
			MenuItem::action("Rename Playlist…", RenamePlaylist),
			MenuItem::separator(),
			MenuItem::action("Settings…", OpenSettings),
		],
	)
}

fn playlist_menu() -> Menu {
	menu(
		"Playlist",
		vec![
			MenuItem::action("Next Playlist", NextPlaylist),
			MenuItem::action("Previous Playlist", PreviousPlaylist),
			MenuItem::action("Find Playlist…", FindPlaylist),
			MenuItem::action("Move Playlist Left", MovePlaylistLeft),
			MenuItem::action("Move Playlist Right", MovePlaylistRight),
			MenuItem::separator(),
			MenuItem::action("Scroll to Playing Track", ScrollToPlaying),
			MenuItem::action("Find Track…", FindTrack),
			MenuItem::action("Find Release…", FindRelease),
			MenuItem::action("Remove Selected Tracks", RemoveSelected),
			MenuItem::action("Undo", UndoRemove),
			MenuItem::action("Redo", RedoRemove),
			MenuItem::action("Copy Selected Tracks", CopyTracks),
			MenuItem::action("Paste Tracks", PasteTracks),
			MenuItem::action(
				"Move Selected Tracks to Previous Playlist",
				MoveToPreviousPlaylist,
			),
			MenuItem::action("Move Selected Tracks to Next Playlist", MoveToNextPlaylist),
			MenuItem::separator(),
			MenuItem::action("Sort…", SortMenu),
			MenuItem::action("Remove Duplicates", RemoveDuplicates),
			MenuItem::separator(),
			MenuItem::action("Rescan Library", RescanLibrary),
		],
	)
}

fn output_menu(state: MenuState) -> Menu {
	menu(
		"Output",
		vec![
			MenuItem::action("Volume Up", VolumeUp),
			MenuItem::action("Volume Down", VolumeDown),
			MenuItem::action("Mute", ToggleMute),
			MenuItem::separator(),
			MenuItem::action(
				show_hide(
					state.exclusive,
					"Turn Exclusive Output Off",
					"Turn Exclusive (Bit-Perfect) Output On",
				),
				ToggleExclusive,
			),
			MenuItem::action("Choose Exclusive Device…", ChooseExclusiveCard),
			MenuItem::action(
				show_hide(
					state.bit_perfect,
					"Turn Bit-Perfect Off (Effects and ReplayGain Back On)",
					"Turn Bit-Perfect On (Effects and ReplayGain Off)",
				),
				ToggleBitPerfect,
			),
			MenuItem::separator(),
			MenuItem::action("Equalizer…", OpenEqualizer),
			MenuItem::action("ReplayGain…", OpenReplayGain),
			MenuItem::action("Effects…", OpenEffects),
		],
	)
}

fn view_menu(state: MenuState) -> Menu {
	menu(
		"View",
		vec![
			MenuItem::action(
				show_hide(state.library, "Hide Library Panel", "Show Library Panel"),
				ToggleLibrary,
			),
			MenuItem::action(
				show_hide(
					state.playlists,
					"Hide Playlists Panel",
					"Show Playlists Panel",
				),
				TogglePlaylists,
			),
			MenuItem::action(
				show_hide(
					state.now_playing,
					"Hide Now Playing Panel",
					"Show Now Playing Panel",
				),
				ToggleNowPlaying,
			),
			MenuItem::action(
				show_hide(
					state.seek_bar_at_top,
					"Move Seek Bar to Bottom",
					"Move Seek Bar to Top",
				),
				ToggleSeekBarPosition,
			),
			MenuItem::action(
				show_hide(state.visualizer, "Hide Visualizer", "Show Visualizer"),
				ToggleVisualizer,
			),
			MenuItem::action("Change Visualizer…", ChangeVisualizer),
			MenuItem::action(
				show_hide(
					state.visualizer_60fps,
					"Remove 60 FPS Visualizer Limit",
					"Limit Visualizer to 60 FPS",
				),
				ToggleVisualizerFpsLimit,
			),
			MenuItem::separator(),
			MenuItem::action("Full-Screen Visualizer", ToggleVisualizerFullScreen),
			MenuItem::action("Miniplayer", ToggleMiniPlayer),
			MenuItem::action("Lyrics", ToggleLyrics),
			MenuItem::separator(),
			MenuItem::action(
				show_hide(state.shuffle, "Turn Shuffle Off", "Turn Shuffle On"),
				ToggleShuffle,
			),
			// Like the in-window menu: shows the current mode; choosing it moves to the next.
			MenuItem::action(repeat_label(state.repeat), CycleRepeat),
			MenuItem::separator(),
			MenuItem::action("Select Theme…", SelectTheme),
			MenuItem::action("Command Palette…", CommandPalette),
		],
	)
}

fn help_menu() -> Menu {
	menu(
		"Help",
		vec![MenuItem::action("View Keybinds…", OpenKeybinds)],
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::collections::BTreeSet;

	/// Everything off (and Repeat off).
	fn all_off() -> MenuState {
		MenuState {
			library: false,
			playlists: false,
			now_playing: false,
			seek_bar_at_top: false,
			visualizer: false,
			visualizer_60fps: false,
			shuffle: false,
			repeat: Repeat::Off,
			bit_perfect: false,
			exclusive: false,
		}
	}

	/// Everything on (and Repeat on one track).
	fn all_on() -> MenuState {
		MenuState {
			library: true,
			playlists: true,
			now_playing: true,
			seek_bar_at_top: true,
			visualizer: true,
			visualizer_60fps: true,
			shuffle: true,
			repeat: Repeat::One,
			bit_perfect: true,
			exclusive: true,
		}
	}

	/// Each entry's name and action (as the action's type name, e.g. `ToggleLibrary`), in
	/// order, from every menu.
	fn entries(state: MenuState) -> Vec<(String, String)> {
		menus(state)
			.into_iter()
			.flat_map(|menu| menu.items)
			.filter_map(|item| match item {
				MenuItem::Action { name, action, .. } => {
					let full = action.name();
					let short = full.rsplit("::").next().unwrap_or(full);
					Some((name.to_string(), short.to_string()))
				}
				_ => None,
			})
			.collect()
	}

	/// The name of the entry that runs `action`.
	fn name_for(state: MenuState, action: &str) -> String {
		entries(state)
			.into_iter()
			.find(|(_, a)| a == action)
			.map(|(name, _)| name)
			.unwrap_or_else(|| panic!("no entry runs {action}"))
	}

	/// The part of a source file above its tests, so names in the tests themselves don't count.
	fn code_above_tests(source: &str) -> &str {
		source.split("#[cfg(test)]").next().unwrap_or(source)
	}

	/// Actions of the in-window menus: written `Box::new(Action)` in menu_bar.rs.
	fn in_window_actions() -> BTreeSet<String> {
		code_above_tests(include_str!("menu_bar.rs"))
			.split("Box::new(")
			.skip(1)
			.map(|rest| {
				rest.chars()
					.take_while(|c| c.is_ascii_alphanumeric())
					.collect()
			})
			.collect()
	}

	/// The two menu bars must offer the same actions, apart from the ones left out on purpose
	/// (see the module comment), so adding an entry to one reminds you of the other.
	#[test]
	fn native_menus_match_the_in_window_menus() {
		let left_out_on_purpose = ["Placeholder", "ToggleFullScreen"];
		let expected: BTreeSet<String> = in_window_actions()
			.into_iter()
			.filter(|name| !left_out_on_purpose.contains(&name.as_str()))
			.collect();
		let native: BTreeSet<String> = entries(all_off()).into_iter().map(|(_, a)| a).collect();
		assert!(expected.len() > 30, "found too few in-window actions");
		assert_eq!(native, expected);
	}

	#[test]
	fn on_off_entries_say_what_choosing_them_does() {
		assert_eq!(name_for(all_on(), "ToggleLibrary"), "Hide Library Panel");
		assert_eq!(name_for(all_off(), "ToggleLibrary"), "Show Library Panel");
		assert_eq!(
			name_for(all_on(), "TogglePlaylists"),
			"Hide Playlists Panel"
		);
		assert_eq!(
			name_for(all_off(), "TogglePlaylists"),
			"Show Playlists Panel"
		);
		assert_eq!(name_for(all_on(), "ToggleVisualizer"), "Hide Visualizer");
		assert_eq!(
			name_for(all_on(), "ToggleExclusive"),
			"Turn Exclusive Output Off"
		);
		assert_eq!(
			name_for(all_off(), "ToggleExclusive"),
			"Turn Exclusive (Bit-Perfect) Output On"
		);
		assert_eq!(name_for(all_off(), "ToggleVisualizer"), "Show Visualizer");
		assert_eq!(
			name_for(all_on(), "ToggleSeekBarPosition"),
			"Move Seek Bar to Bottom"
		);
		assert_eq!(name_for(all_on(), "ToggleShuffle"), "Turn Shuffle Off");
		assert_eq!(name_for(all_off(), "ToggleShuffle"), "Turn Shuffle On");
		assert_eq!(name_for(all_on(), "CycleRepeat"), "Repeat: Track");
		assert_eq!(name_for(all_off(), "CycleRepeat"), "Repeat: Off");
	}

	#[test]
	fn every_on_off_entry_changes_its_name() {
		// The entries whose names differ between all-on and all-off are exactly the on/off ones.
		let on = entries(all_on());
		let off = entries(all_off());
		let changed: BTreeSet<&str> = on
			.iter()
			.zip(&off)
			.filter(|(a, b)| a.0 != b.0)
			.map(|(a, _)| a.1.as_str())
			.collect();
		let expected: BTreeSet<&str> = [
			"ToggleLibrary",
			"TogglePlaylists",
			"ToggleNowPlaying",
			"ToggleSeekBarPosition",
			"ToggleVisualizer",
			"ToggleVisualizerFpsLimit",
			"ToggleShuffle",
			"CycleRepeat",
			"ToggleExclusive",
			"ToggleBitPerfect",
		]
		.into_iter()
		.collect();
		assert_eq!(changed, expected);
	}

	#[test]
	fn playlist_tab_commands_and_settings_are_in_file() {
		let file = menus(all_off())
			.into_iter()
			.find(|menu| menu.name.as_ref() == "File")
			.expect("a File menu");
		let names: Vec<String> = file
			.items
			.iter()
			.filter_map(|item| match item {
				MenuItem::Action { name, .. } => Some(name.to_string()),
				_ => None,
			})
			.collect();
		for wanted in [
			"Open Files…",
			"New Playlist",
			"Close Playlist",
			"Reopen Closed Playlist",
			"Settings…",
		] {
			assert!(names.iter().any(|n| n == wanted), "File lacks {wanted}");
		}
	}
}
