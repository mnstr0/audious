//! Zed themes, applied to the UI.
//!
//! Zed theme files (`{"themes": [{"name", "appearance", "style": {"background": "#rrggbbaa",
//! ...}}]}`) are read from the user's Zed config and installed extensions, and their colors are
//! mapped onto our own theme (`crate::ui::Theme`). The theme Zed itself is using is the default,
//! so the player matches the editor.
//!
//! Until all of gpui-kit's widgets are replaced, its own theme is filled in too, so those
//! widgets keep matching.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gpui::component::{Theme as KitTheme, ThemeMode};
use gpui::{App, Hsla, Rgba, SharedString, px};
use serde_json::{Map, Value};

use crate::system_font;

/// A theme loaded from a Zed theme file.
#[derive(Debug, Clone)]
pub struct ZedTheme {
	pub name: String,
	pub dark: bool,
	pub style: Map<String, Value>,
	pub source: Option<PathBuf>,
}

impl ZedTheme {
	/// A color from the theme's style, e.g. `"panel.background"`.
	pub fn color(&self, key: &str) -> Option<Hsla> {
		self.style.get(key)?.as_str().and_then(parse_hex)
	}

	/// Accent colors (`accents`), used for charts and highlights.
	pub fn accents(&self) -> Vec<Hsla> {
		self.style
			.get("accents")
			.and_then(Value::as_array)
			.map(|a| {
				a.iter()
					.filter_map(|v| v.as_str().and_then(parse_hex))
					.collect()
			})
			.unwrap_or_default()
	}

	/// The first player's colors (cursor, selection), as Zed uses for the local user.
	fn player(&self, key: &str) -> Option<Hsla> {
		self.style
			.get("players")?
			.as_array()?
			.first()?
			.get(key)?
			.as_str()
			.and_then(parse_hex)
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

/// Folders Zed keeps themes in.
fn theme_dirs() -> Vec<PathBuf> {
	let mut dirs_out = Vec::new();
	if let Some(config) = dirs::config_dir() {
		dirs_out.push(config.join("zed/themes"));
	}
	if let Some(data) = dirs::data_dir() {
		let installed = data.join("zed/extensions/installed");
		if let Ok(entries) = std::fs::read_dir(&installed) {
			let mut ext: Vec<PathBuf> = entries
				.filter_map(|e| e.ok().map(|e| e.path().join("themes")))
				.collect();
			ext.sort();
			dirs_out.extend(ext);
		}
	}
	dirs_out
}

/// Parse a Zed theme file (it may contain several themes, e.g. light and dark variants).
pub fn parse_theme_file(text: &str, source: Option<&Path>) -> Vec<ZedTheme> {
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
			Some(ZedTheme {
				name: t.get("name")?.as_str()?.to_string(),
				dark: t.get("appearance").and_then(Value::as_str) != Some("light"),
				style: t.get("style")?.as_object()?.clone(),
				source: source.map(Path::to_path_buf),
			})
		})
		.collect()
}

/// Every installed Zed theme, plus the bundled fallback, sorted by name.
pub fn installed_themes() -> Vec<ZedTheme> {
	let mut themes = vec![fallback_theme()];
	for dir in theme_dirs() {
		let Ok(entries) = std::fs::read_dir(&dir) else {
			continue;
		};
		for entry in entries.flatten() {
			let path = entry.path();
			if path.extension().and_then(|e| e.to_str()) != Some("json") {
				continue;
			}
			if let Ok(text) = std::fs::read_to_string(&path) {
				themes.extend(parse_theme_file(&text, Some(&path)));
			}
		}
	}
	themes.sort_by_key(|t| t.name.to_lowercase());
	themes.dedup_by(|a, b| a.name == b.name);
	themes
}

/// Fonts and theme name from Zed's settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ZedSettings {
	pub theme: Option<String>,
	pub ui_font_family: Option<String>,
	pub ui_font_size: Option<f32>,
	pub buffer_font_family: Option<String>,
}

/// Parse Zed's `settings.json` (JSONC: comments and trailing commas allowed). `theme` may be a
/// name or `{"mode": "system"|"light"|"dark", "light": ..., "dark": ...}`; `prefer_dark` picks
/// the variant in system mode.
pub fn parse_zed_settings(text: &str, prefer_dark: bool) -> ZedSettings {
	let Ok(v) = json5::from_str::<Value>(text) else {
		return ZedSettings::default();
	};
	let theme = match v.get("theme") {
		Some(Value::String(name)) => Some(name.clone()),
		Some(Value::Object(sel)) => {
			let dark = match sel.get("mode").and_then(Value::as_str) {
				Some("light") => false,
				Some("dark") => true,
				_ => prefer_dark,
			};
			sel.get(if dark { "dark" } else { "light" })
				.and_then(Value::as_str)
				.map(String::from)
		}
		_ => None,
	};
	let string = |key: &str| v.get(key).and_then(Value::as_str).map(String::from);
	ZedSettings {
		theme,
		ui_font_family: string("ui_font_family"),
		ui_font_size: v
			.get("ui_font_size")
			.and_then(Value::as_f64)
			.map(|f| f as f32),
		buffer_font_family: string("buffer_font_family"),
	}
}

pub fn zed_settings(prefer_dark: bool) -> ZedSettings {
	dirs::config_dir()
		.and_then(|c| std::fs::read_to_string(c.join("zed/settings.json")).ok())
		.map(|t| parse_zed_settings(&t, prefer_dark))
		.unwrap_or_default()
}

/// Choose a theme: `preferred` (from our settings) if installed, else Zed's, else the fallback.
pub fn resolve<'a>(
	themes: &'a [ZedTheme],
	preferred: Option<&str>,
	zed: &ZedSettings,
) -> &'a ZedTheme {
	let find = |name: &str| themes.iter().find(|t| t.name.eq_ignore_ascii_case(name));
	preferred
		.and_then(find)
		.or_else(|| zed.theme.as_deref().and_then(find))
		.or_else(|| find(FALLBACK_NAME))
		.unwrap_or(&themes[0])
}

const FALLBACK_NAME: &str = "One Dark";

/// Zed's default dark theme, abbreviated, for systems without Zed.
fn fallback_theme() -> ZedTheme {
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
	ZedTheme {
		name: FALLBACK_NAME.into(),
		dark: true,
		style: style.as_object().cloned().unwrap_or_default(),
		source: None,
	}
}

/// Apply a Zed theme (and Zed's fonts) to the app.
pub fn apply(theme: &ZedTheme, zed: &ZedSettings, cx: &mut App) {
	KitTheme::change(
		if theme.dark {
			ThemeMode::Dark
		} else {
			ThemeMode::Light
		},
		None,
		cx,
	);

	// Zed color name(s) to try, in order, for each gpui-component color.
	let get = |keys: &[&str]| keys.iter().find_map(|k| theme.color(k));
	let text = get(&["text"]);
	let muted_text = get(&["text.muted"]);
	let accent_text = get(&["text.accent"]);
	let editor_bg = get(&["editor.background", "background"]);
	let panel_bg = get(&["panel.background", "surface.background", "background"]);
	let border = get(&["border"]);
	let border_variant = get(&["border.variant", "border"]);
	let focused = get(&["border.focused", "text.accent"]);
	let hover = get(&["ghost_element.hover", "element.hover"]);
	let selected = get(&["ghost_element.selected", "element.selected"]);
	let element = get(&["element.background"]);
	let terminal = |name: &str| get(&[&format!("terminal.ansi.{name}")]);
	let accents = theme.accents();

	let t = KitTheme::global_mut(cx);
	let c = &mut t.colors;
	macro_rules! set {
		($($field:ident = $value:expr),* $(,)?) => {
			$( if let Some(v) = $value { c.$field = v; } )*
		};
	}
	set! {
		background = editor_bg,
		foreground = text,
		border = border,
		input = border,
		ring = focused,
		window_border = border,
		muted = element,
		muted_foreground = muted_text,
		accent = hover,
		accent_foreground = text,
		caret = theme.player("cursor").or(accent_text),
		selection = theme.player("selection").or(get(&["search.match_background"])),
		link = accent_text,
		link_hover = accent_text,
		drop_target = get(&["drop_target.background"]),

		primary = accent_text,
		primary_hover = accent_text.map(|c| c.opacity(0.85)),
		primary_active = accent_text.map(|c| c.opacity(0.7)),
		primary_foreground = editor_bg,
		secondary = element,
		secondary_hover = get(&["element.hover"]),
		secondary_active = get(&["element.active"]),
		secondary_foreground = text,

		popover = get(&["elevated_surface.background", "surface.background"]),
		popover_foreground = text,

		list = panel_bg,
		list_even = panel_bg,
		list_head = panel_bg,
		list_hover = hover,
		list_active = selected,
		list_active_border = focused,
		list_highlight_foreground = accent_text,

		table = editor_bg,
		table_even = editor_bg,
		table_head = get(&["tab_bar.background", "panel.background"]),
		table_head_foreground = muted_text,
		table_hover = hover,
		table_active = selected,
		table_active_border = focused,
		table_row_border = border_variant,

		sidebar = panel_bg,
		sidebar_foreground = text,
		sidebar_border = border,
		sidebar_accent = hover,
		sidebar_accent_foreground = text,
		sidebar_primary = accent_text,
		sidebar_primary_foreground = editor_bg,

		tab = get(&["tab.inactive_background"]),
		tab_active = get(&["tab.active_background", "editor.background"]),
		tab_foreground = muted_text,
		tab_active_foreground = text,
		tab_bar = get(&["tab_bar.background"]),

		title_bar = get(&["title_bar.background", "background"]),
		title_bar_border = border,
		status_bar = get(&["status_bar.background", "background"]),
		status_bar_border = border,

		scrollbar_thumb = get(&["scrollbar.thumb.background"]),
		scrollbar_thumb_hover = get(&["scrollbar.thumb.hover_background"]),
		slider_bar = accent_text,
		slider_thumb = text,
		progress_bar = accent_text,
		switch = element,
		skeleton = element,

		danger = get(&["error"]),
		warning = get(&["warning"]),
		success = get(&["success"]),
		info = get(&["info"]),

		red = terminal("red"),
		red_light = terminal("bright_red"),
		green = terminal("green"),
		green_light = terminal("bright_green"),
		blue = terminal("blue"),
		blue_light = terminal("bright_blue"),
		yellow = terminal("yellow"),
		yellow_light = terminal("bright_yellow"),
		magenta = terminal("magenta"),
		magenta_light = terminal("bright_magenta"),
		cyan = terminal("cyan"),
		cyan_light = terminal("bright_cyan"),

		chart_1 = accents.first().copied(),
		chart_2 = accents.get(1).copied(),
		chart_3 = accents.get(2).copied(),
		chart_4 = accents.get(3).copied(),
		chart_5 = accents.get(4).copied(),
	}

	if let Some(size) = zed.ui_font_size {
		t.font_size = px(size);
	}
	// Fonts: the desktop's choice first, then Zed's, else gpui's default. A family that isn't
	// installed is skipped, because GPUI crashes when asked to draw text in a missing font.
	let system = system_font::detect();
	let installed = installed_font_names(cx);
	let ui = pick_font(&[&system.ui, &zed.ui_font_family], installed);
	let mono = pick_font(&[&system.mono, &zed.buffer_font_family], installed);
	let t = KitTheme::global_mut(cx);
	if let Some(f) = &ui {
		t.font_family = SharedString::from(f.clone());
	}
	if let Some(f) = &mono {
		t.mono_font_family = SharedString::from(f.clone());
	}
	KitTheme::sync_base(cx);

	// Our own theme, which the views read with `cx.theme()`.
	let mut ours = crate::ui::Theme::from_zed_colors(theme.dark, |key| theme.color(key));
	if let Some(size) = zed.ui_font_size {
		ours.font_size = px(size);
	}
	if let Some(f) = ui {
		ours.font_family = f.into();
	}
	if let Some(f) = mono.or_else(|| first_installed(COMMON_MONO_FONTS, installed)) {
		ours.mono_font_family = f.into();
	}
	cx.set_global(ours);
	log::info!("theme: {}", theme.name);
}

/// Monospace fonts found on most Linux desktops, tried when neither the desktop nor Zed
/// names one.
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
		let zed = Some("IBM Plex Sans".to_string());
		assert_eq!(
			pick_font(&[&system, &zed], &installed).as_deref(),
			Some("IBM Plex Sans")
		);
		assert_eq!(
			pick_font(&[&None, &zed], &installed).as_deref(),
			Some("IBM Plex Sans")
		);
		assert_eq!(pick_font(&[&system, &None], &installed), None);
	}

	#[test]
	fn zed_settings_theme_forms() {
		let s = parse_zed_settings(
			r#"{
				// comments and trailing commas are allowed
				"theme": "Dracula",
				"buffer_font_family": "JetBrainsMono Nerd Font Mono",
				"ui_font_size": 16,
			}"#,
			true,
		);
		assert_eq!(s.theme.as_deref(), Some("Dracula"));
		assert_eq!(s.ui_font_size, Some(16.0));
		assert_eq!(
			s.buffer_font_family.as_deref(),
			Some("JetBrainsMono Nerd Font Mono")
		);

		let sys = r#"{"theme": {"mode": "system", "light": "One Light", "dark": "Tokyo Night"}}"#;
		assert_eq!(
			parse_zed_settings(sys, true).theme.as_deref(),
			Some("Tokyo Night")
		);
		assert_eq!(
			parse_zed_settings(sys, false).theme.as_deref(),
			Some("One Light")
		);
		let forced = r#"{"theme": {"mode": "light", "light": "One Light", "dark": "X"}}"#;
		assert_eq!(
			parse_zed_settings(forced, true).theme.as_deref(),
			Some("One Light")
		);
	}

	#[test]
	fn parse_and_resolve() {
		let file = r##"{"themes": [
			{"name": "Night", "appearance": "dark", "style": {"text": "#ffffff"}},
			{"name": "Day", "appearance": "light", "style": {"text": "#000000"}}
		]}"##;
		let mut themes = vec![fallback_theme()];
		themes.extend(parse_theme_file(file, None));
		assert_eq!(themes.len(), 3);
		assert!(!themes[2].dark);

		let zed = ZedSettings {
			theme: Some("night".into()),
			..Default::default()
		};
		assert_eq!(
			resolve(&themes, None, &zed).name,
			"Night",
			"Zed's theme, case-insensitive"
		);
		assert_eq!(
			resolve(&themes, Some("Day"), &zed).name,
			"Day",
			"our setting wins"
		);
		assert_eq!(
			resolve(&themes, Some("Missing"), &ZedSettings::default()).name,
			FALLBACK_NAME
		);
	}

	/// The user's real Zed setup, when present: the configured theme must be found.
	#[test]
	fn finds_installed_zed_theme() {
		let zed = zed_settings(true);
		let Some(name) = zed.theme.clone() else {
			return;
		};
		let themes = installed_themes();
		let t = resolve(&themes, None, &zed);
		assert_eq!(
			t.name.to_lowercase(),
			name.to_lowercase(),
			"installed: {:?}",
			themes.iter().map(|t| &t.name).collect::<Vec<_>>()
		);
		assert!(t.color("text").is_some() && t.color("background").is_some());
	}
}
