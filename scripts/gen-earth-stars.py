#!/usr/bin/env python3
"""Generate crates/audious-gui/src/earth_stars.rs from ESA's Hipparcos Catalogue.

The Hipparcos Catalogue (ESA, 1997: The Hipparcos and Tycho Catalogues, ESA SP-1200) gives the
place and brightness of 118,000 stars, measured by ESA's Hipparcos satellite. It is
distributed under the CC BY-NC 3.0 IGO licence
(https://creativecommons.org/licenses/by-nc/3.0/igo/): free to use and share, but not for
commercial purposes, crediting ESA ("Credit: ESA"). This script reads the copy kept by NASA's
HEASARC archive (one star per line, the columns separated by `|`).

It keeps every star the eye can see on a dark night (magnitude 6 or brighter, about 5,000 of
them).
Stars closer together than a screen pixel (double stars the catalogue lists one by one, such
as Alpha Centauri A and B) are first merged into one, with their light added together. Each
star keeps its colour index (B-V: how much brighter it is in yellow-green light than in blue
light, which says how hot it is and so what colour it shines).

Usage (from the repository root):
    python3 scripts/gen-earth-stars.py                     # download, then write the file
    python3 scripts/gen-earth-stars.py hipparcos.tdat.gz   # use a downloaded file instead
Then run `cargo fmt` to lay the numbers out in the usual style.
"""

import gzip
import io
import math
import sys
import urllib.request
from pathlib import Path

SOURCE = "https://heasarc.gsfc.nasa.gov/FTP/heasarc/dbase/tdat_files/heasarc_hipparcos.tdat.gz"
OUTPUT = Path(__file__).resolve().parent.parent / "crates/audious-gui/src/earth_stars.rs"

# The faintest star kept (magnitude: bigger numbers are fainter; the eye's limit on a dark
# night is about 6).
FAINTEST = 6.0
# Stars this much fainter than FAINTEST are still read, so that a pair of them can add up to
# a star bright enough to keep.
MERGE_MARGIN = 1.0
# Stars closer than this (degrees) are drawn as one.
MERGE_DISTANCE = 0.05

# The columns used, counted from 0 in each line (see `line[1]` in the file's header).
RA_COLUMN = 1
DEC_COLUMN = 2
VMAG_COLUMN = 7
BV_COLUMN = 38
# The colour index used for a star the catalogue has none for (about the Sun's).
DEFAULT_BV = 0.65


def load_lines(path):
	"""The catalogue's lines, from `path` if given, otherwise downloaded."""
	if path:
		with open(path, "rb") as f:
			data = f.read()
	else:
		with urllib.request.urlopen(SOURCE, timeout=600) as response:
			data = response.read()
	return io.TextIOWrapper(io.BytesIO(gzip.decompress(data)), encoding="utf-8").readlines()


def read_stars(lines):
	"""Every star bright enough to matter, as (right ascension, declination, magnitude, colour
	index or None)."""
	stars = []
	in_data = False
	for line in lines:
		line = line.strip()
		if line == "<DATA>":
			in_data = True
			continue
		if not in_data or line == "<END>" or not line:
			continue
		columns = line.split("|")
		try:
			ra = float(columns[RA_COLUMN])
			dec = float(columns[DEC_COLUMN])
			vmag = float(columns[VMAG_COLUMN])
		except (ValueError, IndexError):
			continue
		try:
			bv = float(columns[BV_COLUMN])
		except (ValueError, IndexError):
			bv = None
		if vmag <= FAINTEST + MERGE_MARGIN:
			stars.append((ra, dec, vmag, bv))
	return stars


def direction(ra, dec):
	"""A unit vector towards (ra, dec), in degrees."""
	ra, dec = math.radians(ra), math.radians(dec)
	return (math.cos(dec) * math.cos(ra), math.cos(dec) * math.sin(ra), math.sin(dec))


def light(vmag):
	"""How much light a star of magnitude `vmag` gives (5 magnitudes is 100 times)."""
	return 10 ** (-0.4 * vmag)


def merged(stars):
	"""The stars with each group closer than MERGE_DISTANCE made into one: its light added up,
	its place and colour index the light-weighted middle of the group's."""
	# Brightest first, so each group gathers round its brightest star.
	stars = sorted(stars, key=lambda star: star[2])
	cosine = math.cos(math.radians(MERGE_DISTANCE))
	used = [False] * len(stars)
	# Sorted by declination, so only nearby rows need comparing.
	by_dec = sorted(range(len(stars)), key=lambda i: stars[i][1])
	position = {i: rank for rank, i in enumerate(by_dec)}
	result = []
	for i, (ra, dec, vmag, _) in enumerate(stars):
		if used[i]:
			continue
		used[i] = True
		here = direction(ra, dec)
		group = [i]
		for step in (-1, 1):
			rank = position[i] + step
			while 0 <= rank < len(by_dec):
				j = by_dec[rank]
				if abs(stars[j][1] - dec) > MERGE_DISTANCE:
					break
				there = direction(stars[j][0], stars[j][1])
				if not used[j] and sum(a * b for a, b in zip(here, there)) >= cosine:
					used[j] = True
					group.append(j)
				rank += step
		total = sum(light(stars[j][2]) for j in group)
		x, y, z = (
			sum(light(stars[j][2]) * direction(stars[j][0], stars[j][1])[k] for j in group)
			for k in range(3)
		)
		ra = math.degrees(math.atan2(y, x)) % 360.0
		dec = math.degrees(math.atan2(z, math.hypot(x, y)))
		coloured = [j for j in group if stars[j][3] is not None]
		bv = None
		if coloured:
			bv = sum(light(stars[j][2]) * stars[j][3] for j in coloured) / sum(
				light(stars[j][2]) for j in coloured
			)
		result.append((ra, dec, -2.5 * math.log10(total), bv))
	return result


def hundredths(value):
	return int(round(value * 100))


def wrapped(ra):
	"""Right ascension (0 to 360 degrees) as -180 to 180, so it fits the file's numbers."""
	return ra - 360.0 if ra > 180.0 else ra


def main():
	path = sys.argv[1] if len(sys.argv) > 1 else None
	stars = merged(read_stars(load_lines(path)))
	kept = sorted((star for star in stars if star[2] <= FAINTEST), key=lambda star: star[2])
	uncoloured = sum(1 for star in kept if star[3] is None)
	rows = [
		(hundredths(wrapped(ra)), hundredths(dec), hundredths(vmag), hundredths(DEFAULT_BV if bv is None else bv))
		for ra, dec, vmag, bv in kept
	]
	numbers = ", ".join(f"[{ra}, {dec}, {vmag}, {bv}]" for ra, dec, vmag, bv in rows)
	OUTPUT.write_text(
		"//! The brightest stars in the sky, from ESA's Hipparcos Catalogue (ESA, 1997: The\n"
		"//! Hipparcos and Tycho Catalogues, ESA SP-1200), which is distributed under the\n"
		"//! CC BY-NC 3.0 IGO licence (free to use and share, but not for commercial purposes).\n"
		"//! Credit: ESA.\n"
		"//!\n"
		"//! Generated by `scripts/gen-earth-stars.py`; don't edit by hand. Every star of\n"
		f"//! magnitude {FAINTEST:.0f} or brighter, brightest first, with stars closer than\n"
		f"//! {MERGE_DISTANCE} degrees merged into one. Each is `[right ascension, declination,\n"
		"//! magnitude, colour index]` in whole hundredths (of a degree, or of a magnitude). Right\n"
		"//! ascension is counted east like a longitude, from -180 to 180 degrees, and magnitude\n"
		"//! goes down as stars get brighter (the brightest, Sirius, is below 0). The colour index\n"
		"//! (B-V) goes from about -0.3 for the hottest, bluest stars to about 2 for the coolest,\n"
		f"//! reddest ones ({DEFAULT_BV} where the catalogue has none).\n"
		"\n"
		"/// The stars to draw, brightest first.\n"
		f"pub const BRIGHT_STARS: &[[i16; 4]] = &[{numbers}];\n",
		encoding="utf-8",
	)
	print(f"{len(rows)} stars (from {len(stars)} after merging, {uncoloured} without a colour) written to {OUTPUT}")


if __name__ == "__main__":
	main()
