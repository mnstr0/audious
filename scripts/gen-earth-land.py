#!/usr/bin/env python3
"""Generate crates/audious-gui/src/earth_land.rs from Natural Earth's maps and NOAA's ETOPO 2022.

Natural Earth (https://www.naturalearthdata.com) is in the public domain: free to use for any
purpose, with no credit required. This script downloads its simplified world land outlines
(1:110m), its populated places (1:50m), its ice sheets and glaciers (1:110m), its named
regions (1:50m, for the deserts) and its map of where the sea is deeper than 200 metres
(1:10m, for the shallow seas), as GeoJSON.

ETOPO 2022 (NOAA National Centers for Environmental Information, 2022: ETOPO 2022 15
Arc-Second Global Relief Model, https://doi.org/10.25921/fd45-gt74) gives the height of the
land and the depth of the sea. It may be used and redistributed for free. This script asks
NOAA's ERDDAP server for every 60th of its points (one every quarter degree), as text, and
traces where the land rises above a few heights, where snow lies, and where the sea is
deepest.

It writes them all as Rust constants for the Earth visualizer: the land to draw, its ice,
deserts, heights and snow, the shallow and deep seas round it, and where its city lights go.

Usage (from the repository root):
    python3 scripts/gen-earth-land.py        # download, then write the file
    python3 scripts/gen-earth-land.py LAND.geojson PLACES.geojson ICE.geojson REGIONS.geojson \
        DEEP.geojson ETOPO.csv               # use downloaded files instead
Then run `cargo fmt` to lay the numbers out in the usual style.
"""

import csv
import io
import json
import math
import sys
import urllib.request
from pathlib import Path

BASE = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/"
LAND_SOURCE = BASE + "ne_110m_land.geojson"
PLACES_SOURCE = BASE + "ne_50m_populated_places_simple.geojson"
ICE_SOURCE = BASE + "ne_110m_glaciated_areas.geojson"
REGIONS_SOURCE = BASE + "ne_50m_geography_regions_polys.geojson"
DEEP_SOURCE = BASE + "ne_10m_bathymetry_K_200.geojson"
ETOPO_SOURCE = (
	"https://coastwatch.pfeg.noaa.gov/erddap/griddap/ETOPO_2022_v1_15s.csv"
	"?z%5B(-89.875):60:(89.875)%5D%5B(-179.875):60:(179.875)%5D"
)
OUTPUT = Path(__file__).resolve().parent.parent / "crates/audious-gui/src/earth_land.rs"
# Coordinates are stored as whole hundredths of a degree (about a kilometre, far finer than
# the 1:110m outlines), which fit an i16 and keep the file small.
SCALE = 100
# Populations are turned into a brightness from 0 to 1 on a log scale: a town of this many
# people (or fewer) is the dimmest, a city of `BIGGEST` (or more) the brightest.
SMALLEST = 30_000
BIGGEST = 20_000_000
DIMMEST = 5  # hundredths
# Regions Natural Earth files as deserts that aren't sandy to look at from space: Punjab is
# farmland and the Caatinga dry scrub.
NOT_SANDY = {"PUNJAB", "CAATINGAS"}
# Ice and desert outlines are thinned to a point at least this far (degrees) from the last,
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
# The heights the land is traced at (metres), for the relief: low hills and plateaus, high
# plateaus and ranges, and the highest mountains. Each is traced from the average height of
# each grid square, leaving out Antarctica (all ice) and land under the ice outlines.
HEIGHTS = [500, 1500, 3000]
# Where snow lies all year: above this height (metres) in the tropics, falling steadily to
# `SNOWLINE_POLAR` at `SNOWLINE_FALLS[1]` degrees from the equator. Traced from the highest
# point in each grid square, so single peaks keep their snow.
SNOWLINE_TROPICS = 5000
SNOWLINE_POLAR = 1000
SNOWLINE_FALLS = (25, 70)
# The depths the sea is traced at (metres): the deep ocean floor, and the deepest basins and
# trenches. Its outlines are smooth, so they are straightened more.
DEPTHS = [3000, 5500]
# How far an outline may stray from a straight line (degrees) and the smallest kept (square
# degrees): for the land's heights and snow, and for the sea's depths.
RELIEF_STRAIGHTEN, SMALLEST_RELIEF, SMALLEST_SNOW = 0.25, 1.0, 0.5
DEPTH_STRAIGHTEN, SMALLEST_DEPTH = 0.4, 2.0


def load(path, source):
	if path:
		with open(path, encoding="utf-8") as f:
			return json.load(f)
	with urllib.request.urlopen(source, timeout=60) as response:
		return json.load(response)


def load_text(path, source):
	"""The text of the file at `path`, or downloaded from `source` (which can take a minute:
	the server thins the data out first)."""
	if path:
		with open(path, encoding="utf-8") as f:
			return f.read()
	with urllib.request.urlopen(source, timeout=600) as response:
		return response.read().decode("utf-8")


def hundredths(degrees):
	return int(round(degrees * SCALE))


def brightness(population):
	"""How bright a place's lights are, in hundredths (DIMMEST to 100), from its population."""
	if population <= SMALLEST:
		return DIMMEST
	share = math.log(population / SMALLEST) / math.log(BIGGEST / SMALLEST)
	return max(DIMMEST, min(100, int(round(share * 100))))


def cities(data):
	"""Flat `lon, lat, brightness` text for every populated place."""
	numbers = []
	for feature in data["features"]:
		lon, lat = feature["geometry"]["coordinates"][:2]
		population = feature["properties"].get("pop_max") or 0
		for n in (hundredths(lon), hundredths(lat), brightness(population)):
			numbers.append(str(n))
	return ", ".join(numbers), len(data["features"])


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


def deserts(data):
	"""The outer ring of every desert region, except those that don't look sandy."""
	found = []
	for feature in data["features"]:
		properties = feature["properties"]
		kind = properties.get("FEATURECLA") or properties.get("featurecla") or ""
		name = properties.get("NAME") or properties.get("name") or ""
		if kind == "Desert" and name.upper() not in NOT_SANDY:
			found.extend(outer for outer, _ in rings({"features": [feature]}))
	return found


def relief_grids(text):
	"""Two grids (like `deep_grid`'s) from ETOPO's quarter-degree points (`latitude,
	longitude, z` lines after two header lines): each square's average height and its
	highest point (metres, the sea's depth below zero)."""
	columns, rows = round(360 / GRID_STEP), round(180 / GRID_STEP)
	total = [[0.0] * columns for _ in range(rows)]
	count = [[0] * columns for _ in range(rows)]
	highest = [[-math.inf] * columns for _ in range(rows)]
	lines = csv.reader(io.StringIO(text))
	next(lines)
	next(lines)
	for lat, lon, z in lines:
		height = float(z) if z != "NaN" else 0.0
		row = min(rows - 1, int((float(lat) + 90) / GRID_STEP))
		column = min(columns - 1, int((float(lon) + 180) / GRID_STEP))
		total[row][column] += height
		count[row][column] += 1
		highest[row][column] = max(highest[row][column], height)
	average = [
		[t / n if n else 0.0 for t, n in zip(ts, ns)] for ts, ns in zip(total, count)
	]
	return average, highest


def inside(ring, lon, lat):
	"""Whether the point is inside the closed outline `ring` (even-odd rule)."""
	found = False
	for (x1, y1), (x2, y2) in zip(ring, ring[1:] + ring[:1]):
		if (y1 > lat) != (y2 > lat) and lon < x1 + (lat - y1) / (y2 - y1) * (x2 - x1):
			found = not found
	return found


def under_ice(ice):
	"""A function telling whether a grid square's middle is under one of the `ice` outlines."""
	boxes = [
		(min(x for x, _ in r), max(x for x, _ in r), min(y for _, y in r), max(y for _, y in r))
		for r in ice
	]

	def test(row, column):
		lon = -180 + (column + 0.5) * GRID_STEP
		lat = -90 + (row + 0.5) * GRID_STEP
		return any(
			west <= lon <= east and south <= lat <= north and inside(ring, lon, lat)
			for ring, (west, east, south, north) in zip(ice, boxes)
		)

	return test


def snowline(lat):
	"""How high (metres) the land must be for snow to lie all year at latitude `lat`."""
	near, far = SNOWLINE_FALLS
	share = min(1.0, max(0.0, (abs(lat) - near) / (far - near)))
	return SNOWLINE_TROPICS + (SNOWLINE_POLAR - SNOWLINE_TROPICS) * share


def relief(average, highest, ice):
	"""The land's height bands (one list of outlines per height in `HEIGHTS`) and its snow:
	land left out of them where it is Antarctica or already under the ice."""
	iced = under_ice(ice)
	rows, columns = len(average), len(average[0])
	lat = lambda row: -90 + (row + 0.5) * GRID_STEP
	# Only squares above the lowest height (or with a peak above the lowest snowline) can be
	# in a band or snowy, so only those are tested for Antarctica and ice.
	open_land = [
		[average[r][c] > HEIGHTS[0] or highest[r][c] > SNOWLINE_POLAR for c in range(columns)]
		for r in range(rows)
	]
	for r in range(rows):
		for c in range(columns):
			if open_land[r][c] and (lat(r) <= -60 or iced(r, c)):
				open_land[r][c] = False
	bands = []
	for height in HEIGHTS:
		grid = [
			[open_land[r][c] and average[r][c] > height for c in range(columns)]
			for r in range(rows)
		]
		bands.append(traced_outlines(grid, RELIEF_STRAIGHTEN, SMALLEST_RELIEF))
	snow = [
		[open_land[r][c] and highest[r][c] > snowline(lat(r)) for c in range(columns)]
		for r in range(rows)
	]
	return bands, traced_outlines(snow, RELIEF_STRAIGHTEN, SMALLEST_SNOW)


def depths(average):
	"""The sea's depth bands: one list of outlines per depth in `DEPTHS`."""
	return [
		traced_outlines(
			[[height < -depth for height in row] for row in average],
			DEPTH_STRAIGHTEN,
			SMALLEST_DEPTH,
		)
		for depth in DEPTHS
	]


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


def straightened(points, straighten):
	"""`points` (a closed outline) with points left out wherever the outline strays less than
	`straighten` degrees from a straight line (the Douglas-Peucker method)."""

	def off_line(p, a, b):
		(x, y), (x1, y1), (x2, y2) = p, a, b
		length = math.hypot(x2 - x1, y2 - y1)
		if length == 0:
			return math.hypot(x - x1, y - y1)
		return abs((x2 - x1) * (y1 - y) - (x1 - x) * (y2 - y1)) / length

	# Split the outline at its first point and the point furthest from it.
	far = max(range(len(points)), key=lambda i: math.dist(points[0], points[i]))
	keep = {0, far}
	stack = [(0, far), (far, len(points))]
	while stack:
		first, last = stack.pop()
		a, b = points[first], points[last % len(points)]
		best, worst = None, straighten
		for i in range(first + 1, last):
			d = off_line(points[i], a, b)
			if d > worst:
				best, worst = i, d
		if best is not None:
			keep.add(best)
			stack += [(first, best), (best, last)]
	return [points[i] for i in sorted(keep)]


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


def area(points):
	"""The area (square degrees) of a closed outline on the flat map."""
	twice = sum(x1 * y2 - x2 * y1 for (x1, y1), (x2, y2) in zip(points, points[1:] + points[:1]))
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
		if area(middles) < smallest:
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
	places_path = sys.argv[2] if len(sys.argv) > 2 else None
	ice_path = sys.argv[3] if len(sys.argv) > 3 else None
	regions_path = sys.argv[4] if len(sys.argv) > 4 else None
	deep_path = sys.argv[5] if len(sys.argv) > 5 else None
	etopo_path = sys.argv[6] if len(sys.argv) > 6 else None
	data = load(land_path, LAND_SOURCE)
	ice = [r for r in (thinned(outer) for outer, _ in rings(load(ice_path, ICE_SOURCE))) if r]
	regions = load(regions_path, REGIONS_SOURCE)
	sand = [r for r in (thinned(outer) for outer in deserts(regions)) if r]
	shelf = shelves(load(deep_path, DEEP_SOURCE))
	average, highest = relief_grids(load_text(etopo_path, ETOPO_SOURCE))
	(hills, highlands, high_mountains), snow = relief(average, highest, ice)
	deep_sea, deepest_sea = depths(average)
	city_text, city_count = cities(load(places_path, PLACES_SOURCE))
	land, water = [], []
	for outer, holes in rings(data):
		land.append(outer)
		water.extend(holes)
	header = (
		"//! The world's land, ice, deserts, shallow seas and cities, from Natural Earth's\n"
		"//! 1:110m land polygons and glaciated areas, 1:50m geography regions and populated\n"
		"//! places, and 1:10m bathymetry (<https://www.naturalearthdata.com>), which are in\n"
		"//! the public domain; and the land's heights, its snow and the deep seas, from NOAA's\n"
		"//! ETOPO 2022 (NOAA National Centers for Environmental Information, 2022: ETOPO 2022\n"
		"//! 15 Arc-Second Global Relief Model, <https://doi.org/10.25921/fd45-gt74>), which may\n"
		"//! be used and redistributed for free.\n"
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
		+ rust_list("DESERTS", "/// The great sandy deserts, such as the Sahara.", sand)
		+ "\n\n"
		+ rust_list(
			"HILLS",
			"/// Land higher than 500 metres (on average over half a degree), outside Antarctica\n"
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
			"SNOW",
			"/// Where snow lies all year: land with a peak above the snowline, about 5,000 metres\n"
			"/// in the tropics, falling to 1,000 metres towards the poles.",
			snow,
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
		+ rust_list(
			"DEEPEST_SEA",
			"/// The deepest basins and trenches: sea deeper than 5,500 metres, as for [`DEEP_SEA`].",
			deepest_sea,
		)
		+ "\n\n"
		+ "/// Where people live, for the city lights: flat `longitude, latitude, brightness`\n"
		+ "/// triples, brightness from 0 to 100 rising with the population (on a log scale).\n"
		+ f"pub const CITIES: &[i16] = &[{city_text}];\n"
	)
	OUTPUT.write_text(text, encoding="utf-8")
	points = sum(len(r) - 1 for r in land + water)
	print(
		f"wrote {OUTPUT}: {len(land)} land outlines, {len(water)} water, {points} points, "
		f"{len(ice)} ice ({sum(map(len, ice))} points), "
		f"{len(sand)} deserts ({sum(map(len, sand))} points), "
		f"heights {[sum(map(len, b)) for b in (hills, highlands, high_mountains)]} points, "
		f"snow {sum(map(len, snow))} points, "
		f"depths {[sum(map(len, b)) for b in (deep_sea, deepest_sea)]} points, "
		f"{len(shelf)} shelf outlines ({sum(map(len, shelf))} points), {city_count} cities"
	)


if __name__ == "__main__":
	main()
