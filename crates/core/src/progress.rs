use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A progress update emitted by a long running operation.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressUpdate {
    /// Overall completion in `0.0..=1.0`.
    pub fraction: f32,
    /// Short machine-friendly stage name, e.g. `"analyze"`, `"render"`, `"encode"`.
    pub stage: String,
    /// Human readable message suitable for a log line in the UI.
    pub message: String,
}

impl ProgressUpdate {
    pub fn new(fraction: f32, stage: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            fraction: fraction.clamp(0.0, 1.0),
            stage: stage.into(),
            message: message.into(),
        }
    }
}

/// Progress callback. Must be cheap; it may be called from any thread.
pub type Progress = Arc<dyn Fn(ProgressUpdate) + Send + Sync>;

/// A progress callback that ignores every update.
pub fn no_progress() -> Progress {
    Arc::new(|_| {})
}

/// Cooperative cancellation flag shared between the UI and a worker.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    /// Returns `Err(Error::Cancelled)` when cancellation was requested.
    pub fn check(&self) -> crate::Result<()> {
        if self.is_cancelled() {
            Err(crate::Error::Cancelled)
        } else {
            Ok(())
        }
    }
}
