//! Desktop notifications when a track starts or changes (Linux).
//!
//! Mirrors Audacious' notify plugin: the freedesktop `org.freedesktop.Notifications`
//! interface on the session bus. The summary line is the track title, the body is the
//! artist over the album and the cover joins them through the `image-data` hint, the
//! same way Audacious' notify plugin does.
//!
//! Every track gets a brand-new notification, and the previous one is closed first
//! (`CloseNotification`), so popups never stack. We deliberately never *replace* a
//! notification (`replaces_id`): replacing one the server has already taken off the
//! screen is silently swallowed (KDE Plasma does this on purpose since 6.4), and the
//! server doesn't always tell us when it has done so (Do Not Disturb, full-screen
//! apps, a restarted plasmashell). Guessing wrong once left every later notification
//! swallowed. A fresh notification per track needs no guessing.
//!
//! The notification carries two buttons, Pause and Next, like Audacious': clicking one
//! applies the same command the media keys drive, through the server's
//! `ActionInvoked` signal.
//!
//! macOS has no D-Bus, so `main.rs` only compiles this module on Linux.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::channel::mpsc::unbounded;
use futures::{FutureExt, StreamExt};
use gpui::{App, AsyncApp, Entity, Image, RenderImage, WeakEntity};
use image::imageops::{self, FilterType};
use image::{ImageBuffer, Rgba};
use zbus::connection::Builder;
use zbus::{Connection, MessageStream, OwnedVariant, Variant};

use crate::now_playing::image_format;
use crate::state::AppState;
use audious_library::CoverCache;

/// The notification server's D-Bus destination, object path and interface.
const DESTINATION: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";

/// The D-Bus match rule for the server's `ActionInvoked` signal: it fires when the
/// user clicks one of the notification's buttons.
const ACTION_RULE: &str =
	"type='signal',interface='org.freedesktop.Notifications',member='ActionInvoked'";

/// What a notification shows, captured from the state on each change.
#[derive(Clone, PartialEq)]
struct Content {
	summary: String,
	body: String,
	/// The music file behind the track, so its cover can join the notification.
	path: Option<PathBuf>,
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

/// The content for the currently loaded track, if one is loaded.
fn content_of(s: &AppState) -> Option<Content> {
	let labels = s.now_labels()?;
	Some(Content {
		summary: labels.title.unwrap_or_default(),
		body: body_text(labels.artist.as_deref(), labels.album.as_deref()),
		path: s.now.as_ref().map(|now| now.info.path.clone()),
	})
}

/// The notification's buttons, as the freedesktop `actions` parameter wants them:
/// alternating action key and label, in the order they appear. The keys are the
/// standard media action names Audacious' notify plugin uses; a click comes back
/// as an `ActionInvoked` signal carrying the key, which [`apply_action`] matches.
fn actions() -> Vec<String> {
	vec![
		"media-playback-pause".to_string(),
		"Pause".to_string(),
		"media-skip-forward".to_string(),
		"Next".to_string(),
	]
}

/// Start showing a desktop notification whenever the playing track changes.
pub fn start(state: &Entity<AppState>, cx: &mut App) {
	let (content_tx, mut content_rx) = unbounded::<Content>();

	// Publish state changes; the task below keeps only the newest content.
	cx.observe(state, move |state, cx| {
		if let Some(content) = content_of(state.read(cx)) {
			let _ = content_tx.unbounded_send(content);
		}
	})
	.detach();

	// GPUI decodes images with its SVG renderer, which it lends us but doesn't let us
	// name; a closure carries it to the background thread (see `now_playing.rs`).
	let renderer = cx.svg_renderer();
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
		// `ActionInvoked`; that is how the Pause and Next buttons reach the player.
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
				content = content_rx.next().fuse() => {
					let Some(mut content) = content else { break };
					// Only the newest content matters.
					while let Ok(newer) = content_rx.try_recv() {
						content = newer;
					}
					// The same track again (a pause, a seek, a restart) is not a change.
					if Some(&content) == last.as_ref() {
						continue;
					}
					// The cover joins the notification. Reading and shrinking it happens on a
					// background thread (the file may be on a network share); this task waits
					// for the pixels, then sends them.
					let art = match content.path.as_deref() {
						Some(path) => {
							// The background task needs an owned path; `content` outlives the
							// task (it is kept to spot the same track again), so this clones.
							let path = path.to_path_buf();
							let cache = CoverCache::new(cache_mb);
							let renderer = renderer.clone();
							let decode = move |image: Image| image.to_image_data(renderer);
							cx.background_executor()
								.spawn(async move { art_pixels(&cache, &path, decode) })
								.await
						}
						None => None,
					};
					// Take the previous track's notification down, so popups don't stack.
					// It may already be gone (expired or dismissed); that is fine.
					if shown != 0
						&& let Err(e) = close(&connection, shown).await
					{
						log::debug!("closing notification {shown}: {e}");
					}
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

/// The `Notify` arguments for `content` with optional cover pixels. `replaces_id` is
/// always 0, a brand-new notification: see the module docs for why we never replace.
fn notify_args(content: &Content, art: Option<&[u8]>) -> NotifyArgs {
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
		// The cover, in the layout the freedesktop `image-data` hint describes and
		// Audacious' notify plugin sends: width, height, rowstride, has alpha, bits per
		// sample, channels, then the pixels.
		let side = ART_SIZE as i32;
		let hint = Variant::from((side, side, 4 * side, true, 8i32, 4i32, art.to_vec()));
		hints.insert(
			"image-data".to_string(),
			OwnedVariant::try_from(hint).expect("an owned variant is always ownable"),
		);
	}
	(
		"audious".to_string(),   // app name
		0,                       // replaces_id: none, always a new notification
		String::new(),           // app icon
		content.summary.clone(), // summary
		content.body.clone(),    // body
		actions(),               // buttons: Pause and Next, like Audacious'
		hints,                   // hints
		-1i32,                   // expire: the server's default timeout
	)
}

/// Send one new notification over the session bus and return its id, so it can be
/// closed when the next track starts and its button clicks recognised.
async fn notify(
	connection: &Connection,
	content: &Content,
	art: Option<&[u8]>,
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

/// The cover in a notification is this many pixels square: the square Audacious' notify
/// plugin sends, small enough to keep the message light.
const ART_SIZE: u32 = 96;

/// The cover of the track at `path` shrunk to an [`ART_SIZE`] square, as the raw pixels
/// for the notification's `image-data` hint, or `None` when the track has no cover or it
/// can't be read. Runs on a background thread: reading a cover means reading the music
/// file's tags, which may be on a network share.
fn art_pixels(
	cache: &CoverCache,
	path: &Path,
	decode: impl FnOnce(Image) -> anyhow::Result<Arc<RenderImage>>,
) -> Option<Vec<u8>> {
	let art = cache.cover_art(path)?;
	let format = image_format(art.mime.as_deref());
	let image = match decode(Image::from_bytes(format, art.data)) {
		Ok(image) => image,
		Err(e) => {
			log::warn!("cover art for {}: {e}", path.display());
			return None;
		}
	};
	let size = image.size(0);
	shrink_to_notification(
		u32::from(size.width),
		u32::from(size.height),
		image.as_bytes(0)?,
	)
}

/// The pixels of a `width` × `height` cover, in GPUI's blue, green, red, alpha order,
/// shrunk to an [`ART_SIZE`] square and turned into the red, green, blue, alpha order
/// the freedesktop `image-data` hint wants. `None` when the image is empty.
fn shrink_to_notification(width: u32, height: u32, pixels: &[u8]) -> Option<Vec<u8>> {
	if width == 0 || height == 0 {
		return None;
	}
	// "RGBA" here means GPUI's blue, green, red, alpha, as in `cover.rs`: the resize
	// filter treats every channel alike, so the order comes out unchanged.
	let buffer = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(width, height, pixels)?;
	let mut bytes = imageops::resize(&buffer, ART_SIZE, ART_SIZE, FilterType::Triangle).into_vec();
	swap_blue_red(&mut bytes);
	Some(bytes)
}

/// Swap the blue and red channel of every pixel: `pixels` is a multiple of 4 bytes, each
/// blue, green, red, alpha in GPUI's order, and comes out red, green, blue, alpha.
fn swap_blue_red(pixels: &mut [u8]) {
	for chunk in pixels.as_chunks_mut::<4>().0 {
		chunk.swap(0, 2);
	}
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
	fn action_rule_watches_the_servers_button_signal() {
		// The Pause and Next buttons only reach the player through this rule:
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
				"media-playback-pause",
				"Pause",
				"media-skip-forward",
				"Next",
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
		assert!(!args.6.contains_key("image-data"));
		assert!(
			notify_args(&content, Some(&[0; 4]))
				.6
				.contains_key("image-data")
		);
	}

	#[test]
	fn swap_blue_red_turns_bgra_into_rgba() {
		let mut pixels = vec![10u8, 20, 30, 255, 200, 100, 50, 0];
		swap_blue_red(&mut pixels);
		assert_eq!(pixels, vec![30, 20, 10, 255, 50, 100, 200, 0]);
	}

	#[test]
	fn notification_pixels_are_square_swapped_rgba() {
		// One blue, green, red, alpha pixel (GPUI's order), enlarged to the square.
		let pixels = shrink_to_notification(1, 1, &[10, 20, 30, 255]).expect("not empty");
		let side = usize::try_from(ART_SIZE).expect("a square fits in memory");
		assert_eq!(pixels.len(), side * side * 4);
		assert!(pixels.chunks(4).all(|pixel| pixel == [30, 20, 10, 255]));
		assert!(shrink_to_notification(0, 1, &[]).is_none());
	}
}
