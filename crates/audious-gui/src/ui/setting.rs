//! A settings form: pages listed in a sidebar, each page made of titled groups of rows.
//!
//! ```ignore
//! Settings::new("settings")
//! .sidebar_width(rems_from_px(180.))
//! .page(
//! SettingPage::new("Playlist").group(
//! SettingGroup::new()
//! .title("Playback order")
//! .item(SettingItem::new("Shuffle", SettingField::switch(get, set))),
//! ),
//! )
//! ```
//!
//! A row shows a title (and optional description) on the left and a *field* on the right: a
//! switch, a drop-down, a number, or anything custom. Fields read their value from the app each
//! time they are drawn (`get`) and write changes back straight away (`set`), so there is no
//! "Save" button.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
	AbsoluteLength, AnyElement, App, Corner, Div, ElementId, Entity, FocusHandle, FontWeight,
	InteractiveElement, IntoElement, KeyBinding, ParentElement, RenderOnce, ScrollHandle,
	SharedString, Stateful, StatefulInteractiveElement, Styled, Window, actions, div,
	prelude::FluentBuilder, px, rems,
};

use super::button::Button;
use super::menu::PopupMenuItem;
use super::overlay::{FocusNext, FocusPrevious};
use super::rems_from_px;
use super::reveal::reveal_when_focused;
use super::switch::Switch;
use super::{ActiveTheme, Icon, IconName, Scrollbar, Theme, h_flex, v_flex};

actions!(
	audious_setting,
	[Activate, Decrease, Increase, PreviousPage, NextPage]
);

/// The key context of a row or sidebar tab that can take keyboard focus.
const FIELD_CONTEXT: &str = "AudiousField";

/// Like [`FIELD_CONTEXT`] for upright sliders: Up/Down change the value, Left/Right move to the
/// neighbouring control.
const VERTICAL_FIELD_CONTEXT: &str = "AudiousVerticalField";

/// A frame that can take keyboard focus, for popups with their own layout (the equalizer).
/// Put the control inside it and add `on_action` handlers for [`Activate`], [`Increase`] and
/// [`Decrease`]. `handle` must be a tab stop (`cx.focus_handle().tab_stop(true)`). It is
/// highlighted while focused. `vertical` picks the upright-slider keys.
pub fn focus_frame(
	id: impl Into<ElementId>,
	handle: &FocusHandle,
	vertical: bool,
	window: &Window,
	cx: &App,
) -> Stateful<Div> {
	let context = if vertical {
		VERTICAL_FIELD_CONTEXT
	} else {
		FIELD_CONTEXT
	};
	div()
		.id(id)
		.key_context(context)
		.track_focus(handle)
		.rounded_md()
		.when(handle.is_focused(window), |frame| {
			frame.bg(cx.theme().list_hover)
		})
}

/// The keyed-state name of the flag that hands keyboard focus to a page's first row.
const FOCUS_FIRST_ROW: &str = "settings-focus-first-row";

/// Q/E switch pages anywhere in a dialog, except while typing in a text box.
const PAGE_KEYS_CONTEXT: &str = "AudiousDialog && !AudiousInput";

/// Binds the keys for a focused row: W/S or ↑/↓ move to the previous/next row (Tab and
/// Shift+Tab do the same, bound by the dialog), Space/Enter/F flip a switch or open a
/// drop-down, A/D or ←/→ change a number or slider. Q/E open the previous/next page of a
/// form with a sidebar. Call once at startup.
pub fn init(cx: &mut App) {
	cx.bind_keys([
		KeyBinding::new("q", PreviousPage, Some(PAGE_KEYS_CONTEXT)),
		KeyBinding::new("e", NextPage, Some(PAGE_KEYS_CONTEXT)),
	]);
	let context = Some(FIELD_CONTEXT);
	cx.bind_keys([
		KeyBinding::new("w", FocusPrevious, context),
		KeyBinding::new("up", FocusPrevious, context),
		KeyBinding::new("s", FocusNext, context),
		KeyBinding::new("down", FocusNext, context),
		KeyBinding::new("space", Activate, context),
		KeyBinding::new("enter", Activate, context),
		KeyBinding::new("f", Activate, context),
		KeyBinding::new("a", Decrease, context),
		KeyBinding::new("left", Decrease, context),
		KeyBinding::new("d", Increase, context),
		KeyBinding::new("right", Increase, context),
	]);
	let upright = Some(VERTICAL_FIELD_CONTEXT);
	cx.bind_keys([
		KeyBinding::new("w", Increase, upright),
		KeyBinding::new("up", Increase, upright),
		KeyBinding::new("s", Decrease, upright),
		KeyBinding::new("down", Decrease, upright),
		KeyBinding::new("a", FocusPrevious, upright),
		KeyBinding::new("left", FocusPrevious, upright),
		KeyBinding::new("d", FocusNext, upright),
		KeyBinding::new("right", FocusNext, upright),
	]);
}

/// Space kept clear on the right of a settings page for its scrollbar, in pixels.
const SCROLLBAR_ROOM: f32 = 16.0;

/// The tallest a drop-down's list gets before it scrolls (for long device lists).
const DROPDOWN_MAX_HEIGHT: f32 = 300.0;

/// Reads a field's current value from the app.
type Getter<T> = Rc<dyn Fn(&App) -> T>;
/// Writes a new value back.
type Setter<T> = Rc<dyn Fn(T, &mut App)>;
/// Draws custom content.
type RenderFn = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
/// What a row does when Space or Enter is pressed on it.
type ActivateHandler = Rc<dyn Fn(&mut Window, &mut App)>;
/// What a row does when Right (`true`) or Left (`false`) is pressed on it.
type StepHandler = Rc<dyn Fn(bool, &mut App)>;
/// A drop-down's choices as `(id, label)`.
type Options = Rc<Vec<(SharedString, SharedString)>>;

/// Limits for [`SettingField::number_input`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberFieldOptions {
	pub min: f64,
	pub max: f64,
	pub step: f64,
}

/// The control on the right of a settings row.
pub enum SettingField {
	Switch {
		get: Getter<bool>,
		set: Setter<bool>,
	},
	Dropdown {
		options: Options,
		get: Getter<SharedString>,
		set: Setter<SharedString>,
		/// Limit the list's height and let it scroll.
		scrollable: bool,
	},
	Number {
		options: NumberFieldOptions,
		get: Getter<f64>,
		set: Setter<f64>,
	},
	Custom(RenderFn),
}

impl SettingField {
	/// An on/off switch.
	pub fn switch(
		get: impl Fn(&App) -> bool + 'static,
		set: impl Fn(bool, &mut App) + 'static,
	) -> Self {
		Self::Switch {
			get: Rc::new(get),
			set: Rc::new(set),
		}
	}

	/// A drop-down of `(id, label)` choices; `get` and `set` work with the ids.
	pub fn dropdown(
		options: Vec<(SharedString, SharedString)>,
		get: impl Fn(&App) -> SharedString + 'static,
		set: impl Fn(SharedString, &mut App) + 'static,
	) -> Self {
		Self::Dropdown {
			options: Rc::new(options),
			get: Rc::new(get),
			set: Rc::new(set),
			scrollable: false,
		}
	}

	/// Like [`Self::dropdown`], for long lists: the list scrolls.
	pub fn scrollable_dropdown(
		options: Vec<(SharedString, SharedString)>,
		get: impl Fn(&App) -> SharedString + 'static,
		set: impl Fn(SharedString, &mut App) + 'static,
	) -> Self {
		match Self::dropdown(options, get, set) {
			Self::Dropdown {
				options, get, set, ..
			} => Self::Dropdown {
				options,
				get,
				set,
				scrollable: true,
			},
			other => other,
		}
	}

	/// A number with − and + buttons, kept within `options`.
	pub fn number_input(
		options: NumberFieldOptions,
		get: impl Fn(&App) -> f64 + 'static,
		set: impl Fn(f64, &mut App) + 'static,
	) -> Self {
		Self::Number {
			options,
			get: Rc::new(get),
			set: Rc::new(set),
		}
	}

	/// Anything else, drawn by `render` (e.g. a button).
	pub fn render<E: IntoElement>(render: impl Fn(&mut Window, &mut App) -> E + 'static) -> Self {
		Self::Custom(Rc::new(move |window, cx| {
			render(window, cx).into_any_element()
		}))
	}
}

/// What a row contains.
enum ItemKind {
	/// A title on the left and a field on the right.
	Row {
		title: SharedString,
		field: SettingField,
	},
	/// Custom content across the whole row, given the page's scroll handle.
	Custom(PageRenderFn),
}

/// Draws a row's custom content; it gets the scroll handle of the page it is on.
type PageRenderFn = Rc<dyn Fn(&ScrollHandle, &mut Window, &mut App) -> AnyElement>;

/// One row of a settings group.
pub struct SettingItem {
	kind: ItemKind,
	description: Option<SharedString>,
	disabled: bool,
	/// For custom fields: what Left and Right do while the row has keyboard focus.
	step: Option<StepHandler>,
	/// Whether the row takes keyboard focus as it is drawn (see [`SettingItem::take_focus`]).
	take_focus: bool,
}

impl SettingItem {
	/// A row with `title` on the left and `field` on the right.
	pub fn new(title: impl Into<SharedString>, field: SettingField) -> Self {
		Self {
			kind: ItemKind::Row {
				title: title.into(),
				field,
			},
			description: None,
			disabled: false,
			step: None,
			take_focus: false,
		}
	}

	/// A row filled with custom content, drawn by `render`.
	pub fn render<E: IntoElement>(render: impl Fn(&mut Window, &mut App) -> E + 'static) -> Self {
		Self::render_in_page(move |_, window, cx| render(window, cx))
	}

	/// Like [`Self::render`], for content with its own focusable parts: `render` also gets the
	/// page's scroll handle, to scroll a part that receives keyboard focus into view (see
	/// [`super::reveal::reveal_when_focused`]).
	pub fn render_in_page<E: IntoElement>(
		render: impl Fn(&ScrollHandle, &mut Window, &mut App) -> E + 'static,
	) -> Self {
		Self {
			kind: ItemKind::Custom(Rc::new(move |scroll, window, cx| {
				render(scroll, window, cx).into_any_element()
			})),
			description: None,
			disabled: false,
			step: None,
			take_focus: false,
		}
	}

	/// For a row with a custom field: call `handler` with `true` for Right and `false` for Left
	/// while the row has keyboard focus (e.g. to move a slider).
	pub fn on_step(mut self, handler: impl Fn(bool, &mut App) + 'static) -> Self {
		self.step = Some(Rc::new(handler));
		self
	}

	/// A line of grey text under the title.
	pub fn description(mut self, text: impl Into<SharedString>) -> Self {
		self.description = Some(text.into());
		self
	}

	/// Fade the row and ignore its field (for features that aren't built yet).
	pub fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}

	/// With `take` true, put the keyboard on the row as it is drawn (if it can take focus),
	/// e.g. to give it back to the row that opened a popup once the popup closes. Pass `true`
	/// for one frame only, or the row keeps pulling the focus back.
	pub fn take_focus(mut self, take: bool) -> Self {
		self.take_focus = take;
		self
	}
}

/// A titled box of rows.
#[derive(Default)]
pub struct SettingGroup {
	title: Option<SharedString>,
	description: Option<SharedString>,
	items: Vec<SettingItem>,
}

impl SettingGroup {
	/// An empty group.
	pub fn new() -> Self {
		Self::default()
	}

	/// The heading above the box.
	pub fn title(mut self, title: impl Into<SharedString>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Grey text under the heading.
	pub fn description(mut self, text: impl Into<SharedString>) -> Self {
		self.description = Some(text.into());
		self
	}

	/// Add a row.
	pub fn item(mut self, item: SettingItem) -> Self {
		self.items.push(item);
		self
	}
}

/// The page heading's line height in rems: GPUI's default 1.618 times `text_lg` (1.125 rem).
const HEADING_LINE_HEIGHT: f32 = 1.125 * 1.618;

/// One page, listed in the sidebar.
pub struct SettingPage {
	title: SharedString,
	show_heading: bool,
	/// Text for the heading when it should differ from the sidebar name (see [`Self::heading`]).
	heading: Option<SharedString>,
	/// A short aside beside the heading (see [`Self::heading_note`]).
	heading_note: Option<SharedString>,
	groups: Vec<SettingGroup>,
	/// The sidebar section the page is listed under, if any (see [`Self::in_section`]).
	section: Option<SharedString>,
}

/// Lets pages be built with `.when(condition, |page| ...)`.
impl FluentBuilder for SettingPage {}

impl SettingPage {
	/// An empty page called `title`.
	pub fn new(title: impl Into<SharedString>) -> Self {
		Self {
			title: title.into(),
			show_heading: true,
			heading: None,
			heading_note: None,
			groups: Vec::new(),
			section: None,
		}
	}

	/// List the page under a sidebar heading called `section`, which opens and closes to show
	/// or hide its pages. Pages of one section must be added one after another.
	pub fn in_section(mut self, section: impl Into<SharedString>) -> Self {
		self.section = Some(section.into());
		self
	}

	/// Leave out the page's heading, for a popup whose own title already says what the page is.
	pub fn hide_heading(mut self) -> Self {
		self.show_heading = false;
		self
	}

	/// Show `heading` at the top of the page instead of the page's sidebar name.
	pub fn heading(mut self, heading: impl Into<SharedString>) -> Self {
		self.heading = Some(heading.into());
		self
	}

	/// A short aside shown in smaller, muted italics to the right of the heading, like a
	/// popup's title note.
	pub fn heading_note(mut self, note: impl Into<SharedString>) -> Self {
		self.heading_note = Some(note.into());
		self
	}

	/// Add a group.
	pub fn group(mut self, group: SettingGroup) -> Self {
		self.groups.push(group);
		self
	}
}

/// The whole form: a sidebar of pages and the selected page.
#[derive(IntoElement)]
pub struct Settings {
	id: ElementId,
	sidebar_width: AbsoluteLength,
	pages: Vec<SettingPage>,
	/// Title of the page shown when the form first appears. `None` shows the first page.
	initial_page: Option<SharedString>,
	/// Keep every sidebar section open, so no page is hidden (see [`Self::sections_always_open`]).
	sections_always_open: bool,
}

impl Settings {
	/// An empty form. `id` must be unique; it is also how the form remembers the open page.
	pub fn new(id: impl Into<ElementId>) -> Self {
		Self {
			id: id.into(),
			sidebar_width: rems_from_px(180.).into(),
			pages: Vec::new(),
			initial_page: None,
			sections_always_open: false,
		}
	}

	/// Show the page called `title` when the form first appears, instead of the first page.
	pub fn initial_page(mut self, title: impl Into<SharedString>) -> Self {
		self.initial_page = Some(title.into());
		self
	}

	/// Width of the page list on the left.
	pub fn sidebar_width(mut self, width: impl Into<AbsoluteLength>) -> Self {
		self.sidebar_width = width.into();
		self
	}

	/// Keep every sidebar section open, so all pages are listed and reachable with the
	/// keyboard (used by accessible mode). Clicking a heading then just opens its first page.
	pub fn sections_always_open(mut self, always: bool) -> Self {
		self.sections_always_open = always;
		self
	}

	/// Add a page.
	pub fn page(mut self, page: SettingPage) -> Self {
		self.pages.push(page);
		self
	}
}

/// Which page is open. Kept in per-window state, so it survives redraws.
struct OpenPage(usize);

/// The sidebar sections that are open (showing their pages), by title. Kept like [`OpenPage`].
struct OpenSections(Vec<SharedString>);

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq)]
enum SidebarRow {
	/// The tab of page `index`. `nested` when it sits inside a section.
	Page { index: usize, nested: bool },
	/// A section's heading. `first` is the section's first page.
	Section {
		title: SharedString,
		first: usize,
		open: bool,
	},
}

/// Whether the sidebar section `title` shows its pages: always when `always_open` is set,
/// otherwise when the user has opened it (it is in `opened`).
fn section_is_open(always_open: bool, opened: &[SharedString], title: &SharedString) -> bool {
	always_open || opened.contains(title)
}

/// The sidebar's rows for pages in the sections `sections` (one per page, in order): a
/// heading where each section starts, then its pages only if `is_open` says it is open.
/// Pages outside any section are always listed.
fn sidebar_rows(
	sections: &[Option<SharedString>],
	is_open: impl Fn(&SharedString) -> bool,
) -> Vec<SidebarRow> {
	let mut rows = Vec::new();
	let mut previous: Option<&SharedString> = None;
	for (index, section) in sections.iter().enumerate() {
		let Some(title) = section else {
			previous = None;
			rows.push(SidebarRow::Page {
				index,
				nested: false,
			});
			continue;
		};
		let open = is_open(title);
		if previous != Some(title) {
			rows.push(SidebarRow::Section {
				title: title.clone(),
				first: index,
				open,
			});
		}
		previous = Some(title);
		if open {
			rows.push(SidebarRow::Page {
				index,
				nested: true,
			});
		}
	}
	rows
}

impl RenderOnce for Settings {
	fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
		let theme = cx.theme().clone();
		let first = self
			.initial_page
			.as_ref()
			.and_then(|title| self.pages.iter().position(|page| &page.title == title))
			.unwrap_or(0);
		let open = window.use_keyed_state(self.id.clone(), cx, |_, _| OpenPage(first));
		let selected = open.read(cx).0.min(self.pages.len().saturating_sub(1));
		// The page's scroll position and whether its scrollbar is held, kept between redraws
		// like the open page.
		let scroll = window
			.use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| ScrollHandle::new())
			.read(cx)
			.clone();
		let dragging = window
			.use_keyed_state((self.id.clone(), "scroll-dragging"), cx, |_, _| {
				Rc::new(Cell::new(false))
			})
			.read(cx)
			.clone();

		// Set when a page is opened from the keyboard; see `show_page`.
		let focus_first_row = focus_first_row_flag(window, cx);
		// The sidebar tabs' keyboard focus, one per page, kept between redraws. They are not tab
		// stops: Tab and W/S move through the open page's rows, and Q/E change the page.
		let tabs: Rc<[FocusHandle]> = (0..self.pages.len())
			.map(|index| {
				window
					.use_keyed_state(("settings-page-focus", index), cx, |_, cx| {
						cx.focus_handle().tab_stop(false)
					})
					.read(cx)
					.clone()
			})
			.collect();

		let open_sections = window.use_keyed_state((self.id.clone(), "sections"), cx, |_, _| {
			OpenSections(Vec::new())
		});
		let sections: Vec<Option<SharedString>> =
			self.pages.iter().map(|page| page.section.clone()).collect();
		let selected_section = sections.get(selected).cloned().flatten();
		let always_open = self.sections_always_open;
		let rows = sidebar_rows(&sections, |title| {
			section_is_open(always_open, &open_sections.read(cx).0, title)
		});

		let show_sidebar = self.pages.len() > 1;
		let sidebar = v_flex()
			.w(self.sidebar_width)
			.h_full()
			.flex_shrink_0()
			.pr_2()
			.gap_0p5()
			.border_r_1()
			.border_color(theme.border)
			.children(rows.into_iter().map(|row| match row {
				SidebarRow::Page { index, nested } => {
					let (open, select) = (open.clone(), open.clone());
					let focus = tabs[index].clone();
					let focused = focus.is_focused(window);
					let tab_focus = focus.clone();
					let flag = focus_first_row.clone();
					div()
						.id(("settings-page-tab", index))
						.key_context(FIELD_CONTEXT)
						.track_focus(&focus)
						.on_action(move |_: &Activate, window, cx| {
							show_page(&select, &tab_focus, index, &flag, window, cx)
						})
						.when(focused && index != selected, |tab| tab.bg(theme.list_hover))
						.px_2()
						// Pages inside a section are indented under its heading.
						.when(nested, |tab| tab.pl_6())
						.py_1()
						.rounded_sm()
						.text_sm()
						.cursor_pointer()
						.map(|tab| {
							if index == selected {
								tab.bg(theme.list_active)
							} else {
								tab.hover(|s| s.bg(theme.list_hover))
							}
						})
						.on_click(move |_, window, cx| {
							open.update(cx, |open, _| open.0 = index);
							window.refresh();
						})
						.child(self.pages[index].title.clone())
						.into_any_element()
				}
				SidebarRow::Section {
					title,
					first,
					open: section_open,
				} => {
					// A closed section holding the open page is highlighted, so it is clear
					// where that page is.
					let holds_selected = !section_open && selected_section.as_ref() == Some(&title);
					let (page, sections) = (open.clone(), open_sections.clone());
					let name = title.clone();
					let chevron = if section_open {
						IconName::ChevronDown
					} else {
						IconName::ChevronRight
					};
					h_flex()
						.id(("settings-section", first))
						.gap_1()
						.px_2()
						.py_1()
						.rounded_sm()
						.text_sm()
						.cursor_pointer()
						.map(|heading| {
							if holds_selected {
								heading.bg(theme.list_active)
							} else {
								heading.hover(|s| s.bg(theme.list_hover))
							}
						})
						// Opening a section also shows its first page; closing it only hides
						// its pages. When sections are always open, it just shows that page.
						.on_click(move |_, window, cx| {
							if always_open {
								page.update(cx, |page, _| page.0 = first);
								window.refresh();
								return;
							}
							sections.update(cx, |sections, _| {
								if section_open {
									sections.0.retain(|open| open != &name);
								} else {
									sections.0.push(name.clone());
								}
							});
							if !section_open {
								page.update(cx, |page, _| page.0 = first);
							}
							window.refresh();
						})
						.child(Icon::new(chevron).small())
						.child(title)
						.into_any_element()
				}
			}));

		let page = self.pages.into_iter().nth(selected);
		let content =
			v_flex()
				.id("settings-content")
				.size_full()
				.overflow_y_scroll()
				.track_scroll(&scroll)
				.pl_4()
				// Room for the scrollbar, so it never covers a control.
				.pr(px(SCROLLBAR_ROOM))
				.gap_5()
				.when_some(page, |content, page| {
					content
						.when(page.show_heading, |content| {
							content.child(
								h_flex()
									.gap_2()
									.items_center()
									.child(
										div()
											.text_lg()
											.font_weight(FontWeight::SEMIBOLD)
											.child(page.heading.unwrap_or(page.title)),
									)
									.children(page.heading_note.map(|note| {
										// GPUI can't line up two boxes' text by baseline, so
										// the note gets the heading's line height and both
										// are centred, which puts the letters on one line.
										div()
											.text_sm()
											.line_height(rems(HEADING_LINE_HEIGHT))
											.italic()
											.text_color(theme.muted_foreground)
											.child(note)
									})),
							)
						})
						.children(page.groups.into_iter().enumerate().map(
							|(group_index, group)| {
								render_group(
									group,
									selected,
									group_index,
									&scroll,
									&theme,
									window,
									cx,
								)
							},
						))
				});

		// The page's rows are built by now, so a request to focus its first row has been met
		// (or the page has no row that can take focus). Don't let it linger for later.
		focus_first_row.set(false);

		// A form with a single page has nothing to switch between, so it skips the sidebar
		// (and Q/E do nothing).
		let (back, forward) = (open.clone(), open.clone());
		let back_tabs = tabs.clone();
		let (back_flag, forward_flag) = (focus_first_row.clone(), focus_first_row.clone());
		h_flex()
			.size_full()
			.items_start()
			.when(show_sidebar, |row| {
				row.child(sidebar)
					.on_action(move |_: &PreviousPage, window, cx| {
						open_page(&back, &back_tabs, selected, false, &back_flag, window, cx)
					})
					.on_action(move |_: &NextPage, window, cx| {
						open_page(&forward, &tabs, selected, true, &forward_flag, window, cx)
					})
			})
			// The page scrolls when it is taller than the window, with the player's scrollbar
			// laid over its right edge.
			.child(
				div()
					.relative()
					.flex_1()
					.min_w_0()
					.h_full()
					.child(content)
					.child(Scrollbar::for_scroll_handle(
						(self.id, "scrollbar"),
						&scroll,
						&dragging,
					)),
			)
	}
}

/// Q/E: open the page before or after `selected`, wrapping round the ends.
fn open_page(
	open: &Entity<OpenPage>,
	tabs: &[FocusHandle],
	selected: usize,
	forward: bool,
	focus_first_row: &Cell<bool>,
	window: &mut Window,
	cx: &mut App,
) {
	if let Some(next) = step_page(selected, tabs.len(), forward) {
		show_page(open, &tabs[next], next, focus_first_row, window, cx);
	}
}

/// Open page `index` from the keyboard and put the keyboard on its first row, so W/S and the
/// other keys act on that page straight away. Until the page is drawn its rows don't exist,
/// so the focus goes to the page's sidebar tab first and `focus_first_row` asks the first row
/// that can take focus to claim it while it is drawn (see [`render_item`]).
fn show_page(
	open: &Entity<OpenPage>,
	tab: &FocusHandle,
	index: usize,
	focus_first_row: &Cell<bool>,
	window: &mut Window,
	cx: &mut App,
) {
	open.update(cx, |open, _| open.0 = index);
	window.focus(tab);
	focus_first_row.set(true);
	window.refresh();
}

/// The flag [`show_page`] sets to hand the keyboard to the open page's first row. GPUI only
/// allows this lookup while the window is being drawn, so key handlers are given the flag
/// rather than looking it up themselves.
fn focus_first_row_flag(window: &mut Window, cx: &mut App) -> Rc<Cell<bool>> {
	window
		.use_keyed_state(FOCUS_FIRST_ROW, cx, |_, _| Rc::new(Cell::new(false)))
		.read(cx)
		.clone()
}

/// The page after `current` (before it if `!forward`) out of `count`, wrapping round the
/// ends. `None` when there are no pages.
fn step_page(current: usize, count: usize, forward: bool) -> Option<usize> {
	if count == 0 {
		return None;
	}
	let current = current.min(count - 1);
	Some(if forward {
		(current + 1) % count
	} else {
		(current + count - 1) % count
	})
}

/// A group: heading, description and the box of rows.
fn render_group(
	group: SettingGroup,
	page_index: usize,
	group_index: usize,
	scroll: &ScrollHandle,
	theme: &Theme,
	window: &mut Window,
	cx: &mut App,
) -> AnyElement {
	let rows: Vec<AnyElement> = group
		.items
		.into_iter()
		.enumerate()
		.map(|(item_index, item)| {
			// A number unique within the form, for the ids of the row's controls.
			let key = page_index * 10_000 + group_index * 100 + item_index;
			render_item(item, key, item_index == 0, scroll, theme, window, cx)
		})
		.collect();
	v_flex()
		.gap_2()
		.when_some(group.title, |g, title| {
			g.child(
				div()
					.text_sm()
					.font_weight(FontWeight::SEMIBOLD)
					.child(title),
			)
		})
		.when_some(group.description, |g, text| {
			g.child(
				div()
					.text_xs()
					.text_color(theme.muted_foreground)
					.child(text),
			)
		})
		.child(
			v_flex()
				.rounded_md()
				.border_1()
				.border_color(theme.border)
				.children(rows),
		)
		.into_any_element()
}

/// The narrowest a row's text gets, in pixels, before its field moves to a line below it.
const ROW_TEXT_MIN_WIDTH: f32 = 96.0;

/// One row: title and description on the left, the field on the right, or below them when the
/// window is too narrow for both.
fn render_item(
	item: SettingItem,
	key: usize,
	first: bool,
	scroll: &ScrollHandle,
	theme: &Theme,
	window: &mut Window,
	cx: &mut App,
) -> AnyElement {
	// A drop-down opens when its row is activated from the keyboard, by setting this flag.
	let open_request = window
		.use_keyed_state(("setting-dropdown-open", key), cx, |_, _| {
			Rc::new(Cell::new(false))
		})
		.read(cx)
		.clone();
	let (on_activate, on_step) = keyboard_handlers(&item, &open_request);
	let focus = (on_activate.is_some() || on_step.is_some()).then(|| {
		window
			.use_keyed_state(("setting-row-focus", key), cx, |_, cx| {
				cx.focus_handle().tab_stop(true)
			})
			.read(cx)
			.clone()
	});
	// A page was just opened from the keyboard: the first row that can take focus gets it.
	if let Some(handle) = &focus
		&& focus_first_row_flag(window, cx).replace(false)
	{
		window.focus(handle);
	}
	// The row asked for the keyboard (see `SettingItem::take_focus`).
	if let Some(handle) = &focus
		&& item.take_focus
	{
		window.focus(handle);
	}
	let focused = focus.as_ref().is_some_and(|f| f.is_focused(window));
	// A flex column, not a plain (block) `div`: inside a block, the row's content was laid
	// out at its one-line width, so long descriptions ran off the page instead of wrapping
	// and the field on the right was pushed out of view.
	let row = v_flex()
		.id(("setting-row", key))
		.when(!first, |r| r.border_t_1().border_color(theme.border))
		.when(item.disabled, |r| r.opacity(0.5))
		.when(focused, |r| r.bg(theme.list_hover))
		.when_some(focus, |r, handle| {
			let r = r.key_context(FIELD_CONTEXT).track_focus(&handle);
			reveal_when_focused(r, ("setting-row", key), &handle, scroll, window, cx)
		})
		.when_some(on_activate, |r, handler| {
			r.on_action(move |_: &Activate, window, cx| handler(window, cx))
		})
		.when_some(on_step, |r, handler| {
			let decrease = handler.clone();
			r.on_action(move |_: &Increase, _, cx| handler(true, cx))
				.on_action(move |_: &Decrease, _, cx| decrease(false, cx))
		});
	match item.kind {
		ItemKind::Custom(render) => row
			.p_3()
			.child(render(scroll, window, cx))
			.into_any_element(),
		ItemKind::Row { title, field } => {
			// In a narrow window the field wraps onto its own line under the text, instead of
			// squeezing the text until it reads one letter per line. A switch is small enough
			// to always stay beside it.
			let wraps = !matches!(field, SettingField::Switch { .. });
			row.child(
				h_flex()
					.when(wraps, |r| r.flex_wrap())
					.px_3()
					.py_2()
					.gap_x_4()
					.gap_y_2()
					.justify_between()
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.when(wraps, |d| d.min_w(rems_from_px(ROW_TEXT_MIN_WIDTH)))
							.gap_0p5()
							.child(div().text_sm().child(title))
							.when_some(item.description, |d, text| {
								d.child(
									div()
										.text_xs()
										.text_color(theme.muted_foreground)
										.child(text),
								)
							}),
					)
					// On its own line the field may still be too wide; this lets it shrink.
					.child(v_flex().max_w_full().child(render_field(
						field,
						key,
						item.disabled,
						open_request,
						theme,
						window,
						cx,
					))),
			)
			.into_any_element()
		}
	}
}

/// What the keyboard does on a row that has focus: Space/Enter (`Activate`) and Left/Right
/// (`step`). A row with neither (or a disabled one) can't take focus.
fn keyboard_handlers(
	item: &SettingItem,
	open_request: &Rc<Cell<bool>>,
) -> (Option<ActivateHandler>, Option<StepHandler>) {
	if item.disabled {
		return (None, None);
	}
	let ItemKind::Row { field, .. } = &item.kind else {
		return (None, None);
	};
	match field {
		SettingField::Switch { get, set } => {
			let (get, set) = (get.clone(), set.clone());
			let flip: ActivateHandler = Rc::new(move |_, cx| set(!get(cx), cx));
			(Some(flip), None)
		}
		SettingField::Dropdown { .. } => {
			let request = open_request.clone();
			let open: ActivateHandler = Rc::new(move |window, _| {
				request.set(true);
				window.refresh();
			});
			(Some(open), None)
		}
		SettingField::Number { options, get, set } => {
			let (options, get, set) = (*options, get.clone(), set.clone());
			let step: StepHandler =
				Rc::new(move |up, cx| set(step_value(get(cx), options, up), cx));
			(None, Some(step))
		}
		SettingField::Custom(_) => (None, item.step.clone()),
	}
}

/// The control for a field, showing the app's current value.
fn render_field(
	field: SettingField,
	key: usize,
	disabled: bool,
	open_request: Rc<Cell<bool>>,
	theme: &Theme,
	window: &mut Window,
	cx: &mut App,
) -> AnyElement {
	match field {
		SettingField::Switch { get, set } => Switch::new(("setting-switch", key))
			.checked(get(cx))
			.disabled(disabled)
			.on_click(move |on, _, cx| set(on, cx))
			.into_any_element(),
		SettingField::Dropdown {
			options,
			get,
			set,
			scrollable,
		} => {
			let current = get(cx);
			let label = options
				.iter()
				.find(|(id, _)| *id == current)
				.map_or_else(|| SharedString::from("Choose…"), |(_, label)| label.clone());
			let button = Button::new(("setting-dropdown", key))
				.label(label)
				.trailing_icon(IconName::ChevronDown)
				.outline()
				.small();
			if disabled {
				return button.into_any_element();
			}
			button
				.dropdown_menu_with_anchor(Corner::TopRight, move |menu, _, _| {
					let menu = menu.when(scrollable, |m| m.max_height(px(DROPDOWN_MAX_HEIGHT)));
					options.iter().fold(menu, |menu, (id, label)| {
						let (id, set) = (id.clone(), set.clone());
						menu.item(
							PopupMenuItem::new(label.clone())
								.checked(id == current)
								.on_click(move |_, cx| set(id.clone(), cx)),
						)
					})
				})
				.open_request(open_request)
				.into_any_element()
		}
		SettingField::Number { options, get, set } => {
			let value = get(cx);
			let (down, up) = (set.clone(), set);
			h_flex()
				.gap_1()
				.child(number_button(
					("setting-number-down", key),
					"−",
					disabled,
					move |cx| down(step_value(value, options, false), cx),
				))
				.child(
					div()
						.min_w(rems_from_px(48.))
						.text_center()
						.text_sm()
						.font_family(theme.mono_font_family.clone())
						.child(format_number(value)),
				)
				.child(number_button(
					("setting-number-up", key),
					"+",
					disabled,
					move |cx| up(step_value(value, options, true), cx),
				))
				.into_any_element()
		}
		SettingField::Custom(render) => render(window, cx),
	}
}

/// A − or + button for a number field.
fn number_button(
	id: impl Into<ElementId>,
	label: &'static str,
	disabled: bool,
	on_click: impl Fn(&mut App) + 'static,
) -> Button {
	let button = Button::new(id).label(label).outline().xsmall();
	if disabled {
		button
	} else {
		button.on_click(move |_, _, cx| on_click(cx))
	}
}

/// `value` one step up or down, kept within the limits.
fn step_value(value: f64, options: NumberFieldOptions, up: bool) -> f64 {
	let next = if up {
		value + options.step
	} else {
		value - options.step
	};
	next.clamp(options.min, options.max)
}

/// A number for display: no decimals for whole numbers.
fn format_number(value: f64) -> String {
	if value.fract() == 0.0 {
		format!("{value:.0}")
	} else {
		format!("{value}")
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn sections_stay_open_when_always_open_is_set() {
		let custom: SharedString = "Customization".into();
		assert!(!section_is_open(false, &[], &custom));
		assert!(section_is_open(
			false,
			std::slice::from_ref(&custom),
			&custom
		));
		assert!(section_is_open(true, &[], &custom));
	}

	#[test]
	fn sidebar_lists_a_section_heading_and_its_pages_only_when_open() {
		let custom: Option<SharedString> = Some("Customization".into());
		let sections = [None, custom.clone(), custom.clone(), None];
		let heading = |open| SidebarRow::Section {
			title: "Customization".into(),
			first: 1,
			open,
		};
		let page = |index, nested| SidebarRow::Page { index, nested };

		let closed = sidebar_rows(&sections, |_| false);
		assert_eq!(closed, [page(0, false), heading(false), page(3, false)]);

		let open = sidebar_rows(&sections, |_| true);
		assert_eq!(
			open,
			[
				page(0, false),
				heading(true),
				page(1, true),
				page(2, true),
				page(3, false)
			]
		);
	}

	const BUFFER: NumberFieldOptions = NumberFieldOptions {
		min: 50.0,
		max: 2000.0,
		step: 50.0,
	};

	#[test]
	fn steps_move_by_the_step_size() {
		assert_eq!(step_value(500.0, BUFFER, true), 550.0);
		assert_eq!(step_value(500.0, BUFFER, false), 450.0);
	}

	#[test]
	fn steps_stop_at_the_limits() {
		assert_eq!(step_value(2000.0, BUFFER, true), 2000.0);
		assert_eq!(step_value(50.0, BUFFER, false), 50.0);
	}

	#[test]
	fn pages_step_forward_and_back() {
		assert_eq!(step_page(0, 4, true), Some(1));
		assert_eq!(step_page(2, 4, false), Some(1));
	}

	#[test]
	fn pages_wrap_round_the_ends() {
		assert_eq!(step_page(3, 4, true), Some(0));
		assert_eq!(step_page(0, 4, false), Some(3));
	}

	#[test]
	fn page_steps_need_pages() {
		assert_eq!(step_page(0, 0, true), None);
		assert_eq!(step_page(0, 1, true), Some(0));
	}

	#[test]
	fn whole_numbers_show_without_decimals() {
		assert_eq!(format_number(500.0), "500");
		assert_eq!(format_number(0.5), "0.5");
	}

	#[test]
	fn scrollable_dropdown_is_a_scrolling_dropdown() {
		let field = SettingField::scrollable_dropdown(Vec::new(), |_| "".into(), |_, _| {});
		assert!(matches!(
			field,
			SettingField::Dropdown {
				scrollable: true,
				..
			}
		));
		let field = SettingField::dropdown(Vec::new(), |_| "".into(), |_, _| {});
		assert!(matches!(
			field,
			SettingField::Dropdown {
				scrollable: false,
				..
			}
		));
	}
}
