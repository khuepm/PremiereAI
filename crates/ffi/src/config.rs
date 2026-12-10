//! User configuration (LLM provider, API keys, Jev) for the mobile apps.
//!
//! The apps keep the same `AppConfig` JSON file as the desktop app, at a path
//! they choose inside their sandbox (Application Support on iOS, `filesDir` on
//! Android). The file is written with owner-only permissions. Secrets never
//! appear in `Debug` output or logs.

use crate::error::FfiResult;
use premiere_core::{AppConfig, JevConfig, LlmConfig, LlmProviderKind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiLlmProvider {
    Anthropic,
    OpenAi,
}

impl From<LlmProviderKind> for FfiLlmProvider {
    fn from(k: LlmProviderKind) -> Self {
        match k {
            LlmProviderKind::Anthropic => Self::Anthropic,
            LlmProviderKind::OpenAi => Self::OpenAi,
        }
    }
}

impl From<FfiLlmProvider> for LlmProviderKind {
    fn from(k: FfiLlmProvider) -> Self {
        match k {
            FfiLlmProvider::Anthropic => Self::Anthropic,
            FfiLlmProvider::OpenAi => Self::OpenAi,
        }
    }
}

/// The settings the mobile Settings screen edits. Fields the mobile apps do
/// not show (Google OAuth, render options) are preserved on save.
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct FfiConfig {
    pub provider: FfiLlmProvider,
    pub anthropic_api_key: String,
    pub anthropic_model: String,
    pub openai_api_key: String,
    pub openai_model: String,
    pub openai_image_model: String,
    /// 0.0 = follow the brief strictly, 1.0 = maximum creative freedom.
    pub creativity: f32,
    pub jev_enabled: bool,
    pub jev_endpoint: String,
    pub jev_api_token: String,
    pub jev_timeout_secs: u64,
}

fn redact(s: &str) -> &'static str {
    if s.is_empty() { "<empty>" } else { "<redacted>" }
}

impl std::fmt::Debug for FfiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FfiConfig")
            .field("provider", &self.provider)
            .field("anthropic_api_key", &redact(&self.anthropic_api_key))
            .field("anthropic_model", &self.anthropic_model)
            .field("openai_api_key", &redact(&self.openai_api_key))
            .field("openai_model", &self.openai_model)
            .field("openai_image_model", &self.openai_image_model)
            .field("creativity", &self.creativity)
            .field("jev_enabled", &self.jev_enabled)
            .field("jev_endpoint", &self.jev_endpoint)
            .field("jev_api_token", &redact(&self.jev_api_token))
            .field("jev_timeout_secs", &self.jev_timeout_secs)
            .finish()
    }
}

impl From<&AppConfig> for FfiConfig {
    fn from(c: &AppConfig) -> Self {
        Self {
            provider: c.llm.provider.into(),
            anthropic_api_key: c.llm.anthropic_api_key.clone(),
            anthropic_model: c.llm.anthropic_model.clone(),
            openai_api_key: c.llm.openai_api_key.clone(),
            openai_model: c.llm.openai_model.clone(),
            openai_image_model: c.llm.openai_image_model.clone(),
            creativity: c.llm.creativity,
            jev_enabled: c.jev.enabled,
            jev_endpoint: c.jev.endpoint.clone(),
            jev_api_token: c.jev.api_token.clone(),
            jev_timeout_secs: c.jev.timeout_secs,
        }
    }
}

impl FfiConfig {
    /// Writes these fields into `base`, keeping everything the record does not carry.
    pub(crate) fn apply_to(&self, base: &mut AppConfig) {
        base.llm = LlmConfig {
            provider: self.provider.into(),
            anthropic_api_key: self.anthropic_api_key.trim().to_string(),
            anthropic_model: self.anthropic_model.trim().to_string(),
            openai_api_key: self.openai_api_key.trim().to_string(),
            openai_model: self.openai_model.trim().to_string(),
            openai_image_model: self.openai_image_model.trim().to_string(),
            creativity: if self.creativity.is_finite() {
                self.creativity.clamp(0.0, 1.0)
            } else {
                LlmConfig::default().creativity
            },
        };
        base.jev = JevConfig {
            enabled: self.jev_enabled,
            endpoint: self.jev_endpoint.trim().to_string(),
            api_token: self.jev_api_token.trim().to_string(),
            timeout_secs: self.jev_timeout_secs,
        };
    }

    /// A full `AppConfig` for the AI calls (defaults for the rest).
    pub(crate) fn to_app_config(&self) -> AppConfig {
        let mut c = AppConfig::default();
        self.apply_to(&mut c);
        c
    }
}

/// Default settings (no keys, default models).
#[uniffi::export]
pub fn default_config() -> FfiConfig {
    FfiConfig::from(&AppConfig::default())
}

/// The configuration file of the app. Load once at start-up, keep the
/// object, and call [`ConfigStore::set`] from the Settings screen.
#[derive(uniffi::Object)]
pub struct ConfigStore {
    path: PathBuf,
    config: Mutex<AppConfig>,
}

impl ConfigStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, AppConfig> {
        self.config.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[uniffi::export]
impl ConfigStore {
    /// Opens (or, on first save, creates) the config file at `path`. A
    /// missing or unreadable file yields the defaults.
    #[uniffi::constructor]
    pub fn open(path: String) -> Arc<Self> {
        let path = PathBuf::from(path);
        let config = AppConfig::load_from(&path);
        Arc::new(Self {
            path,
            config: Mutex::new(config),
        })
    }

    pub fn path(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    pub fn get(&self) -> FfiConfig {
        FfiConfig::from(&*self.lock())
    }

    /// Validates, stores and saves `config` (owner-only file permissions).
    pub fn set(&self, config: FfiConfig) -> FfiResult<()> {
        let endpoint = config.jev_endpoint.trim();
        if config.jev_enabled && !(endpoint.starts_with("https://") || endpoint.starts_with("http://")) {
            return Err(crate::FfiError::Invalid("the Jev URL must start with https:// or http://".into()));
        }
        let mut next = self.lock().clone();
        config.apply_to(&mut next);
        next.save_to(&self.path)?;
        *self.lock() = next;
        Ok(())
    }

    /// True when the selected provider has an API key (AI features use the
    /// built-in offline planner otherwise).
    pub fn has_llm_key(&self) -> bool {
        premiere_ai::client_from_config(&self.lock().llm).is_ok()
    }
}
