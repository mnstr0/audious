//! Color themes, applied to the UI.
//!
//! A theme file holds one or more themes, in Audious's own format:
//!
//! ```json
//! {"themes": [{"name": "Night", "appearance": "dark", "blur": false,
//!     "colors": {"foreground": "#dce0e5ff", "background": "#282c33ff", ...}}]}
//! ```
//!
//! The color names are the fields of `crate::ui::Theme` (listed in
//! [`crate::ui::COLOR_KEYS`]); any left out are worked out from the others. The format is
//! described in `assets/themes/README.md`. Themes come from two places: the ones built into the
//! program (`assets/themes/`) and any the user puts in `~/.config/audious/themes/`. One Dark is
//! the default until the user picks another.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use audious_library::paths;

use gpui::{App, Global, Hsla, Rgba, SharedString};
use serde_json::Value;

use crate::cover::{self, DynamicColors, Tone};
use crate::system_font;
use crate::ui::{COLOR_KEYS, DEFAULT_DANGER, mix};

/// A color theme, loaded from a theme file.
#[derive(Debug, Clone)]
pub struct ColorTheme {
	pub name: String,
	pub dark: bool,
	/// Whether the desktop should be blurred behind the theme's see-through colors.
	pub blur: bool,
	/// Colors by name (see [`COLOR_KEYS`]). Only the ones the file sets.
	colors: HashMap<String, Hsla>,
}

impl ColorTheme {
	/// A color the theme sets, e.g. `"sidebar"`.
	pub fn color(&self, key: &str) -> Option<Hsla> {
		self.colors.get(key).copied()
	}
}

/// Parse `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub fn parse_hex(s: &str) -> Option<Hsla> {
	let hex = s.trim().strip_prefix('#')?;
	let value = match hex.len() {
		3 => {
			let expanded: String = hex.chars().flat_map(|c| [c, c]).collect();
			u32::from_str_radix(&expanded, 16).ok()? << 8 | 0xff
		}
		6 => u32::from_str_radix(hex, 16).ok()? << 8 | 0xff,
		8 => u32::from_str_radix(hex, 16).ok()?,
		_ => return None,
	};
	Some(Hsla::from(Rgba {
		r: ((value >> 24) & 0xff) as f32 / 255.0,
		g: ((value >> 16) & 0xff) as f32 / 255.0,
		b: ((value >> 8) & 0xff) as f32 / 255.0,
		a: (value & 0xff) as f32 / 255.0,
	}))
}

/// What came out of a theme file: the themes that could be read, and a message for each
/// problem found (an unknown key, a color that isn't valid, a theme without a name...).
#[derive(Debug, Default)]
pub struct ParsedThemes {
	pub themes: Vec<ColorTheme>,
	pub problems: Vec<String>,
}

/// Keys a theme file may have at the top, besides `themes`. They only describe the file.
const FILE_INFO_KEYS: &[&str] = &["source", "licence", "converted_from"];

/// Keys each theme may have.
const THEME_KEYS: &[&str] = &["name", "appearance", "blur", "colors"];

/// Parse a theme file (it may contain several themes, e.g. light and dark variants). Comments
/// and trailing commas are allowed. A theme with a problem in one color is still loaded, without
/// that color; a theme with no name or appearance is skipped.
pub fn parse_theme_file(text: &str) -> ParsedThemes {
	let mut out = ParsedThemes::default();
	let parsed = serde_json::from_str::<Value>(text).or_else(|_| json5::from_str::<Value>(text));
	let file = match parsed {
		Ok(Value::Object(file)) => file,
		Ok(_) => {
			out.problems.push("the file isn't a JSON object".into());
			return out;
		}
		Err(e) => {
			out.problems.push(format!("not valid JSON: {e}"));
			return out;
		}
	};
	for key in file.keys() {
		if key != "themes" && !FILE_INFO_KEYS.contains(&key.as_str()) {
			out.problems.push(format!("unknown key {key:?}"));
		}
	}
	let Some(themes) = file.get("themes").and_then(Value::as_array) else {
		out.problems.push("no \"themes\" list".into());
		return out;
	};
	for (index, theme) in themes.iter().enumerate() {
		match parse_theme(theme, &mut out.problems) {
			Ok(theme) => out.themes.push(theme),
			Err(problem) => out.problems.push(format!("theme {}: {problem}", index + 1)),
		}
	}
	out
}

/// One entry of a theme file's `themes` list. Small problems are added to `problems`; a missing
/// name or appearance is an error, because the theme can't be used without them.
fn parse_theme(theme: &Value, problems: &mut Vec<String>) -> Result<ColorTheme, String> {
	let theme = theme.as_object().ok_or("not a JSON object")?;
	let name = theme
		.get("name")
		.and_then(Value::as_str)
		.ok_or("no \"name\"")?
		.to_string();
	let dark = match theme.get("appearance").and_then(Value::as_str) {
		Some("dark") => true,
		Some("light") => false,
		_ => {
			return Err(format!(
				"{name}: \"appearance\" must be \"dark\" or \"light\""
			));
		}
	};
	for key in theme.keys() {
		if !THEME_KEYS.contains(&key.as_str()) {
			problems.push(format!("{name}: unknown key {key:?}"));
		}
	}
	let blur = match theme.get("blur") {
		None => false,
		Some(Value::Bool(blur)) => *blur,
		Some(_) => {
			problems.push(format!("{name}: \"blur\" must be true or false"));
			false
		}
	};
	let mut colors = HashMap::new();
	if let Some(map) = theme.get("colors").and_then(Value::as_object) {
		for (key, value) in map {
			if !COLOR_KEYS.contains(&key.as_str()) {
				problems.push(format!("{name}: unknown color {key:?}"));
				continue;
			}
			match value.as_str().and_then(parse_hex) {
				Some(color) => {
					colors.insert(key.clone(), color);
				}
				None => problems.push(format!(
					"{name}: color {key:?} must be like \"#rrggbb\" or \"#rrggbbaa\""
				)),
			}
		}
	}
	Ok(ColorTheme {
		name,
		dark,
		blur,
		colors,
	})
}

/// A theme family built into the program, with the credit its licence asks for.
pub struct BuiltInTheme {
	/// The family's name, e.g. "Catppuccin".
	pub name: &'static str,
	/// The copyright line from its licence.
	pub copyright: &'static str,
	/// The project it comes from.
	pub url: &'static str,
	/// The full licence text, shown in the About dialog.
	pub licence: &'static str,
	/// The theme file, in Audious's format (converted from the project's Zed theme by
	/// `scripts/convert-zed-theme.py`).
	json: &'static str,
}

/// Every theme family built into the program, so these themes work without Zed installed. The
/// files and their licences are in `assets/themes/` (see the README there). The licences ask
/// for their text to go with every copy, so the About dialog shows them.
pub const BUILT_IN_THEMES: &[BuiltInTheme] = &[
	BuiltInTheme {
		name: "Catppuccin",
		copyright: "Copyright (c) 2021 Catppuccin",
		url: "https://github.com/catppuccin/zed",
		licence: include_str!("../assets/themes/LICENSE-catppuccin"),
		json: include_str!("../assets/themes/catppuccin.json"),
	},
	BuiltInTheme {
		name: "Dracula",
		copyright: "Copyright (c) 2023 Dracula Theme",
		url: "https://github.com/dracula/zed",
		licence: include_str!("../assets/themes/LICENSE-dracula"),
		json: include_str!("../assets/themes/dracula.json"),
	},
	BuiltInTheme {
		name: "Nightfox",
		copyright: "Copyright (c) 2024 Christian Angermann",
		url: "https://github.com/cange/nightfox.zed",
		licence: include_str!("../assets/themes/LICENSE-nightfox"),
		json: include_str!("../assets/themes/nightfox.json"),
	},
	BuiltInTheme {
		name: "One Dark and One Light",
		copyright: "Copyright (c) 2014 GitHub Inc.",
		url: "https://github.com/zed-industries/zed/tree/main/assets/themes/one",
		licence: include_str!("../assets/themes/LICENSE-one"),
		json: include_str!("../assets/themes/one.json"),
	},
	BuiltInTheme {
		name: "Tokyo Night",
		copyright: "Copyright (c) 2024 Austin Saunders",
		url: "https://github.com/ssaunderss/zed-tokyo-night",
		licence: include_str!("../assets/themes/LICENSE-tokyo-night"),
		json: include_str!("../assets/themes/tokyo-night.json"),
	},
];

/// The themes built into the program. Their files are checked by a test, so a problem here
/// is a bug; it's logged rather than stopping the app.
fn built_in_themes() -> Vec<ColorTheme> {
	let mut themes = Vec::new();
	for family in BUILT_IN_THEMES {
		let parsed = parse_theme_file(family.json);
		for problem in &parsed.problems {
			log::warn!("built-in theme {}: {problem}", family.name);
		}
		themes.extend(parsed.themes);
	}
	themes
}

/// Every theme we can offer, sorted by name: the user's own themes, then the built-in ones.
/// When two share a name, the earlier one is kept, so a user's theme file replaces a built-in
/// theme of the same name.
pub fn installed_themes() -> Vec<ColorTheme> {
	// The Dynamic themes go first, so a user's theme file can't take their names.
	let mut themes: Vec<ColorTheme> = DYNAMIC_THEMES
		.iter()
		.map(|&(_, tone)| dynamic_theme(None, tone))
		.collect();
	themes.extend(themes_in_folder(&paths::themes_dir()));
	themes.extend(built_in_themes());
	// Only kept if One Dark is somehow missing, so there is always a theme to show.
	themes.push(last_resort_theme());
	sorted_unique(themes)
}

/// Sort themes by name (ignoring case) and drop repeated names, keeping the first of each.
fn sorted_unique(mut themes: Vec<ColorTheme>) -> Vec<ColorTheme> {
	// `sort_by_key` is stable: themes with the same name keep their order, so the first stays
	// first and `dedup_by` (which keeps the first of each run) keeps it.
	themes.sort_by_key(|t| t.name.to_lowercase());
	themes.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
	themes
}

/// The themes in every `.json` file in `dir`. A missing folder or an unreadable or broken file
/// is skipped, and every problem is logged, so one bad file never stops the app from starting.
fn themes_in_folder(dir: &Path) -> Vec<ColorTheme> {
	let Ok(entries) = std::fs::read_dir(dir) else {
		return Vec::new();
	};
	let mut files: Vec<_> = entries
		.flatten()
		.map(|entry| entry.path())
		.filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
		.collect();
	// Sorted, so which of two same-named themes wins doesn't depend on the folder's order.
	files.sort();
	let mut themes = Vec::new();
	for path in files {
		match std::fs::read_to_string(&path) {
			Ok(text) => {
				let parsed = parse_theme_file(&text);
				for problem in &parsed.problems {
					log::warn!("theme file {}: {problem}", path.display());
				}
				if parsed.themes.is_empty() {
					log::warn!("no themes loaded from {}", path.display());
				}
				themes.extend(parsed.themes);
			}
			Err(e) => log::warn!("can't read theme file {}: {e}", path.display()),
		}
	}
	themes
}

/// Choose a theme: `preferred` (from our settings) if it exists, else Dynamic Dark (the
/// out-of-the-box theme), else One Dark.
pub fn resolve<'a>(themes: &'a [ColorTheme], preferred: Option<&str>) -> &'a ColorTheme {
	let find = |name: &str| themes.iter().find(|t| t.name.eq_ignore_ascii_case(name));
	preferred
		.and_then(find)
		.or_else(|| find(DEFAULT_NAME))
		.or_else(|| find(FALLBACK_NAME))
		.unwrap_or(&themes[0])
}

/// Dynamic Dark: the theme used until the user picks another.
const DEFAULT_NAME: &str = "Dynamic Dark";

/// One Dark: what the Dynamic themes look like without a cover, and the theme used if Dynamic
/// Dark is somehow missing.
const FALLBACK_NAME: &str = "One Dark";

/// A plain dark theme with no colors set (`ui::Theme::from_colors` fills them in), named like
/// One Dark so the Dynamic themes and `resolve` can find it. Used only if the built-in One Dark
/// didn't load.
fn last_resort_theme() -> ColorTheme {
	ColorTheme {
		name: FALLBACK_NAME.into(),
		dark: true,
		blur: false,
		colors: HashMap::new(),
	}
}

/// The names of the themes that take their colors from the playing track's cover, one per
/// [`Tone`]: the background as bright as the cover's, always dark, or always light.
const DYNAMIC_THEMES: [(&str, Tone); 3] = [
	("Dynamic", Tone::Cover),
	("Dynamic Dark", Tone::Dark),
	("Dynamic Light", Tone::Light),
];

/// The Dynamic theme called `name`'s tone, or `None` if `name` isn't a Dynamic theme.
fn dynamic_tone(name: &str) -> Option<Tone> {
	DYNAMIC_THEMES
		.iter()
		.find(|(dynamic, _)| *dynamic == name)
		.map(|&(_, tone)| tone)
}

/// The name of the Dynamic theme of `tone`.
fn dynamic_name(tone: Tone) -> &'static str {
	DYNAMIC_THEMES
		.iter()
		.find(|&&(_, t)| t == tone)
		.map_or("Dynamic", |&(name, _)| name)
}

/// What the Dynamic themes need to remember between tracks, kept as a GPUI global (one value
/// for the whole app).
#[derive(Default)]
struct DynamicState {
	/// The playing track's cover colors, or `None` if it has no cover (or nothing has played).
	cover: Option<DynamicColors>,
	/// The Dynamic theme on screen (picked, or being previewed), if one is, so a new cover
	/// should repaint the window.
	showing: Option<Tone>,
}

impl Global for DynamicState {}

/// The Dynamic theme of `tone` for `cover`'s colors. Without a cover it looks like One Light
/// (Dynamic Light) or One Dark (the other two) until a track with a cover plays.
///
/// From the three cover colors, the side panels and menus get the background mixed with a
/// little of the text color, so they stand apart from the main area. The green and orange
/// status colors come from the cover too (see `cover::ThemeColors`); the red keeps its usual
/// hue, made lighter or darker until it reads well on the background. Every other color is
/// worked out from these by `ui::Theme::from_colors`.
pub fn dynamic_theme(cover: Option<&DynamicColors>, tone: Tone) -> ColorTheme {
	let name = dynamic_name(tone).to_string();
	let Some(cover) = cover.map(|c| c.for_tone(tone)) else {
		return ColorTheme {
			name,
			..plain_theme(tone).clone()
		};
	};
	let colors = [
		("window_background", cover.background),
		("foreground", cover.text),
		("primary", cover.accent),
		("sidebar", mix(cover.background, cover.text, 0.05)),
		("popover", mix(cover.background, cover.text, 0.08)),
		("success", cover.success),
		("warning", cover.warning),
		(
			"danger",
			cover::readable_on(DEFAULT_DANGER, cover.background),
		),
	];
	ColorTheme {
		name,
		dark: cover::is_dark(cover.background),
		blur: false,
		colors: colors
			.into_iter()
			.map(|(key, color)| (key.to_string(), color))
			.collect(),
	}
}

/// The built-in theme a Dynamic theme of `tone` looks like without a cover: One Light for
/// Dynamic Light, One Dark for the others. The built-in themes are read once.
fn plain_theme(tone: Tone) -> &'static ColorTheme {
	static BUILT_IN: OnceLock<Vec<ColorTheme>> = OnceLock::new();
	static LAST_RESORT: OnceLock<ColorTheme> = OnceLock::new();
	let themes = BUILT_IN.get_or_init(built_in_themes);
	let find = |name: &str| themes.iter().find(|t| t.name == name);
	let light = (tone == Tone::Light)
		.then(|| find(PLAIN_LIGHT_NAME))
		.flatten();
	light
		.or_else(|| find(FALLBACK_NAME))
		.unwrap_or_else(|| LAST_RESORT.get_or_init(last_resort_theme))
}

/// The built-in light theme Dynamic Light looks like without a cover.
const PLAIN_LIGHT_NAME: &str = "One Light";

/// Tell the Dynamic themes the playing track's cover colors (`None`: the track has no cover).
/// If a Dynamic theme is on screen and the colors changed, the window is repainted in them.
pub fn set_cover_colors(cover: Option<DynamicColors>, cx: &mut App) {
	let state = cx.default_global::<DynamicState>();
	if state.cover == cover {
		return; // same album, same colors
	}
	state.cover = cover;
	if let Some(tone) = state.showing {
		apply_colors(&dynamic_theme(cover.as_ref(), tone), cx);
		cx.refresh_windows();
	}
}

/// True while one of the Dynamic themes (picked, or being previewed) colors the window.
pub fn dynamic_showing(cx: &App) -> bool {
	cx.try_global::<DynamicState>()
		.is_some_and(|state| state.showing.is_some())
}

/// Apply a theme (and the desktop's fonts) to the app. For the Dynamic themes, the colors
/// come from the playing track's cover (see [`set_cover_colors`]).
pub fn apply(theme: &ColorTheme, cx: &mut App) {
	let tone = dynamic_tone(&theme.name);
	let state = cx.default_global::<DynamicState>();
	state.showing = tone;
	match tone {
		Some(tone) => {
			let cover = state.cover;
			apply_colors(&dynamic_theme(cover.as_ref(), tone), cx);
		}
		None => apply_colors(theme, cx),
	}
}

/// Apply `theme`'s colors as they are (and the desktop's fonts) to the app.
fn apply_colors(theme: &ColorTheme, cx: &mut App) {
	let mut ours = crate::ui::Theme::from_colors(theme.dark, |key| theme.color(key));
	ours.blurred = theme.blur;
	// Fonts: the desktop's choice, else a default. A family that isn't installed is skipped,
	// because GPUI crashes when asked to draw text in a missing font.
	let system = system_font::detect();
	let installed = installed_font_names(cx);
	if let Some(f) = pick_font(&[&system.ui], installed) {
		ours.font_family = f.into();
	}
	let mono = pick_font(&[&system.mono], installed)
		.or_else(|| first_installed(COMMON_MONO_FONTS, installed));
	if let Some(f) = mono {
		ours.mono_font_family = f.into();
	}
	ours.serif_font_family = serif_font(&ours.font_family, installed)
		.map(SharedString::from)
		.unwrap_or_else(|| ours.font_family.clone());
	cx.set_global(ours);
	log::info!("theme: {}", theme.name);
}

/// Monospace fonts found on most Linux desktops (then Menlo, which every Mac has, and Consolas,
/// which Windows has), tried when the desktop doesn't name one.
const COMMON_MONO_FONTS: &[&str] = &[
	"DejaVu Sans Mono",
	"Noto Sans Mono",
	"Liberation Mono",
	"Hack",
	"Source Code Pro",
	"Menlo",
	"Consolas",
];

/// Serif fonts found on most Linux desktops, then ones every Mac has (Windows has
/// the last two), tried when the UI font
/// has no serif sister installed.
const COMMON_SERIF_FONTS: &[&str] = &[
	"Noto Serif",
	"DejaVu Serif",
	"Liberation Serif",
	"Source Serif 4",
	"New York",
	"Georgia",
	"Times New Roman",
];

/// The serif font for the UI font `ui`, picked once (the UI font and the installed fonts don't
/// change while the app runs, but themes are applied often). See [`choose_serif`].
fn serif_font(ui: &str, installed: &[String]) -> Option<&'static str> {
	static SERIF: OnceLock<Option<String>> = OnceLock::new();
	SERIF
		.get_or_init(|| {
			let serif = choose_serif(ui, system_font::fontconfig_serif(), installed);
			log::info!("serif font for {ui:?}: {serif:?}");
			serif
		})
		.as_deref()
}

/// The serif font to use with the UI font `ui`, if any is installed: its serif sister (Noto
/// Sans → Noto Serif), else fontconfig's `serif` (`fontconfig`), else a common serif font.
fn choose_serif(ui: &str, fontconfig: Option<&str>, installed: &[String]) -> Option<String> {
	let sisters = system_font::serif_candidates(ui);
	let sisters: Vec<&str> = sisters.iter().map(String::as_str).collect();
	first_installed(&sisters, installed)
		.or_else(|| fontconfig.and_then(|family| first_installed(&[family], installed)))
		.or_else(|| first_installed(COMMON_SERIF_FONTS, installed))
}

/// The first of `candidates` that is installed, without logging the ones that aren't.
fn first_installed(candidates: &[&str], installed: &[String]) -> Option<String> {
	candidates
		.iter()
		.find(|family| installed.iter().any(|name| name == *family))
		.map(|family| family.to_string())
}

/// Every font family installed on the machine. Listing them is slow-ish, so it's done once.
fn installed_font_names(cx: &App) -> &'static [String] {
	static NAMES: OnceLock<Vec<String>> = OnceLock::new();
	NAMES.get_or_init(|| cx.text_system().all_font_names())
}

/// The first candidate font that is installed. Missing ones are logged and skipped.
fn pick_font(candidates: &[&Option<String>], installed: &[String]) -> Option<String> {
	candidates
		.iter()
		.filter_map(|c| c.as_deref())
		.find_map(|family| {
			let found = installed.iter().any(|name| name == family);
			if !found {
				log::warn!("font {family:?} is not installed, skipping it");
			}
			found.then(|| family.to_string())
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The one theme in `file`, which must parse without problems.
	fn only_theme(file: &str) -> ColorTheme {
		let parsed = parse_theme_file(file);
		assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
		assert_eq!(parsed.themes.len(), 1);
		parsed.themes.into_iter().next().expect("one theme")
	}

	#[test]
	fn blur_only_when_the_theme_asks() {
		let blurred =
			only_theme(r#"{"themes": [{"name": "A", "appearance": "dark", "blur": true}]}"#);
		assert!(blurred.blur);
		let solid = only_theme(r#"{"themes": [{"name": "A", "appearance": "dark"}]}"#);
		assert!(!solid.blur, "no blur unless asked");
	}

	#[test]
	fn problems_are_reported_and_the_rest_still_loads() {
		let file = r##"{
			"themes": [
				{
					"name": "Typo",
					"appearance": "dark",
					"blurr": true,
					"colors": {"foregrund": "#ffffff", "sidebar": "blue", "primary": "#ff0000"}
				},
				{"name": "No appearance"},
				{"appearance": "light"}
			],
			"author": "someone"
		}"##;
		let parsed = parse_theme_file(file);
		let names: Vec<&str> = parsed.themes.iter().map(|t| t.name.as_str()).collect();
		assert_eq!(
			names,
			["Typo"],
			"themes without a name or appearance are skipped"
		);
		let theme = &parsed.themes[0];
		assert_eq!(
			theme.color("primary"),
			parse_hex("#ff0000"),
			"good colors kept"
		);
		assert_eq!(theme.color("sidebar"), None, "bad color dropped");
		let problems = parsed.problems.join("\n");
		for expected in [
			"unknown key \"author\"",
			"Typo: unknown key \"blurr\"",
			"Typo: unknown color \"foregrund\"",
			"Typo: color \"sidebar\"",
			"theme 2: No appearance: \"appearance\"",
			"theme 3: no \"name\"",
		] {
			assert!(
				problems.contains(expected),
				"missing {expected:?} in:\n{problems}"
			);
		}
		assert!(!parse_theme_file("{ not json").problems.is_empty());
	}

	#[test]
	fn hex_colors() {
		let c = parse_hex("#ff0000ff").unwrap();
		assert!((c.h - 0.0).abs() < 1e-3 && (c.s - 1.0).abs() < 1e-3 && (c.a - 1.0).abs() < 1e-3);
		assert_eq!(parse_hex("#ff0000"), parse_hex("#f00"));
		assert!((parse_hex("#00000080").unwrap().a - 0.502).abs() < 1e-2);
		assert_eq!(parse_hex("red"), None);
		assert_eq!(parse_hex("#12345"), None);
	}

	#[test]
	fn serif_prefers_the_ui_fonts_sister_then_fontconfig_then_common_fonts() {
		let installed: Vec<String> = ["IBM Plex Sans", "IBM Plex Serif", "Noto Serif", "Georgia"]
			.map(String::from)
			.to_vec();
		// The sister wins over everything else.
		assert_eq!(
			choose_serif("IBM Plex Sans", Some("Noto Serif"), &installed).as_deref(),
			Some("IBM Plex Serif")
		);
		// No sister installed: fontconfig's choice.
		assert_eq!(
			choose_serif("Cantarell", Some("Georgia"), &installed).as_deref(),
			Some("Georgia")
		);
		// fontconfig's choice not installed (or no fontconfig, as on a Mac): the common list.
		assert_eq!(
			choose_serif("Cantarell", Some("Missing Serif"), &installed).as_deref(),
			Some("Noto Serif")
		);
		assert_eq!(
			choose_serif(".SystemUIFont", None, &installed).as_deref(),
			Some("Noto Serif")
		);
		// No serif font at all: none (the caller then uses the UI font).
		let sans_only = vec!["Cantarell".to_string()];
		assert_eq!(choose_serif("Cantarell", None, &sans_only), None);
	}

	#[test]
	fn pick_font_skips_missing_families() {
		let installed = vec!["Noto Sans".to_string(), "IBM Plex Sans".to_string()];
		let system = Some("Not Installed".to_string());
		let second = Some("IBM Plex Sans".to_string());
		assert_eq!(
			pick_font(&[&system, &second], &installed).as_deref(),
			Some("IBM Plex Sans")
		);
		assert_eq!(
			pick_font(&[&None, &second], &installed).as_deref(),
			Some("IBM Plex Sans")
		);
		assert_eq!(pick_font(&[&system, &None], &installed), None);
	}

	#[test]
	fn parse_and_resolve() {
		let file = r##"{"themes": [
			{"name": "Night", "appearance": "dark", "colors": {"foreground": "#ffffff"}},
			{"name": "Day", "appearance": "light", "colors": {"foreground": "#000000"}}
		]}"##;
		let mut themes = vec![last_resort_theme(), dynamic_theme(None, Tone::Cover)];
		themes.extend(parse_theme_file(file).themes);
		assert_eq!(themes.len(), 4);
		assert!(!themes[3].dark);
		assert_eq!(themes[3].color("foreground"), parse_hex("#000000"));

		assert_eq!(
			resolve(&themes, Some("day")).name,
			"Day",
			"our setting, case-insensitive"
		);
		assert_eq!(
			resolve(&themes, None).name,
			FALLBACK_NAME,
			"One Dark if Dynamic Dark is missing, even though Dynamic is in the list"
		);
		assert_eq!(resolve(&themes, Some("Missing")).name, FALLBACK_NAME);

		themes.push(dynamic_theme(None, Tone::Dark));
		assert_eq!(
			resolve(&themes, None).name,
			"Dynamic Dark",
			"Dynamic Dark until the user picks a theme"
		);
		assert_eq!(resolve(&themes, Some("Missing")).name, "Dynamic Dark");
		assert_eq!(resolve(&themes, Some("Night")).name, "Night");
	}

	#[test]
	fn the_default_theme_is_installed() {
		assert!(
			installed_themes().iter().any(|t| t.name == DEFAULT_NAME),
			"{DEFAULT_NAME} is always offered, so new installs start in it"
		);
	}

	#[test]
	fn built_in_themes_load() {
		let themes = built_in_themes();
		for name in [
			"Catppuccin Mocha",
			"Catppuccin Latte",
			"Dracula",
			"Dracula Light (Alucard)",
			"Nightfox - opaque",
			"Carbonfox - blurred",
			"Tokyo Night",
			"Tokyo Night Storm",
			"One Dark",
			"One Light",
		] {
			assert!(
				themes.iter().any(|t| t.name == name),
				"{name} missing from {:?}",
				themes.iter().map(|t| &t.name).collect::<Vec<_>>()
			);
		}
		for t in &themes {
			assert!(
				t.color("foreground").is_some() && t.color("window_background").is_some(),
				"{} has no text or background color",
				t.name
			);
		}
		assert!(themes.iter().any(|t| !t.dark), "has light themes too");
		assert!(installed_themes().iter().any(|t| t.name == "Dracula"));
	}

	#[test]
	fn built_in_theme_files_have_no_problems() {
		for family in BUILT_IN_THEMES {
			let parsed = parse_theme_file(family.json);
			assert!(
				parsed.problems.is_empty(),
				"{}: {:?}",
				family.name,
				parsed.problems
			);
			assert!(!parsed.themes.is_empty(), "{} has no themes", family.name);
		}
	}

	#[test]
	fn every_built_in_theme_carries_its_licence() {
		for family in BUILT_IN_THEMES {
			assert!(
				family.licence.contains(family.copyright),
				"{}: the credited copyright line isn't in its licence file",
				family.name
			);
			assert!(
				family
					.licence
					.contains("The above copyright notice and this permission notice"),
				"{}: licence file isn't the full MIT text",
				family.name
			);
			assert!(family.url.starts_with("https://github.com/"));
		}
		assert!(
			built_in_themes().iter().any(|t| t.name == FALLBACK_NAME),
			"the fallback theme is a built-in one, so it is credited too"
		);
	}

	#[test]
	fn the_dynamic_themes_use_their_own_three_colors() {
		let colors = |background: &str, text: &str, accent: &str| cover::ThemeColors {
			background: parse_hex(background).expect("valid hex"),
			text: parse_hex(text).expect("valid hex"),
			accent: parse_hex(accent).expect("valid hex"),
			success: parse_hex("#3a7a3a").expect("valid hex"),
			warning: parse_hex("#a05010").expect("valid hex"),
		};
		let cover = DynamicColors {
			cover: colors("#f4f0e8", "#202020", "#c01010"),
			dark: colors("#2a2620", "#f4f0e8", "#e03030"),
			light: colors("#faf6ee", "#1a1a1a", "#b00a0a"),
		};
		for (name, tone) in DYNAMIC_THEMES {
			let theme = dynamic_theme(Some(&cover), tone);
			let expected = cover.for_tone(tone);
			assert_eq!(theme.name, name);
			assert_eq!(theme.dark, tone == Tone::Dark, "{name}");
			assert_eq!(theme.color("window_background"), Some(expected.background));
			assert_eq!(theme.color("foreground"), Some(expected.text));
			assert_eq!(theme.color("primary"), Some(expected.accent));
			assert_eq!(theme.color("success"), Some(expected.success));
			assert_eq!(theme.color("warning"), Some(expected.warning));
			let danger = theme.color("danger").expect("a danger color");
			assert!(
				cover::contrast(danger, expected.background) >= 4.5,
				"{name}: danger reads well on the background"
			);
			let sidebar = theme.color("sidebar").expect("a sidebar color");
			assert_ne!(
				sidebar, expected.background,
				"{name}: panels stand apart from the main area"
			);
		}
	}

	#[test]
	fn the_dynamic_themes_without_a_cover_look_like_one_dark_or_one_light() {
		let built_in = built_in_themes();
		let colors_of = |name: &str| {
			let theme = built_in.iter().find(|t| t.name == name);
			theme.expect("built in").colors.clone()
		};
		for (name, tone) in DYNAMIC_THEMES {
			let theme = dynamic_theme(None, tone);
			assert_eq!(theme.name, name);
			let plain = if tone == Tone::Light {
				PLAIN_LIGHT_NAME
			} else {
				FALLBACK_NAME
			};
			assert_eq!(theme.colors, colors_of(plain), "{name}");
		}
	}

	#[test]
	fn the_dynamic_themes_are_offered() {
		let themes = installed_themes();
		for (name, tone) in DYNAMIC_THEMES {
			assert!(themes.iter().any(|t| t.name == name), "{name} missing");
			assert_eq!(dynamic_tone(name), Some(tone));
			assert_eq!(dynamic_name(tone), name);
		}
		assert_eq!(
			resolve(&themes, Some("dynamic light")).name,
			"Dynamic Light"
		);
		assert_eq!(dynamic_tone("One Dark"), None);
	}

	#[test]
	fn users_theme_replaces_the_built_in_copy() {
		let theme = |name: &str, text: &str| ColorTheme {
			name: name.into(),
			dark: true,
			blur: false,
			colors: HashMap::from([(
				"foreground".to_string(),
				parse_hex(text).expect("valid hex"),
			)]),
		};
		let themes = sorted_unique(vec![
			theme("dracula", "#111111"),
			theme("Alpha", "#222222"),
			theme("Dracula", "#333333"),
		]);
		let names: Vec<&str> = themes.iter().map(|t| t.name.as_str()).collect();
		assert_eq!(names, ["Alpha", "dracula"]);
		assert_eq!(themes[1].color("foreground"), parse_hex("#111111"));
	}

	#[test]
	fn themes_folder_loads_good_files_and_skips_the_rest() {
		let dir = std::env::temp_dir().join(format!("audious-themes-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("create a temporary folder");
		let good = r##"{
			// comments and trailing commas are allowed
			"themes": [{"name": "Mine", "appearance": "light", "colors": {"foreground": "#000000"},},],
		}"##;
		std::fs::write(dir.join("mine.json"), good).expect("write a theme file");
		std::fs::write(dir.join("broken.json"), "{ not json").expect("write a broken file");
		std::fs::write(dir.join("notes.txt"), good).expect("write a non-theme file");

		let themes = themes_in_folder(&dir);
		let names: Vec<&str> = themes.iter().map(|t| t.name.as_str()).collect();
		assert_eq!(names, ["Mine"], "only the .json file that parses");
		assert!(!themes[0].dark);

		std::fs::remove_dir_all(&dir).expect("remove the temporary folder");
		assert!(
			themes_in_folder(&dir).is_empty(),
			"a missing folder is no themes"
		);
	}
}
