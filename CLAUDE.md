# PremiereAI

Native AI video editor. **Rust is the product; UI frameworks are presentation layers.** No WebView anywhere.

| Layer | Tech |
|---|---|
| Desktop (macOS, Windows, Linux) | GPUI (`crates/app`) |
| iOS / Android | SwiftUI / Kotlin Compose over UniFFI (`crates/ffi`) |
| Video engine, AI, project format | Rust |

## Workspace

| Crate | Role |
|---|---|
| `crates/core` (`premiere-core`) | Project format, timeline, `MotionSpec`/`Filter`/`Transition`, contracts (`MediaSource`, `DecisionProvider`), `AppConfig`. No UI/network/codec deps. |
| `crates/media-sources` | Google Drive, Google Photos, phone (LAN pairing + USB), local folders |
| `crates/engine` | Compositor, effects, transitions, audio mix, encoding (FFmpeg, VideoToolbox on macOS) |
| `crates/ai` | Claude / ChatGPT clients, motion generation, transparent images, Jev decision connector, AI director |
| `crates/app` | GPUI desktop app |
| `crates/ffi` | UniFFI bindings for mobile |

## Conventions

- Backend APIs are **blocking** and `Send`; no async runtime. UIs call them from a background executor (`cx.background_spawn`). HTTP uses `ureq`.
- Time is integer milliseconds (`u64`).
- Long operations take `premiere_core::Progress` and `CancelToken`.
- Errors: `premiere_core::Error` / `Result` at crate boundaries.
- Every network client takes an overridable base URL so tests run against a local mock server. Tests must never hit the real network or need API keys.
- Never log secrets (API keys, OAuth tokens).
- Add shared dependencies to `[workspace.dependencies]` in the root `Cargo.toml`.

## UI (crates/app)

- Design source of truth: `ui/stitch_video/*/screen.png` + `code.html`, tokens in `ui/stitch_video/obsidian_flow/DESIGN.md`.
- Use tokens from `theme.rs` and builders from `components/`; do not hard-code colours.
- **No-Line rule**: no 1px solid borders for sectioning; use tonal surface shifts. `theme::ghost_border()` if unavoidable.
- Fonts: Manrope (headlines), Inter (body). Icons: Material Symbols SVGs in `assets/icons/` via `components::icon("name")`.
- State lives in `Entity<AppState>` (`state.rs`); screens observe it and render the main content area only (`shell.rs` owns the chrome).
- GPUI version is pinned to crates.io `gpui 0.2.2`. Its API reference is the crate source and `examples/` under `~/.cargo/registry/src/*/gpui-0.2.2/`.

## Commands

```bash
scripts/setup-linux.sh                 # system packages (Debian/Ubuntu)
cargo test --workspace --exclude premiere-app
cargo fmt -p <crate>                   # never `cargo fmt --all`: it would reformat vendor/
cargo build -p premiere-app
scripts/screenshot.sh editor out/editor.png   # headless render of one screen (1280x1024, like the mockups at 1.25x)
```

The first build of `premiere-app` compiles GPUI and takes several minutes.
