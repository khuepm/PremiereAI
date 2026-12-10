use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

impl MediaKind {
    /// Guess the media kind from a file extension. Returns `None` for unknown types.
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "heic" | "heif" | "gif" | "bmp" | "tif" | "tiff" => Self::Image,
            "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" => Self::Video,
            "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "opus" => Self::Audio,
            _ => return None,
        })
    }
}

/// Where an asset came from. `provider` matches [`crate::MediaSource::id`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    /// `"local"`, `"google_drive"`, `"google_photos"`, `"phone"`, `"ai"` ...
    pub provider: String,
    /// Provider specific identifier of the remote item, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<String>,
}

impl SourceRef {
    pub fn local() -> Self {
        Self {
            provider: "local".into(),
            remote_id: None,
        }
    }
    pub fn new(provider: impl Into<String>, remote_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            remote_id: Some(remote_id.into()),
        }
    }
}

/// A media file that has been made available on local disk and registered
/// in a project's media bin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: String,
    pub name: String,
    pub kind: MediaKind,
    /// Absolute path of the local file.
    pub path: PathBuf,
    pub source: SourceRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// True for images with an alpha channel (e.g. AI generated cut-outs).
    #[serde(default)]
    pub has_alpha: bool,
    /// Free-form tags (AI analysis, user labels).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional small preview image on disk (JPEG/PNG) for the media bin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<PathBuf>,
}

impl MediaAsset {
    /// Creates an asset for a local file, guessing its kind from the extension.
    pub fn from_path(path: impl Into<PathBuf>) -> crate::Result<Self> {
        let path = path.into();
        let kind =
            MediaKind::from_path(&path).ok_or_else(|| crate::Error::Unsupported(format!("unknown media type: {}", path.display())))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("untitled").to_string();
        Ok(Self {
            id: crate::new_id(),
            name,
            kind,
            path,
            source: SourceRef::local(),
            duration_ms: None,
            width: None,
            height: None,
            has_alpha: false,
            tags: Vec::new(),
            thumbnail: None,
        })
    }
}
