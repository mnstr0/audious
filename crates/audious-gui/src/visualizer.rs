//! The visualizer band under the toolbar. View → Change Visualizer… picks what it draws
//! (see [`VisualizerPreset`]):
//!
//! - **Blur Scope**, modelled on Audacious's Blur Scope. Audacious draws the waveform of the last
//!   512 samples into a pixel image, and before each new frame blurs and darkens the whole image,
//!   so old waveforms smear and fade behind the new one. Blurring pixels would mean drawing on
//!   the CPU, so this version gets the same look on the GPU instead: it remembers the last few
//!   waveforms and redraws them every frame, the older ones fainter and thicker. Like Audacious,
//!   each waveform is drawn as one vertical run per column, from the previous sample's height to
//!   this one. Each run is a plain rectangle (a GPUI quad), which the GPU draws far more cheaply
//!   than an anti-aliased line (a path). Only the idea is borrowed: this code is written from
//!   scratch and contains none of Audacious's Blur Scope code, which is under the GPL. Drawn on
//!   black, in the colour picked in Settings → Customization → Visualizer (see
//!   [`visualizer_colour`]).
//! - **Theme Blur Scope**: Blur Scope in the theme's accent colour, on the band's theme
//!   background.
//! - **Dynamic Blur Scope**: Blur Scope in colours taken from the playing track's cover (picked
//!   once per track, in the background, see [`ColourGrid`]). Tracks without a cover use the
//!   Theme Blur Scope colours.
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
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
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

/// Samples per waveform (the same as Audacious).
const SAMPLES: usize = 512;
/// Waveforms are dropped after this long. By then a waveform has faded to below
/// [`MIN_ALPHA`] (0.85 to the power of 20 steps is about 0.04), so it can barely be seen.
/// Counting in time rather than frames keeps the trail the same length on a 60 Hz and a 144 Hz
/// monitor.
const TRAIL_TIME: Duration = Duration::from_millis(320);
/// The trail keeps at most one waveform per step of this length (about one 60 Hz frame), and the
/// fading below is described per step. A faster monitor still refreshes the newest waveform on
/// every frame, but doesn't add more lines to draw.
const AGE_STEP: Duration = Duration::from_millis(16);
/// The length of one frame when the visualizer is limited to 60 frames per second.
const FRAME_60: Duration = Duration::from_nanos(16_666_667);
/// The timer fires this much early. A frame can only appear on a monitor refresh, so a timer that
/// fires just after a refresh would push the frame to the one after it and the rate would sag.
/// Firing early lets the frame land on the refresh closest to 16.7 ms.
const FRAME_EARLY: Duration = Duration::from_millis(4);
/// Waveforms fainter than this aren't drawn at all.
const MIN_ALPHA: f32 = 0.04;
/// Line width of the newest waveform, and how much wider it gets per step it ages (pixels).
const STROKE: f32 = 1.5;
const STROKE_GROWTH: f32 = 0.3;
/// How much of its brightness a waveform keeps per step it ages.
const FADE: f32 = 0.85;
/// Dynamic Blur Scope: how far a fading waveform has shifted into the trail colour (see
/// [`wave_colour`]), as `(how faded, how shifted)` points from 0 to 1. Between two points the
/// shift goes in a straight line. Half faded is 30% shifted, so most of the trail stays close
/// to the wave colour; by 80% faded it is 80% shifted.
const TRAIL_SHIFT: [(f32, f32); 4] = [(0.0, 0.0), (0.5, 0.3), (0.8, 0.8), (1.0, 1.0)];
/// How long the flat centre line takes to fade away once playback is stopped and the trail has
/// settled into it.
const STOP_FADE: Duration = Duration::from_millis(400);
/// Gap kept between the loudest peaks and the band's top and bottom edges (pixels).
const MARGIN: f32 = 2.0;
/// Blur Scope enlarges each track's waveforms so its loudest sample so far reaches the band's
/// edges (many tracks are mastered to peak a little below full scale, e.g. at -1 dB). This is
/// the quietest peak it enlarges up to (0.5 is -6 dB, so at most twice the size), so a quiet
/// intro isn't blown up to full height before the loud part arrives.
const MIN_PEAK: f32 = 0.5;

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

/// One waveform's samples. Shared (`Arc`, a reference-counted pointer) rather than owned, so
/// handing the whole trail to the painter each frame copies one pointer per waveform instead
/// of all its samples.
type Wave = Arc<[f32]>;

/// The colours a Blur Scope is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ScopeColours {
	/// The waveform.
	wave: Hsla,
	/// The colour older waveforms shift into as they fade; `None` keeps them in `wave`.
	trail: Option<Hsla>,
	/// Painted over the band's theme background, fading out with the picture when playback
	/// stops; `None` leaves the theme background showing.
	background: Option<Hsla>,
}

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
	/// The waveforms of the last [`TRAIL_TIME`], each with when it was taken, newest at the back.
	history: VecDeque<(Instant, Wave)>,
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
	/// For Blur Scope: when playback stopped and the picture began fading away; `None` otherwise.
	stopped_at: Option<Instant>,
	/// For Blur Scope: how visible the whole picture is, from 1 (fully) to 0 (gone).
	fade: f32,
	/// For Blur Scope: the loudest sample level of the playing track so far (see [`MIN_PEAK`]).
	peak: f32,
	/// For Blur Scope: the track `peak` belongs to, so it starts again for the next track.
	peak_track: Option<PathBuf>,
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
			history: VecDeque::new(),
			now_playing,
			angle: 0.0,
			last_turn: None,
			speed: 0.0,
			easing: true,
			shown: None,
			stopped_at: None,
			fade: 1.0,
			peak: 0.0,
			peak_track: None,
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

	/// Take a new waveform for the frame drawn at `now`. Returns whether to keep animating.
	fn advance(&mut self, now: Instant, cx: &Context<Self>) -> bool {
		let state = self.state.read(cx);
		if state.transport == Transport::Stopped {
			// First settle into the flat centre line (as when paused), then fade that away.
			if !is_settled(&self.history) {
				return record_frame(&mut self.history, now, None);
			}
			return self.fade_out(now);
		}
		self.stopped_at = None;
		self.fade = 1.0;
		if state.transport == Transport::Paused {
			// Leave the history untouched, so every waveform stays frozen at its position and
			// opacity, and stop animating.
			return false;
		}
		let mut wave = vec![0.0; SAMPLES];
		if let Some(scope) = state.scope() {
			scope.snapshot_smoothed(&mut wave);
		}
		let track = state.now.as_ref().map(|now| now.info.path.as_path());
		self.scale_to_peak(track, &mut wave);
		record_frame(&mut self.history, now, Some(wave.into()))
	}

	/// Enlarge `wave` so the loudest sample heard so far in `track` reaches the band's edges.
	/// Only the picture changes; the audio itself is never touched.
	fn scale_to_peak(&mut self, track: Option<&Path>, wave: &mut [f32]) {
		if self.peak_track.as_deref() != track {
			// A new track: forget the old one's peak. The path is copied (once per track)
			// because the state's copy may be gone by the time the next frame compares it.
			self.peak_track = track.map(Path::to_path_buf);
			self.peak = 0.0;
		}
		self.peak = held_peak(self.peak, wave);
		let gain = display_gain(self.peak);
		for sample in wave.iter_mut() {
			*sample *= gain;
		}
	}

	/// Once playback is stopped and the trail has settled, fade the picture away, then forget it. Returns whether
	/// to keep animating. (Pausing does not come here: a paused picture stays on screen.)
	fn fade_out(&mut self, now: Instant) -> bool {
		if self.history.is_empty() {
			return false; // nothing left to fade
		}
		let since = *self.stopped_at.get_or_insert(now);
		self.fade = stop_fade(now.saturating_duration_since(since));
		if self.fade <= 0.0 {
			self.history.clear();
			return false;
		}
		true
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

	fn render_blur_scope(
		&mut self,
		colours: ScopeColours,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> AnyElement {
		// The album art record isn't drawn now, so keep its speed in step with playback: switching
		// to it while music plays then starts at full speed, and only a real stop winds it up.
		self.last_turn = None;
		self.easing = self.state.read(cx).transport == Transport::Stopped;
		self.speed = if self.easing { 0.0 } else { 1.0 };
		let now = Instant::now();
		if self.advance(now, cx) {
			// Draw again on the next display frame (GPUI paces these to the monitor's refresh).
			self.request_next_frame(window, cx);
		}
		// The canvas paints later, after this function returns, so it gets its own copy of
		// the waveforms, each with its age.
		let waves = waves_with_ages(&self.history);
		let fade = self.fade;
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| {
				if let Some(background) = colours.background {
					window.paint_quad(fill(bounds, background.opacity(fade)));
				}
				// Inside a layer, every quad shares one draw order, so GPUI skips working out
				// which of these thousands of overlapping quads lies on top of which. They are
				// still drawn in the order painted (oldest first), so the picture is the same.
				window.paint_layer(bounds, |window| {
					paint_trail(bounds, &waves, colours, fade, window)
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
			// "Unknown Album" for every untagged track and would lump them all together.)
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
				self.render_blur_scope(colours, window, cx)
			}
			VisualizerPreset::ThemeBlurScope => {
				self.shown = None;
				let colours = theme_scope_colours(cx);
				self.render_blur_scope(colours, window, cx)
			}
			VisualizerPreset::DynamicBlurScope => {
				let colours = self.dynamic_scope_colours(cx);
				self.render_blur_scope(colours, window, cx)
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

/// Add `wave`, taken at `now`, as the newest waveform. Waveforms older than [`TRAIL_TIME`] are
/// dropped.
///
/// If the newest waveform was taken less than [`AGE_STEP`] after the one before it, `wave`
/// replaces it instead of being added. So the waveforms kept are always at least one step
/// apart, and a 144 Hz monitor draws no more lines than a 60 Hz one.
fn push_wave(history: &mut VecDeque<(Instant, Wave)>, now: Instant, wave: Wave) {
	if newest_is_too_close(history) {
		history.pop_back();
	}
	history.push_back((now, wave));
	while history
		.front()
		.is_some_and(|(taken, _)| now.saturating_duration_since(*taken) > TRAIL_TIME)
	{
		history.pop_front();
	}
}

/// Whether the newest waveform was taken less than [`AGE_STEP`] after the one before it.
fn newest_is_too_close(history: &VecDeque<(Instant, Wave)>) -> bool {
	let mut newest_first = history.iter().rev();
	match (newest_first.next(), newest_first.next()) {
		(Some((newest, _)), Some((before, _))) => {
			newest.saturating_duration_since(*before) < AGE_STEP
		}
		_ => false,
	}
}

/// Add the waveform for the frame drawn at `now` to `history`: `Some(wave)` while playing,
/// `None` once stopped. Returns whether to keep animating. (Pausing doesn't come here: the
/// history is left untouched.)
///
/// When stopped, flat lines are added so the trail fades into a still centre line. Once only
/// flat lines are left, nothing more is added and animation stops: the history is frozen, so
/// later redraws (e.g. from a volume change) draw exactly the same picture.
fn record_frame(history: &mut VecDeque<(Instant, Wave)>, now: Instant, wave: Option<Wave>) -> bool {
	match wave {
		Some(wave) => {
			push_wave(history, now, wave);
			true
		}
		None if is_settled(history) => false,
		None => {
			push_wave(history, now, vec![0.0; SAMPLES].into());
			true
		}
	}
}

/// Each remembered waveform with its age, oldest first, ready to paint.
///
/// Ages count back from the newest waveform rather than from the current time. While
/// animating the newest one was taken this very frame, so that is the same thing; while paused
/// it means the frozen trail looks the same however long ago it stopped, instead of fading
/// away (or changing) whenever something else makes the panel redraw.
fn waves_with_ages(history: &VecDeque<(Instant, Wave)>) -> Vec<(Duration, Wave)> {
	let Some((newest, _)) = history.back() else {
		return Vec::new();
	};
	history
		.iter()
		.map(|(taken, wave)| (newest.saturating_duration_since(*taken), Arc::clone(wave)))
		.collect()
}

/// How visible the picture still is (1 = fully, 0 = gone) `elapsed` after playback stopped.
fn stop_fade(elapsed: Duration) -> f32 {
	linear_fade(elapsed, STOP_FADE)
}

/// Fade straight from 1 to 0 over `total`, `elapsed` after the start.
fn linear_fade(elapsed: Duration, total: Duration) -> f32 {
	(1.0 - elapsed.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0)
}

/// True when nothing is left to fade out (every remembered waveform is a flat line).
fn is_settled(history: &VecDeque<(Instant, Wave)>) -> bool {
	history
		.iter()
		.all(|(_, wave)| wave.iter().all(|&s| s == 0.0))
}

/// Draw the waveforms (each with its age) oldest first, so the newest ends up on top, in
/// `colours` (see [`wave_colour`]) with the whole picture at `fade` visibility.
/// Any waveform fainter than [`MIN_ALPHA`] is skipped.
fn paint_trail(
	bounds: Bounds<Pixels>,
	waves: &[(Duration, Wave)],
	colours: ScopeColours,
	fade: f32,
	window: &mut Window,
) {
	let width = f32::from(bounds.size.width);
	let height = f32::from(bounds.size.height);
	let scale = window.scale_factor();
	for (age, wave) in waves {
		let (alpha, stroke) = trail_style(*age);
		let colour = wave_colour(colours, alpha).opacity(fade * alpha);
		if colour.a < MIN_ALPHA {
			continue; // too faint to see, so not worth drawing
		}
		for column in wave_columns(wave, width, height, stroke, scale) {
			let corner = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
			let rect = Bounds::from_corners(
				corner(column.left, column.top),
				corner(column.right, column.bottom),
			);
			window.paint_quad(fill(rect, colour));
		}
	}
}

/// One vertical run of a waveform, in pixels from the band's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Column {
	left: f32,
	right: f32,
	top: f32,
	bottom: f32,
}

/// The rectangles that draw one waveform in a band `width` × `height` pixels, left to right.
///
/// As in Audacious, neighbouring points are joined by a vertical run from one's height to the
/// other's, instead of a slanted line. `stroke` makes each run that much taller (half above,
/// half below), so older waveforms look thicker. Left and right edges are rounded to whole
/// screen pixels (`scale` is the screen pixels per band pixel): neighbouring columns then meet
/// exactly, with no half-covered pixel drawn twice, which would show as a faint seam.
fn wave_columns(samples: &[f32], width: f32, height: f32, stroke: f32, scale: f32) -> Vec<Column> {
	let snap = |x: f32| (x * scale).round() / scale;
	let points = waveform_points(samples, width, height);
	points
		.windows(2)
		.filter_map(|pair| {
			let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
			let (left, right) = (snap(x0), snap(x1));
			if right <= left {
				return None; // narrower than a screen pixel: the next column covers it
			}
			Some(Column {
				left,
				right,
				top: (y0.min(y1) - stroke / 2.0).max(0.0),
				bottom: (y0.max(y1) + stroke / 2.0).min(height),
			})
		})
		.collect()
}

/// Where to draw each point of a waveform in a band `width` × `height` pixels, left to right.
/// As in Audacious, a sample of 0 sits on the middle line and ±1 reaches the edges. There is at
/// most one point per pixel column, so narrow bands skip samples.
fn waveform_points(samples: &[f32], width: f32, height: f32) -> Vec<(f32, f32)> {
	if samples.is_empty() || width <= 0.0 || height <= 0.0 {
		return Vec::new();
	}
	let count = samples.len().min(width as usize).max(2);
	let middle = height / 2.0;
	let reach = (middle - MARGIN).max(0.0);
	(0..count)
		.map(|k| {
			let sample = samples[(k * samples.len() / count).min(samples.len() - 1)];
			let x = k as f32 * width / (count - 1) as f32;
			// Screen y grows downwards, so positive samples go up.
			let y = (middle - sample.clamp(-1.0, 1.0) * reach).clamp(0.0, height);
			(x, y)
		})
		.collect()
}

/// The loudest sample level heard so far: the larger of `held` and the loudest sample (up or
/// down) in `wave`. It only ever grows.
fn held_peak(held: f32, wave: &[f32]) -> f32 {
	wave.iter()
		.fold(held, |peak, sample| peak.max(sample.abs()))
}

/// How much to enlarge waveforms so a sample at `peak` reaches the band's edges. Peaks below
/// [`MIN_PEAK`] are treated as [`MIN_PEAK`], which caps the enlargement.
fn display_gain(peak: f32) -> f32 {
	1.0 / peak.max(MIN_PEAK)
}

/// Brightness (0–1) and line width for a waveform taken `age` ago (zero = brand new).
fn trail_style(age: Duration) -> (f32, f32) {
	let steps = age.as_secs_f32() / AGE_STEP.as_secs_f32();
	let alpha = FADE.powf(steps);
	let stroke = STROKE + STROKE_GROWTH * steps;
	(alpha, stroke)
}

/// The colour of a waveform that has faded to `alpha` brightness (1 = brand new). With a trail
/// colour, it shifts from the wave colour to the trail colour as it fades, slowly at first and
/// faster later (see [`trail_shift`]). Without one it stays the wave colour.
fn wave_colour(colours: ScopeColours, alpha: f32) -> Hsla {
	match colours.trail {
		Some(trail) => mix(colours.wave, trail, trail_shift(1.0 - alpha)),
		None => colours.wave,
	}
}

/// How far (0 to 1) a waveform that is `faded` (0 = brand new, 1 = gone) has shifted into the
/// trail colour: read off the [`TRAIL_SHIFT`] points, in a straight line between the two
/// either side of `faded`.
fn trail_shift(faded: f32) -> f32 {
	let faded = faded.clamp(0.0, 1.0);
	for pair in TRAIL_SHIFT.windows(2) {
		let [(faded0, shift0), (faded1, shift1)] = [pair[0], pair[1]];
		if faded <= faded1 {
			let along = (faded - faded0) / (faded1 - faded0);
			return shift0 + (shift1 - shift0) * along;
		}
	}
	1.0
}

/// The colour `amount` of the way from `from` to `to` (0 gives `from`, 1 gives `to`). The hue
/// turns the shorter way round the colour wheel, so red to green passes through orange and
/// yellow, staying vivid, rather than through a muddy brown as mixing red and green paint would.
fn mix(from: Hsla, to: Hsla, amount: f32) -> Hsla {
	let amount = amount.clamp(0.0, 1.0);
	let between = |a: f32, b: f32| a + (b - a) * amount;
	// How far to turn the hue: wrapped into -½..½ of a turn, so it takes the shorter way.
	let turn = (to.h - from.h + 0.5).rem_euclid(1.0) - 0.5;
	Hsla {
		h: (from.h + turn * amount).rem_euclid(1.0),
		s: between(from.s, to.s),
		l: between(from.l, to.l),
		a: between(from.a, to.a),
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
	fn silence_is_a_flat_middle_line() {
		let points = waveform_points(&[0.0; SAMPLES], 400.0, 100.0);
		assert!(points.iter().all(|&(_, y)| y == 50.0));
	}

	#[test]
	fn points_span_the_full_width() {
		let points = waveform_points(&[0.0; SAMPLES], 400.0, 100.0);
		assert_eq!(points.first().map(|p| p.0), Some(0.0));
		assert_eq!(points.last().map(|p| p.0), Some(400.0));
	}

	#[test]
	fn at_most_one_point_per_pixel_column() {
		assert_eq!(waveform_points(&[0.0; SAMPLES], 100.0, 50.0).len(), 100);
		assert_eq!(
			waveform_points(&[0.0; SAMPLES], 2000.0, 50.0).len(),
			SAMPLES
		);
	}

	#[test]
	fn loud_samples_reach_the_edges_but_stay_inside() {
		let points = waveform_points(&[1.0, -1.0, 5.0, -5.0], 400.0, 100.0);
		let ys: Vec<f32> = points.iter().map(|p| p.1).collect();
		assert_eq!(ys, [MARGIN, 100.0 - MARGIN, MARGIN, 100.0 - MARGIN]);
	}

	#[test]
	fn held_peak_takes_the_loudest_sample_either_way_and_never_drops() {
		assert_eq!(held_peak(0.0, &[0.2, -0.88, 0.5]), 0.88);
		assert_eq!(
			held_peak(0.88, &[0.1, -0.3]),
			0.88,
			"quieter audio keeps the peak"
		);
	}

	#[test]
	fn the_held_peak_is_drawn_at_the_edge() {
		// A track mastered to peak at -1.1 dB (0.88 of full scale) fills the band.
		let gain = display_gain(0.88);
		assert!((0.88 * gain - 1.0).abs() < 1e-6);
		assert_eq!(display_gain(1.0), 1.0, "full-scale tracks stay as they are");
	}

	#[test]
	fn quiet_peaks_are_enlarged_at_most_to_the_limit() {
		assert_eq!(display_gain(0.0), 1.0 / MIN_PEAK);
		assert_eq!(display_gain(0.1), 1.0 / MIN_PEAK);
	}

	#[test]
	fn empty_or_zero_size_gives_no_points() {
		assert!(waveform_points(&[], 400.0, 100.0).is_empty());
		assert!(waveform_points(&[0.5], 0.0, 100.0).is_empty());
		assert!(waveform_points(&[0.5], 400.0, 0.0).is_empty());
	}

	#[test]
	fn columns_cover_the_width_without_gaps_or_overlaps() {
		let wave: Vec<f32> = (0..SAMPLES).map(|i| (i as f32 * 0.1).sin()).collect();
		for (width, scale) in [(400.0, 1.0), (333.3, 1.0), (1000.0, 2.0), (250.0, 1.25)] {
			let columns = wave_columns(&wave, width, 100.0, STROKE, scale);
			assert_eq!(columns.first().map(|c| c.left), Some(0.0));
			assert!(
				columns
					.last()
					.is_some_and(|c| (c.right - width).abs() <= 0.5 / scale)
			);
			for pair in columns.windows(2) {
				assert_eq!(pair[0].right, pair[1].left, "width {width}, scale {scale}");
			}
		}
	}

	#[test]
	fn silence_is_a_band_stroke_tall_on_the_middle_line() {
		let columns = wave_columns(&[0.0; SAMPLES], 400.0, 100.0, 4.0, 1.0);
		assert!(!columns.is_empty());
		assert!(columns.iter().all(|c| c.top == 48.0 && c.bottom == 52.0));
	}

	#[test]
	fn a_jump_is_joined_by_a_run_covering_it() {
		let columns = wave_columns(&[-1.0, 1.0], 400.0, 100.0, 2.0, 1.0);
		assert_eq!(
			columns,
			[Column {
				left: 0.0,
				right: 400.0,
				top: MARGIN - 1.0,
				bottom: 100.0 - MARGIN + 1.0,
			}]
		);
	}

	#[test]
	fn column_edges_land_on_whole_screen_pixels() {
		for scale in [1.0, 2.0, 1.5] {
			for c in wave_columns(&[0.0; SAMPLES], 333.3, 100.0, STROKE, scale) {
				for edge in [c.left, c.right] {
					let screen = edge * scale;
					assert!((screen - screen.round()).abs() < 1e-3, "{edge} at {scale}");
				}
			}
		}
	}

	#[test]
	fn a_zero_size_band_has_no_columns() {
		assert!(wave_columns(&[0.5; SAMPLES], 0.0, 100.0, STROKE, 1.0).is_empty());
		assert!(wave_columns(&[0.5; SAMPLES], 400.0, 0.0, STROKE, 1.0).is_empty());
	}

	#[test]
	fn older_waveforms_are_fainter_and_thicker() {
		assert_eq!(trail_style(Duration::ZERO), (1.0, STROKE));
		for ms in 1..=200 {
			let (older_alpha, older_stroke) = trail_style(Duration::from_millis(ms));
			let (newer_alpha, newer_stroke) = trail_style(Duration::from_millis(ms - 1));
			assert!(older_alpha < newer_alpha);
			assert!(older_stroke > newer_stroke);
		}
	}

	/// Play one frame, pause, and let the trail settle. Returns the history and the time of
	/// the last frame drawn.
	fn settled_after_pause() -> (VecDeque<(Instant, Wave)>, Instant) {
		let start = Instant::now();
		let mut history = VecDeque::new();
		record_frame(&mut history, start, Some(vec![0.5; SAMPLES].into()));
		let mut t = start;
		while record_frame(&mut history, t, None) {
			t += Duration::from_millis(16);
		}
		(history, t)
	}

	#[test]
	fn redraws_while_paused_draw_the_same_picture() {
		let (mut history, t) = settled_after_pause();
		let settled = waves_with_ages(&history);
		assert!(!settled.is_empty(), "the centre line is drawn");
		// Redraws at irregular times later (volume scrolls, the clock ticking).
		for ms in [3, 40, 41, 900, 5000] {
			assert!(!record_frame(
				&mut history,
				t + Duration::from_millis(ms),
				None
			));
			assert_eq!(waves_with_ages(&history), settled, "redraw {ms} ms later");
		}
	}

	#[test]
	fn the_newest_line_is_drawn_at_full_brightness_while_paused() {
		let (history, _) = settled_after_pause();
		let newest_age = waves_with_ages(&history).last().map(|(age, _)| *age);
		assert_eq!(newest_age, Some(Duration::ZERO));
	}

	#[test]
	fn pausing_fades_the_trail_before_stopping() {
		let start = Instant::now();
		let mut history = VecDeque::new();
		record_frame(&mut history, start, Some(vec![0.5; SAMPLES].into()));
		assert!(
			record_frame(&mut history, start + Duration::from_millis(16), None),
			"keeps animating while the old waveform fades"
		);
	}

	#[test]
	fn stopping_fades_the_picture_from_full_to_nothing() {
		assert_eq!(stop_fade(Duration::ZERO), 1.0);
		let half = stop_fade(STOP_FADE / 2);
		assert!((half - 0.5).abs() < 1e-4, "halfway, got {half}");
		assert_eq!(stop_fade(STOP_FADE), 0.0);
		assert_eq!(stop_fade(STOP_FADE * 10), 0.0, "stays gone");
	}

	#[test]
	fn nothing_is_drawn_before_anything_has_played() {
		let mut history = VecDeque::new();
		assert!(!record_frame(&mut history, Instant::now(), None));
		assert!(history.is_empty());
	}

	/// Push a waveform every `interval` for a second, like a monitor running at that rate.
	fn trail_after_one_second(interval: Duration) -> VecDeque<(Instant, Wave)> {
		let start = Instant::now();
		let mut history = VecDeque::new();
		let mut t = Duration::ZERO;
		while t <= Duration::from_secs(1) {
			push_wave(&mut history, start + t, vec![0.0; 4].into());
			t += interval;
		}
		history
	}

	/// How long ago the oldest waveform was taken, seen from the newest.
	fn trail_span(history: &VecDeque<(Instant, Wave)>) -> Duration {
		match (history.front(), history.back()) {
			(Some((oldest, _)), Some((newest, _))) => *newest - *oldest,
			_ => Duration::ZERO,
		}
	}

	#[test]
	fn trail_drops_waveforms_older_than_trail_time() {
		let history = trail_after_one_second(Duration::from_millis(10));
		assert!(trail_span(&history) <= TRAIL_TIME);
	}

	#[test]
	fn trail_lasts_the_same_time_at_60_and_144_hz() {
		for hz in [60, 144] {
			let interval = Duration::from_secs(1) / hz;
			let span = trail_span(&trail_after_one_second(interval));
			// Kept waveforms are at least one step apart (up to a frame more), so the oldest
			// one left can be that much younger than the trail time.
			assert!(
				span <= TRAIL_TIME && span + AGE_STEP + interval > TRAIL_TIME,
				"{hz} Hz: the trail spans {span:?}"
			);
		}
	}

	/// The most waveforms the trail can hold when they are kept one step apart.
	fn most_waveforms() -> usize {
		(TRAIL_TIME.as_millis() / AGE_STEP.as_millis()) as usize + 1
	}

	#[test]
	fn a_fast_monitor_draws_about_as_many_lines_as_a_60_hz_one() {
		let at_60 = trail_after_one_second(Duration::from_secs(1) / 60).len();
		for interval_ms in [1, 7, 10] {
			let count = trail_after_one_second(Duration::from_millis(interval_ms)).len();
			assert!(
				count <= most_waveforms(),
				"{interval_ms} ms: {count} waveforms"
			);
			// 60 Hz frames are 16.7 ms apart, a touch more than a step, so a very fast monitor
			// (waveforms exactly a step apart) can fit one more in.
			assert!(
				count <= at_60 + 1,
				"{interval_ms} ms: {count}, 60 Hz: {at_60}"
			);
		}
		assert!(at_60 <= most_waveforms(), "60 Hz: {at_60} waveforms");
	}

	#[test]
	fn kept_waveforms_are_at_least_one_step_apart() {
		for interval_ms in [1, 7, 10, 17] {
			let history = trail_after_one_second(Duration::from_millis(interval_ms));
			let kept: Vec<Instant> = history.iter().map(|(taken, _)| *taken).collect();
			// The newest may be closer: it is replaced every frame until its step is up.
			let older = &kept[..kept.len() - 1];
			for pair in older.windows(2) {
				assert!(pair[1] - pair[0] >= AGE_STEP, "{interval_ms} ms");
			}
		}
	}

	#[test]
	fn a_waveform_within_a_step_replaces_the_newest() {
		let start = Instant::now();
		let mut history = VecDeque::new();
		push_wave(&mut history, start, vec![0.1; 4].into());
		push_wave(
			&mut history,
			start + Duration::from_millis(7),
			vec![0.2; 4].into(),
		);
		push_wave(
			&mut history,
			start + Duration::from_millis(14),
			vec![0.3; 4].into(),
		);
		assert_eq!(history.len(), 2, "the second waveform was replaced");
		assert_eq!(history.back().map(|(_, wave)| wave[0]), Some(0.3));
		assert_eq!(history.front().map(|(_, wave)| wave[0]), Some(0.1));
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

	fn colours(trail: Option<Hsla>) -> ScopeColours {
		ScopeColours {
			wave: gpui::hsla(0.0, 0.9, 0.5, 1.0), // red
			trail,
			background: None,
		}
	}

	#[test]
	fn a_new_waveform_is_the_wave_colour_and_an_old_one_the_trail_colour() {
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		let colours = colours(Some(green));
		assert_eq!(wave_colour(colours, 1.0), colours.wave);
		let old = wave_colour(colours, 0.0);
		let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
		assert!(
			close(old.h, green.h) && close(old.s, green.s) && close(old.l, green.l),
			"green, got {old:?}"
		);
	}

	#[test]
	fn a_half_faded_waveform_stays_close_to_the_wave_colour() {
		let green = gpui::hsla(0.4, 0.8, 0.5, 1.0);
		// Half faded is only 30% of the way from red to green.
		let half = wave_colour(colours(Some(green)), 0.5);
		assert!((half.h - 0.12).abs() < 1e-5, "orange, got {half:?}");
		assert!((half.s - 0.87).abs() < 1e-5, "got {half:?}");
	}

	#[test]
	fn the_trail_shift_follows_its_points() {
		let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
		assert!(close(trail_shift(0.0), 0.0));
		assert!(
			close(trail_shift(0.25), 0.15),
			"half way to the first point"
		);
		assert!(close(trail_shift(0.5), 0.3));
		assert!(close(trail_shift(0.8), 0.8));
		assert!(close(trail_shift(1.0), 1.0));
	}

	#[test]
	fn the_trail_shift_never_goes_backwards() {
		let shifts: Vec<f32> = (0..=100).map(|k| trail_shift(k as f32 / 100.0)).collect();
		assert!(
			shifts.windows(2).all(|pair| pair[1] >= pair[0]),
			"got {shifts:?}"
		);
	}

	#[test]
	fn without_a_trail_colour_waveforms_keep_the_wave_colour() {
		let colours = colours(None);
		for alpha in [1.0, 0.5, 0.0] {
			assert_eq!(wave_colour(colours, alpha), colours.wave);
		}
	}

	#[test]
	fn mixing_turns_the_hue_the_short_way_round() {
		// From magenta-red (0.9) to orange (0.1): through red (0.0), not through green.
		let from = gpui::hsla(0.9, 1.0, 0.5, 1.0);
		let to = gpui::hsla(0.1, 1.0, 0.5, 1.0);
		let middle = mix(from, to, 0.5);
		assert!(
			middle.h < 1e-5 || middle.h > 1.0 - 1e-5,
			"red, got {middle:?}"
		);
		assert!((mix(from, to, 0.25).h - 0.95).abs() < 1e-5);
		assert!((mix(to, from, 0.25).h - 0.05).abs() < 1e-5);
	}
}
