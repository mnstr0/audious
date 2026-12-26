//! The Earth visualizer: the planet filmed from orbit.
//!
//! The idea comes from the PS3's Earth music visualizer. Its scene files describe a globe
//! wrapped in maps (ground, shine and clouds), wrapped in glowing air, exposed like film, and filmed along thirty recorded camera paths. This is
//! our own Earth built on those ideas: none of Sony's code, shaders, settings, camera paths or
//! images are used. The maps come from real data (see [`crate::earth_land`],
//! [`crate::earth_lights`] and [`crate::earth_stars`]). Like the PS3's, this Earth doesn't
//! react to the music: it moves while music plays and rests when it stops.
//!
//! How a frame is put together, from the back to the front (see [`paint_earth`]):
//! 1. **The sky** ([`crate::earth_sky`]): the real stars, planets, Moon and sun, where they are right now.
//! 2. **The land**: its climate's soft colors ([`crate::earth_maps`]), then sharp shapes for the
//!    mountains, dry land and ice sheets (see [`paint_land_layers`]), and over them the snow and
//!    the ice's own look ([`crate::earth_ice`]).
//! 3. **The sea** over it, cut out sharply along the real coastlines, with its shallows and
//!    deeps (see [`paint_sea`]).
//! 4. **A fine grain** on the dark ground, which keeps its soft shades from turning into patches
//!    ([`crate::earth_grain`]).
//! 5. **The light** ([`crate::earth_light`]): one see-through sheet holding day and night, the
//!    air, the clouds and their shadows, the sun's shine on the sea, and its glare.
//! 6. **City lights** on the night side, where NASA's Black Marble map sees them.
//! 7. **The rim**, the thin bright line of air round the globe's edge (see [`paint_rim`]).
//! 8. **The first spark** of a sun just touching the Earth's edge.
//!
//! Where the camera is comes from [`crate::earth_shots`], and how points on the globe become
//! places on the screen from [`crate::earth_globe`].

use std::f32::consts::TAU;
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use gpui::{
	Background, Bounds, BoxShadow, ContentMask, Corners, FillOptions, FillRule, Hsla, PathBuilder,
	PathStyle, Pixels, Point, Window, fill, hsla, linear_color_stop, linear_gradient, point, px,
};

use crate::canyon::smoothstep;
use crate::earth_corona::Corona;
use crate::earth_eclipse::eclipse_in;
use crate::earth_globe::{
	Aim, Camera, Outline, Vector, degrees, disc_outline, dot, fill_path, fill_path_by,
	layer_shapes, length, limb_at, map_place, normalised, plus, project, scaled, stretched_unit,
};
use crate::earth_grain::paint_grain;
use crate::earth_land::{
	ABYSS, DEEP_SEA, DEEPER_SEA, DEEPEST_SEA, DRY_GRASSLAND, DUNES, HIGH_MOUNTAINS, HIGHLANDS,
	HILLS, ICE, LAND, NEAR_DESERT, SAND, SHELF, WATER,
};
use crate::earth_light::{Light, SUNSET, sunrise_color};
use crate::earth_lights::{THREADS, TOWNS};
use crate::earth_maps::{Maps, Rgb, in_layer, inside};
use crate::earth_sheet::{Ink, Inks, Sheet, Tolerance};
use crate::earth_shots::{
	ECLIPSE_SECONDS, EclipseShot, eclipse_shot_at, eclipse_turn, rounds, shot_at, shots_ended,
	showing,
};
use crate::earth_sky::{
	DOT_POINTS, MOON_RADIUS, Sky, circle, dot_outline, moon_from, paint_flash, paint_moon,
	paint_planets, paint_stars, paint_sun, sky_at,
};
use crate::earth_snow::{SNOW, THICK_SNOW};
use crate::lava_lamp::mix;
use crate::lines::eased;
use crate::state::Transport;

/// How long the turning takes to reach full speed after play is pressed, and to drift to a
/// halt after a stop. (Pausing freezes it at once.)
const START_TIME: Duration = Duration::from_millis(1500);

const SETTLE_TIME: Duration = Duration::from_millis(3000);

/// How wide a town's dot is drawn on the night side (degrees), from the faintest town to the
/// brightest: small next to the gaps between towns, so the threads joining them show.
const TOWN_SIZE: (f32, f32) = (0.1, 0.28);

/// The opacity of the faintest towns. Opacity rises with the square of a town's brightness
/// (see [`town_opacity`]), so the many small towns stay faint and the cities stand out.
const TOWN_FAINTEST: f32 = 0.16;

/// The smallest town dot (pixels), so lights stay visible on a small, far globe.
const TOWN_MIN_SIZE: f32 = 1.2;

/// The towns are drawn in this many steps of opacity, each step one shape for the GPU.
const TOWN_SHADES: usize = 32;

/// Towns at least this bright (0 to 1, see [`TOWNS`]), the hearts of the big cities, also get
/// a soft glow this wide (degrees).
const CITY_GLOW: f32 = 0.6;

const CITY_GLOW_SIZE: f32 = 1.8;

/// Towns further than this outside the picture (degrees) are skipped. Their dots are tiny, but
/// a thread can reach 1 degree into the picture and a city's glow about 6.3 (half
/// [`CITY_GLOW_SIZE`], plus the 3 times its blur that GPUI draws).
const TOWN_MARGIN: f32 = 6.5;
/// How squarely we have to look down on a town (the sine of the angle to the ground) for its
/// light to show fully. It brightens gently up to there as it comes over the globe's edge;
/// without that it would pop up.
const TOWN_RISES: f32 = 0.26;

/// How wide the threads of light between towns are drawn (degrees), and at least (pixels).
const THREAD_WIDTH: f32 = 0.07;

const THREAD_MIN_WIDTH: f32 = 0.9;

/// The opacity of a thread along the faintest way, and along a fully lit one.
const THREAD_ALPHA: (f32, f32) = (0.07, 0.5);

/// The threads are drawn in this many steps of opacity, each step one shape for the GPU.
const THREAD_SHADES: usize = 10;

/// How strongly a star shows its real color in the theme and cover colors (see
/// [`EarthColors::star`]).
const STAR_TINT: f32 = 0.45;

/// How much darker than the sea each of its depths is, from the deep ocean floor to the deepest
/// basins, in small steps so the edges between them stay soft.
const DEEP_SEA_SHADES: [f32; 4] = [0.10, 0.19, 0.28, 0.38];
/// How long before they are shown new clouds are asked for (seconds of scene time), so they are
/// ready in good time.
const CLOUDS_AHEAD: f32 = 10.0;
/// How fast the clouds drift eastwards over the ground (radians a second of scene time): slow
/// enough to notice only over a whole shot.
const CLOUD_DRIFT: f32 = 0.0004;
/// The light's sheet is made of at most about this many of its smallest squares, however big the
/// picture is, and they are never smaller than this (pixels).
const FINEST_SQUARES: f32 = 100_000.0;
const FINEST: f32 = 2.0;
/// How long a stretch of scene time (seconds) the sheets are worked out for. They glide from
/// its start to its end (see [`crate::earth_sheet`]), and the next stretch follows on. The picture
/// moves by a pixel or two in that time, less than one of their squares.
const STRETCH: f32 = 1.0 / 15.0;
/// The land's smallest squares are this much bigger than the light's, as its map is coarser than
/// the clouds look. Its sheet has to be exact, though: its soft mottling looks like shadows, and
/// any jump in it like shadows flickering.
const LAND_ROUGHER: f32 = 2.0;
const LAND_TOLERANCE: Tolerance = Tolerance {
	dark: 0.005,
	bright: 0.012,
};
const ICE_TOLERANCE: Tolerance = Tolerance {
	dark: 0.004,
	bright: 0.008,
};
/// Bright clouds need as much care as the dark: any less exact and their squares show.
const LIGHT_TOLERANCE: Tolerance = Tolerance {
	dark: 0.006,
	bright: 0.006,
};

/// How far from the globe's edge (pixels) the ground's grain stays (see [`crate::earth_grain`]).
const GRAIN_MARGIN: f32 = 4.0;

/// The rim of air round the globe's edge: how many pieces it is drawn in, and the bands that lie
/// over each other to make it, widest first. For each band: how far it reaches in over the globe
/// and out into space (shares of the globe's radius), and how visible it is. Each fades in from
/// nothing at its ends to its full strength where the next one starts, or the bands' ends would
/// show as lines.
const RIM_PIECES: usize = 192;
const RIM_BANDS: [(f32, f32, f32); 5] = [
	(0.034, 0.0135, 0.16),
	(0.0235, 0.009, 0.25),
	(0.015, 0.0058, 0.27),
	(0.0085, 0.0034, 0.3),
	(0.0034, 0.0019, 0.22),
];
/// The fine, clear line right on the edge: how far it reaches either way, and how visible it is.
const RIM_LINE: (f32, f32) = (0.0014, 0.6);
/// How many pieces the strip that tidies the globe's edge is made of (see [`tidy_edge`]).
const EDGE_PIECES: usize = 288;
/// How far from the Moon's edge the strip that tidies the globe's edge stays (pixels, see
/// [`tidy_edge`]).
const MOON_ROOM: f32 = 26.0;
/// How much pieces next to each other may differ, and the most each is cut into for that.
const RIM_STEP: f32 = 0.03;
const RIM_MOST_CUTS: usize = 12;

/// The colors Earth is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EarthColors {
	/// Earth's own colors, in black space.
	Natural,
	/// Theme Earth: the theme's band color for space, its accent color for the land, and a
	/// mix of the two for the sea.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Earth: colors from the playing track's cover. `background` is space, `line`
	/// the land, and `light` (a third cover color, if it has one) tints the sea and the air.
	Dynamic {
		background: Hsla,
		line: Hsla,
		light: Option<Hsla>,
	},
}

/// The colors (see [`Rgb`]) of dry grassland, near-desert, bare sand and the palest dunes, and how
/// strongly each is painted: see-through, so the ground's texture and the hills show in the desert.
const DRY: [(Rgb, f32); 4] = [
	([0.50, 0.42, 0.24], 0.4),
	([0.66, 0.51, 0.31], 0.42),
	([0.80, 0.61, 0.38], 0.45),
	([0.89, 0.72, 0.48], 0.45),
];
/// The same for hills, highlands and high mountains.
const HEIGHTS: [(Rgb, f32); 3] = [
	([0.36, 0.30, 0.14], 0.3),
	([0.40, 0.29, 0.15], 0.42),
	([0.42, 0.30, 0.19], 0.55),
];
/// The slopes round each height band: how far its lit and shadowed edges reach out from it (a
/// share of the globe's radius), and how strong the shadow and the light are.
const SLOPE: f32 = 0.0012;
const SLOPE_SHADOW: f32 = 0.13;
const SLOPE_LIGHT: f32 = 0.03;
/// The colors of the snow on the mountains, and how strongly each is painted: thin snow, with the
/// rock showing through, then thick.
const SNOWS: [(Rgb, f32); 2] = [([0.80, 0.84, 0.89], 0.66), ([0.90, 0.92, 0.95], 0.9)];
/// The ice sheets, under the look they get from [`crate::earth_ice`]: it shows only at the globe's
/// edge.
const PLAIN_ICE: Rgb = [0.71, 0.77, 0.84];
/// Land with no map to say what it is like (red, green and blue, see [`crate::earth_maps`]).
const PLAIN_LAND: Rgb = [0.36, 0.36, 0.2];
const BLACK: Hsla = Hsla {
	h: 0.0,
	s: 0.0,
	l: 0.0,
	a: 1.0,
};
const WHITE: Hsla = Hsla {
	h: 0.0,
	s: 0.0,
	l: 1.0,
	a: 1.0,
};

impl EarthColors {
	/// Space, behind the globe.
	pub fn space(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(230.0 / 360.0, 0.5, 0.012, 1.0),
			EarthColors::Theme { band, .. } => band,
			EarthColors::Dynamic { background, .. } => background,
		}
	}

	/// The open sea.
	fn sea(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(212.0 / 360.0, 0.62, 0.2, 1.0),
			EarthColors::Theme { band, accent } => mix(mix(band, accent, 0.25), BLACK, 0.45),
			EarthColors::Dynamic {
				background,
				line,
				light,
			} => mix(mix(background, light.unwrap_or(line), 0.3), BLACK, 0.45),
		}
	}

	/// The shallow seas over the continental shelves.
	fn shelf(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(199.0 / 360.0, 0.56, 0.28, 1.0),
			_ => mix(self.sea(), self.air(), 0.15),
		}
	}

	/// The sea over depth band `level` (0 the deep ocean floor, 3 the deepest basins): darker
	/// the deeper.
	fn deep_sea(self, level: usize) -> Hsla {
		mix(self.sea(), BLACK, DEEP_SEA_SHADES[level])
	}

	/// Ground whose real color is `real` (see [`crate::earth_maps`]). The theme's and cover's
	/// colors keep how light or dark it is, so deserts, forests and snow still show.
	fn ground(self, real: Rgb) -> Rgb {
		let (dark, light) = match self {
			EarthColors::Natural => return real,
			EarthColors::Theme { accent, .. } => (accent, accent),
			EarthColors::Dynamic { line, .. } => (line, line),
		};
		let lightness = 0.3 * real[0] + 0.55 * real[1] + 0.15 * real[2];
		// Forest is a dark shade of the color, sand the color itself, and snow nearly white.
		let color = if lightness < 0.6 {
			mix(BLACK, dark, 0.25 + 0.75 * lightness / 0.6)
		} else {
			mix(light, WHITE, 0.85 * (lightness - 0.6) / 0.4)
		};
		let color = color.to_rgb();
		[color.r, color.g, color.b]
	}

	/// The light `added` by the clouds, the sea and the sun's glare (see
	/// [`crate::earth_light`]). In the theme's and cover's colors, whatever in it isn't white
	/// takes their color instead.
	pub fn lit(self, added: Rgb) -> Rgb {
		if self == EarthColors::Natural {
			return added;
		}
		let most = added[0].max(added[1]).max(added[2]);
		let white = added[0].min(added[1]).min(added[2]);
		let air = self.air().to_rgb();
		let full = air.r.max(air.g).max(air.b).max(0.01);
		[air.r, air.g, air.b].map(|tint| white + (most - white) * tint / full)
	}

	/// The stars, and the Moon in the theme's and cover's colors.
	fn stars(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(220.0 / 360.0, 0.3, 0.92, 1.0),
			EarthColors::Theme { band, accent } => mix(band, accent, 0.85),
			EarthColors::Dynamic { line, .. } => line,
		}
	}

	/// The Moon's sunlit highlands: a slightly warm grey in the natural colors, like the real
	/// Moon; otherwise the same as the stars.
	pub fn moon(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(40.0 / 360.0, 0.08, 0.86, 1.0),
			_ => self.stars(),
		}
	}

	/// Space right behind the Moon.
	pub fn behind_moon(self) -> Hsla {
		self.space()
	}

	/// A star whose real color is `real`: exactly that in the natural colors, otherwise the
	/// theme's star color tinted towards it.
	pub fn star(self, real: Hsla) -> Hsla {
		match self {
			EarthColors::Natural => real,
			_ => mix(self.stars(), real, STAR_TINT),
		}
	}

	/// The sun's disc and halo: a warm light orange in the natural colors, otherwise a pale
	/// version of the theme's or cover's color.
	pub fn sun_glow(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(32.5 / 360.0, 1.0, 0.755, 1.0),
			EarthColors::Theme { accent, .. } => mix(accent, WHITE, 0.6),
			EarthColors::Dynamic { line, light, .. } => mix(light.unwrap_or(line), WHITE, 0.6),
		}
	}

	/// The air by day.
	pub fn air(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(205.0 / 360.0, 0.85, 0.62, 1.0),
			EarthColors::Theme { accent, .. } => accent,
			EarthColors::Dynamic { line, light, .. } => light.unwrap_or(line),
		}
	}

	/// The air where the Earth's edge crosses from day into night.
	pub fn sunset(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(24.0 / 360.0, 0.95, 0.6, 1.0),
			EarthColors::Theme { band, accent } => mix(accent, band, 0.35),
			EarthColors::Dynamic { line, .. } => line,
		}
	}

	/// City lights on the night side.
	fn lights(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(42.5 / 360.0, 0.62, 0.79, 1.0),
			EarthColors::Theme { accent, .. } => accent,
			EarthColors::Dynamic { line, light, .. } => light.unwrap_or(line),
		}
	}
}

/// Where the film has got to.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EarthScene {
	/// Scene time in seconds, which moves the camera along its shots. It only runs while the
	/// music does, so pausing and resuming carries on from the same picture.
	time: f32,
	/// How fast scene time runs, from 0 (still) to 1 (full speed).
	speed: f32,
	/// Which film it is: a random number that decides the order of its shots (see
	/// [`crate::earth_shots`]).
	film: u32,
	/// The time its sky shows (seconds after 1 January 1970, UTC). It is the real time, except
	/// that it stops whenever the picture does. The Earth turns under the sun, so with the real
	/// time the land and clouds would jump when playback resumes. The next change of shot, when
	/// the picture is black, puts it right.
	clock: f64,
	/// The eclipse shot being shown, if one is, and the scene time it began at. The film waits
	/// for it.
	eclipse: Option<(EclipseShot, f32)>,
	/// How much scene time has gone to eclipse shots so far (seconds), which the film's own time
	/// leaves out.
	held: f32,
}

impl EarthScene {
	/// A fresh scene, its film picked by the random number `seed`. It opens on another shot than
	/// `last`, the scene before it, opened on or was showing when it was left. `now` is the real
	/// time (see [`crate::earth_sky::unix_now`]).
	pub fn after(last: Option<EarthScene>, seed: u32, now: f64) -> Self {
		let mut film = seed;
		if let Some(last) = last {
			let seen = [
				showing(0.0, last.film),
				showing(last.film_time(), last.film),
			];
			while seen.contains(&showing(0.0, film)) {
				film = film.wrapping_add(1);
			}
		}
		Self {
			film,
			clock: now,
			..Self::default()
		}
	}

	/// The weather whose clouds it shows (see [`Maps::new`]) now, and [`CLOUDS_AHEAD`] from now.
	/// It keeps the same clouds until its film has shown every shot once, then gets others for
	/// the next time through.
	pub fn weathers(self) -> [u32; 2] {
		let film_time = self.film_time();
		[film_time, film_time + CLOUDS_AHEAD].map(|time| {
			let round = rounds(time, self.film) as u32;
			self.film ^ round.wrapping_mul(0x9E37_79B9)
		})
	}

	/// Move the scene on by `elapsed` real time. Playing eases up to full speed; stopping eases
	/// down to a halt; pausing freezes it at once. The music itself is ignored, like the PS3's
	/// Earth. `now` is the real time, which its sky goes back to at each change of shot. Returns
	/// whether the scene is still moving (so whether another frame is needed).
	pub fn advance(&mut self, elapsed: Duration, transport: Transport, now: f64) -> bool {
		match transport {
			Transport::Paused => return false,
			Transport::Playing => self.speed = eased(self.speed, elapsed, START_TIME, true),
			Transport::Stopped => self.speed = eased(self.speed, elapsed, SETTLE_TIME, false),
		}
		let ended = shots_ended(self.film_time(), self.film);
		self.time += elapsed.as_secs_f32() * self.speed;
		let changes = match self.eclipse {
			Some((_, began)) => self.time - began >= ECLIPSE_SECONDS,
			None => shots_ended(self.film_time(), self.film) != ended,
		};
		if changes {
			self.clock = now;
			self.change_shot();
		} else {
			self.clock += elapsed.as_secs_f64();
		}
		transport == Transport::Playing || self.speed > 0.0
	}

	/// Move on to the next shot, which is that of an eclipse if there is one now and it is its
	/// turn (see [`eclipse_turn`]).
	fn change_shot(&mut self) {
		if let Some((_, began)) = self.eclipse.take() {
			// The film carries on where it stopped. A hair later, so that rounding can't put it
			// back before the change of shot, where the eclipse would get another turn.
			self.held += self.time - began - 0.01;
		} else if let Some(eclipse) = eclipse_in(self.sky()) {
			let played = shots_ended(self.film_time(), self.film);
			self.eclipse = eclipse_turn(self.film, played, eclipse).map(|shot| (shot, self.time));
		}
	}

	/// How far the film's own shots have got (seconds). It stands still during an eclipse shot.
	fn film_time(self) -> f32 {
		self.eclipse.map_or(self.time, |(_, began)| began) - self.held
	}

	/// The camera's aim with the sun and the Moon as in `sky`, and how dark the picture is (see
	/// [`shot_at`]).
	fn aim(self, sky: Sky) -> (Aim, f32) {
		match self.eclipse {
			Some((shot, began)) => eclipse_shot_at(shot, self.time - began, sky),
			None => shot_at(self.film_time(), self.film, sky.sun),
		}
	}

	/// Whether it shows the Moon covering the sun, with no Earth in the picture.
	fn faces_covered_sun(self) -> bool {
		matches!(self.eclipse, Some((EclipseShot::CoveredSun, _)))
	}

	/// The sun, the Moon and the stars it shows now.
	pub fn sky(self) -> Sky {
		sky_at(self.clock)
	}
}

/// The sheets of land, ice and light for one stretch of time (see [`STRETCH`]).
#[derive(Default)]
struct Sheets {
	land: Sheet,
	ice: Sheet,
	light: Sheet,
}

/// The sheets being shown, and those for the stretch of time after it, which are worked out in
/// the background while the first are shown, so that no frame has to wait for them.
#[derive(Default)]
pub struct EarthSheets {
	shown: Sheets,
	/// The thread working out the next ones, whose result is picked up when they are needed.
	next: Option<JoinHandle<Sheets>>,
	/// Those shown last, whose memory the next ones are written into.
	spare: Sheets,
	/// What the sheets are for. Its scene time is the start of the stretch being shown.
	seen: Option<Seen>,
}

/// Everything the sheets depend on.
#[derive(Clone, Copy, PartialEq)]
struct Seen {
	scene: EarthScene,
	bounds: Bounds<Pixels>,
	scale: f32,
	colors: EarthColors,
	/// Whose clouds the maps had, or `None` if they weren't ready.
	weather: Option<u32>,
}

impl EarthSheets {
	/// How far through the stretch of time being shown `scene` is (0 to 1).
	fn share(&self, scene: EarthScene) -> f32 {
		let start = self.seen.map_or(0.0, |seen| seen.scene.time);
		((scene.time - start) / STRETCH).clamp(0.0, 1.0)
	}

	/// How many seconds of scene time old they are for a frame showing `now`: endlessly old if
	/// anything but the time has changed.
	fn age(&self, now: Seen) -> f32 {
		let Some(seen) = self.seen else {
			return f32::INFINITY;
		};
		// Speed only matters to the fade, which isn't in the sheets.
		let same = Seen {
			scene: EarthScene {
				film: seen.scene.film,
				eclipse: seen.scene.eclipse,
				held: seen.scene.held,
				..now.scene
			},
			..seen
		} == now;
		if same {
			(now.scene.time - seen.scene.time).abs()
		} else {
			f32::INFINITY
		}
	}
}

/// The map's outlines, placed on the globe.
struct GlobeMap {
	land: Vec<Outline>,
	water: Vec<Outline>,
	shelf: Vec<Outline>,
	/// Dry grassland, near-desert, sand and dunes (see [`DRY`]).
	dry: [Vec<Outline>; 4],
	/// Hills, highlands and high mountains (see [`HEIGHTS`]).
	heights: [Vec<Outline>; 3],
	ice: Vec<Outline>,
	/// All the snow, then where it lies thick (see [`SNOWS`]).
	snow: [Vec<Outline>; 2],
	/// The deep sea, from the ocean floor to its deepest parts (see [`DEEP_SEA_SHADES`]).
	sea_depths: [Vec<Outline>; 4],
}

/// The map placed on the globe, worked out the first time it is needed, then kept, so each
/// frame only has to work out where the camera sees it.
fn globe_map() -> &'static GlobeMap {
	static MAP: OnceLock<GlobeMap> = OnceLock::new();
	MAP.get_or_init(|| {
		let place = |outlines: &[&[i16]]| -> Vec<Outline> {
			outlines.iter().filter_map(|o| Outline::new(o)).collect()
		};
		GlobeMap {
			land: place(LAND),
			water: place(WATER),
			shelf: place(&with_islands(SHELF, false)),
			dry: [DRY_GRASSLAND, NEAR_DESERT, SAND, DUNES].map(place),
			heights: [HILLS, HIGHLANDS, HIGH_MOUNTAINS].map(place),
			ice: place(ICE),
			snow: [SNOW, THICK_SNOW].map(place),
			sea_depths: [DEEP_SEA, DEEPER_SEA, ABYSS, DEEPEST_SEA]
				.map(|depth| place(&with_islands(depth, true))),
		}
	})
}

/// The outlines of a `layer` of the sea, and those of the islands it would otherwise be painted
/// over. The sea is painted inside the layer's shape if `sea_inside`, or else all round it (as the
/// open sea is round the shallows). The map leaves out small shallows, and with them the gaps for
/// small islands far from any other land: most of Hawaii, Cyprus.
///
/// An outline inside another cuts a hole, so adding an island's outline leaves it dry. That only
/// works for islands wholly in the painted sea.
fn with_islands(layer: &[&'static [i16]], sea_inside: bool) -> Vec<&'static [i16]> {
	let points = |outline: &'static [i16]| {
		let pairs = outline.as_chunks::<2>().0.iter();
		pairs.map(|&[lon, lat]| (degrees(lon), degrees(lat)))
	};
	let drowned = |island: &&'static [i16]| {
		points(island).all(|(lon, lat)| in_layer(layer, lon, lat) == sea_inside)
			// Nor may the layer's edge run through the middle of it.
			&& !layer
				.iter()
				.any(|outline| points(outline).any(|(lon, lat)| inside(island, lon, lat)))
	};
	let islands = LAND.iter().copied().filter(drowned);
	layer.iter().copied().chain(islands).collect()
}

/// Paint `scene` into `bounds` in `colors`, with the sun, Moon and stars where `sky` says (see
/// [`EarthScene::sky`]). The module's documentation says what is painted in which
/// order. `maps` are the ground's colors and the clouds, or `None` while they are still being
/// worked out; until then the land is one color and the sky is clear.
///
/// `sheets` are kept from frame to frame (see [`EarthSheets`]).
///
/// Soft glows and squares are painted in layers (`paint_layer`) covering the whole picture.
/// GPUI decides itself what to send to the GPU together, and the layers keep it from mixing
/// them in between the paths, which would be slow. Paths themselves stay out of layers: GPUI
/// takes shapes in one layer not to overlap.
pub fn paint_earth(
	bounds: Bounds<Pixels>,
	scene: EarthScene,
	sky: Sky,
	colors: EarthColors,
	maps: Option<&Arc<Maps>>,
	sheets: &mut EarthSheets,
	window: &mut Window,
) {
	window.paint_quad(fill(bounds, colors.space()));
	let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
	let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let (aim, dark) = scene.aim(sky);
	// A scene that came to rest in the middle of a fade isn't left dark.
	let dark = dark * scene.speed;
	let camera = Camera::new(aim, left, top, width, height);
	let picture = Picture {
		bounds,
		scene,
		camera,
		sky,
		colors,
	};
	refresh(bounds, scene, sky, colors, maps, sheets, window);
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		if scene.faces_covered_sun() {
			paint_covered_sun(picture, sheets, window);
		} else {
			paint_globe(picture, maps, sheets, window);
		}
		if dark > 0.0 {
			window.paint_quad(fill(bounds, colors.space().opacity(dark)));
		}
	});
}

/// Paint the Moon covering the sun, and the stars that come out when it does.
fn paint_covered_sun(picture: Picture, sheets: &EarthSheets, window: &mut Window) {
	let Picture {
		bounds,
		scene,
		camera,
		sky,
		colors,
	} = picture;
	let Some(corona) = Corona::new(camera, sky, colors) else {
		return;
	};
	paint_stars(bounds, camera, sky.stars, corona.darkness(), colors, window);
	sheets.shown.light.paint(sheets.share(scene), window);
	corona.paint_discs(window);
}

/// Paint the globe, with the sky behind it.
fn paint_globe(
	picture: Picture,
	maps: Option<&Arc<Maps>>,
	sheets: &EarthSheets,
	window: &mut Window,
) {
	let Picture {
		bounds,
		scene,
		camera,
		sky,
		colors,
	} = picture;
	let light = light_at(scene, camera, bounds, sky, colors, maps.map(Arc::as_ref));
	let share = sheets.share(scene);
	let exposure = light.exposure();
	paint_stars(bounds, camera, sky.stars, exposure.max(1.0), colors, window);
	paint_planets(bounds, camera, sky, exposure.max(1.0), colors, window);
	paint_moon(camera, sky, colors, window);
	window.paint_layer(|window| paint_sun(camera, sky.sun, colors, window));
	paint_plain_land(camera, colors, window);
	sheets.shown.land.paint(share, window);
	paint_land_layers(camera, sky.sun, colors, window);
	sheets.shown.ice.paint(share, window);
	paint_sea(camera, colors, window);
	window.paint_layer(|window| {
		let hidden = |x: f32, y: f32| {
			place_seen(camera, x, y, GRAIN_MARGIN)?;
			Some(light.veil(x, y).hides)
		};
		paint_grain(bounds, hidden, window);
	});
	sheets.shown.light.paint(share, window);
	let towns = seen_towns(camera, &light, stretched_unit(sky.sun), bounds);
	paint_threads(&towns, exposure, colors, window);
	window.paint_layer(|window| paint_city_glows(&towns, exposure, colors, window));
	paint_towns(&towns, exposure, colors, window);
	tidy_edge(&light, sky, colors, window);
	paint_rim(&light, stretched_unit(sky.sun), colors, window);
	window.paint_layer(|window| paint_flash(camera, sky.sun, colors, window));
}

/// What a frame shows: `scene`, seen by `camera` under `sky`, drawn in `colors` in `bounds`.
#[derive(Clone, Copy)]
struct Picture {
	bounds: Bounds<Pixels>,
	scene: EarthScene,
	camera: Camera,
	sky: Sky,
	colors: EarthColors,
}

/// The light on `scene` as `camera` sees it, for a picture filling `bounds`.
fn light_at(
	scene: EarthScene,
	camera: Camera,
	bounds: Bounds<Pixels>,
	sky: Sky,
	colors: EarthColors,
	maps: Option<&Maps>,
) -> Light<'_> {
	let drift = scene.time * CLOUD_DRIFT;
	let mut light = Light::new(camera, sky.sun, sky.moon, drift, maps, colors);
	let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
	light.eclipse(sky);
	light.expose(left, top, bounds.right().into(), bounds.bottom().into());
	light.look_every(finest_square(bounds));
	light
}

/// How wide the light's smallest squares are (pixels) for a picture filling `bounds`.
fn finest_square(bounds: Bounds<Pixels>) -> f32 {
	let area = f32::from(bounds.size.width) * f32::from(bounds.size.height);
	(area / FINEST_SQUARES).sqrt().max(FINEST)
}

/// Get the `sheets` ready for a frame showing `scene`: move on to the next stretch of time once
/// the last is over, and have the one after it worked out in the background.
fn refresh(
	bounds: Bounds<Pixels>,
	scene: EarthScene,
	sky: Sky,
	colors: EarthColors,
	maps: Option<&Arc<Maps>>,
	sheets: &mut EarthSheets,
	window: &Window,
) {
	let now = Seen {
		scene,
		bounds,
		scale: window.scale_factor(),
		colors,
		weather: maps.map(|maps| maps.weather()),
	};
	let age = sheets.age(now);
	if age >= STRETCH {
		let next = sheets.next.take();
		let mut starts = now;
		let shown = match (sheets.seen, next) {
			(Some(seen), Some(next)) if age < 2.0 * STRETCH => {
				// It carries on exactly where the last stretch ended.
				starts.scene.time = seen.scene.time + STRETCH;
				next.join().expect("working out the sheets never fails")
			}
			// Nothing for this picture yet.
			_ => {
				let old = std::mem::take(&mut sheets.shown);
				work_out(old, now, sky, maps.map(Arc::as_ref))
			}
		};
		sheets.spare = std::mem::replace(&mut sheets.shown, shown);
		sheets.seen = Some(starts);
	}
	// Not before the picture has moved on: while the window is being resized, every frame is a
	// new picture and the next stretch would never be used.
	if let Some(mut after) = sheets.seen.filter(|seen| scene.time > seen.scene.time)
		&& sheets.next.is_none()
	{
		after.scene.time += STRETCH;
		// The thread may outlive this frame, so it gets the maps for itself. Cloning an `Arc`
		// only counts one more owner; the maps aren't copied.
		let maps = maps.cloned();
		let spare = std::mem::take(&mut sheets.spare);
		let work = move || work_out(spare, after, sky, maps.as_deref());
		sheets.next = Some(thread::spawn(work));
	}
}

/// Turn `sheets` into those for the stretch of time that starts with the picture `seen`.
fn work_out(mut sheets: Sheets, seen: Seen, sky: Sky, maps: Option<&Maps>) -> Sheets {
	let Seen {
		scene,
		bounds,
		scale,
		colors,
		..
	} = seen;
	// The light at the start, half way through and at the end. The camera follows a fixed path,
	// so where it will be is known.
	let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
	let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
	let cameras = [0.0, 0.5, 1.0].map(|share| {
		let scene = EarthScene {
			time: scene.time + share * STRETCH,
			..scene
		};
		let (aim, _) = scene.aim(sky);
		(scene, Camera::new(aim, left, top, width, height))
	});
	let finest = finest_square(bounds);
	if scene.faces_covered_sun() {
		// There is no ground or ice to show, only the corona and the sun's glare.
		let coronas = cameras.map(|(_, camera)| Corona::new(camera, sky, colors));
		let inks = Inks::over_time(coronas.each_ref().map(|corona| {
			move |x: f32, y: f32| -> Ink {
				corona.as_ref().map_or([0.0; 4], |corona| corona.ink(x, y))
			}
		}));
		sheets
			.light
			.work_out(bounds, finest, scale, LIGHT_TOLERANCE, inks);
		return sheets;
	}
	let lights = cameras.map(|(scene, camera)| light_at(scene, camera, bounds, sky, colors, maps));
	let lights = lights.each_ref();
	let inks = Inks::over_time(lights.map(|light| {
		move |x: f32, y: f32| -> Ink {
			let veil = light.veil(x, y);
			let [r, g, b] = veil.added;
			[r, g, b, veil.hides]
		}
	}));
	sheets
		.light
		.work_out(bounds, finest, scale, LIGHT_TOLERANCE, inks);
	let finest = LAND_ROUGHER * finest;
	let inks = Inks::over_time(
		lights.map(|light| move |x, y| land_ink(x, y, finest, light, colors, maps)),
	);
	sheets
		.land
		.work_out(bounds, finest, scale, LAND_TOLERANCE, inks);
	let inks =
		Inks::over_time(lights.map(|light| move |x, y| ice_ink(x, y, finest, light, colors, maps)));
	sheets
		.ice
		.work_out(bounds, finest, scale, ICE_TOLERANCE, inks);
	sheets
}

/// Paint the whole globe as plain land. It shows only right at the globe's edge, where the sheet
/// of land stops short (see [`place_seen`]), and until the maps are ready.
fn paint_plain_land(camera: Camera, colors: EarthColors, window: &mut Window) {
	let [r, g, b] = colors.ground(PLAIN_LAND);
	if let Some(path) = fill_path(&[&disc_outline(camera)]) {
		window.paint_path(path, gpui::Rgba { r, g, b, a: 1.0 });
	}
}

/// The land's plain color at `(x, y)` on screen, by its climate. It covers the whole globe, sea
/// and all: [`paint_sea`] covers what isn't land, and [`paint_land_layers`] adds the rest.
///
/// It fades out a few squares (each `finest` pixels wide) from the globe's edge, so that none
/// sticks out and no steps show.
fn land_ink(
	x: f32,
	y: f32,
	finest: f32,
	light: &Light,
	colors: EarthColors,
	maps: Option<&Maps>,
) -> Ink {
	let camera = light.camera();
	let seen = maps.and_then(|maps| Some((maps, place_seen(camera, x, y, 2.0 * finest)?)));
	let Some((maps, place)) = seen else {
		return [0.0; 4];
	};
	let shows = smoothstep(0.05, 0.3, camera.facing(place));
	let [r, g, b] = colors.ground(maps.ground(place)).map(|c| c * shows);
	[r, g, b, shows]
}

/// The ice sheets at `(x, y)` on screen (see [`crate::earth_ice`]). It fades out towards the
/// globe's edge like [`land_ink`].
fn ice_ink(
	x: f32,
	y: f32,
	finest: f32,
	light: &Light,
	colors: EarthColors,
	maps: Option<&Maps>,
) -> Ink {
	let camera = light.camera();
	let seen = maps.and_then(|maps| Some((maps, place_seen(camera, x, y, 2.0 * finest)?)));
	let Some((maps, place)) = seen else {
		return [0.0; 4];
	};
	let across = 1.5 * finest / camera.ground_scale(place);
	let (color, solid) = maps.ice(place, across, light.sun());
	if solid <= 0.0 {
		return [0.0; 4];
	}
	let shows = solid * smoothstep(0.05, 0.3, camera.facing(place));
	let [r, g, b] = colors.ground(color).map(|c| c * shows);
	[r, g, b, shows]
}

/// Paint what the maps know about the land as sharp shapes: the heights, lowest first, each
/// with a shadowed edge peeking out on its far side from the sun and a lit one on its near side;
/// then the dry land, the snow on the mountains and the ice.
fn paint_land_layers(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let map = globe_map();
	let painted = |color: Rgb, alpha: f32| {
		let [r, g, b] = colors.ground(color);
		Hsla::from(gpui::Rgba { r, g, b, a: alpha })
	};
	let shift = slope_shift(camera, sun);
	// Shapes standing out from the ground, with a lit and a shadowed edge.
	let slopes = |shapes: &[Vec<Point<Pixels>>], color: Hsla, window: &mut Window| {
		if let Some((x, y)) = shift {
			paint_shapes(shapes, (-x, -y), BLACK.opacity(SLOPE_SHADOW), window);
			paint_shapes(shapes, (x, y), WHITE.opacity(SLOPE_LIGHT), window);
		}
		paint_shapes(shapes, (0.0, 0.0), color, window);
	};
	for (outlines, (color, alpha)) in map.heights.iter().zip(HEIGHTS) {
		slopes(
			&layer_shapes(camera, outlines),
			painted(color, alpha),
			window,
		);
	}
	for (outlines, (color, alpha)) in map.dry.iter().zip(DRY) {
		let shapes = layer_shapes(camera, outlines);
		paint_shapes(&shapes, (0.0, 0.0), painted(color, alpha), window);
	}
	for (outlines, (color, alpha)) in map.snow.iter().zip(SNOWS) {
		slopes(
			&layer_shapes(camera, outlines),
			painted(color, alpha),
			window,
		);
	}
	let shapes = layer_shapes(camera, &map.ice);
	paint_shapes(&shapes, (0.0, 0.0), painted(PLAIN_ICE, 0.94), window);
}

/// Which way, and how far (pixels), a height's lit edge reaches out towards the sun on screen;
/// its shadowed edge reaches the other way. `None` with the sun straight behind the camera or in
/// front of it, where slopes are lit evenly all round.
fn slope_shift(camera: Camera, sun: Vector) -> Option<(f32, f32)> {
	let (x, y) = (dot(sun, camera.right), -dot(sun, camera.up));
	let sideways = x.hypot(y);
	if sideways < 0.05 {
		return None;
	}
	let radius = camera.ground_scale(normalised(camera.round_at));
	let reach = SLOPE * radius * sideways.min(1.0) / sideways;
	Some((x * reach, y * reach))
}

/// Paint `shapes` (from [`layer_shapes`]) as one shape in `color`, moved by `offset` (pixels):
/// where one outline lies inside another, it cuts a hole, and one inside that fills it again.
/// Shapes wholly outside the picture are left out, as working out a shape takes a while.
fn paint_shapes(
	shapes: &[Vec<Point<Pixels>>],
	offset: (f32, f32),
	color: Hsla,
	window: &mut Window,
) {
	let offset = point(px(offset.0), px(offset.1));
	let picture = window.content_mask().bounds;
	let moved: Vec<Vec<Point<Pixels>>> = shapes
		.iter()
		.map(|shape| shape.iter().map(|p| *p + offset).collect::<Vec<_>>())
		.filter(|shape| reaches_into(shape, picture))
		.collect();
	let outlines: Vec<&[Point<Pixels>]> = moved.iter().map(Vec::as_slice).collect();
	if let Some(path) = fill_path(&outlines) {
		window.paint_path(path, color);
	}
}

/// Whether any of `shape` could show inside `picture`: whether the smallest upright box round it
/// overlaps it.
fn reaches_into(shape: &[Point<Pixels>], picture: Bounds<Pixels>) -> bool {
	let (from, to) = (picture.origin, picture.bottom_right());
	// Not wholly past any one side.
	shape.iter().any(|p| p.x > from.x)
		&& shape.iter().any(|p| p.x < to.x)
		&& shape.iter().any(|p| p.y > from.y)
		&& shape.iter().any(|p| p.y < to.y)
}

/// Paint a thin strip of plain space along the globe's edge, so that the edge is a clean curve.
/// The light's sheet is made of squares and reaches a little past it, which would show as a
/// zigzag on the night side of a theme's paler space. (In black space it can't be seen.) Left
/// out by the sun and the Moon, which the strip would cut into.
fn tidy_edge(light: &Light, sky: Sky, colors: EarthColors, window: &mut Window) {
	if colors == EarthColors::Natural {
		return;
	}
	let camera = light.camera();
	let (moon, away) = moon_from(camera, sky);
	let moon_room = MOON_RADIUS / away + MOON_ROOM / camera.focal;
	let past = 1.0 + light.overhang() / camera.ground_scale(limb_at(camera, 0.0));
	let at = |angle: f32, reach: f32| project(camera, scaled(limb_at(camera, angle), reach));
	let clear = |angle: f32| {
		let (x, y) = at(angle, 1.0);
		let from_moon = plus(normalised(camera.true_ray(x, y)), scaled(moon, -1.0));
		light.glare(x, y) < 0.01 && length(from_moon) > moon_room
	};
	let corner = |(x, y): (f32, f32)| point(px(x), px(y));
	let pieces: Vec<[Point<Pixels>; 4]> = (0..EDGE_PIECES)
		.map(|piece| {
			let angle = |piece: usize| TAU * piece as f32 / EDGE_PIECES as f32;
			(angle(piece), angle(piece + 1))
		})
		.filter(|(start, end)| clear(*start) && clear(*end))
		.map(|(start, end)| {
			[
				corner(at(start, 1.0)),
				corner(at(end, 1.0)),
				corner(at(end, past)),
				corner(at(start, past)),
			]
		})
		.collect();
	// All in one shape, so no seams show between the pieces.
	let outlines: Vec<&[Point<Pixels>]> = pieces.iter().map(|piece| piece.as_slice()).collect();
	if let Some(path) = fill_path_by(&outlines, FillRule::NonZero) {
		window.paint_path(path, colors.space());
	}
}

/// Paint the rim of air round the globe's edge, in pieces each lit by where the sun is for that
/// stretch of the edge: blue by day, orange where the edge crosses from day into night, fading
/// out on the night side, and glowing white where the sun is just coming up. Along the edge each
/// piece has one color, so where the color changes quickly the pieces are cut finer (see
/// [`rim_angles`]), or the steps between them would show.
fn paint_rim(light: &Light, sun: Vector, colors: EarthColors, window: &mut Window) {
	let camera = light.camera();
	let (air, sunset) = (colors.air(), colors.sunset());
	// The least each band reaches, as a share of the globe's radius: a hairline.
	let pixel = 1.0 / camera.ground_scale(limb_at(camera, 0.0));
	let hairline = 0.6 * pixel;
	let picture = window.content_mask().bounds;
	let at = |angle: f32, reach: f32| {
		let (x, y) = project(camera, scaled(limb_at(camera, angle), reach));
		point(px(x), px(y))
	};
	// Each piece shares its corners exactly with the pieces next to it, so they neither overlap
	// nor leave gaps, which would show as beads.
	let look = |angle: f32| {
		let place = limb_at(camera, angle);
		let (sunset_share, lit) = rim_look(dot(place, sun));
		let sunrise = light.sunrise(normalised(place));
		// The rim is drawn over the light's sheet, so it has to whiten in the sun's glare itself.
		let (x, y) = project(camera, place);
		[
			sunset_share,
			lit.max(sunrise),
			sunrise.max(light.glare(x, y)),
		]
	};
	for pair in rim_angles(look).windows(2) {
		let (start, end) = (pair[0], pair[1]);
		let middle = (start + end) / 2.0;
		let [sunset_share, shown, sunrise] = look(middle);
		if shown <= 0.0 {
			continue;
		}
		let color = mix(air, sunset, sunset_share);
		let color = mix(color, sunrise_color(colors, sunrise), sunrise);
		// The part of the rim from one reach to another.
		let strip = |from: f32, to: f32| {
			let corners = [
				at(start, from),
				at(middle, from),
				at(end, from),
				at(end, to),
				at(middle, to),
				at(start, to),
			];
			let path = reaches_into(&corners, picture).then(|| fill_path(&[&corners]))??;
			Some((path, smallest_box(&corners)))
		};
		for (band, (inwards, outwards, alpha)) in RIM_BANDS.into_iter().enumerate() {
			let (next_in, next_out) = RIM_BANDS
				.get(band + 1)
				.map_or((RIM_LINE.0, RIM_LINE.0), |next| (next.0, next.1));
			let full = color.opacity(alpha * shown);
			// How far this end of the band is from the edge, and where it is at full strength:
			// at least a pixel further on, so that it is soft on a small globe as well.
			for (far, near) in [(-inwards, -next_in), (outwards, next_out)] {
				let far = far.signum() * far.abs().max(hairline);
				let near = far - far.signum() * (far - near).abs().max(pixel);
				if let Some((path, bounds)) = strip(1.0, 1.0 + far) {
					// Straight across the edge, which isn't quite towards the globe's middle: seen
					// off to one side, the globe's outline is a little oval.
					let along = at(end, 1.0) - at(start, 1.0);
					let clear = at(middle, 1.0 + far);
					let ends = (clear, straight_across(clear, at(middle, 1.0 + near), along));
					let fade = fade_between(bounds, ends, full);
					window.paint_path(path, fade);
				}
			}
		}
		let (reach, alpha) = RIM_LINE;
		let reach = reach.max(hairline);
		if let Some((path, _)) = strip(1.0 - reach, 1.0 + reach) {
			window.paint_path(path, color.opacity(alpha * shown));
		}
	}
}

/// The smallest upright box round `places`.
fn smallest_box(places: &[Point<Pixels>]) -> Bounds<Pixels> {
	let Some((first, rest)) = places.split_first() else {
		return Bounds::default();
	};
	let (from, to) = rest.iter().fold((*first, *first), |(from, to), place| {
		(from.min(place), to.max(place))
	});
	Bounds::from_corners(from, to)
}

/// The place `to`, moved in the direction `along` until it is straight across from `from`.
fn straight_across(from: Point<Pixels>, to: Point<Pixels>, along: Point<Pixels>) -> Point<Pixels> {
	let (x, y) = (f32::from(along.x), f32::from(along.y));
	let apart = to - from;
	let aside = f32::from(apart.x) * x + f32::from(apart.y) * y;
	let share = aside / (x * x + y * y).max(1e-6);
	point(to.x - along.x * share, to.y - along.y * share)
}

/// A gradient for a shape filling `bounds`: clear at the first of the `ends` and before it, and
/// `color` at the second and beyond.
fn fade_between(
	bounds: Bounds<Pixels>,
	(clear, full): (Point<Pixels>, Point<Pixels>),
	color: Hsla,
) -> Background {
	let (angle, [from, to]) = gradient_between(bounds, clear, full);
	linear_gradient(
		angle,
		linear_color_stop(color.opacity(0.0), from),
		linear_color_stop(color, to),
	)
}

/// The angle (degrees) and the two stops of a gradient that runs straight from the place `start`
/// to the place `end`, for a shape filling `bounds`. GPUI squeezes a gradient's direction along
/// with the shape, and counts its stops as shares of the shape's size, so both are undone here.
fn gradient_between(
	bounds: Bounds<Pixels>,
	start: Point<Pixels>,
	end: Point<Pixels>,
) -> (f32, [f32; 2]) {
	let wide = f32::from(bounds.size.width).max(1e-3);
	let high = f32::from(bounds.size.height).max(1e-3);
	let (x, y) = (f32::from(end.x - start.x), f32::from(end.y - start.y));
	let long = x.hypot(y).max(1e-6);
	let (x, y) = (x / long, y / long);
	let squeezed = if wide > high {
		(x, y * wide / high)
	} else {
		(x * high / wide, y)
	};
	let extent = if x.abs() > y.abs() { wide } else { high };
	let middle = bounds.center();
	let share = |place: Point<Pixels>| {
		let (right, down) = (f32::from(place.x - middle.x), f32::from(place.y - middle.y));
		0.5 + (right * x + down * y) / extent
	};
	// GPUI counts the angle from straight up, clockwise.
	let angle = squeezed.1.atan2(squeezed.0).to_degrees() + 90.0;
	(angle, [share(start), share(end)])
}

/// How the rim looks where the sun is `facing` its air (the sine of the sun's angle above the
/// horizon): how far its color has turned from the day's blue to the sunset's orange (0 to 1),
/// and how lit it is (0 dark to 1 fully lit).
fn rim_look(facing: f32) -> (f32, f32) {
	let sunset_share = (-((facing - SUNSET) / 0.18).powi(2)).exp();
	(
		sunset_share,
		smoothstep(SUNSET - 0.2, SUNSET + 0.15, facing),
	)
}

/// Where the rim's pieces start and end, as angles round the edge from 0 to a full turn: the
/// edge is cut into [`RIM_PIECES`], and each of those again where the rim's look changes, so
/// that pieces next to each other differ by about [`RIM_STEP`] at most.
fn rim_angles(look: impl Fn(f32) -> [f32; 3]) -> Vec<f32> {
	let change =
		|a: [f32; 3], b: [f32; 3]| (0..3).fold(0.0, |most: f32, k| most.max((a[k] - b[k]).abs()));
	let mut angles = vec![0.0];
	for piece in 0..RIM_PIECES {
		let start = TAU * piece as f32 / RIM_PIECES as f32;
		let end = TAU * (piece + 1) as f32 / RIM_PIECES as f32;
		// Measured through the middle, so a change that rises and falls again still counts.
		let middle = look((start + end) / 2.0);
		let total = change(look(start), middle) + change(middle, look(end));
		let cuts = ((total / RIM_STEP).ceil() as usize).clamp(1, RIM_MOST_CUTS);
		angles.extend((1..=cuts).map(|cut| start + (end - start) * cut as f32 / cuts as f32));
	}
	angles
}

/// The place on the round globe seen at `(x, y)` on screen, or `None` if that is past the
/// globe's edge or within about `margin` pixels of it.
fn place_seen(camera: Camera, x: f32, y: f32, margin: f32) -> Option<Vector> {
	let direction = normalised(camera.ray(x, y));
	let from = camera.round_at;
	let nearest = -dot(from, direction);
	let far = dot(from, from);
	let clearance = far - nearest * nearest;
	// How far a pixel reaches across the globe, by its edge.
	let pixel = far.sqrt() / camera.focal;
	if nearest <= 0.0 || clearance >= 1.0 - 2.0 * margin * pixel {
		return None;
	}
	let hits = nearest - (1.0 - clearance).sqrt();
	Some(plus(from, scaled(direction, hits)))
}

/// Paint the sea over whatever isn't land, along the real coastlines: the shallows first, then
/// the open sea further out, darker over the deep ocean floor, and the inland seas.
fn paint_sea(camera: Camera, colors: EarthColors, window: &mut Window) {
	let map = globe_map();
	let mut paint = |shapes: &[Vec<Point<Pixels>>], color: Hsla| {
		paint_shapes(shapes, (0.0, 0.0), color, window);
	};
	// Shapes are filled where an odd number of outlines lie round a spot, so adding the whole
	// globe's outline to the land's fills everything but the land. The shallows' outlines go
	// round the land as well, so the same trick fills the open sea.
	let all_but = |outlines: &[Outline]| {
		let mut shapes = layer_shapes(camera, outlines);
		shapes.push(disc_outline(camera));
		shapes
	};
	paint(&all_but(&map.land), colors.shelf());
	paint(&all_but(&map.shelf), colors.sea());
	for (level, depth) in map.sea_depths.iter().enumerate() {
		paint(&layer_shapes(camera, depth), colors.deep_sea(level));
	}
	paint(&layer_shapes(camera, &map.water), colors.sea());
}

/// Where every town in [`TOWNS`] is on the globe, worked out once, then kept.
fn town_places() -> &'static [Vector] {
	static PLACES: OnceLock<Vec<Vector>> = OnceLock::new();
	PLACES.get_or_init(|| {
		TOWNS
			.iter()
			.map(|&[lon, lat, _]| map_place(degrees(lon).to_radians(), degrees(lat).to_radians()))
			.collect()
	})
}

/// A town of [`TOWNS`] as the camera sees it: where on screen (pixels), how many pixels a degree
/// of the ground is there, and how much its light shows (0 to 1), fading in through twilight,
/// dimmed by clouds, and out towards the globe's edge.
#[derive(Clone, Copy)]
struct SeenTown {
	x: f32,
	y: f32,
	degree: f32,
	shows: f32,
}

/// Every town as the camera sees it, in the order of [`TOWNS`]: `None` for those in daylight,
/// behind the globe, or so far outside the picture (`bounds`) that none of their light
/// reaches into it (see [`TOWN_MARGIN`]).
fn seen_towns(
	camera: Camera,
	light: &Light,
	sun: Vector,
	bounds: Bounds<Pixels>,
) -> Vec<Option<SeenTown>> {
	town_places()
		.iter()
		.map(|&place| {
			let (facing, sunny) = (camera.facing(place), dot(place, sun));
			if facing <= 0.0 || sunny >= 0.005 {
				return None;
			}
			let shows = smoothstep(0.0, TOWN_RISES, facing) * smoothstep(0.005, -0.13, sunny);
			let (x, y) = project(camera, place);
			let degree = camera.ground_scale(place) * 1f32.to_radians();
			bounds
				.dilate(px(TOWN_MARGIN * degree))
				.contains(&point(px(x), px(y)))
				.then(|| SeenTown {
					x,
					y,
					degree,
					// Drowned out by the sun's glare, like the ground.
					shows: shows * light.through_clouds(place) * (1.0 - light.glare(x, y)).powi(2),
				})
		})
		.collect()
}

/// Paint the threads of light joining the `towns` (see [`THREADS`]) into a web: thin
/// lines, brighter the brighter the way between the towns is. Threads of about the same
/// opacity are drawn together as one shape, as thousands of single ones would be slow.
fn paint_threads(
	towns: &[Option<SeenTown>],
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	// "Non-zero" fills a spot that several threads cross; the usual "even-odd" rule would leave
	// it empty.
	let filled = || {
		PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
			fill_rule: FillRule::NonZero,
		}))
	};
	let mut shades: [Option<PathBuilder>; THREAD_SHADES] = Default::default();
	for &[a, b, lit] in THREADS.as_chunks::<3>().0 {
		let (Some(a), Some(b)) = (towns[usize::from(a)], towns[usize::from(b)]) else {
			continue;
		};
		let true_width = THREAD_WIDTH * a.degree.min(b.degree);
		let width = true_width.max(THREAD_MIN_WIDTH);
		// On a small globe the threads are drawn wider than they are, so they are drawn fainter
		// to match, or they would outshine the cities.
		let thinned = true_width / width;
		let alpha = thread_opacity(f32::from(lit) / 100.0) * a.shows.min(b.shows) * thinned;
		let Some(shade) = thread_shade(alpha) else {
			continue;
		};
		let path = shades[shade].get_or_insert_with(filled);
		add_line(path, (a.x, a.y), (b.x, b.y), width);
	}
	for (shade, path) in shades.into_iter().enumerate() {
		// Building only fails for a broken shape; then there's nothing to draw.
		if let Some(path) = path.and_then(|path| path.build().ok()) {
			let alpha = (shade_opacity(shade) * exposure).min(1.0);
			window.paint_path(path, colors.lights().opacity(alpha));
		}
	}
}

/// How opaque a thread is, from how lit the way along it is (0 to 1).
fn thread_opacity(lit: f32) -> f32 {
	THREAD_ALPHA.0 + (THREAD_ALPHA.1 - THREAD_ALPHA.0) * lit * lit
}

/// Which of the [`THREAD_SHADES`] a thread of opacity `alpha` is drawn in, or `None` if it is
/// too faint to see.
fn thread_shade(alpha: f32) -> Option<usize> {
	let step = (alpha / THREAD_ALPHA.1 * THREAD_SHADES as f32).round() as usize;
	step.checked_sub(1)
		.map(|shade| shade.min(THREAD_SHADES - 1))
}

/// The opacity the threads of `shade` (see [`thread_shade`]) are drawn with.
fn shade_opacity(shade: usize) -> f32 {
	THREAD_ALPHA.1 * (shade + 1) as f32 / THREAD_SHADES as f32
}

/// Add a straight line `width` pixels wide to `path`, as a thin rectangle.
fn add_line(path: &mut PathBuilder, from: (f32, f32), to: (f32, f32), width: f32) {
	let (dx, dy) = (to.0 - from.0, to.1 - from.1);
	let long = (dx * dx + dy * dy).sqrt();
	if long < 1e-3 {
		return;
	}
	// Half the width, at right angles to the line.
	let (ox, oy) = (-dy / long * width / 2.0, dx / long * width / 2.0);
	let corner = |(x, y): (f32, f32), side: f32| point(px(x + ox * side), px(y + oy * side));
	path.move_to(corner(from, 1.0));
	path.line_to(corner(from, -1.0));
	path.line_to(corner(to, -1.0));
	path.line_to(corner(to, 1.0));
	path.close();
}

/// Paint the `towns` on the night side: a dot each, bigger and brighter the brighter the town.
///
/// The dots are paths, not quads with round corners: GPUI moves a quad's edges to whole pixels,
/// which makes dots this small blocky, uneven and jumpy as the globe turns. Dots of about the
/// same opacity are drawn together as one shape, as thousands of single ones would be slow.
fn paint_towns(
	towns: &[Option<SeenTown>],
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let mut shades: [Vec<[Point<Pixels>; DOT_POINTS]>; TOWN_SHADES] = Default::default();
	for (&[_, _, brightness], town) in TOWNS.iter().zip(towns) {
		let Some(SeenTown {
			x,
			y,
			degree,
			shows,
		}) = *town
		else {
			continue;
		};
		let brightness = f32::from(brightness) / 100.0;
		let (small, big) = TOWN_SIZE;
		let diameter = ((small + (big - small) * brightness) * degree).max(TOWN_MIN_SIZE);
		if let Some(shade) = town_shade(town_opacity(brightness) * shows) {
			shades[shade].push(dot_outline(x, y, diameter));
		}
	}
	for (shade, dots) in shades.iter().enumerate() {
		let outlines: Vec<&[Point<Pixels>]> = dots.iter().map(|dot| dot.as_slice()).collect();
		// "Non-zero" keeps a spot filled where two dots overlap.
		if let Some(path) = fill_path_by(&outlines, FillRule::NonZero) {
			let alpha = (town_shade_opacity(shade) * exposure).min(1.0);
			window.paint_path(path, colors.lights().opacity(alpha));
		}
	}
}

/// Paint a soft glow round the hearts of the big cities among the `towns` (see [`CITY_GLOW`]).
fn paint_city_glows(
	towns: &[Option<SeenTown>],
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	for (&[_, _, brightness], town) in TOWNS.iter().zip(towns) {
		let Some(SeenTown {
			x,
			y,
			degree,
			shows,
		}) = *town
		else {
			continue;
		};
		let brightness = f32::from(brightness) / 100.0;
		if brightness < CITY_GLOW {
			continue;
		}
		let alpha = (town_opacity(brightness) * shows * exposure).min(1.0);
		let glow = CITY_GLOW_SIZE * degree * brightness;
		window.paint_drop_shadows(
			circle(x, y, glow),
			Corners::all(px(glow / 2.0)),
			&[BoxShadow {
				color: colors.lights().opacity(0.2 * alpha),
				offset: point(px(0.0), px(0.0)),
				blur_radius: px(glow),
				spread_radius: px(0.0),
				inset: false,
			}],
		);
	}
}

/// Which of the [`TOWN_SHADES`] a town of opacity `alpha` (0 to 1) is drawn in, or `None` if it
/// is too faint to see.
fn town_shade(alpha: f32) -> Option<usize> {
	let step = (alpha * TOWN_SHADES as f32).round() as usize;
	step.checked_sub(1).map(|shade| shade.min(TOWN_SHADES - 1))
}

/// The opacity the towns of `shade` (see [`town_shade`]) are drawn with.
fn town_shade_opacity(shade: usize) -> f32 {
	(shade + 1) as f32 / TOWN_SHADES as f32
}

/// How opaque a town is drawn, from its brightness (0 to 1): faint towns barely show, and
/// opacity climbs steeply towards the brightest.
fn town_opacity(brightness: f32) -> f32 {
	TOWN_FAINTEST + (1.0 - TOWN_FAINTEST) * brightness * brightness
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::size;

	use crate::earth_globe::{Aim, surface};
	use crate::earth_shots::compass;

	/// A camera three Earth radii out over `longitude`, looking straight down.
	fn camera_at(longitude: f32) -> Camera {
		camera_over(surface(longitude, 0.3))
	}

	fn camera_over(place: Vector) -> Camera {
		let aim = Aim {
			at: scaled(place, 3.0),
			forward: scaled(place, -1.0),
			up: compass(place).1,
			zoom: 2.0,
		};
		Camera::new(aim, 0.0, 0.0, 800.0, 400.0)
	}

	fn picture(width: f32, height: f32) -> Bounds<Pixels> {
		Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)))
	}

	#[test]
	fn only_shapes_that_could_show_are_painted() {
		let at = |x: f32, y: f32| point(px(x), px(y));
		let picture = Bounds::from_corners(at(100.0, 100.0), at(300.0, 200.0));
		let triangle = |x: f32, y: f32| [at(x, y), at(x + 50.0, y), at(x, y + 50.0)];
		assert!(reaches_into(&triangle(150.0, 120.0), picture));
		// Poking in over the left edge, and round the whole picture with no corner inside it.
		assert!(reaches_into(&triangle(70.0, 120.0), picture));
		let round = [at(0.0, 0.0), at(900.0, 0.0), at(0.0, 900.0)];
		assert!(reaches_into(&round, picture));
		// Wholly left of it, right of it, above it and below it.
		for (x, y) in [(20.0, 120.0), (310.0, 120.0), (150.0, 20.0), (150.0, 210.0)] {
			assert!(!reaches_into(&triangle(x, y), picture), "({x}, {y})");
		}
	}

	#[test]
	fn playing_runs_the_film_and_pausing_freezes_it() {
		let mut scene = EarthScene::default();
		assert!(scene.advance(Duration::from_millis(500), Transport::Playing, 0.0));
		let played = scene;
		assert!(played.time > 0.0);
		assert!(!scene.advance(Duration::from_secs(1), Transport::Paused, 0.0));
		assert_eq!(scene, played);
	}

	#[test]
	fn a_pause_leaves_the_sky_where_it_was_until_the_next_shot() {
		let start = 1_700_000_000.0;
		let mut scene = EarthScene::after(None, 7, start);
		// Opened paused and left for ten minutes, in which the Earth turns by 2.5 degrees.
		let mut now = start + 600.0;
		scene.advance(Duration::ZERO, Transport::Paused, now);
		scene.advance(Duration::ZERO, Transport::Playing, now);
		assert_eq!(scene.clock, start);
		// Playing, the sky never moves by more than the time that went by, until the picture is
		// black between two shots: there it goes back to the real time.
		let step = Duration::from_millis(100);
		let first = showing(0.0, scene.film);
		while scene.clock != now {
			let before = scene.clock;
			now += step.as_secs_f64();
			scene.advance(step, Transport::Playing, now);
			if showing(scene.time, scene.film) == first {
				assert!((scene.clock - before - step.as_secs_f64()).abs() < 1e-3);
			}
			assert!(scene.time < 300.0, "it never caught up");
		}
		let (_, dark) = shot_at(scene.time, scene.film, scene.sky().sun);
		assert!(dark > 0.95, "{dark}");
	}

	/// Play a scene opened at `start` (seconds since 1970) for `seconds`, and list the eclipse
	/// shots it showed and how many of the film's own shots ended.
	fn play(start: f64, seconds: u32) -> (Vec<EclipseShot>, usize) {
		let mut scene = EarthScene::after(None, 7, start);
		let mut shown = Vec::new();
		let mut last = None;
		for tenth in 1..=seconds * 10 {
			let now = start + f64::from(tenth) / 10.0;
			let before = scene.film_time();
			scene.advance(Duration::from_millis(100), Transport::Playing, now);
			// The film never goes back, and only stands still for an eclipse.
			assert!(scene.film_time() >= before - 0.02);
			if scene.eclipse != last
				&& let Some((shot, _)) = scene.eclipse
			{
				shown.push(shot);
				// The change is hidden in the dark.
				assert!(scene.aim(scene.sky()).1 > 0.95);
			}
			last = scene.eclipse;
		}
		(shown, shots_ended(scene.film_time(), scene.film))
	}

	#[test]
	fn eclipse_shots_join_the_film_only_during_an_eclipse() {
		// A little over one round of the shots, from half an hour before the height of each
		// eclipse: 6 February and 2 August 2027, 12 January and 31 December 2028.
		let seconds = 2_120;
		for start in [1_801_927_800.0, 1_817_199_420.0] {
			let shown = play(start, seconds).0;
			assert_eq!(shown.len(), 2, "{shown:?}");
			assert!(shown.contains(&EclipseShot::Shadow));
			assert!(shown.contains(&EclipseShot::CoveredSun));
		}
		assert_eq!(play(1_831_261_980.0, seconds).0, [EclipseShot::CopperMoon]);
		let (shown, ended) = play(1_861_892_520.0, seconds);
		assert_eq!(shown, [EclipseShot::CopperMoon]);
		// An ordinary day: the same film with nothing added, so it gets further.
		let (shown, further) = play(1_815_000_000.0, seconds);
		assert_eq!(shown, []);
		assert!(ended >= 14 && further >= ended, "{ended}, {further}");
	}

	#[test]
	fn each_visit_opens_on_a_different_shot_than_the_last() {
		let mut last = EarthScene::after(None, 0, 0.0);
		for visit in 1..2000 {
			// Left after a while, a few shots in.
			last.time = (visit % 700) as f32;
			// The same random number again must do too, however unlikely.
			for seed in [visit, last.film] {
				let next = EarthScene::after(Some(last), seed, 0.0);
				let opening = showing(0.0, next.film);
				assert_ne!(opening, showing(0.0, last.film));
				assert_ne!(opening, showing(last.time, last.film));
			}
			last = EarthScene::after(Some(last), visit, 0.0);
		}
	}

	#[test]
	fn clouds_stay_until_every_shot_has_been_shown_once() {
		let mut scene = EarthScene::after(None, 7, 0.0);
		let first = scene.weathers()[0];
		let mut changes = Vec::new();
		let mut last = first;
		// Two times through all the shots and a little more, second by second.
		for second in 0..3700 {
			scene.time = second as f32;
			let [now, soon] = scene.weathers();
			if now != last {
				changes.push(second);
				last = now;
			}
			// What is asked for ahead is what is needed then.
			scene.time += CLOUDS_AHEAD;
			assert_eq!(scene.weathers()[0], soon);
		}
		assert_eq!(changes, [1815, 3630]);
		assert_ne!(last, first);
	}

	#[test]
	fn stopping_drifts_to_a_halt_then_stops_animating() {
		let mut scene = EarthScene::default();
		for _ in 0..40 {
			scene.advance(Duration::from_millis(100), Transport::Playing, 0.0);
		}
		let mut moving = true;
		for _ in 0..40 {
			moving = scene.advance(Duration::from_millis(100), Transport::Stopped, 0.0);
		}
		assert!(!moving);
	}

	#[test]
	fn the_ground_is_found_inside_the_globe_and_short_of_its_edge() {
		let c = camera_at(0.0);
		let place = surface(0.2, 0.1);
		let (x, y) = project(c, place);
		let found = place_seen(c, x, y, 3.0).expect("in front of the globe");
		assert!(length(plus(found, scaled(place, -1.0))) < 1e-3);
		let edge = disc_outline(c)[0];
		let (x, y) = (f32::from(edge.x), f32::from(edge.y));
		assert!(place_seen(c, x, y, 3.0).is_none(), "on the edge");
		// A few pixels in from the edge is still too near; a good way in isn't.
		let inwards = |by: f32| (x + (c.centre_x - x) * by, y + (c.centre_y - y) * by);
		let (near_x, near_y) = inwards(0.01);
		assert!(place_seen(c, near_x, near_y, 3.0).is_none());
		let (in_x, in_y) = inwards(0.2);
		assert!(place_seen(c, in_x, in_y, 3.0).is_some());
	}

	#[test]
	fn kept_sheets_are_used_again_only_for_the_same_picture() {
		let seen = Seen {
			scene: EarthScene::default(),
			bounds: picture(800.0, 400.0),
			scale: 1.0,
			colors: EarthColors::Natural,
			weather: Some(1),
		};
		assert_eq!(
			EarthSheets::default().age(seen),
			f32::INFINITY,
			"nothing kept yet"
		);
		let kept = EarthSheets {
			seen: Some(seen),
			..EarthSheets::default()
		};
		assert_eq!(kept.age(seen), 0.0);
		let mut later = seen;
		later.scene.time += 0.5;
		later.scene.speed = 1.0;
		assert_eq!(kept.age(later), 0.5);
		let next_visit = Seen {
			scene: EarthScene::after(None, 1, 0.0),
			..seen
		};
		let resized = Seen {
			bounds: picture(801.0, 400.0),
			..seen
		};
		let without_maps = Seen {
			weather: None,
			..seen
		};
		let new_clouds = Seen {
			weather: Some(2),
			..seen
		};
		for other in [next_visit, resized, without_maps, new_clouds] {
			assert_eq!(kept.age(other), f32::INFINITY);
		}
	}

	#[test]
	fn a_place_is_moved_along_until_it_is_straight_across() {
		let place = |x: f32, y: f32| point(px(x), px(y));
		let moved = straight_across(place(1.0, 1.0), place(4.0, 6.0), place(10.0, 0.0));
		assert_eq!(moved, place(1.0, 6.0));
		let slanting = straight_across(place(0.0, 0.0), place(2.0, 0.0), place(3.0, 3.0));
		assert_eq!(slanting, place(1.0, -1.0));
	}

	#[test]
	fn a_gradient_runs_from_place_to_place_in_a_shape_of_any_size() {
		// Works out what GPUI's shaders do with a gradient: how far along it a place is.
		let shown = |bounds: Bounds<Pixels>, (angle, [from, to]): (f32, [f32; 2]), place| {
			let (wide, high) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
			let (sin, cos) = (angle - 90.0).to_radians().sin_cos();
			let (x, y) = if wide > high {
				(cos, sin * high / wide)
			} else {
				(cos * wide / high, sin)
			};
			let extent = if x.abs() > y.abs() { wide } else { high };
			let place: Point<Pixels> = place;
			let (middle, long) = (bounds.center(), x.hypot(y));
			let right = f32::from(place.x - middle.x);
			let down = f32::from(place.y - middle.y);
			((right * x + down * y) / (long * extent) + 0.5 - from) / (to - from)
		};
		let (start, end) = (point(px(12.0), px(9.0)), point(px(18.0), px(1.0)));
		for (wide, high) in [(80.0, 10.0), (10.0, 80.0), (30.0, 30.0)] {
			let bounds = picture(wide, high);
			let gradient = gradient_between(bounds, start, end);
			assert!(shown(bounds, gradient, start).abs() < 1e-3);
			assert!((shown(bounds, gradient, end) - 1.0).abs() < 1e-3);
			// Straight across it, nothing changes.
			let aside = point(start.x + px(8.0), start.y + px(6.0));
			assert!(shown(bounds, gradient, aside).abs() < 1e-3);
		}
	}

	#[test]
	fn the_rim_is_blue_by_day_orange_at_sunset_and_dark_at_night() {
		assert_eq!(rim_look(-0.5).1, 0.0);
		let ((day, lit), (sunset, _)) = (rim_look(0.8), rim_look(SUNSET));
		assert!(day < 0.01 && lit == 1.0);
		assert!(sunset > 0.99);
		// The pieces go once round, in steps too small to see.
		let camera = camera_at(0.0);
		let sun = surface(1.5, 0.0);
		let angles = rim_angles(|angle| {
			let (sunset_share, lit) = rim_look(dot(limb_at(camera, angle), sun));
			[sunset_share, lit, 0.0]
		});
		assert!(angles[0] == 0.0 && (angles[angles.len() - 1] - TAU).abs() < 1e-3);
		let look = |pair: &[f32]| rim_look(dot(limb_at(camera, (pair[0] + pair[1]) / 2.0), sun));
		let looks: Vec<(f32, f32)> = angles.windows(2).map(look).collect();
		for pair in looks.windows(2) {
			let step = (pair[0].0 - pair[1].0)
				.abs()
				.max((pair[0].1 - pair[1].1).abs());
			assert!(step < 2.5 * RIM_STEP, "{step}");
		}
	}

	#[test]
	fn theme_ground_keeps_how_light_the_real_ground_is() {
		let theme = EarthColors::Theme {
			band: hsla(0.0, 0.0, 0.1, 1.0),
			accent: hsla(0.6, 0.8, 0.5, 1.0),
		};
		let forest = [0.17, 0.25, 0.08];
		assert_eq!(EarthColors::Natural.ground(forest), forest);
		let light = |real: Rgb| theme.ground(real).iter().sum::<f32>();
		assert!(light(forest) < light([0.6, 0.5, 0.35]));
		assert!(light([0.6, 0.5, 0.35]) < light([0.93, 0.95, 0.98]));
		// White light stays white; the colored part takes the theme's hue.
		assert_eq!(theme.lit([0.5; 3]), [0.5; 3]);
		let [r, _, b] = theme.lit([0.4, 0.1, 0.0]);
		assert!(b > r, "an orange sunset turns the theme's blue");
	}

	#[test]
	fn the_night_light_data_is_well_formed() {
		assert!(TOWNS.len() > 1000);
		for &[lon, lat, brightness] in TOWNS {
			assert!((-18000..=18000).contains(&lon) && (-9000..=9000).contains(&lat));
			assert!((0..=100).contains(&brightness));
		}
		assert_eq!(town_places().len(), TOWNS.len());
		let (threads, rest) = THREADS.as_chunks::<3>();
		assert!(threads.len() > 1000 && rest.is_empty());
		for &[a, b, lit] in threads {
			assert!(a != b && usize::from(a.max(b)) < TOWNS.len());
			assert!(lit <= 100);
		}
	}

	#[test]
	fn threads_only_join_neighbouring_towns() {
		let places = town_places();
		for &[a, b, _] in THREADS.as_chunks::<3>().0 {
			let apart = plus(places[usize::from(a)], scaled(places[usize::from(b)], -1.0));
			// A thread is at most 1 degree long; a little more for rounding.
			assert!(length(apart) < 1.1f32.to_radians(), "{a} to {b}");
		}
	}

	#[test]
	fn only_towns_well_outside_the_picture_are_skipped() {
		// Close in, with Europe at midnight.
		let place = surface(22f32.to_radians(), 0.8);
		let aim = Aim {
			at: scaled(place, 1.5),
			forward: scaled(place, -1.0),
			up: compass(place).1,
			zoom: 6.0,
		};
		let camera = Camera::new(aim, 0.0, 0.0, 800.0, 400.0);
		let midnight = scaled(place, -1.0);
		let light = Light::new(camera, midnight, place, 0.0, None, EarthColors::Natural);
		let bounds = picture(800.0, 400.0);
		let all = seen_towns(camera, &light, midnight, bounds.dilate(px(1e6)));
		let kept = seen_towns(camera, &light, midnight, bounds);
		let mut skipped = 0;
		for (town, kept) in all.iter().zip(&kept) {
			let Some(town) = town else {
				assert!(kept.is_none());
				continue;
			};
			let outside = (-town.x)
				.max(town.x - 800.0)
				.max(-town.y)
				.max(town.y - 400.0);
			if kept.is_none() {
				skipped += 1;
				let margin = TOWN_MARGIN * town.degree;
				assert!(outside >= margin - 0.01, "only {outside} pixels out");
			}
		}
		assert!(skipped > 0, "some towns are far outside the picture");
		assert!(kept.iter().flatten().count() > 0, "Europe is lit");
	}

	#[test]
	fn every_thread_follows_real_light() {
		// The generator only joins towns where every step between them is at least a fifth
		// lit, so no thread can be less lit than that.
		for &[a, b, lit] in THREADS.as_chunks::<3>().0 {
			assert!(lit >= 20, "{a} to {b} is only {lit}% lit");
		}
	}

	#[test]
	fn thread_shades_are_close_to_the_opacity_asked_for() {
		assert_eq!(thread_shade(0.0), None);
		assert_eq!(thread_shade(THREAD_ALPHA.1), Some(THREAD_SHADES - 1));
		assert!(
			thread_shade(thread_opacity(0.0)).is_some(),
			"faint ways show"
		);
		let half_step = THREAD_ALPHA.1 / THREAD_SHADES as f32 / 2.0;
		for lit in [0.0, 0.3, 0.7, 1.0] {
			let alpha = thread_opacity(lit);
			let shade = thread_shade(alpha).expect("bright enough to see");
			assert!((shade_opacity(shade) - alpha).abs() <= half_step + 1e-6);
		}
	}

	#[test]
	fn town_shades_are_close_to_the_opacity_asked_for() {
		assert_eq!(town_shade(0.0), None);
		assert_eq!(town_shade(1.0), Some(TOWN_SHADES - 1));
		let half_step = 0.5 / TOWN_SHADES as f32;
		for alpha in [TOWN_FAINTEST, 0.3, 0.55, 0.9, 1.0] {
			let shade = town_shade(alpha).expect("bright enough to see");
			assert!((town_shade_opacity(shade) - alpha).abs() <= half_step + 1e-6);
		}
	}

	#[test]
	fn faint_towns_are_much_fainter_than_bright_ones() {
		assert_eq!(town_opacity(1.0), 1.0);
		assert!((town_opacity(0.0) - TOWN_FAINTEST).abs() < 1e-6);
		// A town at a fifth of the brightest shows at under a fifth of the opacity, so
		// crowded regions of small lights don't hide the land.
		assert!(town_opacity(0.2) < 0.2);
		assert!(town_opacity(0.5) < town_opacity(0.8));
	}

	#[test]
	fn the_night_lights_are_where_the_big_cities_are() {
		// Paris, Tokyo, New York and Cairo shine; the middle of the Sahara and the
		// middle of the Pacific stay dark.
		let lit = |lon: f32, lat: f32| {
			TOWNS
				.iter()
				.any(|&[l, b, _]| (degrees(l) - lon).abs() < 0.5 && (degrees(b) - lat).abs() < 0.5)
		};
		for (lon, lat) in [
			(2.35, 48.86),
			(139.69, 35.69),
			(-74.0, 40.71),
			(31.24, 30.04),
		] {
			assert!(lit(lon, lat), "({lon}, {lat}) should be lit");
		}
		for (lon, lat) in [(10.0, 23.0), (-150.0, 0.0)] {
			assert!(!lit(lon, lat), "({lon}, {lat}) should be dark");
		}
	}

	#[test]
	fn the_sea_leaves_small_islands_dry() {
		let open_sea = with_islands(SHELF, false);
		let depths = [DEEP_SEA, DEEPER_SEA, ABYSS, DEEPEST_SEA].map(|d| with_islands(d, true));
		let painted = |lon: f32, lat: f32| {
			!in_layer(&open_sea, lon, lat) || depths.iter().any(|depth| in_layer(depth, lon, lat))
		};
		for (name, lon, lat) in [
			("Hawaii", -155.5, 19.6),
			("Maui", -156.3, 20.8),
			("Molokai", -157.0, 21.15),
			("Oahu", -158.0, 21.5),
			("Kauai", -159.55, 22.05),
			("Cyprus", 33.0, 35.0),
		] {
			assert!(!painted(lon, lat), "{name} is under the sea");
		}
		// The sea between them is still there.
		assert!(painted(-158.8, 21.8) && painted(-150.0, 0.0));
	}
}
