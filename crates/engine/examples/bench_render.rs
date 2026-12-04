//! Render / export benchmark on synthetic photos.
//!
//! ```text
//! cargo run -p premiere-engine --release --example bench_render [-- --quick] [--no-export]
//! ```
//! Prints a Markdown table (copied into `docs/render-performance.md`).

use premiere_core::{
    AspectRatio, CancelToken, Clip, ExportSettings, Filter, MediaAsset, Project, Resolution, Transition, TransitionKind, VideoCodec,
    no_progress,
};
use premiere_engine::color::{PixelFormat, convert};
use premiere_engine::{Engine, presets};
use std::path::{Path, PathBuf};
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

fn asset(p: &Path) -> MediaAsset {
    let mut a = MediaAsset::from_path(p).unwrap();
    premiere_engine::probe_asset(&mut a).unwrap();
    a
}

fn single_ken_burns(img: &Path, ms: u64) -> Project {
    let mut p = Project::new("bench-kb");
    let a = asset(img);
    let mut c = Clip::new(&a, ms);
    c.motion = presets::ken_burns_in();
    p.add_asset(a);
    p.timeline.clips.push(c);
    p
}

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
                duration_ms: 700,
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

/// Process CPU time (user + system) in seconds; Linux only (0 elsewhere).
fn cpu_seconds() -> f64 {
    let Ok(stat) = std::fs::read_to_string("/proc/self/stat") else {
        return 0.0;
    };
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap_or("").split_whitespace().collect();
    let ticks: f64 =
        fields.get(11).and_then(|v| v.parse().ok()).unwrap_or(0.0) + fields.get(12).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    ticks / 100.0
}

/// Renders `frames` frames (after a 1-frame warm-up that fills the caches).
/// Returns (wall fps, CPU milliseconds per frame).
fn render_fps(engine: &Engine, p: &Project, w: u32, h: u32, frames: u64) -> (f64, f64) {
    engine.render_frames(p, w, h, 30, 0..1, |_, _| {}).unwrap();
    let (t, c) = (Instant::now(), cpu_seconds());
    let mut sum = 0u64;
    engine
        .render_frames(p, w, h, 30, 0..frames, |_, f| sum = sum.wrapping_add(f[f.len() / 2] as u64))
        .unwrap();
    std::hint::black_box(sum);
    (
        frames as f64 / t.elapsed().as_secs_f64(),
        (cpu_seconds() - c) * 1000.0 / frames as f64,
    )
}

fn row(name: &str, w: u32, h: u32, (fps, cpu_ms): (f64, f64)) {
    let threads = rayon::current_num_threads() as f64;
    println!(
        "| {name} | {w}x{h} | {fps:.1} | {cpu_ms:.1} | {:.0} |",
        threads * 1000.0 / cpu_ms.max(1e-3)
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let quick = args.iter().any(|a| a == "--quick");
    let no_export = args.iter().any(|a| a == "--no-export");
    let frames: u64 = if quick { 90 } else { 300 };
    let dir = tempfile::tempdir().unwrap();
    println!("threads: {}", rayon::current_num_threads());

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
    let kb = single_ken_burns(&imgs[0], 20_000);
    let t = Instant::now();
    engine.render_frame(&kb, 0, 1920, 1080).unwrap();
    println!(
        "cold first frame (decode + pre-scale 12 MP -> 1080p working size): {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    let t = Instant::now();
    let n = 20;
    for i in 0..n {
        engine.render_frame(&kb, i * 100, 1920, 1080).unwrap();
    }
    println!(
        "warm preview frame (single frame, row-parallel, incl. allocation): {:.1} ms",
        t.elapsed().as_secs_f64() * 1000.0 / n as f64
    );

    println!();
    println!("| Scenario | Resolution | Wall fps | CPU ms/frame | fps if all cores were free |");
    println!("|---|---|---|---|---|");
    let cases: Vec<(&str, Project, u32, u32)> = vec![
        ("Single Ken Burns layer", kb.clone(), 1920, 1080),
        ("Single Ken Burns layer", kb.clone(), 1280, 720),
        ("Single Ken Burns layer (9:16)", kb.clone(), 1080, 1920),
        ("Single Ken Burns layer", kb.clone(), 3840, 2160),
        ("Slideshow: motions + transitions", slideshow(&imgs, 3000, false), 1920, 1080),
        ("Slideshow + grade/vignette/grain", slideshow(&imgs, 3000, true), 1920, 1080),
    ];
    for (name, p, w, h) in &cases {
        let f = if *w >= 3840 { frames / 3 } else { frames };
        row(name, *w, *h, render_fps(&engine, p, *w, *h, f));
    }
    // Blur is the most expensive filter.
    let mut blur = kb.clone();
    blur.timeline.clips[0].filters = vec![Filter::Blur { radius: 0.01 }];
    row(
        "Ken Burns + Blur(0.01)",
        1920,
        1080,
        render_fps(&engine, &blur, 1920, 1080, frames / 2),
    );

    // RGBA -> YUV conversion alone.
    let rgba = vec![128u8; 1920 * 1080 * 4];
    let mut out = Vec::new();
    for fmt in [PixelFormat::Yuv420p, PixelFormat::Nv12] {
        let t = Instant::now();
        for _ in 0..100 {
            convert(&rgba, 1920, 1080, fmt, &mut out);
        }
        println!(
            "| RGBA->{fmt} conversion only | 1920x1080 | {:.0} | | |",
            100.0 / t.elapsed().as_secs_f64()
        );
    }

    if no_export || !premiere_engine::ffmpeg_available() {
        return;
    }
    println!();
    println!("| Export (10 s slideshow, 1080p30, transitions) | Encoder | Wall fps | Size |");
    println!("|---|---|---|---|");
    let show = slideshow(&imgs, if quick { 1500 } else { 3000 }, false);
    let runs = [
        ("H.264, hw preferred", VideoCodec::H264, true, "mp4"),
        ("H.264, software", VideoCodec::H264, false, "mp4"),
        ("HEVC, software", VideoCodec::Hevc, false, "mp4"),
        ("ProRes 422, software", VideoCodec::ProRes, false, "mov"),
    ];
    for (label, codec, hw, ext) in runs {
        let settings = ExportSettings {
            aspect: AspectRatio::Landscape16x9,
            resolution: Resolution::Hd1080,
            fps: 30,
            codec,
            quality: 0.75,
            hardware_acceleration: hw,
        };
        let out = dir.path().join(format!("bench.{ext}"));
        match premiere_engine::export(&show, &settings, &out, no_progress(), CancelToken::new()) {
            Ok(r) => println!(
                "| {label} ({} frames) | {}{} | {:.1} | {:.1} MB |",
                r.frames,
                r.encoder,
                if r.hardware { " (hw)" } else { "" },
                r.render_fps,
                r.output_bytes as f64 / 1e6
            ),
            Err(e) => println!("| {label} | failed: {e} | - | - |"),
        }
    }
}
