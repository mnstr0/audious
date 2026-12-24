# Vendored crates

Third-party crates kept here with small fixes, used instead of the crates.io copies through
`[patch.crates-io]` in the workspace `Cargo.toml`. Delete a folder (and its patch line) once
the upstream problem is fixed.

## gpui_renderer_wgpu, gpui_platform_apple and gpui_renderer_d3d11 0.3.0 (dots over gradients)

- **Why:** since 0.3.0, GPUI adds a fixed 4x4 dot pattern ("dithering") to every gradient, to
  hide steps between close colors. The dots are in the same place each time, so where many
  see-through gradients overlap they add up. The Earth visualizer lays about 50 on top of each
  other, and its globe was covered in visible dots.
- **Change:** `dither_offset` and its use for gradients are gone from `src/shaders.wgsl`
  (`gpui_renderer_wgpu`: Linux), `src/shaders.metal` (`gpui_platform_apple`: macOS) and
  `src/shaders.hlsl` (`gpui_renderer_d3d11`: Windows), marked with an `audious patch (dither)`
  comment. Nothing else is changed. Gradients look as they did in GPUI 0.2.2. The macOS and
  Windows ones can't be compiled on Linux, where Apple's and Microsoft's shader compilers are
  missing.
- **Keep `gpui_platform_apple/Cargo.lock`:** its build script asks Cargo where `gpui` is, from
  inside that folder. Without the file, Cargo works out all the versions again and may download
  them.
- **Licence:** Apache-2.0, see each folder's `LICENSE-APACHE`.
- **Upgrading:** all three must be the same version as `gpui`, so carry them forward with it.
- **Remove when:** GPUI can draw a gradient without the pattern. To check: comment out the
  three lines under `[patch.crates-io]`, run `audious-gui` with the Earth visualizer and look closely at its
  dark side.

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
    AAC tracks without a usable edit list get the delay and length from the `iTunSMPB` tag that
    older iTunes versions wrote instead (`gapless_from_itunes_tag`), unless its numbers don't fit
    the track. Tested by `aac_in_mp4_is_trimmed_by_the_itunes_tag`.
  - `symphonia-codec-aac`: `src/aac/mod.rs` trims each decoded packet by its `trim_start` and
    `trim_end` when gapless decoding is on, the same two lines the MP3 decoder has.
- **Not covered:** raw ADTS `.aac` can't be fixed: the format has nowhere to store the delay.
- **Licence:** MPL-2.0, see each folder's `LICENSE`. The licence applies file by file: the
  changed files stay under MPL-2.0 and their source is here.
- **Remove when:** a symphonia release applies MP4 edit lists, the `iTunSMPB` tag *and* trims in
  the AAC decoder.
  To check and revert:
  1. Bump `symphonia` in `[workspace.dependencies]` in the root `Cargo.toml`.
  2. Delete the `symphonia-format-isomp4` and `symphonia-codec-aac` lines under
     `[patch.crates-io]` and the two folders here.
  3. Run `cargo update -p symphonia`, then
     `cargo test -p audious-core --test decode aac_in_mp4`.
  4. If all the `aac_in_mp4` tests pass, upstream has it: done. If
     `aac_in_mp4_decodes_to_the_exact_length` fails
     (222208 frames instead of 220500), upstream doesn't yet: put the patches back, carried
     forward to the new version's source.

## symphonia-bundle-flac 0.6.1 (32-bit stereo FLAC)

- **Why:** FLAC can store a stereo track as one channel plus the difference between the two (the
  "side" channel), which needs one bit more than the samples have. For 32-bit files that is 33
  bits, and symphonia 0.6.1 squeezes it into 32: about half the samples came out wrong, some by
  full scale, heard as loud noise. 16- and 24-bit files were never affected.
- **Change:** only `src/decoder.rs`, marked with `audious patch (32-bit stereo)` comments. The
  side channel of 32-bit frames is decoded in 64-bit numbers (`read_wide_subframe` and its
  helpers); every other file takes the same path as before. The fix was written by nolight132
  for Sonora: https://github.com/sonorahq/Symphonia, commit
  `b8600e881fdecd27a77925b7f74119efa8630c3a`. Tested by `stereo_32_bit_flac_decodes_exactly` in
  `crates/audious-core/tests/decode.rs`, with a small file in `tests/fixtures/`.
- **Licence:** MPL-2.0, see the folder's `LICENSE`; the changed file stays under it.
- **Remove when:** a symphonia release decodes these files. To check and revert:
  1. Bump `symphonia` in `[workspace.dependencies]` in the root `Cargo.toml`.
  2. Delete the `symphonia-bundle-flac` line under `[patch.crates-io]` and the folder here.
  3. Run `cargo update -p symphonia`, then
     `cargo test -p audious-core --test decode stereo_32_bit_flac`.
  4. If it passes, upstream has it: done. If it fails, put the patch back, carried forward to
     the new version's source.
