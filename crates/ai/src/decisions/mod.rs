//! Decision providers: Jev (external HTTP service), an LLM, and a local
//! heuristic, chained by [`FallbackDecisionProvider`].

mod fallback;
mod heuristic;
pub(crate) use heuristic::opening_score;
mod jev;
mod llm_provider;

pub use fallback::FallbackDecisionProvider;
pub use heuristic::HeuristicDecisionProvider;
pub use jev::{JevDecisionProvider, wire as jev_wire};
pub use llm_provider::LlmDecisionProvider;

use premiere_core::{AppConfig, Decision, DecisionOption, DecisionProvider, DecisionRequest, Error, Result};
use std::sync::Arc;

/// Decision topics the AI director asks about. See `docs/jev-protocol.md`.
pub mod topics {
    pub const PACING: &str = "pacing";
    pub const OPENING_SHOT: &str = "opening_shot";
    pub const TRANSITION_STYLE: &str = "transition_style";
    pub const MUSIC_SYNC: &str = "music_sync";
    pub const AI_ASSETS: &str = "ai_assets";
}

pub fn option(id: &str, label: &str, description: &str) -> DecisionOption {
    DecisionOption {
        id: id.into(),
        label: label.into(),
        description: description.into(),
    }
}

/// Checks that `d.option_id` is one of the request's options.
pub(crate) fn validate_decision(req: &DecisionRequest, d: &Decision) -> Result<()> {
    if req.options.iter().any(|o| o.id == d.option_id) {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "decision `{}` is not an option of request `{}` ({})",
            d.option_id, req.id, req.topic
        )))
    }
}

/// Builds the provider chain for the user's configuration:
/// Jev (when enabled) -> LLM (when a key is configured) -> heuristic.
/// The result never fails for a well-formed request.
pub fn decision_provider_from_config(cfg: &AppConfig) -> Arc<dyn DecisionProvider> {
    let mut chain: Vec<Arc<dyn DecisionProvider>> = Vec::new();
    if cfg.jev.enabled && !cfg.jev.endpoint.trim().is_empty() {
        match JevDecisionProvider::new(&cfg.jev) {
            Ok(j) => chain.push(Arc::new(j)),
            Err(e) => log::warn!("Jev disabled: {e}"),
        }
    }
    if let Ok(client) = crate::llm::client_from_config(&cfg.llm) {
        chain.push(Arc::new(LlmDecisionProvider::new(Arc::from(client))));
    }
    Arc::new(FallbackDecisionProvider::new(chain))
}
