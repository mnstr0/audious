//! Actions (everything the keyboard, menus and command palette can do) and default keys.

use gpui::{App, KeyBinding, actions};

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
		ToggleLibrary,
		/// Move keyboard focus between the playlist and the library panel.
		SwitchPanelFocus,
		/// Show the focus line again on the panel that has the keyboard (it fades after a moment).
		ShowFocus,
		ToggleNowPlaying,
		/// Portrait windows: move the now-playing strip between the top and the bottom.
		ToggleNowPlayingPosition,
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
		CommandPalette,
		FindTrack,
		/// Open a popup to search the open playlists by name and switch to one.
		FindPlaylist,
		RescanLibrary,
		ScrollToPlaying,
		PlaySelected,
		/// Library: add the highlighted track, album or artist to the current playlist without
		/// playing it.
		AppendSelected,
		/// Library: open the highlighted artist or album.
		ExpandSelected,
		/// Library: close the highlighted artist or album, or jump to the row it belongs to.
		CollapseSelected,
		RemoveSelected,
		SelectAll,
		MoveSelectionUp,
		MoveSelectionDown,
		SelectUp,
		SelectDown,
		OpenFiles,
		ToggleShuffle,
		CycleRepeat,
		SelectTheme,
		ToggleExclusive,
		ChooseExclusiveCard,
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
/// Single-key shortcuts (Space, M, S, ...) are off while typing in a text field.
const NOT_TYPING: &str = "Workspace && !AudiousInput";
/// Letter shortcuts (M, S, R) are also off in the library, where typing starts a search.
const NOT_TYPING_OR_LIBRARY: &str = "Workspace && !AudiousInput && !Library";
/// The library panel's key context, active while it has keyboard focus.
pub const LIBRARY_CONTEXT: &str = "Library";

pub fn bind_keys(cx: &mut App) {
	cx.bind_keys([
		KeyBinding::new("space", PlayPause, Some(NOT_TYPING)),
		KeyBinding::new("ctrl-.", Stop, Some(CONTEXT)),
		KeyBinding::new("ctrl-right", NextTrack, Some(NOT_TYPING)),
		KeyBinding::new("ctrl-left", PreviousTrack, Some(NOT_TYPING)),
		KeyBinding::new("right", SeekForward, Some(NOT_TYPING)),
		KeyBinding::new("left", SeekBackward, Some(NOT_TYPING)),
		KeyBinding::new("ctrl-up", VolumeUp, Some(NOT_TYPING)),
		KeyBinding::new("ctrl-down", VolumeDown, Some(NOT_TYPING)),
		KeyBinding::new("m", ToggleMute, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("ctrl-t", NewPlaylist, Some(CONTEXT)),
		KeyBinding::new("ctrl-w", ClosePlaylist, Some(CONTEXT)),
		KeyBinding::new("ctrl-shift-t", ReopenClosedPlaylist, Some(CONTEXT)),
		KeyBinding::new("f2", RenamePlaylist, Some(CONTEXT)),
		KeyBinding::new("ctrl-pagedown", NextPlaylist, Some(CONTEXT)),
		KeyBinding::new("ctrl-pageup", PreviousPlaylist, Some(CONTEXT)),
		KeyBinding::new("ctrl-b", ToggleLibrary, Some(CONTEXT)),
		KeyBinding::new("shift-tab", SwitchPanelFocus, Some(CONTEXT)),
		KeyBinding::new("tab", ShowFocus, Some(CONTEXT)),
		KeyBinding::new("ctrl-alt-b", ToggleNowPlaying, Some(CONTEXT)),
		KeyBinding::new("ctrl-alt-v", ToggleVisualizer, Some(CONTEXT)),
		KeyBinding::new("f11", ToggleFullScreen, Some(CONTEXT)),
		KeyBinding::new("ctrl-shift-p", CommandPalette, Some(CONTEXT)),
		KeyBinding::new("ctrl-p", FindTrack, Some(CONTEXT)),
		KeyBinding::new("ctrl-e", FindPlaylist, Some(CONTEXT)),
		KeyBinding::new("ctrl-j", ScrollToPlaying, Some(CONTEXT)),
		KeyBinding::new("enter", PlaySelected, Some(NOT_TYPING)),
		KeyBinding::new("ctrl-enter", AppendSelected, Some(LIBRARY_CONTEXT)),
		// In the library ←/→ close and open rows instead of seeking (the more specific
		// context wins, so the playlist still seeks).
		KeyBinding::new("right", ExpandSelected, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("left", CollapseSelected, Some(LIBRARY_CONTEXT)),
		KeyBinding::new("delete", RemoveSelected, Some(NOT_TYPING)),
		KeyBinding::new("ctrl-a", SelectAll, Some(NOT_TYPING)),
		KeyBinding::new("alt-up", MoveSelectionUp, Some(NOT_TYPING)),
		KeyBinding::new("alt-down", MoveSelectionDown, Some(NOT_TYPING)),
		KeyBinding::new("up", SelectUp, Some(NOT_TYPING)),
		KeyBinding::new("down", SelectDown, Some(NOT_TYPING)),
		KeyBinding::new("ctrl-o", OpenFiles, Some(CONTEXT)),
		KeyBinding::new("s", ToggleShuffle, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("r", CycleRepeat, Some(NOT_TYPING_OR_LIBRARY)),
		KeyBinding::new("ctrl-k ctrl-t", SelectTheme, Some(CONTEXT)),
		KeyBinding::new("ctrl-,", OpenSettings, Some(CONTEXT)),
		KeyBinding::new("ctrl-shift-e", OpenEffects, Some(CONTEXT)),
		KeyBinding::new("ctrl-shift-q", OpenEqualizer, Some(CONTEXT)),
		KeyBinding::new("ctrl-shift-o", ChooseExclusiveCard, Some(CONTEXT)),
		KeyBinding::new("ctrl-shift-x", ToggleExclusive, Some(CONTEXT)),
		KeyBinding::new("ctrl-q", Quit, None),
	]);
}

/// Entries for the command palette: label and the action it runs.
pub fn palette_commands() -> Vec<(&'static str, Box<dyn gpui::Action>)> {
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
		("Open Files…", Box::new(OpenFiles)),
		("Toggle Exclusive Output", Box::new(ToggleExclusive)),
		(
			"Choose Exclusive Output Device…",
			Box::new(ChooseExclusiveCard),
		),
		("Scroll to Playing Track", Box::new(ScrollToPlaying)),
		("New Playlist", Box::new(NewPlaylist)),
		("Rename Playlist…", Box::new(RenamePlaylist)),
		("Close Playlist", Box::new(ClosePlaylist)),
		("Reopen Closed Playlist", Box::new(ReopenClosedPlaylist)),
		("Next Playlist", Box::new(NextPlaylist)),
		("Previous Playlist", Box::new(PreviousPlaylist)),
		("Remove Selected Tracks", Box::new(RemoveSelected)),
		("Toggle Library Panel", Box::new(ToggleLibrary)),
		(
			"Switch Focus: Playlist / Library",
			Box::new(SwitchPanelFocus),
		),
		("Toggle Now Playing Panel", Box::new(ToggleNowPlaying)),
		(
			"Move Now Playing Top / Bottom",
			Box::new(ToggleNowPlayingPosition),
		),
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
		("Toggle Mute", Box::new(ToggleMute)),
		("Rescan Library", Box::new(RescanLibrary)),
		("View Keybinds…", Box::new(OpenKeybinds)),
		("About Audious…", Box::new(OpenAbout)),
		("Quit", Box::new(Quit)),
	]
}
