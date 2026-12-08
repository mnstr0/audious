//! Colour themes, applied to the UI.
//!
//! A theme file holds one or more themes, in Audious's own format:
//!
//! ```json
//! {"themes": [{"name": "Night", "appearance": "dark", "blur": false,
//!     "colors": {"foreground": "#dce0e5ff", "background": "#282c33ff", ...}}]}
//! ```
//!
//! The colour names are the fields of `crate::ui::Theme` (listed in
//! [`crate::ui::COLOR_KEYS`]); any left out are worked out from the others. The format is
//! described in `assets/themes/README.md`. Themes come from two places: the ones built into the
//! program (`assets/themes/`) and any the user puts in `~/.config/audious/themes/`. One Dark is
//! the default until the user picks another.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use audious_library::paths;

use gpui::{App, Hsla, Rgba};
use serde_json::Value;

use crate::system_font;
use crate::ui::COLOR_KEYS;

/// A colour theme, loaded from a theme file.
#[derive(Debug, Clone)]
pub struct ColorTheme {
	pub name: String,
	pub dark: bool,
	/// Whether the desktop should be blurred behind the theme's see-through colours.
	pub blur: bool,
	/// Colours by name (see [`COLOR_KEYS`]). Only the ones the file sets.
	colors: HashMap<String, Hsla>,
}

impl ColorTheme {
	/// A colour the theme sets, e.g. `"sidebar"`.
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
/// problem found (an unknown key, a colour that isn't valid, a theme without a name...).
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
/// and trailing commas are allowed. A theme with a problem in one colour is still loaded, without
/// that colour; a theme with no name or appearance is skipped.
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
				problems.push(format!("{name}: unknown colour {key:?}"));
				continue;
			}
			match value.as_str().and_then(parse_hex) {
				Some(color) => {
					colors.insert(key.clone(), color);
				}
				None => problems.push(format!(
					"{name}: colour {key:?} must be like \"#rrggbb\" or \"#rrggbbaa\""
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
	let mut themes = themes_in_folder(&paths::themes_dir());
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

/// Choose a theme: `preferred` (from our settings) if it exists, else One Dark.
pub fn resolve<'a>(themes: &'a [ColorTheme], preferred: Option<&str>) -> &'a ColorTheme {
	let find = |name: &str| themes.iter().find(|t| t.name.eq_ignore_ascii_case(name));
	preferred
		.and_then(find)
		.or_else(|| find(FALLBACK_NAME))
		.unwrap_or(&themes[0])
}

const FALLBACK_NAME: &str = "One Dark";

/// A plain dark theme with no colours set (`ui::Theme::from_colors` fills them in), named like
/// the default so `resolve` finds it. Used only if the built-in One Dark didn't load.
fn last_resort_theme() -> ColorTheme {
	ColorTheme {
		name: FALLBACK_NAME.into(),
		dark: true,
		blur: false,
		colors: HashMap::new(),
	}
}

/// Apply a theme (and the desktop's fonts) to the app.
pub fn apply(theme: &ColorTheme, cx: &mut App) {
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
	cx.set_global(ours);
	log::info!("theme: {}", theme.name);
}

/// Monospace fonts found on most Linux desktops, tried when the desktop doesn't name one.
const COMMON_MONO_FONTS: &[&str] = &[
	"DejaVu Sans Mono",
	"Noto Sans Mono",
	"Liberation Mono",
	"Hack",
	"Source Code Pro",
];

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
			"good colours kept"
		);
		assert_eq!(theme.color("sidebar"), None, "bad colour dropped");
		let problems = parsed.problems.join("\n");
		for expected in [
			"unknown key \"author\"",
			"Typo: unknown key \"blurr\"",
			"Typo: unknown colour \"foregrund\"",
			"Typo: colour \"sidebar\"",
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
		let mut themes = vec![last_resort_theme()];
		themes.extend(parse_theme_file(file).themes);
		assert_eq!(themes.len(), 3);
		assert!(!themes[2].dark);
		assert_eq!(themes[2].color("foreground"), parse_hex("#000000"));

		assert_eq!(
			resolve(&themes, Some("day")).name,
			"Day",
			"our setting, case-insensitive"
		);
		assert_eq!(
			resolve(&themes, None).name,
			FALLBACK_NAME,
			"One Dark until the user picks a theme"
		);
		assert_eq!(resolve(&themes, Some("Missing")).name, FALLBACK_NAME);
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
				"{} has no text or background colour",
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
			"the default theme is a built-in one, so it is credited too"
		);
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
