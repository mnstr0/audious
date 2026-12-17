//! Connects background work to the UI thread.
//!
//! The engine and the library scanner run on their own threads and report through blocking
//! channels. Each is forwarded by a small thread into an async channel, which a GPUI task drains
//! on the UI thread, updating [`AppState`] and re-rendering.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use audious_core::{Event, Player, PlayerConfig, ReplayGainTags};
use audious_library::measured::{self, MeasuredGains};
use audious_library::{Index, ScanPhase, ScanProgress, ScanStats, paths, scan};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, Context, Entity, EventEmitter};

use crate::state::{
	AppState, LoadedLibrary, ReplayGainScan, ReplayGainSummary, can_start_replaygain_scan,
	engine_crossfade, engine_equalizer, engine_extra_stereo, engine_replay_gain,
	replaygain_scan_blocked, rescan_blocked,
};
use crate::state_update::update_state;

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
		skip_silence: settings.skip_silence,
		crossfade: engine_crossfade(&settings),
		equalizer: engine_equalizer(&settings),
		extra_stereo: engine_extra_stereo(&settings),
		mono: settings.mono,
		background_music: settings.background_music,
		soft_clipping: settings.soft_clipping,
		..Default::default()
	};
	let player = match Player::new(config) {
		Ok(p) => p,
		Err(e) => {
			update_state(state, cx, |s| s.push_error(format!("audio output: {e}")));
			return;
		}
	};
	let events = player.events().clone();
	update_state(state, cx, |s| s.set_player(Some(player)));

	// Ends when the engine shuts down (its event sender is dropped).
	let rx = forward("audious-events", move |tx| {
		for event in events.iter() {
			if tx.unbounded_send(event).is_err() {
				break;
			}
		}
	});
	pump(rx, state, cx, |s, event, cx| {
		let tick = matches!(event, Event::Position { .. });
		// Redraw only if something visible changed (most position ticks change nothing).
		let redraw = s.apply_event(event);
		if tick {
			cx.emit(PositionTick);
		}
		redraw
	});
}

/// Sent by [`AppState`] each time the engine reports the playback position (about every
/// 100 ms while playing), whether or not anything visible changed. The playlist redraws its
/// pulse on it, so the pulse shares a frame with the seek bar instead of adding its own.
pub struct PositionTick;

impl EventEmitter<PositionTick> for AppState {}

/// On the UI thread, hand each message from `rx` to `handle`, which updates the state and says
/// whether the views need redrawing. `handle` also gets the state's context, for sending
/// events. Stops when the channel closes or the app is closing.
fn pump<T: 'static>(
	mut rx: UnboundedReceiver<T>,
	state: &Entity<AppState>,
	cx: &mut App,
	mut handle: impl FnMut(&mut AppState, T, &mut Context<AppState>) -> bool + 'static,
) {
	// A weak handle doesn't keep the state alive, so this loop never stops the app closing.
	let state = state.downgrade();
	cx.spawn(async move |cx| {
		while let Some(msg) = rx.next().await {
			let alive = state.update(cx, |s, cx| {
				if handle(s, msg, cx) {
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
	/// The library loaded from the cache file. Its index is shared (`Arc`), because the scan
	/// keeps reading it while the UI shows it.
	Cached(LoadedLibrary),
	Progress(ScanProgress),
	Done(LoadedLibrary, ScanStats),
	/// ReplayGain values measured earlier, for the files in the new library.
	MeasuredGains(MeasuredMap),
	Failed(String),
}

/// Measured ReplayGain values by file, as the engine takes them.
type MeasuredMap = Arc<HashMap<PathBuf, ReplayGainTags>>;

/// Load the ReplayGain scan's saved results and pick out the ones for `index`'s files.
fn load_measured_gains(index: &Index) -> Result<MeasuredMap, String> {
	let gains = MeasuredGains::load(&paths::measured_gains_file())
		.map_err(|e| format!("ReplayGain results: {e}"))?;
	Ok(Arc::new(measured::engine_gains(index, &gains)))
}

/// What the user's "Rescan Library" does: [`start_library`], unless a library or ReplayGain
/// scan is running (see [`rescan_blocked`]). Then it shows a warning saying why instead, as
/// the macOS menu and the command palette can't grey the entry out.
pub fn rescan_library(state: &Entity<AppState>, cx: &mut App) {
	if let Some(reason) = rescan_blocked(state.read(cx)) {
		update_state(state, cx, |s| {
			s.push_warning(format!(
				"{reason}. Rescan is available again once it has finished."
			));
		});
		return;
	}
	start_library(state, cx);
}

/// Load the cached library immediately, then rescan the music folders in the background and
/// save the result. Also used when the music folders change: a scan already running is
/// stopped and replaced.
pub fn start_library(state: &Entity<AppState>, cx: &mut App) {
	let roots: Vec<PathBuf> = state.read(cx).settings.music_roots.clone();
	// Shared with the scan thread: setting it stops the scan. `Arc` lets both sides own it.
	let cancel = Arc::new(AtomicBool::new(false));
	// Mark the scan as running straight away, before its first progress message, so nothing
	// that waits for the library (the ReplayGain scan button) can start in between.
	update_state(state, cx, |s| {
		// A scan already running is out of date (the folders may have changed); stop it.
		if let Some(old) = s.library_scan_cancel.replace(cancel.clone()) {
			old.store(true, Ordering::Relaxed);
		}
		s.scan = Some(ScanProgress {
			phase: ScanPhase::Walking,
			done: 0,
			total: 0,
		});
		s.library_fully_scanned = false;
		// The ReplayGain scan measures the library as it was; stop it until this scan is done.
		// Albums it already finished stay saved.
		if let Some(replaygain) = &s.replaygain_scan {
			replaygain.cancel.store(true, Ordering::Relaxed);
		}
	});
	let scan_cancel = cancel.clone();
	let rx = forward("audious-library", move |tx| {
		let cache = paths::library_cache_file();
		let (previous, cache_loaded) = match Index::load(&cache) {
			Ok(index) => (index, true),
			Err(e) => {
				let _ = tx.unbounded_send(LibraryMsg::Failed(format!("library cache: {e}")));
				(Index::default(), false)
			}
		};
		// Reused even if the music folders changed: the scan matches entries by path, so only
		// files in a newly added folder are read, and tracks outside the folders are dropped.
		let previous = Arc::new(previous);
		let _ = tx.unbounded_send(LibraryMsg::Cached(LoadedLibrary::new(previous.clone())));

		let progress_tx = tx.clone();
		// Each progress message redraws the window, so send at most a few per second.
		let mut last_sent: Option<Instant> = None;
		let result = scan(&roots, &previous, &scan_cancel, |p| {
			if last_sent.is_some_and(|t| t.elapsed() < PROGRESS_INTERVAL) {
				return;
			}
			last_sent = Some(Instant::now());
			let _ = progress_tx.unbounded_send(LibraryMsg::Progress(p));
		});
		if let Some((index, stats)) = result {
			// The cache can be several megabytes; don't rewrite it when nothing changed.
			let unchanged =
				cache_loaded && index.roots == previous.roots && index.tracks == previous.tracks;
			if !unchanged && let Err(e) = index.save(&cache) {
				let _ = tx.unbounded_send(LibraryMsg::Failed(format!("saving library cache: {e}")));
			}
			// Worked out before `index` is handed over to the UI with `Done`.
			let measured = load_measured_gains(&index);
			let library = LoadedLibrary::new(Arc::new(index));
			let _ = tx.unbounded_send(LibraryMsg::Done(library, stats));
			let _ = tx.unbounded_send(match measured {
				Ok(map) => LibraryMsg::MeasuredGains(map),
				Err(e) => LibraryMsg::Failed(e),
			});
		} else {
			log::info!("library: scan stopped, a newer one replaces it");
		}
	});

	pump(rx, state, cx, move |s, msg, _| {
		// A newer scan has replaced this one: ignore anything this one still sends.
		if cancel.load(Ordering::Relaxed) {
			return false;
		}
		match msg {
			LibraryMsg::Cached(index) => s.set_library(index),
			LibraryMsg::Progress(p) => s.scan = Some(p),
			LibraryMsg::Done(library, stats) => {
				log::info!(
					"library: {} tracks ({} added, {} updated, {} removed, {} kept)",
					library.index.tracks.len(),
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
				s.set_library(library);
				s.scan = None;
				s.library_fully_scanned = stats.unreachable.is_empty();
				s.library_scan_cancel = None;
			}
			LibraryMsg::MeasuredGains(map) => {
				log::info!("ReplayGain: {} measured files", map.len());
				s.set_measured_gains(map);
			}
			LibraryMsg::Failed(e) => s.push_error(e),
		}
		true
	});
}

enum ReplayGainMsg {
	Progress {
		done: usize,
		total: usize,
	},
	/// The scan ended, with every measured value for the library's files (including earlier
	/// scans') for the engine.
	Finished(ReplayGainSummary, MeasuredMap),
	/// The scan stopped because of an error (e.g. the results file couldn't be read or saved).
	Failed(String),
}

/// Measure the loudness of library files that have no ReplayGain tags, in the background, and
/// save the results (see `audious_library::measured`). If it can't start yet (see
/// [`replaygain_scan_blocked`]), shows a warning saying why instead; if one is already
/// running, does nothing.
///
/// Measures several albums at once, one per thread, on half as many threads as a library scan
/// (see `measured::replaygain_workers`): the audio engine and the window keep the rest of the
/// CPU. Results are saved after every album, so cancelling or quitting loses at most the
/// albums in progress (one per thread).
///
/// With `from_scratch`, the values measured by earlier scans are thrown away and every track
/// without ReplayGain tags is measured again (the "Rescan" button, after the user confirmed).
pub fn start_replaygain_scan(state: &Entity<AppState>, from_scratch: bool, cx: &mut App) {
	if let Some(reason) = replaygain_scan_blocked(state.read(cx)) {
		update_state(state, cx, |s| {
			s.push_warning(format!("Can't start the ReplayGain scan yet. {reason}."));
		});
		return;
	}
	if !can_start_replaygain_scan(state.read(cx)) {
		return;
	}
	let index = state.read(cx).library.clone();
	let cancel = Arc::new(AtomicBool::new(false));
	update_state(state, cx, |s| {
		s.replaygain_scan = Some(ReplayGainScan {
			done: 0,
			total: 0,
			cancel: cancel.clone(),
		});
		s.last_replaygain_scan = None;
	});

	let rx = forward("audious-replaygain", move |tx| {
		let send = |msg| {
			let _ = tx.unbounded_send(msg);
		};
		let file = paths::measured_gains_file();
		// If the results file can't be read, stop rather than start from nothing: saving would
		// overwrite the earlier results. Starting from nothing is only right when the user
		// asked for it: the earlier results are then replaced with none straight away.
		let mut gains = if from_scratch {
			log::info!("ReplayGain scan: discarding earlier results");
			let empty = MeasuredGains::default();
			if let Err(e) = empty.save(&file) {
				return send(ReplayGainMsg::Failed(format!(
					"clearing ReplayGain results: {e}"
				)));
			}
			empty
		} else {
			match MeasuredGains::load(&file) {
				Ok(gains) => gains,
				Err(e) => {
					return send(ReplayGainMsg::Failed(format!("ReplayGain results: {e}")));
				}
			}
		};
		let jobs = measured::plan_jobs(&index, &gains);
		let total: usize = jobs.iter().map(|j| j.files_to_decode().len()).sum();
		let workers = measured::replaygain_workers(&index.roots);
		log::info!(
			"ReplayGain scan: {total} files in {} albums, {workers} threads",
			jobs.len()
		);
		send(ReplayGainMsg::Progress { done: 0, total });

		let mut summary = ReplayGainSummary {
			measured: 0,
			failed: 0,
			cancelled: false,
		};
		let mut done = 0;
		let mut last_sent: Option<Instant> = None;
		let mut save_error = None;
		let cancelled = measured::run_jobs(&jobs, workers, &cancel, |event| match event {
			measured::JobEvent::FileDone => {
				done += 1;
				// Each progress message redraws the window, so send at most a few per second.
				if last_sent.is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL) {
					last_sent = Some(Instant::now());
					send(ReplayGainMsg::Progress { done, total });
				}
			}
			measured::JobEvent::AlbumDone(results) => {
				for result in results {
					match result.gain {
						Ok(gain) => {
							let t = result.track;
							gains.insert(t.path, t.mtime_ns, t.size, gain);
							summary.measured += 1;
						}
						Err(e) => {
							log::warn!("ReplayGain: {e}");
							summary.failed += 1;
						}
					}
				}
				// Save after every album, so stopping loses only the albums in progress.
				if save_error.is_none()
					&& let Err(e) = gains.save(&file)
				{
					save_error = Some(e);
					// Stop the other threads: their results couldn't be saved either.
					cancel.store(true, Ordering::Relaxed);
				}
			}
		});
		if let Some(e) = save_error {
			return send(ReplayGainMsg::Failed(format!(
				"saving ReplayGain results: {e}"
			)));
		}
		summary.cancelled = cancelled;
		log::info!(
			"ReplayGain scan: {} measured, {} unreadable{}",
			summary.measured,
			summary.failed,
			if summary.cancelled { ", cancelled" } else { "" }
		);
		let map = Arc::new(measured::engine_gains(&index, &gains));
		send(ReplayGainMsg::Finished(summary, map));
	});

	pump(rx, state, cx, |s, msg, _| {
		match msg {
			ReplayGainMsg::Progress { done, total } => {
				if let Some(scan) = &mut s.replaygain_scan {
					scan.done = done;
					scan.total = total;
				}
			}
			ReplayGainMsg::Finished(summary, map) => {
				s.replaygain_scan = None;
				s.last_replaygain_scan = Some(summary);
				s.set_measured_gains(map);
			}
			ReplayGainMsg::Failed(e) => {
				s.replaygain_scan = None;
				s.push_error(e);
			}
		}
		true
	});
}

/// Ask the running ReplayGain scan, if any, to stop. It finishes within a fraction of a second
/// and reports how far it got.
pub fn cancel_replaygain_scan(state: &Entity<AppState>, cx: &App) {
	if let Some(scan) = &state.read(cx).replaygain_scan {
		scan.cancel.store(true, Ordering::Relaxed);
	}
}
