//! What the ice sheets of Antarctica and Greenland look like in the Earth visualizer.
//!
//! Ice is far from plain white seen from orbit. Slopes facing the sun are brighter than those
//! facing away; old, bare and thin ice is pale blue; and the wind draws long streaks. The slopes
//! are real: they come from NOAA's ETOPO 2022 (see `scripts/gen-earth-ice.py`). The patches of
//! blue and the streaks are made up.
//!
//! This only shades the ice sheets. Their edges, and all smaller patches of ice and snow, are
//! sharp shapes (see [`crate::earth`]): anything only a few squares of a sheet wide would
//! flicker as the globe drifts across them.

use crate::canyon::smoothstep;
use crate::earth_globe::{Vector, dot, plus, scaled};
use crate::earth_maps::{
	COLUMNS, PER_DEGREE, ROWS, Rgb, blend, blurred, cloudy_noise, every_square, filled, middle,
	on_globe, over_patch, smaller_and_smaller,
};
use crate::earth_shots::compass;

/// The heights of the ice sheets (see `scripts/gen-earth-ice.py`): a picture with a pixel for
/// each of the maps' squares.
const ICE_HEIGHTS: &[u8] = include_bytes!("../assets/earth/ice-heights.png");
/// Clean snow, and bare or thin ice. Both are darker than the clouds, which float over them.
const SNOW_WHITE: Rgb = [0.80, 0.84, 0.88];
const BLUE_ICE: Rgb = [0.50, 0.62, 0.74];
/// Outlines of ice with fewer numbers than this are glaciers, too small to shade.
const SHEET_NUMBERS: usize = 100;
/// A slope this steep (metres up per metre along) is shaded half as much as a cliff. Ice sheets
/// are nearly flat, so it is a gentle one.
const GENTLE: f32 = 0.008;
/// How much brighter a cliff facing the sun is, and how much darker one facing away.
const SHADED: f32 = 0.4;
/// How wide a patch the ice's cover is averaged over for its soft edge, next to the patch its color
/// is averaged over. The sheet's squares can't follow a narrower edge: they would flicker along it
/// as the globe drifts.
const SOFT_EDGE: f32 = 3.0;
/// All land south of this latitude (degrees) is ice.
const ANTARCTICA: f32 = -60.0;
/// Metres in a degree of latitude.
const DEGREE: f32 = 111_195.0;

/// The ice sheets. Each map has a value for every square, then the same with squares twice as
/// wide, and so on (see [`smaller_and_smaller`]).
pub struct IceSheets {
	/// How much ice there is (0 to 255).
	cover: Vec<Vec<u8>>,
	/// How blue it is (0 [`SNOW_WHITE`] to 255 [`BLUE_ICE`]).
	blue: Vec<Vec<u8>>,
	/// Which way is downhill, longer the steeper it is: along each axis, 128 is flat and 1 or
	/// 255 a cliff.
	downhill: [Vec<Vec<u8>>; 3],
}

impl IceSheets {
	/// Work them out from the outlines of all `ice` (see [`crate::earth_land`]), and how much of
	/// each square is `sea` (0 to 1).
	pub fn new(ice: &[&[i16]], sea: &[f32]) -> Self {
		let sheets: Vec<&[i16]> = ice
			.iter()
			.copied()
			.filter(|outline| outline.len() >= SHEET_NUMBERS)
			.collect();
		let ice = out_to_sea(&filled(&sheets));
		let heights = ice_heights();
		// The sea, blurred far enough to be felt some way inland.
		let coast = blurred(&blurred(&blurred(sea)));
		let blue = every_square(|square| {
			if ice[square] == 0.0 {
				return 0;
			}
			let p = place(square);
			let patches = cloudy_noise(p, 9.0, 71, 5) - 0.5;
			let low = 1.0 - smoothstep(0.0, 1800.0, heights[square]);
			let blue = 0.3
				+ 1.5 * patches
				+ 0.5 * streaks(p)
				+ 0.2 * low
				+ 0.5 * smoothstep(0.05, 0.6, coast[square]);
			(blue.clamp(0.0, 1.0) * 255.0) as u8
		});
		let slopes = every_square(|square| {
			downhill(&heights, square).map(|along| (128.0 + 127.0 * along).round() as u8)
		});
		let axis = |k: usize| smaller_and_smaller(slopes.iter().map(|slope| slope[k]).collect());
		IceSheets {
			cover: smaller_and_smaller(ice.iter().map(|ice| (ice * 255.0) as u8).collect()),
			blue: smaller_and_smaller(blue),
			downhill: [axis(0), axis(1), axis(2)],
		}
	}

	/// The color of the ice in direction `p` with the sun in direction `sun`, and how solid it
	/// is (0 to 1), on average over a patch `across` wide (an angle, radians).
	pub fn look(&self, p: Vector, across: f32, sun: Vector) -> (Rgb, f32) {
		// It fades out inside the ice's sharp outline, which is painted under it as plain ice.
		let cover = over_patch(&self.cover, p, SOFT_EDGE * across);
		let solid = smoothstep(0.5, 1.0, cover);
		if solid <= 0.0 {
			return ([0.0; 3], 0.0);
		}
		let blue = over_patch(&self.blue, p, across);
		let along = |k: usize| (over_patch(&self.downhill[k], p, across) * 255.0 - 128.0) / 127.0;
		let facing = dot((along(0), along(1), along(2)), sun);
		let shade = 1.0 + SHADED * facing;
		let color = blend(SNOW_WHITE, BLUE_ICE, blue).map(|c| (c * shade).min(0.95));
		(color, solid)
	}
}

/// Each square's average height (metres; 0 away from the ice sheets).
fn ice_heights() -> Vec<f32> {
	let picture = image::load_from_memory_with_format(ICE_HEIGHTS, image::ImageFormat::Png)
		.expect("the map of the ice's heights is a picture built into the program")
		.into_rgb8();
	assert_eq!(
		(picture.width() as usize, picture.height() as usize),
		(COLUMNS, ROWS)
	);
	picture
		.pixels()
		.map(|pixel| 256.0 * f32::from(pixel.0[0]) + f32::from(pixel.0[1]))
		.collect()
}

/// Where the `ice` is, carried a little way out over the sea round Antarctica, where all the land
/// is ice. The sea is painted over it, so the ice ends in a sharp coastline.
fn out_to_sea(ice: &[f32]) -> Vec<f32> {
	let near = blurred(&blurred(ice));
	(0..ice.len())
		.map(|square| {
			let antarctic = middle(square).1 < ANTARCTICA;
			if antarctic && near[square] > 0.0 {
				1.0
			} else {
				ice[square]
			}
		})
		.collect()
}

/// The direction of a square's middle from the Earth's.
fn place(square: usize) -> Vector {
	let (longitude, latitude) = middle(square);
	on_globe(longitude, latitude)
}

/// Which way is downhill at `square`: a direction along the ground, from 0 long where it is flat
/// to nearly 1 on a cliff.
fn downhill(heights: &[f32], square: usize) -> [f32; 3] {
	if heights[square] == 0.0 {
		return [0.0; 3];
	}
	let (row, column) = (square / COLUMNS, square % COLUMNS);
	let (_, latitude) = middle(square);
	let narrow = latitude.to_radians().cos();
	// Squares get narrower towards the poles: look as far to the sides as up and down.
	let aside = ((1.0 / narrow).round() as usize).clamp(1, COLUMNS / 4);
	let (above, below) = (row.saturating_sub(1), (row + 1).min(ROWS - 1));
	let height = |row: usize, column: usize| heights[row * COLUMNS + column % COLUMNS];
	let square_wide = DEGREE / PER_DEGREE;
	let east = (height(row, column + aside) - height(row, column + COLUMNS - aside))
		/ (2.0 * aside as f32 * square_wide * narrow);
	let north = (height(above, column) - height(below, column)) / (2.0 * square_wide);
	let steep = east.hypot(north);
	let (to_east, to_north) = compass(place(square));
	let uphill = plus(scaled(to_east, east), scaled(to_north, north));
	let (x, y, z) = scaled(uphill, -1.0 / (steep + GENTLE));
	[x, y, z]
}

/// The streaks the wind leaves on the ice at `p` (about -0.5 to 0.5). On the ice sheets it blows
/// from the middle outwards, turned aside as the Earth spins, so they run in long curves away from
/// the poles.
fn streaks(p: Vector) -> f32 {
	let from_pole = p.0.hypot(p.2);
	let (sin, cos) = (1.6 * from_pole).sin_cos();
	let round = 30.0 / from_pole.max(0.05);
	let at = (
		(p.0 * cos - p.2 * sin) * round,
		7.0 * from_pole,
		(p.0 * sin + p.2 * cos) * round,
	);
	// Right at the poles they would all meet in a star.
	(cloudy_noise(at, 1.0, 91, 3) - 0.5) * smoothstep(0.04, 0.2, from_pole)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::earth_globe::{length, surface};
	use crate::earth_land::ICE;

	fn at(lon: f32, lat: f32) -> usize {
		let column = ((lon + 180.0) * PER_DEGREE) as usize;
		let row = ((90.0 - lat) * PER_DEGREE) as usize;
		row * COLUMNS + column
	}

	#[test]
	fn the_ice_is_as_high_as_it_really_is() {
		let heights = ice_heights();
		// The South Pole, the top of Antarctica and the top of Greenland's ice (metres).
		for (lon, lat, height) in [
			(0.0, -89.8, 2830.0),
			(77.0, -80.4, 4080.0),
			(-38.0, 72.5, 3210.0),
		] {
			let found: f32 = heights[at(lon, lat)];
			assert!((found - height).abs() < 50.0, "({lon}, {lat}): {found}");
		}
	}

	#[test]
	fn downhill_is_away_from_the_top_of_the_ice() {
		let heights = ice_heights();
		// West and east of the ridge down the middle of Greenland.
		for (lon, side) in [(-46.0, -1.0), (-30.0, 1.0)] {
			let [x, y, z] = downhill(&heights, at(lon, 72.5));
			let (east, _) = compass(surface(f32::to_radians(lon), f32::to_radians(72.5)));
			assert!(side * dot((x, y, z), east) > 0.1, "{lon}");
			assert!(length((x, y, z)) < 1.0);
		}
	}

	#[test]
	fn ice_is_brighter_where_it_faces_the_sun_and_only_the_ice_sheets_are_shaded() {
		let sheets = IceSheets::new(ICE, &vec![0.0; COLUMNS * ROWS]);
		// Greenland's western slope, with the sun low in the west, then in the east.
		let west = on_globe(-46.0, 72.5);
		let (east, _) = compass(west);
		for across in [0.001, 0.02] {
			let (towards, solid) = sheets.look(west, across, scaled(east, -1.0));
			let (away, _) = sheets.look(west, across, east);
			assert!(towards[1] > away[1] + 0.05, "{towards:?} {away:?}");
			assert!(solid > 0.99 && towards.iter().all(|c| *c <= 0.95));
		}
		// The open sea, the Andes and Iceland aren't.
		for (lon, lat) in [(-30.0, 30.0), (-77.6, -9.1), (-17.0, 64.4)] {
			assert_eq!(sheets.look(on_globe(lon, lat), 0.001, east).1, 0.0);
		}
	}

	#[test]
	fn the_ice_fades_out_gently_enough_for_the_squares_it_is_painted_with() {
		let sheets = IceSheets::new(ICE, &vec![0.0; COLUMNS * ROWS]);
		// As in the shots that pass Greenland: a square is two thirds of a patch wide.
		let across = 0.01;
		let square = (across / 1.5_f32).to_degrees();
		let sun = surface(0.0, 0.0);
		let mut steepest = 0.0_f32;
		// All across Greenland, from south to north along many longitudes.
		for line in 0..60 {
			let longitude = (-70.0 + line as f32).to_radians();
			let solid = |step: usize| {
				let latitude = (58.0 + step as f32 * square).to_radians();
				sheets.look(surface(longitude, latitude), across, sun).1
			};
			for step in 0..(26.0 / square) as usize {
				steepest = steepest.max((solid(step + 1) - solid(step)).abs());
			}
		}
		assert!(steepest > 0.0, "there is ice");
		assert!(steepest < 0.7, "{steepest}");
	}
}
