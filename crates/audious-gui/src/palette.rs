//! The command palette (F1), track finder (Ctrl+F) and rename prompt: one Zed-style
//! overlay with a text box and a filtered list.

use crate::state_update::update_state;
use crate::ui::text_input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use crate::ui::{ActiveTheme, h_flex, v_flex};
use audious_library::settings::VisualizerPreset;
use gpui::{
	Action, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
	FontWeight, HighlightStyle, InteractiveElement, IntoElement, ParentElement, Render,
	ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledText, Window, div,
	prelude::FluentBuilder, px,
};

use crate::actions::{ApplyOutputSettings, palette_commands};
use crate::script_fonts::ScriptFonts;
use crate::state::AppState;
use crate::theme::{self, ColorTheme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
	Commands,
	Tracks,
	/// Search the open playlists by name and switch to one.
	Playlists,
	/// Pick the sound card for exclusive output.
	ExclusiveCard,
	/// Pick a colour theme, previewing each as it's selected.
	Theme,
	/// Pick which visualizer the band draws.
	VisualizerPreset,
}

/// What the workspace should do when the palette closes.
pub enum PaletteEvent {
	Run(Box<dyn Action>),
}

struct Item {
	label: SharedString,
	/// Highlighted char positions in `label`.
	highlights: Vec<u32>,
	detail: Option<SharedString>,
	/// The item is the one in use now: a "current" tag in the accent colour goes before `detail`.
	current: bool,
	kind: ItemKind,
}

enum ItemKind {
	Command(usize),
	Track(usize),
	/// Index into `Session::playlists`.
	Playlist(usize),
	/// ALSA card id (e.g. `USB`).
	Card(String),
	/// Index into `Palette::themes`.
	Theme(usize),
	Preset(VisualizerPreset),
}

const MAX_RESULTS: usize = 50;

pub struct Palette {
	state: Entity<AppState>,
	mode: Mode,
	input: Entity<InputState>,
	items: Vec<Item>,
	selected: usize,
	/// Scroll position of the list, so the arrow keys can keep the selected row in view.
	scroll: ScrollHandle,
	commands: Vec<(&'static str, Box<dyn Action>)>,
	/// Theme mode: the available themes, the theme to restore on cancel, and whether a choice
	/// was confirmed.
	themes: Vec<ColorTheme>,
	/// Exclusive-card mode: the sound cards as `(id, name)`, read once when the palette opens.
	cards: Vec<(String, String)>,
	original_theme: String,
	confirmed: bool,
}

impl EventEmitter<DismissEvent> for Palette {}
impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
	pub fn new(
		state: Entity<AppState>,
		mode: Mode,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> Self {
		let placeholder = match mode {
			Mode::Commands => "Run a command…",
			Mode::Tracks => "Find a track (Enter plays, Ctrl+Enter adds to playlist)",
			Mode::Playlists => "Find a playlist (Enter switches to it)",
			Mode::ExclusiveCard => "Sound card for exclusive (bit-perfect) output",
			Mode::Theme => "Select a theme (↑/↓ to preview)",
			Mode::VisualizerPreset => "Select a visualizer",
		};
		let input = cx.new(|cx| InputState::new(cx).placeholder(placeholder));
		cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
			InputEvent::Change => {
				this.refresh(cx);
				cx.notify();
			}
			InputEvent::PressEnter { secondary, .. } => this.confirm(*secondary, cx),
			// The palette catches Esc itself (see `capture_action` in render) and closes.
			InputEvent::Escape => {}
		})
		.detach();
		input.update(cx, |i, _| i.focus(window));

		let mut this = Self {
			state,
			mode,
			input,
			items: Vec::new(),
			selected: 0,
			scroll: ScrollHandle::new(),
			commands: palette_commands(),
			themes: Vec::new(),
			cards: Vec::new(),
			original_theme: String::new(),
			confirmed: false,
		};
		if mode == Mode::Theme {
			this.original_theme = this.state.read(cx).theme_name.clone();
			this.load_themes(cx);
		}
		if mode == Mode::ExclusiveCard {
			this.cards = sound_cards();
		}
		this.refresh(cx);
		// Start on the preset in use.
		if mode == Mode::VisualizerPreset {
			let current = this.state.read(cx).settings.visualizer_preset;
			if let Some(i) = this
				.items
				.iter()
				.position(|item| matches!(item.kind, ItemKind::Preset(p) if p == current))
			{
				this.selected = i;
			}
		}
		this
	}

	/// Read the available themes on the background executor (it parses every theme file), then
	/// list them, starting on the current theme.
	fn load_themes(&mut self, cx: &mut Context<Self>) {
		let load = cx.background_spawn(async { theme::installed_themes() });
		cx.spawn(async move |this, cx| {
			let themes = load.await;
			// Fails only if the palette was closed in the meantime.
			let _ = this.update(cx, |this, cx| {
				this.themes = themes;
				this.refresh(cx);
				let current = &this.original_theme;
				if let Some(i) = this.items.iter().position(
					|item| matches!(item.kind, ItemKind::Theme(t) if this.themes[t].name == *current),
				) {
					this.selected = i;
				}
				cx.notify();
			});
		})
		.detach();
	}

	fn query(&self, cx: &App) -> String {
		self.input.read(cx).value().to_string()
	}

	fn refresh(&mut self, cx: &mut Context<Self>) {
		let query = self.query(cx);
		self.selected = 0;
		self.scroll.scroll_to_item(0);
		self.items = match self.mode {
			Mode::Commands => {
				let q = query.to_lowercase();
				self.commands
					.iter()
					.enumerate()
					.filter_map(|(i, (label, _))| {
						let highlights = subsequence(&label.to_lowercase(), &q)?;
						Some(Item {
							label: (*label).into(),
							highlights,
							detail: None,
							current: false,
							kind: ItemKind::Command(i),
						})
					})
					.collect()
			}
			Mode::Tracks => {
				let hits = self
					.state
					.update(cx, |s, _| s.search_tracks(&query, MAX_RESULTS));
				let library = &self.state.read(cx).library;
				hits.into_iter()
					.map(|(hit, text)| {
						let track = &library.tracks[hit.track];
						let detail = (track.duration_ms > 0)
							.then(|| crate::format::time(track.duration()).into());
						Item {
							label: text.into(),
							highlights: hit.indices,
							detail,
							current: false,
							kind: ItemKind::Track(hit.track),
						}
					})
					.collect()
			}
			Mode::Playlists => {
				let q = query.to_lowercase();
				self.state
					.read(cx)
					.session
					.playlists
					.iter()
					.enumerate()
					.filter_map(|(i, playlist)| {
						let highlights = subsequence(&playlist.name.to_lowercase(), &q)?;
						let count = playlist.tracks.len();
						let noun = if count == 1 { "track" } else { "tracks" };
						Some(Item {
							label: playlist.name.clone().into(),
							highlights,
							detail: Some(format!("{count} {noun}").into()),
							current: false,
							kind: ItemKind::Playlist(i),
						})
					})
					.collect()
			}
			Mode::Theme => {
				let q = query.to_lowercase();
				self.themes
					.iter()
					.enumerate()
					.filter_map(|(i, t)| {
						let highlights = subsequence(&t.name.to_lowercase(), &q)?;
						Some(Item {
							label: t.name.clone().into(),
							highlights,
							detail: Some(if t.dark { "dark" } else { "light" }.into()),
							current: false,
							kind: ItemKind::Theme(i),
						})
					})
					.collect()
			}
			Mode::VisualizerPreset => {
				let q = query.to_lowercase();
				let current = self.state.read(cx).settings.visualizer_preset;
				VisualizerPreset::ALL
					.into_iter()
					.filter_map(|preset| {
						let label = preset.label();
						let highlights = subsequence(&label.to_lowercase(), &q)?;
						Some(Item {
							label: label.into(),
							highlights,
							detail: Some(preset.description().into()),
							current: preset == current,
							kind: ItemKind::Preset(preset),
						})
					})
					.collect()
			}
			Mode::ExclusiveCard => {
				let q = query.to_lowercase();
				self.cards
					.iter()
					.filter_map(|(id, name)| {
						let label = format!("{name}  ({id})");
						let highlights = subsequence(&label.to_lowercase(), &q)?;
						Some(Item {
							label: label.into(),
							highlights,
							detail: None,
							current: false,
							kind: ItemKind::Card(id.clone()),
						})
					})
					.collect()
			}
		};
	}

	fn confirm(&mut self, secondary: bool, cx: &mut Context<Self>) {
		match self.mode {
			Mode::Theme => {
				if let Some(Item {
					kind: ItemKind::Theme(t),
					..
				}) = self.items.get(self.selected)
				{
					let name = self.themes[*t].name.clone();
					self.preview_theme(*t, cx);
					self.confirmed = true;
					update_state(&self.state, cx, |s| {
						s.theme_name = name.clone();
						s.settings.theme = Some(name);
					});
				}
			}
			Mode::ExclusiveCard => {
				if let Some(Item {
					kind: ItemKind::Card(id),
					..
				}) = self.items.get(self.selected)
				{
					let id = id.clone();
					self.state.update(cx, |s, _| {
						s.settings.exclusive_card = Some(id);
						s.settings.exclusive = true;
					});
					// The workspace rebuilds the engine with the new output.
					cx.emit(PaletteEvent::Run(Box::new(ApplyOutputSettings)));
				}
			}
			Mode::VisualizerPreset => {
				if let Some(Item {
					kind: ItemKind::Preset(preset),
					..
				}) = self.items.get(self.selected)
				{
					let preset = *preset;
					update_state(&self.state, cx, |s| s.settings.visualizer_preset = preset);
				}
			}
			Mode::Commands => {
				if let Some(Item {
					kind: ItemKind::Command(i),
					..
				}) = self.items.get(self.selected)
				{
					cx.emit(PaletteEvent::Run(self.commands[*i].1.boxed_clone()));
				}
			}
			Mode::Playlists => {
				if let Some(Item {
					kind: ItemKind::Playlist(p),
					..
				}) = self.items.get(self.selected)
				{
					let p = *p;
					update_state(&self.state, cx, |s| s.session.active = p);
				}
			}
			Mode::Tracks => {
				let Some(Item {
					kind: ItemKind::Track(t),
					..
				}) = self.items.get(self.selected)
				else {
					return;
				};
				let path = self.state.read(cx).library.tracks[*t].path.clone();
				update_state(&self.state, cx, |s| {
					if s.session.playlists.is_empty() {
						s.new_playlist("Library", Vec::new());
					}
					let p = s.session.active;
					let at = s.insert_library_tracks(p, None, vec![path]);
					if !secondary {
						s.play_playlist(p, at);
					}
				});
			}
		}
		cx.emit(DismissEvent);
	}

	fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
		if self.items.is_empty() {
			return;
		}
		let n = self.items.len() as isize;
		self.selected = ((self.selected as isize + delta).rem_euclid(n)) as usize;
		// Scroll just enough to show it (also when wrapping from the bottom to the top).
		self.scroll.scroll_to_item(self.selected);
		if let Some(ItemKind::Theme(t)) = self.items.get(self.selected).map(|i| &i.kind) {
			let t = *t;
			self.preview_theme(t, cx);
		}
		cx.notify();
	}

	/// The mouse moved onto row `i`. In theme mode it becomes the selected row and its theme
	/// is previewed, just like moving there with the arrow keys. Other modes only highlight
	/// rows on hover, so nothing changes there.
	fn hover_item(&mut self, i: usize, cx: &mut Context<Self>) {
		if self.mode != Mode::Theme || self.selected == i {
			return;
		}
		if let Some(ItemKind::Theme(t)) = self.items.get(i).map(|item| &item.kind) {
			let t = *t;
			self.selected = i;
			self.preview_theme(t, cx);
			cx.notify();
		}
	}

	/// Apply theme `index` to the whole app (a preview until confirmed).
	fn preview_theme(&mut self, index: usize, cx: &mut Context<Self>) {
		if let Some(t) = self.themes.get(index) {
			theme::apply(t, cx);
			cx.refresh_windows();
		}
	}

	/// Called when the palette closes. In theme mode without a confirmed choice, the original
	/// theme is restored.
	pub fn cancel(&mut self, cx: &mut Context<Self>) {
		if self.mode != Mode::Theme || self.confirmed {
			return;
		}
		if let Some(t) = self
			.themes
			.iter()
			.position(|t| t.name == self.original_theme)
		{
			self.preview_theme(t, cx);
		}
	}
}

/// Sound cards as `(id, name)`, e.g. `("USB", "Schiit Bifrost 2 Unison USB")`.
pub(crate) fn sound_cards() -> Vec<(String, String)> {
	#[cfg(target_os = "linux")]
	{
		audious_core::exclusive::cards()
			.map(|cards| cards.into_iter().map(|c| (c.id, c.name)).collect())
			.unwrap_or_default()
	}
	#[cfg(not(target_os = "linux"))]
	{
		Vec::new()
	}
}

/// Positions of `needle`'s chars appearing in order in `haystack` (simple fuzzy match for the
/// short command list). `None` if they don't all appear.
fn subsequence(haystack: &str, needle: &str) -> Option<Vec<u32>> {
	let mut out = Vec::new();
	let mut chars = haystack.chars().enumerate();
	for n in needle.chars().filter(|c| !c.is_whitespace()) {
		let (i, _) = chars.by_ref().find(|(_, h)| *h == n)?;
		out.push(i as u32);
	}
	Some(out)
}

/// Text with the given char positions highlighted.
fn highlighted(text: &SharedString, positions: &[u32], color: gpui::Hsla) -> StyledText {
	let style = HighlightStyle {
		color: Some(color),
		font_weight: Some(FontWeight::BOLD),
		..Default::default()
	};
	let mut ranges = Vec::new();
	for (i, (byte, ch)) in text.char_indices().enumerate() {
		if positions.binary_search(&(i as u32)).is_ok() {
			ranges.push((byte..byte + ch.len_utf8(), style));
		}
	}
	StyledText::new(text.clone()).with_highlights(ranges)
}

impl Focusable for Palette {
	fn focus_handle(&self, cx: &App) -> FocusHandle {
		self.input.read(cx).focus_handle(cx)
	}
}

impl Render for Palette {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let fonts = ScriptFonts::current(cx);
		let list = v_flex()
			.id("palette-items")
			.max_h(px(420. - 8.))
			.overflow_y_scroll()
			.track_scroll(&self.scroll)
			.children(self.items.iter().enumerate().map(|(i, item)| {
				let selected = i == self.selected;
				h_flex()
					.id(("palette-item", i))
					.mx_1()
					.px_2()
					.py_1()
					.gap_2()
					.rounded_sm()
					.text_sm()
					.cursor_pointer()
					.when(selected, |d| d.bg(theme.list_active))
					.when(!selected, |d| d.hover(|d| d.bg(theme.list_hover)))
					// The font for the label's script (match highlights need the text unchanged,
					// so only the font is taken from it).
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.when_some(fonts.prepare(item.label.clone()).1, |d, family| {
								d.font_family(family)
							})
							.child(highlighted(&item.label, &item.highlights, theme.primary)),
					)
					.when(item.current || item.detail.is_some(), |d| {
						d.child(
							h_flex()
								.text_xs()
								.font_family(theme.mono_font_family.clone())
								.text_color(theme.muted_foreground)
								.when(item.current, |d| {
									d.child(div().text_color(theme.primary).child("current"))
								})
								.when(item.current && item.detail.is_some(), |d| {
									d.child(div().whitespace_nowrap().child("\u{a0}·\u{a0}"))
								})
								.when_some(item.detail.clone(), |d, text| d.child(text)),
						)
					})
					.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
						if *hovered {
							this.hover_item(i, cx);
						}
					}))
					.on_click(cx.listener(move |this, _, _, cx| {
						this.selected = i;
						this.confirm(false, cx);
					}))
			}));

		let empty_hint = match self.mode {
			Mode::Tracks if self.query(cx).trim().is_empty() => Some("Type to search the library"),
			Mode::Tracks
			| Mode::Playlists
			| Mode::Commands
			| Mode::ExclusiveCard
			| Mode::Theme
			| Mode::VisualizerPreset
				if self.items.is_empty() =>
			{
				Some("No matches")
			}
			_ => None,
		};

		v_flex()
			.key_context("Palette")
			.w(px(600.))
			.bg(theme.popover)
			.text_color(theme.popover_foreground)
			.border_1()
			.border_color(theme.border)
			.rounded_lg()
			.shadow_lg()
			.overflow_hidden()
			// The input binds Up/Down/Escape itself; take them first.
			.capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
				cx.stop_propagation();
				this.move_selection(-1, cx);
			}))
			.capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
				cx.stop_propagation();
				this.move_selection(1, cx);
			}))
			.capture_action(cx.listener(|_, _: &Escape, _, cx| {
				cx.stop_propagation();
				cx.emit(DismissEvent);
			}))
			.child(
				div()
					.p_2()
					.border_b_1()
					.border_color(theme.border)
					.child(Input::new(&self.input).appearance(false)),
			)
			// The padding sits outside the scrolling list, so a row the arrow keys scroll to
			// keeps a little room from the edge instead of sitting flush against it.
			.when(!self.items.is_empty(), |d| {
				d.child(div().py_1().child(list))
			})
			.when_some(empty_hint, |d, hint| {
				d.child(
					div()
						.px_3()
						.py_2()
						.text_sm()
						.text_color(theme.muted_foreground)
						.child(hint),
				)
			})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn subsequence_matching() {
		assert_eq!(subsequence("next track", "nt"), Some(vec![0, 3]));
		assert_eq!(
			subsequence("next track", "next tr"),
			Some(vec![0, 1, 2, 3, 5, 6])
		);
		assert_eq!(subsequence("stop", "x"), None);
		assert_eq!(subsequence("stop", ""), Some(vec![]));
	}
}
