#!/usr/bin/env bash
# Install the GUI binary, desktop entry and icon for the current user, so audios appears in the
# KDE launcher, gets its taskbar icon, and can be chosen in "Open With" for audio files.
#
#   ./scripts/install-desktop.sh            install
#   ./scripts/install-desktop.sh --remove   uninstall
set -euo pipefail
cd "$(dirname "$0")/.."

# ~/.local/bin is on PATH in most desktop sessions (~/.cargo/bin often isn't).
ROOT="$HOME/.local"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"

if [[ "${1:-}" == "--remove" ]]; then
	rm -f "$APPS/audios.desktop" "$ICONS/audios.svg"
	cargo uninstall --root "$ROOT" audios-gui 2>/dev/null || true
	echo "Removed."
	exit 0
fi

cargo install --path crates/audios-gui --locked --root "$ROOT"
install -Dm644 assets/audios.desktop "$APPS/audios.desktop"
install -Dm644 assets/audios.svg "$ICONS/audios.svg"
update-desktop-database "$APPS" 2>/dev/null || true

echo "Installed audios-gui to $ROOT/bin,"
echo "the desktop entry to $APPS and the icon to $ICONS."
