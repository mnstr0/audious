//! The About popup (About → About Audious…): what the app is, that it's vibecoded, the two
//! projects it's built on (Audacious and Zed), the projects that inspired features (the
//! Audacious lyrics plugin, its playlist plugins and Search Tool, its file format plugins, its Blur Scope, Silence
//! Removal and Extra Stereo plugins, its Desktop Notifications plugin, meltform, CAVA, Sonora and the
//! PlayStation 3's music visualizers and menu wave), the map
//! data of the Earth
//! visualizers (Natural Earth, NOAA's ETOPO 2022, NASA's Blue Marble, Black Marble and CGI Moon Kit, ESA's Hipparcos stars, and JPL's planet positions), the built-in color themes with their licences,
//! plus the licence notices for code taken from other projects. "Show licence texts" opens the
//! full licence text of every theme and of everything in [`NOTICES`].
//!
//! The same content is also shown as the About page of the Settings window (see
//! `settings_dialog.rs`), through [`body`].
//!
//! The text lives in the constants below so it's easy to edit.

use std::cell::Cell;
use std::rc::Rc;

use crate::theme::BUILT_IN_THEMES;
use crate::ui::button::{keyed_focus, pressable};
use crate::ui::overlay::{FocusNext, FocusPrevious};
use crate::ui::reveal::reveal_when_focused;
use crate::ui::{ActiveTheme, Scrollbar, WindowExt, h_flex, scaled_px, scrolled_by, v_flex};
use gpui::{
	App, Div, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement,
	ScrollHandle, Stateful, StatefulInteractiveElement, Styled, Window, div, point, px,
};

/// Width of the popup, in pixels at normal size (it grows with Magnification).
const ABOUT_WIDTH: f32 = 520.0;

/// The big line at the top of the popup.
const VIBECODED_TITLE: &str = "This app is vibecoded.";
const VIBECODED_DETAIL: &str = "Every line of code was written by an AI (Claude Code or Qwen), with a \
	human describing what they wanted and testing the result.";

const SUMMARY: &str = "A music player for Linux and macOS that plays your local audio files, \
	shows track info and release art, and fits into each desktop: the media controls on Linux, the \
	menu bar on macOS.";

/// How to say "Audious": like the Spanish "adiós" (goodbye). Shown in italics, in brackets,
/// to the right of the "About Audious" title in the popup and on the Settings page.
pub(crate) const PRONUNCIATION: &str = "(ah-dee-OHS)";

/// Audious's own copyright line, shown under its name. Must match the `NOTICE` file.
const COPYRIGHT: &str = "Copyright (c) 2026 mnstr0";

const BUILT_ON_HEADING: &str = "Built on two projects";

const AUDACIOUS_URL: &str = "https://github.com/audacious-media-player/audacious";
const AUDACIOUS_TITLE: &str = "Audacious (music player)";
const AUDACIOUS_TEXT: &str = "Audious borrows how a music player should work from Audacious: the \
	classic menu bar (File, Playlist, Output, View), playlists in tabs, the Settings window \
	layout, and playback features such as shuffle, repeat and bit-perfect output.";

const ZED_URL: &str = "https://github.com/zed-industries/zed";
const ZED_TITLE: &str = "Zed (code editor)";
const ZED_TEXT: &str = "Audious is built with GPUI, the GPU-powered UI toolkit made for Zed, so \
	the whole window is drawn on your graphics card. It also takes Zed's look and feel: side \
	panels that dock, a command palette (F1) and quick search.";

const INSPIRED_HEADING: &str = "Inspired by";

const LYRICS_PLUGIN_URL: &str =
	"https://github.com/audacious-media-player/audacious-plugins/tree/master/src/lyrics-common";
const LYRICS_PLUGIN_TITLE: &str =
	"Lyrics plugin from audacious-plugins by Ariadne Conill and Thomas Lange";
/// The plugin is under an ISC-style licence, but none of its code is used, so it is credited
/// here rather than in [`NOTICES`], which holds the licences of code Audious includes.
const LYRICS_PLUGIN_TEXT: &str = "Where Audious looks for a track's lyrics follows Audacious's \
	lyrics plugin: first in the music file's own tags, then in a .lrc file with the same name \
	next to it. Only the ideas are borrowed; no code was copied.";

const PLAYLIST_PLUGINS_URL: &str =
	"https://github.com/audacious-media-player/audacious-plugins/tree/master/src";
const PLAYLIST_PLUGINS_TITLE: &str = "Playlist plugins and Search Tool from audacious-plugins \
	by John Lindgren, William Pitcock and others";
/// The plugins are under the GPL or a BSD-style licence, but none of their code is used, so they
/// are credited here rather than in [`NOTICES`] (their authors are listed in
/// THIRD-PARTY-NOTICES.md).
const PLAYLIST_PLUGINS_TEXT: &str = "Importing and exporting playlists follows Audacious's \
	playlist plugins: the same formats (M3U, PLS, XSPF, ASX and Audacious's own .audpl), read \
	the same way, and export writes the ones Audacious can save. \
	Importing from Audacious follows its Search Tool: the Library playlist is left out and its \
	music folder is brought over instead. Only the ideas are borrowed; no code was copied.";

const EFFECT_PLUGINS_URL: &str =
	"https://github.com/audacious-media-player/audacious-plugins/tree/master/src";
const EFFECT_PLUGINS_TITLE: &str = "Blur Scope, Silence Removal and Extra Stereo plugins from \
	audacious-plugins by John Lindgren, Johan Levin and others";
/// Blur Scope is under the GPL and Silence Removal under a BSD-style licence, but none of their
/// code (or Extra Stereo's) is used, so they are credited here rather than in [`NOTICES`] (their
/// authors are listed in THIRD-PARTY-NOTICES.md).
const EFFECT_PLUGINS_TEXT: &str = "The Blur Scope visualizers (Blur Scope, Theme Blur Scope and \
	Dynamic Blur Scope) recreate the look of Audacious's Blur Scope: a new waveform every 30 ms \
	while the picture behind it blurs and darkens, so old waveforms spread out like smoke. The \
	Silence Removal threshold and the Extra Stereo effect follow the plugins of the same names. \
	Only the ideas are borrowed; no code was copied.";

const FORMAT_PLUGINS_URL: &str =
	"https://github.com/audacious-media-player/audacious-plugins/tree/master/src";
const FORMAT_PLUGINS_TITLE: &str = "File format plugins from audacious-plugins by William \
	Pitcock, Matti Hämäläinen, John Lindgren, Erik de Castro Lopo and others";
/// The plugins are under a BSD-style licence or the GPL, but none of their code (or that of the
/// libraries they use) is used, so they are credited here rather than in [`NOTICES`] (details in
/// THIRD-PARTY-NOTICES.md).
const FORMAT_PLUGINS_TEXT: &str = "Which less common files Audious plays follows Audacious's \
	WavPack, FFaudio and Sndfile plugins: WavPack, Monkey's Audio, True Audio, Shorten, AU and \
	ADX. Audious reads them with decoders of its own. Only the ideas are borrowed; no code was \
	copied. The formats themselves are the work of David Bryant (WavPack), Matthew Ashland \
	(Monkey's Audio), Alexander Djourik and Pavel Zhilin (True Audio), Tony Robinson (Shorten), \
	Sun Microsystems and NeXT (AU) and CRI Middleware (ADX).";

const NOTIFY_PLUGIN_URL: &str =
	"https://github.com/audacious-media-player/audacious-plugins/tree/master/src/notify";
const NOTIFY_PLUGIN_TITLE: &str = "Desktop Notifications plugin from audacious-plugins by \
	Maximilian Bogner, John Lindgren and Jean-Alexandre Anglès d'Auriac";
/// The plugin is under the GPL, but none of its code is used (Audious talks to the
/// notification server itself instead of using libnotify), so it is credited here rather than
/// in [`NOTICES`], which holds the licences of code Audious includes.
const NOTIFY_PLUGIN_TEXT: &str = "The track notifications follow Audacious's Desktop \
	Notifications plugin: a quiet popup when a new track starts, with the title over the artist \
	and album, the cover art, and Pause and Next buttons. Only the ideas are borrowed; no code \
	was copied.";

const MELTFORM_URL: &str = "https://github.com/BDesBrisay/meltform";
const MELTFORM_TITLE: &str = "meltform by BDesBrisay (ASCII lava lamp)";
/// meltform has no licence and none of its code is used, so it is credited here rather than in
/// [`NOTICES`], which holds the licences of code Audious includes.
const MELTFORM_TEXT: &str = "The Lava Lamp visualizer's movement and lettering, and the \
	Dynamic Lava Lamp's coloring, are inspired by meltform, an ASCII-art lava lamp for the \
	browser: oval blobs that breathe and melt together, a heat-haze ripple, a bold character \
	ramp with shimmering edges, and wax shaded along a color ramp from a cool rim to a \
	glowing core. Only the ideas are borrowed; no code was copied.";

const CAVA_URL: &str = "https://github.com/karlstav/cava";
const CAVA_TITLE: &str = "CAVA by Karl Stavestrand (karlstav) (audio visualizer)";
/// CAVA is under the MIT licence, but none of its code is used (Audious's version is written
/// from scratch), so it is credited here rather than in [`NOTICES`], which holds the licences of
/// code Audious includes.
const CAVA_TEXT: &str = "The Spectrum visualizer's smooth bar movement and its finishing \
	touches follow CAVA, the Console-based Audio Visualizer for ALSA: bars that glide towards \
	each reading and fall with gravity, autosens (the picture turns itself up for quiet music \
	and down for loud), more bars in a wider band, and Monstercat smoothing that turns spikes \
	into hills. Only the ideas are borrowed; no code was copied.";

const SONORA_URL: &str = "https://github.com/sonorahq/sonora";
const SONORA_TITLE: &str = "Sonora by the Sonora contributors (music player)";
/// Sonora is under the GPL, but none of its own code is used, so it is credited here. The FLAC
/// fix does include code: it comes from Sonora's copy of Symphonia (MPL-2.0), and is credited
/// with Symphonia in [`NOTICES`].
const SONORA_TEXT: &str = "Several improvements came out of studying Sonora, another music \
	player made with Rust and GPUI: picking up again after the sound card is unplugged, choosing \
	any output of a sound card, showing when the sound server changes the sample rate, a sharper \
	filter for sample rate conversion, volume and equalizer changes that glide instead of \
	jumping (which Audious also does for mono, extra stereo and ReplayGain), an automatic \
	equalizer preamp, a limiter that sees loud peaks coming, playing MP3s whose header says they are empty, a lower frame rate for the visualizers while the window is in the \
	background, and build settings that make the downloads smaller. Only the ideas are borrowed \
	from the player; no code was copied. The fix for 32-bit stereo FLAC files does come from \
	Sonora's copy of the Symphonia library, and is listed with Symphonia in the licence texts.";

const PS3_URL: &str = "https://en.wikipedia.org/wiki/PlayStation_3_system_software";
const PS3_TITLE: &str = "PlayStation 3 system software by Sony (music visualizers \
	and menu wave)";
/// None of Sony's code, shaders, settings values or images are used (every scene is drawn from
/// scratch), so it is credited here rather than in [`NOTICES`], which holds the licences of code
/// Audious includes. The link goes to an encyclopaedia page about the software, not to Sony.
const PS3_TEXT: &str = "The Lines, Ribbons, Canyon and Earth visualizers (with their Theme and \
	Dynamic versions) and Classic Canyon are inspired by the music visualizers and the menu's background wave on \
	the PlayStation 3: silk woven from glowing threads over a sky that follows the time of day, a \
	flight through canyons and valleys shaped by the music, and the Earth seen from orbit. Only the ideas are \
	borrowed; no code, shaders, settings or images were copied. PlayStation is a trademark of \
	Sony Interactive Entertainment; Audious is not affiliated with or endorsed by Sony.";

const MAP_HEADING: &str = "Map data";

const NATURAL_EARTH_URL: &str = "https://www.naturalearthdata.com";
const NATURAL_EARTH_TITLE: &str = "Natural Earth (map data for the Earth visualizers)";
/// Natural Earth is in the public domain, so no licence text has to come along and it is credited
/// here rather than in [`NOTICES`]. The data is used (not only borrowed as an idea), so it has
/// its own heading instead of sitting under "Inspired by".
const NATURAL_EARTH_TEXT: &str = "The Earth visualizers draw the real planet from Natural \
	Earth's free map data: the continents and islands (1:110m land outlines), the ice sheets \
	and glaciers (1:110m glaciated areas), and the \
	shallow seas over the continental shelves (1:10m bathymetry, where the sea \
	is less than 200 metres deep). Natural Earth is in the public domain and is made by volunteers and \
	supported by the North American Cartographic Information Society (NACIS). The files were \
	fetched from the natural-earth-vector copy on GitHub and thinned out by \
	scripts/gen-earth-land.py.";

const ETOPO_URL: &str = "https://doi.org/10.25921/fd45-gt74";
const ETOPO_TITLE: &str = "ETOPO 2022 (heights and depths for the Earth visualizers)";
/// NOAA's terms let the data be used and redistributed for free, so no licence text has to come
/// along; NOAA asks for this citation.
const ETOPO_TEXT: &str = "The Earth visualizers' hills, highlands and high mountains, the snow \
	on the highest peaks, the slopes of the ice sheets and the deep ocean floor come from NOAA's global relief model: NOAA \
	National Centers for Environmental Information, 2022: ETOPO 2022 15 Arc-Second Global \
	Relief Model. It may be used and redistributed for free and comes with no warranty. It was \
	fetched from NOAA's CoastWatch ERDDAP server, traced into outlines by \
	scripts/gen-earth-land.py and averaged into squares by scripts/gen-earth-ice.py. Audious \
	is not affiliated with or endorsed by NOAA.";

const BLUE_MARBLE_URL: &str =
	"https://science.nasa.gov/earth/earth-observatory/blue-marble-next-generation/";
const BLUE_MARBLE_TITLE: &str = "Blue Marble: Next Generation (dry land for the Earth visualizers)";
/// Free to use like Black Marble (see [`BLACK_MARBLE_TEXT`]), with the image's own credit.
const BLUE_MARBLE_TEXT: &str = "The Earth visualizers' deserts and dry grasslands are where \
	NASA's Blue Marble: Next Generation picture of the Earth (August 2004) shows dry ground: \
	NASA Earth Observatory images by Reto Stöckli, NASA's Goddard Space Flight Center. NASA's \
	images are generally not subject to copyright in the US and may be used freely, and NASA \
	asks for this credit. The dry land was worked out from the picture's colors and traced \
	into outlines by scripts/gen-earth-land.py; the picture itself is not included. Audious \
	is not affiliated with or endorsed by NASA.";

const BLACK_MARBLE_URL: &str = "https://earthobservatory.nasa.gov/features/NightLights";
const BLACK_MARBLE_TITLE: &str = "Black Marble 2016 (night lights for the Earth visualizers)";
/// NASA's images are generally not subject to copyright in the US and may be used, even
/// commercially, without implying NASA's endorsement; Earth Observatory asks for credit, so
/// no licence text has to come along. This is the image's own credit line.
const BLACK_MARBLE_TEXT: &str = "The Earth visualizers' lights on the night side are where \
	NASA's Black Marble 2016 map of the Earth at night sees them: NASA Earth Observatory \
	images by Joshua Stevens, using Suomi NPP VIIRS data from Miguel Román, NASA's Goddard \
	Space Flight Center. NASA's images are generally not subject to copyright in the US \
	and may be used freely, and NASA asks for this credit. The greyscale world map (one pixel every 0.1 degrees) was averaged into squares and \
	its lit squares kept by scripts/gen-earth-lights.py. Audious is not affiliated with or \
	endorsed by NASA.";

const MOON_KIT_URL: &str = "https://svs.gsfc.nasa.gov/4720";
const MOON_KIT_TITLE: &str = "CGI Moon Kit (the Moon's face for the Earth visualizers)";
/// Like Black Marble, NASA's work is generally not subject to copyright in the US and may be
/// used, even commercially, without implying NASA's endorsement; the Scientific Visualization
/// Studio asks for credit, so no licence text has to come along. These are the page's credits.
const MOON_KIT_TEXT: &str = "The Earth visualizers' Moon shows its real face, the dark seas \
	and bright highlands of the side it always turns to the Earth, from NASA's CGI Moon Kit: \
	NASA's Scientific Visualization Studio (visualizer Ernie Wright, USRA; scientist Noah \
	Petro, NASA/GSFC), with its color map adapted from the Lunar Reconnaissance Orbiter \
	Camera team's Hapke Normalized WAC Mosaic (Arizona State University). NASA's images are \
	generally not subject to copyright in the US and may be used freely, and NASA asks for \
	this credit. The smallest color map was turned to greys and averaged into a grid of the \
	Moon's near side by scripts/gen-earth-moon.py. Audious is not affiliated with or endorsed \
	by NASA.";

const HIPPARCOS_URL: &str = "https://www.cosmos.esa.int/web/hipparcos/catalogues";
const HIPPARCOS_TITLE: &str = "Hipparcos Catalogue (stars for the Earth visualizers)";
/// ESA's licence (CC BY-NC 3.0 IGO) asks for "Credit: ESA" and a link to the licence; its full
/// text is online, so it isn't shipped in [`NOTICES`].
const HIPPARCOS_TEXT: &str = "The Earth visualizers' stars are the real ones, in their real \
	places, brightness and colors: the 5,000 or so the eye can see from ESA's Hipparcos Catalogue (ESA, \
	1997: The Hipparcos and Tycho Catalogues, ESA SP-1200). Credit: ESA. The catalogue is \
	distributed under the CC BY-NC 3.0 IGO licence \
	(https://creativecommons.org/licenses/by-nc/3.0/igo/), so this star table may be used and \
	shared freely but not for commercial purposes. The stars were taken from NASA HEASARC's \
	copy of the catalogue, with close pairs merged into one, by scripts/gen-earth-stars.py. \
	Audious is not affiliated with or endorsed by ESA.";

const PLANETS_URL: &str = "https://ssd.jpl.nasa.gov/planets/approx_pos.html";
const PLANETS_TITLE: &str =
	"Approximate Positions of the Planets (planets for the Earth visualizers)";
/// Only formulas and the numbers in them are used, and neither source states a licence for those,
/// so this is a credit, not a licence notice.
const PLANETS_TEXT: &str = "The Earth visualizers' planets are where the real ones are right \
	now. Their places are worked out with the formulas and orbit figures of \"Approximate \
	Positions of the Planets\" by E. M. Standish and J. G. Williams (1992), published by the \
	Solar System Dynamics group of NASA's Jet Propulsion Laboratory. How bright they look follows \
	A. Mallama and J. L. Hilton, \"Computing apparent planetary magnitudes for The Astronomical \
	Almanac\", Astronomy and Computing 25 (2018), 10-24 \
	(https://doi.org/10.1016/j.ascom.2018.08.002). Both were checked against JPL's Horizons \
	system. Audious is not affiliated with or endorsed by NASA, JPL or the authors.";

const THEMES_HEADING: &str = "Built-in themes";
const THEMES_TEXT: &str = "These color themes come with Audious, converted from their \
	versions for the Zed editor to Audious's own theme format. Each is used under the MIT \
	licence, which allows copying and changing it as long as its copyright notice and licence \
	text come along.";
const SHOW_LICENCES_LABEL: &str = "Show licence texts";

/// Width of the licence texts popup, in pixels.
const LICENCE_TEXTS_WIDTH: f32 = 600.0;
/// Height of the scrollable area in the licence texts popup, in pixels.
const LICENCE_TEXTS_HEIGHT: f32 = 420.0;
/// Space kept clear on the right of the licence texts for the scrollbar, in pixels.
const SCROLLBAR_ROOM: f32 = 16.0;

const LICENCES_URL: &str = "https://github.com/mnstr0/audious/blob/main/THIRD-PARTY-NOTICES.md";
const LICENCES_TITLE: &str = "Licences";
/// The copyright lines of code taken from other projects. The full licence texts are in
/// [`NOTICES`] (shown by "Show licence texts") and in `THIRD-PARTY-NOTICES.md`, which the link
/// below this text opens.
const LICENCES_TEXT: &str = "Audious is licensed under Apache-2.0. It includes the \
	Background Music effect from audacious-plugins (Copyright 2023 Michel Fleur, BSD-style \
	licence), the built-in themes listed above (MIT), GPUI (Copyright 2022 - 2025 Zed \
	Industries, Inc., Apache-2.0), Lucide icons (ISC), libopus in the macOS app (Copyright 2001-2023 Xiph.Org and \
	others, BSD-3-Clause) and Symphonia, mpris-server, nucleo-matcher and option-ext \
	(MPL-2.0; their source, with Audious's changes to three Symphonia crates, one of them a fix \
	from Sonora, is linked in the licence texts). Full notices:";

const CRATES_URL: &str = "https://github.com/mnstr0/audious/blob/main/THIRD-PARTY-CRATES.md";
/// Introduces the list of every Rust crate's licence (`THIRD-PARTY-CRATES.md`, made by
/// `scripts/update-crate-licences.sh`), which the link below this text opens.
const CRATES_TEXT: &str = "Audious is also built from more than 500 Rust crates, each under its \
	own open-source licence (mostly MIT or Apache-2.0). All of them, with their licence texts:";

/// Work from another project that is built into the program (other than the themes, which are
/// in [`BUILT_IN_THEMES`]), with the credit and licence text its licence asks to come along.
struct Notice {
	/// What it is, as shown in the licence texts popup.
	name: &'static str,
	/// Who holds the copyright, and where its source can be found.
	credit: &'static str,
	/// The full licence text.
	licence: &'static str,
}

/// Everything from other projects that the licence texts popup lists after the themes.
const NOTICES: &[Notice] = &[
	Notice {
		name: "Background Music effect (from audacious-plugins)",
		credit: "Copyright 2023 Michel Fleur. Ported to Rust in \
			crates/audious-core/src/background_music.rs. \
			https://github.com/audacious-media-player/audacious-plugins",
		licence: include_str!("../assets/licences/LICENSE-background-music"),
	},
	Notice {
		name: "GPUI (from Zed)",
		credit: "Copyright 2022 - 2025 Zed Industries, Inc. Used as the gpui crate 0.3.0, with \
			a small change to its two renderers (Audious's vendor folder); the \
			text field (ui/text_input.rs) and window frame (ui/window_frame.rs) are adapted \
			from its input.rs and window_shadow.rs examples. \
			https://github.com/zed-industries/zed",
		licence: include_str!("../assets/licences/LICENSE-gpui"),
	},
	Notice {
		name: "Lucide icons",
		credit: "Copyright (c) 2026 Lucide Icons and Contributors; icons from Feather \
			Copyright (c) 2013-present Cole Bemis. https://lucide.dev",
		licence: include_str!("../assets/icons/LICENSE-LUCIDE"),
	},
	Notice {
		name: "libopus",
		credit: "Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic, Jean-Marc Valin, \
			Timothy B. Terriberry, CSIRO, Gregory Maxwell, Mark Borgerding, Erik de Castro Lopo, \
			Mozilla, Amazon. Decodes Opus files. Built into the macOS app (version 1.6.1, from the \
			opusic-sys crate); on Linux the system's own libopus is used. https://opus-codec.org",
		licence: include_str!("../assets/licences/LICENSE-opus"),
	},
	Notice {
		name: "Symphonia, mpris-server, nucleo-matcher and option-ext",
		credit: "Symphonia: Copyright (c) 2019-2026 The Project Symphonia Developers, \
			https://github.com/pdeljanov/Symphonia. Audious changes symphonia-format-isomp4, \
			symphonia-codec-aac and symphonia-bundle-flac (the last with a fix by nolight132 from \
			Sonora, https://github.com/sonorahq/Symphonia); the changed source is in Audious's vendor folder, \
			https://github.com/mnstr0/audious/tree/main/vendor. \
			mpris-server: Dave Patrick Caberto, https://github.com/SeaDve/mpris-server. \
			nucleo-matcher: Pascal Kuthe, https://github.com/helix-editor/nucleo. \
			option-ext: Simon Ochsenreither, https://github.com/soc/option-ext. \
			All are under the Mozilla Public License 2.0, below.",
		licence: include_str!("../assets/licences/LICENSE-MPL-2.0"),
	},
];

/// Opens the About popup, centred over `window`. Esc or a click outside closes it.
pub fn open(window: &mut Window, cx: &mut App) {
	window.open_dialog(cx, |dialog, window, cx| {
		let scroll = dialog.body_scroll();
		dialog
			.title("About Audious")
			.title_note(PRONUNCIATION)
			.w(scaled_px(ABOUT_WIDTH, window))
			.max_w(scaled_px(ABOUT_WIDTH, window))
			.child(body(&scroll, window, cx))
	});
}

/// Everything inside the popup, top to bottom. Also used for the About page in Settings.
/// The links are pressable from the keyboard as well as with the mouse; `scroll` is the area
/// the body scrolls in, so a link the keyboard moves to is scrolled into view.
pub fn body(scroll: &ScrollHandle, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
	let muted = cx.theme().muted_foreground;
	v_flex()
		.gap_4()
		.child(vibecoded_banner(cx))
		.child(
			v_flex()
				.gap_1()
				.child(
					div()
						.text_lg()
						.font_weight(FontWeight::SEMIBOLD)
						.child(format!("Audious {}", env!("CARGO_PKG_VERSION"))),
				)
				.child(div().text_sm().text_color(muted).child(COPYRIGHT))
				.child(div().text_sm().child(SUMMARY)),
		)
		.child(
			v_flex()
				.gap_3()
				.child(
					div()
						.text_sm()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(muted)
						.child(BUILT_ON_HEADING),
				)
				.child(project_section(
					"audacious-link",
					AUDACIOUS_TITLE,
					AUDACIOUS_TEXT,
					AUDACIOUS_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"zed-link", ZED_TITLE, ZED_TEXT, ZED_URL, scroll, window, cx,
				)),
		)
		.child(
			v_flex()
				.gap_3()
				.child(
					div()
						.text_sm()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(muted)
						.child(INSPIRED_HEADING),
				)
				.child(project_section(
					"lyrics-plugin-link",
					LYRICS_PLUGIN_TITLE,
					LYRICS_PLUGIN_TEXT,
					LYRICS_PLUGIN_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"playlist-plugins-link",
					PLAYLIST_PLUGINS_TITLE,
					PLAYLIST_PLUGINS_TEXT,
					PLAYLIST_PLUGINS_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"effect-plugins-link",
					EFFECT_PLUGINS_TITLE,
					EFFECT_PLUGINS_TEXT,
					EFFECT_PLUGINS_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"format-plugins-link",
					FORMAT_PLUGINS_TITLE,
					FORMAT_PLUGINS_TEXT,
					FORMAT_PLUGINS_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"notify-plugin-link",
					NOTIFY_PLUGIN_TITLE,
					NOTIFY_PLUGIN_TEXT,
					NOTIFY_PLUGIN_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"meltform-link",
					MELTFORM_TITLE,
					MELTFORM_TEXT,
					MELTFORM_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"cava-link",
					CAVA_TITLE,
					CAVA_TEXT,
					CAVA_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"sonora-link",
					SONORA_TITLE,
					SONORA_TEXT,
					SONORA_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"ps3-link", PS3_TITLE, PS3_TEXT, PS3_URL, scroll, window, cx,
				)),
		)
		.child(
			v_flex()
				.gap_3()
				.child(
					div()
						.text_sm()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(muted)
						.child(MAP_HEADING),
				)
				.child(project_section(
					"natural-earth-link",
					NATURAL_EARTH_TITLE,
					NATURAL_EARTH_TEXT,
					NATURAL_EARTH_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"etopo-link",
					ETOPO_TITLE,
					ETOPO_TEXT,
					ETOPO_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"blue-marble-link",
					BLUE_MARBLE_TITLE,
					BLUE_MARBLE_TEXT,
					BLUE_MARBLE_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"black-marble-link",
					BLACK_MARBLE_TITLE,
					BLACK_MARBLE_TEXT,
					BLACK_MARBLE_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"moon-kit-link",
					MOON_KIT_TITLE,
					MOON_KIT_TEXT,
					MOON_KIT_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"hipparcos-link",
					HIPPARCOS_TITLE,
					HIPPARCOS_TEXT,
					HIPPARCOS_URL,
					scroll,
					window,
					cx,
				))
				.child(project_section(
					"planets-link",
					PLANETS_TITLE,
					PLANETS_TEXT,
					PLANETS_URL,
					scroll,
					window,
					cx,
				)),
		)
		.child(themes_section(scroll, window, cx))
		.child(
			v_flex()
				.gap_1()
				.child(project_section(
					"licences-link",
					LICENCES_TITLE,
					LICENCES_TEXT,
					LICENCES_URL,
					scroll,
					window,
					cx,
				))
				.child(show_licences_link("show-all-licences", scroll, window, cx)),
		)
		.child(
			v_flex()
				.gap_0p5()
				.child(div().text_sm().child(CRATES_TEXT))
				.child(link("crates-link", CRATES_URL, scroll, window, cx)),
		)
}

/// The built-in themes, each with its copyright line, licence and project link, then a link
/// that opens their full licence texts.
fn themes_section(
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> impl IntoElement + use<> {
	let theme = cx.theme().clone();
	// One line per theme: its name (a link to its project), then its copyright.
	let mut list = v_flex().gap_1();
	for family in BUILT_IN_THEMES {
		list = list.child(
			h_flex()
				.gap_2()
				.text_sm()
				.child({
					let name = div()
						.id(family.name)
						.font_weight(FontWeight::MEDIUM)
						.text_color(theme.primary)
						.underline()
						.cursor_pointer()
						.hover(|style| style.opacity(0.8))
						.child(family.name);
					keyboard_link(
						name,
						family.name,
						move |_, cx| cx.open_url(family.url),
						scroll,
						window,
						cx,
					)
				})
				.child(format!("{}, MIT", family.copyright)),
		);
	}
	v_flex()
		.gap_2()
		.child(
			div()
				.text_sm()
				.font_weight(FontWeight::SEMIBOLD)
				.text_color(theme.muted_foreground)
				.child(THEMES_HEADING),
		)
		.child(div().text_sm().child(THEMES_TEXT))
		.child(list)
		.child(show_licences_link(
			"show-theme-licences",
			scroll,
			window,
			cx,
		))
}

/// The "Show licence texts" link; pressing it opens the licence texts popup.
fn show_licences_link(
	id: &'static str,
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> impl IntoElement + use<> {
	let element = div()
		.id(id)
		.text_sm()
		.text_color(cx.theme().primary)
		.underline()
		.cursor_pointer()
		.hover(|style| style.opacity(0.8))
		.child(SHOW_LICENCES_LABEL);
	keyboard_link(element, id, open_licence_texts, scroll, window, cx)
}

/// Opens a popup with the full licence text of every built-in theme and of everything else
/// from other projects ([`NOTICES`]), in a scrollable area.
/// It replaces the About popup; Esc or a click outside closes it.
fn open_licence_texts(window: &mut Window, cx: &mut App) {
	// Made once here, not on every redraw, so the scroll position and the scrollbar's state
	// last as long as the popup. The closure below gets its own handles to them (`move`).
	let scroll = ScrollHandle::new();
	let dragging = Rc::new(Cell::new(false));
	// The text area takes the keyboard (it is the popup's only stop), so W/S can scroll it.
	let focus = cx.focus_handle().tab_stop(true);
	window.open_dialog(cx, move |dialog, _, cx| {
		dialog
			.title("Licences")
			.w(px(LICENCE_TEXTS_WIDTH))
			.max_w(px(LICENCE_TEXTS_WIDTH))
			.child(licence_texts(&scroll, &dragging, &focus, cx))
	});
}

/// Each built-in theme's name above its licence, then each of [`NOTICES`] with its credit
/// line, the licences in a monospace font, one after another, in a scrolling area with the
/// player's usual scrollbar over its right edge.
fn licence_texts(
	scroll: &ScrollHandle,
	dragging: &Rc<Cell<bool>>,
	focus: &FocusHandle,
	cx: &App,
) -> impl IntoElement + use<> {
	let theme = cx.theme();
	// W/S and the arrow keys (which move between controls in other popups) scroll the text.
	let (up, down) = (scroll.clone(), scroll.clone());
	let mut texts = v_flex()
		.id("theme-licence-texts")
		.size_full()
		.overflow_y_scroll()
		.track_scroll(scroll)
		.track_focus(focus)
		.on_action(move |_: &FocusPrevious, window, _| {
			scroll_text(&up, -LICENCE_SCROLL_STEP, window)
		})
		.on_action(move |_: &FocusNext, window, _| scroll_text(&down, LICENCE_SCROLL_STEP, window))
		.gap_4()
		// Room for the scrollbar, so it never covers the text.
		.pr(px(SCROLLBAR_ROOM));
	for family in BUILT_IN_THEMES {
		texts = texts.child(
			v_flex()
				.gap_1()
				.child(div().font_weight(FontWeight::MEDIUM).child(family.name))
				.child(
					div()
						.text_xs()
						.font_family(theme.mono_font_family.clone())
						.child(family.licence),
				),
		);
	}
	for notice in NOTICES {
		texts = texts.child(
			v_flex()
				.gap_1()
				.child(div().font_weight(FontWeight::MEDIUM).child(notice.name))
				.child(div().text_sm().child(notice.credit))
				.child(
					div()
						.text_xs()
						.font_family(theme.mono_font_family.clone())
						.child(notice.licence),
				),
		);
	}
	div()
		.relative()
		.h(px(LICENCE_TEXTS_HEIGHT))
		.child(texts)
		.child(Scrollbar::for_scroll_handle(
			"theme-licence-scrollbar",
			scroll,
			dragging,
		))
}

/// How far one press of W or S scrolls the licence texts, in pixels (a few lines).
const LICENCE_SCROLL_STEP: f32 = 80.0;

/// Scroll the licence texts `distance` pixels further down (negative: up), within its range.
fn scroll_text(scroll: &ScrollHandle, distance: f32, window: &mut Window) {
	let offset = scroll.offset();
	let max = f32::from(scroll.max_offset().y);
	let y = scrolled_by(offset.y.into(), distance, max);
	scroll.set_offset(point(offset.x, px(y)));
	window.refresh();
}

/// The tinted box at the top that says the app is vibecoded. It uses the theme's warning
/// color so it stands out in any theme.
fn vibecoded_banner(cx: &App) -> impl IntoElement + use<> {
	let theme = cx.theme();
	v_flex()
		.gap_1()
		.p_4()
		.rounded_md()
		.border_1()
		.border_color(theme.warning)
		.bg(theme.warning.opacity(0.15))
		.child(
			div()
				.text_xl()
				.font_weight(FontWeight::BOLD)
				.child(VIBECODED_TITLE),
		)
		.child(div().text_sm().child(VIBECODED_DETAIL))
}

/// A bold title with a paragraph under it, then a clickable link to the project's page.
fn project_section(
	id: &'static str,
	title: &'static str,
	text: &'static str,
	url: &'static str,
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> impl IntoElement + use<> {
	v_flex()
		.gap_0p5()
		.child(div().font_weight(FontWeight::MEDIUM).child(title))
		.child(div().text_sm().child(text))
		.child(link(id, url, scroll, window, cx))
}

/// The address as underlined text; pressing it opens it in the default web browser.
fn link(
	id: &'static str,
	url: &'static str,
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> impl IntoElement + use<> {
	let element = div()
		.id(id)
		.text_sm()
		.text_color(cx.theme().primary)
		.underline()
		.cursor_pointer()
		.hover(|style| style.opacity(0.8))
		.child(url);
	keyboard_link(
		element,
		id,
		move |_, cx| cx.open_url(url),
		scroll,
		window,
		cx,
	)
}

/// Makes `element` a link the keyboard can reach as well as the mouse (see [`pressable`]),
/// scrolled into view in `scroll` when it receives focus. `key` names it among the links.
fn keyboard_link(
	element: Stateful<Div>,
	key: &'static str,
	on_press: impl Fn(&mut Window, &mut App) + 'static,
	scroll: &ScrollHandle,
	window: &mut Window,
	cx: &mut App,
) -> Stateful<Div> {
	let focus = keyed_focus(key, window, cx);
	let element = pressable(element, &focus, on_press, window, cx);
	reveal_when_focused(element, key, &focus, scroll, window, cx)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn credits_every_built_in_theme() {
		let names: Vec<&str> = BUILT_IN_THEMES.iter().map(|f| f.name).collect();
		for name in [
			"Catppuccin",
			"Dracula",
			"Nightfox",
			"One Dark and One Light",
			"Tokyo Night",
		] {
			assert!(names.contains(&name), "{name} is not credited");
		}
		assert!(THEMES_TEXT.contains("MIT"));
	}

	#[test]
	fn copyright_line_matches_the_notice_file() {
		let notice = include_str!("../../../NOTICE");
		assert!(
			notice.contains(COPYRIGHT),
			"the About copyright line isn't in NOTICE"
		);
	}

	#[test]
	fn pronunciation_is_adios_in_brackets() {
		assert_eq!(PRONUNCIATION, "(ah-dee-OHS)");
	}

	#[test]
	fn top_line_says_vibecoded() {
		assert!(VIBECODED_TITLE.to_lowercase().contains("vibecoded"));
	}

	#[test]
	fn mentions_both_projects() {
		assert!(AUDACIOUS_TITLE.contains("Audacious") && AUDACIOUS_TEXT.contains("Audacious"));
		assert!(ZED_TITLE.contains("Zed") && ZED_TEXT.contains("Zed"));
	}

	#[test]
	fn links_point_to_the_two_projects() {
		assert_eq!(
			AUDACIOUS_URL,
			"https://github.com/audacious-media-player/audacious"
		);
		assert_eq!(ZED_URL, "https://github.com/zed-industries/zed");
	}

	#[test]
	fn credits_the_audacious_lyrics_plugin() {
		assert_eq!(
			LYRICS_PLUGIN_URL,
			"https://github.com/audacious-media-player/audacious-plugins/tree/master/src/lyrics-common"
		);
		for author in ["Ariadne Conill", "Thomas Lange"] {
			assert!(
				LYRICS_PLUGIN_TITLE.contains(author),
				"{author} is not credited"
			);
		}
		assert!(LYRICS_PLUGIN_TEXT.contains("lyrics"));
		assert!(LYRICS_PLUGIN_TEXT.contains("no code was copied"));
	}

	#[test]
	fn credits_the_audacious_playlist_plugins() {
		assert_eq!(
			PLAYLIST_PLUGINS_URL,
			"https://github.com/audacious-media-player/audacious-plugins/tree/master/src"
		);
		for author in ["John Lindgren", "William Pitcock"] {
			assert!(
				PLAYLIST_PLUGINS_TITLE.contains(author),
				"{author} is not credited"
			);
		}
		for format in ["M3U", "PLS", "XSPF", "ASX", ".audpl"] {
			assert!(
				PLAYLIST_PLUGINS_TEXT.contains(format),
				"{format} is missing"
			);
		}
		assert!(PLAYLIST_PLUGINS_TEXT.contains("Search Tool"));
		assert!(PLAYLIST_PLUGINS_TEXT.contains("no code was copied"));
	}

	#[test]
	fn credits_the_audacious_blur_scope_and_effect_plugins() {
		assert_eq!(
			EFFECT_PLUGINS_URL,
			"https://github.com/audacious-media-player/audacious-plugins/tree/master/src"
		);
		for name in ["audacious-plugins", "John Lindgren", "Johan Levin"] {
			assert!(
				EFFECT_PLUGINS_TITLE.contains(name),
				"{name} is not credited"
			);
		}
		for feature in [
			"Blur Scope",
			"Theme Blur Scope",
			"Dynamic Blur Scope",
			"Silence Removal",
			"Extra Stereo",
		] {
			assert!(
				EFFECT_PLUGINS_TEXT.contains(feature),
				"{feature} is missing"
			);
		}
		assert!(EFFECT_PLUGINS_TEXT.contains("no code was copied"));
	}

	#[test]
	fn credits_the_audacious_format_plugins() {
		assert_eq!(
			FORMAT_PLUGINS_URL,
			"https://github.com/audacious-media-player/audacious-plugins/tree/master/src"
		);
		for name in ["audacious-plugins", "William Pitcock", "John Lindgren"] {
			assert!(
				FORMAT_PLUGINS_TITLE.contains(name),
				"{name} is not credited"
			);
		}
		for format in [
			"WavPack",
			"Monkey's Audio",
			"True Audio",
			"Shorten",
			"AU",
			"ADX",
		] {
			assert!(FORMAT_PLUGINS_TEXT.contains(format), "{format} is missing");
		}
		assert!(FORMAT_PLUGINS_TEXT.contains("no code was copied"));
	}

	#[test]
	fn credits_the_audacious_notify_plugin() {
		assert_eq!(
			NOTIFY_PLUGIN_URL,
			"https://github.com/audacious-media-player/audacious-plugins/tree/master/src/notify"
		);
		for author in [
			"audacious-plugins",
			"Maximilian Bogner",
			"John Lindgren",
			"Jean-Alexandre Anglès d'Auriac",
		] {
			assert!(
				NOTIFY_PLUGIN_TITLE.contains(author),
				"{author} is not credited"
			);
		}
		assert!(NOTIFY_PLUGIN_TEXT.contains("notifications"));
		assert!(NOTIFY_PLUGIN_TEXT.contains("no code was copied"));
	}

	#[test]
	fn credits_meltform_for_the_lava_lamp() {
		assert_eq!(MELTFORM_URL, "https://github.com/BDesBrisay/meltform");
		assert!(MELTFORM_TITLE.contains("meltform") && MELTFORM_TITLE.contains("BDesBrisay"));
		assert!(MELTFORM_TEXT.contains("Lava Lamp"));
		assert!(MELTFORM_TEXT.contains("Dynamic Lava Lamp"));
	}

	#[test]
	fn credits_cava_for_the_spectrum() {
		assert_eq!(CAVA_URL, "https://github.com/karlstav/cava");
		assert!(CAVA_TITLE.contains("CAVA") && CAVA_TITLE.contains("Karl Stavestrand"));
		assert!(CAVA_TEXT.contains("Spectrum"));
		assert!(CAVA_TEXT.contains("no code was copied"));
	}

	#[test]
	fn credits_the_ps3_for_lines_ribbons_canyon_and_earth() {
		assert!(PS3_TITLE.contains("PlayStation 3") && PS3_TITLE.contains("Sony"));
		assert!(PS3_TITLE.contains("menu wave"));
		for visualizer in ["Lines", "Ribbons", "Canyon", "Classic Canyon", "Earth"] {
			assert!(
				PS3_TEXT.contains(visualizer),
				"{visualizer} is not credited"
			);
		}
		assert!(PS3_TEXT.contains("no code, shaders, settings or images were copied"));
		assert!(PS3_TEXT.contains("not affiliated with or endorsed by Sony"));
	}

	#[test]
	fn credits_sonora_for_its_ideas() {
		assert_eq!(SONORA_URL, "https://github.com/sonorahq/sonora");
		assert!(SONORA_TITLE.contains("Sonora"));
		for idea in [
			"unplugged",
			"any output of a sound card",
			"sound server changes the sample rate",
			"sample rate conversion",
			"volume and equalizer changes that glide",
			"automatic equalizer preamp",
			"limiter that sees loud peaks coming",
			"MP3s whose header says they are empty",
			"visualizers",
			"downloads smaller",
		] {
			assert!(SONORA_TEXT.contains(idea), "{idea} is not credited");
		}
		assert!(SONORA_TEXT.contains("no code was copied"));
		assert!(SONORA_TEXT.contains("32-bit stereo FLAC"));
	}

	#[test]
	fn credits_natural_earth_for_the_earth_maps() {
		assert_eq!(NATURAL_EARTH_URL, "https://www.naturalearthdata.com");
		assert!(NATURAL_EARTH_TITLE.contains("Natural Earth"));
		for data in ["continents", "ice", "shallow seas"] {
			assert!(NATURAL_EARTH_TEXT.contains(data), "{data} is not credited");
		}
		assert!(NATURAL_EARTH_TEXT.contains("public domain"));
	}

	#[test]
	fn credits_noaa_etopo_for_the_heights_and_depths() {
		assert_eq!(ETOPO_URL, "https://doi.org/10.25921/fd45-gt74");
		assert!(ETOPO_TITLE.contains("ETOPO 2022"));
		for data in ["hills", "mountains", "snow", "ice sheets", "deep ocean"] {
			assert!(ETOPO_TEXT.contains(data), "{data} is not credited");
		}
		// NOAA's citation, its terms, and that NOAA doesn't stand behind Audious.
		assert!(ETOPO_TEXT.contains(
			"NOAA National Centers for Environmental Information, 2022: ETOPO 2022 15 \
			 Arc-Second Global Relief Model"
		));
		assert!(ETOPO_TEXT.contains("used and redistributed for free"));
		assert!(ETOPO_TEXT.contains("not affiliated with or endorsed by NOAA"));
	}

	#[test]
	fn credits_nasa_blue_marble_for_the_dry_land() {
		assert!(BLUE_MARBLE_URL.contains("blue-marble-next-generation"));
		assert!(BLUE_MARBLE_TITLE.contains("Blue Marble"));
		assert!(BLUE_MARBLE_TEXT.contains("deserts"));
		assert!(BLUE_MARBLE_TEXT.contains("Reto Stöckli, NASA's Goddard Space Flight Center"));
		assert!(BLUE_MARBLE_TEXT.contains("not affiliated with or endorsed by NASA"));
	}

	#[test]
	fn credits_nasa_black_marble_for_the_night_lights() {
		assert_eq!(
			BLACK_MARBLE_URL,
			"https://earthobservatory.nasa.gov/features/NightLights"
		);
		assert!(BLACK_MARBLE_TITLE.contains("Black Marble"));
		assert!(BLACK_MARBLE_TEXT.contains("night side"));
		// The image's own credit line, and that NASA doesn't stand behind Audious.
		assert!(BLACK_MARBLE_TEXT.contains(
			"NASA Earth Observatory images by Joshua Stevens, using Suomi NPP VIIRS data from \
			 Miguel Román, NASA's Goddard Space Flight Center"
		));
		assert!(BLACK_MARBLE_TEXT.contains("not affiliated with or endorsed by NASA"));
	}

	#[test]
	fn credits_jpl_and_the_authors_for_the_planets() {
		assert_eq!(
			PLANETS_URL,
			"https://ssd.jpl.nasa.gov/planets/approx_pos.html"
		);
		assert!(PLANETS_TITLE.contains("Approximate Positions of the Planets"));
		for credit in [
			"E. M. Standish and J. G. Williams",
			"NASA's Jet Propulsion Laboratory",
			"A. Mallama and J. L. Hilton",
			"https://doi.org/10.1016/j.ascom.2018.08.002",
			"Horizons",
		] {
			assert!(PLANETS_TEXT.contains(credit), "{credit} is not credited");
		}
		assert!(PLANETS_TEXT.contains("not affiliated with or endorsed by NASA"));
	}

	#[test]
	fn credits_nasa_svs_moon_kit_for_the_moon() {
		assert_eq!(MOON_KIT_URL, "https://svs.gsfc.nasa.gov/4720");
		assert!(MOON_KIT_TITLE.contains("CGI Moon Kit"));
		// The page's credits, and that NASA doesn't stand behind Audious.
		for credit in [
			"NASA's Scientific Visualization Studio",
			"Ernie Wright",
			"Noah Petro",
			"Hapke Normalized WAC Mosaic",
			"Arizona State University",
		] {
			assert!(MOON_KIT_TEXT.contains(credit), "{credit} is not credited");
		}
		assert!(MOON_KIT_TEXT.contains("not affiliated with or endorsed by NASA"));
	}

	#[test]
	fn credits_esa_hipparcos_for_the_stars() {
		assert_eq!(
			HIPPARCOS_URL,
			"https://www.cosmos.esa.int/web/hipparcos/catalogues"
		);
		assert!(HIPPARCOS_TITLE.contains("Hipparcos"));
		// ESA's required credit, its licence with a link, and that it rules out commercial use.
		assert!(HIPPARCOS_TEXT.contains("Credit: ESA."));
		assert!(HIPPARCOS_TEXT.contains("CC BY-NC 3.0 IGO"));
		assert!(HIPPARCOS_TEXT.contains("https://creativecommons.org/licenses/by-nc/3.0/igo/"));
		assert!(HIPPARCOS_TEXT.contains("not for commercial purposes"));
		assert!(HIPPARCOS_TEXT.contains("not affiliated with or endorsed by ESA"));
	}

	#[test]
	fn every_notice_carries_its_credit_and_full_licence() {
		for notice in NOTICES {
			assert!(!notice.credit.is_empty(), "{} has no credit", notice.name);
			assert!(
				notice.licence.len() > 500,
				"{}: licence text looks incomplete",
				notice.name
			);
		}
		let names: Vec<&str> = NOTICES.iter().map(|n| n.name).collect();
		for name in ["audacious-plugins", "GPUI", "Lucide", "Symphonia"] {
			assert!(
				names.iter().any(|n| n.contains(name)),
				"{name} is not credited"
			);
		}
		assert!(NOTICES[0].licence.contains("Copyright 2023 Michel Fleur"));
	}

	#[test]
	fn credits_sonora_for_the_flac_fix() {
		let symphonia = NOTICES
			.iter()
			.find(|n| n.name.contains("Symphonia"))
			.expect("Symphonia has a notice");
		assert!(symphonia.credit.contains("nolight132"));
		assert!(
			symphonia
				.credit
				.contains("https://github.com/sonorahq/Symphonia")
		);
		assert!(LICENCES_TEXT.contains("Sonora"));
	}

	#[test]
	fn licences_name_the_copied_work_and_link_to_the_notices() {
		assert!(LICENCES_TEXT.contains("Copyright 2023 Michel Fleur"));
		assert!(LICENCES_TEXT.contains("built-in themes"));
		// The summary names everything whose licence text "Show licence texts" lists.
		for name in [
			"Background Music",
			"GPUI",
			"Lucide",
			"libopus",
			"Symphonia",
			"mpris-server",
			"nucleo-matcher",
			"option-ext",
		] {
			assert!(
				LICENCES_TEXT.contains(name),
				"{name} is missing from the summary"
			);
		}
		assert!(LICENCES_URL.ends_with("/THIRD-PARTY-NOTICES.md"));
		assert!(CRATES_URL.ends_with("/THIRD-PARTY-CRATES.md"));
	}
}
