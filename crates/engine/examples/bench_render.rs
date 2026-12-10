//! Render / export benchmark on a synthetic project (generated photos and a
//! generated video clip; no network, no external assets).
//!
//! ```text
//! cargo run -p premiere-engine --release --example bench_render -- [options]
//!   --quick          fewer frames (CI smoke run)
//!   --seconds N      length of the export runs (default 10)
//!   --no-export      compositor tables only
//!   --json PATH      also write all results as JSON
//!   --check-hw       exit 1 if hardware encoding was expected (macOS with a
//!                    VideoToolbox-enabled FFmpeg) but selection fell back to
//!                    software without a logged reason
//! ```
//! Prints Markdown tables (copied into `docs/render-performance.md`).

use premiere_core::{
    AspectRatio, CancelToken, Clip, ExportSettings, Filter, MediaAsset, Project, Resolution, Transition, TransitionKind, VideoCodec,
    no_progress,
};
use premiere_engine::color::{PixelFormat, convert};
use premiere_engine::encode::{self, EncoderCaps, Platform};
use premiere_engine::{Engine, ExportReport, FfmpegPaths, decode, presets};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

fn synth_photo(path: &Path, w: u32, h: u32, seed: u32) {
    // Smooth gradients + detail so resampling and JPEG decode do real work.
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let fx = x as f32 / w as f32;
        let fy = y as f32 / h as f32;
        let ripple = ((x as f32 * 0.05 + seed as f32).sin() * (y as f32 * 0.03).cos() * 40.0) as i32;
        image::Rgb([
            (fx * 200.0) as u8 + ((x ^ y) & 31) as u8,
            ((fy * 180.0) as i32 + ripple).clamp(0, 255) as u8,
            (((1.0 - fx) * 160.0) as i32 + (seed as i32 * 37 % 60)).clamp(0, 255) as u8,
        ])
    });
    img.save_with_format(path, image::ImageFormat::Jpeg).unwrap();
}

/// A 1080p30 H.264 clip (MPEG-4 Part 2 if the build has no libx264).
fn synth_video(path: &Path, secs: u32, caps: &EncoderCaps) -> bool {
    let Ok(tools) = FfmpegPaths::get() else { return false };
    let codec: &[&str] = if caps.has("libx264") {
        &["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"]
    } else {
        &["-c:v", "mpeg4", "-q:v", "4"]
    };
    Command::new(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=1920x1080:rate=30:duration={secs}"))
        .args(codec)
        .arg(path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn asset(p: &Path) -> MediaAsset {
    let mut a = MediaAsset::from_path(p).unwrap();
    premiere_engine::probe_asset(&mut a).unwrap();
    a
}

fn single_clip(path: &Path, ms: u64, motion: bool) -> Project {
    let mut p = Project::new("bench-single");
    let a = asset(path);
    let mut c = Clip::new(&a, ms);
    if motion {
        c.motion = presets::ken_burns_in();
    }
    p.add_asset(a);
    p.timeline.clips.push(c);
    p
}

const TRANSITION_MS: u64 = 700;

fn slideshow(imgs: &[PathBuf], clip_ms: u64, filters: bool) -> Project {
    let mut p = Project::new("bench-show");
    let kinds = [
        TransitionKind::Crossfade,
        TransitionKind::SlideLeft,
        TransitionKind::ZoomIn,
        TransitionKind::WipeRight,
    ];
    for (i, path) in imgs.iter().enumerate() {
        let a = asset(path);
        let mut c = Clip::new(&a, clip_ms);
        c.motion = presets::auto_motion(i);
        if i > 0 {
            c.transition_in = Some(Transition {
                kind: kinds[i % kinds.len()],
                duration_ms: TRANSITION_MS,
            });
        }
        if filters {
            c.filters = vec![
                Filter::ColorGrade {
                    brightness: 0.02,
                    contrast: 1.1,
                    saturation: 1.15,
                },
                Filter::Vignette { amount: 0.4 },
                Filter::Grain { amount: 0.15 },
            ];
        }
        p.add_asset(a);
        p.timeline.clips.push(c);
    }
    p
}

/// Process CPU time (user + system) in seconds; Linux only (`None` elsewhere).
fn cpu_seconds() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap_or("").split_whitespace().collect();
    let ticks: f64 =
        fields.get(11).and_then(|v| v.parse().ok()).unwrap_or(0.0) + fields.get(12).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    Some(ticks / 100.0)
}

/// Renders `frames` frames (after a 1-frame warm-up that fills the caches).
/// Returns (wall fps, CPU milliseconds per frame if known).
fn render_fps(engine: &Engine, p: &Project, w: u32, h: u32, frames: u64) -> (f64, Option<f64>) {
    engine.render_frames(p, w, h, 30, 0..1, |_, _| {}).unwrap();
    let (t, c) = (Instant::now(), cpu_seconds());
    let mut sum = 0u64;
    engine
        .render_frames(p, w, h, 30, 0..frames, |_, f| sum = sum.wrapping_add(f[f.len() / 2] as u64))
        .unwrap();
    std::hint::black_box(sum);
    let fps = frames as f64 / t.elapsed().as_secs_f64();
    let cpu = c.zip(cpu_seconds()).map(|(a, b)| (b - a) * 1000.0 / frames as f64);
    (fps, cpu)
}

fn opt(v: Option<f64>, digits: usize) -> String {
    v.map(|v| format!("{v:.digits$}")).unwrap_or_else(|| "-".into())
}

struct Args {
    quick: bool,
    no_export: bool,
    check_hw: bool,
    seconds: u64,
    json: Option<PathBuf>,
}

fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let quick = args.iter().any(|a| a == "--quick");
    Args {
        quick,
        no_export: args.iter().any(|a| a == "--no-export"),
        check_hw: args.iter().any(|a| a == "--check-hw"),
        seconds: value("--seconds")
            .and_then(|v| v.parse().ok())
            .unwrap_or(if quick { 4 } else { 10 })
            .max(2),
        json: value("--json").map(PathBuf::from),
    }
}

fn settings(codec: VideoCodec, hw: bool) -> ExportSettings {
    ExportSettings {
        aspect: AspectRatio::Landscape16x9,
        resolution: Resolution::Hd1080,
        fps: 30,
        codec,
        quality: 0.75,
        hardware_acceleration: hw,
    }
}

fn ext(codec: VideoCodec) -> &'static str {
    if codec == VideoCodec::ProRes { "mov" } else { "mp4" }
}

fn export_json(label: &str, r: &ExportReport) -> Value {
    let s = &r.stats;
    json!({
        "label": label, "encoder": r.encoder, "hardware": r.hardware, "frames": r.frames,
        "fps": r.render_fps, "elapsed_ms": r.elapsed.as_secs_f64() * 1000.0,
        "pixel_format": s.pixel_format, "select_ms": s.select_ms, "prepare_ms": s.prepare_ms,
        "render_ms": s.render_ms, "convert_sum_ms": s.convert_cpu_ms, "backpressure_ms": s.backpressure_ms, "pipe_write_ms": s.pipe_write_ms,
        "finalize_ms": s.finalize_ms, "bytes_piped": s.bytes_piped, "output_bytes": r.output_bytes,
        "notes": r.encoder_notes,
    })
}

fn export_row(label: &str, r: &ExportReport) {
    let s = &r.stats;
    println!(
        "| {label} | {}{} | {} | {:.1} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} | {:.1} |",
        r.encoder,
        if r.hardware { " (hw)" } else { "" },
        s.pixel_format,
        r.render_fps,
        r.elapsed.as_secs_f64() * 1000.0,
        s.prepare_ms,
        s.render_ms,
        s.backpressure_ms,
        s.pipe_write_ms,
        s.finalize_ms,
        r.output_bytes as f64 / 1e6,
    );
}

fn main() {
    let args = parse_args();
    let frames: u64 = if args.quick { 90 } else { 300 };
    let dir = tempfile::tempdir().unwrap();
    let threads = rayon::current_num_threads();
    let platform = Platform::current();
    let mut out = json!({
        "platform": format!("{platform:?}"),
        "arch": std::env::consts::ARCH,
        "threads": threads,
    });
    println!("platform: {platform:?} {}, rayon threads: {threads}", std::env::consts::ARCH);

    let t = Instant::now();
    let imgs: Vec<PathBuf> = (0..4)
        .map(|i| {
            let p = dir.path().join(format!("photo{i}.jpg"));
            let (w, h) = if i % 2 == 0 { (4000, 3000) } else { (3000, 4000) };
            synth_photo(&p, w, h, i);
            p
        })
        .collect();
    println!("generated 4 synthetic 12 MP JPEGs in {:.2}s", t.elapsed().as_secs_f64());

    // Cold source preparation: decode 12 MP JPEG + Lanczos pre-scale.
    let engine = Engine::new();
    let kb = single_clip(&imgs[0], 20_000, true);
    let t = Instant::now();
    engine.render_frame(&kb, 0, 1920, 1080).unwrap();
    let cold_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("cold first frame (decode + pre-scale 12 MP -> 1080p working size): {cold_ms:.0} ms");
    let t = Instant::now();
    let n = 20;
    for i in 0..n {
        engine.render_frame(&kb, i * 100, 1920, 1080).unwrap();
    }
    let warm_ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
    println!("warm preview frame (single frame, row-parallel, incl. allocation): {warm_ms:.1} ms");
    out["cold_first_frame_ms"] = json!(cold_ms);
    out["warm_preview_frame_ms"] = json!(warm_ms);

    println!();
    println!("| Scenario | Resolution | Wall fps | CPU ms/frame | fps if all cores were free |");
    println!("|---|---|---|---|---|");
    let mut blur = kb.clone();
    blur.timeline.clips[0].filters = vec![Filter::Blur { radius: 0.01 }];
    let cases: Vec<(&str, Project, u32, u32, u64)> = vec![
        ("Single Ken Burns layer", kb.clone(), 1920, 1080, frames),
        ("Single Ken Burns layer", kb.clone(), 1280, 720, frames),
        ("Single Ken Burns layer (9:16)", kb.clone(), 1080, 1920, frames),
        ("Single Ken Burns layer", kb.clone(), 3840, 2160, frames / 3),
        (
            "Slideshow: motions + transitions",
            slideshow(&imgs, 3000, false),
            1920,
            1080,
            frames,
        ),
        ("Slideshow + grade/vignette/grain", slideshow(&imgs, 3000, true), 1920, 1080, frames),
        ("Ken Burns + Blur(0.01)", blur, 1920, 1080, frames / 2),
    ];
    let mut comp = Vec::new();
    for (name, p, w, h, f) in &cases {
        let (fps, cpu) = render_fps(&engine, p, *w, *h, *f);
        let ideal = cpu.map(|c| threads as f64 * 1000.0 / c.max(1e-3));
        println!("| {name} | {w}x{h} | {fps:.1} | {} | {} |", opt(cpu, 1), opt(ideal, 0));
        comp.push(json!({"scenario": name, "width": w, "height": h, "fps": fps, "cpu_ms_per_frame": cpu}));
    }
    out["compositor"] = json!(comp);

    // RGBA -> encoder pixel format conversion alone.
    let rgba = vec![128u8; 1920 * 1080 * 4];
    let mut buf = Vec::new();
    let mut conv = Vec::new();
    for fmt in [PixelFormat::Yuv420p, PixelFormat::Nv12, PixelFormat::Uyvy422] {
        let t = Instant::now();
        for _ in 0..100 {
            convert(&rgba, 1920, 1080, fmt, &mut buf);
        }
        let fps = 100.0 / t.elapsed().as_secs_f64();
        println!("| RGBA->{fmt} conversion only | 1920x1080 | {fps:.0} | | |");
        conv.push(json!({"format": fmt.to_string(), "fps": fps}));
    }
    out["conversion"] = json!(conv);

    let finish = |out: &Value| {
        if let Some(p) = &args.json {
            std::fs::write(p, serde_json::to_string_pretty(out).unwrap()).unwrap();
            println!("\nJSON written to {}", p.display());
        }
    };
    if args.no_export || !premiere_engine::ffmpeg_available() {
        if !args.no_export {
            println!("\nffmpeg not found: skipping decode and export benchmarks");
        }
        finish(&out);
        return;
    }
    let caps = EncoderCaps::detect().unwrap();

    // Video source: FFmpeg decode (+ VideoToolbox on macOS) -> scale -> RGBA pipe.
    let video = dir.path().join("clip.mp4");
    let video_secs = if args.quick { 4 } else { 10 };
    if synth_video(&video, video_secs, caps) {
        let hwaccels = decode::detect_hwaccels();
        println!();
        println!("FFmpeg hwaccels: {hwaccels:?}");
        println!();
        println!("| Video clip 1080p30 source -> 1080p frames | Decoder | Wall fps |");
        println!("|---|---|---|");
        let vframes = video_secs as u64 * 30 - 1;
        let mut rows = Vec::new();
        for hw in [true, false] {
            decode::set_hardware_decode(hw);
            let hwaccel = decode::decode_hwaccel(platform, hwaccels, hw);
            if !hw && rows.iter().any(|r: &Value| r["decoder"] == "software") {
                continue; // same as the first run off macOS
            }
            // Fresh engine: no frames cached, the reader is spawned with this setting.
            let e = Engine::new();
            let p = single_clip(&video, video_secs as u64 * 1000, false);
            let t = Instant::now();
            e.render_frames(&p, 1920, 1080, 30, 0..vframes, |_, _| {}).unwrap();
            let fps = vframes as f64 / t.elapsed().as_secs_f64();
            let name = hwaccel.unwrap_or("software");
            println!("| decode + composite | {name} | {fps:.1} |");
            rows.push(json!({"decoder": name, "fps": fps}));
        }
        decode::set_hardware_decode(true);
        out["video_decode"] = json!(rows);
    }

    // Automatic encoder selection (hardware preferred), with reasons.
    println!();
    println!("| Codec | Selected encoder (hw preferred) | Input | Fallback reasons |");
    println!("|---|---|---|---|");
    let mut selection = Vec::new();
    let mut check_failures = Vec::new();
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::ProRes] {
        match encode::choose_encoder(&settings(codec, true)) {
            Ok(c) => {
                println!(
                    "| {codec:?} | {}{} | {} | {} |",
                    c.encoder,
                    if c.hardware { " (hw)" } else { "" },
                    c.input,
                    if c.notes.is_empty() { "-".into() } else { c.notes.join("; ") }
                );
                let vt_expected = platform == Platform::MacOs && encode::hardware_encoders(codec, platform).iter().any(|e| caps.has(e));
                if vt_expected && !c.hardware && c.notes.is_empty() {
                    check_failures.push(format!("{codec:?}: fell back to {} without a reason", c.encoder));
                }
                selection.push(json!({"codec": format!("{codec:?}"), "encoder": c.encoder, "hardware": c.hardware,
                    "input": c.input.to_string(), "vt_expected": vt_expected, "notes": c.notes}));
            }
            Err(e) => {
                println!("| {codec:?} | none: {e} | | |");
                selection.push(json!({"codec": format!("{codec:?}"), "error": e.to_string()}));
            }
        }
    }
    out["selection"] = json!(selection);

    // Export: same project with every encoder this machine can run.
    let secs = args.seconds;
    let clip_ms = (secs * 1000 + 3 * TRANSITION_MS).div_ceil(4);
    let show = slideshow(&imgs, clip_ms, false);
    let total = premiere_engine::frame_count(show.timeline.duration_ms(), 30);
    // Warm the source cache so every encoder starts equal, and measure the
    // compositor ceiling for this exact project (RGBA, no conversion).
    let (ceiling, _) = render_fps(&engine, &show, 1920, 1080, total);
    println!();
    println!(
        "Export: {secs} s slideshow (4 photos, 3 transitions), 1080p30, quality 0.75, {total} frames; \
         compositor alone on this project: {ceiling:.1} fps"
    );
    println!("Stage columns are wall-clock ms; they overlap (render thread vs encoder), see ExportStats.");
    println!();
    println!("| Run | Encoder | Input | fps | Total ms | Prepare | Render+convert | Wait for encoder | Pipe write | Finalize | MB |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    out["export_project"] = json!({"seconds": secs, "frames": total, "compositor_fps": ceiling});
    let mut exports = Vec::new();
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::ProRes] {
        let s = settings(codec, true);
        let mut encoders: Vec<&str> = encode::hardware_encoders(codec, platform)
            .iter()
            .copied()
            .filter(|e| caps.has(e))
            .collect();
        encoders.extend(encode::software_encoders(codec).iter().copied().filter(|e| caps.has(e)).take(1));
        for enc in encoders {
            if encode::needs_self_test(enc)
                && let Err(why) = encode::self_test(enc)
            {
                println!("| {codec:?} | {enc} | | skipped: {} | | | | | | | |", why.replace('|', "/"));
                exports.push(json!({"label": format!("{codec:?}"), "encoder": enc, "skipped": why}));
                continue;
            }
            let output = dir.path().join(format!("bench-{enc}.{}", ext(codec)));
            let choice = encode::configure(enc, &s);
            let label = format!("{codec:?}");
            match engine.export_with_encoder(&show, &s, &output, &choice, no_progress(), CancelToken::new()) {
                Ok(r) => {
                    export_row(&label, &r);
                    exports.push(export_json(&label, &r));
                }
                Err(e) => {
                    let e = e.to_string();
                    println!(
                        "| {label} | {enc} | | failed: {} | | | | | | | |",
                        e.replace('\n', " ").replace('|', "/")
                    );
                    exports.push(json!({"label": label, "encoder": enc, "error": e}));
                }
            }
            let _ = std::fs::remove_file(&output);
        }
    }
    // The public API end to end: selection + export (+ software retry).
    let output = dir.path().join("bench-auto.mp4");
    match engine.export(&show, &settings(VideoCodec::H264, true), &output, no_progress(), CancelToken::new()) {
        Ok(r) => {
            export_row("H264 auto (Engine::export)", &r);
            exports.push(export_json("H264 auto", &r));
            if !r.encoder_notes.is_empty() {
                println!("\nauto export notes: {}", r.encoder_notes.join("; "));
            }
        }
        Err(e) => println!("| H264 auto | failed: {e} | | | | | | | | | |"),
    }
    out["exports"] = json!(exports);
    out["check_failures"] = json!(check_failures);
    finish(&out);

    if args.check_hw {
        if check_failures.is_empty() {
            println!("\nhardware check: ok");
        } else {
            eprintln!("\nhardware check FAILED: {}", check_failures.join("; "));
            std::process::exit(1);
        }
    }
}
