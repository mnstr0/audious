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
Earth, and the rim of the far side that shows as the Moon wobbles (its "libration"), as a
CELLS x CELLS grid: each cell is the average brightness of the part of the Moon in it, so the
dark "seas" (maria) and the bright highlands show.

Seen straight on, the ground past the edge would be hidden behind the ground in front of it, so
the grid is a flattened map instead (Lambert's azimuthal equal-area projection): a point `a`
degrees round the Moon from the middle of the near side is `2 sin(a / 2)` Moon radii from the
middle of the grid. Every cell then covers the same area of ground.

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
# How far round the Moon from the middle of its near side the map goes (degrees): 90 is the edge
# seen straight on, and the wobble (up to 10) and the camera's place beside the Earth (up to 12)
# show a little more.
FURTHEST = 120.0
# How far that is from the middle of the grid (Moon radii).
REACH = 2.0 * math.sin(math.radians(FURTHEST / 2.0))
# The grid's size, across and down. The Moon is drawn a few dozen pixels across, so there is
# about a cell for every pixel even on a large screen.
CELLS = 84
# Points looked up across and down inside each cell, averaged into its brightness.
SAMPLES = 8
# The brightness this share of the near side's cells stay under becomes the brightest (255),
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
	"""A point on the flattened map, as `(east, north)` from the middle (Moon radii): sample
	`(sub_row, sub_column)` of cell `(row, column)`, rows from north to south."""
	east = -1.0 + 2.0 * (column + (sub_column + 0.5) / SAMPLES) / CELLS
	north = 1.0 - 2.0 * (row + (sub_row + 0.5) / SAMPLES) / CELLS
	return east * REACH, north * REACH


def brightness_at(grey, east, north):
	"""The map's brightness (0 to 255) at the point `(east, north)` of the flattened map, or
	`None` past the map's edge."""
	from_middle_squared = east * east + north * north
	if from_middle_squared > REACH * REACH:
		return None
	# Back from the flat map to the ball: how far the point is towards the Moon's east, its
	# north and the Earth.
	shrink = math.sqrt(1.0 - from_middle_squared / 4.0)
	toward_earth = 1.0 - from_middle_squared / 2.0
	longitude = math.degrees(math.atan2(east * shrink, toward_earth))
	latitude = math.degrees(math.asin(north * shrink))
	width, height = grey.size
	x = min(int((longitude + 180.0) / 360.0 * width), width - 1)
	y = min(int((90.0 - latitude) / 180.0 * height), height - 1)
	return grey.getpixel((x, y))


def cell_brightness(grey, row, column):
	"""The average brightness of cell `(row, column)`, or `None` if its middle is past the
	map's edge."""
	middle = face_point(row, column, (SAMPLES - 1) / 2, (SAMPLES - 1) / 2)
	if math.hypot(*middle) > REACH:
		return None
	found = []
	for sub_row in range(SAMPLES):
		for sub_column in range(SAMPLES):
			value = brightness_at(grey, *face_point(row, column, sub_row, sub_column))
			if value is not None:
				found.append(value)
	return sum(found) / len(found)


def face(grey):
	"""The map as rows of brightness from north to south, west to east: 1 to 255 on it, 0
	past its edge."""
	raw = [[cell_brightness(grey, row, column) for column in range(CELLS)] for row in range(CELLS)]
	middle_sample = (SAMPLES - 1) / 2
	# Going by the near side only (within 90 degrees of its middle, so the square root of 2).
	near_side = sorted(
		raw[row][column]
		for row in range(CELLS)
		for column in range(CELLS)
		if math.hypot(*face_point(row, column, middle_sample, middle_sample)) <= math.sqrt(2.0)
	)
	brightest = near_side[int(BRIGHTEST_SHARE * (len(near_side) - 1))]
	return [
		[0 if value is None else max(1, min(255, round(value * 255 / brightest))) for value in row]
		for row in raw
	]


def main():
	rows = face(load(sys.argv[1] if len(sys.argv) > 1 else None))
	table = ",\n".join("\t[" + ", ".join(str(value) for value in row) + "]" for row in rows)
	text = (
		"//! The Moon's near side, the face it always turns to the Earth, and the rim of the far\n"
		"//! side that shows as it wobbles, from NASA's CGI Moon Kit\n"
		"//! (NASA's Scientific Visualization Studio: visualizer Ernie Wright, USRA;\n"
		"//! scientist Noah Petro, NASA/GSFC), whose color map is adapted from the Lunar\n"
		"//! Reconnaissance Orbiter Camera team's Hapke Normalized WAC Mosaic (Arizona State\n"
		"//! University). NASA lets anyone re-use it, crediting NASA's Scientific Visualization\n"
		"//! Studio.\n"
		"//!\n"
		"//! Generated by `scripts/gen-earth-moon.py`; don't edit by hand. It is a flattened\n"
		f"//! map of {CELLS} by {CELLS} cells, rows from north to south and each row from west to east\n"
		"//! (with the Moon's north up, its east, where Mare Crisium is, is on the right). A point\n"
		"//! `a` degrees round the Moon from the middle of the near side is `2 sin(a / 2)` Moon\n"
		f"//! radii from the middle of the map, which goes {FURTHEST:.0f} degrees round; the edge we see is\n"
		"//! about 90. Each cell is the average brightness of the Moon in it, from 1 to 255 (the\n"
		"//! brightest highlands); 0 means the cell's middle is past the map's edge.\n"
		"\n"
		"/// How many cells [`MOON_FACE`] has across and down.\n"
		f"pub const MOON_FACE_CELLS: usize = {CELLS};\n"
		"\n"
		"/// How far the map goes from its middle to its edge (Moon radii).\n"
		f"pub const MOON_FACE_REACH: f32 = {REACH:.6f};\n"
		"\n"
		"/// The map's brightness, cell by cell (see the module's description).\n"
		f"pub const MOON_FACE: [[u8; MOON_FACE_CELLS]; MOON_FACE_CELLS] = [\n{table},\n];\n"
	)
	OUTPUT.write_text(text, encoding="utf-8")
	cells = sum(1 for row in rows for value in row if value)
	print(f"wrote {OUTPUT}: {cells} cells on the Moon")


if __name__ == "__main__":
	main()
