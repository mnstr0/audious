# Making a release

Releases are made automatically by `.github/workflows/release.yml`.

1. In the pull request, raise `version` under `[workspace.package]` in the top-level
   `Cargo.toml` (for example `0.1.0` → `0.1.1`), then run `cargo build` so `Cargo.lock`
   picks up the new version, and commit both files.
2. Merge the pull request into `main`.
3. A few minutes later a release `v0.1.1` appears under **Releases**, with notes listing the
   merged pull requests, and these downloads:
   - `Audious-<version>-x86_64.AppImage`: the desktop player as one file
     (`chmod +x`, then run it).
   - `audious_<version>-1_amd64.deb`: Debian/Ubuntu package with both players, the launcher
     entry and the icon.
   - `audious-<version>-linux-x86_64.tar.gz`: both programs, launcher entry, icon and
     licences, with install steps in `INSTALL.txt`.
   - `Audious-<version>-arm64.dmg`: the macOS app for Apple Silicon Macs (macOS 11 or
     newer), to drag into Applications.
   - `Audious-<version>-windows-x86_64.zip`: both programs for 64-bit Windows 10 and 11, to
     unpack and run.
   - `SHA256SUMS`: checksums of the files above.

The Linux, macOS and Windows files are built side by side, and the release is published only when
all three builds worked.

A pull request merged **without** a version bump makes no release: the workflow sees that the
tag already exists and stops with a notice. To retry a failed release, fix the problem, then
start the workflow by hand under **Actions → Release → Run workflow** (if the failed run left a
half-made release or tag behind, delete it first).

The Linux files are built on Ubuntu 22.04, so they run on distributions with glibc 2.35 or
newer. They need a Vulkan driver and ALSA (PipeWire's ALSA plugin on PipeWire systems) from
the system.

## Trying the packaging locally

```bash
cargo build --release --locked --bin audious-gui --bin audious
./scripts/package-linux.sh                       # dist/: tar.gz and AppImage
cargo deb -p audious-gui --no-build --output dist/   # dist/: .deb (needs `cargo install cargo-deb`)
```

On Arch the `.deb`'s dependency list comes out empty (`dpkg-shlibdeps` is a Debian tool); the
release workflow fills it in on Ubuntu.

## macOS

The `macos` job runs on GitHub's Apple Silicon runner (`macos-15`): it builds the app with
`scripts/bundle-macos.sh`, then packs `Audious.app`, a shortcut to Applications and the
licence files into a `.dmg` with `hdiutil`. To try it on a Mac:

```bash
./scripts/bundle-macos.sh
mkdir -p /tmp/Audious && cp -R target/release/Audious.app /tmp/Audious/
ln -s /Applications /tmp/Audious/Applications
hdiutil create -volname Audious -srcfolder /tmp/Audious -format UDZO -ov Audious-test.dmg
```

The app is signed "ad hoc", not with an Apple developer account, so macOS blocks it the first
time it's opened on another Mac; [MACOS.md](MACOS.md#using-the-app-on-another-mac) explains
how to allow it. There is no Intel Mac build.

## Windows

The `windows` job builds both programs on GitHub's `windows-2025` runner and packs them with
`scripts/package-windows.sh`. Microsoft's C runtime is built in (`+crt-static`), so there is
nothing else to install. The job starts the terminal player once, and the release stops if it can't
run. The programs aren't signed, so Windows warns the first time they are opened; [WINDOWS.md](WINDOWS.md#the-quick-way-download-the-app) explains how to go on.

The icon inside `audious-gui.exe` is `assets/windows/audious.res`. After changing
`assets/audious.svg`, run `scripts/gen-windows-icon.sh` and commit the new file.
