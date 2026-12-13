//! An on/off switch: a pill with a round knob that slides right when on.

use std::rc::Rc;

use gpui::{
	App, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce,
	StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, white,
};

use super::{ActiveTheme, Theme, rems_from_px};

/// Size of the track, in pixels.
const TRACK_WIDTH: f32 = 32.0;
const TRACK_HEIGHT: f32 = 18.0;
/// Size of the knob, and the gap around it.
const KNOB: f32 = 14.0;
const KNOB_GAP: f32 = 2.0;

/// What runs when the switch is flipped; it gets the new state.
type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// An on/off switch.
///
/// ```ignore
/// Switch::new("shuffle").checked(on).on_click(|on, _, cx| set_shuffle(on, cx))
/// ```
#[derive(IntoElement)]
pub struct Switch {
	id: ElementId,
	checked: bool,
	disabled: bool,
	on_click: Option<ToggleHandler>,
}

impl Switch {
	/// An "off" switch. `id` must be unique among its siblings.
	pub fn new(id: impl Into<ElementId>) -> Self {
		Self {
			id: id.into(),
			checked: false,
			disabled: false,
			on_click: None,
		}
	}

	/// Whether it is on.
	pub fn checked(mut self, checked: bool) -> Self {
		self.checked = checked;
		self
	}

	/// A disabled switch is faded and ignores clicks.
	pub fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}

	/// Run `handler` with the new state when clicked.
	pub fn on_click(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
		self.on_click = Some(Rc::new(handler));
		self
	}
}

/// The track's colour: the accent when on, a faint grey when off.
fn track_color(checked: bool, theme: &Theme) -> Hsla {
	if checked {
		theme.primary
	} else {
		theme.muted_foreground.opacity(0.35)
	}
}

/// How far the knob sits from the track's left edge.
fn knob_offset(checked: bool) -> f32 {
	if checked {
		TRACK_WIDTH - KNOB - KNOB_GAP
	} else {
		KNOB_GAP
	}
}

impl RenderOnce for Switch {
	fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
		let checked = self.checked;
		let interactive = !self.disabled;
		div()
			.id(self.id)
			.relative()
			.flex_shrink_0()
			.w(rems_from_px(TRACK_WIDTH))
			.h(rems_from_px(TRACK_HEIGHT))
			.rounded_full()
			.bg(track_color(checked, cx.theme()))
			.when(self.disabled, |s| s.opacity(0.5))
			.when(interactive, |s| s.cursor_pointer())
			.when_some(self.on_click.filter(|_| interactive), |s, handler| {
				s.on_click(move |_, window, cx| handler(!checked, window, cx))
			})
			.child(
				div()
					.absolute()
					.top(rems_from_px(KNOB_GAP))
					.left(rems_from_px(knob_offset(checked)))
					.size(rems_from_px(KNOB))
					.rounded_full()
					.bg(white()),
			)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn knob_moves_right_when_on() {
		assert!(knob_offset(true) > knob_offset(false));
		// It stays inside the track either way.
		assert!(knob_offset(true) + KNOB <= TRACK_WIDTH);
		assert!(knob_offset(false) >= 0.0);
	}

	#[test]
	fn on_uses_the_accent_colour() {
		let theme = Theme::from_colors(true, |_| None);
		assert_eq!(track_color(true, &theme), theme.primary);
		assert_ne!(track_color(false, &theme), theme.primary);
	}
}
