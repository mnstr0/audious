//! A glowing ring that briefly points out a control somewhere in the window ("Show me").
//!
//! Mark the control with [`spotlight_anchor`], then call `window.spotlight(name, cx)` (from
//! [`super::WindowExt`]). The overlay draws the ring above everything, the dimmed backdrop of
//! an open dialog included, so it can point at the window behind a dialog.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{App, Bounds, Global, IntoElement, Pixels, Styled, canvas};

/// How long the ring shows, from fading in to fading out.
pub const SPOTLIGHT_DURATION: Duration = Duration::from_millis(2500);
/// How far the ring sits outside the control, in pixels.
pub const SPOTLIGHT_PADDING: f32 = 3.0;
/// How many times the ring pulses while it shows.
const SPOTLIGHT_PULSES: f32 = 2.0;
/// Share of the time spent fading in at the start (and fading out at the end).
const SPOTLIGHT_FADE: f32 = 0.1;
/// Lowest opacity between pulses.
const SPOTLIGHT_DIM: f32 = 0.45;

/// Where each marked control was last drawn, in window coordinates, by name. A *global* is a
/// value the app keeps once, readable from anywhere that has the app.
#[derive(Default)]
struct SpotlightTargets(HashMap<&'static str, Bounds<Pixels>>);

impl Global for SpotlightTargets {}

/// An invisible layer that remembers where its parent is drawn, so a spotlight can find it.
/// Add it as a child of the control's wrapper, which must be `.relative()`.
pub fn spotlight_anchor(name: &'static str) -> impl IntoElement {
	// A `canvas` is told its bounds every frame before painting; this one only records them.
	canvas(
		move |bounds, _, cx| {
			cx.default_global::<SpotlightTargets>()
				.0
				.insert(name, bounds);
		},
		|_, _, _, _| {},
	)
	.absolute()
	.size_full()
}

/// Where the control called `name` was last drawn, if it has been drawn at all.
pub fn target_bounds(name: &str, cx: &App) -> Option<Bounds<Pixels>> {
	cx.try_global::<SpotlightTargets>()?.0.get(name).copied()
}

/// The ring's opacity at `progress` (0.0 = just started, 1.0 = over): a quick fade in, a few
/// gentle pulses, then a fade out to invisible.
pub fn spotlight_opacity(progress: f32) -> f32 {
	let progress = progress.clamp(0.0, 1.0);
	// Fading in and out: a ramp that is 0 at both ends and 1 in the middle.
	let edges = (progress.min(1.0 - progress) / SPOTLIGHT_FADE).min(1.0);
	// Pulsing: a cosine wave between 1.0 and SPOTLIGHT_DIM, starting at full brightness.
	let wave = (progress * SPOTLIGHT_PULSES * std::f32::consts::TAU).cos();
	let pulse = SPOTLIGHT_DIM + (1.0 - SPOTLIGHT_DIM) * (wave + 1.0) / 2.0;
	edges * pulse
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ring_fades_in_pulses_and_fades_out() {
		assert_eq!(spotlight_opacity(0.0), 0.0, "starts invisible");
		assert_eq!(spotlight_opacity(1.0), 0.0, "ends invisible");
		// Once faded in, it is at full brightness at the top of a pulse...
		assert!((spotlight_opacity(0.5) - 1.0).abs() < 0.001);
		// ...and dims, but stays visible, between pulses.
		let between = spotlight_opacity(0.25);
		assert!((between - SPOTLIGHT_DIM).abs() < 0.001, "got {between}");
	}

	#[test]
	fn ring_opacity_stays_in_range() {
		for step in 0..=100 {
			let opacity = spotlight_opacity(step as f32 / 100.0);
			assert!(
				(0.0..=1.0).contains(&opacity),
				"got {opacity} at step {step}"
			);
		}
	}
}
