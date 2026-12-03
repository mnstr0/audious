//! Left dock: the library as an Artist → Album → Track tree (Zed's project panel style).
//!
//! Click expands/collapses. Double-click an artist or album to open it as a new playlist and
//! play it; double-click a track to add it to the current playlist and play it. The `+` button
//! on hover appends to the current playlist without playing.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use audios_library::{AlbumNode, ArtistNode, Index, ScanPhase, ScanProgress};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonRounded, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::{
	App, AppContext, ClickEvent, Context, Entity, FontWeight, InteractiveElement, IntoElement,
	ParentElement, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
	UniformListScrollHandle, Window, div, prelude::FluentBuilder, px, uniform_list,
};

use crate::format;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
	Artist(usize),
	Album(usize, usize),
	/// Artist, album, position in the album's track list.
	Track(usize, usize, usize),
}

/// Which level of the library the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ViewLevel {
	/// The Artist → Album → Track tree.
	#[default]
	Artists,
	/// Every album in one flat list; albums still expand to their tracks.
	Albums,
	/// Every track in one flat list.
	Tracks,
}

pub struct LibraryPanel {
	state: Entity<AppState>,
	level: ViewLevel,
	filter: Entity<InputState>,
	query: String,
	/// The index the tree was built from (rebuilt when the library changes).
	built_from: Option<Arc<Index>>,
	tree: Vec<ArtistNode>,
	/// Lower-case copies of the names, made once per library change so filtering doesn't
	/// re-lowercase every name on each keystroke.
	lower: LowerNames,
	expanded_artists: HashSet<String>,
	expanded_albums: HashSet<(String, String)>,
	rows: Vec<Row>,
	selected: Option<usize>,
	scroll: UniformListScrollHandle,
	/// The scan progress line last shown (`None` when not scanning). Kept so the panel only
	/// redraws when this text actually changes, not on every playback tick.
	scan_text: Option<String>,
	/// The row under the mouse. Only this row builds its "+" button, which keeps drawing
	/// (and so scrolling) cheap.
	hovered: Option<usize>,
}

const ROW_HEIGHT: f32 = 26.0;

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

impl LibraryPanel {
	pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter library…"));
		cx.subscribe(&filter, |this, input, event: &InputEvent, cx| {
			if matches!(event, InputEvent::Change) {
				this.query = input.read(cx).value().trim().to_lowercase();
				this.rebuild_rows();
				this.selected = None;
				cx.notify();
			}
		})
		.detach();
		// The app state changes about ten times a second while music plays (the playback
		// position). Only redraw when something this panel shows has changed.
		cx.observe(&state, |this, _, cx| {
			let tree_changed = this.sync_tree(cx);
			let scan_changed = this.sync_scan_text(cx);
			if tree_changed || scan_changed {
				cx.notify();
			}
		})
		.detach();
		let mut this = Self {
			state,
			level: ViewLevel::default(),
			filter,
			query: String::new(),
			built_from: None,
			tree: Vec::new(),
			lower: LowerNames::default(),
			expanded_artists: HashSet::new(),
			expanded_albums: HashSet::new(),
			rows: Vec::new(),
			selected: None,
			scroll: UniformListScrollHandle::new(),
			scan_text: None,
			hovered: None,
		};
		this.sync_tree(cx);
		this.sync_scan_text(cx);
		this
	}

	/// Rebuild the tree if the library changed. Returns whether it did.
	fn sync_tree(&mut self, cx: &App) -> bool {
		let library = self.state.read(cx).library.clone();
		if self
			.built_from
			.as_ref()
			.is_some_and(|b| Arc::ptr_eq(b, &library))
		{
			return false;
		}
		self.tree = library.tree();
		self.lower = LowerNames::new(&self.tree, &library);
		self.built_from = Some(library);
		self.rebuild_rows();
		true
	}

	/// Update the scan progress line from the app state. Returns whether it changed.
	fn sync_scan_text(&mut self, cx: &App) -> bool {
		let text = scan_text(self.state.read(cx).scan.as_ref());
		if text == self.scan_text {
			return false;
		}
		self.scan_text = text;
		true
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
			),
			ViewLevel::Albums => rows_albums(&self.tree, &self.lower, q, &self.expanded_albums),
			ViewLevel::Tracks => rows_tracks(&self.tree, &self.lower, q),
		};
	}

	/// Switch between the artist tree, the flat album list and the flat track list.
	fn set_level(&mut self, level: ViewLevel, cx: &mut Context<Self>) {
		if self.level == level {
			return;
		}
		self.level = level;
		self.selected = None;
		self.rebuild_rows();
		self.scroll.scroll_to_item(0, ScrollStrategy::Top);
		cx.notify();
	}

	/// A rounded "N artists" / "N albums" / "N tracks" button that switches to `level`.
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
			.rounded(ButtonRounded::Size(px(999.)))
			.custom(level_button_style(self.level == level, cx))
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

	fn toggle(&mut self, row: Row) {
		match row {
			Row::Artist(ai) => {
				let name = self.tree[ai].name.clone();
				if !self.expanded_artists.remove(&name) {
					self.expanded_artists.insert(name);
				}
			}
			Row::Album(ai, bi) => {
				let key = (
					self.tree[ai].name.clone(),
					self.tree[ai].albums[bi].title.clone(),
				);
				if !self.expanded_albums.remove(&key) {
					self.expanded_albums.insert(key);
				}
			}
			Row::Track(..) => {}
		}
		self.rebuild_rows();
	}

	fn click(&mut self, index: usize, event: &ClickEvent, cx: &mut Context<Self>) {
		let Some(&row) = self.rows.get(index) else {
			return;
		};
		self.selected = Some(index);
		let double = matches!(event, ClickEvent::Mouse(m) if m.down.click_count >= 2);
		if !double {
			self.toggle(row);
			cx.notify();
			return;
		}
		let paths = self.paths(row);
		let name = self.row_name(row);
		self.state.update(cx, |s, cx| {
			match row {
				// Album/artist: open as its own playlist (reusing a tab of the same name).
				Row::Artist(_) | Row::Album(..) => {
					let p = s.ensure_playlist(&name);
					s.session.active = p;
					s.set_tracks(p, paths);
					s.play_playlist(p, 0);
				}
				// Track: append to the current playlist and play it.
				Row::Track(..) => {
					let p = s.active_or_new_playlist("Library");
					let at = s.insert_tracks(p, None, paths);
					s.play_playlist(p, at);
				}
			}
			cx.notify();
		});
		// The double-click's first click toggled; undo that.
		if !matches!(row, Row::Track(..)) {
			self.toggle(row);
		}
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
			cx.notify();
		}
	}

	fn append(&mut self, index: usize, cx: &mut Context<Self>) {
		let Some(&row) = self.rows.get(index) else {
			return;
		};
		let paths = self.paths(row);
		self.state.update(cx, |s, cx| {
			let p = s.active_or_new_playlist("Library");
			s.insert_tracks(p, None, paths);
			cx.notify();
		});
	}

	fn render_rows(
		&mut self,
		range: std::ops::Range<usize>,
		cx: &mut Context<Self>,
	) -> Vec<gpui_kit::AnyElement> {
		// Copy just the colours and font the rows use (not the whole theme), so `cx` is free
		// for the click handlers below.
		let theme = cx.theme();
		let (list_active, list_hover, muted) =
			(theme.list_active, theme.list_hover, theme.muted_foreground);
		let mono_font = theme.mono_font_family.clone();
		let index = self.built_from.clone().expect("tree built");
		let level = self.level;
		range
			.filter_map(|i| self.rows.get(i).map(|&row| (i, row)))
			.map(|(i, row)| {
				let selected = self.selected == Some(i);
				let (indent, chevron, label, detail): (
					f32,
					Option<bool>,
					SharedString,
					Option<SharedString>,
				) = match row {
					Row::Artist(ai) => {
						let a = &self.tree[ai];
						let open = self.expanded_artists.contains(&a.name)
							|| self
								.rows
								.get(i + 1)
								.is_some_and(|r| matches!(r, Row::Album(x, _) if *x == ai));
						(0.0, Some(open), a.name.clone().into(), None)
					}
					Row::Album(ai, bi) => {
						let artist = &self.tree[ai];
						let b = &artist.albums[bi];
						let open = self.rows.get(i + 1).is_some_and(
							|r| matches!(r, Row::Track(x, y, _) if *x == ai && *y == bi),
						);
						let year = b.year.map(|y| y.to_string());
						// In the flat album list there is no artist row above, so name it here.
						let (indent, detail) = match level {
							ViewLevel::Albums => (
								0.0,
								Some(match year {
									Some(y) => format!("{} · {y}", artist.name),
									None => artist.name.clone(),
								}),
							),
							_ => (14.0, year),
						};
						(
							indent,
							Some(open),
							b.title.clone().into(),
							detail.map(Into::into),
						)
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
						(indent, None, title.into(), len)
					}
				};
				let is_track = chevron.is_none();
				let hovered = self.hovered == Some(i);
				h_flex()
					.id(("lib-row", i))
					.w_full()
					.h(px(ROW_HEIGHT))
					.pl(px(8.0 + indent))
					.pr_2()
					.gap_1()
					.text_sm()
					.cursor_default()
					.when(selected, |d| d.bg(list_active))
					.when(!selected, |d| d.hover(|d| d.bg(list_hover)))
					.child(
						div()
							.w(px(16.))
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
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.when(matches!(row, Row::Artist(_)), |d| {
								d.font_weight(FontWeight::MEDIUM)
							})
							.when(is_track, |d| d.text_color(muted))
							.child(label),
					)
					.when_some(detail, |d, text| {
						d.child(
							div()
								.flex_shrink_0()
								.text_xs()
								.font_family(mono_font.clone())
								.text_color(muted)
								.child(text),
						)
					})
					// A fixed-size slot, so the text doesn't move when the button appears.
					.child(div().size_5().flex_shrink_0().when(hovered, |d| {
						d.child(
							Button::new(("lib-add", i))
								.icon(IconName::Plus)
								.ghost()
								.xsmall()
								.tooltip("Add to current playlist")
								.on_click(cx.listener(move |this, _, _, cx| {
									cx.stop_propagation();
									this.append(i, cx);
								})),
						)
					}))
					.on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
						this.set_hovered(i, *is_hovered, cx)
					}))
					.on_click(
						cx.listener(move |this, ev: &ClickEvent, _, cx| this.click(i, ev, cx)),
					)
					.into_any_element()
			})
			.collect()
	}
}

/// The progress line shown while the library is being scanned.
fn scan_text(progress: Option<&ScanProgress>) -> Option<String> {
	progress.map(|p| match p.phase {
		ScanPhase::Walking => format!("Scanning… {} files", p.done),
		ScanPhase::Reading => format!("Reading tags {}/{}", p.done, p.total),
	})
}

/// Rows for the Artist → Album → Track tree. While filtering, matches are expanded so
/// they're visible.
fn rows_artists(
	tree: &[ArtistNode],
	lower: &LowerNames,
	q: &str,
	expanded_artists: &HashSet<String>,
	expanded_albums: &HashSet<(String, String)>,
) -> Vec<Row> {
	let mut rows = Vec::new();
	let filtering = !q.is_empty();
	for (ai, artist) in tree.iter().enumerate() {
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
				|| expanded_albums.contains(&(artist.name.clone(), album.title.clone()));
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
fn rows_albums(
	tree: &[ArtistNode],
	lower: &LowerNames,
	q: &str,
	expanded_albums: &HashSet<(String, String)>,
) -> Vec<Row> {
	let mut rows = Vec::new();
	let filtering = !q.is_empty();
	for (ai, artist) in tree.iter().enumerate() {
		let artist_match = !filtering || lower.artists[ai].contains(q);
		for (bi, album) in artist.albums.iter().enumerate() {
			let album_match = artist_match || lower.albums[ai][bi].contains(q);
			let tracks = matching_tracks(lower, album, album_match, q);
			if tracks.is_empty() {
				continue;
			}
			rows.push(Row::Album(ai, bi));
			let expanded = (filtering && !album_match)
				|| expanded_albums.contains(&(artist.name.clone(), album.title.clone()));
			if expanded {
				rows.extend(tracks.into_iter().map(|ti| Row::Track(ai, bi, ti)));
			}
		}
	}
	rows
}

/// Rows for the flat track list. A track matches by its title, its album or its artist.
fn rows_tracks(tree: &[ArtistNode], lower: &LowerNames, q: &str) -> Vec<Row> {
	let mut rows = Vec::new();
	let filtering = !q.is_empty();
	for (ai, artist) in tree.iter().enumerate() {
		let artist_match = !filtering || lower.artists[ai].contains(q);
		for (bi, album) in artist.albums.iter().enumerate() {
			let album_match = artist_match || lower.albums[ai][bi].contains(q);
			let tracks = matching_tracks(lower, album, album_match, q);
			rows.extend(tracks.into_iter().map(|ti| Row::Track(ai, bi, ti)));
		}
	}
	rows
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
	let style = ButtonCustomVariant::new(cx);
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

impl Render for LibraryPanel {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		self.sync_tree(cx);
		let theme = cx.theme().clone();
		let artists = self.tree.len();
		let albums: usize = self.tree.iter().map(|a| a.albums.len()).sum();
		let tracks = self.index().tracks.len();
		let scan = self.scan_text.clone();
		let count = self.rows.len();

		v_flex()
			.size_full()
			.child(
				v_flex()
					.px_2()
					.pb_2()
					.gap_1p5()
					.child(Input::new(&self.filter).small().cleanable(true))
					.child(match scan {
						// While scanning, show progress instead of the buttons.
						Some(text) => div()
							.px_1()
							.text_xs()
							.text_color(theme.muted_foreground)
							.child(text)
							.into_any_element(),
						None => h_flex()
							.gap_1()
							.child(self.level_button(ViewLevel::Artists, artists, "artists", cx))
							.child(self.level_button(ViewLevel::Albums, albums, "albums", cx))
							.child(self.level_button(ViewLevel::Tracks, tracks, "tracks", cx))
							.into_any_element(),
					}),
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
				uniform_list(
					"library-rows",
					count,
					cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
				)
				.track_scroll(&self.scroll)
				.flex_1()
				.into_any_element()
			})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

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
	fn albums_view_lists_every_album_without_artists() {
		let (tree, lower) = sample();
		let rows = rows_albums(&tree, &lower, "", &HashSet::new());
		assert_eq!(
			rows,
			vec![Row::Album(0, 0), Row::Album(0, 1), Row::Album(1, 0)]
		);
	}

	#[test]
	fn tracks_view_lists_every_track() {
		let (tree, lower) = sample();
		let rows = rows_tracks(&tree, &lower, "");
		assert_eq!(rows.len(), 5);
		assert!(rows.iter().all(|r| matches!(r, Row::Track(..))));
	}

	#[test]
	fn tracks_view_filters_by_artist() {
		let (tree, lower) = sample();
		let rows = rows_tracks(&tree, &lower, "akeboshi");
		assert_eq!(rows, vec![Row::Track(1, 0, 0), Row::Track(1, 0, 1)]);
	}

	#[test]
	fn albums_view_expands_album_when_only_a_track_matches() {
		let (tree, lower) = sample();
		let rows = rows_albums(&tree, &lower, "rain", &HashSet::new());
		assert_eq!(rows, vec![Row::Album(1, 0), Row::Track(1, 0, 1)]);
	}

	#[test]
	fn scan_text_follows_phase() {
		assert_eq!(scan_text(None), None);
		let walking = ScanProgress {
			phase: ScanPhase::Walking,
			done: 500,
			total: 0,
		};
		assert_eq!(
			scan_text(Some(&walking)).as_deref(),
			Some("Scanning… 500 files")
		);
		let reading = ScanProgress {
			phase: ScanPhase::Reading,
			done: 3,
			total: 10,
		};
		assert_eq!(
			scan_text(Some(&reading)).as_deref(),
			Some("Reading tags 3/10")
		);
	}

	#[test]
	fn artists_view_is_collapsed_by_default() {
		let (tree, lower) = sample();
		let rows = rows_artists(&tree, &lower, "", &HashSet::new(), &HashSet::new());
		assert_eq!(rows, vec![Row::Artist(0), Row::Artist(1)]);
	}
}
