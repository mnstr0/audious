#!/usr/bin/env python3
"""Generate crates/audious-gui/src/earth_moon.rs from NASA's CGI Moon Kit.

The CGI Moon Kit is NASA's Scientific Visualization Studio's map of the whole Moon for 3D
artists (https://svs.gsfc.nasa.gov/4720; visualizer Ernie Wright (USRA), scientist Noah
Petro (NASA/GSFC)). Its color map is adapted from the Lunar Reconnaissance Orbiter Camera
team's Hapke Normalized WAC Mosaic (Arizona State University), built from over 100,000 of
LRO's Wide Angle Camera images. NASA's images are generally free to re-use, including
commercially; NASA asks to be credited ("NASA's Scientific Visualization Studio").

This script reads the smallest color map (1024 x 512 pixels, longitude 0 in the middle, east
to the right, north up) and works out the Moon's near side, the face it always turns to the
Earth, as a CELLS x CELLS grid seen straight on: each cell is the average brightness of the
part of the Moon behind it, so the dark "seas" (maria) and the bright highlands show.

Needs Pillow (`pacman -S python-pillow`, or `pip install pillow`) to read the JPEG.

Usage (from the repository root):
    python3 scripts/gen-earth-moon.py                          # download, then write the file
    python3 scripts/gen-earth-moon.py lroc_color_poles_1k.jpg  # use a downloaded file instead
Then run `cargo fmt` to lay the numbers out in the usual style.
"""

import io
import math
import sys
import urllib.request
from pathlib import Path

from PIL import Image

SOURCE = (
	"https://assets.science.nasa.gov/content/dam/science/cds/svs/a000000/a004700/a004720/"
	"lroc_color_poles_1k.jpg"
)
OUTPUT = Path(__file__).resolve().parent.parent / "crates/audious-gui/src/earth_moon.rs"
# The grid's size, across and down. The Moon is drawn a few dozen pixels across, so there is
# about a cell for every pixel even on a large screen.
CELLS = 48
# Points looked up across and down inside each cell, averaged into its brightness.
SAMPLES = 8
# The brightness this share of the face's points stay under becomes the brightest (255),
# so a few bright young craters don't make everything else dim.
BRIGHTEST_SHARE = 0.99


def load(path):
	"""The Moon Kit's color map, from `path` or downloaded, in greys."""
	if path:
		image = Image.open(path)
	else:
		with urllib.request.urlopen(SOURCE) as response:
			image = Image.open(io.BytesIO(response.read()))
	return image.convert("L")


def face_point(row, column, sub_row, sub_column):
	"""A point on the face seen straight on, as `(east, north)` from -1 to 1: sample
	`(sub_row, sub_column)` of cell `(row, column)`, rows from north to south."""
	east = -1.0 + 2.0 * (column + (sub_column + 0.5) / SAMPLES) / CELLS
	north = 1.0 - 2.0 * (row + (sub_row + 0.5) / SAMPLES) / CELLS
	return east, north


def brightness_at(grey, east, north):
	"""The map's brightness (0 to 255) where the face point `(east, north)` lies on the Moon,
	or `None` past the Moon's edge."""
	toward_earth_squared = 1.0 - east * east - north * north
	if toward_earth_squared < 0.0:
		return None
	longitude = math.degrees(math.atan2(east, math.sqrt(toward_earth_squared)))
	latitude = math.degrees(math.asin(north))
	width, height = grey.size
	x = min(int((longitude + 180.0) / 360.0 * width), width - 1)
	y = min(int((90.0 - latitude) / 180.0 * height), height - 1)
	return grey.getpixel((x, y))


def cell_brightness(grey, row, column):
	"""The average brightness of cell `(row, column)`, or `None` if its middle is past the
	Moon's edge."""
	middle = face_point(row, column, (SAMPLES - 1) / 2, (SAMPLES - 1) / 2)
	if middle[0] ** 2 + middle[1] ** 2 > 1.0:
		return None
	found = []
	for sub_row in range(SAMPLES):
		for sub_column in range(SAMPLES):
			value = brightness_at(grey, *face_point(row, column, sub_row, sub_column))
			if value is not None:
				found.append(value)
	return sum(found) / len(found)


def face(grey):
	"""The near side as rows of brightness from north to south, west to east: 1 to 255 on
	the Moon, 0 past its edge."""
	raw = [[cell_brightness(grey, row, column) for column in range(CELLS)] for row in range(CELLS)]
	on_moon = sorted(value for row in raw for value in row if value is not None)
	brightest = on_moon[int(BRIGHTEST_SHARE * (len(on_moon) - 1))]
	return [
		[0 if value is None else max(1, min(255, round(value * 255 / brightest))) for value in row]
		for row in raw
	]


def main():
	rows = face(load(sys.argv[1] if len(sys.argv) > 1 else None))
	table = ",\n".join("\t[" + ", ".join(str(value) for value in row) + "]" for row in rows)
	text = (
		"//! The Moon's near side, the face it always turns to the Earth, from NASA's CGI Moon\n"
		"//! Kit (NASA's Scientific Visualization Studio: visualizer Ernie Wright, USRA;\n"
		"//! scientist Noah Petro, NASA/GSFC), whose color map is adapted from the Lunar\n"
		"//! Reconnaissance Orbiter Camera team's Hapke Normalized WAC Mosaic (Arizona State\n"
		"//! University). NASA lets anyone re-use it, crediting NASA's Scientific Visualization\n"
		"//! Studio.\n"
		"//!\n"
		"//! Generated by `scripts/gen-earth-moon.py`; don't edit by hand. The face is seen\n"
		f"//! straight on as a grid of {CELLS} by {CELLS} cells, rows from north to south and each\n"
		"//! row from west to east (with the Moon's north up, its east, where Mare Crisium is,\n"
		"//! is on the right). Each cell is the average brightness of the Moon behind it, from 1\n"
		"//! to 255 (the brightest highlands); 0 means the cell's middle is past the Moon's edge.\n"
		"\n"
		"/// How many cells [`MOON_FACE`] has across and down.\n"
		f"pub const MOON_FACE_CELLS: usize = {CELLS};\n"
		"\n"
		"/// The near side's brightness, cell by cell (see the module's description).\n"
		f"pub const MOON_FACE: [[u8; MOON_FACE_CELLS]; MOON_FACE_CELLS] = [\n{table},\n];\n"
	)
	OUTPUT.write_text(text, encoding="utf-8")
	cells = sum(1 for row in rows for value in row if value)
	print(f"wrote {OUTPUT}: {cells} cells on the Moon")


if __name__ == "__main__":
	main()
