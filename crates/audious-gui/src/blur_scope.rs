//! The Blur Scopes (Blur Scope, Theme Blur Scope and Dynamic Blur Scope), modelled on
//! Audacious's Blur Scope and written from scratch.
//!
//! Audacious keeps a picture of the band. Every 30 ms it blurs the whole picture once (each
//! pixel becomes the average of its four neighbours, with the lowest bits of each color
//! dropped, which darkens it a little), then draws the newest waveform on top as a sharp line
//! one pixel wide. Old waveforms therefore spread out like smoke and fade away.
//!
//! Blurring pixels would mean drawing on the CPU, which this project avoids. So this version
//! draws each of the last [`MAX_AGE`] waveforms as soft GPU shadows (GPUI's `BoxShadow`, a
//! Gaussian blur the GPU does), as wide and as faint as Audacious's blurs would have made it:
//!
//! - **How wide** follows from the number of blurs (see [`spread`]).
//! - **How faint** depends on the smoke around it. Audacious takes a fixed amount of light off
//!   every pixel per blur. That is most of what a thin wisp has, but little of thick smoke, so
//!   wisps are gone in half a second while thick smoke hangs about. [`Smoke`] therefore keeps a
//!   coarse grid of how thick the smoke is, and a *fade clock* in each of its cells that runs
//!   faster where the smoke is thin. How far a clock has moved since a waveform was drawn tells
//!   how much of the waveform is left there. The grid holds a few numbers per area to work with;
//!   it is never drawn itself.
//!
//! The numbers below were tuned by drawing real songs with GPUI's renderer and comparing the
//! pictures with a simulation of Audacious's blur, for small and large bands. In Audacious dim
//! channels run out sooner, which changes the smoke's hue; here every channel fades alike, so
//! the smoke keeps the chosen color, or shifts into the Dynamic Blur Scope's trail color.
//!
//! Only the idea comes from Audacious, whose code is under the GPL; none of its code is copied
//! here.

use std::collections::VecDeque;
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
/// How much taller than full scale waveforms are drawn. As in Audacious, a sample of ±0.5
/// already reaches the band's edges (music rarely gets near ±1), and louder ones stop there.
const HEIGHT_GAIN: f32 = 2.0;
/// How many ticks a waveform is kept. By then it has almost always faded away.
const MAX_AGE: usize = 64;
/// Over its last this many ticks a waveform also fades evenly to nothing, so one in thick smoke
/// doesn't vanish suddenly at [`MAX_AGE`].
const FADE_OUT_TICKS: f32 = 8.0;
/// How much each blur widens a waveform: this many pixels² of variance (see [`spread`]).
const SPREAD_PER_BLUR: f32 = 0.65;
/// Glows whose brightest point is fainter than this (one step out of 255) aren't drawn.
const MIN_BRIGHTNESS: f32 = 1.0 / 255.0;
/// An older waveform is drawn as one glow per this many times its blur width in columns. The
/// blur hides the detail anyway, and fewer glows are cheaper to draw.
const COLUMNS_PER_SPREAD: f32 = 2.0;
/// Glows about this many pixels tall or more are cut into pieces, as the smoke around their ends
/// can fade at different speeds.
const PIECE_HEIGHT: f32 = 96.0;

/// The width and height of one cell of the [`Smoke`] grid, in pixels.
const CELL: usize = 8;
/// How much light each blur takes off the smoke, out of 1.
const LIGHT_LOST: f32 = 3.0 / 255.0;
/// Smoke thinner than this fades no faster: a cell with only a thin line in it is mostly empty,
/// but the line itself is brighter than the cell's average.
const THINNEST: f32 = 0.1;
/// How much smoke one blur moves between two neighbouring cells, out of the difference between
/// them.
const FLOW: f32 = 0.5 / (CELL * CELL) as f32;
/// Fade clocks count in steps of one over this, as whole numbers.
const CLOCK_STEPS: f32 = 4096.0;

/// Dynamic Blur Scope: how far a fading waveform has shifted into the trail color (see
/// [`wave_color`]), as `(how faded, how shifted)` points from 0 to 1. Between two points the
/// shift goes in a straight line. Half faded is 30% shifted, so most of the trail stays close
/// to the wave color; by 80% faded it is 80% shifted.
const TRAIL_SHIFT: [(f32, f32); 4] = [(0.0, 0.0), (0.5, 0.3), (0.8, 0.8), (1.0, 1.0)];

/// The colors a Blur Scope is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeColors {
	/// The waveform.
	pub wave: Hsla,
	/// The color older waveforms shift into as they fade; `None` keeps them in `wave`.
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
	/// How many ticks there have been in all, so [`Smoke`] can tell how many are new to it.
	ticks: u64,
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

	/// How many ticks there have been so far.
	pub fn ticks(&self) -> u64 {
		self.ticks
	}

	/// The waveforms to draw, newest first (see [`Smoke::catch_up`]). Copies only the pointers,
	/// not the samples.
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
		self.ticks += 1;
	}

	/// True when nothing is left on screen.
	fn has_faded(&self) -> bool {
		self.waves.iter().all(Option::is_none)
	}
}

/// One drawn waveform, as the smoke remembers it.
#[derive(Debug, Default)]
struct Line {
	/// Its pixel columns. Empty for a tick that drew nothing.
	runs: Vec<Run>,
	/// What every cell's fade clock showed when it was drawn.
	drawn_at: Vec<u16>,
}

/// The smoke in a band of a certain size: its waveforms, and how fast each area fades. Kept from
/// frame to frame, so each tick only adds what is new.
#[derive(Debug, Default)]
pub struct Smoke {
	/// The band's size in whole pixels.
	width: usize,
	height: usize,
	/// How many grid cells fit across the band.
	columns: usize,
	/// How bright the smoke in each cell is on average, from 0 to 1, row by row.
	thickness: Vec<f32>,
	/// Each cell's fade clock, in [`CLOCK_STEPS`]. Only the time between two readings matters,
	/// so it may wrap round to 0 (that takes far longer than [`MAX_AGE`] ticks).
	clocks: Vec<u16>,
	/// The waveforms of the last ticks, newest first.
	lines: VecDeque<Line>,
	/// The [`BlurScope::ticks`] this has caught up with.
	ticks: u64,
}

impl Smoke {
	/// Take in the ticks since last time: `waves` (newest first) and `ticks` come from the
	/// [`BlurScope`]. If the band's size has changed, the smoke is worked out again from all the
	/// waveforms.
	pub fn catch_up(&mut self, waves: &[Option<Wave>], ticks: u64, width: usize, height: usize) {
		let mut new_ticks = ticks.saturating_sub(self.ticks);
		if (self.width, self.height) != (width, height) || new_ticks >= waves.len() as u64 {
			let columns = width.div_ceil(CELL);
			let cells = columns * height.div_ceil(CELL);
			*self = Self {
				width,
				height,
				columns,
				thickness: vec![0.0; cells],
				clocks: vec![0; cells],
				lines: VecDeque::new(),
				ticks,
			};
			new_ticks = waves.len() as u64;
		}
		self.ticks = ticks;
		for wave in waves[..new_ticks as usize].iter().rev() {
			self.blur();
			let runs = match wave {
				Some(wave) => wave_runs(wave, width, height),
				None => Vec::new(),
			};
			self.draw(runs);
		}
	}

	/// One tick's blur: smoke flows a little between neighbouring cells and out over the band's
	/// edges, loses light, and every fade clock moves on by the share of its light it lost.
	fn blur(&mut self) {
		let columns = self.columns;
		let before = self.thickness.clone();
		for (i, thickness) in self.thickness.iter_mut().enumerate() {
			let column = i % columns;
			// Outside the band there is no smoke.
			let left = if column > 0 { before[i - 1] } else { 0.0 };
			let right = if column + 1 < columns {
				before[i + 1]
			} else {
				0.0
			};
			let above = if i >= columns {
				before[i - columns]
			} else {
				0.0
			};
			let below = before.get(i + columns).copied().unwrap_or(0.0);
			let mixed = before[i] + FLOW * (left + right + above + below - 4.0 * before[i]);
			let lost = LIGHT_LOST / mixed.max(THINNEST);
			*thickness = mixed * (1.0 - lost);
			// Losing a share `lost` takes the clock on by `-ln(1 - lost)`, which is very nearly
			// this for small shares and much quicker to work out.
			let moved = lost + lost * lost / 2.0;
			self.clocks[i] = self.clocks[i].wrapping_add((moved * CLOCK_STEPS).round() as u16);
		}
	}

	/// Draw a new waveform on top of the smoke.
	fn draw(&mut self, runs: Vec<Run>) {
		for run in &runs {
			let column = run.x as usize / CELL;
			let (top, bottom) = (run.top as usize, run.bottom as usize);
			for row in top / CELL..bottom.div_ceil(CELL) {
				let covered = bottom.min((row + 1) * CELL) - top.max(row * CELL);
				let share = covered as f32 / (CELL * CELL) as f32;
				let thickness = &mut self.thickness[row * self.columns + column];
				*thickness += share * (1.0 - *thickness);
			}
		}
		// The line about to be dropped lends its list of clocks, which saves making a new one.
		let oldest = if self.lines.len() >= MAX_AGE {
			self.lines.pop_back()
		} else {
			None
		};
		let mut drawn_at = oldest.unwrap_or_default().drawn_at;
		drawn_at.clone_from(&self.clocks);
		self.lines.push_front(Line { runs, drawn_at });
	}

	/// How much (0 to 1) is left of `line` around the pixel `(x, y)`.
	fn left_of(&self, line: &Line, x: f32, y: f32) -> f32 {
		let cell = y as usize / CELL * self.columns + x as usize / CELL;
		let moved = self.clocks[cell].wrapping_sub(line.drawn_at[cell]);
		(-f32::from(moved) / CLOCK_STEPS).exp()
	}

	/// The soft glows that make up the smoke, oldest first. The newest waveform isn't among
	/// them: it is still a sharp line.
	fn glows(&self) -> Vec<Glow> {
		let mut glows = Vec::new();
		for (age, line) in self.lines.iter().enumerate().skip(1).rev() {
			let blur = spread(age);
			let fade_out = ((MAX_AGE - age) as f32 / FADE_OUT_TICKS).min(1.0);
			for segment in line.runs.chunks(columns_per_glow(age)).map(Segment::around) {
				let height = segment.bottom - segment.top;
				let pieces = (height / PIECE_HEIGHT).round().max(1.0);
				for piece in 0..pieces as usize {
					let cut = |n: usize| (segment.top + height * n as f32 / pieces).round();
					let (top, bottom) = (cut(piece), cut(piece + 1));
					let (x, y) = ((segment.left + segment.right) / 2.0, (top + bottom) / 2.0);
					let left = fade_out * self.left_of(line, x, y);
					let strength = left * segment.fill * wall_loss(y, self.height as f32, blur);
					let glow = Glow {
						left: segment.left,
						right: segment.right,
						top,
						bottom,
						blur,
						strength,
						faded: 1.0 - left,
					};
					if glow.brightness() >= MIN_BRIGHTNESS {
						glows.push(glow);
					}
				}
			}
		}
		glows
	}
}

/// One soft glow of the smoke: a rectangle, blurred.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Glow {
	left: f32,
	right: f32,
	top: f32,
	bottom: f32,
	/// The Gaussian blur's width (its standard deviation), in pixels.
	blur: f32,
	/// Its opacity before blurring, from 0 to 1.
	strength: f32,
	/// How far its waveform has faded here, from 0 (new) to 1 (gone), for its color.
	faded: f32,
}

impl Glow {
	/// Roughly how bright its middle is: a rectangle much narrower than its blur is spread thin.
	fn brightness(&self) -> f32 {
		let narrowest = (self.right - self.left).min(self.bottom - self.top);
		self.strength * (0.4 * narrowest / self.blur).min(1.0)
	}
}

/// How wide a waveform blurred `age` times has spread: the Gaussian blur's width (its standard
/// deviation), in pixels.
fn spread(age: usize) -> f32 {
	(SPREAD_PER_BLUR * age as f32).sqrt()
}

/// What is left (0 to 1) of a glow at height `y` in a band `height` pixels tall, `blur` pixels
/// wide. Audacious's smoke is lost when it reaches the band's edge, so near the edges it thins
/// out sooner; without this, loud music leaves bright bars along them.
fn wall_loss(y: f32, height: f32, blur: f32) -> f32 {
	let to_edge = y.min(height - y) + 0.5;
	(1.6 * to_edge / blur).min(1.0)
}

/// The color of a waveform that has faded to `strength` (1 = brand new, 0 = gone). With a trail
/// color, it shifts from the wave color to the trail color as it fades, slowly at first and
/// faster later (see [`trail_shift`]). Without one it stays the wave color.
fn wave_color(colors: ScopeColors, strength: f32) -> Hsla {
	match colors.trail {
		Some(trail) => mix(colors.wave, trail, trail_shift(1.0 - strength)),
		None => colors.wave,
	}
}

/// How far (0 to 1) a waveform that is `faded` (0 = brand new, 1 = gone) has shifted into the
/// trail color: read off the [`TRAIL_SHIFT`] points, in a straight line between the two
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

/// The color `amount` of the way from `from` to `to` (0 gives `from`, 1 gives `to`). The hue
/// turns the shorter way round the color wheel, so red to green passes through orange and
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

/// One pixel column of a waveform: the rows from `top` up to (not including) `bottom`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Run {
	x: f32,
	top: f32,
	bottom: f32,
}

/// The waveform `samples` in a band `width` × `height` pixels, one run per pixel column. Each
/// column reaches from the previous column's row to its own, so the line has no gaps. A sample
/// of 0 sits in the middle row while ±0.5 reaches the edges (see [`HEIGHT_GAIN`]). In a band
/// wider than the number of samples, the columns between two samples slope from one to the
/// other; Audacious draws steps there.
fn wave_runs(samples: &[f32], width: usize, height: usize) -> Vec<Run> {
	let Some(&last) = samples.last() else {
		return Vec::new();
	};
	if width == 0 || height == 0 {
		return Vec::new();
	}
	let half = height as f32 / 2.0;
	let samples_per_column = (samples.len() - 1) as f32 / (width - 1).max(1) as f32;
	let row = |x: usize| {
		let position = x as f32 * samples_per_column;
		let sample = samples.get(position as usize).copied().unwrap_or(last);
		let next = samples.get(position as usize + 1).copied().unwrap_or(last);
		let sample = sample + (next - sample) * position.fract();
		let level = (sample * HEIGHT_GAIN).clamp(-1.0, 1.0);
		// Screen rows grow downwards, so positive samples go up. (`as usize` turns a negative
		// number into 0.)
		((half - level * half) as usize).min(height - 1)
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

impl Segment {
	/// The rectangle around `runs` (at least one).
	fn around(runs: &[Run]) -> Self {
		let top = runs.iter().map(|run| run.top).fold(f32::MAX, f32::min);
		let bottom = runs.iter().map(|run| run.bottom).fold(0.0, f32::max);
		let left = runs[0].x;
		let right = left + runs.len() as f32;
		let lit: f32 = runs.iter().map(|run| run.bottom - run.top).sum();
		Self {
			left,
			right,
			top,
			bottom,
			fill: lit / ((right - left) * (bottom - top)),
		}
	}
}

/// How many columns go into each glow for a waveform blurred `age` times (see
/// [`COLUMNS_PER_SPREAD`]).
fn columns_per_glow(age: usize) -> usize {
	((COLUMNS_PER_SPREAD * spread(age)).round() as usize).max(1)
}

/// Paint the waveforms of `scope_waves` (newest first, as [`BlurScope::waves`] gives them, with
/// [`BlurScope::ticks`]) into `bounds` in `colors`, over whatever background is already there.
/// The oldest are painted first, so the newest, sharp line ends up on top. Glows are kept inside
/// the band. `smoke` remembers what it can from one frame to the next.
pub fn paint_blur_scope(
	bounds: Bounds<Pixels>,
	scope_waves: &[Option<Wave>],
	ticks: u64,
	smoke: &mut Smoke,
	colors: ScopeColors,
	window: &mut Window,
) {
	// Whole pixel columns and rows, as in Audacious. (`as usize` turns a negative size into 0.)
	let width = f32::from(bounds.size.width) as usize;
	let height = f32::from(bounds.size.height) as usize;
	smoke.catch_up(scope_waves, ticks, width, height);
	let rect = |left: f32, top: f32, right: f32, bottom: f32| {
		Bounds::from_corners(
			point(bounds.origin.x + px(left), bounds.origin.y + px(top)),
			point(bounds.origin.x + px(right), bounds.origin.y + px(bottom)),
		)
	};
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		for glow in smoke.glows() {
			let shadow = BoxShadow {
				color: wave_color(colors, 1.0 - glow.faded).opacity(glow.strength),
				offset: point(px(0.0), px(0.0)),
				blur_radius: px(glow.blur),
				spread_radius: px(0.0),
				inset: false,
			};
			let area = rect(glow.left, glow.top, glow.right, glow.bottom);
			window.paint_drop_shadows(area, Corners::all(px(0.0)), &[shadow]);
		}
		for run in smoke.lines.front().map_or(&[][..], |line| &line.runs) {
			let area = rect(run.x, run.top, run.x + 1.0, run.bottom);
			window.paint_quad(fill(area, colors.wave));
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

	fn colors(trail: Option<Hsla>) -> ScopeColors {
		ScopeColors {
			wave: red(),
			trail,
			background: None,
		}
	}

	/// The smoke after drawing `waves` (oldest first), one per tick, in a 200 × 80 band.
	fn smoke_of(waves: impl IntoIterator<Item = Option<Wave>>) -> Smoke {
		let mut waves: Vec<_> = waves.into_iter().collect();
		waves.reverse();
		let mut smoke = Smoke::default();
		smoke.catch_up(&waves, waves.len() as u64, 200, 80);
		smoke
	}

	/// A waveform that fills the band with quick swings: thick smoke.
	fn busy() -> Wave {
		let swing = |i: usize| if (i / 4).is_multiple_of(2) { 0.4 } else { -0.4 };
		(0..SAMPLES).map(swing).collect()
	}

	#[test]
	fn the_blur_widens_with_the_square_root_of_the_blurs() {
		assert_eq!(spread(4), 2.0 * spread(1));
		assert_eq!(spread(9), 3.0 * spread(1));
	}

	#[test]
	fn the_newest_line_is_sharp_and_older_ones_glow() {
		assert!(smoke_of([Some(wave(0.0))]).glows().is_empty());
		let glows = smoke_of([Some(wave(0.0)), Some(wave(0.0))]).glows();
		assert!(!glows.is_empty());
		assert!(glows.iter().all(|glow| glow.blur == spread(1)));
	}

	#[test]
	fn older_waveforms_are_fainter() {
		let mut smoke = smoke_of([Some(wave(0.0))]);
		let mut before = 1.0;
		for _ in 0..30 {
			smoke.blur();
			let left = smoke.left_of(&smoke.lines[0], 100.0, 40.0);
			assert!(left < before, "{left} after {before}");
			before = left;
		}
	}

	#[test]
	fn thin_smoke_fades_faster_than_thick_smoke() {
		// The same line, drawn into an empty band and into one full of smoke.
		let left_after_ten = |mut smoke: Smoke| {
			smoke.draw(wave_runs(&wave(0.0), 200, 80));
			for _ in 0..10 {
				smoke.blur();
			}
			smoke.left_of(&smoke.lines[0], 100.0, 40.0)
		};
		let thin = left_after_ten(smoke_of([None]));
		let thick = left_after_ten(smoke_of(vec![Some(busy()); 30]));
		assert!(thin < 0.4, "got {thin}");
		assert!(thick > 0.6, "got {thick}");
	}

	#[test]
	fn a_lone_line_fades_away_without_reaching_max_age() {
		let mut waves = vec![Some(wave(0.0))];
		waves.resize(MAX_AGE - 10, None);
		assert!(smoke_of(waves).glows().is_empty());
	}

	#[test]
	fn catching_up_tick_by_tick_or_all_at_once_gives_the_same_smoke() {
		let mut scope = BlurScope::default();
		let mut stepped = Smoke::default();
		for i in 0..MAX_AGE + 20 {
			scope.push((i % 7 != 0).then(|| wave((i as f32 * 0.7).sin() * 0.5)));
			stepped.catch_up(&scope.waves(), scope.ticks(), 200, 80);
		}
		assert_eq!(stepped.lines.len(), MAX_AGE);
		// A paint without a new tick changes nothing.
		let glows = stepped.glows();
		stepped.catch_up(&scope.waves(), scope.ticks(), 200, 80);
		assert_eq!(stepped.glows(), glows);

		let mut short = BlurScope::default();
		let mut stepped = Smoke::default();
		for i in 0..20 {
			short.push(Some(wave(i as f32 * 0.02)));
			stepped.catch_up(&short.waves(), short.ticks(), 200, 80);
		}
		let mut at_once = Smoke::default();
		at_once.catch_up(&short.waves(), short.ticks(), 200, 80);
		assert_eq!(at_once.glows(), stepped.glows());
	}

	#[test]
	fn resizing_keeps_the_smoke_and_an_empty_band_is_fine() {
		let waves = vec![Some(busy()); 10];
		let mut smoke = Smoke::default();
		for (width, height) in [(200, 80), (311, 45), (0, 80), (200, 0), (1, 1), (200, 80)] {
			smoke.catch_up(&waves, 10, width, height);
			let glows = smoke.glows();
			assert_eq!(glows.is_empty(), width * height == 0, "{width} x {height}");
			assert!(glows.iter().all(|glow| glow.right <= width as f32
				&& glow.bottom <= height as f32
				&& glow.bottom > glow.top));
		}
	}

	#[test]
	fn the_fade_clocks_may_wrap_round() {
		let mut smoke = smoke_of([Some(wave(0.0))]);
		smoke.clocks.fill(u16::MAX - 10);
		smoke.lines[0].drawn_at.fill(u16::MAX - 10);
		smoke.blur();
		assert!(smoke.clocks[0] < 1000, "wrapped");
		let left = smoke.left_of(&smoke.lines[0], 100.0, 40.0);
		assert!((0.8..1.0).contains(&left), "got {left}");
	}

	#[test]
	fn smoke_thins_out_at_the_edges() {
		assert_eq!(wall_loss(40.0, 80.0, 3.0), 1.0);
		assert!(wall_loss(0.5, 80.0, 4.0) < 0.5);
		assert_eq!(wall_loss(0.5, 80.0, 4.0), wall_loss(79.5, 80.0, 4.0));
	}

	#[test]
	fn a_new_waveform_is_the_wave_color_and_an_old_one_the_trail_color() {
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		let colors = colors(Some(green));
		assert_eq!(wave_color(colors, 1.0), colors.wave);
		let old = wave_color(colors, 0.0);
		let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
		assert!(
			close(old.h, green.h) && close(old.s, green.s) && close(old.l, green.l),
			"green, got {old:?}"
		);
	}

	#[test]
	fn a_half_faded_waveform_stays_close_to_the_wave_color() {
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		// Half faded is only 30% of the way from red to green.
		let half = wave_color(colors(Some(green)), 0.5);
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
	fn half_scale_already_reaches_the_edges_as_in_audacious() {
		let top = wave_runs(&wave(0.5), 10, 40);
		assert!(top.iter().all(|run| run.top == 0.0));
		let bottom = wave_runs(&wave(-0.5), 10, 40);
		assert!(bottom.iter().all(|run| run.bottom == 40.0));
		// A quarter goes half way up from the middle row (20).
		let quarter = wave_runs(&wave(0.25), 10, 40);
		assert!(quarter.iter().all(|run| run.top == 10.0));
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
	fn a_wide_band_slopes_between_samples_instead_of_stepping() {
		// Two samples across eleven columns: the line climbs one row at a time.
		let runs = wave_runs(&[0.0, 0.25], 11, 40);
		assert_eq!((runs[0].top, runs[10].top), (20.0, 10.0));
		assert!(runs.iter().all(|run| run.bottom - run.top <= 2.0));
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
		let groups: Vec<_> = runs.chunks(3).map(Segment::around).collect();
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
