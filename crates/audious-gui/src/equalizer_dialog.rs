//! The Equalizer popup (Output → Equalizer…): an on/off switch, a preset menu, a preamp and
//! one upright slider per band, like the front of a hardware graphic equalizer.
//!
//! Changes apply straight away and are saved with the rest of the settings on exit. The sound
//! itself is changed by the engine (see `audious_core::equalizer`); this file only shows and
//! edits the settings.

use std::rc::Rc;

use audious_core::equalizer::{
	BAND_COUNT, BAND_FREQUENCIES, MAX_GAIN_DB, PRESETS, matching_preset,
};
use gpui::{
	App, AppContext, Corner, Entity, IntoElement, ParentElement, SharedString, Styled,
	Subscription, Window, div, px,
};

use crate::state::{AppState, engine_equalizer};
use crate::ui::button::Button;
use crate::ui::menu::PopupMenuItem;
use crate::ui::slider::{Slider, SliderEvent, SliderState};
use crate::ui::{ActiveTheme, IconName, Switch, WindowExt, h_flex, v_flex};

/// Width of the popup, in pixels.
const DIALOG_WIDTH: f32 = 620.0;
/// Height of each band's slider, in pixels.
const SLIDER_HEIGHT: f32 = 180.0;
/// Narrowest a slider column (slider plus its labels) gets, in pixels. Columns with a longer
/// name ("Preamp") grow to fit it.
const COLUMN_WIDTH: f32 = 40.0;
/// Sliders move in steps of this many dB.
const STEP_DB: f32 = 1.0;
/// Name shown in the preset menu when the bands don't match any preset.
const CUSTOM_PRESET: &str = "Custom";

/// Everything the popup's buttons and sliders need. Shared (`Rc`) between the closures that
/// draw the popup and handle its clicks.
struct Controls {
	state: Entity<AppState>,
	preamp: Entity<SliderState>,
	bands: Vec<Entity<SliderState>>,
	/// Keeps the sliders connected to the app state. A `Subscription` stops listening when it
	/// is dropped, which happens when the popup closes and drops these controls.
	_subscriptions: Vec<Subscription>,
}

/// Opens the Equalizer popup over `window`. Esc, the × or a click outside closes it.
pub fn open(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
	let controls = Rc::new(new_controls(state, cx));
	window.open_dialog(cx, move |dialog, _, cx| {
		dialog
			.title("Equalizer")
			.w(px(DIALOG_WIDTH))
			.max_w(px(DIALOG_WIDTH))
			.child(body(&controls, cx))
	});
}

/// Creates one slider for the preamp and one per band, set to the saved values, and connects
/// each to the app state so moving it changes the sound.
fn new_controls(state: Entity<AppState>, cx: &mut App) -> Controls {
	let saved = engine_equalizer(&state.read(cx).settings);

	let preamp = new_slider(saved.preamp_db, cx);
	let preamp_state = state.clone();
	let mut subscriptions = vec![cx.subscribe(&preamp, move |_, event: &SliderEvent, cx| {
		let db = slider_value(event);
		preamp_state.update(cx, |s, cx| {
			s.set_equalizer_preamp(db);
			cx.notify();
		});
	})];

	let mut bands = Vec::with_capacity(BAND_COUNT);
	for (band, &gain) in saved.gains_db.iter().enumerate() {
		let slider = new_slider(gain, cx);
		let band_state = state.clone();
		subscriptions.push(cx.subscribe(&slider, move |_, event: &SliderEvent, cx| {
			let db = slider_value(event);
			band_state.update(cx, |s, cx| {
				s.set_equalizer_band(band, db);
				cx.notify();
			});
		}));
		bands.push(slider);
	}

	Controls {
		state,
		preamp,
		bands,
		_subscriptions: subscriptions,
	}
}

/// An upright slider from -12 to +12 dB, starting at `db`.
fn new_slider(db: f32, cx: &mut App) -> Entity<SliderState> {
	cx.new(|_| {
		SliderState::new()
			.vertical()
			.min(-MAX_GAIN_DB)
			.max(MAX_GAIN_DB)
			.step(STEP_DB)
			.wheel_step(STEP_DB)
			.default_value(db)
	})
}

/// The value a slider reports, whether it is still being dragged or was just released.
fn slider_value(event: &SliderEvent) -> f32 {
	match event {
		SliderEvent::Change(v) | SliderEvent::Release(v) => *v,
	}
}

/// Everything inside the popup: the controls row on top, the sliders below.
fn body(controls: &Rc<Controls>, cx: &App) -> impl IntoElement + use<> {
	v_flex()
		.gap_4()
		.child(top_row(controls, cx))
		.child(slider_row(controls, cx))
}

/// The on/off switch on the left; the preset menu and Reset button on the right.
fn top_row(controls: &Rc<Controls>, cx: &App) -> impl IntoElement + use<> {
	let eq = engine_equalizer(&controls.state.read(cx).settings);
	let switch_state = controls.state.clone();
	let reset = controls.clone();
	h_flex()
		.justify_between()
		.child(
			h_flex()
				.gap_2()
				.child(
					Switch::new("equalizer-enabled")
						.checked(eq.enabled)
						.on_click(move |on, _, cx| {
							switch_state.update(cx, |s, cx| {
								s.set_equalizer(on);
								cx.notify();
							})
						}),
				)
				.child(div().text_sm().child("Enabled")),
		)
		.child(
			h_flex()
				.gap_2()
				.child(div().text_sm().child("Preset"))
				.child(preset_menu(controls, &eq.gains_db))
				.child(
					Button::new("equalizer-reset")
						.label("Reset")
						.outline()
						.small()
						.tooltip("Set the preamp and every band back to 0 dB")
						.on_click(move |_, _, cx| reset_all(&reset, cx)),
				),
		)
}

/// A button showing the current preset's name that opens the list of presets.
fn preset_menu(controls: &Rc<Controls>, gains_db: &[f32; BAND_COUNT]) -> impl IntoElement {
	let current = preset_name(gains_db);
	let controls = controls.clone();
	Button::new("equalizer-preset")
		.label(current)
		.trailing_icon(IconName::ChevronDown)
		.outline()
		.small()
		.dropdown_menu_with_anchor(Corner::TopRight, move |menu, _, _| {
			PRESETS.iter().fold(menu, |menu, preset| {
				let controls = controls.clone();
				menu.item(
					PopupMenuItem::new(preset.name)
						.checked(preset.name == current)
						.on_click(move |_, cx| apply_gains(&controls, preset.gains_db, cx)),
				)
			})
		})
}

/// The name to show for `gains_db`: the matching preset, or "Custom" if none matches.
fn preset_name(gains_db: &[f32; BAND_COUNT]) -> &'static str {
	matching_preset(gains_db).map_or(CUSTOM_PRESET, |p| p.name)
}

/// Set every band to `gains_db` (a preset was picked), in the app state and on the sliders.
fn apply_gains(controls: &Controls, gains_db: [f32; BAND_COUNT], cx: &mut App) {
	controls.state.update(cx, |s, cx| {
		s.set_equalizer_gains(gains_db);
		cx.notify();
	});
	for (slider, &db) in controls.bands.iter().zip(gains_db.iter()) {
		slider.update(cx, |s, cx| s.set_value(db, cx));
	}
}

/// Put the preamp and every band back to 0 dB. Leaves the on/off switch as it is.
fn reset_all(controls: &Controls, cx: &mut App) {
	controls.state.update(cx, |s, cx| {
		s.reset_equalizer();
		cx.notify();
	});
	controls.preamp.update(cx, |s, cx| s.set_value(0.0, cx));
	for slider in &controls.bands {
		slider.update(cx, |s, cx| s.set_value(0.0, cx));
	}
}

/// The dB scale on the left, the preamp, then one column per band.
fn slider_row(controls: &Rc<Controls>, cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	let eq = engine_equalizer(&controls.state.read(cx).settings);
	let bands = controls
		.bands
		.iter()
		.zip(eq.gains_db.iter().zip(BAND_FREQUENCIES.iter()))
		.map(|(slider, (&db, &freq))| slider_column(slider, db, band_label(freq), cx));
	h_flex()
		.justify_center()
		.gap_1()
		.child(scale(cx))
		.child(slider_column(
			&controls.preamp,
			eq.preamp_db,
			"Preamp".into(),
			cx,
		))
		// A thin line between the preamp and the bands.
		.child(div().mx_2().w(px(1.)).h(px(SLIDER_HEIGHT)).bg(theme.border))
		.children(bands)
}

/// The labels beside the sliders: +12 dB at the top, 0 in the middle, −12 dB at the bottom.
/// Padded top and bottom by the height of a column's value and name labels, so it lines up
/// with the sliders themselves.
fn scale(cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	v_flex()
		.h(px(SLIDER_HEIGHT))
		.my(px(24.))
		.mr_1()
		.justify_between()
		.items_end()
		.text_xs()
		.text_color(theme.muted_foreground)
		.child(format!("{} dB", gain_label(MAX_GAIN_DB)))
		.child("0")
		.child(format!("{} dB", gain_label(-MAX_GAIN_DB)))
}

/// One slider with its current value above it and its name below.
fn slider_column(
	slider: &Entity<SliderState>,
	db: f32,
	name: SharedString,
	cx: &App,
) -> impl IntoElement + use<> {
	let theme = cx.theme();
	v_flex()
		.min_w(px(COLUMN_WIDTH))
		.items_center()
		.gap_1()
		.child(
			div()
				.h(px(20.))
				.text_xs()
				.font_family(theme.mono_font_family.clone())
				.child(gain_label(db)),
		)
		.child(div().h(px(SLIDER_HEIGHT)).child(Slider::new(slider)))
		.child(
			div()
				.h(px(20.))
				.text_xs()
				.text_color(theme.muted_foreground)
				.child(name),
		)
}

/// A band's frequency as a short label: `31`, `500`, `1k`, `16k`.
fn band_label(freq: f32) -> SharedString {
	if freq >= 1_000.0 {
		format!("{}k", freq / 1_000.0).into()
	} else {
		format!("{freq}").into()
	}
}

/// A gain in dB as a short label: `+3`, `0`, `−4.5`. Uses a real minus sign, which lines up
/// with the plus sign better than a hyphen.
fn gain_label(db: f32) -> String {
	let number = if db.fract() == 0.0 {
		format!("{}", db.abs())
	} else {
		format!("{:.1}", db.abs())
	};
	if db > 0.0 {
		format!("+{number}")
	} else if db < 0.0 {
		format!("\u{2212}{number}")
	} else {
		"0".to_string()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn band_labels_are_short() {
		assert_eq!(band_label(31.0), "31");
		assert_eq!(band_label(500.0), "500");
		assert_eq!(band_label(1_000.0), "1k");
		assert_eq!(band_label(16_000.0), "16k");
	}

	#[test]
	fn gain_labels_have_a_sign() {
		assert_eq!(gain_label(3.0), "+3");
		assert_eq!(gain_label(0.0), "0");
		assert_eq!(gain_label(-0.0), "0");
		assert_eq!(gain_label(-12.0), "\u{2212}12");
		assert_eq!(gain_label(-4.5), "\u{2212}4.5");
	}

	#[test]
	fn unmatched_gains_are_custom() {
		assert_eq!(preset_name(&[0.0; BAND_COUNT]), "Flat");
		let mut gains = [0.0; BAND_COUNT];
		gains[3] = 2.0;
		assert_eq!(preset_name(&gains), CUSTOM_PRESET);
	}

	#[test]
	fn the_slider_reports_its_value_either_way() {
		assert_eq!(slider_value(&SliderEvent::Change(3.0)), 3.0);
		assert_eq!(slider_value(&SliderEvent::Release(-2.0)), -2.0);
	}
}
