//! The center pane: playlist tabs and the track table (Audacious's playlist, Zed's look).

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::state_update::update_state;
use crate::ui::IconName;
use crate::ui::button::{Button, ButtonCustomVariant};
use crate::ui::marquee::marquee;
use crate::ui::menu::{PopupMenu, PopupMenuItem, open_menu};
use crate::ui::notification::Notification;
use crate::ui::text_input::{Input, InputEvent, InputState};
use crate::ui::{
	ActiveTheme, BASE_REM_PX, DRAG_THRESHOLD, MAX_EDGE_SCROLL_STEP, Scrollbar, Tab, TabBar,
	TabHover, TabMove, Theme, WindowExt, edge_scroll_speed, focus_line, h_flex, rems_from_px,
	scrolled_by, v_flex,
};
use gpui::{
	Anchor, App, AppContext, Bounds, ClickEvent, Context, DismissEvent, DispatchPhase, Entity,
	FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
	MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
	ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
	UniformListScrollHandle, Window, anchored, black, canvas, deferred, div, point,
	prelude::FluentBuilder, px, relative, uniform_list,
};

use crate::actions::*;
use crate::bridge::PositionTick;
use crate::format;
use crate::script_fonts::{ScriptFonts, text_cell};
use crate::state::{AppState, RowsChanged, Transport, index_after_move, neighbour_tab};
use crate::track_popup::TrackPopup;
use crate::workspace::{glow, half_lit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
	Number,
	Title,
	Artist,
	Album,
	Disc,
	Track,
	Length,
}

/// Height of a track row at normal size (1× magnification), in pixels.
const ROW_HEIGHT: f32 = 28.0;

/// How strongly the text color is laid over an odd row. Low enough that the stripes stay in
/// the background, and below the hover tint so a hovered row still stands out.
const STRIPE_STRENGTH: f32 = 0.06;

/// Whether `row` gets the tinted background. Counting starts at zero, so the first row is
/// plain, the second tinted, and so on.
fn is_striped(row: usize) -> bool {
	row % 2 == 1
}

/// The see-through wash painted over a striped row: the text color at a low opacity. It is
/// blended over whatever is already behind the row, so the stripe stands out by the same amount
/// whether the list background is solid or see-through (blurred themes).
fn stripe_tint(foreground: Hsla) -> Hsla {
	foreground.opacity(STRIPE_STRENGTH)
}
/// Widths of the DISC and TRACK columns, shared by the header and the rows so they line up.
const DISC_WIDTH: f32 = 40.0;
const TRACK_WIDTH: f32 = 48.0;
/// How long dragged tracks must be held over another playlist's tab before that playlist opens,
/// so tabs the mouse merely passes over on its way don't flash open.
const HOVER_SWITCH_DELAY: Duration = Duration::from_millis(500);
/// Width of the card that follows the mouse while tracks are dragged in from the library, and
/// where on it the mouse holds it (from its top-left corner).
const LIBRARY_COPY_WIDTH: f32 = 320.0;
const LIBRARY_GRAB_X: f32 = 24.0;
/// The name of the playlist made when tracks are dropped while no playlist exists; the same
/// name the library uses when it adds tracks.
const LIBRARY_PLAYLIST: &str = "Library";

pub struct PlaylistView {
	state: Entity<AppState>,
	focus: FocusHandle,
	/// How much the interface is magnified (1.0 = normal), as of the last frame. Turns the
	/// row sizes, which are designed at normal size, into window pixels for mouse maths.
	magnification: f32,
	scroll: UniformListScrollHandle,
	/// True while the scrollbar is being dragged; rows then show no hover highlight.
	scrollbar_drag: Rc<Cell<bool>>,
	selection: BTreeSet<usize>,
	/// Shift-click / shift-arrow range anchor, and the keyboard cursor.
	anchor: Option<usize>,
	cursor: Option<usize>,
	/// The playlist the selection belongs to; cleared on tab switch.
	shown: usize,
	/// The column the playlist is sorted by, and whether ascending. `None`: not sorted.
	sort: Option<(Column, bool)>,
	/// The playlist's order before the first header click, so a third click on the same
	/// header can put it back. `None` while the playlist isn't sorted.
	unsorted: Option<Vec<PathBuf>>,
	/// The sort menu opened from the keyboard (Alt+O), shown under the column headers, and
	/// the listener that drops it when it closes.
	sort_menu: Option<(Entity<PopupMenu>, Subscription)>,
	/// What the view last drew from the app state; used to skip redraws when only the
	/// playback position changed.
	drawn: DrawnState,
	/// A left press on a row, from mouse-down until release; it may become a drag.
	press: Option<RowPress>,
	/// Set when a drag ends, so the release that dropped the rows isn't also taken as a click
	/// on the row under the mouse. Cleared on the next press.
	block_click: bool,
	/// True after an arrow key moved the selection, until the mouse moves again. Hides the
	/// hover highlight meanwhile, so the row the pointer happens to rest on doesn't look
	/// selected.
	keyboard_nav: bool,
	/// Counts Tab presses; a new number restarts the focus line's fade.
	focus_flash: usize,
	/// True while the keyboard is on the playlist tabs instead of the rows: ←/→ then switch
	/// tab. Alt+W enters it; Down, Alt+S or a click on a row leaves it.
	tabs_focused: bool,
	/// The track row under the mouse, and when the mouse entered it; long titles, artists and
	/// albums in that row slide from this moment.
	hovered_row: Option<usize>,
	hover_started: Instant,
	/// When the keyboard cursor reached its row; a long name there slides from this moment.
	cursor_started: Instant,
	/// When the shown playlist's playing track last changed; a long title, artist or album on
	/// that row slides from this moment, even when the row is neither selected nor hovered.
	playing_row_started: Instant,
	/// The playlist tab under the mouse, if any.
	hovered_tab: Option<usize>,
	/// When the mouse entered the hovered tab; a long tab name there slides from this moment.
	tab_hover_started: Instant,
	/// When the shown tab was last activated; a long name on it slides from this moment.
	tab_activated: Instant,
	/// Raised to make the tab bar scroll to the shown tab (see [`Self::reveal_playlist`]).
	tab_reveal: u64,
	/// Opens the hovered tab after `HOVER_SWITCH_DELAY` while tracks are dragged over it.
	/// Setting this to `None` drops the `Task`, which cancels the timer.
	hover_switch: Option<Task<()>>,
	/// The playlist tab whose name is being edited in place, if any.
	renaming: Option<TabRename>,
	/// Where the whole view (tabs, header and list) was last drawn, in window pixels. Tracks
	/// dragged in from the library only drop when released inside it.
	bounds: Rc<Cell<Bounds<Pixels>>>,
	/// When the playing icon's pulse began; its color is worked out from the time since.
	pulse_started: Instant,
	/// Set whenever a pulsing icon (playing row or tab) is drawn. The pulse is redrawn only
	/// while this is set, so a pulse scrolled out of sight costs nothing.
	pulse_drawn: Cell<bool>,
	/// When the engine last reported the playback position ([`PositionTick`]). The pulse
	/// moves on those reports; the timer only steps in when they stop coming.
	last_tick: Instant,
	/// Backup for the pulse while music plays: redraws it every [`PULSE_STEP`] once no
	/// position report has come for [`PULSE_FALLBACK_AFTER`]. Setting this to `None` drops the
	/// `Task`, which stops the timer.
	pulse_timer: Option<Task<()>>,
}

/// A playlist name being edited in its tab.
struct TabRename {
	/// The playlist being renamed.
	playlist: usize,
	/// The text field drawn in the tab instead of the name.
	input: Entity<InputState>,
	/// Listeners for the field's Enter/Esc and for it losing focus. Dropping a `Subscription`
	/// stops its listener, so these end when the rename does.
	_subscriptions: Vec<Subscription>,
}

/// Width of the rename field for a name of `chars` characters, in pixels at normal size: roughly as wide as
/// the name, within sensible limits. The field scrolls if the name is longer.
fn rename_field_width(chars: usize) -> f32 {
	(chars as f32 * 7.5 + 24.0).clamp(100.0, 320.0)
}

/// How many times the playing track's (or the shown tab's) long text slides to its end and
/// back before resting. Those stay on screen for minutes, and every sliding step redraws the
/// whole list, so they stop after a few passes; a hover or the keyboard cursor slides on.
const RESTING_SLIDE_PASSES: u32 = 3;

/// When long text starts sliding, and how many times it slides before resting.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slide {
	started: Instant,
	/// `None`: slides for as long as it is drawn.
	passes: Option<u32>,
}

impl Slide {
	/// Slides for as long as it is drawn (hover, keyboard cursor).
	fn endless(started: Instant) -> Self {
		Self {
			started,
			passes: None,
		}
	}

	/// Slides [`RESTING_SLIDE_PASSES`] times, then rests (playing track, shown tab).
	fn limited(started: Instant) -> Self {
		Self {
			started,
			passes: Some(RESTING_SLIDE_PASSES),
		}
	}
}

/// When the name of playlist tab `index` starts sliding, if it should: from when the mouse
/// entered it while hovered, otherwise from when the shown tab was activated (a few passes
/// only). `None` when the tab is neither hovered nor shown, so its name just truncates.
fn tab_slide_started(
	hovered: Option<usize>,
	shown: usize,
	index: usize,
	hover_started: Instant,
	activated: Instant,
) -> Option<Slide> {
	if hovered == Some(index) {
		Some(Slide::endless(hover_started))
	} else if shown == index {
		Some(Slide::limited(activated))
	} else {
		None
	}
}

/// When the long text of a row starts sliding, if it should: from when the keyboard cursor
/// arrived if the cursor is on that row (`cursor_row`), otherwise from when the mouse entered
/// it while hovered (`hover_row`), otherwise from when the playing track started (a few passes
/// only). `None` when the row is none of those, so its text just truncates.
fn row_slide_started(
	cursor_row: Option<usize>,
	hover_row: Option<usize>,
	playing_row: Option<usize>,
	row: usize,
	cursor_started: Instant,
	hover_started: Instant,
	playing_started: Instant,
) -> Option<Slide> {
	if cursor_row == Some(row) {
		Some(Slide::endless(cursor_started))
	} else if hover_row == Some(row) {
		Some(Slide::endless(hover_started))
	} else if playing_row == Some(row) {
		Some(Slide::limited(playing_started))
	} else {
		None
	}
}

/// The name to keep after editing a playlist name to `typed`: the typed text without spaces
/// at either end, or `None` (keep the old name) if nothing is left.
fn new_playlist_name(typed: &str) -> Option<String> {
	let name = typed.trim();
	(!name.is_empty()).then(|| name.to_string())
}

/// Where dragged tracks would go if the mouse button were released now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropTarget {
	/// Into the shown playlist, in the gap above row `gap` (`gap` = row count: at the end).
	Gap(usize),
	/// Onto playlist tab `index`: to the end of that playlist.
	Tab(usize),
}

/// What a press on a track picked up.
#[derive(Debug, Clone)]
enum Picked {
	/// Rows of one of the playlists here.
	Rows {
		/// The playlist the rows were picked up from. It stays the same if another tab opens
		/// during the drag.
		playlist: usize,
		/// The rows that move if this becomes a drag, in order: the whole selection if the
		/// pressed row was selected, otherwise just the pressed row.
		rows: Vec<usize>,
		/// The row the mouse went down on; the see-through copy under the mouse shows this
		/// track.
		grabbed: usize,
		/// The app state's edit counter at the press. If the playlist changes during the drag
		/// (tracks added or removed), `rows` no longer point at the right tracks.
		edits: u64,
	},
	/// Tracks from the library, as file paths. These are added (never moved) wherever they
	/// are dropped.
	Library(Vec<PathBuf>),
}

/// One left press on a track (a row here, or a track in the library), which becomes a drag
/// once the mouse moves far enough. Positions are window coordinates in pixels.
#[derive(Debug, Clone)]
struct RowPress {
	/// What the press picked up.
	picked: Picked,
	/// Where the mouse was when the button went down.
	start_x: f32,
	start_y: f32,
	/// Where the mouse is now.
	mouse_x: f32,
	mouse_y: f32,
	/// Where in the grabbed row the mouse went down, from the row's top-left corner, so the
	/// copy stays held at that same spot instead of jumping to put its corner at the mouse.
	grab_x: f32,
	grab_y: f32,
	/// The list's width at the press; the copy is drawn as wide as a real row.
	row_width: f32,
	/// Whether the mouse has moved far enough for this to be a drag rather than a click.
	dragging: bool,
	/// When the list last scrolled by itself because the mouse was near its top or bottom.
	last_edge_scroll: Option<Instant>,
}

/// The parts of the app state the playlist view shows. If none of these changed, the view
/// doesn't need to redraw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DrawnState {
	active: usize,
	playlist_count: usize,
	edits: u64,
	playing_playlist: Option<usize>,
	playing_row: Option<usize>,
	left_row: Option<usize>,
	transport: Transport,
}

impl DrawnState {
	fn of(s: &AppState) -> Self {
		Self {
			active: s.session.active,
			playlist_count: s.session.playlists.len(),
			edits: s.edits(),
			playing_playlist: s.playing_playlist,
			playing_row: s.playing_row(s.session.active),
			left_row: s.left_row(s.session.active),
			transport: s.transport,
		}
	}
}

/// Whether playback just started in the shown playlist, going by what the view drew `before`
/// and what it will draw `after`: the shown playlist now has a playing (or paused) track, and
/// before it had none, or another playlist was the one playing. Moving on to the next track
/// in the same playlist doesn't count, so the list doesn't chase the music while browsing.
fn playback_started(before: &DrawnState, after: &DrawnState) -> bool {
	after.playing_row.is_some()
		&& (before.playing_row.is_none() || before.playing_playlist != after.playing_playlist)
}

/// One row's display text.
struct RowText {
	title: SharedString,
	artist: SharedString,
	album: SharedString,
	/// Disc and track number from the file's tags; empty when the tag is missing.
	disc: SharedString,
	track: SharedString,
	length: SharedString,
}

/// Display text for one playlist row: library tags if known, else the file and folder name.
fn row_text(s: &AppState, path: &std::path::Path) -> RowText {
	match s.track(path) {
		Some(t) => RowText {
			title: t.display_title().into(),
			artist: t.display_artist().to_string().into(),
			album: t.display_album().to_string().into(),
			disc: tag_number(t.disc_no),
			track: tag_number(t.track_no),
			length: if t.duration_ms > 0 {
				format::time(t.duration()).into()
			} else {
				"".into()
			},
		},
		None => RowText {
			title: path
				.file_stem()
				.map(|f| f.to_string_lossy().into_owned())
				.unwrap_or_default()
				.into(),
			artist: "".into(),
			album: path
				.parent()
				.and_then(|p| p.file_name())
				.map(|f| f.to_string_lossy().into_owned())
				.unwrap_or_default()
				.into(),
			disc: "".into(),
			track: "".into(),
			length: "".into(),
		},
	}
}

/// A disc or track number for its column: `3`, or empty when the file has no such tag.
fn tag_number(n: Option<u32>) -> SharedString {
	n.map(|n| n.to_string()).unwrap_or_default().into()
}

/// The columns in the sort menu, in the order the headers show them (left to right).
const SORT_MENU_COLUMNS: [Column; 7] = [
	Column::Number,
	Column::Disc,
	Column::Track,
	Column::Title,
	Column::Artist,
	Column::Album,
	Column::Length,
];

/// A column's entry in the sort menu, with an arrow if the playlist is sorted by it. Picking
/// the entry does what clicking the column's header does.
fn sort_menu_label(column: Column, sort: Option<(Column, bool)>) -> String {
	let name = match column {
		Column::Number => "Row number",
		Column::Title => "Title",
		Column::Artist => "Artist",
		Column::Album => "Release",
		Column::Disc => "Disc",
		Column::Track => "Track",
		Column::Length => "Length",
	};
	match sort {
		Some((c, true)) if c == column => format!("{name} ↑"),
		Some((c, false)) if c == column => format!("{name} ↓"),
		_ => name.to_string(),
	}
}

/// The sort after clicking `column`'s header. A new column starts ascending, a second click
/// makes it descending, and a third returns to unsorted (`None`).
fn next_sort(current: Option<(Column, bool)>, column: Column) -> Option<(Column, bool)> {
	match current {
		Some((c, true)) if c == column => Some((column, false)),
		Some((c, false)) if c == column => None,
		_ => Some((column, true)),
	}
}

/// The rearrange order that puts the `current` rows back in their `original` order. Rows added
/// since then keep their relative order at the end; rows removed since then are skipped. A
/// file listed twice is matched up occurrence by occurrence.
fn restore_order(original: &[PathBuf], current: &[PathBuf]) -> Vec<usize> {
	// Where each file sits now. Kept back to front, so `pop` hands out the first one.
	let mut rows_of: HashMap<&std::path::Path, Vec<usize>> = HashMap::new();
	for (row, path) in current.iter().enumerate().rev() {
		rows_of.entry(path.as_path()).or_default().push(row);
	}
	let mut used = vec![false; current.len()];
	let mut order = Vec::with_capacity(current.len());
	for path in original {
		if let Some(row) = rows_of.get_mut(path.as_path()).and_then(Vec::pop) {
			used[row] = true;
			order.push(row);
		}
	}
	order.extend((0..current.len()).filter(|&row| !used[row]));
	order
}

/// Sort key for the disc and track columns. The DISC column sorts by disc, then track, so each
/// disc stays in order; TRACK sorts by track, then disc. Missing numbers sort last.
fn number_sort_key(s: &AppState, path: &std::path::Path, column: Column) -> (u32, u32) {
	let Some(t) = s.track(path) else {
		return (u32::MAX, u32::MAX);
	};
	let disc = t.disc_no.unwrap_or(u32::MAX);
	let track = t.track_no.unwrap_or(u32::MAX);
	match column {
		Column::Track => (track, disc),
		_ => (disc, track),
	}
}

/// Sort key for the text columns: the lower-cased text, then disc and track number so equal
/// values keep album order. Files not in the library sort by their path.
fn text_sort_key(s: &AppState, path: &std::path::Path, column: Column) -> (String, u32, u32) {
	let Some(t) = s.track(path) else {
		return (path.to_string_lossy().to_lowercase(), 0, 0);
	};
	let text = match column {
		Column::Artist => t.display_artist().to_lowercase(),
		Column::Album => t.display_album().to_lowercase(),
		_ => t.display_title().to_lowercase(),
	};
	(text, t.disc_no.unwrap_or(0), t.track_no.unwrap_or(0))
}

/// A small right-aligned cell in the monospace font, for the disc, track and length columns.
fn number_cell(width: f32, text: SharedString, theme: &Theme) -> gpui::Div {
	div()
		.w(rems_from_px(width))
		.flex_shrink_0()
		.text_right()
		.text_sm()
		.font_family(theme.mono_font_family.clone())
		.text_color(theme.muted_foreground)
		.child(text)
}

/// How long one pulse of the playing tab's icon takes, from normal brightness up and back.
const MARKER_PULSE_PERIOD: Duration = Duration::from_millis(3200);
/// How far the icon moves at the top of a pulse: 0.0 is its normal color, 1.0 white on a dark
/// theme or black on a light one.
const MARKER_PULSE_PEAK: f32 = 1.0;

/// How far into a pulse the icon is at `progress` (0.0 = start of a cycle, 1.0 = end): 0.0 at
/// both ends of the cycle and 1.0 in the middle, easing smoothly between.
fn marker_pulse(progress: f32) -> f32 {
	(1.0 - (progress * std::f32::consts::TAU).cos()) / 2.0
}

/// `color` moved `amount` of the way towards white (0.0 = unchanged, 1.0 = white). Hue,
/// saturation and opacity stay as they were, so the color keeps its character as it brightens.
fn brighten(color: Hsla, amount: f32) -> Hsla {
	Hsla {
		l: color.l + (1.0 - color.l) * amount.clamp(0.0, 1.0),
		..color
	}
}

/// `color` moved `amount` of the way towards black (0.0 = unchanged, 1.0 = black), keeping hue,
/// saturation and opacity.
fn darken(color: Hsla, amount: f32) -> Hsla {
	Hsla {
		l: color.l * (1.0 - amount.clamp(0.0, 1.0)),
		..color
	}
}

/// The icon's color at `amount` of a pulse: it lights up on a dark theme, where brighter stands
/// out, and darkens on a light theme, where white would vanish into the background.
fn pulse_color(color: Hsla, amount: f32, dark_theme: bool) -> Hsla {
	if dark_theme {
		brighten(color, amount)
	} else {
		darken(color, amount)
	}
}

/// How often the pulse is redrawn while it shows (10 times a second). Redrawing on every
/// screen refresh instead (up to 144 times a second) rebuilt the whole playlist each time and
/// cost about a fifth of a CPU core while music played. Each redraw also redraws the views
/// around the playlist, so this is kept slow, with the slow [`MARKER_PULSE_PERIOD`] keeping
/// each step's color change small.
const PULSE_STEP: Duration = Duration::from_millis(100);

/// How long without a position report from the engine before the pulse timer takes over.
/// The engine reports about every 100 ms while playing, so this only happens when it stalls.
const PULSE_FALLBACK_AFTER: Duration = Duration::from_millis(250);

/// How far into a pulse cycle (0.0 up to 1.0) the icon is, `elapsed` after the pulsing began.
fn pulse_progress(elapsed: Duration) -> f32 {
	let period = MARKER_PULSE_PERIOD.as_secs_f32();
	(elapsed.as_secs_f32() % period) / period
}

/// Gives `element` the pulse's text color at `progress` (0.0 to 1.0) through a cycle: `color`
/// moved towards white (or black on a light theme) and back. The playlist view redraws it every
/// [`PULSE_STEP`] so it keeps moving.
fn pulsing<E: Styled>(element: E, color: Hsla, dark_theme: bool, progress: f32) -> E {
	let amount = MARKER_PULSE_PEAK * marker_pulse(progress);
	element.text_color(pulse_color(color, amount, dark_theme))
}

/// The icon a playlist tab shows in front of its name: only the playing playlist has one, and
/// it matches playback (play, pause or stop). Other playlists show nothing.
fn tab_marker(index: usize, playing: Option<usize>, transport: Transport) -> Option<IconName> {
	if playing != Some(index) {
		return None;
	}
	let icon = match transport {
		Transport::Playing => IconName::Play,
		Transport::Paused => IconName::Pause,
		Transport::Stopped => IconName::Square,
	};
	Some(icon)
}

/// Which gap between rows is nearest to `content_y`, a distance in pixels from the top of the
/// first row (so it doesn't change when the list scrolls). Rows are `row_height` pixels tall.
/// Gap 0 is above the first row and gap `row_count` is below the last one; positions outside
/// the list snap to those ends.
fn gap_at(content_y: f32, row_height: f32, row_count: usize) -> usize {
	(content_y / row_height)
		.round()
		.clamp(0.0, row_count as f32) as usize
}

/// Whether the mouse has moved far enough (`dx`, `dy` pixels) from where a press started for
/// it to become a drag. Rows here only move up and down, so for them only vertical movement
/// counts and a sideways wobble stays a click. Tracks from the library travel sideways to
/// reach the playlist, so for them movement in any direction counts.
fn moved_far_enough(from_library: bool, dx: f32, dy: f32) -> bool {
	let distance = if from_library { dx.hypot(dy) } else { dy.abs() };
	distance >= DRAG_THRESHOLD
}

/// Whether dropping `moved` (sorted row numbers) into `gap` would change the playlist. It
/// wouldn't if the rows are already side by side and the gap is just above, inside or just
/// below them.
fn drop_changes_order(moved: &[usize], gap: usize) -> bool {
	let (Some(&first), Some(&last)) = (moved.first(), moved.last()) else {
		return false;
	};
	let side_by_side = last - first + 1 == moved.len();
	!(side_by_side && first <= gap && gap <= last + 1)
}

/// The playlist order after dropping `moved` (sorted row numbers) into `gap`, in the form
/// `AppState::rearrange` takes: `order[new_row] = old_row`. The moved rows stay in their
/// order and land together where the gap was; the other rows keep theirs.
fn order_after_drop(row_count: usize, moved: &[usize], gap: usize) -> Vec<usize> {
	// One flag per row, so checking a row is instant even in a huge playlist.
	let mut is_moved = vec![false; row_count];
	for &row in moved {
		if let Some(flag) = is_moved.get_mut(row) {
			*flag = true;
		}
	}
	let gap = gap.min(row_count);
	let above = (0..gap).filter(|&r| !is_moved[r]);
	let below = (gap..row_count).filter(|&r| !is_moved[r]);
	above
		.chain(moved.iter().copied().filter(|&r| r < row_count))
		.chain(below)
		.collect()
}

/// The row the first moved track ends up on after `order_after_drop`: the gap, less the moved
/// rows that were above it (they no longer take up space there).
fn first_row_after_drop(moved: &[usize], gap: usize) -> usize {
	gap - moved.iter().filter(|&&r| r < gap).count()
}

impl PlaylistView {
	/// Height of a track row in window pixels, at the current magnification.
	fn row_height(&self) -> f32 {
		ROW_HEIGHT * self.magnification
	}

	pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
		// The app state changes about ten times a second while music plays (the playback
		// position), which this view doesn't show. Only redraw when something it shows changed.
		cx.observe(&state, |this, state, cx| {
			let active = state.read(cx).session.active;
			if active != this.shown {
				this.shown = active;
				// The name of the tab that just became shown slides from now on (if it
				// doesn't fit); every way of switching tabs goes through here.
				this.tab_activated = Instant::now();
				// The selection belongs to the old tab. A drag in progress carries on: it
				// remembers which playlist its rows came from.
				this.clear_selection();
				// So does the sort, and the order a third header click would restore.
				this.forget_sort();
				this.scroll_to_marked_row(cx);
			}
			let drawn = DrawnState::of(state.read(cx));
			// Playback just started in the shown playlist (e.g. a shuffled start on a random
			// track): bring the track that started into view if it is off screen.
			if playback_started(&this.drawn, &drawn) {
				this.scroll_to_marked_row(cx);
			}
			// The shown playlist's playing track changed: its long title, artist and album
			// slide from now on, whether or not the row is selected or hovered (see
			// `render_rows`).
			if drawn.playing_row != this.drawn.playing_row {
				this.playing_row_started = Instant::now();
			}
			// A playlist opened or closed: the renamed tab's position may now belong to another
			// playlist, so stop editing rather than rename the wrong one.
			if drawn.playlist_count != this.drawn.playlist_count {
				this.renaming = None;
			}
			if drawn != this.drawn {
				this.drawn = drawn;
				cx.notify();
			}
		})
		.detach();
		// Move the pulse on with each position report, so it is drawn in the same frame as the
		// seek bar rather than in frames of its own.
		cx.subscribe(&state, |this, _, _: &PositionTick, cx| {
			this.last_tick = Instant::now();
			if this.pulse_drawn.take() {
				cx.notify();
			}
		})
		.detach();
		Self {
			shown: state.read(cx).session.active,
			drawn: DrawnState::of(state.read(cx)),
			state,
			focus: cx.focus_handle(),
			magnification: 1.0,
			scroll: UniformListScrollHandle::new(),
			scrollbar_drag: Rc::new(Cell::new(false)),
			selection: BTreeSet::new(),
			anchor: None,
			cursor: None,
			sort: None,
			unsorted: None,
			sort_menu: None,
			press: None,
			block_click: false,
			keyboard_nav: false,
			focus_flash: 0,
			tabs_focused: false,
			hovered_row: None,
			hover_started: Instant::now(),
			cursor_started: Instant::now(),
			playing_row_started: Instant::now(),
			hovered_tab: None,
			tab_hover_started: Instant::now(),
			tab_activated: Instant::now(),
			tab_reveal: 0,
			hover_switch: None,
			renaming: None,
			bounds: Rc::new(Cell::new(Bounds::default())),
			pulse_started: Instant::now(),
			pulse_drawn: Cell::new(false),
			last_tick: Instant::now(),
			pulse_timer: None,
		}
	}

	/// Start editing the name of playlist `playlist` in its tab. The whole name is selected,
	/// so typing replaces it.
	pub fn start_rename(&mut self, playlist: usize, window: &mut Window, cx: &mut Context<Self>) {
		if self.renaming.as_ref().map(|r| r.playlist) == Some(playlist) {
			return;
		}
		// Save a rename still open on another tab first.
		self.finish_rename(true, window, cx);
		let Some(name) = self
			.state
			.read(cx)
			.session
			.playlists
			.get(playlist)
			.map(|p| p.name.clone())
		else {
			return;
		};
		let input = cx.new(|cx| {
			let mut input = InputState::new(cx);
			input.set_value(&name, cx);
			input.select_all(cx);
			input
		});
		let keys = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
			match event {
				// Redraw so the field's width follows the text.
				InputEvent::Change => cx.notify(),
				InputEvent::PressEnter { .. } => this.finish_rename(true, window, cx),
				InputEvent::Escape => this.finish_rename(false, window, cx),
			}
		});
		// Clicking anywhere else saves the name, like Enter.
		let focus = input.focus_handle(cx);
		let blur = cx.on_blur(&focus, window, |this, window, cx| {
			this.finish_rename(true, window, cx)
		});
		input.update(cx, |input, cx| input.focus(window, cx));
		self.renaming = Some(TabRename {
			playlist,
			input,
			_subscriptions: vec![keys, blur],
		});
		cx.notify();
	}

	/// Stop editing a playlist name, saving it if `save` is true. Does nothing if no name is
	/// being edited.
	fn finish_rename(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
		let Some(rename) = self.renaming.take() else {
			return;
		};
		let typed = rename.input.read(cx).value();
		if let (true, Some(name)) = (save, new_playlist_name(typed)) {
			update_state(&self.state, cx, |s| {
				s.rename_playlist(rename.playlist, name)
			});
		}
		// After Enter or Esc the keyboard goes back to the track list. After a click elsewhere
		// the field has already lost focus to whatever was clicked; leave it there.
		if rename.input.focus_handle(cx).is_focused(window) {
			window.focus(&self.focus, cx);
		}
		cx.notify();
	}

	fn clear_selection(&mut self) {
		self.selection.clear();
		self.anchor = None;
		self.cursor = None;
	}

	/// Put the keyboard cursor on `row` of the shown playlist, and remember it as the track last
	/// selected there, for Alt+S to come back to.
	fn set_cursor(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
		self.cursor = row;
		if let Some(row) = row {
			// Not `update_state`: nothing on screen shows this, so no redraw is needed.
			self.state.update(cx, |s, _| {
				s.remember_selected(s.session.active, row);
			});
		}
	}

	fn len(&self, cx: &App) -> usize {
		let s = self.state.read(cx);
		s.session
			.playlists
			.get(s.session.active)
			.map_or(0, |p| p.tracks.len())
	}

	/// Show tab `playlist`, forgetting the old tab's selection and sort straight away. The
	/// state observer in `new` would do that too, but only later, after the caller has
	/// already selected rows in the new tab, and it would wipe them. With `shown` updated
	/// here, the observer sees no tab change and leaves the new selection alone.
	fn open_tab(&mut self, playlist: usize, cx: &mut Context<Self>) {
		if playlist != self.shown {
			self.shown = playlist;
			self.clear_selection();
			self.forget_sort();
			self.scroll_to_marked_row(cx);
		}
		update_state(&self.state, cx, |s| s.session.active = playlist);
	}

	/// Bring the shown playlist's marked track into view, centred: the playing (or paused)
	/// track if it is the playing playlist, otherwise the track it was left on when another
	/// playlist started (see `AppState::left_row`). Called when switching tabs. Does nothing if
	/// that track is already on screen or the playlist has neither.
	fn scroll_to_marked_row(&self, cx: &App) {
		let s = self.state.read(cx);
		let row = s.playing_row(self.shown).or_else(|| s.left_row(self.shown));
		if let Some(row) = row {
			// Non-strict scrolling: GPUI leaves the list alone if the row is already visible.
			self.scroll.scroll_to_item(row, ScrollStrategy::Center);
		}
	}

	/// Show playlist `playlist` and bring it into view: its tab in the tab bar, and its
	/// playing (or paused) track in the list. Used by Shift+F in the playlists panel.
	pub fn reveal_playlist(&mut self, playlist: usize, cx: &mut Context<Self>) {
		self.open_tab(playlist, cx);
		self.tab_reveal += 1;
		self.scroll_to_marked_row(cx);
		cx.notify();
	}

	/// Open the playing playlist and select its playing track, scrolled into view. The tracks,
	/// not the tabs, have the keyboard afterwards, even if nothing is playing.
	pub fn scroll_to_playing(&mut self, cx: &mut Context<Self>) {
		let s = self.state.read(cx);
		if let Some(playing) = s.playing_playlist {
			let row = s.playing_row(playing);
			self.open_tab(playing, cx);
			if let Some(row) = row {
				self.scroll.scroll_to_item(row, ScrollStrategy::Center);
				self.selection = BTreeSet::from([row]);
				self.set_cursor(Some(row), cx);
				self.anchor = Some(row);
			}
		}
		self.tabs_focused = false;
		cx.notify();
	}

	// ----- Mouse -----

	fn click_row(
		&mut self,
		row: usize,
		event: &ClickEvent,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		// The release that ended a drag isn't a click on the row it happened over.
		if self.block_click {
			return;
		}
		window.focus(&self.focus, cx);
		let clicks = match event {
			ClickEvent::Mouse(m) => m.down.click_count,
			_ => 1,
		};
		if clicks >= 2 {
			let playlist = self.state.read(cx).session.active;
			update_state(&self.state, cx, |s| s.play_playlist(playlist, row));
			return;
		}
		let m = event.modifiers();
		if m.shift
			&& let Some(anchor) = self.anchor
		{
			let (a, b) = (anchor.min(row), anchor.max(row));
			if !m.control {
				self.selection.clear();
			}
			self.selection.extend(a..=b);
		} else if m.control {
			if !self.selection.remove(&row) {
				self.selection.insert(row);
			}
			self.anchor = Some(row);
		} else {
			self.selection = BTreeSet::from([row]);
			self.anchor = Some(row);
		}
		if self.cursor != Some(row) {
			self.cursor_started = Instant::now();
		}
		self.set_cursor(Some(row), cx);
		self.tabs_focused = false;
		cx.notify();
	}

	/// The left button went down on `row`. Remember it: if the mouse then moves far enough
	/// with the button held, the press becomes a drag (see `drag_to`).
	fn press_row(&mut self, row: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
		self.block_click = false;
		// Shift and Ctrl clicks change the selection; they never pick rows up.
		if event.modifiers.shift || event.modifiers.control {
			self.press = None;
			return;
		}
		// Grabbing a selected row moves the whole selection; any other row moves on its own.
		let rows = if self.selection.contains(&row) {
			self.selection.iter().copied().collect()
		} else {
			vec![row]
		};
		let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
		// The row's top-left corner on screen: the list's corner, moved down past the rows
		// above it and back up by however far the list is scrolled (the offset is negative).
		let handle = self.scroll.0.borrow().base_handle.clone();
		let view = handle.bounds();
		let row_left = f32::from(view.origin.x);
		let row_top = f32::from(view.origin.y)
			+ f32::from(handle.offset().y)
			+ row as f32 * self.row_height();
		self.press = Some(RowPress {
			picked: Picked::Rows {
				playlist: self.state.read(cx).session.active,
				rows,
				grabbed: row,
				edits: self.state.read(cx).edits(),
			},
			start_x: x,
			start_y: y,
			mouse_x: x,
			mouse_y: y,
			grab_x: x - row_left,
			grab_y: y - row_top,
			row_width: f32::from(view.size.width),
			dragging: false,
			last_edge_scroll: None,
		});
	}

	/// The left button went down on tracks in the library (`paths`, at window `position`).
	/// Like a press on a row here, it becomes a drag once the mouse moves far enough, and the
	/// tracks can then be dropped into the shown playlist or onto a tab.
	pub fn press_library_tracks(&mut self, paths: Vec<PathBuf>, position: Point<Pixels>) {
		let (x, y) = (f32::from(position.x), f32::from(position.y));
		self.block_click = false;
		self.press = Some(RowPress {
			picked: Picked::Library(paths),
			start_x: x,
			start_y: y,
			mouse_x: x,
			mouse_y: y,
			// Held near its left end, halfway down, so the card trails to the right of the
			// mouse, towards the playlist.
			grab_x: LIBRARY_GRAB_X * self.magnification,
			grab_y: self.row_height() / 2.0,
			row_width: LIBRARY_COPY_WIDTH * self.magnification,
			dragging: false,
			last_edge_scroll: None,
		});
	}

	/// The mouse moved to (`x`, `y`) (window pixels) with the left button held.
	fn drag_to(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
		let Some(press) = self.press.as_mut() else {
			return;
		};
		press.mouse_x = x;
		press.mouse_y = y;
		let from_library = matches!(press.picked, Picked::Library(_));
		if moved_far_enough(from_library, x - press.start_x, y - press.start_y) {
			press.dragging = true;
		}
		if press.dragging {
			// Redraw so the drop line and the track copy follow the mouse.
			cx.notify();
		}
	}

	/// The left button was released. If rows were being dragged, put them where they were
	/// dropped: moved within their playlist, or copied into another one (the original
	/// playlist keeps them), or moved there instead if `move_tracks` (Shift was held on
	/// release). Tracks dragged in from the library are added there.
	fn drop_rows(&mut self, move_tracks: bool, cx: &mut Context<Self>) {
		// Work out the target before the press is taken; it is part of the calculation.
		let target = self.drop_target(cx);
		self.hover_switch = None;
		let Some(press) = self.press.take() else {
			return;
		};
		if !press.dragging {
			// A plain click; the row's click handler deals with it.
			return;
		}
		self.block_click = true;
		cx.notify();
		let Some(target) = target else {
			return;
		};
		// `press` was taken out of `self` above, so its contents can be moved out here.
		let (playlist, rows, edits) = match press.picked {
			Picked::Library(paths) => {
				self.add_library_tracks(paths, target, cx);
				return;
			}
			Picked::Rows {
				playlist,
				rows,
				edits,
				..
			} => (playlist, rows, edits),
		};
		// If tracks were added or removed, or tabs opened or closed, during the drag, the
		// remembered rows are stale.
		if edits != self.state.read(cx).edits() {
			return;
		}
		let shown = self.state.read(cx).session.active;
		match target {
			DropTarget::Gap(gap) if shown == playlist => {
				self.reorder_rows(&rows, gap, cx);
			}
			DropTarget::Gap(gap) => {
				self.transfer_rows(playlist, &rows, shown, Some(gap), move_tracks, cx);
			}
			DropTarget::Tab(tab) => {
				self.transfer_rows(playlist, &rows, tab, None, move_tracks, cx);
			}
		}
	}

	/// Add tracks dragged in from the library where they were dropped: into the shown
	/// playlist at a gap (making a playlist first if there are none), or to the end of the
	/// playlist whose tab they were dropped on. Tracks added to the shown playlist become the
	/// selection.
	fn add_library_tracks(
		&mut self,
		paths: Vec<PathBuf>,
		target: DropTarget,
		cx: &mut Context<Self>,
	) {
		let count = paths.len();
		let (to, first) = update_state(&self.state, cx, |s| {
			let (to, at) = match target {
				DropTarget::Gap(gap) => (s.active_or_new_playlist(LIBRARY_PLAYLIST), Some(gap)),
				DropTarget::Tab(tab) => (tab, None),
			};
			(to, s.insert_library_tracks(to, at, paths))
		});
		if to == self.state.read(cx).session.active {
			self.select_range(first, count, cx);
		}
	}

	/// Move `rows` of the shown playlist to `gap` within it, and keep them selected.
	fn reorder_rows(&mut self, rows: &[usize], gap: usize, cx: &mut Context<Self>) {
		let order = order_after_drop(self.len(cx), rows, gap);
		let first = first_row_after_drop(rows, gap);
		let playlist = self.state.read(cx).session.active;
		update_state(&self.state, cx, |s| s.rearrange(playlist, &order));
		// Rows moved by hand are no longer in sorted order, and the new order is the one to keep.
		self.forget_sort();
		self.select_range(first, rows.len(), cx);
	}

	/// Copy `rows` of playlist `from` into playlist `to` at row `at` (or the end), so `from`
	/// keeps them; with `move_tracks`, they leave `from` instead. If `to` is the shown
	/// playlist, the new tracks become the selection.
	fn transfer_rows(
		&mut self,
		from: usize,
		rows: &[usize],
		to: usize,
		at: Option<usize>,
		move_tracks: bool,
		cx: &mut Context<Self>,
	) {
		let first = self.state.update(cx, |s, cx| {
			cx.notify();
			s.transfer_rows(from, rows, to, at, !move_tracks)
		});
		let shown = self.state.read(cx).session.active;
		if let Some(first) = first
			&& to == shown
		{
			self.select_range(first, rows.len(), cx);
		} else if shown == from && move_tracks {
			// The selected rows just left this playlist.
			self.clear_selection();
		}
	}

	/// Select `count` rows starting at `first`, with the keyboard cursor on the first.
	fn select_range(&mut self, first: usize, count: usize, cx: &mut Context<Self>) {
		self.selection = (first..first + count).collect();
		self.anchor = Some(first);
		self.set_cursor(Some(first), cx);
	}

	/// The mouse entered or left a playlist tab. While tracks are dragged over another
	/// playlist's tab, open that playlist after a short wait, so they can be dropped into it.
	fn hover_tab(&mut self, hover: TabHover, cx: &mut Context<Self>) {
		let TabHover { index, hovered } = hover;
		if hovered {
			self.hovered_tab = Some(index);
			// A long tab name under the mouse slides from now on.
			self.tab_hover_started = Instant::now();
			self.hover_switch = None;
			let dragging = self.press.as_ref().is_some_and(|p| p.dragging);
			if dragging && index != self.state.read(cx).session.active {
				// `spawn` runs this in the background; `this` is a weak handle, so a closed
				// window isn't kept alive by the timer. Replacing or clearing `hover_switch`
				// drops the task, which cancels it.
				self.hover_switch = Some(cx.spawn(async move |this, cx| {
					cx.background_executor().timer(HOVER_SWITCH_DELAY).await;
					let _ = this.update(cx, |this, cx| this.open_tab_while_dragging(index, cx));
				}));
			}
		} else if self.hovered_tab == Some(index) {
			// Only forget the tab if it's the one we were on: when the mouse crosses from one
			// tab straight to the next, the "entered" event can arrive before the "left" one.
			self.hovered_tab = None;
			self.hover_switch = None;
		}
		// Redraw so the close button follows the mouse (and, while dragging, so the drop line
		// moves between the list and the tab).
		cx.notify();
	}

	/// The hover timer ran out: show playlist `index` if tracks are still being dragged over it.
	fn open_tab_while_dragging(&mut self, index: usize, cx: &mut Context<Self>) {
		self.hover_switch = None;
		let dragging = self.press.as_ref().is_some_and(|p| p.dragging);
		if !dragging || self.hovered_tab != Some(index) {
			return;
		}
		self.state.update(cx, |s, cx| {
			if index < s.session.playlists.len() {
				s.session.active = index;
				cx.notify();
			}
		});
	}

	/// The gap between rows nearest to window position `mouse_y`, or `None` if the list hasn't
	/// been drawn yet.
	fn gap_under(&self, mouse_y: f32, cx: &App) -> Option<usize> {
		// An empty playlist draws a hint instead of the list; the only place to drop is row 0.
		let row_count = self.len(cx);
		if row_count == 0 {
			return Some(0);
		}
		// `base_handle` is the list's scroll position and on-screen area. Cloning it only
		// copies a pointer to the shared state, and lets go of the `borrow()` straight away.
		let handle = self.scroll.0.borrow().base_handle.clone();
		let view = handle.bounds();
		if view.size.height <= px(0.) {
			return None;
		}
		// The scroll offset is 0 at the top and negative further down, so subtracting it adds
		// the height of the rows scrolled out of sight above.
		let content_y = mouse_y - f32::from(view.origin.y) - f32::from(handle.offset().y);
		Some(gap_at(content_y, self.row_height(), row_count))
	}

	/// Where the dragged rows would go if released now, or `None` when nothing is being
	/// dragged or dropping wouldn't change anything.
	fn drop_target(&self, cx: &App) -> Option<DropTarget> {
		let press = self.press.as_ref().filter(|p| p.dragging)?;
		let (playlist, rows) = match &press.picked {
			Picked::Rows { playlist, rows, .. } => (*playlist, rows),
			Picked::Library(_) => return self.library_drop_target(press, cx),
		};
		// Over a tab, the rows go to that playlist; its own tab is not a target.
		if let Some(tab) = self.hovered_tab {
			return (tab != playlist).then_some(DropTarget::Tab(tab));
		}
		let gap = self.gap_under(press.mouse_y, cx)?;
		let shown = self.state.read(cx).session.active;
		// Into another playlist, every gap is a change.
		let changes = shown != playlist || drop_changes_order(rows, gap);
		changes.then_some(DropTarget::Gap(gap))
	}

	/// Where tracks dragged in from the library would go if released now: onto the tab under
	/// the mouse (any tab, the shown one included), or into the gap under the mouse. Unlike
	/// rows from here, they only drop while the mouse is over this view, so letting go back
	/// over the library adds nothing.
	fn library_drop_target(&self, press: &RowPress, cx: &App) -> Option<DropTarget> {
		if let Some(tab) = self.hovered_tab {
			return Some(DropTarget::Tab(tab));
		}
		let mouse = point(px(press.mouse_x), px(press.mouse_y));
		if !self.bounds.get().contains(&mouse) {
			return None;
		}
		self.gap_under(press.mouse_y, cx).map(DropTarget::Gap)
	}

	/// Keeps the playing icon's pulse moving when position reports stop coming (say, a slow
	/// file from a network share): while music plays, a timer checks every [`PULSE_STEP`] and
	/// redraws the view if no report came for [`PULSE_FALLBACK_AFTER`] and a pulsing icon was
	/// drawn since the last redraw. Normally the reports move the pulse (see [`Self::new`]).
	/// Stops the timer when playback pauses or stops.
	fn keep_pulsing(&mut self, cx: &mut Context<Self>) {
		if self.state.read(cx).transport != Transport::Playing {
			self.pulse_timer = None;
			return;
		}
		if self.pulse_timer.is_some() {
			return;
		}
		self.pulse_timer = Some(cx.spawn(async move |this, cx| {
			loop {
				cx.background_executor().timer(PULSE_STEP).await;
				let alive = this.update(cx, |this, cx| {
					if this.last_tick.elapsed() >= PULSE_FALLBACK_AFTER && this.pulse_drawn.take() {
						cx.notify();
					}
				});
				if alive.is_err() {
					break; // the view is gone
				}
			}
		}));
	}

	/// While rows are dragged with the mouse near the top or bottom of the list (or past it),
	/// scroll the list that way. Returns true if it should run again next frame.
	fn edge_scroll(&mut self) -> bool {
		let Some(press) = self.press.as_mut().filter(|p| p.dragging) else {
			return false;
		};
		let handle = self.scroll.0.borrow().base_handle.clone();
		let view = handle.bounds();
		// Tracks from the library only scroll the list once the mouse is above or below it,
		// not while they are still being carried over from the library beside it.
		let left = f32::from(view.origin.x);
		let beside_list = press.mouse_x < left || press.mouse_x > left + f32::from(view.size.width);
		if matches!(press.picked, Picked::Library(_)) && beside_list {
			press.last_edge_scroll = None;
			return false;
		}
		let top = f32::from(view.origin.y);
		let speed = edge_scroll_speed(press.mouse_y, top, top + f32::from(view.size.height));
		if speed == 0.0 {
			press.last_edge_scroll = None;
			return false;
		}
		// The first frame only starts the clock; after that, move by the time that passed, so
		// the speed is the same at any refresh rate.
		let now = Instant::now();
		let seconds = press
			.last_edge_scroll
			.map_or(0.0, |last| now.duration_since(last).as_secs_f32())
			.min(MAX_EDGE_SCROLL_STEP);
		press.last_edge_scroll = Some(now);
		let offset = handle.offset();
		let before = f32::from(offset.y);
		let max_scroll = f32::from(handle.max_offset().y);
		let y = scrolled_by(before, speed * seconds, max_scroll);
		handle.set_offset(point(offset.x, px(y)));
		y != before || seconds == 0.0
	}

	/// Clicking a header cycles: ascending, descending, then back to the order before sorting.
	fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
		let s = self.state.read(cx);
		let playlist = s.session.active;
		let Some(p) = s.session.playlists.get(playlist) else {
			return;
		};
		let next = next_sort(self.sort, column);
		// Remember the order from before the first sort; switching columns keeps it.
		if self.sort.is_none() {
			self.unsorted = Some(p.tracks.clone());
		}
		self.sort = next;
		let Some((column, ascending)) = next else {
			let original = self.unsorted.take().unwrap_or_default();
			let order = restore_order(&original, &p.tracks);
			update_state(&self.state, cx, |s| s.rearrange(playlist, &order));
			self.clear_selection();
			return;
		};
		let mut order: Vec<usize> = (0..p.tracks.len()).collect();
		match column {
			// Rows are already in number order; only the direction changes below.
			Column::Number => {}
			Column::Length => {
				order.sort_by_key(|&i| s.track(&p.tracks[i]).map_or(0, |t| t.duration_ms));
			}
			Column::Title | Column::Artist | Column::Album => {
				order.sort_by_cached_key(|&i| text_sort_key(s, &p.tracks[i], column));
			}
			Column::Disc | Column::Track => {
				order.sort_by_key(|&i| number_sort_key(s, &p.tracks[i], column));
			}
		}
		if !ascending {
			order.reverse();
		}
		update_state(&self.state, cx, |s| s.rearrange(playlist, &order));
		self.clear_selection();
	}

	/// Alt+O: open a menu of the columns under the headers. Picking one sorts like clicking its
	/// header (again for the other direction); "Original order" undoes the sort.
	fn open_sort_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.sort_menu.is_some() || self.len(cx) == 0 {
			return;
		}
		let view = cx.entity().downgrade();
		let sort = self.sort;
		let menu = open_menu(true, window, cx, move |menu, _, _| {
			let menu = SORT_MENU_COLUMNS.into_iter().fold(menu, |menu, column| {
				let view = view.clone();
				menu.item(
					PopupMenuItem::new(sort_menu_label(column, sort))
						.checked(sort.is_some_and(|(c, _)| c == column))
						.on_click(move |_, cx| {
							view.update(cx, |this, cx| this.sort_by(column, cx)).ok();
						}),
				)
			});
			match sort {
				Some((column, _)) => {
					menu.separator()
						.item(PopupMenuItem::new("Original order").on_click(move |_, cx| {
							view.update(cx, |this, cx| this.restore_unsorted(column, cx))
								.ok();
						}))
				}
				None => menu,
			}
		});
		let closed = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
			this.sort_menu = None;
			cx.notify();
		});
		self.sort_menu = Some((menu, closed));
		cx.notify();
	}

	/// Put the playlist back in the order it had before sorting by `column`.
	fn restore_unsorted(&mut self, column: Column, cx: &mut Context<Self>) {
		// Sorting cycles ascending, descending, unsorted; from descending, one more step
		// is the original order.
		if self.sort == Some((column, true)) {
			self.sort = Some((column, false));
		}
		self.sort_by(column, cx);
	}

	/// Alt+Q / Alt+E: move the selected tracks to the end of the playlist on the left or right
	/// (nothing at either end). The view stays on this playlist.
	fn move_tracks_to_neighbour(&mut self, right: bool, cx: &mut Context<Self>) {
		if self.selection.is_empty() {
			return;
		}
		let s = self.state.read(cx);
		let from = s.session.active;
		let Some(to) = neighbour_tab(from, s.session.playlists.len(), right) else {
			return;
		};
		let rows: Vec<usize> = self.selection.iter().copied().collect();
		update_state(&self.state, cx, |s| {
			s.transfer_rows(from, &rows, to, None, false);
		});
		self.clear_selection();
	}

	/// Drop the sort arrow and the remembered unsorted order.
	fn forget_sort(&mut self) {
		self.sort = None;
		self.unsorted = None;
	}

	// ----- Keyboard -----

	fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
		// Up on the tabs stays there; Down goes back to the first row.
		if self.tabs_focused {
			if delta < 0 {
				return;
			}
			self.tabs_focused = false;
			cx.notify();
		}
		let previous = self.cursor;
		let Some(row) = step_row(previous, delta, self.len(cx)) else {
			return;
		};
		if extend {
			let anchor = *self.anchor.get_or_insert(row);
			self.selection = (anchor.min(row)..=anchor.max(row)).collect();
		} else {
			self.selection = BTreeSet::from([row]);
			self.anchor = Some(row);
		}
		if self.cursor != Some(row) {
			self.cursor_started = Instant::now();
		}
		self.set_cursor(Some(row), cx);
		self.keyboard_nav = true;
		// Looping round scrolls the other way from the key pressed, so compare the rows.
		let moving_up = previous.is_some_and(|before| row < before);
		self.scroll.scroll_to_item(row, follow_strategy(moving_up));
		cx.notify();
	}

	/// Alt+W: put the keyboard on the playlist tabs, if they're shown. The selection is
	/// cleared so Enter and Delete can't act on a row while the tabs have the keyboard.
	pub fn focus_tabs(&mut self, cx: &mut Context<Self>) {
		let s = self.state.read(cx);
		if !s.settings.show_playlist_tabs || s.session.playlists.is_empty() || self.tabs_focused {
			return;
		}
		self.clear_selection();
		self.tabs_focused = true;
		cx.notify();
	}

	/// Alt+S: go from the tabs back to the track last selected in this playlist, scrolled into
	/// view, or to the first track if there is none. Does nothing on the tracks.
	fn leave_tabs(&mut self, cx: &mut Context<Self>) {
		if !self.tabs_focused {
			return;
		}
		let s = self.state.read(cx);
		let Some(row) = s.last_selected_row(s.session.active) else {
			self.move_cursor(1, false, cx);
			return;
		};
		self.tabs_focused = false;
		self.selection = BTreeSet::from([row]);
		self.anchor = Some(row);
		self.cursor_started = Instant::now();
		self.set_cursor(Some(row), cx);
		self.keyboard_nav = true;
		// GPUI leaves the list alone if the row is already visible.
		self.scroll.scroll_to_item(row, ScrollStrategy::Center);
		cx.notify();
	}

	/// ←/→ while the tabs have the keyboard: open the previous or next playlist (both loop round
	/// past either end). Anywhere else the key isn't ours, so it carries on to its usual job
	/// (seeking).
	fn step_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
		if !self.tabs_focused {
			cx.propagate();
			return;
		}
		let (active, count) = {
			let s = self.state.read(cx);
			(s.session.active, s.session.playlists.len())
		};
		// Past either end, loop round to the other. `%` gives the remainder, so `count % count`
		// is 0 (last tab → first); stepping back adds `count` first so 0 - 1 can't go below zero.
		let count = count.max(1);
		let next = if forward {
			(active + 1) % count
		} else {
			(active + count - 1) % count
		};
		update_state(&self.state, cx, |s| s.session.active = next);
	}

	fn play_selected(&mut self, _: &PlaySelected, _: &mut Window, cx: &mut Context<Self>) {
		let Some(row) = self.cursor.or(self.selection.first().copied()) else {
			return;
		};
		let playlist = self.state.read(cx).session.active;
		update_state(&self.state, cx, |s| s.play_playlist(playlist, row));
	}

	fn remove_selected(&mut self, _: &RemoveSelected, _: &mut Window, cx: &mut Context<Self>) {
		// With the keyboard on the tabs, Delete closes the selected playlist (Ctrl+Shift+T
		// brings it back). The tabs keep the keyboard, so Delete can close several in a row.
		if self.tabs_focused {
			let active = self.state.read(cx).session.active;
			update_state(&self.state, cx, |s| s.close_playlist(active));
			if self.state.read(cx).session.playlists.is_empty() {
				self.tabs_focused = false;
			}
			return;
		}
		if self.selection.is_empty() {
			return;
		}
		let rows: Vec<usize> = self.selection.iter().copied().collect();
		let playlist = self.state.read(cx).session.active;
		update_state(&self.state, cx, |s| s.remove_rows(playlist, &rows));
		// Keep a cursor near where the removed rows were.
		let next = rows[0].min(self.len(cx).saturating_sub(1));
		self.selection = if self.len(cx) > 0 {
			BTreeSet::from([next])
		} else {
			BTreeSet::new()
		};
		self.set_cursor(self.selection.first().copied(), cx);
		self.anchor = self.cursor;
	}

	/// Ctrl+Z: undo the last removal, paste or moved playlist.
	fn undo_edit(&mut self, _: &UndoRemove, _: &mut Window, cx: &mut Context<Self>) {
		self.undo(cx);
	}

	/// Ctrl+Shift+Z: redo the last undone step.
	fn redo_edit(&mut self, _: &RedoRemove, _: &mut Window, cx: &mut Context<Self>) {
		self.redo(cx);
	}

	/// Undo the last step and show what changed. Public so Ctrl+Z also works while the
	/// keyboard is on the playlists panel.
	pub fn undo(&mut self, cx: &mut Context<Self>) {
		let changed = update_state(&self.state, cx, |s| s.undo_edit());
		self.show_rows_changed(changed, cx);
	}

	/// Redo the last undone step and show what changed (see [`Self::undo`]).
	pub fn redo(&mut self, cx: &mut Context<Self>) {
		let changed = update_state(&self.state, cx, |s| s.redo_edit());
		self.show_rows_changed(changed, cx);
	}

	/// After an undo or redo: open the playlist it changed (it may be another tab), then select
	/// the tracks that came back, or put the cursor where the removed ones were. For a deleted,
	/// restored or moved playlist, the state has already picked the tab to show.
	fn show_rows_changed(&mut self, changed: Option<RowsChanged>, cx: &mut Context<Self>) {
		let Some(changed) = changed else {
			return;
		};
		let playlist = match &changed {
			RowsChanged::Added { playlist, .. } | RowsChanged::Removed { playlist, .. } => {
				*playlist
			}
			RowsChanged::Tabs { shown } => *shown,
		};
		update_state(&self.state, cx, |s| s.session.active = playlist);
		match changed {
			// The tab observer in `new` clears the selection if another tab is now shown.
			RowsChanged::Tabs { .. } => return,
			RowsChanged::Added { rows, .. } => {
				self.selection = rows.iter().copied().collect();
				self.set_cursor(rows.first().copied(), cx);
			}
			RowsChanged::Removed { first, .. } => {
				// Same cursor rule as a normal removal.
				let len = self.len(cx);
				self.selection = if len > 0 {
					BTreeSet::from([first.min(len - 1)])
				} else {
					BTreeSet::new()
				};
				self.set_cursor(self.selection.first().copied(), cx);
			}
		}
		self.anchor = self.cursor;
	}

	/// Ctrl+C: remember the selected tracks, for Ctrl+V in this or another playlist, and say
	/// how many were copied in a notification (the list itself doesn't change).
	fn copy_tracks(&mut self, _: &CopyTracks, window: &mut Window, cx: &mut Context<Self>) {
		if self.selection.is_empty() {
			return;
		}
		let rows: Vec<usize> = self.selection.iter().copied().collect();
		let playlist = self.state.read(cx).session.active;
		// Nothing on screen changes, so there's no need to redraw.
		let count = self.state.update(cx, |s, _| s.copy_rows(playlist, &rows));
		if count > 0 {
			window.push_notification(Notification::info(copied_note(count)), cx);
		}
	}

	/// Ctrl+V: add the copied tracks just below the selection (at the end if nothing is
	/// selected), then select them.
	fn paste_tracks(&mut self, _: &PasteTracks, _: &mut Window, cx: &mut Context<Self>) {
		let at = self.selection.last().map(|&row| row + 1);
		let playlist = self.state.read(cx).session.active;
		let Some((first, count)) = update_state(&self.state, cx, |s| s.paste_tracks(playlist, at))
		else {
			return;
		};
		// Rows added by hand break the sorted order, as moving them does.
		self.forget_sort();
		self.select_range(first, count, cx);
		self.keyboard_nav = true;
		self.scroll.scroll_to_item(first, follow_strategy(false));
	}

	fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
		self.selection = (0..self.len(cx)).collect();
		cx.notify();
	}

	/// Move the selected rows up or down by one, keeping them selected.
	fn move_selection(&mut self, up: bool, cx: &mut Context<Self>) {
		let len = self.len(cx);
		if self.selection.is_empty()
			|| (up && self.selection.first() == Some(&0))
			|| (!up && self.selection.last() == Some(&(len - 1)))
		{
			return;
		}
		let mut order: Vec<usize> = (0..len).collect();
		let rows: Vec<usize> = self.selection.iter().copied().collect();
		if up {
			for &r in &rows {
				order.swap(r - 1, r);
			}
		} else {
			for &r in rows.iter().rev() {
				order.swap(r, r + 1);
			}
		}
		let playlist = self.state.read(cx).session.active;
		update_state(&self.state, cx, |s| s.rearrange(playlist, &order));
		let shift = |r: usize| if up { r - 1 } else { r + 1 };
		self.selection = rows.iter().map(|&r| shift(r)).collect();
		self.set_cursor(self.cursor.map(shift), cx);
		self.anchor = self.anchor.map(shift);
		if let Some(c) = self.cursor {
			self.scroll.scroll_to_item(c, follow_strategy(up));
		}
	}

	// ----- Rendering -----

	fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let s = self.state.read(cx);
		let playing = s.playing_playlist;
		let transport = s.transport;
		let active = s.session.active;
		let primary = cx.theme().primary;
		// The tab's play, pause or stop icon dims halfway while music isn't playing, like the
		// playing row's icon.
		let marker_color = if transport == Transport::Playing {
			primary
		} else {
			half_lit(primary, cx.theme().muted_foreground)
		};
		let dark = cx.theme().dark;
		let pulse = pulse_progress(self.pulse_started.elapsed());
		// The tab itself lightens on hover, so the close button darkens instead; a ghost button's
		// own hover color is the same as the tab's and would vanish against it.
		let close_button_colors = ButtonCustomVariant::new()
			.foreground(cx.theme().foreground)
			.hover(black().opacity(0.25))
			.active(black().opacity(0.4));
		let tabs: Vec<Tab> = s
			.session
			.playlists
			.iter()
			.enumerate()
			.map(|(i, p)| {
				let close = Button::new(("close-tab", i))
					.icon(IconName::Close)
					.custom(close_button_colors)
					.xsmall()
					// Pressing the close button shouldn't also pick up the tab for dragging.
					.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
					.on_click(cx.listener(move |this, _, _, cx| {
						cx.stop_propagation();
						update_state(&this.state, cx, |s| s.close_playlist(i));
					}));
				// A fixed-size box for the marker icon. Tabs with no marker get no box at all, so
				// they don't carry empty space before the label. The icons are drawn with about
				// 3 px of blank margin inside their box, so pull the box 3 px left to line the
				// visible shape up with where the label starts on the other tabs.
				// The playing tab's icon pulses (lighter, or darker on a light theme) while another tab is showing, so you
				// can spot where the music comes from. On the shown tab, or while paused or
				// stopped, it stays steady.
				let pulses = i != active && transport == Transport::Playing;
				let marker = tab_marker(i, playing, transport).map(|icon| {
					let marker = h_flex()
						.id(("tab-marker", i))
						.ml(px(-3.))
						.size_4()
						.justify_center()
						.text_color(marker_color)
						.child(icon);
					if pulses {
						self.pulse_drawn.set(true);
						pulsing(marker, primary, dark, pulse).into_any_element()
					} else {
						marker.into_any_element()
					}
				});
				// The button has its own padding, so pull it 6 px towards the tab's right edge to
				// sit as far from that edge as the marker does from the left.
				let close = div().mr(px(-6.)).child(close);
				let tab = match marker {
					Some(marker) => Tab::new().prefix(marker),
					None => Tab::new(),
				};
				match self.renaming.as_ref().filter(|r| r.playlist == i) {
					// No close button while renaming: it sits beside the field's own clear
					// button and is too easy to mistake for it.
					Some(rename) => {
						let chars = rename.input.read(cx).value().chars().count();
						tab.label_element(
							div()
								.w(rems_from_px(rename_field_width(chars)))
								// Pressing in the field places the cursor; it shouldn't also
								// pick up the tab for dragging or count as a click on the tab.
								.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
								.child(Input::new(&rename.input).small()),
						)
					}
					None => {
						// A name too long for a squeezed tab slides while the tab is hovered or
						// shown, like a long track title does; otherwise it truncates. Only the
						// sliding name is wrapped: a plain one keeps the ellipsis.
						let name = p.name.clone();
						let label = match tab_slide_started(
							self.hovered_tab,
							active,
							i,
							self.tab_hover_started,
							self.tab_activated,
						) {
							Some(slide) => marquee(
								("tab-marquee", i),
								div().flex_shrink_0().whitespace_nowrap().child(name),
								slide.started,
							)
							.passes(slide.passes)
							.into_any_element(),
							None => div()
								// The tab is only as wide as this name (capped), so the
								// close button already sits at its right edge. The name
								// is left-aligned: a name longer than the cap truncates
								// from its end, so the start stays visible.
								.min_w_0()
								.truncate()
								.child(name)
								.into_any_element(),
						};
						tab.label_element(label).suffix(close)
					}
				}
			})
			.collect();
		TabBar::new("playlist-tabs")
			.selected_index(s.session.active)
			.reveal(self.tab_reveal)
			.focused(self.tabs_focused)
			.children(tabs)
			.on_click(cx.listener(|this, index: &usize, _, cx| {
				let index = *index;
				update_state(&this.state, cx, |s| s.session.active = index);
			}))
			// Double-clicking a tab's name edits it in place.
			.on_double_click(cx.listener(|this, index: &usize, window, cx| {
				this.start_rename(*index, window, cx);
			}))
			// Double-clicking the empty space around the name opens the tab and plays it from
			// where it was last playing (or from the top if it never played).
			.on_double_click_blank(cx.listener(|this, index: &usize, _, cx| {
				let index = *index;
				update_state(&this.state, cx, |s| {
					s.session.active = index;
					s.play_playlist_from_last_played(index);
				});
			}))
			// Dragging a tab moves the playlist to where it was dropped.
			.on_reorder(cx.listener(|this, tab_move: &TabMove, _, cx| {
				let TabMove { from, to } = *tab_move;
				// The shown playlist may change position but is still the same playlist, so
				// follow it; otherwise the selection would be cleared as if the tab changed.
				this.shown = index_after_move(this.shown, from, to);
				if let Some(rename) = this.renaming.as_mut() {
					rename.playlist = index_after_move(rename.playlist, from, to);
				}
				update_state(&this.state, cx, |s| s.move_playlist(from, to));
			}))
			// Dragged tracks: hovering a tab opens it, and the tab they'd be dropped on is marked.
			.on_hover(cx.listener(|this, hover: &TabHover, _, cx| this.hover_tab(*hover, cx)))
			.drop_target(match self.drop_target(cx) {
				Some(DropTarget::Tab(tab)) => Some(tab),
				_ => None,
			})
			// Middle-clicking a tab closes it, just like its close button.
			.on_middle_click(cx.listener(|this, index: &usize, _, cx| {
				let index = *index;
				update_state(&this.state, cx, |s| s.close_playlist(index));
			}))
			.suffix(
				Button::new("new-playlist")
					.icon(IconName::Plus)
					.ghost()
					.small()
					.tooltip_for_action("New playlist", &NewPlaylist, CONTEXT)
					.on_click(cx.listener(|this, _, _, cx| {
						update_state(&this.state, cx, |s| s.new_numbered_playlist());
					})),
			)
	}

	fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let sort = self.sort;
		let show_position = self.state.read(cx).settings.show_position_column;
		let header =
			|id: &'static str, label: &'static str, column: Column, cx: &mut Context<Self>| {
				let arrow = match sort {
					Some((c, true)) if c == column => Some("↑"),
					Some((c, false)) if c == column => Some("↓"),
					_ => None,
				};
				// The sort arrow hangs just past the label's right edge, outside the layout, so
				// showing or hiding it never moves the label. Right-aligned headers use
				// `justify_end` rather than `text_right`: with no wrapping, GPUI's text alignment
				// moved the label sideways when hovering changed its color.
				let label = div().relative().child(label).when_some(arrow, |d, arrow| {
					d.child(
						div()
							.absolute()
							.top_0()
							.left(relative(1.0))
							.pl_0p5()
							.child(arrow),
					)
				});
				div()
					.id(id)
					// A flex row sizes the label box to its text (instead of stretching it across
					// the column), so the arrow lands right after the label in every column.
					.flex()
					.cursor_pointer()
					.whitespace_nowrap()
					.hover(|d| d.text_color(cx.theme().foreground))
					.child(label)
					.on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
			};
		h_flex()
			.h(rems_from_px(26.))
			.px_3()
			.gap_3()
			.flex_shrink_0()
			.text_xs()
			.font_weight(FontWeight::MEDIUM)
			.text_color(theme.table_head_foreground)
			.bg(theme.table_head)
			.border_b_1()
			.border_color(theme.border)
			.when(show_position, |row| {
				row.child(
					header("h-num", "#", Column::Number, cx)
						.w(rems_from_px(40.))
						.flex_shrink_0()
						.justify_end(),
				)
			})
			.child(
				header("h-disc", "DISC", Column::Disc, cx)
					.w(rems_from_px(DISC_WIDTH))
					.flex_shrink_0()
					.justify_end(),
			)
			.child(
				header("h-track", "TRACK", Column::Track, cx)
					.w(rems_from_px(TRACK_WIDTH))
					.flex_shrink_0()
					.justify_end(),
			)
			.child(
				// Title starts as wide as artist and album and takes any spare room; when the list
				// is too narrow, the three shrink alike, so the title never vanishes.
				header("h-title", "TITLE", Column::Title, cx)
					.flex_basis(relative(0.24))
					.flex_grow_1()
					.min_w_0(),
			)
			.child(
				header("h-artist", "ARTIST", Column::Artist, cx)
					.w(relative(0.24))
					.min_w_0(),
			)
			.child(
				header("h-album", "RELEASE", Column::Album, cx)
					.w(relative(0.24))
					.min_w_0(),
			)
			.child(
				header("h-len", "LENGTH", Column::Length, cx)
					.w(rems_from_px(64.))
					.flex_shrink_0()
					.justify_end(),
			)
			// The keyboard's sort menu hangs from the headers' bottom-left corner.
			.when_some(self.sort_menu.as_ref(), |row, (menu, _)| {
				row.relative().child(
					div().absolute().top(relative(1.)).left_0().child(deferred(
						anchored()
							.anchor(Anchor::TopLeft)
							.snap_to_window_with_margin(px(8.))
							.child(div().occlude().mt_1().ml_3().child(menu.clone())),
					)),
				)
			})
	}

	/// While tracks are dragged, a see-through copy of the grabbed track that follows the
	/// mouse, drawn above everything in the window so it stays visible over the tabs and other
	/// panels. When several tracks are dragged, a badge says how many.
	fn render_drag_copy(&self, cx: &App) -> Option<impl IntoElement + use<>> {
		let press = self.press.as_ref().filter(|p| p.dragging)?;
		let s = self.state.read(cx);
		let theme = cx.theme();
		let fonts = ScriptFonts::current(cx);
		let (row, count) = match &press.picked {
			Picked::Rows {
				playlist,
				rows,
				grabbed,
				edits,
			} => {
				// If the playlist changed during the drag, the drop will be cancelled, and the
				// row number may no longer be that track; show nothing rather than something
				// wrong.
				if *edits != s.edits() {
					return None;
				}
				let path = s.session.playlists.get(*playlist)?.tracks.get(*grabbed)?;
				let text = row_text(s, path);
				let playing = s.playing_row(*playlist) == Some(*grabbed);
				// The see-through copy shows the playing icon steady (no pulse).
				let pulse = playing.then_some(0.0);
				let number = s.settings.show_position_column.then_some(*grabbed);
				let row = track_row(number, text, pulse, s.transport, theme, &fonts, None);
				(row, rows.len())
			}
			Picked::Library(paths) => {
				let text = row_text(s, paths.first()?);
				(library_track_card(text, theme, &fonts), paths.len())
			}
		};
		let row = row
			.w(px(press.row_width))
			.bg(theme.table_active)
			.border_1()
			.border_color(theme.primary)
			.rounded_md()
			.shadow_lg()
			// See-through, so the drop line and the rows beneath stay visible.
			.opacity(0.75);
		let row = row.when(count > 1, |row| {
			row.relative().child(
				div()
					.absolute()
					.top(px(-8.))
					.right(px(-8.))
					.px_1p5()
					.rounded_full()
					.bg(theme.primary)
					.text_color(theme.background)
					.text_xs()
					.font_weight(FontWeight::BOLD)
					.child(format!("{count} tracks")),
			)
		});
		let corner = point(
			px(press.mouse_x - press.grab_x),
			px(press.mouse_y - press.grab_y),
		);
		// `deferred` paints it after everything else (on top); `anchored` places it at a
		// window position and keeps it inside the window.
		Some(deferred(
			anchored().position(corner).snap_to_window().child(row),
		))
	}

	/// The mouse entered or left track row `row`.
	fn set_hovered_row(&mut self, row: usize, hovered: bool, cx: &mut Context<Self>) {
		if hovered {
			self.hovered_row = Some(row);
			self.hover_started = Instant::now();
		} else if self.hovered_row == Some(row) {
			self.hovered_row = None;
		} else {
			return;
		}
		cx.notify();
	}

	fn render_rows(
		&mut self,
		range: std::ops::Range<usize>,
		cx: &mut Context<Self>,
	) -> Vec<gpui::AnyElement> {
		// Fonts for titles in scripts the UI font lacks (Japanese, Arabic, ...).
		let fonts = ScriptFonts::current(cx);
		let drop_gap = match self.drop_target(cx) {
			Some(DropTarget::Gap(gap)) => Some(gap),
			_ => None,
		};
		let s = self.state.read(cx);
		let dragging = self.press.as_ref().is_some_and(|p| p.dragging);
		// The rows being dragged, if they come from the playlist shown here.
		let dragged: &[usize] = match self.press.as_ref().filter(|p| p.dragging) {
			Some(RowPress {
				picked: Picked::Rows { playlist, rows, .. },
				..
			}) if *playlist == s.session.active => rows,
			_ => &[],
		};
		let row_count = s
			.session
			.playlists
			.get(s.session.active)
			.map_or(0, |p| p.tracks.len());
		let playlist = s.session.active;
		let playing_row = s.playing_row(playlist);
		let left_row = s.left_row(playlist);
		let transport = s.transport;
		let show_position = s.settings.show_position_column;
		let pulse = pulse_progress(self.pulse_started.elapsed());
		let paths: &[PathBuf] = s
			.session
			.playlists
			.get(playlist)
			.map(|p| &p.tracks[range.start.min(p.tracks.len())..range.end.min(p.tracks.len())])
			.unwrap_or_default();
		let theme = cx.theme();
		paths
			.iter()
			.enumerate()
			.map(|(offset, path)| {
				let row = range.start + offset;
				let text = row_text(s, path);
				let selected = self.selection.contains(&row);
				let playing = playing_row == Some(row);
				// `binary_search` works because the dragged rows are sorted.
				let lifted = dragged.binary_search(&row).is_ok();
				// The drop line sits along the top of the row below the gap; the gap after
				// the last row has no row below it, so it goes along that row's bottom.
				let line_above = drop_gap == Some(row);
				let line_below = drop_gap == Some(row_count) && row + 1 == row_count;
				// Which moment a row's long text slides from, if any (see
				// `row_slide_started`): the keyboard cursor's row wins, then a hovered row,
				// then the playing track, even when it is neither selected nor hovered.
				let slide = if dragging || self.scrollbar_drag.get() {
					None
				} else {
					row_slide_started(
						self.cursor.filter(|_| selected),
						if self.keyboard_nav {
							None
						} else {
							self.hovered_row
						},
						playing_row,
						row,
						self.cursor_started,
						self.hover_started,
						self.playing_row_started,
					)
				};
				// The playing row's icon pulses while playing; tell the pulse timer it is on screen.
				if playing && transport == Transport::Playing {
					self.pulse_drawn.set(true);
				}
				// The track this playlist was left on, when another playlist started, shows a
				// steady pause icon, as if it were paused there.
				let (pulse, transport) = if left_row == Some(row) {
					(Some(0.0), Transport::Paused)
				} else {
					(playing.then_some(pulse), transport)
				};
				let number = show_position.then_some(row);
				track_row(number, text, pulse, transport, theme, &fonts, slide)
					.id(("row", row))
					.relative()
					.when(dragging, |d| d.cursor_grabbing())
					.when(!dragging, |d| d.cursor_default())
					// Painted first: selection and hover below replace it.
					.when(is_striped(row), |d| d.bg(stripe_tint(theme.foreground)))
					.when(selected, |d| d.bg(theme.table_active))
					.when(
						!selected && !dragging && !self.keyboard_nav && !self.scrollbar_drag.get(),
						|d| d.hover(|d| d.bg(theme.table_hover)),
					)
					// Rows being moved fade, so the drop line stands out.
					.when(lifted, |d| d.opacity(0.5))
					// Library tracks whose music folder was removed are greyed out (and skipped).
					.when(!lifted && s.row_unavailable(playlist, row), |d| {
						d.opacity(0.35)
					})
					.when(line_above || line_below, |d| {
						d.child(
							div()
								.absolute()
								.left_0()
								.w_full()
								.h(px(2.))
								.bg(theme.primary)
								.when(line_above, |line| line.top_0())
								.when(line_below, |line| line.bottom_0()),
						)
					})
					// Every left press might start a drag; the window-wide listeners added in
					// `follow_mouse` take it from there.
					.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
						this.set_hovered_row(row, *hovered, cx)
					}))
					// Resting the mouse on a row shows its cover and tags. Not while dragging,
					// where a popup would cover the drop line.
					.when(!dragging && !self.scrollbar_drag.get(), |d| {
						// The closure is kept until the next frame, so it needs its own copies
						// of the path and the state handle (cheap: a path and a pointer).
						let path = path.clone();
						let state = self.state.clone();
						d.tooltip(move |window, cx| TrackPopup::build(&state, &path, window, cx))
					})
					.on_mouse_down(
						MouseButton::Left,
						cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
							this.press_row(row, ev, cx)
						}),
					)
					.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
						this.click_row(row, ev, window, cx)
					}))
					.into_any_element()
			})
			.collect()
	}
}

/// A number cell's contents: `text`, or on the playing track a play or pause icon in its
/// place. Used by the position (`#`) column, and by the disc column when `#` is hidden.
/// `pulse` is as in [`track_row`].
fn number_or_icon(
	text: SharedString,
	pulse: Option<f32>,
	transport: Transport,
	theme: &Theme,
) -> gpui::AnyElement {
	if let Some(pulse) = pulse {
		let icon = if transport == Transport::Paused {
			IconName::Pause
		} else {
			IconName::Play
		};
		// The number stays in the layout but is hidden, and the icon is centred on top of
		// it, so the icon sits exactly where the (right-aligned) number would be.
		let icon_box = h_flex()
			.absolute()
			.top_0()
			.left_0()
			.size_full()
			.justify_center()
			// Full accent while playing; dimmed halfway while paused or stopped, like the
			// title, artist and album.
			.text_color(if transport == Transport::Playing {
				theme.primary
			} else {
				half_lit(theme.primary, theme.muted_foreground)
			})
			.child(icon);
		let icon_box = if transport == Transport::Playing {
			// While playing, the icon pulses, like the playing playlist's tab does when another
			// playlist is shown. This row only exists while that playlist is the one shown.
			pulsing(icon_box, theme.primary, theme.dark, pulse).into_any_element()
		} else {
			icon_box.into_any_element()
		};
		div()
			.relative()
			.child(div().invisible().child(text))
			.child(icon_box)
			.into_any_element()
	} else {
		div().child(text).into_any_element()
	}
}

/// A right-aligned monospace cell holding [`number_or_icon`]'s contents.
fn icon_number_cell(width: f32, content: gpui::AnyElement, theme: &Theme) -> gpui::Div {
	h_flex()
		.w(rems_from_px(width))
		.flex_shrink_0()
		.justify_end()
		.text_sm()
		.text_color(theme.muted_foreground)
		.font_family(theme.mono_font_family.clone())
		.child(content)
}

/// One track row's contents: row number (or a play/pause icon on the playing track), disc,
/// track, title, artist, album and length, in the header's columns. The list rows and the
/// see-through copy that follows the mouse during a drag are both built with this, so they
/// always look alike. With `slide` (when and how often), titles, artists and albums too long
/// for their column slide to their end and back. `pulse` is `None` for most rows; on
/// the playing track (or the track a playlist was left on) it is how far (0.0 to 1.0) its icon
/// is through a pulse. `row` is `None` when the position (`#`) column is hidden; the playing
/// track's icon then takes the disc number's place.
fn track_row(
	row: Option<usize>,
	text: RowText,
	pulse: Option<f32>,
	transport: Transport,
	theme: &Theme,
	fonts: &ScriptFonts,
	slide: Option<Slide>,
) -> gpui::Div {
	let playing = pulse.is_some();
	let number = row.map(|row| {
		let content = number_or_icon(format!("{}", row + 1).into(), pulse, transport, theme);
		icon_number_cell(40., content, theme)
	});
	// With the `#` column hidden, the playing track's icon takes the disc number's place.
	let disc = if row.is_none() && playing {
		// The number stays hidden under the icon; a track without a disc tag gets a stand-in,
		// so the icon still has something to centre on.
		let hidden = if text.disc.is_empty() {
			"0".into()
		} else {
			text.disc
		};
		icon_number_cell(
			DISC_WIDTH,
			number_or_icon(hidden, pulse, transport, theme),
			theme,
		)
	} else {
		number_cell(DISC_WIDTH, text.disc, theme)
	};
	// The monospaced cells of the playing row glow in the accent color while playing and
	// fade to muted when paused. Other rows keep them muted.
	let lit = transport == Transport::Playing;
	let mono = |name: &'static str, cell: gpui::Div| -> gpui::AnyElement {
		if playing {
			glow(cell, name, lit, theme.primary, theme.muted_foreground).into_any_element()
		} else {
			cell.into_any_element()
		}
	};
	// Title, artist and album of the playing row glow in the accent color while playing and
	// dim halfway towards muted while paused or stopped. A track switch draws a new row, so
	// they also fade up to the glow then.
	let half = half_lit(theme.primary, theme.muted_foreground);
	let spun = |name: &'static str, cell: gpui::Div, text: SharedString| -> gpui::AnyElement {
		let cell = match slide {
			// The text keeps its natural width inside a sliding cell that clips it.
			Some(slide) => {
				let label = text_cell(div().flex_shrink_0().whitespace_nowrap(), text, fonts);
				cell.flex()
					.child(marquee(name, label, slide.started).passes(slide.passes))
			}
			None => text_cell(cell, text, fonts),
		};
		if playing {
			glow(cell, name, lit, theme.primary, half).into_any_element()
		} else {
			cell.into_any_element()
		}
	};
	h_flex()
		.w_full()
		.h(rems_from_px(ROW_HEIGHT))
		.px_3()
		.gap_3()
		.text_sm()
		.when(playing, |d| {
			d.text_color(theme.primary).font_weight(FontWeight::MEDIUM)
		})
		.when_some(number, |d, number| d.child(mono("number", number)))
		.child(mono("disc", disc))
		.child(mono("track", number_cell(TRACK_WIDTH, text.track, theme)))
		.child(spun(
			"title",
			// Sized like the header's title column (see `render_header`).
			div()
				.flex_basis(relative(0.24))
				.flex_grow_1()
				.min_w_0()
				.truncate(),
			text.title,
		))
		.child(spun(
			"artist",
			div()
				.w(relative(0.24))
				.min_w_0()
				.truncate()
				.when(!playing, |d| d.text_color(theme.muted_foreground)),
			text.artist,
		))
		.child(spun(
			"album",
			div()
				.w(relative(0.24))
				.min_w_0()
				.truncate()
				.when(!playing, |d| d.text_color(theme.muted_foreground)),
			text.album,
		))
		.child(mono("length", number_cell(64., text.length, theme)))
}

/// The card that follows the mouse while tracks are dragged in from the library: the track's
/// title, with its artist after it in a dimmer color.
fn library_track_card(text: RowText, theme: &Theme, fonts: &ScriptFonts) -> gpui::Div {
	h_flex()
		.h(rems_from_px(ROW_HEIGHT))
		.px_3()
		.gap_2()
		.text_sm()
		.text_color(theme.foreground)
		.child(text_cell(div().min_w_0().truncate(), text.title, fonts))
		.when(!text.artist.is_empty(), |d| {
			d.child(text_cell(
				div()
					.flex_shrink_0()
					.max_w(relative(0.5))
					.truncate()
					.text_color(theme.muted_foreground),
				text.artist,
				fonts,
			))
		})
}

impl Focusable for PlaylistView {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl Render for PlaylistView {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		// While rows are dragged near the top or bottom of the list, keep scrolling and draw
		// again next frame, even if the mouse doesn't move.
		self.magnification = f32::from(window.rem_size()) / BASE_REM_PX;
		if self.edge_scroll() {
			window.request_animation_frame();
		}
		self.keep_pulsing(cx);
		let view = cx.entity();
		let view_bounds = self.bounds.clone();
		// The accent line shows while this list (not a text field inside it) has the keyboard.
		let focused = self.focus.is_focused(window);
		let theme = cx.theme().clone();
		let count = self.len(cx);
		let has_playlists = !self.state.read(cx).session.playlists.is_empty();
		let show_tabs = has_playlists && self.state.read(cx).settings.show_playlist_tabs;

		let body: gpui::AnyElement = if count == 0 {
			let hint = if has_playlists {
				"Empty playlist. Double-click a release or track in the library to add it."
			} else {
				"No playlists. Double-click a release in the library, or press Ctrl+T."
			};
			v_flex()
				.flex_1()
				.items_center()
				.justify_center()
				.text_sm()
				.text_color(theme.muted_foreground)
				.child(hint)
				.into_any_element()
		} else {
			div()
				.relative()
				.flex_1()
				.min_h_0()
				.child(
					uniform_list(
						"playlist-rows",
						count,
						cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
					)
					.track_scroll(&self.scroll)
					.size_full(),
				)
				.child(Scrollbar::new(
					"playlist-scrollbar",
					&self.scroll,
					&self.scrollbar_drag,
				))
				.into_any_element()
		};

		v_flex()
			.id("playlist-view")
			.key_context("Playlist")
			.track_focus(&self.focus)
			.size_full()
			.min_w_0()
			.bg(theme.background)
			// Moving the mouse brings the hover highlight back after arrow-key navigation.
			.on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
				if this.keyboard_nav {
					this.keyboard_nav = false;
					cx.notify();
				}
			}))
			.on_action(cx.listener(|this, _: &ShowFocus, _, cx| {
				this.focus_flash += 1;
				cx.notify();
			}))
			.on_action(cx.listener(|this, _: &SeekForward, _, cx| this.step_tab(true, cx)))
			.on_action(cx.listener(|this, _: &SeekBackward, _, cx| this.step_tab(false, cx)))
			.on_action(cx.listener(Self::play_selected))
			.on_action(cx.listener(Self::remove_selected))
			.on_action(cx.listener(Self::undo_edit))
			.on_action(cx.listener(Self::redo_edit))
			.on_action(cx.listener(Self::copy_tracks))
			.on_action(cx.listener(Self::paste_tracks))
			.on_action(cx.listener(Self::select_all))
			.on_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_cursor(-1, false, cx)))
			.on_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_cursor(1, false, cx)))
			.on_action(cx.listener(|this, _: &LeavePlaylistTabs, _, cx| this.leave_tabs(cx)))
			.on_action(
				cx.listener(|this, _: &MoveSelectionUp, _, cx| this.move_selection(true, cx)),
			)
			.on_action(
				cx.listener(|this, _: &MoveSelectionDown, _, cx| this.move_selection(false, cx)),
			)
			.on_action(cx.listener(|this, _: &MoveToPreviousPlaylist, _, cx| {
				this.move_tracks_to_neighbour(false, cx)
			}))
			.on_action(cx.listener(|this, _: &MoveToNextPlaylist, _, cx| {
				this.move_tracks_to_neighbour(true, cx)
			}))
			.on_action(
				cx.listener(|this, _: &SortMenu, window, cx| this.open_sort_menu(window, cx)),
			)
			.when(show_tabs, |d| d.child(self.render_tabs(cx)))
			.when(count > 0, |d| d.child(self.render_header(cx)))
			.child(body)
			.children(self.render_drag_copy(cx))
			// An invisible layer that, while a row is pressed, follows the mouse anywhere in
			// the window, so a drag keeps working when the mouse leaves the list.
			.child(
				canvas(
					|_, _, _| {},
					move |bounds, _, window, _| {
						// This layer covers the whole view, so its bounds are the view's.
						view_bounds.set(bounds);
						follow_mouse(&view, window);
					},
				)
				.absolute()
				.size_full(),
			)
			.when(focused, |d| d.child(focus_line(self.focus_flash, cx)))
	}
}

/// Listen to every mouse move and release in the window, not just those over the rows. Like
/// the tab bar, these are added on every frame (GPUI clears them each frame) and do nothing
/// unless a row was pressed.
fn follow_mouse(view: &Entity<PlaylistView>, window: &mut Window) {
	let moving = view.clone();
	window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
		if phase != DispatchPhase::Bubble {
			return;
		}
		moving.update(cx, |this, cx| {
			if event.pressed_button == Some(MouseButton::Left) {
				this.drag_to(f32::from(event.position.x), f32::from(event.position.y), cx);
			} else if this.press.take().is_some() {
				// The release happened somewhere we didn't hear about (e.g. outside the
				// window); give up on the drag rather than leave it stuck.
				cx.notify();
			}
		});
	});
	let releasing = view.clone();
	window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
		// The capture phase runs before any element's click handler, so the drop happens (and
		// `block_click` is set) before the row under the mouse sees the release as a click.
		if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
			return;
		}
		releasing.update(cx, |this, cx| this.drop_rows(event.modifiers.shift, cx));
	});
}

/// The row `delta` rows away from `current` among `len` rows, looping round past either end.
/// With no row selected yet, the first row (or the last, going up).
fn step_row(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
	if len == 0 {
		return None;
	}
	let row = match current {
		// `rem_euclid` is a remainder that is never negative: -1 becomes the last row.
		Some(row) => (row.min(len - 1) as isize + delta).rem_euclid(len as isize) as usize,
		None if delta < 0 => len - 1,
		None => 0,
	};
	Some(row)
}

/// How to scroll so a row the keyboard moved to stays in view. GPUI only scrolls when the row
/// is off screen; then moving up puts it at the top edge and moving down at the bottom edge,
/// so the list moves one row at a time instead of jumping.
/// The notification text after Ctrl+C copied `count` tracks.
fn copied_note(count: usize) -> String {
	if count == 1 {
		"Copied 1 track".to_string()
	} else {
		format!("Copied {count} tracks")
	}
}

fn follow_strategy(moving_up: bool) -> ScrollStrategy {
	if moving_up {
		ScrollStrategy::Top
	} else {
		ScrollStrategy::Bottom
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use audious_library::{Index, Session, Settings, Track};
	use std::sync::Arc;

	#[test]
	fn stepping_past_either_end_loops_round() {
		assert_eq!(step_row(Some(1), 1, 3), Some(2));
		assert_eq!(step_row(Some(2), 1, 3), Some(0));
		assert_eq!(step_row(Some(1), -1, 3), Some(0));
		assert_eq!(step_row(Some(0), -1, 3), Some(2));
		// Nothing selected yet: start at the end the key comes from.
		assert_eq!(step_row(None, 1, 3), Some(0));
		assert_eq!(step_row(None, -1, 3), Some(2));
		// One track stays put, and an empty playlist has no row to go to.
		assert_eq!(step_row(Some(0), 1, 1), Some(0));
		assert_eq!(step_row(Some(0), -1, 1), Some(0));
		assert_eq!(step_row(None, 1, 0), None);
	}

	#[test]
	fn copied_note_counts_the_tracks() {
		assert_eq!(copied_note(1), "Copied 1 track");
		assert_eq!(copied_note(3), "Copied 3 tracks");
	}

	#[test]
	fn rows_alternate_between_plain_and_striped() {
		assert!(!is_striped(0));
		assert!(is_striped(1));
		assert!(!is_striped(2));
		assert!(is_striped(3));
	}

	/// Paints `top` over `bottom` the way the GPU blends see-through colors ("source over").
	fn paint_over(top: Hsla, bottom: gpui::Rgba) -> gpui::Rgba {
		let top = gpui::Rgba::from(top);
		let blend = |t: f32, b: f32| t * top.a + b * (1.0 - top.a);
		gpui::Rgba {
			r: blend(top.r, bottom.r),
			g: blend(top.g, bottom.g),
			b: blend(top.b, bottom.b),
			a: 1.0,
		}
	}

	/// How much brighter a striped row ends up than a plain one, with the list background
	/// `background` drawn over a black desktop.
	fn stripe_contrast(background: Hsla, foreground: Hsla) -> f32 {
		let desktop = gpui::Rgba {
			r: 0.0,
			g: 0.0,
			b: 0.0,
			a: 1.0,
		};
		let plain = paint_over(background, desktop);
		let striped = paint_over(stripe_tint(foreground), plain);
		striped.r - plain.r
	}

	#[test]
	fn stripes_stand_out_as_much_on_see_through_backgrounds() {
		let white_text = gpui::hsla(0., 0., 1., 1.);
		let solid = stripe_contrast(gpui::hsla(0., 0., 0.1, 1.0), white_text);
		let see_through = stripe_contrast(gpui::hsla(0., 0., 0.1, 0.1), white_text);
		assert!(solid > 0.0, "striped rows are lighter than plain ones");
		// Blending makes the two differ a little; before the fix the see-through stripe was
		// less than half as strong.
		assert!(
			see_through >= solid * 0.9,
			"solid {solid} vs see-through {see_through}"
		);
	}

	#[test]
	fn renamed_playlist_names_are_trimmed() {
		assert_eq!(new_playlist_name("  Jazz  "), Some("Jazz".to_string()));
		assert_eq!(
			new_playlist_name("Late night"),
			Some("Late night".to_string())
		);
	}

	#[test]
	fn a_blank_name_keeps_the_old_one() {
		assert_eq!(new_playlist_name(""), None);
		assert_eq!(new_playlist_name("   "), None);
	}

	#[test]
	fn rename_field_grows_with_the_name_within_limits() {
		assert_eq!(rename_field_width(0), 100.0, "never too narrow to click");
		assert!(rename_field_width(20) > rename_field_width(15));
		assert_eq!(rename_field_width(500), 320.0, "long names scroll instead");
	}

	#[test]
	fn only_the_hovered_or_shown_tab_label_slides() {
		let hover_started = Instant::now();
		let activated = hover_started + Duration::from_secs(1);
		// Hovering wins over being shown.
		assert_eq!(
			tab_slide_started(Some(1), 1, 1, hover_started, activated),
			Some(Slide::endless(hover_started))
		);
		assert_eq!(
			tab_slide_started(Some(1), 0, 1, hover_started, activated),
			Some(Slide::endless(hover_started))
		);
		// The shown tab slides from its activation, hovered or not, a few passes only.
		assert_eq!(
			tab_slide_started(None, 1, 1, hover_started, activated),
			Some(Slide::limited(activated))
		);
		assert_eq!(
			tab_slide_started(Some(0), 1, 1, hover_started, activated),
			Some(Slide::limited(activated))
		);
		// Neither hovered nor shown: the name just truncates.
		assert_eq!(
			tab_slide_started(None, 0, 1, hover_started, activated),
			None
		);
		assert_eq!(
			tab_slide_started(Some(0), 0, 1, hover_started, activated),
			None
		);
	}

	#[test]
	fn only_the_cursor_hovered_or_playing_row_slides() {
		let cursor_started = Instant::now();
		let hover_started = cursor_started + Duration::from_secs(1);
		let playing_started = cursor_started + Duration::from_secs(2);
		// The keyboard cursor's row wins over hover and playback.
		assert_eq!(
			row_slide_started(
				Some(2),
				Some(2),
				Some(2),
				2,
				cursor_started,
				hover_started,
				playing_started
			),
			Some(Slide::endless(cursor_started))
		);
		// Hovered but not on the keyboard: it slides from the hover.
		assert_eq!(
			row_slide_started(
				None,
				Some(1),
				None,
				1,
				cursor_started,
				hover_started,
				playing_started
			),
			Some(Slide::endless(hover_started))
		);
		// The playing track slides from when it started, with no cursor or hover on it,
		// and only a few passes: it is on screen for the whole song.
		assert_eq!(
			row_slide_started(
				None,
				None,
				Some(3),
				3,
				cursor_started,
				hover_started,
				playing_started
			),
			Some(Slide::limited(playing_started))
		);
		// None of the three: the text just truncates.
		assert_eq!(
			row_slide_started(
				None,
				None,
				None,
				0,
				cursor_started,
				hover_started,
				playing_started
			),
			None
		);
	}

	/// A library track with only a path, disc and track number.
	fn track(path: &str, disc: Option<u32>, number: Option<u32>) -> Track {
		Track {
			path: path.into(),
			track_no: number,
			disc_no: disc,
			..Default::default()
		}
	}

	/// Sort `paths` the way clicking `column`'s header would (ascending).
	fn sorted(s: &AppState, paths: &[&str], column: Column) -> Vec<String> {
		let mut paths = paths.to_vec();
		paths.sort_by_key(|p| number_sort_key(s, std::path::Path::new(p), column));
		paths.into_iter().map(String::from).collect()
	}

	#[test]
	fn header_clicks_cycle_ascending_descending_unsorted() {
		let first = next_sort(None, Column::Title);
		assert_eq!(first, Some((Column::Title, true)));
		let second = next_sort(first, Column::Title);
		assert_eq!(second, Some((Column::Title, false)));
		assert_eq!(next_sort(second, Column::Title), None);
	}

	#[test]
	fn another_header_starts_ascending() {
		assert_eq!(
			next_sort(Some((Column::Title, false)), Column::Artist),
			Some((Column::Artist, true))
		);
	}

	fn paths(names: &[&str]) -> Vec<PathBuf> {
		names.iter().map(PathBuf::from).collect()
	}

	/// Apply a rearrange order the way `AppState::rearrange` does.
	fn rearranged(rows: &[PathBuf], order: &[usize]) -> Vec<PathBuf> {
		order.iter().map(|&i| rows[i].clone()).collect()
	}

	#[test]
	fn restore_order_undoes_a_sort() {
		let original = paths(&["c", "a", "b"]);
		let sorted = paths(&["a", "b", "c"]);
		let order = restore_order(&original, &sorted);
		assert_eq!(rearranged(&sorted, &order), original);
	}

	#[test]
	fn restore_order_keeps_duplicates_and_new_rows() {
		let original = paths(&["b", "a", "b", "gone"]);
		let current = paths(&["a", "new", "b", "b"]);
		let order = restore_order(&original, &current);
		assert_eq!(rearranged(&current, &order), paths(&["b", "a", "b", "new"]));
	}

	#[test]
	fn tag_numbers_are_plain_or_empty() {
		assert_eq!(tag_number(Some(3)).as_ref(), "3");
		assert_eq!(tag_number(Some(12)).as_ref(), "12");
		assert_eq!(tag_number(None).as_ref(), "");
	}

	#[test]
	fn disc_and_track_columns_sort_by_their_own_number_first() {
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		s.set_library(crate::state::LoadedLibrary::new(Arc::new(Index::new(
			vec![],
			vec![
				track("/d2t1", Some(2), Some(1)),
				track("/d1t2", Some(1), Some(2)),
				track("/d1t1", Some(1), Some(1)),
				track("/untagged", None, None),
			],
		))));
		// "/outside" isn't in the library, so it has no numbers either.
		let paths = ["/untagged", "/d2t1", "/outside", "/d1t2", "/d1t1"];
		assert_eq!(
			sorted(&s, &paths, Column::Disc),
			["/d1t1", "/d1t2", "/d2t1", "/untagged", "/outside"]
		);
		assert_eq!(
			sorted(&s, &paths, Column::Track),
			["/d1t1", "/d2t1", "/d1t2", "/untagged", "/outside"]
		);
	}

	#[test]
	fn playing_tab_icon_follows_transport() {
		let p = Some(0);
		assert!(matches!(
			tab_marker(0, p, Transport::Playing),
			Some(IconName::Play)
		));
		assert!(matches!(
			tab_marker(0, p, Transport::Paused),
			Some(IconName::Pause)
		));
		assert!(matches!(
			tab_marker(0, p, Transport::Stopped),
			Some(IconName::Square)
		));
	}

	#[test]
	fn marker_pulse_rises_and_falls_once_per_cycle() {
		assert!(marker_pulse(0.0).abs() < 1e-6);
		assert!((marker_pulse(0.5) - 1.0).abs() < 1e-6);
		assert!(marker_pulse(1.0).abs() < 1e-6);
		assert!(marker_pulse(0.25) > 0.0 && marker_pulse(0.25) < 1.0);
	}

	#[test]
	fn pulse_progress_repeats_every_period() {
		let period = MARKER_PULSE_PERIOD;
		assert!(pulse_progress(Duration::ZERO).abs() < 1e-6);
		assert!((pulse_progress(period / 2) - 0.5).abs() < 1e-4);
		// Later cycles pick up where the first one would be.
		assert!((pulse_progress(period * 3 + period / 4) - 0.25).abs() < 1e-4);
		// Always within one cycle, even after hours of playing.
		let late = pulse_progress(Duration::from_secs(10 * 3600) + period / 2);
		assert!((0.0..1.0).contains(&late));
	}

	#[test]
	fn pulse_redraws_well_below_screen_refresh_rate() {
		// The pulse redraws the whole playlist; at screen refresh rate (60-144 Hz) that cost
		// about a fifth of a CPU core. Keep it to roughly 10 redraws a second or fewer.
		assert!(PULSE_STEP >= Duration::from_millis(90));
		// But often enough that one pulse still looks smooth.
		assert!(MARKER_PULSE_PERIOD.as_millis() / PULSE_STEP.as_millis() >= 20);
	}

	#[test]
	fn pulse_timer_waits_out_a_late_position_report() {
		// The engine reports the position about every 100 ms, sometimes a little late. If the
		// backup timer stepped in after one late report, it would draw extra frames of its own
		// again, so it waits at least two report gaps.
		assert!(PULSE_FALLBACK_AFTER >= PULSE_STEP * 2);
	}

	#[test]
	fn brighten_moves_lightness_only() {
		let color = gpui::hsla(0.6, 0.8, 0.4, 0.9);
		assert_eq!(brighten(color, 0.0), color, "no amount: unchanged");
		let lighter = brighten(color, 0.5);
		assert!((lighter.l - 0.7).abs() < 1e-6);
		assert_eq!(
			(lighter.h, lighter.s, lighter.a),
			(color.h, color.s, color.a)
		);
		assert_eq!(brighten(color, 5.0).l, 1.0, "never past white");
	}

	#[test]
	fn darken_moves_lightness_only() {
		let color = gpui::hsla(0.6, 0.8, 0.4, 0.9);
		assert_eq!(darken(color, 0.0), color, "no amount: unchanged");
		let darker = darken(color, 0.5);
		assert!((darker.l - 0.2).abs() < 1e-6);
		assert_eq!((darker.h, darker.s, darker.a), (color.h, color.s, color.a));
		assert_eq!(darken(color, 5.0).l, 0.0, "never past black");
	}

	#[test]
	fn pulse_lightens_on_dark_themes_and_darkens_on_light_ones() {
		let color = gpui::hsla(0.6, 0.8, 0.5, 1.0);
		assert!(pulse_color(color, 0.5, true).l > color.l);
		assert!(pulse_color(color, 0.5, false).l < color.l);
	}

	#[test]
	fn gap_is_the_nearest_row_boundary() {
		// At normal size and magnified, where rows are taller.
		for row in [ROW_HEIGHT, ROW_HEIGHT * 2.0] {
			assert_eq!(gap_at(0.0, row, 5), 0, "top of the first row");
			assert_eq!(gap_at(row * 0.4, row, 5), 0, "upper part of row 0");
			assert_eq!(gap_at(row * 0.6, row, 5), 1, "lower part of row 0");
			assert_eq!(gap_at(row * 2.0, row, 5), 2);
			assert_eq!(gap_at(-50.0, row, 5), 0, "above the list");
			assert_eq!(gap_at(row * 40.0, row, 5), 5, "below the last row");
		}
	}

	#[test]
	fn library_tracks_start_dragging_in_any_direction() {
		// Straight sideways, towards the playlist: a drag for library tracks only.
		assert!(moved_far_enough(true, DRAG_THRESHOLD, 0.0));
		assert!(!moved_far_enough(false, DRAG_THRESHOLD, 0.0));
		// Diagonally: 3 and 4 make 5 pixels, which counts for library tracks.
		assert!(moved_far_enough(true, 3.0, 4.0));
		// Straight down: a drag for both.
		assert!(moved_far_enough(true, 0.0, DRAG_THRESHOLD));
		assert!(moved_far_enough(false, 0.0, -DRAG_THRESHOLD));
		// A small wobble stays a click.
		assert!(!moved_far_enough(true, 2.0, 2.0));
		assert!(!moved_far_enough(false, 2.0, 2.0));
	}

	#[test]
	fn dropping_rows_next_to_themselves_changes_nothing() {
		// Rows 2 and 3 together: the gaps above, between and below them are no-ops.
		assert!(!drop_changes_order(&[2, 3], 2));
		assert!(!drop_changes_order(&[2, 3], 3));
		assert!(!drop_changes_order(&[2, 3], 4));
		assert!(drop_changes_order(&[2, 3], 1));
		assert!(drop_changes_order(&[2, 3], 5));
		// Rows with a gap between them get gathered together wherever they're dropped.
		assert!(drop_changes_order(&[1, 3], 2));
		assert!(!drop_changes_order(&[], 0));
	}

	#[test]
	fn one_row_moves_down_and_up() {
		// [A B C D E]: drag B (row 1) below D (gap 4) gives [A C D B E].
		assert_eq!(order_after_drop(5, &[1], 4), [0, 2, 3, 1, 4]);
		assert_eq!(first_row_after_drop(&[1], 4), 3);
		// Drag D (row 3) above B (gap 1) gives [A D B C E].
		assert_eq!(order_after_drop(5, &[3], 1), [0, 3, 1, 2, 4]);
		assert_eq!(first_row_after_drop(&[3], 1), 1);
		// Drag A to the very end.
		assert_eq!(order_after_drop(5, &[0], 5), [1, 2, 3, 4, 0]);
		assert_eq!(first_row_after_drop(&[0], 5), 4);
	}

	#[test]
	fn scattered_rows_land_together_in_order() {
		// [A B C D E F]: drag B and E (rows 1, 4) to the gap above D (gap 3): [A C B E D F].
		assert_eq!(order_after_drop(6, &[1, 4], 3), [0, 2, 1, 4, 3, 5]);
		assert_eq!(first_row_after_drop(&[1, 4], 3), 2);
		// Dropped at the top: [B E A C D F].
		assert_eq!(order_after_drop(6, &[1, 4], 0), [1, 4, 0, 2, 3, 5]);
		assert_eq!(first_row_after_drop(&[1, 4], 0), 0);
	}

	#[test]
	fn drop_order_moves_the_playlist_tracks() {
		// The drop goes through AppState::rearrange, which also keeps the playing track playing
		// (tested in state.rs, `playlist_edits_track_the_playing_row`).
		let mut s = AppState::new(Settings::default(), Session::default(), "x".into());
		let p = s.new_playlist("P", vec!["/a".into(), "/b".into(), "/c".into()]);
		s.rearrange(p, &order_after_drop(3, &[0], 3)); // drag "/a" to the end
		let tracks: Vec<&str> = s.session.playlists[p]
			.tracks
			.iter()
			.map(|t| t.to_str().expect("test paths are UTF-8"))
			.collect();
		assert_eq!(tracks, ["/b", "/c", "/a"]);
	}

	/// What the view draws for playlist 0 shown, with `playing` playing at `row`.
	fn drawn(playing: Option<usize>, row: Option<usize>) -> DrawnState {
		DrawnState {
			active: 0,
			playlist_count: 2,
			edits: 0,
			playing_playlist: playing,
			playing_row: row,
			left_row: None,
			transport: Transport::Playing,
		}
	}

	#[test]
	fn starting_the_shown_playlist_counts_as_playback_starting() {
		// Nothing was playing, or it was stopped: now row 7 of the shown playlist starts.
		assert!(playback_started(
			&drawn(None, None),
			&drawn(Some(0), Some(7))
		));
		assert!(playback_started(
			&drawn(Some(0), None),
			&drawn(Some(0), Some(7))
		));
		// Another playlist was playing (so the shown one had no playing row).
		assert!(playback_started(
			&drawn(Some(1), None),
			&drawn(Some(0), Some(7))
		));
	}

	#[test]
	fn moving_to_the_next_track_is_not_playback_starting() {
		assert!(!playback_started(
			&drawn(Some(0), Some(3)),
			&drawn(Some(0), Some(4))
		));
		// Something started in another playlist, not the shown one.
		assert!(!playback_started(
			&drawn(Some(0), Some(3)),
			&drawn(Some(1), None)
		));
		// Stopping.
		assert!(!playback_started(
			&drawn(Some(0), Some(3)),
			&drawn(Some(0), None)
		));
	}

	#[test]
	fn other_tabs_show_no_marker() {
		assert!(tab_marker(1, Some(0), Transport::Playing).is_none());
		assert!(tab_marker(0, None, Transport::Stopped).is_none());
	}
}
