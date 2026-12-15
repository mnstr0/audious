//! A row of coloured squares to pick one colour from. The chosen square has a ring around it,
//! and resting the mouse on a square shows the colour's name. Something else (such as a
//! colour picker button) can be put at the end of the row.

use std::rc::Rc;

use gpui::{
	AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce,
	SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use super::{ActiveTheme, Tooltip, h_flex};

/// Width and height of one square, in pixels.
const SWATCH_SIZE: f32 = 18.0;

/// What runs when a square is clicked; it gets the square's position in the row.
type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A row of colour swatches.
///
/// ```ignore
/// Swatches::new(vec![(red, "Red".into()), (blue, "Blue".into())])
///     .selected(1)
///     .on_select(|index, _, cx| choose(index, cx))
/// ```
#[derive(IntoElement)]
pub struct Swatches {
	/// Each square's colour and name, in the order they are shown.
	colours: Vec<(Hsla, SharedString)>,
	selected: Option<usize>,
	on_select: Option<SelectHandler>,
	/// Shown after the squares.
	end: Option<AnyElement>,
}

impl Swatches {
	/// A row showing `colours` as `(colour, name)`, none of them chosen yet.
	pub fn new(colours: Vec<(Hsla, SharedString)>) -> Self {
		Self {
			colours,
			selected: None,
			on_select: None,
			end: None,
		}
	}

	/// Put the ring around the square at `index`.
	pub fn selected(mut self, index: usize) -> Self {
		self.selected = Some(index);
		self
	}

	/// Run `handler` with a square's position when it is clicked.
	pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
		self.on_select = Some(Rc::new(handler));
		self
	}

	/// Show `element` at the end of the row, after the squares.
	pub fn end(mut self, element: impl IntoElement) -> Self {
		self.end = Some(element.into_any_element());
		self
	}
}

impl RenderOnce for Swatches {
	fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
		let theme = cx.theme();
		let (ring, edge) = (theme.foreground, theme.border);
		h_flex()
			.gap_1p5()
			.items_center()
			.children(
				self.colours
					.into_iter()
					.enumerate()
					.map(|(index, (colour, name))| {
						let chosen = self.selected == Some(index);
						// A thin edge keeps a square visible when its colour matches the dialog's
						// background (white on a light theme); the chosen one gets a thicker ring
						// with a gap, so its own colour still shows clearly.
						let square = div()
							.size(px(SWATCH_SIZE))
							.rounded_sm()
							.bg(colour)
							.border_1()
							.border_color(edge);
						div()
							.id(("swatch", index))
							.p(px(2.0))
							.rounded_md()
							.border_2()
							.border_color(if chosen {
								ring
							} else {
								gpui::transparent_black()
							})
							.cursor_pointer()
							.tooltip(move |window, cx| {
								Tooltip::text(name.clone()).build(window, cx)
							})
							.when_some(self.on_select.clone(), |this, on_select| {
								this.on_click(move |_, window, cx| on_select(index, window, cx))
							})
							.child(square)
					}),
			)
			.children(self.end)
	}
}
