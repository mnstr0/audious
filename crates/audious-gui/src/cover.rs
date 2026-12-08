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
	/// For Dynamic Blur Scope: the waveform colour, the cover's most common bold colour that
	/// differs from the background, adjusted to stand out against it.
	pub scope_wave: Hsla,
	/// For Dynamic Blur Scope: the background, the cover's most common colour.
	pub scope_background: Hsla,
	/// For Dynamic Blur Scope: the colour older waveforms fade into, a third bold colour whose
	/// hue is clearly different from both the waveform's and the background's. `None` if the
	/// cover has no such colour.
	pub scope_trail: Option<Hsla>,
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
	// The scope colours come from the pixels themselves, not the cells: averaging a cell turns
	// a thin bold line (say, red pen on white) into a pale tint of it.
	let (pixel_bytes, _) = bgra[..width * height * 4].as_chunks::<4>();
	let pixels: Vec<Hsla> = pixel_bytes
		.iter()
		.map(|&[b, g, r, _]| average_colour(&[b.into(), g.into(), r.into(), 1]))
		.collect();
	let (scope_wave, scope_background) = scope_colours(&pixels);
	let scope_trail = scope_trail(&pixels, scope_background, scope_wave);
	Some(ColourGrid {
		scope_wave,
		scope_background,
		scope_trail,
		background: complementary(average_colour(&total)),
		colours,
	})
}

/// Colours less colourful than this (see [`colourfulness`]) count as greys: too dull to be a
/// bold waveform, and too close to grey for their hue to mean much.
const BOLD: f32 = 0.2;
/// Two bold colours whose hues are closer than this (a twelfth of the colour wheel, 30°) count
/// as the same colour, so the waveform isn't a lighter or darker shade of the background.
const SAME_HUE: f32 = 1.0 / 12.0;
/// The waveform is made at least this saturated, so it looks bold.
const WAVE_SATURATION: f32 = 0.8;
/// A bold waveform's lightness is kept in this range, where a hue looks strongest (red rather
/// than pink or maroon), before it is moved away from the background's (see [`stand_out_from`]).
const WAVE_LIGHTNESS: (f32, f32) = (0.4, 0.6);
/// The waveform's lightness differs from the background's by at least this much.
const WAVE_CONTRAST: f32 = 0.4;
/// The trail colour's hue is at least this far from the waveform's and the background's (a
/// sixth of the colour wheel, 60°), so it reads as a different colour rather than a shade.
const TRAIL_HUE_APART: f32 = 1.0 / 6.0;
/// The trail colour covers at least this share of the cover (1%), so a few stray pixels (or
/// JPEG noise) don't decide it.
const TRAIL_MIN_SHARE: f32 = 0.01;

/// A group of similar colours in a cover: how many grid cells fell into it, and their average.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ColourGroup {
	cells: usize,
	colour: Hsla,
}

/// The Dynamic Blur Scope colours for a cover's pixel `colours`, as `(wave, background)`.
///
/// The background is the cover's most common colour. The waveform is the cover's strongest
/// accent: of the other colours that are bold and a different hue, the one with the most
/// colour overall ([`accent_weight`]), so a small vivid red beats a large dull tan. A cover in
/// only one colour gets that colour's opposite on the colour wheel, and a grey cover a
/// contrasting grey. Either way the waveform is then made bold and lighter or darker than the
/// background (see [`stand_out_from`]).
fn scope_colours(colours: &[Hsla]) -> (Hsla, Hsla) {
	let groups = colour_groups(colours);
	let background = groups.first().map_or(gpui::black(), |group| group.colour);
	let wave = groups
		.iter()
		.skip(1)
		.filter(|group| is_bold(group.colour) && !same_hue(group.colour, background))
		.max_by(|a, b| accent_weight(a).total_cmp(&accent_weight(b)))
		.map_or_else(|| complementary(background), |group| group.colour);
	(stand_out_from(background, wave), background)
}

/// The colour older Dynamic Blur Scope waveforms fade into, for a cover's pixel `colours` and
/// the scope's `background` and `wave` (from [`scope_colours`]).
///
/// Picked like the waveform: of the bold colours covering at least [`TRAIL_MIN_SHARE`] of the
/// cover, whose hues are at least [`TRAIL_HUE_APART`] from both the waveform's and the
/// background's, the one with the most colour overall ([`accent_weight`]). It is then made to
/// stand out against the background the same way the waveform is ([`stand_out_from`]). `None`
/// when the cover has no such colour, so the trail simply fades in the waveform's colour.
fn scope_trail(colours: &[Hsla], background: Hsla, wave: Hsla) -> Option<Hsla> {
	let min_pixels = colours.len() as f32 * TRAIL_MIN_SHARE;
	let trail = colour_groups(colours)
		.into_iter()
		.filter(|group| group.cells as f32 >= min_pixels)
		.filter(|group| is_bold(group.colour))
		.filter(|group| hues_apart(group.colour, wave) && hues_apart(group.colour, background))
		.max_by(|a, b| accent_weight(a).total_cmp(&accent_weight(b)))?;
	Some(stand_out_from(background, trail.colour))
}

/// Whether bold colour `colour` is a clearly different colour from `other`: `other` is grey
/// (it has no hue to clash with), or their hues are at least [`TRAIL_HUE_APART`] apart.
fn hues_apart(colour: Hsla, other: Hsla) -> bool {
	if !is_bold(other) {
		return true;
	}
	// Hue goes round a circle (0 and 1 are both red), so take the shorter way round.
	let apart = (colour.h - other.h).abs();
	apart.min(1.0 - apart) >= TRAIL_HUE_APART
}

/// How strongly a group of colours stands out as an accent: how much of the cover it covers,
/// times how colourful it is.
fn accent_weight(group: &ColourGroup) -> f32 {
	group.cells as f32 * colourfulness(group.colour)
}

/// Sort `colours` into groups of similar colour, most common first. Each of red, green and
/// blue is split into four bands (dark to bright), so there are at most 64 groups.
fn colour_groups(colours: &[Hsla]) -> Vec<ColourGroup> {
	// For each group: the red, green and blue sums, and how many colours were added.
	let mut sums = [[0.0f32; 4]; 64];
	for &colour in colours {
		let rgb = gpui::Rgba::from(colour);
		let band = |value: f32| ((value * 4.0) as usize).min(3);
		let sum = &mut sums[band(rgb.r) * 16 + band(rgb.g) * 4 + band(rgb.b)];
		sum[0] += rgb.r;
		sum[1] += rgb.g;
		sum[2] += rgb.b;
		sum[3] += 1.0;
	}
	let mut groups: Vec<ColourGroup> = sums
		.iter()
		.filter(|sum| sum[3] > 0.0)
		.map(|&[r, g, b, count]| ColourGroup {
			cells: count as usize,
			colour: gpui::Rgba {
				r: r / count,
				g: g / count,
				b: b / count,
				a: 1.0,
			}
			.into(),
		})
		.collect();
	// Most cells first (`Reverse` flips the order). The sort keeps equally common groups in
	// their order, so the result never varies.
	groups.sort_by_key(|group| std::cmp::Reverse(group.cells));
	groups
}

/// How strong a colour looks (0 for greys, black and white; 1 for a pure hue). Saturation alone
/// isn't enough: a nearly black pixel can have full saturation but still looks black.
fn colourfulness(colour: Hsla) -> f32 {
	colour.s * (1.0 - (2.0 * colour.l - 1.0).abs())
}

/// Whether `colour` is colourful enough to make a bold waveform.
fn is_bold(colour: Hsla) -> bool {
	colourfulness(colour) >= BOLD
}

/// Whether two colours look like the same colour: both bold with hues within [`SAME_HUE`]. A
/// bold colour never matches a grey one.
fn same_hue(a: Hsla, b: Hsla) -> bool {
	if !is_bold(a) || !is_bold(b) {
		return false;
	}
	// Hue goes round a circle (0 and 1 are both red), so take the shorter way round.
	let apart = (a.h - b.h).abs();
	apart.min(1.0 - apart) < SAME_HUE
}

/// `wave` adjusted to stand out against `background`. Bold colours are made at least
/// [`WAVE_SATURATION`] saturated and brought into [`WAVE_LIGHTNESS`], their strongest tone
/// (greys stay grey). Then the lightness is moved at least [`WAVE_CONTRAST`] away from the
/// background's, lighter on a dark background and darker on a light one.
fn stand_out_from(background: Hsla, wave: Hsla) -> Hsla {
	let (s, l) = if is_bold(wave) {
		let (darkest, lightest) = WAVE_LIGHTNESS;
		(wave.s.max(WAVE_SATURATION), wave.l.clamp(darkest, lightest))
	} else {
		(wave.s, wave.l)
	};
	// `max` then `min` rather than `clamp`: rounding can put the limits a hair the wrong way
	// round (0.5 - 0.4 is just under 0.1 in `f32`), and `clamp` panics when they are.
	let l = if background.l < 0.5 {
		l.max(background.l + WAVE_CONTRAST).min(0.9)
	} else {
		l.min(background.l - WAVE_CONTRAST).max(0.1)
	};
	Hsla {
		s,
		l,
		a: 1.0,
		..wave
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

	/// `count` copies of each colour, as a cover's grid would hold them.
	fn cover(colours: &[(Hsla, usize)]) -> Vec<Hsla> {
		colours
			.iter()
			.flat_map(|&(colour, count)| std::iter::repeat_n(colour, count))
			.collect()
	}

	fn hue_near(colour: Hsla, expected: Hsla) -> bool {
		let apart = (colour.h - expected.h).abs();
		apart.min(1.0 - apart) < 0.02
	}

	#[test]
	fn the_scope_background_is_the_most_common_colour() {
		let navy = rgb(0.05, 0.1, 0.4);
		let red = rgb(0.9, 0.1, 0.1);
		let (_, background) = scope_colours(&cover(&[(red, 3), (navy, 10), (red, 2)]));
		assert!(
			(gpui::Rgba::from(background).b - 0.4).abs() < 0.01,
			"navy, got {background:?}"
		);
		assert!(hue_near(background, navy));
	}

	#[test]
	fn the_scope_wave_is_the_most_common_bold_colour_after_the_background() {
		let navy = rgb(0.05, 0.1, 0.4);
		let red = rgb(0.9, 0.1, 0.1);
		let green = rgb(0.1, 0.8, 0.2);
		let (wave, _) = scope_colours(&cover(&[(navy, 10), (green, 2), (red, 4)]));
		assert!(hue_near(wave, red), "red, got {wave:?}");
	}

	#[test]
	fn a_small_vivid_accent_beats_a_larger_dull_one() {
		let navy = rgb(0.05, 0.1, 0.4);
		let tan = rgb(0.7, 0.6, 0.45);
		let red = rgb(0.9, 0.1, 0.1);
		let (wave, _) = scope_colours(&cover(&[(navy, 20), (tan, 8), (red, 3)]));
		assert!(hue_near(wave, red), "red, got {wave:?}");
	}

	#[test]
	fn red_pen_on_white_gives_a_strong_red_wave_on_white() {
		// A 64-pixel white cover with three thin red lines, like a pen drawing. Averaged into
		// grid cells the lines would turn pale pink; the wave should still be a true red.
		let (width, height) = (64, 64);
		let mut bgra = [255u8, 255, 255, 255].repeat(width * height);
		for y in 0..height {
			for x in [10, 30, 50] {
				bgra[(y * width + x) * 4..][..4].copy_from_slice(&[30, 30, 220, 255]);
			}
		}
		let grid = colour_grid(&bgra, width, height, COLOUR_GRID).expect("a grid");
		let red = rgb(0.86, 0.12, 0.12);
		assert!(
			grid.scope_background.l > 0.95,
			"white, got {:?}",
			grid.scope_background
		);
		let wave = grid.scope_wave;
		assert!(hue_near(wave, red), "red, got {wave:?}");
		assert!(wave.s >= WAVE_SATURATION, "saturated, got {wave:?}");
		let (darkest, lightest) = WAVE_LIGHTNESS;
		assert!(
			(darkest..=lightest).contains(&wave.l),
			"strong tone, got {wave:?}"
		);
	}

	#[test]
	fn dull_colours_are_skipped_for_the_wave() {
		let navy = rgb(0.05, 0.1, 0.4);
		let grey = rgb(0.5, 0.5, 0.5);
		// Fully saturated, but so dark it looks black.
		let almost_black = rgb(0.02, 0.0, 0.0);
		let orange = rgb(1.0, 0.5, 0.0);
		let colours = cover(&[(navy, 10), (grey, 5), (almost_black, 4), (orange, 2)]);
		let (wave, _) = scope_colours(&colours);
		assert!(hue_near(wave, orange), "orange, got {wave:?}");
	}

	#[test]
	fn a_shade_of_the_background_colour_is_skipped_for_the_wave() {
		let navy = rgb(0.05, 0.1, 0.4);
		let light_blue = rgb(0.4, 0.6, 1.0);
		let yellow = rgb(0.9, 0.8, 0.1);
		let (wave, _) = scope_colours(&cover(&[(navy, 10), (light_blue, 5), (yellow, 2)]));
		assert!(hue_near(wave, yellow), "yellow, got {wave:?}");
	}

	/// The scope's `(wave, background, trail)` for a cover's pixel `colours`.
	fn all_scope_colours(colours: &[Hsla]) -> (Hsla, Hsla, Option<Hsla>) {
		let (wave, background) = scope_colours(colours);
		(wave, background, scope_trail(colours, background, wave))
	}

	#[test]
	fn red_and_green_on_black_fade_the_red_wave_into_green() {
		// Like a black poster with a red picture and green lettering.
		let black = rgb(0.02, 0.02, 0.02);
		let red = rgb(0.9, 0.1, 0.05);
		let green = rgb(0.2, 0.8, 0.4);
		let (wave, background, trail) =
			all_scope_colours(&cover(&[(black, 50), (red, 30), (green, 20)]));
		assert!(background.l < 0.05, "black, got {background:?}");
		assert!(hue_near(wave, red), "red, got {wave:?}");
		let trail = trail.expect("a trail colour");
		assert!(hue_near(trail, green), "green, got {trail:?}");
		assert!(
			trail.l - background.l >= WAVE_CONTRAST - 1e-4,
			"stands out from the background, got {trail:?}"
		);
	}

	#[test]
	fn a_cover_without_a_third_colour_has_no_trail_colour() {
		let white = rgb(1.0, 1.0, 1.0);
		let red = rgb(0.86, 0.12, 0.12);
		let grey = rgb(0.5, 0.5, 0.5);
		let (_, _, trail) = all_scope_colours(&cover(&[(white, 60), (red, 10), (grey, 30)]));
		assert_eq!(trail, None);
	}

	#[test]
	fn a_neighbouring_hue_is_not_a_trail_colour() {
		// Orange is a different group from red, but too close to it to read as a third colour.
		let black = rgb(0.02, 0.02, 0.02);
		let red = rgb(0.9, 0.1, 0.05);
		let orange = rgb(1.0, 0.5, 0.0);
		let (_, _, trail) = all_scope_colours(&cover(&[(black, 60), (red, 30), (orange, 10)]));
		assert_eq!(trail, None);
	}

	#[test]
	fn a_few_stray_pixels_are_not_a_trail_colour() {
		let black = rgb(0.02, 0.02, 0.02);
		let red = rgb(0.9, 0.1, 0.05);
		let green = rgb(0.2, 0.8, 0.4);
		let (_, _, trail) = all_scope_colours(&cover(&[(black, 700), (red, 299), (green, 1)]));
		assert_eq!(trail, None);
	}

	#[test]
	fn a_cover_in_one_colour_gets_the_opposite_colour_for_the_wave() {
		let red = rgb(0.8, 0.1, 0.1);
		let (wave, background) = scope_colours(&cover(&[(red, 16)]));
		assert!(hue_near(wave, complementary(background)), "got {wave:?}");
	}

	#[test]
	fn a_grey_cover_gets_a_contrasting_grey_wave() {
		let dark_grey = rgb(0.2, 0.2, 0.2);
		let (wave, background) = scope_colours(&cover(&[(dark_grey, 16)]));
		assert_eq!(wave.s, 0.0, "no colour is invented");
		assert!(wave.l - background.l >= WAVE_CONTRAST - 1e-4);
	}

	#[test]
	fn the_wave_is_bold_and_stands_out_from_dark_and_light_backgrounds() {
		let muted_red = rgb(0.6, 0.3, 0.3);
		for background in [
			rgb(0.05, 0.1, 0.4),
			rgb(0.95, 0.95, 0.85),
			rgb(0.5, 0.5, 0.5),
		] {
			let wave = stand_out_from(background, muted_red);
			assert!(wave.s >= WAVE_SATURATION, "bold, got {wave:?}");
			// A pale accent isn't left pale: away from a mid-grey background, it is in its
			// strongest tone.
			if (background.l - 0.5).abs() > WAVE_CONTRAST {
				let (darkest, lightest) = WAVE_LIGHTNESS;
				assert!((darkest..=lightest).contains(&wave.l), "{wave:?}");
			}
			assert!(
				(wave.l - background.l).abs() >= WAVE_CONTRAST - 1e-4,
				"{wave:?} against {background:?}"
			);
		}
	}

	#[test]
	fn hues_match_the_short_way_round_the_colour_wheel() {
		let red = rgb(0.9, 0.1, 0.1);
		let crimson = rgb(0.9, 0.1, 0.25);
		let teal = rgb(0.1, 0.7, 0.7);
		assert!(same_hue(red, crimson), "both reds, either side of 0");
		assert!(!same_hue(red, teal));
		assert!(!same_hue(red, rgb(0.5, 0.5, 0.5)), "grey matches nothing");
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
