//! The small box that appears when the mouse rests on something.
//!
//! GPUI handles the timing and placement: any element with an id can call
//! `.tooltip(|window, cx| ...)`, and GPUI shows the returned view after a short hover. This file
//! only decides what the box looks like.

use gpui::{
	AnyElement, AnyView, App, AppContext, Context, IntoElement, ParentElement, Render,
	SharedString, Styled, Window, div,
};

use super::ActiveTheme;

/// Builds a tooltip's content each time it is drawn.
type BuildContent = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What a tooltip shows: a line of text, or any element built when it opens.
enum Content {
	Text(SharedString),
	Element(BuildContent),
}

/// A tooltip box in the theme's popup colours.
///
/// ```ignore
/// div().id("x").tooltip(|window, cx| Tooltip::text("Play").build(window, cx))
/// ```
pub struct Tooltip {
	content: Content,
}

impl Tooltip {
	/// A tooltip with one line of text.
	pub fn text(text: impl Into<SharedString>) -> Self {
		Self {
			content: Content::Text(text.into()),
		}
	}

	/// A tooltip whose content is built by `build` each time it is drawn.
	pub fn element<E: IntoElement>(build: impl Fn(&mut Window, &mut App) -> E + 'static) -> Self {
		Self {
			content: Content::Element(Box::new(move |window, cx| {
				build(window, cx).into_any_element()
			})),
		}
	}

	/// Turn the tooltip into the view GPUI's `.tooltip(...)` expects.
	pub fn build(self, _window: &mut Window, cx: &mut App) -> AnyView {
		cx.new(|_| self).into()
	}
}

impl Render for Tooltip {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let content = match &self.content {
			Content::Text(text) => text.clone().into_any_element(),
			Content::Element(build) => build(window, cx),
		};
		let theme = cx.theme();
		div()
			.font_family(theme.font_family.clone())
			.bg(theme.popover)
			.text_color(theme.popover_foreground)
			.border_1()
			.border_color(theme.border)
			.shadow_md()
			.rounded_md()
			.py_0p5()
			.px_2()
			.text_sm()
			.child(content)
	}
}
