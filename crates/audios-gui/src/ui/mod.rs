//! Our widget kit: the buttons, menus, inputs and other pieces the views are built from.
//!
//! Every view imports widgets from here (`crate::ui::...`), never from a UI library directly.
//! Today most of these are simply re-exported from Longbridge's `gpui-kit`. We are replacing
//! them one at a time with our own code in this folder, so the app can end up depending only
//! on Zed's official `gpui` crate. When a widget is replaced, only the line below changes and
//! the views keep compiling.

pub mod assets;
mod flex;
mod icon;
mod theme;

// Our own widgets.
pub use flex::{h_flex, v_flex};
pub use icon::{Icon, IconName};
pub use theme::{ActiveTheme, Theme};

// Widgets still borrowed from gpui-kit, to be replaced step by step.
// `Sizable` (`.small()`, `.xsmall()`) stays until Button and Input are ours, because it is the
// gpui-kit widgets that implement it.
pub use gpui::component::{
	Selectable, Sizable, TitleBar, WindowExt, button, input, menu, notification, setting, slider,
	tab, tooltip,
};
