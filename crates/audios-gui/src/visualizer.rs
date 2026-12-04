//! The visualizer band under the toolbar: a "blur scope" modelled on Audacious's Blur Scope.
//!
//! Audacious draws the waveform of the last 512 samples into a pixel image, and before each new
//! frame blurs and darkens the whole image, so old waveforms smear and fade behind the new one.
//! Blurring pixels would mean drawing on the CPU, so this version gets the same look on the GPU
//! instead: it remembers the last few waveforms and redraws them every frame as lines, the older
//! ones fainter and thicker.
//!
//! The View → Item Preset… picker chooses what is drawn (see [`VisualizerPreset`]).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::ui::ActiveTheme;
use audios_library::settings::VisualizerPreset;
use gpui::{
	Bounds, Context, Entity, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Render, Styled,
	Window, canvas, div, point, px,
};

use crate::state::{AppState, Transport};

/// Samples per waveform (the same as Audacious).
const SAMPLES: usize = 512;
/// How many waveforms are drawn: the newest plus its fading trail.
const TRAIL_LEN: usize = 12;
/// How often a new waveform is taken. Fixed, so the trail lasts the same time (about 0.2 s)
/// on a 60 Hz and a 144 Hz monitor.
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
/// Line width of the newest waveform, and how much wider each older one gets (pixels).
const STROKE: f32 = 1.5;
const STROKE_GROWTH: f32 = 0.6;
/// How much of its brightness a waveform keeps each frame it ages.
const FADE: f32 = 0.7;
/// Gap kept between the loudest peaks and the band's top and bottom edges (pixels).
const MARGIN: f32 = 2.0;

/// Draws the blur scope. Redraws itself every frame while music plays.
pub struct VisualizerPanel {
	state: Entity<AppState>,
	/// The last few waveforms, newest at the back.
	history: VecDeque<Vec<f32>>,
	/// When the newest waveform was taken.
	last_frame: Option<Instant>,
}

impl VisualizerPanel {
	/// Create the panel. It redraws when the app state changes (e.g. play is pressed).
	pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
		cx.observe(&state, |_, _, cx| cx.notify()).detach();
		Self {
			state,
			history: VecDeque::with_capacity(TRAIL_LEN),
			last_frame: None,
		}
	}

	/// Add a waveform as the newest, dropping the oldest once the trail is full.
	fn push(&mut self, wave: Vec<f32>) {
		if self.history.len() == TRAIL_LEN {
			self.history.pop_front();
		}
		self.history.push_back(wave);
	}

	/// True when nothing is left to fade out (every remembered waveform is a flat line).
	fn is_settled(&self) -> bool {
		self.history
			.iter()
			.all(|wave| wave.iter().all(|&s| s == 0.0))
	}

	/// Take a new waveform if one is due. Returns whether to keep animating.
	fn advance(&mut self, cx: &Context<Self>) -> bool {
		let state = self.state.read(cx);
		let playing = state.transport == Transport::Playing;
		if !playing && self.is_settled() {
			self.last_frame = None;
			return false;
		}
		let due = self
			.last_frame
			.is_none_or(|t| t.elapsed() >= FRAME_INTERVAL);
		if due {
			let mut wave = vec![0.0; SAMPLES];
			// Paused or stopped: flat lines are added instead, so the trail fades away.
			if playing && let Some(scope) = state.scope() {
				scope.snapshot(&mut wave);
			}
			self.last_frame = Some(Instant::now());
			self.push(wave);
		}
		true
	}
}

impl Render for VisualizerPanel {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		if self.advance(cx) {
			// Draw again on the next display frame.
			window.request_animation_frame();
		}
		let theme = cx.theme();
		let colour = theme.primary;
		let shown = waves_shown(self.state.read(cx).settings.visualizer_preset);
		// The canvas paints later, after this function returns, so it gets its own copy of
		// the newest `shown` waveforms.
		let skip = self.history.len().saturating_sub(shown);
		let waves: Vec<Vec<f32>> = self.history.iter().skip(skip).cloned().collect();

		div().size_full().bg(theme.sidebar).child(
			canvas(
				|_, _, _| {},
				move |bounds, _, window, _| paint_trail(bounds, &waves, colour, window),
			)
			.size_full(),
		)
	}
}

/// How many of the remembered waveforms `preset` draws: the whole trail for the blur scope,
/// only the newest for the plain oscilloscope.
fn waves_shown(preset: VisualizerPreset) -> usize {
	match preset {
		VisualizerPreset::BlurScope => TRAIL_LEN,
		VisualizerPreset::Oscilloscope => 1,
	}
}

/// Draw the waveforms oldest first, so the newest ends up on top.
fn paint_trail(bounds: Bounds<Pixels>, waves: &[Vec<f32>], colour: Hsla, window: &mut Window) {
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	let newest = waves.len().saturating_sub(1);
	for (i, wave) in waves.iter().enumerate() {
		let (alpha, stroke) = trail_style(newest - i);
		let mut path = PathBuilder::stroke(px(stroke));
		for (j, (x, y)) in waveform_points(wave, width, height).into_iter().enumerate() {
			let p = point(bounds.origin.x + px(x), bounds.origin.y + px(y));
			if j == 0 {
				path.move_to(p);
			} else {
				path.line_to(p);
			}
		}
		// Building only fails for a degenerate path (e.g. a zero-size band); skip it then.
		if let Ok(path) = path.build() {
			window.paint_path(path, colour.opacity(alpha));
		}
	}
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

/// Brightness (0–1) and line width for a waveform `age` frames old (0 = newest).
fn trail_style(age: usize) -> (f32, f32) {
	let alpha = FADE.powi(age as i32);
	let stroke = STROKE + STROKE_GROWTH * age as f32;
	(alpha, stroke)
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
	fn blur_scope_draws_the_trail_and_oscilloscope_only_the_newest() {
		assert_eq!(waves_shown(VisualizerPreset::BlurScope), TRAIL_LEN);
		assert_eq!(waves_shown(VisualizerPreset::Oscilloscope), 1);
	}

	#[test]
	fn older_waveforms_are_fainter_and_thicker() {
		assert_eq!(trail_style(0), (1.0, STROKE));
		for age in 1..TRAIL_LEN {
			let (older_alpha, older_stroke) = trail_style(age);
			let (newer_alpha, newer_stroke) = trail_style(age - 1);
			assert!(older_alpha < newer_alpha);
			assert!(older_stroke > newer_stroke);
		}
	}
}
