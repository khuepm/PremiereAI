//! OpenAI Chat Completions client.

use super::{LlmClient, LlmRequest, complete_with_json_repair};
use crate::http::{self, HttpOptions};
use base64::Engine;
use premiere_core::{Error, Result};
use serde_json::{Value, json};

pub const DEFAULT_BASE_URL: &str = "https://api.openai.com";

#[derive(Clone)]
pub struct OpenAiClient {
    pub base_url: String,
    pub model: String,
    api_key: String,
    pub http: HttpOptions,
}

impl std::fmt::Debug for OpenAiClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiClient")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

/// Reasoning-family models reject a custom `temperature`.
fn accepts_temperature(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    !(m.starts_with("gpt-5") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4"))
}

impl OpenAiClient {
    /// Base URL comes from `OPENAI_BASE_URL` when set.
    pub fn new(api_key: &str, model: &str) -> Self {
        let base = std::env::var("OPENAI_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.into());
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
        let mut content = vec![json!({"type": "text", "text": req.user_text})];
        for img in &req.images {
            let data = base64::engine::general_purpose::STANDARD.encode(&img.bytes);
            content.push(json!({
                "type": "image_url",
                "image_url": {"url": format!("data:{};base64,{}", img.media_type, data)}
            }));
        }
        let mut messages = Vec::new();
        if !req.system.is_empty() {
            messages.push(json!({"role": "system", "content": req.system}));
        }
        messages.push(json!({"role": "user", "content": content}));
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "max_completion_tokens": req.max_tokens,
        });
        if accepts_temperature(&self.model) {
            body["temperature"] = json!(req.temperature.clamp(0.0, 2.0));
        }
        if let Some(schema) = &req.json_schema {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": {"name": "response", "schema": schema, "strict": false}
            });
        }
        body
    }

    fn send_once(&self, req: &LlmRequest) -> Result<String> {
        if self.api_key.is_empty() {
            return Err(Error::NotConfigured("OpenAI API key is missing".into()));
        }
        let url = format!("{}/v1/chat/completions", self.base_url);
        let headers = [
            ("Authorization", format!("Bearer {}", self.api_key)),
            ("Content-Type", "application/json".to_string()),
        ];
        let agent = http::agent(&self.http);
        let resp = http::post_json(&agent, &self.http, "openai", &url, &headers, &self.build_body(req))?;
        match resp["choices"][0]["message"]["content"].as_str() {
            Some(t) if !t.is_empty() => Ok(t.to_string()),
            _ => Err(Error::Network("openai: response contained no text".into())),
        }
    }
}

impl LlmClient for OpenAiClient {
    fn complete(&self, req: &LlmRequest) -> Result<String> {
        complete_with_json_repair(req, &|r| self.send_once(r))
    }
    fn name(&self) -> &'static str {
        "openai"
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
        MockResponse::json(200, json!({"choices":[{"message":{"role":"assistant","content":text}}]}))
    }

    #[test]
    fn request_shape_and_happy_path() {
        let srv = MockServer::start(|_, _| reply("{\"ok\":true}"));
        let c = OpenAiClient::new("sk-secret", "gpt-4o")
            .with_base_url(&srv.url)
            .with_http_options(fast());
        let schema = json!({"type":"object","required":["ok"]});
        let req = LlmRequest::new("sys", "hello")
            .with_image(ImageInput {
                media_type: "image/jpeg".into(),
                bytes: vec![1, 2, 3],
            })
            .with_schema(schema.clone());
        assert_eq!(c.complete(&req).unwrap(), "{\"ok\":true}");
        let r = &srv.recorded()[0];
        assert_eq!(r.path, "/v1/chat/completions");
        assert_eq!(r.header("authorization"), Some("Bearer sk-secret"));
        let b = r.json();
        assert_eq!(b["model"], "gpt-4o");
        assert_eq!(b["messages"][0]["role"], "system");
        assert_eq!(b["messages"][1]["content"][0]["text"], "hello");
        assert_eq!(b["messages"][1]["content"][1]["image_url"]["url"], "data:image/jpeg;base64,AQID");
        assert_eq!(b["response_format"]["type"], "json_schema");
        assert_eq!(b["response_format"]["json_schema"]["schema"], schema);
        assert!(b.get("temperature").is_some());
    }

    #[test]
    fn gpt5_omits_temperature() {
        let c = OpenAiClient::new("k", "gpt-5");
        assert!(c.build_body(&LlmRequest::new("", "x")).get("temperature").is_none());
    }

    #[test]
    fn malformed_json_is_repaired() {
        let srv = MockServer::start(|_, i| if i == 0 { reply("{broken") } else { reply("{\"ok\":2}") });
        let c = OpenAiClient::new("k", "gpt-4o").with_base_url(&srv.url).with_http_options(fast());
        let req = LlmRequest::new("", "q").with_schema(json!({"type":"object","required":["ok"]}));
        assert_eq!(c.complete(&req).unwrap(), "{\"ok\":2}");
        assert_eq!(srv.recorded().len(), 2);
    }

    #[test]
    fn auth_and_retry() {
        let srv = MockServer::start(|_, _| MockResponse::text(403, "no"));
        let c = OpenAiClient::new("k", "m").with_base_url(&srv.url).with_http_options(fast());
        assert!(matches!(c.complete(&LlmRequest::new("", "q")), Err(Error::Auth(_))));

        let srv = MockServer::start(|_, i| if i == 0 { MockResponse::text(503, "x") } else { reply("hi") });
        let c = OpenAiClient::new("k", "m").with_base_url(&srv.url).with_http_options(fast());
        assert_eq!(c.complete(&LlmRequest::new("", "q")).unwrap(), "hi");
        assert_eq!(srv.recorded().len(), 2);
    }
}
