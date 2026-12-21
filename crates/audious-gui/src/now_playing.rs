//! Right dock: album art, track details and the technical signal path.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::actions::{CONTEXT, ScrollToPlaying, ToggleLyrics, ToggleMiniPlayer};
use crate::ui::IconName;
use crate::ui::button::{Button, ButtonCustomVariant};
use crate::ui::tooltip::Tooltip;
use crate::ui::{ActiveTheme, h_flex, rems_from_px, v_flex};
use gpui::{
	AnyView, App, AppContext, ClickEvent, Context, Div, Entity, FontWeight, Image, ImageFormat,
	ImageSource, InteractiveElement, IntoElement, ObjectFit, ParentElement, Render, RenderImage,
	SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, hsla, img,
	prelude::FluentBuilder, px,
};

use audious_core::SignalPath;
use audious_core::output::SampleFormat;
use audious_library::CoverCache;

use crate::cover::{self, ColorGrid};
use crate::cover_picker;
use crate::format;
use crate::lyrics_view::LyricsView;
use crate::script_fonts::{ScriptFonts, text_cell};
use crate::state::{AppState, Transport};
use crate::state_update::update_state;
use crate::theme;
use crate::workspace::glow;

/// How the now-playing panel is laid out; chosen by the workspace from the window shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanelShape {
	/// A side dock: cover on top (a square `cover` pixels wide), details below.
	Column { cover: f32 },
	/// A short strip above the playlist (portrait windows): cover on the left (a square `cover`
	/// pixels wide), details beside it.
	Strip { cover: f32 },
}

pub struct NowPlayingPanel {
	state: Entity<AppState>,
	shape: PanelShape,
	/// Cover for this path (`None` = the track has no art).
	art: Option<(PathBuf, Option<Cover>)>,
	loading: Option<PathBuf>,
	/// What the panel last drew from the app state; used to skip redraws when only the playback
	/// position changed (about ten times a second while playing).
	drawn: NowDrawn,
	/// The playing track's lyrics (looked up when the track changes).
	lyrics: Entity<LyricsView>,
	/// Whether the playing track's lyrics were found, as last drawn (see the observer in `new`).
	lyrics_offered: bool,
	/// Whether the lyrics are shown in place of the cover. They only are while the track has
	/// some, so a track without lyrics always shows its cover.
	showing_lyrics: bool,
	/// Whether the mouse is over the cover, which shows the eyedropper button.
	cover_hovered: bool,
}

/// A decoded cover, ready for the GPU.
///
/// We decode covers ourselves instead of handing GPUI the file bytes (`ImageSource::Image`),
/// because GPUI keeps every image decoded that way, in memory and on the graphics card, until
/// the app quits. Owning the decoded image lets us free the old cover when the track changes.
#[derive(Clone)]
struct Cover {
	/// Fingerprint of the image file's bytes (see [`cover::fingerprint`]). Tracks of one album
	/// usually share a cover; the same fingerprint means it can be reused instead of decoded and
	/// uploaded again. A color picked from the cover is saved under it too.
	hash: u64,
	/// The decoded cover, then smaller copies of it (see [`cover::with_smaller_copies`]).
	copies: Vec<Arc<RenderImage>>,
	/// The cover boiled down to its colors, for the Dynamic visualizers and themes. Built
	/// around `picked` if there is one.
	grid: Option<Arc<ColorGrid>>,
	/// The color picked from this cover with the eyedropper (`0xRRGGBB`), if any.
	picked: Option<u32>,
	/// A small blurred copy, drawn behind the lyrics (see [`cover::blurred_backdrop`]).
	backdrop: Option<Arc<RenderImage>>,
}

impl Cover {
	/// Every image of this cover on the graphics card: the copies and the backdrop.
	fn into_images(self) -> Vec<Arc<RenderImage>> {
		let mut images = self.copies;
		images.extend(self.backdrop);
		images
	}

	/// This cover with its colors built around `picked` (`0xRRGGBB`; `None` for the cover's
	/// own colors). Unchanged if they already are.
	fn with_picked(mut self, picked: Option<u32>) -> Self {
		if self.picked != picked {
			let color = picked.map(|rgb| gpui::rgb(rgb).into());
			self.grid = cover::color_grid_of(&self.copies, color).map(Arc::new);
			self.picked = picked;
		}
		self
	}

	/// True if both are the very same decoded image (shared, not just equal).
	fn same_as(&self, other: &Cover) -> bool {
		match (self.copies.first(), other.copies.first()) {
			(Some(a), Some(b)) => Arc::ptr_eq(a, b),
			_ => false,
		}
	}
}

/// The parts of the app state this panel shows. If none of these changed, it doesn't need to
/// redraw.
#[derive(Debug, Clone, PartialEq)]
struct NowDrawn {
	track: Option<PathBuf>,
	signal: Option<SignalPath>,
	/// Output rate and sample format (they can change when the output device changes).
	output: Option<(u32, SampleFormat)>,
	/// The volume's bits, so it can be compared exactly (it decides the "Note" row and details).
	volume_bits: u32,
	exclusive: bool,
	/// Library and playlist edits (track labels and year come from the library).
	edits: u64,
	/// Playing (not paused or stopped): the title glows in the accent color.
	playing: bool,
}

impl NowDrawn {
	fn of(s: &AppState) -> Self {
		let now = s.now.as_ref();
		Self {
			track: now.map(|n| n.info.path.clone()),
			signal: now.map(|n| n.path),
			output: now.map(|n| (n.output.sample_rate, n.output.sample_format)),
			volume_bits: s.settings.volume.to_bits(),
			exclusive: s.exclusive.is_some(),
			edits: s.edits(),
			playing: s.transport == Transport::Playing,
		}
	}
}

impl NowPlayingPanel {
	pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
		cx.observe(&state, |this, state, cx| {
			this.load_art(cx);
			let drawn = NowDrawn::of(state.read(cx));
			if drawn != this.drawn {
				this.drawn = drawn;
				cx.notify();
			}
		})
		.detach();
		let lyrics = cx.new(|cx| LyricsView::new(state.clone(), cx));
		// Redraw when the lyrics arrive or go, so the cover starts (or stops) offering them.
		// (Not when only the highlighted line moves: the lyrics redraw themselves for that.)
		cx.observe(&lyrics, |this, lyrics, cx| {
			let offered = lyrics.read(cx).has_lyrics();
			if offered != this.lyrics_offered {
				this.lyrics_offered = offered;
				cx.notify();
			}
		})
		.detach();
		Self {
			drawn: NowDrawn::of(state.read(cx)),
			state,
			shape: PanelShape::Column { cover: 260.0 },
			art: None,
			loading: None,
			lyrics,
			lyrics_offered: false,
			showing_lyrics: false,
			cover_hovered: false,
		}
	}

	/// True when the playing track has lyrics to show.
	pub fn has_lyrics(&self, cx: &App) -> bool {
		self.lyrics.read(cx).has_lyrics()
	}

	/// Show the lyrics in place of the cover, or the cover again.
	pub fn toggle_lyrics(&mut self, cx: &mut Context<Self>) {
		self.showing_lyrics = !self.showing_lyrics;
		cx.notify();
	}

	/// Show the lyrics in place of the cover (if they aren't already).
	pub fn show_lyrics(&mut self, cx: &mut Context<Self>) {
		self.showing_lyrics = true;
		cx.notify();
	}

	/// Change the arrangement (the workspace calls this when the window or dock size changes).
	pub fn set_shape(&mut self, shape: PanelShape, cx: &mut Context<Self>) {
		if self.shape != shape {
			self.shape = shape;
			cx.notify();
		}
	}

	/// The color grid of the cover of the track at `playing` (the playing track), for the
	/// Dynamic visualizers. While that track's cover is still loading, the previous track's
	/// (tracks of an album usually share a cover). `None` if there is no cover.
	pub fn cover_grid(&self, playing: &Path) -> Option<Arc<ColorGrid>> {
		let still_loading = self.loading.as_deref() == Some(playing);
		let (path, cover) = self.art.as_ref()?;
		if path != playing && !still_loading {
			return None;
		}
		cover.as_ref()?.grid.clone()
	}

	/// The decoded cover of the track at `playing`, in the smallest copy that still fills a
	/// square `box_pixels` screen pixels wide (so the graphics card never has to shrink it much,
	/// which looks jagged). `None` if the track has no cover.
	///
	/// While the track's cover is still loading, the previous one is kept if it is probably the
	/// same album (so the cover doesn't flash between tracks). Otherwise `None`, so the old
	/// album's cover never lingers on a different album's track.
	pub fn cover_image(&self, playing: &Path, box_pixels: f32) -> Option<Arc<RenderImage>> {
		cover::for_box(&self.cover_for(playing)?.copies, box_pixels).cloned()
	}

	/// The blurred copy of the playing track's cover, drawn behind its lyrics. Follows the same
	/// rules as [`Self::cover_image`].
	fn backdrop_image(&self, playing: &Path) -> Option<Arc<RenderImage>> {
		self.cover_for(playing)?.backdrop.clone()
	}

	/// The cover to show for the track at `playing` (see [`Self::cover_image`]).
	fn cover_for(&self, playing: &Path) -> Option<&Cover> {
		let still_loading = self.loading.as_deref() == Some(playing);
		let (path, cover) = self.art.as_ref()?;
		if path != playing && !(still_loading && likely_same_album(path, playing)) {
			return None;
		}
		cover.as_ref()
	}

	/// Use `picked` (`0xRRGGBB`) as the color the Dynamic themes and visualizers are built
	/// around for the cover whose fingerprint is `hash`, or with `None` go back to that cover's
	/// own colors. It is saved for that cover, so every track that shows it gets the same
	/// colors. If the cover is on screen, the window is repainted in them.
	fn set_picked_color(&mut self, hash: u64, picked: Option<u32>, cx: &mut Context<Self>) {
		update_state(&self.state, cx, |s| {
			s.settings.set_cover_color(hash, picked)
		});
		// The cover on screen may be the previous track's while the next one loads (same
		// album); either way it is the one kept in `art`.
		if let Some((_, slot)) = self.art.as_mut()
			&& let Some(cover) = slot.take()
		{
			*slot = Some(if cover.hash == hash {
				cover.with_picked(picked)
			} else {
				cover
			});
		}
		// Only the colors of the cover on screen go to the theme.
		let playing = self.playing_path(cx);
		let shown = playing
			.and_then(|path| self.cover_for(&path))
			.filter(|c| c.hash == hash);
		if let Some(cover) = shown {
			theme::set_cover_colors(cover.grid.as_ref().map(|g| g.theme), cx);
		}
		cx.notify();
	}

	/// The playing track's path, if a track is playing.
	fn playing_path(&self, cx: &App) -> Option<PathBuf> {
		Some(self.state.read(cx).now.as_ref()?.info.path.clone())
	}

	/// Open the eyedropper popup on the playing track's cover. Picking a color there builds
	/// the Dynamic themes around it.
	fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let Some(playing) = self.playing_path(cx) else {
			return;
		};
		// Cloning the list copies handles to the decoded images, not the images themselves.
		let Some((hash, copies)) = self.cover_for(&playing).map(|c| (c.hash, c.copies.clone()))
		else {
			return;
		};
		// A weak handle: the popup shouldn't keep the panel alive.
		let panel = cx.entity().downgrade();
		cover_picker::open(
			copies,
			move |rgb, _, cx| {
				// Saved for the cover the popup shows, even if the track has moved on meanwhile.
				let _ = panel.update(cx, |panel, cx| panel.set_picked_color(hash, Some(rgb), cx));
			},
			window,
			cx,
		);
	}

	/// The grey eyedropper button in the cover's bottom-right corner, shown while the mouse is
	/// over the cover and a Dynamic theme is on (only they take their colors from the cover).
	/// It opens the eyedropper popup, or, once a color was picked for this cover, goes back to
	/// the cover's own colors. `None` while it isn't shown.
	fn eyedropper(&self, cx: &mut Context<Self>) -> Option<Div> {
		let showing_lyrics = self.showing_lyrics && self.has_lyrics(cx);
		if !self.cover_hovered || showing_lyrics || !theme::dynamic_showing(cx) {
			return None;
		}
		let playing = self.playing_path(cx)?;
		let cover = self.cover_for(&playing)?;
		let (hash, picked) = (cover.hash, cover.picked.is_some());
		let grey = hsla(0., 0., 0.82, 1.);
		let colors = ButtonCustomVariant::new()
			.foreground(grey)
			.hover(hsla(0., 0., 1., 0.18))
			.hover_foreground(gpui::white())
			.active(hsla(0., 0., 1., 0.28));
		let tooltip = if picked {
			"Use the cover's own colors"
		} else {
			"Pick the theme color from the cover"
		};
		let button = div()
			.absolute()
			.right_1p5()
			.bottom_1p5()
			.rounded_full()
			.bg(hsla(0., 0., 0., 0.55))
			.child(
				Button::new("cover-eyedropper")
					// Crossed out once a color is picked: a click goes back to the cover's own.
					.icon(if picked {
						IconName::PipetteOff
					} else {
						IconName::Pipette
					})
					.small()
					.rounded(px(999.))
					.custom(colors)
					.tooltip(tooltip)
					.on_click(cx.listener(move |this, _, window, cx| {
						// The click is the button's: the cover under it mustn't toggle the lyrics.
						cx.stop_propagation();
						if picked {
							this.set_picked_color(hash, None, cx);
						} else {
							this.open_picker(window, cx);
						}
					})),
			);
		Some(button)
	}

	/// Load the cover for the playing track in the background (it may be on a network share).
	fn load_art(&mut self, cx: &mut Context<Self>) {
		let state = self.state.read(cx);
		let Some(path) = state.now.as_ref().map(|n| n.info.path.clone()) else {
			return;
		};
		let cache = CoverCache::new(state.settings.cover_cache_mb);
		let have = self.art.as_ref().is_some_and(|(p, _)| *p == path);
		if have || self.loading.as_ref() == Some(&path) {
			return;
		}
		self.loading = Some(path.clone());
		let task_path = path.clone();
		let previous = self.art.as_ref().and_then(|(_, cover)| cover.clone());
		// GPUI decodes images with its SVG renderer, which it lends us but doesn't let us name;
		// a closure carries it to the background thread.
		let renderer = cx.svg_renderer();
		let decode = move |image: Image| image.to_image_data(renderer);
		let load = cx
			.background_executor()
			.spawn(async move { load_cover(&cache, &task_path, previous, decode) });
		cx.spawn(async move |this, cx| {
			let cover = load.await;
			let _ = this.update(cx, |this, cx| {
				if this.loading.as_ref() != Some(&path) {
					return; // another track started meanwhile; its own load takes over
				}
				this.loading = None;
				// A color picked earlier from this cover (by any track showing it) is used again.
				let settings = &this.state.read(cx).settings;
				let cover = cover.map(|c| {
					let picked = settings.cover_color(c.hash);
					c.with_picked(picked)
				});
				// The Dynamic theme follows the cover (a track without one gets the plain look).
				let colors = cover
					.as_ref()
					.and_then(|c| c.grid.as_ref())
					.map(|g| g.theme);
				theme::set_cover_colors(colors, cx);
				let old = this.art.replace((path, cover.clone())).and_then(|(_, c)| c);
				// Free the old cover's texture on the graphics card, unless it is the same image
				// (same album). Not straight away: see COVER_RELEASE_DELAY.
				if let Some(old) = old
					&& !cover.as_ref().is_some_and(|new| new.same_as(&old))
				{
					release_cover_later(old.into_images(), cx);
				}
				cx.notify();
			});
		})
		.detach();
	}
}

/// True if two tracks are probably from the same album, so they share a cover: they sit in the
/// same folder. A guess, but a cheap one that needs no disk access.
fn likely_same_album(a: &Path, b: &Path) -> bool {
	a.parent() == b.parent()
}

/// How long a replaced cover stays on the graphics card before it is freed.
///
/// GPUI's Vulkan renderer (Blade) destroys an image's texture the moment it is dropped, even if
/// a frame the GPU is still drawing uses it. Freeing covers straight away crashed the GPU
/// ("device lost") when tracks changed quickly. Frames finish within milliseconds, so waiting
/// a second is a wide safety margin, and covers are still freed, so memory doesn't pile up.
const COVER_RELEASE_DELAY: Duration = Duration::from_secs(1);

/// Free `images` (a cover and its smaller copies) on the graphics card after
/// [`COVER_RELEASE_DELAY`]. The playlist's hover popup uses this for its cover too.
pub fn release_cover_later(images: Vec<Arc<RenderImage>>, cx: &mut App) {
	cx.spawn(async move |cx| {
		cx.background_executor().timer(COVER_RELEASE_DELAY).await;
		// Fails only if the app closed meanwhile, and then everything is freed anyway.
		let _ = cx.update(|cx| {
			for image in images {
				cx.drop_image(image, None);
			}
		});
	})
	.detach();
}

/// Read and decode the cover of the track at `path` (from `cache` when it was seen before), and
/// make its smaller copies. Runs on a background thread. Returns
/// `previous` again if the track has the same cover image (as tracks of one album usually do).
fn load_cover(
	cache: &CoverCache,
	path: &Path,
	previous: Option<Cover>,
	decode: impl FnOnce(Image) -> anyhow::Result<Arc<RenderImage>>,
) -> Option<Cover> {
	let art = cache.cover_art(path)?;
	let hash = cover::fingerprint(&art.data);
	if let Some(previous) = previous.filter(|p| p.hash == hash) {
		return Some(previous);
	}
	let format = image_format(art.mime.as_deref());
	match decode(Image::from_bytes(format, art.data)) {
		Ok(image) => {
			let copies = cover::with_smaller_copies(image);
			// The cover's own colors; a color picked from it is applied afterwards, on the UI
			// thread, where the settings are (see `Cover::with_picked`).
			let grid = cover::color_grid_of(&copies, None).map(Arc::new);
			let backdrop = cover::blurred_backdrop(&copies);
			Some(Cover {
				hash,
				copies,
				grid,
				picked: None,
				backdrop,
			})
		}
		Err(e) => {
			log::warn!("cover art for {}: {e}", path.display());
			None
		}
	}
}

/// The image format for a cover's MIME type (e.g. `"image/png"`). JPEG is the most common, so
/// it is the guess when the type is missing or unknown.
pub fn image_format(mime: Option<&str>) -> ImageFormat {
	match mime {
		Some("image/png") => ImageFormat::Png,
		Some("image/webp") => ImageFormat::Webp,
		Some("image/gif") => ImageFormat::Gif,
		Some("image/bmp") => ImageFormat::Bmp,
		_ => ImageFormat::Jpeg,
	}
}

/// `mono` draws the value in the monospace font, for technical values such as sample rates.
fn label_value(
	label: &'static str,
	value: impl Into<SharedString>,
	mono: bool,
	cx: &App,
) -> impl IntoElement {
	let theme = cx.theme();
	h_flex()
		.gap_2()
		.text_xs()
		.child(
			div()
				.w(rems_from_px(64.))
				.flex_shrink_0()
				.text_color(theme.muted_foreground)
				.child(label),
		)
		.child(
			div()
				.min_w_0()
				.truncate()
				.when(mono, |d| d.font_family(theme.mono_font_family.clone()))
				.child(value.into()),
		)
}

/// The color of the signal-path text (see [`format::PathTone`]): green only when bit-perfect,
/// neutral when Audious changes nothing but can't promise more (shared output, a lossy file),
/// amber when Audious changes the audio. Used here and in the status bar.
pub fn path_color(path: &SignalPath, theme: &crate::ui::Theme) -> gpui::Hsla {
	match format::path_tone(path) {
		format::PathTone::BitPerfect => theme.success,
		format::PathTone::Untouched => theme.muted_foreground,
		format::PathTone::Altered => theme.warning,
	}
}

/// Tooltip listing every audio detail (from [`format::audio_details`]) as label/value rows.
/// Used on the signal-path text here and in the status bar.
pub fn audio_tooltip(rows: Vec<(&'static str, String)>) -> Tooltip {
	Tooltip::element(move |_, cx| {
		let theme = cx.theme();
		v_flex()
			.gap_0p5()
			.text_xs()
			.children(rows.iter().map(|(label, value)| {
				h_flex()
					.gap_3()
					.items_start()
					.child(
						div()
							.w(rems_from_px(72.))
							.flex_shrink_0()
							.text_color(theme.muted_foreground)
							.child(*label),
					)
					.child(div().max_w(rems_from_px(360.)).child(value.clone()))
			}))
	})
}

/// The tooltip on the signal-path line (status bar and now-playing panel): every audio detail
/// of the playing track. It reads `state` only when it opens, so a redraw doesn't have to copy
/// those details on the chance that the tooltip is shown.
pub fn signal_path_tooltip(state: &Entity<AppState>, window: &mut Window, cx: &mut App) -> AnyView {
	let s = state.read(cx);
	let rows = match &s.now {
		Some(now) => {
			let settings = &s.settings;
			let mut rows = format::audio_details(
				now,
				s.exclusive.as_ref(),
				settings.volume,
				&settings.music_roots,
			);
			format::add_effect_rows(
				&mut rows,
				format::effect_rows(&now.path, settings, &now.info.replay_gain),
			);
			rows
		}
		None => Vec::new(),
	};
	audio_tooltip(rows).build(window, cx)
}

impl Render for NowPlayingPanel {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		// Made first: it needs `cx` for its click handler, which reading the state below borrows.
		let eyedropper = self.eyedropper(cx);
		let s = self.state.read(cx);
		let (Some(now), Some(labels)) = (s.now.as_ref(), s.now_labels()) else {
			return v_flex()
				.size_full()
				.items_center()
				.justify_center()
				.gap_2()
				.text_sm()
				.text_color(theme.muted_foreground)
				.child(div().text_2xl().child(IconName::Music))
				.child("Nothing playing")
				.into_any_element();
		};
		let info = &now.info;
		// Year, genre and file size come from the library (already read during the scan), so
		// drawing never has to touch the disk. A file outside the library just skips those rows.
		let library_track = s.track(&info.path);
		let year = library_track.and_then(|t| t.year);
		let position = library_track.and_then(|t| format::track_position(t.track_no, t.disc_no));
		let genre = library_track.and_then(|t| t.genre.clone());
		let size = library_track.map(|t| t.size).filter(|&bytes| bytes > 0);
		let title = labels.title.unwrap_or_default();
		let (artist, album) = (labels.artist, labels.album);
		let playing = s.transport == Transport::Playing;

		let cover_side = match self.shape {
			PanelShape::Column { cover } | PanelShape::Strip { cover } => cover,
		};
		// When the track has lyrics, clicking the cover shows them in its place and clicking
		// them shows the cover again. The tooltip is only on the cover, so it doesn't pop up
		// over lyrics being read. A double-click opens the miniplayer, lyrics or not.
		let has_lyrics = self.lyrics.read(cx).has_lyrics();
		let showing_lyrics = has_lyrics && self.showing_lyrics;
		// Behind the lyrics, a blurred copy of the cover fills the square.
		let art = if showing_lyrics {
			self.backdrop_image(&info.path)
		} else {
			self.cover_image(&info.path, cover_side * window.scale_factor())
		};
		let fit = if showing_lyrics {
			ObjectFit::Cover
		} else {
			ObjectFit::Contain
		};
		let cover = div()
			.id("now-playing-cover")
			.relative()
			.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
				if this.cover_hovered != *hovered {
					this.cover_hovered = *hovered;
					cx.notify();
				}
			}))
			.when(!showing_lyrics, |d| {
				d.tooltip(move |window, cx| {
					if has_lyrics {
						let text = "Click for lyrics, double-click for the miniplayer";
						Tooltip::text(text).build(window, cx)
					} else {
						let text = "Double-click for the miniplayer";
						Tooltip::for_action(text, &ToggleMiniPlayer, CONTEXT).build(window, cx)
					}
				})
			})
			// The hand cursor shows that a single click does something.
			.when(has_lyrics, |d| d.cursor_pointer())
			.on_click(move |event: &ClickEvent, window, cx| {
				let clicks = event.click_count();
				// The first click of a double-click has already switched the lyrics (waiting to
				// see whether a second one comes would make them slow), so the second switches
				// them back.
				if has_lyrics && clicks <= 2 {
					window.dispatch_action(Box::new(ToggleLyrics), cx);
				}
				if clicks == 2 {
					window.dispatch_action(Box::new(ToggleMiniPlayer), cx);
				}
			})
			.w(px(cover_side))
			.h(px(cover_side))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded_md()
			.overflow_hidden()
			.bg(theme.muted)
			.map(|d| match art {
				Some(image) => d.child(img(ImageSource::Render(image)).size_full().object_fit(fit)),
				// No cover: a music note, except behind lyrics, where it would get in the way.
				None if showing_lyrics => d,
				None => d
					.text_color(theme.muted_foreground)
					.text_2xl()
					.child(IconName::Music),
			})
			// Laid over the cover, filling its square.
			.when(showing_lyrics, |d| d.child(self.lyrics.clone()))
			.children(eyedropper);

		let path_color = path_color(&now.path, &theme);
		// Just the DAC's name, or the sound server's when shared (there's no single card).
		let output = match &s.exclusive {
			Some(x) => format::card_name(&x.card).to_string(),
			None => crate::sound_server::name().to_string(),
		};

		// Fonts for names in scripts the UI font lacks (Japanese, Arabic, ...).
		let fonts = ScriptFonts::current(cx);
		let details = v_flex()
			.gap_0p5()
			// Clicking the title scrolls the playlist to the playing track, like the title in
			// the toolbar. The row around it keeps it only as wide as its text, so the empty
			// space beside it doesn't react. Like the toolbar's title, it fades to the accent
			// color while playing and back to the text color when paused or stopped.
			.child(
				h_flex().child(glow(
					text_cell(
						div().text_lg().font_weight(FontWeight::SEMIBOLD),
						title,
						&fonts,
					)
					.id("now-playing-title")
					.min_w_0()
					.cursor_pointer()
					.on_click(|_, window, cx| {
						window.dispatch_action(Box::new(ScrollToPlaying), cx)
					}),
					"now-playing-title-glow",
					playing,
					theme.primary,
					theme.foreground,
				)),
			)
			.when_some(artist, |d, a| {
				d.child(text_cell(div().text_color(theme.foreground), a, &fonts))
			})
			.when_some(album, |d, a| {
				d.child(text_cell(
					div().text_sm().text_color(theme.muted_foreground),
					a,
					&fonts,
				))
			});

		// The signal-path line, colored by `path_color`; hovering it shows every audio detail.
		// Cloning an `Entity` copies a handle to the state, not the state itself.
		let tooltip_state = self.state.clone();
		// The label can be long ("ReplayGain · otherwise bit-perfect · extra stereo · ..."), so
		// when the dock is too narrow it wraps between its parts: a part such as "background
		// music" moves down whole. The dot stays on the first line, and so does the "Path" name.
		let path_parts = format::signal_path_parts(&now.path.to_string())
			.into_iter()
			.map(|part| div().flex_shrink_0().child(part));
		let path_row = h_flex()
			.gap_2()
			.items_start()
			.text_xs()
			.child(
				div()
					.w(rems_from_px(64.))
					.flex_shrink_0()
					.text_color(theme.muted_foreground)
					.child("Path"),
			)
			.child(
				div()
					.id("now-playing-signal-path")
					.font_family(theme.mono_font_family.clone())
					.flex_1()
					.min_w_0()
					.flex()
					.gap_1()
					.text_color(path_color)
					.child(div().flex_shrink_0().child("●"))
					.child(
						h_flex()
							.flex_1()
							.min_w_0()
							.flex_wrap()
							.gap_x_2()
							.children(path_parts),
					)
					.tooltip(move |window, cx| signal_path_tooltip(&tooltip_state, window, cx)),
			);
		// "Format" names the codec (how the sound is encoded); the container (the file's
		// wrapper) is left to the signal-path tooltip, as for FLAC it would just repeat "FLAC".
		let stream_rows = v_flex()
			.gap_1()
			.child(label_value("Output", output, true, cx))
			.child(label_value("Format", format::track_format(info), true, cx))
			.when_some(position, |d, (label, value)| {
				d.child(label_value(label, value, true, cx))
			})
			.when_some(genre, |d, g| d.child(label_value("Genre", g, false, cx)))
			.when_some(info.duration, |d, length| {
				d.child(label_value("Length", format::time(length), true, cx))
			})
			.when_some(year, |d, y| {
				d.child(label_value("Year", y.to_string(), true, cx))
			})
			.when_some(size, |d, bytes| {
				d.child(label_value("Size", format::file_size(bytes), true, cx))
			});
		// The engine says whether the volume touches the samples: in exclusive mode the sound
		// card's own volume control may do it instead.
		let volume_scaled = s.now.as_ref().is_some_and(|n| n.path.volume_scaled);
		let volume_note = volume_scaled.then(|| {
			label_value(
				"Note",
				"Volume below 100% scales samples (not bit-perfect)",
				false,
				cx,
			)
		});

		match self.shape {
			PanelShape::Column { .. } => v_flex()
				.size_full()
				.px_3()
				.gap_3()
				.child(cover)
				.child(details)
				.child(
					v_flex()
						.gap_1()
						.pt_2()
						.border_t_1()
						.border_color(theme.border)
						.child(path_row)
						.child(stream_rows)
						.children(volume_note),
				)
				.into_any_element(),
			PanelShape::Strip { .. } => h_flex()
				.size_full()
				.px_3()
				.py_3()
				.gap_3()
				.items_start()
				.child(cover)
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.gap_2()
						.overflow_hidden()
						.child(details)
						// First technical line, so the short strip never clips it.
						.child(path_row)
						.child(stream_rows)
						.children(volume_note),
				)
				.into_any_element(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use image::{Frame, ImageBuffer, Rgba};
	use std::cell::Cell;

	/// A small solid red image, standing in for a decoded cover.
	fn red_cover() -> Arc<RenderImage> {
		let buffer = ImageBuffer::from_pixel(8, 8, Rgba([30, 30, 200, 255]));
		Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
	}

	#[test]
	fn the_next_track_of_an_album_reuses_the_cover_and_its_colors() {
		// The tracks aren't real audio files, so their folder's cover.jpg is used. Its bytes
		// needn't be a real image either: `decode` below ignores them.
		let dir = std::env::temp_dir().join(format!("audious-album-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("create the test folder");
		std::fs::write(dir.join("cover.jpg"), b"album cover").expect("write the cover");
		// The test's own cache, removed with the folder at the end.
		let cache = CoverCache::in_dir(dir.join("cache"), 1024 * 1024);
		let decodes = Cell::new(0);
		let decode = |_: Image| {
			decodes.set(decodes.get() + 1);
			Ok(red_cover())
		};

		let first =
			load_cover(&cache, &dir.join("01.flac"), None, decode).expect("first track's cover");
		let second = load_cover(&cache, &dir.join("02.flac"), Some(first.clone()), decode)
			.expect("second track's cover");
		assert_eq!(decodes.get(), 1, "the shared cover is decoded once");
		assert!(second.same_as(&first), "the decoded cover is reused");
		let same_grid = match (&first.grid, &second.grid) {
			(Some(a), Some(b)) => Arc::ptr_eq(a, b),
			_ => false,
		};
		assert!(same_grid, "the colors are reused, not worked out again");

		// A different cover (the next album) is decoded and gets its own colors.
		std::fs::write(dir.join("cover.jpg"), b"another album").expect("rewrite the cover");
		let third = load_cover(&cache, &dir.join("03.flac"), Some(second.clone()), decode)
			.expect("third track's cover");
		assert_eq!(decodes.get(), 2, "a new cover is decoded");
		assert!(!third.same_as(&second));

		std::fs::remove_dir_all(&dir).ok();
	}

	#[test]
	fn tracks_in_one_folder_are_the_same_album() {
		assert!(likely_same_album(
			Path::new("/music/a/01.flac"),
			Path::new("/music/a/02.flac")
		));
	}

	#[test]
	fn tracks_in_different_folders_are_different_albums() {
		assert!(!likely_same_album(
			Path::new("/music/a/01.flac"),
			Path::new("/music/b/01.flac")
		));
	}
}
