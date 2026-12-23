//! Our widget kit: the buttons, menus, inputs and other pieces the views are built from.
//!
//! Every view imports widgets from here (`crate::ui::...`), never from a UI library directly.
//! All of them are our own code in this folder, built only on GPUI itself, so the app doesn't
//! depend on any third-party widget library.

pub mod assets;
pub mod button;
mod dialog;
mod flex;
mod focus_line;
mod icon;
pub mod keys;
pub mod marquee;
pub mod menu;
pub mod notification;
pub mod overlay;
pub mod reveal;
mod scrollbar;
pub mod setting;
pub mod slider;
mod spotlight;
mod swatches;
mod switch;
mod tabs;
mod text_edit;
pub mod text_input;
mod theme;
mod title_bar;
pub mod tooltip;
mod units;
pub mod window_frame;

/// Set up our widgets (key bindings). Call once at startup, after `gpui::init`.
pub fn init(cx: &mut gpui::App) {
	overlay::init(cx);
	menu::init(cx);
	button::init(cx);
	setting::init(cx);
	text_input::init(cx);
}

// Our own widgets.
pub use flex::{h_flex, v_flex};
pub use focus_line::focus_line;
pub use icon::{Icon, IconName};
pub use overlay::{Overlay, WindowExt, dialog_content_width};
pub use scrollbar::Scrollbar;
pub use spotlight::spotlight_anchor;
pub use swatches::Swatches;
pub use switch::Switch;
pub use tabs::{Tab, TabBar, TabHover, TabMove};
// Drag helpers the tab bar shares with other draggable lists (the playlist rows).
pub(crate) use tabs::{DRAG_THRESHOLD, MAX_EDGE_SCROLL_STEP, edge_scroll_speed, scrolled_by};
pub use theme::{
	ActiveTheme, COLOR_KEYS, DEFAULT_DANGER, DEFAULT_SUCCESS, DEFAULT_WARNING, Theme, mix,
};
pub use title_bar::TitleBar;
pub use tooltip::Tooltip;
pub use units::{BASE_REM_PX, rems_from_px, scaled_px};
pub use window_frame::WindowFrame;
