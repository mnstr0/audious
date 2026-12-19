//! The small box that appears when the mouse rests on a playlist row: the track's cover next to
//! its album, other tags, format and file size.
//!
//! Modelled on Audacious's info popup: grey labels beside their values, each shown only when
//! the track has it, and a cover at least an inch square (as tall as the text beside it).
//!
//! GPUI's `.tooltip(...)` does most of the timing: it opens the popup after the mouse has
//! rested on a row for half a second, and closes it when the mouse leaves the row or a button
//! is pressed. GPUI's half second can't be changed, so the popup then stays invisible for
//! [`EXTRA_DELAY`] more before it shows.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
	AnyView, App, AppContext, Context, Entity, Image, ImageSource, IntoElement, ObjectFit,
	ParentElement, Render, RenderImage, SharedString, Styled, StyledImage, Window, div, img,
	prelude::FluentBuilder, px, relative, rems,
};

use audious_library::{CoverCache, Track};

use crate::cover;
use crate::format;
use crate::now_playing::{image_format, release_cover_later};
use crate::script_fonts::{ScriptFonts, text_cell};
use crate::state::AppState;
use crate::ui::{ActiveTheme, IconName, h_flex, rems_from_px, v_flex};

/// The smallest the cover square gets, in logical pixels (about an inch on a normal screen).
/// Usually it is bigger: as tall as the text beside it (see [`cover_side`]).
const MIN_COVER_SIDE: f32 = 96.;
/// The popup's text size, in rems (the same as GPUI's `text_sm`).
const TEXT_SIZE: f32 = 0.875;
/// The popup's line height, as a multiple of [`TEXT_SIZE`]. Set explicitly (rather than
/// inherited) so the text's height, and with it the cover's, can be worked out in advance.
const LINE_HEIGHT: f32 = 1.6;
/// The widest a tag value may get before it is cut short with "…".
const MAX_VALUE_WIDTH: f32 = 320.;
/// How long the popup stays invisible after GPUI opens it (GPUI itself waits half a second), so
/// it shows after the mouse has rested on a row for three-quarters of a second. The cover starts
/// loading meanwhile, so it is usually ready when the popup appears.
const EXTRA_DELAY: Duration = Duration::from_millis(250);

/// Where the popup's cover is up to.
enum CoverState {
	/// Being read and decoded on a background thread.
	Loading,
	/// The track has no cover (or it couldn't be read).
	Missing,
	/// The decoded cover, already shrunk to about the size it is drawn at.
	Ready(Arc<RenderImage>),
}

/// The hover popup for one playlist track. GPUI creates one each time the popup opens and
/// drops it when it closes.
pub struct TrackPopup {
	/// `(label, value)` rows, e.g. `("Artist", "Nina Simone")`.
	lines: Vec<(&'static str, SharedString)>,
	cover: CoverState,
	/// Width and height of the cover square, in logical pixels.
	cover_side: f32,
	/// False until [`EXTRA_DELAY`] has passed; until then the popup draws nothing.
	shown: bool,
}

impl TrackPopup {
	/// The popup for the track at `path`, as the view GPUI's `.tooltip(...)` expects.
	pub fn build(
		state: &Entity<AppState>,
		path: &Path,
		window: &mut Window,
		cx: &mut App,
	) -> AnyView {
		let s = state.read(cx);
		let lines = popup_lines(path, s.track(path));
		let cache = CoverCache::new(s.settings.cover_cache_mb);
		let line_height = f32::from(window.rem_size()) * TEXT_SIZE * LINE_HEIGHT;
		let cover_side = cover_side(lines.len(), line_height);
		// The cover is drawn in physical pixels, so a sharp copy depends on the screen's scale.
		let cover_pixels = cover_side * window.scale_factor();
		let path = path.to_path_buf();
		cx.new(|cx| {
			let popup = Self {
				lines,
				cover: CoverState::Loading,
				cover_side,
				shown: false,
			};
			popup.load_cover(cache, path, cover_pixels, cx);
			popup.show_after_extra_delay(cx);
			// Free the cover's texture on the graphics card once the popup closes (not straight
			// away; see `release_cover_later`).
			cx.on_release(|popup: &mut Self, cx| {
				if let CoverState::Ready(image) = &popup.cover {
					release_cover_later(vec![image.clone()], cx);
				}
			})
			.detach();
			popup
		})
		.into()
	}

	/// Make the popup visible once [`EXTRA_DELAY`] has passed.
	fn show_after_extra_delay(&self, cx: &mut Context<Self>) {
		cx.spawn(async move |this, cx| {
			cx.background_executor().timer(EXTRA_DELAY).await;
			// Fails if the popup closed meanwhile (the mouse moved on): nothing to show then.
			let _ = this.update(cx, |this, cx| {
				this.shown = true;
				cx.notify();
			});
		})
		.detach();
	}

	/// Read and decode the cover of `path` on a background thread (it may be on a network share),
	/// then show it.
	fn load_cover(
		&self,
		cache: CoverCache,
		path: PathBuf,
		cover_pixels: f32,
		cx: &mut Context<Self>,
	) {
		// GPUI decodes images with its SVG renderer; a closure carries it to the background thread.
		let renderer = cx.svg_renderer();
		let load = cx.background_executor().spawn(async move {
			let art = cache.cover_art(&path)?;
			let image = Image::from_bytes(image_format(art.mime.as_deref()), art.data);
			match image.to_image_data(renderer) {
				// Keep only the smallest copy that still fills the square: a large cover would
				// otherwise use megabytes of memory for a thumbnail.
				Ok(full) => {
					cover::for_box(&cover::with_smaller_copies(full), cover_pixels).cloned()
				}
				Err(e) => {
					log::warn!("cover art for {}: {e}", path.display());
					None
				}
			}
		});
		cx.spawn(async move |this, cx| {
			let image = load.await;
			// Fails if the popup closed meanwhile; the image was never drawn, so dropping it is
			// all the cleaning up it needs.
			let _ = this.update(cx, |this, cx| {
				this.cover = match image {
					Some(image) => CoverState::Ready(image),
					None => CoverState::Missing,
				};
				cx.notify();
			});
		})
		.detach();
	}
}

impl Render for TrackPopup {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		if !is_visible(self.shown, window.is_window_hovered()) {
			// An empty box: no size, no background, so nothing appears.
			return div().into_any_element();
		}
		// Fonts for titles in scripts the UI font lacks (Japanese, Arabic, ...).
		let fonts = ScriptFonts::current(cx);
		let theme = cx.theme();
		// The square is there from the start, so the popup doesn't change size when the cover
		// arrives; a music note stands in when there is none.
		let cover = div()
			.size(px(self.cover_side))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded_md()
			.overflow_hidden()
			.bg(theme.muted)
			.map(|d| match &self.cover {
				CoverState::Ready(image) => d.child(
					img(ImageSource::Render(image.clone()))
						.size_full()
						.object_fit(ObjectFit::Contain),
				),
				CoverState::Loading => d,
				CoverState::Missing => d
					.text_color(theme.muted_foreground)
					.text_2xl()
					.child(IconName::Music),
			});
		// Two columns, so the values line up: grey labels on the right of theirs, values left.
		let labels = v_flex()
			.flex_shrink_0()
			.items_end()
			.italic()
			.text_color(theme.muted_foreground)
			.children(self.lines.iter().map(|(label, _)| div().child(*label)));
		let values = v_flex()
			.min_w_0()
			.max_w(rems_from_px(MAX_VALUE_WIDTH))
			.children(
				self.lines
					.iter()
					.map(|(_, value)| text_cell(div().truncate(), value.clone(), &fonts)),
			);
		h_flex()
			.font_family(theme.font_family.clone())
			.bg(theme.popover)
			.text_color(theme.popover_foreground)
			.border_1()
			.border_color(theme.border)
			.shadow_md()
			.rounded_md()
			.p_2()
			.gap_3()
			// The cover is as tall as the text, unless the text has only a line or two; then
			// the text sits halfway down beside it.
			.items_center()
			.text_size(rems(TEXT_SIZE))
			.line_height(relative(LINE_HEIGHT))
			.child(cover)
			.child(h_flex().items_start().gap_2().child(labels).child(values))
			.into_any_element()
	}
}

/// Whether the popup draws itself: only once [`EXTRA_DELAY`] has passed (`shown`) and while
/// the mouse pointer is inside the Audious window (`pointer_in_window`).
///
/// GPUI decides whether a row is still hovered from the last mouse position it saw. When the
/// pointer leaves for another window no more moves arrive, so that position stays on the row
/// and GPUI would keep (or even first open) the popup. GPUI does notice the pointer leaving and
/// redraws the window then, so checking it here hides the popup.
fn is_visible(shown: bool, pointer_in_window: bool) -> bool {
	shown && pointer_in_window
}

/// The popup's `(label, value)` rows for the track at `path`: album first, then the other
/// tags, and the file's format and size. Title, artist, disc, track number and length are
/// left out (the row itself shows them), and so is anything the track lacks. A file the library
/// doesn't know shows just the format its extension names.
fn popup_lines(path: &Path, track: Option<&Track>) -> Vec<(&'static str, SharedString)> {
	let Some(t) = track else {
		return file_kind(path)
			.map(|kind| ("Format", kind.into()))
			.into_iter()
			.collect();
	};
	let mut lines = Vec::new();
	let mut add = |label: &'static str, value: Option<String>| {
		if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
			lines.push((label, value.into()));
		}
	};
	add("Release", t.album.clone());
	add("Genre", t.genre.clone());
	add("Year", t.year.map(|y| y.to_string()));
	add("Format", library_format(t));
	add("Size", (t.size > 0).then(|| format::file_size(t.size)));
	lines
}

/// Width and height of the cover square for `lines` lines of text `line_height` pixels tall:
/// as tall as the text, so no empty space is left under the cover, but never smaller than
/// [`MIN_COVER_SIDE`].
fn cover_side(lines: usize, line_height: f32) -> f32 {
	(lines as f32 * line_height).max(MIN_COVER_SIDE)
}

/// The file's type from its extension, in capitals: `FLAC`, `MP3`, `M4A`. `None` without one.
fn file_kind(path: &Path) -> Option<String> {
	let extension = path.extension()?.to_str()?;
	Some(extension.to_uppercase())
}

/// The track's format from what the library scan recorded, in the same style as the
/// now-playing panel: `FLAC · 24-bit · 96 kHz · 2686 kbit/s`. Parts the scan didn't find are
/// skipped. The library doesn't store the codec, so the file's extension names the type.
fn library_format(t: &Track) -> Option<String> {
	let mut parts: Vec<String> = file_kind(&t.path).into_iter().collect();
	if let Some(bits) = t.bit_depth {
		parts.push(format!("{bits}-bit"));
	}
	if let Some(hz) = t.sample_rate {
		parts.push(format::rate(hz));
	}
	if let Some(kbps) = t.bitrate_kbps {
		parts.push(format::bitrate(kbps));
	}
	(!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hidden_until_the_delay_and_while_the_pointer_is_in_another_window() {
		assert!(!is_visible(false, true));
		assert!(!is_visible(true, false));
		assert!(!is_visible(false, false));
		assert!(is_visible(true, true));
	}

	#[test]
	fn album_comes_first_and_what_the_row_shows_is_left_out() {
		let track = Track {
			path: "/music/a.flac".into(),
			size: 38_200_000,
			title: Some("Sinnerman".into()),
			artist: Some("Nina Simone".into()),
			album: Some("Pastel Blues".into()),
			genre: Some("Jazz".into()),
			year: Some(1965),
			track_no: Some(9),
			disc_no: Some(1),
			duration_ms: 622_000,
			sample_rate: Some(96_000),
			bit_depth: Some(24),
			bitrate_kbps: Some(2686),
			..Track::default()
		};
		let lines = popup_lines(&track.path, Some(&track));
		let labels: Vec<&str> = lines.iter().map(|(label, _)| *label).collect();
		assert_eq!(labels, ["Release", "Genre", "Year", "Format", "Size"]);
		assert_eq!(lines[0].1.as_ref(), "Pastel Blues");
		assert_eq!(lines[3].1.as_ref(), "FLAC · 24-bit · 96 kHz · 2686 kbit/s");
		assert_eq!(lines[4].1.as_ref(), "38.2 MB");
	}

	#[test]
	fn missing_and_blank_tags_are_left_out() {
		let track = Track {
			path: "/music/b.mp3".into(),
			title: Some("Untitled".into()),
			album_artist: Some("Various".into()),
			genre: Some("  ".into()),
			..Track::default()
		};
		let lines = popup_lines(&track.path, Some(&track));
		assert_eq!(lines, vec![("Format", "MP3".into())]);
	}

	#[test]
	fn the_cover_is_as_tall_as_the_text() {
		assert_eq!(cover_side(5, 24.), 120.);
	}

	#[test]
	fn the_cover_never_shrinks_below_its_minimum() {
		assert_eq!(cover_side(1, 22.4), MIN_COVER_SIDE);
		assert_eq!(cover_side(0, 22.4), MIN_COVER_SIDE);
	}

	#[test]
	fn a_lossy_format_skips_the_bit_depth_it_does_not_have() {
		let track = Track {
			path: "/music/c.Opus".into(),
			sample_rate: Some(48_000),
			bitrate_kbps: Some(160),
			..Track::default()
		};
		assert_eq!(
			library_format(&track).as_deref(),
			Some("OPUS · 48 kHz · 160 kbit/s")
		);
	}

	#[test]
	fn a_file_outside_the_library_shows_its_format() {
		let lines = popup_lines(Path::new("/downloads/Some Song.ogg"), None);
		assert_eq!(lines, vec![("Format", "OGG".into())]);
	}
}
