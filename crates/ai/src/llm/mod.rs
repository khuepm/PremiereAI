//! Blocking LLM clients (Anthropic Claude, OpenAI ChatGPT) behind one trait.

mod anthropic;
mod json;
mod openai;

pub use anthropic::AnthropicClient;
pub use json::{extract_json, validate_against_schema};
pub use openai::OpenAiClient;

pub(crate) fn openai_default_base_url() -> &'static str {
    openai::DEFAULT_BASE_URL
}

use premiere_core::{Error, LlmConfig, LlmProviderKind, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// An image attached to a request (already encoded, e.g. JPEG bytes).
#[derive(Debug, Clone, PartialEq)]
pub struct ImageInput {
    /// MIME type, e.g. `image/jpeg`.
    pub media_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LlmRequest {
    pub system: String,
    pub user_text: String,
    pub images: Vec<ImageInput>,
    /// When set the reply must be a single JSON object matching this schema.
    pub json_schema: Option<Value>,
    pub max_tokens: u32,
    pub temperature: f32,
}

impl Default for LlmRequest {
    fn default() -> Self {
        Self {
            system: String::new(),
            user_text: String::new(),
            images: Vec::new(),
            json_schema: None,
            max_tokens: 4096,
            temperature: 0.5,
        }
    }
}

impl LlmRequest {
    pub fn new(system: impl Into<String>, user_text: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            user_text: user_text.into(),
            ..Default::default()
        }
    }
    pub fn with_schema(mut self, schema: Value) -> Self {
        self.json_schema = Some(schema);
        self
    }
    pub fn with_image(mut self, image: ImageInput) -> Self {
        self.images.push(image);
        self
    }
    pub fn with_temperature(mut self, t: f32) -> Self {
        self.temperature = t;
        self
    }
    pub fn with_max_tokens(mut self, n: u32) -> Self {
        self.max_tokens = n;
        self
    }
}

pub trait LlmClient: Send + Sync {
    /// Blocking completion. With `json_schema` set the returned string is a
    /// validated, compact JSON document.
    fn complete(&self, req: &LlmRequest) -> Result<String>;
    /// Short provider name for logs/UI (`"anthropic"`, `"openai"`).
    fn name(&self) -> &'static str {
        "llm"
    }
}

/// Builds the client selected by `cfg.provider`. `Error::NotConfigured` when
/// the corresponding API key is empty.
pub fn client_from_config(cfg: &LlmConfig) -> Result<Box<dyn LlmClient>> {
    match cfg.provider {
        LlmProviderKind::Anthropic => {
            if cfg.anthropic_api_key.trim().is_empty() {
                return Err(Error::NotConfigured("Anthropic API key is missing".into()));
            }
            Ok(Box::new(AnthropicClient::new(&cfg.anthropic_api_key, &cfg.anthropic_model)))
        }
        LlmProviderKind::OpenAi => {
            if cfg.openai_api_key.trim().is_empty() {
                return Err(Error::NotConfigured("OpenAI API key is missing".into()));
            }
            Ok(Box::new(OpenAiClient::new(&cfg.openai_api_key, &cfg.openai_model)))
        }
    }
}

/// Like [`client_from_config`] but returns `None` instead of an error when no
/// key is configured (the offline code paths then take over).
pub fn optional_client_from_config(cfg: &LlmConfig) -> Option<Box<dyn LlmClient>> {
    client_from_config(cfg).ok()
}

/// Shared "strict JSON" logic: sends `req`, extracts and validates the JSON
/// object, and retries once feeding the parse error back to the model.
pub(crate) fn complete_with_json_repair(req: &LlmRequest, send: &dyn Fn(&LlmRequest) -> Result<String>) -> Result<String> {
    let Some(schema) = &req.json_schema else {
        return send(req);
    };
    let check = |text: &str| -> std::result::Result<Value, String> {
        let v = extract_json(text).map_err(|e| e.to_string())?;
        validate_against_schema(schema, &v)?;
        Ok(v)
    };
    let first = send(req)?;
    match check(&first) {
        Ok(v) => Ok(v.to_string()),
        Err(problem) => {
            let mut retry = req.clone();
            retry.user_text = format!(
                "{}\n\nYour previous reply could not be used.\nPrevious reply:\n{}\n\nProblem: {}\nReply again with ONLY the corrected JSON object, no prose, no code fences.",
                req.user_text,
                first.chars().take(4000).collect::<String>(),
                problem
            );
            let second = send(&retry)?;
            check(&second)
                .map(|v| v.to_string())
                .map_err(|e| Error::Invalid(format!("model did not return valid JSON after retry: {e}")))
        }
    }
}

/// Requests JSON and deserializes it into `T`, with one repair retry that
/// feeds the deserialization error back to the model.
pub fn complete_json<T: DeserializeOwned>(client: &dyn LlmClient, req: &LlmRequest) -> Result<T> {
    let mut req = req.clone();
    if req.json_schema.is_none() {
        req.json_schema = Some(serde_json::json!({"type": "object"}));
    }
    let text = client.complete(&req)?;
    match serde_json::from_str::<T>(&text) {
        Ok(v) => Ok(v),
        Err(e) => {
            let mut retry = req.clone();
            retry.user_text = format!(
                "{}\n\nYour previous JSON:\n{}\n\nIt does not match the required structure: {e}\nReply with ONLY the corrected JSON object.",
                req.user_text,
                text.chars().take(4000).collect::<String>()
            );
            let text2 = client.complete(&retry)?;
            serde_json::from_str::<T>(&text2).map_err(|e| Error::Invalid(format!("model JSON does not match expected structure: {e}")))
        }
    }
}

/// System-prompt suffix used when the provider has no native JSON mode.
pub(crate) fn json_instruction(schema: &Value) -> String {
    format!(
        "\n\nOUTPUT FORMAT: reply with exactly one JSON object and nothing else (no prose, no markdown fences). It must conform to this JSON schema:\n{}",
        schema
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_keys_are_not_configured() {
        let mut cfg = LlmConfig::default();
        assert!(matches!(client_from_config(&cfg), Err(Error::NotConfigured(_))));
        cfg.provider = LlmProviderKind::OpenAi;
        assert!(matches!(client_from_config(&cfg), Err(Error::NotConfigured(_))));
        cfg.openai_api_key = "sk-test".into();
        assert_eq!(client_from_config(&cfg).unwrap().name(), "openai");
        cfg.provider = LlmProviderKind::Anthropic;
        cfg.anthropic_api_key = "k".into();
        assert_eq!(client_from_config(&cfg).unwrap().name(), "anthropic");
    }
}
