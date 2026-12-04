//! Media analysis helpers used by the service layer.

use premiere_core::{AppConfig, CancelToken, MediaAsset, MediaKind, Project};

/// Fills in metadata for an asset: dimensions, duration, alpha, and a
/// cached thumbnail for video. Failures leave the asset untouched.
pub fn probe(asset: &mut MediaAsset) {
    if premiere_engine::probe_asset(asset).is_err() {
        premiere_media_sources::probe(asset);
    }
    if asset.kind == MediaKind::Video && asset.thumbnail.is_none() {
        let cache = AppConfig::data_dir().join("thumbnails");
        if let Ok(path) = premiere_engine::thumbnail_cached(asset, 480, Some(&cache)) {
            asset.thumbnail = Some(path);
        }
    }
}

/// Completes metadata of every asset before an AI draft.
pub fn analyze_project(project: &mut Project, cancel: &CancelToken) {
    for asset in &mut project.assets {
        if cancel.is_cancelled() {
            return;
        }
        let complete = match asset.kind {
            MediaKind::Image => asset.width.is_some(),
            MediaKind::Video => asset.duration_ms.is_some() && asset.thumbnail.is_some(),
            MediaKind::Audio => asset.duration_ms.is_some(),
        };
        if !complete {
            probe(asset);
        }
    }
}

/// Beat positions (ms) of the project's first music asset, used to snap cuts.
pub fn music_beats(project: &Project) -> Vec<u64> {
    project
        .assets
        .iter()
        .find(|a| a.kind == MediaKind::Audio)
        .and_then(|a| premiere_engine::detect_beats(&a.path).ok())
        .unwrap_or_default()
}
