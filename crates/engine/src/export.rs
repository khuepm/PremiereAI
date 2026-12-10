//! The [`Engine`]: frame rendering and the export pipeline.
//!
//! Export pipeline:
//! ```text
//!  plan (serial, cheap) ─► resolve sources (serial, in time order: video
//!  readers stream forward) ─► render + convert to YUV (rayon, batch of
//!  frames in parallel, rows in parallel) ─► bounded channel (back-pressure,
//!  in order) ─► writer thread ─► ffmpeg stdin (rawvideo) ─► encoder + AAC mux
//! ```

use crate::audio::build_audio_graph;
use crate::cache::SourceStore;
use crate::color::{self, PixelFormat};
use crate::compositor::{CpuCompositor, FrameCompositor};
use crate::encode::{self, EncoderChoice};
use crate::err;
use crate::ffmpeg::{FfmpegPaths, secs, tail};
use crate::plan::{Canvas, FramePlan, clip_starts, parse_hex_color, plan_frame};
use image::RgbaImage;
use premiere_core::{CancelToken, Error, ExportSettings, Progress, ProgressUpdate, Project, Result, VideoCodec};
use rayon::prelude::*;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Result of a successful export.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportReport {
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Duration of the produced video.
    pub duration_ms: u64,
    pub elapsed: Duration,
    /// Frames per second achieved by the whole pipeline (render + encode).
    pub render_fps: f64,
    /// FFmpeg encoder name, e.g. `h264_videotoolbox` or `libx264`.
    pub encoder: String,
    pub hardware: bool,
    /// Compositor backend (`cpu`).
    pub compositor: String,
    pub has_audio: bool,
    pub output_bytes: u64,
    /// Why preferred hardware encoders were skipped (see
    /// [`EncoderChoice::notes`]), plus the reason for a runtime fallback.
    pub encoder_notes: Vec<String>,
    /// Where the time went.
    pub stats: ExportStats,
}

/// Wall-clock breakdown of an export (milliseconds). The render thread runs
/// `prepare` → `render` → `backpressure` in a loop; the writer thread and
/// FFmpeg run concurrently, so the stages overlap and do not sum to
/// [`ExportReport::elapsed`]. Whichever of `render` (CPU compositor) or
/// `backpressure` (waiting for the encoder) dominates is the bottleneck.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExportStats {
    /// Encoder selection, including hardware self-tests (first export only).
    pub select_ms: f64,
    /// Planning and source resolution: still decode + pre-scale on a cache
    /// miss, video frame reads (serial).
    pub prepare_ms: f64,
    /// Compositing plus conversion to the encoder pixel format (parallel).
    pub render_ms: f64,
    /// Time spent converting RGBA to the encoder format, summed over frames.
    /// Frames are converted concurrently, so this is compared with
    /// `render_ms` × the number of frames in flight, not with `render_ms`.
    pub convert_cpu_ms: f64,
    /// Render thread blocked because the encoder was behind.
    pub backpressure_ms: f64,
    /// Writer thread time inside pipe writes to FFmpeg.
    pub pipe_write_ms: f64,
    /// From the last frame handed over until FFmpeg exited (flush + mux).
    pub finalize_ms: f64,
    /// Raw video bytes sent to FFmpeg.
    pub bytes_piped: u64,
    /// Pixel format sent to FFmpeg (`nv12`, `yuv420p`, `uyvy422`, `rgba`).
    pub pixel_format: String,
}

/// Rendering engine: a compositor backend plus the shared source cache.
/// Cheap to clone (shared state); `Send + Sync`.
#[derive(Clone)]
pub struct Engine {
    store: Arc<SourceStore>,
    compositor: Arc<dyn FrameCompositor>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("compositor", &self.compositor.name())
            .field("store", &self.store)
            .finish()
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

/// Exports `project` with a fresh [`Engine`]. See [`Engine::export`].
pub fn export(
    project: &Project,
    settings: &ExportSettings,
    output: &Path,
    progress: Progress,
    cancel: CancelToken,
) -> Result<ExportReport> {
    Engine::new().export(project, settings, output, progress, cancel)
}

fn frame_time_ms(index: u64, fps: f64) -> f64 {
    index as f64 * 1000.0 / fps
}

/// Number of frames for a timeline of `duration_ms` at `fps`.
pub fn frame_count(duration_ms: u64, fps: u32) -> u64 {
    (duration_ms * fps as u64).div_ceil(1000).max(1)
}

impl Engine {
    /// CPU compositor, 768 MiB source cache.
    pub fn new() -> Self {
        Self::with_compositor(Arc::new(CpuCompositor::new()))
    }

    /// CPU compositor with a smaller (or larger) source cache, e.g. on phones.
    pub fn with_cache_budget(budget_bytes: usize) -> Self {
        Self {
            store: Arc::new(SourceStore::new(budget_bytes)),
            compositor: Arc::new(CpuCompositor::new()),
        }
    }

    /// Uses another compositor backend (e.g. a future wgpu one).
    pub fn with_compositor(compositor: Arc<dyn FrameCompositor>) -> Self {
        Self {
            store: Arc::new(SourceStore::default()),
            compositor,
        }
    }

    pub fn store(&self) -> &SourceStore {
        &self.store
    }

    pub fn compositor_name(&self) -> &'static str {
        self.compositor.name()
    }

    fn canvas(project: &Project, width: u32, height: u32) -> Canvas {
        Canvas {
            width,
            height,
            background: parse_hex_color(&project.settings.background),
        }
    }

    /// Renders one frame (preview path: missing sources are skipped and
    /// logged instead of failing).
    pub fn render_frame(&self, project: &Project, time_ms: u64, width: u32, height: u32) -> Result<RgbaImage> {
        if width == 0 || height == 0 {
            return Err(Error::Invalid("frame size must be non-zero".into()));
        }
        let canvas = Self::canvas(project, width, height);
        let starts = clip_starts(&project.timeline);
        let mut plan = plan_frame(project, &starts, time_ms as f64);
        self.store
            .resolve(project, &mut plan, &canvas, project.settings.fps.max(1) as f64, false)?;
        let mut buf = vec![0u8; width as usize * height as usize * 4];
        self.compositor.render(&plan, &canvas, &mut buf)?;
        Ok(RgbaImage::from_raw(width, height, buf).expect("sized buffer"))
    }

    /// Renders frames `range` of the timeline at `fps` in parallel and hands
    /// each RGBA frame, in order, to `sink`. Used by the benchmark; export
    /// uses the same steps with YUV conversion fused in.
    pub fn render_frames(
        &self,
        project: &Project,
        width: u32,
        height: u32,
        fps: u32,
        range: std::ops::Range<u64>,
        mut sink: impl FnMut(u64, &[u8]),
    ) -> Result<()> {
        let canvas = Self::canvas(project, width, height);
        let starts = clip_starts(&project.timeline);
        let batch = batch_size();
        let mut bufs: Vec<Vec<u8>> = (0..batch).map(|_| vec![0u8; width as usize * height as usize * 4]).collect();
        let mut i = range.start;
        while i < range.end {
            let n = ((range.end - i) as usize).min(batch);
            let plans = self.plan_batch(project, &starts, &canvas, fps as f64, i, n, false)?;
            plans
                .par_iter()
                .zip(bufs[..n].par_iter_mut())
                .try_for_each(|(plan, buf)| self.compositor.render(plan, &canvas, buf))?;
            for (k, b) in bufs[..n].iter().enumerate() {
                sink(i + k as u64, b);
            }
            i += n as u64;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_batch(
        &self,
        project: &Project,
        starts: &[u64],
        canvas: &Canvas,
        fps: f64,
        first: u64,
        n: usize,
        strict: bool,
    ) -> Result<Vec<FramePlan>> {
        (0..n as u64)
            .map(|k| {
                let mut plan = plan_frame(project, starts, frame_time_ms(first + k, fps));
                self.store.resolve(project, &mut plan, canvas, fps, strict)?;
                Ok(plan)
            })
            .collect()
    }

    /// Renders and encodes `project` to `output` (container from the
    /// extension: `.mp4`, `.mov`, `.m4v`, `.mkv`; ProRes needs `.mov`).
    ///
    /// Progress stages: `"prepare"`, `"render"` (fraction = frames done),
    /// `"finalize"`. Cancelling kills FFmpeg, deletes the partial file and
    /// returns [`Error::Cancelled`]. If a hardware encoder fails, the export
    /// is retried once with the software encoder.
    pub fn export(
        &self,
        project: &Project,
        settings: &ExportSettings,
        output: &Path,
        progress: Progress,
        cancel: CancelToken,
    ) -> Result<ExportReport> {
        let started = Instant::now();
        FfmpegPaths::get()?;
        if project.timeline.clips.is_empty() {
            return Err(Error::Invalid("the timeline is empty".into()));
        }
        let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if settings.codec == VideoCodec::ProRes && ext != "mov" {
            return Err(Error::Invalid("ProRes exports must use a .mov file".into()));
        }
        progress(ProgressUpdate::new(0.0, "prepare", "choosing encoder"));
        let choice = encode::choose_encoder(settings)?;
        let select_ms = ms(started.elapsed());
        let attempt = self.export_with(project, settings, output, &choice, &progress, &cancel, started);
        let mut report = match attempt {
            Err(e) if choice.hardware && !matches!(e, Error::Cancelled) && !cancel.is_cancelled() => {
                log::warn!("hardware encoder {} failed ({e}); retrying with software", choice.encoder);
                progress(ProgressUpdate::new(
                    0.0,
                    "prepare",
                    format!("{} failed, using software encoder", choice.encoder),
                ));
                let mut sw = encode::software_encoder(encode::EncoderCaps::detect()?, settings)?;
                sw.notes = choice.notes.clone();
                sw.notes.push(format!(
                    "{}: export failed: {}",
                    choice.encoder,
                    encode::summarize_stderr(&e.to_string())
                ));
                self.export_with(project, settings, output, &sw, &progress, &cancel, started)?
            }
            other => other?,
        };
        report.stats.select_ms = select_ms;
        Ok(report)
    }

    /// Like [`Engine::export`] with a fixed encoder configuration: no
    /// selection and no software retry. The benchmark uses it to compare
    /// encoders; build `choice` with [`encode::configure`].
    pub fn export_with_encoder(
        &self,
        project: &Project,
        settings: &ExportSettings,
        output: &Path,
        choice: &EncoderChoice,
        progress: Progress,
        cancel: CancelToken,
    ) -> Result<ExportReport> {
        FfmpegPaths::get()?;
        if project.timeline.clips.is_empty() {
            return Err(Error::Invalid("the timeline is empty".into()));
        }
        self.export_with(project, settings, output, choice, &progress, &cancel, Instant::now())
    }

    #[allow(clippy::too_many_arguments)]
    fn export_with(
        &self,
        project: &Project,
        settings: &ExportSettings,
        output: &Path,
        choice: &EncoderChoice,
        progress: &Progress,
        cancel: &CancelToken,
        started: Instant,
    ) -> Result<ExportReport> {
        let (width, height) = settings.dimensions();
        let fps = settings.fps.max(1);
        let frames = frame_count(project.timeline.duration_ms(), fps);
        let video_ms = (frames as f64 * 1000.0 / fps as f64).round() as u64;
        let canvas = Self::canvas(project, width, height);
        let starts = clip_starts(&project.timeline);

        let store = &self.store;
        let audio = build_audio_graph(project, video_ms, 1, &|a| store.info(&a.path));
        let mut cmd = encoder_command(choice, width, height, fps, audio.as_ref(), video_ms, output)?;
        log::info!("export: {cmd:?}");
        let mut child = cmd.spawn()?;
        let stderr_thread = drain_stderr(&mut child);
        let stdin = child.stdin.take().ok_or_else(|| err("no ffmpeg stdin"))?;

        let batch = batch_size();
        let (tx, rx) = sync_channel::<Vec<u8>>(batch);
        let (recycle_tx, recycle_rx) = sync_channel::<Vec<u8>>(batch * 2 + 2);
        let writer = spawn_writer(stdin, rx, recycle_tx);

        let pipe_closed = std::cell::Cell::new(false);
        let mut stats = ExportStats {
            pixel_format: choice.input.to_string(),
            ..Default::default()
        };
        let convert_ns = AtomicU64::new(0);
        let mut render = || -> Result<()> {
            let mut next = 0u64;
            let mut outs: Vec<Vec<u8>> = Vec::with_capacity(batch);
            while next < frames {
                cancel.check()?;
                let n = ((frames - next) as usize).min(batch);
                let t = Instant::now();
                let plans = self.plan_batch(project, &starts, &canvas, fps as f64, next, n, true)?;
                stats.prepare_ms += ms(t.elapsed());
                let t = Instant::now();
                while outs.len() < n {
                    // Reuse the buffers the writer has finished with.
                    outs.push(recycle_rx.try_recv().unwrap_or_default());
                }
                plans
                    .par_iter()
                    .zip(outs.par_iter_mut())
                    .try_for_each(|(plan, out)| self.render_converted(plan, &canvas, choice.input, out, &convert_ns))?;
                stats.render_ms += ms(t.elapsed());
                let t = Instant::now();
                for out in outs.drain(..) {
                    // Blocks while the encoder is behind (back-pressure).
                    if tx.send(out).is_err() {
                        // FFmpeg died; its stderr explains why (reported below).
                        pipe_closed.set(true);
                        return Ok(());
                    }
                }
                stats.backpressure_ms += ms(t.elapsed());
                next += n as u64;
                let elapsed = started.elapsed().as_secs_f64().max(1e-3);
                progress(ProgressUpdate::new(
                    next as f32 / frames as f32 * 0.98,
                    "render",
                    format!("frame {next}/{frames} ({:.1} fps, {})", next as f64 / elapsed, choice.encoder),
                ));
            }
            Ok(())
        };
        let rendered = render();
        drop(tx);
        let finalize = Instant::now();
        let written = writer.join().unwrap_or_else(|_| Err(err("writer thread panicked")));
        if rendered.is_err() || written.is_err() {
            let _ = child.kill();
        }
        progress(ProgressUpdate::new(0.99, "finalize", "finishing encode"));
        let status = child.wait()?;
        stats.finalize_ms = ms(finalize.elapsed());
        stats.convert_cpu_ms = convert_ns.load(Ordering::Relaxed) as f64 / 1e6;
        let stderr = stderr_thread.join().unwrap_or_default();
        let fail = |e: Error| {
            let _ = std::fs::remove_file(output);
            Err(e)
        };
        if let Err(e) = rendered {
            return fail(e);
        }
        if !status.success() {
            return fail(err(format!("ffmpeg ({}) failed: {}", choice.encoder, tail(&stderr, 1200))));
        }
        match written {
            Err(e) => return fail(e),
            Ok((write_ms, bytes)) => (stats.pipe_write_ms, stats.bytes_piped) = (write_ms, bytes),
        }
        if pipe_closed.get() {
            return fail(err(format!("ffmpeg stopped accepting frames: {}", tail(&stderr, 1200))));
        }
        let elapsed = started.elapsed();
        let output_bytes = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
        progress(ProgressUpdate::new(1.0, "finalize", format!("exported {frames} frames")));
        Ok(ExportReport {
            frames,
            width,
            height,
            fps,
            duration_ms: video_ms,
            elapsed,
            render_fps: frames as f64 / elapsed.as_secs_f64().max(1e-6),
            encoder: choice.encoder.clone(),
            hardware: choice.hardware,
            compositor: self.compositor.name().into(),
            has_audio: audio.is_some(),
            output_bytes,
            encoder_notes: choice.notes.clone(),
            stats,
        })
    }

    fn render_converted(
        &self,
        plan: &FramePlan,
        canvas: &Canvas,
        fmt: PixelFormat,
        out: &mut Vec<u8>,
        convert_ns: &AtomicU64,
    ) -> Result<()> {
        let len = canvas.width as usize * canvas.height as usize * 4;
        if fmt == PixelFormat::Rgba {
            out.resize(len, 0);
            return self.compositor.render(plan, canvas, out);
        }
        // Take/put back (not borrow) so re-entrant rayon work stealing on
        // this thread can never alias the buffer.
        let mut rgba = RGBA_SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
        rgba.resize(len, 0);
        let r = self.compositor.render(plan, canvas, &mut rgba);
        if r.is_ok() {
            let t = Instant::now();
            color::convert(&rgba, canvas.width, canvas.height, fmt, out);
            convert_ns.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
        }
        RGBA_SCRATCH.with(|s| *s.borrow_mut() = rgba);
        r
    }
}

thread_local! {
    static RGBA_SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn batch_size() -> usize {
    (rayon::current_num_threads() * 2).clamp(4, 16)
}

/// The full FFmpeg command line for an export.
fn encoder_command(
    choice: &EncoderChoice,
    width: u32,
    height: u32,
    fps: u32,
    audio: Option<&crate::audio::AudioGraph>,
    video_ms: u64,
    output: &Path,
) -> Result<Command> {
    let tools = FfmpegPaths::get()?;
    let mut cmd = crate::ffmpeg::tool_command(&tools.ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    cmd.args(&choice.global_args);
    let yuv = choice.input.is_yuv();
    if yuv {
        cmd.args([
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
        ]);
    }
    cmd.args(["-f", "rawvideo", "-pix_fmt", choice.input.ffmpeg_name()])
        .args(["-s", &format!("{width}x{height}"), "-framerate", &fps.to_string()])
        .args(["-i", "pipe:0"]);
    if let Some(a) = audio {
        for input in &a.inputs {
            if input.stream_loop {
                cmd.args(["-stream_loop", "-1"]);
            }
            cmd.arg("-i").arg(&input.path);
        }
        cmd.args(["-filter_complex", &a.filter]);
    }
    cmd.args(["-map", "0:v"]);
    if let Some(a) = audio {
        cmd.args(["-map", &format!("[{}]", a.label)]);
    }
    let filter = match (&choice.filter, choice.input) {
        (Some(f), _) => Some(f.clone()),
        // RGBA input: make swscale use the BT.709 matrix we tag the stream with.
        (None, PixelFormat::Rgba) => Some("scale=out_color_matrix=bt709:out_range=tv".to_string()),
        _ => None,
    };
    if let Some(f) = filter {
        cmd.args(["-vf", &f]);
    }
    cmd.args(&choice.args);
    cmd.args([
        "-color_range",
        "tv",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
    ]);
    if audio.is_some() {
        cmd.args(["-c:a", "aac", "-b:a", "192k", "-ar", "48000"]);
    }
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if matches!(ext.as_str(), "mp4" | "mov" | "m4v") {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.args(["-t", &secs(video_ms as f64)]).arg(output);
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    Ok(cmd)
}

fn drain_stderr(child: &mut Child) -> JoinHandle<String> {
    let stderr = child.stderr.take();
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_string(&mut s);
        }
        s
    })
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Writes frames to FFmpeg and hands the buffers back for reuse. Returns
/// (milliseconds spent inside pipe writes, bytes written).
fn spawn_writer(
    mut stdin: std::process::ChildStdin,
    rx: Receiver<Vec<u8>>,
    recycle: SyncSender<Vec<u8>>,
) -> JoinHandle<Result<(f64, u64)>> {
    std::thread::Builder::new()
        .name("premiere-encoder-writer".into())
        .spawn(move || {
            let (mut busy, mut bytes) = (Duration::ZERO, 0u64);
            for frame in rx {
                let t = Instant::now();
                stdin.write_all(&frame).map_err(|e| err(format!("writing to ffmpeg: {e}")))?;
                busy += t.elapsed();
                bytes += frame.len() as u64;
                let _ = recycle.try_send(frame);
            }
            stdin.flush()?;
            Ok((ms(busy), bytes))
        })
        .expect("spawn writer thread")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_counts() {
        assert_eq!(frame_count(5000, 30), 150);
        assert_eq!(frame_count(5010, 30), 151);
        assert_eq!(frame_count(0, 30), 1);
        assert!((frame_time_ms(15, 30.0) - 500.0).abs() < 1e-9);
    }
}
