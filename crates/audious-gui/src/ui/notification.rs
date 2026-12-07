//! Short messages that pop up in the corner and disappear by themselves ("Added 3 tracks").
//!
//! Show one with `window.push_notification(Notification::info("..."), cx)`; see
//! [`super::overlay`] for where they are drawn.

use std::time::Duration;

use gpui::SharedString;

/// How serious a notification is; decides its colour and how long it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationKind {
	Info,
	Success,
	Warning,
	Error,
}

/// One message to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
	pub kind: NotificationKind,
	pub message: SharedString,
}

impl Notification {
	fn new(kind: NotificationKind, message: impl Into<SharedString>) -> Self {
		Self {
			kind,
			message: message.into(),
		}
	}

	/// Neutral news, e.g. "Added 3 tracks".
	pub fn info(message: impl Into<SharedString>) -> Self {
		Self::new(NotificationKind::Info, message)
	}

	/// Something worked, e.g. "Exclusive output: USB DAC".
	pub fn success(message: impl Into<SharedString>) -> Self {
		Self::new(NotificationKind::Success, message)
	}

	/// Worth noticing, e.g. "No playable audio files found".
	pub fn warning(message: impl Into<SharedString>) -> Self {
		Self::new(NotificationKind::Warning, message)
	}

	/// Something failed, e.g. "Audio device is busy".
	pub fn error(message: impl Into<SharedString>) -> Self {
		Self::new(NotificationKind::Error, message)
	}

	/// How long it stays on screen. Problems stay longer, so there is time to read them.
	pub fn lifetime(&self) -> Duration {
		match self.kind {
			NotificationKind::Info | NotificationKind::Success => Duration::from_secs(4),
			NotificationKind::Warning | NotificationKind::Error => Duration::from_secs(8),
		}
	}
}

/// At most this many notifications are shown at once; a new one pushes out the oldest.
const MAX_VISIBLE: usize = 4;

/// The notifications on screen, oldest first, each with an id so its timer can remove it.
#[derive(Debug, Default)]
pub struct NotificationQueue {
	next_id: u64,
	items: Vec<(u64, Notification)>,
}

impl NotificationQueue {
	/// Add a notification and return its id. Drops the oldest if there are too many.
	pub fn push(&mut self, note: Notification) -> u64 {
		let id = self.next_id;
		self.next_id += 1;
		self.items.push((id, note));
		if self.items.len() > MAX_VISIBLE {
			self.items.remove(0);
		}
		id
	}

	/// Remove the notification with this id. Returns false if it was already gone.
	pub fn dismiss(&mut self, id: u64) -> bool {
		let before = self.items.len();
		self.items.retain(|(item_id, _)| *item_id != id);
		self.items.len() != before
	}

	/// The notifications on screen, oldest first.
	pub fn items(&self) -> &[(u64, Notification)] {
		&self.items
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ids_are_unique_and_dismiss_removes_one() {
		let mut queue = NotificationQueue::default();
		let a = queue.push(Notification::info("a"));
		let b = queue.push(Notification::info("b"));
		assert_ne!(a, b);
		assert!(queue.dismiss(a));
		assert_eq!(queue.items().len(), 1);
		assert_eq!(queue.items()[0].1.message.as_ref(), "b");
	}

	#[test]
	fn dismissing_twice_reports_it_was_gone() {
		let mut queue = NotificationQueue::default();
		let a = queue.push(Notification::info("a"));
		assert!(queue.dismiss(a));
		assert!(!queue.dismiss(a));
	}

	#[test]
	fn too_many_pushes_out_the_oldest() {
		let mut queue = NotificationQueue::default();
		for i in 0..MAX_VISIBLE + 2 {
			queue.push(Notification::info(format!("{i}")));
		}
		assert_eq!(queue.items().len(), MAX_VISIBLE);
		assert_eq!(queue.items()[0].1.message.as_ref(), "2");
	}

	#[test]
	fn problems_stay_longer() {
		assert!(Notification::error("x").lifetime() > Notification::info("x").lifetime());
		assert_eq!(
			Notification::warning("x").lifetime(),
			Notification::error("x").lifetime()
		);
	}
}
