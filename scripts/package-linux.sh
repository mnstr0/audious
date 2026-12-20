#!/usr/bin/env bash
# Package the Linux release downloads into dist/:
#
#   audious-<version>-linux-x86_64.tar.gz   both programs, desktop entry, icon, licences
#   Audious-<version>-x86_64.AppImage       the desktop player as one runnable file
#
#   cargo build --release --locked --bin audious-gui --bin audious
#   ./scripts/package-linux.sh
#
# The release workflow (.github/workflows/release.yml) runs this; it also works locally.
# The AppImage is made with linuxdeploy, downloaded once into target/tools/. It bundles the
# libraries the player links against (libopus, xkbcommon, xcb) but leaves out glibc, ALSA and
# the GPU drivers, which must come from the user's system.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "$(uname)" != "Linux" ]]; then
	echo "This script packages the Linux release and has to run on Linux." >&2
	exit 1
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
ARCH=$(uname -m)
DIST=dist
TOOLS=target/tools

for bin in audious-gui audious; do
	if [[ ! -x "target/release/$bin" ]]; then
		echo "target/release/$bin is missing. Build first:" >&2
		echo "  cargo build --release --locked --bin audious-gui --bin audious" >&2
		exit 1
	fi
done

mkdir -p "$DIST" "$TOOLS"

# --- tar.gz -------------------------------------------------------------------------------
NAME="audious-$VERSION-linux-$ARCH"
STAGE=$(mktemp -d)
mkdir -p "$STAGE/$NAME"
cp target/release/audious-gui target/release/audious "$STAGE/$NAME/"
cp assets/audious.desktop assets/audious.svg "$STAGE/$NAME/"
cp LICENSE-MIT LICENSE-APACHE THIRD-PARTY-NOTICES.md THIRD-PARTY-CRATES.md "$STAGE/$NAME/"
cat >"$STAGE/$NAME/INSTALL.txt" <<'EOF'
Audious for Linux

Run the desktop player:     ./audious-gui
Run the terminal player:    ./audious play song.flac

To install for your user, with a launcher entry and icon:

    install -Dm755 audious-gui audious -t ~/.local/bin
    install -Dm644 audious.desktop -t ~/.local/share/applications
    install -Dm644 audious.svg -t ~/.local/share/icons/hicolor/scalable/apps

Needs: a Vulkan driver, ALSA (PipeWire's ALSA plugin on PipeWire systems), libopus and
libxkbcommon-x11 (on Arch: pacman -S opus libxkbcommon-x11 alsa-lib).
EOF
tar -C "$STAGE" -czf "$DIST/$NAME.tar.gz" "$NAME"
rm -rf "$STAGE"
echo "Made $DIST/$NAME.tar.gz"

# --- AppImage -----------------------------------------------------------------------------
LINUXDEPLOY="$TOOLS/linuxdeploy-$ARCH.AppImage"
if [[ ! -x "$LINUXDEPLOY" ]]; then
	echo "Downloading linuxdeploy"
	curl -fsSL -o "$LINUXDEPLOY" \
		"https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$ARCH.AppImage"
	chmod +x "$LINUXDEPLOY"
fi

APPDIR=$(mktemp -d)/AppDir
APPIMAGE="Audious-$VERSION-$ARCH.AppImage"
# Runs linuxdeploy without FUSE (CI machines and containers often lack it). LDAI_OUTPUT names
# the file the AppImage plugin writes.
APPIMAGE_EXTRACT_AND_RUN=1 LDAI_OUTPUT="$DIST/$APPIMAGE" "$LINUXDEPLOY" \
	--appdir "$APPDIR" \
	--executable target/release/audious-gui \
	--desktop-file assets/audious.desktop \
	--icon-file assets/audious.svg \
	--output appimage
rm -rf "$(dirname "$APPDIR")"
echo "Made $DIST/$APPIMAGE"
