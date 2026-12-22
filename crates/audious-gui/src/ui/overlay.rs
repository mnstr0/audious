//! The layer above the workspace that shows dialogs and notifications.
//!
//! The workspace owns one [`Overlay`] and draws it last, so it sits on top of everything.
//! Code anywhere that has the window can then call `window.open_dialog(...)` or
//! `window.push_notification(...)` through the [`WindowExt`] trait, which finds the window's
//! overlay in a small app-wide registry.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
	AnchoredPositionMode, Animation, AnimationExt, AnyElement, App, BoxShadow, Context, Entity,
	FocusHandle, FontWeight, Global, Hsla, InteractiveElement, IntoElement, MouseButton,
	ParentElement, Pixels, Render, ScrollHandle, StatefulInteractiveElement, Styled, WeakEntity,
	Window, WindowId, actions, anchored, div, hsla, point, prelude::FluentBuilder, px, relative,
	rems,
};

use super::button::Button;
use super::dialog::{CloseHandler, Dialog};
use super::keys::bind;
use super::notification::{Notification, NotificationKind, NotificationQueue};
use super::rems_from_px;
use super::spotlight::{SPOTLIGHT_DURATION, SPOTLIGHT_PADDING, spotlight_opacity, target_bounds};
use super::{ActiveTheme, IconName, Scrollbar, Theme, h_flex, v_flex};

/// Space between a dialog's edge and its contents, in pixels. The dialog's scrollbar sits in
/// the right-hand strip of it.
const DIALOG_PADDING: f32 = 16.0;
/// The height of a dialog title's line, in rems: GPUI's default line height (1.618 times the
/// font size) for the title's 1 rem text. A note beside the title uses it too, to line up.
const TITLE_LINE_HEIGHT: f32 = 1.618;
/// A dialog never gets wider than this share of the window, however magnified the interface.
const MAX_DIALOG_WIDTH_SHARE: f32 = 0.95;

/// The room a dialog `width` pixels wide has for its contents, for contents that arrange
/// themselves by it. Less than usual in a narrow window. Both are in pixels at normal size.
pub fn dialog_content_width(width: f32, window: &Window) -> f32 {
	let unit = rems_from_px(1.).to_pixels(window.rem_size());
	let widest = window.viewport_size().width * MAX_DIALOG_WIDTH_SHARE / unit;
	// 2 for the border.
	width.min(widest) - 2. * DIALOG_PADDING - 2.
}

/// Set when a dialog is about to be opened by a mouse click on a menu entry. Opening a dialog
/// reads and clears it: a dialog opened by mouse waits for Tab before the keyboard drives it.
#[derive(Default)]
struct OpenedByMouse(bool);

impl Global for OpenedByMouse {}

/// Note that the next dialog to open was asked for with the mouse.
pub fn mark_opened_by_mouse(cx: &mut App) {
	cx.set_global(OpenedByMouse(true));
}

/// Forget [`mark_opened_by_mouse`] (the entry clicked did not open a dialog after all).
pub fn clear_opened_by_mouse(cx: &mut App) {
	cx.set_global(OpenedByMouse(false));
}

actions!(audious_ui, [CloseDialog, FocusNext, FocusPrevious]);

/// The key context that is active while a dialog has keyboard focus. Named after the app so it
/// can't clash with another library's "Dialog" bindings.
const DIALOG_CONTEXT: &str = "AudiousDialog";

/// Space between the notifications and the window's right edge, and between them and the
/// top bars (see [`Overlay::notification_top`]).
const NOTIFICATION_MARGIN: f32 = 16.0;
/// Width of a notification, where the window has room for it.
const NOTIFICATION_WIDTH: f32 = 340.0;

/// Like [`DIALOG_CONTEXT`], but off while a text box in the dialog has the keyboard, so letter
/// keys still type there.
const DIALOG_NOT_TYPING: &str = "AudiousDialog && !AudiousInput";

/// Binds Esc to close the open dialog, and Tab / Shift+Tab, W/S and ↑/↓ to move between its
/// controls. W/S and the arrows also work before any control has focus (a dialog opened with
/// the mouse), so they are a way into the dialog, and they don't reach the playlist behind
/// it. Call once at startup.
pub fn init(cx: &mut App) {
	cx.bind_keys([
		bind("escape", CloseDialog, Some(DIALOG_CONTEXT)),
		bind("tab", FocusNext, Some(DIALOG_CONTEXT)),
		bind("shift-tab", FocusPrevious, Some(DIALOG_CONTEXT)),
		bind("w", FocusPrevious, Some(DIALOG_NOT_TYPING)),
		bind("up", FocusPrevious, Some(DIALOG_NOT_TYPING)),
		bind("s", FocusNext, Some(DIALOG_NOT_TYPING)),
		bind("down", FocusNext, Some(DIALOG_NOT_TYPING)),
	]);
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
	/// The control being pointed out (see [`super::spotlight`]), if any.
	spotlight: Option<&'static str>,
	/// Counts spotlights shown. Each one gets a new animation id, so asking again while the
	/// ring is still showing starts its animation over.
	spotlights_shown: usize,
	/// Scroll position of the open dialog's contents, for its scrollbar. Replaced for each new
	/// dialog, so it opens scrolled to the top.
	body_scroll: ScrollHandle,
	/// Whether the dialog's scrollbar thumb is being dragged (see [`Scrollbar::new`]).
	body_dragging: Rc<Cell<bool>>,
	/// How far down the window's top bars reach (window buttons, toolbar); notifications
	/// start below them so they never cover those controls. Measured by whoever draws the
	/// bars, through the handle from [`Self::notification_top`].
	notification_top: Rc<Cell<Pixels>>,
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
			spotlight: None,
			spotlights_shown: 0,
			body_scroll: ScrollHandle::new(),
			body_dragging: Rc::new(Cell::new(false)),
			notification_top: Rc::new(Cell::new(px(0.))),
		}
	}

	/// A shared handle for telling the overlay how far down the window's top bars reach.
	/// Setting it moves the notifications below them; leave it at zero to use the very top.
	pub fn notification_top(&self) -> Rc<Cell<Pixels>> {
		self.notification_top.clone()
	}

	/// Point out the control marked `spotlight_anchor(name)` with a glowing ring for a moment.
	fn spotlight(&mut self, name: &'static str, cx: &mut Context<Self>) {
		self.spotlight = Some(name);
		self.spotlights_shown += 1;
		let shown = self.spotlights_shown;
		// Clear it once the animation is over, unless a newer spotlight has started since.
		cx.spawn(async move |this, cx| {
			cx.background_executor().timer(SPOTLIGHT_DURATION).await;
			let _ = this.update(cx, |overlay, cx| {
				if overlay.spotlights_shown == shown {
					overlay.spotlight = None;
					cx.notify();
				}
			});
		})
		.detach();
		cx.notify();
	}

	/// The glowing ring around the spotlit control, placed in window coordinates. It has no
	/// hitbox (no id, nothing listening), so clicks pass straight through it.
	///
	/// Returns an `AnyElement` (a boxed element of any kind) rather than `impl IntoElement`, so
	/// the result doesn't keep `cx` borrowed and `render` can go on using it.
	fn render_spotlight(&self, name: &str, theme: &Theme, cx: &App) -> Option<AnyElement> {
		let bounds = target_bounds(name, cx)?;
		let padding = px(SPOTLIGHT_PADDING);
		let color = theme.primary;
		Some(
			anchored()
				.position(point(bounds.origin.x - padding, bounds.origin.y - padding))
				.position_mode(AnchoredPositionMode::Window)
				.child(
					div()
						.w(bounds.size.width + padding * 2.)
						.h(bounds.size.height + padding * 2.)
						.border_2()
						.border_color(color)
						.rounded_md()
						.shadow(vec![BoxShadow {
							color: color.opacity(0.6),
							offset: point(px(0.), px(0.)),
							blur_radius: px(10.),
							spread_radius: px(1.),
							inset: false,
						}])
						.with_animation(
							("spotlight", self.spotlights_shown),
							Animation::new(SPOTLIGHT_DURATION),
							|ring, progress| ring.opacity(spotlight_opacity(progress)),
						),
				)
				.into_any_element(),
		)
	}

	/// Show a dialog, replacing any that is open.
	fn open_dialog(&mut self, build: BuildDialog, window: &mut Window, cx: &mut Context<Self>) {
		self.close_dialog(window, cx);
		self.restore_focus = window.focused(cx);
		self.dialog = Some(build);
		self.body_scroll = ScrollHandle::new();
		window.focus(&self.focus, cx);
		// The dialog's controls only exist once it has been drawn, so wait two frames, then move
		// focus to the first one. If the dialog put focus somewhere itself (a text box) or the
		// user already clicked elsewhere, leave it alone.
		// Not done when the dialog was opened with the mouse: then Tab starts the navigation.
		let by_mouse = std::mem::take(&mut cx.default_global::<OpenedByMouse>().0);
		let dialog_focus = self.focus.clone();
		if !by_mouse {
			window.on_next_frame(move |window, _| {
				window.refresh();
				window.on_next_frame(move |window, cx| {
					if dialog_focus.is_focused(window) {
						window.focus_next(cx);
					}
				});
			});
		}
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
			window.focus(&previous, cx);
		}
		cx.notify();
	}

	/// Show a notification and remove it again after its lifetime. Returns its id.
	fn push_notification(&mut self, note: Notification, cx: &mut Context<Self>) -> u64 {
		let lifetime = note.lifetime();
		let id = self.notifications.push(note);
		self.dismiss_after(id, lifetime, cx);
		cx.notify();
		id
	}

	/// Show `note` in place of the notification `old` (or as a new one if `old` is gone),
	/// then remove it after its lifetime. Returns its id.
	fn replace_notification(
		&mut self,
		old: u64,
		note: Notification,
		cx: &mut Context<Self>,
	) -> u64 {
		let lifetime = note.lifetime();
		let id = self.notifications.replace(old, note);
		self.dismiss_after(id, lifetime, cx);
		cx.notify();
		id
	}

	/// Remove notification `id` after `lifetime`; with `None` it stays until replaced or closed.
	fn dismiss_after(&self, id: u64, lifetime: Option<Duration>, cx: &mut Context<Self>) {
		let Some(lifetime) = lifetime else {
			return;
		};
		// `spawn` runs this in the background without blocking the UI; `this` is a weak handle,
		// so a closed window doesn't keep the overlay alive just for a timer.
		cx.spawn(async move |this, cx| {
			cx.background_executor().timer(lifetime).await;
			let _ = this.update(cx, |overlay, cx| overlay.dismiss(id, cx));
		})
		.detach();
	}

	/// Change notification `id`'s text in place. Returns false if it is no longer shown.
	fn update_notification(&mut self, id: u64, note: Notification, cx: &mut Context<Self>) -> bool {
		let updated = self.notifications.update(id, note);
		if updated {
			cx.notify();
		}
		updated
	}

	/// Remove one notification (its timer ran out, or its × was clicked).
	fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
		if self.notifications.dismiss(id) {
			cx.notify();
		}
	}

	/// The dimmed backdrop and the dialog box. `window_width` caps the dialog's width, so a
	/// wide one still fits the window when the interface is magnified.
	fn render_dialog(
		&self,
		dialog: Dialog,
		window_width: Pixels,
		theme: &Theme,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let widest = window_width * MAX_DIALOG_WIDTH_SHARE;
		let max_width = dialog.max_width.map_or(widest, |width| width.min(widest));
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
					// Controls that are tab stops (see `setting.rs`) receive the focus.
					.on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
					.on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
					// A click inside the dialog must not reach the backdrop and close it.
					.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
					.when_some(dialog.width, |d, w| d.w(w))
					.max_w(max_width)
					.max_h(relative(0.9))
					.overflow_hidden()
					.gap_3()
					.p(rems_from_px(DIALOG_PADDING))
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
								h_flex()
									.gap_2()
									.items_center()
									.child(
										div()
											.text_base()
											.font_weight(FontWeight::SEMIBOLD)
											.children(dialog.title),
									)
									.children(dialog.title_note.map(|note| {
										// GPUI can't line up the text of two boxes by their
										// baselines, so the note gets the title's line height
										// (GPUI's default, 1.618 times the title's 1 rem) and
										// both are centred: the smaller letters then sit on
										// the title's line instead of below it.
										div()
											.text_sm()
											.line_height(rems(TITLE_LINE_HEIGHT))
											.italic()
											.text_color(theme.muted_foreground)
											.child(note)
									})),
							)
							.child(
								Button::new("dialog-close")
									.icon(IconName::Close)
									.ghost()
									.xsmall()
									.tooltip_for_action("Close", &CloseDialog, DIALOG_CONTEXT)
									.on_click(cx.listener(|this, _, window, cx| {
										this.close_dialog(window, cx)
									})),
							),
					)
					// The content starts at its full height, so the dialog grows to fit it. Only
					// when that is taller than the dialog may be (90% of the window) does it
					// shrink and scroll, with the player's scrollbar, while the title row stays
					// put.
					.child(
						v_flex()
							.relative()
							.flex_shrink_1()
							.min_h_0()
							// Reach into the dialog's right padding, so the scrollbar sits there
							// instead of over the content; the content keeps its place.
							.mr(rems_from_px(-DIALOG_PADDING))
							.child(
								v_flex()
									.id("dialog-body")
									.flex_shrink_1()
									.min_h_0()
									.overflow_y_scroll()
									.track_scroll(&self.body_scroll)
									.pr(rems_from_px(DIALOG_PADDING))
									.children(dialog.children),
							)
							.child(Scrollbar::for_scroll_handle(
								"dialog-scrollbar",
								&self.body_scroll,
								&self.body_dragging,
							)),
					),
			)
	}

	/// The notification stack in the top-right corner, below the top bars, newest at the bottom.
	/// It spans the window between its margins, so that in a narrow window the notifications
	/// shrink to fit instead of running off the left edge.
	fn render_notifications(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
		v_flex()
			.absolute()
			.top(self.notification_top.get())
			.mt(rems_from_px(NOTIFICATION_MARGIN))
			.left(rems_from_px(NOTIFICATION_MARGIN))
			.right(rems_from_px(NOTIFICATION_MARGIN))
			.items_end()
			.gap_2()
			.children(self.notifications.items().iter().map(|(id, note)| {
				let id = *id;
				h_flex()
					.id(("notification", id as usize))
					.w_full()
					.max_w(rems_from_px(NOTIFICATION_WIDTH))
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
					// A dot in the kind's color (blue info, green success, ...).
					.child(
						div()
							.mt(rems_from_px(6.))
							.flex_shrink_0()
							.size(rems_from_px(8.))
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

/// The accent color for a kind of notification.
fn kind_color(kind: NotificationKind, theme: &Theme) -> gpui::Hsla {
	match kind {
		NotificationKind::Info => theme.primary,
		NotificationKind::Success => theme.success,
		NotificationKind::Warning => theme.warning,
		NotificationKind::Error => theme.danger,
		NotificationKind::Busy => theme.muted_foreground,
	}
}

impl Render for Overlay {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let dialog = self.dialog.clone().map(|build| {
			let dialog = Dialog {
				body_scroll: self.body_scroll.clone(),
				..Dialog::new()
			};
			build(dialog, window, cx)
		});
		self.on_close = dialog.as_ref().and_then(|d| d.on_close.clone());
		let spotlight = self
			.spotlight
			.and_then(|name| self.render_spotlight(name, &theme, cx));
		let showing =
			dialog.is_some() || !self.notifications.items().is_empty() || spotlight.is_some();
		div()
			// GPUI places absolute children relative to their direct parent, so the overlay must
			// cover the whole window itself for the backdrop and the notification corner to have
			// a size. A plain div has no hitbox, so this doesn't block clicks; only the dialog's
			// backdrop and the notifications do. With nothing to show, it takes no space at all.
			.when(showing, |d| d.absolute().top_0().left_0().size_full())
			.when_some(dialog, |d, dialog| {
				d.child(self.render_dialog(dialog, window.viewport_size().width, &theme, cx))
			})
			// After the dialog, so the ring shows above its dimmed backdrop.
			.children(spotlight)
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

	/// Show a notification in the top-right corner. Returns its id (for
	/// [`Self::replace_notification`]), or `None` if the window has no overlay.
	fn push_notification(&mut self, note: Notification, cx: &mut App) -> Option<u64>;

	/// Show `note` in place of the notification `old` (typically a
	/// [`Notification::busy`] one), keeping its spot in the stack. If `old` is `None` or no
	/// longer on screen, `note` is shown as a new notification.
	fn replace_notification(&mut self, old: Option<u64>, note: Notification, cx: &mut App);

	/// Change the text of notification `id` (typically a [`Notification::busy`] one showing
	/// progress) without moving it. Returns false if it is no longer on screen.
	fn update_notification(&mut self, id: u64, note: Notification, cx: &mut App) -> bool;

	/// Remove notification `id` now, e.g. a busy one whose work finished with nothing to report.
	fn dismiss_notification(&mut self, id: u64, cx: &mut App);

	/// Point out the control marked with `spotlight_anchor(name)` by drawing a glowing ring
	/// around it for a moment, above any open dialog.
	fn spotlight(&mut self, name: &'static str, cx: &mut App);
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

	fn push_notification(&mut self, note: Notification, cx: &mut App) -> Option<u64> {
		match overlay_for(self, cx) {
			Some(overlay) => {
				Some(overlay.update(cx, |overlay, cx| overlay.push_notification(note, cx)))
			}
			None => {
				log::warn!("no overlay registered for this window: {}", note.message);
				None
			}
		}
	}

	fn replace_notification(&mut self, old: Option<u64>, note: Notification, cx: &mut App) {
		let Some(old) = old else {
			self.push_notification(note, cx);
			return;
		};
		match overlay_for(self, cx) {
			Some(overlay) => {
				overlay.update(cx, |overlay, cx| {
					overlay.replace_notification(old, note, cx)
				});
			}
			None => log::warn!("no overlay registered for this window: {}", note.message),
		}
	}

	fn update_notification(&mut self, id: u64, note: Notification, cx: &mut App) -> bool {
		match overlay_for(self, cx) {
			Some(overlay) => {
				overlay.update(cx, |overlay, cx| overlay.update_notification(id, note, cx))
			}
			None => false,
		}
	}

	fn dismiss_notification(&mut self, id: u64, cx: &mut App) {
		if let Some(overlay) = overlay_for(self, cx) {
			overlay.update(cx, |overlay, cx| overlay.dismiss(id, cx));
		}
	}

	fn spotlight(&mut self, name: &'static str, cx: &mut App) {
		match overlay_for(self, cx) {
			Some(overlay) => overlay.update(cx, |overlay, cx| overlay.spotlight(name, cx)),
			None => log::warn!("no overlay registered for this window; spotlight not shown"),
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
	fn solid_removes_transparency_and_keeps_the_color() {
		let see_through = hsla(0.6, 0.2, 0.9, 0.4);
		assert_eq!(solid(see_through), hsla(0.6, 0.2, 0.9, 1.0));
	}
}
