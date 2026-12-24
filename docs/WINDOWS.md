# Building Audious on Windows

> **Experimental and untested.** The Windows version compiles, but nobody has run it on a Windows computer yet. Expect problems, and please report them with the full error message.

## Download

From the first release that includes Windows, the [Releases page](https://github.com/mnstr0/audious/releases) has `Audious-<version>-windows-x86_64.zip`. Unpack it anywhere and start `audious-gui.exe`; there is nothing to install. Windows may say "Windows protected your PC", because the program isn't signed with a paid certificate: click **More info**, then **Run anyway**.

The rest of this page is for building it yourself.

## What you need

- **Windows 10 or 11**, 64-bit.
- **Visual Studio Build Tools** (free): from [Visual Studio's downloads](https://visualstudio.microsoft.com/downloads/), under "Tools for Visual Studio". In its installer, tick **Desktop development with C++**. This brings Microsoft's linker, the Windows SDK (whose `fxc.exe` compiles the graphics shaders) and CMake (which builds libopus, the Opus decoder, into the program).
- **Rust**: run `rustup-init.exe` from [rustup.rs](https://rustup.rs) and accept the defaults.
- **Git**: from [git-scm.com](https://git-scm.com/download/win).

## Build and run

Open **Developer PowerShell for VS** from the Start menu (it knows where the Build Tools are), then:

```powershell
git clone https://github.com/mnstr0/audious.git
cd audious
cargo run --release --bin audious-gui                 # desktop player
cargo run --release --bin audious -- play song.flac   # terminal player
```

The first build takes a while; later ones only redo what changed. The programs end up in `target\release\` as `audious-gui.exe` and `audious.exe`.

To see the log, use a debug build (without `--release`): the release player has no console window to print it in.

## What's different on Windows

- **Shared sound** goes through Windows' mixer, which plays all programs at the one sample rate chosen in Windows' sound settings. Audious shows when Windows converts a track to another rate.
- **Exclusive (bit-perfect) output** opens the sound card through WASAPI's exclusive mode, at the file's own sample rate. If Windows refuses, turn on "Allow applications to take exclusive control of this device" in the device's sound properties, under Advanced.
- **Turn the volume down before switching to exclusive output.** It bypasses the mixer, so with many sound cards Windows' own volume no longer applies and only Audious' slider does. The slider changes the samples: playback is bit-perfect only at 100%. Audious doesn't use a card's own volume control on Windows yet.
- **Media keys** and the track shown in Windows' volume popup and on the lock screen work through Windows' media controls (`media_controls.rs`). Shuffle and repeat aren't offered there.
- **Track notifications** are Windows' own. To show Audious' name on them, it adds one entry to the registry, under `HKEY_CURRENT_USER\Software\Classes\AppUserModelId\io.github.mnstr0.audious`.
- **Window:** Audious draws the title bar and its buttons; Windows does the moving, snapping, resizing and the shadow.
- **Miniplayer:** can't be opened while the window is maximized; restore the window first.
- **Color picker:** the eyedropper for the Blur Scope color opens Windows' color dialog, through PowerShell.
- **Times** in the play history use the clock offset in force today, so a time from the other half of the year (summer or winter time) can be an hour off.
- **Network folders** are recognised when added by their network name (`\\server\share`). One connected as a drive letter (`Z:`) is treated like a local disk.
- **Importing from Audacious** looks in `%LOCALAPPDATA%\audacious\`.
- **Settings, playlists and play history** are in `%APPDATA%\audious\` (your own themes go in its `themes\` folder), and the library cache in `%LOCALAPPDATA%\audious\`.

## Checking the Windows version from Linux

`scripts/check-windows.sh` runs Clippy on the Windows code without a Windows computer. It finds compile errors but builds no program. The `windows` job in `.github/workflows/ci.yml` does the real build and runs the tests.
