# Mobile (iOS / Android)

The mobile apps are thin native UIs over the same Rust core as the desktop app.
`crates/ffi` (`premiere-ffi`) exposes it through [UniFFI](https://mozilla.github.io/uniffi-rs/)
(proc-macro mode, no UDL). The SwiftUI and Compose code under `mobile/` is a **skeleton**: it was
written on Linux and has never been compiled (no Xcode / Android SDK there). Expect small fixes on
first build.

## Architecture

| Lives in Rust (`premiere-core`, later `engine` / `ai`) | Lives in native UI |
|---|---|
| Project format, timeline model, clip/asset/music rules, validation | Screens, navigation, gestures, drag and drop |
| Duration / transition-overlap maths | Photo / file pickers, permissions, share sheet |
| Save / load (`.premiere` JSON) | Choosing where files live (sandbox paths) |
| (planned) rendering, encoding, AI director | Playback preview widgets, progress UI |

The UI holds one `ProjectHandle` (a `uniffi::Object`, `Mutex<Project>` inside). Every edit is a method
call; the UI then re-reads `clips()` / `duration_ms()` and re-renders. Rich data (motion keyframes)
crosses the boundary as JSON strings (`set_clip_motion_json`), flat records are used for lists
(`FfiAsset`, `FfiClip`, `FfiAudioClip`). Errors surface as exceptions (`FfiError` in Swift,
`FfiException` in Kotlin): `Io`, `Serialization`, `Auth`, `Network`, `NotConfigured`, `Unsupported`,
`Cancelled`, `Invalid`, `NotFound`, `Other`.

Naming after generation: Swift uses lowerCamelCase (`handle.addAssetFromPath(path:)`,
`ProjectHandle.fromJson(json:)`, `.crossfade`); Kotlin uses the same camelCase methods with
UPPER_SNAKE enum constants (`FfiTransitionKind.CROSSFADE`) and unsigned types (`ULong`, `UInt`).

## Regenerating bindings

```bash
scripts/gen-bindings.sh            # debug build; add --release for a release build
```

This builds `premiere-ffi` with the `cli` feature (which enables the `uniffi-bindgen` binary) and runs
UniFFI in library mode:

* Swift: `mobile/ios/Generated/` (`premiere_ffi.swift`, `premiere_ffiFFI.h`, `premiere_ffiFFI.modulemap`)
* Kotlin: `mobile/android/generated/uniffi/premiere_ffi/premiere_ffi.kt`

The generated files are **git-ignored**: they are build products that must match the compiled library
exactly (UniFFI embeds API checksums), so regenerate them whenever the Rust API changes. The script
passes `--no-format`, so `swift-format` / `ktlint` are not needed.

## iOS

Prerequisites: macOS, Xcode, `rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios`.

```bash
cargo build -p premiere-ffi --release --target aarch64-apple-ios
cargo build -p premiere-ffi --release --target aarch64-apple-ios-sim
scripts/gen-bindings.sh --release      # on the Mac: produces Generated/

# headers: UniFFI's modulemap must be called module.modulemap inside the framework headers
mkdir -p build/headers
cp mobile/ios/Generated/premiere_ffiFFI.h build/headers/
cp mobile/ios/Generated/premiere_ffiFFI.modulemap build/headers/module.modulemap

xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libpremiere_ffi.a -headers build/headers \
  -library target/aarch64-apple-ios-sim/release/libpremiere_ffi.a -headers build/headers \
  -output mobile/ios/PremiereFFI.xcframework
```

(Add an `x86_64-apple-ios` slice with `lipo` into the simulator library if Intel simulators matter.)

`mobile/ios/Package.swift` wraps the XCFramework (`premiere_ffiFFI` binary target), the generated
Swift (`PremiereFFI`) and the hand written SwiftUI (`PremiereAIKit`: `Theme`, `ProjectViewModel`,
`TimelineView`). `mobile/ios/App/PremiereAIApp.swift` is the `@main` entry point: create an iOS App
target in Xcode, add the local package, and add that file to the target.

## Android

Prerequisites: Android SDK + NDK, `cargo install cargo-ndk`,
`rustup target add aarch64-linux-android x86_64-linux-android`.

```bash
cargo ndk -t arm64-v8a -t x86_64 -o mobile/android/app/src/main/jniLibs build -p premiere-ffi --release
scripts/gen-bindings.sh --release
cd mobile/android && ./gradlew :app:assembleDebug     # needs a Gradle wrapper: `gradle wrapper`
```

The generated Kotlin is added as a source dir of `:app` and loads `libpremiere_ffi.so` through JNA
(`net.java.dev.jna:jna:5.15.0@aar`). `MainActivity.kt` and `ProjectViewModel.kt` mirror the iOS
sample. The package id is `ai.premiere.app`.

## Threading rules

* `ProjectHandle` is `Send + Sync`; calls are serialised by an internal mutex and can come from any thread.
* The core is blocking (no async runtime). Cheap accessors (`name`, `clips`, `duration_ms`, edits) are
  microseconds and may run on the main thread.
* **Anything that touches disk (`load`, `save`, `add_asset_from_path` on big files) and every future
  render / AI call must run off the main thread** (`DispatchQueue` / Swift concurrency on iOS,
  `Dispatchers.IO` on Android).
* `ProgressListener.on_progress` is invoked on the Rust worker thread. Hop to the main thread / post to a
  `StateFlow` before touching UI state, and keep the callback cheap.
* Long operations will take a listener plus (planned) a cancel handle; do not hold UI locks while waiting.
* Do not re-enter `ProjectHandle` from inside a `ProgressListener` callback that was triggered by a call
  holding the project lock; read state after the call returns (the current API never holds the lock while
  calling the listener).

## Roadmap: engine and AI

`ProjectHandle` already marks the extension points:

1. **Render / export**: `render(settings: FfiExportSettings, listener, cancel)` on `ProjectHandle`; takes
   a `snapshot()` under the lock, renders without holding it, returns the output path. Needs
   `premiere-engine` with a mobile encoder backend (VideoToolbox / MediaCodec, since FFmpeg is heavy on device).
2. **AI director**: `direct(brief, listener)` runs `premiere-ai` on a snapshot and swaps the result in with
   `ProjectHandle::replace`. API keys come from the platform keychain / keystore, passed in via a small
   `FfiConfig` record, never stored by Rust.
3. **Media sources**: expose `premiere-media-sources` (local, phone pairing); Photos / MediaStore access
   stays native and hands file paths to `add_asset_from_path`.
4. **Preview frames**: a `render_frame(at_ms) -> Vec<u8>` for scrubbing, once the compositor has a CPU path.

Adding a Rust method = add it inside a `#[uniffi::export] impl ProjectHandle` block, run
`scripts/gen-bindings.sh`, update the view models.
