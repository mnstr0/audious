//! The Equalizer popup (Output → Equalizer…): an on/off switch, a switch that makes the preamp
//! follow the bands by itself, a preset menu, a preamp and one upright slider per band, like the
//! front of a hardware graphic equalizer.
//!
//! Changes apply straight away and are saved with the rest of the settings on exit. The sound
//! itself is changed by the engine (see `audious_core::equalizer`); this file only shows and
//! edits the settings.

use std::cell::Cell;
use std::rc::Rc;

use audious_core::equalizer::{
	BAND_COUNT, BAND_FREQUENCIES, MAX_GAIN_DB, PRESETS, matching_preset,
};
use gpui::{
	Anchor, App, AppContext, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
	ParentElement, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};

use crate::state::{AppState, engine_equalizer};
use crate::state_update::update_state;
use crate::ui::button::Button;
use crate::ui::menu::PopupMenuItem;
use crate::ui::setting::{Activate, Decrease, Increase, focus_frame};
use crate::ui::slider::{Slider, SliderEvent, SliderState};
use crate::ui::tooltip::Tooltip;
use crate::ui::{
	ActiveTheme, IconName, Switch, WindowExt, h_flex, rems_from_px, scaled_px, v_flex,
};

/// Width of the popup, in pixels at normal size (this and the sizes below grow with
/// Magnification).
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
/// The lines of the tooltip on the automatic preamp switch.
const AUTO_PREAMP_HELP: [&str; 2] = [
	"Lowers the volume just enough that boosted bands don't distort.",
	"Moving the Preamp slider yourself turns this off.",
];

/// The keyboard focus of each control, in Tab order. Each is a tab stop, so Tab and Shift+Tab
/// visit them in this order.
struct Focus {
	enabled: FocusHandle,
	auto_preamp: FocusHandle,
	preset: FocusHandle,
	reset: FocusHandle,
	preamp: FocusHandle,
	bands: Vec<FocusHandle>,
}

impl Focus {
	fn new(cx: &App) -> Self {
		let stop = || cx.focus_handle().tab_stop(true);
		Self {
			enabled: stop(),
			auto_preamp: stop(),
			preset: stop(),
			reset: stop(),
			preamp: stop(),
			bands: (0..BAND_COUNT).map(|_| stop()).collect(),
		}
	}
}

/// Everything the popup's buttons and sliders need. Shared (`Rc`) between the closures that
/// draw the popup and handle its clicks.
struct Controls {
	state: Entity<AppState>,
	preamp: Entity<SliderState>,
	bands: Vec<Entity<SliderState>>,
	focus: Focus,
	/// Set by Space or Enter on the preset row, to open the preset list.
	open_presets: Rc<Cell<bool>>,
	/// Keeps the sliders connected to the app state. A `Subscription` stops listening when it
	/// is dropped, which happens when the popup closes and drops these controls.
	_subscriptions: Vec<Subscription>,
}

/// Opens the Equalizer popup over `window`. Esc, the × or a click outside closes it.
pub fn open(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
	let controls = Rc::new(new_controls(state, cx));
	window.open_dialog(cx, move |dialog, window, cx| {
		dialog
			.title("Equalizer")
			.w(scaled_px(DIALOG_WIDTH, window))
			.max_w(scaled_px(DIALOG_WIDTH, window))
			.child(body(&controls, window, cx))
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
		update_state(&preamp_state, cx, |s| s.set_equalizer_preamp(db));
	})];

	let mut bands = Vec::with_capacity(BAND_COUNT);
	for (band, &gain) in saved.gains_db.iter().enumerate() {
		let slider = new_slider(gain, cx);
		let band_state = state.clone();
		let band_preamp = preamp.clone();
		subscriptions.push(cx.subscribe(&slider, move |_, event: &SliderEvent, cx| {
			let db = slider_value(event);
			update_state(&band_state, cx, |s| s.set_equalizer_band(band, db));
			show_preamp(&band_state, &band_preamp, cx);
		}));
		bands.push(slider);
	}

	Controls {
		state,
		preamp,
		bands,
		focus: Focus::new(cx),
		open_presets: Rc::new(Cell::new(false)),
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

/// Move the preamp's slider to the preamp in use, after something else changed it: an automatic
/// preamp follows the bands. The slider stops at its lowest mark; the number above it doesn't.
fn show_preamp(state: &Entity<AppState>, slider: &Entity<SliderState>, cx: &mut App) {
	let db = engine_equalizer(&state.read(cx).settings).preamp_db;
	slider.update(cx, |s, cx| s.set_value(db, cx));
}

/// Make the preamp follow the bands by itself, or stop doing so.
fn set_auto_preamp(controls: &Controls, on: bool, cx: &mut App) {
	update_state(&controls.state, cx, |s| s.set_equalizer_auto_preamp(on));
	show_preamp(&controls.state, &controls.preamp, cx);
}

/// The value a slider reports, whether it is still being dragged or was just released.
fn slider_value(event: &SliderEvent) -> f32 {
	match event {
		SliderEvent::Change(v) | SliderEvent::Release(v) => *v,
	}
}

/// Everything inside the popup: the controls row on top, the sliders below.
fn body(controls: &Rc<Controls>, window: &Window, cx: &App) -> impl IntoElement + use<> {
	v_flex()
		.gap_4()
		.child(top_row(controls, window, cx))
		.child(slider_row(controls, window, cx))
}

/// The on/off and automatic preamp switches on the left; the preset menu and Reset button on the
/// right.
fn top_row(controls: &Rc<Controls>, window: &Window, cx: &App) -> impl IntoElement + use<> {
	let eq = engine_equalizer(&controls.state.read(cx).settings);
	let focus = &controls.focus;
	let (switch_state, toggle_state) = (controls.state.clone(), controls.state.clone());
	let enabled = eq.enabled;
	let auto = controls.state.read(cx).settings.equalizer_auto_preamp();
	let (auto_switch, auto_toggle) = (controls.clone(), controls.clone());
	let reset = controls.clone();
	let reset_by_key = controls.clone();
	let open_presets = controls.open_presets.clone();
	h_flex()
		.justify_between()
		.child(
			h_flex()
				.gap_4()
				.child(
					focus_frame("equalizer-enabled-focus", &focus.enabled, false, window, cx)
						.on_action(move |_: &Activate, _, cx| {
							update_state(&toggle_state, cx, |s| {
								s.update_settings(|settings| settings.equalizer = !enabled)
							})
						})
						.flex()
						.items_center()
						.gap_2()
						.p_1()
						.child(Switch::new("equalizer-enabled").checked(enabled).on_click(
							move |on, _, cx| {
								update_state(&switch_state, cx, |s| {
									s.update_settings(|settings| settings.equalizer = on)
								})
							},
						))
						.child(div().text_sm().child("Enabled")),
				)
				.child(
					focus_frame(
						"equalizer-auto-preamp-focus",
						&focus.auto_preamp,
						false,
						window,
						cx,
					)
					.on_action(move |_: &Activate, _, cx| set_auto_preamp(&auto_toggle, !auto, cx))
					.tooltip(|window, cx| {
						Tooltip::element(|_, _| v_flex().children(AUTO_PREAMP_HELP))
							.build(window, cx)
					})
					.flex()
					.items_center()
					.gap_2()
					.p_1()
					.child(
						Switch::new("equalizer-auto-preamp")
							.checked(auto)
							.on_click(move |on, _, cx| set_auto_preamp(&auto_switch, on, cx)),
					)
					.child(div().text_sm().child("Automatic preamp")),
				),
		)
		.child(
			h_flex()
				.gap_2()
				.child(
					focus_frame("equalizer-preset-focus", &focus.preset, false, window, cx)
						.on_action(move |_: &Activate, window, _| {
							open_presets.set(true);
							window.refresh();
						})
						.flex()
						.items_center()
						.gap_2()
						.p_1()
						.child(div().text_sm().child("Preset"))
						.child(preset_menu(controls, &eq.gains_db)),
				)
				.child(
					focus_frame("equalizer-reset-focus", &focus.reset, false, window, cx)
						.on_action(move |_: &Activate, _, cx| reset_all(&reset_by_key, cx))
						.p_1()
						.child(
							Button::new("equalizer-reset")
								.label("Reset")
								.outline()
								.small()
								.tooltip("Set every band back to 0 dB, with an automatic preamp")
								.on_click(move |_, _, cx| reset_all(&reset, cx)),
						),
				),
		)
}

/// A button showing the current preset's name that opens the list of presets.
fn preset_menu(controls: &Rc<Controls>, gains_db: &[f32; BAND_COUNT]) -> impl IntoElement {
	let current = preset_name(gains_db);
	let open_request = controls.open_presets.clone();
	let controls = controls.clone();
	Button::new("equalizer-preset")
		.label(current)
		.trailing_icon(IconName::ChevronDown)
		.outline()
		.small()
		.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
			PRESETS.iter().fold(menu, |menu, preset| {
				let controls = controls.clone();
				menu.item(
					PopupMenuItem::new(preset.name)
						.checked(preset.name == current)
						.on_click(move |_, cx| apply_gains(&controls, preset.gains_db, cx)),
				)
			})
		})
		.open_request(open_request)
}

/// The name to show for `gains_db`: the matching preset, or "Custom" if none matches.
fn preset_name(gains_db: &[f32; BAND_COUNT]) -> &'static str {
	matching_preset(gains_db).map_or(CUSTOM_PRESET, |p| p.name)
}

/// Set every band to `gains_db` (a preset was picked), in the app state and on the sliders.
fn apply_gains(controls: &Controls, gains_db: [f32; BAND_COUNT], cx: &mut App) {
	update_state(&controls.state, cx, |s| s.set_equalizer_gains(gains_db));
	for (slider, &db) in controls.bands.iter().zip(gains_db.iter()) {
		slider.update(cx, |s, cx| s.set_value(db, cx));
	}
	show_preamp(&controls.state, &controls.preamp, cx);
}

/// Put every band back to 0 dB, with an automatic preamp. Leaves the on/off switch as it is.
fn reset_all(controls: &Controls, cx: &mut App) {
	update_state(&controls.state, cx, |s| s.reset_equalizer());
	show_preamp(&controls.state, &controls.preamp, cx);
	for slider in &controls.bands {
		slider.update(cx, |s, cx| s.set_value(0.0, cx));
	}
}

/// The dB scale on the left, the preamp, then one column per band.
fn slider_row(controls: &Rc<Controls>, window: &Window, cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	let eq = engine_equalizer(&controls.state.read(cx).settings);
	let bands = controls
		.bands
		.iter()
		.zip(eq.gains_db.iter().zip(BAND_FREQUENCIES.iter()))
		.enumerate()
		.map(|(band, (slider, (&db, &freq)))| {
			let focus = &controls.focus.bands[band];
			let id = ("equalizer-band-focus", band);
			slider_column(slider, db, band_label(freq), (id.into(), focus), window, cx)
		});
	h_flex()
		.justify_center()
		.gap_1()
		.child(scale(cx))
		.child(slider_column(
			&controls.preamp,
			eq.preamp_db,
			"Preamp".into(),
			("equalizer-preamp-focus".into(), &controls.focus.preamp),
			window,
			cx,
		))
		// A thin line between the preamp and the bands.
		.child(
			div()
				.mx_2()
				.w(px(1.))
				.h(rems_from_px(SLIDER_HEIGHT))
				.bg(theme.border),
		)
		.children(bands)
}

/// The labels beside the sliders: +12 dB at the top, 0 in the middle, −12 dB at the bottom.
/// Padded top and bottom by the height of a column's value and name labels, so it lines up
/// with the sliders themselves.
fn scale(cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	v_flex()
		.h(rems_from_px(SLIDER_HEIGHT))
		.my(rems_from_px(24.))
		.mr_1()
		.justify_between()
		.items_end()
		.text_xs()
		.text_color(theme.muted_foreground)
		.child(format!("{} dB", gain_label(MAX_GAIN_DB)))
		.child("0")
		.child(format!("{} dB", gain_label(-MAX_GAIN_DB)))
}

/// One slider with its current value above it and its name below. `focus` is its element id
/// and focus handle; with focus, Up and Down change the value.
fn slider_column(
	slider: &Entity<SliderState>,
	db: f32,
	name: SharedString,
	focus: (ElementId, &FocusHandle),
	window: &Window,
	cx: &App,
) -> impl IntoElement + use<> {
	let theme = cx.theme();
	let (up, down) = (slider.clone(), slider.clone());
	focus_frame(focus.0, focus.1, true, window, cx)
		.on_action(move |_: &Increase, _, cx| up.update(cx, |s, cx| s.nudge(true, cx)))
		.on_action(move |_: &Decrease, _, cx| down.update(cx, |s, cx| s.nudge(false, cx)))
		.flex()
		.flex_col()
		.min_w(rems_from_px(COLUMN_WIDTH))
		.items_center()
		.gap_1()
		.child(
			div()
				.h(rems_from_px(20.))
				.text_xs()
				.font_family(theme.mono_font_family.clone())
				.child(gain_label(db)),
		)
		.child(
			div()
				.h(rems_from_px(SLIDER_HEIGHT))
				.child(Slider::new(slider)),
		)
		.child(
			div()
				.h(rems_from_px(20.))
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
