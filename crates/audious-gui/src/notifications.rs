//! Desktop notifications when a track starts or changes (Linux).
//!
//! Mirrors Audacious' notify plugin: the freedesktop `org.freedesktop.Notifications`
//! interface on the session bus. The summary line is the track title, the body is the
//! artist over the album and the cover joins them through the `image-data` hint, the
//! same way Audacious' notify plugin does. Each notification replaces the previous one
//! (`replaces_id`), so skipping quickly through tracks updates one popup instead of
//! stacking popups. Once the server has taken a notification away, though — expired or
//! dismissed — its id is dead: replacing a dead id is silently swallowed by the server
//! (KDE Plasma does this on purpose since 6.4), so the watch on the server's
//! `NotificationClosed` signal resets to a new notification after every close.
//!
//! macOS has no D-Bus, so `main.rs` only compiles this module on Linux.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::channel::mpsc::unbounded;
use futures::{FutureExt, StreamExt};
use gpui::{App, Entity, Image, RenderImage};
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

/// The D-Bus match rule for the server's `NotificationClosed` signal: it fires
/// whenever a notification leaves the screen, expired or dismissed.
const CLOSED_RULE: &str =
	"type='signal',interface='org.freedesktop.Notifications',member='NotificationClosed'";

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

	cx.spawn(async move |cx| {
		let connection = match Builder::session().build().await {
			Ok(connection) => connection,
			Err(e) => {
				log::warn!("desktop notifications unavailable: {e}");
				return;
			}
		};
		// The server announces every notification that leaves the screen, expired or
		// dismissed, with `NotificationClosed`. When ours does, its id is dead:
		// replacing a dead id is silently swallowed by the server, so the next track
		// must go out as a new notification instead.
		let mut closed = match MessageStream::for_match_rule(CLOSED_RULE, &connection, None).await {
			Ok(closed) => closed.fuse(),
			Err(e) => {
				log::warn!("cannot watch for closed notifications: {e}");
				return;
			}
		};
		let mut last: Option<Content> = None;
		// The id of the notification we sent last, so the next track replaces it
		// instead of adding another popup. Zero means "send a new one".
		let mut replaces_id = 0;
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
					match notify(&connection, &content, art.as_deref(), replaces_id).await {
						Ok(id) => {
							replaces_id = id;
							last = Some(content);
						}
						Err(e) => log::warn!("notification failed: {e}"),
					}
				}
				closed_msg = closed.next().fuse() => {
					match closed_msg {
						Some(Ok(message)) => {
							let (closed_id, _reason): (u32, u32) =
								match message.body().deserialize() {
									Ok(ids) => ids,
									Err(e) => {
										log::warn!("unreadable NotificationClosed signal: {e}");
										continue;
									}
								};
							// The server closed the notification we hold: its id is dead,
							// the next one goes out new.
							if closed_id == replaces_id {
								replaces_id = 0;
							}
						}
						Some(Err(e)) => {
							log::warn!("watching for closed notifications failed: {e}");
						}
						None => break,
					}
				}
			}
		}
	})
	.detach();
}

/// Send one notification over the session bus and return its id, to replace it when the
/// next track starts.
async fn notify(
	connection: &Connection,
	content: &Content,
	art: Option<&[u8]>,
	replaces_id: u32,
) -> zbus::Result<u32> {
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

	let args = (
		"audious".to_string(),   // app name
		replaces_id,             // replaces the notification with this id
		String::new(),           // app icon
		content.summary.clone(), // summary
		content.body.clone(),    // body
		Vec::<String>::new(),    // actions
		hints,                   // hints
		-1i32,                   // expire: never, like Audacious' notification
	);
	let reply = connection
		.call_method(
			Some(DESTINATION),
			OBJECT_PATH,
			Some(INTERFACE),
			"Notify",
			&args,
		)
		.await?;
	let (id,): (u32,) = reply.body().deserialize()?;
	Ok(id)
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
	fn closed_rule_watches_the_servers_close_signal() {
		// The fix for notifications vanishing after they expire hinges on this rule:
		// a typo here means the close signals never arrive and the bug returns.
		let rule: OwnedMatchRule = CLOSED_RULE.try_into().expect("the rule is well-formed");
		let rule = rule.inner();
		assert_eq!(
			rule.member().map(|m| m.as_str()),
			Some("NotificationClosed")
		);
		assert_eq!(rule.interface().map(|i| i.as_str()), Some(INTERFACE));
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
