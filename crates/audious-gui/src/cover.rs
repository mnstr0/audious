//! Smaller copies of an album cover, so a big cover stays smooth when drawn small.
//!
//! GPUI's renderer shrinks images on the graphics card with simple (bilinear) filtering and no
//! mipmaps. That looks fine down to about half size, but a 3000-pixel cover drawn 300 pixels
//! wide skips most of its pixels and looks jagged. So when a cover loads we also make copies at
//! half, quarter, ... size with a proper smoothing filter (on a background thread, once), and
//! drawing picks the smallest copy that is still at least as big as the box.
//!
//! The smallest copy is also boiled down to a [`ColourGrid`] for the Album Art visualizer.

use std::sync::Arc;

use gpui::{Hsla, RenderImage};
use image::imageops::{self, FilterType};
use image::{Frame, ImageBuffer, Rgba};

/// Stop making smaller copies once the longer side would drop below this (pixels).
const SMALLEST_COPY: u32 = 64;
/// The biggest box a cover is ever drawn in, in screen pixels: the now-playing dock's largest
/// cover (600) on a 2× scaled screen. Copies bigger than needed for this are not kept.
const LARGEST_BOX: u32 = 1200;

/// The cover itself followed by copies at half, quarter, ... size, largest first.
///
/// A very large cover is dropped once its smaller copies are made, if the next copy is still
/// big enough for [`LARGEST_BOX`]: a 3000-pixel cover would otherwise keep about 36 MB in
/// memory that is never drawn.
///
/// Animated covers (GIFs with several frames) are returned as they are, without copies.
/// Runs on a background thread: shrinking a large cover takes a few milliseconds.
pub fn with_smaller_copies(full: Arc<RenderImage>) -> Vec<Arc<RenderImage>> {
	let mut copies = vec![full];
	if copies[0].frame_count() != 1 {
		return copies;
	}
	while let Some(half) = copies.last().and_then(|last| half_size(last)) {
		copies.push(Arc::new(half));
	}
	let unneeded = unneeded_copies(&longest_sides(&copies));
	copies.drain(..unneeded);
	copies
}

/// The longer side of each copy, in pixels, in the same order.
fn longest_sides(copies: &[Arc<RenderImage>]) -> Vec<u32> {
	copies
		.iter()
		.map(|copy| {
			let size = copy.size(0);
			u32::from(size.width).max(u32::from(size.height))
		})
		.collect()
}

/// How many of the largest copies (`longest_sides`, largest first) can be dropped: those whose
/// next smaller copy is still at least [`LARGEST_BOX`], so they would never be drawn.
fn unneeded_copies(longest_sides: &[u32]) -> usize {
	longest_sides
		.windows(2)
		.take_while(|pair| pair[1] >= LARGEST_BOX)
		.count()
}

/// A copy of `image` at half its width and height, or `None` if it would be too small.
fn half_size(image: &RenderImage) -> Option<RenderImage> {
	let size = image.size(0);
	let (width, height) = (u32::from(size.width), u32::from(size.height));
	let (half_w, half_h) = (width / 2, height / 2);
	if half_w.max(half_h) < SMALLEST_COPY || half_w == 0 || half_h == 0 {
		return None;
	}
	// GPUI stores pixels as blue, green, red, alpha. The filter treats every colour channel the
	// same way, so we can call them "RGBA" here and the order comes out unchanged.
	let pixels = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(width, height, image.as_bytes(0)?)?;
	// The triangle filter widens with the shrink factor, so at half size each new pixel
	// averages its neighbourhood instead of picking one pixel.
	let half = imageops::resize(&pixels, half_w, half_h, FilterType::Triangle);
	Some(RenderImage::new(vec![Frame::new(half)]))
}

/// The copy to draw in a square box `box_pixels` physical pixels wide: the smallest one whose
/// longer side still fills the box, so the graphics card only ever shrinks it by less than
/// half. If even the full cover is smaller than the box, the full cover (it is then enlarged).
pub fn for_box(copies: &[Arc<RenderImage>], box_pixels: f32) -> Option<&Arc<RenderImage>> {
	copies.get(index_for_box(&longest_sides(copies), box_pixels))
}

/// Index of the smallest entry in `longest_sides` (largest first) that is at least
/// `box_pixels`, or 0 if none is.
fn index_for_box(longest_sides: &[u32], box_pixels: f32) -> usize {
	longest_sides
		.iter()
		.rposition(|&side| side as f32 >= box_pixels)
		.unwrap_or(0)
}

/// How many colours across and down a cover is boiled down to for the Album Art visualizer.
pub const COLOUR_GRID: usize = 16;

/// A cover boiled down to a square grid of average colours, row by row from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct ColourGrid {
	/// One colour per cell.
	pub colours: Vec<Hsla>,
	/// The complementary colour of the cover's average, painted behind the record.
	pub background: Hsla,
	/// For Dynamic Blur Scope: the waveform colour, the cover's most colourful shade made bright.
	pub scope_wave: Hsla,
	/// For Dynamic Blur Scope: the background, a dark shade of the cover's average colour.
	pub scope_background: Hsla,
}

/// The cover's [`ColourGrid`], averaged from its smallest copy (`copies` largest first, as
/// [`with_smaller_copies`] makes them). The smallest copy is at most a few thousand pixels,
/// and was already smoothed when it was shrunk, so this is quick and gives the same colours as
/// averaging the full cover. `None` if there are no copies or the image is empty.
pub fn colour_grid_of(copies: &[Arc<RenderImage>]) -> Option<ColourGrid> {
	let smallest = copies.last()?;
	let size = smallest.size(0);
	let (width, height) = (
		u32::from(size.width) as usize,
		u32::from(size.height) as usize,
	);
	colour_grid(smallest.as_bytes(0)?, width, height, COLOUR_GRID)
}

/// Average the colours of an image (`bgra` bytes: blue, green, red, alpha for each pixel, row
/// by row) over an `n` × `n` grid of equal cells. `None` if the image is empty or the bytes
/// don't match its size.
fn colour_grid(bgra: &[u8], width: usize, height: usize, n: usize) -> Option<ColourGrid> {
	if width == 0 || height == 0 || n == 0 || bgra.len() < width * height * 4 {
		return None;
	}
	// For each cell: the blue, green and red sums, and how many pixels were added.
	let mut cells = vec![[0u64; 4]; n * n];
	for y in 0..height {
		let row = y * n / height;
		for x in 0..width {
			let cell = &mut cells[row * n + x * n / width];
			let pixel = &bgra[(y * width + x) * 4..][..3];
			cell[0] += u64::from(pixel[0]);
			cell[1] += u64::from(pixel[1]);
			cell[2] += u64::from(pixel[2]);
			cell[3] += 1;
		}
	}
	let mut total = [0u64; 4];
	for cell in &cells {
		for (sum, value) in total.iter_mut().zip(cell) {
			*sum += value;
		}
	}
	// A cell is empty only when the image is smaller than the grid; it comes out black.
	let colours: Vec<Hsla> = cells.iter().map(average_colour).collect();
	let average = average_colour(&total);
	Some(ColourGrid {
		scope_wave: scope_wave(&colours),
		scope_background: scope_background(average),
		background: complementary(average),
		colours,
	})
}

/// Lightness range the Dynamic Blur Scope waveform is kept in, so it stands out against
/// [`SCOPE_BACKGROUND_LIGHTNESS`] without washing out to white.
const SCOPE_WAVE_LIGHTNESS: (f32, f32) = (0.6, 0.8);
/// Lightness of the Dynamic Blur Scope background: a deep shade of the cover's colour.
const SCOPE_BACKGROUND_LIGHTNESS: f32 = 0.12;

/// The Dynamic Blur Scope waveform colour: the most colourful of `colours`, with its lightness
/// brought into [`SCOPE_WAVE_LIGHTNESS`]. A grey cover gives a light grey.
fn scope_wave(colours: &[Hsla]) -> Hsla {
	let most_colourful = colours
		.iter()
		.copied()
		.max_by(|a, b| colourfulness(*a).total_cmp(&colourfulness(*b)))
		.unwrap_or_default();
	let (lightest_dark, darkest_light) = SCOPE_WAVE_LIGHTNESS;
	Hsla {
		l: most_colourful.l.clamp(lightest_dark, darkest_light),
		a: 1.0,
		..most_colourful
	}
}

/// How strong a colour looks (0 for greys, black and white; 1 for a pure hue). Saturation alone
/// isn't enough: a nearly black pixel can have full saturation but still looks black.
fn colourfulness(colour: Hsla) -> f32 {
	colour.s * (1.0 - (2.0 * colour.l - 1.0).abs())
}

/// The Dynamic Blur Scope background: `average` (the cover's average colour) darkened to
/// [`SCOPE_BACKGROUND_LIGHTNESS`], keeping its hue and saturation.
fn scope_background(average: Hsla) -> Hsla {
	Hsla {
		l: SCOPE_BACKGROUND_LIGHTNESS,
		..average
	}
}

/// The average colour from blue, green and red sums over `count` pixels (`[b, g, r, count]`).
fn average_colour(&[b, g, r, count]: &[u64; 4]) -> Hsla {
	let channel = |sum: u64| sum as f32 / count.max(1) as f32 / 255.0;
	gpui::Rgba {
		r: channel(r),
		g: channel(g),
		b: channel(b),
		a: 1.0,
	}
	.into()
}

/// The colour opposite `colour` on the colour wheel (its hue turned half way round), with the
/// same saturation and lightness. Greys have no hue, so they stay as they are.
fn complementary(colour: Hsla) -> Hsla {
	Hsla {
		h: (colour.h + 0.5) % 1.0,
		..colour
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn solid_image(width: u32, height: u32) -> Arc<RenderImage> {
		let buffer = ImageBuffer::from_pixel(width, height, Rgba([10, 20, 30, 255]));
		Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
	}

	fn sizes(copies: &[Arc<RenderImage>]) -> Vec<(u32, u32)> {
		copies
			.iter()
			.map(|c| {
				let s = c.size(0);
				(u32::from(s.width), u32::from(s.height))
			})
			.collect()
	}

	#[test]
	fn copies_halve_until_they_get_small() {
		let copies = with_smaller_copies(solid_image(1000, 500));
		assert_eq!(
			sizes(&copies),
			vec![(1000, 500), (500, 250), (250, 125), (125, 62)]
		);
	}

	#[test]
	fn a_huge_cover_keeps_only_the_copies_that_can_be_drawn() {
		let copies = with_smaller_copies(solid_image(2400, 2400));
		// 2400 is dropped: 1200 still fills the largest box.
		assert_eq!(sizes(&copies).first(), Some(&(1200, 1200)));
		assert_eq!(sizes(&copies).last(), Some(&(75, 75)));
	}

	#[test]
	fn a_large_cover_is_kept_when_its_half_is_too_small() {
		let copies = with_smaller_copies(solid_image(2000, 2000));
		assert_eq!(sizes(&copies).first(), Some(&(2000, 2000)));
	}

	#[test]
	fn unneeded_copies_stop_at_the_largest_box() {
		assert_eq!(unneeded_copies(&[3000, 1500, 750]), 1);
		assert_eq!(unneeded_copies(&[4800, 2400, 1200, 600]), 2);
		assert_eq!(unneeded_copies(&[1199, 599]), 0);
		assert_eq!(unneeded_copies(&[500]), 0);
		assert_eq!(unneeded_copies(&[]), 0);
	}

	#[test]
	fn small_cover_gets_no_copies() {
		assert_eq!(with_smaller_copies(solid_image(100, 100)).len(), 1);
	}

	#[test]
	fn copies_keep_the_colours() {
		let copies = with_smaller_copies(solid_image(256, 256));
		let half = copies[1].as_bytes(0).expect("one frame");
		assert_eq!(&half[..4], &[10, 20, 30, 255]);
	}

	#[test]
	fn picks_smallest_copy_that_fills_the_box() {
		let sides = [3000, 1500, 750, 375, 187, 93];
		assert_eq!(index_for_box(&sides, 600.0), 2);
		assert_eq!(index_for_box(&sides, 750.0), 2);
		assert_eq!(index_for_box(&sides, 751.0), 1);
		assert_eq!(index_for_box(&sides, 90.0), 5);
	}

	#[test]
	fn box_bigger_than_the_cover_uses_the_full_cover() {
		assert_eq!(index_for_box(&[500, 250, 125], 800.0), 0);
		assert_eq!(index_for_box(&[], 800.0), 0);
	}

	#[test]
	fn colour_grid_averages_each_cell() {
		// A 2×2 image (blue, green, red, alpha per pixel): top row red, bottom row blue.
		let bgra = [
			0, 0, 255, 255, 0, 0, 255, 255, //
			255, 0, 0, 255, 255, 0, 0, 255,
		];
		// One cell: the whole image's average, half red and half blue.
		let grid = colour_grid(&bgra, 2, 2, 1).expect("valid image");
		let average = gpui::Rgba::from(grid.colours[0]);
		assert!((average.r - 0.5).abs() < 0.01 && (average.b - 0.5).abs() < 0.01);
		assert!(average.g.abs() < 0.01);

		let grid = colour_grid(&bgra, 2, 2, 2).expect("valid image");
		let colours: Vec<gpui::Rgba> = grid.colours.iter().map(|&c| gpui::Rgba::from(c)).collect();
		assert!(colours[0].r > 0.99 && colours[1].r > 0.99, "top row red");
		assert!(
			colours[2].b > 0.99 && colours[3].b > 0.99,
			"bottom row blue"
		);
	}

	#[test]
	fn the_background_is_the_complement_of_the_covers_average() {
		// An all-red 1×1 image: red's complement is cyan (hue turned half way round).
		let grid = colour_grid(&[0, 0, 255, 255], 1, 1, 1).expect("valid image");
		let background = gpui::Rgba::from(grid.background);
		assert!(background.r < 0.01, "no red, got {background:?}");
		assert!(
			background.g > 0.99 && background.b > 0.99,
			"cyan, got {background:?}"
		);
	}

	fn rgb(r: f32, g: f32, b: f32) -> Hsla {
		gpui::Rgba { r, g, b, a: 1.0 }.into()
	}

	#[test]
	fn the_scope_wave_is_the_most_colourful_cell() {
		let grey = rgb(0.5, 0.5, 0.5);
		let dull_red = rgb(0.6, 0.4, 0.4);
		let vivid_blue = rgb(0.1, 0.2, 0.9);
		let wave = scope_wave(&[grey, dull_red, vivid_blue, grey]);
		assert!((wave.h - vivid_blue.h).abs() < 1e-4, "blue, got {wave:?}");
	}

	#[test]
	fn a_nearly_black_cell_is_not_counted_as_colourful() {
		// Fully saturated, but so dark it looks black.
		let almost_black = rgb(0.02, 0.0, 0.0);
		let soft_green = rgb(0.4, 0.6, 0.4);
		let wave = scope_wave(&[almost_black, soft_green]);
		assert!((wave.h - soft_green.h).abs() < 1e-4, "green, got {wave:?}");
	}

	#[test]
	fn the_scope_wave_is_bright_but_not_white() {
		let (low, high) = SCOPE_WAVE_LIGHTNESS;
		for colour in [rgb(0.1, 0.0, 0.0), rgb(1.0, 1.0, 0.95), rgb(0.5, 0.5, 0.5)] {
			let wave = scope_wave(&[colour]);
			assert!((low..=high).contains(&wave.l), "{colour:?} gave {wave:?}");
		}
	}

	#[test]
	fn the_scope_background_is_a_dark_shade_of_the_average() {
		let average = rgb(0.9, 0.6, 0.2);
		let background = scope_background(average);
		assert_eq!(background.l, SCOPE_BACKGROUND_LIGHTNESS);
		assert_eq!((background.h, background.s), (average.h, average.s));
	}

	#[test]
	fn complementary_keeps_greys_and_wraps_the_hue() {
		let grey = Hsla {
			h: 0.0,
			s: 0.0,
			l: 0.5,
			a: 1.0,
		};
		assert_eq!(complementary(grey).l, 0.5);
		assert_eq!(complementary(grey).s, 0.0);
		let late = Hsla {
			h: 0.75,
			s: 1.0,
			l: 0.5,
			a: 1.0,
		};
		assert!((complementary(late).h - 0.25).abs() < 1e-6);
	}

	#[test]
	fn colour_grid_rejects_empty_or_short_images() {
		assert_eq!(colour_grid(&[], 0, 0, 4), None);
		assert_eq!(
			colour_grid(&[0; 8], 2, 2, 4),
			None,
			"4 pixels need 16 bytes"
		);
	}

	#[test]
	fn colour_grid_of_uses_the_smallest_copy() {
		let grid = colour_grid_of(&with_smaller_copies(solid_image(256, 256))).expect("a grid");
		assert_eq!(grid.colours.len(), COLOUR_GRID * COLOUR_GRID);
		// The test image is blue 10, green 20, red 30 in every pixel.
		let colour = gpui::Rgba::from(grid.colours[0]);
		assert!((colour.r - 30.0 / 255.0).abs() < 0.01, "got {colour:?}");
		assert!((colour.b - 10.0 / 255.0).abs() < 0.01, "got {colour:?}");
		assert_eq!(colour_grid_of(&[]), None);
	}
}
