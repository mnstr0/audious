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
