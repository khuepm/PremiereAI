# Architecture

PremiereAI is a native application. Rust owns everything that makes the
product valuable; each platform's UI toolkit is a thin presentation layer.
No WebView is used on any platform.

```
┌──────────────────────── presentation ────────────────────────┐
│  GPUI (macOS / Windows / Linux)   SwiftUI (iOS)   Compose (Android) │
│         crates/app                      mobile/ios   mobile/android │
└───────────────┬───────────────────────────┬──────────────────┘
                │ direct Rust calls         │ UniFFI (crates/ffi)
┌───────────────▼───────────────────────────▼──────────────────┐
│ premiere-ai            AI director, Claude / ChatGPT, Jev     │
│ premiere-engine        compositor, effects, audio, encoding   │
│ premiere-media-sources Drive, Photos, phone, local            │
│ premiere-core          project format, timeline, contracts    │
└───────────────────────────────────────────────────────────────┘
```

## Why this split

Video editing on a phone needs a different interface from the desktop, so
sharing UI code would save little. Sharing the engine, the project format
and the AI pipeline saves almost everything else, and lets a UI framework
be replaced without touching the core.

## Data flow of an AI draft

1. **Ingest** — media arrives from a `MediaSource` (local files, Google
   Drive, Google Photos, a paired phone) and becomes `MediaAsset`s in the
   project's media bin. Music is an audio asset.
2. **Direct** — the AI director summarises the assets and the user's brief.
   At each fork (pacing, opening shot, transition style, music sync,
   generated overlays) it asks a `DecisionProvider`: Jev first, then the
   configured LLM, then a local heuristic. It then asks the LLM for an edit
   plan and assembles a `Timeline` of clips with `MotionSpec`s, filters and
   transitions.
3. **Edit** — the user refines the timeline directly or through the prompt
   bar, whose text is interpreted into `EditOp`s.
4. **Render** — the engine composites frames in Rust and pipes them to
   FFmpeg, using VideoToolbox hardware encoders on macOS.

## Rules that keep the layers honest

- `premiere-core` has no UI, network or codec dependencies.
- Backend crates expose blocking, `Send` APIs with `Progress` and
  `CancelToken`; no async runtime leaks into the UI.
- Effects are plain data (`MotionSpec`, `Filter`, `Transition`), so an LLM
  can author them as JSON and any renderer can interpret them.
- Network clients take an overridable base URL; tests never reach the
  internet.
