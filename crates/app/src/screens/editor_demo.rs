//! `PREMIEREAI_DEMO` demo content for the Editor / Export screens, used for
//! populated screenshots and manual UI work. Asset files do not exist on
//! disk, so the UI shows its placeholder gradients.
//!
//! * `PREMIEREAI_DEMO=1` – a timeline with a few clips and a music bed.
//! * `PREMIEREAI_DEMO=inspector` – same, with a clip selected.
//! * `PREMIEREAI_DEMO=exporting` / `exported` – same, plus an export job.
//! * `PREMIEREAI_DEMO=portrait` – same, exporting to 9:16.

use crate::state::{AppState, Job};
use premiere_core::{AudioClip, Clip, ClipRole, MediaAsset, MediaKind, ProgressUpdate, Project, SourceRef, Transition, TransitionKind};
use std::path::PathBuf;

fn asset(name: &str, kind: MediaKind, duration_ms: Option<u64>) -> MediaAsset {
    MediaAsset {
        id: premiere_core::new_id(),
        name: name.into(),
        kind,
        path: PathBuf::from("/nonexistent/premiereai-demo").join(name),
        source: SourceRef::local(),
        duration_ms,
        width: None,
        height: None,
        has_alpha: false,
        tags: Vec::new(),
        thumbnail: None,
    }
}

/// Fills `project` with demo media and a timeline (only when its timeline is empty).
pub fn populate(project: &mut Project) {
    if !project.timeline.clips.is_empty() {
        return;
    }
    let city = asset("city_skyline.mp4", MediaKind::Video, Some(12_000));
    let host = asset("host_interview.mov", MediaKind::Video, Some(64_000));
    let forest = asset("forest_path.mp4", MediaKind::Video, Some(165_000));
    let blob = asset("ai_abstract.png", MediaKind::Image, None);
    let music = asset("ambient_bed.mp3", MediaKind::Audio, Some(90_000));

    let clip = |a: &MediaAsset, label: &str, role: ClipRole, ms: u64| {
        let mut c = Clip::new(a, ms);
        c.label = label.into();
        c.role = role;
        c
    };
    let mut clips = vec![
        clip(&host, "Face Detection Clip", ClipRole::Face, 3_000),
        clip(&city, "Main Aerial 01", ClipRole::Aerial, 5_000),
        clip(&blob, "AI Transition", ClipRole::AiGenerated, 2_000),
        clip(&forest, "Close-up Shot", ClipRole::CloseUp, 4_000),
        clip(&blob, "Title Card", ClipRole::Title, 2_500),
    ];
    clips[1].motion = super::timeline::MotionPreset::KenBurnsIn.spec();
    clips[2].transition_in = Some(Transition::crossfade(400));
    clips[3].transition_in = Some(Transition {
        kind: TransitionKind::DipToBlack,
        duration_ms: 300,
    });
    let mut bed = AudioClip::new(&music);
    bed.duration_ms = Some(10_400);

    for a in [city, host, forest, blob, music] {
        project.add_asset(a);
    }
    project.timeline.clips = clips;
    project.timeline.music = vec![bed];
    if project.brief.is_empty() {
        project.brief = "The silence of the mountains is deafening...".into();
    }
}

/// Applies the demo selected by `PREMIEREAI_DEMO`, if any. Idempotent.
pub fn apply_from_env(state: &mut AppState) {
    let Ok(mode) = std::env::var("PREMIEREAI_DEMO") else {
        return;
    };
    if mode.is_empty() || mode == "0" {
        return;
    }
    populate(&mut state.project);
    if state.playhead_ms == 0 {
        state.playhead_ms = 4_200;
    }
    match mode.as_str() {
        "inspector" if state.selected_clip.is_none() => {
            state.selected_clip = state.project.timeline.clips.get(1).map(|c| c.id.clone());
        }
        "exporting" if state.export_job.is_none() => {
            let mut job = Job::new("Export");
            job.apply(ProgressUpdate::new(0.0, "render", "Rendering 1080p H.264"));
            job.apply(ProgressUpdate::new(0.42, "encode", "Encoding frame 168 / 400"));
            state.export_job = Some(job);
        }
        "exported" if state.export_job.is_none() => {
            let mut job = Job::new("Export");
            job.apply(ProgressUpdate::new(1.0, "done", "Wrote Project Alpha.mp4"));
            job.finished = true;
            state.export_job = Some(job);
            state.last_export = Some(PathBuf::from("/tmp/Project Alpha.mp4"));
        }
        "portrait" => state.export.aspect = premiere_core::AspectRatio::Portrait9x16,
        _ => {}
    }
}
