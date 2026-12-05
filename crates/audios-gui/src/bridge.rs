//! Connects background work to the UI thread.
//!
//! The engine and the library scanner run on their own threads and report through blocking
//! channels. Each is forwarded by a small thread into an async channel, which a GPUI task drains
//! on the UI thread, updating [`AppState`] and re-rendering.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use audios_core::{Player, PlayerConfig};
use audios_library::{Index, ScanProgress, ScanStats, paths, scan};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, Entity};

use crate::state::{AppState, engine_replay_gain};

/// Run `produce` on a new thread, handing it a sender; returns the receiving end.
fn forward<T: Send + 'static>(
	name: &str,
	produce: impl FnOnce(UnboundedSender<T>) + Send + 'static,
) -> UnboundedReceiver<T> {
	let (tx, rx) = unbounded();
	std::thread::Builder::new()
		.name(name.into())
		.spawn(move || produce(tx))
		.expect("spawn thread");
	rx
}

/// Create the engine from settings and stream its events into the state. Replaces any
/// existing engine (used when switching output device or exclusive mode).
pub fn start_player(state: &Entity<AppState>, cx: &mut App) {
	let settings = state.read(cx).settings.clone();
	// Drop the old engine first so it releases the device (and exclusive mode) before the new
	// one opens it.
	state.update(cx, |s, _| s.set_player(None));

	let config = PlayerConfig {
		device: settings.output_device.clone(),
		exclusive: settings
			.exclusive
			.then(|| settings.exclusive_card.clone())
			.flatten(),
		volume: settings.volume,
		replay_gain: engine_replay_gain(&settings),
		..Default::default()
	};
	let player = match Player::new(config) {
		Ok(p) => p,
		Err(e) => {
			state.update(cx, |s, cx| {
				s.push_error(format!("audio output: {e}"));
				cx.notify();
			});
			return;
		}
	};
	let events = player.events().clone();
	state.update(cx, |s, cx| {
		s.set_player(Some(player));
		cx.notify();
	});

	// Ends when the engine shuts down (its event sender is dropped).
	let mut rx = forward("audios-events", move |tx| {
		for event in events.iter() {
			if tx.unbounded_send(event).is_err() {
				break;
			}
		}
	});
	let state = state.downgrade();
	cx.spawn(async move |cx| {
		while let Some(event) = rx.next().await {
			let alive = state.update(cx, |s, cx| {
				// Redraw only if something visible changed (most position ticks change nothing).
				if s.apply_event(event) {
					cx.notify();
				}
			});
			if alive.is_err() {
				break;
			}
		}
	})
	.detach();
}

/// Shortest gap between two library scan progress updates sent to the UI.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

enum LibraryMsg {
	/// The library loaded from the cache file. Shared (`Arc`), because the scan keeps reading
	/// it while the UI shows it.
	Cached(Arc<Index>),
	Progress(ScanProgress),
	Done(Index, ScanStats),
	Failed(String),
}

/// Load the cached library immediately, then rescan the music folders in the background and
/// save the result.
pub fn start_library(state: &Entity<AppState>, cx: &mut App) {
	let roots: Vec<PathBuf> = state.read(cx).settings.music_roots.clone();
	let mut rx = forward("audios-library", move |tx| {
		let cache = paths::library_cache_file();
		let previous = match Index::load(&cache) {
			Ok(index) => index,
			Err(e) => {
				let _ = tx.unbounded_send(LibraryMsg::Failed(format!("library cache: {e}")));
				Index::default()
			}
		};
		// Only reuse entries if the cache was built from the same folders.
		let previous = if previous.roots == roots {
			previous
		} else {
			Index::default()
		};
		let previous = Arc::new(previous);
		let _ = tx.unbounded_send(LibraryMsg::Cached(previous.clone()));

		let cancel = AtomicBool::new(false);
		let progress_tx = tx.clone();
		// Each progress message redraws the window, so send at most a few per second.
		let mut last_sent: Option<Instant> = None;
		let result = scan(&roots, &previous, &cancel, |p| {
			if last_sent.is_some_and(|t| t.elapsed() < PROGRESS_INTERVAL) {
				return;
			}
			last_sent = Some(Instant::now());
			let _ = progress_tx.unbounded_send(LibraryMsg::Progress(p));
		});
		if let Some((index, stats)) = result {
			if let Err(e) = index.save(&cache) {
				let _ = tx.unbounded_send(LibraryMsg::Failed(format!("saving library cache: {e}")));
			}
			let _ = tx.unbounded_send(LibraryMsg::Done(index, stats));
		}
	});

	let state = state.downgrade();
	cx.spawn(async move |cx| {
		while let Some(msg) = rx.next().await {
			let alive = state.update(cx, |s, cx| {
				match msg {
					LibraryMsg::Cached(index) => s.set_library(index),
					LibraryMsg::Progress(p) => s.scan = Some(p),
					LibraryMsg::Done(index, stats) => {
						log::info!(
							"library: {} tracks ({} added, {} updated, {} removed, {} kept)",
							index.tracks.len(),
							stats.added,
							stats.updated,
							stats.removed,
							stats.kept
						);
						for root in &stats.unreachable {
							log::warn!(
								"library: {} couldn't be reached; kept its tracks from the last scan",
								root.display()
							);
						}
						for (path, err) in &stats.failed {
							log::warn!("unreadable: {}: {err}", path.display());
						}
						s.set_library(Arc::new(index));
						s.scan = None;
						s.last_scan = Some(stats);
					}
					LibraryMsg::Failed(e) => s.push_error(e),
				}
				cx.notify();
			});
			if alive.is_err() {
				break;
			}
		}
	})
	.detach();
}
