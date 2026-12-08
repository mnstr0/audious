#!/usr/bin/env bash
# Regenerates THIRD-PARTY-CRATES.md, the licence of every Rust crate built into Audious.
# Run it after adding, removing or updating dependencies (e.g. after `cargo update`).
# Settings are in about.toml, the layout of the file in about.hbs.
set -euo pipefail

cd "$(dirname "$0")/.."

if ! cargo about --version >/dev/null 2>&1; then
	echo "cargo-about is not installed. Install it with: cargo install --locked cargo-about --features cli" >&2
	exit 1
fi

cargo about generate --workspace --output-file THIRD-PARTY-CRATES.md about.hbs
echo "Wrote THIRD-PARTY-CRATES.md"
