//! `PREMIEREAI_DEMO` sample state for screenshots and UI work.
//!
//! * `PREMIEREAI_DEMO=1` – a populated media bin, a running AI draft and a
//!   few Jev decisions.
//! * `PREMIEREAI_DEMO=finished` – same, with the draft finished.
//! * `PREMIEREAI_DEMO=error` – same, with the draft failed.

use crate::state::{AppState, Job};
use premiere_core::{Decision, MediaAsset, SourceRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoMode {
    Running,
    Finished,
    Failed,
}

pub fn mode() -> Option<DemoMode> {
    let value = std::env::var("PREMIEREAI_DEMO").ok()?;
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "false" | "off" => None,
        "finished" | "done" => Some(DemoMode::Finished),
        "error" | "failed" => Some(DemoMode::Failed),
        _ => Some(DemoMode::Running),
    }
}

/// Fills `state` with sample content. Idempotent: does nothing when the
/// media bin already has assets.
pub fn apply(state: &mut AppState, mode: DemoMode) {
    if !state.project.assets.is_empty() {
        return;
    }
    for asset in sample_assets() {
        state.project.add_asset(asset);
    }
    state.project.brief = "A 30 second upbeat travel recap, synced to the beat".into();
    state.ai_job = Some(sample_job(mode));
    state.decisions = sample_decisions();
}

fn mockup(dir: &str) -> String {
    format!("{}/../../ui/stitch_video/{dir}/screen.png", env!("CARGO_MANIFEST_DIR"))
}

pub fn sample_assets() -> Vec<MediaAsset> {
    let entries: Vec<(String, &str, Option<u64>, &str)> = vec![
        ("/demo/Mountain Dawn.mp4".into(), "local", Some(42_000), ""),
        ("/demo/City Lights.mov".into(), "google_drive", Some(75_000), "drive-1"),
        (mockup("3._main_editor_desktop"), "google_photos", None, "photos-1"),
        ("/demo/Lens Macro.mp4".into(), "phone", Some(24_000), "phone-1"),
        (mockup("4._export_reframe_desktop"), "local", None, ""),
        ("/demo/Midnight Drive.wav".into(), "local", Some(184_000), ""),
        ("/demo/Street Portrait.mp4".into(), "usb", Some(8_000), "usb-1"),
        (mockup("1._ingest_setup_desktop"), "ai", None, "ai-1"),
        ("/demo/Crowd Ambience.mp3".into(), "google_drive", Some(61_000), "drive-2"),
    ];
    entries
        .into_iter()
        .filter_map(|(path, provider, duration, remote)| {
            let mut asset = MediaAsset::from_path(path).ok()?;
            asset.source = if remote.is_empty() {
                SourceRef::local()
            } else {
                SourceRef::new(provider, remote)
            };
            asset.duration_ms = duration;
            if asset.name.starts_with("screen") {
                asset.name = format!("Still {}.png", asset.id.chars().take(4).collect::<String>());
                asset.width = Some(2560);
                asset.height = Some(2048);
            }
            Some(asset)
        })
        .collect()
}

pub fn sample_job(mode: DemoMode) -> Job {
    let mut job = Job::new("AI Draft");
    job.fraction = 0.47;
    job.stage = "decide".into();
    job.log = vec![
        "Analyzed 9 clips (faces, motion, lighting)".into(),
        "Edit plan: 14 cuts, 32s, energetic pacing".into(),
        "Asking Jev: which shot opens the video?".into(),
    ];
    match mode {
        DemoMode::Running => {}
        DemoMode::Finished => {
            job.fraction = 1.0;
            job.stage = "assemble".into();
            job.log.push("Timeline assembled: 14 clips, 1 music track".into());
            job.finished = true;
        }
        DemoMode::Failed => {
            job.stage = "motion".into();
            job.fraction = 0.66;
            job.error = Some("Motion generation failed: the OpenAI API key is missing".into());
        }
    }
    job
}

pub fn sample_decisions() -> Vec<Decision> {
    vec![
        Decision {
            request_id: "opening_shot".into(),
            option_id: "city_lights".into(),
            rationale: "Strongest contrast and motion; sets the energetic tone".into(),
            confidence: 0.86,
            decided_by: "jev".into(),
        },
        Decision {
            request_id: "pacing".into(),
            option_id: "fast_cuts".into(),
            rationale: "Brief asks for upbeat; music is 128 BPM".into(),
            confidence: 0.74,
            decided_by: "heuristic".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_state_is_idempotent() {
        let mut state = AppState::new();
        apply(&mut state, DemoMode::Running);
        let n = state.project.assets.len();
        assert!(n >= 8);
        apply(&mut state, DemoMode::Finished);
        assert_eq!(state.project.assets.len(), n);
        assert!(!state.ai_job.as_ref().unwrap().finished);
    }
}
