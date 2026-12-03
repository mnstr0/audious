# Icons

- Most icons are from [Lucide](https://lucide.dev), under the ISC licence in `LICENSE-LUCIDE`.
- `window-minimize.svg`, `window-maximize.svg`, `window-restore.svg` and `window-close.svg`
  are drawn for this app (the title bar's window buttons).

GPUI tints every icon with the surrounding text colour, so the stroke colour in the files
doesn't matter. To add an icon, put the SVG here, add it to `IconName` in
`src/ui/icon.rs` and to `ICON_FILES` in `src/ui/assets.rs`.
