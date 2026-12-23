//! The full-screen visualizer's now-playing card (View → Full-Screen Visualizer, Shift+F11).
//!
//! While the visualizer fills the screen, a small card with the cover, title, artist, album,
//! year and play time fades in at a corner of the screen (bottom left unless Settings →
//! Customization → Visualizer → "Track info corner" picks another), stays for a few seconds
//! and fades away, so it never covers the picture for long. It shows again whenever the
//! full-screen visualizer opens, whenever the track changes, and whenever the mouse moves (see [`CardClock`]). With
//! Settings → Customization → Visualizer → "Keep track info on screen" on, it fades in and then
//! stays (every method's `stays` argument).

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
	App, Div, FontWeight, ImageSource, IntoElement, ObjectFit, ParentElement, Pixels, RenderImage,
	SharedString, Styled, StyledImage, div, img, prelude::FluentBuilder, px,
};

use audious_library::settings::ScreenCorner;

use crate::layout::LayoutClass;
use crate::script_fonts::{ScriptFonts, text_cell};
use crate::ui::marquee::looping_marquee;
use crate::ui::{ActiveTheme, IconName, h_flex, v_flex};
use crate::workspace::glow;

/// How long the card takes to fade in, and again to fade out.
const FADE: Duration = Duration::from_millis(800);
/// How long the card stays fully visible between fading in and fading out.
const HOLD: Duration = Duration::from_secs(9);
/// How long the mouse pointer may sit still over a visualizer (the band or full screen) before
/// it hides. It applies whether or not "Keep track info on screen" keeps the card up, and is
/// shorter than the 9 seconds (`HOLD`) after a mouse move that the card stays fully visible.
pub const CURSOR_HIDE_AFTER: Duration = Duration::from_millis(4200);
/// The cover's width and height on the card, in pixels.
pub const COVER_SIDE: f32 = 112.0;
/// Space between the card and the screen's edges, in pixels.
const MARGIN: f32 = 40.0;

/// The card's whole life: fade in, hold, fade out.
fn lifetime() -> Duration {
	FADE + HOLD + FADE
}

/// How visible the card is (0 = gone, 1 = fully) `elapsed` into its life. A card that
/// `stays` fades in and then never fades out.
fn opacity_after(elapsed: Duration, stays: bool) -> f32 {
	let total = lifetime().as_secs_f32();
	let fade = FADE.as_secs_f32();
	let at = elapsed.as_secs_f32().min(total);
	if at < fade {
		at / fade
	} else if stays {
		1.0
	} else if at > total - fade {
		(total - at) / fade
	} else {
		1.0
	}
}

/// Where in its life to put the card when the mouse moves, given how far into its life it is
/// now (`None` if it has never shown). It must never blink, so:
///
/// - fading in: carry on fading in;
/// - fully visible: stay so, and start the full hold again;
/// - fading out or gone: fade in again from however visible it is now.
///
/// A card that `stays` is never fading out or gone once it has faded in, so it stays fully
/// visible.
fn woken(elapsed: Option<Duration>, stays: bool) -> Duration {
	match elapsed {
		None => Duration::ZERO,
		Some(e) if e < FADE => e,
		Some(_) if stays => FADE,
		Some(e) if e <= FADE + HOLD => FADE,
		Some(e) => FADE.mul_f32(opacity_after(e, false)),
	}
}

/// Times the card's fade. It only remembers when the card (in effect) appeared; how visible
/// it is follows from the time since. Every method takes the time `now`, so tests can pick it.
#[derive(Default)]
pub struct CardClock {
	/// When the card started fading in; `None` until it first shows.
	shown_at: Option<Instant>,
	/// When lines too long for the card start sliding: once the card has faded in, after it
	/// opened, the track changed, or the mouse brought it back after it had faded away. Other
	/// mouse moves leave it alone, so the text doesn't jump back to its start.
	slide_from: Option<Instant>,
}

impl CardClock {
	/// Start the card's life again from the beginning (fade in, hold, fade out): when the
	/// full-screen visualizer opens or the track changes.
	pub fn show(&mut self, now: Instant) {
		self.shown_at = Some(now);
		self.slide_from = Some(now + FADE);
	}

	/// A new track started. A card that fades starts its life again (see [`CardClock::show`]);
	/// one that `stays` just carries on, so it doesn't blink at every track.
	pub fn track_changed(&mut self, now: Instant, stays: bool) {
		if stays {
			self.wake(now, true);
			// From now, or once the card has faded in if it is still doing that.
			self.slide_from = self.shown_at.map(|shown_at| (shown_at + FADE).max(now));
		} else {
			self.show(now);
		}
	}

	/// The mouse moved: bring the card back without making it blink (see [`woken`]).
	/// A card that had faded away (or never showed) comes back with its lines at their start.
	pub fn wake(&mut self, now: Instant, stays: bool) {
		let was_gone = self.opacity(now, stays) <= 0.0;
		let back = woken(self.elapsed(now), stays);
		// `checked_sub` gives `None` instead of crashing if `now` were too early to go back
		// that far (which can't really happen); then the card just starts from the beginning.
		let shown_at = now.checked_sub(back).unwrap_or(now);
		self.shown_at = Some(shown_at);
		if was_gone {
			self.slide_from = Some(shown_at + FADE);
		}
	}

	/// How visible the card is at `now` (0 = gone, 1 = fully).
	pub fn opacity(&self, now: Instant, stays: bool) -> f32 {
		self.elapsed(now)
			.map_or(0.0, |elapsed| opacity_after(elapsed, stays))
	}

	/// Whether the card is still changing at `now`, so more frames are needed: while it
	/// fades or shows, or for a card that `stays`, only while it fades in.
	pub fn is_running(&self, now: Instant, stays: bool) -> bool {
		let end = if stays { FADE } else { lifetime() };
		self.elapsed(now).is_some_and(|e| e < end)
	}

	/// When lines too long for the card start sliding (see `slide_from`), or `now` for a
	/// card that never showed. They wait a moment more before moving (see [`marquee`]).
	pub fn slide_started(&self, now: Instant) -> Instant {
		self.slide_from.unwrap_or(now)
	}

	fn elapsed(&self, now: Instant) -> Option<Duration> {
		self.shown_at
			.map(|shown_at| now.saturating_duration_since(shown_at))
	}
}

/// What the card shows about the playing track.
pub struct CardDetails {
	pub title: String,
	pub artist: Option<String>,
	pub album: Option<String>,
	pub year: Option<u16>,
	/// The decoded cover, or `None` for a track without one (a music note is shown instead).
	pub cover: Option<Arc<RenderImage>>,
	/// Whether the track is playing (not paused or stopped): the title then glows in the
	/// theme's accent color, like the toolbar's.
	pub playing: bool,
	/// The time played so far and the track's length, formatted as the toolbar shows them
	/// ("1:23" and "4:56").
	pub elapsed: String,
	pub total: String,
}

/// The card's line under the artist: "Album · 1997", just one of them, or nothing.
pub fn album_line(album: Option<&str>, year: Option<u16>) -> Option<String> {
	match (album, year) {
		(Some(album), Some(year)) => Some(format!("{album} · {year}")),
		(Some(album), None) => Some(album.to_string()),
		(None, Some(year)) => Some(year.to_string()),
		(None, None) => None,
	}
}

/// The widest the card may be on a screen `screen_width` pixels wide: a quarter of it in a
/// landscape layout, half of it in a portrait one, where the screen is narrow.
pub fn card_max_width(screen_width: f32, layout: LayoutClass) -> f32 {
	match layout {
		LayoutClass::Portrait => screen_width / 2.0,
		LayoutClass::Standard | LayoutClass::Ultrawide => screen_width / 4.0,
	}
}

/// One line of the card's text, in the style `cell` makes. It never wraps: a line too long
/// for the card loops round, starting at `slide_from` (see [`looping_marquee`]).
pub fn card_line(
	id: &'static str,
	cell: impl Fn() -> Div,
	text: impl Into<SharedString>,
	slide_from: Instant,
	fonts: &ScriptFonts,
) -> Div {
	let text = text.into();
	// The loop draws the text twice, so `cell` makes two cells. Cloning a `SharedString` only
	// copies a pointer to the same text.
	let label = |text| text_cell(cell().flex_shrink_0().whitespace_nowrap(), text, fonts);
	h_flex().child(looping_marquee(
		id,
		label(text.clone()),
		label(text),
		slide_from,
	))
}

/// The card, placed in the screen's `corner`, drawn `opacity` visible (from
/// [`CardClock::opacity`]). It is as wide as its longest line, but never wider than
/// `max_width` (see [`card_max_width`]); longer lines slide, starting at `slide_from`.
pub fn card(
	details: CardDetails,
	opacity: f32,
	max_width: Pixels,
	corner: ScreenCorner,
	slide_from: Instant,
	cx: &App,
) -> impl IntoElement {
	let theme = cx.theme();
	// Fonts for names in scripts the UI font lacks (Japanese, Arabic, ...).
	let fonts = ScriptFonts::current(cx);
	let cover = div()
		.size(px(COVER_SIDE))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded_md()
		.overflow_hidden()
		.bg(theme.muted)
		.map(|d| match details.cover {
			Some(image) => d.child(
				img(ImageSource::Render(image))
					.size_full()
					.object_fit(ObjectFit::Contain),
			),
			None => d
				.text_color(theme.muted_foreground)
				.text_2xl()
				.child(IconName::Music),
		});
	// `min_w_0` lets the column shrink below its longest line when the card hits `max_width`;
	// the lines' sliding cells then clip what doesn't fit.
	let text = v_flex()
		.min_w_0()
		.gap_0p5()
		// The title's cells set no color of their own: they take the one `glow` fades.
		.child(glow(
			card_line(
				"card-title",
				|| div().text_xl().font_weight(FontWeight::SEMIBOLD),
				details.title,
				slide_from,
				&fonts,
			),
			"card-title-glow",
			details.playing,
			theme.primary,
			theme.popover_foreground,
		))
		.when_some(details.artist, |d, artist| {
			d.child(card_line(
				"card-artist",
				|| div().text_color(theme.popover_foreground),
				artist,
				slide_from,
				&fonts,
			))
		})
		.when_some(
			album_line(details.album.as_deref(), details.year),
			|d, line| {
				d.child(card_line(
					"card-album",
					|| div().text_sm().text_color(theme.muted_foreground),
					line,
					slide_from,
					&fonts,
				))
			},
		)
		// "1:23 / 4:56", like the toolbar: a monospaced font so the digits don't shift
		// sideways as the time ticks, and the elapsed time glows while playing.
		.child(
			h_flex()
				.text_sm()
				.font_family(theme.mono_font_family.clone())
				.child(glow(
					div().child(details.elapsed),
					"card-elapsed",
					details.playing,
					theme.primary,
					theme.popover_foreground,
				))
				.child(
					div()
						.text_color(theme.muted_foreground)
						.child(format!(" / {}", details.total)),
				),
		);
	let card = h_flex()
		.max_w(max_width)
		.gap_4()
		.p_3()
		.rounded_lg()
		.border_1()
		.border_color(theme.border)
		.bg(theme.popover.opacity(0.85))
		.shadow_lg()
		.child(cover)
		.child(text)
		.opacity(opacity);
	let margin = px(MARGIN);
	let placed = div().absolute();
	let placed = match corner {
		ScreenCorner::TopLeft => placed.top(margin).left(margin),
		ScreenCorner::TopRight => placed.top(margin).right(margin),
		ScreenCorner::BottomLeft => placed.bottom(margin).left(margin),
		ScreenCorner::BottomRight => placed.bottom(margin).right(margin),
	};
	placed.child(card)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A clock whose card was shown at `start`.
	fn shown_at(start: Instant) -> CardClock {
		let mut clock = CardClock::default();
		clock.show(start);
		clock
	}

	/// Whether `a` and `b` are equal but for float rounding.
	fn about(a: f32, b: f32) -> bool {
		(a - b).abs() < 1e-3
	}

	#[test]
	fn the_card_starts_and_ends_invisible() {
		let start = Instant::now();
		let clock = shown_at(start);
		assert_eq!(clock.opacity(start, false), 0.0);
		assert!(about(clock.opacity(start + lifetime(), false), 0.0));
		assert!(!clock.is_running(start + lifetime(), false));
	}

	#[test]
	fn a_card_never_shown_is_invisible_and_needs_no_frames() {
		let clock = CardClock::default();
		assert_eq!(clock.opacity(Instant::now(), false), 0.0);
		assert!(!clock.is_running(Instant::now(), false));
	}

	#[test]
	fn the_card_is_fully_visible_while_it_holds() {
		assert!(about(opacity_after(FADE, false), 1.0));
		assert_eq!(opacity_after(FADE + HOLD / 2, false), 1.0);
		assert!(about(opacity_after(FADE + HOLD, false), 1.0));
	}

	#[test]
	fn the_card_is_half_visible_halfway_through_each_fade() {
		assert!(about(opacity_after(FADE / 2, false), 0.5));
		assert!(about(opacity_after(FADE + HOLD + FADE / 2, false), 0.5));
	}

	#[test]
	fn time_past_the_end_stays_invisible() {
		assert!(about(opacity_after(lifetime() * 2, false), 0.0));
	}

	#[test]
	fn moving_the_mouse_brings_a_gone_card_back_with_the_same_timing() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let moved = start + lifetime() + Duration::from_secs(10);
		clock.wake(moved, false);
		assert_eq!(clock.opacity(moved, false), 0.0, "it fades in, not pops in");
		assert!(about(clock.opacity(moved + FADE, false), 1.0));
		assert!(about(clock.opacity(moved + FADE + HOLD, false), 1.0));
		assert!(about(clock.opacity(moved + lifetime(), false), 0.0));
	}

	#[test]
	fn moving_the_mouse_restarts_the_hold_of_a_visible_card() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let moved = start + FADE + HOLD - Duration::from_millis(100);
		clock.wake(moved, false);
		assert_eq!(
			clock.opacity(moved, false),
			1.0,
			"a visible card doesn't blink"
		);
		// Without the move it would have faded away by now; with it, it holds a full HOLD more.
		assert!(about(clock.opacity(moved + HOLD, false), 1.0));
		assert!(about(clock.opacity(moved + HOLD + FADE, false), 0.0));
	}

	#[test]
	fn moving_the_mouse_while_fading_out_fades_back_in_from_there() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let moved = start + FADE + HOLD + FADE / 2;
		let before = clock.opacity(moved, false);
		clock.wake(moved, false);
		assert!(
			about(clock.opacity(moved, false), before),
			"no jump in visibility"
		);
		assert!(
			clock.opacity(moved + FADE / 4, false) > before,
			"fading in again"
		);
		assert!(about(clock.opacity(moved + FADE / 2 + HOLD, false), 1.0));
	}

	#[test]
	fn moving_the_mouse_while_fading_in_carries_on() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let moved = start + FADE / 4;
		clock.wake(moved, false);
		assert!(about(clock.opacity(moved, false), 0.25));
		assert!(about(clock.opacity(start + FADE, false), 1.0));
	}

	#[test]
	fn the_mouse_can_show_a_card_that_never_showed() {
		let now = Instant::now();
		let mut clock = CardClock::default();
		clock.wake(now, false);
		assert!(clock.is_running(now, false));
		assert!(about(clock.opacity(now + FADE, false), 1.0));
	}

	#[test]
	fn a_card_that_stays_fades_in_and_never_fades_out() {
		let start = Instant::now();
		let clock = shown_at(start);
		assert_eq!(clock.opacity(start, true), 0.0, "it still fades in");
		assert!(about(clock.opacity(start + FADE / 2, true), 0.5));
		assert!(about(clock.opacity(start + FADE, true), 1.0));
		assert_eq!(clock.opacity(start + lifetime(), true), 1.0);
		assert_eq!(clock.opacity(start + lifetime() * 100, true), 1.0);
	}

	#[test]
	fn a_card_that_stays_needs_frames_only_while_fading_in() {
		let start = Instant::now();
		let clock = shown_at(start);
		assert!(clock.is_running(start + FADE / 2, true));
		assert!(!clock.is_running(start + FADE, true));
		assert!(!clock.is_running(start + HOLD, true));
	}

	#[test]
	fn a_new_track_doesnt_make_a_card_that_stays_blink() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let later = start + lifetime() * 3;
		clock.track_changed(later, true);
		assert_eq!(clock.opacity(later, true), 1.0);
		assert_eq!(clock.opacity(later + lifetime(), true), 1.0);
	}

	#[test]
	fn a_new_track_shows_a_card_that_fades_from_the_start() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let later = start + lifetime() * 3;
		clock.track_changed(later, false);
		assert_eq!(clock.opacity(later, false), 0.0);
		assert!(about(clock.opacity(later + FADE, false), 1.0));
		assert!(about(clock.opacity(later + lifetime(), false), 0.0));
	}

	#[test]
	fn the_mouse_doesnt_disturb_a_card_that_stays() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let moved = start + lifetime() * 2;
		clock.wake(moved, true);
		assert_eq!(clock.opacity(moved, true), 1.0);
		assert!(!clock.is_running(moved, true));
	}

	#[test]
	fn long_lines_slide_once_the_card_has_faded_in_not_from_mouse_moves() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		assert_eq!(clock.slide_started(start), start + FADE);
		let later = start + Duration::from_secs(3);
		clock.wake(later, false);
		clock.wake(later, true);
		assert_eq!(clock.slide_started(later), start + FADE);
	}

	#[test]
	fn a_card_fading_out_keeps_sliding_when_the_mouse_brings_it_back() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let fading_out = start + FADE + HOLD + FADE / 2;
		clock.wake(fading_out, false);
		assert_eq!(clock.slide_started(fading_out), start + FADE);
	}

	#[test]
	fn a_card_that_faded_away_starts_its_lines_over_when_the_mouse_brings_it_back() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let back = start + lifetime() + Duration::from_secs(1);
		clock.wake(back, false);
		assert_eq!(clock.slide_started(back), back + FADE);
	}

	#[test]
	fn long_lines_slide_again_from_the_start_on_a_new_track() {
		let start = Instant::now();
		let next = start + Duration::from_secs(5);
		// A card that fades shows again from the start, so its lines wait for the fade-in.
		let mut clock = shown_at(start);
		clock.track_changed(next, false);
		assert_eq!(clock.slide_started(next), next + FADE);
		// A card that stays is already fully visible: its lines start over straight away.
		let mut clock = shown_at(start);
		clock.track_changed(next, true);
		assert_eq!(clock.slide_started(next), next);
	}

	#[test]
	fn a_new_track_while_a_card_that_stays_fades_in_waits_for_the_fade() {
		let start = Instant::now();
		let mut clock = shown_at(start);
		let early = start + FADE / 2;
		clock.track_changed(early, true);
		assert_eq!(clock.slide_started(early), start + FADE);
	}

	#[test]
	fn a_card_the_mouse_brings_up_first_slides_once_faded_in() {
		let start = Instant::now();
		let mut clock = CardClock::default();
		clock.wake(start, false);
		assert_eq!(clock.slide_started(start), start + FADE);
	}

	#[test]
	fn the_pointer_hides_after_4_2_seconds_and_the_card_starts_fading_at_9() {
		assert_eq!(CURSOR_HIDE_AFTER, Duration::from_millis(4200));
		assert_eq!(HOLD, Duration::from_secs(9));
		let start = Instant::now();
		let mut clock = shown_at(start);
		let moved = start + FADE + HOLD / 2;
		clock.wake(moved, false);
		let nine = moved + Duration::from_secs(9);
		assert_eq!(clock.opacity(moved + CURSOR_HIDE_AFTER, false), 1.0);
		assert!(
			about(clock.opacity(nine, false), 1.0),
			"fade-out starts at 9 s"
		);
		assert!(clock.opacity(nine + FADE / 2, false) < 1.0);
		assert!(about(clock.opacity(nine + FADE, false), 0.0));
	}

	#[test]
	fn the_card_takes_a_quarter_of_a_landscape_screen_and_half_of_a_portrait_one() {
		assert_eq!(card_max_width(1920.0, LayoutClass::Standard), 480.0);
		assert_eq!(card_max_width(3440.0, LayoutClass::Ultrawide), 860.0);
		assert_eq!(card_max_width(1080.0, LayoutClass::Portrait), 540.0);
	}

	#[test]
	fn the_album_line_joins_what_is_known() {
		assert_eq!(
			album_line(Some("Blue"), Some(1971)).as_deref(),
			Some("Blue · 1971")
		);
		assert_eq!(album_line(Some("Blue"), None).as_deref(), Some("Blue"));
		assert_eq!(album_line(None, Some(1971)).as_deref(), Some("1971"));
		assert_eq!(album_line(None, None), None);
	}
}
