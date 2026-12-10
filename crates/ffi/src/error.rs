//! Flat error enum crossing the FFI boundary.

use premiere_core::Error;

/// Errors surfaced to Swift / Kotlin as exceptions. Flat on purpose: only the
/// variant and the display message cross the boundary.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum FfiError {
    #[error("io: {0}")]
    Io(String),
    #[error("serialization: {0}")]
    Serialization(String),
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
    /// An id passed by the UI does not exist in the project.
    #[error("not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    Other(String),
}

impl From<Error> for FfiError {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => Self::Io(e.to_string()),
            Error::Serde(e) => Self::Serialization(e.to_string()),
            Error::Auth(m) => Self::Auth(m),
            Error::Network(m) => Self::Network(m),
            Error::NotConfigured(m) => Self::NotConfigured(m),
            Error::Unsupported(m) => Self::Unsupported(m),
            Error::Cancelled => Self::Cancelled,
            Error::Invalid(m) => Self::Invalid(m),
            Error::Other(e) => Self::Other(format!("{e:#}")),
        }
    }
}

pub type FfiResult<T> = std::result::Result<T, FfiError>;
