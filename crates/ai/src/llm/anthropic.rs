//! Anthropic Messages API client.

use super::{LlmClient, LlmRequest, complete_with_json_repair, json_instruction};
use crate::http::{self, HttpOptions};
use base64::Engine;
use premiere_core::{Error, Result};
use serde_json::{Value, json};

pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2023-06-01";

#[derive(Clone)]
pub struct AnthropicClient {
    pub base_url: String,
    pub model: String,
    api_key: String,
    pub http: HttpOptions,
}

impl std::fmt::Debug for AnthropicClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicClient")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

impl AnthropicClient {
    /// Base URL comes from `ANTHROPIC_BASE_URL` when set.
    pub fn new(api_key: &str, model: &str) -> Self {
        let base = std::env::var("ANTHROPIC_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.into());
        Self {
            base_url: http::trim_base(&base),
            model: model.into(),
            api_key: api_key.trim().into(),
            http: HttpOptions::default(),
        }
    }

    pub fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = http::trim_base(url);
        self
    }

    pub fn with_http_options(mut self, opts: HttpOptions) -> Self {
        self.http = opts;
        self
    }

    fn build_body(&self, req: &LlmRequest) -> Value {
        let mut content: Vec<Value> = req
            .images
            .iter()
            .map(|img| {
                json!({
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": img.media_type,
                        "data": base64::engine::general_purpose::STANDARD.encode(&img.bytes),
                    }
                })
            })
            .collect();
        content.push(json!({"type": "text", "text": req.user_text}));
        let mut system = req.system.clone();
        if let Some(schema) = &req.json_schema {
            system.push_str(&json_instruction(schema));
        }
        let mut body = json!({
            "model": self.model,
            "max_tokens": req.max_tokens,
            "temperature": req.temperature.clamp(0.0, 1.0),
            "messages": [{"role": "user", "content": content}],
        });
        if !system.is_empty() {
            body["system"] = Value::String(system);
        }
        body
    }

    fn send_once(&self, req: &LlmRequest) -> Result<String> {
        if self.api_key.is_empty() {
            return Err(Error::NotConfigured("Anthropic API key is missing".into()));
        }
        let url = format!("{}/v1/messages", self.base_url);
        let headers = [
            ("x-api-key", self.api_key.clone()),
            ("anthropic-version", API_VERSION.to_string()),
            ("content-type", "application/json".to_string()),
        ];
        let agent = http::agent(&self.http);
        let resp = http::post_json(&agent, &self.http, "anthropic", &url, &headers, &self.build_body(req))?;
        let text: String = resp["content"]
            .as_array()
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        if text.is_empty() {
            return Err(Error::Network("anthropic: response contained no text".into()));
        }
        Ok(text)
    }
}

impl LlmClient for AnthropicClient {
    fn complete(&self, req: &LlmRequest) -> Result<String> {
        complete_with_json_repair(req, &|r| self.send_once(r))
    }
    fn name(&self) -> &'static str {
        "anthropic"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::ImageInput;
    use crate::testutil::{MockResponse, MockServer};
    use std::time::Duration;

    fn fast() -> HttpOptions {
        HttpOptions {
            timeout: Duration::from_secs(5),
            max_retries: 2,
            backoff: Duration::from_millis(5),
        }
    }

    fn reply(text: &str) -> MockResponse {
        MockResponse::json(200, json!({"content":[{"type":"text","text":text}],"stop_reason":"end_turn"}))
    }

    #[test]
    fn request_shape_and_happy_path() {
        let srv = MockServer::start(|_, _| reply("{\"ok\":true}"));
        let c = AnthropicClient::new("sk-ant-secret", "claude-test")
            .with_base_url(&srv.url)
            .with_http_options(fast());
        let req = LlmRequest::new("sys", "hello")
            .with_image(ImageInput {
                media_type: "image/jpeg".into(),
                bytes: vec![1, 2, 3],
            })
            .with_schema(json!({"type":"object","required":["ok"]}));
        let out = c.complete(&req).unwrap();
        assert_eq!(out, "{\"ok\":true}");
        let r = &srv.recorded()[0];
        assert_eq!(r.method, "POST");
        assert_eq!(r.path, "/v1/messages");
        assert_eq!(r.header("x-api-key"), Some("sk-ant-secret"));
        assert_eq!(r.header("anthropic-version"), Some("2023-06-01"));
        let b = r.json();
        assert_eq!(b["model"], "claude-test");
        assert!(b["system"].as_str().unwrap().starts_with("sys"));
        assert!(b["system"].as_str().unwrap().contains("JSON schema"));
        let content = &b["messages"][0]["content"];
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["source"]["type"], "base64");
        assert_eq!(content[0]["source"]["media_type"], "image/jpeg");
        assert_eq!(content[0]["source"]["data"], "AQID");
        assert_eq!(content[1]["text"], "hello");
    }

    #[test]
    fn malformed_json_is_repaired_with_one_retry() {
        let srv = MockServer::start(|_, i| {
            if i == 0 {
                reply("Sorry, here: {\"ok\": ")
            } else {
                reply("```json\n{\"ok\": 1}\n```")
            }
        });
        let c = AnthropicClient::new("k", "m").with_base_url(&srv.url).with_http_options(fast());
        let req = LlmRequest::new("", "q").with_schema(json!({"type":"object","required":["ok"]}));
        assert_eq!(c.complete(&req).unwrap(), "{\"ok\":1}");
        let reqs = srv.recorded();
        assert_eq!(reqs.len(), 2);
        let second = reqs[1].json()["messages"][0]["content"][0]["text"].as_str().unwrap().to_string();
        assert!(second.contains("Problem:"), "{second}");
    }

    #[test]
    fn unrepairable_json_errors() {
        let srv = MockServer::start(|_, _| reply("nope"));
        let c = AnthropicClient::new("k", "m").with_base_url(&srv.url).with_http_options(fast());
        let req = LlmRequest::new("", "q").with_schema(json!({"type":"object"}));
        assert!(matches!(c.complete(&req), Err(Error::Invalid(_))));
        assert_eq!(srv.recorded().len(), 2);
    }

    #[test]
    fn unauthorized_maps_to_auth_without_retry() {
        let srv = MockServer::start(|_, _| MockResponse::text(401, "{\"error\":\"bad key\"}"));
        let c = AnthropicClient::new("k", "m").with_base_url(&srv.url).with_http_options(fast());
        assert!(matches!(c.complete(&LlmRequest::new("", "q")), Err(Error::Auth(_))));
        assert_eq!(srv.recorded().len(), 1);
    }

    #[test]
    fn rate_limit_is_retried() {
        let srv = MockServer::start(|_, i| {
            if i < 2 {
                MockResponse::text(429, "slow down")
            } else {
                reply("fine")
            }
        });
        let c = AnthropicClient::new("k", "m").with_base_url(&srv.url).with_http_options(fast());
        assert_eq!(c.complete(&LlmRequest::new("", "q")).unwrap(), "fine");
        assert_eq!(srv.recorded().len(), 3);
    }

    #[test]
    fn debug_does_not_leak_key() {
        let c = AnthropicClient::new("sk-ant-secret", "m");
        assert!(!format!("{c:?}").contains("secret"));
    }
}
