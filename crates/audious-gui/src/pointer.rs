//! Hiding the mouse pointer while it sits still over the visualizer or the miniplayer.
//!
//! GPUI can hide the pointer "until the mouse moves", but only does so by itself, when keys are
//! pressed. Its platform object (the part that talks to the desktop) offers the same thing to
//! anyone who holds it, so `main` hands it over here before the app starts.

use std::rc::Rc;

use gpui::{App, CursorHideMode, Global, Platform};

/// The platform object, kept where every view can reach it. `Rc` is a pointer that several
/// owners can share; the app itself holds the other one.
struct PlatformHandle(Rc<dyn Platform>);

impl Global for PlatformHandle {}

/// Keep `platform` for [`hide_until_moved`], and stop GPUI from hiding the pointer on every key
/// press and shortcut: only this module decides that.
pub fn init(platform: Rc<dyn Platform>, cx: &mut App) {
	cx.set_cursor_hide_mode(CursorHideMode::Never);
	cx.set_global(PlatformHandle(platform));
}

/// Hide the pointer until the mouse moves. Does nothing if it is hidden already, so it can be
/// called on every redraw.
pub fn hide_until_moved(cx: &App) {
	if let Some(platform) = cx.try_global::<PlatformHandle>() {
		platform.0.hide_cursor_until_mouse_moves();
	}
}
