#!/usr/bin/env python3
"""Convert a Zed theme file into an Audious theme file.

Audious doesn't read Zed themes. This script is for refreshing the built-in themes in
crates/audious-gui/assets/themes/ from their upstream projects (see the README there), or for
turning any Zed theme into one you can put in ~/.config/audious/themes/.

    ./scripts/convert-zed-theme.py IN.json OUT.json [--source URL] [--licence TEXT]

Only the colours Audious uses are kept. The format is described in
crates/audious-gui/assets/themes/README.md.
"""

import argparse
import json
import sys

# Each Audious colour and the Zed keys it comes from, first match wins. Colours Audious works
# out from others (such as `secondary` or `table_head`) are left out, so a converted theme looks
# exactly as the Zed theme did when Audious still read Zed files.
COLOURS = [
	("foreground", ["text"]),
	("muted_foreground", ["text.muted"]),
	("primary", ["text.accent"]),
	("window_background", ["background"]),
	("background", ["editor.background"]),
	("sidebar", ["panel.background", "surface.background"]),
	("muted", ["element.background"]),
	("border", ["border"]),
	("list_hover", ["ghost_element.hover", "element.hover"]),
	("list_active", ["ghost_element.selected", "element.selected"]),
	("tab_bar", ["tab_bar.background"]),
	("title_bar", ["title_bar.background"]),
	("status_bar", ["status_bar.background"]),
	("popover", ["elevated_surface.background", "surface.background"]),
	("drop_target", ["drop_target.background"]),
	("success", ["success"]),
	("warning", ["warning"]),
	("danger", ["error"]),
]


HEX_DIGITS = set("0123456789abcdefABCDEF")


def clean_colour(value, where):
	"""`value` as "#rgb", "#rrggbb" or "#rrggbbaa", or None if it isn't a colour.

	A value that only lacks its "#" (a typo seen in upstream themes) is repaired, with a note.
	"""
	digits = value[1:] if value.startswith("#") else value
	if len(digits) not in (3, 6, 8) or not set(digits) <= HEX_DIGITS:
		print(f"  note: {where}: {value!r} isn't a colour, left out", file=sys.stderr)
		return None
	if not value.startswith("#"):
		print(f"  note: {where}: {value!r} has no '#', using '#{value}'", file=sys.stderr)
	return "#" + digits


def convert_theme(zed):
	"""One Zed theme (an entry of its "themes" list) as an Audious theme."""
	style = zed.get("style", {})
	colours = {}
	for ours, zed_keys in COLOURS:
		# The first key with a usable colour, like Audious did when it read Zed files.
		for key in zed_keys:
			if not isinstance(style.get(key), str):
				continue
			value = clean_colour(style[key], f"{zed['name']}: {key}")
			if value is not None:
				colours[ours] = value
				break
	return {
		"name": zed["name"],
		"appearance": "light" if zed.get("appearance") == "light" else "dark",
		"blur": style.get("background.appearance") == "blurred",
		"colors": colours,
	}


def main():
	parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
	parser.add_argument("input", help="Zed theme file")
	parser.add_argument("output", help="Audious theme file to write")
	parser.add_argument("--source", help="where the theme comes from (a URL)")
	parser.add_argument("--licence", help="licence and copyright line, e.g. 'MIT, Copyright ...'")
	args = parser.parse_args()

	with open(args.input, encoding="utf-8") as f:
		zed = json.load(f)
	themes = [convert_theme(t) for t in zed.get("themes", [])]
	if not themes:
		sys.exit(f"no themes found in {args.input}")

	out = {}
	if args.source:
		out["source"] = args.source
	if args.licence:
		out["licence"] = args.licence
	out["converted_from"] = "a Zed theme, by scripts/convert-zed-theme.py"
	out["themes"] = themes
	with open(args.output, "w", encoding="utf-8") as f:
		json.dump(out, f, indent="\t", ensure_ascii=False)
		f.write("\n")
	print(f"{args.output}: {', '.join(t['name'] for t in themes)}")


if __name__ == "__main__":
	main()
