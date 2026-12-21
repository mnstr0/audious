//! Actions (everything the keyboard, menus and command palette can do) and default keys.

use gpui::{App, KeyBinding, actions};

use crate::native_menus::native_menu_bar;
use crate::sound_server::exclusive_output_supported;

actions!(
	audious,
	[
		PlayPause,
		Stop,
		NextTrack,
		PreviousTrack,
		SeekForward,
		SeekBackward,
		VolumeUp,
		VolumeDown,
		ToggleMute,
		NewPlaylist,
		ClosePlaylist,
		/// Bring back the most recently closed playlist tab.
		ReopenClosedPlaylist,
		RenamePlaylist,
		NextPlaylist,
		PreviousPlaylist,
		/// Move the current playlist tab one place to the left.
		MovePlaylistLeft,
		/// Move the current playlist tab one place to the right.
		MovePlaylistRight,
		/// Move the selected tracks to the end of the playlist on the left.
		MoveToPreviousPlaylist,
		/// Move the selected tracks to the end of the playlist on the right.
		MoveToNextPlaylist,
		/// Open the sort menu of the panel that has the keyboard (playlist columns, or the
		/// library's sort order).
		SortMenu,
		/// Playlist: take out every extra copy of a file, keeping one of each.
		RemoveDuplicates,
		ToggleLibrary,
		/// Show the playlists panel (the list of every playlist) where the library panel goes,
		/// or hide it. Only one of the two is open at a time.
		TogglePlaylists,
		/// Move keyboard focus between the playlist and the side panel (library or playlists).
		SwitchPanelFocus,
		/// Move keyboard focus to the side panel (library or playlists), if it is shown.
		FocusLibrary,
		/// Move keyboard focus to the playlist.
		FocusPlaylist,
		/// Open the menu bar's first menu, so the menus can be used from the keyboard.
		OpenMenuBar,
		/// Show the focus line again on the panel that has the keyboard (it fades after a moment).
		ShowFocus,
		ToggleNowPlaying,
		/// Move the seek bar between the bottom of the window and just under the toolbar.
		ToggleSeekBarPosition,
		/// Show or hide the visualizer band under the toolbar.
		ToggleVisualizer,
		/// Limit the visualizer to 60 frames per second, or let it follow the monitor.
		ToggleVisualizerFpsLimit,
		/// Pick which visualizer the band draws from a list (only while it is shown).
		ChangeVisualizer,
		/// Make the window fill the whole screen, or put it back.
		ToggleFullScreen,
		/// Show only the visualizer, filling the whole screen, or go back to the normal window.
		ToggleVisualizerFullScreen,
		/// Shrink the window to a small square of album art with the controls over it, or go back.
		ToggleMiniPlayer,
		/// Show the playing track's lyrics in place of the now-playing cover, or the cover again.
		ToggleLyrics,
		/// Leave the full-screen visualizer (Esc).
		LeaveVisualizerFullScreen,
		CommandPalette,
		FindTrack,
		/// Open a popup to search the open playlists by name and switch to one.
		FindPlaylist,
		/// Open a popup to search the library's releases (albums) and play one as its own
		/// playlist.
		FindRelease,
		RescanLibrary,
		ScrollToPlaying,
		PlaySelected,
		/// Play the shown playlist from the track it was left paused on, or from the top. Does
		/// nothing if it is the playlist already playing (Space and Shift+Space handle that).
		PlayShownPlaylist,
		/// Library: add the highlighted track, album or artist to the current playlist without
		/// playing it.
		AppendSelected,
		/// Library: open the highlighted artist or album.
		ExpandSelected,
		/// Library: close the highlighted artist or album, or jump to the row it belongs to.
		CollapseSelected,
		/// Library: open every artist (or every album, in the album list).
		ExpandAll,
		/// Library: close every artist and album.
		CollapseAll,
		/// Library: move the keyboard to the Add / New Playlist bar shown while several rows are
		/// picked.
		FocusSelectionBar,
		/// Library: show the Artist → Album → Track tree.
		ShowArtists,
		/// Library: show the list of albums.
		ShowAlbums,
		/// Library: show every track in one flat list.
		ShowTracks,
		/// Library: move the keyboard from the list to its search box.
		FocusLibrarySearch,
		/// Library: move the keyboard from the search box back to the list (like Esc).
		LeaveLibrarySearch,
		RemoveSelected,
		/// Undo the last removal (the tracks come back), paste (they go again), deleted
		/// playlist (it comes back) or moved playlist (it goes back).
		UndoRemove,
		/// Redo the step that the last undo undid.
		RedoRemove,
		/// Playlist: remember the selected tracks so they can be pasted into any playlist.
		CopyTracks,
		/// Playlist: add the copied tracks below the selection (or at the end).
		PasteTracks,
		SelectAll,
		MoveSelectionUp,
		MoveSelectionDown,
		SelectUp,
		SelectDown,
		OpenFiles,
		/// Open playlist files from other players (Audacious, M3U, PLS, XSPF, ASX, WPL) as new tabs.
		ImportPlaylist,
		/// Open the playlists Audacious has saved as new tabs (in its tab order) and add its
		/// library folder to the music folders.
		ImportFromAudacious,
		/// Save the current playlist as a file for other players (M3U, PLS, XSPF, ASX, Audacious).
		ExportPlaylist,
		/// Save every open playlist tab as an M3U8 file in a chosen folder.
		ExportAllPlaylists,
		ToggleShuffle,
		CycleRepeat,
		SelectTheme,
		ToggleExclusive,
		ChooseExclusiveCard,
		/// Turn every effect and ReplayGain off for bit-perfect playback, or back on.
		ToggleBitPerfect,
		/// Rebuild the audio engine from the current output settings (internal).
		ApplyOutputSettings,
		/// Open the Settings popup.
		OpenSettings,
		/// Open the Effects popup.
		OpenEffects,
		/// Open the Settings popup on its Audio page, where the ReplayGain settings are.
		OpenReplayGain,
		/// Open the Equalizer popup.
		OpenEqualizer,
		/// Open the popup listing every keyboard shortcut.
		OpenKeybinds,
		/// Open the About popup.
		OpenAbout,
		/// Does nothing; used by menu entries for features that don't exist yet.
		Placeholder,
		Quit,
	]
);

/// The workspace key context. Shortcuts that would clash with typing are disabled while a
/// text input has focus.
pub const CONTEXT: &str = "Workspace";
/// Keys that would type something (Space, arrows used by text boxes) are off while typing in
/// a text field. They are also off while a popup (`AudiousDialog`) or a menu (`AudiousMenu`)
/// has the keyboard: there the keys mean something else, and a key the popup doesn't use must
/// not fall through to the player (A seeking, X removing tracks out of sight).
const NOT_TYPING: &str = "Workspace && !AudiousInput && !AudiousDialog && !AudiousMenu";
/// Letter keys, with or without Shift, are also off in the library, which binds its own
/// W/A/S/D (`LIBRARY_LIST`) and leaves the other letters alone. The history view has its own
/// context (`LibraryHistory`, not `Library`), so the letters work there as everywhere else.
const NOT_TYPING_OR_LIBRARY: &str =
	"Workspace && !AudiousInput && !AudiousDialog && !AudiousMenu && !Library";
/// The library's list (not its search box, a popup or a menu) has the keyboard. W/A/S/D move
/// through the list here and F plays (or uses a view button), instead of typing into the
/// search; Alt+W goes to the search box.
const LIBRARY_LIST: &str = "Library && !AudiousInput && !AudiousDialog && !AudiousMenu";
/// The library's search box has the keyboard. Alt+S goes back down to the list.
const LIBRARY_SEARCH: &str = "Library > AudiousInput";
/// The library panel's key context, active while it has keyboard focus.
pub const LIBRARY_CONTEXT: &str = "Library";
/// The library panel's key context while the history view is shown instead of the library.
pub const HISTORY_CONTEXT: &str = "LibraryHistory";
/// The playlists panel's key context, active while it has keyboard focus. The usual track
/// keys (W/S, Alt+W/S, F, X) act on its rows there.
pub const PLAYLISTS_CONTEXT: &str = "Playlists";
/// Either of the two: for keys that work in the library and in the history view.
const LIBRARY_OR_HISTORY: &str = "Library || LibraryHistory";
/// The full-screen visualizer's key context, active while it is shown.
pub const FULL_VISUALIZER: &str = "VisualizerFullScreen";
/// The miniplayer's key context, active while it is shown.
pub const MINI_PLAYER: &str = "MiniPlayer";

/// Binds the app-wide keys. The layout is built around the left hand resting on W A S D:
///
/// - Every arrow key has a WASD twin that does the same thing with the same modifiers:
///   W = ↑, A = ←, S = ↓, D = →.
/// - On their own they move: W/S select up and down, A/D seek (or open and close rows in the
///   library). Shift makes them player controls: Shift+W/S volume, Shift+A/D previous/next
///   track. Alt moves things: Alt+W/S move the selected tracks (in the library, Alt+W moves
///   the keyboard up to the search box), Alt+A/D move the keyboard to the library or the
///   playlist.
/// - Q/E step through tabs, F (or Enter) activates, Space plays and pauses.
/// - Ctrl+Shift+letter opens a popup.
///
/// Nothing here uses Meta or Ctrl+Alt, or any other combination KDE Plasma uses out of the
/// box; the `no_binding_clashes_with_kde` test checks it. When you change a key here, update
/// the list in `keybinds_dialog.rs` too.
pub fn bind_keys(cx: &mut App) {
	cx.bind_keys(app_bindings());
	// The in-window menu bar only exists where the menus aren't in the system's menu bar. On
	// macOS, Option+F types "ƒ", so it mustn't be taken there.
	if !native_menu_bar() {
		cx.bind_keys([
			KeyBinding::new("f10", OpenMenuBar, Some(CONTEXT)),
			KeyBinding::new("alt-f", OpenMenuBar, Some(CONTEXT)),
		]);
	}
	if exclusive_output_supported() {
		cx.bind_keys([
			KeyBinding::new("secondary-shift-d", ChooseExclusiveCard, Some(CONTEXT)),
			KeyBinding::new("secondary-shift-x", ToggleExclusive, Some(CONTEXT)),
		]);
	}
}

/// The keys bound on every platform (see `bind_keys`). Kept apart so tests can check which
/// action a key runs where.
fn app_bindings() -> Vec<KeyBinding> {
	vec![
		// Playback
		KeyBinding::new("space", PlayPause, Some(NOT_TYPING)),
		KeyBinding::new("shift-space", Stop, Some(NOT_TYPING)),
		KeyBinding::new("a", SeekBackward, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("left", SeekBackward, Some(NOT_TYPING)),
		KeyBinding::new("d", SeekForward, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("right", SeekForward, Some(NOT_TYPING)),
		KeyBinding::new("shift-a", PreviousTrack, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-left", PreviousTrack, Some(NOT_TYPING)),
		KeyBinding::new("shift-d", NextTrack, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-right", NextTrack, Some(NOT_TYPING)),
		KeyBinding::new("shift-w", VolumeUp, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-up", VolumeUp, Some(NOT_TYPING)),
		KeyBinding::new("shift-s", VolumeDown, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-down", VolumeDown, Some(NOT_TYPING)),
		KeyBinding::new("v", ToggleMute, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("r", CycleRepeat, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-r", ToggleShuffle, Some(NOT_TYPING_OR_LIBRARY)),
		// Tracks
		KeyBinding::new("w", SelectUp, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("up", SelectUp, Some(NOT_TYPING)),
		KeyBinding::new("s", SelectDown, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("down", SelectDown, Some(NOT_TYPING)),
		KeyBinding::new("alt-w", MoveSelectionUp, Some(NOT_TYPING)),
		KeyBinding::new("alt-up", MoveSelectionUp, Some(NOT_TYPING)),
		KeyBinding::new("alt-s", MoveSelectionDown, Some(NOT_TYPING)),
		KeyBinding::new("alt-down", MoveSelectionDown, Some(NOT_TYPING)),
		KeyBinding::new("f", PlaySelected, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-f", PlayShownPlaylist, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("enter", PlaySelected, Some(NOT_TYPING)),
		KeyBinding::new("x", RemoveSelected, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("delete", RemoveSelected, Some(NOT_TYPING)),
		KeyBinding::new("secondary-z", UndoRemove, Some(NOT_TYPING)),
		KeyBinding::new("secondary-shift-z", RedoRemove, Some(NOT_TYPING)),
		KeyBinding::new("secondary-c", CopyTracks, Some(NOT_TYPING)),
		KeyBinding::new("secondary-v", PasteTracks, Some(NOT_TYPING)),
		KeyBinding::new("secondary-a", SelectAll, Some(NOT_TYPING)),
		KeyBinding::new("c", ScrollToPlaying, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("secondary-f", FindTrack, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-f", FindRelease, Some(CONTEXT)),
		// Library. ←/→ (and A/D) open and close rows instead of seeking (the more specific
		// context wins, so the playlist still seeks).
		KeyBinding::new("w", SelectUp, Some(LIBRARY_LIST)),
		KeyBinding::new("s", SelectDown, Some(LIBRARY_LIST)),
		KeyBinding::new("d", ExpandSelected, Some(LIBRARY_LIST)),
		KeyBinding::new("a", CollapseSelected, Some(LIBRARY_LIST)),
		KeyBinding::new("f", PlaySelected, Some(LIBRARY_LIST)),
		KeyBinding::new("alt-w", FocusLibrarySearch, Some(LIBRARY_LIST)),
		KeyBinding::new("alt-s", LeaveLibrarySearch, Some(LIBRARY_SEARCH)),
		KeyBinding::new("right", ExpandSelected, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("left", CollapseSelected, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("secondary-right", ExpandAll, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("secondary-left", CollapseAll, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("secondary-down", FocusSelectionBar, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("alt-e", AppendSelected, Some(LIBRARY_OR_HISTORY)),
		KeyBinding::new("secondary-enter", AppendSelected, Some(LIBRARY_OR_HISTORY)),
		KeyBinding::new("alt-1", ShowAlbums, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("alt-2", ShowArtists, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("alt-3", ShowTracks, Some(LIBRARY_CONTEXT)),
		// Playlists
		KeyBinding::new("q", PreviousPlaylist, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("e", NextPlaylist, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("secondary-pageup", PreviousPlaylist, Some(CONTEXT)),
		KeyBinding::new("secondary-pagedown", NextPlaylist, Some(CONTEXT)),
		KeyBinding::new("shift-q", MovePlaylistLeft, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-e", MovePlaylistRight, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("secondary-shift-pageup", MovePlaylistLeft, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-pagedown", MovePlaylistRight, Some(CONTEXT)),
		KeyBinding::new("alt-q", MoveToPreviousPlaylist, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("alt-e", MoveToNextPlaylist, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("alt-o", SortMenu, Some(CONTEXT)),
		KeyBinding::new("secondary-t", NewPlaylist, Some(CONTEXT)),
		KeyBinding::new("secondary-w", ClosePlaylist, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-t", ReopenClosedPlaylist, Some(CONTEXT)),
		KeyBinding::new("f2", RenamePlaylist, Some(CONTEXT)),
		KeyBinding::new("secondary-e", FindPlaylist, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-p", FindPlaylist, Some(CONTEXT)),
		// Focus and view
		KeyBinding::new("alt-a", FocusLibrary, Some(CONTEXT)),
		KeyBinding::new("alt-left", FocusLibrary, Some(CONTEXT)),
		KeyBinding::new("alt-d", FocusPlaylist, Some(CONTEXT)),
		KeyBinding::new("alt-right", FocusPlaylist, Some(CONTEXT)),
		KeyBinding::new("tab", SwitchPanelFocus, Some(CONTEXT)),
		KeyBinding::new("shift-tab", ShowFocus, Some(CONTEXT)),
		KeyBinding::new("f1", CommandPalette, Some(CONTEXT)),
		KeyBinding::new("shift-f1", OpenKeybinds, Some(CONTEXT)),
		KeyBinding::new("secondary-b", ToggleLibrary, Some(CONTEXT)),
		KeyBinding::new("secondary-p", TogglePlaylists, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-b", ToggleNowPlaying, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-v", ToggleVisualizer, Some(CONTEXT)),
		KeyBinding::new("shift-v", ChangeVisualizer, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("shift-t", SelectTheme, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("f11", ToggleFullScreen, Some(CONTEXT)),
		KeyBinding::new("shift-f11", ToggleVisualizerFullScreen, Some(CONTEXT)),
		KeyBinding::new("escape", LeaveVisualizerFullScreen, Some(FULL_VISUALIZER)),
		KeyBinding::new("secondary-shift-m", ToggleMiniPlayer, Some(CONTEXT)),
		KeyBinding::new("escape", ToggleMiniPlayer, Some(MINI_PLAYER)),
		KeyBinding::new("l", ToggleLyrics, Some(NOT_TYPING_OR_LIBRARY)),
		// Popups and app
		KeyBinding::new("secondary-o", OpenFiles, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-s", OpenSettings, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-e", OpenEffects, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-q", OpenEqualizer, Some(CONTEXT)),
		KeyBinding::new("secondary-shift-g", OpenReplayGain, Some(CONTEXT)),
		KeyBinding::new("secondary-q", Quit, None),
	]
}

/// Entries for the command palette: label and the action it runs. The exclusive-output
/// commands are left out where exclusive output isn't available.
pub fn palette_commands() -> Vec<(&'static str, Box<dyn gpui::Action>)> {
	let mut commands = all_palette_commands();
	if !exclusive_output_supported() {
		commands.retain(|(_, action)| {
			!action.partial_eq(&ToggleExclusive) && !action.partial_eq(&ChooseExclusiveCard)
		});
	}
	commands
}

/// Every command the palette can offer, on any platform.
fn all_palette_commands() -> Vec<(&'static str, Box<dyn gpui::Action>)> {
	vec![
		("Play / Pause", Box::new(PlayPause)),
		("Stop", Box::new(Stop)),
		("Toggle Shuffle", Box::new(ToggleShuffle)),
		("Cycle Repeat (Off / All / One)", Box::new(CycleRepeat)),
		("Settings…", Box::new(OpenSettings)),
		("Effects…", Box::new(OpenEffects)),
		("Equalizer…", Box::new(OpenEqualizer)),
		("ReplayGain…", Box::new(OpenReplayGain)),
		("Select Theme…", Box::new(SelectTheme)),
		("Next Track", Box::new(NextTrack)),
		("Previous Track", Box::new(PreviousTrack)),
		("Find Track…", Box::new(FindTrack)),
		("Find Playlist…", Box::new(FindPlaylist)),
		("Find Release…", Box::new(FindRelease)),
		("Open Files…", Box::new(OpenFiles)),
		("Import Playlist…", Box::new(ImportPlaylist)),
		(
			"Import Audacious Playlists and Library",
			Box::new(ImportFromAudacious),
		),
		("Export Playlist…", Box::new(ExportPlaylist)),
		("Export All Playlists…", Box::new(ExportAllPlaylists)),
		("Toggle Exclusive Output", Box::new(ToggleExclusive)),
		(
			"Toggle Bit-Perfect (Effects and ReplayGain Off)",
			Box::new(ToggleBitPerfect),
		),
		(
			"Choose Exclusive Output Device…",
			Box::new(ChooseExclusiveCard),
		),
		("Scroll to Playing Track", Box::new(ScrollToPlaying)),
		("Play Shown Playlist", Box::new(PlayShownPlaylist)),
		("New Playlist", Box::new(NewPlaylist)),
		("Rename Playlist…", Box::new(RenamePlaylist)),
		("Close Playlist", Box::new(ClosePlaylist)),
		("Reopen Closed Playlist", Box::new(ReopenClosedPlaylist)),
		("Next Playlist", Box::new(NextPlaylist)),
		("Previous Playlist", Box::new(PreviousPlaylist)),
		("Move Playlist Left", Box::new(MovePlaylistLeft)),
		("Move Playlist Right", Box::new(MovePlaylistRight)),
		(
			"Move Selected Tracks to Previous Playlist",
			Box::new(MoveToPreviousPlaylist),
		),
		(
			"Move Selected Tracks to Next Playlist",
			Box::new(MoveToNextPlaylist),
		),
		("Sort…", Box::new(SortMenu)),
		("Remove Duplicates", Box::new(RemoveDuplicates)),
		("Remove Selected Tracks", Box::new(RemoveSelected)),
		("Undo", Box::new(UndoRemove)),
		("Redo", Box::new(RedoRemove)),
		("Copy Selected Tracks", Box::new(CopyTracks)),
		("Paste Tracks", Box::new(PasteTracks)),
		("Toggle Library Panel", Box::new(ToggleLibrary)),
		("Toggle Playlists Panel", Box::new(TogglePlaylists)),
		(
			"Switch Focus: Playlist / Side Panel",
			Box::new(SwitchPanelFocus),
		),
		("Toggle Now Playing Panel", Box::new(ToggleNowPlaying)),
		(
			"Move Seek Bar Top / Bottom",
			Box::new(ToggleSeekBarPosition),
		),
		("Toggle Visualizer", Box::new(ToggleVisualizer)),
		(
			"Toggle Visualizer 60 FPS Limit",
			Box::new(ToggleVisualizerFpsLimit),
		),
		("Change Visualizer…", Box::new(ChangeVisualizer)),
		("Toggle Full Screen", Box::new(ToggleFullScreen)),
		(
			"Toggle Full-Screen Visualizer",
			Box::new(ToggleVisualizerFullScreen),
		),
		("Toggle Miniplayer", Box::new(ToggleMiniPlayer)),
		("Show / Hide Lyrics", Box::new(ToggleLyrics)),
		("Toggle Mute", Box::new(ToggleMute)),
		("Rescan Library", Box::new(RescanLibrary)),
		("View Keybinds…", Box::new(OpenKeybinds)),
		("About Audious…", Box::new(OpenAbout)),
		("Quit", Box::new(Quit)),
	]
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::{KeyBindingContextPredicate, KeyContext};

	/// Whether the letter-key rule matches when the keyboard is inside `panel` (a key context
	/// string for the library panel) within the workspace.
	fn letters_work_in(panel: &str) -> bool {
		let rule = KeyBindingContextPredicate::parse(NOT_TYPING_OR_LIBRARY).expect("valid rule");
		let stack = [
			KeyContext::parse(CONTEXT).expect("valid context"),
			KeyContext::parse(panel).expect("valid context"),
		];
		rule.depth_of(&stack).is_some()
	}

	#[test]
	fn letters_work_in_history_but_not_in_the_library() {
		assert!(!letters_work_in(LIBRARY_CONTEXT));
		assert!(letters_work_in(HISTORY_CONTEXT));
	}

	/// Whether the library's own W/A/S/D rule matches for this stack of key contexts.
	fn library_letters_work_in(stack: &[&str]) -> bool {
		let rule = KeyBindingContextPredicate::parse(LIBRARY_LIST).expect("valid rule");
		let stack: Vec<KeyContext> = stack
			.iter()
			.map(|context| KeyContext::parse(context).expect("valid context"))
			.collect();
		rule.depth_of(&stack).is_some()
	}

	#[test]
	fn wasd_moves_through_the_library_list_but_types_in_its_search_box() {
		assert!(library_letters_work_in(&[CONTEXT, LIBRARY_CONTEXT]));
		assert!(!library_letters_work_in(&[
			CONTEXT,
			LIBRARY_CONTEXT,
			crate::ui::text_input::INPUT_CONTEXT,
		]));
		assert!(!library_letters_work_in(&[CONTEXT, HISTORY_CONTEXT]));
	}

	/// Whether pressing `key` with this stack of key contexts runs `action`, going by the
	/// app-wide bindings as GPUI picks between them (the most specific context wins).
	fn key_runs(key: &str, stack: &[&str], action: &dyn gpui::Action) -> bool {
		let keymap = gpui::Keymap::new(app_bindings());
		let keystroke = gpui::Keystroke::parse(key).expect("valid key");
		let stack: Vec<KeyContext> = stack
			.iter()
			.map(|context| KeyContext::parse(context).expect("valid context"))
			.collect();
		let (bindings, _) = keymap.bindings_for_input(&[keystroke], &stack);
		bindings
			.first()
			.is_some_and(|binding| binding.action().partial_eq(action))
	}

	#[test]
	fn shift_f_plays_the_shown_playlist_and_space_keeps_its_jobs() {
		let playlist = [CONTEXT];
		assert!(key_runs("shift-f", &playlist, &PlayShownPlaylist));
		// Space and Shift+Space still only control the playing track.
		assert!(key_runs("space", &playlist, &PlayPause));
		assert!(key_runs("shift-space", &playlist, &Stop));
		// Typing a capital F in a text box types it.
		let typing = [CONTEXT, crate::ui::text_input::INPUT_CONTEXT];
		assert!(!key_runs("shift-f", &typing, &PlayShownPlaylist));
	}

	#[test]
	fn wasd_and_f_act_on_the_library_list() {
		let list = [CONTEXT, LIBRARY_CONTEXT];
		assert!(key_runs("w", &list, &SelectUp));
		assert!(key_runs("s", &list, &SelectDown));
		assert!(key_runs("a", &list, &CollapseSelected));
		assert!(key_runs("d", &list, &ExpandSelected));
		// F confirms like Enter: plays a row, or uses the highlighted view button.
		assert!(key_runs("f", &list, &PlaySelected));
		assert!(key_runs("enter", &list, &PlaySelected));
		// In the search box the letters type instead.
		let search = [
			CONTEXT,
			LIBRARY_CONTEXT,
			crate::ui::text_input::INPUT_CONTEXT,
		];
		assert!(!key_runs("f", &search, &PlaySelected));
	}

	#[test]
	fn the_track_keys_act_on_the_playlists_panel() {
		let panel = [CONTEXT, PLAYLISTS_CONTEXT];
		assert!(key_runs("w", &panel, &SelectUp));
		assert!(key_runs("s", &panel, &SelectDown));
		assert!(key_runs("alt-w", &panel, &MoveSelectionUp));
		assert!(key_runs("alt-s", &panel, &MoveSelectionDown));
		assert!(key_runs("f", &panel, &PlaySelected));
		assert!(key_runs("enter", &panel, &PlaySelected));
		assert!(key_runs("shift-f", &panel, &PlayShownPlaylist));
		assert!(key_runs("x", &panel, &RemoveSelected));
		assert!(key_runs("delete", &panel, &RemoveSelected));
		assert!(key_runs("secondary-z", &panel, &UndoRemove));
		assert!(key_runs("secondary-shift-z", &panel, &RedoRemove));
		assert!(key_runs("secondary-p", &panel, &TogglePlaylists));
		assert!(key_runs("secondary-p", &[CONTEXT], &TogglePlaylists));
	}

	#[test]
	fn shift_v_changes_the_visualizer_but_v_still_mutes() {
		assert!(key_runs("shift-v", &[CONTEXT], &ChangeVisualizer));
		assert!(key_runs("v", &[CONTEXT], &ToggleMute));
		// The library's search box and list keep their letters.
		assert!(!key_runs(
			"shift-v",
			&[CONTEXT, LIBRARY_CONTEXT],
			&ChangeVisualizer
		));
	}

	#[test]
	fn shift_t_selects_a_theme_but_not_in_the_library() {
		assert!(key_runs("shift-t", &[CONTEXT], &SelectTheme));
		// Ctrl+Shift+T still reopens a closed playlist.
		assert!(key_runs(
			"secondary-shift-t",
			&[CONTEXT],
			&ReopenClosedPlaylist
		));
		// The library's search box and list keep their letters.
		assert!(!key_runs(
			"shift-t",
			&[CONTEXT, LIBRARY_CONTEXT],
			&SelectTheme
		));
	}

	#[test]
	fn escape_leaves_the_miniplayer_but_not_from_the_normal_window() {
		assert!(key_runs("secondary-shift-m", &[CONTEXT], &ToggleMiniPlayer));
		let mini = [CONTEXT, MINI_PLAYER];
		assert!(key_runs("secondary-shift-m", &mini, &ToggleMiniPlayer));
		assert!(key_runs("escape", &mini, &ToggleMiniPlayer));
		assert!(!key_runs("escape", &[CONTEXT], &ToggleMiniPlayer));
		assert!(key_runs("space", &mini, &PlayPause));
	}

	/// Whether the Alt+S "leave the search box" rule matches for this stack of key contexts.
	fn leave_search_works_in(stack: &[&str]) -> bool {
		let rule = KeyBindingContextPredicate::parse(LIBRARY_SEARCH).expect("valid rule");
		let stack: Vec<KeyContext> = stack
			.iter()
			.map(|context| KeyContext::parse(context).expect("valid context"))
			.collect();
		rule.depth_of(&stack).is_some()
	}

	#[test]
	fn alt_s_leaves_only_the_library_search_box() {
		let input = crate::ui::text_input::INPUT_CONTEXT;
		assert!(leave_search_works_in(&[CONTEXT, LIBRARY_CONTEXT, input]));
		// The list itself (Alt+S moves playlist tracks) and other text boxes are left alone.
		assert!(!leave_search_works_in(&[CONTEXT, LIBRARY_CONTEXT]));
		assert!(!leave_search_works_in(&[CONTEXT, input]));
	}
}
