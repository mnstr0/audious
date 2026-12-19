//! Desktop notifications when a track starts or changes (Linux).
//!
//! Mirrors Audacious' notify plugin: the freedesktop `org.freedesktop.Notifications`
//! interface on the session bus. The summary line is the track title, the body is the
//! artist over the album and the cover joins them through the `image-path` hint: the
//! same cached cover file the desktop's media controls get from `mpris.rs`.
//!
//! Every track gets a brand-new notification, and the previous one is closed first
//! (`CloseNotification`), so popups never stack. We deliberately never *replace* a
//! notification (`replaces_id`): replacing one the server has already taken off the
//! screen is silently swallowed (KDE Plasma does this on purpose since 6.4), and the
//! server doesn't always tell us when it has done so (Do Not Disturb, full-screen
//! apps, a restarted plasmashell). Guessing wrong once left every later notification
//! swallowed. A fresh notification per track needs no guessing.
//!
//! The notification carries two buttons, Skip and Pause, like Audacious': clicking one
//! applies the same command the media keys drive, through the server's
//! `ActionInvoked` signal.
//!
//! Settings → Playlist can turn the notifications off (`Settings::track_notifications`),
//! and none pops up while the Audious window has the keyboard focus: the track is on
//! screen already. A track that starts then still counts as announced, so switching to
//! another window later doesn't pop up an old track.
//!
//! macOS has no D-Bus, so `main.rs` only compiles this module on Linux.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use futures::channel::mpsc::unbounded;
use futures::{FutureExt, StreamExt};
use gpui::{App, AsyncApp, Entity, WeakEntity};
use zbus::connection::Builder;
use zbus::{Connection, MessageStream, OwnedVariant, Variant};

use crate::state::{AppState, NowLabels, Transport};
use audious_library::CoverCache;

/// The notification server's D-Bus destination, object path and interface.
const DESTINATION: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";

/// The D-Bus match rule for the server's `ActionInvoked` signal: it fires when the
/// user clicks one of the notification's buttons.
const ACTION_RULE: &str =
	"type='signal',interface='org.freedesktop.Notifications',member='ActionInvoked'";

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
	summary: String,
	body: String,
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

/// The notification body: the artist on the first line and the album under it, like
/// Audacious. Missing pieces are left out; a track with neither gets an empty body.
fn body_text(artist: Option<&str>, album: Option<&str>) -> String {
	match (artist, album) {
		(Some(artist), Some(album)) => format!("{artist}\n{album}"),
		(Some(artist), None) => artist.to_string(),
		(None, Some(album)) => album.to_string(),
		(None, None) => String::new(),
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
		summary: labels.title.unwrap_or_default(),
		body: body_text(labels.artist.as_deref(), labels.album.as_deref()),
		path,
	})
}

/// The notification's buttons, as the freedesktop `actions` parameter wants them:
/// alternating action key and label, in the order they appear. The keys are the
/// standard media action names Audacious' notify plugin uses; a click comes back
/// as an `ActionInvoked` signal carrying the key, which [`apply_action`] matches.
fn actions() -> Vec<String> {
	vec![
		"media-skip-forward".to_string(),
		"Skip".to_string(),
		"media-playback-pause".to_string(),
		"Pause".to_string(),
	]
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
		let connection = match Builder::session().build().await {
			Ok(connection) => connection,
			Err(e) => {
				log::warn!("desktop notifications unavailable: {e}");
				return;
			}
		};
		// The server announces every button click on a notification with
		// `ActionInvoked`; that is how the Skip and Pause buttons reach the player.
		let mut clicked = match MessageStream::for_match_rule(ACTION_RULE, &connection, None).await
		{
			Ok(clicked) => clicked.fuse(),
			Err(e) => {
				log::warn!("cannot watch for clicked buttons: {e}");
				return;
			}
		};
		let mut last: Option<Content> = None;
		// The id of the notification we sent last (0: none yet). It is closed before the
		// next one goes out, and only its buttons drive the player.
		let mut shown: u32 = 0;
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
					if shown != 0 {
						if let Err(e) = close(&connection, shown).await {
							log::debug!("closing notification {shown}: {e}");
						}
						shown = 0;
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
								.spawn(async move { cache.cover_file(&path) })
								.await
						}
						None => None,
					};
					let sent = notify(&connection, &content, art.as_deref()).await;
					// Remembered even when sending failed: otherwise every later state
					// change (about once a second while playing) would read the cover and
					// try again, logging a warning each time. The next track tries afresh.
					last = Some(content);
					match sent {
						Ok(id) => shown = id,
						Err(e) => log::warn!("notification failed: {e}"),
					}
				}
				clicked_msg = clicked.next().fuse() => {
					match clicked_msg {
						Some(Ok(message)) => {
							let (clicked_id, key): (u32, String) =
								match message.body().deserialize() {
									Ok(pair) => pair,
									Err(e) => {
										log::warn!("unreadable ActionInvoked signal: {e}");
										continue;
									}
								};
							// Only our notification's buttons drive the player; another
							// application's notification carries its own id.
							if clicked_id != shown {
								continue;
							}
							// The state being gone means the app is closing.
							if apply_action(&weak, &key, cx).is_err() {
								break;
							}
						}
						Some(Err(e)) => {
							log::warn!("watching for clicked buttons failed: {e}");
						}
						None => break,
					}
				}
			}
		}
	})
	.detach();
}

/// A notification button was clicked: apply the command the media keys and the MPRIS
/// interface drive. The keys are the ones [`actions`] sends; an unknown key does
/// nothing. The error means the state entity is gone — the app is closing.
fn apply_action(state: &WeakEntity<AppState>, key: &str, cx: &mut AsyncApp) -> anyhow::Result<()> {
	state.update(cx, |s, cx| {
		match key {
			"media-playback-pause" => s.toggle_pause(),
			"media-skip-forward" => s.next(),
			_ => {}
		}
		cx.notify();
	})
}

/// The arguments of one freedesktop `Notify` call, in the order the method takes them.
type NotifyArgs = (
	String,
	u32,
	String,
	String,
	String,
	Vec<String>,
	HashMap<String, OwnedVariant>,
	i32,
);

/// The `Notify` arguments for `content` with an optional cover file. `replaces_id` is
/// always 0, a brand-new notification: see the module docs for why we never replace.
fn notify_args(content: &Content, art: Option<&Path>) -> NotifyArgs {
	let mut hints = HashMap::new();
	// The desktop entry tells the server which application to show; low urgency keeps
	// the notification out of the way, like Audacious.
	hints.insert(
		"desktop-entry".to_string(),
		OwnedVariant::try_from(Variant::from("audious"))
			.expect("a string variant is always ownable"),
	);
	hints.insert("urgency".to_string(), OwnedVariant::from(0u8));
	if let Some(art) = art {
		// The cover, as a `file://` address (the form the freedesktop `image-path` hint
		// takes, and the one `mpris.rs` gives the media controls). The server reads and
		// scales the picture itself.
		let uri = format!("file://{}", art.display());
		hints.insert(
			"image-path".to_string(),
			OwnedVariant::try_from(Variant::from(uri.as_str()))
				.expect("a string variant is always ownable"),
		);
	}
	(
		"audious".to_string(),   // app name
		0,                       // replaces_id: none, always a new notification
		String::new(),           // app icon
		content.summary.clone(), // summary
		content.body.clone(),    // body
		actions(),               // buttons: Skip and Pause, like Audacious'
		hints,                   // hints
		-1i32,                   // expire: the server's default timeout
	)
}

/// Send one new notification over the session bus and return its id, so it can be
/// closed when the next track starts and its button clicks recognised.
async fn notify(
	connection: &Connection,
	content: &Content,
	art: Option<&Path>,
) -> zbus::Result<u32> {
	let reply = connection
		.call_method(
			Some(DESTINATION),
			OBJECT_PATH,
			Some(INTERFACE),
			"Notify",
			&notify_args(content, art),
		)
		.await?;
	let (id,): (u32,) = reply.body().deserialize()?;
	Ok(id)
}

/// Ask the server to take the notification with this `id` off the screen and out of
/// its history. Closing one that is already gone is harmless.
async fn close(connection: &Connection, id: u32) -> zbus::Result<()> {
	connection
		.call_method(
			Some(DESTINATION),
			OBJECT_PATH,
			Some(INTERFACE),
			"CloseNotification",
			&(id,),
		)
		.await?;
	Ok(())
}

// This whole module is Linux-only (D-Bus notifications), so its tests only run there.
#[cfg(test)]
mod tests {
	use super::*;
	use zbus::OwnedMatchRule;

	#[test]
	fn body_lists_artist_then_album() {
		assert_eq!(body_text(Some("Artist"), Some("Album")), "Artist\nAlbum");
		assert_eq!(body_text(Some("Artist"), None), "Artist");
		assert_eq!(body_text(None, Some("Album")), "Album");
		assert_eq!(body_text(None, None), "");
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
		assert_eq!(content.summary, "Title");
		assert_eq!(content.body, "Artist");
		// Nothing loaded: nothing to announce.
		assert!(content_for(Transport::Playing, None, None).is_none());
	}

	#[test]
	fn repeat_filter_passes_only_changes() {
		let content = |summary: &str| Content {
			summary: summary.to_string(),
			body: "Artist".to_string(),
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

	#[test]
	fn action_rule_watches_the_servers_button_signal() {
		// The Skip and Pause buttons only reach the player through this rule:
		// a typo here means clicks are never heard.
		let rule: OwnedMatchRule = ACTION_RULE.try_into().expect("the rule is well-formed");
		let rule = rule.inner();
		assert_eq!(rule.member().map(|m| m.as_str()), Some("ActionInvoked"));
		assert_eq!(rule.interface().map(|i| i.as_str()), Some(INTERFACE));
	}

	#[test]
	fn actions_alternates_each_key_with_its_label() {
		// The freedesktop `actions` parameter is alternating key and label, and a
		// click comes back as an ActionInvoked signal carrying the key, so the
		// pairs must stay in step with what `apply_action` matches.
		assert_eq!(
			actions(),
			vec![
				"media-skip-forward",
				"Skip",
				"media-playback-pause",
				"Pause",
			]
		);
	}

	#[test]
	fn every_notification_is_new_never_a_replacement() {
		// Replacing a notification the server has already taken away is silently
		// swallowed (Plasma 6.4+), which left notifications stuck off for good.
		// Each track must go out with replaces_id 0.
		let content = Content {
			summary: "Title".to_string(),
			body: "Artist".to_string(),
			path: None,
		};
		let args = notify_args(&content, None);
		assert_eq!(args.1, 0);
		assert_eq!(args.3, "Title");
		assert_eq!(args.4, "Artist");
		assert!(!args.6.contains_key("image-path"));
		let cover = notify_args(&content, Some(Path::new("/covers/ab.jpg")));
		let path: String = cover.6["image-path"]
			.try_clone()
			.expect("a string clones")
			.try_into()
			.expect("the cover is a string");
		assert_eq!(path, "file:///covers/ab.jpg");
	}
}
