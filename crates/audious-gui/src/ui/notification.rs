//! Short messages that pop up in the corner and disappear by themselves ("Added 3 tracks").
//!
//! Show one with `window.push_notification(Notification::info("..."), cx)`; see
//! [`super::overlay`] for where they are drawn.
//!
//! For work that takes a while, show a [`Notification::busy`] one first. It stays until
//! `window.replace_notification(id, result, cx)` swaps it for the result.

use std::time::Duration;

use gpui::SharedString;

/// How serious a notification is; decides its colour and how long it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationKind {
	Info,
	Success,
	Warning,
	Error,
	/// Something is still being worked on ("Importing playlists…"). Stays until replaced.
	Busy,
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

	/// Work in progress, e.g. "Importing playlists…". It has no timer: replace it with the
	/// result when the work is done (see `WindowExt::replace_notification`).
	pub fn busy(message: impl Into<SharedString>) -> Self {
		Self::new(NotificationKind::Busy, message)
	}

	/// How long it stays on screen. Problems stay longer, so there is time to read them.
	/// `None` for busy notifications, which stay until replaced (or closed with their ×).
	pub fn lifetime(&self) -> Option<Duration> {
		match self.kind {
			NotificationKind::Info | NotificationKind::Success => Some(Duration::from_secs(4)),
			NotificationKind::Warning | NotificationKind::Error => Some(Duration::from_secs(8)),
			NotificationKind::Busy => None,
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

	/// Put `note` where the notification `old` is, under a new id (so a timer started for
	/// `old` can't remove it), and return that id. If `old` is gone (closed, or pushed out by
	/// newer ones), `note` is added at the end like [`Self::push`].
	pub fn replace(&mut self, old: u64, note: Notification) -> u64 {
		let Some(index) = self.items.iter().position(|(id, _)| *id == old) else {
			return self.push(note);
		};
		let id = self.next_id;
		self.next_id += 1;
		self.items[index] = (id, note);
		id
	}

	/// Change the notification `id` to `note` in place, keeping its id and its spot. Returns
	/// false (and shows nothing) if it is gone: closed, or pushed out by newer ones.
	pub fn update(&mut self, id: u64, note: Notification) -> bool {
		match self.items.iter_mut().find(|(item_id, _)| *item_id == id) {
			Some((_, item)) => {
				*item = note;
				true
			}
			None => false,
		}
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

/// What to do with the window's notifications after a progress line changed.
#[derive(Debug, PartialEq)]
pub enum ProgressAction {
	/// Nothing to do.
	None,
	/// Show this text as a new busy notification; pass its id to [`ProgressNotice::shown`].
	Show(String),
	/// Change the busy notification `id` to this text. If it is gone (its × was clicked), pass
	/// that to [`ProgressNotice::closed`].
	Update(u64, String),
	/// The work is done: remove the busy notification `id`.
	Dismiss(u64),
}

/// Keeps one busy notification in step with a progress line that keeps changing
/// ("Scanning… 500 files"), such as the library scan's.
///
/// Feed it the latest text with [`Self::next`] and do what it returns. If the user closes the
/// notification, it stays closed until the work is done (the text goes back to `None`).
#[derive(Debug, Default)]
pub struct ProgressNotice {
	/// The text last seen; `None` while there is no work in progress.
	text: Option<String>,
	/// The notification showing it, if one is on screen.
	id: Option<u64>,
	/// The user closed the notification during this piece of work.
	closed: bool,
}

impl ProgressNotice {
	/// Take the latest progress text and say what to do with the notifications.
	pub fn next(&mut self, text: Option<String>) -> ProgressAction {
		if text == self.text {
			return ProgressAction::None;
		}
		self.text = text.clone();
		match (text, self.id) {
			// The work finished: take the notification away and be ready for the next time.
			(None, id) => {
				self.id = None;
				self.closed = false;
				id.map_or(ProgressAction::None, ProgressAction::Dismiss)
			}
			(Some(text), Some(id)) => ProgressAction::Update(id, text),
			(Some(_), None) if self.closed => ProgressAction::None,
			(Some(text), None) => ProgressAction::Show(text),
		}
	}

	/// The notification asked for with [`ProgressAction::Show`] got this id (`None` if the
	/// window couldn't show it).
	pub fn shown(&mut self, id: Option<u64>) {
		self.id = id;
	}

	/// The notification was gone when it was updated: the user closed it.
	pub fn closed(&mut self) {
		self.id = None;
		self.closed = true;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn updating_keeps_the_id_and_fails_once_closed() {
		let mut queue = NotificationQueue::default();
		let busy = queue.push(Notification::busy("Scanning… 10 files"));
		assert!(queue.update(busy, Notification::busy("Scanning… 20 files")));
		assert_eq!(
			queue.items()[0],
			(busy, Notification::busy("Scanning… 20 files"))
		);
		queue.dismiss(busy);
		assert!(!queue.update(busy, Notification::busy("Scanning… 30 files")));
		assert!(queue.items().is_empty(), "a closed one doesn't come back");
	}

	#[test]
	fn progress_shows_updates_then_goes_away() {
		let mut notice = ProgressNotice::default();
		assert_eq!(notice.next(None), ProgressAction::None, "nothing running");
		assert_eq!(
			notice.next(Some("Scanning… 10 files".into())),
			ProgressAction::Show("Scanning… 10 files".into())
		);
		notice.shown(Some(7));
		assert_eq!(
			notice.next(Some("Scanning… 10 files".into())),
			ProgressAction::None,
			"same text, nothing to redraw"
		);
		assert_eq!(
			notice.next(Some("Scanning… 20 files".into())),
			ProgressAction::Update(7, "Scanning… 20 files".into())
		);
		assert_eq!(notice.next(None), ProgressAction::Dismiss(7));
		assert_eq!(notice.next(None), ProgressAction::None);
	}

	#[test]
	fn closed_progress_stays_closed_until_the_work_ends() {
		let mut notice = ProgressNotice::default();
		notice.next(Some("Scanning… 10 files".into()));
		notice.shown(Some(1));
		notice.next(Some("Scanning… 20 files".into()));
		// The update found the notification gone: its × was clicked.
		notice.closed();
		assert_eq!(
			notice.next(Some("Scanning… 30 files".into())),
			ProgressAction::None
		);
		assert_eq!(
			notice.next(None),
			ProgressAction::None,
			"nothing left to remove"
		);
		// The next scan shows again.
		assert_eq!(
			notice.next(Some("Scanning… 5 files".into())),
			ProgressAction::Show("Scanning… 5 files".into())
		);
	}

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
	fn replacing_keeps_the_place_and_gives_a_new_id() {
		let mut queue = NotificationQueue::default();
		let busy = queue.push(Notification::busy("Importing…"));
		queue.push(Notification::info("later"));
		let done = queue.replace(busy, Notification::success("Imported"));
		assert_ne!(
			done, busy,
			"a timer for the old id mustn't remove the result"
		);
		assert!(!queue.dismiss(busy));
		assert_eq!(queue.items()[0], (done, Notification::success("Imported")));
		assert_eq!(queue.items().len(), 2);
	}

	#[test]
	fn replacing_a_closed_notification_adds_the_result() {
		let mut queue = NotificationQueue::default();
		let busy = queue.push(Notification::busy("Importing…"));
		queue.push(Notification::info("other"));
		queue.dismiss(busy);
		let done = queue.replace(busy, Notification::success("Imported"));
		assert_eq!(queue.items()[1], (done, Notification::success("Imported")));
	}

	#[test]
	fn busy_notifications_stay_until_replaced() {
		assert_eq!(Notification::busy("x").lifetime(), None);
		assert!(Notification::info("x").lifetime().is_some());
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
