#!/usr/bin/env bash
# Builds premiere-ffi and generates the Swift and Kotlin bindings (UniFFI library mode).
#
#   scripts/gen-bindings.sh [--release]
#
# Output (git-ignored, regenerate at will):
#   mobile/ios/Kit/Generated/   premiere_ffi.swift, premiere_ffiFFI.h, premiere_ffiFFI.modulemap
#   mobile/android/generated/   uniffi/premiere_ffi/premiere_ffi.kt
set -euo pipefail

cd "$(dirname "$0")/.."

PROFILE_DIR=debug
CARGO_PROFILE_ARGS=()
if [[ "${1:-}" == "--release" ]]; then
    PROFILE_DIR=release
    CARGO_PROFILE_ARGS=(--release)
fi

case "$(uname -s)" in
    Darwin) LIB_EXT=dylib ;;
    MINGW* | MSYS* | CYGWIN*) LIB_EXT=dll ;;
    *) LIB_EXT=so ;;
esac

echo "==> building premiere-ffi ($PROFILE_DIR)"
cargo build -p premiere-ffi --features cli ${CARGO_PROFILE_ARGS[@]+"${CARGO_PROFILE_ARGS[@]}"}

LIB="${CARGO_TARGET_DIR:-target}/$PROFILE_DIR/libpremiere_ffi.$LIB_EXT"
[[ -f "$LIB" ]] || { echo "missing $LIB" >&2; exit 1; }
BINDGEN="${CARGO_TARGET_DIR:-target}/$PROFILE_DIR/uniffi-bindgen"

SWIFT_OUT=mobile/ios/Kit/Generated
KOTLIN_OUT=mobile/android/generated
rm -rf "$SWIFT_OUT" "$KOTLIN_OUT"
mkdir -p "$SWIFT_OUT" "$KOTLIN_OUT"

echo "==> Swift  -> $SWIFT_OUT"
"$BINDGEN" generate --library "$LIB" --language swift --no-format --out-dir "$SWIFT_OUT"

echo "==> Kotlin -> $KOTLIN_OUT"
"$BINDGEN" generate --library "$LIB" --language kotlin --no-format --out-dir "$KOTLIN_OUT"

echo "==> done"
find "$SWIFT_OUT" "$KOTLIN_OUT" -type f | sort
