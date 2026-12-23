//! The Lines and Ribbons visualizers: silk woven from fine, glowing threads, sweeping through 3D
//! space over a soft gradient, with glitter drifting off it. Lines draws one broad cloth;
//! Ribbons three narrower ones, moved by the bass, the middle and the treble of the music (see
//! [`LinesShape`]). The cloth itself, and how the music moves it, is in [`crate::silk`];
//! everything around it (the sky, the colors, the particles, the camera) is here.
//!
//! The idea comes from the PS3's menu background wave, and the version of it in the PS3's music
//! player, which looks along the cloth from closer by, with a stronger glow and one dark corner.
//! Only those ideas are borrowed: none of Sony's code, shaders, pictures or settings are used,
//! and the shapes, numbers and colors here are our own.
//!
//! **How the 3D works.** GPUI draws flat shapes; it has no 3D engine. So the scene is kept in
//! 3D here, and every frame each point is *projected*: moved to where it would appear on screen
//! for a camera looking into the band (farther things shrink towards the middle). The results
//! are then drawn as smooth GPU paths, farthest cloth first (the "painter's algorithm"). Only a
//! few thousand points are worked out per frame; the GPU still does all the drawing.
//!
//! **Any window shape.** The same scene is drawn in a flat strip along the window, a wide screen
//! and a screen on its side, so its proportions follow the shape of the band (see [`Frame`]).
//!
//! **Finishing touches**, again ideas only, suggested by the names of the PS3 scene's parts:
//! - *Sheen*: in Lines' own colors, the silk's color shifts a little as it turns, like the
//!   shimmer on a soap bubble.
//! - *A color for every month*: Lines' own colors change with the calendar month (see
//!   [`MONTH_HUES`]).
//! - *Time of day*: Lines' own sky is darker at night, with whiter lines, and brighter by day;
//!   at dawn and dusk the glow and the right of the sky warm towards orange (see [`daylight`],
//!   which reads the local time through `crate::clock`).
//! - *A four-color sky*: the background fades from one color at the top to another at the
//!   bottom, with a tint over each side and a dark corner at the bottom left.
//! - *Particles with a life*: most particles are shed by the cloth, a few just drift by. Each is
//!   thrown out, mostly upwards, then sinks slowly as the wind picks it up, wandering further
//!   and further off its path like dust in the air (see [`carried`], [`fallen`] and
//!   [`wandered`]). It fades out and comes back
//!   somewhere new. Each is a slowly tumbling flake of glitter: dim for most of its turn, it
//!   flashes for a moment as it faces the light (see [`glint`]), and its color runs round the
//!   rainbow as it turns (see [`shimmer`]). Treble makes them all sparkle.
//! - *Depth of field*: particles range from just in front of the camera to far behind the cloth.
//!   Like a camera lens focused on the middle of the scene, those near the focus are crisp
//!   points and the rest go soft (see [`defocus`]). Near particles also drift past faster than
//!   far ones, as they would in life.
//!
//! **The music.** Every frequency band plucks its own part of the cloth as it is heard (see
//! [`crate::silk`]). How loud the music is as a whole makes the scene flow faster and glow
//! brighter: loudness is measured as RMS (the average strength of the newest samples, see
//! [`loudness`]), turned into a level from 0 to 1 (see [`level`]), then smoothed into the
//! scene's *energy*, which rises quickly and falls slowly.
//!
//! Lines draws in its own colors (a sky in the month's color, following the time of day); Theme
//! Lines takes the theme's band and accent colors instead, and Dynamic Lines the playing
//! track's cover colors (see [`LinesColors`]).

use std::f32::consts::TAU;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::canyon::smoothstep;
use crate::lava_lamp::mix;
use crate::silk::{Cloth, LINES_CLOTH, RIBBON_CLOTHS, Strings, paint_cloth, unit_long};
use crate::state::Transport;

use gpui::{
	Bounds, BoxShadow, ContentMask, Corners, Hsla, Pixels, Window, fill, hsla, linear_color_stop,
	linear_gradient, point, px, size, white,
};

/// How far to each side particles drift before they come back in on the other (1 is the edge of
/// the view).
const SPAN: f32 = 1.3;
/// Half the camera's view from top to bottom, as the tangent of the angle (about 25 degrees).
const TAN_HALF_VIEW: f32 = 0.466;
/// Points closer to the camera than this are not drawn (they would blow up to huge sizes).
const NEAR_CLIP: f32 = 0.5;
/// The depth range the fog is spread over: particles at `NEAR_DEPTH` are clearest,
/// particles at `FAR_DEPTH` faintest.
const NEAR_DEPTH: f32 = 3.0;
const FAR_DEPTH: f32 = 8.0;
/// How visible the nearest and the farthest particles are.
const NEAR_ALPHA: f32 = 0.9;
const FAR_ALPHA: f32 = 0.3;
/// How long the ribbons take to reach full speed after play is pressed, and to drift to a halt
/// after a stop. (Pausing freezes them at once.)
const START_TIME: Duration = Duration::from_millis(500);
const SETTLE_TIME: Duration = Duration::from_millis(1500);
/// How far the camera sways to each side (world units), and how fast (radians per second of
/// scene time, so one full sway takes about a minute). Nearer ribbons slide further than far
/// ones as it moves, which is what makes the depth visible.
const SWAY: f32 = 0.3;
const SWAY_RATE: f32 = 0.11;
/// The most the camera sways, as a share of the band's half-width one unit in front of it. A
/// tall, narrow band shows little of the world from side to side, so the full [`SWAY`] would
/// drag the near cloths' ends inside its edges; there the sway is kept to this share instead,
/// which looks the same on screen as the full sway in a wider band.
const MAX_SWAY_SHARE: f32 = 0.24;
/// How many of the newest samples the loudness is measured over (about 43 ms at 48 kHz).
pub const LOUDNESS_SAMPLES: usize = 2048;
/// Music this quiet (RMS, in decibels below full scale) or quieter counts as level 0, and this
/// loud or louder as level 1. Most pop and rock sits between -14 and -8 dB.
const QUIET_DB: f32 = -36.0;
const LOUD_DB: f32 = -9.0;
/// How quickly the energy follows the level: the time it takes to get about two thirds of the
/// way to a new level, going up and going down. Rising fast and falling slowly makes the
/// scene glow on a loud passage at once but calm down gently.
const RISE: Duration = Duration::from_millis(150);
const FALL: Duration = Duration::from_millis(600);
/// How much faster the ribbons flow at full energy: 0.5 is half as fast again.
const MAX_SPEEDUP: f32 = 0.5;
/// How far the surface's color shifts as the ribbon turns (degrees round the color wheel,
/// in Lines' own colors only).
const SHEEN: f32 = 30.0;
/// Lines' own colors: the hue (degrees round the color wheel, 0 red, 120 green, 240 blue)
/// of each month's background, January first. Our own picks, one mood per month.
const MONTH_HUES: [f32; 12] = [
	210.0, 250.0, 170.0, 135.0, 90.0, 45.0, 190.0, 25.0, 280.0, 12.0, 330.0, 222.0,
];
/// When the sun rises and sets in Lines' own colors (see [`sun_times`]): worked out for a
/// typical latitude in the northern half of the world (degrees), with the sun highest at
/// this local clock hour (a little after 12, splitting the difference between winter time
/// and summer time).
const LATITUDE: f32 = 45.0;
const SOLAR_NOON: f32 = 12.5;
/// How far the Earth's axis is tilted (degrees), which is what makes winter days short.
const AXIS_TILT: f32 = 23.44;
/// How long the sky takes to brighten around sunrise (dawn) and to darken around sunset (dusk),
/// in hours, each half before and half after. Dusk lingers longer.
const DAWN_HOURS: f32 = 2.5;
const DUSK_HOURS: f32 = 3.5;
/// How dark Lines' own sky is at the top and bottom of the band, at night and by day.
const SKY_TOP: (f32, f32) = (0.04, 0.13);
const SKY_BOTTOM: (f32, f32) = (0.08, 0.22);
/// How strongly the line color shows at night and by day (lower is whiter): pale, almost
/// white lines on a dark night, more colorful ones by day.
const LINE_COLOR: (f32, f32) = (0.3, 0.7);
/// The hue (degrees) the sunrise and sunset glow warms towards, and how far it goes.
const TWILIGHT_HUE: f32 = 28.0;
const TWILIGHT_WARMTH: f32 = 0.65;
/// How far round the color wheel the left and right of the sky lean from the month's hue,
/// and how strongly the tint shows.
const SIDE_TURN: (f32, f32) = (35.0, -45.0);
const SIDE_TINT: f32 = 0.22;
/// How many particles there are, and how many of them just drift by instead of being
/// shed by the cloth (1 in every 3).
const PARTICLES: usize = 150;
const DRIFTERS: (usize, usize) = (1, 3);
/// How far in front of or behind the cloth a shed particle can start (world units).
const SHED: (f32, f32) = (-1.6, 1.0);
/// The nearest and farthest a particle can be (world units): from well in front of the ribbon
/// to well behind it.
const PARTICLE_NEAR: f32 = 1.2;
const PARTICLE_FAR: f32 = 9.0;
// Checked when the program is built: the nearest particles must stay in front of the point
// where things are too close to draw (see `NEAR_CLIP`).
const _: () = assert!(PARTICLE_NEAR > NEAR_CLIP);
/// Depth of field: the distance the "lens" is focused at (the middle ribbon), and how far in
/// front of and behind it a particle has to be to go fully out of focus. Focus falls off
/// faster towards the camera, as it does with a real lens. (The focus is the ribbon's middle.)
const FOCUS_DEPTH: f32 = 4.5;
const FOCUS_RANGE_NEAR: f32 = 3.0;
const FOCUS_RANGE_FAR: f32 = 8.0;
/// A fully out-of-focus particle's halo is blurred this many times wider, and drawn this much
/// fainter (0.5 is half as visible), so its light spreads into a soft blob.
const BOKEH_BLUR: f32 = 1.8;
const BOKEH_FADE: f32 = 0.5;
/// A particle's diameter at [`NEAR_DEPTH`] in a band 900 pixels high (pixels); farther ones are
/// smaller.
const PARTICLE_SIZE: f32 = 6.5;
/// The shortest and longest a particle lives before it fades out and comes back somewhere new
/// (seconds of scene time).
const PARTICLE_LIFE_MIN: f32 = 6.0;
const PARTICLE_LIFE_MAX: f32 = 14.0;
/// The wind carrying the particles sideways (share of the band's half-width per second, at
/// average pace): its usual speed, how much it gusts (a share of that; above 1 it sometimes
/// turns round and blows the other way for a moment) and how quickly the gusts come and go
/// (radians per second).
const WIND: f32 = 0.04;
const WIND_GUST: f32 = 1.2;
const WIND_RATE: f32 = 0.09;
/// Gravity and air: particles sink towards a steady falling speed (share of the half-height
/// per second) that air resistance lets them reach, and `FRICTION` (per second) is how
/// quickly the air brings them to it.
const FALL_SPEED: f32 = 0.02;
const FRICTION: f32 = 1.0;
/// Particles are thrown out at birth, mostly upwards, at up to this speed (share of the
/// half-height per second), then the air slows them.
const THROW: f32 = 0.12;
/// The furthest particles can wander off their path at random, like dust in the air (share of the
/// half-height or half-width; most stay within a third of it), and how quickly the swings that
/// make up the wandering go (radians per second; see [`wandered`]).
const WANDER: f32 = 0.06;
const WANDER_RATES: [f32; 4] = [0.23, 0.51, 1.1, 2.3];
/// The shares of its life a particle takes to appear, and to fade away at the end.
const APPEAR: f32 = 0.08;
const FADE_AWAY: f32 = 0.2;
/// How far up and down particles are spread when they are born (share of the half-height).
const PARTICLE_HEIGHT: f32 = 0.8;
/// Iridescence: a flake's color runs round the rainbow as it turns, this many times a turn,
/// and leans this far from the line color towards it, in Lines' own colors and in the others
/// (where it stays close to the palette). Most when the flake flashes, least between.
const IRIDESCENT_TURNS: f32 = 0.31;
const IRIDESCENCE: (f32, f32) = (0.6, 0.18);
/// The share of the lean a flake keeps between flashes.
const IRIDESCENT_DIM: f32 = 0.35;
/// How much brighter sudden treble makes a particle between its flashes.
const SPARKLE: f32 = 0.5;
/// How visible a particle's soft halo and its crisp core are, before fog: `(dim, flashing)`.
/// Between flashes a particle keeps the dim value, so it never disappears.
const HALO_ALPHA: (f32, f32) = (0.45, 1.0);
const CORE_ALPHA: (f32, f32) = (0.7, 1.0);
/// How much the halo swells during a flash (0.8 is 80% wider).
const GLINT_SWELL: f32 = 0.8;
/// The core's diameter as a share of the halo's, and the smallest it is drawn (pixels).
const CORE_SHARE: f32 = 0.5;
const MIN_CORE: f32 = 1.6;
/// The slowest and fastest a flake turns (radians per second of scene time). A flake flashes
/// twice per turn, so these are a flash every 2 to 6 seconds or so.
const GLINT_SPIN_MIN: f32 = 0.5;
const GLINT_SPIN_MAX: f32 = 1.5;
/// How unevenly a flake tumbles: how far it runs ahead of and behind a steady turn (radians), and
/// how quickly that comes and goes (a share of its turning speed).
const TUMBLE: f32 = 1.2;
const TUMBLE_RATE: f32 = 0.23;
/// How short a flash is: the higher, the briefer and sharper the moment a flake faces the
/// light.
const GLINT_SHARPNESS: i32 = 24;
/// The dark corner at the bottom left: how much of the sky's darkest color covers it, and the
/// direction the shade runs in (degrees; 0 is straight up, 90 to the right).
const CORNER: f32 = 0.75;
const CORNER_ANGLE: f32 = 35.0;
/// How far the brightest silk and glitter lean from the line color towards white.
const HIGHLIGHT: f32 = 0.35;
/// The band's shape (width over height) the scene is composed for.
const COMPOSED_FOR: f32 = 16.0 / 9.0;
/// Bands narrower than this (width over height) count as tall (see [`Frame`]).
const TALL: f32 = 1.3;
/// Once stopped, the scene keeps animating until the energy has faded below this.
const SETTLED_ENERGY: f32 = 0.01;

/// Which cloths are drawn. Everything else (the sky, the colors, the particles) is shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinesShape {
	/// Lines: one broad cloth.
	OneRibbon,
	/// Ribbons: three narrower ones.
	ThreeRibbons,
}

impl LinesShape {
	/// The cloths of this shape, nearest first.
	fn cloths(self) -> &'static [Cloth] {
		match self {
			LinesShape::OneRibbon => &LINES_CLOTH,
			LinesShape::ThreeRibbons => &RIBBON_CLOTHS,
		}
	}
}

/// The colors Lines is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinesColors {
	/// Lines' own colors: a sky in the color of `month` (1 to 12, see [`MONTH_HUES`]) with
	/// lines of a nearby shade, darker at night and brighter by day: `daylight` runs from 0
	/// (night) to 1 (day), see [`daylight`].
	Classic { month: u8, daylight: f32 },
	/// Theme Lines: the theme's band color behind, its accent color for the lines.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Lines: colors from the playing track's cover. `background` fills the band,
	/// `line` draws the lines, and `sheen` (a third cover color, if it has one) lights the
	/// ribbons' surfaces where they turn edge-on and the glow rising from the bottom.
	Dynamic {
		background: Hsla,
		line: Hsla,
		sheen: Option<Hsla>,
	},
}

impl LinesColors {
	/// The sky at the top and the bottom of the band (the background fades from one to the
	/// other).
	fn sky(self) -> (Hsla, Hsla) {
		match self {
			LinesColors::Classic { month, daylight } => {
				let base = month_hue(month);
				let top = between(SKY_TOP, daylight);
				let bottom = between(SKY_BOTTOM, daylight);
				(
					hsla(hue(base), 0.65, top, 1.0),
					hsla(hue(base - 10.0), 0.6, bottom, 1.0),
				)
			}
			LinesColors::Theme { band, accent } => (band, mix(band, accent.opacity(1.0), 0.08)),
			LinesColors::Dynamic {
				background, line, ..
			} => (background, mix(background, line.opacity(1.0), 0.08)),
		}
	}

	/// The tints laid over the left and right of the sky (see-through colors, so the sky shows
	/// through). In Lines' own colors the right warms at dawn and dusk, as if the sun were
	/// just off to that side.
	fn sides(self) -> (Hsla, Hsla) {
		match self {
			LinesColors::Classic { month, daylight } => {
				let base = month_hue(month);
				let left = hsla(hue(base + SIDE_TURN.0), 0.7, 0.45, SIDE_TINT);
				let right = hsla(hue(base + SIDE_TURN.1), 0.7, 0.45, SIDE_TINT);
				let sun = hsla(hue(TWILIGHT_HUE), 0.9, 0.5, 0.4);
				(left, mix(right, sun, twilight(daylight)))
			}
			LinesColors::Theme { accent, .. } => (accent.opacity(0.0), accent.opacity(0.07)),
			LinesColors::Dynamic { line, sheen, .. } => {
				(sheen.unwrap_or(line).opacity(0.08), line.opacity(0.0))
			}
		}
	}

	/// The soft glow rising from the bottom of the band over the background: warmer at dawn
	/// and dusk in Lines' own colors.
	fn glow(self) -> Hsla {
		match self {
			LinesColors::Classic { month, daylight } => {
				let glow = hsla(hue(month_hue(month) - 17.0), 0.8, 0.45, 0.45);
				let sun = hsla(hue(TWILIGHT_HUE), 0.9, 0.5, 0.45);
				mix(glow, sun, TWILIGHT_WARMTH * twilight(daylight))
			}
			LinesColors::Theme { accent, .. } => accent.opacity(0.2),
			LinesColors::Dynamic { line, sheen, .. } => sheen.unwrap_or(line).opacity(0.25),
		}
	}

	/// A particle's color, with its flake `shimmer` round the rainbow (see [`shimmer`]) and
	/// flashing by `glint` (see [`glint`]): the line color leaning towards the rainbow color,
	/// further in Lines' own colors than in the others, and most during a flash.
	fn flake(self, shimmer: f32, glint: f32) -> Hsla {
		let lean = match self {
			LinesColors::Classic { .. } => IRIDESCENCE.0,
			LinesColors::Theme { .. } | LinesColors::Dynamic { .. } => IRIDESCENCE.1,
		};
		let line = self.line();
		let rainbow = hsla(shimmer, 0.85, 0.75, line.a);
		mix(line, rainbow, lean * between((IRIDESCENT_DIM, 1.0), glint))
	}

	/// The brightest silk and glitter: the line color leaning towards white. On a light
	/// background white would vanish, so there it is the line color itself.
	pub fn highlight(self) -> Hsla {
		let line = self.line();
		if self.sky().0.l > 0.5 {
			line
		} else {
			mix(line, white(), HIGHLIGHT)
		}
	}

	/// The lines.
	pub fn line(self) -> Hsla {
		match self {
			LinesColors::Classic { .. } => self.sheet(0.5),
			LinesColors::Theme { accent, .. } => accent,
			LinesColors::Dynamic { line, .. } => line,
		}
	}

	/// The see-through surface where the ribbon is `edge_on` (0 wide open to the camera, 1
	/// side-on): the line color, with a sheen in Lines' own colors, and in Dynamic Lines
	/// turning into the cover's sheen color as the ribbon turns edge-on.
	pub fn sheet(self, edge_on: f32) -> Hsla {
		match self {
			LinesColors::Classic { month, daylight } => {
				let shift = SHEEN * (edge_on - 0.5);
				let color = between(LINE_COLOR, daylight);
				hsla(hue(month_hue(month) - 27.0 + shift), color, 0.88, 1.0)
			}
			LinesColors::Theme { accent, .. } => accent,
			LinesColors::Dynamic { line, sheen, .. } => match sheen {
				Some(sheen) => mix(line, sheen, edge_on),
				None => line,
			},
		}
	}
}

/// The background hue for `month` (1 to 12; anything else counts as the nearest month).
fn month_hue(month: u8) -> f32 {
	let index = usize::from(month.clamp(1, 12)) - 1;
	MONTH_HUES[index]
}

/// How light it is at `hour` (local time, 0 up to 24) on `day` of the year (0 on 1 January)
/// in Lines' own colors: 0 at night, rising through dawn to 1 by day, and falling through
/// dusk back to 0. Dawn and dusk are centred on sunrise and sunset (see [`sun_times`]), so
/// winter evenings get dark early and summer ones late.
pub fn daylight(hour: f32, day: f32) -> f32 {
	let (sunrise, sunset) = sun_times(day);
	let dawn = smoothstep(sunrise - DAWN_HOURS / 2.0, sunrise + DAWN_HOURS / 2.0, hour);
	let dusk = smoothstep(sunset - DUSK_HOURS / 2.0, sunset + DUSK_HOURS / 2.0, hour);
	dawn * (1.0 - dusk)
}

/// Sunrise and sunset (local clock hours) on `day` of the year at [`LATITUDE`]. The sun's
/// height over the year follows the tilt of the Earth's axis (its *declination*, furthest north
/// around 21 June, day 172); from that, the usual sunrise formula gives how long the sun is up,
/// shared evenly either side of [`SOLAR_NOON`].
fn sun_times(day: f32) -> (f32, f32) {
	let declination = AXIS_TILT.to_radians() * (TAU * (day - 81.0) / 365.25).sin();
	let latitude = LATITUDE.to_radians();
	let cos_half = (-latitude.tan() * declination.tan()).clamp(-1.0, 1.0);
	let half_day = cos_half.acos() / TAU * 24.0;
	(SOLAR_NOON - half_day, SOLAR_NOON + half_day)
}

/// How much like sunrise or sunset it is at `daylight` (see [`daylight`]): 0 at night and by
/// day, 1 halfway through dawn or dusk.
fn twilight(daylight: f32) -> f32 {
	1.0 - (2.0 * daylight.clamp(0.0, 1.0) - 1.0).abs()
}

/// `degrees` round the color wheel as GPUI's hue, from 0 to 1.
fn hue(degrees: f32) -> f32 {
	degrees.rem_euclid(360.0) / 360.0
}

/// This month, 1 (January) to 12 (December), by the calendar in UTC (so it may turn over a few
/// hours early or late). Without a working clock, January.
pub fn current_month() -> u8 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(1, |since| month_of(since.as_secs()))
}

/// The calendar month (1 to 12) of a moment `seconds` after 1 January 1970 (UTC). Counts whole
/// days, then turns days into a date with the usual "days from civil" arithmetic (years made
/// to start in March, so the leap day falls at the end).
fn month_of(seconds: u64) -> u8 {
	let days = seconds / 86_400;
	// Days since 1 March of year 0, and where that falls in its 400-year cycle.
	let z = days + 719_468;
	let day_of_era = z % 146_097;
	let year_of_era =
		(day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
	let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
	// Months counted from March (0) to February (11).
	let from_march = (5 * day_of_year + 2) / 153;
	let month = if from_march < 10 {
		from_march + 3
	} else {
		from_march - 9
	};
	month as u8
}

/// Where the scene is in its movement.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LinesScene {
	/// Scene time in seconds, which drives the waves and the camera's sway. It only runs while
	/// the ribbons move, so pausing and resuming carries on from the same picture.
	time: f32,
	/// How fast scene time runs, from 0 (still) to 1 (full speed).
	speed: f32,
	/// How loud the music has been lately, smoothed, from 0 to 1 (see the module notes).
	energy: f32,
	/// The strings that carry the music along the cloths.
	strings: Strings,
}

impl LinesScene {
	/// Move the scene on by `elapsed` real time, with the music at `level` (0 to 1, see
	/// [`level`]) and each frequency band at `band_db` (decibels, bass first). Playing eases up to full speed and follows the level; stopping eases down to
	/// a halt and lets the energy fade; pausing freezes everything at once. Returns whether the
	/// scene is still moving (so whether another frame is needed).
	pub fn advance(
		&mut self,
		elapsed: Duration,
		transport: Transport,
		level: f32,
		band_db: &[f32],
	) -> bool {
		match transport {
			Transport::Paused => return false,
			Transport::Playing => {
				self.speed = eased(self.speed, elapsed, START_TIME, true);
				self.energy = followed(self.energy, level, elapsed);
				self.strings.listen(band_db, elapsed);
			}
			Transport::Stopped => {
				self.speed = eased(self.speed, elapsed, SETTLE_TIME, false);
				self.energy = followed(self.energy, 0.0, elapsed);
				self.strings.listen(&[], elapsed);
			}
		}
		let speedup = 1.0 + MAX_SPEEDUP * self.energy;
		self.time += elapsed.as_secs_f32() * self.speed * speedup;
		// The strings swing in real time: a beat's wave runs as fast in quiet music as in loud.
		self.strings.swing(elapsed.as_secs_f32());
		transport == Transport::Playing
			|| self.speed > 0.0
			|| self.energy > SETTLED_ENERGY
			|| !self.strings.still()
	}
}

/// How loud `samples` are: their RMS (root mean square), the square root of the average of
/// each sample squared. 0 is silence; a full-scale sine wave is about 0.707.
pub fn loudness(samples: &[f32]) -> f32 {
	if samples.is_empty() {
		return 0.0;
	}
	let sum: f32 = samples.iter().map(|s| s * s).sum();
	(sum / samples.len() as f32).sqrt()
}

/// Turn an RMS `loudness` into a level from 0 (at [`QUIET_DB`] or quieter) to 1 (at
/// [`LOUD_DB`] or louder). Decibels follow how loud things *sound*, so the level rises evenly
/// as the music gets louder to the ear.
pub fn level(loudness: f32) -> f32 {
	if loudness <= 0.0 {
		return 0.0;
	}
	let db = 20.0 * loudness.log10();
	((db - QUIET_DB) / (LOUD_DB - QUIET_DB)).clamp(0.0, 1.0)
}

/// `energy` moved towards `target` by `elapsed`: quickly when rising (see [`RISE`]), slowly
/// when falling (see [`FALL`]). Each step closes the same share of the remaining gap however
/// the frames are timed, so it behaves the same at 60 and 144 frames per second.
pub fn followed(energy: f32, target: f32, elapsed: Duration) -> f32 {
	let time = if target > energy { RISE } else { FALL };
	let share = 1.0 - (-elapsed.as_secs_f32() / time.as_secs_f32()).exp();
	energy + (target - energy) * share
}

/// `speed` moved one step towards 1 (`up`) or 0 (`!up`), at a rate that covers the whole way
/// in `full`.
pub fn eased(speed: f32, elapsed: Duration, full: Duration, up: bool) -> f32 {
	let step = elapsed.as_secs_f32() / full.as_secs_f32();
	if up {
		(speed + step).min(1.0)
	} else {
		(speed - step).max(0.0)
	}
}

/// The camera: where it is and how it turns 3D points into screen positions.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Camera {
	/// How far the camera has swayed to the side (world units).
	x: f32,
	/// The camera's height (world units). The camera looks straight ahead, along the depth axis.
	height: f32,
	/// How strongly points are enlarged: a point one unit away and one unit up is drawn this
	/// many pixels above the middle of the band.
	focal: f32,
	/// The middle of the band on screen (pixels).
	centre_x: f32,
	centre_y: f32,
}

impl Camera {
	/// A camera for a band of the given size and position, showing [`TAN_HALF_VIEW`] up and
	/// down from its middle.
	fn for_band(left: f32, top: f32, width: f32, height: f32) -> Self {
		Camera {
			x: 0.0,
			height: 0.0,
			focal: height / 2.0 / TAN_HALF_VIEW,
			centre_x: left + width / 2.0,
			centre_y: top + height / 2.0,
		}
	}
}

/// Where the 3D point `(x, y, depth)` appears on screen, in pixels, or `None` if it is behind
/// (or too close to) the camera. Height goes up, screen y goes down, hence the minus sign.
fn project(camera: Camera, x: f32, y: f32, depth: f32) -> Option<(f32, f32)> {
	if depth < NEAR_CLIP {
		return None;
	}
	let screen_x = camera.centre_x + camera.focal * (x - camera.x) / depth;
	let screen_y = camera.centre_y - camera.focal * (y - camera.height) / depth;
	Some((screen_x, screen_y))
}

/// How visible a strand at `depth` is: clearest up close, fading into the fog further back.
fn fog_alpha(depth: f32) -> f32 {
	let far = ((depth - NEAR_DEPTH) / (FAR_DEPTH - NEAR_DEPTH)).clamp(0.0, 1.0);
	NEAR_ALPHA + (FAR_ALPHA - NEAR_ALPHA) * far
}

/// How the scene is fitted to the shape of the band. All are 1 (or the band's own size) at the
/// shape it is composed for ([`COMPOSED_FOR`]).
#[derive(Debug, Clone, Copy)]
pub struct Frame {
	/// How many more waves a wide band shows, so they aren't stretched flat.
	pub waves: f32,
	/// How large the cloth is: smaller in a tall band, where it would fill the width; larger in a
	/// flat strip, where it would be a thin line.
	pub size: f32,
	/// How much more steeply it climbs in a tall band, to use the height.
	pub rise: f32,
	/// The size glows are measured in (pixels).
	pub glow: f32,
	/// How large small things are, compared with a band 900 pixels high.
	pub pixels: f32,
}

impl Frame {
	fn for_band(width: f32, height: f32) -> Self {
		let aspect = width / height;
		let wide = (aspect / COMPOSED_FOR).max(1.0);
		let size = if aspect < TALL {
			(aspect / TALL).max(0.55)
		} else {
			wide.min(3.0).powf(0.45)
		};
		Frame {
			waves: wide.min(4.0).powf(0.6),
			size,
			rise: (TALL / aspect).clamp(1.0, 1.9),
			glow: height * size,
			pixels: height * size.min(1.0) / 900.0,
		}
	}
}

/// What every part of the picture needs to place itself: the camera, the size of the band, and
/// the moment being drawn.
#[derive(Debug, Clone, Copy)]
pub struct View {
	camera: Camera,
	/// Half the band's width and height in world units, one unit away from the camera.
	pub half_width: f32,
	pub half_height: f32,
	/// Scene time in seconds, and how loud the music is (0 to 1).
	pub time: f32,
	pub energy: f32,
	pub frame: Frame,
}

impl View {
	/// The view of `scene` in a band of the given size and position, with the camera swayed to
	/// where it is at the scene's time.
	pub fn for_band(left: f32, top: f32, width: f32, height: f32, scene: &LinesScene) -> Self {
		let camera = Camera::for_band(left, top, width, height);
		let half_width = width / 2.0 / camera.focal;
		let sway = SWAY.min(MAX_SWAY_SHARE * half_width);
		View {
			camera: Camera {
				x: sway * (SWAY_RATE * scene.time).sin(),
				..camera
			},
			half_width,
			half_height: TAN_HALF_VIEW,
			time: scene.time,
			energy: scene.energy,
			frame: Frame::for_band(width, height),
		}
	}

	/// Where a point in the 3D world appears on screen (pixels). For the cloths, which never come
	/// near enough to the camera to be behind it.
	pub fn on_screen(&self, [x, y, depth]: [f32; 3]) -> (f32, f32) {
		let ahead = depth.max(NEAR_CLIP);
		project(self.camera, x, y, ahead).unwrap_or((self.camera.centre_x, self.camera.centre_y))
	}

	/// The direction from a point in the 3D world to the camera, one unit long.
	pub fn towards_camera(&self, [x, y, depth]: [f32; 3]) -> [f32; 3] {
		unit_long([self.camera.x - x, self.camera.height - y, -depth])
	}

	/// The left edge and the width of the band (pixels).
	pub fn across(&self) -> (f32, f32) {
		let half = self.half_width * self.camera.focal;
		(self.camera.centre_x - half, 2.0 * half)
	}

	/// Whether something reaching from `from` to `to` across the screen can be seen.
	pub fn shows(&self, from: f32, to: f32) -> bool {
		let (left, width) = self.across();
		to >= left - 2.0 && from <= left + width + 2.0
	}
}

/// One particle, worked out for this frame: where it is on screen, how big and how visible.
#[derive(Debug, Clone, Copy)]
struct Speck {
	depth: f32,
	x: f32,
	y: f32,
	diameter: f32,
	/// How visible it is for its depth and the point in its life (0 to 1).
	alpha: f32,
	/// How directly its flake faces the light right now (0 to 1, see [`glint`]).
	glint: f32,
	/// Where its flake's color is round the rainbow right now (0 to 1, see [`shimmer`]).
	shimmer: f32,
	/// How out of focus it is (0 sharp to 1 fully soft, see [`defocus`]).
	defocus: f32,
}

/// Paint `scene` into `bounds` in `colors`: the background, then the cloths of `shape`, farthest
/// first, then the particles. Without `glitter` there are no particles.
///
/// The particles are painted in a layer (`paint_layer`) covering the whole band. GPUI decides
/// itself what to send to the GPU together, and without the layer it mixes them in between the
/// paths. The paths themselves must stay out of layers: GPUI takes shapes in one layer not to
/// overlap, and would blend see-through ones twice.
pub fn paint_lines(
	bounds: Bounds<Pixels>,
	scene: &LinesScene,
	shape: LinesShape,
	colors: LinesColors,
	glitter: bool,
	window: &mut Window,
) {
	// An angle of 0 runs a gradient upwards (the first color at the bottom) and 90 to the
	// right (the first color at the left). Four colors in all: the sky's top and bottom, then
	// a tint at each side over it.
	let (top, bottom) = colors.sky();
	window.paint_quad(fill(
		bounds,
		linear_gradient(
			0.0,
			linear_color_stop(bottom, 0.0),
			linear_color_stop(top, 1.0),
		),
	));
	let (left, right) = colors.sides();
	window.paint_quad(fill(
		bounds,
		linear_gradient(
			90.0,
			linear_color_stop(left, 0.0),
			linear_color_stop(right, 1.0),
		),
	));
	let glow = colors.glow();
	window.paint_quad(fill(
		bounds,
		linear_gradient(
			0.0,
			linear_color_stop(glow, 0.0),
			linear_color_stop(glow.opacity(0.0), 1.0),
		),
	));
	window.paint_quad(fill(
		bounds,
		linear_gradient(
			CORNER_ANGLE,
			linear_color_stop(top.opacity(CORNER), 0.0),
			linear_color_stop(top.opacity(0.0), 1.0),
		),
	));
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let left = f32::from(bounds.origin.x);
	let view = View::for_band(left, f32::from(bounds.origin.y), width, height, scene);
	// The cloths reach outside the band (their ends are off-screen), so clip them to it.
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		for cloth in shape.cloths().iter().rev() {
			paint_cloth(cloth, &scene.strings, &view, colors, window);
		}
		if !glitter {
			return;
		}
		let sparkle = SPARKLE * scene.strings.sparkle() * scene.energy;
		let mut specks: Vec<Speck> = (0..PARTICLES)
			.filter_map(|i| speck(i, shape.cloths(), &view))
			.collect();
		specks.sort_by(|a, b| b.depth.total_cmp(&a.depth));
		window.paint_layer(|window| {
			for speck in specks {
				paint_speck(speck, sparkle, colors, window);
			}
		});
	});
}

/// Particle `i` for this frame, or `None` if it is behind the camera. Each particle gets its
/// own random place, depth and pace from its number (see [`unit()`]), drifts on the wind
/// (leaving one side, it comes back in on the other), sinks slowly and glints (see
/// [`particle_place`] and [`glint`]). It moves with scene time, so it freezes on pause like the
/// ribbon.
fn speck(i: usize, cloths: &[Cloth], view: &View) -> Option<Speck> {
	let time = view.time;
	let (along, height, depth, brightness) = particle_place(i, time, cloths, view);
	let x = along * view.half_width * depth;
	let y = height * view.half_height * depth;
	let (sx, sy) = project(view.camera, x, y, depth)?;
	let size = view.frame.pixels.clamp(0.5, 2.0);
	Some(Speck {
		depth,
		x: sx,
		y: sy,
		diameter: PARTICLE_SIZE * size * NEAR_DEPTH / depth,
		alpha: fog_alpha(depth) * brightness,
		glint: glint(i, time),
		shimmer: shimmer(i, time),
		defocus: defocus(depth),
	})
}

/// How out of focus something at `depth` is, from 0 (at [`FOCUS_DEPTH`], sharp) to 1 (fully
/// soft): further from the focus is blurrier, more quickly on the camera's side.
fn defocus(depth: f32) -> f32 {
	let off = if depth < FOCUS_DEPTH {
		(FOCUS_DEPTH - depth) / FOCUS_RANGE_NEAR
	} else {
		(depth - FOCUS_DEPTH) / FOCUS_RANGE_FAR
	};
	off.min(1.0)
}

/// How much a particle at `depth` moves on screen for a step in the 3D world, compared with one
/// at [`NEAR_DEPTH`]: perspective makes far things move less.
fn nearness(depth: f32) -> f32 {
	NEAR_DEPTH / depth
}

/// How long particle `i` lives each time it appears (seconds of scene time). Fixed per
/// particle, so their births and deaths are spread out rather than all at once.
fn particle_life(i: usize) -> f32 {
	let random = unit(0x8000_0000 ^ i as u32);
	PARTICLE_LIFE_MIN + random * (PARTICLE_LIFE_MAX - PARTICLE_LIFE_MIN)
}

/// How visible a particle is at `phase` of its life (0 born, 1 gone): it appears quickly, shines
/// for most of its life, and fades away.
fn life_envelope(phase: f32) -> f32 {
	smoothstep(0.0, APPEAR, phase) * (1.0 - smoothstep(1.0 - FADE_AWAY, 1.0, phase))
}

/// Where particle `i` is at scene `time`: how far along (-[`SPAN`] to [`SPAN`]), how high (a
/// share of the half-height at its depth), how deep, and how bright it is (0 to 1). Each life
/// rolls a new place, depth and pace, so a particle that fades out comes back somewhere new.
/// Most start on one of the `cloths` where it was at that moment; the rest anywhere.
fn particle_place(i: usize, time: f32, cloths: &[Cloth], view: &View) -> (f32, f32, f32, f32) {
	let life = particle_life(i);
	// Each particle starts part-way through a life, so they don't all appear together.
	let lived = time + life * unit(0x4000_0000 ^ i as u32);
	let cycle = (lived / life).floor();
	let phase = lived / life - cycle;
	// A different set of random numbers for every particle and every life.
	let first_seed = (cycle as u32)
		.wrapping_mul(PARTICLES as u32)
		.wrapping_add(i as u32)
		.wrapping_mul(16);
	let random = |k: u32| unit(first_seed.wrapping_add(k));
	let age = phase * life;
	let born = time - age;
	let drifts = i % DRIFTERS.1 < DRIFTERS.0;
	let (start, from_height, depth) = if drifts {
		(
			SPAN * (2.0 * random(1) - 1.0),
			PARTICLE_HEIGHT * (2.0 * random(3) - 1.0),
			PARTICLE_NEAR + random(0) * (PARTICLE_FAR - PARTICLE_NEAR),
		)
	} else {
		let then = View {
			time: born,
			..*view
		};
		let [x, y, z] = cloths[i % cloths.len()].place(random(1), random(3), 0.0, &then);
		(
			x / (z * view.half_width),
			y / (z * view.half_height),
			(z + between(SHED, random(0))).clamp(PARTICLE_NEAR, PARTICLE_FAR),
		)
	};
	let pace = 0.5 + random(2);
	// Thrown out in a cone around straight up: sideways a little, upwards always.
	let throw_up = THROW * (0.5 + 0.5 * random(4));
	let throw_side = THROW * 0.5 * (2.0 * random(5) - 1.0);
	// Every movement is a distance in the 3D world, so near particles move further on screen
	// than far ones (parallax).
	let near = nearness(depth);
	// Four random numbers each, from `seed` on.
	let wander = |seed: u32| wandered(age, |swing| random(seed + swing));
	let along = start
		+ near * pace * carried(born, time)
		+ near * throw_side * coasted(age)
		+ near * wander(6);
	// Born low enough that the throw can't lift it out of the top, and high enough that it
	// can't sink out of the bottom before it dies.
	let rise = near * (throw_up / FRICTION + WANDER);
	let drop = near * (FALL_SPEED * life + WANDER);
	let lowest = -PARTICLE_HEIGHT + drop;
	let highest = PARTICLE_HEIGHT - rise;
	let birth_height = from_height.clamp(lowest, highest.max(lowest));
	let height =
		birth_height + near * throw_up * coasted(age) + near * fallen(age) + near * wander(10);
	(wrapped(along, SPAN), height, depth, life_envelope(phase))
}

/// How far the air itself has moved sideways from scene time `born` to `now` (share of the
/// half-width): the wind's speed is [`WIND`] times `1 + WIND_GUST * sin(WIND_RATE * t)`, added up
/// over the time in between. Every particle feels the same gusts at the same moment, so they move
/// together like things in a breeze.
fn blown(born: f32, now: f32) -> f32 {
	let steady = now - born;
	let gusts = ((WIND_RATE * born).cos() - (WIND_RATE * now).cos()) / WIND_RATE;
	WIND * (steady + WIND_GUST * gusts)
}

/// How far the wind has carried a particle born at scene time `born` by `now`, at average pace.
/// The air doesn't move it straight away: it drags it along, harder the more their speeds differ
/// (`FRICTION`), so the particle picks up speed over its first second or so and stays a little
/// behind every gust. That lag is its own speed divided by `FRICTION`, and its speed is what
/// `FRICTION` makes of the wind it has felt so far.
fn carried(born: f32, now: f32) -> f32 {
	let fading = (-FRICTION * (now - born)).exp();
	let gust = |time: f32| {
		let turn = WIND_RATE * time;
		FRICTION * (FRICTION * turn.sin() - WIND_RATE * turn.cos())
			/ (FRICTION * FRICTION + WIND_RATE * WIND_RATE)
	};
	let speed = WIND * ((1.0 - fading) + WIND_GUST * (gust(now) - fading * gust(born)));
	blown(born, now) - speed / FRICTION
}

/// How far a particle has wandered off its path after `age` seconds (at most [`WANDER`] either
/// way), from four random numbers. Air bumps dust about at random, so it strays further the longer
/// it has been going, in long slow swings with small quick ones on top. Adding up a few swings,
/// each smaller the faster it is, comes close to that, and always starts from nothing.
fn wandered(age: f32, random: impl Fn(u32) -> f32) -> f32 {
	let (mut total, mut furthest) = (0.0, 0.0);
	for (i, rate) in (0..).zip(WANDER_RATES) {
		let turn = TAU * random(i);
		// The air's drag smooths out the quickest bumps.
		let width = 1.0 / (rate * (1.0 + (rate / FRICTION).powi(2)).sqrt());
		total += width * ((rate * age + turn).sin() - turn.sin());
		furthest += 2.0 * width;
	}
	WANDER * total / furthest
}

/// How far something thrown at one unit per second has travelled after `age` seconds, as the
/// air slows it: it starts at full speed and coasts to a stop at `1 / FRICTION`.
fn coasted(age: f32) -> f32 {
	(1.0 - (-FRICTION * age).exp()) / FRICTION
}

/// How far a particle has sunk after `age` seconds (share of the half-height, so below 0),
/// starting still: gravity speeds it up until the air holds it at [`FALL_SPEED`].
fn fallen(age: f32) -> f32 {
	-FALL_SPEED * (age - coasted(age))
}

/// How directly particle `i`'s flake of glitter faces the light at scene `time`, from 0 (edge
/// on, dim) to 1 (face on, flashing). Each flake tumbles at its own pace (see
/// [`flake_angle`]). Facing is the cosine of its angle, raised to [`GLINT_SHARPNESS`] so it stays
/// near 0 for most of the turn and spikes briefly to 1: the moment glitter catches the light.
fn glint(i: usize, time: f32) -> f32 {
	flake_angle(i, time).cos().abs().powi(GLINT_SHARPNESS)
}

/// Where particle `i`'s flake's color is round the rainbow at scene `time` (0 to 1, as GPUI's
/// hue): like a soap bubble or a beetle's shell, the color changes as the flake turns. It
/// goes round [`IRIDESCENT_TURNS`] times a turn, starting from its own place, so flakes
/// flash in different colors, and the same flake in a new color each time.
fn shimmer(i: usize, time: f32) -> f32 {
	let turns = flake_angle(i, time) / TAU * IRIDESCENT_TURNS;
	(turns + unit(0x0300_0000 ^ i as u32)).rem_euclid(1.0)
}

/// The angle particle `i`'s flake has turned to at scene `time` (radians): each turns at its own
/// speed from its own starting angle, now a little faster and now slower. A real flake tumbles
/// about an axis that itself wanders, so its flashes don't come like a lighthouse's.
fn flake_angle(i: usize, time: f32) -> f32 {
	let spin = GLINT_SPIN_MIN + unit(0x2000_0000 ^ i as u32) * (GLINT_SPIN_MAX - GLINT_SPIN_MIN);
	let start = TAU * unit(0x1000_0000 ^ i as u32);
	let tumble = TUMBLE * (TUMBLE_RATE * spin * time + 2.0 * start).sin();
	spin * time + start + tumble
}

/// The value `share` (0 to 1) of the way from `range.0` to `range.1`.
fn between(range: (f32, f32), share: f32) -> f32 {
	range.0 + (range.1 - range.0) * share
}

/// `value` brought back into `-limit..limit` by whole turns of `2 * limit`, so something
/// drifting off the right edge comes back in on the left.
fn wrapped(value: f32, limit: f32) -> f32 {
	(value + limit).rem_euclid(2.0 * limit) - limit
}

/// A fixed "random" number from 0 to just under 1 for `seed`: the same seed always gives the
/// same number. (A small integer hash: it mixes the seed's bits so that neighbouring seeds
/// give unrelated numbers.)
pub fn unit(seed: u32) -> f32 {
	let mut x = seed.wrapping_add(1).wrapping_mul(0x9E37_79B9);
	x ^= x >> 16;
	x = x.wrapping_mul(0x85EB_CA6B);
	x ^= x >> 13;
	x = x.wrapping_mul(0xC2B2_AE35);
	x ^= x >> 16;
	// The top 24 bits fit an `f32` exactly.
	(x >> 8) as f32 / (1u32 << 24) as f32
}

/// Paint one particle as a soft, glowing dot (a blurred GPU shadow), brighter by `sparkle`.
fn paint_speck(speck: Speck, sparkle: f32, colors: LinesColors, window: &mut Window) {
	let lit = (speck.glint + sparkle).min(1.0);
	let line = mix(
		colors.flake(speck.shimmer, speck.glint),
		colors.highlight(),
		0.5 * lit,
	);
	// The soft halo, swelling as the flake flashes, and spreading into a fainter blob the more
	// out of focus it is.
	let halo = speck.diameter * (1.0 + GLINT_SWELL * speck.glint);
	let blur = halo * (1.0 + BOKEH_BLUR * speck.defocus);
	let halo_alpha = between(HALO_ALPHA, lit) * (1.0 - BOKEH_FADE * speck.defocus);
	let shadow = BoxShadow {
		color: line.opacity(speck.alpha * halo_alpha),
		offset: point(px(0.0), px(0.0)),
		blur_radius: px(blur),
		spread_radius: px(0.0),
		inset: false,
	};
	window.paint_drop_shadows(
		circle(speck.x, speck.y, halo),
		Corners::all(px(halo / 2.0)),
		&[shadow],
	);
	// The crisp core, so it reads as a point of light rather than a smudge. Out of focus there
	// is no sharp point, so the core fades away as the particle goes soft.
	let core = (speck.diameter * CORE_SHARE).max(MIN_CORE);
	let core_alpha = between(CORE_ALPHA, lit) * (1.0 - speck.defocus);
	if core_alpha <= 0.0 {
		return;
	}
	let color = line.opacity(speck.alpha * core_alpha);
	window.paint_quad(fill(circle(speck.x, speck.y, core), color).corner_radii(px(core / 2.0)));
}

/// The square around a circle `diameter` pixels wide centred on `(x, y)`.
fn circle(x: f32, y: f32, diameter: f32) -> Bounds<Pixels> {
	let radius = diameter / 2.0;
	Bounds::new(
		point(px(x - radius), px(y - radius)),
		size(px(diameter), px(diameter)),
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::silk::SILK_BANDS;
	use std::f32::consts::PI;

	fn camera() -> Camera {
		Camera::for_band(0.0, 0.0, 800.0, 120.0)
	}

	/// Particle `i` at `time`, on Lines' cloth in a wide band.
	fn place(i: usize, time: f32) -> (f32, f32, f32, f32) {
		let view = View::for_band(0.0, 0.0, 1600.0, 900.0, &LinesScene::default());
		particle_place(i, time, LinesShape::OneRibbon.cloths(), &view)
	}

	#[test]
	fn a_point_straight_ahead_lands_in_the_middle_of_the_band() {
		let (x, y) = project(camera(), 0.0, 0.0, 5.0).unwrap();
		assert!((x - 400.0).abs() < 1e-3);
		assert!((y - 60.0).abs() < 1e-3);
	}

	#[test]
	fn a_point_behind_the_camera_is_not_drawn() {
		assert_eq!(project(camera(), 0.0, 0.0, -1.0), None);
		assert_eq!(project(camera(), 0.0, 0.0, NEAR_CLIP / 2.0), None);
	}

	#[test]
	fn a_point_at_the_top_of_the_view_lands_on_the_top_edge() {
		let depth = 4.0;
		let (_, y) = project(camera(), 0.0, TAN_HALF_VIEW * depth, depth).unwrap();
		assert!(y.abs() < 1e-3, "y = {y}");
	}

	#[test]
	fn farther_points_are_drawn_closer_to_the_middle() {
		let (near, _) = project(camera(), 1.0, 0.0, 2.0).unwrap();
		let (far, _) = project(camera(), 1.0, 0.0, 8.0).unwrap();
		assert!(near > far && far > 400.0);
	}

	#[test]
	fn wide_bands_keep_the_full_sway_and_narrow_ones_sway_less() {
		// A quarter of the way through a sway the camera is furthest to one side.
		let scene = LinesScene {
			time: TAU / SWAY_RATE / 4.0,
			..LinesScene::default()
		};
		let wide = View::for_band(0.0, 0.0, 2000.0, 300.0, &scene);
		let narrow = View::for_band(0.0, 0.0, 300.0, 600.0, &scene);
		assert!((wide.camera.x - SWAY).abs() < 1e-4);
		assert!(narrow.camera.x < SWAY / 2.0);
		assert!(narrow.camera.x / narrow.half_width <= MAX_SWAY_SHARE + 1e-4);
	}

	#[test]
	fn playing_moves_the_scene_on() {
		let mut scene = LinesScene::default();
		assert!(scene.advance(Duration::from_millis(100), Transport::Playing, 0.0, &[]));
		let first = scene.time;
		assert!(first > 0.0);
		scene.advance(Duration::from_millis(100), Transport::Playing, 0.0, &[]);
		assert!(scene.time > first);
	}

	#[test]
	fn playing_eases_up_to_full_speed() {
		let mut scene = LinesScene::default();
		scene.advance(START_TIME / 2, Transport::Playing, 0.0, &[]);
		assert!(scene.speed > 0.0 && scene.speed < 1.0);
		scene.advance(START_TIME, Transport::Playing, 0.0, &[]);
		assert_eq!(scene.speed, 1.0);
	}

	#[test]
	fn pausing_freezes_the_scene_and_stops_animating() {
		let mut scene = LinesScene::default();
		scene.advance(Duration::from_secs(1), Transport::Playing, 0.0, &[]);
		let before = scene;
		assert!(!scene.advance(Duration::from_secs(1), Transport::Paused, 0.0, &[]));
		assert_eq!(scene, before);
	}

	#[test]
	fn stopping_drifts_to_a_halt_then_stops_animating() {
		let mut scene = LinesScene::default();
		scene.advance(Duration::from_secs(1), Transport::Playing, 0.0, &[]);
		let before = scene.time;
		// Halfway through settling: still drifting.
		assert!(scene.advance(SETTLE_TIME / 2, Transport::Stopped, 0.0, &[]));
		assert!(scene.time > before);
		// Fully settled: no more frames needed, and time stands still.
		assert!(!scene.advance(SETTLE_TIME, Transport::Stopped, 0.0, &[]));
		let settled = scene.time;
		assert!(!scene.advance(Duration::from_secs(1), Transport::Stopped, 0.0, &[]));
		assert_eq!(scene.time, settled);
	}

	#[test]
	fn silence_has_no_loudness() {
		assert_eq!(loudness(&[0.0; 512]), 0.0);
		assert_eq!(loudness(&[]), 0.0);
		assert_eq!(level(0.0), 0.0);
	}

	#[test]
	fn a_full_scale_sine_has_the_textbook_loudness() {
		let sine: Vec<f32> = (0..4800)
			.map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin())
			.collect();
		assert!((loudness(&sine) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
	}

	#[test]
	fn level_runs_from_quiet_to_loud() {
		let from_db = |db: f32| 10f32.powf(db / 20.0);
		assert_eq!(level(from_db(QUIET_DB - 10.0)), 0.0);
		assert!(level(from_db(QUIET_DB)) < 0.001);
		assert!((level(from_db(LOUD_DB)) - 1.0).abs() < 0.001);
		assert_eq!(level(1.0), 1.0);
		let middle = level(from_db((QUIET_DB + LOUD_DB) / 2.0));
		assert!((middle - 0.5).abs() < 0.001);
	}

	#[test]
	fn energy_rises_faster_than_it_falls() {
		let step = Duration::from_millis(100);
		let rise = followed(0.0, 1.0, step);
		let fall = 1.0 - followed(1.0, 0.0, step);
		assert!(rise > fall && fall > 0.0);
	}

	#[test]
	fn energy_follows_the_same_way_at_any_frame_rate() {
		let one_step = followed(0.0, 1.0, Duration::from_millis(48));
		let mut three_steps = 0.0;
		for _ in 0..3 {
			three_steps = followed(three_steps, 1.0, Duration::from_millis(16));
		}
		assert!((one_step - three_steps).abs() < 1e-5);
	}

	#[test]
	fn loud_music_brightens_the_scene_and_speeds_it_up() {
		let mut quiet = LinesScene::default();
		let mut loud = LinesScene::default();
		for _ in 0..60 {
			quiet.advance(Duration::from_millis(16), Transport::Playing, 0.0, &[]);
			loud.advance(Duration::from_millis(16), Transport::Playing, 1.0, &[]);
		}
		assert!(loud.energy > quiet.energy);
		assert!(loud.time > quiet.time);
	}

	#[test]
	fn after_a_stop_the_energy_fades_before_animation_ends() {
		let mut scene = LinesScene::default();
		scene.advance(Duration::from_secs(2), Transport::Playing, 1.0, &[]);
		let mut frames = 0;
		while scene.advance(Duration::from_millis(16), Transport::Stopped, 0.0, &[]) {
			frames += 1;
			assert!(frames < 1000, "never settled");
		}
		assert!(scene.energy <= SETTLED_ENERGY);
	}

	#[test]
	fn the_sway_slides_near_things_further_than_far_ones() {
		let swayed = Camera {
			x: SWAY,
			..camera()
		};
		let shift = |depth: f32| {
			let (still, _) = project(camera(), 0.0, 0.0, depth).unwrap();
			let (moved, _) = project(swayed, 0.0, 0.0, depth).unwrap();
			(still - moved).abs()
		};
		assert!(shift(3.0) > shift(6.5));
	}

	#[test]
	fn random_numbers_are_fixed_and_between_zero_and_one() {
		for seed in 0..10_000 {
			let n = unit(seed);
			assert!((0.0..1.0).contains(&n), "unit({seed}) = {n}");
			assert_eq!(n, unit(seed));
		}
		// Neighbouring seeds give unrelated numbers.
		assert!((unit(1) - unit(2)).abs() > 0.01);
	}

	#[test]
	fn drifting_off_one_side_comes_back_on_the_other() {
		assert!((wrapped(0.5, 1.0) - 0.5).abs() < 1e-6);
		assert!((wrapped(1.25, 1.0) - -0.75).abs() < 1e-6);
		assert!((wrapped(-1.25, 1.0) - 0.75).abs() < 1e-6);
	}

	#[test]
	fn particles_stay_inside_the_scene() {
		for i in 0..PARTICLES {
			for time in [0.0, 3.7, 120.0, 10_000.0] {
				let (along, height, depth, brightness) = place(i, time);
				assert!(along.abs() <= SPAN);
				assert!(height.abs() <= 1.0);
				assert!((PARTICLE_NEAR..=PARTICLE_FAR).contains(&depth));
				assert!((0.0..=1.0).contains(&brightness));
			}
		}
	}

	#[test]
	fn glitter_is_mostly_dim_with_brief_flashes() {
		for i in 0..PARTICLES {
			let samples: Vec<f32> = (0..2000).map(|step| glint(i, step as f32 * 0.01)).collect();
			assert!(samples.iter().all(|g| (0.0..=1.0).contains(g)));
			// Over 20 seconds every flake flashes at least once...
			assert!(
				samples.iter().any(|&g| g > 0.95),
				"particle {i} never flashed"
			);
			// ...but spends most of its time dim.
			let bright = samples.iter().filter(|&&g| g > 0.5).count();
			assert!(
				bright < samples.len() / 4,
				"particle {i} is bright too often"
			);
		}
	}

	#[test]
	fn particles_are_sharp_at_the_focus_and_soft_away_from_it() {
		assert_eq!(defocus(FOCUS_DEPTH), 0.0);
		assert!(defocus(FOCUS_DEPTH - 1.0) > 0.0);
		assert!(defocus(FOCUS_DEPTH + 1.0) > 0.0);
		assert_eq!(defocus(PARTICLE_NEAR), 1.0);
		// The same step towards the camera blurs more than away from it.
		assert!(defocus(FOCUS_DEPTH - 1.0) > defocus(FOCUS_DEPTH + 1.0));
	}

	#[test]
	fn near_particles_drift_past_faster_than_far_ones() {
		assert!(nearness(PARTICLE_NEAR) > nearness(FOCUS_DEPTH));
		assert!(nearness(FOCUS_DEPTH) > nearness(PARTICLE_FAR));
	}

	#[test]
	fn the_wind_carries_particles_one_way_then_gusts_turn_it_back() {
		// Over a long while the wind blows to the right...
		assert!(blown(0.0, 200.0) > 0.0);
		// ...always at the same speed for every particle alive at the same time...
		assert!((blown(10.0, 20.0) + blown(20.0, 30.0) - blown(10.0, 30.0)).abs() < 1e-5);
		// ...but now and then the gusts turn it round for a moment.
		let steps: Vec<f32> = (0..700)
			.map(|t| blown(t as f32 * 0.1, t as f32 * 0.1 + 0.1))
			.collect();
		assert!(steps.iter().any(|&step| step < 0.0));
		assert!(steps.iter().filter(|&&step| step > 0.0).count() > steps.len() / 2);
	}

	#[test]
	fn the_wind_picks_particles_up_gradually() {
		for born in [0.0, 12.0, 40.0] {
			// Adding up the same drag in tiny steps, as a check on the formula.
			let (mut speed, mut place) = (0.0, 0.0);
			let step = 0.001;
			for i in 0..8000 {
				let now = born + i as f32 * step;
				let wind = WIND * (1.0 + WIND_GUST * (WIND_RATE * now).sin());
				speed += FRICTION * (wind - speed) * step;
				place += speed * step;
			}
			let carried = carried(born, born + 8.0);
			assert!((carried - place).abs() < 1e-3, "{carried} {place}");
		}
		// Just born, it has hardly moved yet, though the air has.
		assert!(carried(0.0, 0.1) < 0.1 * blown(0.0, 0.1));
	}

	#[test]
	fn particles_stray_further_the_longer_they_go() {
		let typical = |age: f32| {
			let squares = (0..400u32).map(|i| wandered(age, |k| unit(4 * i + k)).powi(2));
			(squares.sum::<f32>() / 400.0).sqrt()
		};
		assert_eq!(typical(0.0), 0.0);
		assert!(typical(0.5) < typical(2.0) && typical(2.0) < typical(6.0));
		assert!(typical(6.0) < WANDER / 2.0);
	}

	#[test]
	fn flashes_come_unevenly() {
		// The times between one flake's turns to the light.
		let gaps = |i: usize| {
			let turns = |step: usize| (flake_angle(i, step as f32 * 0.01) / PI).floor();
			let flips: Vec<usize> = (1..6000).filter(|&s| turns(s) != turns(s - 1)).collect();
			let gaps: Vec<usize> = flips.windows(2).map(|pair| pair[1] - pair[0]).collect();
			(*gaps.iter().min().unwrap(), *gaps.iter().max().unwrap())
		};
		for i in 0..PARTICLES {
			let (shortest, longest) = gaps(i);
			assert!(
				longest as f32 > 1.2 * shortest as f32,
				"{shortest} {longest}"
			);
		}
	}

	#[test]
	fn particles_sink_and_the_air_holds_them_at_a_steady_speed() {
		assert_eq!(fallen(0.0), 0.0);
		assert!(fallen(1.0) < 0.0);
		assert!(fallen(5.0) < fallen(1.0));
		// Speeding up at first...
		let early = fallen(0.5) - fallen(1.0);
		let later = fallen(1.0) - fallen(1.5);
		assert!(later > early);
		// ...until the air holds them at the steady falling speed.
		let steady = fallen(20.0) - fallen(21.0);
		assert!((steady - FALL_SPEED).abs() < 1e-4, "{steady}");
		// A throw slows to a stop.
		assert!(coasted(1.0) > coasted(0.5));
		assert!((coasted(30.0) - 1.0 / FRICTION).abs() < 1e-4);
	}

	#[test]
	fn flakes_flash_in_different_colors() {
		// Different flakes, and the same flake at different moments, show different colors.
		let now: Vec<f32> = (0..PARTICLES).map(|i| shimmer(i, 3.0)).collect();
		assert!(now.iter().all(|s| (0.0..1.0).contains(s)));
		assert!(now.iter().any(|&s| (s - now[0]).abs() > 0.1));
		assert!((shimmer(0, 3.0) - shimmer(0, 13.0)).abs() > 0.01);
		// In Lines' own colors they lean further from the line color, most during a flash.
		let away = |colors: LinesColors, glint: f32| {
			let (line, flake) = (colors.line().to_rgb(), colors.flake(0.4, glint).to_rgb());
			(line.r - flake.r).abs() + (line.g - flake.g).abs() + (line.b - flake.b).abs()
		};
		let classic = LinesColors::Classic {
			month: 1,
			daylight: 1.0,
		};
		let theme = LinesColors::Theme {
			band: hsla(0.0, 0.0, 0.1, 1.0),
			accent: classic.line(),
		};
		assert!(away(classic, 1.0) > away(classic, 0.0));
		assert!(away(classic, 1.0) > away(theme, 1.0));
		assert!(away(theme, 1.0) > 0.0);
	}

	#[test]
	fn flakes_turn_at_different_speeds() {
		// At the same moment, different flakes face the light differently.
		let glints: Vec<f32> = (0..PARTICLES).map(|i| glint(i, 3.0)).collect();
		assert!(glints.iter().any(|&g| (g - glints[0]).abs() > 0.1));
	}

	#[test]
	fn particles_fade_in_and_out_over_their_life() {
		assert!(life_envelope(0.0) < 1e-6);
		assert!((life_envelope(0.5) - 1.0).abs() < 1e-6);
		assert!(life_envelope(0.999) < 0.01);
		// Fully there for most of it.
		assert!(life_envelope(0.15) == 1.0 && life_envelope(0.75) == 1.0);
	}

	#[test]
	fn a_particle_comes_back_somewhere_new_after_its_life() {
		for i in 0..PARTICLES {
			let life = particle_life(i);
			assert!((PARTICLE_LIFE_MIN..=PARTICLE_LIFE_MAX).contains(&life));
			let (_, _, depth, _) = place(i, 1.0);
			let (_, _, next_depth, _) = place(i, 1.0 + life);
			assert_ne!(
				depth, next_depth,
				"particle {i} came back in the same place"
			);
		}
	}

	#[test]
	fn it_is_night_before_dawn_and_after_dusk_and_day_between() {
		for day in [0.0, 80.0, 172.0, 265.0, 355.0] {
			assert_eq!(daylight(2.0, day), 0.0);
			assert_eq!(daylight(12.5, day), 1.0);
			assert_eq!(daylight(23.5, day), 0.0);
			let (sunrise, sunset) = sun_times(day);
			let dawn = daylight(sunrise, day);
			let dusk = daylight(sunset, day);
			assert!(dawn > 0.2 && dawn < 0.8, "dawn {dawn} on day {day}");
			assert!(dusk > 0.2 && dusk < 0.8, "dusk {dusk} on day {day}");
			assert!(daylight(sunrise - 0.5, day) < daylight(sunrise + 0.5, day));
			assert!(daylight(sunset - 0.5, day) > daylight(sunset + 0.5, day));
		}
		assert_eq!(twilight(0.0), 0.0);
		assert_eq!(twilight(1.0), 0.0);
		assert_eq!(twilight(0.5), 1.0);
	}

	#[test]
	fn winter_days_are_short_and_summer_days_long() {
		let length = |day: f32| {
			let (sunrise, sunset) = sun_times(day);
			sunset - sunrise
		};
		// Around 21 June (day 172) the day is longest, around 21 December (day 355) shortest,
		// and at the equinoxes about 12 hours.
		assert!(length(172.0) > 15.0 && length(172.0) < 16.0);
		assert!(length(355.0) > 8.5 && length(355.0) < 9.0);
		assert!((length(80.0) - 12.0).abs() < 0.2);
		// So at half past five a December evening is darker than a June one.
		assert!(daylight(17.5, 346.0) < 0.5);
		assert_eq!(daylight(17.5, 172.0), 1.0);
	}

	#[test]
	fn lines_own_sky_is_darker_at_night_with_whiter_lines() {
		let night = LinesColors::Classic {
			month: 3,
			daylight: 0.0,
		};
		let day = LinesColors::Classic {
			month: 3,
			daylight: 1.0,
		};
		assert!(night.sky().0.l < day.sky().0.l);
		assert!(night.sky().1.l < day.sky().1.l);
		// The bottom of the sky is lighter than the top, night and day.
		assert!(night.sky().1.l > night.sky().0.l);
		assert!(night.line().s < day.line().s);
		assert!(night.sheet(1.0).s < day.sheet(1.0).s);
	}

	#[test]
	fn the_glow_and_the_right_of_the_sky_warm_at_dawn_and_dusk() {
		// April's hue is green, well away from the orange of sunrise.
		let at = |daylight| LinesColors::Classic { month: 4, daylight };
		let sun = hsla(hue(TWILIGHT_HUE), 0.9, 0.5, 1.0).to_rgb();
		let distance = |color: Hsla| {
			let color = color.to_rgb();
			(color.r - sun.r).abs() + (color.g - sun.g).abs() + (color.b - sun.b).abs()
		};
		for color in [|c: LinesColors| c.glow(), |c: LinesColors| c.sides().1] {
			assert!(distance(color(at(0.5))) < distance(color(at(0.0))));
			assert!(distance(color(at(0.5))) < distance(color(at(1.0))));
		}
		// The left of the sky stays as it is.
		assert_eq!(at(0.5).sides().0, at(0.0).sides().0);
	}

	#[test]
	fn the_sheen_shifts_lines_own_colors_but_not_the_themes() {
		let classic = LinesColors::Classic {
			month: 12,
			daylight: 0.0,
		};
		assert_ne!(classic.sheet(0.0).h, classic.sheet(1.0).h);
		let accent = hsla(0.3, 0.5, 0.5, 1.0);
		let theme = LinesColors::Theme {
			band: hsla(0.0, 0.0, 0.1, 1.0),
			accent,
		};
		assert_eq!(theme.sheet(0.0), accent);
		assert_eq!(theme.sheet(1.0), accent);
	}

	#[test]
	fn dynamic_surfaces_turn_into_the_sheen_color_when_edge_on() {
		let line = hsla(0.0, 0.8, 0.5, 1.0);
		let sheen = hsla(0.6, 0.8, 0.5, 1.0);
		let colors = LinesColors::Dynamic {
			background: hsla(0.0, 0.0, 0.1, 1.0),
			line,
			sheen: Some(sheen),
		};
		let open = colors.sheet(0.0).to_rgb();
		let side_on = colors.sheet(1.0).to_rgb();
		assert!((open.r - line.to_rgb().r).abs() < 1e-3);
		assert!((side_on.b - sheen.to_rgb().b).abs() < 1e-3);
		assert_eq!(colors.line(), line);
	}

	#[test]
	fn a_cover_without_a_sheen_color_keeps_one_color() {
		let line = hsla(0.3, 0.8, 0.5, 1.0);
		let colors = LinesColors::Dynamic {
			background: hsla(0.0, 0.0, 0.1, 1.0),
			line,
			sheen: None,
		};
		assert_eq!(colors.sheet(0.0), line);
		assert_eq!(colors.sheet(1.0), line);
		assert_eq!(colors.glow(), line.opacity(0.25));
	}

	#[test]
	fn months_are_read_from_the_calendar() {
		assert_eq!(month_of(0), 1); // 1 January 1970
		assert_eq!(month_of(1_709_208_000), 2); // 29 February 2024, a leap day
		assert_eq!(month_of(1_767_225_599), 12); // the last second of 2025
		assert_eq!(month_of(1_767_225_600), 1); // the first second of 2026
		assert_eq!(month_of(1_796_947_200), 12); // 11 December 2026
	}

	#[test]
	fn every_month_has_its_own_color_and_bad_months_are_safe() {
		for month in 1..=12u8 {
			for other in (month + 1)..=12 {
				assert_ne!(month_hue(month), month_hue(other));
			}
		}
		assert_eq!(month_hue(0), month_hue(1));
		assert_eq!(month_hue(200), month_hue(12));
	}

	#[test]
	fn a_wide_screen_is_the_shape_the_scene_is_composed_for() {
		let frame = Frame::for_band(1600.0, 900.0);
		for share in [frame.waves, frame.size, frame.rise, frame.pixels] {
			assert!((share - 1.0).abs() < 1e-4);
		}
		// A flat strip gets more waves and a fuller cloth, a tall band a smaller, steeper one.
		let flat = Frame::for_band(1600.0, 220.0);
		assert!(flat.waves > 1.5 && flat.size > 1.5);
		let tall = Frame::for_band(600.0, 1400.0);
		assert!(tall.size < 1.0 && tall.rise > 1.0);
	}

	#[test]
	fn highlights_are_whiter_except_on_a_light_background() {
		let accent = hsla(0.6, 0.8, 0.5, 1.0);
		let on = |lightness| LinesColors::Theme {
			band: hsla(0.6, 0.2, lightness, 1.0),
			accent,
		};
		assert!(on(0.1).highlight().l > accent.l);
		assert_eq!(on(0.95).highlight(), accent);
	}

	#[test]
	fn the_music_plucks_the_silk_and_silence_lets_it_rest() {
		let mut scene = LinesScene::default();
		let frame = Duration::from_millis(16);
		for _ in 0..60 {
			scene.advance(frame, Transport::Playing, 0.5, &[-30.0; SILK_BANDS]);
		}
		assert!(scene.strings.still(), "steady sound pulls no way");
		for _ in 0..6 {
			scene.advance(frame, Transport::Playing, 0.5, &[-15.0; SILK_BANDS]);
		}
		assert!(!scene.strings.still());
		// Without any bands (the music pulse switched off, or a stop) it comes to rest.
		for _ in 0..600 {
			scene.advance(frame, Transport::Playing, 0.0, &[]);
		}
		assert!(scene.strings.still());
	}
}
