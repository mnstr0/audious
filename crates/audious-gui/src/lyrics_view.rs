//! The playing track's lyrics, shown in place of the now-playing cover.
//!
//! When a track starts, its lyrics are looked up on a background thread (so the track never
//! waits for them). Only if some are found does the cover offer them: clicking the cover (or
//! L, or View → Lyrics) shows them, and clicking them shows the cover again.
//!
//! Synced lyrics (LRC files with timestamps) follow the song: the line being sung is
//! highlighted and kept in the middle. Scrolling by hand pauses that for a few seconds.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use audious_library::lyrics::{self, Lyrics, LyricsSource};
use gpui::{
	AnyElement, Context, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
	Render, ScrollHandle, StatefulInteractiveElement, Styled, Window, div, point, px,
};

use crate::state::AppState;
use crate::ui::{ActiveTheme, Scrollbar, v_flex};

/// How much of the theme's background colour lies over the blurred cover behind the lyrics
/// (0 = none, 1 = the cover is hidden). Enough to keep the words readable on any cover.
const BACKDROP_TINT: f32 = 0.6;
/// How long auto-scrolling waits after the user scrolled the lyrics themselves.
const USER_SCROLL_PAUSE: Duration = Duration::from_secs(4);
/// How visible lines already sung are (0 = invisible, 1 = like the current line).
const SUNG_OPACITY: f32 = 0.45;
/// How visible lines still to come are.
const COMING_OPACITY: f32 = 0.75;

/// The playing track's lyrics, drawn over the cover while they are shown. Lives as long as the
/// now-playing panel and follows the playing track.
pub struct LyricsView {
	state: Entity<AppState>,
	/// The track whose lyrics are held (or being looked up).
	track: Option<PathBuf>,
	/// The lyrics of `track`, once found. `None` while looking, or when it has none.
	lyrics: Option<Lyrics>,
	/// Scroll position of the lyrics. Replaced for each new track, so it starts at the top.
	scroll: ScrollHandle,
	/// Whether the scrollbar thumb is being dragged (see [`Scrollbar::for_scroll_handle`]).
	dragging: Rc<Cell<bool>>,
	/// Synced lyrics: the line being sung, if one has started.
	current: Option<usize>,
	/// The line last scrolled to the middle. Differs from `current` when it's time to scroll.
	centred: Option<usize>,
	/// When the user last scrolled the lyrics by hand, to pause auto-scrolling for a moment.
	user_scrolled_at: Option<Instant>,
}

impl LyricsView {
	/// Lyrics for whatever is playing, looked up again whenever the track changes.
	pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
		// `observe` runs the closure whenever the app state reports a change (about ten times
		// a second while playing): a new track needs a new lookup, and a new position may
		// mean a new current line.
		cx.observe(&state, |this, state, cx| {
			let s = state.read(cx);
			let new_track = s.now.as_ref().map(|now| &now.info.path) != this.track.as_ref();
			let position = s.position;
			if new_track {
				this.load(cx);
			} else {
				this.follow(position, cx);
			}
		})
		.detach();
		let mut view = Self {
			state,
			track: None,
			lyrics: None,
			scroll: ScrollHandle::new(),
			dragging: Rc::new(Cell::new(false)),
			current: None,
			centred: None,
			user_scrolled_at: None,
		};
		view.load(cx);
		view
	}

	/// True once lyrics were found for the playing track.
	pub fn has_lyrics(&self) -> bool {
		self.lyrics.is_some()
	}

	/// Look up the playing track's lyrics on a background thread.
	fn load(&mut self, cx: &mut Context<Self>) {
		let now = self.state.read(cx).now.as_ref();
		self.track = now.map(|now| now.info.path.clone());
		self.scroll = ScrollHandle::new();
		self.lyrics = None;
		self.current = None;
		self.centred = None;
		cx.notify();
		let Some(path) = self.track.clone() else {
			return;
		};
		// Reading tags and files touches the disk (maybe a network share), so it happens off
		// the UI thread. `move` hands the closure its own copy of the path.
		let task_path = path.clone();
		let lookup = cx
			.background_executor()
			.spawn(async move { lyrics::find_local(&task_path) });
		cx.spawn(async move |this, cx| {
			let found = lookup.await;
			let _ = this.update(cx, |this, cx| {
				// The track may have changed while we looked; then this answer is stale.
				if this.track.as_ref() != Some(&path) {
					return;
				}
				log::info!(
					"lyrics for {}: {}",
					path.display(),
					match &found {
						Some(lyrics) => describe_source(&lyrics.source),
						None => "none found".into(),
					}
				);
				if found.is_some() {
					this.lyrics = found;
					cx.notify();
				}
			});
		})
		.detach();
	}

	/// Synced lyrics: move the highlight to the line being sung at `position`. Redraws only
	/// when the line changes, not on every position update.
	fn follow(&mut self, position: Duration, cx: &mut Context<Self>) {
		let current = self
			.lyrics
			.as_ref()
			.filter(|found| found.is_synced())
			.and_then(|found| lyrics::current_line(&found.lines, position));
		if current != self.current {
			self.current = current;
			cx.notify();
		}
	}

	/// True for a few seconds after the user scrolled the lyrics, and while they drag the
	/// scrollbar: auto-scrolling waits, so it doesn't fight them.
	fn user_is_scrolling(&self) -> bool {
		self.dragging.get()
			|| self
				.user_scrolled_at
				.is_some_and(|at| at.elapsed() < USER_SCROLL_PAUSE)
	}

	/// The user scrolled the lyrics by hand. Once the pause is over, the next line change
	/// scrolls back to the line being sung.
	fn user_scrolled(&mut self) {
		self.user_scrolled_at = Some(Instant::now());
		self.centred = None;
	}

	/// Scroll the current line to the middle, if it isn't there yet. Uses where the lines were
	/// laid out in the last frame; right after new lyrics arrive there is no layout yet, so it
	/// tries again on the next frame.
	fn centre_current_line(&mut self, window: &mut Window) {
		let Some(line) = self.current else {
			return;
		};
		// Dragging the scrollbar counts as scrolling by hand (and starts the pause).
		if self.dragging.get() {
			self.user_scrolled();
			return;
		}
		if self.centred == Some(line) || self.user_is_scrolling() {
			return;
		}
		let Some(item) = self.scroll.bounds_for_item(line) else {
			window.request_animation_frame();
			return;
		};
		let viewport = self.scroll.bounds();
		let y = centred_offset(
			f32::from(viewport.top()),
			f32::from(viewport.size.height),
			f32::from(item.top()),
			f32::from(item.size.height),
			f32::from(self.scroll.max_offset().height),
		);
		self.scroll.set_offset(point(px(0.), px(y)));
		self.centred = Some(line);
	}
}

/// The scroll offset that puts an item in the middle of a scrolling box, as GPUI counts it
/// (0 = scrolled to the top, more negative = further down), kept within what the box can
/// scroll (`max_scroll` = how far down it can go). The first and last lines can't reach the
/// middle; they stay at the top or the bottom.
///
/// `item_top` is where the item sits when the box is scrolled to the top.
fn centred_offset(
	box_top: f32,
	box_height: f32,
	item_top: f32,
	item_height: f32,
	max_scroll: f32,
) -> f32 {
	let wanted = box_top + (box_height - item_height) / 2.0 - item_top;
	wanted.clamp(-max_scroll.max(0.0), 0.0)
}

/// How a line of synced lyrics is drawn, by where it is relative to the line being sung.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LineState {
	Sung,
	Current,
	Coming,
}

/// Where line `index` is relative to the `current` line (none yet: every line is to come).
fn line_state(index: usize, current: Option<usize>) -> LineState {
	match current {
		Some(current) if index == current => LineState::Current,
		Some(current) if index < current => LineState::Sung,
		_ => LineState::Coming,
	}
}

/// Where lyrics came from, in words, for the line under them and the log.
fn describe_source(source: &LyricsSource) -> String {
	match source {
		LyricsSource::Embedded => "from the file's tags".into(),
		LyricsSource::File(file) => match file.file_name() {
			Some(name) => format!("from {}", name.to_string_lossy()),
			None => "from a lyrics file".into(),
		},
	}
}

impl Render for LyricsView {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		self.centre_current_line(window);
		let synced = self.lyrics.as_ref().is_some_and(Lyrics::is_synced);
		// The panel only draws this view once lyrics were found; without them it stays empty.
		let mut body: Vec<AnyElement> = Vec::new();
		if let Some(found) = &self.lyrics {
			body.extend(found.lines.iter().enumerate().map(|(index, line)| {
				if line.text.is_empty() {
					// A blank line between verses.
					return div().h(px(12.)).into_any_element();
				}
				let line_div = div().child(line.text.clone());
				if !synced {
					return line_div.into_any_element();
				}
				let (color, weight): (Hsla, FontWeight) = match line_state(index, self.current) {
					LineState::Current => (theme.foreground, FontWeight::SEMIBOLD),
					LineState::Sung => (theme.foreground.opacity(SUNG_OPACITY), FontWeight::NORMAL),
					LineState::Coming => {
						(theme.foreground.opacity(COMING_OPACITY), FontWeight::NORMAL)
					}
				};
				line_div
					.text_color(color)
					.font_weight(weight)
					.into_any_element()
			}));
			body.push(
				div()
					.pt_4()
					.text_xs()
					// The note about where the lyrics came from is part of the app, not the song.
					.font_family(theme.font_family.clone())
					.text_color(theme.muted_foreground)
					.child(format!("Lyrics {}", describe_source(&found.source)))
					.into_any_element(),
			);
		}

		let scroll = div()
			.id("lyrics-scroll")
			.size_full()
			.overflow_y_scroll()
			.track_scroll(&self.scroll)
			.on_scroll_wheel(cx.listener(|this, _, _, _| this.user_scrolled()));
		// Synced lyrics are the scrolling box's own children, so the box can tell where each
		// line is (to centre it); line `n` is child `n`. Plain lyrics sit in one column that
		// centres them when they are shorter than the box.
		let scroll = if synced {
			scroll
				.flex()
				.flex_col()
				.items_center()
				.gap_0p5()
				.px_4()
				.py_5()
				.text_center()
				.text_base()
				.children(body)
		} else {
			scroll.child(
				v_flex()
					.w_full()
					.min_h_full()
					.justify_center()
					.items_center()
					.gap_0p5()
					.px_4()
					.py_5()
					.text_center()
					.text_base()
					.children(body),
			)
		};

		// Fills the cover's square (the cover box is `relative`, so `absolute` places this
		// inside it). Clicks fall through to the cover, which shows the cover again.
		div()
			.id("lyrics")
			.absolute()
			.top_0()
			.left_0()
			.size_full()
			// A tint over the blurred cover, so the words stand out from its colours.
			.bg(theme.background.opacity(BACKDROP_TINT))
			.text_color(theme.foreground)
			.font_family(theme.serif_font_family.clone())
			.child(scroll)
			.child(Scrollbar::for_scroll_handle(
				"lyrics-scrollbar",
				&self.scroll,
				&self.dragging,
			))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_line_is_scrolled_to_the_middle() {
		// A 200-pixel box at y = 100; a 20-pixel line 400 pixels down the lyrics (at 500).
		// To sit in the middle it must end up at 100 + 90 = 190, so scroll up by 310.
		assert_eq!(centred_offset(100., 200., 500., 20., 1000.), -310.);
	}

	#[test]
	fn the_first_and_last_lines_stay_within_the_lyrics() {
		// The first line can't go below the top...
		assert_eq!(centred_offset(100., 200., 110., 20., 1000.), 0.);
		// ...and the last can't go past how far the box can scroll.
		assert_eq!(centred_offset(100., 200., 1290., 20., 1000.), -1000.);
		// Lyrics shorter than the box don't scroll at all.
		assert_eq!(centred_offset(100., 200., 250., 20., 0.), 0.);
	}

	#[test]
	fn lines_before_the_current_one_are_sung() {
		assert_eq!(line_state(0, None), LineState::Coming);
		assert_eq!(line_state(3, None), LineState::Coming);
		assert_eq!(line_state(1, Some(2)), LineState::Sung);
		assert_eq!(line_state(2, Some(2)), LineState::Current);
		assert_eq!(line_state(3, Some(2)), LineState::Coming);
	}
}
