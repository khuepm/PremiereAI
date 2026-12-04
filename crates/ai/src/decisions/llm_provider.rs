//! Decisions answered by the configured LLM.

use super::validate_decision;
use crate::llm::{LlmClient, LlmRequest, complete_json};
use premiere_core::{Decision, DecisionProvider, DecisionRequest, Result};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

pub struct LlmDecisionProvider {
    client: Arc<dyn LlmClient>,
}

#[derive(Deserialize)]
struct Answer {
    option_id: String,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    confidence: f32,
}

impl LlmDecisionProvider {
    pub fn new(client: Arc<dyn LlmClient>) -> Self {
        Self { client }
    }
}

impl DecisionProvider for LlmDecisionProvider {
    fn id(&self) -> &'static str {
        "llm"
    }

    fn decide(&self, request: &DecisionRequest) -> Result<Decision> {
        let options: Vec<_> = request
            .options
            .iter()
            .map(|o| json!({"id": o.id, "label": o.label, "description": o.description}))
            .collect();
        let user = format!(
            "Question: {}\nTopic: {}\nOptions: {}\nContext: {}\n\nPick exactly one option and answer with JSON {{\"option_id\": <one of the option ids>, \"rationale\": <one sentence>, \"confidence\": <0..1>}}.",
            request.question,
            request.topic,
            serde_json::Value::Array(options),
            request.context
        );
        let req = LlmRequest::new(
            "You are the decision maker of a video editing assistant. You choose the single best option for the user's video. Answer only with the requested JSON.",
            user,
        )
        .with_schema(json!({"type":"object","required":["option_id"],"properties":{
            "option_id":{"type":"string","enum": request.options.iter().map(|o| o.id.clone()).collect::<Vec<_>>()},
            "rationale":{"type":"string"},"confidence":{"type":"number"}}}))
        .with_temperature(0.2)
        .with_max_tokens(400);
        let a: Answer = complete_json(self.client.as_ref(), &req)?;
        let d = Decision {
            request_id: request.id.clone(),
            option_id: a.option_id,
            rationale: a.rationale,
            confidence: a.confidence.clamp(0.0, 1.0),
            decided_by: self.id().into(),
        };
        validate_decision(request, &d)?;
        Ok(d)
    }
}
