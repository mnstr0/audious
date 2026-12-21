#!/usr/bin/env python3
"""Generate crates/audious-gui/src/earth_lights.rs from NASA's Black Marble 2016.

Black Marble 2016 is NASA's cloud-free picture of the Earth at night: the light that towns,
roads, harbours and gas flares shine up into the sky, as the Suomi NPP satellite's VIIRS
instrument saw it through 2016. This script reads its greyscale world map, one pixel every
0.1 degrees, as published by NASA's Earth Observatory ("NASA Earth Observatory images by
Joshua Stevens, using Suomi NPP VIIRS data from Miguel Román, NASA's Goddard Space Flight
Center"). Earth Observatory images are free to re-use, including commercially; NASA asks
to be credited.

From the map it works out two things for the Earth visualizer:
- Towns: the brightest spots, at least SPACING degrees apart, each in its true place.
- Threads: thin lines joining neighbouring towns into a web, only where the map itself shows
  light the whole way from one to the other. Nothing is filled in across the dark. Where
  several towns are close together, two are joined when no third makes a better stop between
  them, and brighter ways count as shorter.

Needs Pillow (`pacman -S python-pillow`, or `pip install pillow`) to read the GeoTIFF.

Usage (from the repository root):
    python3 scripts/gen-earth-lights.py                 # download, then write the file
    python3 scripts/gen-earth-lights.py BLACKMARBLE.tif  # use a downloaded file instead
Then run `cargo fmt` to lay the numbers out in the usual style.
"""

import io
import math
import sys
import urllib.request
from pathlib import Path

from PIL import Image, ImageFilter

SOURCE = (
	"https://assets.science.nasa.gov/content/dam/science/esd/eo/images/imagerecords/"
	"144000/144897/BlackMarble_2016_01deg_gray_geo.tif"
)
OUTPUT = Path(__file__).resolve().parent.parent / "crates/audious-gui/src/earth_lights.rs"
# The map's pixels are this many degrees across, starting at 180 degrees west and 90 north.
PIXEL = 0.1
# The dimmest pixel (0 to 255) that can be a town. Lower finds more villages, but every town
# and thread has to be drawn on every frame.
DIMMEST = 20
# The closest two towns can be, and the longest a thread can be (degrees).
SPACING = 0.25
REACH = 1.0
# A pixel this bright counts as fully lit along a thread. One below DARK counts as unlit, and
# no thread crosses it.
LIT = 40
DARK = 8


def load(path):
	"""The Black Marble map, from `path` or downloaded."""
	if path:
		return Image.open(path)
	with urllib.request.urlopen(SOURCE) as response:
		return Image.open(io.BytesIO(response.read()))


class Towns:
	"""The towns found so far, kept by the whole degree they are in, to find neighbours fast."""

	def __init__(self):
		self.places = []
		self.cells = {}

	def add(self, lon, lat):
		cell = (math.floor(lon), math.floor(lat))
		self.cells.setdefault(cell, []).append(len(self.places))
		self.places.append((lon, lat))

	def near(self, lon, lat, reach):
		"""Each town closer than `reach` degrees, as `(its number, how far it is)`."""
		# Degrees of longitude get narrower towards the poles.
		narrow = max(math.cos(math.radians(lat)), 0.1)
		down, across = math.ceil(reach), math.ceil(reach / narrow)
		for y in range(math.floor(lat) - down, math.floor(lat) + down + 1):
			for x in range(math.floor(lon) - across, math.floor(lon) + across + 1):
				for town in self.cells.get((x, y), ()):
					other = self.places[town]
					distance = math.hypot((other[0] - lon) * narrow, other[1] - lat)
					if distance < reach:
						yield town, distance


def find_towns(values, width):
	"""The brightest pixels that aren't too close to a brighter one."""
	towns = Towns()
	bright = [i for i, value in enumerate(values) if value >= DIMMEST]
	bright.sort(key=lambda i: (-values[i], i))
	for i in bright:
		lon = -180 + (i % width + 0.5) * PIXEL
		lat = 90 - (i // width + 0.5) * PIXEL
		if next(towns.near(lon, lat, SPACING), None) is None:
			towns.add(lon, lat)
	return towns


def route(start, end, distance, values, width):
	"""How long the way between two towns counts as, and how lit it is (0 to 1), or `None`
	if any of it is dark."""
	steps = max(2, math.ceil(distance / PIXEL * 1.5))
	lit = 0
	for step in range(1, steps):
		share = step / steps
		lon = start[0] + (end[0] - start[0]) * share
		lat = start[1] + (end[1] - start[1]) * share
		at = int((90 - lat) / PIXEL) * width + int((lon + 180) / PIXEL)
		if values[at] < DARK:
			return None
		lit += min(1, values[at] / LIT)
	lit /= steps - 1
	return distance * (1.8 - lit), lit


def find_threads(towns, values, width):
	"""The threads, as `(town, town, how lit the way is)`."""
	routes = [{} for _ in towns.places]
	for a, place in enumerate(towns.places):
		for b, distance in towns.near(*place, REACH):
			if b > a:
				found = route(place, towns.places[b], distance, values, width)
				if found:
					routes[a][b] = routes[b][a] = found
	threads = []
	for a, ways in enumerate(routes):
		for b, (length, lit) in ways.items():
			better_stop = any(
				first < length and stop in routes[b] and routes[b][stop][0] < length
				for stop, (first, _) in ways.items()
			)
			if b > a and not better_stop:
				threads.append((a, b, lit))
	return threads


def main():
	image = load(sys.argv[1] if len(sys.argv) > 1 else None).getchannel(0)
	width = image.width
	values = image.tobytes()
	towns = find_towns(values, width)
	threads = find_threads(towns, values, width)
	# A town is as bright as the 3 by 3 pixels round it, so a big city outshines a lone lamp.
	around = image.filter(ImageFilter.BoxBlur(1)).tobytes()
	rows = []
	for lon, lat in towns.places:
		at = int((90 - lat) / PIXEL) * width + int((lon + 180) / PIXEL)
		rows.append(f"[{round(lon * 100)}, {round(lat * 100)}, {round(around[at] * 100 / 255)}]")
	ends = ", ".join(f"{a}, {b}, {round(lit * 100)}" for a, b, lit in threads)
	text = (
		"//! The Earth's lights at night, from NASA's Black Marble 2016 (NASA Earth Observatory\n"
		"//! images by Joshua Stevens, using Suomi NPP VIIRS data from Miguel Román, NASA's\n"
		"//! Goddard Space Flight Center), which NASA lets anyone re-use, crediting NASA.\n"
		"//!\n"
		"//! Generated by `scripts/gen-earth-lights.py`; don't edit by hand. The towns are the\n"
		f"//! map's brightest spots, at least {SPACING} degrees apart. A thread joins two\n"
		"//! neighbouring towns only where the map shows light the whole way between them.\n"
		"\n"
		"/// Every town, brightest spot first, as `[longitude, latitude, brightness]`: its place in\n"
		"/// hundredths of a degree, and its brightness in hundredths of the map's brightest.\n"
		f"pub const TOWNS: &[[i16; 3]] = &[{', '.join(rows)}];\n"
		"\n"
		"/// The threads of light joining neighbouring towns, three numbers each: the two towns\n"
		"/// (their places in [`TOWNS`]), and how lit the way between them is, in hundredths.\n"
		f"pub const THREADS: &[u16] = &[{ends}];\n"
	)
	OUTPUT.write_text(text, encoding="utf-8")
	print(f"wrote {OUTPUT}: {len(rows)} towns, {len(threads)} threads")


if __name__ == "__main__":
	main()
