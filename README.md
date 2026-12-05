# Audios

A local hi-res music player for Linux, written in Rust. It features bit-perfect output, exclusive mode for direct DAC access, a library scanner, playlist management, and a Wayland-native desktop GUI.

<p align="center">
	<img src="assets/screenshots/audios-gui.png" alt="The audios desktop player: a waveform visualiser across the top, the library tree on the left, playlist tabs in the centre and the now-playing panel with album art and bit-perfect output details on the right" width="100%">
</p>

> This project was fully coded with [Claude Code](https://claude.ai/code). Its architecture is based on [Zed](https://zed.dev) (the editor — using GPUI for the GUI, borrowing its multi-pane layout and command-palette patterns) and [Audacious](https://audacious-media-player.github.io) (the audio engine and playlist UI conventions).

## About

The project is a Cargo workspace with four crates:

| Crate | Purpose |
|---|---|
| `audios-core` | Decoding and playback engine (cpal, symphonia, rubato) |
| `audios-library` | Music library scanning, metadata, search, playlists, settings |
| `audios-cli` | Terminal player (`audios`) |
| `audios-gui` | Desktop player (`audios-gui`) |

## Features

**Playback**

- Bit-perfect output when the device and source match (no resampling, no precision loss)
- Exclusive mode — bypass PipeWire entirely and play directly to an ALSA hardware device (`hw:`), so the DAC switches its clock to each file's sample rate. Automatic restoration when playback ends.
- Automatic resampling (rubato) when the device can't natively support the source format
- FLAC, MP3, Ogg Vorbis, Opus, and other formats supported by symphonia

**Library**

- Recursive folder scanning with incremental updates (unchanged files reuse cached tags)
- Parallel tag and cover-art reading (lofty)
- Indexed search by artist, album, and title (nucleo-matcher)
- Persistent settings at `~/.config/audios/settings.json`

**Playlists**

- Multiple playlist tabs per session
- M3U8 (extended M3U) format — other players can read your playlists
- Session saved at `~/.local/share/audios/playlists/`

**GUI**

- GPUI-based window (Wayland-native, client-side decorations)
- Library tree (artist → album → tracks) and a now-playing panel
- Playlist tabs with drag-to-reorder, find/scroll, and search
- Theming (inherits from your Zed color theme, or pick an installed one)
- MPRIS integration for KDE Plasma media controls and system media keys
- Keyboard shortcuts (see `audios-gui/src/actions.rs` for the full list)
- Resume position across sessions

**CLI**

- `audios devices` — list output devices and their supported formats
- `audios info file.flac` — show stream details and metadata
- `audios play file1.flac file2.mp3` — play files from the terminal
  - In-playback commands: `p` / `space` (pause), `n` (next), `b` (back), `s <sec>` (seek), `v <0–1>` (volume), `q` (quit)
  - `--exclusive` flag to select a sound card for exclusive playback

## Tech stack

| Job | Crate |
|---|---|
| Audio output | `cpal` |
| Decoding | `symphonia` |
| Resampling | `rubato` |
| Tags and cover art | `lofty` |
| GUI framework | `gpui` (Zed's official GPUI), with our own widgets |
| MPRIS / Plasma controls | `mpris-server` |
| CLI argument parsing | `clap` |
| File walking | `walkdir` |
| Playlist persistence | `serde` + `serde_json` |
| Logging | `env_logger` |

## Getting started

### Prerequisites

System packages (Arch Linux):

```bash
sudo pacman -S rustup pkgconf alsa-lib
```

Then ensure your Rust toolchain is set up:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

### Building

```bash
cd audios
cargo build --release
```

Two binaries are produced:

| Binary | Runs |
|---|---|
| `target/release/audios` | CLI terminal player |
| `target/release/audios-gui` | Desktop GUI |

### Running

```bash
# Desktop GUI
cargo run -p audios-gui --release

# Play files from the terminal
cargo run --release -- play ~/Music/album.flac

# List available output devices
cargo run --release -- devices
```

### Exclusive mode (CLI)

```bash
# Pick a card interactively
cargo run --release -- play -x ~/Music/album.flac

# Or specify the card directly (index, short id, or name substring)
cargo run --release -- play -x USB ~/Music/album.flac
```

This suspends PipeWire's sink for that card (or switches the card's profile off) so the DAC receives raw samples directly. The previous state is restored automatically when the player exits.

### Desktop integration (KDE Plasma)

```bash
./scripts/install-desktop.sh            # install binary, launcher entry and icon
./scripts/install-desktop.sh --remove   # uninstall
```

This puts `audios-gui` in `~/.local/bin` and adds an "audios" launcher entry with its icon, so it shows up in the app menu, gets its own taskbar icon, and appears under "Open With" for audio files.

While the GUI runs it registers with MPRIS, so the Plasma media widget, lock screen and your keyboard's media keys control it. You can also drag files or folders from Dolphin onto the playlist, or press `Ctrl + O`. The status bar button switches between shared output and exclusive (bit-perfect) output; the first time it asks which sound card to use.

### Rendering (GPU)

The GUI is drawn entirely on the GPU: on Linux GPUI renders every frame through Vulkan (via Blade); there is no OpenGL fallback. You need a working Vulkan driver for your GPU (`vulkan-radeon`, `vulkan-intel`, or `nvidia-utils` on Arch). With only a software Vulkan driver (`vulkan-swrast`, llvmpipe) the app still runs but shows a warning, and the UI may be slow.

```bash
RUST_LOG=info cargo run -p audios-gui --release   # logs "GPU renderer: <device> (<driver>)"
ZED_DEVICE_ID=0x1234 cargo run -p audios-gui       # force a specific GPU (PCI device id)
```

## Configuration & data

| Location | Contents |
|---|---|
| `~/.config/audios/settings.json` | Music folders, theme, output device, window size, volume |
| `~/.local/share/audios/playlists/` | Playlist files + session state |

Both locations are created automatically on first use. A corrupt settings file is saved as `settings.json.bad` so it can be recovered later.

## Keyboard shortcuts (GUI)

| Shortcut | Action |
|---|---|
| `Space` | Play / Pause |
| `Ctrl + .` | Stop |
| `Ctrl + →` / `←` | Next / Previous track |
| `→` / `←` | Seek forward / backward 5 s |
| `Ctrl + ↑` / `↓` | Volume up / down |
| `M` | Toggle mute |
| `Ctrl + P` | Find track |
| `Ctrl + B` | Toggle library panel |
| `Ctrl + Alt + B` | Toggle now-playing panel |
| `Ctrl + Shift + P` | Command palette |
| `Ctrl + T` | New playlist |
| `Ctrl + O` | Open files |
| `Ctrl + Q` | Quit |

In the library (click a row first):

| Shortcut | Action |
|---|---|
| `↑` / `↓` | Move the highlight |
| `Enter` | Play the highlighted artist, album or track |
| `Ctrl + Enter` | Add it to the current playlist without playing |
| `Esc` (in the filter) | Leave the filter, keeping its text |

Full list is in [`crates/audios-gui/src/actions.rs`](crates/audios-gui/src/actions.rs).

## License

This project is licensed under either of:

- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)
