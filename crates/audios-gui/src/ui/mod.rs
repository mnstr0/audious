//! Our widget kit: the buttons, menus, inputs and other pieces the views are built from.
//!
//! Every view imports widgets from here (`crate::ui::...`), never from a UI library directly.
//! All of them are our own code in this folder, built only on GPUI itself, so the app doesn't
//! depend on any third-party widget library.

pub mod assets;
pub mod button;
mod dialog;
mod flex;
mod icon;
pub mod menu;
pub mod notification;
pub mod overlay;
pub mod setting;
pub mod slider;
mod switch;
mod tabs;
mod text_edit;
pub mod text_input;
mod theme;
mod title_bar;
pub mod tooltip;

/// Give keyboard focus to `handle`.
///
/// Temporary: gpui-kit's engine wants `cx` here; official gpui's `focus` takes only the window.
/// Keeping it in one place means one line to change when we switch.
pub(crate) fn focus(handle: &gpui::FocusHandle, window: &mut gpui::Window, cx: &mut gpui::App) {
	window.focus(handle, cx);
}

/// Set up our widgets (key bindings). Call once at startup, after `gpui::init`.
pub fn init(cx: &mut gpui::App) {
	overlay::init(cx);
	menu::init(cx);
	text_input::init(cx);
}

// Our own widgets.
pub use flex::{h_flex, v_flex};
pub use icon::{Icon, IconName};
pub use overlay::{Overlay, WindowExt};
pub use tabs::{Tab, TabBar};
pub use theme::{ActiveTheme, Theme};
pub use title_bar::TitleBar;
pub use tooltip::Tooltip;
