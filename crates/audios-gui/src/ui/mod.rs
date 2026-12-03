//! Our widget kit: the buttons, menus, inputs and other pieces the views are built from.
//!
//! Every view imports widgets from here (`crate::ui::...`), never from a UI library directly.
//! Today some of these are still re-exported from Longbridge's `gpui-kit`. We are replacing
//! them one at a time with our own code in this folder, so the app can end up depending only
//! on Zed's official `gpui` crate. When a widget is replaced, only the lines below change and
//! the views keep compiling.

pub mod assets;
pub mod button;
mod dialog;
mod flex;
mod icon;
pub mod menu;
pub mod notification;
pub mod overlay;
pub mod slider;
mod tabs;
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
}

// Our own widgets.
pub use flex::{h_flex, v_flex};
pub use icon::{Icon, IconName};
pub use overlay::{Overlay, WindowExt};
pub use tabs::{Tab, TabBar};
pub use theme::{ActiveTheme, Theme};
pub use title_bar::TitleBar;
pub use tooltip::Tooltip;

// Widgets still borrowed from gpui-kit, to be replaced step by step.
// `Sizable` (`.small()`) stays until Input is ours, because it is gpui-kit's Input that
// implements it.
pub use gpui::component::{Sizable, input, setting};
