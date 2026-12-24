//! Track notifications on Windows ("toasts"). See `notifications.rs` for when they are shown.
//!
//! - **Whose they are**: Windows files notifications under an app id. An installed app gets one
//!   from its installer. Audious has no installer, so [`register`] writes the id and the name to
//!   show with it to the current user's part of the registry (Windows' settings database).
//! - **What they look like** is described in XML, built in [`describe`].
//! - **Button clicks** come back on a thread of Windows' own, and go through a channel.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use audious_library::export::file_url;
use futures::Stream;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
	ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
};
use windows::core::{HSTRING, IInspectable, Interface, h};

use super::{Button, Click, Content};
use crate::quiet_command::quiet_command;
use crate::{APP_ID, APP_NAME};

/// How we name a notification: a number that goes up by one each time.
pub type Id = u64;

/// The connection to Windows' notifications.
pub struct Notifier {
	notifier: ToastNotifier,
	clicks: UnboundedSender<Click>,
	/// The id for the next notification. `Cell` lets it change through a shared reference.
	next_id: Cell<Id>,
	/// The notification on screen, kept so it can be taken down.
	shown: Cell<Option<(Id, ToastNotification)>>,
}

/// Get ready to show notifications. Also returns the clicks on their buttons, as they happen.
pub async fn connect() -> anyhow::Result<(Notifier, impl Stream<Item = Click> + Unpin)> {
	register();
	// Left over if Audious crashed last time; their buttons belong to a track long gone.
	clear();
	let (click_tx, clicks) = unbounded();
	let notifier = Notifier {
		notifier: ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?,
		clicks: click_tx,
		next_id: Cell::new(1),
		shown: Cell::new(None),
	};
	Ok((notifier, clicks))
}

/// Tell Windows the name to show for our app id. Without it, it shows no notifications of ours.
fn register() {
	let key = format!(r"HKCU\Software\Classes\AppUserModelId\{APP_ID}");
	let result = quiet_command("reg")
		.args([
			"add",
			&key,
			"/v",
			"DisplayName",
			"/t",
			"REG_SZ",
			"/d",
			APP_NAME,
			"/f",
		])
		.output();
	match result {
		Ok(output) if output.status.success() => {}
		Ok(output) => log::warn!(
			"registering for notifications failed: {}",
			String::from_utf8_lossy(&output.stderr).trim()
		),
		Err(e) => log::warn!("registering for notifications failed: {e}"),
	}
}

/// Take all our notifications out of Windows' notification centre.
pub fn clear() {
	let cleared = ToastNotificationManager::History()
		.and_then(|history| history.ClearWithId(&HSTRING::from(APP_ID)));
	if let Err(e) = cleared {
		// Also the answer when there has never been one.
		log::debug!("clearing old notifications: {e}");
	}
}

/// The cover file to hand to Windows: the cached one itself, which it only reads.
pub fn cover_to_send(cover: PathBuf) -> Option<PathBuf> {
	Some(cover)
}

impl Notifier {
	/// Show one new notification and return its id.
	pub async fn show(&self, content: &Content, art: Option<&Path>) -> anyhow::Result<Id> {
		let id = self.next_id.get();
		self.next_id.set(id + 1);
		let toast = ToastNotification::CreateToastNotification(&describe(content, art)?)?;
		// The handler outlives this function, so it gets its own handle to the channel.
		let clicks = self.clicks.clone();
		toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
			move |_, args| {
				let args: ToastActivatedEventArgs = args.ok()?.cast()?;
				// A click on the notification itself, not on a button, carries no key.
				if let Some(button) = Button::from_key(&args.Arguments()?.to_string()) {
					// Fails only while the app is closing.
					let _ = clicks.unbounded_send(Click { id, button });
				}
				Ok(())
			},
		))?;
		self.notifier.Show(&toast)?;
		self.shown.set(Some((id, toast)));
		Ok(id)
	}

	/// Take the notification with this `id` off the screen and out of the notification centre.
	pub async fn close(&self, id: Id) -> anyhow::Result<()> {
		if let Some((shown, toast)) = self.shown.take()
			&& shown == id
		{
			self.notifier.Hide(&toast)?;
		}
		Ok(())
	}
}

/// The notification as Windows wants it described: up to three lines of text, the cover beside
/// them, the buttons, and no sound (it would play over the music).
fn describe(content: &Content, art: Option<&Path>) -> windows::core::Result<XmlDocument> {
	let document = XmlDocument::new()?;
	let toast = document.CreateElement(h!("toast"))?;
	document.AppendChild(&toast)?;

	let visual = document.CreateElement(h!("visual"))?;
	toast.AppendChild(&visual)?;
	let binding = document.CreateElement(h!("binding"))?;
	binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;
	visual.AppendChild(&binding)?;
	let lines = [
		Some(&content.title),
		content.artist.as_ref(),
		content.album.as_ref(),
	];
	for line in lines.into_iter().flatten() {
		let text = document.CreateElement(h!("text"))?;
		text.SetInnerText(&HSTRING::from(line))?;
		binding.AppendChild(&text)?;
	}
	if let Some(art) = art {
		let image = document.CreateElement(h!("image"))?;
		image.SetAttribute(h!("placement"), h!("appLogoOverride"))?;
		image.SetAttribute(h!("src"), &HSTRING::from(file_url(art)))?;
		binding.AppendChild(&image)?;
	}

	let actions = document.CreateElement(h!("actions"))?;
	toast.AppendChild(&actions)?;
	for button in Button::ALL {
		let action = document.CreateElement(h!("action"))?;
		action.SetAttribute(h!("content"), &HSTRING::from(button.label()))?;
		action.SetAttribute(h!("arguments"), &HSTRING::from(button.key()))?;
		actions.AppendChild(&action)?;
	}

	let audio = document.CreateElement(h!("audio"))?;
	audio.SetAttribute(h!("silent"), h!("true"))?;
	toast.AppendChild(&audio)?;
	Ok(document)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Special characters in a title must not break the XML, and missing lines are left out.
	#[test]
	fn describes_a_track_with_awkward_characters() {
		let content = Content {
			title: "Rock & Roll <Live>".into(),
			artist: Some("Artist".into()),
			album: None,
			path: None,
		};
		let xml = describe(&content, Some(Path::new(r"C:\covers\a.jpg")))
			.and_then(|document| document.GetXml())
			.expect("a valid document")
			.to_string();
		assert!(xml.contains("Rock &amp; Roll &lt;Live&gt;"), "{xml}");
		assert_eq!(xml.matches("<text").count(), 2, "{xml}");
		assert!(xml.contains("file:///C:/covers/a.jpg"), "{xml}");
		for button in Button::ALL {
			assert!(xml.contains(button.key()), "{xml}");
		}
	}
}
