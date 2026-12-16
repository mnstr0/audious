//! The visualizer band under the toolbar. View → Change Visualizer… picks what it draws
//! (see [`VisualizerPreset`]):
//!
//! - **Blur Scope**, modelled on Audacious's Blur Scope: the waveform in the colour picked in
//!   Settings → Customization → Visualizer, on black, with old waveforms spreading out like smoke
//!   as Audacious's repeated pixel blurs make them (drawn on the GPU, see [`crate::blur_scope`]).
//! - **Theme Blur Scope**: Blur Scope in the theme's accent colour, on the band's theme
//!   background.
//! - **Dynamic Blur Scope**: Blur Scope in colours taken from the playing track's cover (picked
//!   once per track, in the background, see [`ColourGrid`]), the smoke shifting into a third
//!   cover colour as it fades. Tracks without a cover use the Theme Blur Scope colours.
//! - **Album Art**: the playing track's cover, blurred, turning like a record at 33⅓ rpm. GPUI
//!   can't blur or rotate an image, so the cover is boiled down once per track (in the
//!   background) to a small grid of colours. Each frame those colours are drawn as soft, blurred
//!   GPU circles at turned positions, which looks like a blurred cover spinning.
//! - **Lava Lamp**: an ASCII-art lava lamp in the theme's accent colour, with the band as its
//!   glass (see [`crate::lava_lamp`]). Playing warms the lamp to a steady heat, so the wax moves
//!   a little faster and swells; how loud the music is makes no difference. How
//!   many blobs there are and how big is rolled at random each time a new album starts, and
//!   stays the same while that album plays, in both Lava Lamps. Coming back to an album later
//!   rolls a new lamp.
//! - **Dynamic Lava Lamp**: Lava Lamp in colours taken from the playing track's cover, like
//!   Dynamic Blur Scope. The band takes the cover's most common colour, and the wax is shaded by
//!   *hot zones* (see [`crate::lava_lamp`]): it runs from a cool colour through the cover's
//!   accent to a glowing core where it is hottest. A track without a cover gets exactly the
//!   normal Lava Lamp: the theme's colours and the same blobs.
//! - **Spectrum**: a classic spectrum analyser on black, with green-to-red bars and caps that
//!   float at each bar's peak for a moment before falling. It turns itself up for quiet music,
//!   fits more bars into a wider band, and smooths spikes into hills (see [`crate::spectrum`]).
//! - **Theme Spectrum**: Spectrum in two colours from the theme: the accent colour for the bars
//!   and caps, and the band colour (as Blur Scope and Lava Lamp use) for the background.
//! - **Dynamic Spectrum**: Spectrum in the Dynamic Lava Lamp's cover colours and hot zones: the
//!   lamp's background behind, and bars that glow hottest (the lamp's core) at the bottom of
//!   the band, the wax colour halfway up, and cool at the top. Tracks without a cover use the
//!   Theme Spectrum colours.
//! - **Lines**: one wide, springy ribbon of thin, glowing lines sweeping through 3D space over
//!   a sky in the month's colour that follows the time of day, seen through a perspective
//!   camera (see [`crate::lines`]). The idea comes from the PS3's menu wave; the drawing is our
//!   own.
//! - **Theme Lines**: Lines in the theme's band colour (behind) and accent colour (the lines).
//! - **Dynamic Lines**: Lines in colours from the playing track's cover, picked like Dynamic Blur
//!   Scope's (a background, a line colour made to stand out against it, and a third colour for
//!   the ribbons' sheen and glow). Tracks without a cover use the Theme Lines colours.
//! - **Ribbons**, **Theme Ribbons** and **Dynamic Ribbons**: the same, in the same colours, but
//!   with three narrower ribbons waving at different depths instead of one.
//! - **Canyon**: a flight down a winding canyon drawn as rows of glowing ridge lines, in dusk
//!   colours. The music's spectrum is written into the land at the far end (bass in the middle,
//!   treble by the walls) and rolls towards the camera, and now and then the canyon opens into
//!   a wide valley and closes again (see [`crate::canyon`]). The idea comes from the PS3's Canyon
//!   visualizer; the drawing is our own.
//! - **Theme Canyon**: Canyon in the theme's band colour (sky and shadows) and accent colour
//!   (lines and light).
//! - **Dynamic Canyon**: Canyon in colours from the playing track's cover, picked like Dynamic
//!   Lines'. Tracks without a cover use the Theme Canyon colours.
//! - **Earth**: the planet seen from orbit, turning slowly as the camera circles it (see
//!   [`crate::earth`]). It ignores the music, like the PS3's Earth visualizer that inspired
//!   it; the drawing is our own and the continents come from Natural Earth's public-domain maps.
//! - **Theme Earth**: Earth in the theme's band colour (space) and accent colour (land).
//! - **Dynamic Earth**: Earth in colours from the playing track's cover, picked like Dynamic
//!   Lines'. Tracks without a cover use the Theme Earth colours.

use std::cell::Cell;
use std::f32::consts::TAU;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ui::ActiveTheme;
use audious_library::settings::{LinesOptions, Settings, VisualizerColour, VisualizerPreset};
use gpui::{
	AnyElement, App, Bounds, BoxShadow, ContentMask, Context, Corners, Entity, Hsla, IntoElement,
	ParentElement, Pixels, Render, Styled, Task, Window, black, canvas, div, fill, point, px, rgb,
	size,
};

use crate::blur_scope::{self, BlurScope, ScopeColours, paint_blur_scope};
use crate::canyon::{CANYON_BANDS, CanyonColours, CanyonScene, paint_canyon};
use crate::clock::local_time;
use crate::cover::{COLOUR_GRID, ColourGrid};
use crate::earth::{EarthColours, EarthScene, paint_earth, sky_now};
use crate::lava_lamp::{LampStyle, LavaLamp, WaxColours, dimmed, fresh_seed, paint_lamp};
use crate::lines::{
	LOUDNESS_SAMPLES, LinesColours, LinesScene, LinesShape, current_month, daylight, level,
	loudness, paint_lines,
};
use crate::now_playing::NowPlayingPanel;
use crate::spectrum::{Spectrum, SpectrumColours, bar_count, measure, paint_spectrum, window_len};
use crate::state::{AppState, Transport};

/// The length of one frame when the visualizer is limited to 60 frames per second.
const FRAME_60: Duration = Duration::from_nanos(16_666_667);
/// The timer fires this much early. A frame can only appear on a monitor refresh, so a timer that
/// fires just after a refresh would push the frame to the one after it and the rate would sag.
/// Firing early lets the frame land on the refresh closest to 16.7 ms.
const FRAME_EARLY: Duration = Duration::from_millis(4);
/// Album Art: turntable speed, in turns per minute (33⅓).
const RPM: f32 = 100.0 / 3.0;
/// Album Art: how long the record takes to wind up from a stop to full speed, and to wind down
/// to a halt again. (Pausing and resuming are instant.)
const WIND_TIME: Duration = Duration::from_millis(1200);
/// Album Art: each colour's circle is this many grid cells wide, so neighbours overlap...
const BLOB_SIZE: f32 = 1.5;
/// ...and is blurred by this many grid cells, so they melt into each other.
const BLOB_BLUR: f32 = 0.4;
/// Album Art: how much of the band's height the record fills, leaving room for its soft edge.
const DISC_FILL: f32 = 0.85;

/// The Blur Scope colours: the waveform in the colour picked in Settings, on the black the
/// band is painted with for this preset (see `render`).
fn chosen_scope_colours(settings: &Settings) -> ScopeColours {
	ScopeColours {
		wave: rgb(blur_scope_rgb(settings)).into(),
		trail: None,
		background: None,
	}
}

/// The Blur Scope waveform colour chosen in `settings`, as `0xRRGGBB`.
pub fn blur_scope_rgb(settings: &Settings) -> u32 {
	visualizer_rgb(settings.blur_scope_colour, settings.blur_scope_custom_rgb)
}

/// The shade drawn for each colour offered in Settings → Customization → Visualizer, as
/// `0xRRGGBB`. The presets are all bright, so they stand out on the black Blur Scope
/// background. `Custom` uses `custom_rgb` (the picked colour), or Green if there is none.
pub fn visualizer_rgb(colour: VisualizerColour, custom_rgb: Option<u32>) -> u32 {
	const GREEN: u32 = 0x30d158;
	match colour {
		VisualizerColour::Red => 0xff3b30,
		VisualizerColour::Orange => 0xff9500,
		VisualizerColour::Yellow => 0xffd60a,
		VisualizerColour::Green => GREEN,
		VisualizerColour::Teal => 0x2dd4bf,
		VisualizerColour::Cyan => 0x32d2ff,
		VisualizerColour::Blue => 0x0a84ff,
		VisualizerColour::Purple => 0xbf5af2,
		VisualizerColour::Pink => 0xff375f,
		VisualizerColour::White => 0xffffff,
		VisualizerColour::Custom => custom_rgb.unwrap_or(GREEN),
	}
}

/// The Theme Blur Scope colours, from the theme.
fn theme_scope_colours(cx: &App) -> ScopeColours {
	ScopeColours {
		wave: cx.theme().primary,
		trail: None,
		background: None,
	}
}

/// The colours a Lava Lamp is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LampColours {
	/// The wax.
	wax: WaxColours,
	/// Whether the background is dark, so the hottest wax glows lighter rather than darker.
	dark: bool,
	/// Painted over the band's theme background; `None` leaves the theme background showing.
	background: Option<Hsla>,
}

/// The normal Lava Lamp colours, from the theme.
fn theme_lava_colours(cx: &App) -> LampColours {
	let theme = cx.theme();
	LampColours {
		wax: WaxColours::Accent(theme.primary),
		dark: theme.dark,
		background: None,
	}
}

/// The Theme Spectrum colours: the theme's accent for the bars, its band colour behind them.
fn theme_spectrum_colours(cx: &App) -> SpectrumColours {
	let theme = cx.theme();
	SpectrumColours::TwoColour {
		bar: theme.primary,
		background: theme.sidebar,
	}
}

/// The Theme Canyon colours: the theme's band colour for the sky and shadows, its accent colour
/// for the lines and the light.
fn theme_canyon_colours(cx: &App) -> CanyonColours {
	let theme = cx.theme();
	CanyonColours::Theme {
		band: theme.sidebar,
		accent: theme.primary,
	}
}

/// The Theme Earth colours: the theme's band colour for space, its accent colour for the land.
fn theme_earth_colours(cx: &App) -> EarthColours {
	let theme = cx.theme();
	EarthColours::Theme {
		band: theme.sidebar,
		accent: theme.primary,
	}
}

/// The ribbons a Lines or Ribbons preset draws: three for the Ribbons presets, one for the
/// rest.
fn lines_shape(preset: VisualizerPreset) -> LinesShape {
	match preset {
		VisualizerPreset::Ribbons
		| VisualizerPreset::ThemeRibbons
		| VisualizerPreset::DynamicRibbons => LinesShape::ThreeRibbons,
		_ => LinesShape::OneRibbon,
	}
}

/// The Customization options for a shape: Ribbons' for three ribbons, Lines' for one.
fn lines_options(settings: &Settings, shape: LinesShape) -> LinesOptions {
	match shape {
		LinesShape::OneRibbon => settings.lines,
		LinesShape::ThreeRibbons => settings.ribbons,
	}
}

/// The Theme Lines colours: the theme's band colour behind, its accent colour for the lines.
fn theme_lines_colours(cx: &App) -> LinesColours {
	let theme = cx.theme();
	LinesColours::Theme {
		band: theme.sidebar,
		accent: theme.primary,
	}
}

/// Draws the chosen visualizer. Redraws itself every frame while music plays.
pub struct VisualizerPanel {
	state: Entity<AppState>,
	/// For Album Art: the now-playing panel, which loads each cover and boils it down to a grid
	/// of colours, so the cover is read and decoded only once.
	now_playing: Entity<NowPlayingPanel>,
	/// How far the album art has turned, in radians (a full turn is `TAU`, about 6.28).
	angle: f32,
	/// When the angle was last moved on; `None` while paused, so it doesn't jump on resume.
	last_turn: Option<Instant>,
	/// For Album Art: how fast the record is turning, from 0 (still) to 1 (full speed).
	speed: f32,
	/// For Album Art: whether the speed is easing up or down (after a stop) instead of being at
	/// full speed or still (play and pause).
	easing: bool,
	/// For Album Art and Dynamic Blur Scope: the cover last drawn, kept so it can keep turning
	/// (or colouring the fading scope) after a stop (the state forgets the track the moment
	/// playback stops).
	shown: Option<Arc<ColourGrid>>,
	/// For the Blur Scopes: the waveforms of the last few ticks.
	blur_scope: BlurScope,
	/// For Lava Lamp: where the wax is and how hot the lamp is.
	lava: LavaLamp,
	/// For Lava Lamp: when the wax was last moved on; `None` while paused or stopped, so it
	/// doesn't jump when playback resumes.
	last_lava: Option<Instant>,
	/// For both Lava Lamps: the album (see [`album_key`]) the blobs were last rolled for. `None`
	/// until the first track plays.
	lava_album: Option<String>,
	/// For Spectrum: the bars and their caps.
	spectrum: Spectrum,
	/// For Spectrum: when the bars were last moved on; `None` while paused or at rest, so they
	/// don't jump when playback resumes.
	last_spectrum: Option<Instant>,
	/// For Spectrum: how wide the band was when last painted, in pixels, which decides how many
	/// bars fit. Only the painter learns the width, after `render`, so it writes it here for
	/// the next frame. `Rc` (a shared pointer) lets the panel and the painter hold the same
	/// value, and `Cell` lets either change it without needing `&mut`; both are for use on one
	/// thread, which is all the UI uses.
	band_width: Rc<Cell<f32>>,
	/// For Lines: where the ribbons are in their movement.
	lines: LinesScene,
	/// For Lines: when the scene was last moved on; `None` while paused or still, so it doesn't
	/// jump when playback resumes.
	last_lines: Option<Instant>,
	/// For Canyon: where the flight is.
	canyon: CanyonScene,
	/// For Canyon: when the flight was last moved on; `None` while paused or still, so it
	/// doesn't jump when playback resumes.
	last_canyon: Option<Instant>,
	/// For Earth: where the camera is in its orbit.
	earth: EarthScene,
	/// For Earth: when the orbit was last moved on; `None` while paused or still, so it
	/// doesn't jump when playback resumes.
	last_earth: Option<Instant>,
	/// When the last frame was drawn, to space the next one out when limited to 60 FPS.
	last_frame: Instant,
	/// The pending timer that draws the next frame while limited to 60 FPS. Replacing it
	/// cancels the old one, so only one is ever waiting.
	next_frame: Option<Task<()>>,
}

impl VisualizerPanel {
	/// Create the panel. It redraws when the app state changes (e.g. play is pressed), and when
	/// the now-playing panel has loaded a new cover.
	pub fn new(
		state: Entity<AppState>,
		now_playing: Entity<NowPlayingPanel>,
		cx: &mut Context<Self>,
	) -> Self {
		// A new track (state) may start a new album, which rolls new blobs.
		cx.observe(&state, |this, _, cx| {
			this.pick_lava_blobs(cx);
			cx.notify();
		})
		.detach();
		cx.observe(&now_playing, |_, _, cx| cx.notify()).detach();
		Self {
			state,
			now_playing,
			angle: 0.0,
			last_turn: None,
			speed: 0.0,
			easing: true,
			shown: None,
			blur_scope: BlurScope::default(),
			lava: LavaLamp::resting(),
			last_lava: None,
			lava_album: None,
			spectrum: Spectrum::default(),
			last_spectrum: None,
			band_width: Rc::new(Cell::new(0.0)),
			lines: LinesScene::default(),
			last_lines: None,
			canyon: CanyonScene::default(),
			last_canyon: None,
			earth: EarthScene::default(),
			last_earth: None,
			last_frame: Instant::now(),
			next_frame: None,
		}
	}

	/// Ask for another frame. Normally that is the monitor's next refresh; with the 60 FPS
	/// limit on, a timer waits out the rest of the 16.7 ms first (a `Task` is a background job
	/// that stops if it is dropped).
	fn request_next_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if !self.state.read(cx).settings.visualizer_60fps {
			self.next_frame = None;
			window.request_animation_frame();
			return;
		}
		let wait = (FRAME_60 - FRAME_EARLY).saturating_sub(self.last_frame.elapsed());
		self.next_frame = Some(cx.spawn(async move |this, cx| {
			cx.background_executor().timer(wait).await;
			this.update(cx, |_, cx| cx.notify()).ok();
		}));
	}

	/// For Album Art: turn the record on by the time since the last frame. Playing winds it up
	/// to full speed if it was stopped (or starts at full speed if it was only paused); stopping
	/// winds it down; pausing halts it at once. Returns whether to keep animating.
	fn turn(&mut self, cx: &Context<Self>) -> bool {
		let now = Instant::now();
		let elapsed = self.last_turn.map_or(Duration::ZERO, |last| now - last);
		match self.state.read(cx).transport {
			Transport::Paused => {
				// Halt immediately, and resume at full speed.
				self.speed = 1.0;
				self.easing = false;
				self.last_turn = None;
				return false;
			}
			Transport::Playing => {
				if self.easing {
					self.speed = eased_speed(self.speed, elapsed, true);
					self.easing = self.speed < 1.0;
				} else {
					self.speed = 1.0;
				}
			}
			Transport::Stopped => {
				self.easing = true;
				self.speed = eased_speed(self.speed, elapsed, false);
			}
		}
		self.angle = turned(self.angle, elapsed.mul_f32(self.speed));
		let moving = self.speed > 0.0 || self.state.read(cx).transport == Transport::Playing;
		self.last_turn = moving.then_some(now);
		moving
	}

	/// The playing track's cover grid, if it has been loaded and the track has one.
	fn current_art(&self, cx: &App) -> Option<Arc<ColourGrid>> {
		let path = &self.state.read(cx).now.as_ref()?.info.path;
		self.now_playing.read(cx).cover_grid(path)
	}

	/// For the dynamic presets: the cover whose colours to draw in. While stopped, the last
	/// cover is kept so the picture stays in its colours; a track without a cover (or nothing
	/// played yet) gives `None`.
	fn dynamic_cover(&mut self, cx: &Context<Self>) -> Option<&Arc<ColourGrid>> {
		match self.current_art(cx) {
			Some(grid) => self.shown = Some(grid),
			None if self.state.read(cx).transport != Transport::Stopped => self.shown = None,
			None => {} // stopped: the state has forgotten the track, but the picture remains
		}
		self.shown.as_ref()
	}

	/// For Dynamic Blur Scope: the colours of the playing track's cover (see
	/// [`Self::dynamic_cover`]), or the theme's.
	fn dynamic_scope_colours(&mut self, cx: &Context<Self>) -> ScopeColours {
		match self.dynamic_cover(cx) {
			Some(grid) => ScopeColours {
				wave: grid.scope_wave,
				trail: grid.scope_trail,
				background: Some(grid.scope_background),
			},
			None => theme_scope_colours(cx),
		}
	}

	/// For Dynamic Lava Lamp: the playing track's cover colours (see [`Self::dynamic_cover`]),
	/// or the theme's. The wax's hot zones run from the cover's rim colour (or a dimmed wax
	/// colour, if it has none) through its wax colour, on the lamp background picked from the
	/// cover (see `cover::lamp_colours`).
	fn dynamic_lava_colours(&mut self, cx: &Context<Self>) -> LampColours {
		match self.dynamic_cover(cx) {
			Some(grid) => {
				let background = grid.lamp_background;
				let warm = grid.lamp_wax;
				let cool = grid.lamp_rim.unwrap_or_else(|| dimmed(warm, background));
				LampColours {
					wax: WaxColours::HotZones { cool, warm },
					dark: background.l < 0.5,
					background: Some(background),
				}
			}
			None => theme_lava_colours(cx),
		}
	}

	/// For Dynamic Spectrum: the Dynamic Lava Lamp's colours for the playing track's cover (see
	/// [`Self::dynamic_lava_colours`]), so the bars get the same hot zones as the wax. Without
	/// a cover the lamp falls back to the theme's single accent, and the spectrum to the Theme
	/// Spectrum colours.
	/// For Dynamic Lines: the playing track's cover colours (see [`Self::dynamic_cover`]), or
	/// the Theme Lines colours. Uses the colours picked for Dynamic Blur Scope, because they
	/// were chosen for thin lines that must stand out against their background.
	fn dynamic_lines_colours(&mut self, cx: &Context<Self>) -> LinesColours {
		match self.dynamic_cover(cx) {
			Some(grid) => LinesColours::Dynamic {
				background: grid.scope_background,
				line: grid.scope_wave,
				sheen: grid.scope_trail,
			},
			None => theme_lines_colours(cx),
		}
	}

	/// For Dynamic Canyon: the playing track's cover colours (see [`Self::dynamic_cover`]), or
	/// the Theme Canyon colours. Uses the same cover colours as Dynamic Lines: a background, a
	/// line colour picked to stand out against it, and a third colour for the haze and light.
	fn dynamic_canyon_colours(&mut self, cx: &Context<Self>) -> CanyonColours {
		match self.dynamic_cover(cx) {
			Some(grid) => CanyonColours::Dynamic {
				background: grid.scope_background,
				line: grid.scope_wave,
				light: grid.scope_trail,
			},
			None => theme_canyon_colours(cx),
		}
	}

	/// For Dynamic Earth: the playing track's cover colours (see [`Self::dynamic_cover`]), or
	/// the Theme Earth colours. Uses the same cover colours as Dynamic Lines.
	fn dynamic_earth_colours(&mut self, cx: &Context<Self>) -> EarthColours {
		match self.dynamic_cover(cx) {
			Some(grid) => EarthColours::Dynamic {
				background: grid.scope_background,
				line: grid.scope_wave,
				light: grid.scope_trail,
			},
			None => theme_earth_colours(cx),
		}
	}

	fn dynamic_spectrum_colours(&mut self, cx: &Context<Self>) -> SpectrumColours {
		let lamp = self.dynamic_lava_colours(cx);
		match (lamp.wax, lamp.background) {
			(WaxColours::HotZones { cool, warm }, Some(background)) => SpectrumColours::HotZones {
				cool,
				warm,
				dark: lamp.dark,
				background,
			},
			_ => theme_spectrum_colours(cx),
		}
	}

	/// Blur Scope moves on in fixed 30 ms ticks rather than every display frame (see
	/// [`crate::blur_scope`]), so it asks to be drawn again when the next tick is due.
	fn render_blur_scope(&mut self, colours: ScopeColours, cx: &mut Context<Self>) -> AnyElement {
		// The album art record isn't drawn now, so keep its speed in step with playback: switching
		// to it while music plays then starts at full speed, and only a real stop winds it up.
		self.last_turn = None;
		self.easing = self.state.read(cx).transport == Transport::Stopped;
		self.speed = if self.easing { 0.0 } else { 1.0 };
		let now = Instant::now();
		let state = self.state.read(cx);
		let transport = state.transport;
		let scope = state.scope();
		let take_wave = || {
			let mut wave = vec![0.0; blur_scope::SAMPLES];
			if let Some(scope) = scope {
				scope.snapshot_smoothed(&mut wave);
			}
			wave.into()
		};
		self.next_frame = None;
		if self.blur_scope.advance(now, transport, take_wave) {
			let wait = self.blur_scope.until_next_tick(now);
			self.next_frame = Some(cx.spawn(async move |this, cx| {
				cx.background_executor().timer(wait).await;
				this.update(cx, |_, cx| cx.notify()).ok();
			}));
		}
		// The canvas paints after `render` returns, so it gets its own list of the waveforms.
		let waves = self.blur_scope.waves();
		let fade = self.blur_scope.fade();
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| {
				if let Some(background) = colours.background {
					window.paint_quad(fill(bounds, background.opacity(fade)));
				}
				// Inside a layer, every quad and glow shares one draw order, so GPUI skips
				// working out which of them lies on top of which. They are still drawn in the
				// order painted (oldest first), so the picture is the same.
				window.paint_layer(bounds, |window| {
					paint_blur_scope(bounds, &waves, colours, window)
				})
			},
		)
		.size_full()
		.into_any_element()
	}

	fn render_album_art(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
		let winding_down = self.state.read(cx).transport == Transport::Stopped && self.speed > 0.0;
		let grid = match self.current_art(cx) {
			Some(grid) => grid,
			// Stopped: the state has forgotten the track, but the record is still slowing down.
			None if winding_down => match self.shown.clone() {
				Some(grid) => grid,
				None => return div().into_any_element(),
			},
			None => {
				self.last_turn = None;
				return div().into_any_element(); // no cover (or nothing playing): an empty band
			}
		};
		self.shown = Some(grid.clone());
		if self.turn(cx) {
			self.request_next_frame(window, cx);
		}
		let angle = self.angle;
		// `grid` is an `Arc` (a shared, reference-counted pointer), so giving the canvas its
		// own handle copies a pointer, not the colours.
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| paint_album_art(bounds, &grid, angle, window),
		)
		.size_full()
		.into_any_element()
	}

	/// For both Lava Lamps: roll a new number and sizes of blobs when a different album starts
	/// playing (see [`is_new_album`]), and keep them while the same album plays on. Called
	/// whenever the app state changes, even while the lamp is hidden, so it is already right
	/// when the lamp is shown.
	///
	/// This follows the album rather than the cover: a track's cover loads in the background a
	/// moment after the track starts, so the cover would seem to change on every track.
	fn pick_lava_blobs(&mut self, cx: &App) {
		let state = self.state.read(cx);
		let album = state.now.as_ref().map(|now| {
			// The file's album tag, else the library's. (Not `now_labels`, which says
			// "Unknown Release" for every untagged track and would lump them all together.)
			let path = &now.info.path;
			let tag = now.info.album.as_deref();
			let library = state.track(path).and_then(|track| track.album.as_deref());
			album_key(tag.or(library), path)
		});
		if is_new_album(self.lava_album.as_deref(), album.as_deref()) {
			self.lava.set_seed(fresh_seed());
			self.lava_album = album;
		}
	}

	/// For Lava Lamp: move the wax on while music plays, at a steady heat. Paused, the
	/// wax freezes where it is. Stopped, the lamp cools and the blobs sink to rest in the pool,
	/// then it stops animating until the music starts again. Returns whether to keep animating.
	fn heat_lava(&mut self, cx: &Context<Self>) -> bool {
		let state = self.state.read(cx);
		if state.transport == Transport::Paused {
			self.last_lava = None;
			return false;
		}
		let now = Instant::now();
		let elapsed = self.last_lava.map_or(Duration::ZERO, |last| now - last);
		self.last_lava = Some(now);
		if state.transport == Transport::Stopped {
			let cooling = self.lava.cool(elapsed);
			if !cooling {
				self.last_lava = None;
			}
			return cooling;
		}
		self.lava.advance(elapsed);
		true
	}

	fn render_lava_lamp(
		&mut self,
		colours: LampColours,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> AnyElement {
		if self.heat_lava(cx) {
			self.request_next_frame(window, cx);
		}
		let lamp = self.lava;
		let style = LampStyle {
			colours: colours.wax,
			dark: colours.dark,
			// The font name is a `SharedString` (a cheaply shared string), so this copies a
			// pointer, not the text. The canvas needs its own because it paints after `render`.
			font_family: cx.theme().mono_font_family.clone(),
		};
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| {
				if let Some(background) = colours.background {
					window.paint_quad(fill(bounds, background));
				}
				paint_lamp(bounds, lamp, style, window)
			},
		)
		.size_full()
		.into_any_element()
	}

	/// For Spectrum: move the bars on towards the newest audio while music plays. Paused, they
	/// freeze where they are. Stopped, they and their caps sink to the bottom, then animation
	/// stops until the music starts again. Returns whether to keep animating.
	fn update_spectrum(&mut self, cx: &Context<Self>) -> bool {
		self.spectrum
			.set_bar_count(bar_count(self.band_width.get()));
		let state = self.state.read(cx);
		if state.transport == Transport::Paused {
			self.last_spectrum = None;
			return false;
		}
		let now = Instant::now();
		let elapsed = self.last_spectrum.map_or(Duration::ZERO, |last| now - last);
		self.last_spectrum = Some(now);
		let playing = state.transport == Transport::Playing;
		let band_db = match (playing, state.scope()) {
			(true, Some(scope)) => {
				// The scope holds audio at the sound card's rate; 48 kHz is a fair guess for
				// the moment before the engine has told us.
				let rate = state
					.now
					.as_ref()
					.map_or(48_000, |now| now.output.sample_rate);
				let mut samples = vec![0.0; window_len(rate)];
				scope.snapshot_smoothed(&mut samples);
				measure(&samples, rate, self.spectrum.bar_count())
			}
			// Stopped (or no audio device): no bands at all, so the bars sink.
			_ => Vec::new(),
		};
		self.spectrum.update(&band_db, elapsed);
		if !playing && self.spectrum.is_resting() {
			self.last_spectrum = None;
			return false;
		}
		true
	}

	fn render_spectrum(
		&mut self,
		colours: SpectrumColours,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> AnyElement {
		if self.update_spectrum(cx) {
			self.request_next_frame(window, cx);
		}
		// `Spectrum` is `Copy`, so the canvas (which paints after `render` returns) gets its
		// own copy of the bars.
		let spectrum = self.spectrum;
		// Another handle to the same width (copying the pointer, not making a second width).
		let band_width = Rc::clone(&self.band_width);
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| {
				band_width.set(f32::from(bounds.size.width));
				paint_spectrum(bounds, spectrum, colours, window)
			},
		)
		.size_full()
		.into_any_element()
	}

	/// For Lines: move the ribbons on by the time since the last frame, swelling with how loud
	/// the newest audio is (see [`LinesScene::advance`]), unless `music_pulse` is off. Returns
	/// whether to keep animating.
	fn update_lines(&mut self, music_pulse: bool, cx: &Context<Self>) -> bool {
		let now = Instant::now();
		let elapsed = self.last_lines.map_or(Duration::ZERO, |last| now - last);
		let (transport, level) = self.music_level(cx);
		// With the pulse off the ribbons hear silence, so they keep their calm idle motion.
		let music = if music_pulse { level } else { 0.0 };
		let moving = self.lines.advance(elapsed, transport, music);
		self.last_lines = moving.then_some(now);
		moving
	}

	/// For Lines and Canyon: whether music is playing, and how loud the newest audio is, as a
	/// level from 0 to 1 (see [`level`]). Paused, stopped or without an audio device it is 0.
	fn music_level(&self, cx: &Context<Self>) -> (Transport, f32) {
		let state = self.state.read(cx);
		let music = match (state.transport, state.scope()) {
			(Transport::Playing, Some(scope)) => {
				let mut samples = vec![0.0; LOUDNESS_SAMPLES];
				scope.snapshot_smoothed(&mut samples);
				level(loudness(&samples))
			}
			_ => 0.0,
		};
		(state.transport, music)
	}

	/// For Canyon: how loud each of its frequency bands is in the newest audio (decibels, bass
	/// first, see [`measure`]), or nothing when no music is playing.
	fn canyon_bands(&self, cx: &Context<Self>) -> Vec<f32> {
		let state = self.state.read(cx);
		match (state.transport, state.scope()) {
			(Transport::Playing, Some(scope)) => {
				// As for Spectrum: 48 kHz is a fair guess before the engine has told us.
				let rate = state
					.now
					.as_ref()
					.map_or(48_000, |now| now.output.sample_rate);
				let mut samples = vec![0.0; window_len(rate)];
				scope.snapshot_smoothed(&mut samples);
				measure(&samples, rate, CANYON_BANDS)
			}
			_ => Vec::new(),
		}
	}

	/// For Canyon: fly on by the time since the last frame, faster and with a higher curtain of
	/// light the louder the newest audio is, building the land from its frequency bands (see
	/// [`CanyonScene::advance`]). Returns whether to keep animating.
	fn update_canyon(&mut self, cx: &Context<Self>) -> bool {
		let now = Instant::now();
		let elapsed = self.last_canyon.map_or(Duration::ZERO, |last| now - last);
		let (transport, music) = self.music_level(cx);
		let bands = self.canyon_bands(cx);
		let moving = self.canyon.advance(elapsed, transport, music, &bands);
		self.last_canyon = moving.then_some(now);
		moving
	}

	/// For Earth: move the camera round its orbit by the time since the last frame (see
	/// [`EarthScene::advance`]). Returns whether to keep animating.
	fn update_earth(&mut self, cx: &Context<Self>) -> bool {
		let now = Instant::now();
		let elapsed = self.last_earth.map_or(Duration::ZERO, |last| now - last);
		let transport = self.state.read(cx).transport;
		let moving = self.earth.advance(elapsed, transport);
		self.last_earth = moving.then_some(now);
		moving
	}

	fn render_earth(
		&mut self,
		colours: EarthColours,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> AnyElement {
		if self.update_earth(cx) {
			self.request_next_frame(window, cx);
		}
		// `EarthScene` is `Copy`, so the canvas (which paints after `render` returns) gets its
		// own copy of the scene.
		let scene = self.earth;
		// Where the sun and Moon really are right now, by the clock (see `earth::sky_now`).
		let sky = sky_now();
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| paint_earth(bounds, scene, sky, colours, window),
		)
		.size_full()
		.into_any_element()
	}

	fn render_canyon(
		&mut self,
		colours: CanyonColours,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> AnyElement {
		if self.update_canyon(cx) {
			self.request_next_frame(window, cx);
		}
		// `CanyonScene` is `Copy`, so the canvas (which paints after `render` returns) gets its
		// own copy of the scene.
		let scene = self.canyon;
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| paint_canyon(bounds, scene, colours, window),
		)
		.size_full()
		.into_any_element()
	}

	fn render_lines(
		&mut self,
		shape: LinesShape,
		colours: LinesColours,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> AnyElement {
		let options = lines_options(&self.state.read(cx).settings, shape);
		if self.update_lines(options.music_pulse, cx) {
			self.request_next_frame(window, cx);
		}
		// `LinesScene` is `Copy`, so the canvas (which paints after `render` returns) gets its
		// own copy of the scene.
		let scene = self.lines;
		let glitter = options.glitter;
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| paint_lines(bounds, scene, shape, colours, glitter, window),
		)
		.size_full()
		.into_any_element()
	}
}

impl Render for VisualizerPanel {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		self.last_frame = Instant::now();
		let preset = self.state.read(cx).settings.visualizer_preset;
		let content = match preset {
			VisualizerPreset::BlurScope => {
				self.shown = None;
				let colours = chosen_scope_colours(&self.state.read(cx).settings);
				self.render_blur_scope(colours, cx)
			}
			VisualizerPreset::ThemeBlurScope => {
				self.shown = None;
				let colours = theme_scope_colours(cx);
				self.render_blur_scope(colours, cx)
			}
			VisualizerPreset::DynamicBlurScope => {
				let colours = self.dynamic_scope_colours(cx);
				self.render_blur_scope(colours, cx)
			}
			VisualizerPreset::AlbumArt => self.render_album_art(window, cx),
			VisualizerPreset::LavaLamp => {
				self.shown = None;
				let colours = theme_lava_colours(cx);
				self.render_lava_lamp(colours, window, cx)
			}
			VisualizerPreset::DynamicLavaLamp => {
				let colours = self.dynamic_lava_colours(cx);
				self.render_lava_lamp(colours, window, cx)
			}
			VisualizerPreset::Spectrum => {
				self.shown = None;
				self.render_spectrum(SpectrumColours::Classic, window, cx)
			}
			VisualizerPreset::ThemeSpectrum => {
				self.shown = None;
				let colours = theme_spectrum_colours(cx);
				self.render_spectrum(colours, window, cx)
			}
			VisualizerPreset::DynamicSpectrum => {
				let colours = self.dynamic_spectrum_colours(cx);
				self.render_spectrum(colours, window, cx)
			}
			VisualizerPreset::Lines | VisualizerPreset::Ribbons => {
				self.shown = None;
				let now = local_time();
				let colours = LinesColours::Classic {
					month: current_month(),
					daylight: daylight(now.hour, now.day),
				};
				self.render_lines(lines_shape(preset), colours, window, cx)
			}
			VisualizerPreset::ThemeLines | VisualizerPreset::ThemeRibbons => {
				self.shown = None;
				let colours = theme_lines_colours(cx);
				self.render_lines(lines_shape(preset), colours, window, cx)
			}
			VisualizerPreset::DynamicLines | VisualizerPreset::DynamicRibbons => {
				let colours = self.dynamic_lines_colours(cx);
				self.render_lines(lines_shape(preset), colours, window, cx)
			}
			VisualizerPreset::Canyon => {
				self.shown = None;
				self.render_canyon(CanyonColours::Classic, window, cx)
			}
			VisualizerPreset::ThemeCanyon => {
				self.shown = None;
				let colours = theme_canyon_colours(cx);
				self.render_canyon(colours, window, cx)
			}
			VisualizerPreset::DynamicCanyon => {
				let colours = self.dynamic_canyon_colours(cx);
				self.render_canyon(colours, window, cx)
			}
			VisualizerPreset::Earth => {
				self.shown = None;
				self.render_earth(EarthColours::Natural, window, cx)
			}
			VisualizerPreset::ThemeEarth => {
				self.shown = None;
				let colours = theme_earth_colours(cx);
				self.render_earth(colours, window, cx)
			}
			VisualizerPreset::DynamicEarth => {
				let colours = self.dynamic_earth_colours(cx);
				self.render_earth(colours, window, cx)
			}
		};
		// Album Art paints its own background (from the cover); black shows when there's none.
		// The dynamic presets paint the cover's colour over the theme's. Spectrum is always on
		// black; Theme and Dynamic Spectrum paint their own background. Blur Scope (in the
		// colour picked in Settings) is always on black too.
		let background = match preset {
			VisualizerPreset::ThemeBlurScope
			| VisualizerPreset::DynamicBlurScope
			| VisualizerPreset::LavaLamp
			| VisualizerPreset::DynamicLavaLamp
			| VisualizerPreset::ThemeSpectrum
			| VisualizerPreset::DynamicSpectrum
			| VisualizerPreset::ThemeLines
			| VisualizerPreset::DynamicLines
			| VisualizerPreset::ThemeRibbons
			| VisualizerPreset::DynamicRibbons
			| VisualizerPreset::ThemeCanyon
			| VisualizerPreset::DynamicCanyon
			| VisualizerPreset::ThemeEarth
			| VisualizerPreset::DynamicEarth => cx.theme().sidebar,
			VisualizerPreset::BlurScope
			| VisualizerPreset::AlbumArt
			| VisualizerPreset::Spectrum
			| VisualizerPreset::Lines
			| VisualizerPreset::Ribbons
			| VisualizerPreset::Canyon
			| VisualizerPreset::Earth => black(),
		};
		div().size_full().bg(background).child(content)
	}
}

/// Whether the Lava Lamps need new blobs: true when the `playing` album differs from the `last`
/// one they were rolled for (or none was yet). `playing` is `None` when nothing is playing
/// (e.g. stopped), which keeps the blobs as they are.
fn is_new_album(last: Option<&str>, playing: Option<&str>) -> bool {
	match playing {
		Some(album) => last != Some(album),
		None => false,
	}
}

/// What counts as "the album" when picking the Lava Lamp's blobs: the album name, or for a
/// track without one, the folder it is in (an untagged album is usually one folder).
fn album_key(album: Option<&str>, path: &Path) -> String {
	match album {
		Some(album) => album.to_string(),
		None => path
			.parent()
			.map(|folder| folder.display().to_string())
			.unwrap_or_default(),
	}
}

/// The angle (radians, kept within one turn) after turning from `angle` for `elapsed` at
/// [`RPM`].
fn turned(angle: f32, elapsed: Duration) -> f32 {
	let turns = elapsed.as_secs_f32() * RPM / 60.0;
	(angle + turns * TAU) % TAU
}

/// The record's speed (0 to 1) after `elapsed` more time of winding up (`up`) or winding down.
fn eased_speed(speed: f32, elapsed: Duration, up: bool) -> f32 {
	let step = elapsed.as_secs_f32() / WIND_TIME.as_secs_f32();
	if up {
		(speed + step).min(1.0)
	} else {
		(speed - step).max(0.0)
	}
}

/// Where the centre of each grid cell is, relative to the middle of a square of side `side`
/// turned by `angle` (clockwise on screen, where y grows downwards). Row by row from the top,
/// matching [`ColourGrid::colours`].
fn cell_centres(n: usize, side: f32, angle: f32) -> Vec<(f32, f32)> {
	let cell = side / n as f32;
	let (sin, cos) = angle.sin_cos();
	(0..n * n)
		.map(|k| {
			let x = ((k % n) as f32 + 0.5) * cell - side / 2.0;
			let y = ((k / n) as f32 + 0.5) * cell - side / 2.0;
			(x * cos - y * sin, x * sin + y * cos)
		})
		.collect()
}

/// Paint the turning, blurred cover as a round record in the middle of the band, as tall as
/// [`DISC_FILL`] of the band. Only the grid cells inside the circle are drawn, so turning the
/// grid turns the picture while the outline stays round.
fn paint_album_art(bounds: Bounds<Pixels>, grid: &ColourGrid, angle: f32, window: &mut Window) {
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	let side = width.min(height) * DISC_FILL;
	let cell = side / COLOUR_GRID as f32;
	let diameter = cell * BLOB_SIZE;
	let blur = cell * BLOB_BLUR;
	let centre = bounds.center();
	window.with_content_mask(Some(ContentMask { bounds }), |window| {
		window.paint_quad(fill(bounds, grid.background));
		// The blobs share one draw order in a layer (see `render_blur_scope`). The background
		// stays outside it: within a layer GPUI draws shadows before quads, so a background quad
		// in the same layer would cover the blobs.
		window.paint_layer(bounds, |window| {
			let centres = cell_centres(COLOUR_GRID, side, angle);
			for (&(x, y), &colour) in centres.iter().zip(&grid.colours) {
				if !in_disc(x, y, side) {
					continue;
				}
				let blob = Bounds::centered_at(
					point(centre.x + px(x), centre.y + px(y)),
					size(px(diameter), px(diameter)),
				);
				// A box shadow with fully rounded corners is a blurred circle, drawn by the GPU.
				let shadow = BoxShadow {
					color: colour,
					offset: point(px(0.0), px(0.0)),
					blur_radius: px(blur),
					spread_radius: px(0.0),
				};
				window.paint_shadows(blob, Corners::all(px(diameter / 2.0)), &[shadow]);
			}
		});
	});
}

/// Whether a cell centre `(x, y)` (relative to the middle) lies on a record `side` wide.
/// Turning doesn't change a point's distance from the middle, so the same cells stay in.
fn in_disc(x: f32, y: f32, side: f32) -> bool {
	x.hypot(y) <= side / 2.0
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn lines_and_ribbons_have_their_own_options() {
		let mut settings = Settings::default();
		settings.lines.glitter = false;
		settings.ribbons.music_pulse = false;
		let lines = lines_options(&settings, LinesShape::OneRibbon);
		let ribbons = lines_options(&settings, LinesShape::ThreeRibbons);
		assert!(!lines.glitter && lines.music_pulse);
		assert!(ribbons.glitter && !ribbons.music_pulse);
	}

	#[test]
	fn album_key_is_the_album_or_else_the_folder() {
		let path = Path::new("/music/Some Band/First Album/01 Song.flac");
		assert_eq!(album_key(Some("First Album"), path), "First Album");
		assert_eq!(album_key(None, path), "/music/Some Band/First Album");
		let next_track = Path::new("/music/Some Band/First Album/02 Other.flac");
		assert_eq!(album_key(None, path), album_key(None, next_track));
	}

	#[test]
	fn the_first_album_rolls_a_lamp() {
		assert!(is_new_album(None, Some("Oncle Jazz")));
	}

	#[test]
	fn the_lamp_stays_while_one_album_plays() {
		assert!(!is_new_album(Some("Oncle Jazz"), Some("Oncle Jazz")));
	}

	#[test]
	fn coming_back_to_an_album_rolls_a_new_lamp() {
		// Oncle Jazz, then another album, then Oncle Jazz again: a new roll each time.
		let mut last = None;
		let mut rolls = 0;
		for album in ["Oncle Jazz", "Oncle Jazz", "Other Album", "Oncle Jazz"] {
			if is_new_album(last, Some(album)) {
				rolls += 1;
				last = Some(album);
			}
		}
		assert_eq!(rolls, 3);
	}

	#[test]
	fn stopping_keeps_the_lamp() {
		assert!(!is_new_album(Some("Oncle Jazz"), None));
		assert!(!is_new_album(None, None));
	}

	#[test]
	fn a_full_turn_takes_1_8_seconds() {
		// 33⅓ turns a minute is one turn every 60 / 33⅓ = 1.8 seconds.
		let half = turned(0.0, Duration::from_millis(900));
		assert!(
			(half - TAU / 2.0).abs() < 1e-4,
			"half a turn in 0.9 s, got {half}"
		);
		let full = turned(0.0, Duration::from_millis(1800));
		assert!(
			full < 1e-3 || TAU - full < 1e-3,
			"back to the start, got {full}"
		);
	}

	#[test]
	fn the_record_winds_up_and_down_over_the_wind_time() {
		assert_eq!(eased_speed(0.0, WIND_TIME / 2, true), 0.5);
		assert_eq!(eased_speed(0.5, WIND_TIME, true), 1.0);
		assert_eq!(eased_speed(1.0, WIND_TIME / 2, false), 0.5);
		assert_eq!(eased_speed(0.5, WIND_TIME, false), 0.0);
	}

	#[test]
	fn turning_stays_within_one_turn() {
		let angle = turned(6.0, Duration::from_secs(100));
		assert!((0.0..TAU).contains(&angle));
	}

	#[test]
	fn unturned_cells_sit_in_rows_from_the_top_left() {
		let centres = cell_centres(2, 100.0, 0.0);
		assert_eq!(
			centres,
			[(-25.0, -25.0), (25.0, -25.0), (-25.0, 25.0), (25.0, 25.0)]
		);
	}

	#[test]
	fn a_quarter_turn_moves_the_top_left_cell_to_the_top_right() {
		let (x, y) = cell_centres(2, 100.0, TAU / 4.0)[0];
		assert!(
			(x - 25.0).abs() < 1e-4 && (y + 25.0).abs() < 1e-4,
			"got ({x}, {y})"
		);
	}

	#[test]
	fn the_record_keeps_the_middle_and_drops_the_corners() {
		let centres = cell_centres(COLOUR_GRID, 100.0, 0.0);
		let inside: Vec<bool> = centres.iter().map(|&(x, y)| in_disc(x, y, 100.0)).collect();
		let middle = COLOUR_GRID / 2 * COLOUR_GRID + COLOUR_GRID / 2;
		assert!(inside[middle], "the middle is on the record");
		assert!(!inside[0], "the top-left corner is cut off");
		assert!(
			!inside[COLOUR_GRID * COLOUR_GRID - 1],
			"the bottom-right corner is cut off"
		);
	}
}
