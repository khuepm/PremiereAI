//! HTTP connector to Jev, the external decision service.
//!
//! The real Jev API is not known to us: the protocol in
//! `docs/jev-protocol.md` is our own proposal. Everything that knows the
//! wire format lives in the small [`wire`] module so adapting to the real
//! API means editing that module only.

use super::validate_decision;
use crate::http::{self, HttpOptions};
use premiere_core::{Decision, DecisionProvider, DecisionRequest, Error, JevConfig, Result};
use serde_json::Value;
use std::time::{Duration, Instant};

/// Wire format of the Jev protocol (URLs, request body, response parsing).
pub mod wire {
    use super::*;

    pub fn decisions_url(endpoint: &str) -> String {
        format!("{}/v1/decisions", http::trim_base(endpoint))
    }

    pub fn poll_url(endpoint: &str, id: &str) -> String {
        format!("{}/v1/decisions/{}", http::trim_base(endpoint), id)
    }

    pub fn request_body(req: &DecisionRequest) -> Result<Value> {
        Ok(serde_json::to_value(req)?)
    }

    /// Result of interpreting one response.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Reply {
        Decided(Decision),
        /// The decision is being made; poll `GET /v1/decisions/{id}`.
        Pending {
            id: String,
        },
    }

    /// Interprets a response body. Accepts the bare `Decision`, a
    /// `{"decision": {...}}` wrapper and the async `{"id", "status":"pending"}` form.
    pub fn parse_reply(http_status: u16, body: &Value, req: &DecisionRequest) -> Result<Reply> {
        let status = body.get("status").and_then(Value::as_str).map(str::to_ascii_lowercase);
        match status.as_deref() {
            Some("failed") | Some("error") | Some("rejected") | Some("cancelled") => {
                let msg = body
                    .get("error")
                    .or_else(|| body.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("decision failed");
                return Err(Error::Network(format!("jev: {msg}")));
            }
            Some("pending") | Some("queued") | Some("processing") | Some("running") => {
                let id = body
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::Invalid("jev: pending response without `id`".into()))?;
                return Ok(Reply::Pending { id: id.to_string() });
            }
            _ => {}
        }
        let inner = body.get("decision").filter(|d| d.is_object()).unwrap_or(body);
        if inner.get("option_id").is_none() {
            if http_status == 202
                && let Some(id) = body.get("id").and_then(Value::as_str)
            {
                return Ok(Reply::Pending { id: id.to_string() });
            }
            return Err(Error::Invalid("jev: response contains no `option_id`".into()));
        }
        let option_id = inner["option_id"]
            .as_str()
            .ok_or_else(|| Error::Invalid("jev: `option_id` is not a string".into()))?
            .to_string();
        let d = Decision {
            request_id: inner.get("request_id").and_then(Value::as_str).unwrap_or(&req.id).to_string(),
            option_id,
            rationale: inner.get("rationale").and_then(Value::as_str).unwrap_or("").to_string(),
            confidence: inner.get("confidence").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0) as f32,
            decided_by: "jev".into(),
        };
        Ok(Reply::Decided(d))
    }
}

pub struct JevDecisionProvider {
    pub endpoint: String,
    token: String,
    pub timeout: Duration,
    pub poll_interval: Duration,
}

impl JevDecisionProvider {
    pub fn new(cfg: &JevConfig) -> Result<Self> {
        if cfg.endpoint.trim().is_empty() {
            return Err(Error::NotConfigured("Jev endpoint is empty".into()));
        }
        Ok(Self {
            endpoint: http::trim_base(&cfg.endpoint),
            token: cfg.api_token.trim().into(),
            timeout: Duration::from_secs(if cfg.timeout_secs == 0 { 20 } else { cfg.timeout_secs }),
            poll_interval: Duration::from_millis(500),
        })
    }

    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }

    pub fn with_poll_interval(mut self, t: Duration) -> Self {
        self.poll_interval = t;
        self
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![
            ("Accept", "application/json".to_string()),
            ("Content-Type", "application/json".to_string()),
        ];
        if !self.token.is_empty() {
            h.push(("Authorization", format!("Bearer {}", self.token)));
        }
        h
    }

    fn call(&self, deadline: Instant, method: &str, url: &str, body: Option<&Value>) -> Result<(u16, Value)> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Network("jev: timed out".into()));
        }
        // No retries here: the fallback chain handles failures, and retrying
        // would eat into the decision timeout.
        let opts = HttpOptions {
            timeout: remaining,
            max_retries: 0,
            backoff: Duration::ZERO,
        };
        let agent = http::agent(&opts);
        let (status, text) = http::send(&agent, &opts, "jev", method, url, &self.headers(), body)?;
        let v: Value = serde_json::from_str(&text).map_err(|e| Error::Invalid(format!("jev: invalid JSON response: {e}")))?;
        Ok((status, v))
    }
}

impl DecisionProvider for JevDecisionProvider {
    fn id(&self) -> &'static str {
        "jev"
    }

    fn decide(&self, request: &DecisionRequest) -> Result<Decision> {
        let deadline = Instant::now() + self.timeout;
        let body = wire::request_body(request)?;
        let (status, v) = self.call(deadline, "POST", &wire::decisions_url(&self.endpoint), Some(&body))?;
        let mut reply = wire::parse_reply(status, &v, request)?;
        loop {
            match reply {
                wire::Reply::Decided(d) => {
                    validate_decision(request, &d)?;
                    return Ok(d);
                }
                wire::Reply::Pending { id } => {
                    if Instant::now() + self.poll_interval >= deadline {
                        return Err(Error::Network("jev: timed out waiting for the decision".into()));
                    }
                    std::thread::sleep(self.poll_interval);
                    let (status, v) = self.call(deadline, "GET", &wire::poll_url(&self.endpoint, &id), None)?;
                    reply = wire::parse_reply(status, &v, request)?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decisions::{FallbackDecisionProvider, option};
    use crate::testutil::{MockResponse, MockServer};
    use serde_json::json;
    use std::sync::Arc;

    fn request() -> DecisionRequest {
        DecisionRequest {
            id: "req-1".into(),
            topic: "pacing".into(),
            question: "How fast?".into(),
            options: vec![
                option("slow", "Slow", ""),
                option("medium", "Medium", ""),
                option("fast", "Fast", ""),
            ],
            context: json!({"brief": "a calm trip"}),
        }
    }

    fn provider(url: &str) -> JevDecisionProvider {
        JevDecisionProvider::new(&JevConfig {
            enabled: true,
            endpoint: url.into(),
            api_token: "tok".into(),
            timeout_secs: 5,
        })
        .unwrap()
        .with_poll_interval(Duration::from_millis(20))
    }

    #[test]
    fn valid_decision_and_request_shape() {
        let srv = MockServer::start(|_, _| {
            MockResponse::json(
                200,
                json!({"request_id":"req-1","option_id":"slow","rationale":"calm","confidence":0.9,"decided_by":"whoever"}),
            )
        });
        let d = provider(&srv.url).decide(&request()).unwrap();
        assert_eq!(
            (d.option_id.as_str(), d.decided_by.as_str(), d.rationale.as_str()),
            ("slow", "jev", "calm")
        );
        let r = &srv.recorded()[0];
        assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/v1/decisions"));
        assert_eq!(r.header("authorization"), Some("Bearer tok"));
        let b = r.json();
        assert_eq!(b["id"], "req-1");
        assert_eq!(b["topic"], "pacing");
        assert_eq!(b["options"][2]["id"], "fast");
    }

    #[test]
    fn wrapped_decision_is_accepted() {
        let srv = MockServer::start(|_, _| MockResponse::json(200, json!({"decision":{"option_id":"fast"}})));
        let d = provider(&srv.url).decide(&request()).unwrap();
        assert_eq!((d.option_id.as_str(), d.request_id.as_str()), ("fast", "req-1"));
    }

    #[test]
    fn unknown_option_falls_back() {
        let srv = MockServer::start(|_, _| MockResponse::json(200, json!({"option_id":"turbo"})));
        let p = provider(&srv.url);
        assert!(matches!(p.decide(&request()), Err(Error::Invalid(_))));
        let f = FallbackDecisionProvider::new(vec![Arc::new(p)]);
        let d = f.decide(&request()).unwrap();
        assert_eq!(d.decided_by, "heuristic");
    }

    #[test]
    fn timeout_falls_back() {
        let srv = MockServer::start(|_, _| MockResponse::json(200, json!({"option_id":"slow"})).delayed(Duration::from_millis(1500)));
        let p = provider(&srv.url).with_timeout(Duration::from_millis(300));
        let t = Instant::now();
        assert!(matches!(p.decide(&request()), Err(Error::Network(_))));
        assert!(t.elapsed() < Duration::from_millis(1400));
        let f = FallbackDecisionProvider::new(vec![Arc::new(p)]);
        assert_eq!(f.decide(&request()).unwrap().decided_by, "heuristic");
    }

    #[test]
    fn async_polling() {
        let srv = MockServer::start(|r, i| {
            if r.method == "POST" {
                MockResponse::json(202, json!({"id":"job-9","status":"pending"}))
            } else if i < 3 {
                MockResponse::json(200, json!({"id":"job-9","status":"pending"}))
            } else {
                MockResponse::json(
                    200,
                    json!({"id":"job-9","status":"decided","decision":{"option_id":"medium","confidence":0.6}}),
                )
            }
        });
        let d = provider(&srv.url).decide(&request()).unwrap();
        assert_eq!(d.option_id, "medium");
        let reqs = srv.recorded();
        assert_eq!(reqs[1].method, "GET");
        assert_eq!(reqs[1].path, "/v1/decisions/job-9");
        assert_eq!(reqs.len(), 4);
    }

    #[test]
    fn failed_job_is_an_error() {
        let srv = MockServer::start(|_, _| MockResponse::json(200, json!({"status":"failed","error":"nope"})));
        assert!(provider(&srv.url).decide(&request()).is_err());
    }

    #[test]
    fn requires_endpoint() {
        assert!(matches!(
            JevDecisionProvider::new(&JevConfig::default()),
            Err(Error::NotConfigured(_))
        ));
    }
}
