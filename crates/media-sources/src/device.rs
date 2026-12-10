//! Phones and cameras mounted as storage (USB mass storage, MTP through
//! gvfs, SD cards): any volume with a `DCIM` folder.

use crate::fsscan::{ListingCache, asset_for, is_within, scan_media, to_item};
use crate::util::copy_with_progress;
use premiere_core::{CancelToken, Error, ItemPage, ListQuery, MediaAsset, MediaSource, Progress, RemoteItem, Result, SourceStatus};
use std::path::{Path, PathBuf};

/// A mounted storage volume that contains a `DCIM` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable id for this mount: the volume path. Use as `ListQuery::container`.
    pub id: String,
    /// Volume / device name for the UI.
    pub name: String,
    /// Mount point of the volume.
    pub path: PathBuf,
    pub dcim: PathBuf,
}

pub struct DeviceSource {
    roots: Vec<PathBuf>,
    cache: ListingCache,
}

impl DeviceSource {
    /// Looks in the platform's usual mount locations.
    pub fn new() -> Self {
        Self::with_roots(default_roots())
    }

    /// Looks in the given locations. Each root is either itself a volume
    /// (contains `DCIM`) or a directory whose children (up to two levels
    /// deep, for MTP storages below gvfs hosts) are volumes.
    pub fn with_roots(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            cache: ListingCache::default(),
        }
    }

    /// Currently mounted devices with a `DCIM` folder.
    pub fn devices(&self) -> Vec<DeviceInfo> {
        let mut found: Vec<DeviceInfo> = Vec::new();
        for root in &self.roots {
            collect_devices(root, 0, &mut found);
        }
        found.sort_by(|a, b| a.id.cmp(&b.id));
        found.dedup_by(|a, b| a.id == b.id);
        found
    }

    fn roots_for(&self, container: Option<&str>) -> Result<Vec<DeviceInfo>> {
        let devices = self.devices();
        match container {
            None => Ok(devices),
            Some(id) => devices
                .into_iter()
                .find(|d| d.id == id)
                .map(|d| vec![d])
                .ok_or_else(|| Error::Invalid(format!("device not found: {id}"))),
        }
    }
}

impl Default for DeviceSource {
    fn default() -> Self {
        Self::new()
    }
}

fn collect_devices(dir: &Path, depth: usize, out: &mut Vec<DeviceInfo>) {
    let dcim = dir.join("DCIM");
    if dcim.is_dir() {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| dir.display().to_string());
        out.push(DeviceInfo {
            id: dir.to_string_lossy().into_owned(),
            name,
            path: dir.to_path_buf(),
            dcim,
        });
        return;
    }
    if depth >= 2 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_devices(&path, depth + 1, out);
        }
    }
}

/// Mount locations per platform.
pub fn default_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(target_os = "macos")]
    roots.push(PathBuf::from("/Volumes"));
    #[cfg(target_os = "linux")]
    {
        let user = std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_default();
        if !user.is_empty() {
            roots.push(PathBuf::from("/media").join(&user));
            roots.push(PathBuf::from("/run/media").join(&user));
        }
        // MTP / gphoto2 mounts of GNOME/KDE: /run/user/<uid>/gvfs/<host>/<storage>/DCIM
        if let Some(uid) = linux_uid() {
            roots.push(PathBuf::from(format!("/run/user/{uid}/gvfs")));
        }
    }
    #[cfg(windows)]
    for letter in b'D'..=b'Z' {
        roots.push(PathBuf::from(format!("{}:\\", letter as char)));
    }
    roots
}

#[cfg(target_os = "linux")]
fn linux_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").ok().map(|m| m.uid())
}

impl MediaSource for DeviceSource {
    fn id(&self) -> &'static str {
        "device"
    }

    fn display_name(&self) -> &'static str {
        "Phone / camera (USB)"
    }

    fn status(&self) -> SourceStatus {
        let devices = self.devices();
        if devices.is_empty() {
            SourceStatus::Disconnected
        } else {
            SourceStatus::Connected {
                account: Some(devices.iter().map(|d| d.name.clone()).collect::<Vec<_>>().join(", ")),
            }
        }
    }

    fn connect(&self, _progress: Progress, _cancel: CancelToken) -> Result<()> {
        if self.devices().is_empty() {
            Err(Error::Invalid("no phone or camera with a DCIM folder is mounted".into()))
        } else {
            Ok(())
        }
    }

    fn disconnect(&self) -> Result<()> {
        Ok(())
    }

    fn list(&self, query: &ListQuery) -> Result<ItemPage> {
        let devices = self.roots_for(query.container.as_deref())?;
        let key = query.container.clone().unwrap_or_default();
        Ok(self.cache.page(&key, query, || {
            let mut all: Vec<_> = devices.iter().flat_map(|d| scan_media(&d.dcim)).collect();
            all.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
            all.iter().map(to_item).collect()
        }))
    }

    fn download(&self, item: &RemoteItem, dest_dir: &Path, progress: Progress, cancel: CancelToken) -> Result<MediaAsset> {
        let src = PathBuf::from(&item.id);
        // Only files below a device's DCIM folder may be copied.
        if !self.devices().iter().any(|d| is_within(&src, &d.dcim)) || !src.is_file() {
            return Err(Error::Invalid(format!("not a file on a connected device: {}", item.id)));
        }
        let dest = copy_with_progress(&src, dest_dir, &progress, &cancel)?;
        asset_for(dest, self.id(), &item.id)
    }
}
