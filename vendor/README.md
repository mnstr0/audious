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
    list, or with a complicated one, behave exactly as before.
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
     `cargo test -p audios-core --test decode aac_in_mp4`.
  4. If `aac_in_mp4_decodes_to_the_exact_length` passes, upstream has it: done. If it fails
     (222208 frames instead of 220500), upstream doesn't yet: put the patches back, carried
     forward to the new version's source.
