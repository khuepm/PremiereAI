//! Google integrations: OAuth (desktop, PKCE), Drive and the Photos Picker API.

pub mod auth;
pub mod drive;
pub mod photos;

pub use auth::{GoogleAuth, OpenBrowser, pkce_challenge};
pub use drive::{DriveFolder, FolderPage, GoogleDriveSource};
pub use photos::{GooglePhotosSource, PickerSession};

/// Base URLs of every Google endpoint used. Override them to point tests (or
/// a proxy) at a local mock server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleEndpoints {
    /// Consent screen, opened in the user's browser.
    pub auth_url: String,
    /// OAuth 2.0 token endpoint (code exchange and refresh).
    pub token_url: String,
    /// Drive v3 base, without trailing slash.
    pub drive_base: String,
    /// Photos Picker API base, without trailing slash.
    pub photos_picker_base: String,
    /// OpenID Connect userinfo endpoint (account e-mail).
    pub userinfo_url: String,
}

impl Default for GoogleEndpoints {
    fn default() -> Self {
        Self {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            drive_base: "https://www.googleapis.com/drive/v3".into(),
            photos_picker_base: "https://photospicker.googleapis.com/v1".into(),
            userinfo_url: "https://openidconnect.googleapis.com/v1/userinfo".into(),
        }
    }
}

impl GoogleEndpoints {
    /// All endpoints on one host, with the paths used by the test mock:
    /// `/auth`, `/token`, `/drive/v3`, `/photos/v1`, `/userinfo`.
    pub fn with_base(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Self {
            auth_url: format!("{base}/auth"),
            token_url: format!("{base}/token"),
            drive_base: format!("{base}/drive/v3"),
            photos_picker_base: format!("{base}/photos/v1"),
            userinfo_url: format!("{base}/userinfo"),
        }
    }
}

/// OAuth scopes requested when connecting.
pub const SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/drive.readonly",
    "https://www.googleapis.com/auth/photospicker.mediaitems.readonly",
    "https://www.googleapis.com/auth/userinfo.email",
];

pub(crate) fn status_for(auth: &GoogleAuth) -> premiere_core::SourceStatus {
    use premiere_core::SourceStatus;
    let cfg = auth.config();
    if cfg.client_id.trim().is_empty() {
        SourceStatus::NotConfigured("Google OAuth client id is not set (Settings > Google)".into())
    } else if cfg.refresh_token.is_empty() {
        SourceStatus::Disconnected
    } else {
        SourceStatus::Connected {
            account: (!cfg.account_email.is_empty()).then_some(cfg.account_email),
        }
    }
}
