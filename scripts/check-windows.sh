#!/usr/bin/env bash
# Checks from Linux that the Windows version compiles, without a Windows computer:
#
#   scripts/check-windows.sh            # Clippy, warnings count as errors (as in CI)
#   scripts/check-windows.sh check      # only `cargo check`, a little faster
#
# It checks types and borrowing, but builds no program and runs no tests: that needs Microsoft's
# linker, and happens in the `windows` job in .github/workflows/ci.yml.
#
# Needs Rust's Windows standard library, once:  rustup target add x86_64-pc-windows-msvc
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=x86_64-pc-windows-msvc
# A folder of its own, so this can run next to an ordinary Linux build.
export CARGO_TARGET_DIR=target/windows-check
if ! rustup target list --installed | grep -qx "$TARGET"; then
	echo "Rust's Windows library is missing. Install it with: rustup target add $TARGET" >&2
	exit 1
fi

# A few dependencies (libopus among them) contain C code, whose build needs Microsoft's compiler.
# Its result is only used when linking, which a check never does. So stand-ins take the place of
# the C tools: they accept any arguments and write an empty file where a result is expected.
TOOLS=$(pwd)/$CARGO_TARGET_DIR/tools
mkdir -p "$TOOLS"
cat > "$TOOLS/clang-cl" <<'STUB'
#!/usr/bin/env bash
while [ $# -gt 0 ]; do
	case "$1" in
		-out:* | /out:* | -OUT:* | /OUT:*) : > "${1#*:}" ;;
		-o | /Fo | -Fo) shift; : > "$1" ;;
		-o* | -Fo* | /Fo*) out=${1#-o}; out=${out#[-/]Fo}; : > "$out" ;;
	esac
	shift
done
STUB
chmod +x "$TOOLS/clang-cl"
cp "$TOOLS/clang-cl" "$TOOLS/llvm-lib"
cp "$TOOLS/clang-cl" "$TOOLS/cmake"

export CC_x86_64_pc_windows_msvc=$TOOLS/clang-cl
export CXX_x86_64_pc_windows_msvc=$TOOLS/clang-cl
export AR_x86_64_pc_windows_msvc=$TOOLS/llvm-lib
export CMAKE_x86_64_pc_windows_msvc=$TOOLS/cmake

case "${1:-clippy}" in
	clippy) cargo clippy -q --locked --target "$TARGET" --all-targets -- -D warnings ;;
	check) cargo check -q --locked --target "$TARGET" --all-targets ;;
	*)
		echo "usage: $0 [clippy|check]" >&2
		exit 2
		;;
esac
echo "The Windows version compiles (checked, not built)."
