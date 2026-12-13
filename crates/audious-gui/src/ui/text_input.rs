//! A one-line text field, used by the library filter and the command palette.
//!
//! Adapted from the `input.rs` example that ships with Zed's GPUI (Apache-2.0), with the
//! editing rules moved into [`super::text_edit`] and these additions: theme colours,
//! horizontal scrolling for long text, word movement, a clear button and Enter events.
//!
//! - [`InputState`] lives in its own entity: the text, cursor, selection and keyboard focus.
//!   It sends an [`InputEvent`] when the text changes or Enter is pressed.
//! - [`Input`] draws an `InputState` inside a box.
//!
//! Typing goes through GPUI's *input handler*, which also lets desktop input methods compose
//! accented and Asian characters.

use std::ops::Range;

use gpui::{
	App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId, ElementInputHandler,
	Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
	InteractiveElement, IntoElement, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
	MouseMoveEvent, PaintQuad, ParentElement, Pixels, Point, Render, RenderOnce, ShapedLine,
	SharedString, Style, Styled, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
	fill, point, prelude::FluentBuilder, px, relative, size,
};

use super::button::Button;
use super::text_edit::TextEdit;
use super::{ActiveTheme, IconName, h_flex, rems_from_px};

actions!(
	audious_input,
	[
		Backspace,
		Delete,
		DeleteWordLeft,
		Left,
		Right,
		WordLeft,
		WordRight,
		SelectLeft,
		SelectRight,
		SelectWordLeft,
		SelectWordRight,
		SelectAll,
		Home,
		End,
		SelectHome,
		SelectEnd,
		Paste,
		Cut,
		Copy,
		Enter,
		SecondaryEnter,
		/// Up arrow. The field ignores it; a parent (the palette) can catch it.
		MoveUp,
		/// Down arrow. The field ignores it; a parent (the palette) can catch it.
		MoveDown,
		/// Esc. Reported as `InputEvent::Escape`; a parent (the palette) can catch it first.
		Escape,
	]
);

/// The key context that is active while a field has keyboard focus. Shortcuts that would get in
/// the way of typing (Space, M, S, ...) are switched off in it; see `NOT_TYPING` in actions.rs.
pub const INPUT_CONTEXT: &str = "AudiousInput";

/// Binds the editing keys. Call once at startup.
///
/// `secondary` is GPUI's name for "the main shortcut key": ⌘ on macOS, Ctrl elsewhere. Moving
/// a word at a time is the exception: macOS uses ⌥ Option for that (⌘← jumps to the start of
/// the line), so those keys are listed twice, once per platform.
pub fn init(cx: &mut App) {
	let c = Some(INPUT_CONTEXT);
	cx.bind_keys([
		KeyBinding::new("backspace", Backspace, c),
		KeyBinding::new("delete", Delete, c),
		KeyBinding::new("left", Left, c),
		KeyBinding::new("right", Right, c),
		KeyBinding::new("shift-left", SelectLeft, c),
		KeyBinding::new("shift-right", SelectRight, c),
		#[cfg(not(target_os = "macos"))]
		KeyBinding::new("ctrl-backspace", DeleteWordLeft, c),
		#[cfg(not(target_os = "macos"))]
		KeyBinding::new("ctrl-left", WordLeft, c),
		#[cfg(not(target_os = "macos"))]
		KeyBinding::new("ctrl-right", WordRight, c),
		#[cfg(not(target_os = "macos"))]
		KeyBinding::new("ctrl-shift-left", SelectWordLeft, c),
		#[cfg(not(target_os = "macos"))]
		KeyBinding::new("ctrl-shift-right", SelectWordRight, c),
		#[cfg(target_os = "macos")]
		KeyBinding::new("alt-backspace", DeleteWordLeft, c),
		#[cfg(target_os = "macos")]
		KeyBinding::new("alt-left", WordLeft, c),
		#[cfg(target_os = "macos")]
		KeyBinding::new("alt-right", WordRight, c),
		#[cfg(target_os = "macos")]
		KeyBinding::new("alt-shift-left", SelectWordLeft, c),
		#[cfg(target_os = "macos")]
		KeyBinding::new("alt-shift-right", SelectWordRight, c),
		KeyBinding::new("secondary-a", SelectAll, c),
		KeyBinding::new("home", Home, c),
		KeyBinding::new("end", End, c),
		KeyBinding::new("shift-home", SelectHome, c),
		KeyBinding::new("shift-end", SelectEnd, c),
		KeyBinding::new("secondary-v", Paste, c),
		KeyBinding::new("secondary-x", Cut, c),
		KeyBinding::new("secondary-c", Copy, c),
		KeyBinding::new("enter", Enter, c),
		KeyBinding::new("secondary-enter", SecondaryEnter, c),
		KeyBinding::new("up", MoveUp, c),
		KeyBinding::new("down", MoveDown, c),
		KeyBinding::new("escape", Escape, c),
	]);
}

/// What a field reports to whoever subscribes to its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
	/// The text changed.
	Change,
	/// Enter was pressed. `secondary` is true for Ctrl+Enter.
	PressEnter { secondary: bool },
	/// Esc was pressed: the owner usually moves focus away, keeping the text.
	Escape,
}

/// A field's text, cursor and focus. Keep it in an entity:
/// `cx.new(|cx| InputState::new(cx).placeholder("Search…"))`.
pub struct InputState {
	edit: TextEdit,
	placeholder: SharedString,
	focus: FocusHandle,
	/// The shaped text and where it was drawn last frame, to map mouse positions to text.
	last_layout: Option<ShapedLine>,
	last_bounds: Option<Bounds<Pixels>>,
	/// How far the text is scrolled left, so the cursor stays visible in long text.
	scroll_x: Pixels,
	/// True while the mouse button is held after pressing in the field (drag-selecting).
	selecting: bool,
	/// How the field is drawn, set by [`Input`].
	look: Look,
}

impl EventEmitter<InputEvent> for InputState {}

impl Focusable for InputState {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl InputState {
	/// An empty field.
	pub fn new(cx: &mut Context<Self>) -> Self {
		Self {
			edit: TextEdit::default(),
			placeholder: SharedString::default(),
			focus: cx.focus_handle(),
			last_layout: None,
			last_bounds: None,
			scroll_x: px(0.),
			selecting: false,
			look: Look::default(),
		}
	}

	/// Grey hint text shown while the field is empty.
	pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
		self.placeholder = text.into();
		self
	}

	/// The current text.
	pub fn value(&self) -> &str {
		self.edit.text()
	}

	/// Replace the text from code. Sends `InputEvent::Change` if it differs.
	pub fn set_value(&mut self, text: impl AsRef<str>, cx: &mut Context<Self>) {
		self.edit_and_report(cx, |e| e.set_text(text.as_ref()));
	}

	/// Add `text` at the end, as if typed there. Sends `InputEvent::Change`.
	pub fn append(&mut self, text: &str, cx: &mut Context<Self>) {
		self.edit_and_report(cx, |e| {
			e.move_to(e.text().len());
			e.replace(None, text);
		});
	}

	/// Delete the last character, as if Backspace were pressed at the end.
	/// Sends `InputEvent::Change` if anything was deleted.
	pub fn backspace_at_end(&mut self, cx: &mut Context<Self>) {
		self.edit_and_report(cx, |e| {
			e.move_to(e.text().len());
			e.backspace();
		});
	}

	/// Select all the text, so typing replaces it.
	pub fn select_all(&mut self, cx: &mut Context<Self>) {
		self.edit.select_all();
		cx.notify();
	}

	/// Give the field keyboard focus.
	pub fn focus(&self, window: &mut Window) {
		window.focus(&self.focus);
	}

	/// Apply `change`, then redraw and report a text change if there was one.
	fn edit_and_report(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut TextEdit)) {
		let before = self.edit.text().to_owned();
		change(&mut self.edit);
		if self.edit.text() != before {
			cx.emit(InputEvent::Change);
		}
		cx.notify();
	}

	/// The text position under the mouse.
	fn index_for_mouse(&self, position: Point<Pixels>) -> usize {
		let (Some(bounds), Some(line)) = (self.last_bounds, self.last_layout.as_ref()) else {
			return 0;
		};
		if self.edit.text().is_empty() {
			return 0;
		}
		line.closest_index_for_x(position.x - bounds.left() + self.scroll_x)
	}

	fn on_mouse_down(
		&mut self,
		event: &MouseDownEvent,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		window.focus(&self.focus);
		self.selecting = true;
		let index = self.index_for_mouse(event.position);
		if event.click_count >= 2 {
			self.edit.select_all();
		} else if event.modifiers.shift {
			self.edit.select_to(index);
		} else {
			self.edit.move_to(index);
		}
		cx.notify();
	}

	fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
		if self.selecting && event.pressed_button == Some(MouseButton::Left) {
			self.edit.select_to(self.index_for_mouse(event.position));
			cx.notify();
		}
	}

	fn on_mouse_up(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
		self.selecting = false;
	}

	fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
		let selected = self.edit.selected_text();
		if !selected.is_empty() {
			cx.write_to_clipboard(ClipboardItem::new_string(selected.to_string()));
		}
	}

	fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
		let selected = self.edit.selected_text().to_string();
		if !selected.is_empty() {
			cx.write_to_clipboard(ClipboardItem::new_string(selected));
			self.edit_and_report(cx, |e| e.replace(None, ""));
		}
	}

	fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
		if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
			self.edit_and_report(cx, |e| e.replace(None, &text));
		}
	}
}

/// Hooks the field into GPUI's text input: typed characters and input-method composition arrive
/// here. Ranges are in UTF-16 units, as the desktop counts them.
impl EntityInputHandler for InputState {
	fn text_for_range(
		&mut self,
		range_utf16: Range<usize>,
		actual_range: &mut Option<Range<usize>>,
		_: &mut Window,
		_: &mut Context<Self>,
	) -> Option<String> {
		let range = self.edit.range_from_utf16(&range_utf16);
		actual_range.replace(self.edit.range_to_utf16(&range));
		Some(self.edit.text()[range].to_string())
	}

	fn selected_text_range(
		&mut self,
		_ignore_disabled_input: bool,
		_: &mut Window,
		_: &mut Context<Self>,
	) -> Option<UTF16Selection> {
		Some(UTF16Selection {
			range: self.edit.range_to_utf16(&self.edit.selection()),
			reversed: self.edit.reversed(),
		})
	}

	fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
		self.edit
			.marked()
			.map(|range| self.edit.range_to_utf16(&range))
	}

	fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
		self.edit.unmark();
	}

	fn replace_text_in_range(
		&mut self,
		range_utf16: Option<Range<usize>>,
		new_text: &str,
		_: &mut Window,
		cx: &mut Context<Self>,
	) {
		let range = range_utf16.map(|r| self.edit.range_from_utf16(&r));
		self.edit_and_report(cx, |e| e.replace(range, new_text));
	}

	fn replace_and_mark_text_in_range(
		&mut self,
		range_utf16: Option<Range<usize>>,
		new_text: &str,
		new_selected_range_utf16: Option<Range<usize>>,
		_: &mut Window,
		cx: &mut Context<Self>,
	) {
		let range = range_utf16.map(|r| self.edit.range_from_utf16(&r));
		// The selection is given in UTF-16 units within `new_text`.
		let selected = new_selected_range_utf16.map(|r| {
			let mut probe = TextEdit::default();
			probe.set_text(new_text);
			probe.range_from_utf16(&r)
		});
		self.edit_and_report(cx, |e| e.replace_and_mark(range, new_text, selected));
	}

	fn bounds_for_range(
		&mut self,
		range_utf16: Range<usize>,
		bounds: Bounds<Pixels>,
		_: &mut Window,
		_: &mut Context<Self>,
	) -> Option<Bounds<Pixels>> {
		let line = self.last_layout.as_ref()?;
		let range = self.edit.range_from_utf16(&range_utf16);
		let left = bounds.left() - self.scroll_x;
		Some(Bounds::from_corners(
			point(left + line.x_for_index(range.start), bounds.top()),
			point(left + line.x_for_index(range.end), bounds.bottom()),
		))
	}

	fn character_index_for_point(
		&mut self,
		point: Point<Pixels>,
		_: &mut Window,
		_: &mut Context<Self>,
	) -> Option<usize> {
		let bounds = self.last_bounds?;
		let line = self.last_layout.as_ref()?;
		let index = line.index_for_x(point.x - bounds.left() + self.scroll_x)?;
		Some(self.edit.offset_to_utf16(index))
	}
}

/// How far to scroll so a cursor at `cursor_x` (from the text's start) is visible in a box
/// `width` wide, given the current `scroll`. Scrolls as little as possible.
fn scroll_to_show(cursor_x: f32, scroll: f32, width: f32) -> f32 {
	if width <= 0.0 {
		return 0.0;
	}
	if cursor_x < scroll {
		cursor_x
	} else if cursor_x > scroll + width {
		cursor_x - width
	} else {
		scroll
	}
}

/// Paint a shaped line at `origin`, logging (rather than crashing) if it fails.
fn paint_line(
	line: &ShapedLine,
	origin: Point<Pixels>,
	line_height: Pixels,
	window: &mut Window,
	cx: &mut App,
) {
	if let Err(err) = line.paint(origin, line_height, window, cx) {
		log::warn!("could not draw text field: {err}");
	}
}

/// The part of the field that draws the text, the selection and the cursor. It is a low-level
/// GPUI *element* because it needs to measure the text it draws.
struct TextElement {
	input: Entity<InputState>,
}

/// What [`TextElement`] works out before painting.
struct PrepaintState {
	line: ShapedLine,
	cursor: Option<PaintQuad>,
	selection: Option<PaintQuad>,
	scroll_x: Pixels,
}

/// Lets the text element be used as a child like any other element.
impl IntoElement for TextElement {
	type Element = Self;

	fn into_element(self) -> Self::Element {
		self
	}
}

impl gpui::Element for TextElement {
	type RequestLayoutState = ();
	type PrepaintState = PrepaintState;

	fn id(&self) -> Option<ElementId> {
		None
	}

	fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
		None
	}

	fn request_layout(
		&mut self,
		_: Option<&GlobalElementId>,
		_: Option<&gpui::InspectorElementId>,
		window: &mut Window,
		cx: &mut App,
	) -> (LayoutId, Self::RequestLayoutState) {
		let mut style = Style::default();
		style.size.width = relative(1.).into();
		style.size.height = window.line_height().into();
		(window.request_layout(style, [], cx), ())
	}

	fn prepaint(
		&mut self,
		_: Option<&GlobalElementId>,
		_: Option<&gpui::InspectorElementId>,
		bounds: Bounds<Pixels>,
		_: &mut Self::RequestLayoutState,
		window: &mut Window,
		cx: &mut App,
	) -> Self::PrepaintState {
		let theme = cx.theme();
		let (caret, selection_color, placeholder_color) = (
			theme.primary,
			theme.primary.opacity(0.3),
			theme.muted_foreground,
		);
		let input = self.input.read(cx);
		let text = input.edit.text();
		let selection = input.edit.selection();
		let cursor = input.edit.cursor();
		let style = window.text_style();

		let (shown, color) = if text.is_empty() {
			(input.placeholder.clone(), placeholder_color)
		} else {
			(SharedString::from(text.to_string()), style.color)
		};
		let run = TextRun {
			len: shown.len(),
			font: style.font(),
			color,
			background_color: None,
			underline: None,
			strikethrough: None,
		};
		// Text an input method is still composing is underlined.
		let runs = match input.edit.marked().filter(|_| !text.is_empty()) {
			Some(marked) => [
				TextRun {
					len: marked.start,
					..run.clone()
				},
				TextRun {
					len: marked.end - marked.start,
					underline: Some(UnderlineStyle {
						color: Some(run.color),
						thickness: px(1.0),
						wavy: false,
					}),
					..run.clone()
				},
				TextRun {
					len: shown.len() - marked.end,
					..run
				},
			]
			.into_iter()
			.filter(|run| run.len > 0)
			.collect(),
			None => vec![run],
		};
		let font_size = style.font_size.to_pixels(window.rem_size());
		let line = window
			.text_system()
			.shape_line(shown, font_size, &runs, None);

		let cursor_x = if text.is_empty() {
			px(0.)
		} else {
			line.x_for_index(cursor)
		};
		let scroll_x = px(scroll_to_show(
			f32::from(cursor_x),
			f32::from(input.scroll_x),
			f32::from(bounds.size.width) - 2.0,
		));
		let left = bounds.left() - scroll_x;
		let (selection, cursor) = if selection.is_empty() {
			let caret_quad = fill(
				Bounds::new(
					point(left + cursor_x, bounds.top()),
					size(px(2.), bounds.size.height),
				),
				caret,
			);
			(None, Some(caret_quad))
		} else {
			let selection_quad = fill(
				Bounds::from_corners(
					point(left + line.x_for_index(selection.start), bounds.top()),
					point(left + line.x_for_index(selection.end), bounds.bottom()),
				),
				selection_color,
			);
			(Some(selection_quad), None)
		};
		PrepaintState {
			line,
			cursor,
			selection,
			scroll_x,
		}
	}

	fn paint(
		&mut self,
		_: Option<&GlobalElementId>,
		_: Option<&gpui::InspectorElementId>,
		bounds: Bounds<Pixels>,
		_: &mut Self::RequestLayoutState,
		prepaint: &mut Self::PrepaintState,
		window: &mut Window,
		cx: &mut App,
	) {
		let focus_handle = self.input.read(cx).focus.clone();
		window.handle_input(
			&focus_handle,
			ElementInputHandler::new(bounds, self.input.clone()),
			cx,
		);
		let origin = point(bounds.left() - prepaint.scroll_x, bounds.top());
		let line_height = window.line_height();
		// Clip to the field, so scrolled text doesn't spill outside it.
		window.with_content_mask(Some(ContentMask { bounds }), |window| {
			if let Some(selection) = prepaint.selection.take() {
				window.paint_quad(selection);
			}
			paint_line(&prepaint.line, origin, line_height, window, cx);
			if focus_handle.is_focused(window)
				&& let Some(cursor) = prepaint.cursor.take()
			{
				window.paint_quad(cursor);
			}
		});
		let line = prepaint.line.clone();
		let scroll_x = prepaint.scroll_x;
		self.input.update(cx, |input, _| {
			input.last_layout = Some(line);
			input.last_bounds = Some(bounds);
			input.scroll_x = scroll_x;
		});
	}
}

/// How a field is drawn. [`Input`] sets it on the state each frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
	small: bool,
	cleanable: bool,
	appearance: bool,
}

impl Default for Look {
	fn default() -> Self {
		Self {
			small: false,
			cleanable: false,
			appearance: true,
		}
	}
}

/// Shows an [`InputState`]: a box with the text, and optionally a clear (×) button.
///
/// ```ignore
/// Input::new(&self.filter).small().cleanable(true)
/// ```
///
/// The field is drawn by the state's own view (see `impl Render for InputState`). That matters
/// inside cached views such as the library panel: GPUI only redraws a cached view when a view
/// inside it changes, so moving the cursor must notify a view, not just a plain state object.
#[derive(IntoElement)]
pub struct Input {
	state: Entity<InputState>,
	look: Look,
}

impl Input {
	/// A field showing `state`, with a border and background.
	pub fn new(state: &Entity<InputState>) -> Self {
		Self {
			state: state.clone(),
			look: Look::default(),
		}
	}

	/// A shorter field with smaller text.
	pub fn small(mut self) -> Self {
		self.look.small = true;
		self
	}

	/// Show a × button that clears the text.
	pub fn cleanable(mut self, cleanable: bool) -> Self {
		self.look.cleanable = cleanable;
		self
	}

	/// `false` draws just the text, without the box (for the palette, which has its own).
	pub fn appearance(mut self, appearance: bool) -> Self {
		self.look.appearance = appearance;
		self
	}
}

impl RenderOnce for Input {
	fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
		let look = self.look;
		self.state.update(cx, |state, cx| {
			if state.look != look {
				state.look = look;
				cx.notify();
			}
		});
		// The state's view draws the field.
		self.state
	}
}

impl InputState {
	/// An event handler for the key action `A` that applies one [`TextEdit`] rule.
	fn edit_on<A: gpui::Action>(
		cx: &Context<Self>,
		change: fn(&mut TextEdit),
	) -> impl Fn(&A, &mut Window, &mut App) + 'static {
		cx.listener(move |this, _: &A, _, cx| this.edit_and_report(cx, change))
	}
}

/// The field itself: the box, the text (drawn by [`TextElement`]), the keys and the mouse.
impl Render for InputState {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let look = self.look;
		let focused = self.focus.is_focused(window);
		let has_text = !self.value().is_empty();

		h_flex()
			.id(("text-input", cx.entity_id()))
			.key_context(INPUT_CONTEXT)
			.track_focus(&self.focus)
			.cursor(CursorStyle::IBeam)
			.w_full()
			.gap_1()
			.map(|d| {
				if look.small {
					d.h(rems_from_px(28.)).text_sm()
				} else {
					d.h(rems_from_px(32.))
				}
			})
			.line_height(relative(1.3))
			.when(look.appearance, |d| {
				d.px_2()
					.rounded_md()
					.bg(theme.background)
					.border_1()
					.border_color(if focused { theme.primary } else { theme.border })
			})
			// Editing keys: each runs one TextEdit rule.
			.on_action(Self::edit_on::<Backspace>(cx, TextEdit::backspace))
			.on_action(Self::edit_on::<Delete>(cx, TextEdit::delete))
			.on_action(Self::edit_on::<DeleteWordLeft>(
				cx,
				TextEdit::delete_word_left,
			))
			.on_action(Self::edit_on::<Left>(cx, TextEdit::left))
			.on_action(Self::edit_on::<Right>(cx, TextEdit::right))
			.on_action(Self::edit_on::<WordLeft>(cx, TextEdit::word_left))
			.on_action(Self::edit_on::<WordRight>(cx, TextEdit::word_right))
			.on_action(Self::edit_on::<SelectLeft>(cx, TextEdit::select_left))
			.on_action(Self::edit_on::<SelectRight>(cx, TextEdit::select_right))
			.on_action(Self::edit_on::<SelectWordLeft>(
				cx,
				TextEdit::select_word_left,
			))
			.on_action(Self::edit_on::<SelectWordRight>(
				cx,
				TextEdit::select_word_right,
			))
			.on_action(Self::edit_on::<SelectAll>(cx, TextEdit::select_all))
			.on_action(Self::edit_on::<Home>(cx, |e| e.move_to(0)))
			.on_action(Self::edit_on::<End>(cx, |e| e.move_to(usize::MAX)))
			.on_action(Self::edit_on::<SelectHome>(cx, |e| e.select_to(0)))
			.on_action(Self::edit_on::<SelectEnd>(cx, |e| e.select_to(usize::MAX)))
			// Clipboard.
			.on_action(cx.listener(Self::copy))
			.on_action(cx.listener(Self::cut))
			.on_action(cx.listener(Self::paste))
			// Keys the field reports to its owner.
			.on_action(cx.listener(|_, _: &Enter, _, cx| {
				cx.emit(InputEvent::PressEnter { secondary: false })
			}))
			.on_action(cx.listener(|_, _: &SecondaryEnter, _, cx| {
				cx.emit(InputEvent::PressEnter { secondary: true })
			}))
			.on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(InputEvent::Escape)))
			// Mouse: click to place the cursor, drag to select, double-click to select all.
			.on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
			.on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
			.on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
			.on_mouse_move(cx.listener(Self::on_mouse_move))
			.child(
				div()
					.flex_1()
					.min_w_0()
					.child(TextElement { input: cx.entity() }),
			)
			.when(look.cleanable && has_text, |d| {
				d.child(
					Button::new(("clear-input", cx.entity_id()))
						.icon(IconName::Close)
						.ghost()
						.xsmall()
						.on_click(cx.listener(|this, _, window, cx| {
							this.edit_and_report(cx, |e| e.set_text(""));
							window.focus(&this.focus);
						})),
				)
			})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn no_scroll_while_the_cursor_fits() {
		assert_eq!(scroll_to_show(50.0, 0.0, 100.0), 0.0);
	}

	#[test]
	fn scrolls_right_just_enough_to_show_the_cursor() {
		assert_eq!(scroll_to_show(150.0, 0.0, 100.0), 50.0);
	}

	#[test]
	fn scrolls_back_left_when_the_cursor_moves_before_the_view() {
		assert_eq!(scroll_to_show(20.0, 50.0, 100.0), 20.0);
	}

	#[test]
	fn a_box_with_no_width_does_not_scroll() {
		assert_eq!(scroll_to_show(500.0, 30.0, 0.0), 0.0);
	}
}
