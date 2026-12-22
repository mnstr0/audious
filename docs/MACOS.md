# Installing Audious on macOS

A step-by-step guide to building Audious on a Mac and turning it into an app you can start from Launchpad, the Dock or Spotlight. The README has only a brief overview ([Building on macOS](../README.md#building-on-macos)); this page explains each step, how to check it worked, and what to do when it didn't.

> **Early and experimental.** The macOS version is newer than the Linux one, and some Linux features are missing (see [What's different on macOS](#whats-different-on-macos)).

## The quick way: download the app

From version 0.1.2 on, each [release](https://github.com/mnstr0/audious/releases) has a ready-made app for **Apple Silicon Macs** (M1 or later) running macOS 11 or newer: `Audious-<version>-arm64.dmg`.

1. Download the `.dmg` and open it.
2. Drag **Audious** onto the **Applications** shortcut next to it.
3. Open Audious from Launchpad or Spotlight. The first time, macOS blocks it because it isn't signed with an Apple developer account; allow it as described in [Using the app on another Mac](#using-the-app-on-another-mac).

To update, download the new `.dmg` and drag the app over the old one (quit Audious first). On an **Intel Mac**, or to run the newest code, build Audious yourself with the steps below. The first build takes a while, but it's mostly waiting.

## Before you start

- **A Mac running macOS 11 Big Sur or newer.** These steps were worked out on an Apple Silicon Mac (M1 or later). Intel Macs should work but haven't been tried.
- **Plenty of free disk space.** Xcode alone takes several GB, and the build itself writes a few GB more into the `audious/target/` folder.
- **An internet connection** for the downloads.
- **An administrator account**, for the one `sudo` command in step 2.

Every command below is typed into **Terminal** (Applications → Utilities → Terminal, or press `⌘ Space` and type "Terminal"). Paste one block at a time and wait for it to finish before the next. A line starting with `#` is a comment explaining the line after it; pasting it is harmless.

## Step 1: Install Xcode

1. Open the **App Store**, search for **Xcode** and install it (free).
2. Open Xcode once from Applications. It asks to install extra components; let it, then quit Xcode.

**Why:** GPUI, the toolkit Audious draws its window with, compiles its graphics shaders with Apple's `metal` tool, which only comes with the full Xcode. The smaller "Command Line Tools" (`xcode-select --install`) are **not** enough on their own.

## Step 2: Point the system at Xcode and finish its setup

First check which developer tools your Mac is using:

```bash
xcode-select -p
```

- If it prints `/Applications/Xcode.app/Contents/Developer`, you're set; go to the next block.
- If it prints `/Library/Developer/CommandLineTools`, switch to the full Xcode (it asks for your password; nothing appears as you type it, which is normal):

```bash
sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer
```

Then run Xcode's one-time setup and download the Metal shader compiler, which is a separate download:

```bash
xcodebuild -runFirstLaunch
xcodebuild -downloadComponent MetalToolchain
```

Run them in that order: the second fails until the first has been done.

**Check:** `xcode-select -p` now prints the `Xcode.app` path.

## Step 3: Install Homebrew and CMake

[Homebrew](https://brew.sh) is a tool for installing command-line programs on a Mac. Install it by pasting the command shown on its home page, and follow what it prints at the end: on Apple Silicon it tells you to run two more lines so that the `brew` command can be found.

Then install CMake:

```bash
brew install cmake
```

**Why:** the build uses CMake to compile libopus (the Opus audio decoder) straight into Audious, so the finished app doesn't need Homebrew or any other extra library to run.

**Check:** `cmake --version` prints a version number.

## Step 4: Install Rust

Install Rust with **rustup**, the official installer. Don't use `brew install rust`: two Rust installs on one Mac fight over which `cargo` you get.

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

When it asks, press `Enter` for the default install. Then load Rust into the Terminal window you have open (or simply open a new window):

```bash
. "$HOME/.cargo/env"
```

**Check:** `rustc --version` and `cargo --version` both print a version number.

## Step 5: Download and build Audious

```bash
cd ~
git clone https://github.com/mnstr0/audious.git
cd audious
cargo build
```

This puts the code in a folder called `audious` in your home folder. (If the Mac offers to install `git` at this point, accept, then run the command again.)

The first `cargo build` takes a while, because it compiles GPUI and everything else from scratch. Later builds only redo what changed and are much faster.

**Warnings you can ignore:** five `use of deprecated type alias 'libc::uint32_t'` warnings from `vendor/xattr` (a third-party crate this project keeps with a small fix), and a note that `block` and `proc-macro-error2` "contain code that will be rejected by a future version of Rust" (both come with GPUI). None of them stop the build. It finished successfully if the last line starts with `Finished`.

Now try it:

```bash
cargo run --bin audious-gui                          # the desktop player
cargo run --bin audious -- play ~/Music/song.flac    # or the terminal player
```

The player window should open. Add your music folders under **Audious → Settings…** (`⇧ ⌘ S`), or drag files and folders onto the playlist. Quit with `⌘ Q`.

If music in `~/Music` doesn't show up, see [Music folder permission](#music-folder-permission).

## Step 6: Make Audious.app (optional, recommended)

Running from Terminal works, but an app is nicer: it has its icon, starts from Launchpad, the Dock or Spotlight, is optimised for smooth playback, and opens audio files from Finder.

From the `audious` folder:

```bash
./scripts/bundle-macos.sh
cp -R target/release/Audious.app /Applications/
```

The first command builds `target/release/Audious.app` (an optimised build, so it takes a while again the first time). The second copies it into Applications; dragging it there in Finder does the same.

**Check:** open **Audious** from Launchpad or Spotlight.

### Opening files from Finder

Once the app is in Applications:

- **Open With:** right-click an audio file in Finder → **Open With → Audious**.
- **Dock:** drop audio files on the Audious icon in the Dock.

Either way the files replace the **Now Playing** playlist and start playing. Folders don't open this way; drag them onto the playlist instead.

Audious doesn't make itself the default player. To open a type of file with Audious on double-click: select one such file, choose **File → Get Info**, under **Open with** pick **Audious**, then press **Change All…**.

### Using the app on another Mac

The app is signed "ad hoc" (without an Apple developer account). That's fine on the Mac that built it, but copied or downloaded to another Mac it is blocked the first time ("Apple could not verify…"). To allow it:

1. Try to open Audious once and close the warning.
2. Open **System Settings → Privacy & Security**, scroll down to the message about Audious and press **Open Anyway**.

After that it opens normally. (The older trick of right-clicking the app and choosing **Open** no longer works from macOS 15 Sequoia on.)

Or remove the "downloaded from the internet" mark in Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/Audious.app
```

## Music folder permission

macOS protects some folders, including the Apple Music library in `~/Music/Music`, Desktop, Documents, Downloads and external drives. Until you allow it, the library scan skips such a folder and the log shows `Operation not permitted`. Nothing is broken; Audious just isn't allowed to look yet.

- When you run Audious from Terminal (step 5), macOS asks on behalf of **Terminal**.
- When you run `Audious.app` (step 6), it asks on behalf of **Audious**.

If you said no, or no question appeared, allow it under **System Settings → Privacy & Security → Media & Apple Music** (on some macOS versions, **Files and Folders**), then quit and restart Audious.

## Updating

From the `audious` folder:

```bash
cd ~/audious
git pull
cargo build                    # if you run Audious from Terminal
./scripts/bundle-macos.sh      # if you use Audious.app
cp -R target/release/Audious.app /Applications/
```

Quit Audious before copying the new app over the old one.

If you followed an older version of these steps, you may have an `export OPUS_LIB_DIR=...` line in `~/.zshrc` and Homebrew's `opus` installed. Neither is needed any more; the build ignores them, and you can remove them.

## Uninstalling

1. Quit Audious and drag **Audious** from Applications to the Bin (Trash).
2. Delete the source folder, `~/audious` (if you cloned it there as in step 5).
3. Optionally delete your settings, playlists and library cache. **This permanently removes your Audious playlists and settings:**
   - `~/Library/Application Support/audious/`
   - `~/Library/Caches/audious/`

   (In Finder, **Go → Go to Folder…** and paste the path.)

Xcode, Homebrew, CMake and Rust stay installed for other uses; remove them separately if you don't need them.

## What's different on macOS

- **Shortcuts:** `Ctrl` in the [keyboard shortcuts](SHORTCUTS.md) is `⌘ Cmd` on a Mac (`⌘ O` opens files, `⌘ Q` quits). In text fields, jumping a word at a time uses `⌥ Option`, as in other Mac apps.
- **Sound** goes through Core Audio. **Exclusive (bit-perfect) output** is new on macOS and still being tested. It works differently from Linux:
  - It uses Core Audio's *hog mode*: while it's on, Audious has the device to itself, and other apps and the system's alert sounds can't play through it (on Linux, PipeWire hands the sound card over instead). If macOS refuses, Audious shows an error and keeps playing without exclusive access; the status then reads "lossless to Core Audio", never "bit-perfect".
  - The DAC switches to each file's sample rate, and Audious picks the DAC's sample format with the most bits at that rate. When exclusive mode ends, the device goes back to the format it had before.
  - Audious hands macOS 32-bit float samples, which carry 24 bits exactly, so files up to 24 bits reach the DAC unchanged. A 32-bit file keeps its top 24 bits (as on Linux, where Audious works in the same 24 bits).
  - The **Device check** row in the audio details says "confirmed by Core Audio" once macOS reports the device running at the track's rate. The sample format shown is the DAC's own when it holds fewer bits than Audious sends.
  - The volume slider moves the device's own volume when it has one (the one the menu bar's volume control uses), so the samples stay untouched. Otherwise it turns the samples down, which isn't bit-perfect; **Fixed volume** in Settings → Audio keeps it at 100%.
  - In shared mode, the status on Linux also says when PipeWire resamples the music. On macOS there is no such message: opening a track sets the device to the track's sample rate.
  - Devices are listed by name only, since Core Audio's ids are long internal strings. In the terminal player, `-x` takes part of the device's name.
- **Audio thread priority:** on Linux, Audious asks RealtimeKit to run its audio threads before other work. On a Mac it asks for nothing, since Core Audio already runs its own sound thread at real-time priority.
- **No media keys or Control Center** "Now Playing" controls yet (MPRIS, which provides them on Linux, doesn't exist on macOS).
- **Notifications when a track changes** are Mac notifications (new, not yet tested on a Mac). As on Linux, they show the title, artist, album and cover, have **Skip** and **Pause** buttons, stay away while the Audious window is in front, and can be turned off under **Settings → Playlist**. What's different:
  - They only work from `Audious.app` (step 6). Started with `cargo run`, Audious logs that they are unavailable and plays on.
  - macOS asks for permission the first time there is one to show. Change your answer, or the style, under **System Settings → Notifications → Audious**.
  - In the default banner style, macOS shows the buttons when you move the pointer over the notification, possibly behind an **Options** button.
  - Covers can be JPEG, PNG or GIF; with any other kind the notification comes without a picture.
- **Menus** are in the menu bar at the top of the screen: About, Settings and Quit under **Audious**, and the playlist (tab) commands under **File**. Mac menus can't show checkmarks, so on/off entries say what they will do ("Hide Visualizer" / "Show Visualizer", "Turn Shuffle On"). They can't be greyed out either: **Rescan Library** stays in the menu while a library or ReplayGain scan runs, and choosing it shows a notification saying which scan is in progress. `F10` and `⌥ F` don't open menus (`⌥ F` types `ƒ`, as usual).
- **Window:** macOS's own close, minimise and full-screen buttons (the "traffic lights") replace Audious's window buttons; full screen is the green button or **View → Enter Full Screen**.
- **Miniplayer** (new, not yet tested on a Mac): drag it by its top edge, where the title bar would be; on Linux the whole cover works. The track details and controls fade out once the mouse has been still for about four seconds, not as soon as it leaves the window.
- **Importing from Audacious** looks in `~/.config/audacious/` on a Mac too, as Audacious keeps its playlists and settings there on every system.
- **Color picker:** the eyedropper for the Blur Scope color (Settings → Customization → Visualizer) opens Apple's standard color panel.
- **Lyrics** use New York, the serif sister of the Mac's system font (or Georgia if New York can't be found).
- **Settings and playlists** are kept in `~/Library/Application Support/audious/` (your own themes go in its `themes/` folder) and the library cache in `~/Library/Caches/audious/`.

## Troubleshooting

| What you see | What to do |
|---|---|
| `cannot execute tool 'metal' due to missing Metal Toolchain` | Steps 1 and 2: the full Xcode, `xcodebuild -runFirstLaunch`, then `xcodebuild -downloadComponent MetalToolchain`. |
| `xcode-select: error: tool 'xcodebuild' requires Xcode` | The system is still using the Command Line Tools; run the `sudo xcode-select --switch …` line in step 2. |
| Build fails while compiling `opusic-sys` or libopus | CMake is missing: `brew install cmake` (step 3). |
| `command not found: brew` | Run the two lines Homebrew printed at the end of its install, or open a new Terminal window. |
| `command not found: cargo` | Run `. "$HOME/.cargo/env"` or open a new Terminal window (step 4). |
| `scan: ... Operation not permitted` | See [Music folder permission](#music-folder-permission). |
| "Apple could not verify…" when opening the app | See [Using the app on another Mac](#using-the-app-on-another-mac). |
| No notification when a track changes | Use `Audious.app` rather than `cargo run`, switch to another app (none appear while Audious is in front), and check **System Settings → Notifications → Audious** and that Focus (Do Not Disturb) is off. To see the reason macOS gives, run `/Applications/Audious.app/Contents/MacOS/Audious` in Terminal. |
| Build fails in `proc-macro-error2` (``extern crate `proc_macro` is private``) or in `block` ("static of uninhabited type") after updating Rust | Known problems in crates GPUI pulls in; the fixes are in the watch list in [`vendor/README.md`](../vendor/README.md). |

Still stuck? Open an issue with the full error message and the output of `sw_vers` and `rustc --version`.
