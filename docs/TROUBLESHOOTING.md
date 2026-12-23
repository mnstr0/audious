# Troubleshooting

## Linux (Arch)

Packages the project needs: `base-devel rustup git pkgconf alsa-lib lldb pipewire pipewire-alsa pipewire-pulse`. Rust comes from `rustup`, not Arch's `rust` package.

| Problem | Cause and fix |
|---|---|
| Build error mentioning `alsa` or `pkg-config` | `alsa-lib` or `pkgconf` is missing |
| Builds, but no sound | Check that `pipewire-alsa` is installed and PipeWire is running: `systemctl --user status pipewire` |
| File dialog doesn't open | Install `xdg-desktop-portal-kde` |
| Slow UI, or a "Rendering on the CPU" warning | No Vulkan driver: install `vulkan-radeon`, `vulkan-intel` or `nvidia-utils` |
| Window doesn't open at all | GPUI found neither Vulkan nor OpenGL. Install a driver from the row above; `vulkan-swrast` (software Vulkan) works as a slow last resort |

## macOS

Full setup steps are in [MACOS.md](MACOS.md).

| Problem | Cause and fix |
|---|---|
| `cannot execute tool 'metal' due to missing Metal Toolchain` | Install the full Xcode, then run `xcodebuild -runFirstLaunch` and `xcodebuild -downloadComponent MetalToolchain` |
| Build fails compiling `opusic-sys` / libopus | `cmake` is missing: `brew install cmake` |
| `scan: ... Operation not permitted` for a folder such as `~/Music/Music` | macOS privacy protection: allow Terminal (or Audious) under System Settings → Privacy & Security |
