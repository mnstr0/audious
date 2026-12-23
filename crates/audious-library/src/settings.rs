//! User settings, `~/.config/audious/settings.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::{parse_json, read_if_exists, write_atomic};

/// The extra stereo intensity a new settings file starts with (the same default as Audacious).
const DEFAULT_EXTRA_STEREO_INTENSITY: f32 = 2.5;

/// Every field has a default, and unknown fields are ignored, so settings files survive
/// upgrades in both directions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
	/// Folders scanned into the library.
	pub music_roots: Vec<PathBuf>,
	/// Name of the color theme. `None` uses the default, Dynamic Dark (which looks like One
	/// Dark while the playing track has no cover).
	pub theme: Option<String>,
	pub volume: f32,
	/// Output device selector (see `audious devices`). `None` = system default.
	pub output_device: Option<String>,
	/// Sound card for exclusive mode: an ALSA card id on Linux (e.g. `USB`), a Core Audio
	/// device UID on macOS. Remembered even when exclusive mode is off.
	pub exclusive_card: Option<String>,
	pub exclusive: bool,
	/// Sound cards (by full name, e.g. `Schiit Bifrost 2 Unison USB`) whose volume is fixed at
	/// 100% in exclusive mode, when they have no volume control of their own, so playback
	/// stays bit-perfect and the amplifier sets the volume. Remembered per card.
	pub fixed_volume_cards: Vec<String>,
	pub shuffle: bool,
	/// With shuffle on, pick each next track at random from the whole playlist (any track but
	/// the one playing), instead of playing every track once before any repeats. Off by default.
	pub true_shuffle: bool,
	/// Keep parts of the interface that normally fold away (such as the sections of the
	/// Settings sidebar) open and reachable with the keyboard. Modelled on Zed's "Accessible
	/// Mode". Off by default.
	pub accessible_mode: bool,
	pub repeat: Repeat,
	/// How many recently played tracks the history keeps.
	pub history_limit: usize,
	/// Which ReplayGain value evens out loudness between tracks, if any.
	pub replay_gain: ReplayGain,
	/// With ReplayGain on, lower the gain when it would make a track clip.
	pub replay_gain_prevent_clipping: bool,
	/// With ReplayGain on, extra gain in dB added to every file.
	pub replay_gain_preamp_db: f32,
	/// With ReplayGain on, gain in dB for files without ReplayGain tags.
	pub replay_gain_untagged_db: f32,
	/// Skip the silence at the start and end of each track.
	pub skip_silence: bool,
	/// Fade each track into the next.
	pub crossfade: bool,
	/// Crossfade length in seconds.
	pub crossfade_seconds: u32,
	/// Whether the equalizer is on.
	pub equalizer: bool,
	/// Equalizer preamp in dB, used when it isn't automatic.
	pub equalizer_preamp_db: f32,
	/// Whether the equalizer preamp follows the bands by itself. `None` until the user chooses:
	/// see [`Settings::equalizer_auto_preamp`].
	pub equalizer_preamp_auto: Option<bool>,
	/// Equalizer band gains in dB, lowest band first. Kept as a list rather than a fixed-size
	/// array so a file with the wrong number of values still loads: missing bands are 0 dB and
	/// extra ones are ignored.
	pub equalizer_gains_db: Vec<f32>,
	/// Whether the extra stereo effect (a wider stereo image) is on.
	pub extra_stereo: bool,
	/// How far extra stereo pushes the channels apart: 1 is unchanged and 5 is the
	/// widest.
	pub extra_stereo_intensity: f32,
	/// Play the same sound on both channels (the average of left and right).
	pub mono: bool,
	/// Keep the volume even within and between tracks (the background music effect).
	pub background_music: bool,
	/// Turn the volume down for a moment when a peak is too loud, instead of cutting the peak off
	/// flat. Takes over from the "soft clipping" of older versions, so a file that has that on
	/// starts with this on.
	#[serde(alias = "soft_clipping")]
	pub limiter: bool,
	/// While bit-perfect mode is on: the effects it turned off, to turn back on when it is
	/// switched off again. `None` when bit-perfect mode is off.
	pub bit_perfect_restore: Option<BitPerfectRestore>,
	pub left_dock: Dock,
	/// Which panel the left dock shows: the library or the list of playlists. Only one of
	/// them is open at a time.
	pub left_panel: LeftPanel,
	pub right_dock: Dock,
	/// Whether the visualizer band under the toolbar is shown. On by default.
	pub visualizer: bool,
	/// Visualizer band height in pixels, once the user has dragged it. `None` uses the
	/// layout's default height.
	pub visualizer_height: Option<f32>,
	/// Which visualizer the band draws. A name this version doesn't know (a visualizer that
	/// was removed) loads as the default instead of making the whole file unreadable.
	#[serde(deserialize_with = "preset_or_default")]
	pub visualizer_preset: VisualizerPreset,
	/// Limit the visualizer to 60 frames per second instead of the monitor's refresh rate.
	/// On by default.
	pub visualizer_60fps: bool,
	/// Slow the visualizer to 30 frames per second while another window has the focus, to save
	/// power. Doesn't apply in full screen. On by default.
	pub visualizer_slow_unfocused: bool,
	/// The waveform color of the Blur Scope visualizer (not Theme or Dynamic Blur Scope).
	/// Also reads `blur_scope_colour`, its name in settings saved before the spelling changed.
	#[serde(alias = "blur_scope_colour")]
	pub blur_scope_color: VisualizerColor,
	/// The last color picked for Blur Scope with the desktop's color picker, as `0xRRGGBB`.
	/// Kept when a preset color is chosen afterwards, so it stays one click away. `None`
	/// until a color has been picked.
	pub blur_scope_custom_rgb: Option<u32>,
	/// Colors picked from album covers with the now-playing eyedropper, as `0xRRGGBB`. The
	/// Dynamic themes and visualizers are built around a cover's picked color instead of the
	/// colors they find in it. Keyed by the cover image's fingerprint written in hex (see
	/// [`Settings::cover_color`]), so every track showing that picture shares the color.
	/// Also reads `cover_colours`, its name in settings saved before the spelling changed.
	#[serde(alias = "cover_colours")]
	pub cover_colors: BTreeMap<String, u32>,
	/// Options for the Lines visualizers (Lines, Theme Lines, Dynamic Lines).
	pub lines: LinesOptions,
	/// Options for the Ribbons visualizers (Ribbons, Theme Ribbons, Dynamic Ribbons).
	pub ribbons: LinesOptions,
	/// Full-screen visualizer: keep the now-playing card (cover, title, artist, album) on
	/// screen instead of letting it fade away after a few seconds. Off by default.
	pub keep_full_screen_info: bool,
	/// Full-screen visualizer: the corner of the screen the now-playing card sits in, in every
	/// window layout. Bottom left by default.
	pub full_screen_info_corner: ScreenCorner,
	/// Portrait windows only: now-playing strip height in pixels, once the user has dragged
	/// it. `None` uses the default height.
	pub now_playing_strip_height: Option<f32>,
	/// Portrait windows only: library strip height in pixels, once the user has dragged it.
	/// `None` uses a share of the window height.
	pub portrait_library_height: Option<f32>,
	/// Show the seek bar right under the toolbar instead of at the bottom of the window.
	pub seek_bar_at_top: bool,
	/// Show the playlist's position column (`#`: each track's place in the playlist, and the
	/// play/pause icon on the playing track). On by default.
	pub show_position_column: bool,
	/// Show the tab bar above the playlist, with a tab for each playlist. On by default.
	pub show_playlist_tabs: bool,
	/// Darken the whole window a little while music is paused or stopped. Off by default.
	pub dim_when_paused: bool,
	/// How dark the window gets when dimmed, as the opacity of a black layer: weak
	/// ([`DIM_WEAK`]), medium ([`DIM_MEDIUM`], the default) or strong ([`DIM_STRONG`]).
	/// Read it through [`Settings::dim_strength`], which keeps a hand-edited value in range.
	pub dim_intensity: f32,
	/// Show a desktop notification when a new track starts playing. On by default.
	pub track_notifications: bool,
	/// How big the cover art cache (`~/.cache/audious/covers/`) may grow, in megabytes.
	pub cover_cache_mb: u32,
	/// How much the whole interface is magnified: 1.0 is normal size, 2.0 twice as big.
	/// Read it through [`Settings::ui_scale`], which turns a hand-edited value outside
	/// [`UI_SCALES`] back into 1.0.
	pub ui_scale: f32,
	pub window: Option<WindowSize>,
	/// Where playback was when the app last closed.
	pub resume: Option<Resume>,
}

/// Repeat mode, saved as `"off"`, `"all"` or `"one"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
	#[default]
	Off,
	All,
	One,
}

impl Repeat {
	/// Every mode, in the order the repeat button cycles through them.
	pub const ALL: [Repeat; 3] = [Repeat::Off, Repeat::All, Repeat::One];

	/// The mode after this one when the repeat button is pressed: off, all, one, off, ...
	pub fn next(self) -> Repeat {
		match self {
			Repeat::Off => Repeat::All,
			Repeat::All => Repeat::One,
			Repeat::One => Repeat::Off,
		}
	}
}

/// ReplayGain mode, saved as `"off"`, `"track"`, `"album"` or `"automatic"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReplayGain {
	#[default]
	Off,
	/// Each track's own gain: every song plays at about the same loudness.
	Track,
	/// The album's gain: albums match each other, songs within one keep their differences.
	Album,
	/// Album gain normally, track gain while shuffling songs from different albums. Shuffling
	/// a single album keeps the album gain. Same idea as Audacious's "Based on shuffle".
	Automatic,
}

impl ReplayGain {
	/// Every mode, in the order they are listed in the settings dropdown.
	pub const ALL: [ReplayGain; 4] = [
		ReplayGain::Off,
		ReplayGain::Track,
		ReplayGain::Album,
		ReplayGain::Automatic,
	];
}

/// The panel shown in the left dock (or, in portrait windows, the strip under the playlist),
/// saved as `"library"` or `"playlists"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LeftPanel {
	/// The music library (artists, albums, tracks).
	#[default]
	Library,
	/// Every playlist, one per row, in tab order.
	Playlists,
}

/// A corner of the screen, saved as `"top-left"`, `"top-right"`, `"bottom-left"` or
/// `"bottom-right"`. Used for where the full-screen visualizer's track info card sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScreenCorner {
	TopLeft,
	TopRight,
	#[default]
	BottomLeft,
	BottomRight,
}

impl ScreenCorner {
	/// Every corner, in the order they are listed in the settings dropdown.
	pub const ALL: [ScreenCorner; 4] = [
		ScreenCorner::TopLeft,
		ScreenCorner::TopRight,
		ScreenCorner::BottomLeft,
		ScreenCorner::BottomRight,
	];
}

/// The effects bit-perfect mode switched off, remembered so switching it off again brings
/// them back. Only the on/off state is kept: the effects' own settings (equalizer bands,
/// crossfade length, ...) are never changed by bit-perfect mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BitPerfectRestore {
	pub replay_gain: ReplayGain,
	pub equalizer: bool,
	pub extra_stereo: bool,
	pub mono: bool,
	pub background_music: bool,
	#[serde(alias = "soft_clipping")]
	pub limiter: bool,
	pub crossfade: bool,
}

/// Read a saved visualizer name, falling back to the default visualizer if this version
/// doesn't have one by that name.
///
/// Without this, one removed visualizer (such as the old `"theme-pool"`) made `Settings::load`
/// treat the whole file as corrupt and start from defaults, losing the music folders too.
/// The name is read as plain text first, so a failure to recognise it can be caught here.
fn preset_or_default<'de, D>(deserializer: D) -> std::result::Result<VisualizerPreset, D::Error>
where
	D: serde::Deserializer<'de>,
{
	use serde::de::IntoDeserializer;

	let name = String::deserialize(deserializer)?;
	let as_preset: serde::de::value::StrDeserializer<serde::de::value::Error> =
		name.as_str().into_deserializer();
	match VisualizerPreset::deserialize(as_preset) {
		Ok(preset) => Ok(preset),
		Err(_) => {
			log::warn!("unknown visualizer {name:?} in settings; using the default visualizer");
			Ok(VisualizerPreset::default())
		}
	}
}

/// A visualizer the band can draw, saved as e.g. `"dynamic-blur-scope"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualizerPreset {
	/// The waveform with old waveforms spreading out behind it like smoke (like Audacious's
	/// Blur Scope), in the color picked in Settings → Customization → Visualizer, always on
	/// black.
	///
	/// Saved as `"color-blur-scope"`: the name `"blur-scope"` belongs to [`Self::ThemeBlurScope`],
	/// which was called Blur Scope before this one existed, so older settings keep their look.
	/// `"audacious-blur-scope"` was a separate trial version of this drawing, which became the
	/// Blur Scopes' own, so it loads as this. `"colour-blur-scope"` is its name in settings saved
	/// before the spelling changed.
	#[serde(
		rename = "color-blur-scope",
		alias = "colour-blur-scope",
		alias = "audacious-blur-scope"
	)]
	BlurScope,
	/// Blur Scope in the theme's colors: its accent color for the waveform, on the band's
	/// theme background. The visualizer a new install starts with. Older settings files saved
	/// it as `"blur-scope"`.
	#[serde(alias = "blur-scope")]
	#[default]
	ThemeBlurScope,
	/// Blur Scope colored from the playing track's album art: the waveform takes the cover's
	/// most colorful shade and the background a dark shade of its average color. Tracks
	/// without art use the Theme Blur Scope colors.
	DynamicBlurScope,
	/// An ASCII-art lava lamp in the theme's accent color, filling the whole band. The blobs
	/// drift a little faster and swell while music plays, whatever its loudness, and sink into
	/// the pool when it stops.
	LavaLamp,
	/// Lava Lamp colored from the playing track's album art, like Dynamic Blur Scope: the band
	/// takes the cover's most common color and the wax glows from its accent colors, hotter
	/// where the wax is thick and a little hotter while music plays. Tracks without art
	/// use the normal Lava Lamp colors.
	DynamicLavaLamp,
	/// A classic spectrum analyser on black: one bar per frequency band, bass on the left,
	/// colored green to yellow to red up the band, each with a small cap that floats at its
	/// recent peak for a moment before falling.
	Spectrum,
	/// Spectrum in two colors from the theme: its accent color for the bars and caps, and
	/// its band color for the background.
	ThemeSpectrum,
	/// Spectrum colored from the playing track's album art, like Dynamic Lava Lamp: the
	/// background takes the lamp's background, and the bars its hot zones, glowing hottest at
	/// the bottom of the band and cooling towards the top. Tracks without art use the Theme
	/// Spectrum colors.
	DynamicSpectrum,
	/// A broad silk of fine, glowing threads sweeping through 3D space, each part of it plucked by
	/// its own part of the music, over a sky in its own colors, which change with the month and
	/// the time of day. Inspired by the PS3's menu wave, drawn from scratch.
	Lines,
	/// Lines in two colors from the theme: its band color for the gradient and its accent
	/// color for the ribbons.
	ThemeLines,
	/// Lines colored from the playing track's album art, like Dynamic Blur Scope: the band
	/// takes the cover's most common color, the lines its boldest color, and the ribbons'
	/// sheen and glow a third color from the cover where it has one. Tracks without art use
	/// the Theme Lines colors.
	DynamicLines,
	/// Like Lines, but three narrower ribbons, moved by the bass, the middle and the treble of
	/// the music, instead of one broad one. Same sky, particles and glow.
	Ribbons,
	/// Ribbons in the Theme Lines colors.
	ThemeRibbons,
	/// Ribbons in the Dynamic Lines colors, from the playing track's album art.
	DynamicRibbons,
	/// A flight through canyons and valleys built from the music, past a glowing line that
	/// follows it. The land rolls by in scenes, each with its own colors. Inspired by the PS3's
	/// Canyon visualizer, drawn from scratch.
	Canyon,
	/// Canyon in colors from the theme: its band color for the sky and the low
	/// ground, its accent color for the peaks and the light.
	ThemeCanyon,
	/// Canyon colored from the playing track's album art: the sky and low ground take the
	/// cover's most common color, the line of light its boldest color, and the peaks and the
	/// horizon a third color from the cover where it has one. Tracks without art use the
	/// Theme Canyon colors.
	DynamicCanyon,
	/// The app's first Canyon: one winding canyon of sunlit rock at dusk, whose floor is shaped by
	/// the music as it appears at the far end. Only in its own colors.
	ClassicCanyon,
	/// The Earth seen from orbit, turning slowly as the camera circles it, in natural colors.
	/// It ignores the music, like the PS3's Earth visualizer that inspired it (drawn from
	/// scratch; the continents come from Natural Earth's public-domain maps).
	Earth,
	/// Earth in colors from the theme: its band color for space, its accent color for the
	/// land, and a mix of the two for the sea.
	ThemeEarth,
	/// Earth colored from the playing track's album art, like Dynamic Lines. Tracks without
	/// art use the Theme Earth colors.
	DynamicEarth,
}

impl VisualizerPreset {
	/// Every preset, in the order they are listed in the picker.
	pub const ALL: [VisualizerPreset; 21] = [
		VisualizerPreset::BlurScope,
		VisualizerPreset::ThemeBlurScope,
		VisualizerPreset::DynamicBlurScope,
		VisualizerPreset::LavaLamp,
		VisualizerPreset::DynamicLavaLamp,
		VisualizerPreset::Spectrum,
		VisualizerPreset::ThemeSpectrum,
		VisualizerPreset::DynamicSpectrum,
		VisualizerPreset::Lines,
		VisualizerPreset::ThemeLines,
		VisualizerPreset::DynamicLines,
		VisualizerPreset::Ribbons,
		VisualizerPreset::ThemeRibbons,
		VisualizerPreset::DynamicRibbons,
		VisualizerPreset::Canyon,
		VisualizerPreset::ThemeCanyon,
		VisualizerPreset::DynamicCanyon,
		VisualizerPreset::ClassicCanyon,
		VisualizerPreset::Earth,
		VisualizerPreset::ThemeEarth,
		VisualizerPreset::DynamicEarth,
	];

	/// The name shown in the picker.
	pub fn label(self) -> &'static str {
		match self {
			VisualizerPreset::BlurScope => "Blur Scope",
			VisualizerPreset::ThemeBlurScope => "Theme Blur Scope",
			VisualizerPreset::DynamicBlurScope => "Dynamic Blur Scope",
			VisualizerPreset::LavaLamp => "Lava Lamp",
			VisualizerPreset::DynamicLavaLamp => "Dynamic Lava Lamp",
			VisualizerPreset::Spectrum => "Spectrum",
			VisualizerPreset::ThemeSpectrum => "Theme Spectrum",
			VisualizerPreset::DynamicSpectrum => "Dynamic Spectrum",
			VisualizerPreset::Lines => "Lines",
			VisualizerPreset::ThemeLines => "Theme Lines",
			VisualizerPreset::DynamicLines => "Dynamic Lines",
			VisualizerPreset::Ribbons => "Ribbons",
			VisualizerPreset::ThemeRibbons => "Theme Ribbons",
			VisualizerPreset::DynamicRibbons => "Dynamic Ribbons",
			VisualizerPreset::Canyon => "Canyon",
			VisualizerPreset::ThemeCanyon => "Theme Canyon",
			VisualizerPreset::DynamicCanyon => "Dynamic Canyon",
			VisualizerPreset::ClassicCanyon => "Classic Canyon",
			VisualizerPreset::Earth => "Earth",
			VisualizerPreset::ThemeEarth => "Theme Earth",
			VisualizerPreset::DynamicEarth => "Dynamic Earth",
		}
	}

	/// A one-sentence description shown beside the name in the picker. Kept short (see the
	/// test `visualizer_descriptions_are_short_sentences`) so it fits next to the name.
	pub fn description(self) -> &'static str {
		match self {
			VisualizerPreset::BlurScope => "A smoky waveform in your color, on black.",
			VisualizerPreset::ThemeBlurScope => "Blur Scope in the theme's colors.",
			VisualizerPreset::DynamicBlurScope => "Blur Scope in colors from the release art.",
			VisualizerPreset::LavaLamp => "ASCII-art wax drifting in the theme's color.",
			VisualizerPreset::DynamicLavaLamp => "Lava Lamp in colors from the release art.",
			VisualizerPreset::Spectrum => "Classic green-to-red bars with falling caps.",
			VisualizerPreset::ThemeSpectrum => "Spectrum in the theme's colors.",
			VisualizerPreset::DynamicSpectrum => "Spectrum in colors from the release art.",
			VisualizerPreset::Lines => "A silk of glowing threads, plucked by the music.",
			VisualizerPreset::ThemeLines => "Lines in the theme's colors.",
			VisualizerPreset::DynamicLines => "Lines in colors from the release art.",
			VisualizerPreset::Ribbons => "Three silk ribbons: bass, middle and treble.",
			VisualizerPreset::ThemeRibbons => "Ribbons in the theme's colors.",
			VisualizerPreset::DynamicRibbons => "Ribbons in colors from the release art.",
			VisualizerPreset::Canyon => "A flight down a canyon shaped by the music.",
			VisualizerPreset::ThemeCanyon => "Canyon in the theme's colors.",
			VisualizerPreset::DynamicCanyon => "Canyon in colors from the release art.",
			VisualizerPreset::ClassicCanyon => "The original canyon, sunlit at dusk.",
			VisualizerPreset::Earth => "The planet seen from orbit, turning slowly.",
			VisualizerPreset::ThemeEarth => "Earth in the theme's colors.",
			VisualizerPreset::DynamicEarth => "Earth in colors from the release art.",
		}
	}
}

/// Dimming strength choices: the opacity of the black layer over the window.
pub const DIM_WEAK: f32 = 0.15;
/// The default dimming strength.
pub const DIM_MEDIUM: f32 = 0.2;
/// The strongest dimming.
pub const DIM_STRONG: f32 = 0.25;

/// A dimming strength limited to [`DIM_WEAK`]..=[`DIM_STRONG`] and snapped to the nearest
/// 0.05 (so the slider's three stops come out exact). Not-a-number gives [`DIM_MEDIUM`].
pub fn clamp_dim_strength(value: f32) -> f32 {
	if !value.is_finite() {
		return DIM_MEDIUM;
	}
	((value * 20.0).round() / 20.0).clamp(DIM_WEAK, DIM_STRONG)
}

impl Settings {
	/// The dimming strength to use: `dim_intensity` kept within its range.
	pub fn dim_strength(&self) -> f32 {
		clamp_dim_strength(self.dim_intensity)
	}
}

/// Options for the Lines and Ribbons visualizers, set in Settings → Customization.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinesOptions {
	/// Draw the floating, flashing glitter particles.
	pub glitter: bool,
	/// Let the music pluck the ribbons, and speed them up when it is loud.
	pub music_pulse: bool,
}

impl Default for LinesOptions {
	fn default() -> Self {
		Self {
			glitter: true,
			music_pulse: true,
		}
	}
}

/// The colors offered for the Blur Scope visualizer's waveform, in Settings → Customization →
/// Visualizer, saved as e.g. `"green"`. Only the choice is stored here; the GUI decides the
/// exact shade of each preset. [`Self::Custom`] is the color picked with the eyedropper
/// button, kept in [`Settings::blur_scope_custom_rgb`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualizerColor {
	Red,
	Orange,
	Yellow,
	/// Like an old oscilloscope's screen.
	Green,
	Teal,
	Cyan,
	Blue,
	/// The default.
	#[default]
	Purple,
	Pink,
	White,
	/// The color picked with the desktop's color picker (not in [`Self::ALL`]).
	Custom,
}

impl VisualizerColor {
	/// Every preset color, in the order its swatches are shown. [`Self::Custom`] comes after
	/// them, once a color has been picked.
	pub const ALL: [VisualizerColor; 10] = [
		VisualizerColor::Red,
		VisualizerColor::Orange,
		VisualizerColor::Yellow,
		VisualizerColor::Green,
		VisualizerColor::Teal,
		VisualizerColor::Cyan,
		VisualizerColor::Blue,
		VisualizerColor::Purple,
		VisualizerColor::Pink,
		VisualizerColor::White,
	];

	/// The name shown in the swatch's tooltip.
	pub fn label(self) -> &'static str {
		match self {
			VisualizerColor::Red => "Red",
			VisualizerColor::Orange => "Orange",
			VisualizerColor::Yellow => "Yellow",
			VisualizerColor::Green => "Green",
			VisualizerColor::Teal => "Teal",
			VisualizerColor::Cyan => "Cyan",
			VisualizerColor::Blue => "Blue",
			VisualizerColor::Purple => "Purple",
			VisualizerColor::Pink => "Pink",
			VisualizerColor::White => "White",
			VisualizerColor::Custom => "Custom",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Dock {
	pub visible: bool,
	pub width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
	pub width: f32,
	pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resume {
	/// Playlist tab index.
	pub playlist: usize,
	/// Track index within it.
	pub track: usize,
	pub position_ms: u64,
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			music_roots: dirs::audio_dir()
				.or_else(|| dirs::home_dir().map(|h| h.join("Music")))
				.into_iter()
				.collect(),
			theme: None,
			volume: 1.0,
			output_device: None,
			exclusive_card: None,
			exclusive: false,
			fixed_volume_cards: Vec::new(),
			shuffle: false,
			true_shuffle: false,
			accessible_mode: false,
			repeat: Repeat::Off,
			history_limit: crate::history::DEFAULT_HISTORY_LIMIT,
			replay_gain: ReplayGain::Off,
			replay_gain_prevent_clipping: true,
			replay_gain_preamp_db: 0.0,
			replay_gain_untagged_db: 0.0,
			skip_silence: false,
			crossfade: false,
			crossfade_seconds: 5,
			equalizer: false,
			equalizer_preamp_db: 0.0,
			equalizer_preamp_auto: None,
			equalizer_gains_db: Vec::new(),
			extra_stereo: false,
			extra_stereo_intensity: DEFAULT_EXTRA_STEREO_INTENSITY,
			mono: false,
			background_music: false,
			limiter: false,
			bit_perfect_restore: None,
			left_dock: Dock {
				visible: true,
				width: 260.0,
			},
			left_panel: LeftPanel::default(),
			right_dock: Dock {
				visible: true,
				width: 300.0,
			},
			visualizer: true,
			visualizer_height: None,
			visualizer_preset: VisualizerPreset::ThemeBlurScope,
			visualizer_60fps: true,
			visualizer_slow_unfocused: true,
			blur_scope_color: VisualizerColor::default(),
			blur_scope_custom_rgb: None,
			cover_colors: BTreeMap::new(),
			lines: LinesOptions::default(),
			ribbons: LinesOptions::default(),
			keep_full_screen_info: false,
			full_screen_info_corner: ScreenCorner::default(),
			now_playing_strip_height: None,
			portrait_library_height: None,
			seek_bar_at_top: false,
			show_position_column: true,
			show_playlist_tabs: true,
			dim_when_paused: false,
			dim_intensity: DIM_MEDIUM,
			track_notifications: true,
			cover_cache_mb: crate::cover_cache::DEFAULT_LIMIT_MB,
			ui_scale: 1.0,
			window: None,
			resume: None,
		}
	}
}

/// How a cover's fingerprint is written in [`Settings::cover_colors`]: 16 hex digits. (JSON
/// only allows text as the name of an entry, so the number is written out.)
fn cover_key(cover: u64) -> String {
	format!("{cover:016x}")
}

/// The magnifications the Appearance settings offer for the whole interface.
pub const UI_SCALES: [f32; 7] = [1.0, 1.125, 1.25, 1.5, 2.0, 3.0, 4.0];

impl Settings {
	/// The interface magnification to use: [`Self::ui_scale`] if it is one of [`UI_SCALES`],
	/// otherwise normal size (1.0), so a mistyped settings file can't make the UI unusable.
	pub fn ui_scale(&self) -> f32 {
		if UI_SCALES.contains(&self.ui_scale) {
			self.ui_scale
		} else {
			1.0
		}
	}

	/// The colors the Blur Scope swatch row offers: the presets, then the picked color once
	/// there is one.
	pub fn blur_scope_choices(&self) -> Vec<VisualizerColor> {
		let mut choices = VisualizerColor::ALL.to_vec();
		if self.blur_scope_custom_rgb.is_some() {
			choices.push(VisualizerColor::Custom);
		}
		choices
	}

	/// Choose the next bigger magnification (`bigger`) or the next smaller one, stopping at
	/// the ends of [`UI_SCALES`] rather than jumping from the biggest to normal size. Used by
	/// the Left and Right keys on the Magnification buttons.
	pub fn step_ui_scale(&mut self, bigger: bool) {
		let index = UI_SCALES
			.iter()
			.position(|&scale| scale == self.ui_scale())
			.unwrap_or(0);
		let next = if bigger {
			(index + 1).min(UI_SCALES.len() - 1)
		} else {
			index.saturating_sub(1)
		};
		self.ui_scale = UI_SCALES[next];
	}

	/// Choose the Blur Scope color after the current one (`forward`) or before it, wrapping
	/// around at the ends. Used by the Left and Right keys on the swatch row.
	pub fn step_blur_scope_color(&mut self, forward: bool) {
		let choices = self.blur_scope_choices();
		let count = choices.len();
		// A "Custom" choice without a picked color (a hand-edited file) starts from the first.
		let index = choices
			.iter()
			.position(|&color| color == self.blur_scope_color)
			.unwrap_or(0);
		let next = if forward {
			(index + 1) % count
		} else {
			(index + count - 1) % count
		};
		self.blur_scope_color = choices[next];
	}

	/// Use `rgb` (`0xRRGGBB`, from the color picker) as the Blur Scope color.
	pub fn set_blur_scope_custom_color(&mut self, rgb: u32) {
		self.blur_scope_custom_rgb = Some(rgb & 0xff_ffff);
		self.blur_scope_color = VisualizerColor::Custom;
	}

	/// The color picked from the cover whose fingerprint is `cover`, as `0xRRGGBB`, or `None`
	/// if the cover's own colors are used.
	pub fn cover_color(&self, cover: u64) -> Option<u32> {
		self.cover_colors.get(&cover_key(cover)).copied()
	}

	/// Use `rgb` (`0xRRGGBB`) as the color picked from the cover whose fingerprint is `cover`,
	/// or with `None` go back to the cover's own colors.
	pub fn set_cover_color(&mut self, cover: u64, rgb: Option<u32>) {
		let key = cover_key(cover);
		match rgb {
			Some(rgb) => {
				self.cover_colors.insert(key, rgb & 0xff_ffff);
			}
			None => {
				self.cover_colors.remove(&key);
			}
		}
	}

	/// Load settings. A missing file gives defaults. A corrupt file is moved aside (to
	/// `settings.json.bad`) and defaults are used, so a typo doesn't lose the next save.
	pub fn load(path: &Path) -> Self {
		match Self::try_load(path) {
			Ok(s) => s,
			Err(e) => {
				log::warn!("{e}; using default settings");
				let _ = std::fs::rename(path, path.with_extension("json.bad"));
				Self::default()
			}
		}
	}

	fn try_load(path: &Path) -> Result<Self> {
		match read_if_exists(path)? {
			Some(text) => parse_json(path, &text),
			None => Ok(Self::default()),
		}
	}

	/// Add a music folder to the end of the library's folder list. Existing folders are always
	/// kept; only an exact duplicate is skipped. Returns `true` if the folder was added.
	///
	/// Folders may overlap (e.g. `~/Music` and `~/Music/Live`): the scanner drops duplicate
	/// files, so no song appears twice.
	pub fn add_music_folder(&mut self, folder: PathBuf) -> bool {
		if self.music_roots.contains(&folder) {
			return false;
		}
		self.music_roots.push(folder);
		true
	}

	/// Remove the music folder at `index` (its position in the list). Returns `true` if one was
	/// removed.
	pub fn remove_music_folder(&mut self, index: usize) -> bool {
		if index < self.music_roots.len() {
			self.music_roots.remove(index);
			true
		} else {
			false
		}
	}

	/// True if the volume is fixed at 100% for the sound card called `card` (see
	/// [`Settings::fixed_volume_cards`]).
	pub fn is_volume_fixed(&self, card: &str) -> bool {
		self.fixed_volume_cards.iter().any(|c| c == card)
	}

	/// Fix the volume at 100% for the sound card called `card` (`on`), or stop doing so.
	pub fn set_volume_fixed(&mut self, card: &str, on: bool) {
		self.fixed_volume_cards.retain(|c| c != card);
		if on {
			self.fixed_volume_cards.push(card.to_string());
		}
	}

	/// Whether the equalizer preamp makes room for boosted bands by itself. Until the user
	/// chooses, it does, unless they had already set a preamp by hand before Audious could do
	/// this.
	pub fn equalizer_auto_preamp(&self) -> bool {
		self.equalizer_preamp_auto
			.unwrap_or(self.equalizer_preamp_db == 0.0)
	}

	/// True while bit-perfect mode is on (see [`Settings::enter_bit_perfect`]).
	pub fn bit_perfect_mode(&self) -> bool {
		self.bit_perfect_restore.is_some()
	}

	/// True if ReplayGain or any effect that changes the samples is switched on, so playback
	/// can't be bit-perfect. Skip silence isn't counted: it only trims the quiet ends and
	/// leaves the samples that play untouched.
	pub fn has_sample_changing_effects(&self) -> bool {
		self.replay_gain != ReplayGain::Off
			|| self.equalizer
			|| self.extra_stereo
			|| self.mono
			|| self.background_music
			|| self.limiter
			|| self.crossfade
	}

	/// Turn on bit-perfect mode: remember which effects are on, then switch them all off.
	/// Does nothing if the mode is already on, so the remembered effects aren't lost.
	pub fn enter_bit_perfect(&mut self) {
		if self.bit_perfect_mode() {
			return;
		}
		self.bit_perfect_restore = Some(BitPerfectRestore {
			replay_gain: self.replay_gain,
			equalizer: self.equalizer,
			extra_stereo: self.extra_stereo,
			mono: self.mono,
			background_music: self.background_music,
			limiter: self.limiter,
			crossfade: self.crossfade,
		});
		self.replay_gain = ReplayGain::Off;
		self.equalizer = false;
		self.extra_stereo = false;
		self.mono = false;
		self.background_music = false;
		self.limiter = false;
		self.crossfade = false;
	}

	/// Turn off bit-perfect mode and switch back on the effects it turned off. Does nothing if
	/// the mode is off.
	pub fn leave_bit_perfect(&mut self) {
		// `take` moves the remembered value out and leaves `None` behind, which also marks
		// the mode as off.
		let Some(restore) = self.bit_perfect_restore.take() else {
			return;
		};
		self.replay_gain = restore.replay_gain;
		self.equalizer = restore.equalizer;
		self.extra_stereo = restore.extra_stereo;
		self.mono = restore.mono;
		self.background_music = restore.background_music;
		self.limiter = restore.limiter;
		self.crossfade = restore.crossfade;
	}

	pub fn save(&self, path: &Path) -> Result<()> {
		let json = serde_json::to_vec_pretty(self).map_err(|source| Error::Json {
			path: path.to_owned(),
			source,
		})?;
		write_atomic(path, &json)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn lines_options_are_on_by_default_and_in_older_files() {
		let on = LinesOptions {
			glitter: true,
			music_pulse: true,
		};
		assert_eq!(Settings::default().lines, on);
		assert_eq!(Settings::default().ribbons, on);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert_eq!(older.lines, on);
		assert_eq!(older.ribbons, on);
		let partial: Settings = serde_json::from_str(r#"{"ribbons": {"glitter": false}}"#).unwrap();
		assert!(!partial.ribbons.glitter);
		assert!(partial.ribbons.music_pulse);
	}

	#[test]
	fn full_screen_info_fades_by_default_and_in_older_files() {
		assert!(!Settings::default().keep_full_screen_info);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert!(!older.keep_full_screen_info);
		let kept: Settings = serde_json::from_str(r#"{"keep_full_screen_info": true}"#).unwrap();
		assert!(kept.keep_full_screen_info);
	}

	#[test]
	fn full_screen_info_sits_bottom_left_by_default_and_in_older_files() {
		assert_eq!(
			Settings::default().full_screen_info_corner,
			ScreenCorner::BottomLeft
		);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert_eq!(older.full_screen_info_corner, ScreenCorner::BottomLeft);
		let moved: Settings =
			serde_json::from_str(r#"{"full_screen_info_corner": "top-right"}"#).unwrap();
		assert_eq!(moved.full_screen_info_corner, ScreenCorner::TopRight);
	}

	#[test]
	fn position_column_shows_by_default_and_in_older_files() {
		assert!(Settings::default().show_position_column);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert!(older.show_position_column);
		let hidden: Settings = serde_json::from_str(r#"{"show_position_column": false}"#).unwrap();
		assert!(!hidden.show_position_column);
	}

	#[test]
	fn playlist_tabs_show_by_default_and_in_older_files() {
		assert!(Settings::default().show_playlist_tabs);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert!(older.show_playlist_tabs);
		let hidden: Settings = serde_json::from_str(r#"{"show_playlist_tabs": false}"#).unwrap();
		assert!(!hidden.show_playlist_tabs);
	}

	#[test]
	fn dimming_when_paused_is_off_by_default_and_kept_when_saved_on() {
		assert!(!Settings::default().dim_when_paused);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert!(!older.dim_when_paused);
		let on: Settings = serde_json::from_str(r#"{"dim_when_paused": true}"#).unwrap();
		assert!(on.dim_when_paused);
	}

	#[test]
	fn dim_intensity_is_medium_by_default_and_stays_in_range() {
		assert_eq!(Settings::default().dim_intensity, DIM_MEDIUM);
		let older: Settings = serde_json::from_str(r#"{"dim_when_paused": false}"#).unwrap();
		assert_eq!(older.dim_strength(), DIM_MEDIUM);
		let weak: Settings = serde_json::from_str(r#"{"dim_intensity": 0.15}"#).unwrap();
		assert_eq!(weak.dim_strength(), DIM_WEAK);
		let strong: Settings = serde_json::from_str(r#"{"dim_intensity": 0.25}"#).unwrap();
		assert_eq!(strong.dim_strength(), DIM_STRONG);
		// A hand-edited file can't make the window black or the dimming vanish.
		assert_eq!(clamp_dim_strength(5.0), DIM_STRONG);
		assert_eq!(clamp_dim_strength(-1.0), DIM_WEAK);
		assert_eq!(clamp_dim_strength(f32::NAN), DIM_MEDIUM);
	}

	#[test]
	fn true_shuffle_is_off_by_default_and_in_older_files() {
		assert!(!Settings::default().true_shuffle);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert!(!older.true_shuffle);
		let on: Settings = serde_json::from_str(r#"{"true_shuffle": true}"#).unwrap();
		assert!(on.true_shuffle);
	}

	#[test]
	fn accessible_mode_is_off_by_default_and_in_older_files() {
		assert!(!Settings::default().accessible_mode);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert!(!older.accessible_mode);
		let on: Settings = serde_json::from_str(r#"{"accessible_mode": true}"#).unwrap();
		assert!(on.accessible_mode);
	}

	#[test]
	fn track_notifications_are_on_by_default_and_in_older_files() {
		assert!(Settings::default().track_notifications);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert!(older.track_notifications);
		let off: Settings = serde_json::from_str(r#"{"track_notifications": false}"#).unwrap();
		assert!(!off.track_notifications);
	}

	#[test]
	fn defaults_round_trip_and_partial_files() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		assert_eq!(Settings::load(&path), Settings::default());

		let s = Settings {
			theme: Some("Dracula".into()),
			exclusive_card: Some("USB".into()),
			repeat: Repeat::All,
			replay_gain: ReplayGain::Album,
			replay_gain_prevent_clipping: false,
			replay_gain_preamp_db: 4.5,
			replay_gain_untagged_db: -8.0,
			skip_silence: true,
			crossfade: true,
			crossfade_seconds: 8,
			equalizer: true,
			equalizer_preamp_db: -3.0,
			equalizer_preamp_auto: Some(true),
			equalizer_gains_db: vec![6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.5],
			extra_stereo: true,
			extra_stereo_intensity: 3.5,
			mono: true,
			background_music: true,
			limiter: true,
			visualizer_preset: VisualizerPreset::LavaLamp,
			visualizer_slow_unfocused: false,
			left_panel: LeftPanel::Playlists,
			resume: Some(Resume {
				playlist: 1,
				track: 3,
				position_ms: 47_000,
			}),
			..Default::default()
		};
		s.save(&path).unwrap();
		assert_eq!(Settings::load(&path), s);

		// Older/newer files: missing fields get defaults, unknown ones are ignored.
		std::fs::write(&path, r#"{ "volume": 0.5, "from_the_future": true }"#).unwrap();
		let s = Settings::load(&path);
		assert_eq!(s.volume, 0.5);
		assert_eq!(s.left_dock, Settings::default().left_dock);
		assert_eq!(
			s.left_panel,
			LeftPanel::Library,
			"the left dock shows the library"
		);
		assert!(s.visualizer, "visualizer is open unless closed");
		assert_eq!(s.visualizer_height, None, "never resized: default height");
		assert!(s.visualizer_60fps, "limited to 60 FPS unless turned off");
		assert!(
			s.visualizer_slow_unfocused,
			"slows down in the background unless turned off"
		);
		assert_eq!(
			s.visualizer_preset,
			VisualizerPreset::ThemeBlurScope,
			"theme blur scope unless another preset was chosen"
		);
		assert!(!s.seek_bar_at_top, "the seek bar starts at the bottom");
		assert_eq!(s.cover_cache_mb, 500, "500 MB cover cache by default");
		assert_eq!(s.ui_scale(), 1.0, "the interface starts at normal size");
		assert_eq!(
			s.replay_gain,
			ReplayGain::Off,
			"ReplayGain is off until turned on"
		);
		assert!(
			s.replay_gain_prevent_clipping,
			"clipping prevention is on by default"
		);
		assert_eq!(s.replay_gain_preamp_db, 0.0, "no pre-amp by default");
		assert_eq!(
			s.replay_gain_untagged_db, 0.0,
			"no untagged gain by default"
		);
		assert!(!s.skip_silence, "skip silence is off until turned on");
		assert!(!s.crossfade, "crossfade is off until turned on");
		assert_eq!(s.crossfade_seconds, 5, "5 s crossfade by default");
		assert!(!s.equalizer, "equalizer is off until turned on");
		assert_eq!(s.equalizer_preamp_db, 0.0, "no equalizer preamp by default");
		assert!(s.equalizer_gains_db.is_empty(), "flat equalizer by default");
		assert!(
			!s.background_music,
			"background music is off until turned on"
		);
		assert!(!s.limiter, "the limiter is off until turned on");
		assert!(!s.extra_stereo, "extra stereo is off until turned on");
		assert!(!s.mono, "mono is off until turned on");
		assert_eq!(
			s.extra_stereo_intensity, 2.5,
			"Audacious's default intensity"
		);
		assert_eq!(
			s.now_playing_strip_height, None,
			"never resized: default height"
		);
		assert_eq!(
			s.portrait_library_height, None,
			"never resized: default height"
		);
	}

	#[test]
	fn dynamic_blur_scope_is_saved_by_its_kebab_case_name() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		let s = Settings {
			visualizer_preset: VisualizerPreset::DynamicBlurScope,
			..Default::default()
		};
		s.save(&path).unwrap();
		let saved = std::fs::read_to_string(&path).unwrap();
		assert!(
			saved.contains(r#""dynamic-blur-scope""#),
			"saved as {saved}"
		);
		assert_eq!(Settings::load(&path), s);
	}

	#[test]
	fn a_saved_blur_scope_from_before_the_rename_loads_as_theme_blur_scope() {
		// "blur-scope" was the theme-colored one; it must not turn into the new Blur Scope.
		let old: Settings =
			serde_json::from_str(r#"{ "visualizer_preset": "blur-scope" }"#).unwrap();
		assert_eq!(old.visualizer_preset, VisualizerPreset::ThemeBlurScope);
	}

	#[test]
	fn both_blur_scopes_and_the_color_are_saved_and_loaded() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		for preset in [
			VisualizerPreset::BlurScope,
			VisualizerPreset::ThemeBlurScope,
		] {
			let s = Settings {
				visualizer_preset: preset,
				blur_scope_color: VisualizerColor::Purple,
				..Default::default()
			};
			s.save(&path).unwrap();
			let saved = std::fs::read_to_string(&path).unwrap();
			assert!(saved.contains(r#""purple""#), "saved as {saved}");
			assert_eq!(Settings::load(&path), s);
		}
	}

	#[test]
	fn blur_scope_color_is_purple_by_default_and_in_older_files() {
		assert_eq!(
			Settings::default().blur_scope_color,
			VisualizerColor::Purple
		);
		let older: Settings = serde_json::from_str(r#"{"shuffle": true}"#).unwrap();
		assert_eq!(older.blur_scope_color, VisualizerColor::Purple);
		// A color someone already chose is kept.
		let chosen: Settings = serde_json::from_str(r#"{"blur_scope_color": "green"}"#).unwrap();
		assert_eq!(chosen.blur_scope_color, VisualizerColor::Green);
	}

	#[test]
	fn settings_saved_with_the_old_colour_spelling_still_load() {
		let old: Settings = serde_json::from_str(
			r#"{
				"visualizer_preset": "colour-blur-scope",
				"blur_scope_colour": "green",
				"cover_colours": {"0000000000000007": 1193046}
			}"#,
		)
		.unwrap();
		assert_eq!(old.visualizer_preset, VisualizerPreset::BlurScope);
		assert_eq!(old.blur_scope_color, VisualizerColor::Green);
		assert_eq!(old.cover_color(7), Some(0x12_34_56));
	}

	#[test]
	fn cover_colors_are_kept_per_cover_and_saved() {
		let mut s = Settings::default();
		assert_eq!(s.cover_color(7), None);
		s.set_cover_color(7, Some(0xff_12_34_56));
		s.set_cover_color(0xdead_beef, Some(0x00_ff_00));
		assert_eq!(s.cover_color(7), Some(0x12_34_56), "only the color is kept");
		assert_eq!(s.cover_color(0xdead_beef), Some(0x00_ff_00));

		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		s.save(&path).unwrap();
		let text = std::fs::read_to_string(&path).unwrap();
		assert!(
			text.contains("\"0000000000000007\""),
			"keys are hex: {text}"
		);
		assert_eq!(Settings::load(&path), s);

		s.set_cover_color(7, None);
		assert_eq!(s.cover_color(7), None, "back to the cover's own colors");
		assert_eq!(
			s.cover_color(0xdead_beef),
			Some(0x00_ff_00),
			"others are untouched"
		);
	}

	#[test]
	fn blur_scope_color_steps_wrap_around() {
		let mut s = Settings {
			blur_scope_color: VisualizerColor::Red,
			..Default::default()
		};
		s.step_blur_scope_color(true);
		assert_eq!(s.blur_scope_color, VisualizerColor::Orange);
		s.step_blur_scope_color(false);
		s.step_blur_scope_color(false);
		assert_eq!(
			s.blur_scope_color,
			VisualizerColor::White,
			"no picked color yet, so White is last"
		);
		s.step_blur_scope_color(true);
		assert_eq!(s.blur_scope_color, VisualizerColor::Red);
	}

	#[test]
	fn a_picked_color_is_chosen_and_kept_as_the_last_choice() {
		let mut s = Settings::default();
		s.set_blur_scope_custom_color(0x12_34_56);
		assert_eq!(s.blur_scope_color, VisualizerColor::Custom);
		assert_eq!(s.blur_scope_custom_rgb, Some(0x12_34_56));

		// Choosing a preset keeps the picked color around as the last swatch.
		s.blur_scope_color = VisualizerColor::White;
		s.step_blur_scope_color(true);
		assert_eq!(s.blur_scope_color, VisualizerColor::Custom);
		s.step_blur_scope_color(true);
		assert_eq!(s.blur_scope_color, VisualizerColor::Red);

		// Saved and loaded back.
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		s.set_blur_scope_custom_color(0xab_cd_ef);
		s.save(&path).unwrap();
		assert_eq!(Settings::load(&path), s);
	}

	#[test]
	fn custom_without_a_picked_color_steps_from_the_first_preset() {
		let mut s = Settings {
			blur_scope_color: VisualizerColor::Custom,
			..Default::default()
		};
		s.step_blur_scope_color(true);
		assert_eq!(s.blur_scope_color, VisualizerColor::Orange);
	}

	#[test]
	fn removed_album_art_and_oscilloscope_load_as_the_default() {
		// Both visualizers were removed. Their saved names must not make the whole file fail
		// to load (and reset every setting); they fall back to the default visualizer.
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		std::fs::write(
			&path,
			r#"{ "volume": 0.5, "visualizer_preset": "oscilloscope" }"#,
		)
		.unwrap();
		let s = Settings::load(&path);
		assert_eq!(s.visualizer_preset, VisualizerPreset::default());
		assert_eq!(s.volume, 0.5, "the rest of the file still loads");

		std::fs::write(
			&path,
			r#"{ "volume": 0.25, "visualizer_preset": "album-art" }"#,
		)
		.unwrap();
		let s = Settings::load(&path);
		assert_eq!(s.visualizer_preset, VisualizerPreset::default());
		assert_eq!(s.volume, 0.25, "the rest of the file still loads");
	}

	#[test]
	fn fixed_volume_is_remembered_per_card() {
		let mut s = Settings::default();
		assert!(
			!s.is_volume_fixed("Schiit Bifrost 2 Unison USB"),
			"off by default"
		);

		s.set_volume_fixed("Schiit Bifrost 2 Unison USB", true);
		s.set_volume_fixed("Schiit Bifrost 2 Unison USB", true);
		assert_eq!(s.fixed_volume_cards.len(), 1, "no duplicates");
		assert!(s.is_volume_fixed("Schiit Bifrost 2 Unison USB"));
		assert!(
			!s.is_volume_fixed("ORA4 by Kanto"),
			"other cards are unaffected"
		);

		// Saved and loaded back.
		let dir = tempfile::tempdir().expect("temp dir");
		let path = dir.path().join("settings.json");
		s.save(&path).expect("save");
		assert!(Settings::load(&path).is_volume_fixed("Schiit Bifrost 2 Unison USB"));

		s.set_volume_fixed("Schiit Bifrost 2 Unison USB", false);
		assert!(!s.is_volume_fixed("Schiit Bifrost 2 Unison USB"));
	}

	#[test]
	fn adding_music_folders_keeps_existing_ones() {
		let mut s = Settings {
			music_roots: vec!["/home/me/Music".into()],
			..Default::default()
		};
		// Each new folder is added after the ones already there; nothing is replaced.
		assert!(s.add_music_folder("/mnt/nas/music".into()));
		assert!(s.add_music_folder("/home/me".into())); // holds ~/Music: still added
		assert!(s.add_music_folder("/home/me/Music/Live".into())); // inside ~/Music: added
		assert_eq!(
			s.music_roots,
			vec![
				PathBuf::from("/home/me/Music"),
				PathBuf::from("/mnt/nas/music"),
				PathBuf::from("/home/me"),
				PathBuf::from("/home/me/Music/Live"),
			]
		);
		// Only an exact duplicate is skipped (a trailing slash is the same folder).
		assert!(!s.add_music_folder("/mnt/nas/music".into()));
		assert!(!s.add_music_folder("/mnt/nas/music/".into()));
		assert_eq!(s.music_roots.len(), 4);
	}

	#[test]
	fn the_trial_audacious_blur_scope_loads_as_blur_scope() {
		let loaded: VisualizerPreset = serde_json::from_str(r#""audacious-blur-scope""#).unwrap();
		assert_eq!(loaded, VisualizerPreset::BlurScope);
	}

	#[test]
	fn visualizer_descriptions_are_short_sentences() {
		for preset in VisualizerPreset::ALL {
			let text = preset.description();
			assert!(text.ends_with('.'), "{text:?} should be a sentence");
			// Longer text pushes the name aside in the 600-px-wide picker.
			assert!(text.chars().count() <= 50, "{text:?} is too long");
		}
	}

	#[test]
	fn removing_music_folders() {
		let mut s = Settings {
			music_roots: vec!["/a".into(), "/b".into()],
			..Default::default()
		};
		assert!(!s.remove_music_folder(5));
		assert!(s.remove_music_folder(0));
		assert_eq!(s.music_roots, vec![PathBuf::from("/b")]);
	}

	#[test]
	fn removed_visualizer_keeps_the_rest_of_the_settings() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		std::fs::write(
			&path,
			r#"{"music_roots": ["/music"], "visualizer_preset": "theme-pool"}"#,
		)
		.unwrap();
		let loaded = Settings::load(&path);
		assert_eq!(loaded.music_roots, vec![PathBuf::from("/music")]);
		assert_eq!(loaded.visualizer_preset, VisualizerPreset::default());
		assert!(path.exists());
		assert!(!path.with_extension("json.bad").exists());
	}

	#[test]
	fn known_and_old_visualizer_names_still_load() {
		let lava: Settings = serde_json::from_str(r#"{"visualizer_preset": "lava-lamp"}"#).unwrap();
		assert_eq!(lava.visualizer_preset, VisualizerPreset::LavaLamp);
		let old: Settings = serde_json::from_str(r#"{"visualizer_preset": "blur-scope"}"#).unwrap();
		assert_eq!(old.visualizer_preset, VisualizerPreset::ThemeBlurScope);
	}

	#[test]
	fn corrupt_file_is_moved_aside() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		std::fs::write(&path, "{ not json").unwrap();
		assert_eq!(Settings::load(&path), Settings::default());
		assert!(path.with_extension("json.bad").exists());
		assert!(!path.exists());
	}

	#[test]
	fn lines_presets_are_saved_under_their_names() {
		let cases = [
			(VisualizerPreset::Lines, r#""lines""#),
			(VisualizerPreset::ThemeLines, r#""theme-lines""#),
			(VisualizerPreset::DynamicLines, r#""dynamic-lines""#),
			(VisualizerPreset::Ribbons, r#""ribbons""#),
			(VisualizerPreset::ThemeRibbons, r#""theme-ribbons""#),
			(VisualizerPreset::DynamicRibbons, r#""dynamic-ribbons""#),
		];
		for (preset, name) in cases {
			let saved = serde_json::to_string(&preset).unwrap();
			assert_eq!(saved, name);
			let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
			assert_eq!(loaded, preset);
			assert!(VisualizerPreset::ALL.contains(&preset));
		}
	}

	#[test]
	fn canyon_presets_are_saved_under_their_names() {
		let cases = [
			(VisualizerPreset::Canyon, r#""canyon""#),
			(VisualizerPreset::ThemeCanyon, r#""theme-canyon""#),
			(VisualizerPreset::DynamicCanyon, r#""dynamic-canyon""#),
			(VisualizerPreset::ClassicCanyon, r#""classic-canyon""#),
		];
		for (preset, name) in cases {
			let saved = serde_json::to_string(&preset).unwrap();
			assert_eq!(saved, name);
			let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
			assert_eq!(loaded, preset);
			assert!(VisualizerPreset::ALL.contains(&preset));
		}
	}

	#[test]
	fn earth_presets_are_saved_under_their_names() {
		let cases = [
			(VisualizerPreset::Earth, r#""earth""#),
			(VisualizerPreset::ThemeEarth, r#""theme-earth""#),
			(VisualizerPreset::DynamicEarth, r#""dynamic-earth""#),
		];
		for (preset, name) in cases {
			let saved = serde_json::to_string(&preset).unwrap();
			assert_eq!(saved, name);
			let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
			assert_eq!(loaded, preset);
			assert!(VisualizerPreset::ALL.contains(&preset));
		}
	}

	#[test]
	fn lava_lamp_preset_is_saved_as_lava_lamp() {
		let saved = serde_json::to_string(&VisualizerPreset::LavaLamp).unwrap();
		assert_eq!(saved, r#""lava-lamp""#);
		let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
		assert_eq!(loaded, VisualizerPreset::LavaLamp);
		assert!(VisualizerPreset::ALL.contains(&VisualizerPreset::LavaLamp));
	}

	#[test]
	fn dynamic_lava_lamp_preset_is_saved_as_dynamic_lava_lamp() {
		let saved = serde_json::to_string(&VisualizerPreset::DynamicLavaLamp).unwrap();
		assert_eq!(saved, r#""dynamic-lava-lamp""#);
		let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
		assert_eq!(loaded, VisualizerPreset::DynamicLavaLamp);
		assert!(VisualizerPreset::ALL.contains(&VisualizerPreset::DynamicLavaLamp));
	}

	#[test]
	fn spectrum_preset_is_saved_as_spectrum() {
		let saved = serde_json::to_string(&VisualizerPreset::Spectrum).unwrap();
		assert_eq!(saved, r#""spectrum""#);
		let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
		assert_eq!(loaded, VisualizerPreset::Spectrum);
		assert!(VisualizerPreset::ALL.contains(&VisualizerPreset::Spectrum));
	}

	#[test]
	fn theme_spectrum_preset_is_saved_as_theme_spectrum() {
		let saved = serde_json::to_string(&VisualizerPreset::ThemeSpectrum).unwrap();
		assert_eq!(saved, r#""theme-spectrum""#);
		let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
		assert_eq!(loaded, VisualizerPreset::ThemeSpectrum);
		assert!(VisualizerPreset::ALL.contains(&VisualizerPreset::ThemeSpectrum));
	}

	#[test]
	fn dynamic_spectrum_preset_is_saved_as_dynamic_spectrum() {
		let saved = serde_json::to_string(&VisualizerPreset::DynamicSpectrum).unwrap();
		assert_eq!(saved, r#""dynamic-spectrum""#);
		let loaded: VisualizerPreset = serde_json::from_str(&saved).unwrap();
		assert_eq!(loaded, VisualizerPreset::DynamicSpectrum);
		assert!(VisualizerPreset::ALL.contains(&VisualizerPreset::DynamicSpectrum));
	}

	#[test]
	fn soft_clipping_from_older_versions_becomes_the_limiter() {
		let load = |text| serde_json::from_str::<Settings>(text).expect("settings");
		assert!(load(r#"{"soft_clipping": true}"#).limiter);
		assert!(!load(r#"{"soft_clipping": false}"#).limiter);
		// Also when bit-perfect mode had switched it off for the time being.
		let mut settings = load(r#"{"bit_perfect_restore": {"soft_clipping": true}}"#);
		assert!(!settings.limiter);
		settings.leave_bit_perfect();
		assert!(settings.limiter);
	}

	#[test]
	fn the_equalizer_preamp_is_automatic_unless_it_was_set_by_hand() {
		let load = |text| serde_json::from_str::<Settings>(text).expect("settings");
		assert!(Settings::default().equalizer_auto_preamp());
		// Files from before the choice existed.
		assert!(load(r#"{"equalizer_preamp_db": 0.0}"#).equalizer_auto_preamp());
		assert!(!load(r#"{"equalizer_preamp_db": -4.0}"#).equalizer_auto_preamp());
		// Once chosen, the choice counts.
		let chosen = r#"{"equalizer_preamp_db": -4.0, "equalizer_preamp_auto": true}"#;
		assert!(load(chosen).equalizer_auto_preamp());
		assert!(!load(r#"{"equalizer_preamp_auto": false}"#).equalizer_auto_preamp());
	}

	/// Settings with ReplayGain and a few effects on, and some effect details changed.
	fn settings_with_effects() -> Settings {
		Settings {
			replay_gain: ReplayGain::Album,
			equalizer: true,
			equalizer_gains_db: vec![3.0, 1.0],
			mono: true,
			crossfade: true,
			crossfade_seconds: 9,
			skip_silence: true,
			..Default::default()
		}
	}

	#[test]
	fn bit_perfect_mode_turns_every_effect_off() {
		let mut s = settings_with_effects();
		assert!(s.has_sample_changing_effects());
		s.enter_bit_perfect();
		assert!(s.bit_perfect_mode());
		assert!(!s.has_sample_changing_effects());
		assert_eq!(s.replay_gain, ReplayGain::Off);
		// The effects' details and skip silence are left alone.
		assert_eq!(s.equalizer_gains_db, vec![3.0, 1.0]);
		assert_eq!(s.crossfade_seconds, 9);
		assert!(s.skip_silence);
	}

	#[test]
	fn leaving_bit_perfect_mode_restores_the_effects() {
		let before = settings_with_effects();
		let mut s = before.clone();
		s.enter_bit_perfect();
		s.leave_bit_perfect();
		assert!(!s.bit_perfect_mode());
		assert_eq!(s, before);
	}

	#[test]
	fn entering_bit_perfect_twice_keeps_the_remembered_effects() {
		let before = settings_with_effects();
		let mut s = before.clone();
		s.enter_bit_perfect();
		s.enter_bit_perfect();
		s.leave_bit_perfect();
		assert_eq!(s, before);
	}

	#[test]
	fn bit_perfect_mode_survives_a_save_and_load() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("settings.json");
		let mut s = settings_with_effects();
		s.enter_bit_perfect();
		s.save(&path).unwrap();
		let mut loaded = Settings::load(&path);
		assert!(loaded.bit_perfect_mode());
		loaded.leave_bit_perfect();
		assert_eq!(loaded, settings_with_effects());
	}

	#[test]
	fn ui_scale_outside_the_offered_choices_is_normal_size() {
		let mut s = Settings::default();
		for scale in UI_SCALES {
			s.ui_scale = scale;
			assert_eq!(s.ui_scale(), scale, "every offered choice is kept");
		}
		for bad in [0.0, -2.0, 1.2, 50.0, f32::NAN] {
			s.ui_scale = bad;
			assert_eq!(s.ui_scale(), 1.0, "{bad} falls back to normal size");
		}
	}

	#[test]
	fn ui_scale_steps_stop_at_the_ends() {
		let mut s = Settings::default();
		s.step_ui_scale(false);
		assert_eq!(s.ui_scale(), 1.0, "nothing smaller than normal size");
		s.step_ui_scale(true);
		assert_eq!(s.ui_scale(), 1.125);
		s.step_ui_scale(true);
		assert_eq!(s.ui_scale(), 1.25);
		s.ui_scale = 4.0;
		s.step_ui_scale(true);
		assert_eq!(
			s.ui_scale(),
			4.0,
			"no wrapping from the biggest back to normal"
		);
		s.step_ui_scale(false);
		assert_eq!(s.ui_scale(), 3.0);
		s.ui_scale = 7.0;
		s.step_ui_scale(true);
		assert_eq!(
			s.ui_scale(),
			1.125,
			"a bad saved value steps from normal size"
		);
	}
}
