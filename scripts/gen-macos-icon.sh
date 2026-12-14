#!/usr/bin/env bash
# Render assets/audious.svg as the 1024×1024 PNG that scripts/bundle-macos.sh turns into the
# macOS app icon. Run it again after changing the SVG, and commit the PNG (the Mac build uses it
# as is, so the Mac needs no SVG tools).
#
# macOS icons leave a margin around the rounded square: on Apple's 1024 px grid the square is
# 824 px wide (about 80 %). The SVG's square is 112 of 128 units, so the picture is drawn into a
# wider view box (139.2 units, centred) instead of being redrawn.
#
# Needs rsvg-convert (Arch: librsvg; Homebrew: librsvg).
set -euo pipefail
cd "$(dirname "$0")/.."

OUT=assets/macos/AppIcon.png
sed 's/viewBox="0 0 128 128"/viewBox="-5.6 -5.6 139.2 139.2"/' assets/audious.svg |
	rsvg-convert --width 1024 --height 1024 --output "$OUT"
echo "Wrote $OUT"
