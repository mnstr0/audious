//! Left dock: the library as an Artist → Album → Track tree (Zed's project panel style).
//!
//! Click expands/collapses. Double-click an artist or album to open it as a new playlist and
//! play it; double-click a track to add it to the current playlist and play it. The `+` button
//! on hover appends to the current playlist without playing. A track can also be dragged
//! into the playlist, or onto one of its tabs.
//!
//! Ctrl+click (⌘-click on macOS) and Shift+click pick several rows, and Ctrl+A picks every row
//! shown (only the matching ones while filtering). A bar under the list then adds them all to
//! the current playlist or to a new one, and dragging any picked row drags them all.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use crate::state_update::update_state;
use crate::ui::IconName;
use crate::ui::button::{Button, ButtonCustomVariant};
use crate::ui::marquee::marquee;
use crate::ui::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use crate::ui::text_input::{Input, InputEvent, InputState, MoveDown};
use crate::ui::{ActiveTheme, Scrollbar, focus_line, h_flex, rems_from_px, v_flex};
use crate::workspace::dock_heading;
use audious_library::{AlbumNode, ArtistNode, Index};
use gpui::{
	App, AppContext, ClickEvent, Context, Corner, Entity, EventEmitter, FocusHandle, Focusable,
	FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
	MouseMoveEvent, ParentElement, Pixels, Point, Render, ScrollStrategy, ScrollWheelEvent,
	SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div,
	prelude::FluentBuilder, px, relative, uniform_list,
};

use crate::actions::{
	AppendSelected, CollapseAll, CollapseSelected, ExpandAll, ExpandSelected, FocusLibrarySearch,
	FocusSelectionBar, HISTORY_CONTEXT, LIBRARY_CONTEXT, LeaveLibrarySearch, PlaySelected,
	SelectAll, SelectDown, SelectUp, ShowAlbums, ShowArtists, ShowFocus, ShowTracks, SortMenu,
};
use crate::format;
use crate::script_fonts::{ScriptFonts, text_cell};
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Row {
	Artist(usize),
	Album(usize, usize),
	/// Artist, album, position in the album's track list.
	Track(usize, usize, usize),
}

/// Which level of the library the list shows. The library opens on the default, `Albums`
/// (the "releases" button, first in the row).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ViewLevel {
	/// The Artist → Album → Track tree.
	Artists,
	/// Every album in one flat list; albums still expand to their tracks.
	#[default]
	Albums,
	/// Every track in one flat list.
	Tracks,
}

/// The order the list is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SortOrder {
	/// The library's own order: by artist, then album year, then track number.
	#[default]
	Library,
	/// A to Z by the name of whatever the current level shows (artist, album or track).
	NameAsc,
	/// Z to A by name.
	NameDesc,
}

impl SortOrder {
	/// Every choice, in the order the sort menu lists them.
	const ALL: [SortOrder; 3] = [SortOrder::Library, SortOrder::NameAsc, SortOrder::NameDesc];

	/// The text shown in the sort menu.
	fn label(self) -> &'static str {
		match self {
			SortOrder::Library => "Artist, year, track",
			SortOrder::NameAsc => "Name (A–Z)",
			SortOrder::NameDesc => "Name (Z–A)",
		}
	}

	/// The short text on the sort button itself.
	fn button_label(self) -> &'static str {
		match self {
			SortOrder::Library => "Sort",
			SortOrder::NameAsc => "A–Z",
			SortOrder::NameDesc => "Z–A",
		}
	}

	/// How two lower-case names compare in this order. `Equal` for library order, so a
	/// stable sort leaves everything where it was.
	fn compare(self, a: &str, b: &str) -> Ordering {
		match self {
			SortOrder::Library => Ordering::Equal,
			SortOrder::NameAsc => a.cmp(b),
			SortOrder::NameDesc => b.cmp(a),
		}
	}
}

pub struct LibraryPanel {
	state: Entity<AppState>,
	level: ViewLevel,
	sort: SortOrder,
	/// Set by Alt+O to open the sort button's menu the next time the panel is drawn.
	open_sort_menu: Rc<Cell<bool>>,
	filter: Entity<InputState>,
	/// The panel's own keyboard focus, taken when a row is clicked, so ↑/↓, Enter and
	/// Ctrl+Enter work on the library.
	focus: FocusHandle,
	/// Counts Tab presses; a new number restarts the focus line's fade.
	focus_flash: usize,
	query: String,
	/// The index the tree was built from (rebuilt when the library changes).
	built_from: Option<Arc<Index>>,
	/// A newer index whose tree is being built on a background thread.
	building: Option<Arc<Index>>,
	tree: Vec<ArtistNode>,
	/// Lower-case copies of the names, made once per library change so filtering doesn't
	/// re-lowercase every name on each keystroke.
	lower: LowerNames,
	/// Albums and tracks in name order, sorted once per library change so the sort button
	/// doesn't re-sort the whole library on every keystroke.
	sorted: SortedOrders,
	expanded_artists: HashSet<String>,
	expanded_albums: ExpandedAlbums,
	rows: Vec<Row>,
	/// The keyboard cursor: the row ↑/↓, →/← and Enter act on, and whose long name slides.
	selected: Option<usize>,
	/// The highlighted rows. Usually just the cursor's row; Ctrl+click, Shift+click and Ctrl+A
	/// pick more. Kept as rows rather than row numbers, so opening or closing an artist above
	/// doesn't move the highlight onto other rows.
	selection: HashSet<Row>,
	/// Where a Shift+click range starts: the row last clicked without Shift.
	anchor: Option<Row>,
	/// How many tracks the highlighted rows hold, for the bar under the list. Counted when the
	/// selection changes, not on every redraw. Only kept up to date for two or more rows.
	selection_tracks: usize,
	/// Which button of the bar under the list has the keyboard, if any (see
	/// `enter_selection_bar`). `None` while the keyboard is on the rows.
	bar_focus: Option<BarButton>,
	/// Which pill above the list (releases / artists / tracks / sort) has the keyboard, if
	/// any. W on the top row moves up here; `None` while the keyboard is on the rows.
	pill_focus: Option<Pill>,
	scroll: UniformListScrollHandle,
	/// True while the history button is on: the panel shows recently played tracks instead
	/// of the library.
	show_history: bool,
	scroll_history: UniformListScrollHandle,
	/// The highlighted history row. Separate from `selected`, so the library keeps its own
	/// highlight while the history is shown.
	history_selected: Option<usize>,
	/// How many plays the history had, and when the newest started, when the panel last drew
	/// it. A change means the list needs redrawing.
	history_marker: (usize, u64),
	/// True while the scrollbar is being dragged; rows then show no hover highlight.
	scrollbar_drag: Rc<Cell<bool>>,
	/// The row under the mouse, as of the last mouse move; a long name on it slides.
	hovered: Option<usize>,
	/// True after an arrow key moved the highlight, until the mouse moves again. Rows then show
	/// no hover tint, "+" button or sliding name, so the row the pointer happens to rest on
	/// (often a different one once the list has scrolled) doesn't light up. The highlighted
	/// row shows its "+" button instead.
	keyboard_nav: bool,
	/// When the mouse entered the hovered row; a long name starts sliding from this moment.
	hover_started: Instant,
	/// When the highlight moved to the selected row; its long name slides from this moment.
	selected_started: Instant,
}

/// The buttons of the bar shown under the list while several rows are picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarButton {
	/// Add the picked tracks to the current playlist.
	Add,
	/// Put the picked tracks in a new playlist.
	NewPlaylist,
}

/// The pills above the list, left to right, as the keyboard steps through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pill {
	/// One of the "N releases / artists / tracks" buttons.
	Level(ViewLevel),
	/// The sort button at the right end.
	Sort,
}

/// The pills in the order they are shown.
const PILLS: [Pill; 4] = [
	Pill::Level(ViewLevel::Albums),
	Pill::Level(ViewLevel::Artists),
	Pill::Level(ViewLevel::Tracks),
	Pill::Sort,
];

/// The pill `delta` steps to the left (negative) or right of `pill`, stopping at the ends.
fn step_pill(pill: Pill, delta: isize) -> Pill {
	let at = PILLS.iter().position(|&p| p == pill).unwrap_or(0);
	let next = at.saturating_add_signed(delta).min(PILLS.len() - 1);
	PILLS[next]
}

/// Whether W (or ↑) should leave the list for the pills: on the top row, or with no row
/// highlighted (for example right after switching views, or when nothing matches).
fn up_leaves_the_list(selected: Option<usize>) -> bool {
	selected.is_none_or(|index| index == 0)
}

/// Group names for the rows of the two lists, so a row's "+" button shows while it is hovered.
const LIBRARY_ROW_GROUP: &str = "library-row";
const HISTORY_ROW_GROUP: &str = "history-row";

const ROW_HEIGHT: f32 = 26.0;

/// Sent when the left button goes down on a track. The playlist takes it from there: if the
/// mouse then moves far enough, the track is being dragged and can be dropped into a playlist.
pub struct TrackPressed {
	/// The pressed track's file.
	pub paths: Vec<PathBuf>,
	/// Where the mouse was, in window pixels.
	pub position: Point<Pixels>,
}

impl EventEmitter<TrackPressed> for LibraryPanel {}

/// Sent after the selected rows were put into a new playlist, so its tab can offer to be
/// renamed straight away.
pub struct PlaylistCreated {
	/// The new playlist's index.
	pub playlist: usize,
}

impl EventEmitter<PlaylistCreated> for LibraryPanel {}

/// The expanded albums: artist name → titles of that artist's open albums. Kept by name so
/// albums stay open when the tree is rebuilt, and nested so a lookup can use the names as they
/// are (`&str`) instead of copying them into a new key each time.
type ExpandedAlbums = HashMap<String, HashSet<String>>;

/// Whether `artist`'s album `title` is expanded.
fn is_album_expanded(expanded: &ExpandedAlbums, artist: &str, title: &str) -> bool {
	expanded
		.get(artist)
		.is_some_and(|titles| titles.contains(title))
}

/// Every artist's name, for opening the whole artist tree at once.
fn all_artists(tree: &[ArtistNode]) -> HashSet<String> {
	tree.iter().map(|artist| artist.name.clone()).collect()
}

/// Every album, by artist, for opening every album at once.
fn all_albums(tree: &[ArtistNode]) -> ExpandedAlbums {
	tree.iter()
		.map(|artist| {
			let titles = artist.albums.iter().map(|a| a.title.clone()).collect();
			(artist.name.clone(), titles)
		})
		.collect()
}

/// Lower-case names for case-insensitive filtering.
#[derive(Default)]
struct LowerNames {
	/// `artists[ai]` is the name of `tree[ai]`.
	artists: Vec<String>,
	/// `albums[ai][bi]` is the title of `tree[ai].albums[bi]`.
	albums: Vec<Vec<String>>,
	/// `track_titles[i]` is the title of library track `i` (an index into `Index::tracks`).
	track_titles: Vec<String>,
}

impl LowerNames {
	fn new(tree: &[ArtistNode], index: &Index) -> Self {
		Self {
			artists: tree.iter().map(|a| a.name.to_lowercase()).collect(),
			albums: tree
				.iter()
				.map(|a| a.albums.iter().map(|b| b.title.to_lowercase()).collect())
				.collect(),
			track_titles: index
				.tracks
				.iter()
				.map(|t| t.display_title().to_lowercase())
				.collect(),
		}
	}
}

/// Every album and every track, in A–Z and Z–A name order.
///
/// Filtering keeps rows in the order it finds them, so filtering these ready-sorted lists gives
/// sorted results without sorting again. Ties (equal names) stay in library order.
#[derive(Default)]
struct SortedOrders {
	/// `(artist, album)` positions in the tree.
	albums_asc: Vec<(usize, usize)>,
	albums_desc: Vec<(usize, usize)>,
	/// `(artist, album, position in the album)`.
	tracks_asc: Vec<(usize, usize, usize)>,
	tracks_desc: Vec<(usize, usize, usize)>,
}

impl SortedOrders {
	fn new(tree: &[ArtistNode], lower: &LowerNames) -> Self {
		let albums: Vec<(usize, usize)> = tree
			.iter()
			.enumerate()
			.flat_map(|(ai, a)| (0..a.albums.len()).map(move |bi| (ai, bi)))
			.collect();
		let tracks: Vec<(usize, usize, usize)> = albums
			.iter()
			.flat_map(|&(ai, bi)| (0..tree[ai].albums[bi].tracks.len()).map(move |ti| (ai, bi, ti)))
			.collect();
		let album_name = |&(ai, bi): &(usize, usize)| lower.albums[ai][bi].as_str();
		let track_title = |&(ai, bi, ti): &(usize, usize, usize)| {
			lower.track_titles[tree[ai].albums[bi].tracks[ti]].as_str()
		};
		// `sort_by` is stable, so equal names keep their library order.
		let sorted_albums = |order: SortOrder| {
			let mut v = albums.clone();
			v.sort_by(|a, b| order.compare(album_name(a), album_name(b)));
			v
		};
		let sorted_tracks = |order: SortOrder| {
			let mut v = tracks.clone();
			v.sort_by(|a, b| order.compare(track_title(a), track_title(b)));
			v
		};
		Self {
			albums_asc: sorted_albums(SortOrder::NameAsc),
			albums_desc: sorted_albums(SortOrder::NameDesc),
			tracks_asc: sorted_tracks(SortOrder::NameAsc),
			tracks_desc: sorted_tracks(SortOrder::NameDesc),
		}
	}

	/// Albums in `sort` order, or `None` for library order (walk the tree instead).
	fn albums(&self, sort: SortOrder) -> Option<&[(usize, usize)]> {
		match sort {
			SortOrder::Library => None,
			SortOrder::NameAsc => Some(&self.albums_asc),
			SortOrder::NameDesc => Some(&self.albums_desc),
		}
	}

	/// Tracks in `sort` order, or `None` for library order.
	fn tracks(&self, sort: SortOrder) -> Option<&[(usize, usize, usize)]> {
		match sort {
			SortOrder::Library => None,
			SortOrder::NameAsc => Some(&self.tracks_asc),
			SortOrder::NameDesc => Some(&self.tracks_desc),
		}
	}
}

/// Everything the panel derives from a library index. Built on a background thread, because
/// grouping, lower-casing and sorting a big library takes long enough to freeze the window.
struct LibraryData {
	index: Arc<Index>,
	tree: Vec<ArtistNode>,
	lower: LowerNames,
	sorted: SortedOrders,
}

impl LibraryData {
	fn build(index: Arc<Index>) -> Self {
		let tree = index.tree();
		let lower = LowerNames::new(&tree, &index);
		let sorted = SortedOrders::new(&tree, &lower);
		Self {
			index,
			tree,
			lower,
			sorted,
		}
	}
}

impl LibraryPanel {
	/// A library panel.
	pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let filter = cx.new(|cx| InputState::new(cx).placeholder("Filter library…"));
		cx.subscribe_in(
			&filter,
			window,
			|this, input, event: &InputEvent, window, cx| {
				match event {
					InputEvent::Change => {
						this.query = input.read(cx).value().trim().to_lowercase();
						this.rebuild_rows();
						this.clear_selection();
						cx.notify();
					}
					// Esc leaves the filter but keeps its text; the library list gets the keyboard
					// back, so ↑/↓ and Enter work on the filtered rows.
					InputEvent::Escape => this.take_focus(window, cx),
					InputEvent::PressEnter { .. } => {}
				}
			},
		)
		.detach();
		// The app state changes about ten times a second while music plays (the playback
		// position). Only redraw when something this panel shows has changed.
		cx.observe(&state, |this, _, cx| {
			// A new tree is built in the background; the panel redraws when it's ready.
			this.sync_tree(cx);
			if this.show_history && this.sync_history_marker(cx) {
				cx.notify();
			}
		})
		.detach();
		// The library at startup is the empty placeholder, so building it here is instant.
		let initial = LibraryData::build(state.read(cx).library.clone());
		let mut this = Self {
			state,
			level: ViewLevel::default(),
			sort: SortOrder::default(),
			open_sort_menu: Rc::new(Cell::new(false)),
			filter,
			focus: cx.focus_handle(),
			focus_flash: 0,
			query: String::new(),
			built_from: None,
			building: None,
			tree: Vec::new(),
			lower: LowerNames::default(),
			sorted: SortedOrders::default(),
			expanded_artists: HashSet::new(),
			expanded_albums: ExpandedAlbums::new(),
			rows: Vec::new(),
			selected: None,
			selection: HashSet::new(),
			anchor: None,
			selection_tracks: 0,
			bar_focus: None,
			pill_focus: None,
			scroll: UniformListScrollHandle::new(),
			show_history: false,
			scroll_history: UniformListScrollHandle::new(),
			history_selected: None,
			history_marker: (0, 0),
			scrollbar_drag: Rc::new(Cell::new(false)),
			hovered: None,
			keyboard_nav: false,
			hover_started: Instant::now(),
			selected_started: Instant::now(),
		};
		this.apply(initial);
		this
	}

	/// If the library changed, start building its tree on a background thread. The panel keeps
	/// showing the old tree until the new one is ready.
	fn sync_tree(&mut self, cx: &mut Context<Self>) {
		let library = self.state.read(cx).library.clone();
		let is_library =
			|b: &Option<Arc<Index>>| b.as_ref().is_some_and(|b| Arc::ptr_eq(b, &library));
		if is_library(&self.built_from) {
			// Already showing it (forget any older build still running).
			self.building = None;
			return;
		}
		if is_library(&self.building) {
			return; // already being built
		}
		self.building = Some(library.clone());
		let build = cx
			.background_executor()
			.spawn(async move { LibraryData::build(library) });
		cx.spawn(async move |this, cx| {
			let data = build.await;
			let _ = this.update(cx, |this, cx| {
				// Only use it if no newer library arrived while it was being built.
				if this
					.building
					.as_ref()
					.is_some_and(|b| Arc::ptr_eq(b, &data.index))
				{
					this.building = None;
					this.apply(data);
					cx.notify();
				}
			});
		})
		.detach();
	}

	/// Show a newly built library.
	fn apply(&mut self, data: LibraryData) {
		self.tree = data.tree;
		self.lower = data.lower;
		self.sorted = data.sorted;
		self.built_from = Some(data.index);
		self.clear_selection();
		self.rebuild_rows();
	}

	fn index(&self) -> &Index {
		self.built_from.as_deref().expect("tree built")
	}

	/// Flatten the tree into visible rows for the current view level, applying the filter.
	fn rebuild_rows(&mut self) {
		// Row numbers are about to change, so the hovered number would point at another row.
		self.hovered = None;
		let q = self.query.as_str();
		self.rows = match self.level {
			ViewLevel::Artists => rows_artists(
				&self.tree,
				&self.lower,
				q,
				&self.expanded_artists,
				&self.expanded_albums,
				self.sort,
			),
			ViewLevel::Albums => rows_albums(
				&self.tree,
				&self.lower,
				q,
				&self.expanded_albums,
				self.sorted.albums(self.sort),
			),
			ViewLevel::Tracks => {
				rows_tracks(&self.tree, &self.lower, q, self.sorted.tracks(self.sort))
			}
		};
		self.forget_hidden_rows();
	}

	/// Drop highlighted rows that are no longer shown (e.g. the tracks of an album that was
	/// just closed), so actions on the selection never include rows you can't see.
	fn forget_hidden_rows(&mut self) {
		if self.selection.is_empty() {
			return;
		}
		let shown: HashSet<Row> = self.rows.iter().copied().collect();
		self.selection.retain(|row| shown.contains(row));
		if self.anchor.is_some_and(|row| !shown.contains(&row)) {
			self.anchor = None;
		}
		self.count_selection();
	}

	/// Switch between the artist tree, the flat album list and the flat track list.
	fn set_level(&mut self, level: ViewLevel, cx: &mut Context<Self>) {
		if self.level == level {
			return;
		}
		self.level = level;
		self.clear_selection();
		self.rebuild_rows();
		self.scroll.scroll_to_item(0, ScrollStrategy::Top);
		cx.notify();
	}

	/// Change the order the list is shown in.
	fn set_sort(&mut self, sort: SortOrder, cx: &mut Context<Self>) {
		if self.sort == sort {
			return;
		}
		self.sort = sort;
		self.clear_selection();
		self.rebuild_rows();
		self.scroll.scroll_to_item(0, ScrollStrategy::Top);
		cx.notify();
	}

	/// The pill at the end of the level-button row that opens the sort menu. Styled like the
	/// level buttons, and highlighted while a sort other than library order is active.
	fn sort_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
		// A weak handle: it lets the menu reach this panel without keeping the panel alive.
		let panel = cx.entity().downgrade();
		let current = self.sort;
		let icon = match current {
			SortOrder::NameDesc => IconName::SortDescending,
			_ => IconName::SortAscending,
		};
		Button::new("lib-sort")
			.icon(icon)
			.label(current.button_label())
			.xsmall()
			.rounded(px(999.))
			.custom(level_button_style(current != SortOrder::Library, cx))
			.selected(self.pill_focus == Some(Pill::Sort))
			.tooltip("Sort")
			.dropdown_menu_with_anchor(Corner::TopRight, move |menu: PopupMenu, _, _| {
				SortOrder::ALL.into_iter().fold(menu, |menu, choice| {
					let panel = panel.clone();
					menu.item(
						PopupMenuItem::new(choice.label())
							.checked(current == choice)
							.on_click(move |_, cx| {
								// Fails only if the panel was closed; then there is nothing to sort.
								let _ = panel.update(cx, |this, cx| this.set_sort(choice, cx));
							}),
					)
				})
			})
			.open_request(self.open_sort_menu.clone())
	}

	/// A rounded "N releases" / "N artists" / "N tracks" button that switches to `level`.
	fn level_button(
		&self,
		level: ViewLevel,
		count: usize,
		noun: &str,
		cx: &mut Context<Self>,
	) -> Button {
		let id = match level {
			ViewLevel::Artists => "lib-level-artists",
			ViewLevel::Albums => "lib-level-albums",
			ViewLevel::Tracks => "lib-level-tracks",
		};
		Button::new(id)
			.label(format!("{count} {noun}"))
			.xsmall()
			.rounded(px(999.))
			.custom(level_button_style(self.level == level, cx))
			.selected(self.pill_focus == Some(Pill::Level(level)))
			.on_click(cx.listener(move |this, _, _, cx| this.set_level(level, cx)))
	}

	/// Library files under a row, in play order.
	fn paths(&self, row: Row) -> Vec<PathBuf> {
		let index = self.index();
		let album_paths = |ai: usize, bi: usize| {
			self.tree[ai].albums[bi]
				.tracks
				.iter()
				.map(|&i| index.tracks[i].path.clone())
				.collect::<Vec<_>>()
		};
		match row {
			Row::Artist(ai) => (0..self.tree[ai].albums.len())
				.flat_map(|bi| album_paths(ai, bi))
				.collect(),
			Row::Album(ai, bi) => album_paths(ai, bi),
			Row::Track(ai, bi, ti) => {
				vec![
					index.tracks[self.tree[ai].albums[bi].tracks[ti]]
						.path
						.clone(),
				]
			}
		}
	}

	fn row_name(&self, row: Row) -> String {
		match row {
			Row::Artist(ai) => self.tree[ai].name.clone(),
			Row::Album(ai, bi) => self.tree[ai].albums[bi].title.clone(),
			Row::Track(ai, bi, ti) => {
				self.index().tracks[self.tree[ai].albums[bi].tracks[ti]].display_title()
			}
		}
	}

	/// Open a closed artist or album row, or close an open one.
	fn toggle(&mut self, row: Row) {
		let open = match row {
			Row::Artist(ai) => self.expanded_artists.contains(&self.tree[ai].name),
			Row::Album(ai, bi) => {
				let artist = &self.tree[ai];
				self.expanded_albums
					.get(&artist.name)
					.is_some_and(|albums| albums.contains(&artist.albums[bi].title))
			}
			Row::Track(..) => return,
		};
		self.set_expanded(row, !open);
	}

	/// Open (`true`) or close (`false`) an artist or album row. Asking for the state a row is
	/// already in changes nothing.
	fn set_expanded(&mut self, row: Row, open: bool) {
		match row {
			Row::Artist(ai) => {
				let name = &self.tree[ai].name;
				if open {
					self.expanded_artists.insert(name.clone());
				} else {
					self.expanded_artists.remove(name);
				}
			}
			Row::Album(ai, bi) => {
				let artist = &self.tree[ai];
				let title = &artist.albums[bi].title;
				if open {
					self.expanded_albums
						.entry(artist.name.clone())
						.or_default()
						.insert(title.clone());
				} else if let Some(albums) = self.expanded_albums.get_mut(&artist.name) {
					albums.remove(title);
					if albums.is_empty() {
						self.expanded_albums.remove(&artist.name);
					}
				}
			}
			Row::Track(..) => return,
		}
		self.rebuild_rows();
	}

	/// Open every row one level down in the current view: every artist in the artist tree,
	/// every album in the album list. The track list has nothing to open.
	fn expand_all(&mut self, cx: &mut Context<Self>) {
		match self.level {
			ViewLevel::Artists => self.expanded_artists = all_artists(&self.tree),
			ViewLevel::Albums => self.expanded_albums = all_albums(&self.tree),
			ViewLevel::Tracks => return,
		}
		self.after_bulk_toggle(cx);
	}

	/// Close every open artist and album.
	fn collapse_all(&mut self, cx: &mut Context<Self>) {
		self.expanded_artists.clear();
		self.expanded_albums.clear();
		self.after_bulk_toggle(cx);
	}

	/// After many rows opened or closed at once: the highlighted row number no longer points
	/// at the same row, so drop the highlight and go back to the top.
	fn after_bulk_toggle(&mut self, cx: &mut Context<Self>) {
		self.clear_selection();
		self.rebuild_rows();
		self.scroll.scroll_to_item(0, ScrollStrategy::Top);
		cx.notify();
	}

	/// The clock button in the LIBRARY heading: shows the recently played tracks in place of the
	/// library, and brings the library back when pressed again.
	fn history_button(&self, cx: &mut Context<Self>) -> Button {
		Button::new("lib-history")
			.icon(IconName::History)
			.ghost()
			.xsmall()
			.tooltip("History")
			.selected(self.show_history)
			.on_click(cx.listener(|this, _, _, cx| {
				this.show_history = !this.show_history;
				this.history_selected = None;
				this.hovered = None;
				this.sync_history_marker(cx);
				cx.notify();
			}))
	}

	/// Remember the history's current size and newest play. True if that differs from what
	/// the panel last drew.
	fn sync_history_marker(&mut self, cx: &App) -> bool {
		let entries = self.state.read(cx).history.entries();
		let marker = (entries.len(), entries.first().map_or(0, |e| e.played_at));
		let changed = marker != self.history_marker;
		if changed {
			// A new play goes in at the top, so the highlighted track is now one row lower.
			self.history_selected = shift_for_new_play(self.history_selected, entries.len());
		}
		self.history_marker = marker;
		changed
	}

	/// The file of history row `index`.
	fn history_path(&self, index: usize, cx: &App) -> Option<PathBuf> {
		let state = self.state.read(cx);
		state.history.entries().get(index).map(|e| e.path.clone())
	}

	/// Highlight history row `index`. A long name on it starts sliding from now.
	fn select_history(&mut self, index: usize) {
		self.history_selected = Some(index);
		self.selected_started = Instant::now();
	}

	/// ↑/↓ in the history: move the highlight by `delta` rows and keep it in view.
	fn move_history_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
		let len = self.state.read(cx).history.entries().len();
		let Some(next) = step_selection(self.history_selected, delta, len) else {
			return;
		};
		self.select_history(next);
		let strategy = if delta < 0 {
			ScrollStrategy::Top
		} else {
			ScrollStrategy::Bottom
		};
		self.scroll_history.scroll_to_item(next, strategy);
		cx.notify();
	}

	/// A click on history row `index`: highlight it; a double-click also plays it.
	fn click_history(&mut self, index: usize, event: &ClickEvent, cx: &mut Context<Self>) {
		self.select_history(index);
		if matches!(event, ClickEvent::Mouse(m) if m.down.click_count >= 2) {
			self.activate_history(index, cx);
		}
		cx.notify();
	}

	/// Play history row `index` (a double-click or Enter): the track is added to the current
	/// playlist and starts, as with a track in the library.
	fn activate_history(&mut self, index: usize, cx: &mut Context<Self>) {
		let Some(path) = self.history_path(index, cx) else {
			return;
		};
		update_state(&self.state, cx, |s| {
			let p = s.active_or_new_playlist("Library");
			let at = s.insert_library_tracks(p, None, vec![path]);
			s.play_playlist(p, at);
		});
	}

	/// Add history row `index` to the end of the current playlist.
	fn append_history(&mut self, index: usize, cx: &mut Context<Self>) {
		let Some(path) = self.history_path(index, cx) else {
			return;
		};
		update_state(&self.state, cx, |s| {
			let p = s.active_or_new_playlist("Library");
			s.insert_library_tracks(p, None, vec![path]);
		});
	}

	/// The left button went down on history row `index`; tell the playlist, which turns the
	/// press into a drag once the mouse moves far enough.
	fn press_history(&mut self, index: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
		if let Some(path) = self.history_path(index, cx) {
			cx.emit(TrackPressed {
				paths: vec![path],
				position: event.position,
			});
		}
	}

	/// The list of recently played tracks, newest first, or a note when nothing was played yet.
	fn history_list(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
		let muted = cx.theme().muted_foreground;
		let count = self.state.read(cx).history.entries().len();
		if count == 0 {
			return div()
				.px_3()
				.text_sm()
				.text_color(muted)
				.child("No plays yet")
				.into_any_element();
		}
		div()
			.relative()
			.flex_1()
			.min_h_0()
			.on_scroll_wheel(
				cx.listener(|this, _: &ScrollWheelEvent, _, cx| this.clear_hover_on_scroll(cx)),
			)
			.child(
				uniform_list(
					"history-rows",
					count,
					cx.processor(|this, range, _window, cx| this.render_history_rows(range, cx)),
				)
				.track_scroll(self.scroll_history.clone())
				.size_full(),
			)
			.child(Scrollbar::new(
				"history-scrollbar",
				&self.scroll_history,
				&self.scrollbar_drag,
			))
			.into_any_element()
	}

	/// The rows `range` of the history list: the track's name and artist (or its file name if
	/// it has left the library) and when it was played.
	fn render_history_rows(
		&mut self,
		range: std::ops::Range<usize>,
		cx: &mut Context<Self>,
	) -> Vec<gpui::AnyElement> {
		let theme = cx.theme();
		let (list_active, list_hover, muted) =
			(theme.list_active, theme.list_hover, theme.muted_foreground);
		let mono_font = theme.mono_font_family.clone();
		let fonts = ScriptFonts::current(cx);
		let order = format::date_order();
		// Read what the rows show first: reading the state borrows `cx`, which the click
		// handlers below need to borrow again.
		let rows: Vec<(usize, SharedString, String)> = {
			let state = self.state.read(cx);
			range
				.filter_map(|i| state.history.entries().get(i).map(|entry| (i, entry)))
				.map(|(i, entry)| {
					let label = match state.track(&entry.path) {
						Some(t) => format!("{} — {}", t.display_title(), t.display_artist()),
						None => entry
							.path
							.file_stem()
							.map(|name| name.to_string_lossy().into_owned())
							.unwrap_or_default(),
					};
					(
						i,
						label.into(),
						format::history_stamp(entry.played_at, order),
					)
				})
				.collect()
		};
		let scrolling = self.scrollbar_drag.get();
		// No hover effects while dragging the scrollbar or right after arrow-key navigation.
		let no_hover = scrolling || self.keyboard_nav;
		rows.into_iter()
			.map(|(i, label, stamp)| {
				let selected = self.history_selected == Some(i);
				let hovered = self.hovered == Some(i) && !no_hover;
				// As in the library: the highlighted row slides a long name from when the
				// highlight arrived, a hovered row from when the mouse arrived.
				let slide_from = if selected && !scrolling {
					Some(self.selected_started)
				} else if hovered {
					Some(self.hover_started)
				} else {
					None
				};
				h_flex()
					.id(("history-row", i))
					.w_full()
					.h(rems_from_px(ROW_HEIGHT))
					.px_2()
					.gap_1()
					.text_sm()
					.cursor_default()
					.when(selected, |d| d.bg(list_active))
					.when(!selected && !no_hover, |d| d.hover(|d| d.bg(list_hover)))
					.child(if let Some(started) = slide_from {
						let name = text_cell(
							div().flex_shrink_0().whitespace_nowrap().text_color(muted),
							label,
							&fonts,
						);
						marquee("marquee", name, started).into_any_element()
					} else {
						text_cell(
							div().flex_1().min_w_0().truncate().text_color(muted),
							label,
							&fonts,
						)
						.into_any_element()
					})
					.child(
						div()
							.flex_shrink_0()
							.text_sm()
							.font_family(mono_font.clone())
							.text_color(muted)
							.child(stamp),
					)
					.group(HISTORY_ROW_GROUP)
					// A fixed-size slot, so the text doesn't move when the button appears. Shown
					// while the mouse is over this row, or on the highlighted row while the arrow
					// keys are in use, as in the library list.
					.child(
						div()
							.size_5()
							.flex_shrink_0()
							.invisible()
							.when(!no_hover, |d| {
								d.group_hover(HISTORY_ROW_GROUP, |s| s.visible())
							})
							.when(self.keyboard_nav && selected, |d| d.visible())
							.child(
								Button::new(("history-add", i))
									.icon(IconName::Plus)
									.ghost()
									.xsmall()
									.tooltip("Add to current playlist")
									// Pressing the button shouldn't also pick up the track.
									.on_mouse_down(MouseButton::Left, |_, _, cx| {
										cx.stop_propagation()
									})
									.on_click(cx.listener(move |this, _, _, cx| {
										cx.stop_propagation();
										this.append_history(i, cx);
									})),
							),
					)
					.on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
						this.set_hovered(i, *is_hovered, cx)
					}))
					// A press may become a drag into the playlist.
					.on_mouse_down(
						MouseButton::Left,
						cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
							this.press_history(i, ev, cx)
						}),
					)
					.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
						window.focus(&this.focus);
						this.click_history(i, ev, cx)
					}))
					.into_any_element()
			})
			.collect()
	}

	/// The "⋯" button in the LIBRARY heading, with Expand All and Collapse All. Hidden in the
	/// track list, where there is nothing to open or close.
	fn tree_menu_button(&self, cx: &mut Context<Self>) -> Option<DropdownMenu> {
		if self.level == ViewLevel::Tracks {
			return None;
		}
		let panel = cx.entity().downgrade();
		Some(
			Button::new("lib-tree-menu")
				.icon(IconName::Ellipsis)
				.ghost()
				.xsmall()
				.tooltip("Library options")
				.dropdown_menu_with_anchor(Corner::TopRight, move |menu: PopupMenu, _, _| {
					let expand = panel.clone();
					let collapse = panel.clone();
					menu.item(PopupMenuItem::new("Expand All").on_click(move |_, cx| {
						// Fails only if the panel was closed; then there is nothing to expand.
						let _ = expand.update(cx, |this, cx| this.expand_all(cx));
					}))
					.item(PopupMenuItem::new("Collapse All").on_click(move |_, cx| {
						let _ = collapse.update(cx, |this, cx| this.collapse_all(cx));
					}))
				}),
		)
	}

	/// →: open the highlighted artist or album. Tracks and open rows stay as they are.
	fn expand_selected(&mut self, cx: &mut Context<Self>) {
		let Some(index) = self.selected else {
			return;
		};
		if !is_open(&self.rows, index)
			&& let Some(&row) = self.rows.get(index)
		{
			// Rows above the highlighted one don't change, so its index stays right.
			self.set_expanded(row, true);
			cx.notify();
		}
	}

	/// ←: close the highlighted artist or album; on a track or a closed row, highlight the
	/// row it belongs to instead (its album, or its artist), so you can close that next.
	fn collapse_selected(&mut self, cx: &mut Context<Self>) {
		let Some(index) = self.selected else {
			return;
		};
		if is_open(&self.rows, index) {
			self.set_expanded(self.rows[index], false);
		} else if let Some(parent) = parent_index(&self.rows, index) {
			self.select(parent);
			self.scroll.scroll_to_item(parent, ScrollStrategy::Top);
		}
		cx.notify();
	}

	fn click(&mut self, index: usize, event: &ClickEvent, cx: &mut Context<Self>) {
		let Some(&row) = self.rows.get(index) else {
			return;
		};
		// Shift and Ctrl (⌘ on macOS) clicks only change which rows are picked; they don't
		// open, close or play anything.
		let modifiers = event.modifiers();
		if modifiers.shift || modifiers.secondary() {
			self.pick(index, modifiers.shift, modifiers.secondary());
			cx.notify();
			return;
		}
		self.select(index);
		let double = matches!(event, ClickEvent::Mouse(m) if m.down.click_count >= 2);
		if !double {
			self.toggle(row);
			cx.notify();
			return;
		}
		self.activate(index, cx);
		// The double-click's first click toggled; undo that.
		if !matches!(row, Row::Track(..)) {
			self.toggle(row);
		}
		cx.notify();
	}

	/// Play row `index`, as a double-click (or Enter) does: an artist or album opens as its own
	/// playlist (an existing tab with the same name and tracks is opened as it is, not
	/// rebuilt); a track is added to the current playlist.
	fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
		let Some(&row) = self.rows.get(index) else {
			return;
		};
		let paths = self.paths(row);
		let name = self.row_name(row);
		update_state(&self.state, cx, |s| match row {
			Row::Artist(_) | Row::Album(..) => {
				let p = s.open_or_create_playlist(&name, paths);
				s.play_playlist_from_start(p);
			}
			Row::Track(..) => {
				let p = s.active_or_new_playlist("Library");
				let at = s.insert_library_tracks(p, None, paths);
				s.play_playlist(p, at);
			}
		});
	}

	/// Highlight row `index` on its own (any other highlighted rows are let go), and start
	/// Shift+click ranges from it. A long name on it starts sliding from now.
	fn select(&mut self, index: usize) {
		self.move_cursor(index);
		self.selection.clear();
		self.bar_focus = None;
		self.pill_focus = None;
		if let Some(&row) = self.rows.get(index) {
			self.selection.insert(row);
			self.anchor = Some(row);
		}
		self.selection_tracks = 0;
	}

	/// Put the keyboard cursor on row `index` without changing which rows are highlighted.
	fn move_cursor(&mut self, index: usize) {
		if self.selected != Some(index) {
			self.selected_started = Instant::now();
		}
		self.selected = Some(index);
	}

	/// No cursor and no highlighted rows.
	fn clear_selection(&mut self) {
		self.selected = None;
		self.selection.clear();
		self.anchor = None;
		self.selection_tracks = 0;
		self.bar_focus = None;
	}

	/// A Shift+click (`range`) and/or Ctrl+click (`keep`) on row `index`. Shift picks every row
	/// from the anchor to this one; with Ctrl as well they are added to the rows already
	/// picked. Ctrl alone adds or removes just this row.
	fn pick(&mut self, index: usize, range: bool, keep: bool) {
		let Some(&row) = self.rows.get(index) else {
			return;
		};
		// A click puts the keyboard back on the rows.
		self.bar_focus = None;
		self.pill_focus = None;
		let anchor = self
			.anchor
			.and_then(|anchor| self.rows.iter().position(|&r| r == anchor));
		match (range, anchor) {
			(true, Some(anchor)) => {
				if !keep {
					self.selection.clear();
				}
				let (first, last) = (anchor.min(index), anchor.max(index));
				self.selection.extend(&self.rows[first..=last]);
			}
			// Shift+click with nothing to start from picks just this row.
			(true, None) => {
				self.select(index);
				return;
			}
			(false, _) => {
				if !self.selection.remove(&row) {
					self.selection.insert(row);
				}
				self.anchor = Some(row);
			}
		}
		self.move_cursor(index);
		self.count_selection();
	}

	/// Ctrl+A: highlight every row shown. While filtering that is only the matching rows.
	fn select_all(&mut self, cx: &mut Context<Self>) {
		if self.show_history || self.rows.is_empty() {
			return;
		}
		self.selection = self.rows.iter().copied().collect();
		self.anchor = self.rows.first().copied();
		if self.selected.is_none() {
			self.move_cursor(0);
		}
		self.count_selection();
		cx.notify();
	}

	/// Whether several rows are highlighted, so actions work on all of them.
	fn has_multiple(&self) -> bool {
		self.selection.len() > 1
	}

	/// Recount the tracks the highlighted rows hold (see `selection_tracks`).
	fn count_selection(&mut self) {
		self.selection_tracks = if self.has_multiple() {
			selection_leaves(&self.rows, &self.selection)
				.into_iter()
				.map(|row| self.track_count(row))
				.sum()
		} else {
			// The bar is gone, so its buttons can't have the keyboard.
			self.bar_focus = None;
			0
		};
	}

	/// How many tracks are inside a row: all of an artist's or album's, or 1 for a track.
	fn track_count(&self, row: Row) -> usize {
		match row {
			Row::Artist(ai) => self.tree[ai].albums.iter().map(|b| b.tracks.len()).sum(),
			Row::Album(ai, bi) => self.tree[ai].albums[bi].tracks.len(),
			Row::Track(..) => 1,
		}
	}

	/// The files of every highlighted row, in list order and without repeats (see
	/// [`selection_leaves`]).
	fn selection_paths(&self) -> Vec<PathBuf> {
		selection_leaves(&self.rows, &self.selection)
			.into_iter()
			.flat_map(|row| self.paths(row))
			.collect()
	}

	/// Put the highlighted rows' tracks into a new playlist ("Playlist N"), show it, and
	/// (with `play`) start playing it. Its tab then offers to be renamed.
	fn new_playlist_from_selection(&mut self, play: bool, cx: &mut Context<Self>) {
		let paths = self.selection_paths();
		if paths.is_empty() {
			return;
		}
		let playlist = update_state(&self.state, cx, |s| {
			let p = s.new_numbered_playlist();
			s.insert_library_tracks(p, None, paths);
			if play {
				s.play_playlist_from_start(p);
			}
			p
		});
		cx.emit(PlaylistCreated { playlist });
	}

	/// Add the highlighted rows' tracks to the end of the current playlist.
	fn append_selection(&mut self, cx: &mut Context<Self>) {
		let paths = self.selection_paths();
		if paths.is_empty() {
			return;
		}
		update_state(&self.state, cx, |s| {
			let p = s.active_or_new_playlist("Library");
			s.insert_library_tracks(p, None, paths);
		});
	}

	/// Ctrl+↓, or ↓ on the last row: move the keyboard from the rows to the bar's first
	/// button. Only while several rows are picked (otherwise there is no bar).
	fn enter_selection_bar(&mut self, cx: &mut Context<Self>) {
		if self.show_history || !self.has_multiple() {
			return;
		}
		self.keyboard_nav = true;
		self.bar_focus = Some(BarButton::Add);
		self.pill_focus = None;
		cx.notify();
	}

	/// W (or ↑) on the top row: the keyboard moves up to the pills, starting on the view
	/// shown now. The highlighted rows stay highlighted.
	fn enter_pills(&mut self, cx: &mut Context<Self>) {
		if self.show_history {
			return;
		}
		self.keyboard_nav = true;
		self.bar_focus = None;
		self.pill_focus = Some(Pill::Level(self.level));
		cx.notify();
	}

	/// S (or ↓) or Esc on the pills: the keyboard goes back to the list, highlighting the top
	/// row if none is highlighted (switching views clears the highlight).
	fn leave_pills(&mut self, cx: &mut Context<Self>) {
		self.pill_focus = None;
		if self.selected.is_none() && !self.rows.is_empty() {
			self.select(0);
			self.scroll.scroll_to_item(0, ScrollStrategy::Top);
		}
		cx.notify();
	}

	/// A / D (or ← / →) on the pills: highlight the pill `delta` steps away.
	fn step_pills(&mut self, delta: isize, cx: &mut Context<Self>) {
		if let Some(pill) = self.pill_focus {
			self.pill_focus = Some(step_pill(pill, delta));
			cx.notify();
		}
	}

	/// F or Enter on a pill: switch to its view, or open the sort menu. The keyboard stays on
	/// the pill, so S then goes down into the new list.
	fn press_pill(&mut self, pill: Pill, cx: &mut Context<Self>) {
		match pill {
			Pill::Level(level) => self.set_level(level, cx),
			Pill::Sort => {
				self.open_sort_menu.set(true);
				cx.notify();
			}
		}
	}

	/// ↑ or Esc in the bar: the keyboard goes back to the rows. The picked rows stay picked.
	fn leave_selection_bar(&mut self, cx: &mut Context<Self>) {
		self.bar_focus = None;
		cx.notify();
	}

	/// ← / → in the bar: highlight that button.
	fn focus_bar_button(&mut self, button: BarButton, cx: &mut Context<Self>) {
		self.bar_focus = Some(button);
		cx.notify();
	}

	/// Enter in the bar: press the highlighted button. The keyboard stays on it.
	fn press_bar_button(&mut self, button: BarButton, cx: &mut Context<Self>) {
		match button {
			BarButton::Add => self.append_selection(cx),
			BarButton::NewPlaylist => self.new_playlist_from_selection(false, cx),
		}
	}

	/// The bar under the list while several rows are highlighted: how many tracks they hold,
	/// and buttons to add them to the current playlist or to a new one.
	fn selection_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
		if !self.has_multiple() {
			return None;
		}
		let theme = cx.theme();
		let count = self.selection_tracks;
		let noun = if count == 1 { "track" } else { "tracks" };
		Some(
			h_flex()
				.px_2()
				.py_1()
				.gap_1()
				.items_center()
				.border_t_1()
				.border_color(theme.border)
				.child(
					div()
						.flex_1()
						.min_w_0()
						.truncate()
						.text_xs()
						.text_color(theme.muted_foreground)
						.child(format!("{count} {noun} selected")),
				)
				.child(
					Button::new("lib-selection-add")
						.label("Add")
						.ghost()
						.xsmall()
						.selected(self.bar_focus == Some(BarButton::Add))
						.tooltip("Add to the current playlist")
						.on_click(cx.listener(|this, _, _, cx| this.append_selection(cx))),
				)
				.child(
					Button::new("lib-selection-new")
						.label("New Playlist")
						.outline()
						.xsmall()
						.selected(self.bar_focus == Some(BarButton::NewPlaylist))
						.tooltip("Put them in a new playlist")
						.on_click(cx.listener(|this, _, _, cx| {
							this.new_playlist_from_selection(false, cx)
						})),
				),
		)
	}

	/// ↑/↓: move the highlight by `delta` rows and keep it in view.
	fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
		self.keyboard_nav = true;
		if self.show_history {
			self.move_history_selection(delta, cx);
			return;
		}
		let Some(next) = step_selection(self.selected, delta, self.rows.len()) else {
			return;
		};
		self.select(next);
		// Only scrolls if the row is off screen: to the top edge going up, the bottom going down.
		let strategy = if delta < 0 {
			ScrollStrategy::Top
		} else {
			ScrollStrategy::Bottom
		};
		self.scroll.scroll_to_item(next, strategy);
		cx.notify();
	}

	/// The mouse entered or left row `index`.
	fn set_hovered(&mut self, index: usize, is_hovered: bool, cx: &mut Context<Self>) {
		let hovered = if is_hovered {
			Some(index)
		} else if self.hovered == Some(index) {
			None
		} else {
			// Leaving a row that is no longer the hovered one: nothing to change.
			return;
		};
		if hovered != self.hovered {
			self.hovered = hovered;
			self.hover_started = Instant::now();
			cx.notify();
		}
	}

	/// The list scrolled under a still mouse. GPUI only reports hovering when the mouse moves,
	/// so the remembered row has slid away from the pointer; forget it so its long name stops
	/// sliding. The next mouse move hovers the row that is under the pointer now.
	fn clear_hover_on_scroll(&mut self, cx: &mut Context<Self>) {
		if self.hovered.take().is_some() {
			cx.notify();
		}
	}

	/// The mouse moved over the panel: hover effects come back after arrow-key navigation.
	/// The sliding name restarts, since the hovered row may have changed meanwhile.
	fn end_keyboard_nav(&mut self, cx: &mut Context<Self>) {
		if self.keyboard_nav {
			self.keyboard_nav = false;
			self.hover_started = Instant::now();
			cx.notify();
		}
	}

	/// The left button went down on row `index`. If it is one of several highlighted rows, or
	/// a track, tell the playlist, which turns the press into a drag once the mouse moves far
	/// enough. A press on a highlighted row picks up every highlighted row.
	fn press(&mut self, index: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
		let Some(&row) = self.rows.get(index) else {
			return;
		};
		// Shift and Ctrl clicks change the selection; they never pick rows up.
		if event.modifiers.shift || event.modifiers.secondary() {
			return;
		}
		let paths = if self.has_multiple() && self.selection.contains(&row) {
			self.selection_paths()
		} else if matches!(row, Row::Track(..)) {
			self.paths(row)
		} else {
			return;
		};
		cx.emit(TrackPressed {
			paths,
			position: event.position,
		});
	}

	fn append(&mut self, index: usize, cx: &mut Context<Self>) {
		let Some(&row) = self.rows.get(index) else {
			return;
		};
		let paths = self.paths(row);
		update_state(&self.state, cx, |s| {
			let p = s.active_or_new_playlist("Library");
			s.insert_library_tracks(p, None, paths);
		});
	}

	fn render_rows(
		&mut self,
		range: std::ops::Range<usize>,
		cx: &mut Context<Self>,
	) -> Vec<gpui::AnyElement> {
		// Copy just the colours and font the rows use (not the whole theme), so `cx` is free
		// for the click handlers below.
		let theme = cx.theme();
		let (list_active, list_hover, muted) =
			(theme.list_active, theme.list_hover, theme.muted_foreground);
		let mono_font = theme.mono_font_family.clone();
		// Fonts for names in scripts the UI font lacks (Japanese, Arabic, ...).
		let fonts = ScriptFonts::current(cx);
		let index = self.built_from.clone().expect("tree built");
		let level = self.level;
		range
			.filter_map(|i| self.rows.get(i).map(|&row| (i, row)))
			.map(|(i, row)| {
				let selected = self.selected == Some(i);
				let highlighted = self.selection.contains(&row);
				let (indent, chevron, label, detail, year): (
					f32,
					Option<bool>,
					SharedString,
					Option<SharedString>,
					Option<SharedString>,
				) = match row {
					Row::Artist(ai) => {
						let a = &self.tree[ai];
						let open = self.expanded_artists.contains(&a.name)
							|| self
								.rows
								.get(i + 1)
								.is_some_and(|r| matches!(r, Row::Album(x, _) if *x == ai));
						let count = a.albums.len();
						let detail = format!(
							"{count} {}",
							if count == 1 { "release" } else { "releases" }
						);
						(
							0.0,
							Some(open),
							a.name.clone().into(),
							Some(detail.into()),
							None,
						)
					}
					Row::Album(ai, bi) => {
						let artist = &self.tree[ai];
						let b = &artist.albums[bi];
						let open = self.rows.get(i + 1).is_some_and(
							|r| matches!(r, Row::Track(x, y, _) if *x == ai && *y == bi),
						);
						let year = b.year.map(|y| y.to_string());
						// In the flat album list there is no artist row above, so name it here.
						// Artist and year are two cells: the artist is capped so a long name
						// truncates instead of covering the release or pushing the year off.
						let (indent, detail, year) = match level {
							ViewLevel::Albums => (
								0.0,
								Some(artist.name.clone().into()),
								year.map(|y| format!("· {y}").into()),
							),
							_ => (14.0, year.map(Into::into), None),
						};
						(indent, Some(open), b.title.clone().into(), detail, year)
					}
					Row::Track(ai, bi, ti) => {
						let artist = &self.tree[ai];
						let t = &index.tracks[artist.albums[bi].tracks[ti]];
						let (indent, title) = match (level, t.track_no) {
							// Flat track list: show the artist instead of the track number.
							(ViewLevel::Tracks, _) => {
								(0.0, format!("{} — {}", t.display_title(), artist.name))
							}
							(ViewLevel::Albums, Some(n)) => {
								(18.0, format!("{n:02}  {}", t.display_title()))
							}
							(ViewLevel::Albums, None) => (18.0, t.display_title()),
							(ViewLevel::Artists, Some(n)) => {
								(32.0, format!("{n:02}  {}", t.display_title()))
							}
							(ViewLevel::Artists, None) => (32.0, t.display_title()),
						};
						let len = (t.duration_ms > 0).then(|| format::time(t.duration()).into());
						(indent, None, title.into(), len, None)
					}
				};
				let is_track = chevron.is_none();
				let is_artist = matches!(row, Row::Artist(_));
				let scrolling = self.scrollbar_drag.get();
				let no_hover = scrolling || self.keyboard_nav;
				let hovered = self.hovered == Some(i) && !no_hover;
				// The highlighted row slides from when the highlight arrived, even if the mouse
				// is on it too (hovering must not restart it). Another hovered row slides
				// from when the mouse arrived.
				let slide_from = if selected && !scrolling {
					Some(self.selected_started)
				} else if hovered {
					Some(self.hover_started)
				} else {
					None
				};
				h_flex()
					.id(("lib-row", i))
					.w_full()
					.h(rems_from_px(ROW_HEIGHT))
					.pl(rems_from_px(8.0 + indent))
					.pr_2()
					.gap_1()
					.text_sm()
					.cursor_default()
					.when(highlighted, |d| d.bg(list_active))
					.when(!highlighted && !no_hover, |d| d.hover(|d| d.bg(list_hover)))
					.child(
						div()
							.w(rems_from_px(16.))
							.flex_shrink_0()
							.text_color(muted)
							.when_some(chevron, |d, open| {
								d.child(if open {
									IconName::ChevronDown
								} else {
									IconName::ChevronRight
								})
							}),
					)
					.child(if let Some(started) = slide_from {
						// This row slides a name that is too long to fit.
						let name = text_cell(
							div()
								.flex_shrink_0()
								.whitespace_nowrap()
								.when(is_artist, |d| d.font_weight(FontWeight::MEDIUM))
								.when(is_track, |d| d.text_color(muted)),
							label,
							&fonts,
						);
						// Sized like the resting title (`flex_1`, which starts from no width), not
						// from the full name: otherwise a long title claims its whole width when
						// hovered and squeezes the artist cell beside it, so the columns jump.
						div()
							.flex_1()
							.min_w_0()
							.flex()
							.child(marquee("marquee", name, started))
							.into_any_element()
					} else {
						text_cell(
							div()
								.flex_1()
								.min_w_0()
								.truncate()
								.when(is_artist, |d| d.font_weight(FontWeight::MEDIUM))
								.when(is_track, |d| d.text_color(muted)),
							label,
							&fonts,
						)
						.into_any_element()
					})
					.when_some(detail, |d, text| {
						let cell = div()
							.min_w_0()
							.max_w(relative(0.5))
							.text_sm()
							.font_family(mono_font.clone())
							.text_color(muted);
						// Like the title, this cell slides a name that is too long to fit while
						// the row is hovered or selected. Its own id: the two sliding cells of
						// one row must not share one. The cell keeps its half-width cap, so the
						// columns don't move when the text starts sliding.
						d.child(if let Some(started) = slide_from {
							cell.flex().child(marquee(
								"marquee-detail",
								div().flex_shrink_0().whitespace_nowrap().child(text),
								started,
							))
						} else {
							cell.truncate().child(text)
						})
					})
					.when_some(year, |d, text| {
						d.child(
							div()
								.flex_shrink_0()
								.text_sm()
								.font_family(mono_font.clone())
								.text_color(muted)
								.child(text),
						)
					})
					.group(LIBRARY_ROW_GROUP)
					// A fixed-size slot, so the text doesn't move when the button appears. The
					// button is hidden until the mouse is over this row; GPUI checks that every
					// frame, so after scrolling it shows on the row now under the mouse. While the
					// arrow keys are in use it shows on the highlighted row instead.
					.child(
						div()
							.size_5()
							.flex_shrink_0()
							.invisible()
							.when(!no_hover, |d| {
								d.group_hover(LIBRARY_ROW_GROUP, |s| s.visible())
							})
							.when(self.keyboard_nav && selected, |d| d.visible())
							.child(
								Button::new(("lib-add", i))
									.icon(IconName::Plus)
									.ghost()
									.xsmall()
									.tooltip("Add to current playlist")
									// Pressing the button shouldn't also pick up the track.
									.on_mouse_down(MouseButton::Left, |_, _, cx| {
										cx.stop_propagation()
									})
									.on_click(cx.listener(move |this, _, _, cx| {
										cx.stop_propagation();
										this.append(i, cx);
									})),
							),
					)
					.on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
						this.set_hovered(i, *is_hovered, cx)
					}))
					// A press on a track, or on one of several highlighted rows, may become a
					// drag into the playlist (`press` decides).
					.on_mouse_down(
						MouseButton::Left,
						cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.press(i, ev, cx)),
					)
					.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
						window.focus(&this.focus);
						this.click(i, ev, cx)
					}))
					.into_any_element()
			})
			.collect()
	}
}

/// Rows for the Artist → Album → Track tree. While filtering, matches are expanded so
/// they're visible.
fn rows_artists(
	tree: &[ArtistNode],
	lower: &LowerNames,
	q: &str,
	expanded_artists: &HashSet<String>,
	expanded_albums: &ExpandedAlbums,
	sort: SortOrder,
) -> Vec<Row> {
	let mut rows = Vec::new();
	let filtering = !q.is_empty();
	// The tree is already A to Z by artist, so Z to A just walks it backwards.
	let order: Vec<usize> = match sort {
		SortOrder::NameDesc => (0..tree.len()).rev().collect(),
		_ => (0..tree.len()).collect(),
	};
	for ai in order {
		let artist = &tree[ai];
		let artist_match = !filtering || lower.artists[ai].contains(q);
		let mut album_rows = Vec::new();
		for (bi, album) in artist.albums.iter().enumerate() {
			let album_match = artist_match || lower.albums[ai][bi].contains(q);
			let tracks = matching_tracks(lower, album, album_match, q);
			if tracks.is_empty() {
				continue;
			}
			album_rows.push(Row::Album(ai, bi));
			// Check the cheap condition first; the set lookup needs the names copied.
			let expanded = (filtering && !album_match)
				|| is_album_expanded(expanded_albums, &artist.name, &album.title);
			if expanded {
				album_rows.extend(tracks.into_iter().map(|ti| Row::Track(ai, bi, ti)));
			}
		}
		if album_rows.is_empty() {
			continue;
		}
		rows.push(Row::Artist(ai));
		if (filtering && !artist_match) || expanded_artists.contains(&artist.name) {
			rows.extend(album_rows);
		}
	}
	rows
}

/// Rows for the flat album list. An album matches the filter by its title or its artist's
/// name; if only some of its tracks match, it is shown expanded to those tracks.
///
/// `order` is the albums in sort order (from [`SortedOrders`]), or `None` for library order.
fn rows_albums(
	tree: &[ArtistNode],
	lower: &LowerNames,
	q: &str,
	expanded_albums: &ExpandedAlbums,
	order: Option<&[(usize, usize)]>,
) -> Vec<Row> {
	let matches = album_matches(tree, lower, q);
	let mut rows = Vec::new();
	let mut add_album = |ai: usize, bi: usize| {
		let (artist, album) = (&tree[ai], &tree[ai].albums[bi]);
		let album_match = matches[ai][bi];
		let tracks = matching_tracks(lower, album, album_match, q);
		if tracks.is_empty() {
			return;
		}
		rows.push(Row::Album(ai, bi));
		let expanded = (!q.is_empty() && !album_match)
			|| is_album_expanded(expanded_albums, &artist.name, &album.title);
		if expanded {
			rows.extend(tracks.into_iter().map(|ti| Row::Track(ai, bi, ti)));
		}
	};
	match order {
		Some(order) => order.iter().for_each(|&(ai, bi)| add_album(ai, bi)),
		None => {
			for (ai, artist) in tree.iter().enumerate() {
				(0..artist.albums.len()).for_each(|bi| add_album(ai, bi));
			}
		}
	}
	rows
}

/// Rows for the flat track list. A track matches by its title, its album or its artist.
///
/// `order` is the tracks in sort order (from [`SortedOrders`]), or `None` for library order.
fn rows_tracks(
	tree: &[ArtistNode],
	lower: &LowerNames,
	q: &str,
	order: Option<&[(usize, usize, usize)]>,
) -> Vec<Row> {
	let matches = album_matches(tree, lower, q);
	let track_match = |ai: usize, bi: usize, ti: usize| {
		matches[ai][bi] || lower.track_titles[tree[ai].albums[bi].tracks[ti]].contains(q)
	};
	match order {
		Some(order) => order
			.iter()
			.filter(|&&(ai, bi, ti)| track_match(ai, bi, ti))
			.map(|&(ai, bi, ti)| Row::Track(ai, bi, ti))
			.collect(),
		None => {
			let mut rows = Vec::new();
			for (ai, artist) in tree.iter().enumerate() {
				for (bi, album) in artist.albums.iter().enumerate() {
					let tracks = (0..album.tracks.len()).filter(|&ti| track_match(ai, bi, ti));
					rows.extend(tracks.map(|ti| Row::Track(ai, bi, ti)));
				}
			}
			rows
		}
	}
}

/// For every album, whether it passes the filter by its own title or its artist's name
/// (`matches[ai][bi]`). Everything matches an empty filter.
fn album_matches(tree: &[ArtistNode], lower: &LowerNames, q: &str) -> Vec<Vec<bool>> {
	let filtering = !q.is_empty();
	tree.iter()
		.enumerate()
		.map(|(ai, artist)| {
			let artist_match = !filtering || lower.artists[ai].contains(q);
			(0..artist.albums.len())
				.map(|bi| artist_match || lower.albums[ai][bi].contains(q))
				.collect()
		})
		.collect()
}

/// Positions of the album's tracks that pass the filter (all of them if the album itself
/// already matched).
fn matching_tracks(
	lower: &LowerNames,
	album: &AlbumNode,
	album_match: bool,
	q: &str,
) -> Vec<usize> {
	(0..album.tracks.len())
		.filter(|&ti| album_match || lower.track_titles[album.tracks[ti]].contains(q))
		.collect()
}

/// Colours for a view-level button: a light tint of the theme's primary colour, stronger
/// for the level that is currently shown. Using theme colours keeps it right for any theme.
fn level_button_style(active: bool, cx: &App) -> ButtonCustomVariant {
	let theme = cx.theme();
	let style = ButtonCustomVariant::new();
	if active {
		// `color` is painted at 20% opacity by the button, so pass a full-strength colour
		// and paint hover/pressed explicitly for a clearly stronger fill.
		style
			.color(theme.primary)
			.foreground(theme.foreground)
			.hover(theme.primary.opacity(0.45))
			.active(theme.primary.opacity(0.55))
	} else {
		style
			.color(theme.primary.opacity(0.5))
			.foreground(theme.muted_foreground)
			.hover_foreground(theme.foreground)
			.hover(theme.primary.opacity(0.25))
			.active(theme.primary.opacity(0.35))
	}
}

/// Lets the workspace move keyboard focus to the library (Tab).
impl LibraryPanel {
	/// Give the panel the keyboard. If no row is highlighted yet, highlight the first one so it
	/// is obvious where ↑/↓ and Enter will act.
	pub fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		window.focus(&self.focus);
		self.pill_focus = None;
		if self.show_history {
			let empty = self.state.read(cx).history.entries().is_empty();
			if self.history_selected.is_none() && !empty {
				self.select_history(0);
				self.scroll_history.scroll_to_item(0, ScrollStrategy::Top);
			}
			cx.notify();
			return;
		}
		if self.selected.is_none() && !self.rows.is_empty() {
			self.select(0);
			self.scroll.scroll_to_item(0, ScrollStrategy::Top);
		}
		cx.notify();
	}
}

impl LibraryPanel {
	/// Esc while the Add / New Playlist bar or the pills have the keyboard goes back to the list. Letters no
	/// longer type into the search box from here: W/A/S/D move through the list instead (see
	/// `actions.rs`), and Alt+W moves the keyboard to the search box.
	fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
		// The filter box handles its own keys; they still bubble up to the panel.
		if self.show_history || self.filter.focus_handle(cx).is_focused(window) {
			return;
		}
		if event.keystroke.key != "escape" {
			return;
		}
		if self.bar_focus.is_some() {
			self.leave_selection_bar(cx);
			cx.stop_propagation();
		} else if self.pill_focus.is_some() {
			self.leave_pills(cx);
			cx.stop_propagation();
		}
	}

	/// Alt+W: move the keyboard from the list to the search box, ready to type.
	fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.show_history {
			return;
		}
		if self.bar_focus.is_some() {
			self.leave_selection_bar(cx);
		}
		self.pill_focus = None;
		self.filter.update(cx, |filter, _| filter.focus(window));
		cx.notify();
	}
}

impl Focusable for LibraryPanel {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl Render for LibraryPanel {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		// The accent line shows while the panel or its filter box has the keyboard.
		let focused = self.focus.contains_focused(window, cx);
		let artists = self.tree.len();
		let albums: usize = self.tree.iter().map(|a| a.albums.len()).sum();
		let tracks = self.index().tracks.len();
		let count = self.rows.len();

		v_flex()
			.size_full()
			.track_focus(&self.focus)
			.key_context(if self.show_history {
				HISTORY_CONTEXT
			} else {
				LIBRARY_CONTEXT
			})
			.on_key_down(cx.listener(Self::on_key_down))
			.on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| this.end_keyboard_nav(cx)))
			.on_action(
				cx.listener(|this, _: &FocusLibrarySearch, window, cx| {
					this.focus_search(window, cx)
				}),
			)
			// Alt+S in the search box: back to the list, as Esc does.
			.on_action(
				cx.listener(|this, _: &LeaveLibrarySearch, window, cx| this.take_focus(window, cx)),
			)
			.on_action(cx.listener(|this, _: &ShowFocus, _, cx| {
				this.focus_flash += 1;
				cx.notify();
			}))
			// ↓ in the filter box (it reports MoveDown, which bubbles up to here) moves into the
			// list and highlights the first result.
			.on_action(cx.listener(|this, _: &MoveDown, window, cx| this.take_focus(window, cx)))
			// ↑ on the top row carries on up into the pills (not in the history view, which
			// has none).
			.on_action(cx.listener(|this, _: &SelectUp, _, cx| {
				if this.bar_focus.is_some() {
					this.leave_selection_bar(cx);
				} else if this.pill_focus.is_some() {
					// Already at the top.
				} else if !this.show_history && up_leaves_the_list(this.selected) {
					this.enter_pills(cx);
				} else {
					this.move_selection(-1, cx);
				}
			}))
			// → and ← open and close rows under a still mouse, like ↑/↓ moving the highlight.
			.on_action(cx.listener(|this, _: &ExpandSelected, _, cx| {
				if this.bar_focus.is_some() {
					this.focus_bar_button(BarButton::NewPlaylist, cx);
				} else if this.pill_focus.is_some() {
					this.step_pills(1, cx);
				} else if !this.show_history {
					this.keyboard_nav = true;
					this.expand_selected(cx);
				}
			}))
			.on_action(cx.listener(|this, _: &CollapseSelected, _, cx| {
				if this.bar_focus.is_some() {
					this.focus_bar_button(BarButton::Add, cx);
				} else if this.pill_focus.is_some() {
					this.step_pills(-1, cx);
				} else if !this.show_history {
					this.keyboard_nav = true;
					this.collapse_selected(cx);
				}
			}))
			// Ctrl+→ / Ctrl+←: the ⋯ menu's Expand All and Collapse All. The flat track list
			// has nothing to open or close.
			.on_action(cx.listener(|this, _: &ExpandAll, _, cx| {
				if !this.show_history && this.level != ViewLevel::Tracks {
					this.expand_all(cx);
				}
			}))
			.on_action(cx.listener(|this, _: &CollapseAll, _, cx| {
				if !this.show_history && this.level != ViewLevel::Tracks {
					this.collapse_all(cx);
				}
			}))
			// Alt+1/2/3: the "N releases / artists / tracks" buttons, in the order they are shown.
			.on_action(
				cx.listener(|this, _: &ShowArtists, _, cx| this.set_level(ViewLevel::Artists, cx)),
			)
			.on_action(
				cx.listener(|this, _: &ShowAlbums, _, cx| this.set_level(ViewLevel::Albums, cx)),
			)
			.on_action(
				cx.listener(|this, _: &ShowTracks, _, cx| this.set_level(ViewLevel::Tracks, cx)),
			)
			.on_action(cx.listener(|this, _: &SortMenu, _, cx| {
				this.open_sort_menu.set(true);
				cx.notify();
			}))
			// ↓ on the last row carries on into the bar, when there is one.
			.on_action(cx.listener(|this, _: &SelectDown, _, cx| {
				let on_last_row = this.selected.is_some_and(|i| i + 1 == this.rows.len());
				if this.bar_focus.is_some() {
					// Already at the bottom.
				} else if this.pill_focus.is_some() {
					this.leave_pills(cx);
				} else if !this.show_history && on_last_row && this.has_multiple() {
					this.enter_selection_bar(cx);
				} else {
					this.move_selection(1, cx);
				}
			}))
			.on_action(
				cx.listener(|this, _: &FocusSelectionBar, _, cx| this.enter_selection_bar(cx)),
			)
			.on_action(cx.listener(|this, _: &PlaySelected, _, cx| {
				if let Some(button) = this.bar_focus {
					this.press_bar_button(button, cx);
				} else if let Some(pill) = this.pill_focus {
					this.press_pill(pill, cx);
				} else if this.show_history {
					if let Some(index) = this.history_selected {
						this.activate_history(index, cx);
					}
				} else if this.has_multiple() {
					this.new_playlist_from_selection(true, cx);
				} else if let Some(index) = this.selected {
					this.activate(index, cx);
				}
			}))
			.on_action(cx.listener(|this, _: &AppendSelected, _, cx| {
				if this.show_history {
					if let Some(index) = this.history_selected {
						this.append_history(index, cx);
					}
				} else if this.has_multiple() {
					this.append_selection(cx);
				} else if let Some(index) = this.selected {
					this.append(index, cx);
				}
			}))
			.on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
			.child(
				h_flex()
					.items_center()
					.pr_2()
					.child(dock_heading(
						if self.show_history {
							"HISTORY"
						} else {
							"LIBRARY"
						},
						cx,
					))
					// Empty space that pushes the menu button to the right edge.
					.child(div().flex_1())
					.child(self.history_button(cx))
					.children(self.tree_menu_button(cx)),
			)
			.when(!self.show_history, |d| {
				d.child(
					v_flex()
						.px_2()
						.pb_2()
						.gap_1p5()
						.child(Input::new(&self.filter).small().cleanable(true))
						// Scan progress shows as a notification (see `Workspace`), so the
						// buttons stay usable while the library is checked for changes.
						.child(
							h_flex()
								.gap_1()
								.child(self.level_button(ViewLevel::Albums, albums, "releases", cx))
								.child(self.level_button(
									ViewLevel::Artists,
									artists,
									"artists",
									cx,
								))
								.child(self.level_button(ViewLevel::Tracks, tracks, "tracks", cx))
								// Empty space that pushes the sort button to the right edge.
								.child(div().flex_1())
								.child(self.sort_button(cx)),
						),
				)
				.child(if count == 0 {
					div()
						.px_3()
						.text_sm()
						.text_color(theme.muted_foreground)
						.child(if self.query.is_empty() {
							"Library is empty"
						} else {
							"No matches"
						})
						.into_any_element()
				} else {
					div()
						.relative()
						.flex_1()
						.min_h_0()
						.on_scroll_wheel(cx.listener(|this, _: &ScrollWheelEvent, _, cx| {
							this.clear_hover_on_scroll(cx)
						}))
						.child(
							uniform_list(
								"library-rows",
								count,
								cx.processor(|this, range, _window, cx| {
									this.render_rows(range, cx)
								}),
							)
							.track_scroll(self.scroll.clone())
							.size_full(),
						)
						.child(Scrollbar::new(
							"library-scrollbar",
							&self.scroll,
							&self.scrollbar_drag,
						))
						.into_any_element()
				})
				.children(self.selection_bar(cx))
			})
			.when(self.show_history, |d| d.child(self.history_list(cx)))
			.when(focused, |d| d.child(focus_line(self.focus_flash, cx)))
	}
}

/// Whether `child` sits directly inside `parent` in the tree (an album inside its artist, or a
/// track inside its album).
fn is_child_of(child: Row, parent: Row) -> bool {
	match (parent, child) {
		(Row::Artist(a), Row::Album(x, _)) => a == x,
		(Row::Album(a, b), Row::Track(x, y, _)) => a == x && b == y,
		_ => false,
	}
}

/// Whether `row` is highlighted, or sits inside a highlighted artist or album.
fn is_covered(row: Row, selection: &HashSet<Row>) -> bool {
	selection.contains(&row)
		|| match row {
			Row::Artist(_) => false,
			Row::Album(ai, _) => selection.contains(&Row::Artist(ai)),
			Row::Track(ai, bi, _) => {
				selection.contains(&Row::Album(ai, bi)) || selection.contains(&Row::Artist(ai))
			}
		}
}

/// The rows whose tracks the highlighted rows stand for, in list order. Each highlighted row
/// counts as what it shows: an open artist or album as the rows shown under it (so with a
/// filter, only the matching albums and tracks), a closed one as everything inside it. Only
/// rows with nothing open beneath them are returned, so no track is listed twice even if an
/// album and some of its tracks are both highlighted.
fn selection_leaves(rows: &[Row], selection: &HashSet<Row>) -> Vec<Row> {
	rows.iter()
		.enumerate()
		.filter(|&(i, &row)| is_covered(row, selection) && !is_open(rows, i))
		.map(|(_, &row)| row)
		.collect()
}

/// Whether row `index` is shown open: the row right after it is one of its children.
fn is_open(rows: &[Row], index: usize) -> bool {
	match (rows.get(index), rows.get(index + 1)) {
		(Some(&row), Some(&next)) => is_child_of(next, row),
		_ => false,
	}
}

/// The row that row `index` sits inside (its album or artist), searching upwards. `None` for
/// top-level rows, e.g. artists, or albums in the flat album list.
fn parent_index(rows: &[Row], index: usize) -> Option<usize> {
	let row = *rows.get(index)?;
	rows[..index]
		.iter()
		.rposition(|&above| is_child_of(row, above))
}

/// The highlighted row after moving `delta` rows in a list of `len`: stops at the ends, and
/// starts at the first row when nothing is highlighted yet. `None` for an empty list.
fn step_selection(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
	if len == 0 {
		return None;
	}
	Some(match current {
		Some(i) => (i as isize + delta).clamp(0, len as isize - 1) as usize,
		None => 0,
	})
}

/// The highlighted history row after a new play is added at the top of a list that now has
/// `len` rows: the same track, one row lower. `None` if that pushes it off the end.
fn shift_for_new_play(selected: Option<usize>, len: usize) -> Option<usize> {
	selected.map(|i| i + 1).filter(|&i| i < len)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_library_opens_on_releases() {
		// The "releases" button comes first in the row, so it is the one lit at startup.
		assert_eq!(ViewLevel::default(), ViewLevel::Albums);
	}

	#[test]
	fn a_new_play_pushes_the_highlight_down_one_row() {
		assert_eq!(shift_for_new_play(Some(0), 5), Some(1));
		assert_eq!(shift_for_new_play(Some(3), 5), Some(4));
		// The highlighted play fell off the end of a full history.
		assert_eq!(shift_for_new_play(Some(4), 5), None);
		assert_eq!(shift_for_new_play(None, 5), None);
	}

	#[test]
	fn pills_step_left_and_right_and_stop_at_the_ends() {
		let releases = Pill::Level(ViewLevel::Albums);
		let artists = Pill::Level(ViewLevel::Artists);
		let tracks = Pill::Level(ViewLevel::Tracks);
		assert_eq!(step_pill(releases, 1), artists);
		assert_eq!(step_pill(artists, 1), tracks);
		assert_eq!(step_pill(tracks, 1), Pill::Sort);
		assert_eq!(step_pill(Pill::Sort, 1), Pill::Sort);
		assert_eq!(step_pill(Pill::Sort, -1), tracks);
		assert_eq!(step_pill(releases, -1), releases);
	}

	#[test]
	fn up_leaves_the_list_only_from_the_top_row() {
		assert!(up_leaves_the_list(Some(0)));
		assert!(up_leaves_the_list(None));
		assert!(!up_leaves_the_list(Some(1)));
	}

	#[test]
	fn selection_moves_and_stops_at_the_ends() {
		assert_eq!(step_selection(Some(2), 1, 5), Some(3));
		assert_eq!(step_selection(Some(4), 1, 5), Some(4));
		assert_eq!(step_selection(Some(0), -1, 5), Some(0));
	}

	#[test]
	fn selection_starts_at_the_top_and_needs_rows() {
		assert_eq!(step_selection(None, 1, 5), Some(0));
		assert_eq!(step_selection(None, -1, 5), Some(0));
		assert_eq!(step_selection(Some(0), 1, 0), None);
	}

	/// The sorted orders for a test tree.
	fn sorted(tree: &[ArtistNode], lower: &LowerNames) -> SortedOrders {
		SortedOrders::new(tree, lower)
	}

	/// Filtering the ready-sorted lists keeps the results in sort order.
	#[test]
	fn tracks_view_filtered_stays_sorted() {
		let (tree, lower) = sample();
		let s = sorted(&tree, &lower);
		// "w" matches the tracks "two" and "wind" (no artist or album has a "w").
		let asc = rows_tracks(&tree, &lower, "w", s.tracks(SortOrder::NameAsc));
		assert_eq!(asc, vec![Row::Track(0, 0, 1), Row::Track(1, 0, 0)]);
		let desc = rows_tracks(&tree, &lower, "w", s.tracks(SortOrder::NameDesc));
		assert_eq!(desc, vec![Row::Track(1, 0, 0), Row::Track(0, 0, 1)]);
	}

	/// Two artists, three albums, five tracks (track indices 0..5).
	fn sample() -> (Vec<ArtistNode>, LowerNames) {
		let album = |title: &str, tracks: Vec<usize>| AlbumNode {
			title: title.to_string(),
			year: None,
			tracks,
		};
		let tree = vec![
			ArtistNode {
				name: "Acid Eutron".to_string(),
				albums: vec![album("First", vec![0, 1]), album("Second", vec![2])],
			},
			ArtistNode {
				name: "Akeboshi".to_string(),
				albums: vec![album("Faerie", vec![3, 4])],
			},
		];
		let lower = LowerNames {
			artists: vec!["acid eutron".into(), "akeboshi".into()],
			albums: vec![vec!["first".into(), "second".into()], vec!["faerie".into()]],
			track_titles: ["one", "two", "three", "wind", "rain"]
				.iter()
				.map(|s| s.to_string())
				.collect(),
		};
		(tree, lower)
	}

	#[test]
	fn open_rows_are_the_ones_followed_by_their_children() {
		let rows = [
			Row::Artist(0),
			Row::Album(0, 0),
			Row::Track(0, 0, 0),
			Row::Album(0, 1),
			Row::Artist(1),
		];
		assert!(is_open(&rows, 0), "artist 0 shows its albums");
		assert!(is_open(&rows, 1), "album (0, 0) shows its track");
		assert!(!is_open(&rows, 2), "a track never opens");
		assert!(!is_open(&rows, 3), "album (0, 1) is closed");
		assert!(!is_open(&rows, 4), "the last row has nothing after it");
	}

	fn picked(rows: &[Row]) -> HashSet<Row> {
		rows.iter().copied().collect()
	}

	#[test]
	fn a_closed_row_stands_for_everything_inside_it() {
		let rows = [Row::Artist(0), Row::Artist(1)];
		assert_eq!(
			selection_leaves(&rows, &picked(&[Row::Artist(1)])),
			[Row::Artist(1)]
		);
	}

	#[test]
	fn select_all_while_filtering_takes_only_the_matching_tracks() {
		let (tree, lower) = sample();
		// "wind" matches one track of Akeboshi's album, which is shown opened to just that track.
		let rows = rows_artists(
			&tree,
			&lower,
			"wind",
			&HashSet::new(),
			&ExpandedAlbums::new(),
			SortOrder::Library,
		);
		assert_eq!(
			rows,
			[Row::Artist(1), Row::Album(1, 0), Row::Track(1, 0, 0)]
		);
		// Not the whole artist or album: "rain" (track 1) isn't shown, so it isn't included.
		assert_eq!(
			selection_leaves(&rows, &picked(&rows)),
			[Row::Track(1, 0, 0)]
		);
	}

	#[test]
	fn an_album_and_its_own_track_dont_list_the_track_twice() {
		let rows = [
			Row::Artist(0),
			Row::Album(0, 0),
			Row::Track(0, 0, 0),
			Row::Track(0, 0, 1),
			Row::Album(0, 1),
		];
		let selection = picked(&[Row::Album(0, 0), Row::Track(0, 0, 1)]);
		assert_eq!(
			selection_leaves(&rows, &selection),
			[Row::Track(0, 0, 0), Row::Track(0, 0, 1)]
		);
	}

	#[test]
	fn an_open_artist_includes_its_closed_and_open_albums_in_list_order() {
		let rows = [
			Row::Artist(0),
			Row::Album(0, 0),
			Row::Track(0, 0, 0),
			Row::Track(0, 0, 1),
			Row::Album(0, 1),
			Row::Artist(1),
		];
		assert_eq!(
			selection_leaves(&rows, &picked(&[Row::Artist(0)])),
			[Row::Track(0, 0, 0), Row::Track(0, 0, 1), Row::Album(0, 1)]
		);
	}

	#[test]
	fn rows_outside_the_selection_are_left_out() {
		let rows = [
			Row::Track(0, 0, 0),
			Row::Track(0, 0, 1),
			Row::Track(1, 0, 0),
		];
		assert_eq!(
			selection_leaves(&rows, &picked(&[Row::Track(0, 0, 0), Row::Track(1, 0, 0)])),
			[Row::Track(0, 0, 0), Row::Track(1, 0, 0)]
		);
	}

	#[test]
	fn parent_is_the_album_or_artist_above() {
		let rows = [
			Row::Artist(0),
			Row::Album(0, 0),
			Row::Track(0, 0, 0),
			Row::Track(0, 0, 1),
			Row::Album(0, 1),
			Row::Artist(1),
		];
		assert_eq!(parent_index(&rows, 3), Some(1), "a track's album");
		assert_eq!(parent_index(&rows, 4), Some(0), "an album's artist");
		assert_eq!(parent_index(&rows, 0), None, "artists are at the top");
		assert_eq!(parent_index(&rows, 5), None, "artists are at the top");
		// The flat album list has no artist rows, so albums have no parent there.
		assert_eq!(parent_index(&[Row::Album(0, 0)], 0), None);
	}

	#[test]
	fn albums_view_lists_every_album_without_artists() {
		let (tree, lower) = sample();
		let rows = rows_albums(
			&tree,
			&lower,
			"",
			&ExpandedAlbums::new(),
			sorted(&tree, &lower).albums(SortOrder::Library),
		);
		assert_eq!(
			rows,
			vec![Row::Album(0, 0), Row::Album(0, 1), Row::Album(1, 0)]
		);
	}

	#[test]
	fn tracks_view_lists_every_track() {
		let (tree, lower) = sample();
		let rows = rows_tracks(
			&tree,
			&lower,
			"",
			sorted(&tree, &lower).tracks(SortOrder::Library),
		);
		assert_eq!(rows.len(), 5);
		assert!(rows.iter().all(|r| matches!(r, Row::Track(..))));
	}

	#[test]
	fn tracks_view_filters_by_artist() {
		let (tree, lower) = sample();
		let rows = rows_tracks(
			&tree,
			&lower,
			"akeboshi",
			sorted(&tree, &lower).tracks(SortOrder::Library),
		);
		assert_eq!(rows, vec![Row::Track(1, 0, 0), Row::Track(1, 0, 1)]);
	}

	#[test]
	fn albums_view_expands_album_when_only_a_track_matches() {
		let (tree, lower) = sample();
		let rows = rows_albums(
			&tree,
			&lower,
			"rain",
			&ExpandedAlbums::new(),
			sorted(&tree, &lower).albums(SortOrder::Library),
		);
		assert_eq!(rows, vec![Row::Album(1, 0), Row::Track(1, 0, 1)]);
	}

	#[test]
	fn albums_view_sorted_by_name() {
		let (tree, lower) = sample();
		let rows = rows_albums(
			&tree,
			&lower,
			"",
			&ExpandedAlbums::new(),
			sorted(&tree, &lower).albums(SortOrder::NameAsc),
		);
		// faerie, first, second
		assert_eq!(
			rows,
			vec![Row::Album(1, 0), Row::Album(0, 0), Row::Album(0, 1)]
		);
	}

	#[test]
	fn albums_view_sorted_keeps_tracks_under_album() {
		let (tree, lower) = sample();
		let rows = rows_albums(
			&tree,
			&lower,
			"rain",
			&ExpandedAlbums::new(),
			sorted(&tree, &lower).albums(SortOrder::NameAsc),
		);
		assert_eq!(rows, vec![Row::Album(1, 0), Row::Track(1, 0, 1)]);
	}

	#[test]
	fn tracks_view_sorted_by_name() {
		let (tree, lower) = sample();
		let rows = rows_tracks(
			&tree,
			&lower,
			"",
			sorted(&tree, &lower).tracks(SortOrder::NameAsc),
		);
		// one, rain, three, two, wind
		assert_eq!(
			rows,
			vec![
				Row::Track(0, 0, 0),
				Row::Track(1, 0, 1),
				Row::Track(0, 1, 0),
				Row::Track(0, 0, 1),
				Row::Track(1, 0, 0),
			]
		);
	}

	#[test]
	fn expanded_album_shows_its_tracks() {
		let (tree, lower) = sample();
		let expanded = ExpandedAlbums::from([(
			"Akeboshi".to_string(),
			HashSet::from(["Faerie".to_string()]),
		)]);
		let rows = rows_albums(
			&tree,
			&lower,
			"",
			&expanded,
			sorted(&tree, &lower).albums(SortOrder::Library),
		);
		assert_eq!(
			rows,
			vec![
				Row::Album(0, 0),
				Row::Album(0, 1),
				Row::Album(1, 0),
				Row::Track(1, 0, 0),
				Row::Track(1, 0, 1),
			]
		);
	}

	#[test]
	fn expand_all_opens_every_artist() {
		let (tree, lower) = sample();
		let rows = rows_artists(
			&tree,
			&lower,
			"",
			&all_artists(&tree),
			&ExpandedAlbums::new(),
			SortOrder::Library,
		);
		assert_eq!(
			rows,
			vec![
				Row::Artist(0),
				Row::Album(0, 0),
				Row::Album(0, 1),
				Row::Artist(1),
				Row::Album(1, 0),
			]
		);
	}

	#[test]
	fn expand_all_opens_every_album() {
		let (tree, lower) = sample();
		let rows = rows_albums(
			&tree,
			&lower,
			"",
			&all_albums(&tree),
			sorted(&tree, &lower).albums(SortOrder::Library),
		);
		assert_eq!(
			rows,
			vec![
				Row::Album(0, 0),
				Row::Track(0, 0, 0),
				Row::Track(0, 0, 1),
				Row::Album(0, 1),
				Row::Track(0, 1, 0),
				Row::Album(1, 0),
				Row::Track(1, 0, 0),
				Row::Track(1, 0, 1),
			]
		);
	}

	#[test]
	fn artists_view_is_collapsed_by_default() {
		let (tree, lower) = sample();
		let rows = rows_artists(
			&tree,
			&lower,
			"",
			&HashSet::new(),
			&ExpandedAlbums::new(),
			SortOrder::Library,
		);
		assert_eq!(rows, vec![Row::Artist(0), Row::Artist(1)]);
	}

	#[test]
	fn albums_view_sorted_z_to_a() {
		let (tree, lower) = sample();
		let rows = rows_albums(
			&tree,
			&lower,
			"",
			&ExpandedAlbums::new(),
			sorted(&tree, &lower).albums(SortOrder::NameDesc),
		);
		// second, first, faerie
		assert_eq!(
			rows,
			vec![Row::Album(0, 1), Row::Album(0, 0), Row::Album(1, 0)]
		);
	}

	#[test]
	fn tracks_view_sorted_z_to_a() {
		let (tree, lower) = sample();
		let rows = rows_tracks(
			&tree,
			&lower,
			"",
			sorted(&tree, &lower).tracks(SortOrder::NameDesc),
		);
		// wind, two, three, rain, one
		assert_eq!(
			rows,
			vec![
				Row::Track(1, 0, 0),
				Row::Track(0, 0, 1),
				Row::Track(0, 1, 0),
				Row::Track(1, 0, 1),
				Row::Track(0, 0, 0),
			]
		);
	}

	#[test]
	fn artists_view_sorted_z_to_a() {
		let (tree, lower) = sample();
		let rows = rows_artists(
			&tree,
			&lower,
			"",
			&HashSet::new(),
			&ExpandedAlbums::new(),
			SortOrder::NameDesc,
		);
		assert_eq!(rows, vec![Row::Artist(1), Row::Artist(0)]);
	}
}
