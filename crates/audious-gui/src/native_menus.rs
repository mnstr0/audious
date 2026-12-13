//! The menus in the macOS menu bar at the top of the screen.
//!
//! On macOS, apps keep their menus there rather than inside the window, so Audious hands
//! GPUI the same menus as the in-window menu bar (`menu_bar.rs`) and doesn't draw that one.
//!
//! GPUI's native menus only hold a name and an action, so compared with the in-window menus:
//! - On/off entries can't show a checkmark, so they are named after what they do
//!   ("Toggle Visualizer" rather than "✓ Visualizer").
//! - "Repeat: Off" can't show the current mode, so it is "Cycle Repeat".
//! - Entries for features that don't exist yet are left out rather than greyed out.
//! - Exclusive output is left out: it is Linux-only (see `sound_server`).
//! - "Now Playing at Bottom" is left out: it only applies to portrait windows, and a native
//!   menu can't hide it in landscape ones.
//! - About, Settings and Quit sit in the app menu (the bold "Audious" one), as on any Mac app.
//!
//! The shortcuts shown next to each entry come from the key bindings in `actions.rs`.
//! A test checks that this file and `menu_bar.rs` offer the same actions.

use gpui::{App, Menu, MenuItem, SystemMenuType};

use crate::actions::*;

/// True where the menus live in the system's menu bar instead of inside the window (macOS).
///
/// `cfg!` is a compile-time true/false, so the code on both sides of an `if` using it is
/// still compiled and checked on every platform.
pub fn native_menu_bar() -> bool {
	cfg!(target_os = "macos")
}

/// Puts Audious's menus in the system menu bar. Call once at startup, on macOS only.
pub fn install(cx: &mut App) {
	cx.set_menus(menus());
}

/// Every menu, left to right. The first is the app menu, which macOS titles with the app's name.
fn menus() -> Vec<Menu> {
	vec![
		app_menu(),
		file_menu(),
		playlist_menu(),
		output_menu(),
		view_menu(),
		help_menu(),
	]
}

fn menu(name: &'static str, items: Vec<MenuItem>) -> Menu {
	Menu {
		name: name.into(),
		items,
	}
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
	menu("File", vec![MenuItem::action("Open Files…", OpenFiles)])
}

fn playlist_menu() -> Menu {
	menu(
		"Playlist",
		vec![
			MenuItem::action("New Playlist", NewPlaylist),
			MenuItem::action("Rename Playlist…", RenamePlaylist),
			MenuItem::action("Close Playlist", ClosePlaylist),
			MenuItem::action("Reopen Closed Playlist", ReopenClosedPlaylist),
			MenuItem::separator(),
			MenuItem::action("Next Playlist", NextPlaylist),
			MenuItem::action("Previous Playlist", PreviousPlaylist),
			MenuItem::action("Find Playlist…", FindPlaylist),
			MenuItem::action("Move Playlist Left", MovePlaylistLeft),
			MenuItem::action("Move Playlist Right", MovePlaylistRight),
			MenuItem::separator(),
			MenuItem::action("Scroll to Playing Track", ScrollToPlaying),
			MenuItem::action("Find Track…", FindTrack),
			MenuItem::action("Remove Selected Tracks", RemoveSelected),
			MenuItem::action("Undo Remove Tracks", UndoRemove),
			MenuItem::action("Redo Remove Tracks", RedoRemove),
			MenuItem::action(
				"Move Selected Tracks to Previous Playlist",
				MoveToPreviousPlaylist,
			),
			MenuItem::action("Move Selected Tracks to Next Playlist", MoveToNextPlaylist),
			MenuItem::separator(),
			MenuItem::action("Sort…", SortMenu),
			MenuItem::separator(),
			MenuItem::action("Rescan Library", RescanLibrary),
		],
	)
}

fn output_menu() -> Menu {
	menu(
		"Output",
		vec![
			MenuItem::action("Volume Up", VolumeUp),
			MenuItem::action("Volume Down", VolumeDown),
			MenuItem::action("Mute", ToggleMute),
			MenuItem::separator(),
			MenuItem::action(
				"Toggle Bit-Perfect (Effects and ReplayGain Off)",
				ToggleBitPerfect,
			),
			MenuItem::separator(),
			MenuItem::action("Equalizer…", OpenEqualizer),
			MenuItem::action("ReplayGain…", OpenReplayGain),
			MenuItem::action("Effects…", OpenEffects),
		],
	)
}

fn view_menu() -> Menu {
	menu(
		"View",
		vec![
			MenuItem::action("Toggle Library Panel", ToggleLibrary),
			MenuItem::action("Toggle Now Playing Panel", ToggleNowPlaying),
			MenuItem::action("Toggle Seek Bar at Top", ToggleSeekBarPosition),
			MenuItem::action("Toggle Visualizer", ToggleVisualizer),
			MenuItem::action("Change Visualizer…", ChangeVisualizer),
			MenuItem::action("Toggle 60 FPS Visualizer Limit", ToggleVisualizerFpsLimit),
			MenuItem::separator(),
			MenuItem::action("Toggle Full Screen", ToggleFullScreen),
			MenuItem::action("Full-Screen Visualizer", ToggleVisualizerFullScreen),
			MenuItem::separator(),
			MenuItem::action("Toggle Shuffle", ToggleShuffle),
			MenuItem::action("Cycle Repeat (Off / Playlist / Track)", CycleRepeat),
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
	use std::collections::BTreeSet;

	/// The part of a source file above its tests, so names in the tests themselves don't count.
	fn code_above_tests(source: &str) -> &str {
		source.split("#[cfg(test)]").next().unwrap_or(source)
	}

	/// The first type name (a word starting with a capital letter) in `text`, e.g.
	/// `OpenFiles` in `" OpenFiles),"`.
	fn first_type_name(text: &str) -> Option<String> {
		let name: String = text
			.chars()
			.skip_while(|c| !c.is_ascii_uppercase())
			.take_while(|c| c.is_ascii_alphanumeric())
			.collect();
		(!name.is_empty()).then_some(name)
	}

	/// Actions of the in-window menus: written `Box::new(Action)` in menu_bar.rs.
	fn in_window_actions() -> BTreeSet<String> {
		code_above_tests(include_str!("menu_bar.rs"))
			.split("Box::new(")
			.skip(1)
			.filter_map(first_type_name)
			.collect()
	}

	/// Actions of the native menus: written `MenuItem::action("Label", Action)` above.
	fn native_actions() -> BTreeSet<String> {
		code_above_tests(include_str!("native_menus.rs"))
			.split("MenuItem::action(")
			.skip(1)
			.filter_map(|entry| entry.split_once("\",").map(|(_label, rest)| rest))
			.filter_map(first_type_name)
			.collect()
	}

	/// The two menu bars must offer the same actions, apart from the ones this file leaves out
	/// on purpose (see the module comment), so adding an entry to one reminds you of the other.
	#[test]
	fn native_menus_match_the_in_window_menus() {
		let left_out_on_purpose = [
			"Placeholder",
			"ToggleExclusive",
			"ChooseExclusiveCard",
			"ToggleNowPlayingPosition",
		];
		let expected: BTreeSet<String> = in_window_actions()
			.into_iter()
			.filter(|name| !left_out_on_purpose.contains(&name.as_str()))
			.collect();
		assert_eq!(native_actions(), expected);
	}

	#[test]
	fn the_readers_find_the_menus() {
		// Guards the test above against passing because both readers found nothing.
		assert!(native_actions().contains("OpenFiles"));
		assert!(native_actions().contains("Quit"));
		assert!(in_window_actions().len() > 30);
	}
}
