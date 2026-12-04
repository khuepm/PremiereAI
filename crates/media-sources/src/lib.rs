//! Media sources: Google Drive, Google Photos (Picker API), a phone over the
//! LAN or USB, and local folders. Every source implements
//! [`premiere_core::MediaSource`]; all APIs are blocking.
//!
//! See `docs/media-sources.md`.

pub mod device;
mod fsscan;
pub mod google;
pub mod local;
pub mod phone;
mod util;

pub use device::{DeviceInfo, DeviceSource};
pub use google::{GoogleAuth, GoogleDriveSource, GoogleEndpoints, GooglePhotosSource, PickerSession};
pub use local::LocalFolderSource;
pub use phone::{PhoneLanOptions, PhoneLanSource, QrMatrix};
pub use util::sanitize_file_name;

use premiere_core::{AppConfig, GoogleConfig, MediaAsset, MediaKind, MediaSource};
use std::sync::Arc;

/// Fills in cheap metadata of an asset: width / height of images. Video and
/// audio durations are the engine's job.
pub fn probe(asset: &mut MediaAsset) {
    if asset.kind == MediaKind::Image && (asset.width.is_none() || asset.height.is_none()) {
        // Formats the `image` crate cannot read (HEIC ...) are left unknown.
        // Sniff the format from content so mis-named files still work.
        let dims = image::ImageReader::open(&asset.path)
            .and_then(|r| r.with_guessed_format())
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        if let Some((w, h)) = dims {
            asset.width = Some(w);
            asset.height = Some(h);
        }
    }
}

/// Callback receiving updated Google credentials to persist.
pub type GoogleConfigListener = Box<dyn Fn(&GoogleConfig) + Send + Sync>;

/// Concrete handles to every source, sharing one Google login. Use
/// [`SourceRegistry::all`] for the trait-object list and the fields for
/// source specific helpers (picker sessions, pairing QR ...).
pub struct SourceRegistry {
    pub google_auth: Arc<GoogleAuth>,
    pub drive: Arc<GoogleDriveSource>,
    pub photos: Arc<GooglePhotosSource>,
    pub phone: Arc<PhoneLanSource>,
    pub device: Arc<DeviceSource>,
    pub local: Arc<LocalFolderSource>,
}

impl SourceRegistry {
    /// `on_google_config_changed` is called after connect / disconnect with the
    /// new credentials; store them in `AppConfig::google` and save the config.
    pub fn new(config: &AppConfig, on_google_config_changed: Option<GoogleConfigListener>) -> Self {
        let google_auth = Arc::new(GoogleAuth::new(config.google.clone()));
        if let Some(f) = on_google_config_changed {
            google_auth.on_config_changed(f);
        }
        Self {
            drive: Arc::new(GoogleDriveSource::new(google_auth.clone())),
            photos: Arc::new(GooglePhotosSource::new(google_auth.clone())),
            google_auth,
            phone: Arc::new(PhoneLanSource::new(PhoneLanOptions::default())),
            device: Arc::new(DeviceSource::new()),
            local: Arc::new(LocalFolderSource::new(dirs::video_dir())),
        }
    }

    pub fn all(&self) -> Vec<Arc<dyn MediaSource>> {
        vec![
            self.local.clone(),
            self.drive.clone(),
            self.photos.clone(),
            self.phone.clone(),
            self.device.clone(),
        ]
    }
}

/// All sources in display order: local folder, Google Drive, Google Photos,
/// phone (Wi-Fi), phone / camera (USB). Use [`SourceRegistry`] when you also
/// need the concrete types or want to persist Google credentials.
pub fn all_sources(config: &AppConfig) -> Vec<Arc<dyn MediaSource>> {
    SourceRegistry::new(config, None).all()
}
