//! The Effects popup (Output → Effects…): playback effects such as skipping silence,
//! crossfade, background music and soft clipping. It is its own popup, separate from Settings.
//!
//! Changes apply straight away and are saved with the rest of the settings on exit.

use gpui::{App, Entity, IntoElement, ParentElement, Styled, Window, div, px};

use crate::state::AppState;
use crate::ui::WindowExt;
use crate::ui::setting::{
	NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};

/// Width of the popup, in pixels.
const DIALOG_WIDTH: f32 = 560.0;
/// Height of the popup's content, in pixels.
const CONTENT_HEIGHT: f32 = 510.0;

/// Shortest and longest crossfade the length field allows, in seconds.
const CROSSFADE_SECONDS: NumberFieldOptions = NumberFieldOptions {
	min: 1.0,
	max: 12.0,
	step: 1.0,
};

/// Opens the Effects popup over `window`. Esc, the × or a click outside closes it.
pub fn open(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
	window.open_dialog(cx, move |dialog, _, _| {
		dialog
			.w(px(DIALOG_WIDTH))
			.max_w(px(DIALOG_WIDTH))
			.child(div().w_full().h(px(CONTENT_HEIGHT)).child(body(&state)))
	});
}

/// The popup's content: one group holding every effect.
fn body(state: &Entity<AppState>) -> impl IntoElement + use<> {
	Settings::new("audios-effects").page(
		SettingPage::new("Playback effects").group(
			SettingGroup::new()
				.item(skip_silence_item(state))
				.item(crossfade_item(state))
				.item(crossfade_seconds_item(state))
				.item(background_music_item(state))
				.item(soft_clipping_item(state)),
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
	fn crossfade_lengths_are_whole_seconds_within_range() {
		assert_eq!(crossfade_seconds(4.4), 4);
		assert_eq!(crossfade_seconds(4.6), 5);
		assert_eq!(crossfade_seconds(0.0), 1);
		assert_eq!(crossfade_seconds(99.0), 12);
		assert_eq!(crossfade_seconds(f64::NAN), 1);
	}
}
