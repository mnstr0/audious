//! The sun behind the Moon, in the Earth visualizer's shot from inside the Moon's shadow.
//!
//! While any of the sun's disc still shows, its glare drowns out everything near it. As the last
//! of it goes, one bright bead is left on the Moon's edge (the "diamond ring"), then the sun's
//! thin outer air comes out all round the black Moon: the corona, a million times fainter than
//! the disc. When the Moon is too far away to hide the whole disc, a ring of sun is left instead,
//! and no corona shows.
//!
//! Where the sun and the Moon are, and how big they look, is real. The corona's shape is drawn:
//! nobody can work out ahead of time where its streamers will be.

use std::f32::consts::{PI, TAU};

use gpui::{Hsla, Window, fill, hsla, px};

use crate::canyon::smoothstep;
use crate::earth::EarthColors;
use crate::earth_eclipse::{MoonShadow, SUN_RADIUS};
use crate::earth_globe::{
	Camera, Vector, fill_path, length, normalised, plus, project_far, scaled,
};
use crate::earth_sheet::Ink;
use crate::earth_sky::{MOON_RADIUS, Sky, circle, glow, round_outline, sun_disc_color};
use crate::lava_lamp::mix;

/// How many corners the Moon's black disc has.
const MOON_POINTS: usize = 160;
/// How much of the sun must be covered before the corona starts to show.
const CORONA_FROM: f32 = 0.99;
/// How far out the corona reaches (sun radii from the sun's middle).
const CORONA_REACH: f32 = 5.5;
/// The corona's streamers: which way each points (degrees round from the right, anticlockwise),
/// how wide it is where it starts (degrees), and how strong it is. Most lie near the sun's
/// equator, as they mostly do.
const STREAMERS: [(f32, f32, f32); 9] = [
	(12.0, 13.0, 1.0),
	(-17.0, 9.0, 0.75),
	(41.0, 8.0, 0.5),
	(71.0, 7.0, 0.28),
	(128.0, 9.0, 0.45),
	(163.0, 12.0, 0.95),
	(191.0, 10.0, 0.8),
	(222.0, 9.0, 0.55),
	(283.0, 8.0, 0.3),
];

/// The sun and the Moon in front of it, as one frame shows them (places and sizes in pixels).
pub struct Corona {
	sun: (f32, f32),
	sun_radius: f32,
	/// `None` when it is out of the picture altogether.
	moon: Option<(f32, f32)>,
	moon_radius: f32,
	/// How much of the sun's disc is hidden (0 to 1).
	covered: f32,
	/// The middle of what still shows of the sun.
	bead: (f32, f32),
	colors: EarthColors,
}

impl Corona {
	/// The sun and the Moon of `sky` as `camera` sees them, or `None` if it looks away from them.
	pub fn new(camera: Camera, sky: Sky, colors: EarthColors) -> Option<Self> {
		let shadow = MoonShadow::new(sky);
		let seen = |middle: Vector, radius: f32| {
			let way = plus(middle, scaled(camera.at, -1.0));
			let place = project_far(camera, normalised(way));
			(place, camera.focal * radius / length(way))
		};
		let (sun, sun_radius) = seen(shadow.sun, SUN_RADIUS);
		let (moon, moon_radius) = seen(shadow.moon, MOON_RADIUS);
		let sun = sun?;
		let covered = shadow.covered_from(camera.at);
		let bead = moon.map_or(sun, |moon| {
			let (x, y) = (moon.0 - sun.0, moon.1 - sun.1);
			let apart = x.hypot(y);
			let back = middle_left(apart, moon_radius, sun_radius, covered) / apart.max(1e-3);
			(sun.0 - x * back, sun.1 - y * back)
		});
		Some(Corona {
			sun,
			sun_radius,
			moon,
			moon_radius,
			covered,
			bead,
			colors,
		})
	}

	/// How dark the sky is (0 to 1): the stars only come out once the sun is covered.
	pub fn darkness(&self) -> f32 {
		smoothstep(CORONA_FROM, 1.0, self.covered)
	}

	/// The corona and the sun's glare at `(x, y)` on screen.
	pub fn ink(&self, x: f32, y: f32) -> Ink {
		let away = |from: (f32, f32)| {
			(
				(x - from.0) / self.sun_radius,
				(from.1 - y) / self.sun_radius,
			)
		};
		let (across, up) = away(self.sun);
		let corona = self.darkness() * corona_light(across.hypot(up), up.atan2(across));
		let (across, up) = away(self.bead);
		let glare = glare_light(across.hypot(up), 1.0 - self.covered);
		let pearl = mix(self.colors.sun_glow(), hsla(0.6, 0.6, 0.97, 1.0), 0.85).to_rgb();
		// The glare is whitest where it is strongest.
		let warm = mix(
			self.colors.sun_glow(),
			hsla(0.0, 0.0, 1.0, 1.0),
			glare * glare,
		)
		.to_rgb();
		let mixed = |pearl: f32, warm: f32| pearl * corona * (1.0 - glare) + warm * glare;
		[
			mixed(pearl.r, warm.r),
			mixed(pearl.g, warm.g),
			mixed(pearl.b, warm.b),
			1.0 - (1.0 - corona) * (1.0 - glare),
		]
	}

	/// Paint the sun's disc, the black Moon over it, and the last bead of sunlight. The rest (see
	/// [`Corona::ink`]) goes under them.
	pub fn paint_discs(&self, window: &mut Window) {
		let disc = |window: &mut Window, radius: f32, color: Hsla| {
			let area = circle(self.sun.0, self.sun.1, 2.0 * radius);
			window.paint_quad(fill(area, color).corner_radii(px(radius)));
		};
		let sunny = sun_disc_color(self.colors.sun_glow());
		window.paint_layer(|window| {
			// The sun's thin pink lower air, which peeps out just as the disc goes.
			let pink = match self.colors {
				EarthColors::Natural => hsla(345.0 / 360.0, 0.9, 0.62, 1.0),
				_ => self.colors.sun_glow(),
			};
			disc(
				window,
				1.014 * self.sun_radius,
				pink.opacity(self.darkness()),
			);
		});
		window.paint_layer(|window| disc(window, self.sun_radius, sunny));
		if let Some((x, y)) = self.moon {
			let edge = round_outline::<MOON_POINTS>(x, y, 2.0 * self.moon_radius);
			if let Some(path) = fill_path(&[&edge]) {
				window.paint_path(path, self.colors.behind_moon());
			}
		}
		let bead = bead_light(1.0 - self.covered);
		if bead > 0.0 {
			let (x, y) = self.bead;
			let wide = self.sun_radius * bead;
			// From a wide warm glow in to a white-hot middle, each in a layer of its own so that it
			// lies over the last.
			let warm = self.colors.sun_glow();
			for (size, color, strength) in [
				(2.8, warm, 0.35),
				(1.3, warm, 0.7),
				(0.7, sunny, 0.9),
				(0.4, sunny, 0.95),
				(0.22, sunny, 1.0),
				(0.12, sunny, 1.0),
			] {
				let color = color.opacity(strength * bead);
				window.paint_layer(|window| glow(window, x, y, size * wide, color));
			}
		}
	}
}

/// How far from the sun's middle the middle of its uncovered part is, away from the Moon (0 to
/// `sun`), when the discs' middles are `apart` and their radii `moon` and `sun`.
fn middle_left(apart: f32, moon: f32, sun: f32, covered: f32) -> f32 {
	// The hidden part lies between these two, and the two parts balance round the sun's middle.
	let (from, to) = ((apart - moon).max(-sun), (apart + moon).min(sun));
	let hidden_middle = (from + to) / 2.0;
	(hidden_middle * covered / (1.0 - covered).max(1e-4)).clamp(0.0, sun)
}

/// How bright the corona is (0 to 1) `out` sun radii from the sun's middle, in direction `angle`
/// (radians, anticlockwise from the right).
fn corona_light(out: f32, angle: f32) -> f32 {
	if out >= CORONA_REACH {
		return 0.0;
	}
	let out = out.max(1.0);
	// Even all round close to the sun, and drawn out into streamers that narrow further away.
	let streamers: f32 = STREAMERS
		.iter()
		.map(|(towards, wide, strong)| {
			let off = (angle - towards.to_radians() + PI).rem_euclid(TAU) - PI;
			let wide = wide.to_radians() * (0.45 + 1.1 / out);
			strong * (-0.5 * (off / wide).powi(2)).exp()
		})
		.sum();
	// Fine threads, as the sun's magnetism combs it.
	let threads = 1.0
		+ 0.1 * (37.0 * angle + 3.0 * (5.0 * angle).sin()).sin()
		+ 0.06 * (83.0 * angle + 2.0 * (7.0 * angle).sin()).sin();
	let even = 0.8 * (-(out - 1.0) / 0.33).exp() + 0.12 * out.powf(-2.5);
	let drawn_out = 0.62 * streamers.min(1.2) * out.powf(-1.7);
	let ends = smoothstep(CORONA_REACH, 0.45 * CORONA_REACH, out);
	((even + drawn_out) * threads * ends).clamp(0.0, 0.96)
}

/// How strong the glare is (0 to 1) `out` sun radii from the middle of the part of the sun that
/// shows, which is `showing` of its disc (0 to 1).
fn glare_light(out: f32, showing: f32) -> f32 {
	let ends = smoothstep(7.0, 2.0, out);
	0.85 * showing.max(0.0).powf(0.35) * ends / (1.0 + (out / 1.1).powi(2)).powf(1.2)
}

/// How strong the bead on the Moon's edge is (0 to 1) when `showing` of the sun's disc shows: only
/// when hardly any does.
fn bead_light(showing: f32) -> f32 {
	smoothstep(0.0, 0.002, showing) * smoothstep(0.05, 0.012, showing)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_corona_only_fades_outwards_and_ends() {
		for step in 0..72 {
			let angle = step as f32 / 72.0 * TAU;
			let mut last = 1.0;
			for out in 10..60 {
				let light = corona_light(out as f32 / 10.0, angle);
				assert!(light <= last + 1e-3, "{light} after {last}");
				last = light;
			}
			assert_eq!(last, 0.0);
		}
	}

	#[test]
	fn the_corona_has_no_seam_where_the_angle_starts_again() {
		for out in [1.0, 1.5, 3.0] {
			let gap = corona_light(out, PI) - corona_light(out, -PI);
			assert!(gap.abs() < 1e-3, "{gap}");
		}
	}

	#[test]
	fn the_last_bead_is_on_the_side_away_from_the_moon() {
		// Nearly covered: on the sun's edge.
		assert!(middle_left(0.05, 1.04, 1.0, 0.9999) > 0.9);
		// Not covered at all: its middle.
		assert_eq!(middle_left(3.0, 1.0, 1.0, 0.0), 0.0);
		// The bead goes when the sun does, and isn't there while much of it shows.
		assert_eq!(bead_light(0.0), 0.0);
		assert!(bead_light(0.008) > 0.9);
		assert_eq!(bead_light(0.14), 0.0);
	}
}
