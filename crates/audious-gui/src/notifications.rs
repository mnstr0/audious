//! Desktop notifications when a track starts or changes (Linux).
//!
//! Mirrors Audacious' notify plugin: the freedesktop `org.freedesktop.Notifications`
//! interface on the session bus. The summary line is the track title, the body is the
//! artist over the album. Each notification replaces the previous one (`replaces_id`),
//! so skipping quickly through tracks updates one popup instead of stacking popups.
//!
//! macOS has no D-Bus, so `main.rs` only compiles this module on Linux.

use std::collections::HashMap;

use futures::StreamExt;
use futures::channel::mpsc::unbounded;
use gpui::{App, Entity};
use zbus::connection::Builder;
use zbus::{Connection, OwnedVariant, Variant};

use crate::state::AppState;

/// The notification server's D-Bus destination, object path and interface.
const DESTINATION: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";

/// What a notification shows, captured from the state on each change.
#[derive(Clone, PartialEq)]
struct Content {
	summary: String,
	body: String,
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

	cx.spawn(async move |_cx| {
		let connection = match Builder::session().build().await {
			Ok(connection) => connection,
			Err(e) => {
				log::warn!("desktop notifications unavailable: {e}");
				return;
			}
		};
		let mut last: Option<Content> = None;
		// The id of the notification we sent last, so the next track replaces it
		// instead of adding another popup.
		let mut replaces_id = 0;
		while let Some(content) = content_rx.next().await {
			// Only the newest content matters.
			let mut content = content;
			while let Ok(newer) = content_rx.try_recv() {
				content = newer;
			}
			// The same track again (a pause, a seek, a restart) is not a change.
			if Some(&content) == last.as_ref() {
				continue;
			}
			match notify(&connection, &content, replaces_id).await {
				Ok(id) => {
					replaces_id = id;
					last = Some(content);
				}
				Err(e) => log::warn!("notification failed: {e}"),
			}
		}
	})
	.detach();
}

/// Send one notification over the session bus and return its id, to replace it when
/// the next track starts.
async fn notify(connection: &Connection, content: &Content, replaces_id: u32) -> zbus::Result<u32> {
	let mut hints = HashMap::new();
	// The desktop entry tells the server which application to show; low urgency keeps
	// the notification out of the way, like Audacious.
	hints.insert(
		"desktop-entry".to_string(),
		OwnedVariant::try_from(Variant::from("audious"))
			.expect("a string variant is always ownable"),
	);
	hints.insert("urgency".to_string(), OwnedVariant::from(0u8));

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

// This whole module is Linux-only (D-Bus notifications), so its tests only run there.
#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn body_lists_artist_then_album() {
		assert_eq!(body_text(Some("Artist"), Some("Album")), "Artist\nAlbum");
		assert_eq!(body_text(Some("Artist"), None), "Artist");
		assert_eq!(body_text(None, Some("Album")), "Album");
		assert_eq!(body_text(None, None), "");
	}
}
