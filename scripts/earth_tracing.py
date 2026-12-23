"""What the scripts that make the Earth visualizer's maps share: reading NOAA's ETOPO 2022, and
tracing outlines round parts of a grid. Used by `gen-earth-land.py` and `gen-earth-ice.py`."""

import math
import sys
import urllib.request
from array import array
from pathlib import Path

ETOPO_SOURCE = (
	"https://coastwatch.pfeg.noaa.gov/erddap/griddap/ETOPO_2022_v1_15s.dods"
	"?z%5B({}):20:({})%5D%5B(-179.9583):20:(179.9583)%5D"
)
# The latitudes asked for, in bands, as one request for them all is too big.
BANDS = [(-89.9583, -60.0417), (-59.9583, 0), (0.0417, 54.9583), (55.0417, 89.9583)]


def numbers(data, start, kind):
	"""The list of numbers at `start` in a DODS answer, and where it ends: its length twice (4
	bytes each), then the numbers, all with the biggest byte first."""
	count = int.from_bytes(data[start : start + 4], "big")
	found = array(kind)
	end = start + 8 + count * found.itemsize
	found.frombytes(data[start + 8 : end])
	if sys.byteorder == "little":
		found.byteswap()
	return found, end


def etopo_points(paths):
	"""Every point (latitude, longitude, height in metres) of ETOPO 2022, one every twelfth of a
	degree, from the files at `paths` (one for each of `BANDS`), or downloaded if there are none."""
	for k, (south, north) in enumerate(BANDS):
		if paths:
			data = Path(paths[k]).read_bytes()
		else:
			with urllib.request.urlopen(ETOPO_SOURCE.format(south, north), timeout=600) as response:
				data = response.read()
		heights, end = numbers(data, data.index(b"\nData:\n") + 7, "f")
		latitudes, end = numbers(data, end, "d")
		longitudes, _ = numbers(data, end, "d")
		assert len(heights) == len(latitudes) * len(longitudes)
		for r, lat in enumerate(latitudes):
			for c, lon in enumerate(longitudes):
				height = heights[r * len(longitudes) + c]
				yield lat, lon, height if height == height else 0.0


def contours(grid, per_degree, level):
	"""The closed outlines round everything in `grid` that reaches `level`, as lists of
	(longitude, latitude), with the inside on the right. `grid` covers the world with a byte for
	each square, `per_degree` of them to a degree, from the north pole down and longitude -180
	eastwards. Each square's value is at its middle, and an outline crosses between two middles
	just where the value would reach `level` (the "marching squares" method), so it isn't tied to
	the grid's corners. Shapes are cut off at longitude 180 and the poles."""
	columns, rows = 360 * per_degree, 180 * per_degree
	# A border of squares that don't reach `level` closes the shapes at the edges of the map.
	wide = columns + 2
	border = bytes(wide)
	grid = border + b"".join(
		b"\0" + grid[r * columns : (r + 1) * columns] + b"\0" for r in range(rows)
	) + border
	reaches = grid.translate(bytes(value >= level for value in range(256)))

	def crossing(a, b):
		v1, v2 = grid[a], grid[b]
		share = (level - v1) / (v2 - v1)
		(r1, c1), (r2, c2) = divmod(a, wide), divmod(b, wide)
		c, r = c1 + (c2 - c1) * share - 1, r1 + (r2 - r1) * share - 1
		lon, lat = (c + 0.5) / per_degree - 180, 90 - (r + 0.5) / per_degree
		if min(c1, c2) == 0 or max(c1, c2) == wide - 1:
			lon = math.copysign(180, lon)
		if min(r1, r2) == 0 or max(r1, r2) == rows + 1:
			lat = math.copysign(90, lat)
		return (lon, lat)

	following, places = {}, {}
	for r in range(rows + 1):
		row = reaches[r * wide : (r + 2) * wide]
		if not any(row):
			continue
		for c in range(wide - 1):
			inside = (row[c], row[c + 1], row[wide + c + 1], row[wide + c])
			if inside in ((0, 0, 0, 0), (1, 1, 1, 1)):
				continue
			first = r * wide + c
			corners = (first, first + 1, first + wide + 1, first + wide)
			# Going round the square, the outline leaves where the inside ends and comes back
			# where it starts. With two of each (a saddle), each end goes to the start before it.
			ends, starts = [], []
			for k in range(4):
				a, b = corners[k], corners[(k + 1) % 4]
				if inside[k] != inside[(k + 1) % 4]:
					side = (min(a, b), max(a, b))
					places[side] = crossing(*side)
					(ends if inside[k] else starts).append((k, side))
			for k, side in ends:
				before = min(starts, key=lambda start: (k - start[0]) % 4)
				following[side] = before[1]
	found = []
	while following:
		here = next(iter(following))
		ring = []
		while here in following:
			ring.append(places[here])
			here = following.pop(here)
		if len(ring) >= 3:
			found.append(ring)
	return found


def area(points):
	"""The area (square degrees at the equator) of a closed outline on the globe."""
	twice = sum(x1 * y2 - x2 * y1 for (x1, y1), (x2, y2) in zip(points, points[1:] + points[:1]))
	return abs(twice) / 2 * math.cos(math.radians(points[0][1]))


def straightened(points, stray, squeeze=1.0):
	"""`points` (a closed outline) without those that stray less than `stray` degrees from a
	straight line between others (the Douglas-Peucker method). Degrees of longitude count
	`squeeze` as much as those of latitude: they are shorter away from the equator."""

	def off_line(p, a, b):
		(x, y), (x1, y1), (x2, y2) = p, a, b
		x, x1, x2 = x * squeeze, x1 * squeeze, x2 * squeeze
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
		best, worst = None, stray
		for i in range(first + 1, last):
			d = off_line(points[i], a, b)
			if d > worst:
				best, worst = i, d
		if best is not None:
			keep.add(best)
			stack += [(first, best), (best, last)]
	return [points[i] for i in sorted(keep)]
