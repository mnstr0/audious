//! MPRIS: lets KDE (media widget, lock screen, keyboard media keys), GNOME and `playerctl`
//! control the player. On Wayland, apps can't grab global keys, so this is how media keys work.
//!
//! The D-Bus server runs on the UI thread. Remote commands arrive through a channel and are
//! applied to [`AppState`]; state changes are pushed back as MPRIS properties.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::{FutureExt, StreamExt};
use gpui::{App, AsyncApp, Entity, WeakEntity};
use mpris_server::{LoopStatus, Metadata, PlaybackStatus, Player, Time, TrackId};

use audious_library::CoverCache;
use audious_library::settings::Repeat;

use crate::state::{AppState, Transport};

/// A request from a media controller.
enum Remote {
	PlayPause,
	Play,
	Pause,
	Stop,
	Next,
	Previous,
	/// Relative seek.
	Seek(Time),
	/// Absolute position.
	SetPosition(Time),
	SetVolume(f64),
	SetShuffle(bool),
	SetLoopStatus(LoopStatus),
	Raise,
	Quit,
}

/// What MPRIS publishes, captured from the state on each change.
#[derive(Clone, PartialEq)]
struct Snapshot {
	track: Option<PathBuf>,
	title: Option<String>,
	artist: Option<String>,
	album: Option<String>,
	album_artist: Option<String>,
	track_no: Option<u32>,
	length: Option<Duration>,
	status: Transport,
	position: Duration,
	volume: f32,
	shuffle: bool,
	repeat: Repeat,
	seek_generation: u64,
	/// Size limit of the cover art cache, in megabytes.
	cover_cache_mb: u32,
}

impl Snapshot {
	fn of(s: &AppState) -> Self {
		let now = s.now.as_ref();
		let lib = now.and_then(|n| s.track(&n.info.path));
		let labels = s.now_labels();
		Self {
			track: now.map(|n| n.info.path.clone()),
			title: labels.as_ref().and_then(|l| l.title.clone()),
			artist: labels.as_ref().and_then(|l| l.artist.clone()),
			album: labels.and_then(|l| l.album),
			album_artist: lib.and_then(|t| t.album_artist.clone()),
			track_no: lib.and_then(|t| t.track_no),
			length: s.duration,
			status: s.transport,
			position: s.position,
			volume: s.settings.volume,
			shuffle: s.settings.shuffle,
			repeat: s.settings.repeat,
			cover_cache_mb: s.settings.cover_cache_mb,
			seek_generation: s.seek_generation,
		}
	}
}

fn to_time(d: Duration) -> Time {
	Time::from_micros(d.as_micros() as i64)
}

fn to_duration(t: Time) -> Duration {
	Duration::from_micros(t.as_micros().max(0) as u64)
}

/// Where a relative seek of `offset` from `position` lands, never before the start.
///
/// The offset comes from another program, so it can be anything up to ±292,000 years. Saturating
/// addition stops at the largest or smallest number instead of overflowing (a crash in debug
/// builds, a wrong position in release builds).
fn seek_target(position: Duration, offset: Time) -> Duration {
	let now = i64::try_from(position.as_micros()).unwrap_or(i64::MAX);
	let micros = now.saturating_add(offset.as_micros());
	Duration::from_micros(micros.max(0) as u64)
}

fn status(t: Transport) -> PlaybackStatus {
	match t {
		Transport::Playing => PlaybackStatus::Playing,
		Transport::Paused => PlaybackStatus::Paused,
		Transport::Stopped => PlaybackStatus::Stopped,
	}
}

/// The MPRIS name for a repeat mode.
fn loop_status(r: Repeat) -> LoopStatus {
	match r {
		Repeat::Off => LoopStatus::None,
		Repeat::All => LoopStatus::Playlist,
		Repeat::One => LoopStatus::Track,
	}
}

/// The repeat mode for an MPRIS loop status (the reverse of [`loop_status`]).
fn repeat(l: LoopStatus) -> Repeat {
	match l {
		LoopStatus::None => Repeat::Off,
		LoopStatus::Playlist => Repeat::All,
		LoopStatus::Track => Repeat::One,
	}
}

/// MPRIS track ids are D-Bus object paths; derive a stable one per file.
fn track_id(path: &std::path::Path) -> TrackId {
	use std::hash::{Hash, Hasher};
	let mut h = std::collections::hash_map::DefaultHasher::new();
	path.hash(&mut h);
	TrackId::try_from(format!("/org/audious/track/t{:016x}", h.finish()))
		.unwrap_or(TrackId::NO_TRACK)
}

/// Start the MPRIS server (bus name `org.mpris.MediaPlayer2.audious`).
pub fn start(state: &Entity<AppState>, cx: &mut App) {
	let (remote_tx, mut remote_rx) = unbounded::<Remote>();
	let (snap_tx, mut snap_rx) = unbounded::<Snapshot>();

	// Publish state changes (deduplicated in the server task).
	let _ = snap_tx.unbounded_send(Snapshot::of(state.read(cx)));
	cx.observe(state, move |state, cx| {
		let _ = snap_tx.unbounded_send(Snapshot::of(state.read(cx)));
	})
	.detach();

	// Apply remote commands to the state.
	let weak = state.downgrade();
	cx.spawn(async move |cx| {
		while let Some(cmd) = remote_rx.next().await {
			if apply(&weak, cmd, cx).is_err() {
				break;
			}
		}
	})
	.detach();

	cx.spawn(async move |cx| {
		let player = match build_player(remote_tx).await {
			Ok(p) => Rc::new(p),
			Err(e) => {
				log::warn!("MPRIS unavailable: {e}");
				return;
			}
		};
		let runner = player.clone();
		cx.foreground_executor()
			.spawn(async move { runner.run().await })
			.detach();

		let mut last: Option<Snapshot> = None;
		while let Some(mut snap) = snap_rx.next().await {
			// Only the newest snapshot matters.
			while let Ok(newer) = snap_rx.try_recv() {
				snap = newer;
			}
			// Finding the cover reads the disk (and may extract embedded art), so do it on a
			// background thread instead of the UI thread, and only when the track changed.
			let art = match &snap.track {
				Some(path) if metadata_changed(last.as_ref(), &snap) => {
					let path = path.clone();
					let cache = CoverCache::new(snap.cover_cache_mb);
					cx.background_executor()
						.spawn(async move { cache.cover_file(&path) })
						.await
				}
				_ => None,
			};
			if let Err(e) = publish(&player, last.as_ref(), &snap, art).await {
				log::warn!("MPRIS update: {e}");
			}
			last = Some(snap);
		}
	})
	.detach();
}

async fn build_player(tx: UnboundedSender<Remote>) -> mpris_server::zbus::Result<Player> {
	let player = Player::builder("audious")
		.identity("audious")
		.desktop_entry("audious")
		.can_quit(true)
		.can_raise(true)
		.can_play(true)
		.can_pause(true)
		.can_go_next(true)
		.can_go_previous(true)
		.can_seek(true)
		.can_control(true)
		.build()
		.await?;

	let send = move |cmd: Remote| {
		let _ = tx.unbounded_send(cmd);
	};
	macro_rules! on {
		($connect:ident, $make:expr) => {{
			let send = send.clone();
			player.$connect(move |_| send($make));
		}};
	}
	on!(connect_play_pause, Remote::PlayPause);
	on!(connect_play, Remote::Play);
	on!(connect_pause, Remote::Pause);
	on!(connect_stop, Remote::Stop);
	on!(connect_next, Remote::Next);
	on!(connect_previous, Remote::Previous);
	on!(connect_raise, Remote::Raise);
	on!(connect_quit, Remote::Quit);
	{
		let send = send.clone();
		player.connect_seek(move |_, offset| send(Remote::Seek(offset)));
	}
	{
		let send = send.clone();
		player.connect_set_position(move |_, _, at| send(Remote::SetPosition(at)));
	}
	{
		let send = send.clone();
		player.connect_set_shuffle(move |player, on| {
			// Same as for the loop status below: record the new value before the D-Bus library
			// announces the stored one, or the controller keeps showing the old value.
			let _ = player.set_shuffle(on).now_or_never();
			send(Remote::SetShuffle(on));
		});
	}
	{
		let send = send.clone();
		player.connect_set_loop_status(move |player, l| {
			// After this callback the D-Bus library announces the property's *stored* value.
			// Our own update arrives later (through the app state), so without this the
			// announcement could carry the old value and land after the new one, leaving the
			// controller showing the wrong mode. `set_loop_status` stores the value before its
			// first wait, so polling it once is enough to record it now.
			let _ = player.set_loop_status(l).now_or_never();
			send(Remote::SetLoopStatus(l));
		});
	}
	player.connect_set_volume(move |_, v| send(Remote::SetVolume(v)));
	Ok(player)
}

fn apply(state: &WeakEntity<AppState>, cmd: Remote, cx: &mut AsyncApp) -> anyhow::Result<()> {
	if let Remote::Quit = cmd {
		cx.update(|cx| cx.quit())?;
		return Ok(());
	}
	if let Remote::Raise = cmd {
		cx.update(|cx| {
			cx.activate(true);
			if let Some(window) = cx.windows().first() {
				let _ = window.update(cx, |_, window, _| window.activate_window());
			}
		})?;
		return Ok(());
	}
	state.update(cx, |s, cx| {
		match cmd {
			Remote::PlayPause => s.toggle_pause(),
			Remote::Play if s.transport != Transport::Playing => s.toggle_pause(),
			Remote::Pause if s.transport == Transport::Playing => s.toggle_pause(),
			Remote::Play | Remote::Pause => {}
			Remote::Stop => s.stop(),
			Remote::Next => s.next(),
			Remote::Previous => s.previous(),
			Remote::Seek(offset) => {
				let to = seek_target(s.position, offset);
				match s.duration {
					// Seeking past the end skips to the next track, per the MPRIS spec.
					Some(d) if to >= d => s.next(),
					_ => s.seek(to),
				}
			}
			Remote::SetPosition(at) => s.seek(to_duration(at)),
			Remote::SetVolume(v) => s.set_volume(v as f32),
			// Skip unchanged values: re-shuffling would needlessly re-order the queue.
			Remote::SetShuffle(on) if on != s.settings.shuffle => s.set_shuffle(on),
			Remote::SetLoopStatus(l) if repeat(l) != s.settings.repeat => {
				s.update_settings(|settings| settings.repeat = repeat(l))
			}
			Remote::SetShuffle(_) | Remote::SetLoopStatus(_) => {}
			Remote::Raise | Remote::Quit => unreachable!("handled above"),
		}
		cx.notify();
	})
}

async fn publish(
	player: &Player,
	last: Option<&Snapshot>,
	now: &Snapshot,
	art: Option<PathBuf>,
) -> mpris_server::zbus::Result<()> {
	// Position is polled by clients; setting it doesn't emit a signal.
	player.set_position(to_time(now.position));

	if metadata_changed(last, now) {
		player.set_metadata(metadata(now, art)).await?;
	}
	if last.is_none_or(|l| l.status != now.status) {
		player.set_playback_status(status(now.status)).await?;
	}
	if last.is_none_or(|l| (l.volume - now.volume).abs() > f32::EPSILON) {
		player.set_volume(now.volume as f64).await?;
	}
	if last.is_none_or(|l| l.shuffle != now.shuffle) {
		player.set_shuffle(now.shuffle).await?;
	}
	if last.is_none_or(|l| l.repeat != now.repeat) {
		player.set_loop_status(loop_status(now.repeat)).await?;
	}
	if last.is_some_and(|l| l.seek_generation != now.seek_generation || jumped_back(l, now)) {
		player.seeked(to_time(now.position)).await?;
	}
	Ok(())
}

/// True when the same track's position went backwards by more than a second. Normal playback
/// never does that, so it means the engine restarted the track itself (Previous, repeat one)
/// without a seek from us. The controller must be told with `Seeked`, or its progress bar keeps
/// counting from the old position.
fn jumped_back(last: &Snapshot, now: &Snapshot) -> bool {
	last.track == now.track && now.position + Duration::from_secs(1) < last.position
}

/// True when the track details (not just position or status) differ from what was published.
fn metadata_changed(last: Option<&Snapshot>, now: &Snapshot) -> bool {
	last.is_none_or(|l| l.track != now.track || l.title != now.title || l.length != now.length)
}

/// MPRIS metadata for `s`. `art` is the cover image file, looked up beforehand off the UI thread.
fn metadata(s: &Snapshot, art: Option<PathBuf>) -> Metadata {
	let Some(path) = &s.track else {
		return Metadata::new();
	};
	let mut m = Metadata::builder().trackid(track_id(path));
	if let Some(t) = &s.title {
		m = m.title(t.clone());
	}
	if let Some(a) = &s.artist {
		m = m.artist([a.clone()]);
	}
	if let Some(a) = &s.album {
		m = m.album(a.clone());
	}
	if let Some(a) = &s.album_artist {
		m = m.album_artist([a.clone()]);
	}
	if let Some(n) = s.track_no {
		m = m.track_number(n as i32);
	}
	if let Some(len) = s.length {
		m = m.length(to_time(len));
	}
	// Cover art as a file URL (cached on first use; the folder image needs no copy).
	if let Some(art) = art {
		m = m.art_url(format!("file://{}", art.display()));
	}
	m = m.url(format!("file://{}", path.display()));
	m.build()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn seek_moves_from_the_position_and_stops_at_the_start() {
		let pos = Duration::from_secs(10);
		assert_eq!(
			seek_target(pos, Time::from_secs(5)),
			Duration::from_secs(15)
		);
		assert_eq!(seek_target(pos, Time::from_secs(-30)), Duration::ZERO);
	}

	#[test]
	fn huge_seek_offsets_do_not_overflow() {
		let pos = Duration::from_secs(10);
		assert_eq!(
			seek_target(pos, Time::from_micros(i64::MAX)),
			Duration::from_micros(i64::MAX as u64)
		);
		assert_eq!(
			seek_target(pos, Time::from_micros(i64::MIN)),
			Duration::ZERO
		);
	}

	fn at(track: &str, secs: u64) -> Snapshot {
		Snapshot {
			track: Some(PathBuf::from(track)),
			title: None,
			artist: None,
			album: None,
			album_artist: None,
			track_no: None,
			length: None,
			status: Transport::Playing,
			position: Duration::from_secs(secs),
			volume: 1.0,
			shuffle: false,
			repeat: Repeat::Off,
			seek_generation: 0,
			cover_cache_mb: 500,
		}
	}

	/// A restart of the same track counts as a jump; normal progress and track changes do not.
	#[test]
	fn restart_of_same_track_is_a_jump_back() {
		assert!(jumped_back(&at("a", 90), &at("a", 0)));
		assert!(!jumped_back(&at("a", 90), &at("a", 91)));
		assert!(!jumped_back(&at("a", 90), &at("a", 90)));
		assert!(!jumped_back(&at("a", 90), &at("b", 0)));
	}

	/// Every repeat mode survives a trip to MPRIS and back, and Off means no looping.
	#[test]
	fn repeat_round_trips_through_loop_status() {
		for r in Repeat::ALL {
			assert_eq!(repeat(loop_status(r)), r);
		}
		assert_eq!(loop_status(Repeat::Off), LoopStatus::None);
		assert_eq!(loop_status(Repeat::All), LoopStatus::Playlist);
		assert_eq!(loop_status(Repeat::One), LoopStatus::Track);
	}
}
