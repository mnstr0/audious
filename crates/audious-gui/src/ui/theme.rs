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
	/// Whether the theme wants the desktop blurred behind its see-through colours (a theme
	/// file's `"blur": true`).
	pub blurred: bool,
	/// The window's own colour, painted behind everything. In translucent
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
	/// Serif font for reading longer text (lyrics): the UI font's serif sister when one is
	/// installed, else a common serif font, else the UI font.
	pub serif_font_family: SharedString,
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

/// The normal text size.
const DEFAULT_FONT_SIZE: f32 = 16.0;

/// How strong the soft accent wash (`Theme::primary_track`) is: 0.0 is invisible, 1.0 the full
/// accent colour. This is the look of the seek bar's unplayed part.
const PRIMARY_TRACK_OPACITY: f32 = 0.2;

/// The "it worked" colour (a soft green) for themes that don't set `success`.
pub const DEFAULT_SUCCESS: Hsla = Hsla {
	h: 0.25,
	s: 0.4,
	l: 0.55,
	a: 1.,
};
/// The "careful" colour (a soft orange) for themes that don't set `warning`.
pub const DEFAULT_WARNING: Hsla = Hsla {
	h: 0.11,
	s: 0.6,
	l: 0.65,
	a: 1.,
};
/// The "something went wrong" colour (a soft red) for themes that don't set `danger`.
pub const DEFAULT_DANGER: Hsla = Hsla {
	h: 0.0,
	s: 0.5,
	l: 0.6,
	a: 1.,
};

/// GPUI's name for the desktop's normal interface font.
const SYSTEM_UI_FONT: &str = ".SystemUIFont";

/// Every colour name a theme file may set: the colour fields of [`Theme`], with the same names.
pub const COLOR_KEYS: &[&str] = &[
	"window_background",
	"background",
	"foreground",
	"muted",
	"muted_foreground",
	"primary",
	"primary_track",
	"secondary",
	"border",
	"sidebar",
	"sidebar_border",
	"list_hover",
	"list_active",
	"tab_bar",
	"tab_active",
	"table_head",
	"table_head_foreground",
	"table_hover",
	"table_active",
	"title_bar",
	"status_bar",
	"status_bar_border",
	"popover",
	"popover_foreground",
	"drop_target",
	"success",
	"warning",
	"danger",
];

impl Theme {
	/// Build a theme from a theme file's colours.
	///
	/// `color` looks up one of [`COLOR_KEYS`], such as `"sidebar"`, and returns `None` if the
	/// theme doesn't set it. A colour that isn't set is worked out from the others (the table
	/// head uses the tab bar's colour, hover is a faint wash of the text colour, and so on), so a
	/// theme only needs the few colours it cares about. Fonts start at their defaults; the
	/// caller sets them afterwards, and `blurred` too.
	pub fn from_colors(dark: bool, color: impl Fn(&str) -> Option<Hsla>) -> Self {
		// The theme's colour for `key`, else `fallback`.
		let pick = |key: &str, fallback: Hsla| color(key).unwrap_or(fallback);

		// Plain grey and off-white, for a theme that sets neither text nor background.
		let (light, dark_grey) = (hsla(0., 0., 0.98, 1.), hsla(0., 0., 0.16, 1.));
		let (bg_fallback, text_fallback) = if dark {
			(dark_grey, light)
		} else {
			(light, dark_grey)
		};
		let foreground = pick("foreground", text_fallback);
		let window_background = pick("window_background", bg_fallback);
		let sidebar = pick("sidebar", window_background);
		let muted_foreground = pick("muted_foreground", foreground.opacity(0.7));
		let primary = pick("primary", foreground);
		let primary_track = pick("primary_track", primary.opacity(PRIMARY_TRACK_OPACITY));
		let border = pick("border", muted_foreground.opacity(0.3));
		let muted = pick("muted", sidebar);
		let list_hover = pick("list_hover", foreground.opacity(0.08));
		let list_active = pick("list_active", foreground.opacity(0.15));
		let tab_bar = pick("tab_bar", sidebar);

		Self {
			dark,
			blurred: false,
			window_background,
			background: pick("background", window_background),
			foreground,
			muted,
			muted_foreground,
			primary,
			primary_track,
			secondary: pick("secondary", muted),
			border,
			sidebar,
			sidebar_border: pick("sidebar_border", border),
			list_hover,
			list_active,
			tab_bar,
			tab_active: pick("tab_active", primary_track),
			table_head: pick("table_head", tab_bar),
			table_head_foreground: pick("table_head_foreground", muted_foreground),
			table_hover: pick("table_hover", list_hover),
			table_active: pick("table_active", list_active),
			title_bar: pick("title_bar", window_background),
			status_bar: pick("status_bar", window_background),
			status_bar_border: pick("status_bar_border", border),
			popover: pick("popover", sidebar),
			popover_foreground: pick("popover_foreground", foreground),
			drop_target: pick("drop_target", primary.opacity(0.2)),
			success: pick("success", DEFAULT_SUCCESS),
			warning: pick("warning", DEFAULT_WARNING),
			danger: pick("danger", DEFAULT_DANGER),
			font_family: SYSTEM_UI_FONT.into(),
			mono_font_family: SYSTEM_UI_FONT.into(),
			serif_font_family: SYSTEM_UI_FONT.into(),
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
	fn uses_the_matching_colour_keys() {
		let red = hsla(0., 1., 0.5, 1.);
		let blue = hsla(0.66, 1., 0.5, 1.);
		let green = hsla(0.33, 1., 0.5, 1.);
		let theme = Theme::from_colors(
			true,
			lookup(&[("primary", red), ("sidebar", blue), ("list_hover", green)]),
		);
		assert_eq!(theme.primary, red);
		assert_eq!(theme.sidebar, blue);
		assert_eq!(theme.list_hover, green);
		assert_eq!(theme.table_hover, green);
	}

	#[test]
	fn selected_tab_matches_the_seek_bar_track() {
		let red = hsla(0., 1., 0.5, 1.);
		let theme = Theme::from_colors(true, lookup(&[("primary", red)]));
		assert_eq!(theme.primary_track, red.opacity(0.2));
		assert_eq!(theme.tab_active, theme.primary_track);
	}

	#[test]
	fn missing_keys_fall_back_along_the_chain() {
		let grey = hsla(0., 0., 0.3, 1.);
		let white = hsla(0., 0., 1., 1.);
		let theme = Theme::from_colors(
			true,
			lookup(&[("window_background", grey), ("foreground", white)]),
		);
		// No content/sidebar/title-bar colours: they all use the window background.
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
	fn unset_colours_follow_the_one_they_come_from() {
		let teal = hsla(0.5, 1., 0.5, 1.);
		let theme = Theme::from_colors(false, lookup(&[("sidebar", teal)]));
		assert_eq!(theme.sidebar, teal);
		assert_eq!(theme.popover, teal);
		assert_eq!(theme.tab_bar, teal);
		assert_eq!(theme.table_head, teal, "via the tab bar");
		assert_eq!(theme.secondary, teal, "via muted");
	}

	#[test]
	fn every_colour_key_is_read() {
		// Give each key its own colour, then check each lands in a different field: a key
		// that `from_colors` forgot to read would leave two fields equal.
		let colour_for = |key: &str| {
			let index = COLOR_KEYS.iter().position(|k| *k == key)?;
			Some(hsla(index as f32 / COLOR_KEYS.len() as f32, 1., 0.5, 1.))
		};
		let t = Theme::from_colors(true, colour_for);
		let fields = [
			t.window_background,
			t.background,
			t.foreground,
			t.muted,
			t.muted_foreground,
			t.primary,
			t.primary_track,
			t.secondary,
			t.border,
			t.sidebar,
			t.sidebar_border,
			t.list_hover,
			t.list_active,
			t.tab_bar,
			t.tab_active,
			t.table_head,
			t.table_head_foreground,
			t.table_hover,
			t.table_active,
			t.title_bar,
			t.status_bar,
			t.status_bar_border,
			t.popover,
			t.popover_foreground,
			t.drop_target,
			t.success,
			t.warning,
			t.danger,
		];
		assert_eq!(fields.len(), COLOR_KEYS.len());
		for (field, key) in fields.iter().zip(COLOR_KEYS) {
			assert_eq!(Some(*field), colour_for(key), "{key}");
		}
	}

	#[test]
	fn empty_theme_still_has_readable_text() {
		let dark = Theme::from_colors(true, |_| None);
		let light = Theme::from_colors(false, |_| None);
		assert!(dark.foreground.l > dark.background.l);
		assert!(light.foreground.l < light.background.l);
	}
}
