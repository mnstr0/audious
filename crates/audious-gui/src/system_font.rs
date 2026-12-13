//! The fonts the user picked in their desktop's settings.
//!
//! Each desktop keeps this in a different place:
//! - **KDE Plasma** writes it to `~/.config/kdeglobals` (`[General]` → `font=` and `fixed=`).
//! - **GNOME** and GTK-based desktops (Cinnamon, Budgie, Pantheon, ...) keep it in GSettings,
//!   which we read with the `gsettings` command.
//! - Everything else (sway, Hyprland, ...) uses **fontconfig**'s defaults, read with `fc-match`.
//!
//! Only font *families* (names) are read; sizes are left to the theme.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

/// The desktop's UI and monospace font families, when they could be found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemFonts {
	/// The normal UI font, e.g. "Noto Sans".
	pub ui: Option<String>,
	/// The fixed-width font, e.g. "Noto Sans Mono".
	pub mono: Option<String>,
}

impl SystemFonts {
	/// Fill in any font still missing from `other`.
	fn or(self, other: impl FnOnce() -> SystemFonts) -> SystemFonts {
		if self.ui.is_some() && self.mono.is_some() {
			return self;
		}
		let other = other();
		SystemFonts {
			ui: self.ui.or(other.ui),
			mono: self.mono.or(other.mono),
		}
	}
}

/// Ask the desktop which fonts the user picked.
///
/// The answer is worked out once and then remembered (fonts are only re-read when the app
/// restarts). `OnceLock` is a box that is filled the first time it is asked for and can be
/// shared safely between threads.
pub fn detect() -> &'static SystemFonts {
	static FONTS: OnceLock<SystemFonts> = OnceLock::new();
	FONTS.get_or_init(|| {
		let fonts = kde_fonts().or(gnome_fonts).or(fontconfig_fonts);
		log::info!("system fonts: ui={:?} mono={:?}", fonts.ui, fonts.mono);
		fonts
	})
}

/// True when `XDG_CURRENT_DESKTOP` (e.g. `"KDE"` or `"ubuntu:GNOME"`) names `desktop`.
fn desktop_is(desktop: &str) -> bool {
	std::env::var("XDG_CURRENT_DESKTOP")
		.map(|value| desktop_matches(&value, desktop))
		.unwrap_or(false)
}

/// True when the colon-separated desktop list `value` contains `desktop` (ignoring case).
fn desktop_matches(value: &str, desktop: &str) -> bool {
	value
		.split(':')
		.any(|part| part.eq_ignore_ascii_case(desktop))
}

/// KDE Plasma: the user's `kdeglobals`, then the defaults Plasma's global theme wrote.
fn kde_fonts() -> SystemFonts {
	if !desktop_is("KDE") {
		return SystemFonts::default();
	}
	let Some(config) = dirs::config_dir() else {
		return SystemFonts::default();
	};
	let files: [PathBuf; 2] = [
		config.join("kdeglobals"),
		config.join("kdedefaults/kdeglobals"),
	];
	files
		.iter()
		.filter_map(|path| std::fs::read_to_string(path).ok())
		.map(|text| parse_kdeglobals(&text))
		.fold(SystemFonts::default(), |found, next| found.or(|| next))
}

/// GNOME and GTK desktops: GSettings, through the `gsettings` command.
fn gnome_fonts() -> SystemFonts {
	// On KDE, gsettings may exist (installed by GTK apps) but holds GTK's defaults, not the
	// user's choice, so don't ask it there.
	if desktop_is("KDE") {
		return SystemFonts::default();
	}
	let read = |key: &str| {
		run(&["gsettings", "get", "org.gnome.desktop.interface", key])
			.and_then(|out| parse_gsettings_font(&out))
	};
	SystemFonts {
		ui: read("font-name"),
		mono: read("monospace-font-name"),
	}
}

/// Any desktop: what fontconfig picks for the generic `sans-serif` and `monospace` names.
fn fontconfig_fonts() -> SystemFonts {
	let read = |generic: &str| {
		run(&["fc-match", "-f", "%{family[0]}", generic])
			.map(|out| out.trim().to_string())
			.filter(|family| !family.is_empty())
	};
	SystemFonts {
		ui: read("sans-serif"),
		mono: read("monospace"),
	}
}

/// Run a program and return what it printed, or `None` if it is missing or failed.
fn run(args: &[&str]) -> Option<String> {
	let (program, rest) = args.split_first()?;
	let output = Command::new(program).args(rest).output().ok()?;
	if !output.status.success() {
		return None;
	}
	String::from_utf8(output.stdout).ok()
}

/// Read `font=` (UI) and `fixed=` (monospace) from the `[General]` group of a `kdeglobals` file.
fn parse_kdeglobals(text: &str) -> SystemFonts {
	let mut fonts = SystemFonts::default();
	let mut in_general = false;
	for line in text.lines() {
		let line = line.trim();
		if line.starts_with('[') {
			in_general = line == "[General]";
			continue;
		}
		if !in_general {
			continue;
		}
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		match key.trim() {
			"font" => fonts.ui = parse_qt_font(value),
			"fixed" => fonts.mono = parse_qt_font(value),
			_ => {}
		}
	}
	fonts
}

/// The family from a Qt font string such as `"Noto Sans,10,-1,5,400,0,0,0,0,0"`.
fn parse_qt_font(value: &str) -> Option<String> {
	let family = value.split(',').next()?.trim();
	(!family.is_empty()).then(|| family.to_string())
}

/// Style words GNOME's font picker can put between the family and the size,
/// e.g. `'Cantarell Bold 11'`. They are not part of the family name.
const STYLE_WORDS: &[&str] = &[
	"Regular",
	"Thin",
	"Light",
	"Medium",
	"Semi-Bold",
	"Bold",
	"Heavy",
	"Black",
	"Italic",
	"Oblique",
];

/// The family from `gsettings get` output such as `'Cantarell 11'` (size and style are dropped).
fn parse_gsettings_font(output: &str) -> Option<String> {
	let text = output.trim().trim_matches('\'').trim();
	// The size is the last word, when it is a number; everything before it is the family.
	let mut family = match text.rsplit_once(' ') {
		Some((name, size)) if size.parse::<f32>().is_ok() => name.trim(),
		_ => text,
	};
	// Then drop trailing style words, but never the whole name.
	while let Some((name, last)) = family.rsplit_once(' ') {
		if !STYLE_WORDS.contains(&last) {
			break;
		}
		family = name.trim();
	}
	(!family.is_empty()).then(|| family.to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn qt_font_family() {
		assert_eq!(
			parse_qt_font("IBM Plex Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1,,0,0").as_deref(),
			Some("IBM Plex Sans")
		);
		assert_eq!(parse_qt_font("Noto Sans").as_deref(), Some("Noto Sans"));
		assert_eq!(parse_qt_font(""), None);
		assert_eq!(parse_qt_font(",10"), None);
	}

	#[test]
	fn kdeglobals_general_group_only() {
		let text = "\
[Colors:View]
font=Wrong Font,10

[General]
ColorScheme=BreezeDark
fixed=IBM Plex Mono,10,-1,5,400,0,0,0,0,0
font=IBM Plex Sans,10,-1,5,400,0,0,0,0,0

[WM]
fixed=Also Wrong,10
";
		assert_eq!(
			parse_kdeglobals(text),
			SystemFonts {
				ui: Some("IBM Plex Sans".into()),
				mono: Some("IBM Plex Mono".into()),
			}
		);
		assert_eq!(
			parse_kdeglobals("[General]\nColorScheme=Breeze\n"),
			SystemFonts::default()
		);
	}

	#[test]
	fn gsettings_font_family() {
		assert_eq!(
			parse_gsettings_font("'Cantarell 11'\n").as_deref(),
			Some("Cantarell")
		);
		assert_eq!(
			parse_gsettings_font("'Noto Sans Bold 10.5'").as_deref(),
			Some("Noto Sans")
		);
		assert_eq!(
			parse_gsettings_font("'Cantarell Bold Italic 11'").as_deref(),
			Some("Cantarell")
		);
		assert_eq!(
			parse_gsettings_font("'IBM Plex Sans  10'").as_deref(),
			Some("IBM Plex Sans")
		);
		// A lone style word is the whole name, so it stays.
		assert_eq!(parse_gsettings_font("'Bold 11'").as_deref(), Some("Bold"));
		assert_eq!(
			parse_gsettings_font("'Source Code Pro'").as_deref(),
			Some("Source Code Pro")
		);
		assert_eq!(parse_gsettings_font("''"), None);
		assert_eq!(parse_gsettings_font(""), None);
	}

	#[test]
	fn desktop_names_are_matched_per_part() {
		assert!(desktop_matches("KDE", "KDE"));
		assert!(desktop_matches("kde", "KDE"));
		assert!(desktop_matches("ubuntu:GNOME", "GNOME"));
		assert!(!desktop_matches("ubuntu:GNOME", "KDE"));
		assert!(!desktop_matches("X-Cinnamon", "KDE"));
		assert!(!desktop_matches("", "KDE"));
	}

	#[test]
	fn missing_fonts_are_filled_from_the_next_source() {
		let first = SystemFonts {
			ui: Some("A".into()),
			mono: None,
		};
		let merged = first.or(|| SystemFonts {
			ui: Some("B".into()),
			mono: Some("C".into()),
		});
		assert_eq!(merged.ui.as_deref(), Some("A"));
		assert_eq!(merged.mono.as_deref(), Some("C"));
	}
}
