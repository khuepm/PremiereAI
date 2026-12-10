//! AI director, prompt-bar commands and generated overlays.
//!
//! Every call here is blocking and may use the network (the configured LLM,
//! Jev): run it off the UI thread. Without an API key the director and the
//! prompt interpreter fall back to the built-in offline planner.

use crate::config::FfiConfig;
use crate::error::{FfiError, FfiResult};
use crate::handle::ProjectHandle;
use crate::{ProgressListener, progress_from_listener};
use premiere_ai::{Director, DraftOptions, EditOp};
use premiere_core::{CancelToken, MediaKind, OverlayLayer, Progress, ProgressUpdate};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Cancels a running long operation (AI draft). Create one per operation,
/// pass it in, and call `cancel()` from any thread.
#[derive(Debug, Default, uniffi::Object)]
pub struct CancelHandle {
    token: CancelToken,
}

impl CancelHandle {
    pub(crate) fn token(&self) -> CancelToken {
        self.token.clone()
    }
}

#[uniffi::export]
impl CancelHandle {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn cancel(&self) {
        self.token.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }
}

/// One choice the director made (pacing, opening shot, transition style ...).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiDecision {
    pub option_id: String,
    pub rationale: String,
    /// `jev`, `llm`, `heuristic` ...
    pub decided_by: String,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiDraftResult {
    pub clip_count: u32,
    pub duration_ms: u64,
    pub decisions: Vec<FfiDecision>,
    /// Human readable remarks (fallbacks taken, skipped assets ...).
    pub notes: Vec<String>,
}

/// Work a prompt command asks for that the app has to start itself.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FfiPendingAction {
    /// Call [`ProjectHandle::generate_overlay`] with these arguments.
    GenerateOverlay { clip_id: String, prompt: String },
    /// The brief was updated; call [`ProjectHandle::ai_draft`] again.
    Redraft { brief: String },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiPromptResult {
    /// One line per applied edit, for the activity log.
    pub log: Vec<String>,
    pub pending: Vec<FfiPendingAction>,
}

/// Never lets the reported fraction go backwards (the director restarts its
/// own scale after the FFI's analysis step), so progress rings do not jump.
fn monotonic(inner: Progress) -> Progress {
    let max = Mutex::new(0.0f32);
    Arc::new(move |mut u: ProgressUpdate| {
        let mut m = max.lock().unwrap_or_else(|p| p.into_inner());
        u.fraction = u.fraction.max(*m);
        *m = u.fraction;
        drop(m);
        inner(u)
    })
}

/// Motion preset names accepted by [`ProjectHandle::set_clip_motion_preset`].
#[uniffi::export]
pub fn motion_presets() -> Vec<String> {
    premiere_ai::MOTION_PRESETS.iter().map(|s| s.to_string()).collect()
}

#[uniffi::export]
impl ProjectHandle {
    /// Drafts the whole timeline from the media bin and the brief with the
    /// AI director, replacing the current video and music tracks.
    ///
    /// Progress stages: `analyze`, `decide`, `plan`, `assemble` (see the
    /// director). Cancelling returns `FfiError::Cancelled` and leaves the
    /// project untouched.
    pub fn ai_draft(
        &self,
        config: FfiConfig,
        target_duration_ms: Option<u64>,
        listener: Arc<dyn ProgressListener>,
        cancel: Arc<CancelHandle>,
    ) -> FfiResult<FfiDraftResult> {
        let progress = monotonic(progress_from_listener(listener));
        let cancel = cancel.token();
        let config = config.to_app_config();
        let mut project = self.snapshot();
        let mut notes = Vec::new();

        progress(ProgressUpdate::new(
            0.01,
            "analyze",
            format!("Analyzing {} media file(s)", project.assets.len()),
        ));
        for asset in &mut project.assets {
            cancel.check()?;
            if asset.kind == MediaKind::Image && asset.width.is_none() {
                // Still images are probed in Rust; video / audio metadata comes from the platform.
                let _ = premiere_engine::probe_asset(asset);
            }
        }
        let beats_ms = project
            .assets
            .iter()
            .find(|a| a.kind == MediaKind::Audio)
            .map(|a| match premiere_engine::detect_beats(&a.path) {
                Ok(beats) => beats,
                Err(e) => {
                    log::info!("beat detection unavailable: {e}");
                    notes.push("Beat sync unavailable on this device: cuts are not snapped to the music".into());
                    Vec::new()
                }
            })
            .unwrap_or_default();

        let llm = premiere_ai::optional_client_from_config(&config.llm);
        if llm.is_none() {
            progress(ProgressUpdate::new(
                0.05,
                "analyze",
                "No LLM API key configured: using the built-in planner",
            ));
        }
        let director = Director::new(llm, premiere_ai::decision_provider_from_config(&config));
        let opts = DraftOptions {
            target_duration_ms,
            beats_ms,
            ..Default::default()
        };
        let outcome = director.draft(&project, &opts, progress.clone(), cancel.clone())?;
        cancel.check()?;

        let result = self.with_project(|p| {
            for analyzed in &project.assets {
                if let Some(a) = p.assets.iter_mut().find(|a| a.id == analyzed.id) {
                    *a = analyzed.clone();
                }
            }
            // Drop clips whose asset was removed while the director ran.
            let mut timeline = outcome.timeline;
            timeline.clips.retain(|c| p.asset(&c.asset_id).is_some());
            timeline.music.retain(|m| p.asset(&m.asset_id).is_some());
            p.timeline = timeline;
            FfiDraftResult {
                clip_count: p.timeline.clips.len() as u32,
                duration_ms: p.timeline.duration_ms(),
                decisions: outcome
                    .decisions
                    .iter()
                    .map(|d| FfiDecision {
                        option_id: d.option_id.clone(),
                        rationale: d.rationale.clone(),
                        decided_by: d.decided_by.clone(),
                        confidence: d.confidence,
                    })
                    .collect(),
                notes: notes.into_iter().chain(outcome.notes).collect(),
            }
        });
        progress(ProgressUpdate::new(1.0, "done", "Draft ready"));
        Ok(result)
    }

    /// Interprets a prompt-bar instruction ("make it black and white",
    /// "shorter clips", "add a crossfade") and applies it. Uses the LLM when
    /// a key is configured, a keyword interpreter otherwise.
    pub fn run_prompt(&self, config: FfiConfig, selected_clip_id: Option<String>, text: String) -> FfiResult<FfiPromptResult> {
        let config = config.to_app_config();
        let project = self.snapshot();
        let llm = premiere_ai::optional_client_from_config(&config.llm);
        let ops = premiere_ai::interpret_command(llm.as_deref(), &project, selected_clip_id.as_deref(), &text)?;
        let pending: Vec<FfiPendingAction> = premiere_ai::pending_actions(&ops)
            .into_iter()
            .filter_map(|op| match op {
                EditOp::GenerateOverlay { clip_id, prompt } => Some(FfiPendingAction::GenerateOverlay {
                    clip_id: clip_id.clone(),
                    prompt: prompt.clone(),
                }),
                EditOp::Redraft { brief } => Some(FfiPendingAction::Redraft { brief: brief.clone() }),
                _ => None,
            })
            .collect();
        let log = self.with_project(|p| {
            let log = premiere_ai::apply_ops(p, &ops);
            for action in &pending {
                if let FfiPendingAction::Redraft { brief } = action {
                    p.brief = brief.clone();
                }
            }
            log
        });
        Ok(FfiPromptResult { log, pending })
    }

    /// Generates a transparent-background image for `prompt` (OpenAI image
    /// API; needs an OpenAI key), saves it in `dest_dir` and layers it over
    /// the clip. Returns the new asset id.
    pub fn generate_overlay(&self, config: FfiConfig, clip_id: String, prompt: String, dest_dir: String) -> FfiResult<String> {
        if self.with_project(|p| !p.timeline.clips.iter().any(|c| c.id == clip_id)) {
            return Err(FfiError::NotFound(format!("clip {clip_id}")));
        }
        let config = config.to_app_config();
        let dest = Path::new(&dest_dir);
        std::fs::create_dir_all(dest).map_err(premiere_core::Error::from)?;
        let asset = premiere_ai::generate_transparent_image(&config.llm, &prompt, premiere_ai::ImageSize::Auto, dest)?;
        self.with_project(|p| {
            let asset_id = p.add_asset(asset);
            match p.timeline.clips.iter_mut().find(|c| c.id == clip_id) {
                Some(clip) => {
                    clip.overlays.push(OverlayLayer {
                        id: premiere_core::new_id(),
                        asset_id: asset_id.clone(),
                        motion: Default::default(),
                    });
                    Ok(asset_id)
                }
                None => Err(FfiError::NotFound(format!("clip {clip_id} (removed while generating)"))),
            }
        })
    }
}
