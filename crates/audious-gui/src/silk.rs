//! The silk of the Lines and Ribbons visualizers: see-through cloths woven from fine threads,
//! sweeping through 3D space and plucked by the music. (The scene around them, the colors and
//! the particles are in [`crate::lines`].)
//!
//! The idea comes from the PS3's background wave, which its music player used too: not a few
//! separate lines, but one broad, smoothly curved sheet with hair-fine stripes. Only the idea is
//! borrowed; the shapes, numbers, light and drawing here are our own.
//!
//! **The shape.** A place on a cloth is given by two numbers: `along` (0 at its left end to 1 at
//! its right) and `across` (0 at its front edge to 1 at its back). [`Cloth::place`] turns those
//! into a point in the 3D world: a long sweeping path that comes closer to the camera, a slow
//! twist, and folds rolling through the width. The camera then turns that into a point on
//! screen, where closer things are bigger.
//!
//! **The light.** Like real silk, a cloth is nearly clear seen face on and bright seen from the
//! side, and it shines where it mirrors the light into the camera (see [`Cloth::shine`]). Where it folds
//! over, its threads bunch together and add up, which draws the bright creases by itself.
//!
//! **The music.** Every frequency band has a springy string running along the cloth (see
//! [`Strings`]), bass at the front edge to treble at the back. The strings are held at one spot
//! ([`PLUCK`]), which moves with the sound being heard right now, and the waves run outwards from
//! there and off the ends (see [`Strings::step`]). So a beat always shows at that spot first, and never before it is heard. Ribbons shares
//! the bands out: bass, middle and treble each get a ribbon.
//!
//! **Drawing it.** Between two neighbouring threads lies a strip of cloth, drawn in pieces
//! ([`PIECE`]) that each fade smoothly from the brightness at one end to that at the other.
//! All of it is drawn by the GPU as paths; only the points are worked out here.

use std::f32::consts::PI;
use std::time::Duration;

use crate::canyon::{lerp, smoothstep};
use crate::lava_lamp::mix;
use crate::lines::{LinesColors, View};

use gpui::{
	Bounds, Hsla, PathBuilder, Pixels, Point, Window, fill, linear_color_stop, linear_gradient,
	point, px, size,
};

/// How many frequency bands the music is split into, one string each.
pub const SILK_BANDS: usize = 12;
/// Points along each string.
const POINTS: usize = 65;
/// The strings move in fixed steps of this long (seconds), so they behave the same at any frame
/// rate; after a long stall at most `MAX_CATCH_UP` steps are made up, and the rest skipped.
const STEP: f32 = 1.0 / 120.0;
const MAX_CATCH_UP: u32 = 120;
/// How hard each point of a string is pulled towards its neighbours (which carries waves along
/// it, here from the middle to an end in about a second), how hard back to rest, and how quickly
/// its waves lose their energy.
const TENSION: f32 = 900.0;
const SPRING_BACK: f32 = 9.0;
const DAMPING: f32 = 2.2;
/// Where along the cloth the sound enters (0 the left end, 1 the right), how many points either
/// side are held there, and how firmly (the share of the way to the sound per step).
const PLUCK: f32 = 0.64;
const HOLD_WIDTH: f32 = 2.6;
const HOLD: f32 = 0.5;
/// How many decibels above or below its usual level a band has to be to move its string all the
/// way, and how long "usual" looks back. Comparing with the song itself makes quiet and loud
/// songs move alike.
const CONTRAST_DB: f32 = 9.0;
const AVERAGE_TIME: Duration = Duration::from_secs(4);
/// Bands below the first level (decibels) don't move their string at all; from the second they
/// move it fully.
const PRESENCE_DB: (f32, f32) = (-75.0, -55.0);
/// How quickly a string's held spot follows its band: at once on a beat, gently afterwards.
const RISE: Duration = Duration::from_millis(20);
const FALL: Duration = Duration::from_millis(200);
/// Strings that move less than this count as still.
const STILL: f32 = 0.01;

/// Points worked out along each thread, and how many of them make one piece of it. Must divide
/// evenly, and a piece must be an even number of points (see [`smooth_run`]).
const COLUMNS: usize = 72;
const PIECE: usize = 6;
const _: () = assert!(COLUMNS.is_multiple_of(PIECE) && PIECE.is_multiple_of(2));
/// How far past the edges of the view a cloth's ends reach (1 would stop right at them).
pub const REACH: f32 = 1.4;
/// Where the light comes from (to the right, up, away from the camera), and how small and sharp
/// its reflection is.
const LIGHT: [f32; 3] = [0.35, 0.85, -0.4];
const SHARPNESS: i32 = 22;
/// How visible the cloth itself is: at rest, and how much more seen from the side, in the
/// light's reflection and lit by the music.
const BODY: [f32; 4] = [0.05, 0.36, 0.42, 0.2];
/// The same for its threads.
const THREAD: [f32; 4] = [0.1, 0.32, 0.4, 0.45];
/// The front edge is this much bolder and wider than the other threads.
const FRONT_EDGE: (f32, f32) = (2.0, 1.6);
/// Half a thread's width in a band 900 pixels high (pixels).
const THREAD_WIDTH: f32 = 0.55;
/// The glow round a cloth: how visible it is at its brightest, how far it reaches (share of the
/// band's height), how it fades with distance (`(share of the reach, share of the brightness)`)
/// and how wide the strips are that it is painted in (pixels).
const GLOW: f32 = 0.2;
const GLOW_REACH: f32 = 0.3;
const GLOW_FADE: [(f32, f32); 5] = [
	(0.0, 1.0),
	(0.2, 0.68),
	(0.45, 0.29),
	(0.72, 0.08),
	(1.0, 0.0),
];
const GLOW_STRIP: f32 = 8.0;

/// A point or direction in the 3D world: right, up, and away from the camera.
type Point3 = [f32; 3];

/// The fixed shape of one cloth. Heights are shares of half the band's height; other distances
/// are world units.
#[derive(Debug, Clone, Copy)]
pub struct Cloth {
	/// How far from the camera its left and right ends are.
	depth: (f32, f32),
	/// How high its left and right ends are.
	height: (f32, f32),
	/// How deep the S-curve of its path is; negative bends the other way.
	curve: f32,
	/// How wide it is.
	width: f32,
	/// How far it is turned out of lying flat, and how far it twists either way (radians).
	turn: f32,
	twist: f32,
	/// How high its long waves and its folds are.
	wave: f32,
	fold: f32,
	/// Shifts its waves along, so no two cloths move alike.
	phase: f32,
	/// How many threads it is woven from.
	threads: usize,
	/// Which part of the music moves it, front edge to back (0 the lowest bass, 1 the highest
	/// treble), and how far.
	bands: (f32, f32),
	lift: f32,
	/// How visible it is.
	alpha: f32,
}

/// Lines' one broad cloth, coming out of the distance and sweeping past the camera.
/// (Our own numbers, like all of these, picked by eye.)
pub const LINES_CLOTH: [Cloth; 1] = [Cloth {
	depth: (7.5, 2.1),
	height: (0.3, -0.16),
	curve: 0.2,
	width: 1.15,
	turn: 0.75,
	twist: 0.75,
	wave: 0.17,
	fold: 0.16,
	phase: 0.0,
	threads: 44,
	bands: (0.0, 1.0),
	lift: 0.5,
	alpha: 1.0,
}];

/// Ribbons' three narrower cloths, nearest first: bass, middle and treble.
pub const RIBBON_CLOTHS: [Cloth; 3] = [
	Cloth {
		depth: (5.0, 2.6),
		height: (-0.45, -0.12),
		curve: 0.16,
		width: 0.62,
		turn: 0.6,
		twist: 0.9,
		wave: 0.17,
		fold: 0.08,
		phase: 0.0,
		threads: 20,
		bands: (0.0, 0.27),
		lift: 0.5,
		alpha: 1.0,
	},
	Cloth {
		depth: (3.6, 5.6),
		height: (0.05, 0.22),
		curve: -0.22,
		width: 0.8,
		turn: 0.2,
		twist: 1.0,
		wave: 0.22,
		fold: 0.1,
		phase: 2.4,
		threads: 18,
		bands: (0.27, 0.64),
		lift: 0.6,
		alpha: 0.85,
	},
	Cloth {
		depth: (8.0, 5.2),
		height: (0.42, -0.1),
		curve: 0.2,
		width: 1.0,
		turn: 0.9,
		twist: 1.1,
		wave: 0.3,
		fold: 0.12,
		phase: 4.6,
		threads: 16,
		bands: (0.64, 1.0),
		lift: 0.7,
		alpha: 0.7,
	},
];

/// The springy strings that carry the music along the cloths, one for each frequency band. Each
/// is a row of little weights joined by springs: a push at one spot runs along it as a wave and
/// dies away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strings {
	/// How far each point is from rest (about -0.5 to 0.5), and how fast it moves (per second).
	place: [[f32; POINTS]; SILK_BANDS],
	speed: [[f32; POINTS]; SILK_BANDS],
	/// Where the music holds each string at [`PLUCK`] right now.
	held: [f32; SILK_BANDS],
	/// Each band's usual level lately (decibels), or `None` before any music.
	usual: Option<[f32; SILK_BANDS]>,
	/// Time not yet worked into the strings (less than one [`STEP`]).
	left: f32,
}

// Written out by hand because Rust only fills in `Default` for arrays of up to 32 items.
impl Default for Strings {
	fn default() -> Self {
		Strings {
			place: [[0.0; POINTS]; SILK_BANDS],
			speed: [[0.0; POINTS]; SILK_BANDS],
			held: [0.0; SILK_BANDS],
			usual: None,
			left: 0.0,
		}
	}
}

impl Strings {
	/// Follow the music: each band at `band_db` (decibels, bass first), or an empty list for
	/// silence, which lets the strings come to rest.
	pub fn listen(&mut self, band_db: &[f32], elapsed: Duration) {
		let targets = match <&[f32; SILK_BANDS]>::try_from(band_db) {
			Ok(bands) => {
				let usual = self.usual.get_or_insert(*bands);
				std::array::from_fn(|i| {
					usual[i] += (bands[i] - usual[i]) * share_of(elapsed, AVERAGE_TIME);
					band_swing(bands[i], usual[i])
				})
			}
			// No music, or not split into our bands.
			Err(_) => [0.0; SILK_BANDS],
		};
		for (held, target) in self.held.iter_mut().zip(targets) {
			let time = if target > *held { RISE } else { FALL };
			*held += (target - *held) * share_of(elapsed, time);
		}
	}

	/// Let the strings swing on by `seconds`.
	pub fn swing(&mut self, seconds: f32) {
		self.left += seconds;
		let mut steps = 0;
		while self.left >= STEP && steps < MAX_CATCH_UP {
			self.step();
			self.left -= STEP;
			steps += 1;
		}
		if steps == MAX_CATCH_UP {
			self.left = 0.0;
		}
	}

	/// Move every string on by one [`STEP`]: each point is pulled towards its neighbours and back
	/// to rest, and slowed a little; the points round [`PLUCK`] are held where the music is.
	fn step(&mut self) {
		let strings = self.place.iter_mut().zip(&mut self.speed).zip(self.held);
		for ((place, speed), held) in strings {
			let before = *place;
			for i in 0..POINTS {
				if i == 0 || i == POINTS - 1 {
					// A loose end would throw every wave back, and a fixed one too. An end that
					// follows its neighbour exactly as fast as waves travel lets them run off, as
					// if the string went on for ever.
					let neighbour = before[if i == 0 { 1 } else { i - 1 }];
					speed[i] = TENSION.sqrt() * (neighbour - before[i]);
				} else {
					let pull = TENSION * (before[i - 1] + before[i + 1] - 2.0 * before[i])
						- SPRING_BACK * before[i]
						- DAMPING * speed[i];
					speed[i] += pull * STEP;
				}
				place[i] = (before[i] + speed[i] * STEP).clamp(-1.0, 1.0);
				let away = (i as f32 - PLUCK * (POINTS - 1) as f32) / HOLD_WIDTH;
				let grip = HOLD * (-away * away).exp();
				place[i] += (held - place[i]) * grip;
				speed[i] *= 1.0 - grip;
			}
		}
	}

	/// How far the music has moved the strings at `along` (0 to 1) in the part of the music
	/// `band` (0 the lowest bass, 1 the highest treble), smoothly in between bands and points.
	fn at(&self, band: f32, along: f32) -> f32 {
		let points = near(along, POINTS);
		near(band, SILK_BANDS)
			.iter()
			.map(|&(band, share)| {
				let string = &self.place[band];
				let on: f32 = points.iter().map(|&(i, share)| share * string[i]).sum();
				share * on
			})
			.sum()
	}

	/// How loud the treble is just now compared with usual (0 to 1), which makes the particles
	/// sparkle.
	pub fn sparkle(&self) -> f32 {
		let treble = &self.held[SILK_BANDS * 2 / 3..];
		(2.0 * treble.iter().sum::<f32>() / treble.len() as f32).clamp(0.0, 1.0)
	}

	/// Whether the strings have come to rest.
	pub fn still(&self) -> bool {
		self.place.iter().flatten().all(|place| place.abs() < STILL)
	}
}

/// The four of `count` evenly spaced points that shape a smooth curve at `along` (0 at the first
/// point, 1 at the last), and each one's share. This is a *cubic B-spline*: a curve without any
/// kinks, in its bend as well as its direction. That matters for the light, which follows which
/// way the cloth faces: joining the points with straight lines would show as faint facets.
fn near(along: f32, count: usize) -> [(usize, f32); 4] {
	let along = along.clamp(0.0, 1.0) * (count - 1) as f32;
	let first = (along as usize).min(count - 2);
	let t = along - first as f32;
	let shares = [
		(1.0 - t).powi(3) / 6.0,
		(3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
		(-3.0 * t * t * t + 3.0 * t * t + 3.0 * t + 1.0) / 6.0,
		t * t * t / 6.0,
	];
	// Past either end the last point counts again.
	std::array::from_fn(|i| ((first + i).saturating_sub(1).min(count - 1), shares[i]))
}

/// The share of the way to a new value covered in `elapsed` by something that takes `time` to get
/// about two thirds of the way there. The same however the frames are timed.
fn share_of(elapsed: Duration, time: Duration) -> f32 {
	1.0 - (-elapsed.as_secs_f32() / time.as_secs_f32()).exp()
}

/// How far a band at `db` moves its string when it is usually at `usual` decibels: 0 at its usual
/// level, up to 0.5 when louder and down to -0.5 when quieter.
fn band_swing(db: f32, usual: f32) -> f32 {
	let swing = ((db - usual) / (2.0 * CONTRAST_DB)).clamp(-0.5, 0.5);
	swing * smoothstep(PRESENCE_DB.0, PRESENCE_DB.1, db)
}

/// A place on a cloth worked out for this frame: where it is on screen, how far away, and how
/// much light it sends to the camera (each 0 to 1).
#[derive(Debug, Clone, Copy)]
struct Weave {
	x: f32,
	y: f32,
	depth: f32,
	/// From being seen from the side.
	edge_on: f32,
	/// From mirroring the light.
	shine: f32,
	/// From the music.
	music: f32,
}

impl Cloth {
	/// Where the cloth is at `along` and `across` (see the module notes) with its music at `lift`
	/// (world units).
	pub fn place(&self, along: f32, across: f32, lift: f32, view: &View) -> Point3 {
		let time = view.time;
		let phase = self.phase;
		let side = REACH * (2.0 * along - 1.0);
		// Wide windows show more waves instead of the same ones stretched flat.
		let a = side * view.frame.waves;
		let q = across - 0.5;
		// Shares of a distance shrink evenly to the eye when they are multiplied, not added.
		let (left, right) = self.depth;
		let depth = left * (right / left).powf(smoothstep(0.0, 1.0, along))
			+ 0.25 * (0.21 * time + 2.0 * a + phase).sin();
		let breathing = 0.6 * (0.05 * time).sin();
		let path = lerp(self.height.0, self.height.1, along) * view.frame.rise
			+ self.curve * (PI * side / REACH + breathing).sin();
		let waves = 0.6 * (1.7 * a - 0.38 * time + phase + 1.1 * q).sin()
			+ 0.4 * (3.1 * a + 0.27 * time + 1.7 * phase - 1.6 * q).sin();
		let height = path + self.wave * (0.8 + 0.4 * view.energy) * waves;
		let turn = self.turn
			+ self.twist * (1.15 * a + 0.17 * time + 0.5 * phase).sin()
			+ 0.35 * (2.3 * a - 0.23 * time + phase).sin();
		let fold = self.fold
			* ((5.2 * q + 1.9 * a - 0.31 * time + phase).sin()
				+ 0.5 * (9.0 * q - 2.6 * a + 0.42 * time + 2.0 * phase).sin());
		let (up, away) = turn.sin_cos();
		let from_middle = self.width * view.frame.size * q;
		// A flat strip's larger cloth is only larger up and down, or it would bulge at the camera.
		let deep = self.width * view.frame.size.min(1.0) * q;
		let ahead = depth + deep * away + 0.5 * fold * up;
		[
			// Measured at its final distance, so every thread steps evenly across the screen: it
			// can't double back, and its ends stay outside the view.
			side * view.half_width * ahead,
			height * view.half_height * depth
				+ from_middle * up
				+ (fold + lift) * view.frame.size * (0.45 + 0.55 * away.abs()),
			ahead,
		]
	}

	/// How far the music moves the cloth at `along` and `across`: its strings there, in
	/// `(-0.5 to 0.5)`, already weakened when the music is quiet.
	fn heard(&self, along: f32, across: f32, view: &View, strings: &Strings) -> f32 {
		let band = lerp(self.bands.0, self.bands.1, across);
		(0.35 + 0.65 * view.energy) * strings.at(band, along)
	}

	/// The whole cloth for this frame, on screen and lit: a list of threads, front to back, each
	/// a list of its points, left to right.
	fn weave(&self, view: &View, strings: &Strings) -> Vec<Vec<Weave>> {
		// Every point's place, and how far the music has moved it.
		let grid: Vec<Vec<(Point3, f32)>> = (0..=self.threads)
			.map(|thread| {
				let across = thread as f32 / self.threads as f32;
				let points = (0..=COLUMNS).map(|column| {
					let along = column as f32 / COLUMNS as f32;
					let heard = self.heard(along, across, view, strings);
					(self.place(along, across, self.lift * heard, view), heard)
				});
				points.collect()
			})
			.collect();
		let lit = |thread: usize, column: usize| {
			let (place, heard) = grid[thread][column];
			// The neighbours on all sides span the surface here, so what is square to both
			// directions is the way the cloth faces.
			let left = grid[thread][column.saturating_sub(1)].0;
			let right = grid[thread][(column + 1).min(COLUMNS)].0;
			let front = grid[thread.saturating_sub(1)][column].0;
			let back = grid[(thread + 1).min(self.threads)][column].0;
			let faces = facing(minus(right, left), minus(back, front));
			let (edge_on, shine) = shine(faces, view.towards_camera(place));
			let (x, y) = view.on_screen(place);
			Weave {
				x,
				y,
				depth: place[2],
				edge_on,
				shine,
				music: (2.0 * heard).max(0.0),
			}
		};
		(0..=self.threads)
			.map(|thread| (0..=COLUMNS).map(|column| lit(thread, column)).collect())
			.collect()
	}

	/// How visible something on the cloth is at `depth`: fainter further away.
	fn visible(&self, depth: f32) -> f32 {
		self.alpha * (1.15 - 0.085 * (depth - 2.0)).clamp(0.45, 1.1)
	}
}

/// How much light a surface facing `facing` sends `to_camera` (both one unit long): how edge-on
/// it is seen, and how directly it mirrors [`LIGHT`] (each 0 to 1). Silk is the same on both
/// sides, hence the `abs`.
fn shine(facing: Point3, to_camera: Point3) -> (f32, f32) {
	let edge_on = (1.0 - dot(facing, to_camera).abs()).clamp(0.0, 1.0).powi(3);
	// A surface mirrors the light into the camera when it faces halfway between the two.
	let light = unit_long(LIGHT);
	let halfway = unit_long(std::array::from_fn(|i| light[i] + to_camera[i]));
	let shine = dot(facing, halfway).abs().min(1.0).powi(SHARPNESS);
	(edge_on, shine)
}

fn minus(a: Point3, b: Point3) -> Point3 {
	std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: Point3, b: Point3) -> f32 {
	a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `a` made one unit long, keeping its direction.
pub fn unit_long(a: Point3) -> Point3 {
	let long = dot(a, a).sqrt().max(1e-6);
	a.map(|part| part / long)
}

/// The direction square to both `a` and `b` (their cross product), one unit long.
fn facing(a: Point3, b: Point3) -> Point3 {
	unit_long([
		a[1] * b[2] - a[2] * b[1],
		a[2] * b[0] - a[0] * b[2],
		a[0] * b[1] - a[1] * b[0],
	])
}

/// How visible `weave` is, from the four shares in `parts` (see [`BODY`]).
fn lit(weave: &Weave, parts: [f32; 4], energy: f32) -> f32 {
	parts[0] + parts[1] * weave.edge_on + parts[2] * weave.shine + parts[3] * weave.music * energy
}

/// Paint `cloth`: first the glow round it, then its strips and threads from back to front.
pub fn paint_cloth(
	cloth: &Cloth,
	strings: &Strings,
	view: &View,
	colors: LinesColors,
	window: &mut Window,
) {
	let threads = cloth.weave(view, strings);
	// The glow is all rectangles, so it goes in a layer of its own: GPUI then keeps it from
	// mixing with the paths, which would make the GPU switch back and forth.
	window.paint_layer(|window| paint_glow(cloth, &threads, view, colors, window));

	let line = colors.line();
	let highlight = colors.highlight();
	for thread in (0..cloth.threads).rev() {
		let (this, next) = (&threads[thread], &threads[thread + 1]);
		let across = (thread as f32 + 0.5) / cloth.threads as f32;
		// The cloth thins out towards both edges.
		let edges = smoothstep(0.0, 0.1, across) * smoothstep(0.0, 0.1, 1.0 - across);
		let (bolder, wider) = if thread == 0 { FRONT_EDGE } else { (1.0, 1.0) };
		let body = |weave: &Weave| {
			let alpha = lit(weave, BODY, view.energy) * cloth.visible(weave.depth);
			let color = mix(colors.sheet(weave.edge_on), highlight, weave.shine);
			color.opacity((alpha * (0.45 + 0.55 * edges)).min(0.85))
		};
		let strand = |weave: &Weave| {
			let alpha = lit(weave, THREAD, view.energy) * cloth.visible(weave.depth) * bolder;
			let color = mix(line, highlight, (weave.shine + 0.6 * weave.music).min(1.0));
			color.opacity(alpha.min(0.95))
		};
		let half = |weave: &Weave| {
			let near = (2.6 / weave.depth).clamp(0.5, 1.5);
			(THREAD_WIDTH * wider * near * view.frame.pixels).max(0.4)
		};
		for from in (0..COLUMNS).step_by(PIECE) {
			let (this, next) = (&this[from..=from + PIECE], &next[from..=from + PIECE]);
			if !view.shows(this[0].x.min(next[0].x), this[PIECE].x.max(next[PIECE].x)) {
				continue;
			}
			let upper = this.iter().map(|w| spot(w.x, w.y));
			let lower = next.iter().map(|w| spot(w.x, w.y));
			let ends = (body(&this[0]), body(&this[PIECE]));
			paint_strip(upper.collect(), lower.collect(), ends, window);
			let upper = this.iter().map(|w| spot(w.x, w.y - half(w)));
			let lower = this.iter().map(|w| spot(w.x, w.y + half(w)));
			let ends = (strand(&this[0]), strand(&this[PIECE]));
			paint_strip(upper.collect(), lower.collect(), ends, window);
		}
	}
}

fn spot(x: f32, y: f32) -> Point<Pixels> {
	point(px(x), px(y))
}

/// Fill the area between `upper` and `lower` (both from left to right), fading from the first
/// color of `ends` at its left to the second at its right.
fn paint_strip(
	upper: Vec<Point<Pixels>>,
	mut lower: Vec<Point<Pixels>>,
	ends: (Hsla, Hsla),
	window: &mut Window,
) {
	lower.reverse();
	let mut path = PathBuilder::fill();
	path.move_to(upper[0]);
	smooth_run(&mut path, &upper);
	path.line_to(lower[0]);
	smooth_run(&mut path, &lower);
	path.close();
	// Building only fails for a broken shape; then there's nothing to draw.
	if let Ok(path) = path.build() {
		// An angle of 90 runs the gradient to the right.
		let fade = linear_gradient(
			90.0,
			linear_color_stop(ends.0, 0.0),
			linear_color_stop(ends.1, 1.0),
		);
		window.paint_path(path, fade);
	}
}

/// Carry `path` on along `points` (an odd number of them, starting where the path is) in smooth
/// curves: one for every two steps, bent so that it goes through the point in between.
fn smooth_run(path: &mut PathBuilder, points: &[Point<Pixels>]) {
	for i in (2..points.len()).step_by(2) {
		let (from, through, to) = (points[i - 2], points[i - 1], points[i]);
		let bend = point(
			through.x * 2.0 - (from.x + to.x) / 2.0,
			through.y * 2.0 - (from.y + to.y) / 2.0,
		);
		path.curve_to(to, bend);
	}
}

/// The middle of the light at one place along the cloth: where it is on screen, how strong, and
/// how far it spills (share of the usual reach).
#[derive(Debug, Clone, Copy)]
struct Beam {
	x: f32,
	y: f32,
	strength: f32,
	reach: f32,
}

/// The light of all the `threads` of `cloth` at column `i` taken together.
fn beam(cloth: &Cloth, threads: &[Vec<Weave>], i: usize, energy: f32) -> Beam {
	let (mut total, mut x, mut y, mut depth, mut music) = (0.0, 0.0, 0.0, 0.0, 0.0f32);
	for weave in threads.iter().map(|thread| &thread[i]) {
		// A little for every thread, so there is always a middle.
		let light = weave.edge_on + weave.shine + 0.05;
		total += light;
		x += light * weave.x;
		y += light * weave.y;
		depth += light * weave.depth;
		music = music.max(weave.music);
	}
	let depth = depth / total;
	let light = 1.3 * total / threads.len() as f32 + 0.5 * music * energy;
	Beam {
		x: x / total,
		y: y / total,
		strength: light.min(1.0) * cloth.visible(depth),
		reach: (3.2 / depth).clamp(0.5, 1.4),
	}
}

/// Paint the light spilling off `cloth` into the air: upright strips side by side, each fading out
/// above and below the brightest place there. (Laying hundreds of soft, faint discs on top of each
/// other instead leaves rings, because every faint layer is rounded to the screen's 256 steps.)
fn paint_glow(
	cloth: &Cloth,
	threads: &[Vec<Weave>],
	view: &View,
	colors: LinesColors,
	window: &mut Window,
) {
	let beams: Vec<Beam> = (0..=COLUMNS)
		.map(|i| beam(cloth, threads, i, view.energy))
		.collect();
	let (left, width) = view.across();
	let strips = ((width / GLOW_STRIP) as usize).clamp(24, 200);
	// Whole pixels, so neighbouring strips neither overlap nor leave a gap.
	let border = |strip: usize| (left + width * strip as f32 / strips as f32).round();
	let mut next = 1;
	for strip in 0..strips {
		let (x0, x1) = (border(strip), border(strip + 1));
		let middle = (x0 + x1) / 2.0;
		while next < COLUMNS && beams[next].x < middle {
			next += 1;
		}
		let (a, b) = (beams[next - 1], beams[next]);
		let share = ((middle - a.x) / (b.x - a.x).max(0.01)).clamp(0.0, 1.0);
		let y = lerp(a.y, b.y, share).round();
		let reach = lerp(a.reach, b.reach, share) * GLOW_REACH * view.frame.glow;
		let alpha = GLOW * lerp(a.strength, b.strength, share) * (0.55 + 0.6 * view.energy);
		for pair in GLOW_FADE.windows(2) {
			let ((from, bright), (to, dim)) = (pair[0], pair[1]);
			let (from, to) = ((reach * from).round(), (reach * to).round());
			if to <= from {
				continue;
			}
			let band = size(px(x1 - x0), px(to - from));
			// Angles of 0 and 180 run a gradient upwards and downwards.
			for (top, angle) in [(y - to, 0.0), (y + from, 180.0)] {
				let fade = linear_gradient(
					angle,
					linear_color_stop(colors.line().opacity(alpha * bright), 0.0),
					linear_color_stop(colors.line().opacity(alpha * dim), 1.0),
				);
				window.paint_quad(fill(Bounds::new(spot(x0, top), band), fade));
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::lines::LinesScene;
	use crate::state::Transport;

	const FRAME: Duration = Duration::from_millis(16);
	/// Bands from a tall, narrow one to a flat strip.
	const SHAPES: [(f32, f32); 5] = [
		(600.0, 1400.0),
		(656.0, 550.0),
		(1600.0, 900.0),
		(2000.0, 300.0),
		(2000.0, 120.0),
	];

	fn cloths() -> impl Iterator<Item = Cloth> {
		LINES_CLOTH.into_iter().chain(RIBBON_CLOTHS)
	}

	/// Strings that have heard `before` for five seconds, then `now` for `time`.
	fn after(before: f32, now: f32, time: Duration) -> Strings {
		let mut strings = Strings::default();
		let mut hear = |db: f32, time: Duration| {
			for _ in 0..time.as_millis() / FRAME.as_millis() {
				strings.listen(&[db; SILK_BANDS], FRAME);
				strings.swing(FRAME.as_secs_f32());
			}
		};
		hear(before, Duration::from_secs(5));
		hear(now, time);
		strings
	}

	#[test]
	fn a_beat_shows_where_the_sound_enters_first_and_then_runs_outwards() {
		let soon = after(-30.0, -15.0, Duration::from_millis(80));
		assert!(soon.at(0.5, PLUCK) > 0.3, "{}", soon.at(0.5, PLUCK));
		assert!(soon.at(0.5, 0.0).abs() < 0.01 && soon.at(0.5, 1.0).abs() < 0.02);
		let later = after(-30.0, -15.0, Duration::from_millis(1400));
		assert!(later.at(0.5, 0.1).abs() > 0.03, "{}", later.at(0.5, 0.1));
	}

	#[test]
	fn waves_run_off_the_ends_instead_of_coming_back() {
		let mut strings = Strings::default();
		// A bump between the plucked spot and the right end: half of it runs each way.
		for (i, place) in strings.place[0].iter_mut().enumerate() {
			*place = (-((i as f32 - 52.0) / 3.0).powi(2)).exp();
		}
		// Watch a spot near the end while the bump passes, and then while it would come back. A
		// loose end sends back a bump on the same side, so only that side counts: the dip there
		// afterwards is the other half, turned over by the plucked spot.
		let mut highest = |seconds: f32| {
			let mut highest = 0.0f32;
			for _ in 0..(seconds / STEP) as usize {
				strings.step();
				highest = highest.max(strings.place[0][60]);
			}
			highest
		};
		let passing = highest(0.45);
		let after = highest(0.25);
		assert!(passing > 0.25, "{passing}");
		assert!(after < 0.05 * passing, "{after} after {passing}");
	}

	#[test]
	fn the_cloth_curves_smoothly_between_the_points_of_its_strings() {
		// The four shares always make a whole.
		for i in 0..=100 {
			let total: f32 = near(i as f32 / 100.0, POINTS).iter().map(|n| n.1).sum();
			assert!((total - 1.0).abs() < 1e-5);
		}
		// One lifted point: the slope may only change a little at a time, along and across.
		let mut strings = Strings::default();
		strings.place[5][30] = 1.0;
		let smooth = |at: &dyn Fn(f32) -> f32| {
			let slopes: Vec<f32> = (0..200)
				.map(|i| (at((i + 1) as f32 / 20.0) - at(i as f32 / 20.0)) * 20.0)
				.collect();
			slopes
				.windows(2)
				.all(|pair| (pair[1] - pair[0]).abs() < 0.11)
		};
		let points = (POINTS - 1) as f32;
		let bands = (SILK_BANDS - 1) as f32;
		assert!(smooth(&|x| strings.at(5.0 / bands, (25.0 + x) / points)));
		assert!(smooth(&|x| strings.at(x / bands, 30.0 / points)));
	}

	#[test]
	fn quiet_and_loud_songs_move_the_silk_alike() {
		let time = Duration::from_millis(200);
		let quiet = after(-45.0, -35.0, time).at(0.3, PLUCK);
		let loud = after(-20.0, -10.0, time).at(0.3, PLUCK);
		assert!((quiet - loud).abs() < 0.01, "{quiet} {loud}");
		// A band dropping below its usual level pulls the other way.
		assert!(after(-20.0, -30.0, time).at(0.3, PLUCK) < -0.1);
	}

	#[test]
	fn what_is_too_quiet_to_hear_moves_nothing() {
		assert!(after(-90.0, -76.0, Duration::from_millis(300)).still());
	}

	#[test]
	fn the_strings_stay_near_rest_in_wild_music() {
		let mut strings = Strings::default();
		for i in 0..4000 {
			let db = if i / 9 % 2 == 0 { -5.0 } else { -50.0 };
			strings.listen(&[db; SILK_BANDS], FRAME);
			strings.swing(FRAME.as_secs_f32());
			assert!(strings.place.iter().flatten().all(|p| p.abs() <= 0.9));
		}
	}

	#[test]
	fn ribbons_share_out_the_whole_of_the_music() {
		assert_eq!(LINES_CLOTH[0].bands, (0.0, 1.0));
		assert_eq!(RIBBON_CLOTHS[0].bands.0, 0.0);
		assert_eq!(RIBBON_CLOTHS[2].bands.1, 1.0);
		for pair in RIBBON_CLOTHS.windows(2) {
			assert_eq!(pair[0].bands.1, pair[1].bands.0);
		}
	}

	/// Check every cloth in every shape of band, over ten minutes of the scene, with `check`
	/// given each thread's points on screen, left to right, and the band's size.
	fn every_thread(check: impl Fn(&[Weave], (f32, f32))) {
		let mut scene = LinesScene::default();
		let strings = after(-30.0, -15.0, Duration::from_millis(300));
		for _ in 0..60 {
			scene.advance(Duration::from_secs(10), Transport::Playing, 1.0, &[]);
			for (width, height) in SHAPES {
				let view = View::for_band(0.0, 0.0, width, height, &scene);
				for cloth in cloths() {
					for thread in cloth.weave(&view, &strings) {
						check(&thread, (width, height));
					}
				}
			}
		}
	}

	#[test]
	fn the_ends_reach_past_both_edges_of_any_band() {
		every_thread(|thread, (width, height)| {
			let (first, last) = (thread[0].x, thread[COLUMNS].x);
			assert!(
				first < 0.0 && last > width,
				"{first} to {last} in {width}x{height}"
			);
		});
	}

	#[test]
	fn threads_never_double_back_or_come_too_close() {
		every_thread(|thread, shape| {
			assert!(
				thread.windows(2).all(|pair| pair[1].x > pair[0].x),
				"doubles back in {shape:?}"
			);
			assert!(thread.iter().all(|weave| weave.depth > 1.0));
		});
	}

	#[test]
	fn some_of_every_thread_can_be_seen() {
		every_thread(|thread, (width, height)| {
			let seen = thread
				.iter()
				.filter(|w| (0.0..width).contains(&w.x) && (0.0..height).contains(&w.y))
				.count();
			assert!(seen > COLUMNS / 4, "{seen} in {width}x{height}");
		});
	}

	#[test]
	fn silk_is_brighter_seen_from_the_side_and_where_it_mirrors_the_light() {
		let to_camera = [0.0, 0.0, -1.0];
		let (face_on, _) = shine([0.0, 0.0, 1.0], to_camera);
		let (from_the_side, _) = shine([0.0, 1.0, 0.0], to_camera);
		assert!(face_on < 0.01 && from_the_side > 0.99);
		let light = unit_long(LIGHT);
		let halfway = unit_long([light[0], light[1], light[2] - 1.0]);
		assert!(shine(halfway, to_camera).1 > 0.99);
		// Both sides of the silk shine alike.
		assert_eq!(
			shine(halfway, to_camera),
			shine(halfway.map(|x| -x), to_camera)
		);
	}
}
