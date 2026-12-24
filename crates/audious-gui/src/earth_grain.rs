//! A very fine grain on the Earth's ground, so that its soft shades stay soft at night.
//!
//! The screen has 256 steps of brightness. The night leaves the ground only a few of them, so a
//! soft change of shade turned into flat patches with hard edges. As the light changed, those
//! edges crept over the ground, as if the deserts' layers were swapping places.
//!
//! The cure is an old one from film and print (*dithering*). Each pixel is made a tiny, random bit
//! lighter or darker before the night is laid over it. Between two steps, some pixels then land on
//! the upper one and some on the lower, and together they look like the shade in between.
//!
//! The darker the light's sheet makes the ground, the more grain is needed (see
//! [`grain_for`]). The sheet then dims the grain too, to about one step of the screen.

use std::array;
use std::sync::{Arc, OnceLock};

use gpui::{Bounds, Corners, Pixels, RenderImage, Window, point, px, size};
use image::{Frame, ImageBuffer, Rgba};

use crate::lines::unit;

/// How wide a tile of grain is (screen pixels).
const TILE: u32 = 128;
/// The strengths of grain there are tiles of: the most a pixel is made lighter or darker, in
/// steps of 256.
const STRENGTHS: [u8; 4] = [2, 4, 7, 10];

/// Paint the grain over `bounds`. `hidden` says how much of the ground at a place in the window
/// (pixels) the light's sheet will hide (0 to 1), or `None` where there is no ground.
pub fn paint_grain(
	bounds: Bounds<Pixels>,
	hidden: impl Fn(f32, f32) -> Option<f32>,
	window: &mut Window,
) {
	// Tiles start and end on whole pixels of the screen, or they would be smoothed away.
	let scale = window.scale_factor();
	let side = TILE as f32 / scale;
	let left = (f32::from(bounds.origin.x) * scale).floor() / scale;
	let top = (f32::from(bounds.origin.y) * scale).floor() / scale;
	let across = (f32::from(bounds.size.width) / side).ceil() as usize + 1;
	let down = (f32::from(bounds.size.height) / side).ceil() as usize + 1;
	let corner = |column: usize, row: usize| (left + column as f32 * side, top + row as f32 * side);
	let row_of = |row: usize| -> Vec<Option<f32>> {
		(0..=across)
			.map(|column| {
				let (x, y) = corner(column, row);
				hidden(x, y)
			})
			.collect()
	};
	let mut above = row_of(0);
	for row in 0..down {
		let below = row_of(row + 1);
		for column in 0..across {
			let corners = [
				above[column],
				above[column + 1],
				below[column],
				below[column + 1],
			];
			let Some(tile) = grain_for(corners) else {
				continue;
			};
			let (x, y) = corner(column, row);
			let area = Bounds::new(point(px(x), px(y)), size(px(side), px(side)));
			let image = tiles()[tile].clone();
			let painted = window.paint_image(area, area, Corners::default(), image, 0, false);
			if let Err(error) = painted {
				log::debug!("couldn't paint the Earth's grain: {error}");
				return;
			}
		}
		above = below;
	}
}

/// Which of the [`STRENGTHS`] suits a tile whose `corners` are hidden that much, or `None` for no
/// grain: over the globe's edge, where it would show against space, and by day.
///
/// To reach from one step of the screen to the next once dimmed, the grain has to be one step
/// divided by the share of the ground that still shows. The brightest corner decides, so that it
/// is never strong enough to see.
fn grain_for(corners: [Option<f32>; 4]) -> Option<usize> {
	let mut least_hidden = 1.0_f32;
	for corner in corners {
		least_hidden = least_hidden.min(corner?);
	}
	let wanted = 1.0 / (1.0 - least_hidden).max(0.01);
	STRENGTHS
		.iter()
		.rposition(|&strength| f32::from(strength) <= wanted)
}

/// The tiles of grain, one for each of the [`STRENGTHS`], made the first time they are needed.
fn tiles() -> &'static [Arc<RenderImage>; STRENGTHS.len()] {
	static TILES: OnceLock<[Arc<RenderImage>; STRENGTHS.len()]> = OnceLock::new();
	TILES.get_or_init(|| {
		array::from_fn(|k| {
			let tile = ImageBuffer::from_fn(TILE, TILE, |x, y| grain(x, y, STRENGTHS[k]));
			Arc::new(RenderImage::new(vec![Frame::new(tile)]))
		})
	})
}

/// The pixel at `(x, y)` of a tile: see-through black or white, with an opacity of up to
/// `strength` steps. Each pixel is the same shade in every strength, so a change of strength
/// doesn't show.
fn grain(x: u32, y: u32, strength: u8) -> Rgba<u8> {
	let pixel = 2 * (y * TILE + x);
	let shade = if unit(pixel) < 0.5 { 0 } else { 255 };
	let opacity = (unit(pixel + 1) * (f32::from(strength) + 1.0)) as u8;
	Rgba([shade, shade, shade, opacity])
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The average brightness (0 to 255) a screen shows for ground this bright once the night
	/// hides `hidden` of it. As on the graphics card, every layer is rounded to a whole step.
	fn at_night(ground: f32, hidden: f32, strength: Option<u8>) -> f32 {
		let pixels = (0..TILE).flat_map(|y| (0..TILE).map(move |x| (x, y)));
		let sum: f32 = pixels
			.map(|(x, y)| {
				let Rgba([shade, _, _, opacity]) = grain(x, y, strength.unwrap_or(0));
				let opacity = f32::from(opacity) / 255.0;
				let grained = (ground + (f32::from(shade) - ground) * opacity).round();
				(grained * (1.0 - hidden)).round()
			})
			.sum();
		sum / (TILE * TILE) as f32
	}

	#[test]
	fn soft_shades_of_the_ground_stay_soft_at_night() {
		for hidden in [0.6, 0.8, 0.9] {
			let tile = grain_for([Some(hidden); 4]).expect("grain at night");
			let worst = |strength: Option<u8>| {
				(110..190)
					.map(|ground| {
						let ground = ground as f32;
						(at_night(ground, hidden, strength) - ground * (1.0 - hidden)).abs()
					})
					.fold(0.0, f32::max)
			};
			let (plain, grained) = (worst(None), worst(Some(STRENGTHS[tile])));
			assert!(plain > 0.35, "patches without grain: {plain}");
			assert!(grained < 0.6 * plain, "{hidden}: {grained} from {plain}");
		}
	}

	#[test]
	fn grain_is_only_for_dark_ground_away_from_the_edge() {
		assert_eq!(grain_for([Some(0.0); 4]), None, "by day");
		assert_eq!(grain_for([Some(0.9), Some(0.9), None, Some(0.9)]), None);
		assert_eq!(grain_for([Some(0.99); 4]), Some(STRENGTHS.len() - 1));
		// Where day meets night, the day side decides.
		assert_eq!(
			grain_for([Some(0.1), Some(0.9), Some(0.9), Some(0.9)]),
			None
		);
	}
}
