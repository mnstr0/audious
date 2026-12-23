//! The Equalizer popup (Output → Equalizer…): an on/off switch, a switch that makes the preamp
//! follow the bands by itself, a preset menu, a preamp and one upright slider per band, like the
//! front of a hardware graphic equalizer. In a narrow window the sliders move closer together,
//! and below that the bands are split over two or more rows.
//!
//! Changes apply straight away and are saved with the rest of the settings on exit. The sound
//! itself is changed by the engine (see `audious_core::equalizer`); this file only shows and
//! edits the settings.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use audious_core::equalizer::{
	BAND_COUNT, BAND_FREQUENCIES, MAX_GAIN_DB, PRESETS, matching_preset,
};
use gpui::{
	Anchor, App, AppContext, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
	ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription,
	Window, div, px,
};

use crate::state::{AppState, engine_equalizer};
use crate::state_update::update_state;
use crate::ui::button::Button;
use crate::ui::menu::PopupMenuItem;
use crate::ui::reveal::reveal_when_focused;
use crate::ui::setting::{Activate, Decrease, Increase, focus_frame};
use crate::ui::slider::{Slider, SliderEvent, SliderState};
use crate::ui::tooltip::Tooltip;
use crate::ui::{
	ActiveTheme, IconName, Switch, WindowExt, dialog_content_width, h_flex, rems_from_px,
	scaled_px, v_flex,
};

/// Width of the popup, in pixels at normal size (this and the sizes below grow with
/// Magnification).
const DIALOG_WIDTH: f32 = 620.0;
/// Height of each band's slider, in pixels.
const SLIDER_HEIGHT: f32 = 180.0;
/// Width of a band's column (slider plus its labels) when there is room, in pixels.
const BAND_WIDTH: f32 = 44.0;
/// Narrowest a band's column gets, in pixels: as wide as the slider itself.
const BAND_MIN_WIDTH: f32 = 24.0;
/// Width of the preamp's column, in pixels: room for its longer name.
const PREAMP_WIDTH: f32 = 48.0;
/// Width of the dB scale beside the sliders, in pixels.
const SCALE_WIDTH: f32 = 44.0;
/// Space the line between the preamp and the bands takes, in pixels.
const DIVIDER_WIDTH: f32 = 16.0;
/// How many bands to put in a row, best first. All of these share the bands out evenly.
const BANDS_PER_ROW: [usize; 4] = [BAND_COUNT, BAND_COUNT / 2, 2, 1];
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
		let scroll = dialog.body_scroll();
		dialog
			.title("Equalizer")
			.w(scaled_px(DIALOG_WIDTH, window))
			.max_w(scaled_px(DIALOG_WIDTH, window))
			.child(body(&controls, &scroll, window, cx))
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
/// `scroll` is the popup's scrolling area, for when all of it doesn't fit.
fn body(
	controls: &Rc<Controls>,
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> impl IntoElement + use<> {
	let per_row = bands_per_row(dialog_content_width(DIALOG_WIDTH, window));
	let top = top_row(controls, window, cx);
	let first_bands = (0..BAND_COUNT).step_by(per_row);
	let rows: Vec<_> = first_bands
		.map(|first| slider_row(controls, first..first + per_row, scroll, window, cx))
		.collect();
	v_flex().gap_4().child(top).children(rows)
}

/// How many bands fit side by side in a popup with room for contents `width` pixels wide.
fn bands_per_row(width: f32) -> usize {
	let for_bands = width - SCALE_WIDTH - PREAMP_WIDTH - DIVIDER_WIDTH;
	let fits = |&count: &usize| count as f32 * BAND_MIN_WIDTH <= for_bands;
	BANDS_PER_ROW.into_iter().find(fits).unwrap_or(1)
}

/// The on/off and automatic preamp switches on the left; the preset menu and Reset button on the
/// right. What doesn't fit beside the rest moves to a line below it.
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
		.flex_wrap()
		.justify_between()
		.gap_x_4()
		.gap_y_2()
		.child(
			h_flex()
				.flex_wrap()
				.max_w_full()
				.gap_x_4()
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
				.flex_wrap()
				.max_w_full()
				.gap_x_2()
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

/// The dB scale on the left, then one column for each of `bands`. The row with the first band
/// has the preamp in front; in any other its place is empty, so that the sliders line up.
fn slider_row(
	controls: &Rc<Controls>,
	bands: Range<usize>,
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> impl IntoElement + use<> {
	let eq = engine_equalizer(&controls.state.read(cx).settings);
	let preamp = div().flex_none().w(rems_from_px(PREAMP_WIDTH));
	let divider = h_flex()
		.flex_none()
		.justify_center()
		.w(rems_from_px(DIVIDER_WIDTH));
	let row = h_flex().justify_center().child(scale(cx));
	let row = if bands.start == 0 {
		let id = "equalizer-preamp-focus".into();
		let focus = (id, &controls.focus.preamp);
		let (slider, db) = (&controls.preamp, eq.preamp_db);
		let line = div().w(px(1.)).h(rems_from_px(SLIDER_HEIGHT));
		let line = line.bg(cx.theme().border);
		let column = slider_column(slider, db, "Preamp".into(), focus, scroll, window, cx);
		row.child(preamp.child(column)).child(divider.child(line))
	} else {
		row.child(preamp).child(divider)
	};
	bands.fold(row, |row, band| {
		let id = ("equalizer-band-focus", band).into();
		let focus = (id, &controls.focus.bands[band]);
		let (slider, db) = (&controls.bands[band], eq.gains_db[band]);
		let name = band_label(BAND_FREQUENCIES[band]);
		row.child(
			// Shares the row's width with the other bands, up to its full size.
			div()
				.flex_1()
				.min_w_0()
				.max_w(rems_from_px(BAND_WIDTH))
				.child(slider_column(slider, db, name, focus, scroll, window, cx)),
		)
	})
}

/// The labels beside the sliders: +12 dB at the top, 0 in the middle, −12 dB at the bottom.
/// Padded top and bottom by the height of a column's value and name labels, so it lines up
/// with the sliders themselves.
fn scale(cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	v_flex()
		.flex_none()
		.w(rems_from_px(SCALE_WIDTH))
		.h(rems_from_px(SLIDER_HEIGHT))
		.my(rems_from_px(24.))
		.pr_1()
		.whitespace_nowrap()
		.justify_between()
		.items_end()
		.text_xs()
		.text_color(theme.muted_foreground)
		.child(format!("{} dB", gain_label(MAX_GAIN_DB)))
		.child("0")
		.child(format!("{} dB", gain_label(-MAX_GAIN_DB)))
}

/// One slider with its current value above it and its name below. `focus` is its element id
/// and focus handle; with focus, Up and Down change the value, and `scroll` brings it into view.
fn slider_column(
	slider: &Entity<SliderState>,
	db: f32,
	name: SharedString,
	focus: (ElementId, &FocusHandle),
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> impl IntoElement + use<> {
	let (up, down) = (slider.clone(), slider.clone());
	let frame = focus_frame(focus.0.clone(), focus.1, true, window, cx);
	let frame = reveal_when_focused(frame, focus.0, focus.1, scroll, window, cx);
	let theme = cx.theme();
	frame
		.on_action(move |_: &Increase, _, cx| up.update(cx, |s, cx| s.nudge(true, cx)))
		.on_action(move |_: &Decrease, _, cx| down.update(cx, |s, cx| s.nudge(false, cx)))
		.flex()
		.flex_col()
		.whitespace_nowrap()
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
	fn bands_split_into_rows_when_they_do_not_fit() {
		assert_eq!(bands_per_row(DIALOG_WIDTH - 34.0), 10);
		assert_eq!(bands_per_row(348.0), 10, "just fits");
		assert_eq!(bands_per_row(347.0), 5);
		// The smallest window, magnified twice, and far too little room.
		assert_eq!(bands_per_row(480.0 * 0.95 / 2.0 - 34.0), 2);
		assert_eq!(bands_per_row(50.0), 1);
		for count in BANDS_PER_ROW {
			assert_eq!(BAND_COUNT % count, 0, "every row is full");
		}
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
