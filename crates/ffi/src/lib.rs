//! UniFFI bindings for the PremiereAI core (iOS SwiftUI / Android Compose).
//!
//! Proc-macro based (no UDL). Generate the Swift / Kotlin sources with
//! `scripts/gen-bindings.sh`; see `docs/mobile.md`.
//!
//! EXTENSION POINTS: `premiere-engine` (render/export) and `premiere-ai`
//! (director) are exposed later as additional `#[uniffi::export]` blocks on
//! [`ProjectHandle`] taking a [`ProgressListener`]; see [`progress_from_listener`].

mod error;
mod handle;
mod types;

pub use error::{FfiError, FfiResult};
pub use handle::ProjectHandle;
pub use types::*;

use premiere_core::{Progress, ProgressUpdate};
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

#[uniffi::export]
impl ProjectHandle {
    /// Saves like [`ProjectHandle::save`] and reports progress to `listener`.
    /// Mostly a demonstration of the callback plumbing that render/AI calls will reuse.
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
