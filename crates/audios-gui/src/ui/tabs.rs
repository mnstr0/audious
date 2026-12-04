//! A strip of tabs, like the playlist tabs above the track list.
//!
//! ```ignore
//! TabBar::new("playlist-tabs")
//! .selected_index(active)
//! .children(names.iter().map(|name| Tab::new().label(name.clone())))
//! .on_click(|index, _window, cx| { /* switch to tab `index` */ })
//! .on_middle_click(|index, _window, cx| { /* close tab `index` */ })
//! .suffix(new_playlist_button)
//! ```

use std::rc::Rc;

use gpui::{
	AnyElement, App, ElementId, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement,
	RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div,
	prelude::FluentBuilder, px, transparent_black,
};

use super::{ActiveTheme, Theme, h_flex};

/// Height of a tab, in pixels.
const TAB_HEIGHT: f32 = 30.0;
/// Space left and right inside a tab, in pixels.
const TAB_PADDING_X: f32 = 12.0;

/// One tab: an optional element before the label (e.g. a "playing" marker), the label, and an
/// optional element after it (e.g. a close button).
#[derive(Default)]
pub struct Tab {
	label: Option<SharedString>,
	prefix: Option<AnyElement>,
	suffix: Option<AnyElement>,
}

impl Tab {
	/// An empty tab.
	pub fn new() -> Self {
		Self::default()
	}

	/// The tab's text.
	pub fn label(mut self, label: impl Into<SharedString>) -> Self {
		self.label = Some(label.into());
		self
	}

	/// Something drawn before the label.
	pub fn prefix(mut self, prefix: impl IntoElement) -> Self {
		self.prefix = Some(prefix.into_any_element());
		self
	}

	/// Something drawn after the label.
	pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
		self.suffix = Some(suffix.into_any_element());
		self
	}
}

/// What runs when a tab is clicked; it gets the tab's position (0 = first).
///
/// `Rc` (reference counting) lets every tab share the one handler: each tab holds a cheap
/// pointer to it instead of its own copy.
type TabClickHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// A row of tabs with an optional element at the end (e.g. a "new tab" button). When the tabs
/// don't fit, they scroll sideways.
#[derive(IntoElement)]
pub struct TabBar {
	id: ElementId,
	tabs: Vec<Tab>,
	selected: Option<usize>,
	on_click: Option<TabClickHandler>,
	on_middle_click: Option<TabClickHandler>,
	suffix: Option<AnyElement>,
}

impl TabBar {
	/// An empty tab bar. `id` must be unique among its siblings.
	pub fn new(id: impl Into<ElementId>) -> Self {
		Self {
			id: id.into(),
			tabs: Vec::new(),
			selected: None,
			on_click: None,
			on_middle_click: None,
			suffix: None,
		}
	}

	/// Which tab is drawn as selected (0 = first).
	pub fn selected_index(mut self, index: usize) -> Self {
		self.selected = Some(index);
		self
	}

	/// The tabs, in order.
	pub fn children(mut self, tabs: impl IntoIterator<Item = Tab>) -> Self {
		self.tabs.extend(tabs);
		self
	}

	/// Run `handler` with a tab's position when it is clicked.
	pub fn on_click(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
		self.on_click = Some(Rc::new(handler));
		self
	}

	/// Run `handler` with a tab's position when it is clicked with the middle mouse button
	/// (the wheel). Browsers and editors use this to close a tab.
	pub fn on_middle_click(
		mut self,
		handler: impl Fn(&usize, &mut Window, &mut App) + 'static,
	) -> Self {
		self.on_middle_click = Some(Rc::new(handler));
		self
	}

	/// Something drawn after the tabs, outside the scrolling area.
	pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
		self.suffix = Some(suffix.into_any_element());
		self
	}
}

/// The colours of one tab.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TabColors {
	bg: Hsla,
	fg: Hsla,
	/// Colour of the thin lines on the tab's left and right edges.
	edge: Hsla,
}

/// A selected tab is filled and outlined so it joins the content below; the others are
/// see-through with dimmer text.
fn tab_colors(selected: bool, theme: &Theme) -> TabColors {
	if selected {
		TabColors {
			bg: theme.tab_active,
			fg: theme.foreground,
			edge: theme.border,
		}
	} else {
		TabColors {
			bg: transparent_black(),
			fg: theme.muted_foreground,
			edge: transparent_black(),
		}
	}
}

impl RenderOnce for TabBar {
	fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
		let theme = cx.theme();
		let (bar_bg, border, hover_fg) = (theme.tab_bar, theme.border, theme.foreground);
		let has_suffix = self.suffix.is_some();

		let tabs: Vec<_> = self
			.tabs
			.into_iter()
			.enumerate()
			.map(|(index, tab)| {
				let selected = self.selected == Some(index);
				let colors = tab_colors(selected, cx.theme());
				let on_click = self.on_click.clone();
				let on_middle_click = self.on_middle_click.clone();
				h_flex()
					.id(("tab", index))
					.flex_shrink_0()
					.h(px(TAB_HEIGHT))
					.px(px(TAB_PADDING_X))
					.gap_1()
					.text_sm()
					.whitespace_nowrap()
					.bg(colors.bg)
					.text_color(colors.fg)
					.border_l_1()
					.border_r_1()
					.border_color(colors.edge)
					.when(!selected, |t| t.hover(|s| s.text_color(hover_fg)))
					.when_some(on_click, |t, handler| {
						t.on_click(move |_, window, cx| handler(&index, window, cx))
					})
					// GPUI's `on_click` only reacts to the left button, so the middle button
					// gets its own listener. It fires on release, like a normal click.
					.when_some(on_middle_click, |t, handler| {
						t.on_mouse_up(MouseButton::Middle, move |_, window, cx| {
							handler(&index, window, cx)
						})
					})
					.children(tab.prefix)
					.children(tab.label)
					.children(tab.suffix)
			})
			.collect();

		h_flex()
			.id(self.id)
			.relative()
			.bg(bar_bg)
			// The line along the bottom. It is drawn first, so the selected tab paints over it
			// and looks joined to the content below.
			.child(
				div()
					.absolute()
					.left_0()
					.bottom_0()
					.size_full()
					.border_b_1()
					.border_color(border),
			)
			.child(
				h_flex()
					.id("tabs")
					.flex_1()
					.min_w_0()
					.overflow_x_scroll()
					.children(tabs)
					// A little room between the last tab and the suffix.
					.when(has_suffix, |d| d.child(div().w_3().flex_shrink_0())),
			)
			.children(self.suffix)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn theme() -> Theme {
		Theme::from_zed_colors(true, |_| None)
	}

	#[test]
	fn selected_tab_is_filled_and_outlined() {
		let theme = theme();
		let colors = tab_colors(true, &theme);
		assert_eq!(colors.bg, theme.tab_active);
		assert_eq!(colors.edge, theme.border);
		assert_eq!(colors.fg, theme.foreground);
	}

	#[test]
	fn other_tabs_are_see_through_and_dimmer() {
		let theme = theme();
		let colors = tab_colors(false, &theme);
		assert_eq!(colors.bg.a, 0.0);
		assert_eq!(colors.edge.a, 0.0);
		assert_eq!(colors.fg, theme.muted_foreground);
	}
}
