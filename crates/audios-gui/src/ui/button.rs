//! Buttons: an icon, a label, or both, in one of a few looks.
//!
//! ```ignore
//! Button::new("play")
//! .icon(IconName::Play)
//! .ghost()
//! .small()
//! .tooltip("Play / Pause (Space)")
//! .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx)))
//! ```

use gpui::{
	App, ClickEvent, ElementId, Hsla, InteractiveElement, Interactivity, IntoElement,
	ParentElement, Pixels, RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled,
	Window, div, prelude::FluentBuilder, px, relative, transparent_black,
};

use super::{ActiveTheme, Icon, IconName, Theme, Tooltip};

/// How big a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Size {
	XSmall,
	Small,
	Medium,
}

impl Size {
	/// Height in pixels; icon-only buttons are square at this size.
	fn height(self) -> Pixels {
		match self {
			Size::XSmall => px(20.),
			Size::Small => px(24.),
			Size::Medium => px(32.),
		}
	}

	/// Space left and right of the content, for buttons with a label.
	fn padding_x(self) -> Pixels {
		match self {
			Size::XSmall => px(4.),
			Size::Small => px(8.),
			Size::Medium => px(10.),
		}
	}

	/// Icon size in pixels.
	fn icon(self) -> Pixels {
		match self {
			Size::XSmall => px(12.),
			Size::Small => px(14.),
			Size::Medium => px(16.),
		}
	}
}

/// What a button looks like.
#[derive(Clone, Copy, Debug)]
enum Variant {
	/// No background until hovered; for toolbars and icon buttons.
	Ghost,
	/// A thin border and no fill.
	Outline,
	/// Colours chosen by the caller.
	Custom(ButtonCustomVariant),
}

/// The colours one button state uses.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Colors {
	bg: Hsla,
	fg: Hsla,
	hover_bg: Hsla,
	hover_fg: Hsla,
	/// Background while the mouse button is held down on it.
	pressed_bg: Hsla,
	/// Background while `selected` (e.g. the open menu's title).
	selected_bg: Hsla,
	border: Option<Hsla>,
}

impl Variant {
	/// The colours for this look in `theme`.
	fn colors(self, theme: &Theme) -> Colors {
		match self {
			Variant::Ghost => Colors {
				bg: transparent_black(),
				fg: theme.foreground,
				// A softer hover on dark themes, where the hover colour stands out more.
				hover_bg: theme.list_hover.opacity(if theme.dark { 0.5 } else { 1.0 }),
				hover_fg: theme.foreground,
				pressed_bg: theme.list_active,
				selected_bg: theme.list_active,
				border: None,
			},
			Variant::Outline => Colors {
				bg: transparent_black(),
				fg: theme.foreground,
				hover_bg: theme.list_hover,
				hover_fg: theme.foreground,
				pressed_bg: theme.list_active,
				selected_bg: theme.list_active,
				border: Some(theme.border),
			},
			Variant::Custom(c) => Colors {
				bg: c.color.opacity(0.2),
				fg: c.foreground,
				hover_bg: c.hover,
				hover_fg: c.hover_foreground.unwrap_or(c.foreground),
				pressed_bg: c.active,
				selected_bg: c.active,
				border: None,
			},
		}
	}
}

/// Caller-chosen colours for [`Button::custom`].
#[derive(Clone, Copy, Debug, Default)]
pub struct ButtonCustomVariant {
	color: Hsla,
	foreground: Hsla,
	hover: Hsla,
	active: Hsla,
	hover_foreground: Option<Hsla>,
}

impl ButtonCustomVariant {
	/// All colours transparent; set the ones you need.
	pub fn new() -> Self {
		Self::default()
	}

	/// Fill colour. It is drawn at 20% strength, so pass a full-strength colour.
	pub fn color(mut self, color: Hsla) -> Self {
		self.color = color;
		self
	}

	/// Text and icon colour.
	pub fn foreground(mut self, color: Hsla) -> Self {
		self.foreground = color;
		self
	}

	/// Fill while hovered.
	pub fn hover(mut self, color: Hsla) -> Self {
		self.hover = color;
		self
	}

	/// Fill while pressed.
	pub fn active(mut self, color: Hsla) -> Self {
		self.active = color;
		self
	}

	/// Text and icon colour while hovered (default: unchanged).
	pub fn hover_foreground(mut self, color: Hsla) -> Self {
		self.hover_foreground = Some(color);
		self
	}
}

/// What runs when a button is clicked.
type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A clickable button with an icon and/or a label.
#[derive(IntoElement)]
pub struct Button {
	/// The element underneath. Keeping it here lets callers attach extra mouse handlers
	/// (`on_mouse_down`, ...) through [`InteractiveElement`].
	base: Stateful<gpui::Div>,
	/// The id given to [`Button::new`]; drop-downs use it to remember their open menu.
	pub(super) id: ElementId,
	icon: Option<IconName>,
	/// An icon after the label, e.g. the arrow on a drop-down.
	trailing_icon: Option<IconName>,
	label: Option<SharedString>,
	tooltip: Option<SharedString>,
	variant: Variant,
	size: Size,
	radius: Pixels,
	selected: bool,
	disabled: bool,
	on_click: Option<ClickHandler>,
}

impl Button {
	/// A new button. `id` must be unique among its siblings; GPUI uses it to track hover and
	/// clicks between frames. Ghost-style and medium-sized until told otherwise.
	pub fn new(id: impl Into<ElementId>) -> Self {
		let id = id.into();
		Self {
			base: div().id(id.clone()),
			id,
			icon: None,
			trailing_icon: None,
			label: None,
			tooltip: None,
			variant: Variant::Ghost,
			size: Size::Medium,
			radius: px(6.),
			selected: false,
			disabled: false,
			on_click: None,
		}
	}

	/// Show an icon after the label, e.g. a down arrow on a drop-down.
	pub fn trailing_icon(mut self, icon: IconName) -> Self {
		self.trailing_icon = Some(icon);
		self
	}

	/// Show an icon (before the label, if there is one).
	pub fn icon(mut self, icon: IconName) -> Self {
		self.icon = Some(icon);
		self
	}

	/// Show a text label.
	pub fn label(mut self, label: impl Into<SharedString>) -> Self {
		self.label = Some(label.into());
		self
	}

	/// Show `text` when the mouse rests on the button.
	pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
		self.tooltip = Some(text.into());
		self
	}

	/// No background until hovered.
	pub fn ghost(mut self) -> Self {
		self.variant = Variant::Ghost;
		self
	}

	/// A thin border and no fill.
	pub fn outline(mut self) -> Self {
		self.variant = Variant::Outline;
		self
	}

	/// Use the caller's colours.
	pub fn custom(mut self, colors: ButtonCustomVariant) -> Self {
		self.variant = Variant::Custom(colors);
		self
	}

	/// 24px tall.
	pub fn small(mut self) -> Self {
		self.size = Size::Small;
		self
	}

	/// 20px tall.
	pub fn xsmall(mut self) -> Self {
		self.size = Size::XSmall;
		self
	}

	/// Corner radius; a large value such as `px(999.)` gives a pill shape.
	pub fn rounded(mut self, radius: Pixels) -> Self {
		self.radius = radius;
		self
	}

	/// Draw as pressed-in, e.g. the title of the menu that is open.
	pub fn selected(mut self, selected: bool) -> Self {
		self.selected = selected;
		self
	}

	/// A disabled button is faded, has no hover effect and ignores clicks. Its tooltip still
	/// shows, so it can explain why the button can't be used yet.
	pub fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}

	/// Run `handler` when the button is clicked.
	pub fn on_click(
		mut self,
		handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
	) -> Self {
		self.on_click = Some(Box::new(handler));
		self
	}
}

/// Gives the button GPUI's mouse-event methods (`on_mouse_down`, `on_hover`, ...), by
/// handing GPUI the element underneath.
impl InteractiveElement for Button {
	fn interactivity(&mut self) -> &mut Interactivity {
		self.base.interactivity()
	}
}

impl RenderOnce for Button {
	fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
		let colors = self.variant.colors(cx.theme());
		let size = self.size;
		let icon_only = self.label.is_none();
		let interactive = !self.disabled;

		self.base
			.flex()
			.flex_shrink_0()
			.items_center()
			.justify_center()
			.gap_1()
			.h(size.height())
			.map(|b| {
				if icon_only {
					b.w(size.height())
				} else {
					b.px(size.padding_x())
				}
			})
			.rounded(self.radius)
			.line_height(relative(1.25))
			.whitespace_nowrap()
			.map(|b| match size {
				Size::XSmall => b.text_xs(),
				Size::Small | Size::Medium => b.text_sm(),
			})
			.text_color(colors.fg)
			.when_some(colors.border, |b, border| b.border_1().border_color(border))
			.when(self.disabled, |b| b.opacity(0.5))
			.map(|b| {
				if self.selected {
					b.bg(colors.selected_bg)
				} else if self.disabled {
					b.bg(colors.bg)
				} else {
					b.bg(colors.bg)
						.hover(|s| s.bg(colors.hover_bg).text_color(colors.hover_fg))
						.active(|s| s.bg(colors.pressed_bg))
				}
			})
			.when_some(self.on_click.filter(|_| interactive), |b, handler| {
				b.on_click(move |event, window, cx| handler(event, window, cx))
			})
			.when_some(self.tooltip, |b, text| {
				b.tooltip(move |window, cx| Tooltip::text(text.clone()).build(window, cx))
			})
			.when_some(self.icon, |b, icon| {
				b.child(Icon::new(icon).size(size.icon()))
			})
			.when_some(self.label, |b, label| b.child(label))
			.when_some(self.trailing_icon, |b, icon| {
				b.child(Icon::new(icon).size(size.icon()))
			})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::hsla;

	#[test]
	fn custom_fill_is_a_fifth_strength() {
		let red = hsla(0., 1., 0.5, 1.);
		let colors = Variant::Custom(ButtonCustomVariant::new().color(red)).colors(&test_theme());
		assert_eq!(colors.bg, red.opacity(0.2));
	}

	#[test]
	fn custom_hover_text_defaults_to_normal_text() {
		let white = hsla(0., 0., 1., 1.);
		let grey = hsla(0., 0., 0.5, 1.);
		let plain = ButtonCustomVariant::new().foreground(white);
		assert_eq!(Variant::Custom(plain).colors(&test_theme()).hover_fg, white);
		let with_hover = plain.hover_foreground(grey);
		assert_eq!(
			Variant::Custom(with_hover).colors(&test_theme()).hover_fg,
			grey
		);
	}

	#[test]
	fn only_outline_has_a_border() {
		let theme = test_theme();
		assert!(Variant::Outline.colors(&theme).border.is_some());
		assert!(Variant::Ghost.colors(&theme).border.is_none());
	}

	#[test]
	fn icon_sizes_grow_with_the_button() {
		assert!(Size::XSmall.icon() < Size::Small.icon());
		assert!(Size::Small.icon() < Size::Medium.icon());
		assert!(Size::XSmall.icon() < Size::XSmall.height());
	}

	fn test_theme() -> Theme {
		Theme::from_zed_colors(true, |_| None)
	}
}
