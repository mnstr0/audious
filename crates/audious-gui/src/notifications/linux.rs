//! Track notifications on Linux: the freedesktop `org.freedesktop.Notifications` interface on
//! the session bus. See `notifications.rs` for when they are shown.
//!
//! Mirrors Audacious' notify plugin. The summary line is the track title, the body is the
//! artist over the album and the cover joins them through the `image-path` hint: the
//! same cached cover file the desktop's media controls get from `mpris.rs`.
//!
//! We deliberately never *replace* a notification (`replaces_id`): replacing one the server
//! has already taken off the screen is silently swallowed (KDE Plasma does this on purpose
//! since 6.4), and the server doesn't always tell us when it has done so (Do Not Disturb,
//! full-screen apps, a restarted plasmashell). Guessing wrong once left every later
//! notification swallowed. A fresh notification per track needs no guessing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use futures::{Stream, StreamExt, future};
use zbus::connection::Builder;
use zbus::{Connection, Message, MessageStream, OwnedVariant, Variant};

use super::{Button, Click, Content};

/// How the server names a notification it has shown.
pub type Id = u32;

/// The notification server's D-Bus destination, object path and interface.
const DESTINATION: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";

/// The D-Bus match rule for the server's `ActionInvoked` signal: it fires when the
/// user clicks one of the notification's buttons.
const ACTION_RULE: &str =
	"type='signal',interface='org.freedesktop.Notifications',member='ActionInvoked'";

/// The connection to the desktop's notification server.
pub struct Notifier {
	connection: Connection,
}

/// Connect to the notification server. Also returns the clicks on notification buttons, as
/// they happen.
pub async fn connect() -> anyhow::Result<(Notifier, impl Stream<Item = Click> + Unpin)> {
	let connection = Builder::session().build().await?;
	// The server announces every button click on a notification with `ActionInvoked`; that is
	// how the Skip and Pause buttons reach the player.
	let clicks = MessageStream::for_match_rule(ACTION_RULE, &connection, None)
		.await
		.context("cannot watch for clicked buttons")?
		.filter_map(|message| future::ready(read_click(message)));
	Ok((Notifier { connection }, clicks))
}

/// The click an `ActionInvoked` signal reports, or `None` if it isn't one of our buttons or
/// can't be read (which is logged).
fn read_click(message: zbus::Result<Message>) -> Option<Click> {
	let message = message
		.inspect_err(|e| log::warn!("watching for clicked buttons failed: {e}"))
		.ok()?;
	let (id, key): (u32, String) = message
		.body()
		.deserialize()
		.inspect_err(|e| log::warn!("unreadable ActionInvoked signal: {e}"))
		.ok()?;
	Some(Click {
		id,
		button: Button::from_key(&key)?,
	})
}

/// The cover file to hand to the server: the cached one itself, which it only reads.
pub fn cover_to_send(cover: PathBuf) -> Option<PathBuf> {
	Some(cover)
}

impl Notifier {
	/// Send one new notification and return its id, so it can be closed when the next track
	/// starts and its button clicks recognised.
	pub async fn show(&self, content: &Content, art: Option<&Path>) -> anyhow::Result<Id> {
		let reply = self
			.connection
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
	pub async fn close(&self, id: Id) -> anyhow::Result<()> {
		self.connection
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
}

/// The notification body: the artist on the first line and the album under it, like
/// Audacious. Missing pieces are left out; a track with neither gets an empty body.
fn body_text(content: &Content) -> String {
	match (content.artist.as_deref(), content.album.as_deref()) {
		(Some(artist), Some(album)) => format!("{artist}\n{album}"),
		(Some(artist), None) => artist.to_string(),
		(None, Some(album)) => album.to_string(),
		(None, None) => String::new(),
	}
}

/// The notification's buttons, as the freedesktop `actions` parameter wants them:
/// alternating action key and label, in the order they appear. A click comes back as an
/// `ActionInvoked` signal carrying the key, which [`read_click`] reads.
fn actions() -> Vec<String> {
	Button::ALL
		.iter()
		.flat_map(|button| [button.key().to_string(), button.label().to_string()])
		.collect()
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
		"audious".to_string(), // app name
		0,                     // replaces_id: none, always a new notification
		String::new(),         // app icon
		content.title.clone(), // summary
		body_text(content),    // body
		actions(),             // buttons: Skip and Pause, like Audacious'
		hints,                 // hints
		-1i32,                 // expire: the server's default timeout
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	use zbus::OwnedMatchRule;

	#[test]
	fn body_lists_artist_then_album() {
		let body = |artist: Option<&str>, album: Option<&str>| {
			body_text(&Content {
				title: "Title".to_string(),
				artist: artist.map(str::to_string),
				album: album.map(str::to_string),
				path: None,
			})
		};
		assert_eq!(body(Some("Artist"), Some("Album")), "Artist\nAlbum");
		assert_eq!(body(Some("Artist"), None), "Artist");
		assert_eq!(body(None, Some("Album")), "Album");
		assert_eq!(body(None, None), "");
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
		// keys must stay in step with what `Button::from_key` reads.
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
			title: "Title".to_string(),
			artist: Some("Artist".to_string()),
			album: None,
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
