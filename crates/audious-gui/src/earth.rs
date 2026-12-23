//! The Earth visualizer: the planet seen from orbit, turning slowly as the camera circles it.
//!
//! The idea comes from the PS3's Earth music visualizer, whose scene files describe a globe
//! seen from orbit with an atmosphere, clouds, a glinting sea, a spiked sun, stars and a slowly
//! orbiting camera. Only those ideas are borrowed: none of Sony's code, shaders, settings or
//! images are used. The continents come from Natural Earth (public domain, see
//! [`crate::earth_land`]); the drawing, numbers and colors are our own. Like the PS3's, this
//! Earth doesn't react to the music: it turns while music plays and rests when it stops.
//!
//! **How the 3D works.** As in Lines and Canyon, the scene is kept in 3D and each frame every
//! point is *projected* to where a camera would see it. The Earth reaches one unit from its
//! middle at the equator, and the camera circles it [`CAMERA_DISTANCE`] away, always looking at
//! its middle (see [`Camera`]). Like the PS3's camera, it also
//! glides slowly in and out, from a close view where the globe overflows the band to a far one
//! where it sits small among the stars (see [`EarthScene::globe_share`]). After each shot,
//! from under a minute to nearly five minutes of play (see [`SHOT_LENGTHS`]), the picture
//! fades to black and back on another view: from the south or high over a pole,
//! nearer or further, sometimes tilted or with the globe off to one side (see [`VIEWS`] and
//! [`view_at`]).
//!
//! **The Earth's shape.** The Earth isn't quite a ball: its spin makes it bulge at the equator
//! and flattens it at the poles, a shape called an *oblate spheroid*. It is 12,756 km across at
//! the equator but about 43 km less from pole to pole, one part in 298.257 (see [`FLATTENING`]).
//! That shape is a ball squashed along one line, which keeps the sums simple: everything on
//! the ground is kept on a round ball one unit in radius, and [`project`] squashes it on its way
//! to the screen. Which side of the ball the camera sees is worked out by stretching the
//! camera's place to match (see [`RoundView`]), so the globe's edge is exactly right too.
//!
//! **The far side.** The camera can only see the part of the globe facing it, a cap that ends
//! at the globe's visible edge (its *limb*). Continents that wrap round the back are cut at
//! that edge, and their visible stretches joined along it (see [`outline_points`]).
//!
//! **The ground.** Land is green, turning tan in three steps where NASA's Blue Marble shows
//! it is dry (see [`paint_dry_land`]), with the ice sheets white,
//! and the shallow seas over the continental shelves a lighter blue than the deep sea (also
//! from Natural Earth, see [`crate::earth_land::ICE`] and
//! [`crate::earth_land::SHELF`]). The land's heights come from NOAA's ETOPO 2022: it browns
//! as it rises through three heights, each with a lit edge facing the sun and a shadowed one
//! away from it, the highest peaks carry snow, and the deep ocean floor and its deepest
//! basins are darker blue (see [`paint_relief`] and [`paint_sea_depths`]). GPUI can't wrap a
//! picture round a ball, so the ground's
//! texture is hundreds of soft, see-through blotches fixed to the globe, each a slightly
//! different tone of the climate there (see [`ground_dots`] and [`climate`]).
//!
//! **The real sun.** Where the sun is overhead right now is worked out from the clock (see
//! [`sun_direction`]), so the day side of the globe is the real day side, with the season's
//! tilt. The camera starts a little east of the point under the sun, looking at the evening
//! side, and circles westwards from there.
//!
//! **Day and night.** Ground facing the sun head-on is brightest, ground lit at a slant
//! dimmer, then a soft twilight band fades into a dark night side (see [`brightness`]). It is
//! drawn as [`SHADE_LAYERS`] see-through layers of darkness laid on top of each other, each
//! covering the part of the globe a little further from the sun than the last (see
//! [`shade_shape`]), so the darkness builds up smoothly, with a faint warm glow along the
//! twilight (see [`paint_twilight_glow`]). The fuller the Moon, the less dark the night (see
//! [`night_light`]). On the night side, the Earth's real lights shine where NASA's Black
//! Marble satellite map sees them (see [`TOWNS`] and [`paint_towns`]), joined by thin threads
//! of light where the map shows the way between them lit (see [`THREADS`] and
//! [`paint_threads`]), and the Moon glints on the sea.
//!
//! **Clouds.** Clouds float just above the ground, gathered where real clouds gather (see
//! [`cloud_home`]), drifting slowly westwards near the equator and eastwards further out (see
//! [`wind`]). Near the equator they are puffy clusters; further out the wind draws them into
//! long streaks (see [`cloud_shape`]). Each is many small, soft cells over a thin veil, thick
//! in the middle and thinning to gaps and a ragged edge where a smooth noise pattern says (see
//! [`cloud_cells`]). They are lit by the same sun: white by day, warm right at sunset, dark at
//! night, where they dim the city lights below. The thicker cells cast a faint shadow on the
//! ground, right under them at noon and stretching away from the sun as it sets (see
//! [`shadow_of`]).
//!
//! **The sky.** Behind the globe are the real stars, the 5,000 or so the eye can see (down to
//! magnitude 6) from ESA's Hipparcos Catalogue (see [`crate::earth_stars::BRIGHT_STARS`]), in their real places as the
//! Earth turns under them (see [`star_turn`]), each giving its true share of light (see [`star_look`]). Then the real Moon, in its real place (see
//! [`moon_direction`]), showing its real face from NASA's CGI Moon Kit (see
//! [`crate::earth_moon::MOON_FACE`]): dark seas and bright highlands, turned the way the Moon's
//! north points (see [`moon_face`]) and lit by the sun the way its dusty ground scatters light
//! (see [`moon_shade`]), so the phase and its curved shadow line come from the light itself,
//! with a faint earthshine on the dark side. Then the sun: a burnt-out white disc in a warm, layered halo with a long
//! faint tail, like a hot ball of gas far away (see [`paint_sun`]). Near the Earth's edge its
//! glow spills over the globe (see [`sun_spill`]). When the sun is just at the Earth's edge, a
//! sunrise flash blooms there, a small copy of the sun's own white-hot core and layered halo
//! (see [`paint_sunrise`]). Each star
//! has its real color, from how hot it is: blue-white, white, warm white or orange (see
//! [`star_color`]). The atmosphere is drawn
//! as stacked shells of air, thicker near the ground, blue on the sunlit side and reddening
//! towards the night (see [`paint_atmosphere`]), with a thin rim along the globe's edge that
//! glows orange where day turns to night (see [`paint_rim`]). Near its edge the globe itself
//! looks hazy, because we look through more air there (see [`haze_layers`]). Where the sun
//! reflects off the sea towards the camera, the ocean glints, flattened along the horizon near
//! the edge and cut off by the coast. Land keeps a little of the shine, sand the most (see
//! [`sheen`]). It has a hard, burnt-out white core, like a mirror, and round it the sea glitters where waves tilt to flash the sun
//! at the camera, less in calm patches (see [`sea_sparkles`]). Bright spots
//! spread a faint blue fringe, like light in a real lens (see [`paint_glare`]).
//!
//! **Exposure.** Like a camera adjusting to the light, the picture dims a little over the day
//! side and with the sun in the frame, and lifts over the night side (see [`exposure`]).

use std::f32::consts::TAU;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::canyon::smoothstep;
use crate::earth_land::{
	DEEP_SEA, DEEPEST_SEA, DRY_GRASSLAND, HIGH_MOUNTAINS, HIGHLANDS, HILLS, ICE, LAND, NEAR_DESERT,
	SAND, SHELF, SNOW, WATER,
};
use crate::earth_lights::{THREADS, TOWNS};
use crate::earth_moon::{MOON_FACE, MOON_FACE_CELLS};
use crate::earth_stars::BRIGHT_STARS;
use crate::lava_lamp::mix;
use crate::lines::{eased, unit};
use crate::state::Transport;

use gpui::{
	Background, Bounds, BoxShadow, ContentMask, Corners, FillOptions, FillRule, Hsla, Path,
	PathBuilder, PathStyle, Pixels, Point, Window, fill, hsla, linear_color_stop, linear_gradient,
	point, px, size,
};

/// How far the camera is from the Earth's middle, in Earth radii.
const CAMERA_DISTANCE: f32 = 3.2;
/// How much shorter the Earth is from pole to pole than across the equator, as a share of its
/// width there (its *oblateness*): the real Earth's, one part in 298.257.
const FLATTENING: f32 = 1.0 / 298.257;
/// How wide the globe is drawn, as a share of the band's shorter side, halfway through the
/// camera's glide (see [`EarthScene::globe_share`]), and how far either way the glide takes it:
/// in until the globe overflows the band, out until it sits small among the stars.
const GLOBE_SHARE: f32 = 0.8;
const GLIDE: f32 = 0.35;
/// How long one glide in and out again takes (seconds of scene time).
const GLIDE_PERIOD: f32 = 180.0;
/// The camera's exposure (see [`exposure`]): how much it dims over the day side and with the
/// sun in the frame, how much it lifts over the night side, and its limits.
const EXPOSE_DAY: f32 = 0.15;
const EXPOSE_SUN: f32 = 0.2;
const EXPOSE_NIGHT: f32 = 0.3;
const EXPOSURE: (f32, f32) = (0.65, 1.3);
/// How much a lifted exposure brightens the night side's darkest parts.
const EXPOSURE_LIFT: f32 = 0.12;
/// How far north of the equator the camera circles in its first view (radians, about 20
/// degrees), so the globe is seen a little from above.
const CAMERA_LATITUDE: f32 = 0.35;
/// The camera's views, taken in turn (see [`view_at`]): like the PS3's Earth, it looks at the
/// globe from different latitudes and distances, sometimes tilted or with the globe off to
/// one side. The first is the classic view.
const VIEWS: [View; 6] = [
	View {
		latitude: CAMERA_LATITUDE,
		roll: 0.0,
		scale: 1.0,
		shift: (0.0, 0.0),
	},
	// From the south, slightly tilted, the globe a little to the right.
	View {
		latitude: -0.6,
		roll: 0.25,
		scale: 0.85,
		shift: (0.15, 0.0),
	},
	// High over the Arctic, tilted the other way.
	View {
		latitude: 1.1,
		roll: -0.35,
		scale: 0.8,
		shift: (-0.1, 0.1),
	},
	// Far out over the equator, the globe small among the stars.
	View {
		latitude: 0.05,
		roll: 0.0,
		scale: 0.6,
		shift: (0.0, 0.0),
	},
	// Over the Antarctic, well tilted.
	View {
		latitude: -1.05,
		roll: 0.5,
		scale: 0.9,
		shift: (-0.15, -0.05),
	},
	// Close in, the globe to one side and its edge curving across the band.
	View {
		latitude: 0.3,
		roll: -0.15,
		scale: 1.25,
		shift: (0.3, 0.1),
	},
];
/// How long each camera shot lasts, in turn (seconds of scene time, which only runs while
/// music plays). Like the PS3's camera paths, shots vary in length, most lasting a couple of
/// minutes; the numbers are our own. Each shot shows the next of our [`VIEWS`]; there are 13
/// lengths to 6 views, so a view lasts a different time each time it comes round. After the
/// last length the list starts again (about half an hour later).
const SHOT_LENGTHS: [f32; 13] = [
	165.0, 95.0, 75.0, 145.0, 205.0, 115.0, 50.0, 280.0, 130.0, 85.0, 185.0, 105.0, 235.0,
];
/// How long the picture takes to fade to black and back again on either side of a change
/// (seconds).
const VIEW_FADE: f32 = 1.5;
/// How far east of the point under the sun the camera starts (radians, about 50 degrees), so
/// the evening side of the Earth, where day turns to night, is in view.
const VIEW_OFFSET: f32 = 0.87;
/// How fast the camera circles the Earth while music plays: a full turn every four minutes
/// (radians per second). It goes west, so the Earth seems to turn east, as it really does.
const ORBIT_RATE: f32 = -TAU / 240.0;
/// How long the turning takes to reach full speed after play is pressed, and to drift to a
/// halt after a stop. (Pausing freezes it at once.)
const START_TIME: Duration = Duration::from_millis(1500);
const SETTLE_TIME: Duration = Duration::from_millis(3000);
/// Where a hidden stretch of coastline runs along the globe's edge, points are added at least
/// this often (radians round the edge), so it follows the circle rather than cutting a chord.
const ARC_STEP: f32 = 0.1;
/// Daylight: ground with the sun straight overhead has brightness 1, and ground with the sun
/// on its horizon `DAY_FLOOR`; `DAY_CURVE` below 1 keeps the day side bright for longer.
const DAY_FLOOR: f32 = 0.3;
const DAY_CURVE: f32 = 0.7;
/// The night side's brightness: dark, but the land can still just be made out.
const NIGHT: f32 = 0.08;
/// Where the sun sets: how much it is facing the ground (see [`brightness`]) as the last of it
/// goes out of sight. That is a little below 0, with the sun's middle 0.833 degrees under the
/// horizon: the sun is a disc, whose top edge sets last, and the air bends its light over the
/// horizon. (This is the sine of that angle.) So a little more than half the Earth has the sun up.
const SUNSET: f32 = -0.01454;
/// Twilight: daylight starts to fade this far before the sunset line ([`SUNSET`]), and is gone
/// this far past it (both as how far the sun is above or below the horizon, roughly in radians).
const TWILIGHT_ABOVE: f32 = 0.06;
const TWILIGHT_BELOW: f32 = 0.18;
/// How much brighter (like [`NIGHT`]) a full Moon makes the night side.
const MOONLIGHT: f32 = 0.05;
/// The warm glow along the twilight, where the ground sees the sun low and red: how many
/// bands draw it, where it starts and ends (how much the sun faces the ground, see
/// [`brightness`], more than at [`SUNSET`]), and how strong it is at its middle.
const GLOW_BANDS: usize = 24;
const GLOW_REACH: (f32, f32) = (0.04, -0.08);
const GLOW_ALPHA: f32 = 0.06;
/// Day and night are drawn as this many layers of darkness (see [`shade_layers`]).
const SHADE_LAYERS: usize = 64;
/// This many of those layers are painted together (see [`paint_shade`]).
const SHADE_GROUP: usize = 8;
/// How far from the point under the sun the last layer begins (radians, about 101 degrees):
/// past it, it is full night.
const SHADE_REACH: f32 = 1.77;
/// Points along the curved edge of each layer.
const EDGE_POINTS: usize = 72;
/// How many points the outline of the filled globe has (see [`paint_disc`]).
const DISC_POINTS: usize = 360;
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
/// How many corners the outline of a town's or a star's dot has: enough to look round at a few pixels wide.
const DOT_POINTS: usize = 8;
/// Towns at least this bright (0 to 1, see [`TOWNS`]), the hearts of the big cities, also get
/// a soft glow this wide (degrees).
const CITY_GLOW: f32 = 0.6;
const CITY_GLOW_SIZE: f32 = 1.8;
/// Towns further than this outside the picture (degrees) are skipped. Their dots are tiny, but
/// a thread can reach 1 degree into the picture and a city's glow about 6.3 (half
/// [`CITY_GLOW_SIZE`], plus the 3 times its blur that GPUI draws).
const TOWN_MARGIN: f32 = 6.5;
/// How wide the threads of light between towns are drawn (degrees), and at least (pixels).
const THREAD_WIDTH: f32 = 0.07;
const THREAD_MIN_WIDTH: f32 = 0.9;
/// The opacity of a thread along the faintest way, and along a fully lit one.
const THREAD_ALPHA: (f32, f32) = (0.07, 0.5);
/// The threads are drawn in this many steps of opacity, each step one shape for the GPU.
const THREAD_SHADES: usize = 10;
/// The size of a star's dot (pixels): a little over a pixel, so even the faintest don't blur
/// away to nothing. Only stars brighter than [`STAR_FULL`] are drawn bigger (see
/// [`star_look`]).
const STAR_SIZE: f32 = 1.4;
/// The magnitude (brightness; smaller is brighter) drawn as a dot at full strength. Every
/// other star gets its true share of that light (see [`star_light`]), so this sets how bright
/// the whole sky is without changing how the stars compare: a smaller number dims them all,
/// a bigger one brightens them all.
const STAR_FULL: f32 = 1.0;
/// How a screen shows brightness (its gamma): a dot at opacity `a` over black gives about
/// `a` to this power of the dot's full light.
const SCREEN_GAMMA: f32 = 2.2;
/// How strongly a star shows its real color in the theme and cover colors (see
/// [`EarthColors::star`]).
const STAR_TINT: f32 = 0.45;
/// A bright spot's glare (see [`paint_bloom`]): how much wider its blue-tinted fringe is, and
/// how much tighter its whiter core, than its main glow.
const BLOOM_SPREAD: (f32, f32) = (1.35, 0.7);
/// How many times bigger than life the Moon is drawn, so it reads as a moon, not a dot.
const MOON_SCALE: f32 = 1.5;
/// The Moon's true size seen from the Earth: the tangent of its radius's angle (about a
/// quarter of a degree).
const MOON_RADIUS: f32 = 0.0045;
/// How much bigger than its cell each dot of the Moon's face is drawn (see [`paint_moon`]), so
/// neighbouring dots overlap with no gaps between them.
const MOON_DOT_OVERLAP: f32 = 1.5;
/// How many corners the outline of the disc under the Moon's face has.
const MOON_POINTS: usize = 48;
/// How bright the Moon's night side is when the Earth, seen from the Moon, is full (as a share
/// of full sunlight): sunlight bounced off the Earth, the "earthshine" that lets a thin crescent's
/// dark side be made out.
const EARTHSHINE: f32 = 0.1;
/// Where the pole of the sun's yearly path round the sky (the ecliptic's north pole) is among
/// the stars: right ascension and declination (degrees). The Moon's axis points within a
/// degree and a half of it, so it is the Moon's north (see [`moon_face`]).
const ECLIPTIC_POLE: (f32, f32) = (270.0, 66.56);
/// The sun's disc: its size (a share of the globe's radius on screen) and how far its color
/// is paled from the halo's orange towards white, so it reads as a hot, pale peach rather
/// than flat white. A soft glow [`SUN_CORE`] across sits round it, so its edge glows rather
/// than being cut sharp.
const SUN_DISC: f32 = 0.09;
const SUN_DISC_WHITE: f32 = 0.775;
const SUN_CORE: f32 = 0.16;
/// The soft blur round the disc, like light diffusing through a lens: a glow this wide (a
/// share of the globe's radius), between the disc's color and the halo's, this visible.
const SUN_BLUR: f32 = 0.32;
const SUN_BLUR_ALPHA: f32 = 0.55;
/// The sun's halo, drawn as glows of growing size (a share of the globe's radius), each
/// fainter: added up, they make a warm glow that is bright close to the sun and fades
/// smoothly into a long, faint tail, as a real lens does.
const SUN_HALO: [(f32, f32); 4] = [(0.3, 0.4), (0.7, 0.18), (1.4, 0.08), (2.8, 0.03)];
/// The share of the halo drawn over the globe rather than behind it, so a visible sun's glow
/// spills across the Earth's edge (see [`sun_spill`]).
const SUN_SPILL: f32 = 0.5;
/// The sunrise flash peaks when the sun is exactly at the Earth's edge on screen and fades
/// as it moves this far from it (a share of the globe's radius), in or out.
const FLASH_REACH: f32 = 0.05;
/// How big the flash's halo is next to the sun's own (see [`SUN_HALO`]), and how wide its
/// white-hot core is (a share of the globe's radius).
const FLASH_HALO: f32 = 0.4;
const FLASH_CORE: f32 = 0.12;
/// The atmosphere's shells (see [`paint_atmosphere`]): how many, how high the top one
/// reaches (a share of the globe's radius), and how visible a shell at the ground would be.
const SHELLS: usize = 12;
const AIR_HEIGHT: f32 = 0.11;
const SHELL_ALPHA: f32 = 0.11;
/// How quickly the air thins with height (a share of the globe's radius): this much higher,
/// it is about a third as thick.
const AIR_THINNING: f32 = 0.04;
/// The air is dark where the sun faces it less than `AIR_DARK` (see [`brightness`]) and fully
/// lit from `AIR_LIT`. It still glows a little past sunset, as high air catches the light.
const AIR_DARK: f32 = SUNSET - 0.2;
const AIR_LIT: f32 = SUNSET + 0.15;
/// The rim of air round the globe's edge: how many pieces it is drawn in, how wide its thin
/// bright line is (a share of the globe's radius), and how visible.
const RIM_PIECES: usize = 96;
const RIM_WIDTH: f32 = 0.012;
const RIM_ALPHA: f32 = 0.85;
/// Where the rim's color changes quickly, its pieces are cut finer so that next to each other
/// they differ by about this much (a share of the whole change from blue to orange, or from
/// dark to lit), but each of the [`RIM_PIECES`] is cut into at most `RIM_MOST_CUTS`.
const RIM_STEP: f32 = 0.03;
const RIM_MOST_CUTS: usize = 12;
/// The sun's reflection on the sea: its size (a share of the globe's radius) and how visible
/// it is.
const GLINT_SIZE: f32 = 0.14;
const GLINT_ALPHA: f32 = 0.5;
/// How much of a reflection's shine falls on each kind of ground (the sea keeps all of it):
/// dry sand shines most, ice a little less, and land covered in plants least (see [`sheen`]).
const DESERT_SHEEN: f32 = 0.4;
const ICE_SHEEN: f32 = 0.3;
const LAND_SHEEN: f32 = 0.12;
/// The most round blobs one squashed glint is drawn with (see [`paint_glare`]), and the
/// flattest it gets (its width as a share of its length).
const GLARE_BLOBS: usize = 6;
/// How many corners the hard-edged oval of a glare has (see [`glare_outline`]).
const GLARE_OUTLINE_POINTS: usize = 24;
const FLATTEST_GLARE: f32 = 0.25;
/// The Moon's reflection on the night sea, as strong as this at full Moon.
const MOON_GLINT_ALPHA: f32 = 0.12;
/// The land's height bands, lowest first (see [`paint_relief`]): land above 500, 1,500 and
/// 3,000 metres.
const RELIEF: [&[&[i16]]; 3] = [HILLS, HIGHLANDS, HIGH_MOUNTAINS];
/// How far each height band's color goes from the land's towards the mountains' (see
/// [`EarthColors::relief`]).
const RELIEF_TINTS: [f32; 3] = [0.3, 0.65, 1.0];
/// The dry land's steps, greenest first: dry grassland, near-desert and bare sand. Each lies
/// inside the one before.
const DRY_LAND: [&[&[i16]]; 3] = [DRY_GRASSLAND, NEAR_DESERT, SAND];
/// How strongly each step is painted in the sand's color. They are see-through, so they add up
/// (the sand ends up about three quarters sand-colored) and the hills show through them.
const DRY_ALPHAS: [f32; 3] = [0.3, 0.35, 0.45];
/// How far a height band's lit and shadowed edges reach out from it (a share of the globe's
/// radius, the same for every band, so the edges of bands inside each other don't stack up),
/// and how visible the shadow and the light are: faint, so they shade rather than outline.
const RELIEF_SHIFT: f32 = 0.003;
const RELIEF_SHADOW: f32 = 0.16;
const RELIEF_LIGHT: f32 = 0.06;
/// How much darker the deep ocean floor and the deepest basins are than the sea (see
/// [`EarthColors::deep_sea`]).
const DEEP_SEA_SHADES: [f32; 2] = [0.15, 0.3];
/// The glint's small, sharp core, where the sea mirrors the sun most directly: its size (a
/// share of the globe's radius) and how bright it is.
const GLINT_CORE: f32 = 0.035;
const GLINT_CORE_ALPHA: f32 = 0.85;
/// The burnt-out middle of the glint, so bright it is flat white with a hard edge, the way a
/// camera shows a mirror reflecting the sun: its length (a share of the globe's radius), how
/// close to pure white it is, and how visible.
const HOT_CORE: f32 = 0.016;
const HOT_CORE_WHITE: f32 = 0.7;
const HOT_CORE_ALPHA: f32 = 0.95;
/// The glitter on the sea round the glint (see [`sea_sparkles`]): how far apart its points
/// are and how far from the glint's middle they reach (both as angles on the globe, in
/// radians), and how steep the waves are (how far their faces tilt, radians).
const SPARKLE_STEP: f32 = 0.021;
const SPARKLE_REACH: f32 = 0.3;
const WAVE_SLOPE: f32 = 0.12;
/// How big a glitter point is drawn (a share of the globe's radius, at least a pixel), how
/// bright it is at most, and the faintest one worth drawing.
const SPARKLE_SIZE: f32 = 0.004;
const SPARKLE_ALPHA: f32 = 0.9;
const FAINTEST_SPARKLE: f32 = 0.03;
/// How fast glitter points flash (the slowest and fastest, radians a second of scene time),
/// and how large the calm and rough patches of sea are (radians on the globe).
const TWINKLE_RATE: (f32, f32) = (1.5, 4.0);
const SLICK_SIZE: f32 = 0.08;
/// The haze over the globe near its edge, where we look through more air: drawn in
/// [`HAZE_LAYERS`] rings from the middle out (see [`haze_layers`]), as see-through as
/// [`HAZE_ALPHA`] at the very edge, building up as fast as [`HAZE_THICKNESS`] says.
const HAZE_LAYERS: usize = 40;
/// This many of those rings are painted together (see [`paint_haze`]).
const HAZE_GROUP: usize = 8;
const HAZE_ALPHA: f32 = 0.38;
const HAZE_THICKNESS: f32 = 0.6;
/// The ground's texture: places scattered over the globe (those on land are kept), each
/// drawn as a soft, see-through blotch in a slightly different tone of the ground there,
/// between [`DOT_SIZE`]s across (its radius, as an angle on the globe, in radians).
const GROUND_DOTS: usize = 3000;
const DOT_SIZE: (f32, f32) = (0.03, 0.055);
const DOT_ALPHA: f32 = 0.2;
/// How many clouds there are.
const CLOUDS: usize = 90;
/// Clouds further than this from the equator (degrees) are drawn out by the wind into
/// streaks, like the long bands along real storm fronts.
const STREAK_LATITUDE: f32 = 30.0;
/// Each cloud is many small, soft cells, like the cells of real clouds seen from above: how
/// many places a cluster and a streak try for a cell (those where the cloud is too thin are
/// left out, which gives it gaps and a ragged outline), and a cell's smallest and largest
/// radius (angles on the globe, in radians).
const CLUSTER_CELLS: usize = 26;
const STREAK_CELLS: usize = 32;
const CELL_SIZE: (f32, f32) = (0.011, 0.022);
/// How far a cluster reaches from its middle (an angle on the globe, radians).
const CLUSTER_REACH: f32 = 0.08;
/// Half a streak's length and half its width, the most it tilts away from due east
/// (radians), and the most its middle bows sideways (angles on the globe, in radians).
const STREAK_LENGTH: f32 = 0.2;
const STREAK_WIDTH: f32 = 0.04;
const STREAK_TILT: f32 = 0.45;
const STREAK_BOW: f32 = 0.04;
/// The size of the cloud's lumps and gaps (an angle on the globe, radians): the noise that
/// shapes it changes over about this distance (see [`noise`]).
const LUMP_SIZE: f32 = 0.03;
/// How thick a cell must be to be drawn, and the thin veil each cloud has under its cells,
/// with the veil's radius (thickness: 1 solid, lower more see-through).
const THINNEST_CELL: f32 = 0.18;
const VEIL_THICKNESS: f32 = 0.25;
const VEIL_SIZE: f32 = 0.075;
/// How high the clouds float above the ground (a share of the globe's radius): about 25 km,
/// a little above real clouds so they still stand off the ground, but low enough that they
/// don't swim against the ground below as the camera circles.
const CLOUD_HEIGHT: f32 = 0.004;
/// How high the clouds are taken to be for their shadows: higher than they are drawn, so the
/// shadows are long enough to see.
const SHADOW_HEIGHT: f32 = 0.012;
/// How solid the thickest cell looks (thinner ones are more see-through). Cells overlap, so a
/// cloud's thick middle builds up to nearly solid.
const CLOUD_ALPHA: f32 = 0.6;
/// How soft a puff's edge is: its blur, as a share of its width.
const PUFF_BLUR: f32 = 0.3;
/// How much the setting sun tints a cloud at most, and how close to the twilight line it has
/// to be (how much the sun faces it, see [`brightness`]) to be tinted at all.
const SUNSET_TINT: f32 = 0.2;
const SUNSET_REACH: f32 = 0.06;
/// How fast the wind carries the clouds round (radians of longitude a second of scene time):
/// a full lap in two and a half hours, so slowly that they seem to turn with the ground,
/// drifting only a little over it, as real clouds do seen from orbit.
const CLOUD_WIND: f32 = TAU / 9000.0;
/// The longest a cloud's shadow gets, when the sun is low (an angle on the globe, radians),
/// and how dark the shadow of the thickest cell is (shadows overlap too).
const SHADOW_REACH: f32 = 0.05;
const SHADOW_ALPHA: f32 = 0.15;
/// Only cells at least this thick cast a shadow: the thinner ones' shadows are too faint to
/// be worth drawing.
const SHADOW_THICKNESS: f32 = 0.5;

/// The colors Earth is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EarthColors {
	/// Earth's own colors: a deep blue sea and green-brown land in black space.
	Natural,
	/// Theme Earth: the theme's band color for space, its accent color for the land, and a
	/// mix of the two for the sea.
	Theme { band: Hsla, accent: Hsla },
	/// Dynamic Earth: colors from the playing track's cover. `background` is space, `line`
	/// the land, and `light` (a third cover color, if it has one) tints the sea.
	Dynamic {
		background: Hsla,
		line: Hsla,
		light: Option<Hsla>,
	},
}

impl EarthColors {
	/// Space, behind the globe.
	fn space(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(230.0 / 360.0, 0.5, 0.03, 1.0),
			EarthColors::Theme { band, .. } => band,
			EarthColors::Dynamic { background, .. } => background,
		}
	}

	/// The sea.
	fn sea(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(212.0 / 360.0, 0.6, 0.24, 1.0),
			EarthColors::Theme { band, accent } => mix(band, accent, 0.25),
			EarthColors::Dynamic {
				background,
				line,
				light,
			} => mix(background, light.unwrap_or(line), 0.3),
		}
	}

	/// The darkness laid over the night side.
	fn night(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(228.0 / 360.0, 0.5, 0.02, 1.0),
			EarthColors::Theme { .. } | EarthColors::Dynamic { .. } => hsla(0.0, 0.0, 0.0, 1.0),
		}
	}

	/// The stars and the Moon.
	fn stars(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(220.0 / 360.0, 0.3, 0.92, 1.0),
			EarthColors::Theme { band, accent } => mix(band, accent, 0.85),
			EarthColors::Dynamic { line, .. } => line,
		}
	}

	/// The Moon's sunlit highlands: a slightly warm grey in the natural colors, like the real
	/// Moon; otherwise the same as the stars.
	fn moon(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(40.0 / 360.0, 0.08, 0.86, 1.0),
			_ => self.stars(),
		}
	}

	/// A star whose real color is `real` (see [`star_color`]): exactly that in the natural
	/// colors, otherwise the theme's star color tinted towards it.
	fn star(self, real: Hsla) -> Hsla {
		match self {
			EarthColors::Natural => real,
			_ => mix(self.stars(), real, STAR_TINT),
		}
	}

	/// The sun, its rays and the glint on the sea.
	fn sun(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(45.0 / 360.0, 1.0, 0.93, 1.0),
			EarthColors::Theme { accent, .. } => mix(accent, hsla(0.0, 0.0, 1.0, 1.0), 0.6),
			EarthColors::Dynamic { line, light, .. } => {
				mix(light.unwrap_or(line), hsla(0.0, 0.0, 1.0, 1.0), 0.6)
			}
		}
	}

	/// The sun's own disc and halo (and the sunrise flash, which is drawn like a small sun):
	/// a warm light orange in the natural colors, warmer than the light it casts on the Earth
	/// ([`EarthColors::sun`]); the theme's sun color otherwise.
	fn sun_glow(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(32.5 / 360.0, 1.0, 0.755, 1.0),
			_ => self.sun(),
		}
	}

	/// The atmosphere by day.
	fn air(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(205.0 / 360.0, 0.85, 0.62, 1.0),
			EarthColors::Theme { accent, .. } => accent,
			EarthColors::Dynamic { line, light, .. } => light.unwrap_or(line),
		}
	}

	/// The atmosphere where the Earth's edge crosses from day into night.
	fn sunset(self) -> Hsla {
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

	/// The shallow seas over the continental shelves.
	fn shelf(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(198.0 / 360.0, 0.55, 0.31, 1.0),
			_ => mix(self.sea(), self.air(), 0.2),
		}
	}

	/// The highest mountains; lower ground shades towards it (see [`EarthColors::relief`]).
	fn mountains(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(30.0 / 360.0, 0.2, 0.27, 1.0),
			_ => mix(self.land(), hsla(0.0, 0.0, 0.0, 1.0), 0.18),
		}
	}

	/// The color of a texture dot on the ground (see [`GroundDot`]): `tone` from -1 (darker)
	/// to 1 (lighter) than the ground around it. In natural colors the ground also changes
	/// with the climate, from rainforest by the equator through dry grassland, green farmland
	/// and dark northern forest to the pale tundra.
	fn ground(self, dot: &GroundDot) -> Hsla {
		let (light, dark) = (hsla(0.0, 0.0, 1.0, 1.0), hsla(0.0, 0.0, 0.0, 1.0));
		let toned = |base: Hsla| {
			if dot.tone >= 0.0 {
				mix(base, light, 0.15 * dot.tone)
			} else {
				mix(base, dark, -0.25 * dot.tone)
			}
		};
		match self {
			EarthColors::Natural => toned(mix(climate(dot.latitude), self.sand(), dot.dry)),
			_ => toned(mix(self.land(), self.sand(), dot.dry)),
		}
	}

	/// The land in height band `level` (0 is the lowest, see [`RELIEF`]): browner the higher.
	fn relief(self, level: usize) -> Hsla {
		mix(self.land(), self.mountains(), RELIEF_TINTS[level])
	}

	/// Snow on the high peaks.
	fn snow(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(210.0 / 360.0, 0.15, 0.9, 1.0),
			_ => self.ice(),
		}
	}

	/// The sea over depth band `level` (0 the deep ocean floor, 1 the deepest basins): darker
	/// the deeper.
	fn deep_sea(self, level: usize) -> Hsla {
		mix(self.sea(), self.night(), DEEP_SEA_SHADES[level])
	}

	/// Bare desert; other dry land is part of the way to it (see [`DRY_ALPHAS`]).
	fn sand(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(36.0 / 360.0, 0.38, 0.42, 1.0),
			_ => mix(self.land(), hsla(0.0, 0.0, 1.0, 1.0), 0.15),
		}
	}

	/// Ice sheets and glaciers.
	fn ice(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(200.0 / 360.0, 0.2, 0.86, 1.0),
			_ => mix(self.land(), hsla(0.0, 0.0, 1.0, 1.0), 0.7),
		}
	}

	/// The clouds by day.
	fn clouds(self) -> Hsla {
		let white = hsla(0.0, 0.0, 0.97, 1.0);
		match self {
			EarthColors::Natural => white,
			EarthColors::Theme { band, .. } => mix(band, white, 0.85),
			EarthColors::Dynamic { background, .. } => mix(background, white, 0.8),
		}
	}

	/// The land.
	fn land(self) -> Hsla {
		match self {
			EarthColors::Natural => hsla(82.0 / 360.0, 0.25, 0.3, 1.0),
			EarthColors::Theme { band, accent } => mix(band, accent, 0.65),
			EarthColors::Dynamic {
				background, line, ..
			} => mix(background, line, 0.7),
		}
	}
}

/// Where the camera is in its orbit.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EarthScene {
	/// Scene time in seconds, which moves the camera round its orbit. It only runs while the
	/// globe turns, so pausing and resuming carries on from the same picture.
	time: f32,
	/// How fast scene time runs, from 0 (still) to 1 (full speed).
	speed: f32,
	/// Which of the [`VIEWS`] the first shot shows; later shots carry on from it.
	first_view: usize,
}

impl EarthScene {
	/// A fresh scene whose first shot shows view number `first_view` (counting round the
	/// [`VIEWS`] again past the last), so each visit to Earth can open on a different view.
	pub fn starting_on(first_view: usize) -> Self {
		Self {
			first_view,
			..Self::default()
		}
	}

	/// Move the scene on by `elapsed` real time. Playing eases up to full speed; stopping eases
	/// down to a halt; pausing freezes it at once. The music itself is ignored, like the PS3's
	/// Earth. Returns whether the scene is still moving (so whether another frame is needed).
	pub fn advance(&mut self, elapsed: Duration, transport: Transport) -> bool {
		match transport {
			Transport::Paused => return false,
			Transport::Playing => self.speed = eased(self.speed, elapsed, START_TIME, true),
			Transport::Stopped => self.speed = eased(self.speed, elapsed, SETTLE_TIME, false),
		}
		self.time += elapsed.as_secs_f32() * self.speed;
		transport == Transport::Playing || self.speed > 0.0
	}

	/// The longitude the camera is above (radians), when the sun is overhead at
	/// `sun_longitude`: it starts [`VIEW_OFFSET`] east of the sun and circles from there.
	fn camera_longitude(self, sun_longitude: f32) -> f32 {
		sun_longitude + VIEW_OFFSET + ORBIT_RATE * self.time
	}

	/// How wide the globe is drawn, as a share of the band's shorter side. The camera glides
	/// slowly in and out, like the PS3's camera paths, once every [`GLIDE_PERIOD`] of scene
	/// time: in until the globe overflows the band and its edge curves across it like a
	/// horizon, out until it sits small among the stars.
	fn globe_share(self) -> f32 {
		GLOBE_SHARE + GLIDE * (TAU * self.time / GLIDE_PERIOD).sin()
	}

	/// The camera's view now and how dark the picture is (see [`view_at`]). A scene that has
	/// drifted to a halt in the middle of a fade isn't left dimmed: the darkness eases away with
	/// its speed.
	fn view(self) -> (View, f32) {
		let (view, dark) = view_at(self.time, self.first_view);
		(view, dark * self.speed)
	}
}

/// The direction from the Earth's middle to the sun (one unit long, in the same frame as
/// [`surface`]) at `unix_seconds` after 1 January 1970, UTC.
///
/// This is the standard "low precision" sun position (good to about a hundredth of a degree
/// for centuries either side of 2000): the sun's place along its yearly path round the sky,
/// tilted by the Earth's axis to give its latitude (the season), and turned by the Earth's
/// daily spin to give the longitude where it is noon.
pub fn sun_direction(unix_seconds: f64) -> Vector {
	let days = days_since_2000(unix_seconds);
	let mean_longitude = (280.460 + 0.985_647_4 * days).to_radians();
	let mean_anomaly = (357.528 + 0.985_600_3 * days).to_radians();
	let ecliptic_longitude = mean_longitude
		+ 1.915_f64.to_radians() * mean_anomaly.sin()
		+ 0.020_f64.to_radians() * (2.0 * mean_anomaly).sin();
	above_globe(ecliptic_longitude, 0.0, days)
}

/// The direction from the Earth's middle to the Moon (one unit long, in the same frame as
/// [`surface`]) at `unix_seconds` after 1 January 1970, UTC. A simple version of the Moon's
/// path (its average motion plus its biggest wobbles), good to about a degree: plenty for
/// drawing it in the right place and phase.
pub fn moon_direction(unix_seconds: f64) -> Vector {
	let days = days_since_2000(unix_seconds);
	let mean_longitude = (218.316 + 13.176_396 * days).to_radians();
	let mean_anomaly = (134.963 + 13.064_993 * days).to_radians();
	let from_node = (93.272 + 13.229_350 * days).to_radians();
	let longitude = mean_longitude + 6.289_f64.to_radians() * mean_anomaly.sin();
	let latitude = 5.128_f64.to_radians() * from_node.sin();
	above_globe(longitude, latitude, days)
}

/// Which way the Moon's face is turned, seen from the Earth (each one unit long, in the frame
/// of [`surface`]): its east (where Mare Crisium is), its north, and straight out of the face
/// towards the Earth.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MoonFace {
	east: Vector,
	north: Vector,
	toward_earth: Vector,
}

/// The Moon's face (see [`MoonFace`]) for a Moon in direction `moon` from the Earth, when the
/// Earth has turned `turn` under the stars (see [`star_turn`]). The Moon always turns the same
/// face to the Earth, with its north towards the ecliptic's north pole ([`ECLIPTIC_POLE`]), so
/// that is all it takes. (Its small nods, which let us see a little round its edges over a
/// month, are left out.)
fn moon_face(moon: Vector, turn: f32) -> MoonFace {
	let (right_ascension, declination) = ECLIPTIC_POLE;
	let pole = surface(
		right_ascension.to_radians() - turn,
		declination.to_radians(),
	);
	// The pole's part that is across our line of sight, not along it.
	let north = normalised(plus(pole, scaled(moon, -dot(pole, moon))));
	MoonFace {
		// Looking along `moon` with north up, this is to the right: the Moon's east.
		east: cross(moon, north),
		north,
		toward_earth: scaled(moon, -1.0),
	}
}

/// The middle of cell `(row, column)` of [`MOON_FACE`], as `(east, north)` from -1 to 1 across
/// the face seen straight on.
fn moon_cell_middle(row: usize, column: usize) -> (f32, f32) {
	let cells = MOON_FACE_CELLS as f32;
	let east = -1.0 + (2.0 * column as f32 + 1.0) / cells;
	let north = 1.0 - (2.0 * row as f32 + 1.0) / cells;
	(east, north)
}

/// How sunlit a patch of the Moon looks (0 to 1), where `to_sun` is how much it faces the sun
/// and `to_viewer` how much it faces us (both the cosine of the angle, 1 head-on). The Moon's
/// dusty ground doesn't dim towards the edge the way a smooth ball does: light is scattered
/// back almost evenly, which is why a full Moon looks like a flat disc. This is the usual rule
/// for that ground (Lommel-Seeliger), scaled so a full Moon is 1 all over.
fn moon_shade(to_sun: f32, to_viewer: f32) -> f32 {
	if to_sun <= 0.0 {
		return 0.0;
	}
	(2.0 * to_sun / (to_sun + to_viewer.max(0.0))).min(1.0)
}

/// Days since noon UTC on 1 January 2000, the usual starting point for these formulas.
fn days_since_2000(unix_seconds: f64) -> f64 {
	unix_seconds / 86_400.0 - 10_957.5
}

/// The direction (in the frame of [`surface`]) of something at `longitude` and `latitude`
/// (radians) along the sun's yearly path round the sky (the "ecliptic"), `days` after noon on
/// 1 January 2000: tilted by the Earth's axis, then turned by the Earth's daily spin.
fn above_globe(longitude: f64, latitude: f64, days: f64) -> Vector {
	let axial_tilt = (23.439 - 0.000_000_4 * days).to_radians();
	let (x, y, z) = (
		latitude.cos() * longitude.cos(),
		latitude.cos() * longitude.sin(),
		latitude.sin(),
	);
	// Tilt by the Earth's axis to get the position against the equator.
	let (sin_tilt, cos_tilt) = axial_tilt.sin_cos();
	let (y, z) = (y * cos_tilt - z * sin_tilt, y * sin_tilt + z * cos_tilt);
	let declination = z.clamp(-1.0, 1.0).asin();
	let right_ascension = y.atan2(x);
	let longitude = (right_ascension - sidereal_turn(days)).rem_euclid(std::f64::consts::TAU);
	surface(longitude as f32, declination as f32)
}

/// How far the Earth has turned under the stars `days` after noon on 1 January 2000
/// (Greenwich sidereal time, radians, not wrapped): the right ascension of the stars right
/// above longitude 0.
fn sidereal_turn(days: f64) -> f64 {
	(280.460_618_37 + 360.985_647_366_29 * days).to_radians()
}

/// The same at `unix_seconds` after 1 January 1970, UTC, wrapped to 0 to a full turn.
pub fn star_turn(unix_seconds: f64) -> f32 {
	sidereal_turn(days_since_2000(unix_seconds)).rem_euclid(std::f64::consts::TAU) as f32
}

/// Where the sun and the Moon are, as seen from the Earth's middle, and how far the Earth has
/// turned under the stars (radians, see [`star_turn`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
	pub sun: Vector,
	pub moon: Vector,
	pub stars: f32,
}

/// The sun, the Moon and the stars right now, by the system clock (or at 1 January 1970 without a
/// working clock).
pub fn sky_now() -> Sky {
	let seconds = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0.0, |since| since.as_secs_f64());
	Sky {
		sun: sun_direction(seconds),
		moon: moon_direction(seconds),
		stars: star_turn(seconds),
	}
}

/// A stored place (whole hundredths of a degree, see [`crate::earth_land`]) in degrees.
fn degrees(hundredths: i16) -> f32 {
	f32::from(hundredths) / 100.0
}

/// Whether `(lon, lat)` (degrees) is inside the flat outline `lon_lat` (see
/// [`crate::earth_land`]), treating longitude and latitude as a flat map, the way the map
/// data is drawn. (Counts how many outline edges a line due east from the point crosses: an
/// odd number means inside.)
fn inside(lon_lat: &[i16], lon: f32, lat: f32) -> bool {
	let points = lon_lat.as_chunks::<2>().0;
	let mut inside = false;
	for (i, &[x1, y1]) in points.iter().enumerate() {
		let [x2, y2] = points[(i + 1) % points.len()];
		let (x1, y1, x2, y2) = (degrees(x1), degrees(y1), degrees(x2), degrees(y2));
		if (y1 > lat) != (y2 > lat) && lon < x1 + (lat - y1) / (y2 - y1) * (x2 - x1) {
			inside = !inside;
		}
	}
	inside
}

/// Whether `(lon, lat)` (degrees) is in the shape `outlines` make together, where one inside
/// another cuts a hole (see [`paint_layer`]): it is inside an odd number of them.
fn in_layer(outlines: &[&[i16]], lon: f32, lat: f32) -> bool {
	outlines.iter().filter(|o| inside(o, lon, lat)).count() % 2 == 1
}

/// How much of the ground's color at `(lon, lat)` (degrees) is the sand's, from 0 in green
/// land up to about three quarters in bare desert: what the steps of [`DRY_LAND`] there add
/// up to.
fn dryness(lon: f32, lat: f32) -> f32 {
	let green = DRY_LAND
		.iter()
		.zip(DRY_ALPHAS)
		.filter(|(step, _)| in_layer(step, lon, lat))
		.fold(1.0, |green, (_, alpha)| green * (1.0 - alpha));
	1.0 - green
}

/// Whether the place at `(lon, lat)` (degrees) is land rather than sea.
fn on_land(lon: f32, lat: f32) -> bool {
	LAND.iter().any(|o| inside(o, lon, lat)) && !WATER.iter().any(|o| inside(o, lon, lat))
}

/// The latitude (radians) of the point on the globe in direction `p`.
fn latitude_of(p: Vector) -> f32 {
	p.1.clamp(-1.0, 1.0).asin()
}

/// The longitude (radians) of the point on the globe in direction `p`.
fn longitude_of(p: Vector) -> f32 {
	p.0.atan2(p.2)
}

/// How bright the ground is (0 to 1) where the sun is `facing` (the [`dot`] of the ground's
/// direction with the sun's: 1 overhead, 0 on the horizon, below 0 set): full daylight
/// overhead, dimmer at a slant, then a twilight fade around [`SUNSET`] into the night's
/// [`NIGHT`].
fn brightness(facing: f32) -> f32 {
	let day = DAY_FLOOR + (1.0 - DAY_FLOOR) * facing.max(0.0).powf(DAY_CURVE);
	let light = smoothstep(SUNSET - TWILIGHT_BELOW, SUNSET + TWILIGHT_ABOVE, facing);
	NIGHT + (day - NIGHT) * light
}

/// The layers of darkness that draw day and night, nearest the sun first: for each, the
/// ground it covers (where the sun is `facing` less than its threshold, see [`brightness`])
/// and how see-through it is (0 clear, 1 solid). Laid on top of each other, they leave each
/// band of the globe as bright as [`brightness`] says it should be at the band's middle.
///
/// `night` is how bright the night side is: [`NIGHT`], or more by moonlight (see
/// [`night_light`]). Twilight lifts along with it.
fn shade_layers(night: f32) -> Vec<(f32, f32)> {
	let mut left = 1.0; // how much light gets through the layers so far
	(0..SHADE_LAYERS)
		.map(|k| {
			let angle = SHADE_REACH * (k + 1) as f32 / SHADE_LAYERS as f32;
			let next = SHADE_REACH * (k + 2) as f32 / SHADE_LAYERS as f32;
			let target = if k + 1 == SHADE_LAYERS {
				night
			} else {
				lifted(brightness(((angle + next) / 2.0).cos()), night)
			};
			let alpha = (1.0 - target / left).clamp(0.0, 1.0);
			left *= 1.0 - alpha;
			(angle.cos(), alpha)
		})
		.collect()
}

/// `bright` (a [`brightness`]) with the night lifted from [`NIGHT`] to `night`, and
/// everything between lifted in step, so full daylight stays the same.
fn lifted(bright: f32, night: f32) -> f32 {
	night + (bright - NIGHT) * (1.0 - night) / (1.0 - NIGHT)
}

/// How bright the night side is (like [`NIGHT`]) under the Moon: brighter the fuller it is
/// (by [`MOONLIGHT`] at full Moon). A full Moon is opposite the sun, so it lights the night
/// side; a thinner one lights less of it, and less brightly.
fn night_light(sky: Sky) -> f32 {
	let full = (1.0 - dot(sky.moon, sky.sun)) / 2.0;
	NIGHT + MOONLIGHT * full.powf(1.5)
}

/// A point or direction in 3D: `x` towards longitude 90 degrees east, `y` towards the north
/// pole, `z` towards longitude 0 (all on the equator for `x` and `z`).
type Vector = (f32, f32, f32);

fn dot(a: Vector, b: Vector) -> f32 {
	a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}

fn cross(a: Vector, b: Vector) -> Vector {
	(
		a.1 * b.2 - a.2 * b.1,
		a.2 * b.0 - a.0 * b.2,
		a.0 * b.1 - a.1 * b.0,
	)
}

fn scaled(a: Vector, by: f32) -> Vector {
	(a.0 * by, a.1 * by, a.2 * by)
}

fn plus(a: Vector, b: Vector) -> Vector {
	(a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

fn length(a: Vector) -> f32 {
	dot(a, a).sqrt()
}

/// `a` scaled to one unit long (or left alone if it has no length).
fn normalised(a: Vector) -> Vector {
	let l = length(a);
	if l > f32::EPSILON {
		scaled(a, 1.0 / l)
	} else {
		a
	}
}

/// The point on the globe's surface at `longitude` and `latitude` (radians).
fn surface(longitude: f32, latitude: f32) -> Vector {
	let (sin_lat, cos_lat) = latitude.sin_cos();
	let (sin_lon, cos_lon) = longitude.sin_cos();
	(cos_lat * sin_lon, sin_lat, cos_lat * cos_lon)
}

/// The point on the round globe (see [`FLATTENING`]) for the place at `longitude` and `latitude`
/// (radians) on a map.
///
/// A map's latitude is the angle the ground there faces, not the angle from the Earth's middle.
/// On a ball the two are the same, but the Earth's flattened poles make them differ by up to a
/// tenth of a degree, so the latitude is adjusted to land in the right place once squashed.
fn map_place(longitude: f32, latitude: f32) -> Vector {
	squashed_unit(surface(longitude, latitude))
}

/// `p` squashed from pole to pole like the Earth (see [`FLATTENING`]).
fn squashed(p: Vector) -> Vector {
	(p.0, p.1 * (1.0 - FLATTENING), p.2)
}

/// `p` stretched from pole to pole: the opposite of [`squashed`].
fn stretched(p: Vector) -> Vector {
	(p.0, p.1 / (1.0 - FLATTENING), p.2)
}

/// The direction of [`stretched`] `p` (one unit long).
///
/// For the sun's direction, this is where it is as the round globe sees it (see [`RoundView`]).
/// The flattened ground faces a slightly different way from the round globe's, and stretching the
/// sun's direction allows for that: the line where the sun is exactly on the horizon comes out
/// just right, and anywhere else how much the sun faces the ground is right to within 0.4%.
fn stretched_unit(p: Vector) -> Vector {
	normalised(stretched(p))
}

/// The direction of [`squashed`] `p` (one unit long).
fn squashed_unit(p: Vector) -> Vector {
	normalised(squashed(p))
}

/// One of the camera's views (see [`VIEWS`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
	/// How far north of the equator the camera is (radians; south is negative).
	latitude: f32,
	/// How far the picture is turned (radians, clockwise), so north isn't always straight up.
	roll: f32,
	/// How big the globe is, compared with the camera's glide.
	scale: f32,
	/// How far the globe's middle is from the band's, as shares of its half width and height
	/// (right and down are positive).
	shift: (f32, f32),
}

/// The view at scene time `time` (seconds), for a scene whose first shot shows view number
/// `first_view`, and how dark the picture is (0 to 1): each shot
/// lasts its [`SHOT_LENGTHS`], and the picture fades to black and back over [`VIEW_FADE`] on
/// either side of a change, so the camera never jumps in plain sight.
fn view_at(time: f32, first_view: usize) -> (View, f32) {
	let (shot, into) = shot_at(time);
	let length = shot_length(shot);
	let ending = smoothstep(VIEW_FADE, 0.0, length - into);
	// The very first shot fades in from nothing only after a change, not at the start.
	let starting = if shot >= 1 {
		smoothstep(VIEW_FADE, 0.0, into)
	} else {
		0.0
	};
	let view = VIEWS[(shot + first_view as i64).rem_euclid(VIEWS.len() as i64) as usize];
	(view, ending.max(starting))
}

/// Which shot is showing at scene time `time` (counting from 0 at the start) and how far
/// into it (seconds).
fn shot_at(time: f32) -> (i64, f32) {
	let shots = SHOT_LENGTHS.len() as i64;
	let cycle: f32 = SHOT_LENGTHS.iter().sum::<f32>();
	let laps = (time / cycle).floor();
	let mut into = time - laps * cycle;
	let mut shot = laps as i64 * shots;
	for length in SHOT_LENGTHS {
		if into < length {
			return (shot, into);
		}
		into -= length;
		shot += 1;
	}
	// Only reached when rounding puts `time` a hair past the end of a lap: the next one starts.
	(shot, into.max(0.0))
}

/// How long shot number `shot` lasts (seconds).
fn shot_length(shot: i64) -> f32 {
	SHOT_LENGTHS[shot.rem_euclid(SHOT_LENGTHS.len() as i64) as usize]
}

/// The camera: where it is, which way is right and up in the picture, and how it turns 3D
/// points into screen positions.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Camera {
	/// The direction from the Earth's middle to the camera (one unit long).
	eye: Vector,
	/// Which way is right and up in the picture (one unit long each).
	right: Vector,
	up: Vector,
	/// The same camera as the round globe sees it, for telling which side it sees.
	round: RoundView,
	/// How strongly points are enlarged (pixels per unit, one unit in front of the camera).
	focal: f32,
	/// The same for things infinitely far away (stars, the sun, the Moon). It doesn't change as
	/// the camera glides in and out: coming closer to the Earth makes it look bigger, not the
	/// sky.
	sky_focal: f32,
	/// Where the Earth's middle is on screen (pixels): the band's middle, moved by the view's
	/// [`View::shift`].
	centre_x: f32,
	centre_y: f32,
	/// Half the band's size (pixels).
	half_width: f32,
	half_height: f32,
}

/// How the round globe (the Earth before it is squashed, see [`FLATTENING`]) sees the camera.
///
/// Squashing the globe is the same as leaving it round and stretching everything else the other
/// way. So with the camera's place stretched, the part of the round globe it sees is a plain cap,
/// and squashing that cap gives exactly the part of the real Earth the camera sees.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RoundView {
	/// The direction from the globe's middle to the stretched camera (one unit long).
	eye: Vector,
	/// Which way is right and up, at right angles to `eye` (one unit long each).
	right: Vector,
	up: Vector,
	/// How far towards the camera a point must be (its [`dot`] with `eye`) to be on the visible
	/// side. It isn't 0, because from close by a camera sees a bit less than half a ball.
	horizon: f32,
}

impl RoundView {
	/// For a camera in direction `eye` with `right` to its right (one unit long each).
	fn new(eye: Vector, right: Vector) -> Self {
		let distance = CAMERA_DISTANCE * length(stretched(eye));
		let eye = stretched_unit(eye);
		let right = normalised(plus(right, scaled(eye, -dot(right, eye))));
		RoundView {
			eye,
			right,
			up: cross(eye, right),
			horizon: 1.0 / distance,
		}
	}
}

impl Camera {
	/// The camera in `view` above `longitude` (radians), for a band of the given size and
	/// position, close enough that the globe is `share` of the band's shorter side (before the
	/// view's own [`View::scale`]).
	fn new(
		view: View,
		longitude: f32,
		share: f32,
		left: f32,
		top: f32,
		width: f32,
		height: f32,
	) -> Self {
		let eye = surface(longitude, view.latitude);
		// East is to the right and north up, then both turned by the view's roll.
		let east = normalised(cross((0.0, 1.0, 0.0), eye));
		let north = cross(eye, east);
		let (sin, cos) = view.roll.sin_cos();
		let right = plus(scaled(east, cos), scaled(north, -sin));
		let up = cross(eye, right);
		let share = share * view.scale;
		let enlarge = (CAMERA_DISTANCE * CAMERA_DISTANCE - 1.0).sqrt();
		let radius = share * width.min(height) / 2.0;
		let sky_radius = GLOBE_SHARE * width.min(height) / 2.0;
		Camera {
			eye,
			right,
			up,
			round: RoundView::new(eye, right),
			focal: radius * enlarge,
			sky_focal: sky_radius * enlarge,
			centre_x: left + width / 2.0 * (1.0 + view.shift.0),
			centre_y: top + height / 2.0 * (1.0 + view.shift.1),
			half_width: width / 2.0,
			half_height: height / 2.0,
		}
	}

	/// The size the sun's glow, halo and flash are drawn to (pixels): the globe's radius at
	/// the middle of the camera's glide, so they keep their size as the camera glides.
	fn sky_radius(self) -> f32 {
		self.sky_focal / (CAMERA_DISTANCE * CAMERA_DISTANCE - 1.0).sqrt()
	}

	/// How big the globe is drawn: its radius on screen at the equator (pixels). Towards the
	/// poles it is very slightly less (see [`FLATTENING`] and [`from_globe`]).
	fn screen_radius(self) -> f32 {
		self.focal / (CAMERA_DISTANCE * CAMERA_DISTANCE - 1.0).sqrt()
	}
}

/// Where the point `p` (on or inside the round globe) appears on screen (pixels), once squashed
/// to the Earth's shape (see [`FLATTENING`]). The camera is outside the globe looking at its
/// middle, so every such point is in front of it.
fn project(camera: Camera, p: Vector) -> (f32, f32) {
	let p = squashed(p);
	let depth = CAMERA_DISTANCE - dot(p, camera.eye);
	let x = camera.centre_x + camera.focal * dot(p, camera.right) / depth;
	let y = camera.centre_y - camera.focal * dot(p, camera.up) / depth;
	(x, y)
}

/// The point on the globe's visible edge in the same direction as `p`, seen from the camera:
/// where a hidden point is slid to, so hidden coastline runs along the edge.
fn limb_point(camera: Camera, p: Vector) -> Vector {
	// The part of `p` that is across the view, at right angles to the camera's direction.
	let view = camera.round;
	let across = plus(p, scaled(view.eye, -dot(p, view.eye)));
	let direction = if length(across) > 1e-4 {
		normalised(across)
	} else {
		view.right // straight behind the middle: any direction will do
	};
	let h = view.horizon;
	plus(scaled(view.eye, h), scaled(direction, (1.0 - h * h).sqrt()))
}

/// The angle of a point on the globe's edge round the picture (radians), for following the
/// edge between two hidden points.
fn limb_angle(camera: Camera, p: Vector) -> f32 {
	dot(p, camera.round.up).atan2(dot(p, camera.round.right))
}

/// The point on the globe's edge at `angle` round the picture (see [`limb_angle`]).
fn limb_at(camera: Camera, angle: f32) -> Vector {
	limb_towards(camera, angle.cos(), angle.sin())
}

/// The point on the globe's edge in the direction `across` to the right and `upwards` in the
/// picture (together one unit long).
fn limb_towards(camera: Camera, across: f32, upwards: f32) -> Vector {
	let view = camera.round;
	let h = view.horizon;
	let direction = plus(scaled(view.right, across), scaled(view.up, upwards));
	plus(scaled(view.eye, h), scaled(direction, (1.0 - h * h).sqrt()))
}

/// A visible stretch of an outline: from where it comes into view over the globe's edge
/// (`enters`, an angle round the edge, see [`limb_angle`]) to where it goes out of view again
/// (`leaves`). `points` starts and ends with those two crossing points.
struct Stretch {
	points: Vec<Vector>,
	enters: f32,
	leaves: f32,
}

/// One outline of the map, placed on the globe. The camera moves round it, but the outline
/// itself never changes, so this is worked out once and kept (see [`globe_map`]).
struct Outline {
	/// Its points, on the globe's surface (one unit from the Earth's middle).
	points: Vec<Vector>,
	/// Which way round it goes (see [`goes_anticlockwise`]).
	anticlockwise: bool,
}

impl Outline {
	/// The outline `lon_lat` (flat longitude, latitude pairs in hundredths of a degree, see
	/// [`crate::earth_land`]), or `None` if it encloses nothing.
	///
	/// An outline that only runs out and back along a line (the map has a few such slivers)
	/// encloses nothing, and has no way round to keep its inside on the inside, so it is
	/// skipped: where the globe's edge cut it, it could otherwise be joined the long way round
	/// the edge and cover the whole globe for a moment.
	fn new(lon_lat: &[i16]) -> Option<Self> {
		let pairs = lon_lat.as_chunks::<2>().0;
		if signed_area(pairs) == 0.0 {
			return None;
		}
		Some(Self {
			points: pairs
				.iter()
				.map(|&[lon, lat]| map_place(degrees(lon).to_radians(), degrees(lat).to_radians()))
				.collect(),
			anticlockwise: goes_anticlockwise(pairs),
		})
	}
}

/// Every layer of the map (see [`crate::earth_land`]), placed on the globe.
struct GlobeMap {
	land: Vec<Outline>,
	water: Vec<Outline>,
	ice: Vec<Outline>,
	/// The dry land's steps, greenest first (see [`DRY_LAND`]).
	dry_land: [Vec<Outline>; 3],
	snow: Vec<Outline>,
	shelf: Vec<Outline>,
	/// The deep sea, then its deepest parts.
	sea_depths: [Vec<Outline>; 2],
	/// The land's height bands, lowest first (see [`RELIEF`]).
	relief: [Vec<Outline>; 3],
}

/// The map placed on the globe, worked out the first time it is needed, then kept, so each
/// frame only has to work out where the camera sees it (see [`outline_points`]).
fn globe_map() -> &'static GlobeMap {
	static MAP: OnceLock<GlobeMap> = OnceLock::new();
	MAP.get_or_init(|| {
		let place = |outlines: &[&[i16]]| -> Vec<Outline> {
			outlines.iter().filter_map(|o| Outline::new(o)).collect()
		};
		GlobeMap {
			land: place(LAND),
			water: place(WATER),
			ice: place(ICE),
			dry_land: DRY_LAND.map(place),
			snow: place(SNOW),
			shelf: place(SHELF),
			sea_depths: [DEEP_SEA, DEEPEST_SEA].map(place),
			relief: RELIEF.map(place),
		}
	})
}

/// `outline` as seen by `camera`, cut to the side of the globe facing it, as one or more
/// shapes to fill. `None` if none of it is visible.
///
/// An outline that goes behind the globe is cut into visible stretches, joined along the
/// globe's edge. Two rules make the joins right:
/// - They go round the edge the same way round as the outline goes round its land (see
///   [`goes_anticlockwise`]), which keeps the land on the inside. The hidden part of an
///   outline can wrap right round the back of the globe (from East Asia, the Americas do), so
///   where it slides along the edge is no guide.
/// - Where a stretch leaves, the join runs to the nearest place round the edge (that way
///   round) where a stretch enters, which isn't always the next stretch along the outline. So
///   one outline can make several separate shapes: the visible bits of a continent whose coast
///   dips behind the globe here and there.
fn outline_points(camera: Camera, outline: &Outline) -> Option<Vec<Vec<Point<Pixels>>>> {
	let points = &outline.points;
	let anticlockwise = outline.anticlockwise;
	let h = camera.round.horizon;
	let eye = camera.round.eye;
	let shows = |p: Vector| dot(p, eye) >= h;
	if !points.iter().any(|&p| shows(p)) {
		return None;
	}
	let count = points.len();
	// Start just before the outline comes into view, so every stretch is walked whole. An
	// outline that never goes out of view is drawn as it is.
	let Some(start) = (0..count).find(|&i| !shows(points[i]) && shows(points[(i + 1) % count]))
	else {
		return Some(vec![projected(camera, points)]);
	};
	let mut stretches: Vec<Stretch> = Vec::new();
	let mut current: Option<Stretch> = None;
	for step in 0..count {
		let p = points[(start + step) % count];
		let next = points[(start + step + 1) % count];
		if shows(p)
			&& let Some(stretch) = current.as_mut()
		{
			stretch.points.push(p);
		}
		if shows(p) == shows(next) {
			continue;
		}
		// The outline crosses the edge between these two points: find where.
		let (here, there) = (dot(p, eye), dot(next, eye));
		let t = (h - here) / (there - here);
		let crossing = limb_point(camera, plus(scaled(p, 1.0 - t), scaled(next, t)));
		let angle = limb_angle(camera, crossing);
		if shows(p) {
			if let Some(mut stretch) = current.take() {
				stretch.points.push(crossing);
				stretch.leaves = angle;
				stretches.push(stretch);
			}
		} else {
			current = Some(Stretch {
				points: vec![crossing],
				enters: angle,
				leaves: angle,
			});
		}
	}
	// For each stretch, the one whose start is nearest round the edge from its end.
	let joins: Vec<usize> = stretches
		.iter()
		.map(|stretch| {
			(0..stretches.len())
				.min_by(|&a, &b| {
					let to_a = edge_turn(stretch.leaves, stretches[a].enters, anticlockwise);
					let to_b = edge_turn(stretch.leaves, stretches[b].enters, anticlockwise);
					to_a.abs().total_cmp(&to_b.abs())
				})
				.expect("an outline that goes out of view comes back into view")
		})
		.collect();
	let mut used = vec![false; stretches.len()];
	let mut shapes = Vec::new();
	for first in 0..stretches.len() {
		let mut shape: Vec<Vector> = Vec::new();
		let mut at = first;
		while !used[at] {
			used[at] = true;
			let stretch = &stretches[at];
			shape.extend(&stretch.points);
			let to = joins[at];
			along_edge(
				camera,
				stretch.leaves,
				stretches[to].enters,
				anticlockwise,
				&mut shape,
			);
			at = to;
		}
		if !shape.is_empty() {
			shapes.push(projected(camera, &shape));
		}
	}
	Some(shapes)
}

/// Where the points `points` on the globe appear on screen.
fn projected(camera: Camera, points: &[Vector]) -> Vec<Point<Pixels>> {
	points
		.iter()
		.map(|&p| {
			let (x, y) = project(camera, p);
			point(px(x), px(y))
		})
		.collect()
}

/// How far round the globe's edge (radians) it is from angle `from` to angle `to` (see
/// [`limb_angle`]), going anticlockwise on screen (a positive turn) or clockwise (negative).
fn edge_turn(from: f32, to: f32, anticlockwise: bool) -> f32 {
	if anticlockwise {
		(to - from).rem_euclid(TAU)
	} else {
		-(from - to).rem_euclid(TAU)
	}
}

/// Add points (to `seen`) along the globe's edge from angle `from` to angle `to` (see
/// [`limb_angle`]), about [`ARC_STEP`] apart, going anticlockwise on screen or clockwise.
fn along_edge(camera: Camera, from: f32, to: f32, anticlockwise: bool, seen: &mut Vec<Vector>) {
	let turn = edge_turn(from, to, anticlockwise);
	let steps = (turn.abs() / ARC_STEP) as usize;
	for step in 1..=steps {
		let angle = from + turn * step as f32 / (steps + 1) as f32;
		seen.push(limb_at(camera, angle));
	}
}

/// Whether the outline `pairs` (longitude, latitude) goes anticlockwise round the shape it
/// encloses on the flat map, with east to the right and north up (the same way round as it
/// looks on the globe from outside): its [`signed_area`] is positive.
fn goes_anticlockwise(pairs: &[[i16; 2]]) -> bool {
	signed_area(pairs) > 0.0
}

/// Twice the area the outline `pairs` (longitude, latitude) encloses on the flat map, by the
/// "shoelace" sum: positive if it goes anticlockwise, negative if clockwise, and exactly 0 for
/// an outline that only runs out and back along a line (whole numbers, so no rounding).
fn signed_area(pairs: &[[i16; 2]]) -> f64 {
	let mut twice_area = 0.0_f64;
	for (i, &[x1, y1]) in pairs.iter().enumerate() {
		let [x2, y2] = pairs[(i + 1) % pairs.len()];
		twice_area += f64::from(x1) * f64::from(y2) - f64::from(x2) * f64::from(y1);
	}
	twice_area
}

/// The part of the visible globe where the sun is `facing` less than `threshold` (see
/// [`brightness`]): ground further from the point under the sun than a given angle.
#[derive(Debug, PartialEq)]
enum Shade {
	/// None of the visible globe.
	Nothing,
	/// All of it.
	Disc,
	/// The inside of this outline.
	Inside(Vec<Point<Pixels>>),
	/// All of the globe except the inside of this outline.
	Outside(Vec<Point<Pixels>>),
}

/// Where on screen the sun is `facing` the ground less than `threshold`, for the sun in
/// direction `sun` (see [`Shade`]).
///
/// The edge of that ground is a circle round the globe. The camera sees all of it, none of it,
/// or one stretch of it (a circle crosses the globe's visible edge at most twice). In the last
/// case the shape is that stretch, closed off along the globe's edge on whichever side is
/// darker.
fn shade_shape(camera: Camera, sun: Vector, threshold: f32) -> Shade {
	let h = camera.round.horizon;
	let eye = camera.round.eye;
	let ring = (1.0 - threshold * threshold).max(0.0).sqrt();
	// Two directions at right angles to the sun, to walk round the circle with.
	let helper = if sun.1.abs() < 0.9 {
		(0.0, 1.0, 0.0)
	} else {
		(1.0, 0.0, 0.0)
	};
	let u = normalised(cross(sun, helper));
	let v = cross(sun, u);
	let circle = |angle: f32| {
		plus(
			scaled(sun, threshold),
			plus(scaled(u, ring * angle.cos()), scaled(v, ring * angle.sin())),
		)
	};
	let to_screen = |p: Vector| {
		let (x, y) = project(camera, p);
		point(px(x), px(y))
	};
	// How far towards the camera the circle's point at angle `a` is:
	// `base + sway * cos(a - middle)`.
	let base = threshold * dot(sun, eye);
	let (ue, ve) = (dot(u, eye), dot(v, eye));
	let sway = ring * (ue * ue + ve * ve).sqrt();
	let middle = ve.atan2(ue);
	let under_camera_dark = dot(eye, sun) < threshold;
	let cut = if sway > 1e-6 {
		(h - base) / sway
	} else if base >= h {
		-2.0
	} else {
		2.0
	};
	if cut >= 1.0 {
		// The circle is all out of sight: the visible globe is all on one side of it.
		return if under_camera_dark {
			Shade::Disc
		} else {
			Shade::Nothing
		};
	}
	if cut <= -1.0 {
		// The circle is all in sight, so it rings the smaller side, which faces the camera:
		// the dark side when it is past the sunset line, otherwise the light side.
		let outline = (0..EDGE_POINTS)
			.map(|i| to_screen(circle(TAU * i as f32 / EDGE_POINTS as f32)))
			.collect();
		return if threshold < 0.0 {
			Shade::Inside(outline)
		} else {
			Shade::Outside(outline)
		};
	}
	// One stretch is in sight: walk it, then back along the globe's edge on the dark side.
	let half = cut.acos();
	let mut points: Vec<Vector> = (0..=EDGE_POINTS)
		.map(|i| circle(middle - half + 2.0 * half * i as f32 / EDGE_POINTS as f32))
		.collect();
	let from = limb_angle(camera, circle(middle + half));
	let to = limb_angle(camera, circle(middle - half));
	let forward = (to - from).rem_euclid(TAU);
	let turn = if dot(limb_at(camera, from + forward / 2.0), sun) < threshold {
		forward
	} else {
		forward - TAU
	};
	let steps = (turn.abs() / ARC_STEP).ceil().max(1.0) as usize;
	points.extend((1..steps).map(|s| limb_at(camera, from + turn * s as f32 / steps as f32)));
	Shade::Inside(points.into_iter().map(to_screen).collect())
}

/// The globe's outline on screen, as a polygon.
fn disc_outline(camera: Camera) -> Vec<Point<Pixels>> {
	ring(camera, 1.0)
}

/// The outlines that fill `shade` on the globe whose outline is `disc`: its outer outline, then
/// the hole in it, if it has one.
fn shade_outlines(shade: Shade, disc: &[Point<Pixels>]) -> Vec<Vec<Point<Pixels>>> {
	match shade {
		Shade::Nothing => Vec::new(),
		Shade::Disc => vec![disc.to_vec()],
		Shade::Inside(outline) => vec![outline],
		Shade::Outside(outline) => vec![disc.to_vec(), outline],
	}
}

/// The part of the globe in `wide` but not in `narrow`, a shade lying inside it, or `None` if
/// that is nothing.
///
/// Both often run along the globe's edge, where they must cancel out exactly: many bands are
/// painted on top of each other, so even a faint leftover adds up to a bright line. So `wide`'s
/// outlines go round one way and `narrow`'s the other, and the "non-zero" rule subtracts one
/// from the other. ("Even-odd" leaves the half-covered pixels along a shared edge filled.)
fn band_path(wide: Shade, narrow: Shade, disc: &[Point<Pixels>]) -> Option<Path> {
	let mut outlines = Vec::new();
	for (shade, adds) in [(wide, true), (narrow, false)] {
		let has_hole = matches!(shade, Shade::Outside(_));
		for (k, mut outline) in shade_outlines(shade, disc).into_iter().enumerate() {
			// A shade's second outline is a hole in it, so it counts the other way.
			let clockwise = adds != (has_hole && k == 1);
			if (turning(&outline) > 0.0) != clockwise {
				outline.reverse();
			}
			outlines.push(outline);
		}
	}
	let outlines: Vec<&[Point<Pixels>]> = outlines.iter().map(Vec::as_slice).collect();
	fill_path_by(&outlines, FillRule::NonZero)
}

/// Which way `outline` goes round: above 0 for clockwise on screen, below 0 for the other way.
/// (It is twice the area inside.)
fn turning(outline: &[Point<Pixels>]) -> f32 {
	let next = outline.iter().cycle().skip(1);
	outline
		.iter()
		.zip(next)
		.map(|(a, b)| f32::from(a.x) * f32::from(b.y) - f32::from(b.x) * f32::from(a.y))
		.sum()
}

/// Paint day and night over the globe: [`shade_layers`] in the night color, the night as
/// bright as `night` (see [`night_light`]).
///
/// The layers are too faint to paint one by one: the screen only has 256 steps of brightness,
/// and on dark ground each layer would change less than one, so it would be rounded away and
/// the night would stay too bright. So every [`SHADE_GROUP`] of them are painted together, as
/// bands side by side that are each as dark as the group's layers covering them add up to.
fn paint_shade(camera: Camera, sun: Vector, night: f32, colors: EarthColors, window: &mut Window) {
	let color = colors.night();
	let disc = disc_outline(camera);
	for group in shade_layers(night).chunks(SHADE_GROUP) {
		for (k, alpha) in group_opacity(group).into_iter().enumerate() {
			let wide = shade_shape(camera, sun, group[k].0);
			let narrow = match group.get(k + 1) {
				Some(&(threshold, _)) => shade_shape(camera, sun, threshold),
				None => Shade::Nothing,
			};
			if let Some(path) = band_path(wide, narrow, &disc) {
				window.paint_path(path, color.opacity(alpha));
			}
		}
	}
}

/// How solid (0 clear, 1 solid) the first layer of `group` is, then the first two on top of each
/// other, and so on, up to all of them. Each layer has where it starts and its own opacity (see
/// [`shade_layers`] and [`haze_layers`]).
fn group_opacity(group: &[(f32, f32)]) -> Vec<f32> {
	let mut left = 1.0; // how much light gets through the layers so far
	group
		.iter()
		.map(|&(_, alpha)| {
			left *= 1.0 - alpha;
			1.0 - left
		})
		.collect()
}

/// Paint the warm glow along the twilight, where the ground sees the sun low and red: in
/// [`GLOW_BANDS`] bands across [`GLOW_REACH`], strongest in the middle.
fn paint_twilight_glow(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let color = colors.sunset();
	let disc = disc_outline(camera);
	let (from, to) = GLOW_REACH;
	let edge = |band: usize| SUNSET + from + (to - from) * band as f32 / GLOW_BANDS as f32;
	for band in 0..GLOW_BANDS {
		let wide = shade_shape(camera, sun, edge(band + 1));
		let narrow = shade_shape(camera, sun, edge(band));
		let middle = (band as f32 + 0.5) / GLOW_BANDS as f32;
		let alpha = GLOW_ALPHA * (std::f32::consts::PI * middle).sin();
		if let Some(path) = band_path(wide, narrow, &disc) {
			window.paint_path(path, color.opacity(alpha));
		}
	}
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

/// A town of [`TOWNS`] as the camera sees it: where on screen (pixels), and how much its light
/// shows (0 to 1), fading in through twilight and out towards the globe's edge.
#[derive(Clone, Copy)]
struct SeenTown {
	x: f32,
	y: f32,
	shows: f32,
}

/// Every town as the camera sees it, in the order of [`TOWNS`]: `None` for those in daylight,
/// behind the globe, or so far outside the picture (`bounds`) that none of their light
/// reaches into it (see [`TOWN_MARGIN`]).
fn seen_towns(camera: Camera, sun: Vector, bounds: Bounds<Pixels>) -> Vec<Option<SeenTown>> {
	let h = camera.round.horizon;
	let in_reach = bounds.dilate(px(TOWN_MARGIN * degree_pixels(camera)));
	town_places()
		.iter()
		.map(|&place| {
			let shows = smoothstep(h, h + 0.12, dot(place, camera.round.eye))
				* smoothstep(SUNSET + 0.02, SUNSET - 0.12, dot(place, sun));
			if shows <= 0.0 {
				return None;
			}
			let (x, y) = project(camera, place);
			in_reach
				.contains(&point(px(x), px(y)))
				.then_some(SeenTown { x, y, shows })
		})
		.collect()
}

/// How many pixels a degree of the ground is in the middle of the globe.
fn degree_pixels(camera: Camera) -> f32 {
	camera.screen_radius() * 1f32.to_radians()
}

/// Paint the threads of light joining the `towns` (see [`THREADS`]) into a web: thin
/// lines, brighter the brighter the way between the towns is. Threads of about the same
/// opacity are drawn together as one shape, as thousands of single ones would be slow.
fn paint_threads(
	camera: Camera,
	towns: &[Option<SeenTown>],
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let true_width = THREAD_WIDTH * degree_pixels(camera);
	let width = true_width.max(THREAD_MIN_WIDTH);
	// On a small globe the threads are drawn wider than they are, so they are drawn fainter to
	// match, or they would outshine the cities.
	let thinned = true_width / width;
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
		let alpha = thread_opacity(f32::from(lit) / 100.0) * a.shows.min(b.shows);
		let Some(shade) = thread_shade(alpha) else {
			continue;
		};
		let path = shades[shade].get_or_insert_with(filled);
		add_line(path, (a.x, a.y), (b.x, b.y), width);
	}
	for (shade, path) in shades.into_iter().enumerate() {
		// Building only fails for a broken shape; then there's nothing to draw.
		if let Some(path) = path.and_then(|path| path.build().ok()) {
			let alpha = (shade_opacity(shade) * thinned * exposure).min(1.0);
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
	camera: Camera,
	towns: &[Option<SeenTown>],
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let degree = degree_pixels(camera);
	let mut shades: [Vec<[Point<Pixels>; DOT_POINTS]>; TOWN_SHADES] = Default::default();
	for (&[_, _, brightness], town) in TOWNS.iter().zip(towns) {
		let Some(SeenTown { x, y, shows }) = *town else {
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
	camera: Camera,
	towns: &[Option<SeenTown>],
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let degree = degree_pixels(camera);
	for (&[_, _, brightness], town) in TOWNS.iter().zip(towns) {
		let Some(SeenTown { x, y, shows }) = *town else {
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

/// The outline of a round dot `diameter` pixels wide around `(x, y)`.
fn dot_outline(x: f32, y: f32, diameter: f32) -> [Point<Pixels>; DOT_POINTS] {
	round_outline(x, y, diameter)
}

/// The outline, with `POINTS` corners, of a circle `diameter` pixels wide around `(x, y)`.
fn round_outline<const POINTS: usize>(x: f32, y: f32, diameter: f32) -> [Point<Pixels>; POINTS] {
	let radius = diameter / 2.0;
	std::array::from_fn(|k| {
		let (sin, cos) = (std::f32::consts::TAU * k as f32 / POINTS as f32).sin_cos();
		point(px(x + radius * cos), px(y + radius * sin))
	})
}

/// How opaque a town is drawn, from its brightness (0 to 1): faint towns barely show, and
/// opacity climbs steeply towards the brightest.
fn town_opacity(brightness: f32) -> f32 {
	TOWN_FAINTEST + (1.0 - TOWN_FAINTEST) * brightness * brightness
}

/// The square around a circle `diameter` pixels wide centred on `(x, y)`.
fn circle(x: f32, y: f32, diameter: f32) -> Bounds<Pixels> {
	let radius = diameter / 2.0;
	Bounds::new(
		point(px(x - radius), px(y - radius)),
		size(px(diameter), px(diameter)),
	)
}

/// Where something infinitely far away in `direction` (a star, the sun, the Moon) appears on
/// screen (pixels), or `None` if it is behind the camera.
fn project_far(camera: Camera, direction: Vector) -> Option<(f32, f32)> {
	let ahead = -dot(direction, camera.eye);
	if ahead <= 1e-3 {
		return None;
	}
	let x = camera.centre_x + camera.sky_focal * dot(direction, camera.right) / ahead;
	let y = camera.centre_y - camera.sky_focal * dot(direction, camera.up) / ahead;
	Some((x, y))
}

/// How far `(x, y)` is from the middle of the globe on screen, as a share of the way to the
/// globe's edge in that direction (so below 1 is in front of the globe).
fn from_globe(camera: Camera, x: f32, y: f32) -> f32 {
	let from_middle = |x: f32, y: f32| (x - camera.centre_x).hypot(y - camera.centre_y);
	let distance = from_middle(x, y);
	if distance < 1e-3 {
		return 0.0;
	}
	let (across, upwards) = (
		(x - camera.centre_x) / distance,
		(camera.centre_y - y) / distance,
	);
	let (edge_x, edge_y) = project(camera, limb_towards(camera, across, upwards));
	distance / from_middle(edge_x, edge_y)
}

/// The direction (in the frame of [`surface`]) of `star` (`[right ascension, declination,
/// magnitude, color index]`, see [`BRIGHT_STARS`]) when the Earth has turned `turn` under the stars (see
/// [`star_turn`]): a star is right above the longitude that is its right ascension minus
/// the turn, at the latitude that is its declination.
fn star_direction(star: [i16; 4], turn: f32) -> Vector {
	let right_ascension = degrees(star[0]).to_radians();
	surface(right_ascension - turn, degrees(star[1]).to_radians())
}

/// Every star's direction before the Earth has turned at all (see [`star_direction`]), worked
/// out once, so each frame only has to turn them (see [`turned`]).
fn star_directions() -> &'static [Vector] {
	static DIRECTIONS: OnceLock<Vec<Vector>> = OnceLock::new();
	DIRECTIONS.get_or_init(|| {
		BRIGHT_STARS
			.iter()
			.map(|&star| star_direction(star, 0.0))
			.collect()
	})
}

/// `direction` (a star's, see [`star_directions`]) after the Earth has turned under the stars
/// by the angle whose sine and cosine are `spin`: the same as [`star_direction`] with that
/// turn, but with the sine and cosine worked out once for all the stars, not for each.
fn turned(direction: Vector, spin: (f32, f32)) -> Vector {
	let (sin, cos) = spin;
	let (x, y, z) = direction;
	(x * cos - z * sin, y, z * cos + x * sin)
}

/// How much light a star of magnitude `magnitude` gives, as a share of a star of magnitude
/// [`STAR_FULL`]: each magnitude is about 2.5 times less light, so 5 magnitudes are exactly
/// 100 times less.
fn star_light(magnitude: f32) -> f32 {
	10f32.powf(-0.4 * (magnitude - STAR_FULL))
}

/// The dot that shows `light` (see [`star_light`]) truly on screen, as `(diameter, opacity)`:
/// up to full light, a [`STAR_SIZE`] dot just opaque enough to give that share of light (see
/// [`SCREEN_GAMMA`]); beyond it, a fully opaque dot whose area grows with the extra light.
fn star_look(light: f32) -> (f32, f32) {
	if light <= 1.0 {
		(STAR_SIZE, light.max(0.0).powf(1.0 / SCREEN_GAMMA))
	} else {
		(STAR_SIZE * light.sqrt(), 1.0)
	}
}

/// The real color of a star with color index `b_minus_v` (B-V: how much fainter it is in blue
/// light than in yellow-green; about -0.3 for the hottest, bluest stars, 0.65 for the Sun and
/// 2 for the coolest, reddest ones), as a screen shows it.
///
/// Three steps: the color index gives the star's surface temperature (Ballesteros' formula);
/// the temperature gives the color of something glowing that hot (the Planckian locus, in
/// Kim et al.'s approximation, as CIE x and y); and that color is turned into the sRGB a
/// screen uses, scaled so its brightest part is full. Like the real sky, the colors are pale:
/// blue-white, white, warm white, and orange only for the coolest stars.
fn star_color(b_minus_v: f32) -> Hsla {
	// Worked out in f64, which keeps the formulas' published numbers exact.
	let bv = f64::from(b_minus_v.clamp(-0.4, 2.0));
	let kelvin = 4600.0 * (1.0 / (0.92 * bv + 1.7) + 1.0 / (0.92 * bv + 0.62));
	let t = kelvin.clamp(1667.0, 25_000.0);
	let x = if t < 4000.0 {
		-0.266_123_9e9 / t.powi(3) - 0.234_358_9e6 / t.powi(2) + 0.877_695_6e3 / t + 0.179_910
	} else {
		-3.025_846_9e9 / t.powi(3) + 2.107_037_9e6 / t.powi(2) + 0.222_634_7e3 / t + 0.240_390
	};
	let y = if t < 2222.0 {
		-1.106_381_4 * x.powi(3) - 1.348_110_2 * x.powi(2) + 2.185_558_32 * x - 0.202_196_83
	} else if t < 4000.0 {
		-0.954_947_6 * x.powi(3) - 1.374_185_93 * x.powi(2) + 2.091_370_15 * x - 0.167_488_67
	} else {
		3.081_758 * x.powi(3) - 5.873_386_7 * x.powi(2) + 3.751_129_97 * x - 0.370_014_83
	};
	// The color at full brightness (Y = 1), then in the screen's (linear) red, green and blue.
	let (cx, cz) = (x / y, (1.0 - x - y) / y);
	let red = 3.2406 * cx - 1.5372 - 0.4986 * cz;
	let green = -0.9689 * cx + 1.8758 + 0.0415 * cz;
	let blue = 0.0557 * cx - 0.2040 + 1.0570 * cz;
	let brightest = red.max(green).max(blue).max(1e-6);
	// The screen's brightness curve (sRGB gamma).
	let encode = |linear: f64| {
		let c = (linear / brightest).clamp(0.0, 1.0);
		if c <= 0.003_130_8 {
			12.92 * c
		} else {
			1.055 * c.powf(1.0 / 2.4) - 0.055
		}
	};
	gpui::Rgba {
		r: encode(red) as f32,
		g: encode(green) as f32,
		b: encode(blue) as f32,
		a: 1.0,
	}
	.into()
}

/// The real color of every star in [`BRIGHT_STARS`] (see [`star_color`]), worked out once.
fn star_colors() -> &'static [Hsla] {
	static COLORS: OnceLock<Vec<Hsla>> = OnceLock::new();
	COLORS.get_or_init(|| {
		BRIGHT_STARS
			.iter()
			.map(|star| star_color(f32::from(star[3]) / 100.0))
			.collect()
	})
}

/// Whether something drawn at `(x, y)` whose light reaches `reach` pixels from there is wholly
/// behind the globe, so drawing it would be wasted (the globe is painted over it anyway).
/// Anything even partly beside the globe is drawn, and the globe's edge cuts it off exactly
/// where it goes behind.
fn hidden_by_globe(camera: Camera, x: f32, y: f32, reach: f32) -> bool {
	from_globe(camera, x, y) + reach / camera.screen_radius() < 1.0
}

/// Paint the real stars (see [`BRIGHT_STARS`]), in their places for the Earth's `turn` under
/// them (see [`star_turn`]), in their real colors (see [`star_color`]), each giving its true
/// share of light (see [`star_look`]), more or less with the camera's `exposure`. They are painted before the globe, which covers the ones behind it right up to
/// its edge. Stars outside the picture (`bounds`) are skipped.
///
/// Like the towns' dots, they are paths, so they aren't moved to whole pixels (see
/// [`paint_towns`]). Each has a color of its own, so each is a shape of its own.
fn paint_stars(
	bounds: Bounds<Pixels>,
	camera: Camera,
	turn: f32,
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let spin = turn.sin_cos();
	let stars = BRIGHT_STARS
		.iter()
		.zip(star_colors())
		.zip(star_directions());
	for ((&star, &real), &home) in stars {
		let Some((x, y)) = project_far(camera, turned(home, spin)) else {
			continue;
		};
		let light = star_light(f32::from(star[2]) / 100.0) * exposure;
		let (diameter, alpha) = star_look(light);
		let in_picture = bounds.dilate(px(diameter)).contains(&point(px(x), px(y)));
		if !in_picture || hidden_by_globe(camera, x, y, diameter) {
			continue;
		}
		if let Some(path) = fill_path(&[&dot_outline(x, y, diameter)]) {
			window.paint_path(path, colors.star(real).opacity(alpha));
		}
	}
}

/// Paint the Moon, if it is in view and not behind the globe: its real near side from NASA's
/// map (see [`crate::earth_moon`]), the dark seas and bright highlands, as one small soft dot
/// per cell of [`MOON_FACE`], turned the way the Moon's north is in the picture. Each dot is
/// lit by the real sun (see [`moon_shade`]), so the phase, its curved shadow line and the
/// ball's roundness all come from the light, and the night side keeps a faint earthshine.
///
/// The dots are about a pixel wide, so they are paths, which aren't moved to whole pixels (see
/// [`paint_towns`]). A solid disc under them keeps stars from showing through.
fn paint_moon(camera: Camera, sky: Sky, colors: EarthColors, window: &mut Window) {
	let Some((x, y, radius)) = moon_on_screen(camera, sky.moon) else {
		return;
	};
	let face = moon_face(sky.moon, sky.stars);
	// How full the Earth looks from the Moon: full when the Moon is new.
	let earthshine = EARTHSHINE * (1.0 + dot(sky.moon, sky.sun)) / 2.0;
	// Which way the Moon's east and north point on screen (pixels per Moon radius).
	let on_screen = |v: Vector| (dot(v, camera.right), -dot(v, camera.up));
	let (east, north) = (on_screen(face.east), on_screen(face.north));
	let diameter = 2.0 * radius / MOON_FACE_CELLS as f32 * MOON_DOT_OVERLAP;
	let (space, ground) = (colors.space(), colors.moon());
	if let Some(path) = fill_path(&[&round_outline::<MOON_POINTS>(x, y, 2.0 * radius)]) {
		window.paint_path(path, space);
	}
	for (row, cells) in MOON_FACE.iter().enumerate() {
		for (column, &albedo) in cells.iter().enumerate() {
			if albedo == 0 {
				continue;
			}
			let (e, n) = moon_cell_middle(row, column);
			let out = (1.0 - e * e - n * n).max(0.0).sqrt();
			let normal = plus(
				plus(scaled(face.east, e), scaled(face.north, n)),
				scaled(face.toward_earth, out),
			);
			let light = (moon_shade(dot(normal, sky.sun), out) + earthshine).min(1.0);
			let color = mix(space, ground, f32::from(albedo) / 255.0 * light);
			let (cx, cy) = (
				x + radius * (e * east.0 + n * north.0),
				y + radius * (e * east.1 + n * north.1),
			);
			if let Some(path) = fill_path(&[&dot_outline(cx, cy, diameter)]) {
				window.paint_path(path, color);
			}
		}
	}
}

/// Where the Moon in direction `moon` is on screen and its radius, as `(x, y, radius)` (pixels),
/// or `None` if it is behind the camera or wholly behind the globe. While it is only partly
/// behind, it is drawn whole and the globe, painted later, covers its part of it.
fn moon_on_screen(camera: Camera, moon: Vector) -> Option<(f32, f32, f32)> {
	let (x, y) = project_far(camera, moon)?;
	let radius = (camera.sky_focal * MOON_RADIUS * MOON_SCALE).max(2.0);
	// A pixel more, for the soft edge.
	(!hidden_by_globe(camera, x, y, radius + 1.0)).then_some((x, y, radius))
}

/// Paint the sun, if it is in view: a pale, hot disc in a soft blur, inside a warm orange,
/// layered halo. It is drawn before the globe, so the globe hides it when it is behind;
/// [`paint_sun_spill`] adds the part of the halo that spills over the globe.
fn paint_sun(camera: Camera, sky: Sky, colors: EarthColors, window: &mut Window) {
	let Some((x, y)) = project_far(camera, sky.sun) else {
		return;
	};
	let radius = camera.sky_radius();
	let color = colors.sun_glow();
	let disc_color = sun_disc_color(color);
	paint_sun_halo(window, x, y, radius, color, 1.0 - sun_spill(camera, x, y));
	let blur = mix(color, disc_color, 0.5).opacity(SUN_BLUR_ALPHA);
	glow(window, x, y, SUN_BLUR * radius, blur);
	glow(window, x, y, SUN_CORE * radius, disc_color);
	let disc = SUN_DISC * radius;
	window.paint_quad(fill(circle(x, y, disc), disc_color).corner_radii(px(disc / 2.0)));
}

/// The color of the sun's disc and core: the halo's color paled towards white, as it burns
/// out, while the halo round it keeps the sun's full warm color.
fn sun_disc_color(color: Hsla) -> Hsla {
	mix(color, hsla(0.0, 0.0, 1.0, 1.0), SUN_DISC_WHITE)
}

/// Paint the sun's layered halo (see [`SUN_HALO`]) round `(x, y)`, `radius` being the
/// globe's radius it is sized to, as visible as `strength` (0 to 1) of its full brightness.
fn paint_sun_halo(window: &mut Window, x: f32, y: f32, radius: f32, color: Hsla, strength: f32) {
	if strength <= 0.0 {
		return;
	}
	for (size, alpha) in SUN_HALO {
		glow(window, x, y, size * radius, color.opacity(alpha * strength));
	}
}

/// How much of the sun's halo to draw over the globe, for a sun at `(x, y)` on screen: up
/// to [`SUN_SPILL`] while the sun is in sight, fading out as it goes behind the globe's edge,
/// so a hidden sun doesn't light up the Earth.
fn sun_spill(camera: Camera, x: f32, y: f32) -> f32 {
	SUN_SPILL * smoothstep(0.97, 1.0, from_globe(camera, x, y))
}

/// Paint the part of the sun's halo that spills over the globe (see [`sun_spill`]). Drawn
/// after the globe, like a camera's glare, which lies on top of everything in the picture.
fn paint_sun_spill(camera: Camera, sky: Sky, colors: EarthColors, window: &mut Window) {
	let Some((x, y)) = project_far(camera, sky.sun) else {
		return;
	};
	let strength = sun_spill(camera, x, y);
	paint_sun_halo(
		window,
		x,
		y,
		camera.sky_radius(),
		colors.sun_glow(),
		strength,
	);
}

/// Paint a soft round glow `diameter` pixels across centred on `(x, y)`.
fn glow(window: &mut Window, x: f32, y: f32, diameter: f32, color: Hsla) {
	window.paint_drop_shadows(
		circle(x, y, diameter),
		Corners::all(px(diameter / 2.0)),
		&[BoxShadow {
			color,
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(diameter / 2.0),
			spread_radius: px(0.0),
			inset: false,
		}],
	);
}

/// Paint the sunrise flash: when the sun is right at the globe's edge (just about to come out
/// from behind it, or just gone), a burst of light where it touches the edge. It is drawn
/// like a small sun, a white-hot core in a warm, layered halo, so it matches the sun itself.
fn paint_sunrise(camera: Camera, sky: Sky, colors: EarthColors, window: &mut Window) {
	let Some((x, y)) = project_far(camera, sky.sun) else {
		return;
	};
	let share = from_globe(camera, x, y);
	let off_edge = share - 1.0;
	let flash = (-(off_edge / FLASH_REACH).powi(2)).exp();
	if flash < 0.02 {
		return;
	}
	// Where the sun touches the globe's edge, on screen.
	let (ex, ey) = (
		camera.centre_x + (x - camera.centre_x) / share,
		camera.centre_y + (y - camera.centre_y) / share,
	);
	let color = colors.sun_glow();
	let scale = camera.sky_radius();
	paint_sun_halo(window, ex, ey, FLASH_HALO * scale, color, flash);
	glow(
		window,
		ex,
		ey,
		FLASH_CORE * scale,
		sun_disc_color(color).opacity(flash),
	);
}

/// Paint the atmosphere round the globe as [`SHELLS`] thin see-through shells of air, from
/// the highest down, packed closer together near the ground where the air is thicker. Low air
/// looks paler, high air a deeper blue. Each shell is lit by the sun, blue on the day side and
/// reddening towards the night side, where it fades out. Drawn before the globe, which covers
/// their middles.
fn paint_atmosphere(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let light = EdgeLight::new(camera, sun);
	let (air, sunset) = (colors.air(), colors.sunset());
	for shell in (0..SHELLS).rev() {
		let share = (shell + 1) as f32 / SHELLS as f32;
		let height = AIR_HEIGHT * share.powf(1.5);
		let alpha = SHELL_ALPHA * (-height / AIR_THINNING).exp();
		let day = mix(air, hsla(0.0, 0.0, 1.0, 1.0), 0.35 * (1.0 - share));
		let Some(path) = fill_path(&[&ring(camera, 1.0 + height)]) else {
			continue;
		};
		window.paint_path(path, light.shell(day, sunset, alpha, 1.0));
	}
}

/// How the sun lights the globe's edge. Round the edge, how much the sun faces the air rises
/// and falls smoothly: it is `middle + swing * cos(angle - towards)`, for the edge point at
/// `angle` (see [`limb_angle`]), so it changes evenly along one line across the screen, the
/// sun's direction. That lets one straight color gradient light a whole shell.
#[derive(Debug, Clone, Copy)]
struct EdgeLight {
	middle: f32,
	swing: f32,
	/// The sun's direction across the screen, as an angle round the edge (radians).
	towards: f32,
}

impl EdgeLight {
	fn new(camera: Camera, sun: Vector) -> Self {
		let view = camera.round;
		let h = view.horizon;
		let (across, upwards) = (dot(sun, view.right), dot(sun, view.up));
		EdgeLight {
			middle: h * dot(view.eye, sun),
			swing: (1.0 - h * h).sqrt() * across.hypot(upwards),
			towards: upwards.atan2(across),
		}
	}

	/// How much the sun faces the edge at `angle` round it.
	fn facing(self, angle: f32) -> f32 {
		self.middle + self.swing * (angle - self.towards).cos()
	}

	/// The color for a shell of air `alpha` visible: from clear on the night side, through
	/// `sunset` near the twilight, to `day` on the sunlit side.
	///
	/// GPUI stretches a gradient over the shape it fills. For a ring inside the globe, `reach`
	/// is its size as a share of the globe's (1 for the globe's edge and the air above it), so
	/// that its colors still line up with those at the edge.
	fn shell(self, day: Hsla, sunset: Hsla, alpha: f32, reach: f32) -> Background {
		let lit = |facing: f32| alpha * smoothstep(AIR_DARK, AIR_LIT, facing);
		if self.swing < 1e-3 {
			return day.opacity(lit(self.middle)).into();
		}
		// Where along the gradient (0 on the far side from the sun, 1 on the sunward side) the
		// sun faces the edge by `facing`, and back.
		let place =
			|facing: f32| (((facing - self.middle) / self.swing + 1.0) / 2.0).clamp(0.0, 1.0);
		let facing_at = |place: f32| self.middle + self.swing * (2.0 * place - 1.0);
		let (dark, bright) = (place(AIR_DARK), place(AIR_LIT));
		if bright - dark < 1e-3 {
			// The whole edge is on one side of the twilight.
			return day.opacity(lit(self.middle)).into();
		}
		let stretched = |place: f32| 0.5 + (place - 0.5) / reach;
		// GPUI measures a gradient's angle in degrees from "up", turning clockwise.
		let angle = self.towards.cos().atan2(self.towards.sin()).to_degrees();
		linear_gradient(
			angle,
			linear_color_stop(sunset.opacity(lit(facing_at(dark))), stretched(dark)),
			linear_color_stop(day.opacity(lit(facing_at(bright))), stretched(bright)),
		)
	}
}

/// The globe's outline on screen, `scale` times its size.
fn ring(camera: Camera, scale: f32) -> Vec<Point<Pixels>> {
	(0..EDGE_POINTS)
		.map(|i| edge_point(camera, TAU * i as f32 / EDGE_POINTS as f32, scale))
		.collect()
}

/// The point at `angle` round the globe's edge (see [`limb_angle`]) on screen, moved in or out
/// to `scale` times as far from the globe's middle.
fn edge_point(camera: Camera, angle: f32, scale: f32) -> Point<Pixels> {
	let (x, y) = project(camera, limb_at(camera, angle));
	point(
		px(camera.centre_x + (x - camera.centre_x) * scale),
		px(camera.centre_y + (y - camera.centre_y) * scale),
	)
}

/// Fill the whole globe with `color`. Its outline has more points than [`ring`]'s, as this one
/// is seen against the black of space, where corners would show.
fn paint_disc(camera: Camera, color: Hsla, window: &mut Window) {
	let outline: Vec<Point<Pixels>> = (0..DISC_POINTS)
		.map(|i| edge_point(camera, TAU * i as f32 / DISC_POINTS as f32, 1.0))
		.collect();
	if let Some(path) = fill_path(&[&outline]) {
		window.paint_path(path, color);
	}
}

/// Paint the rim of air round the globe's edge, in pieces each lit by where the sun is for
/// that stretch of the edge: blue by day, orange where the edge crosses from day into night,
/// fading out on the night side. Each piece is one flat color, so where the color changes
/// quickly the pieces are cut finer (see [`rim_angles`]), or the steps between them would
/// show. (The haze inside it is [`paint_haze`].)
fn paint_rim(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let radius = camera.screen_radius();
	let (air, sunset) = (colors.air(), colors.sunset());
	let width = (RIM_WIDTH * radius).max(1.2);
	let light = EdgeLight::new(camera, sun);
	// The rim's inner and outer edge at `angle`: the globe's edge there, moved half the rim's
	// width towards the globe's middle or away from it.
	let edges = |angle: f32| {
		let (x, y) = project(camera, limb_at(camera, angle));
		let (dx, dy) = (x - camera.centre_x, y - camera.centre_y);
		let reach = (dx * dx + dy * dy).sqrt().max(1e-3);
		let at = |shift: f32| {
			let scale = (reach + shift) / reach;
			point(
				px(camera.centre_x + dx * scale),
				px(camera.centre_y + dy * scale),
			)
		};
		(at(-width / 2.0), at(width / 2.0))
	};
	// Each piece is a filled band, its ends sharing their corners exactly with the pieces next
	// to it. (Stroked lines overlapped a little at their ends and left a gap on the outside,
	// so the see-through rim looked beaded: brighter where pieces doubled up, darker between.)
	for pair in rim_angles(light).windows(2) {
		let (start, end) = (pair[0], pair[1]);
		let (sunset_share, lit) = rim_look(light, (start + end) / 2.0);
		if lit <= 0.0 {
			continue;
		}
		let color = mix(air, sunset, sunset_share);
		let (inner_start, outer_start) = edges(start);
		let (inner_middle, outer_middle) = edges((start + end) / 2.0);
		let (inner_end, outer_end) = edges(end);
		let band = [
			inner_start,
			inner_middle,
			inner_end,
			outer_end,
			outer_middle,
			outer_start,
		];
		if let Some(path) = fill_path(&[&band]) {
			window.paint_path(path, color.opacity(RIM_ALPHA * lit));
		}
	}
}

/// How the rim looks at `angle` round the edge: how far its color has turned from the day's
/// blue to the sunset's orange (0 to 1), and how lit it is (0 dark to 1 fully lit).
fn rim_look(light: EdgeLight, angle: f32) -> (f32, f32) {
	let facing = light.facing(angle);
	let sunset_share = (-((facing - SUNSET) / 0.18).powi(2)).exp();
	(sunset_share, smoothstep(AIR_DARK, AIR_LIT, facing))
}

/// Where the rim's pieces start and end, as angles round the edge from 0 to a full turn: the
/// edge is cut into [`RIM_PIECES`], and each of those is cut again into smaller pieces where
/// the rim's color or brightness changes (see [`rim_look`]), so that next to each other the
/// pieces differ by about [`RIM_STEP`] at most.
fn rim_angles(light: EdgeLight) -> Vec<f32> {
	let mut angles = vec![0.0];
	for piece in 0..RIM_PIECES {
		let start = TAU * piece as f32 / RIM_PIECES as f32;
		let end = TAU * (piece + 1) as f32 / RIM_PIECES as f32;
		// How much the look changes across the piece, measured through its middle so a
		// change that rises and falls again inside it still counts.
		let (a, b, c) = (
			rim_look(light, start),
			rim_look(light, (start + end) / 2.0),
			rim_look(light, end),
		);
		let change = |x: (f32, f32), y: (f32, f32)| (x.0 - y.0).abs().max((x.1 - y.1).abs());
		let total = change(a, b) + change(b, c);
		let cuts = ((total / RIM_STEP).ceil() as usize).clamp(1, RIM_MOST_CUTS);
		angles.extend((1..=cuts).map(|cut| start + (end - start) * cut as f32 / cuts as f32));
	}
	angles
}

/// Where light from direction `light` (the sun's or the Moon's) bounces off the globe straight
/// into the camera, the surface facing halfway between the two, and how visible that
/// reflection is (0 to 1): fading as the light gets low there or the spot nears the edge.
/// `None` if there is no such place in view.
fn reflection_spot(camera: Camera, light: Vector) -> Option<(Vector, f32)> {
	let spot = normalised(plus(light, camera.eye));
	let (facing_camera, facing_light) = (dot(spot, camera.eye), dot(spot, light));
	let h = camera.round.horizon;
	if facing_camera < h + 0.02 || facing_light < 0.05 {
		return None;
	}
	let shown = smoothstep(0.05, 0.4, facing_light) * smoothstep(h, h + 0.2, facing_camera);
	Some((spot, shown))
}

/// How squashed the ground at `p` looks from the camera: 1 where it faces the camera, less
/// as it tilts away towards the globe's edge (the cosine of the angle it is seen at).
fn foreshortening(camera: Camera, p: Vector) -> f32 {
	let to_camera = normalised(plus(scaled(camera.eye, CAMERA_DISTANCE), scaled(p, -1.0)));
	dot(p, to_camera).max(0.0)
}

/// A reflection's glare at `p` (on screen at `(x, y)`): `diameter` pixels long, squashed
/// across towards the globe's edge by how tilted the ground there is (see
/// [`foreshortening`]), so near the edge it spreads along the horizon like a real glint.
fn reflection_glare(camera: Camera, p: Vector, x: f32, y: f32) -> Glare {
	let (dx, dy) = (x - camera.centre_x, y - camera.centre_y);
	let reach = (dx * dx + dy * dy).sqrt();
	// The long way runs round the globe, at right angles to the line from its middle.
	let along = if reach > 1e-3 {
		(-dy / reach, dx / reach)
	} else {
		(1.0, 0.0)
	};
	Glare {
		x,
		y,
		squash: foreshortening(camera, p).max(FLATTEST_GLARE),
		along,
	}
}

/// Paint the sun's reflection on the sea: a soft highlight where the sea's surface would
/// bounce sunlight straight to the camera. Drawn before the land, so the land hides it and
/// the coast cuts it off sharply; [`paint_land_glint`] adds the sheen on land on top. Its soft
/// parts go in layers of their own (see [`paint_earth`]).
fn paint_sea_glint(camera: Camera, sky: Sky, time: f32, colors: EarthColors, window: &mut Window) {
	let Some((spot, shown)) = reflection_spot(camera, sky.sun) else {
		return;
	};
	let (x, y) = project(camera, spot);
	let glare = reflection_glare(camera, spot, x, y);
	let radius = camera.screen_radius();
	let color = colors.sun();
	window.paint_layer(|window| {
		paint_glare(
			window,
			glare,
			GLINT_SIZE * radius,
			color,
			GLINT_ALPHA * shown,
		);
		paint_glare(
			window,
			glare,
			GLINT_CORE * radius,
			color,
			GLINT_CORE_ALPHA * shown,
		);
	});
	let hot = glare_outline(glare, HOT_CORE * radius);
	if let Some(path) = fill_path(&[&hot]) {
		let white = mix(color, hsla(0.0, 0.0, 1.0, 1.0), HOT_CORE_WHITE);
		window.paint_path(path, white.opacity(HOT_CORE_ALPHA * shown));
	}
	let side = (SPARKLE_SIZE * radius).max(1.0);
	window.paint_layer(|window| {
		for (p, strength) in sea_sparkles(camera, sky.sun, spot, time) {
			let alpha = SPARKLE_ALPHA * strength * shown;
			if alpha < FAINTEST_SPARKLE {
				continue;
			}
			let (x, y) = project(camera, p);
			let square = Bounds::new(
				point(px(x - side / 2.0), px(y - side / 2.0)),
				size(px(side), px(side)),
			);
			window.paint_quad(fill(square, color.opacity(alpha)));
		}
	});
}

/// The glitter round the sun's glint at scene time `time`: points fixed to the sea's surface
/// near `spot` (the glint's middle), each with how brightly it flashes (0 to 1). Only points
/// at least [`FAINTEST_SPARKLE`] bright are returned. A calm sea would be one clean mirror;
/// waves tilt bits of it every way, so the sun flashes from many small faces at once.
fn sea_sparkles(camera: Camera, sun: Vector, spot: Vector, time: f32) -> Vec<(Vector, f32)> {
	let columns = (TAU / SPARKLE_STEP).round() as i32;
	let column_step = TAU / columns as f32;
	let (spot_lon, spot_lat) = (longitude_of(spot), latitude_of(spot));
	let first_row = ((spot_lat - SPARKLE_REACH) / SPARKLE_STEP).floor() as i32;
	let last_row = ((spot_lat + SPARKLE_REACH) / SPARKLE_STEP).ceil() as i32;
	let nearest = SPARKLE_REACH.cos();
	let mut sparkles = Vec::new();
	for row in first_row..=last_row {
		let latitude = row as f32 * SPARKLE_STEP;
		if latitude.abs() > TAU / 4.0 {
			continue;
		}
		// Lines of longitude bunch up towards the poles, so more columns cover the same reach.
		let reach = (SPARKLE_REACH / latitude.cos().max(0.1)).min(TAU / 2.0);
		let first = ((spot_lon - reach) / column_step).floor() as i32;
		let last = ((spot_lon + reach) / column_step).ceil() as i32;
		for column in first..=last {
			let column = column.rem_euclid(columns);
			let seed =
				(row as u32).wrapping_mul(0x9E37_79B1) ^ (column as u32).wrapping_mul(0x85EB_CA77);
			// Each point sits somewhere in its cell, so they don't line up in rows.
			let p = surface(
				(column as f32 + unit(seed)) * column_step,
				(row as f32 + unit(seed ^ 1)) * SPARKLE_STEP,
			);
			if dot(p, spot) < nearest {
				continue;
			}
			let Some(fade) = edge_fade(camera, p) else {
				continue;
			};
			let strength = fade * facet_reflection(camera, sun, p) * twinkle(seed, time) * slick(p);
			if strength >= FAINTEST_SPARKLE {
				sparkles.push((p, strength));
			}
		}
	}
	sparkles
}

/// How likely the waves at `p` have a face tilted just right to mirror the sun into the
/// camera (0 to 1). A face must point halfway between the sun and the camera; the further
/// that is from straight up, the steeper (and rarer) the wave it takes. Like
/// [`reflection_spot`], it treats the camera as far away, so the glitter centres on the glow.
fn facet_reflection(camera: Camera, sun: Vector, p: Vector) -> f32 {
	let mirror = normalised(plus(sun, camera.eye));
	let tilt = dot(p, mirror).clamp(-1.0, 1.0).acos();
	(-(tilt / WAVE_SLOPE).powi(2)).exp()
}

/// How brightly the glitter point `seed` flashes at scene time `time` (0 to 1): mostly dark,
/// with short flashes as a wave turns the right way, each point at its own pace.
fn twinkle(seed: u32, time: f32) -> f32 {
	let (slowest, fastest) = TWINKLE_RATE;
	let rate = slowest + (fastest - slowest) * unit(seed ^ 2);
	let wave = 0.5 + 0.5 * (rate * time + TAU * unit(seed ^ 3)).sin();
	wave.powi(6)
}

/// How rough the sea is at `p` (0.2 to 1): calm patches, where the wind drops, glitter less.
fn slick(p: Vector) -> f32 {
	let (x, y) = (
		(p.0 + 0.5 * p.1) / SLICK_SIZE,
		(p.2 - 0.5 * p.1) / SLICK_SIZE,
	);
	0.2 + 0.8 * smoothstep(0.35, 0.65, noise(x, y, 0x51_1C))
}

/// Paint the sun's reflection where it falls on land: a fainter sheen, as strong as the
/// ground there shines (see [`sheen`]). Drawn on top of the land, unlike the sea's glint.
fn paint_land_glint(camera: Camera, sky: Sky, colors: EarthColors, window: &mut Window) {
	let Some((spot, shown)) = reflection_spot(camera, sky.sun) else {
		return;
	};
	let shine = sheen(spot);
	if shine >= 1.0 {
		return;
	}
	let (x, y) = project(camera, spot);
	let glare = reflection_glare(camera, spot, x, y);
	paint_glare(
		window,
		glare,
		GLINT_SIZE * camera.screen_radius(),
		colors.sun(),
		shine * GLINT_ALPHA * shown,
	);
}

/// How much of a reflection's shine the ground at `p` keeps: all of it on the sea, less on
/// land, depending on what covers it.
fn sheen(p: Vector) -> f32 {
	let (lon, lat) = (longitude_of(p).to_degrees(), latitude_of(p).to_degrees());
	if !on_land(lon, lat) {
		1.0
	} else if in_layer(SAND, lon, lat) {
		DESERT_SHEEN
	} else if ICE.iter().any(|o| inside(o, lon, lat)) {
		ICE_SHEEN
	} else {
		LAND_SHEEN
	}
}

/// Paint the Moon's reflection on the night sea: like the sun's glint, but silvery, as strong
/// as the Moon is full, and only where it is dark enough to see it. It is drawn over the
/// night, so it is made faint where it falls on land.
fn paint_moon_glint(
	camera: Camera,
	sky: Sky,
	exposure: f32,
	colors: EarthColors,
	window: &mut Window,
) {
	let Some((spot, shown)) = reflection_spot(camera, sky.moon) else {
		return;
	};
	let full = (1.0 - dot(sky.moon, sky.sun)) / 2.0;
	let facing = dot(spot, stretched_unit(sky.sun));
	let dark = smoothstep(SUNSET + 0.05, SUNSET - 0.15, facing);
	let strength = MOON_GLINT_ALPHA * shown * full * dark * exposure * sheen(spot);
	if strength < 0.01 {
		return;
	}
	let (x, y) = project(camera, spot);
	let glare = reflection_glare(camera, spot, x, y);
	let size = 0.7 * GLINT_SIZE * camera.screen_radius();
	paint_glare(window, glare, size, colors.stars(), strength.min(1.0));
}

/// Where a reflection's glare is on screen and its shape: as wide as it is long
/// (`squash` 1) or flattened (`squash` below 1), its long way pointing `along` (one unit
/// long, on screen).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Glare {
	x: f32,
	y: f32,
	squash: f32,
	along: (f32, f32),
}

/// Paint `glare` `length` pixels long in `color`, as visible as `strength` (0 to 1), with
/// the color fringes of [`paint_bloom`]. GPUI's soft glows are always round, so a flattened
/// glare is drawn as a row of overlapping round ones, each as wide as the glare.
fn paint_glare(window: &mut Window, glare: Glare, length: f32, color: Hsla, strength: f32) {
	let width = length * glare.squash;
	let blobs = ((1.0 / glare.squash).ceil() as usize).clamp(1, GLARE_BLOBS);
	// Neighbouring blobs overlap, so each is a little fainter, to keep the middle as bright.
	let each = if blobs == 1 {
		strength
	} else {
		1.0 - (1.0 - strength).sqrt()
	};
	let spacing = if blobs == 1 {
		0.0
	} else {
		(length - width) / (blobs - 1) as f32
	};
	for blob in 0..blobs {
		let offset = spacing * (blob as f32 - (blobs - 1) as f32 / 2.0);
		let (x, y) = (
			glare.x + glare.along.0 * offset,
			glare.y + glare.along.1 * offset,
		);
		paint_bloom(window, x, y, width, color, each);
	}
}

/// The outline of `glare` with a hard edge, `length` pixels long: an oval as long as that
/// along the glare and [`Glare::squash`] times as wide across it.
fn glare_outline(glare: Glare, length: f32) -> Vec<Point<Pixels>> {
	let (along, across) = (length / 2.0, length * glare.squash / 2.0);
	let (ax, ay) = glare.along;
	(0..GLARE_OUTLINE_POINTS)
		.map(|i| {
			let angle = TAU * i as f32 / GLARE_OUTLINE_POINTS as f32;
			let (a, b) = (along * angle.cos(), across * angle.sin());
			// Across is the along direction turned a quarter round.
			point(px(glare.x + ax * a - ay * b), px(glare.y + ay * a + ax * b))
		})
		.collect()
}

/// Paint a bright spot's glare: a soft glow `diameter` pixels across in `color`, as visible
/// as `strength` (0 to 1), with a slightly wider blue-tinted fringe and a tighter, whiter
/// core (see [`bloom_tints`]).
fn paint_bloom(window: &mut Window, x: f32, y: f32, diameter: f32, color: Hsla, strength: f32) {
	let (fringe, core) = bloom_tints(color);
	glow(
		window,
		x,
		y,
		diameter * BLOOM_SPREAD.0,
		fringe.opacity(0.35 * strength),
	);
	glow(window, x, y, diameter, color.opacity(strength));
	glow(
		window,
		x,
		y,
		diameter * BLOOM_SPREAD.1,
		core.opacity(0.6 * strength),
	);
}

/// The colors of a bright spot's fringe and core for a glow in `color`: light scatters
/// further the bluer it is, so the outer fringe leans blue and the middle stays white.
fn bloom_tints(color: Hsla) -> (Hsla, Hsla) {
	let fringe = mix(color, hsla(215.0 / 360.0, 1.0, 0.75, 1.0), 0.5);
	let core = mix(color, hsla(0.0, 0.0, 1.0, 1.0), 0.3);
	(fringe, core)
}

/// One puff of cloud: where it is (a direction from the Earth's middle, one unit long), how
/// big (its radius, as an angle on the globe, in radians), how thick (1 solid, lower more
/// see-through) and how blurred its edge is (a share of its width).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Puff {
	at: Vector,
	size: f32,
	thickness: f32,
	blur: f32,
}

/// Where cloud `cloud` starts: its longitude and latitude (radians). Most clouds gather where
/// real ones do: a band just north of the equator, and the stormy belts about 40 to 65 degrees
/// north and south. The rest are scattered anywhere short of the poles.
fn cloud_home(cloud: usize) -> (f32, f32) {
	let seed = 0x0A00_0000 ^ (cloud as u32).wrapping_mul(4);
	let (pick, along, across) = (unit(seed), unit(seed + 1), unit(seed + 2));
	let latitude: f32 = if pick < 0.3 {
		5.0 + 9.0 * (2.0 * across - 1.0)
	} else if pick < 0.75 {
		let side = if unit(seed + 3) < 0.5 { -1.0 } else { 1.0 };
		side * (40.0 + 25.0 * across)
	} else {
		70.0 * (2.0 * across - 1.0)
	};
	(TAU * along, latitude.to_radians())
}

/// How fast the wind carries a cloud at `latitude` (radians) round the globe, in radians of
/// longitude a second: westwards near the equator (the trade winds), eastwards further out
/// (the westerlies).
fn wind(latitude: f32) -> f32 {
	if latitude.abs() < 30f32.to_radians() {
		-CLOUD_WIND
	} else {
		CLOUD_WIND
	}
}

/// Every puff of every cloud at scene time `time` (seconds), after the wind has carried them
/// (see [`cloud_shape`]).
fn cloud_puffs(time: f32) -> Vec<Puff> {
	(0..CLOUDS)
		.flat_map(|cloud| cloud_shape(cloud, time))
		.collect()
}

/// Whether a cloud at `latitude` (radians) is a streak rather than a cluster (see
/// [`STREAK_LATITUDE`]).
fn is_streak(latitude: f32) -> bool {
	latitude.abs() > STREAK_LATITUDE.to_radians()
}

/// The puffs of cloud `cloud` at scene time `time` (seconds), thin veils first so its cells
/// are drawn over them. They move together, so the cloud keeps its shape. Near the
/// equator a cloud is a puffy cluster, like the heaped-up clouds of the tropics; further out
/// it is a long streak, drawn out by the wind (see [`is_streak`]).
fn cloud_shape(cloud: usize, time: f32) -> Vec<Puff> {
	let (longitude, latitude) = cloud_home(cloud);
	let longitude = longitude + wind(latitude) * time;
	// A step east covers less ground nearer the poles, so it is widened to match.
	let widen = 1.0 / latitude.cos().max(0.2);
	let place = |east: f32, north: f32| surface(longitude + east * widen, latitude + north);
	let seed = 0x0B00_0000 ^ (cloud as u32).wrapping_mul(64);
	if is_streak(latitude) {
		streak_puffs(seed, place)
	} else {
		cluster_puffs(seed, place)
	}
}

/// Smooth "value noise" at `(x, y)` for `seed`, from 0 to 1: fixed random heights at whole
/// numbers, blended smoothly in between, so it rises and falls gently over about one unit.
/// Two layers, the second twice as fine and fainter, give lumps with smaller lumps on them.
fn noise(x: f32, y: f32, seed: u32) -> f32 {
	0.65 * noise_layer(x, y, seed) + 0.35 * noise_layer(2.0 * x, 2.0 * y, seed ^ 0x5555_5555)
}

/// One layer of [`noise`].
fn noise_layer(x: f32, y: f32, seed: u32) -> f32 {
	let (x0, y0) = (x.floor(), y.floor());
	let (fx, fy) = (x - x0, y - y0);
	let height = |dx: i32, dy: i32| {
		let (cx, cy) = (x0 as i32 + dx, y0 as i32 + dy);
		unit(seed ^ (cx as u32).wrapping_mul(0x9E37_79B1) ^ (cy as u32).wrapping_mul(0x85EB_CA77))
	};
	// Eased, so the blend has no corners at the whole numbers.
	let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
	let top = height(0, 0) + (height(1, 0) - height(0, 0)) * sx;
	let bottom = height(0, 1) + (height(1, 1) - height(0, 1)) * sx;
	top + (bottom - top) * sy
}

/// How thick a cell is, from how far inside its cloud's shape it is (`inside`, 1 in the
/// middle to 0 at the edge) and the cloud's lumpiness there (`lump`, from [`noise`]): thickest
/// in the middle where the lumps are high, thinning out to gaps at the edges and between lumps.
fn cell_thickness(inside: f32, lump: f32) -> f32 {
	(inside.clamp(0.0, 1.0) * (1.6 * lump - 0.15)).clamp(0.0, 1.0)
}

/// The cells at the candidate places of a cloud, thin veils first. `cells` gives each
/// candidate's step east and north from the cloud's middle (radians) and how far inside its
/// shape it is (see [`cell_thickness`]); `place` turns a step into a place on the globe.
fn cloud_cells(
	seed: u32,
	veils: &[(f32, f32)],
	cells: impl Iterator<Item = (f32, f32, f32)>,
	place: impl Fn(f32, f32) -> Vector,
) -> Vec<Puff> {
	let mut puffs: Vec<Puff> = veils
		.iter()
		.map(|&(east, north)| Puff {
			at: place(east, north),
			size: VEIL_SIZE,
			thickness: VEIL_THICKNESS,
			blur: PUFF_BLUR,
		})
		.collect();
	for (i, (east, north, inside)) in cells.enumerate() {
		let lump = noise(east / LUMP_SIZE, north / LUMP_SIZE, seed);
		let thickness = cell_thickness(inside, lump);
		if thickness < THINNEST_CELL {
			continue;
		}
		let pick = seed.wrapping_add(1000 + 4 * i as u32);
		puffs.push(Puff {
			at: place(east, north),
			size: CELL_SIZE.0 + (CELL_SIZE.1 - CELL_SIZE.0) * unit(pick),
			thickness,
			// Some cells a little crisper than others, so the edges aren't evenly soft.
			blur: PUFF_BLUR * (0.7 + 0.3 * unit(pick + 1)),
		});
	}
	puffs
}

/// A puffy cluster: [`CLUSTER_CELLS`] places scattered over a round patch, thick in the middle
/// and lumpy (see [`cloud_cells`]), over a thin veil. `place` turns a step east and north of
/// the cloud's middle (radians) into a place on the globe.
fn cluster_puffs(seed: u32, place: impl Fn(f32, f32) -> Vector) -> Vec<Puff> {
	let cells = (0..CLUSTER_CELLS).map(|i| {
		let pick = seed.wrapping_add(4 * i as u32);
		let east = CLUSTER_REACH * (2.0 * unit(pick) - 1.0);
		let north = CLUSTER_REACH * (2.0 * unit(pick + 1) - 1.0);
		let out = east.hypot(north) / CLUSTER_REACH;
		(east, north, 1.0 - out * out)
	});
	cloud_cells(seed, &[(0.0, 0.0)], cells, place)
}

/// A streak: [`STREAK_CELLS`] places scattered along a band following the wind, tilted a
/// little away from due east, bowed a little to one side and narrowing towards both ends,
/// thickest along its middle and lumpy (see [`cloud_cells`]), over two thin veils. `place` is
/// as for [`cluster_puffs`].
fn streak_puffs(seed: u32, place: impl Fn(f32, f32) -> Vector) -> Vec<Puff> {
	let tilt = STREAK_TILT * (2.0 * unit(seed) - 1.0);
	let bow = STREAK_BOW * (2.0 * unit(seed + 1) - 1.0);
	let (sin_tilt, cos_tilt) = tilt.sin_cos();
	// The step east and north to a point `t` of the way along the streak (-1 one end, 1 the
	// other), moved `aside` across it.
	let step = |t: f32, aside: f32| {
		let (forward, side) = (t * STREAK_LENGTH, bow * (1.0 - t * t) + aside);
		(
			forward * cos_tilt - side * sin_tilt,
			forward * sin_tilt + side * cos_tilt,
		)
	};
	let veils = [step(-0.5, 0.0), step(0.5, 0.0)];
	let cells = (0..STREAK_CELLS).map(|i| {
		let pick = seed.wrapping_add(8 + 4 * i as u32);
		let t = 2.0 * unit(pick) - 1.0;
		let width = STREAK_WIDTH * (1.0 - 0.5 * t.abs());
		let aside = width * (2.0 * unit(pick + 1) - 1.0);
		let (east, north) = step(t, aside);
		let across = aside / width;
		(east, north, (1.0 - across * across) * (1.0 - t.powi(4)))
	});
	cloud_cells(seed, &veils, cells, place)
}

/// Where the shadow of a puff of cloud at `at` falls on the ground, for the sun in direction
/// `sun`: away from the sun by the cloud's height ([`SHADOW_HEIGHT`]) times how low the sun
/// is (the tangent of its angle from overhead), so right under the cloud at noon and long
/// near sunset, up to [`SHADOW_REACH`].
fn shadow_of(at: Vector, sun: Vector) -> Vector {
	// Moving the cloud's direction back along the sun's by `SHADOW_HEIGHT / facing` moves it
	// across the ground by exactly the cloud's height times that tangent.
	let facing = dot(at, sun).max(SHADOW_HEIGHT / SHADOW_REACH);
	normalised(plus(at, scaled(sun, -SHADOW_HEIGHT / facing)))
}

/// How much of something on the globe at `p` shows: 1 well inside the side facing the camera,
/// fading to nothing towards the edge (so soft puffs never spill over it), or `None` once it
/// has gone.
fn edge_fade(camera: Camera, p: Vector) -> Option<f32> {
	let view = camera.round;
	let fade = smoothstep(view.horizon + 0.02, view.horizon + 0.3, dot(p, view.eye));
	(fade > 0.0).then_some(fade)
}

/// Paint the clouds' shadows on the sunlit ground. Drawn before day and night, so the
/// twilight fades them like the ground they fall on.
fn paint_cloud_shadows(camera: Camera, sun: Vector, puffs: &[Puff], window: &mut Window) {
	for puff in puffs {
		let day = smoothstep(SUNSET, 0.25, dot(puff.at, sun));
		// Thin cells and veils cast too faint a shadow to be worth drawing.
		if day <= 0.0 || puff.thickness < SHADOW_THICKNESS {
			continue;
		}
		let ground = shadow_of(puff.at, sun);
		let Some(fade) = edge_fade(camera, ground) else {
			continue;
		};
		let (x, y) = project(camera, ground);
		let diameter = puff_width(camera, x, y, puff.size);
		paint_puff(
			window,
			x,
			y,
			diameter,
			PUFF_BLUR,
			hsla(0.0, 0.0, 0.0, SHADOW_ALPHA * puff.thickness * day * fade),
		);
	}
}

/// Paint the clouds, lit by the sun: white by day, warm where the sun is setting on them,
/// dark at night.
fn paint_clouds(
	camera: Camera,
	sun: Vector,
	puffs: &[Puff],
	colors: EarthColors,
	window: &mut Window,
) {
	let (white, sunset) = (colors.clouds(), colors.sunset());
	for puff in puffs {
		let Some(fade) = edge_fade(camera, puff.at) else {
			continue;
		};
		let facing = dot(puff.at, sun);
		let color = mix(white, sunset, sunset_tint(facing));
		let lit = hsla(
			color.h,
			color.s,
			color.l * brightness(facing),
			CLOUD_ALPHA * puff.thickness * fade,
		);
		let (x, y) = project(camera, scaled(puff.at, 1.0 + CLOUD_HEIGHT));
		let width = puff_width(camera, x, y, puff.size);
		paint_puff(window, x, y, width, puff.blur, lit);
	}
}

/// How much the setting sun tints a cloud the sun is `facing` (see [`brightness`]): up to
/// [`SUNSET_TINT`] right at the twilight line, nothing beyond [`SUNSET_REACH`] or so.
fn sunset_tint(facing: f32) -> f32 {
	SUNSET_TINT * (-((facing - SUNSET) / SUNSET_REACH).powi(2)).exp()
}

/// How wide (pixels) to draw a puff of radius `size` (an angle on the globe) at `(x, y)` on
/// screen: its true width, but squeezed near the globe's edge so its soft outside stays
/// within the globe (which also looks like clouds seen edge-on).
fn puff_width(camera: Camera, x: f32, y: f32, size: f32) -> f32 {
	let radius = camera.screen_radius();
	let room = (1.0 - from_globe(camera, x, y)).max(0.0) * radius;
	// A puff's glow reaches half its width plus its blur from its middle.
	(2.0 * size * radius).min(room / (0.5 + PUFF_BLUR))
}

/// Paint one soft puff (of cloud, shadow or ground) `diameter` pixels across centred on
/// `(x, y)`, its edge blurred by `blur` of its width ([`PUFF_BLUR`] or less).
fn paint_puff(window: &mut Window, x: f32, y: f32, diameter: f32, blur: f32, color: Hsla) {
	if diameter < 0.5 {
		return;
	}
	window.paint_drop_shadows(
		circle(x, y, diameter),
		Corners::all(px(diameter / 2.0)),
		&[BoxShadow {
			color,
			offset: point(px(0.0), px(0.0)),
			blur_radius: px(blur * diameter),
			spread_radius: px(0.0),
			inset: false,
		}],
	);
}

/// How hazy the globe looks `reach` of the way from its middle to its edge on screen, from
/// 0 to [`HAZE_ALPHA`]: the further out, the more slantwise we look through the air, so the
/// more air there is in the way (`slant`, one over the cosine of the angle we look down at).
///
/// The extra air is squared, which keeps the haze below about one step of the screen's
/// colors over the middle of the globe and builds it up towards the edge. A screen shows
/// only 256 levels of each color, so a haze that grew slowly across the middle would show
/// there as wide, round bands, one level apart.
fn haze_at(reach: f32) -> f32 {
	let slant = 1.0 / (1.0 - reach * reach).max(1e-4).sqrt();
	HAZE_ALPHA * (1.0 - (-HAZE_THICKNESS * (slant - 1.0).powi(2)).exp())
}

/// How far from the globe's middle to its edge (0 to 1) the haze reaches `haze` (from 0 to
/// just under [`HAZE_ALPHA`]): the opposite of [`haze_at`].
fn haze_reach(haze: f32) -> f32 {
	let slant = 1.0 + (-(1.0 - haze / HAZE_ALPHA).max(1e-6).ln() / HAZE_THICKNESS).sqrt();
	(1.0 - 1.0 / (slant * slant)).max(0.0).sqrt()
}

/// The rings of haze over the globe's edge, innermost first: for each, how far in it starts
/// (as a share of the globe's radius; it always reaches the edge) and how see-through it is.
/// Laid on top of each other, they leave each band as hazy as [`haze_at`] says at the
/// band's middle.
///
/// The first ring starts at the very middle, where there is no haze at all, so the haze
/// fades in from nothing instead of starting with a visible circle. The rings are placed so
/// each adds the same small amount of haze (see [`haze_reach`]): packed closer together
/// towards the edge, where the haze builds up fastest, so no step is big enough to see.
fn haze_layers() -> Vec<(f32, f32)> {
	// Where ring `k` starts; past the last ring is the globe's edge.
	let start = |k: usize| {
		if k >= HAZE_LAYERS {
			1.0
		} else {
			haze_reach(HAZE_ALPHA * k as f32 / HAZE_LAYERS as f32)
		}
	};
	let mut clear = 1.0; // how much of the globe still shows through the layers so far
	(0..HAZE_LAYERS)
		.map(|k| {
			let target = haze_at((start(k) + start(k + 1)) / 2.0);
			let alpha = (1.0 - (1.0 - target) / clear).clamp(0.0, 1.0);
			clear *= 1.0 - alpha;
			(start(k), alpha)
		})
		.collect()
}

/// Paint the haze over the globe near its edge (see [`haze_layers`]), lit like the air round
/// it: pale blue by day, warm at the twilight, clear at night.
///
/// Each ring's inner edge wobbles a little (see [`haze_wobble`]), so the faint steps between rings don't line up into visible circles.
///
/// Like the night's layers (see [`paint_shade`]), the rings are too faint to paint one by one
/// without the screen rounding their color off, so every [`HAZE_GROUP`] are painted together.
fn paint_haze(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let light = EdgeLight::new(camera, sun);
	let day = mix(colors.air(), hsla(0.0, 0.0, 1.0, 1.0), 0.25);
	let edge = ring(camera, 1.0);
	let layers = haze_layers();
	let inner = |k: usize| wobbly_ring(camera, layers[k].0, haze_wobble(&layers, k), k as u32);
	for (g, group) in layers.chunks(HAZE_GROUP).enumerate() {
		for (i, alpha) in group_opacity(group).into_iter().enumerate() {
			let k = g * HAZE_GROUP + i;
			// Up to where the group's next ring starts; its last one reaches the globe's edge.
			let last = i + 1 == group.len();
			let (outer, reach) = if last {
				(edge.clone(), 1.0)
			} else {
				(inner(k + 1), layers[k + 1].0)
			};
			if let Some(path) = fill_path(&[&outer, &inner(k)]) {
				window.paint_path(path, light.shell(day, colors.sunset(), alpha, reach));
			}
		}
	}
}

/// How far ring `k` of `layers` may wobble (see [`paint_haze`]): the smaller of the gaps to the
/// rings on either side of it. Each ring moves by half its wobble at most, so two rings never
/// cross, which would show as a bright sliver.
fn haze_wobble(layers: &[(f32, f32)], k: usize) -> f32 {
	let start = layers[k].0;
	let next = layers.get(k + 1).map_or(1.0, |&(next, _)| next);
	let before = match k {
		0 => 0.0,
		_ => layers[k - 1].0,
	};
	(next - start).min(start - before)
}

/// Like [`ring`], but each point is moved in or out by up to half of `wobble` (a share of
/// the globe's radius), differently for each `seed` and the same every frame.
fn wobbly_ring(camera: Camera, scale: f32, wobble: f32, seed: u32) -> Vec<Point<Pixels>> {
	(0..EDGE_POINTS)
		.map(|i| {
			let angle = TAU * i as f32 / EDGE_POINTS as f32;
			let shift = wobble * (unit(0x0F00_0000 ^ (seed * 1000 + i as u32)) - 0.5);
			edge_point(camera, angle, (scale + shift).max(0.0))
		})
		.collect()
}

/// Paint each of `outlines` (land, ice or lakes) as its own shape in `color`.
fn paint_ground(camera: Camera, outlines: &[Outline], color: Hsla, window: &mut Window) {
	for outline in outlines {
		let Some(shapes) = outline_points(camera, outline) else {
			continue;
		};
		let shapes: Vec<&[Point<Pixels>]> = shapes.iter().map(Vec::as_slice).collect();
		if let Some(path) = fill_path(&shapes) {
			window.paint_path(path, color);
		}
	}
}

/// Paint the shallow seas over the continental shelves, lighter than the deep sea. All the
/// outlines make one shape (see [`crate::earth_land::SHELF`]), so the pieces meet without
/// seams.
fn paint_shelf(camera: Camera, colors: EarthColors, window: &mut Window) {
	paint_layer(
		&layer_shapes(camera, &globe_map().shelf),
		(0.0, 0.0),
		colors.shelf(),
		window,
	);
}

/// Paint the deep ocean floor and, darker, the deepest basins and trenches over the sea.
fn paint_sea_depths(camera: Camera, colors: EarthColors, window: &mut Window) {
	for (level, outlines) in globe_map().sea_depths.iter().enumerate() {
		let shapes = layer_shapes(camera, outlines);
		paint_layer(&shapes, (0.0, 0.0), colors.deep_sea(level), window);
	}
}

/// Paint the land's height bands, lowest first, each browner than the last (see
/// [`EarthColors::relief`]). Under each band go a shadowed copy moved away from the sun and a
/// lit copy moved towards it, so a thin dark edge peeks out on its far side and a light one on
/// the side facing the sun, the way slopes catch the light (see [`relief_shift`]).
fn paint_relief(camera: Camera, sun: Vector, colors: EarthColors, window: &mut Window) {
	let shift = relief_shift(camera, sun);
	for (level, outlines) in globe_map().relief.iter().enumerate() {
		let shapes = layer_shapes(camera, outlines);
		if shapes.is_empty() {
			continue;
		}
		if let Some((x, y)) = shift {
			let shadow = colors.night().opacity(RELIEF_SHADOW);
			paint_layer(&shapes, (-x, -y), shadow, window);
			paint_layer(&shapes, (x, y), colors.sun().opacity(RELIEF_LIGHT), window);
		}
		paint_layer(&shapes, (0.0, 0.0), colors.relief(level), window);
	}
}

/// Tint the dry land towards the sand's color, a little more with each step, so green land
/// turns gradually to desert. The steps are see-through, so the hills under them still show.
fn paint_dry_land(camera: Camera, colors: EarthColors, window: &mut Window) {
	for (outlines, alpha) in globe_map().dry_land.iter().zip(DRY_ALPHAS) {
		let shapes = layer_shapes(camera, outlines);
		paint_layer(&shapes, (0.0, 0.0), colors.sand().opacity(alpha), window);
	}
}

/// Which way, and how far (pixels), a height band's lit edge reaches out towards the sun on
/// screen; the shadowed edge reaches the other way. It is longest with
/// the sun off to the side of the picture, and `None` with the sun straight behind the camera
/// (or in front of it), where slopes are lit evenly all round.
fn relief_shift(camera: Camera, sun: Vector) -> Option<(f32, f32)> {
	// The part of the sun's direction across the picture, rather than towards the camera.
	let across = plus(sun, scaled(camera.eye, -dot(sun, camera.eye)));
	let (x, y) = (dot(across, camera.right), -dot(across, camera.up));
	let sideways = (x * x + y * y).sqrt();
	if sideways < 0.05 {
		return None;
	}
	let length = RELIEF_SHIFT * camera.screen_radius() * sideways.min(1.0);
	Some((x / sideways * length, y / sideways * length))
}

/// The on-screen shapes of all of `outlines` (see [`outline_points`]), for [`paint_layer`].
fn layer_shapes(camera: Camera, outlines: &[Outline]) -> Vec<Vec<Point<Pixels>>> {
	outlines
		.iter()
		.filter_map(|outline| outline_points(camera, outline))
		.flatten()
		.collect()
}

/// Paint `shapes` (from [`layer_shapes`]) as one shape in `color`, moved by `offset`
/// (pixels): where one outline lies inside another, it cuts a hole (and one inside that fills
/// it again), so lakes and valleys stay open.
fn paint_layer(
	shapes: &[Vec<Point<Pixels>>],
	offset: (f32, f32),
	color: Hsla,
	window: &mut Window,
) {
	let moved: Vec<Vec<Point<Pixels>>>;
	let shapes = if offset == (0.0, 0.0) {
		shapes
	} else {
		let (dx, dy) = (px(offset.0), px(offset.1));
		moved = shapes
			.iter()
			.map(|shape| shape.iter().map(|p| point(p.x + dx, p.y + dy)).collect())
			.collect();
		&moved
	};
	let slices: Vec<&[Point<Pixels>]> = shapes.iter().map(Vec::as_slice).collect();
	if let Some(path) = fill_path(&slices) {
		window.paint_path(path, color);
	}
}

/// The ground's color in natural colors at `latitude` (degrees), by its climate: rainforest
/// green by the equator, olive dry grassland in the tropics, green farmland and woods
/// further out, dark northern forest, then pale tundra towards the poles.
fn climate(latitude: f32) -> Hsla {
	let belts = [
		(0.0, hsla(110.0 / 360.0, 0.38, 0.22, 1.0)),
		(20.0, hsla(58.0 / 360.0, 0.3, 0.33, 1.0)),
		(42.0, hsla(88.0 / 360.0, 0.28, 0.3, 1.0)),
		(58.0, hsla(135.0 / 360.0, 0.25, 0.2, 1.0)),
		(70.0, hsla(40.0 / 360.0, 0.12, 0.36, 1.0)),
	];
	let lat = latitude.abs();
	for pair in belts.windows(2) {
		let ((from, a), (to, b)) = (pair[0], pair[1]);
		if lat < to {
			return mix(a, b, smoothstep(from, to, lat));
		}
	}
	belts[belts.len() - 1].1
}

/// One dot of the ground's texture (see [`ground_dots`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GroundDot {
	/// Where it is (one unit from the Earth's middle).
	at: Vector,
	/// Its latitude (degrees), for its climate (see [`climate`]).
	latitude: f32,
	/// How dry the ground is there (see [`dryness`]).
	dry: f32,
	/// How much darker (-1) or lighter (1) than the ground around it.
	tone: f32,
	/// Its radius, as an angle on the globe (radians), within [`DOT_SIZE`].
	size: f32,
}

/// The outlines' bounding boxes (`west, east, south, north`, degrees), to skip most of them
/// quickly when looking up which a place is in.
fn bounding_boxes(outlines: &[&[i16]]) -> Vec<(f32, f32, f32, f32)> {
	outlines
		.iter()
		.map(|outline| {
			let points = outline.as_chunks::<2>().0;
			let lons = points.iter().map(|&[lon, _]| degrees(lon));
			let lats = points.iter().map(|&[_, lat]| degrees(lat));
			(
				lons.clone().fold(f32::INFINITY, f32::min),
				lons.fold(f32::NEG_INFINITY, f32::max),
				lats.clone().fold(f32::INFINITY, f32::min),
				lats.fold(f32::NEG_INFINITY, f32::max),
			)
		})
		.collect()
}

/// Whether `(lon, lat)` (degrees) is inside any of `outlines`, whose bounding boxes are
/// `boxes` (see [`bounding_boxes`]).
fn inside_any(outlines: &[&[i16]], boxes: &[(f32, f32, f32, f32)], lon: f32, lat: f32) -> bool {
	outlines.iter().zip(boxes).any(|(outline, &(w, e, s, n))| {
		(w..=e).contains(&lon) && (s..=n).contains(&lat) && inside(outline, lon, lat)
	})
}

/// The ground's texture: [`GROUND_DOTS`] places scattered evenly over the globe (the same
/// every time), keeping those on land that isn't ice, each with its own tone. Worked out
/// once, the first time it is needed, then kept. (`OnceLock` holds a value that is filled
/// in on first use and shared after that.)
fn ground_dots() -> &'static [GroundDot] {
	static DOTS: OnceLock<Vec<GroundDot>> = OnceLock::new();
	DOTS.get_or_init(|| {
		let (land, water) = (bounding_boxes(LAND), bounding_boxes(WATER));
		let ice = bounding_boxes(ICE);
		(0..GROUND_DOTS)
			.filter_map(|i| {
				let seed = 0x0E00_0000 ^ (i as u32).wrapping_mul(4);
				let height = 2.0 * unit(seed) - 1.0;
				let longitude = 360.0 * unit(seed + 1) - 180.0;
				let latitude = height.asin().to_degrees();
				let on = |outlines: &[&[i16]], boxes: &[(f32, f32, f32, f32)]| {
					inside_any(outlines, boxes, longitude, latitude)
				};
				if !on(LAND, &land) || on(WATER, &water) || on(ICE, &ice) {
					return None;
				}
				Some(GroundDot {
					at: surface(longitude.to_radians(), latitude.to_radians()),
					latitude,
					dry: dryness(longitude, latitude),
					tone: 2.0 * unit(seed + 2) - 1.0,
					size: DOT_SIZE.0 + (DOT_SIZE.1 - DOT_SIZE.0) * unit(seed + 3),
				})
			})
			.collect()
	})
}

/// Paint the ground's texture (see [`ground_dots`]) on the side of the globe facing the
/// camera, fading out towards its edge.
fn paint_ground_dots(camera: Camera, colors: EarthColors, window: &mut Window) {
	for dot in ground_dots() {
		let Some(fade) = edge_fade(camera, dot.at) else {
			continue;
		};
		let (x, y) = project(camera, dot.at);
		let color = colors.ground(dot).opacity(DOT_ALPHA * fade);
		// Soft-edged like a cloud puff, and squeezed the same way near the globe's edge.
		paint_puff(
			window,
			x,
			y,
			puff_width(camera, x, y, dot.size),
			PUFF_BLUR,
			color,
		);
	}
}

/// The camera's exposure for this view, like a camera adjusting to the light: below 1 it
/// darkens the picture, above 1 it lifts it. Looking at the day side dims it a little, the sun
/// in the frame dims it more, and looking at the night side lifts it, so city lights and stars
/// glow brighter. The view only changes slowly, so the exposure eases along with it.
fn exposure(camera: Camera, sky: Sky) -> f32 {
	let day = dot(camera.eye, sky.sun);
	let adjusted = 1.0 - EXPOSE_DAY * day.max(0.0) + EXPOSE_NIGHT * (-day).max(0.0)
		- EXPOSE_SUN * sun_in_frame(camera, sky.sun);
	adjusted.clamp(EXPOSURE.0, EXPOSURE.1)
}

/// How much the sun in direction `sun` is in the frame: 1 inside the band and clear of the
/// globe, fading to 0 as it moves out of the band or behind the globe.
fn sun_in_frame(camera: Camera, sun: Vector) -> f32 {
	let Some((x, y)) = project_far(camera, sun) else {
		return 0.0;
	};
	let margin = 0.1 * camera.sky_radius();
	let inside = |offset: f32, half: f32| smoothstep(half + margin, half - margin, offset.abs());
	inside(x - camera.centre_x, camera.half_width)
		* inside(y - camera.centre_y, camera.half_height)
		* smoothstep(0.98, 1.06, from_globe(camera, x, y))
}

/// Paint the camera's `exposure` (see [`exposure`]) over the globe: a see-through dark
/// layer to dim it, or a faint glow of air color to lift its darkest parts.
fn paint_exposure(camera: Camera, exposure: f32, colors: EarthColors, window: &mut Window) {
	let layer = if exposure < 1.0 {
		hsla(0.0, 0.0, 0.0, 1.0 - exposure)
	} else {
		colors.air().opacity(EXPOSURE_LIFT * (exposure - 1.0))
	};
	paint_disc(camera, layer, window);
}

/// Paint `scene` into `bounds` in `colors`, with the sun and Moon where `sky` says (see
/// [`sky_now`]): space with its stars, the Moon and the sun, the atmosphere's halo, the globe
/// (sea, land, day and night, city lights), the glint on the sea, the rim of air, the sun's
/// glow spilling over the globe, and the sunrise flash.
///
/// Everything made of many dots or soft glows is painted in a layer (`paint_layer`) covering the
/// whole band. GPUI decides itself what to send to the GPU together, and without the layers it
/// mixes the dots in between the paths (land, shade, haze). Every switch back to paths makes the
/// GPU clear and smooth a picture as big as the window, which is slow on small GPUs; the layers
/// keep the paths together. The paths themselves must stay out of layers: GPUI takes shapes in
/// one layer not to overlap, and would blend see-through ones twice.
pub fn paint_earth(
	bounds: Bounds<Pixels>,
	scene: EarthScene,
	sky: Sky,
	colors: EarthColors,
	window: &mut Window,
) {
	let sun = sky.sun;
	// The same sun, for lighting the round globe (see `stretched_unit`).
	let sunlight = stretched_unit(sun);
	window.paint_quad(fill(bounds, colors.space()));
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let (view, dark) = scene.view();
	let camera = Camera::new(
		view,
		scene.camera_longitude(longitude_of(sun)),
		scene.globe_share(),
		f32::from(bounds.origin.x),
		f32::from(bounds.origin.y),
		width,
		height,
	);
	let exposure = exposure(camera, sky);
	let map = globe_map();
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		paint_stars(bounds, camera, sky.stars, exposure, colors, window);
		paint_moon(camera, sky, colors, window);
		window.paint_layer(|window| paint_sun(camera, sky, colors, window));
		paint_atmosphere(camera, sunlight, colors, window);
		paint_disc(camera, colors.sea(), window);
		paint_sea_depths(camera, colors, window);
		paint_shelf(camera, colors, window);
		paint_sea_glint(camera, sky, scene.time, colors, window);
		paint_ground(camera, &map.land, colors.land(), window);
		paint_relief(camera, sun, colors, window);
		paint_dry_land(camera, colors, window);
		paint_layer(
			&layer_shapes(camera, &map.snow),
			(0.0, 0.0),
			colors.snow(),
			window,
		);
		paint_ground(camera, &map.ice, colors.ice(), window);
		paint_ground(camera, &map.water, colors.sea(), window);
		window.paint_layer(|window| paint_ground_dots(camera, colors, window));
		let puffs = cloud_puffs(scene.time);
		window.paint_layer(|window| paint_cloud_shadows(camera, sunlight, &puffs, window));
		paint_shade(camera, sunlight, night_light(sky), colors, window);
		paint_twilight_glow(camera, sunlight, colors, window);
		let towns = seen_towns(camera, sunlight, bounds);
		// The threads are paths, so they stay out of the layer (see above).
		paint_threads(camera, &towns, exposure, colors, window);
		window.paint_layer(|window| paint_city_glows(camera, &towns, exposure, colors, window));
		paint_towns(camera, &towns, exposure, colors, window);
		window.paint_layer(|window| paint_moon_glint(camera, sky, exposure, colors, window));
		// The haze is drawn under the clouds: they stand above most of the air.
		paint_haze(camera, sunlight, colors, window);
		window.paint_layer(|window| paint_clouds(camera, sunlight, &puffs, colors, window));
		paint_exposure(camera, exposure, colors, window);
		window.paint_layer(|window| paint_land_glint(camera, sky, colors, window));
		paint_rim(camera, sunlight, colors, window);
		window.paint_layer(|window| paint_sun_spill(camera, sky, colors, window));
		window.paint_layer(|window| paint_sunrise(camera, sky, colors, window));
		if dark > 0.0 {
			window.paint_quad(fill(bounds, colors.space().opacity(dark)));
		}
	});
}

/// The filled shape inside `outlines` (several outlines make one shape, where an outline
/// inside another cuts a hole), or `None` if there is nothing to draw.
fn fill_path(outlines: &[&[Point<Pixels>]]) -> Option<Path> {
	fill_path_by(outlines, FillRule::EvenOdd)
}

/// Like [`fill_path`], with `fill_rule` saying which parts of overlapping outlines are filled.
fn fill_path_by(outlines: &[&[Point<Pixels>]], fill_rule: FillRule) -> Option<Path> {
	let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule }));
	let mut any = false;
	for outline in outlines {
		let Some((first, rest)) = outline.split_first() else {
			continue;
		};
		if rest.len() < 2 {
			continue;
		}
		path.move_to(*first);
		for p in rest {
			path.line_to(*p);
		}
		path.close();
		any = true;
	}
	if !any {
		return None;
	}
	path.build().ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn camera_at(longitude: f32) -> Camera {
		Camera::new(VIEWS[0], longitude, GLOBE_SHARE, 0.0, 0.0, 800.0, 400.0)
	}

	fn close(a: Vector, b: Vector) -> bool {
		length(plus(a, scaled(b, -1.0))) < 1e-5
	}

	#[test]
	fn the_land_data_is_well_formed() {
		assert!(LAND.len() > 100);
		for outline in LAND.iter().chain(WATER) {
			assert!(outline.len() >= 6 && outline.len() % 2 == 0);
			for &[lon, lat] in outline.as_chunks::<2>().0 {
				assert!((-18000..=18000).contains(&lon), "longitude {lon}");
				assert!((-9000..=9000).contains(&lat), "latitude {lat}");
			}
		}
	}

	#[test]
	fn known_places_are_land_or_sea() {
		assert!(on_land(134.0, -25.0), "the middle of Australia");
		assert!(on_land(20.0, 10.0), "Chad, in Africa");
		assert!(on_land(-100.0, 40.0), "Kansas");
		assert!(!on_land(-150.0, 0.0), "the middle of the Pacific");
		assert!(!on_land(-30.0, 30.0), "the Atlantic");
		assert!(!on_land(51.0, 42.0), "the Caspian Sea");
	}

	#[test]
	fn surface_points_lie_where_expected() {
		assert!(close(surface(0.0, 0.0), (0.0, 0.0, 1.0)));
		assert!(close(surface(TAU / 4.0, 0.0), (1.0, 0.0, 0.0)));
		assert!(close(surface(0.3, TAU / 4.0), (0.0, 1.0, 0.0)));
	}

	#[test]
	fn the_point_under_the_camera_is_drawn_in_the_middle() {
		let c = camera_at(0.5);
		// The ground on the line from the Earth's middle to the camera. (On the flattened Earth
		// its latitude on a map is a little different from the camera's angle.)
		let (x, y) = project(c, c.round.eye);
		assert!((x - 400.0).abs() < 1e-3 && (y - 200.0).abs() < 1e-3);
	}

	#[test]
	fn east_is_right_and_north_is_up() {
		let c = camera_at(0.0);
		let (east, _) = project(c, surface(0.2, CAMERA_LATITUDE));
		let (_, north) = project(c, surface(0.0, CAMERA_LATITUDE + 0.2));
		assert!(east > 400.0);
		assert!(north < 200.0);
	}

	#[test]
	fn the_globe_fills_its_share_of_the_band() {
		let c = camera_at(0.0);
		assert!((c.screen_radius() - GLOBE_SHARE * 400.0 / 2.0).abs() < 1e-3);
	}

	#[test]
	fn the_globe_is_flattened_from_pole_to_pole_like_the_earth() {
		// Seen from above the equator with north up, at every longitude, and from over a pole.
		let level = View {
			latitude: 0.0,
			roll: 0.0,
			scale: 1.0,
			shift: (0.0, 0.0),
		};
		let camera = |view: View, longitude: f32| {
			Camera::new(view, longitude, GLOBE_SHARE, 0.0, 0.0, 20_000.0, 20_000.0)
		};
		let radius_at = |c: Camera, angle: f32| {
			let (x, y) = project(c, limb_at(c, angle));
			(x - c.centre_x).hypot(y - c.centre_y)
		};
		for longitude in [0.0, 1.0, 2.5, -2.0] {
			let c = camera(level, longitude);
			let (equator, pole) = (radius_at(c, 0.0), radius_at(c, TAU / 4.0));
			assert!((equator - c.screen_radius()).abs() < 0.02, "{equator}");
			let flattening = (equator - pole) / equator;
			assert!((1.0 / flattening - 298.257).abs() < 1.0, "{flattening}");
			// On the real Earth, 6,378 km from middle to equator, that is about 21 km.
			assert!((flattening * 6378.0 - 21.4).abs() < 0.1);
		}
		// Looking straight down on a pole, the globe is a true circle.
		let over_pole = camera(
			View {
				latitude: TAU / 4.0 - 0.001,
				..level
			},
			0.0,
		);
		let first = radius_at(over_pole, 0.0);
		for step in 1..8 {
			let radius = radius_at(over_pole, step as f32 * TAU / 8.0);
			assert!((radius / first - 1.0).abs() < 1e-5, "{radius} and {first}");
		}
	}

	#[test]
	fn map_places_face_the_way_their_latitude_says() {
		for latitude in [-1.4, -0.8, 0.0, 0.3, 0.8, 1.2] {
			let p = map_place(0.7, latitude);
			assert!((length(p) - 1.0).abs() < 1e-6, "on the round globe");
			// The squashed globe's ground there points along the round globe's, stretched.
			let up = stretched_unit(p);
			assert!(close(up, surface(0.7, latitude)), "{latitude}");
		}
	}

	#[test]
	fn the_sun_lights_the_flattened_ground_the_right_way() {
		// The sun at midsummer, midwinter, an equinox and in between.
		for declination in [23.44_f32, -23.44, 0.0, 10.0] {
			let sun = surface(0.4, declination.to_radians());
			let sunlight = stretched_unit(sun);
			for i in 0..72 {
				for j in -17..=17 {
					let p = surface(i as f32 * TAU / 72.0, j as f32 * TAU / 72.0);
					let actual = dot(stretched_unit(p), sun);
					let used = dot(p, sunlight);
					assert!((used - actual).abs() <= 0.004 * actual.abs() + 1e-6);
				}
			}
			// Where the sun is exactly on the horizon, there is no error at all.
			let along = normalised(cross(sunlight, (0.0, 1.0, 0.0)));
			let across = cross(sunlight, along);
			for step in 0..36 {
				let (sin, cos) = (step as f32 * TAU / 36.0).sin_cos();
				let p = plus(scaled(along, cos), scaled(across, sin));
				assert!(dot(stretched_unit(p), sun).abs() < 1e-6);
			}
		}
	}

	#[test]
	fn the_sun_sets_just_below_the_horizon() {
		assert!((SUNSET - (-0.833_f32).to_radians().sin()).abs() < 1e-5);
		// The warmest light is right at sunset, and it is dark by the last layer of shade.
		assert!(sunset_tint(SUNSET) > sunset_tint(SUNSET + 0.01));
		assert!(sunset_tint(SUNSET) > sunset_tint(SUNSET - 0.01));
		assert!((brightness(SHADE_REACH.cos()) - NIGHT).abs() < 1e-6);
		// Away from sunset the day side is as bright as ever.
		let day = DAY_FLOOR + (1.0 - DAY_FLOOR) * 0.5_f32.powf(DAY_CURVE);
		assert!((brightness(0.5) - day).abs() < 1e-6);
	}

	#[test]
	fn the_edge_is_where_the_camera_just_grazes_the_ground() {
		// From every view, the line from the camera to an edge point runs along the ground
		// there: at right angles to the way the squashed ground faces.
		for view in VIEWS {
			let c = Camera::new(view, 0.8, GLOBE_SHARE, 0.0, 0.0, 800.0, 400.0);
			for step in 0..36 {
				let p = limb_at(c, step as f32 * TAU / 36.0);
				let up = stretched_unit(p);
				let to_camera = plus(scaled(c.eye, CAMERA_DISTANCE), scaled(squashed(p), -1.0));
				assert!(dot(up, to_camera).abs() < 1e-5);
			}
		}
	}

	#[test]
	fn edge_points_land_on_the_globes_edge() {
		let c = camera_at(1.0);
		for step in 0..36 {
			let p = limb_at(c, step as f32 * TAU / 36.0);
			assert!((length(p) - 1.0).abs() < 1e-5, "on the surface");
			assert!(
				(dot(p, c.round.eye) - c.round.horizon).abs() < 1e-5,
				"on the visible edge"
			);
			let (x, y) = project(c, p);
			let share = from_globe(c, x, y);
			assert!((share - 1.0).abs() < 0.01 / c.screen_radius(), "{share}");
		}
	}

	#[test]
	fn hidden_points_slide_onto_the_edge() {
		let c = camera_at(0.0);
		let behind = surface(2.5, -0.4);
		assert!(dot(behind, c.round.eye) < c.round.horizon);
		let slid = limb_point(c, behind);
		assert!((dot(slid, c.round.eye) - c.round.horizon).abs() < 1e-5);
		assert!((length(slid) - 1.0).abs() < 1e-5);
		// Straight behind the middle still gives a point on the edge.
		let opposite = scaled(c.round.eye, -1.0);
		let slid = limb_point(c, opposite);
		assert!((dot(slid, c.round.eye) - c.round.horizon).abs() < 1e-5);
	}

	/// How `camera` sees the flat outline `lon_lat`: `None` if it encloses nothing or is hidden.
	fn seen(camera: Camera, lon_lat: &[i16]) -> Option<Vec<Vec<Point<Pixels>>>> {
		outline_points(camera, &Outline::new(lon_lat)?)
	}

	#[test]
	fn outlines_never_leave_the_globe() {
		for longitude in [0.0, 1.3, 2.9, -2.0] {
			let c = camera_at(longitude);
			let mut drawn = 0;
			for outline in LAND {
				let Some(points) = seen(c, outline) else {
					continue;
				};
				drawn += 1;
				for p in points.into_iter().flatten() {
					let (x, y) = (f32::from(p.x), f32::from(p.y));
					let share = from_globe(c, x, y);
					assert!(share <= 1.0 + 0.01 / c.screen_radius(), "{share}");
				}
			}
			assert!(drawn > 0, "something is visible from {longitude}");
		}
	}

	/// Whether `(x, y)` is inside the filled outline `points` on screen, filled the way GPUI
	/// fills paths (a point is inside if a line from it crosses the outline an odd number of
	/// times).
	fn filled_at(points: &[Point<Pixels>], x: f32, y: f32) -> bool {
		let mut inside = false;
		for (i, a) in points.iter().enumerate() {
			let b = points[(i + 1) % points.len()];
			let (x1, y1, x2, y2) = (
				f32::from(a.x),
				f32::from(a.y),
				f32::from(b.x),
				f32::from(b.y),
			);
			if (y1 > y) != (y2 > y) && x < x1 + (y - y1) / (y2 - y1) * (x2 - x1) {
				inside = !inside;
			}
		}
		inside
	}

	#[test]
	fn land_is_drawn_where_the_map_has_land_from_every_side() {
		// Turn the camera right round. From each side, check places across the visible globe
		// are drawn as land exactly where the map says land is (allowing a few near coasts,
		// where the map's straight edges and the drawing's straight edges differ slightly).
		for turn in 0..180 {
			let c = camera_at(turn as f32 * TAU / 180.0);
			let outlines: Vec<Vec<Point<Pixels>>> =
				LAND.iter().filter_map(|o| seen(c, o)).flatten().collect();
			let (mut checked, mut wrong) = (0, 0);
			for lat in (-80..=80).step_by(8) {
				for lon in (-180..180).step_by(8) {
					let (lon, lat) = (lon as f32, lat as f32);
					let place = map_place(lon.to_radians(), lat.to_radians());
					if dot(place, c.round.eye) < c.round.horizon + 0.15
						|| WATER.iter().any(|w| inside(w, lon, lat))
					{
						continue;
					}
					let (x, y) = project(c, place);
					let drawn = outlines.iter().any(|o| filled_at(o, x, y));
					checked += 1;
					wrong += usize::from(drawn != on_land(lon, lat));
				}
			}
			assert!(
				wrong * 10 < checked,
				"from camera turn {turn}: {wrong} of {checked} places drawn wrongly"
			);
		}
	}

	#[test]
	fn the_kept_map_is_exactly_the_flat_map() {
		let map = globe_map();
		let layers = [
			(&map.land, LAND),
			(&map.water, WATER),
			(&map.ice, ICE),
			(&map.dry_land[0], DRY_GRASSLAND),
			(&map.dry_land[1], NEAR_DESERT),
			(&map.dry_land[2], SAND),
			(&map.snow, SNOW),
			(&map.shelf, SHELF),
			(&map.sea_depths[0], DEEP_SEA),
			(&map.sea_depths[1], DEEPEST_SEA),
			(&map.relief[0], HILLS),
			(&map.relief[1], HIGHLANDS),
			(&map.relief[2], HIGH_MOUNTAINS),
		];
		for (kept, flat) in layers {
			// Outlines that enclose nothing are left out; the rest keep their order.
			let flat: Vec<&[[i16; 2]]> = flat
				.iter()
				.map(|o| o.as_chunks::<2>().0)
				.filter(|pairs| signed_area(pairs) != 0.0)
				.collect();
			assert_eq!(kept.len(), flat.len());
			for (outline, pairs) in kept.iter().zip(flat) {
				assert_eq!(outline.anticlockwise, goes_anticlockwise(pairs));
				let places: Vec<Vector> = pairs
					.iter()
					.map(|&[lon, lat]| {
						map_place(degrees(lon).to_radians(), degrees(lat).to_radians())
					})
					.collect();
				// Exactly equal, not just close: keeping the points loses no precision.
				assert_eq!(outline.points, places);
			}
		}
	}

	#[test]
	fn outlines_know_which_way_round_they_go() {
		// A square walked east, north, west, south is anticlockwise; backwards, clockwise.
		let square = [[0, 0], [1000, 0], [1000, 1000], [0, 1000]];
		assert!(goes_anticlockwise(&square));
		let backwards: Vec<[i16; 2]> = square.iter().rev().copied().collect();
		assert!(!goes_anticlockwise(&backwards));
	}

	#[test]
	fn an_outline_entirely_behind_is_skipped() {
		// A small square around longitude 180 on the equator, seen from longitude 0.
		let square = [17900, -100, 17900, 100, -17900, 100, -17900, -100];
		assert!(seen(camera_at(0.0), &square).is_none());
		assert!(seen(camera_at(TAU / 2.0), &square).is_some());
	}

	#[test]
	fn hidden_stretches_follow_the_edge() {
		// A band of latitude half hidden: its hidden part is drawn along the edge, with no gap
		// between neighbouring points much bigger than one arc step.
		let c = camera_at(0.0);
		// Every 10 degrees round the world, along 5 degrees north, then back along 5 south.
		let longitudes: Vec<i16> = (-18000..=18000).step_by(1000).collect();
		let mut band = Vec::new();
		for &lon in &longitudes {
			band.extend([lon, 500]);
		}
		for &lon in longitudes.iter().rev() {
			band.extend([lon, -500]);
		}
		let shapes = seen(c, &band).expect("half of it faces the camera");
		assert_eq!(shapes.len(), 1, "one visible stretch makes one shape");
		let longest = shapes[0]
			.windows(2)
			.map(|w| {
				let (dx, dy) = (f32::from(w[1].x - w[0].x), f32::from(w[1].y - w[0].y));
				(dx * dx + dy * dy).sqrt()
			})
			.fold(0.0, f32::max);
		assert!(longest < c.screen_radius() * 0.3, "longest step {longest}");
	}

	#[test]
	fn playing_turns_the_globe_and_pausing_freezes_it() {
		let mut scene = EarthScene::default();
		let start = scene.camera_longitude(0.0);
		assert!(scene.advance(Duration::from_millis(500), Transport::Playing));
		scene.advance(Duration::from_millis(500), Transport::Playing);
		let turned = scene.camera_longitude(0.0);
		assert!(turned != start);
		assert!(!scene.advance(Duration::from_secs(1), Transport::Paused));
		assert_eq!(scene.camera_longitude(0.0), turned);
	}

	/// The sun's latitude (degrees) at `unix_seconds`.
	fn sun_latitude(unix_seconds: f64) -> f32 {
		sun_direction(unix_seconds).1.asin().to_degrees()
	}

	#[test]
	fn the_sun_follows_the_seasons() {
		// The June and December solstices and the March equinox of 2024.
		assert!((sun_latitude(1_718_916_660.0) - 23.44).abs() < 0.1);
		assert!((sun_latitude(1_734_772_800.0) + 23.44).abs() < 0.1);
		assert!(sun_latitude(1_710_903_960.0).abs() < 0.1);
	}

	#[test]
	fn noon_follows_the_clock() {
		// Mid-April, when sundials and clocks agree: at 12:00 UTC the sun is over Greenwich,
		// and six hours later a quarter of the way round to the west.
		let noon = longitude_of(sun_direction(1_713_182_400.0)).to_degrees();
		let evening = longitude_of(sun_direction(1_713_204_000.0)).to_degrees();
		assert!(noon.abs() < 1.0, "{noon}");
		assert!((evening + 90.0).abs() < 1.0, "{evening}");
	}

	#[test]
	fn the_camera_starts_on_the_evening_side() {
		let scene = EarthScene::default();
		assert!((scene.camera_longitude(1.0) - 1.0 - VIEW_OFFSET).abs() < 1e-6);
	}

	#[test]
	fn brightness_falls_from_noon_through_twilight_to_night() {
		assert!((brightness(1.0) - 1.0).abs() < 1e-6);
		let mut last = 2.0;
		for step in 0..=100 {
			let facing = 1.0 - step as f32 * 0.02;
			let b = brightness(facing);
			assert!(
				b <= last + 1e-6,
				"brighter further from the sun at {facing}"
			);
			last = b;
		}
		assert!((brightness(-0.5) - NIGHT).abs() < 1e-6);
	}

	#[test]
	fn the_layers_add_up_to_the_brightness() {
		// The light left after every layer that covers a band matches the band's brightness,
		// on a dark night and a moonlit one.
		for night in [NIGHT, NIGHT + MOONLIGHT] {
			let layers = shade_layers(night);
			let mut left = 1.0;
			for (k, (_, alpha)) in layers.iter().enumerate() {
				assert!((0.0..=1.0).contains(alpha));
				left *= 1.0 - alpha;
				let angle = SHADE_REACH * (k as f32 + 1.5) / SHADE_LAYERS as f32;
				let target = if k + 1 == SHADE_LAYERS {
					night
				} else {
					lifted(brightness(angle.cos()), night)
				};
				assert!(
					(left - target).abs() < 1e-4,
					"layer {k}: {left} vs {target}"
				);
			}
		}
	}

	#[test]
	fn grouped_layers_are_as_dark_as_the_layers_one_by_one() {
		let layers = shade_layers(NIGHT);
		let one_by_one: f32 = layers.iter().map(|(_, alpha)| 1.0 - alpha).product();
		let grouped: f32 = layers
			.chunks(SHADE_GROUP)
			.map(|group| 1.0 - group_opacity(group)[group.len() - 1])
			.product();
		assert!(
			(one_by_one - grouped).abs() < 1e-5,
			"{one_by_one} vs {grouped}"
		);
	}

	#[test]
	fn haze_rings_never_cross() {
		let layers = haze_layers();
		for k in 1..layers.len() {
			let (a, b) = (layers[k - 1].0, layers[k].0);
			let reach = (haze_wobble(&layers, k - 1) + haze_wobble(&layers, k)) / 2.0;
			assert!(a + reach <= b + 1e-6, "rings {} and {k}", k - 1);
		}
	}

	#[test]
	fn turning_tells_clockwise_from_anticlockwise() {
		let mut square = vec![
			point(px(0.0), px(0.0)),
			point(px(2.0), px(0.0)),
			point(px(2.0), px(2.0)),
			point(px(0.0), px(2.0)),
		];
		// On screen, y grows downwards: right, down, left is clockwise.
		assert_eq!(turning(&square), 8.0);
		square.reverse();
		assert_eq!(turning(&square), -8.0);
	}

	#[test]
	fn moonlight_lifts_the_night_but_not_the_day() {
		assert!((lifted(1.0, NIGHT + MOONLIGHT) - 1.0).abs() < 1e-6);
		assert!((lifted(NIGHT, NIGHT + MOONLIGHT) - (NIGHT + MOONLIGHT)).abs() < 1e-6);
		let sun = surface(0.0, 0.0);
		let new_moon = Sky {
			sun,
			moon: sun,
			stars: 0.0,
		};
		let full_moon = Sky {
			sun,
			moon: scaled(sun, -1.0),
			stars: 0.0,
		};
		assert!((night_light(new_moon) - NIGHT).abs() < 1e-6);
		assert!((night_light(full_moon) - (NIGHT + MOONLIGHT)).abs() < 1e-6);
	}

	#[test]
	fn the_haze_thickens_towards_the_edge() {
		assert!(haze_at(0.0).abs() < 1e-6);
		assert!(haze_at(0.5) < haze_at(0.9) && haze_at(0.9) < haze_at(0.99));
		assert!(haze_at(1.0) <= HAZE_ALPHA);
		// The haze left after every ring that covers a band matches the band's haze.
		let layers = haze_layers();
		let mut clear = 1.0;
		for (k, &(start, alpha)) in layers.iter().enumerate() {
			assert!((0.0..=1.0).contains(&alpha) && (0.0..1.0).contains(&start));
			clear *= 1.0 - alpha;
			let next = layers.get(k + 1).map_or(1.0, |&(next, _)| next);
			let target = haze_at((start + next) / 2.0);
			assert!((1.0 - clear - target).abs() < 1e-4, "ring {k}");
		}
	}

	#[test]
	fn the_middle_of_the_globe_stays_clear_of_haze() {
		// Under about one step of the screen's colors over the middle half, so it can't
		// show as round bands there.
		assert!(haze_at(0.5) < 0.01, "{}", haze_at(0.5));
		// But it still builds up to most of its strength near the edge.
		assert!(haze_at(0.95) > 0.75 * HAZE_ALPHA, "{}", haze_at(0.95));
	}

	#[test]
	fn haze_rings_wobble_but_stay_near_their_place() {
		let c = camera_at(0.0);
		let radius = c.screen_radius();
		let round = wobbly_ring(c, 0.8, 0.0, 3);
		let wobbly = wobbly_ring(c, 0.8, 0.02, 3);
		assert_eq!(round, ring(c, 0.8));
		assert_ne!(wobbly, round);
		assert_eq!(wobbly, wobbly_ring(c, 0.8, 0.02, 3));
		for p in &wobbly {
			let reach = from_globe(c, f32::from(p.x), f32::from(p.y));
			assert!((reach - 0.8).abs() <= 0.01 + 1e-4, "{reach}");
		}
		assert!(radius > 0.0);
	}

	#[test]
	fn haze_reach_undoes_haze_at() {
		// Only where the haze is still building up: by the very edge it is at full strength,
		// so every place there has the same haze and the reach can't be told apart.
		for reach in [0.0, 0.3, 0.6, 0.9, 0.95] {
			assert!((haze_reach(haze_at(reach)) - reach).abs() < 1e-3, "{reach}");
		}
	}

	#[test]
	fn the_haze_fades_in_without_a_visible_step() {
		// It starts at the very middle, almost clear, rather than with a ring of haze...
		let layers = haze_layers();
		assert_eq!(layers[0].0, 0.0);
		assert!(layers[0].1 < 0.01, "{}", layers[0].1);
		// ...and each ring adds too little to see a step between them.
		let mut last = 0.0;
		for (k, &(start, _)) in layers.iter().enumerate() {
			let next = layers.get(k + 1).map_or(1.0, |&(next, _)| next);
			let haze = haze_at((start + next) / 2.0);
			assert!(haze - last < 0.02, "ring {k} steps by {}", haze - last);
			last = haze;
		}
	}

	#[test]
	fn shade_covers_the_right_side() {
		let c = camera_at(0.0);
		// Sun behind the camera: the facing side is all day, and deep night is out of sight.
		assert_eq!(shade_shape(c, c.eye, -0.2), Shade::Nothing);
		// Sun behind the globe: the facing side is all night.
		assert_eq!(shade_shape(c, scaled(c.eye, -1.0), -0.2), Shade::Disc);
		// Sun behind the camera, but a threshold near 1: everything but a spot is darkened.
		assert!(matches!(shade_shape(c, c.eye, 0.95), Shade::Outside(_)));
		// Sun off to the east: night is on the west, inside an outline.
		let east = surface(TAU / 4.0, CAMERA_LATITUDE);
		let Shade::Inside(outline) = shade_shape(c, east, 0.0) else {
			panic!("expected an outline");
		};
		let mean_x: f32 =
			outline.iter().map(|p| f32::from(p.x)).sum::<f32>() / outline.len() as f32;
		assert!(
			mean_x < c.centre_x,
			"night should be on the west (left) side"
		);
	}

	#[test]
	fn shade_outlines_stay_on_the_globe() {
		let c = camera_at(0.4);
		for (threshold, _) in shade_layers(NIGHT) {
			for sun_longitude in [0.0, 1.0, 2.0, 3.0, 4.0, 5.0] {
				let sun = surface(sun_longitude, 0.3);
				let outline = match shade_shape(c, sun, threshold) {
					Shade::Inside(o) | Shade::Outside(o) => o,
					Shade::Nothing | Shade::Disc => continue,
				};
				for p in outline {
					let (x, y) = (f32::from(p.x), f32::from(p.y));
					let share = from_globe(c, x, y);
					assert!(share <= 1.0 + 0.05 / c.screen_radius(), "{share}");
				}
			}
		}
	}

	#[test]
	fn the_moon_lines_up_with_the_sun_at_new_and_full_moon() {
		// The total solar eclipse of 8 April 2024, and the full moon of 23 April 2024.
		let new = 1_712_600_460.0;
		let full = 1_713_916_140.0;
		assert!(dot(moon_direction(new), sun_direction(new)) > 0.99);
		assert!(dot(moon_direction(full), sun_direction(full)) < -0.98);
	}

	/// The brightness of the cell of [`MOON_FACE`] where the Moon's `longitude` and `latitude`
	/// (degrees) are, on its near side.
	fn moon_cell_at(longitude: f32, latitude: f32) -> u8 {
		let (lon, lat) = (longitude.to_radians(), latitude.to_radians());
		let (east, north) = (lat.cos() * lon.sin(), lat.sin());
		let cells = MOON_FACE_CELLS as f32;
		let column = ((east + 1.0) / 2.0 * cells) as usize;
		let row = ((1.0 - north) / 2.0 * cells) as usize;
		MOON_FACE[row][column]
	}

	#[test]
	fn the_moon_face_data_is_a_round_disc() {
		let cells = MOON_FACE_CELLS;
		let on_moon = MOON_FACE.iter().flatten().filter(|&&b| b > 0).count();
		// About a quarter of pi of the square grid is inside the circle.
		let expected = std::f32::consts::FRAC_PI_4 * (cells * cells) as f32;
		assert!(
			(on_moon as f32 - expected).abs() < 0.03 * expected,
			"{on_moon} cells"
		);
		// Every cell whose middle is inside the disc has a brightness, and no other does.
		for (row, values) in MOON_FACE.iter().enumerate() {
			for (column, &value) in values.iter().enumerate() {
				let (e, n) = moon_cell_middle(row, column);
				assert_eq!(value > 0, e * e + n * n <= 1.0, "cell {row}, {column}");
			}
		}
	}

	#[test]
	fn the_moon_seas_are_dark_and_where_they_belong() {
		// West and east: Mare Nubium is dark, the highlands mirrored east of it are bright.
		assert!(moon_cell_at(-17.0, -21.0) + 40 < moon_cell_at(17.0, -21.0));
		// North and south: Mare Imbrium is dark, the highlands mirrored south of it bright.
		assert!(moon_cell_at(-16.0, 33.0) + 40 < moon_cell_at(-16.0, -33.0));
		// Mare Tranquillitatis, where Apollo 11 landed, is one of the darkest seas.
		assert!(moon_cell_at(31.0, 8.5) < 110);
	}

	#[test]
	fn the_moon_face_is_square_to_our_line_of_sight() {
		let now = 1_766_300_000.0;
		let moon = moon_direction(now);
		let face = moon_face(moon, star_turn(now));
		for axis in [face.east, face.north, face.toward_earth] {
			assert!((length(axis) - 1.0).abs() < 1e-4);
		}
		assert!(dot(face.east, face.north).abs() < 1e-4);
		assert!(dot(face.east, moon).abs() < 1e-4);
		assert!(dot(face.north, moon).abs() < 1e-4);
		assert!(close(face.toward_earth, scaled(moon, -1.0)));
		// The Moon's north is roughly the sky's north.
		assert!(face.north.1 > 0.85);
		// Its east (Mare Crisium's side) faces the sky's west, as seen from the Earth: the
		// sky's east at the Moon is `cross(north pole, moon)`.
		assert!(dot(face.east, normalised(cross((0.0, 1.0, 0.0), moon))) < -0.85);
	}

	#[test]
	fn the_moon_is_flat_when_full_and_dark_past_its_shadow_line() {
		// Full: the sun behind us lights every patch evenly, from the middle to the edge.
		for facing in [1.0, 0.5, 0.1] {
			assert!((moon_shade(facing, facing) - 1.0).abs() < 1e-6);
		}
		// Facing away from the sun: dark.
		assert_eq!(moon_shade(-0.2, 1.0), 0.0);
		assert_eq!(moon_shade(0.0, 1.0), 0.0);
		// Half: the middle of the face is lit at a slant, dimmer near the shadow line.
		assert!(moon_shade(0.2, 0.98) < moon_shade(0.7, 0.7));
		assert!(moon_shade(0.2, 0.98) > 0.0);
	}

	#[test]
	fn the_sun_is_unchanged_by_sharing_the_sky_maths() {
		// Same checks as before the Moon arrived: seasons and noon.
		assert!((sun_latitude(1_718_916_660.0) - 23.44).abs() < 0.1);
		let noon = longitude_of(sun_direction(1_713_182_400.0)).to_degrees();
		assert!(noon.abs() < 1.0);
	}

	#[test]
	fn far_things_ahead_are_drawn_and_behind_are_not() {
		let c = camera_at(0.0);
		// Straight past the globe, away from the camera: drawn in the middle.
		let (x, y) = project_far(c, scaled(c.eye, -1.0)).expect("ahead of the camera");
		assert!((x - c.centre_x).abs() < 1e-3 && (y - c.centre_y).abs() < 1e-3);
		assert!(from_globe(c, x, y) < 1.0, "hidden behind the globe");
		// Behind the camera: not drawn.
		assert!(project_far(c, c.eye).is_none());
	}

	#[test]
	fn the_camera_glides_in_and_out_smoothly() {
		let mut scene = EarthScene::default();
		assert!((scene.globe_share() - GLOBE_SHARE).abs() < 1e-6);
		let (mut nearest, mut furthest, mut last) = (0.0_f32, f32::MAX, scene.globe_share());
		for _ in 0..(GLIDE_PERIOD as usize) {
			scene.time += 1.0;
			let share = scene.globe_share();
			assert!((share - last).abs() < 0.02, "a jump from {last} to {share}");
			(nearest, furthest, last) = (nearest.max(share), furthest.min(share), share);
		}
		// In until the globe overflows the band, out until it is under half its height.
		assert!(nearest > 1.1 && furthest < 0.5, "{furthest}..{nearest}");
	}

	#[test]
	fn gliding_in_enlarges_the_globe_but_not_the_sky() {
		let far = Camera::new(VIEWS[0], 0.3, 0.5, 0.0, 0.0, 800.0, 400.0);
		let near = Camera::new(VIEWS[0], 0.3, 1.0, 0.0, 0.0, 800.0, 400.0);
		assert!((near.screen_radius() - 2.0 * far.screen_radius()).abs() < 1e-3);
		// A star just beside the globe, in front of the camera.
		let star = normalised(plus(scaled(far.eye, -1.0), scaled(far.right, 0.3)));
		assert!(project_far(far, star).is_some());
		assert_eq!(project_far(far, star), project_far(near, star));
		assert_eq!(far.sky_radius(), near.sky_radius());
	}

	#[test]
	fn exposure_dims_for_the_day_and_the_sun_and_lifts_for_the_night() {
		let c = camera_at(0.0);
		let over_day = Sky {
			sun: c.eye,
			moon: c.up,
			stars: 0.0,
		};
		let over_night = Sky {
			sun: scaled(c.eye, -1.0),
			moon: c.up,
			stars: 0.0,
		};
		assert!(exposure(c, over_day) < 1.0);
		assert!(exposure(c, over_night) > 1.0);
		// The sun just beside the globe, in the frame: dimmer still than with it out of view.
		let beside = normalised(plus(scaled(c.eye, -1.0), scaled(c.right, 0.45)));
		let in_frame = Sky {
			sun: beside,
			moon: c.up,
			stars: 0.0,
		};
		assert!(sun_in_frame(c, beside) > 0.9);
		let without_sun = 1.0 + EXPOSE_NIGHT * dot(c.eye, beside).abs();
		assert!(exposure(c, in_frame) < without_sun - 0.1);
		for sky in [over_day, over_night, in_frame] {
			let e = exposure(c, sky);
			assert!((EXPOSURE.0..=EXPOSURE.1).contains(&e));
		}
	}

	#[test]
	fn the_sun_lights_the_edge_along_one_line_across_the_screen() {
		let c = camera_at(0.4);
		for sun in [surface(1.2, 0.3), surface(-2.0, -0.5), surface(3.0, 0.1)] {
			let light = EdgeLight::new(c, sun);
			for step in 0..36 {
				let angle = step as f32 * TAU / 36.0;
				let actual = dot(limb_at(c, angle), sun);
				assert!((light.facing(angle) - actual).abs() < 1e-4);
			}
		}
	}

	#[test]
	fn the_rim_changes_color_in_small_steps() {
		let c = camera_at(0.4);
		for sun in [surface(1.2, 0.3), surface(-2.0, -0.5), surface(3.0, 0.1)] {
			let light = EdgeLight::new(c, sun);
			let angles = rim_angles(light);
			assert_eq!(angles[0], 0.0);
			assert!((angles[angles.len() - 1] - TAU).abs() < 1e-4);
			let middles: Vec<f32> = angles.windows(2).map(|p| (p[0] + p[1]) / 2.0).collect();
			for pair in middles.windows(2) {
				assert!(pair[0] < pair[1]);
				let (a, b) = (rim_look(light, pair[0]), rim_look(light, pair[1]));
				assert!((a.0 - b.0).abs() <= 0.04, "color jumps at {}", pair[0]);
				assert!((a.1 - b.1).abs() <= 0.04, "brightness jumps at {}", pair[0]);
			}
			// Where nothing changes the rim stays in big pieces, so it stays cheap to draw.
			assert!(angles.len() < RIM_PIECES * 4, "{} pieces", angles.len());
		}
	}

	#[test]
	fn hot_stars_are_blue_and_cool_stars_orange() {
		// Rigel (B-V -0.03): blue-white. Its blue is full, its red lower.
		let rigel = star_color(-0.03).to_rgb();
		assert!(rigel.b > 0.99 && rigel.r < rigel.b - 0.1, "{rigel:?}");
		// The Sun (0.65): close to white, a little warm.
		let sun = star_color(0.65).to_rgb();
		assert!(sun.r > 0.99 && sun.b > 0.8 && sun.b < sun.r, "{sun:?}");
		// Betelgeuse (1.5, about 3,800 kelvin): pale orange, with much less blue than red.
		let betelgeuse = star_color(1.5).to_rgb();
		assert!(
			betelgeuse.r > 0.99 && betelgeuse.b < 0.65 && betelgeuse.g < 0.85,
			"{betelgeuse:?}"
		);
		// Hotter means bluer all the way along.
		let blue_share = |bv: f32| {
			let c = star_color(bv).to_rgb();
			c.b - c.r
		};
		for bv in [-0.3, 0.0, 0.3, 0.6, 1.0, 1.5] {
			assert!(blue_share(bv) > blue_share(bv + 0.3), "{bv}");
		}
	}

	#[test]
	fn turning_a_stored_direction_matches_working_it_out_afresh() {
		for (i, &star) in BRIGHT_STARS.iter().enumerate().step_by(97) {
			for turn in [0.0, 0.7, 2.5, 5.9] {
				let stored = turned(star_directions()[i], f32::sin_cos(turn));
				assert!(
					close(stored, star_direction(star, turn)),
					"star {i}, turn {turn}"
				);
			}
		}
	}

	#[test]
	fn the_moon_sets_gradually_behind_the_globe() {
		let c = camera_at(0.0);
		let radius = (c.sky_focal * MOON_RADIUS * MOON_SCALE).max(2.0);
		// The direction of a Moon whose middle is `pixels` right of the globe's edge on screen.
		let moon_at = |pixels: f32| {
			let across = (c.screen_radius() + pixels) / c.sky_focal;
			plus(scaled(c.eye, -1.0), scaled(c.right, across))
		};
		// Clear of the globe, touching it, and half behind it: drawn.
		for pixels in [3.0 * radius, 0.9 * radius, 0.0] {
			assert!(moon_on_screen(c, moon_at(pixels)).is_some(), "{pixels}");
		}
		assert!(moon_on_screen(c, moon_at(-3.0 * radius - 3.0)).is_none());
	}

	#[test]
	fn stars_stay_drawn_until_wholly_behind_the_globe() {
		let c = camera_at(0.0);
		let radius = c.screen_radius();
		// A star just beside the globe's edge, and one just inside it whose dot still pokes
		// out: both drawn (the globe covers the part behind it).
		assert!(!hidden_by_globe(
			c,
			c.centre_x + 1.005 * radius,
			c.centre_y,
			2.0
		));
		assert!(!hidden_by_globe(
			c,
			c.centre_x + radius - 1.0,
			c.centre_y,
			2.0
		));
		// Well inside the edge: skipped.
		assert!(hidden_by_globe(
			c,
			c.centre_x + radius - 10.0,
			c.centre_y,
			2.0
		));
		assert!(hidden_by_globe(c, c.centre_x, c.centre_y, 2.0));
	}

	#[test]
	fn the_theme_colors_tint_stars_but_natural_shows_them_true() {
		let orange = star_color(1.5);
		assert_eq!(EarthColors::Natural.star(orange), orange);
		let theme = EarthColors::Theme {
			band: hsla(0.0, 0.0, 0.1, 1.0),
			accent: hsla(0.6, 0.5, 0.5, 1.0),
		};
		assert_ne!(theme.star(orange), orange);
		// Every star has a color worked out, one for each.
		assert_eq!(star_colors().len(), BRIGHT_STARS.len());
	}

	#[test]
	fn the_brightest_star_is_sirius_in_its_real_place() {
		// Sirius: right ascension 101.29 degrees, declination -16.72, magnitude -1.44.
		let [right_ascension, declination, magnitude, _] = BRIGHT_STARS[0];
		assert!((degrees(right_ascension) - 101.29).abs() < 0.05);
		assert!((degrees(declination) + 16.72).abs() < 0.05);
		assert!((degrees(magnitude) + 1.44).abs() < 0.05);
		// Brightest first, and none fainter than the faintest size is meant for.
		assert!(BRIGHT_STARS.windows(2).all(|pair| pair[0][2] <= pair[1][2]));
		let faintest = BRIGHT_STARS[BRIGHT_STARS.len() - 1][2];
		assert!(degrees(faintest) <= 6.0);
	}

	#[test]
	fn the_pole_star_stays_over_the_north_pole() {
		// Polaris, the only star this bright within a degree of the pole.
		let polaris: Vec<[i16; 4]> = BRIGHT_STARS
			.iter()
			.copied()
			.filter(|star| degrees(star[1]) > 89.0)
			.collect();
		assert_eq!(polaris.len(), 1);
		for turn in [0.0, 1.0, 4.0] {
			let direction = star_direction(polaris[0], turn);
			assert!((length(direction) - 1.0).abs() < 1e-4);
			assert!(direction.1 > 0.999, "{direction:?}");
		}
	}

	#[test]
	fn a_star_is_overhead_where_the_earth_has_turned_to_it() {
		// A star on the sky's equator at right ascension 90 degrees, after the Earth has
		// turned 90 degrees under the stars: right above longitude 0, latitude 0.
		let star = [9000, 0, 0, 0];
		assert!(close(star_direction(star, TAU / 4.0), surface(0.0, 0.0)));
		// Half a turn later it is over longitude 180.
		assert!(close(
			star_direction(star, TAU * 3.0 / 4.0),
			surface(TAU / 2.0, 0.0)
		));
	}

	#[test]
	fn the_earth_turns_under_the_stars_a_little_faster_than_the_sun() {
		// Noon UTC on 1 January 2000: Greenwich sidereal time was 280.46 degrees.
		let noon_2000 = 946_728_000.0;
		assert!((star_turn(noon_2000).to_degrees() - 280.46).abs() < 0.01);
		// A day later the stars are back almost where they were, about a degree further on
		// (they come round about 4 minutes earlier each day).
		let next_day = star_turn(noon_2000 + 86_400.0);
		let gained = (next_day - star_turn(noon_2000))
			.rem_euclid(TAU)
			.to_degrees();
		assert!((gained - 0.9856).abs() < 0.01, "{gained}");
	}

	#[test]
	fn stars_give_their_true_share_of_light() {
		// Five magnitudes fainter is exactly a hundred times less light.
		assert!((star_light(STAR_FULL) - 1.0).abs() < 1e-6);
		assert!((star_light(STAR_FULL + 5.0) - 0.01).abs() < 1e-6);
		// What a dot shows (opacity to the screen's gamma, times its area) matches its light,
		// both for faint stars (see-through dots) and bright ones (bigger dots).
		let shown = |light: f32| {
			let (diameter, alpha) = star_look(light);
			alpha.powf(SCREEN_GAMMA) * (diameter / STAR_SIZE).powi(2)
		};
		for magnitude in [-1.44, 0.0, STAR_FULL, 2.0, 4.0, 6.0] {
			let light = star_light(magnitude);
			assert!(
				(shown(light) - light).abs() < 1e-4 * light.max(1.0),
				"{magnitude}"
			);
		}
		// Sirius (-1.44) is drawn about three times as wide as a plain dot.
		let (sirius, _) = star_look(star_light(-1.44));
		assert!((sirius / STAR_SIZE - 3.08).abs() < 0.05, "{sirius}");
	}

	#[test]
	fn clouds_gather_in_the_cloudy_belts() {
		// Few clouds in the dry belts either side of the tropics (15 to 35 degrees).
		let dry = (0..CLOUDS)
			.filter(|&c| (15.0..35.0).contains(&cloud_home(c).1.to_degrees().abs()))
			.count();
		assert!(
			dry * 5 < CLOUDS,
			"{dry} of {CLOUDS} clouds in the dry belts"
		);
	}

	#[test]
	fn puffs_sit_on_the_globe() {
		let puffs = cloud_puffs(0.0);
		// Enough cells to make real clouds, but few enough to draw every frame.
		assert!(
			puffs.len() > CLOUDS * 8 && puffs.len() <= 2500,
			"{} puffs",
			puffs.len()
		);
		for puff in puffs {
			assert!((length(puff.at) - 1.0).abs() < 1e-4);
			assert!(puff.size > 0.0 && puff.size <= VEIL_SIZE);
			assert!((THINNEST_CELL..=1.0).contains(&puff.thickness));
			assert!(puff.blur > 0.0 && puff.blur <= PUFF_BLUR);
			assert!(latitude_of(puff.at).to_degrees().abs() < 80.0);
		}
	}

	#[test]
	fn tropical_clouds_are_clusters_and_the_rest_streaks() {
		assert!(!is_streak(10f32.to_radians()) && !is_streak((-25f32).to_radians()));
		assert!(is_streak(50f32.to_radians()) && is_streak((-45f32).to_radians()));
		// Streaks reach much further end to end than clusters.
		let span = |puffs: &[Puff]| {
			let mut widest = 0.0_f32;
			for a in puffs {
				for b in puffs {
					widest = widest.max(length(plus(a.at, scaled(b.at, -1.0))));
				}
			}
			widest
		};
		let (mut shortest_streak, mut widest_cluster) = (f32::INFINITY, 0.0_f32);
		for cloud in 0..CLOUDS {
			let widest = span(&cloud_shape(cloud, 0.0));
			if is_streak(cloud_home(cloud).1) {
				shortest_streak = shortest_streak.min(widest);
			} else {
				// A cluster's cells all lie within its patch (widened a little east to west
				// away from the equator).
				assert!(widest < 0.25, "cluster {cloud} spans {widest}");
				widest_cluster = widest_cluster.max(widest);
			}
		}
		assert!(
			shortest_streak > 1.5 * widest_cluster,
			"shortest streak {shortest_streak}, widest cluster {widest_cluster}"
		);
	}

	#[test]
	fn clouds_have_gaps_and_ragged_edges() {
		// Some of each cloud's candidate places are too thin to draw, so it isn't a solid
		// patch: it has gaps, and an outline that follows the lumps.
		let mut ragged = 0;
		for cloud in 0..CLOUDS {
			let (veils, candidates) = if is_streak(cloud_home(cloud).1) {
				(2, STREAK_CELLS)
			} else {
				(1, CLUSTER_CELLS)
			};
			let cells = cloud_shape(cloud, 0.0).len() - veils;
			assert!(cells > 0, "cloud {cloud} has no cells");
			if cells < candidates {
				ragged += 1;
			}
		}
		assert!(
			ragged * 4 > CLOUDS * 3,
			"only {ragged} of {CLOUDS} clouds have gaps"
		);
	}

	#[test]
	fn the_noise_is_smooth_and_varied() {
		let mut lowest: f32 = 1.0;
		let mut highest: f32 = 0.0;
		for i in 0..200 {
			let (x, y) = (i as f32 * 0.37, i as f32 * 0.21);
			let n = noise(x, y, 7);
			assert!((0.0..=1.0).contains(&n));
			assert_eq!(n, noise(x, y, 7));
			// A tiny step changes it only a little: no jumps.
			assert!((noise(x + 0.01, y, 7) - n).abs() < 0.05);
			lowest = lowest.min(n);
			highest = highest.max(n);
		}
		assert!(highest - lowest > 0.4, "{lowest} to {highest}");
	}

	#[test]
	fn only_clouds_right_at_the_twilight_turn_orange() {
		assert!((sunset_tint(SUNSET) - SUNSET_TINT).abs() < 1e-6);
		assert!(sunset_tint(0.15) < 0.01 && sunset_tint(-0.15) < 0.01);
	}

	#[test]
	fn clouds_have_thick_cores_and_thin_edges() {
		for cloud in 0..CLOUDS {
			// A thin veil comes first, under the cells.
			assert_eq!(cloud_shape(cloud, 0.0)[0].thickness, VEIL_THICKNESS);
		}
		// Cells thin out towards a cloud's edge, and between its lumps...
		assert!(cell_thickness(0.3, 0.6) < cell_thickness(0.9, 0.6));
		assert!(cell_thickness(0.9, 0.3) < cell_thickness(0.9, 0.7));
		// ...to nothing at the very edge, and are thickest in a high lump in the middle.
		assert_eq!(cell_thickness(0.0, 1.0), 0.0);
		assert_eq!(cell_thickness(1.0, 1.0), 1.0);
	}

	#[test]
	fn clouds_drift_slowly_and_stay_close_to_the_ground() {
		// The ground turns past the camera far faster than the wind carries the clouds over
		// it, so they seem to turn with the Earth.
		assert!(CLOUD_WIND * 20.0 < ORBIT_RATE.abs());
		// Near the globe's edge, a cloud is drawn barely off the ground under it.
		let c = camera_at(0.0);
		let ground = surface(1.0, CAMERA_LATITUDE);
		let (gx, gy) = project(c, ground);
		let (cx, cy) = project(c, scaled(ground, 1.0 + CLOUD_HEIGHT));
		let shift = (cx - gx).hypot(cy - gy) / c.screen_radius();
		assert!(
			shift < 0.005,
			"a cloud swims {shift} of the radius off its ground"
		);
	}

	#[test]
	fn winds_blow_west_near_the_equator_and_east_further_out() {
		assert!(wind(0.1) < 0.0);
		assert!(wind(-0.1) < 0.0);
		assert!(wind(0.9) > 0.0);
		assert!(wind(-0.9) > 0.0);
		// The same time gives the same sky; time moves the clouds.
		assert_eq!(cloud_puffs(12.0), cloud_puffs(12.0));
		assert_ne!(cloud_puffs(0.0), cloud_puffs(12.0));
	}

	#[test]
	fn cloud_shadows_fall_away_from_the_sun() {
		let sun = surface(0.0, 0.0);
		let cloud = surface(0.5, 0.2);
		let shadow = shadow_of(cloud, sun);
		assert!((length(shadow) - 1.0).abs() < 1e-5);
		assert!(dot(shadow, sun) < dot(cloud, sun));
	}

	#[test]
	fn cloud_shadows_grow_longer_as_the_sun_gets_lower() {
		let cloud = surface(0.0, 0.0);
		let gap = |sun_angle: f32| {
			let shadow = shadow_of(cloud, surface(sun_angle, 0.0));
			length(plus(shadow, scaled(cloud, -1.0)))
		};
		// Right under the cloud at noon, then longer and longer towards sunset...
		assert!(gap(0.0) < 1e-6);
		assert!(gap(0.3) < gap(0.8) && gap(0.8) < gap(1.3));
		// ...as long as the cloud's height times the tangent of the sun's angle...
		assert!((gap(0.8) - SHADOW_HEIGHT * 0.8_f32.tan()).abs() < 1e-3);
		// ...but never longer than the longest shadow.
		assert!(gap(1.55) <= SHADOW_REACH + 1e-4);
	}

	#[test]
	fn puffs_near_the_edge_are_squeezed_to_stay_on_the_globe() {
		let c = camera_at(0.0);
		let radius = c.screen_radius();
		// In the middle, a puff keeps its true size.
		let middle = puff_width(c, c.centre_x, c.centre_y, VEIL_SIZE);
		assert!((middle - 2.0 * VEIL_SIZE * radius).abs() < 1e-3);
		// Near the edge, its soft outside still ends inside the globe.
		let (x, y) = (c.centre_x + 0.95 * radius, c.centre_y);
		let width = puff_width(c, x, y, VEIL_SIZE);
		assert!(0.95 * radius + (0.5 + PUFF_BLUR) * width <= radius + 1e-3);
	}

	#[test]
	fn clouds_fade_out_before_the_edge() {
		let c = camera_at(0.0);
		assert_eq!(edge_fade(c, c.eye), Some(1.0));
		assert_eq!(edge_fade(c, limb_point(c, surface(TAU / 4.0, 0.0))), None);
		assert_eq!(edge_fade(c, scaled(c.eye, -1.0)), None);
	}

	#[test]
	fn the_glint_spot_lies_between_the_sun_and_the_camera() {
		let c = camera_at(0.0);
		let sun = surface(0.6, 0.2);
		let spot = normalised(plus(sun, c.eye));
		assert!((dot(spot, sun) - dot(spot, c.eye)).abs() < 1e-5);
	}

	#[test]
	fn the_ground_looks_flatter_towards_the_edge() {
		let c = camera_at(0.0);
		assert!((foreshortening(c, c.eye) - 1.0).abs() < 1e-5);
		let tilted = |angle: f32| foreshortening(c, surface(angle, CAMERA_LATITUDE));
		assert!(tilted(0.3) < 1.0 && tilted(0.9) < tilted(0.3));
		// So a glint near the edge is flattened across, along the horizon.
		let spot = surface(0.9, CAMERA_LATITUDE);
		let (x, y) = project(c, spot);
		let glare = reflection_glare(c, spot, x, y);
		assert!(glare.squash < 0.8);
		assert!(glare.along.0.abs() < 0.2 && (glare.along.1.abs() - 1.0).abs() < 0.05);
	}

	#[test]
	fn the_moon_reflects_only_where_it_is_up() {
		let c = camera_at(0.0);
		assert!(reflection_spot(c, c.eye).is_some());
		assert!(reflection_spot(c, scaled(c.eye, -1.0)).is_none());
	}

	/// A camera and a sun behind it, so the glint sits near the middle of the globe.
	fn glinting() -> (Camera, Vector, Vector) {
		let c = camera_at(0.0);
		let sun = normalised(plus(c.eye, scaled(c.right, 0.3)));
		let (spot, _) = reflection_spot(c, sun).expect("the sun is up behind the camera");
		(c, sun, spot)
	}

	#[test]
	fn the_sea_glitters_round_the_glint() {
		let (c, sun, spot) = glinting();
		let sparkles = sea_sparkles(c, sun, spot, 12.0);
		assert!(
			sparkles.len() > 50 && sparkles.len() < 1500,
			"{}",
			sparkles.len()
		);
		for &(p, strength) in &sparkles {
			assert!((length(p) - 1.0).abs() < 1e-4);
			assert!(dot(p, c.round.eye) > c.round.horizon);
			assert!((FAINTEST_SPARKLE..=1.0).contains(&strength));
		}
		// The same moment always glitters the same way.
		assert_eq!(sparkles, sea_sparkles(c, sun, spot, 12.0));
	}

	#[test]
	fn the_glitter_is_brightest_at_the_glint() {
		let (c, sun, spot) = glinting();
		let away = |angle: f32| normalised(plus(spot, scaled(c.up, angle.tan())));
		assert!(facet_reflection(c, sun, spot) > 0.99);
		let near = facet_reflection(c, sun, away(0.05));
		let far = facet_reflection(c, sun, away(0.25));
		assert!(near > far && far < FAINTEST_SPARKLE, "{near} {far}");
	}

	#[test]
	fn glitter_points_flash_on_and_off() {
		let flashes: Vec<f32> = (0..200)
			.map(|step| twinkle(7, step as f32 * 0.05))
			.collect();
		assert!(flashes.iter().all(|f| (0.0..=1.0).contains(f)));
		assert!(flashes.iter().any(|&f| f > 0.8));
		assert!(flashes.iter().any(|&f| f < 0.05));
	}

	#[test]
	fn calm_patches_glitter_less() {
		let roughness: Vec<f32> = (0..400)
			.map(|i| slick(surface(i as f32 * 0.013, 0.2)))
			.collect();
		assert!(roughness.iter().all(|r| (0.2..=1.0).contains(r)));
		assert!(roughness.iter().any(|&r| r < 0.3));
		assert!(roughness.iter().any(|&r| r > 0.9));
	}

	#[test]
	fn each_shot_lasts_as_long_as_its_path_behind_a_fade() {
		let first = shot_length(0);
		assert_eq!(view_at(0.0, 0), (VIEWS[0], 0.0));
		assert_eq!(view_at(first / 2.0, 0), (VIEWS[0], 0.0));
		// Fading out just before the change, black at it, and back again after.
		let (before, dark_before) = view_at(first - 0.01, 0);
		let (after, dark_after) = view_at(first + 0.01, 0);
		assert_eq!((before, after), (VIEWS[0], VIEWS[1]));
		assert!(dark_before > 0.99 && dark_after > 0.99);
		assert_eq!(view_at(first + VIEW_FADE, 0).1, 0.0);
		// The second shot lasts its own length, not the first one's.
		let second_ends = first + shot_length(1);
		assert_eq!(shot_at(second_ends - 1.0).0, 1);
		assert_eq!(shot_at(second_ends + 1.0).0, 2);
		// After the last length comes the first again, carrying on through the views.
		let cycle: f32 = (0..SHOT_LENGTHS.len() as i64).map(shot_length).sum();
		assert_eq!(shot_at(cycle + 1.0), (SHOT_LENGTHS.len() as i64, 1.0));
		assert_eq!(
			view_at(cycle + 1.0, 0).0,
			VIEWS[SHOT_LENGTHS.len() % VIEWS.len()]
		);
		// The darkness never jumps, over two whole cycles.
		for step in 0..(2.0 * cycle / 0.1) as usize {
			let time = step as f32 * 0.1;
			let gap = (view_at(time + 0.1, 0).1 - view_at(time, 0).1).abs();
			assert!(gap < 0.2, "{time}: {gap}");
		}
	}

	#[test]
	fn a_scene_can_open_on_any_view_and_carries_on_from_it() {
		let first = shot_length(0);
		for start in 0..VIEWS.len() + 2 {
			let scene = EarthScene::starting_on(start);
			assert_eq!(scene.view(), (VIEWS[start % VIEWS.len()], 0.0));
			let next = EarthScene {
				time: first + 1.0,
				..scene
			};
			assert_eq!(next.view().0, VIEWS[(start + 1) % VIEWS.len()]);
		}
	}

	#[test]
	fn a_halted_scene_is_not_left_dark() {
		let mid_fade = EarthScene {
			time: shot_length(0) - 0.5,
			speed: 1.0,
			first_view: 0,
		};
		assert!(mid_fade.view().1 > 0.5);
		let halted = EarthScene {
			speed: 0.0,
			..mid_fade
		};
		assert_eq!(halted.view().1, 0.0);
	}

	#[test]
	fn every_view_looks_at_the_globe_upright_or_tilted() {
		for view in VIEWS {
			let c = Camera::new(view, 0.7, GLOBE_SHARE, 0.0, 0.0, 800.0, 400.0);
			// The picture's axes are at right angles to each other and to the view.
			assert!(dot(c.right, c.up).abs() < 1e-5 && dot(c.right, c.eye).abs() < 1e-5);
			assert!((length(c.right) - 1.0).abs() < 1e-5 && (length(c.up) - 1.0).abs() < 1e-5);
			// The tilt is the view's roll; the globe's middle stays inside the band.
			let north = cross(c.eye, normalised(cross((0.0, 1.0, 0.0), c.eye)));
			assert!((dot(c.up, north) - view.roll.cos()).abs() < 1e-4);
			assert!((0.0..800.0).contains(&c.centre_x) && (0.0..400.0).contains(&c.centre_y));
			assert!(view.latitude.abs() < 1.2 && view.scale > 0.0);
		}
	}

	#[test]
	fn the_halo_spills_over_the_globe_only_while_the_sun_is_in_sight() {
		let c = camera_at(0.0);
		let at = |reach: f32| sun_spill(c, c.centre_x + reach * c.screen_radius(), c.centre_y);
		assert_eq!(at(0.5), 0.0);
		assert_eq!(at(1.2), SUN_SPILL);
		assert!(at(0.985) > 0.0 && at(0.985) < SUN_SPILL);
	}

	#[test]
	fn the_sun_is_a_pale_warm_disc_in_an_orange_halo_with_a_long_tail() {
		let warm = EarthColors::Natural.sun_glow();
		let (disc, halo) = (sun_disc_color(warm).to_rgb(), warm.to_rgb());
		// The halo is a warm orange: more red than green, more green than blue.
		assert!(halo.r > 0.95 && halo.r > halo.g && halo.g > halo.b && halo.b < 0.6);
		// The disc is paler than the halo but still warm, not white.
		assert!(disc.b > halo.b && disc.g > halo.g);
		assert!(disc.r > disc.g && disc.g > disc.b);
		for pair in SUN_HALO.windows(2) {
			let ((size, alpha), (next_size, next_alpha)) = (pair[0], pair[1]);
			assert!(next_size > size && next_alpha < alpha);
		}
	}

	#[test]
	fn sand_shines_more_than_forest_and_the_sea_most() {
		let at = |lon: f32, lat: f32| sheen(surface(lon.to_radians(), lat.to_radians()));
		let (sea, sahara, greenland, amazon) = (
			at(-150.0, 0.0),
			at(10.0, 23.0),
			at(-40.0, 72.0),
			at(-60.0, -5.0),
		);
		assert_eq!(sea, 1.0);
		assert_eq!(sahara, DESERT_SHEEN);
		assert_eq!(greenland, ICE_SHEEN);
		assert_eq!(amazon, LAND_SHEEN);
		assert!(sea > sahara && sahara > greenland && greenland > amazon);
	}

	#[test]
	fn the_hot_core_is_an_oval_along_the_glare() {
		let glare = Glare {
			x: 100.0,
			y: 50.0,
			squash: 0.5,
			along: (0.6, 0.8),
		};
		let outline = glare_outline(glare, 20.0);
		assert_eq!(outline.len(), GLARE_OUTLINE_POINTS);
		let (mut longest, mut widest) = (0.0_f32, 0.0_f32);
		for p in &outline {
			let (dx, dy) = (f32::from(p.x) - 100.0, f32::from(p.y) - 50.0);
			longest = longest.max((dx * 0.6 + dy * 0.8).abs());
			widest = widest.max((-dx * 0.8 + dy * 0.6).abs());
		}
		assert!((longest - 10.0).abs() < 1e-3, "{longest}");
		assert!((widest - 5.0).abs() < 0.1, "{widest}");
	}

	#[test]
	fn glare_fringes_lean_blue_and_cores_stay_white() {
		let warm = hsla(45.0 / 360.0, 1.0, 0.93, 1.0);
		let (fringe, core) = bloom_tints(warm);
		let (fringe, core, warm) = (fringe.to_rgb(), core.to_rgb(), warm.to_rgb());
		assert!(fringe.b > fringe.r, "{fringe:?}");
		// The core is closer to white than the glow it sits in.
		assert!(core.b > warm.b && core.r >= warm.r - 1e-3);
	}

	#[test]
	fn the_ground_texture_lies_on_land_and_off_the_ice() {
		let dots = ground_dots();
		// About three tenths of the globe is land, a little of it ice.
		assert!(
			dots.len() > GROUND_DOTS / 5 && dots.len() < GROUND_DOTS / 3,
			"{}",
			dots.len()
		);
		for dot in dots {
			let (lon, lat) = (longitude_of(dot.at).to_degrees(), dot.latitude);
			assert!((latitude_of(dot.at).to_degrees() - lat).abs() < 1e-3);
			assert!(on_land(lon, lat), "({lon}, {lat})");
			assert!(!ICE.iter().any(|o| inside(o, lon, lat)));
			assert!((-1.0..=1.0).contains(&dot.tone));
			assert!((DOT_SIZE.0..=DOT_SIZE.1).contains(&dot.size));
		}
		assert!(dots.iter().any(|dot| dot.dry > 0.7) && dots.iter().any(|dot| dot.dry == 0.0));
	}

	#[test]
	fn the_climate_greens_by_the_equator_and_pales_by_the_poles() {
		let (equator, tundra) = (climate(0.0), climate(75.0));
		assert!(equator.l < tundra.l);
		assert_eq!(climate(-30.0), climate(30.0));
	}

	#[test]
	fn the_shallow_seas_are_where_the_sea_is_shallow() {
		let layers = [
			HILLS,
			HIGHLANDS,
			HIGH_MOUNTAINS,
			SNOW,
			DEEP_SEA,
			DEEPEST_SEA,
		];
		for outline in SHELF.iter().chain(layers.into_iter().flatten()) {
			assert!(outline.len() >= 6 && outline.len().is_multiple_of(2));
			for &[lon, lat] in outline.as_chunks::<2>().0 {
				assert!((-18000..=18000).contains(&lon) && (-9000..=9000).contains(&lat));
			}
		}
		// The shelf outlines make one shape, "even-odd": inside an odd number is shallow.
		let shallow =
			|lon: f32, lat: f32| SHELF.iter().filter(|o| inside(o, lon, lat)).count() % 2 == 1;
		// The North Sea, the Yellow Sea, the Siberian shelf and the Grand Banks are shallow;
		// the middle of the Pacific, the Atlantic, the Black Sea and the Gulf of Mexico are
		// deep.
		for (lon, lat) in [(3.0, 56.0), (123.0, 36.0), (140.0, 74.0), (-50.0, 45.5)] {
			assert!(shallow(lon, lat), "({lon}, {lat}) is shallow");
		}
		for (lon, lat) in [(-150.0, 0.0), (-30.0, 30.0), (34.0, 43.0), (-90.0, 25.0)] {
			assert!(!shallow(lon, lat), "({lon}, {lat}) is deep");
		}
		// Inland, everything counts as shallow (the land is drawn over it).
		assert!(shallow(20.0, 50.0) && shallow(-100.0, 40.0));
	}

	#[test]
	fn the_land_rises_where_the_mountains_and_plateaus_are() {
		// Tibet and the Altiplano round La Paz are high mountains.
		for (lon, lat) in [(88.0, 32.0), (-68.0, -16.5)] {
			assert!(in_layer(HIGH_MOUNTAINS, lon, lat), "({lon}, {lat}) is high");
		}
		// The Ethiopian Highlands and Mexico's central plateau are highlands, not high
		// mountains.
		for (lon, lat) in [(39.0, 9.0), (-101.5, 22.5)] {
			assert!(in_layer(HIGHLANDS, lon, lat), "({lon}, {lat}) is highland");
			assert!(!in_layer(HIGH_MOUNTAINS, lon, lat), "({lon}, {lat})");
		}
		// Spain's plateau and South Africa's are hills; Paris, the Amazon and the Netherlands
		// aren't, nor are the ice sheets of Greenland and Antarctica (the ice covers them).
		for (lon, lat) in [(-4.0, 40.0), (25.0, -29.0)] {
			assert!(in_layer(HILLS, lon, lat), "({lon}, {lat}) is hilly");
		}
		for (lon, lat) in [
			(2.35, 48.85),
			(-60.0, -5.0),
			(5.5, 52.5),
			(-40.0, 72.0),
			(0.0, -80.0),
		] {
			assert!(!in_layer(HILLS, lon, lat), "({lon}, {lat}) is low or iced");
		}
	}

	#[test]
	fn snow_lies_on_the_highest_peaks_and_lower_towards_the_poles() {
		// The Himalaya round Everest, and Alaska's St. Elias Mountains (lower, but far north).
		for (lon, lat) in [(86.9, 27.9), (-140.5, 60.4)] {
			assert!(in_layer(SNOW, lon, lat), "({lon}, {lat}) is snowy");
		}
		// The Ethiopian Highlands are high, but too near the equator; the Sahara isn't high.
		for (lon, lat) in [(39.0, 9.0), (10.0, 23.0)] {
			assert!(!in_layer(SNOW, lon, lat), "({lon}, {lat}) has no snow");
		}
	}

	#[test]
	fn the_sea_is_deepest_far_from_land() {
		// The middle of the Pacific and the Atlantic's basin are deep; the North Sea and the
		// Azores, on the Mid-Atlantic Ridge, aren't.
		for (lon, lat) in [(-150.0, 10.0), (-50.0, 25.0)] {
			assert!(in_layer(DEEP_SEA, lon, lat), "({lon}, {lat}) is deep");
		}
		for (lon, lat) in [(3.0, 56.0), (-28.5, 38.5)] {
			assert!(!in_layer(DEEP_SEA, lon, lat), "({lon}, {lat}) is shallower");
		}
		// The north-west Pacific's basin is among the deepest; the Gulf of Mexico isn't.
		assert!(in_layer(DEEPEST_SEA, 160.0, 30.0));
		assert!(!in_layer(DEEPEST_SEA, -90.0, 25.0));
	}

	#[test]
	fn an_outline_with_no_area_never_covers_the_globe() {
		// A snow "patch" that only runs out and back along 73.25° N. Seen from here, the
		// globe's edge cuts it where it turns back; it used to be joined the long way round
		// the edge and flash the whole globe white.
		let sliver: &[i16] = &[-7750, 7325, -7875, 7325, -8000, 7325, -7875, 7325];
		assert_eq!(signed_area(sliver.as_chunks::<2>().0), 0.0);
		let c = Camera::new(
			VIEWS[5],
			197.0_f32.to_radians(),
			GLOBE_SHARE,
			0.0,
			0.0,
			800.0,
			400.0,
		);
		assert!(sliver.as_chunks::<2>().0.iter().any(|&[lon, lat]| {
			let p = map_place(degrees(lon).to_radians(), degrees(lat).to_radians());
			dot(p, c.round.eye) >= c.round.horizon
		}));
		assert_eq!(seen(c, sliver), None);
	}

	#[test]
	fn slopes_catch_the_light_from_the_side_the_sun_is_on() {
		let c = camera_at(0.3);
		let full = RELIEF_SHIFT * c.screen_radius();
		// The sun straight behind the camera lights every slope evenly.
		assert_eq!(relief_shift(c, c.eye), None);
		// The sun to the right lights slopes facing right; above, slopes facing up (screen y
		// runs down).
		let (x, y) = relief_shift(c, c.right).expect("the sun is to the side");
		assert!((x - full).abs() < 1e-3 && y.abs() < 1e-3, "({x}, {y})");
		let (x, y) = relief_shift(c, c.up).expect("the sun is to the side");
		assert!(x.abs() < 1e-3 && (y + full).abs() < 1e-3, "({x}, {y})");
	}

	#[test]
	fn the_land_browns_as_it_rises_and_the_sea_darkens_as_it_deepens() {
		let colors = EarthColors::Natural;
		// The highest band is the mountains' color (to within rounding: mixing goes through
		// RGB and back).
		let (top, mountains) = (
			colors.relief(RELIEF.len() - 1).to_rgb(),
			colors.mountains().to_rgb(),
		);
		let gap =
			(top.r - mountains.r).abs() + (top.g - mountains.g).abs() + (top.b - mountains.b).abs();
		assert!(gap < 1e-3, "{gap}");
		let lightness = |c: Hsla| c.l;
		assert!(lightness(colors.relief(0)) < lightness(colors.land()) + 1e-3);
		let depths = [colors.sea(), colors.deep_sea(0), colors.deep_sea(1)];
		assert!(depths.windows(2).all(|w| lightness(w[1]) < lightness(w[0])));
	}

	#[test]
	fn the_ice_and_dry_land_data_is_well_formed() {
		for outline in ICE.iter().chain(DRY_LAND.into_iter().flatten()) {
			assert!(outline.len() >= 6 && outline.len().is_multiple_of(2));
			for &[lon, lat] in outline.as_chunks::<2>().0 {
				assert!((-18000..=18000).contains(&lon) && (-9000..=9000).contains(&lat));
			}
		}
		let in_any =
			|outlines: &[&[i16]], lon: f32, lat: f32| outlines.iter().any(|o| inside(o, lon, lat));
		// Inland Greenland is ice; the Sahara, Arabia's Empty Quarter and Australia's Great
		// Sandy and Simpson deserts are sand; the Amazon, the Congo and Western Europe are
		// neither.
		assert!(in_any(ICE, -40.0, 72.0));
		for (lon, lat) in [(10.0, 23.0), (50.0, 20.0), (124.0, -21.0), (137.0, -25.0)] {
			assert!(in_layer(SAND, lon, lat), "({lon}, {lat}) is desert");
		}
		for (lon, lat) in [(-60.0, -5.0), (22.0, 0.0), (5.0, 48.0)] {
			assert!(
				dryness(lon, lat) == 0.0 && !in_any(ICE, lon, lat),
				"({lon}, {lat})"
			);
		}
	}

	#[test]
	fn land_dries_in_steps_from_green_to_sand() {
		// Iowa, the Great Plains, Iran and the Sahara, each drier than the last.
		let places = [(-94.0, 42.0), (-103.0, 38.0), (56.0, 33.0), (10.0, 23.0)];
		let dry = places.map(|(lon, lat)| dryness(lon, lat));
		assert_eq!(dry[0], 0.0);
		assert!(dry.windows(2).all(|w| w[0] < w[1]), "{dry:?}");
		assert!(dry[3] < 1.0, "hills must show through the sand");
	}

	#[test]
	fn dry_land_stops_at_the_coast() {
		// Every half degree of the globe, off the grid the land was traced on.
		for row in 0..360 {
			for column in 0..720 {
				let (lon, lat) = (column as f32 / 2.0 - 179.87, row as f32 / 2.0 - 89.87);
				if dryness(lon, lat) > 0.0 {
					let on_land = LAND.iter().any(|o| inside(o, lon, lat));
					assert!(on_land, "({lon}, {lat}) is dry but in the sea");
				}
			}
		}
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
		// Close in, so much of the globe is outside the picture, with Europe at midnight.
		let picture = |width: f32, height: f32| {
			Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)))
		};
		let bounds = picture(800.0, 400.0);
		let longitude = 22f32.to_radians();
		let camera = Camera::new(VIEWS[5], longitude, 2.0, 0.0, 0.0, 800.0, 400.0);
		let midnight = surface(longitude + TAU / 2.0, -0.4);
		let huge = bounds.dilate(px(1e6));
		let all = seen_towns(camera, midnight, huge);
		let kept = seen_towns(camera, midnight, bounds);
		let margin = TOWN_MARGIN * degree_pixels(camera);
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
				assert!(
					outside >= margin - 0.01,
					"skipped only {outside} pixels out"
				);
			}
		}
		assert!(skipped > 0, "some towns are far outside the picture");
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
	fn town_dots_stay_exactly_where_the_town_is() {
		// Between whole pixels, where a quad would be moved.
		let (x, y) = (100.3, 50.7);
		let outline = dot_outline(x, y, TOWN_MIN_SIZE);
		let middle = |along: fn(&Point<Pixels>) -> f32| {
			outline.iter().map(along).sum::<f32>() / DOT_POINTS as f32
		};
		assert!((middle(|p| f32::from(p.x)) - x).abs() < 1e-3);
		assert!((middle(|p| f32::from(p.y)) - y).abs() < 1e-3);
		for p in outline {
			let from_middle = (f32::from(p.x) - x).hypot(f32::from(p.y) - y);
			assert!((from_middle - TOWN_MIN_SIZE / 2.0).abs() < 1e-3);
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
	fn stopping_drifts_to_a_halt_then_stops_animating() {
		let mut scene = EarthScene::default();
		for _ in 0..40 {
			scene.advance(Duration::from_millis(100), Transport::Playing);
		}
		let mut moving = true;
		for _ in 0..40 {
			moving = scene.advance(Duration::from_millis(100), Transport::Stopped);
		}
		assert!(!moving);
	}
}
