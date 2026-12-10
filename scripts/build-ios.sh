#!/usr/bin/env bash
# Builds the Rust core for iOS and packages it for the PremiereAIKit Swift package.
#
#   scripts/build-ios.sh [--debug]
#
# Needs macOS with Xcode and:
#   rustup target add aarch64-apple-ios aarch64-apple-ios-sim
#
# Output (git-ignored):
#   mobile/ios/Kit/PremiereFFI.xcframework   static libpremiere_ffi.a, device + Apple-silicon simulator
#   mobile/ios/Kit/Generated/                Swift bindings (scripts/gen-bindings.sh)
#
# Then: cd mobile/ios && xcodegen generate && open PremiereAI.xcodeproj
set -euo pipefail

cd "$(dirname "$0")/.."

PROFILE=release
PROFILE_ARGS=(--release)
if [[ "${1:-}" == "--debug" ]]; then
    PROFILE=debug
    PROFILE_ARGS=()
fi

# Matches the deployment target in mobile/ios/project.yml and Kit/Package.swift.
export IPHONEOS_DEPLOYMENT_TARGET=16.0

TARGET_DIR="${CARGO_TARGET_DIR:-target}"
TARGETS=(aarch64-apple-ios aarch64-apple-ios-sim)
for target in "${TARGETS[@]}"; do
    echo "==> premiere-ffi for $target ($PROFILE)"
    # Static library only: the app links it into its own binary.
    cargo rustc -p premiere-ffi --lib --crate-type staticlib --target "$target" ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"}
done

scripts/gen-bindings.sh

HEADERS="$TARGET_DIR/ios-headers"
rm -rf "$HEADERS"
mkdir -p "$HEADERS"
cp mobile/ios/Kit/Generated/premiere_ffiFFI.h "$HEADERS/"
# Xcode only picks up a modulemap named module.modulemap inside an XCFramework.
cp mobile/ios/Kit/Generated/premiere_ffiFFI.modulemap "$HEADERS/module.modulemap"

OUT=mobile/ios/Kit/PremiereFFI.xcframework
rm -rf "$OUT"
ARGS=()
for target in "${TARGETS[@]}"; do
    ARGS+=(-library "$TARGET_DIR/$target/$PROFILE/libpremiere_ffi.a" -headers "$HEADERS")
done
xcodebuild -create-xcframework "${ARGS[@]}" -output "$OUT"

echo "==> done"
ls -R "$OUT" | head -n 30
