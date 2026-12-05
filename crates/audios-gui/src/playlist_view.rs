//! The center pane: playlist tabs and the track table (Audacious's playlist, Zed's look).

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::ui::IconName;
use crate::ui::button::Button;
use crate::ui::{ActiveTheme, Tab, TabBar, TabMove, Theme, h_flex, v_flex};
use gpui::{
	App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement,
	IntoElement, MouseButton, ParentElement, Render, ScrollStrategy, SharedString,
	StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div,
	prelude::FluentBuilder, px, relative, uniform_list,
};

use crate::actions::*;
use crate::format;
use crate::script_fonts::{ScriptFonts, text_cell};
use crate::state::{AppState, Transport, index_after_move};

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

const ROW_HEIGHT: f32 = 28.0;
/// Widths of the DISC and TRACK columns, shared by the header and the rows so they line up.
const DISC_WIDTH: f32 = 40.0;
const TRACK_WIDTH: f32 = 48.0;

pub struct PlaylistView {
	state: Entity<AppState>,
	focus: FocusHandle,
	scroll: UniformListScrollHandle,
	selection: BTreeSet<usize>,
	/// Shift-click / shift-arrow range anchor, and the keyboard cursor.
	anchor: Option<usize>,
	cursor: Option<usize>,
	/// The playlist the selection belongs to; cleared on tab switch.
	shown: usize,
	sort: Option<(Column, bool)>,
	/// What the view last drew from the app state; used to skip redraws when only the
	/// playback position changed.
	drawn: DrawnState,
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
			transport: s.transport,
		}
	}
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
		.w(px(width))
		.text_right()
		.text_xs()
		.font_family(theme.mono_font_family.clone())
		.text_color(theme.muted_foreground)
		.child(text)
}

/// Which marker a playlist tab shows in front of its name.
#[derive(Debug)]
enum TabMarker {
	/// The playing playlist: an icon matching playback (play, pause or stop).
	Icon(IconName),
	/// Any other playlist: a small grey dot.
	Dot,
}

/// The marker for tab `index`, given which playlist is playing and the transport state.
fn tab_marker(index: usize, playing: Option<usize>, transport: Transport) -> TabMarker {
	if playing != Some(index) {
		return TabMarker::Dot;
	}
	let icon = match transport {
		Transport::Playing => IconName::Play,
		Transport::Paused => IconName::Pause,
		Transport::Stopped => IconName::Square,
	};
	TabMarker::Icon(icon)
}

impl PlaylistView {
	pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
		// The app state changes about ten times a second while music plays (the playback
		// position), which this view doesn't show. Only redraw when something it shows changed.
		cx.observe(&state, |this, state, cx| {
			let active = state.read(cx).session.active;
			if active != this.shown {
				this.shown = active;
				this.clear_selection();
			}
			let drawn = DrawnState::of(state.read(cx));
			if drawn != this.drawn {
				this.drawn = drawn;
				cx.notify();
			}
		})
		.detach();
		Self {
			shown: state.read(cx).session.active,
			drawn: DrawnState::of(state.read(cx)),
			state,
			focus: cx.focus_handle(),
			scroll: UniformListScrollHandle::new(),
			selection: BTreeSet::new(),
			anchor: None,
			cursor: None,
			sort: None,
		}
	}

	fn clear_selection(&mut self) {
		self.selection.clear();
		self.anchor = None;
		self.cursor = None;
	}

	fn len(&self, cx: &App) -> usize {
		let s = self.state.read(cx);
		s.session
			.playlists
			.get(s.session.active)
			.map_or(0, |p| p.tracks.len())
	}

	pub fn scroll_to_playing(&mut self, cx: &mut Context<Self>) {
		let s = self.state.read(cx);
		if let Some(playing) = s.playing_playlist {
			let row = s.playing_row(playing);
			self.state.update(cx, |s, cx| {
				s.session.active = playing;
				cx.notify();
			});
			if let Some(row) = row {
				self.scroll.scroll_to_item(row, ScrollStrategy::Center);
				self.selection = BTreeSet::from([row]);
				self.cursor = Some(row);
				self.anchor = Some(row);
			}
		}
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
		window.focus(&self.focus);
		let clicks = match event {
			ClickEvent::Mouse(m) => m.down.click_count,
			_ => 1,
		};
		if clicks >= 2 {
			let playlist = self.state.read(cx).session.active;
			self.state.update(cx, |s, cx| {
				s.play_playlist(playlist, row);
				cx.notify();
			});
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
		self.cursor = Some(row);
		cx.notify();
	}

	fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
		let ascending = !matches!(self.sort, Some((c, true)) if c == column);
		self.sort = Some((column, ascending));
		let s = self.state.read(cx);
		let playlist = s.session.active;
		let Some(p) = s.session.playlists.get(playlist) else {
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
		self.state.update(cx, |s, cx| {
			s.rearrange(playlist, &order);
			cx.notify();
		});
		self.clear_selection();
	}

	// ----- Keyboard -----

	fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
		let len = self.len(cx);
		if len == 0 {
			return;
		}
		let row = match self.cursor {
			Some(c) => (c as isize + delta).clamp(0, len as isize - 1) as usize,
			None => 0,
		};
		if extend {
			let anchor = *self.anchor.get_or_insert(row);
			self.selection = (anchor.min(row)..=anchor.max(row)).collect();
		} else {
			self.selection = BTreeSet::from([row]);
			self.anchor = Some(row);
		}
		self.cursor = Some(row);
		self.scroll.scroll_to_item(row, follow_strategy(delta < 0));
		cx.notify();
	}

	fn play_selected(&mut self, _: &PlaySelected, _: &mut Window, cx: &mut Context<Self>) {
		let Some(row) = self.cursor.or(self.selection.first().copied()) else {
			return;
		};
		let playlist = self.state.read(cx).session.active;
		self.state.update(cx, |s, cx| {
			s.play_playlist(playlist, row);
			cx.notify();
		});
	}

	fn remove_selected(&mut self, _: &RemoveSelected, _: &mut Window, cx: &mut Context<Self>) {
		if self.selection.is_empty() {
			return;
		}
		let rows: Vec<usize> = self.selection.iter().copied().collect();
		let playlist = self.state.read(cx).session.active;
		self.state.update(cx, |s, cx| {
			s.remove_rows(playlist, &rows);
			cx.notify();
		});
		// Keep a cursor near where the removed rows were.
		let next = rows[0].min(self.len(cx).saturating_sub(1));
		self.selection = if self.len(cx) > 0 {
			BTreeSet::from([next])
		} else {
			BTreeSet::new()
		};
		self.cursor = self.selection.first().copied();
		self.anchor = self.cursor;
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
		self.state.update(cx, |s, cx| {
			s.rearrange(playlist, &order);
			cx.notify();
		});
		let shift = |r: usize| if up { r - 1 } else { r + 1 };
		self.selection = rows.iter().map(|&r| shift(r)).collect();
		self.cursor = self.cursor.map(shift);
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
		let primary = cx.theme().primary;
		let grey = cx.theme().muted_foreground;
		let tabs: Vec<Tab> = s
			.session
			.playlists
			.iter()
			.enumerate()
			.map(|(i, p)| {
				let close = Button::new(("close-tab", i))
					.icon(IconName::Close)
					.ghost()
					.xsmall()
					// Pressing the close button shouldn't also pick up the tab for dragging.
					.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
					.on_click(cx.listener(move |this, _, _, cx| {
						cx.stop_propagation();
						this.state.update(cx, |s, cx| {
							s.close_playlist(i);
							cx.notify();
						});
					}));
				// A fixed-size box, so the label doesn't shift when the marker changes.
				let marker = h_flex().ml_2().size_4().justify_center();
				let marker = match tab_marker(i, playing, transport) {
					TabMarker::Icon(icon) => marker.text_color(primary).child(icon),
					TabMarker::Dot => marker.child(div().size(px(6.)).rounded_full().bg(grey)),
				};
				Tab::new()
					.label(p.name.clone())
					.prefix(marker)
					.suffix(close)
			})
			.collect();
		TabBar::new("playlist-tabs")
			.selected_index(s.session.active)
			.children(tabs)
			.on_click(cx.listener(|this, index: &usize, _, cx| {
				let index = *index;
				this.state.update(cx, |s, cx| {
					s.session.active = index;
					cx.notify();
				});
			}))
			// Dragging a tab moves the playlist to where it was dropped.
			.on_reorder(cx.listener(|this, tab_move: &TabMove, _, cx| {
				let TabMove { from, to } = *tab_move;
				// The shown playlist may change position but is still the same playlist, so
				// follow it; otherwise the selection would be cleared as if the tab changed.
				this.shown = index_after_move(this.shown, from, to);
				this.state.update(cx, |s, cx| {
					s.move_playlist(from, to);
					cx.notify();
				});
			}))
			// Middle-clicking a tab closes it, just like its close button.
			.on_middle_click(cx.listener(|this, index: &usize, _, cx| {
				let index = *index;
				this.state.update(cx, |s, cx| {
					s.close_playlist(index);
					cx.notify();
				});
			}))
			.suffix(
				Button::new("new-playlist")
					.icon(IconName::Plus)
					.ghost()
					.small()
					.tooltip("New playlist (Ctrl+T)")
					.on_click(cx.listener(|this, _, _, cx| {
						this.state.update(cx, |s, cx| {
							s.new_numbered_playlist();
							cx.notify();
						});
					})),
			)
	}

	fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let sort = self.sort;
		let header =
			|id: &'static str, label: &'static str, column: Column, cx: &mut Context<Self>| {
				let arrow = match sort {
					Some((c, true)) if c == column => " ↑",
					Some((c, false)) if c == column => " ↓",
					_ => "",
				};
				div()
					.id(id)
					.cursor_pointer()
					.hover(|d| d.text_color(cx.theme().foreground))
					.child(format!("{label}{arrow}"))
					.on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
			};
		h_flex()
			.h(px(26.))
			.px_3()
			.gap_3()
			.flex_shrink_0()
			.text_xs()
			.font_weight(FontWeight::MEDIUM)
			.text_color(theme.table_head_foreground)
			.bg(theme.table_head)
			.border_b_1()
			.border_color(theme.border)
			.child(
				header("h-disc", "DISC", Column::Disc, cx)
					.w(px(DISC_WIDTH))
					.text_right(),
			)
			.child(
				header("h-track", "TRACK", Column::Track, cx)
					.w(px(TRACK_WIDTH))
					.text_right(),
			)
			.child(
				header("h-num", "#", Column::Number, cx)
					.w(px(40.))
					.text_right(),
			)
			.child(
				header("h-title", "TITLE", Column::Title, cx)
					.flex_1()
					.min_w_0(),
			)
			.child(
				header("h-artist", "ARTIST", Column::Artist, cx)
					.w(relative(0.24))
					.min_w_0(),
			)
			.child(
				header("h-album", "ALBUM", Column::Album, cx)
					.w(relative(0.24))
					.min_w_0(),
			)
			.child(
				header("h-len", "LENGTH", Column::Length, cx)
					.w(px(64.))
					.text_right(),
			)
	}

	fn render_rows(
		&mut self,
		range: std::ops::Range<usize>,
		cx: &mut Context<Self>,
	) -> Vec<gpui::AnyElement> {
		// Fonts for titles in scripts the UI font lacks (Japanese, Arabic, ...).
		let fonts = ScriptFonts::current(cx);
		let s = self.state.read(cx);
		let playlist = s.session.active;
		let playing_row = s.playing_row(playlist);
		let transport = s.transport;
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
				let number: gpui::AnyElement = if playing {
					let icon = if transport == Transport::Paused {
						IconName::Pause
					} else {
						IconName::Play
					};
					div()
						.text_color(theme.primary)
						.child(icon)
						.into_any_element()
				} else {
					div().child(format!("{}", row + 1)).into_any_element()
				};
				h_flex()
					.id(("row", row))
					.w_full()
					.h(px(ROW_HEIGHT))
					.px_3()
					.gap_3()
					.text_sm()
					.cursor_default()
					.when(selected, |d| d.bg(theme.table_active))
					.when(!selected, |d| d.hover(|d| d.bg(theme.table_hover)))
					.when(playing, |d| {
						d.text_color(theme.primary).font_weight(FontWeight::MEDIUM)
					})
					.child(number_cell(DISC_WIDTH, text.disc, theme))
					.child(number_cell(TRACK_WIDTH, text.track, theme))
					.child(
						h_flex()
							.w(px(40.))
							.justify_end()
							.text_xs()
							.text_color(if playing {
								theme.primary
							} else {
								theme.muted_foreground
							})
							.font_family(theme.mono_font_family.clone())
							.child(number),
					)
					.child(text_cell(
						div().flex_1().min_w_0().truncate(),
						text.title,
						&fonts,
					))
					.child(text_cell(
						div()
							.w(relative(0.24))
							.min_w_0()
							.truncate()
							.when(!playing, |d| d.text_color(theme.muted_foreground)),
						text.artist,
						&fonts,
					))
					.child(text_cell(
						div()
							.w(relative(0.24))
							.min_w_0()
							.truncate()
							.when(!playing, |d| d.text_color(theme.muted_foreground)),
						text.album,
						&fonts,
					))
					.child(number_cell(64., text.length, theme))
					.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
						this.click_row(row, ev, window, cx)
					}))
					.into_any_element()
			})
			.collect()
	}
}

impl Focusable for PlaylistView {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl Render for PlaylistView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let count = self.len(cx);
		let has_playlists = !self.state.read(cx).session.playlists.is_empty();

		let body: gpui::AnyElement = if count == 0 {
			let hint = if has_playlists {
				"Empty playlist. Double-click an album or track in the library to add it."
			} else {
				"No playlists. Double-click an album in the library, or press Ctrl+T."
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
			uniform_list(
				"playlist-rows",
				count,
				cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
			)
			.track_scroll(self.scroll.clone())
			.flex_1()
			.into_any_element()
		};

		v_flex()
			.id("playlist-view")
			.key_context("Playlist")
			.track_focus(&self.focus)
			.size_full()
			.min_w_0()
			.bg(theme.background)
			.on_action(cx.listener(Self::play_selected))
			.on_action(cx.listener(Self::remove_selected))
			.on_action(cx.listener(Self::select_all))
			.on_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_cursor(-1, false, cx)))
			.on_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_cursor(1, false, cx)))
			.on_action(
				cx.listener(|this, _: &MoveSelectionUp, _, cx| this.move_selection(true, cx)),
			)
			.on_action(
				cx.listener(|this, _: &MoveSelectionDown, _, cx| this.move_selection(false, cx)),
			)
			.when(has_playlists, |d| d.child(self.render_tabs(cx)))
			.when(count > 0, |d| d.child(self.render_header(cx)))
			.child(body)
	}
}

/// How to scroll so a row the keyboard moved to stays in view. GPUI only scrolls when the row
/// is off screen; then moving up puts it at the top edge and moving down at the bottom edge,
/// so the list moves one row at a time instead of jumping.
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
	use audios_library::{Index, Session, Settings, Track};
	use std::sync::Arc;

	/// A library track with only a path, disc and track number.
	fn track(path: &str, disc: Option<u32>, number: Option<u32>) -> Track {
		Track {
			path: path.into(),
			mtime_ns: 0,
			size: 0,
			title: None,
			artist: None,
			album: None,
			album_artist: None,
			genre: None,
			track_no: number,
			disc_no: disc,
			year: None,
			duration_ms: 0,
			sample_rate: None,
			bit_depth: None,
			channels: None,
			bitrate_kbps: None,
		}
	}

	/// Sort `paths` the way clicking `column`'s header would (ascending).
	fn sorted(s: &AppState, paths: &[&str], column: Column) -> Vec<String> {
		let mut paths = paths.to_vec();
		paths.sort_by_key(|p| number_sort_key(s, std::path::Path::new(p), column));
		paths.into_iter().map(String::from).collect()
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
		s.set_library(Arc::new(Index::new(
			vec![],
			vec![
				track("/d2t1", Some(2), Some(1)),
				track("/d1t2", Some(1), Some(2)),
				track("/d1t1", Some(1), Some(1)),
				track("/untagged", None, None),
			],
		)));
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
			TabMarker::Icon(IconName::Play)
		));
		assert!(matches!(
			tab_marker(0, p, Transport::Paused),
			TabMarker::Icon(IconName::Pause)
		));
		assert!(matches!(
			tab_marker(0, p, Transport::Stopped),
			TabMarker::Icon(IconName::Square)
		));
	}

	#[test]
	fn other_tabs_show_a_dot() {
		assert!(matches!(
			tab_marker(1, Some(0), Transport::Playing),
			TabMarker::Dot
		));
		assert!(matches!(
			tab_marker(0, None, Transport::Stopped),
			TabMarker::Dot
		));
	}
}
