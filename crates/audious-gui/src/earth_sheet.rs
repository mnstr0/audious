//! Paints a smoothly changing sheet of color as a patchwork of small squares.
//!
//! GPUI can fill a square with one gradient from color to color, in any direction. A picture
//! that changes smoothly looks, close up, like exactly that. So the sheet starts as large
//! squares, and any square whose gradient would be visibly wrong is cut in four, and again,
//! down to a few pixels where there is fine detail (the edge of the air, a wisp of cloud).
//! Empty space costs next to nothing, and no two squares overlap, so see-through colors come
//! out exactly as asked.
//!
//! **In motion.** Working out a sheet is too slow to do for every frame, and one kept for a few
//! frames would stand still and then jump. So a sheet is worked out for a short stretch of time:
//! every square has its colors at the start and at the end of it, and each frame mixes the two.
//! What a sheet shows moves less than a square in that time, so the mix glides along with it.

use std::cell::Cell;
use std::{mem, thread};

use gpui::{
	Background, Bounds, Hsla, Pixels, Rgba, Window, fill, linear_color_stop, linear_gradient,
	point, px, size,
};

/// The colour of the sheet at one place: red, green and blue *times* opacity, then opacity, each
/// 0 to 1. (Mixing see-through colors is only right in this form.)
pub type Ink = [f32; 4];

/// The first squares are this many of the smallest across.
const LARGEST: usize = 16;
/// Squares up to this big (in smallest squares) lie where the colors are busy, which hides small
/// steps between them.
const BUSY: usize = 2;
/// How far apart the places are at which a square's gradient is checked (in smallest squares).
const CLOSE: usize = 2;
/// How far off a square's gradient may be anywhere before the square is cut up (0 to 1; a
/// screen's own steps are 0.004).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerance {
	/// In the dark, where the eye notices most, and in the brightest places.
	pub dark: f32,
	pub bright: f32,
}

impl Tolerance {
	/// How far off a square may be that is `light` (0 black to 1 white).
	fn at(self, light: f32) -> f32 {
		self.dark + (self.bright - self.dark) * light
	}
}

/// A sheet cut up into its squares, ready to paint. Working one out is the slow part, so it can
/// be kept and painted again.
#[derive(Default)]
pub struct Sheet {
	bands: Vec<Band>,
}

/// A band of a sheet, worked out on one thread. It keeps the lists that takes, to fill
/// them again next time: asking for that much memory many times a second, on several threads,
/// makes the program's memory grow.
#[derive(Default)]
struct Band {
	squares: Vec<(Bounds<Pixels>, Moving)>,
	/// The grid as first cut into squares.
	cuts: Vec<Square>,
	/// The colors at the grid's corners half way through the sheet's time, as far as known.
	known: Vec<Cell<Option<Ink>>>,
	/// The colors there at the start and at the end.
	known_ends: Vec<Cell<Option<[Ink; 2]>>>,
}

/// A square's gradient at the start and at the end of its sheet's stretch of time. Both run the
/// same way, so that a mix of them is a gradient as well.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Moving {
	start: Blend,
	end: Blend,
}

impl Moving {
	/// The gradients for a square whose corners have the colors `start`, and later `end`.
	fn new([start, end]: [[Ink; 4]; 2]) -> Self {
		let mean = |k: usize| mixed_ink(start[k], end[k], 0.5);
		let angle = Blend::new([mean(0), mean(1), mean(2), mean(3)]).angle;
		Moving {
			start: Blend::along(angle, start),
			end: Blend::along(angle, end),
		}
	}

	/// The most the gradients differ from the colors at the square's corners, which are `ends` at
	/// the start and at the end.
	fn off_corners(self, [start, end]: [[Ink; 4]; 2]) -> f32 {
		self.start.off_corners(start).max(self.end.off_corners(end))
	}

	/// The most they differ from the colors in the square's middle, which are `start` and `end`.
	fn off_middle(self, [start, end]: [Ink; 2]) -> f32 {
		let middle = (0.0, 0.0);
		self.start
			.off_by(middle, start)
			.max(self.end.off_by(middle, end))
	}

	/// The gradient `share` (0 to 1) of the way from the start to the end.
	fn at(self, share: f32) -> Blend {
		Blend {
			angle: self.start.angle,
			from: mixed_ink(self.start.from, self.end.from, share),
			to: mixed_ink(self.start.to, self.end.to, share),
		}
	}
}

/// The color `share` (0 to 1) of the way from `a` to `b`.
fn mixed_ink(a: Ink, b: Ink, share: f32) -> Ink {
	std::array::from_fn(|k| a[k] + (b[k] - a[k]) * share)
}

/// What a sheet shows over its stretch of time: the color at a place in the window (pixels) at
/// the start, half way (which decides how it is cut into squares) and at the end.
pub struct Inks<F> {
	start: F,
	middle: F,
	end: F,
}

impl<F: Fn(f32, f32) -> Ink> Inks<F> {
	/// The colors at the start, half way and at the end, in that order.
	pub fn over_time([start, middle, end]: [F; 3]) -> Self {
		Inks { start, middle, end }
	}

	/// The colors at `(x, y)` at the start and at the end.
	fn ends(&self, x: f32, y: f32) -> [Ink; 2] {
		[(self.start)(x, y), (self.end)(x, y)]
	}
}

/// The `corners` of a square, each at the start and at the end, sorted by time instead.
fn by_time(corners: [[Ink; 2]; 4]) -> [[Ink; 4]; 2] {
	[0, 1].map(|time| corners.map(|corner| corner[time]))
}

impl Sheet {
	/// The sheet over `bounds` that shows `inks`.
	/// The smallest squares are about `finest` pixels wide, on a screen with `scale` screen
	/// pixels to each of ours. `tolerance` says how exact it has to be.
	pub fn work_out(
		&mut self,
		bounds: Bounds<Pixels>,
		finest: f32,
		scale: f32,
		tolerance: Tolerance,
		inks: Inks<impl Fn(f32, f32) -> Ink + Sync>,
	) {
		// Squares start and end on whole pixels of the screen, so no gaps show between them.
		let step = (finest * scale).round().max(1.0) / scale;
		let left = (f32::from(bounds.origin.x) * scale).floor() / scale;
		let top = (f32::from(bounds.origin.y) * scale).floor() / scale;
		let across = (f32::from(bounds.size.width) / step).ceil() as usize + 1;
		let down = (f32::from(bounds.size.height) / step).ceil() as usize + 1;
		let columns = across.next_multiple_of(LARGEST) + 1;
		let rows = down.next_multiple_of(LARGEST) + 1;
		// The sheet is worked out in bands on several threads, as it is a lot of work for one
		// frame. Each thread gets thin bands from all over the picture, as some parts are empty
		// space and others full of clouds: with one thick band each, some would soon be idle.
		let blocks = rows / LARGEST;
		let threads = thread::available_parallelism().map_or(1, |cores| cores.get() / 2);
		let threads = threads.clamp(1, MOST_THREADS);
		let band = blocks.div_ceil(threads * BANDS_EACH).max(1);
		let inks = &inks;
		let firsts = (0..blocks).step_by(band);
		self.bands.resize_with(firsts.len(), Band::default);
		let mut shares: Vec<Vec<(Grid, &mut Band)>> = Vec::new();
		shares.resize_with(threads, Vec::new);
		for (k, (first, kept)) in firsts.zip(&mut self.bands).enumerate() {
			let last = (first + band).min(blocks);
			let grid = Grid {
				left,
				top: top + (first * LARGEST) as f32 * step,
				step,
				columns,
				rows: (last - first) * LARGEST + 1,
			};
			shares[k % threads].push((grid, kept));
		}
		// Threads in a scope all end before it does, so they may borrow `inks` and the bands.
		thread::scope(|scope| {
			for share in shares {
				scope.spawn(move || {
					for (grid, kept) in share {
						kept.work_out(grid, tolerance, scale, inks);
					}
				});
			}
		});
	}

	/// Paint it as it is `share` (0 to 1) of the way through its stretch of time, in a layer of
	/// its own, which tells GPUI that no two squares overlap.
	pub fn paint(&self, share: f32, window: &mut Window) {
		window.paint_layer(|window| {
			for (area, moving) in self.bands.iter().flat_map(|band| &band.squares) {
				window.paint_quad(fill(*area, moving.at(share).background()));
			}
		});
	}
}

impl Band {
	/// Make it the part of the sheet over `grid`.
	fn work_out(
		&mut self,
		grid: Grid,
		tolerance: Tolerance,
		scale: f32,
		inks: &Inks<impl Fn(f32, f32) -> Ink>,
	) {
		let ink = &inks.middle;
		let ends = |x: f32, y: f32| inks.ends(x, y);
		let Grid {
			left,
			top,
			step,
			columns,
			rows,
		} = grid;
		// Neighboring squares share corners, so each corner's color is kept once worked out.
		// The lists are taken out while they are in use, and put back at the end.
		let mut known = mem::take(&mut self.known);
		known.clear();
		known.resize(columns * rows, Cell::new(None));
		let place = |column: i32, row: i32| (left + column as f32 * step, top + row as f32 * step);
		let at = |column: usize, row: usize| -> Ink {
			let cell = &known[row * columns + column];
			cell.get().unwrap_or_else(|| {
				let color = ink(left + column as f32 * step, top + row as f32 * step);
				cell.set(Some(color));
				color
			})
		};
		let mut known_ends = mem::take(&mut self.known_ends);
		known_ends.clear();
		known_ends.resize(columns * rows, Cell::new(None));
		let ends_at = |column: usize, row: usize| -> [Ink; 2] {
			let cell = &known_ends[row * columns + column];
			cell.get().unwrap_or_else(|| {
				let colors = ends(left + column as f32 * step, top + row as f32 * step);
				cell.set(Some(colors));
				colors
			})
		};
		let mut cuts = mem::take(&mut self.cuts);
		cuts.clear();
		for row in (0..rows - 1).step_by(LARGEST) {
			for column in (0..columns - 1).step_by(LARGEST) {
				cut(column, row, LARGEST, tolerance, &at, &ends_at, &mut cuts);
			}
		}
		// The same past the edges of the grid too, where nothing is kept.
		let inside = |column: i32, row: i32| {
			let (column, row) = (usize::try_from(column).ok()?, usize::try_from(row).ok()?);
			(column < columns && row < rows).then_some((column, row))
		};
		let anywhere = |column: i32, row: i32| -> Ink {
			inside(column, row).map_or_else(
				|| {
					let (x, y) = place(column, row);
					ink(x, y)
				},
				|(column, row)| at(column, row),
			)
		};
		let ends_anywhere = |column: i32, row: i32| -> [Ink; 2] {
			inside(column, row).map_or_else(
				|| {
					let (x, y) = place(column, row);
					ends(x, y)
				},
				|(column, row)| ends_at(column, row),
			)
		};
		self.squares.clear();
		for square in &cuts {
			let area = Area {
				left: left + square.column as f32 * step,
				top: top + square.row as f32 * step,
				wide: square.size as f32 * step,
				high: square.size as f32 * step,
			};
			let (corners, blend) = (square.corners, square.blend);
			let [start, end] = square_ends(square.column, square.row, square.size, &ends_at);
			let slipped = jumped(corners, start) || jumped(corners, end);
			let edge = || {
				area.crossed(corners, blend, EDGE, ink)
					|| (slipped && area.crossed_at_ends([start, end], EDGE, &ends))
			};
			if square.size == 1 && edge() {
				self.cut_finely(area, EDGE_CUTS, scale, EDGE, ink, &ends);
				continue;
			}
			let light = corners.iter().flat_map(|ink| &ink[..3]).sum::<f32>() / 12.0;
			let allowed = tolerance.at(light).max(BENT);
			// Bigger squares were found to be exact enough when they were cut.
			if square.size > 1 {
				self.add(area, [start, end]);
				continue;
			}
			let outer = OUTER
				.map(|(across, down)| (square.column as i32 + across, square.row as i32 + down));
			let curved = Curved {
				area,
				corners,
				outer: outer.map(|(column, row)| anywhere(column, row)),
			};
			let between = |x: f32, y: f32| curved.at(x, y);
			// On the crest of a soft bump the corners are alike, and only the middle shows it.
			let middle = between(area.left + area.wide / 2.0, area.top + area.high / 2.0);
			let bent =
				blend.off_corners(corners) > allowed || blend.off_by((0.0, 0.0), middle) > allowed;
			if !bent && !slipped {
				self.add(area, [start, end]);
				continue;
			}
			let outer = outer.map(|(column, row)| ends_anywhere(column, row));
			let [curved_start, curved_end] = [(start, 0), (end, 1)].map(|(corners, time)| Curved {
				area,
				corners,
				outer: outer.map(|ends| ends[time]),
			});
			let ends = |x: f32, y: f32| [curved_start.at(x, y), curved_end.at(x, y)];
			if bent || area.crossed_at_ends([start, end], allowed, &ends) {
				self.cut_finely(area, BENT_CUTS, scale, allowed, &between, &ends);
			} else {
				self.add(area, [start, end]);
			}
		}
		self.known = known;
		self.known_ends = known_ends;
		self.cuts = cuts;
	}

	/// Add `area`, whose corners have the colors `ends` at the start and at the end.
	fn add(&mut self, area: Area, ends: [[Ink; 4]; 2]) {
		if !ends.into_iter().any(shows) {
			return;
		}
		let place = point(px(area.left), px(area.top));
		let bounds = Bounds::new(place, size(px(area.wide), px(area.high)));
		self.squares.push((bounds, Moving::new(ends)));
	}

	/// Add `area` in four pieces, `cuts` times over where one gradient is still more than
	/// `allowed` off, cut along whole pixels of the screen. `ink` gives the colors half way through
	/// the sheet's time, and `ends` those at the start and at the end.
	fn cut_finely(
		&mut self,
		area: Area,
		cuts: u32,
		scale: f32,
		allowed: f32,
		ink: &impl Fn(f32, f32) -> Ink,
		ends: &impl Fn(f32, f32) -> [Ink; 2],
	) {
		let half = |length: f32| (length * scale / 2.0).round() / scale;
		let (wide, high) = (half(area.wide), half(area.high));
		for (left, wide) in [(0.0, wide), (wide, area.wide - wide)] {
			for (top, high) in [(0.0, high), (high, area.high - high)] {
				if wide <= 0.0 || high <= 0.0 {
					continue;
				}
				let (left, top) = (area.left + left, area.top + top);
				let places = [
					(left, top),
					(left + wide, top),
					(left, top + high),
					(left + wide, top + high),
				];
				let corners = places.map(|(x, y)| ink(x, y));
				let piece = Area {
					left,
					top,
					wide,
					high,
				};
				let blend = Blend::new(corners);
				let piece_ends = by_time(places.map(|(x, y)| ends(x, y)));
				let off = || {
					piece.crossed(corners, blend, allowed, ink)
						|| piece.crossed_at_ends(piece_ends, allowed, ends)
				};
				if cuts > 1 && off() {
					self.cut_finely(piece, cuts - 1, scale, allowed, ink, ends);
				} else {
					self.add(piece, piece_ends);
				}
			}
		}
	}
}

/// The most threads a sheet is worked out on.
const MOST_THREADS: usize = 4;
/// How many bands of a sheet each thread works out.
const BANDS_EACH: usize = 4;

/// A band of a sheet, as a grid of the smallest squares.
#[derive(Debug, Clone, Copy)]
struct Grid {
	left: f32,
	top: f32,
	/// How wide the smallest squares are (pixels).
	step: f32,
	/// How many corners there are across and down.
	columns: usize,
	rows: usize,
}

/// Where even the smallest square is this far off, a sharp edge crosses it (the night side
/// against bright space), and it is cut up further, `EDGE_CUTS` more times.
const EDGE: f32 = 0.3;
const EDGE_CUTS: u32 = 2;
/// Where a square is further off at its corners or middle than its [`Tolerance`] (or `BENT`,
/// as less costs a lot and can't be seen), its colors bend in a way one gradient can't follow.
/// It is then cut in four, `BENT_CUTS` times over, into a smooth surface through its corners (see [`Curved`]).
/// So squares always meet their neighbors smoothly, and nothing jumps as the picture drifts across them.
const BENT: f32 = 0.006;
const BENT_CUTS: u32 = 1;
/// A corner whose color changes by more than this in half a sheet's time has had a sharp edge
/// slip past it. Clouds and shadows drift far too slowly for that.
const JUMP: f32 = 0.1;

/// One square of the sheet, counted in the smallest squares.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Square {
	column: usize,
	row: usize,
	size: usize,
	corners: [Ink; 4],
	blend: Blend,
}

/// A piece of the window (pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
	left: f32,
	top: f32,
	wide: f32,
	high: f32,
}

impl Area {
	/// The color at `(x, y)` in it, mixed smoothly from its `corners`.
	fn between(self, corners: [Ink; 4], x: f32, y: f32) -> Ink {
		let across = (x - self.left) / self.wide;
		let down = (y - self.top) / self.high;
		let [a, b, c, d] = corners;
		std::array::from_fn(|k| {
			let top = a[k] + (b[k] - a[k]) * across;
			let bottom = c[k] + (d[k] - c[k]) * across;
			top + (bottom - top) * down
		})
	}

	/// Whether its `blend` is more than `allowed` off, going by its `corners` and its middle.
	/// The middle counts because an edge running straight along a side leaves the corners just as
	/// a smooth gradient would.
	fn crossed(
		self,
		corners: [Ink; 4],
		blend: Blend,
		allowed: f32,
		ink: &impl Fn(f32, f32) -> Ink,
	) -> bool {
		if steepest(corners) <= allowed {
			return false;
		}
		blend.off_corners(corners) > allowed || {
			let middle = ink(self.left + self.wide / 2.0, self.top + self.high / 2.0);
			blend.off_by((0.0, 0.0), middle) > allowed
		}
	}

	/// The same for its gradients at the start and at the end, when its corners have the colors
	/// `corners` and any place in it has those `ends` gives.
	fn crossed_at_ends(
		self,
		corners: [[Ink; 4]; 2],
		allowed: f32,
		ends: &impl Fn(f32, f32) -> [Ink; 2],
	) -> bool {
		if corners
			.into_iter()
			.all(|corners| steepest(corners) <= allowed)
		{
			return false;
		}
		let moving = Moving::new(corners);
		moving.off_corners(corners) > allowed || {
			let middle = ends(self.left + self.wide / 2.0, self.top + self.high / 2.0);
			moving.off_middle(middle) > allowed
		}
	}
}

/// The corners next to a square's own, along the lines of its four sides, counted in squares from
/// its top left: left and right of its top, of its bottom, then above and below its left side and
/// its right side.
const OUTER: [(i32, i32); 8] = [
	(-1, 0),
	(2, 0),
	(-1, 1),
	(2, 1),
	(0, -1),
	(0, 2),
	(1, -1),
	(1, 2),
];
/// Where a curve would bend further than this from a straight mix, there is a sharp edge, and the
/// curve would swing out past it.
const MOST_CURVE: f32 = 0.06;

/// The colors in one of the smallest squares as a smooth surface through its corners and those
/// next to them. A straight mix of the four corners alone has a crease along every side, and in
/// bright clouds the creases show as a grid of faint stripes.
struct Curved {
	area: Area,
	corners: [Ink; 4],
	/// The colors at the places [`OUTER`] lists.
	outer: [Ink; 8],
}

impl Curved {
	/// The color at `(x, y)`. Along a side it depends only on the corners in line with that side,
	/// so squares next to each other agree there.
	fn at(&self, x: f32, y: f32) -> Ink {
		let across = (x - self.area.left) / self.area.wide;
		let down = (y - self.area.top) / self.area.high;
		let [a, b, c, d] = self.corners;
		let o = self.outer;
		let top = bend([o[0], a, b, o[1]], across);
		let bottom = bend([o[2], c, d, o[3]], across);
		let left = bend([o[4], a, c, o[5]], down);
		let right = bend([o[6], b, d, o[7]], down);
		let flat = self.area.between(self.corners, x, y);
		std::array::from_fn(|k| {
			let sideways = left[k] + (right[k] - left[k]) * across;
			let downwards = top[k] + (bottom[k] - top[k]) * down;
			(flat[k] + sideways + downwards).clamp(0.0, 1.0)
		})
	}
}

/// How far a smooth curve through four evenly spaced colors lies from the straight line between
/// the middle two, `share` (0 to 1) of the way from one to the other.
fn bend([before, from, to, after]: [Ink; 4], share: f32) -> Ink {
	let left = 1.0 - share;
	let curve: Ink = std::array::from_fn(|k| {
		// How much the line's direction changes at either end.
		let turn_from = 2.0 * from[k] - before[k] - to[k];
		let turn_to = 2.0 * to[k] - from[k] - after[k];
		0.5 * share * left * (left * turn_from + share * turn_to)
	});
	if curve.iter().any(|curve| curve.abs() > MOST_CURVE) {
		return [0.0; 4];
	}
	curve
}

/// Whether the color at any corner of a square jumps between `middle` and `end`, two moments of its
/// sheet's time: a sharp edge has slipped past it.
fn jumped(middle: [Ink; 4], end: [Ink; 4]) -> bool {
	let pairs = middle.as_flattened().iter().zip(end.as_flattened());
	pairs.into_iter().any(|(a, b)| (a - b).abs() > JUMP)
}

/// The most any channel changes between `corners`.
fn steepest(corners: [Ink; 4]) -> f32 {
	(0..4)
		.map(|k| {
			let channel = corners.map(|corner| corner[k]);
			channel.into_iter().fold(0.0, f32::max) - channel.into_iter().fold(1.0, f32::min)
		})
		.fold(0.0, f32::max)
}

/// Whether a square with these `corners` can be seen at all.
fn shows(corners: [Ink; 4]) -> bool {
	corners.iter().any(|ink| ink[3] > 0.002)
}

/// The colors at the corners of the square at `(column, row)`, `size` across, at the start and at
/// the end.
fn square_ends(
	column: usize,
	row: usize,
	size: usize,
	ends_at: &impl Fn(usize, usize) -> [Ink; 2],
) -> [[Ink; 4]; 2] {
	by_time([
		ends_at(column, row),
		ends_at(column + size, row),
		ends_at(column, row + size),
		ends_at(column + size, row + size),
	])
}

/// Add the square at `(column, row)`, `size` across, to `squares`: whole if one gradient will
/// do, otherwise cut in four. `at` gives the colors half way through the sheet's time, and
/// `ends_at` those at the start and at the end.
fn cut(
	column: usize,
	row: usize,
	size: usize,
	tolerance: Tolerance,
	at: &impl Fn(usize, usize) -> Ink,
	ends_at: &impl Fn(usize, usize) -> [Ink; 2],
	squares: &mut Vec<Square>,
) {
	let corners = [
		at(column, row),
		at(column + size, row),
		at(column, row + size),
		at(column + size, row + size),
	];
	let half = size / 2;
	let blend = Blend::new(corners);
	// The smallest squares have no middle of their own.
	let middle = if half == 0 {
		corners[0]
	} else {
		at(column + half, row + half)
	};
	let bright = middle[0].max(middle[1]).max(middle[2]);
	// A step between two big squares shows as a stripe, even where it is bright.
	let bright = if size > BUSY { 0.0 } else { bright };
	let allowed = tolerance.at(bright);
	let shown = blend.shown();
	let whole = half == 0 || {
		let off = |x: usize, y: usize| {
			let place = (x as f32 / size as f32 - 0.5, y as f32 / size as f32 - 0.5);
			shown.off_by(place, at(column + x, row + y)) > allowed
		};
		// Look closely all over it: a wisp of cloud in a big square could hide between places
		// further apart, and would pop up once it drifted onto one of them.
		let places = || (0..=size).step_by(half.min(CLOSE));
		// The globe's edge may slip past a corner between half way and the start or the end. Were
		// the square kept whole, all of it would turn see-through there, and flash.
		let ends_fit = || {
			let ends = square_ends(column, row, size, ends_at);
			if !ends.into_iter().any(|end| jumped(corners, end)) {
				return true;
			}
			let (moving, allowed) = (Moving::new(ends), allowed.max(BENT));
			// The corners alone won't do: past two of them, the edge looks like a smooth change.
			moving.off_corners(ends) <= allowed
				&& moving.off_middle(ends_at(column + half, row + half)) <= allowed
		};
		!places().any(|y| places().any(|x| off(x, y))) && ends_fit()
	};
	if whole {
		squares.push(Square {
			column,
			row,
			size,
			corners,
			blend,
		});
		return;
	}
	for (across, down) in [(0, 0), (half, 0), (0, half), (half, half)] {
		cut(
			column + across,
			row + down,
			half,
			tolerance,
			at,
			ends_at,
			squares,
		);
	}
}

/// A gradient across a square, from one color to another.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Blend {
	/// Which way it runs (radians, clockwise from straight right).
	angle: f32,
	from: Ink,
	to: Ink,
}

impl Blend {
	/// The gradient closest to the colors at a square's `corners` (top left, top right, bottom
	/// left, bottom right).
	fn new(corners: [Ink; 4]) -> Self {
		let [a, b, c, d] = corners;
		// How much each channel changes from left to right and from top to bottom.
		let across: Ink = std::array::from_fn(|k| (b[k] + d[k] - a[k] - c[k]) / 2.0);
		let down: Ink = std::array::from_fn(|k| (c[k] + d[k] - a[k] - b[k]) / 2.0);
		let product = |u: Ink, v: Ink| (0..4).map(|k| u[k] * v[k]).sum::<f32>();
		// The direction in which the channels together change most.
		let angle = 0.5
			* (2.0 * product(across, down)).atan2(product(across, across) - product(down, down));
		Blend::along(angle, corners)
	}

	/// The gradient that runs in direction `angle` and is closest to the colors at the `corners`.
	fn along(angle: f32, corners: [Ink; 4]) -> Self {
		let [a, b, c, d] = corners;
		let across: Ink = std::array::from_fn(|k| (b[k] + d[k] - a[k] - c[k]) / 2.0);
		let down: Ink = std::array::from_fn(|k| (c[k] + d[k] - a[k] - b[k]) / 2.0);
		let (sin, cos) = angle.sin_cos();
		let mean: Ink = std::array::from_fn(|k| (a[k] + b[k] + c[k] + d[k]) / 4.0);
		let half: Ink = std::array::from_fn(|k| (across[k] * cos + down[k] * sin) / 2.0);
		let end = |sign: f32| std::array::from_fn(|k| (mean[k] + sign * half[k]).clamp(0.0, 1.0));
		Blend {
			angle,
			from: end(-1.0),
			to: end(1.0),
		}
	}

	/// The gradient as the graphics card shows it.
	fn shown(self) -> Shown {
		let (from, to) = self.colors();
		Shown {
			direction: self.angle.sin_cos(),
			from,
			to,
		}
	}

	/// The most this gradient differs from the color `wanted` at `place` (see [`Shown::off_by`]).
	fn off_by(self, place: (f32, f32), wanted: Ink) -> f32 {
		self.shown().off_by(place, wanted)
	}

	/// The most it differs from the colors at the `corners`.
	fn off_corners(self, corners: [Ink; 4]) -> f32 {
		let shown = self.shown();
		let places = [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)];
		places
			.into_iter()
			.zip(corners)
			.map(|(place, wanted)| shown.off_by(place, wanted))
			.fold(0.0, f32::max)
	}

	/// The gradient as GPUI draws it.
	fn background(self) -> Background {
		let (from, to) = self.colors();
		if self.plain() {
			return Hsla::from(from).into();
		}
		// GPUI counts a gradient's angle from straight up, clockwise.
		linear_gradient(
			self.angle.to_degrees() + 90.0,
			linear_color_stop(from, 0.0),
			linear_color_stop(to, 1.0),
		)
	}

	/// Both ends as GPUI wants them. An end that is almost clear has hardly any color of its
	/// own to go by, so it takes the other's. Any other end is darkened where its color would
	/// flare up in the middle (see [`without_flare`]).
	fn colors(self) -> (Rgba, Rgba) {
		const CLEAR: f32 = 0.02;
		let (mut from, mut to) = (color(self.from), color(self.to));
		if from.a < CLEAR && to.a > from.a {
			from = Rgba { a: from.a, ..to };
		} else if to.a < CLEAR && from.a > to.a {
			to = Rgba { a: to.a, ..from };
		} else if from.a < to.a {
			from = without_flare(from, to);
		} else {
			to = without_flare(to, from);
		}
		(from, to)
	}

	/// Whether both ends look the same.
	fn plain(self) -> bool {
		self.from
			.iter()
			.zip(self.to)
			.all(|(from, to)| (from - to).abs() < 0.002)
	}
}

/// `ink` as GPUI wants it: the color itself, and its opacity apart.
fn color(ink: Ink) -> Rgba {
	let [r, g, b, a] = ink;
	let whole = a.max(1e-4);
	Rgba {
		r: (r / whole).min(1.0),
		g: (g / whole).min(1.0),
		b: (b / whole).min(1.0),
		a,
	}
}

/// A gradient as the graphics card shows it, worked out once to be compared with many places.
#[derive(Debug, Clone, Copy)]
struct Shown {
	/// Which way it runs (the sine and cosine of its angle).
	direction: (f32, f32),
	from: Rgba,
	to: Rgba,
}

impl Shown {
	/// The most it differs from the color `wanted` at `place` (counted from the square's middle,
	/// its sides at a half), in any channel. The graphics card mixes the plain colors and their
	/// opacity apart, which isn't the same as mixing them multiplied, so this does as it does. It
	/// matters most where a bright cloud meets a dark shadow.
	fn off_by(self, place: (f32, f32), wanted: Ink) -> f32 {
		let ((sin, cos), from, to) = (self.direction, self.from, self.to);
		let along = (place.0 * cos + place.1 * sin + 0.5).clamp(0.0, 1.0);
		let mixed = |from: f32, to: f32| from + (to - from) * along;
		let opacity = mixed(from.a, to.a);
		let shown = [
			mixed(from.r, to.r) * opacity,
			mixed(from.g, to.g) * opacity,
			mixed(from.b, to.b) * opacity,
			opacity,
		];
		shown
			.iter()
			.zip(wanted)
			.map(|(shown, wanted)| (shown - wanted).abs())
			.fold(0.0, f32::max)
	}
}

/// The end `clear` of a gradient, darkened if it needs it, where `solid` is its more solid end.
///
/// The graphics card mixes the ends' plain colors and their opacity apart. A faint glow on
/// something almost clear has a bright plain color, which would show at full strength where the
/// gradient gets more solid. This splits the error evenly between the middle and the clear end,
/// where it can hardly be seen.
fn without_flare(clear: Rgba, solid: Rgba) -> Rgba {
	let opacity = (clear.a + solid.a) / 2.0;
	let darkened = |clear_color: f32, solid_color: f32| {
		let wanted = (clear_color * clear.a + solid_color * solid.a) / 2.0;
		let even = (wanted + clear_color * clear.a - opacity * solid_color / 2.0)
			/ (opacity / 2.0 + clear.a).max(1e-4);
		even.clamp(0.0, clear_color)
	};
	Rgba {
		r: darkened(clear.r, solid.r),
		g: darkened(clear.g, solid.g),
		b: darkened(clear.b, solid.b),
		a: clear.a,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const FINE: Tolerance = Tolerance {
		dark: 0.006,
		bright: 0.02,
	};

	fn picture() -> Bounds<Pixels> {
		Bounds::new(point(px(3.0), px(5.0)), size(px(200.0), px(120.0)))
	}

	/// A sheet that shows `ink` and doesn't change.
	fn still(
		finest: f32,
		scale: f32,
		tolerance: Tolerance,
		ink: impl Fn(f32, f32) -> Ink + Sync,
	) -> Vec<(Bounds<Pixels>, Moving)> {
		let mut sheet = Sheet::default();
		// Over another picture first, of which nothing may be left.
		let bright = |_: f32, _: f32| [0.9; 4];
		sheet.work_out(picture(), 2.0, 1.0, FINE, Inks::over_time([bright; 3]));
		sheet.work_out(
			picture(),
			finest,
			scale,
			tolerance,
			Inks::over_time([&ink; 3]),
		);
		squares(sheet)
	}

	fn squares(sheet: Sheet) -> Vec<(Bounds<Pixels>, Moving)> {
		sheet
			.bands
			.into_iter()
			.flat_map(|band| band.squares)
			.collect()
	}

	fn area(bounds: &Bounds<Pixels>) -> f32 {
		f32::from(bounds.size.width) * f32::from(bounds.size.height)
	}

	/// Whether two squares overlap by more than a rounding error.
	fn overlap(a: &Bounds<Pixels>, b: &Bounds<Pixels>) -> bool {
		let shared = a.intersect(b);
		f32::from(shared.size.width) > 1e-3 && f32::from(shared.size.height) > 1e-3
	}

	#[test]
	fn an_even_color_needs_few_squares_and_a_clear_one_none() {
		let even = still(4.0, 1.0, FINE, |_, _| [0.2, 0.3, 0.4, 1.0]);
		assert!(even.len() <= 12, "{}", even.len());
		let clear = still(4.0, 1.0, FINE, |_, _| [0.0; 4]);
		assert!(clear.is_empty());
	}

	#[test]
	fn squares_cover_the_picture_once_even_round_a_sharp_edge() {
		// Dark on the left of a slanting line, bright on its right: nothing is clear.
		let ink = |x: f32, y: f32| {
			let light = if x + 0.4 * y > 90.0 { 0.9 } else { 0.1 };
			[light, light, light, 1.0]
		};
		for scale in [1.0, 1.25, 2.0] {
			let sheet = still(4.0, scale, FINE, ink);
			for (i, (a, _)) in sheet.iter().enumerate() {
				let rest = &sheet[i + 1..];
				assert!(!rest.iter().any(|(b, _)| overlap(a, b)), "{a:?} at {scale}");
			}
			let inside: f32 = sheet
				.iter()
				.map(|(square, _)| area(&square.intersect(&picture())))
				.sum();
			let whole = area(&picture());
			assert!((inside / whole - 1.0).abs() < 1e-3, "{inside} of {whole}");
		}
	}

	#[test]
	fn an_edge_straight_down_between_corners_is_still_cut_sharply() {
		// The corners alone look just like a smooth change from dark to bright.
		let edge = 104.0;
		let ink = |x: f32, _: f32| {
			let light = if x > edge { 0.9 } else { 0.1 };
			[light, light, light, 1.0]
		};
		let sheet = still(4.0, 2.0, FINE, ink);
		let across = |square: &Bounds<Pixels>| {
			let left = f32::from(square.origin.x);
			left < edge && edge < left + f32::from(square.size.width)
		};
		let mut crossed = sheet.iter().filter(|(square, _)| across(square));
		assert!(crossed.all(|(square, _)| f32::from(square.size.width) <= 1.0));
	}

	#[test]
	fn a_small_cloud_shows_wherever_it_drifts() {
		// A cloud a few of the smallest squares wide, in an even sky.
		let cloud_at = |middle: f32| {
			move |x: f32, y: f32| {
				let away = (x - middle).hypot(y - 60.0) / 8.0;
				let light = 0.2 + 0.6 * (1.0 - away).max(0.0);
				[light, light, light, 1.0]
			}
		};
		for step in 0..40 {
			let sheet = still(4.0, 1.0, FINE, cloud_at(80.0 + step as f32));
			let small = sheet
				.iter()
				.filter(|(square, _)| f32::from(square.size.width) <= 4.0);
			assert!(small.count() >= 4, "the cloud is missing at step {step}");
		}
	}

	#[test]
	fn soft_waves_show_no_creases_between_squares() {
		// Bright waves eight of the smallest squares long, like the soft edges of clouds. A
		// straight mix of each square's corners would be 0.02 off at the crests.
		let ink = |x: f32, _: f32| {
			let light = 0.6 + 0.3 * (x * std::f32::consts::TAU / 32.0).sin();
			[light, light, light, 1.0]
		};
		let exact = Tolerance {
			dark: 0.006,
			bright: 0.006,
		};
		for (square, moving) in still(4.0, 1.0, exact, ink) {
			let middle = square.center();
			let wanted = ink(middle.x.into(), middle.y.into());
			let off = moving.start.off_by((0.0, 0.0), wanted);
			assert!(off < 0.01, "{off} off at {middle:?}");
		}
	}

	#[test]
	fn a_drifting_cloud_glides_from_the_start_to_the_end() {
		// A soft cloud that moves two pixels, half a square, to the right.
		let cloud = |middle: f32| {
			move |x: f32, _: f32| {
				let light = 0.2 + 0.6 * (-((x - middle) / 30.0).powi(2)).exp();
				[light, light, light, 1.0]
			}
		};
		let inks = Inks::over_time([100.0, 101.0, 102.0].map(cloud));
		let mut sheet = Sheet::default();
		sheet.work_out(picture(), 4.0, 1.0, FINE, inks);
		let sheet = squares(sheet);
		for share in [0.0, 0.25, 0.5, 0.75, 1.0] {
			let there = cloud(100.0 + 2.0 * share);
			for (square, moving) in &sheet {
				let middle = square.center();
				let wanted = there(middle.x.into(), middle.y.into());
				let off = moving.at(share).off_by((0.0, 0.0), wanted);
				assert!(off < 0.02, "{off} off at {share}");
			}
		}
	}

	#[test]
	fn a_shrinking_globe_stays_covered_up_to_its_edge() {
		// A dark globe in clear space that shrinks by two pixels, as when the camera pulls away.
		let globe = |radius: f32| {
			move |x: f32, y: f32| {
				let inside = (x - 100.0).hypot(y - 60.0) < radius;
				[0.0, 0.0, 0.0, if inside { 0.95 } else { 0.0 }]
			}
		};
		for step in 0..20 {
			let radius = 50.0 + 0.3 * step as f32;
			let inks = Inks::over_time([radius, radius - 1.0, radius - 2.0].map(globe));
			let mut sheet = Sheet::default();
			sheet.work_out(picture(), 4.0, 1.0, FINE, inks);
			for (square, moving) in squares(sheet) {
				let middle = square.center();
				let (x, y) = (f32::from(middle.x), f32::from(middle.y));
				// Well inside the globe at the end, so covered all the time.
				if (x - 100.0).hypot(y - 60.0) > radius - 5.0 {
					continue;
				}
				for share in [0.0, 0.5, 1.0] {
					let off = moving.at(share).off_by((0.0, 0.0), [0.0, 0.0, 0.0, 0.95]);
					assert!(off < 0.05, "{off} off at ({x}, {y}), {share}");
				}
			}
		}
	}

	#[test]
	fn a_faint_glow_beside_a_dark_edge_does_not_flare_up() {
		// The night side of the globe's edge next to space, both in the same faint glare.
		let (night, space) = ([0.022, 0.017, 0.011, 0.78], [0.022, 0.017, 0.011, 0.022]);
		let blend = Blend::new([night, space, night, space]);
		for step in 0..=10 {
			let across = step as f32 / 10.0;
			let wanted = mixed_ink(night, space, across);
			let off = blend.off_by((across - 0.5, 0.0), wanted);
			assert!(off < 0.03, "{off} off at {across}");
		}
	}

	#[test]
	fn squares_meet_smoothly_where_colors_bend() {
		// One dark corner, as by a small gap in the clouds: no single gradient fits.
		let area = Area {
			left: 0.0,
			top: 0.0,
			wide: 4.0,
			high: 4.0,
		};
		let light = |light: f32| [light, light, light, 1.0];
		let corners = [light(0.2), light(0.8), light(0.8), light(0.8)];
		assert!(Blend::new(corners).off_corners(corners) > FINE.bright);
		let between = |x: f32, y: f32| area.between(corners, x, y);
		assert_eq!(between(0.0, 0.0), corners[0]);
		assert_eq!(between(4.0, 4.0), corners[3]);
		let mut band = Band::default();
		let ends = |x: f32, y: f32| [between(x, y); 2];
		band.cut_finely(area, BENT_CUTS, 1.0, FINE.bright, &between, &ends);
		assert!(band.squares.len() > 1);
	}

	#[test]
	fn a_blend_knows_how_the_graphics_card_mixes_it() {
		// From a bright cloud on the left to a thin dark shadow on the right. Half way, the card
		// shows half the brightness at half way between the opacities: not half the light.
		let (cloud, shadow) = ([0.9, 0.9, 0.9, 0.9], [0.0, 0.0, 0.0, 0.3]);
		let blend = Blend::new([cloud, shadow, cloud, shadow]);
		let shown = [0.3, 0.3, 0.3, 0.6];
		assert!(blend.off_by((0.0, 0.0), shown) < 1e-3);
		assert!(blend.off_by((0.0, 0.0), [0.45, 0.45, 0.45, 0.6]) > 0.1);
	}

	#[test]
	fn a_slope_of_color_is_one_gradient_and_a_blend_fits_it() {
		// Brighter towards the bottom right.
		let blend = Blend::new([0.1, 0.2, 0.2, 0.3].map(|light| [light, light, light, 1.0]));
		assert!((blend.angle - std::f32::consts::FRAC_PI_4).abs() < 1e-3);
		assert!(blend.off_by((0.0, 0.0), [0.2, 0.2, 0.2, 1.0]) < 1e-5);
		assert!(!blend.plain());
		// A nearly clear end borrows the other's color rather than showing one of its own.
		let fading = Blend {
			angle: 0.0,
			from: [0.004, 0.0, 0.0, 0.005],
			to: [0.0, 0.0, 0.5, 0.5],
		};
		let (from, to) = fading.colors();
		assert_eq!((from.r, from.b), (to.r, to.b));
		assert!((from.a - 0.005).abs() < 1e-6);
	}
}
