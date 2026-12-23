//! Paints a smoothly changing sheet of color as a patchwork of small squares.
//!
//! GPUI can fill a square with one gradient from color to color, in any direction. A picture
//! that changes smoothly looks, close up, like exactly that. So the sheet starts as large
//! squares, and any square whose gradient would be visibly wrong is cut in four, and again,
//! down to a few pixels where there is fine detail (the edge of the air, a wisp of cloud).
//! Empty space costs next to nothing, and no two squares overlap, so see-through colors come
//! out exactly as asked.

use std::cell::Cell;
use std::thread;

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
	squares: Vec<(Bounds<Pixels>, Background)>,
}

impl Sheet {
	/// The sheet `ink` over `bounds`: `ink` gives the color at a place in the window (pixels).
	/// The smallest squares are about `finest` pixels wide, on a screen with `scale` screen
	/// pixels to each of ours. `tolerance` says how exact it has to be.
	pub fn new(
		bounds: Bounds<Pixels>,
		finest: f32,
		scale: f32,
		tolerance: Tolerance,
		ink: impl Fn(f32, f32) -> Ink + Sync,
	) -> Self {
		// Squares start and end on whole pixels of the screen, so no gaps show between them.
		let step = (finest * scale).round().max(1.0) / scale;
		let left = (f32::from(bounds.origin.x) * scale).floor() / scale;
		let top = (f32::from(bounds.origin.y) * scale).floor() / scale;
		let across = (f32::from(bounds.size.width) / step).ceil() as usize + 1;
		let down = (f32::from(bounds.size.height) / step).ceil() as usize + 1;
		let columns = across.next_multiple_of(LARGEST) + 1;
		let rows = down.next_multiple_of(LARGEST) + 1;
		// The sheet is worked out in bands, each on a thread of its own, as it is a lot of work
		// for one frame.
		let blocks = rows / LARGEST;
		let threads = thread::available_parallelism().map_or(1, |cores| cores.get() / 2);
		let band = blocks.div_ceil(threads.clamp(1, MOST_THREADS)).max(1);
		let ink = &ink;
		let work = |first: usize| {
			let last = (first + band).min(blocks);
			let grid = Grid {
				left,
				top: top + (first * LARGEST) as f32 * step,
				step,
				columns,
				rows: (last - first) * LARGEST + 1,
			};
			grid.squares(tolerance, scale, ink)
		};
		let work = &work;
		// Threads in a scope all end before it does, so they may borrow `ink`.
		let squares = thread::scope(|scope| {
			let bands: Vec<_> = (0..blocks)
				.step_by(band)
				.map(|first| scope.spawn(move || work(first)))
				.collect();
			bands
				.into_iter()
				.flat_map(|band| {
					band.join()
						.expect("working out a sheet never fails")
						.squares
				})
				.collect()
		});
		Sheet { squares }
	}

	fn add(&mut self, area: Area, blend: Blend) {
		let place = point(px(area.left), px(area.top));
		let bounds = Bounds::new(place, size(px(area.wide), px(area.high)));
		self.squares.push((bounds, blend.background()));
	}

	/// Add `area` in four pieces, `cuts` times over where one gradient is still more than
	/// `allowed` off, cut along whole pixels of the screen.
	fn cut_finely(
		&mut self,
		area: Area,
		cuts: u32,
		scale: f32,
		allowed: f32,
		ink: &impl Fn(f32, f32) -> Ink,
	) {
		let half = |length: f32| (length * scale / 2.0).round() / scale;
		let (wide, high) = (half(area.wide), half(area.high));
		for (left, wide) in [(0.0, wide), (wide, area.wide - wide)] {
			for (top, high) in [(0.0, high), (high, area.high - high)] {
				if wide <= 0.0 || high <= 0.0 {
					continue;
				}
				let (left, top) = (area.left + left, area.top + top);
				let corners = [
					ink(left, top),
					ink(left + wide, top),
					ink(left, top + high),
					ink(left + wide, top + high),
				];
				let piece = Area {
					left,
					top,
					wide,
					high,
				};
				let blend = Blend::new(corners);
				if cuts > 1 && piece.crossed(corners, blend, allowed, ink) {
					self.cut_finely(piece, cuts - 1, scale, allowed, ink);
				} else if shows(corners) {
					self.add(piece, blend);
				}
			}
		}
	}

	/// Paint it, in a layer of its own, which tells GPUI that no two squares overlap.
	pub fn paint(&self, window: &mut Window) {
		window.paint_layer(|window| {
			for (area, color) in &self.squares {
				window.paint_quad(fill(*area, *color));
			}
		});
	}
}

/// The most threads a sheet is worked out on.
const MOST_THREADS: usize = 4;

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

impl Grid {
	/// This band's share of the sheet (see [`Sheet::new`]).
	fn squares(self, tolerance: Tolerance, scale: f32, ink: &impl Fn(f32, f32) -> Ink) -> Sheet {
		let Grid {
			left,
			top,
			step,
			columns,
			rows,
		} = self;
		// Neighboring squares share corners, so each corner's color is kept once worked out.
		let known: Vec<Cell<Option<Ink>>> = vec![Cell::new(None); columns * rows];
		let at = |column: usize, row: usize| -> Ink {
			let cell = &known[row * columns + column];
			cell.get().unwrap_or_else(|| {
				let color = ink(left + column as f32 * step, top + row as f32 * step);
				cell.set(Some(color));
				color
			})
		};
		let mut squares = Vec::new();
		for row in (0..rows - 1).step_by(LARGEST) {
			for column in (0..columns - 1).step_by(LARGEST) {
				cut(column, row, LARGEST, tolerance, &at, &mut squares);
			}
		}
		let mut sheet = Sheet::default();
		for square in squares {
			let area = Area {
				left: left + square.column as f32 * step,
				top: top + square.row as f32 * step,
				wide: square.size as f32 * step,
				high: square.size as f32 * step,
			};
			let (corners, blend) = (square.corners, square.blend);
			if square.size == 1 && area.crossed(corners, blend, EDGE, ink) {
				sheet.cut_finely(area, EDGE_CUTS, scale, EDGE, ink);
				continue;
			}
			let between = |x: f32, y: f32| area.between(corners, x, y);
			let light = corners.iter().flat_map(|ink| &ink[..3]).sum::<f32>() / 12.0;
			let allowed = tolerance.at(light).max(BENT);
			if area.crossed(corners, blend, allowed, &between) {
				sheet.cut_finely(area, BENT_CUTS, scale, allowed, &between);
			} else {
				sheet.add(area, blend);
			}
		}
		sheet
	}
}

/// Where even the smallest square is this far off, a sharp edge crosses it (the night side
/// against bright space), and it is cut up further, `EDGE_CUTS` more times.
const EDGE: f32 = 0.3;
const EDGE_CUTS: u32 = 2;
/// Where a square is further off at its corners or middle than its [`Tolerance`] (or `BENT`,
/// as less costs a lot and can't be seen), its colors bend in a way one gradient can't follow.
/// It is then cut in four, `BENT_CUTS` times over, into a smooth mix of its corners. So squares
/// always meet their neighbors smoothly, and nothing jumps as the picture drifts across them.
const BENT: f32 = 0.012;
const BENT_CUTS: u32 = 1;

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
		let steepest = (0..4)
			.map(|k| {
				let channel = corners.map(|corner| corner[k]);
				channel.into_iter().fold(0.0, f32::max) - channel.into_iter().fold(1.0, f32::min)
			})
			.fold(0.0, f32::max);
		if steepest <= allowed {
			return false;
		}
		blend.off_corners(corners) > allowed || {
			let middle = ink(self.left + self.wide / 2.0, self.top + self.high / 2.0);
			blend.off_by((0.0, 0.0), middle) > allowed
		}
	}
}

/// Whether a square with these `corners` can be seen at all.
fn shows(corners: [Ink; 4]) -> bool {
	corners.iter().any(|ink| ink[3] > 0.002)
}

/// Add the square at `(column, row)`, `size` across, to `squares`: whole if one gradient will
/// do, otherwise cut in four.
fn cut(
	column: usize,
	row: usize,
	size: usize,
	tolerance: Tolerance,
	at: &impl Fn(usize, usize) -> Ink,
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
	let whole = half == 0 || {
		let off = |x: usize, y: usize| {
			let place = (x as f32 / size as f32 - 0.5, y as f32 / size as f32 - 0.5);
			blend.off_by(place, at(column + x, row + y)) > allowed
		};
		// Look closely all over it: a wisp of cloud in a big square could hide between places
		// further apart, and would pop up once it drifted onto one of them.
		let places = || (0..=size).step_by(half.min(CLOSE));
		!places().any(|y| places().any(|x| off(x, y)))
	};
	if whole {
		if shows(corners) {
			squares.push(Square {
				column,
				row,
				size,
				corners,
				blend,
			});
		}
		return;
	}
	for (across, down) in [(0, 0), (half, 0), (0, half), (half, half)] {
		cut(column + across, row + down, half, tolerance, at, squares);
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

	/// The most this gradient differs from the color `wanted` at `place` (counted from the
	/// square's middle, its sides at a half), in any channel. The graphics card mixes the plain
	/// colors and their opacity apart, which isn't the same as mixing them multiplied, so this
	/// does as it does. It matters most where a bright cloud meets a dark shadow.
	fn off_by(self, place: (f32, f32), wanted: Ink) -> f32 {
		let (sin, cos) = self.angle.sin_cos();
		let along = (place.0 * cos + place.1 * sin + 0.5).clamp(0.0, 1.0);
		let (from, to) = self.colors();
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

	/// The most it differs from the colors at the `corners`.
	fn off_corners(self, corners: [Ink; 4]) -> f32 {
		let places = [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)];
		places
			.into_iter()
			.zip(corners)
			.map(|(place, wanted)| self.off_by(place, wanted))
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
	/// own to go by, so it takes the other's.
	fn colors(self) -> (Rgba, Rgba) {
		const CLEAR: f32 = 0.02;
		let (mut from, mut to) = (color(self.from), color(self.to));
		if from.a < CLEAR && to.a > from.a {
			from = Rgba { a: from.a, ..to };
		} else if to.a < CLEAR && from.a > to.a {
			to = Rgba { a: to.a, ..from };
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
		let even = Sheet::new(picture(), 4.0, 1.0, FINE, |_, _| [0.2, 0.3, 0.4, 1.0]);
		assert!(even.squares.len() <= 12, "{}", even.squares.len());
		let clear = Sheet::new(picture(), 4.0, 1.0, FINE, |_, _| [0.0; 4]);
		assert!(clear.squares.is_empty());
	}

	#[test]
	fn squares_cover_the_picture_once_even_round_a_sharp_edge() {
		// Dark on the left of a slanting line, bright on its right: nothing is clear.
		let ink = |x: f32, y: f32| {
			let light = if x + 0.4 * y > 90.0 { 0.9 } else { 0.1 };
			[light, light, light, 1.0]
		};
		for scale in [1.0, 1.25, 2.0] {
			let sheet = Sheet::new(picture(), 4.0, scale, FINE, ink);
			for (i, (a, _)) in sheet.squares.iter().enumerate() {
				let rest = &sheet.squares[i + 1..];
				assert!(!rest.iter().any(|(b, _)| overlap(a, b)), "{a:?} at {scale}");
			}
			let inside: f32 = sheet
				.squares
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
		let sheet = Sheet::new(picture(), 4.0, 2.0, FINE, ink);
		let across = |square: &Bounds<Pixels>| {
			let left = f32::from(square.origin.x);
			left < edge && edge < left + f32::from(square.size.width)
		};
		let mut crossed = sheet.squares.iter().filter(|(square, _)| across(square));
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
			let sheet = Sheet::new(picture(), 4.0, 1.0, FINE, cloud_at(80.0 + step as f32));
			let small = sheet
				.squares
				.iter()
				.filter(|(square, _)| f32::from(square.size.width) <= 4.0);
			assert!(small.count() >= 4, "the cloud is missing at step {step}");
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
		let mut sheet = Sheet::default();
		sheet.cut_finely(area, BENT_CUTS, 1.0, FINE.bright, &between);
		assert!(sheet.squares.len() > 1);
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
