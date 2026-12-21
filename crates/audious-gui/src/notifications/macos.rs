//! Track notifications on macOS: Apple's UserNotifications framework, the one every Mac app
//! uses for its banners. See `notifications.rs` for when they are shown.
//!
//! - **Permission**: macOS asks the user the first time Audious has something to show. The
//!   answer can be changed in System Settings → Notifications, so it is checked every time.
//! - **Only from `Audious.app`**: macOS files notifications under the app's bundle id. A bare
//!   program (`cargo run`) has none, and Apple's framework would crash it, so [`connect`]
//!   checks first.
//! - **The cover** is an attachment. macOS *moves* the file it is given into its own storage,
//!   so it gets a copy (see [`cover_to_send`]), never the picture in our cover cache. It takes
//!   JPEG, PNG and GIF; a cover in another format is left out.
//! - **Button clicks** come back through a *delegate*: an object of ours that macOS calls when
//!   something happens to a notification (see [`Delegate`]).
//!
//! Apple's frameworks are written in Objective-C, whose promises Rust can't check, so a few
//! spots here are `unsafe`. Each says why it is sound.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow, bail};
use audious_library::paths;
use block2::{DynBlock, RcBlock};
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::{Stream, StreamExt};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSSet, NSString, NSURL};
use objc2_user_notifications::{
	UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
	UNNotificationActionOptions, UNNotificationAttachment, UNNotificationCategory,
	UNNotificationCategoryOptions, UNNotificationPresentationOptions, UNNotificationRequest,
	UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use super::{Button, Click, Content};

/// How we name a notification to macOS.
pub type Id = String;

/// The name of the set of buttons (a "category" to macOS) that track notifications carry.
const CATEGORY: &str = "track";

define_class!(
	/// Hears from macOS about our notifications, and passes button clicks on.
	// SAFETY: NSObject has no rules for classes built on it, and Delegate doesn't implement
	// Drop.
	#[unsafe(super(NSObject))]
	#[name = "AudiousNotificationDelegate"]
	#[ivars = UnboundedSender<Click>]
	struct Delegate;

	// SAFETY: NSObjectProtocol has no rules of its own to follow.
	unsafe impl NSObjectProtocol for Delegate {}

	// SAFETY: both methods have the arguments Apple documents for them, and call the
	// completion handler exactly once, as it requires. macOS may call them on any thread; the
	// only thing they use, the channel's sender, allows that.
	unsafe impl UNUserNotificationCenterDelegate for Delegate {
		/// A notification is about to appear while Audious is the app in front. macOS would
		/// hide it, but `notifications.rs` has already decided it should be seen (say, the
		/// window is minimised).
		#[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
		fn will_present(
			&self,
			_center: &UNUserNotificationCenter,
			_notification: &UNNotification,
			answer: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
		) {
			answer.call((UNNotificationPresentationOptions::Banner
				| UNNotificationPresentationOptions::List,));
		}

		/// The user clicked a notification or one of its buttons. (For a click on the
		/// notification itself, macOS brings Audious to the front without our help.)
		#[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
		fn did_receive(
			&self,
			_center: &UNUserNotificationCenter,
			response: &UNNotificationResponse,
			done: &DynBlock<dyn Fn()>,
		) {
			if let Some(button) = Button::from_key(&response.actionIdentifier().to_string()) {
				let id = response.notification().request().identifier().to_string();
				// Fails only while the app is closing, when a click no longer matters.
				let _ = self.ivars().unbounded_send(Click { id, button });
			}
			done.call(());
		}
	}
);

impl Delegate {
	fn new(clicks: UnboundedSender<Click>) -> Retained<Self> {
		let this = Self::alloc().set_ivars(clicks);
		// SAFETY: this is NSObject's plain `init`, which takes nothing and always succeeds.
		unsafe { msg_send![super(this), init] }
	}
}

/// The connection to macOS's notification centre.
pub struct Notifier {
	center: Retained<UNUserNotificationCenter>,
	/// Kept because the notification centre doesn't keep its delegate alive itself.
	_delegate: Retained<Delegate>,
	/// How many notifications we have shown, to give each its own id.
	count: Cell<u64>,
}

/// macOS's notification centre, or `None` when this program isn't inside an app bundle:
/// asking for it then would crash.
fn notification_center() -> Option<Retained<UNUserNotificationCenter>> {
	NSBundle::mainBundle().bundleIdentifier()?;
	Some(UNUserNotificationCenter::currentNotificationCenter())
}

/// Get ready to show notifications. Also returns the clicks on their buttons, as they happen.
pub async fn connect() -> anyhow::Result<(Notifier, impl Stream<Item = Click> + Unpin)> {
	let center = notification_center()
		.context("macOS only allows them from Audious.app (scripts/bundle-macos.sh builds it)")?;
	// Left over if Audious crashed last time; their buttons belong to a track long gone.
	center.removeAllDeliveredNotifications();

	let (click_tx, clicks) = unbounded();
	let delegate = Delegate::new(click_tx);
	center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
	center.setNotificationCategories(&NSSet::from_retained_slice(&[track_category()]));

	let notifier = Notifier {
		center,
		_delegate: delegate,
		count: Cell::new(0),
	};
	Ok((notifier, clicks))
}

/// Take all our notifications out of the notification centre.
pub fn clear() {
	if let Some(center) = notification_center() {
		center.removeAllDeliveredNotifications();
	}
}

/// The Skip and Pause buttons. They work in the background: a click doesn't bring the Audious
/// window to the front.
fn track_category() -> Retained<UNNotificationCategory> {
	let buttons = Button::ALL.map(|button| {
		UNNotificationAction::actionWithIdentifier_title_options(
			&NSString::from_str(button.key()),
			&NSString::from_str(button.label()),
			UNNotificationActionOptions::empty(),
		)
	});
	UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
		&NSString::from_str(CATEGORY),
		&NSArray::from_retained_slice(&buttons),
		&NSArray::new(),
		UNNotificationCategoryOptions::empty(),
	)
}

/// The cover file to hand to macOS: a copy of `cover`, because macOS moves the file away. No
/// cover (after logging why) if it can't be copied.
pub fn cover_to_send(cover: PathBuf) -> Option<PathBuf> {
	copy_cover(&cover, &paths::cache_dir())
		.inspect_err(|e| log::warn!("copying the cover for a notification: {e}"))
		.ok()
}

/// Copy `cover` into `dir` as `notification-cover`, keeping its extension: macOS goes by it to
/// tell what kind of picture it is. Replaces the last copy, if macOS left it there.
fn copy_cover(cover: &Path, dir: &Path) -> std::io::Result<PathBuf> {
	let mut copy = dir.join("notification-cover");
	if let Some(extension) = cover.extension() {
		copy.set_extension(extension);
	}
	std::fs::copy(cover, &copy)?;
	Ok(copy)
}

impl Notifier {
	/// Show one new notification and return its id, so it can be closed when the next track
	/// starts and its button clicks recognised.
	pub async fn show(&self, content: &Content, art: Option<&Path>) -> anyhow::Result<Id> {
		self.ask_permission().await?;
		self.count.set(self.count.get() + 1);
		let id = format!("track-{}", self.count.get());
		self.send(&id, content, art).await?;
		Ok(id)
	}

	/// Take the notification with this `id` off the screen and out of the notification centre.
	/// Closing one that is already gone is harmless.
	pub async fn close(&self, id: Id) -> anyhow::Result<()> {
		let ids = NSArray::from_retained_slice(&[NSString::from_str(&id)]);
		self.center
			.removeDeliveredNotificationsWithIdentifiers(&ids);
		Ok(())
	}

	/// Ask macOS whether we may show notifications. The first time, it asks the user and this
	/// waits for their answer; after that it answers at once.
	async fn ask_permission(&self) -> anyhow::Result<()> {
		let (answer_tx, mut answer) = unbounded();
		// macOS calls this block (Apple's name for a closure) on a thread of its own; the
		// channel carries the answer back here.
		let on_answer = RcBlock::new(move |granted: Bool, error: *mut NSError| {
			let _ = answer_tx.unbounded_send((granted.as_bool(), error_text(error)));
		});
		// Alerts only, no sound: it would play over the music.
		self.center
			.requestAuthorizationWithOptions_completionHandler(
				UNAuthorizationOptions::Alert,
				&on_answer,
			);
		drop(on_answer);
		match answer.next().await {
			Some((true, _)) => Ok(()),
			Some((false, reason)) => bail!(
				"not allowed in System Settings → Notifications ({})",
				reason.as_deref().unwrap_or("no reason given")
			),
			None => bail!("macOS didn't say whether notifications are allowed"),
		}
	}

	/// Hand the notification to macOS and wait until it has accepted it.
	async fn send(&self, id: &str, content: &Content, art: Option<&Path>) -> anyhow::Result<()> {
		let (result_tx, mut result) = unbounded();
		let on_result = RcBlock::new(move |error: *mut NSError| {
			let _ = result_tx.unbounded_send(error_text(error));
		});
		let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
			&NSString::from_str(id),
			&native_content(content, art),
			None, // no trigger: show it now
		);
		self.center
			.addNotificationRequest_withCompletionHandler(&request, Some(&on_result));
		drop(on_result);
		match result.next().await {
			Some(None) => Ok(()),
			Some(Some(error)) => Err(anyhow!(error)),
			None => bail!("macOS didn't answer"),
		}
	}
}

/// `content` in macOS's own layout: the title, the artist as the subtitle and the album under
/// it, with the cover beside them.
fn native_content(content: &Content, art: Option<&Path>) -> Retained<UNMutableNotificationContent> {
	let native = UNMutableNotificationContent::new();
	native.setTitle(&NSString::from_str(&content.title));
	if let Some(artist) = &content.artist {
		native.setSubtitle(&NSString::from_str(artist));
	}
	if let Some(album) = &content.album {
		native.setBody(&NSString::from_str(album));
	}
	native.setCategoryIdentifier(&NSString::from_str(CATEGORY));
	if let Some(attachment) = art.and_then(cover_attachment) {
		native.setAttachments(&NSArray::from_retained_slice(&[attachment]));
	}
	native
}

/// The cover as an attachment, or `None` if macOS can't use the picture (a WebP or BMP, say):
/// the notification is still worth showing without it.
fn cover_attachment(art: &Path) -> Option<Retained<UNNotificationAttachment>> {
	let url = NSURL::fileURLWithPath(&NSString::from_str(art.to_str()?));
	// SAFETY: the only unchecked argument is the options dictionary, and we pass none.
	let attachment = unsafe {
		UNNotificationAttachment::attachmentWithIdentifier_URL_options_error(
			&NSString::from_str("cover"),
			&url,
			None,
		)
	};
	attachment
		.inspect_err(|e| {
			log::info!("notification without cover: {}", e.localizedDescription());
		})
		.ok()
}

/// The message of an error macOS passed to a completion handler (null: no error).
fn error_text(error: *mut NSError) -> Option<String> {
	// SAFETY: macOS passes either null, which `as_ref` turns into `None`, or an error that
	// stays valid while the handler runs. The text is copied out before then.
	let error = unsafe { error.as_ref() }?;
	Some(error.localizedDescription().to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_cover_is_copied_so_the_cache_keeps_its_own() {
		let dir = std::env::temp_dir().join(format!("audious-notify-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("a temporary folder");
		let cover = dir.join("0123abcd.png");
		std::fs::write(&cover, b"picture").expect("a cover to copy");

		let copy = copy_cover(&cover, &dir).expect("the cover copies");
		assert_eq!(copy, dir.join("notification-cover.png"));
		// What macOS does with the file it is given.
		std::fs::remove_file(&copy).expect("the copy is there");
		assert_eq!(std::fs::read(&cover).expect("still cached"), b"picture");

		std::fs::remove_dir_all(&dir).expect("the folder goes away");
	}
}
