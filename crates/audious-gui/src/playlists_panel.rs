//! Left dock, in place of the library: every playlist, one per row, in tab order.
//!
//! Click a row to show that playlist; double-click it (or press Enter, F or Shift+F) to show
//! and play it from where it was paused, with its tab and track scrolled into view.
//! Drag a row up or down to move the playlist, which moves its tab too. The ✕ at the left of a
//! row deletes the playlist; Ctrl+Shift+T brings it back, and Ctrl+Z undoes a move.
//!
//! Keys: W/S (↑/↓) move the highlight, Alt+Shift+W/S (or ↑/↓) move the highlighted playlist,
//! X or Delete deletes it. Ctrl+P (⌘P on macOS) shows or hides the panel.

use std::cell::Cell;
use std::rc::Rc;

use crate::actions::{
	MoveSelectionDown, MoveSelectionUp, PLAYLISTS_CONTEXT, PlaySelected, PlayShownPlaylist,
	RemoveSelected, SelectDown, SelectUp, ShowFocus,
};
use crate::state::{AppState, Transport};
use crate::state_update::update_state;
use crate::ui::button::Button;
use crate::ui::text_input::{Input, InputEvent, InputState, MoveDown};
use crate::ui::{ActiveTheme, IconName, Scrollbar, focus_line, h_flex, rems_from_px, v_flex};
use crate::workspace::dock_heading;
use gpui::{
	App, AppContext, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
	Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, Render, ScrollStrategy,
	SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div,
	prelude::FluentBuilder, uniform_list,
};

const ROW_HEIGHT: f32 = 26.0;

/// The playlists panel. It reads the playlists from the app state each time it draws, so it
/// always shows the tabs as they are.
pub struct PlaylistsPanel {
	state: Entity<AppState>,
	/// The panel's own keyboard focus, so W/S, Enter and Delete act on it.
	focus: FocusHandle,
	/// Counts Shift+Tab presses; a new number restarts the focus line's fade.
	focus_flash: usize,
	/// The highlighted row (a tab position). The keys act on it.
	selected: Option<usize>,
	scroll: UniformListScrollHandle,
	/// The filter box at the top. Only playlists whose name contains its text are listed.
	filter: Entity<InputState>,
	/// The filter text, trimmed and lower-case (empty: every playlist is listed).
	query: String,
	/// True while the scrollbar is being dragged.
	scrollbar_drag: Rc<Cell<bool>>,
	/// What the panel showed when it last drew, to skip redrawing when nothing it shows
	/// changed (the state changes about ten times a second while music plays).
	drawn: Drawn,
}

/// The parts of the app state the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drawn {
	/// Bumped by the state whenever playlists change (tracks, names, tabs added or moved).
	edits: u64,
	active: usize,
	playing: Option<usize>,
	transport: Transport,
}

impl Drawn {
	fn of(state: &AppState) -> Self {
		Drawn {
			edits: state.edits(),
			active: state.session.active,
			playing: state.playing_playlist,
			transport: state.transport,
		}
	}
}

/// Sent after a playlist was started from the panel, so the playlist view can scroll its tab
/// and its playing track into view.
pub struct RevealPlaylist {
	/// The playlist's tab position.
	pub playlist: usize,
}

impl EventEmitter<RevealPlaylist> for PlaylistsPanel {}

/// Carried by GPUI while a row is being dragged: which playlist, and its name for the label
/// that follows the mouse.
#[derive(Clone)]
struct DraggedPlaylist {
	index: usize,
	name: SharedString,
}

/// The small label that follows the mouse while a row is dragged.
impl Render for DraggedPlaylist {
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		div()
			.px_2()
			.py_0p5()
			.text_sm()
			.rounded_sm()
			.bg(theme.list_active)
			.text_color(theme.foreground)
			.border_1()
			.border_color(theme.primary)
			.child(self.name.clone())
	}
}

/// Where the line showing a drop goes on the row the mouse is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropLine {
	/// Above the row: the dragged playlist comes from further down and lands in its place,
	/// pushing it down.
	Above,
	/// Below the row: the dragged playlist comes from further up and lands in its place,
	/// pushing it up.
	Below,
	/// The row is the dragged one itself; dropping there changes nothing.
	None,
}

/// The drop line for dragging the playlist at `from` over the row at `over`.
fn drop_line(from: usize, over: usize) -> DropLine {
	match from.cmp(&over) {
		std::cmp::Ordering::Greater => DropLine::Above,
		std::cmp::Ordering::Less => DropLine::Below,
		std::cmp::Ordering::Equal => DropLine::None,
	}
}

/// Whether a playlist called `name` passes the filter `query` (already trimmed and
/// lower-case). An empty filter lets everything through.
fn matches_query(name: &str, query: &str) -> bool {
	query.is_empty() || name.to_lowercase().contains(query)
}

/// The row `delta` rows away from `current` among `len` rows, stopping at the ends. With no
/// row highlighted yet, the first row (or the last, going up).
fn step_highlight(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
	if len == 0 {
		return None;
	}
	match current {
		Some(row) => Some(row.saturating_add_signed(delta).min(len - 1)),
		None if delta < 0 => Some(len - 1),
		None => Some(0),
	}
}

/// Where the playlist at `row` goes when moved `delta` places, or `None` if it is already at
/// that end (or `row` is not a playlist).
fn moved_row(row: usize, delta: isize, len: usize) -> Option<usize> {
	let to = row.checked_add_signed(delta)?;
	(row < len && to < len && to != row).then_some(to)
}

/// How to bring a row into view after moving `delta` rows: a row that went up off the top
/// lines up with the top, one that went down off the bottom with the bottom. (A row already
/// in view doesn't scroll at all.)
fn scroll_towards(delta: isize) -> ScrollStrategy {
	if delta < 0 {
		ScrollStrategy::Top
	} else {
		ScrollStrategy::Bottom
	}
}

impl PlaylistsPanel {
	/// A playlists panel showing the playlists in `state`.
	pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let filter = cx.new(|cx| InputState::new(cx).placeholder("Filter playlists…"));
		cx.subscribe_in(
			&filter,
			window,
			|this, input, event: &InputEvent, window, cx| match event {
				InputEvent::Change => {
					this.query = input.read(cx).value().trim().to_lowercase();
					cx.notify();
				}
				// Esc leaves the filter but keeps its text; the list gets the keyboard back.
				InputEvent::Escape => this.take_focus(window, cx),
				InputEvent::PressEnter { .. } => {}
			},
		)
		.detach();
		// Only redraw when something the panel shows changed, not on every position tick.
		cx.observe(&state, |this, state, cx| {
			let drawn = Drawn::of(state.read(cx));
			if drawn != this.drawn {
				this.drawn = drawn;
				cx.notify();
			}
		})
		.detach();
		let drawn = Drawn::of(state.read(cx));
		Self {
			state,
			focus: cx.focus_handle(),
			focus_flash: 0,
			selected: None,
			scroll: UniformListScrollHandle::new(),
			filter,
			query: String::new(),
			scrollbar_drag: Rc::new(Cell::new(false)),
			drawn,
		}
	}

	/// Give the panel the keyboard (Tab, Alt+A). If no row is highlighted yet, highlight the
	/// shown playlist (or the first one listed, if the filter hides it), so it is obvious
	/// where the keys will act.
	pub fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		window.focus(&self.focus, cx);
		if self.highlight(cx).is_none() {
			let visible = self.visible_rows(cx);
			let active = self.state.read(cx).session.active;
			let first = if visible.contains(&active) {
				Some(active)
			} else {
				visible.first().copied()
			};
			if let Some(row) = first {
				self.selected = Some(row);
				self.scroll_to_row(row, ScrollStrategy::Center, &visible);
			}
		}
		cx.notify();
	}

	/// The playlists that pass the filter, as tab positions in tab order.
	fn visible_rows(&self, cx: &App) -> Vec<usize> {
		self.state
			.read(cx)
			.session
			.playlists
			.iter()
			.enumerate()
			.filter(|(_, p)| matches_query(&p.name, &self.query))
			.map(|(i, _)| i)
			.collect()
	}

	/// Scroll the list so playlist `row` (a tab position) is in view. `visible` is the list
	/// as `visible_rows` gave it.
	fn scroll_to_row(&self, row: usize, strategy: ScrollStrategy, visible: &[usize]) {
		if let Some(position) = visible.iter().position(|&r| r == row) {
			self.scroll.scroll_to_item(position, strategy);
		}
	}

	/// The highlighted row, if it is still a playlist (one may have been deleted elsewhere)
	/// and the filter doesn't hide it.
	fn highlight(&self, cx: &App) -> Option<usize> {
		let playlists = &self.state.read(cx).session.playlists;
		let row = self.selected?.min(playlists.len().checked_sub(1)?);
		matches_query(&playlists[row].name, &self.query).then_some(row)
	}

	fn playlist_count(&self, cx: &App) -> usize {
		self.state.read(cx).session.playlists.len()
	}

	/// W/S, ↑/↓: move the highlight by `delta` listed rows and keep it in view.
	fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
		let visible = self.visible_rows(cx);
		let current = self
			.highlight(cx)
			.and_then(|row| visible.iter().position(|&r| r == row));
		let Some(next) = step_highlight(current, delta, visible.len()) else {
			return;
		};
		self.selected = Some(visible[next]);
		self.scroll.scroll_to_item(next, scroll_towards(delta));
		cx.notify();
	}

	/// Show the playlist at `row`.
	fn show(&mut self, row: usize, cx: &mut Context<Self>) {
		self.selected = Some(row);
		update_state(&self.state, cx, |s| {
			if row < s.session.playlists.len() {
				s.session.active = row;
			}
		});
		cx.notify();
	}

	/// Show the playlist at `row` and play it from where it was paused (as double-clicking
	/// its tab does): carry on if it is already playing, unpause it if it is paused, otherwise
	/// start from the track and moment it was left at, or from the top if it never played.
	/// Then scroll its tab and that track into view.
	fn show_and_play(&mut self, row: usize, cx: &mut Context<Self>) {
		if row >= self.playlist_count(cx) {
			return;
		}
		self.selected = Some(row);
		update_state(&self.state, cx, |s| {
			s.session.active = row;
			s.play_playlist_from_last_played(row);
		});
		cx.emit(RevealPlaylist { playlist: row });
		cx.notify();
	}

	/// A click on row `row`: show that playlist; a double-click also plays it.
	fn click(
		&mut self,
		row: usize,
		event: &ClickEvent,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		window.focus(&self.focus, cx);
		if matches!(event, ClickEvent::Mouse(m) if m.down.click_count >= 2) {
			self.show_and_play(row, cx);
		} else {
			self.show(row, cx);
		}
	}

	/// Delete the playlist at `row` (✕, X or Delete). Ctrl+Shift+T brings it back. The highlight
	/// stays at the same place, now on the playlist that took its row.
	fn delete(&mut self, row: usize, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| s.close_playlist(row));
		let len = self.playlist_count(cx);
		self.selected = (len > 0).then(|| row.min(len - 1));
		cx.notify();
	}

	/// Move the playlist at `from` to row `to` (a drop, or Alt+Shift+W/S). Its tab moves with it,
	/// and the highlight follows it.
	fn move_playlist(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| s.move_playlist(from, to));
		self.selected = Some(to);
		let visible = self.visible_rows(cx);
		self.scroll_to_row(to, scroll_towards(to as isize - from as isize), &visible);
		cx.notify();
	}

	/// Alt+Shift+W / Alt+Shift+S: move the highlighted playlist one place up (`-1`) or down (`1`).
	fn move_highlighted(&mut self, delta: isize, cx: &mut Context<Self>) {
		let len = self.playlist_count(cx);
		let Some(row) = self.highlight(cx) else {
			return;
		};
		if let Some(to) = moved_row(row, delta, len) {
			self.move_playlist(row, to, cx);
		}
	}

	/// The rows `range` of the list: ✕ button, name and track count.
	fn render_rows(
		&mut self,
		range: std::ops::Range<usize>,
		cx: &mut Context<Self>,
	) -> Vec<gpui::AnyElement> {
		let theme = cx.theme();
		let (list_active, list_hover, muted, foreground, primary) = (
			theme.list_active,
			theme.list_hover,
			theme.muted_foreground,
			theme.foreground,
			theme.primary,
		);
		let mono_font = theme.mono_font_family.clone();
		// Read what the rows show first: reading the state borrows `cx`, which the handlers
		// below need to borrow again.
		let (rows, active, playing) = {
			let s = self.state.read(cx);
			let visible = self.visible_rows(cx);
			let rows: Vec<(usize, SharedString, usize)> = range
				.filter_map(|position| visible.get(position).copied())
				.filter_map(|i| s.session.playlists.get(i).map(|p| (i, p)))
				.map(|(i, p)| (i, SharedString::from(p.name.clone()), p.tracks.len()))
				.collect();
			let playing = s
				.playing_playlist
				.filter(|_| s.transport != Transport::Stopped);
			(rows, s.session.active, playing)
		};
		let highlight = self.highlight(cx);
		let scrolling = self.scrollbar_drag.get();
		rows.into_iter()
			.map(|(i, name, tracks)| {
				let selected = highlight == Some(i);
				// The shown playlist stands out in full color, the playing one in the accent.
				let name_color: Hsla = if playing == Some(i) {
					primary
				} else if i == active {
					foreground
				} else {
					muted
				};
				let dragged = DraggedPlaylist {
					index: i,
					name: name.clone(),
				};
				h_flex()
					.id(("playlists-row", i))
					.w_full()
					.h(rems_from_px(ROW_HEIGHT))
					.pr_2()
					.pl_1()
					.gap_1()
					.text_sm()
					.cursor_default()
					.when(selected, |d| d.bg(list_active))
					.when(!selected && !scrolling, |d| d.hover(|d| d.bg(list_hover)))
					.child(
						Button::new(("delete-playlist", i))
							.icon(IconName::Close)
							.ghost()
							.xsmall()
							.tooltip("Delete playlist")
							// Pressing the button shouldn't also pick up the row for dragging.
							.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
							.on_click(cx.listener(move |this, _, _, cx| {
								cx.stop_propagation();
								this.delete(i, cx);
							})),
					)
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.text_color(name_color)
							.when(i == active, |d| d.font_weight(FontWeight::MEDIUM))
							.child(name),
					)
					.child(
						div()
							.flex_shrink_0()
							.font_family(mono_font.clone())
							.text_color(muted)
							.child(tracks.to_string()),
					)
					.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
						this.click(i, event, window, cx)
					}))
					// Dragging a row moves the playlist; a line shows where it will land.
					.on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
					.drag_over::<DraggedPlaylist>(move |style, dragged, _, _| {
						match drop_line(dragged.index, i) {
							DropLine::Above => style.border_t_2().border_color(primary),
							DropLine::Below => style.border_b_2().border_color(primary),
							DropLine::None => style,
						}
					})
					.on_drop(cx.listener(move |this, dragged: &DraggedPlaylist, _, cx| {
						if dragged.index != i {
							this.move_playlist(dragged.index, i, cx);
						}
					}))
					.into_any_element()
			})
			.collect()
	}
}

impl Focusable for PlaylistsPanel {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl Render for PlaylistsPanel {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let focused = self.focus.contains_focused(window, cx);
		let total = self.playlist_count(cx);
		let count = self.visible_rows(cx).len();

		v_flex()
			.size_full()
			.track_focus(&self.focus)
			.key_context(PLAYLISTS_CONTEXT)
			.on_action(cx.listener(|this, _: &ShowFocus, _, cx| {
				this.focus_flash += 1;
				cx.notify();
			}))
			.on_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_highlight(-1, cx)))
			.on_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_highlight(1, cx)))
			.on_action(
				cx.listener(|this, _: &MoveSelectionUp, _, cx| this.move_highlighted(-1, cx)),
			)
			.on_action(
				cx.listener(|this, _: &MoveSelectionDown, _, cx| this.move_highlighted(1, cx)),
			)
			.on_action(cx.listener(|this, _: &PlaySelected, _, cx| {
				if let Some(row) = this.highlight(cx) {
					this.show_and_play(row, cx);
				}
			}))
			// Shift+F: elsewhere it plays the shown playlist; here, the highlighted one.
			.on_action(cx.listener(|this, _: &PlayShownPlaylist, _, cx| {
				if let Some(row) = this.highlight(cx) {
					this.show_and_play(row, cx);
				}
			}))
			.on_action(cx.listener(|this, _: &RemoveSelected, _, cx| {
				if let Some(row) = this.highlight(cx) {
					this.delete(row, cx);
				}
			}))
			// ↓ in the filter box (it reports MoveDown, which bubbles up to here) moves into
			// the list and highlights a row.
			.on_action(cx.listener(|this, _: &MoveDown, window, cx| this.take_focus(window, cx)))
			.child(dock_heading("PLAYLISTS", cx))
			.child(
				div()
					.px_2()
					.pb_2()
					.child(Input::new(&self.filter).small().cleanable(true)),
			)
			.child(if count == 0 {
				div()
					.px_3()
					.text_sm()
					.text_color(theme.muted_foreground)
					.child(if total == 0 {
						"No playlists"
					} else {
						"No matching playlists"
					})
					.into_any_element()
			} else {
				div()
					.relative()
					.flex_1()
					.min_h_0()
					.child(
						uniform_list(
							"playlists-rows",
							count,
							cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
						)
						.track_scroll(&self.scroll)
						.size_full(),
					)
					.child(Scrollbar::new(
						"playlists-scrollbar",
						&self.scroll,
						&self.scrollbar_drag,
					))
					.into_any_element()
			})
			.when(focused, |d| d.child(focus_line(self.focus_flash, cx)))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_filter_matches_part_of_a_name_in_any_case() {
		assert!(matches_query("Road Trip", ""));
		assert!(matches_query("Road Trip", "trip"));
		assert!(matches_query("Road Trip", "d tr"));
		assert!(!matches_query("Road Trip", "jazz"));
	}

	#[test]
	fn the_drop_line_sits_on_the_side_the_playlist_will_land() {
		// Dragged up from row 3 onto row 1: it lands above row 1's playlist.
		assert_eq!(drop_line(3, 1), DropLine::Above);
		// Dragged down from row 0 onto row 2: it lands below row 2's playlist.
		assert_eq!(drop_line(0, 2), DropLine::Below);
		assert_eq!(drop_line(2, 2), DropLine::None);
	}

	#[test]
	fn the_highlight_moves_and_stops_at_the_ends() {
		assert_eq!(step_highlight(Some(1), 1, 3), Some(2));
		assert_eq!(step_highlight(Some(2), 1, 3), Some(2));
		assert_eq!(step_highlight(Some(0), -1, 3), Some(0));
		// Nothing highlighted: down starts at the top, up at the bottom.
		assert_eq!(step_highlight(None, 1, 3), Some(0));
		assert_eq!(step_highlight(None, -1, 3), Some(2));
		assert_eq!(step_highlight(Some(0), 1, 0), None);
	}

	#[test]
	fn a_playlist_moves_one_place_but_not_past_the_ends() {
		assert_eq!(moved_row(1, -1, 3), Some(0));
		assert_eq!(moved_row(1, 1, 3), Some(2));
		assert_eq!(moved_row(0, -1, 3), None);
		assert_eq!(moved_row(2, 1, 3), None);
		assert_eq!(moved_row(5, 1, 3), None);
	}
}
