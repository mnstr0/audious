#!/usr/bin/env python3
"""Generate crates/audious-gui/src/earth_land.rs from Natural Earth's maps, NOAA's ETOPO 2022
and NASA's Blue Marble.

Natural Earth (https://www.naturalearthdata.com) is in the public domain: free to use for any
purpose, with no credit required. This script downloads its simplified world land outlines
(1:110m), its ice sheets and glaciers (1:110m) and its map of where the sea is deeper than 200
metres (1:10m, for the shallow seas), as GeoJSON.

ETOPO 2022 (NOAA National Centers for Environmental Information, 2022: ETOPO 2022 15
Arc-Second Global Relief Model, https://doi.org/10.25921/fd45-gt74) gives the height of the
land and the depth of the sea. It may be used and redistributed for free. This script asks
NOAA's ERDDAP server for every 20th of its points (one every twelfth of a degree), and traces
where the land rises above a few heights, and where the sea is deeper than a few depths.

Blue Marble: Next Generation (NASA Earth Observatory, by Reto Stöckli, NASA's Goddard Space
Flight Center) is NASA's cloud-free picture of the Earth by day, here for August 2004. NASA's
images are free to re-use, including commercially; NASA asks to be credited. This script
works out from its colors how dry the land looks (see `dryness`), and traces the dry land in
four steps, from dry grassland to the palest dunes. No part of the picture itself is kept.

It writes them all as Rust constants for the Earth visualizer: the land to draw, its ice,
deserts and heights, and the shallow and deep seas round it. (The snow and the ice's own
heights come from `gen-earth-ice.py`, and the lights at night from `gen-earth-lights.py`.)

Needs Pillow (`pacman -S python-pillow`, or `pip install pillow`) to read the picture.

Usage (from the repository root):
    python3 scripts/gen-earth-land.py        # download, then write the file
    python3 scripts/gen-earth-land.py LAND.geojson ICE.geojson DEEP.geojson BLUEMARBLE.jpg \
        BAND.dods ...                        # use downloaded files instead
Then run `cargo fmt` to lay the numbers out in the usual style.
"""

import io
import json
import math
import sys
import urllib.request
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

from earth_tracing import area, contours, etopo_points, straightened

BASE = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/"
LAND_SOURCE = BASE + "ne_110m_land.geojson"
ICE_SOURCE = BASE + "ne_110m_glaciated_areas.geojson"
DEEP_SOURCE = BASE + "ne_10m_bathymetry_K_200.geojson"
BLUE_MARBLE_SOURCE = (
	"https://assets.science.nasa.gov/content/dam/science/esd/eo/images/bmng/bmng-base/"
	"august/world.200408.3x5400x2700.jpg"
)
OUTPUT = Path(__file__).resolve().parent.parent / "crates/audious-gui/src/earth_land.rs"
# Coordinates are stored as whole hundredths of a degree (about a kilometre, far finer than
# the 1:110m outlines), which fit an i16 and keep the file small.
SCALE = 100
# Ice outlines are thinned to a point at least this far (degrees) from the last,
# to match the coarse land outlines and keep the drawing cheap.
THIN_STEP = 0.5
# The shallow seas are worked out on a grid of squares this many degrees across: each square
# is deep or shallow (by its middle), and the shallow squares' outlines are traced. Natural
# Earth's deep-sea map comes cut into tiles, and tracing a grid joins them up again.
GRID_STEP = 0.5
# Traced outlines are straightened where they stray less than this (degrees) from a straight
# line, then filled in again with points at most `LONGEST_EDGE` degrees apart, because the
# visualizer draws each edge as a straight line through space, not along the globe.
STRAIGHTEN = 0.15
LONGEST_EDGE = 2.0
# Shallow patches and deep holes smaller than this (square degrees) are left out.
SMALLEST_SHELF = 1.0
# The heights, the depths and the dry land are traced on a finer grid, with this many squares to a
# degree. An outline crosses each square where the value between the squares' middles would be
# just right (see `contours`), so it is smooth.
FINE = 6
FINE_COLUMNS, FINE_ROWS = 360 * FINE, 180 * FINE
# The heights the land is traced at (metres), for the relief: low hills and plateaus, high
# plateaus and ranges, and the highest mountains, leaving out Antarctica (all ice) and land
# under the ice outlines.
HEIGHTS = [500, 1500, 3000]
# The depths the sea is traced at (metres), from the deep ocean floor to the deepest basins and
# trenches.
DEPTHS = [3000, 4000, 4800, 5500]
# For the heights and the depths: how much they are blurred first (squares), to leave out specks;
# how far an outline may stray from a straight line (degrees); and the smallest kept (square
# degrees).
RELIEF_BLUR, RELIEF_STRAIGHTEN, SMALLEST_RELIEF = 1.0, 0.12, 0.35
DEPTH_BLUR, DEPTH_STRAIGHTEN, SMALLEST_DEPTH = 2.2, 0.2, 2.0
# One step of brightness in the picture a height is traced from is this many metres.
METRES = 8
# How dry the land must look (see `dryness`) for each step: dry grassland, near-desert, bare
# sand, and the palest dunes. The Congo scores about 0, France 35, the Great Plains 105, Iran 170
# and the Sahara 225.
DRYNESS = [90, 130, 172, 222]
# Land further from the equator than this (degrees) is never dry: its bare ground is tundra.
DRIEST_LATITUDE = 56
# The same for the dry land as for the heights.
DRY_BLUR, DRY_STRAIGHTEN, SMALLEST_DRY = 1.6, 0.1, 0.5
# How far (squares) the dry land is carried out over the sea before it is cut off at the coast,
# so it reaches the coast everywhere.
OVER_SEA = 12


def load(path, source):
	if path:
		with open(path, encoding="utf-8") as f:
			return json.load(f)
	with urllib.request.urlopen(source, timeout=60) as response:
		return json.load(response)


def hundredths(degrees):
	return int(round(degrees * SCALE))


def rings(data):
	"""Yield (outer ring, holes) for every polygon, as lists of (longitude, latitude)."""
	for feature in data["features"]:
		geometry = feature["geometry"]
		if geometry["type"] == "Polygon":
			polygons = [geometry["coordinates"]]
		elif geometry["type"] == "MultiPolygon":
			polygons = geometry["coordinates"]
		else:
			continue
		for polygon in polygons:
			yield polygon[0], polygon[1:]


def dryness(red, green, blue):
	"""How dry ground of this color (each 0 to 255) looks: bare ground is redder than it is
	green, and bright. Snow is bright too, but not yellowish, so its brightness doesn't count."""
	brightness = (red + green + blue) / 3
	return 2 * (red - green) + min(brightness, 2.5 * max(0, red - blue))


def dry_land(path, land):
	"""The dry land's outlines, one list per step in `DRYNESS`, cut off at the coasts of the
	`land` outlines."""
	if path:
		picture = Image.open(path)
	else:
		with urllib.request.urlopen(BLUE_MARBLE_SOURCE, timeout=300) as response:
			picture = Image.open(io.BytesIO(response.read()))
	size = (FINE_COLUMNS, FINE_ROWS)
	pixels = picture.convert("RGB").resize(size, Image.Resampling.BOX).tobytes()
	# The sea is nearly black and blue. `None` marks it.
	scores = [
		dryness(red, green, blue) if red >= blue and red + green + blue > 40 else None
		for red, green, blue in zip(pixels[0::3], pixels[1::3], pixels[2::3])
	]
	without_shores(scores)
	spread(scores)
	# Nothing is dry near the poles.
	for row in range(FINE_ROWS):
		if abs(90 - (row + 0.5) / FINE) >= DRIEST_LATITUDE:
			scores[row * FINE_COLUMNS : (row + 1) * FINE_COLUMNS] = [0] * FINE_COLUMNS
	grid = blurred(bytes(round(min(max(score or 0, 0), 255)) for score in scores), DRY_BLUR)
	return [
		cut_to_land(outlines(grid, driest, DRY_STRAIGHTEN, SMALLEST_DRY), land)
		for driest in DRYNESS
	]


def neighbours(square):
	"""The squares of the fine grid round `square`, and itself."""
	row, column = divmod(square, FINE_COLUMNS)
	for y in range(max(0, row - 1), min(FINE_ROWS, row + 2)):
		for x in range(column - 1, column + 2):
			yield y * FINE_COLUMNS + x % FINE_COLUMNS


def without_shores(grid):
	"""Make the squares of `grid` on a shore (next to a `None` one) `None` too, where there is
	land further in to take their place (see `spread`). They are part sea, which is dark, so they
	look greener than they are and would put a false green border round every dry coast."""
	shores = {
		square
		for square, score in enumerate(grid)
		if score is not None and any(grid[near] is None for near in neighbours(square))
	}
	inland = lambda square: grid[square] is not None and square not in shores
	doubtful = [square for square in shores if any(inland(near) for near in neighbours(square))]
	for square in doubtful:
		grid[square] = None


def spread(grid):
	"""Give the `None` squares of `grid` within `OVER_SEA` squares of a filled one the average of
	their filled neighbours, working outwards a square at a time."""
	edge = [square for square, score in enumerate(grid) if score is not None]
	for _ in range(OVER_SEA):
		empty = {near for square in edge for near in neighbours(square) if grid[near] is None}
		found = {}
		for square in empty:
			near = [grid[n] for n in neighbours(square) if grid[n] is not None]
			found[square] = sum(near) / len(near)
		for square, score in found.items():
			grid[square] = score
		edge = list(found)


def blurred(grid, squares):
	"""The fine grid `grid` (a byte for each square), blurred by this many `squares`."""
	picture = Image.frombytes("L", (FINE_COLUMNS, FINE_ROWS), grid)
	return picture.filter(ImageFilter.GaussianBlur(squares)).tobytes()


def outlines(grid, level, straighten, smallest):
	"""The outlines round everything in the fine `grid` that reaches `level` (see `contours`),
	with the inside on the left, straightened to within `straighten` degrees, leaving out any
	smaller than `smallest` square degrees."""
	found = []
	for ring in contours(grid, FINE, level):
		if area(ring) < smallest:
			continue
		middle = sum(lat for _, lat in ring) / len(ring)
		squeeze = max(0.2, math.cos(math.radians(middle)))
		points = filled_in(straightened(ring[::-1], straighten, squeeze))
		if len(points) >= 3:
			found.append(points)
	return found


def cut_to_land(outlines, land):
	"""The parts of `outlines` (which have their inside on the left, see `traced`) that are
	on `land`. Both are cut into pieces where they cross; the pieces of each that lie inside
	the other are then joined end to end into the new outlines."""
	outlines = [[tuple(point) for point in ring] for ring in outlines]
	coasts = []
	for ring in land:
		points = [tuple(p[:2]) for p in (ring[:-1] if ring[0] == ring[-1] else ring)]
		twice = sum(x1 * y2 - x2 * y1 for (x1, y1), (x2, y2) in edges_of(points))
		coasts.append(points if twice > 0 else points[::-1])
	dry_edges = [edge for ring in outlines for edge in edges_of(ring)]
	coast_edges = [edge for ring in coasts for edge in edges_of(ring)]
	dry_cuts = [[] for _ in dry_edges]
	coast_cuts = [[] for _ in coast_edges]
	nearby = by_latitude(coast_edges)
	for i, ((ax, ay), (bx, by)) in enumerate(dry_edges):
		near = {j for lat in range(math.floor(min(ay, by)), math.floor(max(ay, by)) + 1)
			for j in nearby.get(lat, [])}
		for j in near:
			(cx, cy), (dx, dy) = coast_edges[j]
			if max(cx, dx) < min(ax, bx) or min(cx, dx) > max(ax, bx):
				continue
			if max(cy, dy) < min(ay, by) or min(cy, dy) > max(ay, by):
				continue
			across = (bx - ax) * (dy - cy) - (by - ay) * (dx - cx)
			if across == 0:
				continue
			s = ((cx - ax) * (dy - cy) - (cy - ay) * (dx - cx)) / across
			t = ((cx - ax) * (by - ay) - (cy - ay) * (bx - ax)) / across
			if 0 < s < 1 and 0 < t < 1:
				crossing = (ax + s * (bx - ax), ay + s * (by - ay))
				dry_cuts[i].append((s, crossing))
				coast_cuts[j].append((t, crossing))
	following = {}  # each kept piece's start -> the ends of the pieces starting there
	for edges, cuts, others in [
		(dry_edges, dry_cuts, coast_edges),
		(coast_edges, coast_cuts, dry_edges),
	]:
		nearby = by_latitude(others)
		for (start, end), cut in zip(edges, cuts):
			stops = [start, *(p for _, p in sorted(cut)), end]
			for a, b in zip(stops, stops[1:]):
				lon, lat = (a[0] + b[0]) / 2, (a[1] + b[1]) / 2
				level = [others[k] for k in nearby.get(math.floor(lat), [])]
				if within(level, lon, lat):
					following.setdefault(a, []).append(b)
	joined = []
	while following:
		start = next(iter(following))
		ring, here = [], start
		while True:
			ring.append(here)
			ends = following[here]
			here = ends.pop()
			if not ends:
				del following[ring[-1]]
			if here == start:
				break
		if area(ring) >= SMALLEST_DRY / 2:
			joined.append(ring)
	return joined


def by_latitude(edges):
	"""Which of `edges` (by number) reach into each whole degree of latitude."""
	found = {}
	for k, ((_, y1), (_, y2)) in enumerate(edges):
		for lat in range(math.floor(min(y1, y2)), math.floor(max(y1, y2)) + 1):
			found.setdefault(lat, []).append(k)
	return found


def edges_of(points):
	"""The edges (start, end) of the closed outline `points`."""
	return list(zip(points, points[1:] + points[:1]))


def within(edges, lon, lat):
	"""Whether the point is inside the shape with these `edges` (even-odd rule)."""
	found = False
	for (x1, y1), (x2, y2) in edges:
		if (y1 > lat) != (y2 > lat) and lon < x1 + (lat - y1) / (y2 - y1) * (x2 - x1):
			found = not found
	return found


def average_heights(paths):
	"""ETOPO's average height (metres, the sea's depth below zero) in each square of the fine
	grid."""
	total, count = [0.0] * (FINE_COLUMNS * FINE_ROWS), [0] * (FINE_COLUMNS * FINE_ROWS)
	for lat, lon, height in etopo_points(paths):
		square = int((90 - lat) * FINE) * FINE_COLUMNS + int((lon + 180) * FINE)
		total[square] += height
		count[square] += 1
	return [t / n for t, n in zip(total, count)]


def under_ice(ice):
	"""The fine grid with 255 in the squares under the `ice` outlines or south of latitude -60
	(all ice), and 0 elsewhere."""
	picture = Image.new("L", (FINE_COLUMNS, FINE_ROWS))
	draw = ImageDraw.Draw(picture)
	for ring in ice:
		draw.polygon(
			[((lon + 180) * FINE - 0.5, (90 - lat) * FINE - 0.5) for lon, lat, *_ in ring], fill=255
		)
	draw.rectangle([0, 150 * FINE, FINE_COLUMNS, FINE_ROWS], fill=255)
	return picture.tobytes()


def bands(average, levels, blur, straighten, smallest):
	"""One list of outlines for each of `levels` (metres), round everywhere that `average`
	reaches it."""
	found = []
	for level in levels:
		# A byte for each square, exact round this level: 128 is just on it.
		grid = bytes(
			min(max(round(128 + (height - level) / METRES), 0), 255) for height in average
		)
		found.append(outlines(blurred(grid, blur), 128, straighten, smallest))
	return found


def relief(average, ice):
	"""The land's height bands (one list of outlines per height in `HEIGHTS`), leaving out
	Antarctica and land under the ice."""
	open_land = [0.0 if iced else height for height, iced in zip(average, under_ice(ice))]
	return bands(open_land, HEIGHTS, RELIEF_BLUR, RELIEF_STRAIGHTEN, SMALLEST_RELIEF)


def depths(average):
	"""The sea's depth bands: one list of outlines per depth in `DEPTHS`."""
	below = [-height for height in average]
	return bands(below, DEPTHS, DEPTH_BLUR, DEPTH_STRAIGHTEN, SMALLEST_DEPTH)


def deep_grid(data):
	"""A grid (rows south to north, squares west to east, `GRID_STEP` degrees each) of which
	squares are deeper than 200 metres, by whether their middle is inside a deep polygon."""
	columns, rows = round(360 / GRID_STEP), round(180 / GRID_STEP)
	deep = [[False] * columns for _ in range(rows)]
	for outer, holes in rings(data):
		# Where each row's middle line crosses this polygon's edges (outline and holes).
		crossings = {}
		for ring in [outer, *holes]:
			for (x1, y1), (x2, y2) in zip(ring, ring[1:] + ring[:1]):
				if y1 == y2:
					continue
				low, high = min(y1, y2), max(y1, y2)
				first = math.ceil((low + 90) / GRID_STEP - 0.5)
				for row in range(max(first, 0), rows):
					lat = -90 + (row + 0.5) * GRID_STEP
					if lat >= high:
						break
					if lat < low:
						continue
					lon = x1 + (lat - y1) / (y2 - y1) * (x2 - x1)
					crossings.setdefault(row, []).append(lon)
		# Between the 1st and 2nd crossing along a row is inside, then the 3rd and 4th...
		for row, lons in crossings.items():
			lons.sort()
			for west, east in zip(lons[0::2], lons[1::2]):
				start = max(0, math.ceil((west + 180) / GRID_STEP - 0.5))
				end = min(columns, math.ceil((east + 180) / GRID_STEP - 0.5))
				for column in range(start, end):
					deep[row][column] = True
	return deep


def traced(shallow):
	"""The outlines of the `True` squares of the grid `shallow`, each going round with the
	shallow squares on its left (so anticlockwise round shallow patches, clockwise round deep
	holes in them), as lists of grid corners `(column, row)`. Outside the grid counts as not
	shallow, so patches at the edges are cut along the 180th meridian and the poles."""
	rows, columns = len(shallow), len(shallow[0])
	at = lambda c, r: 0 <= r < rows and 0 <= c < columns and shallow[r][c]
	edges = {}  # start corner -> end corners
	for r in range(rows):
		for c in range(columns):
			if not shallow[r][c]:
				continue
			if not at(c, r - 1):
				edges.setdefault((c, r), []).append((c + 1, r))
			if not at(c + 1, r):
				edges.setdefault((c + 1, r), []).append((c + 1, r + 1))
			if not at(c, r + 1):
				edges.setdefault((c + 1, r + 1), []).append((c, r + 1))
			if not at(c - 1, r):
				edges.setdefault((c, r + 1), []).append((c, r))
	outlines = []
	while edges:
		start = next(iter(edges))
		ring = [start]
		here, heading = start, None
		while True:
			ends = edges[here]
			if len(ends) == 1 or heading is None:
				there = ends[0]
			else:
				# Two ways on (squares touching only at a corner): turn left, which keeps
				# such squares in separate outlines.
				left = (-heading[1], heading[0])
				there = next(
					(e for e in ends if (e[0] - here[0], e[1] - here[1]) == left), ends[0]
				)
			ends.remove(there)
			if not ends:
				del edges[here]
			heading = (there[0] - here[0], there[1] - here[1])
			here = there
			if here == start:
				break
			ring.append(here)
		outlines.append(ring)
	return outlines


def filled_in(points):
	"""`points` (a closed outline) with points added along any edge longer than
	`LONGEST_EDGE` degrees."""
	out = []
	for (x1, y1), (x2, y2) in zip(points, points[1:] + points[:1]):
		steps = max(1, math.ceil(math.hypot(x2 - x1, y2 - y1) / LONGEST_EDGE))
		for s in range(steps):
			t = s / steps
			out.append([x1 + (x2 - x1) * t, y1 + (y2 - y1) * t])
	return out


def flat_area(points):
	"""The area (square degrees) of a closed outline on the flat map."""
	twice = sum(x1 * y2 - x2 * y1 for (x1, y1), (x2, y2) in edges_of(points))
	return abs(twice) / 2


def shelves(data):
	"""The outlines of the shallow seas (with the land they surround) and the deep holes in
	them: everywhere not deeper than 200 metres."""
	deep = deep_grid(data)
	shallow = [[not d for d in row] for row in deep]
	return traced_outlines(shallow, STRAIGHTEN, SMALLEST_SHELF)


def traced_outlines(grid, straighten, smallest):
	"""The outlines of the `True` squares of `grid` (see `traced`), in degrees, straightened
	to within `straighten` degrees, leaving out any smaller than `smallest` square degrees.
	Each outline runs through the middles of the traced squares' sides, which cuts their
	corners for a smoother edge."""
	found = []
	for ring in traced(grid):
		middles = [
			[-180 + (x1 + x2) / 2 * GRID_STEP, -90 + (y1 + y2) / 2 * GRID_STEP]
			for (x1, y1), (x2, y2) in zip(ring, ring[1:] + ring[:1])
		]
		if flat_area(middles) < smallest:
			continue
		points = filled_in(straightened(middles, straighten))
		if len(points) >= 3:
			found.append(points)
	return found


def thinned(ring):
	"""`ring` with points closer than `THIN_STEP` degrees to the last kept one left out, or
	None if too little is left to make a shape."""
	points = ring[:-1] if len(ring) > 1 and ring[0] == ring[-1] else ring
	kept = [points[0]]
	for lon, lat in points[1:]:
		if math.hypot(lon - kept[-1][0], lat - kept[-1][1]) >= THIN_STEP:
			kept.append([lon, lat])
	return kept if len(kept) >= 3 else None


def flat(ring):
	"""A ring as flat `lon, lat, lon, lat, ...` text, without GeoJSON's repeated last point."""
	points = ring[:-1] if len(ring) > 1 and ring[0] == ring[-1] else ring
	numbers = []
	for lon, lat in points:
		numbers.append(str(hundredths(lon)))
		numbers.append(str(hundredths(lat)))
	return ", ".join(numbers)


def rust_list(name, doc, outlines):
	lines = [doc, f"pub const {name}: &[&[i16]] = &["]
	for ring in outlines:
		lines.append(f"\t&[{flat(ring)}],")
	lines.append("];")
	return "\n".join(lines)


def main():
	land_path = sys.argv[1] if len(sys.argv) > 1 else None
	ice_path = sys.argv[2] if len(sys.argv) > 2 else None
	deep_path = sys.argv[3] if len(sys.argv) > 3 else None
	blue_marble_path = sys.argv[4] if len(sys.argv) > 4 else None
	data = load(land_path, LAND_SOURCE)
	ice = [r for r in (thinned(outer) for outer, _ in rings(load(ice_path, ICE_SOURCE))) if r]
	dry_grassland, near_desert, sand, dunes = dry_land(blue_marble_path, [r for r, _ in rings(data)])
	shelf = shelves(load(deep_path, DEEP_SOURCE))
	average = average_heights(sys.argv[5:])
	hills, highlands, high_mountains = relief(average, ice)
	deep_sea, deeper_sea, abyss, deepest_sea = depths(average)
	land, water = [], []
	for outer, holes in rings(data):
		land.append(outer)
		water.extend(holes)
	header = (
		"//! The world's land, ice, dry land and shallow seas. The land, ice and shallow seas are\n"
		"//! from Natural Earth's 1:110m land polygons and glaciated areas and 1:10m bathymetry\n"
		"//! (<https://www.naturalearthdata.com>), which are in\n"
		"//! the public domain; and the land's heights and the deep seas, from NOAA's\n"
		"//! ETOPO 2022 (NOAA National Centers for Environmental Information, 2022: ETOPO 2022\n"
		"//! 15 Arc-Second Global Relief Model, <https://doi.org/10.25921/fd45-gt74>), which may\n"
		"//! be used and redistributed for free. The dry land is traced from the colors of NASA's\n"
		"//! Blue Marble: Next Generation (NASA Earth Observatory, Reto Stöckli).\n"
		"//!\n"
		"//! Generated by `scripts/gen-earth-land.py`; don't edit by hand. Places are in whole\n"
		"//! hundredths of a degree (east and north positive; 12345 is 123.45 degrees). Each\n"
		"//! outline is a flat list of `longitude, latitude` pairs, going round the shape once\n"
		"//! without repeating the first point.\n"
	)
	land_doc = "/// The outline of every piece of land: continents and islands."
	water_doc = (
		"/// Water inside the land outlines (such as the Caspian Sea), painted over the land."
	)
	text = (
		header
		+ "\n"
		+ rust_list("LAND", land_doc, land)
		+ "\n\n"
		+ rust_list("WATER", water_doc, water)
		+ "\n\n"
		+ rust_list("ICE", "/// Ice sheets and glaciers, such as Greenland's and Antarctica's.", ice)
		+ "\n\n"
		+ rust_list(
			"DRY_GRASSLAND",
			"/// Dry land: grassland and scrub, and all drier land inside it. An outline inside\n"
			"/// another cuts a hole, such as a greener valley.",
			dry_grassland,
		)
		+ "\n\n"
		+ rust_list(
			"NEAR_DESERT",
			"/// Drier land with few plants, as for [`DRY_GRASSLAND`], such as Iran.",
			near_desert,
		)
		+ "\n\n"
		+ rust_list("SAND", "/// Bare desert, as for [`DRY_GRASSLAND`], such as the Sahara.", sand)
		+ "\n\n"
		+ rust_list(
			"DUNES",
			"/// The palest, barest sand, as for [`DRY_GRASSLAND`], such as the Sahara's sand seas.",
			dunes,
		)
		+ "\n\n"
		+ rust_list(
			"HILLS",
			"/// Land higher than 500 metres (on average over a sixth of a degree), outside Antarctica\n"
			"/// and the ice. An outline inside another cuts a hole, such as a valley.",
			hills,
		)
		+ "\n\n"
		+ rust_list("HIGHLANDS", "/// Land higher than 1,500 metres, as for [`HILLS`].", highlands)
		+ "\n\n"
		+ rust_list(
			"HIGH_MOUNTAINS",
			"/// Land higher than 3,000 metres, as for [`HILLS`], such as the Himalayas and the Andes.",
			high_mountains,
		)
		+ "\n\n"
		+ rust_list(
			"SHELF",
			"/// The shallow seas (no deeper than 200 metres) with the land they surround, and the\n"
			"/// deep holes in them. Drawn together as one shape, where an outline inside another\n"
			"/// cuts a hole (and one inside that fills it again).",
			shelf,
		)
		+ "\n\n"
		+ rust_list(
			"DEEP_SEA",
			"/// The deep ocean floor: sea deeper than 3,000 metres. An outline inside another cuts a\n"
			"/// hole, such as a mid-ocean ridge or a shallower rise.",
			deep_sea,
		)
		+ "\n\n"
		+ rust_list("DEEPER_SEA", "/// Sea deeper than 4,000 metres, as for [`DEEP_SEA`].", deeper_sea)
		+ "\n\n"
		+ rust_list("ABYSS", "/// Sea deeper than 4,800 metres, as for [`DEEP_SEA`].", abyss)
		+ "\n\n"
		+ rust_list(
			"DEEPEST_SEA",
			"/// The deepest basins and trenches: sea deeper than 5,500 metres, as for [`DEEP_SEA`].",
			deepest_sea,
		)
		+ "\n"
	)
	OUTPUT.write_text(text, encoding="utf-8")
	points = sum(len(r) - 1 for r in land + water)
	print(
		f"wrote {OUTPUT}: {len(land)} land outlines, {len(water)} water, {points} points, "
		f"{len(ice)} ice ({sum(map(len, ice))} points), "
		f"dry land {[sum(map(len, b)) for b in (dry_grassland, near_desert, sand, dunes)]} points, "
		f"heights {[sum(map(len, b)) for b in (hills, highlands, high_mountains)]} points, "
		f"depths {[sum(map(len, b)) for b in (deep_sea, deeper_sea, abyss, deepest_sea)]} points, "
		f"{len(shelf)} shelf outlines ({sum(map(len, shelf))} points)"
	)


if __name__ == "__main__":
	main()
