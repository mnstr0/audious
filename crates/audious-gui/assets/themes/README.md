# Built-in themes

Theme files built into the program (see `BUILT_IN_THEMES` in `src/theme.rs`). They are written
in Zed's theme file format, but Audious never reads anything from a Zed installation. A theme
file with the same name in `~/.config/audious/themes/` takes their place.

The files are byte-for-byte copies of the upstream repositories below (checked against them on
2026-12-07). Each is under the MIT licence; the full text is in the
`LICENSE-*` file next to it and in `THIRD-PARTY-NOTICES.md`.

| File | Themes | Source | Version | Licence |
|---|---|---|---|---|
| `catppuccin.json` | Catppuccin Latte, Frappé, Macchiato, Mocha | [catppuccin/zed](https://github.com/catppuccin/zed) (`catppuccin-mauve.json`) | 0.2.27 | `LICENSE-catppuccin`, Copyright (c) 2021 Catppuccin |
| `dracula.json` | Dracula, Dracula Solid, Dracula Light | [dracula/zed](https://github.com/dracula/zed) | `main` at `cc33f40` (after 1.1.2; fixes the "Dracula Light (Alucard)" name) | `LICENSE-dracula`, Copyright (c) 2023 Dracula Theme |
| `nightfox.json` | Nightfox, Dayfox, Dawnfox, Duskfox, Nordfox, Terafox, Carbonfox (opaque and blurred) | [cange/nightfox.zed](https://github.com/cange/nightfox.zed) (`nvim-nightfox.json`) | 0.10.6 | `LICENSE-nightfox`, Copyright (c) 2024 Christian Angermann |
| `tokyo-night.json` | Tokyo Night, Night Light, Storm, Moon | [ssaunderss/zed-tokyo-night](https://github.com/ssaunderss/zed-tokyo-night) | 0.10.0 | `LICENSE-tokyo-night`, Copyright (c) 2024 Austin Saunders |

`LICENSE-one-dark` is the licence of Zed's One Dark theme
([zed-industries/zed](https://github.com/zed-industries/zed/tree/main/assets/themes/one),
Copyright (c) 2014 GitHub Inc.), whose colours the fallback theme in `src/theme.rs` uses.

The About dialog credits every theme and shows these licence texts (MIT asks for the text to
go with every copy of the program).

To check or refresh a file, compare it with the file under `themes/` on the repository's
default branch (named in brackets in the Source column when it differs from ours).

To add a theme: put its Zed theme file and licence here, add an entry to `BUILT_IN_THEMES`
(the About dialog lists that automatically), and credit it in `THIRD-PARTY-NOTICES.md`.
