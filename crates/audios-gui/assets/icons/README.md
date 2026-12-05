# Icons

- Most icons are from [Lucide](https://lucide.dev), under the ISC licence in `LICENSE-LUCIDE`.
- `window-minimize.svg`, `window-maximize.svg`, `window-restore.svg`, `window-close.svg`,
  `maximize-2.svg` and `minimize-2.svg` are drawn for this app (the title bar's window
  buttons). They share one style: a 1.5 stroke inside the middle 12×12 of the 24×24 box, so
  they look like a set. A test in `src/ui/title_bar.rs` checks the stroke width.
  The minimise, maximise, restore and close shapes follow KDE Plasma's Breeze window
  decoration: a down chevron, an up chevron, a diamond and an X.

GPUI tints every icon with the surrounding text colour, so the stroke colour in the files
doesn't matter. To add an icon, put the SVG here, add it to `IconName` in
`src/ui/icon.rs` and to `ICON_FILES` in `src/ui/assets.rs`.
