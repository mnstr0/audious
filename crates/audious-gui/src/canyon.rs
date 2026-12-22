//! The Canyon visualizer: a flight down a deep, winding canyon whose ground is drawn as
//! rows of glowing ridge lines. The music builds the valley floor: every new row rises out of
//! the haze at the far end shaped by the music's spectrum at that moment, then rolls towards
//! the camera between the canyon walls. Now and then the canyon opens into a wide valley and
//! closes again.
//!
//! The idea comes from the PS3's Canyon music visualizer, whose scene files describe a camera
//! looking down over terrain made strip by strip ahead of it, with a valley carved through it
//! (deep in the presets that look most like a canyon), ground colored by height, a fine bumpy surface, a glowing line near the far end
//! of the land, distance fog and trails left by blending in earlier frames. Only those ideas are
//! borrowed: none of Sony's code, shaders or settings are used, and the shapes, numbers and
//! colors here are our own.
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
//! [`valley_centre`]). Each strip of ground between two rows is filled with colors worked out
//! per point:
//! - *Sunlight*: a low evening sun stands ahead and to the right, just above the band (see
//!   [`SUN`]). Slopes facing it are lit, the rest in shadow, so the slopes facing the camera are
//!   mostly backlit. A fine grain of tiny bumps is added to the lighting only (see [`grain`]),
//!   so the slopes look rough without needing more points.
//! - *Cast shadows*: walls and hills throw long shadows back towards the camera, with soft
//!   edges. Each point walks a few steps towards the sun to see whether the land hides it, an
//!   idea borrowed from ray tracing (see [`sunlit_share`]).
//! - *Height*: the higher the ground, the more it takes on the peak color, so ridge tops
//!   glow warmer than the hollows.
//! - *Sky light*: out of the sun, ground is lit by the sky, more where it faces up and sees
//!   more sky, so the foot of a cliff and the hollows between hills are darker than open ground
//!   (see [`sky_view`]). In Canyon's own colors this light is cool, like a dusk sky.
//! - *Rim light*: slopes seen edge-on catch a warm light, the peak color turning to the
//!   sun's towards the sun, as backlit edges do (see [`rim_color`]).
//! - *Mist*: a mist lies on the canyon floor, thicker the farther away, the way real haze
//!   builds up. It stays low, so the walls and the hilltops rise clear of it, and it thins
//!   away where the canyon opens into a valley (see [`mist`]). Looking towards the sun, it
//!   glows in the sun's color, and a soft glow stands in the sky around the sun just above
//!   the band. The newest rows at the far end rise out of the sky at the horizon, which in
//!   Canyon's own colors is a sunset glow under a deep blue sky.
//!
//! The top edge of every row is drawn as a thin *ridge line*.
//!
//! **Detail.** Every row has its points the same distance apart, fixed in the world, so a
//! point keeps its place and height from the moment its row is born and the land never
//! changes shape as it comes nearer. The spacing depends only on the band's shape (see
//! [`column_step`]). The strips of ground between rows are filled in colored pieces about the
//! same width on screen, so far away a piece spans more points than close up (see
//! [`piece_points`]): fewer pieces is less work for the GPU. Where the land folds over a
//! crest, a piece is split, and the ground beyond the crest (which the crest hides anyway) is
//! left out (see [`split_at_folds`]). A point's height, slope and
//! shadow never change once its row is born, so each is worked out only once (see
//! [`GroundCache`]).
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
//! colors the evening turns airier (see [`mood`]). The firmware's terrain settings, which
//! include a valley shape, suggested the idea.
//!
//! Canyon draws in its own dusk colors; Theme Canyon takes the theme's band and accent colors
//! instead, and Dynamic Canyon the playing track's cover colors (see [`CanyonColors`]).

use std::collections::HashMap;
use std::time::Duration;

use crate::lava_lamp::mix;
use crate::lines::{eased, followed, unit};
use crate::state::Transport;

use gpui::{
	Bounds, BoxShadow, ContentMask, Corners, FillOptions, FillRule, Hsla, Path, PathBuilder,
	PathStyle, Pixels, Point, Window, fill, hsla, linear_color_stop, linear_gradient, point, px,
	size,
};

/// How far apart the rows of ground are, front to back (world units).
const ROW_SPACING: f32 = 1.25;
/// How many rows are drawn, so how far the camera sees (`ROWS * ROW_SPACING` world units).
const ROWS: usize = 48;
/// How far ahead the land ends, and new rows are born (world units).
const VIEW_DISTANCE: f32 = ROWS as f32 * ROW_SPACING;
/// How far apart the points along a row are at their closest (world units). A very wide band
/// spaces them further apart (see [`FAR_COLUMNS`]).
const COLUMN_SPACING: f32 = 1.5;
/// The most points the farthest row (the widest) may have. The points are spaced the same in
/// every row, so each point keeps its place and height as its row comes nearer and the land
/// never changes shape; a very wide band spaces them further apart instead (see
/// [`column_step`]).
const FAR_COLUMNS: f32 = 240.0;
/// Each strip of ground is filled in pieces about this wide on screen (pixels), each shaded
/// from its left border's color to its right border's (see [`piece_points`]). Fewer, wider
/// pieces are less work for the GPU; narrower ones show the light (shadows most of all) more
/// sharply.
const PIECE_PIXELS: f32 = 320.0;
/// The most points one piece may span.
const MAX_PIECE_POINTS: i64 = 64;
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
/// How far the highest ground takes on the peak color (0 not at all, 1 fully).
const PEAK_TINT: f32 = 0.55;
/// How wide a typical stretch of wall is before it gets higher or lower (world units).
const MESA_SIZE: f32 = 14.0;
/// The direction the sunlight comes from: a low evening sun (about 19 degrees up), ahead and to
/// the right, just above the top of the band. Shadows stretch back towards the camera and to the
/// left, and the slopes facing the camera are mostly backlit. (Not quite one unit long; it is
/// normalised where it is used, see [`sun_direction`].)
const SUN: (f32, f32, f32) = (0.55, 0.33, 0.77);
/// Cast shadows (see [`sunlit_share`]): how many steps the walk towards the sun takes at most,
/// how long the first step is (world units), and how much longer each step is than the one
/// before. Together they reach about 60 units, far enough for the tallest wall's shadow.
const SHADOW_STEPS: usize = 16;
const SHADOW_FIRST_STEP: f32 = 0.6;
const SHADOW_GROWTH: f32 = 1.22;
/// How soft shadow edges are: smaller is softer. Ground that the walk towards the sun passes
/// only just above is in partial shadow, like the soft edge of a shadow from a low sun.
const SHADOW_SHARPNESS: f32 = 4.0;
/// How far above its ground a point starts its walk to the sun (world units), so a slope
/// doesn't shadow itself.
const SHADOW_LIFT: f32 = 0.1;
/// How lit ground out of the sun is by the sky alone, at most (flat, open ground that sees the
/// whole sky), as a share of the way from the shadow color to the sunlit one. Ground that sees
/// less sky (walls, hollows, the foot of a cliff) gets less (see [`GroundPoint::sky`]).
const SKY_LIGHT: f32 = 0.4;
/// How far to each side a point looks for land hiding the sky (world units), across the valley,
/// where the walls are (see [`sky_view`]).
const SKY_REACH: [f32; 2] = [3.0, 8.0];
/// In Canyon's own colors: how far ground lit only by the sky takes on the sky's cool color.
const SKY_TINT: f32 = 0.35;
/// How strongly slopes seen edge-on catch the rim light (0 not at all, 1 fully; see
/// [`rim_color`]).
const RIM: f32 = 0.6;
/// The haze: ground nearer than `HAZE_NEAR` (world units) is clear; beyond, each unit of
/// distance hides `HAZE_DENSITY` of what is left, so it builds up the way real haze does (see
/// [`distance_haze`]).
const HAZE_NEAR: f32 = 4.0;
const HAZE_DENSITY: f32 = 0.016;
/// The mist lies on the canyon floor: ground up to `MIST_DEEP` high (world units) is in all of
/// it, and it thins away to nothing by `MIST_TOP`, so the walls rise clear of it (see
/// [`mist`]).
const MIST_DEEP: f32 = 1.0;
const MIST_TOP: f32 = 3.5;
/// Theme and Dynamic Canyon's haze is a mix of their colors made paler (see [`paler`]):
/// lifted this share of the way to white, keeping this share of its colorfulness.
const HAZE_LIFT: f32 = 0.35;
const HAZE_SATURATION: f32 = 0.35;
/// How far ahead the rows are sized for (world units, see [`column_step`]): well beyond the end
/// of the land, so even the farthest row reaches past both edges of the band.
const HAZE_FAR: f32 = 1.5 * VIEW_DISTANCE;
/// Light from the low sun scattered by the haze towards the camera: looking straight at the
/// sun, the haze takes on this much of the sun's color, less the further from it you look
/// (falling off with this power, so only near the sun's direction).
const SUN_SCATTER: f32 = 0.6;
const SCATTER_POWER: i32 = 4;
/// The glow around the sun (just above the top right of the band): how wide, as a share of the
/// band's height, and how strong.
const SUN_GLOW_SIZE: f32 = 2.4;
const SUN_GLOW_ALPHA: f32 = 0.45;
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

/// The colors Canyon is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CanyonColors {
	/// Canyon's own colors: a desert at dusk, a deep blue sky fading to a pale blue haze, with
	/// golden lines.
	Classic,
	/// Theme Canyon: the theme's band color for the sky and the shadows, its accent color for
	/// the lines and the light.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Canyon: colors from the playing track's cover. `background` is the sky and the
	/// shadows, `line` the lines, and `light` (a third cover color, if it has one) the haze
	/// and sunlit slopes.
	Dynamic {
		background: Hsla,
		line: Hsla,
		light: Option<Hsla>,
	},
}

impl CanyonColors {
	/// The sky at the top of the band, where the land ahead is `open` (see [`openness`]).
	fn sky(self, open: f32) -> Hsla {
		match self {
			CanyonColors::Classic => mood(
				hsla(250.0 / 360.0, 0.45, 0.07, 1.0),
				hsla(225.0 / 360.0, 0.45, 0.14, 1.0),
				open,
			),
			CanyonColors::Theme { band, .. } => band,
			CanyonColors::Dynamic { background, .. } => background,
		}
	}

	/// The mist on the canyon floor, where the land is `open` (see [`mist`]).
	///
	/// Haze is paler, greyer and lighter than the land behind it, so far land visibly fades
	/// into mist (in Canyon's own colors, a soft grey-blue dusk mist, the sky's color).
	fn haze(self, open: f32) -> Hsla {
		match self {
			CanyonColors::Classic => mood(
				hsla(215.0 / 360.0, 0.22, 0.5, 1.0),
				hsla(205.0 / 360.0, 0.18, 0.58, 1.0),
				open,
			),
			CanyonColors::Theme { band, accent } => paler(mix(band, accent, 0.45), band),
			CanyonColors::Dynamic {
				background,
				line,
				light,
			} => paler(mix(background, light.unwrap_or(line), 0.45), background),
		}
	}

	/// The sky's color at the horizon, where the land is `open`: the newest land at the far
	/// end rises out of it (see [`birth_fade`]). In Canyon's own colors, a sunset glow under
	/// the deep blue sky; Theme and Dynamic Canyon use their haze.
	fn horizon(self, open: f32) -> Hsla {
		match self {
			CanyonColors::Classic => mood(
				hsla(16.0 / 360.0, 0.5, 0.3, 1.0),
				hsla(28.0 / 360.0, 0.4, 0.42, 1.0),
				open,
			),
			CanyonColors::Theme { .. } | CanyonColors::Dynamic { .. } => self.haze(open),
		}
	}

	/// Ground in full shadow, where the land is `open`.
	fn shadow(self, open: f32) -> Hsla {
		match self {
			CanyonColors::Classic => mood(
				hsla(255.0 / 360.0, 0.35, 0.05, 1.0),
				hsla(235.0 / 360.0, 0.3, 0.09, 1.0),
				open,
			),
			CanyonColors::Theme { band, .. } => band,
			CanyonColors::Dynamic { background, .. } => background,
		}
	}

	/// Ground in full sunlight, where the land is `open`.
	fn sunlit(self, open: f32) -> Hsla {
		match self {
			CanyonColors::Classic => mood(
				hsla(22.0 / 360.0, 0.5, 0.3, 1.0),
				hsla(40.0 / 360.0, 0.4, 0.36, 1.0),
				open,
			),
			CanyonColors::Theme { band, accent } => mix(band, accent, 0.4),
			CanyonColors::Dynamic {
				background,
				line,
				light,
			} => mix(background, light.unwrap_or(line), 0.5),
		}
	}

	/// The highest ground, where the land is `open`: ridge tops take on this color (see
	/// [`PEAK_TINT`]).
	fn peak(self, open: f32) -> Hsla {
		match self {
			CanyonColors::Classic => mood(
				hsla(34.0 / 360.0, 0.65, 0.52, 1.0),
				hsla(45.0 / 360.0, 0.55, 0.6, 1.0),
				open,
			),
			CanyonColors::Theme { band, accent } => mix(band, accent, 0.75),
			CanyonColors::Dynamic {
				background,
				line,
				light,
			} => mix(background, light.unwrap_or(line), 0.75),
		}
	}

	/// In Canyon's own colors, the cool color ground lit only by the sky takes on (see
	/// [`SKY_TINT`]), where the land is `open`. The theme and cover colors have none, so they
	/// keep their own shadow colors.
	fn sky_light(self, open: f32) -> Option<Hsla> {
		match self {
			CanyonColors::Classic => Some(mood(
				hsla(242.0 / 360.0, 0.35, 0.24, 1.0),
				hsla(222.0 / 360.0, 0.35, 0.34, 1.0),
				open,
			)),
			CanyonColors::Theme { .. } | CanyonColors::Dynamic { .. } => None,
		}
	}

	/// The low sun's light: its glow in the sky and the haze lit by it.
	fn sun(self) -> Hsla {
		match self {
			CanyonColors::Classic => hsla(32.0 / 360.0, 0.95, 0.62, 1.0),
			CanyonColors::Theme { accent, .. } => accent,
			CanyonColors::Dynamic { line, light, .. } => light.unwrap_or(line),
		}
	}

	/// The ridge lines and the curtain of light.
	fn line(self) -> Hsla {
		match self {
			CanyonColors::Classic => hsla(38.0 / 360.0, 0.95, 0.68, 1.0),
			CanyonColors::Theme { accent, .. } => accent,
			CanyonColors::Dynamic { line, .. } => line,
		}
	}
}

/// `color` made into haze over a sky (and shadows) of `background`: lifted [`HAZE_LIFT`] of
/// the way to white and with [`HAZE_SATURATION`] of its colorfulness, and never darker than
/// `background` lifted the same way, so it is lighter and softer than the land even in a light
/// theme (where the shadows are the light background color).
fn paler(color: Hsla, background: Hsla) -> Hsla {
	let lifted = |l: f32| l + (1.0 - l) * HAZE_LIFT;
	hsla(
		color.h,
		color.s * HAZE_SATURATION,
		lifted(color.l).max(lifted(background.l)),
		1.0,
	)
}

/// Canyon's own color `canyon` in the deep canyon, turning into `valley` as the land opens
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

/// How much haze lies between the camera and something `ahead` world units in front of it,
/// where haze lies: 0 clear, 1 fully hazed. Each stretch of distance hides a share of what is
/// left (see [`HAZE_DENSITY`]). The newest rows at the very end of the land rise out of it.
fn distance_haze(ahead: f32) -> f32 {
	let distance = 1.0 - (-(ahead - HAZE_NEAR).max(0.0) * HAZE_DENSITY).exp();
	distance.max(birth_fade(ahead))
}

/// How far land `ahead` world units in front of the camera has faded into the sky at the
/// horizon: 1 for the newest rows at the very end of the land, which rise out of it, and 0
/// nearer than [`BIRTH_FADE`] from the end.
fn birth_fade(ahead: f32) -> f32 {
	smoothstep(VIEW_DISTANCE - BIRTH_FADE, VIEW_DISTANCE, ahead)
}

/// How misty ground `height` high and `ahead` world units in front of the camera is, where the
/// land is `open` (see [`openness`]): 0 clear, 1 fully misted. The mist lies only on the
/// canyon floor: it thins away up the walls (see [`MIST_TOP`]) and as the canyon opens into a
/// valley.
fn mist(ahead: f32, height: f32, open: f32) -> f32 {
	let distance = 1.0 - (-(ahead - HAZE_NEAR).max(0.0) * HAZE_DENSITY).exp();
	let on_floor = 1.0 - smoothstep(MIST_DEEP, MIST_TOP, height);
	distance * on_floor * (1.0 - open)
}

/// How much of a glow survives the haze `ahead` world units in front of the camera (see
/// [`GLOW_HAZE`]).
fn glow_clear(ahead: f32) -> f32 {
	1.0 - GLOW_HAZE * distance_haze(ahead)
}

/// How much of the sun's light the haze scatters towards the camera looking in `direction`
/// (one unit long): most looking straight at the sun, none looking away from it.
fn sun_scatter(direction: (f32, f32, f32)) -> f32 {
	let sun = sun_direction();
	let towards = (direction.0 * sun.0 + direction.1 * sun.1 + direction.2 * sun.2).max(0.0);
	SUN_SCATTER * towards.powi(SCATTER_POWER)
}

/// Where the sun is on screen from `camera` (pixels): a point very far along [`SUN`].
fn sun_on_screen(camera: Camera) -> Option<(f32, f32)> {
	let far = 10_000.0;
	let sun = sun_direction();
	let (x, y, z) = (
		camera.x + sun.0 * far,
		camera.y + sun.1 * far,
		camera.z + sun.2 * far,
	);
	project(camera, x, y, z).map(|(sx, sy, _)| (sx, sy))
}

/// How much of the sky the point `height` high at `x` sees (0 to 1): 1 on open ground, less
/// where land rises beside it across the valley (see [`SKY_REACH`]). `height_at(x)` gives the
/// ground's height across the point's row, so tests can give it made-up land. On each side, the
/// steepest rise counts: land rising at 45 degrees hides about a third of that side's sky.
fn sky_view(height_at: impl Fn(f32) -> f32, x: f32, height: f32) -> f32 {
	let side = |direction: f32| {
		let steepest = SKY_REACH
			.iter()
			.map(|&reach| (height_at(x + direction * reach) - height) / reach)
			.fold(0.0f32, f32::max);
		// The share of a side's sky hidden behind land rising at that slope.
		1.0 - steepest / (1.0 + steepest * steepest).sqrt()
	};
	(side(-1.0) + side(1.0)) / 2.0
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

/// One point of ground: everything about it that stays the same while its row rolls towards
/// the camera, so it is worked out only once (see [`GroundCache`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GroundPoint {
	/// The ground's height (world units, see [`ground_height`]).
	height: f32,
	/// The height with the fine grain added (see [`grain`]), which the lighting uses.
	surface: f32,
	/// Which way the slope faces, one unit long (its "normal"), grain included.
	normal: (f32, f32, f32),
	/// How much sunlight it gets, 0 to 1: how directly the slope faces the sun, times how much
	/// of the sunlight gets past the land around it (see [`sunlit_share`]).
	sunlight: f32,
	/// How much light it gets from the sky, 0 to 1: how much of the sky it sees past the land
	/// beside it (see [`sky_view`]), and less for slopes that face sideways than for ground
	/// facing straight up.
	sky: f32,
}

impl GroundPoint {
	/// The point at `(x, z)` in a row born with `bands`, with `land(x, z)` giving the height of
	/// the land around it, for its shadows.
	fn new(x: f32, z: f32, bands: &Bands, land: impl Fn(f32, f32) -> f32) -> Self {
		// Which way the slope faces, from how steeply it rises across and along.
		let step = 0.5;
		let surface_at = |x: f32, z: f32| ground_height(x, z, bands) + grain(x, z);
		let surface = surface_at(x, z);
		let across = (surface_at(x + step, z) - surface) / step;
		let along = (surface_at(x, z + step) - surface) / step;
		let normal = normalised(-across, 1.0, -along);
		let height = ground_height(x, z, bands);
		let sun = sun_direction();
		let facing_sun = (normal.0 * sun.0 + normal.1 * sun.1 + normal.2 * sun.2).max(0.0);
		// Slopes facing away from the sun are dark anyway, so only walk to the sun from the others.
		let sunlight = if facing_sun > 0.0 {
			facing_sun * sunlit_share(land, x, height, z)
		} else {
			0.0
		};
		let across_row = |x: f32| ground_height(x, z, bands);
		let sky = sky_view(across_row, x, height) * (0.5 + 0.5 * normal.1);
		GroundPoint {
			height,
			surface,
			normal,
			sunlight,
			sky,
		}
	}

	/// How strongly the point at `(x, z)` catches the rim light, 0 to 1: how edge-on `camera`
	/// sees its slope, raised to a power so only slopes seen nearly side-on catch it.
	fn rim(self, x: f32, z: f32, camera: Camera) -> f32 {
		let eye = normalised(camera.x - x, camera.y - self.surface, camera.z - z);
		let n = self.normal;
		let facing = (n.0 * eye.0 + n.1 * eye.1 + n.2 * eye.2).abs();
		(1.0 - facing).powi(3)
	}
}

/// The direction towards the sun, one unit long (see [`SUN`]).
fn sun_direction() -> (f32, f32, f32) {
	normalised(SUN.0, SUN.1, SUN.2)
}

/// How much sunlight reaches the point `(x, y, z)` past the land around it: 1 in full sun, 0 in
/// full shadow, in between at a shadow's soft edge. `height_at(x, z)` gives the ground's height
/// anywhere, so tests can give it made-up land.
///
/// This borrows an idea from ray tracing: it walks from the point towards the sun in steps
/// that grow longer as it goes (see [`SHADOW_STEPS`]). If the ground rises above the path, the
/// sun is hidden. If the path only just clears the ground, the point is in partial shadow: the
/// closer the miss and the nearer the point, the darker (see [`SHADOW_SHARPNESS`]). Once the
/// path is higher than any ground can be, nothing further can block the sun.
fn sunlit_share(height_at: impl Fn(f32, f32) -> f32, x: f32, y: f32, z: f32) -> f32 {
	let sun = sun_direction();
	let start = y + SHADOW_LIFT;
	let mut travelled = SHADOW_FIRST_STEP;
	let mut step = SHADOW_FIRST_STEP;
	let mut share: f32 = 1.0;
	for _ in 0..SHADOW_STEPS {
		let path_y = start + sun.1 * travelled;
		if path_y > HIGHEST {
			break;
		}
		let clearance = path_y - height_at(x + sun.0 * travelled, z + sun.2 * travelled);
		share = share.min(SHADOW_SHARPNESS * clearance / travelled);
		if share <= 0.0 {
			return 0.0;
		}
		step *= SHADOW_GROWTH;
		travelled += step;
	}
	smoothstep(0.0, 1.0, share)
}

/// Every ground point's height, slope and sunlight (see [`GroundPoint`]), worked out once, when
/// the point first comes into view, and kept until its row has passed the camera. A row's land
/// never changes once it is born, and working all this out for every point in every frame
/// (walking to the sun for its shadow most of all) would cost twice as much as all the rest of
/// Canyon's drawing.
///
/// That makes the shadows a close guess rather than exact: the land beyond the far end isn't
/// born yet when a row's shadows are worked out, so it is taken to have the music of that
/// moment, as [`CanyonScene::bands`] does for rows not born yet.
#[derive(Debug, Default)]
pub struct GroundCache {
	/// Each point, by `(row number, column number)`. Columns are fixed in the world (see
	/// [`COLUMN_SPACING`]), so a point stays right however the band is resized.
	points: HashMap<(i64, i64), GroundPoint>,
}

impl GroundCache {
	/// Get ready for a frame whose rows start at `nearest`: forget the rows that have passed
	/// the camera.
	fn start_frame(&mut self, nearest: i64) {
		self.points.retain(|&(row, _), _| row >= nearest);
	}

	/// `row`'s point `column`, worked out by `work_out` the first time it is asked for.
	fn point(
		&mut self,
		row: i64,
		column: i64,
		work_out: impl FnOnce() -> GroundPoint,
	) -> GroundPoint {
		*self.points.entry((row, column)).or_insert_with(work_out)
	}
}

/// The light slopes seen edge-on catch (see [`RIM`]), where the land is `open`, looking in
/// `direction` (one unit long): the warm peak color, turning to the sun's color looking
/// towards the sun, like the bright edges of land with the sun behind it.
fn rim_color(colors: CanyonColors, open: f32, direction: (f32, f32, f32)) -> Hsla {
	mix(colors.peak(open), colors.sun(), sun_scatter(direction))
}

/// The color of the ground `ground` at `(x, z)`, `ahead` world units in front of the camera.
fn ground_color(
	ground: GroundPoint,
	(x, z): (f32, f32),
	ahead: f32,
	camera: Camera,
	colors: CanyonColors,
) -> Hsla {
	let sunlight = ground.sunlight;
	let rim = ground.rim(x, z, camera);
	let height = ground.height;
	let open = openness(z);
	// Light from the sky everywhere, more where more sky is seen, then the sun on top.
	let skylit = SKY_LIGHT * ground.sky;
	let mut lit = mix(
		colors.shadow(open),
		colors.sunlit(open),
		skylit + (1.0 - skylit) * sunlight,
	);
	if let Some(sky_color) = colors.sky_light(open) {
		lit = mix(lit, sky_color, SKY_TINT * ground.sky * (1.0 - sunlight));
	}
	let peaked = mix(lit, colors.peak(open), PEAK_TINT * height_share(height));
	// The haze, warmer looking towards the sun.
	let towards = normalised(x - camera.x, height - camera.y, z - camera.z);
	let haze_color = mix(colors.haze(open), colors.sun(), sun_scatter(towards));
	let rimmed = mix(peaked, rim_color(colors, open, towards), RIM * rim);
	let misted = mix(rimmed, haze_color, mist(ahead, height, open));
	mix(misted, colors.horizon(open), birth_fade(ahead))
}

/// What every part of the picture needs to place itself.
#[derive(Debug, Clone, Copy)]
struct View {
	camera: Camera,
	/// Half the band's width in world units at one unit from the camera.
	half_width: f32,
	/// Every row has a point at every `step`-th column (see [`column_step`]).
	step: i64,
	scene: CanyonScene,
	colors: CanyonColors,
}

impl View {
	/// The view from `camera` of a band `width` pixels wide.
	fn new(camera: Camera, width: f32, scene: CanyonScene, colors: CanyonColors) -> Self {
		let half_width = width / 2.0 / camera.focal;
		View {
			camera,
			half_width,
			step: column_step(half_width),
			scene,
			colors,
		}
	}

	/// The first and last column numbers (points along a row, counted from the world's middle)
	/// a row `ahead` world units in front of the camera needs, both multiples of the view's
	/// step. Columns are fixed in the world, so a point keeps its place (and height) as its row
	/// comes nearer.
	fn columns(self, ahead: f32) -> (i64, i64) {
		let step_width = self.step as f32 * COLUMN_SPACING;
		let reach = reach(self.half_width, ahead) + step_width;
		let left = ((self.camera.x - reach) / step_width).floor() as i64 * self.step;
		let right = ((self.camera.x + reach) / step_width).ceil() as i64 * self.step;
		(left, right)
	}
}

/// How far to each side of the camera a row `ahead` world units in front of it must reach
/// (world units) in a band `half_width` wide (see [`View::half_width`]): past both edges of the
/// band, even where the walls rise near the camera.
fn reach(half_width: f32, ahead: f32) -> f32 {
	half_width * (ahead + CAMERA_HEIGHT + WALL_HEIGHT) * 1.1 + 2.0 * COLUMN_SPACING
}

/// Every how many columns the rows have a point (1, 2, 4...) in a band `half_width` wide (see
/// [`View::half_width`]): the finest spacing that gives the farthest row no more than
/// [`FAR_COLUMNS`] points. It depends only on the band's shape, never on the distance, so it is
/// the same for every row.
fn column_step(half_width: f32) -> i64 {
	let needed = 2.0 * reach(half_width, HAZE_FAR + ROW_SPACING) / COLUMN_SPACING;
	let mut step = 1;
	while needed / step as f32 > FAR_COLUMNS && step < 1 << 20 {
		step *= 2;
	}
	step
}

/// How many points (1, 2, 4... up to [`MAX_PIECE_POINTS`]) each piece of a strip `ahead` world
/// units in front of the camera spans, so it is about [`PIECE_PIXELS`] wide on screen. Pieces
/// farther away span more points, as the land there looks smaller.
fn piece_points(ahead: f32, step: i64, focal: f32) -> i64 {
	let point_pixels = focal * step as f32 * COLUMN_SPACING / ahead.max(NEAR_CLIP);
	let wanted = (PIECE_PIXELS / point_pixels).max(1.0);
	let mut points = 1;
	while points * 2 <= MAX_PIECE_POINTS && (points * 2) as f32 <= wanted {
		points *= 2;
	}
	points
}

/// Where the pieces of a strip start and end, as `(start, end)` places in a row whose points
/// are at columns `first`, `first + step`, ... (`count` of them), when each piece spans
/// `piece` points. Pieces end at columns that are whole multiples of `piece * step`, fixed in
/// the world, so the pieces don't slide about as the row comes nearer.
fn piece_ends(first: i64, step: i64, count: usize, piece: i64) -> Vec<(usize, usize)> {
	let span = piece * step;
	let mut ends = Vec::new();
	let mut start = 0;
	while start + 1 < count {
		let column = first + start as i64 * step;
		let boundary = (column.div_euclid(span) + 1) * span;
		let end = (((boundary - first) / step) as usize).min(count - 1);
		ends.push((start, end));
		start = end;
	}
	ends
}

/// One row of ground, worked out for this frame.
struct Row {
	/// How far in front of the camera it is (world units).
	ahead: f32,
	/// Its first column's number (see [`View::columns`]).
	first: i64,
	/// It has a point at every `step`-th column (see [`column_step`]).
	step: i64,
	/// How many points each piece of its strip spans (see [`piece_points`]).
	piece: i64,
	/// Where each point is on screen, left to right (`None` behind the camera).
	points: Vec<Option<Point<Pixels>>>,
	/// The ground's color at each point.
	colors: Vec<Hsla>,
	/// How brightly its ridge line glows from the music (0 to 1).
	glow: f32,
}

impl Row {
	/// Row number `number`. It reaches far enough sideways to cover the strip between it and
	/// the next row behind it too, which is wider on screen.
	fn new(number: i64, view: View, cache: &mut GroundCache) -> Self {
		let z = number as f32 * ROW_SPACING;
		let ahead = z - view.camera.z;
		let (first, last) = view.columns(ahead + ROW_SPACING);
		let bands = view.scene.bands(number);
		let mut points = Vec::new();
		let mut colors = Vec::new();
		for column in (first..=last).step_by(view.step as usize) {
			let x = column as f32 * COLUMN_SPACING;
			let ground = cache.point(number, column, || {
				let land = |x: f32, z: f32| ground_height(x, z, &view.scene.bands(row_at(z)));
				GroundPoint::new(x, z, &bands, land)
			});
			let on_screen = project(view.camera, x, ground.height, z);
			points.push(on_screen.map(|(sx, sy, _)| point(px(sx), px(sy))));
			colors.push(ground_color(
				ground,
				(x, z),
				ahead,
				view.camera,
				view.colors,
			));
		}
		Row {
			ahead,
			first,
			step: view.step,
			piece: piece_points(ahead, view.step, view.camera.focal),
			points,
			colors,
			glow: view.scene.glow(number),
		}
	}

	/// The column number of this row's point number `index`.
	fn column(&self, index: usize) -> i64 {
		self.first + index as i64 * self.step
	}

	/// Where this row's point at column `column` is on screen, and its color, or `None` if
	/// the row has no point there or it is behind the camera.
	fn at(&self, column: i64) -> Option<(Point<Pixels>, Hsla)> {
		let offset = column - self.first;
		if offset < 0 || offset % self.step != 0 {
			return None;
		}
		let index = (offset / self.step) as usize;
		let here = (*self.points.get(index)?)?;
		Some((here, self.colors[index]))
	}
}

/// Paint `scene` into `bounds` in `colors`: the sky, then the ground farthest row first, each
/// row's strip of ground and its ridge line, with the curtain of light slotted in where it
/// stands. `cache` keeps each point's height, slope and shadow from frame to frame (see
/// [`GroundCache`]).
pub fn paint_canyon(
	bounds: Bounds<Pixels>,
	scene: CanyonScene,
	colors: CanyonColors,
	cache: &mut GroundCache,
	window: &mut Window,
) {
	// The sky takes its mood from the land at the far end, which fades into it.
	let far = openness(scene.distance + VIEW_DISTANCE);
	window.paint_quad(fill(bounds, colors.horizon(far)));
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
	// The sky: from the horizon color up to the sky color at the top. (An angle of 0
	// runs the gradient upwards: the first color at the bottom.)
	let sky_height = (camera.horizon() - top).min(height);
	if sky_height > 0.0 {
		let sky = Bounds::new(bounds.origin, size(bounds.size.width, px(sky_height)));
		window.paint_quad(fill(
			sky,
			linear_gradient(
				0.0,
				linear_color_stop(colors.horizon(far), 0.0),
				linear_color_stop(colors.sky(far), 1.0),
			),
		));
	}
	let view = View::new(camera, width, scene, colors);
	let nearest = row_at(camera.z) + 1;
	cache.start_frame(nearest);
	let rows: Vec<Row> = (0..ROWS as i64)
		.map(|i| Row::new(nearest + i, view, cache))
		.collect();
	let curtain_z = scene.distance + LINE_AHEAD;
	let mut curtain_drawn = false;
	// Paths can reach outside the band, so clip them to it.
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		paint_sun_glow(camera, height, colors, window);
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
			paint_ridge(row, colors, window);
		}
	});
}

/// Paint the soft glow of the low sun in the sky, for a band `height` pixels high. The sun
/// itself is just above the top right of the band, so mostly the lower part of its glow shows.
fn paint_sun_glow(camera: Camera, height: f32, colors: CanyonColors, window: &mut Window) {
	let Some((x, y)) = sun_on_screen(camera) else {
		return;
	};
	let diameter = SUN_GLOW_SIZE * height;
	let disc = Bounds::new(
		point(px(x - diameter / 2.0), px(y - diameter / 2.0)),
		size(px(diameter), px(diameter)),
	);
	window.paint_drop_shadows(
		disc,
		Corners::all(px(diameter / 2.0)),
		&[BoxShadow {
			color: colors.sun().opacity(SUN_GLOW_ALPHA),
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(diameter / 2.0),
			spread_radius: px(0.0),
			inset: false,
		}],
	);
}

/// Paint the strip of ground between `row` and the row `behind` it (see [`strip_shapes`]).
fn paint_strip(row: &Row, behind: &Row, bounds: Bounds<Pixels>, window: &mut Window) {
	for shape in strip_shapes(row, behind, bounds) {
		let Some(path) = fill_path(&shape.outline) else {
			continue;
		};
		// An angle of 90 runs the gradient to the right: the first color on the left.
		window.paint_path(
			path,
			linear_gradient(
				90.0,
				linear_color_stop(shape.left, shape.from),
				linear_color_stop(shape.right, shape.to),
			),
		);
	}
}

/// One shape of ground to paint: its outline, and a gradient across it from `left` (at
/// `from`) to `right` (at `to`), as shares of its width (see [`gradient_stops`]).
struct Shape {
	outline: Vec<Point<Pixels>>,
	left: Hsla,
	right: Hsla,
	from: f32,
	to: f32,
}

/// Which way one stretch of a strip (between two neighbouring points) faces, told by which
/// way its outline runs round on screen. Where the land folds over a crest, the stretch beyond
/// it is seen from behind, and its outline runs round the other way.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Facing {
	/// Towards the camera, like most ground.
	Camera,
	/// Away from the camera: the far side of a crest. Ground is never seen from behind (a line
	/// of sight always meets the near side of the crest first), so it isn't painted.
	Away,
	/// The stretch twists over (its outline crosses itself), so part of it faces each way.
	Twisted,
}

/// Which way the stretch of the strip between `row` and the row `behind` it, from `row`'s
/// point `index` to the next, faces, or `None` if part of it is missing.
fn stretch_facing(row: &Row, behind: &Row, index: usize) -> Option<Facing> {
	let corner = |p: Point<Pixels>| (f32::from(p.x), f32::from(p.y));
	let a = corner((*row.points.get(index)?)?);
	let b = corner((*row.points.get(index + 1)?)?);
	let c = corner(behind.at(row.column(index + 1))?.0);
	let d = corner(behind.at(row.column(index))?.0);
	Some(facing_of([a, b, c, d]))
}

/// Which way the stretch with the four-cornered outline `corners` faces (see [`Facing`]):
/// its near edge from left to right, then its far edge back from right to left.
fn facing_of(corners: [(f32, f32); 4]) -> Facing {
	let [a, b, c, d] = corners;
	if segments_cross(a, b, c, d) || segments_cross(b, c, d, a) {
		return Facing::Twisted;
	}
	// Twice the area inside, counted positive one way round and negative the other (the
	// "shoelace formula").
	let area: f32 = corners
		.iter()
		.zip(corners.iter().cycle().skip(1))
		.map(|(p, q)| p.0 * q.1 - q.0 * p.1)
		.sum();
	// On screen, y grows downwards, so ground facing the camera (its near edge lower on screen
	// than its far edge) comes out negative.
	if area < 0.0 {
		Facing::Camera
	} else {
		Facing::Away
	}
}

/// Whether the line from `a` to `b` crosses the line from `c` to `d` (touching doesn't count).
fn segments_cross(a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)) -> bool {
	// Which side of the line from `p` to `q` the point `r` is on: positive one side,
	// negative the other.
	let side = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| {
		(q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
	};
	side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// The parts of the piece over points `start..=end` worth painting once it is split wherever
/// the land folds, as `(start, end, facing)`. Runs of stretches facing the camera make one
/// part each; a stretch that twists over is a part of its own; stretches facing away (and
/// missing ones) are left out. `facing(i)` gives the stretch from point `i` to the next.
///
/// A shape with stretches facing both ways cancels itself out where they overlap, leaving
/// holes; one whose stretches all face the camera doesn't (see [`fill_path`]).
fn split_at_folds(
	start: usize,
	end: usize,
	facing: impl Fn(usize) -> Option<Facing>,
) -> Vec<(usize, usize, Facing)> {
	let mut parts: Vec<(usize, usize, Facing)> = Vec::new();
	for stretch in start..end {
		match facing(stretch) {
			Some(Facing::Camera) => match parts.last_mut() {
				Some(last) if last.2 == Facing::Camera && last.1 == stretch => {
					last.1 = stretch + 1;
				}
				_ => parts.push((stretch, stretch + 1, Facing::Camera)),
			},
			Some(Facing::Twisted) => parts.push((stretch, stretch + 1, Facing::Twisted)),
			Some(Facing::Away) | None => {}
		}
	}
	parts
}

/// The shapes to paint for the strip of ground between `row` and the row `behind` it, left to
/// right: pieces about [`PIECE_PIXELS`] wide (see [`piece_ends`]), split wherever the land
/// folds, leaving out ground seen from behind (see [`split_at_folds`]). Each is shaded from
/// the color at its left border to the color at its right, so the light changes smoothly
/// along the strip. Shapes entirely outside `bounds` are left out.
///
/// Two shapes drawn edge to edge leave a hairline seam: the GPU softens both edges, so a
/// little of what is behind shows through. So a shape reaches one point further to the right,
/// under the next one (which is painted after it, on top), when that stretch is painted (see
/// [`reaches_under`]); its gradient stops where the shape itself ends and keeps its last color
/// beyond, which is the color the next shape starts with, so the overlap matches.
///
/// The colors are the slow part (see [`smoothed_color`]), so they are worked out last, only for
/// shapes that will be painted, and a color shared with the shape before is used again.
fn strip_shapes(row: &Row, behind: &Row, bounds: Bounds<Pixels>) -> Vec<Shape> {
	let mut shapes = Vec::new();
	// The point where the last painted shape ended, and its color there.
	let mut last_end: Option<(usize, Hsla)> = None;
	let facing = |stretch: usize| stretch_facing(row, behind, stretch);
	for (start, end) in piece_ends(row.first, row.step, row.points.len(), row.piece) {
		for (start, end, _) in split_at_folds(start, end, facing) {
			let Some(shown) = piece_outline(row, behind, start, end) else {
				continue;
			};
			let shown_range = x_range(&shown);
			let longer = if reaches_under(facing(end)) {
				piece_outline(row, behind, start, end + 1)
			} else {
				None
			};
			let outline = longer.unwrap_or(shown);
			if !overlaps(&outline, bounds) {
				continue;
			}
			let left = match last_end {
				Some((point, color)) if point == start => Some(color),
				_ => smoothed_color(row, behind, start),
			};
			let (Some(left), Some(right)) = (left, smoothed_color(row, behind, end)) else {
				continue;
			};
			last_end = Some((end, right));
			let (from, to) = gradient_stops(shown_range, x_range(&outline));
			shapes.push(Shape {
				outline,
				left,
				right,
				from,
				to,
			});
		}
	}
	shapes
}

/// Whether a shape should reach under the next stretch, which faces `next` (`None` if it is
/// missing), to hide the seam between them (see [`strip_shapes`]). Only into a stretch that is
/// painted: then the shape starting there is painted on top and covers the whole overlap,
/// whichever way either of them faces. Never into ground seen from behind, which isn't
/// painted, so the overlap would show.
fn reaches_under(next: Option<Facing>) -> bool {
	matches!(next, Some(Facing::Camera) | Some(Facing::Twisted))
}

/// The outline of the part of the strip between `row` and the row `behind` it that runs over
/// `row`'s points `start..=end`, or `None` if the row behind doesn't reach that far or part of
/// it is behind the camera.
fn piece_outline(row: &Row, behind: &Row, start: usize, end: usize) -> Option<Vec<Point<Pixels>>> {
	let back: Vec<Point<Pixels>> = (start..=end)
		.rev()
		.map(|index| behind.at(row.column(index)).map(|(p, _)| p))
		.collect::<Option<_>>()?;
	let front: Vec<Point<Pixels>> = row
		.points
		.get(start..=end)?
		.iter()
		.copied()
		.collect::<Option<_>>()?;
	Some(front.into_iter().chain(back).collect())
}

/// The color of the strip between `row` and the row `behind` it at `row`'s point `index`, as
/// a piece's end shows it: the average over about one piece's width around that point (see
/// [`Row::piece`]), in both rows.
///
/// A piece is shaded only from the colors at its two ends, so without this, one odd point at
/// an end (a grazing shadow just in front of a crest, say) would shade the whole piece. Two
/// neighbouring pieces share their end point, so they still meet in the same color.
fn smoothed_color(row: &Row, behind: &Row, index: usize) -> Option<Hsla> {
	let half = row.piece / 2;
	let mut average: Option<Hsla> = None;
	let mut count = 0.0;
	for near in (index as i64 - half)..=(index as i64 + half) {
		let Ok(near) = usize::try_from(near) else {
			continue;
		};
		let (Some(&front), Some((_, back))) = (row.colors.get(near), behind.at(row.column(near)))
		else {
			continue;
		};
		let color = mix(front, back, 0.5);
		count += 1.0;
		// A running average: each new color counts as much as each one before it.
		average = Some(average.map_or(color, |sofar| mix(sofar, color, 1.0 / count)));
	}
	average
}

/// The leftmost and rightmost x of `points` (pixels).
fn x_range(points: &[Point<Pixels>]) -> (f32, f32) {
	points
		.iter()
		.map(|p| f32::from(p.x))
		.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| {
			(lo.min(x), hi.max(x))
		})
}

/// Where a gradient running across a shape spanning `whole` (leftmost and rightmost x) must
/// start and stop, as shares of its width (GPUI's color-stop percentages), to run across just
/// `shown` instead. A shape too narrow to tell gets the whole width.
fn gradient_stops(shown: (f32, f32), whole: (f32, f32)) -> (f32, f32) {
	let width = whole.1 - whole.0;
	if width.is_nan() || width <= 0.01 {
		return (0.0, 1.0);
	}
	let from = ((shown.0 - whole.0) / width).clamp(0.0, 1.0);
	let to = ((shown.1 - whole.0) / width).clamp(0.0, 1.0);
	if to - from < 0.001 {
		(0.0, 1.0)
	} else {
		(from, to)
	}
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
fn paint_ridge(row: &Row, colors: CanyonColors, window: &mut Window) {
	let clear = 1.0 - distance_haze(row.ahead);
	let glow = row.glow * glow_clear(row.ahead);
	if clear <= 0.0 && glow <= 0.0 {
		return;
	}
	let width = ridge_width(row.ahead);
	let line = colors.line();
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
	let step = view.step;
	let (first, last) = view.columns(LINE_AHEAD);
	let bands = view.scene.bands(row_at(z));
	let mut foot = Vec::new();
	let mut top = Vec::new();
	for column in (first..=last).step_by(step as usize) {
		let x = column as f32 * COLUMN_SPACING;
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
	let line = view.colors.line();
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
fn stroke_path(points: &[Point<Pixels>], width: f32) -> Option<Path> {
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
///
/// It uses the "non-zero" rule: where the outline goes round a spot more than once (where
/// ground facing the camera overlaps itself), the spot is filled. GPUI's usual "even-odd" rule
/// would leave it empty.
fn fill_path(outline: &[Point<Pixels>]) -> Option<Path> {
	let (first, rest) = outline.split_first()?;
	if rest.len() < 2 {
		return None;
	}
	let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
		fill_rule: FillRule::NonZero,
	}));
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
	fn farther_floor_is_mistier_and_the_farthest_land_fully_hazed() {
		assert_eq!(mist(0.0, 0.0, 0.0), 0.0);
		assert!(mist(10.0, 0.0, 0.0) < mist(30.0, 0.0, 0.0));
		assert!(mist(VIEW_DISTANCE, 0.0, 0.0) < 0.9);
		assert_eq!(birth_fade(VIEW_DISTANCE - BIRTH_FADE), 0.0);
		// The newest rows rise out of the sky at the horizon wherever they are, mist or not.
		let c = camera();
		let z = c.z + VIEW_DISTANCE;
		let horizon = CanyonColors::Classic.horizon(openness(z)).to_rgb();
		for height in [0.0, 5.0, 15.0] {
			let ground = GroundPoint {
				height,
				surface: height,
				normal: (0.0, 1.0, 0.0),
				sunlight: 1.0,
				sky: 1.0,
			};
			let far = ground_color(ground, (0.0, z), VIEW_DISTANCE, c, CanyonColors::Classic);
			let far = far.to_rgb();
			for (got, wanted) in [(far.r, horizon.r), (far.g, horizon.g), (far.b, horizon.b)] {
				assert!((got - wanted).abs() < 1e-3, "height {height}: {far:?}");
			}
		}
	}

	#[test]
	fn canyons_own_sky_runs_from_deep_blue_down_to_a_sunset() {
		for open in [0.0, 1.0] {
			let top = CanyonColors::Classic.sky(open).h * 360.0;
			let horizon = CanyonColors::Classic.horizon(open).h * 360.0;
			assert!((200.0..=260.0).contains(&top), "open {open}: top {top}");
			assert!(
				(10.0..=40.0).contains(&horizon),
				"open {open}: horizon {horizon}"
			);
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
	fn canyons_own_colors_turn_airier_over_the_valley_but_the_themes_stay() {
		let classic = CanyonColors::Classic;
		assert!(classic.sky(1.0).l > classic.sky(0.0).l);
		assert!(classic.haze(1.0).l > classic.haze(0.0).l);
		let theme = CanyonColors::Theme {
			band: hsla(0.6, 0.3, 0.1, 1.0),
			accent: hsla(0.1, 0.8, 0.6, 1.0),
		};
		for color in [
			|c: CanyonColors, open| c.sky(open),
			|c: CanyonColors, open| c.haze(open),
			|c: CanyonColors, open| c.shadow(open),
			|c: CanyonColors, open| c.sunlit(open),
			|c: CanyonColors, open| c.peak(open),
		] {
			assert_eq!(color(theme, 0.0), color(theme, 1.0));
		}
	}

	#[test]
	fn the_mist_lies_on_the_canyon_floor_only() {
		for ahead in [10.0, 30.0, 50.0] {
			let floor = mist(ahead, 0.0, 0.0);
			assert!(floor > 0.0, "at {ahead}");
			// Lower down the wall, thinner; up the wall, none.
			assert!(mist(ahead, 2.0, 0.0) < floor, "at {ahead}");
			assert_eq!(mist(ahead, MIST_TOP, 0.0), 0.0, "at {ahead}");
			assert_eq!(mist(ahead, 10.0, 0.0), 0.0, "at {ahead}");
		}
	}

	#[test]
	fn the_mist_thins_away_as_the_canyon_opens_into_a_valley() {
		let ahead = 30.0;
		let canyon = mist(ahead, 0.0, 0.0);
		let changing = mist(ahead, 0.0, 0.5);
		assert!(0.0 < changing && changing < canyon);
		assert_eq!(mist(ahead, 0.0, 1.0), 0.0);
	}

	#[test]
	fn the_haze_glows_towards_the_sun_and_not_away_from_it() {
		let sun = sun_direction();
		// Straight at the sun: the full amount (up to rounding).
		assert!((sun_scatter(sun) - SUN_SCATTER).abs() < 1e-4);
		assert_eq!(sun_scatter((-sun.0, -sun.1, -sun.2)), 0.0);
		let level_ahead = normalised(0.0, 0.0, 1.0);
		let level_right = normalised(1.0, 0.0, 0.0);
		let level_left = normalised(-1.0, 0.0, 0.0);
		assert!(sun_scatter(level_right) > 0.0);
		assert!(sun_scatter(level_ahead) > 0.0);
		assert_eq!(sun_scatter(level_left), 0.0);
	}

	#[test]
	fn canyons_own_rim_light_is_warm_whichever_way_you_look() {
		let directions = [
			sun_direction(),
			normalised(0.0, 0.0, 1.0),
			normalised(-1.0, 0.0, 0.0),
			normalised(0.0, -1.0, 0.2),
		];
		for open in [0.0, 1.0] {
			for direction in directions {
				let hue = rim_color(CanyonColors::Classic, open, direction).h * 360.0;
				assert!((20.0..=50.0).contains(&hue), "open {open}: hue {hue}");
			}
		}
	}

	#[test]
	fn the_sun_is_just_above_the_top_right_of_the_band() {
		for (width, height) in [(1600.0, 140.0), (1565.0, 430.0)] {
			let camera = Camera::new(0.0, 0.0, 0.0, width, height);
			let (x, y) = sun_on_screen(camera).expect("the sun is ahead");
			assert!(x > width / 2.0 && x < width, "{width}x{height}: x {x}");
			assert!(y < 0.0, "{width}x{height}: y {y}");
			// Close enough above that its glow reaches into the band.
			assert!(y > -SUN_GLOW_SIZE * height / 2.0, "{width}x{height}: y {y}");
		}
	}

	#[test]
	fn open_ground_sees_the_whole_sky_and_a_trench_less() {
		assert_eq!(sky_view(|_| 0.0, 0.0, 0.0), 1.0);
		let trench = |x: f32| if x.abs() > 2.0 { 5.0 } else { 0.0 };
		let one_wall = |x: f32| if x > 2.0 { 5.0 } else { 0.0 };
		let in_trench = sky_view(trench, 0.0, 0.0);
		let by_wall = sky_view(one_wall, 0.0, 0.0);
		assert!(
			in_trench < by_wall && by_wall < 1.0,
			"{in_trench} < {by_wall} < 1"
		);
		assert!(in_trench > 0.0);
		// Up on a plateau, lower land around hides nothing.
		assert_eq!(
			sky_view(|x: f32| if x.abs() > 2.0 { -5.0 } else { 0.0 }, 0.0, 0.0),
			1.0
		);
	}

	#[test]
	fn the_sky_lights_canyons_own_shadows_coolly_but_leaves_the_themes_alone() {
		assert!(CanyonColors::Classic.sky_light(0.0).is_some());
		let theme = CanyonColors::Theme {
			band: hsla(0.6, 0.3, 0.1, 1.0),
			accent: hsla(0.1, 0.8, 0.6, 1.0),
		};
		assert!(theme.sky_light(0.0).is_none());
		assert_eq!(theme.sun(), hsla(0.1, 0.8, 0.6, 1.0));
	}

	#[test]
	fn the_haze_is_lighter_than_the_land_so_it_shows() {
		let palettes = [
			CanyonColors::Classic,
			// A dark theme and a light one.
			CanyonColors::Theme {
				band: hsla(0.6, 0.3, 0.1, 1.0),
				accent: hsla(0.1, 0.8, 0.6, 1.0),
			},
			CanyonColors::Theme {
				band: hsla(0.1, 0.2, 0.9, 1.0),
				accent: hsla(0.6, 0.7, 0.45, 1.0),
			},
			CanyonColors::Dynamic {
				background: hsla(0.95, 0.5, 0.15, 1.0),
				line: hsla(0.15, 0.9, 0.6, 1.0),
				light: Some(hsla(0.5, 0.6, 0.5, 1.0)),
			},
		];
		for colors in palettes {
			for open in [0.0, 1.0] {
				let haze = colors.haze(open).l;
				assert!(haze > colors.sunlit(open).l, "{colors:?} open {open}");
				assert!(haze > colors.shadow(open).l, "{colors:?} open {open}");
			}
		}
	}

	#[test]
	fn canyons_own_mist_is_blue_like_the_sky_not_violet() {
		for open in [0.0, 1.0] {
			let hue = CanyonColors::Classic.haze(open).h * 360.0;
			assert!((190.0..=230.0).contains(&hue), "open {open}: hue {hue}");
		}
	}

	#[test]
	fn canyons_own_mist_is_greyer_than_its_land() {
		let classic = CanyonColors::Classic;
		for open in [0.0, 1.0] {
			let mist = classic.haze(open).s;
			assert!(mist < classic.sunlit(open).s / 2.0, "open {open}");
			assert!(mist < classic.peak(open).s / 2.0, "open {open}");
		}
	}

	#[test]
	fn the_far_glow_shows_through_the_haze() {
		assert!(glow_clear(LINE_AHEAD) >= 1.0 - GLOW_HAZE);
		assert!(glow_clear(LINE_AHEAD) > 1.0 - distance_haze(LINE_AHEAD));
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
		let view = View::new(c, 800.0, CanyonScene::default(), CanyonColors::Classic);
		for number in [2, 10, 39] {
			let row = Row::new(number, view, &mut GroundCache::default());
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

	/// A view of a band `width` × `height` pixels, after flying `distance`.
	fn view_of(width: f32, height: f32, distance: f32) -> View {
		let camera = Camera::new(distance, 0.0, 0.0, width, height);
		View::new(camera, width, CanyonScene::default(), CanyonColors::Classic)
	}

	/// The band sizes the tests try: wide and short, wide and tall, narrow.
	const BANDS: [(f32, f32); 3] = [(1600.0, 140.0), (1565.0, 430.0), (500.0, 300.0)];

	#[test]
	fn the_land_is_twice_as_fine_as_it_used_to_be() {
		// It used to be 12 units in a short band and 6 in a tall one (the farthest row in
		// 120 points); now the farthest row may have twice as many.
		let spacing = |width, height| view_of(width, height, 0.0).step as f32 * COLUMN_SPACING;
		assert_eq!(spacing(1600.0, 140.0), 6.0);
		assert_eq!(spacing(1565.0, 430.0), 3.0);
	}

	#[test]
	fn every_row_keeps_its_points_in_place_as_it_comes_nearer() {
		// The same row seen from two places along the flight: the same spacing, and its
		// points at the same columns (so the same places and heights in the world).
		for (width, height) in BANDS {
			let far = view_of(width, height, 0.0);
			let near = view_of(width, height, 40.0);
			assert_eq!(far.step, near.step, "{width}x{height}");
			let number = 45;
			let z = number as f32 * ROW_SPACING;
			let bands = CanyonScene::default().bands(number);
			for view in [far, near] {
				let row = Row::new(number, view, &mut GroundCache::default());
				for (index, drawn) in row.points.iter().enumerate() {
					let x = row.column(index) as f32 * COLUMN_SPACING;
					let land = ground_height(x, z, &bands);
					let expected =
						project(view.camera, x, land, z).map(|(sx, sy, _)| point(px(sx), px(sy)));
					assert_eq!(
						*drawn,
						expected,
						"{width}x{height} column {}",
						row.column(index)
					);
				}
			}
		}
	}

	#[test]
	fn the_farthest_row_has_no_more_than_the_most_points() {
		for (width, height) in BANDS {
			let view = view_of(width, height, 0.0);
			let (first, last) = view.columns(HAZE_FAR + ROW_SPACING);
			let count = (last - first) / view.step + 1;
			// Plus at most 5: each end reaches one more point out (1) and is rounded out to a
			// whole step (up to 1 more), and both ends count (1).
			assert!(count <= FAR_COLUMNS as i64 + 5, "{width}x{height}: {count}");
		}
	}

	#[test]
	fn farther_pieces_span_more_points_but_look_about_as_wide() {
		let view = view_of(1565.0, 430.0, 0.0);
		let mut before = 0;
		let mut ahead = 1.0;
		while ahead <= VIEW_DISTANCE + ROW_SPACING {
			let piece = piece_points(ahead, view.step, view.camera.focal);
			assert!(
				piece.count_ones() == 1 && piece <= MAX_PIECE_POINTS,
				"{piece}"
			);
			assert!(piece >= before, "at {ahead}: {piece} < {before}");
			// On screen: between half and twice the wanted width, unless a single point is
			// already wider.
			let pixels = view.camera.focal * (piece * view.step) as f32 * COLUMN_SPACING / ahead;
			assert!(
				pixels < 2.0 * PIECE_PIXELS || piece == 1,
				"at {ahead}: {pixels}"
			);
			assert!(pixels >= PIECE_PIXELS / 2.0, "at {ahead}: {pixels}");
			before = piece;
			ahead += 0.25;
		}
	}

	#[test]
	fn pieces_end_on_columns_fixed_in_the_world() {
		// Points every 2 columns from column 6; pieces of 4 points end on multiples of 8.
		assert_eq!(piece_ends(6, 2, 10, 4), vec![(0, 1), (1, 5), (5, 9)]);
		// The same row a little narrower on the left: the same ends where they overlap.
		assert_eq!(piece_ends(8, 2, 9, 4), vec![(0, 4), (4, 8)]);
		// Too few points for a piece.
		assert!(piece_ends(0, 1, 1, 4).is_empty());
	}

	#[test]
	fn one_odd_point_does_not_shade_a_whole_piece() {
		let white = hsla(0.0, 0.0, 1.0, 1.0);
		let black = hsla(0.0, 0.0, 0.0, 1.0);
		let row_with = |piece: i64| {
			let mut colors = vec![white; 9];
			colors[4] = black;
			Row {
				ahead: 10.0,
				first: 0,
				step: 1,
				piece,
				points: vec![Some(point(px(0.0), px(0.0))); 9],
				colors,
				glow: 0.0,
			}
		};
		// Pieces 4 points wide: the dark point is averaged with its neighbours.
		let wide = row_with(4);
		let at_odd_point = smoothed_color(&wide, &wide, 4).expect("in range");
		assert!(at_odd_point.l > 0.7, "{}", at_odd_point.l);
		// Pieces one point wide show each point as it is.
		let narrow = row_with(1);
		assert_eq!(smoothed_color(&narrow, &narrow, 4).map(|c| c.l), Some(0.0));
		// Past the end of the row, only the points that exist count.
		assert_eq!(smoothed_color(&wide, &wide, 0).map(|c| c.l), Some(1.0));
	}

	#[test]
	fn a_row_is_looked_up_only_at_its_own_points() {
		let black = hsla(0.0, 0.0, 0.0, 1.0);
		let white = hsla(0.0, 0.0, 1.0, 1.0);
		let row = Row {
			ahead: 10.0,
			first: 8,
			step: 4,
			piece: 1,
			points: vec![Some(point(px(0.0), px(0.0))), None],
			colors: vec![black, white],
			glow: 0.0,
		};
		assert_eq!(row.at(8).map(|(_, c)| c), Some(black));
		assert!(row.at(10).is_none()); // between points
		assert!(row.at(12).is_none()); // behind the camera
		assert!(row.at(4).is_none()); // before the first
		assert!(row.at(16).is_none()); // past the last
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

	#[test]
	fn flat_ground_is_in_full_sun() {
		assert_eq!(sunlit_share(|_, _| 0.0, 3.0, 0.0, 7.0), 1.0);
	}

	#[test]
	fn a_wall_between_the_ground_and_the_sun_casts_a_shadow() {
		// The sun is ahead, so a wall a little ahead hides it.
		let wall_ahead = |_: f32, z: f32| if z > 5.0 { 10.0 } else { 0.0 };
		assert_eq!(sunlit_share(wall_ahead, 0.0, 0.0, 0.0), 0.0);
	}

	#[test]
	fn a_wall_on_the_side_away_from_the_sun_casts_no_shadow() {
		let wall_behind = |_: f32, z: f32| if z < -5.0 { 10.0 } else { 0.0 };
		assert_eq!(sunlit_share(wall_behind, 0.0, 0.0, 0.0), 1.0);
	}

	#[test]
	fn a_wall_only_just_below_the_path_to_the_sun_leaves_a_soft_edge() {
		let wall = |height: f32| move |_: f32, z: f32| if z > 5.0 { height } else { 0.0 };
		let low = sunlit_share(wall(1.0), 0.0, 0.0, 0.0);
		let middle = sunlit_share(wall(2.5), 0.0, 0.0, 0.0);
		let tall = sunlit_share(wall(10.0), 0.0, 0.0, 0.0);
		assert!(low > middle && middle > tall, "{low} > {middle} > {tall}");
		assert!(middle > 0.0 && middle < 1.0, "{middle}");
	}

	#[test]
	fn the_right_wall_shades_the_floor_below_it_but_not_the_far_rim() {
		// The sun is to the right, so the right wall's shadow falls on the floor beside it,
		// while the top of the left wall looks right over the valley at the sun.
		let bands = even(0.5);
		let land = |x: f32, z: f32| ground_height(x, z, &bands);
		let z = 40.0;
		let centre = valley_centre(z);
		let floor_x = centre + 0.45 * VALLEY_HALF_WIDTH;
		let rim_x = centre - VALLEY_HALF_WIDTH;
		let floor = sunlit_share(land, floor_x, land(floor_x, z), z);
		let rim = sunlit_share(land, rim_x, land(rim_x, z), z);
		assert!(floor < 0.2, "floor {floor}");
		assert!(rim > 0.8, "rim {rim}");
	}

	#[test]
	fn ground_is_worked_out_once_per_point_and_forgotten_once_passed() {
		let ground = |sunlight: f32| GroundPoint {
			height: 1.0,
			surface: 1.0,
			normal: (0.0, 1.0, 0.0),
			sunlight,
			sky: 1.0,
		};
		let mut cache = GroundCache::default();
		cache.start_frame(10);
		assert_eq!(cache.point(10, 3, || ground(0.25)), ground(0.25));
		assert_eq!(
			cache.point(10, 3, || panic!("worked out twice")),
			ground(0.25)
		);
		assert_eq!(cache.point(11, 3, || ground(0.75)), ground(0.75));
		// Row 10 has passed the camera; row 11 is kept.
		cache.start_frame(11);
		assert_eq!(cache.point(10, 3, || ground(0.5)), ground(0.5));
		assert_eq!(
			cache.point(11, 3, || panic!("worked out twice")),
			ground(0.75)
		);
	}

	#[test]
	fn sunlight_past_the_land_stays_between_none_and_full() {
		let bands = even(1.0);
		let land = |x: f32, z: f32| ground_height(x, z, &bands);
		for i in 0..200 {
			let (x, z) = (i as f32 * 0.37 - 30.0, i as f32 * 1.9);
			let share = sunlit_share(land, x, land(x, z), z);
			assert!((0.0..=1.0).contains(&share), "{x}, {z}: {share}");
		}
	}

	/// A square stretch on screen: near edge along the bottom (y 10), far edge along the top.
	const FACING_THE_CAMERA: [(f32, f32); 4] = [(0.0, 10.0), (10.0, 10.0), (10.0, 0.0), (0.0, 0.0)];

	#[test]
	fn ground_seen_from_the_front_faces_the_camera() {
		assert_eq!(facing_of(FACING_THE_CAMERA), Facing::Camera);
	}

	#[test]
	fn ground_beyond_a_crest_faces_away() {
		// The far edge drawn below the near edge: the land has folded over.
		let [a, b, c, d] = FACING_THE_CAMERA;
		assert_eq!(facing_of([d, c, b, a]), Facing::Away);
		assert_eq!(
			facing_of([(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]),
			Facing::Away
		);
	}

	#[test]
	fn a_stretch_whose_outline_crosses_itself_is_twisted() {
		// The far edge runs the wrong way round, so the outline is a bow tie.
		let twisted = [(0.0, 10.0), (10.0, 10.0), (0.0, 0.0), (10.0, 0.0)];
		assert_eq!(facing_of(twisted), Facing::Twisted);
	}

	#[test]
	fn crossing_lines_cross_and_touching_ones_do_not() {
		assert!(segments_cross(
			(0.0, 0.0),
			(10.0, 10.0),
			(0.0, 10.0),
			(10.0, 0.0)
		));
		assert!(!segments_cross(
			(0.0, 0.0),
			(10.0, 0.0),
			(0.0, 5.0),
			(10.0, 5.0)
		));
		// Meeting at an end point only touches.
		assert!(!segments_cross(
			(0.0, 0.0),
			(10.0, 0.0),
			(10.0, 0.0),
			(10.0, 10.0)
		));
	}

	#[test]
	fn a_piece_splits_where_the_land_folds() {
		use Facing::{Away, Camera, Twisted};
		let facings = [
			Some(Camera),
			Some(Camera),
			Some(Away),
			Some(Away),
			Some(Camera),
			Some(Twisted),
			Some(Camera),
			None,
			Some(Camera),
		];
		let parts = split_at_folds(0, facings.len(), |i| facings[i]);
		assert_eq!(
			parts,
			vec![
				(0, 2, Camera),
				(4, 5, Camera),
				(5, 6, Twisted),
				(6, 7, Camera),
				(8, 9, Camera),
			]
		);
	}

	#[test]
	fn a_shape_reaches_under_every_painted_neighbour_and_nothing_else() {
		// Including a stretch that twists over: leaving it out left a hairline seam at folds.
		assert!(reaches_under(Some(Facing::Camera)));
		assert!(reaches_under(Some(Facing::Twisted)));
		assert!(!reaches_under(Some(Facing::Away)));
		assert!(!reaches_under(None));
	}

	#[test]
	fn a_piece_facing_the_camera_all_along_stays_whole() {
		let parts = split_at_folds(3, 9, |_| Some(Facing::Camera));
		assert_eq!(parts, vec![(3, 9, Facing::Camera)]);
	}
}
