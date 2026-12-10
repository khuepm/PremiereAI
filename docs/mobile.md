# Mobile (iOS / Android)

The mobile apps are native UIs over the same Rust core as the desktop app. `crates/ffi`
(`premiere-ffi`) exposes it through [UniFFI](https://mozilla.github.io/uniffi-rs/) 0.33 (proc-macro
mode, no UDL). Product logic (project model, AI director, prompt commands, compositor) stays in Rust.
The UIs handle screens, pickers, video decoding and encoding.

| Status | |
|---|---|
| Android (`mobile/android`) | Builds with Gradle (`:app:assembleDebug`). The JVM smoke test (`:bindings-smoke:run`) checks the generated Kotlin bindings against the host library. Not yet run on a device or emulator. |
| iOS (`mobile/ios`) | Written to build with Xcode 16 (XcodeGen project + Swift package). **Not compiled yet**: there was no Mac. The first CI run of `.github/workflows/mobile.yml` is the first compile, so expect small fixes. |

## Screens

Both apps share one flow, adapted from the desktop screens and `ui/stitch_video` to phone layouts:

| Screen | What it does |
|---|---|
| Ingest | Project library (open, new, rename). Photos and videos come from the system photo picker, music from the document picker. Media bin with thumbnails and add-to-timeline. Brief, aspect ratio, "Create AI Draft". |
| AI Draft | Progress ring and stage fed by `ProgressListener`. Director decisions (Jev / LLM / heuristic) and log. Cancel and retry. |
| Editor | Preview rendered by the Rust compositor, with play and scrub. Smart Timeline strip and music lane. Inspector for the selected clip (duration, transition, motion preset, clear filters, reorder, delete). Music volume. AI prompt bar ("make it black and white", "slower", "add a crossfade", ...) with an activity log. |
| Export | Target format (auto-reframe), resolution (720p / 1080p / 4K), frame rate, progress, cancel, share, save to Photos / gallery. |
| Settings | LLM provider, Anthropic / OpenAI keys and models, image model, creativity, Jev URL, token and switch. |

Projects autosave to app storage (`<id>.premiere`), and the most recent one is reopened on launch.

## FFI surface

| Area | API |
|---|---|
| Project | `ProjectHandle(name)`, `load(path)`, `fromJson`, `save`, `saveWithProgress`, `toJson`. Accessors and edits: name, brief, aspect, assets, clips, music, durations, append / move / remove clip, clip duration, role, transition, `setClipMotionPreset`, motion JSON, `clearClipFilters`, add / remove music, music volume. |
| Import | `importMedia(path, info: FfiMediaInfo?) -> FfiAsset`. Images are probed in Rust (`image` crate). Video and audio duration and size come from the platform (`AVURLAsset`, `MediaMetadataRetriever`). Also `setAssetInfo`, `removeAsset`. |
| Library | `listProjects(dir)` (newest first), `coreVersion()`. |
| AI | `aiDraft(config, targetDurationMs, listener, cancel) -> FfiDraftResult`, `runPrompt(config, selectedClipId, text) -> FfiPromptResult` (applied edits plus pending actions: `Redraft`, `GenerateOverlay`), `generateOverlay(config, clipId, prompt, destDir)`, `motionPresets()`, `CancelHandle`. |
| Preview | `frameSize(shortSide)`, `renderFrame(timeMs, width, height) -> FfiFrame` (RGBA), `imageThumbnail(path, maxSide)`. |
| Video decoding | `setVideoFrameProvider(VideoFrameProvider)`, `clearVideoFrameProvider()`. This is a callback interface the app implements: `frameAt(path, timeMs, width, height) -> FfiFrame?`. `ffmpegAvailable()` is false on mobile. |
| Export | `startExport(FfiExportSettings) -> ExportSession`, which renders from a frozen snapshot. Its methods are `width`, `height`, `fps`, `frameCount`, `durationMs`, `frameTimeUs(i)`, `renderFrame(i)` (RGBA), `renderFrameAs(i, Rgba \| I420 \| Nv12)` (BT.709 limited range) and `musicTracks()`. |
| Settings | `ConfigStore.open(path)` with `get`, `set`, `hasLlmKey` and `path`; `defaultConfig()`. `FfiConfig` holds the provider, keys, models, creativity and Jev settings. |

`ConfigStore` writes the same `AppConfig` JSON as the desktop app, with owner-only permissions (0600),
and keeps the fields mobile does not edit (Google OAuth, render settings). Its `Debug` output redacts
every key and token. The UIs never log the config.

Errors surface as `FfiError` (Swift) / `FfiException` (Kotlin): `Io`, `Serialization`, `Auth`,
`Network`, `NotConfigured`, `Unsupported`, `Cancelled`, `Invalid`, `NotFound`, `Other`.

Naming after generation: Swift uses lowerCamelCase (`handle.importMedia(path:info:)`,
`.portrait9x16`, `.dipToBlack`). Kotlin uses the same camelCase methods with UPPER_SNAKE enum
constants (`FfiAspectRatio.PORTRAIT9X16`), unsigned types (`ULong`, `UInt`) and `ByteArray` for
`Vec<u8>`.

## No FFmpeg on mobile

`premiere-engine` has an `ffmpeg` cargo feature. It is on by default, the workspace dependency turns it
off, and `premiere-app` turns it back on. Without it, `ffmpeg::FfmpegPaths::get()` returns
`Unsupported`, so the mobile library never looks for or spawns FFmpeg. In its place:

* **Images** are decoded by the `image` crate. HEIC / GIF / ... are converted to JPEG by the app on import.
* **Video frames** come from the platform through `VideoFrameProvider`: `AVAssetImageGenerator` on iOS,
  `MediaMetadataRetriever` on Android. `SourceStore` caches them like FFmpeg frames.
* **Encoding** is done by the platform. Rust renders each frame. On iOS, AVAssetWriter (H.264) takes
  NV12 frames. On Android, MediaCodec (H.264) takes I420 frames and MediaMuxer writes the MP4.
* **Audio**: the Rust music mix needs FFmpeg to decode, so it is not available. `ExportSession.musicTracks()`
  hands the original music files and their timing to the platform:
  * iOS mixes them with AVFoundation (`AVMutableComposition` + `AVAudioMix`: volume, fades, looping)
    and encodes AAC.
  * Android copies the first AAC (`.m4a` / `.aac` / `.mp4`) track into the MP4 as it is, cut to the
    video length. Volume, fades and looping are not applied. Other formats (MP3, WAV, ...) are left
    out, and the export log says so.
  * Neither platform includes the original audio of video clips.
* **Beat detection** also needs FFmpeg, so `aiDraft` drafts without beat sync and adds a note to the result.

## Building

### Bindings

```bash
scripts/gen-bindings.sh            # debug host build; add --release for a release build
```

This builds `premiere-ffi` with the `cli` feature (which enables the `uniffi-bindgen` binary) and
runs UniFFI in library mode:

* Swift: `mobile/ios/Kit/Generated/` (`premiere_ffi.swift`, `premiere_ffiFFI.h`, `premiere_ffiFFI.modulemap`)
* Kotlin: `mobile/android/generated/uniffi/premiere_ffi/premiere_ffi.kt`

The generated files are **git-ignored**. They must match the compiled library exactly (UniFFI embeds
API checksums), so regenerate them whenever the Rust API changes.

### Android

Prerequisites: JDK 17, Android SDK (platform 35) and NDK, `cargo install cargo-ndk`, and
`rustup target add aarch64-linux-android x86_64-linux-android`.

```bash
scripts/build-android.sh           # cargo-ndk -> mobile/android/app/src/main/jniLibs (arm64-v8a, x86_64, minSdk 26)
scripts/gen-bindings.sh
cd mobile/android
./gradlew :bindings-smoke:run      # optional: exercises the Kotlin bindings on the JVM against target/debug
./gradlew :app:assembleDebug       # app/build/outputs/apk/debug/app-debug.apk
```

Project layout: Gradle Kotlin DSL, Compose (BOM 2024.12.01), AGP 8.7.3, Kotlin 2.0.21, and the Gradle
8.11.1 wrapper is checked in. The generated Kotlin is a source dir of `:app` and loads
`libpremiere_ffi.so` through JNA (`net.java.dev.jna:jna:5.15.0@aar`). `preBuild` fails with a hint if
the bindings or the `.so` files are missing. Package id: `ai.premiere.app`.

| File | Role |
|---|---|
| `PremiereViewModel.kt` | UI state, all FFI calls off the main thread, autosave, playback |
| `media/MediaImporter.kt` | Copies picker URIs into app storage and probes them |
| `media/AndroidVideoFrames.kt` | `VideoFrameProvider` on `MediaMetadataRetriever` |
| `export/VideoExporter.kt` | MediaCodec + MediaMuxer encoder for `ExportSession` |
| `ui/*Screen.kt`, `ui/Theme.kt`, `ui/Components.kt` | Screens and Obsidian Flow components |

### iOS

Prerequisites: macOS with Xcode 16, `brew install xcodegen`, and
`rustup target add aarch64-apple-ios aarch64-apple-ios-sim`.

```bash
scripts/build-ios.sh               # static libs -> mobile/ios/Kit/PremiereFFI.xcframework, Swift bindings
cd mobile/ios
xcodegen generate                  # PremiereAI.xcodeproj (git-ignored)
open PremiereAI.xcodeproj
```

The XCFramework has a device slice and an Apple-silicon simulator slice. Intel simulators would need an
`x86_64-apple-ios` slice merged with `lipo`; it is not built.

| Path | Role |
|---|---|
| `project.yml` | XcodeGen spec: app target `PremiereAI` (iOS 16, `ai.premiere.app`), generated Info.plist |
| `App/PremiereAIApp.swift` | `@main`; hosts `RootView` |
| `Kit/Package.swift` | `premiere_ffiFFI` (binary XCFramework), `PremiereFFI` (generated Swift), `PremiereAIKit` |
| `Kit/Sources/PremiereAIKit/AppModel.swift` | UI state, all FFI calls off the main actor, autosave, playback |
| `Kit/Sources/PremiereAIKit/Platform/` | `PhotoPicker` (PHPicker), `MediaImporter`, `AppleVideoFrames`, `VideoExporter` |
| `Kit/Sources/PremiereAIKit/Screens/` | Root, Ingest, Processing, Editor, Export, Settings |

### CI

`.github/workflows/mobile.yml` runs on pull requests and on pushes to `main`. It has two jobs:

* **Android** (ubuntu-24.04): builds the Rust libraries with cargo-ndk, generates the bindings, runs
  the JVM smoke test, assembles the debug APK and uploads it as `PremiereAI-android-debug`.
* **iOS** (macos-15): builds the XCFramework and bindings, generates the project, and runs
  `xcodebuild build` for the iOS Simulator with `CODE_SIGNING_ALLOWED=NO`.

## Threading rules

* `ProjectHandle`, `ExportSession` and `ConfigStore` are `Send + Sync`. Calls are serialised by
  internal mutexes and can come from any thread.
* The core is blocking (no async runtime). Cheap accessors and edits (`name`, `clips`, `setClipDuration`,
  ...) take microseconds and run on the main thread.
* **Disk, rendering, AI and export run off the main thread**: `Task.detached` on iOS,
  `Dispatchers.IO` / `Dispatchers.Default` on Android. `aiDraft` and `startExport` work on a snapshot,
  so the UI stays editable while they run (`aiDraft` replaces the timeline when it finishes).
* `ProgressListener.onProgress` and `VideoFrameProvider.frameAt` are called on Rust worker threads.
  Progress handlers hop to the main actor or update a `StateFlow`. Frame providers must be thread-safe:
  both implementations lock around a small cache of open decoders.
* Preview requests collapse: a new scrub position replaces the pending one rather than queueing.
* Cancellation: `CancelHandle.cancel()` for `aiDraft`. Exports are cancelled by the platform encoder
  loop, which stops pulling frames.

## Not done yet

* Google Drive / Photos / phone pairing (`premiere-media-sources`) are desktop only. Mobile uses the
  system pickers.
* No PCM mix from Rust (see audio above). Video clip audio is not exported.
* Beat sync (needs FFmpeg).
* Fonts: Manrope / Inter are not bundled; the apps use the system fonts.
* Exporting video clips is slow on Android: `MediaMetadataRetriever` seeks to the exact frame every time.
