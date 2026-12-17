# Icons

- Most icons are from [Lucide](https://lucide.dev), under the ISC licence in `LICENSE-LUCIDE`.
- `window-minimize.svg`, `window-maximize.svg`, `window-restore.svg`, `window-close.svg`,
  `maximize-2.svg` and `minimize-2.svg` are drawn for this app (the title bar's window
  buttons). They share one style: a 1.5 stroke inside the middle 12×12 of the 24×24 box, so
  they look like a set. A test in `src/ui/title_bar.rs` checks the stroke width.
  The minimise, maximise, restore and close shapes follow KDE Plasma's Breeze window
  decoration: a down chevron, an up chevron, a diamond and an X.

- `pipette-off.svg` is Lucide's `pipette` with a diagonal slash added, in the style of
  Lucide's other "off" icons (`m2 2 20 20`). Lucide has no crossed-out eyedropper of its own.

GPUI tints every icon with the surrounding text colour, so the stroke colour in the files
doesn't matter. To add an icon, put the SVG here and add a `Name => "file.svg",` line to
the `icons!` list in `src/ui/icon.rs`.
