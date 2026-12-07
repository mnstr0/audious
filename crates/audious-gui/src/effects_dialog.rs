//! The Effects popup (Output → Effects…): playback effects such as skipping silence,
//! crossfade, background music and soft clipping. It is its own popup, separate from Settings.
//!
//! Changes apply straight away and are saved with the rest of the settings on exit.

use audious_core::extra_stereo::{DEFAULT_INTENSITY, MAX_INTENSITY};
use gpui::{App, AppContext, Entity, IntoElement, ParentElement, Styled, Window, div, px};

use crate::state::AppState;
use crate::ui::setting::{
	NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use crate::ui::slider::{Slider, SliderEvent, SliderState};
use crate::ui::{ActiveTheme, WindowExt, h_flex};

/// Width of the popup, in pixels.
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
	window.open_dialog(cx, move |dialog, _, _| {
		dialog
			.title("Effects")
			.w(px(DIALOG_WIDTH))
			.max_w(px(DIALOG_WIDTH))
			.child(
				div()
					.w_full()
					.h(px(CONTENT_HEIGHT))
					.child(body(&state, &intensity)),
			)
	});
}

/// Creates the extra stereo intensity slider, set to the saved value, and connects it to the app
/// state so moving it changes the sound.
fn new_intensity_slider(state: &Entity<AppState>, cx: &mut App) -> Entity<SliderState> {
	let saved = intensity_in_range(state.read(cx).settings.extra_stereo_intensity);
	let slider = cx.new(|_| {
		SliderState::new()
			.min(0.0)
			.max(MAX_INTENSITY)
			.step(INTENSITY_STEP)
			.wheel_step(INTENSITY_STEP)
			.default_value(saved)
	});
	let state = state.clone();
	// The subscription ends by itself when the slider is dropped along with the popup.
	cx.subscribe(&slider, move |_, event: &SliderEvent, cx| {
		let (SliderEvent::Change(value) | SliderEvent::Release(value)) = *event;
		update_state(&state, cx, |s| s.set_extra_stereo_intensity(value));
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
		value.clamp(0.0, MAX_INTENSITY)
	} else {
		DEFAULT_INTENSITY
	}
}

/// The popup's content: one group holding every effect.
fn body(state: &Entity<AppState>, intensity: &Entity<SliderState>) -> impl IntoElement + use<> {
	Settings::new("audious-effects").page(
		SettingPage::new("Playback effects").hide_heading().group(
			SettingGroup::new()
				.item(skip_silence_item(state))
				.item(crossfade_item(state))
				.item(crossfade_seconds_item(state))
				.item(background_music_item(state))
				.item(soft_clipping_item(state))
				.item(extra_stereo_item(state))
				.item(extra_stereo_intensity_item(state, intensity)),
		),
	)
}

/// Changes the app state and redraws.
fn update_state(state: &Entity<AppState>, cx: &mut App, f: impl FnOnce(&mut AppState)) {
	state.update(cx, |s, cx| {
		f(s);
		cx.notify();
	});
}

fn skip_silence_item(state: &Entity<AppState>) -> SettingItem {
	let (read, write) = (state.clone(), state.clone());
	SettingItem::new(
		"Skip silence",
		SettingField::switch(
			move |cx| read.read(cx).settings.skip_silence,
			move |on, cx| update_state(&write, cx, |s| s.set_skip_silence(on)),
		),
	)
	.description(
		"Skips the quiet stretch at the start and end of each track, so there is no dead air \
		 between songs. Quiet passages inside a track are kept.",
	)
}

fn crossfade_item(state: &Entity<AppState>) -> SettingItem {
	let (read, write) = (state.clone(), state.clone());
	SettingItem::new(
		"Crossfade",
		SettingField::switch(
			move |cx| read.read(cx).settings.crossfade,
			move |on, cx| update_state(&write, cx, |s| s.set_crossfade(on)),
		),
	)
	.description(
		"When a track ends, fades it out while the next one fades in. Skipping to another \
		 track changes at once. Before a track at a different sample rate there is a short \
		 pause in the fade while the output switches over. Playback isn't bit-perfect during \
		 a fade.",
	)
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
				update_state(&write, cx, |s| s.set_crossfade_seconds(seconds))
			},
		),
	)
	.description("How long the two tracks overlap.")
}

fn background_music_item(state: &Entity<AppState>) -> SettingItem {
	let (read, write) = (state.clone(), state.clone());
	SettingItem::new(
		"Background music",
		SettingField::switch(
			move |cx| read.read(cx).settings.background_music,
			move |on, cx| update_state(&write, cx, |s| s.set_background_music(on)),
		),
	)
	.description(
		"Keeps the volume even, within each track and from one track to the next: quiet \
		 passages are turned up and loud ones down. Good for music in the background. \
		 Playback isn't bit-perfect while it is on.",
	)
}

fn soft_clipping_item(state: &Entity<AppState>) -> SettingItem {
	let (read, write) = (state.clone(), state.clone());
	SettingItem::new(
		"Soft clipping",
		SettingField::switch(
			move |cx| read.read(cx).settings.soft_clipping,
			move |on, cx| update_state(&write, cx, |s| s.set_soft_clipping(on)),
		),
	)
	.description(
		"Rounds off the loudest peaks instead of cutting them off flat, so equalizer boosts \
		 and loud recordings don't crackle. Quieter sound is left alone. Playback isn't \
		 bit-perfect while it is on.",
	)
}

fn extra_stereo_item(state: &Entity<AppState>) -> SettingItem {
	let (read, write) = (state.clone(), state.clone());
	SettingItem::new(
		"Extra stereo",
		SettingField::switch(
			move |cx| read.read(cx).settings.extra_stereo,
			move |on, cx| update_state(&write, cx, |s| s.set_extra_stereo(on)),
		),
	)
	.description(
		"Widens the stereo image by pushing the left and right channels further apart, like \
		 Audacious's Extra Stereo. Only affects stereo music. Playback isn't bit-perfect \
		 while it is on.",
	)
}

fn extra_stereo_intensity_item(
	state: &Entity<AppState>,
	intensity: &Entity<SliderState>,
) -> SettingItem {
	let (state, intensity) = (state.clone(), intensity.clone());
	SettingItem::new(
		"Extra stereo intensity",
		SettingField::render(move |_, cx| {
			// Dimmed (and ignoring the mouse) while the effect is off.
			let on = state.read(cx).settings.extra_stereo;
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
						.w(px(INTENSITY_READOUT_WIDTH))
						.text_sm()
						.text_color(readout)
						.child(intensity_label(value)),
				)
				.child(
					div()
						.w(px(INTENSITY_SLIDER_WIDTH))
						.child(Slider::new(&intensity).disabled(!on)),
				)
		}),
	)
	.description("1 changes nothing, higher is wider and 0 is mono.")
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
		assert_eq!(intensity_in_range(-1.0), 0.0);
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
