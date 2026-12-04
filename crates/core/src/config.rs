//! User level configuration (API keys, connections, preferences).
//!
//! Stored as JSON in the platform config directory with owner-only
//! permissions. Secrets should move to the OS keychain later; the struct is
//! the single place that knows where they live.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmProviderKind {
    #[default]
    Anthropic,
    OpenAi,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    /// Provider used for text reasoning (edit plans, motion specs).
    pub provider: LlmProviderKind,
    pub anthropic_api_key: String,
    pub anthropic_model: String,
    pub openai_api_key: String,
    pub openai_model: String,
    /// Image model used for transparent-background generation.
    pub openai_image_model: String,
    /// 0.0 = strictly follow the brief, 1.0 = maximum creative freedom.
    pub creativity: f32,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: LlmProviderKind::default(),
            anthropic_api_key: String::new(),
            anthropic_model: "claude-sonnet-5-5".into(),
            openai_api_key: String::new(),
            openai_model: "gpt-5".into(),
            openai_image_model: "gpt-image-1".into(),
            creativity: 0.5,
        }
    }
}

/// Connection to Jev, the external decision service.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JevConfig {
    pub enabled: bool,
    /// Base URL, e.g. `https://jev.example.com`.
    pub endpoint: String,
    pub api_token: String,
    /// Request timeout; falls back to the local heuristic afterwards.
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GoogleConfig {
    /// OAuth 2.0 "Desktop app" client.
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub account_email: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderConfig {
    /// Use hardware encoders (VideoToolbox on macOS, NVENC/VAAPI elsewhere) when present.
    pub hardware_acceleration: bool,
    /// Render the preview at this fraction of the output resolution.
    pub preview_scale: f32,
    /// 0 = automatic (number of cores).
    pub worker_threads: u32,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            hardware_acceleration: true,
            preview_scale: 0.5,
            worker_threads: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub llm: LlmConfig,
    pub jev: JevConfig,
    pub google: GoogleConfig,
    pub render: RenderConfig,
}

impl AppConfig {
    /// `<config dir>/PremiereAI`
    pub fn dir() -> PathBuf {
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("PremiereAI")
    }

    pub fn path() -> PathBuf {
        Self::dir().join("config.json")
    }

    /// Directory for downloaded / generated media and caches.
    pub fn data_dir() -> PathBuf {
        dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("PremiereAI")
    }

    /// Loads the config, returning defaults when the file is missing or unreadable.
    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &std::path::Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> crate::Result<()> {
        self.save_to(&Self::path())
    }

    pub fn save_to(&self, path: &std::path::Path) -> crate::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_partial_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.json");
        let mut c = AppConfig::default();
        c.jev.endpoint = "https://jev.local".into();
        c.save_to(&path).unwrap();
        assert_eq!(AppConfig::load_from(&path), c);
        std::fs::write(&path, br#"{"llm":{"provider":"open_ai"}}"#).unwrap();
        assert_eq!(AppConfig::load_from(&path).llm.provider, LlmProviderKind::OpenAi);
    }
}
