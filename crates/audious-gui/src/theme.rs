//! Colour themes, applied to the UI.
//!
//! Theme files (`{"themes": [{"name", "appearance", "style": {"background": "#rrggbbaa",
//! ...}}]}`, the format Zed's themes are written in) come from two places: the ones built into
//! the program (`assets/themes/`) and any the user puts in `~/.config/audious/themes/`. Nothing
//! is read from a Zed installation. Their colours are mapped onto our own theme
//! (`crate::ui::Theme`). One Dark is the default until the user picks another.

use std::path::Path;
use std::sync::OnceLock;

use audious_library::paths;

use gpui::{App, Hsla, Rgba};
use serde_json::{Map, Value};

use crate::system_font;

/// A colour theme, loaded from a theme file.
#[derive(Debug, Clone)]
pub struct ColorTheme {
	pub name: String,
	pub dark: bool,
	pub style: Map<String, Value>,
}

impl ColorTheme {
	/// A color from the theme's style, e.g. `"panel.background"`.
	pub fn color(&self, key: &str) -> Option<Hsla> {
		self.style.get(key)?.as_str().and_then(parse_hex)
	}
}

/// Whether a theme's style asks for the desktop to be blurred behind the window
/// (`"background.appearance": "blurred"`). Opaque, transparent or missing means no blur.
pub fn wants_blur(style: &Map<String, Value>) -> bool {
	style.get("background.appearance").and_then(Value::as_str) == Some("blurred")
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

/// Parse a theme file (it may contain several themes, e.g. light and dark variants). Comments
/// and trailing commas are allowed.
pub fn parse_theme_file(text: &str) -> Vec<ColorTheme> {
	let parsed: Option<Value> = serde_json::from_str(text)
		.ok()
		.or_else(|| json5::from_str(text).ok());
	let Some(themes) = parsed
		.as_ref()
		.and_then(|v| v.get("themes"))
		.and_then(Value::as_array)
	else {
		return Vec::new();
	};
	themes
		.iter()
		.filter_map(|t| {
			Some(ColorTheme {
				name: t.get("name")?.as_str()?.to_string(),
				dark: t.get("appearance").and_then(Value::as_str) != Some("light"),
				style: t.get("style")?.as_object()?.clone(),
			})
		})
		.collect()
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
	/// The theme file. `None` for One Dark, whose colours are in [`fallback_theme`].
	json: Option<&'static str>,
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
		json: Some(include_str!("../assets/themes/catppuccin.json")),
	},
	BuiltInTheme {
		name: "Dracula",
		copyright: "Copyright (c) 2023 Dracula Theme",
		url: "https://github.com/dracula/zed",
		licence: include_str!("../assets/themes/LICENSE-dracula"),
		json: Some(include_str!("../assets/themes/dracula.json")),
	},
	BuiltInTheme {
		name: "Nightfox",
		copyright: "Copyright (c) 2024 Christian Angermann",
		url: "https://github.com/cange/nightfox.zed",
		licence: include_str!("../assets/themes/LICENSE-nightfox"),
		json: Some(include_str!("../assets/themes/nightfox.json")),
	},
	BuiltInTheme {
		name: "One Dark",
		copyright: "Copyright (c) 2014 GitHub Inc.",
		url: "https://github.com/zed-industries/zed/tree/main/assets/themes/one",
		licence: include_str!("../assets/themes/LICENSE-one-dark"),
		json: None,
	},
	BuiltInTheme {
		name: "Tokyo Night",
		copyright: "Copyright (c) 2024 Austin Saunders",
		url: "https://github.com/ssaunderss/zed-tokyo-night",
		licence: include_str!("../assets/themes/LICENSE-tokyo-night"),
		json: Some(include_str!("../assets/themes/tokyo-night.json")),
	},
];

/// The themes built into the program (One Dark is added separately, by [`fallback_theme`]).
fn built_in_themes() -> Vec<ColorTheme> {
	BUILT_IN_THEMES
		.iter()
		.filter_map(|family| family.json)
		.flat_map(parse_theme_file)
		.collect()
}

/// Every theme we can offer, sorted by name: the user's own themes, then the built-in ones,
/// then the abbreviated One Dark fallback. When two share a name, the earlier one is kept, so a
/// user's theme file replaces a built-in theme of the same name.
pub fn installed_themes() -> Vec<ColorTheme> {
	let mut themes = themes_in_folder(&paths::themes_dir());
	themes.extend(built_in_themes());
	themes.push(fallback_theme());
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
/// is skipped (and logged), so one bad file never stops the app from starting.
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
				let found = parse_theme_file(&text);
				if found.is_empty() {
					log::warn!("no themes found in {}", path.display());
				}
				themes.extend(found);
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

/// Zed's One Dark theme, abbreviated: the default theme, and the one used if nothing else loads.
///
/// The colours are copied from One Dark in Zed's `assets/themes/one/one.json`, which is under
/// the MIT licence, Copyright (c) 2014 GitHub Inc. (see `THIRD-PARTY-NOTICES.md`).
fn fallback_theme() -> ColorTheme {
	let style = serde_json::json!({
		"background": "#3b414dff",
		"editor.background": "#282c33ff",
		"panel.background": "#2f343eff",
		"surface.background": "#2f343eff",
		"elevated_surface.background": "#2f343eff",
		"title_bar.background": "#3b414dff",
		"status_bar.background": "#3b414dff",
		"tab_bar.background": "#2f343eff",
		"tab.active_background": "#282c33ff",
		"tab.inactive_background": "#2f343eff",
		"text": "#dce0e5ff",
		"text.muted": "#a9afbcff",
		"text.accent": "#74ade8ff",
		"border": "#464b57ff",
		"border.variant": "#363c46ff",
		"border.focused": "#47679eff",
		"element.background": "#2e343eff",
		"element.hover": "#363c46ff",
		"element.active": "#454a56ff",
		"element.selected": "#454a56ff",
		"ghost_element.hover": "#363c46ff",
		"ghost_element.selected": "#454a56ff",
		"scrollbar.thumb.background": "#c8ccd44c",
		"scrollbar.thumb.hover_background": "#363c46ff",
		"error": "#d07277ff",
		"warning": "#dec184ff",
		"success": "#a1c181ff",
		"info": "#74ade8ff",
	});
	ColorTheme {
		name: FALLBACK_NAME.into(),
		dark: true,
		style: style.as_object().cloned().unwrap_or_default(),
	}
}

/// Apply a theme (and the desktop's fonts) to the app.
pub fn apply(theme: &ColorTheme, cx: &mut App) {
	let mut ours = crate::ui::Theme::from_colors(theme.dark, |key| theme.color(key));
	ours.blurred = wants_blur(&theme.style);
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

	#[test]
	fn blur_only_when_the_theme_asks() {
		let style = |v: Value| v.as_object().cloned().unwrap_or_default();
		assert!(wants_blur(&style(
			serde_json::json!({"background.appearance": "blurred"})
		)));
		assert!(!wants_blur(&style(
			serde_json::json!({"background.appearance": "opaque"})
		)));
		assert!(!wants_blur(&style(
			serde_json::json!({"background.appearance": "transparent"})
		)));
		assert!(!wants_blur(&style(serde_json::json!({}))));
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
			{"name": "Night", "appearance": "dark", "style": {"text": "#ffffff"}},
			{"name": "Day", "appearance": "light", "style": {"text": "#000000"}}
		]}"##;
		let mut themes = vec![fallback_theme()];
		themes.extend(parse_theme_file(file));
		assert_eq!(themes.len(), 3);
		assert!(!themes[2].dark);

		assert_eq!(
			resolve(&themes, Some("day"),).name,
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
		] {
			assert!(
				themes.iter().any(|t| t.name == name),
				"{name} missing from {:?}",
				themes.iter().map(|t| &t.name).collect::<Vec<_>>()
			);
		}
		for t in &themes {
			assert!(
				t.color("text").is_some() && t.color("background").is_some(),
				"{} has no text or background colour",
				t.name
			);
		}
		assert!(themes.iter().any(|t| !t.dark), "has light themes too");
		assert!(installed_themes().iter().any(|t| t.name == "Dracula"));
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
			BUILT_IN_THEMES.iter().any(|f| f.name == FALLBACK_NAME),
			"the One Dark fallback is credited too"
		);
	}

	#[test]
	fn users_theme_replaces_the_built_in_copy() {
		let theme = |name: &str, text: &str| ColorTheme {
			name: name.into(),
			dark: true,
			style: serde_json::json!({ "text": text })
				.as_object()
				.cloned()
				.unwrap_or_default(),
		};
		let themes = sorted_unique(vec![
			theme("dracula", "#111111"),
			theme("Alpha", "#222222"),
			theme("Dracula", "#333333"),
		]);
		let names: Vec<&str> = themes.iter().map(|t| t.name.as_str()).collect();
		assert_eq!(names, ["Alpha", "dracula"]);
		assert_eq!(themes[1].color("text"), parse_hex("#111111"));
	}

	#[test]
	fn themes_folder_loads_good_files_and_skips_the_rest() {
		let dir = std::env::temp_dir().join(format!("audious-themes-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("create a temporary folder");
		let good = r##"{
			// comments and trailing commas are allowed
			"themes": [{"name": "Mine", "appearance": "light", "style": {"text": "#000000"},},],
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
