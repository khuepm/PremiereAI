//! PremiereAI AI layer.
//!
//! * [`llm`]: blocking Claude / ChatGPT clients behind [`llm::LlmClient`].
//! * [`motion`]: LLM generated, sanitized Ken Burns style [`premiere_core::MotionSpec`]s.
//! * [`images`]: transparent-background image generation and SVG overlays.
//! * [`decisions`]: the Jev connector, heuristic and LLM decision providers.
//! * [`director`]: the AI director that drafts a whole timeline.
//! * [`commands`]: prompt-bar command interpreter and [`commands::EditOp`] application.
//!
//! Everything is blocking; run it on a background executor.

pub mod commands;
pub mod decisions;
pub mod director;
pub mod http;
pub mod images;
pub mod llm;
pub mod motion;

#[cfg(test)]
pub(crate) mod testutil;

pub use commands::{EditOp, apply_ops, interpret_command, pending_actions};
pub use decisions::{
    FallbackDecisionProvider, HeuristicDecisionProvider, JevDecisionProvider, LlmDecisionProvider, decision_provider_from_config,
};
pub use director::{Director, DraftOptions, DraftOutcome, EditPlan, MOTION_PRESETS, motion_preset};
pub use images::{ImageSize, generate_svg_overlay, generate_transparent_image};
pub use llm::{
    AnthropicClient, ImageInput, LlmClient, LlmRequest, OpenAiClient, client_from_config, complete_json, optional_client_from_config,
};
pub use motion::{generate_motion, sanitize_motion};
