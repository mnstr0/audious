//! Fonts for text in scripts the UI font doesn't cover (Japanese, Chinese, Korean, Arabic, ...).
//!
//! Why this exists: when a font lacks a character, GPUI's text library (cosmic-text) looks for
//! another font that has it. It only knows a short list of names (e.g. "Noto Sans CJK JP"); if
//! none is installed it checks *every* installed font, for every line that needs it. A
//! playlist of Japanese titles then froze the window for about 300 ms each time it came into
//! view.
//!
//! So, once at startup and on a background thread, we ask fontconfig (which keeps a cache of
//! which characters each font covers) for a font per script, and draw such text in that font
//! directly. If no installed font covers a script, its characters would only show as empty
//! boxes; we show "?" instead, which also avoids the slow search.

use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::Arc;

use gpui::{App, Div, Global, ParentElement, SharedString, Styled, prelude::FluentBuilder};

/// Scripts that UI fonts often lack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScriptGroup {
	/// Chinese characters, Japanese kana, full-width forms and CJK punctuation.
	Cjk,
	Hangul,
	Arabic,
	Hebrew,
	Cyrillic,
	Greek,
	Thai,
	Devanagari,
}

impl ScriptGroup {
	const ALL: [ScriptGroup; 8] = [
		Self::Cjk,
		Self::Hangul,
		Self::Arabic,
		Self::Hebrew,
		Self::Cyrillic,
		Self::Greek,
		Self::Thai,
		Self::Devanagari,
	];

	/// The group a character belongs to, or `None` for Latin, digits, punctuation and other
	/// characters UI fonts normally have.
	pub fn of(ch: char) -> Option<Self> {
		let c = ch as u32;
		Some(match c {
			0x0370..=0x03FF => Self::Greek,
			0x0400..=0x052F => Self::Cyrillic,
			0x0590..=0x05FF => Self::Hebrew,
			0x0600..=0x06FF
			| 0x0750..=0x077F
			| 0x08A0..=0x08FF
			| 0xFB50..=0xFDFF
			| 0xFE70..=0xFEFF => Self::Arabic,
			0x0900..=0x097F => Self::Devanagari,
			0x0E00..=0x0E7F => Self::Thai,
			0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Self::Hangul,
			0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FA1F => Self::Cjk,
			_ => return None,
		})
	}

	/// Characters a font must have to count as covering the group, as fontconfig's `charset`
	/// wants them (hex code points). For CJK: あ (kana), 漢 (Chinese), Ａ (full-width).
	fn sample(self) -> &'static str {
		match self {
			Self::Cjk => "3042 6f22 ff21",
			Self::Hangul => "ac00",
			Self::Arabic => "0627",
			Self::Hebrew => "05d0",
			Self::Cyrillic => "0436",
			Self::Greek => "03b1",
			Self::Thai => "0e01",
			Self::Devanagari => "0915",
		}
	}

	/// Fonts known to cover the group well (the ones cosmic-text itself looks for), tried
	/// after variants of the UI font.
	fn well_known(self) -> &'static [&'static str] {
		match self {
			Self::Cjk => &[
				"Noto Sans CJK JP",
				"Noto Sans CJK SC",
				"Noto Sans CJK TC",
				"Source Han Sans",
			],
			Self::Hangul => &["Noto Sans CJK KR", "Noto Sans KR"],
			Self::Arabic => &["Noto Sans Arabic"],
			Self::Hebrew => &["Noto Sans Hebrew"],
			Self::Cyrillic | Self::Greek => &["Noto Sans", "DejaVu Sans"],
			Self::Thai => &["Noto Sans Thai"],
			Self::Devanagari => &["Noto Sans Devanagari"],
		}
	}
}

/// Which font to use for each script group the UI font lacks, and which groups no installed
/// font covers. Kept as a GPUI global once detection has finished (see [`DetectedFonts`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptFonts {
	fonts: HashMap<ScriptGroup, SharedString>,
	missing: HashSet<ScriptGroup>,
}

/// The GPUI global holding the detected fonts. Behind an `Arc` (a shared pointer), so views
/// that ask for them on every redraw copy a pointer, not the font tables.
struct DetectedFonts(Arc<ScriptFonts>);

impl Global for DetectedFonts {}

impl ScriptFonts {
	/// The detected fonts, or none yet (detection runs in the background at startup).
	pub fn current(cx: &App) -> Arc<ScriptFonts> {
		cx.try_global::<DetectedFonts>()
			.map(|detected| detected.0.clone())
			.unwrap_or_default()
	}

	/// How to draw `text`: the text itself (with characters no font can show replaced by
	/// "?"), and the font to use if it differs from the UI font.
	pub fn prepare(&self, text: SharedString) -> (SharedString, Option<SharedString>) {
		if self.fonts.is_empty() && self.missing.is_empty() {
			return (text, None);
		}
		let mut font = None;
		let mut has_missing = false;
		for group in text.chars().filter_map(ScriptGroup::of) {
			if self.missing.contains(&group) {
				has_missing = true;
			} else if font.is_none() {
				font = self.fonts.get(&group).cloned();
			}
		}
		let shown = if has_missing {
			text.chars()
				.map(|ch| match ScriptGroup::of(ch) {
					Some(group) if self.missing.contains(&group) => '?',
					_ => ch,
				})
				.collect::<String>()
				.into()
		} else {
			text
		};
		(shown, font)
	}

	/// Work out the fonts. Slow-ish (runs `fc-list` once per script), so call it off the UI
	/// thread. `ui_family` is the UI font; `installed` are the families GPUI can load.
	pub fn detect(ui_family: &str, installed: &[String]) -> ScriptFonts {
		let installed: HashSet<&str> = installed.iter().map(String::as_str).collect();
		let mut result = ScriptFonts::default();
		for group in ScriptGroup::ALL {
			// Without fontconfig we can't tell; leave the group to the text library.
			let Some(covering) = families_covering(group.sample()) else {
				continue;
			};
			let covering: Vec<String> = covering
				.into_iter()
				.filter(|family| installed.contains(family.as_str()))
				.collect();
			match choose_family(ui_family, group.well_known(), &covering) {
				Choice::UiFontCovers => {}
				Choice::Use(family) => {
					result.fonts.insert(group, family.into());
				}
				Choice::NoneCovers => {
					result.missing.insert(group);
				}
			}
		}
		log::info!(
			"script fonts: {:?}, none for {:?}",
			result.fonts,
			result.missing
		);
		result
	}
}

/// Start detecting fonts in the background; when done, store them and redraw.
pub fn start_detection(ui_family: SharedString, cx: &mut App) {
	let installed = cx.text_system().all_font_names();
	let detect = cx
		.background_executor()
		.spawn(async move { ScriptFonts::detect(&ui_family, &installed) });
	cx.spawn(async move |cx| {
		let fonts = detect.await;
		// Fails only if the app is closing.
		let _ = cx.update(|cx| {
			cx.set_global(DetectedFonts(Arc::new(fonts)));
			cx.refresh_windows();
		});
	})
	.detach();
}

/// Add `text` to `cell` in the right font for its script (see [`ScriptFonts::prepare`]).
pub fn text_cell(cell: Div, text: impl Into<SharedString>, fonts: &ScriptFonts) -> Div {
	let (shown, font) = fonts.prepare(text.into());
	cell.when_some(font, |d, family| d.font_family(family))
		.child(shown)
}

/// What [`choose_family`] decided for one script group.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Choice {
	/// The UI font has these characters; nothing to do.
	UiFontCovers,
	/// Draw such text in this font.
	Use(String),
	/// No installed font has them.
	NoneCovers,
}

/// Pick a font for a script from the installed families that cover it (`covering`):
/// a variant of the UI font first (e.g. "IBM Plex Sans JP" for "IBM Plex Sans", so the look
/// matches), then a well-known font, then any covering font, preferring sans-serif.
fn choose_family(ui_family: &str, well_known: &[&str], covering: &[String]) -> Choice {
	if covering.iter().any(|f| f == ui_family) {
		return Choice::UiFontCovers;
	}
	// Shortest name first, so "IBM Plex Sans JP" wins over "IBM Plex Sans JP Light".
	let mut sorted: Vec<&String> = covering.iter().collect();
	sorted.sort_by_key(|f| (f.len(), f.as_str()));
	let variant_prefix = format!("{ui_family} ");
	if let Some(family) = sorted.iter().find(|f| f.starts_with(&variant_prefix)) {
		return Choice::Use((*family).clone());
	}
	if let Some(family) = well_known
		.iter()
		.find(|name| covering.iter().any(|f| f == *name))
	{
		return Choice::Use((*family).to_string());
	}
	match sorted
		.iter()
		.find(|f| f.contains("Sans"))
		.or_else(|| sorted.first())
	{
		Some(family) => Choice::Use((*family).clone()),
		None => Choice::NoneCovers,
	}
}

/// Every font family fontconfig says has all the characters in `charset` (hex code points),
/// or `None` if `fc-list` couldn't be run.
fn families_covering(charset: &str) -> Option<Vec<String>> {
	let output = Command::new("fc-list")
		.arg(format!(":charset={charset}"))
		.arg("family")
		.output()
		.ok()?;
	if !output.status.success() {
		return None;
	}
	Some(parse_fc_families(&String::from_utf8_lossy(&output.stdout)))
}

/// `fc-list ... family` prints one font per line, its family names separated by commas
/// (e.g. "IBM Plex Sans JP,IBM Plex Sans JP Light"). Returns each name once.
fn parse_fc_families(output: &str) -> Vec<String> {
	let mut seen = HashSet::new();
	output
		.lines()
		.flat_map(|line| line.split(','))
		.map(|name| name.trim().replace("\\-", "-"))
		.filter(|name| !name.is_empty() && seen.insert(name.clone()))
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn names(list: &[&str]) -> Vec<String> {
		list.iter().map(|s| s.to_string()).collect()
	}

	#[test]
	fn characters_are_grouped_by_script() {
		assert_eq!(ScriptGroup::of('a'), None);
		assert_eq!(ScriptGroup::of('é'), None);
		assert_eq!(ScriptGroup::of('あ'), Some(ScriptGroup::Cjk));
		assert_eq!(ScriptGroup::of('漢'), Some(ScriptGroup::Cjk));
		assert_eq!(ScriptGroup::of('Ａ'), Some(ScriptGroup::Cjk));
		assert_eq!(ScriptGroup::of('한'), Some(ScriptGroup::Hangul));
		assert_eq!(ScriptGroup::of('ب'), Some(ScriptGroup::Arabic));
		assert_eq!(ScriptGroup::of('ж'), Some(ScriptGroup::Cyrillic));
	}

	#[test]
	fn ui_font_that_covers_needs_nothing() {
		let covering = names(&["IBM Plex Sans", "Noto Sans"]);
		assert_eq!(
			choose_family("IBM Plex Sans", &["Noto Sans"], &covering),
			Choice::UiFontCovers
		);
	}

	#[test]
	fn a_variant_of_the_ui_font_comes_first() {
		let covering = names(&[
			"Noto Sans CJK JP",
			"IBM Plex Sans JP Light",
			"IBM Plex Sans JP",
		]);
		assert_eq!(
			choose_family("IBM Plex Sans", &["Noto Sans CJK JP"], &covering),
			Choice::Use("IBM Plex Sans JP".into())
		);
	}

	#[test]
	fn then_a_well_known_font_then_any_sans() {
		let covering = names(&["Droid Serif Fallback", "Noto Sans CJK JP"]);
		assert_eq!(
			choose_family("Inter", &["Noto Sans CJK JP"], &covering),
			Choice::Use("Noto Sans CJK JP".into())
		);
		let covering = names(&["WenQuanYi Zen Hei", "Some Serif", "Droid Sans Fallback"]);
		assert_eq!(
			choose_family("Inter", &["Noto Sans CJK JP"], &covering),
			Choice::Use("Droid Sans Fallback".into())
		);
	}

	#[test]
	fn nothing_covering_is_reported() {
		assert_eq!(
			choose_family("Inter", &["Noto Sans CJK JP"], &[]),
			Choice::NoneCovers
		);
	}

	#[test]
	fn fc_list_output_is_split_into_unique_names() {
		let out = "IBM Plex Sans JP,IBM Plex Sans JP Light\nIBM Plex Sans JP\nNoto Sans CJK JP\n";
		assert_eq!(
			parse_fc_families(out),
			names(&[
				"IBM Plex Sans JP",
				"IBM Plex Sans JP Light",
				"Noto Sans CJK JP"
			])
		);
	}

	#[test]
	fn text_gets_the_font_for_its_script() {
		let mut fonts = ScriptFonts::default();
		fonts
			.fonts
			.insert(ScriptGroup::Cjk, "IBM Plex Sans JP".into());
		let (shown, font) = fonts.prepare("リサフランク420 / 現代のコンピュー".into());
		assert_eq!(shown.as_ref(), "リサフランク420 / 現代のコンピュー");
		assert_eq!(font.as_ref().map(|f| f.as_ref()), Some("IBM Plex Sans JP"));
		let (_, font) = fonts.prepare("Plain Latin".into());
		assert_eq!(font, None);
	}

	#[test]
	fn characters_no_font_has_become_question_marks() {
		let mut fonts = ScriptFonts::default();
		fonts.missing.insert(ScriptGroup::Hangul);
		let (shown, font) = fonts.prepare("Song 한국".into());
		assert_eq!(shown.as_ref(), "Song ??");
		assert_eq!(font, None);
	}
}
