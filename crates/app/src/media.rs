//! Media analysis helpers used by the service layer. The engine-backed
//! parts (durations, thumbnails, beats) are wired in once the engine lands.
#![allow(dead_code)]

use premiere_core::{CancelToken, MediaAsset, Project};

/// Fills in cheap metadata for a freshly imported asset.
pub fn probe(asset: &mut MediaAsset) {
    premiere_media_sources::probe(asset);
}

/// Completes metadata of every asset before an AI draft.
pub fn analyze_project(project: &mut Project, cancel: &CancelToken) {
    for asset in &mut project.assets {
        if cancel.is_cancelled() {
            return;
        }
        probe(asset);
    }
}

/// Beat positions (ms) of the project's first music asset.
pub fn music_beats(_project: &Project) -> Vec<u64> {
    Vec::new()
}
