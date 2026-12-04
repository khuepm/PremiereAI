//! Editor preview frames.

use crate::export::Engine;
use image::RgbaImage;
use premiere_core::{Project, Result};
use std::sync::OnceLock;

/// Renders preview frames, keeping decoded / pre-scaled sources and open
/// video readers cached between calls (scrubbing is cheap after the first
/// frame of a clip). Create one per preview surface and reuse it.
#[derive(Debug, Clone, Default)]
pub struct PreviewRenderer {
    engine: Engine,
}

impl PreviewRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Shares caches with an existing engine (e.g. the one used for export).
    pub fn with_engine(engine: Engine) -> Self {
        Self { engine }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// The frame at `time_ms`, `width`x`height`, straight RGBA (opaque).
    /// Missing or undecodable sources render as background (logged once).
    pub fn render_frame(&mut self, project: &Project, time_ms: u64, width: u32, height: u32) -> Result<RgbaImage> {
        self.engine.render_frame(project, time_ms, width, height)
    }

    /// Drops every cached source (call after media files changed on disk).
    pub fn clear_cache(&self) {
        self.engine.store().clear();
    }
}

/// Renders a preview frame with a process-wide shared [`Engine`] (caches
/// persist across calls). Prefer a [`PreviewRenderer`] per view.
pub fn render_frame(project: &Project, time_ms: u64, width: u32, height: u32) -> Result<RgbaImage> {
    static SHARED: OnceLock<Engine> = OnceLock::new();
    SHARED.get_or_init(Engine::new).render_frame(project, time_ms, width, height)
}
