//! The main window: Audacious's layout in Zed's style.
//!
//! ```text
//!  title bar   ⏮ ⏯ ⏹ ⏭  now playing                         🔊 ━━━━   _ □ ✕
//!  library dock | playlist tabs + track table | now-playing dock
//!  seek bar    0:47 ━━━━━━━━━●──────────────────────── 2:52
//!  status bar  format · output path · playlist info · dock toggles
//! ```

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{ActiveTheme, Sizable, TitleBar, WindowExt, h_flex, v_flex};
use gpui_kit::{
	App, AppContext, Context, CursorStyle, DismissEvent, DragMoveEvent, EmptyView, Entity,
	ExternalPaths, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
	ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled,
	Window, div, prelude::FluentBuilder, px,
};

use crate::actions::*;
use crate::bridge;
use crate::format;
use crate::library_panel::LibraryPanel;
use crate::now_playing::NowPlayingPanel;
use crate::palette::{Mode, Palette, PaletteEvent};
use crate::playlist_view::PlaylistView;
use crate::state::{AppState, Transport};
use audios_library::settings::Repeat;

/// Seek slider resolution (the slider works on 0..SEEK_STEPS of the track).
const SEEK_STEPS: f32 = 1000.0;
const SEEK_JUMP: Duration = Duration::from_secs(5);
const VOLUME_STEP: f32 = 0.05;
/// Dock width limits while resizing (pixels).
const DOCK_MIN: f32 = 180.0;
const DOCK_MAX: f32 = 600.0;

/// Which dock a resize handle belongs to; carried by GPUI while the handle is dragged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DockSide {
	Left,
	Right,
}

/// A thin draggable strip on a dock's inner edge.
fn resize_handle(side: DockSide, cx: &App) -> impl IntoElement {
	let id = match side {
		DockSide::Left => "resize-left",
		DockSide::Right => "resize-right",
	};
	div()
		.id(id)
		.w(px(4.))
		.h_full()
		.flex_shrink_0()
		.cursor(CursorStyle::ResizeLeftRight)
		.hover(|d| d.bg(cx.theme().border))
		// Dragging shows nothing extra; the dock itself follows the mouse.
		.on_drag(side, |_, _, _, cx| cx.new(|_| EmptyView))
}

pub struct Workspace {
	state: Entity<AppState>,
	focus: FocusHandle,
	playlist: Entity<PlaylistView>,
	library: Entity<LibraryPanel>,
	now_playing: Entity<NowPlayingPanel>,
	palette: Option<Entity<Palette>>,
	seek: Entity<SliderState>,
	/// While the seek slider is dragged: the previewed position.
	seek_preview: Option<Duration>,
	volume: Entity<SliderState>,
	/// Volume to restore when unmuting.
	unmute_to: Option<f32>,
	/// How many of the state's errors have been shown as notifications.
	errors_shown: u64,
}

impl Workspace {
	pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let playlist = cx.new(|cx| PlaylistView::new(state.clone(), cx));
		let library = cx.new(|cx| LibraryPanel::new(state.clone(), window, cx));
		let now_playing = cx.new(|cx| NowPlayingPanel::new(state.clone(), cx));

		let seek = cx.new(|_| SliderState::new().min(0.0).max(SEEK_STEPS).step(1.0));
		cx.subscribe(&seek, |this, _, event: &SliderEvent, cx| {
			let duration = this.state.read(cx).duration.unwrap_or_default();
			match event {
				SliderEvent::Change(v) => {
					this.seek_preview = Some(duration.mul_f32(v.start() / SEEK_STEPS));
				}
				SliderEvent::Release(v) => {
					this.seek_preview = None;
					let to = duration.mul_f32(v.start() / SEEK_STEPS);
					this.state.update(cx, |s, cx| {
						s.seek(to);
						cx.notify();
					});
				}
			}
			cx.notify();
		})
		.detach();

		let initial_volume = state.read(cx).settings.volume;
		let volume = cx.new(|_| {
			SliderState::new()
				.min(0.0)
				.max(100.0)
				.step(1.0)
				.default_value(initial_volume * 100.0)
		});
		cx.subscribe(&volume, |this, _, event: &SliderEvent, cx| {
			let (SliderEvent::Change(v) | SliderEvent::Release(v)) = event;
			this.unmute_to = None;
			this.state.update(cx, |s, cx| {
				s.set_volume(v.start() / 100.0);
				cx.notify();
			});
		})
		.detach();

		// Keep the sliders in step with playback (unless the user is dragging).
		// Remember the window size (the restore size when maximized) for the next launch.
		cx.observe_window_bounds(window, |this, window, cx| {
			let size = window.window_bounds().get_bounds().size;
			this.state.update(cx, |s, _| {
				s.settings.window = Some(audios_library::settings::WindowSize {
					width: size.width.as_f32(),
					height: size.height.as_f32(),
				});
			});
		})
		.detach();

		cx.observe_in(&state, window, |this, state, window, cx| {
			let s = state.read(cx);
			let (position, duration, volume) = (s.position, s.duration, s.settings.volume * 100.0);
			if this.seek_preview.is_none() {
				let fraction = match duration {
					Some(d) if !d.is_zero() => (position.as_secs_f32() / d.as_secs_f32()).min(1.0),
					_ => 0.0,
				};
				let value = fraction * SEEK_STEPS;
				this.seek
					.update(cx, |slider, cx| slider.set_value(value, window, cx));
			}
			if (this.volume.read(cx).value().start() - volume).abs() > 0.5 {
				this.volume
					.update(cx, |slider, cx| slider.set_value(volume, window, cx));
			}
			// Show new errors (e.g. "device busy", unreadable files) as notifications.
			let (count, last) = {
				let s = state.read(cx);
				(s.error_count, s.errors.last().cloned())
			};
			if count > this.errors_shown {
				this.errors_shown = count;
				if let Some(message) = last {
					window.push_notification(Notification::error(message), cx);
				}
			}
			cx.notify();
		})
		.detach();

		let focus = cx.focus_handle();
		window.focus(&playlist.focus_handle(cx), cx);
		Self {
			state,
			focus,
			playlist,
			library,
			now_playing,
			palette: None,
			seek,
			seek_preview: None,
			volume,
			unmute_to: None,
			errors_shown: 0,
		}
	}

	fn update_state(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppState)) {
		self.state.update(cx, |s, cx| {
			f(s);
			cx.notify();
		});
	}

	// ----- Palette -----

	fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
		let palette = cx.new(|cx| Palette::new(self.state.clone(), mode, window, cx));
		cx.subscribe_in(&palette, window, |this, _, _: &DismissEvent, window, cx| {
			this.close_palette(window, cx);
		})
		.detach();
		cx.subscribe_in(
			&palette,
			window,
			|this, _, event: &PaletteEvent, window, cx| {
				let PaletteEvent::Run(action) = event;
				let action = action.boxed_clone();
				this.close_palette(window, cx);
				window.dispatch_action(action, cx);
			},
		)
		.detach();
		self.palette = Some(palette);
		cx.notify();
	}

	fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if let Some(palette) = self.palette.take() {
			palette.update(cx, |p, cx| p.cancel(cx));
		}
		window.focus(&self.playlist.focus_handle(cx), cx);
		cx.notify();
	}

	// ----- Rendering -----

	fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let play_icon = if s.transport == Transport::Playing {
			IconName::Pause
		} else {
			IconName::Play
		};
		let now_text: SharedString = match &s.now {
			Some(n) => {
				let track = s.track(&n.info.path);
				let title = n
					.info
					.title
					.clone()
					.or_else(|| track.map(|t| t.display_title()))
					.unwrap_or_default();
				match n
					.info
					.artist
					.clone()
					.or_else(|| track.map(|t| t.display_artist().to_string()))
				{
					Some(a) => format!("{title} — {a}").into(),
					None => title.into(),
				}
			}
			None => "audios".into(),
		};
		let volume = s.settings.volume;
		let volume_icon = if volume == 0.0 {
			IconName::VolumeX
		} else if volume < 0.5 {
			IconName::Volume1
		} else {
			IconName::Volume2
		};
		let transport_button = |id: &'static str, icon: IconName, tooltip: &'static str| {
			Button::new(id).icon(icon).ghost().small().tooltip(tooltip)
		};

		TitleBar::new().child(
			h_flex()
				.flex_1()
				.min_w_0()
				.gap_1()
				.pr_3()
				.child(
					transport_button("prev", IconName::SkipBack, "Previous (Ctrl+←)").on_click(
						cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.previous())),
					),
				)
				.child(
					transport_button("play", play_icon, "Play / Pause (Space)").on_click(
						cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.toggle_pause())),
					),
				)
				.child(
					transport_button("stop", IconName::Square, "Stop (Ctrl+.)").on_click(
						cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.stop())),
					),
				)
				.child(
					transport_button("next", IconName::SkipForward, "Next (Ctrl+→)").on_click(
						cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.next())),
					),
				)
				.child({
					let on = s.settings.shuffle;
					Button::new("shuffle")
						.icon(IconName::Shuffle)
						.ghost()
						.small()
						.toggled(on)
						.tooltip(if on {
							"Shuffle: on (S)"
						} else {
							"Shuffle: off (S)"
						})
						.on_click(cx.listener(|this, _, _, cx| {
							this.update_state(cx, |s| s.set_shuffle(!s.settings.shuffle))
						}))
				})
				.child({
					let repeat = s.settings.repeat;
					Button::new("repeat")
						.icon(if repeat == Repeat::One {
							IconName::Repeat1
						} else {
							IconName::Repeat
						})
						.ghost()
						.small()
						.toggled(repeat != Repeat::Off)
						.tooltip(match repeat {
							Repeat::Off => "Repeat: off (R)",
							Repeat::All => "Repeat: playlist (R)",
							Repeat::One => "Repeat: track (R)",
						})
						.on_click(cx.listener(|this, _, _, cx| this.cycle_repeat(cx)))
				})
				.child(
					div()
						.id("now-title")
						.ml_2()
						.flex_1()
						.min_w_0()
						.truncate()
						.text_sm()
						.cursor_pointer()
						.when(s.now.is_some(), |d| d.font_weight(FontWeight::MEDIUM))
						.when(s.now.is_none(), |d| d.text_color(theme.muted_foreground))
						.child(now_text)
						.on_click(cx.listener(|this, _, _, cx| {
							this.playlist.update(cx, |p, cx| p.scroll_to_playing(cx));
						})),
				)
				.child(
					Button::new("mute")
						.icon(volume_icon)
						.ghost()
						.small()
						.tooltip("Mute (M)")
						.on_click(cx.listener(|this, _, window, cx| {
							this.toggle_mute(&ToggleMute, window, cx)
						})),
				)
				.child(
					div()
						.w(px(110.))
						.child(Slider::new(&self.volume).horizontal()),
				),
		)
	}

	fn render_seek_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let position = self.seek_preview.unwrap_or(s.position);
		let duration = s.duration;
		let enabled = s.now.is_some() && duration.is_some_and(|d| !d.is_zero());
		h_flex()
			.h(px(34.))
			.px_3()
			.gap_3()
			.flex_shrink_0()
			.bg(theme.title_bar)
			.border_t_1()
			.border_color(theme.border)
			.text_xs()
			.font_family(theme.mono_font_family.clone())
			.text_color(theme.muted_foreground)
			.child(div().w(px(48.)).text_right().child(if s.now.is_some() {
				format::time(position)
			} else {
				"0:00".into()
			}))
			.child(
				div()
					.flex_1()
					.child(Slider::new(&self.seek).horizontal().disabled(!enabled)),
			)
			.child(
				div()
					.w(px(48.))
					.child(duration.map(format::time).unwrap_or_else(|| "--:--".into())),
			)
	}

	fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let format_text = s
			.now
			.as_ref()
			.map(|n| format::stream(&n.info.codec, &n.info.spec))
			.unwrap_or_default();
		let output = s.now.as_ref().map(|n| {
			let mut t = format!("● {}", format::output_path(&n.output, n.resampling));
			if let Some(x) = &s.exclusive {
				t.push_str(&format!(" · exclusive: {}", x.card));
			}
			let ok = n.resampling.is_none() && n.output.bit_perfect && s.settings.volume >= 1.0;
			(t, if ok { theme.success } else { theme.warning })
		});
		let playlist_info = s.session.playlists.get(s.session.active).map(|p| {
			let total: Duration = p
				.tracks
				.iter()
				.filter_map(|t| s.track(t))
				.map(|t| t.duration())
				.sum();
			format!("{} tracks · {}", p.tracks.len(), format::time(total))
		});
		let left_visible = s.settings.left_dock.visible;
		let right_visible = s.settings.right_dock.visible;

		h_flex()
			.h(px(26.))
			.px_2()
			.gap_3()
			.flex_shrink_0()
			.text_xs()
			.bg(theme.status_bar)
			.border_t_1()
			.border_color(theme.status_bar_border)
			.text_color(theme.muted_foreground)
			.child(
				Button::new("toggle-library")
					.icon(if left_visible {
						IconName::PanelLeftClose
					} else {
						IconName::PanelLeftOpen
					})
					.ghost()
					.xsmall()
					.tooltip("Toggle library (Ctrl+B)")
					.on_click(cx.listener(|this, _, window, cx| {
						this.toggle_library(&ToggleLibrary, window, cx)
					})),
			)
			.child(format_text)
			.when_some(output, |d, (text, color)| {
				d.child(div().text_color(color).child(text))
			})
			.when(s.underruns > 0, |d| {
				d.child(
					div()
						.text_color(theme.warning)
						.child(format!("underruns: {}", s.underruns)),
				)
			})
			.child(div().flex_1())
			.when_some(s.errors.last().cloned(), |d, e| {
				d.child(
					div()
						.id("last-error")
						.text_color(theme.danger)
						.max_w(px(420.))
						.truncate()
						.cursor_pointer()
						.child(e)
						.on_click(cx.listener(|this, _, _, cx| {
							this.update_state(cx, |s| s.errors.clear())
						})),
				)
			})
			.when_some(playlist_info, |d, t| d.child(t))
			.child(
				Button::new("toggle-exclusive")
					.label(match &s.exclusive {
						Some(_) => format!(
							"Exclusive: {}",
							s.settings.exclusive_card.clone().unwrap_or_default()
						),
						None => "Shared output".to_string(),
					})
					.ghost()
					.xsmall()
					.tooltip("Toggle exclusive (bit-perfect) output")
					.on_click(cx.listener(|this, _, window, cx| {
						this.toggle_exclusive(&ToggleExclusive, window, cx)
					})),
			)
			.child(
				Button::new("toggle-now-playing")
					.icon(if right_visible {
						IconName::PanelRightClose
					} else {
						IconName::PanelRightOpen
					})
					.ghost()
					.xsmall()
					.tooltip("Toggle now playing (Ctrl+Alt+B)")
					.on_click(cx.listener(|this, _, window, cx| {
						this.toggle_now_playing(&ToggleNowPlaying, window, cx)
					})),
			)
	}

	// ----- Actions -----

	/// A dock's resize handle is being dragged: follow the mouse.
	fn resize_dock(
		&mut self,
		event: &DragMoveEvent<DockSide>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let x = event.event.position.x.as_f32();
		let window_width = window.bounds().size.width.as_f32();
		let side = *event.drag(cx);
		self.update_state(cx, |s| match side {
			DockSide::Left => s.settings.left_dock.width = x.clamp(DOCK_MIN, DOCK_MAX),
			DockSide::Right => {
				s.settings.right_dock.width = (window_width - x).clamp(DOCK_MIN, DOCK_MAX)
			}
		});
	}

	fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
		self.update_state(cx, |s| {
			let next = match s.settings.repeat {
				Repeat::Off => Repeat::All,
				Repeat::All => Repeat::One,
				Repeat::One => Repeat::Off,
			};
			s.set_repeat(next);
		});
	}

	/// Ask for files/folders with the desktop's file picker and add them to the playlist.
	fn open_files(&mut self, _: &OpenFiles, window: &mut Window, cx: &mut Context<Self>) {
		let picked = cx.prompt_for_paths(PathPromptOptions {
			files: true,
			directories: true,
			multiple: true,
			prompt: Some("Add to playlist".into()),
		});
		// The picker runs asynchronously; this task waits for the answer without blocking the UI.
		cx.spawn_in(window, async move |this, cx| {
			let Ok(Ok(Some(paths))) = picked.await else {
				return;
			};
			let _ = this.update_in(cx, |this, window, cx| this.add_paths(&paths, window, cx));
		})
		.detach();
	}

	/// Add files or folders (from the picker or a drop) to the current playlist.
	fn add_paths(
		&mut self,
		paths: &[std::path::PathBuf],
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let added = self.state.update(cx, |s, cx| {
			let n = s.add_files(paths);
			cx.notify();
			n
		});
		let note = match added {
			0 => Notification::warning("No playable audio files found"),
			1 => Notification::info("Added 1 track"),
			n => Notification::info(format!("Added {n} tracks")),
		};
		window.push_notification(note, cx);
	}

	/// Switch between shared (PipeWire) and exclusive output. The first time, ask which card.
	fn toggle_exclusive(
		&mut self,
		_: &ToggleExclusive,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if self.state.read(cx).settings.exclusive_card.is_none() {
			self.open_palette(Mode::ExclusiveCard, window, cx);
			return;
		}
		self.update_state(cx, |s| s.settings.exclusive = !s.settings.exclusive);
		self.restart_engine(window, cx);
	}

	/// Replace the audio engine after an output setting changed, resuming where playback was.
	fn restart_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let resume = self.state.read(cx).resume_target();
		bridge::start_player(&self.state, cx);
		if let Some((playlist, row, position, paused)) = resume {
			self.update_state(cx, |s| s.resume_at(playlist, row, position, paused));
		}
		let s = self.state.read(cx);
		let note = match (&s.exclusive, s.settings.exclusive) {
			(Some(x), _) => {
				let mut text = format!("Exclusive output: {}", x.card);
				if let Some(how) = &x.released {
					text.push_str(&format!(" ({how})"));
				}
				Some(Notification::success(text))
			}
			// Exclusive was requested but failed; the error notification explains why.
			(None, true) => None,
			(None, false) => Some(Notification::info("Shared output (through PipeWire)")),
		};
		if let Some(note) = note {
			window.push_notification(note, cx);
		}
	}

	fn toggle_mute(&mut self, _: &ToggleMute, _: &mut Window, cx: &mut Context<Self>) {
		let current = self.state.read(cx).settings.volume;
		let target = match self.unmute_to.take() {
			Some(v) => v,
			None if current > 0.0 => {
				self.unmute_to = Some(current);
				0.0
			}
			None => 1.0,
		};
		self.update_state(cx, |s| s.set_volume(target));
	}

	fn toggle_library(&mut self, _: &ToggleLibrary, _: &mut Window, cx: &mut Context<Self>) {
		self.update_state(cx, |s| {
			s.settings.left_dock.visible = !s.settings.left_dock.visible
		});
	}

	fn toggle_now_playing(&mut self, _: &ToggleNowPlaying, _: &mut Window, cx: &mut Context<Self>) {
		self.update_state(cx, |s| {
			s.settings.right_dock.visible = !s.settings.right_dock.visible
		});
	}

	fn seek_by(&mut self, forward: bool, cx: &mut Context<Self>) {
		self.update_state(cx, |s| {
			if s.now.is_none() {
				return;
			}
			let to = if forward {
				(s.position + SEEK_JUMP).min(s.duration.unwrap_or(Duration::MAX))
			} else {
				s.position.saturating_sub(SEEK_JUMP)
			};
			s.seek(to);
		});
	}

	fn switch_playlist(&mut self, delta: isize, cx: &mut Context<Self>) {
		self.update_state(cx, |s| {
			let n = s.session.playlists.len() as isize;
			if n > 0 {
				s.session.active = ((s.session.active as isize + delta).rem_euclid(n)) as usize;
			}
		});
	}
}

impl Focusable for Workspace {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl Render for Workspace {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let s = self.state.read(cx);
		let left = s.settings.left_dock;
		let right = s.settings.right_dock;

		let dock = |title: &'static str| {
			v_flex()
				.h_full()
				.flex_shrink_0()
				.overflow_hidden()
				.bg(theme.sidebar)
				.child(
					div()
						.px_3()
						.pt_2()
						.pb_1p5()
						.text_xs()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(theme.muted_foreground)
						.child(title),
				)
		};

		v_flex()
			.id("workspace")
			.key_context(CONTEXT)
			.on_drag_move(cx.listener(Self::resize_dock))
			.track_focus(&self.focus)
			.relative()
			.size_full()
			.bg(theme.background)
			.text_color(theme.foreground)
			.font_family(theme.font_family.clone())
			.text_size(theme.font_size)
			// Playback
			.on_action(
				cx.listener(|this, _: &PlayPause, _, cx| {
					this.update_state(cx, |s| s.toggle_pause())
				}),
			)
			.on_action(cx.listener(|this, _: &Stop, _, cx| this.update_state(cx, |s| s.stop())))
			.on_action(
				cx.listener(|this, _: &NextTrack, _, cx| this.update_state(cx, |s| s.next())),
			)
			.on_action(
				cx.listener(|this, _: &PreviousTrack, _, cx| {
					this.update_state(cx, |s| s.previous())
				}),
			)
			.on_action(cx.listener(|this, _: &SeekForward, _, cx| this.seek_by(true, cx)))
			.on_action(cx.listener(|this, _: &SeekBackward, _, cx| this.seek_by(false, cx)))
			.on_action(cx.listener(|this, _: &VolumeUp, _, cx| {
				this.update_state(cx, |s| s.set_volume(s.settings.volume + VOLUME_STEP))
			}))
			.on_action(cx.listener(|this, _: &VolumeDown, _, cx| {
				this.update_state(cx, |s| s.set_volume(s.settings.volume - VOLUME_STEP))
			}))
			.on_action(cx.listener(Self::toggle_mute))
			// Playlists
			.on_action(cx.listener(|this, _: &NewPlaylist, _, cx| {
				this.update_state(cx, |s| {
					let n = s.session.playlists.len() + 1;
					s.new_playlist(format!("Playlist {n}"), Vec::new());
				})
			}))
			.on_action(cx.listener(|this, _: &ClosePlaylist, _, cx| {
				this.update_state(cx, |s| {
					let active = s.session.active;
					s.close_playlist(active);
				})
			}))
			.on_action(cx.listener(|this, _: &RenamePlaylist, window, cx| {
				let s = this.state.read(cx);
				if !s.session.playlists.is_empty() {
					let playlist = s.session.active;
					this.open_palette(Mode::Rename { playlist }, window, cx);
				}
			}))
			.on_action(cx.listener(|this, _: &NextPlaylist, _, cx| this.switch_playlist(1, cx)))
			.on_action(
				cx.listener(|this, _: &PreviousPlaylist, _, cx| this.switch_playlist(-1, cx)),
			)
			.on_action(cx.listener(|this, _: &ScrollToPlaying, _, cx| {
				this.playlist.update(cx, |p, cx| p.scroll_to_playing(cx));
			}))
			// Panels, palette, app
			.on_action(cx.listener(Self::toggle_library))
			.on_action(cx.listener(Self::toggle_now_playing))
			.on_action(cx.listener(|this, _: &CommandPalette, window, cx| {
				this.open_palette(Mode::Commands, window, cx)
			}))
			.on_action(cx.listener(|this, _: &FindTrack, window, cx| {
				this.open_palette(Mode::Tracks, window, cx)
			}))
			.on_action(
				cx.listener(|this, _: &RescanLibrary, _, cx| {
					bridge::start_library(&this.state, cx)
				}),
			)
			.on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
			.on_action(cx.listener(Self::open_files))
			.on_action(cx.listener(|this, _: &ToggleShuffle, _, cx| {
				this.update_state(cx, |s| s.set_shuffle(!s.settings.shuffle))
			}))
			.on_action(cx.listener(|this, _: &CycleRepeat, _, cx| this.cycle_repeat(cx)))
			.on_action(cx.listener(|this, _: &SelectTheme, window, cx| {
				this.open_palette(Mode::Theme, window, cx)
			}))
			.on_action(cx.listener(Self::toggle_exclusive))
			.on_action(cx.listener(|this, _: &ChooseExclusiveCard, window, cx| {
				this.open_palette(Mode::ExclusiveCard, window, cx)
			}))
			.on_action(cx.listener(|this, _: &ApplyOutputSettings, window, cx| {
				this.restart_engine(window, cx)
			}))
			.child(self.render_title_bar(cx))
			.child(
				h_flex()
					.flex_1()
					.min_h_0()
					.overflow_hidden()
					.when(left.visible, |d| {
						d.child(
							dock("LIBRARY")
								.w(px(left.width))
								.border_r_1()
								.border_color(theme.sidebar_border)
								.child(self.library.clone()),
						)
						.child(resize_handle(DockSide::Left, cx))
					})
					.child(
						div()
							.id("playlist-drop")
							.flex_1()
							.min_w_0()
							.h_full()
							// Files dragged in from Dolphin (or any file manager).
							.drag_over::<ExternalPaths>(|style, _, _, cx| {
								style.bg(cx.theme().drop_target)
							})
							.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
								this.add_paths(paths.paths(), window, cx)
							}))
							.child(self.playlist.clone()),
					)
					.when(right.visible, |d| {
						d.child(resize_handle(DockSide::Right, cx)).child(
							dock("NOW PLAYING")
								.w(px(right.width))
								.border_l_1()
								.border_color(theme.sidebar_border)
								.child(self.now_playing.clone()),
						)
					}),
			)
			.child(self.render_seek_bar(cx))
			.child(self.render_status_bar(cx))
			.when_some(self.palette.clone(), |d, palette| {
				d.child(
					div()
						.absolute()
						.top_0()
						.left_0()
						.size_full()
						.flex()
						.justify_center()
						.items_start()
						.pt(px(72.))
						.child(
							div()
								.occlude()
								.on_mouse_down_out(
									cx.listener(|this, _, window, cx| {
										this.close_palette(window, cx)
									}),
								)
								.child(palette),
						),
				)
			})
	}
}
