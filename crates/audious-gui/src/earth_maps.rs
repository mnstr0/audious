//! Maps of the Earth for the Earth visualizer: what color the ground is, where the sea is,
//! and where the clouds are.
//!
//! The PS3's Earth wraps three pictures round its globe: the ground's color, how shiny it is
//! and the clouds. These are our own versions of that idea. The ground's
//! color follows the climate at each latitude; dry land and mountains are painted
//! over it as sharp shapes (see [`crate::earth`]), then the snow and ice (see
//! [`crate::earth_ice`] for the ice sheets), as a grid would blur them. The clouds are made up, from smooth random patterns stretched
//! and curled the way weather is.
//!
//! Each map is a grid of [`COLUMNS`] by [`ROWS`] squares, a quarter of a degree each. Working
//! them out takes a moment, so it is done away from the window (see [`Maps::new`]). The ground is
//! worked out once; the clouds are new for every visit to Earth, and again each time its film has
//! shown all its shots.

use std::sync::OnceLock;
use std::thread;

use crate::canyon::smoothstep;
use crate::earth_globe::{Vector, degrees};
use crate::earth_ice::IceSheets;
use crate::earth_land::{ICE, LAND, NEAR_DESERT, SAND, WATER};
use crate::lines::unit;

/// How many squares the maps are across and down.
pub const COLUMNS: usize = 1440;
pub const ROWS: usize = 720;
/// How many maps of the clouds there are, each half as wide and high as the last.
const CLOUD_MAPS: usize = 5;
/// How many squares a degree is.
pub const PER_DEGREE: f32 = COLUMNS as f32 / 360.0;
/// The ground's colors (red, green and blue as a screen shows them, 0 to 1), by its climate
/// from the equator outwards: latitude (degrees), then the color there.
const CLIMATE: [(f32, Rgb); 6] = [
	(0.0, [0.17, 0.25, 0.08]),
	(12.0, [0.25, 0.32, 0.13]),
	(24.0, [0.42, 0.41, 0.22]),
	(42.0, [0.30, 0.36, 0.17]),
	(58.0, [0.20, 0.28, 0.15]),
	(72.0, [0.43, 0.41, 0.33]),
];
/// How much the ground's tone varies from place to place, and in the desert.
const TONE: f32 = 0.4;
const DESERT_TONE: f32 = 0.6;
/// The ground under near-desert and under sand. Both are painted over it as see-through shapes
/// (see [`crate::earth`]), so its mottling breaks up their flat color.
const DESERT: [Rgb; 2] = [[0.55, 0.43, 0.26], [0.74, 0.56, 0.35]];
/// Red, green and blue, 0 to 1.
pub type Rgb = [f32; 3];

/// The maps, a value for each square, row by row from the north pole, each row from longitude
/// -180 eastwards.
pub struct Maps {
	ground: &'static Ground,
	/// Which weather the clouds are (see [`Maps::new`]).
	weather: u32,
	/// How thick the clouds are (0 to 255), then the same map with squares twice as wide, and
	/// so on (see [`halved`]).
	clouds: Vec<Vec<u8>>,
}

/// The maps of the ground, which never change.
struct Ground {
	/// The land's color, as it would be in full sunlight (0 to 255).
	color: Vec<[u8; 3]>,
	/// How much of the square is sea (0 to 255).
	sea: Vec<u8>,
	ice: IceSheets,
}

/// A place on the maps: the four squares round it, and how much each counts.
#[derive(Clone, Copy)]
struct Spot {
	squares: [usize; 4],
	shares: [f32; 4],
}

impl Spot {
	/// The place on the globe in direction `p` (one unit long).
	fn new(p: Vector) -> Self {
		Self::on_map(p, 0)
	}

	/// The same on a map halved `level` times (see [`halved`]).
	fn on_map(p: Vector, level: usize) -> Self {
		let (columns, rows) = (COLUMNS >> level, ROWS >> level);
		let (x, y) = place_on_map(p, level);
		let (left, top) = (x.floor(), y.floor());
		let (across, down) = (x - left, y - top);
		// Past either edge of the map, longitude carries on from the other.
		let left = (left as i32).rem_euclid(columns as i32) as usize;
		let right = (left + 1) % columns;
		let top = top as usize;
		let bottom = (top + 1).min(rows - 1);
		Spot {
			squares: [
				top * columns + left,
				top * columns + right,
				bottom * columns + left,
				bottom * columns + right,
			],
			shares: [
				(1.0 - across) * (1.0 - down),
				across * (1.0 - down),
				(1.0 - across) * down,
				across * down,
			],
		}
	}

	/// The mix of `value` over the four squares.
	fn mixed(self, value: impl Fn(usize) -> f32) -> f32 {
		(0..4)
			.map(|k| value(self.squares[k]) * self.shares[k])
			.sum()
	}
}

/// How far across and down direction `p` is on a map halved `level` times (see [`halved`]),
/// counted in its squares from the middle of the first.
fn place_on_map(p: Vector, level: usize) -> (f32, f32) {
	let rows = ROWS >> level;
	let per_degree = PER_DEGREE / (1 << level) as f32;
	let longitude = quick_angle(p.0, p.2);
	let latitude = quick_angle(p.1, (p.0 * p.0 + p.2 * p.2).sqrt());
	(
		(longitude + 180.0) * per_degree - 0.5,
		((90.0 - latitude) * per_degree - 0.5).clamp(0.0, (rows - 1) as f32),
	)
}

/// The value (0 to 255) in direction `p` of a `map` halved `level` times, feathered: a mix of
/// the nine squares round it. Mixing only four, as [`Spot`] does, bends sharply from square to
/// square, which shows as steps along the edge of a bright cloud.
fn feathered(map: &[u8], p: Vector, level: usize) -> f32 {
	let (columns, rows) = (COLUMNS >> level, ROWS >> level);
	let (x, y) = place_on_map(p, level);
	let (column, row) = (x.round(), y.round());
	// How much the square before, the nearest and the one after count, `off` (-0.5 to 0.5)
	// from the nearest one's middle. They always add up to 1.
	let shares = |off: f32| {
		[
			0.5 * (0.5 - off).powi(2),
			0.75 - off * off,
			0.5 * (0.5 + off).powi(2),
		]
	};
	let (across, down) = (shares(x - column), shares(y - row));
	let mut sum = 0.0;
	for (j, down) in (-1..).zip(down) {
		let row = (row as i32 + j).clamp(0, rows as i32 - 1) as usize;
		for (i, across) in (-1..).zip(across) {
			// Past either edge of the map, longitude carries on from the other.
			let column = (column as i32 + i).rem_euclid(columns as i32) as usize;
			sum += across * down * f32::from(map[row * columns + column]);
		}
	}
	sum
}

/// The angle (degrees) whose tangent is `y / x`, in the right quarter turn, like `atan2`. It is
/// worked out with a short formula that is off by a hundredth of a degree at most, far less than
/// a map's square, because the maps are looked at tens of thousands of times a frame.
fn quick_angle(y: f32, x: f32) -> f32 {
	let (long, short) = (x.abs().max(y.abs()), x.abs().min(y.abs()));
	let t = short / long.max(1e-20);
	let s = t * t;
	let eighth = ((-0.046_496_47 * s + 0.159_314_22) * s - 0.327_622_76) * s * t + t;
	let quarter = if y.abs() > x.abs() {
		std::f32::consts::FRAC_PI_2 - eighth
	} else {
		eighth
	};
	let half = if x < 0.0 {
		std::f32::consts::PI - quarter
	} else {
		quarter
	};
	half.copysign(y).to_degrees()
}

impl Ground {
	/// Work them out.
	fn new() -> Self {
		let land = filled(LAND);
		let water = filled(WATER);
		let sea: Vec<f32> = land
			.iter()
			.zip(&water)
			.map(|(land, water)| 1.0 - land * (1.0 - water))
			.collect();
		let [near_desert, sand] = [NEAR_DESERT, SAND].map(|dry| blurred(&filled(dry)));
		let colors: Vec<Rgb> = every_square(|square| {
			let (longitude, latitude) = middle(square);
			// The climate's belts aren't straight lines: let them wander.
			let place = on_globe(longitude, latitude);
			let wander = 9.0 * (cloudy_noise(place, 5.0, 11, 3) - 0.5);
			let color = climate(latitude.abs() + wander);
			let color = blend(color, DESERT[0], near_desert[square]);
			let color = blend(color, DESERT[1], sand[square]);
			let swing = TONE + (DESERT_TONE - TONE) * sand[square];
			let tone = 1.0 + swing * 2.0 * (cloudy_noise(place, 26.0, 12, 5) - 0.5);
			color.map(|c| c * tone)
		});
		let color = carried_out_to_sea(&colors, &sea)
			.iter()
			.map(|color| color.map(|c| (c * 255.0).clamp(0.0, 255.0) as u8))
			.collect();
		Ground {
			color,
			sea: blurred(&sea).iter().map(|s| (s * 255.0) as u8).collect(),
			ice: IceSheets::new(ICE, &sea),
		}
	}
}

impl Maps {
	/// The ground, worked out the first time it is needed, under new clouds. Each `weather` is a
	/// different sky full of them. It takes a noticeable moment, so call it away from the
	/// window's own thread.
	pub fn new(weather: u32) -> Self {
		static GROUND: OnceLock<Ground> = OnceLock::new();
		Maps {
			ground: GROUND.get_or_init(Ground::new),
			weather,
			clouds: smaller_and_smaller(every_square(|square| {
				let (longitude, latitude) = middle(square);
				(cloud_cover(longitude, latitude, weather) * 255.0) as u8
			})),
		}
	}

	/// Which weather its clouds are.
	pub fn weather(&self) -> u32 {
		self.weather
	}

	/// The ground's color in direction `p` from the Earth's middle (one unit long).
	pub fn ground(&self, p: Vector) -> Rgb {
		let spot = Spot::new(p);
		[0, 1, 2].map(|channel| {
			spot.mixed(|square| f32::from(self.ground.color[square][channel])) / 255.0
		})
	}

	/// The color of the ice sheets in direction `p`, with the sun in direction `sun`, and how
	/// solid they are (0 to 1), on average over a patch `across` wide (an angle, radians).
	pub fn ice(&self, p: Vector, across: f32, sun: Vector) -> (Rgb, f32) {
		self.ground.ice.look(p, across, sun)
	}

	/// How much of the ground in direction `p` is sea (0 to 1).
	pub fn sea(&self, p: Vector) -> f32 {
		Spot::new(p).mixed(|square| f32::from(self.ground.sea[square])) / 255.0
	}

	/// How thick the clouds are in direction `p` (0 to 1), on average over a patch `across`
	/// wide (an angle, radians). Looking at one spot instead would miss or catch thin wisps by
	/// chance, so they would flicker as they move. Their edges are feathered (see [`feathered`]).
	pub fn clouds(&self, p: Vector, across: f32) -> f32 {
		let at = |level: usize| feathered(&self.clouds[level], p, level) / 255.0;
		between_maps(self.clouds.len(), across, at)
	}
}

/// The value (0 to 1) of a map in direction `p`, on average over a patch `across` wide (an angle,
/// radians). `maps` are the map and its smaller versions (see [`smaller_and_smaller`]).
pub fn over_patch(maps: &[Vec<u8>], p: Vector, across: f32) -> f32 {
	between_maps(maps.len(), across, |level| {
		Spot::on_map(p, level).mixed(|square| f32::from(maps[level][square])) / 255.0
	})
}

/// The mix of the two out of `count` ever smaller maps whose squares are nearest to `across`
/// wide (an angle, radians), where `at` gives the value on the map halved so many times.
fn between_maps(count: usize, across: f32, at: impl Fn(usize) -> f32) -> f32 {
	// The map whose squares are about that wide, blended with the next so no change shows.
	let level = (across.to_degrees() * PER_DEGREE)
		.max(1.0)
		.log2()
		.min((count - 1) as f32);
	let (finer, share) = (level as usize, level.fract());
	if share < 0.01 {
		return at(finer);
	}
	at(finer) * (1.0 - share) + at(finer + 1) * share
}

/// `map`, then the same halved again and again (see [`halved`]): [`CLOUD_MAPS`] in all.
pub fn smaller_and_smaller(map: Vec<u8>) -> Vec<Vec<u8>> {
	let mut maps = vec![map];
	for level in 1..CLOUD_MAPS {
		let next = halved(&maps[level - 1], COLUMNS >> (level - 1));
		maps.push(next);
	}
	maps
}

/// `map`, `columns` squares wide, with squares twice as wide and high: each the average of the
/// four it covers.
fn halved(map: &[u8], columns: usize) -> Vec<u8> {
	(0..map.len() / 4)
		.map(|square| {
			let (row, column) = (square / (columns / 2), square % (columns / 2));
			let first = 2 * row * columns + 2 * column;
			let sum: u32 = [first, first + 1, first + columns, first + columns + 1]
				.map(|square| u32::from(map[square]))
				.iter()
				.sum();
			((sum + 2) / 4) as u8
		})
		.collect()
}

/// `value` of every square of a map, in order. The map is shared out between several threads, as
/// some values take a while to work out. They take half the processor's cores at most, which
/// leaves room for the music and the window.
pub fn every_square<T: Send>(value: impl Fn(usize) -> T + Sync) -> Vec<T> {
	const SQUARES: usize = COLUMNS * ROWS;
	let threads = thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).max(1));
	let share = SQUARES.div_ceil(threads);
	let value = &value;
	// Threads in a scope all end before it does, so they may borrow `value`.
	thread::scope(|scope| {
		let parts: Vec<_> = (0..threads)
			.map(|k| {
				let squares = (k * share).min(SQUARES)..((k + 1) * share).min(SQUARES);
				scope.spawn(move || squares.map(value).collect::<Vec<T>>())
			})
			.collect();
		parts
			.into_iter()
			.flat_map(|part| part.join().expect("working out a map square never fails"))
			.collect()
	})
}

/// The middle of a square, as longitude and latitude (degrees).
pub fn middle(square: usize) -> (f32, f32) {
	let (row, column) = (square / COLUMNS, square % COLUMNS);
	(
		(column as f32 + 0.5) / PER_DEGREE - 180.0,
		90.0 - (row as f32 + 0.5) / PER_DEGREE,
	)
}

/// The direction of a place (degrees) from the Earth's middle.
pub fn on_globe(longitude: f32, latitude: f32) -> Vector {
	crate::earth_globe::surface(longitude.to_radians(), latitude.to_radians())
}

/// Whether `(lon, lat)` (degrees) is inside the flat outline `lon_lat` (see
/// [`crate::earth_land`]), treating longitude and latitude as a flat map, the way the map
/// data is drawn. (Counts how many outline edges a line due east from the point crosses: an
/// odd number means inside.)
pub fn inside(lon_lat: &[i16], lon: f32, lat: f32) -> bool {
	let points = lon_lat.as_chunks::<2>().0;
	let mut inside = false;
	for (i, &[x1, y1]) in points.iter().enumerate() {
		let [x2, y2] = points[(i + 1) % points.len()];
		let (x1, y1, x2, y2) = (degrees(x1), degrees(y1), degrees(x2), degrees(y2));
		if (y1 > lat) != (y2 > lat) && lon < x1 + (lat - y1) / (y2 - y1) * (x2 - x1) {
			inside = !inside;
		}
	}
	inside
}

/// Whether `(lon, lat)` (degrees) is in the shape `outlines` make together, where one inside
/// another cuts a hole (see [`filled`]): it is inside an odd number of them.
pub fn in_layer(outlines: &[&[i16]], lon: f32, lat: f32) -> bool {
	outlines.iter().filter(|o| inside(o, lon, lat)).count() % 2 == 1
}

/// A map that is 1 inside `outlines` (see [`crate::earth_land`]) and 0 outside. An outline
/// inside another cuts a hole.
///
/// Along the middle of each row, it finds where the outlines cross it, sorts the crossings,
/// and fills between the first and second, the third and fourth, and so on.
pub fn filled(outlines: &[&[i16]]) -> Vec<f32> {
	let mut crossings: Vec<Vec<f32>> = vec![Vec::new(); ROWS];
	let row_at = |latitude: f32| (90.0 - latitude) * PER_DEGREE - 0.5;
	for outline in outlines {
		let points = outline.as_chunks::<2>().0;
		for (i, &[x1, y1]) in points.iter().enumerate() {
			let [x2, y2] = points[(i + 1) % points.len()];
			let [x1, y1, x2, y2] = [x1, y1, x2, y2].map(|v| f32::from(v) / 100.0);
			let (a, b) = (row_at(y1), row_at(y2));
			let first = a.min(b).ceil().max(0.0) as usize;
			for (row, crossed) in crossings.iter_mut().enumerate().skip(first) {
				let row = row as f32;
				if row >= a.max(b) {
					break;
				}
				crossed.push(x1 + (x2 - x1) * (row - a) / (b - a));
			}
		}
	}
	let mut map = vec![0.0; COLUMNS * ROWS];
	for (row, crossed) in crossings.iter_mut().enumerate() {
		crossed.sort_by(f32::total_cmp);
		for &[from, to] in crossed.as_chunks::<2>().0 {
			let column = |longitude: f32| {
				(((longitude + 180.0) * PER_DEGREE - 0.5).ceil().max(0.0) as usize).min(COLUMNS)
			};
			map[row * COLUMNS + column(from)..row * COLUMNS + column(to)].fill(1.0);
		}
	}
	map
}

/// `map` softened: each square the average of the nine round it, twice over.
pub fn blurred(map: &[f32]) -> Vec<f32> {
	let once = |map: &[f32]| -> Vec<f32> {
		(0..COLUMNS * ROWS)
			.map(|square| {
				let (row, column) = (square / COLUMNS, square % COLUMNS);
				let rows = [row.saturating_sub(1), row, (row + 1).min(ROWS - 1)];
				let columns = [
					(column + COLUMNS - 1) % COLUMNS,
					column,
					(column + 1) % COLUMNS,
				];
				rows.iter()
					.flat_map(|row| {
						columns
							.iter()
							.map(move |column| map[row * COLUMNS + column])
					})
					.sum::<f32>()
					/ 9.0
			})
			.collect()
	};
	once(&once(map))
}

/// The land's `colors`, carried a little way out over the `sea`, so that right up to the
/// coastline (which is drawn far finer than these squares) the land keeps its own color. Further
/// out, where only the sea shows, it is one plain color.
fn carried_out_to_sea(colors: &[Rgb], sea: &[f32]) -> Vec<Rgb> {
	let land: Vec<f32> = sea.iter().map(|sea| 1.0 - sea).collect();
	let spread = |map: &[f32]| blurred(&blurred(map));
	let near = spread(&land);
	let channels: [Vec<f32>; 3] = std::array::from_fn(|k| {
		let map: Vec<f32> = colors
			.iter()
			.zip(&land)
			.map(|(c, land)| c[k] * land)
			.collect();
		spread(&map)
	});
	(0..colors.len())
		.map(|square| {
			if land[square] > 0.5 {
				colors[square]
			} else if near[square] > 1e-3 {
				std::array::from_fn(|k| channels[k][square] / near[square])
			} else {
				CLIMATE[0].1
			}
		})
		.collect()
}

/// `share` of the way from `a` to `b`.
pub fn blend(a: Rgb, b: Rgb, share: f32) -> Rgb {
	std::array::from_fn(|k| a[k] + (b[k] - a[k]) * share)
}

/// The ground's color at `latitude` (degrees from the equator), before how dry or high it is
/// (see [`CLIMATE`]).
fn climate(latitude: f32) -> Rgb {
	for pair in CLIMATE.windows(2) {
		let ((from, a), (to, b)) = (pair[0], pair[1]);
		if latitude < to {
			return blend(a, b, smoothstep(from, to, latitude));
		}
	}
	CLIMATE[CLIMATE.len() - 1].1
}

/// How thick the clouds are over a place (degrees), 0 to 1. Each `weather` is a different sky:
/// it changes all the random patterns below.
///
/// Real clouds from orbit are thin, torn streaks, not round puffs: winds stretch them mostly
/// east to west, and storms curl them into commas. So a smooth random pattern is read not at
/// the place itself but at a place *pushed aside* by other random patterns, which draws its
/// lumps out into curling wisps. Where clouds gather follows the real Earth: along the
/// equator, in the storm belts half way to the poles, and few over the dry belts between.
fn cloud_cover(longitude: f32, latitude: f32, weather: u32) -> f32 {
	let p = on_globe(longitude, latitude);
	let cloudy_noise = |p: Vector, scale: f32, seed: u32, octaves: u32| {
		cloudy_noise(p, scale, seed ^ weather, octaves)
	};
	let push = |seed: u32, size: f32| {
		(
			cloudy_noise(p, size, seed, 3) - 0.5,
			cloudy_noise(p, size, seed + 1, 3) - 0.5,
			cloudy_noise(p, size, seed + 2, 3) - 0.5,
		)
	};
	let (broad, curl) = (push(21, 2.2), push(31, 6.0));
	let moved = (
		p.0 + 0.55 * broad.0 + 0.16 * curl.0,
		p.1 + 0.30 * broad.1 + 0.16 * curl.1,
		p.2 + 0.55 * broad.2 + 0.16 * curl.2,
	);
	// Squeezed from north to south, so its lumps are longer from east to west.
	let stretched = (moved.0, 2.0 * moved.1, moved.2);
	let systems = cloudy_noise(stretched, 3.2, 41, 3);
	let wisps = cloudy_noise(stretched, 13.0, 51, 6);
	let specks = cloudy_noise(p, 48.0, 61, 3);
	let lat = latitude.abs();
	let belts = 0.10 * (-(lat / 9.0).powi(2)).exp() + 0.12 * (-((lat - 55.0) / 16.0).powi(2)).exp()
		- 0.09 * (-((lat - 24.0) / 10.0).powi(2)).exp();
	let gathered = smoothstep(0.47, 0.74, systems + belts);
	let torn = smoothstep(0.49, 0.66, 0.8 * wisps + 0.2 * specks + 0.13 * gathered);
	(gathered * torn).min(1.0)
}

/// Smooth random patterns of `octaves` sizes added up, each half the size and strength of the
/// last, starting with lumps about 1 / `scale` across. Between 0 and 1, mostly near a half.
pub fn cloudy_noise(p: Vector, scale: f32, seed: u32, octaves: u32) -> f32 {
	let (mut sum, mut most, mut strength, mut scale) = (0.0, 0.0, 1.0, scale);
	for octave in 0..octaves {
		let at = (p.0 * scale, p.1 * scale, p.2 * scale);
		sum += strength * noise(at, seed.wrapping_mul(977) + octave);
		most += strength;
		strength *= 0.5;
		scale *= 2.03;
	}
	sum / most
}

/// A smooth random pattern in space, 0 to 1: a random value at every whole-numbered corner,
/// blended smoothly in between.
fn noise(p: Vector, seed: u32) -> f32 {
	let split = |v: f32| (v.floor(), v - v.floor());
	let ((x, fx), (y, fy), (z, fz)) = (split(p.0), split(p.1), split(p.2));
	let (x, y, z) = (x as i32, y as i32, z as i32);
	let ease = |f: f32| f * f * (3.0 - 2.0 * f);
	let (fx, fy, fz) = (ease(fx), ease(fy), ease(fz));
	let corner = |dx: i32, dy: i32, dz: i32| {
		let place = (x + dx).wrapping_mul(73_856_093)
			^ (y + dy).wrapping_mul(19_349_663)
			^ (z + dz).wrapping_mul(83_492_791);
		unit(place as u32 ^ seed.wrapping_mul(0x9E37_79B9))
	};
	let mix = |a: f32, b: f32, share: f32| a + (b - a) * share;
	let along = |dy: i32, dz: i32| mix(corner(0, dy, dz), corner(1, dy, dz), fx);
	mix(
		mix(along(0, 0), along(1, 0), fy),
		mix(along(0, 1), along(1, 1), fy),
		fz,
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::earth_land::{
		ABYSS, DEEP_SEA, DEEPER_SEA, DEEPEST_SEA, DRY_GRASSLAND, DUNES, HIGH_MOUNTAINS, HIGHLANDS,
		HILLS, SHELF,
	};
	use crate::earth_snow::{SNOW, THICK_SNOW};

	const DRY_LAND: [&[&[i16]]; 4] = [DRY_GRASSLAND, NEAR_DESERT, SAND, DUNES];

	/// Whether the place at `(lon, lat)` (degrees) is land rather than sea.
	fn on_land(lon: f32, lat: f32) -> bool {
		LAND.iter().any(|o| inside(o, lon, lat)) && !WATER.iter().any(|o| inside(o, lon, lat))
	}

	/// The square at `(lon, lat)` (degrees).
	fn square_at(lon: f32, lat: f32) -> usize {
		let column = ((lon + 180.0) * PER_DEGREE) as usize;
		let row = ((90.0 - lat) * PER_DEGREE) as usize;
		row * COLUMNS + column
	}

	#[test]
	fn the_land_data_is_well_formed() {
		assert!(LAND.len() > 100);
		let layers = [
			LAND,
			WATER,
			ICE,
			DRY_GRASSLAND,
			NEAR_DESERT,
			SAND,
			SHELF,
			HILLS,
			HIGHLANDS,
			HIGH_MOUNTAINS,
			DEEP_SEA,
			DEEPER_SEA,
			ABYSS,
			DEEPEST_SEA,
			DUNES,
			SNOW,
			THICK_SNOW,
		];
		for outline in layers.into_iter().flatten() {
			assert!(outline.len() >= 6 && outline.len() % 2 == 0);
			for &[lon, lat] in outline.as_chunks::<2>().0 {
				assert!((-18000..=18000).contains(&lon), "longitude {lon}");
				assert!((-9000..=9000).contains(&lat), "latitude {lat}");
			}
		}
	}

	#[test]
	fn known_places_are_land_or_sea() {
		assert!(on_land(134.0, -25.0), "the middle of Australia");
		assert!(on_land(20.0, 10.0), "Chad, in Africa");
		assert!(on_land(-100.0, 40.0), "Kansas");
		assert!(!on_land(-150.0, 0.0), "the middle of the Pacific");
		assert!(!on_land(-30.0, 30.0), "the Atlantic");
		assert!(!on_land(51.0, 42.0), "the Caspian Sea");
	}

	#[test]
	fn the_shallow_seas_are_where_the_sea_is_shallow() {
		// The shelf outlines make one shape, "even-odd": inside an odd number is shallow.
		let shallow =
			|lon: f32, lat: f32| SHELF.iter().filter(|o| inside(o, lon, lat)).count() % 2 == 1;
		// The North Sea, the Yellow Sea, the Siberian shelf and the Grand Banks are shallow;
		// the middle of the Pacific, the Atlantic, the Black Sea and the Gulf of Mexico are
		// deep.
		for (lon, lat) in [(3.0, 56.0), (123.0, 36.0), (140.0, 74.0), (-50.0, 45.5)] {
			assert!(shallow(lon, lat), "({lon}, {lat}) is shallow");
		}
		for (lon, lat) in [(-150.0, 0.0), (-30.0, 30.0), (34.0, 43.0), (-90.0, 25.0)] {
			assert!(!shallow(lon, lat), "({lon}, {lat}) is deep");
		}
		// Inland, everything counts as shallow (the land is drawn over it).
		assert!(shallow(20.0, 50.0) && shallow(-100.0, 40.0));
	}

	#[test]
	fn the_land_rises_where_the_mountains_and_plateaus_are() {
		// Tibet and the Altiplano round La Paz are high mountains.
		for (lon, lat) in [(88.0, 32.0), (-68.0, -16.5)] {
			assert!(in_layer(HIGH_MOUNTAINS, lon, lat), "({lon}, {lat}) is high");
		}
		// The Ethiopian Highlands and Mexico's central plateau are highlands, not high
		// mountains.
		for (lon, lat) in [(39.0, 9.0), (-101.5, 22.5)] {
			assert!(in_layer(HIGHLANDS, lon, lat), "({lon}, {lat}) is highland");
			assert!(!in_layer(HIGH_MOUNTAINS, lon, lat), "({lon}, {lat})");
		}
		// Spain's plateau and South Africa's are hills; Paris, the Amazon and the Netherlands
		// aren't, nor are the ice sheets of Greenland and Antarctica (the ice covers them).
		for (lon, lat) in [(-4.0, 40.0), (25.0, -29.0)] {
			assert!(in_layer(HILLS, lon, lat), "({lon}, {lat}) is hilly");
		}
		for (lon, lat) in [
			(2.35, 48.85),
			(-60.0, -5.0),
			(5.5, 52.5),
			(-40.0, 72.0),
			(0.0, -80.0),
		] {
			assert!(!in_layer(HILLS, lon, lat), "({lon}, {lat}) is low or iced");
		}
	}

	#[test]
	fn snow_lies_on_the_highest_peaks_and_lower_towards_the_poles() {
		// The Himalaya round Everest, Alaska's St. Elias Mountains (lower, but far north),
		// Huascaran in the Andes, and the Alps.
		for (lon, lat) in [(86.9, 27.9), (-140.5, 60.4), (-77.6, -9.1), (7.9, 46.0)] {
			assert!(in_layer(SNOW, lon, lat), "({lon}, {lat}) is snowy");
		}
		// The Ethiopian Highlands are high, but too near the equator; the Sahara isn't high; and
		// the middle of Tibet is high but dry.
		for (lon, lat) in [(39.0, 9.0), (10.0, 23.0), (88.0, 32.0)] {
			assert!(!in_layer(SNOW, lon, lat), "({lon}, {lat}) has no snow");
		}
	}

	#[test]
	fn the_sea_is_deepest_far_from_land() {
		// The middle of the Pacific and the Atlantic's basin are deep; the North Sea and the
		// Azores, on the Mid-Atlantic Ridge, aren't.
		for (lon, lat) in [(-150.0, 10.0), (-50.0, 25.0)] {
			assert!(in_layer(DEEP_SEA, lon, lat), "({lon}, {lat}) is deep");
		}
		for (lon, lat) in [(3.0, 56.0), (-28.5, 38.5)] {
			assert!(!in_layer(DEEP_SEA, lon, lat), "({lon}, {lat}) is shallower");
		}
		// The Mid-Atlantic Ridge runs down the middle of the ocean, with deep basins either side.
		for (lon, deep) in [(-25.0, true), (-13.5, false), (-5.0, true)] {
			assert_eq!(in_layer(DEEPER_SEA, lon, -22.0), deep, "{lon}");
		}
		// The north-west Pacific's basin is among the deepest; the Gulf of Mexico isn't.
		assert!(in_layer(DEEPEST_SEA, 160.0, 30.0));
		assert!(!in_layer(DEEPEST_SEA, -90.0, 25.0));
	}

	#[test]
	fn ice_and_deserts_are_where_they_belong() {
		let in_any =
			|outlines: &[&[i16]], lon: f32, lat: f32| outlines.iter().any(|o| inside(o, lon, lat));
		// Inland Greenland is ice; the Sahara, Arabia's Empty Quarter and Australia's Great
		// Sandy and Simpson deserts are sand; the Amazon, the Congo and Western Europe are
		// neither.
		assert!(in_any(ICE, -40.0, 72.0));
		for (lon, lat) in [(10.0, 23.0), (50.0, 20.0), (124.0, -21.0), (137.0, -25.0)] {
			assert!(in_layer(SAND, lon, lat), "({lon}, {lat}) is desert");
		}
		for (lon, lat) in [(-60.0, -5.0), (22.0, 0.0), (5.0, 48.0)] {
			assert!(
				!DRY_LAND.iter().any(|step| in_layer(step, lon, lat)) && !in_any(ICE, lon, lat),
				"({lon}, {lat})"
			);
		}
	}

	#[test]
	fn land_dries_in_steps_from_green_to_sand() {
		// Iowa, the Great Plains, Iran, the Horn of Africa and the Sahara's sand seas, each drier
		// than the last.
		let places = [
			(-94.0, 42.0),
			(-103.0, 38.0),
			(56.0, 33.0),
			(46.0, 6.0),
			(10.0, 23.0),
		];
		let dry = places.map(|(lon, lat)| DRY_LAND.map(|step| in_layer(step, lon, lat)));
		let steps = dry.map(|steps| steps.into_iter().filter(|&dry| dry).count());
		assert_eq!(steps, [0, 1, 2, 3, 4]);
	}

	#[test]
	fn dry_land_stops_at_the_coast() {
		// Every half degree of the globe, off the grid the land was traced on.
		for row in 0..360 {
			for column in 0..720 {
				let (lon, lat) = (column as f32 / 2.0 - 179.87, row as f32 / 2.0 - 89.87);
				if DRY_LAND.iter().any(|step| in_layer(step, lon, lat)) {
					let on_land = LAND.iter().any(|o| inside(o, lon, lat));
					assert!(on_land, "({lon}, {lat}) is dry but in the sea");
				}
			}
		}
	}

	#[test]
	fn filled_squares_match_the_outlines() {
		let land = filled(LAND);
		for (lon, lat) in [(134.0, -25.0), (20.0, 10.0), (-150.0, 0.0), (-30.0, 30.0)] {
			let expected = if on_land(lon, lat) { 1.0 } else { 0.0 };
			assert_eq!(land[square_at(lon, lat)], expected, "({lon}, {lat})");
		}
	}

	#[test]
	fn the_quick_angle_is_close_enough() {
		for step in 0..720 {
			let angle = step as f32 / 2.0 - 179.9;
			let (y, x) = angle.to_radians().sin_cos();
			assert!((quick_angle(y, x) - angle).abs() < 0.02, "{angle}");
		}
	}

	#[test]
	fn a_spot_finds_its_square_and_wraps_round_the_map() {
		let place = on_globe(20.0, 10.0);
		let spot = Spot::new(place);
		assert!(spot.squares.contains(&square_at(20.01, 9.99)));
		assert!((spot.shares.iter().sum::<f32>() - 1.0).abs() < 1e-4);
		// Right at longitude 180, it mixes the map's last column with its first.
		let columns = Spot::new(on_globe(180.0, 0.0)).squares.map(|s| s % COLUMNS);
		assert!(columns.contains(&0) && columns.contains(&(COLUMNS - 1)));
	}

	#[test]
	fn coasts_take_the_lands_color_out_to_sea() {
		let mut sea = vec![1.0; COLUMNS * ROWS];
		let mut colors = vec![[0.0; 3]; COLUMNS * ROWS];
		let island = square_at(0.1, 0.1);
		sea[island] = 0.0;
		colors[island] = [0.5, 0.4, 0.3];
		let carried = carried_out_to_sea(&colors, &sea);
		for channel in 0..3 {
			let off = carried[island + 1][channel] - colors[island][channel];
			assert!(off.abs() < 1e-4, "{:?}", carried[island + 1]);
		}
	}

	#[test]
	fn halving_a_map_keeps_its_average_and_its_places() {
		// One white square in the bottom right corner of a map 4 wide and 2 high.
		assert_eq!(halved(&[0, 0, 0, 0, 0, 0, 0, 200], 4), [0, 50]);
		// Clouds over a wide patch are the average of those over it.
		let mut map = vec![0; COLUMNS * ROWS];
		for row in map.chunks_mut(COLUMNS) {
			for pair in row.chunks_mut(2) {
				pair[0] = 200;
			}
		}
		let clouds = smaller_and_smaller(map);
		let maps = Maps {
			clouds,
			..Maps::new(0)
		};
		let square = (1.0 / PER_DEGREE).to_radians();
		for longitude in [0.0, 0.1, 0.3, -179.95] {
			let wide = maps.clouds(on_globe(longitude, 10.0), 2.0 * square);
			assert!((wide - 100.0 / 255.0).abs() < 0.01, "{wide}");
		}
	}

	#[test]
	fn cloud_edges_are_feathered_without_sharp_bends() {
		// Clear sky west of longitude 0, solid cloud east of it.
		let mut map = vec![0; COLUMNS * ROWS];
		for row in map.chunks_mut(COLUMNS) {
			row[COLUMNS / 2..].fill(255);
		}
		let maps = Maps {
			clouds: smaller_and_smaller(map),
			..Maps::new(0)
		};
		// Looked at ten times in every square, from two squares before the edge to two after.
		let covers: Vec<f32> = (-20..=20)
			.map(|k| maps.clouds(on_globe(k as f32 / 10.0 / PER_DEGREE, 10.0), 0.0))
			.collect();
		assert!(covers[0] < 0.01 && covers[40] > 0.99, "{covers:?}");
		let steps: Vec<f32> = covers.windows(2).map(|pair| pair[1] - pair[0]).collect();
		for pair in steps.windows(2) {
			// Mixing only the nearest squares, the slope would jump by 0.1 at once.
			assert!((pair[1] - pair[0]).abs() < 0.03, "{steps:?}");
		}
	}

	#[test]
	fn sharing_a_map_out_keeps_every_square_in_its_place() {
		let squares = every_square(|square| square);
		assert!(squares.into_iter().eq(0..COLUMNS * ROWS));
	}

	#[test]
	fn clouds_gather_in_the_wet_belts_with_gaps_between() {
		// The mean cover, and the share that is clear, round the globe at one latitude.
		let round = |latitudes: [f32; 2]| {
			let covers: Vec<f32> = latitudes
				.into_iter()
				.flat_map(|latitude| {
					(-180..180).map(move |lon| cloud_cover(lon as f32, latitude, 0))
				})
				.collect();
			assert!(covers.iter().all(|cover| (0.0..=1.0).contains(cover)));
			let clear = covers.iter().filter(|cover| **cover < 0.02).count();
			let count = covers.len() as f32;
			(covers.iter().sum::<f32>() / count, clear as f32 / count)
		};
		let (stormy, dry) = (round([55.0, -55.0]), round([24.0, -24.0]));
		assert!(stormy.0 > dry.0, "{stormy:?} {dry:?}");
		assert!(stormy.1 > 0.1 && dry.1 > 0.4, "{stormy:?} {dry:?}");
	}

	/// The clouds of `weather`, looked at every few degrees.
	fn sky(weather: u32) -> Vec<f32> {
		let row = |lat: i32| {
			(-180..180)
				.step_by(3)
				.map(move |lon| cloud_cover(lon as f32, lat as f32, weather))
		};
		(-75..=75).step_by(3).flat_map(row).collect()
	}

	#[test]
	fn every_weather_has_its_own_clouds_but_about_as_many() {
		let skies: Vec<Vec<f32>> = (0..12)
			.map(|k| sky((crate::lines::unit(k) * 4e9) as u32))
			.collect();
		let average = |sky: &[f32]| sky.iter().sum::<f32>() / sky.len() as f32;
		for (k, sky) in skies.iter().enumerate() {
			let cover = average(sky);
			assert!((0.12..0.3).contains(&cover), "{cover}");
			// No two skies have clouds in the same places.
			for other in &skies[..k] {
				let apart: Vec<f32> = sky.iter().zip(other).map(|(a, b)| (a - b).abs()).collect();
				assert!(average(&apart) > 0.5 * cover, "{}", average(&apart));
			}
		}
	}
}
