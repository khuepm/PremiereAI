//! Chain of decision providers that never fails for a well-formed request.

use super::{HeuristicDecisionProvider, validate_decision};
use premiere_core::{Decision, DecisionProvider, DecisionRequest, Result};
use std::sync::Arc;

/// Tries each provider in order (typically Jev -> LLM); a provider that
/// errors or answers with an unknown option is skipped. The local
/// [`HeuristicDecisionProvider`] is always appended as the last resort. The
/// returned decision's `decided_by` names the provider that answered.
pub struct FallbackDecisionProvider {
    chain: Vec<Arc<dyn DecisionProvider>>,
}

impl FallbackDecisionProvider {
    pub fn new(mut chain: Vec<Arc<dyn DecisionProvider>>) -> Self {
        if chain.last().map(|p| p.id()) != Some("heuristic") {
            chain.push(Arc::new(HeuristicDecisionProvider));
        }
        Self { chain }
    }
}

impl DecisionProvider for FallbackDecisionProvider {
    fn id(&self) -> &'static str {
        "fallback"
    }

    fn decide(&self, request: &DecisionRequest) -> Result<Decision> {
        let mut last_err = None;
        for p in &self.chain {
            match p.decide(request) {
                Ok(mut d) => {
                    if let Err(e) = validate_decision(request, &d) {
                        log::warn!("decision provider {} gave an invalid answer: {e}", p.id());
                        last_err = Some(e);
                        continue;
                    }
                    d.request_id = request.id.clone();
                    d.decided_by = p.id().into();
                    return Ok(d);
                }
                Err(e) => {
                    log::warn!("decision provider {} failed for `{}`: {e}", p.id(), request.topic);
                    last_err = Some(e);
                }
            }
        }
        // Only reachable for malformed requests (e.g. no options).
        Err(last_err.expect("chain is never empty"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decisions::option;
    use premiere_core::Error;

    struct Failing;
    impl DecisionProvider for Failing {
        fn id(&self) -> &'static str {
            "jev"
        }
        fn decide(&self, _: &DecisionRequest) -> Result<Decision> {
            Err(Error::Network("down".into()))
        }
    }
    struct Bogus;
    impl DecisionProvider for Bogus {
        fn id(&self) -> &'static str {
            "llm"
        }
        fn decide(&self, r: &DecisionRequest) -> Result<Decision> {
            Ok(Decision {
                request_id: r.id.clone(),
                option_id: "nope".into(),
                rationale: String::new(),
                confidence: 1.0,
                decided_by: "x".into(),
            })
        }
    }

    #[test]
    fn falls_through_to_heuristic_and_stamps() {
        let req = DecisionRequest {
            id: "q".into(),
            topic: "pacing".into(),
            question: "?".into(),
            options: vec![option("slow", "", ""), option("medium", "", ""), option("fast", "", "")],
            context: serde_json::json!({}),
        };
        let f = FallbackDecisionProvider::new(vec![Arc::new(Failing), Arc::new(Bogus)]);
        let d = f.decide(&req).unwrap();
        assert_eq!(d.decided_by, "heuristic");
        assert_eq!(d.request_id, "q");
        assert!(FallbackDecisionProvider::new(vec![]).decide(&req).is_ok());
    }
}
