//! The Earth visualizer: the planet seen from orbit, turning slowly as the camera circles it.
//!
//! The idea comes from the PS3's Earth music visualizer, whose scene files describe a globe
//! seen from orbit with an atmosphere, clouds, a glinting sea, a spiked sun, stars and a slowly
//! orbiting camera. Only those ideas are borrowed: none of Sony's code, shaders, settings or
//! images are used. The continents come from Natural Earth (public domain, see
//! [`crate::earth_land`]); the drawing, numbers and colours are our own. Like the PS3's, this
//! Earth doesn't react to the music: it turns while music plays and rests when it stops.
//!
//! **How the 3D works.** As in Lines and Canyon, the scene is kept in 3D and each frame every
//! point is *projected* to where a camera would see it. The Earth is a ball one unit across
//! from its middle, and the camera circles it [`CAMERA_DISTANCE`] away, always looking at its
//! middle, so the globe is drawn as a circle (see [`Camera`]). Like the PS3's camera, it also
//! glides slowly in and out, from a close view where the globe overflows the band to a far one
//! where it sits small among the stars (see [`EarthScene::globe_share`]).
//!
//! **The far side.** The camera can only see the part of the globe facing it, a cap that ends
//! at the globe's visible edge (its *limb*). Continents that wrap round the back are cut at
//! that edge, and their visible stretches joined along it (see [`outline_points`]).
//!
//! **The ground.** Land is green, with the great sandy deserts tan and the ice sheets white
//! (also from Natural Earth, see [`crate::earth_land::DESERTS`] and
//! [`crate::earth_land::ICE`]).
//!
//! **The real sun.** Where the sun is overhead right now is worked out from the clock (see
//! [`sun_direction`]), so the day side of the globe is the real day side, with the season's
//! tilt. The camera starts a little east of the point under the sun, looking at the evening
//! side, and circles westwards from there.
//!
//! **Day and night.** Ground facing the sun head-on is brightest, ground lit at a slant
//! dimmer, then a soft twilight band fades into a dark night side (see [`brightness`]). It is
//! drawn as [`SHADE_LAYERS`] see-through layers of darkness laid on top of each other, each
//! covering the part of the globe a little further from the sun than the last (see
//! [`shade_shape`]), so the darkness builds up smoothly. On the night side, the world's cities
//! light up, brighter the more people live there (see [`crate::earth_land::CITIES`]).
//!
//! **Clouds.** Clusters of soft puffs float just above the ground, gathered where real clouds
//! gather (see [`cloud_home`]), carried westwards near the equator and eastwards further out
//! (see [`wind`]). They are lit by the same sun: white by day, warm at sunset, dark at night,
//! where they dim the city lights below. Each puff casts a faint shadow on the ground, a little
//! away from the sun (see [`shadow_of`]).
//!
//! **The sky.** Behind the globe are stars, the real Moon (in its real place and phase, see
//! [`moon_direction`]) and the sun with its rays. When the sun is just at the Earth's edge, a
//! sunrise flash with a long streak of light blooms there (see [`paint_sunrise`]). Most stars
//! are faintly tinted, blue, warm white or orange (see [`star_tint`]). The atmosphere is drawn
//! as stacked shells of air, thicker near the ground, blue on the sunlit side and reddening
//! towards the night (see [`paint_atmosphere`]), with a thin rim along the globe's edge that
//! glows orange where day turns to night (see [`paint_rim`]). Where the sun reflects off the
//! sea towards the camera, the ocean glints, catching the lens with spikes of light; bright
//! spots spread a little red fringe, like light in a real lens (see [`paint_bloom`]).
//!
//! **Exposure.** Like a camera adjusting to the light, the picture dims a little over the day
//! side and with the sun in the frame, and lifts over the night side (see [`exposure`]).

use std::f32::consts::TAU;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::canyon::smoothstep;
use crate::earth_land::{CITIES, DESERTS, ICE, LAND, WATER};
use crate::lava_lamp::mix;
use crate::lines::{eased, unit};
use crate::state::Transport;

use gpui::{
	Background, Bounds, BoxShadow, ContentMask, Corners, Hsla, Path, PathBuilder, Pixels, Point,
	Window, fill, hsla, linear_color_stop, linear_gradient, point, px, size,
};

/// How far the camera is from the Earth's middle, in Earth radii.
const CAMERA_DISTANCE: f32 = 3.2;
/// How wide the globe is drawn, as a share of the band's shorter side, halfway through the
/// camera's glide (see [`EarthScene::globe_share`]), and how far either way the glide takes it:
/// in until the globe overflows the band, out until it sits small among the stars.
const GLOBE_SHARE: f32 = 0.8;
const GLIDE: f32 = 0.35;
/// How long one glide in and out again takes (seconds of scene time).
const GLIDE_PERIOD: f32 = 180.0;
/// The camera's exposure (see [`exposure`]): how much it dims over the day side and with the
/// sun in the frame, how much it lifts over the night side, and its limits.
const EXPOSE_DAY: f32 = 0.15;
const EXPOSE_SUN: f32 = 0.2;
const EXPOSE_NIGHT: f32 = 0.3;
const EXPOSURE: (f32, f32) = (0.65, 1.3);
/// How much a lifted exposure brightens the night side's darkest parts.
const EXPOSURE_LIFT: f32 = 0.12;
/// How far north of the equator the camera circles (radians, about 20 degrees), so the globe
/// is seen a little from above.
const CAMERA_LATITUDE: f32 = 0.35;
/// How far east of the point under the sun the camera starts (radians, about 50 degrees), so
/// the evening side of the Earth, where day turns to night, is in view.
const VIEW_OFFSET: f32 = 0.87;
/// How fast the camera circles the Earth while music plays: a full turn every four minutes
/// (radians per second). It goes west, so the Earth seems to turn east, as it really does.
const ORBIT_RATE: f32 = -TAU / 240.0;
/// How long the turning takes to reach full speed after play is pressed, and to drift to a
/// halt after a stop. (Pausing freezes it at once.)
const START_TIME: Duration = Duration::from_millis(1500);
const SETTLE_TIME: Duration = Duration::from_millis(3000);
/// Where a hidden stretch of coastline runs along the globe's edge, points are added at least
/// this often (radians round the edge), so it follows the circle rather than cutting a chord.
const ARC_STEP: f32 = 0.1;
/// Daylight: ground with the sun straight overhead has brightness 1, and ground with the sun
/// on its horizon `DAY_FLOOR`; `DAY_CURVE` below 1 keeps the day side bright for longer.
const DAY_FLOOR: f32 = 0.3;
const DAY_CURVE: f32 = 0.7;
/// The night side's brightness: dark, but the land can still just be made out.
const NIGHT: f32 = 0.08;
/// Twilight: daylight starts to fade this far before the sunset line, and is gone this far
/// past it (both as how far the sun is above or below the horizon, roughly in radians).
const TWILIGHT_ABOVE: f32 = 0.06;
const TWILIGHT_BELOW: f32 = 0.18;
/// Day and night are drawn as this many layers of darkness (see [`shade_layers`]).
const SHADE_LAYERS: usize = 64;
/// How far from the point under the sun the last layer begins (radians, about 100 degrees):
/// past it, it is full night.
const SHADE_REACH: f32 = 1.75;
/// Points along the curved edge of each layer.
const EDGE_POINTS: usize = 72;
/// A city light's size (pixels, for a globe 500 pixels across; it scales with the globe),
/// and how far its specks spread around the city (degrees, for the biggest cities).
const CITY_SIZE: f32 = 1.6;
const CITY_SPREAD: f32 = 0.9;
/// Cities at least this bright (0 to 1, see [`crate::earth_land::CITIES`]) also get a soft
/// glow around them, `CITY_GLOW_SIZE` times the size of a speck.
const CITY_GLOW: f32 = 0.6;
const CITY_GLOW_SIZE: f32 = 7.0;
/// How many stars there are, and their smallest and largest size (pixels).
const STARS: usize = 1000;
const STAR_SIZE: (f32, f32) = (0.6, 1.8);
/// How strongly a tinted star shows its tint (see [`star_tint`]).
const STAR_TINT: f32 = 0.45;
/// A bright spot's glare (see [`paint_bloom`]): how much wider its red-tinted fringe is, and
/// how much tighter its blue-tinted core, than its main glow.
const BLOOM_SPREAD: (f32, f32) = (1.35, 0.7);
/// The light spikes on a strong glint on the sea: how long at most (a share of the globe's
/// radius), how wide at the base, and how far they are turned from upright (radians).
const GLINT_SPIKE: f32 = 0.3;
const GLINT_SPIKE_WIDTH: f32 = 0.008;
const GLINT_SPIKE_TILT: f32 = 0.3;
/// How many times bigger than life the Moon is drawn, so it reads as a moon, not a dot.
const MOON_SCALE: f32 = 1.5;
/// The Moon's true size seen from the Earth: the tangent of its radius's angle (about a
/// quarter of a degree).
const MOON_RADIUS: f32 = 0.0045;
/// The sun: its bright core and its soft glow (as shares of the globe's radius on screen),
/// and its rays: how many, how long and how wide at the base (shares of the globe's radius).
const SUN_CORE: f32 = 0.04;
const SUN_GLOW: f32 = 0.35;
const SUN_RAYS: usize = 12;
const RAY_LENGTH: f32 = 0.8;
const RAY_WIDTH: f32 = 0.014;
/// The sunrise flash peaks when the sun is exactly at the Earth's edge on screen and fades
/// as it moves this far from it (a share of the globe's radius), in or out.
const FLASH_REACH: f32 = 0.05;
/// The flash's streak of light: its length and height (shares of the globe's radius).
const STREAK: (f32, f32) = (2.2, 0.03);
/// The atmosphere's shells (see [`paint_atmosphere`]): how many, how high the top one
/// reaches (a share of the globe's radius), and how visible a shell at the ground would be.
const SHELLS: usize = 12;
const AIR_HEIGHT: f32 = 0.11;
const SHELL_ALPHA: f32 = 0.11;
/// How quickly the air thins with height (a share of the globe's radius): this much higher,
/// it is about a third as thick.
const AIR_THINNING: f32 = 0.04;
/// The air is dark where the sun faces it less than `AIR_DARK` (see [`brightness`]) and fully
/// lit from `AIR_LIT`. It still glows a little past sunset, as high air catches the light.
const AIR_DARK: f32 = -0.2;
const AIR_LIT: f32 = 0.15;
/// The rim of air round the globe's edge: how many pieces it is drawn in, how wide the thin
/// bright line is and the faint haze inside it (shares of the globe's radius), and how
/// visible each is.
const RIM_PIECES: usize = 96;
const RIM_WIDTH: f32 = 0.012;
const RIM_ALPHA: f32 = 0.85;
const RIM_HAZE: f32 = 0.07;
const RIM_HAZE_ALPHA: f32 = 0.1;
/// The sun's reflection on the sea: its size (a share of the globe's radius), how visible it
/// is, and how much weaker it is where it falls on land.
const GLINT_SIZE: f32 = 0.14;
const GLINT_ALPHA: f32 = 0.5;
const LAND_GLINT: f32 = 0.25;
/// How many clouds there are, and how many soft puffs each is made of.
const CLOUDS: usize = 90;
const PUFFS: usize = 6;
/// A puff's smallest and largest radius, and how far a cloud's puffs spread round its middle
/// (angles on the globe, in radians).
const CLOUD_SIZE: (f32, f32) = (0.022, 0.05);
const CLOUD_SPREAD: f32 = 0.07;
/// How high the clouds float above the ground (a share of the globe's radius).
const CLOUD_HEIGHT: f32 = 0.012;
/// How solid a puff looks.
const CLOUD_ALPHA: f32 = 0.55;
/// How soft a puff's edge is: its blur, as a share of its width.
const PUFF_BLUR: f32 = 0.3;
/// How much the setting sun tints a cloud, at most.
const SUNSET_TINT: f32 = 0.35;
/// How fast the wind carries the clouds round (radians of longitude a second of scene time):
/// a full lap in fifteen minutes.
const CLOUD_WIND: f32 = TAU / 900.0;
/// How far a cloud's shadow is pushed away from the sun (a share of the globe's radius), and
/// how dark it is.
const SHADOW_SHIFT: f32 = 0.025;
const SHADOW_ALPHA: f32 = 0.25;

/// The colours Earth is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EarthColours {
	/// Earth's own colours: a deep blue sea and green-brown land in black space.
	Natural,
	/// Theme Earth: the theme's band colour for space, its accent colour for the land, and a
	/// mix of the two for the sea.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Earth: colours from the playing track's cover. `background` is space, `line`
	/// the land, and `light` (a third cover colour, if it has one) tints the sea.
	Dynamic {
		background: Hsla,
		line: Hsla,
		light: Option<Hsla>,
	},
}

impl EarthColours {
	/// Space, behind the globe.
	fn space(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(230.0 / 360.0, 0.5, 0.03, 1.0),
			EarthColours::Theme { band, .. } => band,
			EarthColours::Dynamic { background, .. } => background,
		}
	}

	/// The sea.
	fn sea(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(212.0 / 360.0, 0.6, 0.24, 1.0),
			EarthColours::Theme { band, accent } => mix(band, accent, 0.25),
			EarthColours::Dynamic {
				background,
				line,
				light,
			} => mix(background, light.unwrap_or(line), 0.3),
		}
	}

	/// The darkness laid over the night side.
	fn night(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(228.0 / 360.0, 0.5, 0.02, 1.0),
			EarthColours::Theme { .. } | EarthColours::Dynamic { .. } => hsla(0.0, 0.0, 0.0, 1.0),
		}
	}

	/// The stars and the Moon.
	fn stars(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(220.0 / 360.0, 0.3, 0.92, 1.0),
			EarthColours::Theme { band, accent } => mix(band, accent, 0.85),
			EarthColours::Dynamic { line, .. } => line,
		}
	}

	/// The sun, its rays and the glint on the sea.
	fn sun(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(45.0 / 360.0, 1.0, 0.93, 1.0),
			EarthColours::Theme { accent, .. } => mix(accent, hsla(0.0, 0.0, 1.0, 1.0), 0.6),
			EarthColours::Dynamic { line, light, .. } => {
				mix(light.unwrap_or(line), hsla(0.0, 0.0, 1.0, 1.0), 0.6)
			}
		}
	}

	/// The atmosphere by day.
	fn air(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(205.0 / 360.0, 0.85, 0.62, 1.0),
			EarthColours::Theme { accent, .. } => accent,
			EarthColours::Dynamic { line, light, .. } => light.unwrap_or(line),
		}
	}

	/// The atmosphere where the Earth's edge crosses from day into night.
	fn sunset(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(24.0 / 360.0, 0.95, 0.6, 1.0),
			EarthColours::Theme { band, accent } => mix(accent, band, 0.35),
			EarthColours::Dynamic { line, .. } => line,
		}
	}

	/// City lights on the night side.
	fn lights(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(40.0 / 360.0, 0.9, 0.68, 1.0),
			EarthColours::Theme { accent, .. } => accent,
			EarthColours::Dynamic { line, light, .. } => light.unwrap_or(line),
		}
	}

	/// The great sandy deserts.
	fn sand(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(36.0 / 360.0, 0.38, 0.42, 1.0),
			_ => mix(self.land(), hsla(0.0, 0.0, 1.0, 1.0), 0.15),
		}
	}

	/// Ice sheets and glaciers.
	fn ice(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(200.0 / 360.0, 0.2, 0.86, 1.0),
			_ => mix(self.land(), hsla(0.0, 0.0, 1.0, 1.0), 0.7),
		}
	}

	/// The clouds by day.
	fn clouds(self) -> Hsla {
		let white = hsla(0.0, 0.0, 0.97, 1.0);
		match self {
			EarthColours::Natural => white,
			EarthColours::Theme { band, .. } => mix(band, white, 0.85),
			EarthColours::Dynamic { background, .. } => mix(background, white, 0.8),
		}
	}

	/// The land.
	fn land(self) -> Hsla {
		match self {
			EarthColours::Natural => hsla(82.0 / 360.0, 0.25, 0.3, 1.0),
			EarthColours::Theme { band, accent } => mix(band, accent, 0.65),
			EarthColours::Dynamic {
				background, line, ..
			} => mix(background, line, 0.7),
		}
	}
}

/// Where the camera is in its orbit.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EarthScene {
	/// Scene time in seconds, which moves the camera round its orbit. It only runs while the
	/// globe turns, so pausing and resuming carries on from the same picture.
	time: f32,
	/// How fast scene time runs, from 0 (still) to 1 (full speed).
	speed: f32,
}

impl EarthScene {
	/// Move the scene on by `elapsed` real time. Playing eases up to full speed; stopping eases
	/// down to a halt; pausing freezes it at once. The music itself is ignored, like the PS3's
	/// Earth. Returns whether the scene is still moving (so whether another frame is needed).
	pub fn advance(&mut self, elapsed: Duration, transport: Transport) -> bool {
		match transport {
			Transport::Paused => return false,
			Transport::Playing => self.speed = eased(self.speed, elapsed, START_TIME, true),
			Transport::Stopped => self.speed = eased(self.speed, elapsed, SETTLE_TIME, false),
		}
		self.time += elapsed.as_secs_f32() * self.speed;
		transport == Transport::Playing || self.speed > 0.0
	}

	/// The longitude the camera is above (radians), when the sun is overhead at
	/// `sun_longitude`: it starts [`VIEW_OFFSET`] east of the sun and circles from there.
	fn camera_longitude(self, sun_longitude: f32) -> f32 {
		sun_longitude + VIEW_OFFSET + ORBIT_RATE * self.time
	}

	/// How wide the globe is drawn, as a share of the band's shorter side. The camera glides
	/// slowly in and out, like the PS3's camera paths, once every [`GLIDE_PERIOD`] of scene
	/// time: in until the globe overflows the band and its edge curves across it like a
	/// horizon, out until it sits small among the stars.
	fn globe_share(self) -> f32 {
		GLOBE_SHARE + GLIDE * (TAU * self.time / GLIDE_PERIOD).sin()
	}
}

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

/// The direction from the Earth's middle to the Moon (one unit long, in the same frame as
/// [`surface`]) at `unix_seconds` after 1 January 1970, UTC. A simple version of the Moon's
/// path (its average motion plus its biggest wobbles), good to about a degree: plenty for
/// drawing it in the right place and phase.
pub fn moon_direction(unix_seconds: f64) -> Vector {
	let days = days_since_2000(unix_seconds);
	let mean_longitude = (218.316 + 13.176_396 * days).to_radians();
	let mean_anomaly = (134.963 + 13.064_993 * days).to_radians();
	let from_node = (93.272 + 13.229_350 * days).to_radians();
	let longitude = mean_longitude + 6.289_f64.to_radians() * mean_anomaly.sin();
	let latitude = 5.128_f64.to_radians() * from_node.sin();
	above_globe(longitude, latitude, days)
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
	// How far the Earth has turned under the stars (Greenwich sidereal time).
	let sidereal = (280.460_618_37 + 360.985_647_366_29 * days).to_radians();
	let longitude = (right_ascension - sidereal).rem_euclid(std::f64::consts::TAU);
	surface(longitude as f32, declination as f32)
}

/// Where the sun and the Moon are, as seen from the Earth's middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
	pub sun: Vector,
	pub moon: Vector,
}

/// The sun and the Moon right now, by the system clock (or at 1 January 1970 without a
/// working clock).
pub fn sky_now() -> Sky {
	let seconds = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0.0, |since| since.as_secs_f64());
	Sky {
		sun: sun_direction(seconds),
		moon: moon_direction(seconds),
	}
}

/// A stored place (whole hundredths of a degree, see [`crate::earth_land`]) in degrees.
fn degrees(hundredths: i16) -> f32 {
	f32::from(hundredths) / 100.0
}

/// Whether `(lon, lat)` (degrees) is inside the flat outline `lon_lat` (see
/// [`crate::earth_land`]), treating longitude and latitude as a flat map, the way the map
/// data is drawn. (Counts how many outline edges a line due east from the point crosses: an
/// odd number means inside.)
fn inside(lon_lat: &[i16], lon: f32, lat: f32) -> bool {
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

/// Whether the place at `(lon, lat)` (degrees) is land rather than sea.
fn on_land(lon: f32, lat: f32) -> bool {
	LAND.iter().any(|o| inside(o, lon, lat)) && !WATER.iter().any(|o| inside(o, lon, lat))
}

/// The latitude (radians) of the point on the globe in direction `p`.
fn latitude_of(p: Vector) -> f32 {
	p.1.clamp(-1.0, 1.0).asin()
}

/// The longitude (radians) of the point on the globe in direction `p`.
fn longitude_of(p: Vector) -> f32 {
	p.0.atan2(p.2)
}

/// How bright the ground is (0 to 1) where the sun is `facing` (the [`dot`] of the ground's
/// direction with the sun's: 1 overhead, 0 on the horizon, below 0 set): full daylight
/// overhead, dimmer at a slant, then a twilight fade into the night's [`NIGHT`].
fn brightness(facing: f32) -> f32 {
	let day = DAY_FLOOR + (1.0 - DAY_FLOOR) * facing.max(0.0).powf(DAY_CURVE);
	let light = smoothstep(-TWILIGHT_BELOW, TWILIGHT_ABOVE, facing);
	NIGHT + (day - NIGHT) * light
}

/// The layers of darkness that draw day and night, nearest the sun first: for each, the
/// ground it covers (where the sun is `facing` less than its threshold, see [`brightness`])
/// and how see-through it is (0 clear, 1 solid). Laid on top of each other, they leave each
/// band of the globe as bright as [`brightness`] says it should be at the band's middle.
fn shade_layers() -> Vec<(f32, f32)> {
	let mut left = 1.0; // how much light gets through the layers so far
	(0..SHADE_LAYERS)
		.map(|k| {
			let angle = SHADE_REACH * (k + 1) as f32 / SHADE_LAYERS as f32;
			let next = SHADE_REACH * (k + 2) as f32 / SHADE_LAYERS as f32;
			let target = if k + 1 == SHADE_LAYERS {
				NIGHT
			} else {
				brightness(((angle + next) / 2.0).cos())
			};
			let alpha = (1.0 - target / left).clamp(0.0, 1.0);
			left *= 1.0 - alpha;
			(angle.cos(), alpha)
		})
		.collect()
}

/// A point or direction in 3D: `x` towards longitude 90 degrees east, `y` towards the north
/// pole, `z` towards longitude 0 (all on the equator for `x` and `z`).
type Vector = (f32, f32, f32);

fn dot(a: Vector, b: Vector) -> f32 {
	a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}

fn cross(a: Vector, b: Vector) -> Vector {
	(
		a.1 * b.2 - a.2 * b.1,
		a.2 * b.0 - a.0 * b.2,
		a.0 * b.1 - a.1 * b.0,
	)
}

fn scaled(a: Vector, by: f32) -> Vector {
	(a.0 * by, a.1 * by, a.2 * by)
}

fn plus(a: Vector, b: Vector) -> Vector {
	(a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

fn length(a: Vector) -> f32 {
	dot(a, a).sqrt()
}

/// `a` scaled to one unit long (or left alone if it has no length).
fn normalised(a: Vector) -> Vector {
	let l = length(a);
	if l > f32::EPSILON {
		scaled(a, 1.0 / l)
	} else {
		a
	}
}

/// The point on the globe's surface at `longitude` and `latitude` (radians).
fn surface(longitude: f32, latitude: f32) -> Vector {
	let (sin_lat, cos_lat) = latitude.sin_cos();
	let (sin_lon, cos_lon) = longitude.sin_cos();
	(cos_lat * sin_lon, sin_lat, cos_lat * cos_lon)
}

/// The camera: where it is, which way is right and up in the picture, and how it turns 3D
/// points into screen positions.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Camera {
	/// The direction from the Earth's middle to the camera (one unit long).
	eye: Vector,
	/// Which way is right and up in the picture (one unit long each).
	right: Vector,
	up: Vector,
	/// How strongly points are enlarged (pixels per unit, one unit in front of the camera).
	focal: f32,
	/// The same for things infinitely far away (stars, the sun, the Moon). It doesn't change as
	/// the camera glides in and out: coming closer to the Earth makes it look bigger, not the
	/// sky.
	sky_focal: f32,
	/// Where the Earth's middle is on screen (pixels), which is also the band's middle.
	centre_x: f32,
	centre_y: f32,
	/// Half the band's size (pixels).
	half_width: f32,
	half_height: f32,
}

impl Camera {
	/// The camera above `longitude` (radians) at [`CAMERA_LATITUDE`], for a band of the given
	/// size and position, close enough that the globe is `share` of the band's shorter side.
	fn new(longitude: f32, share: f32, left: f32, top: f32, width: f32, height: f32) -> Self {
		let eye = surface(longitude, CAMERA_LATITUDE);
		// East is to the right; "up" is then at right angles to both, towards the north.
		let right = normalised(cross((0.0, 1.0, 0.0), eye));
		let up = cross(eye, right);
		let enlarge = (CAMERA_DISTANCE * CAMERA_DISTANCE - 1.0).sqrt();
		let radius = share * width.min(height) / 2.0;
		let sky_radius = GLOBE_SHARE * width.min(height) / 2.0;
		Camera {
			eye,
			right,
			up,
			focal: radius * enlarge,
			sky_focal: sky_radius * enlarge,
			centre_x: left + width / 2.0,
			centre_y: top + height / 2.0,
			half_width: width / 2.0,
			half_height: height / 2.0,
		}
	}

	/// The size the sun's glow, rays and flash are drawn to (pixels): the globe's radius at
	/// the middle of the camera's glide, so they keep their size as the camera glides.
	fn sky_radius(self) -> f32 {
		self.sky_focal / (CAMERA_DISTANCE * CAMERA_DISTANCE - 1.0).sqrt()
	}

	/// How big the globe is drawn: the radius of its circle on screen (pixels).
	fn screen_radius(self) -> f32 {
		self.focal / (CAMERA_DISTANCE * CAMERA_DISTANCE - 1.0).sqrt()
	}
}

/// How far towards the camera a point must be (its [`dot`] with [`Camera::eye`]) to be on the
/// visible side. It isn't 0, because from close by a camera sees a bit less than half a ball.
fn horizon() -> f32 {
	1.0 / CAMERA_DISTANCE
}

/// Where the point `p` (on or inside the globe) appears on screen (pixels). The camera is
/// outside the globe looking at its middle, so every such point is in front of it.
fn project(camera: Camera, p: Vector) -> (f32, f32) {
	let depth = CAMERA_DISTANCE - dot(p, camera.eye);
	let x = camera.centre_x + camera.focal * dot(p, camera.right) / depth;
	let y = camera.centre_y - camera.focal * dot(p, camera.up) / depth;
	(x, y)
}

/// The point on the globe's visible edge in the same direction as `p`, seen from the camera:
/// where a hidden point is slid to, so hidden coastline runs along the edge.
fn limb_point(camera: Camera, p: Vector) -> Vector {
	// The part of `p` that is across the view, at right angles to the camera's direction.
	let across = plus(p, scaled(camera.eye, -dot(p, camera.eye)));
	let direction = if length(across) > 1e-4 {
		normalised(across)
	} else {
		camera.right // straight behind the middle: any direction will do
	};
	let h = horizon();
	plus(
		scaled(camera.eye, h),
		scaled(direction, (1.0 - h * h).sqrt()),
	)
}

/// The angle of a point on the globe's edge round the picture (radians), for following the
/// edge between two hidden points.
fn limb_angle(camera: Camera, p: Vector) -> f32 {
	dot(p, camera.up).atan2(dot(p, camera.right))
}

/// The point on the globe's edge at `angle` round the picture (see [`limb_angle`]).
fn limb_at(camera: Camera, angle: f32) -> Vector {
	let h = horizon();
	let direction = plus(
		scaled(camera.right, angle.cos()),
		scaled(camera.up, angle.sin()),
	);
	plus(
		scaled(camera.eye, h),
		scaled(direction, (1.0 - h * h).sqrt()),
	)
}

/// A visible stretch of an outline: from where it comes into view over the globe's edge
/// (`enters`, an angle round the edge, see [`limb_angle`]) to where it goes out of view again
/// (`leaves`). `points` starts and ends with those two crossing points.
struct Stretch {
	points: Vec<Vector>,
	enters: f32,
	leaves: f32,
}

/// The outline `lon_lat` (flat longitude, latitude pairs in hundredths of a degree, see
/// [`crate::earth_land`]) as seen by `camera`, cut to the side of the globe facing it, as one
/// or more shapes to fill. `None` if none of it is visible.
///
/// An outline that goes behind the globe is cut into visible stretches, joined along the
/// globe's edge. Two rules make the joins right:
/// - They go round the edge the same way round as the outline goes round its land (see
///   [`goes_anticlockwise`]), which keeps the land on the inside. The hidden part of an
///   outline can wrap right round the back of the globe (from East Asia, the Americas do), so
///   where it slides along the edge is no guide.
/// - Where a stretch leaves, the join runs to the nearest place round the edge (that way
///   round) where a stretch enters, which isn't always the next stretch along the outline. So
///   one outline can make several separate shapes: the visible bits of a continent whose coast
///   dips behind the globe here and there.
fn outline_points(camera: Camera, lon_lat: &[i16]) -> Option<Vec<Vec<Point<Pixels>>>> {
	let pairs = lon_lat.as_chunks::<2>().0;
	let points: Vec<Vector> = pairs
		.iter()
		.map(|&[lon, lat]| surface(degrees(lon).to_radians(), degrees(lat).to_radians()))
		.collect();
	let h = horizon();
	let shows = |p: Vector| dot(p, camera.eye) >= h;
	if !points.iter().any(|&p| shows(p)) {
		return None;
	}
	let count = points.len();
	// Start just before the outline comes into view, so every stretch is walked whole. An
	// outline that never goes out of view is drawn as it is.
	let Some(start) = (0..count).find(|&i| !shows(points[i]) && shows(points[(i + 1) % count]))
	else {
		return Some(vec![projected(camera, &points)]);
	};
	let mut stretches: Vec<Stretch> = Vec::new();
	let mut current: Option<Stretch> = None;
	for step in 0..count {
		let p = points[(start + step) % count];
		let next = points[(start + step + 1) % count];
		if shows(p)
			&& let Some(stretch) = current.as_mut()
		{
			stretch.points.push(p);
		}
		if shows(p) == shows(next) {
			continue;
		}
		// The outline crosses the edge between these two points: find where.
		let (here, there) = (dot(p, camera.eye), dot(next, camera.eye));
		let t = (h - here) / (there - here);
		let crossing = limb_point(camera, plus(scaled(p, 1.0 - t), scaled(next, t)));
		let angle = limb_angle(camera, crossing);
		if shows(p) {
			if let Some(mut stretch) = current.take() {
				stretch.points.push(crossing);
				stretch.leaves = angle;
				stretches.push(stretch);
			}
		} else {
			current = Some(Stretch {
				points: vec![crossing],
				enters: angle,
				leaves: angle,
			});
		}
	}
	let anticlockwise = goes_anticlockwise(pairs);
	// For each stretch, the one whose start is nearest round the edge from its end.
	let joins: Vec<usize> = stretches
		.iter()
		.map(|stretch| {
			(0..stretches.len())
				.min_by(|&a, &b| {
					let to_a = edge_turn(stretch.leaves, stretches[a].enters, anticlockwise);
					let to_b = edge_turn(stretch.leaves, stretches[b].enters, anticlockwise);
					to_a.abs().total_cmp(&to_b.abs())
				})
				.expect("an outline that goes out of view comes back into view")
		})
		.collect();
	let mut used = vec![false; stretches.len()];
	let mut shapes = Vec::new();
	for first in 0..stretches.len() {
		let mut shape: Vec<Vector> = Vec::new();
		let mut at = first;
		while !used[at] {
			used[at] = true;
			let stretch = &stretches[at];
			shape.extend(&stretch.points);
			let to = joins[at];
			along_edge(
				camera,
				stretch.leaves,
				stretches[to].enters,
				anticlockwise,
				&mut shape,
			);
			at = to;
		}
		if !shape.is_empty() {
			shapes.push(projected(camera, &shape));
		}
	}
	Some(shapes)
}

/// Where the points `points` on the globe appear on screen.
fn projected(camera: Camera, points: &[Vector]) -> Vec<Point<Pixels>> {
	points
		.iter()
		.map(|&p| {
			let (x, y) = project(camera, p);
			point(px(x), px(y))
		})
		.collect()
}

/// How far round the globe's edge (radians) it is from angle `from` to angle `to` (see
/// [`limb_angle`]), going anticlockwise on screen (a positive turn) or clockwise (negative).
fn edge_turn(from: f32, to: f32, anticlockwise: bool) -> f32 {
	if anticlockwise {
		(to - from).rem_euclid(TAU)
	} else {
		-(from - to).rem_euclid(TAU)
	}
}

/// Add points (to `seen`) along the globe's edge from angle `from` to angle `to` (see
/// [`limb_angle`]), about [`ARC_STEP`] apart, going anticlockwise on screen or clockwise.
fn along_edge(camera: Camera, from: f32, to: f32, anticlockwise: bool, seen: &mut Vec<Vector>) {
	let turn = edge_turn(from, to, anticlockwise);
	let steps = (turn.abs() / ARC_STEP) as usize;
	for step in 1..=steps {
		let angle = from + turn * step as f32 / (steps + 1) as f32;
		seen.push(limb_at(camera, angle));
	}
}

/// Whether the outline `pairs` (longitude, latitude) goes anticlockwise round the shape it
/// encloses on the flat map, with east to the right and north up (the same way round as it
/// looks on the globe from outside). Worked out from the outline's area with the "shoelace"
/// sum, which comes out positive for anticlockwise outlines.
fn goes_anticlockwise(pairs: &[[i16; 2]]) -> bool {
	let mut twice_area = 0.0_f64;
	for (i, &[x1, y1]) in pairs.iter().enumerate() {
		let [x2, y2] = pairs[(i + 1) % pairs.len()];
		twice_area += f64::from(x1) * f64::from(y2) - f64::from(x2) * f64::from(y1);
	}
	twice_area > 0.0
}

/// The part of the visible globe where the sun is `facing` less than `threshold` (see
/// [`brightness`]): ground further from the point under the sun than a given angle.
#[derive(Debug, PartialEq)]
enum Shade {
	/// None of the visible globe.
	Nothing,
	/// All of it.
	Disc,
	/// The inside of this outline.
	Inside(Vec<Point<Pixels>>),
	/// All of the globe except the inside of this outline.
	Outside(Vec<Point<Pixels>>),
}

/// Where on screen the sun is `facing` the ground less than `threshold`, for the sun in
/// direction `sun` (see [`Shade`]).
///
/// The edge of that ground is a circle round the globe. The camera sees all of it, none of it,
/// or one stretch of it (a circle crosses the globe's visible edge at most twice). In the last
/// case the shape is that stretch, closed off along the globe's edge on whichever side is
/// darker.
fn shade_shape(camera: Camera, sun: Vector, threshold: f32) -> Shade {
	let h = horizon();
	let ring = (1.0 - threshold * threshold).max(0.0).sqrt();
	// Two directions at right angles to the sun, to walk round the circle with.
	let helper = if sun.1.abs() < 0.9 {
		(0.0, 1.0, 0.0)
	} else {
		(1.0, 0.0, 0.0)
	};
	let u = normalised(cross(sun, helper));
	let v = cross(sun, u);
	let circle = |angle: f32| {
		plus(
			scaled(sun, threshold),
			plus(scaled(u, ring * angle.cos()), scaled(v, ring * angle.sin())),
		)
	};
	let to_screen = |p: Vector| {
		let (x, y) = project(camera, p);
		point(px(x), px(y))
	};
	// How far towards the camera the circle's point at angle `a` is:
	// `base + sway * cos(a - middle)`.
	let base = threshold * dot(sun, camera.eye);
	let (ue, ve) = (dot(u, camera.eye), dot(v, camera.eye));
	let sway = ring * (ue * ue + ve * ve).sqrt();
	let middle = ve.atan2(ue);
	let under_camera_dark = dot(camera.eye, sun) < threshold;
	let cut = if sway > 1e-6 {
		(h - base) / sway
	} else if base >= h {
		-2.0
	} else {
		2.0
	};
	if cut >= 1.0 {
		// The circle is all out of sight: the visible globe is all on one side of it.
		return if under_camera_dark {
			Shade::Disc
		} else {
			Shade::Nothing
		};
	}
	if cut <= -1.0 {
		// The circle is all in sight, so it rings the smaller side, which faces the camera:
		// the dark side when it is past the sunset line, otherwise the light side.
		let outline = (0..EDGE_POINTS)
			.map(|i| to_screen(circle(TAU * i as f32 / EDGE_POINTS as f32)))
			.collect();
		return if threshold < 0.0 {
			Shade::Inside(outline)
		} else {
			Shade::Outside(outline)
		};
	}
	// One stretch is in sight: walk it, then back along the globe's edge on the dark side.
	let half = cut.acos();
	let mut points: Vec<Vector> = (0..=EDGE_POINTS)
		.map(|i| circle(middle - half + 2.0 * half * i as f32 / EDGE_POINTS as f32))
		.collect();
	let from = limb_angle(camera, circle(middle + half));
	let to = limb_angle(camera, circle(middle - half));
	let forward = (to - from).rem_euclid(TAU);
	let turn = if dot(limb_at(camera, from + forward / 2.0), sun) < threshold {
		forward
	} else {
		forward - TAU
	};
	let steps = (turn.abs() / ARC_STEP).ceil().max(1.0) as usize;
	points.extend((1..steps).map(|s| limb_at(camera, from + turn * s as f32 / steps as f32)));
	Shade::Inside(points.into_iter().map(to_screen).collect())
}

/// The globe's outline on screen, as a polygon.
fn disc_outline(camera: Camera) -> Vec<Point<Pixels>> {
	(0..EDGE_POINTS)
		.map(|i| {
			let (x, y) = project(camera, limb_at(camera, TAU * i as f32 / EDGE_POINTS as f32));
			point(px(x), px(y))
		})
		.collect()
}

/// Paint day and night over the globe: each of [`shade_layers`] in the night colour.
fn paint_shade(camera: Camera, sun: Vector, colours: EarthColours, window: &mut Window) {
	let night = colours.night();
	let disc = disc_outline(camera);
	for (threshold, alpha) in shade_layers() {
		let path = match shade_shape(camera, sun, threshold) {
			Shade::Nothing => None,
			Shade::Disc => fill_path(&[&disc]),
			Shade::Inside(outline) => fill_path(&[&outline]),
			// The globe with a hole cut out: GPUI fills shapes "even-odd", so the part inside
			// both outlines is left empty.
			Shade::Outside(outline) => fill_path(&[&disc, &outline]),
		};
		if let Some(path) = path {
			window.paint_path(path, night.opacity(alpha));
		}
	}
}

/// Paint the city lights on the night side: each city a few specks scattered round it, more,
/// bigger and brighter the more people live there, the biggest with a soft glow, fading in
/// through twilight and towards the globe's edge.
fn paint_cities(
	camera: Camera,
	sun: Vector,
	exposure: f32,
	colours: EarthColours,
	window: &mut Window,
) {
	let light = colours.lights();
	let scale = (camera.screen_radius() / 250.0).clamp(0.5, 2.0);
	let h = horizon();
	for (i, &[lon, lat, size]) in CITIES.as_chunks::<3>().0.iter().enumerate() {
		let (lon, lat, size) = (degrees(lon), degrees(lat), degrees(size));
		let place = surface(lon.to_radians(), lat.to_radians());
		let facing_camera = dot(place, camera.eye);
		let dark = smoothstep(0.02, -0.12, dot(place, sun));
		if facing_camera < h || dark <= 0.0 {
			continue;
		}
		let alpha =
			((0.35 + 0.65 * size) * dark * smoothstep(h, h + 0.12, facing_camera) * exposure)
				.min(1.0);
		let specks = 1 + (size * 3.0) as u32;
		for s in 0..specks {
			let seed = (i as u32).wrapping_mul(8).wrapping_add(s);
			let spread = CITY_SPREAD * size * if s == 0 { 0.0 } else { 1.0 };
			let dx = spread * (unit(seed) - 0.5);
			let dy = spread * (unit(seed ^ 0x5555_5555) - 0.5);
			let speck = surface((lon + dx).to_radians(), (lat + dy).to_radians());
			let (x, y) = project(camera, speck);
			let diameter = CITY_SIZE * scale * (0.7 + 0.6 * size);
			let dot_alpha = alpha * if s == 0 { 1.0 } else { 0.7 };
			window.paint_quad(
				fill(circle(x, y, diameter), light.opacity(dot_alpha))
					.corner_radii(px(diameter / 2.0)),
			);
		}
		if size >= CITY_GLOW {
			let (x, y) = project(camera, place);
			let glow = CITY_SIZE * scale * CITY_GLOW_SIZE * size;
			window.paint_shadows(
				circle(x, y, glow),
				Corners::all(px(glow / 2.0)),
				&[BoxShadow {
					color: light.opacity(0.25 * alpha),
					offset: point(px(0.0), px(0.0)),
					blur_radius: px(glow),
					spread_radius: px(0.0),
				}],
			);
		}
	}
}

/// The square around a circle `diameter` pixels wide centred on `(x, y)`.
fn circle(x: f32, y: f32, diameter: f32) -> Bounds<Pixels> {
	let radius = diameter / 2.0;
	Bounds::new(
		point(px(x - radius), px(y - radius)),
		size(px(diameter), px(diameter)),
	)
}

/// Where something infinitely far away in `direction` (a star, the sun, the Moon) appears on
/// screen (pixels), or `None` if it is behind the camera.
fn project_far(camera: Camera, direction: Vector) -> Option<(f32, f32)> {
	let ahead = -dot(direction, camera.eye);
	if ahead <= 1e-3 {
		return None;
	}
	let x = camera.centre_x + camera.sky_focal * dot(direction, camera.right) / ahead;
	let y = camera.centre_y - camera.sky_focal * dot(direction, camera.up) / ahead;
	Some((x, y))
}

/// How far `(x, y)` is from the middle of the globe on screen, as a share of its radius (so
/// below 1 is in front of the globe).
fn from_globe(camera: Camera, x: f32, y: f32) -> f32 {
	((x - camera.centre_x).powi(2) + (y - camera.centre_y).powi(2)).sqrt() / camera.screen_radius()
}

/// A random direction for star `i` (the same every time), spread evenly over the sky.
fn star_direction(i: usize) -> Vector {
	let seed = 0x0700_0000 ^ (i as u32).wrapping_mul(3);
	let height = 2.0 * unit(seed) - 1.0;
	let around = TAU * unit(seed + 1);
	let ring = (1.0 - height * height).sqrt();
	(ring * around.cos(), height, ring * around.sin())
}

/// The tint of star `i`, if it has one: like real stars of different heats, most are a little
/// blue, warm white or orange; about a quarter stay plain.
fn star_tint(i: usize) -> Option<Hsla> {
	let pick = unit(0x0C00_0000 ^ i as u32);
	if pick < 0.25 {
		None
	} else if pick < 0.55 {
		Some(hsla(215.0 / 360.0, 0.9, 0.78, 1.0))
	} else if pick < 0.85 {
		Some(hsla(48.0 / 360.0, 0.8, 0.82, 1.0))
	} else {
		Some(hsla(26.0 / 360.0, 0.9, 0.7, 1.0))
	}
}

/// Paint the stars that aren't hidden behind the globe: mostly faint, a few bright, and
/// brighter or fainter with the camera's `exposure`.
fn paint_stars(camera: Camera, exposure: f32, colours: EarthColours, window: &mut Window) {
	let plain = colours.stars();
	for i in 0..STARS {
		let Some((x, y)) = project_far(camera, star_direction(i)) else {
			continue;
		};
		if from_globe(camera, x, y) < 1.02 {
			continue;
		}
		let shine = unit(0x0800_0000 ^ i as u32).powi(3);
		let diameter = STAR_SIZE.0 + (STAR_SIZE.1 - STAR_SIZE.0) * shine;
		let alpha = ((0.3 + 0.7 * shine) * exposure).min(1.0);
		let colour = star_tint(i).map_or(plain, |tint| mix(plain, tint, STAR_TINT));
		window.paint_quad(
			fill(circle(x, y, diameter), colour.opacity(alpha)).corner_radii(px(diameter / 2.0)),
		);
	}
}

/// Paint the Moon, if it is in view and not behind the globe: a disc with its dark side drawn
/// over it, set by where the sun is (its phase). A small disc, so a dark disc slid away from
/// the sun is close enough to the true shape of each phase.
fn paint_moon(camera: Camera, sky: Sky, colours: EarthColours, window: &mut Window) {
	let Some((x, y)) = project_far(camera, sky.moon) else {
		return;
	};
	let radius = (camera.sky_focal * MOON_RADIUS * MOON_SCALE).max(2.0);
	if from_globe(camera, x, y) < 1.0 + radius / camera.screen_radius() {
		return;
	}
	window.paint_quad(fill(circle(x, y, 2.0 * radius), colours.stars()).corner_radii(px(radius)));
	// How lit it is: 0 new (the sun behind it), 1 full (the sun behind us).
	let lit = (1.0 - dot(sky.moon, sky.sun)) / 2.0;
	// Which way the sun is from the Moon, on screen.
	let away = (dot(sky.sun, camera.right), -dot(sky.sun, camera.up));
	let length = (away.0 * away.0 + away.1 * away.1).sqrt().max(1e-3);
	let slide = 2.0 * radius * lit;
	let (dx, dy) = (-away.0 / length * slide, -away.1 / length * slide);
	window.paint_quad(
		fill(
			circle(x + dx, y + dy, 2.0 * radius),
			colours.space().opacity(0.92),
		)
		.corner_radii(px(radius)),
	);
}

/// Paint the sun, if it is in view: a bright core in a soft glow, with rays. It is drawn
/// before the globe, so the globe hides it when it is behind. Its rays fade as it nears the
/// globe's edge, so they don't poke out from behind it.
fn paint_sun(
	camera: Camera,
	scene: EarthScene,
	sky: Sky,
	colours: EarthColours,
	window: &mut Window,
) {
	let Some((x, y)) = project_far(camera, sky.sun) else {
		return;
	};
	let radius = camera.sky_radius();
	let shown = smoothstep(0.98, 1.06, from_globe(camera, x, y));
	let colour = colours.sun();
	paint_bloom(window, x, y, SUN_GLOW * radius, colour, 0.5);
	glow(window, x, y, SUN_CORE * radius, colour);
	if shown <= 0.0 {
		return;
	}
	for ray in 0..SUN_RAYS {
		let seed = 0x0900_0000 ^ ray as u32;
		let angle = TAU * (ray as f32 + 0.4 * unit(seed)) / SUN_RAYS as f32;
		let shimmer = 0.85 + 0.15 * (0.7 * scene.time + TAU * unit(seed + 1)).sin();
		let length = RAY_LENGTH * radius * (0.45 + 0.55 * unit(seed + 2)) * shimmer * shown;
		paint_ray(
			window,
			(x, y),
			angle,
			length,
			RAY_WIDTH * radius,
			colour.opacity(0.7 * shown),
		);
	}
}

/// Paint one ray of light from `from` (pixels) at `angle` (radians, 0 is right, turning
/// clockwise on screen): a thin wedge `width` pixels wide at its base, `length` pixels long,
/// fading to nothing at its tip.
fn paint_ray(
	window: &mut Window,
	from: (f32, f32),
	angle: f32,
	length: f32,
	width: f32,
	colour: Hsla,
) {
	let (dx, dy) = (angle.cos(), angle.sin());
	let (nx, ny) = (-dy * width / 2.0, dx * width / 2.0);
	let corners = [
		point(px(from.0 + nx), px(from.1 + ny)),
		point(px(from.0 - nx), px(from.1 - ny)),
		point(px(from.0 + dx * length), px(from.1 + dy * length)),
	];
	let Some(path) = fill_path(&[&corners]) else {
		return;
	};
	// A gradient's angle is measured from "up", turning clockwise (90 is to the right), and
	// it runs from the first colour to the second that way: here from the sun outwards.
	let gradient_angle = dx.atan2(-dy).to_degrees();
	window.paint_path(
		path,
		linear_gradient(
			gradient_angle,
			linear_color_stop(colour, 0.0),
			linear_color_stop(colour.opacity(0.0), 1.0),
		),
	);
}

/// Paint a soft round glow `diameter` pixels across centred on `(x, y)`.
fn glow(window: &mut Window, x: f32, y: f32, diameter: f32, colour: Hsla) {
	window.paint_shadows(
		circle(x, y, diameter),
		Corners::all(px(diameter / 2.0)),
		&[BoxShadow {
			color: colour,
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(diameter / 2.0),
			spread_radius: px(0.0),
		}],
	);
}

/// Paint the sunrise flash: when the sun is right at the globe's edge (just about to come out
/// from behind it, or just gone), a burst of light where it touches the edge with a long
/// streak of light across it, like a camera catching the first ray of sunrise.
fn paint_sunrise(camera: Camera, sky: Sky, colours: EarthColours, window: &mut Window) {
	let Some((x, y)) = project_far(camera, sky.sun) else {
		return;
	};
	let radius = camera.screen_radius();
	let off_edge = from_globe(camera, x, y) - 1.0;
	let flash = (-(off_edge / FLASH_REACH).powi(2)).exp();
	if flash < 0.02 {
		return;
	}
	// Where the sun touches the globe's edge, on screen.
	let (dx, dy) = (x - camera.centre_x, y - camera.centre_y);
	let reach = (dx * dx + dy * dy).sqrt().max(1e-3);
	let (ex, ey) = (
		camera.centre_x + dx / reach * radius,
		camera.centre_y + dy / reach * radius,
	);
	let colour = colours.sun();
	let scale = camera.sky_radius();
	glow(window, ex, ey, 0.5 * scale, colour.opacity(0.6 * flash));
	glow(window, ex, ey, 0.12 * scale, colour.opacity(flash));
	let (long, tall) = (STREAK.0 * scale, STREAK.1 * scale);
	window.paint_shadows(
		Bounds::new(
			point(px(ex - long / 2.0), px(ey - tall / 2.0)),
			size(px(long), px(tall)),
		),
		Corners::all(px(tall / 2.0)),
		&[BoxShadow {
			color: colour.opacity(0.55 * flash),
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(tall * 2.0),
			spread_radius: px(0.0),
		}],
	);
}

/// Paint the atmosphere round the globe as [`SHELLS`] thin see-through shells of air, from
/// the highest down, packed closer together near the ground where the air is thicker. Low air
/// looks paler, high air a deeper blue. Each shell is lit by the sun, blue on the day side and
/// reddening towards the night side, where it fades out. Drawn before the globe, which covers
/// their middles.
fn paint_atmosphere(camera: Camera, sky: Sky, colours: EarthColours, window: &mut Window) {
	let light = EdgeLight::new(camera, sky.sun);
	let (air, sunset) = (colours.air(), colours.sunset());
	for shell in (0..SHELLS).rev() {
		let share = (shell + 1) as f32 / SHELLS as f32;
		let height = AIR_HEIGHT * share.powf(1.5);
		let alpha = SHELL_ALPHA * (-height / AIR_THINNING).exp();
		let day = mix(air, hsla(0.0, 0.0, 1.0, 1.0), 0.35 * (1.0 - share));
		let Some(path) = fill_path(&[&ring(camera, 1.0 + height)]) else {
			continue;
		};
		window.paint_path(path, light.shell(day, sunset, alpha));
	}
}

/// How the sun lights the globe's edge. Round the edge, how much the sun faces the air rises
/// and falls smoothly: it is `middle + swing * cos(angle - towards)`, for the edge point at
/// `angle` (see [`limb_angle`]), so it changes evenly along one line across the screen, the
/// sun's direction. That lets one straight colour gradient light a whole shell.
#[derive(Debug, Clone, Copy)]
struct EdgeLight {
	middle: f32,
	swing: f32,
	/// The sun's direction across the screen, as an angle round the edge (radians).
	towards: f32,
}

impl EdgeLight {
	fn new(camera: Camera, sun: Vector) -> Self {
		let h = horizon();
		let (across, upwards) = (dot(sun, camera.right), dot(sun, camera.up));
		EdgeLight {
			middle: h * dot(camera.eye, sun),
			swing: (1.0 - h * h).sqrt() * across.hypot(upwards),
			towards: upwards.atan2(across),
		}
	}

	/// How much the sun faces the edge at `angle` round it.
	fn facing(self, angle: f32) -> f32 {
		self.middle + self.swing * (angle - self.towards).cos()
	}

	/// The colour for a shell of air `alpha` visible: from clear on the night side, through
	/// `sunset` near the twilight, to `day` on the sunlit side.
	fn shell(self, day: Hsla, sunset: Hsla, alpha: f32) -> Background {
		let lit = |facing: f32| alpha * smoothstep(AIR_DARK, AIR_LIT, facing);
		if self.swing < 1e-3 {
			return day.opacity(lit(self.middle)).into();
		}
		// Where along the gradient (0 on the far side from the sun, 1 on the sunward side) the
		// sun faces the edge by `facing`, and back.
		let place =
			|facing: f32| (((facing - self.middle) / self.swing + 1.0) / 2.0).clamp(0.0, 1.0);
		let facing_at = |place: f32| self.middle + self.swing * (2.0 * place - 1.0);
		let (dark, bright) = (place(AIR_DARK), place(AIR_LIT));
		if bright - dark < 1e-3 {
			// The whole edge is on one side of the twilight.
			return day.opacity(lit(self.middle)).into();
		}
		// GPUI measures a gradient's angle in degrees from "up", turning clockwise.
		let angle = self.towards.cos().atan2(self.towards.sin()).to_degrees();
		linear_gradient(
			angle,
			linear_color_stop(sunset.opacity(lit(facing_at(dark))), dark),
			linear_color_stop(day.opacity(lit(facing_at(bright))), bright),
		)
	}
}

/// The outline of a circle round the globe's middle on screen, `scale` times the globe's size.
fn ring(camera: Camera, scale: f32) -> Vec<Point<Pixels>> {
	let radius = camera.screen_radius() * scale;
	(0..EDGE_POINTS)
		.map(|i| {
			let angle = TAU * i as f32 / EDGE_POINTS as f32;
			point(
				px(camera.centre_x + radius * angle.cos()),
				px(camera.centre_y - radius * angle.sin()),
			)
		})
		.collect()
}

/// Paint the rim of air round the globe's edge, in [`RIM_PIECES`] pieces, each lit by where
/// the sun is for that stretch of the edge: blue by day, orange where the edge crosses from
/// day into night, fading out on the night side. A faint, wider haze runs just inside it.
fn paint_rim(camera: Camera, sky: Sky, colours: EarthColours, window: &mut Window) {
	let radius = camera.screen_radius();
	let (air, sunset) = (colours.air(), colours.sunset());
	let width = (RIM_WIDTH * radius).max(1.2);
	let haze = RIM_HAZE * radius;
	let light = EdgeLight::new(camera, sky.sun);
	for piece in 0..RIM_PIECES {
		let start = TAU * piece as f32 / RIM_PIECES as f32;
		let end = TAU * (piece + 1) as f32 / RIM_PIECES as f32;
		let facing = light.facing((start + end) / 2.0);
		let lit = smoothstep(AIR_DARK, AIR_LIT, facing);
		if lit <= 0.0 {
			continue;
		}
		let colour = mix(air, sunset, (-(facing / 0.18).powi(2)).exp());
		let along = |angle: f32, inset: f32| {
			let (x, y) = project(camera, limb_at(camera, angle));
			let shrink = 1.0 - inset / radius;
			let (x, y) = (
				camera.centre_x + (x - camera.centre_x) * shrink,
				camera.centre_y + (y - camera.centre_y) * shrink,
			);
			point(px(x), px(y))
		};
		let middle = (start + end) / 2.0;
		let line = [along(start, 0.0), along(middle, 0.0), along(end, 0.0)];
		let inner = [
			along(start, haze / 2.0),
			along(middle, haze / 2.0),
			along(end, haze / 2.0),
		];
		if let Some(path) = stroke_path(&inner, haze) {
			window.paint_path(path, colour.opacity(RIM_HAZE_ALPHA * lit));
		}
		if let Some(path) = stroke_path(&line, width) {
			window.paint_path(path, colour.opacity(RIM_ALPHA * lit));
		}
	}
}

/// Paint the sun's reflection on the sea: a soft highlight where the sea's surface would
/// bounce sunlight straight to the camera, weaker if that place is land.
fn paint_glint(camera: Camera, sky: Sky, colours: EarthColours, window: &mut Window) {
	// The surface faces halfway between the sun and the camera where it reflects one into
	// the other.
	let spot = normalised(plus(sky.sun, camera.eye));
	let (facing_camera, facing_sun) = (dot(spot, camera.eye), dot(spot, sky.sun));
	if facing_camera < horizon() + 0.02 || facing_sun < 0.05 {
		return;
	}
	let land = on_land(
		longitude_of(spot).to_degrees(),
		latitude_of(spot).to_degrees(),
	);
	let strength = GLINT_ALPHA
		* smoothstep(0.05, 0.4, facing_sun)
		* smoothstep(horizon(), horizon() + 0.2, facing_camera)
		* if land { LAND_GLINT } else { 1.0 };
	let (x, y) = project(camera, spot);
	let radius = camera.screen_radius();
	let colour = colours.sun();
	paint_bloom(window, x, y, GLINT_SIZE * radius, colour, strength);
	// A strong glint catches the lens with four thin spikes of light.
	let spikes = strength / GLINT_ALPHA;
	for spike in 0..4 {
		let angle = GLINT_SPIKE_TILT + spike as f32 * TAU / 4.0;
		paint_ray(
			window,
			(x, y),
			angle,
			GLINT_SPIKE * radius * spikes,
			GLINT_SPIKE_WIDTH * radius,
			colour.opacity(0.8 * strength),
		);
	}
}

/// Paint a bright spot's glare: a soft glow `diameter` pixels across in `colour`, as visible
/// as `strength` (0 to 1), with a slightly wider red-tinted fringe and a tighter blue-tinted
/// core, the way a camera lens spreads red light a little further than blue.
fn paint_bloom(window: &mut Window, x: f32, y: f32, diameter: f32, colour: Hsla, strength: f32) {
	let fringe = mix(colour, hsla(8.0 / 360.0, 1.0, 0.6, 1.0), 0.5);
	let core = mix(colour, hsla(215.0 / 360.0, 1.0, 0.88, 1.0), 0.3);
	glow(
		window,
		x,
		y,
		diameter * BLOOM_SPREAD.0,
		fringe.opacity(0.35 * strength),
	);
	glow(window, x, y, diameter, colour.opacity(strength));
	glow(
		window,
		x,
		y,
		diameter * BLOOM_SPREAD.1,
		core.opacity(0.6 * strength),
	);
}

/// A line `width` pixels wide through `points`, or `None` if there is nothing to draw.
fn stroke_path(points: &[Point<Pixels>], width: f32) -> Option<Path<Pixels>> {
	let (first, rest) = points.split_first()?;
	if rest.is_empty() {
		return None;
	}
	let mut path = PathBuilder::stroke(px(width));
	path.move_to(*first);
	for p in rest {
		path.line_to(*p);
	}
	path.build().ok()
}

/// One puff of cloud: where it is (a direction from the Earth's middle, one unit long) and how
/// big (its radius, as an angle on the globe, in radians).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Puff {
	at: Vector,
	size: f32,
}

/// Where cloud `cloud` starts: its longitude and latitude (radians). Most clouds gather where
/// real ones do: a band just north of the equator, and the stormy belts about 40 to 65 degrees
/// north and south. The rest are scattered anywhere short of the poles.
fn cloud_home(cloud: usize) -> (f32, f32) {
	let seed = 0x0A00_0000 ^ (cloud as u32).wrapping_mul(4);
	let (pick, along, across) = (unit(seed), unit(seed + 1), unit(seed + 2));
	let latitude: f32 = if pick < 0.3 {
		5.0 + 9.0 * (2.0 * across - 1.0)
	} else if pick < 0.75 {
		let side = if unit(seed + 3) < 0.5 { -1.0 } else { 1.0 };
		side * (40.0 + 25.0 * across)
	} else {
		70.0 * (2.0 * across - 1.0)
	};
	(TAU * along, latitude.to_radians())
}

/// How fast the wind carries a cloud at `latitude` (radians) round the globe, in radians of
/// longitude a second: westwards near the equator (the trade winds), eastwards further out
/// (the westerlies).
fn wind(latitude: f32) -> f32 {
	if latitude.abs() < 30f32.to_radians() {
		-CLOUD_WIND
	} else {
		CLOUD_WIND
	}
}

/// Every puff of every cloud at scene time `time` (seconds), after the wind has carried them.
/// A cloud's puffs move together, so clouds keep their shape. Clouds in the stormy belts are
/// stretched east to west, like the long bands of cloud along real storm fronts.
fn cloud_puffs(time: f32) -> Vec<Puff> {
	let mut puffs = Vec::with_capacity(CLOUDS * PUFFS);
	for cloud in 0..CLOUDS {
		let (longitude, latitude) = cloud_home(cloud);
		let longitude = longitude + wind(latitude) * time;
		let stretch = if latitude.abs() > 35f32.to_radians() {
			2.2
		} else {
			1.0
		};
		for puff in 0..PUFFS {
			let seed = 0x0B00_0000 ^ ((cloud * PUFFS + puff) as u32).wrapping_mul(3);
			let east = CLOUD_SPREAD * stretch * (2.0 * unit(seed) - 1.0);
			let north = CLOUD_SPREAD * (2.0 * unit(seed + 1) - 1.0);
			// A step east covers less ground nearer the poles, so it is widened to match.
			let east = east / latitude.cos().max(0.2);
			puffs.push(Puff {
				at: surface(longitude + east, latitude + north),
				size: CLOUD_SIZE.0 + (CLOUD_SIZE.1 - CLOUD_SIZE.0) * unit(seed + 2),
			});
		}
	}
	puffs
}

/// Where on the ground the shadow of a cloud above `at` falls: pushed a little away from the
/// sun in direction `sun`.
fn shadow_of(at: Vector, sun: Vector) -> Vector {
	normalised(plus(at, scaled(sun, -SHADOW_SHIFT)))
}

/// How much of something on the globe at `p` shows: 1 well inside the side facing the camera,
/// fading to nothing towards the edge (so soft puffs never spill over it), or `None` once it
/// has gone.
fn edge_fade(camera: Camera, p: Vector) -> Option<f32> {
	let fade = smoothstep(horizon() + 0.02, horizon() + 0.3, dot(p, camera.eye));
	(fade > 0.0).then_some(fade)
}

/// Paint the clouds' shadows on the sunlit ground. Drawn before day and night, so the
/// twilight fades them like the ground they fall on.
fn paint_cloud_shadows(camera: Camera, sun: Vector, puffs: &[Puff], window: &mut Window) {
	for puff in puffs {
		let day = smoothstep(0.0, 0.25, dot(puff.at, sun));
		if day <= 0.0 {
			continue;
		}
		let ground = shadow_of(puff.at, sun);
		let Some(fade) = edge_fade(camera, ground) else {
			continue;
		};
		let (x, y) = project(camera, ground);
		let diameter = puff_width(camera, x, y, puff.size);
		paint_puff(
			window,
			x,
			y,
			diameter,
			hsla(0.0, 0.0, 0.0, SHADOW_ALPHA * day * fade),
		);
	}
}

/// Paint the clouds, lit by the sun: white by day, warm where the sun is setting on them,
/// dark at night.
fn paint_clouds(
	camera: Camera,
	sun: Vector,
	puffs: &[Puff],
	colours: EarthColours,
	window: &mut Window,
) {
	let (white, sunset) = (colours.clouds(), colours.sunset());
	for puff in puffs {
		let Some(fade) = edge_fade(camera, puff.at) else {
			continue;
		};
		let facing = dot(puff.at, sun);
		let colour = mix(
			white,
			sunset,
			SUNSET_TINT * (-(facing / 0.12).powi(2)).exp(),
		);
		let lit = hsla(
			colour.h,
			colour.s,
			colour.l * brightness(facing),
			CLOUD_ALPHA * fade,
		);
		let (x, y) = project(camera, scaled(puff.at, 1.0 + CLOUD_HEIGHT));
		paint_puff(window, x, y, puff_width(camera, x, y, puff.size), lit);
	}
}

/// How wide (pixels) to draw a puff of radius `size` (an angle on the globe) at `(x, y)` on
/// screen: its true width, but squeezed near the globe's edge so its soft outside stays
/// within the globe (which also looks like clouds seen edge-on).
fn puff_width(camera: Camera, x: f32, y: f32, size: f32) -> f32 {
	let radius = camera.screen_radius();
	let room = (1.0 - from_globe(camera, x, y)).max(0.0) * radius;
	// A puff's glow reaches half its width plus its blur from its middle.
	(2.0 * size * radius).min(room / (0.5 + PUFF_BLUR))
}

/// Paint one soft puff (of cloud or of shadow) `diameter` pixels across centred on `(x, y)`.
fn paint_puff(window: &mut Window, x: f32, y: f32, diameter: f32, colour: Hsla) {
	if diameter < 0.5 {
		return;
	}
	window.paint_shadows(
		circle(x, y, diameter),
		Corners::all(px(diameter / 2.0)),
		&[BoxShadow {
			color: colour,
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(PUFF_BLUR * diameter),
			spread_radius: px(0.0),
		}],
	);
}

/// The camera's exposure for this view, like a camera adjusting to the light: below 1 it
/// darkens the picture, above 1 it lifts it. Looking at the day side dims it a little, the sun
/// in the frame dims it more, and looking at the night side lifts it, so city lights and stars
/// glow brighter. The view only changes slowly, so the exposure eases along with it.
fn exposure(camera: Camera, sky: Sky) -> f32 {
	let day = dot(camera.eye, sky.sun);
	let adjusted = 1.0 - EXPOSE_DAY * day.max(0.0) + EXPOSE_NIGHT * (-day).max(0.0)
		- EXPOSE_SUN * sun_in_frame(camera, sky.sun);
	adjusted.clamp(EXPOSURE.0, EXPOSURE.1)
}

/// How much the sun in direction `sun` is in the frame: 1 inside the band and clear of the
/// globe, fading to 0 as it moves out of the band or behind the globe.
fn sun_in_frame(camera: Camera, sun: Vector) -> f32 {
	let Some((x, y)) = project_far(camera, sun) else {
		return 0.0;
	};
	let margin = 0.1 * camera.sky_radius();
	let inside = |offset: f32, half: f32| smoothstep(half + margin, half - margin, offset.abs());
	inside(x - camera.centre_x, camera.half_width)
		* inside(y - camera.centre_y, camera.half_height)
		* smoothstep(0.98, 1.06, from_globe(camera, x, y))
}

/// Paint the camera's `exposure` (see [`exposure`]) over the globe `disc`: a see-through dark
/// layer to dim it, or a faint glow of air colour to lift its darkest parts.
fn paint_exposure(disc: Bounds<Pixels>, exposure: f32, colours: EarthColours, window: &mut Window) {
	let radius = disc.size.width / 2.0;
	let layer = if exposure < 1.0 {
		hsla(0.0, 0.0, 0.0, 1.0 - exposure)
	} else {
		colours.air().opacity(EXPOSURE_LIFT * (exposure - 1.0))
	};
	window.paint_quad(fill(disc, layer).corner_radii(radius));
}

/// Paint `scene` into `bounds` in `colours`, with the sun and Moon where `sky` says (see
/// [`sky_now`]): space with its stars, the Moon and the sun, the atmosphere's halo, the globe
/// (sea, land, day and night, city lights), the glint on the sea, the rim of air, and the
/// sunrise flash.
pub fn paint_earth(
	bounds: Bounds<Pixels>,
	scene: EarthScene,
	sky: Sky,
	colours: EarthColours,
	window: &mut Window,
) {
	let sun = sky.sun;
	window.paint_quad(fill(bounds, colours.space()));
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let camera = Camera::new(
		scene.camera_longitude(longitude_of(sun)),
		scene.globe_share(),
		f32::from(bounds.origin.x),
		f32::from(bounds.origin.y),
		width,
		height,
	);
	let radius = camera.screen_radius();
	let disc = Bounds::new(
		point(px(camera.centre_x - radius), px(camera.centre_y - radius)),
		size(px(2.0 * radius), px(2.0 * radius)),
	);
	let exposure = exposure(camera, sky);
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		paint_stars(camera, exposure, colours, window);
		paint_moon(camera, sky, colours, window);
		paint_sun(camera, scene, sky, colours, window);
		paint_atmosphere(camera, sky, colours, window);
		window.paint_quad(fill(disc, colours.sea()).corner_radii(px(radius)));
		let ground = [
			(LAND, colours.land()),
			(DESERTS, colours.sand()),
			(ICE, colours.ice()),
			(WATER, colours.sea()),
		];
		for (outlines, colour) in ground {
			for outline in outlines {
				let Some(shapes) = outline_points(camera, outline) else {
					continue;
				};
				let shapes: Vec<&[Point<Pixels>]> = shapes.iter().map(Vec::as_slice).collect();
				if let Some(path) = fill_path(&shapes) {
					window.paint_path(path, colour);
				}
			}
		}
		let puffs = cloud_puffs(scene.time);
		paint_cloud_shadows(camera, sun, &puffs, window);
		paint_shade(camera, sun, colours, window);
		paint_cities(camera, sun, exposure, colours, window);
		paint_clouds(camera, sun, &puffs, colours, window);
		paint_exposure(disc, exposure, colours, window);
		paint_glint(camera, sky, colours, window);
		paint_rim(camera, sky, colours, window);
		paint_sunrise(camera, sky, colours, window);
	});
}

/// The filled shape inside `outlines` (several outlines make one shape, where an outline
/// inside another cuts a hole), or `None` if there is nothing to draw.
fn fill_path(outlines: &[&[Point<Pixels>]]) -> Option<Path<Pixels>> {
	let mut path = PathBuilder::fill();
	let mut any = false;
	for outline in outlines {
		let Some((first, rest)) = outline.split_first() else {
			continue;
		};
		if rest.len() < 2 {
			continue;
		}
		path.move_to(*first);
		for p in rest {
			path.line_to(*p);
		}
		path.close();
		any = true;
	}
	if !any {
		return None;
	}
	path.build().ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn camera_at(longitude: f32) -> Camera {
		Camera::new(longitude, GLOBE_SHARE, 0.0, 0.0, 800.0, 400.0)
	}

	fn close(a: Vector, b: Vector) -> bool {
		length(plus(a, scaled(b, -1.0))) < 1e-5
	}

	#[test]
	fn the_land_data_is_well_formed() {
		assert!(LAND.len() > 100);
		for outline in LAND.iter().chain(WATER) {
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
	fn surface_points_lie_where_expected() {
		assert!(close(surface(0.0, 0.0), (0.0, 0.0, 1.0)));
		assert!(close(surface(TAU / 4.0, 0.0), (1.0, 0.0, 0.0)));
		assert!(close(surface(0.3, TAU / 4.0), (0.0, 1.0, 0.0)));
	}

	#[test]
	fn the_point_under_the_camera_is_drawn_in_the_middle() {
		let c = camera_at(0.5);
		let (x, y) = project(c, surface(0.5, CAMERA_LATITUDE));
		assert!((x - 400.0).abs() < 1e-3 && (y - 200.0).abs() < 1e-3);
	}

	#[test]
	fn east_is_right_and_north_is_up() {
		let c = camera_at(0.0);
		let (east, _) = project(c, surface(0.2, CAMERA_LATITUDE));
		let (_, north) = project(c, surface(0.0, CAMERA_LATITUDE + 0.2));
		assert!(east > 400.0);
		assert!(north < 200.0);
	}

	#[test]
	fn the_globe_fills_its_share_of_the_band() {
		let c = camera_at(0.0);
		assert!((c.screen_radius() - GLOBE_SHARE * 400.0 / 2.0).abs() < 1e-3);
	}

	#[test]
	fn edge_points_land_on_the_globes_circle() {
		let c = camera_at(1.0);
		for step in 0..36 {
			let p = limb_at(c, step as f32 * TAU / 36.0);
			assert!((length(p) - 1.0).abs() < 1e-5, "on the surface");
			assert!(
				(dot(p, c.eye) - horizon()).abs() < 1e-5,
				"on the visible edge"
			);
			let (x, y) = project(c, p);
			let from_middle = ((x - c.centre_x).powi(2) + (y - c.centre_y).powi(2)).sqrt();
			assert!(
				(from_middle - c.screen_radius()).abs() < 0.01,
				"{from_middle}"
			);
		}
	}

	#[test]
	fn hidden_points_slide_onto_the_edge() {
		let c = camera_at(0.0);
		let behind = surface(2.5, -0.4);
		assert!(dot(behind, c.eye) < horizon());
		let slid = limb_point(c, behind);
		assert!((dot(slid, c.eye) - horizon()).abs() < 1e-5);
		assert!((length(slid) - 1.0).abs() < 1e-5);
		// Straight behind the middle still gives a point on the edge.
		let opposite = scaled(c.eye, -1.0);
		assert!((dot(limb_point(c, opposite), c.eye) - horizon()).abs() < 1e-5);
	}

	#[test]
	fn outlines_never_leave_the_globe() {
		for longitude in [0.0, 1.3, 2.9, -2.0] {
			let c = camera_at(longitude);
			let mut drawn = 0;
			for outline in LAND {
				let Some(points) = outline_points(c, outline) else {
					continue;
				};
				drawn += 1;
				for p in points.into_iter().flatten() {
					let (x, y) = (f32::from(p.x), f32::from(p.y));
					let from_middle = ((x - c.centre_x).powi(2) + (y - c.centre_y).powi(2)).sqrt();
					assert!(from_middle <= c.screen_radius() + 0.01, "{from_middle}");
				}
			}
			assert!(drawn > 0, "something is visible from {longitude}");
		}
	}

	/// Whether `(x, y)` is inside the filled outline `points` on screen, filled the way GPUI
	/// fills paths (a point is inside if a line from it crosses the outline an odd number of
	/// times).
	fn filled_at(points: &[Point<Pixels>], x: f32, y: f32) -> bool {
		let mut inside = false;
		for (i, a) in points.iter().enumerate() {
			let b = points[(i + 1) % points.len()];
			let (x1, y1, x2, y2) = (
				f32::from(a.x),
				f32::from(a.y),
				f32::from(b.x),
				f32::from(b.y),
			);
			if (y1 > y) != (y2 > y) && x < x1 + (y - y1) / (y2 - y1) * (x2 - x1) {
				inside = !inside;
			}
		}
		inside
	}

	#[test]
	fn land_is_drawn_where_the_map_has_land_from_every_side() {
		// Turn the camera right round. From each side, check places across the visible globe
		// are drawn as land exactly where the map says land is (allowing a few near coasts,
		// where the map's straight edges and the drawing's straight edges differ slightly).
		for turn in 0..180 {
			let c = camera_at(turn as f32 * TAU / 180.0);
			let outlines: Vec<Vec<Point<Pixels>>> = LAND
				.iter()
				.filter_map(|o| outline_points(c, o))
				.flatten()
				.collect();
			let (mut checked, mut wrong) = (0, 0);
			for lat in (-80..=80).step_by(8) {
				for lon in (-180..180).step_by(8) {
					let (lon, lat) = (lon as f32, lat as f32);
					let place = surface(lon.to_radians(), lat.to_radians());
					if dot(place, c.eye) < horizon() + 0.15
						|| WATER.iter().any(|w| inside(w, lon, lat))
					{
						continue;
					}
					let (x, y) = project(c, place);
					let drawn = outlines.iter().any(|o| filled_at(o, x, y));
					checked += 1;
					wrong += usize::from(drawn != on_land(lon, lat));
				}
			}
			assert!(
				wrong * 10 < checked,
				"from camera turn {turn}: {wrong} of {checked} places drawn wrongly"
			);
		}
	}

	#[test]
	fn outlines_know_which_way_round_they_go() {
		// A square walked east, north, west, south is anticlockwise; backwards, clockwise.
		let square = [[0, 0], [1000, 0], [1000, 1000], [0, 1000]];
		assert!(goes_anticlockwise(&square));
		let backwards: Vec<[i16; 2]> = square.iter().rev().copied().collect();
		assert!(!goes_anticlockwise(&backwards));
	}

	#[test]
	fn an_outline_entirely_behind_is_skipped() {
		// A small square around longitude 180 on the equator, seen from longitude 0.
		let square = [17900, -100, 17900, 100, -17900, 100, -17900, -100];
		assert!(outline_points(camera_at(0.0), &square).is_none());
		assert!(outline_points(camera_at(TAU / 2.0), &square).is_some());
	}

	#[test]
	fn hidden_stretches_follow_the_edge() {
		// A band of latitude half hidden: its hidden part is drawn along the edge, with no gap
		// between neighbouring points much bigger than one arc step.
		let c = camera_at(0.0);
		// Every 10 degrees round the world, along 5 degrees north, then back along 5 south.
		let longitudes: Vec<i16> = (-18000..=18000).step_by(1000).collect();
		let mut band = Vec::new();
		for &lon in &longitudes {
			band.extend([lon, 500]);
		}
		for &lon in longitudes.iter().rev() {
			band.extend([lon, -500]);
		}
		let shapes = outline_points(c, &band).expect("half of it faces the camera");
		assert_eq!(shapes.len(), 1, "one visible stretch makes one shape");
		let longest = shapes[0]
			.windows(2)
			.map(|w| {
				let (dx, dy) = (f32::from(w[1].x - w[0].x), f32::from(w[1].y - w[0].y));
				(dx * dx + dy * dy).sqrt()
			})
			.fold(0.0, f32::max);
		assert!(longest < c.screen_radius() * 0.3, "longest step {longest}");
	}

	#[test]
	fn playing_turns_the_globe_and_pausing_freezes_it() {
		let mut scene = EarthScene::default();
		let start = scene.camera_longitude(0.0);
		assert!(scene.advance(Duration::from_millis(500), Transport::Playing));
		scene.advance(Duration::from_millis(500), Transport::Playing);
		let turned = scene.camera_longitude(0.0);
		assert!(turned != start);
		assert!(!scene.advance(Duration::from_secs(1), Transport::Paused));
		assert_eq!(scene.camera_longitude(0.0), turned);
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
	fn the_camera_starts_on_the_evening_side() {
		let scene = EarthScene::default();
		assert!((scene.camera_longitude(1.0) - 1.0 - VIEW_OFFSET).abs() < 1e-6);
	}

	#[test]
	fn brightness_falls_from_noon_through_twilight_to_night() {
		assert!((brightness(1.0) - 1.0).abs() < 1e-6);
		let mut last = 2.0;
		for step in 0..=100 {
			let facing = 1.0 - step as f32 * 0.02;
			let b = brightness(facing);
			assert!(
				b <= last + 1e-6,
				"brighter further from the sun at {facing}"
			);
			last = b;
		}
		assert!((brightness(-0.5) - NIGHT).abs() < 1e-6);
	}

	#[test]
	fn the_layers_add_up_to_the_brightness() {
		// The light left after every layer that covers a band matches the band's brightness.
		let layers = shade_layers();
		let mut left = 1.0;
		for (k, (_, alpha)) in layers.iter().enumerate() {
			assert!((0.0..=1.0).contains(alpha));
			left *= 1.0 - alpha;
			let angle = SHADE_REACH * (k as f32 + 1.5) / SHADE_LAYERS as f32;
			let target = if k + 1 == SHADE_LAYERS {
				NIGHT
			} else {
				brightness(angle.cos())
			};
			assert!(
				(left - target).abs() < 1e-4,
				"layer {k}: {left} vs {target}"
			);
		}
	}

	#[test]
	fn shade_covers_the_right_side() {
		let c = camera_at(0.0);
		// Sun behind the camera: the facing side is all day, and deep night is out of sight.
		assert_eq!(shade_shape(c, c.eye, -0.2), Shade::Nothing);
		// Sun behind the globe: the facing side is all night.
		assert_eq!(shade_shape(c, scaled(c.eye, -1.0), -0.2), Shade::Disc);
		// Sun behind the camera, but a threshold near 1: everything but a spot is darkened.
		assert!(matches!(shade_shape(c, c.eye, 0.95), Shade::Outside(_)));
		// Sun off to the east: night is on the west, inside an outline.
		let east = surface(TAU / 4.0, CAMERA_LATITUDE);
		let Shade::Inside(outline) = shade_shape(c, east, 0.0) else {
			panic!("expected an outline");
		};
		let mean_x: f32 =
			outline.iter().map(|p| f32::from(p.x)).sum::<f32>() / outline.len() as f32;
		assert!(
			mean_x < c.centre_x,
			"night should be on the west (left) side"
		);
	}

	#[test]
	fn shade_outlines_stay_on_the_globe() {
		let c = camera_at(0.4);
		for (threshold, _) in shade_layers() {
			for sun_longitude in [0.0, 1.0, 2.0, 3.0, 4.0, 5.0] {
				let sun = surface(sun_longitude, 0.3);
				let outline = match shade_shape(c, sun, threshold) {
					Shade::Inside(o) | Shade::Outside(o) => o,
					Shade::Nothing | Shade::Disc => continue,
				};
				for p in outline {
					let (x, y) = (f32::from(p.x), f32::from(p.y));
					let from_middle = ((x - c.centre_x).powi(2) + (y - c.centre_y).powi(2)).sqrt();
					assert!(from_middle <= c.screen_radius() + 0.05, "{from_middle}");
				}
			}
		}
	}

	#[test]
	fn the_moon_lines_up_with_the_sun_at_new_and_full_moon() {
		// The total solar eclipse of 8 April 2024, and the full moon of 23 April 2024.
		let new = 1_712_600_460.0;
		let full = 1_713_916_140.0;
		assert!(dot(moon_direction(new), sun_direction(new)) > 0.99);
		assert!(dot(moon_direction(full), sun_direction(full)) < -0.98);
	}

	#[test]
	fn the_sun_is_unchanged_by_sharing_the_sky_maths() {
		// Same checks as before the Moon arrived: seasons and noon.
		assert!((sun_latitude(1_718_916_660.0) - 23.44).abs() < 0.1);
		let noon = longitude_of(sun_direction(1_713_182_400.0)).to_degrees();
		assert!(noon.abs() < 1.0);
	}

	#[test]
	fn far_things_ahead_are_drawn_and_behind_are_not() {
		let c = camera_at(0.0);
		// Straight past the globe, away from the camera: drawn in the middle.
		let (x, y) = project_far(c, scaled(c.eye, -1.0)).expect("ahead of the camera");
		assert!((x - c.centre_x).abs() < 1e-3 && (y - c.centre_y).abs() < 1e-3);
		assert!(from_globe(c, x, y) < 1.0, "hidden behind the globe");
		// Behind the camera: not drawn.
		assert!(project_far(c, c.eye).is_none());
	}

	#[test]
	fn the_camera_glides_in_and_out_smoothly() {
		let mut scene = EarthScene::default();
		assert!((scene.globe_share() - GLOBE_SHARE).abs() < 1e-6);
		let (mut nearest, mut furthest, mut last) = (0.0_f32, f32::MAX, scene.globe_share());
		for _ in 0..(GLIDE_PERIOD as usize) {
			scene.time += 1.0;
			let share = scene.globe_share();
			assert!((share - last).abs() < 0.02, "a jump from {last} to {share}");
			(nearest, furthest, last) = (nearest.max(share), furthest.min(share), share);
		}
		// In until the globe overflows the band, out until it is under half its height.
		assert!(nearest > 1.1 && furthest < 0.5, "{furthest}..{nearest}");
	}

	#[test]
	fn gliding_in_enlarges_the_globe_but_not_the_sky() {
		let far = Camera::new(0.3, 0.5, 0.0, 0.0, 800.0, 400.0);
		let near = Camera::new(0.3, 1.0, 0.0, 0.0, 800.0, 400.0);
		assert!((near.screen_radius() - 2.0 * far.screen_radius()).abs() < 1e-3);
		let star = star_direction(7);
		assert_eq!(project_far(far, star), project_far(near, star));
		assert_eq!(far.sky_radius(), near.sky_radius());
	}

	#[test]
	fn exposure_dims_for_the_day_and_the_sun_and_lifts_for_the_night() {
		let c = camera_at(0.0);
		let over_day = Sky {
			sun: c.eye,
			moon: c.up,
		};
		let over_night = Sky {
			sun: scaled(c.eye, -1.0),
			moon: c.up,
		};
		assert!(exposure(c, over_day) < 1.0);
		assert!(exposure(c, over_night) > 1.0);
		// The sun just beside the globe, in the frame: dimmer still than with it out of view.
		let beside = normalised(plus(scaled(c.eye, -1.0), scaled(c.right, 0.45)));
		let in_frame = Sky {
			sun: beside,
			moon: c.up,
		};
		assert!(sun_in_frame(c, beside) > 0.9);
		let without_sun = 1.0 + EXPOSE_NIGHT * dot(c.eye, beside).abs();
		assert!(exposure(c, in_frame) < without_sun - 0.1);
		for sky in [over_day, over_night, in_frame] {
			let e = exposure(c, sky);
			assert!((EXPOSURE.0..=EXPOSURE.1).contains(&e));
		}
	}

	#[test]
	fn the_sun_lights_the_edge_along_one_line_across_the_screen() {
		let c = camera_at(0.4);
		for sun in [surface(1.2, 0.3), surface(-2.0, -0.5), surface(3.0, 0.1)] {
			let light = EdgeLight::new(c, sun);
			for step in 0..36 {
				let angle = step as f32 * TAU / 36.0;
				let actual = dot(limb_at(c, angle), sun);
				assert!((light.facing(angle) - actual).abs() < 1e-4);
			}
		}
	}

	#[test]
	fn about_a_quarter_of_the_stars_stay_plain() {
		let plain = (0..STARS).filter(|&i| star_tint(i).is_none()).count();
		assert!(
			plain * 6 > STARS && plain * 3 < STARS,
			"{plain} of {STARS} plain"
		);
		// The tints come in more than one colour.
		let mut hues: Vec<u32> = (0..STARS)
			.filter_map(star_tint)
			.map(|tint| (tint.h * 360.0).round() as u32)
			.collect();
		hues.sort_unstable();
		hues.dedup();
		assert_eq!(hues.len(), 3);
	}

	#[test]
	fn stars_are_spread_over_the_whole_sky() {
		let (mut north, mut east) = (0, 0);
		for i in 0..STARS {
			let star = star_direction(i);
			assert!((length(star) - 1.0).abs() < 1e-4);
			north += usize::from(star.1 > 0.0);
			east += usize::from(star.0 > 0.0);
		}
		for half in [north, east] {
			assert!(half > STARS / 3 && half < 2 * STARS / 3, "{half}");
		}
	}

	#[test]
	fn clouds_gather_in_the_cloudy_belts() {
		// Few clouds in the dry belts either side of the tropics (15 to 35 degrees).
		let dry = (0..CLOUDS)
			.filter(|&c| (15.0..35.0).contains(&cloud_home(c).1.to_degrees().abs()))
			.count();
		assert!(
			dry * 5 < CLOUDS,
			"{dry} of {CLOUDS} clouds in the dry belts"
		);
	}

	#[test]
	fn puffs_sit_on_the_globe() {
		let puffs = cloud_puffs(0.0);
		assert_eq!(puffs.len(), CLOUDS * PUFFS);
		for puff in puffs {
			assert!((length(puff.at) - 1.0).abs() < 1e-4);
			assert!((CLOUD_SIZE.0..=CLOUD_SIZE.1).contains(&puff.size));
			assert!(latitude_of(puff.at).to_degrees().abs() < 80.0);
		}
	}

	#[test]
	fn winds_blow_west_near_the_equator_and_east_further_out() {
		assert!(wind(0.1) < 0.0);
		assert!(wind(-0.1) < 0.0);
		assert!(wind(0.9) > 0.0);
		assert!(wind(-0.9) > 0.0);
		// The same time gives the same sky; time moves the clouds.
		assert_eq!(cloud_puffs(12.0), cloud_puffs(12.0));
		assert_ne!(cloud_puffs(0.0), cloud_puffs(12.0));
	}

	#[test]
	fn cloud_shadows_fall_away_from_the_sun() {
		let sun = surface(0.0, 0.0);
		let cloud = surface(0.5, 0.2);
		let shadow = shadow_of(cloud, sun);
		assert!((length(shadow) - 1.0).abs() < 1e-5);
		assert!(dot(shadow, sun) < dot(cloud, sun));
	}

	#[test]
	fn puffs_near_the_edge_are_squeezed_to_stay_on_the_globe() {
		let c = camera_at(0.0);
		let radius = c.screen_radius();
		// In the middle, a puff keeps its true size.
		let middle = puff_width(c, c.centre_x, c.centre_y, CLOUD_SIZE.1);
		assert!((middle - 2.0 * CLOUD_SIZE.1 * radius).abs() < 1e-3);
		// Near the edge, its soft outside still ends inside the globe.
		let (x, y) = (c.centre_x + 0.95 * radius, c.centre_y);
		let width = puff_width(c, x, y, CLOUD_SIZE.1);
		assert!(0.95 * radius + (0.5 + PUFF_BLUR) * width <= radius + 1e-3);
	}

	#[test]
	fn clouds_fade_out_before_the_edge() {
		let c = camera_at(0.0);
		assert_eq!(edge_fade(c, c.eye), Some(1.0));
		assert_eq!(edge_fade(c, limb_point(c, surface(TAU / 4.0, 0.0))), None);
		assert_eq!(edge_fade(c, scaled(c.eye, -1.0)), None);
	}

	#[test]
	fn the_glint_spot_lies_between_the_sun_and_the_camera() {
		let c = camera_at(0.0);
		let sun = surface(0.6, 0.2);
		let spot = normalised(plus(sun, c.eye));
		assert!((dot(spot, sun) - dot(spot, c.eye)).abs() < 1e-5);
	}

	#[test]
	fn the_ice_and_desert_data_is_well_formed() {
		for outline in ICE.iter().chain(DESERTS) {
			assert!(outline.len() >= 6 && outline.len().is_multiple_of(2));
			for &[lon, lat] in outline.as_chunks::<2>().0 {
				assert!((-18000..=18000).contains(&lon) && (-9000..=9000).contains(&lat));
			}
		}
		let in_any =
			|outlines: &[&[i16]], lon: f32, lat: f32| outlines.iter().any(|o| inside(o, lon, lat));
		// Inland Greenland is ice; the Sahara, Arabia's Empty Quarter and Australia's Great
		// Sandy Desert are sand; the Amazon, the Congo and Western Europe are neither.
		assert!(in_any(ICE, -40.0, 72.0));
		for (lon, lat) in [(10.0, 23.0), (50.0, 20.0), (124.0, -21.0)] {
			assert!(in_any(DESERTS, lon, lat), "({lon}, {lat}) is desert");
		}
		for (lon, lat) in [(-60.0, -5.0), (22.0, 0.0), (5.0, 48.0)] {
			assert!(
				!in_any(DESERTS, lon, lat) && !in_any(ICE, lon, lat),
				"({lon}, {lat})"
			);
		}
	}

	#[test]
	fn the_city_data_is_well_formed() {
		assert!(CITIES.len().is_multiple_of(3) && CITIES.len() / 3 > 1000);
		for &[lon, lat, size] in CITIES.as_chunks::<3>().0 {
			assert!((-18000..=18000).contains(&lon) && (-9000..=9000).contains(&lat));
			assert!((0..=100).contains(&size));
		}
	}

	#[test]
	fn stopping_drifts_to_a_halt_then_stops_animating() {
		let mut scene = EarthScene::default();
		for _ in 0..40 {
			scene.advance(Duration::from_millis(100), Transport::Playing);
		}
		let mut moving = true;
		for _ in 0..40 {
			moving = scene.advance(Duration::from_millis(100), Transport::Stopped);
		}
		assert!(!moving);
	}
}
