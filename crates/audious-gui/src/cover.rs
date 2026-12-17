//! Smaller copies of an album cover, so a big cover stays smooth when drawn small.
//!
//! GPUI's renderer shrinks images on the graphics card with simple (bilinear) filtering and no
//! mipmaps. That looks fine down to about half size, but a 3000-pixel cover drawn 300 pixels
//! wide skips most of its pixels and looks jagged. So when a cover loads we also make copies at
//! half, quarter, ... size with a proper smoothing filter (on a background thread, once), and
//! drawing picks the smallest copy that is still at least as big as the box.
//!
//! The smallest copy is also boiled down to a [`ColourGrid`], the colours the Dynamic
//! visualizers and themes are drawn in.

use std::sync::Arc;

use gpui::{Hsla, RenderImage};
use image::imageops::{self, FilterType};
use image::{Frame, ImageBuffer, Rgba};

use crate::ui::{DEFAULT_SUCCESS, DEFAULT_WARNING};

/// Stop making smaller copies once the longer side would drop below this (pixels).
const SMALLEST_COPY: u32 = 64;
/// The biggest box a cover is ever drawn in, in screen pixels: the now-playing dock's largest
/// cover (600) on a 2× scaled screen. Copies bigger than needed for this are not kept.
const LARGEST_BOX: u32 = 1200;

/// The cover itself followed by copies at half, quarter, ... size, largest first.
///
/// A very large cover is dropped once its smaller copies are made, if the next copy is still
/// big enough for [`LARGEST_BOX`]: a 3000-pixel cover would otherwise keep about 36 MB in
/// memory that is never drawn.
///
/// Animated covers (GIFs with several frames) are returned as they are, without copies.
/// Runs on a background thread: shrinking a large cover takes a few milliseconds.
pub fn with_smaller_copies(full: Arc<RenderImage>) -> Vec<Arc<RenderImage>> {
	let mut copies = vec![full];
	if copies[0].frame_count() != 1 {
		return copies;
	}
	while let Some(half) = copies.last().and_then(|last| half_size(last)) {
		copies.push(Arc::new(half));
	}
	let unneeded = unneeded_copies(&longest_sides(&copies));
	copies.drain(..unneeded);
	copies
}

/// The longer side of each copy, in pixels, in the same order.
fn longest_sides(copies: &[Arc<RenderImage>]) -> Vec<u32> {
	copies
		.iter()
		.map(|copy| {
			let size = copy.size(0);
			u32::from(size.width).max(u32::from(size.height))
		})
		.collect()
}

/// How many of the largest copies (`longest_sides`, largest first) can be dropped: those whose
/// next smaller copy is still at least [`LARGEST_BOX`], so they would never be drawn.
fn unneeded_copies(longest_sides: &[u32]) -> usize {
	longest_sides
		.windows(2)
		.take_while(|pair| pair[1] >= LARGEST_BOX)
		.count()
}

/// A copy of `image` at half its width and height, or `None` if it would be too small.
fn half_size(image: &RenderImage) -> Option<RenderImage> {
	let size = image.size(0);
	let (width, height) = (u32::from(size.width), u32::from(size.height));
	let (half_w, half_h) = (width / 2, height / 2);
	if half_w.max(half_h) < SMALLEST_COPY || half_w == 0 || half_h == 0 {
		return None;
	}
	// GPUI stores pixels as blue, green, red, alpha. The filter treats every colour channel the
	// same way, so we can call them "RGBA" here and the order comes out unchanged.
	let pixels = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(width, height, image.as_bytes(0)?)?;
	// The triangle filter widens with the shrink factor, so at half size each new pixel
	// averages its neighbourhood instead of picking one pixel.
	let half = imageops::resize(&pixels, half_w, half_h, FilterType::Triangle);
	Some(RenderImage::new(vec![Frame::new(half)]))
}

/// The copy to draw in a square box `box_pixels` physical pixels wide: the smallest one whose
/// longer side still fills the box, so the graphics card only ever shrinks it by less than
/// half. If even the full cover is smaller than the box, the full cover (it is then enlarged).
pub fn for_box(copies: &[Arc<RenderImage>], box_pixels: f32) -> Option<&Arc<RenderImage>> {
	copies.get(index_for_box(&longest_sides(copies), box_pixels))
}

/// Index of the smallest entry in `longest_sides` (largest first) that is at least
/// `box_pixels`, or 0 if none is.
fn index_for_box(longest_sides: &[u32], box_pixels: f32) -> usize {
	longest_sides
		.iter()
		.rposition(|&side| side as f32 >= box_pixels)
		.unwrap_or(0)
}

/// Longest side of the blurred copy of a cover drawn behind the lyrics, in pixels. Small on
/// purpose: the graphics card stretches it to fill the cover's square, and stretching a small
/// image smooths it further.
const BACKDROP_SIDE: u32 = 192;
/// How strongly the backdrop is blurred: the spread (sigma) of the blur, in pixels of the
/// [`BACKDROP_SIDE`]-pixel copy.
const BACKDROP_BLUR: f32 = 6.0;

/// A small, heavily blurred copy of a cover, to draw behind the lyrics. GPUI can't blur what
/// it draws, so this is done once per cover, on the background thread that loads it, from the
/// smallest of `copies` that is still at least [`BACKDROP_SIDE`] (frame 0 of an animated
/// cover). `None` if the image is empty.
pub fn blurred_backdrop(copies: &[Arc<RenderImage>]) -> Option<Arc<RenderImage>> {
	let smallest = for_box(copies, BACKDROP_SIDE as f32)?;
	let size = smallest.size(0);
	let (width, height) = (u32::from(size.width), u32::from(size.height));
	if width == 0 || height == 0 {
		return None;
	}
	// Blue, green, red, alpha, called "RGBA" here as in `half_size`: the blur treats every
	// channel alike, so the order comes out unchanged.
	let pixels = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(width, height, smallest.as_bytes(0)?)?;
	let (small_w, small_h) = backdrop_size(width, height);
	let small = imageops::resize(&pixels, small_w, small_h, FilterType::Triangle);
	let blurred = imageops::blur(&small, BACKDROP_BLUR);
	Some(Arc::new(RenderImage::new(vec![Frame::new(blurred)])))
}

/// The size of the backdrop for a `width` × `height` cover: the same shape, with its longer
/// side [`BACKDROP_SIDE`] (or the cover's own size, if that is smaller). Never zero.
fn backdrop_size(width: u32, height: u32) -> (u32, u32) {
	let longest = width.max(height);
	if longest <= BACKDROP_SIDE {
		return (width.max(1), height.max(1));
	}
	let scale = |side: u32| ((side as u64 * BACKDROP_SIDE as u64) / longest as u64).max(1) as u32;
	(scale(width), scale(height))
}

/// A fingerprint of a cover image's file bytes, the same in every run and every version of
/// the app (unlike Rust's own hasher), so a colour picked from a cover can be saved under it.
/// It is the 64-bit FNV-1a hash: simple, quick, and plenty to tell album covers apart.
pub fn fingerprint(bytes: &[u8]) -> u64 {
	const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
	const PRIME: u64 = 0x0000_0100_0000_01b3;
	bytes.iter().fold(OFFSET, |hash, &byte| {
		(hash ^ u64::from(byte)).wrapping_mul(PRIME)
	})
}

/// The colour of the pixel at column `x`, row `y` of `image` as `0xRRGGBB`, or `None` if that
/// is outside the image.
pub fn pixel_rgb(image: &RenderImage, x: u32, y: u32) -> Option<u32> {
	let size = image.size(0);
	let (width, height) = (u32::from(size.width), u32::from(size.height));
	if x >= width || y >= height {
		return None;
	}
	let at = (y as usize * width as usize + x as usize) * 4;
	// GPUI keeps decoded images as blue, green, red, alpha.
	let pixel = image.as_bytes(0)?.get(at..at + 4)?;
	let (b, g, r) = (pixel[0], pixel[1], pixel[2]);
	Some(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
}

/// A cover boiled down to the colours the Dynamic visualizers and themes are drawn in.
#[derive(Debug, Clone, PartialEq)]
pub struct ColourGrid {
	/// For Dynamic Blur Scope: the waveform colour, the cover's most common bold colour that
	/// differs from the background, adjusted to stand out against it.
	pub scope_wave: Hsla,
	/// For Dynamic Blur Scope: the background, the cover's most common colour.
	pub scope_background: Hsla,
	/// For Dynamic Blur Scope: the colour older waveforms fade into, a third bold colour whose
	/// hue is clearly different from both the waveform's and the background's. `None` if the
	/// cover has no such colour.
	pub scope_trail: Option<Hsla>,
	/// For Dynamic Lava Lamp: the lamp's background, the cover's most common colour (the
	/// darker of the two most common, if they are nearly tied). See [`lamp_colours`].
	pub lamp_background: Hsla,
	/// For Dynamic Lava Lamp: the wax colour, the cover's strongest colour family, preferring
	/// anything over browns and skin tones.
	pub lamp_wax: Hsla,
	/// For Dynamic Lava Lamp: the colour of the wax's cool rims, a second colour family clearly
	/// different from the wax's. `None` if the cover has no such colour.
	pub lamp_rim: Option<Hsla>,
	/// For the Dynamic interface themes: the three colours the whole window is drawn in, for
	/// each of Dynamic, Dynamic Dark and Dynamic Light.
	pub theme: DynamicColours,
}

/// Which of the Dynamic themes: whether the background follows the cover's own brightness or
/// is kept dark or light whatever the cover looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
	/// As bright or dark as the cover's most common colour ("Dynamic").
	Cover,
	/// Always a deep shade of it ("Dynamic Dark").
	Dark,
	/// Always a pale tint of it ("Dynamic Light").
	Light,
}

/// The Dynamic themes' colours for one cover, one set per [`Tone`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DynamicColours {
	pub cover: ThemeColours,
	pub dark: ThemeColours,
	pub light: ThemeColours,
}

impl DynamicColours {
	/// The colours for the Dynamic theme of `tone`.
	pub fn for_tone(&self, tone: Tone) -> ThemeColours {
		match tone {
			Tone::Cover => self.cover,
			Tone::Dark => self.dark,
			Tone::Light => self.light,
		}
	}
}

/// The three colours a Dynamic theme takes from a cover (see [`theme_colours`]). They are
/// chosen so text is easy to read on the background and the accent clearly shows up on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColours {
	/// The window's background: the cover's most common colour, toned down.
	pub background: Hsla,
	/// Normal text: a quiet cover colour that reads well on the background.
	pub text: Hsla,
	/// The accent (playing track, seek bar, selected tab): the cover's boldest other colour.
	pub accent: Hsla,
	/// The "it worked" green, e.g. the bit-perfect signal path (see [`status_colour`]).
	pub success: Hsla,
	/// The "careful" orange, e.g. the signal path when ReplayGain or an effect alters the
	/// sound (see [`status_colour`]).
	pub warning: Hsla,
}

/// The cover's [`ColourGrid`], averaged from its smallest copy (`copies` largest first, as
/// [`with_smaller_copies`] makes them). The smallest copy is at most a few thousand pixels,
/// and was already smoothed when it was shrunk, so this is quick and gives the same colours as
/// averaging the full cover. `None` if there are no copies or the image is empty.
///
/// `picked` is a colour the user picked from the cover with the eyedropper, if any: the
/// colours are then built around it instead of the cover's strongest accent (see
/// [`colour_grid`]).
pub fn colour_grid_of(copies: &[Arc<RenderImage>], picked: Option<Hsla>) -> Option<ColourGrid> {
	let smallest = copies.last()?;
	let size = smallest.size(0);
	let (width, height) = (
		u32::from(size.width) as usize,
		u32::from(size.height) as usize,
	);
	colour_grid(smallest.as_bytes(0)?, width, height, picked)
}

/// Pick the Dynamic colours of an image (`bgra` bytes: blue, green, red, alpha for each pixel,
/// row by row). `None` if the image is empty or the bytes don't match its size.
///
/// A `picked` colour (from the eyedropper) takes the accent's place: it is the waveform of
/// Dynamic Blur Scope, the wax of Dynamic Lava Lamp and the Dynamic themes' accent. Everything
/// else (backgrounds, text, the scope's trail, the lamp's rim, the status colours) still comes
/// from the cover's other colours, so the picture keeps its mix of colours. If the picked colour
/// is the cover's main colour, the background moves to another one (see
/// [`background_beside`]).
fn colour_grid(
	bgra: &[u8],
	width: usize,
	height: usize,
	picked: Option<Hsla>,
) -> Option<ColourGrid> {
	if width == 0 || height == 0 || bgra.len() < width * height * 4 {
		return None;
	}
	// The colours come from the pixels themselves, not from averaged patches: averaging turns
	// a thin bold line (say, red pen on white) into a pale tint of it.
	let (pixel_bytes, _) = bgra[..width * height * 4].as_chunks::<4>();
	let pixels: Vec<Hsla> = pixel_bytes
		.iter()
		.map(|&[b, g, r, _]| average_colour(&[b.into(), g.into(), r.into(), 1]))
		.collect();
	let (scope_wave, scope_background) = scope_colours(&pixels);
	let (scope_wave, scope_background) = match picked {
		Some(picked) => {
			let background = background_beside(&colour_groups(&pixels), scope_background, picked);
			(stand_out_from(background, picked), background)
		}
		None => (scope_wave, scope_background),
	};
	let scope_trail = scope_trail(&pixels, scope_background, scope_wave);
	let (lamp_background, lamp_wax, lamp_rim) = lamp_colours(&pixels, scope_wave, picked);
	Some(ColourGrid {
		theme: dynamic_colours(&pixels, picked),
		scope_wave,
		scope_background,
		scope_trail,
		lamp_background,
		lamp_wax,
		lamp_rim,
	})
}

/// Colours less colourful than this (see [`colourfulness`]) count as greys: too dull to be a
/// bold waveform, and too close to grey for their hue to mean much.
const BOLD: f32 = 0.2;
/// Two bold colours whose hues are closer than this (a twelfth of the colour wheel, 30°) count
/// as the same colour, so the waveform isn't a lighter or darker shade of the background.
const SAME_HUE: f32 = 1.0 / 12.0;
/// The waveform is made at least this saturated, so it looks bold.
const WAVE_SATURATION: f32 = 0.8;
/// A bold waveform's lightness is kept in this range, where a hue looks strongest (red rather
/// than pink or maroon), before it is moved away from the background's (see [`stand_out_from`]).
const WAVE_LIGHTNESS: (f32, f32) = (0.4, 0.6);
/// The waveform's lightness differs from the background's by at least this much.
const WAVE_CONTRAST: f32 = 0.4;
/// The trail colour's hue is at least this far from the waveform's and the background's (a
/// sixth of the colour wheel, 60°), so it reads as a different colour rather than a shade.
const TRAIL_HUE_APART: f32 = 1.0 / 6.0;
/// The trail colour covers at least this share of the cover (1%), so a few stray pixels (or
/// JPEG noise) don't decide it.
const TRAIL_MIN_SHARE: f32 = 0.01;

/// Dynamic Lava Lamp: when the second most common colour covers at least this share as much of
/// the cover as the most common one, the two count as tied and the darker is the background.
const LAMP_TIE: f32 = 0.9;
/// Dynamic Lava Lamp: pixels less colourful than this (see [`colourfulness`]) are greys, left
/// out of the colour families.
const LAMP_FLOOR: f32 = 0.1;
/// Dynamic Lava Lamp: a background less colourful than this has no hue for the wax to clash with.
const LAMP_GREY: f32 = 0.05;
/// Browns (skin, wood, hair) are hues from red to orange, up to this point on the colour wheel
/// (50°)...
const BROWN_HUE: f32 = 50.0 / 360.0;
/// ...that are less colourful than this, so a bright red or orange isn't one.
const BROWN_MAX: f32 = 0.5;
/// Dynamic Lava Lamp: the wax's and rim's lightness differ from the background's by at least
/// this much, so they show up on it.
const LAMP_CONTRAST: f32 = 0.35;
/// How many colour families the colour wheel is split into (each 30° wide).
const HUE_FAMILIES: usize = 12;
/// The Dynamic theme's background is at most this saturated (see [`theme_colours`]).
const THEME_BACKGROUND_SATURATION: f32 = 0.5;
/// Dynamic Dark's background is at most this light: a deep shade of the cover's colour.
const DARK_BACKGROUND: f32 = 0.15;
/// Dynamic Light's background is at least this light: a pale tint of the cover's colour.
const LIGHT_BACKGROUND: f32 = 0.92;
/// The Dynamic theme's text reaches at least this contrast ratio with the background (see
/// [`contrast`]): the accessibility guidelines' minimum for normal text.
const TEXT_CONTRAST: f32 = 4.5;
/// The Dynamic theme's accent reaches at least this contrast ratio with the background: the
/// guidelines' minimum for controls such as the seek bar.
const ACCENT_CONTRAST: f32 = 3.0;
/// The greens the Dynamic themes' "it worked" colour may have, as hues (0 to 1 round the colour
/// wheel): 85° to 150°, where the hand-made themes put theirs.
const SUCCESS_HUES: StatusHues = StatusHues {
	from: 85.0 / 360.0,
	to: 150.0 / 360.0,
	min_saturation: 0.3,
	max_saturation: 0.7,
	fallback: DEFAULT_SUCCESS,
};
/// The oranges the Dynamic themes' "careful" colour may have: 20° to 45°, from deep orange to
/// amber, clear of the reds and the yellows.
const WARNING_HUES: StatusHues = StatusHues {
	from: 20.0 / 360.0,
	to: 45.0 / 360.0,
	min_saturation: 0.6,
	max_saturation: 0.95,
	fallback: DEFAULT_WARNING,
};
/// The Dynamic themes' green and orange status colours are never darker than this...
const STATUS_DARKEST: f32 = 0.15;
/// ...or lighter than this, so they stay a colour rather than turning black or white. On a
/// mid-tone background they then stop short of [`TEXT_CONTRAST`], but still reach
/// [`ACCENT_CONTRAST`]. The hand-made themes keep theirs between about 0.24 and 0.83.
const STATUS_LIGHTEST: f32 = 0.85;
/// A bold Dynamic theme accent is made at least this saturated, so it looks like a colour.
const ACCENT_SATURATION: f32 = 0.6;

/// A family of pixels with similar hue (see [`hue_families`]): how many pixels, and their colour
/// sums, each pixel counted as much as it is colourful, so vivid pixels decide the colour.
#[derive(Debug, Clone, Copy, Default)]
struct HueFamily {
	pixels: usize,
	/// The total colourfulness of its pixels.
	weight: f32,
	/// Red, green and blue sums, each pixel's times its colourfulness.
	rgb: [f32; 3],
}

impl HueFamily {
	fn add(&mut self, rgb: gpui::Rgba, weight: f32) {
		self.pixels += 1;
		self.weight += weight;
		self.rgb[0] += rgb.r * weight;
		self.rgb[1] += rgb.g * weight;
		self.rgb[2] += rgb.b * weight;
	}

	/// The family's average colour. Only called on families with pixels in them.
	fn colour(&self) -> Hsla {
		gpui::Rgba {
			r: self.rgb[0] / self.weight,
			g: self.rgb[1] / self.weight,
			b: self.rgb[2] / self.weight,
			a: 1.0,
		}
		.into()
	}
}

/// The Dynamic Lava Lamp colours for a cover's pixel `colours`, as `(background, wax, rim)`.
///
/// The background is the cover's most common colour, or the darker of the two most common if
/// they are nearly tied ([`LAMP_TIE`]), so a cover that is half white and half dark doesn't
/// give a white lamp by a whisker. The wax is the strongest colour family ([`hue_families`]),
/// skipping browns unless the cover has nothing else, since browns are usually skin, wood or
/// hair rather than the cover's colours. The rim is the strongest family at least
/// [`TRAIL_HUE_APART`] from the wax (and the background, if that has a hue) and covering at
/// least [`TRAIL_MIN_SHARE`] of the cover, again preferring anything to brown. Unlike the
/// scope's colours they keep their own saturation (a dusty purple stays dusty); only their
/// lightness is moved to show up on the background ([`lamp_visible`]). A cover with no colours
/// at all falls back to the scope's `scope_wave`, and no rim.
///
/// A `picked` colour (from the eyedropper) is the wax instead, and the rim is then chosen to
/// differ from it. The background moves to another cover colour if it would be the same colour
/// as the wax (see [`background_beside`]).
fn lamp_colours(
	colours: &[Hsla],
	scope_wave: Hsla,
	picked: Option<Hsla>,
) -> (Hsla, Hsla, Option<Hsla>) {
	let groups = colour_groups(colours);
	let background = lamp_background(&groups);
	let background = match picked {
		Some(picked) => background_beside(&groups, background, picked),
		None => background,
	};
	let (families, browns) = hue_families(colours, background);
	let background_has_hue = colourfulness(background) >= LAMP_GREY;
	let apart_from_background =
		|colour: Hsla, apart: f32| !background_has_hue || hue_gap(colour, background) >= apart;

	let wax_ok = |family: &HueFamily| apart_from_background(family.colour(), SAME_HUE);
	let wax = picked
		.or_else(|| strongest(&families, wax_ok))
		.or_else(|| strongest(&browns, wax_ok));
	let Some(wax) = wax else {
		return (background, lamp_visible(background, scope_wave), None);
	};

	let min_pixels = colours.len() as f32 * TRAIL_MIN_SHARE;
	let rim_ok = |family: &HueFamily| {
		let colour = family.colour();
		family.pixels as f32 >= min_pixels
			&& hue_gap(colour, wax) >= TRAIL_HUE_APART
			&& apart_from_background(colour, TRAIL_HUE_APART)
	};
	let rim = strongest(&families, rim_ok).or_else(|| strongest(&browns, rim_ok));
	(
		background,
		lamp_visible(background, wax),
		rim.map(|rim| lamp_visible(background, rim)),
	)
}

/// The lamp's background from a cover's colour `groups` (most common first): the most common
/// colour, unless the second covers nearly as much ([`LAMP_TIE`]) and is darker.
fn lamp_background(groups: &[ColourGroup]) -> Hsla {
	match groups {
		[first, second, ..]
			if second.cells as f32 >= first.cells as f32 * LAMP_TIE
				&& second.colour.l < first.colour.l =>
		{
			second.colour
		}
		[first, ..] => first.colour,
		[] => gpui::black(),
	}
}

/// Sort a cover's pixel `colours` into [`HUE_FAMILIES`] families by hue, as
/// `(families, browns)`: browns ([`is_brown`]) go in a separate set, so they can be used only
/// when nothing else will do. Greys (less colourful than [`LAMP_FLOOR`]) and pixels in the same
/// colour group as `background` are left out.
fn hue_families(
	colours: &[Hsla],
	background: Hsla,
) -> ([HueFamily; HUE_FAMILIES], [HueFamily; HUE_FAMILIES]) {
	let background_group = group_index(background.into());
	let mut families = [HueFamily::default(); HUE_FAMILIES];
	let mut browns = [HueFamily::default(); HUE_FAMILIES];
	for &colour in colours {
		let weight = colourfulness(colour);
		let rgb = gpui::Rgba::from(colour);
		if weight < LAMP_FLOOR || group_index(rgb) == background_group {
			continue;
		}
		let family = ((colour.h * HUE_FAMILIES as f32) as usize).min(HUE_FAMILIES - 1);
		let set = if is_brown(colour) {
			&mut browns
		} else {
			&mut families
		};
		set[family].add(rgb, weight);
	}
	(families, browns)
}

/// Whether `colour` is a brown: a red-to-orange hue that isn't very colourful.
fn is_brown(colour: Hsla) -> bool {
	colour.h < BROWN_HUE && colourfulness(colour) < BROWN_MAX
}

/// The colour of the family with the most colour overall among those with pixels that `keep`
/// accepts, or `None` if there is none.
fn strongest(families: &[HueFamily], keep: impl Fn(&HueFamily) -> bool) -> Option<Hsla> {
	families
		.iter()
		.filter(|family| family.pixels > 0 && keep(family))
		.max_by(|a, b| a.weight.total_cmp(&b.weight))
		.map(HueFamily::colour)
}

/// How far apart two hues are, the short way round the colour wheel (0 to 0.5).
fn hue_gap(a: Hsla, b: Hsla) -> f32 {
	let apart = (a.h - b.h).abs();
	apart.min(1.0 - apart)
}

/// `colour` with its lightness moved at least [`LAMP_CONTRAST`] away from `background`'s
/// (lighter on a dark background, darker on a light one). Hue and saturation are kept.
fn lamp_visible(background: Hsla, colour: Hsla) -> Hsla {
	// `max` then `min` rather than `clamp`, as in [`stand_out_from`].
	let l = if background.l < 0.5 {
		colour.l.max(background.l + LAMP_CONTRAST).min(1.0)
	} else {
		colour.l.min(background.l - LAMP_CONTRAST).max(0.0)
	};
	Hsla {
		l,
		a: 1.0,
		..colour
	}
}

/// A group of similar colours in a cover: how many grid cells fell into it, and their average.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ColourGroup {
	cells: usize,
	colour: Hsla,
}

/// The Dynamic Blur Scope colours for a cover's pixel `colours`, as `(wave, background)`.
///
/// The background is the cover's most common colour. The waveform is the cover's strongest
/// accent: of the other colours that are bold and a different hue, the one with the most
/// colour overall ([`accent_weight`]), so a small vivid red beats a large dull tan. A cover in
/// only one colour gets that colour's opposite on the colour wheel, and a grey cover a
/// contrasting grey. Either way the waveform is then made bold and lighter or darker than the
/// background (see [`stand_out_from`]).
fn scope_colours(colours: &[Hsla]) -> (Hsla, Hsla) {
	let groups = colour_groups(colours);
	let background = groups.first().map_or(gpui::black(), |group| group.colour);
	let wave = strongest_accent(&groups, background);
	(stand_out_from(background, wave), background)
}

/// A background `picked` (the accent chosen with the eyedropper) can stand out from. Normally
/// that is the cover's own `background`. But if they are the same colour (both bold, hues within
/// [`SAME_HUE`]), the window would be shades of one colour, so the background becomes the most
/// common of the cover's colour `groups` with a different hue, as long as it covers at least
/// [`BACKGROUND_MIN_SHARE`] of the cover: a speck of colour never fills the window. A cover with
/// no such colour keeps its own background.
fn background_beside(groups: &[ColourGroup], background: Hsla, picked: Hsla) -> Hsla {
	if !same_hue(background, picked) {
		return background;
	}
	let pixels: usize = groups.iter().map(|group| group.cells).sum();
	let min_cells = pixels as f32 * BACKGROUND_MIN_SHARE;
	groups
		.iter()
		.filter(|group| group.cells as f32 >= min_cells)
		.map(|group| group.colour)
		.find(|&colour| !same_hue(colour, picked))
		.unwrap_or(background)
}

/// The least of the cover a colour must cover to replace the background when the eyedropper's
/// colour is the background's own colour (see [`background_beside`]).
const BACKGROUND_MIN_SHARE: f32 = 0.1;

/// The cover's strongest accent, from its colour `groups` (most common first, so the first is
/// the `background`): of the other bold colours with a different hue from the background, the
/// one with the most colour overall ([`accent_weight`]). A cover in only one colour gets that
/// colour's opposite on the colour wheel.
fn strongest_accent(groups: &[ColourGroup], background: Hsla) -> Hsla {
	groups
		.iter()
		.skip(1)
		.filter(|group| is_bold(group.colour) && !same_hue(group.colour, background))
		.max_by(|a, b| accent_weight(a).total_cmp(&accent_weight(b)))
		.map_or_else(|| complementary(background), |group| group.colour)
}

/// The colours of all three Dynamic themes for a cover's pixel `colours`, built around the
/// `picked` colour if the user picked one (see [`theme_colours`]).
fn dynamic_colours(colours: &[Hsla], picked: Option<Hsla>) -> DynamicColours {
	let groups = colour_groups(colours);
	DynamicColours {
		cover: theme_colours(&groups, Tone::Cover, picked),
		dark: theme_colours(&groups, Tone::Dark, picked),
		light: theme_colours(&groups, Tone::Light, picked),
	}
}

/// A Dynamic theme's colours, from a cover's colour `groups` (most common first, see
/// [`colour_groups`]) and the theme's `tone`.
///
/// - Background: the most common colour, with its saturation capped at
///   [`THEME_BACKGROUND_SATURATION`] (a full-strength colour over the whole window is tiring to
///   read on, and leaves the accent nothing to stand out from). For [`Tone::Dark`] it is made at
///   most [`DARK_BACKGROUND`] light, for [`Tone::Light`] at least [`LIGHT_BACKGROUND`].
/// - Text: the most common quiet (not bold) colour that already reads well on the background
///   ([`TEXT_CONTRAST`]). If the cover has none, a near-white or near-black tinted with the
///   background's hue.
/// - Accent: the strongest accent ([`strongest_accent`]), made at least
///   [`ACCENT_SATURATION`] saturated.
///
/// The text and accent are then made lighter or darker, if needed, until they reach
/// [`TEXT_CONTRAST`] and [`ACCENT_CONTRAST`] against the background ([`with_contrast`]).
///
/// A `picked` colour (from the eyedropper) is the accent instead of the strongest accent. The
/// background, text and status colours still come from the cover, so the theme keeps several
/// colours rather than shades of one; only if the picked colour is the cover's main colour does
/// the background move to another (see [`background_beside`]).
fn theme_colours(groups: &[ColourGroup], tone: Tone, picked: Option<Hsla>) -> ThemeColours {
	let most_common = groups.first().map_or(gpui::black(), |group| group.colour);
	let cover_background = match picked {
		Some(picked) => background_beside(groups, most_common, picked),
		None => most_common,
	};
	let l = match tone {
		Tone::Cover => cover_background.l,
		Tone::Dark => cover_background.l.min(DARK_BACKGROUND),
		Tone::Light => cover_background.l.max(LIGHT_BACKGROUND),
	};
	let background = Hsla {
		s: cover_background.s.min(THEME_BACKGROUND_SATURATION),
		l,
		a: 1.0,
		..cover_background
	};
	let dark = is_dark(background);

	// Every group may be the text, the most common one too: in Dynamic Dark, a white cover's
	// white makes good text on the dark background. Groups too close to the background fail
	// the contrast test anyway.
	let cover_text = groups
		.iter()
		.map(|group| group.colour)
		.find(|&colour| !is_bold(colour) && contrast(colour, background) >= TEXT_CONTRAST);
	let text = cover_text.unwrap_or(Hsla {
		h: background.h,
		s: background.s.min(0.2),
		l: if dark { 0.95 } else { 0.1 },
		a: 1.0,
	});

	let accent = picked.unwrap_or_else(|| strongest_accent(groups, cover_background));
	let accent = if is_bold(accent) {
		Hsla {
			s: accent.s.max(ACCENT_SATURATION),
			..accent
		}
	} else {
		accent
	};

	ThemeColours {
		background,
		text: with_contrast(text, background, TEXT_CONTRAST),
		accent: with_contrast(accent, background, ACCENT_CONTRAST),
		success: status_colour(groups, background, &SUCCESS_HUES),
		warning: status_colour(groups, background, &WARNING_HUES),
	}
}

/// The range of colours a Dynamic theme's status colour (green "it worked", orange "careful")
/// must stay inside, so it keeps its meaning whatever the cover looks like.
struct StatusHues {
	/// The lowest hue allowed (0 to 1 round the colour wheel).
	from: f32,
	/// The highest hue allowed.
	to: f32,
	/// The least saturated it may be, so it never looks grey.
	min_saturation: f32,
	/// The most saturated it may be, so it never glows.
	max_saturation: f32,
	/// The colour used when the cover has none in the range: the other themes' default.
	fallback: Hsla,
}

/// A status colour that belongs to the cover: of the cover's bold colours (`groups`, most
/// common first) whose hue is inside `hues`, the most common one, so a cover with a green
/// in it gets that green for "it worked". A cover without one gets `hues.fallback`. The
/// saturation is then kept inside the range, and the colour made lighter or darker until it
/// reads as well as normal text on `background` ([`TEXT_CONTRAST`]), but never past
/// [`STATUS_DARKEST`] or [`STATUS_LIGHTEST`].
fn status_colour(groups: &[ColourGroup], background: Hsla, hues: &StatusHues) -> Hsla {
	let in_range = |colour: Hsla| is_bold(colour) && (hues.from..=hues.to).contains(&colour.h);
	let colour = groups
		.iter()
		.map(|group| group.colour)
		.find(|&colour| in_range(colour))
		.unwrap_or(hues.fallback);
	let colour = Hsla {
		s: colour.s.clamp(hues.min_saturation, hues.max_saturation),
		l: colour.l.clamp(STATUS_DARKEST, STATUS_LIGHTEST),
		a: 1.0,
		..colour
	};
	// Like `with_contrast`, but it stops at the lightness limits instead of ending at white or
	// black: a slightly less crisp green still means "fine", a white one means nothing. On a
	// mid-tone background either direction may win, so both are tried.
	let lighter = towards_contrast(colour, background, 0.02);
	let darker = towards_contrast(colour, background, -0.02);
	if contrast(lighter, background) >= contrast(darker, background) {
		lighter
	} else {
		darker
	}
}

/// `colour` stepped lighter (`step` above 0) or darker (below 0) until it reaches
/// [`TEXT_CONTRAST`] on `background` or hits [`STATUS_LIGHTEST`] / [`STATUS_DARKEST`].
fn towards_contrast(mut colour: Hsla, background: Hsla, step: f32) -> Hsla {
	while contrast(colour, background) < TEXT_CONTRAST
		&& (STATUS_DARKEST..=STATUS_LIGHTEST).contains(&(colour.l + step))
	{
		colour.l += step;
	}
	colour
}

/// Whether light text reads better than dark text on `background`.
pub fn is_dark(background: Hsla) -> bool {
	contrast(gpui::white(), background) > contrast(gpui::black(), background)
}

/// How bright a colour looks to the eye, from 0 (black) to 1 (white): the "relative luminance"
/// of the WCAG accessibility guidelines. Green looks much brighter than blue at the same
/// strength, so the channels are weighted.
fn luminance(colour: Hsla) -> f32 {
	let rgb = gpui::Rgba::from(colour);
	// Undo the screen's gamma curve, so the values are proportional to real light.
	let linear = |value: f32| {
		if value <= 0.04045 {
			value / 12.92
		} else {
			((value + 0.055) / 1.055).powf(2.4)
		}
	};
	0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

/// `colour` made lighter or darker, keeping its hue, until it reads as well as normal text on
/// `background` ([`TEXT_CONTRAST`]). The Dynamic themes use it for their "danger" red.
pub fn readable_on(colour: Hsla, background: Hsla) -> Hsla {
	with_contrast(colour, background, TEXT_CONTRAST)
}

/// The WCAG contrast ratio between two colours: 1 for the same brightness, up to 21 for black
/// on white. The guidelines ask for 4.5 for normal text and 3 for buttons and other controls.
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
	let (a, b) = (luminance(a), luminance(b));
	(a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `colour` made lighter (on a dark `background`) or darker (on a light one), a step at a time,
/// until its contrast with the background is at least `ratio`. Hue and saturation are kept.
/// At the end of the road it is white or black, which always reach about 4.5 at least.
fn with_contrast(colour: Hsla, background: Hsla, ratio: f32) -> Hsla {
	let step = if is_dark(background) { 0.02 } else { -0.02 };
	let mut colour = Hsla { a: 1.0, ..colour };
	while contrast(colour, background) < ratio && (0.0..=1.0).contains(&(colour.l + step)) {
		colour.l += step;
	}
	if contrast(colour, background) < ratio {
		colour.l = if step > 0.0 { 1.0 } else { 0.0 };
	}
	colour
}

/// The colour older Dynamic Blur Scope waveforms fade into, for a cover's pixel `colours` and
/// the scope's `background` and `wave` (from [`scope_colours`]).
///
/// Picked like the waveform: of the bold colours covering at least [`TRAIL_MIN_SHARE`] of the
/// cover, whose hues are at least [`TRAIL_HUE_APART`] from both the waveform's and the
/// background's, the one with the most colour overall ([`accent_weight`]). It is then made to
/// stand out against the background the same way the waveform is ([`stand_out_from`]). `None`
/// when the cover has no such colour, so the trail simply fades in the waveform's colour.
fn scope_trail(colours: &[Hsla], background: Hsla, wave: Hsla) -> Option<Hsla> {
	let min_pixels = colours.len() as f32 * TRAIL_MIN_SHARE;
	let trail = colour_groups(colours)
		.into_iter()
		.filter(|group| group.cells as f32 >= min_pixels)
		.filter(|group| is_bold(group.colour))
		.filter(|group| hues_apart(group.colour, wave) && hues_apart(group.colour, background))
		.max_by(|a, b| accent_weight(a).total_cmp(&accent_weight(b)))?;
	Some(stand_out_from(background, trail.colour))
}

/// Whether bold colour `colour` is a clearly different colour from `other`: `other` is grey
/// (it has no hue to clash with), or their hues are at least [`TRAIL_HUE_APART`] apart.
fn hues_apart(colour: Hsla, other: Hsla) -> bool {
	if !is_bold(other) {
		return true;
	}
	// Hue goes round a circle (0 and 1 are both red), so take the shorter way round.
	let apart = (colour.h - other.h).abs();
	apart.min(1.0 - apart) >= TRAIL_HUE_APART
}

/// How strongly a group of colours stands out as an accent: how much of the cover it covers,
/// times how colourful it is.
fn accent_weight(group: &ColourGroup) -> f32 {
	group.cells as f32 * colourfulness(group.colour)
}

/// Sort `colours` into groups of similar colour, most common first. Each of red, green and
/// blue is split into four bands (dark to bright), so there are at most 64 groups.
fn colour_groups(colours: &[Hsla]) -> Vec<ColourGroup> {
	// For each group: the red, green and blue sums, and how many colours were added.
	let mut sums = [[0.0f32; 4]; 64];
	for &colour in colours {
		let rgb = gpui::Rgba::from(colour);
		let sum = &mut sums[group_index(rgb)];
		sum[0] += rgb.r;
		sum[1] += rgb.g;
		sum[2] += rgb.b;
		sum[3] += 1.0;
	}
	let mut groups: Vec<ColourGroup> = sums
		.iter()
		.filter(|sum| sum[3] > 0.0)
		.map(|&[r, g, b, count]| ColourGroup {
			cells: count as usize,
			colour: gpui::Rgba {
				r: r / count,
				g: g / count,
				b: b / count,
				a: 1.0,
			}
			.into(),
		})
		.collect();
	// Most cells first (`Reverse` flips the order). The sort keeps equally common groups in
	// their order, so the result never varies.
	groups.sort_by_key(|group| std::cmp::Reverse(group.cells));
	groups
}

/// Which of [`colour_groups`]' 64 groups `rgb` falls in.
fn group_index(rgb: gpui::Rgba) -> usize {
	let band = |value: f32| ((value * 4.0) as usize).min(3);
	band(rgb.r) * 16 + band(rgb.g) * 4 + band(rgb.b)
}

/// How strong a colour looks (0 for greys, black and white; 1 for a pure hue). Saturation alone
/// isn't enough: a nearly black pixel can have full saturation but still looks black.
fn colourfulness(colour: Hsla) -> f32 {
	colour.s * (1.0 - (2.0 * colour.l - 1.0).abs())
}

/// Whether `colour` is colourful enough to make a bold waveform.
fn is_bold(colour: Hsla) -> bool {
	colourfulness(colour) >= BOLD
}

/// Whether two colours look like the same colour: both bold with hues within [`SAME_HUE`]. A
/// bold colour never matches a grey one.
fn same_hue(a: Hsla, b: Hsla) -> bool {
	if !is_bold(a) || !is_bold(b) {
		return false;
	}
	// Hue goes round a circle (0 and 1 are both red), so take the shorter way round.
	let apart = (a.h - b.h).abs();
	apart.min(1.0 - apart) < SAME_HUE
}

/// `wave` adjusted to stand out against `background`. Bold colours are made at least
/// [`WAVE_SATURATION`] saturated and brought into [`WAVE_LIGHTNESS`], their strongest tone
/// (greys stay grey). Then the lightness is moved at least [`WAVE_CONTRAST`] away from the
/// background's, lighter on a dark background and darker on a light one.
fn stand_out_from(background: Hsla, wave: Hsla) -> Hsla {
	let (s, l) = if is_bold(wave) {
		let (darkest, lightest) = WAVE_LIGHTNESS;
		(wave.s.max(WAVE_SATURATION), wave.l.clamp(darkest, lightest))
	} else {
		(wave.s, wave.l)
	};
	// `max` then `min` rather than `clamp`: rounding can put the limits a hair the wrong way
	// round (0.5 - 0.4 is just under 0.1 in `f32`), and `clamp` panics when they are.
	let l = if background.l < 0.5 {
		l.max(background.l + WAVE_CONTRAST).min(0.9)
	} else {
		l.min(background.l - WAVE_CONTRAST).max(0.1)
	};
	Hsla {
		s,
		l,
		a: 1.0,
		..wave
	}
}

/// The average colour from blue, green and red sums over `count` pixels (`[b, g, r, count]`).
fn average_colour(&[b, g, r, count]: &[u64; 4]) -> Hsla {
	let channel = |sum: u64| sum as f32 / count.max(1) as f32 / 255.0;
	gpui::Rgba {
		r: channel(r),
		g: channel(g),
		b: channel(b),
		a: 1.0,
	}
	.into()
}

/// The colour opposite `colour` on the colour wheel (its hue turned half way round), with the
/// same saturation and lightness. Greys have no hue, so they stay as they are.
fn complementary(colour: Hsla) -> Hsla {
	Hsla {
		h: (colour.h + 0.5) % 1.0,
		..colour
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn backdrop_keeps_the_shape_and_shrinks_to_its_size() {
		assert_eq!(super::backdrop_size(3000, 3000), (192, 192));
		assert_eq!(super::backdrop_size(1200, 600), (192, 96));
		assert_eq!(super::backdrop_size(600, 1200), (96, 192));
		assert_eq!(super::backdrop_size(150, 100), (150, 100));
		assert_eq!(super::backdrop_size(50000, 10), (192, 1));
	}

	#[test]
	fn backdrop_softens_a_sharp_edge() {
		use std::sync::Arc;

		use gpui::RenderImage;
		use image::{Frame, ImageBuffer, Rgba};

		// Left half black, right half white, with a hard edge in the middle.
		let sharp = ImageBuffer::from_fn(384, 384, |x, _| {
			let v = if x < 192 { 0 } else { 255 };
			Rgba([v, v, v, 255])
		});
		let cover = Arc::new(RenderImage::new(vec![Frame::new(sharp)]));
		let backdrop = super::blurred_backdrop(&[cover]).expect("a backdrop");
		let size = backdrop.size(0);
		assert_eq!((u32::from(size.width), u32::from(size.height)), (192, 192));
		let bytes = backdrop.as_bytes(0).expect("pixels");
		let grey_at = |x: usize| bytes[(96 * 192 + x) * 4];
		// Far from the edge the halves keep their colour; next to it they blend into grey.
		assert!(grey_at(2) < 20, "left side stays dark: {}", grey_at(2));
		assert!(
			grey_at(189) > 235,
			"right side stays light: {}",
			grey_at(189)
		);
		assert!(
			(60..200).contains(&grey_at(95)),
			"the edge is blurred: {}",
			grey_at(95)
		);
	}

	use super::*;

	fn solid_image(width: u32, height: u32) -> Arc<RenderImage> {
		let buffer = ImageBuffer::from_pixel(width, height, Rgba([10, 20, 30, 255]));
		Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
	}

	fn sizes(copies: &[Arc<RenderImage>]) -> Vec<(u32, u32)> {
		copies
			.iter()
			.map(|c| {
				let s = c.size(0);
				(u32::from(s.width), u32::from(s.height))
			})
			.collect()
	}

	#[test]
	fn copies_halve_until_they_get_small() {
		let copies = with_smaller_copies(solid_image(1000, 500));
		assert_eq!(
			sizes(&copies),
			vec![(1000, 500), (500, 250), (250, 125), (125, 62)]
		);
	}

	#[test]
	fn a_huge_cover_keeps_only_the_copies_that_can_be_drawn() {
		let copies = with_smaller_copies(solid_image(2400, 2400));
		// 2400 is dropped: 1200 still fills the largest box.
		assert_eq!(sizes(&copies).first(), Some(&(1200, 1200)));
		assert_eq!(sizes(&copies).last(), Some(&(75, 75)));
	}

	#[test]
	fn a_large_cover_is_kept_when_its_half_is_too_small() {
		let copies = with_smaller_copies(solid_image(2000, 2000));
		assert_eq!(sizes(&copies).first(), Some(&(2000, 2000)));
	}

	#[test]
	fn unneeded_copies_stop_at_the_largest_box() {
		assert_eq!(unneeded_copies(&[3000, 1500, 750]), 1);
		assert_eq!(unneeded_copies(&[4800, 2400, 1200, 600]), 2);
		assert_eq!(unneeded_copies(&[1199, 599]), 0);
		assert_eq!(unneeded_copies(&[500]), 0);
		assert_eq!(unneeded_copies(&[]), 0);
	}

	#[test]
	fn small_cover_gets_no_copies() {
		assert_eq!(with_smaller_copies(solid_image(100, 100)).len(), 1);
	}

	#[test]
	fn copies_keep_the_colours() {
		let copies = with_smaller_copies(solid_image(256, 256));
		let half = copies[1].as_bytes(0).expect("one frame");
		assert_eq!(&half[..4], &[10, 20, 30, 255]);
	}

	#[test]
	fn picks_smallest_copy_that_fills_the_box() {
		let sides = [3000, 1500, 750, 375, 187, 93];
		assert_eq!(index_for_box(&sides, 600.0), 2);
		assert_eq!(index_for_box(&sides, 750.0), 2);
		assert_eq!(index_for_box(&sides, 751.0), 1);
		assert_eq!(index_for_box(&sides, 90.0), 5);
	}

	#[test]
	fn box_bigger_than_the_cover_uses_the_full_cover() {
		assert_eq!(index_for_box(&[500, 250, 125], 800.0), 0);
		assert_eq!(index_for_box(&[], 800.0), 0);
	}

	fn rgb(r: f32, g: f32, b: f32) -> Hsla {
		gpui::Rgba { r, g, b, a: 1.0 }.into()
	}

	/// `count` copies of each colour, as a cover's grid would hold them.
	fn cover(colours: &[(Hsla, usize)]) -> Vec<Hsla> {
		colours
			.iter()
			.flat_map(|&(colour, count)| std::iter::repeat_n(colour, count))
			.collect()
	}

	fn hue_near(colour: Hsla, expected: Hsla) -> bool {
		let apart = (colour.h - expected.h).abs();
		apart.min(1.0 - apart) < 0.02
	}

	#[test]
	fn the_scope_background_is_the_most_common_colour() {
		let navy = rgb(0.05, 0.1, 0.4);
		let red = rgb(0.9, 0.1, 0.1);
		let (_, background) = scope_colours(&cover(&[(red, 3), (navy, 10), (red, 2)]));
		assert!(
			(gpui::Rgba::from(background).b - 0.4).abs() < 0.01,
			"navy, got {background:?}"
		);
		assert!(hue_near(background, navy));
	}

	#[test]
	fn the_scope_wave_is_the_most_common_bold_colour_after_the_background() {
		let navy = rgb(0.05, 0.1, 0.4);
		let red = rgb(0.9, 0.1, 0.1);
		let green = rgb(0.1, 0.8, 0.2);
		let (wave, _) = scope_colours(&cover(&[(navy, 10), (green, 2), (red, 4)]));
		assert!(hue_near(wave, red), "red, got {wave:?}");
	}

	#[test]
	fn a_small_vivid_accent_beats_a_larger_dull_one() {
		let navy = rgb(0.05, 0.1, 0.4);
		let tan = rgb(0.7, 0.6, 0.45);
		let red = rgb(0.9, 0.1, 0.1);
		let (wave, _) = scope_colours(&cover(&[(navy, 20), (tan, 8), (red, 3)]));
		assert!(hue_near(wave, red), "red, got {wave:?}");
	}

	#[test]
	fn red_pen_on_white_gives_a_strong_red_wave_on_white() {
		// A 64-pixel white cover with three thin red lines, like a pen drawing. Averaged into
		// grid cells the lines would turn pale pink; the wave should still be a true red.
		let (width, height) = (64, 64);
		let mut bgra = [255u8, 255, 255, 255].repeat(width * height);
		for y in 0..height {
			for x in [10, 30, 50] {
				bgra[(y * width + x) * 4..][..4].copy_from_slice(&[30, 30, 220, 255]);
			}
		}
		let grid = colour_grid(&bgra, width, height, None).expect("a grid");
		let red = rgb(0.86, 0.12, 0.12);
		assert!(
			grid.scope_background.l > 0.95,
			"white, got {:?}",
			grid.scope_background
		);
		let wave = grid.scope_wave;
		assert!(hue_near(wave, red), "red, got {wave:?}");
		assert!(wave.s >= WAVE_SATURATION, "saturated, got {wave:?}");
		let (darkest, lightest) = WAVE_LIGHTNESS;
		assert!(
			(darkest..=lightest).contains(&wave.l),
			"strong tone, got {wave:?}"
		);
	}

	#[test]
	fn dull_colours_are_skipped_for_the_wave() {
		let navy = rgb(0.05, 0.1, 0.4);
		let grey = rgb(0.5, 0.5, 0.5);
		// Fully saturated, but so dark it looks black.
		let almost_black = rgb(0.02, 0.0, 0.0);
		let orange = rgb(1.0, 0.5, 0.0);
		let colours = cover(&[(navy, 10), (grey, 5), (almost_black, 4), (orange, 2)]);
		let (wave, _) = scope_colours(&colours);
		assert!(hue_near(wave, orange), "orange, got {wave:?}");
	}

	#[test]
	fn a_shade_of_the_background_colour_is_skipped_for_the_wave() {
		let navy = rgb(0.05, 0.1, 0.4);
		let light_blue = rgb(0.4, 0.6, 1.0);
		let yellow = rgb(0.9, 0.8, 0.1);
		let (wave, _) = scope_colours(&cover(&[(navy, 10), (light_blue, 5), (yellow, 2)]));
		assert!(hue_near(wave, yellow), "yellow, got {wave:?}");
	}

	/// The scope's `(wave, background, trail)` for a cover's pixel `colours`.
	fn all_scope_colours(colours: &[Hsla]) -> (Hsla, Hsla, Option<Hsla>) {
		let (wave, background) = scope_colours(colours);
		(wave, background, scope_trail(colours, background, wave))
	}

	/// The lamp's `(background, wax, rim)` for a cover's pixel `colours`.
	fn all_lamp_colours(colours: &[Hsla]) -> (Hsla, Hsla, Option<Hsla>) {
		let (wave, _) = scope_colours(colours);
		lamp_colours(colours, wave, None)
	}

	#[test]
	fn a_near_tie_gives_the_lamp_the_darker_background() {
		let white = rgb(0.98, 0.98, 0.98);
		let navy = rgb(0.04, 0.09, 0.13);
		let purple = rgb(0.45, 0.25, 0.4);
		let (background, _, _) = all_lamp_colours(&cover(&[(white, 50), (navy, 48), (purple, 10)]));
		assert!(background.l < 0.2, "navy, got {background:?}");
	}

	#[test]
	fn a_clear_winner_stays_the_lamp_background_even_if_lighter() {
		let white = rgb(0.98, 0.98, 0.98);
		let navy = rgb(0.04, 0.09, 0.13);
		let purple = rgb(0.45, 0.25, 0.4);
		let (background, _, _) = all_lamp_colours(&cover(&[(white, 80), (navy, 20), (purple, 10)]));
		assert!(background.l > 0.9, "white, got {background:?}");
	}

	#[test]
	fn the_lamp_skips_browns_for_purple_wax_and_green_rims() {
		// Like Demon Days: a navy border, lots of skin and brown, some purple, a little green.
		let navy = rgb(0.04, 0.09, 0.13);
		let brown = rgb(0.45, 0.3, 0.15);
		let purple = rgb(0.45, 0.25, 0.4);
		let green = rgb(0.45, 0.55, 0.3);
		let (background, wax, rim) = all_lamp_colours(&cover(&[
			(navy, 100),
			(brown, 40),
			(purple, 20),
			(green, 10),
		]));
		assert!(background.l < 0.2, "navy, got {background:?}");
		assert!(hue_near(wax, purple), "purple, got {wax:?}");
		let rim = rim.expect("a rim colour");
		assert!(hue_near(rim, green), "green, got {rim:?}");
	}

	#[test]
	fn a_cover_with_only_brown_gets_brown_wax() {
		let white = rgb(0.98, 0.98, 0.98);
		let brown = rgb(0.45, 0.3, 0.15);
		let (_, wax, rim) = all_lamp_colours(&cover(&[(white, 60), (brown, 40)]));
		assert!(hue_near(wax, brown), "brown, got {wax:?}");
		assert_eq!(rim, None);
	}

	#[test]
	fn a_bright_red_is_not_a_brown() {
		assert!(!is_brown(rgb(0.86, 0.12, 0.12)));
		assert!(is_brown(rgb(0.45, 0.3, 0.15)));
	}

	#[test]
	fn lamp_wax_keeps_its_saturation_and_shows_on_the_background() {
		let navy = rgb(0.04, 0.09, 0.13);
		let purple = rgb(0.45, 0.25, 0.4);
		let (background, wax, _) = all_lamp_colours(&cover(&[(navy, 100), (purple, 20)]));
		assert!(
			(wax.s - purple.s).abs() < 0.01,
			"keeps the purple's saturation, got {wax:?}"
		);
		assert!(
			wax.l - background.l >= LAMP_CONTRAST - 1e-4,
			"stands out from the background, got {wax:?}"
		);
	}

	#[test]
	fn a_grey_cover_falls_back_to_the_scope_wave_for_the_lamp() {
		let white = rgb(0.98, 0.98, 0.98);
		let grey = rgb(0.5, 0.5, 0.5);
		let colours = cover(&[(white, 60), (grey, 40)]);
		let (wave, _) = scope_colours(&colours);
		let (background, wax, rim) = lamp_colours(&colours, wave, None);
		assert!(hue_near(wax, wave), "the scope's wave, got {wax:?}");
		assert!(background.l - wax.l >= LAMP_CONTRAST - 1e-4);
		assert_eq!(rim, None);
	}

	#[test]
	fn red_and_green_on_black_fade_the_red_wave_into_green() {
		// Like a black poster with a red picture and green lettering.
		let black = rgb(0.02, 0.02, 0.02);
		let red = rgb(0.9, 0.1, 0.05);
		let green = rgb(0.2, 0.8, 0.4);
		let (wave, background, trail) =
			all_scope_colours(&cover(&[(black, 50), (red, 30), (green, 20)]));
		assert!(background.l < 0.05, "black, got {background:?}");
		assert!(hue_near(wave, red), "red, got {wave:?}");
		let trail = trail.expect("a trail colour");
		assert!(hue_near(trail, green), "green, got {trail:?}");
		assert!(
			trail.l - background.l >= WAVE_CONTRAST - 1e-4,
			"stands out from the background, got {trail:?}"
		);
	}

	#[test]
	fn a_cover_without_a_third_colour_has_no_trail_colour() {
		let white = rgb(1.0, 1.0, 1.0);
		let red = rgb(0.86, 0.12, 0.12);
		let grey = rgb(0.5, 0.5, 0.5);
		let (_, _, trail) = all_scope_colours(&cover(&[(white, 60), (red, 10), (grey, 30)]));
		assert_eq!(trail, None);
	}

	#[test]
	fn a_neighbouring_hue_is_not_a_trail_colour() {
		// Orange is a different group from red, but too close to it to read as a third colour.
		let black = rgb(0.02, 0.02, 0.02);
		let red = rgb(0.9, 0.1, 0.05);
		let orange = rgb(1.0, 0.5, 0.0);
		let (_, _, trail) = all_scope_colours(&cover(&[(black, 60), (red, 30), (orange, 10)]));
		assert_eq!(trail, None);
	}

	#[test]
	fn a_few_stray_pixels_are_not_a_trail_colour() {
		let black = rgb(0.02, 0.02, 0.02);
		let red = rgb(0.9, 0.1, 0.05);
		let green = rgb(0.2, 0.8, 0.4);
		let (_, _, trail) = all_scope_colours(&cover(&[(black, 700), (red, 299), (green, 1)]));
		assert_eq!(trail, None);
	}

	#[test]
	fn a_cover_in_one_colour_gets_the_opposite_colour_for_the_wave() {
		let red = rgb(0.8, 0.1, 0.1);
		let (wave, background) = scope_colours(&cover(&[(red, 16)]));
		assert!(hue_near(wave, complementary(background)), "got {wave:?}");
	}

	#[test]
	fn a_grey_cover_gets_a_contrasting_grey_wave() {
		let dark_grey = rgb(0.2, 0.2, 0.2);
		let (wave, background) = scope_colours(&cover(&[(dark_grey, 16)]));
		assert_eq!(wave.s, 0.0, "no colour is invented");
		assert!(wave.l - background.l >= WAVE_CONTRAST - 1e-4);
	}

	#[test]
	fn the_wave_is_bold_and_stands_out_from_dark_and_light_backgrounds() {
		let muted_red = rgb(0.6, 0.3, 0.3);
		for background in [
			rgb(0.05, 0.1, 0.4),
			rgb(0.95, 0.95, 0.85),
			rgb(0.5, 0.5, 0.5),
		] {
			let wave = stand_out_from(background, muted_red);
			assert!(wave.s >= WAVE_SATURATION, "bold, got {wave:?}");
			// A pale accent isn't left pale: away from a mid-grey background, it is in its
			// strongest tone.
			if (background.l - 0.5).abs() > WAVE_CONTRAST {
				let (darkest, lightest) = WAVE_LIGHTNESS;
				assert!((darkest..=lightest).contains(&wave.l), "{wave:?}");
			}
			assert!(
				(wave.l - background.l).abs() >= WAVE_CONTRAST - 1e-4,
				"{wave:?} against {background:?}"
			);
		}
	}

	#[test]
	fn hues_match_the_short_way_round_the_colour_wheel() {
		let red = rgb(0.9, 0.1, 0.1);
		let crimson = rgb(0.9, 0.1, 0.25);
		let teal = rgb(0.1, 0.7, 0.7);
		assert!(same_hue(red, crimson), "both reds, either side of 0");
		assert!(!same_hue(red, teal));
		assert!(!same_hue(red, rgb(0.5, 0.5, 0.5)), "grey matches nothing");
	}

	#[test]
	fn complementary_keeps_greys_and_wraps_the_hue() {
		let grey = Hsla {
			h: 0.0,
			s: 0.0,
			l: 0.5,
			a: 1.0,
		};
		assert_eq!(complementary(grey).l, 0.5);
		assert_eq!(complementary(grey).s, 0.0);
		let late = Hsla {
			h: 0.75,
			s: 1.0,
			l: 0.5,
			a: 1.0,
		};
		assert!((complementary(late).h - 0.25).abs() < 1e-6);
	}

	#[test]
	fn colour_grid_rejects_empty_or_short_images() {
		assert_eq!(colour_grid(&[], 0, 0, None), None);
		assert_eq!(
			colour_grid(&[0; 8], 2, 2, None),
			None,
			"4 pixels need 16 bytes"
		);
	}

	#[test]
	fn colour_grid_of_uses_the_smallest_copy() {
		let grid =
			colour_grid_of(&with_smaller_copies(solid_image(256, 256)), None).expect("a grid");
		// The test image is blue 10, green 20, red 30 in every pixel, so that is its most common
		// colour.
		let colour = gpui::Rgba::from(grid.scope_background);
		assert!((colour.r - 30.0 / 255.0).abs() < 0.01, "got {colour:?}");
		assert!((colour.b - 10.0 / 255.0).abs() < 0.01, "got {colour:?}");
		assert_eq!(colour_grid_of(&[], None), None);
	}

	#[test]
	fn contrast_matches_the_wcag_values() {
		let (black, white) = (gpui::black(), gpui::white());
		assert!((contrast(black, white) - 21.0).abs() < 0.01);
		assert!((contrast(white, black) - 21.0).abs() < 0.01, "either order");
		assert!((contrast(white, white) - 1.0).abs() < 0.01);
		// Pure red on white is a well-known 4.0.
		assert!((contrast(rgb(1.0, 0.0, 0.0), white) - 4.0).abs() < 0.01);
	}

	#[test]
	fn a_white_cover_with_black_text_and_red_gives_those_three() {
		let white = rgb(0.96, 0.96, 0.95);
		let black = rgb(0.05, 0.05, 0.05);
		let red = rgb(0.85, 0.1, 0.1);
		let theme = dynamic_colours(&cover(&[(white, 70), (black, 20), (red, 10)]), None).cover;
		assert!(
			theme.background.l > 0.9,
			"white, got {:?}",
			theme.background
		);
		assert!(theme.text.l < 0.1, "black, got {:?}", theme.text);
		assert!(hue_near(theme.accent, red), "red, got {:?}", theme.accent);
	}

	#[test]
	fn a_dark_cover_with_yellow_lettering_has_a_yellow_accent_and_light_text() {
		let black = rgb(0.06, 0.06, 0.08);
		let yellow = rgb(0.95, 0.8, 0.1);
		let theme = dynamic_colours(&cover(&[(black, 90), (yellow, 10)]), None).cover;
		assert!(is_dark(theme.background));
		assert!(theme.text.l > 0.8, "light text, got {:?}", theme.text);
		assert!(
			hue_near(theme.accent, yellow),
			"yellow, got {:?}",
			theme.accent
		);
	}

	#[test]
	fn a_vivid_background_is_toned_down() {
		let red = rgb(0.9, 0.05, 0.05);
		let theme = dynamic_colours(&cover(&[(red, 100)]), None).cover;
		assert!(theme.background.s <= THEME_BACKGROUND_SATURATION + 1e-3);
		assert!(hue_near(theme.background, red), "still red");
	}

	#[test]
	fn dynamic_theme_text_and_accent_are_always_readable() {
		// Awkward covers: mid greys, one flat colour, colours close in brightness.
		let covers = [
			cover(&[(rgb(0.5, 0.5, 0.5), 100)]),
			cover(&[(rgb(0.45, 0.45, 0.45), 60), (rgb(0.55, 0.55, 0.55), 40)]),
			cover(&[(rgb(0.2, 0.6, 0.2), 70), (rgb(0.7, 0.2, 0.2), 30)]),
			cover(&[(rgb(0.0, 0.0, 1.0), 80), (rgb(1.0, 0.0, 0.0), 20)]),
			cover(&[(rgb(1.0, 1.0, 0.0), 50), (rgb(1.0, 1.0, 1.0), 50)]),
			cover(&[(rgb(0.0, 0.0, 0.0), 100)]),
			cover(&[(rgb(1.0, 1.0, 1.0), 100)]),
		];
		for (i, pixels) in covers.iter().enumerate() {
			let colours = dynamic_colours(pixels, None);
			for tone in [Tone::Cover, Tone::Dark, Tone::Light] {
				let theme = colours.for_tone(tone);
				let text = contrast(theme.text, theme.background);
				let accent = contrast(theme.accent, theme.background);
				assert!(
					text >= TEXT_CONTRAST,
					"cover {i}, {tone:?}: text contrast {text}"
				);
				assert!(
					accent >= ACCENT_CONTRAST,
					"cover {i}, {tone:?}: accent contrast {accent}"
				);
				for (status, hues) in [
					(theme.success, &SUCCESS_HUES),
					(theme.warning, &WARNING_HUES),
				] {
					let readable = contrast(status, theme.background);
					assert!(
						readable >= ACCENT_CONTRAST,
						"cover {i}, {tone:?}: status contrast {readable}"
					);
					assert!(
						(hues.from..=hues.to).contains(&status.h),
						"cover {i}, {tone:?}: status hue {} out of range",
						status.h
					);
				}
			}
		}
	}

	/// A cover with its own green and orange in it gives the bit-perfect and altered signal
	/// path those hues, so they look like they belong to the artwork.
	#[test]
	fn dynamic_status_colours_take_the_cover_s_own_green_and_orange() {
		let beige = rgb(0.84, 0.69, 0.53);
		let moss = rgb(0.3, 0.55, 0.2);
		let rust = rgb(0.8, 0.4, 0.1);
		let theme = dynamic_colours(&cover(&[(beige, 70), (moss, 15), (rust, 15)]), None).cover;
		assert!(hue_near(theme.success, moss), "got {:?}", theme.success);
		assert!(hue_near(theme.warning, rust), "got {:?}", theme.warning);
	}

	/// On a mid-tone cover (a dusty red, neither light nor dark) no green or orange reaches
	/// normal-text contrast, so they used to be pushed all the way to white. They must stay
	/// recognisably green and orange instead, and still readable.
	#[test]
	fn dynamic_status_colours_stay_coloured_on_a_mid_tone_cover() {
		let dusty_red = rgb(0.66, 0.41, 0.38);
		let salmon = rgb(0.9, 0.45, 0.4);
		let theme = dynamic_colours(&cover(&[(dusty_red, 80), (salmon, 20)]), None).cover;
		for status in [theme.success, theme.warning] {
			assert!(
				(STATUS_DARKEST..=STATUS_LIGHTEST).contains(&status.l),
				"not white or black, got {status:?}"
			);
			let readable = contrast(status, theme.background);
			assert!(readable >= ACCENT_CONTRAST, "contrast {readable}");
		}
		assert!(hue_near(theme.success, DEFAULT_SUCCESS));
		assert!(hue_near(theme.warning, DEFAULT_WARNING));
	}

	/// Colours just outside the ranges (a yellow, a teal) aren't borrowed: the status colours
	/// fall back to the usual green and orange, so they still mean "fine" and "careful".
	#[test]
	fn dynamic_status_colours_ignore_cover_colours_outside_their_range() {
		let navy = rgb(0.05, 0.1, 0.4);
		let yellow = rgb(0.9, 0.85, 0.1);
		let teal = rgb(0.1, 0.6, 0.6);
		let theme = dynamic_colours(&cover(&[(navy, 60), (yellow, 20), (teal, 20)]), None).cover;
		assert!(
			hue_near(theme.success, DEFAULT_SUCCESS),
			"got {:?}",
			theme.success
		);
		assert!(
			hue_near(theme.warning, DEFAULT_WARNING),
			"got {:?}",
			theme.warning
		);
	}

	#[test]
	fn dynamic_dark_is_dark_and_dynamic_light_is_light_whatever_the_cover() {
		let white = rgb(0.96, 0.96, 0.95);
		let black = rgb(0.05, 0.05, 0.05);
		let red = rgb(0.85, 0.1, 0.1);
		for pixels in [
			cover(&[(white, 70), (black, 20), (red, 10)]),
			cover(&[(black, 70), (white, 20), (red, 10)]),
		] {
			let colours = dynamic_colours(&pixels, None);
			assert!(is_dark(colours.dark.background), "{:?}", colours.dark);
			assert!(!is_dark(colours.light.background), "{:?}", colours.light);
			for theme in [colours.dark, colours.light] {
				assert!(
					hue_near(theme.accent, red),
					"the accent is still the cover's red, got {:?}",
					theme.accent
				);
			}
		}
	}

	#[test]
	fn dynamic_dark_and_light_keep_the_covers_hue() {
		let teal = rgb(0.2, 0.55, 0.55);
		let colours = dynamic_colours(&cover(&[(teal, 100)]), None);
		for theme in [colours.dark, colours.light] {
			assert!(
				hue_near(theme.background, teal),
				"teal, got {:?}",
				theme.background
			);
		}
		// On a white cover, Dynamic Dark's text is the cover's own white.
		let white = rgb(0.96, 0.96, 0.95);
		let dark = dynamic_colours(&cover(&[(white, 100)]), None).dark;
		assert!(dark.text.l > 0.9, "white text, got {:?}", dark.text);
	}

	/// A colour picked with the eyedropper is the accent of every Dynamic theme, while the
	/// background still comes from the cover, so the theme keeps more than one colour.
	#[test]
	fn a_picked_colour_is_the_accent_among_the_covers_colours() {
		let navy = rgb(0.05, 0.1, 0.4);
		let yellow = rgb(0.9, 0.85, 0.1);
		let teal = rgb(0.1, 0.6, 0.6);
		let pixels = cover(&[(navy, 60), (yellow, 20), (teal, 20)]);
		let own = dynamic_colours(&pixels, None).dark;
		assert!(hue_near(own.accent, yellow), "own accent: {:?}", own.accent);

		let picked = dynamic_colours(&pixels, Some(teal));
		for tone in [Tone::Cover, Tone::Dark, Tone::Light] {
			let theme = picked.for_tone(tone);
			assert!(
				hue_near(theme.accent, teal),
				"{tone:?} accent: {:?}",
				theme.accent
			);
			assert!(
				hue_near(theme.background, navy),
				"{tone:?} background stays the cover's: {:?}",
				theme.background
			);
			assert!(contrast(theme.text, theme.background) >= TEXT_CONTRAST - 0.01);
			assert!(contrast(theme.accent, theme.background) >= ACCENT_CONTRAST - 0.01);
		}
		assert!(picked.dark.background.l <= DARK_BACKGROUND + 0.001);
		assert!(picked.light.background.l >= LIGHT_BACKGROUND - 0.001);
	}

	/// Picking the cover's main colour would make the window shades of one colour, so the
	/// background moves to the cover's next colour.
	#[test]
	fn picking_the_main_colour_moves_the_background_to_another() {
		let navy = rgb(0.05, 0.1, 0.4);
		let blue = rgb(0.1, 0.2, 0.7);
		let yellow = rgb(0.9, 0.85, 0.1);
		let teal = rgb(0.1, 0.6, 0.6);
		let pixels = cover(&[(navy, 60), (yellow, 30), (teal, 10)]);
		let theme = dynamic_colours(&pixels, Some(blue)).dark;
		assert!(hue_near(theme.accent, blue), "accent: {:?}", theme.accent);
		assert!(
			hue_near(theme.background, yellow),
			"background: {:?}",
			theme.background
		);

		let bgra = bgra_of(&pixels);
		let grid = colour_grid(&bgra, 10, 10, Some(blue)).expect("a grid");
		assert!(hue_near(grid.scope_background, yellow));
		assert!(hue_near(grid.scope_wave, blue));
		assert!(hue_near(grid.lamp_background, yellow));
		assert!(hue_near(grid.lamp_wax, blue));
	}

	/// A speck of another colour is never made the background, even when the picked colour is
	/// the cover's main one.
	#[test]
	fn a_speck_never_becomes_the_background() {
		let navy = rgb(0.05, 0.1, 0.4);
		let blue = rgb(0.1, 0.2, 0.7);
		let red = rgb(0.85, 0.1, 0.1);
		let pixels = cover(&[(navy, 95), (red, 5)]);
		let theme = dynamic_colours(&pixels, Some(blue)).dark;
		assert!(
			hue_near(theme.background, navy),
			"background: {:?}",
			theme.background
		);
	}

	/// `colours` as the bytes of an image (blue, green, red, alpha for each pixel).
	fn bgra_of(colours: &[Hsla]) -> Vec<u8> {
		colours
			.iter()
			.flat_map(|&colour| {
				let c = gpui::Rgba::from(colour);
				let byte = |v: f32| (v * 255.0).round() as u8;
				[byte(c.b), byte(c.g), byte(c.r), 255]
			})
			.collect()
	}

	/// The visualizers follow a picked colour too: the scope's waveform and the lamp's wax, on
	/// the cover's own backgrounds.
	#[test]
	fn a_picked_colour_is_the_scope_wave_and_the_lamp_wax() {
		let navy = rgb(0.05, 0.1, 0.4);
		let green = rgb(0.1, 0.7, 0.2);
		let red = rgb(0.85, 0.1, 0.1);
		let pixels = cover(&[(navy, 60), (green, 30), (red, 10)]);
		let (wave, background) = scope_colours(&pixels);
		let (lamp_background, _, _) = lamp_colours(&pixels, wave, None);

		let (picked_background, wax, rim) = lamp_colours(&pixels, wave, Some(red));
		assert_eq!(
			picked_background, lamp_background,
			"the lamp keeps its background"
		);
		assert!(hue_near(wax, red), "red wax, got {wax:?}");
		let rim = rim.expect("a rim colour");
		assert!(
			hue_near(rim, green),
			"the rim is the cover's other colour, got {rim:?}"
		);

		let bgra = bgra_of(&pixels);
		let grid = colour_grid(&bgra, 10, 10, Some(red)).expect("a grid");
		assert!(hue_near(grid.scope_wave, red), "got {:?}", grid.scope_wave);
		assert!(hue_near(grid.lamp_wax, red), "got {:?}", grid.lamp_wax);
		assert!(hue_near(grid.scope_background, background));
		assert!(hue_near(grid.theme.cover.accent, red));
	}

	#[test]
	fn the_fingerprint_never_changes() {
		// Saved settings depend on these exact values, so they must stay the same forever.
		assert_eq!(fingerprint(b""), 0xcbf2_9ce4_8422_2325);
		assert_eq!(fingerprint(b"a"), 0xaf63_dc4c_8601_ec8c);
		assert_eq!(fingerprint(b"foobar"), 0x8594_4171_f739_67e8);
	}

	#[test]
	fn pixel_rgb_reads_one_pixel() {
		let buffer = ImageBuffer::from_fn(3, 2, |x, y| {
			if (x, y) == (2, 1) {
				Rgba([0x11, 0x22, 0x33, 255])
			} else {
				Rgba([0, 0, 0, 255])
			}
		});
		// GPUI stores the bytes as blue, green, red, so the first byte is read as blue.
		let image = RenderImage::new(vec![Frame::new(buffer)]);
		assert_eq!(pixel_rgb(&image, 2, 1), Some(0x33_22_11));
		assert_eq!(pixel_rgb(&image, 0, 0), Some(0));
		assert_eq!(pixel_rgb(&image, 3, 0), None, "past the right edge");
		assert_eq!(pixel_rgb(&image, 0, 2), None, "past the bottom");
	}
}
