//! Contract for external decision makers ("Jev").
//!
//! While building a video the AI director reaches forks it should not
//! resolve alone (pacing, mood, which hero shot opens the video, whether to
//! spend money on a generated asset ...). Those are delegated to a
//! [`DecisionProvider`]. Jev is one implementation (HTTP, in `premiere-ai`);
//! a local heuristic and an "ask the user" provider are others.

use crate::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionRequest {
    /// Unique id so answers can be correlated / audited.
    pub id: String,
    /// Machine friendly topic, e.g. `"pacing"`, `"opening_shot"`, `"music_sync"`.
    pub topic: String,
    /// The question in natural language.
    pub question: String,
    pub options: Vec<DecisionOption>,
    /// Arbitrary structured context (project brief, asset summaries ...).
    #[serde(default)]
    pub context: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub request_id: String,
    /// Must be the `id` of one of the offered options.
    pub option_id: String,
    #[serde(default)]
    pub rationale: String,
    /// 0.0..=1.0
    #[serde(default)]
    pub confidence: f32,
    /// Which provider answered (`"jev"`, `"heuristic"`, `"user"`).
    #[serde(default)]
    pub decided_by: String,
}

pub trait DecisionProvider: Send + Sync {
    fn id(&self) -> &'static str;
    /// Blocking. Implementations must return an `option_id` that exists in the request.
    fn decide(&self, request: &DecisionRequest) -> Result<Decision>;
}
