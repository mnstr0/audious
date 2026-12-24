//! The Settings popup (File → Settings…, Ctrl+Shift+S), modelled on Audacious's Preferences window.
//!
//! The popup is centred on the window and has the window's shape (aspect ratio). Changes apply
//! straight away, like in Audacious; they are saved with the rest of the settings on exit.
//!
//! Some rows are greyed-out placeholders for features that don't exist yet.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::sound_server::exclusive_output_supported;
use crate::state_update::update_state;
use crate::ui::IconName;
use crate::ui::WindowExt;
use crate::ui::button::{Button, button_row, pressable};
use crate::ui::notification::Notification;
use crate::ui::overlay::CloseDialog;
use crate::ui::setting::{
	NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use crate::ui::slider::{Slider, SliderEvent, SliderState};
use crate::ui::{ActiveTheme, Icon, Swatches, h_flex, v_flex};
use crate::ui::{rems_from_px, scaled_px};
use gpui::{
	AnyElement, AnyWindowHandle, App, AppContext, Context, Div, Entity, FocusHandle,
	InteractiveElement, IntoElement, ParentElement, PathPromptOptions, ScrollHandle, SharedString,
	Stateful, StatefulInteractiveElement, Styled, WeakEntity, Window, div, prelude::FluentBuilder,
	px,
};

use crate::about_dialog;
use crate::bridge;
use crate::color_picker::{self, PickError, PickerStyle};
use crate::state::{
	AppState, replaygain_already_measured, replaygain_scan_blocked, replaygain_status_line,
	rescan_blocked,
};
use crate::theme::{self, ColorTheme};
use crate::visualizer::{blur_scope_rgb, visualizer_rgb};
use crate::workspace::{OUTPUT_MODE_TARGET, Workspace};
use audious_library::settings::{
	DIM_STRONG, DIM_WEAK, LinesOptions, Repeat, ReplayGain, ScreenCorner, Settings as AppSettings,
	UI_SCALES, VisualizerColor, clamp_dim_strength,
};

/// Fraction of the window the popup covers, in each direction. Using the same fraction for
/// width and height gives the popup the window's aspect ratio.
const DIALOG_FRACTION: f32 = 0.75;
/// The popup never gets smaller than this (in pixels), unless the window itself is smaller.
const DIALOG_MIN: (f32, f32) = (360.0, 280.0);
/// Room taken by the popup's title row and padding, above and below the settings themselves.
const DIALOG_CHROME_HEIGHT: f32 = 72.0;

/// Things the popup lists that come from disk or the sound system. They are read once on a
/// background thread when the popup opens, so the window never freezes.
struct Choices {
	themes: Vec<ColorTheme>,
	/// Output devices as `(id, name)`.
	devices: Vec<(String, String)>,
	/// Sound cards for exclusive mode as `(id, name)`.
	cards: Vec<(String, String)>,
	/// Sound cards with a volume control of their own, as `(id, control name)`, e.g.
	/// `("Kanto", "PCM")`. Fixed volume doesn't apply to these (see `fixed_volume_item`).
	cards_with_own_volume: Vec<(String, String)>,
}

impl Choices {
	/// Reads everything. Slow-ish (it probes audio devices), so call it off the UI thread.
	fn load() -> Self {
		let devices = audious_core::output::list_devices()
			.map(|list| list.into_iter().map(|d| (d.id, d.name)).collect())
			.unwrap_or_default();
		Self {
			themes: theme::installed_themes(),
			devices,
			cards: crate::palette::sound_cards(),
			cards_with_own_volume: cards_with_own_volume(),
		}
	}
}

/// Sound cards that have a volume control of their own, as `(id, control name)`.
fn cards_with_own_volume() -> Vec<(String, String)> {
	#[cfg(target_os = "linux")]
	{
		audious_core::exclusive::cards()
			.map(|cards| {
				cards
					.into_iter()
					.filter_map(|card| {
						let control = card.volume_control()?;
						Some((card.selector(), control))
					})
					.collect()
			})
			.unwrap_or_default()
	}
	#[cfg(target_os = "macos")]
	{
		audious_core::coreaudio_exclusive::cards()
			.map(|cards| {
				cards
					.into_iter()
					.filter_map(|card| {
						let control = card.volume_control()?;
						Some((card.uid, control))
					})
					.collect()
			})
			.unwrap_or_default()
	}
	#[cfg(not(any(target_os = "linux", target_os = "macos")))]
	{
		Vec::new()
	}
}

/// What every settings row needs to read and change the app.
///
/// `Rc` ("reference counted") lets many closures share one copy of the lists; `Entity` and
/// `WeakEntity` are GPUI handles to the app state and the workspace.
#[derive(Clone)]
struct Ctx {
	state: Entity<AppState>,
	workspace: WeakEntity<Workspace>,
	window: AnyWindowHandle,
	choices: Rc<Choices>,
	theme_keys: Rc<ThemeKeyboard>,
	/// The control to give the keyboard back to when Settings returns after one of its
	/// confirmation popups. `Cell` lets the shared copy be changed through the `Rc`.
	refocus: Rc<Cell<Refocus>>,
	/// The dimming strength slider. Made once when Settings opens, because the popup is drawn
	/// again and again and the slider has to keep its value between draws.
	dim_slider: Entity<SliderState>,
}

/// A Settings control that opens a confirmation popup, and gets the keyboard back when
/// Settings returns (see [`take_refocus`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refocus {
	Nothing,
	/// The ReplayGain "Rescan" button (Music Library page).
	ReplayGainScan,
	/// The "Fixed volume" switch (Audio page).
	FixedVolume,
}

/// Whether `control` should take the keyboard as it is drawn: `true` once after a popup it
/// opened has closed, then `false` again, so it doesn't keep pulling the focus back.
fn take_refocus(ctx: &Ctx, control: Refocus) -> bool {
	if ctx.refocus.get() == control {
		ctx.refocus.set(Refocus::Nothing);
		true
	} else {
		false
	}
}

/// Close a confirmation popup and bring Settings back on `page`, with the keyboard on
/// `control` (the one that opened the popup).
fn return_to_settings(
	ctx: &Ctx,
	page: &'static str,
	control: Refocus,
	window: &mut Window,
	cx: &mut App,
) {
	ctx.refocus.set(control);
	show(ctx.clone(), Some(page), window, cx);
}

/// What the theme list needs to follow the keyboard. Made once when the popup opens, so it
/// is there on every redraw whichever page is open.
struct ThemeKeyboard {
	/// One keyboard focus per theme, in list order.
	focus: Vec<FocusHandle>,
	/// The list's scroll position, so it can scroll a focused theme into view.
	scroll: ScrollHandle,
	/// The theme the keyboard was on at the last redraw, if any.
	previewing: Cell<Option<usize>>,
}

impl ThemeKeyboard {
	fn new(themes: usize, cx: &mut App) -> Self {
		Self {
			focus: (0..themes)
				.map(|_| cx.focus_handle().tab_stop(true))
				.collect(),
			scroll: ScrollHandle::new(),
			previewing: Cell::new(None),
		}
	}
}

/// Popup size `(width, height)` for a window of the given size: the same fraction of each
/// side, so the popup has the window's shape. Never bigger than the window.
pub fn dialog_size(window_width: f32, window_height: f32) -> (f32, f32) {
	let width = (window_width * DIALOG_FRACTION)
		.max(DIALOG_MIN.0)
		.min(window_width);
	let height = (window_height * DIALOG_FRACTION)
		.max(DIALOG_MIN.1)
		.min(window_height);
	(width, height)
}

/// Title of the Audio page, which holds the ReplayGain settings that Output → ReplayGain…
/// opens directly.
pub const AUDIO_PAGE: &str = "Audio";

/// Title of the Music Library page, which the "Rescan ReplayGain?" dialog returns to.
const LIBRARY_PAGE: &str = "Music Library";

/// Opens the Settings popup over `window`, showing the page called `page` (or the first page
/// for `None`).
pub fn open(
	state: Entity<AppState>,
	workspace: WeakEntity<Workspace>,
	page: Option<&'static str>,
	window: &mut Window,
	cx: &mut Context<Workspace>,
) {
	// Read device and theme lists on the background executor, then open the popup on the UI
	// thread once they're ready (it takes a fraction of a second).
	let load = cx.background_spawn(async { Choices::load() });
	cx.spawn_in(window, async move |_, cx| {
		let choices = Rc::new(load.await);
		let state_for_slider = state.clone();
		let _ = cx.update(|window, cx| {
			let theme_keys = Rc::new(ThemeKeyboard::new(choices.themes.len(), cx));
			let ctx = Ctx {
				state,
				workspace,
				window: window.window_handle(),
				choices,
				theme_keys,
				refocus: Rc::new(Cell::new(Refocus::Nothing)),
				dim_slider: new_dim_slider(&state_for_slider, cx),
			};
			show(ctx, page, window, cx);
		});
	})
	.detach();
}

/// Builds and shows the popup.
fn show(ctx: Ctx, page: Option<&'static str>, window: &mut Window, cx: &mut App) {
	let bounds = window.bounds().size;
	let (width, height) = dialog_size(f32::from(bounds.width), f32::from(bounds.height));
	let content_height = (height - DIALOG_CHROME_HEIGHT).max(120.0);

	window.open_dialog(cx, move |dialog, window, cx| {
		follow_theme_focus(&ctx, window, cx);
		let on_close = ctx.clone();
		dialog
			.title("Settings")
			// If the popup closes mid-preview (e.g. Esc while hovering a theme), undo it.
			.on_close(move |_, cx| restore_theme(&on_close, cx))
			.w(px(width))
			.max_w(px(width))
			.child(
				div()
					.w_full()
					.h(px(content_height))
					.child(build_settings(&ctx, page, cx)),
			)
	});
}

/// All the settings pages, opened on `page` (or the first page for `None`).
fn build_settings(ctx: &Ctx, page: Option<&'static str>, cx: &App) -> Settings {
	let settings = Settings::new("audious-settings")
		.sidebar_width(rems_from_px(180.))
		.sections_always_open(ctx.state.read(cx).settings.accessible_mode)
		.page(library_page(ctx))
		.page(appearance_page(ctx))
		.page(visualizer_page(ctx))
		.page(customize_library_page(ctx))
		.page(customize_playlist_page(ctx))
		.page(audio_page(ctx, cx))
		.page(playlist_page(ctx))
		.page(song_info_page())
		.page(accessibility_page(ctx))
		.page(advanced_page(ctx))
		.page(about_page());
	match page {
		Some(page) => settings.initial_page(page),
		None => settings,
	}
}

/// A greyed-out row for a feature that isn't built yet.
fn placeholder_switch(title: &'static str) -> SettingItem {
	SettingItem::new(title, SettingField::switch(|_| false, |_, _| {}))
		.description("Not available yet.")
		.disabled(true)
}

// ----- Appearance -----

fn appearance_page(ctx: &Ctx) -> SettingPage {
	SettingPage::new("Appearance")
		.group(
			SettingGroup::new()
				.title("Theme")
				.description(
					"The themes built into Audious, plus your own from its themes folder. Hover over a theme or move to it with \
					 W/S or the arrow keys to preview it; click it or press F to use it.",
				)
				.item(theme_item(ctx)),
		)
		.group(SettingGroup::new().title("Size").item(ui_scale_item(ctx)))
		.group(
			SettingGroup::new()
				.title("Panels")
				.item(dock_item(ctx, "Show library panel", DockSide::Left))
				.item(dock_item(ctx, "Show now-playing panel", DockSide::Right)),
		)
}

/// A row of buttons, one per magnification, to make the whole interface (text, buttons, rows
/// and spacing) bigger. The chosen one is drawn pressed-in, like the chosen Blur Scope color
/// has a ring.
fn ui_scale_item(ctx: &Ctx) -> SettingItem {
	let (read, step) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Magnification",
		SettingField::render(move |_, cx| {
			let current = read.read(cx).settings.ui_scale();
			h_flex()
				.flex_wrap()
				.gap_1p5()
				.children(UI_SCALES.into_iter().enumerate().map(|(index, scale)| {
					let state = read.clone();
					Button::new(("ui-scale", index))
						.label(ui_scale_label(scale))
						.outline()
						.small()
						.selected(scale == current)
						.when(scale == 1.0, |b| b.tooltip("Normal size"))
						.on_click(move |_, _, cx| {
							update_state(&state, cx, |s| {
								s.update_settings(|settings| settings.ui_scale = scale)
							})
						})
				}))
		}),
	)
	.description(
		"Makes text, buttons and lists bigger, for high-resolution screens or easier reading.",
	)
	// Left and Right pick the next smaller or bigger size when the row has keyboard focus.
	.on_step(move |bigger, cx| {
		update_state(&step, cx, |s| {
			s.update_settings(|settings| settings.step_ui_scale(bigger))
		})
	})
}

/// How a magnification reads on its button, e.g. "1.25×".
fn ui_scale_label(scale: f32) -> String {
	format!("{scale}×")
}

/// Height of the scrollable theme list, in pixels.
const THEME_LIST_HEIGHT: f32 = 260.0;

/// Every installed theme as a list. Hovering a row previews that theme across the whole app;
/// clicking it picks it. Moving the mouse out of the list goes back to the picked theme.
///
/// (A dropdown can't do this: its menu doesn't say which entry the mouse is over.)
fn theme_item(ctx: &Ctx) -> SettingItem {
	let ctx = ctx.clone();
	SettingItem::render(move |window, cx| theme_list(&ctx, window, cx))
}

/// The keyboard moving through the theme list works like the mouse pointing at it: the theme
/// it lands on is previewed (and scrolled into view), and leaving the list (W/S past its
/// ends, Tab, Q/E to another page) shows the picked theme again. Called on every redraw of
/// the popup. The theme changes after the redraw, so no frame is drawn half in each theme.
fn follow_theme_focus(ctx: &Ctx, window: &Window, cx: &mut App) {
	let keys = &ctx.theme_keys;
	let focused = keys.focus.iter().position(|f| f.is_focused(window));
	if keys.previewing.replace(focused) == focused {
		return;
	}
	let ctx = ctx.clone();
	match focused {
		Some(index) => {
			// Scrolls the least needed to show the whole row.
			keys.scroll.scroll_to_item(index);
			cx.defer(move |cx| preview_theme(&ctx, index, cx));
		}
		None => cx.defer(move |cx| restore_theme(&ctx, cx)),
	}
}

/// The list of themes. Each is a pressable row: a click, or F, Space or Enter once W/S or Tab
/// reach it, applies it.
fn theme_list(ctx: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
	let border = cx.theme().border;
	let current = ctx.state.read(cx).theme_name.clone();
	let leave = ctx.clone();
	let rows: Vec<_> = ctx
		.choices
		.themes
		.iter()
		.enumerate()
		.map(|(i, choice)| {
			let picked = choice.name == current;
			theme_row(ctx, i, choice, picked, window, cx)
		})
		.collect();
	// The border and padding are on a frame round the scrolling list, not on the list itself.
	// The list scrolls a focused row to its own edge, so any padding or border there would
	// cover the edge of the row's focus ring.
	div()
		.w_full()
		.h(px(THEME_LIST_HEIGHT))
		.p_1()
		.rounded_md()
		.border_1()
		.border_color(border)
		.child(
			v_flex()
				.id("theme-list")
				.size_full()
				.overflow_y_scroll()
				.track_scroll(&ctx.theme_keys.scroll)
				.gap_0p5()
				// The mouse left the list without clicking: undo the preview.
				.on_hover(move |hovered, _, cx| {
					if !*hovered {
						restore_theme(&leave, cx);
					}
				})
				.children(rows),
		)
		.into_any_element()
}

/// One theme in [`theme_list`]: its name and whether it is dark or light, highlighted when
/// it is the `picked` one. Pointing at it previews the theme; pressing it applies it.
fn theme_row(
	ctx: &Ctx,
	index: usize,
	choice: &ColorTheme,
	picked: bool,
	window: &Window,
	cx: &App,
) -> Stateful<Div> {
	let theme = cx.theme().clone();
	let (hover, click) = (ctx.clone(), ctx.clone());
	let name = choice.name.clone();
	let row = h_flex()
		.id(("theme-row", index))
		.w_full()
		.gap_2()
		.px_2()
		.py_1()
		.rounded_sm()
		.text_sm()
		.cursor_pointer()
		.when(picked, |d| d.bg(theme.list_active))
		.when(!picked, |d| d.hover(|d| d.bg(theme.list_hover)))
		.child(
			div()
				.flex_1()
				.min_w_0()
				.truncate()
				.child(choice.name.clone()),
		)
		.child(
			div()
				.text_xs()
				.text_color(theme.muted_foreground)
				.child(if choice.dark { "dark" } else { "light" }),
		)
		.on_hover(move |hovered, _, cx| {
			if *hovered {
				preview_theme(&hover, index, cx);
			}
		});
	pressable(
		row,
		&ctx.theme_keys.focus[index],
		move |_, cx| apply_theme(&click, &name, cx),
		window,
		cx,
	)
}

/// Shows theme number `index` across the app without saving it (a preview).
fn preview_theme(ctx: &Ctx, index: usize, cx: &mut App) {
	if let Some(t) = ctx.choices.themes.get(index) {
		theme::apply(t, cx);
		cx.refresh_windows();
	}
}

/// Ends a preview: shows the theme that is actually picked again.
fn restore_theme(ctx: &Ctx, cx: &mut App) {
	let current = ctx.state.read(cx).theme_name.clone();
	if let Some(index) = ctx.choices.themes.iter().position(|t| t.name == current) {
		preview_theme(ctx, index, cx);
	}
}

/// Switches the whole app to the theme called `name` and remembers it.
fn apply_theme(ctx: &Ctx, name: &str, cx: &mut App) {
	let Some(t) = ctx.choices.themes.iter().find(|t| t.name == name) else {
		return;
	};
	theme::apply(t, cx);
	cx.refresh_windows();
	update_state(&ctx.state, cx, |s| {
		s.theme_name = name.to_string();
		s.settings.theme = Some(name.to_string());
	});
}

#[derive(Clone, Copy)]
enum DockSide {
	Left,
	Right,
}

fn dock_item(ctx: &Ctx, title: &'static str, side: DockSide) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		title,
		SettingField::switch(
			move |cx| {
				let s = &read.read(cx).settings;
				match side {
					DockSide::Left => s.left_dock.visible,
					DockSide::Right => s.right_dock.visible,
				}
			},
			move |on, cx| {
				update_state(&write, cx, |s| match side {
					DockSide::Left => s.settings.left_dock.visible = on,
					DockSide::Right => s.settings.right_dock.visible = on,
				})
			},
		),
	)
}

// ----- Customization -----

/// The sidebar heading that the Visualizer, Library and Playlist pages are listed under.
const CUSTOMIZATION: &str = "Customization";

/// Customization → Visualizer: options for each kind of visualizer.
fn visualizer_page(ctx: &Ctx) -> SettingPage {
	SettingPage::new("Visualizer")
		.in_section(CUSTOMIZATION)
		.group(
			SettingGroup::new()
				.title("General")
				.description("Options for every visualizer.")
				.item(keep_full_screen_info_item(ctx))
				.item(info_corner_item(ctx)),
		)
		.group(
			SettingGroup::new()
				.title("Blur Scope")
				.description("Blur Scope only; Theme and Dynamic Blur Scope pick their own colors.")
				.item(blur_scope_color_item(ctx)),
		)
		.group(lines_options_group(
			ctx,
			LinesKind::Lines,
			"Lines, Theme Lines and Dynamic Lines.",
		))
		.group(lines_options_group(
			ctx,
			LinesKind::Ribbons,
			"Ribbons, Theme Ribbons and Dynamic Ribbons.",
		))
}

/// The switch that keeps the full-screen visualizer's track info card on screen.
fn keep_full_screen_info_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Keep track info on screen",
		SettingField::switch(
			move |cx| read.read(cx).settings.keep_full_screen_info,
			move |on, cx| update_state(&write, cx, |s| s.settings.keep_full_screen_info = on),
		),
	)
	.description(
		"In the full-screen visualizer, the cover, title, artist and release stay in the corner \
		 instead of fading away after a few seconds.",
	)
}

/// The drop-down that picks the corner of the screen the full-screen visualizer's track info
/// card sits in.
fn info_corner_item(ctx: &Ctx) -> SettingItem {
	let options = ScreenCorner::ALL
		.into_iter()
		.map(|c| (option_key(&ScreenCorner::ALL, c), corner_label(c).into()))
		.collect();
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Track info corner",
		SettingField::dropdown(
			options,
			move |cx| {
				let corner = read.read(cx).settings.full_screen_info_corner;
				option_key(&ScreenCorner::ALL, corner)
			},
			move |key, cx| {
				if let Some(corner) = option_from_key(&ScreenCorner::ALL, &key) {
					update_state(&write, cx, |s| s.settings.full_screen_info_corner = corner);
				}
			},
		),
	)
	.description("Where the full-screen visualizer's track info card sits.")
}

fn corner_label(corner: ScreenCorner) -> &'static str {
	match corner {
		ScreenCorner::TopLeft => "Top left",
		ScreenCorner::TopRight => "Top right",
		ScreenCorner::BottomLeft => "Bottom left",
		ScreenCorner::BottomRight => "Bottom right",
	}
}

/// The row of swatches that picks the Blur Scope visualizer's color, ending with a button
/// that opens the desktop's color picker.
fn blur_scope_color_item(ctx: &Ctx) -> SettingItem {
	let (read, step) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Color",
		SettingField::render(move |_, cx| {
			let settings = &read.read(cx).settings;
			let chosen = BLUR_SCOPE_SWATCHES
				.iter()
				.position(|&color| color == settings.blur_scope_color);
			let has_custom = settings.blur_scope_custom_rgb.is_some();
			let (select, pick) = (read.clone(), read.clone());
			Swatches::new(blur_scope_swatch_colors(settings))
				.when_some(chosen, |swatches, index| swatches.selected(index))
				.on_select(move |index, window, cx| {
					let color = BLUR_SCOPE_SWATCHES[index];
					// The empty Custom square has no color to choose yet: open the picker.
					if color == VisualizerColor::Custom && !has_custom {
						pick_blur_scope_color(select.clone(), window, cx);
					} else {
						update_state(&select, cx, |s| s.settings.blur_scope_color = color);
					}
				})
				.end(
					Button::new("pick-blur-scope-color")
						.icon(IconName::Pipette)
						.ghost()
						.xsmall()
						.tooltip("Pick any color")
						.on_click(move |_, window, cx| {
							pick_blur_scope_color(pick.clone(), window, cx)
						}),
				)
		}),
	)
	.description("The waveform's color. The background is always black.")
	// Left and Right pick the previous or next color when the row has keyboard focus.
	.on_step(move |forward, cx| {
		update_state(&step, cx, |s| s.settings.step_blur_scope_color(forward))
	})
}

/// The Blur Scope swatches, in order: every preset, then Custom. Custom is always there (empty
/// until a color is picked) so the row doesn't grow and shift when the first one is picked.
const BLUR_SCOPE_SWATCHES: [VisualizerColor; VisualizerColor::ALL.len() + 1] = {
	let mut swatches = [VisualizerColor::Custom; VisualizerColor::ALL.len() + 1];
	let mut i = 0;
	while i < VisualizerColor::ALL.len() {
		swatches[i] = VisualizerColor::ALL[i];
		i += 1;
	}
	swatches
};

/// Each Blur Scope swatch's color and tooltip. The Custom square is transparent (it shows the
/// settings window behind it, inside its thin edge) until a color has been picked.
fn blur_scope_swatch_colors(settings: &AppSettings) -> Vec<(gpui::Hsla, SharedString)> {
	BLUR_SCOPE_SWATCHES
		.iter()
		.map(|&color| match (color, settings.blur_scope_custom_rgb) {
			(VisualizerColor::Custom, None) => (
				gpui::transparent_black(),
				"Custom: pick a color with the eyedropper".into(),
			),
			_ => {
				let rgb = visualizer_rgb(color, settings.blur_scope_custom_rgb);
				(gpui::rgb(rgb).into(), color.label().into())
			}
		})
		.collect()
}

/// Opens the desktop's color picker on the current Blur Scope color, and uses the color
/// chosen there. Tells the user if the picker isn't installed or fails.
fn pick_blur_scope_color(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
	let start = blur_scope_rgb(&state.read(cx).settings);
	window
		.spawn(cx, async move |cx| {
			let result = color_picker::pick_color(start).await;
			// Fails only if the window closed while the picker was open; nothing to update then.
			let _ = cx.update(|window, cx| {
				let note = match result {
					Ok(Some(rgb)) => {
						update_state(&state, cx, |s| s.settings.set_blur_scope_custom_color(rgb));
						None
					}
					Ok(None) => None,
					Err(PickError::NotInstalled) => Some(Notification::warning(
						color_picker::not_installed_message(PickerStyle::current()),
					)),
					Err(PickError::Failed(reason)) => Some(Notification::error(format!(
						"The color picker failed: {reason}"
					))),
				};
				if let Some(note) = note {
					window.push_notification(note, cx);
				}
			});
		})
		.detach();
}

/// Customization → Library: options for the library panel.
fn customize_library_page(ctx: &Ctx) -> SettingPage {
	SettingPage::new("Library").in_section(CUSTOMIZATION).group(
		SettingGroup::new()
			.title("History")
			.item(history_limit_item(ctx)),
	)
}

/// Customization → Playlist: options for how the playlist looks.
fn customize_playlist_page(ctx: &Ctx) -> SettingPage {
	SettingPage::new("Playlist")
		.in_section(CUSTOMIZATION)
		.group(
			SettingGroup::new()
				.title("Columns")
				.item(position_column_item(ctx)),
		)
		.group(
			SettingGroup::new()
				.title("Tabs")
				.item(playlist_tabs_item(ctx)),
		)
}

/// The switch that shows or hides the tab bar above the playlist.
fn playlist_tabs_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Show playlist tabs",
		SettingField::switch(
			move |cx| read.read(cx).settings.show_playlist_tabs,
			move |on, cx| update_state(&write, cx, |s| s.settings.show_playlist_tabs = on),
		),
	)
	.description(
		"The bar above the playlist with a tab for each playlist. When hidden, switch \
		 playlists from the Playlist menu or with the keyboard.",
	)
}

/// The switch that shows or hides the playlist's position (`#`) column.
fn position_column_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Show position column",
		SettingField::switch(
			move |cx| read.read(cx).settings.show_position_column,
			move |on, cx| update_state(&write, cx, |s| s.settings.show_position_column = on),
		),
	)
	.description(
		"The # column with each track's place in the playlist, and the play or pause icon on \
		 the playing track.",
	)
}

/// Which visualizer family a group of Customization options belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinesKind {
	Lines,
	Ribbons,
}

impl LinesKind {
	fn title(self) -> &'static str {
		match self {
			LinesKind::Lines => "Lines",
			LinesKind::Ribbons => "Ribbons",
		}
	}

	/// This family's options in `settings`, to change them.
	fn options_mut(self, settings: &mut AppSettings) -> &mut LinesOptions {
		match self {
			LinesKind::Lines => &mut settings.lines,
			LinesKind::Ribbons => &mut settings.ribbons,
		}
	}

	/// A copy of this family's options (`LinesOptions` is `Copy`: two small bools).
	fn options(self, settings: &AppSettings) -> LinesOptions {
		match self {
			LinesKind::Lines => settings.lines,
			LinesKind::Ribbons => settings.ribbons,
		}
	}
}

/// One switch in a [`LinesKind`] group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinesOption {
	Glitter,
	MusicPulse,
}

impl LinesOption {
	fn get(self, options: LinesOptions) -> bool {
		match self {
			LinesOption::Glitter => options.glitter,
			LinesOption::MusicPulse => options.music_pulse,
		}
	}

	fn set(self, options: &mut LinesOptions, on: bool) {
		match self {
			LinesOption::Glitter => options.glitter = on,
			LinesOption::MusicPulse => options.music_pulse = on,
		}
	}
}

/// The group of options for the Lines or Ribbons visualizers.
fn lines_options_group(ctx: &Ctx, kind: LinesKind, description: &'static str) -> SettingGroup {
	SettingGroup::new()
		.title(kind.title())
		.description(description)
		.item(
			lines_option_item(ctx, "Glitter", kind, LinesOption::Glitter)
				.description("Floating flakes that flash as they turn."),
		)
		.item(
			lines_option_item(ctx, "Music pulse", kind, LinesOption::MusicPulse)
				.description("The music plucks the ribbons, and speeds them up when it is loud."),
		)
}

/// A switch for `option` of the `kind` visualizers.
fn lines_option_item(
	ctx: &Ctx,
	title: &'static str,
	kind: LinesKind,
	option: LinesOption,
) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		title,
		SettingField::switch(
			move |cx| option.get(kind.options(&read.read(cx).settings)),
			move |on, cx| {
				update_state(&write, cx, |s| {
					option.set(kind.options_mut(&mut s.settings), on)
				})
			},
		),
	)
}

/// Limits of the History length field.
const HISTORY_LIMIT_FIELD: NumberFieldOptions = NumberFieldOptions {
	min: 10.0,
	max: 1000.0,
	step: 10.0,
};

fn history_limit_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"History length",
		SettingField::number_input(
			HISTORY_LIMIT_FIELD,
			move |cx| read.read(cx).settings.history_limit as f64,
			move |value, cx| {
				let limit = history_limit(value);
				update_state(&write, cx, |s| s.set_history_limit(limit));
			},
		),
	)
	.description("How many recently played tracks the library's History view keeps.")
}

/// A value from the History length field as a whole number of plays, within the field's range.
fn history_limit(value: f64) -> usize {
	if !value.is_finite() {
		return audious_library::history::DEFAULT_HISTORY_LIMIT;
	}
	value
		.round()
		.clamp(HISTORY_LIMIT_FIELD.min, HISTORY_LIMIT_FIELD.max) as usize
}

// ----- Audio -----

fn audio_page(ctx: &Ctx, cx: &App) -> SettingPage {
	SettingPage::new(AUDIO_PAGE)
		.group(
			SettingGroup::new()
				.title("Output")
				.item(output_device_item(ctx)),
		)
		.when(exclusive_output_supported(), |page| {
			page.group(exclusive_output_group(ctx, cx))
		})
		.group(
			SettingGroup::new()
				.title("ReplayGain")
				.description(
					"Evens out loudness using the ReplayGain tags in your files. Files without \
					 these tags play unchanged. Turning it on means playback is no longer \
					 bit-perfect.",
				)
				.item(replay_gain_mode_item(ctx))
				.item(replay_gain_clipping_item(ctx))
				.item(replay_gain_preamp_item(ctx))
				.item(replay_gain_untagged_item(ctx)),
		)
		.group(
			SettingGroup::new().title("Advanced").item(
				SettingItem::new(
					"Buffer size (ms)",
					SettingField::number_input(
						NumberFieldOptions {
							min: 50.0,
							max: 2000.0,
							step: 50.0,
						},
						|_| 500.0,
						|_, _| {},
					),
				)
				.description("Not available yet.")
				.disabled(true),
			),
		)
}

fn replay_gain_mode_item(ctx: &Ctx) -> SettingItem {
	let options = ReplayGain::ALL
		.into_iter()
		.map(|mode| {
			(
				option_key(&ReplayGain::ALL, mode),
				replay_gain_label(mode).into(),
			)
		})
		.collect();
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Apply gain from",
		SettingField::dropdown(
			options,
			move |cx| option_key(&ReplayGain::ALL, read.read(cx).settings.replay_gain),
			move |key, cx| {
				if let Some(mode) = option_from_key(&ReplayGain::ALL, &key) {
					update_state(&write, cx, |s| {
						s.update_settings(|settings| settings.replay_gain = mode)
					});
				}
			},
		),
	)
	.description(
		"Track: every song plays at about the same loudness. Release: whole releases match, \
		 and songs within a release keep their intended differences. Automatic: Release \
		 normally, Track while shuffling a playlist with more than one release.",
	)
}

fn replay_gain_clipping_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Prevent clipping",
		SettingField::switch(
			move |cx| read.read(cx).settings.replay_gain_prevent_clipping,
			move |on, cx| {
				update_state(&write, cx, |s| {
					s.update_settings(|settings| settings.replay_gain_prevent_clipping = on)
				})
			},
		),
	)
	.description("Turns the gain down when it would push a track's loudest moment into distortion.")
}

fn replay_gain_preamp_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Pre-amp (dB)",
		SettingField::number_input(
			DB_FIELD,
			move |cx| snap_db(read.read(cx).settings.replay_gain_preamp_db),
			move |db, cx| {
				update_state(&write, cx, |s| {
					s.update_settings(|settings| settings.replay_gain_preamp_db = db as f32)
				})
			},
		),
	)
	.description(
		"Added to every file. ReplayGain plays most modern music quieter than it was mastered; \
		 a few dB here brings everything back up evenly.",
	)
}

fn replay_gain_untagged_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Untagged files (dB)",
		SettingField::number_input(
			DB_FIELD,
			move |cx| snap_db(read.read(cx).settings.replay_gain_untagged_db),
			move |db, cx| {
				update_state(&write, cx, |s| {
					s.update_settings(|settings| settings.replay_gain_untagged_db = db as f32)
				})
			},
		),
	)
	.description(
		"Used instead of a tag for files that have no ReplayGain tags. Around -8 dB makes \
		 them sit alongside tagged files.",
	)
}

/// Limits and step for the ReplayGain dB fields, matching the engine's allowed range.
const DB_FIELD: NumberFieldOptions = NumberFieldOptions {
	min: -(audious_core::ReplayGainSettings::MAX_ADJUST_DB as f64),
	max: audious_core::ReplayGainSettings::MAX_ADJUST_DB as f64,
	step: 0.5,
};

/// Round a dB value to the field's 0.5 dB steps and keep it in range. A value typed into the
/// settings file as e.g. `0.3` would otherwise show as `0.30000001192092896` (an `f32`
/// rounding artefact) and never line up with the steps.
fn snap_db(db: f32) -> f64 {
	let db = f64::from(db);
	if !db.is_finite() {
		return 0.0;
	}
	((db * 2.0).round() / 2.0).clamp(DB_FIELD.min, DB_FIELD.max)
}

/// The key a dropdown stores for `value`: its position in `all` (the list of every choice), as
/// text. Generic (`<T>`), so the same code serves every dropdown of fixed choices.
fn option_key<T: PartialEq>(all: &[T], value: T) -> SharedString {
	let index = all.iter().position(|v| *v == value).unwrap_or(0);
	index.to_string().into()
}

/// The opposite of [`option_key`]. `None` for an unknown key.
fn option_from_key<T: Copy>(all: &[T], key: &str) -> Option<T> {
	all.get(key.parse::<usize>().ok()?).copied()
}

fn replay_gain_label(mode: ReplayGain) -> &'static str {
	match mode {
		ReplayGain::Off => "Off",
		ReplayGain::Track => "Track",
		ReplayGain::Album => "Release",
		ReplayGain::Automatic => "Automatic",
	}
}

/// Value the "System default" device entry uses in the dropdown.
const DEFAULT_DEVICE: &str = "";

fn output_device_item(ctx: &Ctx) -> SettingItem {
	let mut options: Vec<(SharedString, SharedString)> =
		vec![(DEFAULT_DEVICE.into(), "System default".into())];
	options.extend(
		ctx.choices
			.devices
			.iter()
			.map(|(id, name)| (id.clone().into(), name.clone().into())),
	);
	let (read, write) = (ctx.clone(), ctx.clone());
	SettingItem::new(
		"Output device",
		SettingField::scrollable_dropdown(
			options,
			move |cx| {
				let device = read.state.read(cx).settings.output_device.clone();
				device.unwrap_or_default().into()
			},
			move |id, cx| {
				update_state(&write.state, cx, |s| {
					s.settings.output_device = if id.is_empty() {
						None
					} else {
						Some(id.to_string())
					};
				});
				restart_engine_later(&write, cx);
			},
		),
	)
	.description(format!(
		"Used for shared ({}) output.",
		crate::sound_server::name()
	))
}

/// The "Exclusive (bit-perfect) output" group of the Audio page. Only shown where exclusive
/// output exists (see [`exclusive_output_supported`]).
fn exclusive_output_group(ctx: &Ctx, cx: &App) -> SettingGroup {
	SettingGroup::new()
		.title("Exclusive (bit-perfect) output")
		.description(format!(
			"Switch between shared and exclusive output with the button in the \
			 bottom-right corner of the window. Shared plays through {}, so other \
			 apps can make sound at the same time, but your music may be resampled. \
			 Exclusive gives the sound card to Audious alone, so the file's sample rate \
			 and bit depth reach the DAC unchanged (bit-perfect); other apps can't play \
			 on that card while it's on.",
			crate::sound_server::name()
		))
		.item(show_output_mode_item())
		.item(exclusive_card_item(ctx))
		.item(fixed_volume_item(ctx, cx))
}

fn exclusive_card_item(ctx: &Ctx) -> SettingItem {
	let options = ctx
		.choices
		.cards
		.iter()
		.map(|(id, name)| {
			(
				id.clone().into(),
				crate::palette::card_label(id, name, " ").into(),
			)
		})
		.collect();
	let (read, write) = (ctx.clone(), ctx.clone());
	SettingItem::new(
		"Sound card",
		SettingField::dropdown(
			options,
			move |cx| {
				let card = read.state.read(cx).settings.exclusive_card.clone();
				card.unwrap_or_default().into()
			},
			move |id, cx| {
				update_state(&write.state, cx, |s| {
					s.settings.exclusive_card = Some(id.to_string())
				});
				// Only matters right now if exclusive output is in use.
				if write.state.read(cx).settings.exclusive {
					restart_engine_later(&write, cx);
				}
			},
		),
	)
}

/// "Fixed volume" for the sound card chosen above, remembered per card (see
/// `Settings::fixed_volume_cards`). Turning it on asks first, since the card then plays at full
/// level in exclusive mode.
///
/// Greyed out for a card with a volume control of its own: there the slider moves that control
/// and playback is bit-perfect anyway, so fixing the volume would change nothing.
fn fixed_volume_item(ctx: &Ctx, cx: &App) -> SettingItem {
	let own_control = selected_card_volume_control(ctx, cx);
	let card_has_own_volume = own_control.is_some();
	let (read, write) = (ctx.clone(), ctx.clone());
	let item = SettingItem::new(
		"Fixed volume",
		SettingField::switch(
			move |cx| {
				!card_has_own_volume
					&& selected_card_name(&read, cx)
						.is_some_and(|card| read.state.read(cx).settings.is_volume_fixed(&card))
			},
			move |on, cx| {
				let Some(card) = selected_card_name(&write, cx) else {
					return;
				};
				if on {
					confirm_fixed_volume_later(&write, card, cx);
				} else {
					update_state(&write.state, cx, |s| s.set_volume_fixed(&card, false));
				}
			},
		),
	)
	.disabled(card_has_own_volume)
	.take_focus(take_refocus(ctx, Refocus::FixedVolume));
	match own_control {
		Some(control) => item.description(format!(
			"Not needed for this sound card: it has its own volume control ('{control}'). In \
			 exclusive mode the volume slider moves that control, so the samples reach the card \
			 untouched and playback stays bit-perfect at any volume."
		)),
		None => item.description(
			"For the sound card above, when it has no volume control of its own (like most \
			 DACs that feed an amplifier): in exclusive mode the volume slider is fixed at 100%, \
			 so playback stays bit-perfect and your amplifier sets the volume. Mute still works. \
			 Remembered for each sound card.",
		),
	}
}

/// The name of the own volume control (e.g. `PCM`) of the sound card chosen for exclusive
/// mode, or `None` if it has none (or no card is chosen).
fn selected_card_volume_control(ctx: &Ctx, cx: &App) -> Option<String> {
	let id = ctx.state.read(cx).settings.exclusive_card.as_deref()?;
	ctx.choices
		.cards_with_own_volume
		.iter()
		.find(|(card_id, _)| card_id == id)
		.map(|(_, control)| control.clone())
}

/// The full name of the sound card chosen for exclusive mode, if any.
fn selected_card_name(ctx: &Ctx, cx: &App) -> Option<String> {
	let id = ctx.state.read(cx).settings.exclusive_card.clone()?;
	ctx.choices
		.cards
		.iter()
		.find(|(card_id, _)| *card_id == id)
		.map(|(_, name)| name.clone())
}

/// Ask before fixing `card`'s volume at 100%. Runs just after the current click, because
/// opening a dialog needs the window, which is busy handling the click right now.
fn confirm_fixed_volume_later(ctx: &Ctx, card: String, cx: &mut App) {
	let (window, ctx) = (ctx.window, ctx.clone());
	cx.defer(move |cx| {
		let _ = window.update(cx, |_, window, cx| {
			confirm_fixed_volume(ctx, card, window, cx)
		});
	});
}

/// The "Fix the volume at 100%?" dialog. It takes the Settings popup's place while it is open;
/// either button brings Settings back on the Audio page.
fn confirm_fixed_volume(ctx: Ctx, card: String, window: &mut Window, cx: &mut App) {
	window.open_dialog(cx, move |dialog, window, cx| {
		let (confirm, cancel, escape) = (ctx.clone(), ctx.clone(), ctx.clone());
		let card_name = card.clone();
		dialog
			.title("Fix the volume at 100%?")
			.w(scaled_px(460., window))
			.child(
				v_flex()
					.gap_4()
					// Esc cancels: handled here, before the dialog's own Esc, which would close
					// Settings too.
					.on_action(move |_: &CloseDialog, window, cx| {
						return_to_settings(&escape, AUDIO_PAGE, Refocus::FixedVolume, window, cx)
					})
					.child(div().text_sm().child(format!(
						"Whenever exclusive mode is on, {card} will play at full level and the \
						 volume slider won't turn it down. Turn your amplifier down before you \
						 continue."
					)))
					.child(
						div()
							.text_sm()
							.text_color(cx.theme().muted_foreground)
							.child("Mute still works. You can turn this off again in Settings."),
					)
					.child(
						button_row()
							.justify_end()
							.child(
								Button::new("fixed-volume-cancel")
									.focusable()
									.label("Cancel")
									.outline()
									.small()
									.on_click(move |_, window, cx| {
										return_to_settings(
											&cancel,
											AUDIO_PAGE,
											Refocus::FixedVolume,
											window,
											cx,
										)
									}),
							)
							.child(
								Button::new("fixed-volume-confirm")
									.focusable()
									.label("Fix at 100%")
									.outline()
									.small()
									.on_click(move |_, window, cx| {
										update_state(&confirm.state, cx, |s| {
											s.set_volume_fixed(&card_name, true)
										});
										return_to_settings(
											&confirm,
											AUDIO_PAGE,
											Refocus::FixedVolume,
											window,
											cx,
										);
									}),
							),
					),
			)
	});
}

/// A "Show me" button that makes the shared/exclusive button in the status bar glow for a
/// moment, so it's easy to find.
fn show_output_mode_item() -> SettingItem {
	SettingItem::new(
		"Where is the switch?",
		SettingField::render(|_, _| {
			Button::new("show-output-mode")
				.focusable()
				.label("Show Me")
				.outline()
				.small()
				.on_click(|_, window, cx| window.spotlight(OUTPUT_MODE_TARGET, cx))
		}),
	)
	.description("Points out the shared/exclusive button.")
}

/// Rebuilds the audio engine after an output setting changed (playback resumes where it was).
///
/// It runs "deferred", just after the current click is handled, because the workspace needs
/// the window to show its notification and the window is busy handling the click right now.
fn restart_engine_later(ctx: &Ctx, cx: &mut App) {
	let (window, workspace) = (ctx.window, ctx.workspace.clone());
	cx.defer(move |cx| {
		let _ = window.update(cx, |_, window, cx| {
			let _ = workspace.update(cx, |w, cx| w.restart_engine(window, cx));
		});
	});
}

// ----- Playlist -----

fn playlist_page(ctx: &Ctx) -> SettingPage {
	SettingPage::new("Playlist")
		.group(
			SettingGroup::new()
				.title("Playback order")
				.item(shuffle_item(ctx))
				.item(repeat_item(ctx)),
		)
		.group(
			SettingGroup::new()
				.title("Behaviour")
				.item(placeholder_switch(
					"Advance when the current track is removed",
				)),
		)
		.when(track_notifications_supported(), |page| {
			page.group(
				SettingGroup::new()
					.title("Notifications")
					.item(track_notifications_item(ctx)),
			)
		})
}

/// Whether this system has notifications on track changes (see `notifications.rs`).
fn track_notifications_supported() -> bool {
	cfg!(any(target_os = "linux", target_os = "macos"))
}

/// The switch for the desktop notification shown when a new track starts.
fn track_notifications_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Show a notification when the track changes",
		SettingField::switch(
			move |cx| read.read(cx).settings.track_notifications,
			move |on, cx| update_state(&write, cx, |s| s.settings.track_notifications = on),
		),
	)
	.description(if cfg!(target_os = "macos") {
		"A notification with the cover and Skip and Pause buttons. It isn't shown while the \
		 Audious window is in front, since the track is on screen already. If none appear, \
		 allow Audious under System Settings → Notifications."
	} else {
		"A desktop notification with the cover and Pause and Next buttons. It isn't shown \
		 while the Audious window is in front, since the track is on screen already."
	})
}

fn shuffle_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Shuffle",
		SettingField::switch(
			move |cx| read.read(cx).settings.shuffle,
			move |on, cx| update_state(&write, cx, |s| s.set_shuffle(on)),
		),
	)
}

fn repeat_item(ctx: &Ctx) -> SettingItem {
	let options = Repeat::ALL
		.into_iter()
		.map(|r| (option_key(&Repeat::ALL, r), repeat_label(r).into()))
		.collect();
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Repeat",
		SettingField::dropdown(
			options,
			move |cx| option_key(&Repeat::ALL, read.read(cx).settings.repeat),
			move |key, cx| {
				if let Some(repeat) = option_from_key(&Repeat::ALL, &key) {
					update_state(&write, cx, |s| {
						s.update_settings(|settings| settings.repeat = repeat)
					});
				}
			},
		),
	)
}

fn repeat_label(repeat: Repeat) -> &'static str {
	match repeat {
		Repeat::Off => "Off",
		Repeat::All => "Whole playlist",
		Repeat::One => "Current track",
	}
}

// ----- Music library -----

fn library_page(ctx: &Ctx) -> SettingPage {
	let folders = ctx.state.clone();
	let add = ctx.state.clone();
	let unavailable = ctx.state.clone();
	let rescan = ctx.state.clone();
	let replaygain = ctx.clone();
	SettingPage::new(LIBRARY_PAGE)
		.group(
			SettingGroup::new()
				.title("Music folders")
				.description(
					"Audious looks for music in these folders and everything inside them. \
					 Changes rescan your library straight away.",
				)
				.item(SettingItem::render(move |_, cx| {
					music_folder_list(&folders, cx)
				}))
				.item(SettingItem::new(
					"Add a music folder",
					SettingField::render(move |_, _| {
						let state = add.clone();
						Button::new("add-music-folder")
							.focusable()
							.icon(IconName::Plus)
							.label("Add Music Folder…")
							.outline()
							.small()
							.on_click(move |_, _, cx| pick_music_folders(state.clone(), cx))
					}),
				))
				.item(
					SettingItem::new(
						"Remove unavailable tracks",
						SettingField::render(move |_, _| {
							let state = unavailable.clone();
							Button::new("remove-unavailable-tracks")
								.focusable()
								.label("Remove")
								.outline()
								.small()
								.on_click(move |_, window, cx| {
									remove_unavailable_tracks(&state, window, cx)
								})
						}),
					)
					.description(
						"Removes the greyed-out tracks from every playlist: tracks added from \
						 the library whose music folder has since been removed.",
					),
				),
		)
		.group(
			SettingGroup::new()
				.title("Scanning")
				.item(SettingItem::new(
					"Rescan music library",
					SettingField::render(move |_, cx| rescan_field(&rescan, cx)),
				))
				.item(
					SettingItem::new(
						"Measure ReplayGain for untagged tracks",
						SettingField::render(move |_, cx| replaygain_scan_field(&replaygain, cx)),
					)
					.description(
						"Works out ReplayGain values for tracks whose tags don't have them. \
						 Your music files are not changed. Available once the library scan \
						 has reached every music folder. Uses half as many threads as the \
						 library scan, so playback stays smooth while it runs.",
					),
				),
		)
}

/// The "Rescan" button, greyed out with the reason beside it while a library or ReplayGain
/// scan runs.
fn rescan_field(state: &Entity<AppState>, cx: &App) -> gpui::Div {
	let theme = cx.theme().clone();
	let blocked = rescan_blocked(state.read(cx));
	let state = state.clone();
	let button = Button::new("rescan-library")
		.focusable()
		.label("Rescan")
		.disabled(blocked.is_some())
		.on_click(move |_, _, cx| bridge::rescan_library(&state, cx));
	h_flex()
		.gap_2()
		.when_some(blocked, |row, reason| {
			row.child(
				div()
					.text_sm()
					.text_color(theme.muted_foreground)
					.child(reason),
			)
		})
		.child(button.outline().small())
}

/// The ReplayGain scan's status line and its button: "Scan ReplayGain", or "Cancel" while it
/// runs. Once an earlier scan has measured every track that needs it, the button says
/// "Rescan" and asks before throwing those results away. While the button is off, the status
/// line says why.
fn replaygain_scan_field(ctx: &Ctx, cx: &App) -> gpui::Div {
	let theme = cx.theme().clone();
	let s = ctx.state.read(cx);
	let running = s.replaygain_scan.is_some();
	let text = replaygain_status_line(s);
	let take_focus = take_refocus(ctx, Refocus::ReplayGainScan);
	let button = if running {
		let state = ctx.state.clone();
		Button::new("replaygain-scan")
			.focusable()
			.label("Cancel")
			.on_click(move |_, _, cx| bridge::cancel_replaygain_scan(&state, cx))
	} else if replaygain_already_measured(s) {
		let ctx = ctx.clone();
		Button::new("replaygain-scan")
			.focusable()
			.label("Rescan")
			.disabled(replaygain_scan_blocked(s).is_some())
			.on_click(move |_, _, cx| confirm_replaygain_rescan_later(&ctx, cx))
	} else {
		let state = ctx.state.clone();
		Button::new("replaygain-scan")
			.focusable()
			.label("Scan ReplayGain")
			.disabled(replaygain_scan_blocked(s).is_some())
			.on_click(move |_, _, cx| bridge::start_replaygain_scan(&state, false, cx))
	};
	h_flex()
		.gap_2()
		.when_some(text, |row, text| {
			row.child(
				div()
					.text_sm()
					.text_color(theme.muted_foreground)
					.child(text),
			)
		})
		.child(button.outline().small().take_focus(take_focus))
}

/// Ask before rescanning ReplayGain. Runs just after the current click, because opening a
/// dialog needs the window, which is busy handling the click right now.
fn confirm_replaygain_rescan_later(ctx: &Ctx, cx: &mut App) {
	let (window, ctx) = (ctx.window, ctx.clone());
	cx.defer(move |cx| {
		let _ = window.update(cx, |_, window, cx| {
			confirm_replaygain_rescan(ctx, window, cx)
		});
	});
}

/// The "Rescan ReplayGain?" dialog. It takes the Settings popup's place while it is open;
/// either button brings Settings back on the Music Library page, and so does Esc (which
/// answers No) while a button has the keyboard. The other keys are the usual popup ones (see
/// `ui/overlay.rs`): W/S, ↑/↓ or Tab move between No and Yes, F, Space or Enter press one.
fn confirm_replaygain_rescan(ctx: Ctx, window: &mut Window, cx: &mut App) {
	window.open_dialog(cx, move |dialog, window, cx| {
		let (yes, no, escape) = (ctx.clone(), ctx.clone(), ctx.clone());
		dialog
			.title("Rescan ReplayGain?")
			.w(scaled_px(460., window))
			.child(
				v_flex()
					.gap_4()
					// Handled here, before the dialog's own Esc, which would close Settings too.
					.on_action(move |_: &CloseDialog, window, cx| {
						return_to_settings(
							&escape,
							LIBRARY_PAGE,
							Refocus::ReplayGainScan,
							window,
							cx,
						)
					})
					.child(div().text_sm().child(
						"Every track already has ReplayGain values. Rescanning throws away the \
					 values measured by earlier scans and measures every track without \
					 ReplayGain tags again.",
					))
					.child(
						div()
							.text_sm()
							.text_color(cx.theme().muted_foreground)
							.child(
								"If you stop the rescan part-way, tracks it hasn't reached yet play \
							 without ReplayGain until you scan again. Your music files are not \
							 changed.",
							),
					)
					.child(
						button_row()
							.justify_end()
							.child(
								Button::new("replaygain-rescan-no")
									.focusable()
									.label("No")
									.outline()
									.small()
									.on_click(move |_, window, cx| {
										return_to_settings(
											&no,
											LIBRARY_PAGE,
											Refocus::ReplayGainScan,
											window,
											cx,
										)
									}),
							)
							.child(
								Button::new("replaygain-rescan-yes")
									.focusable()
									.label("Yes")
									.outline()
									.small()
									.on_click(move |_, window, cx| {
										bridge::start_replaygain_scan(&yes.state, true, cx);
										return_to_settings(
											&yes,
											LIBRARY_PAGE,
											Refocus::ReplayGainScan,
											window,
											cx,
										);
									}),
							),
					),
			)
	});
}

/// One row per music folder, each with a button to remove it.
fn music_folder_list(state: &Entity<AppState>, cx: &App) -> gpui::Div {
	let theme = cx.theme().clone();
	let roots = state.read(cx).settings.music_roots.clone();
	if roots.is_empty() {
		return v_flex().child(
			div()
				.text_sm()
				.text_color(theme.muted_foreground)
				.child("No music folders yet. Add one to fill your library."),
		);
	}
	v_flex()
		.w_full()
		.gap_1()
		.children(roots.into_iter().enumerate().map(|(index, folder)| {
			let state = state.clone();
			h_flex()
				.w_full()
				.gap_2()
				.px_2()
				.py_1()
				.rounded_md()
				.bg(theme.secondary)
				.child(
					Icon::new(IconName::Music)
						.small()
						.text_color(theme.muted_foreground),
				)
				.child(
					div()
						.flex_1()
						.min_w_0()
						.truncate()
						.text_sm()
						.child(folder.display().to_string()),
				)
				.child(
					Button::new(("remove-music-folder", index))
						.focusable()
						.icon(IconName::Close)
						.ghost()
						.xsmall()
						.tooltip("Remove this folder from the library")
						.on_click(move |_, _, cx| remove_music_folder(&state, index, cx)),
				)
		}))
}

/// Opens the desktop's folder picker; the chosen folders are added to the music library.
fn pick_music_folders(state: Entity<AppState>, cx: &mut App) {
	let picked = cx.prompt_for_paths(PathPromptOptions {
		files: false,
		directories: true,
		multiple: true,
		prompt: Some("Add Music Folder".into()),
	});
	// The picker runs asynchronously; this task waits for the answer without blocking the UI.
	cx.spawn(async move |cx| {
		let Ok(Ok(Some(folders))) = picked.await else {
			return;
		};
		// Fails only if the app closed while the picker was open; then there is nothing to add to.
		let _ = cx.update(|cx| add_music_folders(&state, folders, cx));
	})
	.detach();
}

/// Adds folders to the library and rescans it if anything changed. Returns how many folders
/// were new (folders already in the library are skipped).
pub(crate) fn add_music_folders(
	state: &Entity<AppState>,
	folders: Vec<PathBuf>,
	cx: &mut App,
) -> usize {
	log::info!("music folders picked: {folders:?}");
	let mut added = 0;
	update_state(state, cx, |s| {
		for folder in folders {
			if s.settings.add_music_folder(folder) {
				added += 1;
			}
		}
		// Playlist tracks in a folder that came back can be played again.
		s.refresh_unavailable();
	});
	log_music_folders(state, cx);
	if added > 0 {
		bridge::start_library(state, cx);
	}
	added
}

/// Removes the folder at `index` from the library and rescans it.
fn remove_music_folder(state: &Entity<AppState>, index: usize, cx: &mut App) {
	let mut removed = false;
	update_state(state, cx, |s| {
		removed = s.settings.remove_music_folder(index);
		// Playlist tracks added from that folder are skipped from now on.
		s.refresh_unavailable();
	});
	log_music_folders(state, cx);
	if removed {
		bridge::start_library(state, cx);
	}
}

/// Removes the unavailable (greyed-out) tracks from every playlist and says how many went.
fn remove_unavailable_tracks(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
	let removed = update_state(state, cx, |s| s.remove_unavailable_tracks());
	let note = match removed {
		0 => Notification::info("No unavailable tracks to remove"),
		1 => Notification::info("Removed 1 unavailable track"),
		n => Notification::info(format!("Removed {n} unavailable tracks")),
	};
	window.push_notification(note, cx);
}

/// Logs the current folder list (see it with `RUST_LOG=info`).
fn log_music_folders(state: &Entity<AppState>, cx: &App) {
	log::info!("music folders: {:?}", state.read(cx).settings.music_roots);
}

// ----- Song info -----

fn song_info_page() -> SettingPage {
	SettingPage::new("Song Info").group(
		SettingGroup::new()
			.title("Now playing")
			.item(placeholder_switch("Show release art"))
			.item(placeholder_switch("Fetch lyrics online"))
			.item(placeholder_switch("Show stream details in the title bar")),
	)
}

// ----- Accessibility -----

fn accessibility_page(ctx: &Ctx) -> SettingPage {
	SettingPage::new("Accessibility").group(
		SettingGroup::new()
			.title("General")
			.item(accessible_mode_item(ctx)),
	)
}

/// The "Accessible mode" switch, modelled on Zed's setting of the same name.
fn accessible_mode_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Accessible mode",
		SettingField::switch(
			move |cx| read.read(cx).settings.accessible_mode,
			move |on, cx| update_state(&write, cx, |s| s.settings.accessible_mode = on),
		),
	)
	.description(
		"Keeps parts of the interface that normally fold away open and reachable with the \
		 keyboard. For now this keeps every section of the Settings sidebar open. Screen \
		 readers can't read Audious yet.",
	)
}

// ----- Advanced -----

fn advanced_page(ctx: &Ctx) -> SettingPage {
	SettingPage::new("Advanced")
		.group(
			SettingGroup::new()
				.title("UI")
				.item(dim_when_paused_item(ctx))
				.item(dim_intensity_item(ctx)),
		)
		.group(
			SettingGroup::new()
				.title("Playback")
				.item(true_shuffle_item(ctx)),
		)
		.group(
			SettingGroup::new()
				.title("Visualizer")
				.item(slow_unfocused_item(ctx)),
		)
		.group(
			SettingGroup::new()
				.title("Cover art cache")
				.description(
					"Audious keeps a copy of each release's cover on this computer, so a cover it has \
				 shown before appears straight away, even when your music is on a network share. \
				 The copies are kept in ~/.cache/audious/covers; when they reach the limit, the \
				 covers that haven't been shown for the longest are removed.",
				)
				.item(cover_cache_limit_item(ctx)),
		)
}

fn dim_when_paused_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Dim the window when paused or stopped",
		SettingField::switch(
			move |cx| read.read(cx).settings.dim_when_paused,
			move |on, cx| update_state(&write, cx, |s| s.settings.dim_when_paused = on),
		),
	)
	.description(
		"Darkens the whole window by a fifth while music is paused or stopped, and fades it \
		 back to full brightness when playback starts.",
	)
}

/// The slider's three stops, weak to strong.
const DIM_STEP: f32 = 0.05;

/// Creates the dimming strength slider, set to the saved value, and connects it to the app
/// state so moving it changes the dimming at once.
fn new_dim_slider(state: &Entity<AppState>, cx: &mut App) -> Entity<SliderState> {
	let saved = state.read(cx).settings.dim_strength();
	let slider = cx.new(|_| {
		SliderState::new()
			.min(DIM_WEAK)
			.max(DIM_STRONG)
			.step(DIM_STEP)
			.wheel_step(DIM_STEP)
			.default_value(saved)
	});
	let state = state.clone();
	// The subscription ends by itself when the slider is dropped along with the popup.
	cx.subscribe(&slider, move |_, event: &SliderEvent, cx| {
		let (SliderEvent::Change(value) | SliderEvent::Release(value)) = *event;
		update_state(&state, cx, |s| {
			s.settings.dim_intensity = clamp_dim_strength(value)
		});
	})
	.detach();
	slider
}

/// The name shown beside the dimming slider for a strength.
fn dim_strength_label(strength: f32) -> &'static str {
	match clamp_dim_strength(strength) {
		s if s <= DIM_WEAK => "Weak",
		s if s >= DIM_STRONG => "Strong",
		_ => "Medium",
	}
}

fn dim_intensity_item(ctx: &Ctx) -> SettingItem {
	let (state, dim_slider) = (ctx.state.clone(), ctx.dim_slider.clone());
	let slider = dim_slider.clone();
	SettingItem::new(
		"Intensity",
		SettingField::render(move |_, cx| {
			// Dimmed (and ignoring the mouse) while the dimming is switched off.
			let on = state.read(cx).settings.dim_when_paused;
			let value = dim_slider.read(cx).value();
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
						.flex_shrink_0()
						.w(rems_from_px(DIM_READOUT_WIDTH))
						.text_sm()
						.text_color(readout)
						.child(dim_strength_label(value)),
				)
				.child(
					div()
						.w(rems_from_px(DIM_SLIDER_WIDTH))
						.child(Slider::new(&dim_slider).disabled(!on)),
				)
		}),
	)
	.description("Weak, medium or strong: how dark the window gets while it is dimmed.")
	// Left and Right nudge the slider when the row has keyboard focus.
	.on_step(move |up, cx| slider.update(cx, |slider, cx| slider.nudge(up, cx)))
}

/// Widths of the dimming slider and its word, in pixels.
const DIM_SLIDER_WIDTH: f32 = 140.0;
const DIM_READOUT_WIDTH: f32 = 56.0;

fn true_shuffle_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"True Shuffle",
		SettingField::switch(
			move |cx| read.read(cx).settings.true_shuffle,
			move |on, cx| update_state(&write, cx, |s| s.set_true_shuffle(on)),
		),
	)
	.description(
		"With shuffle on, each next track is picked at random from the whole playlist, even \
		 one that has just played; only the track playing now is left out. When this is off, \
		 shuffle plays every track once before any of them comes round again.",
	)
}

fn slow_unfocused_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Slow down when unfocused",
		SettingField::switch(
			move |cx| read.read(cx).settings.visualizer_slow_unfocused,
			move |on, cx| update_state(&write, cx, |s| s.settings.visualizer_slow_unfocused = on),
		),
	)
	.description(
		"Draws the visualizer at 30 frames per second while you are using another window, to \
		 save power. The full-screen visualizer always keeps its normal speed.",
	)
}

/// Limits and step for the cover cache size field, in megabytes.
const COVER_CACHE_FIELD: NumberFieldOptions = NumberFieldOptions {
	min: 50.0,
	max: 10_000.0,
	step: 50.0,
};

fn cover_cache_limit_item(ctx: &Ctx) -> SettingItem {
	let (read, write) = (ctx.state.clone(), ctx.state.clone());
	SettingItem::new(
		"Size limit (MB)",
		SettingField::number_input(
			COVER_CACHE_FIELD,
			move |cx| f64::from(read.read(cx).settings.cover_cache_mb),
			move |mb, cx| {
				let mb = cover_cache_mb(mb);
				update_state(&write, cx, |s| s.settings.cover_cache_mb = mb);
				// A lower limit takes effect now, not only when the next new cover is stored.
				// Deleting files is disk work, so it runs off the UI thread.
				cx.background_spawn(async move {
					if let Err(e) = audious_library::CoverCache::new(mb).trim() {
						log::warn!("trimming the cover cache: {e}");
					}
				})
				.detach();
			},
		),
	)
	.description(
		"A cover is usually 0.1 to 1 MB, so 500 MB holds the covers of hundreds to thousands of releases.",
	)
}

/// A value from the size field as whole megabytes, kept within the field's range.
fn cover_cache_mb(value: f64) -> u32 {
	if !value.is_finite() {
		return audious_library::cover_cache::DEFAULT_LIMIT_MB;
	}
	value
		.round()
		.clamp(COVER_CACHE_FIELD.min, COVER_CACHE_FIELD.max) as u32
}

// ----- About -----

/// The last page: the same text as the About popup, so it can be read without leaving Settings.
fn about_page() -> SettingPage {
	SettingPage::new("About")
		.heading("About Audious")
		.heading_note(about_dialog::PRONUNCIATION)
		.group(SettingGroup::new().item(SettingItem::render_in_page(about_dialog::body)))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_custom_swatch_is_always_there_and_empty_until_a_color_is_picked() {
		let mut settings = AppSettings::default();
		let empty = blur_scope_swatch_colors(&settings);
		let picked_color = 0x12_34_56;
		settings.set_blur_scope_custom_color(picked_color);
		let picked = blur_scope_swatch_colors(&settings);

		assert_eq!(empty.len(), picked.len(), "the row keeps its length");
		assert_eq!(empty.len(), VisualizerColor::ALL.len() + 1);
		assert_eq!(BLUR_SCOPE_SWATCHES.last(), Some(&VisualizerColor::Custom));
		assert_eq!(
			BLUR_SCOPE_SWATCHES[..VisualizerColor::ALL.len()],
			VisualizerColor::ALL
		);

		let (empty_custom, _) = empty.last().expect("a custom swatch");
		assert_eq!(empty_custom.a, 0.0, "transparent before a color is picked");
		let (picked_custom, label) = picked.last().expect("a custom swatch");
		assert_eq!(*picked_custom, gpui::Hsla::from(gpui::rgb(picked_color)));
		assert_eq!(label.as_ref(), "Custom");
	}

	#[test]
	fn dialog_keeps_window_shape() {
		let (w, h) = dialog_size(1600.0, 900.0);
		assert_eq!((w, h), (1200.0, 675.0));
		assert!((w / h - 1600.0 / 900.0).abs() < 0.001);

		// Portrait window: the popup is tall too.
		let (w, h) = dialog_size(600.0, 1200.0);
		assert!(h > w);
	}

	#[test]
	fn dialog_has_a_minimum_but_fits_the_window() {
		assert_eq!(dialog_size(400.0, 300.0), (360.0, 280.0));
		// Smaller than the minimum: never bigger than the window itself.
		assert_eq!(dialog_size(300.0, 200.0), (300.0, 200.0));
	}

	#[test]
	fn ui_scale_labels() {
		let labels: Vec<_> = UI_SCALES.into_iter().map(ui_scale_label).collect();
		assert_eq!(labels, ["1×", "1.125×", "1.25×", "1.5×", "2×", "3×", "4×"]);
	}

	#[test]
	fn option_keys_round_trip() {
		for r in Repeat::ALL {
			assert_eq!(
				option_from_key(&Repeat::ALL, &option_key(&Repeat::ALL, r)),
				Some(r)
			);
		}
		for mode in ReplayGain::ALL {
			let key = option_key(&ReplayGain::ALL, mode);
			assert_eq!(option_from_key(&ReplayGain::ALL, &key), Some(mode));
		}
		assert_eq!(option_from_key(&Repeat::ALL, "sometimes"), None);
		assert_eq!(option_from_key(&Repeat::ALL, "3"), None, "past the end");
	}

	#[test]
	fn history_lengths_are_whole_plays_within_range() {
		assert_eq!(history_limit(100.0), 100);
		assert_eq!(history_limit(49.6), 50);
		assert_eq!(history_limit(0.0), 10);
		assert_eq!(history_limit(5000.0), 1000);
		assert_eq!(history_limit(f64::NAN), 100);
	}

	#[test]
	fn cover_cache_sizes_are_whole_megabytes_within_range() {
		assert_eq!(cover_cache_mb(500.0), 500);
		assert_eq!(cover_cache_mb(749.6), 750);
		assert_eq!(cover_cache_mb(1.0), 50, "never below the minimum");
		assert_eq!(cover_cache_mb(1e9), 10_000, "never above the maximum");
		assert_eq!(cover_cache_mb(f64::NAN), 500, "nonsense gives the default");
	}

	#[test]
	fn db_values_snap_to_half_steps_within_range() {
		assert_eq!(snap_db(0.3), 0.5);
		assert_eq!(snap_db(-7.8), -8.0);
		assert_eq!(snap_db(4.5), 4.5);
		assert_eq!(snap_db(99.0), 15.0);
		assert_eq!(snap_db(-99.0), -15.0);
		assert_eq!(snap_db(f32::NAN), 0.0);
	}
}
