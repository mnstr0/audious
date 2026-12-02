//! Right dock: album art, track details and the technical signal path.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
	App, Context, Entity, FontWeight, Image, ImageFormat, ImageSource, InteractiveElement,
	IntoElement, ObjectFit, ParentElement, Render, SharedString, StatefulInteractiveElement,
	Styled, StyledImage, Window, div, img, prelude::FluentBuilder, px,
};

use crate::format;
use crate::layout;
use crate::state::AppState;

/// How the now-playing panel is laid out; chosen by the workspace from the window shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanelShape {
	/// A side dock: cover on top (a square `cover` pixels wide), details below.
	Column { cover: f32 },
	/// A short strip above the playlist (portrait windows): cover on the left, details beside it.
	Strip,
}

pub struct NowPlayingPanel {
	state: Entity<AppState>,
	shape: PanelShape,
	/// Cover for this path (`None` image = the track has no art).
	art: Option<(PathBuf, Option<Arc<Image>>)>,
	loading: Option<PathBuf>,
}

impl NowPlayingPanel {
	pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
		cx.observe(&state, |this, _, cx| {
			this.load_art(cx);
			cx.notify();
		})
		.detach();
		Self {
			state,
			shape: PanelShape::Column { cover: 260.0 },
			art: None,
			loading: None,
		}
	}

	/// Change the arrangement (the workspace calls this when the window or dock size changes).
	pub fn set_shape(&mut self, shape: PanelShape, cx: &mut Context<Self>) {
		if self.shape != shape {
			self.shape = shape;
			cx.notify();
		}
	}

	/// Load the cover for the playing track in the background (it may be on a network share).
	fn load_art(&mut self, cx: &mut Context<Self>) {
		let Some(path) = self
			.state
			.read(cx)
			.now
			.as_ref()
			.map(|n| n.info.path.clone())
		else {
			return;
		};
		let have = self.art.as_ref().is_some_and(|(p, _)| *p == path);
		if have || self.loading.as_ref() == Some(&path) {
			return;
		}
		self.loading = Some(path.clone());
		let task_path = path.clone();
		let load = cx.background_executor().spawn(async move {
			audios_library::cover_art(&task_path).map(|art| {
				let format = match art.mime.as_deref() {
					Some("image/png") => ImageFormat::Png,
					Some("image/webp") => ImageFormat::Webp,
					Some("image/gif") => ImageFormat::Gif,
					Some("image/bmp") => ImageFormat::Bmp,
					_ => ImageFormat::Jpeg,
				};
				Arc::new(Image::from_bytes(format, art.data))
			})
		});
		cx.spawn(async move |this, cx| {
			let image = load.await;
			let _ = this.update(cx, |this, cx| {
				if this.loading.as_ref() == Some(&path) {
					this.loading = None;
					this.art = Some((path, image));
					cx.notify();
				}
			});
		})
		.detach();
	}
}

fn label_value(label: &'static str, value: impl Into<SharedString>, cx: &App) -> impl IntoElement {
	let theme = cx.theme();
	h_flex()
		.gap_2()
		.text_xs()
		.child(
			div()
				.w(px(64.))
				.flex_shrink_0()
				.text_color(theme.muted_foreground)
				.child(label),
		)
		.child(div().min_w_0().truncate().child(value.into()))
}

/// Tooltip listing every audio detail (from [`format::audio_details`]) as label/value rows.
/// Used on the green/orange signal-path text here and in the status bar.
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
							.w(px(72.))
							.flex_shrink_0()
							.text_color(theme.muted_foreground)
							.child(*label),
					)
					.child(div().max_w(px(360.)).child(value.clone()))
			}))
	})
}

impl Render for NowPlayingPanel {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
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
		let year = s.track(&info.path).and_then(|t| t.year);
		let title = labels.title.unwrap_or_default();
		let (artist, album) = (labels.artist, labels.album);

		let art = self
			.art
			.as_ref()
			.filter(|(p, _)| *p == info.path)
			.and_then(|(_, a)| a.clone());
		let cover_side = match self.shape {
			PanelShape::Column { cover } => cover,
			// The strip's height minus its vertical padding (`py_3`).
			PanelShape::Strip => layout::PORTRAIT_STRIP_HEIGHT - 24.0,
		};
		let cover = div()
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
				Some(image) => d.child(
					img(ImageSource::Image(image))
						.size_full()
						.object_fit(ObjectFit::Contain),
				),
				None => d
					.text_color(theme.muted_foreground)
					.text_2xl()
					.child(IconName::Music),
			});

		let path_ok =
			now.resampling.is_none() && now.output.bit_perfect && s.settings.volume >= 1.0;
		let path_color = if path_ok {
			theme.success
		} else {
			theme.warning
		};
		let mut output = format!(
			"{} · {}",
			format::rate(now.output.sample_rate),
			now.output.sample_format
		);
		if let Some(x) = &s.exclusive {
			output.push_str(&format!(" · exclusive ({})", x.card));
		}

		let details = v_flex()
			.gap_0p5()
			.child(
				div()
					.text_lg()
					.font_weight(FontWeight::SEMIBOLD)
					.child(title),
			)
			.when_some(artist, |d, a| {
				d.child(div().text_color(theme.foreground).child(a))
			})
			.when_some(album, |d, a| {
				let text = match year {
					Some(y) => format!("{a} ({y})"),
					None => a,
				};
				d.child(
					div()
						.text_sm()
						.text_color(theme.muted_foreground)
						.child(text),
				)
			});

		// The green (bit-perfect / lossless) or orange (altered) signal-path line; hovering it
		// shows every audio detail.
		let audio_info = format::audio_details(now, s.exclusive.as_ref(), s.settings.volume);
		let path_row = h_flex()
			.gap_2()
			.text_xs()
			.child(
				div()
					.w(px(64.))
					.flex_shrink_0()
					.text_color(theme.muted_foreground)
					.child("Path"),
			)
			.child(
				div()
					.id("now-playing-signal-path")
					.min_w_0()
					.truncate()
					.text_color(path_color)
					.child(format!(
						"● {}",
						format::output_path(&now.output, now.resampling, s.exclusive.is_some())
					))
					.tooltip(move |window, cx| audio_tooltip(audio_info.clone()).build(window, cx)),
			);
		let stream_rows = v_flex()
			.gap_1()
			.child(label_value(
				"Format",
				format::stream(&info.codec, &info.spec),
				cx,
			))
			.child(label_value("Container", info.container.clone(), cx))
			.child(label_value("Output", output, cx));
		let volume_note = (s.settings.volume < 1.0).then(|| {
			label_value(
				"Note",
				"Volume below 100% scales samples (not bit-perfect)",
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
						.child(stream_rows)
						.child(path_row)
						.children(volume_note),
				)
				.into_any_element(),
			PanelShape::Strip => h_flex()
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
