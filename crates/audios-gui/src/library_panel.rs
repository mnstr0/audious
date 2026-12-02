//! Left dock: the library as an Artist → Album → Track tree (Zed's project panel style).
//!
//! Click expands/collapses. Double-click an artist or album to open it as a new playlist and
//! play it; double-click a track to add it to the current playlist and play it. The `+` button
//! on hover appends to the current playlist without playing.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use audios_library::{ArtistNode, Index, ScanPhase};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::{
	App, AppContext, ClickEvent, Context, Entity, FontWeight, InteractiveElement, IntoElement,
	ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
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

pub struct LibraryPanel {
	state: Entity<AppState>,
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
		cx.observe(&state, |this, _, cx| {
			if this.sync_tree(cx) {
				cx.notify();
			}
		})
		.detach();
		let mut this = Self {
			state,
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
		};
		this.sync_tree(cx);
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

	fn index(&self) -> &Index {
		self.built_from.as_deref().expect("tree built")
	}

	/// Flatten the tree into visible rows, applying the filter. While filtering, matches are
	/// expanded so they're visible.
	fn rebuild_rows(&mut self) {
		let mut rows = Vec::new();
		let q = self.query.as_str();
		let filtering = !q.is_empty();
		for (ai, artist) in self.tree.iter().enumerate() {
			let artist_match = !filtering || self.lower.artists[ai].contains(q);
			let mut album_rows = Vec::new();
			for (bi, album) in artist.albums.iter().enumerate() {
				let album_match = artist_match || self.lower.albums[ai][bi].contains(q);
				let tracks: Vec<usize> = (0..album.tracks.len())
					.filter(|&ti| {
						album_match || self.lower.track_titles[album.tracks[ti]].contains(q)
					})
					.collect();
				if tracks.is_empty() {
					continue;
				}
				album_rows.push(Row::Album(ai, bi));
				// Check the cheap condition first; the set lookup needs the names copied.
				let expanded = (filtering && !album_match)
					|| self
						.expanded_albums
						.contains(&(artist.name.clone(), album.title.clone()));
				if expanded {
					album_rows.extend(tracks.into_iter().map(|ti| Row::Track(ai, bi, ti)));
				}
			}
			if album_rows.is_empty() {
				continue;
			}
			rows.push(Row::Artist(ai));
			if (filtering && !artist_match) || self.expanded_artists.contains(&artist.name) {
				rows.extend(album_rows);
			}
		}
		self.rows = rows;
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
		let theme = cx.theme().clone();
		let index = self.built_from.clone().expect("tree built");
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
						let b = &self.tree[ai].albums[bi];
						let open = self.rows.get(i + 1).is_some_and(
							|r| matches!(r, Row::Track(x, y, _) if *x == ai && *y == bi),
						);
						(
							14.0,
							Some(open),
							b.title.clone().into(),
							b.year.map(|y| y.to_string().into()),
						)
					}
					Row::Track(ai, bi, ti) => {
						let t = &index.tracks[self.tree[ai].albums[bi].tracks[ti]];
						let title = match t.track_no {
							Some(n) => format!("{n:02}  {}", t.display_title()),
							None => t.display_title(),
						};
						let len = (t.duration_ms > 0).then(|| format::time(t.duration()).into());
						(32.0, None, title.into(), len)
					}
				};
				let is_track = chevron.is_none();
				h_flex()
					.id(("lib-row", i))
					.w_full()
					.group("lib-row")
					.h(px(ROW_HEIGHT))
					.pl(px(8.0 + indent))
					.pr_2()
					.gap_1()
					.text_sm()
					.cursor_default()
					.when(selected, |d| d.bg(theme.list_active))
					.when(!selected, |d| d.hover(|d| d.bg(theme.list_hover)))
					.child(
						div()
							.w(px(16.))
							.flex_shrink_0()
							.text_color(theme.muted_foreground)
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
							.when(is_track, |d| d.text_color(theme.muted_foreground))
							.child(label),
					)
					.when_some(detail, |d, text| {
						d.child(
							div()
								.flex_shrink_0()
								.text_xs()
								.font_family(theme.mono_font_family.clone())
								.text_color(theme.muted_foreground)
								.child(text),
						)
					})
					.child(
						div()
							.invisible()
							.group_hover("lib-row", |d| d.visible())
							.child(
								Button::new(("lib-add", i))
									.icon(IconName::Plus)
									.ghost()
									.xsmall()
									.tooltip("Add to current playlist")
									.on_click(cx.listener(move |this, _, _, cx| {
										cx.stop_propagation();
										this.append(i, cx);
									})),
							),
					)
					.on_click(
						cx.listener(move |this, ev: &ClickEvent, _, cx| this.click(i, ev, cx)),
					)
					.into_any_element()
			})
			.collect()
	}
}

impl Render for LibraryPanel {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		self.sync_tree(cx);
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let albums: usize = self.tree.iter().map(|a| a.albums.len()).sum();
		let summary = format!(
			"{} artists · {albums} albums · {} tracks",
			self.tree.len(),
			s.library.tracks.len()
		);
		let scan = s.scan.as_ref().map(|p| match p.phase {
			ScanPhase::Walking => format!("Scanning… {} files", p.done),
			ScanPhase::Reading => format!("Reading tags {}/{}", p.done, p.total),
		});
		let count = self.rows.len();

		v_flex()
			.size_full()
			.child(
				v_flex()
					.px_2()
					.pb_2()
					.gap_1p5()
					.child(Input::new(&self.filter).small().cleanable(true))
					.child(
						div()
							.px_1()
							.text_xs()
							.text_color(theme.muted_foreground)
							.child(scan.unwrap_or(summary)),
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
