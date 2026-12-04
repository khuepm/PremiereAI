# PremiereAI

PremiereAI is a minimalist AI video editor: describe what you want, and the AI stitches your best moments, adds motion and music, and delivers a ready-to-share video.

The app is fully native — **no WebView**. Rust carries the product (project format, video engine, AI); UI frameworks are thin presentation layers that can be replaced without rewriting the core.

| Layer | Technology |
|---|---|
| macOS, Windows, Linux | [GPUI](https://www.gpui.rs) |
| iPhone, iPad | SwiftUI over UniFFI |
| Android | Kotlin Compose over UniFFI |
| Video engine, AI, project format | Rust |
| Encoding | FFmpeg (VideoToolbox on macOS) |

## Workspace

```
crates/core            project format, timeline model, shared contracts
crates/media-sources   Google Drive, Google Photos, phone (LAN / USB), local folders
crates/engine          compositor, effects, transitions, music mix, encoding
crates/ai              Claude / ChatGPT, motion generation, transparent images, Jev decisions, AI director
crates/app             GPUI desktop app
crates/ffi             UniFFI bindings for the mobile apps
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

## Design

The UI follows the mockups in `ui/stitch_video/` and the *Obsidian Flow* design system (`ui/stitch_video/obsidian_flow/DESIGN.md`): deep charcoal surfaces, tonal layering instead of borders, Manrope + Inter typography, and the AI Prompt Bar as the signature component.
