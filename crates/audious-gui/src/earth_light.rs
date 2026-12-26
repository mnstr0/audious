//! The light in the Earth visualizer: sunshine, air, clouds and night, worked out together
//! for any line of sight and drawn as one sheet over the globe.
//!
//! **Air.** A haze thickens towards the globe's edge, where we look through the air at a slant.
//! It is blue by day, turns orange where day meets night and goes out on the night side (see
//! [`Light::air`]). The thickest air, right by the edge and a little way out into space, is
//! drawn apart, as it is too fine for a sheet (see [`crate::earth`]). As the sun comes
//! up over the edge or sinks behind it, the air there fills with its light: white-hot next to
//! the sun and orange further along (see [`Light::sunrise`]).
//!
//! **Sunlight** crossing the air is knocked about by its molecules, blue light much more than
//! red, so what reaches the ground from a low sun has turned orange (see [`sunlight_table`]).
//!
//! **Clouds** ([`crate::earth_maps`]) float over the ground, are lit by the same reddened
//! sunlight, brighter on the side facing the sun, and cast shadows away from it. They turn
//! warm at sunset (see [`Light::cloud_sunlight`]), while the ground below fades through blue.
//!
//! **Exposure.** Sunlight is thousands of times brighter than a screen. As on film, the
//! brightest parts are squeezed so they whiten gently instead of cutting off (see [`film`]),
//! and the exposure adjusts to how bright the view is (see [`Light::exposure`]).
//!
//! **One sheet.** Everything between the camera and the ground does two things: it lets a
//! share of the ground through, and adds light of its own. That is exactly what one
//! see-through color does when painted over something. So a [`Veil`] says both for one line of
//! sight, and the whole globe needs just one layer of them (see [`crate::earth_sheet`]).

use std::sync::OnceLock;

use gpui::{Hsla, hsla};

use crate::canyon::smoothstep;
use crate::earth::EarthColors;
use crate::earth_eclipse::{MoonShadow, covered_by_earth, moon_at, moon_shadow};
use crate::earth_globe::{
	Camera, Vector, dot, length, limb_point, normalised, plus, scaled, stretched_unit,
};
use crate::earth_maps::{Maps, Rgb};
use crate::earth_sky::Sky;
use crate::earth_sky::{flash_place, sun_flash, sun_shows};
use crate::lava_lamp::mix;

/// The haze over the globe: how solid it gets at the very edge, and how thick the air is.
const HAZE: f32 = 0.45;
const HAZE_THICK: f32 = 0.22;
/// How much of the haze the thickest clouds stand above, seen from straight above. Towards the
/// globe's edge they sink into it, as we look through more and more air to see them.
const HAZE_UNDER_CLOUDS: f32 = 0.6;
/// How squarely we have to look down on clouds (the sine of the angle to the ground) for them to
/// show fully. Nearer the globe's edge they fade into the air, so no bright cloud stops short
/// there.
const CLOUDS_CLEAR: f32 = 0.34;
/// The sine of the sun's angle as its top edge sets (a little below the horizon, as the air
/// bends its light), and the angles between which the air goes from dark to fully lit.
pub const SUNSET: f32 = -0.01454;
const AIR_DARK: f32 = SUNSET - 0.2;
const AIR_LIT: f32 = SUNSET + 0.15;
/// The dim blue light the sky still gives the ground after sunset: its color and strength, and
/// the sun's angles (as for [`SUNSET`]) where it starts and is full. It never gets weaker towards
/// the day, so it can't show as a stripe between day and night.
const TWILIGHT: Rgb = [0.0001, 0.0003, 0.0009];
const TWILIGHT_REACH: (f32, f32) = (SUNSET - 0.24, SUNSET + 0.1);
/// The sunrise and sunset in the air at the globe's edge: how solid the light is at the ground
/// under the sun, how far along the edge it has halved (an angle, radians), and how much further
/// in over the globe makes it about a third as strong (Earth radii).
const RISE: f32 = 0.85;
const RISE_ALONG: f32 = 0.28;
const RISE_IN: f32 = 0.016;
/// How far the sun is past the edge (Earth radii) as that light starts, is strongest and has
/// gone.
const RISE_TIMES: (f32, f32, f32) = (-0.03, 0.02, 0.45);
/// The sunlight table's air: how high it reaches and how much higher makes it about a third as
/// thick (Earth radii).
const AIR_TOP: f32 = 0.055;
const AIR_THINNING: f32 = 0.0085;
/// How much red, green and blue light straight down through the air loses to scattering.
/// Blue has the shortest waves and scatters most (as one over the wavelength to the fourth
/// power).
const SCATTERED: Rgb = [0.0115, 0.031, 0.074];
/// The same for dust, which scatters all colors alike.
const DUST: f32 = 0.005;
/// How dark the night side's ground is, next to full daylight, and how much a full Moon adds.
const NIGHT: f32 = 0.0035;
const MOONLIGHT: f32 = 0.012;
/// The night's light on the clouds is a little blue, as our eyes see it.
const MOONLIT: Rgb = [0.75, 0.9, 1.2];
/// How brightly sunlit ground is lit, next to the clouds.
const GROUND: f32 = 1.12;
/// How much light the ground gets from the blue sky, next to full sunlight.
const SKY: f32 = 0.07;

/// How far past the globe's edge its shading reaches (pixels). The light's squares are a few
/// pixels wide, so with less than this some of the bright ground at the edge would peep out from
/// under the night's shading, as dots that come and go as the globe turns.
const OVERHANG: f32 = 2.5;
/// Haze, clouds and shine fade out of the sheet over this last stretch before the globe's edge
/// (Earth radii), or over `LAST_SQUARES` of the sheet's squares if that is wider. The rim's
/// smooth bands take over there: ending in the sheet, they would show the squares' corners as a
/// zigzag.
const LAST_HAZE: f32 = 0.028;
const LAST_SQUARES: f32 = 3.0;

/// How white a cloud in full sunlight is, how solid the thickest is, how dark a shadow it
/// casts, and how much its sunny side stands out.
const CLOUD_WHITE: f32 = 0.95;
const CLOUD_SOLID: f32 = 0.96;
const CLOUD_SHADOW: f32 = 0.75;
const CLOUD_ROUND: f32 = 0.6;
/// Clouds tower up, so their sides catch a low sun that only skims the ground: how much of its
/// light they get, and the sun's angles (as for [`SUNSET`]) where that starts and is full.
const CLOUD_SIDES: f32 = 0.035;
const CLOUD_SIDES_REACH: (f32, f32) = (SUNSET - 0.09, SUNSET + 0.07);
/// How high the clouds are (Earth radii), and how far from under a cloud its shadow falls at
/// most. That is further than real shadows fall, or the clouds' soft edges would cover them.
const CLOUD_HEIGHT: f32 = 0.004;
const SHADOW_REACH: f32 = 0.045;
/// How far the sun is from straight overhead (the sine of the angle) where shadows fall about
/// 0.7 of that far. The smaller it is, the sooner they come out from under their clouds.
const SHADOW_COMES_OUT: f32 = 0.25;
/// How wide a patch of cloud is averaged, next to how far apart the places looked at are: wide
/// enough that a bright cloud's edge spreads over a few squares of the sheet, or it would look
/// blocky. The same for the clouds' shadows, and how many spots long a patch is at most by the
/// globe's edge.
const CLOUD_SOFT: f32 = 2.0;
const SHADOW_SOFT: f32 = 1.2;
const MOST_SPOTS: f32 = 6.0;

/// The sun's reflection on the sea: how tight its wide shine and its bright middle are, and
/// how strong each is.
const SHINE: [(f32, f32); 2] = [(22.0, 0.13), (160.0, 0.42)];
/// The Moon's, at full Moon.
const MOONSHINE: f32 = 0.006;

/// The sun's glare in the camera's lens: a tight glow and a wide, faint one. For each, how
/// strong it is at the sun and how far away it has halved (an angle, radians).
const GLARE_GLOWS: [(f32, f32); 2] = [(0.8, 0.026), (0.16, 0.16)];
/// The glare's color, and how far from the sun it reaches (radians).
const GLARE_COLOR: Rgb = [1.0, 0.76, 0.5];
const GLARE_REACH: f32 = 1.1;
/// What the flash adds to that as the sun crosses the globe's edge (see [`sun_flash`]): a broad
/// bloom, as for [`GLARE_GLOWS`], and a streak level with the edge, as a film camera's lens draws.
/// For the streak: how strong it is, and how far away it has halved along itself and across.
const FLASH_BLOOMS: [(f32, f32); 2] = [(1.0, 0.067), (0.2, 0.285)];
const FLASH_STREAK: (f32, f32, f32) = (0.45, 0.27, 0.011);
/// How bright it all is, next to what turns a screen white.
const FLASH_POWER: f32 = 2.7;
/// How much further along the edge the sunrise in the air reaches at the height of the flash.
const FLASH_ALONG: f32 = 1.2;
/// How quickly bright light whitens on film (see [`film`]), and the brightest light that counts
/// for the exposure, so the sun's glare alone doesn't darken a picture.
const FILM_SPEED: f32 = 1.4;
const BRIGHTEST: f32 = 2.0;
/// The exposure: what the average brightness is brought towards, how far it goes to get
/// there (0 not at all, 1 all the way), and its limits.
const EXPOSURE_AIM: f32 = 0.2;
const EXPOSURE_PULL: f32 = 0.42;
const EXPOSURE_LIMITS: (f32, f32) = (0.55, 1.9);

/// The dimmest and brightest ground a veil is worked out for (see [`Light::veil`]): the
/// darkest sea and bright sand.
const DARK_GROUND: f32 = 0.012;
const BRIGHT_GROUND: f32 = 0.45;

/// The table of how much sunlight reaches the ground has this many heights of the sun in the
/// sky, from `LOWEST_SUN` (the sine of its angle) to overhead.
const SUN_ANGLES: usize = 192;
const LOWEST_SUN: f32 = -0.45;

/// What lies between the camera and what is behind, along one line of sight, as one
/// see-through color.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Veil {
	/// The light it adds (0 to 1, as a screen shows it).
	pub added: Rgb,
	/// How much it hides of what is behind (0 clear, 1 solid).
	pub hides: f32,
}

/// The same in real brightness, before film squeezes it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Raw {
	/// The share of the ground's (or the stars') light that gets through.
	through: f32,
	added: Rgb,
	/// The air over it, as a screen shows it: its color and how solid it looks (0 to 1).
	air: (Rgb, f32),
	/// How far inside the globe's edge this is: 1 well inside, 0 on the edge and outside.
	inside: f32,
}

/// A line of sight from the camera, seen from the round globe.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sight {
	/// Which way it goes (one unit long).
	direction: Vector,
	/// How far along it is nearest to the globe's middle, and how near that is.
	nearest: f32,
	clearance: f32,
}

impl Sight {
	fn new(camera: Camera, ray: Vector) -> Self {
		let direction = normalised(ray);
		let from = camera.round_at;
		let nearest = -dot(from, direction);
		Sight {
			direction,
			nearest,
			clearance: (dot(from, from) - nearest * nearest).max(0.0).sqrt(),
		}
	}

	/// How far along it hits the ground. (Only for one that does.)
	fn hits(self) -> f32 {
		self.nearest - (1.0 - self.clearance * self.clearance).max(0.0).sqrt()
	}
}

/// Everything about the light in one frame.
pub struct Light<'a> {
	camera: Camera,
	/// Where the sun and Moon are, as the round globe sees them.
	sun: Vector,
	moon: Vector,
	/// Where the sun really is, and how strong its glare is (0 to 1).
	true_sun: Vector,
	glare: f32,
	/// How strong the flash of the sun crossing the globe's edge is (0 to 1), where its middle
	/// is seen (see [`flash_place`]), and which way is up from the edge there (directions from
	/// the camera).
	flash: (f32, Vector, Vector),
	/// Where on the globe's edge the sun rises or sets, and how strongly (0 to 1).
	rise: (Vector, f32),
	/// How full the Moon is (0 to 1), less in a lunar eclipse.
	full_moon: f32,
	/// The Moon's shadow on the Earth, in a solar eclipse.
	moon_shadow: Option<MoonShadow>,
	/// The ground's and clouds' maps, once they are ready.
	maps: Option<&'a Maps>,
	/// How far round the clouds have drifted (the sine and cosine of the angle).
	drift: (f32, f32),
	sunlight: &'static [Rgb],
	exposure: f32,
	/// How far apart the places are that it is looked at (pixels, see [`Light::look_every`]).
	apart: f32,
	/// The colors to draw in.
	colors: EarthColors,
}

impl<'a> Light<'a> {
	/// The light for `camera`, with the sun and Moon in directions `sun` and `moon`, and the
	/// clouds drifted eastwards by `drift` (radians), drawn in `colors`.
	pub fn new(
		camera: Camera,
		sun: Vector,
		moon: Vector,
		drift: f32,
		maps: Option<&'a Maps>,
		colors: EarthColors,
	) -> Self {
		let round_sun = stretched_unit(sun);
		let (start, peak, end) = RISE_TIMES;
		let past = camera.clearance(sun) - 1.0;
		let rise = if dot(sun, camera.forward) > 0.0 {
			smoothstep(start, peak, past) * smoothstep(end, peak, past)
		} else {
			0.0
		};
		let edge = limb_point(camera, round_sun);
		let middle = flash_place(camera, sun);
		let up = normalised(plus(edge, scaled(middle, -dot(edge, middle))));
		Light {
			camera,
			sun: round_sun,
			moon: stretched_unit(moon),
			true_sun: sun,
			glare: sun_shows(camera, sun),
			flash: (sun_flash(camera, sun), middle, up),
			rise: (normalised(edge), rise),
			full_moon: (1.0 - dot(sun, moon)) / 2.0,
			moon_shadow: None,
			maps,
			drift: drift.sin_cos(),
			sunlight: sunlight_table(),
			exposure: 1.0,
			apart: 1.0,
			colors,
		}
	}

	/// Set the exposure for a picture reaching from `(left, top)` to `(right, bottom)`: a dark
	/// view is lifted, a bright one held back, as a camera does.
	///
	/// It is worked out from a coarse grid of looks across the picture, so it changes as
	/// smoothly as the view does.
	pub fn expose(&mut self, left: f32, top: f32, right: f32, bottom: f32) {
		const ACROSS: usize = 12;
		let at =
			|from: f32, to: f32, k: usize| from + (to - from) * (k as f32 + 0.5) / ACROSS as f32;
		let mut sum = 0.0;
		for row in 0..ACROSS {
			for column in 0..ACROSS {
				let raw = self.look(at(left, right, column), at(top, bottom, row));
				let seen = raw.added.map(|added| added + 0.15 * raw.through);
				sum += brightness(seen).min(BRIGHTEST);
			}
		}
		let average = sum / (ACROSS * ACROSS) as f32;
		self.exposure = (EXPOSURE_AIM / average.max(1e-3))
			.powf(EXPOSURE_PULL)
			.clamp(EXPOSURE_LIMITS.0, EXPOSURE_LIMITS.1);
	}

	/// How far past the globe's edge the sheet's shading may show, corners of its squares
	/// included (pixels).
	pub fn overhang(&self) -> f32 {
		OVERHANG.max(self.apart) + 1.5 * self.apart
	}

	/// Let the eclipse in `sky`, if there is one, take its light away.
	pub fn eclipse(&mut self, sky: Sky) {
		self.moon_shadow = moon_shadow(sky);
		self.full_moon *= 1.0 - covered_by_earth(sky, moon_at(sky));
	}

	/// How much of the sun the Moon leaves uncovered at `place` (1 except in an eclipse).
	fn uncovered(&self, place: Vector) -> f32 {
		self.moon_shadow
			.map_or(1.0, |shadow| 1.0 - shadow.covered(place))
	}

	/// Get ready to be looked at every `apart` pixels. Clouds are then averaged over that
	/// distance, so none slip through in between.
	pub fn look_every(&mut self, apart: f32) {
		self.apart = apart;
	}

	/// The camera it is for.
	pub fn camera(&self) -> Camera {
		self.camera
	}

	/// Where the sun is, as the round globe sees it.
	pub fn sun(&self) -> Vector {
		self.sun
	}

	/// The exposure (see [`Light::expose`]): 1 as it comes, more is brighter.
	pub fn exposure(&self) -> f32 {
		self.exposure
	}

	/// What to paint over whatever is at `(x, y)` on screen.
	///
	/// Film squeezes bright light, so the same ground shows less through a bright haze than a
	/// dark one. The veil is made to come out exactly right for the darkest and for bright
	/// ground, and everything between follows.
	pub fn veil(&self, x: f32, y: f32) -> Veil {
		let raw = self.look(x, y);
		let glare = self.glare(x, y);
		let shown = |ground: f32| {
			raw.added
				.map(|added| film((ground * raw.through + added) * self.exposure))
		};
		let (dark, bright) = (shown(DARK_GROUND), shown(BRIGHT_GROUND));
		let (dark_plain, bright_plain) = (film(DARK_GROUND), film(BRIGHT_GROUND));
		let contrast = |k: usize| (bright[k] - dark[k]) / (bright_plain - dark_plain);
		let through = if raw.through >= 1.0 && raw.added == [0.0; 3] {
			1.0
		} else {
			(0.35 * contrast(0) + 0.45 * contrast(1) + 0.2 * contrast(2)).clamp(0.0, 1.0)
		};
		let lit = self.colors.lit(
			dark.map(|dark| (dark - through * dark_plain).clamp(0.0, 1.0 - through) * raw.inside),
		);
		let glare = self
			.colors
			.lit(GLARE_COLOR.map(|color| glare * color.powf(1.0 - glare)));
		// The air lies over the ground, and the glare over everything, in the lens itself.
		let (air, solid) = raw.air;
		let added: Rgb = std::array::from_fn(|k| {
			let hazy = lit[k] * (1.0 - solid) + air[k] * solid;
			hazy + glare[k] * (1.0 - hazy)
		});
		// Nothing can add more light than it hides.
		let most = added[0].max(added[1]).max(added[2]);
		Veil {
			added,
			hides: (1.0 - through * (1.0 - solid)).max(most),
		}
	}

	/// How strong the sun's glare is at `(x, y)` on screen (0 to 1), its flash by the globe's
	/// edge included.
	pub fn glare(&self, x: f32, y: f32) -> f32 {
		let (flash, middle, up) = self.flash;
		if self.glare <= 0.0 && flash <= 0.0 {
			return 0.0;
		}
		// The angle from the sun, or near enough: the straight distance between directions.
		let ray = normalised(self.camera.true_ray(x, y));
		let away = plus(ray, scaled(self.true_sun, -1.0));
		let angle = length(away);
		let sum: f32 = GLARE_GLOWS
			.iter()
			.map(|(strength, half)| strength / (1.0 + (angle / half).powi(2)))
			.sum();
		let glare = self.glare * sum.min(1.0) * smoothstep(GLARE_REACH, 0.0, angle);
		if flash <= 0.0 {
			return glare;
		}
		let away = plus(ray, scaled(middle, -1.0));
		let angle = length(away);
		let bloom: f32 = FLASH_BLOOMS
			.iter()
			.map(|(strength, half)| strength / (1.0 + (angle / half).powi(2)))
			.sum();
		let across = dot(away, up);
		let along = (angle * angle - across * across).max(0.0).sqrt();
		let (strength, half_along, half_across) = FLASH_STREAK;
		let streak =
			strength / (1.0 + (along / half_along).powi(2) + (across / half_across).powi(2));
		// The streak goes as the flash squared, so it is gone before the round glow is.
		let streak = streak * flash;
		// Like film, it nears full white ever more slowly, so the white has no hard edge. As the
		// flash goes, the white shrinks towards the sun instead of turning grey.
		let light = FLASH_POWER * flash * (bloom + streak);
		let bright = (1.0 - (-light).exp()) * smoothstep(1.3 * GLARE_REACH, 0.0, angle);
		// Two lights together, never more than white.
		1.0 - (1.0 - glare) * (1.0 - bright)
	}

	/// How much of a small light on the ground at `p` (a town) gets through the clouds.
	pub fn through_clouds(&self, p: Vector) -> f32 {
		1.0 - 0.85 * self.cloud(p, 0.0)
	}

	/// How thick the clouds are over `p`, after their drift, on average over a patch `across` wide
	/// (an angle, radians).
	fn cloud(&self, p: Vector, across: f32) -> f32 {
		let Some(maps) = self.maps else {
			return 0.0;
		};
		let (sin, cos) = self.drift;
		let still = (p.0 * cos - p.2 * sin, p.1, p.2 * cos + p.0 * sin);
		maps.clouds(still, across)
	}

	/// The same for the clouds seen at `p` along `direction`, on average over what lies between
	/// there and the next place looked at. Towards the globe's edge the ground is seen at a slant,
	/// so that patch is long and thin: it is looked at in several spots in a row.
	fn cloud_seen(&self, p: Vector, direction: Vector, slant: f32) -> f32 {
		let across = CLOUD_SOFT * self.apart / self.camera.ground_scale(p);
		let long = (1.0 / slant).clamp(1.0, MOST_SPOTS);
		// Along the ground, away from the camera.
		let away = normalised(plus(direction, scaled(p, -dot(p, direction))));
		// One spot in the middle and more on either side. The outermost count only as far as the
		// patch reaches over them: were they to join all at once, that would show as a line
		// across the clouds.
		let (mut sum, mut side) = (self.cloud(p, across), 1.0);
		loop {
			let share = ((long + 1.0) / 2.0 - side).min(1.0);
			if share <= 0.0 {
				return sum / long;
			}
			for along in [-side * across, side * across] {
				sum += share * self.cloud(normalised(plus(p, scaled(away, along))), across);
			}
			side += 1.0;
		}
	}

	/// The light along the line of sight at `(x, y)` on screen.
	fn look(&self, x: f32, y: f32) -> Raw {
		let sight = Sight::new(self.camera, self.camera.ray(x, y));
		let Sight {
			direction,
			nearest,
			clearance,
		} = sight;
		// The globe's own edge is smoothed over a pixel, so its shading reaches a little past it.
		// Otherwise its bright ground would show there as a dotted line on the night side.
		let pixel = length(self.camera.round_at) / self.camera.focal;
		let overhang = OVERHANG.max(self.apart);
		if nearest <= 0.0 || clearance >= 1.0 + overhang * pixel {
			return Raw {
				through: 1.0,
				added: [0.0; 3],
				air: ([0.0; 3], 0.0),
				inside: 0.0,
			};
		}
		// Where the line of sight comes nearest to the globe's middle: on its visible edge, right
		// over the edge, or level with it.
		let closest = plus(self.camera.round_at, scaled(direction, nearest));
		let (color, solid) = self.air(
			clearance,
			dot(closest, self.sun),
			self.sunrise(normalised(closest)),
		);
		let last = LAST_HAZE.max(LAST_SQUARES * self.apart * pixel);
		let inside = smoothstep(1.0, 1.0 - last, clearance);
		let place = normalised(plus(self.camera.round_at, scaled(direction, sight.hits())));
		// In an eclipse, the air has less light to scatter too.
		let air = (color, solid * inside * self.uncovered(place));
		self.ground(place, direction, air, inside)
	}

	/// How much the air over `place` on the globe's edge is filled with the light of a rising or
	/// setting sun (0 to 1): most right under the sun, less further along the edge.
	pub fn sunrise(&self, place: Vector) -> f32 {
		let (under_sun, strength) = self.rise;
		if strength <= 0.0 {
			return 0.0;
		}
		let away = length(plus(place, scaled(under_sun, -1.0)));
		let along = RISE_ALONG * (1.0 + FLASH_ALONG * self.flash.0);
		strength / (1.0 + (away / along).powi(2))
	}

	/// The haze over the globe, as a screen shows it: its color and how solid it looks. `clearance` is how close the line of sight comes to the globe's middle (1
	/// at its edge), `facing` how much the sun faces the air there (as for [`SUNSET`]), and
	/// `sunrise` how much a rising sun fills it (see [`Light::sunrise`]).
	fn air(&self, clearance: f32, facing: f32, sunrise: f32) -> (Rgb, f32) {
		let lit = ((facing - AIR_DARK) / (AIR_LIT - AIR_DARK)).clamp(0.0, 1.0);
		// The more slantwise we look down, the more air there is in the way. Squaring it keeps the
		// middle of the globe clear.
		let slant = 1.0 / (1.0 - clearance * clearance).max(1e-4).sqrt();
		let solid = HAZE * (1.0 - (-HAZE_THICK * (slant - 1.0).powi(2)).exp());
		let pale = 0.25 + 0.1 * smoothstep(0.95, 1.0, clearance);
		let (day, sunset) = (self.colors.air().to_rgb(), self.colors.sunset().to_rgb());
		let color = |day: f32, sunset: f32| {
			let day = day + (1.0 - day) * pale;
			sunset + (day - sunset) * lit
		};
		let color = [
			color(day.r, sunset.r),
			color(day.g, sunset.g),
			color(day.b, sunset.b),
		];
		let solid = solid * lit;
		if sunrise <= 0.0 {
			return (color, solid);
		}
		// The sunrise's light lies over that, thinning out inwards, and is whitest
		// where it is strongest.
		let thinned = ((clearance - 1.0).min(0.0) / RISE_IN).exp();
		let strong = sunrise * thinned;
		let rise = RISE * strong;
		let hot = sunrise_color(self.colors, strong).to_rgb();
		let together = 1.0 - (1.0 - solid) * (1.0 - rise);
		let mixed =
			|air: f32, hot: f32| (air * solid * (1.0 - rise) + hot * rise) / together.max(1e-6);
		let color = [
			mixed(color[0], hot.r),
			mixed(color[1], hot.g),
			mixed(color[2], hot.b),
		];
		(color, together)
	}

	/// The light from the ground at `place` and the clouds over it, seen along `direction`,
	/// before the air covers it.
	/// `air` is the haze over it, which the clouds partly stand above, and `inside` fades out all
	/// that is added to the ground by the globe's edge (1 well inside it, 0 on it).
	fn ground(&self, place: Vector, direction: Vector, air: (Rgb, f32), inside: f32) -> Raw {
		let up = dot(place, self.sun);
		let uncovered = self.uncovered(place);
		let sun = self.sunlight(up).map(|light| light * uncovered);
		let facing = up.max(0.0);
		// Light from the sky, which lasts a little after sunset.
		let sky = SKY * smoothstep(-0.12, 0.25, up) * uncovered;
		let moon = self.full_moon * dot(place, self.moon).max(0.0);
		let night = NIGHT + MOONLIGHT * moon;
		// The clouds are a little above the ground, so a slanting look meets them earlier.
		let steep = -dot(place, direction);
		let slant = steep.max(0.15);
		let above = plus(place, scaled(direction, -CLOUD_HEIGHT / slant));
		let cloud = self.cloud_seen(above, direction, steep.max(1e-3));
		// A little way towards the sun: what is there shades this place.
		let across = plus(self.sun, scaled(place, -up));
		let towards = plus(place, scaled(across, shadow_reach(length(across))));
		// Shadows are soft, so one look at a wider patch will do.
		let shading = if up > -0.1 {
			let across = SHADOW_SOFT * self.apart / self.camera.ground_scale(towards);
			self.cloud(towards, across / steep.max(0.25))
		} else {
			0.0
		};

		// Low sun lights slanted ground a little more than a flat floor would get.
		let facing = low_sun_boost(facing);
		let lit = brightness(sun) * facing;
		let shadow = 1.0 - CLOUD_SHADOW * shading;
		let solid = CLOUD_SOLID * cloud * smoothstep(0.0, CLOUDS_CLEAR, steep) * inside;
		let round = (1.0 + CLOUD_ROUND * (cloud - shading)).clamp(0.5, 1.5);
		let cloud_sun = self.cloud_sunlight(up).map(|light| light * uncovered);
		let cloud_light =
			|k: usize| CLOUD_WHITE * (cloud_sun[k] * round + sky) + night * MOONLIT[k];
		let sea = self.maps.map_or(1.0, |maps| maps.sea(place));
		let shine = if sea > 0.0 {
			self.shine(place, direction, sea * shadow * uncovered)
		} else {
			[0.0; 3]
		};
		let (from, to) = TWILIGHT_REACH;
		let dusk = smoothstep(from, to, up);
		let glow = TWILIGHT.map(|color| dusk * color);
		let (color, haze) = air;
		Raw {
			through: ((GROUND * lit * shadow + sky + night) * (1.0 - solid)).min(1.0),
			added: std::array::from_fn(|k| {
				cloud_light(k) * solid + (shine[k] + glow[k]) * (1.0 - solid) * inside
			}),
			air: (
				color,
				haze * (1.0 - HAZE_UNDER_CLOUDS * solid * smoothstep(0.1, 0.55, steep)),
			),
			inside,
		}
	}

	/// The sun's and Moon's reflection on the sea at `place`, seen along `direction`, where
	/// `strength` (0 to 1) of it can shine. Waves tilt the water every way a little, so it is
	/// a soft patch rather than a mirror image.
	fn shine(&self, place: Vector, direction: Vector, strength: f32) -> Rgb {
		// How nearly the water has to lie flat to reflect a light in direction `to` at the
		// camera (1 exactly flat).
		let flat = |to: Vector| dot(normalised(plus(to, scaled(direction, -1.0))), place).max(0.0);
		let up = dot(place, self.sun);
		let mut shine = [0.0; 3];
		if up > 0.0 {
			let flatness = flat(self.sun);
			let sun: f32 = SHINE
				.iter()
				.map(|(tight, bright)| bright * tight_shine(flatness, *tight))
				.sum();
			let sunlight = self.sunlight(up);
			shine = sunlight.map(|light| light * sun * strength * smoothstep(0.0, 0.12, up));
		}
		let moon_up = dot(place, self.moon);
		if moon_up > 0.0 && up < 0.0 {
			let moon = MOONSHINE * self.full_moon * tight_shine(flat(self.moon), 130.0) * strength;
			shine = shine.map(|light| light + moon * smoothstep(0.0, -0.15, up));
		}
		shine
	}

	/// How much sunlight falls on the clouds where the sun is `up` in the sky (as for
	/// [`Light::sunlight`]): white by day, then cream, orange and a dull red as it sets.
	fn cloud_sunlight(&self, up: f32) -> Rgb {
		let facing = low_sun_boost(up.max(0.0));
		let (from, to) = CLOUD_SIDES_REACH;
		let sides = CLOUD_SIDES * smoothstep(from, to, up);
		let caught = facing + sides * (1.0 - facing);
		self.sunlight(up).map(|light| light * caught)
	}

	/// How much sunlight gets down to the ground where the sun is `up` in the sky (the sine of
	/// its angle above the horizon).
	fn sunlight(&self, up: f32) -> Rgb {
		let place =
			((up - LOWEST_SUN) / (1.0 - LOWEST_SUN)).clamp(0.0, 1.0) * (SUN_ANGLES - 1) as f32;
		let left = (place as usize).min(SUN_ANGLES - 2);
		let (a, b) = (self.sunlight[left], self.sunlight[left + 1]);
		std::array::from_fn(|k| a[k] + (b[k] - a[k]) * (place - left as f32))
	}
}

/// How far a cloud's shadow falls (Earth radii), next to `off`: how far the sun is from straight
/// overhead (the sine of the angle). Under a sun right overhead the shadow is hidden by its cloud,
/// but it soon comes out as the sun gets lower.
fn shadow_reach(off: f32) -> f32 {
	SHADOW_REACH / off.hypot(SHADOW_COMES_OUT)
}

/// How much light a slope gets where a flat floor would get `facing` (0 to 1): a little more
/// when the sun is low.
fn low_sun_boost(facing: f32) -> f32 {
	facing * (1.35 - 0.35 * facing)
}

/// The color of a sunrise's light where it is `strong` (0 to 1): the sunset's orange, turning
/// almost white where it is strongest.
pub fn sunrise_color(colors: EarthColors, strong: f32) -> Hsla {
	let white = mix(colors.sun_glow(), hsla(0.0, 0.0, 1.0, 1.0), 0.8);
	mix(colors.sunset(), white, smoothstep(0.2, 0.95, strong))
}

/// How much sunlight gets to the ground for each height of the sun in the sky (see
/// [`Light::sunlight`]), worked out once.
fn sunlight_table() -> &'static [Rgb] {
	static TABLE: OnceLock<Vec<Rgb>> = OnceLock::new();
	TABLE.get_or_init(|| {
		(0..SUN_ANGLES)
			.map(|k| {
				let up = LOWEST_SUN + (1.0 - LOWEST_SUN) * k as f32 / (SUN_ANGLES - 1) as f32;
				let air = air_towards_sun(up);
				SCATTERED.map(|scattered| (-air * (scattered + DUST)).exp())
			})
			.collect()
	})
}

/// How much air sunlight crosses to reach the ground, next to coming straight down, where the
/// sun is `up` in the sky (the sine of its angle above the horizon). Where the Earth is in the
/// way, far too much for any light to get through.
fn air_towards_sun(up: f32) -> f32 {
	const PARTS: usize = 200;
	let top = 1.0 + AIR_TOP;
	let way = -up + (up * up + top * top - 1.0).max(0.0).sqrt();
	let part = way / PARTS as f32;
	(0..PARTS)
		.map(|k| {
			let far = (k as f32 + 0.5) * part;
			let middle = (1.0 + far * far + 2.0 * far * up).sqrt();
			// Below the ground counts as ever thicker air, so the Earth's shadow has a soft
			// edge.
			(-(middle - 1.0) / AIR_THINNING).min(6.0).exp() * part / AIR_THINNING
		})
		.sum()
}

/// How much of a reflection shows where the water lies `flatness` (0 to 1) as it should for a
/// mirror: the larger `tight` is, the closer to 1 it has to be. (The same as raising it to that
/// power, but quick to work out.)
fn tight_shine(flatness: f32, tight: f32) -> f32 {
	let off = tight * (1.0 - flatness);
	if off > 9.0 { 0.0 } else { (-off).exp() }
}

/// How bright a color looks: mostly its green.
fn brightness(color: Rgb) -> f32 {
	0.25 * color[0] + 0.55 * color[1] + 0.2 * color[2]
}

/// Real brightness `light` as film shows it, 0 to 1 on a screen: dim light almost as it is,
/// bright light squeezed more and more as it nears white. (Looked up in a table, as it is needed
/// many times for every spot of the picture.)
fn film(light: f32) -> f32 {
	const SHADES: usize = 2048;
	const MOST: f32 = 4.0;
	static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
	let table = TABLE.get_or_init(|| {
		(0..=SHADES)
			.map(|k| {
				let light = MOST * (k as f32 / SHADES as f32).powi(2);
				// The last step is a screen's own brightness curve.
				(1.0 - (-FILM_SPEED * light).exp()).powf(1.0 / 2.2)
			})
			.collect()
	});
	let at = (light.clamp(0.0, MOST) / MOST).sqrt() * SHADES as f32;
	let low = (at as usize).min(SHADES - 1);
	table[low] + (table[low + 1] - table[low]) * (at - low as f32)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::earth_globe::{Aim, project, surface};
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

	/// The light on a globe with no clouds or land, sunlit from straight above `sun`.
	fn light(camera: Camera, sun: Vector) -> Light<'static> {
		let mut light = Light::new(
			camera,
			sun,
			scaled(sun, -1.0),
			0.0,
			None,
			EarthColors::Natural,
		);
		light.expose(0.0, 0.0, 800.0, 400.0);
		light
	}

	#[test]
	fn film_never_gets_darker_with_more_light_nor_past_white() {
		let mut last = film(0.0);
		assert!(last.abs() < 1e-6);
		for step in 1..200 {
			let shown = film(step as f32 / 20.0);
			assert!(shown >= last && shown <= 1.0, "{shown} after {last}");
			last = shown;
		}
	}

	#[test]
	fn low_sunlight_turns_orange_and_then_goes_out() {
		let c = camera_at(0.0);
		let light = light(c, c.round_at);
		// How much more red than blue is left of it, the lower the sun the more.
		let redness = |up: f32| {
			let [r, g, b] = light.sunlight(up);
			assert!(r >= g && g >= b);
			r / b
		};
		assert!(redness(1.0) < 1.2, "nearly white at noon");
		assert!(redness(0.02) > 2.0, "orange when low");
		assert!(redness(-0.01) > redness(0.02), "reddest at sunset");
		assert!(brightness(light.sunlight(-0.3)) < 1e-3, "dark at night");
	}

	#[test]
	fn no_warm_stripe_shows_on_the_sea_between_night_and_day() {
		let c = camera_at(0.0);
		// Straight down on the sea, as the sun climbs from deep night to day.
		let sea = |up: f32| {
			let place = scaled(c.forward, -1.0);
			let sun = plus(scaled(place, up), scaled(c.up, (1.0 - up * up).sqrt()));
			let mut light = light(c, sun);
			light.sun = sun;
			// A new Moon: moonlight would fade as the Moon sets, which is not what this is about.
			light.full_moon = 0.0;
			light.ground(place, c.forward, ([0.0; 3], 0.0), 1.0)
		};
		let mut last = 0.0;
		for step in -40..=20 {
			let up = step as f32 / 100.0;
			let raw = sea(up);
			let seen = brightness(raw.added) + DARK_GROUND * raw.through;
			assert!(seen >= last - 1e-6, "{seen} after {last} at {up}");
			last = seen;
			if up < SUNSET {
				assert!(raw.added[2] >= raw.added[0], "{:?} at {up}", raw.added);
			}
		}
		let [red, _, blue] = sea(SUNSET).added;
		assert!(blue > 2.0 * red, "blue at sunset");
	}

	#[test]
	fn clouds_turn_warm_at_sunset_and_go_out_at_night() {
		let c = camera_at(0.0);
		let light = light(c, c.round_at);
		let redness = |up: f32| {
			let [red, _, blue] = light.cloud_sunlight(up);
			red / blue
		};
		assert!(redness(0.8) < 1.2, "white by day");
		assert!(redness(0.02) > 1.5 && redness(SUNSET) > redness(0.1));
		// They still catch the sun as the ground loses it.
		assert!(brightness(light.cloud_sunlight(SUNSET)) > 0.002);
		assert!(brightness(light.cloud_sunlight(-0.3)) < 1e-3);
	}

	#[test]
	fn the_air_glows_blue_by_day_and_space_stays_clear() {
		let c = camera_at(0.0);
		let light = light(c, surface(0.3, 0.3));
		// Off to the side of the globe there is nothing to hide the stars.
		assert_eq!(light.veil(5.0, 5.0), Veil::default());
		// By the globe's sunlit edge the air is thickest, and blue.
		let (x, y) = project(c, surface(1.1, 0.3));
		let Veil { added, hides } = light.veil(x, y);
		assert!(added[2] > added[0], "{added:?}");
		assert!(hides > 0.0);
		// The air alone, without the sun's reflection on the sea: thicker towards the edge.
		let solid = |clearance: f32, facing: f32| light.air(clearance, facing, 0.0).1;
		assert!(solid(0.99, 0.8) > solid(0.8, 0.8));
		assert!(solid(0.8, 0.8) > solid(0.2, 0.8));
	}

	#[test]
	fn the_air_turns_orange_at_sunset_and_goes_out_at_night() {
		let light = light(camera_at(0.0), surface(0.3, 0.3));
		for clearance in [0.95, 0.98] {
			let (day, _) = light.air(clearance, 0.8, 0.0);
			assert!(day[2] > day[0], "blue by day: {day:?}");
			let (dusk, solid) = light.air(clearance, SUNSET - 0.1, 0.0);
			assert!(dusk[0] > dusk[2] && solid > 0.0, "orange: {dusk:?}");
			assert_eq!(light.air(clearance, -0.5, 0.0).1, 0.0);
		}
	}

	#[test]
	fn the_haze_leaves_the_sheet_gently_before_the_globes_edge() {
		let c = camera_at(0.0);
		let light = light(c, c.up);
		// Up from the middle of the picture to where the line of sight comes this close.
		let haze = |clearance: f32| {
			let (mut near, mut far) = (0.0, c.focal);
			for _ in 0..40 {
				let middle = (near + far) / 2.0;
				if c.clearance(c.ray(c.centre_x, c.centre_y - middle)) < clearance {
					near = middle;
				} else {
					far = middle;
				}
			}
			light.look(c.centre_x, c.centre_y - near).air.1
		};
		assert!(haze(0.96) > 0.05);
		assert!(haze(0.9999) < 0.01);
	}

	#[test]
	fn a_sunrise_is_whitest_under_the_sun_and_over_once_it_is_high() {
		let c = camera_at(0.0);
		// The sun `past` the globe's edge, straight above the globe's middle on screen.
		let sun_past = |past: f32| {
			let mut low = 0.0;
			let mut high = 1.5;
			let sun = |tilt: f32| {
				normalised(plus(
					scaled(c.forward, tilt.cos()),
					scaled(c.up, tilt.sin()),
				))
			};
			for _ in 0..40 {
				let middle = (low + high) / 2.0;
				if c.clearance(sun(middle)) - 1.0 < past {
					low = middle;
				} else {
					high = middle;
				}
			}
			sun(low)
		};
		let rising = light(c, sun_past(0.02));
		let (under, strength) = rising.rise;
		assert!(strength > 0.9, "{strength}");
		assert!(
			rising.sunrise(under) > rising.sunrise(normalised(plus(under, scaled(c.right, 0.3))))
		);
		// White-hot under the sun, and orange further off.
		let (hot, solid) = rising.air(1.0, SUNSET, 1.0);
		let (orange, less) = rising.air(1.0, SUNSET, 0.2);
		assert!(hot[2] > orange[2] + 0.2, "{hot:?} {orange:?}");
		assert!(solid > less);
		// Nothing of it with the sun well behind the globe or high over the edge.
		for past in [-0.1, 0.5] {
			assert_eq!(light(c, sun_past(past)).rise.1, 0.0, "{past}");
		}
	}

	#[test]
	fn clouds_by_the_edge_change_gently_from_place_to_place() {
		let maps = Maps::new(0);
		let c = camera_at(0.0);
		let sun = c.forward;
		let mut light = Light::new(
			c,
			scaled(sun, -1.0),
			sun,
			0.0,
			Some(&maps),
			EarthColors::Natural,
		);
		let apart = 2.5;
		light.look_every(apart);
		// Along lines of sight just inside the globe's edge, all the way round.
		let edge = c.focal / length(c.round_at);
		let clouds = |angle: f32, averaged: bool| {
			let reach = 0.985 * edge;
			let (x, y) = (
				c.centre_x + reach * angle.cos(),
				c.centre_y + reach * angle.sin(),
			);
			let sight = Sight::new(c, c.ray(x, y));
			let place = normalised(plus(c.round_at, scaled(sight.direction, sight.hits())));
			let steep = -dot(place, sight.direction);
			if averaged {
				light.cloud_seen(place, sight.direction, steep.max(1e-3))
			} else {
				light.cloud(place, 0.0)
			}
		};
		// How much the clouds change in all from one place looked at to the next.
		let steps = (std::f32::consts::TAU * edge / apart) as usize;
		let angle = |k: usize| k as f32 / steps as f32 * std::f32::consts::TAU;
		let change = |averaged: bool| -> f32 {
			(0..steps)
				.map(|k| (clouds(angle(k + 1), averaged) - clouds(angle(k), averaged)).abs())
				.sum()
		};
		let (averaged, spotted) = (change(true), change(false));
		assert!(averaged < 0.7 * spotted, "{averaged} against {spotted}");
	}

	#[test]
	fn shadows_soon_come_out_from_under_their_clouds() {
		let falls = |off: f32| off * shadow_reach(off);
		assert_eq!(falls(0.0), 0.0, "the sun is right overhead");
		// Already with the sun 20 degrees from overhead.
		assert!(falls(0.34) > 0.75 * SHADOW_REACH, "{}", falls(0.34));
		for k in 0..100 {
			let (near, far) = (falls(k as f32 / 100.0), falls((k + 1) as f32 / 100.0));
			assert!(near < far && far <= SHADOW_REACH, "{near} then {far}");
		}
	}

	#[test]
	fn no_line_shows_across_clouds_where_they_are_averaged_further() {
		let maps = Maps::new(0);
		let c = camera_at(0.0);
		let mut light = Light::new(
			c,
			scaled(c.forward, -1.0),
			c.forward,
			0.0,
			Some(&maps),
			EarthColors::Natural,
		);
		light.look_every(4.0);
		// Many places, each looked at from straight above to very nearly level with the ground.
		for k in 0..50 {
			let place = surface(k as f32 * 0.02 - 0.5, 0.3);
			let sideways = compass(place).0;
			let cloud = |step: i32| light.cloud_seen(place, sideways, 1.0 - step as f32 / 1000.0);
			for step in 0..900 {
				let jump = (cloud(step + 1) - cloud(step)).abs();
				assert!(jump < 0.01, "{jump} at place {k}, step {step}");
			}
		}
	}

	#[test]
	fn a_veil_never_adds_more_than_it_hides() {
		for sun in [surface(0.0, 0.3), surface(1.6, 0.0), surface(3.0, -0.3)] {
			let light = light(camera_at(0.0), sun);
			for x in (0..800).step_by(20) {
				for y in (0..400).step_by(20) {
					let Veil { added, hides } = light.veil(x as f32, y as f32);
					assert!((0.0..=1.0).contains(&hides));
					assert!(added.iter().all(|a| (0.0..=hides).contains(a)));
				}
			}
		}
	}

	#[test]
	fn the_night_is_dark_and_gets_a_longer_exposure() {
		let c = camera_at(0.0);
		let (day, night) = (light(c, surface(0.5, 0.3)), light(c, surface(3.1, -0.3)));
		assert!(night.exposure() > day.exposure());
		// Away from the bright reflections of the sun and Moon on the sea.
		let (x, y) = project(c, surface(-0.5, 0.0));
		assert!(night.veil(x, y).hides > day.veil(x, y).hides);
	}
}
