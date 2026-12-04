//! Google Photos through the Photos Picker API.
//!
//! The Library API can no longer read a user's whole library, so the user
//! selects items in Google's own picker UI instead:
//!
//! 1. [`GooglePhotosSource::create_session`] -> `picker_uri`
//! 2. the UI opens `picker_uri` in the browser (or shows it as a QR code)
//! 3. [`GooglePhotosSource::wait_for_selection`] polls until the user is done
//! 4. `list` (with `container = Some(session_id)`) returns the picked items
//! 5. `download` fetches each item through its short-lived `baseUrl`
//! 6. [`GooglePhotosSource::delete_session`] cleans up

use super::drive::extension_for_mime;
use super::{GoogleAuth, status_for};
use crate::util::{agent, http_err, make_asset, parse_duration_str, stream_copy, with_unique_file};
use premiere_core::{
    CancelToken, Error, ItemPage, ListQuery, MediaAsset, MediaKind, MediaSource, Progress, ProgressUpdate, RemoteItem, Result, SourceRef,
    SourceStatus,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DEFAULT_POLL: Duration = Duration::from_secs(5);
const MIN_POLL: Duration = Duration::from_millis(10);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// A picker session created with [`GooglePhotosSource::create_session`].
#[derive(Debug, Clone, PartialEq)]
pub struct PickerSession {
    pub id: String,
    /// Open this in a browser: Google's media picker.
    pub picker_uri: String,
    /// How often to poll `sessions.get` (from `pollingConfig`).
    pub poll_interval: Duration,
    /// How long the session stays usable (from `pollingConfig`).
    pub timeout: Duration,
    /// True once the user finished picking.
    pub media_items_set: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionDto {
    id: String,
    #[serde(default)]
    picker_uri: String,
    polling_config: Option<PollingDto>,
    #[serde(default)]
    media_items_set: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PollingDto {
    poll_interval: Option<String>,
    timeout_in: Option<String>,
}

impl From<SessionDto> for PickerSession {
    fn from(d: SessionDto) -> Self {
        let poll = d.polling_config.as_ref();
        Self {
            id: d.id,
            picker_uri: d.picker_uri,
            poll_interval: poll
                .and_then(|p| p.poll_interval.as_deref())
                .and_then(parse_duration_str)
                .unwrap_or(DEFAULT_POLL)
                .max(MIN_POLL),
            timeout: poll
                .and_then(|p| p.timeout_in.as_deref())
                .and_then(parse_duration_str)
                .unwrap_or(DEFAULT_TIMEOUT),
            media_items_set: d.media_items_set,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemsDto {
    #[serde(default)]
    media_items: Vec<PickedDto>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PickedDto {
    id: String,
    create_time: Option<String>,
    #[serde(default, rename = "type")]
    kind: String,
    media_file: Option<MediaFileDto>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaFileDto {
    base_url: String,
    #[serde(default)]
    mime_type: String,
    #[serde(default)]
    filename: String,
    media_file_metadata: Option<FileMetaDto>,
}

#[derive(Deserialize)]
struct FileMetaDto {
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(Clone)]
struct KnownFile {
    base_url: String,
    kind: MediaKind,
}

pub struct GooglePhotosSource {
    auth: Arc<GoogleAuth>,
    agent: ureq::Agent,
    /// `baseUrl`s of listed items, by item id. They expire after about an
    /// hour, so items must be listed again after that.
    known: Mutex<HashMap<String, KnownFile>>,
}

impl GooglePhotosSource {
    pub fn new(auth: Arc<GoogleAuth>) -> Self {
        Self {
            auth,
            agent: agent(),
            known: Mutex::new(HashMap::new()),
        }
    }

    pub fn auth(&self) -> &Arc<GoogleAuth> {
        &self.auth
    }

    fn base(&self) -> String {
        self.auth.endpoints().photos_picker_base.trim_end_matches('/').to_string()
    }

    /// Creates a picker session. `max_items` limits how many items the user may pick.
    pub fn create_session(&self, max_items: Option<u32>) -> Result<PickerSession> {
        let body = match max_items {
            Some(n) => serde_json::json!({ "pickingConfig": { "maxItemCount": n.to_string() } }),
            None => serde_json::json!({}),
        };
        let dto: SessionDto = self
            .agent
            .post(&format!("{}/sessions", self.base()))
            .set("Authorization", &self.auth.bearer()?)
            .send_json(body)
            .map_err(http_err)?
            .into_json()
            .map_err(|e| Error::Network(format!("bad picker response: {e}")))?;
        Ok(dto.into())
    }

    /// Current state of a session.
    pub fn get_session(&self, session_id: &str) -> Result<PickerSession> {
        let dto: SessionDto = self
            .agent
            .get(&format!("{}/sessions/{}", self.base(), enc(session_id)))
            .set("Authorization", &self.auth.bearer()?)
            .call()
            .map_err(http_err)?
            .into_json()
            .map_err(|e| Error::Network(format!("bad picker response: {e}")))?;
        Ok(dto.into())
    }

    /// Polls the session (respecting `pollingConfig`) until the user finished
    /// picking, the session timed out or `cancel` fires.
    pub fn wait_for_selection(&self, session: &PickerSession, progress: &Progress, cancel: &CancelToken) -> Result<PickerSession> {
        let started = Instant::now();
        loop {
            cancel.check()?;
            let current = self.get_session(&session.id)?;
            if current.media_items_set {
                progress(ProgressUpdate::new(1.0, "picker", "Selection received"));
                return Ok(current);
            }
            let interval = current.poll_interval;
            if started.elapsed() >= session.timeout {
                return Err(Error::Network("the Google Photos picker session timed out".into()));
            }
            let frac = (started.elapsed().as_secs_f32() / session.timeout.as_secs_f32().max(1.0)).min(0.95);
            progress(ProgressUpdate::new(
                frac,
                "picker",
                "Waiting for you to finish picking in Google Photos",
            ));
            let wake = Instant::now() + interval;
            while Instant::now() < wake {
                cancel.check()?;
                std::thread::sleep(Duration::from_millis(25).min(interval));
            }
        }
    }

    /// One page of the items the user picked in `session_id`.
    pub fn list_picked(&self, session_id: &str, page_token: Option<&str>, page_size: Option<u32>) -> Result<ItemPage> {
        let mut req = self
            .agent
            .get(&format!("{}/mediaItems", self.base()))
            .set("Authorization", &self.auth.bearer()?)
            .query("sessionId", session_id)
            .query("pageSize", &page_size.unwrap_or(100).clamp(1, 100).to_string());
        if let Some(t) = page_token {
            req = req.query("pageToken", t);
        }
        let dto: ItemsDto = req
            .call()
            .map_err(http_err)?
            .into_json()
            .map_err(|e| Error::Network(format!("bad picker response: {e}")))?;
        let mut items = Vec::new();
        let mut known = self.known.lock().unwrap();
        for it in dto.media_items {
            let Some(file) = it.media_file else { continue };
            let kind = if it.kind.eq_ignore_ascii_case("VIDEO") || file.mime_type.starts_with("video/") {
                MediaKind::Video
            } else {
                MediaKind::Image
            };
            let mut name = if file.filename.is_empty() {
                it.id.clone()
            } else {
                file.filename.clone()
            };
            if let (None, Some(ext)) = (MediaKind::from_path(Path::new(&name)), extension_for_mime(&file.mime_type)) {
                name = format!("{name}.{ext}");
            }
            known.insert(
                it.id.clone(),
                KnownFile {
                    base_url: file.base_url,
                    kind,
                },
            );
            let meta = file.media_file_metadata.as_ref();
            items.push(RemoteItem {
                id: it.id,
                name,
                kind,
                size_bytes: None,
                width: meta.and_then(|m| m.width),
                height: meta.and_then(|m| m.height),
                duration_ms: None,
                // Photos thumbnails need the bearer token: use `fetch_thumbnail`.
                thumbnail_url: None,
                created_at: it.create_time,
            });
        }
        Ok(ItemPage {
            items,
            next_page_token: dto.next_page_token,
        })
    }

    /// Downloads a small JPEG preview (`max_px` on the longest side) of a
    /// listed item, for the UI's grid.
    pub fn fetch_thumbnail(&self, item_id: &str, max_px: u32) -> Result<Vec<u8>> {
        let file = self.known_file(item_id)?;
        let resp = self
            .agent
            .get(&format!("{}=w{max_px}-h{max_px}", file.base_url))
            .set("Authorization", &self.auth.bearer()?)
            .call()
            .map_err(http_err)?;
        let mut buf = Vec::new();
        resp.into_reader().take(32 * 1024 * 1024).read_to_end(&mut buf)?;
        Ok(buf)
    }

    /// Deletes the session on Google's side and forgets its items.
    pub fn delete_session(&self, session_id: &str) -> Result<()> {
        let r = self
            .agent
            .delete(&format!("{}/sessions/{}", self.base(), enc(session_id)))
            .set("Authorization", &self.auth.bearer()?)
            .call();
        self.known.lock().unwrap().clear();
        match r {
            Ok(_) | Err(ureq::Error::Status(404, _)) => Ok(()),
            Err(e) => Err(http_err(e)),
        }
    }

    fn known_file(&self, id: &str) -> Result<KnownFile> {
        self.known
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| Error::Invalid("unknown Google Photos item: list the picked items again".into()))
    }
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

impl MediaSource for GooglePhotosSource {
    fn id(&self) -> &'static str {
        "google_photos"
    }

    fn display_name(&self) -> &'static str {
        "Google Photos"
    }

    fn status(&self) -> SourceStatus {
        status_for(&self.auth)
    }

    fn connect(&self, progress: Progress, cancel: CancelToken) -> Result<()> {
        self.auth.connect(progress, cancel)
    }

    fn disconnect(&self) -> Result<()> {
        self.auth.disconnect();
        self.known.lock().unwrap().clear();
        Ok(())
    }

    /// `container` is a picker session id. Without one there is nothing to
    /// list (the library cannot be browsed): the result is empty.
    fn list(&self, query: &ListQuery) -> Result<ItemPage> {
        let Some(session) = query.container.as_deref() else {
            return Ok(ItemPage::default());
        };
        let mut page = self.list_picked(session, query.page_token.as_deref(), query.page_size)?;
        if !query.kinds.is_empty() {
            page.items.retain(|i| query.kinds.contains(&i.kind));
        }
        Ok(page)
    }

    fn download(&self, item: &RemoteItem, dest_dir: &Path, progress: Progress, cancel: CancelToken) -> Result<MediaAsset> {
        cancel.check()?;
        let file = self.known_file(&item.id)?;
        let suffix = if file.kind == MediaKind::Video { "=dv" } else { "=d" };
        let resp = self
            .agent
            .get(&format!("{}{suffix}", file.base_url))
            .set("Authorization", &self.auth.bearer()?)
            .call()
            .map_err(http_err)?;
        let total = resp
            .header("Content-Length")
            .and_then(|v| v.parse::<u64>().ok())
            .or(item.size_bytes);
        let mut reader = resp.into_reader();
        progress(ProgressUpdate::new(0.0, "download", format!("Downloading {}", item.name)));
        let (path, _) = with_unique_file(dest_dir, &item.name, |out| {
            stream_copy(&mut reader, out, total, None, "download", &item.name, &progress, &cancel)
        })?;
        let mut asset = make_asset(path, item.kind, SourceRef::new(self.id(), &item.id));
        asset.width = item.width;
        asset.height = item.height;
        crate::probe(&mut asset);
        Ok(asset)
    }
}
