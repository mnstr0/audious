# Vendored crates

Third-party crates kept here with small fixes, used instead of the crates.io copies through
`[patch.crates-io]` in the workspace `Cargo.toml`. Delete a folder (and its patch line) once
the upstream problem is fixed.

## xattr 0.2.3

- **Why:** Zed's `gpui` 0.2.2 depends on it (through `gpui_http_client` → `zed-async-tar`).
  It uses `libc::ENOATTR`, which newer `libc` releases removed on Linux, and our other
  dependencies (`mio`, `nix`, the D-Bus crates) require those newer `libc` releases, so the
  crates.io copy no longer compiles.
- **Change:** in `src/sys/mod.rs`, `ENOATTR` is `libc::ENODATA` on Linux and Android (the value
  it always had there) and still `libc::ENOATTR` elsewhere. Nothing else is changed.
- **Licence:** MIT or Apache-2.0, see `xattr/LICENSE-MIT` and `xattr/LICENSE-APACHE`.
- **Remove when:** a `gpui` release no longer pulls in `xattr` 0.2, or `zed-async-tar` moves to
  `xattr` 1.x.

## symphonia-format-isomp4 0.6.1 and symphonia-codec-aac 0.6.1 (gapless AAC in MP4)

- **Why:** AAC encoders add a short run of warm-up audio before the music (1024 frames from
  ffmpeg, 2112 from Apple) and pad the end. An MP4/M4A file says how much in its edit list
  (`elst`). symphonia 0.6.1 reads the edit list but ignores it, and its AAC decoder ignores
  packet trims altogether, so every M4A track played about 40 ms too long and gapless albums
  had a gap at each track change.
- **Change:** every edit is marked with an `audios patch (gapless)` comment.
  - `symphonia-format-isomp4`: `src/atoms/elst.rs` makes the edit list fields public.
    `src/demuxer.rs` adds `gapless_from_edit_list`, which turns one simple edit (the kind
    ffmpeg writes) into a delay and a real length. The track then reports the delay, padding
    and real length; packet timestamps are shifted so the first real frame is at 0 and marked
    with the frames to trim (`PacketBuilder::trimmed_dur`, as symphonia's MP3 reader does);
    seeking adds the delay back before looking up the sample tables. Files without an edit
    list, or with a complicated one, behave exactly as before. Some encoders (ffmpeg 6.1,
    for one) also list the last packet as shorter than 1024 frames, though it still decodes
    to a full packet, so trims for AAC tracks are worked out from at least 1024 frames
    (`TrackState::block_frames`); otherwise the end padding wasn't cut. Tested by
    `aac_in_mp4_with_a_short_last_packet_decodes_to_the_exact_length` in
    `crates/audious-core/tests/decode.rs`, with a small ffmpeg 6.1 file in `tests/fixtures/`.
  - `symphonia-codec-aac`: `src/aac/mod.rs` trims each decoded packet by its `trim_start` and
    `trim_end` when gapless decoding is on, the same two lines the MP3 decoder has.
- **Not covered:** files with only an iTunes `iTunSMPB` tag and no edit list (older iTunes
  rips) still play untrimmed. Raw ADTS `.aac` can't be fixed: the format has nowhere to store
  the delay.
- **Licence:** MPL-2.0, see each folder's `LICENSE`. The licence applies file by file: the
  changed files stay under MPL-2.0 and their source is here.
- **Remove when:** a symphonia release applies MP4 edit lists *and* trims in the AAC decoder.
  To check and revert:
  1. Bump `symphonia` in `[workspace.dependencies]` in the root `Cargo.toml`.
  2. Delete the `symphonia-format-isomp4` and `symphonia-codec-aac` lines under
     `[patch.crates-io]` and the two folders here.
  3. Run `cargo update -p symphonia`, then
     `cargo test -p audious-core --test decode aac_in_mp4`.
  4. If `aac_in_mp4_decodes_to_the_exact_length` passes, upstream has it: done. If it fails
     (222208 frames instead of 220500), upstream doesn't yet: put the patches back, carried
     forward to the new version's source.

## blade-util 0.3.0 (GPU memory on Linux)

- **Why:** on Linux, `gpui` 0.2.2 draws through Blade. Each frame, it uploads what it draws into
  chunks of GPU-shared memory from `blade-util`'s `BufferBelt`. `BufferBelt::alloc` reuses a free
  chunk only if it is big enough, otherwise it makes a new one of exactly the size asked for, and
  chunks are never freed. While a visualizer warms up (the Lava Lamp's blobs rising), each frame
  draws a little more than the last, so almost every frame made a new, slightly bigger chunk.
  The app's graphics memory (`RssShmem` in `/proc/<pid>/status`) jumped by about 490 MB within
  ten seconds of starting with the Lava Lamp showing, and never came back down.
- **Change:** in `src/belt.rs`, `alloc` rounds a new chunk's size up to the next power of two
  (marked with an `audious patch (memory)` comment). A slowly growing frame keeps reusing one
  chunk until it doubles in size. Nothing else is changed. The crate is compiled on macOS too,
  but GPUI draws through Metal there, so this changes nothing on the Mac.
- **Licence:** MIT, see `blade-util/LICENSE` (copied from github.com/kvark/blade, because the
  crates.io package has no licence file).
- **Remove when:** a `gpui` upgrade no longer pulls in `blade-util` (`cargo tree -i blade-util`
  finds nothing), or the `blade-util` it uses no longer makes exact-size chunks in
  `BufferBelt::alloc`. To check: start `audious-gui` with the Lava Lamp showing and watch
  `RssShmem` for ten seconds (`grep RssShmem /proc/$(pgrep -x audious-gui)/status`). A jump of
  hundreds of MB means the patch is still needed; carry it forward to the new version's source.

## Watch list: not vendored yet

Crates that will need a local fix one day. Nothing here is patched yet; this is the recipe for
when it becomes necessary.

### proc-macro-error2 2.0.1 (will stop compiling on a future Rust)

- **Where it comes from:** `gpui` 0.2.2 → `stacksafe` → `stacksafe-macro` →
  `proc-macro-error2`. Only `audious-gui` needs it; `audious-core` and the terminal player don't.
  Check with `cargo tree -i proc-macro-error2`.
- **Why:** `src/lib.rs` re-exports the private `extern crate proc_macro` (`pub use proc_macro;`
  inside `mod __export`, line 494). Rust accepts that today with a "future incompatibility"
  warning and has announced it will become an error (rust-lang/rust issue #127909). No fixed
  release existed as of December 2026 (2.0.1 was the latest).
- **Today's sign:** every build ends with `warning: the following packages contain code that
  will be rejected by a future version of Rust: proc-macro-error2 v2.0.1`.
  `cargo report future-incompatibilities` shows the details.
- **The day it breaks:** after a `rustup update`, `cargo build` fails in `proc-macro-error2`
  with ``error[E0365]: extern crate `proc_macro` is private and cannot be re-exported``.
- **Fix, in order of preference:**
  1. Check for a fixed release first: `cargo update -p proc-macro-error2`. If the build then
     passes, nothing else is needed.
  2. Otherwise vendor it like `xattr`:
     - copy `~/.cargo/registry/src/*/proc-macro-error2-2.0.1` to `vendor/proc-macro-error2`;
     - in `src/lib.rs`, change line 277 from `extern crate proc_macro;` to
       `pub extern crate proc_macro;` (the compiler's own suggestion; nothing else changes);
     - add `proc-macro-error2 = { path = "vendor/proc-macro-error2" }` under
       `[patch.crates-io]` in the root `Cargo.toml`;
     - move this entry up into a normal section of this file (Why / Change / Licence /
       Remove when), and add the crate to `THIRD-PARTY-NOTICES.md` and to the `vendor/`
       crates named in the README's Licence table.
     - Licence: MIT or Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE` in the crate).
  3. As a stopgap, pin the last Rust version that still builds by putting a
     `rust-toolchain.toml` in the repository root (`[toolchain]` with
     `channel = "<that version>"`).
- **Remove when:** a `gpui` upgrade no longer pulls it in (`cargo tree -i proc-macro-error2`
  finds nothing), or a fixed `proc-macro-error2` release is used.

### block 0.1.6 (macOS only; may stop compiling on a future Rust)

- **Where it comes from:** `gpui` 0.2.2's macOS dependencies: `cocoa`, `cocoa-foundation`,
  `metal` and `core-video` (through `core-graphics2`). Linux builds never compile it. Check
  with `cargo tree -i block --target aarch64-apple-darwin` (works from Linux too).
- **Why:** `src/lib.rs` declares `enum Class { }` (line 57), an enum with no variants, so no
  value of it can ever exist (an "uninhabited" type), and then `static _NSConcreteStackBlock:
  Class;` (line 64) inside its `extern` block. Rust accepts a static of an uninhabited type
  today with the warning "static of uninhabited type" and has announced it will become an
  error (rust-lang/rust issue #74840). First seen on the first macOS build (December 2026).
  `block` 0.1.6 (2017) is unmaintained; the `objc2` family of crates replaced it.
  Details on a Mac: `cargo report future-incompatibilities --package block@0.1.6`.
- **Today's sign:** on macOS, every build ends with `warning: the following packages contain
  code that will be rejected by a future version of Rust: block v0.1.6, proc-macro-error2
  v2.0.1`.
- **The day it breaks:** after a `rustup update`, `cargo build` fails inside `block` on the
  Mac only, at `static _NSConcreteStackBlock: Class;`. Linux keeps building.
- **Fix, in order of preference:**
  1. Check whether a newer `gpui` release still depends on `block`. Upgrading `gpui` is its
     own task (see CLAUDE.md), not a quick fix.
  2. Otherwise vendor it like `xattr`: copy `~/.cargo/registry/src/*/block-0.1.6` to
     `vendor/block`; in `src/lib.rs`, change line 57 from `enum Class { }` to
     `#[repr(C)] struct Class { _private: [u8; 0] }` (the usual way to name a C type Rust
     never looks inside; the static is only ever used by address, so nothing else changes); add
     `block = { path = "vendor/block" }` under `[patch.crates-io]`, and move this entry up
     into a normal section (Why / Change / Licence / Remove when). Licence: MIT.
  3. As a stopgap, pin the last Rust version that still builds with a `rust-toolchain.toml`
     (see `proc-macro-error2` above).
- **Remove when:** `cargo tree -i block --target aarch64-apple-darwin` finds nothing.
