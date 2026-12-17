#!/usr/bin/env bash
# Build Audious.app, a double-clickable macOS app, in target/release/.
#
#   ./scripts/bundle-macos.sh
#
# Then drag target/release/Audious.app into Applications (or run
# `cp -R target/release/Audious.app /Applications/`).
#
# The app is signed "ad hoc" (no Apple developer account), which is enough to run it on the Mac
# that built it. Copied to another Mac it is blocked at first; see docs/MACOS.md.
#
# Runs on macOS only: it uses Apple's sips, iconutil and codesign.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "$(uname)" != "Darwin" ]]; then
	echo "This script builds the macOS app and has to run on a Mac." >&2
	exit 1
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
APP=target/release/Audious.app

cargo build --release --bin audious-gui

echo "Bundling $APP (version $VERSION)"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/audious-gui "$APP/Contents/MacOS/Audious"
sed "s/@VERSION@/$VERSION/g" assets/macos/Info.plist >"$APP/Contents/Info.plist"

# The icon: one PNG per size macOS asks for, packed into an .icns file.
ICONSET=$(mktemp -d)/AppIcon.iconset
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
	sips -z "$size" "$size" assets/macos/AppIcon.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
	double=$((size * 2))
	sips -z "$double" "$double" assets/macos/AppIcon.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil --convert icns "$ICONSET" --output "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$(dirname "$ICONSET")"

codesign --force --deep --sign - "$APP"
echo "Done: $APP"
