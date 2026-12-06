//! Smaller copies of an album cover, so a big cover stays smooth when drawn small.
//!
//! GPUI's renderer shrinks images on the graphics card with simple (bilinear) filtering and no
//! mipmaps. That looks fine down to about half size, but a 3000-pixel cover drawn 300 pixels
//! wide skips most of its pixels and looks jagged. So when a cover loads we also make copies at
//! half, quarter, ... size with a proper smoothing filter (on a background thread, once), and
//! drawing picks the smallest copy that is still at least as big as the box.

use std::sync::Arc;

use gpui::RenderImage;
use image::imageops::{self, FilterType};
use image::{Frame, ImageBuffer, Rgba};

/// Stop making smaller copies once the longer side would drop below this (pixels).
const SMALLEST_COPY: u32 = 64;

/// The cover itself followed by copies at half, quarter, ... size, largest first.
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
	copies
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
	let longest_sides: Vec<u32> = copies
		.iter()
		.map(|copy| {
			let size = copy.size(0);
			u32::from(size.width).max(u32::from(size.height))
		})
		.collect();
	copies.get(index_for_box(&longest_sides, box_pixels))
}

/// Index of the smallest entry in `longest_sides` (largest first) that is at least
/// `box_pixels`, or 0 if none is.
fn index_for_box(longest_sides: &[u32], box_pixels: f32) -> usize {
	longest_sides
		.iter()
		.rposition(|&side| side as f32 >= box_pixels)
		.unwrap_or(0)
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
}
