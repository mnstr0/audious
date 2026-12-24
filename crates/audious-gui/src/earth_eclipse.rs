//! Eclipses in the Earth visualizer: when the Moon's shadow falls on the Earth (a solar eclipse)
//! or the Earth's on the Moon (a lunar one).
//!
//! No list of dates is needed. Both come from where the sun and the Moon really are (see
//! [`Sky`]): seen from a place on the ground, or from a spot on the Moon, how much of the sun's
//! disc is hidden behind the other? Partial, total and ring-shaped eclipses all follow from that.

use crate::earth_globe::{
	Vector, cross, dot, length, normalised, plus, scaled, squashed, stretched,
};
use crate::earth_sky::{MOON_RADIUS, Sky};

/// The sun's radius (Earth radii).
pub const SUN_RADIUS: f32 = 109.12;
/// The Earth's as its shadow shows it: its air blocks sunlight too, so the shadow is a little
/// bigger.
const SHADOW_RADIUS: f32 = 1.01;
/// How nearly in line the sun, the Earth and the Moon must be (the cosine of the angle, about 6
/// degrees) before an eclipse is worth working out.
const IN_LINE: f32 = 0.995;
/// How much of the sun has to be covered somewhere for a solar eclipse to be worth a visit.
const WORTH_SEEING: f32 = 0.2;

/// The two kinds of eclipse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eclipse {
	/// The Moon's shadow is on the Earth.
	Solar,
	/// The Earth's shadow is on the Moon.
	Lunar,
}

/// The eclipse there is to see in `sky`, if any. A Moon that only dims a little, outside the
/// Earth's full shadow, doesn't count: nobody would notice.
pub fn eclipse_in(sky: Sky) -> Option<Eclipse> {
	if moon_shadow(sky).is_some_and(|shadow| shadow.covered(shadow.spot) > WORTH_SEEING) {
		return Some(Eclipse::Solar);
	}
	if !near_earths_shadow(sky) {
		return None;
	}
	// The Moon's ground nearest to the middle of the Earth's shadow.
	let moon = moon_at(sky);
	let off = plus(moon, scaled(sky.sun, -dot(moon, sky.sun)));
	let inwards = MOON_RADIUS.min(length(off));
	let nearest = plus(moon, scaled(normalised(off), -inwards));
	(covered_by_earth(sky, nearest) >= 1.0).then_some(Eclipse::Lunar)
}

/// The Moon's shadow on or near the Earth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoonShadow {
	/// Where the Moon and the sun are (Earth radii from the Earth's middle).
	pub moon: Vector,
	pub sun: Vector,
	/// The place on the round globe in the middle of the shadow, or nearest to it when the
	/// middle misses the Earth.
	pub spot: Vector,
}

/// The Moon's shadow in `sky`, or `None` if it is nowhere near the Earth.
pub fn moon_shadow(sky: Sky) -> Option<MoonShadow> {
	if dot(sky.moon, sky.sun) < IN_LINE {
		return None;
	}
	let shadow = MoonShadow::new(sky);
	(shadow.covered(shadow.spot) > 0.0).then_some(shadow)
}

impl MoonShadow {
	/// The Moon's shadow in `sky`, wherever it falls.
	pub fn new(sky: Sky) -> Self {
		let (moon, sun) = (moon_at(sky), scaled(sky.sun, sky.sun_distance));
		// The middle of the shadow is a straight line, and it still is as the round globe sees it.
		let (nearest, away) = shadow_line(stretched(moon), stretched(sun));
		let miss = length(nearest);
		let spot = if miss < 1.0 {
			// It hits the ground on the sun's side.
			plus(nearest, scaled(away, -(1.0 - miss * miss).sqrt()))
		} else {
			normalised(nearest)
		};
		MoonShadow { moon, sun, spot }
	}

	/// How much of the sun's disc the Moon hides (0 to 1), seen from `place` on the round globe.
	pub fn covered(self, place: Vector) -> f32 {
		self.covered_from(squashed(place))
	}

	/// The same seen from anywhere, `at` (Earth radii from the Earth's middle).
	pub fn covered_from(self, at: Vector) -> f32 {
		hidden(at, (self.moon, MOON_RADIUS), (self.sun, SUN_RADIUS))
	}

	/// The place in the very middle of the shadow, on the sun's side of the Earth, that is
	/// `distance` from the Earth's middle (Earth radii), or as near to that as the shadow comes.
	pub fn middle_at(self, distance: f32) -> Vector {
		let (nearest, away) = shadow_line(self.moon, self.sun);
		let miss = length(nearest);
		let back = (distance * distance - miss * miss).max(0.0).sqrt();
		plus(nearest, scaled(away, -back))
	}
}

/// The line through the middles of the `sun` and the `moon`: where it comes nearest to the Earth's
/// middle, and its direction, away from the sun (one unit long).
fn shadow_line(moon: Vector, sun: Vector) -> (Vector, Vector) {
	let away = normalised(plus(moon, scaled(sun, -1.0)));
	(plus(moon, scaled(away, -dot(moon, away))), away)
}

/// Whether the Moon is close enough to the Earth's shadow that some of it may be in it.
pub fn near_earths_shadow(sky: Sky) -> bool {
	dot(sky.moon, sky.sun) < -IN_LINE
}

/// How much of the sun's disc the Earth hides (0 to 1), seen from `place` on or by the Moon
/// (Earth radii from the Earth's middle).
pub fn covered_by_earth(sky: Sky, place: Vector) -> f32 {
	let sun = scaled(sky.sun, sky.sun_distance);
	hidden(place, ((0.0, 0.0, 0.0), SHADOW_RADIUS), (sun, SUN_RADIUS))
}

/// Where the Moon's middle is (Earth radii from the Earth's).
pub fn moon_at(sky: Sky) -> Vector {
	scaled(sky.moon, sky.moon_distance)
}

/// How much of the disc of ball `far` is hidden behind ball `near` (0 to 1), seen from `from`.
/// Each is its middle and its radius.
fn hidden(from: Vector, near: (Vector, f32), far: (Vector, f32)) -> f32 {
	let seen = |(middle, radius): (Vector, f32)| {
		let way = plus(middle, scaled(from, -1.0));
		(normalised(way), (radius / length(way)).min(1.0).asin())
	};
	let ((near_way, near_size), (far_way, far_size)) = (seen(near), seen(far));
	if dot(near_way, far_way) <= 0.0 {
		return 0.0;
	}
	// For the tiny angles in an eclipse this is far more exact than the cosine would be.
	let apart = length(cross(near_way, far_way)).min(1.0).asin();
	overlap(apart, near_size, far_size)
}

/// How much of a disc of radius `far` is covered by one of radius `near` (0 to 1), their middles
/// `apart` from each other.
fn overlap(apart: f32, near: f32, far: f32) -> f32 {
	if apart >= near + far {
		return 0.0;
	}
	if apart <= (near - far).abs() {
		// One is wholly inside the other: a total eclipse, or a ring.
		return (near / far).powi(2).min(1.0);
	}
	// The shared part is two slices, one cut off each disc by the line through the two points
	// where their edges cross.
	let slice = |radius: f32, other: f32| {
		let middle = (apart * apart + radius * radius - other * other) / (2.0 * apart * radius);
		let angle = middle.clamp(-1.0, 1.0).acos();
		radius * radius * (angle - angle.sin() * angle.cos())
	};
	let shared = slice(near, far) + slice(far, near);
	(shared / (std::f32::consts::PI * far * far)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::earth_globe::{latitude_of, longitude_of};
	use crate::earth_sky::sky_at;

	/// The height of the total solar eclipse of 2 August 2027 (10:07 UTC), and of the
	/// ring-shaped one of 6 February 2027 (16:00).
	const TOTAL_SUN: f64 = 1_817_201_220.0;
	const RING: f64 = 1_801_929_600.0;
	/// The height of the lunar eclipses of 12 January 2028 (4:13, a sliver) and 31 December 2028
	/// (16:52, total).
	const SLIVER: f64 = 1_831_263_180.0;
	const TOTAL_MOON: f64 = 1_861_894_320.0;

	#[test]
	fn discs_cover_each_other_as_they_should() {
		assert_eq!(overlap(2.0, 1.0, 1.0), 0.0);
		assert_eq!(overlap(0.0, 1.1, 1.0), 1.0);
		// A smaller disc in front leaves a ring.
		assert!((overlap(0.05, 0.9, 1.0) - 0.81).abs() < 1e-6);
		// Two equal discs, one's edge on the other's middle, share 39.1% of their area.
		assert!((overlap(1.0, 1.0, 1.0) - 0.391).abs() < 1e-3);
		// Coming closer always hides more.
		let mut last = 0.0;
		for step in 0..=100 {
			let now = overlap(2.0 - 0.02 * step as f32, 1.02, 1.0);
			assert!(now >= last - 1e-5, "{now} after {last}");
			last = now;
		}
	}

	#[test]
	fn the_total_eclipse_of_august_2027_is_over_egypt() {
		let shadow = moon_shadow(sky_at(TOTAL_SUN)).expect("there is an eclipse");
		assert_eq!(shadow.covered(shadow.spot), 1.0);
		// NASA puts the middle of the shadow at 25.5 degrees north, 33.2 east.
		let (east, north) = (longitude_of(shadow.spot), latitude_of(shadow.spot));
		assert!(
			(east.to_degrees() - 33.2).abs() < 1.5,
			"{}",
			east.to_degrees()
		);
		assert!(
			(north.to_degrees() - 25.5).abs() < 1.5,
			"{}",
			north.to_degrees()
		);
		// A thousand kilometres north, the sun is still partly there.
		let further = crate::earth_globe::surface(east, north + 0.157);
		assert!((0.3..0.95).contains(&shadow.covered(further)));
		assert_eq!(eclipse_in(sky_at(TOTAL_SUN)), Some(Eclipse::Solar));
	}

	#[test]
	fn a_far_away_moon_leaves_a_ring_of_sun() {
		let shadow = moon_shadow(sky_at(RING)).expect("there is an eclipse");
		// NASA: the Moon looks 0.928 times as wide as the sun, so it hides 86% of it.
		let covered = shadow.covered(shadow.spot);
		assert!((covered - 0.86).abs() < 0.01, "{covered}");
	}

	#[test]
	fn the_moon_goes_into_the_earths_shadow() {
		assert_eq!(eclipse_in(sky_at(SLIVER)), Some(Eclipse::Lunar));
		let sky = sky_at(SLIVER);
		assert!(covered_by_earth(sky, moon_at(sky)) < 1.0);
		assert_eq!(eclipse_in(sky_at(TOTAL_MOON)), Some(Eclipse::Lunar));
		let sky = sky_at(TOTAL_MOON);
		assert_eq!(covered_by_earth(sky, moon_at(sky)), 1.0);
		// Half a day later it is out again.
		assert_eq!(eclipse_in(sky_at(TOTAL_MOON + 43_200.0)), None);
	}

	#[test]
	fn eclipses_come_on_the_days_in_the_almanac_and_no_others() {
		// Every 20 minutes for 2027 and 2028, which day (since 1970) each eclipse begins on.
		let start = 1_798_761_600.0;
		let mut found: Vec<(i64, Eclipse)> = Vec::new();
		for step in 0..731 * 72 {
			let when = start + f64::from(step) * 1_200.0;
			if let Some(eclipse) = eclipse_in(sky_at(when)) {
				let day = ((when - start) / 86_400.0) as i64;
				if found.last().is_none_or(|(last, _)| day > last + 1) {
					found.push((day, eclipse));
				}
			}
		}
		use Eclipse::{Lunar, Solar};
		// 6 February and 2 August 2027; 12 and 26 January, 6 and 22 July (from the 22nd, 1:00)
		// and 31 December 2028. The lunar eclipses of 2027 stay outside the full shadow.
		let expected = [
			(36, Solar),
			(213, Solar),
			(376, Lunar),
			(390, Solar),
			(552, Lunar),
			(568, Solar),
			(730, Lunar),
		];
		assert_eq!(found, expected);
	}
}
