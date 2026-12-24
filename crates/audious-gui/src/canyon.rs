//! The Canyon visualizer: a flight over a dreamlike land that the music builds. A glowing line of
//! light is the edge where it does so. The land rolls by in *scenes*:
//! a canyon at dusk, then dozens more canyons and valleys (see [`crate::canyon_scenes`]).
//!
//! The idea comes from the PS3's Canyon music visualizer. Its scene files describe land made
//! strip by strip ahead of the camera and colored by its height, a glowing line across it, fog,
//! echoes left by blending in earlier frames, and dozens of presets, each with its own camera,
//! land and colors. Only those ideas are borrowed: none of Sony's code, shaders or settings are
//! used, and the shapes, numbers and colors here are our own.
//!
//! **How the 3D works.** The ground is a grid of heights: rows across the flight,
//! [`ROW_SPACING`] apart, fixed in the world, so they slide towards the camera as it flies. Each
//! frame every point is placed where a camera would see it (see [`Camera::place`]). The camera
//! always looks level and straight ahead; to look down, or off to one side, the picture is
//! *shifted* instead of the camera turned, as photographers do with buildings. So a row is
//! always seen square on, and a height in it is always the same distance up the screen.
//!
//! **The ground.** That makes the drawing simple. Each row is one smooth ribbon, from its own
//! curve down to the next row's (see [`ribbon`]), with colors running up it from the floor to
//! the peaks (see [`Palette`]). Rows are drawn farthest first (the "painter's algorithm"), so
//! nearer ground covers farther ground. On top of that:
//! - *Fog*: farther rows fade into the sky's color at the horizon, where the land comes into view.
//! - *Mist*: low ground takes on a mist's color with distance; the walls rise clear of it.
//! - *Shade*: the nearest rows are darker, which leads the eye into the picture, and each row is
//!   a touch lighter or darker than the next, like layers of rock.
//! - *Ridge lines*: every other row has a thin line along its top.
//!
//! A row's land never changes shape once the line of light has passed over it, so its heights are
//! worked out only once (see [`GroundCache`]).
//!
//! **The music** shows in three ways:
//! - *The land*: beyond the line it is quiet, with only its own walls and low hills, because its
//!   music hasn't been heard yet. At the line it takes the shape of the music heard at that moment,
//!   the bass lifting the middle and the treble the sides, and keeps that shape for good (see
//!   [`CanyonScene::music_in`]). So the land between the line and the camera is a record of the
//!   last few seconds. A band is measured against its own recent average (see [`band_height`]),
//!   so quiet songs move as much as loud ones.
//! - *The line of light* is the crest of that growing land, [`LINE_AHEAD`] in front of the camera.
//!   The ridges it leaves behind still glow, and cool as they roll nearer.
//! - *Pulses*: each bass beat sends a wave of light from the line down the land towards the
//!   camera (see [`CanyonScene::pulse`]).
//!
//! Louder music also flies faster.
//!
//! **Scenes.** Each scene has its own land and camera (see [`Land`]) and, in Canyon, its own
//! colors. They are fixed to places along the flight (see [`Tour`]), so the next scene is seen
//! coming at the far end and rolls in smoothly. Theme Canyon keeps the theme's colors through
//! every scene, and Dynamic Canyon the playing track's cover colors (see [`CanyonColors`]).

use std::collections::HashMap;
use std::time::Duration;

use crate::canyon_scenes::{Land, Leg, Palette, Tour};
use crate::lava_lamp::mix;
use crate::lines::{eased, followed, unit};
use crate::state::Transport;

use gpui::{
	Bounds, BoxShadow, ContentMask, Corners, Hsla, Path, PathBuilder, Pixels, Point, Window, fill,
	linear_color_stop, linear_gradient, point, px, size,
};

/// How far apart the rows of ground are, front to back (world units).
const ROW_SPACING: f32 = 1.25;
/// How many rows are drawn, so how far the camera sees (`ROWS * ROW_SPACING` world units).
const ROWS: usize = 72;
/// How far ahead the land ends, and new rows are born (world units).
const VIEW_DISTANCE: f32 = ROWS as f32 * ROW_SPACING;
/// Rows nearer than this (world units) are not drawn: they would blow up to huge sizes.
const NEAR_CLIP: f32 = 1.0;
/// How far apart the points along a row are at their closest (world units). A very wide band
/// spaces them further apart (see [`FAR_COLUMNS`]).
const COLUMN_SPACING: f32 = 1.0;
/// About the most points the farthest row (the widest) may have. The points are spaced the same
/// in every row, so the land never changes shape as it comes nearer; a very wide band spaces
/// them further apart instead (see [`column_step`]).
const FAR_COLUMNS: f32 = 300.0;
/// Half the camera's view from top to bottom, as the tangent of the angle (about 25 degrees).
const TAN_HALF_VIEW: f32 = 0.466;
/// The camera sees at least this much from side to side (half its view, as the tangent of the
/// angle), so both walls of a canyon fit in a tall, narrow band. A band too narrow for that is
/// framed in its own way (see [`Framing`]).
const MIN_TAN_ACROSS: f32 = 0.55;
/// How a tall band is filled, as powers of how much it had to be zoomed out: how much taller the
/// land is drawn, and how much higher the camera flies to look down the valley.
const TALL_LAND: f32 = 0.5;
const TALL_CAMERA: f32 = 0.35;
/// In a band that had to be zoomed out by this much or more, the horizon is no farther down than
/// `TALL_HORIZON` (a share of its height), so it isn't mostly sky.
const TALLEST: f32 = 2.5;
const TALL_HORIZON: f32 = 0.2;
/// The camera flies over the middle of the valley this far ahead (world units), and turns to
/// look at the middle [`LOOK_AHEAD`] further on, so the valley stays in view through its bends.
const STEER_AHEAD: f32 = 4.0;
const LOOK_AHEAD: f32 = 30.0;
/// How far the camera turns towards the valley ahead (1 is all the way), and how far it leans
/// into the bend while it does.
const TURN: f32 = 0.8;
const LEAN: f32 = 0.1;
/// The camera's height and framing suit the land this far ahead (world units), about the middle
/// of the picture.
const FRAMED_AHEAD: f32 = 18.0;
/// How fast the camera flies at full speed with no music (world units per second).
const FLIGHT_SPEED: f32 = 7.5;
/// How much faster it flies at full energy: 0.6 is 60% faster.
const MAX_SPEEDUP: f32 = 0.6;
/// How long the flight takes to reach full speed after play is pressed, and to drift to a halt
/// after a stop. (Pausing freezes it at once.)
const START_TIME: Duration = Duration::from_millis(800);
const SETTLE_TIME: Duration = Duration::from_millis(2000);
/// Once stopped, the scene keeps animating until the energy has faded below this.
const SETTLED_ENERGY: f32 = 0.01;
/// How far the valley winds to each side (world units).
const MEANDER: f32 = 8.0;
/// How tall the land's own hills are (times [`Land::hills`]). They stay low, so that what moves the
/// line of light is the music and not the hills passing under it.
const OWN_HILLS: f32 = 0.6;
/// How far the music lifts the ground where its band is at its loudest (world units).
const SPECTRUM_LIFT: f32 = 6.5;
/// How far the land beyond the walls rises above them at most, as a share of their height.
const BEYOND: f32 = 0.3;
/// How far each wall wanders in and out on its own, as a share of the valley's half-width: in
/// long sweeps, and in shorter spurs and bays.
const SWEEP: f32 = 0.26;
const SPURS: f32 = 0.12;
/// How deep the gullies cut into the walls at most (a share of the walls' height).
const GULLIES: f32 = 0.35;
/// The walls step down in ledges about this far apart (world units), and how marked the ledges are
/// at most (0 is a smooth slope, 1 is steps).
const LEDGE_HEIGHT: f32 = 4.6;
const LEDGES: f32 = 0.8;
/// How long the growing land takes to rise and to sink with the music, about two thirds of the way.
///
/// Rising is quick, so the line jumps with the beat; [`PICTURE_LEAD`] makes up for the little time it
/// does take. Sinking takes a few rows, so a beat leaves a hill that tapers off and not a slab.
const LAND_RISE: Duration = Duration::from_millis(20);
const LAND_FALL: Duration = Duration::from_millis(300);
/// How far ahead of what is heard the music is measured. Measuring it, the line's rise and the
/// screen take about this long, so the line jumps just as the beat is heard.
pub const PICTURE_LEAD: Duration = Duration::from_millis(40);
/// How many frequency bands of the music each new row records, bass first.
pub const CANYON_BANDS: usize = 12;
/// How far a band has to rise above its own recent average (decibels) to reach full height. A
/// band at its average stands at half height, one this far below it lies flat.
const CONTRAST_DB: f32 = 9.0;
/// How long each band's recent average takes to catch up with a change (about two thirds of
/// the way): long enough that a beat stands out above it, short enough that a quiet song and a
/// loud one both move.
const AVERAGE_TIME: Duration = Duration::from_secs(4);
/// Bands quieter than the first value (decibels) count as silent and lie flat; louder than the
/// second, they show in full.
const PRESENCE_DB: (f32, f32) = (-75.0, -55.0);
/// How quickly the land's shape follows the music, rising and falling. Rising fast catches each
/// beat; falling a little slower keeps each beat in the land for a row or two.
const BAND_RISE: Duration = Duration::from_millis(30);
const BAND_FALL: Duration = Duration::from_millis(180);
/// How many rows' music is remembered. Must cover every row that is drawn.
const BORN: usize = 32;
// Checked when the program is built: every row between the line and the camera has its music
// remembered.
const _: () = assert!(LINE_AHEAD / ROW_SPACING + 2.0 < BORN as f32);
/// How often the newest music is noted down for the pulses, and how many notes are kept:
/// 0.8 seconds of them.
const NOTE_TIME: f32 = 1.0 / 60.0;
const NOTES: usize = 48;
/// The fog: ground nearer than `FOG_NEAR` (world units) is clear; beyond, each unit of distance
/// hides `FOG_DENSITY` of what is left. The last part of the land, from `FOG_FULL` (a share of
/// [`VIEW_DISTANCE`]) on, fades out fully, so new rows don't pop into view.
const FOG_NEAR: f32 = 6.0;
const FOG_DENSITY: f32 = 0.013;
const FOG_FULL: f32 = 0.55;
/// The mist on low ground, building up with distance in the same way, up to `MIST`.
const MIST_NEAR: f32 = 8.0;
const MIST_DENSITY: f32 = 0.03;
const MIST: f32 = 0.55;
/// The nearest rows are darker: this much at `SHADE_REACH.0` (world units) and nearer, not at
/// all from `SHADE_REACH.1` on.
const SHADE: f32 = 0.45;
const SHADE_REACH: (f32, f32) = (3.0, 20.0);
/// Close to the camera, where two rows are far apart on screen, more are drawn in between them:
/// `(nearer than this, how many)`, nearest first. They lie exactly between their neighbours, so
/// the land doesn't change shape when they appear.
const BETWEEN: [(f32, usize); 2] = [(7.0, 2), (15.0, 1)];
/// The direction of the light that shades the slopes (not quite one unit long): low, from ahead
/// and to the right, where the sun glows.
const LIGHT: (f32, f32, f32) = (0.62, 0.55, 0.35);
/// How dark a slope facing away from the light gets, and how far away (world units) the shading
/// starts and has fully faded out.
const SLOPE_SHADE: f32 = 0.62;
const SLOPE_REACH: (f32, f32) = (20.0, 40.0);
/// Changes in shading smaller than this are smoothed over, so a row needs only a few shapes.
const SLOPE_DETAIL: f32 = 0.15;
/// Rows farther than this (world units) are mostly fog, so two colors are enough for them.
const PLAIN_BEYOND: f32 = 45.0;
/// How far each row reaches under the nearer one at least (pixels, see [`ribbon_foot`]).
const FOOT_SPARE: f32 = 3.0;
/// How far ahead of the camera the line of light stands (world units).
const LINE_AHEAD: f32 = 30.0;
/// The music's bands spread across this many times the valley's half-width, so each is wide
/// enough to make a hill.
const MUSIC_SPREAD: f32 = 1.5;
/// The strokes that make up the line, widest first: `(width in pixels, how visible)`. The wide,
/// faint ones are its glow.
const LINE_STROKES: [(f32, f32); 4] = [(16.0, 0.05), (9.0, 0.09), (4.5, 0.2), (1.8, 0.95)];
/// How visible the line is in silence, compared with its loudest.
const LINE_AT_REST: f32 = 0.35;
/// How far past the line a fresh ridge has cooled (world units), and how visible it is at first,
/// with the music at its loudest.
const COOLED: f32 = 15.0;
const FRESH_ALPHA: f32 = 0.6;
/// How fast a pulse of light runs from the line towards the camera (world units per second), and
/// how much of it is left when it arrives.
const PULSE_SPEED: f32 = 48.0;
const PULSE_LEFT: f32 = 0.55;
/// How far beyond the line a pulse shines (world units).
const PULSE_BEYOND: f32 = 10.0;
/// The lowest this many bands are the bass, and a beat is when one of them stands between these
/// heights (faintest and strongest pulse). Bass as loud as usual stands at 0.5, so steady bass
/// makes no pulses.
const BASS_BANDS: usize = 3;
const BEAT: (f32, f32) = (0.6, 0.95);
/// How far a pulse turns the floor, the slopes and the peaks to the line's color.
const PULSE_TINT: (f32, f32, f32) = (0.12, 0.3, 0.45);
/// How visible a ridge line is, without a pulse and what a pulse adds. Its width is
/// `RIDGE_WIDTH` pixels at one world unit away, but always inside `RIDGE_WIDTHS`.
const RIDGE_ALPHA: f32 = 0.2;
const RIDGE_PULSE: f32 = 0.5;
const RIDGE_WIDTH: f32 = 14.0;
const RIDGE_WIDTHS: (f32, f32) = (0.5, 2.0);
/// The sun's glow at the horizon: how far to the right of the way ahead (a share of the camera's
/// enlargement), how high above the horizon and how wide (shares of the band's height), and how
/// strong.
const SUN_SIDE: f32 = 0.42;
const SUN_UP: f32 = 0.1;
const SUN_SIZE: f32 = 2.6;
const SUN_ALPHA: f32 = 0.55;

/// The colors Canyon is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CanyonColors {
	/// Canyon's own colors, different in every scene (see [`crate::canyon_scenes`]).
	Classic,
	/// Theme Canyon: the theme's band color for the sky and the low ground, its accent color for
	/// the peaks and the light.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Canyon: colors from the playing track's cover. `background` is the sky and the
	/// low ground, `line` the line of light, and `light` (a third cover color, if it has one)
	/// the peaks and the horizon.
	Dynamic {
		background: Hsla,
		line: Hsla,
		light: Option<Hsla>,
	},
}

impl CanyonColors {
	/// The colors on this `leg` of the journey.
	fn palette(self, leg: Leg) -> Palette {
		match self {
			CanyonColors::Classic => leg.colors(),
			CanyonColors::Theme { band, accent } => Palette {
				sky: band,
				horizon: mix(band, accent, 0.32),
				low: band,
				mid: mix(band, accent, 0.3),
				high: mix(band, accent, 0.85),
				mist: mix(band, accent, 0.22),
				shade: band,
				line: accent,
				sun: accent,
			},
			CanyonColors::Dynamic {
				background,
				line,
				light,
			} => {
				let light = light.unwrap_or(line);
				Palette {
					sky: background,
					horizon: mix(background, light, 0.4),
					low: background,
					mid: mix(background, light, 0.35),
					high: mix(background, light, 0.9),
					mist: mix(background, light, 0.28),
					shade: background,
					line,
					sun: light,
				}
			}
		}
	}
}

/// What the music was like at one moment (see [`CanyonScene::ago`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Note {
	/// How loud it was, smoothed, from 0 to 1.
	energy: f32,
	/// How tall each band stood (see [`band_height`]).
	bands: Bands,
}

/// Where the flight is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanyonScene {
	/// The order it visits the scenes in.
	tour: Tour,
	/// How far the camera has flown (world units). It only grows while the scene moves, so
	/// pausing and resuming carries on from the same picture.
	distance: f32,
	/// How fast the camera flies, from 0 (still) to 1 (full speed).
	speed: f32,
	/// How loud the music has been lately, smoothed, from 0 to 1 (see [`crate::lines::level`]).
	energy: f32,
	/// The music's shape right now: each band's height from 0 to 1 (see [`band_height`]),
	/// smoothed so it follows the beat without jitter. The pulses follow this.
	bands: Bands,
	/// The same, following the music more slowly: the shape of the line of light, and of the
	/// land it leaves behind (see [`LAND_RISE`]).
	land_bands: Bands,
	/// Each band's recent average loudness (decibels), or `None` before any music has been heard.
	averages: Option<Bands>,
	/// The bands each row had when the line passed over it, by row number (see [`born_slot`]).
	born_bands: [Bands; BORN],
	/// The last [`NOTES`] notes of the music, one every [`NOTE_TIME`]. They are kept in a ring:
	/// `newest_note` is the newest one's place, and the next one replaces the oldest.
	notes: [Note; NOTES],
	newest_note: usize,
	/// How long since the newest note was taken (seconds).
	since_note: f32,
}

/// How loud each of the [`CANYON_BANDS`] frequency bands is, bass first.
type Bands = [f32; CANYON_BANDS];

impl Default for CanyonScene {
	fn default() -> Self {
		let silence = Note {
			energy: 0.0,
			bands: [0.0; CANYON_BANDS],
		};
		CanyonScene {
			tour: Tour::new(0),
			distance: 0.0,
			speed: 0.0,
			energy: 0.0,
			bands: [0.0; CANYON_BANDS],
			land_bands: [0.0; CANYON_BANDS],
			averages: None,
			born_bands: [[0.0; CANYON_BANDS]; BORN],
			notes: [silence; NOTES],
			newest_note: 0,
			since_note: 0.0,
		}
	}
}

impl CanyonScene {
	/// A flight about to start on tour number `number` (see [`Tour`]).
	pub fn on_tour(number: u32) -> Self {
		CanyonScene {
			tour: Tour::new(number),
			..CanyonScene::default()
		}
	}

	/// Move the flight on by `elapsed` real time, with the music at `level` (0 to 1, see
	/// [`crate::lines::level`]) and each frequency band at `band_db` (decibels, bass first, see
	/// [`crate::spectrum::measure`]; empty without music). Playing eases up to full speed and
	/// follows the music; stopping eases down to a halt and lets the energy and the bands fade;
	/// pausing freezes everything at once. Every row the line passes over keeps the bands of
	/// that moment (see [`Self::music_in`]). Returns whether the scene is still moving (so whether
	/// another frame is needed).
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
				self.follow_bands(band_db, elapsed);
			}
			Transport::Stopped => {
				self.speed = eased(self.speed, elapsed, SETTLE_TIME, false);
				self.energy = followed(self.energy, 0.0, elapsed);
				self.follow_bands(&[], elapsed);
			}
		}
		let before = self.distance;
		let speedup = 1.0 + MAX_SPEEDUP * self.energy;
		self.distance += elapsed.as_secs_f32() * FLIGHT_SPEED * self.speed * speedup;
		// The rows the line has passed over this step. (After a very long step, only the newest
		// ones can be remembered, and only those are near enough to be seen.)
		let first = last_shaped(before) + 1;
		let last = last_shaped(self.distance);
		for row in first.max(last - BORN as i64 + 1)..=last {
			self.born_bands[born_slot(row)] = self.land_bands;
		}
		self.take_notes(elapsed);
		let settled = self.land_bands.iter().all(|&band| band <= SETTLED_ENERGY);
		transport == Transport::Playing
			|| self.speed > 0.0
			|| self.energy > SETTLED_ENERGY
			|| !settled
	}

	/// Note down the music of this moment for every [`NOTE_TIME`] of `elapsed`, so the
	/// pulses move the same at any frame rate.
	fn take_notes(&mut self, elapsed: Duration) {
		self.since_note += elapsed.as_secs_f32();
		let due = (self.since_note / NOTE_TIME) as usize;
		self.since_note -= due as f32 * NOTE_TIME;
		// After a very long step, once round the ring is enough.
		for _ in 0..due.min(NOTES) {
			self.newest_note = (self.newest_note + 1) % NOTES;
			self.notes[self.newest_note] = Note {
				energy: self.energy,
				bands: self.bands,
			};
		}
	}

	/// The music `seconds` ago, or the oldest remembered if that is longer ago.
	fn ago(&self, seconds: f32) -> Note {
		let back = ((seconds / NOTE_TIME) as usize).min(NOTES - 1);
		self.notes[(self.newest_note + NOTES - back) % NOTES]
	}

	/// How brightly ground `ahead` world units in front of the camera is lit by a pulse (0 to 1).
	/// Pulses are bass beats: each leaves the line of light as it is heard and runs towards the
	/// camera at [`PULSE_SPEED`], fading to [`PULSE_LEFT`]. A little of it shines on the ground
	/// just beyond the line too.
	fn pulse(&self, ahead: f32) -> f32 {
		let run = LINE_AHEAD - ahead;
		let note = self.ago(run.max(0.0) / PULSE_SPEED);
		let bass = note.bands[..BASS_BANDS].iter().copied().fold(0.0, f32::max);
		let left = if run >= 0.0 {
			lerp(PULSE_LEFT, 1.0, ahead / LINE_AHEAD)
		} else {
			1.0 - smoothstep(0.0, PULSE_BEYOND, -run)
		};
		note.energy * smoothstep(BEAT.0, BEAT.1, bass) * left
	}

	/// Move the music's shape towards the newest `band_db` (decibels, bass first; missing bands
	/// count as silent) by `elapsed`, and each band's recent average along with it.
	fn follow_bands(&mut self, band_db: &[f32], elapsed: Duration) {
		let db = |band: usize| band_db.get(band).copied().unwrap_or(f32::NEG_INFINITY);
		let heard = (0..CANYON_BANDS).any(|band| db(band) > PRESENCE_DB.0);
		// The averages start from the first music heard, and only move while there is music,
		// so a pause between songs doesn't make the next song look loud.
		if heard {
			let catch_up = 1.0 - (-elapsed.as_secs_f32() / AVERAGE_TIME.as_secs_f32()).exp();
			let averages = self.averages.get_or_insert_with(|| std::array::from_fn(db));
			for (band, average) in averages.iter_mut().enumerate() {
				*average += (db(band) - *average) * catch_up;
			}
		}
		for band in 0..CANYON_BANDS {
			let average = self.averages.map_or(db(band), |averages| averages[band]);
			let target = band_height(db(band), average);
			let current = self.bands[band];
			let time = if target > current {
				BAND_RISE
			} else {
				BAND_FALL
			};
			let share = 1.0 - (-elapsed.as_secs_f32() / time.as_secs_f32()).exp();
			self.bands[band] = current + (target - current) * share;
			let land = self.land_bands[band];
			let time = if target > land { LAND_RISE } else { LAND_FALL };
			let share = 1.0 - (-elapsed.as_secs_f32() / time.as_secs_f32()).exp();
			self.land_bands[band] = land + (target - land) * share;
		}
	}

	/// The music in the land of row number `row` (each band from 0 to 1, see [`band_height`]). Rows
	/// the line has passed over keep the music of that moment. The land beyond it is quiet: its
	/// music hasn't been heard yet.
	fn music_in(&self, row: i64) -> Bands {
		let last = last_shaped(self.distance);
		let remembered = last - BORN as i64 + 1..=last;
		if remembered.contains(&row) {
			self.born_bands[born_slot(row)]
		} else {
			[0.0; CANYON_BANDS]
		}
	}
}

/// The number of the last row the line of light has passed over after flying `distance`.
fn last_shaped(distance: f32) -> i64 {
	row_at(distance + LINE_AHEAD)
}

/// The number of the farthest row drawn after flying `distance`.
fn newest_row(distance: f32) -> i64 {
	row_at(distance) + ROWS as i64
}

/// The number of the last row at or before `z` (world units along the flight).
fn row_at(z: f32) -> i64 {
	(z / ROW_SPACING).floor() as i64
}

/// Where row number `row`'s bands are kept in [`CanyonScene::born_bands`]. Rows [`BORN`]
/// apart share a place, but by then the older one is long behind the camera.
fn born_slot(row: i64) -> usize {
	row.rem_euclid(BORN as i64) as usize
}

/// The value `share` of the way from 0 to 1 between `from` and `to`, eased so it starts and
/// ends gently: 0 at or before `from`, 1 at or after `to`.
pub fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
	let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
	t * t * (3.0 - 2.0 * t)
}

/// Smooth random bumps, from 0 to just under 1, about one unit wide. A "random" number is fixed
/// at every whole-number grid point (see [`lattice`]), and points in between blend smoothly
/// between their four nearest grid points. (This is "value noise".)
pub fn value_noise(x: f32, z: f32) -> f32 {
	let (x0, z0) = (x.floor(), z.floor());
	let (i, j) = (x0 as i32, z0 as i32);
	let fx = smoothstep(0.0, 1.0, x - x0);
	let fz = smoothstep(0.0, 1.0, z - z0);
	let near = lattice(i, j) + (lattice(i + 1, j) - lattice(i, j)) * fx;
	let far = lattice(i, j + 1) + (lattice(i + 1, j + 1) - lattice(i, j + 1)) * fx;
	near + (far - near) * fz
}

/// The fixed "random" number (0 to just under 1) at grid point `(i, j)`.
fn lattice(i: i32, j: i32) -> f32 {
	let seed = (i as u32).wrapping_mul(0x27D4_EB2D) ^ (j as u32).wrapping_mul(0x1656_67B1);
	unit(seed)
}

/// Hills of two sizes added together, from 0 to just under 1, wider than they are long: ridges
/// that cross the flight.
fn hills(x: f32, z: f32) -> f32 {
	0.68 * value_noise(x / 9.0, z / 6.5) + 0.32 * value_noise(x / 4.6 + 5.2, z / 3.6 + 1.3)
}

/// `a` moved `share` (0 to 1) of the way to `b`.
pub fn lerp(a: f32, b: f32, share: f32) -> f32 {
	a + (b - a) * share
}

/// Where the middle of the valley is, sideways (world units), at `z` along the flight. Two slow
/// waves of different lengths, so the bends don't repeat.
fn valley_centre(z: f32) -> f32 {
	MEANDER * (0.7 * (0.031 * z).sin() + 0.3 * (0.013 * z + 1.3).sin())
}

/// How tall a band stands in the land (0 flat to 1 full height) when it is `db` loud and its
/// recent average is `average` (both decibels): half height at its average, full height
/// [`CONTRAST_DB`] above it, flat as far below. Silent bands (see [`PRESENCE_DB`]) lie flat,
/// so a beat stands out in a quiet song as much as in a loud one.
fn band_height(db: f32, average: f32) -> f32 {
	if !db.is_finite() {
		return 0.0;
	}
	let against_average = (0.5 + (db - average) / (2.0 * CONTRAST_DB)).clamp(0.0, 1.0);
	against_average * smoothstep(PRESENCE_DB.0, PRESENCE_DB.1, db)
}

/// The music's height (0 to 1) `across` the valley (0 its middle, 1 its edge or beyond) for
/// `bands`: the bass in the middle, rising through the bands to the treble at the edge, blending
/// smoothly between neighbouring bands.
fn band_across(bands: &Bands, across: f32) -> f32 {
	let place = across.clamp(0.0, 1.0) * (CANYON_BANDS - 1) as f32;
	let below = (place as usize).min(CANYON_BANDS - 2);
	lerp(
		bands[below],
		bands[below + 1],
		smoothstep(0.0, 1.0, place - below as f32),
	)
}

/// How far `x` is from the middle of the valley at `z`, in half-widths of `land`'s valley: 0 the
/// middle, 1 the top of its walls.
fn across_valley(x: f32, z: f32, land: &Land) -> f32 {
	(x - valley_centre(z)).abs() / land.half_width
}

/// How far the wall `side` (-1 left, 1 right) stands from the valley's middle at `z`, compared with
/// usual. Each wall wanders on its own, in long sweeps with shorter spurs and bays on them.
fn wall_place(side: f32, z: f32) -> f32 {
	let sweep = 2.0 * value_noise(40.0 * side + 0.5, z / 30.0) - 1.0;
	let spurs = 2.0 * value_noise(40.0 * side + 7.5, z / 12.0) - 1.0;
	1.0 + SWEEP * sweep + SPURS * spurs
}

/// How deep in a gully the place `(x, z)` is: 1 at the bottom, 0 on the ground between them.
/// Gullies are narrow and wind down the walls towards the valley's middle.
fn gully(x: f32, z: f32) -> f32 {
	let winding = z + 3.5 * value_noise(x / 6.0 + 17.0, z / 9.0);
	// The noise passes through its middle along thin, winding lines: those are the gullies.
	let line = (2.0 * value_noise(x / 26.0 + 53.0, winding / 11.0) - 1.0).abs();
	(1.0 - smoothstep(0.0, 0.42, line)) * value_noise(x / 15.0 + 3.0, z / 24.0 + 8.0).sqrt()
}

/// `height` on a wall with ledges: `marked` (0 to 1) of the way from an even slope to steps
/// [`LEDGE_HEIGHT`] apart, each a flat ledge below a cliff.
fn with_ledges(height: f32, marked: f32) -> f32 {
	let step = height / LEDGE_HEIGHT;
	let stepped = step.floor() + smoothstep(0.35, 0.95, step - step.floor());
	lerp(height, stepped * LEDGE_HEIGHT, marked)
}

/// The height of the ground (world units) at `(x, z)` in a row with the music `bands`, where the
/// scene's land is `land`: the valley's walls, wandering in and out, cut by gullies and broken into
/// ledges; higher country beyond them; and low hills everywhere. The music lifts all of it, so
/// its spectrum shows across the valley (see [`band_across`]).
fn ground_height(x: f32, z: f32, bands: &Bands, land: &Land) -> f32 {
	let across = across_valley(x, z, land);
	let side = (x - valley_centre(z)).signum();
	let rise = smoothstep(land.wall_foot, 1.0, across / wall_place(side, z));
	let mesa = 0.55 + 0.45 * value_noise(x / 16.0 + 31.0, z / 18.0);
	let country = smoothstep(1.0, 3.0, across) * value_noise(x / 13.0 + 9.0, z / 17.0 + 4.0);
	let worn = 1.0 - GULLIES * gully(x, z) * smoothstep(0.0, 0.35, rise);
	// Ledges are clear in some places and worn away in others.
	let marked = LEDGES * smoothstep(0.25, 0.65, value_noise(x / 12.0 + 77.0, z / 15.0 + 2.0));
	let walls = with_ledges(land.walls * rise * mesa * worn, marked);
	let hills = hills(x, z);
	// Calmer far out to the sides, where there is only treble.
	let music = band_across(bands, across / MUSIC_SPREAD)
		* (1.0 - 0.7 * smoothstep(MUSIC_SPREAD, 2.0 * MUSIC_SPREAD, across));
	walls
		+ land.walls * BEYOND * country
		+ land.hills * OWN_HILLS * (2.0 * hills - 1.0)
		+ SPECTRUM_LIFT * music
}

/// The ground at `(x, z)`, on land whose height is `height_at(x, z)`.
fn ground_at(height_at: impl Fn(f32, f32) -> f32, x: f32, z: f32) -> Ground {
	Ground {
		height: height_at(x, z),
		shade: slope_shade(height_at, x, z),
	}
}

/// How dark the slope at `(x, z)` is, from 0 (facing the light) to 1 (facing away from it), on
/// land whose height is `height_at(x, z)`.
fn slope_shade(height_at: impl Fn(f32, f32) -> f32, x: f32, z: f32) -> f32 {
	// How steeply the land rises to the right and ahead. Looking a little way to both sides skips
	// details too small to draw.
	let reach = 0.8;
	let right = (height_at(x + reach, z) - height_at(x - reach, z)) / (2.0 * reach);
	let ahead = (height_at(x, z + reach) - height_at(x, z - reach)) / (2.0 * reach);
	// The slope faces the way (-right, 1, -ahead); how much of that is towards the light?
	let towards = LIGHT.1 - right * LIGHT.0 - ahead * LIGHT.2;
	let facing = towards / (1.0 + right * right + ahead * ahead).sqrt();
	1.0 - smoothstep(-0.35, 0.6, facing)
}

/// A place on screen (pixels).
type Spot = (f32, f32);

/// How a band of a certain shape shows the land of a scene.
///
/// In a wide band it is simply the scene's own camera. In a tall, narrow one that camera would see
/// only a strip of the valley's floor, so there the picture is zoomed out until the walls fit. That
/// alone would leave the land small under a huge sky, so the land is also drawn taller, the camera
/// flies higher, looking down along the valley, and the horizon moves up.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Framing {
	/// See [`Camera::focal`] and [`Camera::focal_up`].
	focal: f32,
	focal_up: f32,
	/// The camera's height (world units).
	camera: f32,
	/// How far down the band the horizon is (a share of its height).
	horizon: f32,
}

impl Framing {
	fn new(width: f32, height: f32, land: &Land) -> Self {
		let full = height / 2.0 / TAN_HALF_VIEW;
		let focal = full.min(width / 2.0 / MIN_TAN_ACROSS);
		// How much the picture is zoomed out: 1 is not at all.
		let zoomed_out = full / focal;
		let tall = smoothstep(1.0, TALLEST, zoomed_out);
		Framing {
			focal,
			focal_up: focal * zoomed_out.powf(TALL_LAND),
			camera: land.camera * zoomed_out.powf(TALL_CAMERA),
			horizon: lerp(land.horizon, land.horizon.min(TALL_HORIZON), tall),
		}
	}
}

/// The camera: where it is and how it turns 3D points into places on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Camera {
	x: f32,
	y: f32,
	z: f32,
	/// How strongly points are enlarged: a point one unit away and one unit to the side is drawn
	/// this many pixels to the side, and one unit up is drawn `focal_up` pixels up. The two are the
	/// same except in a tall band (see [`Framing`]).
	focal: f32,
	focal_up: f32,
	/// Where the way straight ahead meets the horizon on screen (pixels).
	ahead_x: f32,
	horizon: f32,
	/// How far the picture leans: pixels down for every pixel right of `middle`.
	lean: f32,
	middle: f32,
	/// The band's edges on screen (pixels).
	left: f32,
	right: f32,
	top: f32,
	bottom: f32,
}

impl Camera {
	/// The camera after flying `distance`, for a band with these `bounds`: steering along the
	/// valley, with the height and framing of the scene it is in (see [`Land`]).
	fn new(distance: f32, tour: Tour, bounds: Bounds<Pixels>) -> Self {
		let left = f32::from(bounds.left());
		let top = f32::from(bounds.top());
		let width = f32::from(bounds.size.width);
		let height = f32::from(bounds.size.height);
		let land = tour.leg(distance + FRAMED_AHEAD).land();
		let framing = Framing::new(width, height, &land);
		let focal = framing.focal;
		let x = valley_centre(distance + STEER_AHEAD);
		// How far the valley moves sideways ahead, for each unit forward.
		let bend = (valley_centre(distance + STEER_AHEAD + LOOK_AHEAD) - x) / LOOK_AHEAD;
		Camera {
			x,
			y: framing.camera,
			z: distance,
			focal,
			focal_up: framing.focal_up,
			ahead_x: left + width * (0.5 + land.side) - focal * bend * TURN,
			horizon: top + height * framing.horizon,
			lean: -bend * LEAN,
			middle: left + width / 2.0,
			left,
			right: left + width,
			top,
			bottom: top + height,
		}
	}

	/// Where the point at `x`, `height` high and `ahead` of the camera, is on screen. Far above or
	/// below the band it is brought closer, so near rows don't make needlessly huge shapes.
	fn place(&self, x: f32, height: f32, ahead: f32) -> Spot {
		let screen_x = self.ahead_x + self.focal * (x - self.x) / ahead;
		let leaning = self.lean * (screen_x - self.middle);
		let screen_y = self.level(height, ahead) + leaning;
		let spare = self.bottom - self.top;
		(
			screen_x,
			screen_y.clamp(self.top - spare, self.bottom + spare),
		)
	}

	/// How far down the screen something `height` high and `ahead` of the camera is, before the
	/// picture leans.
	fn level(&self, height: f32, ahead: f32) -> f32 {
		self.horizon + self.focal_up * (self.y - height) / ahead
	}

	/// The first and last of the points along a row `ahead` of the camera that are needed to reach
	/// past both edges of the band, when the points are `spacing` apart (world units). They are
	/// counted from the world's middle, so a point keeps its place as its row comes nearer.
	fn columns(&self, ahead: f32, spacing: f32) -> (i64, i64) {
		let world_x = |screen_x: f32| self.x + (screen_x - self.ahead_x) * ahead / self.focal;
		(
			(world_x(self.left) / spacing).floor() as i64 - 1,
			(world_x(self.right) / spacing).ceil() as i64 + 1,
		)
	}
}

/// How many times [`COLUMN_SPACING`] (1, 2, 4...) apart the points along the rows are in a band
/// `width` by `height` pixels: the closest that gives the farthest row no more than about
/// [`FAR_COLUMNS`] points. It depends only on the band's shape, never on the distance, so it is
/// the same for every row.
fn column_step(width: f32, height: f32) -> u32 {
	let across = (TAN_HALF_VIEW * width / height).max(MIN_TAN_ACROSS);
	let needed = 2.0 * across * VIEW_DISTANCE / COLUMN_SPACING;
	let mut step = 1;
	while needed / step as f32 > FAR_COLUMNS && step < 1 << 20 {
		step *= 2;
	}
	step
}

/// Every ground point in view, worked out once and kept until its row has passed the
/// camera. (A row's land never changes once the line of light has passed over it.)
#[derive(Debug, Default)]
pub struct GroundCache {
	/// How far apart the points are (see [`column_step`]); 0 before the first frame.
	step: u32,
	/// Each row's points, by row number.
	rows: HashMap<i64, RowGround>,
}

/// One point of ground: what stays the same while its row rolls towards the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ground {
	/// Its height (world units, see [`ground_height`]).
	height: f32,
	/// How dark its slope is (see [`slope_shade`]).
	shade: f32,
}

/// The points along one row: point number `first`, and those after it.
#[derive(Debug, Default)]
struct RowGround {
	/// The music in this land (see [`CanyonScene::music_in`]).
	bands: Bands,
	first: i64,
	points: Vec<Ground>,
}

impl RowGround {
	/// Points `from..=to`, working out those not asked for before with `work_out` (given a point's
	/// number).
	fn span(&mut self, from: i64, to: i64, work_out: impl Fn(i64) -> Ground) -> &[Ground] {
		if self.points.is_empty() {
			self.first = from;
		}
		if from < self.first {
			let mut longer: Vec<Ground> = (from..self.first).map(&work_out).collect();
			longer.append(&mut self.points);
			self.points = longer;
			self.first = from;
		}
		let next = self.first + self.points.len() as i64;
		self.points.extend((next..=to).map(&work_out));
		&self.points[(from - self.first) as usize..=(to - self.first) as usize]
	}
}

impl GroundCache {
	/// Get ready for a frame whose rows start at `nearest` and whose points are `step` apart:
	/// forget the rows that have passed the camera, or all of them if the points have moved.
	fn start_frame(&mut self, nearest: i64, step: u32) {
		if step != self.step {
			self.rows.clear();
			self.step = step;
		}
		self.rows.retain(|&row, _| row >= nearest);
	}

	/// Points `from..=to` of row number `row`, with the music `bands` in it. They are worked out
	/// again only if that music has changed, as it does while the land is growing.
	fn row(&mut self, row: i64, tour: Tour, (from, to): (i64, i64), bands: &Bands) -> &[Ground] {
		let spacing = self.step as f32 * COLUMN_SPACING;
		let z = row as f32 * ROW_SPACING;
		let land = tour.leg(z).land();
		let height_at = |x: f32, z: f32| ground_height(x, z, bands, &land);
		let kept = self.rows.entry(row).or_default();
		if kept.bands != *bands {
			*kept = RowGround {
				bands: *bands,
				..RowGround::default()
			};
		}
		kept.span(from, to, |column| {
			ground_at(height_at, column as f32 * spacing, z)
		})
	}
}

/// How much fog lies between the camera and ground `ahead` of it: 0 clear, 1 fully hidden.
fn fog(ahead: f32) -> f32 {
	let distance = 1.0 - (-(ahead - FOG_NEAR).max(0.0) * FOG_DENSITY).exp();
	distance.max(smoothstep(FOG_FULL * VIEW_DISTANCE, VIEW_DISTANCE, ahead))
}

/// How misty low ground `ahead` of the camera is (0 clear, up to [`MIST`]).
fn mist(ahead: f32) -> f32 {
	MIST * (1.0 - (-(ahead - MIST_NEAR).max(0.0) * MIST_DENSITY).exp())
}

/// How much darker ground `ahead` of the camera is for being near it (0 not at all).
fn near_shade(ahead: f32) -> f32 {
	SHADE * (1.0 - smoothstep(SHADE_REACH.0, SHADE_REACH.1, ahead))
}

/// How many rows are drawn between a row `ahead` of the camera and the next (see [`BETWEEN`]).
fn rows_between(ahead: f32) -> usize {
	BETWEEN
		.iter()
		.find(|(nearer_than, _)| ahead < *nearer_than)
		.map_or(0, |&(_, count)| count)
}

/// What runs along the top of a row.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Crest {
	/// Nothing, unless it is still glowing.
	Bare,
	/// A thin ridge line.
	Ridge,
	/// The line of light.
	Line,
}

/// One row of ground, worked out for this frame.
struct Row {
	/// Where it is along the flight (world units).
	z: f32,
	/// How far in front of the camera it is (world units).
	ahead: f32,
	crest: Crest,
	/// Where each of its points is on screen, left to right.
	points: Vec<Spot>,
	/// How dark the slope at each point is (see [`slope_shade`]).
	shades: Vec<f32>,
	/// The height of its highest point (world units).
	highest: f32,
}

impl Row {
	/// The row at `z` with these points of `ground`, the first of them number `first`, `spacing`
	/// apart.
	fn new(
		z: f32,
		crest: Crest,
		ground: &[Ground],
		first: i64,
		spacing: f32,
		camera: &Camera,
	) -> Row {
		let ahead = z - camera.z;
		Row {
			z,
			ahead,
			crest,
			points: ground
				.iter()
				.zip(first..)
				.map(|(point, column)| camera.place(column as f32 * spacing, point.height, ahead))
				.collect(),
			shades: ground.iter().map(|point| point.shade).collect(),
			highest: ground.iter().map(|p| p.height).fold(f32::MIN, f32::max),
		}
	}
}

/// Every row to draw, nearest first, with extra ones in between close to the camera.
fn rows_in_view(scene: &CanyonScene, camera: &Camera, cache: &mut GroundCache) -> Vec<Row> {
	let spacing = cache.step as f32 * COLUMN_SPACING;
	let nearest = row_at(camera.z + NEAR_CLIP) + 1;
	let mut rows = Vec::new();
	for number in nearest..=newest_row(scene.distance) {
		let z = number as f32 * ROW_SPACING;
		// Reach as far to the sides as the next row, for the rows in between.
		let columns = camera.columns(z + ROW_SPACING - camera.z, spacing);
		let ground = cache
			.row(number, scene.tour, columns, &scene.music_in(number))
			.to_vec();
		let crest = if number % 2 == 0 {
			Crest::Ridge
		} else {
			Crest::Bare
		};
		rows.push(Row::new(z, crest, &ground, columns.0, spacing, camera));
		let between = rows_between(z - camera.z);
		if between == 0 {
			continue;
		}
		let next = cache.row(number + 1, scene.tour, columns, &scene.music_in(number + 1));
		for i in 1..=between {
			let share = i as f32 / (between + 1) as f32;
			let blended: Vec<Ground> = ground
				.iter()
				.zip(next)
				.map(|(a, b)| Ground {
					height: lerp(a.height, b.height, share),
					shade: lerp(a.shade, b.shade, share),
				})
				.collect();
			let z = z + share * ROW_SPACING;
			rows.push(Row::new(
				z,
				Crest::Bare,
				&blended,
				columns.0,
				spacing,
				camera,
			));
		}
	}
	// The line of light is the crest of the land growing under it, so it is a row like the others.
	let line = growing_edge(scene, camera, spacing);
	let place = rows.partition_point(|row| row.ahead < line.ahead);
	rows.insert(place, line);
	rows
}

/// The row under the line of light: the land there, in the shape of the music of this moment.
fn growing_edge(scene: &CanyonScene, camera: &Camera, spacing: f32) -> Row {
	let z = camera.z + LINE_AHEAD;
	let land = scene.tour.leg(z).land();
	let (first, last) = camera.columns(LINE_AHEAD, spacing);
	let height_at = |x: f32, z: f32| ground_height(x, z, &scene.land_bands, &land);
	let ground: Vec<Ground> = (first..=last)
		.map(|column| ground_at(height_at, column as f32 * spacing, z))
		.collect();
	Row::new(z, Crest::Line, &ground, first, spacing, camera)
}

/// Paint `scene` into `bounds` in `colors`: the sky, then the ground farthest row first, with the
/// line of light slotted in where it stands. `cache` keeps the ground's heights from frame to
/// frame (see [`GroundCache`]).
pub fn paint_canyon(
	bounds: Bounds<Pixels>,
	scene: CanyonScene,
	colors: CanyonColors,
	cache: &mut GroundCache,
	window: &mut Window,
) {
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let camera = Camera::new(scene.distance, scene.tour, bounds);
	// The sky belongs to the land at the far end, which fades into it.
	let far = colors.palette(scene.tour.leg(scene.distance + VIEW_DISTANCE));
	window.paint_quad(fill(bounds, far.horizon));
	// From the horizon's color up to the sky's. (An angle of 0 runs the gradient upwards.)
	let sky = Bounds::new(
		bounds.origin,
		size(bounds.size.width, px(camera.horizon - camera.top)),
	);
	window.paint_quad(fill(
		sky,
		linear_gradient(
			0.0,
			linear_color_stop(far.horizon, 0.0),
			linear_color_stop(far.sky, 1.0),
		),
	));
	let nearest = row_at(camera.z + NEAR_CLIP) + 1;
	cache.start_frame(nearest, column_step(width, height));
	let rows = rows_in_view(&scene, &camera, cache);
	// Shapes can reach outside the band, so clip them to it.
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		paint_sun(&camera, far.sun, window);
		for (i, row) in rows.iter().enumerate().rev() {
			let nearer = i.checked_sub(1).map(|i| &rows[i]);
			paint_row(row, nearer, &scene, &camera, colors, far.horizon, window);
		}
	});
}

/// Paint the soft glow of a sun of this `color` at the horizon.
fn paint_sun(camera: &Camera, color: Hsla, window: &mut Window) {
	let height = camera.bottom - camera.top;
	let diameter = SUN_SIZE * height;
	let middle = point(
		px(camera.ahead_x + SUN_SIDE * camera.focal),
		px(camera.horizon - SUN_UP * height),
	);
	let disc = Bounds::centered_at(middle, size(px(diameter), px(diameter)));
	window.paint_drop_shadows(
		disc,
		Corners::all(px(diameter / 2.0)),
		&[BoxShadow {
			color: color.opacity(SUN_ALPHA),
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(0.32 * diameter),
			spread_radius: px(-0.36 * diameter),
			inset: false,
		}],
	);
}

/// Paint `row`: its ribbon of ground, down to the `nearer` row (or the bottom of the band), and its
/// ridge line. Far ground fades into `horizon`, the sky's color there.
fn paint_row(
	row: &Row,
	nearer: Option<&Row>,
	scene: &CanyonScene,
	camera: &Camera,
	colors: CanyonColors,
	horizon: Hsla,
	window: &mut Window,
) {
	let ahead = row.ahead;
	let foot = ribbon_foot(row, nearer, camera);
	let (top, _) = y_range(&row.points);
	let (_, bottom) = y_range(&foot);
	if top > camera.bottom || bottom < camera.top {
		return;
	}
	let leg = scene.tour.leg(row.z);
	let land = leg.land();
	let palette = colors.palette(leg);
	let (fog, mist, shade) = (fog(ahead), mist(ahead), near_shade(ahead));
	let pulse = scene.pulse(ahead);
	let seen = |color: Hsla, tint: f32| {
		let shaded = mix(color, palette.shade, shade);
		mix(mix(shaded, horizon, fog), palette.line, tint * pulse)
	};
	let low = seen(mix(palette.low, palette.mist, mist), PULSE_TINT.0);
	let mid = seen(palette.mid, PULSE_TINT.1);
	let high = seen(palette.high, PULSE_TINT.2);
	let slope = camera.level(land.slope(), ahead);
	let plain = ahead > PLAIN_BEYOND;
	let upper = if plain { mix(mid, high, 0.6) } else { mid };
	let floor = camera.level(-1.0, ahead);
	paint_ribbon(&row.points, &foot, (low, floor), (upper, slope), window);
	// GPUI's gradients have two colors, so the third is painted over the ground above the slope.
	if !plain && row.highest > land.slope() {
		let foot: Vec<Spot> = row
			.points
			.iter()
			.zip(&foot)
			.map(|(point, foot)| (point.0, foot.1.min(slope).max(point.1)))
			.collect();
		let peak = camera.level(land.peak(), ahead);
		paint_ribbon(
			&row.points,
			&foot,
			(high.opacity(0.0), slope),
			(high, peak),
			window,
		);
	}
	let shadow = SLOPE_SHADE * (1.0 - smoothstep(SLOPE_REACH.0, SLOPE_REACH.1, ahead));
	if shadow > 0.0 {
		paint_slopes(row, &foot, palette.shade.opacity(shadow), window);
	}
	if row.crest == Crest::Line {
		paint_line(&row.points, palette.line, scene.energy, window);
		return;
	}
	let line = if row.crest == Crest::Ridge {
		(1.0 - fog) * (RIDGE_ALPHA + RIDGE_PULSE * pulse)
	} else {
		0.0
	};
	let ridge = line + FRESH_ALPHA * scene.energy * freshness(ahead);
	if ridge > 0.01 {
		let width = (RIDGE_WIDTH / ahead).clamp(RIDGE_WIDTHS.0, RIDGE_WIDTHS.1);
		if let Some(path) = stroke(&row.points, width) {
			// Brighter towards the peaks.
			window.paint_path(
				path,
				linear_gradient(
					0.0,
					linear_color_stop(palette.line.opacity(0.4 * ridge), 0.0),
					linear_color_stop(palette.line.opacity(ridge), 1.0),
				),
			);
		}
	}
}

/// Paint the ground between the curves past `top` and `foot`, with a gradient running up it from
/// one color to another. Each is given with how far down the screen it is, which may be outside
/// the shape.
fn paint_ribbon(
	top: &[Spot],
	foot: &[Spot],
	from: (Hsla, f32),
	to: (Hsla, f32),
	window: &mut Window,
) {
	let (highest, _) = y_range(top);
	let (_, lowest) = y_range(foot);
	if lowest - highest < 0.01 {
		return;
	}
	if let Some(path) = ribbon(top, foot) {
		// GPUI places a gradient's colors as shares of the shape's height, from its bottom up.
		let place = |y: f32| (lowest - y) / (lowest - highest);
		window.paint_path(
			path,
			linear_gradient(
				0.0,
				linear_color_stop(from.0, place(from.1)),
				linear_color_stop(to.0, place(to.1)),
			),
		);
	}
}

/// Darken `row`'s slopes that face away from the light with `color`, down to `foot`.
///
/// A gradient has only two colors, so the row is cut where its shading is darkest and lightest,
/// and each piece runs evenly from one to the other.
fn paint_slopes(row: &Row, foot: &[Spot], color: Hsla, window: &mut Window) {
	for pair in turning_points(&row.shades, SLOPE_DETAIL).windows(2) {
		let (from, to) = (pair[0], pair[1]);
		let (left, right) = (row.shades[from], row.shades[to]);
		if left.max(right) < 0.04 {
			continue;
		}
		let (top, foot) = (piece(&row.points, from, to), piece(foot, from, to));
		if let Some(path) = ribbon(&top, &foot) {
			// An angle of 90 runs the gradient to the right.
			window.paint_path(
				path,
				linear_gradient(
					90.0,
					linear_color_stop(color.opacity(left), 0.0),
					linear_color_stop(color.opacity(right), 1.0),
				),
			);
		}
	}
}

/// The places where `values` turn from rising to falling or back, and both ends. Turns smaller than
/// `detail` are left out.
fn turning_points(values: &[f32], detail: f32) -> Vec<usize> {
	let Some(&first) = values.first() else {
		return Vec::new();
	};
	let mut turns = vec![0];
	// The highest and lowest values since the last turn, and where they were.
	let (mut high, mut low) = ((0, first), (0, first));
	let mut rising = None;
	for (i, &value) in values.iter().enumerate() {
		if value > high.1 {
			high = (i, value);
		}
		if value < low.1 {
			low = (i, value);
		}
		if rising != Some(false) && value < high.1 - detail {
			turns.push(high.0);
			(rising, low) = (Some(false), (i, value));
			high = low;
		} else if rising != Some(true) && value > low.1 + detail {
			turns.push(low.0);
			(rising, high) = (Some(true), (i, value));
			low = high;
		}
	}
	turns.push(values.len() - 1);
	turns.dedup();
	turns
}

/// The part of the curve past `points` from point `from` to point `to`. A curve passes halfway
/// between its points (see [`add_curve`]), so that is where it is cut, moved to a whole pixel so
/// that two pieces meet without a seam.
fn piece(points: &[Spot], from: usize, to: usize) -> Vec<Spot> {
	let cut = |i: usize| match points.get(i + 1) {
		Some(next) if i > 0 => {
			let (x, y) = points[i];
			let halfway = ((x + next.0) / 2.0).round();
			// Rounding moves the cut sideways; move it up or down with the slope there.
			(halfway, lerp(y, next.1, (halfway - x) / (next.0 - x)))
		}
		_ => points[i],
	};
	let mut piece = vec![cut(from)];
	piece.extend(&points[from + 1..=to]);
	if to + 1 < points.len() {
		piece.push(cut(to));
	}
	piece
}

/// The bottom edge of `row`'s ribbon, left to right: the curve of the `nearer` row (or the bottom of
/// the band), wherever that is below its own, and a bit further.
///
/// Curves bend between their points, so on a slope the two could miss each other and leave a gap.
/// So each point goes as low as the nearer row gets on either side of it. Reaching too far is
/// never seen: whatever it covers is nearer ground, which is painted later, on top.
fn ribbon_foot(row: &Row, nearer: Option<&Row>, camera: &Camera) -> Vec<Spot> {
	let gap = match row.points.as_slice() {
		[first, second, ..] => second.0 - first.0,
		_ => 0.0,
	};
	row.points
		.iter()
		.map(|&(x, y)| {
			let below = nearer.map_or(camera.bottom, |nearer| {
				[x - gap / 2.0, x, x + gap / 2.0]
					.map(|x| y_at(&nearer.points, x))
					.into_iter()
					.fold(y, f32::max)
			});
			(x, y.max(below) + FOOT_SPARE)
		})
		.collect()
}

/// How far down the screen the line through `points` (left to right) is at `x`. Beyond its ends
/// it goes on level.
fn y_at(points: &[Spot], x: f32) -> f32 {
	let after = points.partition_point(|point| point.0 < x);
	match (after.checked_sub(1).map(|i| points[i]), points.get(after)) {
		(Some(a), Some(&b)) => lerp(a.1, b.1, (x - a.0) / (b.0 - a.0)),
		(Some(only), None) => only.1,
		(None, Some(only)) => only.1,
		(None, None) => 0.0,
	}
}

/// The highest and lowest place on screen among `points` (the smallest and largest y).
fn y_range(points: &[Spot]) -> (f32, f32) {
	points
		.iter()
		.fold((f32::INFINITY, f32::NEG_INFINITY), |(top, bottom), p| {
			(top.min(p.1), bottom.max(p.1))
		})
}

/// How brightly a ridge `ahead` of the camera still glows from the line passing over it: 1 at the
/// line, 0 once it has cooled and beyond the line.
fn freshness(ahead: f32) -> f32 {
	let passed = LINE_AHEAD - ahead;
	if passed < 0.0 {
		return 0.0;
	}
	let left = 1.0 - (passed / COOLED).min(1.0);
	left * left
}

/// Paint the line of light along `crest` in `color`, brighter the more `energy` (0 to 1) the music
/// has.
fn paint_line(crest: &[Spot], color: Hsla, energy: f32, window: &mut Window) {
	let brightness = lerp(LINE_AT_REST, 1.0, energy);
	for (width, visible) in LINE_STROKES {
		if let Some(path) = stroke(crest, width) {
			window.paint_path(path, color.opacity(visible * brightness));
		}
	}
}

/// Add a smooth curve past `points` to `path`, starting at the first and ending at the last. Each
/// point in between pulls the curve towards it (a "quadratic Bézier" curve), and it passes halfway
/// between every two of those.
fn add_curve(path: &mut PathBuilder, points: &[Spot]) {
	let on_screen = |spot: Spot| -> Point<Pixels> { point(px(spot.0), px(spot.1)) };
	for three in points.windows(3) {
		let (pull, next) = (three[1], three[2]);
		// The last curve runs all the way to the end, so a piece cut from a longer curve (see
		// [`piece`]) lies exactly on it.
		let end = if next == points[points.len() - 1] {
			next
		} else {
			((pull.0 + next.0) / 2.0, (pull.1 + next.1) / 2.0)
		};
		path.curve_to(on_screen(end), on_screen(pull));
	}
	if let [_, last] = points {
		path.line_to(on_screen(*last));
	}
}

/// A smooth line `width` pixels wide past `points`, or `None` if there is nothing to draw.
fn stroke(points: &[Spot], width: f32) -> Option<Path> {
	let first = points.first()?;
	let mut path = PathBuilder::stroke(px(width));
	path.move_to(point(px(first.0), px(first.1)));
	add_curve(&mut path, points);
	// Building only fails for a broken shape; then there's nothing to draw.
	path.build().ok()
}

/// The shape between the smooth curves past `top` and `foot` (both left to right), or `None` if
/// there is nothing to draw.
fn ribbon(top: &[Spot], foot: &[Spot]) -> Option<Path> {
	let first = top.first()?;
	let back: Vec<Spot> = foot.iter().rev().copied().collect();
	let corner = back.first()?;
	let mut path = PathBuilder::fill();
	path.move_to(point(px(first.0), px(first.1)));
	add_curve(&mut path, top);
	path.line_to(point(px(corner.0), px(corner.1)));
	add_curve(&mut path, &back);
	path.close();
	path.build().ok()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::canyon_scenes::{CHANGE_STRETCH, SCENE_STRETCH, SCENES};
	use gpui::hsla;

	/// A band `width` by `height` pixels at the window's corner.
	fn band(width: f32, height: f32) -> Bounds<Pixels> {
		Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)))
	}

	/// The length of the whole journey through every scene (world units).
	const JOURNEY: f32 = SCENES.len() as f32 * (SCENE_STRETCH + CHANGE_STRETCH);

	/// Every band at the same height.
	fn even(height: f32) -> Bands {
		[height; CANYON_BANDS]
	}

	/// Every band at `db` decibels.
	fn steady(db: f32) -> Vec<f32> {
		vec![db; CANYON_BANDS]
	}

	/// A scene that has played loud, steady music for `seconds`, then `after` more with its bass
	/// at `bass_db`.
	fn played(seconds: f32, bass_db: f32, after: f32) -> CanyonScene {
		let mut scene = CanyonScene::default();
		let frame = Duration::from_millis(10);
		for _ in 0..(seconds * 100.0) as usize {
			scene.advance(frame, Transport::Playing, 1.0, &steady(-20.0));
		}
		let mut beat = steady(-20.0);
		beat[..BASS_BANDS].fill(bass_db);
		for _ in 0..(after * 100.0).round() as usize {
			scene.advance(frame, Transport::Playing, 1.0, &beat);
		}
		scene
	}

	#[test]
	fn value_noise_stays_in_range_and_changes_smoothly() {
		for step in 0..2000 {
			let x = step as f32 * 0.037 - 30.0;
			let z = step as f32 * 0.021 - 10.0;
			let here = value_noise(x, z);
			assert!((0.0..1.0).contains(&here), "{here}");
			let next = value_noise(x + 0.01, z);
			assert!((next - here).abs() < 0.05, "jump at {x}, {z}");
		}
	}

	#[test]
	fn playing_flies_forward_and_pausing_freezes() {
		let mut scene = CanyonScene::default();
		assert!(scene.advance(Duration::from_millis(100), Transport::Playing, 0.5, &[]));
		let flown = scene.distance;
		assert!(flown > 0.0);
		assert!(!scene.advance(Duration::from_millis(100), Transport::Paused, 0.5, &[]));
		assert_eq!(scene.distance, flown);
	}

	#[test]
	fn stopping_drifts_to_a_halt_then_stops_animating() {
		let mut scene = CanyonScene::default();
		for _ in 0..60 {
			scene.advance(Duration::from_millis(50), Transport::Playing, 1.0, &[]);
		}
		let mut moving = true;
		for _ in 0..400 {
			moving = scene.advance(Duration::from_millis(50), Transport::Stopped, 0.0, &[]);
		}
		assert!(!moving);
		let resting = scene.distance;
		scene.advance(Duration::from_millis(50), Transport::Stopped, 0.0, &[]);
		assert_eq!(scene.distance, resting);
	}

	#[test]
	fn louder_music_flies_faster() {
		let mut quiet = CanyonScene::default();
		let mut loud = CanyonScene::default();
		for _ in 0..100 {
			quiet.advance(Duration::from_millis(50), Transport::Playing, 0.0, &[]);
			loud.advance(Duration::from_millis(50), Transport::Playing, 1.0, &[]);
		}
		assert!(loud.distance > quiet.distance * 1.3);
	}

	#[test]
	fn bands_stand_at_half_height_at_their_average_and_lie_flat_in_silence() {
		assert!((band_height(-20.0, -20.0) - 0.5).abs() < 1e-6);
		assert_eq!(band_height(-20.0 + CONTRAST_DB, -20.0), 1.0);
		assert_eq!(band_height(-20.0 - CONTRAST_DB, -20.0), 0.0);
		assert_eq!(band_height(-90.0, -90.0), 0.0);
		assert_eq!(band_height(f32::NEG_INFINITY, -20.0), 0.0);
	}

	#[test]
	fn a_beat_stands_out_as_much_in_a_quiet_song_as_in_a_loud_one() {
		// Ten seconds of a steady song, then a kick drum: the bass jumps 8 dB for 0.1 s.
		let kick = |song_db: f32| {
			let mut scene = CanyonScene::default();
			for _ in 0..200 {
				scene.advance(
					Duration::from_millis(50),
					Transport::Playing,
					0.5,
					&steady(song_db),
				);
			}
			let before = scene.bands[0];
			let mut kicked = steady(song_db);
			kicked[0] += 8.0;
			for _ in 0..2 {
				scene.advance(Duration::from_millis(50), Transport::Playing, 0.5, &kicked);
			}
			(before, scene.bands[0], scene.bands[CANYON_BANDS - 1])
		};
		let (quiet_before, quiet_kick, quiet_treble) = kick(-45.0);
		let (loud_before, loud_kick, loud_treble) = kick(-12.0);
		for before in [quiet_before, loud_before] {
			assert!((before - 0.5).abs() < 0.05, "{before}");
		}
		assert!(
			quiet_kick > 0.85 && loud_kick > 0.85,
			"{quiet_kick} {loud_kick}"
		);
		assert!((quiet_kick - loud_kick).abs() < 0.05);
		// Only the bass moved.
		assert!((quiet_treble - 0.5).abs() < 0.05 && (loud_treble - 0.5).abs() < 0.05);
	}

	#[test]
	fn the_land_settles_after_a_stop() {
		let mut scene = CanyonScene::default();
		for _ in 0..40 {
			scene.advance(
				Duration::from_millis(50),
				Transport::Playing,
				1.0,
				&steady(-15.0),
			);
		}
		let mut moving = true;
		for _ in 0..400 {
			moving = scene.advance(Duration::from_millis(50), Transport::Stopped, 0.0, &[]);
		}
		assert!(!moving);
		assert!(scene.land_bands.iter().all(|&band| band <= SETTLED_ENERGY));
	}

	#[test]
	fn a_long_jump_only_remembers_the_newest_rows() {
		let mut scene = CanyonScene::default();
		scene.advance(Duration::from_secs(1), Transport::Playing, 1.0, &[]);
		// Far more rows than can be remembered pass at once; nothing panics, and the newest
		// row and note have the music of that moment.
		scene.speed = 1.0;
		scene.advance(
			Duration::from_secs(600),
			Transport::Playing,
			1.0,
			&steady(-20.0),
		);
		assert_eq!(
			scene.music_in(last_shaped(scene.distance)),
			scene.land_bands
		);
		assert!(scene.bands[0] > 0.0);
		assert_eq!(scene.ago(0.0).energy, scene.energy);
	}

	#[test]
	fn the_bass_lifts_the_middle_of_the_valley_and_the_treble_its_sides() {
		let mut bass = even(0.0);
		bass[0] = 1.0;
		let mut treble = even(0.0);
		treble[CANYON_BANDS - 1] = 1.0;
		assert_eq!(band_across(&bass, 0.0), 1.0);
		assert_eq!(band_across(&bass, 0.5), 0.0);
		assert_eq!(band_across(&treble, 0.0), 0.0);
		assert_eq!(band_across(&treble, 1.0), 1.0);
		// Louder music also makes the hills taller, and hills dip as well as rise, so the lift
		// is measured over many rows, where they even out.
		let land = SCENES[0].land;
		let side = 0.6 * land.half_width;
		let (mut middle, mut bass_side, mut left, mut right) = (0.0, 0.0, 0.0, 0.0);
		for row in 0..200 {
			let z = row as f32 * 1.7;
			let centre = valley_centre(z);
			let lift = |bands: &Bands, x: f32| {
				ground_height(x, z, bands, &land) - ground_height(x, z, &even(0.0), &land)
			};
			middle += lift(&bass, centre) / 200.0;
			bass_side += lift(&bass, centre - side).abs();
			// The treble shows at the far end of the music's spread.
			let edge = MUSIC_SPREAD * land.half_width;
			left += lift(&treble, centre - edge) / 200.0;
			right += lift(&treble, centre + edge) / 200.0;
		}
		assert!(middle > SPECTRUM_LIFT * 0.7, "{middle}");
		assert!(bass_side < 1e-3, "{bass_side}");
		// The same on both sides of the middle.
		assert!(left > 0.0 && right > 0.0);
		assert!(
			(left - right).abs() < 0.3 * left.max(right),
			"{left} {right}"
		);
	}

	#[test]
	fn rows_keep_the_music_of_the_moment_the_line_passed() {
		let mut scene = played(5.0, -20.0, 0.0);
		let loud_row = last_shaped(scene.distance);
		for _ in 0..50 {
			scene.advance(
				Duration::from_millis(50),
				Transport::Playing,
				0.0,
				&steady(-100.0),
			);
		}
		let quiet_row = last_shaped(scene.distance);
		// Steady music stands at half height; silence lies flat.
		let loud = scene.music_in(loud_row);
		assert!(
			loud.iter().all(|&band| (band - 0.5).abs() < 0.05),
			"{loud:?}"
		);
		assert!(scene.music_in(quiet_row).iter().all(|&band| band < 0.01));
	}

	#[test]
	fn scenes_change_smoothly() {
		for number in 0..8 {
			let tour = Tour::new(number);
			let changing = tour.leg(SCENE_STRETCH + 0.9 * CHANGE_STRETCH);
			assert_eq!(changing.from, 0);
			// Most of the way through the change it is mostly the next scene.
			assert!(changing.share > 0.9);
			let mut last = tour.leg(0.0).land();
			for step in 1..(1.1 * JOURNEY) as usize {
				let land = tour.leg(step as f32).land();
				assert!((land.walls - last.walls).abs() < 0.25, "jump at {step}");
				assert!((land.camera - last.camera).abs() < 0.1, "jump at {step}");
				last = land;
			}
		}
	}

	#[test]
	fn most_scenes_are_deep_canyons_and_no_land_is_flat() {
		let deep = SCENES
			.iter()
			.filter(|scene| scene.land.walls > scene.land.half_width);
		assert!(deep.count() * 2 > SCENES.len());
		for (number, scene) in SCENES.iter().enumerate() {
			// The relief along the valley's middle, where there are no walls, in quiet music.
			let start = number as f32 * (SCENE_STRETCH + CHANGE_STRETCH);
			let heights = (0..400).map(|step| {
				let z = start + step as f32;
				ground_height(valley_centre(z), z, &even(0.0), &scene.land)
			});
			let (low, high) = heights.fold((f32::MAX, f32::MIN), |(low, high), height| {
				(low.min(height), high.max(height))
			});
			assert!(high - low > 0.7, "scene {number}: {}", high - low);
		}
	}

	#[test]
	fn the_two_walls_go_their_own_ways() {
		// Along the canyon, how much the walls differ from each other at the same distance.
		let land = SCENES[0].land;
		let difference: f32 = (0..200)
			.map(|step| {
				let z = step as f32 * 2.0;
				let height = |x: f32| ground_height(valley_centre(z) + x, z, &even(0.5), &land);
				(height(-9.0) - height(9.0)).abs() / 200.0
			})
			.sum();
		assert!(difference > 1.5, "{difference}");
	}

	/// How long after a kick drum starts the line's bass has risen `share` of the way to its top
	/// (seconds), with a picture 60 times a second.
	fn kick_delay(share: f32) -> f32 {
		use crate::spectrum::{measure, window_len};
		const RATE: u32 = 44_100;
		const BEAT_EVERY: f32 = 0.5;
		const FRAME: f32 = 1.0 / 60.0;
		// A kick twice a second (a low note that dies away quickly) over a quiet hum.
		let sound = |t: f32| {
			let since = t % BEAT_EVERY;
			let wave = |hz: f32| (t * hz * std::f32::consts::TAU).sin();
			0.7 * (-since / 0.08).exp() * wave(60.0) + 0.02 * wave(75.0) + 0.02 * wave(900.0)
		};
		let mut scene = CanyonScene::default();
		let mut heights = Vec::new();
		for frame in 0..600 {
			let now = frame as f32 * FRAME;
			let len = window_len(RATE);
			let samples: Vec<f32> = (0..len)
				.map(|i| sound((now - (len - i) as f32 / RATE as f32).max(0.0)))
				.collect();
			let bands = measure(&samples, RATE, CANYON_BANDS);
			let frame = Duration::from_secs_f32(FRAME);
			scene.advance(frame, Transport::Playing, 0.7, &bands);
			heights.push(scene.land_bands[0]);
		}
		// The last kick: from its start (at 9.5 s) on.
		let kick = &heights[570..];
		let top = kick.iter().copied().fold(0.0, f32::max);
		let bottom = kick[..6].iter().copied().fold(1.0, f32::min);
		let risen = kick
			.iter()
			.position(|&height| height >= bottom + share * (top - bottom))
			.expect("the bass rises to its top");
		risen as f32 * FRAME
	}

	#[test]
	fn the_line_jumps_when_a_kick_is_heard() {
		// The screen shows a picture about 10 ms after it is drawn.
		let early = PICTURE_LEAD.as_secs_f32() - 0.01;
		let half_way = kick_delay(0.5) - early;
		let nearly_up = kick_delay(0.9) - early;
		assert!(
			half_way.abs() < 0.02,
			"half way up {half_way} s after the kick"
		);
		assert!(
			(0.0..0.04).contains(&nearly_up),
			"nearly up {nearly_up} s after"
		);
	}

	#[test]
	fn a_beat_rises_quickly_and_sinks_slowly() {
		let steady_height = played(5.0, -20.0, 0.0).land_bands[0];
		let mut scene = played(5.0, -8.0, 0.15);
		let beat = scene.land_bands[0];
		assert!(beat > 0.8, "{beat}");
		for _ in 0..15 {
			let frame = Duration::from_millis(10);
			scene.advance(frame, Transport::Playing, 1.0, &steady(-20.0));
		}
		// As long after the beat, most of it still stands.
		let left = (scene.land_bands[0] - steady_height) / (beat - steady_height);
		assert!((0.5..0.9).contains(&left), "{left}");
	}

	#[test]
	fn land_beyond_the_line_is_quiet_and_land_behind_it_keeps_its_shape() {
		let mut scene = played(5.0, -8.0, 0.15);
		let line = last_shaped(scene.distance);
		// Nothing of the music shows before the line gets there.
		for row in line + 1..=newest_row(scene.distance) {
			assert_eq!(scene.music_in(row), even(0.0), "row {row}");
		}
		assert!(scene.music_in(line)[0] > 0.5);
		// Once the line has passed, new music doesn't change it.
		let shaped = scene.music_in(line);
		for _ in 0..100 {
			let frame = Duration::from_millis(10);
			scene.advance(frame, Transport::Playing, 1.0, &steady(-60.0));
		}
		assert!(last_shaped(scene.distance) > line + 3);
		assert_eq!(scene.music_in(line), shaped);
	}

	/// How alike two lists of numbers move: 1 is exactly together, 0 is not at all. (This is their
	/// "correlation".)
	fn alike(a: &[f32], b: &[f32]) -> f32 {
		let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
		let (mean_a, mean_b) = (mean(a), mean(b));
		let together = |a: &[f32], mean_a: f32, b: &[f32], mean_b: f32| -> f32 {
			let pairs = a.iter().zip(b);
			pairs.map(|(a, b)| (a - mean_a) * (b - mean_b)).sum()
		};
		let spread = together(a, mean_a, a, mean_a) * together(b, mean_b, b, mean_b);
		together(a, mean_a, b, mean_b) / spread.sqrt()
	}

	#[test]
	fn the_line_moves_with_the_music_and_not_with_the_hills_under_it() {
		// Half a minute of beats of different strengths, each band with its own rhythm.
		let sound = |time: f32, band: usize| {
			let every = 0.4 + 0.13 * (band % 4) as f32;
			let beat = (time / every).floor();
			let strength = unit(beat as u32 * 31 + band as u32);
			-34.0 + 20.0 * strength * (-(time - beat * every) / 0.12).exp()
		};
		for (number, scene) in SCENES.iter().enumerate() {
			let land = scene.land;
			for (across, least) in [(0.0, 0.95), (0.3, 0.95), (0.6, 0.9)] {
				let mut scene = CanyonScene::default();
				let (mut line, mut music) = (Vec::new(), Vec::new());
				for frame in 0..1800 {
					let time = frame as f32 / 60.0;
					let db: Vec<f32> = (0..CANYON_BANDS).map(|band| sound(time, band)).collect();
					let step = Duration::from_secs_f32(1.0 / 60.0);
					scene.advance(step, Transport::Playing, 0.6, &db);
					let z = scene.distance + LINE_AHEAD;
					let x = valley_centre(z) + across * land.half_width;
					line.push(ground_height(x, z, &scene.land_bands, &land));
					music.push(band_across(&scene.land_bands, across / MUSIC_SPREAD));
				}
				// How each moves over a tenth of a second: slow drifts don't distract from a beat.
				let moves = |v: &[f32]| -> Vec<f32> { v.windows(7).map(|w| w[6] - w[0]).collect() };
				let alike = alike(&moves(&line), &moves(&music));
				assert!(alike > least, "scene {number} at {across}: {alike}");
			}
		}
	}

	#[test]
	fn the_line_lies_on_the_land_it_leaves_behind() {
		let scene = played(5.0, -8.0, 0.15);
		let mut on_a_row = scene;
		// Fly to where a row is right under the line.
		let row = last_shaped(scene.distance);
		on_a_row.distance = row as f32 * ROW_SPACING - LINE_AHEAD;
		on_a_row.born_bands[born_slot(row)] = scene.land_bands;
		let camera = Camera::new(on_a_row.distance, on_a_row.tour, band(800.0, 400.0));
		let line = growing_edge(&on_a_row, &camera, COLUMN_SPACING);
		let columns = camera.columns(LINE_AHEAD, COLUMN_SPACING);
		let mut cache = GroundCache::default();
		cache.start_frame(0, 1);
		let ground = cache
			.row(row, Tour::new(0), columns, &on_a_row.music_in(row))
			.to_vec();
		let z = row as f32 * ROW_SPACING;
		let land = Row::new(z, Crest::Bare, &ground, columns.0, COLUMN_SPACING, &camera);
		for (line, land) in line.points.iter().zip(&land.points) {
			assert!((line.1 - land.1).abs() < 0.1, "{line:?} {land:?}");
		}
	}

	#[test]
	fn ridges_cool_as_they_leave_the_line() {
		assert_eq!(freshness(LINE_AHEAD), 1.0);
		assert!(freshness(LINE_AHEAD - 5.0) > freshness(LINE_AHEAD - 10.0));
		assert_eq!(freshness(LINE_AHEAD - COOLED), 0.0);
		assert_eq!(freshness(LINE_AHEAD + 1.0), 0.0);
	}

	#[test]
	fn slopes_facing_the_light_are_brighter_than_those_facing_away() {
		let facing = slope_shade(|x, _| -x, 0.0, 0.0);
		let level = slope_shade(|_, _| 0.0, 0.0, 0.0);
		let away = slope_shade(|x, _| 2.0 * x, 0.0, 0.0);
		assert!(facing < 0.05 && level < 0.1, "{facing} {level}");
		assert!(away > 0.7, "{away}");
	}

	#[test]
	fn rows_in_between_do_not_change_the_land() {
		let mut scene = played(5.0, -20.0, 0.0);
		scene.distance = 100.0;
		let camera = Camera::new(scene.distance, scene.tour, band(800.0, 400.0));
		let mut cache = GroundCache::default();
		cache.start_frame(0, 1);
		let mut rows = rows_in_view(&scene, &camera, &mut cache);
		rows.retain(|row| row.crest != Crest::Line);
		// Nearest first, evenly spread, and more of them close to the camera.
		assert!(rows.windows(2).all(|pair| pair[0].z < pair[1].z));
		let on_grid = |row: &Row| (row.z / ROW_SPACING).fract() == 0.0;
		let extra: Vec<usize> = rows
			.split(on_grid)
			.skip(1)
			.map(|between| between.len())
			.collect();
		let whole: Vec<&Row> = rows.iter().filter(|row| on_grid(row)).collect();
		assert_eq!(extra.len(), whole.len());
		for (row, extra) in whole.iter().zip(&extra) {
			assert_eq!(*extra, rows_between(row.ahead), "{} ahead", row.ahead);
		}
		assert!(extra[0] > 1 && extra[extra.len() - 1] == 0);
		// Those in between are no higher than the rows around them.
		for row in rows.iter().filter(|row| !on_grid(row)) {
			let around = whole.windows(2).find(|w| w[0].z < row.z && row.z < w[1].z);
			let around = around.expect("a row in between has rows around it");
			assert!(row.highest <= around[0].highest.max(around[1].highest) + 1e-3);
		}
	}

	#[test]
	fn shading_is_cut_only_where_it_really_turns() {
		let values = [0.0, 0.5, 1.0, 0.95, 1.0, 0.4, 0.0, 0.05, 0.6];
		let turns = turning_points(&values, 0.12);
		assert_eq!(turns.first(), Some(&0));
		assert_eq!(turns.last(), Some(&8));
		assert_eq!(turns, [0, 2, 6, 8]);
		assert_eq!(turning_points(&[0.3; 5], 0.12), [0, 4]);
	}

	#[test]
	fn pieces_of_a_curve_meet_at_the_same_place() {
		let points: Vec<Spot> = (0..6).map(|i| (i as f32 * 9.7, (i * i) as f32)).collect();
		let (left, right) = (piece(&points, 0, 2), piece(&points, 2, 5));
		assert_eq!(left.last(), right.first());
		assert_eq!((left[0], right.last()), (points[0], points.last()));
		// The cut is on the straight line between its two neighbours, which the curve touches there.
		let cut = right[0];
		assert_eq!(cut.0, cut.0.round());
		assert!((cut.1 - y_at(&points, cut.0)).abs() < 1e-3, "{cut:?}");
	}

	#[test]
	fn canyon_opens_at_dusk_with_a_blue_sky_a_sunset_and_blue_mist() {
		let dusk = CanyonColors::Classic.palette(Tour::new(0).leg(0.0));
		let hue = |color: Hsla| color.h * 360.0;
		assert!((200.0..=260.0).contains(&hue(dusk.sky)));
		assert!((10.0..=40.0).contains(&hue(dusk.horizon)));
		assert!((195.0..=230.0).contains(&hue(dusk.mist)));
	}

	#[test]
	fn theme_and_cover_colors_stay_the_same_in_every_scene() {
		let band = hsla(220.0 / 360.0, 0.2, 0.1, 1.0);
		let accent = hsla(40.0 / 360.0, 0.9, 0.6, 1.0);
		for colors in [
			CanyonColors::Theme { band, accent },
			CanyonColors::Dynamic {
				background: band,
				line: accent,
				light: None,
			},
		] {
			let first = colors.palette(Tour::new(0).leg(0.0));
			assert_eq!((first.sky, first.line), (band, accent));
			for step in 0..60 {
				let here = Tour::new(0).leg(step as f32 * JOURNEY / 60.0);
				assert_eq!(colors.palette(here), first);
			}
		}
	}

	#[test]
	fn every_scene_has_room_for_the_camera_wherever_a_tour_puts_it() {
		for (number, scene) in SCENES.iter().enumerate() {
			for step in 0..(JOURNEY / 2.0) as usize {
				let z = step as f32 * 2.0;
				let middle = valley_centre(z + STEER_AHEAD);
				for ahead in [0.0, 5.0, 10.0] {
					let below = ground_height(middle, z + ahead, &even(1.0), &scene.land);
					let clear = scene.land.camera - below;
					assert!(clear > 1.0, "scene {number}: {clear} clear at {z}");
				}
			}
		}
	}

	#[test]
	fn the_camera_flies_clear_of_the_ground() {
		let bounds = band(800.0, 400.0);
		for number in 0..8 {
			let tour = Tour::new(number);
			for step in 0..(JOURNEY as usize) {
				let camera = Camera::new(step as f32, tour, bounds);
				for ahead in [0.0, 5.0, 10.0] {
					let z = camera.z + ahead;
					let leg = tour.leg(z);
					let below = ground_height(camera.x, z, &even(1.0), &leg.land());
					let clear = camera.y - below;
					assert!(
						clear > 1.0,
						"{clear} clear at {z} on tour {number}, {leg:?}"
					);
				}
			}
		}
	}

	#[test]
	fn a_wide_band_uses_the_scenes_own_camera() {
		for scene in &SCENES {
			for (width, height) in [(1920.0, 1080.0), (800.0, 200.0), (1000.0, 800.0)] {
				let framing = Framing::new(width, height, &scene.land);
				let focal = height / 2.0 / TAN_HALF_VIEW;
				assert_eq!((framing.focal, framing.focal_up), (focal, focal));
				assert_eq!(framing.camera, scene.land.camera);
				assert_eq!(framing.horizon, scene.land.horizon);
			}
		}
	}

	#[test]
	fn a_tall_band_shows_both_walls_of_a_canyon_at_the_line() {
		let (width, height) = (1080.0, 2520.0);
		for (number, scene) in SCENES.iter().enumerate() {
			let framing = Framing::new(width, height, &scene.land);
			// How wide the space between the walls is on screen. (The open valleys are meant to
			// reach past the edges.)
			let canyon = scene.land.walls > scene.land.half_width;
			let between = 2.0 * scene.land.half_width * framing.focal / LINE_AHEAD;
			assert!(
				!canyon || between < width,
				"scene {number}: {between} pixels"
			);
			// The line crosses the middle part of the band, not its top or bottom.
			let line = framing.horizon + framing.focal_up * framing.camera / LINE_AHEAD / height;
			assert!(
				(0.35..0.7).contains(&line),
				"scene {number}: line at {line}"
			);
			assert!(framing.camera >= scene.land.camera);
		}
	}

	#[test]
	fn the_framing_changes_smoothly_as_a_window_is_made_narrower() {
		let land = SCENES[0].land;
		let mut last = Framing::new(1200.0, 1000.0, &land);
		for width in (300..1200).rev() {
			let next = Framing::new(width as f32, 1000.0, &land);
			assert!((next.focal - last.focal).abs() < 1.5, "{width}");
			assert!((next.focal_up - last.focal_up).abs() < 2.0, "{width}");
			assert!((next.camera - last.camera).abs() < 0.05, "{width}");
			assert!((next.horizon - last.horizon).abs() < 0.001, "{width}");
			last = next;
		}
	}

	#[test]
	fn level_ground_far_away_meets_the_horizon_and_near_ground_is_below_it() {
		let camera = Camera::new(0.0, Tour::new(0), band(800.0, 400.0));
		assert!((camera.level(0.0, 1e6) - camera.horizon).abs() < 0.1);
		assert!(camera.level(0.0, 20.0) > camera.level(0.0, 40.0));
		assert!(camera.level(0.0, 40.0) > camera.horizon);
		// Something as high as the camera is at the horizon, however near.
		assert_eq!(camera.level(camera.y, 3.0), camera.horizon);
	}

	#[test]
	fn rows_reach_past_both_edges_of_the_band() {
		for (width, height) in [(1200.0, 120.0), (800.0, 400.0), (400.0, 900.0)] {
			let spacing = column_step(width, height) as f32 * COLUMN_SPACING;
			for distance in [0.0, 333.0, 1234.0] {
				let camera = Camera::new(distance, Tour::new(0), band(width, height));
				for ahead in [NEAR_CLIP, 10.0, VIEW_DISTANCE] {
					let (first, last) = camera.columns(ahead, spacing);
					let left = camera.place(first as f32 * spacing, 0.0, ahead).0;
					let right = camera.place(last as f32 * spacing, 0.0, ahead).0;
					assert!(left < 0.0 && right > width, "{left}..{right}");
				}
			}
		}
	}

	#[test]
	fn a_very_wide_band_spaces_its_points_further_apart() {
		assert_eq!(column_step(1200.0, 400.0), 1);
		for (width, height) in [(800.0, 400.0), (3000.0, 100.0), (4000.0, 10.0)] {
			let camera = Camera::new(0.0, Tour::new(0), band(width, height));
			let spacing = column_step(width, height) as f32 * COLUMN_SPACING;
			let (first, last) = camera.columns(VIEW_DISTANCE, spacing);
			assert!(
				(last - first) as f32 <= FAR_COLUMNS + 5.0,
				"{width}x{height}"
			);
		}
	}

	#[test]
	fn a_rows_land_is_worked_out_once_and_never_changes() {
		let at = |height: f32| Ground { height, shade: 0.0 };
		let heights = |points: &[Ground]| -> Vec<f32> { points.iter().map(|p| p.height).collect() };
		let mut row = RowGround::default();
		let first = heights(row.span(-2, 1, |i| at(i as f32)));
		assert_eq!(first, [-2.0, -1.0, 0.0, 1.0]);
		// Points asked for before keep their heights; only new ones are worked out.
		let wider = heights(row.span(-3, 2, |_| at(9.0)));
		assert_eq!(wider, [9.0, -2.0, -1.0, 0.0, 1.0, 9.0]);
		assert_eq!(heights(row.span(0, 1, |_| at(7.0))), [0.0, 1.0]);
	}

	#[test]
	fn rows_are_forgotten_once_passed_or_when_the_points_move() {
		let mut cache = GroundCache::default();
		cache.start_frame(0, 1);
		for row in 0..5 {
			cache.row(row, Tour::new(0), (0, 3), &even(0.5));
		}
		cache.start_frame(3, 1);
		let mut kept: Vec<i64> = cache.rows.keys().copied().collect();
		kept.sort_unstable();
		assert_eq!(kept, [3, 4]);
		cache.start_frame(3, 2);
		assert!(cache.rows.is_empty());
	}

	#[test]
	fn a_ribbon_reaches_below_both_its_own_row_and_the_nearer_one() {
		let camera = Camera::new(0.0, Tour::new(0), band(300.0, 200.0));
		let row = |points: Vec<Spot>| Row {
			z: 10.0,
			ahead: 10.0,
			crest: Crest::Bare,
			shades: vec![0.0; points.len()],
			points,
			highest: 0.0,
		};
		let far = row(vec![
			(0.0, 50.0),
			(100.0, 50.0),
			(200.0, 90.0),
			(300.0, 90.0),
		]);
		let near = row(vec![(-50.0, 70.0), (350.0, 70.0)]);
		let foot = ribbon_foot(&far, Some(&near), &camera);
		for (spot, least) in foot.iter().zip([70.0, 70.0, 90.0, 90.0]) {
			assert!(spot.1 > least, "{foot:?}");
		}
		// The nearest row reaches past the bottom of the band.
		assert!(
			ribbon_foot(&near, None, &camera)
				.iter()
				.all(|spot| spot.1 > 200.0)
		);
	}

	#[test]
	fn a_line_is_followed_between_its_points_and_level_beyond_them() {
		let line = [(0.0, 10.0), (10.0, 20.0)];
		assert_eq!(y_at(&line, 5.0), 15.0);
		assert_eq!(y_at(&line, 0.0), 10.0);
		assert_eq!(y_at(&line, -5.0), 10.0);
		assert_eq!(y_at(&line, 99.0), 20.0);
	}

	#[test]
	fn fog_thickens_with_distance_and_hides_the_newest_land() {
		assert_eq!(fog(0.0), 0.0);
		assert!(fog(20.0) < fog(50.0));
		assert_eq!(fog(VIEW_DISTANCE), 1.0);
		assert_eq!(mist(0.0), 0.0);
		assert!(mist(10.0) < mist(40.0) && mist(VIEW_DISTANCE) <= MIST);
	}

	#[test]
	fn a_beat_sends_a_pulse_from_the_line_towards_the_camera() {
		// Right after a beat the light is at the line and hasn't reached the near ground.
		let beat = played(5.0, -8.0, 0.1);
		assert!(beat.pulse(LINE_AHEAD) > 0.5, "{}", beat.pulse(LINE_AHEAD));
		assert!(beat.pulse(5.0) < 0.1, "{}", beat.pulse(5.0));
		assert_eq!(beat.pulse(LINE_AHEAD + PULSE_BEYOND), 0.0);
		// Steady music has no beats, however loud.
		assert_eq!(played(5.0, -20.0, 0.0).pulse(LINE_AHEAD), 0.0);
		// It arrives once it has had time to run there.
		let mut later = beat;
		let run = (LINE_AHEAD - 5.0) / PULSE_SPEED;
		for _ in 0..(run * 100.0) as usize {
			later.advance(
				Duration::from_millis(10),
				Transport::Playing,
				1.0,
				&steady(-20.0),
			);
		}
		assert!(later.pulse(5.0) > 0.3, "{}", later.pulse(5.0));
	}

	#[test]
	fn pulses_run_at_the_same_pace_at_any_frame_rate() {
		let run = |frames: u32| {
			let mut scene = CanyonScene::default();
			for _ in 0..frames {
				let frame = Duration::from_secs(1) / frames;
				scene.advance(frame, Transport::Playing, 1.0, &steady(-20.0));
			}
			scene.newest_note as i64
		};
		assert!((run(30) - run(144)).abs() <= 1, "{} {}", run(30), run(144));
	}
}
