//! File system scanning shared by the local-folder and USB/DCIM sources.

use crate::util::rfc3339;
use premiere_core::{ItemPage, ListQuery, MediaAsset, MediaKind, RemoteItem, Result, SourceRef};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

const MAX_DEPTH: usize = 32;
const DEFAULT_PAGE: usize = 200;
const MAX_PAGE: usize = 1000;

#[derive(Debug, Clone)]
pub(crate) struct Scanned {
    pub path: PathBuf,
    pub kind: MediaKind,
    pub size: u64,
    pub modified: SystemTime,
}

/// Recursively collects media files below `root`, newest first. Hidden files
/// and directories (leading `.`) and symlinks are skipped.
pub(crate) fn scan_media(root: &Path) -> Vec<Scanned> {
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<Scanned>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        if ft.is_dir() {
            walk(&path, depth + 1, out);
        } else if ft.is_file() {
            let Some(kind) = MediaKind::from_path(&path) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            out.push(Scanned {
                path,
                kind,
                size: meta.len(),
                modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
}

pub(crate) fn to_item(s: &Scanned) -> RemoteItem {
    RemoteItem {
        id: s.path.to_string_lossy().into_owned(),
        name: s.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        kind: s.kind,
        size_bytes: Some(s.size),
        width: None,
        height: None,
        duration_ms: None,
        // Local files can be previewed straight from disk.
        thumbnail_url: url::Url::from_file_path(&s.path).ok().map(|u| u.to_string()),
        created_at: Some(rfc3339(s.modified)),
    }
}

/// True when `path` (after resolving symlinks and `..`) lies inside `root`.
pub(crate) fn is_within(path: &Path, root: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(p), Ok(r)) => p.starts_with(r),
        _ => false,
    }
}

/// Builds a [`MediaAsset`] for an already-local file.
pub(crate) fn asset_for(path: PathBuf, provider: &str, remote_id: &str) -> Result<MediaAsset> {
    let mut asset = MediaAsset::from_path(path)?;
    asset.source = SourceRef::new(provider, remote_id);
    crate::probe(&mut asset);
    Ok(asset)
}

/// Remembers the last full scan so that paging does not rescan the disk.
#[derive(Default)]
pub(crate) struct ListingCache(Mutex<Option<(String, Vec<RemoteItem>)>>);

impl ListingCache {
    /// Returns the requested page of `scan()`, rescanning only on the first
    /// page (no page token) or when the cache key changed.
    pub fn page(&self, key: &str, query: &ListQuery, scan: impl FnOnce() -> Vec<RemoteItem>) -> ItemPage {
        let mut guard = self.0.lock().unwrap();
        let stale = query.page_token.is_none() || guard.as_ref().is_none_or(|(k, _)| k != key);
        if stale {
            *guard = Some((key.to_string(), scan()));
        }
        let items = &guard.as_ref().unwrap().1;
        let filtered: Vec<&RemoteItem> = items
            .iter()
            .filter(|i| query.kinds.is_empty() || query.kinds.contains(&i.kind))
            .collect();
        let offset = query
            .page_token
            .as_deref()
            .and_then(|t| t.parse::<usize>().ok())
            .unwrap_or(0)
            .min(filtered.len());
        let size = (query.page_size.map(|s| s as usize).unwrap_or(DEFAULT_PAGE)).clamp(1, MAX_PAGE);
        let end = (offset + size).min(filtered.len());
        ItemPage {
            items: filtered[offset..end].iter().map(|i| (*i).clone()).collect(),
            next_page_token: (end < filtered.len()).then(|| end.to_string()),
        }
    }
}
