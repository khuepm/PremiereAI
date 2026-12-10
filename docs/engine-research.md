# Video engine research: building effect-rich short videos in Rust

Scope: PremiereAI turns photos and short clips into 10–90 s social videos
(16:9, 9:16, 1:1, 4:5) with Ken Burns style motion, overlays with alpha,
colour filters, transitions and a music bed. The engine must run on macOS
first (Apple Silicon, then Intel), also on Windows/Linux, be shippable in a
commercial MIT-licensed app, and expose a blocking API (`crates/engine`).

This document evaluates the open-source options, then records the chosen
architecture and roadmap. Issues: #10 (research), #11 (effects/composition,
music), #12 (macOS render optimisation).

## Requirements that drive the choice

1. **Licensing.** The app is MIT and will be distributed as a signed binary
   (Mac App Store is a possibility). We must not *link* GPL code, and LGPL
   linking must stay dynamic and replaceable (problematic for static iOS
   builds and some store rules).
2. **Effects are ours.** Motion, transitions and filters come from LLM
   generated JSON (`premiere_core::MotionSpec`, `Filter`, `TransitionKind`).
   We need exact control of the maths and the same output in preview and
   export, so the compositor should be code we own.
3. **Encoding is not ours.** H.264/HEVC/ProRes encoders, MP4/MOV muxing, AAC,
   and decoding arbitrary phone videos (HEVC, HDR, rotation metadata, VFR)
   are huge, patent-laden problems best delegated to FFmpeg or the OS.
4. **macOS performance.** Use the Apple media engine (VideoToolbox) for
   encoding and decoding; later Metal for compositing.
5. **Packaging.** One `.app` with no system dependencies for end users,
   reasonable binary size, simple CI.

## Options evaluated

### FFmpeg

| Aspect | Notes |
|---|---|
| Capability | Decodes everything, encodes everything (x264/x265/ProRes/AAC, hardware: VideoToolbox, NVENC, QSV, VAAPI, AMF, MediaFoundation), muxes every container, rich filter graph (`xfade`, `zoompan`, `overlay`, `amix`, ...). |
| Licence | Core libraries LGPL-2.1+. Builds with `--enable-gpl` (needed for libx264/libx265) are GPL. `--enable-nonfree` (fdk-aac) is not redistributable. |
| Packaging | CLI: ship an `ffmpeg` binary next to the app (or use the user's Homebrew install). Bindings: build/link the libraries. |
| macOS perf | `h264_videotoolbox`, `hevc_videotoolbox`, `prores_videotoolbox` encoders and `-hwaccel videotoolbox` decoding use the Apple media engine. |

**CLI subprocess vs libav bindings.**

* *Subprocess* (`std::process::Command`, raw frames over a pipe): process
  boundary means **no linking at all**, so even a GPL build with libx264 can
  be used or bundled as a separate program ("mere aggregation"; we still ship
  its source/offer and licence text if we bundle a GPL build). Crash
  isolation for free, trivial to swap the binary, works with Homebrew
  installs during development. Costs: one memory copy through the pipe
  (≈ 3 MB/frame for 1080p NV12 → ~180 MB/s at 60 fps, well within pipe
  bandwidth), no zero-copy GPU surfaces, error reporting via stderr text.
* *`ffmpeg-next`* (safe-ish wrapper over `ffmpeg-sys-next`): full control,
  frame-accurate seeking, no pipe copy. But it binds to a specific FFmpeg
  major version, requires the libraries (and pkg-config / build scripts) in
  CI on every platform, and linking makes the licence of the FFmpeg build
  ours to manage (must be LGPL-only, dynamic, user replaceable → no x264).
  Maintenance mode; API churn between FFmpeg 4/5/6/7.
* *`rsmpeg`*: thinner, more modern bindings, same linking/licence/build
  burden, tracks recent FFmpeg majors only.

Conclusion: use the **CLI** for encode/mux, probing (`ffprobe` JSON) and
source decoding (`-f rawvideo` pipes). Revisit bindings only for zero-copy
GPU paths, where VideoToolbox bindings are the better tool anyway.

### GStreamer (+ gst-plugins-rs, GES)

| Aspect | Notes |
|---|---|
| Capability | Pipeline framework; GES (GStreamer Editing Services) offers timelines, transitions, effects; `gst-plugins-rs` adds Rust elements; `vtenc_h264` for VideoToolbox; GL compositor. |
| Licence | LGPL core; plugin sets vary (ugly/bad contain GPL and patent-encumbered elements). |
| Packaging | Heavy: the macOS framework is ~100+ MB, plugin registry/scanner, env vars; notarisation of many dylibs. |
| macOS perf | Good (vtenc, glimagesink, applemedia). |

Powerful but the timeline/effect model (GES) is not ours, debugging
pipeline negotiation is costly, and the packaging burden is the largest of
all options. Rejected for the core; could be reconsidered for live capture.

### MLT (Shotcut/Kdenlive engine)

Mature NLE engine with transitions, filters (frei0r, movit GPU), XML project
format. LGPL (some modules GPL). C library with no maintained Rust bindings,
itself built on FFmpeg; we would map our JSON model to MLT XML and lose
control of exact effect maths. Packaging similar to GStreamer. Rejected.

### wgpu (own GPU compositor)

| Aspect | Notes |
|---|---|
| Capability | Portable GPU API (Metal on macOS, Vulkan/DX12 elsewhere); compositing, transforms, blurs, LUTs in WGSL; ideal for preview and export at 4K. |
| Licence | MIT/Apache-2.0. |
| Packaging | Pure Rust, no system libs (uses the OS graphics driver). |
| macOS perf | Excellent via Metal; IOSurface interop possible through `wgpu-hal` / raw Metal for zero-copy hand-off to VideoToolbox. |

The right long-term compositor. Costs: GPU readback for the FFmpeg pipe path
(fine; ~1 ms per 1080p frame), headless CI without GPUs needs a software
adapter (lavapipe/WARP) or the CPU backend. We therefore design the
compositor behind a trait and ship the CPU backend first.

### tiny-skia / `image` + `fast_image_resize` (own CPU compositor)

* `image` (MIT/Apache): decoding JPEG/PNG/WebP, EXIF orientation
  (`ImageDecoder::orientation`, 0.25+). No HEIC (we fall back to FFmpeg).
* `fast_image_resize` (MIT/Apache): SIMD (AVX2/SSE4.1/NEON) Lanczos /
  Catmull-Rom resampling, rayon support. ~10× faster than `image::imageops`.
* `tiny-skia` (BSD-3): 2D vector rasteriser (paths, gradients, text via
  external shaping). Useful later for titles/shapes; for our affine image
  layers a hand-written fixed-point bilinear sampler is simpler and faster.
* `rayon`: data parallelism over rows and over frames.

Pure Rust, no packaging cost, deterministic, testable in CI. Throughput at
1080p is sufficient (see `render-performance.md`). Chosen for v1.

### Audio: Symphonia / rodio

`symphonia` (MPL-2.0) decodes MP3/AAC/FLAC/WAV/Vorbis in pure Rust; `rodio`
(MIT/Apache) plays audio via `cpal`. Good candidates for **live preview
playback** in the app (no FFmpeg process per scrub). For export, FFmpeg
already has the decoders, resampler and AAC encoder, so the music mix is
expressed as an FFmpeg filter graph (`atrim`, `aloop`, `afade`, `volume`,
`adelay`, `amix`, `apad`) in the same encode process. Waveforms and beat
detection decode via FFmpeg to f32 PCM today; switching them to Symphonia
is a drop-in later step that removes a process spawn.

### Remotion / Motion Canvas style (React/TS → headless browser)

Excellent authoring model, but rendering requires a Chromium instance and
Node; Remotion's licence requires a paid company licence above a team size.
Conflicts with "no WebView anywhere" and the packaging goals. Rejected; we
keep the *idea* (declarative, data-driven scenes generated by an LLM).

### VideoToolbox / AVFoundation bindings (`objc2-video-toolbox`, `objc2-av-foundation`)

Direct access to `VTCompressionSession` (H.264/HEVC/ProRes, hardware),
`AVAssetWriter` muxing, `AVAssetReader` decoding, `CVPixelBuffer` backed by
`IOSurface` shared with Metal → true zero-copy GPU compositing → encode.
Licence: OS frameworks, bindings MIT/Apache. macOS/iOS only, so a second
path is needed elsewhere anyway. This is the endgame for the Mac (and iOS)
export path; FFmpeg's `*_videotoolbox` encoders give us the same hardware
today with a fraction of the code, minus zero-copy.

## Chosen architecture

```
Project (JSON, premiere-core)
   │
   ├─ plan::plan_frame(t)        pure: active clip(s) + transition, sampled MotionSpec
   ├─ cache::SourceStore         decode once (image crate / ffmpeg rawvideo pipe),
   │                             pre-scale with Lanczos to cover-size × max motion scale,
   │                             LRU (byte budget), video readers stream forward
   ├─ FrameCompositor (trait)    CpuCompositor now (rayon, fixed-point bilinear SWAR),
   │                             wgpu/Metal backend next
   ├─ color::convert             RGBA → NV12 / YUV420p / UYVY422 (BT.709) in parallel
   └─ ffmpeg subprocess          rawvideo stdin → encoder (VideoToolbox / NVENC / QSV /
                                 VAAPI after self-test / libx264 / libx265 / prores_ks)
                                 + music filter graph → AAC → MP4/MOV (+faststart)
```

Key decisions and why:

* **Own compositor, FFmpeg as a subprocess.** We own the visual maths (one
  implementation for preview and export, unit-testable), FFmpeg owns codecs.
  No GPL/LGPL linking; the binary can be bundled (LGPL build + VideoToolbox
  on macOS is enough for H.264/HEVC/ProRes) or discovered
  (`PREMIEREAI_FFMPEG`, bundle dir, `PATH`, Homebrew paths).
* **Pre-scale once, sample cheaply per frame.** A 12 MP photo is reduced
  once with a Lanczos filter to the size it is actually shown at (aspect
  fill × largest motion scale), so per-frame bilinear sampling is close to
  1:1: high quality without per-frame mipmaps, and fast.
* **Parallel frames, ordered encode.** Frames are planned and their sources
  resolved serially (video readers must stream in order), then rendered and
  converted in parallel batches; a bounded channel feeds a writer thread so
  rendering overlaps encoding and stalls when the encoder is behind.
* **Convert to YUV in Rust.** Feeding the encoder its native layout (NV12
  for H.264/HEVC VideoToolbox, QSV and VAAPI, UYVY 4:2:2 for ProRes
  VideoToolbox, I420 for x264/NVENC) avoids FFmpeg's single-threaded
  swscale pass and cuts pipe traffic by 62% (50% for UYVY).
* **Hardware encoders only when proven.** `ffmpeg -encoders` lists NVENC
  even without an NVIDIA GPU, so every hardware encoder, VideoToolbox
  included, must pass a short self-test encode first (VideoToolbox also
  runs with `-allow_sw 1`). Each skipped candidate leaves a reason in the
  export report. Any hardware failure during export retries once in
  software.
* **Audio in the same FFmpeg process.** The mix is a filter graph built from
  `Timeline.music` (and the original sound of video clips), trimmed/padded to
  exactly the video length. `aloop` loops from the clip's in-point; files
  of unknown duration fall back to `-stream_loop -1`.

## Roadmap

1. **v1 (this crate)**: CPU compositor, all filters/transitions, presets,
   music mix, FFmpeg encode with VideoToolbox, preview renderer, benchmark.
2. **Preview audio**: Symphonia + rodio playback synced to the preview
   clock; waveform/beat analysis via Symphonia (no process spawn).
3. **wgpu compositor** implementing `FrameCompositor`: sources as textures
   (keyed by the cached `Arc<SourceImage>`), one render pass per layer,
   WGSL filters (separable blur, LUT grade), GPU NV12 conversion and
   readback. CPU backend stays as reference and CI fallback.
4. **macOS zero-copy export**: render into `IOSurface`-backed
   `CVPixelBuffer`s via Metal, encode with `VTCompressionSession` and mux
   with `AVAssetWriter` (`objc2-*` crates); FFmpeg remains for decoding
   exotic sources and for non-Apple platforms. Same path for iOS.
5. **Beat-aware editing**: onset detection with spectral flux and tempo
   estimation, auto-cut to the beat (the energy detector is the stub).
6. **Text/titles** with `cosmic-text` + `tiny-skia`, HDR/10-bit pipeline
   (P010, PQ/HLG tags), LUT (`.cube`) filters.
