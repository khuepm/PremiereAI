//! Local folder source.

use crate::fsscan::{ListingCache, asset_for, scan_media, to_item};
use crate::util::copy_with_progress;
use premiere_core::{CancelToken, Error, ItemPage, ListQuery, MediaAsset, MediaSource, Progress, RemoteItem, Result, SourceStatus};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Recursively scans a folder on disk. `ListQuery::container` may carry a
/// folder path (the UI's folder picker result); otherwise the configured
/// folder is used.
pub struct LocalFolderSource {
    folder: Mutex<Option<PathBuf>>,
    cache: ListingCache,
}

impl LocalFolderSource {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder: Mutex::new(folder),
            cache: ListingCache::default(),
        }
    }

    pub fn set_folder(&self, folder: Option<PathBuf>) {
        *self.folder.lock().unwrap() = folder;
    }

    pub fn folder(&self) -> Option<PathBuf> {
        self.folder.lock().unwrap().clone()
    }

    /// Registers the original file in place (no copy) as an asset.
    pub fn import_in_place(&self, item: &RemoteItem) -> Result<MediaAsset> {
        let path = PathBuf::from(&item.id);
        if !path.is_file() {
            return Err(Error::Invalid(format!("not a file: {}", item.id)));
        }
        asset_for(path, self.id(), &item.id)
    }

    fn resolve_root(&self, query: &ListQuery) -> Result<PathBuf> {
        let root = match &query.container {
            Some(c) => PathBuf::from(c),
            None => self
                .folder()
                .ok_or_else(|| Error::NotConfigured("no local folder selected".into()))?,
        };
        if !root.is_dir() {
            return Err(Error::Invalid(format!("not a folder: {}", root.display())));
        }
        Ok(root)
    }
}

impl MediaSource for LocalFolderSource {
    fn id(&self) -> &'static str {
        "local"
    }

    fn display_name(&self) -> &'static str {
        "Local folder"
    }

    fn status(&self) -> SourceStatus {
        match self.folder() {
            Some(f) if f.is_dir() => SourceStatus::Connected {
                account: Some(f.display().to_string()),
            },
            Some(f) => SourceStatus::NotConfigured(format!("folder not found: {}", f.display())),
            None => SourceStatus::Disconnected,
        }
    }

    fn connect(&self, _progress: Progress, _cancel: CancelToken) -> Result<()> {
        // Nothing to authorise: the UI selects a folder with `set_folder`.
        match self.folder() {
            Some(f) if f.is_dir() => Ok(()),
            Some(f) => Err(Error::NotConfigured(format!("folder not found: {}", f.display()))),
            None => Err(Error::NotConfigured("no local folder selected".into())),
        }
    }

    fn disconnect(&self) -> Result<()> {
        self.set_folder(None);
        Ok(())
    }

    fn list(&self, query: &ListQuery) -> Result<ItemPage> {
        let root = self.resolve_root(query)?;
        let key = root.to_string_lossy().into_owned();
        Ok(self.cache.page(&key, query, || scan_media(&root).iter().map(to_item).collect()))
    }

    fn download(&self, item: &RemoteItem, dest_dir: &Path, progress: Progress, cancel: CancelToken) -> Result<MediaAsset> {
        let src = PathBuf::from(&item.id);
        // Local files are the user's own; require only that this is a real media file.
        if !src.is_file() || premiere_core::MediaKind::from_path(&src).is_none() {
            return Err(Error::Invalid(format!("not a media file: {}", item.id)));
        }
        let dest = copy_with_progress(&src, dest_dir, &progress, &cancel)?;
        asset_for(dest, self.id(), &item.id)
    }
}
