//! `audios-gui`: the desktop player (GPUI, Wayland-native).
//!
//! `audios-gui [FILES...]` opens the player; files given on the command line start playing.

mod actions;
mod bridge;
mod format;
mod library_panel;
mod mpris;
mod now_playing;
mod palette;
mod playlist_view;
mod state;
// Theme file metadata (`source`) is kept for a future theme picker.
#[allow(dead_code)]
mod theme;
mod workspace;

use std::path::PathBuf;

use audios_library::{PlaylistStore, Settings, paths};
use gpui_kit::component::TitleBar;
use gpui_kit::{App, AppContext, Bounds, WindowBounds, WindowDecorations, WindowOptions, px, size};

use crate::state::AppState;
use crate::workspace::Workspace;

fn main() {
	env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

	let settings = Settings::load(&paths::settings_file());
	let session = PlaylistStore::default_location()
		.load()
		.unwrap_or_else(|e| {
			log::warn!("playlists: {e}");
			Default::default()
		});
	let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

	// Icons (window controls, transport buttons) are SVG assets; without an asset source they
	// render as nothing.
	gpui_kit::application()
		.with_assets(gpui_kit::assets::AllAssets)
		.run(move |cx: &mut App| {
			gpui_kit::init(cx);
			actions::bind_keys(cx);

			let zed = theme::zed_settings(true);
			let themes = theme::installed_themes();
			let chosen = theme::resolve(&themes, settings.theme.as_deref(), &zed).clone();
			theme::apply(&chosen, &zed, cx);

			let window_size = settings.window.map_or(size(px(1280.), px(800.)), |w| {
				size(px(w.width), px(w.height))
			});
			let state = cx.new(|_| AppState::new(settings, session, chosen.name.clone()));
			bridge::start_player(&state, cx);
			bridge::start_library(&state, cx);
			mpris::start(&state, cx);
			// Files on the command line play now; otherwise pick up where the last session
			// stopped (paused, so nothing starts playing unexpectedly).
			state.update(cx, |s, cx| {
				if files.is_empty() {
					s.restore_last_session();
				} else {
					s.play_files(files);
				}
				cx.notify();
			});

			// Autosave playlists and settings every 20 s when they changed.
			let autosave_state = state.downgrade();
			cx.spawn(async move |cx| {
				loop {
					cx.background_executor()
						.timer(std::time::Duration::from_secs(20))
						.await;
					if autosave_state.update(cx, |s, _| s.autosave()).is_err() {
						break;
					}
				}
			})
			.detach();

			// Release the audio device (and restore PipeWire after exclusive mode) on quit.
			let quit_state = state.clone();
			cx.on_app_quit(move |cx| {
				quit_state.update(cx, |s, _| {
					// Save first: dropping the engine clears the now-playing state.
					s.save();
					s.set_player(None);
				});
				async {}
			})
			.detach();
			// Quit cleanly on SIGINT/SIGTERM (Ctrl+C, logout), so the device is released and
			// playlists are saved.
			let (quit_tx, mut quit_rx) = futures::channel::mpsc::unbounded::<()>();
			if let Err(e) = ctrlc::set_handler(move || {
				let _ = quit_tx.unbounded_send(());
			}) {
				log::warn!("signal handler: {e}");
			}
			cx.spawn(async move |cx| {
				use futures::StreamExt;
				if quit_rx.next().await.is_some() {
					cx.update(|cx| cx.quit());
				}
			})
			.detach();
			cx.on_window_closed(|cx, _| {
				if cx.windows().is_empty() {
					cx.quit();
				}
			})
			.detach();

			let options = WindowOptions {
				app_id: Some("audios".into()),
				window_decorations: Some(WindowDecorations::Client),
				window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
					None,
					window_size,
					cx,
				))),
				window_min_size: Some(size(px(720.), px(420.))),
				..TitleBar::window_options()
			};
			let opened = gpui_kit::open_window(options, cx, |window, cx| {
				cx.new(|cx| Workspace::new(state.clone(), window, cx))
			});
			if let Err(e) = opened {
				eprintln!("failed to open window: {e}");
				cx.quit();
			}
		});
}
