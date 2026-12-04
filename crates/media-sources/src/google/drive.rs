//! Google Drive (v3) source.

use super::{GoogleAuth, status_for};
use crate::util::{agent, http_err, make_asset, stream_copy, with_unique_file};
use premiere_core::{
    CancelToken, Error, ItemPage, ListQuery, MediaAsset, MediaKind, MediaSource, Progress, ProgressUpdate, RemoteItem, Result, SourceRef,
    SourceStatus,
};
use serde::Deserialize;
use std::path::Path;
use std::sync::Arc;

const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
const FILE_FIELDS: &str =
    "id,name,mimeType,size,createdTime,thumbnailLink,imageMediaMetadata(width,height),videoMediaMetadata(width,height,durationMillis)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFolder {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderPage {
    pub folders: Vec<DriveFolder>,
    pub next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    #[serde(default)]
    files: Vec<DriveFile>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFile {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime_type: String,
    /// Drive returns 64-bit sizes as strings.
    size: Option<String>,
    created_time: Option<String>,
    thumbnail_link: Option<String>,
    image_media_metadata: Option<Dimensions>,
    video_media_metadata: Option<VideoMeta>,
}

#[derive(Deserialize)]
struct Dimensions {
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoMeta {
    width: Option<u32>,
    height: Option<u32>,
    /// Also a string in the Drive API.
    duration_millis: Option<String>,
}

pub struct GoogleDriveSource {
    auth: Arc<GoogleAuth>,
    agent: ureq::Agent,
}

impl GoogleDriveSource {
    pub fn new(auth: Arc<GoogleAuth>) -> Self {
        Self { auth, agent: agent() }
    }

    pub fn auth(&self) -> &Arc<GoogleAuth> {
        &self.auth
    }

    fn files_url(&self) -> String {
        format!("{}/files", self.auth.endpoints().drive_base.trim_end_matches('/'))
    }

    fn list_files(&self, q: &str, page_token: Option<&str>, page_size: u32, order_by: &str) -> Result<FileList> {
        let fields = format!("nextPageToken,files({FILE_FIELDS})");
        let mut req = self
            .agent
            .get(&self.files_url())
            .set("Authorization", &self.auth.bearer()?)
            .query("q", q)
            .query("fields", &fields)
            .query("pageSize", &page_size.to_string())
            .query("orderBy", order_by)
            .query("supportsAllDrives", "true")
            .query("includeItemsFromAllDrives", "true");
        if let Some(t) = page_token {
            req = req.query("pageToken", t);
        }
        req.call()
            .map_err(http_err)?
            .into_json()
            .map_err(|e| Error::Network(format!("bad Drive response: {e}")))
    }

    /// Lists sub-folders of `parent` (`None` = "My Drive" root) for a folder browser.
    pub fn list_folders(&self, parent: Option<&str>, page_token: Option<&str>) -> Result<FolderPage> {
        let q = format!(
            "trashed = false and mimeType = '{FOLDER_MIME}' and '{}' in parents",
            escape(parent.unwrap_or("root"))
        );
        let list = self.list_files(&q, page_token, 100, "name")?;
        Ok(FolderPage {
            folders: list.files.into_iter().map(|f| DriveFolder { id: f.id, name: f.name }).collect(),
            next_page_token: list.next_page_token,
        })
    }
}

/// Escapes a value for use inside a single-quoted Drive query string.
fn escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace('\'', "\\'")
}

fn mime_clause(kinds: &[MediaKind]) -> String {
    let all = [MediaKind::Image, MediaKind::Video, MediaKind::Audio];
    let kinds: &[MediaKind] = if kinds.is_empty() { &all } else { kinds };
    let parts: Vec<&str> = kinds
        .iter()
        .map(|k| match k {
            MediaKind::Image => "mimeType contains 'image/'",
            MediaKind::Video => "mimeType contains 'video/'",
            MediaKind::Audio => "mimeType contains 'audio/'",
        })
        .collect();
    format!("({})", parts.join(" or "))
}

fn kind_from_mime(mime: &str) -> Option<MediaKind> {
    match mime.split('/').next()? {
        "image" => Some(MediaKind::Image),
        "video" => Some(MediaKind::Video),
        "audio" => Some(MediaKind::Audio),
        _ => None,
    }
}

/// File extension for a mime type, used when a Drive name has none.
pub(crate) fn extension_for_mime(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/bmp" => "bmp",
        "image/tiff" => "tif",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/x-matroska" => "mkv",
        "video/webm" => "webm",
        "video/x-msvideo" => "avi",
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/aac" => "aac",
        "audio/flac" => "flac",
        "audio/ogg" => "ogg",
        _ => return None,
    })
}

fn to_item(f: DriveFile) -> Option<RemoteItem> {
    let kind = kind_from_mime(&f.mime_type)?;
    let mut name = f.name;
    if let (None, Some(ext)) = (MediaKind::from_path(Path::new(&name)), extension_for_mime(&f.mime_type)) {
        name = format!("{name}.{ext}");
    }
    let (mut width, mut height, mut duration_ms) = (None, None, None);
    if let Some(m) = f.image_media_metadata {
        (width, height) = (m.width, m.height);
    }
    if let Some(m) = f.video_media_metadata {
        (width, height) = (m.width, m.height);
        duration_ms = m.duration_millis.and_then(|d| d.parse().ok());
    }
    Some(RemoteItem {
        id: f.id,
        name,
        kind,
        size_bytes: f.size.and_then(|s| s.parse().ok()),
        width,
        height,
        duration_ms,
        thumbnail_url: f.thumbnail_link,
        created_at: f.created_time,
    })
}

impl MediaSource for GoogleDriveSource {
    fn id(&self) -> &'static str {
        "google_drive"
    }

    fn display_name(&self) -> &'static str {
        "Google Drive"
    }

    fn status(&self) -> SourceStatus {
        status_for(&self.auth)
    }

    fn connect(&self, progress: Progress, cancel: CancelToken) -> Result<()> {
        self.auth.connect(progress, cancel)
    }

    fn disconnect(&self) -> Result<()> {
        self.auth.disconnect();
        Ok(())
    }

    fn list(&self, query: &ListQuery) -> Result<ItemPage> {
        let parent = query.container.as_deref().unwrap_or("root");
        let q = format!(
            "trashed = false and '{}' in parents and {}",
            escape(parent),
            mime_clause(&query.kinds)
        );
        let page_size = query.page_size.unwrap_or(100).clamp(1, 1000);
        let list = self.list_files(&q, query.page_token.as_deref(), page_size, "createdTime desc")?;
        Ok(ItemPage {
            items: list.files.into_iter().filter_map(to_item).collect(),
            next_page_token: list.next_page_token,
        })
    }

    fn download(&self, item: &RemoteItem, dest_dir: &Path, progress: Progress, cancel: CancelToken) -> Result<MediaAsset> {
        cancel.check()?;
        let resp = self
            .agent
            .get(&format!(
                "{}/{}",
                self.files_url(),
                url::form_urlencoded::byte_serialize(item.id.as_bytes()).collect::<String>()
            ))
            .set("Authorization", &self.auth.bearer()?)
            .query("alt", "media")
            .query("supportsAllDrives", "true")
            .call()
            .map_err(http_err)?;
        let total = resp
            .header("Content-Length")
            .and_then(|v| v.parse::<u64>().ok())
            .or(item.size_bytes);
        let mut reader = resp.into_reader();
        progress(ProgressUpdate::new(0.0, "download", format!("Downloading {}", item.name)));
        let (path, _) = with_unique_file(dest_dir, &item.name, |file| {
            stream_copy(&mut reader, file, total, None, "download", &item.name, &progress, &cancel)
        })?;
        let mut asset = make_asset(path, item.kind, SourceRef::new(self.id(), &item.id));
        asset.width = item.width;
        asset.height = item.height;
        asset.duration_ms = item.duration_ms;
        crate::probe(&mut asset);
        Ok(asset)
    }
}
