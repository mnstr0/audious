#!/usr/bin/env python3
"""Generate the Earth visualizer's snow and the heights of its ice sheets from NOAA's ETOPO 2022.

ETOPO 2022 (NOAA National Centers for Environmental Information, 2022: ETOPO 2022 15
Arc-Second Global Relief Model, https://doi.org/10.25921/fd45-gt74) gives the height of the
ground, or of the ice on top of it. It may be used and redistributed for free. This script asks
NOAA's ERDDAP server for every 20th of its points (one every twelfth of a degree).

It writes two files in crates/audious-gui:
- src/earth_snow.rs: the outlines of the snow on the mountains, in the format of
  `earth_land.rs`: all of it, and the parts where it lies thick;
- assets/earth/ice-heights.png: a map with a square every quarter degree, from the north pole
  down and from longitude -180 eastwards, like the maps in `earth_maps.rs`. Red and green
  together (256 * red + green) are the square's average height (metres), but only on the ice
  sheets and just round them; elsewhere 0, which keeps the file small.

Needs Pillow (`pacman -S python-pillow`, or `pip install pillow`), and `earth_land.rs` for the
outlines of the ice sheets.

Usage (from the repository root):
    python3 scripts/gen-earth-ice.py                 # download (about 40 MB), then write them
    python3 scripts/gen-earth-ice.py BAND.dods ...   # use downloaded files instead
"""

import re
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

from earth_tracing import area, contours, etopo_points, straightened

CRATE = Path(__file__).resolve().parent.parent / "crates/audious-gui"
LAND = CRATE / "src/earth_land.rs"
HEIGHTS = CRATE / "assets/earth/ice-heights.png"
SNOW = CRATE / "src/earth_snow.rs"
PER_DEGREE = 4
COLUMNS, ROWS = 360 * PER_DEGREE, 180 * PER_DEGREE
# The snow is traced on a finer grid: a square for each point.
FINE = 12
FINE_COLUMNS, FINE_ROWS = 360 * FINE, 180 * FINE
# Where snow lies all year: above this height (metres) at each latitude (south is negative). It
# is highest not at the equator but in the dry belts beside the tropics, where little snow
# falls, so the high but dry plateau of Tibet is mostly bare. Further from the equator, the
# south is snowier than the north. These are round numbers of our own.
SNOWLINE = [
	(-70, 600),
	(-50, 1100),
	(-40, 2300),
	(-33, 4000),
	(-26, 5500),
	(-18, 5100),
	(-8, 4600),
	(0, 4600),
	(12, 5000),
	(22, 5700),
	(33, 5600),
	(42, 3700),
	(47, 2450),
	(60, 1600),
	(70, 900),
]
# Snow starts this far (metres) below the snowline, and covers everything this far above it.
PATCHY = (500, 600)
# The snow cover (0 to 255, blurred by this many squares) is traced where it reaches these: all
# the snow, and thick snow. Patches smaller than this (square degrees) are left out, and outlines
# are straightened where they stray less than this (degrees) from a straight line.
SNOW_BLUR = 1.5
COVERS = [45, 92]
SMALLEST = [0.06, 0.035]
STRAIGHTEN = 0.045
# All land south of this latitude is under the ice sheet.
ANTARCTICA = -60
# How many squares round the ice also keep their heights, so slopes at the edge are
# right.
ROUND = 3


def snowline(lat):
	"""How high (metres) the land must be for snow to lie all year at latitude `lat`."""
	lat = min(max(lat, SNOWLINE[0][0]), SNOWLINE[-1][0])
	for (south, a), (north, b) in zip(SNOWLINE, SNOWLINE[1:]):
		if lat < north:
			return a + (b - a) * (lat - south) / (north - south)
	return SNOWLINE[-1][1]


def ice_sheets(per_degree):
	"""A black picture with the ice sheets in white, this many pixels to a degree."""
	text = LAND.read_text(encoding="utf-8")
	block = re.search(r"pub const ICE: .*?= &\[\n(.*?)\n\];", text, re.S).group(1)
	picture = Image.new("L", (360 * per_degree, 180 * per_degree))
	draw = ImageDraw.Draw(picture)
	for outline in re.findall(r"&\[([^\]]*)\]", block):
		flat = [int(v) / 100 for v in re.findall(r"-?\d+", outline)]
		draw.polygon(
			[
				((lon + 180) * per_degree - 0.5, (90 - lat) * per_degree - 0.5)
				for lon, lat in zip(flat[0::2], flat[1::2])
			],
			fill=255,
		)
	return picture


def snow_outlines(cover):
	"""The outlines of the snow for each of `COVERS`, from how much lies in each fine square."""
	picture = Image.frombytes("L", (FINE_COLUMNS, FINE_ROWS), bytes(cover))
	grid = picture.filter(ImageFilter.GaussianBlur(SNOW_BLUR)).tobytes()
	layers = []
	for level, smallest in zip(COVERS, SMALLEST):
		rings = contours(grid, FINE, level)
		rings = [straightened(ring, STRAIGHTEN) for ring in rings if area(ring) >= smallest]
		layers.append([ring for ring in rings if len(ring) >= 3])
	return layers


def write_snow(layers):
	"""Write the outlines as Rust constants."""
	docs = [
		("SNOW", "/// All the snow on the mountains that lies all year. An outline inside another cuts a hole."),
		("THICK_SNOW", "/// The parts of [`SNOW`] where it lies thick, on the highest ground."),
	]
	text = (
		"//! The snow on the world's mountains, traced from the heights in NOAA's ETOPO 2022 (NOAA\n"
		"//! National Centers for Environmental Information, 2022: ETOPO 2022 15 Arc-Second Global\n"
		"//! Relief Model, <https://doi.org/10.25921/fd45-gt74>), which may be used and\n"
		"//! redistributed for free.\n"
		"//!\n"
		"//! Generated by `scripts/gen-earth-ice.py`; don't edit by hand. Outlines are written as in\n"
		"//! [`crate::earth_land`].\n"
	)
	for (name, doc), rings in zip(docs, layers):
		text += f"\n{doc}\npub const {name}: &[&[i16]] = &[\n"
		for ring in rings:
			numbers = ", ".join(f"{round(lon * 100)}, {round(lat * 100)}" for lon, lat in ring)
			text += f"\t&[{numbers}],\n"
		text += "];\n"
	SNOW.write_text(text, encoding="utf-8")
	counts = [f"{len(rings)} outlines ({sum(map(len, rings))} points)" for rings in layers]
	print(f"Wrote {SNOW}: snow {counts[0]}, thick snow {counts[1]}")


def main():
	total, count = [0.0] * (COLUMNS * ROWS), [0] * (COLUMNS * ROWS)
	cover = bytearray(FINE_COLUMNS * FINE_ROWS)
	fine_ice = ice_sheets(FINE).tobytes()
	for lat, lon, height in etopo_points(sys.argv[1:]):
		column = min(COLUMNS - 1, int((lon + 180) * PER_DEGREE))
		row = min(ROWS - 1, int((90 - lat) * PER_DEGREE))
		total[row * COLUMNS + column] += max(0.0, height)
		count[row * COLUMNS + column] += 1
		if height <= 0 or lat < ANTARCTICA:
			continue
		over = (height - snowline(lat) + PATCHY[0]) / sum(PATCHY)
		fine = int((90 - lat) * FINE) * FINE_COLUMNS + int((lon + 180) * FINE)
		if over > 0 and not fine_ice[fine]:
			cover[fine] = round(255 * min(1.0, over))
	write_snow(snow_outlines(cover))
	kept = ice_sheets(PER_DEGREE).filter(ImageFilter.MaxFilter(2 * ROUND + 1)).tobytes()
	pixels = bytearray()
	for t, n, keep in zip(total, count, kept):
		height = round(t / n) if keep and n else 0
		pixels += bytes((height >> 8, height & 255, 0))
	HEIGHTS.parent.mkdir(parents=True, exist_ok=True)
	Image.frombytes("RGB", (COLUMNS, ROWS), bytes(pixels)).save(HEIGHTS, optimize=True)
	print(f"Wrote {HEIGHTS} ({HEIGHTS.stat().st_size} bytes)")


if __name__ == "__main__":
	main()
