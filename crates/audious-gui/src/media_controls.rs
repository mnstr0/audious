//! Windows' media controls: the keyboard's media keys, and the track shown in the volume popup,
//! on the lock screen and in Quick Settings. What `mpris.rs` is on Linux.
//!
//! Windows calls these the System Media Transport Controls. A program gets them from a
//! `MediaPlayer`, Windows' own player object. We make one that never plays anything and use only
//! its controls.
//!
//! Windows reports a pressed key on a thread of its own. The key goes through a channel to a
//! task on the UI thread, which applies it to [`AppState`]. Changes to the state go back to
//! Windows the same way.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, Entity};
use windows::Foundation::TypedEventHandler;
use windows::Media::Playback::MediaPlayer;
use windows::Media::{
	MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
	SystemMediaTransportControls, SystemMediaTransportControlsButton as MediaButton,
	SystemMediaTransportControlsButtonPressedEventArgs,
	SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::StorageFile;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::core::HSTRING;

use audious_library::CoverCache;

use crate::state::{AppState, Transport};

/// How often Windows is told the position while a track plays. It moves its own progress bar in
/// between; Microsoft suggests about this often.
const POSITION_INTERVAL: Duration = Duration::from_secs(5);

/// A request from Windows' media controls.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Remote {
	Play,
	Pause,
	Stop,
	Next,
	Previous,
	/// Go to this position in the track.
	SeekTo(Duration),
}

impl Remote {
	/// The request a media key stands for, or `None` for keys Audious has no use for (such as
	/// record).
	fn from_button(button: MediaButton) -> Option<Self> {
		match button {
			MediaButton::Play => Some(Self::Play),
			MediaButton::Pause => Some(Self::Pause),
			MediaButton::Stop => Some(Self::Stop),
			MediaButton::Next => Some(Self::Next),
			MediaButton::Previous => Some(Self::Previous),
			_ => None,
		}
	}
}

/// What Windows is told, captured from the state on each change.
#[derive(Clone, PartialEq)]
struct Snapshot {
	path: Option<PathBuf>,
	title: String,
	artist: String,
	album: String,
	length: Option<Duration>,
	status: Transport,
	position: Duration,
	/// Goes up with every seek.
	seek_generation: u64,
	/// Size limit of the cover art cache, in megabytes.
	cover_cache_mb: u32,
}

impl Snapshot {
	fn of(s: &AppState) -> Self {
		let labels = s.now_labels();
		let text = |value: Option<&String>| value.cloned().unwrap_or_default();
		Self {
			path: s.now.as_ref().map(|now| now.info.path.clone()),
			title: text(labels.as_ref().and_then(|l| l.title.as_ref())),
			artist: text(labels.as_ref().and_then(|l| l.artist.as_ref())),
			album: text(labels.as_ref().and_then(|l| l.album.as_ref())),
			length: s.duration,
			status: s.transport,
			position: s.position,
			seek_generation: s.seek_generation,
			cover_cache_mb: s.settings.cover_cache_mb,
		}
	}

	/// Whether the track or its details differ from `last`.
	fn track_changed(&self, last: Option<&Self>) -> bool {
		last.is_none_or(|l| {
			(&l.path, &l.title, &l.artist, &l.album)
				!= (&self.path, &self.title, &self.artist, &self.album)
		})
	}

	/// Whether Windows' progress bar would go wrong without a new position: another track, a
	/// pause, a seek, or the track starting over by itself.
	fn position_jumped(&self, last: Option<&Self>) -> bool {
		last.is_none_or(|l| {
			l.path != self.path
				|| l.length != self.length
				|| l.status != self.status
				|| l.seek_generation != self.seek_generation
				|| self.position + Duration::from_secs(1) < l.position
		})
	}
}

/// Connect to Windows' media controls and keep both sides up to date.
pub fn start(state: &Entity<AppState>, cx: &mut App) {
	let (remote_tx, mut remote_rx) = unbounded::<Remote>();
	let (snap_tx, mut snap_rx) = unbounded::<Snapshot>();

	let _ = snap_tx.unbounded_send(Snapshot::of(state.read(cx)));
	cx.observe(state, move |state, cx| {
		let _ = snap_tx.unbounded_send(Snapshot::of(state.read(cx)));
	})
	.detach();

	// Apply the media keys to the state. A weak handle doesn't keep the state alive.
	let weak = state.downgrade();
	cx.spawn(async move |cx| {
		while let Some(remote) = remote_rx.next().await {
			let applied = weak.update(cx, |s, cx| {
				apply(s, remote);
				cx.notify();
			});
			// The state being gone means the app is closing.
			if applied.is_err() {
				break;
			}
		}
	})
	.detach();

	// Calls to Windows may let it handle window messages meanwhile, which GPUI only allows
	// outside its own updates. Hence a task, and nothing of GPUI borrowed during the calls.
	cx.spawn(async move |cx| {
		let controls = match Controls::connect(remote_tx) {
			Ok(controls) => controls,
			Err(e) => {
				log::warn!("Windows' media controls are unavailable: {e}");
				return;
			}
		};
		let mut last: Option<Snapshot> = None;
		let mut position_sent = Instant::now();
		while let Some(mut now) = snap_rx.next().await {
			// Only the newest snapshot matters.
			while let Ok(newer) = snap_rx.try_recv() {
				now = newer;
			}
			let result = if now.track_changed(last.as_ref()) {
				// Finding the cover reads the disk, so it happens on a background thread.
				let (path, cache_mb) = (now.path.clone(), now.cover_cache_mb);
				let cover = cx
					.background_executor()
					.spawn(async move { path.and_then(|path| load_cover(&path, cache_mb)) })
					.await;
				controls.show_track(&now, cover.as_ref())
			} else {
				Ok(())
			};
			let status_changed = last.as_ref().is_none_or(|l| l.status != now.status);
			let result = result.and_then(|()| {
				if status_changed {
					controls.show_status(now.status)?;
				}
				if now.position_jumped(last.as_ref()) || position_sent.elapsed() > POSITION_INTERVAL
				{
					position_sent = Instant::now();
					controls.show_position(&now)?;
				}
				Ok(())
			});
			if let Err(e) = result {
				log::warn!("updating Windows' media controls failed: {e}");
			}
			last = Some(now);
		}
	})
	.detach();
}

/// Carry out a request from the media controls.
fn apply(s: &mut AppState, remote: Remote) {
	match remote {
		Remote::Play if s.transport != Transport::Playing => s.toggle_pause(),
		Remote::Pause if s.transport == Transport::Playing => s.toggle_pause(),
		Remote::Play | Remote::Pause => {}
		Remote::Stop => s.stop(),
		Remote::Next => s.next(),
		Remote::Previous => s.previous(),
		Remote::SeekTo(position) => s.seek(position),
	}
}

/// The cover of the track at `path`, in the form Windows takes pictures in.
fn load_cover(path: &Path, cache_mb: u32) -> Option<RandomAccessStreamReference> {
	let file = CoverCache::new(cache_mb).cover_file(path)?;
	let load = || {
		let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(file.as_path()))?.join()?;
		RandomAccessStreamReference::CreateFromFile(&file)
	};
	load()
		.inspect_err(|e| log::debug!("no cover for the media controls: {e}"))
		.ok()
}

/// The connection to Windows' media controls.
struct Controls {
	controls: SystemMediaTransportControls,
	/// The controls belong to this player and go away with it.
	_player: MediaPlayer,
}

impl Controls {
	/// Ask Windows for the controls, and send every request from them to `remote`.
	fn connect(remote: UnboundedSender<Remote>) -> windows::core::Result<Self> {
		let player = MediaPlayer::new()?;
		// Without this the player would answer the keys itself, with nothing to play.
		player.CommandManager()?.SetIsEnabled(false)?;
		let controls = player.SystemMediaTransportControls()?;
		controls.SetIsEnabled(true)?;
		controls.SetIsPlayEnabled(true)?;
		controls.SetIsPauseEnabled(true)?;
		controls.SetIsStopEnabled(true)?;
		controls.SetIsNextEnabled(true)?;
		controls.SetIsPreviousEnabled(true)?;

		// Each handler keeps its own sender (`clone` copies the handle, not the channel).
		let seeks = remote.clone();
		controls.ButtonPressed(&TypedEventHandler::<
			SystemMediaTransportControls,
			SystemMediaTransportControlsButtonPressedEventArgs,
		>::new(move |_, args| {
			if let Some(request) = Remote::from_button(args.ok()?.Button()?) {
				// Fails only while the app is closing.
				let _ = remote.unbounded_send(request);
			}
			Ok(())
		}))?;
		controls.PlaybackPositionChangeRequested(&TypedEventHandler::<
			SystemMediaTransportControls,
			PlaybackPositionChangeRequestedEventArgs,
		>::new(move |_, args| {
			let position = Duration::from(args.ok()?.RequestedPlaybackPosition()?);
			let _ = seeks.unbounded_send(Remote::SeekTo(position));
			Ok(())
		}))?;
		Ok(Self {
			controls,
			_player: player,
		})
	}

	/// Show the track's title, artist, album and cover.
	fn show_track(
		&self,
		now: &Snapshot,
		cover: Option<&RandomAccessStreamReference>,
	) -> windows::core::Result<()> {
		let display = self.controls.DisplayUpdater()?;
		// Also takes away the previous track's cover.
		display.ClearAll()?;
		if now.path.is_some() {
			display.SetType(MediaPlaybackType::Music)?;
			let music = display.MusicProperties()?;
			music.SetTitle(&HSTRING::from(&now.title))?;
			music.SetArtist(&HSTRING::from(&now.artist))?;
			music.SetAlbumTitle(&HSTRING::from(&now.album))?;
			if let Some(cover) = cover {
				display.SetThumbnail(cover)?;
			}
		}
		display.Update()
	}

	fn show_status(&self, status: Transport) -> windows::core::Result<()> {
		self.controls.SetPlaybackStatus(match status {
			Transport::Playing => MediaPlaybackStatus::Playing,
			Transport::Paused => MediaPlaybackStatus::Paused,
			Transport::Stopped => MediaPlaybackStatus::Stopped,
		})
	}

	/// Tell Windows where the track is, for its progress bar.
	fn show_position(&self, now: &Snapshot) -> windows::core::Result<()> {
		let length = now.length.unwrap_or_default();
		let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
		timeline.SetStartTime(Duration::ZERO.into())?;
		timeline.SetMinSeekTime(Duration::ZERO.into())?;
		timeline.SetEndTime(length.into())?;
		timeline.SetMaxSeekTime(length.into())?;
		timeline.SetPosition(now.position.min(length).into())?;
		self.controls.UpdateTimelineProperties(&timeline)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn playing(position: u64) -> Snapshot {
		Snapshot {
			path: Some(PathBuf::from(r"C:\Music\a.flac")),
			title: "Title".into(),
			artist: "Artist".into(),
			album: String::new(),
			length: Some(Duration::from_secs(200)),
			status: Transport::Playing,
			position: Duration::from_secs(position),
			seek_generation: 0,
			cover_cache_mb: 100,
		}
	}

	#[test]
	fn media_keys_map_to_requests() {
		assert_eq!(Remote::from_button(MediaButton::Next), Some(Remote::Next));
		assert_eq!(Remote::from_button(MediaButton::Pause), Some(Remote::Pause));
		assert_eq!(Remote::from_button(MediaButton::Record), None);
	}

	#[test]
	fn position_is_sent_only_when_it_jumps() {
		let last = playing(10);
		assert!(playing(10).position_jumped(None), "nothing was sent yet");
		assert!(!playing(11).position_jumped(Some(&last)), "normal playback");
		assert!(playing(0).position_jumped(Some(&last)), "started over");
		let mut sought = playing(50);
		sought.seek_generation = 1;
		assert!(sought.position_jumped(Some(&last)));
		let mut paused = playing(10);
		paused.status = Transport::Paused;
		assert!(paused.position_jumped(Some(&last)));
	}

	#[test]
	fn details_are_sent_again_only_when_they_change() {
		assert!(playing(0).track_changed(None));
		assert!(!playing(9).track_changed(Some(&playing(0))));
		let mut retagged = playing(9);
		retagged.album = "Album".into();
		assert!(retagged.track_changed(Some(&playing(0))));
	}
}
