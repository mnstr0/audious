//! The visualizer band under the toolbar. View → Change Visualizer… picks what it draws
//! (see [`VisualizerPreset`]):
//!
//! - **Blur Scope**, modelled on Audacious's Blur Scope. Audacious draws the waveform of the last
//!   512 samples into a pixel image, and before each new frame blurs and darkens the whole image,
//!   so old waveforms smear and fade behind the new one. Blurring pixels would mean drawing on
//!   the CPU, so this version gets the same look on the GPU instead: it remembers the last few
//!   waveforms and redraws them every frame, the older ones fainter and thicker. Like Audacious,
//!   each waveform is drawn as one vertical run per column, from the previous sample's height to
//!   this one. Each run is a plain rectangle (a GPUI quad), which the GPU draws far more cheaply
//!   than an anti-aliased line (a path).
//! - **Album Art**: the playing track's cover, blurred, turning like a record at 33⅓ rpm. GPUI
//!   can't blur or rotate an image, so the cover is boiled down once per track (in the
//!   background) to a small grid of colours. Each frame those colours are drawn as soft, blurred
//!   GPU circles at turned positions, which looks like a blurred cover spinning.

use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ui::ActiveTheme;
use audios_library::settings::VisualizerPreset;
use gpui::{
	AnyElement, Bounds, BoxShadow, ContentMask, Context, Corners, Entity, Hsla, Image, IntoElement,
	ParentElement, Pixels, Render, RenderImage, Rgba, Styled, Window, black, canvas, div, fill,
	point, px, size,
};

use crate::now_playing::image_format;
use crate::state::{AppState, Transport};

/// Samples per waveform (the same as Audacious).
const SAMPLES: usize = 512;
/// Waveforms are dropped after this long. By then a waveform has faded to below
/// [`MIN_ALPHA`] (0.85 to the power of 20 steps is about 0.04), so it can barely be seen.
/// Counting in time rather than frames keeps the trail the same length on a 60 Hz and a 144 Hz
/// monitor.
const TRAIL_TIME: Duration = Duration::from_millis(320);
/// The trail keeps at most one waveform per step of this length (about one 60 Hz frame), and the
/// fading below is described per step. A faster monitor still refreshes the newest waveform on
/// every frame, but doesn't add more lines to draw.
const AGE_STEP: Duration = Duration::from_millis(16);
/// Waveforms fainter than this aren't drawn at all.
const MIN_ALPHA: f32 = 0.04;
/// Line width of the newest waveform, and how much wider it gets per step it ages (pixels).
const STROKE: f32 = 1.5;
const STROKE_GROWTH: f32 = 0.3;
/// How much of its brightness a waveform keeps per step it ages.
const FADE: f32 = 0.85;
/// How long the flat centre line takes to fade away once playback is stopped and the trail has
/// settled into it.
const STOP_FADE: Duration = Duration::from_millis(400);
/// How long the older trail lines take to fade away once playback is paused.
const PAUSE_FADE: Duration = Duration::from_millis(300);
/// Gap kept between the loudest peaks and the band's top and bottom edges (pixels).
const MARGIN: f32 = 2.0;

/// Album Art: how many colours across and down the cover is boiled down to.
const ART_GRID: usize = 16;
/// Album Art: turntable speed, in turns per minute (33⅓).
const RPM: f32 = 100.0 / 3.0;
/// Album Art: how long the record takes to wind up from a stop to full speed, and to wind down
/// to a halt again. (Pausing and resuming are instant.)
const WIND_TIME: Duration = Duration::from_millis(1200);
/// Album Art: each colour's circle is this many grid cells wide, so neighbours overlap...
const BLOB_SIZE: f32 = 1.5;
/// ...and is blurred by this many grid cells, so they melt into each other.
const BLOB_BLUR: f32 = 0.8;
/// Album Art: how much of the band's height the record fills, leaving room for its soft edge.
const DISC_FILL: f32 = 0.85;

/// Draws the chosen visualizer. Redraws itself every frame while music plays.
pub struct VisualizerPanel {
	state: Entity<AppState>,
	/// The waveforms of the last [`TRAIL_TIME`], each with when it was taken, newest at the back.
	history: VecDeque<(Instant, Vec<f32>)>,
	/// For Album Art: a track and its cover as a grid of colours (`None` = it has no cover).
	art: Option<(PathBuf, Option<Arc<ColourGrid>>)>,
	/// The track whose cover is being read in the background.
	loading: Option<PathBuf>,
	/// How far the album art has turned, in radians (a full turn is `TAU`, about 6.28).
	angle: f32,
	/// When the angle was last moved on; `None` while paused, so it doesn't jump on resume.
	last_turn: Option<Instant>,
	/// For Album Art: how fast the record is turning, from 0 (still) to 1 (full speed).
	speed: f32,
	/// For Album Art: whether the speed is easing up or down (after a stop) instead of being at
	/// full speed or still (play and pause).
	easing: bool,
	/// For Album Art: the cover last drawn, kept so it can keep turning while winding down (the
	/// state forgets the track the moment playback stops).
	shown: Option<Arc<ColourGrid>>,
	/// For Blur Scope: when playback stopped and the picture began fading away; `None` otherwise.
	stopped_at: Option<Instant>,
	/// For Blur Scope: how visible the whole picture is, from 1 (fully) to 0 (gone).
	fade: f32,
	/// For Blur Scope: when playback was paused; `None` otherwise.
	paused_at: Option<Instant>,
	/// For Blur Scope: how visible the older trail lines are, 1 (fully) to 0 (gone). Only the
	/// newest waveform stays on screen once a pause has finished.
	older_fade: f32,
}

/// A cover boiled down to a square grid of average colours, row by row from the top.
#[derive(Debug, Clone, PartialEq)]
struct ColourGrid {
	colours: Vec<Hsla>,
	/// The complementary colour of the cover's average, painted behind the record.
	background: Hsla,
}

impl VisualizerPanel {
	/// Create the panel. It redraws when the app state changes (e.g. play is pressed).
	pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
		cx.observe(&state, |this, _, cx| {
			this.load_art(cx);
			cx.notify();
		})
		.detach();
		let mut panel = Self {
			state,
			history: VecDeque::new(),
			art: None,
			loading: None,
			angle: 0.0,
			last_turn: None,
			speed: 0.0,
			easing: true,
			shown: None,
			stopped_at: None,
			fade: 1.0,
			paused_at: None,
			older_fade: 1.0,
		};
		panel.load_art(cx);
		panel
	}

	/// Take a new waveform for the frame drawn at `now`. Returns whether to keep animating.
	fn advance(&mut self, now: Instant, cx: &Context<Self>) -> bool {
		let state = self.state.read(cx);
		if state.transport == Transport::Stopped {
			// First settle into the flat centre line (as when paused), then fade that away.
			if !is_settled(&self.history) {
				return record_frame(&mut self.history, now, None);
			}
			return self.fade_out(now);
		}
		self.stopped_at = None;
		self.fade = 1.0;
		if state.transport == Transport::Paused {
			// Leave the history untouched so the newest waveform stays exactly where it was,
			// and fade the older lines of the trail away.
			let since = *self.paused_at.get_or_insert(now);
			self.older_fade = linear_fade(now.saturating_duration_since(since), PAUSE_FADE);
			return self.older_fade > 0.0;
		}
		self.paused_at = None;
		self.older_fade = 1.0;
		let mut wave = vec![0.0; SAMPLES];
		if let Some(scope) = state.scope() {
			scope.snapshot_smoothed(&mut wave);
		}
		record_frame(&mut self.history, now, Some(wave))
	}

	/// Once playback is stopped and the trail has settled, fade the picture away, then forget it. Returns whether
	/// to keep animating. (Pausing does not come here: a paused picture stays on screen.)
	fn fade_out(&mut self, now: Instant) -> bool {
		if self.history.is_empty() {
			return false; // nothing left to fade
		}
		let since = *self.stopped_at.get_or_insert(now);
		self.fade = stop_fade(now.saturating_duration_since(since));
		if self.fade <= 0.0 {
			self.history.clear();
			return false;
		}
		true
	}

	/// For Album Art: read the playing track's cover in the background, unless it is already
	/// here or on its way.
	fn load_art(&mut self, cx: &mut Context<Self>) {
		let state = self.state.read(cx);
		if state.settings.visualizer_preset != VisualizerPreset::AlbumArt {
			return;
		}
		let Some(path) = state.now.as_ref().map(|n| n.info.path.clone()) else {
			return;
		};
		let have = self.art.as_ref().is_some_and(|(p, _)| *p == path);
		if have || self.loading.as_ref() == Some(&path) {
			return;
		}
		self.loading = Some(path.clone());
		// GPUI decodes images with its SVG renderer; a closure carries it to the background
		// thread (the same trick as the now-playing panel).
		let renderer = cx.svg_renderer();
		let decode = move |image: Image| image.to_image_data(renderer);
		let task_path = path.clone();
		let load = cx
			.background_executor()
			.spawn(async move { load_colour_grid(&task_path, decode) });
		cx.spawn(async move |this, cx| {
			let grid = load.await.map(Arc::new);
			// Fails only if the panel was closed meanwhile; then there's nothing to update.
			let _ = this.update(cx, |this, cx| {
				if this.loading.as_ref() != Some(&path) {
					return; // another track started meanwhile; its own load takes over
				}
				this.loading = None;
				this.art = Some((path, grid));
				cx.notify();
			});
		})
		.detach();
	}

	/// For Album Art: turn the record on by the time since the last frame. Playing winds it up
	/// to full speed if it was stopped (or starts at full speed if it was only paused); stopping
	/// winds it down; pausing halts it at once. Returns whether to keep animating.
	fn turn(&mut self, cx: &Context<Self>) -> bool {
		let now = Instant::now();
		let elapsed = self.last_turn.map_or(Duration::ZERO, |last| now - last);
		match self.state.read(cx).transport {
			Transport::Paused => {
				// Halt immediately, and resume at full speed.
				self.speed = 1.0;
				self.easing = false;
				self.last_turn = None;
				return false;
			}
			Transport::Playing => {
				if self.easing {
					self.speed = eased_speed(self.speed, elapsed, true);
					self.easing = self.speed < 1.0;
				} else {
					self.speed = 1.0;
				}
			}
			Transport::Stopped => {
				self.easing = true;
				self.speed = eased_speed(self.speed, elapsed, false);
			}
		}
		self.angle = turned(self.angle, elapsed.mul_f32(self.speed));
		let moving = self.speed > 0.0 || self.state.read(cx).transport == Transport::Playing;
		self.last_turn = moving.then_some(now);
		moving
	}

	/// The playing track's cover grid, if it has been loaded and the track has one.
	fn current_art(&self, cx: &Context<Self>) -> Option<Arc<ColourGrid>> {
		let state = self.state.read(cx);
		let path = &state.now.as_ref()?.info.path;
		// While the next cover loads, keep the old one (tracks of an album share a cover).
		let still_loading = self.loading.as_ref() == Some(path);
		let (art_path, grid) = self.art.as_ref()?;
		if art_path != path && !still_loading {
			return None;
		}
		grid.clone()
	}

	fn render_blur_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
		// The album art record isn't drawn now, so keep its speed in step with playback: switching
		// to it while music plays then starts at full speed, and only a real stop winds it up.
		self.last_turn = None;
		self.easing = self.state.read(cx).transport == Transport::Stopped;
		self.speed = if self.easing { 0.0 } else { 1.0 };
		self.shown = None;
		let now = Instant::now();
		if self.advance(now, cx) {
			// Draw again on the next display frame (GPUI paces these to the monitor's refresh).
			window.request_animation_frame();
		}
		let colour = cx.theme().primary;
		// The canvas paints later, after this function returns, so it gets its own copy of
		// the waveforms, each with its age.
		let waves = waves_with_ages(&self.history);
		let fade = self.fade;
		let older_fade = self.older_fade;
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| {
				paint_trail(bounds, &waves, older_fade, colour.opacity(fade), window)
			},
		)
		.size_full()
		.into_any_element()
	}

	fn render_album_art(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
		let winding_down = self.state.read(cx).transport == Transport::Stopped && self.speed > 0.0;
		let grid = match self.current_art(cx) {
			Some(grid) => grid,
			// Stopped: the state has forgotten the track, but the record is still slowing down.
			None if winding_down => match self.shown.clone() {
				Some(grid) => grid,
				None => return div().into_any_element(),
			},
			None => {
				self.last_turn = None;
				return div().into_any_element(); // no cover (or nothing playing): an empty band
			}
		};
		self.shown = Some(grid.clone());
		if self.turn(cx) {
			window.request_animation_frame();
		}
		let angle = self.angle;
		// `grid` is an `Arc` (a shared, reference-counted pointer), so giving the canvas its
		// own handle copies a pointer, not the colours.
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| paint_album_art(bounds, &grid, angle, window),
		)
		.size_full()
		.into_any_element()
	}
}

impl Render for VisualizerPanel {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let preset = self.state.read(cx).settings.visualizer_preset;
		let content = match preset {
			VisualizerPreset::BlurScope => self.render_blur_scope(window, cx),
			VisualizerPreset::AlbumArt => self.render_album_art(window, cx),
		};
		// Album Art paints its own background (from the cover); black shows when there's none.
		let background = match preset {
			VisualizerPreset::BlurScope => cx.theme().sidebar,
			VisualizerPreset::AlbumArt => black(),
		};
		div().size_full().bg(background).child(content)
	}
}

/// Add `wave`, taken at `now`, as the newest waveform. Waveforms older than [`TRAIL_TIME`] are
/// dropped.
///
/// If the newest waveform was taken less than [`AGE_STEP`] after the one before it, `wave`
/// replaces it instead of being added. So the waveforms kept are always at least one step
/// apart, and a 144 Hz monitor draws no more lines than a 60 Hz one.
fn push_wave(history: &mut VecDeque<(Instant, Vec<f32>)>, now: Instant, wave: Vec<f32>) {
	if newest_is_too_close(history) {
		history.pop_back();
	}
	history.push_back((now, wave));
	while history
		.front()
		.is_some_and(|(taken, _)| now.saturating_duration_since(*taken) > TRAIL_TIME)
	{
		history.pop_front();
	}
}

/// Whether the newest waveform was taken less than [`AGE_STEP`] after the one before it.
fn newest_is_too_close(history: &VecDeque<(Instant, Vec<f32>)>) -> bool {
	let mut newest_first = history.iter().rev();
	match (newest_first.next(), newest_first.next()) {
		(Some((newest, _)), Some((before, _))) => {
			newest.saturating_duration_since(*before) < AGE_STEP
		}
		_ => false,
	}
}

/// Add the waveform for the frame drawn at `now` to `history`: `Some(wave)` while playing,
/// `None` while paused or stopped. Returns whether to keep animating.
///
/// While paused, flat lines are added so the trail fades into a still centre line. Once only
/// flat lines are left, nothing more is added and animation stops: the history is frozen, so
/// later redraws (e.g. from a volume change) draw exactly the same picture.
fn record_frame(
	history: &mut VecDeque<(Instant, Vec<f32>)>,
	now: Instant,
	wave: Option<Vec<f32>>,
) -> bool {
	match wave {
		Some(wave) => {
			push_wave(history, now, wave);
			true
		}
		None if is_settled(history) => false,
		None => {
			push_wave(history, now, vec![0.0; SAMPLES]);
			true
		}
	}
}

/// Each remembered waveform with its age, oldest first, ready to paint.
///
/// Ages count back from the newest waveform rather than from the current time. While
/// animating the newest one was taken this very frame, so that is the same thing; while paused
/// it means the frozen trail looks the same however long ago it stopped, instead of fading
/// away (or changing) whenever something else makes the panel redraw.
fn waves_with_ages(history: &VecDeque<(Instant, Vec<f32>)>) -> Vec<(Duration, Vec<f32>)> {
	let Some((newest, _)) = history.back() else {
		return Vec::new();
	};
	history
		.iter()
		.map(|(taken, wave)| (newest.saturating_duration_since(*taken), wave.clone()))
		.collect()
}

/// How visible the picture still is (1 = fully, 0 = gone) `elapsed` after playback stopped.
fn stop_fade(elapsed: Duration) -> f32 {
	linear_fade(elapsed, STOP_FADE)
}

/// Fade straight from 1 to 0 over `total`, `elapsed` after the start.
fn linear_fade(elapsed: Duration, total: Duration) -> f32 {
	(1.0 - elapsed.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0)
}

/// True when nothing is left to fade out (every remembered waveform is a flat line).
fn is_settled(history: &VecDeque<(Instant, Vec<f32>)>) -> bool {
	history
		.iter()
		.all(|(_, wave)| wave.iter().all(|&s| s == 0.0))
}

/// Draw the waveforms (each with its age) oldest first, so the newest ends up on top.
/// Every waveform but the newest is made `older_fade` times as visible (1 = unchanged), and
/// any fainter than [`MIN_ALPHA`] is skipped.
fn paint_trail(
	bounds: Bounds<Pixels>,
	waves: &[(Duration, Vec<f32>)],
	older_fade: f32,
	colour: Hsla,
	window: &mut Window,
) {
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	let scale = window.scale_factor();
	for (i, (age, wave)) in waves.iter().enumerate() {
		let (mut alpha, stroke) = trail_style(*age);
		if i + 1 < waves.len() {
			alpha *= older_fade;
		}
		let colour = colour.opacity(alpha);
		if colour.a < MIN_ALPHA {
			continue; // too faint to see, so not worth drawing
		}
		for column in wave_columns(wave, width, height, stroke, scale) {
			let corner = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
			let rect = Bounds::from_corners(
				corner(column.left, column.top),
				corner(column.right, column.bottom),
			);
			window.paint_quad(fill(rect, colour));
		}
	}
}

/// One vertical run of a waveform, in pixels from the band's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Column {
	left: f32,
	right: f32,
	top: f32,
	bottom: f32,
}

/// The rectangles that draw one waveform in a band `width` × `height` pixels, left to right.
///
/// As in Audacious, neighbouring points are joined by a vertical run from one's height to the
/// other's, instead of a slanted line. `stroke` makes each run that much taller (half above,
/// half below), so older waveforms look thicker. Left and right edges are rounded to whole
/// screen pixels (`scale` is the screen pixels per band pixel): neighbouring columns then meet
/// exactly, with no half-covered pixel drawn twice, which would show as a faint seam.
fn wave_columns(samples: &[f32], width: f32, height: f32, stroke: f32, scale: f32) -> Vec<Column> {
	let snap = |x: f32| (x * scale).round() / scale;
	let points = waveform_points(samples, width, height);
	points
		.windows(2)
		.filter_map(|pair| {
			let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
			let (left, right) = (snap(x0), snap(x1));
			if right <= left {
				return None; // narrower than a screen pixel: the next column covers it
			}
			Some(Column {
				left,
				right,
				top: (y0.min(y1) - stroke / 2.0).max(0.0),
				bottom: (y0.max(y1) + stroke / 2.0).min(height),
			})
		})
		.collect()
}

/// Where to draw each point of a waveform in a band `width` × `height` pixels, left to right.
/// As in Audacious, a sample of 0 sits on the middle line and ±1 reaches the edges. There is at
/// most one point per pixel column, so narrow bands skip samples.
fn waveform_points(samples: &[f32], width: f32, height: f32) -> Vec<(f32, f32)> {
	if samples.is_empty() || width <= 0.0 || height <= 0.0 {
		return Vec::new();
	}
	let count = samples.len().min(width as usize).max(2);
	let middle = height / 2.0;
	let reach = (middle - MARGIN).max(0.0);
	(0..count)
		.map(|k| {
			let sample = samples[(k * samples.len() / count).min(samples.len() - 1)];
			let x = k as f32 * width / (count - 1) as f32;
			// Screen y grows downwards, so positive samples go up.
			let y = (middle - sample.clamp(-1.0, 1.0) * reach).clamp(0.0, height);
			(x, y)
		})
		.collect()
}

/// Brightness (0–1) and line width for a waveform taken `age` ago (zero = brand new).
fn trail_style(age: Duration) -> (f32, f32) {
	let steps = age.as_secs_f32() / AGE_STEP.as_secs_f32();
	let alpha = FADE.powf(steps);
	let stroke = STROKE + STROKE_GROWTH * steps;
	(alpha, stroke)
}

/// Read and decode the cover of the track at `path` and boil it down to a [`ColourGrid`].
/// Runs on a background thread. `None` if the track has no cover or it can't be decoded.
///
/// The decoded image is never drawn, so it never reaches the graphics card; it is simply
/// freed when this function returns.
fn load_colour_grid(
	path: &Path,
	decode: impl FnOnce(Image) -> anyhow::Result<Arc<RenderImage>>,
) -> Option<ColourGrid> {
	let art = audios_library::cover_art(path)?;
	let format = image_format(art.mime.as_deref());
	let image = match decode(Image::from_bytes(format, art.data)) {
		Ok(image) => image,
		Err(e) => {
			log::warn!("cover art for {}: {e}", path.display());
			return None;
		}
	};
	let dimensions = image.size(0);
	let width = dimensions.width.0 as usize;
	let height = dimensions.height.0 as usize;
	colour_grid(image.as_bytes(0)?, width, height, ART_GRID)
}

/// Average the colours of an image (`bgra` bytes: blue, green, red, alpha for each pixel, row
/// by row) over an `n` × `n` grid of equal cells. `None` if the image is empty or the bytes
/// don't match its size.
fn colour_grid(bgra: &[u8], width: usize, height: usize, n: usize) -> Option<ColourGrid> {
	if width == 0 || height == 0 || n == 0 || bgra.len() < width * height * 4 {
		return None;
	}
	// For each cell: the blue, green and red sums, and how many pixels were added.
	let mut cells = vec![[0u64; 4]; n * n];
	for y in 0..height {
		let row = y * n / height;
		for x in 0..width {
			let cell = &mut cells[row * n + x * n / width];
			let pixel = &bgra[(y * width + x) * 4..][..3];
			cell[0] += u64::from(pixel[0]);
			cell[1] += u64::from(pixel[1]);
			cell[2] += u64::from(pixel[2]);
			cell[3] += 1;
		}
	}
	let mut total = [0u64; 4];
	for cell in &cells {
		for (sum, value) in total.iter_mut().zip(cell) {
			*sum += value;
		}
	}
	Some(ColourGrid {
		// A cell is empty only when the image is smaller than the grid; it comes out black.
		colours: cells.iter().map(average_colour).collect(),
		background: complementary(average_colour(&total)),
	})
}

/// The average colour from blue, green and red sums over `count` pixels (`[b, g, r, count]`).
fn average_colour(&[b, g, r, count]: &[u64; 4]) -> Hsla {
	let channel = |sum: u64| sum as f32 / count.max(1) as f32 / 255.0;
	Rgba {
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

/// The angle (radians, kept within one turn) after turning from `angle` for `elapsed` at
/// [`RPM`].
fn turned(angle: f32, elapsed: Duration) -> f32 {
	let turns = elapsed.as_secs_f32() * RPM / 60.0;
	(angle + turns * TAU) % TAU
}

/// The record's speed (0 to 1) after `elapsed` more time of winding up (`up`) or winding down.
fn eased_speed(speed: f32, elapsed: Duration, up: bool) -> f32 {
	let step = elapsed.as_secs_f32() / WIND_TIME.as_secs_f32();
	if up {
		(speed + step).min(1.0)
	} else {
		(speed - step).max(0.0)
	}
}

/// Where the centre of each grid cell is, relative to the middle of a square of side `side`
/// turned by `angle` (clockwise on screen, where y grows downwards). Row by row from the top,
/// matching [`ColourGrid::colours`].
fn cell_centres(n: usize, side: f32, angle: f32) -> Vec<(f32, f32)> {
	let cell = side / n as f32;
	let (sin, cos) = angle.sin_cos();
	(0..n * n)
		.map(|k| {
			let x = ((k % n) as f32 + 0.5) * cell - side / 2.0;
			let y = ((k / n) as f32 + 0.5) * cell - side / 2.0;
			(x * cos - y * sin, x * sin + y * cos)
		})
		.collect()
}

/// Paint the turning, blurred cover as a round record in the middle of the band, as tall as
/// [`DISC_FILL`] of the band. Only the grid cells inside the circle are drawn, so turning the
/// grid turns the picture while the outline stays round.
fn paint_album_art(bounds: Bounds<Pixels>, grid: &ColourGrid, angle: f32, window: &mut Window) {
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	let side = width.min(height) * DISC_FILL;
	let cell = side / ART_GRID as f32;
	let diameter = cell * BLOB_SIZE;
	let blur = cell * BLOB_BLUR;
	let centre = bounds.center();
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		window.paint_quad(fill(bounds, grid.background));
		let centres = cell_centres(ART_GRID, side, angle);
		for (&(x, y), &colour) in centres.iter().zip(&grid.colours) {
			if !in_disc(x, y, side) {
				continue;
			}
			let blob = Bounds::centered_at(
				point(centre.x + px(x), centre.y + px(y)),
				size(px(diameter), px(diameter)),
			);
			// A box shadow with fully rounded corners is a blurred circle, drawn by the GPU.
			let shadow = BoxShadow {
				color: colour,
				offset: point(px(0.0), px(0.0)),
				blur_radius: px(blur),
				spread_radius: px(0.0),
			};
			window.paint_shadows(blob, Corners::all(px(diameter / 2.0)), &[shadow]);
		}
	});
}

/// Whether a cell centre `(x, y)` (relative to the middle) lies on a record `side` wide.
/// Turning doesn't change a point's distance from the middle, so the same cells stay in.
fn in_disc(x: f32, y: f32, side: f32) -> bool {
	x.hypot(y) <= side / 2.0
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn silence_is_a_flat_middle_line() {
		let points = waveform_points(&[0.0; SAMPLES], 400.0, 100.0);
		assert!(points.iter().all(|&(_, y)| y == 50.0));
	}

	#[test]
	fn points_span_the_full_width() {
		let points = waveform_points(&[0.0; SAMPLES], 400.0, 100.0);
		assert_eq!(points.first().map(|p| p.0), Some(0.0));
		assert_eq!(points.last().map(|p| p.0), Some(400.0));
	}

	#[test]
	fn at_most_one_point_per_pixel_column() {
		assert_eq!(waveform_points(&[0.0; SAMPLES], 100.0, 50.0).len(), 100);
		assert_eq!(
			waveform_points(&[0.0; SAMPLES], 2000.0, 50.0).len(),
			SAMPLES
		);
	}

	#[test]
	fn loud_samples_reach_the_edges_but_stay_inside() {
		let points = waveform_points(&[1.0, -1.0, 5.0, -5.0], 400.0, 100.0);
		let ys: Vec<f32> = points.iter().map(|p| p.1).collect();
		assert_eq!(ys, [MARGIN, 100.0 - MARGIN, MARGIN, 100.0 - MARGIN]);
	}

	#[test]
	fn empty_or_zero_size_gives_no_points() {
		assert!(waveform_points(&[], 400.0, 100.0).is_empty());
		assert!(waveform_points(&[0.5], 0.0, 100.0).is_empty());
		assert!(waveform_points(&[0.5], 400.0, 0.0).is_empty());
	}

	#[test]
	fn columns_cover_the_width_without_gaps_or_overlaps() {
		let wave: Vec<f32> = (0..SAMPLES).map(|i| (i as f32 * 0.1).sin()).collect();
		for (width, scale) in [(400.0, 1.0), (333.3, 1.0), (1000.0, 2.0), (250.0, 1.25)] {
			let columns = wave_columns(&wave, width, 100.0, STROKE, scale);
			assert_eq!(columns.first().map(|c| c.left), Some(0.0));
			assert!(
				columns
					.last()
					.is_some_and(|c| (c.right - width).abs() <= 0.5 / scale)
			);
			for pair in columns.windows(2) {
				assert_eq!(pair[0].right, pair[1].left, "width {width}, scale {scale}");
			}
		}
	}

	#[test]
	fn silence_is_a_band_stroke_tall_on_the_middle_line() {
		let columns = wave_columns(&[0.0; SAMPLES], 400.0, 100.0, 4.0, 1.0);
		assert!(!columns.is_empty());
		assert!(columns.iter().all(|c| c.top == 48.0 && c.bottom == 52.0));
	}

	#[test]
	fn a_jump_is_joined_by_a_run_covering_it() {
		let columns = wave_columns(&[-1.0, 1.0], 400.0, 100.0, 2.0, 1.0);
		assert_eq!(
			columns,
			[Column {
				left: 0.0,
				right: 400.0,
				top: MARGIN - 1.0,
				bottom: 100.0 - MARGIN + 1.0,
			}]
		);
	}

	#[test]
	fn column_edges_land_on_whole_screen_pixels() {
		for scale in [1.0, 2.0, 1.5] {
			for c in wave_columns(&[0.0; SAMPLES], 333.3, 100.0, STROKE, scale) {
				for edge in [c.left, c.right] {
					let screen = edge * scale;
					assert!((screen - screen.round()).abs() < 1e-3, "{edge} at {scale}");
				}
			}
		}
	}

	#[test]
	fn a_zero_size_band_has_no_columns() {
		assert!(wave_columns(&[0.5; SAMPLES], 0.0, 100.0, STROKE, 1.0).is_empty());
		assert!(wave_columns(&[0.5; SAMPLES], 400.0, 0.0, STROKE, 1.0).is_empty());
	}

	#[test]
	fn older_waveforms_are_fainter_and_thicker() {
		assert_eq!(trail_style(Duration::ZERO), (1.0, STROKE));
		for ms in 1..=200 {
			let (older_alpha, older_stroke) = trail_style(Duration::from_millis(ms));
			let (newer_alpha, newer_stroke) = trail_style(Duration::from_millis(ms - 1));
			assert!(older_alpha < newer_alpha);
			assert!(older_stroke > newer_stroke);
		}
	}

	/// Play one frame, pause, and let the trail settle. Returns the history and the time of
	/// the last frame drawn.
	fn settled_after_pause() -> (VecDeque<(Instant, Vec<f32>)>, Instant) {
		let start = Instant::now();
		let mut history = VecDeque::new();
		record_frame(&mut history, start, Some(vec![0.5; SAMPLES]));
		let mut t = start;
		while record_frame(&mut history, t, None) {
			t += Duration::from_millis(16);
		}
		(history, t)
	}

	#[test]
	fn redraws_while_paused_draw_the_same_picture() {
		let (mut history, t) = settled_after_pause();
		let settled = waves_with_ages(&history);
		assert!(!settled.is_empty(), "the centre line is drawn");
		// Redraws at irregular times later (volume scrolls, the clock ticking).
		for ms in [3, 40, 41, 900, 5000] {
			assert!(!record_frame(
				&mut history,
				t + Duration::from_millis(ms),
				None
			));
			assert_eq!(waves_with_ages(&history), settled, "redraw {ms} ms later");
		}
	}

	#[test]
	fn the_newest_line_is_drawn_at_full_brightness_while_paused() {
		let (history, _) = settled_after_pause();
		let newest_age = waves_with_ages(&history).last().map(|(age, _)| *age);
		assert_eq!(newest_age, Some(Duration::ZERO));
	}

	#[test]
	fn pausing_fades_the_trail_before_stopping() {
		let start = Instant::now();
		let mut history = VecDeque::new();
		record_frame(&mut history, start, Some(vec![0.5; SAMPLES]));
		assert!(
			record_frame(&mut history, start + Duration::from_millis(16), None),
			"keeps animating while the old waveform fades"
		);
	}

	#[test]
	fn stopping_fades_the_picture_from_full_to_nothing() {
		assert_eq!(stop_fade(Duration::ZERO), 1.0);
		let half = stop_fade(STOP_FADE / 2);
		assert!((half - 0.5).abs() < 1e-4, "halfway, got {half}");
		assert_eq!(stop_fade(STOP_FADE), 0.0);
		assert_eq!(stop_fade(STOP_FADE * 10), 0.0, "stays gone");
	}

	#[test]
	fn the_pause_fade_runs_from_full_to_nothing() {
		assert_eq!(linear_fade(Duration::ZERO, PAUSE_FADE), 1.0);
		assert_eq!(linear_fade(PAUSE_FADE, PAUSE_FADE), 0.0);
		assert_eq!(linear_fade(PAUSE_FADE * 5, PAUSE_FADE), 0.0, "stays gone");
	}

	#[test]
	fn nothing_is_drawn_before_anything_has_played() {
		let mut history = VecDeque::new();
		assert!(!record_frame(&mut history, Instant::now(), None));
		assert!(history.is_empty());
	}

	/// Push a waveform every `interval` for a second, like a monitor running at that rate.
	fn trail_after_one_second(interval: Duration) -> VecDeque<(Instant, Vec<f32>)> {
		let start = Instant::now();
		let mut history = VecDeque::new();
		let mut t = Duration::ZERO;
		while t <= Duration::from_secs(1) {
			push_wave(&mut history, start + t, vec![0.0; 4]);
			t += interval;
		}
		history
	}

	/// How long ago the oldest waveform was taken, seen from the newest.
	fn trail_span(history: &VecDeque<(Instant, Vec<f32>)>) -> Duration {
		match (history.front(), history.back()) {
			(Some((oldest, _)), Some((newest, _))) => *newest - *oldest,
			_ => Duration::ZERO,
		}
	}

	#[test]
	fn trail_drops_waveforms_older_than_trail_time() {
		let history = trail_after_one_second(Duration::from_millis(10));
		assert!(trail_span(&history) <= TRAIL_TIME);
	}

	#[test]
	fn trail_lasts_the_same_time_at_60_and_144_hz() {
		for hz in [60, 144] {
			let interval = Duration::from_secs(1) / hz;
			let span = trail_span(&trail_after_one_second(interval));
			// Kept waveforms are at least one step apart (up to a frame more), so the oldest
			// one left can be that much younger than the trail time.
			assert!(
				span <= TRAIL_TIME && span + AGE_STEP + interval > TRAIL_TIME,
				"{hz} Hz: the trail spans {span:?}"
			);
		}
	}

	/// The most waveforms the trail can hold when they are kept one step apart.
	fn most_waveforms() -> usize {
		(TRAIL_TIME.as_millis() / AGE_STEP.as_millis()) as usize + 1
	}

	#[test]
	fn a_fast_monitor_draws_about_as_many_lines_as_a_60_hz_one() {
		let at_60 = trail_after_one_second(Duration::from_secs(1) / 60).len();
		for interval_ms in [1, 7, 10] {
			let count = trail_after_one_second(Duration::from_millis(interval_ms)).len();
			assert!(
				count <= most_waveforms(),
				"{interval_ms} ms: {count} waveforms"
			);
			// 60 Hz frames are 16.7 ms apart, a touch more than a step, so a very fast monitor
			// (waveforms exactly a step apart) can fit one more in.
			assert!(
				count <= at_60 + 1,
				"{interval_ms} ms: {count}, 60 Hz: {at_60}"
			);
		}
		assert!(at_60 <= most_waveforms(), "60 Hz: {at_60} waveforms");
	}

	#[test]
	fn kept_waveforms_are_at_least_one_step_apart() {
		for interval_ms in [1, 7, 10, 17] {
			let history = trail_after_one_second(Duration::from_millis(interval_ms));
			let kept: Vec<Instant> = history.iter().map(|(taken, _)| *taken).collect();
			// The newest may be closer: it is replaced every frame until its step is up.
			let older = &kept[..kept.len() - 1];
			for pair in older.windows(2) {
				assert!(pair[1] - pair[0] >= AGE_STEP, "{interval_ms} ms");
			}
		}
	}

	#[test]
	fn a_waveform_within_a_step_replaces_the_newest() {
		let start = Instant::now();
		let mut history = VecDeque::new();
		push_wave(&mut history, start, vec![0.1; 4]);
		push_wave(&mut history, start + Duration::from_millis(7), vec![0.2; 4]);
		push_wave(
			&mut history,
			start + Duration::from_millis(14),
			vec![0.3; 4],
		);
		assert_eq!(history.len(), 2, "the second waveform was replaced");
		assert_eq!(history.back().map(|(_, wave)| wave[0]), Some(0.3));
		assert_eq!(history.front().map(|(_, wave)| wave[0]), Some(0.1));
	}

	#[test]
	fn a_full_turn_takes_1_8_seconds() {
		// 33⅓ turns a minute is one turn every 60 / 33⅓ = 1.8 seconds.
		let half = turned(0.0, Duration::from_millis(900));
		assert!(
			(half - TAU / 2.0).abs() < 1e-4,
			"half a turn in 0.9 s, got {half}"
		);
		let full = turned(0.0, Duration::from_millis(1800));
		assert!(
			full < 1e-3 || TAU - full < 1e-3,
			"back to the start, got {full}"
		);
	}

	#[test]
	fn the_record_winds_up_and_down_over_the_wind_time() {
		assert_eq!(eased_speed(0.0, WIND_TIME / 2, true), 0.5);
		assert_eq!(eased_speed(0.5, WIND_TIME, true), 1.0);
		assert_eq!(eased_speed(1.0, WIND_TIME / 2, false), 0.5);
		assert_eq!(eased_speed(0.5, WIND_TIME, false), 0.0);
	}

	#[test]
	fn turning_stays_within_one_turn() {
		let angle = turned(6.0, Duration::from_secs(100));
		assert!((0.0..TAU).contains(&angle));
	}

	#[test]
	fn unturned_cells_sit_in_rows_from_the_top_left() {
		let centres = cell_centres(2, 100.0, 0.0);
		assert_eq!(
			centres,
			[(-25.0, -25.0), (25.0, -25.0), (-25.0, 25.0), (25.0, 25.0)]
		);
	}

	#[test]
	fn a_quarter_turn_moves_the_top_left_cell_to_the_top_right() {
		let (x, y) = cell_centres(2, 100.0, TAU / 4.0)[0];
		assert!(
			(x - 25.0).abs() < 1e-4 && (y + 25.0).abs() < 1e-4,
			"got ({x}, {y})"
		);
	}

	#[test]
	fn colour_grid_averages_each_cell() {
		// A 2×2 image (blue, green, red, alpha per pixel): top row red, bottom row blue.
		let bgra = [
			0, 0, 255, 255, 0, 0, 255, 255, //
			255, 0, 0, 255, 255, 0, 0, 255,
		];
		// One cell: the whole image's average, half red and half blue.
		let grid = colour_grid(&bgra, 2, 2, 1).expect("valid image");
		let average = Rgba::from(grid.colours[0]);
		assert!((average.r - 0.5).abs() < 0.01 && (average.b - 0.5).abs() < 0.01);
		assert!(average.g.abs() < 0.01);

		let grid = colour_grid(&bgra, 2, 2, 2).expect("valid image");
		let colours: Vec<Rgba> = grid.colours.iter().map(|&c| Rgba::from(c)).collect();
		assert!(colours[0].r > 0.99 && colours[1].r > 0.99, "top row red");
		assert!(
			colours[2].b > 0.99 && colours[3].b > 0.99,
			"bottom row blue"
		);
	}

	#[test]
	fn the_record_keeps_the_middle_and_drops_the_corners() {
		let centres = cell_centres(ART_GRID, 100.0, 0.0);
		let inside: Vec<bool> = centres.iter().map(|&(x, y)| in_disc(x, y, 100.0)).collect();
		let middle = ART_GRID / 2 * ART_GRID + ART_GRID / 2;
		assert!(inside[middle], "the middle is on the record");
		assert!(!inside[0], "the top-left corner is cut off");
		assert!(
			!inside[ART_GRID * ART_GRID - 1],
			"the bottom-right corner is cut off"
		);
	}

	#[test]
	fn the_background_is_the_complement_of_the_covers_average() {
		// An all-red 1×1 image: red's complement is cyan (hue turned half way round).
		let grid = colour_grid(&[0, 0, 255, 255], 1, 1, 1).expect("valid image");
		let background = Rgba::from(grid.background);
		assert!(background.r < 0.01, "no red, got {background:?}");
		assert!(
			background.g > 0.99 && background.b > 0.99,
			"cyan, got {background:?}"
		);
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
		assert_eq!(colour_grid(&[], 0, 0, 4), None);
		assert_eq!(
			colour_grid(&[0; 8], 2, 2, 4),
			None,
			"4 pixels need 16 bytes"
		);
	}
}
