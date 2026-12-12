#!/usr/bin/env python3
"""Generate crates/audious-gui/src/earth_land.rs from Natural Earth's maps.

Natural Earth (https://www.naturalearthdata.com) is in the public domain: free to use for any
purpose, with no credit required. This script downloads its simplified world land outlines
(1:110m), its populated places (1:50m), its ice sheets and glaciers (1:110m) and its named
regions (1:50m, for the deserts), as GeoJSON, and writes them as Rust constants for the Earth
visualizer: the land to draw, its ice and deserts, and where its city lights go.

Usage (from the repository root):
    python3 scripts/gen-earth-land.py        # download, then write the file
    python3 scripts/gen-earth-land.py LAND.geojson PLACES.geojson ICE.geojson REGIONS.geojson
                                             # use downloaded files instead
Then run `cargo fmt` to lay the numbers out in the usual style.
"""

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


def load(path, source):
	if path:
		with open(path, encoding="utf-8") as f:
			return json.load(f)
	with urllib.request.urlopen(source, timeout=60) as response:
		return json.load(response)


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
	data = load(land_path, LAND_SOURCE)
	ice = [r for r in (thinned(outer) for outer, _ in rings(load(ice_path, ICE_SOURCE))) if r]
	sand = [r for r in (thinned(outer) for outer in deserts(load(regions_path, REGIONS_SOURCE))) if r]
	city_text, city_count = cities(load(places_path, PLACES_SOURCE))
	land, water = [], []
	for outer, holes in rings(data):
		land.append(outer)
		water.extend(holes)
	header = (
		"//! The world's land, ice, deserts and cities, from Natural Earth's 1:110m land\n"
		"//! polygons and glaciated areas, and 1:50m geography regions and populated places\n"
		"//! (<https://www.naturalearthdata.com>), which are in the public domain.\n"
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
		+ "/// Where people live, for the city lights: flat `longitude, latitude, brightness`\n"
		+ "/// triples, brightness from 0 to 100 rising with the population (on a log scale).\n"
		+ f"pub const CITIES: &[i16] = &[{city_text}];\n"
	)
	OUTPUT.write_text(text, encoding="utf-8")
	points = sum(len(r) - 1 for r in land + water)
	print(
		f"wrote {OUTPUT}: {len(land)} land outlines, {len(water)} water, {points} points, "
		f"{len(ice)} ice ({sum(map(len, ice))} points), "
		f"{len(sand)} deserts ({sum(map(len, sand))} points), {city_count} cities"
	)


if __name__ == "__main__":
	main()
