//! Paints a smoothly changing sheet of color as a patchwork of small squares.
//!
//! GPUI can fill a square with one gradient from color to color, in any direction. A picture
//! that changes smoothly looks, close up, like exactly that. So the sheet starts as large
//! squares, and any square whose gradient would be visibly wrong is cut in four, and again,
//! down to a few pixels where there is fine detail (the edge of the air, a wisp of cloud).
//! Empty space costs next to nothing, and no two squares overlap, so see-through colors come
//! out exactly as asked.

use std::cell::Cell;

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
/// How far off a square's gradient may be anywhere before the square is cut up (0 to 1; a
/// screen's own steps are 0.004).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerance {
	/// In the dark, where the eye notices most, and in the brightest places.
	pub dark: f32,
	pub bright: f32,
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
		ink: impl Fn(f32, f32) -> Ink,
	) -> Self {
		// Squares start and end on whole pixels of the screen, so no gaps show between them.
		let step = (finest * scale).round().max(1.0) / scale;
		let left = (f32::from(bounds.origin.x) * scale).floor() / scale;
		let top = (f32::from(bounds.origin.y) * scale).floor() / scale;
		let across = (f32::from(bounds.size.width) / step).ceil() as usize + 1;
		let down = (f32::from(bounds.size.height) / step).ceil() as usize + 1;
		let columns = across.next_multiple_of(LARGEST) + 1;
		let rows = down.next_multiple_of(LARGEST) + 1;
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
			if square.size == 1 && square.blend.off_corners(square.corners) > EDGE {
				sheet.cut_finely(area, EDGE_CUTS, scale, &ink);
			} else {
				sheet.add(area, square.blend);
			}
		}
		sheet
	}

	fn add(&mut self, area: Area, blend: Blend) {
		let place = point(px(area.left), px(area.top));
		let bounds = Bounds::new(place, size(px(area.wide), px(area.high)));
		self.squares.push((bounds, blend.background()));
	}

	/// Add `area` in four pieces, `cuts` times over where the edge crosses them, cut along whole
	/// pixels of the screen.
	fn cut_finely(&mut self, area: Area, cuts: u32, scale: f32, ink: &impl Fn(f32, f32) -> Ink) {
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
				if cuts > 1 && blend.off_corners(corners) > EDGE {
					self.cut_finely(piece, cuts - 1, scale, ink);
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

/// Where even the smallest square is this far off, a sharp edge crosses it (the night side
/// against bright space), and it is cut up further, `EDGE_CUTS` more times.
const EDGE: f32 = 0.12;
const EDGE_CUTS: u32 = 2;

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
	let whole = half == 0 || {
		let middle = at(column + half, row + half);
		let bright = middle[0].max(middle[1]).max(middle[2]);
		// A step between two big squares shows as a stripe, even where it is bright.
		let bright = if size > BUSY { 0.0 } else { bright };
		let allowed = tolerance.dark + (tolerance.bright - tolerance.dark) * bright;
		let sides = [(half, 0), (0, half), (size, half), (half, size)];
		let off = |x: usize, y: usize| {
			let place = (x as f32 / size as f32 - 0.5, y as f32 / size as f32 - 0.5);
			blend.off_by(place, at(column + x, row + y)) > allowed
		};
		let ends = [(0, 0), (size, 0), (0, size), (size, size), (half, half)];
		!ends.into_iter().chain(sides).any(|(x, y)| off(x, y))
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
	/// square's middle, its sides at a half), in any channel.
	fn off_by(self, place: (f32, f32), wanted: Ink) -> f32 {
		let (sin, cos) = self.angle.sin_cos();
		let along = (place.0 * cos + place.1 * sin + 0.5).clamp(0.0, 1.0);
		(0..4)
			.map(|k| (self.from[k] + (self.to[k] - self.from[k]) * along - wanted[k]).abs())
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
