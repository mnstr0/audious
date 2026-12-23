#!/usr/bin/env bash
# Download reference files for formats that no program here can make (Monkey's Audio, Shorten) and
# for unusual WavPack files, into ./test-audio/reference (git-ignored). About 7 MB, from the
# FFmpeg project's public test suite. Only the test `reference_files_decode_exactly` needs them.
set -euo pipefail
OUT="${1:-test-audio/reference}"
SITE="https://fate-suite.ffmpeg.org"
FILES=(
	lossless-audio/luckynight-mac394b1-c4000.ape
	lossless-audio/luckynight-partial.ape
	lossless-audio/24bit-interim-mono-fast.ape
	lossless-audio/24bit-interim-mono-continuation.ape
	lossless-audio/24bit-interim-stereo.ape
	lossless-audio/sine-24bit-mac1326-c5000.ape
	lossless-audio/luckynight-partial.shn
	wavpack/lossless/32bit_float-partial.wv
	wavpack/num_channels/panslab_sample_5.1_16bit-partial.wv
	wavpack/special/clipping.wv
	wavpack/special/false_stereo.wv
)
mkdir -p "$OUT"
for file in "${FILES[@]}"; do
	curl --fail --silent --show-error --output "$OUT/$(basename "$file")" "$SITE/$file"
done
ls -1 "$OUT"
