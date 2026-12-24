# Keyboard shortcuts (GUI)

The player is built to be used with the left hand resting on `W A S D`, with `Shift`, `Ctrl` and `Alt` under the little finger and thumb.

- **Every arrow key has a WASD twin** that does the same thing: `W` = `↑`, `A` = `←`, `S` = `↓`, `D` = `→`.
- **Modifiers mean the same thing everywhere.** On its own a key moves, `Shift` turns it into a player control, `Alt` moves the keyboard around the window or moves things (`Alt + Shift + W` / `S` moves the selected tracks).
- **No clashes with KDE Plasma.** Nothing uses `Meta` or `Ctrl + Alt`, or any other shortcut Plasma sets up out of the box, and a test keeps it that way.

Help → View Keybinds… (`Shift + F1`) shows the full list inside the app.

On macOS, read `Ctrl` in these tables as `⌘ Cmd` (`⌘ O` opens files, `⌘ Q` quits). `F10` and `Alt + F` don't open the menus there, since the menus live in the system menu bar (see [What's different on macOS](MACOS.md#whats-different-on-macos)).

## The WASD grid

| | `W` / `S` (`↑` / `↓`) | `A` / `D` (`←` / `→`) |
|---|---|---|
| **On its own** | Select the track above / below (loops round at either end) | Seek backward / forward 5 s |
| **`Shift`** | Volume up / down | Previous / next track |
| **`Alt`** | Focus the playlist tabs / back to the tracks | Focus the side panel (library or playlists) / the playlist |
| **`Alt + Shift`** | Move the selected tracks up / down | |

## Playback

| Shortcut | Action |
|---|---|
| `Space` | Play / pause |
| `Shift + Space` | Stop |
| `Shift + F` | Play the shown playlist: from the track it was left on (marked with a pause icon), otherwise from the top (from a random track with shuffle on). Does nothing on the playlist already playing. In the playlists panel it plays the highlighted playlist instead (see [Playlists panel](#playlists-panel)) |
| `V` | Mute / unmute |
| `R` | Repeat: off, playlist, track |
| `Shift + R` | Shuffle on / off (with shuffle on, a playlist started from the top opens on a random track) |

## Tracks and playlists

| Shortcut | Action |
|---|---|
| `F` or `Enter` | Play the selected track |
| `X` or `Delete` | Remove the selected tracks |
| `Ctrl + Z` / `Ctrl + Shift + Z` | Undo / redo removing or pasting tracks, and moving a playlist (with a drag or the playlists panel), newest first. Closing a playlist isn't undone (use `Ctrl + Shift + T`) and clears this history |
| `Ctrl + C` / `Ctrl + V` | Copy the selected tracks / paste them into any playlist |
| `Ctrl + A` | Select all (in the library: every row shown) |
| `C` | Back to the playlist from any panel, scrolled to the playing track (not while typing, or in a popup or menu) |
| `Ctrl + F` | Find a track |
| `Alt + Q` / `Alt + E` | Move the selected tracks to the previous / next playlist |
| `Alt + O` | Sort menu: pick a column to sort by (again for the other direction) |
| `Q` / `E` (`Ctrl + PgUp` / `PgDn`) | Previous / next playlist |
| `Shift + Q` / `Shift + E` (`Ctrl + Shift + PgUp` / `PgDn`) | Move the playlist tab left / right |
| `Ctrl + T` | New playlist |
| `Ctrl + W` | Close playlist (`Ctrl + Shift + T` brings it back) |
| `Ctrl + Shift + T` | Reopen the last closed playlist (closed with `Ctrl + W`, its tab's ✕ or the playlists panel) |
| `F2` | Rename playlist |
| `Ctrl + E` or `Ctrl + Shift + P` | Find a playlist by name |
| `Ctrl + Shift + F` | Find and play a release (`Enter` plays it, or `↓` then `F` / `Space`) |

## Dragging tracks

| Mouse | Action |
|---|---|
| Drag within a playlist | Move the tracks to where they're dropped |
| Drag to another playlist (onto its tab, or into it once hovering the tab has opened it) | Copy the tracks there; the first playlist keeps them |
| `Shift` + drag to another playlist (hold `Shift` as you let go) | Move the tracks there instead |

## Library

In the library list, `W A S D` move around instead of seeking. To search, press `Alt + W` (or click the search box) and type; `Alt + S`, `Esc` or `↓` goes back to the list.

| Shortcut | Action |
|---|---|
| `W` / `S` (`↑` / `↓`) | Move the highlight |
| `D` / `A` (`→` / `←`) | Open an artist or release / close it, or go up a level |
| `W` (`↑`) on the top row | Go up to the releases / artists / tracks / sort buttons: `A` / `D` (`←` / `→`) pick one, `F` or `Enter` uses it, `S` (`↓`) or `Esc` goes back to the list |
| `Alt + W` | Go to the search box |
| `Alt + S` | Leave the search box, back to the list |
| `Ctrl + →` / `Ctrl + ←` | Open / close all of them |
| `F` or `Enter` | Play |
| `Alt + E` or `Ctrl + Enter` | Add to the current playlist (also in the history view) |
| `Ctrl + ↓` | Go to the Add / New Playlist bar (when several rows are picked) |
| `Alt + 1` / `2` / `3` | Show releases / artists / tracks |
| `Alt + O` | Sort menu: library order, A–Z or Z–A |
| `Esc` | Leave the search box |

## Playlists panel

`Ctrl + P` shows every playlist, one per row in tab order, where the library goes (only one of the two is open at a time). The usual track keys act on its rows. A row can also be dragged up or down to move the playlist, and its ✕ deletes it. Opening either panel with its shortcut (`Ctrl + B` or `Ctrl + P`) gives it the keyboard straight away.

| Shortcut | Action |
|---|---|
| `W` / `S` (`↑` / `↓`) | Move the highlight |
| `Alt + Shift + W` / `Alt + Shift + S` (`Alt + Shift + ↑` / `↓`) | Move the highlighted playlist up / down (its tab moves left / right) |
| `F`, `Enter` or `Shift + F` | Play the highlighted playlist from where it was paused (carries on if it is already playing, otherwise from the top), and scroll to its tab and track |
| `X` or `Delete` | Delete the highlighted playlist (`Ctrl + Shift + T` brings it back) |

## Focus, view and popups

| Shortcut | Action |
|---|---|
| `Tab` | Switch focus between the playlist and the side panel (library or playlists) |
| `Alt + A` / `Alt + D` (`Alt + ←` / `→`) | Focus the side panel / the playlist |
| `Alt + W` (`Alt + ↑`) | Focus the playlist tabs (when shown; in the library list, only `Alt + ↑`, as `Alt + W` goes to the search box): `A` / `D` (`←` / `→`) switch playlist, `X` or `Delete` closes it |
| `S` or `↓` | From the tabs, go to the first track |
| `Alt + S` (`Alt + ↓`) | From the tabs, go back to the track last selected in that playlist (the first track if there is none) |
| `Shift + Tab` | Show which panel has focus |
| `F10` or `Alt + F` | Open the menus |
| `F1` | Command palette |
| `Shift + F1` | List of every shortcut |
| `Ctrl + B` | Show / hide the library (in place of the playlists panel) |
| `Ctrl + P` | Show / hide the playlists panel (in place of the library) |
| `Ctrl + Shift + B` | Show / hide the now-playing panel |
| `Ctrl + Shift + V` | Show / hide the visualizer |
| `Shift + V` | Change the visualizer (opens the list, scrolled to the one in use; needs the visualizer shown) |
| `Shift + T` | Change the theme (opens the list, scrolled to the one in use; ↑/↓ preview, Esc puts the old one back) |
| `F11` | Full screen |
| `Shift + F11` | Full-screen visualizer |
| `Ctrl + Shift + M` | Miniplayer, or back to the normal window (`Esc` also leaves it; double-clicking the cover does both) |
| `Esc` | Leave the full-screen visualizer |
| `L` | Show the lyrics in place of the cover, or the cover again (when the track has lyrics) |
| `Ctrl + O` | Open files |
| `Ctrl + Shift + S` | Settings |
| `Ctrl + Shift + E` | Effects |
| `Ctrl + Shift + Q` | Equalizer |
| `Ctrl + Shift + G` | ReplayGain |
| `Ctrl + Shift + D` | Choose the output device |
| `Ctrl + Shift + X` | Exclusive output on / off |
| `Ctrl + Q` | Quit |

## Inside menus and popups

| Shortcut | Action |
|---|---|
| `W` / `S` (`↑` / `↓`) | Previous / next setting or menu entry |
| `A` / `D` (`←` / `→`) | Change a value; in the menu bar, move to the next menu |
| `Q` / `E` | Previous / next Settings page |
| `F`, `Space` or `Enter` | Switch on / off, open a drop-down, pick an entry |
| `Tab` / `Shift + Tab` | Next / previous control |
| `Esc` | Close |

On the Equalizer's upright band sliders the keys swap round: `W` / `S` (`↑` / `↓`) raise / lower the band and `A` / `D` (`←` / `→`) move to the neighbouring band.

While a popup or menu is open, the single-key player shortcuts are switched off, so a key the popup doesn't use never seeks, mutes or removes tracks behind it. `Ctrl` and function-key shortcuts still work. In the licence texts popup, `W` / `S` scroll the text.

The bindings live in [`crates/audious-gui/src/actions.rs`](../crates/audious-gui/src/actions.rs) (app-wide) and the widget files in [`crates/audious-gui/src/ui/`](../crates/audious-gui/src/ui/) (menus and popups).
