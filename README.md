# Audious <small><i>(ah-dee-OHS)</i></small>

A local hi-res music player for Linux, written in Rust, with an early, experimental [macOS build](#building-on-macos). Bit-perfect and exclusive output, a library, playlist tabs, GPU-drawn visualizers, a window that recolours itself to match each cover, and a keyboard layout where one hand on `W A S D` reaches everything.

<p align="center">
	<img src="assets/screenshots/audious-gui.png" alt="The Audious desktop player: one of its visualizers across the top, the library tree on the left, playlist tabs in the centre and the now-playing panel with release art and bit-perfect output details on the right" width="100%">
</p>

## Project status

- **Fully vibecoded.** Every line of this app was written by an AI coding agent ([Claude Code](https://claude.ai/code), [Qwen](https://qwen.ai)), steered by a human who describes what they want, tests the result and asks for changes. No code was hand-written. Read and use it with that in mind.
- **Active development.** Audious is a work in progress. Features are added and changed often, things may be rough or broken, and settings or file formats may change between versions. Bug reports and feedback are welcome.

## Features

**Playback**

- Bit-perfect output when the device and the source match; automatic resampling when they don't
- Exclusive mode (Linux): bypasses PipeWire and plays straight to the DAC, which switches to each file's sample rate
- FLAC, MP3, Ogg Vorbis, Opus, M4A and more

**Library and playlists**

- Fast library scan (incremental, parallel) and fuzzy search by artist, release and title
- Playlist tabs saved as M3U8 and restored between sessions
- Import M3U/M3U8, PLS, XSPF, ASX, WPL and Audacious `.audpl` playlists; export to the formats Audacious can save
- Bring over all your Audacious playlists and its music folder in one step (**File → Import Audacious Playlists and Library**)

**Desktop GUI**

- Wayland-native GPU-drawn window, library tree and a now-playing panel with release art
- Lyrics from the file's tags or a `.lrc` / `.txt` next to it; synced lyrics scroll along with the song (press `L`)
- Many music visualizers: scopes, spectrum analysers, ASCII art and more
- **Dynamic theme:** the whole window takes its colours from the playing track's cover, so a warm sleeve gives a warm player. New installs start in **Dynamic Dark**; the Dynamic visualizers follow the cover too
- Built-in Catppuccin, Dracula, Nightfox, Tokyo Night, One Dark and One Light themes, or [your own](#configuration-and-data)
- **Portrait mode:** a window taller than it is wide stacks visualizer, playlist and now-playing strip, so the playlist keeps its full width
- Fully keyboard-navigable, with no clashes with KDE Plasma's shortcuts ([Keyboard shortcuts](#keyboard-shortcuts))
- KDE Plasma media controls and media keys via MPRIS (Linux)
- Resumes where you left off

<p align="center">
	<img src="assets/screenshots/audious-gui-portrait.png" alt="Audious in a tall portrait window: a Dynamic visualizer tinted from the release cover across the top, the library strip, playlist tabs and the track list in the middle, and the now-playing strip with the release cover and bit-perfect output details along the bottom, above the seek bar" width="400">
</p>

**Terminal player**

- `audious devices` lists output devices and the formats they support
- `audious info file.flac` shows stream details and metadata
- `audious play file1.flac file2.mp3` plays files from the terminal

## Getting started

### Prerequisites

On Arch Linux:

```bash
sudo pacman -S --needed rustup pkgconf alsa-lib opus libxkbcommon-x11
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
- Optional: `kcolorchooser`, for the eyedropper in the visualizer colour settings.

On macOS, see [Building on macOS](#building-on-macos) instead.

### Build and run

```bash
git clone https://github.com/mnstr0/audious.git
cd audious
cargo build --release                                 # builds target/release/audious-gui and target/release/audious
cargo run --release --bin audious-gui                 # desktop player
cargo run --release --bin audious -- play song.flac   # terminal player
```

Exclusive output in the terminal player (in the GUI, use the status-bar button):

```bash
cargo run --release --bin audious -- play -x ~/Music/release.flac        # pick a card interactively
cargo run --release --bin audious -- play -x USB ~/Music/release.flac    # or name it (index, short id or name part)
```

### KDE Plasma integration

```bash
./scripts/install-desktop.sh            # install binary to ~/.local/bin, plus launcher entry and icon
./scripts/install-desktop.sh --remove   # uninstall
```

### GPU troubleshooting

There is no OpenGL fallback. With only a software Vulkan driver (`vulkan-swrast`) the app runs but warns that it may be slow.

```bash
RUST_LOG=info cargo run --release --bin audious-gui   # logs the GPU in use
ZED_DEVICE_ID=0x1234 cargo run --bin audious-gui      # force a specific GPU (PCI id)
```

### Building on macOS

The macOS version is **early and experimental**: it builds from source (no download yet) into a double-clickable `Audious.app`, and some Linux features are missing (see [What's different on macOS](#whats-different-on-macos)). These steps were worked out on an Apple Silicon Mac; run them in **Terminal**.

**1. Install Xcode from the Mac App Store** and open it once. The full Xcode is needed for its `metal` shader compiler; the Command Line Tools alone are not enough.

**2. Point the system at Xcode and finish its setup:**

```bash
xcode-select -p
# If that prints /Library/Developer/CommandLineTools, switch to the full Xcode:
sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer

xcodebuild -runFirstLaunch                      # Xcode's one-time setup; needed before the next line works
xcodebuild -downloadComponent MetalToolchain    # the Metal shader compiler, a separate download
```

Without the Metal toolchain the build stops with `cannot execute tool 'metal' due to missing Metal Toolchain`.

**3. Install [Homebrew](https://brew.sh), then CMake** (used to build libopus into the program, so the finished app doesn't need Homebrew):

```bash
brew install cmake
```

**4. Install Rust with rustup** (not `brew install rust`; two Rust installs fight over which `cargo` you get):

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # press Enter for the default install
. "$HOME/.cargo/env"                                               # or open a new Terminal window
```

**5. Get the code, build and run:**

```bash
git clone https://github.com/mnstr0/audious.git
cd audious
cargo build                         # the first build takes a while: it compiles GPUI from scratch
cargo run --bin audious-gui         # desktop player
```

To update later: `git pull`, then `cargo build` again. A few deprecation warnings from `vendor/xattr`, `block` and `proc-macro-error2` are expected and harmless.

**6. Make the app (optional)**, to start Audious from Launchpad, the Dock or Spotlight and open audio files from Finder (**Open With**, or drop them on the Dock icon):

```bash
./scripts/bundle-macos.sh                          # builds target/release/Audious.app
cp -R target/release/Audious.app /Applications/    # or drag it into Applications in Finder
```

Run the script again after `git pull` to update the app. To make it the default player, pick an audio file, **File → Get Info → Open with: Audious → Change All…**.

The app is signed "ad hoc", which is fine on the Mac that built it. Copied to another Mac, it is blocked the first time: try to open it, then press **Open Anyway** under **System Settings → Privacy & Security**. Or remove the quarantine mark in Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/Audious.app
```

#### Music folder permission

macOS protects some folders, such as the Apple Music library in `~/Music/Music`; until you allow it, the scan skips them and logs `Operation not permitted`. Allow Terminal (or Audious, for the app) under **System Settings → Privacy & Security → Media & Apple Music** (or **Files and Folders**), then restart Audious.

#### What's different on macOS

- **Shortcuts:** `Ctrl` is `⌘ Cmd`; jumping a word in text fields uses `⌥ Option`.
- **Sound** goes through Core Audio. Exclusive mode is Linux-only, so its controls are hidden.
- **No media keys or Control Center** "Now Playing" controls yet (they come from MPRIS on Linux).
- **Menus** are in the system menu bar. Mac menus can't show checkmarks or greyed-out entries, so on/off entries say what they will do ("Show Visualizer") and **Rescan Library** explains in a notification if a scan is already running. `F10` and `⌥ F` don't open menus.
- **Window:** macOS's own traffic-light buttons; full screen is the green button or **View → Enter Full Screen**.
- **Portrait mode:** move the now-playing strip with **Move Now Playing Top / Bottom** in the command palette (`F1`).
- **Opening files** from Finder works once you've made `Audious.app` (step 6); folders don't, so drag those onto the playlist.
- **Colour picker** is Apple's colour panel; **lyrics** use the New York serif font.

## Keyboard shortcuts

The player is built for the left hand resting on `W A S D`: every arrow key has a WASD twin, `Shift` turns a move into a player control and `Alt` moves things around.

| | `W` / `S` (`↑` / `↓`) | `A` / `D` (`←` / `→`) |
|---|---|---|
| **On its own** | Select the track above / below | Seek backward / forward 5 s |
| **`Shift`** | Volume up / down | Previous / next track |
| **`Alt`** | Move the selected tracks up / down | Focus the library / the playlist |

`Space` plays and pauses, `F1` opens the command palette, and `Shift + F1` lists every shortcut inside the app. The full list is also in [docs/SHORTCUTS.md](docs/SHORTCUTS.md).

## Configuration and data

| Location | Contents |
|---|---|
| `~/.config/audious/settings.json` | Music folders, theme, output device, window size, volume |
| `~/.config/audious/themes/` | Your own colour themes (optional; format in [`crates/audious-gui/assets/themes/README.md`](crates/audious-gui/assets/themes/README.md)) |
| `~/.local/share/audious/playlists/` | Playlists and session state |

On macOS, both folders are `~/Library/Application Support/audious/`, and the library cache is in `~/Library/Caches/audious/`. A corrupt settings file is saved as `settings.json.bad` so it can be recovered. Importing from Audacious only reads its files (in `~/.config/audacious/` on both systems); they are never changed.

## Development

A Cargo workspace of four crates:

| Crate | Purpose |
|---|---|
| `audious-core` | Decoding and playback engine: `cpal`, `alsa` (exclusive mode, Linux), `symphonia`, `rubato` |
| `audious-library` | Library scanning, tags, search, playlists, settings: `lofty`, `walkdir`, `nucleo-matcher`, `serde` |
| `audious-gui` | Desktop player on `gpui` (from Zed), with our own widget kit in `src/ui/`; `mpris-server` (Linux) |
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
- **Colour themes**, converted from their Zed versions: [Catppuccin](https://github.com/catppuccin/zed), [Dracula](https://github.com/dracula/zed), [Nightfox](https://github.com/cange/nightfox.zed), [Tokyo Night](https://github.com/ssaunderss/zed-tokyo-night) and Zed's own [One Dark and One Light](https://github.com/zed-industries/zed/tree/main/assets/themes/one).
- **[Lucide](https://lucide.dev)**: most of the icons.
- **[Natural Earth](https://www.naturalearthdata.com)**: public-domain map data behind the Earth visualizers (land, ice, deserts and city lights), thinned out by `scripts/gen-earth-land.py`.
- **[Symphonia](https://github.com/pdeljanov/Symphonia)**: audio decoding, with a small gapless-playback patch kept in [`vendor/`](vendor/README.md).

And takes inspiration from (only the ideas are borrowed; no code was copied):

- **[meltform](https://github.com/BDesBrisay/meltform)** by BDesBrisay: the Lava Lamp visualizers' movement, lettering and colouring.
- **[audacious-plugins](https://github.com/audacious-media-player/audacious-plugins/tree/master/src)** by John Lindgren, William Pitcock, Ariadne Conill, Thomas Lange, Johan Levin and the other Audacious, BMP and XMMS developers: where lyrics are looked for, playlist import and export, the Audacious import, the Blur Scope visualizers, Silence Removal and Extra Stereo (full credits in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)).
- **[CAVA](https://github.com/karlstav/cava)** by Karl Stavestrand: the Spectrum visualizer's bar movement, autosens and Monstercat smoothing.
- **The PlayStation 3's music visualizers** by Sony: the Lines, Ribbons, Canyon and Earth visualizers. No shaders, settings or images were copied either; every scene is drawn from scratch. PlayStation is a trademark of Sony Interactive Entertainment; Audious is not affiliated with or endorsed by Sony.

Thank you to everyone who builds and maintains them, and to the authors of the many Rust crates Audious is built from (see [Licence](#licence)).

## Licence

Licensed under either of the MIT licence ([`LICENSE-MIT`](LICENSE-MIT)) or the Apache Licence 2.0
([`LICENSE-APACHE`](LICENSE-APACHE)), at your option.

Work from other projects stays under its own licence:

| What | Licence | Where to find it |
|---|---|---|
| Background Music effect (from audacious-plugins), the built-in themes, GPUI, Lucide icons, libopus (built into the macOS app), and the patched crates in `vendor/` (xattr, Symphonia) | BSD-style, MIT, Apache-2.0, ISC, MPL-2.0 | [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), with the licence files next to each part ([themes](crates/audious-gui/assets/themes/README.md), [icons](crates/audious-gui/assets/icons/LICENSE-LUCIDE), [`vendor/`](vendor/README.md), [`crates/audious-gui/assets/licences/`](crates/audious-gui/assets/licences/)) |
| Every Rust crate Audious is built from | Mostly MIT or Apache-2.0 | [`THIRD-PARTY-CRATES.md`](THIRD-PARTY-CRATES.md), regenerated with `scripts/update-crate-licences.sh` after changing dependencies |

The app shows the same credits and licence texts under **About → About Audious…**. If you
share a build of Audious, include `THIRD-PARTY-NOTICES.md` and `THIRD-PARTY-CRATES.md` with it.
