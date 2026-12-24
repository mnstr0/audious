#!/usr/bin/env bash
# Package the Windows release download into dist/:
#
#   Audious-<version>-windows-x86_64.zip   both programs, a short guide and the licences
#
#   cargo build --release --locked --target x86_64-pc-windows-msvc --bin audious-gui --bin audious
#   ./scripts/package-windows.sh
#
# The release workflow (.github/workflows/release.yml) runs this, in the Git Bash and with the 7z
# that GitHub's Windows machines have.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
BUILD=target/x86_64-pc-windows-msvc/release
NAME="Audious-$VERSION-windows-x86_64"

for bin in audious-gui.exe audious.exe; do
	if [[ ! -f "$BUILD/$bin" ]]; then
		echo "$BUILD/$bin is missing. Build it first (see the top of this script)." >&2
		exit 1
	fi
done

STAGE=$(mktemp -d)
mkdir -p "$STAGE/$NAME" dist
cp "$BUILD/audious-gui.exe" "$BUILD/audious.exe" "$STAGE/$NAME/"
cp LICENSE-APACHE NOTICE THIRD-PARTY-NOTICES.md THIRD-PARTY-CRATES.md "$STAGE/$NAME/"
cat >"$STAGE/$NAME/README.txt" <<'TXT'
Audious for Windows 10 and 11 (64-bit)

Desktop player:     double-click audious-gui.exe
Terminal player:    .\audious.exe play song.flac

There is nothing to install: keep this folder wherever you like. To remove Audious, delete it.
Settings and playlists are in %APPDATA%\audious, the library cache in %LOCALAPPDATA%\audious.

Windows may say "Windows protected your PC" the first time, because the programs aren't signed
with a paid certificate. Click "More info", then "Run anyway".

This version is experimental. Please report problems at https://github.com/mnstr0/audious/issues
TXT
# Notepad on older Windows 10 versions needs Windows' line endings.
sed -i 's/$/\r/' "$STAGE/$NAME/README.txt"

OUT="$PWD/dist/$NAME.zip"
rm -f "$OUT"
(cd "$STAGE" && 7z a -tzip -bso0 "$NAME.zip" "$NAME")
mv "$STAGE/$NAME.zip" "$OUT"
rm -rf "$STAGE"
echo "Made dist/$NAME.zip"
