//! Headless PremiereAI: media files + a brief in, a finished video out.
//!
//!   premiere-cli --out video.mp4 --brief "calm travel recap" [--aspect 9:16]
//!                [--duration 20] [--project draft.premiere] <media files...>
//!
//! Runs the same pipeline as the desktop app (analysis → AI director with
//! Jev / LLM / heuristic decisions → engine export) using the saved
//! configuration. Without API keys the built-in planner is used.

use premiere_ai::{Director, DraftOptions};
use premiere_core::{AppConfig, AspectRatio, CancelToken, ExportSettings, MediaAsset, MediaKind, Progress, Project};
use std::path::PathBuf;
use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    let mut out = PathBuf::from("premiere.mp4");
    let mut brief = String::new();
    let mut aspect = AspectRatio::default();
    let mut duration_s: Option<u64> = None;
    let mut project_out: Option<PathBuf> = None;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| anyhow::anyhow!("{name} needs a value"));
        match arg.as_str() {
            "--out" => out = value("--out")?.into(),
            "--brief" => brief = value("--brief")?,
            "--duration" => duration_s = Some(value("--duration")?.parse()?),
            "--project" => project_out = Some(value("--project")?.into()),
            "--aspect" => {
                let v = value("--aspect")?;
                aspect = AspectRatio::ALL
                    .into_iter()
                    .find(|a| a.label() == v)
                    .ok_or_else(|| anyhow::anyhow!("unknown aspect {v}"))?;
            }
            "-h" | "--help" => {
                println!(
                    "premiere-cli --out video.mp4 --brief TEXT [--aspect 16:9|9:16|1:1|4:5] [--duration SECONDS] [--project FILE] <media files...>"
                );
                return Ok(());
            }
            _ => files.push(PathBuf::from(arg)),
        }
    }
    anyhow::ensure!(!files.is_empty(), "no media files given (see --help)");

    let config = AppConfig::load();
    let mut project = Project::new("CLI Draft");
    project.brief = brief;
    project.settings.aspect = aspect;
    for file in files {
        let mut asset = MediaAsset::from_path(std::fs::canonicalize(&file)?)?;
        let _ = premiere_engine::probe_asset(&mut asset);
        project.add_asset(asset);
    }

    let progress: Progress = Arc::new(|u| eprintln!("[{:>3.0}%] {:<9} {}", u.fraction * 100.0, u.stage, u.message));
    let beats_ms = project
        .assets
        .iter()
        .find(|a| a.kind == MediaKind::Audio)
        .and_then(|a| premiere_engine::detect_beats(&a.path).ok())
        .unwrap_or_default();
    let director = Director::new(
        premiere_ai::optional_client_from_config(&config.llm),
        premiere_ai::decision_provider_from_config(&config),
    );
    let opts = DraftOptions {
        target_duration_ms: duration_s.map(|s| s * 1000),
        beats_ms,
        ..Default::default()
    };
    let outcome = director.draft(&project, &opts, progress.clone(), CancelToken::new())?;
    for d in &outcome.decisions {
        eprintln!("decision  {} → {} ({}; {})", d.request_id, d.option_id, d.decided_by, d.rationale);
    }
    for note in &outcome.notes {
        eprintln!("note      {note}");
    }
    project.timeline = outcome.timeline;
    if let Some(path) = project_out {
        project.save(&path)?;
    }

    let settings = ExportSettings {
        aspect,
        hardware_acceleration: config.render.hardware_acceleration,
        ..Default::default()
    };
    let report = premiere_engine::export(&project, &settings, &out, progress, CancelToken::new())?;
    println!(
        "{}: {}x{} {:.1}s, {} frames at {:.0} fps via {}{}",
        out.display(),
        report.width,
        report.height,
        report.duration_ms as f64 / 1000.0,
        report.frames,
        report.render_fps,
        report.encoder,
        if report.has_audio { ", with music" } else { "" }
    );
    Ok(())
}
