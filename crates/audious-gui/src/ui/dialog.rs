//! The description of a popup dialog: its title, width and contents.
//!
//! A [`Dialog`] only describes what to show; [`super::overlay`] draws it centred over the
//! window with a dimmed background, and closes it on Esc, a click outside, or its × button.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement, Pixels, ScrollHandle, SharedString, Window};

/// What runs when a dialog closes.
pub type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A dialog's title, size and contents. Built with chained calls:
///
/// ```ignore
/// window.open_dialog(cx, |dialog, _, cx| {
/// dialog.title("About Audious").w(px(520.)).child(body(cx))
/// });
/// ```
#[derive(Default)]
pub struct Dialog {
	pub(super) title: Option<SharedString>,
	/// A short aside shown in italics after the title, e.g. how to say it.
	pub(super) title_note: Option<SharedString>,
	pub(super) width: Option<Pixels>,
	pub(super) max_width: Option<Pixels>,
	pub(super) children: Vec<AnyElement>,
	pub(super) on_close: Option<CloseHandler>,
	/// The scroll position of the dialog's contents; set by the overlay that draws it.
	pub(super) body_scroll: ScrollHandle,
}

impl Dialog {
	/// An empty dialog.
	pub fn new() -> Self {
		Self::default()
	}

	/// The scrolling area the dialog's contents sit in. Contents that the keyboard can move
	/// through use it to scroll what gets focus into view.
	pub fn body_scroll(&self) -> ScrollHandle {
		self.body_scroll.clone()
	}

	/// The heading at the top.
	pub fn title(mut self, title: impl Into<SharedString>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// A short aside shown in smaller, muted italics to the right of the title.
	pub fn title_note(mut self, note: impl Into<SharedString>) -> Self {
		self.title_note = Some(note.into());
		self
	}

	/// The dialog's width.
	pub fn w(mut self, width: Pixels) -> Self {
		self.width = Some(width);
		self
	}

	/// The widest the dialog may get.
	pub fn max_w(mut self, width: Pixels) -> Self {
		self.max_width = Some(width);
		self
	}

	/// Add content below the title.
	pub fn child(mut self, child: impl IntoElement) -> Self {
		self.children.push(child.into_any_element());
		self
	}

	/// Run `handler` when the dialog closes, however it is closed.
	pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		self.on_close = Some(Rc::new(handler));
		self
	}
}
