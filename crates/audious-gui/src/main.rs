//! `audious-gui`: the desktop player (GPUI, Wayland-native).
//!
//! `audious-gui [FILES...]` opens the player; files given on the command line start playing.

mod about_dialog;
mod actions;
mod bridge;
mod cover;
mod effects_dialog;
mod equalizer_dialog;
mod format;
mod keybinds_dialog;
mod layout;
mod library_panel;
mod menu_bar;
mod mpris;
mod now_playing;
mod palette;
mod playlist_view;
mod script_fonts;
mod settings_dialog;
mod sound_server;
mod state;
mod system_font;
// Theme file metadata (`source`) is kept for a future theme picker.
#[allow(dead_code)]
mod theme;
mod ui;
mod visualizer;
mod workspace;

use std::path::PathBuf;

use crate::ui::{ActiveTheme, TitleBar, WindowFrame};
use audious_library::{PlaylistStore, Settings, paths};
use gpui::{
	App, AppContext, Application, Bounds, Entity, GpuSpecs, Window, WindowBackgroundAppearance,
	WindowBounds, WindowDecorations, WindowOptions, px, size,
};

use crate::state::AppState;
use crate::workspace::Workspace;

fn main() {
	env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

	// Carry over settings and playlists saved under the app's old name, "audios".
	paths::migrate_legacy_dirs();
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
	Application::new()
		.with_assets(ui::assets::Assets)
		.run(move |cx: &mut App| {
			ui::init(cx);
			actions::bind_keys(cx);

			let zed = theme::zed_settings(true);
			let themes = theme::installed_themes();
			let chosen = theme::resolve(&themes, settings.theme.as_deref(), &zed).clone();
			theme::apply(&chosen, &zed, cx);
			// Find fonts for scripts the UI font lacks (in the background; see script_fonts.rs).
			let ui_family = cx.theme().font_family.clone();
			script_fonts::start_detection(ui_family, cx);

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
					// Fails only if the app is already shutting down, which is what we want anyway.
					let _ = cx.update(|cx| cx.quit());
				}
			})
			.detach();
			cx.on_window_closed(|cx| {
				if cx.windows().is_empty() {
					cx.quit();
				}
			})
			.detach();

			let options = WindowOptions {
				app_id: Some("audious".into()),
				window_decorations: Some(WindowDecorations::Client),
				// See-through outside the window frame, so its shadow shows.
				window_background: WindowBackgroundAppearance::Transparent,
				window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
					None,
					window_size,
					cx,
				))),
				window_min_size: Some(size(px(480.), px(420.))),
				..TitleBar::window_options()
			};
			let opened = cx.open_window(options, |window, cx| {
				report_gpu(window, &state, cx);
				let workspace = cx.new(|cx| Workspace::new(state.clone(), window, cx));
				// The frame draws the window's border, shadow and resize edges around it.
				cx.new(|_| WindowFrame::new(workspace))
			});
			if let Err(e) = opened {
				eprintln!("failed to open window: {e}");
				cx.quit();
			}
		});
}

/// Logs which GPU the window renders on, and warns in the UI if it is a software
/// (CPU-emulated) renderer such as llvmpipe, which makes the UI slow.
fn report_gpu(window: &Window, state: &Entity<AppState>, cx: &mut App) {
	let Some(specs) = window.gpu_specs() else {
		log::debug!("GPU renderer: not reported on this platform");
		return;
	};
	log::info!(
		"GPU renderer: {} ({} {})",
		specs.device_name,
		specs.driver_name,
		specs.driver_info
	);
	if let Some(message) = gpu_message(&specs) {
		state.update(cx, |s, _| s.push_error(message));
	}
}

/// The warning to show when `specs` is a software renderer; `None` for a real GPU.
fn gpu_message(specs: &GpuSpecs) -> Option<String> {
	if !specs.is_software_emulated {
		return None;
	}
	Some(format!(
		"Rendering on the CPU ({}): no working GPU driver was found, so the UI may be slow. \
		 Check your Vulkan driver (vulkan-radeon, vulkan-intel or nvidia-utils).",
		specs.device_name
	))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn specs(software: bool) -> GpuSpecs {
		GpuSpecs {
			is_software_emulated: software,
			device_name: "llvmpipe".into(),
			..Default::default()
		}
	}

	#[test]
	fn real_gpu_has_no_warning() {
		assert_eq!(gpu_message(&specs(false)), None);
	}

	#[test]
	fn software_renderer_warns_with_device_name() {
		let message = gpu_message(&specs(true)).expect("software renderer should warn");
		assert!(message.contains("llvmpipe"));
	}
}
