//! UniFFI bindings for the PremiereAI core (iOS SwiftUI / Android Compose).
//!
//! Proc-macro based (no UDL). Generate the Swift / Kotlin sources with
//! `scripts/gen-bindings.sh`; see `docs/mobile.md`.
//!
//! Surface:
//! * [`ProjectHandle`]: project create / open / save, media bin, timeline
//!   edits, AI draft and prompt commands ([`ai`]), preview frames and the
//!   native export session ([`render`]).
//! * [`ConfigStore`]: LLM provider, API keys, Jev.
//! * [`VideoFrameProvider`]: platform video decoding for the compositor.
//! * [`list_projects`]: the project library of a directory.
//!
//! This crate builds `premiere-engine` without its `ffmpeg` feature: nothing
//! here looks for or spawns FFmpeg, so it links on iOS and Android.

mod ai;
mod config;
mod error;
mod handle;
mod render;
mod types;

pub use ai::*;
pub use config::*;
pub use error::{FfiError, FfiResult};
pub use handle::ProjectHandle;
pub use render::*;
pub use types::*;

use premiere_core::{PROJECT_EXTENSION, Progress, ProgressUpdate, Project};
use std::sync::Arc;

uniffi::setup_scaffolding!();

/// Implemented by the native UI to receive progress of long running calls.
/// May be invoked from any background thread: marshal to the main thread
/// before touching UI state.
#[uniffi::export(with_foreign)]
pub trait ProgressListener: Send + Sync {
    fn on_progress(&self, fraction: f32, stage: String, message: String);
}

/// Adapts a foreign listener to the core [`Progress`] callback.
pub fn progress_from_listener(listener: Arc<dyn ProgressListener>) -> Progress {
    Arc::new(move |u: ProgressUpdate| listener.on_progress(u.fraction, u.stage, u.message))
}

/// Version of the Rust core, for the About screen / diagnostics.
#[uniffi::export]
pub fn core_version() -> String {
    format!("premiere-ffi {}", env!("CARGO_PKG_VERSION"))
}

/// A saved project, for the project library.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiProjectSummary {
    pub path: String,
    pub id: String,
    pub name: String,
    pub clip_count: u32,
    pub asset_count: u32,
    pub duration_ms: u64,
    /// Last modification of the file, milliseconds since the Unix epoch.
    pub modified_ms: u64,
}

/// The `.premiere` projects directly inside `dir`, most recently modified
/// first. Unreadable files are skipped; a missing directory is empty.
#[uniffi::export]
pub fn list_projects(dir: String) -> Vec<FfiProjectSummary> {
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<FfiProjectSummary> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(PROJECT_EXTENSION))
        .filter_map(|path| {
            let project = Project::load(&path).ok()?;
            let modified_ms = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            Some(FfiProjectSummary {
                path: path.to_string_lossy().into_owned(),
                id: project.id,
                name: project.name,
                clip_count: project.timeline.clips.len() as u32,
                asset_count: project.assets.len() as u32,
                duration_ms: project.timeline.duration_ms(),
                modified_ms,
            })
        })
        .collect();
    out.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| a.name.cmp(&b.name)));
    out
}

#[uniffi::export]
impl ProjectHandle {
    /// Saves like [`ProjectHandle::save`] and reports progress to `listener`.
    pub fn save_with_progress(&self, path: String, listener: Arc<dyn ProgressListener>) -> FfiResult<()> {
        let progress = progress_from_listener(listener);
        progress(ProgressUpdate::new(0.0, "save", "Saving project"));
        self.save(path)?;
        progress(ProgressUpdate::new(1.0, "save", "Saved"));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
