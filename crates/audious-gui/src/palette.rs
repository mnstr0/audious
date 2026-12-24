//! The command palette (F1), track finder (Ctrl+F), release finder (Ctrl+Shift+F) and rename
//! prompt: one Zed-style overlay with a text box and a filtered list.

use crate::ui::keys::bind;
use std::sync::Arc;

use crate::state_update::update_state;
use crate::ui::text_input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use crate::ui::{ActiveTheme, h_flex, v_flex};
use audious_library::settings::VisualizerPreset;
use audious_library::{Index, Release, Searcher};
use gpui::{
	Action, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
	FontWeight, HighlightStyle, InteractiveElement, IntoElement, KeyContext, ParentElement, Render,
	ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledText, Window, actions,
	div, prelude::FluentBuilder, px,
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
	/// Search the library's releases (albums) and play one as its own playlist.
	Releases,
	/// Pick the sound card for exclusive output.
	ExclusiveCard,
	/// Pick a color theme, previewing each as it's selected.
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
	/// The item is the one in use now: a "current" tag in the accent color goes before `detail`.
	current: bool,
	kind: ItemKind,
}

enum ItemKind {
	Command(usize),
	Track(usize),
	/// Index into `Session::playlists`.
	Playlist(usize),
	/// Index into `Palette::releases`.
	Release(usize),
	/// Sound card id: an ALSA card id on Linux (e.g. `USB`), a Core Audio device UID on macOS.
	Card(String),
	/// Index into `Palette::themes`.
	Theme(usize),
	Preset(VisualizerPreset),
}

const MAX_RESULTS: usize = 50;

actions!(
	palette,
	[
		/// Release finder: play the highlighted release (F or Space, once the arrow keys have
		/// moved into the list; before that those keys type into the search).
		PickHighlighted,
	]
);

/// Key context added while the arrow keys are moving through the release finder's results.
const RELEASE_LIST_CONTEXT: &str = "ReleaseList";

/// Binds the palette's own keys. Call once at startup.
pub fn init(cx: &mut App) {
	let c = Some(RELEASE_LIST_CONTEXT);
	cx.bind_keys([
		bind("f", PickHighlighted, c),
		bind("space", PickHighlighted, c),
	]);
}

/// The release finder's list, read from a snapshot of the library when the palette opens.
struct ReleaseList {
	/// The library the releases were read from. Kept so the track numbers in `releases` still
	/// point at the right files even if the library is rescanned while the palette is open.
	library: Arc<Index>,
	releases: Vec<Release>,
	searcher: Searcher,
}

pub struct Palette {
	state: Entity<AppState>,
	mode: Mode,
	input: Entity<InputState>,
	items: Vec<Item>,
	selected: usize,
	/// Scroll position of the list, so the arrow keys can keep the selected row in view.
	scroll: ScrollHandle,
	/// Scroll the selected row into view once the list has been laid out (see
	/// `scroll_to_selected_once_laid_out`). Set when the palette opens on a row other than the
	/// first, such as the visualizer or theme in use.
	scroll_on_open: bool,
	commands: Vec<(&'static str, Box<dyn Action>)>,
	/// Theme mode: the available themes, the theme to restore on cancel, and whether a choice
	/// was confirmed.
	themes: Vec<ColorTheme>,
	/// Exclusive-card mode: the sound cards as `(id, name)`, read once when the palette opens.
	cards: Vec<(String, String)>,
	original_theme: String,
	confirmed: bool,
	/// Release mode: every release, or `None` while they are still being read.
	releases: Option<ReleaseList>,
	/// Release mode: the arrow keys have moved into the results, so F and Space play the
	/// highlighted release instead of typing. Typing anything turns it off again.
	browsing: bool,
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
			Mode::Releases => "Find a release (Enter, or ↓ then F / Space, plays it)",
			Mode::ExclusiveCard => "Sound card for exclusive (bit-perfect) output",
			Mode::Theme => "Select a theme (↑/↓ to preview)",
			Mode::VisualizerPreset => "Select a visualizer",
		};
		let input = cx.new(|cx| InputState::new(cx).placeholder(placeholder));
		cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
			InputEvent::Change => {
				this.browsing = false;
				this.refresh(cx);
				cx.notify();
			}
			InputEvent::PressEnter { secondary, .. } => this.confirm(*secondary, cx),
			// The palette catches Esc itself (see `capture_action` in render) and closes.
			InputEvent::Escape => {}
		})
		.detach();
		input.update(cx, |i, cx| i.focus(window, cx));

		let mut this = Self {
			state,
			mode,
			input,
			items: Vec::new(),
			selected: 0,
			scroll: ScrollHandle::new(),
			scroll_on_open: false,
			commands: palette_commands(),
			themes: Vec::new(),
			cards: Vec::new(),
			original_theme: String::new(),
			confirmed: false,
			releases: None,
			browsing: false,
		};
		if mode == Mode::Theme {
			this.original_theme = this.state.read(cx).theme_name.clone();
			this.load_themes(cx);
		}
		if mode == Mode::ExclusiveCard {
			this.cards = sound_cards();
		}
		if mode == Mode::Releases {
			this.load_releases(cx);
		}
		this.refresh(cx);
		// Start on the preset in use, scrolled into view.
		if mode == Mode::VisualizerPreset {
			let current = this.state.read(cx).settings.visualizer_preset;
			if let Some(i) = this
				.items
				.iter()
				.position(|item| matches!(item.kind, ItemKind::Preset(p) if p == current))
			{
				this.selected = i;
				this.scroll_on_open = true;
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
					this.scroll_on_open = true;
				}
				cx.notify();
			});
		})
		.detach();
	}

	/// Group the library into releases on the background executor (it sorts every track), then
	/// search them. `Arc` lets the background thread share the library without copying it.
	fn load_releases(&mut self, cx: &mut Context<Self>) {
		let library = self.state.read(cx).library.clone();
		let load = cx.background_spawn(async move {
			let releases = library.releases();
			let searcher = Searcher::for_releases(&releases);
			ReleaseList {
				library,
				releases,
				searcher,
			}
		});
		cx.spawn(async move |this, cx| {
			let list = load.await;
			// Fails only if the palette was closed in the meantime.
			let _ = this.update(cx, |this, cx| {
				this.releases = Some(list);
				this.refresh(cx);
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
			Mode::Releases => match &mut self.releases {
				Some(list) => list
					.searcher
					.search(&query, MAX_RESULTS)
					.into_iter()
					.map(|hit| {
						let release = &list.releases[hit.track];
						Item {
							label: list.searcher.haystack(hit.track).to_string().into(),
							highlights: hit.indices,
							detail: Some(release_detail(release).into()),
							current: false,
							kind: ItemKind::Release(hit.track),
						}
					})
					.collect(),
				None => Vec::new(),
			},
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
							// The theme in use when the popup opened (moving through the list
							// previews other themes, so the live theme isn't the "current" one).
							current: t.name == self.original_theme,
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
						let label = card_label(id, name, "  ");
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
			Mode::Releases => {
				let (Some(list), Some(ItemKind::Release(r))) = (
					&self.releases,
					self.items.get(self.selected).map(|i| &i.kind),
				) else {
					return;
				};
				let release = &list.releases[*r];
				let paths = release
					.tracks
					.iter()
					.map(|&t| list.library.tracks[t].path.clone())
					.collect();
				// Like Enter on an album in the library: it opens as a playlist named after the
				// release (an existing tab with that name and those tracks is reused as it is)
				// and plays from the top (or from a random track with shuffle on).
				let name = release.title.clone();
				update_state(&self.state, cx, |s| {
					let p = s.open_or_create_playlist(&name, paths);
					s.play_playlist_from_start(p);
				});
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
		self.browsing = true;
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

/// The grey text after a release in the finder: its year (if known) and track count, e.g.
/// "1969 · 17 tracks".
fn release_detail(release: &Release) -> String {
	let count = release.tracks.len();
	let noun = if count == 1 { "track" } else { "tracks" };
	match release.year {
		Some(year) => format!("{year}\u{a0}·\u{a0}{count} {noun}"),
		None => format!("{count} {noun}"),
	}
}

/// Sound cards as `(id, name)`, e.g. `("USB", "Schiit Bifrost 2 Unison USB")` on Linux, where a
/// card with several outputs is listed once for each (`("NVidia,3", "HDA NVidia: HDMI 0")`). On
/// macOS and Windows the id is the system's long one for the device, which [`card_label`] leaves out.
pub(crate) fn sound_cards() -> Vec<(String, String)> {
	#[cfg(target_os = "linux")]
	{
		audious_core::exclusive::cards()
			.map(|cards| cards.into_iter().map(|c| (c.selector(), c.name)).collect())
			.unwrap_or_default()
	}
	#[cfg(target_os = "macos")]
	{
		audious_core::coreaudio_exclusive::cards()
			.map(|cards| cards.into_iter().map(|c| (c.uid, c.name)).collect())
			.unwrap_or_default()
	}
	#[cfg(target_os = "windows")]
	{
		audious_core::wasapi_exclusive::cards()
			.map(|cards| cards.into_iter().map(|c| (c.id, c.name)).collect())
			.unwrap_or_default()
	}
	#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
	{
		Vec::new()
	}
}

/// How a sound card is listed: `Name  (id)` (with `gap` between them) where the id is short
/// and worth showing (Linux: `USB`), just the name on macOS and Windows, where the id is a
/// long internal string like `AppleUSBAudioEngine:Schiit Audio:Unison:1234:1`.
pub(crate) fn card_label(id: &str, name: &str, gap: &str) -> String {
	let long_id = cfg!(any(target_os = "macos", target_os = "windows"));
	card_label_in(id, name, gap, long_id)
}

fn card_label_in(id: &str, name: &str, gap: &str, long_id: bool) -> String {
	if long_id {
		name.to_string()
	} else {
		format!("{name}{gap}({id})")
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

impl Palette {
	/// Scroll the selected row into view, once the list has a size. On the palette's first
	/// frame GPUI handles a scroll request before it has measured the list, so the request is
	/// used up without moving anything. So this waits: it asks for another frame until the
	/// list has been measured, then sends the request.
	fn scroll_to_selected_once_laid_out(&mut self, window: &mut Window) {
		if !self.scroll_on_open {
			return;
		}
		// With no rows the list isn't drawn at all, so it would never get a size.
		if self.items.is_empty() {
			self.scroll_on_open = false;
		} else if self.scroll.bounds().size.height > px(0.) {
			self.scroll.scroll_to_item(self.selected);
			self.scroll_on_open = false;
		} else {
			window.request_animation_frame();
		}
	}
}

impl Render for Palette {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		self.scroll_to_selected_once_laid_out(window);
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
			Mode::Releases if self.releases.is_none() => Some("Reading the library…"),
			Mode::Releases if self.query(cx).trim().is_empty() => {
				Some("Type to search the library's releases")
			}
			Mode::Tracks
			| Mode::Releases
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

		// F and Space play the highlighted release only after the arrow keys moved into the list.
		let mut key_context = KeyContext::default();
		key_context.add("Palette");
		if self.mode == Mode::Releases && self.browsing {
			key_context.add(RELEASE_LIST_CONTEXT);
		}

		v_flex()
			.key_context(key_context)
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
			.on_action(cx.listener(|this, _: &PickHighlighted, _, cx| {
				this.confirm(false, cx);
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
	fn card_labels_show_the_id_only_where_it_is_short() {
		let name = "Schiit Unison USB";
		assert_eq!(
			card_label_in("USB", name, "  ", false),
			"Schiit Unison USB  (USB)"
		);
		assert_eq!(
			card_label_in("USB", name, " ", false),
			"Schiit Unison USB (USB)"
		);
		let uid = "AppleUSBAudioEngine:Schiit Audio:Unison:1234:1";
		assert_eq!(card_label_in(uid, name, "  ", true), "Schiit Unison USB");
	}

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

	fn release(year: Option<u16>, tracks: usize) -> Release {
		Release {
			title: "Abbey Road".into(),
			artist: "The Beatles".into(),
			year,
			tracks: (0..tracks).collect(),
		}
	}

	#[test]
	fn release_detail_shows_year_and_track_count() {
		assert_eq!(
			release_detail(&release(Some(1969), 17)),
			"1969\u{a0}·\u{a0}17 tracks"
		);
		assert_eq!(release_detail(&release(None, 1)), "1 track");
	}
}
