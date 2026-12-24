# Audious <small><i>(ah-dee-OHS)</i></small>

A local hi-res music player for Linux, written in Rust, with early, experimental versions for [macOS](docs/MACOS.md) and [Windows](docs/WINDOWS.md). Bit-perfect and exclusive output, a library, playlist tabs, GPU-drawn visualizers, a window that recolors itself to match each cover, and a keyboard layout where one hand on `W A S D` reaches everything.

<p align="center">
	<img src="assets/screenshots/audious-gui.png" alt="The Audious desktop player: one of its visualizers across the top, the library tree on the left, playlist tabs in the centre and the now-playing panel with release art and bit-perfect output details on the right" width="100%">
</p>

## Project status

- **Fully vibecoded.** Every line of this app was written by an AI coding agent ([Claude Code](https://claude.ai/code), [Qwen](https://qwen.ai)), steered by a human who describes what they want, tests the result and asks for changes. No code was hand-written. Read and use it with that in mind.
- **Active development.** Audious is a work in progress. Features are added and changed often, things may be rough or broken, and settings or file formats may change between versions. Bug reports and feedback are welcome.

## Features

**Playback**

- Bit-perfect output when the device and the source match; automatic resampling when they don't
- Exclusive mode (Linux): bypasses PipeWire and plays straight to the DAC, which switches to each file's sample rate. Cards with several outputs (HDMI, digital) list each one. On macOS it keeps other apps off the device with Core Audio's hog mode (new, still being tested); on Windows it uses WASAPI's exclusive mode (not tried on a real computer yet)
- Shows what happens to the sound on its way out, including when PipeWire resamples it (Linux)
- If the DAC is unplugged, playback pauses; plug it back in and press play to carry on from the same place
- Lossless: FLAC, ALAC, WAV, AIFF, CAF, AU, WavPack, Monkey's Audio (APE, from version 3.93), True Audio (TTA) and Shorten
- Lossy: MP3 (and MP1/MP2), AAC, Ogg Vorbis, Opus, WavPack hybrid and ADX; also the audio in M4A/MP4 and MKA/MKV/WebM files

**Library and playlists**

- Fast library scan (incremental, parallel) and fuzzy search by artist, release and title
- Playlist tabs saved as M3U8 and restored between sessions
- Import M3U/M3U8, PLS, XSPF, ASX, WPL and Audacious `.audpl` playlists; export to the formats Audacious can save
- Bring over all your Audacious playlists and its music folder in one step (**File → Import Audacious Playlists and Library**)

**Desktop GUI**

- Wayland-native GPU-drawn window, library tree and a now-playing panel with release art
- Lyrics from the file's tags or a `.lrc` / `.txt` next to it; synced lyrics scroll along with the song (press `L`)
- Many music visualizers: scopes, spectrum analysers, ASCII art and more
- **Dynamic theme:** the whole window takes its colors from the playing track's cover, so a warm sleeve gives a warm player. New installs start in **Dynamic Dark**; the Dynamic visualizers follow the cover too
- Built-in Catppuccin, Dracula, Nightfox, Tokyo Night, One Dark and One Light themes, or [your own](#configuration-and-data)
- **Portrait mode:** a window taller than it is wide stacks visualizer, playlist and now-playing strip, so the playlist keeps its full width
- **Miniplayer:** a small square of release art; the track details, seek bar and buttons fade in when you move the mouse over it (`Ctrl+Shift+M`, or double-click the now-playing cover)
- Fully keyboard-navigable, with no clashes with KDE Plasma's shortcuts ([Keyboard shortcuts](#keyboard-shortcuts))
- KDE Plasma media controls and media keys via MPRIS (Linux); Windows' own media controls and media keys (not tried on a real computer yet)
- A desktop notification with the cover and Pause / Next buttons when the track changes (can be turned off; on macOS it needs `Audious.app`)
- Resumes where you left off

<p align="center">
	<img src="assets/screenshots/audious-gui-portrait.png" alt="Audious in a tall portrait window: a Dynamic visualizer tinted from the release cover across the top, playlist tabs and the track list with the library strip below them, and the now-playing strip with the release cover and bit-perfect output details along the bottom, above the seek bar" width="400">
</p>

**Terminal player**

- `audious devices` lists output devices and the formats they support
- `audious info file.flac` shows stream details and metadata
- `audious play file1.flac file2.mp3` plays files from the terminal

## Getting started

### Download

Ready-made downloads are on the [Releases](https://github.com/mnstr0/audious/releases) page:

- **Linux** (x86_64): an **AppImage** (`chmod +x`, then run it), a **.deb** for Debian and Ubuntu, and a **tar.gz** with both programs. They need a Vulkan driver and PipeWire's ALSA plugin (see below).
- **macOS** (Apple Silicon, experimental): a **.dmg** ([how to install it](docs/MACOS.md#the-quick-way-download-the-app)). On an Intel Mac, build from source ([Building on macOS](#building-on-macos)).
- **Windows** 10 and 11 (64-bit, experimental, from version 0.1.5 on): a **.zip** with both programs. Unpack it and start `audious-gui.exe` ([how to install it](docs/WINDOWS.md#the-quick-way-download-the-app)). It hasn't been tried on a real Windows computer yet, so please [report any problems](https://github.com/mnstr0/audious/issues).

### Prerequisites

On Arch Linux:

```bash
sudo pacman -S --needed rustup pkgconf alsa-lib opus libxkbcommon-x11 fontconfig
rustup default stable
```

On Fedora:

```bash
sudo dnf install rustup gcc pkgconf-pkg-config alsa-lib-devel opus-devel libxkbcommon-x11-devel fontconfig-devel freetype-devel
rustup-init                 # press Enter for the default install
. "$HOME/.cargo/env"        # or open a new terminal
```

You also need:

- **A Vulkan driver** (the GUI draws on the GPU): Arch `vulkan-radeon`, `vulkan-intel` or `nvidia-utils`; Fedora `mesa-vulkan-drivers` (preinstalled), or NVIDIA's driver from [RPM Fusion](https://rpmfusion.org/Howto/NVIDIA).
- **PipeWire's ALSA plugin**: `pipewire-alsa` on Arch (Fedora has it already).
- **A file-dialog portal**: `xdg-desktop-portal-kde` (KDE) or `xdg-desktop-portal-gnome` (GNOME).
- Optional: `kcolorchooser`, for the eyedropper in the visualizer color settings.
- Optional: `rtkit` (RealtimeKit), so Audious's audio threads run before other work and a busy computer can't make playback stutter. Without it, playback works as before. If you install it while logged in, log out and back in (or run `systemctl --user restart xdg-desktop-portal`) before playing music: until then the desktop portal still reports rtkit's limits as zero, and the system stops any program playing through PipeWire, Audious included, a moment after playback starts.

On macOS, see [Building on macOS](#building-on-macos) instead; on Windows, [Building on Windows](#building-on-windows).

### Build and run

```bash
git clone https://github.com/mnstr0/audious.git
cd audious
cargo build --release                                 # builds target/release/audious-gui and target/release/audious
cargo run --release --bin audious-gui                 # desktop player
cargo run --release --bin audious -- play song.flac   # terminal player
```

Exclusive output in the terminal player (Linux; in the GUI, use the status-bar button). Name the sound card by its index, short id or part of its name, as listed in `/proc/asound/cards`. For a card with several outputs, add the output's number from `/proc/asound/pcm`:

```bash
cat /proc/asound/cards /proc/asound/pcm                                 # list sound cards and their outputs
cargo run --release --bin audious -- play -x USB ~/Music/release.flac   # play exclusively to the card with "USB" in its id
cargo run --release --bin audious -- play -x NVidia,3 ~/Music/release.flac   # output 3 (HDMI) of the card "NVidia"
```

### KDE Plasma integration

```bash
./scripts/install-desktop.sh            # install binary to ~/.local/bin, plus launcher entry and icon
./scripts/install-desktop.sh --remove   # uninstall
```

### GPU troubleshooting

Without Vulkan, the app falls back to OpenGL. With only a software Vulkan driver (`vulkan-swrast`) the app runs but warns that it may be slow.

```bash
RUST_LOG=info cargo run --release --bin audious-gui   # logs the GPU in use
GPUI_DEVICE_ID=0x1234 cargo run --bin audious-gui     # force a specific GPU (PCI id)
```

### Building on macOS

The macOS version is **early and experimental**. Apple Silicon Macs can use the `.dmg` from [Releases](https://github.com/mnstr0/audious/releases) (from version 0.1.2 on). Otherwise, build it from source on macOS 11 or newer (worked out on Apple Silicon), then optionally turn it into a double-clickable `Audious.app`. In outline:

1. Install the full **Xcode** and its Metal toolchain (the Command Line Tools alone aren't enough).
2. Install **CMake** with [Homebrew](https://brew.sh) and **Rust** with rustup.
3. `git clone` this repository, `cargo build`, then `cargo run --bin audious-gui`.
4. Optionally run `./scripts/bundle-macos.sh` to make `Audious.app` for Launchpad, the Dock and Finder.

**Follow the full guide, [docs/MACOS.md](docs/MACOS.md)**, for the exact commands, a check after each step, the folder permissions macOS asks for, updating, uninstalling, troubleshooting, and [what's different on macOS](docs/MACOS.md#whats-different-on-macos) (in short: `⌘` instead of `Ctrl`, the system menu bar, Core Audio, with an exclusive mode that is new and still being tested, and no media keys yet).

### Building on Windows

The Windows version is **new and experimental**. It builds and passes its tests on GitHub's Windows machines, but nobody has tried the player on a real Windows computer yet: how the window looks, sound, exclusive output, media keys and track notifications are all unconfirmed. Most people can use the `.zip` from [Releases](https://github.com/mnstr0/audious/releases). **[docs/WINDOWS.md](docs/WINDOWS.md)** explains how to install it, how to build it yourself and [what's different on Windows](docs/WINDOWS.md#whats-different-on-windows).

## Keyboard shortcuts

The player is built for the left hand resting on `W A S D`: every arrow key has a WASD twin, `Shift` turns a move into a player control, `Alt` moves the keyboard around the window and `Alt + Shift` moves tracks.

| | `W` / `S` (`↑` / `↓`) | `A` / `D` (`←` / `→`) |
|---|---|---|
| **On its own** | Select the track above / below | Seek backward / forward 5 s |
| **`Shift`** | Volume up / down | Previous / next track |
| **`Alt`** | Focus the playlist tabs / back to the tracks | Focus the side panel (library or playlists) / the playlist |
| **`Alt + Shift`** | Move the selected tracks up / down | |

`Space` plays and pauses, `F1` opens the command palette, and `Shift + F1` lists every shortcut inside the app. The full list is also in [docs/SHORTCUTS.md](docs/SHORTCUTS.md).

## Configuration and data

| Location | Contents |
|---|---|
| `~/.config/audious/settings.json` | Music folders, theme, output device, window size, volume |
| `~/.config/audious/themes/` | Your own color themes (optional; format in [`crates/audious-gui/assets/themes/README.md`](crates/audious-gui/assets/themes/README.md)) |
| `~/.local/share/audious/` | Playlists and session state (in `playlists/`), play history, measured ReplayGain values |
| `~/.cache/audious/` | Library cache (rebuilt by a rescan if deleted) |

On macOS, the first two are both `~/Library/Application Support/audious/`, and the library cache is in `~/Library/Caches/audious/`. For Windows, see [docs/WINDOWS.md](docs/WINDOWS.md#whats-different-on-windows). A corrupt settings file is saved as `settings.json.bad` so it can be recovered. Importing from Audacious only reads its files (in `~/.config/audacious/` on Linux and macOS); they are never changed.

## Development

A Cargo workspace of four crates:

| Crate | Purpose |
|---|---|
| `audious-core` | Decoding and playback engine: `cpal`, `symphonia`, `rubato`, `opusic-sys` (libopus), `alsa` and `zbus` (exclusive mode, Linux), `objc2-core-audio` (exclusive mode, macOS) |
| `audious-library` | Library scanning, tags, search, playlists, playlist import and export, settings: `lofty`, `walkdir`, `nucleo-matcher`, `serde` |
| `audious-gui` | Desktop player on `gpui` (from Zed), with our own widget kit in `src/ui/`; `mpris-server` (Linux), `objc2-user-notifications` (macOS) |
| `audious-cli` | Terminal player: `clap` |

A few third-party crates are patched locally in [`vendor/`](vendor/README.md). Before sending a change:

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

## Acknowledgements

Audious would not be possible without these free and open source projects:

- **[Audacious](https://github.com/audacious-media-player/audacious)**, the lightweight audio player whose playlist-first design, audio engine conventions and playlist UI shaped this app.
- **[Zed](https://github.com/zed-industries/zed)**, the code editor. Audious is built on its GPU-accelerated UI framework, GPUI, and borrows its multi-pane layout and command palette.

It also includes work from:

- **[audacious-plugins](https://github.com/audacious-media-player/audacious-plugins)**: the Background Music effect is a port of Michel Fleur's plugin.
- **Color themes**, converted from their Zed versions: [Catppuccin](https://github.com/catppuccin/zed), [Dracula](https://github.com/dracula/zed), [Nightfox](https://github.com/cange/nightfox.zed), [Tokyo Night](https://github.com/ssaunderss/zed-tokyo-night) and Zed's own [One Dark and One Light](https://github.com/zed-industries/zed/tree/main/assets/themes/one).
- **[Lucide](https://lucide.dev)**: most of the icons.
- **[Natural Earth](https://www.naturalearthdata.com)**: public-domain map data behind the Earth visualizers (land, ice and shallow seas), thinned out by `scripts/gen-earth-land.py`.
- **[ETOPO 2022](https://doi.org/10.25921/fd45-gt74)** (NOAA National Centers for Environmental Information): the heights of the land, the snow on the highest peaks, the slopes of the ice sheets and the depths of the sea in the Earth visualizers, traced into outlines by `scripts/gen-earth-land.py` and averaged into squares by `scripts/gen-earth-ice.py`.
- **[Blue Marble: Next Generation](https://science.nasa.gov/earth/earth-observatory/blue-marble-next-generation/)** (NASA Earth Observatory images by Reto Stöckli, NASA's Goddard Space Flight Center): the deserts and dry grasslands in the Earth visualizers, traced from its colors by `scripts/gen-earth-land.py`.
- **[Black Marble 2016](https://earthobservatory.nasa.gov/features/NightLights)** (NASA Earth Observatory images by Joshua Stevens, using Suomi NPP VIIRS data from Miguel Román, NASA's Goddard Space Flight Center): the lights on the night side of the Earth visualizers, averaged into squares by `scripts/gen-earth-lights.py`.
- **[CGI Moon Kit](https://svs.gsfc.nasa.gov/4720)** (NASA's Scientific Visualization Studio: Ernie Wright, USRA; Noah Petro, NASA/GSFC; color map from the LROC team's Hapke Normalized WAC Mosaic, Arizona State University): the real face of the Moon in the Earth visualizers, its dark seas and bright highlands, averaged into a grid by `scripts/gen-earth-moon.py`.
- **[Hipparcos Catalogue](https://www.cosmos.esa.int/web/hipparcos/catalogues)** (Credit: ESA): the real stars in the Earth visualizers, in their real places, brightness and colours, taken by `scripts/gen-earth-stars.py`.
- **[Approximate Positions of the Planets](https://ssd.jpl.nasa.gov/planets/approx_pos.html)** (E. M. Standish and J. G. Williams, NASA's Jet Propulsion Laboratory): where the planets are in the Earth visualizers' sky. How bright they look follows [A. Mallama and J. L. Hilton (2018)](https://doi.org/10.1016/j.ascom.2018.08.002), and both were checked against JPL's [Horizons system](https://ssd.jpl.nasa.gov/horizons/).
- **[Symphonia](https://github.com/pdeljanov/Symphonia)**: audio decoding, with small patches for gapless playback and 32-bit FLAC kept in [`vendor/`](vendor/README.md).
- **[Sonora](https://github.com/sonorahq/sonora)**: the 32-bit FLAC patch, written by nolight132 for [Sonora's copy of Symphonia](https://github.com/sonorahq/Symphonia) (MPL-2.0, like Symphonia itself).

And takes inspiration from (only the ideas are borrowed; no code was copied):

- **[meltform](https://github.com/BDesBrisay/meltform)** by BDesBrisay: the Lava Lamp visualizers' movement, lettering and coloring.
- **[audacious-plugins](https://github.com/audacious-media-player/audacious-plugins/tree/master/src)** by John Lindgren, William Pitcock, Ariadne Conill, Thomas Lange, Johan Levin, Maximilian Bogner, Jean-Alexandre Anglès d'Auriac and the other Audacious, BMP and XMMS developers: where lyrics are looked for, playlist import and export, the Audacious import, the Blur Scope visualizers, Silence Removal, Extra Stereo, which less common file formats to play (WavPack, Monkey's Audio, True Audio, Shorten, AU and ADX, read by Audious's own decoders) and the track notifications on Linux (full credits in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)).
- **[CAVA](https://github.com/karlstav/cava)** by Karl Stavestrand: the Spectrum visualizer's bar movement, autosens and Monstercat smoothing.
- **[Sonora](https://github.com/sonorahq/sonora)** by the Sonora contributors: recovering when the sound card is unplugged, choosing any output of a sound card, showing when PipeWire resamples, a sharper resampling filter, gliding volume and equalizer changes (extended here to mono, extra stereo and ReplayGain), an automatic equalizer preamp, a limiter that sees loud peaks coming, playing MP3s whose header says they are empty, slowing the visualizers down in the background and the build settings for smaller downloads. (Its 32-bit FLAC patch, listed above, is copied code.)
- **The PlayStation 3's music visualizers and menu background wave** by Sony: the Lines, Ribbons, Canyon, Classic Canyon and Earth visualizers. No shaders, settings or images were copied either; every scene is drawn from scratch. PlayStation is a trademark of Sony Interactive Entertainment; Audious is not affiliated with or endorsed by Sony.

Thank you to everyone who builds and maintains them, and to the authors of the many Rust crates Audious is built from (see [Licence](#licence)).

## Licence

Licensed under the Apache Licence 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE)). If you share
Audious or a fork of it, keep the [`NOTICE`](NOTICE) file with it, as the licence requires.

**Forks:** you're welcome to fork Audious, but please give your fork a different name and logo,
and don't present it as the official Audious or as made or endorsed by its author. The
licence covers the code, not the name (section 6 of the Apache Licence). Saying your project
is "based on Audious", with a link back here, is fine and appreciated.

Work from other projects stays under its own licence:

| What | Licence | Where to find it |
|---|---|---|
| Background Music effect (from audacious-plugins), the built-in themes, GPUI, Lucide icons, libopus (built into the macOS and Windows programs), and the patched crates in `vendor/` (GPUI's renderers, and Symphonia with a fix from [Sonora](https://github.com/sonorahq/sonora)) | BSD-style, MIT, Apache-2.0, ISC, MPL-2.0 | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the licence files next to each part ([themes](crates/audious-gui/assets/themes/README.md), [icons](crates/audious-gui/assets/icons/LICENSE-LUCIDE), [`vendor/`](vendor/README.md), [`crates/audious-gui/assets/licences/`](crates/audious-gui/assets/licences/)) |
| Map data for the Earth visualizers, from [Natural Earth](https://www.naturalearthdata.com) | Public domain (no licence terms; credited as a courtesy) | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the files it comes from |
| Heights and depths for the Earth visualizers, from NOAA's [ETOPO 2022](https://doi.org/10.25921/fd45-gt74) | Free to use and redistribute, no warranty (NOAA's terms; citation requested) | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the citation and terms in full |
| Dry land for the Earth visualizers (in `earth_land.rs`), from NASA's [Blue Marble: Next Generation](https://science.nasa.gov/earth/earth-observatory/blue-marble-next-generation/) | Not subject to copyright in the US and free to use, including commercially, without implying NASA's endorsement (NASA's media guidelines; credit asked) | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the credit line and the changes made |
| Night lights for the Earth visualizers (`earth_lights.rs`), from NASA's [Black Marble 2016](https://earthobservatory.nasa.gov/features/NightLights) | Not subject to copyright in the US and free to use, including commercially, without implying NASA's endorsement (NASA's media guidelines; credit asked) | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the credit line and the changes made |
| The Moon's face for the Earth visualizers (`earth_moon.rs`), from NASA's [CGI Moon Kit](https://svs.gsfc.nasa.gov/4720) (Scientific Visualization Studio) | Not subject to copyright in the US and free to use, including commercially, without implying NASA's endorsement (NASA's media guidelines; credit asked) | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the credit line and the changes made |
| Stars for the Earth visualizers (`earth_stars.rs`), from ESA's [Hipparcos Catalogue](https://www.cosmos.esa.int/web/hipparcos/catalogues) | [CC BY-NC 3.0 IGO](https://creativecommons.org/licenses/by-nc/3.0/igo/): free to use and share, **not for commercial use** (Credit: ESA). Commercial distributors must remove or replace this file | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the source and the changes made |
| Planet formulas and orbit figures for the Earth visualizers (`earth_planets.rs`), from JPL's [Approximate Positions of the Planets](https://ssd.jpl.nasa.gov/planets/approx_pos.html) and [Mallama and Hilton (2018)](https://doi.org/10.1016/j.ascom.2018.08.002) | No licence stated; only formulas and published figures are used, not text or code (credited as a courtesy) | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the sources in full |
| Every Rust crate Audious is built from | Mostly MIT or Apache-2.0 | [`THIRD-PARTY-CRATES.md`](THIRD-PARTY-CRATES.md), regenerated with `scripts/update-crate-licences.sh` after changing dependencies |

The app shows the same credits and licence texts under **Help → About Audious…** (on macOS,
**Audious → About Audious**). If you
share a build of Audious, include `THIRD-PARTY-NOTICES.md` and `THIRD-PARTY-CRATES.md` with it.
