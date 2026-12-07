//! The colours and fonts every view draws with.
//!
//! There is one [`Theme`] for the whole app, stored as a GPUI *global* (a value the app keeps
//! once and any code with access to the app can read). Views read it with `cx.theme()`, which
//! the [`ActiveTheme`] trait provides. `crate::theme::apply` builds a new one whenever the user
//! picks a theme.

use gpui::{App, Global, Hsla, Pixels, Rgba, SharedString, hsla, px};

/// Colours and fonts for the whole app. Only the fields the views actually use are here.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
	/// Whether this is a dark theme.
	pub dark: bool,
	/// Whether the theme wants the desktop blurred behind its see-through colours (Zed's
	/// `"background.appearance": "blurred"`).
	pub blurred: bool,
	/// The window's own colour, painted behind everything (Zed's `background`). In translucent
	/// themes the panels are see-through and this shows through them.
	pub window_background: Hsla,
	/// Main background (playlist, editor-like areas).
	pub background: Hsla,
	/// Normal text.
	pub foreground: Hsla,
	/// Background of subtle elements, e.g. a filled bar track.
	pub muted: Hsla,
	/// Secondary text: durations, hints, labels.
	pub muted_foreground: Hsla,
	/// Accent colour: the playing track, the visualizer, links.
	pub primary: Hsla,
	/// A faint wash of the accent colour: the unplayed part of the seek bar, the selected tab.
	/// Use it for any "soft accent" background so they all match.
	pub primary_track: Hsla,
	/// Background of secondary controls.
	pub secondary: Hsla,
	/// Lines between areas.
	pub border: Hsla,
	/// Side panels (library, docks).
	pub sidebar: Hsla,
	/// Edges of side panels.
	pub sidebar_border: Hsla,
	/// A list row under the mouse.
	pub list_hover: Hsla,
	/// The selected list row.
	pub list_active: Hsla,
	/// Background of the playlist tab strip.
	pub tab_bar: Hsla,
	/// Background of the selected tab, joined to the content below it.
	pub tab_active: Hsla,
	/// Background of table headers (playlist column titles).
	pub table_head: Hsla,
	/// Text of table headers.
	pub table_head_foreground: Hsla,
	/// A table row under the mouse.
	pub table_hover: Hsla,
	/// The selected table row.
	pub table_active: Hsla,
	/// Window title bar.
	pub title_bar: Hsla,
	/// Status bar at the bottom.
	pub status_bar: Hsla,
	/// Top edge of the status bar.
	pub status_bar_border: Hsla,
	/// Background of popups and menus.
	pub popover: Hsla,
	/// Text in popups and menus.
	pub popover_foreground: Hsla,
	/// Highlight shown while files are dragged over the window.
	pub drop_target: Hsla,
	/// "It worked" colour.
	pub success: Hsla,
	/// "Careful" colour.
	pub warning: Hsla,
	/// "Something went wrong" colour.
	pub danger: Hsla,
	/// Font for normal text.
	pub font_family: SharedString,
	/// Font for numbers and technical details (sample rates, formats).
	pub mono_font_family: SharedString,
	/// Normal text size.
	pub font_size: Pixels,
}

impl Global for Theme {}

/// Lets any code holding the app (`App`, or a view's `Context`, which wraps it) call
/// `cx.theme()`.
///
/// A *trait* is a set of methods a type promises to provide; implementing this one for `App`
/// adds the `theme()` method to it.
pub trait ActiveTheme {
	/// The current theme.
	fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
	fn theme(&self) -> &Theme {
		self.global::<Theme>()
	}
}

/// The text size used when the user's Zed settings don't choose one.
const DEFAULT_FONT_SIZE: f32 = 16.0;

/// How strong the soft accent wash (`Theme::primary_track`) is: 0.0 is invisible, 1.0 the full
/// accent colour. This is the look of the seek bar's unplayed part.
const PRIMARY_TRACK_OPACITY: f32 = 0.2;

/// GPUI's name for the desktop's normal interface font.
const SYSTEM_UI_FONT: &str = ".SystemUIFont";

impl Theme {
	/// Build a theme from a theme file's colours.
	///
	/// `color` looks up a colour key such as `"panel.background"` (theme files use the colour
	/// names of Zed's theme format) and returns `None` if the theme doesn't define it. For each
	/// of our colours several keys are tried in order, so
	/// a theme that leaves one out still gets a sensible colour. Fonts start at their defaults;
	/// the caller sets them afterwards.
	pub fn from_colors(dark: bool, color: impl Fn(&str) -> Option<Hsla>) -> Self {
		// The first of `keys` the theme defines, else `fallback`.
		let pick =
			|keys: &[&str], fallback: Hsla| keys.iter().find_map(|k| color(k)).unwrap_or(fallback);

		// Every theme defines these; the fallbacks only matter for a broken theme file.
		let (light, dark_grey) = (hsla(0., 0., 0.98, 1.), hsla(0., 0., 0.16, 1.));
		let (bg_fallback, text_fallback) = if dark {
			(dark_grey, light)
		} else {
			(light, dark_grey)
		};
		let text = pick(&["text"], text_fallback);
		let window_bg = pick(&["background"], bg_fallback);
		let editor_bg = pick(&["editor.background"], window_bg);
		let panel_bg = pick(&["panel.background", "surface.background"], window_bg);
		let muted_text = pick(&["text.muted"], text.opacity(0.7));
		let accent = pick(&["text.accent"], text);
		let border = pick(&["border"], muted_text.opacity(0.3));
		let element = pick(&["element.background"], panel_bg);
		let hover = pick(
			&["ghost_element.hover", "element.hover"],
			text.opacity(0.08),
		);
		let selected = pick(
			&["ghost_element.selected", "element.selected"],
			text.opacity(0.15),
		);

		Self {
			dark,
			blurred: false,
			window_background: window_bg,
			background: editor_bg,
			foreground: text,
			muted: element,
			muted_foreground: muted_text,
			primary: accent,
			primary_track: accent.opacity(PRIMARY_TRACK_OPACITY),
			secondary: element,
			border,
			sidebar: panel_bg,
			sidebar_border: border,
			list_hover: hover,
			list_active: selected,
			tab_bar: pick(&["tab_bar.background"], panel_bg),
			tab_active: accent.opacity(PRIMARY_TRACK_OPACITY), // same as `primary_track`
			table_head: pick(&["tab_bar.background"], panel_bg),
			table_head_foreground: muted_text,
			table_hover: hover,
			table_active: selected,
			title_bar: pick(&["title_bar.background"], window_bg),
			status_bar: pick(&["status_bar.background"], window_bg),
			status_bar_border: border,
			popover: pick(
				&["elevated_surface.background", "surface.background"],
				panel_bg,
			),
			popover_foreground: text,
			drop_target: pick(&["drop_target.background"], accent.opacity(0.2)),
			success: pick(&["success"], hsla(0.25, 0.4, 0.55, 1.)),
			warning: pick(&["warning"], hsla(0.11, 0.6, 0.65, 1.)),
			danger: pick(&["error"], hsla(0.0, 0.5, 0.6, 1.)),
			font_family: SYSTEM_UI_FONT.into(),
			mono_font_family: SYSTEM_UI_FONT.into(),
			font_size: px(DEFAULT_FONT_SIZE),
		}
	}
}

/// A colour part way between `from` and `to`: `t` = 0.0 gives `from`, 1.0 gives `to`. Mixes
/// red, green and blue separately, so a fade doesn't swing through other hues on the way.
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
	let t = t.clamp(0.0, 1.0);
	let (a, b) = (Rgba::from(from), Rgba::from(to));
	let lerp = |x: f32, y: f32| x + (y - x) * t;
	Rgba {
		r: lerp(a.r, b.r),
		g: lerp(a.g, b.g),
		b: lerp(a.b, b.b),
		a: lerp(a.a, b.a),
	}
	.into()
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::collections::HashMap;

	fn lookup(pairs: &[(&str, Hsla)]) -> impl Fn(&str) -> Option<Hsla> {
		let map: HashMap<String, Hsla> = pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect();
		move |key| map.get(key).copied()
	}

	#[test]
	fn mix_goes_from_one_colour_to_the_other() {
		let black = hsla(0., 0., 0., 1.);
		let white = hsla(0., 0., 1., 1.);
		assert_eq!(Rgba::from(mix(black, white, 0.0)), Rgba::from(black));
		assert_eq!(Rgba::from(mix(black, white, 1.0)), Rgba::from(white));
		let grey = Rgba::from(mix(black, white, 0.5));
		assert!((grey.r - 0.5).abs() < 0.01 && (grey.b - 0.5).abs() < 0.01);
		assert_eq!(
			Rgba::from(mix(black, white, 2.0)),
			Rgba::from(white),
			"t is clamped"
		);
	}
	#[test]
	fn uses_the_matching_zed_keys() {
		let red = hsla(0., 1., 0.5, 1.);
		let blue = hsla(0.66, 1., 0.5, 1.);
		let green = hsla(0.33, 1., 0.5, 1.);
		let theme = Theme::from_colors(
			true,
			lookup(&[
				("text.accent", red),
				("panel.background", blue),
				("ghost_element.hover", green),
			]),
		);
		assert_eq!(theme.primary, red);
		assert_eq!(theme.sidebar, blue);
		assert_eq!(theme.list_hover, green);
		assert_eq!(theme.table_hover, green);
	}

	#[test]
	fn selected_tab_matches_the_seek_bar_track() {
		let red = hsla(0., 1., 0.5, 1.);
		let theme = Theme::from_colors(true, lookup(&[("text.accent", red)]));
		assert_eq!(theme.primary_track, red.opacity(0.2));
		assert_eq!(theme.tab_active, theme.primary_track);
	}

	#[test]
	fn missing_keys_fall_back_along_the_chain() {
		let grey = hsla(0., 0., 0.3, 1.);
		let white = hsla(0., 0., 1., 1.);
		let theme = Theme::from_colors(true, lookup(&[("background", grey), ("text", white)]));
		// No editor/panel/title-bar colours: they all use the window background.
		assert_eq!(theme.window_background, grey);
		assert_eq!(theme.background, grey);
		assert_eq!(theme.sidebar, grey);
		assert_eq!(theme.title_bar, grey);
		// No accent: falls back to the text colour.
		assert_eq!(theme.primary, white);
		// No drop-target colour: a faint accent.
		assert_eq!(theme.drop_target, white.opacity(0.2));
	}

	#[test]
	fn second_key_is_used_when_the_first_is_missing() {
		let teal = hsla(0.5, 1., 0.5, 1.);
		let theme = Theme::from_colors(false, lookup(&[("surface.background", teal)]));
		assert_eq!(theme.sidebar, teal);
		assert_eq!(theme.popover, teal);
	}

	#[test]
	fn empty_theme_still_has_readable_text() {
		let dark = Theme::from_colors(true, |_| None);
		let light = Theme::from_colors(false, |_| None);
		assert!(dark.foreground.l > dark.background.l);
		assert!(light.foreground.l < light.background.l);
	}
}
