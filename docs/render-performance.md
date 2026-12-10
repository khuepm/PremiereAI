# Render performance

How fast `premiere-engine` renders and exports, how to measure it, and the
macOS optimisation strategy (issue #12).

## Measuring

```bash
cargo run -p premiere-engine --release --example bench_render            # full run
cargo run -p premiere-engine --release --example bench_render -- --quick # shorter
cargo run -p premiere-engine --release --example bench_render -- --no-export
```

The benchmark generates four synthetic 12 MP JPEGs (4000×3000 and 3000×4000)
and reports:

* **Wall fps**: frames per second of `Engine::render_frames` (planning,
  source resolution and parallel compositing; no encoding).
* **CPU ms/frame**: process CPU time per frame. This barely changes with
  machine load, so it is the number to compare between runs.
* **fps if all cores were free**: `threads × 1000 / CPU ms`, an upper bound
  that assumes perfect scaling.
* Export wall fps per encoder (render + YUV conversion + FFmpeg encode + AAC
  mux), with the encoder actually used and the file size.

## Results: Linux dev box (4 vCPU, x86_64, FFmpeg 6.1, no GPU)

**Caveat:** five other build sessions shared this 4-core box during the runs
(load average 11–17). The wall-clock numbers below are therefore
pessimistic. CPU ms/frame is the reliable figure.

Compositor (release, after the `load2` optimisation; load avg ≈ 12–14):

| Scenario | Resolution | Wall fps | CPU ms/frame | fps if all cores were free |
|---|---|---|---|---|
| Single Ken Burns layer | 1920x1080 | 60.5 | 21.4 | 187 |
| Single Ken Burns layer | 1280x720 | 185.0 | 9.0 | 444 |
| Single Ken Burns layer (9:16) | 1080x1920 | 86.6 | 19.6 | 204 |
| Single Ken Burns layer | 3840x2160 | 23.7 | 82.6 | 48 |
| Slideshow: motions + transitions | 1920x1080 | 57.9 | 28.1 | 142 |
| Slideshow + grade/vignette/grain | 1920x1080 | 26.3 | 53.3 | 75 |
| Ken Burns + Blur(0.01) | 1920x1080 | 14.0 | 129.1 | 31 |
| RGBA->yuv420p conversion only | 1920x1080 | 365 | | |
| RGBA->nv12 conversion only | 1920x1080 | 519 | | |

* Cold first frame (decode a 12 MP JPEG and Lanczos pre-scale it to the
  working size): **234 ms**, once per source and canvas size.
* Warm preview frame (one frame, row-parallel, allocation included):
  **22 ms**.
* **Target "≥ 60 fps composited at 1080p for one Ken Burns layer": met.**
  We measured 60.5 fps wall-clock while the box was heavily loaded. CPU cost
  is 21 ms per frame, so about 187 fps with all four cores free.

Export (10 s slideshow with transitions, 1080p30, quality 0.75; earlier run
before the `load2` change, load avg ≈ 17):

| Export | Encoder | Wall fps | Size |
|---|---|---|---|
| H.264, hw preferred (297 frames) | libx264 (NVENC/QSV/VAAPI self-tests failed: no GPU) | 7.2 | 4.7 MB |
| H.264, software (297 frames) | libx264 | 7.6 | 4.7 MB |
| HEVC, software (297 frames) | libx265 | 6.2 | 1.5 MB |
| ProRes 422, software (297 frames) | prores_ks | 3.7 | 193.0 MB |

The encoder is the bottleneck on this box: libx264 `-preset fast` at 1080p
needs roughly the whole CPU, and here it competed with the compositor and with
other builds. A 720p 9:16 slideshow (`examples/slideshow`) exported at
**52 fps** wall under the same load. On a Mac, VideoToolbox moves encoding to
the media engine, so the compositor becomes the limiting stage.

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
3. **YUV conversion** happens in Rust (BT.709 limited range), in parallel,
   straight into the encoder's native layout. That frees FFmpeg from a
   single-threaded swscale pass and cuts pipe traffic from 8.3 MB to 3.1 MB
   per 1080p frame.
4. **Encoding.** A writer thread pipes frames to FFmpeg through a bounded
   channel. Rendering stalls when the encoder falls behind, and frames always
   arrive in order.

### Tuning notes

* `RAYON_NUM_THREADS` caps compositor threads, for example to leave cores
  for x264 on a laptop. Software encoders scale with free cores, and so does
  the compositor, so on CPU-only machines they compete.
* Blur is the slowest filter: three box passes on each axis plus two
  transposes, about 100 ms of CPU per 1080p frame. Planned: blur at half
  resolution and upsample (looks the same for radius ≥ 0.005), or run it on
  the GPU.
* Grain and vignette each cost about 10 ms of CPU per 1080p frame. Planned:
  precompute the vignette gain map per canvas.
* 4K is memory-bandwidth bound (a 1.5× pre-scaled 4K source is about 75 MB).
  Wide-gamut and 10-bit output will need the GPU path.
* The preview should render at the size of the view (for example 960×540),
  not the export size. The source cache keys on canvas size, so scrubbing
  stays warm.
* `quality` maps to x264 CRF 28→17 and `-preset fast` (`medium` at ≥ 0.9),
  and to x265 CRF 32→20. VideoToolbox gets a bitrate of 0.05–0.20 bits per
  pixel per frame (×0.6 for HEVC).

## macOS strategy

**Now (v1): VideoToolbox through FFmpeg.**

* With `hardware_acceleration: true`, exports use `h264_videotoolbox`,
  `hevc_videotoolbox` or `prores_videotoolbox`. No self-test is needed. The
  encoder gets NV12, the native VideoToolbox layout, so neither FFmpeg nor
  VideoToolbox converts pixels. Flags: `-allow_sw 1` (still works in VMs or
  on machines without a media engine), `-realtime 0` (offline quality),
  `-profile:v high|main`, `-b:v`/`-maxrate`/`-bufsize` from the quality
  setting, and `-tag:v hvc1` so QuickTime and Photos play HEVC.
  `-movflags +faststart` applies to every MP4/MOV.
* Video sources are decoded with `-hwaccel videotoolbox`, which falls back
  to software for unsupported codecs.
* If a hardware encode fails, the export retries once with libx264, libx265
  or prores_ks.
* Expected effect: on Apple Silicon the media engine encodes 1080p H.264 or
  HEVC at several hundred fps. Throughput then equals compositor throughput
  (CPU path: about 190 fps at 1080p with 4 performance cores per the numbers
  above; M-series cores are faster). **Not measured yet: no Mac was
  available in this session.** Run `bench_render` on a Mac and add the
  numbers here.
* Bundling: ship an LGPL FFmpeg build configured with
  `--enable-videotoolbox --enable-audiotoolbox` (no x264/x265 needed on
  macOS) inside `Contents/MacOS`. `ffmpeg::locate` checks the executable's
  directory and `../Resources` before `PATH` and Homebrew.

**Next: wgpu (Metal) compositor.** Implement `FrameCompositor` on wgpu.
Sources become textures keyed by the cached `Arc<SourceImage>`, each layer is
one textured quad with the same affine maths, filters are WGSL passes, and
NV12 conversion runs in a compute shader. Frames are read back for the FFmpeg
pipe (about 3 MB per 1080p frame). Expect 4K60 and blur to become cheap.

**Later: zero-copy.** Render into `IOSurface`-backed `CVPixelBuffer`s that
Metal (through wgpu-hal or `objc2-metal`) and `VTCompressionSession` share,
and mux with `AVAssetWriter` (the `objc2-video-toolbox` and
`objc2-av-foundation` crates). This removes both the readback and the pipe,
and gives iOS the same path. FFmpeg stays in use for decoding unusual sources
and for Windows and Linux.
