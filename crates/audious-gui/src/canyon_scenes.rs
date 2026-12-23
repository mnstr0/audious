//! The scenes the Canyon visualizer flies through (see [`crate::canyon`]): the shape of each one's
//! land, how the camera sees it, and its colors in Canyon.
//!
//! The PS3's Canyon has 57 presets, each with its own camera, land and colors, so this has as many
//! scenes. Only the number and the idea are borrowed: every scene here is made up, and none of
//! Sony's settings are used.

use gpui::Hsla;

use crate::canyon::{lerp, smoothstep};
use crate::lava_lamp::mix;
use crate::lines::unit;

/// How long each scene lasts, and how long the change to the next takes (world units along the
/// flight). At `FLIGHT_SPEED` (in canyon.rs) that is a minute and 15 seconds; loud music makes it shorter.
pub const SCENE_STRETCH: f32 = 450.0;
pub const CHANGE_STRETCH: f32 = 110.0;

/// A solid color from its hue (degrees), saturation and lightness.
const fn color(hue: f32, saturation: f32, lightness: f32) -> Hsla {
	Hsla {
		h: hue / 360.0,
		s: saturation,
		l: lightness,
		a: 1.0,
	}
}

/// The colors one scene is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
	/// The sky at the top of the band, and at the horizon, where far land fades into it.
	pub sky: Hsla,
	pub horizon: Hsla,
	/// The ground from the valley floor, through the slopes, to the peaks.
	pub low: Hsla,
	pub mid: Hsla,
	pub high: Hsla,
	/// The mist on far, low ground.
	pub mist: Hsla,
	/// What the nearest ground darkens towards.
	pub shade: Hsla,
	/// The line of light, its pulses and the ridge lines.
	pub line: Hsla,
	/// The sun's glow.
	pub sun: Hsla,
}

impl Palette {
	/// This palette turned `share` (0 to 1) of the way into `other`.
	pub fn towards(self, other: Palette, share: f32) -> Palette {
		Palette {
			sky: mix(self.sky, other.sky, share),
			horizon: mix(self.horizon, other.horizon, share),
			low: mix(self.low, other.low, share),
			mid: mix(self.mid, other.mid, share),
			high: mix(self.high, other.high, share),
			mist: mix(self.mist, other.mist, share),
			shade: mix(self.shade, other.shade, share),
			line: mix(self.line, other.line, share),
			sun: mix(self.sun, other.sun, share),
		}
	}
}

/// The shape of one scene's land, and how the camera sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Land {
	/// Half the valley's width, from its middle to the top of its walls (world units).
	pub half_width: f32,
	/// How high the walls rise at most (world units above the valley floor).
	pub walls: f32,
	/// Where the walls start rising, as a share of `half_width` from the valley's middle.
	pub wall_foot: f32,
	/// How high the hills reach above and below their middle (world units, before the music's
	/// swell).
	pub hills: f32,
	/// The camera's height above the valley floor (world units).
	pub camera: f32,
	/// How far down the band the horizon is (a share of its height): the higher the horizon, the
	/// further down the camera seems to look.
	pub horizon: f32,
	/// How far the way ahead is to the right of the band's middle (a share of its width).
	pub side: f32,
}

impl Land {
	/// This land turned `share` (0 to 1) of the way into `other`.
	pub fn towards(self, other: Land, share: f32) -> Land {
		Land {
			half_width: lerp(self.half_width, other.half_width, share),
			walls: lerp(self.walls, other.walls, share),
			wall_foot: lerp(self.wall_foot, other.wall_foot, share),
			hills: lerp(self.hills, other.hills, share),
			camera: lerp(self.camera, other.camera, share),
			horizon: lerp(self.horizon, other.horizon, share),
			side: lerp(self.side, other.side, share),
		}
	}

	/// The height of the highest walls with quiet hills on top (world units), where the ground
	/// reaches its peak color.
	pub fn peak(self) -> f32 {
		self.walls + 2.5
	}

	/// The height of the slopes' middle color (world units).
	pub fn slope(self) -> f32 {
		self.peak() / 2.0
	}
}

/// One stop on the journey: its land, and its colors in Canyon.
pub struct Scene {
	pub land: Land,
	pub colors: Palette,
}

/// A [`Land`] from its numbers, in the order of its fields.
const fn land(
	half_width: f32,
	walls: f32,
	wall_foot: f32,
	hills: f32,
	camera: f32,
	horizon: f32,
	side: f32,
) -> Land {
	Land {
		half_width,
		walls,
		wall_foot,
		hills,
		camera,
		horizon,
		side,
	}
}

/// A [`Palette`] from seven colors, each `(hue in degrees, saturation, lightness)`: the sky, the
/// horizon, the low ground, the slopes, the peaks, the mist and the line of light. The sun shines
/// in the line's color, and near ground darkens to the low ground's; where that glows, to a darker
/// shade of the slopes.
const fn palette(colors: [(f32, f32, f32); 7]) -> Palette {
	let [sky, horizon, low, mid, high, mist, line] = colors;
	let shade = if low.2 > GLOWING_FLOOR && low.2 > mid.2 {
		(mid.0, mid.1, mid.2 * 0.6)
	} else {
		low
	};
	Palette {
		sky: color(sky.0, sky.1, sky.2),
		horizon: color(horizon.0, horizon.1, horizon.2),
		low: color(low.0, low.1, low.2),
		mid: color(mid.0, mid.1, mid.2),
		high: color(high.0, high.1, high.2),
		mist: color(mist.0, mist.1, mist.2),
		shade: color(shade.0, shade.1, shade.2),
		line: color(line.0, line.1, line.2),
		sun: color(line.0, line.1, line.2 - 0.1),
	}
}

/// Low ground lighter than this, and lighter than the slopes above it, glows.
const GLOWING_FLOOR: f32 = 0.3;

/// The scenes, the opening one first (see [`Tour`]). Most of them are deep canyons.
pub const SCENES: [Scene; 57] = [
	// A canyon at dusk: a deep blue sky, a sunset at the horizon and blue mist on the floor.
	Scene {
		land: Land {
			half_width: 12.0,
			walls: 14.0,
			wall_foot: 0.35,
			hills: 1.0,
			camera: 11.0,
			horizon: 0.24,
			side: 0.0,
		},
		colors: Palette {
			sky: color(228.0, 0.55, 0.1),
			horizon: color(20.0, 0.72, 0.42),
			low: color(240.0, 0.4, 0.07),
			mid: color(8.0, 0.6, 0.22),
			high: color(32.0, 0.88, 0.56),
			mist: color(212.0, 0.28, 0.42),
			shade: color(240.0, 0.4, 0.07),
			line: color(44.0, 1.0, 0.74),
			sun: color(34.0, 0.95, 0.62),
		},
	},
	// A wide valley at dawn: rolling green hills with the first light on their tops.
	Scene {
		land: Land {
			half_width: 27.0,
			walls: 4.5,
			wall_foot: 0.25,
			hills: 1.9,
			camera: 11.6,
			horizon: 0.3,
			side: -0.12,
		},
		colors: Palette {
			sky: color(208.0, 0.5, 0.4),
			horizon: color(28.0, 0.7, 0.76),
			low: color(206.0, 0.5, 0.17),
			mid: color(176.0, 0.38, 0.36),
			high: color(36.0, 0.75, 0.78),
			mist: color(200.0, 0.35, 0.55),
			shade: color(206.0, 0.5, 0.17),
			line: color(34.0, 1.0, 0.92),
			sun: color(40.0, 1.0, 0.86),
		},
	},
	// A deep gorge whose floor glows between dark red walls.
	Scene {
		land: Land {
			half_width: 10.0,
			walls: 17.0,
			wall_foot: 0.3,
			hills: 1.1,
			camera: 14.0,
			horizon: 0.16,
			side: 0.1,
		},
		colors: Palette {
			sky: color(350.0, 0.5, 0.03),
			horizon: color(8.0, 0.8, 0.2),
			low: color(18.0, 1.0, 0.42),
			mid: color(358.0, 0.7, 0.11),
			high: color(12.0, 0.62, 0.24),
			mist: color(24.0, 1.0, 0.52),
			shade: color(356.0, 0.7, 0.07),
			line: color(30.0, 1.0, 0.68),
			sun: color(12.0, 0.95, 0.42),
		},
	},
	// A canyon of ice, dark blue at the bottom and nearly white at the rim.
	Scene {
		land: Land {
			half_width: 14.0,
			walls: 15.0,
			wall_foot: 0.4,
			hills: 1.5,
			camera: 12.5,
			horizon: 0.22,
			side: -0.14,
		},
		colors: Palette {
			sky: color(224.0, 0.6, 0.12),
			horizon: color(196.0, 0.5, 0.55),
			low: color(228.0, 0.6, 0.1),
			mid: color(208.0, 0.62, 0.34),
			high: color(190.0, 0.6, 0.86),
			mist: color(200.0, 0.45, 0.6),
			shade: color(228.0, 0.6, 0.1),
			line: color(184.0, 0.9, 0.9),
			sun: color(188.0, 0.7, 0.85),
		},
	},
	// A valley at night, its hilltops lit green like the northern lights.
	Scene {
		land: Land {
			half_width: 24.0,
			walls: 6.0,
			wall_foot: 0.3,
			hills: 2.2,
			camera: 12.8,
			horizon: 0.26,
			side: 0.12,
		},
		colors: Palette {
			sky: color(232.0, 0.65, 0.04),
			horizon: color(214.0, 0.6, 0.2),
			low: color(232.0, 0.6, 0.04),
			mid: color(216.0, 0.65, 0.16),
			high: color(158.0, 0.62, 0.42),
			mist: color(210.0, 0.45, 0.24),
			shade: color(232.0, 0.6, 0.04),
			line: color(150.0, 0.85, 0.72),
			sun: color(170.0, 0.6, 0.45),
		},
	},
	// Red rock under a clear midday sky.
	Scene {
		land: land(13.0, 16.0, 0.35, 1.2, 12.5, 0.2, 0.1),
		colors: palette([
			(210.0, 0.55, 0.42),
			(200.0, 0.35, 0.72),
			(10.0, 0.5, 0.14),
			(14.0, 0.62, 0.36),
			(26.0, 0.7, 0.62),
			(205.0, 0.25, 0.6),
			(48.0, 1.0, 0.86),
		]),
	},
	// A green meadow at noon.
	Scene {
		land: land(26.0, 5.0, 0.25, 1.9, 12.0, 0.3, 0.1),
		colors: palette([
			(208.0, 0.6, 0.5),
			(195.0, 0.4, 0.82),
			(130.0, 0.4, 0.18),
			(105.0, 0.4, 0.4),
			(70.0, 0.55, 0.66),
			(200.0, 0.3, 0.7),
			(55.0, 1.0, 0.94),
		]),
	},
	// A narrow slot of amber stone.
	Scene {
		land: land(9.5, 19.0, 0.32, 0.9, 13.5, 0.14, 0.0),
		colors: palette([
			(30.0, 0.6, 0.12),
			(36.0, 0.85, 0.5),
			(14.0, 0.7, 0.08),
			(20.0, 0.8, 0.28),
			(38.0, 0.9, 0.58),
			(34.0, 0.6, 0.45),
			(50.0, 1.0, 0.82),
		]),
	},
	// Desert dunes by day.
	Scene {
		land: land(28.0, 6.0, 0.2, 2.2, 12.8, 0.28, -0.14),
		colors: palette([
			(212.0, 0.5, 0.36),
			(34.0, 0.6, 0.74),
			(20.0, 0.5, 0.24),
			(30.0, 0.62, 0.44),
			(40.0, 0.75, 0.7),
			(36.0, 0.3, 0.66),
			(48.0, 1.0, 0.93),
		]),
	},
	// An emerald gorge.
	Scene {
		land: land(10.5, 15.0, 0.35, 1.2, 12.0, 0.2, -0.1),
		colors: palette([
			(170.0, 0.5, 0.1),
			(150.0, 0.4, 0.4),
			(165.0, 0.6, 0.06),
			(155.0, 0.5, 0.2),
			(120.0, 0.45, 0.5),
			(165.0, 0.3, 0.4),
			(90.0, 0.9, 0.8),
		]),
	},
	// Slate walls in moonlight.
	Scene {
		land: land(13.0, 17.0, 0.4, 1.3, 11.5, 0.26, 0.14),
		colors: palette([
			(222.0, 0.4, 0.06),
			(216.0, 0.25, 0.32),
			(222.0, 0.3, 0.05),
			(218.0, 0.2, 0.2),
			(212.0, 0.2, 0.62),
			(214.0, 0.2, 0.36),
			(205.0, 0.5, 0.92),
		]),
	},
	// Desert dunes by night.
	Scene {
		land: land(24.0, 7.0, 0.22, 2.0, 12.3, 0.32, 0.06),
		colors: palette([
			(230.0, 0.55, 0.06),
			(222.0, 0.4, 0.26),
			(228.0, 0.4, 0.06),
			(224.0, 0.3, 0.2),
			(40.0, 0.4, 0.5),
			(218.0, 0.25, 0.28),
			(44.0, 0.9, 0.84),
		]),
	},
	// Rose quartz at sunset.
	Scene {
		land: land(12.0, 14.5, 0.35, 1.4, 12.5, 0.24, -0.06),
		colors: palette([
			(260.0, 0.3, 0.2),
			(345.0, 0.6, 0.62),
			(330.0, 0.35, 0.12),
			(340.0, 0.4, 0.34),
			(15.0, 0.7, 0.74),
			(214.0, 0.2, 0.55),
			(20.0, 1.0, 0.9),
		]),
	},
	// Grey cliffs under a storm, with a line like lightning.
	Scene {
		land: land(14.5, 18.0, 0.38, 1.6, 13.0, 0.18, 0.08),
		colors: palette([
			(215.0, 0.2, 0.1),
			(205.0, 0.15, 0.4),
			(215.0, 0.2, 0.06),
			(205.0, 0.15, 0.2),
			(195.0, 0.15, 0.48),
			(205.0, 0.12, 0.42),
			(55.0, 1.0, 0.85),
		]),
	},
	// Fields of lavender.
	Scene {
		land: land(29.0, 4.5, 0.25, 1.7, 11.7, 0.31, -0.08),
		colors: palette([
			(225.0, 0.4, 0.4),
			(20.0, 0.6, 0.76),
			(262.0, 0.35, 0.18),
			(266.0, 0.38, 0.42),
			(280.0, 0.5, 0.72),
			(218.0, 0.3, 0.62),
			(35.0, 1.0, 0.93),
		]),
	},
	// Black volcanic rock over a river of lava.
	Scene {
		land: land(10.0, 16.0, 0.3, 1.0, 13.5, 0.16, -0.12),
		colors: palette([
			(0.0, 0.3, 0.04),
			(10.0, 0.7, 0.25),
			(16.0, 1.0, 0.45),
			(0.0, 0.1, 0.1),
			(0.0, 0.08, 0.24),
			(20.0, 0.9, 0.45),
			(38.0, 1.0, 0.7),
		]),
	},
	// Snow under the moon.
	Scene {
		land: land(23.0, 7.5, 0.3, 1.8, 12.2, 0.27, 0.14),
		colors: palette([
			(226.0, 0.5, 0.1),
			(214.0, 0.35, 0.4),
			(222.0, 0.4, 0.18),
			(214.0, 0.35, 0.44),
			(205.0, 0.4, 0.82),
			(212.0, 0.3, 0.46),
			(200.0, 0.9, 0.96),
		]),
	},
	// A turquoise river between sandstone walls.
	Scene {
		land: land(13.5, 15.5, 0.4, 1.0, 13.0, 0.2, 0.12),
		colors: palette([
			(205.0, 0.5, 0.3),
			(40.0, 0.6, 0.7),
			(180.0, 0.8, 0.34),
			(24.0, 0.45, 0.24),
			(34.0, 0.6, 0.6),
			(185.0, 0.5, 0.5),
			(170.0, 0.9, 0.85),
		]),
	},
	// A violet dusk with pink peaks.
	Scene {
		land: land(11.0, 16.5, 0.33, 1.1, 12.0, 0.25, -0.15),
		colors: palette([
			(262.0, 0.5, 0.1),
			(310.0, 0.45, 0.42),
			(258.0, 0.45, 0.07),
			(275.0, 0.4, 0.24),
			(320.0, 0.5, 0.62),
			(225.0, 0.25, 0.4),
			(325.0, 1.0, 0.85),
		]),
	},
	// The plains of Mars.
	Scene {
		land: land(27.0, 5.5, 0.28, 2.1, 12.6, 0.26, -0.12),
		colors: palette([
			(18.0, 0.35, 0.3),
			(28.0, 0.5, 0.62),
			(8.0, 0.55, 0.13),
			(12.0, 0.6, 0.32),
			(22.0, 0.65, 0.56),
			(24.0, 0.3, 0.52),
			(205.0, 0.8, 0.9),
		]),
	},
	// Copper peaks over weathered green slopes.
	Scene {
		land: land(12.5, 14.0, 0.36, 1.5, 12.0, 0.22, 0.05),
		colors: palette([
			(190.0, 0.4, 0.12),
			(24.0, 0.6, 0.48),
			(170.0, 0.4, 0.1),
			(165.0, 0.35, 0.28),
			(22.0, 0.7, 0.58),
			(180.0, 0.22, 0.4),
			(30.0, 1.0, 0.78),
		]),
	},
	// White chalk in the morning.
	Scene {
		land: land(14.0, 16.0, 0.42, 1.2, 12.0, 0.27, -0.1),
		colors: palette([
			(205.0, 0.45, 0.5),
			(45.0, 0.5, 0.84),
			(210.0, 0.2, 0.26),
			(40.0, 0.15, 0.46),
			(45.0, 0.4, 0.8),
			(205.0, 0.25, 0.7),
			(40.0, 1.0, 0.97),
		]),
	},
	// Autumn hills.
	Scene {
		land: land(22.0, 8.0, 0.25, 2.0, 12.4, 0.29, 0.08),
		colors: palette([
			(205.0, 0.35, 0.4),
			(40.0, 0.55, 0.76),
			(12.0, 0.5, 0.16),
			(20.0, 0.68, 0.36),
			(42.0, 0.8, 0.6),
			(205.0, 0.2, 0.6),
			(52.0, 1.0, 0.92),
		]),
	},
	// Black glass with a cyan edge.
	Scene {
		land: land(10.0, 18.0, 0.34, 0.9, 13.0, 0.17, 0.15),
		colors: palette([
			(200.0, 0.6, 0.03),
			(192.0, 0.6, 0.22),
			(200.0, 0.4, 0.02),
			(200.0, 0.35, 0.09),
			(188.0, 0.6, 0.34),
			(195.0, 0.4, 0.22),
			(186.0, 1.0, 0.72),
		]),
	},
	// Mustard cliffs in a dusty evening.
	Scene {
		land: land(13.0, 14.0, 0.33, 1.3, 11.5, 0.28, 0.0),
		colors: palette([
			(40.0, 0.3, 0.14),
			(46.0, 0.7, 0.58),
			(30.0, 0.5, 0.1),
			(38.0, 0.6, 0.3),
			(48.0, 0.8, 0.62),
			(44.0, 0.35, 0.5),
			(54.0, 1.0, 0.88),
		]),
	},
	// Northern lights over snow.
	Scene {
		land: land(25.0, 6.5, 0.3, 1.9, 12.0, 0.33, 0.0),
		colors: palette([
			(250.0, 0.5, 0.07),
			(165.0, 0.5, 0.28),
			(230.0, 0.4, 0.1),
			(200.0, 0.35, 0.28),
			(150.0, 0.6, 0.6),
			(190.0, 0.3, 0.34),
			(290.0, 1.0, 0.84),
		]),
	},
	// A trench in the deep sea.
	Scene {
		land: land(11.5, 19.0, 0.38, 1.4, 14.0, 0.15, -0.08),
		colors: palette([
			(200.0, 0.8, 0.16),
			(190.0, 0.7, 0.34),
			(215.0, 0.8, 0.05),
			(205.0, 0.7, 0.17),
			(180.0, 0.6, 0.42),
			(195.0, 0.55, 0.3),
			(165.0, 0.9, 0.78),
		]),
	},
	// The swell of the open sea.
	Scene {
		land: land(30.0, 4.0, 0.2, 2.3, 13.0, 0.27, 0.12),
		colors: palette([
			(200.0, 0.5, 0.3),
			(190.0, 0.4, 0.68),
			(212.0, 0.7, 0.12),
			(200.0, 0.6, 0.3),
			(178.0, 0.55, 0.62),
			(196.0, 0.35, 0.54),
			(180.0, 0.9, 0.94),
		]),
	},
	// A crimson night.
	Scene {
		land: land(12.0, 17.5, 0.35, 1.1, 12.5, 0.21, 0.12),
		colors: palette([
			(345.0, 0.5, 0.04),
			(350.0, 0.65, 0.24),
			(340.0, 0.5, 0.04),
			(348.0, 0.65, 0.16),
			(5.0, 0.75, 0.45),
			(215.0, 0.2, 0.28),
			(8.0, 1.0, 0.78),
		]),
	},
	// Pale sandstone in the afternoon.
	Scene {
		land: land(15.0, 16.0, 0.4, 1.5, 12.5, 0.25, -0.14),
		colors: palette([
			(200.0, 0.45, 0.46),
			(38.0, 0.55, 0.78),
			(16.0, 0.4, 0.2),
			(24.0, 0.5, 0.42),
			(36.0, 0.65, 0.7),
			(200.0, 0.2, 0.66),
			(46.0, 1.0, 0.94),
		]),
	},
	// The sea at midnight.
	Scene {
		land: land(28.0, 5.0, 0.22, 2.2, 12.8, 0.24, -0.1),
		colors: palette([
			(220.0, 0.6, 0.03),
			(210.0, 0.5, 0.16),
			(218.0, 0.7, 0.03),
			(210.0, 0.6, 0.11),
			(196.0, 0.6, 0.32),
			(206.0, 0.35, 0.2),
			(192.0, 1.0, 0.78),
		]),
	},
	// Jade walls in morning haze.
	Scene {
		land: land(11.0, 14.0, 0.36, 1.4, 11.8, 0.23, 0.1),
		colors: palette([
			(160.0, 0.2, 0.2),
			(150.0, 0.2, 0.6),
			(165.0, 0.35, 0.1),
			(150.0, 0.25, 0.28),
			(110.0, 0.3, 0.56),
			(175.0, 0.15, 0.6),
			(70.0, 0.8, 0.88),
		]),
	},
	// A floor of gold between midnight-blue walls.
	Scene {
		land: land(10.5, 17.0, 0.34, 1.0, 14.0, 0.16, 0.0),
		colors: palette([
			(228.0, 0.5, 0.07),
			(40.0, 0.6, 0.36),
			(44.0, 1.0, 0.4),
			(225.0, 0.35, 0.12),
			(220.0, 0.3, 0.34),
			(46.0, 0.9, 0.5),
			(50.0, 1.0, 0.78),
		]),
	},
	// A plain of embers.
	Scene {
		land: land(24.0, 6.0, 0.27, 1.8, 11.8, 0.25, 0.15),
		colors: palette([
			(10.0, 0.4, 0.05),
			(14.0, 0.85, 0.36),
			(5.0, 0.4, 0.04),
			(8.0, 0.55, 0.14),
			(20.0, 0.9, 0.42),
			(210.0, 0.1, 0.24),
			(28.0, 1.0, 0.7),
		]),
	},
	// The blue hour, the last warm light on the rims.
	Scene {
		land: land(13.5, 15.0, 0.37, 1.2, 12.0, 0.26, -0.12),
		colors: palette([
			(224.0, 0.6, 0.2),
			(212.0, 0.5, 0.54),
			(228.0, 0.5, 0.09),
			(222.0, 0.45, 0.26),
			(28.0, 0.55, 0.66),
			(214.0, 0.35, 0.45),
			(26.0, 1.0, 0.84),
		]),
	},
	// Glowing green water in a dark ravine.
	Scene {
		land: land(9.5, 16.0, 0.33, 1.0, 13.0, 0.18, 0.14),
		colors: palette([
			(150.0, 0.4, 0.03),
			(110.0, 0.5, 0.22),
			(95.0, 0.9, 0.36),
			(150.0, 0.35, 0.09),
			(140.0, 0.3, 0.24),
			(90.0, 0.7, 0.42),
			(80.0, 1.0, 0.74),
		]),
	},
	// A peach-colored morning.
	Scene {
		land: land(27.0, 5.0, 0.25, 1.8, 11.9, 0.32, -0.06),
		colors: palette([
			(200.0, 0.35, 0.6),
			(22.0, 0.75, 0.84),
			(345.0, 0.3, 0.3),
			(8.0, 0.4, 0.5),
			(24.0, 0.75, 0.78),
			(205.0, 0.25, 0.74),
			(38.0, 1.0, 0.97),
		]),
	},
	// A frozen dawn, pink on blue ice.
	Scene {
		land: land(14.0, 17.0, 0.4, 1.3, 13.0, 0.22, 0.06),
		colors: palette([
			(214.0, 0.4, 0.42),
			(12.0, 0.6, 0.8),
			(218.0, 0.45, 0.2),
			(210.0, 0.4, 0.46),
			(10.0, 0.6, 0.82),
			(206.0, 0.35, 0.66),
			(0.0, 1.0, 0.96),
		]),
	},
	// Hills in sea fog.
	Scene {
		land: land(23.0, 7.0, 0.3, 2.1, 12.6, 0.28, 0.1),
		colors: palette([
			(205.0, 0.12, 0.4),
			(200.0, 0.1, 0.72),
			(205.0, 0.2, 0.2),
			(200.0, 0.15, 0.4),
			(190.0, 0.12, 0.68),
			(200.0, 0.1, 0.7),
			(195.0, 0.6, 0.97),
		]),
	},
	// Rust-red walls under a teal evening.
	Scene {
		land: land(12.0, 15.5, 0.34, 1.2, 12.2, 0.23, -0.16),
		colors: palette([
			(188.0, 0.55, 0.14),
			(180.0, 0.35, 0.44),
			(192.0, 0.5, 0.07),
			(14.0, 0.6, 0.25),
			(20.0, 0.8, 0.54),
			(186.0, 0.3, 0.4),
			(174.0, 0.9, 0.84),
		]),
	},
	// Charcoal, with a single red line.
	Scene {
		land: land(11.0, 18.5, 0.36, 1.1, 13.2, 0.19, 0.08),
		colors: palette([
			(0.0, 0.0, 0.03),
			(0.0, 0.0, 0.2),
			(0.0, 0.0, 0.03),
			(0.0, 0.0, 0.12),
			(0.0, 0.0, 0.36),
			(210.0, 0.08, 0.24),
			(2.0, 1.0, 0.68),
		]),
	},
	// The savannah at sunset.
	Scene {
		land: land(29.0, 4.5, 0.24, 1.9, 12.0, 0.3, -0.14),
		colors: palette([
			(258.0, 0.35, 0.16),
			(18.0, 0.85, 0.54),
			(25.0, 0.5, 0.07),
			(32.0, 0.55, 0.22),
			(42.0, 0.7, 0.5),
			(214.0, 0.15, 0.4),
			(30.0, 1.0, 0.78),
		]),
	},
	// Silver, black and white.
	Scene {
		land: land(13.0, 16.5, 0.38, 1.4, 12.4, 0.24, -0.04),
		colors: palette([
			(210.0, 0.05, 0.16),
			(210.0, 0.06, 0.62),
			(210.0, 0.06, 0.08),
			(210.0, 0.05, 0.3),
			(210.0, 0.05, 0.72),
			(210.0, 0.08, 0.55),
			(210.0, 0.1, 0.97),
		]),
	},
	// Plum walls edged with gold.
	Scene {
		land: land(12.5, 17.0, 0.35, 1.0, 12.8, 0.2, 0.16),
		colors: palette([
			(285.0, 0.45, 0.08),
			(30.0, 0.6, 0.42),
			(280.0, 0.4, 0.06),
			(290.0, 0.35, 0.2),
			(36.0, 0.75, 0.56),
			(220.0, 0.22, 0.38),
			(46.0, 1.0, 0.8),
		]),
	},
	// A teal lagoon at night.
	Scene {
		land: land(25.0, 6.0, 0.26, 2.0, 12.2, 0.26, 0.12),
		colors: palette([
			(195.0, 0.6, 0.07),
			(182.0, 0.5, 0.3),
			(190.0, 0.7, 0.06),
			(184.0, 0.6, 0.2),
			(168.0, 0.6, 0.5),
			(185.0, 0.4, 0.32),
			(60.0, 1.0, 0.84),
		]),
	},
	// A ravine in the rainforest.
	Scene {
		land: land(11.5, 14.5, 0.32, 1.6, 12.4, 0.21, -0.1),
		colors: palette([
			(190.0, 0.35, 0.34),
			(160.0, 0.25, 0.66),
			(140.0, 0.5, 0.08),
			(130.0, 0.45, 0.22),
			(85.0, 0.5, 0.52),
			(175.0, 0.2, 0.58),
			(62.0, 1.0, 0.88),
		]),
	},
	// Terracotta in the evening.
	Scene {
		land: land(14.0, 15.0, 0.36, 1.1, 11.6, 0.27, 0.12),
		colors: palette([
			(220.0, 0.35, 0.24),
			(12.0, 0.65, 0.6),
			(5.0, 0.45, 0.12),
			(10.0, 0.52, 0.34),
			(22.0, 0.72, 0.66),
			(215.0, 0.2, 0.5),
			(40.0, 1.0, 0.88),
		]),
	},
	// Hills of cherry blossom.
	Scene {
		land: land(22.0, 8.0, 0.28, 1.7, 11.8, 0.31, -0.1),
		colors: palette([
			(205.0, 0.4, 0.46),
			(340.0, 0.45, 0.82),
			(335.0, 0.35, 0.22),
			(342.0, 0.45, 0.46),
			(350.0, 0.65, 0.78),
			(206.0, 0.25, 0.68),
			(345.0, 1.0, 0.97),
		]),
	},
	// A crevasse in a glacier.
	Scene {
		land: land(9.5, 18.0, 0.36, 0.9, 13.8, 0.15, 0.05),
		colors: palette([
			(200.0, 0.5, 0.6),
			(192.0, 0.4, 0.82),
			(214.0, 0.8, 0.22),
			(200.0, 0.7, 0.46),
			(190.0, 0.5, 0.84),
			(196.0, 0.4, 0.72),
			(180.0, 1.0, 0.97),
		]),
	},
	// Mossy highlands in the rain.
	Scene {
		land: land(21.0, 9.0, 0.26, 2.2, 12.8, 0.25, 0.06),
		colors: palette([
			(205.0, 0.2, 0.26),
			(195.0, 0.15, 0.58),
			(125.0, 0.3, 0.1),
			(100.0, 0.3, 0.26),
			(75.0, 0.35, 0.52),
			(198.0, 0.14, 0.54),
			(185.0, 0.7, 0.9),
		]),
	},
	// Sapphire walls and a golden line.
	Scene {
		land: land(12.0, 16.0, 0.38, 1.3, 12.6, 0.22, -0.14),
		colors: palette([
			(235.0, 0.7, 0.05),
			(225.0, 0.65, 0.3),
			(236.0, 0.7, 0.05),
			(226.0, 0.7, 0.24),
			(205.0, 0.75, 0.58),
			(218.0, 0.4, 0.34),
			(48.0, 1.0, 0.82),
		]),
	},
	// Ash-grey rock, embers in the air.
	Scene {
		land: land(13.5, 17.5, 0.34, 1.5, 13.0, 0.19, 0.1),
		colors: palette([
			(25.0, 0.1, 0.2),
			(22.0, 0.5, 0.5),
			(20.0, 0.08, 0.08),
			(18.0, 0.08, 0.22),
			(20.0, 0.15, 0.5),
			(210.0, 0.06, 0.42),
			(18.0, 1.0, 0.7),
		]),
	},
	// A sea of copper.
	Scene {
		land: land(26.0, 5.5, 0.22, 2.1, 12.7, 0.29, -0.12),
		colors: palette([
			(28.0, 0.5, 0.1),
			(30.0, 0.75, 0.44),
			(16.0, 0.6, 0.08),
			(20.0, 0.7, 0.26),
			(34.0, 0.85, 0.58),
			(28.0, 0.3, 0.38),
			(176.0, 0.9, 0.82),
		]),
	},
	// Olive cliffs in late sun.
	Scene {
		land: land(12.5, 15.0, 0.4, 1.2, 11.8, 0.25, -0.08),
		colors: palette([
			(60.0, 0.2, 0.14),
			(52.0, 0.5, 0.5),
			(75.0, 0.35, 0.07),
			(68.0, 0.35, 0.24),
			(56.0, 0.5, 0.56),
			(190.0, 0.12, 0.44),
			(52.0, 1.0, 0.84),
		]),
	},
	// Coral walls in clear water.
	Scene {
		land: land(11.0, 14.5, 0.35, 1.7, 12.8, 0.22, 0.15),
		colors: palette([
			(190.0, 0.7, 0.3),
			(180.0, 0.5, 0.6),
			(200.0, 0.7, 0.12),
			(350.0, 0.5, 0.42),
			(14.0, 0.8, 0.68),
			(186.0, 0.45, 0.5),
			(50.0, 1.0, 0.92),
		]),
	},
	// Blue hills under the stars.
	Scene {
		land: land(24.0, 7.0, 0.3, 1.9, 12.0, 0.34, 0.08),
		colors: palette([
			(238.0, 0.6, 0.04),
			(232.0, 0.45, 0.22),
			(240.0, 0.5, 0.05),
			(236.0, 0.4, 0.18),
			(228.0, 0.45, 0.48),
			(222.0, 0.28, 0.26),
			(230.0, 1.0, 0.93),
		]),
	},
	// Indigo walls over a pink glow.
	Scene {
		land: land(10.0, 17.0, 0.33, 1.1, 13.6, 0.17, -0.1),
		colors: palette([
			(240.0, 0.6, 0.05),
			(320.0, 0.5, 0.28),
			(325.0, 0.8, 0.4),
			(245.0, 0.45, 0.12),
			(235.0, 0.4, 0.36),
			(335.0, 0.6, 0.46),
			(315.0, 1.0, 0.8),
		]),
	},
];

/// The order a flight visits the [`SCENES`] in. Every flight opens with the first one, and then
/// takes its own route through all the others before coming round to the first again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tour {
	/// Which of the other scenes comes second.
	first: usize,
	/// How many places along the list each next scene is.
	stride: usize,
}

/// The strides a tour may take. None of them shares a divisor with the number of scenes after the
/// first (56 = 2 x 2 x 2 x 7), so going round the list with one visits every scene exactly once.
const STRIDES: [usize; 8] = [1, 5, 11, 17, 23, 29, 37, 45];

impl Tour {
	/// Tour number `number`: the same number always gives the same route.
	pub fn new(number: u32) -> Tour {
		let pick = |seed: u32, choices: usize| (unit(seed) * choices as f32) as usize % choices;
		Tour {
			first: pick(number.wrapping_mul(2), SCENES.len() - 1),
			stride: STRIDES[pick(number.wrapping_mul(2).wrapping_add(1), STRIDES.len())],
		}
	}

	/// The place in [`SCENES`] of the scene at stop `number` (0 is where the flight starts).
	fn stop(self, number: f32) -> usize {
		// `rem_euclid` is the remainder that is never negative, so the tour repeats for ever.
		match number.rem_euclid(SCENES.len() as f32) as usize {
			0 => 0,
			later => 1 + (self.first + (later - 1) * self.stride) % (SCENES.len() - 1),
		}
	}

	/// The leg at `z` along the flight.
	pub fn leg(self, z: f32) -> Leg {
		let length = SCENE_STRETCH + CHANGE_STRETCH;
		let number = (z / length).floor();
		Leg {
			from: self.stop(number),
			to: self.stop(number + 1.0),
			share: smoothstep(SCENE_STRETCH, length, z - number * length),
		}
	}
}

/// Which part of the journey a place along the flight is in: in scene `from`, or `share` (0 to
/// 1) of the way from it into the scene `to` after it (both places in [`SCENES`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
	pub from: usize,
	pub to: usize,
	pub share: f32,
}

impl Leg {
	/// The land here.
	pub fn land(self) -> Land {
		SCENES[self.from]
			.land
			.towards(SCENES[self.to].land, self.share)
	}

	/// The scenes' own colors here.
	pub fn colors(self) -> Palette {
		let from = SCENES[self.from].colors;
		if self.share > 0.0 {
			from.towards(SCENES[self.to].colors, self.share)
		} else {
			from
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const STOP: f32 = SCENE_STRETCH + CHANGE_STRETCH;

	/// The hue of `color` in degrees.
	fn hue(color: Hsla) -> f32 {
		color.h * 360.0
	}

	#[test]
	fn every_tour_opens_at_dusk_and_visits_every_scene_once() {
		let mut routes = Vec::new();
		for number in 0..200 {
			let tour = Tour::new(number);
			assert_eq!(tour.leg(0.0).from, 0);
			let route: Vec<usize> = (0..SCENES.len())
				.map(|stop| tour.leg(stop as f32 * STOP + 1.0).from)
				.collect();
			let mut visited = route.clone();
			visited.sort_unstable();
			assert!(visited.into_iter().eq(0..SCENES.len()), "tour {number}");
			// Then round again.
			let lap = SCENES.len() as f32 * STOP;
			assert_eq!(tour.leg(lap + 1.0).from, 0);
			routes.push(route);
		}
		routes.sort_unstable();
		routes.dedup();
		assert!(routes.len() > 100, "{} different routes", routes.len());
	}

	#[test]
	fn no_two_scenes_are_the_same() {
		for (i, a) in SCENES.iter().enumerate() {
			for (j, b) in SCENES.iter().enumerate().skip(i + 1) {
				assert!(a.land != b.land, "land {i} and {j}");
				assert!(a.colors != b.colors, "colors {i} and {j}");
			}
		}
	}

	#[test]
	fn the_line_of_light_stands_out_and_the_ground_brightens_upwards() {
		for (number, Scene { colors, .. }) in SCENES.iter().enumerate() {
			assert!(colors.line.l > colors.high.l + 0.03, "scene {number}: line");
			assert!(colors.high.l > colors.mid.l + 0.1, "scene {number}: peaks");
			// Near ground is dark enough to lead the eye into the picture.
			assert!(colors.shade.l <= colors.mid.l, "scene {number}: shade");
		}
	}

	#[test]
	fn no_mist_is_violet() {
		for (number, Scene { colors, .. }) in SCENES.iter().enumerate() {
			let mist = hue(colors.mist);
			assert!(!(240.0..325.0).contains(&mist), "scene {number}: {mist}");
		}
	}
}
