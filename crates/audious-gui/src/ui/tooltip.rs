//! The small box that appears when the mouse rests on something.
//!
//! GPUI handles the timing and placement: any element with an id can call
//! `.tooltip(|window, cx| ...)`, and GPUI shows the returned view after a short hover. This file
//! only decides what the box looks like.

use gpui::{
	Action, AnyElement, AnyView, App, AppContext, Context, IntoElement, KeyContext, ParentElement,
	Render, SharedString, Styled, Window, div,
};

use super::ActiveTheme;
use super::menu::binding_text;

/// Builds a tooltip's content each time it is drawn.
type BuildContent = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What a tooltip shows: a line of text, any element built when it opens, or a title followed
/// by the current keyboard shortcut of an action.
enum Content {
	Text(SharedString),
	Element(BuildContent),
	Action {
		title: SharedString,
		action: Box<dyn Action>,
		/// The key context the action's shortcut is bound in, e.g. "Workspace".
		context: KeyContext,
	},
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

	/// A tooltip showing `title` and the shortcut currently bound to `action` in `context`,
	/// e.g. "Toggle library (Ctrl+B)". The shortcut is looked up each time the tooltip opens, so
	/// it can't go out of date when a key binding changes. Without a shortcut only `title` shows.
	pub fn for_action(title: impl Into<SharedString>, action: &dyn Action, context: &str) -> Self {
		Self {
			content: Content::Action {
				title: title.into(),
				action: action.boxed_clone(),
				context: KeyContext::parse(context).expect("key contexts are valid constants"),
			},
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
		if !is_visible(window.is_window_hovered()) {
			// An empty box: no size, no background, so nothing appears.
			return div().into_any_element();
		}
		let content = match &self.content {
			Content::Text(text) => text.clone().into_any_element(),
			Content::Element(build) => build(window, cx),
			Content::Action {
				title,
				action,
				context,
			} => {
				let shortcut = window
					.highest_precedence_binding_for_action_in_context(
						action.as_ref(),
						context.clone(),
					)
					.map(|binding| binding_text(&binding));
				title_with_shortcut(title, shortcut.as_deref()).into_any_element()
			}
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
			.into_any_element()
	}
}

/// Whether a tooltip draws itself: only while the mouse pointer is inside the Audious window.
///
/// GPUI decides whether an element is still hovered from the last mouse position it saw. When
/// the pointer leaves for another window no more moves arrive, so that position stays on the
/// element and GPUI would keep the tooltip open. GPUI does notice the pointer leaving and
/// redraws the window then, so checking it here hides the tooltip. (The track info popup does
/// the same, see `track_popup.rs`.)
fn is_visible(pointer_in_window: bool) -> bool {
	pointer_in_window
}

/// `title` followed by `shortcut` in brackets, or just `title` when there is no shortcut.
fn title_with_shortcut(title: &str, shortcut: Option<&str>) -> String {
	match shortcut {
		Some(keys) => format!("{title} ({keys})"),
		None => title.to_string(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hidden_while_the_pointer_is_in_another_window() {
		assert!(is_visible(true));
		assert!(!is_visible(false));
	}

	#[test]
	fn shortcut_goes_in_brackets_after_the_title() {
		assert_eq!(
			title_with_shortcut("Toggle library", Some("Ctrl+B")),
			"Toggle library (Ctrl+B)"
		);
	}

	#[test]
	fn no_shortcut_shows_just_the_title() {
		assert_eq!(
			title_with_shortcut("Toggle library", None),
			"Toggle library"
		);
	}
}
