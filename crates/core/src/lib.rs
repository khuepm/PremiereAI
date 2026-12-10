//! PremiereAI core.
//!
//! This crate is the UI-agnostic heart of the product: the project format,
//! the timeline model and the contracts (traits) that every other crate
//! implements or consumes. It has no UI, no network and no codec
//! dependencies so it can be shared by the GPUI desktop app and (through
//! UniFFI) by the SwiftUI / Compose mobile apps.
//!
//! Conventions shared by the whole workspace:
//! * All backend APIs are **blocking** and `Send`; UIs run them on a
//!   background executor. No async runtime is required.
//! * Time is expressed in integer milliseconds (`u64`).
//! * Long running calls take a [`Progress`] callback and a [`CancelToken`].

pub mod config;
pub mod decision;
pub mod effects;
pub mod media;
pub mod progress;
pub mod project;
pub mod source;

pub use config::*;
pub use decision::*;
pub use effects::*;
pub use media::*;
pub use progress::*;
pub use project::*;
pub use source::*;

/// Workspace-wide error type. Backend crates may wrap their own errors in
/// `Other` (via `anyhow`) or use the specific variants when the UI is
/// expected to react differently (e.g. prompt for credentials on `Auth`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("authentication required: {0}")]
    Auth(String),
    #[error("network: {0}")]
    Network(String),
    #[error("not configured: {0}")]
    NotConfigured(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("cancelled")]
    Cancelled,
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Generates a new random identifier (UUID v4, hyphenated).
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
