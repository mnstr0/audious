//! The **Lava Lamp** visualizer: the visualizer band is the glass, filled with ASCII-art wax.
//!
//! Each blob of wax rises from a pool at the bottom, lingers near the top and sinks back. The
//! blobs are *metaballs*: each one gives off a "glow" that weakens with distance, the glows of
//! all the blobs (and the pool) add up, and every character cell is drawn with a denser
//! character (`.` up to `@`) the stronger the glow there. Where two blobs come close their
//! glows add up between them, so they melt together just like real wax.
//!
//! To look molten rather than like rigid balls, the blobs are ovals that slowly breathe, the
//! whole picture is bent by slow overlapping waves (like looking through hot glass), and a
//! gentle ripple moves each character a step up or down the ramp so the edges shimmer.
//!
//! Playing music *heats* the lamp to a steady warmth, so the wax moves faster and swells a
//! little, a heat lamp glows up from below the glass and a cool shadow falls from the top;
//! stopping lets it cool and both fade. The lamp doesn't listen to the music itself: loud and quiet
//! passages, and the beat, leave it alone.
//!
//! **Dynamic Lava Lamp** colours the wax from the album cover and shades it by *hot cores*
//! instead of thickness alone. Each character cell's hotness (0 to 1) comes from how thick the
//! wax is there, so every blob runs evenly from a cool rim to a glowing middle. Playing warms
//! the whole lamp. The hotness then picks a colour along a ramp from the cover: a cool colour,
//! through its accent, to a glowing core. Nothing in it depends on where a cell is, so a blob
//! is never split into a hot side and a cool side.
//!
//! The movement, lettering and colour-ramp ideas are inspired by meltform (github.com/BDesBrisay/meltform),
//! an ASCII lava lamp for the browser. Only the ideas are borrowed; this code is our own.
//!
//! The simulation here is plain maths with no GPU or window code, so it can be unit-tested.
//! [`paint_lamp`] then draws soft GPU glows behind the blobs and the characters on top.

use std::f32::consts::TAU;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
	Bounds, BoxShadow, ContentMask, Corners, Font, FontId, GlyphId, Hsla, Pixels, SharedString,
	TextRun, Window, WindowTextSystem, black, font, point, px, size,
};

/// The size characters are drawn at (pixels). Small, so the 140-pixel band fits about a dozen
/// rows and the blobs look round rather than blocky.
const FONT_SIZE: f32 = 10.0;
/// The height of one row of characters (pixels). Tight, so there are no gaps between rows.
const LINE_HEIGHT: f32 = 10.0;
/// Width of one character cell when the font can't tell us (as a share of the font size).
const FALLBACK_CELL_WIDTH: f32 = 0.6;

/// The characters wax is drawn with, faintest to densest.
const GLYPHS: [char; 10] = ['.', ':', ';', '+', '*', 'x', 'X', '#', '%', '@'];
/// Cells whose glow is below this stay empty. A single blob's glow is exactly 1 at its edge
/// (see [`glow`]), so this leaves a faint halo of characters just outside each blob.
const THRESHOLD: f32 = 0.6;
/// How much glow above [`THRESHOLD`] counts as full strength: the densest character and the
/// brightest colour.
const FULL_STRENGTH: f32 = 1.9;
/// How many steps up or down the ramp the shimmer moves a character at most, and how fast the
/// ripple travels.
const SHIMMER: f32 = 0.35;
const SHIMMER_SPEED: f32 = 0.8;
/// Each cell gets a fixed bit of roughness, so the edges look grainy rather than perfectly
/// smooth: this much extra (or less) glow...
const GRAIN: f32 = 0.04;
/// ...and this many extra (or fewer) steps of shimmer.
const GRAIN_SHIMMER: f32 = 0.25;

/// How many brightness levels the characters are drawn in. More would look no smoother but
/// would split each row into more pieces of text.
const SHADES: u8 = 8;
/// The faintest characters' opacity, as a share of the accent colour's.
const FAINTEST: f32 = 0.3;
/// How far the brightest cores move from the accent colour towards white (dark themes) or
/// black (light themes), so they look hot.
const CORE_SHIFT: f32 = 0.35;

/// Hot cores (Dynamic Lava Lamp, see [`LavaLamp::hotness`]): every cell's hotness starts here...
const HOT_BASE: f32 = 0.05;
/// ...gains up to this much where the wax is thickest...
const HOT_THICKNESS: f32 = 0.75;
/// ...and up to this much at full heat (playing music only warms the lamp to [`PLAYING_HEAT`],
/// so it gains that share of this).
const HOT_MUSIC: f32 = 0.15;
/// How far a hot-zone colour moves from the accent towards white (dark backgrounds) or black
/// (light backgrounds) at full hotness. Bigger than [`CORE_SHIFT`], since the cover's
/// background can be any shade and the hottest wax should glow against it.
const HOT_CORE_SHIFT: f32 = 0.55;
/// Without a separate cool colour on the cover, the coolest wax is the accent moved this share
/// of the way towards the background, so it looks dim rather than a different colour.
const COOL_DIMMING: f32 = 0.4;

/// The soft glow behind each blob: its opacity (a share of the accent colour's), its size and
/// its blur (both as multiples of the blob's radius).
const GLOW_OPACITY: f32 = 0.22;
const GLOW_SPREAD: f32 = 1.3;
const GLOW_BLUR: f32 = 0.8;
/// The glow along the pool at the bottom: its opacity and how tall it is (a share of the band).
const POOL_GLOW_OPACITY: f32 = 0.18;
const POOL_GLOW_HEIGHT: f32 = 0.15;
/// The heat lamp under the glass: a warm light shining up from below the bottom edge while the
/// lamp is hot, fading as it cools. Its opacity at full playing heat (a share of the hottest
/// core colour's), and how soft it is: GPUI's blur radius is the width of one step of the fade
/// (a Gaussian's sigma), so the light fades out about twice this far up (a share of the band's
/// height). The opacity is roughly halved at the bottom edge by the blur.
const HEAT_GLOW_OPACITY: f32 = 0.9;
const HEAT_GLOW_SOFTNESS: f32 = 0.25;
/// The cool shadow at the top of the glass: a dark, cool colour drifting down from the top edge
/// while the lamp is hot, so the top looks cool and shadowed against the glowing bottom. Its
/// opacity at full playing heat and how soft it is (as for the heat glow).
const COOL_SHADE_OPACITY: f32 = 0.9;
const COOL_SHADE_SOFTNESS: f32 = 0.25;
/// How dark the cool shadow is: its colour keeps only this share of the cool colour's
/// lightness, so it darkens whatever it covers on any theme while keeping a cool tint.
const SHADOW_LIGHTNESS: f32 = 0.25;
/// How far (pixels) the heat glow's and cool shade's sources poke into the band; see
/// [`edge_light_source`].
const EDGE_LIGHT_OVERLAP: f32 = 2.0;

/// Fewest and most blobs. Each seed (see [`LavaLamp::set_seed`]) picks a number from this
/// range, all equally likely, whatever the band's shape.
const MIN_BLOBS: usize = 3;
const MAX_BLOBS: usize = 5;
/// Blob radius, as a share of the band's height, before the random size of each blob.
const BLOB_RADIUS: f32 = 0.17;
/// Blobs are a little taller than wide, like rising wax.
const BLOB_TALLNESS: f32 = 1.15;
/// About this share of the blobs are thick blobs (picked by the seed; one of the
/// first two always is, so even a narrow band with only two blobs gets one)...
const THICK_SHARE: f32 = 0.33;
/// ...this many times the size of a middling blob...
const THICK_SIZE: f32 = 1.6;
/// ...and this many times slower to rise and sink, since a bigger lump of wax is heavier.
const THICK_SLOWDOWN: f32 = 1.4;
/// How much each blob's width and height breathe in and out (a share of its size).
const BREATHE: f32 = 0.1;
/// Each blob's sideways roaming is a wide, slow sway plus a narrower, quicker one on top; these
/// are their shares of the full width. They must add up to 1, so together they reach from one
/// side of the lamp to the other.
const WANDER_WIDE: f32 = 0.6;
const WANDER_NARROW: f32 = 0.4;
/// How many of the blob's own trips (see [`SLOWEST_TRIP`]) each sideways sway takes. Their ratio
/// isn't a simple fraction, so the two sways never fall into step and the path doesn't repeat.
const WANDER_SLOW: f32 = 3.4;
const WANDER_QUICK: f32 = 1.66;
/// The closest a blob's middle gets to a side of the lamp, in band heights: about a blob's
/// radius, so a blob at the side just brushes the glass.
const EDGE_GAP: f32 = 0.15;
/// How close two blobs can get before they nudge each other apart sideways: this many times
/// their two widths added together...
const PERSONAL_SPACE: f32 = 1.5;
/// ...and how hard they nudge. At 1, two blobs on the same level seem three times further apart
/// than they would be, so they slip past each other quickly instead of staying merged. 0 turns
/// the nudging off.
const SPREAD: f32 = 1.0;
/// How far each blob's height travels: from just inside the pool to near the top.
const LOWEST: f32 = -0.05;
const HIGHEST: f32 = 0.85;
/// The pool of wax at the bottom of the lamp: its glow at the very bottom, and how quickly it
/// weakens going up (the height, as a share of the band, over which it drops to about a third).
const POOL_GLOW: f32 = 2.1;
const POOL_DEPTH: f32 = 0.08;
/// The heat-haze bend: how far the picture is pushed sideways and up or down at most (in band
/// heights).
const WARP_X: f32 = 0.07;
const WARP_Y: f32 = 0.05;

/// The slowest and quickest a blob takes to rise and sink back, in lamp seconds (see
/// [`LavaLamp::advance`]: a hot lamp's clock runs faster than real time).
const SLOWEST_TRIP: f32 = 120.0;
const QUICKEST_TRIP: f32 = 60.0;
/// How much faster the lamp runs at full heat: 1 + this.
const HEAT_SPEEDUP: f32 = 0.8;
/// How much bigger the blobs grow at full heat: 1 + this.
const HEAT_SWELL: f32 = 0.25;
/// How quickly the lamp warms up when the music starts (seconds to get about two thirds of the
/// way to [`PLAYING_HEAT`]).
const HEAT_TIME: f32 = 0.6;
/// How hot the lamp is while music plays, whatever the music sounds like (0 to 1).
const PLAYING_HEAT: f32 = 0.6;
/// A frame longer than this (e.g. after the window was hidden) only moves the lamp on this much,
/// so the blobs don't leap.
const MAX_STEP: Duration = Duration::from_millis(100);

/// After a stop: how long the blobs take to sink into the pool (seconds), and how long they take
/// to float back up when the music starts again.
const SINK_SECONDS: f32 = 3.0;
const RISE_SECONDS: f32 = 2.0;
/// After a stop: how quickly the heat dies away (seconds to get about two thirds of the way).
/// Slower than [`HEAT_TIME`], so the lamp is seen to cool rather than snap cold.
const COOL_TIME: f32 = 1.0;
/// Below this heat a cooling lamp counts as cold, and stops being redrawn once it is resting.
const COLD: f32 = 0.005;
/// How high a resting blob's middle sits, in its own heights (radii): low enough that its bottom
/// melts into the pool.
const REST_HEIGHT: f32 = 0.3;
/// How much cooler resting wax is than wax afloat (taken off its hotness at full rest).
const REST_CHILL: f32 = 0.3;

/// The lamp's state. It is a handful of numbers, so it is `Copy` (copied automatically like a
/// number), which lets the painter get its own copy. `Default` gives a cold lamp at the start of
/// its cycle (every number 0).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LavaLamp {
	/// Lamp seconds since it was switched on. It runs faster than real time when hot, and moves
	/// the blobs and the heat haze.
	time: f32,
	/// Real seconds of playing since it was switched on. It times the shimmer.
	clock: f32,
	/// How hot the lamp is, from 0 (cold) to 1. It warms to [`PLAYING_HEAT`] while music plays.
	heat: f32,
	/// How far the blobs have sunk to rest in the pool after a stop, from 0 (floating as usual) to 1
	/// (resting at the bottom).
	rest: f32,
	/// Picks how many blobs there are, how big each is and which are thick (see
	/// [`LavaLamp::set_seed`]). The same seed always gives the same lamp.
	seed: u32,
}

/// One row of the picture: its characters, and how bright each one is drawn (0 to
/// [`SHADES`] − 1).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
	text: String,
	shades: Vec<u8>,
}

/// One blob of wax: where its middle is and how wide and tall it is (half-widths), all in band
/// heights (so `y` goes from 0 at the bottom to 1 at the top, and `x` from 0 at the left to the
/// band's aspect ratio).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Blob {
	x: f32,
	y: f32,
	radius_x: f32,
	radius_y: f32,
}

impl LavaLamp {
	/// Pick the number of blobs, their sizes and where they are across the lamp from `seed` (see
	/// [`fresh_seed`]). The same seed always gives the same blobs, so setting the seed it already
	/// has changes nothing. A new seed (a new album) shuffles the blobs to new places across the
	/// lamp; their heights carry on from where the lamp's clock is.
	pub fn set_seed(&mut self, seed: u32) {
		self.seed = seed;
	}

	/// A cold lamp with its blobs already resting in the pool, as it is before any music plays.
	pub fn resting() -> Self {
		Self {
			rest: 1.0,
			..Self::default()
		}
	}

	/// After a stop: move the lamp on by `elapsed` real time with no music, so it cools and its
	/// blobs sink to rest in the pool. Returns whether it is still changing (`false` once it is
	/// cold and every blob has landed, so it needn't be redrawn until the music starts again).
	pub fn cool(&mut self, elapsed: Duration) -> bool {
		let seconds = elapsed.min(MAX_STEP).as_secs_f32();
		// The clock keeps running so the shimmer carries on while it sinks.
		self.clock += seconds;
		self.heat = follow(self.heat, 0.0, seconds, COOL_TIME);
		if self.heat < COLD {
			self.heat = 0.0;
		}
		self.time += seconds * (1.0 + HEAT_SPEEDUP * self.heat);
		self.rest = (self.rest + seconds / SINK_SECONDS).min(1.0);
		self.rest < 1.0 || self.heat > 0.0
	}

	/// Move the lamp on by `elapsed` real time while music plays.
	pub fn advance(&mut self, elapsed: Duration) {
		let seconds = elapsed.min(MAX_STEP).as_secs_f32();
		self.clock += seconds;
		// Any blobs resting after a stop float back up.
		self.rest = (self.rest - seconds / RISE_SECONDS).max(0.0);
		self.heat = follow(self.heat, PLAYING_HEAT, seconds, HEAT_TIME);
		self.time += seconds * (1.0 + HEAT_SPEEDUP * self.heat);
	}

	/// The blobs at this moment, for a band `aspect` times as wide as it is tall, sunk towards
	/// the pool as far as the lamp is resting.
	fn blobs(&self, aspect: f32) -> Vec<Blob> {
		let count = blob_count(self.seed);
		let sunk = smoothstep(self.rest);
		let homes: Vec<Blob> = (0..count)
			.map(|i| blob_home(i, aspect, self.time, self.heat, self.seed))
			.collect();
		spread_out(&homes, aspect)
			.into_iter()
			.map(|mut blob| {
				let resting_y = REST_HEIGHT * blob.radius_y;
				blob.y += (resting_y - blob.y) * sunk;
				blob
			})
			.collect()
	}

	/// The picture as rows of characters, top row first, for a grid `columns` × `rows` whose
	/// cells are `cell_width` × `cell_height` pixels, each cell's brightness set by `shading`.
	pub fn rows(
		&self,
		columns: usize,
		rows: usize,
		cell_width: f32,
		cell_height: f32,
		shading: Shading,
	) -> Vec<Row> {
		let height = rows as f32 * cell_height;
		if columns == 0 || rows == 0 || height <= 0.0 {
			return Vec::new();
		}
		let aspect = columns as f32 * cell_width / height;
		let blobs = self.blobs(aspect);
		(0..rows)
			.map(|row| {
				// Heights go up from the bottom (0) to the top (1); widths are measured in band
				// heights too, so blobs come out round whatever shape the cells are.
				let y = 1.0 - (row as f32 + 0.5) * cell_height / height;
				let (text, shades) = (0..columns)
					.map(|column| {
						let x = (column as f32 + 0.5) * cell_width / height;
						let (warped_x, warped_y) = warp(x, y, self.time);
						let grain = random(column, row) * 2.0 - 1.0;
						let glow = glow(&blobs, warped_x, warped_y) + GRAIN * grain;
						let shimmer = shimmer(column, row, self.clock) + GRAIN_SHIMMER * grain;
						let (glyph, shade) = cell(glow, shimmer);
						match shading {
							Shading::Thickness => (glyph, shade),
							Shading::HotZones if glyph != ' ' => {
								(glyph, hot_shade(self.hotness(strength(glow))))
							}
							Shading::HotZones => (glyph, 0),
						}
					})
					.unzip();
				Row { text, shades }
			})
			.collect()
	}
}

impl LavaLamp {
	/// How bright the heat lamp under the glass shines, from 0 (cold, off) to 1 (the steady
	/// heat of playing music). It follows the lamp's heat, so it fades in when the music starts
	/// and fades out after a stop.
	fn heat_glow(&self) -> f32 {
		(self.heat / PLAYING_HEAT).clamp(0.0, 1.0)
	}

	/// How hot a cell is, from 0 (cool) to 1 (glowing), where the wax has `strength` (0 to 1,
	/// see [`strength`]). Adds up thickness and the lamp's heat.
	fn hotness(&self, strength: f32) -> f32 {
		let hot = HOT_BASE + HOT_THICKNESS * strength + HOT_MUSIC * self.heat;
		let chill = REST_CHILL * smoothstep(self.rest);
		(hot - chill).clamp(0.0, 1.0)
	}
}

/// How brightly the characters are coloured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shading {
	/// Thicker wax is brighter (the normal Lava Lamp).
	Thickness,
	/// Hotter wax is brighter: much like thickness, but in a ramp of colours that playing
	/// warms up (Dynamic Lava Lamp, see [`LavaLamp::hotness`]).
	HotZones,
}

/// The brightness level (0 to [`SHADES`] − 1) for `hotness` (0 to 1).
fn hot_shade(hotness: f32) -> u8 {
	(hotness.clamp(0.0, 1.0) * f32::from(SHADES - 1)).round() as u8
}

/// Ease `share` (0 to 1) so a movement starts and ends gently: 0 stays 0, 1 stays 1, and the
/// middle speeds up and slows down smoothly, the way wax drifts down and settles.
fn smoothstep(share: f32) -> f32 {
	let share = share.clamp(0.0, 1.0);
	share * share * (3.0 - 2.0 * share)
}

/// Move `value` a share of the way towards `target`: more the longer `seconds` was, getting
/// about two thirds of the way in `time` seconds. So it changes at the same pace at any frame
/// rate.
fn follow(value: f32, target: f32, seconds: f32, time: f32) -> f32 {
	let share = 1.0 - (-seconds / time).exp();
	value + (target - value) * share
}

/// How many blobs the lamp has with `seed`: [`MIN_BLOBS`] to [`MAX_BLOBS`], all equally likely.
fn blob_count(seed: u32) -> usize {
	let choices = MAX_BLOBS - MIN_BLOBS + 1;
	// `seeded` is always below 1, so this is 0 to `choices - 1`; `min` is only a safety net.
	let extra = (seeded(seed, 0, 0) * choices as f32) as usize;
	MIN_BLOBS + extra.min(choices - 1)
}

/// Where blob number `i` would be at lamp time `time` and `heat`, in a band `aspect` wide.
///
/// Each blob roams the whole width. Its trip time and starting height are picked by [`random`]
/// from its number; its place across the lamp and its size come from its number and `seed`
/// (see [`blob_size`]), so they change with the album.
fn blob_home(i: usize, aspect: f32, time: f32, heat: f32, seed: u32) -> Blob {
	let mut trip = QUICKEST_TRIP + (SLOWEST_TRIP - QUICKEST_TRIP) * random(i, 0);
	if is_thick(i, seed) {
		trip *= THICK_SLOWDOWN;
	}
	let phase = time / trip + random(i, 1);
	// `0.5 - 0.5 cos` rises smoothly from 0 to 1 and back, slowing at the bottom and the top
	// the way warm wax lingers before it turns round.
	let rise = 0.5 - 0.5 * (TAU * phase).cos();
	let y = LOWEST + (HIGHEST - LOWEST) * rise;
	// Roam across the whole width: there are no lanes, so any blob can go anywhere. Two slow
	// waves whose rhythms never line up add together, so the path meanders instead of swinging
	// like a pendulum. A wave slows as it turns round, so a blob eases to a stop near the glass
	// before drifting back.
	// Where each blob is along these waves comes from `seed`, so a new album shuffles the blobs
	// to new places across the lamp.
	let slow = (TAU * (time / (trip * WANDER_SLOW) + seeded(seed, i, 3))).sin();
	let quick = (TAU * (time / (trip * WANDER_QUICK) + seeded(seed, i, 4))).sin();
	// `across` goes from 0 (left side) to 1 (right side), since the two shares add up to 1.
	let across = 0.5 + 0.5 * (WANDER_WIDE * slow + WANDER_NARROW * quick);
	let gap = edge_gap(aspect);
	let x = gap + (aspect - 2.0 * gap) * across;
	// Width and height breathe on different rhythms, so the blob squashes and stretches.
	let breathe_x = 1.0 + BREATHE * (TAU * (time / (trip * 0.45) + random(i, 3))).sin();
	let breathe_y = 1.0 + BREATHE * (TAU * (time / (trip * 0.38) + random(i, 7))).cos();
	let radius =
		BLOB_RADIUS * shorter_side(aspect) * blob_size(i, seed) * (1.0 + HEAT_SWELL * heat);
	Blob {
		x,
		y,
		radius_x: radius * breathe_x,
		radius_y: radius * BLOB_TALLNESS * breathe_y,
	}
}

/// The band's shorter side, in band heights: 1 for a band at least as wide as it is tall, and
/// its width (`aspect`) for a taller one, such as a portrait window in full screen.
///
/// Blob sizes are measured from this rather than from the height, so in a tall, narrow lamp the
/// blobs are as big as in a square lamp of the same width, instead of wider than the lamp.
fn shorter_side(aspect: f32) -> f32 {
	aspect.min(1.0)
}

/// The closest a blob's middle gets to a side in a band `aspect` wide: [`EDGE_GAP`] (scaled like
/// the blobs, see [`shorter_side`]), except in a very narrow band, where the gaps mustn't swallow
/// the whole width.
fn edge_gap(aspect: f32) -> f32 {
	(EDGE_GAP * shorter_side(aspect)).min(aspect / 4.0)
}

/// The blobs `homes`, each nudged sideways away from any others close by at about the same
/// height, so they don't clump together for long (see [`PERSONAL_SPACE`] and [`SPREAD`]).
///
/// Blobs at different heights aren't nudged, so a rising and a sinking blob still slide past
/// each other. The nudge grows with how far apart the two blobs are side to side, so it's zero
/// when one is right above the other: it never flips direction suddenly and makes a blob jump.
/// Every nudge is worked out from the un-nudged `homes`, so the order of the blobs doesn't
/// matter.
fn spread_out(homes: &[Blob], aspect: f32) -> Vec<Blob> {
	let gap = edge_gap(aspect);
	homes
		.iter()
		.map(|blob| {
			let nudge: f32 = homes
				.iter()
				.map(|other| {
					let (dx, dy) = (blob.x - other.x, blob.y - other.y);
					let reach = PERSONAL_SPACE * (blob.radius_x + other.radius_x);
					// 0 when they're on top of each other, 1 at the edge of their space. (The
					// blob itself is at distance 0 but has `dx` 0, so it adds nothing.)
					let closeness = (dx * dx + dy * dy).sqrt() / reach;
					if closeness < 1.0 {
						// Fades smoothly to nothing at the edge of their space, so there's no
						// jolt as a blob comes into reach.
						let fade = (1.0 - closeness * closeness).powi(2);
						SPREAD * dx * fade
					} else {
						0.0
					}
				})
				.sum();
			Blob {
				x: (blob.x + nudge).clamp(gap, aspect - gap),
				..*blob
			}
		})
		.collect()
}

/// Whether blob number `i` is one of the thick blobs with `seed` (see [`THICK_SHARE`]).
fn is_thick(i: usize, seed: u32) -> bool {
	let always_thick = seed as usize % MIN_BLOBS;
	i == always_thick || seeded(seed, i, 1) < THICK_SHARE
}

/// How big blob number `i` is with `seed`, compared with a middling blob, before breathing and
/// heat. Normal blobs are 0.55 to 1.15; thick blobs are [`THICK_SIZE`] times 0.9 to 1.1, so
/// sizes vary a lot, yet even the smallest thick blob is bigger than the biggest normal one.
fn blob_size(i: usize, seed: u32) -> f32 {
	let pick = seeded(seed, i, 2);
	if is_thick(i, seed) {
		THICK_SIZE * (0.9 + 0.2 * pick)
	} else {
		0.55 + 0.6 * pick
	}
}

/// A new seed for a freshly rolled lamp (see [`LavaLamp::set_seed`]), made from the clock's
/// nanoseconds, so each album played gets a lamp of its own, even one played before.
pub fn fresh_seed() -> u32 {
	// `duration_since` only fails if the clock is set before 1970; any seed will do then.
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |since| since.as_nanos());
	hash_bytes(nanos.to_le_bytes().into_iter())
}

/// A 32-bit number for `bytes`: the FNV-1a hash, which mixes in one byte at a time, so even
/// nanosecond counts a few apart give very different seeds.
fn hash_bytes(bytes: impl Iterator<Item = u8>) -> u32 {
	bytes.fold(0x811C_9DC5, |hash, byte| {
		(hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
	})
}

/// A repeatable "random" number from 0 to 1 for `seed` and the whole numbers `a` and `b` (a blob
/// and which of its properties). It mixes the bits with multiplications and shifts (a standard
/// integer hash), which stays exact for any seed, unlike [`random`]'s sine trick, which gets
/// coarse for big numbers.
fn seeded(seed: u32, a: usize, b: usize) -> f32 {
	let mut h = seed ^ (a as u32).wrapping_mul(0x9E37_79B9) ^ (b as u32).wrapping_mul(0x85EB_CA6B);
	h ^= h >> 16;
	h = h.wrapping_mul(0x7FEB_352D);
	h ^= h >> 15;
	h = h.wrapping_mul(0x846C_A68B);
	h ^= h >> 16;
	// The top 24 bits, as a share of 2^24: always below 1.
	(h >> 8) as f32 / (1 << 24) as f32
}

/// A repeatable "random" number from 0 to 1 for the pair of whole numbers `a` and `b` (a blob
/// and which of its properties, or a cell's column and row). It's a well-known shader trick:
/// the sine of a big number jumps about unpredictably.
fn random(a: usize, b: usize) -> f32 {
	let n = (a as f32 * 12.9898 + b as f32 * 78.233).sin() * 43_758.547;
	n - n.floor()
}

/// The heat-haze bend: where to read the wax for the point `(x, y)` at lamp time `time`. A few
/// slow waves of different sizes are added up (one bent by another), so the picture ripples
/// unevenly, like looking through hot glass. It moves points at most [`WARP_X`] sideways and
/// [`WARP_Y`] up or down.
fn warp(x: f32, y: f32, time: f32) -> (f32, f32) {
	let sideways = 0.67 * (y * 4.1 + time * 0.45 + (x * 1.3 + time * 0.2).sin()).sin()
		+ 0.33 * (y * 7.3 - time * 0.31).sin();
	let upwards =
		0.67 * (x * 3.4 - time * 0.28).sin() + 0.33 * (x * 1.2 + y * 2.1 + time * 0.15).sin();
	(x + WARP_X * sideways, y + WARP_Y * upwards)
}

/// The total glow of every blob and the pool at `(x, y)` (in band heights, `y` up from the
/// bottom). A blob's glow is 1 at its oval edge, more inside and less outside (falling with the
/// square of the distance).
fn glow(blobs: &[Blob], x: f32, y: f32) -> f32 {
	let pool = POOL_GLOW * (-y.max(0.0) / POOL_DEPTH).exp();
	blobs.iter().fold(pool, |total, blob| {
		// Distance measured in blob radii, so the oval's edge is at 1.
		let across = (x - blob.x) / blob.radius_x;
		let up = (y - blob.y) / blob.radius_y;
		// The tiny floor stops a division by zero right at a blob's middle.
		total + 1.0 / (across * across + up * up).max(1e-6)
	})
}

/// The shimmer for the cell at `column` and `row` at `clock` seconds: a diagonal ripple that
/// nudges the cell's character up to [`SHIMMER`] steps up or down the ramp.
fn shimmer(column: usize, row: usize, clock: f32) -> f32 {
	SHIMMER * (column as f32 * 1.7 + row as f32 * 2.4 + clock * SHIMMER_SPEED).sin()
}

/// How thick the wax is for `glow`: 0 at the edge ([`THRESHOLD`]) up to 1 at full strength.
fn strength(glow: f32) -> f32 {
	((glow - THRESHOLD) / FULL_STRENGTH).clamp(0.0, 1.0)
}

/// The character and brightness (0 to [`SHADES`] − 1) for a cell with `glow`, moved `shimmer`
/// steps along the ramp. A space where the glow is below [`THRESHOLD`].
fn cell(glow: f32, shimmer: f32) -> (char, u8) {
	if glow < THRESHOLD {
		return (' ', 0);
	}
	let strength = strength(glow);
	let last = GLYPHS.len() - 1;
	let step = (strength * GLYPHS.len() as f32 + shimmer).floor();
	let glyph = GLYPHS[(step.max(0.0) as usize).min(last)];
	let shade = (strength * f32::from(SHADES - 1)).round() as u8;
	(glyph, shade)
}

/// The colour for brightness `shade`: from faint accent colour up to a solid core that is a bit
/// lighter (dark themes) or darker (light themes) than the accent, so it looks hot.
fn shade_colour(wax: Hsla, dark: bool, shade: u8) -> Hsla {
	let strength = f32::from(shade.min(SHADES - 1)) / f32::from(SHADES - 1);
	let core = if dark { 1.0 } else { 0.0 };
	Hsla {
		l: wax.l + (core - wax.l) * CORE_SHIFT * strength * strength,
		a: wax.a * (FAINTEST + (1.0 - FAINTEST) * strength),
		..wax
	}
}

/// The colour for brightness `shade` in the hot-zone ramp: [`hot_zone_colour`], fading from
/// faint at level 0 to solid at the hottest.
fn hot_colour(cool: Hsla, warm: Hsla, dark: bool, shade: u8) -> Hsla {
	let level = f32::from(shade.min(SHADES - 1)) / f32::from(SHADES - 1);
	hot_zone_colour(cool, warm, dark, level).opacity(FAINTEST + (1.0 - FAINTEST) * level)
}

/// The hot-zone colour at `hotness` (0 to 1), without any fading: from `cool` (0), through
/// `warm` (0.5), to a core that is `warm` made lighter (dark background) or darker (light
/// background) (1). The colours are mixed as red, green and blue, so going between two hues
/// passes through the colours a real gradient would rather than round the colour wheel. Also
/// colours the Dynamic Spectrum's bars.
pub fn hot_zone_colour(cool: Hsla, warm: Hsla, dark: bool, hotness: f32) -> Hsla {
	let hotness = hotness.clamp(0.0, 1.0);
	let lightest = if dark { 1.0 } else { 0.0 };
	let core = Hsla {
		l: warm.l + (lightest - warm.l) * HOT_CORE_SHIFT,
		..warm
	};
	if hotness < 0.5 {
		mix(cool, warm, hotness * 2.0)
	} else {
		mix(warm, core, hotness * 2.0 - 1.0)
	}
}

/// The colour `share` (0 to 1) of the way from `from` to `to`, mixed as red, green and blue.
pub fn mix(from: Hsla, to: Hsla, share: f32) -> Hsla {
	let (a, b) = (from.to_rgb(), to.to_rgb());
	let between = |x: f32, y: f32| x + (y - x) * share;
	gpui::Rgba {
		r: between(a.r, b.r),
		g: between(a.g, b.g),
		b: between(a.b, b.b),
		a: between(a.a, b.a),
	}
	.into()
}

/// The coolest hot-zone colour when the cover has no separate one: `warm` moved
/// [`COOL_DIMMING`] of the way towards `background`.
pub fn dimmed(warm: Hsla, background: Hsla) -> Hsla {
	mix(warm, background, COOL_DIMMING)
}

/// The colours the wax is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaxColours {
	/// One accent colour (Lava Lamp, from the theme), brighter where the wax is thicker.
	Accent(Hsla),
	/// A ramp from `cool` through `warm` to a glowing core, picked by hotness (Dynamic Lava
	/// Lamp, from the cover; see [`LavaLamp::hotness`]).
	HotZones { cool: Hsla, warm: Hsla },
}

impl WaxColours {
	/// The colour of the soft glows behind the blobs and the pool.
	fn glow(self) -> Hsla {
		match self {
			WaxColours::Accent(wax) => wax,
			WaxColours::HotZones { warm, .. } => warm,
		}
	}

	/// The colour of the cool shadow at the top of the glass: the cool end of the colours (the
	/// hot-zone ramp's `cool`, or the single accent) made much darker, so it is a shadow with a
	/// cool tint rather than another glow. Fully opaque, since the shadow sets its own strength.
	fn shadow(self) -> Hsla {
		let cool = match self {
			WaxColours::Accent(wax) => wax,
			WaxColours::HotZones { cool, .. } => cool,
		};
		Hsla {
			l: cool.l * SHADOW_LIGHTNESS,
			a: 1.0,
			..cool
		}
	}

	/// How these colours shade the characters.
	fn shading(self) -> Shading {
		match self {
			WaxColours::Accent(_) => Shading::Thickness,
			WaxColours::HotZones { .. } => Shading::HotZones,
		}
	}

	/// The colour for brightness `shade`, on a dark background if `dark`.
	fn shade(self, dark: bool, shade: u8) -> Hsla {
		match self {
			WaxColours::Accent(wax) => shade_colour(wax, dark, shade),
			WaxColours::HotZones { cool, warm } => hot_colour(cool, warm, dark, shade),
		}
	}
}

/// How the lamp is drawn: its colours and the theme's monospace font.
pub struct LampStyle {
	/// The colours the wax is drawn in.
	pub colours: WaxColours,
	/// Whether the background is dark (the hottest wax then gets lighter rather than darker).
	pub dark: bool,
	/// The font the characters are drawn in.
	pub font_family: SharedString,
}

/// Draw `lamp` filling `bounds` in `style`: soft glows behind the blobs and the pool, then the
/// rows of characters. The grid is centred, so any spare pixels are shared evenly round the
/// edges.
pub fn paint_lamp(bounds: Bounds<Pixels>, lamp: LavaLamp, style: LampStyle, window: &mut Window) {
	let font = font(style.font_family).bold();
	let font_size = px(FONT_SIZE);
	let text_system = window.text_system().clone();
	let font_id = text_system.resolve_font(&font);
	let cell_width = text_system
		.em_width(font_id, font_size)
		.map_or(FONT_SIZE * FALLBACK_CELL_WIDTH, f32::from);
	if cell_width <= 0.0 {
		return;
	}
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	let columns = (width / cell_width) as usize;
	let rows = (height / LINE_HEIGHT) as usize;
	let grid = Bounds::centered_at(
		bounds.center(),
		size(
			px(columns as f32 * cell_width),
			px(rows as f32 * LINE_HEIGHT),
		),
	);
	// Glows are blurred past the band's edges, so keep everything inside it.
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		// Inside a layer GPUI draws shadows before text, and the layer itself goes before the
		// text painted after it, so the glows end up behind the characters.
		let glow = style.colours.glow();
		window.paint_layer(grid, |window| paint_glows(grid, &lamp, glow, window));
		let shading = style.colours.shading();
		let rows = lamp.rows(columns, rows, cell_width, LINE_HEIGHT, shading);
		let glyphs = ShapedGlyphs::shape(&text_system, &font, font_size);
		// The colour of each brightness level, worked out once per frame rather than per cell.
		let colours: [Hsla; SHADES as usize] =
			std::array::from_fn(|shade| style.colours.shade(style.dark, shade as u8));
		window.paint_layer(grid, |window| {
			for (index, row) in rows.iter().enumerate() {
				let baseline = grid.origin.y + px(index as f32 * LINE_HEIGHT) + glyphs.baseline;
				for (column, (ch, &shade)) in row.text.chars().zip(&row.shades).enumerate() {
					// Spaces (empty glass) have no glyph, so there's nothing to draw.
					let Some((font_id, glyph_id)) = glyphs.get(ch) else {
						continue;
					};
					// Every character sits exactly one cell apart, so the columns line up even
					// if the theme's font isn't monospaced.
					let origin = point(grid.origin.x + px(column as f32 * cell_width), baseline);
					let colour = colours[usize::from(shade.min(SHADES - 1))];
					if let Err(err) =
						window.paint_glyph(origin, font_id, glyph_id, font_size, colour)
					{
						log::warn!("could not draw the lava lamp: {err}");
						return;
					}
				}
			}
		});
		// A later layer is drawn over the earlier ones, so the heat glow and the cool shade land
		// on top of the wax. The glow takes the hottest core colour, the shade a dark, cool
		// shadow colour. Both follow the lamp's heat, so they fade in and out together.
		let warmth = lamp.heat_glow();
		let hottest = colours[usize::from(SHADES - 1)];
		let shadow = style.colours.shadow();
		window.paint_layer(grid, |window| {
			let glow = EdgeLight {
				colour: hottest,
				opacity: HEAT_GLOW_OPACITY * warmth,
				softness: HEAT_GLOW_SOFTNESS,
			};
			paint_edge_light(grid, Edge::Bottom, glow, window);
			let shade = EdgeLight {
				colour: shadow,
				opacity: COOL_SHADE_OPACITY * warmth,
				softness: COOL_SHADE_SOFTNESS,
			};
			paint_edge_light(grid, Edge::Top, shade, window);
		});
	});
}

/// The wax characters ([`GLYPHS`]), shaped by the font so each frame only has to place them.
///
/// Shaping (asking the font which glyph to draw for each character and where) is the slow
/// part of drawing text. GPUI only remembers a shaped line until the next frame, and only if
/// its text is exactly the same; the lamp's rows change every frame, so shaping them was
/// redone from scratch every time. The ten characters on their own never change, so GPUI's
/// cache keeps them, and the lamp places each one in its cell itself.
struct ShapedGlyphs {
	/// The font and glyph for each of [`GLYPHS`], in the same order. `None` if the font has
	/// nothing to draw for it.
	glyphs: [Option<(FontId, GlyphId)>; GLYPHS.len()],
	/// How far down from the top of a row the characters' baseline is (the line they sit on),
	/// centring them in the row the same way GPUI centres a line of text.
	baseline: Pixels,
}

impl ShapedGlyphs {
	/// Shape [`GLYPHS`] in `font` at `font_size`.
	fn shape(text_system: &WindowTextSystem, font: &Font, font_size: Pixels) -> Self {
		let text: String = GLYPHS.iter().collect();
		let run = TextRun {
			len: text.len(),
			font: font.clone(),
			// The colour isn't used for shaping; each cell picks its own when it's drawn.
			color: black(),
			background_color: None,
			underline: None,
			strikethrough: None,
		};
		let layout = text_system.layout_line(&text, font_size, &[run], None);
		let mut glyphs = [None; GLYPHS.len()];
		// A run is a stretch drawn in one font (a fallback font fills in any character the
		// theme's font lacks). Every character is ASCII, so a glyph's byte index in the text is
		// also its place in `GLYPHS`.
		for run in &layout.runs {
			for glyph in &run.glyphs {
				if let Some(slot) = glyphs.get_mut(glyph.index) {
					*slot = Some((run.font_id, glyph.id));
				}
			}
		}
		let padding_top = (px(LINE_HEIGHT) - layout.ascent - layout.descent) / 2.0;
		Self {
			glyphs,
			baseline: padding_top + layout.ascent,
		}
	}

	/// The font and glyph to draw `ch` with, or `None` for a space or any other character
	/// that isn't one of [`GLYPHS`].
	fn get(&self, ch: char) -> Option<(FontId, GlyphId)> {
		let index = GLYPHS.iter().position(|&glyph| glyph == ch)?;
		self.glyphs[index]
	}
}

/// Which edge of the glass an [`EdgeLight`] shines in from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Edge {
	Top,
	Bottom,
}

/// A soft light shining in from one edge of the glass: the heat glow at the bottom, the cool
/// shade at the top.
struct EdgeLight {
	/// Its colour.
	colour: Hsla,
	/// How strongly it is drawn (a share of the colour's opacity); 0 draws nothing.
	opacity: f32,
	/// How soft it is: GPUI's blur radius, as a share of the band's height (see
	/// [`HEAT_GLOW_SOFTNESS`]).
	softness: f32,
}

/// Paint `light` over `grid`, shining in from `edge`: a strip just outside that edge, blurred
/// so its light spreads into the glass and fades away from the edge. It is drawn on top of the
/// characters, since a tall band can be filled with wax that would hide it.
fn paint_edge_light(grid: Bounds<Pixels>, edge: Edge, light: EdgeLight, window: &mut Window) {
	let band = f32::from(grid.size.height);
	if light.opacity <= 0.0 || band <= 0.0 {
		return;
	}
	let softness = band * light.softness;
	// The fade dies out about three softnesses from an edge, so a source this tall lights the
	// edge as brightly as a source reaching much further out would.
	let source = edge_light_source(grid, edge, 3.0 * softness);
	let shadow = BoxShadow {
		color: light.colour.opacity(light.colour.a * light.opacity),
		offset: point(px(0.0), px(0.0)),
		blur_radius: px(softness),
		spread_radius: px(0.0),
	};
	window.paint_shadows(source, Corners::all(px(0.0)), &[shadow]);
}

/// The light source for an [`EdgeLight`] on `edge` of `grid`: a strip `reach` tall just outside
/// that edge. It pokes [`EDGE_LIGHT_OVERLAP`] into the grid, because GPUI throws away any shadow
/// whose box (not counting its blur) lies wholly outside the visible area, which hid the glow.
fn edge_light_source(grid: Bounds<Pixels>, edge: Edge, reach: f32) -> Bounds<Pixels> {
	match edge {
		Edge::Bottom => Bounds::from_corners(
			point(grid.origin.x, grid.bottom() - px(EDGE_LIGHT_OVERLAP)),
			point(grid.right(), grid.bottom() + px(reach)),
		),
		Edge::Top => Bounds::from_corners(
			point(grid.origin.x, grid.top() - px(reach)),
			point(grid.right(), grid.top() + px(EDGE_LIGHT_OVERLAP)),
		),
	}
}

/// Paint a soft glow in `wax` colour behind each blob and along the pool, filling `grid` (the area the
/// characters cover). A box shadow with rounded corners is a blurred oval, drawn by the GPU.
fn paint_glows(grid: Bounds<Pixels>, lamp: &LavaLamp, wax: Hsla, window: &mut Window) {
	let band = f32::from(grid.size.height);
	if band <= 0.0 {
		return;
	}
	let aspect = f32::from(grid.size.width) / band;
	let glow = |opacity: f32, blur: f32| BoxShadow {
		color: wax.opacity(wax.a * opacity),
		offset: point(px(0.0), px(0.0)),
		blur_radius: px(blur),
		spread_radius: px(0.0),
	};
	let pool = Bounds::from_corners(
		point(grid.origin.x, grid.bottom() - px(band * POOL_GLOW_HEIGHT)),
		point(grid.right(), grid.bottom()),
	);
	let pool_blur = band * POOL_GLOW_HEIGHT;
	window.paint_shadows(
		pool,
		Corners::all(px(0.0)),
		&[glow(POOL_GLOW_OPACITY, pool_blur)],
	);
	for blob in lamp.blobs(aspect) {
		// Blob positions are in band heights with `y` going up; the screen's `y` goes down.
		let centre = point(
			grid.origin.x + px(blob.x * band),
			grid.origin.y + px((1.0 - blob.y) * band),
		);
		let wide = blob.radius_x * band * GLOW_SPREAD * 2.0;
		let tall = blob.radius_y * band * GLOW_SPREAD * 2.0;
		let oval = Bounds::centered_at(centre, size(px(wide), px(tall)));
		let corners = Corners::all(px(wide.min(tall) / 2.0));
		let blur = blob.radius_x.min(blob.radius_y) * band * GLOW_BLUR;
		window.paint_shadows(oval, corners, &[glow(GLOW_OPACITY, blur)]);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cells_go_from_empty_to_solid() {
		assert_eq!(cell(0.0, 0.0), (' ', 0));
		assert_eq!(cell(THRESHOLD - 0.01, 0.0).0, ' ');
		assert_eq!(cell(THRESHOLD, 0.0), ('.', 0));
		assert_eq!(cell(100.0, 0.0), ('@', SHADES - 1));
	}

	#[test]
	fn shimmer_moves_a_character_but_never_off_the_ramp() {
		let middle = THRESHOLD + FULL_STRENGTH * 0.5;
		assert_ne!(cell(middle, -0.6).0, cell(middle, 0.6).0);
		assert_eq!(cell(THRESHOLD, -5.0).0, '.');
		assert_eq!(cell(100.0, 5.0).0, '@');
	}

	#[test]
	fn oval_blob_glow_is_one_at_its_edges() {
		let blob = Blob {
			x: 1.0,
			y: 0.5,
			radius_x: 0.2,
			radius_y: 0.3,
		};
		// Far above the pool, so only the blob counts.
		let pool = POOL_GLOW * (-0.5 / POOL_DEPTH).exp();
		let side = glow(&[blob], 1.2, 0.5) - pool;
		assert!((side - 1.0).abs() < 1e-4, "glow at side was {side}");
		let top = glow(&[blob], 1.0, 0.8) - POOL_GLOW * (-0.8 / POOL_DEPTH).exp();
		assert!((top - 1.0).abs() < 1e-4, "glow at top was {top}");
	}

	#[test]
	fn pool_fills_the_bottom_and_not_the_top() {
		assert_ne!(cell(glow(&[], 3.0, 0.0), 0.0).0, ' ', "bottom is wax");
		assert_eq!(cell(glow(&[], 3.0, 1.0), 0.0).0, ' ', "top is empty glass");
	}

	#[test]
	fn pool_alone_fills_the_bottom_row() {
		// Blobs can bunch up on one side now, so the pool mustn't rely on them to fill the gaps.
		// Worst case for a 12-row lamp: the middle of the bottom row, bent up as far as the warp
		// goes, with the grain pulling the glow down as far as it can.
		let worst_y = 0.5 / 12.0 + WARP_Y;
		let worst_glow = glow(&[], 3.0, worst_y) - GRAIN;
		assert!(
			worst_glow >= THRESHOLD,
			"pool glow {worst_glow} leaves holes"
		);
	}

	#[test]
	fn warp_bends_only_a_little() {
		for step in 0..500 {
			let (x, y, time) = (step as f32 * 0.03, step as f32 * 0.002, step as f32 * 0.7);
			let (warped_x, warped_y) = warp(x, y, time);
			assert!((warped_x - x).abs() <= WARP_X + 1e-5);
			assert!((warped_y - y).abs() <= WARP_Y + 1e-5);
		}
	}

	#[test]
	fn rows_have_the_requested_size() {
		let rows = LavaLamp::default().rows(80, 12, 6.0, 10.0, Shading::Thickness);
		assert_eq!(rows.len(), 12);
		for row in &rows {
			assert_eq!(row.text.chars().count(), 80);
			assert_eq!(row.shades.len(), 80);
		}
		assert!(
			LavaLamp::default()
				.rows(0, 12, 6.0, 10.0, Shading::Thickness)
				.is_empty()
		);
		assert!(
			LavaLamp::default()
				.rows(80, 0, 6.0, 10.0, Shading::Thickness)
				.is_empty()
		);
	}

	#[test]
	fn bottom_row_is_the_pool() {
		let rows = LavaLamp::default().rows(80, 12, 6.0, 10.0, Shading::Thickness);
		let bottom = rows.last().expect("there are rows");
		assert!(
			bottom.text.chars().all(|ch| ch != ' '),
			"bottom row: {:?}",
			bottom.text
		);
	}

	#[test]
	fn blob_count_is_three_to_five_and_each_turns_up() {
		let counts: std::collections::HashSet<usize> = (0..300).map(blob_count).collect();
		let expected: std::collections::HashSet<usize> = (3..=5).collect();
		assert_eq!(counts, expected);
	}

	#[test]
	fn seeds_change_the_blob_count_and_sizes() {
		assert_ne!(
			(0..10).map(blob_count).collect::<Vec<_>>(),
			vec![blob_count(0); 10],
			"different seeds give different counts"
		);
		assert_ne!(blob_size(3, 1), blob_size(3, 2));
		assert_eq!(blob_size(3, 1), blob_size(3, 1), "same seed, same lamp");
	}

	#[test]
	fn nearby_clock_readings_give_lamps_of_every_size() {
		// Fresh seeds come from nanosecond counts; counts only a little apart should still use
		// every blob count between them, not just one or two.
		let counts: std::collections::HashSet<usize> = (0..50u128)
			.map(|nanos| blob_count(hash_bytes(nanos.to_le_bytes().into_iter())))
			.collect();
		assert_eq!(counts.len(), MAX_BLOBS - MIN_BLOBS + 1);
	}

	#[test]
	fn seeded_is_repeatable_and_in_range() {
		for seed in [0, 1, 12_345, u32::MAX] {
			for a in 0..40 {
				let r = seeded(seed, a, 2);
				assert!((0.0..1.0).contains(&r));
				assert_eq!(r, seeded(seed, a, 2));
			}
		}
	}

	#[test]
	fn portrait_blobs_are_sized_from_the_width() {
		// Wider than tall: sized from the height, exactly as before.
		let wide = blob_home(0, 4.0, 10.0, 0.0, 1);
		let square = blob_home(0, 1.0, 10.0, 0.0, 1);
		assert_eq!(wide.radius_x, square.radius_x);
		assert_eq!(wide.radius_y, square.radius_y);
		// Twice as tall as wide: half as big in band heights, so the same size next to the width
		// as in the square band.
		let tall = blob_home(0, 0.5, 10.0, 0.0, 1);
		assert!(
			(tall.radius_x - square.radius_x * 0.5).abs() < 1e-6,
			"{tall:?}"
		);
		assert!(
			(tall.radius_y - square.radius_y * 0.5).abs() < 1e-6,
			"{tall:?}"
		);
	}

	#[test]
	fn blobs_stay_inside_the_band() {
		for step in 0..200 {
			let time = step as f32 * 0.7;
			for i in 0..8 {
				let blob = blob_home(i, 7.0, time, 1.0, 42);
				assert!((0.0..=7.0).contains(&blob.x), "x {} at {time}", blob.x);
				// A hair of slack for rounding at the very top and bottom of a trip.
				let range = LOWEST - 1e-5..=HIGHEST + 1e-5;
				assert!(range.contains(&blob.y), "y {} at {time}", blob.y);
			}
		}
	}

	#[test]
	fn every_blob_roams_the_whole_width() {
		// No lanes: whatever its number, each blob visits both the left and the right quarter.
		for i in 0..MAX_BLOBS {
			let xs: Vec<f32> = (0..4000)
				.map(|step| blob_home(i, 4.0, step as f32 * 0.1, 0.0, 42).x)
				.collect();
			let leftmost = xs.iter().copied().fold(f32::MAX, f32::min);
			let rightmost = xs.iter().copied().fold(f32::MIN, f32::max);
			assert!(
				leftmost < 1.0,
				"blob {i} never reached the left: {leftmost}"
			);
			assert!(
				rightmost > 3.0,
				"blob {i} never reached the right: {rightmost}"
			);
		}
	}

	#[test]
	fn a_new_album_moves_the_blobs_across_the_lamp() {
		// Same moment, same blob, two different album seeds: it should be somewhere else.
		for i in 0..MAX_BLOBS {
			let first = blob_home(i, 4.0, 10.0, 0.0, 1).x;
			let second = blob_home(i, 4.0, 10.0, 0.0, 2).x;
			assert!((first - second).abs() > 0.01, "blob {i} stayed at {first}");
		}
		// ...and the same album always puts it in the same place.
		assert_eq!(
			blob_home(0, 4.0, 10.0, 0.0, 1),
			blob_home(0, 4.0, 10.0, 0.0, 1)
		);
	}

	fn blob_at(x: f32, y: f32) -> Blob {
		Blob {
			x,
			y,
			radius_x: 0.2,
			radius_y: 0.2,
		}
	}

	#[test]
	fn close_blobs_at_the_same_height_are_nudged_apart() {
		let spread = spread_out(&[blob_at(2.0, 0.5), blob_at(2.2, 0.5)], 4.0);
		assert!(spread[0].x < 2.0 && spread[1].x > 2.2, "{spread:?}");
		// Only sideways: their heights and sizes stay the same.
		assert_eq!((spread[0].y, spread[1].y), (0.5, 0.5));
		assert_eq!(spread[0].radius_x, 0.2);
	}

	#[test]
	fn far_apart_or_stacked_blobs_are_left_alone() {
		let far = [blob_at(1.0, 0.5), blob_at(3.0, 0.5)];
		assert_eq!(spread_out(&far, 4.0), far);
		let stacked = [blob_at(2.0, 0.2), blob_at(2.0, 0.8)];
		assert_eq!(spread_out(&stacked, 4.0), stacked);
	}

	#[test]
	fn passing_blobs_move_smoothly_and_stay_inside() {
		// Slide one blob right past another in small steps: no step may make it jump.
		let mut last: Option<f32> = None;
		for step in 0..=400 {
			let x = 1.0 + step as f32 * 0.005;
			let spread = spread_out(&[blob_at(x, 0.5), blob_at(2.0, 0.5)], 4.0);
			let moved = spread[0].x;
			assert!((0.0..=4.0).contains(&moved));
			if let Some(last) = last {
				assert!(
					(moved - last).abs() < 0.05,
					"jumped from {last} to {moved} at {x}"
				);
			}
			last = Some(moved);
		}
		// Squashed against a side, a nudge can't push a blob out of the lamp.
		let edge = spread_out(&[blob_at(0.15, 0.5), blob_at(0.25, 0.5)], 4.0);
		assert!(edge[0].x >= edge_gap(4.0), "{edge:?}");
	}

	#[test]
	fn every_lamp_has_thick_blobs_bigger_than_any_normal_blob() {
		for seed in 0..200 {
			assert!(
				(0..MIN_BLOBS).any(|i| is_thick(i, seed)),
				"seed {seed}: even the fewest blobs include a thick one"
			);
			let (thick, normal): (Vec<usize>, Vec<usize>) =
				(0..MAX_BLOBS).partition(|&i| is_thick(i, seed));
			let smallest_thick = thick
				.iter()
				.map(|&i| blob_size(i, seed))
				.fold(f32::MAX, f32::min);
			let biggest_normal = normal
				.iter()
				.map(|&i| blob_size(i, seed))
				.fold(0.0, f32::max);
			assert!(smallest_thick > biggest_normal, "seed {seed}");
		}
	}

	#[test]
	fn random_is_repeatable_and_in_range() {
		for a in 0..50 {
			for b in 0..5 {
				let r = random(a, b);
				assert!((0.0..1.0).contains(&r));
				assert_eq!(r, random(a, b));
			}
		}
	}

	#[test]
	fn playing_warms_the_lamp_to_a_steady_heat() {
		let mut lamp = LavaLamp::default();
		// Three seconds: the heat takes a moment to get there, then holds.
		for _ in 0..180 {
			lamp.advance(Duration::from_millis(16));
		}
		assert!(
			(lamp.heat - PLAYING_HEAT).abs() < 0.01,
			"heat {}",
			lamp.heat
		);
		for _ in 0..600 {
			lamp.advance(Duration::from_millis(16));
		}
		assert!(
			(lamp.heat - PLAYING_HEAT).abs() < 1e-3,
			"heat {}",
			lamp.heat
		);
		// A warm lamp's clock runs faster than real time.
		assert!(lamp.time > lamp.clock);
	}

	#[test]
	fn long_frames_dont_make_the_blobs_leap() {
		let mut lamp = LavaLamp::default();
		lamp.advance(Duration::from_secs(10));
		let step = MAX_STEP.as_secs_f32();
		assert!((lamp.clock - step).abs() < 1e-6);
		assert!(lamp.time <= step * (1.0 + HEAT_SPEEDUP));
	}

	#[test]
	fn stopping_cools_the_lamp_and_sinks_every_blob_to_the_pool() {
		let mut lamp = LavaLamp::default();
		for _ in 0..120 {
			lamp.advance(Duration::from_millis(16));
		}
		assert!(lamp.heat > 0.5);
		let mut frames = 0;
		while lamp.cool(Duration::from_millis(16)) {
			frames += 1;
			assert!(frames < 1000, "the lamp never settled");
		}
		assert_eq!(lamp.heat, 0.0);
		assert_eq!(lamp.rest, 1.0);
		for blob in lamp.blobs(4.0) {
			assert!(blob.y < blob.radius_y, "blob still afloat at {}", blob.y);
		}
		// Once settled it stays settled.
		assert!(!lamp.cool(Duration::from_millis(16)));
	}

	#[test]
	fn heat_lamp_glows_while_playing_and_fades_after_a_stop() {
		let mut lamp = LavaLamp::resting();
		assert_eq!(lamp.heat_glow(), 0.0, "off before any music");
		for _ in 0..300 {
			lamp.advance(Duration::from_millis(16));
		}
		assert!(lamp.heat_glow() > 0.99, "full glow {}", lamp.heat_glow());
		// Half a second after a stop it is dimmer but still on: a fade, not a snap.
		for _ in 0..30 {
			lamp.cool(Duration::from_millis(16));
		}
		let fading = lamp.heat_glow();
		assert!(fading > 0.1 && fading < 0.9, "fading glow {fading}");
		while lamp.cool(Duration::from_millis(16)) {}
		assert_eq!(lamp.heat_glow(), 0.0, "off once cold");
	}

	#[test]
	fn edge_light_sources_overlap_the_band() {
		// GPUI skips a shadow whose box doesn't overlap the visible area, so a source wholly
		// outside the band was never drawn.
		let grid = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(140.0)));
		let source = edge_light_source(grid, Edge::Bottom, 84.0);
		assert!(!source.intersect(&grid).is_empty());
		assert!(
			source.bottom() > grid.bottom(),
			"the light comes from below"
		);
		let source = edge_light_source(grid, Edge::Top, 84.0);
		assert!(!source.intersect(&grid).is_empty());
		assert!(source.top() < grid.top(), "the shade comes from above");
	}

	#[test]
	fn music_floats_resting_blobs_back_up() {
		let mut lamp = LavaLamp::resting();
		let resting: Vec<f32> = lamp.blobs(4.0).iter().map(|blob| blob.y).collect();
		for _ in 0..200 {
			lamp.advance(Duration::from_millis(16));
		}
		assert_eq!(lamp.rest, 0.0);
		let afloat = lamp.blobs(4.0);
		assert!(
			afloat
				.iter()
				.zip(&resting)
				.any(|(blob, &low)| blob.y > low + 0.1)
		);
	}

	#[test]
	fn resting_wax_is_colder() {
		let afloat = LavaLamp::default();
		let resting = LavaLamp::resting();
		assert!(resting.hotness(0.5) < afloat.hotness(0.5));
	}

	#[test]
	fn cores_are_more_solid_and_hotter_than_edges() {
		let wax = Hsla {
			h: 0.05,
			s: 0.8,
			l: 0.5,
			a: 1.0,
		};
		let (edge, core) = (
			shade_colour(wax, true, 0),
			shade_colour(wax, true, SHADES - 1),
		);
		assert!(core.a > edge.a);
		assert!(core.l > wax.l, "dark theme: core lighter");
		assert!(
			shade_colour(wax, false, SHADES - 1).l < wax.l,
			"light theme: core darker"
		);
		assert_eq!(core.h, wax.h, "same hue as the theme");
	}

	#[test]
	fn top_shadow_is_darker_than_the_wax() {
		// The bug this guards against: the cover's cool colour can be lighter than the
		// background, so using it as it was made the top glow instead of looking shadowed.
		let cool = Hsla {
			h: 0.6,
			s: 0.7,
			l: 0.6,
			a: 0.7,
		};
		let warm = Hsla { h: 0.05, ..cool };
		let shadow = WaxColours::HotZones { cool, warm }.shadow();
		assert!(shadow.l < cool.l * 0.5, "much darker than the cool colour");
		assert_eq!(shadow.h, cool.h, "keeps the cool tint");
		assert_eq!(shadow.a, 1.0);
		assert!(WaxColours::Accent(warm).shadow().l < warm.l * 0.5);
	}

	#[test]
	fn thicker_wax_is_hotter() {
		let lamp = LavaLamp::default();
		assert!(lamp.hotness(1.0) > lamp.hotness(0.0));
	}

	#[test]
	fn a_lone_blob_is_the_same_colour_on_both_sides() {
		// The bug this guards against: heat spread across the lamp (not centred on each blob)
		// made one side of a blob a different colour from the other.
		let lamp = LavaLamp {
			heat: 0.5,
			..LavaLamp::default()
		};
		let blob = Blob {
			x: 2.0,
			y: 0.6,
			radius_x: 0.25,
			radius_y: 0.3,
		};
		let shade_at = |x: f32, y: f32| hot_shade(lamp.hotness(strength(glow(&[blob], x, y))));
		for step in 1..12 {
			let offset = step as f32 * 0.03;
			assert_eq!(shade_at(2.0 - offset, 0.6), shade_at(2.0 + offset, 0.6));
		}
		assert!(
			shade_at(2.0, 0.6) > shade_at(2.3, 0.6),
			"a hot middle and a cool rim"
		);
	}

	#[test]
	fn a_hot_lamp_has_hotter_wax() {
		let cold = LavaLamp::default();
		let hot = LavaLamp {
			heat: 1.0,
			..LavaLamp::default()
		};
		assert!(hot.hotness(0.3) > cold.hotness(0.3));
	}

	#[test]
	fn hotness_stays_between_zero_and_one() {
		let lamp = LavaLamp {
			heat: 1.0,
			..LavaLamp::default()
		};
		for strength in [0.0, 0.5, 1.0] {
			let hot = lamp.hotness(strength);
			assert!((0.0..=1.0).contains(&hot), "{hot}");
		}
	}

	#[test]
	fn hot_zones_change_the_colours_not_the_characters() {
		let lamp = LavaLamp {
			time: 3.0,
			heat: 0.5,
			..LavaLamp::default()
		};
		let thickness = lamp.rows(80, 12, 6.0, 10.0, Shading::Thickness);
		let hot = lamp.rows(80, 12, 6.0, 10.0, Shading::HotZones);
		for (a, b) in thickness.iter().zip(&hot) {
			assert_eq!(a.text, b.text);
		}
		assert_ne!(thickness, hot);
	}

	#[test]
	fn the_hot_zone_ramp_runs_cool_to_warm_to_a_glowing_core() {
		let cool = Hsla {
			h: 0.7,
			s: 0.8,
			l: 0.4,
			a: 1.0,
		};
		let warm = Hsla {
			h: 0.05,
			s: 0.9,
			l: 0.5,
			a: 1.0,
		};
		let coolest = hot_colour(cool, warm, true, 0);
		assert!((coolest.h - cool.h).abs() < 0.01, "starts at the cool hue");
		assert!(coolest.a < 0.5, "coolest wax is faint");
		let hottest = hot_colour(cool, warm, true, SHADES - 1);
		assert!((hottest.h - warm.h).abs() < 0.01, "ends at the warm hue");
		assert!(hottest.l > warm.l, "dark background: core lighter");
		assert_eq!(hottest.a, 1.0);
		assert!(
			hot_colour(cool, warm, false, SHADES - 1).l < warm.l,
			"light: darker"
		);
	}

	#[test]
	fn hot_shades_cover_the_whole_range() {
		assert_eq!(hot_shade(0.0), 0);
		assert_eq!(hot_shade(1.0), SHADES - 1);
		assert_eq!(hot_shade(5.0), SHADES - 1);
	}

	#[test]
	fn dimmed_moves_towards_the_background() {
		let warm = Hsla {
			h: 0.0,
			s: 1.0,
			l: 0.5,
			a: 1.0,
		};
		let dimmed = dimmed(warm, gpui::black());
		assert!(dimmed.l < warm.l && dimmed.l > 0.0);
	}
}
