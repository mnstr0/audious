//! The Blur Scopes (Blur Scope, Theme Blur Scope and Dynamic Blur Scope), modelled on
//! Audacious's Blur Scope and written from scratch.
//!
//! Audacious keeps a picture of the band. Every 30 ms it blurs the whole picture once (each
//! pixel becomes the average of its four neighbours, with the lowest bits of each colour
//! dropped, which darkens it a little), then draws the newest waveform on top as a sharp line
//! one pixel wide. Old waveforms therefore spread out like smoke and fade away.
//!
//! Blurring pixels would mean drawing on the CPU, which this project avoids, so this version
//! works out what those repeated blurs do to a line and draws the result on the GPU instead:
//!
//! - After `n` blurs a line has spread out like a Gaussian blur `√n` pixels wide. (Measured with
//!   a simulation of Audacious's blur, which updates the picture in place: each blur adds one
//!   pixel² of variance in each direction and doesn't move anything.)
//! - Spreading dims the middle of a line to `1 / √(2πn)` of its colour, and the dropped bits
//!   take about 1.9 (out of 255) off a channel per blur, so even a full-brightness line is gone
//!   after 14 blurs. (In Audacious dim channels run out sooner, which changes the smoke's hue;
//!   here every channel fades like the brightest one, so the smoke keeps the chosen colour, or
//!   shifts into the Dynamic Blur Scope's trail colour, on any background.)
//!
//! Each frame draws the waveforms of the last [`MAX_AGE`] blurs: the newest as sharp quads, each
//! older one as soft GPU shadows (GPUI's `BoxShadow`, a Gaussian blur the GPU does) of that
//! width and brightness. Only the idea comes from Audacious, whose code is under the GPL; none of
//! its code is copied here.

use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Bounds, BoxShadow, ContentMask, Corners, Hsla, Pixels, Window, fill, point, px};

use crate::state::Transport;

/// Samples per waveform (the same as Audacious).
pub const SAMPLES: usize = 512;
/// How often the picture is blurred and a new waveform drawn (Audacious's rate, about 33 times a
/// second). It's the same on every monitor, so the smoke spreads at the same speed everywhere.
const TICK: Duration = Duration::from_millis(30);
/// A redraw this close before a tick is due counts as on time, so a timer that wakes a little
/// early doesn't cost an extra redraw.
const TICK_SLACK: Duration = Duration::from_millis(2);
/// How much each blur darkens the picture (out of 1), from the dropped bits.
const DARKEN: f32 = 1.9 / 255.0;
/// A waveform that has been blurred this many times has faded out completely, so only the
/// waveforms of the last `MAX_AGE` ticks are kept.
const MAX_AGE: usize = 15;
/// Glows fainter than this (one step out of 255) aren't drawn.
const MIN_ALPHA: f32 = 1.0 / 255.0;
/// An older waveform is drawn as one glow per this many times its blur width in columns. The
/// blur hides the detail anyway, and fewer glows are cheaper to draw.
const COLUMNS_PER_SPREAD: f32 = 1.5;

/// Dynamic Blur Scope: how far a fading waveform has shifted into the trail colour (see
/// [`wave_colour`]), as `(how faded, how shifted)` points from 0 to 1. Between two points the
/// shift goes in a straight line. Half faded is 30% shifted, so most of the trail stays close
/// to the wave colour; by 80% faded it is 80% shifted.
const TRAIL_SHIFT: [(f32, f32); 4] = [(0.0, 0.0), (0.5, 0.3), (0.8, 0.8), (1.0, 1.0)];

/// The colours a Blur Scope is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeColours {
	/// The waveform.
	pub wave: Hsla,
	/// The colour older waveforms shift into as they fade; `None` keeps them in `wave`.
	pub trail: Option<Hsla>,
	/// Painted over the band's theme background, fading out with the smoke when playback
	/// stops (see [`BlurScope::fade`]); `None` leaves the theme background showing.
	pub background: Option<Hsla>,
}

/// One waveform's samples, shared (`Arc`) so handing them to the painter copies a pointer.
pub type Wave = Arc<[f32]>;

/// The waveforms of the last few ticks, and when the last tick was.
#[derive(Debug, Default)]
pub struct BlurScope {
	/// The waveform drawn on each of the last ticks, newest first, so a waveform's position is
	/// how many times it has been blurred. `None` is a tick that drew nothing (stopped, or a
	/// tick missed while the app was busy): the older waveforms still got blurred.
	waves: VecDeque<Option<Wave>>,
	/// When the last tick happened. `None` while paused or at rest, so playing again starts at
	/// once instead of catching up on the time in between.
	last_tick: Option<Instant>,
	/// How many ticks ago playback stopped (0 while playing or paused), for [`Self::fade`].
	stopped_ticks: usize,
}

impl BlurScope {
	/// Move the picture on to `now`: blur it once per tick that has passed, drawing a new
	/// waveform (from `take_wave`) while playing. Paused, the picture freezes. Stopped, it keeps
	/// blurring without new waveforms until it has faded away. Returns whether to keep
	/// animating.
	pub fn advance(
		&mut self,
		now: Instant,
		transport: Transport,
		take_wave: impl FnOnce() -> Wave,
	) -> bool {
		match transport {
			Transport::Paused => {
				self.last_tick = None;
				self.stopped_ticks = 0;
				return false;
			}
			Transport::Stopped if self.has_faded() => {
				self.waves.clear();
				self.last_tick = None;
				return false;
			}
			Transport::Stopped | Transport::Playing => {}
		}
		let due = self.ticks_due(now);
		if transport == Transport::Playing {
			self.stopped_ticks = 0;
		} else {
			self.stopped_ticks = (self.stopped_ticks + due).min(MAX_AGE);
		}
		if due > 0 {
			// Ticks missed (the app was busy) still blur the picture, but draw nothing.
			for _ in 1..due.min(MAX_AGE) {
				self.push(None);
			}
			let wave = (transport == Transport::Playing).then(take_wave);
			self.push(wave);
		}
		true
	}

	/// How long until the next tick is due after `now` (zero if one is due already).
	pub fn until_next_tick(&self, now: Instant) -> Duration {
		self.last_tick.map_or(Duration::ZERO, |last| {
			(last + TICK).saturating_duration_since(now)
		})
	}

	/// How visible the background is, from 1 (fully) to 0 (gone): it fades out with the smoke
	/// over the [`MAX_AGE`] ticks after playback stops, and is back at once when music plays.
	/// Before anything has played it is fully visible.
	pub fn fade(&self) -> f32 {
		1.0 - self.stopped_ticks as f32 / MAX_AGE as f32
	}

	/// The waveforms to draw, newest first (see [`paint_blur_scope`]). Copies only the
	/// pointers, not the samples.
	pub fn waves(&self) -> Vec<Option<Wave>> {
		self.waves.iter().cloned().collect()
	}

	/// How many ticks are due at `now`, moving the tick clock on by that many. The first tick
	/// after a rest is due at once. After a long gap the clock restarts from `now` instead of
	/// catching up tick by tick.
	fn ticks_due(&mut self, now: Instant) -> usize {
		let Some(last) = self.last_tick else {
			self.last_tick = Some(now);
			return 1;
		};
		let waited = now.saturating_duration_since(last) + TICK_SLACK;
		let ticks = (waited.as_nanos() / TICK.as_nanos()) as usize;
		self.last_tick = Some(if ticks > MAX_AGE {
			now
		} else {
			// `ticks` is at most `MAX_AGE` here, so it fits in a `u32`.
			last + TICK * ticks as u32
		});
		ticks
	}

	/// Add one tick's waveform (`None` for none), forgetting any that have faded out.
	fn push(&mut self, wave: Option<Wave>) {
		self.waves.push_front(wave);
		self.waves.truncate(MAX_AGE);
	}

	/// True when nothing is left on screen.
	fn has_faded(&self) -> bool {
		self.waves.iter().all(Option::is_none)
	}
}

/// How wide a waveform blurred `age` times has spread: the Gaussian blur's width (its standard
/// deviation), in pixels.
fn spread(age: usize) -> f32 {
	(age as f32).sqrt()
}

/// How bright (0 to 1) to draw a waveform blurred `age` times, before the GPU spreads it
/// [`spread`] wide. Spreading alone dims the middle of the line to `1 / √(2π·age)`; the
/// darkening takes [`DARKEN`] per blur off that, so here it is taken off multiplied by the same
/// `√(2π·age)`. Age 0 is the newest, sharp line, at full brightness.
fn strength(age: usize) -> f32 {
	let n = age as f32;
	(1.0 - DARKEN * n * (TAU * n).sqrt()).max(0.0)
}

/// The colour of a waveform that has faded to `strength` (1 = brand new, 0 = gone). With a trail
/// colour, it shifts from the wave colour to the trail colour as it fades, slowly at first and
/// faster later (see [`trail_shift`]). Without one it stays the wave colour.
fn wave_colour(colours: ScopeColours, strength: f32) -> Hsla {
	match colours.trail {
		Some(trail) => mix(colours.wave, trail, trail_shift(1.0 - strength)),
		None => colours.wave,
	}
}

/// How far (0 to 1) a waveform that is `faded` (0 = brand new, 1 = gone) has shifted into the
/// trail colour: read off the [`TRAIL_SHIFT`] points, in a straight line between the two
/// either side of `faded`.
fn trail_shift(faded: f32) -> f32 {
	let faded = faded.clamp(0.0, 1.0);
	for pair in TRAIL_SHIFT.windows(2) {
		let [(faded0, shift0), (faded1, shift1)] = [pair[0], pair[1]];
		if faded <= faded1 {
			let along = (faded - faded0) / (faded1 - faded0);
			return shift0 + (shift1 - shift0) * along;
		}
	}
	1.0
}

/// The colour `amount` of the way from `from` to `to` (0 gives `from`, 1 gives `to`). The hue
/// turns the shorter way round the colour wheel, so red to green passes through orange and
/// yellow, staying vivid, rather than through a muddy brown as mixing red and green paint would.
fn mix(from: Hsla, to: Hsla, amount: f32) -> Hsla {
	let amount = amount.clamp(0.0, 1.0);
	let between = |a: f32, b: f32| a + (b - a) * amount;
	// How far to turn the hue: wrapped into -½..½ of a turn, so it takes the shorter way.
	let turn = (to.h - from.h + 0.5).rem_euclid(1.0) - 0.5;
	Hsla {
		h: (from.h + turn * amount).rem_euclid(1.0),
		s: between(from.s, to.s),
		l: between(from.l, to.l),
		a: between(from.a, to.a),
	}
}

/// The colour to paint a waveform blurred `age` times in, its opacity carrying its brightness
/// (over black that gives exactly that brightness; over another background it fades the
/// waveform into it). `None` once it's too faint to see.
fn age_colour(colours: ScopeColours, age: usize) -> Option<Hsla> {
	let strength = strength(age);
	let colour = wave_colour(colours, strength);
	let colour = colour.opacity(strength);
	(colour.a >= MIN_ALPHA).then_some(colour)
}

/// One pixel column of a waveform: the rows from `top` up to (not including) `bottom`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Run {
	x: f32,
	top: f32,
	bottom: f32,
}

/// The waveform `samples` in a band `width` × `height` pixels, one run per pixel column. As in
/// Audacious, each column reaches from the previous column's row to its own, so the line has no
/// gaps, and a sample of 0 sits in the middle row while ±1 reaches the edges.
fn wave_runs(samples: &[f32], width: usize, height: usize) -> Vec<Run> {
	if samples.is_empty() || width == 0 || height == 0 {
		return Vec::new();
	}
	let half = height as f32 / 2.0;
	let row = |x: usize| {
		let sample = samples[x * samples.len() / width].clamp(-1.0, 1.0);
		// Screen rows grow downwards, so positive samples go up. (`as usize` turns a negative
		// number into 0.)
		((half - sample * half) as usize).min(height - 1)
	};
	let mut previous = row(0);
	(0..width)
		.map(|x| {
			let y = row(x);
			let run = Run {
				x: x as f32,
				top: previous.min(y) as f32,
				bottom: (previous.max(y) + 1) as f32,
			};
			previous = y;
			run
		})
		.collect()
}

/// A few neighbouring runs drawn as one rectangle. `fill` is how much of the rectangle the runs
/// really covered (0 to 1), used as its opacity, so the glow is as bright overall as the runs
/// would have been.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Segment {
	left: f32,
	right: f32,
	top: f32,
	bottom: f32,
	fill: f32,
}

/// `runs` grouped `per_segment` at a time into rectangles.
fn segments(runs: &[Run], per_segment: usize) -> Vec<Segment> {
	runs.chunks(per_segment.max(1))
		.map(|group| {
			let top = group.iter().map(|run| run.top).fold(f32::MAX, f32::min);
			let bottom = group.iter().map(|run| run.bottom).fold(0.0, f32::max);
			let left = group[0].x;
			let right = group[group.len() - 1].x + 1.0;
			let lit: f32 = group.iter().map(|run| run.bottom - run.top).sum();
			Segment {
				left,
				right,
				top,
				bottom,
				fill: lit / ((right - left) * (bottom - top)),
			}
		})
		.collect()
}

/// How many columns go into each glow for a waveform blurred `age` times (see
/// [`COLUMNS_PER_SPREAD`]).
fn columns_per_glow(age: usize) -> usize {
	((COLUMNS_PER_SPREAD * spread(age)).round() as usize).max(1)
}

/// Paint `waves` (newest first, as [`BlurScope::waves`] gives them) into `bounds` in
/// `colours`, over whatever background is already there. The oldest are painted first, so the newest, sharp line ends up on
/// top. Glows are kept inside the band.
pub fn paint_blur_scope(
	bounds: Bounds<Pixels>,
	waves: &[Option<Wave>],
	colours: ScopeColours,
	window: &mut Window,
) {
	// Whole pixel columns and rows, as in Audacious. (`as usize` turns a negative size into 0.)
	let width = f32::from(bounds.size.width) as usize;
	let height = f32::from(bounds.size.height) as usize;
	let rect = |left: f32, top: f32, right: f32, bottom: f32| {
		Bounds::from_corners(
			point(bounds.origin.x + px(left), bounds.origin.y + px(top)),
			point(bounds.origin.x + px(right), bounds.origin.y + px(bottom)),
		)
	};
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		for (age, wave) in waves.iter().enumerate().rev() {
			let Some(wave) = wave else {
				continue; // a tick that drew nothing
			};
			let Some(colour) = age_colour(colours, age) else {
				continue; // faded out
			};
			let runs = wave_runs(wave, width, height);
			if age == 0 {
				for run in runs {
					window.paint_quad(fill(rect(run.x, run.top, run.x + 1.0, run.bottom), colour));
				}
				continue;
			}
			let blur = px(spread(age));
			for segment in segments(&runs, columns_per_glow(age)) {
				let glow = BoxShadow {
					color: colour.opacity(segment.fill),
					offset: point(px(0.0), px(0.0)),
					blur_radius: blur,
					spread_radius: px(0.0),
				};
				let area = rect(segment.left, segment.top, segment.right, segment.bottom);
				window.paint_shadows(area, Corners::all(px(0.0)), &[glow]);
			}
		}
	});
}

#[cfg(test)]
mod tests {
	use super::*;

	fn wave(level: f32) -> Wave {
		vec![level; SAMPLES].into()
	}

	fn ms(n: u64) -> Duration {
		Duration::from_millis(n)
	}

	fn red() -> Hsla {
		gpui::hsla(0.0, 0.9, 0.5, 1.0)
	}

	fn colours(trail: Option<Hsla>) -> ScopeColours {
		ScopeColours {
			wave: red(),
			trail,
			background: None,
		}
	}

	#[test]
	fn the_newest_line_is_the_wave_colour_at_full_brightness() {
		assert_eq!(strength(0), 1.0);
		assert_eq!(age_colour(colours(None), 0), Some(red()));
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		assert_eq!(age_colour(colours(Some(green)), 0), Some(red()));
	}

	#[test]
	fn the_blur_widens_like_audacious_in_place_blur() {
		// One pixel² of variance per blur: the width is the square root of the blurs.
		assert_eq!(spread(1), 1.0);
		assert_eq!(spread(4), 2.0);
		assert_eq!(spread(9), 3.0);
	}

	#[test]
	fn older_waveforms_are_fainter() {
		for age in 1..=MAX_AGE {
			assert!(strength(age) < strength(age - 1), "age {age}");
		}
	}

	#[test]
	fn a_waveform_fades_out_exactly_at_max_age() {
		// Measured in a simulation of Audacious's blur: a line at 255 lasts 13 to 14 blurs.
		assert!(strength(MAX_AGE - 1) >= MIN_ALPHA);
		assert!(strength(MAX_AGE) < MIN_ALPHA);
		assert_eq!(age_colour(colours(None), MAX_AGE), None);
	}

	#[test]
	fn without_a_trail_colour_the_smoke_keeps_the_wave_colour() {
		for age in 1..MAX_AGE {
			let colour = age_colour(colours(None), age).expect("still visible");
			assert_eq!((colour.h, colour.s, colour.l), (red().h, red().s, red().l));
			assert!((colour.a - strength(age)).abs() < 1e-6, "age {age}");
		}
	}

	#[test]
	fn with_a_trail_colour_the_smoke_shifts_into_it_as_it_fades() {
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		let young = age_colour(colours(Some(green)), 1).expect("visible");
		let old = age_colour(colours(Some(green)), MAX_AGE - 1).expect("visible");
		// Red is hue 0 and green 0.4: older smoke has turned further towards green.
		assert!(young.h < 0.1, "still close to red, got {young:?}");
		assert!(old.h > young.h && old.h > 0.3, "nearly green, got {old:?}");
	}

	#[test]
	fn a_new_waveform_is_the_wave_colour_and_an_old_one_the_trail_colour() {
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		let colours = colours(Some(green));
		assert_eq!(wave_colour(colours, 1.0), colours.wave);
		let old = wave_colour(colours, 0.0);
		let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
		assert!(
			close(old.h, green.h) && close(old.s, green.s) && close(old.l, green.l),
			"green, got {old:?}"
		);
	}

	#[test]
	fn a_half_faded_waveform_stays_close_to_the_wave_colour() {
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		// Half faded is only 30% of the way from red to green.
		let half = wave_colour(colours(Some(green)), 0.5);
		assert!((half.h - 0.12).abs() < 1e-5, "orange, got {half:?}");
		assert!((half.s - 0.87).abs() < 1e-5, "got {half:?}");
	}

	#[test]
	fn the_trail_shift_follows_its_points() {
		let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
		assert!(close(trail_shift(0.0), 0.0));
		assert!(
			close(trail_shift(0.25), 0.15),
			"half way to the first point"
		);
		assert!(close(trail_shift(0.5), 0.3));
		assert!(close(trail_shift(0.8), 0.8));
		assert!(close(trail_shift(1.0), 1.0));
	}

	#[test]
	fn the_trail_shift_never_goes_backwards() {
		let shifts: Vec<f32> = (0..=100).map(|k| trail_shift(k as f32 / 100.0)).collect();
		assert!(
			shifts.windows(2).all(|pair| pair[1] >= pair[0]),
			"got {shifts:?}"
		);
	}

	#[test]
	fn mixing_turns_the_hue_the_short_way_round() {
		// From magenta-red (0.9) to orange (0.1): through red (0.0), not through green.
		let from = gpui::hsla(0.9, 1.0, 0.5, 1.0);
		let to = gpui::hsla(0.1, 1.0, 0.5, 1.0);
		let middle = mix(from, to, 0.5);
		assert!(
			middle.h < 1e-5 || middle.h > 1.0 - 1e-5,
			"red, got {middle:?}"
		);
		assert!((mix(from, to, 0.25).h - 0.95).abs() < 1e-5);
		assert!((mix(to, from, 0.25).h - 0.05).abs() < 1e-5);
	}

	#[test]
	fn the_background_fades_with_the_smoke_after_a_stop_and_returns_on_play() {
		let mut scope = BlurScope::default();
		assert_eq!(scope.fade(), 1.0, "fully there before anything played");
		let start = Instant::now();
		scope.advance(start, Transport::Playing, || wave(0.0));
		assert_eq!(scope.fade(), 1.0);
		let mut now = start + TICK;
		scope.advance(now, Transport::Stopped, || wave(0.0));
		let after_one = scope.fade();
		assert!(after_one < 1.0 && after_one > 0.9, "got {after_one}");
		while scope.advance(now, Transport::Stopped, || wave(0.0)) {
			now += TICK;
		}
		assert_eq!(scope.fade(), 0.0, "gone once the smoke has");
		scope.advance(now, Transport::Playing, || wave(0.0));
		assert_eq!(scope.fade(), 1.0, "back at once");
	}

	#[test]
	fn silence_is_a_one_pixel_line_across_the_middle() {
		let runs = wave_runs(&wave(0.0), 100, 40);
		assert_eq!(runs.len(), 100);
		assert!(runs.iter().all(|run| run.top == 20.0 && run.bottom == 21.0));
		assert_eq!(runs[0].x, 0.0);
		assert_eq!(runs[99].x, 99.0);
	}

	#[test]
	fn full_scale_reaches_the_edges_but_stays_inside() {
		let top = wave_runs(&wave(1.0), 10, 40);
		assert!(top.iter().all(|run| run.top == 0.0));
		let bottom = wave_runs(&wave(-1.0), 10, 40);
		assert!(bottom.iter().all(|run| run.bottom == 40.0));
	}

	#[test]
	fn a_jump_is_joined_by_a_run_from_the_last_row() {
		let mut samples = vec![0.0; SAMPLES];
		samples[SAMPLES / 2..].fill(1.0);
		let runs = wave_runs(&samples, 10, 40);
		// Column 5 is the first loud one: it reaches from the middle row up to the top.
		assert_eq!((runs[5].top, runs[5].bottom), (0.0, 21.0));
		assert_eq!((runs[6].top, runs[6].bottom), (0.0, 1.0));
	}

	#[test]
	fn an_empty_band_has_no_runs() {
		assert!(wave_runs(&wave(0.0), 0, 40).is_empty());
		assert!(wave_runs(&wave(0.0), 40, 0).is_empty());
		assert!(wave_runs(&[], 40, 40).is_empty());
	}

	#[test]
	fn segments_keep_the_lit_area_and_cover_every_column() {
		let mut samples = vec![0.0; SAMPLES];
		samples[SAMPLES / 2..].fill(0.5);
		let runs = wave_runs(&samples, 50, 40);
		let lit: f32 = runs.iter().map(|run| run.bottom - run.top).sum();
		let groups = segments(&runs, 3);
		let drawn: f32 = groups
			.iter()
			.map(|s| s.fill * (s.right - s.left) * (s.bottom - s.top))
			.sum();
		assert!((drawn - lit).abs() < 1e-3);
		assert_eq!(groups[0].left, 0.0);
		assert_eq!(groups.last().map(|s| s.right), Some(50.0));
		assert!(groups.windows(2).all(|pair| pair[0].right == pair[1].left));
		assert!(groups.iter().all(|s| s.fill > 0.0 && s.fill <= 1.0));
	}

	#[test]
	fn glows_get_wider_as_the_blur_spreads() {
		assert_eq!(columns_per_glow(1), 2);
		assert!(columns_per_glow(MAX_AGE - 1) > columns_per_glow(4));
	}

	#[test]
	fn playing_draws_one_waveform_per_tick() {
		let mut scope = BlurScope::default();
		let start = Instant::now();
		assert!(scope.advance(start, Transport::Playing, || wave(0.1)));
		assert_eq!(scope.waves().len(), 1);
		// A redraw before the next tick changes nothing.
		scope.advance(start + ms(10), Transport::Playing, || wave(0.2));
		assert_eq!(scope.waves().len(), 1);
		scope.advance(start + ms(30), Transport::Playing, || wave(0.3));
		let waves = scope.waves();
		assert_eq!(waves.len(), 2);
		assert_eq!(waves[0].as_ref().map(|w| w[0]), Some(0.3));
	}

	#[test]
	fn ticks_stay_on_their_30_ms_beat() {
		let mut scope = BlurScope::default();
		let start = Instant::now();
		scope.advance(start, Transport::Playing, || wave(0.0));
		// A redraw 5 ms late still leaves the next tick due at 60 ms, not 65.
		scope.advance(start + ms(35), Transport::Playing, || wave(0.0));
		assert_eq!(scope.until_next_tick(start + ms(35)), ms(25));
	}

	#[test]
	fn missed_ticks_blur_the_picture_without_drawing() {
		let mut scope = BlurScope::default();
		let start = Instant::now();
		scope.advance(start, Transport::Playing, || wave(0.0));
		scope.advance(start + ms(90), Transport::Playing, || wave(0.5));
		let waves = scope.waves();
		// Three ticks: two missed, then the new waveform. The first one is now three blurs old.
		assert_eq!(waves.len(), 4);
		assert!(waves[0].is_some() && waves[1].is_none() && waves[2].is_none());
		assert!(waves[3].is_some());
	}

	#[test]
	fn pausing_freezes_the_picture() {
		let mut scope = BlurScope::default();
		let start = Instant::now();
		scope.advance(start, Transport::Playing, || wave(0.0));
		assert!(!scope.advance(start + ms(300), Transport::Paused, || wave(0.5)));
		assert_eq!(scope.waves().len(), 1);
		// Playing again starts at once, without catching up on the pause.
		scope.advance(start + ms(5000), Transport::Playing, || wave(0.5));
		assert_eq!(scope.waves().len(), 2);
	}

	#[test]
	fn stopping_lets_the_smoke_fade_then_rests() {
		let mut scope = BlurScope::default();
		let start = Instant::now();
		scope.advance(start, Transport::Playing, || wave(0.0));
		// Stop just as the next tick is due, so each call below is one tick.
		let mut now = start + TICK;
		let mut ticks = 0;
		while scope.advance(now, Transport::Stopped, || {
			panic!("no new waveform when stopped")
		}) {
			now += TICK;
			ticks += 1;
			assert!(ticks < 100, "never came to rest");
		}
		assert!(scope.waves().is_empty());
		// It rests only after the waveform has been blurred MAX_AGE times (the last of those
		// ticks draws the empty picture).
		assert_eq!(ticks, MAX_AGE);
	}

	#[test]
	fn nothing_animates_before_anything_has_played() {
		let mut scope = BlurScope::default();
		assert!(!scope.advance(Instant::now(), Transport::Stopped, || wave(0.0)));
	}

	#[test]
	fn a_long_gap_clears_old_waveforms_and_restarts_the_clock() {
		let mut scope = BlurScope::default();
		let start = Instant::now();
		scope.advance(start, Transport::Playing, || wave(0.0));
		let later = start + Duration::from_secs(10);
		scope.advance(later, Transport::Playing, || wave(0.5));
		let waves = scope.waves();
		assert_eq!(waves.len(), MAX_AGE);
		assert_eq!(waves.iter().filter(|w| w.is_some()).count(), 1);
		assert_eq!(scope.until_next_tick(later), TICK);
	}
}
