//! `audious-gui`: the desktop player (GPUI, Wayland-native).
//!
//! `audious-gui [FILES...]` opens the player; files given on the command line start playing.

// Without this, Windows opens a console window next to the player. Debug builds keep it, to show
// the log. Other systems ignore it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about_dialog;
mod actions;
mod blur_scope;
mod bridge;
mod canyon;
mod canyon_scenes;
mod classic_canyon;
mod clock;
mod color_picker;
mod cover;
mod cover_picker;
mod earth;
mod earth_corona;
mod earth_eclipse;
mod earth_globe;
mod earth_grain;
mod earth_ice;
mod earth_land;
mod earth_light;
mod earth_lights;
mod earth_maps;
mod earth_moon;
mod earth_moon_path;
mod earth_planets;
mod earth_sheet;
mod earth_shots;
mod earth_sky;
mod earth_snow;
mod earth_stars;
mod effects_dialog;
mod equalizer_dialog;
mod format;
mod full_visualizer;
mod keybinds_dialog;
mod lava_lamp;
mod layout;
mod library_panel;
mod lines;
mod lyrics_view;
mod menu_bar;
mod mini_player;
// Media keys and Windows' own media controls. Linux has `mpris` for this.
#[cfg(target_os = "windows")]
mod media_controls;
// MPRIS (media keys, Plasma's media controls) talks D-Bus, which only Linux has.
#[cfg(target_os = "linux")]
mod mpris;
mod native_menus;
// Desktop notifications on track change: D-Bus on Linux, the notification centre on macOS,
// toasts on Windows.
mod notifications;
mod now_playing;
mod opened_files;
mod palette;
mod playlist_view;
mod playlists_panel;
mod pointer;
mod quiet_command;
mod script_fonts;
mod settings_dialog;
mod silk;
mod sound_server;
mod spectrum;
mod state;
mod state_update;
mod system_font;
mod theme;
mod track_popup;
mod ui;
mod visualizer;
mod workspace;

use std::path::PathBuf;

use crate::state_update::update_state;
use crate::ui::{ActiveTheme, TitleBar, WindowFrame};
use audious_library::history::History;
use audious_library::{PlaylistStore, Settings, paths};
use gpui::{
	App, AppContext, Application, Bounds, Entity, GpuSpecs, Window, WindowBackgroundAppearance,
	WindowBounds, WindowDecorations, WindowOptions, px, size,
};

use crate::state::AppState;
use crate::workspace::Workspace;

/// How Windows tells Audious apart from other programs. The same as the macOS app's bundle id.
const APP_ID: &str = "io.github.mnstr0.audious";
/// The name systems show for Audious next to its notifications.
const APP_NAME: &str = "Audious";

fn main() {
	env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

	let settings = Settings::load(&paths::settings_file());
	let session = PlaylistStore::default_location()
		.load()
		.unwrap_or_else(|e| {
			log::warn!("playlists: {e}");
			Default::default()
		});
	let history = History::load(&paths::history_file()).unwrap_or_else(|e| {
		log::warn!("history: {e}");
		Default::default()
	});
	let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

	// Icons (window controls, transport buttons) are SVG assets; without an asset source they
	// render as nothing.
	// `gpui_platform::application()` would do the same, but keep the platform object to itself.
	let platform = gpui_platform::current_platform(false);
	let app = Application::with_platform(platform.clone()).with_assets(ui::assets::Assets);
	// Files opened from Finder (double-click, "Open With", dropped on the Dock icon) arrive as
	// links while the app runs, not on the command line. This callback has no access to the
	// app's state, so it passes them through a channel to a task started below. Linux never
	// calls it.
	let (open_tx, mut open_rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
	app.on_open_urls(move |urls| {
		let _ = open_tx.unbounded_send(urls);
	});
	app.run(move |cx: &mut App| {
		// Windows groups our window, notifications and media controls under this id.
		if cfg!(target_os = "windows") {
			cx.set_app_identity(APP_ID, APP_NAME);
		}
		ui::init(cx);
		pointer::init(platform, cx);
		actions::bind_keys(cx);
		palette::init(cx);
		menu_bar::init(cx);

		let themes = theme::installed_themes();
		let chosen = theme::resolve(&themes, settings.theme.as_deref()).clone();
		theme::apply(&chosen, cx);
		// Find fonts for scripts the UI font lacks (in the background; see script_fonts.rs).
		let ui_family = cx.theme().font_family.clone();
		script_fonts::start_detection(ui_family, cx);

		let window_size = settings.window.map_or(size(px(1280.), px(800.)), |w| {
			size(px(w.width), px(w.height))
		});
		let state = cx.new(|_| {
			let mut state = AppState::new(settings, session, chosen.name.clone());
			state.history = history;
			state
		});
		bridge::start_player(&state, cx);
		bridge::start_library(&state, cx);
		#[cfg(target_os = "linux")]
		mpris::start(&state, cx);
		#[cfg(target_os = "windows")]
		media_controls::start(&state, cx);
		notifications::start(&state, cx);
		if native_menus::native_menu_bar() {
			native_menus::install(&state, cx);
		}
		// Files on the command line play now; otherwise pick up where the last session
		// stopped (paused, so nothing starts playing unexpectedly).
		update_state(&state, cx, |s| {
			if files.is_empty() {
				s.restore_last_session();
			} else {
				s.play_files(files);
			}
		});

		// Play files opened from Finder (see `on_open_urls` above).
		let open_state = state.clone();
		cx.spawn(async move |cx| {
			use futures::StreamExt;
			while let Some(urls) = open_rx.next().await {
				let files = opened_files::paths_from_urls(&urls);
				if files.is_empty() {
					continue;
				}
				cx.update(|cx| update_state(&open_state, cx, |s| s.play_files(files)));
			}
		})
		.detach();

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
			app_id: Some("audious".into()),
			window_decorations: Some(WindowDecorations::Client),
			// See-through outside the window frame, so its shadow shows.
			window_background: WindowBackgroundAppearance::Transparent,
			window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
				None,
				window_size,
				cx,
			))),
			// Small enough for the miniplayer; the workspace keeps the normal window larger.
			window_min_size: Some(size(px(mini_player::MIN_SIDE), px(mini_player::MIN_SIDE))),
			// GPUI would limit every redraw to 30 a second while another window has the focus. The
			// visualizer does that itself, and Settings can turn it off.
			inactive_frame_interval: None,
			..TitleBar::window_options()
		};
		let opened = cx.open_window(options, move |window, cx| {
			report_gpu(window, &state, cx);
			let workspace = cx.new(|cx| Workspace::new(state.clone(), window, cx));
			// The frame draws the window's border, shadow and resize edges around it.
			cx.new(|_| WindowFrame::new(workspace))
		});
		// The window opens in the background; this waits for it.
		cx.spawn(async move |cx| match opened.await {
			// macOS opens a new app's window behind the one in front (e.g. Terminal) until
			// the app asks to come forward. Linux desktops do that by themselves (GPUI's
			// `activate` there only logs that it isn't needed), so only ask on macOS.
			Ok(_) => {
				if cfg!(target_os = "macos") {
					cx.update(|cx| cx.activate(true));
				}
			}
			Err(e) => {
				eprintln!("failed to open window: {e}");
				cx.update(|cx| cx.quit());
			}
		})
		.detach();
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
	state.update(cx, |s, _| {
		let visualizer_was_on = s.settings.visualizer;
		if let Some(message) = gpu_message(&specs, visualizer_was_on) {
			// The visualizer redraws every frame, which costs a lot of CPU when the CPU is
			// also doing the GPU's job. It's saved like any other change, so it stays off
			// until the user turns it back on.
			s.settings.visualizer = false;
			s.push_error(message);
		}
	});
}

/// The warning to show when `specs` is a software renderer; `None` for a real GPU.
/// `visualizer_was_on` adds a line saying the visualizer was switched off to save CPU.
fn gpu_message(specs: &GpuSpecs, visualizer_was_on: bool) -> Option<String> {
	if !specs.is_software_emulated {
		return None;
	}
	let mut message = format!(
		"Rendering on the CPU ({}): no working GPU driver was found, so the UI may be slow. {}",
		specs.device_name,
		if cfg!(target_os = "windows") {
			"Install the driver from your graphics card's maker."
		} else {
			"Check your Vulkan driver (vulkan-radeon, vulkan-intel or nvidia-utils)."
		}
	);
	if visualizer_was_on {
		message.push_str(
			" The visualizer was turned off to save CPU; turn it back on from the View menu.",
		);
	}
	Some(message)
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
		assert_eq!(gpu_message(&specs(false), false), None);
		assert_eq!(gpu_message(&specs(false), true), None);
	}

	#[test]
	fn software_renderer_warns_with_device_name() {
		let message = gpu_message(&specs(true), false).expect("software renderer should warn");
		assert!(message.contains("llvmpipe"));
		assert!(
			!message.contains("visualizer"),
			"no visualizer line when it was already off"
		);
	}

	#[test]
	fn software_renderer_says_the_visualizer_was_turned_off() {
		let message = gpu_message(&specs(true), true).expect("software renderer should warn");
		assert!(message.ends_with(
			"The visualizer was turned off to save CPU; turn it back on from the View menu."
		));
	}
}
