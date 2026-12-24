//! The Effects popup (Output → Effects…): playback effects such as skipping silence,
//! crossfade, background music and the limiter. It is its own popup, separate from Settings.
//!
//! Changes apply straight away and are saved with the rest of the settings on exit.

use audious_core::extra_stereo::{DEFAULT_INTENSITY, MAX_INTENSITY, MIN_INTENSITY};
use gpui::{App, AppContext, Entity, IntoElement, ParentElement, Styled, Window, div};

use crate::state::AppState;
use crate::state_update::update_state;
use crate::ui::setting::{
	NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use crate::ui::slider::{Slider, SliderEvent, SliderState};
use crate::ui::{ActiveTheme, WindowExt, h_flex, rems_from_px, scaled_px};

/// Width of the popup, in pixels at normal size (this and the sizes below grow with
/// Magnification).
const DIALOG_WIDTH: f32 = 560.0;
/// Height of the popup's content, in pixels.
const CONTENT_HEIGHT: f32 = 660.0;
/// Width of the extra stereo intensity slider, in pixels.
const INTENSITY_SLIDER_WIDTH: f32 = 180.0;
/// Width of the number shown beside the intensity slider, in pixels.
const INTENSITY_READOUT_WIDTH: f32 = 28.0;
/// The intensity slider moves in steps of this much.
const INTENSITY_STEP: f32 = 0.1;

/// Shortest and longest crossfade the length field allows, in seconds.
const CROSSFADE_SECONDS: NumberFieldOptions = NumberFieldOptions {
	min: 1.0,
	max: 12.0,
	step: 1.0,
};

/// Opens the Effects popup over `window`. Esc, the × or a click outside closes it.
pub fn open(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
	let intensity = new_intensity_slider(&state, cx);
	window.open_dialog(cx, move |dialog, window, cx| {
		dialog
			.title("Effects")
			.w(scaled_px(DIALOG_WIDTH, window))
			.max_w(scaled_px(DIALOG_WIDTH, window))
			.child(
				div()
					.w_full()
					.h(rems_from_px(CONTENT_HEIGHT))
					.child(body(&state, &intensity, cx)),
			)
	});
}

/// Creates the extra stereo intensity slider, set to the saved value, and connects it to the app
/// state so moving it changes the sound.
fn new_intensity_slider(state: &Entity<AppState>, cx: &mut App) -> Entity<SliderState> {
	let saved = intensity_in_range(state.read(cx).settings.extra_stereo_intensity);
	let slider = cx.new(|_| {
		SliderState::new()
			.min(MIN_INTENSITY)
			.max(MAX_INTENSITY)
			.step(INTENSITY_STEP)
			.wheel_step(INTENSITY_STEP)
			.default_value(saved)
	});
	let state = state.clone();
	// The subscription ends by itself when the slider is dropped along with the popup.
	cx.subscribe(&slider, move |_, event: &SliderEvent, cx| {
		let (SliderEvent::Change(value) | SliderEvent::Release(value)) = *event;
		update_state(&state, cx, |s| {
			s.update_settings(|settings| settings.extra_stereo_intensity = value)
		});
	})
	.detach();
	slider
}

/// The intensity as shown beside the slider: one decimal place, e.g. `2.5`.
fn intensity_label(value: f32) -> String {
	format!("{value:.1}")
}

/// A saved intensity limited to what the slider can show (a hand-edited settings file could
/// hold anything, including NaN).
fn intensity_in_range(value: f32) -> f32 {
	if value.is_finite() {
		value.clamp(MIN_INTENSITY, MAX_INTENSITY)
	} else {
		DEFAULT_INTENSITY
	}
}

/// The popup's content: one group holding every effect.
fn body(
	state: &Entity<AppState>,
	intensity: &Entity<SliderState>,
	cx: &App,
) -> impl IntoElement + use<> {
	// Mono makes extra stereo pointless, so its rows are switched off while mono is on.
	let mono = state.read(cx).settings.mono;
	let extra_stereo = state.read(cx).settings.extra_stereo;
	Settings::new("audious-effects").page(
		SettingPage::new("Playback effects").hide_heading().group(
			SettingGroup::new()
				.item(switch_item(
					state,
					"Skip silence",
					"Skips the quiet stretch at the start and end of each track, so there is no \
					 dead air between songs. Quiet passages inside a track are kept.",
					|settings| settings.skip_silence,
					|settings, on| settings.skip_silence = on,
				))
				.item(switch_item(
					state,
					"Crossfade",
					"When a track ends, fades it out while the next one fades in. Skipping to \
					 another track changes at once. Before a track at a different sample rate \
					 there is a short pause in the fade while the output switches over. Playback \
					 isn't bit-perfect during a fade.",
					|settings| settings.crossfade,
					|settings, on| settings.crossfade = on,
				))
				.item(crossfade_seconds_item(state))
				.item(switch_item(
					state,
					"Background music",
					"Keeps the volume even, within each track and from one track to the next: \
					 quiet passages are turned up and loud ones down. Good for music in the \
					 background. Playback isn't bit-perfect while it is on.",
					|settings| settings.background_music,
					|settings, on| settings.background_music = on,
				))
				.item(switch_item(
					state,
					"Limiter",
					"Turns the volume down for a moment when a peak is too loud, instead of cutting \
					 it off flat, so equalizer boosts and loud recordings don't crackle. Music \
					 that fits is left alone. \
					 Playback isn't bit-perfect while it is on.",
					|settings| settings.limiter,
					|settings, on| settings.limiter = on,
				))
				.item(
					switch_item(
						state,
						"Extra stereo",
						"Widens the stereo image by pushing the left and right channels further apart, \
					 like Audacious's Extra Stereo. Set how wide with the intensity below. If \
					 loud music crackles, turn on the limiter. Only affects stereo music. Playback isn't \
					 bit-perfect while it is on.",
						|settings| settings.extra_stereo,
						|settings, on| settings.extra_stereo = on,
					)
					.disabled(mono),
				)
				.item(
					// Off too while the effect itself is off, so Left/Right can't change it either.
					extra_stereo_intensity_item(state, intensity).disabled(mono || !extra_stereo),
				)
				.item(switch_item(
					state,
					"Mono",
					"Plays the same sound on both channels, mixing left and right together. Only \
					 affects stereo music. Playback isn't bit-perfect while it is on.",
					|settings| settings.mono,
					|settings, on| settings.mono = on,
				)),
		),
	)
}

/// A row with an on/off switch for one setting. `get` reads the setting and `set` changes it;
/// both are plain functions (`fn` pointers), e.g. `|settings| settings.crossfade`.
fn switch_item(
	state: &Entity<AppState>,
	title: &'static str,
	description: &'static str,
	get: fn(&audious_library::Settings) -> bool,
	set: fn(&mut audious_library::Settings, bool),
) -> SettingItem {
	let (read, write) = (state.clone(), state.clone());
	SettingItem::new(
		title,
		SettingField::switch(
			move |cx| get(&read.read(cx).settings),
			move |on, cx| {
				update_state(&write, cx, |s| {
					s.update_settings(|settings| set(settings, on))
				})
			},
		),
	)
	.description(description)
}

fn crossfade_seconds_item(state: &Entity<AppState>) -> SettingItem {
	let (read, write) = (state.clone(), state.clone());
	SettingItem::new(
		"Crossfade length (s)",
		SettingField::number_input(
			CROSSFADE_SECONDS,
			move |cx| f64::from(read.read(cx).settings.crossfade_seconds),
			move |seconds, cx| {
				let seconds = crossfade_seconds(seconds);
				update_state(&write, cx, |s| {
					s.update_settings(|settings| settings.crossfade_seconds = seconds)
				})
			},
		),
	)
	.description("How long the two tracks overlap.")
}

fn extra_stereo_intensity_item(
	state: &Entity<AppState>,
	intensity: &Entity<SliderState>,
) -> SettingItem {
	let (state, intensity) = (state.clone(), intensity.clone());
	let slider = intensity.clone();
	SettingItem::new(
		"Extra stereo intensity",
		SettingField::render(move |_, cx| {
			// Dimmed (and ignoring the mouse) while the effect is off or mono is on.
			let settings = &state.read(cx).settings;
			let on = settings.extra_stereo && !settings.mono;
			let value = intensity.read(cx).value();
			let theme = cx.theme();
			let readout = if on {
				theme.foreground
			} else {
				theme.muted_foreground
			};
			h_flex()
				.gap_3()
				.items_center()
				.child(
					div()
						.w(rems_from_px(INTENSITY_READOUT_WIDTH))
						.text_sm()
						.text_color(readout)
						.child(intensity_label(value)),
				)
				.child(
					div()
						.w(rems_from_px(INTENSITY_SLIDER_WIDTH))
						.child(Slider::new(&intensity).disabled(!on)),
				)
		}),
	)
	.description("From 1 (no change) to 5 (widest).")
	// Left and Right nudge the slider when the row has keyboard focus.
	.on_step(move |up, cx| slider.update(cx, |slider, cx| slider.nudge(up, cx)))
}

/// A crossfade length from the number field: whole seconds within the field's range.
fn crossfade_seconds(value: f64) -> u32 {
	if !value.is_finite() {
		return CROSSFADE_SECONDS.min as u32;
	}
	value
		.round()
		.clamp(CROSSFADE_SECONDS.min, CROSSFADE_SECONDS.max) as u32
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn intensity_is_shown_with_one_decimal() {
		assert_eq!(intensity_label(0.0), "0.0");
		assert_eq!(intensity_label(1.0), "1.0");
		assert_eq!(intensity_label(2.5), "2.5");
		assert_eq!(intensity_label(0.1 + 0.2), "0.3");
	}

	#[test]
	fn saved_intensity_is_kept_within_the_slider_range() {
		assert_eq!(intensity_in_range(3.5), 3.5);
		assert_eq!(intensity_in_range(-1.0), MIN_INTENSITY);
		assert_eq!(intensity_in_range(99.0), MAX_INTENSITY);
		assert_eq!(intensity_in_range(f32::NAN), DEFAULT_INTENSITY);
	}

	#[test]
	fn crossfade_lengths_are_whole_seconds_within_range() {
		assert_eq!(crossfade_seconds(4.4), 4);
		assert_eq!(crossfade_seconds(4.6), 5);
		assert_eq!(crossfade_seconds(0.0), 1);
		assert_eq!(crossfade_seconds(99.0), 12);
		assert_eq!(crossfade_seconds(f64::NAN), 1);
	}
}
