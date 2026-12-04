//! Builds a short slideshow with varied motions and transitions.
//!
//! ```text
//! cargo run -p premiere-engine --release --example slideshow -- out.mp4 a.jpg b.jpg c.jpg \
//!     [--music song.mp3] [--aspect 16:9|9:16|1:1|4:5] [--res 720p|1080p|4k] [--clip-ms 3000] \
//!     [--codec h264|hevc|prores] [--no-hw] [--beats]
//! ```
//! `--beats` snaps clip lengths to beats detected in the music.

use premiere_core::{
    AspectRatio, AudioClip, CancelToken, Clip, ExportSettings, Filter, MediaAsset, ProgressUpdate, Project, Resolution, Transition,
    TransitionKind, VideoCodec,
};
use premiere_engine::presets;
use std::path::PathBuf;
use std::sync::Arc;

fn usage() -> ! {
    eprintln!(
        "usage: slideshow <out.mp4> <img>... [--music file] [--aspect 16:9|9:16|1:1|4:5] [--res 720p|1080p|4k] [--clip-ms N] [--codec h264|hevc|prores] [--no-hw] [--beats]"
    );
    std::process::exit(2)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut out: Option<PathBuf> = None;
    let mut images = Vec::new();
    let mut music = None;
    let mut settings = ExportSettings::default();
    let mut clip_ms = 3000u64;
    let mut beats = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--music" => music = Some(PathBuf::from(args.next().unwrap_or_else(|| usage()))),
            "--aspect" => {
                let v = args.next().unwrap_or_else(|| usage());
                settings.aspect = AspectRatio::ALL.into_iter().find(|r| r.label() == v).unwrap_or_else(|| usage());
            }
            "--res" => {
                settings.resolution = match args.next().as_deref() {
                    Some("720p") => Resolution::Hd720,
                    Some("1080p") => Resolution::Hd1080,
                    Some("4k") => Resolution::Uhd4k,
                    _ => usage(),
                }
            }
            "--codec" => {
                settings.codec = match args.next().as_deref() {
                    Some("h264") => VideoCodec::H264,
                    Some("hevc") => VideoCodec::Hevc,
                    Some("prores") => VideoCodec::ProRes,
                    _ => usage(),
                }
            }
            "--clip-ms" => clip_ms = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage()),
            "--no-hw" => settings.hardware_acceleration = false,
            "--beats" => beats = true,
            s if s.starts_with("--") => usage(),
            _ if out.is_none() => out = Some(PathBuf::from(a)),
            _ => images.push(PathBuf::from(a)),
        }
    }
    let Some(out) = out else { usage() };
    if images.is_empty() {
        usage();
    }

    let mut project = Project::new("slideshow");
    project.settings.aspect = settings.aspect;

    // Clip lengths: fixed, or snapped to every other detected beat.
    let mut durations = vec![clip_ms; images.len()];
    if let (true, Some(m)) = (beats, &music) {
        let b = premiere_engine::detect_beats(m)?;
        println!("detected {} beats", b.len());
        let mut cuts: Vec<u64> = Vec::new();
        for t in b {
            if t >= cuts.last().copied().unwrap_or(0) + clip_ms * 2 / 3 {
                cuts.push(t);
            }
        }
        let mut prev = 0;
        for (d, c) in durations.iter_mut().zip(cuts.iter().skip(1)) {
            *d = (c - prev).max(800);
            prev = *c;
        }
    }

    let transitions = [
        TransitionKind::Crossfade,
        TransitionKind::SlideLeft,
        TransitionKind::ZoomIn,
        TransitionKind::DipToBlack,
        TransitionKind::WipeRight,
        TransitionKind::SlideUp,
        TransitionKind::SlideRight,
    ];
    for (i, path) in images.iter().enumerate() {
        let mut asset = MediaAsset::from_path(path)?;
        premiere_engine::probe_asset(&mut asset)?;
        let mut clip = Clip::new(&asset, durations[i]);
        clip.motion = presets::auto_motion(i);
        clip.filters = vec![
            Filter::ColorGrade {
                brightness: 0.0,
                contrast: 1.08,
                saturation: 1.1,
            },
            Filter::Vignette { amount: 0.35 },
        ];
        if i > 0 {
            clip.transition_in = Some(Transition {
                kind: transitions[(i - 1) % transitions.len()],
                duration_ms: 600.min(durations[i] / 3),
            });
        }
        project.add_asset(asset);
        project.timeline.clips.push(clip);
    }
    if let Some(m) = music {
        let mut asset = MediaAsset::from_path(&m)?;
        premiere_engine::probe_asset(&mut asset)?;
        let clip = AudioClip::new(&asset);
        project.add_asset(asset);
        project.timeline.music.push(clip);
    }

    println!(
        "{} clips, {:.1}s, {}x{} @ {} fps",
        project.timeline.clips.len(),
        project.timeline.duration_ms() as f64 / 1000.0,
        settings.dimensions().0,
        settings.dimensions().1,
        settings.fps
    );
    let progress: premiere_core::Progress = Arc::new(|p: ProgressUpdate| {
        eprint!("\r[{:>3.0}%] {:<8} {:<60}", p.fraction * 100.0, p.stage, p.message);
    });
    let report = premiere_engine::export(&project, &settings, &out, progress, CancelToken::new())?;
    eprintln!();
    println!(
        "wrote {} ({:.1} MB): {} frames in {:.2}s = {:.1} fps, encoder {}{}",
        out.display(),
        report.output_bytes as f64 / 1e6,
        report.frames,
        report.elapsed.as_secs_f64(),
        report.render_fps,
        report.encoder,
        if report.hardware { " (hardware)" } else { "" }
    );
    Ok(())
}
