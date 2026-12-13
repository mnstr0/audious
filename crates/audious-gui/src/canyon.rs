//! The Canyon visualizer: a flight down a deep, winding canyon whose ground is drawn as
//! rows of glowing ridge lines. The music builds the valley floor: every new row rises out of
//! the haze at the far end shaped by the music's spectrum at that moment, then rolls towards
//! the camera between the canyon walls. Now and then the canyon opens into a wide valley and
//! closes again.
//!
//! The idea comes from the PS3's Canyon music visualizer, whose scene files describe a camera
//! looking down over terrain made strip by strip ahead of it, with a valley carved through it
//! (deep in the presets that look most like a canyon), ground coloured by height, a fine bumpy surface, a glowing line near the far end
//! of the land, distance fog and trails left by blending in earlier frames. Only those ideas are
//! borrowed: none of Sony's code, shaders or settings are used, and the shapes, numbers and
//! colours here are our own.
//!
//! **How the 3D works.** As in Lines (see [`crate::lines`]), the scene is kept in 3D here and
//! each frame every point is *projected* to where a camera would see it. This camera flies low,
//! down in the canyon below the tops of its walls, and tilts down ([`PITCH`]) to look along
//! the valley floor, so the horizon sits in the upper part of the band. The ground is a grid of heights: rows across the valley, [`ROW_SPACING`] apart,
//! fixed in the world, so they slide towards the camera as it flies forward. Rows are drawn
//! farthest first (the "painter's algorithm"), so nearer ground covers farther ground.
//!
//! **The ground.** Each point's height comes from [`ground_height`]: smooth random hills (our
//! own "value noise", see [`value_noise`]), stretched sideways into long ridges across the
//! flight, plus tall, steep walls on both sides of a valley that winds left and right (see
//! [`valley_centre`]). Each strip of ground between two rows is filled with colours worked out
//! per point:
//! - *Sunlight*: slopes facing the low sun are lit, the rest in shadow. A fine grain of tiny
//!   bumps is added to the lighting only (see [`grain`]), so the slopes look rough without
//!   needing more points.
//! - *Height*: the higher the ground, the more it takes on the peak colour, so ridge tops
//!   glow warmer than the hollows.
//! - *Rim light*: slopes seen edge-on catch the haze colour, like a Fresnel effect.
//! - *Haze*: the farther the ground, the more it fades into the haze, and the newest rows at
//!   the far end rise out of it.
//!
//! The top edge of every row is drawn as a thin *ridge line*.
//!
//! **The music.** Each row is "born" as it appears at the far end, and keeps the music of that
//! moment: how loud it was (see [`CanyonScene::born`]), which sets how brightly its ridge line
//! glows (fading as the row comes nearer), and how loud each of [`CANYON_BANDS`] frequency bands
//! was (see [`CanyonScene::bands`]). Across the valley floor the bass sits in the middle and
//! the bands rise through to the treble at the foot of the walls, the same on both sides (see
//! [`band_across`]); each band lifts the floor and raises taller hills where it is loud. A band
//! is measured against its own recent average (see [`band_height`]), so a kick drum lifts the
//! middle and a cymbal the sides in a quiet song as much as in a loud one. So the ground is a
//! record of the last few seconds of music, rolling towards you. A curtain of light stands
//! across the far end where the land is born, rising with the music. (This stands in for the
//! PS3's blending of earlier frames, which GPUI can't do.) The louder the music, the faster
//! the flight, too.
//!
//! **Canyon and valley.** The land takes turns (see [`openness`]): mostly a deep canyon, then
//! for a while an open valley, wider, with low, gentle walls and taller rolling hills, then the
//! canyon again. The turns are part of the land, so each change is seen coming at the far end
//! and rolls in smoothly. The camera flies about level with the canyon's rim and glides lower over the valley, and in Canyon's own
//! colours the evening turns airier (see [`mood`]). The firmware's terrain settings, which
//! include a valley shape, suggested the idea.
//!
//! Canyon draws in its own dusk colours; Theme Canyon takes the theme's band and accent colours
//! instead, and Dynamic Canyon the playing track's cover colours (see [`CanyonColours`]).

use std::time::Duration;

use crate::lava_lamp::mix;
use crate::lines::{eased, followed, unit};
use crate::state::Transport;

use gpui::{
	Bounds, ContentMask, Hsla, Path, PathBuilder, Pixels, Point, Window, fill, hsla,
	linear_color_stop, linear_gradient, point, px, size,
};

/// How far apart the rows of ground are, front to back (world units).
const ROW_SPACING: f32 = 1.25;
/// How many rows are drawn, so how far the camera sees (`ROWS * ROW_SPACING` world units).
const ROWS: usize = 48;
/// How far ahead the land ends, and new rows are born (world units).
const VIEW_DISTANCE: f32 = ROWS as f32 * ROW_SPACING;
/// How far apart the points along a row are (world units), before any widening for a very wide
/// band (see [`MAX_COLUMNS`]).
const COLUMN_SPACING: f32 = 1.5;
/// The most points along the farthest row. A very wide band spaces them further apart instead.
const MAX_COLUMNS: usize = 120;
/// Each strip of ground is filled in pieces this many points wide, each shaded from its left
/// border's colour to its right border's.
const PIECE_COLUMNS: usize = 4;
/// Half the camera's view from top to bottom, as the tangent of the angle (about 25 degrees).
const TAN_HALF_VIEW: f32 = 0.466;
/// How far the camera tilts down from level (radians, about 16 degrees), to look along the
/// valley floor.
const PITCH: f32 = 0.28;
/// The camera's height above the valley floor (world units) in the deep canyon: about level
/// with the tops of the walls (which rise to between about 7 and 13), looking along the canyon
/// from its rim.
const CAMERA_HEIGHT: f32 = 11.0;
/// How far ahead the camera aims along the valley (world units): it steers towards where the
/// valley will be, so it turns into bends a little early, like a driver looking ahead.
const LOOK_AHEAD: f32 = 6.0;
/// Points closer to the camera than this are not drawn (they would blow up to huge sizes).
const NEAR_CLIP: f32 = 0.3;
/// How fast the camera flies at full speed with no music (world units per second): new land
/// takes about 8 seconds to roll from the far end to the camera.
const FLIGHT_SPEED: f32 = 7.5;
/// How much faster it flies at full energy: 0.6 is 60% faster.
const MAX_SPEEDUP: f32 = 0.6;
/// How long the flight takes to reach full speed after play is pressed, and to drift to a halt
/// after a stop. (Pausing freezes it at once.)
const START_TIME: Duration = Duration::from_millis(800);
const SETTLE_TIME: Duration = Duration::from_millis(2000);
/// Once stopped, the scene keeps animating until the energy has faded below this.
const SETTLED_ENERGY: f32 = 0.01;
/// Half the valley's width, from its middle to where the walls have fully risen (world units).
const VALLEY_HALF_WIDTH: f32 = 12.0;
/// How high the canyon walls rise at most (world units above the valley floor).
const WALL_HEIGHT: f32 = 13.0;
/// Where the walls start and finish rising, as shares of [`VALLEY_HALF_WIDTH`] from the
/// valley's middle: closer together makes steeper walls.
const WALL_FOOT: f32 = 0.4;
const WALL_TOP: f32 = 0.95;
/// How far the valley winds to each side (world units).
const MEANDER: f32 = 7.0;
/// The land takes turns between a deep canyon and an open valley (see [`openness`]): this
/// many world units of canyon, then a change, then valley, then a change back. At
/// [`FLIGHT_SPEED`] that is about 90 seconds of canyon, 12 seconds of change and 40 seconds of
/// valley. The turns are part of the land, so each change rolls in from the far end.
const CANYON_STRETCH: f32 = 675.0;
const CHANGE_STRETCH: f32 = 90.0;
const VALLEY_STRETCH: f32 = 300.0;
/// In the open valley: how many times wider the floor is, how high the walls rise (a share of
/// [`WALL_HEIGHT`]), where they start rising (a share of the valley's half-width, so they
/// slope more gently), and how many times taller the hills are, so it is rolling country rather
/// than a flat plain.
const OPEN_WIDTH: f32 = 2.2;
const OPEN_WALLS: f32 = 0.3;
const OPEN_WALL_FOOT: f32 = 0.25;
const OPEN_HILLS: f32 = 1.5;
/// The camera's height over the open valley (world units), where the walls are low: above the
/// rolling hills, taking in the view.
const VALLEY_CAMERA_HEIGHT: f32 = 9.5;
/// How high the hills on the ground reach above and below their middle (world units, before
/// the music's swell), and how long a typical hill is, front to back.
const HILL_HEIGHT: f32 = 1.0;
const HILL_SIZE: f32 = 5.0;
/// How many times wider than long the hills are: stretched sideways into ridges that cross
/// the flight.
const HILL_STRETCH: f32 = 1.8;
/// How tall the hills are where the music's band is at its quietest and at its loudest (times
/// [`HILL_HEIGHT`], see [`swell`]).
const MIN_SWELL: f32 = 0.6;
const MAX_SWELL: f32 = 2.6;
/// How far the music lifts the valley floor where its band is at its loudest (world units, see
/// [`ground_height`]). Together with the hills, this draws the spectrum across the floor.
const SPECTRUM_LIFT: f32 = 2.2;
/// How many frequency bands of the music each new row records, bass first. Across the valley
/// the bass sits in the middle and the treble at the foot of the walls, the same on both sides.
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
/// The fine grain on the ground's surface, used for its lighting only: how high the tiny bumps
/// are and how wide (world units).
const GRAIN_HEIGHT: f32 = 0.22;
const GRAIN_SIZE: f32 = 0.8;
/// How far the highest ground takes on the peak colour (0 not at all, 1 fully).
const PEAK_TINT: f32 = 0.55;
/// How wide a typical stretch of wall is before it gets higher or lower (world units).
const MESA_SIZE: f32 = 14.0;
/// The direction the sunlight comes from: low, from the right and a little behind the camera,
/// so the left wall is lit and the right one in shadow. (Not quite one unit long; it is
/// normalised where it is used.)
const SUN: (f32, f32, f32) = (0.7, 0.5, -0.45);
/// How lit the ground is in full shadow, as a share of the way from the shadow colour to the
/// sunlit one.
const AMBIENT: f32 = 0.12;
/// How strongly slopes seen edge-on catch the haze colour (0 not at all, 1 fully).
const RIM: f32 = 0.6;
/// The haze: ground nearer than `HAZE_NEAR` is clear, and it thickens towards `HAZE_FAR`
/// (beyond the end of the land, so the far land is hazy but still seen).
const HAZE_NEAR: f32 = 4.0;
const HAZE_FAR: f32 = 1.5 * VIEW_DISTANCE;
/// Over this last stretch before the end of the land (world units), new rows rise fully out
/// of the haze, so they don't pop into view.
const BIRTH_FADE: f32 = 3.0 * ROW_SPACING;
/// How much the haze dims the glow of the ridges and the curtain (0 not at all, 1 as much as
/// everything else), so the music still shows far away.
const GLOW_HAZE: f32 = 0.5;
/// How visible the ridge lines are without any glow from the music, before haze.
const RIDGE_ALPHA: f32 = 0.3;
/// A ridge line's width at [`WIDTH_DEPTH`] world units away (pixels); nearer ones are wider,
/// farther ones thinner, but never outside `MIN_WIDTH..MAX_WIDTH`.
const RIDGE_WIDTH: f32 = 1.2;
const WIDTH_DEPTH: f32 = 10.0;
const MIN_WIDTH: f32 = 0.5;
const MAX_WIDTH: f32 = 3.0;
/// How far ahead of the camera the curtain of light stands (world units): just inside the far
/// end of the land, where new rows are born.
const LINE_AHEAD: f32 = VIEW_DISTANCE - ROW_SPACING;
/// How many rows' birth energies are remembered. Must cover every row that is drawn.
const BORN: usize = 64;
// Checked when the program is built: every row on screen has its energy remembered.
const _: () = assert!(ROWS + 2 < BORN);
/// How quickly a ridge's glow fades as it comes towards the camera: after this distance (world
/// units) it is down to about a third.
const TRAIL: f32 = 18.0;
/// How much brighter a ridge is with full glow (added to its visibility), and the faint, wider
/// halo drawn under a glowing ridge: `(times the width, how visible at full glow)`.
const GLOW_ALPHA: f32 = 0.9;
const GLOW_HALO: (f32, f32) = (4.0, 0.3);
/// The curtain's height with no music and at full energy (world units above the ground).
const CURTAIN_LOW: f32 = 0.4;
const CURTAIN_HIGH: f32 = 6.0;
/// How visible the bottom of the curtain is with no music and at full energy (its top fades to
/// nothing), and the line of light along its foot: `(times a ridge's width, how visible)`.
const CURTAIN_ALPHA: (f32, f32) = (0.15, 0.55);
const FOOT_LINE: (f32, f32) = (2.0, 0.95);
const FOOT_HALO: (f32, f32) = (6.0, 0.25);

/// The colours Canyon is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CanyonColours {
	/// Canyon's own colours: a desert at dusk, a deep violet sky fading to a warm haze, with
	/// golden lines.
	Classic,
	/// Theme Canyon: the theme's band colour for the sky and the shadows, its accent colour for
	/// the lines and the light.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Canyon: colours from the playing track's cover. `background` is the sky and the
	/// shadows, `line` the lines, and `light` (a third cover colour, if it has one) the haze
	/// and sunlit slopes.
	Dynamic {
		background: Hsla,
		line: Hsla,
		light: Option<Hsla>,
	},
}

impl CanyonColours {
	/// The sky at the top of the band, where the land ahead is `open` (see [`openness`]).
	fn sky(self, open: f32) -> Hsla {
		match self {
			CanyonColours::Classic => mood(
				hsla(250.0 / 360.0, 0.45, 0.07, 1.0),
				hsla(225.0 / 360.0, 0.45, 0.14, 1.0),
				open,
			),
			CanyonColours::Theme { band, .. } => band,
			CanyonColours::Dynamic { background, .. } => background,
		}
	}

	/// The haze far away, which is also the sky's colour at the horizon, where the land is
	/// `open`.
	fn haze(self, open: f32) -> Hsla {
		match self {
			CanyonColours::Classic => mood(
				hsla(16.0 / 360.0, 0.5, 0.3, 1.0),
				hsla(28.0 / 360.0, 0.4, 0.42, 1.0),
				open,
			),
			CanyonColours::Theme { band, accent } => mix(band, accent, 0.3),
			CanyonColours::Dynamic {
				background,
				line,
				light,
			} => mix(background, light.unwrap_or(line), 0.35),
		}
	}

	/// Ground in full shadow, where the land is `open`.
	fn shadow(self, open: f32) -> Hsla {
		match self {
			CanyonColours::Classic => mood(
				hsla(255.0 / 360.0, 0.35, 0.05, 1.0),
				hsla(235.0 / 360.0, 0.3, 0.09, 1.0),
				open,
			),
			CanyonColours::Theme { band, .. } => band,
			CanyonColours::Dynamic { background, .. } => background,
		}
	}

	/// Ground in full sunlight, where the land is `open`.
	fn sunlit(self, open: f32) -> Hsla {
		match self {
			CanyonColours::Classic => mood(
				hsla(22.0 / 360.0, 0.5, 0.3, 1.0),
				hsla(40.0 / 360.0, 0.4, 0.36, 1.0),
				open,
			),
			CanyonColours::Theme { band, accent } => mix(band, accent, 0.4),
			CanyonColours::Dynamic {
				background,
				line,
				light,
			} => mix(background, light.unwrap_or(line), 0.5),
		}
	}

	/// The highest ground, where the land is `open`: ridge tops take on this colour (see
	/// [`PEAK_TINT`]).
	fn peak(self, open: f32) -> Hsla {
		match self {
			CanyonColours::Classic => mood(
				hsla(34.0 / 360.0, 0.65, 0.52, 1.0),
				hsla(45.0 / 360.0, 0.55, 0.6, 1.0),
				open,
			),
			CanyonColours::Theme { band, accent } => mix(band, accent, 0.75),
			CanyonColours::Dynamic {
				background,
				line,
				light,
			} => mix(background, light.unwrap_or(line), 0.75),
		}
	}

	/// The ridge lines and the curtain of light.
	fn line(self) -> Hsla {
		match self {
			CanyonColours::Classic => hsla(38.0 / 360.0, 0.95, 0.68, 1.0),
			CanyonColours::Theme { accent, .. } => accent,
			CanyonColours::Dynamic { line, .. } => line,
		}
	}
}

/// Canyon's own colour `canyon` in the deep canyon, turning into `valley` as the land opens
/// out (`open`, see [`openness`]): an airier evening over the open valley, with a lighter,
/// bluer sky and paler slopes.
fn mood(canyon: Hsla, valley: Hsla, open: f32) -> Hsla {
	mix(canyon, valley, open)
}

/// Where the flight is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanyonScene {
	/// How far the camera has flown (world units). It only grows while the scene moves, so
	/// pausing and resuming carries on from the same picture.
	distance: f32,
	/// How fast the camera flies, from 0 (still) to 1 (full speed).
	speed: f32,
	/// How loud the music has been lately, smoothed, from 0 to 1 (see [`crate::lines::level`]).
	energy: f32,
	/// The energy each row was born with, by row number (see [`born_slot`]).
	born: [f32; BORN],
	/// The music's shape right now: each band's height from 0 to 1 (see [`band_height`]),
	/// smoothed so it follows the beat without jitter.
	bands: Bands,
	/// Each band's recent average loudness (decibels), or `None` before any music has been heard.
	averages: Option<Bands>,
	/// The bands each row was born with, by row number (see [`born_slot`]).
	born_bands: [Bands; BORN],
}

/// How loud each of the [`CANYON_BANDS`] frequency bands is, bass first.
type Bands = [f32; CANYON_BANDS];

impl Default for CanyonScene {
	fn default() -> Self {
		CanyonScene {
			distance: 0.0,
			speed: 0.0,
			energy: 0.0,
			born: [0.0; BORN],
			bands: [0.0; CANYON_BANDS],
			averages: None,
			born_bands: [[0.0; CANYON_BANDS]; BORN],
		}
	}
}

impl CanyonScene {
	/// Move the flight on by `elapsed` real time, with the music at `level` (0 to 1, see
	/// [`crate::lines::level`]) and each frequency band at `band_db` (decibels, bass first, see
	/// [`crate::spectrum::measure`]; empty without music). Playing eases up to full speed and
	/// follows the music; stopping eases down to a halt and lets the energy and the bands fade;
	/// pausing freezes everything at once. Every row born at the far end keeps the energy and
	/// the bands of that moment (see [`Self::born`] and [`Self::bands`]). Returns whether the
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
		// The rows born at the far end this step. (After a very long step, only the newest
		// ones can be remembered, and only those are near enough to be seen.)
		let first = newest_row(before) + 1;
		let last = newest_row(self.distance);
		for row in first.max(last - BORN as i64 + 1)..=last {
			self.born[born_slot(row)] = self.energy;
			self.born_bands[born_slot(row)] = self.bands;
		}
		let settled = self.bands.iter().all(|&band| band <= SETTLED_ENERGY);
		transport == Transport::Playing
			|| self.speed > 0.0
			|| self.energy > SETTLED_ENERGY
			|| !settled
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
		}
	}

	/// The energy row number `row` was born with (0 to 1). Rows not born yet (just beyond the
	/// far end) are being born now, so they get the energy of this moment; rows too old to be
	/// remembered (long behind the camera) get 0.
	fn born(&self, row: i64) -> f32 {
		let newest = newest_row(self.distance);
		if row > newest {
			self.energy
		} else if newest - row >= BORN as i64 {
			0.0
		} else {
			self.born[born_slot(row)]
		}
	}

	/// The bands row number `row` was born with (see [`band_height`]). Rows not born yet get
	/// the bands of this moment; rows too old to be remembered lie flat.
	fn bands(&self, row: i64) -> Bands {
		let newest = newest_row(self.distance);
		if row > newest {
			self.bands
		} else if newest - row >= BORN as i64 {
			[0.0; CANYON_BANDS]
		} else {
			self.born_bands[born_slot(row)]
		}
	}

	/// How brightly row number `row`'s ridge glows (0 to 1): the energy it was born with,
	/// fading the further it has come since.
	fn glow(&self, row: i64) -> f32 {
		let age = (newest_row(self.distance) - row).max(0) as f32 * ROW_SPACING;
		self.born(row) * (-age / TRAIL).exp()
	}
}

/// The number of the farthest row drawn after flying `distance`: the newest row born.
fn newest_row(distance: f32) -> i64 {
	row_at(distance) + ROWS as i64
}

/// The number of the last row at or before `z` (world units along the flight).
fn row_at(z: f32) -> i64 {
	(z / ROW_SPACING).floor() as i64
}

/// Where row number `row`'s birth energy is kept in [`CanyonScene::born`]. Rows [`BORN`]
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
fn value_noise(x: f32, z: f32) -> f32 {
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

/// Hills of several sizes added together (big ones with smaller ones on top), from 0 to just
/// under 1.
fn hills(x: f32, z: f32) -> f32 {
	0.6 * value_noise(x, z)
		+ 0.3 * value_noise(2.1 * x + 5.2, 2.1 * z + 1.3)
		+ 0.1 * value_noise(4.3 * x + 9.7, 4.3 * z + 3.1)
}

/// How open the land is at `z` along the flight: 0 a deep canyon, 1 an open valley, easing
/// smoothly from one to the other over [`CHANGE_STRETCH`]. It starts in the canyon.
fn openness(z: f32) -> f32 {
	let opens = CANYON_STRETCH;
	let open = opens + CHANGE_STRETCH;
	let closes = open + VALLEY_STRETCH;
	let closed = closes + CHANGE_STRETCH;
	let along = z.rem_euclid(closed);
	if along < closes {
		smoothstep(opens, open, along)
	} else {
		1.0 - smoothstep(closes, closed, along)
	}
}

/// `a` moved `share` (0 to 1) of the way to `b`.
fn lerp(a: f32, b: f32, share: f32) -> f32 {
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

/// The music's height (0 to 1) `across` the valley (0 its middle, 1 its edge, see
/// [`VALLEY_HALF_WIDTH`]) in a row born with `bands`: the bass in the middle, rising through
/// the bands to the treble at the top of the walls, blending between neighbouring bands.
fn band_across(bands: &Bands, across: f32) -> f32 {
	let place = (across / WALL_TOP).clamp(0.0, 1.0) * (CANYON_BANDS - 1) as f32;
	let below = (place.floor() as usize).min(CANYON_BANDS - 1);
	let above = (below + 1).min(CANYON_BANDS - 1);
	let along = place - below as f32;
	bands[below] + (bands[above] - bands[below]) * along
}

/// How tall the hills are (times [`HILL_HEIGHT`]) where the music is `music` high (0 to 1).
fn swell(music: f32) -> f32 {
	MIN_SWELL + (MAX_SWELL - MIN_SWELL) * music
}

/// The height of the ground (world units) at `(x, z)` in a row born with `bands`: the valley's
/// walls, which rise from its middle to its edges, taller in some stretches than others; hills
/// everywhere, taller where the music was loud (see [`swell`]); and the floor lifted by the
/// music, so the row's spectrum shows across it (see [`band_across`]).
///
/// Where the land opens into a valley (see [`openness`]), the floor is wider, the walls lower
/// and gentler, and the hills taller.
fn ground_height(x: f32, z: f32, bands: &Bands) -> f32 {
	let open = openness(z);
	let half_width = VALLEY_HALF_WIDTH * lerp(1.0, OPEN_WIDTH, open);
	let across = (x - valley_centre(z)).abs() / half_width;
	let rise = smoothstep(lerp(WALL_FOOT, OPEN_WALL_FOOT, open), WALL_TOP, across);
	let walls = WALL_HEIGHT * lerp(1.0, OPEN_WALLS, open);
	let mesa = 0.55 + 0.45 * value_noise(x / MESA_SIZE + 31.0, z / MESA_SIZE);
	let hill = hills(x / (HILL_SIZE * HILL_STRETCH), z / HILL_SIZE);
	let hill_height = HILL_HEIGHT * lerp(1.0, OPEN_HILLS, open);
	let music = band_across(bands, across);
	walls * rise * mesa + hill_height * swell(music) * (2.0 * hill - 1.0) + SPECTRUM_LIFT * music
}

/// The fine grain on the ground at `(x, z)` (world units, up to [`GRAIN_HEIGHT`]): tiny bumps
/// used only to light the ground, standing in for a bumpy surface texture.
fn grain(x: f32, z: f32) -> f32 {
	GRAIN_HEIGHT * value_noise(x / GRAIN_SIZE + 71.0, z / GRAIN_SIZE)
}

/// How high `height` is, from 0 (the valley floor or lower) to 1 (as high as the land goes).
fn height_share(height: f32) -> f32 {
	smoothstep(0.0, HIGHEST, height)
}

/// The highest the ground can be (world units): the canyon's walls with hills on top, or the
/// valley's taller hills, whichever is higher.
const HIGHEST: f32 = WALL_HEIGHT + HILL_HEIGHT * OPEN_HILLS * MAX_SWELL + SPECTRUM_LIFT;

/// The camera: where it is and how it turns 3D points into screen positions.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Camera {
	x: f32,
	y: f32,
	z: f32,
	/// How strongly points are enlarged: a point one unit away and one unit up (from the
	/// camera's point of view) is drawn this many pixels above the middle of the band.
	focal: f32,
	/// The middle of the band on screen (pixels).
	centre_x: f32,
	centre_y: f32,
}

impl Camera {
	/// The camera after flying `distance`, for a band of the given size and position: steering
	/// along the valley, at [`CAMERA_HEIGHT`] above its floor, gliding to [`VALLEY_CAMERA_HEIGHT`]
	/// where the land opens out.
	fn new(distance: f32, left: f32, top: f32, width: f32, height: f32) -> Self {
		Camera {
			x: valley_centre(distance + LOOK_AHEAD),
			y: lerp(CAMERA_HEIGHT, VALLEY_CAMERA_HEIGHT, openness(distance)),
			z: distance,
			focal: height / 2.0 / TAN_HALF_VIEW,
			centre_x: left + width / 2.0,
			centre_y: top + height / 2.0,
		}
	}

	/// Where the horizon (level ground infinitely far ahead) is on screen (pixels from the top
	/// of the window). The camera tilts down, so it is above the middle of the band.
	fn horizon(self) -> f32 {
		self.centre_y - self.focal * PITCH.tan()
	}
}

/// Where the 3D point `(x, y, z)` appears on screen (pixels), and how far it is from the camera
/// along its view, or `None` if it is behind (or too close to) the camera.
///
/// The camera tilts down by [`PITCH`], so its "forward" leans down a little and its "up" leans
/// forward. A point's distance along forward is its depth; along up, its height in the picture.
/// Height goes up, screen y goes down, hence the minus sign.
fn project(camera: Camera, x: f32, y: f32, z: f32) -> Option<(f32, f32, f32)> {
	let (dx, dy, dz) = (x - camera.x, y - camera.y, z - camera.z);
	let (sin, cos) = PITCH.sin_cos();
	let depth = dz * cos - dy * sin;
	if depth < NEAR_CLIP {
		return None;
	}
	let up = dy * cos + dz * sin;
	let screen_x = camera.centre_x + camera.focal * dx / depth;
	let screen_y = camera.centre_y - camera.focal * up / depth;
	Some((screen_x, screen_y, depth))
}

/// How hazy ground `ahead` world units in front of the camera is: 0 clear, 1 fully hazed. It
/// thickens with distance, and the newest rows at the very end of the land rise out of it.
fn haze(ahead: f32) -> f32 {
	let distance = smoothstep(HAZE_NEAR, HAZE_FAR, ahead);
	let birth = smoothstep(VIEW_DISTANCE - BIRTH_FADE, VIEW_DISTANCE, ahead);
	distance.max(birth)
}

/// How much of a glow survives the haze `ahead` world units in front of the camera (see
/// [`GLOW_HAZE`]).
fn glow_clear(ahead: f32) -> f32 {
	1.0 - GLOW_HAZE * haze(ahead)
}

/// How wide a ridge line `ahead` world units in front of the camera is drawn (pixels).
fn ridge_width(ahead: f32) -> f32 {
	(RIDGE_WIDTH * WIDTH_DEPTH / ahead.max(0.1)).clamp(MIN_WIDTH, MAX_WIDTH)
}

/// `(x, y, z)` scaled to one unit long.
fn normalised(x: f32, y: f32, z: f32) -> (f32, f32, f32) {
	let length = (x * x + y * y + z * z).sqrt().max(f32::EPSILON);
	(x / length, y / length, z / length)
}

/// How the ground at `(x, z)` is lit: `(sunlight, rim)`, each 0 to 1. Sunlight is how directly
/// the slope faces the sun; rim is how edge-on the camera sees it (raised to a power so only
/// slopes seen nearly side-on catch it).
fn lighting(x: f32, z: f32, bands: &Bands, camera: Camera) -> (f32, f32) {
	// Which way the slope faces (its "normal"), from how steeply it rises across and along,
	// grain included.
	let step = 0.5;
	let surface = |x: f32, z: f32| ground_height(x, z, bands) + grain(x, z);
	let height = surface(x, z);
	let across = (surface(x + step, z) - height) / step;
	let along = (surface(x, z + step) - height) / step;
	let normal = normalised(-across, 1.0, -along);
	let sun = normalised(SUN.0, SUN.1, SUN.2);
	let sunlight = (normal.0 * sun.0 + normal.1 * sun.1 + normal.2 * sun.2).max(0.0);
	let eye = normalised(camera.x - x, camera.y - height, camera.z - z);
	let facing = (normal.0 * eye.0 + normal.1 * eye.1 + normal.2 * eye.2).abs();
	(sunlight, (1.0 - facing).powi(3))
}

/// The ground's colour at `(x, z)`, where it is `height` high in a row born with `bands`,
/// `ahead` world units in front of the camera.
fn ground_colour(
	(x, z, height): (f32, f32, f32),
	bands: &Bands,
	ahead: f32,
	camera: Camera,
	colours: CanyonColours,
) -> Hsla {
	let (sunlight, rim) = lighting(x, z, bands, camera);
	let open = openness(z);
	let lit = mix(
		colours.shadow(open),
		colours.sunlit(open),
		AMBIENT + (1.0 - AMBIENT) * sunlight,
	);
	let peaked = mix(lit, colours.peak(open), PEAK_TINT * height_share(height));
	let rimmed = mix(peaked, colours.haze(open), RIM * rim);
	mix(rimmed, colours.haze(open), haze(ahead))
}

/// What every part of the picture needs to place itself.
#[derive(Debug, Clone, Copy)]
struct View {
	camera: Camera,
	/// Half the band's width in world units at one unit from the camera.
	half_width: f32,
	/// How far apart the points along a row are (world units).
	column_spacing: f32,
	scene: CanyonScene,
	colours: CanyonColours,
}

impl View {
	/// The column numbers (points along a row, counted from the world's middle) a row `ahead`
	/// world units in front of the camera needs: wide enough to reach past both edges of the
	/// band even where the walls rise near the camera. Columns are fixed in the world, so a
	/// point keeps its place (and height) as its row comes nearer.
	fn columns(self, ahead: f32) -> (i64, i64) {
		let reach = self.half_width * (ahead + CAMERA_HEIGHT + WALL_HEIGHT) * 1.1
			+ 2.0 * self.column_spacing;
		let left = ((self.camera.x - reach) / self.column_spacing).floor() as i64;
		let right = ((self.camera.x + reach) / self.column_spacing).ceil() as i64;
		(left, right)
	}
}

/// One row of ground, worked out for this frame.
struct Row {
	/// How far in front of the camera it is (world units).
	ahead: f32,
	/// Its first column's number (see [`View::columns`]).
	first: i64,
	/// Where each point is on screen, left to right (`None` behind the camera).
	points: Vec<Option<Point<Pixels>>>,
	/// The ground's colour at each point.
	colours: Vec<Hsla>,
	/// How brightly its ridge line glows from the music (0 to 1).
	glow: f32,
}

impl Row {
	/// Row number `number`. It reaches far enough sideways to cover the strip between it and
	/// the next row behind it too, which is wider on screen.
	fn new(number: i64, view: View) -> Self {
		let z = number as f32 * ROW_SPACING;
		let ahead = z - view.camera.z;
		let (first, last) = view.columns(ahead + ROW_SPACING);
		let bands = view.scene.bands(number);
		let mut points = Vec::new();
		let mut colours = Vec::new();
		for column in first..=last {
			let x = column as f32 * view.column_spacing;
			let y = ground_height(x, z, &bands);
			points.push(project(view.camera, x, y, z).map(|(sx, sy, _)| point(px(sx), px(sy))));
			colours.push(ground_colour(
				(x, z, y),
				&bands,
				ahead,
				view.camera,
				view.colours,
			));
		}
		Row {
			ahead,
			first,
			points,
			colours,
			glow: view.scene.glow(number),
		}
	}

	/// Column number `column`'s place in this row's lists, if the row reaches it.
	fn index(&self, column: i64) -> Option<usize> {
		let index = usize::try_from(column - self.first).ok()?;
		(index < self.points.len()).then_some(index)
	}
}

/// Paint `scene` into `bounds` in `colours`: the sky, then the ground farthest row first, each
/// row's strip of ground and its ridge line, with the curtain of light slotted in where it
/// stands.
pub fn paint_canyon(
	bounds: Bounds<Pixels>,
	scene: CanyonScene,
	colours: CanyonColours,
	window: &mut Window,
) {
	// The sky takes its mood from the land at the far end, which fades into it.
	let far = openness(scene.distance + VIEW_DISTANCE);
	window.paint_quad(fill(bounds, colours.haze(far)));
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let top = f32::from(bounds.origin.y);
	let camera = Camera::new(
		scene.distance,
		f32::from(bounds.origin.x),
		top,
		width,
		height,
	);
	// The sky: from the haze at the horizon up to the sky colour at the top. (An angle of 0
	// runs the gradient upwards: the first colour at the bottom.)
	let sky_height = (camera.horizon() - top).min(height);
	if sky_height > 0.0 {
		let sky = Bounds::new(bounds.origin, size(bounds.size.width, px(sky_height)));
		window.paint_quad(fill(
			sky,
			linear_gradient(
				0.0,
				linear_color_stop(colours.haze(far), 0.0),
				linear_color_stop(colours.sky(far), 1.0),
			),
		));
	}
	let half_width = width / 2.0 / camera.focal;
	let mut view = View {
		camera,
		half_width,
		column_spacing: COLUMN_SPACING,
		scene,
		colours,
	};
	// A very wide band would need a lot of points per row; space them further apart instead.
	loop {
		let (left, right) = view.columns(HAZE_FAR + ROW_SPACING);
		if right - left <= MAX_COLUMNS as i64 {
			break;
		}
		view.column_spacing *= 2.0;
	}
	let nearest = row_at(camera.z) + 1;
	let rows: Vec<Row> = (0..ROWS as i64)
		.map(|i| Row::new(nearest + i, view))
		.collect();
	let curtain_z = scene.distance + LINE_AHEAD;
	let mut curtain_drawn = false;
	// Paths can reach outside the band, so clip them to it.
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		for (i, row) in rows.iter().enumerate().rev() {
			if let Some(behind) = rows.get(i + 1) {
				paint_strip(row, behind, bounds, window);
			}
			// The curtain stands on the strip just painted (between this row and the one
			// behind it), in front of everything farther away.
			if !curtain_drawn && row.ahead + camera.z < curtain_z {
				paint_curtain(view, window);
				curtain_drawn = true;
			}
			paint_ridge(row, colours, window);
		}
	});
}

/// Paint the strip of ground between `row` and the row `behind` it, in pieces
/// [`PIECE_COLUMNS`] points wide. Each piece is shaded from the colour at its left border to
/// the colour at its right, so the light changes smoothly along the strip. Pieces entirely
/// outside `bounds` are skipped.
fn paint_strip(row: &Row, behind: &Row, bounds: Bounds<Pixels>, window: &mut Window) {
	let count = row.points.len();
	let mut start = 0;
	while start + 1 < count {
		let end = (start + PIECE_COLUMNS).min(count - 1);
		paint_piece(row, behind, start, end, bounds, window);
		start = end;
	}
}

/// Paint one piece of a strip: `row`'s points `start..=end`, and the same columns of the row
/// `behind` it.
fn paint_piece(
	row: &Row,
	behind: &Row,
	start: usize,
	end: usize,
	bounds: Bounds<Pixels>,
	window: &mut Window,
) {
	let column = |index: usize| row.first + index as i64;
	let (Some(back_start), Some(back_end)) =
		(behind.index(column(start)), behind.index(column(end)))
	else {
		return;
	};
	let front = &row.points[start..=end];
	let back = &behind.points[back_start..=back_end];
	let outline: Option<Vec<Point<Pixels>>> =
		front.iter().chain(back.iter().rev()).copied().collect();
	let Some(outline) = outline else {
		return; // part of it is behind the camera
	};
	if !overlaps(&outline, bounds) {
		return;
	}
	let Some(path) = fill_path(&outline) else {
		return;
	};
	let left = mix(row.colours[start], behind.colours[back_start], 0.5);
	let right = mix(row.colours[end], behind.colours[back_end], 0.5);
	// An angle of 90 runs the gradient to the right: the first colour on the left.
	window.paint_path(
		path,
		linear_gradient(
			90.0,
			linear_color_stop(left, 0.0),
			linear_color_stop(right, 1.0),
		),
	);
}

/// Whether any part of the shape around `points` could be inside `bounds`: false only when all
/// of them lie past the same edge.
fn overlaps(points: &[Point<Pixels>], bounds: Bounds<Pixels>) -> bool {
	let all = |test: &dyn Fn(&Point<Pixels>) -> bool| points.iter().all(test);
	!(all(&|p| p.x < bounds.left())
		|| all(&|p| p.x > bounds.right())
		|| all(&|p| p.y < bounds.top())
		|| all(&|p| p.y > bounds.bottom()))
}

/// Paint `row`'s ridge line, glowing with the music it passed the curtain with.
fn paint_ridge(row: &Row, colours: CanyonColours, window: &mut Window) {
	let clear = 1.0 - haze(row.ahead);
	let glow = row.glow * glow_clear(row.ahead);
	if clear <= 0.0 && glow <= 0.0 {
		return;
	}
	let width = ridge_width(row.ahead);
	let line = colours.line();
	for run in runs(&row.points) {
		if glow > 0.01 {
			let (wider, visible) = GLOW_HALO;
			if let Some(path) = stroke_path(&run, width * wider) {
				window.paint_path(path, line.opacity(glow * visible));
			}
		}
		let alpha = (RIDGE_ALPHA * clear + GLOW_ALPHA * glow).min(1.0);
		if let Some(path) = stroke_path(&run, width) {
			window.paint_path(path, line.opacity(alpha));
		}
	}
}

/// Paint the curtain of light [`LINE_AHEAD`] in front of the camera, where the land is born: a
/// band rising from the ground, highest and brightest when the music is loud, fading upwards
/// to nothing, with a bright line of light along its foot.
fn paint_curtain(view: View, window: &mut Window) {
	let z = view.scene.distance + LINE_AHEAD;
	let energy = view.scene.energy;
	let lift = CURTAIN_LOW + (CURTAIN_HIGH - CURTAIN_LOW) * energy;
	let (first, last) = view.columns(LINE_AHEAD);
	let bands = view.scene.bands(row_at(z));
	let mut foot = Vec::new();
	let mut top = Vec::new();
	for column in first..=last {
		let x = column as f32 * view.column_spacing;
		let ground = ground_height(x, z, &bands);
		let (Some((fx, fy, _)), Some((tx, ty, _))) = (
			project(view.camera, x, ground, z),
			project(view.camera, x, ground + lift, z),
		) else {
			continue;
		};
		foot.push(point(px(fx), px(fy)));
		top.push(point(px(tx), px(ty)));
	}
	let clear = glow_clear(LINE_AHEAD);
	let line = view.colours.line();
	let bottom_alpha = (CURTAIN_ALPHA.0 + (CURTAIN_ALPHA.1 - CURTAIN_ALPHA.0) * energy) * clear;
	let outline: Vec<Point<Pixels>> = foot.iter().chain(top.iter().rev()).copied().collect();
	if let Some(path) = fill_path(&outline) {
		// Upwards: solid at the foot, gone at the top.
		window.paint_path(
			path,
			linear_gradient(
				0.0,
				linear_color_stop(line.opacity(bottom_alpha), 0.0),
				linear_color_stop(line.opacity(0.0), 1.0),
			),
		);
	}
	let width = ridge_width(LINE_AHEAD);
	let brightness = (0.5 + 0.5 * energy) * clear;
	for (wider, visible) in [FOOT_HALO, FOOT_LINE] {
		if let Some(path) = stroke_path(&foot, width * wider) {
			window.paint_path(path, line.opacity(visible * brightness));
		}
	}
}

/// The unbroken stretches of `points`: split wherever a point is missing (behind the camera).
fn runs(points: &[Option<Point<Pixels>>]) -> Vec<Vec<Point<Pixels>>> {
	let mut runs = Vec::new();
	let mut current = Vec::new();
	for p in points {
		match p {
			Some(p) => current.push(*p),
			None if !current.is_empty() => runs.push(std::mem::take(&mut current)),
			None => {}
		}
	}
	if !current.is_empty() {
		runs.push(current);
	}
	runs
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

/// The filled shape inside `outline`, or `None` if there is nothing to draw.
fn fill_path(outline: &[Point<Pixels>]) -> Option<Path<Pixels>> {
	let (first, rest) = outline.split_first()?;
	if rest.len() < 2 {
		return None;
	}
	let mut path = PathBuilder::fill();
	path.move_to(*first);
	for p in rest {
		path.line_to(*p);
	}
	path.close();
	path.build().ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn camera() -> Camera {
		Camera::new(0.0, 0.0, 0.0, 800.0, 400.0)
	}

	/// The lowest the ground can be (world units): the bottom of the valley's tallest hills.
	const LOWEST: f32 = -HILL_HEIGHT * OPEN_HILLS * MAX_SWELL;

	/// Every band at the same height.
	fn even(height: f32) -> Bands {
		[height; CANYON_BANDS]
	}

	/// Every band at `db` decibels.
	fn steady(db: f32) -> Vec<f32> {
		vec![db; CANYON_BANDS]
	}

	#[test]
	fn a_point_straight_along_the_view_lands_in_the_middle() {
		let c = camera();
		// Ten units along the camera's tilted "forward".
		let (sin, cos) = PITCH.sin_cos();
		let (x, y, depth) = project(c, c.x, c.y - 10.0 * sin, c.z + 10.0 * cos).unwrap();
		assert!((x - 400.0).abs() < 1e-3);
		assert!((y - 200.0).abs() < 1e-2, "y = {y}");
		assert!((depth - 10.0).abs() < 1e-3);
	}

	#[test]
	fn level_ground_far_away_meets_the_horizon_above_the_middle() {
		let c = camera();
		let (_, y, _) = project(c, c.x, c.y, c.z + 1e6).unwrap();
		assert!((y - c.horizon()).abs() < 0.1, "y = {y}");
		assert!(c.horizon() < 200.0);
	}

	#[test]
	fn a_point_behind_the_camera_is_not_drawn() {
		let c = camera();
		assert_eq!(project(c, c.x, c.y, c.z - 1.0), None);
		assert_eq!(project(c, c.x, c.y, c.z + NEAR_CLIP / 2.0), None);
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
	fn the_walls_rise_above_the_valley_floor() {
		let (mut floor, mut walls) = (0.0, 0.0);
		for step in 0..200 {
			let z = step as f32 * 3.0;
			let centre = valley_centre(z);
			floor += ground_height(centre, z, &even(0.5));
			walls += ground_height(centre - 1.5 * VALLEY_HALF_WIDTH, z, &even(0.5));
			walls += ground_height(centre + 1.5 * VALLEY_HALF_WIDTH, z, &even(0.5));
		}
		assert!(
			walls / 2.0 > floor + 200.0 * 6.0,
			"floor {floor}, walls {walls}"
		);
	}

	#[test]
	fn the_camera_flies_clear_of_the_ground() {
		for step in 0..5000 {
			let distance = step as f32 * 0.4;
			let c = Camera::new(distance, 0.0, 0.0, 800.0, 400.0);
			let below = ground_height(c.x, c.z, &even(1.0));
			assert!(c.y > below + 1.5, "{below} under the camera at {distance}");
		}
	}

	#[test]
	fn the_ground_stays_within_its_limits() {
		for step in 0..4000 {
			let x = step as f32 * 0.13 - 260.0;
			let z = step as f32 * 0.29;
			for music in [0.0, 0.5, 1.0] {
				let h = ground_height(x, z, &even(music));
				assert!((LOWEST..=HIGHEST).contains(&h), "{h}");
			}
		}
	}

	#[test]
	fn farther_ground_is_hazier_and_the_farthest_fully_hazed() {
		assert_eq!(haze(0.0), 0.0);
		assert!(haze(10.0) < haze(30.0));
		assert!(haze(VIEW_DISTANCE - BIRTH_FADE) < 0.9);
		assert_eq!(haze(VIEW_DISTANCE), 1.0);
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
	fn rows_are_born_with_the_music_of_the_moment_and_keep_it() {
		let mut scene = CanyonScene::default();
		for _ in 0..100 {
			scene.advance(
				Duration::from_millis(50),
				Transport::Playing,
				1.0,
				&steady(-20.0),
			);
		}
		let loud_row = newest_row(scene.distance);
		assert!(scene.born(loud_row) > 0.9);
		for _ in 0..100 {
			scene.advance(
				Duration::from_millis(50),
				Transport::Playing,
				0.0,
				&steady(-100.0),
			);
		}
		let quiet_row = newest_row(scene.distance);
		assert!(scene.born(quiet_row) < 0.1);
		assert!(
			scene.born(loud_row) > 0.9,
			"the loud row remembers its music"
		);
		// Steady music stands at half height; silence lies flat.
		let loud = scene.bands(loud_row);
		assert!(
			loud.iter().all(|&band| (band - 0.5).abs() < 0.05),
			"{loud:?}"
		);
		assert!(scene.bands(quiet_row).iter().all(|&band| band < 0.01));
	}

	#[test]
	fn land_born_in_loud_music_is_taller() {
		// The relief (highest minus lowest point) across the valley floor, where there are no
		// walls, along many rows.
		let relief = |bands: &Bands| {
			let mut total = 0.0;
			for row in 0..100 {
				let z = row as f32 * 2.3;
				let centre = valley_centre(z);
				let heights: Vec<f32> = (0..=20)
					.map(|i| ground_height(centre + (i as f32 - 10.0) * 0.5, z, bands))
					.collect();
				let high = heights.iter().copied().fold(f32::MIN, f32::max);
				let low = heights.iter().copied().fold(f32::MAX, f32::min);
				total += high - low;
			}
			total
		};
		assert!(relief(&even(1.0)) > 2.0 * relief(&even(0.0)));
	}

	#[test]
	fn ridges_glow_brightest_when_newly_born_and_fade_coming_nearer() {
		let mut scene = CanyonScene::default();
		for _ in 0..200 {
			scene.advance(Duration::from_millis(50), Transport::Playing, 1.0, &[]);
		}
		let newest = newest_row(scene.distance);
		let just_born = scene.glow(newest);
		let nearer = scene.glow(newest - 15);
		assert!(just_born > 0.9, "{just_born}");
		assert!(nearer > 0.0 && nearer < just_born);
	}

	#[test]
	fn quiet_music_leaves_dimmer_ridges_than_loud_music() {
		let mut quiet = CanyonScene::default();
		let mut loud = CanyonScene::default();
		for _ in 0..200 {
			quiet.advance(Duration::from_millis(50), Transport::Playing, 0.1, &[]);
			loud.advance(Duration::from_millis(50), Transport::Playing, 1.0, &[]);
		}
		let near = |s: &CanyonScene| s.glow(newest_row(s.distance) - 2);
		assert!(near(&loud) > near(&quiet) * 3.0);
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
	fn the_bass_lifts_the_middle_of_the_valley_and_the_treble_its_sides() {
		let mut bass = even(0.0);
		bass[0] = 1.0;
		let mut treble = even(0.0);
		treble[CANYON_BANDS - 1] = 1.0;
		assert_eq!(band_across(&bass, 0.0), 1.0);
		assert_eq!(band_across(&bass, 0.5), 0.0);
		assert_eq!(band_across(&treble, 0.0), 0.0);
		assert_eq!(band_across(&treble, WALL_TOP), 1.0);
		// Louder music also makes the hills taller, and hills dip as well as rise, so the lift
		// is measured over many rows, where they even out.
		let side = 0.6 * VALLEY_HALF_WIDTH;
		let (mut middle, mut bass_side, mut left, mut right) = (0.0, 0.0, 0.0, 0.0);
		for row in 0..200 {
			let z = row as f32 * 1.7;
			let centre = valley_centre(z);
			let lift = |bands: &Bands, x: f32| {
				ground_height(x, z, bands) - ground_height(x, z, &even(0.0))
			};
			middle += lift(&bass, centre) / 200.0;
			bass_side += lift(&bass, centre - side).abs();
			// The treble shows near the walls.
			let wall_foot = 0.9 * VALLEY_HALF_WIDTH;
			left += lift(&treble, centre - wall_foot) / 200.0;
			right += lift(&treble, centre + wall_foot) / 200.0;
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
		assert!(scene.bands.iter().all(|&band| band <= SETTLED_ENERGY));
	}

	#[test]
	fn the_land_takes_turns_between_canyon_and_valley_smoothly() {
		assert_eq!(openness(0.0), 0.0, "the flight starts in the canyon");
		assert_eq!(openness(CANYON_STRETCH - 1.0), 0.0);
		let valley = CANYON_STRETCH + CHANGE_STRETCH + VALLEY_STRETCH / 2.0;
		assert_eq!(openness(valley), 1.0);
		let cycle = CANYON_STRETCH + VALLEY_STRETCH + 2.0 * CHANGE_STRETCH;
		assert_eq!(openness(cycle + 10.0), openness(10.0), "and round again");
		// Mostly canyon.
		let samples = 2000;
		let open_share = (0..samples)
			.filter(|i| openness(*i as f32 / samples as f32 * cycle) > 0.5)
			.count() as f32
			/ samples as f32;
		assert!(open_share > 0.25 && open_share < 0.4, "{open_share}");
		// Smooth: no jumps from one row to the next.
		for step in 0..((2.0 * cycle / ROW_SPACING) as usize) {
			let z = step as f32 * ROW_SPACING;
			let change = (openness(z + ROW_SPACING) - openness(z)).abs();
			assert!(change < 0.05, "a jump of {change} at {z}");
		}
	}

	#[test]
	fn the_valley_has_lower_walls_further_out_but_is_never_flat() {
		let canyon = 200.0;
		let valley = CANYON_STRETCH + CHANGE_STRETCH + 100.0;
		let around = |z0: f32, measure: &dyn Fn(f32) -> f32| {
			(0..60).map(|i| measure(z0 + i as f32 * 2.0)).sum::<f32>() / 60.0
		};
		// Where the canyon's walls stand, the valley is still open floor.
		let wall = |z: f32| ground_height(valley_centre(z) + VALLEY_HALF_WIDTH, z, &even(0.5));
		assert!(around(valley, &wall) < 0.5 * around(canyon, &wall));
		// The valley's own walls, much further out, are lower than the canyon's.
		let far_wall = |z: f32| {
			ground_height(
				valley_centre(z) + 1.2 * VALLEY_HALF_WIDTH * OPEN_WIDTH,
				z,
				&even(0.5),
			)
		};
		assert!(around(valley, &far_wall) < 0.6 * around(canyon, &wall));
		// Rolling hills: the floor's relief is at least as big as in the canyon.
		let relief = |z: f32| {
			let centre = valley_centre(z);
			let heights: Vec<f32> = (0..=20)
				.map(|i| ground_height(centre + (i as f32 - 10.0) * 0.5, z, &even(0.5)))
				.collect();
			heights.iter().copied().fold(f32::MIN, f32::max)
				- heights.iter().copied().fold(f32::MAX, f32::min)
		};
		assert!(around(valley, &relief) >= around(canyon, &relief));
	}

	#[test]
	fn the_camera_flies_along_the_canyon_rim_and_lower_over_the_valley() {
		let canyon = Camera::new(200.0, 0.0, 0.0, 800.0, 400.0);
		let valley = Camera::new(
			CANYON_STRETCH + CHANGE_STRETCH + 100.0,
			0.0,
			0.0,
			800.0,
			400.0,
		);
		assert_eq!(canyon.y, CAMERA_HEIGHT);
		assert_eq!(valley.y, VALLEY_CAMERA_HEIGHT);
	}

	#[test]
	fn canyons_own_colours_turn_airier_over_the_valley_but_the_themes_stay() {
		let classic = CanyonColours::Classic;
		assert!(classic.sky(1.0).l > classic.sky(0.0).l);
		assert!(classic.haze(1.0).l > classic.haze(0.0).l);
		let theme = CanyonColours::Theme {
			band: hsla(0.6, 0.3, 0.1, 1.0),
			accent: hsla(0.1, 0.8, 0.6, 1.0),
		};
		for colour in [
			|c: CanyonColours, open| c.sky(open),
			|c: CanyonColours, open| c.haze(open),
			|c: CanyonColours, open| c.shadow(open),
			|c: CanyonColours, open| c.sunlit(open),
			|c: CanyonColours, open| c.peak(open),
		] {
			assert_eq!(colour(theme, 0.0), colour(theme, 1.0));
		}
	}

	#[test]
	fn the_far_glow_shows_through_the_haze() {
		assert!(glow_clear(LINE_AHEAD) >= 1.0 - GLOW_HAZE);
		assert!(glow_clear(LINE_AHEAD) > 1.0 - haze(LINE_AHEAD));
	}

	#[test]
	fn higher_ground_counts_as_higher() {
		assert_eq!(height_share(-1.0), 0.0);
		assert!(height_share(2.0) < height_share(5.0));
		assert_eq!(height_share(HIGHEST), 1.0);
	}

	#[test]
	fn a_long_jump_only_remembers_the_newest_rows() {
		let mut scene = CanyonScene::default();
		scene.advance(Duration::from_secs(1), Transport::Playing, 1.0, &[]);
		// Far more rows than can be remembered pass at once; nothing panics, and the newest
		// rows glow.
		scene.speed = 1.0;
		scene.advance(Duration::from_secs(600), Transport::Playing, 1.0, &[]);
		assert!(scene.glow(newest_row(scene.distance)) > 0.0);
	}

	#[test]
	fn rows_reach_past_both_edges_of_the_band() {
		let c = camera();
		let view = View {
			camera: c,
			half_width: 400.0 / c.focal,
			column_spacing: COLUMN_SPACING,
			scene: CanyonScene::default(),
			colours: CanyonColours::Classic,
		};
		for number in [2, 10, 39] {
			let row = Row::new(number, view);
			let xs: Vec<f32> = row
				.points
				.iter()
				.flatten()
				.map(|p| f32::from(p.x))
				.collect();
			let (left, right) = (xs[0], xs[xs.len() - 1]);
			assert!(left < 0.0 && right > 800.0, "row {number}: {left}..{right}");
		}
	}

	#[test]
	fn runs_split_where_points_are_missing() {
		let p = |x: f32| Some(point(px(x), px(0.0)));
		let points = [None, p(1.0), p(2.0), None, None, p(3.0)];
		let found = runs(&points);
		assert_eq!(found.len(), 2);
		assert_eq!(found[0].len(), 2);
		assert_eq!(found[1].len(), 1);
	}

	#[test]
	fn shapes_off_one_edge_are_skipped() {
		let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(100.0)));
		let left = [point(px(-5.0), px(10.0)), point(px(-1.0), px(90.0))];
		let across = [point(px(-5.0), px(10.0)), point(px(50.0), px(90.0))];
		assert!(!overlaps(&left, bounds));
		assert!(overlaps(&across, bounds));
	}
}
