//! The Lines visualizer: three ribbons of thin, glowing lines hanging in 3D space over a soft
//! gradient, seen through a perspective camera.
//!
//! The idea comes from the PS3's menu background wave, which is built from layered sets of
//! lines with glowing edges over a colour gradient. Only that idea is borrowed: none of Sony's
//! code, shaders or settings are used, and the shapes, numbers and colours here are our own.
//!
//! **How the 3D works.** GPUI draws flat shapes; it has no 3D engine. So the scene is kept in
//! 3D here, and every frame each point on each line is *projected*: moved to where it would
//! appear on screen for a camera looking into the band (farther things shrink towards the
//! middle). The projected lines are then drawn as smooth GPU paths, farthest first, so nearer
//! lines cover farther ones (the "painter's algorithm"). Only a few hundred points are worked
//! out per frame; the GPU still does all the drawing.
//!
//! **The scene.** Each ribbon is a bundle of [`STRANDS`] lines running left to right. The
//! strands sit one behind the other, a little apart in depth, and a slow *twist* lifts the
//! back strands while it lowers the front ones (and the other way round further along), so
//! the bundle fans open and pinches shut like a turning ribbon. Each ribbon also bends away
//! from the camera towards its ends. Farther lines are drawn thinner and fainter, like fog.
//! Between its front and back strands, each ribbon has a faint see-through surface, and the
//! two nearer ribbons' strands glow (wider, fainter copies of each line drawn underneath).
//! Soft particles drift slowly among the ribbons, slotted in between them by depth so they
//! pass behind the nearer ribbons and in front of the farther ones.
//!
//! **Finishing touches**, again ideas only, suggested by the names of the PS3 scene's parts:
//! - *Edge-on glow* (like a Fresnel effect, where a surface seen side-on reflects more light):
//!   a ribbon's surface is brighter where it twists to face the camera edge-on, which is where
//!   its strands pinch together (see [`fresnel`]).
//! - *Sheen*: in Lines' own colours, the surface's colour also shifts a little as it turns,
//!   like the shimmer on a soap bubble.
//! - *Edge lines*: each ribbon's front and back strands are drawn bolder than the ones inside.
//! - *A colour for every month*: Lines' own colours change with the calendar month (see
//!   [`MONTH_HUES`]).
//! - *Particles with a life*: each particle fades in, drifts for a while, fades out, and comes
//!   back somewhere new. Each is a slowly turning flake of glitter: dim for most of its turn,
//!   it flashes for a moment as it faces the light (see [`glint`]).
//! - *Depth of field*: particles range from just in front of the camera to far behind the last
//!   ribbon. Like a camera lens focused on the middle ribbon, those near the focus are crisp
//!   points and the rest go soft, the nearest becoming large out-of-focus blobs (see
//!   [`defocus`]). Near particles also drift past faster than far ones, as they would in life.
//!
//! **The music.** The louder the music, the higher the ribbons swell and the faster they flow.
//! Loudness is measured as RMS (the average strength of the newest samples, see [`loudness`]),
//! turned into a level from 0 to 1 (see [`level`]), then smoothed into the scene's *energy*:
//! it rises quickly when the music gets louder and falls slowly when it gets quieter, so the
//! ribbons breathe with the music instead of jittering with every drum hit.
//!
//! Lines draws in its own colours (a dark night in the month's colour with pale lines); Theme
//! Lines takes the theme's band and accent colours instead, and Dynamic Lines the playing
//! track's cover colours (see [`LinesColours`]).

use std::f32::consts::{PI, TAU};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::lava_lamp::mix;
use crate::state::Transport;

use gpui::{
	Bounds, BoxShadow, ContentMask, Corners, Hsla, Path, PathBuilder, Pixels, Point, Window, fill,
	hsla, linear_color_stop, linear_gradient, point, px, size,
};

/// Lines (strands) per ribbon.
const STRANDS: usize = 6;
/// Straight pieces each strand is drawn with. More is smoother but costs more to draw.
const SEGMENTS: usize = 64;
/// How far a ribbon's strands are spread in depth, front to back (world units).
const RIBBON_DEPTH: f32 = 1.0;
/// How far to each side a strand reaches, as a share of the band's half-width at the ribbon's
/// depth. Above 1, so the ends stay off-screen even where the ribbon bends away.
const SPAN: f32 = 1.7;
/// How much a ribbon bends away from the camera towards its ends (world units at the very end).
const BEND: f32 = 0.35;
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
/// The glow under each strand of the nearer ribbons: extra, wider copies of the line, each as
/// `(how many times the line's width, how visible)`. Together they look like light bleeding
/// from the line.
const GLOW_PASSES: [(f32, f32); 2] = [(5.0, 0.06), (2.5, 0.15)];
/// Only ribbons nearer than this glow: the far one is faint in the fog anyway, and skipping
/// it saves a third of the drawing.
const GLOW_DEPTH: f32 = 5.0;
/// How visible a ribbon's see-through surface is, before fog.
const SHEET_ALPHA: f32 = 0.08;
/// The see-through surface is drawn in this many pieces across the band, each shaded from how
/// edge-on the ribbon is at its left border to how edge-on it is at its right. Must divide
/// [`SEGMENTS`] evenly.
const SHEET_PIECES: usize = 64;
/// How bright the surface is where the ribbon is wide open to the camera, and how much
/// brighter it gets where it is fully edge-on (times [`SHEET_ALPHA`]).
const FRESNEL_BASE: f32 = 0.35;
const FRESNEL_PEAK: f32 = 2.4;
/// How far the surface's colour shifts as the ribbon turns (degrees round the colour wheel,
/// in Lines' own colours only).
const SHEEN: f32 = 30.0;
/// Each ribbon's front and back strands are this many times wider than the inner ones, and the
/// inner ones this visible compared with the edges.
const EDGE_WIDTH: f32 = 1.4;
const INNER_ALPHA: f32 = 0.7;
/// Lines' own colours: the hue (degrees round the colour wheel, 0 red, 120 green, 240 blue)
/// of each month's background, January first. Our own picks, one mood per month.
const MONTH_HUES: [f32; 12] = [
	210.0, 250.0, 170.0, 135.0, 90.0, 45.0, 190.0, 25.0, 280.0, 12.0, 330.0, 222.0,
];
/// How many particles float among the ribbons.
const PARTICLES: usize = 40;
/// The nearest and farthest a particle can be (world units): from in front of the nearest
/// ribbon to behind the farthest.
const PARTICLE_NEAR: f32 = 1.2;
const PARTICLE_FAR: f32 = 9.0;
// Checked when the program is built: the nearest particles must stay in front of the point
// where things are too close to draw (see `NEAR_CLIP`).
const _: () = assert!(PARTICLE_NEAR > NEAR_CLIP);
/// Depth of field: the distance the "lens" is focused at (the middle ribbon), and how far in
/// front of and behind it a particle has to be to go fully out of focus. Focus falls off
/// faster towards the camera, as it does with a real lens.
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
/// How fast particles drift sideways (share of the band's half-width per second, at average
/// pace).
const PARTICLE_DRIFT: f32 = 0.04;
/// How far up and down particles are spread, and how far each bobs (shares of the half-height).
const PARTICLE_HEIGHT: f32 = 0.8;
const PARTICLE_BOB: f32 = 0.06;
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

/// One ribbon's fixed shape. Heights are shares of the band's half-height at the ribbon's
/// depth: 0 is the middle of the band, 1 its top edge, -1 its bottom edge.
#[derive(Debug, Clone, Copy)]
struct Ribbon {
	/// How far from the camera the middle of the ribbon is (world units).
	depth: f32,
	/// The height the ribbon waves around.
	base: f32,
	/// How high its waves reach above and below `base`.
	amplitude: f32,
	/// How much the twist spreads the front and back strands apart.
	twist: f32,
	/// Shifts this ribbon's waves along, so the three don't move in step.
	phase: f32,
}

/// The three ribbons, nearest first. (Our own numbers, picked by eye.)
const RIBBONS: [Ribbon; 3] = [
	Ribbon {
		depth: 3.0,
		base: -0.2,
		amplitude: 0.3,
		twist: 0.5,
		phase: 0.0,
	},
	Ribbon {
		depth: 4.5,
		base: 0.05,
		amplitude: 0.28,
		twist: 0.6,
		phase: 2.1,
	},
	Ribbon {
		depth: 6.5,
		base: -0.05,
		amplitude: 0.22,
		twist: 0.7,
		phase: 4.4,
	},
];

/// The colours Lines is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinesColours {
	/// Lines' own colours: a dark night in the colour of `month` (1 to 12, see
	/// [`MONTH_HUES`]) with pale lines of a nearby shade.
	Classic { month: u8 },
	/// Theme Lines: the theme's band colour behind, its accent colour for the lines.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Lines: colours from the playing track's cover. `background` fills the band,
	/// `line` draws the lines, and `sheen` (a third cover colour, if it has one) lights the
	/// ribbons' surfaces where they turn edge-on and the glow rising from the bottom.
	Dynamic {
		background: Hsla,
		line: Hsla,
		sheen: Option<Hsla>,
	},
}

impl LinesColours {
	/// The flat colour filling the band.
	fn background(self) -> Hsla {
		match self {
			LinesColours::Classic { month } => hsla(hue(month_hue(month)), 0.65, 0.07, 1.0),
			LinesColours::Theme { band, .. } => band,
			LinesColours::Dynamic { background, .. } => background,
		}
	}

	/// The soft glow rising from the bottom of the band over the background.
	fn glow(self) -> Hsla {
		match self {
			LinesColours::Classic { month } => hsla(hue(month_hue(month) - 17.0), 0.8, 0.45, 0.45),
			LinesColours::Theme { accent, .. } => accent.opacity(0.2),
			LinesColours::Dynamic { line, sheen, .. } => sheen.unwrap_or(line).opacity(0.25),
		}
	}

	/// The lines.
	fn line(self) -> Hsla {
		match self {
			LinesColours::Classic { month } => hsla(hue(month_hue(month) - 27.0), 0.7, 0.88, 1.0),
			LinesColours::Theme { accent, .. } => accent,
			LinesColours::Dynamic { line, .. } => line,
		}
	}

	/// The see-through surface where the ribbon is `edge_on` (0 wide open to the camera, 1
	/// side-on): the line colour, with a sheen in Lines' own colours, and in Dynamic Lines
	/// turning into the cover's sheen colour as the ribbon turns edge-on.
	fn sheet(self, edge_on: f32) -> Hsla {
		match self {
			LinesColours::Classic { month } => {
				let shift = SHEEN * (edge_on - 0.5);
				hsla(hue(month_hue(month) - 27.0 + shift), 0.7, 0.88, 1.0)
			}
			LinesColours::Theme { accent, .. } => accent,
			LinesColours::Dynamic { line, sheen, .. } => match sheen {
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

/// `degrees` round the colour wheel as GPUI's hue, from 0 to 1.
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
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LinesScene {
	/// Scene time in seconds, which drives the waves and the camera's sway. It only runs while
	/// the ribbons move, so pausing and resuming carries on from the same picture.
	time: f32,
	/// How fast scene time runs, from 0 (still) to 1 (full speed).
	speed: f32,
	/// How loud the music has been lately, smoothed, from 0 to 1 (see the module notes).
	energy: f32,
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
		self.time += elapsed.as_secs_f32() * self.speed * speedup;
		transport == Transport::Playing || self.speed > 0.0 || self.energy > SETTLED_ENERGY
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
/// Two waves travelling in opposite directions make the main shape; a third, slower one is the
/// twist, which lifts the back strands and lowers the front ones (or the other way round).
/// `swell` scales the main waves (see [`LinesScene::swell`]); the twist stays the same.
fn strand_height(ribbon: Ribbon, along: f32, offset: f32, time: f32, swell: f32) -> f32 {
	let p = ribbon.phase;
	let main = 0.6 * (1.3 * along + 0.40 * time + p).sin()
		+ 0.4 * (2.9 * along - 0.27 * time + 1.7 * p).sin();
	let twist = twist_wave(ribbon, along, time);
	ribbon.base + ribbon.amplitude * swell * main + ribbon.twist * twist * offset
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

/// How a strand stands out in its ribbon: `(times the width, times the visibility)`. The
/// front and back strands are the ribbon's edges and are drawn bolder.
fn strand_emphasis(strand: usize) -> (f32, f32) {
	if strand == 0 || strand == STRANDS - 1 {
		(EDGE_WIDTH, 1.0)
	} else {
		(1.0, INNER_ALPHA)
	}
}

/// How far from the camera a strand's point is: the ribbon's depth, the strand's place in the
/// bundle, and the bend that carries the ends away from the camera.
fn strand_depth(ribbon: Ribbon, along: f32, offset: f32) -> f32 {
	ribbon.depth + offset * RIBBON_DEPTH + BEND * along * along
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

/// A strand's place in the bundle, from -0.5 (front) to 0.5 (back).
fn strand_offset(strand: usize) -> f32 {
	strand as f32 / (STRANDS - 1) as f32 - 0.5
}

/// What every part of the picture needs to place itself: the camera, the band's half-width
/// (world units, one unit from the camera) and where the scene is in its movement.
#[derive(Debug, Clone, Copy)]
struct View {
	camera: Camera,
	half_width: f32,
	scene: LinesScene,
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
	/// How out of focus it is (0 sharp to 1 fully soft, see [`defocus`]).
	defocus: f32,
}

/// Paint `scene` into `bounds` in `colours`: the background and its glow, then the ribbons
/// farthest first, with the particles slotted in between them by depth.
pub fn paint_lines(
	bounds: Bounds<Pixels>,
	scene: LinesScene,
	colours: LinesColours,
	window: &mut Window,
) {
	window.paint_quad(fill(bounds, colours.background()));
	// An angle of 0 runs the gradient upwards: the first colour at the bottom.
	let glow = colours.glow();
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
	let camera = Camera {
		x: SWAY * (SWAY_RATE * scene.time).sin(),
		..Camera::for_band(
			f32::from(bounds.origin.x),
			f32::from(bounds.origin.y),
			width,
			height,
		)
	};
	let view = View {
		camera,
		// Half the band's width in world units at one unit away from the camera.
		half_width: width / 2.0 / camera.focal,
		scene,
	};
	// Farthest first, like everything else.
	let mut specks: Vec<Speck> = (0..PARTICLES).filter_map(|i| speck(i, view)).collect();
	specks.sort_by(|a, b| b.depth.total_cmp(&a.depth));
	let mut specks = specks.into_iter().peekable();
	// Paths can reach outside the band (the ends are off-screen), so clip them to it.
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		for ribbon in RIBBONS.iter().rev() {
			// Particles behind this ribbon go first, so the ribbon passes in front of them.
			while let Some(speck) = specks.next_if(|s| s.depth > ribbon.depth) {
				paint_speck(speck, colours, window);
			}
			paint_ribbon(*ribbon, view, colours, window);
		}
		for speck in specks {
			paint_speck(speck, colours, window);
		}
	});
}

/// Paint one ribbon: its see-through sheet, then its strands back to front, the nearer
/// ribbons' strands each with a soft glow underneath.
fn paint_ribbon(ribbon: Ribbon, view: View, colours: LinesColours, window: &mut Window) {
	let strands: Vec<(f32, Vec<Point<Pixels>>)> = (0..STRANDS)
		.map(|strand| {
			let offset = strand_offset(strand);
			(offset, strand_points(ribbon, offset, view))
		})
		.collect();
	if let (Some((_, front)), Some((_, back))) = (strands.first(), strands.last()) {
		paint_sheet(ribbon, front, back, view, colours, window);
	}
	let line = colours.line();
	let glows = ribbon.depth < GLOW_DEPTH;
	for (strand, (offset, points)) in strands.iter().enumerate().rev() {
		let depth = strand_depth(ribbon, 0.0, *offset);
		let (wider, visible) = strand_emphasis(strand);
		let width = stroke_width(depth) * wider;
		let alpha = fog_alpha(depth) * visible;
		if glows {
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
}

/// Paint the see-through surface between a ribbon's `front` and `back` strands, in
/// [`SHEET_PIECES`] pieces lit for how edge-on the ribbon is (see [`fresnel`]). Each piece is
/// a left-to-right gradient between the colours at its two borders (see [`piece_colours`]), so
/// neighbouring pieces meet in the same colour and the light changes smoothly across the
/// ribbon instead of in steps. If some points were dropped (behind the camera), the strands no longer line up piece by
/// piece, so the surface is drawn in one evenly lit piece instead.
fn paint_sheet(
	ribbon: Ribbon,
	front: &[Point<Pixels>],
	back: &[Point<Pixels>],
	view: View,
	colours: LinesColours,
	window: &mut Window,
) {
	let fog = fog_alpha(ribbon.depth);
	if front.len() != SEGMENTS + 1 || back.len() != SEGMENTS + 1 {
		if let Some(sheet) = sheet_path(front, back) {
			window.paint_path(sheet, colours.sheet(0.5).opacity(SHEET_ALPHA * fog));
		}
		return;
	}
	for piece in 0..SHEET_PIECES {
		let (first, last) = piece_points(piece);
		let Some(sheet) = sheet_path(&front[first..=last], &back[first..=last]) else {
			continue;
		};
		let (left, right) = piece_colours(ribbon, piece, view.scene.time, colours, fog);
		// An angle of 90 runs the gradient to the right: the first colour on the left.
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

/// The colour of surface piece `piece` of `ribbon` at its left and right border, at scene
/// `time`, behind `fog` (see [`fog_alpha`]).
fn piece_colours(
	ribbon: Ribbon,
	piece: usize,
	time: f32,
	colours: LinesColours,
	fog: f32,
) -> (Hsla, Hsla) {
	let (first, last) = piece_points(piece);
	let at = |point: usize| {
		let along = SPAN * (2.0 * point as f32 / SEGMENTS as f32 - 1.0);
		let edge_on = 1.0 - twist_wave(ribbon, along, time).abs();
		colours
			.sheet(edge_on)
			.opacity(SHEET_ALPHA * fog * fresnel(edge_on))
	};
	(at(first), at(last))
}

/// Where one strand of `ribbon` appears on screen, left to right: [`SEGMENTS`] + 1 points
/// (fewer if some are behind the camera).
fn strand_points(ribbon: Ribbon, offset: f32, view: View) -> Vec<Point<Pixels>> {
	// Heights are shares of the half-height at the ribbon's depth (see `strand_height`).
	let half_height = TAN_HALF_VIEW * ribbon.depth;
	let swell = view.scene.swell();
	(0..=SEGMENTS)
		.filter_map(|i| {
			let along = SPAN * (2.0 * i as f32 / SEGMENTS as f32 - 1.0);
			let x = along * view.half_width * ribbon.depth;
			let y = strand_height(ribbon, along, offset, view.scene.time, swell) * half_height;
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
/// own fixed random place, depth and pace from its number (see [`unit`]), drifts slowly to the
/// right (coming back in on the left), bobs a little and glints (see [`glint`]). It moves with scene time,
/// so it freezes on pause like the ribbons.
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
	// Drift and bob are distances in the 3D world, so near particles slide and bob further on
	// screen than far ones (parallax).
	let near = nearness(depth);
	let along = wrapped(start + phase * life * PARTICLE_DRIFT * pace * near, SPAN);
	let bob = PARTICLE_BOB * near * (0.6 * time + TAU * random(2)).sin();
	let height = PARTICLE_HEIGHT * (2.0 * random(3) - 1.0) + bob;
	(along, height, depth, life_envelope(phase))
}

/// How directly particle `i`'s flake of glitter faces the light at scene `time`, from 0 (edge
/// on, dim) to 1 (face on, flashing). Each flake turns at its own steady speed from its own
/// starting angle. Facing is the cosine of its angle, raised to [`GLINT_SHARPNESS`] so it stays
/// near 0 for most of the turn and spikes briefly to 1: the moment glitter catches the light.
fn glint(i: usize, time: f32) -> f32 {
	let spin = GLINT_SPIN_MIN + unit(0x2000_0000 ^ i as u32) * (GLINT_SPIN_MAX - GLINT_SPIN_MIN);
	let angle = spin * time + TAU * unit(0x1000_0000 ^ i as u32);
	angle.cos().abs().powi(GLINT_SHARPNESS)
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

/// Paint one particle as a soft, glowing dot (a blurred GPU shadow, as Album Art uses).
fn paint_speck(speck: Speck, colours: LinesColours, window: &mut Window) {
	let line = colours.line();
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
	let colour = line.opacity(speck.alpha * core_alpha);
	window.paint_quad(fill(circle(speck.x, speck.y, core), colour).corner_radii(px(core / 2.0)));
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
		for ribbon in RIBBONS {
			for strand in 0..STRANDS {
				for step in 0..=200 {
					let along = SPAN * (step as f32 / 100.0 - 1.0);
					for time in [0.0, 1.3, 17.0, 250.0] {
						let offset = strand_offset(strand);
						let h = strand_height(ribbon, along, offset, time, MAX_SWELL);
						assert!(h.abs() <= 1.0, "height {h} leaves the band");
					}
				}
			}
		}
	}

	#[test]
	fn strands_run_from_front_to_back() {
		assert_eq!(strand_offset(0), -0.5);
		assert_eq!(strand_offset(STRANDS - 1), 0.5);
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
	fn the_sway_slides_near_ribbons_further_than_far_ones() {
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
		let nearest = RIBBONS.iter().map(|r| r.depth).fold(f32::MAX, f32::min);
		let farthest = RIBBONS.iter().map(|r| r.depth).fold(0.0, f32::max);
		assert!(PARTICLE_NEAR < nearest && PARTICLE_FAR > farthest);
	}

	#[test]
	fn near_particles_drift_past_faster_than_far_ones() {
		assert!(nearness(PARTICLE_NEAR) > nearness(FOCUS_DEPTH));
		assert!(nearness(FOCUS_DEPTH) > nearness(PARTICLE_FAR));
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
	fn the_sheen_shifts_lines_own_colours_but_not_the_themes() {
		let classic = LinesColours::Classic { month: 12 };
		assert_ne!(classic.sheet(0.0).h, classic.sheet(1.0).h);
		let accent = hsla(0.3, 0.5, 0.5, 1.0);
		let theme = LinesColours::Theme {
			band: hsla(0.0, 0.0, 0.1, 1.0),
			accent,
		};
		assert_eq!(theme.sheet(0.0), accent);
		assert_eq!(theme.sheet(1.0), accent);
	}

	#[test]
	fn dynamic_surfaces_turn_into_the_sheen_colour_when_edge_on() {
		let line = hsla(0.0, 0.8, 0.5, 1.0);
		let sheen = hsla(0.6, 0.8, 0.5, 1.0);
		let colours = LinesColours::Dynamic {
			background: hsla(0.0, 0.0, 0.1, 1.0),
			line,
			sheen: Some(sheen),
		};
		let open = colours.sheet(0.0).to_rgb();
		let side_on = colours.sheet(1.0).to_rgb();
		assert!((open.r - line.to_rgb().r).abs() < 1e-3);
		assert!((side_on.b - sheen.to_rgb().b).abs() < 1e-3);
		assert_eq!(colours.line(), line);
	}

	#[test]
	fn a_cover_without_a_sheen_colour_keeps_one_colour() {
		let line = hsla(0.3, 0.8, 0.5, 1.0);
		let colours = LinesColours::Dynamic {
			background: hsla(0.0, 0.0, 0.1, 1.0),
			line,
			sheen: None,
		};
		assert_eq!(colours.sheet(0.0), line);
		assert_eq!(colours.sheet(1.0), line);
		assert_eq!(colours.glow(), line.opacity(0.25));
	}

	#[test]
	fn edge_strands_are_bolder_than_inner_ones() {
		let (edge_width, edge_alpha) = strand_emphasis(0);
		let (inner_width, inner_alpha) = strand_emphasis(STRANDS / 2);
		assert!(edge_width > inner_width && edge_alpha > inner_alpha);
		assert_eq!(strand_emphasis(STRANDS - 1), strand_emphasis(0));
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
	fn every_month_has_its_own_colour_and_bad_months_are_safe() {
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
	fn neighbouring_sheet_pieces_meet_in_the_same_colour() {
		let colours = LinesColours::Classic { month: 12 };
		for ribbon in RIBBONS {
			for time in [0.0, 7.5, 90.0] {
				for piece in 0..SHEET_PIECES - 1 {
					let (_, right) = piece_colours(ribbon, piece, time, colours, 0.8);
					let (left, _) = piece_colours(ribbon, piece + 1, time, colours, 0.8);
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
		let ribbon = RIBBONS[0];
		assert!(strand_depth(ribbon, 1.5, 0.0) > strand_depth(ribbon, 0.0, 0.0));
	}
}
