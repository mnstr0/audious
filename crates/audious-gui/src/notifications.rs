//! Desktop notifications when a track starts or changes on every system.
//!
//! This file decides what to announce and when; showing it is up to the platform:
//! `notifications/linux.rs` talks to the desktop's notification server over D-Bus, and
//! `notifications/macos.rs` to macOS's notification centre, and `notifications/windows.rs` to
//! Windows' toasts. All offer the same few functions
//! (`connect`, `cover_to_send`, `Notifier::show`, `Notifier::close`).
//!
//! A notification has the track's title, artist and album, its cover, and two buttons, Skip
//! and Pause, like Audacious' notify plugin: clicking one applies the same command the media
//! keys drive. Every track gets a brand-new notification, and the previous one is closed
//! first, so popups never stack.
//!
//! Settings → Playlist can turn the notifications off (`Settings::track_notifications`),
//! and none pops up while the Audious window has the keyboard focus: the track is on
//! screen already. A track that starts then still counts as announced, so switching to
//! another window later doesn't pop up an old track.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use std::path::PathBuf;

use futures::channel::mpsc::unbounded;
use futures::{FutureExt, StreamExt};
use gpui::{App, AsyncApp, Entity, WeakEntity};

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(target_os = "macos")]
use self::macos as platform;
#[cfg(target_os = "windows")]
use self::windows as platform;
use crate::state::{AppState, NowLabels, Transport};
use audious_library::CoverCache;

/// The buttons on a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
	Skip,
	Pause,
}

impl Button {
	/// Every button, in the order they appear.
	const ALL: [Button; 2] = [Button::Skip, Button::Pause];

	/// The name the system hands back when the button is clicked. These are the standard
	/// media action names Audacious' notify plugin uses.
	fn key(self) -> &'static str {
		match self {
			Button::Skip => "media-skip-forward",
			Button::Pause => "media-playback-pause",
		}
	}

	/// The text on the button.
	fn label(self) -> &'static str {
		match self {
			Button::Skip => "Skip",
			Button::Pause => "Pause",
		}
	}

	/// The button with this [`Button::key`], if there is one.
	fn from_key(key: &str) -> Option<Button> {
		Button::ALL.into_iter().find(|button| button.key() == key)
	}
}

/// A click on a notification's button.
struct Click {
	/// The notification it was on.
	id: platform::Id,
	button: Button,
}

/// A state change for the notification task: the track's content, and whether to show a
/// notification for it if it is a new track.
struct Change {
	content: Content,
	announce: bool,
}

/// Whether a new track gets a notification: when the user has them on, and the Audious
/// window isn't in front (the track is on screen there already).
fn should_announce(enabled: bool, window_focused: bool) -> bool {
	enabled && !window_focused
}

/// What a notification shows, captured from the state on each change.
#[derive(Clone, PartialEq)]
struct Content {
	title: String,
	artist: Option<String>,
	album: Option<String>,
	/// The music file behind the track, so its cover can join the notification.
	path: Option<PathBuf>,
}

/// Remembers the content last sent to the notification task, so repeats of the same
/// track (a pause, a seek, the time label ticking) don't wake it.
#[derive(Default)]
struct RepeatFilter {
	last: Option<Content>,
}

impl RepeatFilter {
	/// True when `content` differs from what was sent last; remembers it if so.
	fn is_new(&mut self, content: &Content) -> bool {
		if self.last.as_ref() == Some(content) {
			return false;
		}
		// Kept to compare the next change against; the caller still sends its own copy.
		self.last = Some(content.clone());
		true
	}
}

/// The content to announce for the loaded track, if there is one to announce.
fn content_of(s: &AppState) -> Option<Content> {
	content_for(
		s.transport,
		s.now_labels(),
		s.now.as_ref().map(|now| now.info.path.clone()),
	)
}

/// The content to announce for a track with these `labels` (`None`: no track loaded) at
/// `path`, or `None` while it isn't playing. A track loaded paused, as the last session's is
/// at startup, is announced once it starts playing.
fn content_for(
	transport: Transport,
	labels: Option<NowLabels>,
	path: Option<PathBuf>,
) -> Option<Content> {
	if transport != Transport::Playing {
		return None;
	}
	let labels = labels?;
	Some(Content {
		title: labels.title.unwrap_or_default(),
		artist: labels.artist,
		album: labels.album,
		path,
	})
}

/// Start showing a desktop notification whenever the playing track changes.
pub fn start(state: &Entity<AppState>, cx: &mut App) {
	let (change_tx, mut change_rx) = unbounded::<Change>();

	// Publish state changes; the task below keeps only the newest one. Repeats of the same
	// track are dropped here, so the task only wakes when there is something new.
	let mut filter = RepeatFilter::default();
	cx.observe(state, move |state, cx| {
		let s = state.read(cx);
		if let Some(content) = content_of(s).filter(|content| filter.is_new(content)) {
			// `active_window` is whichever of our windows has the keyboard focus, if any.
			let announce =
				should_announce(s.settings.track_notifications, cx.active_window().is_some());
			let _ = change_tx.unbounded_send(Change { content, announce });
		}
	})
	.detach();

	let cache_mb = state.read(cx).settings.cover_cache_mb;
	// Button clicks arrive on the background task below; a weak handle lets it apply
	// them to the state without keeping the app alive.
	let weak = state.downgrade();

	cx.spawn(async move |cx| {
		let (notifier, clicks) = match platform::connect().await {
			Ok(connected) => connected,
			Err(e) => {
				log::warn!("desktop notifications unavailable: {e:#}");
				return;
			}
		};
		let mut clicks = clicks.fuse();
		let mut last: Option<Content> = None;
		// The id of the notification we sent last. It is closed before the next one goes
		// out, and only its buttons drive the player.
		let mut shown: Option<platform::Id> = None;
		loop {
			futures::select! {
				change = change_rx.next().fuse() => {
					let Some(mut change) = change else { break };
					// Only the newest change matters.
					while let Ok(newer) = change_rx.try_recv() {
						change = newer;
					}
					let Change { content, announce } = change;
					// The same track again is not a change. The observer drops most repeats,
					// but keeping only the newest change can still land back on the track
					// already handled (A, then B, then A again before this task woke).
					if Some(&content) == last.as_ref() {
						continue;
					}
					// Take the previous track's notification down, so popups don't stack and
					// an old track's popup doesn't linger. It may already be gone (expired or
					// dismissed); that is fine.
					if let Some(id) = shown.take()
						&& let Err(e) = notifier.close(id).await
					{
						log::debug!("closing the previous notification: {e}");
					}
					// Turned off, or the window is in front: this track counts as announced
					// without a popup.
					if !announce {
						last = Some(content);
						continue;
					}
					// The cover joins the notification as a file on the local disk. Finding it
					// may read the music file's tags (perhaps on a network share), so it
					// happens on a background thread; this task waits for the answer.
					let art = match content.path.as_deref() {
						Some(path) => {
							// The background task needs an owned path; `content` outlives the
							// task (it is kept to spot the same track again), so this clones.
							let path = path.to_path_buf();
							let cache = CoverCache::new(cache_mb);
							cx.background_executor()
								.spawn(async move {
									cache.cover_file(&path).and_then(platform::cover_to_send)
								})
								.await
						}
						None => None,
					};
					let sent = notifier.show(&content, art.as_deref()).await;
					// Remembered even when sending failed: otherwise every later state
					// change (about once a second while playing) would read the cover and
					// try again, logging a warning each time. The next track tries afresh.
					last = Some(content);
					match sent {
						Ok(id) => shown = Some(id),
						Err(e) => log::warn!("notification failed: {e:#}"),
					}
				}
				click = clicks.next() => {
					let Some(click) = click else { break };
					// Only our notification's buttons drive the player; on Linux, another
					// application's notification carries its own id.
					if shown.as_ref() != Some(&click.id) {
						continue;
					}
					// The state being gone means the app is closing.
					if press(&weak, click.button, cx).is_err() {
						break;
					}
				}
			}
		}
	})
	.detach();

	// macOS and Windows keep notifications in their notification centre after the app is gone,
	// where their buttons would do nothing.
	#[cfg(any(target_os = "macos", target_os = "windows"))]
	cx.on_app_quit(|_| {
		platform::clear();
		async {}
	})
	.detach();
}

/// A notification button was clicked: apply the command the media keys drive. The error means
/// the state entity is gone — the app is closing.
fn press(state: &WeakEntity<AppState>, button: Button, cx: &mut AsyncApp) -> anyhow::Result<()> {
	state.update(cx, |s, cx| {
		match button {
			Button::Pause => s.toggle_pause(),
			Button::Skip => s.next(),
		}
		cx.notify();
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn each_button_is_found_by_its_key() {
		// A click comes back as the key alone, so every key must lead to its own button.
		for button in Button::ALL {
			assert_eq!(Button::from_key(button.key()), Some(button));
		}
		// Clicking the notification itself, or closing it, is not a button.
		assert_eq!(Button::from_key("default"), None);
	}

	#[test]
	fn only_a_playing_track_is_announced() {
		let labels = || {
			Some(NowLabels {
				title: Some("Title".to_string()),
				artist: Some("Artist".to_string()),
				album: None,
			})
		};
		// The last session's track is loaded paused at startup: no popup for it.
		assert!(content_for(Transport::Paused, labels(), None).is_none());
		assert!(content_for(Transport::Stopped, labels(), None).is_none());
		// Playing, it is announced.
		let content = content_for(Transport::Playing, labels(), None).expect("playing");
		assert_eq!(content.title, "Title");
		assert_eq!(content.artist.as_deref(), Some("Artist"));
		assert_eq!(content.album, None);
		// Nothing loaded: nothing to announce.
		assert!(content_for(Transport::Playing, None, None).is_none());
	}

	#[test]
	fn repeat_filter_passes_only_changes() {
		let content = |title: &str| Content {
			title: title.to_string(),
			artist: Some("Artist".to_string()),
			album: None,
			path: None,
		};
		let mut filter = RepeatFilter::default();
		assert!(filter.is_new(&content("A")), "the first track is new");
		assert!(!filter.is_new(&content("A")), "the same track again is not");
		assert!(filter.is_new(&content("B")), "another track is new");
		assert!(
			filter.is_new(&content("A")),
			"going back to the first is new too"
		);
	}

	#[test]
	fn no_popup_when_turned_off_or_the_window_is_in_front() {
		assert!(should_announce(true, false));
		assert!(
			!should_announce(true, true),
			"the window shows the track already"
		);
		assert!(!should_announce(false, false), "turned off in Settings");
		assert!(!should_announce(false, true));
	}
}
