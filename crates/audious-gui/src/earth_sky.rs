//! The Earth visualizer's sky: the real sun, Moon, planets and stars, where they are right now.
//!
//! **The sun.** Where the sun is overhead is worked out from the clock (see
//! [`sun_direction`]), so the day side of the globe is the real day side, with the season's
//! tilt. In the picture it is a burnt-out disc in a warm, layered halo, whose glow spills over
//! the Earth's edge (see [`paint_sun`] and [`paint_spark`]).
//!
//! **The Moon** is in its real place, as seen from the camera (see [`moon_place`] and
//! [`moon_from`]), with its real face from NASA's
//! CGI Moon Kit (see [`crate::earth_moon::MOON_FACE`]), turned the way the Moon's north points
//! and lit by the sun the way its dusty ground scatters light (see [`moon_shade`]), so its
//! phase comes from the light itself, with a faint earthshine on the dark side.
//!
//! **The stars** are the 5,000 or so the eye can see, from ESA's Hipparcos Catalogue (see
//! [`crate::earth_stars::BRIGHT_STARS`]), in their real places as the Earth turns under them,
//! each giving its true share of light in its real color, from how hot it is.
//!
//! **The planets** the eye can see, Mercury, Venus, Mars, Jupiter and Saturn, are drawn like
//! stars, in their real places among them (see [`crate::earth_planets`]).

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{Bounds, BoxShadow, Corners, Hsla, Pixels, Point, Window, fill, hsla, point, px, size};

use crate::canyon::smoothstep;
use crate::earth::EarthColors;
use crate::earth_globe::{
	Camera, Vector, cross, degrees, dot, fill_path, length, limb_point, normalised, plus,
	project_far, scaled, squashed, stretched_unit, surface,
};
use crate::earth_moon::{MOON_FACE, MOON_FACE_CELLS};
use crate::earth_planets::{Planet, planets_at};
use crate::earth_stars::BRIGHT_STARS;
use crate::lava_lamp::mix;

/// The size of a star's dot (pixels): a little over a pixel, so even the faintest don't blur
/// away to nothing. Only stars brighter than [`STAR_FULL`] are drawn bigger (see
/// [`star_look`]).
const STAR_SIZE: f32 = 1.4;

/// The magnitude (brightness; smaller is brighter) drawn as a dot at full strength. Every
/// other star gets its true share of that light (see [`star_light`]), so this sets how bright
/// the whole sky is without changing how the stars compare: a smaller number dims them all,
/// a bigger one brightens them all.
const STAR_FULL: f32 = 1.0;

/// The biggest dot (pixels) drawn at its true share of light, about the size of the brightest
/// star's, and how fast bigger ones grow past it (1 would be in full). Venus gives 20 times the
/// light of the brightest star, and would be a plain disc instead of a point of light (see
/// [`planet_look`]).
const PLANET_TRUE_SIZE: f32 = 4.3;
const PLANET_GROWTH: f32 = 0.2;
/// How far from the sun (degrees) a planet starts to come out of its glare, and is clear of it.
const PLANET_CLEAR: (f32, f32) = (4.0, 12.0);

/// How a screen shows brightness (its gamma): a dot at opacity `a` over black gives about
/// `a` to this power of the dot's full light.
const SCREEN_GAMMA: f32 = 2.2;

/// The Moon's radius (Earth radii). It is drawn life-size, like the sun (see [`SUN_DISC`]).
const MOON_RADIUS: f32 = 0.2725;

/// The most tiles the Moon's face is painted with, across and down: as many as there are cells in
/// [`MOON_FACE`], as more would show nothing new.
const MOST_MOON_TILES: usize = MOON_FACE_CELLS;

/// How many corners the Moon's round edge has.
const MOON_POINTS: usize = 96;

/// How bright the Moon's night side is when the Earth, seen from the Moon, is full (as a share
/// of full sunlight): sunlight bounced off the Earth, the "earthshine" that lets a thin crescent's
/// dark side be made out.
const EARTHSHINE: f32 = 0.1;

/// Where the pole of the sun's yearly path round the sky (the ecliptic's north pole) is among
/// the stars: right ascension and declination (degrees). The Moon's axis points within a
/// degree and a half of it, so it is the Moon's north (see [`moon_face`]).
const ECLIPTIC_POLE: (f32, f32) = (270.0, 66.56);

/// How many corners the outline of a town's or a star's dot has: enough to look round at a few pixels wide.
pub const DOT_POINTS: usize = 8;

/// How wide the sun's disc is (an angle, radians): 0.53 degrees, the real sun's size seen from
/// the Earth or anywhere in orbit round it.
const SUN_DISC: f32 = 0.0093;
/// How wide the glow burnt in right round it is, as a camera draws it.
const SUN_CORE: f32 = 2.3 * SUN_DISC;
/// How far the disc's color is paled from the halo's orange towards white.
const SUN_DISC_WHITE: f32 = 0.8;
/// The flash as the sun crosses the Earth's edge: how far above the edge the sun is (an angle,
/// radians) as it starts to swell, and how far below as the last of it goes. It lasts just as
/// long as the edge cuts the sun's disc: any sooner and the sun flares up in open sky, any later
/// and there is light with no sun to come from. It is far bigger than the real one, for the show.
const FLASH: (f32, f32) = (0.5 * SUN_DISC, -0.5 * SUN_DISC);
/// How wide the white-hot spot in its middle is at the height of the flash (an angle, radians).
const FLASH_CORE: f32 = 0.105;
/// How far outside the picture the sun can cross the edge before none of the flash is left (an
/// angle, radians). The flash fades over that distance, so it doesn't snap on or off as the
/// camera turns.
const FLASH_OUTSIDE: f32 = 0.03;

/// The direction from the Earth's middle to the sun (one unit long, in the same frame as
/// [`surface`]) at `unix_seconds` after 1 January 1970, UTC.
///
/// This is the standard "low precision" sun position (good to about a hundredth of a degree
/// for centuries either side of 2000): the sun's place along its yearly path round the sky,
/// tilted by the Earth's axis to give its latitude (the season), and turned by the Earth's
/// daily spin to give the longitude where it is noon.
pub fn sun_direction(unix_seconds: f64) -> Vector {
	let days = days_since_2000(unix_seconds);
	let mean_longitude = (280.460 + 0.985_647_4 * days).to_radians();
	let mean_anomaly = (357.528 + 0.985_600_3 * days).to_radians();
	let ecliptic_longitude = mean_longitude
		+ 1.915_f64.to_radians() * mean_anomaly.sin()
		+ 0.020_f64.to_radians() * (2.0 * mean_anomaly).sin();
	above_globe(ecliptic_longitude, 0.0, days)
}

/// Where the Moon is at `unix_seconds` after 1 January 1970, UTC: its direction from the
/// Earth's middle (one unit long, in the same frame as [`surface`]) and its distance (Earth
/// radii).
///
/// The Moon's path is far from a plain circle: the Earth's and the sun's pull keep changing its
/// speed, height and distance. Each line below is its average motion or one of the biggest of
/// those wobbles, from the Astronomical Almanac's short formula, which is good to about a
/// third of a degree (a little over half the Moon's width).
pub fn moon_place(unix_seconds: f64) -> (Vector, f32) {
	let days = days_since_2000(unix_seconds);
	let centuries = days / 36_525.0;
	// An angle that starts at `start` and turns `rate` in a century (both in degrees).
	let angle = |start: f64, rate: f64| (start + rate * centuries).to_radians();
	// How far round its path the Moon is from its nearest point to the Earth.
	let anomaly = angle(135.0, 477_198.87);
	let longitude = 218.32 + 481_267.881 * centuries + 6.29 * anomaly.sin()
		- 1.27 * angle(259.3, -413_335.36).sin()
		+ 0.66 * angle(235.7, 890_534.22).sin()
		+ 0.21 * angle(269.9, 954_397.74).sin()
		- 0.19 * angle(357.5, 35_999.05).sin()
		- 0.11 * angle(186.5, 966_404.03).sin();
	let latitude = 5.13 * angle(93.3, 483_202.02).sin() + 0.28 * angle(228.2, 960_400.89).sin()
		- 0.28 * angle(318.3, 6_003.15).sin()
		- 0.17 * angle(217.6, -407_332.21).sin();
	// How wide the Earth's radius looks from the Moon, which gives the distance.
	let parallax = 0.9508
		+ 0.0518 * anomaly.cos()
		+ 0.0095 * angle(259.3, -413_335.36).cos()
		+ 0.0078 * angle(235.7, 890_534.22).cos()
		+ 0.0028 * angle(269.9, 954_397.74).cos();
	(
		above_globe(longitude.to_radians(), latitude.to_radians(), days),
		(1.0 / parallax.to_radians().sin()) as f32,
	)
}

/// The Moon of `sky` as `camera` sees it: its direction (one unit long) and how far away it is
/// (Earth radii). The camera is a few Earth radii out and the Moon only about 60, so it can
/// look a few degrees away from where it is seen from the Earth's middle.
fn moon_from(camera: Camera, sky: Sky) -> (Vector, f32) {
	let way = plus(scaled(sky.moon, sky.moon_distance), scaled(camera.at, -1.0));
	(normalised(way), length(way))
}

/// Which way the Moon's face is turned, seen from the Earth (each one unit long, in the frame
/// of [`surface`]): its east (where Mare Crisium is), its north, and straight out of the face
/// towards the Earth.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MoonFace {
	east: Vector,
	north: Vector,
	toward_earth: Vector,
}

/// The Moon's face (see [`MoonFace`]) for a Moon in direction `moon` from the Earth, when the
/// Earth has turned `turn` under the stars (see [`star_turn`]). The Moon always turns the same
/// face to the Earth, with its north towards the ecliptic's north pole ([`ECLIPTIC_POLE`]), so
/// that is all it takes. (Its small nods, which let us see a little round its edges over a
/// month, are left out.)
fn moon_face(moon: Vector, turn: f32) -> MoonFace {
	let (right_ascension, declination) = ECLIPTIC_POLE;
	let pole = surface(
		right_ascension.to_radians() - turn,
		declination.to_radians(),
	);
	// The pole's part that is across our line of sight, not along it.
	let north = normalised(plus(pole, scaled(moon, -dot(pole, moon))));
	MoonFace {
		// Looking along `moon` with north up, this is to the right: the Moon's east.
		east: cross(moon, north),
		north,
		toward_earth: scaled(moon, -1.0),
	}
}

/// The middle of tile `(row, column)` of a grid of `tiles` by `tiles` over the Moon's face, as
/// `(east, north)` from -1 to 1 across the face seen straight on.
fn moon_tile_middle(row: usize, column: usize, tiles: usize) -> (f32, f32) {
	let tiles = tiles as f32;
	let east = -1.0 + (2.0 * column as f32 + 1.0) / tiles;
	let north = 1.0 - (2.0 * row as f32 + 1.0) / tiles;
	(east, north)
}

/// How bright the Moon's ground is (0 to 1) on average over a square of the face that reaches
/// `reach` each way from `(east, north)`, going by the cells of [`MOON_FACE`] in it.
fn moon_ground(east: f32, north: f32, reach: f32) -> f32 {
	let cells = MOON_FACE_CELLS as f32;
	// Right at the edge, a cell may count as past it and be empty, so look a cell further in.
	let furthest = 1.0 - std::f32::consts::SQRT_2 / cells;
	let inwards = (furthest / east.hypot(north).max(furthest)).min(1.0);
	let (east, north) = (east * inwards, north * inwards);
	// The first and last cells whose middles lie within reach of `middle`, or else the one there.
	let span = |middle: f32| {
		let place = |at: f32| ((at + 1.0) / 2.0 * cells).clamp(0.0, cells - 1.0);
		let first = (place(middle - reach) + 0.5) as usize;
		let end = (place(middle + reach) + 0.5) as usize;
		if first < end {
			first..end
		} else {
			let only = place(middle) as usize;
			only..only + 1
		}
	};
	let (mut sum, mut count) = (0.0, 0.0_f32);
	for row in &MOON_FACE[span(-north)] {
		for &cell in row[span(east)].iter().filter(|&&cell| cell > 0) {
			sum += f32::from(cell) / 255.0;
			count += 1.0;
		}
	}
	sum / count.max(1.0)
}

/// How sunlit a patch of the Moon looks (0 to 1), where `to_sun` is how much it faces the sun
/// and `to_viewer` how much it faces us (both the cosine of the angle, 1 head-on). The Moon's
/// dusty ground doesn't dim towards the edge the way a smooth ball does: light is scattered
/// back almost evenly, which is why a full Moon looks like a flat disc. This is the usual rule
/// for that ground (Lommel-Seeliger), scaled so a full Moon is 1 all over.
fn moon_shade(to_sun: f32, to_viewer: f32) -> f32 {
	if to_sun <= 0.0 {
		return 0.0;
	}
	(2.0 * to_sun / (to_sun + to_viewer.max(0.0))).min(1.0)
}

/// Days since noon UTC on 1 January 2000, the usual starting point for these formulas.
fn days_since_2000(unix_seconds: f64) -> f64 {
	unix_seconds / 86_400.0 - 10_957.5
}

/// The direction (in the frame of [`surface`]) of something at `longitude` and `latitude`
/// (radians) along the sun's yearly path round the sky (the "ecliptic"), `days` after noon on
/// 1 January 2000: tilted by the Earth's axis, then turned by the Earth's daily spin.
fn above_globe(longitude: f64, latitude: f64, days: f64) -> Vector {
	let axial_tilt = (23.439 - 0.000_000_4 * days).to_radians();
	let (x, y, z) = (
		latitude.cos() * longitude.cos(),
		latitude.cos() * longitude.sin(),
		latitude.sin(),
	);
	// Tilt by the Earth's axis to get the position against the equator.
	let (sin_tilt, cos_tilt) = axial_tilt.sin_cos();
	let (y, z) = (y * cos_tilt - z * sin_tilt, y * sin_tilt + z * cos_tilt);
	let declination = z.clamp(-1.0, 1.0).asin();
	let right_ascension = y.atan2(x);
	let longitude = (right_ascension - sidereal_turn(days)).rem_euclid(std::f64::consts::TAU);
	surface(longitude as f32, declination as f32)
}

/// How far the Earth has turned under the stars `days` after noon on 1 January 2000
/// (Greenwich sidereal time, radians, not wrapped): the right ascension of the stars right
/// above longitude 0.
fn sidereal_turn(days: f64) -> f64 {
	(280.460_618_37 + 360.985_647_366_29 * days).to_radians()
}

/// The same at `unix_seconds` after 1 January 1970, UTC, wrapped to 0 to a full turn.
pub fn star_turn(unix_seconds: f64) -> f32 {
	sidereal_turn(days_since_2000(unix_seconds)).rem_euclid(std::f64::consts::TAU) as f32
}

/// Where the sun, the Moon and the planets are, as seen from the Earth's middle, and how far the
/// Earth has turned under the stars (radians, see [`star_turn`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
	pub sun: Vector,
	pub moon: Vector,
	/// How far the Moon is from the Earth's middle (Earth radii).
	pub moon_distance: f32,
	pub stars: f32,
	pub planets: [Planet; 5],
}

/// The time by the system clock: seconds after 1 January 1970, UTC (or 0 without a working
/// clock).
pub fn unix_now() -> f64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0.0, |since| since.as_secs_f64())
}

/// The sun, the Moon, the planets and the stars at `seconds` after 1 January 1970, UTC.
pub fn sky_at(seconds: f64) -> Sky {
	let (moon, moon_distance) = moon_place(seconds);
	Sky {
		sun: sun_direction(seconds),
		moon,
		moon_distance,
		stars: star_turn(seconds),
		planets: planets_at(days_since_2000(seconds)),
	}
}

/// The direction (in the frame of [`surface`]) of `star` (`[right ascension, declination,
/// magnitude, color index]`, see [`BRIGHT_STARS`]) when the Earth has turned `turn` under the stars (see
/// [`star_turn`]): a star is right above the longitude that is its right ascension minus
/// the turn, at the latitude that is its declination.
fn star_direction(star: [i16; 4], turn: f32) -> Vector {
	let right_ascension = degrees(star[0]).to_radians();
	surface(right_ascension - turn, degrees(star[1]).to_radians())
}

/// Every star's direction before the Earth has turned at all (see [`star_direction`]), worked
/// out once, so each frame only has to turn them (see [`turned`]).
fn star_directions() -> &'static [Vector] {
	static DIRECTIONS: OnceLock<Vec<Vector>> = OnceLock::new();
	DIRECTIONS.get_or_init(|| {
		BRIGHT_STARS
			.iter()
			.map(|&star| star_direction(star, 0.0))
			.collect()
	})
}

/// `direction` (a star's, see [`star_directions`]) after the Earth has turned under the stars
/// by the angle whose sine and cosine are `spin`: the same as [`star_direction`] with that
/// turn, but with the sine and cosine worked out once for all the stars, not for each.
fn turned(direction: Vector, spin: (f32, f32)) -> Vector {
	let (sin, cos) = spin;
	let (x, y, z) = direction;
	(x * cos - z * sin, y, z * cos + x * sin)
}

/// How much light a star of magnitude `magnitude` gives, as a share of a star of magnitude
/// [`STAR_FULL`]: each magnitude is about 2.5 times less light, so 5 magnitudes are exactly
/// 100 times less.
fn star_light(magnitude: f32) -> f32 {
	10f32.powf(-0.4 * (magnitude - STAR_FULL))
}

/// The dot that shows `light` (see [`star_light`]) truly on screen, as `(diameter, opacity)`:
/// up to full light, a [`STAR_SIZE`] dot just opaque enough to give that share of light (see
/// [`SCREEN_GAMMA`]); beyond it, a fully opaque dot whose area grows with the extra light.
fn star_look(light: f32) -> (f32, f32) {
	if light <= 1.0 {
		(STAR_SIZE, light.max(0.0).powf(1.0 / SCREEN_GAMMA))
	} else {
		(STAR_SIZE * light.sqrt(), 1.0)
	}
}

/// The real color of a star with color index `b_minus_v` (B-V: how much fainter it is in blue
/// light than in yellow-green; about -0.3 for the hottest, bluest stars, 0.65 for the Sun and
/// 2 for the coolest, reddest ones), as a screen shows it.
///
/// Three steps: the color index gives the star's surface temperature (Ballesteros' formula);
/// the temperature gives the color of something glowing that hot (the Planckian locus, in
/// Kim et al.'s approximation, as CIE x and y); and that color is turned into the sRGB a
/// screen uses, scaled so its brightest part is full. Like the real sky, the colors are pale:
/// blue-white, white, warm white, and orange only for the coolest stars.
fn star_color(b_minus_v: f32) -> Hsla {
	// Worked out in f64, which keeps the formulas' published numbers exact.
	let bv = f64::from(b_minus_v.clamp(-0.4, 2.0));
	let kelvin = 4600.0 * (1.0 / (0.92 * bv + 1.7) + 1.0 / (0.92 * bv + 0.62));
	let t = kelvin.clamp(1667.0, 25_000.0);
	let x = if t < 4000.0 {
		-0.266_123_9e9 / t.powi(3) - 0.234_358_9e6 / t.powi(2) + 0.877_695_6e3 / t + 0.179_910
	} else {
		-3.025_846_9e9 / t.powi(3) + 2.107_037_9e6 / t.powi(2) + 0.222_634_7e3 / t + 0.240_390
	};
	let y = if t < 2222.0 {
		-1.106_381_4 * x.powi(3) - 1.348_110_2 * x.powi(2) + 2.185_558_32 * x - 0.202_196_83
	} else if t < 4000.0 {
		-0.954_947_6 * x.powi(3) - 1.374_185_93 * x.powi(2) + 2.091_370_15 * x - 0.167_488_67
	} else {
		3.081_758 * x.powi(3) - 5.873_386_7 * x.powi(2) + 3.751_129_97 * x - 0.370_014_83
	};
	// The color at full brightness (Y = 1), then in the screen's (linear) red, green and blue.
	let (cx, cz) = (x / y, (1.0 - x - y) / y);
	let red = 3.2406 * cx - 1.5372 - 0.4986 * cz;
	let green = -0.9689 * cx + 1.8758 + 0.0415 * cz;
	let blue = 0.0557 * cx - 0.2040 + 1.0570 * cz;
	let brightest = red.max(green).max(blue).max(1e-6);
	// The screen's brightness curve (sRGB gamma).
	let encode = |linear: f64| {
		let c = (linear / brightest).clamp(0.0, 1.0);
		if c <= 0.003_130_8 {
			12.92 * c
		} else {
			1.055 * c.powf(1.0 / 2.4) - 0.055
		}
	};
	gpui::Rgba {
		r: encode(red) as f32,
		g: encode(green) as f32,
		b: encode(blue) as f32,
		a: 1.0,
	}
	.into()
}

/// The real color of every star in [`BRIGHT_STARS`] (see [`star_color`]), worked out once.
fn star_colors() -> &'static [Hsla] {
	static COLORS: OnceLock<Vec<Hsla>> = OnceLock::new();
	COLORS.get_or_init(|| {
		BRIGHT_STARS
			.iter()
			.map(|star| star_color(f32::from(star[3]) / 100.0))
			.collect()
	})
}

/// Whether something infinitely far away in `direction`, `reach` pixels across on screen from its
/// middle, is wholly behind the globe, so drawing it would be wasted. Anything even partly beside
/// the globe is drawn, and the globe, painted later, covers the rest.
fn hidden_by_globe(camera: Camera, direction: Vector, reach: f32) -> bool {
	let distance = dot(camera.at, camera.at).sqrt();
	camera.clearance(direction) + 1.2 * reach / camera.focal * distance < 1.0
}

/// Paint the real stars, in their places for the Earth's `turn` under them (see [`star_turn`]),
/// in their real colors, more or less bright with the camera's `exposure`. They are painted
/// before the globe, which covers the ones behind it. Stars outside the picture (`bounds`) are
/// skipped.
///
/// They are paths, not quads with round corners: GPUI moves a quad's edges to whole pixels,
/// which makes dots this small blocky and jumpy. Each has a color of its own, so each is a
/// shape of its own.
pub fn paint_stars(
	bounds: Bounds<Pixels>,
	camera: Camera,
	turn: f32,
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let spin = turn.sin_cos();
	let stars = BRIGHT_STARS
		.iter()
		.zip(star_colors())
		.zip(star_directions());
	for ((&star, &real), &home) in stars {
		let look = star_look(star_light(f32::from(star[2]) / 100.0) * exposure);
		paint_star(
			bounds,
			camera,
			turned(home, spin),
			look,
			colors.star(real),
			window,
		);
	}
}

/// Paint the planets of `sky` among the stars, just like [`paint_stars`].
pub fn paint_planets(
	bounds: Bounds<Pixels>,
	camera: Camera,
	sky: Sky,
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let spin = sky.stars.sin_cos();
	for planet in sky.planets {
		let direction = turned(planet.direction, spin);
		let clear = clear_of_glare(direction, sky.sun, sun_shows(camera, sky.sun));
		let look = planet_look(star_light(planet.magnitude) * exposure * clear);
		let color = colors.star(star_color(planet.color_index));
		paint_star(bounds, camera, direction, look, color, window);
	}
}

/// How much of the light of a planet in `direction` isn't lost in the glare of the `sun` (0 to 1),
/// when that much of the sun `shows` (see [`sun_shows`]).
fn clear_of_glare(direction: Vector, sun: Vector, shows: f32) -> f32 {
	let angle = dot(direction, sun).clamp(-1.0, 1.0).acos().to_degrees();
	let (from, to) = PLANET_CLEAR;
	1.0 - shows * (1.0 - smoothstep(from, to, angle))
}

/// The dot for a planet giving `light`, as [`star_look`] gives a star's, but growing slower past
/// [`PLANET_TRUE_SIZE`].
fn planet_look(light: f32) -> (f32, f32) {
	let (diameter, alpha) = star_look(light);
	let extra = (diameter / PLANET_TRUE_SIZE).max(1.0);
	(diameter * extra.powf(PLANET_GROWTH - 1.0), alpha)
}

/// Paint the dot of a star or planet in `direction`, `look` (diameter and opacity) big and bright,
/// unless it is outside the picture (`bounds`) or behind the globe.
fn paint_star(
	bounds: Bounds<Pixels>,
	camera: Camera,
	direction: Vector,
	look: (f32, f32),
	color: Hsla,
	window: &mut Window,
) {
	let Some((x, y)) = project_far(camera, direction) else {
		return;
	};
	let (diameter, alpha) = look;
	let in_picture = bounds.dilate(px(diameter)).contains(&point(px(x), px(y)));
	if !in_picture || hidden_by_globe(camera, direction, diameter) {
		return;
	}
	if let Some(path) = fill_path(&[&dot_outline(x, y, diameter)]) {
		window.paint_path(path, color.opacity(alpha));
	}
}

/// Paint the Moon, if it is in view and not behind the globe: its real near side from NASA's
/// map (see [`crate::earth_moon`]), the dark seas and bright highlands, turned the way the
/// Moon's north is in the picture. It is made of square tiles about one screen pixel wide, each
/// lit by the real sun (see [`moon_shade`]), so the phase, its curved shadow line and the
/// ball's roundness all come from the light, and the night side keeps a faint earthshine.
///
/// The tiles stick out past the Moon's edge. A ring of plain space over them then cuts out a
/// clean circle.
///
/// They are paths, not one image: GPUI moves images to whole pixels of the screen, and the Moon
/// drifts so slowly that it would visibly jump from one to the next.
pub fn paint_moon(camera: Camera, sky: Sky, colors: EarthColors, window: &mut Window) {
	let (moon, away) = moon_from(camera, sky);
	let Some((x, y, radius)) = moon_on_screen(camera, moon, away) else {
		return;
	};
	let face = moon_face(moon, sky.stars);
	// How full the Earth looks from the Moon: full when the Moon is new.
	let earthshine = EARTHSHINE * (1.0 + dot(sky.moon, sky.sun)) / 2.0;
	// Which way the Moon's east and north point on screen (pixels per Moon radius).
	let on_screen = |v: Vector| (dot(v, camera.right), -dot(v, camera.up));
	let (east, north) = (on_screen(face.east), on_screen(face.north));
	let corner = |e: f32, n: f32| {
		point(
			px(x + radius * (e * east.0 + n * north.0)),
			px(y + radius * (e * east.1 + n * north.1)),
		)
	};
	let (space, ground) = (colors.behind_moon(), colors.moon());
	let tiles = moon_tiles(radius * window.scale_factor());
	// Half a tile's width, in Moon radii.
	let half = 1.0 / tiles as f32;
	for row in 0..tiles {
		for column in 0..tiles {
			let (e, n) = moon_tile_middle(row, column, tiles);
			if !touches_moon(e, n, half) {
				continue;
			}
			// A tile whose middle is past the edge looks like the edge itself.
			let inwards = 1.0 / e.hypot(n).max(1.0);
			let (seen_e, seen_n) = (e * inwards, n * inwards);
			let out = (1.0 - seen_e * seen_e - seen_n * seen_n).max(0.0).sqrt();
			let normal = plus(
				plus(scaled(face.east, seen_e), scaled(face.north, seen_n)),
				scaled(face.toward_earth, out),
			);
			let light = (moon_shade(dot(normal, sky.sun), out) + earthshine).min(1.0);
			let color = mix(space, ground, moon_ground(seen_e, seen_n, half) * light);
			// Each tile reaches one further right and down, under the tiles painted after it, so
			// that no space shows through the seams.
			let (left, right) = (e - half, e + 3.0 * half);
			let (top, bottom) = (n + half, n - 3.0 * half);
			let outline = [
				corner(left, top),
				corner(right, top),
				corner(right, bottom),
				corner(left, bottom),
			];
			if let Some(path) = fill_path(&[&outline]) {
				window.paint_path(path, color);
			}
		}
	}
	let edge = round_outline::<MOON_POINTS>(x, y, 2.0 * radius);
	// The furthest a tile sticks out: two tiles, corner to corner, and a pixel for its soft edge.
	let past = radius * (1.0 + 4.0 * half * std::f32::consts::SQRT_2) + 1.0;
	let around = round_outline::<MOON_POINTS>(x, y, 2.0 * past);
	// One outline inside the other cuts a hole, which makes it a ring.
	if let Some(ring) = fill_path(&[&around, &edge]) {
		window.paint_path(ring, space);
	}
}

/// How many tiles across and down to paint a Moon with, whose radius is `radius` screen pixels:
/// about one for each pixel.
fn moon_tiles(radius: f32) -> usize {
	((2.0 * radius).ceil() as usize).clamp(1, MOST_MOON_TILES)
}

/// Whether any of the tile that reaches `half` each way from `(east, north)` is on the Moon's
/// face.
fn touches_moon(east: f32, north: f32, half: f32) -> bool {
	let nearest = |middle: f32| (middle.abs() - half).max(0.0);
	nearest(east).hypot(nearest(north)) < 1.0
}

/// Where the Moon, `away` Earth radii from the camera in direction `moon`, is on screen and its radius, as `(x, y, radius)` (pixels),
/// or `None` if it is behind the camera or wholly behind the globe. While it is only partly
/// behind, it is drawn whole and the globe, painted later, covers its part of it.
fn moon_on_screen(camera: Camera, moon: Vector, away: f32) -> Option<(f32, f32, f32)> {
	let (x, y) = project_far(camera, moon)?;
	let radius = (camera.focal * MOON_RADIUS / away).max(2.0);
	// A pixel more, for the soft edge.
	(!hidden_by_globe(camera, moon, radius + 1.0)).then_some((x, y, radius))
}

/// The color of the sun's disc and core: the halo's color paled towards white, as it burns
/// out, while the halo round it keeps the sun's full warm color.
fn sun_disc_color(color: Hsla) -> Hsla {
	mix(color, hsla(0.0, 0.0, 1.0, 1.0), SUN_DISC_WHITE)
}

/// Paint the sun, if it is in view: a pale, hot disc with a soft edge. It is drawn before the
/// globe, which hides what is behind it. The wide glare round it belongs to the light's sheet (see
/// [`crate::earth_light`]).
pub fn paint_sun(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let Some((x, y)) = project_far(camera, sun) else {
		return;
	};
	let shows = sun_shows(camera, sun);
	if shows <= 0.0 {
		return;
	}
	let color = sun_disc_color(colors.sun_glow());
	// The glow is wider than the disc, so it would still peep over the globe's edge once the disc
	// is behind it: it fades as the disc goes.
	glow(window, x, y, SUN_CORE * camera.focal, color.opacity(shows));
	let disc = SUN_DISC * camera.focal;
	window.paint_quad(fill(circle(x, y, disc), color).corner_radii(px(disc / 2.0)));
}

/// How far the middle of the sun is above the globe's edge, as the camera sees it (an angle,
/// radians; below zero behind the globe), or `None` if it is behind the camera.
fn sun_above(camera: Camera, sun: Vector) -> Option<f32> {
	if dot(sun, camera.forward) <= 0.0 {
		return None;
	}
	let away = length(camera.round_at);
	let angle = |clearance: f32| (clearance / away).min(1.0).asin();
	Some(angle(camera.clearance(sun)) - angle(1.0))
}

/// How much of the sun's light is in sight (0 to 1): all of it until the globe's edge reaches the
/// middle of its disc, then less and less until the disc is wholly behind.
pub fn sun_shows(camera: Camera, sun: Vector) -> f32 {
	sun_above(camera, sun).map_or(0.0, |above| smoothstep(-0.5 * SUN_DISC, 0.0, above))
}

/// How strong the flash of the sun crossing the globe's edge is (0 to 1): it swells once the sun's
/// disc touches the edge, is strongest as the sun is cut in half by it, and is gone once the
/// sun is wholly behind (see [`FLASH`]). There is none if that happens outside the picture:
/// its light would flood in with no sun to be seen.
pub fn sun_flash(camera: Camera, sun: Vector) -> f32 {
	let (start, end) = FLASH;
	let Some(above) = sun_above(camera, sun) else {
		return 0.0;
	};
	// Squared, so most of it comes in the last moments.
	let flash = smoothstep(start, 0.0, above).powi(2) * smoothstep(end, 0.0, above);
	if flash <= 0.0 {
		return 0.0;
	}
	let Some((x, y)) = project_far(camera, flash_place(camera, sun)) else {
		return 0.0;
	};
	flash * smoothstep(FLASH_OUTSIDE * camera.focal, 0.0, camera.outside(x, y))
}

/// Where the middle of the flash is seen (a direction from the camera): on the sun itself, so
/// the two never come apart, or on the globe's edge where the sun went once it is behind.
pub fn flash_place(camera: Camera, sun: Vector) -> Vector {
	if sun_above(camera, sun).is_some_and(|above| above >= 0.0) {
		return sun;
	}
	let edge = squashed(limb_point(camera, stretched_unit(sun)));
	normalised(plus(edge, scaled(camera.at, -1.0)))
}

/// Paint the white-hot heart of the flash as the sun crosses the globe's edge (see
/// [`sun_flash`] and [`flash_place`]). It is drawn over the globe, like glare in a lens.
/// The wide glow round it belongs to the light's sheet (see [`crate::earth_light`]).
pub fn paint_flash(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let flash = sun_flash(camera, sun);
	if flash <= 0.01 {
		return;
	}
	let Some((x, y)) = project_far(camera, flash_place(camera, sun)) else {
		return;
	};
	let hot = mix(colors.sun_glow(), hsla(0.0, 0.0, 1.0, 1.0), 0.95).opacity(flash);
	glow(window, x, y, FLASH_CORE * flash * camera.focal, hot);
}

/// Paint a soft round glow `diameter` pixels across centred on `(x, y)`.
pub fn glow(window: &mut Window, x: f32, y: f32, diameter: f32, color: Hsla) {
	window.paint_drop_shadows(
		circle(x, y, diameter),
		Corners::all(px(diameter / 2.0)),
		&[BoxShadow {
			color,
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(diameter / 2.0),
			spread_radius: px(0.0),
			inset: false,
		}],
	);
}

/// The square around a circle `diameter` pixels wide centred on `(x, y)`.
pub fn circle(x: f32, y: f32, diameter: f32) -> Bounds<Pixels> {
	let radius = diameter / 2.0;
	Bounds::new(
		point(px(x - radius), px(y - radius)),
		size(px(diameter), px(diameter)),
	)
}

/// The outline of a round dot `diameter` pixels wide around `(x, y)`.
pub fn dot_outline(x: f32, y: f32, diameter: f32) -> [Point<Pixels>; DOT_POINTS] {
	round_outline(x, y, diameter)
}

/// The outline, with `POINTS` corners, of a circle `diameter` pixels wide around `(x, y)`.
fn round_outline<const POINTS: usize>(x: f32, y: f32, diameter: f32) -> [Point<Pixels>; POINTS] {
	let radius = diameter / 2.0;
	std::array::from_fn(|k| {
		let (sin, cos) = (std::f32::consts::TAU * k as f32 / POINTS as f32).sin_cos();
		point(px(x + radius * cos), px(y + radius * sin))
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::f32::consts::TAU;

	use gpui::hsla;

	use crate::earth_globe::{Aim, longitude_of, surface};
	use crate::earth_shots::compass;

	fn close(a: Vector, b: Vector) -> bool {
		length(plus(a, scaled(b, -1.0))) < 1e-5
	}

	/// The sun's latitude (degrees) at `unix_seconds`.
	fn sun_latitude(unix_seconds: f64) -> f32 {
		sun_direction(unix_seconds).1.asin().to_degrees()
	}

	#[test]
	fn the_sun_follows_the_seasons() {
		// The June and December solstices and the March equinox of 2024.
		assert!((sun_latitude(1_718_916_660.0) - 23.44).abs() < 0.1);
		assert!((sun_latitude(1_734_772_800.0) + 23.44).abs() < 0.1);
		assert!(sun_latitude(1_710_903_960.0).abs() < 0.1);
	}

	#[test]
	fn noon_follows_the_clock() {
		// Mid-April, when sundials and clocks agree: at 12:00 UTC the sun is over Greenwich,
		// and six hours later a quarter of the way round to the west.
		let noon = longitude_of(sun_direction(1_713_182_400.0)).to_degrees();
		let evening = longitude_of(sun_direction(1_713_204_000.0)).to_degrees();
		assert!(noon.abs() < 1.0, "{noon}");
		assert!((evening + 90.0).abs() < 1.0, "{evening}");
	}

	#[test]
	fn the_moon_lines_up_with_the_sun_at_new_and_full_moon() {
		// The total solar eclipse of 8 April 2024, and the full moon of 23 April 2024.
		let new = 1_712_600_460.0;
		let full = 1_713_916_140.0;
		assert!(dot(moon_place(new).0, sun_direction(new)) > 0.9999);
		assert!(dot(moon_place(full).0, sun_direction(full)) < -0.98);
	}

	#[test]
	fn the_moon_is_where_the_astronomers_put_it() {
		// The worked example in Meeus' "Astronomical Algorithms": 12 April 1992, 0:00, right
		// ascension 134.688 degrees, declination 13.768, 368,410 km (57.76 Earth radii) away.
		let when = 703_036_800.0;
		let (moon, distance) = moon_place(when);
		let expected = surface(
			134.688_f32.to_radians() - star_turn(when),
			13.768_f32.to_radians(),
		);
		let off = length(plus(moon, scaled(expected, -1.0))).to_degrees();
		assert!(off < 0.35, "{off} degrees off");
		assert!((distance - 57.76).abs() < 0.3, "{distance}");
	}

	#[test]
	fn the_moon_looks_shifted_from_beside_the_earth() {
		let c = camera_at(0.0);
		let sky = |moon: Vector| Sky {
			sun: c.up,
			moon,
			moon_distance: 60.0,
			stars: 0.0,
			planets: planets_at(0.0),
		};
		// Straight ahead past the Earth, it is in the same direction, only further away.
		let (ahead, away) = moon_from(c, sky(c.forward));
		assert!(close(ahead, c.forward));
		assert!((away - 63.0).abs() < 0.1, "{away}");
		// Off to the side, it looks shifted ahead by the angle of 3 radii at 60.
		let (side, _) = moon_from(c, sky(c.right));
		let shift = dot(side, c.forward).asin();
		assert!((shift - (3.0_f32 / 60.0).atan()).abs() < 1e-3, "{shift}");
	}

	/// The brightness of the cell of [`MOON_FACE`] where the Moon's `longitude` and `latitude`
	/// (degrees) are, on its near side.
	fn moon_cell_at(longitude: f32, latitude: f32) -> u8 {
		let (lon, lat) = (longitude.to_radians(), latitude.to_radians());
		let (east, north) = (lat.cos() * lon.sin(), lat.sin());
		let cells = MOON_FACE_CELLS as f32;
		let column = ((east + 1.0) / 2.0 * cells) as usize;
		let row = ((1.0 - north) / 2.0 * cells) as usize;
		MOON_FACE[row][column]
	}

	#[test]
	fn the_moon_face_data_is_a_round_disc() {
		let cells = MOON_FACE_CELLS;
		let on_moon = MOON_FACE.iter().flatten().filter(|&&b| b > 0).count();
		// About a quarter of pi of the square grid is inside the circle.
		let expected = std::f32::consts::FRAC_PI_4 * (cells * cells) as f32;
		assert!(
			(on_moon as f32 - expected).abs() < 0.03 * expected,
			"{on_moon} cells"
		);
		// Every cell whose middle is inside the disc has a brightness, and no other does.
		for (row, values) in MOON_FACE.iter().enumerate() {
			for (column, &value) in values.iter().enumerate() {
				let (e, n) = moon_tile_middle(row, column, cells);
				assert_eq!(value > 0, e * e + n * n <= 1.0, "cell {row}, {column}");
			}
		}
	}

	#[test]
	fn the_moon_seas_are_dark_and_where_they_belong() {
		// West and east: Mare Nubium is dark, the highlands mirrored east of it are bright.
		assert!(moon_cell_at(-17.0, -21.0) + 40 < moon_cell_at(17.0, -21.0));
		// North and south: Mare Imbrium is dark, the highlands mirrored south of it bright.
		assert!(moon_cell_at(-16.0, 33.0) + 40 < moon_cell_at(-16.0, -33.0));
		// Mare Tranquillitatis, where Apollo 11 landed, is one of the darkest seas.
		assert!(moon_cell_at(31.0, 8.5) < 110);
	}

	#[test]
	fn the_moon_has_a_tile_for_each_pixel_up_to_its_finest_detail() {
		assert_eq!(moon_tiles(14.0), 28);
		assert_eq!(moon_tiles(14.2), 29);
		assert_eq!(moon_tiles(500.0), MOST_MOON_TILES);
		assert!(moon_tiles(0.0) > 0);
	}

	#[test]
	fn every_tile_on_the_moon_has_ground_however_many_there_are() {
		for tiles in 4..=MOST_MOON_TILES {
			let half = 1.0 / tiles as f32;
			for row in 0..tiles {
				for column in 0..tiles {
					let (e, n) = moon_tile_middle(row, column, tiles);
					if !touches_moon(e, n, half) {
						continue;
					}
					let inwards = 1.0 / e.hypot(n).max(1.0);
					let ground = moon_ground(e * inwards, n * inwards, half);
					assert!(
						(0.2..=1.0).contains(&ground),
						"{ground} at {row}, {column} of {tiles}"
					);
				}
			}
		}
	}

	#[test]
	fn the_moon_face_is_square_to_our_line_of_sight() {
		let now = 1_766_300_000.0;
		let (moon, _) = moon_place(now);
		let face = moon_face(moon, star_turn(now));
		for axis in [face.east, face.north, face.toward_earth] {
			assert!((length(axis) - 1.0).abs() < 1e-4);
		}
		assert!(dot(face.east, face.north).abs() < 1e-4);
		assert!(dot(face.east, moon).abs() < 1e-4);
		assert!(dot(face.north, moon).abs() < 1e-4);
		assert!(close(face.toward_earth, scaled(moon, -1.0)));
		// The Moon's north is roughly the sky's north.
		assert!(face.north.1 > 0.85);
		// Its east (Mare Crisium's side) faces the sky's west, as seen from the Earth: the
		// sky's east at the Moon is `cross(north pole, moon)`.
		assert!(dot(face.east, normalised(cross((0.0, 1.0, 0.0), moon))) < -0.85);
	}

	#[test]
	fn the_moon_is_flat_when_full_and_dark_past_its_shadow_line() {
		// Full: the sun behind us lights every patch evenly, from the middle to the edge.
		for facing in [1.0, 0.5, 0.1] {
			assert!((moon_shade(facing, facing) - 1.0).abs() < 1e-6);
		}
		// Facing away from the sun: dark.
		assert_eq!(moon_shade(-0.2, 1.0), 0.0);
		assert_eq!(moon_shade(0.0, 1.0), 0.0);
		// Half: the middle of the face is lit at a slant, dimmer near the shadow line.
		assert!(moon_shade(0.2, 0.98) < moon_shade(0.7, 0.7));
		assert!(moon_shade(0.2, 0.98) > 0.0);
	}

	#[test]
	fn hot_stars_are_blue_and_cool_stars_orange() {
		// Rigel (B-V -0.03): blue-white. Its blue is full, its red lower.
		let rigel = star_color(-0.03).to_rgb();
		assert!(rigel.b > 0.99 && rigel.r < rigel.b - 0.1, "{rigel:?}");
		// The Sun (0.65): close to white, a little warm.
		let sun = star_color(0.65).to_rgb();
		assert!(sun.r > 0.99 && sun.b > 0.8 && sun.b < sun.r, "{sun:?}");
		// Betelgeuse (1.5, about 3,800 kelvin): pale orange, with much less blue than red.
		let betelgeuse = star_color(1.5).to_rgb();
		assert!(
			betelgeuse.r > 0.99 && betelgeuse.b < 0.65 && betelgeuse.g < 0.85,
			"{betelgeuse:?}"
		);
		// Hotter means bluer all the way along.
		let blue_share = |bv: f32| {
			let c = star_color(bv).to_rgb();
			c.b - c.r
		};
		for bv in [-0.3, 0.0, 0.3, 0.6, 1.0, 1.5] {
			assert!(blue_share(bv) > blue_share(bv + 0.3), "{bv}");
		}
	}

	#[test]
	fn turning_a_stored_direction_matches_working_it_out_afresh() {
		for (i, &star) in BRIGHT_STARS.iter().enumerate().step_by(97) {
			for turn in [0.0, 0.7, 2.5, 5.9] {
				let stored = turned(star_directions()[i], f32::sin_cos(turn));
				assert!(
					close(stored, star_direction(star, turn)),
					"star {i}, turn {turn}"
				);
			}
		}
	}

	#[test]
	fn the_theme_colors_tint_stars_but_natural_shows_them_true() {
		let orange = star_color(1.5);
		assert_eq!(EarthColors::Natural.star(orange), orange);
		let theme = EarthColors::Theme {
			band: hsla(0.0, 0.0, 0.1, 1.0),
			accent: hsla(0.6, 0.5, 0.5, 1.0),
		};
		assert_ne!(theme.star(orange), orange);
		// Every star has a color worked out, one for each.
		assert_eq!(star_colors().len(), BRIGHT_STARS.len());
	}

	#[test]
	fn the_brightest_star_is_sirius_in_its_real_place() {
		// Sirius: right ascension 101.29 degrees, declination -16.72, magnitude -1.44.
		let [right_ascension, declination, magnitude, _] = BRIGHT_STARS[0];
		assert!((degrees(right_ascension) - 101.29).abs() < 0.05);
		assert!((degrees(declination) + 16.72).abs() < 0.05);
		assert!((degrees(magnitude) + 1.44).abs() < 0.05);
		// Brightest first, and none fainter than the faintest size is meant for.
		assert!(BRIGHT_STARS.windows(2).all(|pair| pair[0][2] <= pair[1][2]));
		let faintest = BRIGHT_STARS[BRIGHT_STARS.len() - 1][2];
		assert!(degrees(faintest) <= 6.0);
	}

	#[test]
	fn the_pole_star_stays_over_the_north_pole() {
		// Polaris, the only star this bright within a degree of the pole.
		let polaris: Vec<[i16; 4]> = BRIGHT_STARS
			.iter()
			.copied()
			.filter(|star| degrees(star[1]) > 89.0)
			.collect();
		assert_eq!(polaris.len(), 1);
		for turn in [0.0, 1.0, 4.0] {
			let direction = star_direction(polaris[0], turn);
			assert!((length(direction) - 1.0).abs() < 1e-4);
			assert!(direction.1 > 0.999, "{direction:?}");
		}
	}

	#[test]
	fn a_star_is_overhead_where_the_earth_has_turned_to_it() {
		// A star on the sky's equator at right ascension 90 degrees, after the Earth has
		// turned 90 degrees under the stars: right above longitude 0, latitude 0.
		let star = [9000, 0, 0, 0];
		assert!(close(star_direction(star, TAU / 4.0), surface(0.0, 0.0)));
		// Half a turn later it is over longitude 180.
		assert!(close(
			star_direction(star, TAU * 3.0 / 4.0),
			surface(TAU / 2.0, 0.0)
		));
	}

	#[test]
	fn the_earth_turns_under_the_stars_a_little_faster_than_the_sun() {
		// Noon UTC on 1 January 2000: Greenwich sidereal time was 280.46 degrees.
		let noon_2000 = 946_728_000.0;
		assert!((star_turn(noon_2000).to_degrees() - 280.46).abs() < 0.01);
		// A day later the stars are back almost where they were, about a degree further on
		// (they come round about 4 minutes earlier each day).
		let next_day = star_turn(noon_2000 + 86_400.0);
		let gained = (next_day - star_turn(noon_2000))
			.rem_euclid(TAU)
			.to_degrees();
		assert!((gained - 0.9856).abs() < 0.01, "{gained}");
	}

	#[test]
	fn stars_give_their_true_share_of_light() {
		// Five magnitudes fainter is exactly a hundred times less light.
		assert!((star_light(STAR_FULL) - 1.0).abs() < 1e-6);
		assert!((star_light(STAR_FULL + 5.0) - 0.01).abs() < 1e-6);
		// What a dot shows (opacity to the screen's gamma, times its area) matches its light,
		// both for faint stars (see-through dots) and bright ones (bigger dots).
		let shown = |light: f32| {
			let (diameter, alpha) = star_look(light);
			alpha.powf(SCREEN_GAMMA) * (diameter / STAR_SIZE).powi(2)
		};
		for magnitude in [-1.44, 0.0, STAR_FULL, 2.0, 4.0, 6.0] {
			let light = star_light(magnitude);
			assert!(
				(shown(light) - light).abs() < 1e-4 * light.max(1.0),
				"{magnitude}"
			);
		}
		// Sirius (-1.44) is drawn about three times as wide as a plain dot.
		let (sirius, _) = star_look(star_light(-1.44));
		assert!((sirius / STAR_SIZE - 3.08).abs() < 0.05, "{sirius}");
	}

	#[test]
	fn planets_look_like_stars_but_venus_stays_a_point_of_light() {
		// Up to the brightest star, a planet looks the same as a star.
		for magnitude in [1.5, 0.5, -1.4] {
			let light = star_light(magnitude);
			assert_eq!(planet_look(light), star_look(light), "{magnitude}");
		}
		// Brighter ones are still bigger, but never plain discs.
		let size = |magnitude: f32| planet_look(star_light(magnitude)).0;
		let (saturn, jupiter, venus) = (size(0.5), size(-2.4), size(-4.7));
		assert!(
			saturn < jupiter && jupiter < venus && venus < 6.0,
			"{venus}"
		);
	}

	#[test]
	fn planets_are_lost_in_the_suns_glare_unless_the_earth_hides_it() {
		let sun = surface(0.0, 0.0);
		let beside = |degrees: f32| surface(degrees.to_radians(), 0.0);
		assert_eq!(clear_of_glare(beside(1.0), sun, 1.0), 0.0);
		assert_eq!(clear_of_glare(beside(30.0), sun, 1.0), 1.0);
		assert_eq!(clear_of_glare(beside(1.0), sun, 0.0), 1.0);
	}

	#[test]
	fn dots_stay_exactly_where_they_are_put() {
		// Between whole pixels, where a quad would be moved.
		let (x, y) = (100.3, 50.7);
		let outline = dot_outline(x, y, 1.2);
		let middle = |along: fn(&Point<Pixels>) -> f32| {
			outline.iter().map(along).sum::<f32>() / DOT_POINTS as f32
		};
		assert!((middle(|p| f32::from(p.x)) - x).abs() < 1e-3);
		assert!((middle(|p| f32::from(p.y)) - y).abs() < 1e-3);
		for p in outline {
			let from_middle = (f32::from(p.x) - x).hypot(f32::from(p.y) - y);
			assert!((from_middle - 1.2 / 2.0).abs() < 1e-3);
		}
	}

	/// A camera three Earth radii out over `longitude`, looking straight down.
	fn camera_at(longitude: f32) -> Camera {
		camera_over(surface(longitude, 0.3))
	}

	fn camera_over(place: Vector) -> Camera {
		let aim = Aim {
			at: scaled(place, 3.0),
			forward: scaled(place, -1.0),
			up: compass(place).1,
			zoom: 2.0,
		};
		Camera::new(aim, 0.0, 0.0, 800.0, 400.0)
	}

	/// The direction `past` radians outside the globe's edge (or inside it, below 0).
	fn beside_edge(camera: Camera, past: f32) -> Vector {
		let edge = (1.0 / length(camera.at)).asin() + past;
		plus(
			scaled(camera.forward, edge.cos()),
			scaled(camera.right, edge.sin()),
		)
	}

	#[test]
	fn stars_and_the_moon_stay_drawn_until_wholly_behind_the_globe() {
		let c = camera_at(0.0);
		let reach = 4.0;
		let pixel = 1.0 / c.focal;
		assert!(!hidden_by_globe(c, beside_edge(c, 5.0 * pixel), reach));
		assert!(!hidden_by_globe(c, beside_edge(c, -2.0 * pixel), reach));
		assert!(hidden_by_globe(c, beside_edge(c, -20.0 * pixel), reach));
		assert!(hidden_by_globe(c, c.forward, reach));
		assert!(moon_on_screen(c, beside_edge(c, 0.0), 60.0).is_some());
		assert!(moon_on_screen(c, c.forward, 60.0).is_none());
	}

	#[test]
	fn the_sun_shows_only_once_it_is_past_the_edge() {
		let c = camera_at(0.0);
		assert_eq!(sun_shows(c, c.forward), 0.0);
		assert_eq!(sun_shows(c, scaled(c.forward, -1.0)), 0.0);
		assert_eq!(sun_shows(c, beside_edge(c, -0.05)), 0.0);
		assert_eq!(sun_shows(c, beside_edge(c, 0.2)), 1.0);
		let rising = sun_shows(c, beside_edge(c, -0.25 * SUN_DISC));
		assert!(rising > 0.0 && rising < 1.0, "{rising}");
	}

	#[test]
	fn the_sun_stays_bright_down_to_the_edge_and_flashes_there() {
		let c = camera_at(0.0);
		for above in [0.3, 0.1, 0.03, 0.01, 0.001] {
			assert_eq!(sun_shows(c, beside_edge(c, above)), 1.0, "{above}");
		}
		let flash = |above: f32| sun_flash(c, beside_edge(c, above));
		// It swells all the way down to the edge, then goes out behind it.
		assert!(flash(0.004) < flash(0.003) && flash(0.003) < flash(0.001));
		assert!(flash(0.0) > 0.98, "{}", flash(0.0));
		let setting = flash(-0.25 * SUN_DISC);
		assert!(setting > 0.2 && setting < 0.9, "{setting}");
		// No light is left once the sun's disc is wholly behind.
		assert_eq!(flash(-0.5 * SUN_DISC - 0.001), 0.0);
		assert_eq!(sun_flash(c, scaled(c.forward, -1.0)), 0.0);
		// There is none while the whole disc is still clear of the edge.
		for above in [0.5 * SUN_DISC + 0.001, 0.02, 0.2] {
			assert_eq!(flash(above), 0.0, "{above}");
		}
	}

	#[test]
	fn the_flash_sits_on_the_sun_until_the_sun_is_behind_the_edge() {
		let c = camera_at(0.0);
		for above in [0.05, 0.02, 0.001] {
			let sun = beside_edge(c, above);
			assert_eq!(flash_place(c, sun), sun, "{above}");
		}
		// Behind the edge it stays on the edge, and it doesn't jump on the way there.
		let apart = |a: Vector, b: Vector| length(plus(a, scaled(b, -1.0)));
		let last = flash_place(c, beside_edge(c, 0.0001));
		for above in [-0.0001, -0.02] {
			let place = flash_place(c, beside_edge(c, above));
			assert!(apart(place, last) < 0.002, "{above}");
		}
	}

	#[test]
	fn the_sun_only_flashes_where_the_picture_shows_it() {
		// A tall, narrow picture: the globe's top edge is in it, but its sides are cut off.
		let place = surface(0.0, 0.0);
		let aim = Aim {
			at: scaled(place, 3.0),
			forward: scaled(place, -1.0),
			up: compass(place).1,
			zoom: 4.0,
		};
		let c = Camera::new(aim, 0.0, 0.0, 200.0, 400.0);
		let edge = stretched_unit(c.at);
		let crossing = |towards: Vector| {
			let angle = (1.0 / length(c.round_at)).asin();
			let round = plus(scaled(edge, -angle.cos()), scaled(towards, angle.sin()));
			normalised(squashed(round))
		};
		assert!(sun_flash(c, crossing(c.up)) > 0.9);
		assert_eq!(sun_flash(c, crossing(c.right)), 0.0);
		assert_eq!(sun_flash(c, crossing(scaled(c.right, -1.0))), 0.0);
	}
}
