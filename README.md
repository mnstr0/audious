# Audious <small><i>(ah-dee-OHS)</i></small>

A local hi-res music player for Linux (with an early, experimental macOS build; see [Building on macOS](#building-on-macos)), written in Rust. It offers bit-perfect output, an exclusive mode for direct DAC access, a library scanner, playlist management, a range of GPU-drawn music visualizers, a window that recolours itself to match each release's cover ([Dynamic theme](#dynamic-theme)) and a Wayland-native desktop GUI that is fully navigable from the keyboard: one hand on `W A S D` reaches playback, the library, the menus and the settings.

<p align="center">
	<img src="assets/screenshots/audious-gui.png" alt="The Audious desktop player: one of its visualizers across the top, the library tree on the left, playlist tabs in the centre and the now-playing panel with release art and bit-perfect output details on the right" width="100%">
</p>

## Project status

- **Fully vibecoded.** Every line of this app was written by an AI coding agent ([Claude Code](https://claude.ai/code), [Qwen](https://qwen.ai)), steered by a human who describes what they want, tests the result and asks for changes. No code was hand-written. Read and use it with that in mind.
- **Active development.** Audious is a work in progress. Features are added and changed often, things may be rough or broken, and settings or file formats may change between versions. Bug reports and feedback are welcome.

## Features

**Playback**

- Bit-perfect output when the device and the source match (no resampling, no loss of precision)
- Exclusive mode (Linux): bypasses PipeWire and plays straight to an ALSA hardware device (`hw:`), so the DAC switches its clock to each file's sample rate. The previous state is restored when playback ends.
- Automatic resampling (`rubato`) when the device can't natively play the source format
- FLAC, MP3, Ogg Vorbis, Opus, M4A and other formats supported by `symphonia`

**Library**

- Recursive folder scanning with incremental updates (unchanged files reuse their cached tags)
- Parallel tag and cover-art reading (`lofty`)
- Fast search by artist, release and title (`nucleo-matcher`)

**Playlists**

- Multiple playlist tabs, restored between sessions
- Saved as M3U8 (extended M3U), so other players can read them
- Import playlists from other players (**File → Import Playlist…**, or drop the file on the playlist): M3U/M3U8, PLS, XSPF, ASX (the XML version and the older `[Reference]` one) and WPL, plus Audacious's `.audpl`. Each becomes a new tab. The format is recognised from the file's contents, so a misnamed file still works; files from Windows (`C:\Music\…` paths, Windows-1252 or UTF-16 text) work too. Tracks that aren't where the playlist says are looked for in your library by the end of their path (`…/Release/01 Song.flac`), and a notification says how many tracks were imported, found in the library, missing or skipped (internet streams can't be added yet). A notification stays on screen while it works
- Export a playlist for other players (**File → Export Playlist…**): the current tab is saved in the format of the extension you type (`.m3u8`, `.m3u`, `.pls`, `.xspf`, `.asx` or `.audpl`, the formats Audacious can save; `.m3u8` if you leave it out), with titles, artists and lengths from your library. M3U and PLS store tracks inside the playlist's folder by relative path, so the playlist keeps working if the whole folder moves
- Export every open tab at once (**File → Export All Playlists…**): pick a folder and each tab is saved there as `<tab name>.m3u8`. Only your playlist tabs are exported, not the library; empty tabs are skipped, and existing files are never replaced (a second `Mix` becomes `Mix (2).m3u8`)
- Import everything from Audacious (**File → Import Audacious Playlists and Library**): its saved playlists open as tabs in Audacious's tab order, and the music folder of its Search Tool becomes one of your music folders, unless it's in your library already. Audacious's "Library" playlist is left out, since the library panel shows the same tracks (only the English name is recognised). Playlists already open with the same tracks aren't added twice

**Desktop GUI**

- GPUI window, Wayland-native, with client-side decorations
- Library tree (artist, release, tracks) and a now-playing panel with release art
- Lyrics: when a track has them, click its cover in the now-playing panel (or press `L`) to read them in its place, over a blurred copy of the cover, in the serif version of your desktop's font. They come from the file's tags (`LYRICS` / `USLT`) or a `Song.lrc` / `Song.txt` next to `Song.flac`. Synced (timestamped) `.lrc` lyrics highlight the line being sung and scroll along with the song
- A wide range of music visualizers, all drawn on the GPU: scopes, spectrum analysers, ASCII art and more, many of them able to take their colours from the playing track's release art
- Playlist tabs with drag-to-reorder, find and search
- Theming: built-in Catppuccin, Dracula, Nightfox, Tokyo Night, One Dark and One Light themes, plus the cover-coloured [Dynamic themes](#dynamic-theme) (Dynamic Dark is the default), plus your own theme files in `~/.config/audious/themes/` (format: [`crates/audious-gui/assets/themes/README.md`](crates/audious-gui/assets/themes/README.md))
- Fully keyboard-navigable: every arrow key has a `W A S D` twin, the menus and popups (Settings, Effects, Equalizer) work from the keyboard, and no shortcut clashes with KDE Plasma's own ([Keyboard shortcuts](#keyboard-shortcuts-gui))
- MPRIS integration for KDE Plasma media controls and keyboard media keys (Linux)
- Resumes where you left off

**Terminal player**

- `audious devices` lists output devices and the formats they support
- `audious info file.flac` shows stream details and metadata
- `audious play file1.flac file2.mp3` plays files from the terminal
  - While playing: `p` / `space` (pause), `n` (next), `b` (back), `s <sec>` (seek), `v <0-1>` (volume), `q` (quit)

## Dynamic theme

Every release repaints the player. With the Dynamic theme, Audious takes its colours from the playing track's cover art, so the whole window changes to match each record as it starts: a warm sleeve gives a warm player, a cold one a cold one.

- **Background:** the cover's most common colour, toned down so it doesn't shout.
- **Text:** a quieter colour from the same cover, picked so it always reads clearly on that background.
- **Accent:** the cover's boldest other colour, for the playing track, the seek bar and the selected tab.
- **Status colours:** the green and orange of the signal-path display (bit-perfect, or altered by ReplayGain or an effect) are tinted from the cover too, so they fit in without losing their meaning.
- **Three tones:** **Dynamic** follows the cover's own brightness, **Dynamic Dark** always uses a deep shade of it and **Dynamic Light** a pale tint.
- **No cover?** Dynamic looks like One Dark (Dynamic Light like One Light) until a track with art plays.

For the full effect, pair it with one of the Dynamic visualizers (Dynamic Blur Scope, Dynamic Lava Lamp, Dynamic Spectrum, Dynamic Lines, Dynamic Ribbons, Dynamic Canyon or Dynamic Earth), which take their colours from the same cover. A new install starts in **Dynamic Dark** (One Dark's colours until the first track with a cover plays); to switch to another tone or theme, pick it under **View → Select Theme…** or **Settings → Appearance → Theme**.

<!-- Screenshots to add: the same window recoloured by two or three different covers. -->

## Portrait mode

Turn the monitor on its side and Audious rearranges itself. Any window taller than it is wide (or narrower than 600 pixels) gets a stacked layout instead of side panels, so the playlist keeps its full width.

<p align="center">
	<img src="assets/screenshots/audious-gui-portrait.png" alt="Audious in a tall portrait window: a Dynamic visualizer tinted from the release cover across the top, the library strip, playlist tabs and the track list in the middle, and the now-playing strip with the release cover and bit-perfect output details along the bottom, above the seek bar" width="400">
</p>

- **Stacked panels:** the visualizer runs across the top, the playlist fills the middle and Now Playing becomes a strip with the cover beside the track details.
- **Now Playing at the top or bottom:** the strip starts at the top; **View → Now Playing at Bottom** moves it down to sit just above the seek bar, as in the screenshot. On macOS, where that menu entry isn't shown, use **Move Now Playing Top / Bottom** in the command palette (`F1`).
- **Library on demand:** the library opens as a strip above the playlist rather than a side panel.
- **Resizable:** drag the edges of the visualizer, the library strip and the now-playing strip to share out the height; the sizes are remembered.

## Getting started

### Prerequisites

On Arch Linux:

```bash
sudo pacman -S --needed rustup pkgconf alsa-lib opus libxkbcommon-x11
rustup default stable
```

The GUI draws on the GPU through Vulkan, so you also need a Vulkan driver for your graphics card: `vulkan-radeon`, `vulkan-intel` or `nvidia-utils`. For sound through PipeWire, install `pipewire-alsa`. The file dialog needs `xdg-desktop-portal-kde`. The eyedropper button for the Blur Scope colour (Settings → Customization → Visualizer) opens KDE's colour picker, from `kcolorchooser` (optional).

On Fedora:

```bash
sudo dnf install rustup gcc pkgconf-pkg-config alsa-lib-devel opus-devel libxkbcommon-x11-devel fontconfig-devel freetype-devel
rustup-init                 # press Enter for the default install
. "$HOME/.cargo/env"        # or open a new terminal
```

Fedora's `rustup` package only installs the installer; `rustup-init` then sets up Rust in your home folder. The `-devel` packages provide the files the build needs to link against the system's sound, Opus, keyboard and font libraries.

For Vulkan, AMD and Intel graphics use `mesa-vulkan-drivers` (installed by default on Fedora Workstation and the KDE edition); NVIDIA needs the proprietary driver from [RPM Fusion](https://rpmfusion.org/Howto/NVIDIA). Fedora already plays sound through PipeWire, including `pipewire-alsa`. The file dialog needs `xdg-desktop-portal-kde` on KDE Plasma or `xdg-desktop-portal-gnome` on GNOME (both installed with their desktops). For the Blur Scope eyedropper, install `kcolorchooser` (optional).

On macOS, see [Building on macOS](#building-on-macos) instead.

### Build

```bash
git clone https://github.com/mnstr0/audious.git
cd audious
cargo build --release
```

This produces two programs:

| Program | What it is |
|---|---|
| `target/release/audious-gui` | The desktop player |
| `target/release/audious` | The terminal player |

### Run

```bash
cargo run --release --bin audious-gui                 # desktop player
cargo run --release --bin audious -- play song.flac   # terminal player
cargo run --release --bin audious -- devices          # list output devices
```

### Exclusive mode (terminal)

```bash
cargo run --release --bin audious -- play -x ~/Music/release.flac        # pick a card interactively
cargo run --release --bin audious -- play -x USB ~/Music/release.flac    # or name it (index, short id or name part)
```

This suspends PipeWire's sink for that card (or switches the card's profile off) so the DAC receives raw samples. The previous state is restored when the player exits. In the GUI, the status bar button switches between shared and exclusive output.

### KDE Plasma integration

```bash
./scripts/install-desktop.sh            # install binary, launcher entry and icon
./scripts/install-desktop.sh --remove   # uninstall
```

This puts `audious-gui` in `~/.local/bin` and adds an app-menu launcher with its icon. While running, the player registers with MPRIS, so the Plasma media widget, the lock screen and your media keys control it. You can also drag files or folders onto the playlist, or press `Ctrl + O`.

### GPU rendering

There is no OpenGL fallback. With only a software Vulkan driver (`vulkan-swrast`) the app still runs, but shows a warning and may be slow.

```bash
RUST_LOG=info cargo run --release --bin audious-gui   # logs the GPU in use
ZED_DEVICE_ID=0x1234 cargo run --bin audious-gui      # force a specific GPU (PCI id)
```

On macOS the GUI draws through Metal instead of Vulkan; nothing extra is needed.

### Building on macOS

The macOS version is **early and experimental**. It builds from source into a double-clickable `Audious.app` (there's no ready-made download yet), and some Linux features are missing (see [What's different on macOS](#whats-different-on-macos)).

These steps were worked out on an Apple Silicon Mac. Run them in **Terminal** (Applications → Utilities → Terminal).

**1. Install Xcode from the Mac App Store** (free, several GB) and open it once so it finishes setting up. GPUI, the GUI framework, compiles its graphics shaders with Apple's `metal` tool, which only comes with the full Xcode: the smaller Command Line Tools (`xcode-select --install`) are not enough.

**2. Point the system at Xcode and finish its setup:**

```bash
xcode-select -p
# If that prints /Library/Developer/CommandLineTools, switch to the full Xcode:
sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer

xcodebuild -runFirstLaunch                      # Xcode's one-time setup; needed before the next line works
xcodebuild -downloadComponent MetalToolchain    # the Metal shader compiler, a separate download
```

Without the Metal toolchain the build stops with `cannot execute tool 'metal' due to missing Metal Toolchain`.

**3. Install [Homebrew](https://brew.sh), then CMake.** The build uses it to compile libopus (the Opus decoder), which goes inside the program, so the finished app doesn't need Homebrew:

```bash
brew install cmake
```

**4. Install Rust with rustup** (not `brew install rust`; two Rust installs fight over which `cargo` you get):

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # press Enter for the default install
. "$HOME/.cargo/env"                                               # or open a new Terminal window
rustc --version                                                    # check it worked
```

**5. Get the code, build and run:**

```bash
git clone https://github.com/mnstr0/audious.git
cd audious
cargo build                         # the first build takes a while: it compiles GPUI from scratch
cargo run --bin audious-gui         # desktop player
cargo run --bin audious -- play ~/Music/song.flac   # terminal player
```

To update later: `git pull`, then `cargo build` again.

**6. Make the app (optional).** This builds an optimised `Audious.app` with its icon, so you can start Audious from Launchpad, the Dock or Spotlight, and open audio files from Finder:

```bash
./scripts/bundle-macos.sh                          # builds target/release/Audious.app
cp -R target/release/Audious.app /Applications/    # or drag it into Applications in Finder
```

Run the script again after `git pull` to update the app. Audious then appears in Finder's **Open With** menu for audio files, and you can drop files on its Dock icon; they replace the **Now Playing** playlist and start playing. It doesn't make itself the default player: to use it for double-clicks, pick a file, **File → Get Info → Open with: Audious → Change All…**.

The app is signed "ad hoc" (without an Apple developer account), which is fine on the Mac that built it. Downloaded or copied to another Mac, it is blocked the first time ("Apple could not verify…"). Try to open it once and close the warning, then go to **System Settings → Privacy & Security**, scroll down to the message about Audious and press **Open Anyway**; after that it opens normally. (The older trick of right-clicking the app and choosing **Open** no longer works from macOS 15 Sequoia on.) Or, in Terminal, remove the "downloaded from the internet" mark:

```bash
xattr -dr com.apple.quarantine /Applications/Audious.app
```

If you followed older versions of these steps, you may have an `export OPUS_LIB_DIR=...` line in `~/.zshrc` and Homebrew's `opus` installed. Neither is needed any more; the build ignores them, and you can remove them.

**Warnings you can ignore.** The build prints five `use of deprecated type alias 'libc::uint32_t'` warnings from `vendor/xattr` (a third-party crate kept here with a small fix) and a note that `block` and `proc-macro-error2` "contain code that will be rejected by a future version of Rust" (both come with GPUI). None of them stop the build.

#### Music folder permission

macOS protects some folders, including the Apple Music library in `~/Music/Music`. Until you allow it, the library scan skips that folder and logs `Operation not permitted`. When you run Audious from Terminal, macOS asks on behalf of **Terminal**; when you run `Audious.app`, it asks for Audious. Allow it under **System Settings → Privacy & Security → Media & Apple Music** (on some macOS versions, **Files and Folders**), then restart Audious. Music kept in other folders or on external drives isn't affected; add those in Settings.

#### What's different on macOS

- **Shortcuts:** `Ctrl` in the [Keyboard shortcuts](#keyboard-shortcuts-gui) tables is `⌘ Cmd` on a Mac (`⌘ O` opens files, `⌘ Q` quits). In text fields, jumping a word at a time uses `⌥ Option`, as in other Mac apps.
- **Sound** goes through Core Audio. Exclusive (bit-perfect) mode is Linux-only, so its menu entries, shortcuts, settings and status-bar button are hidden.
- **No media keys or Control Center** "Now Playing" controls yet (MPRIS, which provides them on Linux, doesn't exist on macOS).
- **Menus** are in the menu bar at the top of the screen, as in other Mac apps: About, Settings and Quit under **Audious**, and the playlist (tab) commands under **File**. Mac menus can't show checkmarks, so on/off entries say what they will do ("Hide Visualizer" / "Show Visualizer", "Turn Shuffle On"). They can't be greyed out either: **Rescan Library** stays in the menu while a library or ReplayGain scan runs, and choosing it shows a notification saying which scan is in progress. `F10` and `⌥ F` don't open menus on a Mac (`⌥ F` types `ƒ`, as usual).
- **Window:** macOS's own close, minimise and full-screen buttons (the "traffic lights") replace Audious's window buttons; full screen is the green button or **View → Enter Full Screen**.
- **Opening files:** from Finder (Open With, or dropping files on the Dock icon) once you've made `Audious.app` (step 6). Folders don't open that way; drag them onto the playlist instead.
- **Importing from Audacious** looks in `~/.config/audacious/` on a Mac too, as Audacious keeps its playlists and settings there on every system (not in `~/Library`).
- **Colour picker:** the eyedropper button for the Blur Scope colour (Settings → Customization → Visualizer) opens Apple's standard colour panel instead of KDE's colour picker.
- **Lyrics** use New York, the serif sister of the Mac's system font (or Georgia if New York can't be found), instead of the serif version of a Linux desktop's font.
- **Settings and playlists** are kept in `~/Library/Application Support/audious/` and the library cache in `~/Library/Caches/audious/` (see [Configuration and data](#configuration-and-data)).

## Keyboard shortcuts (GUI)

The player is built to be used with the left hand resting on `W A S D`, with `Shift`, `Ctrl` and `Alt` under the little finger and thumb.

- **Every arrow key has a WASD twin** that does the same thing: `W` = `↑`, `A` = `←`, `S` = `↓`, `D` = `→`.
- **Modifiers mean the same thing everywhere.** On its own a key moves, `Shift` turns it into a player control, `Alt` moves things around.
- **No clashes with KDE Plasma.** Nothing uses `Meta` or `Ctrl + Alt`, or any other shortcut Plasma sets up out of the box, and a test keeps it that way.

Help → View Keybinds… (`Shift + F1`) shows the full list inside the app.

On macOS, read `Ctrl` in these tables as `⌘ Cmd` (see [What's different on macOS](#whats-different-on-macos)).

### The WASD grid

| | `W` / `S` (`↑` / `↓`) | `A` / `D` (`←` / `→`) |
|---|---|---|
| **On its own** | Select the track above / below | Seek backward / forward 5 s |
| **`Shift`** | Volume up / down | Previous / next track |
| **`Alt`** | Move the selected tracks up / down | Focus the library / the playlist |

### Playback

| Shortcut | Action |
|---|---|
| `Space` | Play / pause |
| `Shift + Space` | Stop |
| `V` | Mute / unmute |
| `R` | Repeat: off, playlist, track |
| `Shift + R` | Shuffle on / off |

### Tracks and playlists

| Shortcut | Action |
|---|---|
| `F` or `Enter` | Play the selected track |
| `X` or `Delete` | Remove the selected tracks |
| `Ctrl + Z` / `Ctrl + Shift + Z` | Undo / redo removing or pasting tracks |
| `Ctrl + C` / `Ctrl + V` | Copy the selected tracks / paste them into any playlist |
| `Ctrl + A` | Select all (in the library: every row shown) |
| `C` | Scroll to the playing track |
| `Ctrl + F` | Find a track |
| `Alt + Q` / `Alt + E` | Move the selected tracks to the previous / next playlist |
| `Alt + O` | Sort menu: pick a column to sort by (again for the other direction) |
| `Q` / `E` (`Ctrl + PgUp` / `PgDn`) | Previous / next playlist |
| `Shift + Q` / `Shift + E` (`Ctrl + Shift + PgUp` / `PgDn`) | Move the playlist tab left / right |
| `Ctrl + T` | New playlist |
| `Ctrl + W` | Close playlist |
| `Ctrl + Shift + T` | Reopen the last closed playlist |
| `F2` | Rename playlist |
| `Ctrl + E` or `Ctrl + Shift + P` | Find a playlist by name |
| `Ctrl + Shift + F` | Find and play a release (`Enter` plays it, or `↓` then `F` / `Space`) |

### Library

Typing a letter in the library starts a search, so the library uses the arrow keys and `Ctrl` / `Alt` combinations instead of bare letters.

| Shortcut | Action |
|---|---|
| `↑` / `↓` | Move the highlight |
| `→` / `←` | Open an artist or release / close it, or go up a level |
| `Ctrl + →` / `Ctrl + ←` | Open / close all of them |
| `Enter` | Play |
| `Alt + E` or `Ctrl + Enter` | Add to the current playlist (also in the history view) |
| `Ctrl + ↓` | Go to the Add / New Playlist bar (when several rows are picked) |
| `Alt + 1` / `2` / `3` | Show releases / artists / tracks |
| `Alt + O` | Sort menu: library order, A–Z or Z–A |
| `Esc` | Leave the search box |

### Focus, view and popups

| Shortcut | Action |
|---|---|
| `Tab` | Switch focus between the playlist and the library |
| `Shift + Tab` | Show which panel has focus |
| `F10` or `Alt + F` | Open the menus |
| `F1` | Command palette |
| `Shift + F1` | List of every shortcut |
| `Ctrl + B` | Show / hide the library |
| `Ctrl + Shift + B` | Show / hide the now-playing panel |
| `Ctrl + Shift + V` | Show / hide the visualizer |
| `F11` | Full screen |
| `Shift + F11` | Full-screen visualizer |
| `Esc` | Leave the full-screen visualizer |
| `L` | Show the lyrics in place of the cover, or the cover again (when the track has lyrics) |
| `Ctrl + O` | Open files |
| `Ctrl + Shift + S` | Settings |
| `Ctrl + Shift + E` | Effects |
| `Ctrl + Shift + Q` | Equalizer |
| `Ctrl + Shift + G` | ReplayGain |
| `Ctrl + Shift + D` | Choose the output device |
| `Ctrl + Shift + X` | Exclusive output on / off |
| `Ctrl + Q` | Quit |

### Inside menus and popups

| Shortcut | Action |
|---|---|
| `W` / `S` (`↑` / `↓`) | Previous / next setting or menu entry |
| `A` / `D` (`←` / `→`) | Change a value; in the menu bar, move to the next menu |
| `Q` / `E` | Previous / next Settings page |
| `F`, `Space` or `Enter` | Switch on / off, open a drop-down, pick an entry |
| `Tab` / `Shift + Tab` | Next / previous control |
| `Esc` | Close |

On the Equalizer's upright band sliders the keys swap round: `W` / `S` (`↑` / `↓`) raise / lower the band and `A` / `D` (`←` / `→`) move to the neighbouring band.

While a popup or menu is open, the single-key player shortcuts are switched off, so a key the popup doesn't use never seeks, mutes or removes tracks behind it. `Ctrl` and function-key shortcuts still work. In the licence texts popup, `W` / `S` scroll the text.

The bindings live in [`crates/audious-gui/src/actions.rs`](crates/audious-gui/src/actions.rs) (app-wide) and the widget files in [`crates/audious-gui/src/ui/`](crates/audious-gui/src/ui/) (menus and popups).

## Configuration and data

| Location | Contents |
|---|---|
| `~/.config/audious/settings.json` | Music folders, theme, output device, window size, volume |
| `~/.config/audious/themes/` | Your own colour themes (optional; see the theme format in `crates/audious-gui/assets/themes/README.md`) |
| `~/.local/share/audious/playlists/` | Playlists and session state |

On macOS, `~/.config/audious/` and `~/.local/share/audious/` are both `~/Library/Application Support/audious/` (so the themes folder is `~/Library/Application Support/audious/themes/`).

**File → Import Audacious Playlists and Library** reads Audacious's playlists (`~/.config/audacious/playlists/`, or under `$XDG_CONFIG_HOME` if set) and its `config` file next to them. It only reads them; Audacious's files are never changed.

The settings file and playlists folder are created on first use; the themes folder only if you make it. A corrupt settings file is saved as `settings.json.bad` so it can be recovered.

## Project layout

A Cargo workspace of four crates:

| Crate | Purpose |
|---|---|
| `audious-core` | Decoding and playback engine |
| `audious-library` | Library scanning, tags, search, playlists, playlist import and export, settings |
| `audious-gui` | Desktop player, with our own widget kit in `src/ui/` |
| `audious-cli` | Terminal player |

## Tech stack

| Job | Crate |
|---|---|
| Audio output | `cpal` (PipeWire/ALSA on Linux, Core Audio on macOS), `alsa` (exclusive mode, Linux) |
| Decoding | `symphonia` |
| Resampling | `rubato` |
| Tags and cover art | `lofty` |
| GUI framework | `gpui` (from Zed), with our own widgets |
| MPRIS / Plasma controls (Linux) | `mpris-server` |
| Command-line parsing | `clap` |
| File walking | `walkdir` |
| Search | `nucleo-matcher` |
| Settings and playlists | `serde`, `serde_json` |

A few third-party crates are patched locally in [`vendor/`](vendor/README.md).

## Development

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
- **[Natural Earth](https://www.naturalearthdata.com)**: the map data behind the Earth visualizers, in the public domain. The continents and islands (1:110m land), the ice sheets and glaciers (1:110m glaciated areas), the deserts (1:50m geography regions) and the city lights (1:50m populated places, brighter for bigger cities) are drawn from it, fetched from the [natural-earth-vector](https://github.com/nvkelso/natural-earth-vector) copy on GitHub and thinned out by `scripts/gen-earth-land.py`.
- **[Symphonia](https://github.com/pdeljanov/Symphonia)**: audio decoding, with a small gapless-playback patch kept in [`vendor/`](vendor/README.md).

And takes inspiration from:

- **[meltform](https://github.com/BDesBrisay/meltform)** by BDesBrisay, an ASCII-art lava lamp for the browser. The Lava Lamp visualizer's movement (oval blobs that breathe and melt together, a heat-haze ripple) its lettering (a bold character ramp from `.` to `@` with shimmering edges) and the Dynamic Lava Lamp's colouring (wax shaded along a colour ramp, from a cool rim to a glowing core) are inspired by it. Only the ideas are borrowed; no code was copied.
- **The lyrics plugin from [audacious-plugins](https://github.com/audacious-media-player/audacious-plugins/tree/master/src/lyrics-common)** by Ariadne Conill and Thomas Lange. Where Audious looks for a track's lyrics follows it: first in the music file's own tags, then in a `.lrc` file with the same name next to it. Only the ideas are borrowed; no code was copied.
- **The playlist plugins and the Search Tool from [audacious-plugins](https://github.com/audacious-media-player/audacious-plugins/tree/master/src)** by John Lindgren, William Pitcock and the other Audacious developers (full credits in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)). Playlist import reads the same formats as Audacious's playlist plugins (M3U, PLS, XSPF, both kinds of ASX and Audacious's own `.audpl`) the same way, export writes the ones Audacious can save, and importing from Audacious leaves out the Search Tool's "Library" playlist and brings over its music folder instead, as the Search Tool keeps that playlist as a copy of the folder. Only the ideas are borrowed; no code was copied.
- **The Blur Scope, Silence Removal and Extra Stereo plugins from [audacious-plugins](https://github.com/audacious-media-player/audacious-plugins/tree/master/src)** by John Lindgren, Johan Levin and the other Audacious, BMP and XMMS developers (full credits in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)). The Blur Scope visualizers (Blur Scope, Theme Blur Scope and Dynamic Blur Scope) recreate the look of Audacious's Blur Scope: a new waveform every 30 ms while the picture behind it blurs and darkens, so old waveforms spread out like smoke. The Silence Removal threshold and the Extra Stereo effect follow the plugins of the same names. Only the ideas are borrowed; no code was copied.
- **[CAVA](https://github.com/karlstav/cava)** by Karl Stavestrand, the Console-based Audio Visualizer for ALSA. The Spectrum visualizer's smooth bar movement (bars that glide towards each reading and fall with gravity) and its finishing touches (autosens, which turns the picture up for quiet music and down for loud; more bars in a wider band; and Monstercat smoothing, which turns spikes into hills) follow CAVA. Only the ideas are borrowed; no code was copied.
- **The PlayStation 3's music visualizers** by Sony, from the system software's music player and the menu's background wave. The Lines and Ribbons visualizers (glowing ribbons of lines over a sky that follows the time of day, with bloom and drifting particles), Canyon (a flight down a winding canyon that opens into a valley, its land shaped by the music) and Earth (the planet seen from orbit, with clouds, a glinting sea and a slowly circling camera) are inspired by them, as are their Theme and Dynamic versions. Only the ideas are borrowed; no code, shaders, settings or images were copied, and every scene is drawn from scratch. PlayStation is a trademark of Sony Interactive Entertainment; Audious is not affiliated with or endorsed by Sony.

Thank you to everyone who builds and maintains them. Audious also stands on many other open source crates, listed under [Tech stack](#tech-stack). For who holds the copyright on each and under what licence, see [Licence](#licence).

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
