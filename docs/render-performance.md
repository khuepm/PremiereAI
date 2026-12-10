# Render performance

How fast `premiere-engine` renders and exports, how to measure it, and the
macOS optimisation strategy (issue #12).

## Issue #12 status

| Item | Status | Where |
|---|---|---|
| Hardware encode through VideoToolbox (`h264_videotoolbox`, `hevc_videotoolbox`, `prores_videotoolbox`), auto-detected, falling back to libx264/libx265/prores_ks | Done. Every hardware encoder, VideoToolbox included, must pass a 5-frame self-test in the pixel format the export sends. Each skipped candidate leaves a reason (`EncoderChoice::notes`, `ExportReport::encoder_notes`); a hardware failure during export retries once in software and records why. | `encode.rs` (`select_encoder`, pure, unit-tested with injected encoder lists and self-test results on every OS) |
| Hardware decode (`-hwaccel videotoolbox`) | Done for video-clip sources on macOS, only when `ffmpeg -hwaccels` lists `videotoolbox`. A hardware stream that ends before its first frame is restarted in software (logged). FFmpeg itself falls back to software for codecs the media engine cannot decode. | `decode.rs` (`decode_hwaccel`, `reader_args`, `VideoReader`) |
| Parallel multi-threaded frame rendering | Done: rayon, batches of `2 × threads` frames, rows in parallel. | `export.rs`, `compositor/` |
| Buffer reuse | Done: export output buffers cycle between render and writer threads; thread-local RGBA scratch; video readers alternate two frame buffers instead of allocating one per frame. | `export.rs`, `decode.rs` |
| Cache of decoded/scaled images | Done: stills decoded once and Lanczos pre-scaled per canvas into a byte-budget LRU; video readers stay open and stream forward. | `cache.rs` |
| Pixel formats that avoid conversion | Done: the encoder's native layout is produced in Rust in parallel: NV12 (VideoToolbox H.264/HEVC, QSV, VAAPI), UYVY 4:2:2 (ProRes VideoToolbox), I420 (x264, x265, NVENC). Only prores_ks still gets RGBA (it needs 10-bit 4:2:2; measured below, converting in Rust would gain about 5%). BGRA is not used: the compositor works in RGBA and VideoToolbox H.264 does not accept BGRA in FFmpeg 6.0. | `color.rs`, `encode.rs` |
| wgpu/Metal compositor, zero-copy through IOSurface/CVPixelBuffer | Roadmap: design below. | this file |
| Benchmark measuring render fps | Done: `examples/bench_render.rs`, Linux numbers below, macOS through `.github/workflows/bench-macos.yml`. | |
| Builds and runs on macOS (Apple Silicon) | `ci.yml` builds and tests on `macos-15`. Benchmark numbers on Apple Silicon: **pending CI run** of `bench-macos.yml`. | |

## Measuring

```bash
cargo run -p premiere-engine --release --example bench_render                  # full run
cargo run -p premiere-engine --release --example bench_render -- --quick       # shorter
cargo run -p premiere-engine --release --example bench_render -- --no-export   # compositor only
cargo run -p premiere-engine --release --example bench_render -- --seconds 20 --json out.json --check-hw
```

Everything is generated: four 12 MP JPEGs (4000×3000 and 3000×4000) and a
1080p30 H.264 clip made with FFmpeg's `testsrc2`. No network, no assets. It
reports:

* **Compositor**: wall fps of `Engine::render_frames` (planning, source
  resolution, parallel compositing; no encoding), CPU ms per frame (Linux
  only, from `/proc/self/stat`) and `threads × 1000 / CPU ms`, an upper
  bound that assumes perfect scaling.
* **Conversion**: RGBA → yuv420p / nv12 / uyvy422 alone.
* **Video decode**: a 1080p clip decoded, scaled and composited, with
  hardware decode and (on macOS) without.
* **Selection**: the encoder `choose_encoder` picks with hardware
  preferred, and the reasons for every skipped candidate.
* **Export**: the same N-second slideshow (4 photos, 3 transitions,
  1080p30) with every encoder this machine can run, plus the public
  `Engine::export` path, with the `ExportStats` stage breakdown:
  * *Prepare*: planning + source resolution (serial).
  * *Render+convert*: compositing and pixel conversion (parallel).
  * *Wait for encoder*: the render thread blocked on the bounded channel
    because the encoder was behind.
  * *Pipe write*: the writer thread inside `write_all` to FFmpeg (blocks
    while FFmpeg is busy).
  * *Finalize*: last frame handed over → FFmpeg exited (encoder flush and
    mux).

  The render thread and the encoder run concurrently, so the stages
  overlap. If *Wait for encoder* is large, the encoder is the bottleneck;
  if it is near zero, the compositor is.

`--check-hw` exits with status 1 when the platform is macOS, the FFmpeg
build lists a VideoToolbox encoder for a codec, and the selection still
returned a software encoder without a reason.

## Results: Linux (4 vCPU Intel Xeon @ 2.30 GHz, x86_64, FFmpeg 6.1.1, no GPU)

Measured 2026-12-10, release build, 4 rayon threads. The old benchmark
(commit 206d8d5, "before") and the new one ("after", this change) ran
alternately, twice each, starting from an idle box (1-min load 0.51). The
load average during the runs (3.5–5.9) is mostly the benchmark itself on
4 cores, but other jobs shared the machine at times, so differences of a
few percent are noise. Commands:

```bash
git checkout 206d8d5 && cargo build -p premiere-engine --release --example bench_render   # before
cargo build -p premiere-engine --release --example bench_render                           # after
./target/release/examples/bench_render [--json after.json]
```

Compositor (wall fps / CPU ms per frame):

| Scenario | Resolution | Before run 1 | Before run 2 | After run 1 | After run 2 |
|---|---|---|---|---|---|
| Single Ken Burns layer | 1920x1080 | 281.1 / 13.9 | 278.4 / 14.0 | 287.8 / 13.5 | 294.0 / 13.3 |
| Single Ken Burns layer | 1280x720 | 672.3 / 5.6 | 658.5 / 5.8 | 702.9 / 5.4 | 683.9 / 5.7 |
| Single Ken Burns layer (9:16) | 1080x1920 | 279.1 / 14.0 | 284.0 / 13.8 | 307.5 / 12.7 | 294.9 / 13.1 |
| Single Ken Burns layer | 3840x2160 | 52.7 / 67.0 | 59.8 / 65.3 | 60.4 / 64.7 | 63.7 / 61.3 |
| Slideshow: motions + transitions | 1920x1080 | 161.6 / 20.6 | 173.7 / 19.7 | 181.2 / 18.7 | 182.6 / 18.4 |
| Slideshow + grade/vignette/grain | 1920x1080 | 101.6 / 38.6 | 101.4 / 38.8 | 106.6 / 37.1 | 100.0 / 39.5 |
| Ken Burns + Blur(0.01) | 1920x1080 | 46.7 / 84.4 | 46.4 / 84.9 | 48.6 / 81.5 | 44.7 / 87.8 |
| RGBA->yuv420p conversion only | 1920x1080 | 1342 | 1343 | 1304 | 1316 |
| RGBA->nv12 conversion only | 1920x1080 | 1383 | 1400 | 1406 | 1378 |
| RGBA->uyvy422 conversion only (new) | 1920x1080 | | | 1080 | 1048 |

The compositor code did not change, and the compositor numbers did not
either (within noise).

* Cold first frame (decode a 12 MP JPEG and Lanczos pre-scale it):
  125–151 ms. Warm preview frame: 4.7–5.7 ms.
* Target "≥ 60 fps composited at 1080p for one Ken Burns layer": met
  (about 280–294 fps wall on 4 vCPU).
* Video clip source (1080p30 H.264 clip → decode, scale, composite at
  1080p, software decode, new benchmark only): 104.4 and 97.0 fps.

Export, wall fps (before: 297 frames, 4 × 3 s clips; after: 300 frames,
10 s, same photos and transitions; quality 0.75, 1080p30):

| Encoder | Before run 1 | Before run 2 | After run 1 | After run 2 |
|---|---|---|---|---|
| libx264 (fixed encoder) | 39.4 | 41.1 | 41.7 | 40.3 |
| libx264 (`Engine::export`, hardware preferred, falls back) | 36.5 | 38.2 | 39.1 | 39.4 |
| libx265 | 35.0 | 29.6 | 36.0 | 35.6 |
| prores_ks | 20.9 | 20.8 | 21.5 | 21.3 |

No measurable change on Linux. On this machine the optimisations of this
change have nothing to act on: no hardware encoder or decoder exists, and
the only new pixel path (UYVY) serves `prores_videotoolbox`.

Stage breakdown of the "after run 1" exports (wall ms; the compositor
alone renders this project at 242.6 fps, i.e. about 1240 ms for 300 frames):

| Encoder | Input | fps | Total | Prepare | Render+convert | Wait for encoder | Pipe write | Finalize | Convert (sum over frames) | Piped |
|---|---|---|---|---|---|---|---|---|---|---|
| libx264 | yuv420p | 41.7 | 7196 | 0 | 4168 | 2299 | 6386 | 727 | 2400 | 933 MB |
| libx265 | yuv420p | 36.0 | 8326 | 0 | 2866 | 4847 | 7750 | 612 | 1588 | 933 MB |
| prores_ks | rgba | 21.5 | 13956 | 0 | 3794 | 9418 | 13537 | 743 | 0 | 2488 MB |

Reading: every export here is encoder-bound. The writer thread spends 89–97%
of the export inside pipe writes (FFmpeg not reading because it is
encoding), and render+convert takes 3–4× longer than when the compositor
runs alone because the software encoder occupies the same 4 cores. Faster
compositing or conversion on this box would not move export fps; taking the
encoder off the CPU (VideoToolbox on a Mac) is what does.

prores_ks: does converting to `yuv422p10le` in Rust pay off? Measured with
FFmpeg alone (300 frames of `testsrc2` 1080p, same flags): RGBA input
12.07 s, `yuv422p10le` input 11.47 s, so at most about 5%. Not done.

Hardware selection on this box (all listed by `ffmpeg -encoders`, none
usable), as recorded in `encoder_notes`:

```
h264_nvenc: self-test failed: ffmpeg exited with exit status: 255: [h264_nvenc] Cannot load libcuda.so.1; ...
h264_qsv: self-test failed: ffmpeg exited with exit status: 171: [h264_qsv] Error creating a MFX session: -9.; ...
h264_vaapi: self-test failed: ffmpeg exited with exit status: 234: [AVHWDeviceContext] No VA display found for device /dev/dri/renderD128.; ...
```

## Results: macOS (Apple Silicon, `macos-15` GitHub runner)

Measured by `.github/workflows/bench-macos.yml`
(`bench_render --seconds 10 --json bench.json --check-hw`), run 48496085259 on
commit e47b74d. Machine: Apple M1 (Virtual), 3 logical cores, 7 GiB, macOS
15.8.2, Homebrew FFmpeg 9.1. GitHub's macOS runners are virtual machines, so
treat these as a lower bound for a real Mac; nothing here was measured on
physical hardware.

All three VideoToolbox encoders passed their self-test and were selected with
no fallback (`hardware check: ok`).

Export of the 10 s slideshow (4 photos, 3 transitions), 1080p30, quality 0.75,
300 frames; the compositor alone renders this project at 130.6 fps:

| Codec | Encoder | Input | fps | Total ms |
|---|---|---|---|---|
| H.264 | h264_videotoolbox | nv12 | 105.1 | 2855 |
| H.264 | libx264 | yuv420p | 27.9 | 10734 |
| HEVC | hevc_videotoolbox | nv12 | 81.2 | 3694 |
| HEVC | libx265 | yuv420p | 14.9 | 20068 |
| ProRes | prores_videotoolbox | uyvy422 | 59.4 | 5047 |
| ProRes | prores_ks | rgba | 15.0 | 20008 |
| H.264 via `Engine::export` (auto) | h264_videotoolbox | nv12 | 94.9 | 3163 |

Hardware encoding is 3.8x (H.264), 5.4x (HEVC) and 4.0x (ProRes) faster than
the software encoder on the same runner. With VideoToolbox the export is
limited by the compositor (render+convert 2581 of 2855 ms for H.264), not by
the encoder.

Compositor only: Ken Burns 1080p 203.6 fps, 4K 60.9 fps, slideshow with
motions and transitions 144.1 fps; RGBA to nv12 535 fps, to uyvy422 1347 fps.

Hardware decode did **not** help on this runner: a 1080p30 clip decoded and
composited at 59.2 fps with `-hwaccel videotoolbox` against 83.0 fps in
software. The cause was not investigated (frame download from the hardware
surface, or the VM); it needs a measurement on a physical Mac before hardware
decode is kept as the macOS default.

## Where the time goes (CPU path)

1. **Source preparation (once per clip).** The image crate decodes the JPEG
   (zune-jpeg). `fast_image_resize` then does a Lanczos3 reduction (AVX2/NEON,
   rayon) to *aspect-fill size × the clip's largest motion scale*, rounded up
   to quarter steps so similar motions share the cached result. The result
   is stored premultiplied in an LRU with a byte budget (768 MiB default).
2. **Per frame.** For each row: one affine setup, then a 16.16 fixed-point
   walk. Per pixel: two 8-byte loads, three SWAR lerps (two channels per
   32-bit op), and an "over" blend that is skipped for opaque pixels. Rows
   run on rayon, and frames run in batches of `2 × threads` so tiny layers
   and filters also saturate the cores. The background fill is skipped when
   the first layer is opaque and covers the frame.
3. **Pixel conversion** happens in Rust (BT.709 limited range), in parallel,
   straight into the encoder's native layout. That frees FFmpeg from a
   single-threaded swscale pass and cuts pipe traffic from 8.3 MB to 3.1 MB
   (4:2:0) or 4.1 MB (4:2:2) per 1080p frame.
4. **Encoding.** A writer thread pipes frames to FFmpeg through a bounded
   channel. Rendering stalls when the encoder falls behind, and frames always
   arrive in order. Buffers go back to the render thread for reuse.

### Tuning notes

* `RAYON_NUM_THREADS` caps compositor threads, for example to leave cores
  for x264 on a laptop. Software encoders scale with free cores, and so does
  the compositor, so on CPU-only machines they compete.
* Blur is the slowest filter: three box passes on each axis plus two
  transposes. Planned: blur at half resolution and upsample (looks the same
  for radius ≥ 0.005), or run it on the GPU.
* Grain and vignette cost several ms of CPU per 1080p frame. Planned:
  precompute the vignette gain map per canvas.
* 4K is memory-bandwidth bound (a 1.5× pre-scaled 4K source is about 75 MB).
  Wide-gamut and 10-bit output will need the GPU path.
* The preview should render at the size of the view (for example 960×540),
  not the export size. The source cache keys on canvas size, so scrubbing
  stays warm.
* `quality` maps to x264 CRF 28→17 and `-preset fast` (`medium` at ≥ 0.9),
  and to x265 CRF 32→20. VideoToolbox gets a bitrate of 0.05–0.20 bits per
  pixel per frame (×0.6 for HEVC).
* FFmpeg arguments are kept to options that FFmpeg 6–9 all accept for a
  rawvideo pipe (no `-thread_queue_size` before `pipe:0`: FFmpeg 9 on the
  macOS runner rejects it).

## macOS strategy

**Now (v1): VideoToolbox through FFmpeg.**

* With `hardware_acceleration: true`, exports use `h264_videotoolbox`,
  `hevc_videotoolbox` or `prores_videotoolbox` once its self-test (5 frames
  of 320×240, once per process; its duration is logged and included in
  `ExportStats::select_ms`) passes. H.264 and HEVC get
  NV12 and ProRes gets UYVY 4:2:2 (`2vuy`), both native VideoToolbox
  layouts, so FFmpeg does not convert pixels. Flags: `-allow_sw 1` (still
  works in VMs or on machines without a media engine), `-realtime 0`
  (offline quality), `-profile:v high|main`, `-b:v`/`-maxrate`/`-bufsize`
  from the quality setting, `-tag:v hvc1` so QuickTime and Photos play
  HEVC, ProRes `-profile:v 2` (422) or `3` (422 HQ at quality ≥ 0.9).
  `-movflags +faststart` applies to every MP4/MOV.
* Video sources are decoded with `-hwaccel videotoolbox` when the FFmpeg
  build supports it (see the table at the top for the fallbacks).
* Expected effect: the media engine takes encoding off the CPU, so export
  throughput approaches compositor throughput (the "compositor alone"
  number of the export table). Unverified until the CI run above.
* Bundling: ship an LGPL FFmpeg build configured with
  `--enable-videotoolbox --enable-audiotoolbox` (no x264/x265 needed on
  macOS) inside `Contents/MacOS`. `ffmpeg::locate` checks the executable's
  directory and `../Resources` before `PATH` and Homebrew.

### Next: wgpu (Metal) compositor

A second `FrameCompositor` implementation; the CPU one stays as reference
and CI fallback (the trait already takes a plan, a canvas and an output
buffer, and `Engine::with_compositor` selects the backend).

* **Sources.** `SourceStore` keeps returning `Arc<SourceImage>`; the GPU
  backend keeps a second cache `Arc` pointer → `wgpu::Texture`
  (`Rgba8Unorm`, premultiplied, mip level 0 only because sources are
  already pre-scaled). Uploads go through `queue.write_texture`; video
  frames reuse one texture per reader slot.
* **Layers.** One render pass per frame into an `Rgba8Unorm` target; each
  layer is a quad whose vertex shader applies the same affine matrix the
  CPU path computes in `compositor::raster`, the fragment shader samples
  bilinearly with premultiplied "over" blending (fixed-function blend
  state `One, OneMinusSrcAlpha`). Transitions are two layers with opacity
  or a mask uniform.
* **Filters.** Colour grade, vignette and grain as one fragment pass with
  uniforms; blur as a separable two-pass Gaussian on a half-resolution
  ping-pong target (the CPU blur is the slowest stage, see the tables).
* **Output.** A compute shader writes the encoder's layout (NV12: one
  `R8` luma plane and one `Rg8` chroma plane, or UYVY) into a storage
  buffer, BT.709 limited range with the same coefficients as `color.rs`,
  so the existing writer thread pipes it unchanged. Readback uses two or
  three `MAP_READ` staging buffers in flight so the GPU renders frame N+1
  while frame N is copied to the pipe (3.1 MB per 1080p NV12 frame).
* **Tests.** Golden-image tests compare GPU and CPU output with a
  per-channel tolerance; CI without a GPU skips them or uses lavapipe.

### Later: zero-copy on macOS (IOSurface / CVPixelBuffer)

Goal: no readback, no pipe, no copy between compositor and encoder.

1. Create a `CVPixelBufferPool` with `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange`
   (NV12) or `'2vuy'` for ProRes, `kCVPixelBufferIOSurfacePropertiesKey`
   and `kCVPixelBufferMetalCompatibilityKey` set, sized to the export.
2. For each frame take a buffer from the pool, get its `IOSurface`
   (`CVPixelBufferGetIOSurface`) and wrap each plane as an `MTLTexture`
   (`newTextureWithDescriptor:iosurface:plane:`; `R8Unorm` luma,
   `RG8Unorm` chroma). With wgpu this goes through `wgpu-hal`'s Metal
   backend (`Device::texture_from_raw`) via `objc2-metal`.
3. The compositor renders RGBA to an internal texture and the NV12 compute
   pass writes directly into the two IOSurface planes. Synchronise with a
   completion handler (or `MTLSharedEvent`) before the buffer is handed on.
4. Encode with `VTCompressionSessionEncodeFrame` (`objc2-video-toolbox`),
   presentation time = frame index / fps, and mux with `AVAssetWriter`
   (`objc2-av-foundation`) together with the AAC audio that FFmpeg (or
   AVFoundation) renders from the music graph in a separate pass. Return
   the buffer to the pool when the encoder releases it.
5. Video sources: decode with `VTDecompressionSession` /
   `AVAssetReader` into IOSurface-backed buffers and sample them as Metal
   textures, so camera HEVC never touches system memory.

The FFmpeg pipe path stays for Windows, Linux and as a fallback. iOS gets
the same path through UniFFI, where shipping FFmpeg is undesirable anyway.
