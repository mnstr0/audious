#!/usr/bin/env bash
# Turn assets/audious.svg into assets/windows/audious.res, the icon that crates/audious-gui/build.rs
# puts inside audious-gui.exe. Run it again after changing the SVG, and commit the result (the
# Windows build uses it as is, so it needs no icon tools).
#
# A .res file is what Microsoft's resource compiler would make of an icon: a list of numbered
# "resources" that the linker copies into the program. The format is simple enough to write here.
#
# Needs rsvg-convert (Arch: librsvg), magick (Arch: imagemagick) and python3.
set -euo pipefail
cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
SIZES=(16 20 24 32 40 48 64 256)
for size in "${SIZES[@]}"; do
	rsvg-convert --width "$size" --height "$size" --output "$WORK/$size.png" assets/audious.svg
done
(cd "$WORK" && magick "${SIZES[@]/%/.png}" audious.ico)

python3 - "$WORK/audious.ico" assets/windows/audious.res <<'PY'
import struct
import sys

RT_ICON, RT_GROUP_ICON = 3, 14
ENGLISH_US = 0x0409


def resource(kind, number, data):
    """One entry of a .res file: a 32-byte header, then the data, padded to 4 bytes."""
    header = struct.pack("<IIHHHHIHHII", len(data), 32, 0xFFFF, kind, 0xFFFF, number,
                         0, 0x1030, ENGLISH_US if kind else 0, 0, 0)
    return header + data + b"\0" * (-len(data) % 4)


ico = open(sys.argv[1], "rb").read()
count = struct.unpack_from("<H", ico, 4)[0]
# The program's icon is a group, listing the pictures of each size by their number.
group = struct.pack("<HHH", 0, 1, count)
pictures = b""
for i in range(count):
    entry = 6 + 16 * i
    size, offset = struct.unpack_from("<II", ico, entry + 8)
    group += ico[entry:entry + 12] + struct.pack("<H", i + 1)
    pictures += resource(RT_ICON, i + 1, ico[offset:offset + size])

with open(sys.argv[2], "wb") as out:
    # Every .res file starts with an empty entry. GPUI looks for icon number 1.
    out.write(struct.pack("<IIHHHHIHHII", 0, 32, 0xFFFF, 0, 0xFFFF, 0, 0, 0, 0, 0, 0))
    out.write(pictures + resource(RT_GROUP_ICON, 1, group))
print(f"Wrote {sys.argv[2]} ({count} sizes)")
PY
