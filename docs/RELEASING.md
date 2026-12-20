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
   - `SHA256SUMS`: checksums of the files above.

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

There is no macOS download yet: Mac build minutes are expensive while the repository is
private. Until then, build `Audious.app` with `scripts/bundle-macos.sh` (see
[MACOS.md](MACOS.md)). A `.dmg` job will be added to the release workflow later.
