//! The main window: Audacious's layout in Zed's style.
//!
//! ```text
//!  menu bar    File  Playlist  Output  View                          _ □ ✕
//!  toolbar     ⏮ ⏯ ⏹ ⏭  now playing                         🔊 ━━━━
//!  visualizer  blur scope (optional, View → Visualizer)
//!  library dock | playlist tabs + track table | now-playing dock
//!  seek bar    0:47 ━━━━━━━━━●──────────────────────── 2:52
//!  status bar  format · output path · playlist info · dock toggles
//! ```
//!
//! View → Full-Screen Visualizer (Shift+F11) swaps all of that for the visualizer alone,
//! filling the screen, with a now-playing card that fades in and out (see
//! [`crate::full_visualizer`]).
//!
//! View → Miniplayer (Ctrl+Shift+M) swaps it for a small square of album art with the controls
//! over it (see [`crate::mini_player`]).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::state_update::update_state;
use crate::ui::IconName;
use crate::ui::button::{Button, ButtonCustomVariant};
use crate::ui::menu::{PopupMenu, PopupMenuItem, open_menu};
use crate::ui::notification::{Notification, ProgressAction, ProgressNotice};
use crate::ui::slider::{Slider, SliderEvent, SliderState};
use crate::ui::window_frame::SHADOW;
use crate::ui::{
	ActiveTheme, BASE_REM_PX, Overlay, Theme, TitleBar, Tooltip, WindowExt, h_flex, mix,
	rems_from_px, spotlight_anchor, v_flex,
};
use gpui::{
	Anchor, Animation, AnimationExt, AnyElement, AnyView, App, AppContext, ClickEvent, Context,
	CursorStyle, Decorations, DismissEvent, DragMoveEvent, EmptyView, Entity, ExternalPaths,
	FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla, ImageSource, InteractiveElement,
	IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, NavigationDirection, ObjectFit,
	ParentElement, PathPromptOptions, Pixels, Point, Render, SharedString, Size,
	StatefulInteractiveElement, StyleRefinement, Styled, StyledImage, StyledText, Subscription,
	Task, Window, WindowControlArea, anchored, black, canvas, deferred, div, ease_in_out, img,
	prelude::FluentBuilder, px, transparent_black,
};

use crate::about_dialog;
use crate::actions::*;
use crate::bridge;
use crate::effects_dialog;
use crate::equalizer_dialog;
use crate::format;
use crate::full_visualizer::{self, CardClock, CardDetails};
use crate::keybinds_dialog;
use crate::layout::{self, LayoutClass};
use crate::library_panel::{LibraryPanel, PlaylistCreated, TrackPressed};
use crate::menu_bar::MenuBar;
use crate::mini_player::{self, Attention, Fader, MiniPlayer};
use crate::native_menus::native_menu_bar;
use crate::now_playing::{NowPlayingPanel, PanelShape, signal_path_tooltip};
use crate::palette::{Mode, Palette, PaletteEvent};
use crate::playlist_view::PlaylistView;
use crate::playlists_panel::{PlaylistsPanel, RevealPlaylist};
use crate::script_fonts::ScriptFonts;
use crate::settings_dialog;
use crate::sound_server::exclusive_output_supported;
use crate::state::{
	AppState, SEEK_STEPS, Transport, background_work_text, neighbour_tab, seek_step,
	seek_wheel_step,
};
use crate::visualizer::VisualizerPanel;
use audious_library::export;
use audious_library::import::{self, ImportedPlaylist};
use audious_library::settings::{LeftPanel, Repeat};

const SEEK_JUMP: Duration = Duration::from_secs(5);
const VOLUME_STEP: f32 = 0.05;

/// Spotlight name of the status-bar button that switches between shared and exclusive output.
pub const OUTPUT_MODE_TARGET: &str = "output-mode-button";

/// Which dock a resize handle belongs to; carried by GPUI while the handle is dragged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DockSide {
	Left,
	Right,
}

/// Set while the full-screen visualizer is shown.
struct FullScreenVisualizer {
	/// Whether the window was already full screen before, so leaving puts it back the way it
	/// was instead of always shrinking it.
	window_was_full_screen: bool,
}

/// A size the window should take (shadow included).
#[derive(Clone, Copy, Debug)]
struct WantedSize {
	size: Size<Pixels>,
	/// Whether the desktop was asked for it yet. A maximized window can't change size until
	/// it is restored, so then it waits.
	asked: bool,
}

/// Carried by GPUI while the visualizer band's bottom edge is being dragged.
#[derive(Clone, Copy)]
struct VisualizerResize;

/// Carried by GPUI while the portrait now-playing strip's edge is being dragged.
#[derive(Clone, Copy)]
struct StripResize;

/// Carried by GPUI while the portrait library strip's bottom edge is being dragged.
#[derive(Clone, Copy)]
struct LibraryResize;

/// The layout class for the window's current size (not its restore size).
pub(crate) fn current_layout(window: &Window) -> LayoutClass {
	let size = window.bounds().size;
	LayoutClass::from_size(f32::from(size.width), f32::from(size.height))
}

/// Whether the window floats freely, so the app may choose its size: not full screen,
/// maximized or snapped to a screen edge.
fn window_is_free(window: &Window) -> bool {
	let snapped = matches!(
		window.window_decorations(),
		Decorations::Client { tiling } if tiling.is_tiled()
	);
	!(window.is_fullscreen() || window.is_maximized() || snapped)
}

/// Makes a free window fill the screen again: maximized, full screen or both.
fn fill_screen(maximize: bool, full_screen: bool, window: &mut Window) {
	if maximize {
		window.zoom_window();
	}
	if full_screen {
		window.toggle_fullscreen();
	}
}

/// How much of a free window's width (and height) is the shadow drawn around it. Not measured,
/// because a maximized or full-screen window has none until it is restored.
fn window_shadow_width(window: &Window) -> Pixels {
	match window.window_decorations() {
		Decorations::Client { .. } => px(2. * SHADOW),
		// KDE takes the window's frame over only while it is full screen.
		Decorations::Server if cfg!(target_os = "linux") && window.is_fullscreen() => {
			px(2. * SHADOW)
		}
		Decorations::Server => px(0.),
	}
}

/// How long the elapsed time (and the now-playing title) takes to fade between colors on play
/// and pause.
const ELAPSED_FADE: Duration = Duration::from_millis(400);

/// The toolbar's elapsed time: it fades to the accent color when playback starts and back to
/// the normal text color when it pauses or stops (see [`glow`]). The time ticking every second
/// keeps the same id, so it doesn't restart the fade.
fn elapsed_time(elapsed: String, playing: bool, theme: &Theme) -> impl IntoElement {
	glow(
		div().child(elapsed),
		"elapsed-time",
		playing,
		theme.primary,
		theme.foreground,
	)
}

/// Fades `element`'s text color to `lit` while `playing` and to `dim` when not. Used for the
/// toolbar's elapsed time and title, the playing row of a playlist, and the title on the
/// full-screen visualizer's card.
///
/// GPUI keeps an animation's progress per element id. The id includes `playing`, so each
/// play/pause switch gives a new id and the fade starts over from the other color. `name` must
/// differ between the cells of one row.
pub(crate) fn glow<E>(
	element: E,
	name: &'static str,
	playing: bool,
	lit: Hsla,
	dim: Hsla,
) -> impl IntoElement
where
	E: Styled + IntoElement + 'static,
{
	let (from, to) = if playing { (dim, lit) } else { (lit, dim) };
	element.with_animation(
		(name, usize::from(playing)),
		Animation::new(ELAPSED_FADE).with_easing(ease_in_out),
		move |d, progress| d.text_color(mix(from, to, progress)),
	)
}

/// The toolbar's playing track: the title, then the artist (with its " — " separator). Only
/// the title fades between `lit` and `dim` (like [`glow`]); the artist keeps the text color
/// set around it.
///
/// Title and artist are one piece of text so they share a baseline. GPUI centres each line by
/// the tallest font in it, so a separate artist line containing, say, Japanese characters
/// (drawn with a taller fallback font) sat a little higher than the title.
fn now_playing_text(
	title: SharedString,
	artist: Option<SharedString>,
	playing: bool,
	lit: Hsla,
	dim: Hsla,
) -> impl IntoElement {
	let title_end = title.len();
	let text: SharedString = match artist {
		Some(artist) => format!("{title}{artist}").into(),
		None => title,
	};
	let (from, to) = if playing { (dim, lit) } else { (lit, dim) };
	StyledText::new(text).with_animation(
		("now-title-fade", usize::from(playing)),
		Animation::new(ELAPSED_FADE).with_easing(ease_in_out),
		move |text, progress| {
			let title_style = HighlightStyle {
				color: Some(mix(from, to, progress)),
				..Default::default()
			};
			text.with_highlights([(0..title_end, title_style)])
		},
	)
}

/// The two ends of the whole-window dim layer's fade, as the black layer's opacity: from dark
/// (`strength`, e.g. 0.2 for black at 20% opacity, which keeps 80% of each color's brightness)
/// to clear when `playing`, or from clear to dark when not.
fn dim_layer_ends(playing: bool, strength: f32) -> (f32, f32) {
	if playing {
		(strength, 0.)
	} else {
		(0., strength)
	}
}

/// A see-through black layer over the whole window that darkens the interface by
/// `strength` (Settings → Advanced → UI) while music is paused or stopped, fading in and out with the elapsed time
/// ([`ELAPSED_FADE`]). It has no mouse handlers, so clicks and hovers go straight through it to
/// the buttons underneath.
fn paused_dim_layer(playing: bool, strength: f32) -> impl IntoElement {
	let (from, to) = dim_layer_ends(playing, strength);
	// A new id on each play/pause switch restarts the fade (see `glow`).
	div()
		.absolute()
		.top_0()
		.left_0()
		.size_full()
		.with_animation(
			("paused-dim", usize::from(playing)),
			Animation::new(ELAPSED_FADE).with_easing(ease_in_out),
			move |layer, progress| layer.bg(black().opacity(from + (to - from) * progress)),
		)
}

/// The accent color dimmed halfway towards `rest` (the color the element has when it isn't
/// lit), for accent-colored toolbar and playlist pieces while music is paused or stopped.
pub(crate) fn half_lit(accent: Hsla, rest: Hsla) -> Hsla {
	mix(accent, rest, 0.5)
}

/// The two ends of a play/pause fade: from the dimmed color up to `lit` when `playing`, or
/// from `lit` down to `dim` when not (see [`glow`]).
fn fade_ends(playing: bool, lit: Hsla, dim: Hsla) -> (Hsla, Hsla) {
	if playing { (dim, lit) } else { (lit, dim) }
}

/// Makes a toolbar toggle button glow in the accent color (the color of the track title
/// and time) while it is on. While music is paused or stopped the glow fades to halfway
/// towards the normal text color, like the seek bar. When off it keeps the plain ghost look.
fn glow_when_on(
	button: Button,
	name: &'static str,
	on: bool,
	playing: bool,
	cx: &App,
) -> AnyElement {
	if !on {
		return button.into_any_element();
	}
	let theme = cx.theme();
	let hover = theme.list_hover.opacity(if theme.dark { 0.5 } else { 1.0 });
	let active = theme.list_active;
	let (from, to) = fade_ends(
		playing,
		theme.primary,
		half_lit(theme.primary, theme.foreground),
	);
	// A new id on each play/pause switch restarts the fade (see `glow`).
	button
		.with_animation(
			(name, usize::from(playing)),
			Animation::new(ELAPSED_FADE).with_easing(ease_in_out),
			move |button, progress| {
				button.custom(
					ButtonCustomVariant::new()
						.foreground(mix(from, to, progress))
						.hover(hover)
						.active(active),
				)
			},
		)
		.into_any_element()
}

/// Wraps a toolbar button and, when `active` is true, draws a small accent-colored dot
/// centred under its icon. Used by toggle buttons (shuffle, repeat) whose icon
/// alone doesn't show whether they are on. The dot dims with the button while music isn't
/// playing.
fn with_active_dot(
	button: AnyElement,
	name: &'static str,
	active: bool,
	playing: bool,
	cx: &App,
) -> impl IntoElement {
	let theme = cx.theme();
	let (from, to) = fade_ends(
		playing,
		theme.primary,
		half_lit(theme.primary, theme.foreground),
	);
	// `relative` makes the wrapper the anchor for the `absolute` dot below.
	div().relative().child(button).when(active, |wrapper| {
		wrapper.child(
			// A full-width strip pinned to the bottom edge, centring the dot.
			// It has no id or click handler, so clicks fall through to the button.
			div()
				.absolute()
				.bottom(px(1.))
				.left_0()
				.right_0()
				.flex()
				.justify_center()
				.child(div().size(px(4.)).rounded_full().with_animation(
					(name, usize::from(playing)),
					Animation::new(ELAPSED_FADE).with_easing(ease_in_out),
					move |dot, progress| dot.bg(mix(from, to, progress)),
				)),
		)
	})
}

/// An empty dock panel; the caller sets its size and content.
fn dock_frame(cx: &App) -> gpui::Div {
	v_flex()
		.flex_shrink_0()
		.overflow_hidden()
		.bg(cx.theme().sidebar)
}

/// The small heading at the top of a dock (e.g. "LIBRARY").
pub fn dock_heading(title: &'static str, cx: &App) -> impl IntoElement {
	div()
		.px_3()
		.pt_2()
		.pb_1p5()
		.text_xs()
		.font_weight(FontWeight::SEMIBOLD)
		.text_color(cx.theme().muted_foreground)
		.child(title)
}

/// An empty panel with a small heading (e.g. "NOW PLAYING"); the caller sets its size and content.
fn dock(title: &'static str, cx: &App) -> gpui::Div {
	dock_frame(cx).child(dock_heading(title, cx))
}

/// The library panel, cached so it is only redrawn when it changes itself. It fills the rest
/// of its dock. The panel draws its own "LIBRARY" heading so its focus line can sit above it.
fn cached_library(library: &Entity<LibraryPanel>) -> impl IntoElement {
	AnyView::from(library.clone()).cached(StyleRefinement::default().flex_1().min_h_0().w_full())
}

/// The playlists panel, cached like the library (it redraws itself when the playlists change).
fn cached_playlists(playlists: &Entity<PlaylistsPanel>) -> impl IntoElement {
	AnyView::from(playlists.clone()).cached(StyleRefinement::default().flex_1().min_h_0().w_full())
}

/// Splits dropped paths into folders (kept) and a count of everything else (loose files).
/// Reads the disk, so call it off the UI thread.
fn split_folders(paths: Vec<PathBuf>) -> (Vec<PathBuf>, usize) {
	let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
		paths.into_iter().partition(|path| path.is_dir());
	(folders, files.len())
}

/// The message shown after something is dropped on the library: `added` new music folders,
/// `already` folders that were in the library before, and `files` loose files that were skipped.
fn library_drop_note(added: usize, already: usize, files: usize) -> Notification {
	let folders = |n: usize| match n {
		1 => "1 music folder".to_string(),
		n => format!("{n} music folders"),
	};
	let skipped = match files {
		1 => "skipped 1 file".to_string(),
		n => format!("skipped {n} files"),
	};
	match (added, already, files) {
		(0, 0, _) => Notification::warning("Drop a folder to add it to the library"),
		(0, 1, 0) => Notification::info("That folder is already in the library"),
		(0, _, 0) => Notification::info("Those folders are already in the library"),
		(0, _, _) => Notification::warning(format!(
			"Folders already in the library; {skipped} (only folders can be added)"
		)),
		(n, _, 0) => Notification::success(format!("Added {}", folders(n))),
		(n, _, _) => Notification::warning(format!(
			"Added {}; {skipped} (only folders can be added)",
			folders(n)
		)),
	}
}

/// Read playlist `files` and find their moved tracks in `library` (see
/// [`import::relink_missing`]). Reads the disk (maybe a slow network share), so call it off the
/// UI thread.
fn read_playlists(
	files: &[PathBuf],
	library: &audious_library::Index,
) -> Vec<audious_library::Result<ImportedPlaylist>> {
	files
		.iter()
		.map(|file| {
			let mut imported = import::read_playlist_file(file)?;
			let library_paths = library.tracks.iter().map(|t| t.path.as_path());
			import::relink_missing(&mut imported, library_paths, |p| p.is_file());
			Ok(imported)
		})
		.collect()
}

/// The message shown after exporting the playlist `name` with `tracks` tracks to `file`.
fn export_note(
	name: &str,
	format: export::ExportFormat,
	tracks: usize,
	file: &std::path::Path,
) -> String {
	let tracks = match tracks {
		1 => "1 track".to_string(),
		n => format!("{n} tracks"),
	};
	let file_name = file
		.file_name()
		.unwrap_or(file.as_os_str())
		.to_string_lossy();
	format!(
		"Exported \u{201c}{name}\u{201d} as {}: {tracks} \u{2192} {file_name}",
		format.name()
	)
}

/// The message shown after exporting every tab: `written` files in `folder`, `failed` that
/// couldn't be written and `empty` tabs that were skipped.
fn export_all_note(
	written: usize,
	failed: usize,
	empty: usize,
	folder: &std::path::Path,
) -> Notification {
	let count = |n: usize, one: &str, many: &str| match n {
		1 => format!("1 {one}"),
		n => format!("{n} {many}"),
	};
	let folder_name = folder
		.file_name()
		.unwrap_or(folder.as_os_str())
		.to_string_lossy();
	let mut message = format!(
		"Exported {} as M3U to \u{201c}{folder_name}\u{201d}",
		count(written, "playlist", "playlists")
	);
	if empty > 0 {
		message.push_str(&format!(
			" \u{b7} {} skipped",
			count(empty, "empty tab", "empty tabs")
		));
	}
	if failed > 0 {
		message.push_str(&format!(" \u{b7} {failed} couldn't be written"));
		Notification::warning(message)
	} else {
		Notification::success(message)
	}
}

/// The busy notification shown while playlist `files` are read: the file's name for one,
/// how many for more.
fn importing_message(files: &[PathBuf]) -> String {
	match files {
		[file] => {
			let name = file
				.file_name()
				.unwrap_or(file.as_os_str())
				.to_string_lossy();
			format!("Importing \u{201c}{name}\u{201d}\u{2026}")
		}
		_ => format!("Importing {} playlists\u{2026}", files.len()),
	}
}

/// What happened to Audacious's library folder during an import from Audacious.
#[derive(Debug, Default, PartialEq)]
enum LibraryImport {
	/// Audacious has no library folder set.
	#[default]
	NotSet,
	/// It was added to the music folders (and is being scanned).
	Added,
	/// It's one of the music folders already, or inside one.
	AlreadyImported,
	/// The folder Audacious names doesn't exist (any more).
	FolderMissing(PathBuf),
}

/// What happened when importing from Audacious, for one notification.
#[derive(Debug, Default)]
struct BulkImport {
	/// Playlists added as new tabs.
	added: usize,
	/// Their tracks, and how many of those were found in the library, missing or streams.
	tracks: usize,
	relinked: usize,
	missing: usize,
	streams_skipped: usize,
	/// Playlists left out because a tab with the same name and tracks is already open.
	already_open: usize,
	/// Playlist files that couldn't be read.
	failed: usize,
	/// Whether Audacious's "Library" playlist was there (and left out).
	library_playlist_skipped: bool,
	library: LibraryImport,
}

impl BulkImport {
	/// Count one playlist that was added.
	fn add(&mut self, imported: &ImportedPlaylist) {
		self.added += 1;
		self.tracks += imported.playlist.tracks.len();
		self.relinked += imported.relinked;
		self.missing += imported.missing;
		self.streams_skipped += imported.streams_skipped;
	}
}

/// The message shown after importing from Audacious: the playlists first, then the library.
fn audacious_import_note(summary: &BulkImport) -> Notification {
	let count = |n: usize, one: &str, many: &str| match n {
		1 => format!("1 {one}"),
		n => format!("{n} {many}"),
	};
	let mut parts = Vec::new();
	if summary.added > 0 {
		parts.push(count(summary.tracks, "track", "tracks"));
		if summary.relinked > 0 {
			parts.push(format!("{} found in library", summary.relinked));
		}
		if summary.missing > 0 {
			parts.push(format!("{} missing", summary.missing));
		}
		if summary.streams_skipped > 0 {
			parts.push(count(
				summary.streams_skipped,
				"stream skipped",
				"streams skipped",
			));
		}
		if summary.already_open > 0 {
			parts.push(format!("{} already open", summary.already_open));
		}
	}
	if summary.failed > 0 {
		parts.push(format!("{} couldn't be read", summary.failed));
	}
	match &summary.library {
		LibraryImport::Added => parts.push("library folder added".to_string()),
		LibraryImport::AlreadyImported => {
			parts.push("library skipped: already imported".to_string())
		}
		LibraryImport::FolderMissing(folder) => {
			parts.push(format!("library folder not found: {}", folder.display()))
		}
		LibraryImport::NotSet if summary.library_playlist_skipped => {
			parts.push("Library playlist skipped".to_string())
		}
		LibraryImport::NotSet => {}
	}

	let message = if summary.added > 0 {
		let playlists = count(summary.added, "playlist", "playlists");
		format!(
			"Imported {playlists} from Audacious: {}",
			parts.join(" \u{b7} ")
		)
	} else {
		let headline = if summary.already_open > 0 {
			"Audacious's playlists are already open"
		} else if parts.is_empty() {
			return Notification::warning("No Audacious playlists found");
		} else {
			"No new playlists from Audacious"
		};
		std::iter::once(headline.to_string())
			.chain(parts)
			.collect::<Vec<_>>()
			.join(" \u{b7} ")
	};
	let problem = summary.missing > 0
		|| summary.failed > 0
		|| matches!(summary.library, LibraryImport::FolderMissing(_));
	if problem {
		Notification::warning(message)
	} else if summary.added > 0 || summary.library == LibraryImport::Added {
		Notification::success(message)
	} else {
		Notification::info(message)
	}
}

/// The message shown after importing a playlist: how many tracks it got, and how many were
/// found in the library, couldn't be found, or were internet streams that were skipped.
fn import_note(imported: &ImportedPlaylist) -> Notification {
	let name = &imported.playlist.name;
	let count = |n: usize, one: &str, many: &str| match n {
		1 => format!("1 {one}"),
		n => format!("{n} {many}"),
	};
	let tracks = imported.playlist.tracks.len();
	let mut parts = vec![count(tracks, "track", "tracks")];
	if imported.relinked > 0 {
		parts.push(format!("{} found in library", imported.relinked));
	}
	if imported.missing > 0 {
		parts.push(format!("{} missing", imported.missing));
	}
	if imported.streams_skipped > 0 {
		parts.push(count(
			imported.streams_skipped,
			"stream skipped",
			"streams skipped",
		));
	}
	let message = format!("Imported \u{201c}{name}\u{201d}: {}", parts.join(" · "));
	if tracks == 0 && imported.streams_skipped > 0 {
		Notification::warning(format!(
			"\u{201c}{name}\u{201d} only has internet streams, which can't be added"
		))
	} else if tracks == 0 {
		Notification::warning(format!("\u{201c}{name}\u{201d} has no tracks to import"))
	} else if imported.missing > 0 {
		Notification::warning(message)
	} else {
		Notification::success(message)
	}
}

/// The now-playing panel, cached so it is only redrawn when it changes itself (not on every
/// playback position tick that redraws the seek bar).
fn cached_now_playing(panel: &Entity<NowPlayingPanel>) -> impl IntoElement {
	AnyView::from(panel.clone()).cached(StyleRefinement::default().size_full())
}

/// Thickness of every draggable resize strip (pixels). Wider means an easier target to grab.
const RESIZE_HANDLE: f32 = 8.0;

/// A thin draggable strip along the top or bottom edge of a panel in the portrait stack, drawn
/// over it. `drag` is the value GPUI carries while it is dragged, which tells the panel's
/// `on_drag_move` listener that this handle is the one moving.
fn height_resize_handle<T: 'static>(
	id: &'static str,
	at_top: bool,
	drag: T,
	cx: &App,
) -> impl IntoElement {
	let handle = div()
		.id(id)
		.absolute()
		.left_0()
		.w_full()
		.h(px(RESIZE_HANDLE))
		.cursor(CursorStyle::ResizeUpDown)
		.hover(|d| d.bg(cx.theme().border))
		// Dragging shows nothing extra; the panel itself follows the mouse.
		.on_drag(drag, |_, _, _, cx| cx.new(|_| EmptyView));
	if at_top {
		handle.top_0()
	} else {
		handle.bottom_0()
	}
}

/// A thin draggable strip on a dock's inner edge.
fn resize_handle(side: DockSide, cx: &App) -> impl IntoElement {
	let id = match side {
		DockSide::Left => "resize-left",
		DockSide::Right => "resize-right",
	};
	div()
		.id(id)
		.w(px(RESIZE_HANDLE))
		.h_full()
		.flex_shrink_0()
		.cursor(CursorStyle::ResizeLeftRight)
		.hover(|d| d.bg(cx.theme().border))
		// Dragging shows nothing extra; the dock itself follows the mouse.
		.on_drag(side, |_, _, _, cx| cx.new(|_| EmptyView))
}

pub struct Workspace {
	state: Entity<AppState>,
	focus: FocusHandle,
	playlist: Entity<PlaylistView>,
	menu_bar: Entity<MenuBar>,
	library: Entity<LibraryPanel>,
	/// The list of playlists, shown where the library goes when chosen instead of it.
	playlists: Entity<PlaylistsPanel>,
	now_playing: Entity<NowPlayingPanel>,
	visualizer: Entity<VisualizerPanel>,
	palette: Option<Entity<Palette>>,
	/// Dialogs and notifications, drawn on top of everything else.
	overlay: Entity<Overlay>,
	/// The height of the top bars (menus, toolbar, a seek bar at the top), measured as they are
	/// drawn and shared with the overlay so notifications appear below them.
	top_bars_height: Rc<Cell<Pixels>>,
	seek: Entity<SliderState>,
	/// While the seek slider is dragged: the previewed position.
	seek_preview: Option<Duration>,
	volume: Entity<SliderState>,
	/// Volume to restore when unmuting.
	unmute_to: Option<f32>,
	/// How many of the state's errors have been shown as notifications.
	errors_shown: u64,
	/// How many of the state's warnings have been shown as notifications.
	warnings_shown: u64,
	/// The busy notification showing library or ReplayGain scan progress.
	scan_notice: ProgressNotice,
	/// The window's current shape; decides where the docks go.
	layout: LayoutClass,
	/// Portrait windows only: whether the library strip (showing the library or the playlists
	/// panel) is open. Not saved, so a tall window never changes the side-dock preference used
	/// by normal windows.
	portrait_library_open: bool,
	/// Whether the label right of the seek bar shows the time left (`-1:13`) instead of the
	/// track's length. Clicking the label flips it.
	show_remaining: bool,
	/// `Some` while only the visualizer is shown, filling the screen.
	full_visualizer: Option<FullScreenVisualizer>,
	/// Keyboard focus for the full-screen visualizer, so Esc (bound in its key context) leaves
	/// it. The playlist that normally has the keyboard isn't drawn then.
	full_visualizer_focus: FocusHandle,
	/// Times the full-screen visualizer's now-playing card fading in and out.
	card: CardClock,
	/// Where the mouse was last seen over the full-screen visualizer, so only a real move
	/// brings the card back.
	last_cursor: Option<Point<Pixels>>,
	/// The track the card was last shown for, to notice when the track changes.
	card_track: Option<PathBuf>,
	/// Whether the mouse pointer is hidden because it sat still over a visualizer.
	cursor_hidden: bool,
	/// Counts down to hiding the pointer; replacing it (on each mouse move) cancels the old
	/// countdown, because dropping a `Task` stops it.
	cursor_timer: Option<Task<()>>,
	/// `Some` while the miniplayer is shown.
	mini: Option<MiniPlayer>,
	/// Keyboard focus for the miniplayer, because the playlist isn't drawn then.
	mini_focus: FocusHandle,
	/// The miniplayer's width and height, kept for the next time it opens.
	mini_side: f32,
	/// Fades the miniplayer's track details and controls in and out.
	mini_fade: Fader,
	/// Whether the mouse was pressed on the miniplayer's cover, so moving it moves the window.
	mini_press: bool,
	/// The size the window should take but may not have yet.
	wanted_size: Option<WantedSize>,
	/// Counts down to checking the size after a resize; each resize replaces it.
	settle_timer: Option<Task<()>>,
	/// The status bar's open output device menu, and what listens for it closing.
	output_menu: Option<(Entity<PopupMenu>, Subscription)>,
	/// Lists the output devices for that menu; clicking the button again replaces it.
	output_menu_loading: Option<Task<()>>,
}

impl Workspace {
	pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let playlist = cx.new(|cx| PlaylistView::new(state.clone(), cx));
		let playlist_focus = playlist.focus_handle(cx);
		let library = cx.new(|cx| LibraryPanel::new(state.clone(), window, cx));
		// A press on a library track goes to the playlist, which handles dragging it in.
		cx.subscribe(&library, |this, _, event: &TrackPressed, cx| {
			// The event is only lent to this listener, so the paths are copied to hand over.
			let paths = event.paths.clone();
			this.playlist.update(cx, |playlist, _| {
				playlist.press_library_tracks(paths, event.position)
			});
		})
		.detach();
		// Selected library rows were put into a new playlist: let its name be typed straight away.
		cx.subscribe_in(
			&library,
			window,
			|this, _, event: &PlaylistCreated, window, cx| {
				this.playlist.update(cx, |playlist, cx| {
					playlist.start_rename(event.playlist, window, cx)
				});
			},
		)
		.detach();
		let playlists = cx.new(|cx| PlaylistsPanel::new(state.clone(), window, cx));
		// A playlist started from the playlists panel: bring its tab and track into view.
		cx.subscribe(&playlists, |this, _, event: &RevealPlaylist, cx| {
			let playlist = event.playlist;
			this.playlist
				.update(cx, |view, cx| view.reveal_playlist(playlist, cx));
		})
		.detach();
		let now_playing = cx.new(|cx| NowPlayingPanel::new(state.clone(), cx));
		let visualizer = cx.new(|cx| VisualizerPanel::new(state.clone(), now_playing.clone(), cx));
		let menu_bar = cx.new(|_| MenuBar::new(state.clone(), playlist_focus));
		let overlay = cx.new(Overlay::new);
		crate::ui::overlay::register(window, &overlay, cx);

		let seek = cx.new(|_| SliderState::new().min(0.0).max(SEEK_STEPS).step(1.0));
		cx.subscribe(&seek, |this, _, event: &SliderEvent, cx| {
			let duration = this.state.read(cx).duration.unwrap_or_default();
			match event {
				SliderEvent::Change(v) => {
					this.seek_preview = Some(duration.mul_f32(*v / SEEK_STEPS));
				}
				SliderEvent::Release(v) => {
					this.seek_preview = None;
					let to = duration.mul_f32(*v / SEEK_STEPS);
					update_state(&this.state, cx, |s| s.seek(to));
				}
			}
			cx.notify();
		})
		.detach();

		let initial_volume = state.read(cx).settings.volume;
		let volume = cx.new(|_| {
			SliderState::new()
				.min(0.0)
				.max(100.0)
				.step(1.0)
				.wheel_step(5.0)
				.default_value(initial_volume * 100.0)
		});
		cx.subscribe(&volume, |this, _, event: &SliderEvent, cx| {
			let (SliderEvent::Change(v) | SliderEvent::Release(v)) = event;
			this.unmute_to = None;
			update_state(&this.state, cx, |s| s.set_volume(*v / 100.0));
		})
		.detach();

		// On every resize: re-pick the layout from the window's current size, and remember the
		// window size for the next launch.
		cx.observe_window_bounds(window, |this, window, cx| {
			let layout = current_layout(window);
			if layout != this.layout {
				log::info!("layout: {layout:?}");
				this.layout = layout;
				cx.notify();
			}
			this.window_resized(window, cx);
			this.remember_window_size(window, cx);
		})
		.detach();

		// Keep the sliders in step with playback (unless the user is dragging).
		cx.observe_in(&state, window, |this, state, window, cx| {
			let s = state.read(cx);
			let (position, duration, volume) = (s.position, s.duration, s.settings.volume * 100.0);
			// A new track brings the full-screen visualizer's card back.
			let playing = s.now.as_ref().map(|now| &now.info.path);
			if this.card_track.as_ref() != playing {
				// Copied (once per track) because the state's copy changes with the next track.
				this.card_track = playing.cloned();
				this.card
					.track_changed(Instant::now(), s.settings.keep_full_screen_info);
			}
			if this.seek_preview.is_none() {
				let value = seek_step(position, duration) as f32;
				this.seek.update(cx, |slider, cx| {
					slider.set_value(value, cx);
					slider.set_wheel_step(seek_wheel_step(duration));
				});
			}
			if (this.volume.read(cx).value() - volume).abs() > 0.5 {
				this.volume
					.update(cx, |slider, cx| slider.set_value(volume, cx));
			}
			// Show new errors (e.g. "device busy", unreadable files) as notifications.
			let (count, last) = {
				let s = state.read(cx);
				(s.error_count, s.errors.last().cloned())
			};
			if count > this.errors_shown {
				this.errors_shown = count;
				if let Some(message) = last {
					window.push_notification(Notification::error(message), cx);
				}
			}
			// Warnings (e.g. a network share went offline) show the same way, in warning colors.
			let (count, last) = {
				let s = state.read(cx);
				(s.warning_count, s.last_warning.clone())
			};
			if count > this.warnings_shown {
				this.warnings_shown = count;
				if let Some(message) = last {
					window.push_notification(Notification::warning(message), cx);
				}
			}
			// Library and ReplayGain scan progress shows as a busy notification that updates
			// as the scan goes and goes away when it ends.
			match this.scan_notice.next(background_work_text(state.read(cx))) {
				ProgressAction::None => {}
				ProgressAction::Show(text) => {
					let id = window.push_notification(Notification::busy(text), cx);
					this.scan_notice.shown(id);
				}
				ProgressAction::Update(id, text) => {
					if !window.update_notification(id, Notification::busy(text), cx) {
						this.scan_notice.closed();
					}
				}
				ProgressAction::Dismiss(id) => window.dismiss_notification(id, cx),
			}
			cx.notify();
		})
		.detach();

		// The miniplayer draws the cover the now-playing panel loads, so it follows it.
		cx.observe(&now_playing, |this, _, cx| {
			if this.mini.is_some() {
				cx.notify();
			}
		})
		.detach();

		// When the focused element disappears (e.g. Ctrl+B hides the library while it has the
		// keyboard), GPUI leaves focus on nothing, so key presses never reach the workspace and
		// its shortcuts stop working until something is clicked. Hand the keyboard to the
		// playlist instead.
		cx.on_focus_lost(window, |this, window, cx| {
			window.focus(&this.main_focus(cx), cx);
			cx.notify();
		})
		.detach();

		let focus = cx.focus_handle();
		window.focus(&playlist.focus_handle(cx), cx);
		Self {
			state,
			focus,
			playlist,
			menu_bar,
			library,
			playlists,
			now_playing,
			visualizer,
			palette: None,
			top_bars_height: overlay.read(cx).notification_top(),
			overlay,
			seek,
			seek_preview: None,
			volume,
			unmute_to: None,
			errors_shown: 0,
			warnings_shown: 0,
			scan_notice: ProgressNotice::default(),
			layout: current_layout(window),
			portrait_library_open: false,
			show_remaining: false,
			full_visualizer: None,
			full_visualizer_focus: cx.focus_handle(),
			card: CardClock::default(),
			last_cursor: None,
			card_track: None,
			cursor_hidden: false,
			cursor_timer: None,
			mini: None,
			mini_focus: cx.focus_handle(),
			mini_side: mini_player::DEFAULT_SIDE,
			mini_fade: Fader::default(),
			mini_press: false,
			wanted_size: None,
			settle_timer: None,
			output_menu: None,
			output_menu_loading: None,
		}
	}

	/// What gets the keyboard when nothing else has it: the playlist, or the full-screen
	/// visualizer or the miniplayer while that is shown instead.
	fn main_focus(&self, cx: &App) -> FocusHandle {
		// Cloning a focus handle copies a reference to it, as `focus_handle` also does. The
		// full-screen visualizer comes first, because it can cover the miniplayer.
		if self.full_visualizer.is_some() {
			self.full_visualizer_focus.clone()
		} else if self.mini.is_some() {
			self.mini_focus.clone()
		} else {
			self.playlist.focus_handle(cx)
		}
	}

	// ----- Palette -----

	fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
		let palette = cx.new(|cx| Palette::new(self.state.clone(), mode, window, cx));
		cx.subscribe_in(&palette, window, |this, _, _: &DismissEvent, window, cx| {
			this.close_palette(window, cx);
		})
		.detach();
		cx.subscribe_in(
			&palette,
			window,
			|this, _, event: &PaletteEvent, window, cx| {
				let PaletteEvent::Run(action) = event;
				let action = action.boxed_clone();
				this.close_palette(window, cx);
				window.dispatch_action(action, cx);
			},
		)
		.detach();
		self.palette = Some(palette);
		cx.notify();
	}

	fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if let Some(palette) = self.palette.take() {
			palette.update(cx, |p, cx| p.cancel(cx));
		}
		window.focus(&self.main_focus(cx), cx);
		cx.notify();
	}

	// ----- Rendering -----

	/// The top row: File / Playlist / Output / View menus. It is also the window's title bar
	/// (drag it to move the window; the window buttons sit on its right). Clicking the app's
	/// name in the middle opens the About popup, like About > About Audious….
	fn render_menu_bar(&self, cx: &App) -> impl IntoElement {
		TitleBar::new()
			// Opened directly rather than through the `OpenAbout` action: actions start from
			// the focused element, so with nothing in the workspace focused (say, after a
			// popup closed) the action never reached the workspace and the click did nothing.
			.on_title_click(about_dialog::open)
			// On macOS the menus are in the system's menu bar instead (see native_menus.rs).
			// Cached: redrawn only when the menu bar itself is notified (a menu opens or
			// closes), not on every visualizer frame that redraws the workspace. A cached view
			// is as big as the style given here (not as big as its content), so it fills the
			// space the title bar leaves for it; without a size it would be 0 x 0 and the
			// menu titles would hang below the bar's centre line.
			.when(!native_menu_bar(), |bar| {
				bar.contents_width(self.menu_bar.read(cx).width()).child(
					AnyView::from(self.menu_bar.clone())
						.cached(StyleRefinement::default().size_full()),
				)
			})
	}

	/// The row under the menus: transport buttons, shuffle/repeat, the playing track, volume.
	fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		// Only the title gets the playback color; the artist, with its " — " separator,
		// follows after it in the normal text color (see `now_playing_text`).
		let (now_title, now_artist): (SharedString, Option<SharedString>) = match s.now_labels() {
			Some(labels) => (
				labels.title.unwrap_or_default().into(),
				labels.artist.map(|a| format!(" — {a}").into()),
			),
			None => ("audious".into(), None),
		};
		// Elapsed and total time for the playing track. Elapsed follows the seek slider while
		// it is dragged.
		let play_time = s.now.as_ref().map(|_| {
			let elapsed = format::time(self.seek_preview.unwrap_or(s.position));
			let total = format!(" / {}", format::total_time(s.duration));
			(elapsed, total)
		});
		let playing = s.transport == Transport::Playing;
		// The title follows the elapsed time's colors (see `elapsed_time`); with nothing loaded
		// it stays muted.
		let (title_lit, title_dim) = if s.now.is_some() {
			(theme.primary, theme.foreground)
		} else {
			(theme.muted_foreground, theme.muted_foreground)
		};
		let volume = s.settings.volume;
		// Fixed volume (exclusive mode, see `AppState::volume_locked`): the slider is greyed out.
		let volume_locked = s.volume_locked();
		let volume_icon = if volume == 0.0 {
			IconName::VolumeX
		} else if volume < 0.5 {
			IconName::Volume1
		} else {
			IconName::Volume2
		};
		h_flex()
			.h(rems_from_px(36.))
			.flex_shrink_0()
			.bg(theme.title_bar)
			.border_b_1()
			.border_color(theme.border)
			// Clicking here must not move keyboard focus off the playlist or library (which
			// would hide their accent line and replay its flash when focus returns).
			.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
			.child(
				h_flex()
					.flex_1()
					.min_w_0()
					.gap_1()
					.px_2()
					.child(self.render_transport(cx))
					.child(
						div()
							.id("now-title")
							.ml_2()
							// Only as wide as its text, so the time can sit right after it.
							// It still shrinks (and truncates with "…") when space runs out.
							.flex_shrink_1()
							.min_w_0()
							.flex()
							.overflow_hidden()
							.text_sm()
							.cursor_pointer()
							.when(s.now.is_some(), |d| d.font_weight(FontWeight::MEDIUM))
							.child(
								div()
									.min_w_0()
									.truncate()
									.text_color(theme.foreground)
									.child(now_playing_text(
										now_title, now_artist, playing, title_lit, title_dim,
									)),
							)
							.on_click(cx.listener(|this, _, _, cx| {
								this.playlist.update(cx, |p, cx| p.scroll_to_playing(cx));
							})),
					)
					// Mono font so the digits don't shift sideways as the time ticks.
					.when_some(play_time, |d, (elapsed, total)| {
						d.child(
							h_flex()
								.flex_shrink_0()
								.ml_2()
								// Same size as the title: the row centres each box, so a smaller
								// size would sit with its baseline higher than the title's.
								.text_sm()
								.font_family(theme.mono_font_family.clone())
								.child(elapsed_time(elapsed, playing, &theme))
								.child(div().text_color(theme.muted_foreground).child(total)),
						)
					})
					// Empty spacer that takes the leftover width, keeping volume at the right edge.
					.child(div().flex_1())
					.child(
						Button::new("mute")
							.icon(volume_icon)
							.ghost()
							.small()
							.tooltip(if volume_locked {
								"Mute (V). Volume fixed at 100% for bit-perfect playback: \
								 your amplifier sets the volume"
							} else {
								"Mute (V)"
							})
							.on_click(cx.listener(|this, _, window, cx| {
								this.toggle_mute(&ToggleMute, window, cx)
							})),
					)
					.child(
						div()
							.w(rems_from_px(if self.layout == LayoutClass::Portrait {
								70.
							} else {
								110.
							}))
							// The slider's 16 px handle is centred on the value, so at full
							// volume half of it sticks out past this box. The margin keeps
							// it clear of the window edge, matching the left-hand padding.
							.mr_2()
							.child(
								Slider::new(&self.volume)
									.disabled(volume_locked)
									.dim_unless_playing(playing),
							),
					),
			)
	}

	/// Previous, play / pause, stop, next, shuffle and repeat, side by side. Shown in the
	/// toolbar and the miniplayer.
	fn render_transport(&self, cx: &Context<Self>) -> gpui::Div {
		let s = self.state.read(cx);
		let playing = s.transport == Transport::Playing;
		let play_icon = if playing {
			IconName::Pause
		} else {
			IconName::Play
		};
		let transport_button = |id: &'static str, icon: IconName, tooltip: &'static str| {
			Button::new(id).icon(icon).ghost().small().tooltip(tooltip)
		};

		h_flex()
			.flex_shrink_0()
			.gap_1()
			.child(
				transport_button("prev", IconName::SkipBack, "Previous (Shift+A)").on_click(
					cx.listener(|this, _, _, cx| update_state(&this.state, cx, |s| s.previous())),
				),
			)
			.child(
				transport_button("play", play_icon, "Play / Pause (Space)").on_click(cx.listener(
					|this, _, _, cx| update_state(&this.state, cx, |s| s.toggle_pause()),
				)),
			)
			.child(
				transport_button("stop", IconName::Square, "Stop (Shift+Space)").on_click(
					cx.listener(|this, _, _, cx| update_state(&this.state, cx, |s| s.stop())),
				),
			)
			.child(
				transport_button("next", IconName::SkipForward, "Next (Shift+D)").on_click(
					cx.listener(|this, _, _, cx| update_state(&this.state, cx, |s| s.next())),
				),
			)
			.child(self.render_shuffle_button(s.settings.shuffle, playing, cx))
			.child(self.render_repeat_button(s.settings.repeat, playing, cx))
	}

	/// The toolbar's repeat button. `Repeat::One` swaps to the "repeat 1" icon;
	/// `Repeat::All` keeps the plain icon but adds a small accent-colored dot under it, so it
	/// doesn't look the same as `Repeat::Off`.
	fn render_repeat_button(
		&self,
		repeat: Repeat,
		playing: bool,
		cx: &Context<Self>,
	) -> impl IntoElement {
		let button = Button::new("repeat")
			.icon(if repeat == Repeat::One {
				IconName::Repeat1
			} else {
				IconName::Repeat
			})
			.ghost()
			.small()
			.tooltip(match repeat {
				Repeat::Off => "Repeat: off (R)",
				Repeat::All => "Repeat: playlist (R)",
				Repeat::One => "Repeat: track (R)",
			})
			.on_click(cx.listener(|this, _, _, cx| this.cycle_repeat(cx)));
		let button = glow_when_on(button, "repeat-glow", repeat != Repeat::Off, playing, cx);
		with_active_dot(button, "repeat-dot", repeat == Repeat::All, playing, cx)
	}

	/// The toolbar's shuffle button, with a small accent-colored dot under it while shuffle is on.
	fn render_shuffle_button(
		&self,
		on: bool,
		playing: bool,
		cx: &Context<Self>,
	) -> impl IntoElement {
		let button = Button::new("shuffle")
			.icon(IconName::Shuffle)
			.ghost()
			.small()
			.tooltip(if on {
				"Shuffle: on (Shift+R)"
			} else {
				"Shuffle: off (Shift+R)"
			})
			.on_click(cx.listener(|this, _, _, cx| {
				update_state(&this.state, cx, |s| s.set_shuffle(!s.settings.shuffle))
			}));
		let button = glow_when_on(button, "shuffle-glow", on, playing, cx);
		with_active_dot(button, "shuffle-dot", on, playing, cx)
	}

	/// The seek bar row. `at_top` puts its border below it instead of above it.
	fn render_seek_bar(&self, at_top: bool, cx: &mut Context<Self>) -> impl IntoElement {
		let (background, border) = (cx.theme().title_bar, cx.theme().border);
		self.render_seek_row(cx)
			.bg(background)
			.when(at_top, |d| d.border_b_1())
			.when(!at_top, |d| d.border_t_1())
			.border_color(border)
	}

	/// The elapsed time, the seek slider and the total (or remaining) time, without a
	/// background. The seek bar and the miniplayer are built on it.
	fn render_seek_row(&self, cx: &mut Context<Self>) -> gpui::Div {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let position = self.seek_preview.unwrap_or(s.position);
		let duration = s.duration;
		let enabled = s.now.is_some() && duration.is_some_and(|d| !d.is_zero());
		let playing = s.transport == Transport::Playing;
		// The label right of the seek bar: the time left, or the track's length.
		let remaining = if self.show_remaining && s.now.is_some() {
			format::remaining_time(position, duration)
		} else {
			None
		};
		let show_minus = remaining.is_some();
		let right_time = remaining.unwrap_or_else(|| format::total_time(duration));
		h_flex()
			.h(rems_from_px(34.))
			.px_3()
			.gap_3()
			.flex_shrink_0()
			.text_xs()
			.font_family(theme.mono_font_family.clone())
			.text_color(theme.muted_foreground)
			// Clicking here must not move keyboard focus off the playlist or library (which
			// would hide their accent line and replay its flash when focus returns).
			.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
			.child(glow(
				div()
					.w(rems_from_px(48.))
					.text_right()
					.child(if s.now.is_some() {
						format::time(position)
					} else {
						"0:00".into()
					}),
				"seek-elapsed-time",
				playing,
				if s.now.is_some() {
					theme.primary
				} else {
					theme.muted_foreground
				},
				theme.muted_foreground,
			))
			.child(
				div().flex_1().child(
					Slider::new(&self.seek)
						.disabled(!enabled)
						.dim_unless_playing(playing),
				),
			)
			.child(
				div()
					.id("seek-total-time")
					// Room for `-1:02:03`, the longest it gets.
					.w(rems_from_px(56.))
					.cursor_pointer()
					.hover(|d| d.text_color(theme.foreground))
					.flex()
					// The minus sign is always there, just see-through when showing the length,
					// so it keeps its space and the digits never shift sideways.
					.child(
						div()
							.when(!show_minus, |d| d.text_color(transparent_black()))
							.child("-"),
					)
					.child(right_time)
					.on_click(cx.listener(|this, _, _, cx| {
						this.show_remaining = !this.show_remaining;
						cx.notify();
					})),
			)
	}

	fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let output_button = self.render_output_button(cx);
		let s = self.state.read(cx);
		let format_text = s
			.now
			.as_ref()
			.map(|n| format::track_format(&n.info))
			.unwrap_or_default();
		let portrait = self.layout == LayoutClass::Portrait;
		let output = s.now.as_ref().map(|n| {
			let mut t = format!("● {}", n.path);
			if n.path.crossfade {
				// For the few seconds of a fade, "crossfading" stands alone.
			} else if portrait {
				// Portrait hides the stream format column, so show the track's bitrate here
				// instead (nothing if the length is unknown). It skips the card name; the
				// "Exclusive: <card>" button already shows it.
				if let Some(kbps) = n.info.bitrate_kbps {
					t.push_str(&format!(" · {}", format::bitrate(kbps)));
				}
			} else if let Some(x) = &s.exclusive {
				t.push_str(&format!(" · exclusive: {}", format::card_name(&x.card)));
			}
			(t, crate::now_playing::path_color(&n.path, &theme))
		});
		// The output button repeats the signal path's dot, and takes its color when that is green
		// or amber. The neutral grey would make the button look switched off, so then the text
		// keeps its normal color.
		let output_dot = output.as_ref().map(|(_, color)| *color);
		let output_label_color = s.now.as_ref().and_then(|n| {
			(format::path_tone(&n.path) != format::PathTone::Untouched)
				.then(|| crate::now_playing::path_color(&n.path, &theme))
		});
		let playlist_info = s.session.playlists.get(s.session.active).map(|p| {
			let total = s.playlist_duration(s.session.active);
			format!("{} tracks · {}", p.tracks.len(), format::time(total))
		});
		let left_visible = if portrait {
			self.portrait_library_open
		} else {
			s.settings.left_dock.visible
		};
		// The button opens and closes whichever panel the left dock shows.
		let left_panel = s.settings.left_panel;
		let right_visible = s.settings.right_dock.visible;

		h_flex()
			.h(rems_from_px(26.))
			.px_2()
			.gap_3()
			.flex_shrink_0()
			.text_xs()
			.bg(theme.status_bar)
			.border_t_1()
			.border_color(theme.status_bar_border)
			.text_color(theme.muted_foreground)
			// Clicking here must not move keyboard focus off the playlist or library (which
			// would hide their accent line and replay its flash when focus returns).
			.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
			.child(
				Button::new("toggle-library")
					.icon(if left_visible {
						IconName::PanelLeftClose
					} else {
						IconName::PanelLeftOpen
					})
					.ghost()
					.xsmall()
					.when(left_panel == LeftPanel::Library, |b| {
						b.tooltip_for_action("Toggle library", &ToggleLibrary, CONTEXT)
					})
					.when(left_panel == LeftPanel::Playlists, |b| {
						b.tooltip_for_action("Toggle playlists", &TogglePlaylists, CONTEXT)
					})
					.on_click(cx.listener(move |this, _, window, cx| {
						// A click down here leaves the keyboard where it was (see above).
						this.toggle_left_panel(left_panel, false, window, cx)
					})),
			)
			// Narrow portrait windows skip the stream format (it is in the now-playing strip),
			// but always keep the green/orange signal-path indicator.
			// Technical text in the monospace font, like the time.
			.when(!portrait, |d| {
				d.child(
					div()
						.font_family(theme.mono_font_family.clone())
						.child(format_text),
				)
			})
			.when_some(output, |d, (text, color)| {
				// Cloning an `Entity` copies a handle to the state, not the state itself.
				let state = self.state.clone();
				d.child(
					div()
						.id("status-signal-path")
						.font_family(theme.mono_font_family.clone())
						.min_w_0()
						.truncate()
						.text_color(color)
						.child(text)
						// Hover for every audio detail (codec, rates, device, buffer, ...).
						.tooltip(move |window, cx| signal_path_tooltip(&state, window, cx)),
				)
			})
			.when(s.underruns > 0, |d| {
				d.child(
					div()
						.text_color(theme.warning)
						.child(format!("underruns: {}", s.underruns)),
				)
			})
			.child(div().flex_1())
			.when_some(s.errors.last().cloned(), |d, e| {
				// The bar has room for one line; hovering shows the whole message.
				let line = format::first_line(&e).to_string();
				let full = SharedString::from(e);
				d.child(
					div()
						.id("last-error")
						.text_color(theme.danger)
						.max_w(rems_from_px(420.))
						.truncate()
						.cursor_pointer()
						.child(line)
						.tooltip(move |window, cx| Tooltip::text(full.clone()).build(window, cx))
						.on_click(cx.listener(|this, _, _, cx| {
							update_state(&this.state, cx, |s| s.errors.clear())
						})),
				)
			})
			.when_some(playlist_info, |d, t| d.child(t))
			.child(output_button)
			.when(exclusive_output_supported(), |d| {
				// Wrapped so Settings' "Show me" can find it and draw a ring around it.
				d.child(
					h_flex()
						.relative()
						.when_some(output_dot, |d, color| {
							d.child(
								div()
									.font_family(theme.mono_font_family.clone())
									.text_color(color)
									.child("●"),
							)
						})
						.child(
							Button::new("toggle-exclusive")
								.label(match &s.exclusive {
									// The card's id where it is short (Linux: `USB`), its name
									// on macOS and Windows, where the id is a long internal
									// string.
									Some(x)
										if cfg!(any(
											target_os = "macos",
											target_os = "windows"
										)) =>
									{
										format!("Exclusive: {}", x.card)
									}
									Some(_) => format!(
										"Exclusive: {}",
										s.settings.exclusive_card.clone().unwrap_or_default()
									),
									None => "Shared output".to_string(),
								})
								.ghost()
								.xsmall()
								.label_color(output_label_color)
								.tooltip("Toggle exclusive (bit-perfect) output")
								.on_click(cx.listener(|this, _, window, cx| {
									this.toggle_exclusive(&ToggleExclusive, window, cx)
								})),
						)
						.child(spotlight_anchor(OUTPUT_MODE_TARGET)),
				)
			})
			.child(
				Button::new("toggle-now-playing")
					.icon(if right_visible {
						IconName::PanelRightClose
					} else {
						IconName::PanelRightOpen
					})
					.ghost()
					.xsmall()
					.tooltip_for_action("Toggle now playing", &ToggleNowPlaying, CONTEXT)
					.on_click(cx.listener(|this, _, window, cx| {
						this.toggle_now_playing(&ToggleNowPlaying, window, cx)
					})),
			)
	}

	/// The status bar's button for choosing the output device, with its menu above it while open.
	fn render_output_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
		div()
			.relative()
			.child(
				Button::new("choose-output-device")
					.icon(IconName::Speaker)
					.ghost()
					.xsmall()
					.selected(self.output_menu.is_some())
					.tooltip("Choose output device")
					// On press, not on click: pressing also counts as a click outside the open
					// menu, which has closed it by the time the button is released. A click
					// would then always find it closed and open it again.
					.on_mouse_down(
						MouseButton::Left,
						cx.listener(|this, _, window, cx| this.toggle_output_menu(window, cx)),
					),
			)
			.when_some(self.output_menu.as_ref(), |d, (menu, _)| {
				d.child(
					div().absolute().top_0().right_0().child(deferred(
						anchored()
							.anchor(Anchor::BottomRight)
							.snap_to_window_with_margin(px(8.))
							.child(div().occlude().mb_1().child(menu.clone())),
					)),
				)
			})
	}

	/// The playlist, which also accepts files dragged in from Dolphin (or any file manager).
	fn render_playlist_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
		div()
			.id("playlist-drop")
			.flex_1()
			.min_w_0()
			.min_h_0()
			.size_full()
			.drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
			.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
				this.add_paths(paths.paths(), window, cx)
			}))
			// Cached: redrawn only when the playlist view itself is notified, not on every
			// position tick that redraws the seek bar.
			.child(
				AnyView::from(self.playlist.clone()).cached(StyleRefinement::default().size_full()),
			)
	}

	/// What the left dock (or the portrait strip) shows: the library or the playlists panel.
	fn render_left_panel(&self, cx: &mut Context<Self>) -> AnyElement {
		match self.state.read(cx).settings.left_panel {
			LeftPanel::Library => self.render_library_drop(cx).into_any_element(),
			LeftPanel::Playlists => cached_playlists(&self.playlists).into_any_element(),
		}
	}

	/// The library panel, which also accepts folders dragged in from Dolphin (or any file
	/// manager) and adds them as music folders.
	fn render_library_drop(&self, cx: &mut Context<Self>) -> impl IntoElement {
		v_flex()
			.id("library-drop")
			.flex_1()
			.min_h_0()
			.w_full()
			.drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
			.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
				this.add_library_folders(paths.paths(), window, cx)
			}))
			.child(cached_library(&self.library))
	}

	/// The visualizer band under the toolbar, full width in every layout, if it is turned on.
	/// Cached: it redraws itself each frame while music plays, not whenever the workspace does.
	/// Its bottom edge can be dragged to change its height.
	fn render_visualizer(
		&self,
		window: &Window,
		cx: &mut Context<Self>,
	) -> Option<impl IntoElement> {
		let settings = &self.state.read(cx).settings;
		if !settings.visualizer {
			return None;
		}
		let height = layout::visualizer_height(
			self.layout,
			settings.visualizer_height,
			f32::from(window.bounds().size.height),
		);
		// The pointer hides after sitting still here, and comes back when it moves.
		if self.cursor_hidden {
			crate::pointer::hide_until_moved(cx);
		}
		let theme = cx.theme();
		Some(
			div()
				.id("visualizer")
				.relative()
				.w_full()
				.h(px(height))
				.flex_shrink_0()
				.overflow_hidden()
				.border_b_1()
				.border_color(theme.sidebar_border)
				// Listened for here so the event carries this band's position (see
				// `resize_visualizer`).
				.on_drag_move(cx.listener(Self::resize_visualizer))
				// Clicking here must not move keyboard focus off the playlist or library (which
				// would hide their accent line and replay its flash when focus returns).
				.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
				.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
					this.pointer_moved_over_visualizer(event.position, cx);
				}))
				.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
					if !*hovered {
						this.show_pointer(cx);
					}
				}))
				// Only while the pointer is visible: GPUI drops an open tooltip once the
				// element stops asking for one, so it goes away with the pointer.
				.when(!self.cursor_hidden, |d| {
					d.tooltip(|window, cx| {
						Tooltip::text("Double-click to show the visualizer full screen")
							.build(window, cx)
					})
				})
				// Double-click: show the visualizer full screen.
				.on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
					if event.click_count() == 2 {
						this.enter_full_visualizer(window, cx);
					}
				}))
				.child(
					AnyView::from(self.visualizer.clone())
						.cached(StyleRefinement::default().size_full()),
				)
				.child(height_resize_handle(
					"resize-visualizer",
					false,
					VisualizerResize,
					cx,
				)),
		)
	}

	/// The full-screen visualizer: the visualizer alone, filling the window, and the
	/// now-playing card over it. A double-click goes back to the normal window.
	fn render_full_visualizer(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
		if self.cursor_hidden {
			crate::pointer::hide_until_moved(cx);
		}
		div()
			.id("full-visualizer")
			.track_focus(&self.full_visualizer_focus)
			.key_context(FULL_VISUALIZER)
			.relative()
			.size_full()
			.overflow_hidden()
			.on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
				if event.click_count() == 2 {
					this.leave_full_visualizer(window, cx);
				}
			}))
			// Moving the mouse brings the now-playing card back.
			.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
				this.cursor_moved(event.position, cx)
			}))
			.child(
				AnyView::from(self.visualizer.clone())
					.cached(StyleRefinement::default().size_full()),
			)
			.children(self.render_card(window, cx))
	}

	/// The mouse moved over the full-screen visualizer: bring the card back (see
	/// [`CardClock::wake`]). Ignores a "move" to where the mouse already was.
	fn cursor_moved(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
		if !self.pointer_moved_over_visualizer(position, cx) {
			return;
		}
		let stays = self.state.read(cx).settings.keep_full_screen_info;
		self.card.wake(Instant::now(), stays);
		cx.notify();
	}

	/// The mouse moved over a visualizer (the band or full screen): show the pointer and start
	/// the countdown to hiding it again. Returns false, doing nothing, for a "move" to where
	/// the mouse already was.
	fn pointer_moved_over_visualizer(
		&mut self,
		position: Point<Pixels>,
		cx: &mut Context<Self>,
	) -> bool {
		if self.last_cursor.replace(position) == Some(position) {
			return false;
		}
		// Redraw only if the pointer was hidden, so ordinary moves cost nothing.
		if std::mem::take(&mut self.cursor_hidden) {
			cx.notify();
		}
		self.start_pointer_countdown(cx);
		true
	}

	/// Hide the pointer once it has sat still for `CURSOR_HIDE_AFTER`.
	fn start_pointer_countdown(&mut self, cx: &mut Context<Self>) {
		self.cursor_timer = Some(cx.spawn(async move |this, cx| {
			cx.background_executor()
				.timer(full_visualizer::CURSOR_HIDE_AFTER)
				.await;
			let _ = this.update(cx, |this, cx| {
				this.cursor_hidden = true;
				cx.notify();
			});
		}));
	}

	/// Show the pointer again and cancel any countdown (the mouse left the visualizer, or
	/// full screen ended).
	fn show_pointer(&mut self, cx: &mut Context<Self>) {
		self.cursor_timer = None;
		self.last_cursor = None;
		if std::mem::take(&mut self.cursor_hidden) {
			cx.notify();
		}
	}

	/// The full-screen visualizer's now-playing card, or nothing when no track is playing or
	/// the card has faded away. While it is fading or showing, asks for the next frame so the
	/// fade keeps moving. With "Keep track info on screen" on, it never fades away.
	fn render_card(&self, window: &Window, cx: &App) -> Option<impl IntoElement> {
		let s = self.state.read(cx);
		let stays = s.settings.keep_full_screen_info;
		let now = Instant::now();
		if self.card.is_running(now, stays) {
			window.request_animation_frame();
		}
		let opacity = self.card.opacity(now, stays);
		if opacity <= 0.0 {
			return None;
		}
		let path = &s.now.as_ref()?.info.path;
		let labels = s.now_labels()?;
		// The year comes from the library (read during the scan), so drawing never touches the
		// disk. A file outside the library just has no year.
		let year = s.track(path).and_then(|t| t.year);
		let box_pixels = full_visualizer::COVER_SIDE * window.scale_factor();
		let cover = self.now_playing.read(cx).cover_image(path, box_pixels);
		let details = CardDetails {
			title: labels.title.unwrap_or_default(),
			artist: labels.artist,
			album: labels.album,
			year,
			cover,
			playing: s.transport == Transport::Playing,
			elapsed: format::time(s.position),
			total: format::total_time(s.duration),
		};
		// The card may cover at most part of the screen's width; longer lines slide.
		let width = f32::from(window.bounds().size.width);
		let layout = current_layout(window);
		let max_width = px(full_visualizer::card_max_width(width, layout));
		let corner = s.settings.full_screen_info_corner;
		let slide_from = self.card.slide_started(now);
		Some(full_visualizer::card(
			details, opacity, max_width, corner, slide_from, cx,
		))
	}

	/// The miniplayer: the cover filling the window, the track's details over its top and the
	/// seek bar and transport buttons over its bottom. Dragging the cover moves the window, and
	/// double-clicking it goes back to the normal one.
	fn render_mini_player(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
		let now = Instant::now();
		let playing = self.state.read(cx).transport == Transport::Playing;
		let attention = Attention {
			playing,
			// macOS can't tell GPUI that the mouse left the window, so there the overlays
			// go once the mouse has been still for a moment.
			mouse_over: cfg!(target_os = "macos") || window.is_window_hovered(),
			mouse_still: self.cursor_hidden,
			seeking: self.seek_preview.is_some(),
		};
		let shown = attention.shows_overlays();
		if !shown {
			crate::pointer::hide_until_moved(cx);
		}
		self.mini_fade.set(shown, now);
		if self.mini_fade.is_running(now) {
			window.request_animation_frame();
		}
		let opacity = self.mini_fade.opacity(now);

		let theme = cx.theme();
		let (background, muted) = (theme.muted, theme.muted_foreground);
		let box_pixels = f32::from(window.bounds().size.width) * window.scale_factor();
		let cover = self.state.read(cx).now.as_ref().and_then(|n| {
			self.now_playing
				.read(cx)
				.cover_image(&n.info.path, box_pixels)
		});
		div()
			.id("mini-player")
			.track_focus(&self.mini_focus)
			.key_context(MINI_PLAYER)
			.relative()
			.size_full()
			.overflow_hidden()
			.flex()
			.items_center()
			.justify_center()
			.bg(background)
			// Windows moves the window itself when this part of it is dragged.
			.when(cfg!(target_os = "windows"), |d| {
				d.window_control_area(WindowControlArea::Drag)
			})
			.on_mouse_down(
				MouseButton::Left,
				cx.listener(|this, event: &MouseDownEvent, window, cx| {
					// On the press, not the click: if the mouse slips a little, the desktop
					// starts moving the window and the click never arrives.
					if event.click_count == 2 {
						this.mini_press = false;
						// Or Windows would maximize the window as well.
						cx.stop_propagation();
						this.leave_mini_player(window, cx);
					} else {
						this.mini_press = true;
					}
				}),
			)
			.on_mouse_up(
				MouseButton::Left,
				cx.listener(|this, _, _, _| this.mini_press = false),
			)
			.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
				this.pointer_moved_over_visualizer(event.position, cx);
				let held = event.pressed_button == Some(MouseButton::Left);
				// The desktop takes over from here, so the press is used up.
				if std::mem::take(&mut this.mini_press) && held {
					window.start_window_move();
				}
			}))
			.map(|d| match cover {
				Some(image) => d.child(
					img(ImageSource::Render(image))
						.size_full()
						.object_fit(ObjectFit::Cover),
				),
				None => d.child(div().text_2xl().text_color(muted).child(IconName::Music)),
			})
			.when(opacity > 0.0, |d| {
				d.child(self.render_mini_details(now, cx).opacity(opacity))
					.child(self.render_mini_controls(cx).opacity(opacity))
			})
	}

	/// The miniplayer's top overlay: title, artist and album, and the button that goes back to
	/// the normal window.
	fn render_mini_details(&self, now: Instant, cx: &mut Context<Self>) -> gpui::Div {
		let theme = cx.theme().clone();
		let fonts = ScriptFonts::current(cx);
		let s = self.state.read(cx);
		let playing = s.transport == Transport::Playing;
		let labels = s.now_labels();
		let year = s
			.now
			.as_ref()
			.and_then(|n| s.track(&n.info.path))
			.and_then(|t| t.year);
		// Lines too long for the window slide, starting over with each track.
		let slide_from = self.card.slide_started(now);
		let details = v_flex().flex_1().min_w_0().gap_0p5();
		let details = match labels {
			None => details.child(
				div()
					.text_color(theme.muted_foreground)
					.child("Nothing playing"),
			),
			Some(labels) => details
				.child(glow(
					full_visualizer::card_line(
						"mini-title",
						|| div().text_lg().font_weight(FontWeight::SEMIBOLD),
						labels.title.unwrap_or_default(),
						slide_from,
						&fonts,
					),
					"mini-title-glow",
					playing,
					theme.primary,
					theme.foreground,
				))
				.when_some(labels.artist, |d, artist| {
					d.child(full_visualizer::card_line(
						"mini-artist",
						|| div().text_color(theme.foreground),
						artist,
						slide_from,
						&fonts,
					))
				})
				.when_some(
					full_visualizer::album_line(labels.album.as_deref(), year),
					|d, line| {
						d.child(full_visualizer::card_line(
							"mini-album",
							|| div().text_sm().text_color(theme.foreground),
							line,
							slide_from,
							&fonts,
						))
					},
				),
		};
		h_flex()
			.absolute()
			.top_0()
			.left_0()
			.w_full()
			.items_start()
			.gap_2()
			.px_3()
			.pb_10()
			// macOS draws its window buttons in this corner; the text goes below them.
			.pt(px(if cfg!(target_os = "macos") { 34. } else { 12. }))
			.bg(mini_player::shade(theme.background, true))
			.child(details)
			.child(
				Button::new("leave-mini-player")
					// The press is the button's, not the start of moving the window.
					.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
					.icon(IconName::Maximize2)
					.ghost()
					.small()
					.tooltip_for_action("Leave the miniplayer", &ToggleMiniPlayer, CONTEXT)
					.on_click(
						cx.listener(|this, _, window, cx| this.leave_mini_player(window, cx)),
					),
			)
	}

	/// The miniplayer's bottom overlay: the seek bar with the transport buttons under it.
	fn render_mini_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
		v_flex()
			.absolute()
			.bottom_0()
			.left_0()
			.w_full()
			.items_center()
			.pt_10()
			.pb_2()
			.bg(mini_player::shade(cx.theme().background, false))
			// Cut out of the part Windows moves the window by, where it doesn't report drags, so
			// the seek bar could not be dragged. Moves then no longer reach the cover behind.
			.when(cfg!(target_os = "windows"), |d| {
				d.occlude()
					.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
						this.pointer_moved_over_visualizer(event.position, cx);
					}))
			})
			// A press on the controls is theirs: it must not start moving the window.
			.on_mouse_down(MouseButton::Left, |_, window, cx| {
				window.prevent_default();
				cx.stop_propagation();
			})
			// The times in the full text color: the muted one is hard to read over a cover.
			.child(
				self.render_seek_row(cx)
					.w_full()
					.text_color(cx.theme().foreground),
			)
			.child(self.render_transport(cx))
	}

	/// Standard and ultrawide windows: library | playlist | now playing, side by side.
	fn render_side_docks(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let (left, right) = (s.settings.left_dock, s.settings.right_dock);
		// A dock saved wide on an ultrawide screen is shown narrower here if it would not fit;
		// the saved width is kept for when the window is wide again.
		let max = layout::dock_max(self.layout, f32::from(window.bounds().size.width));
		let left_width = left.width.clamp(layout::DOCK_MIN, max);
		let right_width = right.width.clamp(layout::DOCK_MIN, max);

		let cover = layout::cover_size(right_width);
		self.now_playing.update(cx, |panel, cx| {
			panel.set_shape(PanelShape::Column { cover }, cx)
		});

		h_flex()
			.flex_1()
			.min_h_0()
			.overflow_hidden()
			.when(left.visible, |d| {
				d.child(
					dock_frame(cx)
						.h_full()
						.w(px(left_width))
						.border_r_1()
						.border_color(theme.sidebar_border)
						.child(self.render_left_panel(cx)),
				)
				.child(resize_handle(DockSide::Left, cx))
			})
			.child(self.render_playlist_area(cx))
			.when(right.visible, |d| {
				d.child(resize_handle(DockSide::Right, cx)).child(
					dock("NOW PLAYING", cx)
						.h_full()
						.w(px(right_width))
						.border_l_1()
						.border_color(theme.sidebar_border)
						// Same as the strip: a click here keeps focus where it was.
						.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
						.child(cached_now_playing(&self.now_playing)),
				)
			})
			.into_any_element()
	}

	/// The now-playing strip for portrait windows. It always sits at the bottom, just above
	/// the seek bar, with its top edge (facing the playlist) draggable to change its height.
	fn render_now_playing_strip(&self, height: f32, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let strip = div()
			.relative()
			.w_full()
			.h(px(height))
			.flex_shrink_0()
			.overflow_hidden()
			.bg(theme.sidebar)
			.border_t_1()
			.border_color(theme.sidebar_border);
		strip
			// Listened for here so the event carries this strip's position (see
			// `resize_strip`).
			.on_drag_move(cx.listener(Self::resize_strip))
			// Clicking here must not move keyboard focus off the playlist or library (which
			// would hide their accent line and replay its flash when focus returns).
			.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
			.child(cached_now_playing(&self.now_playing))
			.child(height_resize_handle(
				"resize-now-playing-strip",
				true,
				StripResize,
				cx,
			))
	}

	/// Portrait windows: the playlist, with the library (if opened) below it, stacked top to
	/// bottom so the playlist keeps the full width. The now-playing strip always goes below them (just above the seek bar).
	fn render_stacked(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let settings = &self.state.read(cx).settings;
		let show_now_playing = settings.right_dock.visible;
		let window_height = f32::from(window.bounds().size.height);
		let strip_height =
			layout::portrait_strip_height(settings.now_playing_strip_height, window_height);
		let library_height =
			layout::portrait_library_height(settings.portrait_library_height, window_height);

		let cover = layout::strip_cover_size(strip_height);
		self.now_playing.update(cx, |panel, cx| {
			panel.set_shape(PanelShape::Strip { cover }, cx)
		});

		v_flex()
			.flex_1()
			.min_h_0()
			.overflow_hidden()
			.child(self.render_playlist_area(cx))
			.when(self.portrait_library_open, |d| {
				d.child(
					dock_frame(cx)
						.relative()
						.w_full()
						.h(px(library_height))
						.border_t_1()
						.border_color(theme.sidebar_border)
						// Listened for here so the event carries this strip's position (see
						// `resize_portrait_library`).
						.on_drag_move(cx.listener(Self::resize_portrait_library))
						.child(self.render_left_panel(cx))
						.child(height_resize_handle(
							"resize-portrait-library",
							true,
							LibraryResize,
							cx,
						)),
				)
			})
			.when(show_now_playing, |d| {
				d.child(self.render_now_playing_strip(strip_height, cx))
			})
			.into_any_element()
	}

	// ----- Actions -----

	/// A dock's resize handle is being dragged: follow the mouse.
	fn resize_dock(
		&mut self,
		event: &DragMoveEvent<DockSide>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let x = f32::from(event.event.position.x);
		let window_width = f32::from(window.bounds().size.width);
		let side = *event.drag(cx);
		let max = layout::dock_max(self.layout, window_width);
		update_state(&self.state, cx, |s| match side {
			DockSide::Left => s.settings.left_dock.width = x.clamp(layout::DOCK_MIN, max),
			DockSide::Right => {
				s.settings.right_dock.width = (window_width - x).clamp(layout::DOCK_MIN, max)
			}
		});
	}

	/// The visualizer's bottom edge is being dragged: make the band reach the mouse. The event's
	/// `bounds` are the band's own, so its top edge is `bounds.origin.y`.
	fn resize_visualizer(
		&mut self,
		event: &DragMoveEvent<VisualizerResize>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let wanted = f32::from(event.event.position.y - event.bounds.origin.y);
		let window_height = f32::from(window.bounds().size.height);
		let height = layout::visualizer_height(self.layout, Some(wanted), window_height);
		update_state(&self.state, cx, |s| {
			s.settings.visualizer_height = Some(height)
		});
	}

	/// The portrait now-playing strip's edge is being dragged: make the strip reach the mouse.
	/// The strip is at the bottom, so its top edge moves. The event's `bounds` are the strip's own.
	fn resize_strip(
		&mut self,
		event: &DragMoveEvent<StripResize>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let wanted = f32::from(event.bounds.bottom() - event.event.position.y);
		let window_height = f32::from(window.bounds().size.height);
		let height = layout::portrait_strip_height(Some(wanted), window_height);
		update_state(&self.state, cx, |s| {
			s.settings.now_playing_strip_height = Some(height)
		});
	}

	/// The portrait library strip's top edge is being dragged: make the strip reach the mouse.
	/// The event's `bounds` are the strip's own, so its bottom edge is `bounds.bottom()`.
	fn resize_portrait_library(
		&mut self,
		event: &DragMoveEvent<LibraryResize>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let wanted = f32::from(event.bounds.bottom() - event.event.position.y);
		let window_height = f32::from(window.bounds().size.height);
		let height = layout::portrait_library_height(Some(wanted), window_height);
		update_state(&self.state, cx, |s| {
			s.settings.portrait_library_height = Some(height)
		});
	}

	fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| {
			let next = s.settings.repeat.next();
			s.update_settings(|settings| settings.repeat = next);
		});
	}

	/// Ask for files/folders with the desktop's file picker and add them to the playlist.
	fn open_files(&mut self, _: &OpenFiles, window: &mut Window, cx: &mut Context<Self>) {
		let picked = cx.prompt_for_paths(PathPromptOptions {
			files: true,
			directories: true,
			multiple: true,
			prompt: Some("Add to playlist".into()),
		});
		// The picker runs asynchronously; this task waits for the answer without blocking the UI.
		cx.spawn_in(window, async move |this, cx| {
			let Ok(Ok(Some(paths))) = picked.await else {
				return;
			};
			let _ = this.update_in(cx, |this, window, cx| this.add_paths(&paths, window, cx));
		})
		.detach();
	}

	/// Playlist ▸ Remove Duplicates: take out every extra copy of a file in the current playlist
	/// and say how many went (Undo brings them back).
	fn remove_duplicates(
		&mut self,
		_: &RemoveDuplicates,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let active = self.state.read(cx).session.active;
		let Some(name) = self
			.state
			.read(cx)
			.session
			.playlists
			.get(active)
			.map(|p| p.name.clone())
		else {
			return;
		};
		let removed = update_state(&self.state, cx, |s| s.remove_duplicates(active));
		let note = duplicates_removed_message(removed, &name);
		window.push_notification(Notification::info(note), cx);
	}

	/// Save the current playlist as a file for other players. The Save dialog suggests
	/// `<name>.m3u8`; the extension typed decides the format (see [`export::export_target`]).
	fn export_playlist(&mut self, _: &ExportPlaylist, window: &mut Window, cx: &mut Context<Self>) {
		let state = self.state.read(cx);
		let Some(playlist) = state.session.playlists.get(state.session.active) else {
			window.push_notification(Notification::warning("No playlist to export"), cx);
			return;
		};
		if playlist.tracks.is_empty() {
			let note = format!("\u{201c}{}\u{201d} has no tracks to export", playlist.name);
			window.push_notification(Notification::warning(note), cx);
			return;
		}
		// A copy of the playlist as it is now: the Save dialog stays open while the user picks
		// a name, and tabs may change meanwhile, so we can't look it up again afterwards.
		let playlist = playlist.clone();
		let folder = dirs::audio_dir()
			.or_else(dirs::home_dir)
			.unwrap_or_else(|| PathBuf::from("/"));
		let suggested = export::suggested_file_name(&playlist.name);
		let picked = cx.prompt_for_new_path(&folder, Some(&suggested));
		cx.spawn_in(window, async move |this, cx| {
			let Ok(Ok(Some(path))) = picked.await else {
				return;
			};
			let _ = this.update_in(cx, |this, window, cx| {
				this.save_playlist_as(&playlist, &path, window, cx)
			});
		})
		.detach();
	}

	/// Save every open playlist tab as `<name>.m3u8` in a folder the user picks. Only the tabs
	/// are exported (the library panel isn't a tab); empty ones are skipped, and existing files
	/// are never replaced (see [`export::unique_file_names`]).
	fn export_all_playlists(
		&mut self,
		_: &ExportAllPlaylists,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if self.state.read(cx).session.playlists.is_empty() {
			window.push_notification(Notification::warning("No playlists to export"), cx);
			return;
		}
		let picked = cx.prompt_for_paths(PathPromptOptions {
			files: false,
			directories: true,
			multiple: false,
			prompt: Some("Export playlists here".into()),
		});
		cx.spawn_in(window, async move |this, cx| {
			let Ok(Ok(Some(paths))) = picked.await else {
				return;
			};
			let Some(folder) = paths.into_iter().next() else {
				return;
			};
			let _ = this.update_in(cx, |this, window, cx| {
				this.save_all_playlists_in(folder, window, cx)
			});
		})
		.detach();
	}

	/// Write every non-empty tab to `folder` as M3U8, saying how it went.
	fn save_all_playlists_in(
		&mut self,
		folder: PathBuf,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		// The tabs as they are now, rendered here because the library details live in the UI
		// state; only the disk work happens in the background.
		let state = self.state.read(cx);
		let mut names = Vec::new();
		let mut texts = Vec::new();
		let mut empty = 0;
		for playlist in &state.session.playlists {
			if playlist.tracks.is_empty() {
				empty += 1;
				continue;
			}
			names.push(export::suggested_file_name(&playlist.name));
			texts.push(export::render_playlist(
				playlist,
				export::ExportFormat::M3u,
				&folder,
				|p| state.track(p),
			));
		}
		if texts.is_empty() {
			window.push_notification(Notification::warning("Every playlist is empty"), cx);
			return;
		}
		let busy = window.push_notification(
			Notification::busy(format!("Exporting {} playlists\u{2026}", texts.len())),
			cx,
		);
		let write = cx.background_executor().spawn({
			let folder = folder.clone();
			async move {
				let files = export::unique_file_names(&names, |n| folder.join(n).exists());
				let mut failed = 0;
				for (file, text) in files.iter().zip(&texts) {
					if let Err(err) = export::write_playlist_file(&folder.join(file), text) {
						log::warn!("exporting playlist: {err}");
						failed += 1;
					}
				}
				(files.len() - failed, failed)
			}
		});
		cx.spawn_in(window, async move |_, cx| {
			let (written, failed) = write.await;
			let _ = cx.update(|window, cx| {
				let note = export_all_note(written, failed, empty, &folder);
				window.replace_notification(busy, note, cx);
			});
		})
		.detach();
	}

	/// Write `playlist` to the file `picked` in the Save dialog, saying how it went.
	fn save_playlist_as(
		&mut self,
		playlist: &audious_library::Playlist,
		picked: &std::path::Path,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let (target, format) = export::export_target(picked);
		// The Save dialog only asked about replacing `picked`, so never replace a different
		// file because `.m3u8` was added to the name.
		let added_extension = target != picked;
		let dir = target.parent().unwrap_or(std::path::Path::new("/"));
		let state = self.state.read(cx);
		let text = export::render_playlist(playlist, format, dir, |p| state.track(p));
		let tracks = playlist.tracks.len();
		let name = playlist.name.clone();
		let busy = window.push_notification(
			Notification::busy(format!("Exporting \u{201c}{name}\u{201d}\u{2026}")),
			cx,
		);
		// Writing reads and writes the disk (maybe a slow network share): off the UI thread.
		let write = cx.background_executor().spawn({
			let target = target.clone();
			async move {
				if added_extension && target.exists() {
					return Err(format!(
						"{} already exists; type a name ending in .m3u8 to replace it",
						target.display()
					));
				}
				export::write_playlist_file(&target, &text).map_err(|e| e.to_string())
			}
		});
		cx.spawn_in(window, async move |_, cx| {
			let result = write.await;
			let _ = cx.update(|window, cx| {
				let note = match result {
					Ok(()) => Notification::success(export_note(&name, format, tracks, &target)),
					Err(err) => Notification::error(format!("Couldn't export playlist: {err}")),
				};
				window.replace_notification(busy, note, cx);
			});
		})
		.detach();
	}

	/// Ask for playlist files written by other players and open each as a new playlist tab.
	fn import_playlist(&mut self, _: &ImportPlaylist, window: &mut Window, cx: &mut Context<Self>) {
		let picked = cx.prompt_for_paths(PathPromptOptions {
			files: true,
			directories: false,
			multiple: true,
			prompt: Some("Import playlist".into()),
		});
		cx.spawn_in(window, async move |this, cx| {
			let Ok(Ok(Some(paths))) = picked.await else {
				return;
			};
			let _ = this.update_in(cx, |this, window, cx| {
				this.import_playlists(paths, window, cx)
			});
		})
		.detach();
	}

	/// Import from Audacious: its saved playlists become new tabs in Audacious's order, and its
	/// library folder (see [`import::audacious_library_folder`]) becomes a music folder.
	/// Audacious's "Library" playlist is skipped: it's a copy of that folder, which the library
	/// panel shows. Playlists already open with the same name and tracks (say, from importing
	/// before) and empty ones are left out. One notification sums it up.
	fn import_from_audacious(
		&mut self,
		_: &ImportFromAudacious,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let Some(dir) = audious_library::paths::audacious_playlists_dir() else {
			window.push_notification(Notification::warning("No Audacious playlists found"), cx);
			return;
		};
		let library = self.state.read(cx).library.clone();
		// Stays on screen until the result replaces it, so it's clear the import is running.
		let busy = window.push_notification(
			Notification::busy("Importing Audacious playlists and library\u{2026}"),
			cx,
		);
		let read = cx.background_executor().spawn(async move {
			let files = import::audacious_playlist_files(&dir)?;
			// The folder and whether it's still there (`is_dir` reads the disk).
			let folder = import::audacious_library_folder(&dir).map(|f| {
				let exists = f.is_dir();
				(f, exists)
			});
			Ok::<_, audious_library::Error>((read_playlists(&files, &library), folder))
		});
		cx.spawn_in(window, async move |this, cx| {
			let results = read.await;
			let _ = this.update_in(cx, |this, window, cx| {
				let (results, folder) = match results {
					Ok(read) => read,
					Err(err) => {
						let note = format!("Couldn't read Audacious's playlists: {err}");
						window.replace_notification(busy, Notification::error(note), cx);
						return;
					}
				};
				let mut summary = BulkImport::default();
				for result in results {
					let imported = match result {
						Ok(imported) => imported,
						Err(err) => {
							log::warn!("Audacious playlist: {err}");
							summary.failed += 1;
							continue;
						}
					};
					if imported.playlist.name == import::AUDACIOUS_LIBRARY_PLAYLIST {
						summary.library_playlist_skipped = true;
						continue;
					}
					if imported.playlist.tracks.is_empty() {
						continue;
					}
					let already_open = this.state.read(cx).session.playlists.iter().any(|p| {
						p.name == imported.playlist.name && p.tracks == imported.playlist.tracks
					});
					if already_open {
						summary.already_open += 1;
						continue;
					}
					summary.add(&imported);
					// Moved, not copied: `imported` isn't needed after this.
					let ImportedPlaylist { playlist, .. } = imported;
					update_state(&this.state, cx, |s| {
						s.new_playlist(playlist.name, playlist.tracks)
					});
				}
				summary.library = this.import_audacious_library(folder, cx);
				window.replace_notification(busy, audacious_import_note(&summary), cx);
			});
		})
		.detach();
	}

	/// Add Audacious's library `folder` (with whether it exists) to the music folders, unless
	/// one of them already covers it.
	fn import_audacious_library(
		&mut self,
		folder: Option<(PathBuf, bool)>,
		cx: &mut Context<Self>,
	) -> LibraryImport {
		let Some((folder, exists)) = folder else {
			return LibraryImport::NotSet;
		};
		if !exists {
			return LibraryImport::FolderMissing(folder);
		}
		let roots = &self.state.read(cx).settings.music_roots;
		if roots.iter().any(|root| folder.starts_with(root)) {
			return LibraryImport::AlreadyImported;
		}
		settings_dialog::add_music_folders(&self.state, vec![folder], cx);
		LibraryImport::Added
	}

	/// Read playlist `files` (see [`import::read_playlist_file`]), find tracks that have moved
	/// in the music library, and add each playlist as a new tab, saying what happened.
	fn import_playlists(
		&mut self,
		files: Vec<PathBuf>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		// Cloning the `Arc` only copies a pointer: the background thread shares the library
		// index with the UI instead of copying every track.
		let library = self.state.read(cx).library.clone();
		// Stays on screen until the first result replaces it, so it's clear the import is running.
		let busy = window.push_notification(Notification::busy(importing_message(&files)), cx);
		// Reading the files and checking which tracks exist touches the disk (maybe a slow
		// network share), so do it on a background thread.
		let read = cx
			.background_executor()
			.spawn(async move { read_playlists(&files, &library) });
		cx.spawn_in(window, async move |this, cx| {
			let results = read.await;
			let _ = this.update_in(cx, |this, window, cx| {
				// The first result takes the busy notification's place; any others follow it.
				let mut busy = busy;
				for result in results {
					let note = match result {
						Ok(imported) => {
							let note = import_note(&imported);
							if !imported.playlist.tracks.is_empty() {
								let ImportedPlaylist { playlist, .. } = imported;
								update_state(&this.state, cx, |s| {
									s.new_playlist(playlist.name, playlist.tracks)
								});
							}
							note
						}
						Err(err) => Notification::error(format!("Couldn't import playlist: {err}")),
					};
					window.replace_notification(busy.take(), note, cx);
				}
			});
		})
		.detach();
	}

	/// Add folders dropped on the library panel to the music library. Loose files are skipped
	/// with a warning: only folders can be library sources.
	fn add_library_folders(
		&mut self,
		paths: &[PathBuf],
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		// Checking which paths are folders reads the disk (maybe a slow network share), so do
		// it on a background thread.
		let paths = paths.to_vec();
		let sort = cx
			.background_executor()
			.spawn(async move { split_folders(paths) });
		cx.spawn_in(window, async move |this, cx| {
			let (folders, files) = sort.await;
			let _ = this.update_in(cx, |this, window, cx| {
				let dropped = folders.len();
				let added = if dropped > 0 {
					settings_dialog::add_music_folders(&this.state, folders, cx)
				} else {
					0
				};
				let note = library_drop_note(added, dropped - added, files);
				window.push_notification(note, cx);
			});
		})
		.detach();
	}

	/// Add files or folders (from the picker or a drop) to the current playlist.
	fn add_paths(
		&mut self,
		paths: &[std::path::PathBuf],
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		// Playlist files from other players open as tabs of their own.
		let (playlists, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths
			.iter()
			.cloned()
			.partition(|p| import::is_playlist_file(p));
		if !playlists.is_empty() {
			self.import_playlists(playlists, window, cx);
			if paths.is_empty() {
				return;
			}
		}
		// Searching folders for audio files reads the disk (maybe a slow network share), so do
		// it on a background thread and add the tracks when it's done.
		let collect = cx
			.background_executor()
			.spawn(async move { audious_library::collect_audio_files(&paths) });
		cx.spawn_in(window, async move |this, cx| {
			let files = collect.await;
			let _ = this.update_in(cx, |this, window, cx| {
				let added = this.state.update(cx, |s, cx| {
					let n = s.add_collected(files);
					cx.notify();
					n
				});
				let note = match added {
					0 => Notification::warning("No playable audio files found"),
					1 => Notification::info("Added 1 track"),
					n => Notification::info(format!("Added {n} tracks")),
				};
				window.push_notification(note, cx);
			});
		})
		.detach();
	}

	/// Switch between shared and exclusive output. The first time, ask which card.
	fn toggle_exclusive(
		&mut self,
		_: &ToggleExclusive,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if self.state.read(cx).settings.exclusive_card.is_none() {
			self.open_palette(Mode::ExclusiveCard, window, cx);
			return;
		}
		update_state(&self.state, cx, |s| {
			s.settings.exclusive = !s.settings.exclusive
		});
		self.restart_engine(window, cx);
	}

	/// Close the status bar's output device menu if it is open; otherwise open it.
	fn toggle_output_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.output_menu.take().is_some() {
			cx.notify();
		} else {
			self.open_output_menu(window, cx);
		}
	}

	/// Open the status bar's menu of output devices. They are listed anew each time, so a device
	/// that was just connected shows up, and on a background thread, because asking the sound
	/// system can be slow.
	fn open_output_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let list = cx
			.background_executor()
			.spawn(async { audious_core::output::list_devices() });
		self.output_menu_loading = Some(cx.spawn_in(window, async move |this, cx| {
			let devices = list.await;
			let _ = this.update_in(cx, |this, window, cx| match devices {
				Ok(devices) => {
					let devices = devices.into_iter().map(|d| (d.id, d.name)).collect();
					this.show_output_menu(devices, window, cx);
				}
				Err(e) => {
					let message = format!("Couldn't list the output devices: {e}");
					window.push_notification(Notification::error(message), cx);
				}
			});
		}));
	}

	/// Show the output device menu for `devices`, given as `(id, name)`.
	fn show_output_menu(
		&mut self,
		devices: Vec<(String, String)>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let settings = &self.state.read(cx).settings;
		let choices = output_choices(
			devices,
			settings.output_device.as_deref(),
			settings.exclusive,
		);
		let max_height = window.viewport_size().height * 0.6;
		let workspace = cx.entity().downgrade();
		let menu = open_menu(false, window, cx, move |menu, _, _| {
			choices
				.into_iter()
				.fold(menu.max_height(max_height), |menu, choice| {
					let workspace = workspace.clone();
					let OutputChoice { id, name, current } = choice;
					menu.item(PopupMenuItem::new(name.clone()).checked(current).on_click(
						move |window, cx| {
							let _ = workspace.update(cx, |this, cx| {
								this.choose_output(id.clone(), &name, window, cx)
							});
						},
					))
				})
		});
		let closed = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
			this.output_menu = None;
			cx.notify();
		});
		self.output_menu = Some((menu, closed));
		cx.notify();
	}

	/// Play through the output device `id` (`None`: the system's default), carrying on where
	/// playback was. This is shared output, so exclusive mode is switched off.
	fn choose_output(
		&mut self,
		id: Option<String>,
		name: &str,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let settings = &self.state.read(cx).settings;
		let unchanged = id.is_some() && settings.output_device == id && !settings.exclusive;
		// Picking the device in use changes nothing, so don't interrupt the music. Two cases do
		// start over: the engine couldn't start (this is how to retry), and the system's default,
		// which may be another device by now.
		if unchanged && self.state.read(cx).has_player() {
			return;
		}
		update_state(&self.state, cx, |s| {
			s.settings.output_device = id;
			s.settings.exclusive = false;
		});
		self.replace_engine(cx);
		// If it failed, the error notification explains why.
		if self.state.read(cx).has_player() {
			window.push_notification(Notification::info(format!("Output: {name}")), cx);
		}
	}

	/// Switch bit-perfect mode on or off (see [`AppState::toggle_bit_perfect`]) and say what
	/// happened in a notification.
	fn toggle_bit_perfect(
		&mut self,
		_: &ToggleBitPerfect,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let on = update_state(&self.state, cx, |s| s.toggle_bit_perfect());
		let note = if on {
			Notification::success("Bit-perfect: effects and ReplayGain off")
		} else {
			Notification::info("Bit-perfect off: effects and ReplayGain restored")
		};
		window.push_notification(note, cx);
	}

	/// Replace the audio engine after an output setting changed, resuming where playback was.
	fn replace_engine(&mut self, cx: &mut Context<Self>) {
		let resume = self.state.read(cx).resume_target();
		bridge::start_player(&self.state, cx);
		if let Some((playlist, row, position, paused)) = resume {
			update_state(&self.state, cx, |s| {
				s.resume_at(playlist, row, position, paused)
			});
		}
	}

	/// Replace the audio engine (see [`Self::replace_engine`]) and say which output it uses.
	pub(crate) fn restart_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.replace_engine(cx);
		let s = self.state.read(cx);
		let note = match (&s.exclusive, s.settings.exclusive) {
			(Some(x), _) => Some(Notification::success(format!(
				"Exclusive output: {}{}",
				x.card,
				if s.volume_locked() {
					" · volume fixed at 100%"
				} else {
					""
				}
			))),
			// Exclusive was requested but failed; the error notification explains why.
			(None, true) => None,
			(None, false) => Some(Notification::info("Shared output (through PipeWire)")),
		};
		if let Some(note) = note {
			window.push_notification(note, cx);
		}
	}

	fn toggle_mute(&mut self, _: &ToggleMute, _: &mut Window, cx: &mut Context<Self>) {
		let current = self.state.read(cx).settings.volume;
		let target = match self.unmute_to.take() {
			Some(v) => v,
			None if current > 0.0 => {
				self.unmute_to = Some(current);
				0.0
			}
			None => 1.0,
		};
		update_state(&self.state, cx, |s| s.set_volume(target));
	}

	fn toggle_library(&mut self, _: &ToggleLibrary, window: &mut Window, cx: &mut Context<Self>) {
		self.toggle_left_panel(LeftPanel::Library, true, window, cx);
	}

	fn toggle_playlists(
		&mut self,
		_: &TogglePlaylists,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		self.toggle_left_panel(LeftPanel::Playlists, true, window, cx);
	}

	/// Ctrl+B (library) and Ctrl+P (playlists): both panels live in the left dock, one at a
	/// time. If `panel` is already showing, the dock closes; otherwise the dock opens (if
	/// closed) showing `panel`, replacing the other one.
	///
	/// Once shown, `panel` gets the keyboard if `take_keyboard` (the shortcuts and menus:
	/// whatever was just opened is what the user wants to use) or if the other side panel had
	/// it (otherwise the keyboard would land on the playlist). It never takes the keyboard
	/// from a popup.
	fn toggle_left_panel(
		&mut self,
		panel: LeftPanel,
		take_keyboard: bool,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let side_had_keyboard = self.library.focus_handle(cx).contains_focused(window, cx)
			|| self.playlists.focus_handle(cx).contains_focused(window, cx);
		let focus_after =
			side_had_keyboard || (take_keyboard && self.panels_have_keyboard(window, cx));
		let open = self.left_dock_open(cx);
		let showing = self.state.read(cx).settings.left_panel;
		let open_after = !(open && showing == panel);
		// Portrait windows keep their own open/closed state (see `portrait_library_open`).
		let portrait = self.layout == LayoutClass::Portrait;
		if portrait {
			self.portrait_library_open = open_after;
			cx.notify();
		}
		update_state(&self.state, cx, |s| {
			s.settings.left_panel = panel;
			if !portrait {
				s.settings.left_dock.visible = open_after;
			}
		});
		// When the other side panel had the keyboard, it is gone now. Without this, the
		// keyboard would fall back to the playlist (see `on_focus_lost` in `new`).
		if focus_after && open_after {
			self.focus_side_panel(window, cx);
		}
	}

	/// Whether the left dock is on screen (portrait windows track this separately).
	fn left_dock_open(&self, cx: &App) -> bool {
		if self.layout == LayoutClass::Portrait {
			self.portrait_library_open
		} else {
			self.state.read(cx).settings.left_dock.visible
		}
	}

	/// Whether the library panel is on screen.
	fn library_visible(&self, cx: &App) -> bool {
		self.left_dock_open(cx) && self.state.read(cx).settings.left_panel == LeftPanel::Library
	}

	/// Whether the playlists panel is on screen.
	fn playlists_visible(&self, cx: &App) -> bool {
		self.left_dock_open(cx) && self.state.read(cx).settings.left_panel == LeftPanel::Playlists
	}

	/// Tab: move keyboard focus from the playlist to the side panel (library or playlists), or
	/// back again. Does nothing while a popup (palette, dialog) has the keyboard, so it can't
	/// steal focus from it, and stays on the playlist while the side panel is hidden.
	fn switch_panel_focus(
		&mut self,
		_: &SwitchPanelFocus,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let side_focused = self.library.focus_handle(cx).contains_focused(window, cx)
			|| self.playlists.focus_handle(cx).contains_focused(window, cx);
		let playlist_focus = self.playlist.focus_handle(cx);
		let playlist_focused =
			playlist_focus.contains_focused(window, cx) || self.focus.is_focused(window);
		if side_focused || playlist_focused {
			// From the playlist, go to the side panel if one is shown. Otherwise (from a side
			// panel, or with no side panel shown) the playlist gets the keyboard.
			let went_to_side = playlist_focused && self.focus_side_panel(window, cx);
			if !went_to_side {
				window.focus(&playlist_focus, cx);
			}
		}
		cx.notify();
	}

	/// Whether the keyboard is on the playlist, a side panel or the workspace itself, rather
	/// than in a popup (palette, dialog, menu) that panel shortcuts must not take it from.
	fn panels_have_keyboard(&self, window: &Window, cx: &App) -> bool {
		self.focus.is_focused(window)
			|| self.playlist.focus_handle(cx).contains_focused(window, cx)
			|| self.library.focus_handle(cx).contains_focused(window, cx)
			|| self.playlists.focus_handle(cx).contains_focused(window, cx)
	}

	/// Alt+A / Alt+←: move keyboard focus to the side panel (library or playlists), which sits
	/// on the left. Does nothing while it is hidden or a popup has the keyboard.
	fn focus_library(&mut self, _: &FocusLibrary, window: &mut Window, cx: &mut Context<Self>) {
		if self.panels_have_keyboard(window, cx) {
			self.focus_side_panel(window, cx);
		}
	}

	/// Give the keyboard to the side panel that is shown. Returns false if neither is.
	fn focus_side_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
		if self.library_visible(cx) {
			self.library
				.update(cx, |library, cx| library.take_focus(window, cx));
		} else if self.playlists_visible(cx) {
			self.playlists
				.update(cx, |playlists, cx| playlists.take_focus(window, cx));
		} else {
			return false;
		}
		cx.notify();
		true
	}

	/// Alt+D / Alt+→: move keyboard focus to the playlist. Does nothing while a popup has the
	/// keyboard.
	fn focus_playlist(&mut self, _: &FocusPlaylist, window: &mut Window, cx: &mut Context<Self>) {
		if self.panels_have_keyboard(window, cx) {
			window.focus(&self.playlist.focus_handle(cx), cx);
			cx.notify();
		}
	}

	/// C: move keyboard focus to the playlist and scroll it to the playing track. Leaves the
	/// keyboard where it is while a popup, the miniplayer or the full-screen visualizer has it.
	fn go_to_playing(&mut self, _: &ScrollToPlaying, window: &mut Window, cx: &mut Context<Self>) {
		self.playlist.update(cx, |p, cx| p.scroll_to_playing(cx));
		self.focus_playlist(&FocusPlaylist, window, cx);
	}

	/// Alt+W: move keyboard focus to the playlist tabs. Does nothing while a popup has
	/// the keyboard.
	fn focus_playlist_tabs(
		&mut self,
		_: &FocusPlaylistTabs,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if self.panels_have_keyboard(window, cx) && self.state.read(cx).settings.show_playlist_tabs
		{
			window.focus(&self.playlist.focus_handle(cx), cx);
			self.playlist
				.update(cx, |playlist, cx| playlist.focus_tabs(cx));
			cx.notify();
		}
	}

	/// F10 / Alt+F: open the menu bar's first menu, or close the open one. Does nothing while
	/// another popup has the keyboard.
	fn open_menu_bar(&mut self, _: &OpenMenuBar, window: &mut Window, cx: &mut Context<Self>) {
		// Not drawn where the menus are in the system's menu bar, so there is nothing to open.
		if native_menu_bar() {
			return;
		}
		let menu_open = self.menu_bar.read(cx).is_open();
		if menu_open || self.panels_have_keyboard(window, cx) {
			self.menu_bar
				.update(cx, |bar, cx| bar.toggle_from_keyboard(window, cx));
		}
	}

	fn toggle_now_playing(&mut self, _: &ToggleNowPlaying, _: &mut Window, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| {
			s.settings.right_dock.visible = !s.settings.right_dock.visible
		});
	}

	/// Move the seek bar between the bottom of the window and just under the toolbar.
	fn toggle_seek_bar_position(
		&mut self,
		_: &ToggleSeekBarPosition,
		_: &mut Window,
		cx: &mut Context<Self>,
	) {
		update_state(&self.state, cx, |s| {
			s.settings.seek_bar_at_top = !s.settings.seek_bar_at_top
		});
	}

	fn toggle_visualizer(&mut self, _: &ToggleVisualizer, _: &mut Window, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| {
			s.settings.visualizer = !s.settings.visualizer
		});
	}

	fn toggle_visualizer_fps_limit(
		&mut self,
		_: &ToggleVisualizerFpsLimit,
		_: &mut Window,
		cx: &mut Context<Self>,
	) {
		update_state(&self.state, cx, |s| {
			s.settings.visualizer_60fps = !s.settings.visualizer_60fps
		});
	}

	/// Open the visualizer picker. Does nothing while no visualizer is shown (the menu entry is
	/// greyed out then, but the command palette can still send this action). Full screen shows
	/// one even when the band is turned off.
	fn change_visualizer(
		&mut self,
		_: &ChangeVisualizer,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if self.full_visualizer.is_some() || self.state.read(cx).settings.visualizer {
			self.open_palette(Mode::VisualizerPreset, window, cx);
		}
	}

	/// Shift+F11 (or View → Full-Screen Visualizer): show the visualizer alone, filling the
	/// screen, or go back.
	fn toggle_full_visualizer(
		&mut self,
		_: &ToggleVisualizerFullScreen,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if self.full_visualizer.is_some() {
			self.leave_full_visualizer(window, cx);
		} else {
			self.enter_full_visualizer(window, cx);
		}
	}

	/// Make the window full screen (if it isn't already) and show only the visualizer. It is
	/// shown even when the visualizer band is turned off.
	fn enter_full_visualizer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.full_visualizer.is_some() {
			return;
		}
		let window_was_full_screen = window.is_fullscreen();
		if !window_was_full_screen {
			window.toggle_fullscreen();
		}
		self.full_visualizer = Some(FullScreenVisualizer {
			window_was_full_screen,
		});
		// Show the now-playing card again from the start.
		self.card.show(Instant::now());
		self.start_pointer_countdown(cx);
		window.focus(&self.full_visualizer_focus, cx);
		cx.notify();
	}

	/// Go back to the normal window, and out of full screen if entering made it full screen.
	fn leave_full_visualizer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let Some(full) = self.full_visualizer.take() else {
			return;
		};
		if !full.window_was_full_screen && window.is_fullscreen() {
			window.toggle_fullscreen();
		}
		self.show_pointer(cx);
		window.focus(&self.main_focus(cx), cx);
		cx.notify();
	}

	/// Ctrl+Shift+M (or View → Miniplayer): show the miniplayer, or go back to the normal
	/// window. Over the full-screen visualizer it always leads to the miniplayer.
	fn toggle_mini_player(
		&mut self,
		_: &ToggleMiniPlayer,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		match (self.mini.is_some(), self.full_visualizer.is_some()) {
			(true, true) => self.leave_full_visualizer(window, cx),
			(true, false) => self.leave_mini_player(window, cx),
			(false, _) => self.enter_mini_player(window, cx),
		}
	}

	/// Shrink the window to the miniplayer's square, out of full screen or maximized first.
	fn enter_mini_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if cfg!(target_os = "windows") && window.is_maximized() {
			// GPUI can maximize a window on Windows, but not undo it.
			let note = "Restore the window to its normal size first, then open the miniplayer";
			window.push_notification(Notification::info(note), cx);
			return;
		}
		let take_keyboard =
			self.panels_have_keyboard(window, cx) || self.full_visualizer_focus.is_focused(window);
		let full_screen = window.is_fullscreen();
		let maximized = window.is_maximized();
		self.mini = Some(MiniPlayer {
			normal_size: window.window_bounds().get_bounds().size,
			was_maximized: maximized,
			// The full-screen visualizer may be the only reason the window is full screen.
			was_full_screen: match self.full_visualizer.take() {
				Some(full) => full.window_was_full_screen,
				None => full_screen,
			},
		});
		if full_screen {
			window.toggle_fullscreen();
		}
		if maximized {
			window.zoom_window();
		}
		let side = px(self.mini_side) + window_shadow_width(window);
		self.ask_for_size(gpui::size(side, side), window);
		self.start_pointer_countdown(cx);
		if take_keyboard {
			window.focus(&self.mini_focus, cx);
		}
		cx.notify();
	}

	/// Go back to the normal window, as it was before the miniplayer.
	fn leave_mini_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let Some(mini) = self.mini.take() else {
			return;
		};
		if window_is_free(window) && (mini.was_maximized || mini.was_full_screen) {
			// It fills the screen again now; the old size is for when it is restored.
			self.wanted_size = Some(WantedSize {
				size: mini.normal_size,
				asked: false,
			});
			if mini.was_maximized && cfg!(target_os = "linux") {
				// Take the normal size before maximizing, for the desktop to remember as the
				// window's place. If it remembered the small square instead, the window would
				// move down and right on every trip, until it was off the screen. The desktop
				// only learns the size with the next drawn frame, so maximize in the one after.
				window.resize(mini.normal_size);
				cx.on_next_frame(window, move |_, window, cx| {
					cx.on_next_frame(window, move |this, window, _| {
						if this.mini.is_none() {
							fill_screen(true, mini.was_full_screen, window);
						}
					});
				});
			} else {
				fill_screen(mini.was_maximized, mini.was_full_screen, window);
			}
		} else {
			self.ask_for_size(mini.normal_size, window);
		}
		self.show_pointer(cx);
		if self.mini_focus.is_focused(window) {
			window.focus(&self.playlist.focus_handle(cx), cx);
		}
		cx.notify();
	}

	/// Resize the window to `size` (shadow included), now or as soon as it can be resized.
	fn ask_for_size(&mut self, size: Size<Pixels>, window: &mut Window) {
		let free = window_is_free(window);
		if free && window.bounds().size == size {
			self.wanted_size = None;
			return;
		}
		self.wanted_size = Some(WantedSize { size, asked: free });
		if free {
			window.resize(size);
		}
	}

	/// The window's size changed: check it once it has stopped changing.
	fn window_resized(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.settle_timer = Some(cx.spawn_in(window, async move |this, cx| {
			cx.background_executor().timer(mini_player::SETTLE).await;
			// Fails only if the window closed meanwhile.
			let _ = this.update_in(cx, |this, window, cx| this.settle_size(window, cx));
		}));
	}

	/// A resize is over: see that the window got the size it should have, make a miniplayer
	/// square again, and a normal window at least its smallest size (see
	/// [`mini_player::settled_size`]).
	fn settle_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if !window_is_free(window) {
			return;
		}
		let now = window.bounds().size;
		if let Some(wanted) = self.wanted_size.take()
			&& wanted.size != now
		{
			if wanted.asked {
				// The window ended up another size than it was asked to take: ask once more.
				window.resize(wanted.size);
			} else {
				self.ask_for_size(wanted.size, window);
			}
			return;
		}
		let shadow = window_shadow_width(window);
		let content = gpui::size(now.width - shadow, now.height - shadow);
		let mini_side = self.mini.is_some().then_some(self.mini_side);
		let settled = mini_player::settled_size(mini_side, content);
		if mini_side.is_some() {
			self.mini_side = settled.width.into();
		}
		if settled != content {
			let size = gpui::size(settled.width + shadow, settled.height + shadow);
			self.ask_for_size(size, window);
		}
		self.remember_window_size(window, cx);
	}

	/// Keep the window's size (the restore size when maximized) for the next launch. Not the
	/// miniplayer's, nor one the window is only passing through.
	fn remember_window_size(&self, window: &Window, cx: &mut Context<Self>) {
		if self.mini.is_some() || self.wanted_size.is_some() {
			return;
		}
		let size = window.window_bounds().get_bounds().size;
		self.state.update(cx, |s, _| {
			s.settings.window = Some(audious_library::settings::WindowSize {
				width: f32::from(size.width),
				height: f32::from(size.height),
			});
		});
	}

	/// Clicking the cover, L or View → Lyrics: show the lyrics in place of the now-playing
	/// cover, or the cover again. If the now-playing panel is hidden, it is shown, with the
	/// lyrics up. When the track has no lyrics, a notification says so instead.
	fn toggle_lyrics(&mut self, _: &ToggleLyrics, window: &mut Window, cx: &mut Context<Self>) {
		if !self.now_playing.read(cx).has_lyrics(cx) {
			let note = if self.state.read(cx).now.is_some() {
				"No lyrics for this track"
			} else {
				"Nothing is playing"
			};
			window.push_notification(Notification::info(note), cx);
			return;
		}
		let panel_hidden = !self.state.read(cx).settings.right_dock.visible;
		if panel_hidden {
			update_state(&self.state, cx, |s| s.settings.right_dock.visible = true);
		}
		self.now_playing.update(cx, |panel, cx| {
			if panel_hidden {
				panel.show_lyrics(cx);
			} else {
				panel.toggle_lyrics(cx);
			}
		});
	}

	/// F11: while the full-screen visualizer is shown, leave it (as Esc does); otherwise make
	/// the window full screen or put it back.
	fn toggle_full_screen(
		&mut self,
		_: &ToggleFullScreen,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if self.full_visualizer.is_some() {
			self.leave_full_visualizer(window, cx);
		} else {
			window.toggle_fullscreen();
		}
	}

	fn seek_by(&mut self, forward: bool, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| {
			if s.now.is_none() {
				return;
			}
			let to = if forward {
				(s.position + SEEK_JUMP).min(s.duration.unwrap_or(Duration::MAX))
			} else {
				s.position.saturating_sub(SEEK_JUMP)
			};
			s.seek(to);
		});
	}

	/// Shift+Q / Shift+E: move the current tab one place left or right (not past either end).
	fn move_tab(&mut self, right: bool, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| {
			let active = s.session.active;
			if let Some(to) = neighbour_tab(active, s.session.playlists.len(), right) {
				s.move_playlist(active, to);
			}
		});
	}

	fn switch_playlist(&mut self, delta: isize, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| {
			let n = s.session.playlists.len() as isize;
			if n > 0 {
				s.session.active = ((s.session.active as isize + delta).rem_euclid(n)) as usize;
			}
		});
	}
}

impl Focusable for Workspace {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl Render for Workspace {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		// Magnify the interface: everything sized in rems grows with the rem size. Set before
		// anything is laid out, so the whole frame uses the new size.
		let ui_scale = self.state.read(cx).settings.ui_scale();
		window.set_rem_size(px(BASE_REM_PX * ui_scale));
		let playing = self.state.read(cx).transport == Transport::Playing;
		let dim_when_paused = self.state.read(cx).settings.dim_when_paused;
		let dim_strength = self.state.read(cx).settings.dim_strength();
		let full_visualizer = self.full_visualizer.is_some();
		let mini = self.mini.is_some() && !full_visualizer;
		if full_visualizer || mini {
			// Neither has top bars, so notifications go back to the top corner.
			self.top_bars_height.set(px(0.));
		}
		// The normal window's contents; skipped while something else fills the window.
		let contents = (!full_visualizer && !mini).then(|| {
			let panels = match self.layout {
				LayoutClass::Standard | LayoutClass::Ultrawide => {
					self.render_side_docks(window, cx)
				}
				LayoutClass::Portrait => self.render_stacked(window, cx),
			};
			let at_top = self.state.read(cx).settings.seek_bar_at_top;
			let top_bars_height = self.top_bars_height.clone();
			v_flex()
				.size_full()
				.child(
					v_flex()
						.relative()
						.flex_shrink_0()
						.child(self.render_menu_bar(cx))
						// At the top, the seek bar sits between the menus and the toolbar.
						.when(at_top, |d| d.child(self.render_seek_bar(true, cx)))
						.child(self.render_toolbar(cx))
						// Measures the bars above, so notifications start below the window
						// buttons and the volume slider instead of covering them.
						.child(
							canvas(
								move |bounds, _, _| top_bars_height.set(bounds.size.height),
								|_, _, _, _| {},
							)
							.absolute()
							.size_full(),
						),
				)
				.children(self.render_visualizer(window, cx))
				.child(panels)
				.when(!at_top, |d| d.child(self.render_seek_bar(false, cx)))
				.child(self.render_status_bar(cx))
		});

		v_flex()
			.id("workspace")
			.key_context(CONTEXT)
			.on_drag_move(cx.listener(Self::resize_dock))
			.track_focus(&self.focus)
			.relative()
			.size_full()
			.bg(theme.background)
			.text_color(theme.foreground)
			.font_family(theme.font_family.clone())
			.text_size(theme.font_size * ui_scale)
			// Playback
			.on_action(cx.listener(|this, _: &PlayPause, _, cx| {
				update_state(&this.state, cx, |s| s.toggle_pause())
			}))
			.on_action(
				cx.listener(|this, _: &Stop, _, cx| update_state(&this.state, cx, |s| s.stop())),
			)
			.on_action(cx.listener(|this, _: &PlayShownPlaylist, _, cx| {
				update_state(&this.state, cx, |s| s.play_shown_playlist())
			}))
			.on_action(
				cx.listener(|this, _: &NextTrack, _, cx| {
					update_state(&this.state, cx, |s| s.next())
				}),
			)
			.on_action(cx.listener(|this, _: &PreviousTrack, _, cx| {
				update_state(&this.state, cx, |s| s.previous())
			}))
			// Mouse thumb buttons: back = previous track, forward = next track.
			// Only while this window is the active one, so hovering the player
			// while another app has focus doesn't skip tracks.
			.on_mouse_down(
				MouseButton::Navigate(NavigationDirection::Back),
				cx.listener(|this, _, window, cx| {
					if window.is_window_active() {
						update_state(&this.state, cx, |s| s.previous())
					}
				}),
			)
			.on_mouse_down(
				MouseButton::Navigate(NavigationDirection::Forward),
				cx.listener(|this, _, window, cx| {
					if window.is_window_active() {
						update_state(&this.state, cx, |s| s.next())
					}
				}),
			)
			.on_action(cx.listener(|this, _: &SeekForward, _, cx| this.seek_by(true, cx)))
			.on_action(cx.listener(|this, _: &SeekBackward, _, cx| this.seek_by(false, cx)))
			.on_action(cx.listener(|this, _: &VolumeUp, _, cx| {
				update_state(&this.state, cx, |s| {
					s.set_volume(s.settings.volume + VOLUME_STEP)
				})
			}))
			.on_action(cx.listener(|this, _: &VolumeDown, _, cx| {
				update_state(&this.state, cx, |s| {
					s.set_volume(s.settings.volume - VOLUME_STEP)
				})
			}))
			.on_action(cx.listener(Self::toggle_mute))
			// Playlists
			.on_action(cx.listener(|this, _: &NewPlaylist, _, cx| {
				update_state(&this.state, cx, |s| {
					s.new_numbered_playlist();
				})
			}))
			.on_action(cx.listener(|this, _: &ClosePlaylist, _, cx| {
				update_state(&this.state, cx, |s| {
					let active = s.session.active;
					s.close_playlist(active);
				})
			}))
			.on_action(cx.listener(|this, _: &ReopenClosedPlaylist, _, cx| {
				update_state(&this.state, cx, |s| {
					s.reopen_closed_playlist();
				})
			}))
			.on_action(cx.listener(|this, _: &RenamePlaylist, window, cx| {
				let s = this.state.read(cx);
				if !s.session.playlists.is_empty() {
					let playlist = s.session.active;
					this.playlist
						.update(cx, |p, cx| p.start_rename(playlist, window, cx));
				}
			}))
			.on_action(cx.listener(|this, _: &NextPlaylist, _, cx| this.switch_playlist(1, cx)))
			.on_action(cx.listener(|this, _: &MovePlaylistLeft, _, cx| this.move_tab(false, cx)))
			.on_action(cx.listener(|this, _: &MovePlaylistRight, _, cx| this.move_tab(true, cx)))
			.on_action(
				cx.listener(|this, _: &PreviousPlaylist, _, cx| this.switch_playlist(-1, cx)),
			)
			.on_action(cx.listener(Self::go_to_playing))
			// Panels, palette, app
			.on_action(cx.listener(Self::toggle_library))
			.on_action(cx.listener(Self::toggle_playlists))
			// Ctrl+Z / Ctrl+Shift+Z while the keyboard is outside the playlist (the playlist
			// handles them itself): undo there too, e.g. a playlist deleted in the playlists
			// panel.
			.on_action(cx.listener(|this, _: &UndoRemove, _, cx| {
				this.playlist.update(cx, |playlist, cx| playlist.undo(cx));
			}))
			.on_action(cx.listener(|this, _: &RedoRemove, _, cx| {
				this.playlist.update(cx, |playlist, cx| playlist.redo(cx));
			}))
			.on_action(cx.listener(Self::switch_panel_focus))
			.on_action(cx.listener(Self::focus_library))
			.on_action(cx.listener(Self::focus_playlist))
			.on_action(cx.listener(Self::focus_playlist_tabs))
			.on_action(cx.listener(Self::open_menu_bar))
			.on_action(cx.listener(Self::toggle_now_playing))
			.on_action(cx.listener(Self::toggle_seek_bar_position))
			.on_action(cx.listener(Self::toggle_visualizer))
			.on_action(cx.listener(Self::toggle_visualizer_fps_limit))
			.on_action(cx.listener(Self::change_visualizer))
			.on_action(cx.listener(Self::toggle_full_screen))
			.on_action(cx.listener(Self::toggle_full_visualizer))
			.on_action(cx.listener(Self::toggle_mini_player))
			.on_action(cx.listener(Self::toggle_lyrics))
			.on_action(
				cx.listener(|this, _: &LeaveVisualizerFullScreen, window, cx| {
					this.leave_full_visualizer(window, cx)
				}),
			)
			.on_action(cx.listener(|this, _: &CommandPalette, window, cx| {
				this.open_palette(Mode::Commands, window, cx)
			}))
			.on_action(cx.listener(|this, _: &FindTrack, window, cx| {
				this.open_palette(Mode::Tracks, window, cx)
			}))
			.on_action(cx.listener(|this, _: &FindPlaylist, window, cx| {
				this.open_palette(Mode::Playlists, window, cx)
			}))
			.on_action(cx.listener(|this, _: &FindRelease, window, cx| {
				this.open_palette(Mode::Releases, window, cx)
			}))
			.on_action(
				cx.listener(|this, _: &RescanLibrary, _, cx| {
					bridge::rescan_library(&this.state, cx)
				}),
			)
			.on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
			.on_action(cx.listener(Self::open_files))
			.on_action(cx.listener(Self::import_playlist))
			.on_action(cx.listener(Self::export_playlist))
			.on_action(cx.listener(Self::remove_duplicates))
			.on_action(cx.listener(Self::export_all_playlists))
			.on_action(cx.listener(Self::import_from_audacious))
			.on_action(cx.listener(|this, _: &ToggleShuffle, _, cx| {
				update_state(&this.state, cx, |s| s.set_shuffle(!s.settings.shuffle))
			}))
			.on_action(cx.listener(|this, _: &CycleRepeat, _, cx| this.cycle_repeat(cx)))
			.on_action(cx.listener(|this, _: &SelectTheme, window, cx| {
				this.open_palette(Mode::Theme, window, cx)
			}))
			.on_action(cx.listener(Self::toggle_exclusive))
			.on_action(cx.listener(Self::toggle_bit_perfect))
			.on_action(cx.listener(|this, _: &ChooseExclusiveCard, window, cx| {
				this.open_palette(Mode::ExclusiveCard, window, cx)
			}))
			.on_action(cx.listener(|this, _: &ApplyOutputSettings, window, cx| {
				this.restart_engine(window, cx)
			}))
			.on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
				let workspace = cx.entity().downgrade();
				settings_dialog::open(this.state.clone(), workspace, None, window, cx)
			}))
			.on_action(cx.listener(|this, _: &OpenEffects, window, cx| {
				effects_dialog::open(this.state.clone(), window, cx)
			}))
			.on_action(cx.listener(|this, _: &OpenReplayGain, window, cx| {
				let workspace = cx.entity().downgrade();
				let page = Some(settings_dialog::AUDIO_PAGE);
				settings_dialog::open(this.state.clone(), workspace, page, window, cx)
			}))
			.on_action(cx.listener(|this, _: &OpenEqualizer, window, cx| {
				equalizer_dialog::open(this.state.clone(), window, cx)
			}))
			.on_action(
				cx.listener(|_, _: &OpenKeybinds, window, cx| keybinds_dialog::open(window, cx)),
			)
			.on_action(cx.listener(|_, _: &OpenAbout, window, cx| about_dialog::open(window, cx)))
			.on_action(cx.listener(|_, _: &Placeholder, _, _| {}))
			.children(contents)
			.when(full_visualizer, |d| {
				d.child(self.render_full_visualizer(window, cx))
			})
			.when(mini, |d| d.child(self.render_mini_player(window, cx)))
			// Over the player (the full-screen visualizer included) but under the palette, dialogs
			// and notifications, so whatever the user has just opened stays readable.
			.when(dim_when_paused, |d| {
				d.child(paused_dim_layer(playing, dim_strength))
			})
			.when_some(self.palette.clone(), |d, palette| {
				d.child(
					div()
						.absolute()
						.top_0()
						.left_0()
						.size_full()
						.flex()
						.justify_center()
						.items_start()
						.pt(px(72.))
						.child(
							div()
								.occlude()
								.on_mouse_down_out(
									cx.listener(|this, _, window, cx| {
										this.close_palette(window, cx)
									}),
								)
								.child(palette),
						),
				)
			})
			// Last, so dialogs and notifications sit above everything, the palette included.
			.child(self.overlay.clone())
	}
}

/// The note shown after Playlist ▸ Remove Duplicates took `removed` tracks out of `playlist`.
fn duplicates_removed_message(removed: usize, playlist: &str) -> String {
	match removed {
		0 => format!("No duplicate tracks in \u{201c}{playlist}\u{201d}"),
		1 => format!("Removed 1 duplicate track from \u{201c}{playlist}\u{201d}"),
		n => format!("Removed {n} duplicate tracks from \u{201c}{playlist}\u{201d}"),
	}
}

/// One entry of the status bar's output device menu.
#[derive(Debug, PartialEq)]
struct OutputChoice {
	/// The device's id, or `None` for the system's default.
	id: Option<String>,
	name: String,
	/// Whether it is the one in use, so it gets the tick.
	current: bool,
}

/// The output device menu's entries: the system's default, then `devices` (`(id, name)`).
/// `chosen` is the device in the settings. Exclusive mode plays to a card of its own instead,
/// so then nothing is ticked.
fn output_choices(
	devices: Vec<(String, String)>,
	chosen: Option<&str>,
	exclusive: bool,
) -> Vec<OutputChoice> {
	std::iter::once((None, "System default".to_string()))
		.chain(devices.into_iter().map(|(id, name)| (Some(id), name)))
		.map(|(id, name)| OutputChoice {
			current: !exclusive && id.as_deref() == chosen,
			id,
			name,
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The names of the ticked entries in an output menu listing two devices.
	fn ticked(chosen: Option<&str>, exclusive: bool) -> Vec<String> {
		let devices = vec![
			("id:mac".to_string(), "MacBook Speakers".to_string()),
			("id:jbl".to_string(), "JBL".to_string()),
		];
		let choices = output_choices(devices, chosen, exclusive);
		assert_eq!(choices.len(), 3);
		assert_eq!(choices[0].id, None);
		let ticked = choices.into_iter().filter(|c| c.current);
		ticked.map(|c| c.name).collect()
	}

	#[test]
	fn output_menu_ticks_the_device_in_use() {
		assert_eq!(ticked(None, false), ["System default"]);
		assert_eq!(ticked(Some("id:jbl"), false), ["JBL"]);
	}

	#[test]
	fn output_menu_ticks_nothing_in_exclusive_mode_or_for_a_missing_device() {
		assert!(ticked(Some("id:jbl"), true).is_empty());
		assert!(ticked(None, true).is_empty());
		assert!(ticked(Some("id:unplugged"), false).is_empty());
	}

	#[test]
	fn dim_layer_darkens_by_a_fifth_when_not_playing() {
		assert_eq!(dim_layer_ends(false, 0.2), (0.0, 0.2));
		assert_eq!(dim_layer_ends(true, 0.2), (0.2, 0.0));
	}

	#[test]
	fn dim_layer_uses_the_chosen_strength() {
		assert_eq!(dim_layer_ends(false, 0.15), (0.0, 0.15));
		assert_eq!(dim_layer_ends(true, 0.25), (0.25, 0.0));
	}

	#[test]
	fn duplicates_removed_message_counts_tracks() {
		assert_eq!(
			duplicates_removed_message(0, "Mix"),
			"No duplicate tracks in \u{201c}Mix\u{201d}"
		);
		assert_eq!(
			duplicates_removed_message(1, "Mix"),
			"Removed 1 duplicate track from \u{201c}Mix\u{201d}"
		);
		assert_eq!(
			duplicates_removed_message(3, "Mix"),
			"Removed 3 duplicate tracks from \u{201c}Mix\u{201d}"
		);
	}

	fn imported(
		tracks: usize,
		relinked: usize,
		missing: usize,
		streams: usize,
	) -> ImportedPlaylist {
		let paths = (0..tracks)
			.map(|i| PathBuf::from(format!("/m/{i}.flac")))
			.collect();
		ImportedPlaylist {
			playlist: audious_library::Playlist::new("Mix", paths),
			format: import::PlaylistFormat::M3u,
			streams_skipped: streams,
			relinked,
			missing,
		}
	}

	#[test]
	fn import_note_says_what_happened_to_the_tracks() {
		let note = import_note(&imported(12, 0, 0, 0));
		assert_eq!(note, Notification::success("Imported “Mix”: 12 tracks"));
		let note = import_note(&imported(12, 3, 0, 1));
		assert_eq!(
			note,
			Notification::success(
				"Imported “Mix”: 12 tracks · 3 found in library · 1 stream skipped"
			)
		);
		let note = import_note(&imported(1, 0, 1, 2));
		assert_eq!(
			note,
			Notification::warning("Imported “Mix”: 1 track · 1 missing · 2 streams skipped")
		);
	}

	#[test]
	fn audacious_import_note_sums_up_every_playlist() {
		let mut summary = BulkImport::default();
		summary.add(&imported(10, 1, 0, 0));
		summary.add(&imported(5, 0, 0, 0));
		assert_eq!(
			audacious_import_note(&summary),
			Notification::success(
				"Imported 2 playlists from Audacious: 15 tracks · 1 found in library"
			)
		);
		summary.already_open = 3;
		summary.failed = 1;
		summary.add(&imported(1, 0, 1, 2));
		assert_eq!(
			audacious_import_note(&summary),
			Notification::warning(
				"Imported 3 playlists from Audacious: 16 tracks · 1 found in library · 1 missing · \
				 2 streams skipped · 3 already open · 1 couldn't be read"
			)
		);
	}

	#[test]
	fn audacious_import_note_says_what_happened_to_the_library() {
		let mut summary = BulkImport {
			library_playlist_skipped: true,
			library: LibraryImport::AlreadyImported,
			..BulkImport::default()
		};
		summary.add(&imported(5, 0, 0, 0));
		assert_eq!(
			audacious_import_note(&summary),
			Notification::success(
				"Imported 1 playlist from Audacious: 5 tracks · library skipped: already imported"
			)
		);
		summary.library = LibraryImport::Added;
		assert_eq!(
			audacious_import_note(&summary),
			Notification::success(
				"Imported 1 playlist from Audacious: 5 tracks · library folder added"
			)
		);
		summary.library = LibraryImport::FolderMissing("/gone/Music".into());
		assert_eq!(
			audacious_import_note(&summary),
			Notification::warning(
				"Imported 1 playlist from Audacious: 5 tracks · library folder not found: /gone/Music"
			)
		);
		// No library folder set: the skipped "Library" playlist is mentioned instead.
		summary.library = LibraryImport::NotSet;
		assert_eq!(
			audacious_import_note(&summary),
			Notification::success(
				"Imported 1 playlist from Audacious: 5 tracks · Library playlist skipped"
			)
		);
	}

	#[test]
	fn audacious_import_note_when_no_playlists_were_added() {
		assert_eq!(
			audacious_import_note(&BulkImport::default()),
			Notification::warning("No Audacious playlists found")
		);
		let summary = BulkImport {
			already_open: 4,
			library_playlist_skipped: true,
			library: LibraryImport::AlreadyImported,
			..BulkImport::default()
		};
		assert_eq!(
			audacious_import_note(&summary),
			Notification::info(
				"Audacious's playlists are already open · library skipped: already imported"
			)
		);
		let summary = BulkImport {
			library: LibraryImport::Added,
			..BulkImport::default()
		};
		assert_eq!(
			audacious_import_note(&summary),
			Notification::success("No new playlists from Audacious · library folder added")
		);
	}

	#[test]
	fn export_all_note_counts_files_and_skipped_tabs() {
		let folder = PathBuf::from("/home/me/Backup");
		assert_eq!(
			export_all_note(12, 0, 0, &folder),
			Notification::success("Exported 12 playlists as M3U to “Backup”")
		);
		assert_eq!(
			export_all_note(1, 2, 1, &folder),
			Notification::warning(
				"Exported 1 playlist as M3U to “Backup” · 1 empty tab skipped · 2 couldn't be written"
			)
		);
	}

	#[test]
	fn export_note_names_the_format_and_file() {
		let file = PathBuf::from("/home/me/Music/Mix.xspf");
		assert_eq!(
			export_note("Mix", export::ExportFormat::Xspf, 42, &file),
			"Exported “Mix” as XSPF: 42 tracks → Mix.xspf"
		);
		let file = PathBuf::from("/m/Mix.audpl");
		assert_eq!(
			export_note("Mix", export::ExportFormat::Audpl, 1, &file),
			"Exported “Mix” as Audacious playlist: 1 track → Mix.audpl"
		);
	}

	#[test]
	fn importing_message_names_one_file_or_counts_several() {
		let one = [PathBuf::from("/lists/Summer Mix.m3u")];
		assert_eq!(importing_message(&one), "Importing “Summer Mix.m3u”…");
		let three = [one[0].clone(), "/b.pls".into(), "/c.xspf".into()];
		assert_eq!(importing_message(&three), "Importing 3 playlists…");
	}

	#[test]
	fn import_note_for_a_playlist_with_nothing_to_add() {
		assert_eq!(
			import_note(&imported(0, 0, 0, 0)),
			Notification::warning("“Mix” has no tracks to import")
		);
		assert_eq!(
			import_note(&imported(0, 0, 0, 4)),
			Notification::warning("“Mix” only has internet streams, which can't be added")
		);
	}
	use crate::ui::notification::NotificationKind;

	#[test]
	fn split_folders_keeps_folders_and_counts_files() {
		let dir = std::env::temp_dir().join(format!("audious-drop-test-{}", std::process::id()));
		let sub = dir.join("Album");
		std::fs::create_dir_all(&sub).expect("create test folder");
		let file = dir.join("song.flac");
		std::fs::write(&file, b"").expect("create test file");

		let (folders, files) = split_folders(vec![sub.clone(), file]);
		std::fs::remove_dir_all(&dir).expect("remove test folder");

		assert_eq!(folders, vec![sub]);
		assert_eq!(files, 1);
	}

	#[test]
	fn only_files_dropped_warns_to_drop_a_folder() {
		let note = library_drop_note(0, 0, 2);
		assert_eq!(note.kind, NotificationKind::Warning);
		assert_eq!(
			note.message.as_ref(),
			"Drop a folder to add it to the library"
		);
	}

	#[test]
	fn new_folders_are_counted() {
		assert_eq!(
			library_drop_note(1, 0, 0).message.as_ref(),
			"Added 1 music folder"
		);
		let note = library_drop_note(3, 1, 0);
		assert_eq!(note.kind, NotificationKind::Success);
		assert_eq!(note.message.as_ref(), "Added 3 music folders");
	}

	#[test]
	fn duplicate_folder_says_already_in_library() {
		let note = library_drop_note(0, 1, 0);
		assert_eq!(note.kind, NotificationKind::Info);
		assert_eq!(
			note.message.as_ref(),
			"That folder is already in the library"
		);
	}

	#[test]
	fn folders_mixed_with_files_warns_about_skipped_files() {
		let note = library_drop_note(1, 0, 2);
		assert_eq!(note.kind, NotificationKind::Warning);
		assert_eq!(
			note.message.as_ref(),
			"Added 1 music folder; skipped 2 files (only folders can be added)"
		);
	}
}
