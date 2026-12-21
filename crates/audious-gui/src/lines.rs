//! The Lines and Ribbons visualizers: thin, glowing lines sweeping through 3D space over a soft
//! gradient, seen through a perspective camera. Lines draws one wide, springy ribbon; Ribbons
//! three narrower ones waving at different depths (see [`LinesShape`]). Everything else here
//! (the sky, the colors, the particles, the bloom) is shared between them.
//!
//! The idea comes from the PS3's menu background wave: a single ribbon of lines, moving like
//! springy strings, swept across the screen on a long curve, with glowing edges over a color
//! gradient. Only those ideas are borrowed: none of Sony's code, shaders or settings are used,
//! and the shapes, numbers and colors here are our own.
//!
//! **How the 3D works.** GPUI draws flat shapes; it has no 3D engine. So the scene is kept in
//! 3D here, and every frame each point on each line is *projected*: moved to where it would
//! appear on screen for a camera looking into the band (farther things shrink towards the
//! middle). The projected lines are then drawn as smooth GPU paths, farthest first, so nearer
//! lines cover farther ones (the "painter's algorithm"). Only a few hundred points are worked
//! out per frame; the GPU still does all the drawing.
//!
//! **The scene.** Lines' ribbon is a bundle of 16 lines (each of Ribbons' three has 6; see
//! [`RIBBON`] and [`RIBBONS`]). The strands sit one behind the
//! other, a little apart in depth, and a slow *twist* lifts the back strands while it lowers
//! the front ones (and the other way round further along), so the bundle fans open and pinches
//! shut like a turning ribbon. Lines' ribbon sweeps across the band on a long, slowly
//! breathing S-shaped path, rising to the right, its left end running off into the distance (see
//! [`path_height`] and [`strand_depth`]). Farther lines are drawn thinner and fainter, like
//! fog. Between its front and back strands, the ribbon has a faint see-through surface, and
//! its strands glow (wider, fainter copies of each line drawn underneath). Soft particles
//! drift among the strands, the ones behind the ribbon passing behind it.
//!
//! **Springy strings.** On top of its smooth waves, Lines' ribbon carries ripples, worked out like
//! a string of little weights joined by springs (see [`LinesScene::ripple_step`]): every so
//! often a random spot gets a nudge, and the ripple runs along the ribbon and dies away. The
//! back strands follow the front ones a moment later, so a ripple rolls through the bundle.
//!
//! **Finishing touches**, again ideas only, suggested by the names of the PS3 scene's parts:
//! - *Edge-on glow* (like a Fresnel effect, where a surface seen side-on reflects more light):
//!   a ribbon's surface is brighter where it twists to face the camera edge-on, which is where
//!   its strands pinch together (see [`fresnel`]).
//! - *Sheen*: in Lines' own colors, the surface's color also shifts a little as it turns,
//!   like the shimmer on a soap bubble.
//! - *Edge lines*: each ribbon's front and back strands are drawn bolder than the ones inside.
//! - *A color for every month*: Lines' own colors change with the calendar month (see
//!   [`MONTH_HUES`]).
//! - *Time of day*: Lines' own sky is darker at night, with whiter lines, and brighter by day;
//!   at dawn and dusk the glow and the right of the sky warm towards orange (see [`daylight`],
//!   which reads the local time through `crate::clock`).
//! - *A four-color sky*: the background fades from one color at the top to another at the
//!   bottom, with a tint over each side.
//! - *Bloom*: where the ribbon pinches edge-on, light spills round it, with a faint colored
//!   fringe, as bright things look through a camera lens (see [`paint_bloom`]).
//! - *Particles with a life*: each particle is thrown out, mostly upwards, then sinks slowly as
//!   the wind carries it along, wandering a little like dust in the air (see [`blown`] and
//!   [`fallen`]). It fades out and comes back somewhere new. Each is a slowly turning flake of
//!   glitter: dim for most of its turn, it flashes for a moment as it faces the light (see
//!   [`glint`]), and its color runs round the rainbow as it turns (see [`shimmer`]).
//! - *Depth of field*: particles range from just in front of the camera to far behind the last
//!   ribbon. Like a camera lens focused on the middle ribbon, those near the focus are crisp
//!   points and the rest go soft, the nearest becoming large out-of-focus blobs (see
//!   [`defocus`]). Near particles also drift past faster than far ones, as they would in life.
//!
//! **The music.** The louder the music, the higher the ribbon swells, the faster it flows, and
//! the harder and more often its strings are nudged.
//! Loudness is measured as RMS (the average strength of the newest samples, see [`loudness`]),
//! turned into a level from 0 to 1 (see [`level`]), then smoothed into the scene's *energy*:
//! it rises quickly when the music gets louder and falls slowly when it gets quieter, so the
//! ribbon breathes with the music instead of jittering with every drum hit.
//!
//! Lines draws in its own colors (a sky in the month's color, following the time of day); Theme
//! Lines takes the theme's band and accent colors instead, and Dynamic Lines the playing
//! track's cover colors (see [`LinesColors`]).

use std::f32::consts::{PI, TAU};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::canyon::smoothstep;
use crate::lava_lamp::mix;
use crate::state::Transport;

use gpui::{
	Bounds, BoxShadow, ContentMask, Corners, Hsla, Path, PathBuilder, Pixels, Point, Window, fill,
	hsla, linear_color_stop, linear_gradient, point, px, size,
};

/// Straight pieces each strand is drawn with. More is smoother but costs more to draw.
const SEGMENTS: usize = 64;
/// Points along each strand: one more than its pieces.
const POINTS: usize = SEGMENTS + 1;
/// How far to each side a strand reaches, as a share of the band's half-width at the ribbon's
/// depth. Above 1, so the ends stay off-screen even where the ribbon bends away.
const SPAN: f32 = 1.7;
/// How much the ribbon bends away from the camera towards its ends (world units at the very
/// end).
const BEND: f32 = 0.35;
/// The ribbon's sweeping path (see [`path_height`]): how far it rises from left to right and how
/// deep its S-curve is (shares of the band's half-height), how far the S breathes to and fro
/// (radians), and how fast (radians per second of scene time).
const PATH_TILT: f32 = 0.22;
const PATH_S: f32 = 0.18;
const PATH_SWAY: f32 = 0.6;
const PATH_DRIFT: f32 = 0.05;
/// How much further away the ribbon's left end is than its right (world units, half each way),
/// so it sweeps out of the distance towards the camera.
const DEPTH_SWING: f32 = 0.5;
/// The springy strings (see [`LinesScene::ripple_step`]). The ripples are worked out in fixed
/// steps of this long (seconds of scene time), so they behave the same at any frame rate; after
/// a long stall at most `MAX_CATCH_UP` steps are made up, and the rest skipped.
const RIPPLE_STEP: f32 = 1.0 / 120.0;
const MAX_CATCH_UP: u32 = 120;
/// How hard each point is pulled towards its neighbours (which carries ripples along), how
/// hard back to the ribbon's smooth shape, and how quickly ripples lose their energy.
const TENSION: f32 = 300.0;
const SPRING_BACK: f32 = 2.0;
const DAMPING: f32 = 1.2;
/// How often the strings are nudged (times a second, when quiet) and how much more often at
/// full energy (2.0 is three times as often), how hard (speed given to the nudged point, in
/// shares of the half-height per second), and how wide a nudge is (points along the strand).
const NUDGE_RATE: f32 = 0.8;
const NUDGE_LOUD: f32 = 2.0;
const NUDGE: f32 = 0.3;
const NUDGE_WIDTH: f32 = 3.0;
/// The furthest a ripple can carry the ribbon from its smooth shape (share of the half-height).
const MAX_RIPPLE: f32 = 0.12;
/// How many points along the back strand lags the front one, so a ripple rolls through the
/// bundle rather than moving every strand at once.
const RIPPLE_LAG: f32 = 3.0;
/// Half the camera's view from top to bottom, as the tangent of the angle (about 25 degrees).
const TAN_HALF_VIEW: f32 = 0.466;
/// Points closer to the camera than this are not drawn (they would blow up to huge sizes).
const NEAR_CLIP: f32 = 0.5;
/// Line width of a strand at [`NEAR_DEPTH`]; farther strands are thinner (pixels).
const STROKE: f32 = 1.4;
/// The thinnest a strand is drawn, however far away (pixels).
const MIN_STROKE: f32 = 0.6;
/// The depth range the fog is spread over: strands at `NEAR_DEPTH` are clearest, strands at
/// `FAR_DEPTH` faintest.
const NEAR_DEPTH: f32 = 3.0;
const FAR_DEPTH: f32 = 8.0;
/// How visible the nearest and the farthest strands are.
const NEAR_ALPHA: f32 = 0.9;
const FAR_ALPHA: f32 = 0.3;
/// How long the ribbons take to reach full speed after play is pressed, and to drift to a halt
/// after a stop. (Pausing freezes them at once.)
const START_TIME: Duration = Duration::from_millis(500);
const SETTLE_TIME: Duration = Duration::from_millis(1500);
/// How far the camera sways to each side (world units), and how fast (radians per second of
/// scene time, so one full sway takes about a minute). Nearer ribbons slide further than far
/// ones as it moves, which is what makes the depth visible.
const SWAY: f32 = 0.4;
const SWAY_RATE: f32 = 0.11;
/// The most the camera sways, as a share of the band's half-width one unit in front of it. A
/// tall, narrow band shows little of the world from side to side, so the full [`SWAY`] would
/// drag the near strands' ends inside its edges; there the sway is kept to this share instead,
/// which looks the same on screen as the full sway in a wider band.
const MAX_SWAY_SHARE: f32 = 0.32;
/// How many of the newest samples the loudness is measured over (about 43 ms at 48 kHz).
pub const LOUDNESS_SAMPLES: usize = 2048;
/// Music this quiet (RMS, in decibels below full scale) or quieter counts as level 0, and this
/// loud or louder as level 1. Most pop and rock sits between -14 and -8 dB.
const QUIET_DB: f32 = -36.0;
const LOUD_DB: f32 = -9.0;
/// How quickly the energy follows the level: the time it takes to get about two thirds of the
/// way to a new level, going up and going down. Rising fast and falling slowly makes the
/// ribbons swell on a loud passage at once but calm down gently.
const RISE: Duration = Duration::from_millis(150);
const FALL: Duration = Duration::from_millis(600);
/// How high the waves are at no energy and at full energy, as a share of each ribbon's
/// normal height.
const MIN_SWELL: f32 = 0.6;
const MAX_SWELL: f32 = 1.4;
/// How much faster the ribbons flow at full energy: 0.5 is half as fast again.
const MAX_SPEEDUP: f32 = 0.5;
/// The glow under each strand: extra, wider copies of the line, each as `(how many times the
/// line's width, how visible)`. Together they look like light bleeding from the line.
const GLOW_PASSES: [(f32, f32); 2] = [(5.0, 0.06), (2.5, 0.15)];
/// Bloom: where the ribbon turns edge-on its strands pile up into a bright pinch, and light
/// spills round it. The spill starts once the ribbon is this edge-on (0 wide open, 1 side-on).
const BLOOM_FROM: f32 = 0.7;
/// How wide the spill is (world units, so it shrinks with distance), and how far the faint
/// colored fringe round it reaches (times that).
const BLOOM_SIZE: f32 = 0.32;
const BLOOM_FRINGE: f32 = 1.9;
/// How visible the spill and its fringe are at the brightest pinch.
const BLOOM_ALPHA: f32 = 0.2;
const FRINGE_ALPHA: f32 = 0.1;
/// Light spills round every this many points along the ribbon.
const BLOOM_EVERY: usize = 2;
/// How much brighter the spill is in loud music (0.5 is half as bright again).
const BLOOM_LOUD: f32 = 0.5;
/// The hue (degrees) the fringe leans towards, as a camera lens tints light spilling round
/// something bright, and how far it leans in Lines' own colors and in the others (where it
/// stays close to the palette's color).
const FRINGE_HUE: f32 = 8.0;
const FRINGE_LEAN: (f32, f32) = (0.55, 0.15);
/// How visible the ribbon's see-through surface is, before fog.
const SHEET_ALPHA: f32 = 0.08;
/// The see-through surface is drawn in this many pieces across the band, each shaded from how
/// edge-on the ribbon is at its left border to how edge-on it is at its right. Must divide
/// [`SEGMENTS`] evenly.
const SHEET_PIECES: usize = 64;
/// How bright the surface is where the ribbon is wide open to the camera, and how much
/// brighter it gets where it is fully edge-on (times [`SHEET_ALPHA`]).
const FRESNEL_BASE: f32 = 0.35;
const FRESNEL_PEAK: f32 = 2.4;
/// How far the surface's color shifts as the ribbon turns (degrees round the color wheel,
/// in Lines' own colors only).
const SHEEN: f32 = 30.0;
/// The ribbon's front and back strands are this many times wider than the inner ones, and the
/// inner ones this visible compared with the edges.
const EDGE_WIDTH: f32 = 1.4;
const INNER_ALPHA: f32 = 0.7;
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
/// How many particles float around the ribbon.
const PARTICLES: usize = 40;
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
const FOCUS_RANGE_FAR: f32 = 6.0;
/// A fully out-of-focus particle's halo is blurred this many times wider, and drawn this much
/// fainter (0.5 is half as visible), so its light spreads into a soft blob.
const BOKEH_BLUR: f32 = 1.8;
const BOKEH_FADE: f32 = 0.5;
/// A particle's diameter at [`NEAR_DEPTH`] (pixels); farther ones are smaller.
const PARTICLE_SIZE: f32 = 5.0;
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
const THROW: f32 = 0.06;
/// How far particles wander about at random as they go, like dust in the air (share of the
/// half-height or half-width), and how quickly (radians per second).
const JIGGLE: f32 = 0.02;
const JIGGLE_RATE: (f32, f32) = (0.7, 1.9);
/// How far up and down particles are spread when they are born (share of the half-height).
const PARTICLE_HEIGHT: f32 = 0.8;
/// Iridescence: a flake's color runs round the rainbow as it turns, this many times a turn,
/// and leans this far from the line color towards it, in Lines' own colors and in the others
/// (where it stays close to the palette). Most when the flake flashes, least between.
const IRIDESCENT_TURNS: f32 = 0.31;
const IRIDESCENCE: (f32, f32) = (0.6, 0.18);
/// The share of the lean a flake keeps between flashes.
const IRIDESCENT_DIM: f32 = 0.35;
/// How visible a particle's soft halo and its crisp core are, before fog: `(dim, flashing)`.
/// Between flashes a particle keeps the dim value, so it never disappears.
const HALO_ALPHA: (f32, f32) = (0.45, 1.0);
const CORE_ALPHA: (f32, f32) = (0.55, 1.0);
/// How much the halo swells during a flash (0.8 is 80% wider).
const GLINT_SWELL: f32 = 0.8;
/// The core's diameter as a share of the halo's, and the smallest it is drawn (pixels).
const CORE_SHARE: f32 = 0.4;
const MIN_CORE: f32 = 1.2;
/// The slowest and fastest a flake turns (radians per second of scene time). A flake flashes
/// twice per turn, so these are a flash every 2 to 6 seconds or so.
const GLINT_SPIN_MIN: f32 = 0.5;
const GLINT_SPIN_MAX: f32 = 1.5;
/// How short a flash is: the higher, the briefer and sharper the moment a flake faces the
/// light.
const GLINT_SHARPNESS: i32 = 24;
/// Once stopped, the scene keeps animating until the energy has faded below this.
const SETTLED_ENERGY: f32 = 0.01;

/// A ribbon's fixed shape. Heights are shares of the band's half-height at the ribbon's
/// depth: 0 is the middle of the band, 1 its top edge, -1 its bottom edge.
#[derive(Debug, Clone, Copy)]
struct Ribbon {
	/// How many lines (strands) it is made of.
	strands: usize,
	/// How far its strands are spread in depth, front to back (world units).
	thickness: f32,
	/// Whether it follows the long, sweeping S-shaped path, its left end running off into the
	/// distance (see [`path_height`] and [`DEPTH_SWING`]), rather than waving around one
	/// height.
	sweeps: bool,
	/// Whether it carries the springy ripples (see [`LinesScene::ripple_step`]).
	springy: bool,
	/// Whether its strands glow (see [`GLOW_PASSES`]).
	glows: bool,
	/// How far from the camera the middle of the ribbon is (world units).
	depth: f32,
	/// The height the ribbon waves around.
	base: f32,
	/// How high its waves reach above and below `base`.
	amplitude: f32,
	/// How much the twist spreads the front and back strands apart.
	twist: f32,
	/// Shifts the ribbon's waves along.
	phase: f32,
}

/// Lines' one ribbon: a wide bundle of many strands, sweeping and springy. (Our own numbers,
/// picked by eye.)
const RIBBON: Ribbon = Ribbon {
	strands: 16,
	thickness: 1.4,
	sweeps: true,
	springy: true,
	glows: true,
	depth: 4.2,
	base: -0.02,
	amplitude: 0.16,
	twist: 0.4,
	phase: 0.0,
};

/// Ribbons' three ribbons, nearest first: narrower bundles of a few strands each, waving at
/// different depths. Only the nearer two glow: the far one is faint in the fog anyway, and
/// skipping it saves drawing. (Our own numbers, picked by eye.)
const RIBBONS: [Ribbon; 3] = [
	Ribbon {
		strands: 6,
		thickness: 1.0,
		sweeps: false,
		springy: false,
		glows: true,
		depth: 3.0,
		base: -0.2,
		amplitude: 0.3,
		twist: 0.5,
		phase: 0.0,
	},
	Ribbon {
		strands: 6,
		thickness: 1.0,
		sweeps: false,
		springy: false,
		glows: true,
		depth: 4.5,
		base: 0.05,
		amplitude: 0.28,
		twist: 0.6,
		phase: 2.1,
	},
	Ribbon {
		strands: 6,
		thickness: 1.0,
		sweeps: false,
		springy: false,
		glows: false,
		depth: 6.5,
		base: -0.05,
		amplitude: 0.22,
		twist: 0.7,
		phase: 4.4,
	},
];

/// Which ribbons are drawn: Lines' one sweeping, springy ribbon, or Ribbons' three waving at
/// different depths. Everything else (the sky, the colors, the particles, the bloom) is
/// shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinesShape {
	/// Lines: one wide ribbon (see [`RIBBON`]).
	OneRibbon,
	/// Ribbons: three narrower ribbons (see [`RIBBONS`]).
	ThreeRibbons,
}

impl LinesShape {
	/// The ribbons of this shape, nearest first.
	fn ribbons(self) -> &'static [Ribbon] {
		match self {
			LinesShape::OneRibbon => &[RIBBON],
			LinesShape::ThreeRibbons => &RIBBONS,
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

	/// The fringe of the light spilling round the ribbon's bright pinches (see
	/// [`paint_bloom`]): the line color leaning towards [`FRINGE_HUE`], a long way in Lines'
	/// own colors and only a little in the theme's or the cover's.
	fn fringe(self) -> Hsla {
		let lean = match self {
			LinesColors::Classic { .. } => FRINGE_LEAN.0,
			LinesColors::Theme { .. } | LinesColors::Dynamic { .. } => FRINGE_LEAN.1,
		};
		let line = self.line();
		mix(line, hsla(hue(FRINGE_HUE), 1.0, 0.6, line.a), lean)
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

	/// The lines.
	fn line(self) -> Hsla {
		match self {
			LinesColors::Classic { .. } => self.sheet(0.5),
			LinesColors::Theme { accent, .. } => accent,
			LinesColors::Dynamic { line, .. } => line,
		}
	}

	/// The see-through surface where the ribbon is `edge_on` (0 wide open to the camera, 1
	/// side-on): the line color, with a sheen in Lines' own colors, and in Dynamic Lines
	/// turning into the cover's sheen color as the ribbon turns edge-on.
	fn sheet(self, edge_on: f32) -> Hsla {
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinesScene {
	/// Scene time in seconds, which drives the waves and the camera's sway. It only runs while
	/// the ribbons move, so pausing and resuming carries on from the same picture.
	time: f32,
	/// How fast scene time runs, from 0 (still) to 1 (full speed).
	speed: f32,
	/// How loud the music has been lately, smoothed, from 0 to 1 (see the module notes).
	energy: f32,
	/// The springy strings: how far each point along the ribbon is carried from its smooth
	/// shape (share of the half-height), and how fast it is moving (per second).
	ripple: [f32; POINTS],
	ripple_speed: [f32; POINTS],
	/// Scene time not yet worked into the ripples (less than one [`RIPPLE_STEP`]).
	ripple_left: f32,
	/// How many ripple steps have been made, which picks where and how the strings are nudged.
	ripple_steps: u32,
}

// Written out by hand because Rust only fills in `Default` for arrays of up to 32 items.
impl Default for LinesScene {
	fn default() -> Self {
		LinesScene {
			time: 0.0,
			speed: 0.0,
			energy: 0.0,
			ripple: [0.0; POINTS],
			ripple_speed: [0.0; POINTS],
			ripple_left: 0.0,
			ripple_steps: 0,
		}
	}
}

impl LinesScene {
	/// Move the scene on by `elapsed` real time, with the music at `level` (0 to 1, see
	/// [`level`]). Playing eases up to full speed and follows the level; stopping eases down to
	/// a halt and lets the energy fade; pausing freezes everything at once. Returns whether the
	/// scene is still moving (so whether another frame is needed).
	pub fn advance(&mut self, elapsed: Duration, transport: Transport, level: f32) -> bool {
		match transport {
			Transport::Paused => return false,
			Transport::Playing => {
				self.speed = eased(self.speed, elapsed, START_TIME, true);
				self.energy = followed(self.energy, level, elapsed);
			}
			Transport::Stopped => {
				self.speed = eased(self.speed, elapsed, SETTLE_TIME, false);
				self.energy = followed(self.energy, 0.0, elapsed);
			}
		}
		let speedup = 1.0 + MAX_SPEEDUP * self.energy;
		let step = elapsed.as_secs_f32() * self.speed * speedup;
		self.time += step;
		self.ripple_left += step;
		let mut steps = 0;
		while self.ripple_left >= RIPPLE_STEP && steps < MAX_CATCH_UP {
			self.ripple_step(true);
			self.ripple_left -= RIPPLE_STEP;
			steps += 1;
		}
		if steps == MAX_CATCH_UP {
			self.ripple_left = 0.0;
		}
		transport == Transport::Playing || self.speed > 0.0 || self.energy > SETTLED_ENERGY
	}

	/// Move the springy strings on by one [`RIPPLE_STEP`]. Each point is pulled towards its two
	/// neighbours (the ends towards the smooth shape), which is what carries a ripple along the
	/// ribbon; it is also pulled gently back to the smooth shape and slowed a little, so ripples
	/// die away. With `nudges`, now and then a random spot is given a push, more often and
	/// harder the louder the music.
	fn ripple_step(&mut self, nudges: bool) {
		if nudges {
			let seed = self.ripple_steps.wrapping_mul(4);
			let rate = NUDGE_RATE * (1.0 + NUDGE_LOUD * self.energy);
			if unit(0x0D00_0000 ^ seed) < rate * RIPPLE_STEP {
				let at = unit(0x0D00_0000 ^ (seed + 1)) * (POINTS - 1) as f32;
				let way = if unit(0x0D00_0000 ^ (seed + 2)) < 0.5 {
					-1.0
				} else {
					1.0
				};
				let strength = 0.5 + unit(0x0D00_0000 ^ (seed + 3));
				self.nudge(at, way * NUDGE * strength * (1.0 + self.energy));
			}
		}
		self.ripple_steps = self.ripple_steps.wrapping_add(1);
		let before = self.ripple;
		for i in 0..POINTS {
			let left = if i == 0 { 0.0 } else { before[i - 1] };
			let right = if i + 1 == POINTS { 0.0 } else { before[i + 1] };
			let pull = TENSION * (left + right - 2.0 * before[i])
				- SPRING_BACK * before[i]
				- DAMPING * self.ripple_speed[i];
			self.ripple_speed[i] += pull * RIPPLE_STEP;
		}
		for (place, speed) in self.ripple.iter_mut().zip(self.ripple_speed) {
			*place = (*place + speed * RIPPLE_STEP).clamp(-MAX_RIPPLE, MAX_RIPPLE);
		}
	}

	/// Push the strings at `at` (points along the ribbon), giving the points there a speed of
	/// `kick`, fading off over about [`NUDGE_WIDTH`] points either side.
	fn nudge(&mut self, at: f32, kick: f32) {
		for (i, speed) in self.ripple_speed.iter_mut().enumerate() {
			let distance = (i as f32 - at) / NUDGE_WIDTH;
			*speed += kick * (-distance * distance).exp();
		}
	}

	/// How far the strings carry strand `offset` (see [`strand_offset`]) from its smooth shape at
	/// `point` along it: the back strands follow the front ones a few points behind.
	fn ripple_at(self, point: usize, offset: f32) -> f32 {
		let lagged = (point as f32 - (offset + 0.5) * RIPPLE_LAG).round();
		self.ripple[lagged.clamp(0.0, (POINTS - 1) as f32) as usize]
	}

	/// How high the waves are right now, as a share of their normal height.
	fn swell(self) -> f32 {
		MIN_SWELL + (MAX_SWELL - MIN_SWELL) * self.energy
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

/// The height of a strand of `ribbon` at `along` (-1 at the band's left edge to 1 at its right,
/// further outside), `offset` from the ribbon's middle in depth (-0.5 at its front to 0.5 at
/// its back), at scene `time` seconds. Measured as a share of the band's half-height at the
/// ribbon's depth, so -1 to 1 is the band.
///
/// A sweeping ribbon follows its path (see [`path_height`]). Two waves travelling in opposite
/// directions ride on it; a third, slower one is the twist, which lifts the back strands and
/// lowers the front ones (or the other way round). `swell` scales the riding waves (see
/// [`LinesScene::swell`]); the path and the twist stay the same. (A springy ribbon's ripples
/// are added on top, see [`LinesScene::ripple_at`].)
fn strand_height(ribbon: Ribbon, along: f32, offset: f32, time: f32, swell: f32) -> f32 {
	let p = ribbon.phase;
	let main = 0.6 * (1.3 * along + 0.40 * time + p).sin()
		+ 0.4 * (2.9 * along - 0.27 * time + 1.7 * p).sin();
	let twist = twist_wave(ribbon, along, time);
	let path = if ribbon.sweeps {
		path_height(along, time)
	} else {
		0.0
	};
	ribbon.base + path + ribbon.amplitude * swell * main + ribbon.twist * twist * offset
}

/// The height of the ribbon's sweeping path at `along` and scene `time`: rising gently from left
/// to right ([`PATH_TILT`]) in a long S-curve ([`PATH_S`]) that slowly breathes to and fro.
fn path_height(along: f32, time: f32) -> f32 {
	let share = along / SPAN;
	let breathe = PATH_SWAY * (PATH_DRIFT * time).sin();
	PATH_TILT * share + PATH_S * (PI * share + breathe).sin()
}

/// The slow twist of `ribbon` at `along` and `time`, from -1 to 1. At 0 all its strands sit at
/// the same height, so the camera sees the ribbon edge-on; at -1 or 1 it is spread wide open.
fn twist_wave(ribbon: Ribbon, along: f32, time: f32) -> f32 {
	(0.9 * along + 0.19 * time + 0.5 * ribbon.phase).sin()
}

/// How visible the surface is (times [`SHEET_ALPHA`]) where the ribbon is `edge_on` (0 wide
/// open to the camera, 1 side-on). Rises steeply near side-on, so only the pinches light up.
fn fresnel(edge_on: f32) -> f32 {
	FRESNEL_BASE + FRESNEL_PEAK * edge_on.powi(3)
}

/// How strand `strand` of `strands` stands out in its ribbon: `(times the width, times the
/// visibility)`. The front and back strands are the ribbon's edges and are drawn bolder.
fn strand_emphasis(strand: usize, strands: usize) -> (f32, f32) {
	if strand == 0 || strand + 1 == strands {
		(EDGE_WIDTH, 1.0)
	} else {
		(1.0, INNER_ALPHA)
	}
}

/// How far from the camera a strand's point is: the ribbon's depth, the strand's place in the
/// bundle, the bend that carries the ends away from the camera, and (for a sweeping ribbon)
/// the swing that takes the left end further off than the right.
fn strand_depth(ribbon: Ribbon, along: f32, offset: f32) -> f32 {
	let swing = if ribbon.sweeps {
		DEPTH_SWING * along / SPAN
	} else {
		0.0
	};
	ribbon.depth + offset * ribbon.thickness + BEND * along * along - swing
}

/// How visible a strand at `depth` is: clearest up close, fading into the fog further back.
fn fog_alpha(depth: f32) -> f32 {
	let far = ((depth - NEAR_DEPTH) / (FAR_DEPTH - NEAR_DEPTH)).clamp(0.0, 1.0);
	NEAR_ALPHA + (FAR_ALPHA - NEAR_ALPHA) * far
}

/// How wide a strand at `depth` is drawn: perspective makes farther lines thinner.
fn stroke_width(depth: f32) -> f32 {
	(STROKE * NEAR_DEPTH / depth).max(MIN_STROKE)
}

/// Strand `strand`'s place in a bundle of `strands`, from -0.5 (front) to 0.5 (back).
fn strand_offset(strand: usize, strands: usize) -> f32 {
	strand as f32 / (strands - 1) as f32 - 0.5
}

/// What every part of the picture needs to place itself: the camera, the band's half-width
/// (world units, one unit from the camera) and where the scene is in its movement.
#[derive(Debug, Clone, Copy)]
struct View {
	camera: Camera,
	half_width: f32,
	scene: LinesScene,
}

impl View {
	/// The view of `scene` in a band of the given size and position, with the camera swayed to
	/// where it is at the scene's time.
	fn for_band(left: f32, top: f32, width: f32, height: f32, scene: LinesScene) -> Self {
		let camera = Camera::for_band(left, top, width, height);
		// Half the band's width in world units at one unit away from the camera.
		let half_width = width / 2.0 / camera.focal;
		let sway = SWAY.min(MAX_SWAY_SHARE * half_width);
		View {
			camera: Camera {
				x: sway * (SWAY_RATE * scene.time).sin(),
				..camera
			},
			half_width,
			scene,
		}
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

/// Paint `scene` into `bounds` in `colors`: the background and its glow, the particles behind
/// the ribbon, the ribbon, then the particles in front of it. Without `glitter` there are no
/// particles.
///
/// The particles and the bloom are each painted in a layer (`paint_layer`) covering the whole
/// band. GPUI decides itself what to send to the GPU together, and without the layers it mixes
/// them in between the ribbon's paths. Every switch back to paths makes the GPU clear and smooth
/// a picture as big as the window, which is slow on small GPUs; the layers keep the paths
/// together. The paths themselves must stay out of layers: GPUI takes shapes in one layer not
/// to overlap, and would blend see-through ones twice.
pub fn paint_lines(
	bounds: Bounds<Pixels>,
	scene: LinesScene,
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
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let view = View::for_band(
		f32::from(bounds.origin.x),
		f32::from(bounds.origin.y),
		width,
		height,
		scene,
	);
	// Farthest first, like everything else.
	let particles = if glitter { PARTICLES } else { 0 };
	let mut specks: Vec<Speck> = (0..particles).filter_map(|i| speck(i, view)).collect();
	specks.sort_by(|a, b| b.depth.total_cmp(&a.depth));
	let mut specks = specks.into_iter().peekable();
	// Paths can reach outside the band (the ends are off-screen), so clip them to it.
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		for ribbon in shape.ribbons().iter().rev() {
			// Particles behind this ribbon go first, so the ribbon passes in front of them.
			window.paint_layer(bounds, |window| {
				while let Some(speck) = specks.next_if(|s| s.depth > ribbon.depth) {
					paint_speck(speck, colors, window);
				}
			});
			paint_ribbon(*ribbon, view, bounds, colors, window);
		}
		window.paint_layer(bounds, |window| {
			for speck in specks {
				paint_speck(speck, colors, window);
			}
		});
	});
}

/// Paint the ribbon: its see-through sheet, then its strands back to front, each with a soft
/// glow underneath, then its bloom in a layer over the band's `bounds` (see [`paint_lines`]).
fn paint_ribbon(
	ribbon: Ribbon,
	view: View,
	bounds: Bounds<Pixels>,
	colors: LinesColors,
	window: &mut Window,
) {
	let strands: Vec<(f32, Vec<Point<Pixels>>)> = (0..ribbon.strands)
		.map(|strand| {
			let offset = strand_offset(strand, ribbon.strands);
			(offset, strand_points(ribbon, offset, view))
		})
		.collect();
	if let (Some((_, front)), Some((_, back))) = (strands.first(), strands.last()) {
		paint_sheet(ribbon, front, back, view, colors, window);
	}
	let line = colors.line();
	for (strand, (offset, points)) in strands.iter().enumerate().rev() {
		let depth = strand_depth(ribbon, 0.0, *offset);
		let (wider, visible) = strand_emphasis(strand, ribbon.strands);
		let width = stroke_width(depth) * wider;
		let alpha = fog_alpha(depth) * visible;
		if ribbon.glows {
			for (wider, visible) in GLOW_PASSES {
				if let Some(path) = stroke_path(points, width * wider) {
					window.paint_path(path, line.opacity(alpha * visible));
				}
			}
		}
		if let Some(path) = stroke_path(points, width) {
			window.paint_path(path, line.opacity(alpha));
		}
	}
	if let (Some((_, front)), Some((_, back))) = (strands.first(), strands.last()) {
		window.paint_layer(bounds, |window| {
			paint_bloom(ribbon, front, back, view, colors, window)
		});
	}
}

/// Paint light spilling round the ribbon where it turns edge-on (see [`bloom`]): a soft spot
/// halfway between the `front` and `back` strands every [`BLOOM_EVERY`] points, inside a
/// fainter, wider fringe leaning towards [`FRINGE_HUE`]. Laid over the strands, so the pinches
/// look brighter than the lines themselves.
fn paint_bloom(
	ribbon: Ribbon,
	front: &[Point<Pixels>],
	back: &[Point<Pixels>],
	view: View,
	colors: LinesColors,
	window: &mut Window,
) {
	// Without every point, the strands no longer line up point by point.
	if front.len() != POINTS || back.len() != POINTS {
		return;
	}
	let loud = 1.0 + BLOOM_LOUD * view.scene.energy;
	let fog = fog_alpha(ribbon.depth);
	let line = colors.line();
	let fringe = colors.fringe();
	for point in (0..POINTS).step_by(BLOOM_EVERY) {
		let along = SPAN * (2.0 * point as f32 / SEGMENTS as f32 - 1.0);
		let edge_on = 1.0 - twist_wave(ribbon, along, view.scene.time).abs();
		let strength = bloom(edge_on) * loud * fog;
		if strength <= 0.0 {
			continue;
		}
		let x = (f32::from(front[point].x) + f32::from(back[point].x)) / 2.0;
		let y = (f32::from(front[point].y) + f32::from(back[point].y)) / 2.0;
		let depth = strand_depth(ribbon, along, 0.0);
		let diameter = BLOOM_SIZE * view.camera.focal / depth;
		soft_spot(
			window,
			x,
			y,
			diameter * BLOOM_FRINGE,
			fringe.opacity(FRINGE_ALPHA * strength),
		);
		soft_spot(window, x, y, diameter, line.opacity(BLOOM_ALPHA * strength));
	}
}

/// How strongly light spills round the ribbon where it is `edge_on` (0 wide open to the
/// camera, 1 side-on): none until [`BLOOM_FROM`], rising smoothly to 1 side-on.
fn bloom(edge_on: f32) -> f32 {
	smoothstep(BLOOM_FROM, 1.0, edge_on)
}

/// A soft round blob of `color`, `diameter` pixels across, centred on `(x, y)`, fading out
/// towards its edge.
fn soft_spot(window: &mut Window, x: f32, y: f32, diameter: f32, color: Hsla) {
	let shadow = BoxShadow {
		color,
		offset: point(px(0.0), px(0.0)),
		blur_radius: px(diameter / 2.0),
		spread_radius: px(0.0),
	};
	window.paint_shadows(
		circle(x, y, diameter / 2.0),
		Corners::all(px(diameter / 4.0)),
		&[shadow],
	);
}

/// Paint the see-through surface between the ribbon's `front` and `back` strands, in
/// [`SHEET_PIECES`] pieces lit for how edge-on the ribbon is (see [`fresnel`]). Each piece is
/// a left-to-right gradient between the colors at its two borders (see [`piece_colors`]), so
/// neighbouring pieces meet in the same color and the light changes smoothly across the
/// ribbon instead of in steps. If some points were dropped (behind the camera), the strands no longer line up piece by
/// piece, so the surface is drawn in one evenly lit piece instead.
fn paint_sheet(
	ribbon: Ribbon,
	front: &[Point<Pixels>],
	back: &[Point<Pixels>],
	view: View,
	colors: LinesColors,
	window: &mut Window,
) {
	let fog = fog_alpha(ribbon.depth);
	if front.len() != POINTS || back.len() != POINTS {
		if let Some(sheet) = sheet_path(front, back) {
			window.paint_path(sheet, colors.sheet(0.5).opacity(SHEET_ALPHA * fog));
		}
		return;
	}
	for piece in 0..SHEET_PIECES {
		let (first, last) = piece_points(piece);
		let Some(sheet) = sheet_path(&front[first..=last], &back[first..=last]) else {
			continue;
		};
		let (left, right) = piece_colors(ribbon, piece, view.scene.time, colors, fog);
		// An angle of 90 runs the gradient to the right: the first color on the left.
		let gradient = linear_gradient(
			90.0,
			linear_color_stop(left, 0.0),
			linear_color_stop(right, 1.0),
		);
		window.paint_path(sheet, gradient);
	}
}

/// The first and last point (along each strand) of surface piece `piece`. Neighbouring pieces
/// share their border point.
fn piece_points(piece: usize) -> (usize, usize) {
	let per_piece = SEGMENTS / SHEET_PIECES;
	let first = piece * per_piece;
	(first, first + per_piece)
}

/// The color of surface piece `piece` of `ribbon` at its left and right border, at scene
/// `time`, behind `fog` (see [`fog_alpha`]).
fn piece_colors(
	ribbon: Ribbon,
	piece: usize,
	time: f32,
	colors: LinesColors,
	fog: f32,
) -> (Hsla, Hsla) {
	let (first, last) = piece_points(piece);
	let at = |point: usize| {
		let along = SPAN * (2.0 * point as f32 / SEGMENTS as f32 - 1.0);
		let edge_on = 1.0 - twist_wave(ribbon, along, time).abs();
		colors
			.sheet(edge_on)
			.opacity(SHEET_ALPHA * fog * fresnel(edge_on))
	};
	(at(first), at(last))
}

/// Where one strand of `ribbon` appears on screen, left to right: [`POINTS`] points (fewer if
/// some are behind the camera).
fn strand_points(ribbon: Ribbon, offset: f32, view: View) -> Vec<Point<Pixels>> {
	// Heights are shares of the half-height at the ribbon's depth (see `strand_height`).
	let half_height = TAN_HALF_VIEW * ribbon.depth;
	let swell = view.scene.swell();
	(0..POINTS)
		.filter_map(|i| {
			let along = SPAN * (2.0 * i as f32 / SEGMENTS as f32 - 1.0);
			let x = along * view.half_width * ribbon.depth;
			let ripple = if ribbon.springy {
				view.scene.ripple_at(i, offset)
			} else {
				0.0
			};
			let height = strand_height(ribbon, along, offset, view.scene.time, swell) + ripple;
			let y = height * half_height;
			let depth = strand_depth(ribbon, along, offset);
			let (sx, sy) = project(view.camera, x, y, depth)?;
			Some(point(px(sx), px(sy)))
		})
		.collect()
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
	// Building only fails for a broken shape; then there's nothing to draw.
	path.build().ok()
}

/// The filled surface between a ribbon's `front` and `back` strands: along the front from
/// left to right, then back along the back strand. Where the twist makes the two cross, the
/// outline crosses itself, and each part is still filled.
fn sheet_path(front: &[Point<Pixels>], back: &[Point<Pixels>]) -> Option<Path<Pixels>> {
	let (first, rest) = front.split_first()?;
	if back.is_empty() {
		return None;
	}
	let mut path = PathBuilder::fill();
	path.move_to(*first);
	for p in rest.iter().chain(back.iter().rev()) {
		path.line_to(*p);
	}
	path.close();
	path.build().ok()
}

/// Particle `i` for this frame, or `None` if it is behind the camera. Each particle gets its
/// own random place, depth and pace from its number (see [`unit()`]), drifts on the wind
/// (leaving one side, it comes back in on the other), sinks slowly and glints (see
/// [`particle_place`] and [`glint`]). It moves with scene time, so it freezes on pause like the
/// ribbon.
fn speck(i: usize, view: View) -> Option<Speck> {
	let time = view.scene.time;
	let (along, height, depth, brightness) = particle_place(i, time);
	let x = along * view.half_width * depth;
	let y = height * TAN_HALF_VIEW * depth;
	let (sx, sy) = project(view.camera, x, y, depth)?;
	Some(Speck {
		depth,
		x: sx,
		y: sy,
		diameter: PARTICLE_SIZE * NEAR_DEPTH / depth,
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

/// How visible a particle is at `phase` of its life (0 born, 1 gone): it fades in, shines in
/// the middle, and fades out.
fn life_envelope(phase: f32) -> f32 {
	(PI * phase).sin().max(0.0)
}

/// Where particle `i` is at scene `time`: how far along (-[`SPAN`] to [`SPAN`]), how high (a
/// share of the half-height at its depth), how deep, and how bright it is (0 to 1). Each life
/// rolls a new place, depth and pace, so a particle that fades out comes back somewhere new.
fn particle_place(i: usize, time: f32) -> (f32, f32, f32, f32) {
	let life = particle_life(i);
	// Each particle starts part-way through a life, so they don't all appear together.
	let lived = time + life * unit(0x4000_0000 ^ i as u32);
	let cycle = (lived / life).floor();
	let phase = lived / life - cycle;
	// A different set of random numbers for every particle and every life.
	let first_seed = (cycle as u32)
		.wrapping_mul(PARTICLES as u32)
		.wrapping_add(i as u32)
		.wrapping_mul(4);
	let random = |k: u32| unit(first_seed.wrapping_add(k));
	let depth = PARTICLE_NEAR + random(0) * (PARTICLE_FAR - PARTICLE_NEAR);
	let pace = 0.5 + random(2);
	let start = SPAN * (2.0 * random(1) - 1.0);
	// Thrown out in a cone around straight up: sideways a little, upwards always.
	let throw_up = THROW * (0.5 + 0.5 * random(4));
	let throw_side = THROW * 0.5 * (2.0 * random(5) - 1.0);
	// Every movement is a distance in the 3D world, so near particles move further on screen
	// than far ones (parallax).
	let near = nearness(depth);
	let age = phase * life;
	let born = time - age;
	let jiggle = |seed: u32| {
		let (slow, fast) = JIGGLE_RATE;
		let turn = TAU * random(seed);
		0.6 * (slow * time + turn).sin() + 0.4 * (fast * time + 2.0 * turn).sin()
	};
	let along = start
		+ near * pace * blown(born, time)
		+ near * throw_side * coasted(age)
		+ near * JIGGLE * jiggle(6);
	// Born low enough that the throw can't lift it out of the top, and high enough that it
	// can't sink out of the bottom before it dies.
	let rise = near * (throw_up / FRICTION + JIGGLE);
	let drop = near * (FALL_SPEED * life + JIGGLE);
	let lowest = -PARTICLE_HEIGHT + drop;
	let highest = PARTICLE_HEIGHT - rise;
	let birth_height = lowest + random(3) * (highest - lowest).max(0.0);
	let height = birth_height
		+ near * throw_up * coasted(age)
		+ near * fallen(age)
		+ near * JIGGLE * jiggle(7);
	(wrapped(along, SPAN), height, depth, life_envelope(phase))
}

/// How far the wind has carried a particle sideways from scene time `born` to `now`, at
/// average pace (share of the half-width): the wind's speed is [`WIND`] times
/// `1 + WIND_GUST * sin(WIND_RATE * t)`, added up over the time in between. Every particle
/// feels the same gusts at the same moment, so they move together like things in a breeze.
fn blown(born: f32, now: f32) -> f32 {
	let steady = now - born;
	let gusts = ((WIND_RATE * born).cos() - (WIND_RATE * now).cos()) / WIND_RATE;
	WIND * (steady + WIND_GUST * gusts)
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
/// on, dim) to 1 (face on, flashing). Each flake turns at its own steady speed from its own
/// starting angle. Facing is the cosine of its angle, raised to [`GLINT_SHARPNESS`] so it stays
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

/// The angle particle `i`'s flake has turned to at scene `time` (radians): each turns at its
/// own steady speed from its own starting angle.
fn flake_angle(i: usize, time: f32) -> f32 {
	let spin = GLINT_SPIN_MIN + unit(0x2000_0000 ^ i as u32) * (GLINT_SPIN_MAX - GLINT_SPIN_MIN);
	spin * time + TAU * unit(0x1000_0000 ^ i as u32)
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

/// Paint one particle as a soft, glowing dot (a blurred GPU shadow).
fn paint_speck(speck: Speck, colors: LinesColors, window: &mut Window) {
	let line = colors.flake(speck.shimmer, speck.glint);
	// The soft halo, swelling as the flake flashes, and spreading into a fainter blob the more
	// out of focus it is.
	let halo = speck.diameter * (1.0 + GLINT_SWELL * speck.glint);
	let blur = halo * (1.0 + BOKEH_BLUR * speck.defocus);
	let halo_alpha = between(HALO_ALPHA, speck.glint) * (1.0 - BOKEH_FADE * speck.defocus);
	let shadow = BoxShadow {
		color: line.opacity(speck.alpha * halo_alpha),
		offset: point(px(0.0), px(0.0)),
		blur_radius: px(blur),
		spread_radius: px(0.0),
	};
	window.paint_shadows(
		circle(speck.x, speck.y, halo),
		Corners::all(px(halo / 2.0)),
		&[shadow],
	);
	// The crisp core, so it reads as a point of light rather than a smudge. Out of focus there
	// is no sharp point, so the core fades away as the particle goes soft.
	let core = (speck.diameter * CORE_SHARE).max(MIN_CORE);
	let core_alpha = between(CORE_ALPHA, speck.glint) * (1.0 - speck.defocus);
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

	fn camera() -> Camera {
		Camera::for_band(0.0, 0.0, 800.0, 120.0)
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
	fn strands_stay_inside_the_band() {
		// Even at full swell, with the biggest ripple on top for springy ribbons.
		let ribbons = [LinesShape::OneRibbon, LinesShape::ThreeRibbons]
			.into_iter()
			.flat_map(|shape| shape.ribbons().iter().copied());
		for ribbon in ribbons {
			let ripple = if ribbon.springy { MAX_RIPPLE } else { 0.0 };
			for strand in 0..ribbon.strands {
				for step in 0..=200 {
					let along = SPAN * (step as f32 / 100.0 - 1.0);
					for time in [0.0, 1.3, 17.0, 250.0, 2_000.0] {
						let offset = strand_offset(strand, ribbon.strands);
						let h = strand_height(ribbon, along, offset, time, MAX_SWELL);
						assert!(h.abs() + ripple <= 1.0, "height {h} leaves the band");
					}
				}
			}
		}
	}

	#[test]
	fn wide_bands_keep_the_full_sway_and_narrow_ones_sway_less() {
		// A quarter of the way through a sway the camera is furthest to one side.
		let scene = LinesScene {
			time: TAU / SWAY_RATE / 4.0,
			..LinesScene::default()
		};
		let wide = View::for_band(0.0, 0.0, 2000.0, 300.0, scene);
		let narrow = View::for_band(0.0, 0.0, 300.0, 600.0, scene);
		assert!((wide.camera.x - SWAY).abs() < 1e-4);
		assert!(narrow.camera.x < SWAY / 2.0);
		assert!(narrow.camera.x / narrow.half_width <= MAX_SWAY_SHARE + 1e-4);
	}

	#[test]
	fn strand_ends_reach_past_both_edges_of_any_band() {
		// From a tall, narrow band to a short, wide one, over a whole sway of the camera, both
		// ends of every strand must be drawn outside the band, or the lines stop short of it.
		let mut worst = (f32::MAX, String::new());
		for (width, height) in [
			(300.0, 600.0),
			(656.0, 550.0),
			(800.0, 300.0),
			(2000.0, 120.0),
		] {
			for shape in [LinesShape::OneRibbon, LinesShape::ThreeRibbons] {
				for step in 0..120 {
					let scene = LinesScene {
						time: step as f32 * TAU / SWAY_RATE / 120.0,
						..LinesScene::default()
					};
					let view = View::for_band(0.0, 0.0, width, height, scene);
					for (r, ribbon) in shape.ribbons().iter().enumerate() {
						for strand in 0..ribbon.strands {
							let offset = strand_offset(strand, ribbon.strands);
							let points = strand_points(*ribbon, offset, view);
							let (Some(first), Some(last)) = (points.first(), points.last()) else {
								panic!("a strand with no points");
							};
							// How far past each edge the ends are, as a share of the width.
							let left = -f32::from(first.x) / width;
							let right = (f32::from(last.x) - width) / width;
							let margin = left.min(right);
							if margin < worst.0 {
								worst = (
									margin,
									format!(
										"{shape:?} ribbon {r} strand {strand} band {width}x{height} step {step} left {left:.3} right {right:.3}"
									),
								);
							}
						}
					}
				}
			}
		}
		assert!(worst.0 > 0.0, "a strand ends inside the band: {}", worst.1);
	}

	#[test]
	fn lines_has_one_ribbon_and_ribbons_three_nearest_first() {
		assert_eq!(LinesShape::OneRibbon.ribbons().len(), 1);
		let three = LinesShape::ThreeRibbons.ribbons();
		assert_eq!(three.len(), 3);
		// The painter draws them farthest first, so they must be listed nearest first.
		assert!(three.windows(2).all(|pair| pair[0].depth < pair[1].depth));
		// The three wave around their own heights: no sweeping path, no springs.
		assert!(three.iter().all(|ribbon| !ribbon.sweeps && !ribbon.springy));
		assert!(three[0].glows && !three[2].glows);
	}

	#[test]
	fn the_path_rises_from_left_to_right_in_an_s_curve() {
		let at = |share: f32| path_height(share * SPAN, 0.0);
		assert!(at(-1.0) < at(1.0), "rises to the right");
		// An S: below the straight line between the ends on the left half, above it on the right.
		assert!(at(-0.5) < -PATH_TILT * 0.5);
		assert!(at(0.5) > PATH_TILT * 0.5);
	}

	#[test]
	fn ripples_run_along_the_ribbon_and_die_away() {
		let mut scene = LinesScene::default();
		scene.nudge(32.0, NUDGE);
		for _ in 0..30 {
			scene.ripple_step(false);
		}
		// A quarter of a second later the ripple has spread to points well away from the nudge.
		assert!(scene.ripple[32].abs() > 0.0);
		assert!(scene.ripple[24].abs() > 1e-4 && scene.ripple[40].abs() > 1e-4);
		// With no more nudges, it dies away.
		for _ in 0..(20 * 120) {
			scene.ripple_step(false);
		}
		assert!(scene.ripple.iter().all(|r| r.abs() < 1e-3));
	}

	#[test]
	fn ripples_stay_within_their_limit_even_in_loud_music() {
		let mut scene = LinesScene::default();
		for _ in 0..(60 * 60) {
			scene.advance(Duration::from_millis(16), Transport::Playing, 1.0);
			assert!(scene.ripple.iter().all(|r| r.abs() <= MAX_RIPPLE));
		}
	}

	#[test]
	fn loud_music_nudges_the_strings_harder() {
		let mut quiet = LinesScene::default();
		let mut loud = LinesScene::default();
		let (mut quiet_motion, mut loud_motion) = (0.0, 0.0);
		for _ in 0..(30 * 60) {
			quiet.advance(Duration::from_millis(16), Transport::Playing, 0.0);
			loud.advance(Duration::from_millis(16), Transport::Playing, 1.0);
			quiet_motion += quiet.ripple.iter().map(|r| r.abs()).sum::<f32>();
			loud_motion += loud.ripple.iter().map(|r| r.abs()).sum::<f32>();
		}
		assert!(quiet_motion > 0.0, "quiet music still ripples a little");
		assert!(loud_motion > 1.5 * quiet_motion);
	}

	#[test]
	fn back_strands_follow_the_front_ones_a_moment_later() {
		let mut scene = LinesScene::default();
		scene.ripple[20] = 0.1;
		assert_eq!(scene.ripple_at(20, -0.5), 0.1);
		assert_eq!(scene.ripple_at(20 + RIPPLE_LAG as usize, 0.5), 0.1);
		// The ends never reach past the strand.
		assert_eq!(scene.ripple_at(0, 0.5), scene.ripple[0]);
	}

	#[test]
	fn strands_run_from_front_to_back() {
		for strands in [RIBBON.strands, RIBBONS[0].strands] {
			assert_eq!(strand_offset(0, strands), -0.5);
			assert_eq!(strand_offset(strands - 1, strands), 0.5);
		}
	}

	#[test]
	fn farther_strands_are_fainter_and_thinner() {
		assert!(fog_alpha(3.0) > fog_alpha(6.0));
		assert!(stroke_width(3.0) > stroke_width(6.0));
		assert!(stroke_width(1000.0) >= MIN_STROKE);
	}

	#[test]
	fn playing_moves_the_scene_on() {
		let mut scene = LinesScene::default();
		assert!(scene.advance(Duration::from_millis(100), Transport::Playing, 0.0));
		let first = scene.time;
		assert!(first > 0.0);
		scene.advance(Duration::from_millis(100), Transport::Playing, 0.0);
		assert!(scene.time > first);
	}

	#[test]
	fn playing_eases_up_to_full_speed() {
		let mut scene = LinesScene::default();
		scene.advance(START_TIME / 2, Transport::Playing, 0.0);
		assert!(scene.speed > 0.0 && scene.speed < 1.0);
		scene.advance(START_TIME, Transport::Playing, 0.0);
		assert_eq!(scene.speed, 1.0);
	}

	#[test]
	fn pausing_freezes_the_scene_and_stops_animating() {
		let mut scene = LinesScene::default();
		scene.advance(Duration::from_secs(1), Transport::Playing, 0.0);
		let before = scene;
		assert!(!scene.advance(Duration::from_secs(1), Transport::Paused, 0.0));
		assert_eq!(scene, before);
	}

	#[test]
	fn stopping_drifts_to_a_halt_then_stops_animating() {
		let mut scene = LinesScene::default();
		scene.advance(Duration::from_secs(1), Transport::Playing, 0.0);
		let before = scene.time;
		// Halfway through settling: still drifting.
		assert!(scene.advance(SETTLE_TIME / 2, Transport::Stopped, 0.0));
		assert!(scene.time > before);
		// Fully settled: no more frames needed, and time stands still.
		assert!(!scene.advance(SETTLE_TIME, Transport::Stopped, 0.0));
		let settled = scene.time;
		assert!(!scene.advance(Duration::from_secs(1), Transport::Stopped, 0.0));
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
	fn loud_music_swells_the_ribbons_and_speeds_them_up() {
		let mut quiet = LinesScene::default();
		let mut loud = LinesScene::default();
		for _ in 0..60 {
			quiet.advance(Duration::from_millis(16), Transport::Playing, 0.0);
			loud.advance(Duration::from_millis(16), Transport::Playing, 1.0);
		}
		assert!(loud.swell() > quiet.swell());
		assert!(loud.time > quiet.time);
	}

	#[test]
	fn after_a_stop_the_swell_fades_before_animation_ends() {
		let mut scene = LinesScene::default();
		scene.advance(Duration::from_secs(2), Transport::Playing, 1.0);
		let mut frames = 0;
		while scene.advance(Duration::from_millis(16), Transport::Stopped, 0.0) {
			frames += 1;
			assert!(frames < 1000, "never settled");
		}
		assert!(scene.energy <= SETTLED_ENERGY);
	}

	#[test]
	fn the_sway_slides_near_strands_further_than_far_ones() {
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
				let (along, height, depth, brightness) = particle_place(i, time);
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
	fn particles_range_from_in_front_of_the_ribbons_to_behind_them() {
		for ribbon in [RIBBON, RIBBONS[0], RIBBONS[1], RIBBONS[2]] {
			let nearest = strand_depth(ribbon, 0.0, -0.5).min(strand_depth(ribbon, SPAN, -0.5));
			let farthest = strand_depth(ribbon, -SPAN, 0.5);
			assert!(PARTICLE_NEAR < nearest && PARTICLE_FAR > farthest);
		}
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
	}

	#[test]
	fn a_particle_comes_back_somewhere_new_after_its_life() {
		for i in 0..PARTICLES {
			let life = particle_life(i);
			assert!((PARTICLE_LIFE_MIN..=PARTICLE_LIFE_MAX).contains(&life));
			let (_, _, depth, _) = particle_place(i, 1.0);
			let (_, _, next_depth, _) = particle_place(i, 1.0 + life);
			assert_ne!(
				depth, next_depth,
				"particle {i} came back in the same place"
			);
		}
	}

	#[test]
	fn the_surface_is_brightest_where_the_ribbon_is_edge_on() {
		assert!(fresnel(1.0) > fresnel(0.5));
		assert!(fresnel(0.5) > fresnel(0.0));
		assert!(fresnel(0.0) > 0.0);
	}

	#[test]
	fn light_spills_only_round_edge_on_pinches() {
		assert_eq!(bloom(0.0), 0.0);
		assert_eq!(bloom(BLOOM_FROM), 0.0);
		assert_eq!(bloom(1.0), 1.0);
		assert!(bloom(0.8) < bloom(0.9));
		assert!(bloom(0.9) < bloom(1.0));
	}

	#[test]
	fn the_fringe_leans_further_in_lines_own_colors() {
		let leans_by = |colors: LinesColors| {
			let (line, fringe) = (colors.line().to_rgb(), colors.fringe().to_rgb());
			(line.r - fringe.r).abs() + (line.g - fringe.g).abs() + (line.b - fringe.b).abs()
		};
		let classic = LinesColors::Classic {
			month: 1,
			daylight: 1.0,
		};
		// The same color as January's lines by day, so only the lean differs.
		let theme = LinesColors::Theme {
			band: hsla(0.0, 0.0, 0.1, 1.0),
			accent: classic.line(),
		};
		assert!(leans_by(classic) > 2.0 * leans_by(theme));
		assert!(leans_by(theme) > 0.0);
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
	fn edge_strands_are_bolder_than_inner_ones() {
		for strands in [RIBBON.strands, RIBBONS[0].strands] {
			let (edge_width, edge_alpha) = strand_emphasis(0, strands);
			let (inner_width, inner_alpha) = strand_emphasis(strands / 2, strands);
			assert!(edge_width > inner_width && edge_alpha > inner_alpha);
			assert_eq!(
				strand_emphasis(strands - 1, strands),
				strand_emphasis(0, strands)
			);
		}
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
	fn the_sheet_pieces_divide_the_strand_evenly() {
		assert_eq!(SEGMENTS % SHEET_PIECES, 0);
		assert_eq!(piece_points(0).0, 0);
		assert_eq!(piece_points(SHEET_PIECES - 1).1, SEGMENTS);
	}

	#[test]
	fn neighbouring_sheet_pieces_meet_in_the_same_color() {
		let colors = LinesColors::Classic {
			month: 12,
			daylight: 0.0,
		};
		for ribbon in [RIBBON, RIBBONS[0], RIBBONS[1], RIBBONS[2]] {
			for time in [0.0, 7.5, 90.0] {
				for piece in 0..SHEET_PIECES - 1 {
					let (_, right) = piece_colors(ribbon, piece, time, colors, 0.8);
					let (left, _) = piece_colors(ribbon, piece + 1, time, colors, 0.8);
					assert_eq!(
						right,
						left,
						"a step between pieces {piece} and {}",
						piece + 1
					);
				}
			}
		}
	}

	#[test]
	fn a_line_needs_at_least_two_points() {
		let p = point(px(1.0), px(2.0));
		assert!(stroke_path(&[], 1.0).is_none());
		assert!(stroke_path(&[p], 1.0).is_none());
		assert!(stroke_path(&[p, point(px(5.0), px(2.0))], 1.0).is_some());
	}

	#[test]
	fn ribbon_ends_bend_away_from_the_camera() {
		assert!(strand_depth(RIBBON, 1.5, 0.0) > strand_depth(RIBBON, 0.0, 0.0));
		assert!(strand_depth(RIBBON, -1.5, 0.0) > strand_depth(RIBBON, 0.0, 0.0));
		// The left end sweeps further off than the right.
		assert!(strand_depth(RIBBON, -1.5, 0.0) > strand_depth(RIBBON, 1.5, 0.0));
		// Nothing comes too close to draw.
		assert!(strand_depth(RIBBON, SPAN, -0.5) > NEAR_CLIP);
	}

	#[test]
	fn the_three_ribbons_bend_away_evenly_at_both_ends() {
		for ribbon in RIBBONS {
			let middle = strand_depth(ribbon, 0.0, 0.0);
			assert!(strand_depth(ribbon, 1.5, 0.0) > middle);
			assert_eq!(
				strand_depth(ribbon, -1.5, 0.0),
				strand_depth(ribbon, 1.5, 0.0)
			);
			assert!(strand_depth(ribbon, 0.0, -0.5) > NEAR_CLIP);
		}
	}
}
