//! A strip of tabs, like the playlist tabs above the track list.
//!
//! ```ignore
//! TabBar::new("playlist-tabs")
//! .selected_index(active)
//! .children(names.iter().map(|name| Tab::new().label_element(name.clone())))
//! .on_click(|index, _window, cx| { /* switch to tab `index` */ })
//! .on_double_click(|index, _window, cx| { /* rename tab `index` */ })
//! .on_double_click_blank(|index, _window, cx| { /* play tab `index` */ })
//! .on_middle_click(|index, _window, cx| { /* close tab `index` */ })
//! .on_reorder(|tab_move, _window, cx| { /* move tab `from` to `to` */ })
//! .on_hover(|hover, _window, cx| { /* the mouse entered or left tab `index` */ })
//! .drop_target(Some(index)) // highlight a tab something will be dropped on
//! .suffix(new_playlist_button)
//! ```
//!
//! With `on_reorder` set, a tab can be dragged sideways to a new place. The dragged tab slides
//! along under the mouse, the others step aside to show where it will land, and the bar can
//! still be scrolled with the wheel while the tab is held. Holding the tab near either end of
//! the bar (or past it) scrolls the bar that way by itself.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
	AnyElement, App, ClickEvent, DispatchPhase, ElementId, Entity, Hsla, InteractiveElement,
	IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
	RenderOnce, ScrollHandle, StatefulInteractiveElement, Styled, Window, canvas, div, point,
	prelude::FluentBuilder, px, transparent_black,
};

use super::{ActiveTheme, Theme, h_flex, rems_from_px};

/// Height of a tab, in pixels.
const TAB_HEIGHT: f32 = 30.0;
/// Space left and right inside a tab, in pixels.
const TAB_PADDING_X: f32 = 12.0;
/// Widest a tab gets, in pixels: a longer name truncates (or slides) inside it. Shorter names
/// get a tab exactly as wide as their content, so no empty space is left over.
const TAB_MAX_WIDTH: f32 = 128.0;
/// How far, in pixels, the mouse must move sideways with the button held before a press on a
/// tab becomes a drag. Smaller wobbles still count as a click.
pub(crate) const DRAG_THRESHOLD: f32 = 5.0;
/// While dragging a tab, how close to either end of the bar, in pixels, the mouse must be for
/// the bar to scroll by itself.
const EDGE_ZONE: f32 = 48.0;
/// The fastest the bar scrolls by itself, in pixels per second, reached when the mouse is at
/// the very end of the bar or past it.
const EDGE_SCROLL_SPEED: f32 = 700.0;
/// The longest frame gap edge scrolling will catch up on, in seconds, so a stall (e.g. the
/// window being busy) doesn't make the bar jump.
pub(crate) const MAX_EDGE_SCROLL_STEP: f32 = 0.05;

/// One tab: an optional element before the label (e.g. a "playing" marker), the label, and an
/// optional element after it (e.g. a close button). The label can be text or any element
/// (e.g. a text field while the tab is being renamed).
#[derive(Default)]
pub struct Tab {
	label: Option<AnyElement>,
	prefix: Option<AnyElement>,
	suffix: Option<AnyElement>,
}

impl Tab {
	/// An empty tab.
	pub fn new() -> Self {
		Self::default()
	}

	/// An element drawn where the text label would go, instead of the text.
	pub fn label_element(mut self, label: impl IntoElement) -> Self {
		self.label = Some(label.into_any_element());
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

/// A tab dragged from position `from` and dropped at position `to` (0 = first). `to` is where
/// the tab ends up once the others have closed the gap it left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabMove {
	pub from: usize,
	pub to: usize,
}

/// What runs when a tab is dragged to a new place.
type TabMoveHandler = Rc<dyn Fn(&TabMove, &mut Window, &mut App)>;

/// The mouse entered (`hovered: true`) or left (`hovered: false`) the tab at `index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabHover {
	pub index: usize,
	pub hovered: bool,
}

/// What runs when the mouse enters or leaves a tab.
type TabHoverHandler = Rc<dyn Fn(&TabHover, &mut Window, &mut App)>;

/// A row of tabs with an optional element at the end (e.g. a "new tab" button). When the tabs
/// don't fit, they scroll sideways.
#[derive(IntoElement)]
pub struct TabBar {
	id: ElementId,
	tabs: Vec<Tab>,
	selected: Option<usize>,
	on_click: Option<TabClickHandler>,
	on_double_click: Option<TabClickHandler>,
	on_double_click_blank: Option<TabClickHandler>,
	on_middle_click: Option<TabClickHandler>,
	on_reorder: Option<TabMoveHandler>,
	on_hover: Option<TabHoverHandler>,
	/// A tab to mark as the place something being dragged will land.
	drop_target: Option<usize>,
	/// Whether the keyboard is on the tab bar, which marks the selected tab.
	focused: bool,
	/// A count the owner raises to bring the selected tab into view even though the selection
	/// didn't move (see [`TabBar::reveal`]).
	reveal: u64,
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
			on_double_click: None,
			on_double_click_blank: None,
			on_middle_click: None,
			on_reorder: None,
			on_hover: None,
			drop_target: None,
			focused: false,
			reveal: 0,
			suffix: None,
		}
	}

	/// Which tab is drawn as selected (0 = first).
	pub fn selected_index(mut self, index: usize) -> Self {
		self.selected = Some(index);
		self
	}

	/// The bar scrolls to the selected tab when the selection moves. Passing a higher `count`
	/// than last frame scrolls to it as well, for when the tab is already selected but has
	/// been scrolled out of sight.
	pub fn reveal(mut self, count: u64) -> Self {
		self.reveal = count;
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

	/// Run `handler` with a tab's position when it is double-clicked (only on its label if
	/// `on_double_click_blank` is set too). The first click of the pair still runs the
	/// `on_click` handler, so the tab is selected before this runs.
	pub fn on_double_click(
		mut self,
		handler: impl Fn(&usize, &mut Window, &mut App) + 'static,
	) -> Self {
		self.on_double_click = Some(Rc::new(handler));
		self
	}

	/// Run `handler` with a tab's position when it is double-clicked away from its label: on
	/// the empty space around the text or on its prefix. Double-clicks on the label still go
	/// to `on_double_click`.
	pub fn on_double_click_blank(
		mut self,
		handler: impl Fn(&usize, &mut Window, &mut App) + 'static,
	) -> Self {
		self.on_double_click_blank = Some(Rc::new(handler));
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

	/// Let tabs be dragged to a new place, and run `handler` when one is dropped somewhere new.
	pub fn on_reorder(
		mut self,
		handler: impl Fn(&TabMove, &mut Window, &mut App) + 'static,
	) -> Self {
		self.on_reorder = Some(Rc::new(handler));
		self
	}

	/// Run `handler` whenever the mouse enters or leaves a tab, even while a mouse button is
	/// held for a drag that started elsewhere (e.g. tracks dragged from the playlist).
	pub fn on_hover(
		mut self,
		handler: impl Fn(&TabHover, &mut Window, &mut App) + 'static,
	) -> Self {
		self.on_hover = Some(Rc::new(handler));
		self
	}

	/// Mark tab `index` (0 = first) as the place something being dragged will be dropped, with
	/// a colored line along its bottom. `None` marks no tab.
	pub fn drop_target(mut self, index: Option<usize>) -> Self {
		self.drop_target = index;
		self
	}

	/// Mark the selected tab with a colored line along its bottom, to show that the keyboard
	/// is on the tab bar.
	pub fn focused(mut self, focused: bool) -> Self {
		self.focused = focused;
		self
	}

	/// Something drawn after the tabs, outside the scrolling area.
	pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
		self.suffix = Some(suffix.into_any_element());
		self
	}
}

/// The colors of one tab.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TabColors {
	bg: Hsla,
	fg: Hsla,
	/// Color of the thin lines on the tab's left and right edges.
	edge: Hsla,
}

/// A selected tab is filled and outlined so it joins the content below; the others are
/// see-through with dimmer text, but keep their edge lines.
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
			edge: theme.border,
		}
	}
}

/// A tab being dragged is drawn solid with its edges showing, so it looks picked up and hides
/// the tabs it slides over.
fn lifted_tab_colors(selected: bool, theme: &Theme) -> TabColors {
	TabColors {
		bg: if selected {
			theme.tab_active
		} else {
			theme.tab_bar
		},
		fg: theme.foreground,
		edge: theme.border,
	}
}

/// What a tab bar remembers between frames: its scroll position and the tab press in
/// progress, if any. It lives in an entity (see `Window::use_keyed_state`) because the
/// `TabBar` itself is rebuilt from scratch every frame.
#[derive(Default)]
struct TabBarState {
	/// The scrolling row of tabs. It also reports where each tab was laid out last frame.
	scroll: ScrollHandle,
	/// Set from a left press on a tab until the button is released.
	press: Option<TabPress>,
	/// When the bar last scrolled by itself during a drag, to scroll by the time passed since.
	/// `None` when it isn't edge scrolling.
	last_edge_scroll: Option<Instant>,
	/// The tab that was selected last frame, to notice when the selection moves.
	last_selected: Option<usize>,
	/// The [`TabBar::reveal`] count of last frame, to notice when it goes up.
	last_reveal: u64,
	/// Where the left button last went down on a tab's label, to tell a click on the text from
	/// a click on the empty space around it.
	label_press: Option<Point<Pixels>>,
}

impl TabBarState {
	/// The left button went down on tab `index` with the mouse at `mouse_x`.
	fn press(&mut self, index: usize, tab_count: usize, mouse_x: f32) {
		// Measure every tab now; the drag needs their widths, and while a tab is being dragged
		// the layout no longer shows where they normally sit.
		let widths: Option<Vec<f32>> = (0..tab_count)
			.map(|i| {
				self.scroll
					.bounds_for_item(i)
					.map(|b| f32::from(b.size.width))
			})
			.collect();
		// No widths means the tabs haven't been drawn yet; there is nothing to drag.
		self.press = widths.map(|widths| TabPress {
			index,
			widths,
			start_x: mouse_x,
			start_scroll: f32::from(self.scroll.offset().x),
			mouse_x,
			dragging: false,
		});
	}

	/// How far the row is scrolled right now (0 or negative, in pixels).
	fn scroll_x(&self) -> f32 {
		f32::from(self.scroll.offset().x)
	}

	/// While a tab is dragged with the mouse at `mouse_x`, scroll the row if the mouse is near
	/// an end of the bar. Returns true if it should run again next frame: it is scrolling, or
	/// just started its clock. Once the row reaches its end it stops asking for frames.
	fn edge_scroll(&mut self, mouse_x: f32, now: Instant) -> bool {
		let view = self.scroll.bounds();
		let view_left = f32::from(view.origin.x);
		let speed = edge_scroll_speed(mouse_x, view_left, view_left + f32::from(view.size.width));
		if speed == 0.0 {
			self.last_edge_scroll = None;
			return false;
		}
		// The first frame only starts the clock; after that, move by the time that passed.
		let seconds = self
			.last_edge_scroll
			.map_or(0.0, |last| now.duration_since(last).as_secs_f32())
			.min(MAX_EDGE_SCROLL_STEP);
		self.last_edge_scroll = Some(now);
		let max_scroll = f32::from(self.scroll.max_offset().x);
		let before = self.scroll_x();
		let x = scrolled_by(before, speed * seconds, max_scroll);
		let y = self.scroll.offset().y;
		self.scroll.set_offset(point(px(x), y));
		x != before || seconds == 0.0
	}
}

/// How fast the bar should scroll by itself while a tab is dragged with the mouse at
/// `mouse_x`, given where the visible part of the bar starts and ends (all in window pixels).
/// Negative scrolls back towards the first tab, positive on towards the last, 0 not at all.
/// The deeper the mouse is in the edge zone, the faster; past the end, full speed.
/// The playlist's track list uses the same rule up and down while rows are dragged.
pub(crate) fn edge_scroll_speed(mouse_x: f32, view_left: f32, view_right: f32) -> f32 {
	// On a very narrow bar the two zones would overlap; keep them to a quarter each.
	let zone = EDGE_ZONE.min((view_right - view_left) / 4.0);
	if zone <= 0.0 {
		return 0.0;
	}
	let into_left = view_left + zone - mouse_x;
	let into_right = mouse_x - (view_right - zone);
	if into_left > 0.0 {
		-EDGE_SCROLL_SPEED * (into_left / zone).min(1.0)
	} else if into_right > 0.0 {
		EDGE_SCROLL_SPEED * (into_right / zone).min(1.0)
	} else {
		0.0
	}
}

/// The row's scroll offset after moving `distance` pixels on towards the last tab (negative:
/// back towards the first). Offsets run from 0 (scrolled to the start) down to `-max_scroll`
/// (scrolled to the end), and the result stays in that range.
pub(crate) fn scrolled_by(offset: f32, distance: f32, max_scroll: f32) -> f32 {
	(offset - distance).clamp(-max_scroll.max(0.0), 0.0)
}

/// One press on a tab, which turns into a drag once the mouse moves far enough.
///
/// Positions are in pixels. "Row positions" are measured from the left edge of the first tab,
/// so they don't change when the row scrolls.
#[derive(Debug, Clone, PartialEq)]
struct TabPress {
	/// The tab that was pressed.
	index: usize,
	/// Every tab's width when the press began.
	widths: Vec<f32>,
	/// The mouse's x position in the window when the press began.
	start_x: f32,
	/// How far the row was scrolled when the press began.
	start_scroll: f32,
	/// The mouse's latest x position in the window.
	mouse_x: f32,
	/// Whether the mouse has moved far enough for this to be a drag rather than a click.
	dragging: bool,
}

impl TabPress {
	/// The mouse moved to `x`. Starts the drag once it has gone far enough; after that the
	/// drag continues even if the mouse comes back.
	fn follow(&mut self, x: f32) {
		self.mouse_x = x;
		if (x - self.start_x).abs() >= DRAG_THRESHOLD {
			self.dragging = true;
		}
	}

	/// Row position of tab `index`'s left edge, in the order the tabs had before the drag.
	fn left_of(&self, index: usize) -> f32 {
		self.widths[..index].iter().sum()
	}

	/// Row position of the dragged tab's left edge, with the row scrolled to `scroll_x`. The tab
	/// keeps the same spot under the mouse, whether the mouse moves or the row scrolls under it,
	/// but never leaves the row.
	fn dragged_left(&self, scroll_x: f32) -> f32 {
		// Mouse position measured along the row, now and at the press.
		let mouse_now = self.mouse_x - scroll_x;
		let mouse_then = self.start_x - self.start_scroll;
		let left = self.left_of(self.index) + (mouse_now - mouse_then);
		let total: f32 = self.widths.iter().sum();
		let furthest = (total - self.widths[self.index]).max(0.0);
		left.clamp(0.0, furthest)
	}

	/// Where the dragged tab would land if dropped now. It has passed a tab once its leading
	/// edge (the right edge when moving right, the left edge when moving left) crosses that
	/// tab's middle. Using the edge rather than its own middle lets a wide tab pass a narrow
	/// one at the very end of the row.
	fn drop_index(&self, scroll_x: f32) -> usize {
		let left = self.dragged_left(scroll_x);
		let right = left + self.widths[self.index];
		let middle_of = |i: usize| self.left_of(i) + self.widths[i] / 2.0;
		let passed_left = (0..self.index).filter(|&i| left < middle_of(i)).count();
		let passed_right = (self.index + 1..self.widths.len())
			.filter(|&i| right > middle_of(i))
			.count();
		self.index - passed_left + passed_right
	}
}

/// True if a click was really the end of a drag (the mouse moved between press and release),
/// so it shouldn't also select the tab.
fn click_was_drag(event: &ClickEvent) -> bool {
	match event {
		ClickEvent::Mouse(click) => {
			let moved = click.up.position.x - click.down.position.x;
			f32::from(moved).abs() >= DRAG_THRESHOLD
		}
		ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => false,
	}
}

/// Listen to every mouse move and release in the window, not just those over the tab bar, so a
/// drag keeps working when the mouse strays off it. Like the slider, these are added on every
/// frame (GPUI clears them each frame) and do nothing unless a tab was pressed.
fn follow_mouse(
	state: &Entity<TabBarState>,
	tab_count: usize,
	on_reorder: Option<TabMoveHandler>,
	window: &mut Window,
) {
	let moving = state.clone();
	window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
		if phase != DispatchPhase::Bubble || event.pressed_button != Some(MouseButton::Left) {
			return;
		}
		moving.update(cx, |s, cx| {
			if let Some(press) = s.press.as_mut() {
				press.follow(f32::from(event.position.x));
				if press.dragging {
					cx.notify();
				}
			}
		});
	});
	let releasing = state.clone();
	window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
		if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
			return;
		}
		// Finish the press first, then run the handler, so the state isn't still borrowed while
		// the handler changes other things.
		let dropped = releasing.update(cx, |s, cx| {
			let press = s.press.take()?;
			cx.notify();
			// A tab opened or closed during the drag makes the measured widths meaningless.
			let still_valid = press.dragging && press.widths.len() == tab_count;
			still_valid.then(|| TabMove {
				from: press.index,
				to: press.drop_index(s.scroll_x()),
			})
		});
		if let (Some(tab_move), Some(handler)) = (dropped, on_reorder.as_ref())
			&& tab_move.from != tab_move.to
		{
			handler(&tab_move, window, cx);
		}
	});
}

impl RenderOnce for TabBar {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		let state = window.use_keyed_state(self.id.clone(), cx, |_, _| TabBarState::default());
		let scroll = state.read(cx).scroll.clone();
		let tab_count = self.tabs.len();
		// When the selection moves (e.g. with the arrow keys), scroll the bar the least that
		// brings the selected tab into view. Nothing happens if it is already visible.
		// The owner can ask for the same with a new reveal count.
		let (last_selected, last_reveal) = {
			let s = state.read(cx);
			(s.last_selected, s.last_reveal)
		};
		if last_selected != self.selected || last_reveal != self.reveal {
			if let Some(selected) = self.selected {
				scroll.scroll_to_item(selected);
			}
			state.update(cx, |s, _| {
				s.last_selected = self.selected;
				s.last_reveal = self.reveal;
			});
		}
		// The press in progress, if it has become a drag of one of today's tabs.
		let drag = state
			.read(cx)
			.press
			.clone()
			.filter(|p| p.dragging && p.widths.len() == tab_count && self.on_reorder.is_some());
		let dragged_index = drag.as_ref().map(|d| d.index);

		// Near an end of the bar, scroll it by itself, and draw again next frame to keep going
		// even if the mouse doesn't move. This happens before the tabs are placed, so the
		// dragged tab is drawn against this frame's scroll position and stays under the mouse.
		let edge_scrolling = match &drag {
			Some(drag) => state.update(cx, |s, _| s.edge_scroll(drag.mouse_x, Instant::now())),
			None => {
				if state.read(cx).last_edge_scroll.is_some() {
					state.update(cx, |s, _| s.last_edge_scroll = None);
				}
				false
			}
		};
		if edge_scrolling {
			window.request_animation_frame();
		}

		let theme = cx.theme();
		let (bar_bg, border, hover_fg) = (theme.tab_bar, theme.border, theme.foreground);
		let drop_line = theme.primary;
		let hover_bg = theme.list_hover;
		let has_suffix = self.suffix.is_some();
		let can_reorder = self.on_reorder.is_some();

		let mut tabs: Vec<AnyElement> = self
			.tabs
			.into_iter()
			.enumerate()
			.map(|(index, tab)| {
				let selected = self.selected == Some(index);
				let lifted = dragged_index == Some(index);
				let colors = if lifted {
					lifted_tab_colors(selected, cx.theme())
				} else {
					tab_colors(selected, cx.theme())
				};
				let on_click = self.on_click.clone();
				let on_double_click = self.on_double_click.clone();
				let on_double_click_blank = self.on_double_click_blank.clone();
				let has_click_handler = on_click.is_some()
					|| on_double_click.is_some()
					|| on_double_click_blank.is_some();
				let on_middle_click = self.on_middle_click.clone();
				let on_hover = self.on_hover.clone();
				let is_drop_target = self.drop_target == Some(index) || (self.focused && selected);
				let press_state = state.clone();
				let click_state = state.clone();
				let label_state = state.clone();
				// With a separate handler for double-clicks off the label, the label notes
				// where it was pressed so the click can tell which part was hit.
				let label = match (tab.label, on_double_click_blank.is_some()) {
					(Some(label), true) => Some(
						div()
							// The wrapper must be allowed to shrink inside a capped tab:
							// its automatic min size is the label's min-content, the whole
							// unwrapped name, which would spill it over neighbouring tabs.
							// A tab is only as wide as its content, so there is no spare
							// width for the label to grow into here.
							.min_w_0()
							.on_mouse_down(MouseButton::Left, move |event, _, cx| {
								let at = event.position;
								label_state.update(cx, |s, _| s.label_press = Some(at));
							})
							.child(label)
							.into_any_element(),
					),
					(label, _) => label,
				};
				h_flex()
					.id(("tab", index))
					.relative()
					// Each tab is exactly as wide as its content, capped at
					// `TAB_MAX_WIDTH`: a short name gets a snug tab, a long name a
					// capped one (the label truncates or slides). The bar scrolls when
					// the tabs together are wider than the row.
					.flex_shrink_0()
					.max_w(rems_from_px(TAB_MAX_WIDTH))
					.h(rems_from_px(TAB_HEIGHT))
					.px(rems_from_px(TAB_PADDING_X))
					.gap_1()
					.text_sm()
					.whitespace_nowrap()
					.bg(colors.bg)
					.text_color(colors.fg)
					.border_l_1()
					.border_r_1()
					.border_color(colors.edge)
					.when(!selected && !lifted, |t| {
						t.hover(|s| s.bg(hover_bg).text_color(hover_fg))
					})
					.when(lifted, |t| t.shadow_md().cursor_grabbing())
					// Every left press might start a drag; `follow_mouse` takes it from here.
					.when(can_reorder, |t| {
						t.on_mouse_down(MouseButton::Left, move |event, _, cx| {
							let x = f32::from(event.position.x);
							press_state.update(cx, |s, _| s.press(index, tab_count, x));
						})
					})
					.when(has_click_handler, |t| {
						t.on_click(move |event, window, cx| {
							// Dropping a dragged tab isn't a click on it.
							if click_was_drag(event) {
								return;
							}
							// The second click of a double-click goes to `on_double_click`
							// (if set), or to `on_double_click_blank` if it missed the label;
							// every other click goes to `on_click`.
							let handler = if event.click_count() == 2 {
								let on_label = match event {
									ClickEvent::Mouse(click) => {
										click_state.read(cx).label_press
											== Some(click.down.position)
									}
									ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
								};
								let double = if on_label {
									on_double_click.as_ref()
								} else {
									on_double_click_blank.as_ref().or(on_double_click.as_ref())
								};
								double.or(on_click.as_ref())
							} else {
								on_click.as_ref()
							};
							if let Some(handler) = handler {
								handler(&index, window, cx)
							}
						})
					})
					// GPUI's `on_click` only reacts to the left button, so the middle button
					// gets its own listener. It fires on release, like a normal click.
					.when_some(on_middle_click, |t, handler| {
						t.on_mouse_up(MouseButton::Middle, move |_, window, cx| {
							handler(&index, window, cx)
						})
					})
					.when_some(on_hover, |t, handler| {
						t.on_hover(move |hovered, window, cx| {
							let hover = TabHover {
								index,
								hovered: *hovered,
							};
							handler(&hover, window, cx)
						})
					})
					// The same 2 px line the playlist uses to show where dragged rows will land.
					.when(is_drop_target, |t| {
						t.child(
							div()
								.absolute()
								.left_0()
								.bottom_0()
								.w_full()
								.h(px(2.))
								.bg(drop_line),
						)
					})
					.children(tab.prefix)
					.children(label)
					.children(tab.suffix)
					.into_any_element()
			})
			.collect();

		// While dragging, the dragged tab leaves the row and floats above it under the mouse,
		// and an empty gap of its width opens where it would land. It goes last so it is
		// painted over the tabs it slides across.
		if let Some(drag) = &drag {
			let scroll_x = f32::from(scroll.offset().x);
			let dragged = tabs.remove(drag.index);
			let gap = div()
				.flex_shrink_0()
				.h(rems_from_px(TAB_HEIGHT))
				.w(px(drag.widths[drag.index]));
			tabs.insert(drag.drop_index(scroll_x), gap.into_any_element());
			tabs.push(
				div()
					.absolute()
					.top_0()
					.left(px(drag.dragged_left(scroll_x)))
					.child(dragged)
					.into_any_element(),
			);
		}

		let on_reorder = self.on_reorder.clone();
		let listening = state.clone();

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
			// An invisible layer that, while a tab is pressed, follows the mouse anywhere in
			// the window.
			.when(can_reorder, |bar| {
				bar.child(
					canvas(
						|_, _, _| {},
						move |_, _, window, _| {
							follow_mouse(&listening, tab_count, on_reorder, window)
						},
					)
					.absolute()
					.size_full(),
				)
			})
			.child(
				h_flex()
					.id("tabs")
					.relative()
					.flex_1()
					.min_w_0()
					.overflow_x_scroll()
					.track_scroll(&scroll)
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
		Theme::from_colors(true, |_| None)
	}

	#[test]
	fn selected_tab_is_filled_and_outlined() {
		let theme = theme();
		let colors = tab_colors(true, &theme);
		assert_eq!(colors.bg, theme.tab_active);
		assert_eq!(colors.edge, theme.border);
		assert_eq!(colors.fg, theme.foreground);
	}

	/// A press on tab `index` of three tabs 100, 50 and 80 pixels wide, made with the mouse at
	/// x = 500 and the row not scrolled.
	fn press_on(index: usize) -> TabPress {
		TabPress {
			index,
			widths: vec![100.0, 50.0, 80.0],
			start_x: 500.0,
			start_scroll: 0.0,
			mouse_x: 500.0,
			dragging: false,
		}
	}

	#[test]
	fn small_wobbles_stay_a_click() {
		let mut press = press_on(0);
		press.follow(503.0);
		assert!(!press.dragging);
		press.follow(506.0);
		assert!(press.dragging);
		press.follow(500.0);
		assert!(
			press.dragging,
			"once dragging, coming back doesn't cancel it"
		);
	}

	#[test]
	fn dragged_tab_follows_the_mouse_but_stays_in_the_row() {
		let mut press = press_on(1); // starts at 100
		press.follow(530.0);
		assert_eq!(press.dragged_left(0.0), 130.0);
		press.follow(0.0);
		assert_eq!(
			press.dragged_left(0.0),
			0.0,
			"stops at the first tab's edge"
		);
		press.follow(900.0);
		assert_eq!(
			press.dragged_left(0.0),
			180.0,
			"stops at the last tab's edge"
		);
	}

	#[test]
	fn scrolling_keeps_the_dragged_tab_under_the_mouse() {
		let mut press = press_on(0);
		press.follow(520.0);
		// Scrolling the row 40 px further right moves the tabs 40 px left under a still mouse,
		// so the dragged tab is now 40 px further along the row.
		assert_eq!(press.dragged_left(-40.0), 60.0);
	}

	#[test]
	fn drop_index_counts_the_tabs_whose_middle_was_crossed() {
		// The other tabs' middles are at 125 (tab 1) and 190 (tab 2).
		let mut press = press_on(0);
		press.follow(520.0); // right edge at 120
		assert_eq!(press.drop_index(0.0), 0);
		press.follow(530.0); // right edge at 130, past tab 1's middle
		assert_eq!(press.drop_index(0.0), 1);
		// As far right as it goes: the wide tab still gets past the narrower last one.
		press.follow(900.0);
		assert_eq!(press.drop_index(0.0), 2);

		// Tab 0's middle is at 50.
		let mut press = press_on(2);
		press.follow(420.0); // left edge at 70, past tab 1's middle
		assert_eq!(press.drop_index(0.0), 1);
		press.follow(0.0);
		assert_eq!(press.drop_index(0.0), 0);
	}

	#[test]
	fn edge_scrolling_speeds_up_towards_the_ends() {
		// A bar visible from x = 100 to x = 500, so the zones are 100..148 and 452..500.
		let speed = |x| edge_scroll_speed(x, 100.0, 500.0);
		assert_eq!(speed(300.0), 0.0, "middle of the bar: no scrolling");
		assert_eq!(speed(148.0), 0.0, "just outside the zone");
		assert_eq!(
			speed(124.0),
			-EDGE_SCROLL_SPEED / 2.0,
			"halfway in: half speed back"
		);
		assert_eq!(
			speed(476.0),
			EDGE_SCROLL_SPEED / 2.0,
			"halfway in: half speed on"
		);
		assert_eq!(speed(0.0), -EDGE_SCROLL_SPEED, "past the start: full speed");
		assert_eq!(speed(900.0), EDGE_SCROLL_SPEED, "past the end: full speed");
	}

	#[test]
	fn edge_zones_shrink_on_a_narrow_bar() {
		// 80 px wide: zones of 20 px each, so the middle still doesn't scroll.
		assert_eq!(edge_scroll_speed(140.0, 100.0, 180.0), 0.0);
		assert_eq!(edge_scroll_speed(100.0, 100.0, 180.0), -EDGE_SCROLL_SPEED);
		assert_eq!(
			edge_scroll_speed(50.0, 50.0, 50.0),
			0.0,
			"zero width: no scrolling"
		);
	}

	#[test]
	fn scrolling_stops_at_the_ends_of_the_row() {
		assert_eq!(
			scrolled_by(-100.0, 30.0, 300.0),
			-130.0,
			"on towards the last tab"
		);
		assert_eq!(
			scrolled_by(-100.0, -30.0, 300.0),
			-70.0,
			"back towards the first"
		);
		assert_eq!(scrolled_by(-10.0, -30.0, 300.0), 0.0, "stops at the start");
		assert_eq!(scrolled_by(-290.0, 30.0, 300.0), -300.0, "stops at the end");
		assert_eq!(
			scrolled_by(0.0, 30.0, 0.0),
			0.0,
			"nothing to scroll when all tabs fit"
		);
	}

	#[test]
	fn other_tabs_are_see_through_and_dimmer() {
		let theme = theme();
		let colors = tab_colors(false, &theme);
		assert_eq!(colors.bg.a, 0.0);
		assert_eq!(colors.edge, theme.border, "edges show without hovering");
		assert_eq!(colors.fg, theme.muted_foreground);
	}
}
