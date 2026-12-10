#!/usr/bin/env bash
# Builds libpremiere_ffi.so for Android with cargo-ndk into the app's jniLibs.
#
#   scripts/build-android.sh [--debug]
#
# Needs: ANDROID_NDK_HOME (or an NDK under $ANDROID_HOME/ndk), cargo-ndk,
#   rustup target add aarch64-linux-android x86_64-linux-android
# Then: scripts/gen-bindings.sh && (cd mobile/android && ./gradlew :app:assembleDebug)
set -euo pipefail

cd "$(dirname "$0")/.."

PROFILE_ARGS=(--release)
if [[ "${1:-}" == "--debug" ]]; then
    PROFILE_ARGS=()
fi

if [[ -z "${ANDROID_NDK_HOME:-}" && -n "${ANDROID_HOME:-}" && -d "$ANDROID_HOME/ndk" ]]; then
    ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$(ls "$ANDROID_HOME/ndk" | sort -V | tail -n 1)"
    export ANDROID_NDK_HOME
fi
echo "==> NDK: ${ANDROID_NDK_HOME:-<cargo-ndk default>}"

OUT=mobile/android/app/src/main/jniLibs
rm -rf "$OUT"
# minSdk of the app is 26.
cargo ndk -t arm64-v8a -t x86_64 --platform 26 -o "$OUT" build -p premiere-ffi ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"}

find "$OUT" -name '*.so' -exec ls -lh {} \;
