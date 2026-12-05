//! The layer above the workspace that shows dialogs and notifications.
//!
//! The workspace owns one [`Overlay`] and draws it last, so it sits on top of everything.
//! Code anywhere that has the window can then call `window.open_dialog(...)` or
//! `window.push_notification(...)` through the [`WindowExt`] trait, which finds the window's
//! overlay in a small app-wide registry.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
	App, Context, Entity, FocusHandle, FontWeight, Global, Hsla, InteractiveElement, IntoElement,
	KeyBinding, MouseButton, ParentElement, Render, StatefulInteractiveElement, Styled, WeakEntity,
	Window, WindowId, actions, div, hsla, prelude::FluentBuilder, px, relative,
};

use super::button::Button;
use super::dialog::{CloseHandler, Dialog};
use super::notification::{Notification, NotificationKind, NotificationQueue};
use super::{ActiveTheme, IconName, Theme, h_flex, v_flex};

actions!(audios_ui, [CloseDialog]);

/// The key context that is active while a dialog has keyboard focus. Named after the app so it
/// can't clash with another library's "Dialog" bindings.
const DIALOG_CONTEXT: &str = "AudiosDialog";

/// Space between the notifications and the window's top and right edges.
const NOTIFICATION_MARGIN: f32 = 16.0;
/// Width of a notification.
const NOTIFICATION_WIDTH: f32 = 340.0;

/// Binds Esc to close the open dialog. Call once at startup.
pub fn init(cx: &mut App) {
	cx.bind_keys([KeyBinding::new("escape", CloseDialog, Some(DIALOG_CONTEXT))]);
}

/// Builds a dialog's contents. Called every time the dialog is drawn, so what it shows stays
/// up to date (e.g. the list of music folders after one is added).
type BuildDialog = Rc<dyn Fn(Dialog, &mut Window, &mut App) -> Dialog>;

/// The dialog (at most one) and notifications shown over the workspace.
pub struct Overlay {
	dialog: Option<BuildDialog>,
	/// The open dialog's close handler, from the last time it was drawn.
	on_close: Option<CloseHandler>,
	/// What had keyboard focus before the dialog opened, to give it back afterwards.
	restore_focus: Option<FocusHandle>,
	/// Keyboard focus for the dialog, so Esc reaches it.
	focus: FocusHandle,
	notifications: NotificationQueue,
}

impl Overlay {
	/// An empty overlay.
	pub fn new(cx: &mut Context<Self>) -> Self {
		Self {
			dialog: None,
			on_close: None,
			restore_focus: None,
			focus: cx.focus_handle(),
			notifications: NotificationQueue::default(),
		}
	}

	/// Show a dialog, replacing any that is open.
	fn open_dialog(&mut self, build: BuildDialog, window: &mut Window, cx: &mut Context<Self>) {
		self.close_dialog(window, cx);
		self.restore_focus = window.focused(cx);
		self.dialog = Some(build);
		window.focus(&self.focus);
		cx.notify();
	}

	/// Close the open dialog, if any: run its close handler and give focus back.
	pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.dialog.take().is_none() {
			return;
		}
		if let Some(on_close) = self.on_close.take() {
			on_close(window, cx);
		}
		if let Some(previous) = self.restore_focus.take() {
			window.focus(&previous);
		}
		cx.notify();
	}

	/// Show a notification and remove it again after its lifetime.
	fn push_notification(&mut self, note: Notification, cx: &mut Context<Self>) {
		let lifetime = note.lifetime();
		let id = self.notifications.push(note);
		// `spawn` runs this in the background without blocking the UI; `this` is a weak handle,
		// so a closed window doesn't keep the overlay alive just for a timer.
		cx.spawn(async move |this, cx| {
			cx.background_executor().timer(lifetime).await;
			let _ = this.update(cx, |overlay, cx| overlay.dismiss(id, cx));
		})
		.detach();
		cx.notify();
	}

	/// Remove one notification (its timer ran out, or its × was clicked).
	fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
		if self.notifications.dismiss(id) {
			cx.notify();
		}
	}

	/// The dimmed backdrop and the dialog box.
	fn render_dialog(
		&self,
		dialog: Dialog,
		theme: &Theme,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		div()
			.id("dialog-backdrop")
			.absolute()
			.top_0()
			.left_0()
			.size_full()
			// Block the mouse from reaching the workspace underneath.
			.occlude()
			.bg(hsla(0., 0., 0., 0.45))
			.flex()
			.flex_col()
			.items_center()
			.justify_center()
			.on_mouse_down(
				MouseButton::Left,
				cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
			)
			.child(
				v_flex()
					.id("dialog")
					.key_context(DIALOG_CONTEXT)
					.track_focus(&self.focus)
					.on_action(cx.listener(|this, _: &CloseDialog, window, cx| {
						this.close_dialog(window, cx)
					}))
					// A click inside the dialog must not reach the backdrop and close it.
					.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
					.when_some(dialog.width, |d, w| d.w(w))
					.when_some(dialog.max_width, |d, w| d.max_w(w))
					.max_h(relative(0.9))
					.overflow_hidden()
					.gap_3()
					.p_4()
					// Solid even in see-through (blurred) themes, so the window underneath
					// doesn't show through the text.
					.bg(solid(theme.background))
					.border_1()
					.border_color(theme.border)
					.rounded_lg()
					.shadow_xl()
					.child(
						h_flex()
							.justify_between()
							.gap_2()
							.child(
								div()
									.text_base()
									.font_weight(FontWeight::SEMIBOLD)
									.children(dialog.title),
							)
							.child(
								Button::new("dialog-close")
									.icon(IconName::Close)
									.ghost()
									.xsmall()
									.tooltip("Close (Esc)")
									.on_click(cx.listener(|this, _, window, cx| {
										this.close_dialog(window, cx)
									})),
							),
					)
					// The content starts at its full height, so the dialog grows to fit it. Only
					// when that is taller than the dialog may be (90% of the window) does it
					// shrink and scroll, while the title row stays put.
					.child(
						v_flex()
							.id("dialog-body")
							.w_full()
							.flex_shrink()
							.min_h_0()
							.overflow_y_scroll()
							.children(dialog.children),
					),
			)
	}

	/// The notification stack in the top-right corner, newest at the bottom.
	fn render_notifications(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
		v_flex()
			.absolute()
			.top(px(NOTIFICATION_MARGIN))
			.right(px(NOTIFICATION_MARGIN))
			.w(px(NOTIFICATION_WIDTH))
			.gap_2()
			.children(self.notifications.items().iter().map(|(id, note)| {
				let id = *id;
				h_flex()
					.id(("notification", id as usize))
					.occlude()
					.items_start()
					.gap_2()
					.p_3()
					.bg(theme.popover)
					.text_color(theme.popover_foreground)
					.text_sm()
					.border_1()
					.border_color(theme.border)
					.rounded_lg()
					.shadow_lg()
					// A dot in the kind's colour (blue info, green success, ...).
					.child(
						div()
							.mt(px(6.))
							.flex_shrink_0()
							.size(px(8.))
							.rounded_full()
							.bg(kind_color(note.kind, theme)),
					)
					.child(div().flex_1().min_w_0().child(note.message.clone()))
					.child(
						Button::new(("dismiss-notification", id as usize))
							.icon(IconName::Close)
							.ghost()
							.xsmall()
							.on_click(cx.listener(move |this, _, _, cx| this.dismiss(id, cx))),
					)
			}))
	}
}

/// The accent colour for a kind of notification.
fn kind_color(kind: NotificationKind, theme: &Theme) -> gpui::Hsla {
	match kind {
		NotificationKind::Info => theme.primary,
		NotificationKind::Success => theme.success,
		NotificationKind::Warning => theme.warning,
		NotificationKind::Error => theme.danger,
	}
}

impl Render for Overlay {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let dialog = self
			.dialog
			.clone()
			.map(|build| build(Dialog::new(), window, cx));
		self.on_close = dialog.as_ref().and_then(|d| d.on_close.clone());
		let showing = dialog.is_some() || !self.notifications.items().is_empty();
		div()
			// GPUI places absolute children relative to their direct parent, so the overlay must
			// cover the whole window itself for the backdrop and the notification corner to have
			// a size. A plain div has no hitbox, so this doesn't block clicks; only the dialog's
			// backdrop and the notifications do. With nothing to show, it takes no space at all.
			.when(showing, |d| d.absolute().top_0().left_0().size_full())
			.when_some(dialog, |d, dialog| {
				d.child(self.render_dialog(dialog, &theme, cx))
			})
			.when(!self.notifications.items().is_empty(), |d| {
				d.child(self.render_notifications(&theme, cx))
			})
	}
}

/// Which overlay belongs to which window. A *global* is a value the app keeps once, readable
/// from anywhere that has the app.
#[derive(Default)]
struct Overlays(HashMap<WindowId, WeakEntity<Overlay>>);

impl Global for Overlays {}

/// Tell the registry that `overlay` shows the dialogs and notifications for `window`.
pub fn register(window: &Window, overlay: &Entity<Overlay>, cx: &mut App) {
	let id = window.window_handle().window_id();
	cx.default_global::<Overlays>()
		.0
		.insert(id, overlay.downgrade());
}

/// The overlay for `window`, if one was registered and still exists.
fn overlay_for(window: &Window, cx: &App) -> Option<Entity<Overlay>> {
	let id = window.window_handle().window_id();
	cx.try_global::<Overlays>()?.0.get(&id)?.upgrade()
}

/// Lets code with a window open dialogs and show notifications.
pub trait WindowExt {
	/// Show a dialog built by `build`, replacing any open one. `build` runs every time the
	/// dialog is drawn.
	fn open_dialog(
		&mut self,
		cx: &mut App,
		build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
	);

	/// Show a notification in the top-right corner.
	fn push_notification(&mut self, note: Notification, cx: &mut App);
}

impl WindowExt for Window {
	fn open_dialog(
		&mut self,
		cx: &mut App,
		build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
	) {
		match overlay_for(self, cx) {
			Some(overlay) => overlay.update(cx, |overlay, cx| {
				overlay.open_dialog(Rc::new(build), self, cx)
			}),
			None => log::warn!("no overlay registered for this window; dialog not shown"),
		}
	}

	fn push_notification(&mut self, note: Notification, cx: &mut App) {
		match overlay_for(self, cx) {
			Some(overlay) => overlay.update(cx, |overlay, cx| overlay.push_notification(note, cx)),
			None => log::warn!("no overlay registered for this window: {}", note.message),
		}
	}
}

/// `color` with any transparency removed. Blurred themes use see-through backgrounds so the
/// desktop shows through the window; a dialog must hide what's underneath it instead.
fn solid(color: Hsla) -> Hsla {
	Hsla { a: 1.0, ..color }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn solid_removes_transparency_and_keeps_the_colour() {
		let see_through = hsla(0.6, 0.2, 0.9, 0.4);
		assert_eq!(solid(see_through), hsla(0.6, 0.2, 0.9, 1.0));
	}
}
