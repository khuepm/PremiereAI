# PremiereAI

PremiereAI is a minimalist AI video editor: describe what you want, and the AI stitches your best moments, adds motion and music, and delivers a ready-to-share video.

The app is fully native — **no WebView**. Rust carries the product (project format, video engine, AI); UI frameworks are thin presentation layers that can be replaced without rewriting the core.

| Layer | Technology |
|---|---|
| macOS, Windows, Linux | [GPUI](https://www.gpui.rs) |
| iPhone, iPad | SwiftUI over UniFFI |
| Android | Kotlin Compose over UniFFI |
| Video engine, AI, project format | Rust |
| Encoding | FFmpeg on desktop (VideoToolbox on macOS); AVFoundation / MediaCodec on mobile |

## Workspace

```
crates/core            project format, timeline model, shared contracts
crates/media-sources   Google Drive, Google Photos, phone (LAN / USB), local folders
crates/engine          compositor, effects, transitions, music mix, encoding
crates/ai              Claude / ChatGPT, motion generation, transparent images, Jev decisions, AI director
crates/app             GPUI desktop app and the headless premiere-cli
crates/ffi             UniFFI bindings for the mobile apps
mobile/                iOS (SwiftUI) and Android (Compose) apps
ui/stitch_video        design mockups (Obsidian Flow design system)
docs/                  architecture notes and research
```

## Build and run

Requirements: a recent stable Rust toolchain and FFmpeg on `PATH`.

```bash
# Linux (Debian/Ubuntu) system packages
scripts/setup-linux.sh
```

```bash
cargo run -p premiere-app --release
```

On macOS install the Xcode command line tools and `brew install ffmpeg`.

```bash
cargo test --workspace
```

Open an existing project with `cargo run -p premiere-app --release -- path/to/project.premiere`.

## Using it

1. **Media** — drop files, browse, add music, or link a source: Google Drive, Google Photos, a phone on the same Wi-Fi (scan the pairing link, no app needed) or a device plugged in over USB.
2. Describe the video in the prompt bar. The AI director analyses the media, consults Jev (or the LLM, or built-in heuristics) at each creative fork, and drafts a timeline with motion, transitions and music.
3. **Timeline** — refine by hand or by prompt ("make it black and white", "slower", "add a crossfade").
4. **Exports** — pick the platform shape (16:9, 9:16, 1:1, 4:5), resolution and codec, then export.

Everything works without API keys using the built-in planner. Keys and connections live in **Settings** (stored in the user config directory with owner-only permissions):

| Setting | Used for |
|---|---|
| Anthropic / OpenAI API key | Edit plans, motion for still images, prompt-bar commands |
| OpenAI API key | Transparent-background image overlays |
| Jev endpoint + token | Delegating creative decisions — see `docs/jev-protocol.md` |
| Google OAuth client | Drive and Photos — see `docs/media-sources.md` |

### Mobile

The iOS and Android apps follow the same flow (Ingest, AI Draft, Editor, Export, Settings) over the
Rust core through UniFFI. They use the system photo / file pickers and the platform video decoders and
encoders, with no FFmpeg on the device.

```bash
# Android: needs the Android SDK + NDK and cargo-ndk
scripts/build-android.sh && scripts/gen-bindings.sh
(cd mobile/android && ./gradlew :app:assembleDebug)

# iOS: needs macOS, Xcode 16 and XcodeGen
scripts/build-ios.sh
(cd mobile/ios && xcodegen generate && open PremiereAI.xcodeproj)
```

The Android app builds. The iOS app has not been compiled yet: its first build is the `Mobile` CI
workflow. See `docs/mobile.md` for details and current limits (music export, beat sync, cloud sources).

### Headless

```bash
cargo run -p premiere-app --release --bin premiere-cli -- --out video.mp4 --brief "calm travel recap" --aspect 9:16 --duration 20 photos/*.jpg music.mp3
```

## Documentation

- `docs/architecture.md` — layers and data flow
- `docs/engine-research.md`, `docs/render-performance.md` — video engine choices and benchmarks
- `docs/ai.md`, `docs/jev-protocol.md` — AI features and the Jev decision protocol
- `docs/media-sources.md` — Google, phone and device sources
- `docs/mobile.md` — iOS and Android apps: FFI surface, build steps, limitations

## Design

The UI follows the mockups in `ui/stitch_video/` and the *Obsidian Flow* design system (`ui/stitch_video/obsidian_flow/DESIGN.md`): deep charcoal surfaces, tonal layering instead of borders, Manrope + Inter typography, and the AI Prompt Bar as the signature component.
