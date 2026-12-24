//! Where the five planets the eye can see are among the stars, and how bright they look.
//!
//! The stars hardly move, so they are kept in a list ([`crate::earth_stars`]). The planets
//! wander between them, so their places are worked out from the date.
//!
//! **Places.** Each planet goes round the sun on a slightly squashed circle. Six numbers say
//! which, and where on it the planet is; each changes slowly and steadily. They and the sums come
//! from "Approximate Positions of the Planets" by E. M. Standish and J. G. Williams (NASA's Jet
//! Propulsion Laboratory, <https://ssd.jpl.nasa.gov/planets/approx_pos.html>), fitted to the
//! years 1800 to 2050. The Earth's own place taken from the planet's gives where we see it.
//!
//! **Brightness** follows from how far the planet is from the sun and from us, and how much of
//! its sunlit side we see, by the formulas of A. Mallama and J. Hilton ("Computing apparent
//! planetary magnitudes for The Astronomical Almanac", 2018).

use crate::earth_globe::{Vector, dot, length, normalised, plus, scaled, surface};

/// How far the Earth's axis is tilted from its path round the sun (degrees, in the year 2000).
const AXIAL_TILT: f64 = 23.439_28;
/// Which way the pole of Saturn's rings points: right ascension and declination (degrees).
const RING_POLE: (f32, f32) = (40.589, 83.537);

/// A planet in the sky.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Planet {
	/// Its direction from the Earth (one unit long), among the stars: in the frame of [`surface`]
	/// before the Earth has turned under them at all (see [`crate::earth_sky::star_turn`]).
	pub direction: Vector,
	/// How bright it looks: smaller is brighter, as for the stars.
	pub magnitude: f32,
	/// Its color, as a star's color index (B-V, see [`crate::earth_stars`]).
	pub color_index: f32,
}

/// A path round the sun: its numbers on 1 January 2000, and how much each changes in a century.
struct Orbit {
	/// How big it is: half its longest width, in distances from the Earth to the sun.
	size: (f64, f64),
	/// How squashed it is: 0 is a circle.
	squash: (f64, f64),
	/// How far it is tilted from the Earth's path (degrees, as are the rest).
	tilt: (f64, f64),
	/// How far round it the planet is, on average.
	longitude: (f64, f64),
	/// Where it comes nearest to the sun.
	nearest: (f64, f64),
	/// Where it crosses the Earth's path going north.
	crossing: (f64, f64),
}

const EARTH: Orbit = Orbit {
	size: (1.000_002_61, 0.000_005_62),
	squash: (0.016_711_23, -0.000_043_92),
	tilt: (-0.000_015_31, -0.012_946_68),
	longitude: (100.464_571_66, 35_999.372_449_81),
	nearest: (102.937_681_93, 0.323_273_64),
	crossing: (0.0, 0.0),
};
const MERCURY: Orbit = Orbit {
	size: (0.387_099_27, 0.000_000_37),
	squash: (0.205_635_93, 0.000_019_06),
	tilt: (7.004_979_02, -0.005_947_49),
	longitude: (252.250_323_50, 149_472.674_111_75),
	nearest: (77.457_796_28, 0.160_476_89),
	crossing: (48.330_765_93, -0.125_340_81),
};
const VENUS: Orbit = Orbit {
	size: (0.723_335_66, 0.000_003_90),
	squash: (0.006_776_72, -0.000_041_07),
	tilt: (3.394_676_05, -0.000_788_90),
	longitude: (181.979_099_50, 58_517.815_387_29),
	nearest: (131.602_467_18, 0.002_683_29),
	crossing: (76.679_842_55, -0.277_694_18),
};
const MARS: Orbit = Orbit {
	size: (1.523_710_34, 0.000_018_47),
	squash: (0.093_394_10, 0.000_078_82),
	tilt: (1.849_691_42, -0.008_131_31),
	longitude: (-4.553_432_05, 19_140.302_684_99),
	nearest: (-23.943_629_59, 0.444_410_88),
	crossing: (49.559_538_91, -0.292_573_43),
};
const JUPITER: Orbit = Orbit {
	size: (5.202_887_00, -0.000_116_07),
	squash: (0.048_386_24, -0.000_132_53),
	tilt: (1.304_396_95, -0.001_837_14),
	longitude: (34.396_440_51, 3_034.746_127_75),
	nearest: (14.728_479_83, 0.212_526_68),
	crossing: (100.473_909_09, 0.204_691_06),
};
const SATURN: Orbit = Orbit {
	size: (9.536_675_94, -0.001_250_60),
	squash: (0.053_861_79, -0.000_509_91),
	tilt: (2.485_991_87, 0.001_936_09),
	longitude: (49.954_244_23, 1_222.493_622_01),
	nearest: (92.598_878_31, -0.418_972_16),
	crossing: (113.662_424_48, -0.288_677_94),
};

/// Mercury, Venus, Mars, Jupiter and Saturn as seen from the Earth, `days` after noon on
/// 1 January 2000.
pub fn planets_at(days: f64) -> [Planet; 5] {
	let centuries = days / 36_525.0;
	let earth = EARTH.place(centuries);
	let seen = |orbit: Orbit, color_index: f32, brightness: fn(View) -> f32| {
		let from_sun = orbit.place(centuries);
		let from_earth = plus(from_sun, scaled(earth, -1.0));
		let (sun_away, earth_away) = (length(from_sun), length(from_earth));
		let direction = normalised(from_earth);
		let lit_side = dot(direction, normalised(from_sun)).clamp(-1.0, 1.0);
		let view = View {
			phase: lit_side.acos().to_degrees(),
			direction,
		};
		Planet {
			direction,
			magnitude: 5.0 * (sun_away * earth_away).log10() + brightness(view),
			color_index,
		}
	};
	[
		seen(MERCURY, 0.97, mercury_brightness),
		seen(VENUS, 0.82, venus_brightness),
		seen(MARS, 1.36, mars_brightness),
		seen(JUPITER, 0.83, jupiter_brightness),
		seen(SATURN, 1.04, saturn_brightness),
	]
}

impl Orbit {
	/// Where the planet is, seen from the sun, `centuries` after the start of 2000: in distances
	/// from the Earth to the sun, in the frame of [`Planet::direction`].
	fn place(&self, centuries: f64) -> Vector {
		let now = |(start, change): (f64, f64)| start + change * centuries;
		let (size, squash) = (now(self.size), now(self.squash));
		let (nearest, crossing) = (now(self.nearest), now(self.crossing));
		// How far past its nearest point to the sun it would be at a steady speed.
		let steady = (now(self.longitude) - nearest)
			.to_radians()
			.rem_euclid(std::f64::consts::TAU);
		let round = true_turn(steady, squash);
		// Its place on the flat path, with the nearest point along `x`.
		let x = size * (round.cos() - squash);
		let y = size * (1.0 - squash * squash).sqrt() * round.sin();
		// Turn that to where the nearest point is, tilt the path, turn it to where it crosses the
		// Earth's, then tilt it all by the Earth's axis.
		let (x, y) = turned_by(x, y, nearest - crossing);
		let (y, z) = turned_by(y, 0.0, now(self.tilt));
		let (x, y) = turned_by(x, y, crossing);
		let (y, z) = turned_by(y, z, AXIAL_TILT);
		(y as f32, z as f32, x as f32)
	}
}

/// The point `(a, b)` on a flat sheet, turned by `degrees` round its middle, from `a` towards `b`.
fn turned_by(a: f64, b: f64, degrees: f64) -> (f64, f64) {
	let (sin, cos) = degrees.to_radians().sin_cos();
	(a * cos - b * sin, a * sin + b * cos)
}

/// The angle that says where a planet really is, when at a steady speed it would be at `steady`
/// (radians): it goes faster near the sun. No formula gives it straight from `steady`
/// (it is Kepler's equation), so a guess is improved a few times over (Newton's method).
fn true_turn(steady: f64, squash: f64) -> f64 {
	let mut turn = steady + squash * steady.sin();
	for _ in 0..5 {
		turn += (steady - turn + squash * turn.sin()) / (1.0 - squash * turn.cos());
	}
	turn
}

/// What a planet's brightness depends on besides its distances.
struct View {
	/// The angle between the sun and us, seen from the planet (degrees): at 0 we see the whole
	/// sunlit side, at 180 only the dark one.
	phase: f32,
	/// Its direction from the Earth.
	direction: Vector,
}

/// The sum of `terms`, each times one more power of `x` than the one before.
fn series(x: f32, terms: &[f32]) -> f32 {
	terms.iter().rev().fold(0.0, |sum, term| sum * x + term)
}

/// The magnitude of each planet one Earth-to-sun distance from both the sun and us.
fn mercury_brightness(view: View) -> f32 {
	let terms = [
		-0.613,
		6.328e-2,
		-1.6336e-3,
		3.3644e-5,
		-3.4265e-7,
		1.6893e-9,
		-3.0334e-12,
	];
	series(view.phase, &terms)
}

fn venus_brightness(view: View) -> f32 {
	if view.phase < 163.7 {
		let terms = [-4.384, -1.044e-3, 3.687e-4, -2.814e-6, 8.938e-9];
		series(view.phase, &terms)
	} else {
		// Almost between us and the sun, its air glows all round it.
		series(view.phase, &[236.058_28, -2.819_14, 8.390_34e-3])
	}
}

fn mars_brightness(view: View) -> f32 {
	series(view.phase, &[-1.601, 2.267e-2, -1.302e-4])
}

fn jupiter_brightness(view: View) -> f32 {
	series(view.phase, &[-9.395, -3.7e-4, 6.16e-4])
}

/// Saturn's rings add a lot of light when they are tilted towards us, and none edge-on.
fn saturn_brightness(view: View) -> f32 {
	let (right_ascension, declination) = RING_POLE;
	let pole = surface(right_ascension.to_radians(), declination.to_radians());
	let open = dot(pole, view.direction).abs();
	-8.914 - 1.825 * open + 0.026 * view.phase - 0.378 * open * (-2.25 * view.phase).exp()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Mercury, Venus, Mars, Jupiter and Saturn as NASA's Horizons system gives them, seen from
	/// the Earth's middle at 0:00 UTC: days after noon on 1 January 2000, then each one's right
	/// ascension, declination (degrees) and magnitude.
	const HORIZONS: [(f64, [[f32; 3]; 5]); 5] = [
		// 1 July 2015, with Venus and Jupiter side by side.
		(
			5_659.5,
			[
				[76.730, 20.585, -0.075],
				[143.760, 14.961, -4.639],
				[94.510, 24.122, 1.493],
				[144.018, 15.198, -1.795],
				[237.124, -17.855, 0.240],
			],
		),
		// 21 December 2020, the great conjunction of Jupiter and Saturn.
		(
			7_659.5,
			[
				[269.752, -24.956, -1.286],
				[244.698, -20.297, -3.920],
				[20.703, 9.382, -0.528],
				[302.326, -20.609, -1.978],
				[302.392, -20.492, 0.682],
			],
		),
		// 24 December 2026.
		(
			9_853.5,
			[
				[266.541, -24.472, -0.951],
				[223.886, -13.341, -4.653],
				[161.025, 11.265, 0.044],
				[148.991, 13.544, -2.355],
				[8.059, 0.769, 0.705],
			],
		),
		// 10 March 2032.
		(
			11_756.5,
			[
				[0.068, 3.728, 1.946],
				[330.395, -13.202, -3.883],
				[21.922, 9.114, 1.423],
				[296.651, -21.290, -1.998],
				[75.036, 21.431, -0.016],
			],
		),
		// 8 September 2040, with all five close together.
		(
			14_860.5,
			[
				[185.292, -2.686, -0.211],
				[191.560, -4.184, -3.887],
				[194.095, -5.661, 1.674],
				[185.870, -1.327, -1.680],
				[190.923, -2.264, 0.914],
			],
		),
	];

	#[test]
	fn the_planets_are_where_nasa_puts_them() {
		for (days, expected) in HORIZONS {
			for (planet, [right_ascension, declination, _]) in planets_at(days).iter().zip(expected)
			{
				let place = surface(right_ascension.to_radians(), declination.to_radians());
				let off = length(plus(planet.direction, scaled(place, -1.0))).to_degrees();
				assert!(
					off < 0.2,
					"day {days}, {right_ascension}: {off} degrees off"
				);
			}
		}
	}

	#[test]
	fn the_planets_are_as_bright_as_nasa_says() {
		for (days, expected) in HORIZONS {
			for (planet, [_, _, magnitude]) in planets_at(days).iter().zip(expected) {
				let off = (planet.magnitude - magnitude).abs();
				assert!(
					off < 0.15,
					"day {days}: {} for {magnitude}",
					planet.magnitude
				);
			}
		}
	}
}
