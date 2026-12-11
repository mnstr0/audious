//! The Spectrum visualizer: a classic spectrum analyser. The newest audio is split into
//! frequency bands, bass on the left and treble on the right, and each band is drawn as a bar on
//! a black background. Bars are coloured green at the bottom, yellow in the middle and red at the
//! top of the band, so only loud bands reach red. Above each bar floats a small *cap* that marks
//! its recent peak: it hangs in the air for a moment, then falls back down.
//!
//! Theme Spectrum is the same analyser in two plain colours from the theme instead, one for the
//! bars and caps and one for the background. Dynamic Spectrum takes the Dynamic Lava Lamp's
//! cover colours and its hot-zone ramp: bars glow hottest at the bottom of the band and cool
//! towards the top (see [`SpectrumColours`]).
//!
//! The smooth movement and three finishing touches are borrowed, as ideas only, from CAVA by
//! Karl Stavestrand (<https://github.com/karlstav/cava>, MIT licence). None of its code is used;
//! everything here is written from scratch. The ideas:
//! - **Smoothing and gravity**: bars glide towards each reading and fall like a dropped ball
//!   (see [`SMOOTHING`] and [`BAR_GRAVITY`]).
//! - **Autosens**: the picture turns itself up for quiet music and down for loud music, so the
//!   tallest bars come close to the top whatever the track (see [`adjust_boost`]).
//! - **Bars fill the width**: a wider band gets more bars rather than fatter ones (see
//!   [`bar_count`]).
//! - **Monstercat smoothing**: each bar lifts its neighbours a little, so peaks become smooth
//!   hills rather than lone spikes (see [`smooth_neighbours`]).
//!
//! To find out how loud each frequency is, the samples go through a Fourier transform (FFT), a
//! piece of maths that turns "how the air pressure wiggles over time" into "how much of each
//! pitch there is". The FFT here is a small textbook version written for this file, so no extra
//! crate is needed.

use std::f32::consts::TAU;
use std::time::Duration;

use crate::lava_lamp::hot_zone_colour;

use gpui::{
	Bounds, Hsla, Pixels, Rgba, Window, black, fill, linear_color_stop, linear_gradient, point, px,
	size,
};

/// The fewest and most bars (frequency bands) drawn, however narrow or wide the band is.
const MIN_BARS: usize = 16;
const MAX_BARS: usize = 96;
/// Roughly how wide each bar's slot (the bar plus its gap) is, in pixels.
const BAR_SLOT: f32 = 18.0;
/// The lowest and highest frequencies shown, in hertz. The bands between them are spaced
/// evenly by pitch (each one the same number of semitones wide), the way the ear hears them.
const LOW_HZ: f32 = 50.0;
const HIGH_HZ: f32 = 16_000.0;
/// The quietest band level shown, in decibels below a full-scale sine wave (before autosens
/// turns it up or down). Anything quieter is an empty bar; a full-scale sine is a full bar.
const FLOOR_DB: f32 = -60.0;
/// What [`measure`] reports for a band with no sound at all.
const SILENCE_DB: f32 = -120.0;

/// Autosens: when the loudest band comes within this many decibels of the top, the picture is
/// turned down; otherwise it is turned up. A little below the very top, so the tallest bars
/// mostly stop just short of it.
const AUTOSENS_TOP_DB: f32 = -2.0;
/// Autosens: how fast the picture is turned down when a bar reaches the top, and how fast it is
/// turned up otherwise, in decibels per second. Down is quick so loud music doesn't sit pinned
/// at the top; up is slow so a quiet bar or two doesn't make the picture pump.
const AUTOSENS_DOWN: f32 = 24.0;
const AUTOSENS_UP: f32 = 3.0;
/// Autosens only turns the picture up while the loudest band is louder than this, so the
/// silence between tracks (or a fade-out) doesn't turn it all the way up.
const AUTOSENS_SOUND_DB: f32 = -45.0;
/// The most autosens turns the picture down and up, in decibels.
const MIN_BOOST: f32 = -12.0;
const MAX_BOOST: f32 = 30.0;

/// Monstercat smoothing: how much lower (in band heights) each bar lets its neighbour be than
/// itself. A tall bar lifts the bars beside it to just below itself, the next ones a step lower,
/// and so on. Bigger steps give narrower hills.
const MONSTERCAT_STEP: f32 = 0.08;

/// How quickly a bar follows its band, in seconds: each frame it moves part of the way towards
/// the newest reading (about 63% of the way per this much time) rather than jumping to it. The
/// readings wobble from frame to frame, and this irons the wobble out (CAVA does the same with
/// what it calls an integral filter). Longer is smoother but slower to catch a beat.
const SMOOTHING: f32 = 0.040;
/// Once a bar is following its band to within this much, it lands exactly on it, so it can
/// come fully to rest (smoothing alone only ever gets closer).
const SMOOTHING_SNAP: f32 = 0.001;
/// How fast a falling bar speeds up, in band heights per second per second. A bar starts to fall
/// slowly and speeds up, like a dropped ball, so small dips barely move it before the next
/// reading lifts it again. A full bar falls to nothing in about 0.45 seconds.
const BAR_GRAVITY: f32 = 5.0;
/// How long a cap floats at its peak before it starts to fall.
const CAP_HOLD: Duration = Duration::from_millis(500);
/// How fast a falling cap speeds up, in band heights per second per second (like gravity).
const CAP_GRAVITY: f32 = 4.0;

/// The bar colours from bottom to top: green, then yellow halfway up, then red at the top.
const GREEN: Rgba = Rgba {
	r: 0.13,
	g: 0.85,
	b: 0.20,
	a: 1.0,
};
const YELLOW: Rgba = Rgba {
	r: 1.0,
	g: 0.86,
	b: 0.0,
	a: 1.0,
};
const RED: Rgba = Rgba {
	r: 1.0,
	g: 0.13,
	b: 0.13,
	a: 1.0,
};

/// Which colours a spectrum is painted in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpectrumColours {
	/// Black background, bars running green to yellow to red up the band.
	Classic,
	/// Two plain colours (from the theme): `bar` for every bar and cap, at any height, and
	/// `background` behind.
	TwoColour { bar: Hsla, background: Hsla },
	/// The Dynamic Lava Lamp's hot-zone ramp (from the cover) on `background`: the bottom of
	/// the band is the hot core, halfway up is `warm`, and the top is `cool`. `dark` says the
	/// background is dark, so the core glows lighter rather than darker.
	HotZones {
		cool: Hsla,
		warm: Hsla,
		dark: bool,
		background: Hsla,
	},
}

impl SpectrumColours {
	/// The colour painted behind the bars.
	fn background(self) -> Rgba {
		match self {
			SpectrumColours::Classic => black().into(),
			SpectrumColours::TwoColour { background, .. }
			| SpectrumColours::HotZones { background, .. } => background.into(),
		}
	}

	/// The colour of a bar or cap at `height` up the band (0 bottom, 1 top).
	fn at(self, height: f32) -> Rgba {
		match self {
			SpectrumColours::Classic => colour_at(height),
			SpectrumColours::TwoColour { bar, .. } => bar.into(),
			SpectrumColours::HotZones {
				cool, warm, dark, ..
			} => hot_zone_colour(cool, warm, dark, 1.0 - height).into(),
		}
	}
}

/// The gap between neighbouring bars, in pixels. Fixed, so it stays the same however wide the
/// band is.
const GAP: f32 = 1.0;
/// A cap's thickness in pixels. Fixed, so caps look the same however tall the band is.
const CAP_THICKNESS: f32 = 2.0;
/// The gap between the top of a bar and the bottom of its cap, in pixels, when the cap rests
/// on the bar.
const CAP_GAP: f32 = 1.5;
/// Room kept free at the top of the band for the caps, in pixels, so a full bar's cap still
/// fits. Separate from the cap's thickness, so making caps thinner or thicker doesn't change
/// how tall the bars are drawn.
const CAP_ROOM: f32 = 6.0;
/// Caps lower than this (a fraction of the band height) aren't drawn, so silence is all black.
const MIN_CAP: f32 = 0.005;

/// One bar and its cap. Heights go from 0 (empty) to 1 (the top of the band).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Bar {
	/// How tall the bar is.
	level: f32,
	/// The band's level, smoothed (see [`SMOOTHING`]). The bar rises with this; when this drops,
	/// the bar falls by gravity instead, but never below this.
	smoothed: f32,
	/// Where the bar started falling from, and how long it has been falling (0 while rising or
	/// steady).
	fall_from: f32,
	fall_time: f32,
	/// How high the cap floats.
	cap: f32,
	/// How much longer the cap floats before it starts falling.
	hold: Duration,
	/// How fast the cap is falling, in band heights per second.
	cap_speed: f32,
}

impl Bar {
	/// Move the bar on by `elapsed` towards `target`, the band's newest level.
	fn update(&mut self, target: f32, elapsed: Duration) {
		let dt = elapsed.as_secs_f32();
		self.smoothed = smooth_towards(self.smoothed, target, dt);
		if self.smoothed >= self.level {
			self.level = self.smoothed;
			self.fall_from = self.level;
			self.fall_time = 0.0;
		} else {
			self.fall_time += dt;
			let fallen = self.fall_from - BAR_GRAVITY * self.fall_time * self.fall_time;
			self.level = fallen.max(self.smoothed).max(0.0);
		}
		let touching = self.level >= self.cap && self.fall_time == 0.0;
		if touching {
			// The bar is pushing the cap up, or holding it there: once the bar drops away,
			// the cap floats where it is for a while.
			self.cap = self.level;
			self.hold = CAP_HOLD;
			self.cap_speed = 0.0;
		} else if !self.hold.is_zero() {
			self.hold = self.hold.saturating_sub(elapsed);
		} else {
			self.cap_speed += CAP_GRAVITY * dt;
			self.cap -= self.cap_speed * dt;
			if self.cap <= self.level {
				// Landed on the bar: it rests there until the bar pushes it up again.
				self.cap = self.level;
				self.cap_speed = 0.0;
			}
		}
	}
}

/// `current` moved part of the way towards `target` over `dt` seconds (see [`SMOOTHING`]).
/// Counting in seconds rather than frames makes bars move the same at 60 and 144 frames per
/// second.
fn smooth_towards(current: f32, target: f32, dt: f32) -> f32 {
	let next = current + (target - current) * (1.0 - (-dt / SMOOTHING).exp());
	if (target - next).abs() < SMOOTHING_SNAP {
		target
	} else {
		next
	}
}

/// The bars of the Spectrum visualizer and their caps. Small and `Copy` (copied byte for byte
/// when assigned), so the painter can be handed its own copy each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spectrum {
	/// Room for the most bars there can be; only the first `count` are used.
	bars: [Bar; MAX_BARS],
	/// How many bars are shown.
	count: usize,
	/// Autosens: how far the picture is turned up (or, below 0, down), in decibels.
	boost: f32,
}

impl Default for Spectrum {
	fn default() -> Self {
		Self {
			bars: [Bar::default(); MAX_BARS],
			count: MIN_BARS,
			boost: 0.0,
		}
	}
}

impl Spectrum {
	/// How many bars are shown (see [`Spectrum::set_bar_count`]).
	pub fn bar_count(&self) -> usize {
		self.count
	}

	/// Show `count` bars (kept between the fewest and most allowed). Changing the number starts
	/// every bar from empty, since each bar now stands for different frequencies.
	pub fn set_bar_count(&mut self, count: usize) {
		let count = count.clamp(MIN_BARS, MAX_BARS);
		if count != self.count {
			self.count = count;
			self.bars = [Bar::default(); MAX_BARS];
		}
	}

	/// Move every bar on by `elapsed` towards its band's newest loudness in `band_db` (from
	/// [`measure`], one value per bar, in decibels). Bars without a value sink to nothing, so
	/// pass an empty slice once the music stops.
	pub fn update(&mut self, band_db: &[f32], elapsed: Duration) {
		self.boost = adjust_boost(self.boost, band_db, elapsed);
		let mut levels: Vec<f32> = (0..self.count)
			.map(|i| {
				band_db
					.get(i)
					.map_or(0.0, |db| level_from_db(db + self.boost))
			})
			.collect();
		smooth_neighbours(&mut levels);
		for (bar, level) in self.bars.iter_mut().zip(levels) {
			bar.update(level, elapsed);
		}
	}

	/// Whether every bar and cap has sunk to the bottom, so there is nothing left to animate.
	pub fn is_resting(&self) -> bool {
		self.bars[..self.count]
			.iter()
			.all(|bar| bar.level <= 0.0 && bar.cap <= 0.0)
	}
}

/// How many bars fit in a band `width` pixels wide: one per [`BAR_SLOT`] pixels, but at least
/// [`MIN_BARS`] and at most [`MAX_BARS`].
pub fn bar_count(width: f32) -> usize {
	((width / BAR_SLOT).round() as usize).clamp(MIN_BARS, MAX_BARS)
}

/// Autosens: the new boost (in decibels), `elapsed` after `boost`, given the newest loudness of
/// each band. Turned down quickly while the loudest band reaches the top of the picture, turned
/// up slowly while there is music but nothing reaches the top, and left alone in silence.
fn adjust_boost(boost: f32, band_db: &[f32], elapsed: Duration) -> f32 {
	let Some(loudest) = band_db.iter().copied().reduce(f32::max) else {
		return boost; // stopped: nothing to go by
	};
	let dt = elapsed.as_secs_f32();
	let boost = if loudest + boost >= AUTOSENS_TOP_DB {
		boost - AUTOSENS_DOWN * dt
	} else if loudest > AUTOSENS_SOUND_DB {
		boost + AUTOSENS_UP * dt
	} else {
		boost
	};
	boost.clamp(MIN_BOOST, MAX_BOOST)
}

/// Monstercat smoothing: raise each bar to at least [`MONSTERCAT_STEP`] below its neighbours,
/// so a tall bar is flanked by slopes instead of standing alone. Bars are only ever raised.
///
/// One pass from left to right carries each bar's slope rightwards, and one pass back carries
/// it leftwards. Together they give every bar the highest slope reaching it from either side.
fn smooth_neighbours(levels: &mut [f32]) {
	for i in 1..levels.len() {
		levels[i] = levels[i].max(levels[i - 1] - MONSTERCAT_STEP);
	}
	for i in (0..levels.len().saturating_sub(1)).rev() {
		levels[i] = levels[i].max(levels[i + 1] - MONSTERCAT_STEP);
	}
}

/// How many samples to analyse at `sample_rate`: a power of two (the FFT below needs one)
/// covering about 40 ms of sound. Longer would tell low notes apart better but make the bars
/// lag behind the beat.
pub fn window_len(sample_rate: u32) -> usize {
	((sample_rate / 24) as usize)
		.next_power_of_two()
		.clamp(1024, 8192)
}

/// How loud each of `bars` frequency bands is in `samples` (mono audio at `sample_rate`), in
/// decibels: 0 is as loud as a full-scale sine wave. `samples` should be [`window_len`] long;
/// if its length isn't a power of two, every band is reported silent.
pub fn measure(samples: &[f32], sample_rate: u32, bars: usize) -> Vec<f32> {
	let n = samples.len();
	if n < 2 || !n.is_power_of_two() || sample_rate == 0 {
		return vec![SILENCE_DB; bars];
	}
	let power = power_spectrum(samples);
	let bin_hz = sample_rate as f32 / n as f32;
	(0..bars)
		.map(|i| {
			let (low, high) = band_edges(i, bars);
			power_to_db(band_power(&power, bin_hz, low, high))
		})
		.collect()
}

/// The lowest and highest frequency of band `i` out of `bars`, in hertz.
fn band_edges(i: usize, bars: usize) -> (f32, f32) {
	let ratio = HIGH_HZ / LOW_HZ;
	let edge = |i: usize| LOW_HZ * ratio.powf(i as f32 / bars as f32);
	(edge(i), edge(i + 1))
}

/// How much power falls between `low` and `high` hertz, given the power of each FFT bin
/// (`bin_hz` apart). Adding up a band's power, rather than taking its loudest bin, makes music
/// look fairly level across the bands: it has less power per hertz in the treble, but the
/// treble bands are wider.
///
/// Each bin stands for the `bin_hz` around its frequency, and a band gets the part of each bin
/// it overlaps. A bass band can be narrower than one bin; it then gets its width's worth of the
/// power between the two nearest bins, blended by how close it is to each. Without the
/// blending, neighbouring narrow bands would copy the same bin and the bass would look like a
/// staircase.
fn band_power(power: &[f32], bin_hz: f32, low: f32, high: f32) -> f32 {
	// Measured in bins rather than hertz from here on.
	let low = low / bin_hz;
	let high = high / bin_hz;
	if high - low < 1.0 {
		return blended_bin(power, (low + high) / 2.0) * (high - low);
	}
	let first = (low + 0.5).floor() as usize;
	let last = ((high + 0.5).floor() as usize).min(power.len().saturating_sub(1));
	(first..=last)
		.map(|k| {
			let overlap = high.min(k as f32 + 0.5) - low.max(k as f32 - 0.5);
			power[k] * overlap.max(0.0)
		})
		.sum()
}

/// The power at `position` bins (which may fall between two), blended from the two nearest bins.
fn blended_bin(power: &[f32], position: f32) -> f32 {
	let below = position.floor() as usize;
	let along = position - below as f32;
	match (power.get(below), power.get(below + 1)) {
		(Some(a), Some(b)) => a + (b - a) * along,
		(Some(a), None) => *a,
		_ => 0.0,
	}
}

/// A power (1 is a full-scale sine wave) in decibels.
fn power_to_db(power: f32) -> f32 {
	(10.0 * power.log10()).max(SILENCE_DB)
}

/// A band's loudness in decibels as a bar height from 0 to 1 (see [`FLOOR_DB`]).
fn level_from_db(db: f32) -> f32 {
	((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

/// The power of each frequency bin in `samples` (bin `k` is `k × sample rate ÷ length` hertz),
/// scaled so a full-scale sine wave at a bin's frequency gives that bin a power of 1. Only the
/// first half of the bins is returned; the second half mirrors it.
///
/// The samples are first faded in and out at the ends (a *Hann window*). Without that, the
/// sudden cut at each end of the snippet would smear every note across all the bands.
fn power_spectrum(samples: &[f32]) -> Vec<f32> {
	let n = samples.len();
	let mut re: Vec<f32> = samples
		.iter()
		.enumerate()
		.map(|(i, sample)| sample * (0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()))
		.collect();
	let mut im = vec![0.0; n];
	fft(&mut re, &mut im);
	// A full-scale sine wave, faded by the Hann window, peaks at a quarter of `n`.
	let full_scale = (n as f32 / 4.0).powi(2);
	re.iter()
		.zip(&im)
		.take(n / 2)
		.map(|(re, im)| (re * re + im * im) / full_scale)
		.collect()
}

/// A fast Fourier transform, done in place. `re` and `im` hold the real and imaginary parts of
/// the numbers; their length must be the same power of two. This is the classic "radix-2"
/// version: reorder the numbers, then combine them in pairs, fours, eights and so on.
fn fft(re: &mut [f32], im: &mut [f32]) {
	let n = re.len();
	// Put each number at the position whose binary digits are its own, reversed.
	let mut j = 0;
	for i in 1..n {
		let mut bit = n >> 1;
		while j & bit != 0 {
			j ^= bit;
			bit >>= 1;
		}
		j |= bit;
		if i < j {
			re.swap(i, j);
			im.swap(i, j);
		}
	}
	let mut len = 2;
	while len <= n {
		let half = len / 2;
		for k in 0..half {
			let (sin, cos) = (-TAU * k as f32 / len as f32).sin_cos();
			for start in (0..n).step_by(len) {
				let a = start + k;
				let b = a + half;
				let turned_re = re[b] * cos - im[b] * sin;
				let turned_im = re[b] * sin + im[b] * cos;
				re[b] = re[a] - turned_re;
				im[b] = im[a] - turned_im;
				re[a] += turned_re;
				im[a] += turned_im;
			}
		}
		len *= 2;
	}
}

/// The colour at `height` up the band (0 bottom, 1 top): green, through yellow halfway, to red.
fn colour_at(height: f32) -> Rgba {
	let height = height.clamp(0.0, 1.0);
	if height <= 0.5 {
		mix(GREEN, YELLOW, height * 2.0)
	} else {
		mix(YELLOW, RED, (height - 0.5) * 2.0)
	}
}

/// `amount` of the way from `from` to `to` (0 is `from`, 1 is `to`).
fn mix(from: Rgba, to: Rgba, amount: f32) -> Rgba {
	let blend = |a: f32, b: f32| a + (b - a) * amount;
	Rgba {
		r: blend(from.r, to.r),
		g: blend(from.g, to.g),
		b: blend(from.b, to.b),
		a: blend(from.a, to.a),
	}
}

/// Paint `spectrum` into `bounds` in `colours`: the background, the bars and their caps.
pub fn paint_spectrum(
	bounds: Bounds<Pixels>,
	spectrum: Spectrum,
	colours: SpectrumColours,
	window: &mut Window,
) {
	window.paint_quad(fill(bounds, colours.background()));
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	if width <= 0.0 || height <= 0.0 {
		return;
	}
	let usable = usable_height(height);
	let bottom = f32::from(bounds.origin.y) + height;
	let scale = window.scale_factor();
	let count = spectrum.count;
	for (i, bar) in spectrum.bars[..count].iter().enumerate() {
		let (left, right) = bar_edges(i, count, width, scale);
		let bar_width = right - left;
		if bar_width <= 0.0 {
			continue;
		}
		let left = f32::from(bounds.origin.x) + left;
		paint_bar(window, colours, left, bar_width, bottom, usable, bar.level);
		if bar.cap > MIN_CAP {
			let top = cap_top(bottom, usable, bar.cap);
			let cap = Bounds::new(
				point(px(left), px(top)),
				size(px(bar_width), px(CAP_THICKNESS)),
			);
			window.paint_quad(fill(cap, colours.at(bar.cap)));
		}
	}
}

/// The left and right edge of bar `i` of `count` (pixels from the band's left), with a gap
/// after it. Edges are rounded to whole screen pixels (`scale` screen pixels per GPUI pixel), so
/// every bar has crisp sides.
fn bar_edges(i: usize, count: usize, width: f32, scale: f32) -> (f32, f32) {
	let slot = width / count as f32;
	// Worked out in whole screen pixels, then turned back into GPUI pixels.
	let screen = |x: f32| (x * scale).round();
	let left = screen(i as f32 * slot) / scale;
	// The gap is whole screen pixels too (at least one), so it is even everywhere.
	let gap = screen(GAP).max(1.0);
	let right = (screen((i as f32 + 1.0) * slot) - gap) / scale;
	(left, right)
}

/// How many pixels of a band `height` pixels tall a full bar reaches, leaving [`CAP_ROOM`] free
/// above it for its cap.
fn usable_height(height: f32) -> f32 {
	(height - CAP_ROOM).max(0.0)
}

/// Where the top edge of a cap at `cap` (0 to 1 of `usable` pixels) goes, for bars standing on
/// `bottom`: its bottom edge sits [`CAP_GAP`] above the top of a bar that high.
fn cap_top(bottom: f32, usable: f32, cap: f32) -> f32 {
	bottom - cap * usable - CAP_GAP - CAP_THICKNESS
}

/// Paint one bar `level` high (0 to 1 of `usable` pixels), standing on `bottom`. The GPU draws
/// a gradient between just two colours, so a bar reaching above halfway is two quads: green to
/// yellow, then yellow to red (or for hot zones, core to warm, then warm to cool). Each quad's top colour is the colour at its height, so
/// the colours stay fixed to the band rather than stretching with the bar. (In theme colours
/// both ends of each gradient are the same colour, so the bar is one flat colour.)
fn paint_bar(
	window: &mut Window,
	colours: SpectrumColours,
	left: f32,
	width: f32,
	bottom: f32,
	usable: f32,
	level: f32,
) {
	if level <= 0.0 {
		return;
	}
	let segments = [(0.0, level.min(0.5)), (0.5, level)];
	for (from, to) in segments {
		if to <= from {
			continue;
		}
		let top = bottom - to * usable;
		let tall = (to - from) * usable;
		let quad = Bounds::new(point(px(left), px(top)), size(px(width), px(tall)));
		// An angle of 0 runs the gradient upwards: the first colour at the bottom.
		let gradient = linear_gradient(
			0.0,
			linear_color_stop(colours.at(from), 0.0),
			linear_color_stop(colours.at(to), 1.0),
		);
		window.paint_quad(fill(quad, gradient));
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The bar count most tests use.
	const BARS: usize = 32;

	/// `len` samples of a sine wave at `hz` and `amplitude`, at `rate` samples per second.
	fn sine(hz: f32, amplitude: f32, rate: u32, len: usize) -> Vec<f32> {
		(0..len)
			.map(|i| amplitude * (TAU * hz * i as f32 / rate as f32).sin())
			.collect()
	}

	/// The bar heights for `samples` with [`BARS`] bars and autosens left at 0 dB.
	fn levels(samples: &[f32], rate: u32) -> Vec<f32> {
		measure(samples, rate, BARS)
			.into_iter()
			.map(level_from_db)
			.collect()
	}

	fn band_of(hz: f32) -> usize {
		(0..BARS)
			.find(|&i| {
				let (low, high) = band_edges(i, BARS);
				low <= hz && hz < high
			})
			.expect("frequency inside the shown range")
	}

	#[test]
	fn window_is_a_power_of_two_of_about_40_ms() {
		assert_eq!(window_len(44_100), 2048);
		assert_eq!(window_len(48_000), 2048);
		assert_eq!(window_len(96_000), 4096);
		assert_eq!(window_len(192_000), 8192);
		assert!(window_len(8_000).is_power_of_two());
	}

	#[test]
	fn silence_shows_empty_bars() {
		assert_eq!(levels(&[0.0; 2048], 44_100), vec![0.0; BARS]);
	}

	#[test]
	fn a_sine_lights_up_its_own_band_most() {
		let levels = levels(&sine(1000.0, 0.5, 44_100, 2048), 44_100);
		let loudest = (0..BARS)
			.max_by(|&a, &b| levels[a].total_cmp(&levels[b]))
			.expect("there are bars");
		assert_eq!(loudest, band_of(1000.0));
		// Bands far away stay (nearly) empty.
		assert!(levels[band_of(100.0)] < 0.1);
		assert!(levels[band_of(10_000.0)] < 0.1);
	}

	#[test]
	fn a_full_scale_sine_fills_its_bar() {
		let levels = levels(&sine(1000.0, 1.0, 48_000, 2048), 48_000);
		assert!(levels[band_of(1000.0)] > 0.95);
	}

	#[test]
	fn a_quieter_sine_gives_a_shorter_bar() {
		let loud = levels(&sine(440.0, 0.5, 44_100, 2048), 44_100)[band_of(440.0)];
		let quiet = levels(&sine(440.0, 0.05, 44_100, 2048), 44_100)[band_of(440.0)];
		assert!(quiet < loud);
		// Ten times quieter is 20 dB, a third of the 60 dB range.
		assert!((loud - quiet - 1.0 / 3.0).abs() < 0.02);
	}

	#[test]
	fn a_bad_length_gives_empty_bars_rather_than_a_crash() {
		assert_eq!(levels(&[0.5; 1000], 44_100), vec![0.0; BARS]);
		assert_eq!(levels(&[], 44_100), vec![0.0; BARS]);
	}

	#[test]
	fn measure_gives_one_value_per_bar() {
		assert_eq!(measure(&[0.0; 2048], 48_000, 16).len(), 16);
		assert_eq!(measure(&[0.0; 2048], 48_000, 96).len(), 96);
	}

	#[test]
	fn an_even_spectrum_rises_smoothly_across_the_bands_without_spikes() {
		// The same power in every bin: each band should get exactly its width's worth, so
		// band power rises steadily with band width, even for bass bands narrower than a bin.
		let bin_hz = 48_000.0 / 2048.0;
		let power = vec![0.001; 1024];
		let bars = MAX_BARS;
		let mut previous = 0.0;
		for i in 0..bars {
			let (low, high) = band_edges(i, bars);
			let band = band_power(&power, bin_hz, low, high);
			let expected = 0.001 * (high - low) / bin_hz;
			assert!((band - expected).abs() < expected * 1e-3, "band {i}");
			assert!(band > previous, "band {i} is not above the one before it");
			previous = band;
		}
	}

	#[test]
	fn narrow_bands_blend_the_two_nearest_bins() {
		let power = [0.0, 1.0, 3.0, 0.0];
		// A band a tenth of a bin wide, a quarter of the way from bin 1 to bin 2.
		let band = band_power(&power, 1.0, 1.2, 1.3);
		assert!((band - 1.5 * 0.1).abs() < 1e-5);
	}

	#[test]
	fn the_bar_count_follows_the_width() {
		assert_eq!(bar_count(0.0), MIN_BARS);
		assert_eq!(bar_count(100.0), MIN_BARS);
		assert_eq!(bar_count(640.0), 36);
		assert_eq!(bar_count(10_000.0), MAX_BARS);
	}

	#[test]
	fn changing_the_bar_count_starts_the_bars_from_empty() {
		let mut spectrum = Spectrum::default();
		spectrum.set_bar_count(BARS);
		spectrum.update(&[0.0; BARS], Duration::from_millis(16));
		assert!(!spectrum.is_resting());
		spectrum.set_bar_count(BARS); // the same number: nothing changes
		assert!(!spectrum.is_resting());
		spectrum.set_bar_count(40);
		assert_eq!(spectrum.bar_count(), 40);
		assert!(spectrum.is_resting());
		spectrum.set_bar_count(1000);
		assert_eq!(spectrum.bar_count(), MAX_BARS);
	}

	#[test]
	fn autosens_turns_loud_music_down() {
		let boost = adjust_boost(0.0, &[0.0, -20.0], Duration::from_millis(100));
		assert!((boost - -AUTOSENS_DOWN * 0.1).abs() < 1e-4);
	}

	#[test]
	fn autosens_turns_quiet_music_up() {
		let boost = adjust_boost(0.0, &[-30.0, -40.0], Duration::from_millis(100));
		assert!((boost - AUTOSENS_UP * 0.1).abs() < 1e-4);
	}

	#[test]
	fn autosens_leaves_silence_and_stopping_alone() {
		let elapsed = Duration::from_secs(10);
		assert_eq!(adjust_boost(5.0, &[SILENCE_DB; 8], elapsed), 5.0);
		assert_eq!(adjust_boost(5.0, &[], elapsed), 5.0);
	}

	#[test]
	fn autosens_stays_within_its_limits() {
		let long = Duration::from_secs(1000);
		assert_eq!(adjust_boost(0.0, &[0.0], long), MIN_BOOST);
		assert_eq!(adjust_boost(0.0, &[-40.0], long), MAX_BOOST);
	}

	#[test]
	fn a_quiet_track_grows_until_its_loudest_bar_nears_the_top() {
		let mut spectrum = Spectrum::default();
		spectrum.set_bar_count(BARS);
		// A steady quiet tone in one band, 30 dB below the top.
		let mut band_db = vec![SILENCE_DB; BARS];
		band_db[10] = -30.0;
		for _ in 0..1000 {
			spectrum.update(&band_db, Duration::from_millis(16));
		}
		let top = level_from_db(AUTOSENS_TOP_DB);
		assert!(spectrum.bars[10].level > top - 0.02);
		assert!(spectrum.bars[10].level <= top + 0.02);
	}

	#[test]
	fn monstercat_turns_a_spike_into_a_hill() {
		let mut levels = vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
		smooth_neighbours(&mut levels);
		let step = MONSTERCAT_STEP;
		let expected = [1.0 - 3.0 * step, 1.0 - 2.0 * step, 1.0 - step, 1.0];
		for (i, want) in expected.iter().enumerate() {
			assert!((levels[i] - want).abs() < 1e-6, "left of the peak, bar {i}");
			assert!(
				(levels[6 - i] - want).abs() < 1e-6,
				"right of the peak, bar {}",
				6 - i
			);
		}
	}

	#[test]
	fn monstercat_never_lowers_a_bar() {
		let original = vec![0.2, 0.9, 0.1, 0.5, 0.45, 0.0, 0.7];
		let mut levels = original.clone();
		smooth_neighbours(&mut levels);
		for (smoothed, before) in levels.iter().zip(&original) {
			assert!(smoothed >= before);
		}
		assert_eq!(levels[1], 0.9);
	}

	#[test]
	fn monstercat_handles_empty_and_single_bars() {
		let mut none: Vec<f32> = Vec::new();
		smooth_neighbours(&mut none);
		let mut one = vec![0.4];
		smooth_neighbours(&mut one);
		assert_eq!(one, vec![0.4]);
	}

	/// A bar that has been following a steady `level` for a second, at 60 frames per second.
	fn settled(level: f32) -> Bar {
		let mut bar = Bar::default();
		for _ in 0..60 {
			bar.update(level, Duration::from_millis(16));
		}
		bar
	}

	#[test]
	fn bars_glide_up_rather_than_jumping() {
		let mut bar = Bar::default();
		bar.update(0.8, Duration::from_millis(16));
		// Part of the way after one frame...
		assert!(bar.level > 0.1 && bar.level < 0.6, "level {}", bar.level);
		// ...and all the way soon after.
		assert_eq!(settled(0.8).level, 0.8);
	}

	#[test]
	fn a_wobbling_band_gives_a_steadier_bar() {
		// A band jumping between 0.4 and 0.8 every frame: the bar moves far less than that.
		let mut bar = settled(0.6);
		let mut lowest = f32::MAX;
		let mut highest = f32::MIN;
		for frame in 0..60 {
			let target = if frame % 2 == 0 { 0.8 } else { 0.4 };
			bar.update(target, Duration::from_millis(16));
			lowest = lowest.min(bar.level);
			highest = highest.max(bar.level);
		}
		assert!(highest - lowest < 0.2, "moved {}", highest - lowest);
	}

	#[test]
	fn bars_fall_slowly_at_first_then_faster() {
		let mut bar = settled(0.8);
		bar.update(0.0, Duration::from_millis(50));
		let first_drop = 0.8 - bar.level;
		let before = bar.level;
		bar.update(0.0, Duration::from_millis(50));
		let second_drop = before - bar.level;
		assert!(first_drop > 0.0);
		assert!(first_drop < 0.02, "dropped {first_drop} at first");
		assert!(second_drop > first_drop * 2.0);
	}

	#[test]
	fn a_falling_bar_never_drops_below_its_band() {
		let mut bar = settled(0.8);
		for _ in 0..60 {
			bar.update(0.3, Duration::from_millis(16));
			assert!(bar.level >= 0.3);
		}
		assert_eq!(bar.level, 0.3);
	}

	#[test]
	fn the_cap_floats_then_falls() {
		let mut bar = settled(0.8);
		assert_eq!(bar.cap, 0.8);
		// Still floating just before the hold time is up, though the bar has sunk.
		bar.update(0.0, CAP_HOLD - Duration::from_millis(10));
		assert_eq!(bar.cap, 0.8);
		assert!(bar.level < 0.8);
		bar.update(0.0, Duration::from_millis(10));
		// Then it falls, faster and faster.
		bar.update(0.0, Duration::from_millis(50));
		let first_drop = 0.8 - bar.cap;
		let before = bar.cap;
		bar.update(0.0, Duration::from_millis(50));
		assert!(first_drop > 0.0);
		assert!(before - bar.cap > first_drop);
	}

	#[test]
	fn the_cap_never_falls_through_its_bar() {
		let mut bar = settled(0.9);
		for _ in 0..100 {
			bar.update(0.3, Duration::from_millis(16));
			assert!(bar.cap >= bar.level);
		}
		assert_eq!(bar.cap, 0.3);
	}

	#[test]
	fn a_louder_beat_pushes_the_cap_up_again() {
		let mut bar = settled(0.5);
		bar.update(0.0, Duration::from_millis(100));
		for _ in 0..60 {
			bar.update(0.7, Duration::from_millis(16));
		}
		assert_eq!(bar.cap, 0.7);
		assert_eq!(bar.hold, CAP_HOLD);
	}

	#[test]
	fn the_cap_waits_while_its_bar_holds_it_up() {
		// The bar has held the cap up for longer than the hold time: it still floats for the
		// whole hold time once the bar drops away.
		let mut bar = settled(0.8);
		for _ in 0..60 {
			bar.update(0.8, Duration::from_millis(16));
		}
		bar.update(0.0, CAP_HOLD - Duration::from_millis(10));
		assert_eq!(bar.cap, 0.8);
	}

	#[test]
	fn everything_comes_to_rest_in_silence() {
		let mut spectrum = Spectrum::default();
		assert!(spectrum.is_resting());
		spectrum.update(&[0.0; MIN_BARS], Duration::from_millis(16));
		assert!(!spectrum.is_resting());
		for _ in 0..200 {
			spectrum.update(&[], Duration::from_millis(16));
		}
		assert!(spectrum.is_resting());
	}

	#[test]
	fn colours_run_green_yellow_red() {
		assert_eq!(colour_at(0.0), GREEN);
		assert_eq!(colour_at(0.5), YELLOW);
		assert_eq!(colour_at(1.0), RED);
		assert_eq!(colour_at(2.0), RED);
	}

	#[test]
	fn theme_colours_paint_every_height_in_the_bar_colour() {
		let bar = gpui::hsla(0.6, 0.8, 0.5, 1.0);
		let background = gpui::hsla(0.0, 0.0, 0.1, 1.0);
		let colours = SpectrumColours::TwoColour { bar, background };
		for height in [0.0, 0.3, 0.5, 0.9, 1.0] {
			assert_eq!(colours.at(height), Rgba::from(bar));
		}
		assert_eq!(colours.background(), Rgba::from(background));
	}

	/// Whether two colours are the same, give or take rounding.
	fn nearly_equal(a: Rgba, b: Rgba) -> bool {
		[(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
			.iter()
			.all(|(x, y)| (x - y).abs() < 0.01)
	}

	#[test]
	fn hot_zone_bars_are_hot_at_the_bottom_and_cool_at_the_top() {
		let cool = gpui::hsla(0.6, 0.7, 0.4, 1.0);
		let warm = gpui::hsla(0.05, 0.9, 0.5, 1.0);
		let background = gpui::hsla(0.0, 0.0, 0.1, 1.0);
		let colours = SpectrumColours::HotZones {
			cool,
			warm,
			dark: true,
			background,
		};
		assert!(nearly_equal(colours.at(1.0), cool.into()), "top is cool");
		assert!(
			nearly_equal(colours.at(0.5), warm.into()),
			"halfway is warm"
		);
		let bottom = Hsla::from(colours.at(0.0));
		assert!(
			bottom.l > warm.l,
			"bottom is the core, lighter on a dark background"
		);
		assert_eq!(
			colours.at(0.0).a,
			1.0,
			"bars stay solid, unlike the faint cool wax"
		);
		assert_eq!(colours.background(), Rgba::from(background));
	}

	#[test]
	fn classic_colours_are_green_to_red_on_black() {
		let colours = SpectrumColours::Classic;
		assert_eq!(colours.at(0.0), GREEN);
		assert_eq!(colours.at(1.0), RED);
		assert_eq!(colours.background(), Rgba::from(black()));
	}

	#[test]
	fn bars_are_spread_across_the_width_with_gaps() {
		let (first_left, first_right) = bar_edges(0, BARS, 640.0, 1.0);
		let (last_left, last_right) = bar_edges(BARS - 1, BARS, 640.0, 1.0);
		assert_eq!(first_left, 0.0);
		assert_eq!(first_right, 19.0); // 20 px slots, 1 px gap
		assert_eq!(last_left, 620.0);
		assert_eq!(last_right, 639.0);
	}

	#[test]
	fn bars_are_scaled_the_same_whatever_the_cap_thickness() {
		// A full bar reaches 6 px below the top of the band, as it did with 3 px caps.
		assert_eq!(usable_height(200.0), 194.0);
		assert_eq!(usable_height(4.0), 0.0);
	}

	#[test]
	fn a_cap_sits_just_above_its_bar_and_inside_the_band() {
		let (bottom, usable) = (200.0, usable_height(200.0));
		for level in [0.1, 0.5, 1.0] {
			let bar_top = bottom - level * usable;
			let cap_bottom = cap_top(bottom, usable, level) + CAP_THICKNESS;
			assert_eq!(bar_top - cap_bottom, CAP_GAP, "level {level}");
		}
		// A full bar's cap still fits below the top of the band (at 0).
		assert!(cap_top(bottom, usable, 1.0) >= 0.0);
	}

	#[test]
	fn the_gap_is_one_pixel_however_wide_the_band() {
		for width in [320.0, 640.0, 1920.0] {
			let (_, right) = bar_edges(3, BARS, width, 1.0);
			let (next_left, _) = bar_edges(4, BARS, width, 1.0);
			assert_eq!(next_left - right, 1.0, "width {width}");
		}
	}

	#[test]
	fn bar_edges_land_on_whole_screen_pixels() {
		for i in 0..BARS {
			let (left, right) = bar_edges(i, BARS, 517.0, 1.5);
			assert_eq!((left * 1.5).fract(), 0.0);
			assert_eq!((right * 1.5).fract(), 0.0);
		}
	}
}
