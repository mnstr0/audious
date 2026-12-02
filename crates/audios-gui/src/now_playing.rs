//! Right dock: album art, track details and the technical signal path.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
	App, Context, Entity, FontWeight, Image, ImageFormat, ImageSource, IntoElement, ObjectFit,
	ParentElement, Render, SharedString, Styled, StyledImage, Window, div, img,
	prelude::FluentBuilder, px,
};

use crate::format;
use crate::state::AppState;

pub struct NowPlayingPanel {
	state: Entity<AppState>,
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
			art: None,
			loading: None,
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

impl Render for NowPlayingPanel {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let Some(now) = s.now.clone() else {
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
		let exclusive = s.exclusive.clone();
		let info = &now.info;
		let track = s.track(&info.path).cloned();
		let title = info
			.title
			.clone()
			.or_else(|| track.as_ref().map(|t| t.display_title()))
			.unwrap_or_default();
		let artist = info
			.artist
			.clone()
			.or_else(|| track.as_ref().map(|t| t.display_artist().to_string()));
		let album = info
			.album
			.clone()
			.or_else(|| track.as_ref().map(|t| t.display_album().to_string()));
		let year = track.as_ref().and_then(|t| t.year);

		let art = self
			.art
			.as_ref()
			.filter(|(p, _)| *p == info.path)
			.and_then(|(_, a)| a.clone());
		let cover = div()
			.w_full()
			.h(px(260.))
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

		let path_ok = now.resampling.is_none() && now.output.bit_perfect;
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
		if let Some(x) = &exclusive {
			output.push_str(&format!(" · exclusive ({})", x.card));
		}

		v_flex()
			.size_full()
			.px_3()
			.gap_3()
			.child(cover)
			.child(
				v_flex()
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
					}),
			)
			.child(
				v_flex()
					.gap_1()
					.pt_2()
					.border_t_1()
					.border_color(theme.border)
					.child(label_value(
						"Format",
						format::stream(&info.codec, &info.spec),
						cx,
					))
					.child(label_value("Container", info.container.clone(), cx))
					.child(label_value("Output", output, cx))
					.child(
						h_flex()
							.gap_2()
							.text_xs()
							.child(
								div()
									.w(px(64.))
									.flex_shrink_0()
									.text_color(theme.muted_foreground)
									.child("Path"),
							)
							.child(div().text_color(path_color).child(format!(
								"● {}",
								format::output_path(&now.output, now.resampling)
							))),
					)
					.when(s.settings.volume < 1.0, |d| {
						d.child(label_value(
							"Note",
							"Volume below 100% scales samples (not bit-perfect)",
							cx,
						))
					}),
			)
			.into_any_element()
	}
}
