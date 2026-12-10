//! Contract for places media can be imported from.

use crate::{CancelToken, MediaAsset, MediaKind, Progress, Result};
use std::path::Path;

/// Connection state of a source, shown in the Ingest screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceStatus {
    /// Ready to list / download.
    Connected { account: Option<String> },
    /// Needs the user to connect (OAuth, pairing ...).
    Disconnected,
    /// Missing configuration (e.g. no OAuth client id).
    NotConfigured(String),
}

/// A remote (not yet downloaded) item offered by a source.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteItem {
    pub id: String,
    pub name: String,
    pub kind: MediaKind,
    pub size_bytes: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
    /// URL of a small preview, when the provider offers one.
    pub thumbnail_url: Option<String>,
    /// RFC 3339 creation time, when known.
    pub created_at: Option<String>,
}

/// One page of a listing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemPage {
    pub items: Vec<RemoteItem>,
    pub next_page_token: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListQuery {
    /// Provider specific container (Drive folder id, album id ...). `None` = root / recent.
    pub container: Option<String>,
    /// Restrict to these kinds (empty = all media kinds).
    pub kinds: Vec<MediaKind>,
    pub page_token: Option<String>,
    pub page_size: Option<u32>,
}

/// A place media can be imported from (Google Drive, Google Photos, a paired
/// phone, a local folder ...). All methods are blocking.
pub trait MediaSource: Send + Sync {
    /// Stable identifier, also stored in [`crate::SourceRef::provider`].
    fn id(&self) -> &'static str;
    /// Display name for the UI.
    fn display_name(&self) -> &'static str;
    fn status(&self) -> SourceStatus;
    /// Runs the interactive connection flow (opens a browser for OAuth,
    /// waits for phone pairing ...). Blocks until connected, failed or cancelled.
    fn connect(&self, progress: Progress, cancel: CancelToken) -> Result<()>;
    fn disconnect(&self) -> Result<()>;
    fn list(&self, query: &ListQuery) -> Result<ItemPage>;
    /// Downloads `item` into `dest_dir` and returns a ready-to-use asset.
    fn download(&self, item: &RemoteItem, dest_dir: &Path, progress: Progress, cancel: CancelToken) -> Result<MediaAsset>;
}
