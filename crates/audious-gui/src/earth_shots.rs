//! The Earth visualizer's camera shots: where the camera flies, and which way it looks.
//!
//! The PS3's Earth is filmed like a documentary: thirty recorded camera paths that swoop in,
//! skim along the horizon, zoom in with a long lens or drift far away, hardly ever with the
//! Earth plainly in the middle. These shots borrow that idea; every path and number here is
//! our own (see [`SHOTS`]). Each shot moves steadily from one [`Pose`] to another, then the
//! picture fades to black and back on the next (see [`shot_at`]). The shots come in a random order,
//! different for every film (see [`order`]).

use crate::canyon::smoothstep;
use crate::earth_globe::{
	Aim, Vector, cross, dot, latitude_of, longitude_of, normalised, plus, scaled, surface,
};
use crate::lines::unit;

/// How long the picture takes to fade to black, and back again, on either side of a change of
/// shot (seconds).
const FADE: f32 = 1.8;

/// Where a shot's longitudes and latitudes are counted from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Course {
	/// The map: latitude as usual, and longitude from wherever it is noon right now.
	Map,
	/// The sun: the place where it is overhead is 0, 0, and it is the opposite side of the
	/// Earth from there whatever the season. For sunrises and sunsets, which need the camera
	/// to line up with the sun.
	Sun,
}

/// Which way a camera that isn't looking straight down looks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Towards {
	/// A compass bearing on the ground below (degrees clockwise from north).
	Bearing(f32),
	/// Wherever the sun is.
	Sun,
}

/// Which way is up in the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Upright {
	/// North, as on a map.
	North,
	/// Away from the ground, so the horizon lies level across the picture.
	Horizon,
}

/// Where the camera is and how it looks, at one end of a shot.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
	/// The place it is above (degrees), counted as the shot's [`Course`] says.
	longitude: f32,
	latitude: f32,
	/// How far it is from the Earth's middle (Earth radii; the ground is 1).
	distance: f32,
	/// How far it looks from straight down (0) towards the horizon (1). Above 1 looks past it.
	tilt: f32,
	/// How far the picture is turned (degrees, clockwise).
	roll: f32,
	/// How wide a view it has: from the middle to the nearest edge of the picture (degrees).
	lens: f32,
}

/// One camera shot.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shot {
	/// How long it lasts (seconds of scene time, which only runs while music plays).
	seconds: f32,
	course: Course,
	towards: Towards,
	upright: Upright,
	from: Pose,
	to: Pose,
}

/// A [`Pose`], in the order of its fields.
const fn pose(
	longitude: f32,
	latitude: f32,
	distance: f32,
	tilt: f32,
	roll: f32,
	lens: f32,
) -> Pose {
	Pose {
		longitude,
		latitude,
		distance,
		tilt,
		roll,
		lens,
	}
}

/// The shots, in turn. After the last, the first comes round again.
const SHOTS: [Shot; 14] = [
	// The whole globe, its evening side in view, slowly coming closer.
	Shot {
		seconds: 150.0,
		course: Course::Map,
		towards: Towards::Bearing(90.0),
		upright: Upright::North,
		from: pose(58.0, 24.0, 3.5, 0.0, 0.0, 20.5),
		to: pose(-22.0, 12.0, 2.9, 0.1, 0.0, 20.5),
	},
	// Sunrise: from the night side, the sun comes up over the Earth's edge.
	Shot {
		seconds: 115.0,
		course: Course::Sun,
		towards: Towards::Sun,
		upright: Upright::Horizon,
		from: pose(171.0, 6.0, 2.3, 0.94, 6.0, 17.0),
		to: pose(136.0, -5.0, 2.12, 0.96, -5.0, 17.0),
	},
	// Up through the southern seas, the globe filling half the picture.
	Shot {
		seconds: 140.0,
		course: Course::Map,
		towards: Towards::Bearing(55.0),
		upright: Upright::North,
		from: pose(84.0, -42.0, 4.1, 0.62, 12.0, 12.5),
		to: pose(12.0, -8.0, 3.8, 0.55, 4.0, 12.5),
	},
	// Low over the day side, skimming along the horizon.
	Shot {
		seconds: 130.0,
		course: Course::Map,
		towards: Towards::Bearing(62.0),
		upright: Upright::Horizon,
		from: pose(-52.0, 14.0, 1.85, 0.86, -7.0, 19.0),
		to: pose(24.0, 40.0, 1.7, 0.88, 5.0, 19.0),
	},
	// Night: the lights of the cities pass below.
	Shot {
		seconds: 180.0,
		course: Course::Map,
		towards: Towards::Bearing(340.0),
		upright: Upright::North,
		from: pose(-152.0, 42.0, 2.3, 0.35, 0.0, 17.0),
		to: pose(-232.0, 20.0, 2.15, 0.45, -8.0, 17.0),
	},
	// Far out, the globe small and to one side among the stars.
	Shot {
		seconds: 90.0,
		course: Course::Map,
		towards: Towards::Bearing(255.0),
		upright: Upright::North,
		from: pose(104.0, -14.0, 11.5, 0.8, 0.0, 11.0),
		to: pose(62.0, 6.0, 8.0, 0.7, 5.0, 11.0),
	},
	// A long lens on the line between day and night.
	Shot {
		seconds: 165.0,
		course: Course::Map,
		towards: Towards::Bearing(20.0),
		upright: Upright::North,
		from: pose(96.0, -24.0, 4.8, 0.3, -14.0, 6.0),
		to: pose(66.0, 32.0, 4.5, 0.4, 10.0, 6.5),
	},
	// Diving from far away to just above the ground.
	Shot {
		seconds: 105.0,
		course: Course::Map,
		towards: Towards::Bearing(205.0),
		upright: Upright::Horizon,
		from: pose(-64.0, 30.0, 6.5, 0.1, 16.0, 17.0),
		to: pose(-18.0, 4.0, 1.8, 0.86, 0.0, 19.0),
	},
	// Round the top of the world.
	Shot {
		seconds: 125.0,
		course: Course::Map,
		towards: Towards::Bearing(180.0),
		upright: Upright::Horizon,
		from: pose(128.0, 62.0, 2.7, 0.45, 9.0, 16.0),
		to: pose(-6.0, 74.0, 2.5, 0.6, -9.0, 16.0),
	},
	// Close on the sea where it mirrors the sun.
	Shot {
		seconds: 95.0,
		course: Course::Map,
		towards: Towards::Bearing(262.0),
		upright: Upright::North,
		from: pose(58.0, 8.0, 3.0, 0.6, 0.0, 10.0),
		to: pose(34.0, -12.0, 2.8, 0.42, 10.0, 11.0),
	},
	// Sunset: the sun sinks behind the Earth's edge and night falls.
	Shot {
		seconds: 100.0,
		course: Course::Sun,
		towards: Towards::Sun,
		upright: Upright::Horizon,
		from: pose(-134.0, -8.0, 2.5, 0.9, -9.0, 20.0),
		to: pose(-164.0, 5.0, 2.7, 0.98, 4.0, 20.0),
	},
	// Round the bottom of the world.
	Shot {
		seconds: 135.0,
		course: Course::Map,
		towards: Towards::Bearing(20.0),
		upright: Upright::Horizon,
		from: pose(-96.0, -58.0, 3.2, 0.5, -16.0, 14.0),
		to: pose(38.0, -70.0, 2.9, 0.4, 8.0, 15.0),
	},
	// Zooming out from a small patch of the evening side.
	Shot {
		seconds: 85.0,
		course: Course::Map,
		towards: Towards::Bearing(120.0),
		upright: Upright::North,
		from: pose(66.0, 36.0, 4.4, 0.35, -10.0, 5.5),
		to: pose(40.0, 20.0, 4.6, 0.1, 0.0, 16.0),
	},
	// Leaving the Earth behind.
	Shot {
		seconds: 200.0,
		course: Course::Map,
		towards: Towards::Bearing(300.0),
		upright: Upright::North,
		from: pose(4.0, 26.0, 2.0, 0.55, 8.0, 18.0),
		to: pose(88.0, -10.0, 9.5, 0.0, 0.0, 15.0),
	},
];

/// The camera's aim at scene time `time` (seconds) of film number `film`, with the sun in
/// direction `sun`; and how dark the picture is (0 to 1). The picture fades to black and back
/// over [`FADE`] on either side of a change, so the camera never jumps in plain sight.
pub fn shot_at(time: f32, film: u32, sun: Vector) -> (Aim, f32) {
	let (played, into) = playing(time, film);
	let shot = SHOTS[shot_number(film, played)];
	let ending = smoothstep(FADE, 0.0, shot.seconds - into);
	// The very first shot starts in full light; the others fade in.
	let starting = if played > 0 {
		smoothstep(FADE, 0.0, into)
	} else {
		0.0
	};
	(shot.aim(into / shot.seconds, sun), ending.max(starting))
}

/// Which of the [`SHOTS`] is showing at scene time `time` of film number `film`.
pub fn showing(time: f32, film: u32) -> usize {
	shot_number(film, playing(time, film).0)
}

/// How many shots of film number `film` have ended by scene time `time`. It goes up by one at each
/// change of shot, when the picture is black.
pub fn shots_ended(time: f32, film: u32) -> usize {
	playing(time, film).0
}

/// How many times film number `film` has shown every one of the [`SHOTS`] by scene time `time`.
pub fn rounds(time: f32, film: u32) -> usize {
	playing(time, film).0 / SHOTS.len()
}

/// Which of the [`SHOTS`] film number `film` shows once `played` others have ended.
fn shot_number(film: u32, played: usize) -> usize {
	order(film, played / SHOTS.len())[played % SHOTS.len()]
}

/// The order film number `film` shows the [`SHOTS`] in, the `round`th time through them. Each
/// round shows every shot once, in an order of its own, and never opens on the shot the last
/// round ended on. The same film always gives the same orders, so nothing has to be remembered.
fn order(film: u32, round: usize) -> [usize; SHOTS.len()] {
	let mut order = shuffled(film, round);
	// Swapping the first two leaves the last alone, so `shuffled` knows how a round ends.
	if round > 0 && order[0] == shuffled(film, round - 1)[SHOTS.len() - 1] {
		order.swap(0, 1);
	}
	order
}

/// The numbers of the [`SHOTS`], shuffled (Fisher-Yates: each place in turn, from the last,
/// swaps with a random one up to it).
fn shuffled(film: u32, round: usize) -> [usize; SHOTS.len()] {
	let mut order = std::array::from_fn(|k| k);
	for k in (1..order.len()).rev() {
		let dice = unit(film.wrapping_mul(977) ^ (round * order.len() + k) as u32);
		order.swap(k, (dice * (k + 1) as f32) as usize);
	}
	order
}

/// How many shots of film number `film` have ended by scene time `time`, and how far it is into
/// the one playing (seconds).
fn playing(time: f32, film: u32) -> (usize, f32) {
	// Every round shows every shot, so they all last equally long.
	let round: f32 = SHOTS.iter().map(|shot| shot.seconds).sum();
	let rounds = (time / round).floor();
	let mut into = time - rounds * round;
	let before = rounds as usize * SHOTS.len();
	for played in before..before + SHOTS.len() {
		let seconds = SHOTS[shot_number(film, played)].seconds;
		if into < seconds {
			return (played, into);
		}
		into -= seconds;
	}
	// Only reached when rounding puts `time` a hair past the end of a round: the next starts.
	(before + SHOTS.len(), 0.0)
}

impl Shot {
	/// The camera's aim `share` (0 to 1) of the way through the shot.
	fn aim(self, share: f32, sun: Vector) -> Aim {
		let pose = self.from.moved_to(self.to, share);
		let (longitude, latitude) = (pose.longitude.to_radians(), pose.latitude.to_radians());
		let below = match self.course {
			Course::Map => surface(longitude_of(sun) + longitude, latitude),
			Course::Sun => {
				let (east, north) = compass(sun);
				let place = surface(longitude, latitude);
				normalised(plus(
					scaled(sun, place.2),
					plus(scaled(east, place.0), scaled(north, place.1)),
				))
			}
		};
		let (east, north) = compass(below);
		let ahead = match self.towards {
			Towards::Bearing(degrees) => {
				let (sin, cos) = degrees.to_radians().sin_cos();
				plus(scaled(north, cos), scaled(east, sin))
			}
			Towards::Sun => normalised(plus(sun, scaled(below, -dot(sun, below)))),
		};
		// From here, the horizon is this far from straight down.
		let horizon = (1.0 / pose.distance).asin();
		let (sin, cos) = (pose.tilt * horizon).sin_cos();
		let forward = plus(scaled(below, -cos), scaled(ahead, sin));
		let up = match self.upright {
			Upright::Horizon => plus(scaled(ahead, cos), scaled(below, sin)),
			Upright::North => normalised(plus(north, scaled(forward, -dot(north, forward)))),
		};
		let right = cross(forward, up);
		let (sin, cos) = pose.roll.to_radians().sin_cos();
		Aim {
			at: scaled(below, pose.distance),
			forward,
			up: plus(scaled(up, cos), scaled(right, sin)),
			zoom: 1.0 / pose.lens.to_radians().tan(),
		}
	}
}

impl Pose {
	/// `share` of the way from this pose to `to`, steadily. Distance and lens change by the same
	/// *factor* each second, so coming closer looks as fast from far away as from nearby.
	fn moved_to(self, to: Pose, share: f32) -> Pose {
		let steady = |a: f32, b: f32| a + (b - a) * share;
		let factor = |a: f32, b: f32| a * (b / a).powf(share);
		Pose {
			longitude: steady(self.longitude, to.longitude),
			latitude: steady(self.latitude, to.latitude),
			distance: factor(self.distance, to.distance),
			tilt: steady(self.tilt, to.tilt),
			roll: steady(self.roll, to.roll),
			lens: factor(self.lens, to.lens),
		}
	}
}

/// Which way is east and north on the ground at `place` (one unit long each).
pub fn compass(place: Vector) -> (Vector, Vector) {
	let (sin, cos) = longitude_of(place).sin_cos();
	let east = (cos, 0.0, -sin);
	let (sin_lat, cos_lat) = latitude_of(place).sin_cos();
	(east, (-sin * sin_lat, cos_lat, -cos * sin_lat))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::earth_globe::length;

	/// The sun over the equator, and as far north and south as it gets, at different times.
	const SUNS: [(f32, f32); 5] = [
		(0.0, 0.0),
		(1.0, 23.4),
		(-2.0, -23.4),
		(3.0, 11.0),
		(0.4, -17.0),
	];

	fn suns() -> impl Iterator<Item = Vector> {
		SUNS.into_iter()
			.map(|(longitude, latitude)| surface(longitude, latitude.to_radians()))
	}

	/// The angle between two directions (degrees).
	fn between(a: Vector, b: Vector) -> f32 {
		dot(a, b).clamp(-1.0, 1.0).acos().to_degrees()
	}

	#[test]
	fn the_whole_visible_globe_is_ahead() {
		for sun in suns() {
			for shot in SHOTS {
				for step in 0..=20 {
					let aim = shot.aim(step as f32 / 20.0, sun);
					let down = scaled(normalised(aim.at), -1.0);
					let horizon = (1.0 / length(aim.at)).asin().to_degrees();
					assert!(between(aim.forward, down) + horizon < 85.0, "{shot:?}");
				}
			}
		}
	}

	#[test]
	fn the_camera_stays_square_and_never_jumps_within_a_shot() {
		for sun in suns() {
			for shot in SHOTS {
				let steps = (shot.seconds * 10.0) as usize;
				let mut last: Option<Aim> = None;
				for step in 0..=steps {
					let aim = shot.aim(step as f32 / steps as f32, sun);
					assert!((length(aim.forward) - 1.0).abs() < 1e-3);
					assert!((length(aim.up) - 1.0).abs() < 1e-3);
					assert!(dot(aim.forward, aim.up).abs() < 1e-3);
					if let Some(last) = last {
						// At most half a degree in a tenth of a second.
						assert!(between(aim.up, last.up) < 0.5, "{shot:?}");
						assert!(between(aim.forward, last.forward) < 0.5, "{shot:?}");
					}
					last = Some(aim);
				}
			}
		}
	}

	#[test]
	fn the_sun_rises_and_sets_in_the_sun_shots_all_year() {
		for sun in suns() {
			for shot in SHOTS.iter().filter(|shot| shot.course == Course::Sun) {
				// How far the sun is above the Earth's edge, seen from the camera (degrees).
				let height = |share: f32| {
					let aim = shot.aim(share, sun);
					let down = scaled(normalised(aim.at), -1.0);
					between(sun, down) - (1.0 / length(aim.at)).asin().to_degrees()
				};
				assert!(
					height(0.0) * height(1.0) < 0.0,
					"{} {}",
					height(0.0),
					height(1.0)
				);
				// And it is in the picture as it does.
				let crossing = (0..=100)
					.map(|step| step as f32 / 100.0)
					.min_by(|a, b| height(*a).abs().total_cmp(&height(*b).abs()))
					.expect("there are steps");
				let aim = shot.aim(crossing, sun);
				assert!(between(aim.forward, sun) < shot.from.lens);
			}
		}
	}

	#[test]
	fn each_shot_lasts_its_time_behind_a_fade() {
		let sun = surface(0.0, 0.0);
		assert_eq!(shot_at(0.0, 0, sun).1, 0.0);
		let end = SHOTS[showing(0.0, 0)].seconds;
		assert!(shot_at(end - 0.01, 0, sun).1 > 0.99);
		assert!(shot_at(end + 0.01, 0, sun).1 > 0.99);
		assert_eq!(shot_at(end + 5.0, 0, sun).1, 0.0);
		assert_eq!(playing(end + 5.0, 0), (1, 5.0));
	}

	#[test]
	fn every_round_shows_every_shot_once_and_never_one_twice_running() {
		for film in 0..500 {
			let mut last = None;
			for round in 0..5 {
				let order = order(film, round);
				let mut sorted = order;
				sorted.sort_unstable();
				assert_eq!(sorted, std::array::from_fn(|k| k));
				assert_ne!(last, Some(order[0]), "film {film}, round {round}");
				last = order.last().copied();
			}
		}
	}

	#[test]
	fn films_open_on_any_shot_and_run_in_different_orders() {
		let sun = surface(0.0, 0.0);
		let mut opened = [0; SHOTS.len()];
		for film in 0..1400 {
			let first = showing(0.0, film);
			opened[first] += 1;
			assert_eq!(shot_at(0.0, film, sun).0, SHOTS[first].aim(0.0, sun));
			assert_ne!(order(film, 0), order(film + 1, 0));
			assert_ne!(order(film, 0), order(film, 1));
		}
		// About 100 each.
		assert!(opened.iter().all(|&n| (60..150).contains(&n)), "{opened:?}");
	}

	#[test]
	fn the_film_carries_on_into_the_next_round() {
		let round: f32 = SHOTS.iter().map(|shot| shot.seconds).sum();
		let (played, into) = playing(round + 10.0, 3);
		assert_eq!(played, SHOTS.len());
		assert!((into - 10.0).abs() < 0.01);
		assert_eq!(rounds(round - 1.0, 3), 0);
		assert_eq!(rounds(round + 1.0, 3), 1);
		// The change of round is hidden in the dark, like any other change of shot.
		let sun = surface(0.0, 0.0);
		assert!(shot_at(round - 0.01, 3, sun).1 > 0.99);
		assert!(shot_at(round + 0.01, 3, sun).1 > 0.99);
	}

	#[test]
	fn the_shots_differ_like_a_films() {
		let distances = SHOTS.map(|shot| shot.from.distance.min(shot.to.distance));
		assert!(distances.iter().any(|d| *d < 1.8), "none is close");
		assert!(distances.iter().any(|d| *d > 7.0), "none is far away");
		assert!(
			SHOTS.iter().any(|shot| shot.from.lens < 7.0),
			"no long lens"
		);
		assert!(SHOTS.iter().filter(|shot| shot.from.tilt > 0.8).count() >= 3);
	}
}
