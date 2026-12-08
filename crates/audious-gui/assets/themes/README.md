# Themes

The colour themes built into the program (listed in `BUILT_IN_THEMES` in `src/theme.rs`). Your
own themes go in `~/.config/audious/themes/`, in the same format; a theme there replaces a
built-in theme with the same name.

## The theme format

A theme file is JSON (comments and trailing commas are allowed) holding one or more themes:

```json
{
	"source": "https://example.com/my-theme",
	"licence": "MIT, Copyright (c) 2026 Me",
	"themes": [
		{
			"name": "My Theme",
			"appearance": "dark",
			"blur": false,
			"colors": {
				"foreground": "#dce0e5",
				"window_background": "#3b414d",
				"primary": "#74ade8ff"
			}
		}
	]
}
```

- `name` and `appearance` (`"dark"` or `"light"`) are required.
- `blur` (optional, default `false`): blur the desktop behind see-through colours.
- `colors`: any of the names below, as `#rgb`, `#rrggbb` or `#rrggbbaa` (the last two digits
  are opacity). Leave a colour out and it is worked out from the one in the "If left out"
  column, so a theme can be as short as a few colours.
- `source`, `licence` and `converted_from` at the top only describe the file.

Anything else (a misspelt key, a colour that isn't valid) is reported in the log
(`RUST_LOG=warn`), and the rest of the theme still loads.

| Colour | Paints | If left out |
|---|---|---|
| `foreground` | Normal text | off-white (dark themes) or dark grey (light) |
| `muted_foreground` | Secondary text: durations, hints, labels | `foreground`, 70% opacity |
| `primary` | Accent: the playing track, the visualizer, links | `foreground` |
| `primary_track` | Soft accent wash: unplayed part of the seek bar | `primary`, 20% opacity |
| `window_background` | The window behind everything | dark grey (dark themes) or off-white (light) |
| `background` | Main area: the track list | `window_background` |
| `sidebar` | Side panels (library, docks) | `window_background` |
| `sidebar_border` | Edges of side panels | `border` |
| `muted` | Subtle fills, e.g. a slider's track | `sidebar` |
| `secondary` | Secondary controls | `muted` |
| `border` | Lines between areas | `muted_foreground`, 30% opacity |
| `list_hover` | A list row under the mouse | `foreground`, 8% opacity |
| `list_active` | The selected list row | `foreground`, 15% opacity |
| `tab_bar` | The playlist tab strip | `sidebar` |
| `tab_active` | The selected tab | `primary_track` |
| `table_head` | Track list column titles | `tab_bar` |
| `table_head_foreground` | Text of the column titles | `muted_foreground` |
| `table_hover` | A track row under the mouse | `list_hover` |
| `table_active` | The selected track row | `list_active` |
| `title_bar` | The window's title bar | `window_background` |
| `status_bar` | The status bar at the bottom | `window_background` |
| `status_bar_border` | Top edge of the status bar | `border` |
| `popover` | Popups and menus | `sidebar` |
| `popover_foreground` | Text in popups and menus | `foreground` |
| `drop_target` | Highlight while files are dragged over the window | `primary`, 20% opacity |
| `success` | "It worked" | a soft green |
| `warning` | "Careful" | a soft amber |
| `danger` | "Something went wrong" | a soft red |

## Built-in themes

Each was converted from its project's Zed theme with `scripts/convert-zed-theme.py`, which
keeps only the colours Audious uses, so these are modified versions of the originals. Each is
under the MIT licence; the full text is in the `LICENSE-*` file next to it, in
`THIRD-PARTY-NOTICES.md`, and in the app under About → Show licence texts.

| File | Themes | Converted from | Version | Licence |
|---|---|---|---|---|
| `catppuccin.json` | Catppuccin Latte, Frappé, Macchiato, Mocha | [catppuccin/zed](https://github.com/catppuccin/zed) `themes/catppuccin-mauve.json` | 0.2.27 | `LICENSE-catppuccin`, Copyright (c) 2021 Catppuccin |
| `dracula.json` | Dracula, Dracula Solid, Dracula Light (Alucard) | [dracula/zed](https://github.com/dracula/zed) `themes/dracula.json` | `main` at `cc33f40` (after 1.1.2) | `LICENSE-dracula`, Copyright (c) 2023 Dracula Theme |
| `nightfox.json` | Nightfox, Dayfox, Dawnfox, Duskfox, Nordfox, Terafox, Carbonfox (opaque and blurred) | [cange/nightfox.zed](https://github.com/cange/nightfox.zed) `themes/nvim-nightfox.json` | 0.10.6 | `LICENSE-nightfox`, Copyright (c) 2024 Christian Angermann |
| `one.json` | One Dark, One Light | [zed-industries/zed](https://github.com/zed-industries/zed/tree/main/assets/themes/one) `assets/themes/one/one.json` | `main` at `a3f6ef2` | `LICENSE-one`, Copyright (c) 2014 GitHub Inc. |
| `tokyo-night.json` | Tokyo Night, Night Light, Storm, Moon | [ssaunderss/zed-tokyo-night](https://github.com/ssaunderss/zed-tokyo-night) `themes/tokyo-night.json` | 0.10.0 | `LICENSE-tokyo-night`, Copyright (c) 2024 Austin Saunders |

Tokyo Night Light's upstream accent colour is written `"0f4b6e"`, without its `#`; the
converter repairs it to `#0f4b6e`.

## Refreshing or adding a theme

1. Download the project's Zed theme file (the path is in the table above).
2. Convert it, for example:
   ```bash
   ./scripts/convert-zed-theme.py dracula-upstream.json crates/audious-gui/assets/themes/dracula.json \
   	--source https://github.com/dracula/zed --licence "MIT, Copyright (c) 2023 Dracula Theme"
   ```
3. For a new theme, also add its licence here as `LICENSE-<name>`, an entry to
   `BUILT_IN_THEMES` (the About dialog lists it from there), and a credit in
   `THIRD-PARTY-NOTICES.md`.
4. `cargo test` checks that every built-in file loads without problems and carries its licence.
