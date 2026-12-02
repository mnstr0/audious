# Audios

A local hi-res music player for Linux, written in Rust. It features bit-perfect output, exclusive mode for direct DAC access, a library scanner, playlist management, and a Wayland-native desktop GUI.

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
| GUI framework | `gpui-kit` |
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

Full list is in [`crates/audios-gui/src/actions.rs`](crates/audios-gui/src/actions.rs).

## License

This project is licensed under either of:

- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)
