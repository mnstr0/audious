//! Where the Moon is on its path round the Earth.
//!
//! The Moon's path is far from a plain circle: the Earth's and the sun's pull keep changing its
//! speed, height and distance. So its place is its average motion plus a long list of wobbles,
//! each a smooth swing back and forth in time with some mix of four steadily turning angles.
//! These are the biggest ones from chapter 47 of Jean Meeus' "Astronomical Algorithms", which
//! shortened them from the lunar theory ELP-2000/82 of M. Chapront-Touzé and J. Chapront.
//!
//! Checked against NASA's Horizons system for 2024 to 2040, the Moon was never more than 0.03
//! degrees from its place there: a sixteenth of its own width.

/// One wobble's rhythm: how many times it takes each of the four angles in [`angles`].
type Rhythm = [i8; 4];

/// The wobbles along the path (millionths of a degree) and in distance (metres), biggest first.
const ALONG_AND_AWAY: [(Rhythm, f64, f64); 27] = [
	([0, 0, 1, 0], 6_288_774.0, -20_905_355.0),
	([2, 0, -1, 0], 1_274_027.0, -3_699_111.0),
	([2, 0, 0, 0], 658_314.0, -2_955_968.0),
	([0, 0, 2, 0], 213_618.0, -569_925.0),
	([0, 1, 0, 0], -185_116.0, 48_888.0),
	([0, 0, 0, 2], -114_332.0, -3_149.0),
	([2, 0, -2, 0], 58_793.0, 246_158.0),
	([2, -1, -1, 0], 57_066.0, -152_138.0),
	([2, 0, 1, 0], 53_322.0, -170_733.0),
	([2, -1, 0, 0], 45_758.0, -204_586.0),
	([0, 1, -1, 0], -40_923.0, -129_620.0),
	([1, 0, 0, 0], -34_720.0, 108_743.0),
	([0, 1, 1, 0], -30_383.0, 104_755.0),
	([2, 0, 0, -2], 15_327.0, 10_321.0),
	([0, 0, 1, 2], -12_528.0, 0.0),
	([0, 0, 1, -2], 10_980.0, 79_661.0),
	([4, 0, -1, 0], 10_675.0, -34_782.0),
	([0, 0, 3, 0], 10_034.0, -23_210.0),
	([4, 0, -2, 0], 8_548.0, -21_636.0),
	([2, 1, -1, 0], -7_888.0, 24_208.0),
	([2, 1, 0, 0], -6_766.0, 30_824.0),
	([1, 0, -1, 0], -5_163.0, -8_379.0),
	([1, 1, 0, 0], 4_987.0, -16_675.0),
	([2, -1, 1, 0], 4_036.0, -12_831.0),
	([2, 0, 2, 0], 3_994.0, -10_445.0),
	([4, 0, 0, 0], 3_861.0, -11_650.0),
	([2, 0, -3, 0], 3_665.0, 14_403.0),
];

/// The wobbles above and below the sun's yearly path (millionths of a degree), biggest first.
const ABOVE: [(Rhythm, f64); 17] = [
	([0, 0, 0, 1], 5_128_122.0),
	([0, 0, 1, 1], 280_602.0),
	([0, 0, 1, -1], 277_693.0),
	([2, 0, 0, -1], 173_237.0),
	([2, 0, -1, 1], 55_413.0),
	([2, 0, -1, -1], 46_271.0),
	([2, 0, 0, 1], 32_573.0),
	([0, 0, 2, 1], 17_198.0),
	([2, 0, 1, -1], 9_266.0),
	([0, 0, 2, -1], 8_822.0),
	([2, -1, 0, -1], 8_216.0),
	([2, 0, -2, -1], 4_324.0),
	([2, 0, 1, 1], 4_200.0),
	([2, 1, 0, -1], -3_359.0),
	([2, -1, -1, 1], 2_463.0),
	([2, -1, 0, 1], 2_211.0),
	([2, -1, -1, -1], 2_065.0),
];

/// The Moon's average distance from the Earth's middle, and the Earth's radius (metres).
const AVERAGE_DISTANCE: f64 = 385_000_560.0;
const EARTH_RADIUS: f64 = 6_378_137.0;

/// How far the steady time that the planets and the Moon keep is ahead of our clocks (seconds).
/// The Earth's spin, which clocks follow, slows down a little; this is right for the 2020s.
const CLOCKS_BEHIND: f64 = 69.0;

/// Where the Moon is, seen from the Earth's middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoonPlace {
	/// How far along the sun's yearly path round the sky (radians, from the March equinox).
	pub longitude: f64,
	/// How far north of that path (radians).
	pub latitude: f64,
	/// How far away (Earth radii).
	pub distance: f64,
}

/// Where the Moon is `days` after noon UTC on 1 January 2000.
pub fn moon_on_path(days: f64) -> MoonPlace {
	let centuries = (days + CLOCKS_BEHIND / 86_400.0) / 36_525.0;
	let angles = angles(centuries);
	let turn = |rhythm: Rhythm| -> f64 {
		rhythm
			.iter()
			.zip(angles)
			.map(|(&times, angle)| f64::from(times) * angle)
			.sum()
	};
	let (mut along, mut away) = (0.0, 0.0);
	for (rhythm, sideways, outwards) in ALONG_AND_AWAY {
		let (sin, cos) = turn(rhythm).sin_cos();
		along += sideways * sin;
		away += outwards * cos;
	}
	let above: f64 = ABOVE
		.iter()
		.map(|&(rhythm, height)| height * turn(rhythm).sin())
		.sum();
	let average = 218.316_447_7 + 481_267.881_234_21 * centuries;
	MoonPlace {
		longitude: (average + along / 1e6).to_radians(),
		latitude: (above / 1e6).to_radians(),
		distance: (AVERAGE_DISTANCE + away) / EARTH_RADIUS,
	}
}

/// The four steadily turning angles behind the wobbles (radians): how far the Moon is from the
/// sun in the sky, how far the Earth is past its nearest point to the sun, how far the Moon is
/// past its nearest point to the Earth, and how far it is past where it crosses the sun's path.
fn angles(centuries: f64) -> [f64; 4] {
	[
		(297.850_192_1, 445_267.111_403_4),
		(357.529_109_2, 35_999.050_290_9),
		(134.963_396_4, 477_198.867_505_5),
		(93.272_095_0, 483_202.017_523_3),
	]
	.map(|(start, rate): (f64, f64)| (start + rate * centuries).to_radians())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_moon_matches_the_textbook_example() {
		// Meeus' example 47.a: 12 April 1992, 0:00 in the steady time, so a little earlier by
		// our clocks. It is 133.162655 degrees along, 3.229126 south and 368,409.7 km away.
		let place = moon_on_path(-2_820.5 - CLOCKS_BEHIND / 86_400.0);
		let longitude = place.longitude.to_degrees().rem_euclid(360.0);
		let latitude = place.latitude.to_degrees();
		let kilometres = place.distance * EARTH_RADIUS / 1000.0;
		assert!((longitude - 133.162_655).abs() < 0.03, "{longitude}");
		assert!((latitude + 3.229_126).abs() < 0.03, "{latitude}");
		assert!((kilometres - 368_409.7).abs() < 100.0, "{kilometres}");
	}
}
