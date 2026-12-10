//! Source cache: decoded and pre-scaled images (LRU, byte budget), open
//! video readers, and probe results.
//!
//! Sources are pre-scaled **once** to the size they need for a given output
//! canvas: the aspect-fill size times the largest scale the clip's motion
//! reaches. Per-frame sampling then only does a cheap bilinear lookup at
//! roughly 1:1, which keeps quality high (Lanczos for the big reduction,
//! bilinear for the small motion) and frames fast.

use crate::compositor::SourceImage;
use crate::compositor::raster::cover_scale;
use crate::decode::{VideoReader, load_image};
use crate::plan::{Canvas, FramePlan, LayerPlan};
use crate::probe::{MediaInfo, probe};
use crate::resize::resize_rgba;
use image::RgbaImage;
use premiere_core::{MediaAsset, MediaKind, Project, Result};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Byte budget of frames decoded by a [`VideoFrameSource`].
const EXTERNAL_FRAME_BUDGET: usize = 192 * 1024 * 1024;

/// A small least-recently-used map with a byte budget.
#[derive(Debug)]
pub struct Lru<K, V> {
    map: HashMap<K, (V, usize, u64)>,
    tick: u64,
    bytes: usize,
    budget: usize,
}

impl<K: Hash + Eq + Clone, V: Clone> Lru<K, V> {
    pub fn new(budget: usize) -> Self {
        Self {
            map: HashMap::new(),
            tick: 0,
            bytes: 0,
            budget,
        }
    }

    pub fn get(&mut self, k: &K) -> Option<V> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(k).map(|e| {
            e.2 = tick;
            e.0.clone()
        })
    }

    /// Inserts and evicts least recently used entries until the budget fits
    /// (the new entry itself is never evicted).
    pub fn insert(&mut self, k: K, v: V, bytes: usize) {
        self.tick += 1;
        if let Some(old) = self.map.insert(k.clone(), (v, bytes, self.tick)) {
            self.bytes -= old.1;
        }
        self.bytes += bytes;
        while self.bytes > self.budget && self.map.len() > 1 {
            let oldest = self
                .map
                .iter()
                .filter(|(key, _)| **key != k)
                .min_by_key(|(_, e)| e.2)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else { break };
            if let Some(e) = self.map.remove(&oldest) {
                self.bytes -= e.1;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ImageKey {
    path: PathBuf,
    canvas: (u32, u32),
    /// Motion scale in quarter steps.
    scale_q: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct VideoKey {
    path: PathBuf,
    size: (u32, u32),
    fps_milli: u64,
}

struct VideoSlot {
    key: VideoKey,
    reader: VideoReader,
    last: Option<(u64, Arc<SourceImage>)>,
}

/// Size a source of `sw`x`sh` is pre-scaled to for a `dw`x`dh` canvas and a
/// motion reaching `max_scale`.
pub fn prescale_size(sw: u32, sh: u32, dw: u32, dh: u32, max_scale: f32) -> (u32, u32) {
    let c = cover_scale(sw, sh, dw, dh) * max_scale.max(1.0) as f64;
    (((sw as f64 * c).round() as u32).max(1), ((sh as f64 * c).round() as u32).max(1))
}

/// Decodes video frames without FFmpeg, e.g. with AVFoundation on iOS or
/// `MediaMetadataRetriever` on Android (see `premiere-ffi`). When one is set
/// on a [`SourceStore`] it replaces the FFmpeg [`VideoReader`] for every
/// video source.
pub trait VideoFrameSource: Send + Sync {
    /// The frame of the video at `path` shown at `source_ms` (time inside the
    /// file), as straight RGBA, ideally `width`x`height` (any other size is
    /// resized to it). `Ok(None)` when the file has no frame there.
    fn frame(&self, path: &Path, source_ms: u64, width: u32, height: u32) -> Result<Option<RgbaImage>>;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ExternalFrameKey {
    video: VideoKey,
    index: u64,
}

/// Thread-safe cache of everything sources need. Shared by preview and export.
pub struct SourceStore {
    images: Mutex<Lru<ImageKey, Arc<SourceImage>>>,
    videos: Mutex<Vec<VideoSlot>>,
    video_source: RwLock<Option<Arc<dyn VideoFrameSource>>>,
    external_frames: Mutex<Lru<ExternalFrameKey, Arc<SourceImage>>>,
    infos: Mutex<HashMap<PathBuf, Option<MediaInfo>>>,
    failed: Mutex<HashSet<PathBuf>>,
    max_videos: usize,
}

impl std::fmt::Debug for SourceStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let img = self.images.lock().unwrap();
        f.debug_struct("SourceStore")
            .field("images", &img.len())
            .field("image_bytes", &img.bytes())
            .finish()
    }
}

impl Default for SourceStore {
    fn default() -> Self {
        Self::new(768 * 1024 * 1024)
    }
}

impl SourceStore {
    /// `budget_bytes` bounds the pre-scaled image cache.
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            images: Mutex::new(Lru::new(budget_bytes)),
            videos: Mutex::new(Vec::new()),
            video_source: RwLock::new(None),
            external_frames: Mutex::new(Lru::new(EXTERNAL_FRAME_BUDGET)),
            infos: Mutex::new(HashMap::new()),
            failed: Mutex::new(HashSet::new()),
            max_videos: 6,
        }
    }

    /// Decodes video through `source` instead of FFmpeg (`None` restores
    /// FFmpeg). Clears cached video frames and remembered failures.
    pub fn set_video_source(&self, source: Option<Arc<dyn VideoFrameSource>>) {
        *self.video_source.write().unwrap() = source;
        self.videos.lock().unwrap().clear();
        self.external_frames.lock().unwrap().clear();
        self.failed.lock().unwrap().clear();
    }

    pub fn has_video_source(&self) -> bool {
        self.video_source.read().unwrap().is_some()
    }

    pub fn clear(&self) {
        self.images.lock().unwrap().clear();
        self.videos.lock().unwrap().clear();
        self.external_frames.lock().unwrap().clear();
        self.infos.lock().unwrap().clear();
        self.failed.lock().unwrap().clear();
    }

    /// Cached [`probe`].
    pub fn info(&self, path: &Path) -> Option<MediaInfo> {
        if let Some(i) = self.infos.lock().unwrap().get(path) {
            return i.clone();
        }
        let info = probe(path).map_err(|e| log::warn!("probe {}: {e}", path.display())).ok();
        self.infos.lock().unwrap().insert(path.to_path_buf(), info.clone());
        info
    }

    /// A still image pre-scaled for `canvas` and `max_scale`.
    pub fn image(&self, path: &Path, canvas: &Canvas, max_scale: f32) -> Result<Arc<SourceImage>> {
        let key = ImageKey {
            path: path.to_path_buf(),
            canvas: (canvas.width, canvas.height),
            scale_q: (max_scale * 4.0).round() as u32,
        };
        if let Some(img) = self.images.lock().unwrap().get(&key) {
            return Ok(img);
        }
        // Decode outside the lock so other threads can use the cache.
        let rgba = load_image(path)?;
        let (sw, sh) = rgba.dimensions();
        let (tw, th) = prescale_size(sw, sh, canvas.width, canvas.height, max_scale);
        let mut data = rgba.into_raw();
        let opaque = crate::resize::premultiply_in_place(&mut data);
        let data = if (tw, th) == (sw, sh) {
            data
        } else {
            resize_rgba(&data, sw, sh, tw, th, true)
        };
        let img = Arc::new(SourceImage {
            width: tw,
            height: th,
            data,
            opaque,
        });
        self.images.lock().unwrap().insert(key, img.clone(), img.bytes());
        Ok(img)
    }

    /// The frame of a video at `source_ms`, pre-scaled for `canvas`.
    pub fn video_frame(
        &self,
        asset: &MediaAsset,
        source_ms: f64,
        canvas: &Canvas,
        max_scale: f32,
        fps: f64,
    ) -> Result<Option<Arc<SourceImage>>> {
        let (sw, sh) = match self.info(&asset.path) {
            Some(MediaInfo {
                width: Some(w),
                height: Some(h),
                ..
            }) => (w, h),
            _ => match (asset.width, asset.height) {
                (Some(w), Some(h)) => (w, h),
                _ => {
                    return Err(premiere_core::Error::Invalid(format!(
                        "unknown video size: {}",
                        asset.path.display()
                    )));
                }
            },
        };
        let (tw, th) = prescale_size(sw, sh, canvas.width, canvas.height, max_scale);
        // Even sizes keep FFmpeg's scaler on its fast paths.
        let (tw, th) = ((tw + 1) & !1, (th + 1) & !1);
        let key = VideoKey {
            path: asset.path.clone(),
            size: (tw, th),
            fps_milli: (fps * 1000.0).round() as u64,
        };
        let want = (source_ms.max(0.0) * fps / 1000.0 + 1e-6).floor() as u64;
        let external = self.video_source.read().unwrap().clone();
        if let Some(source) = external {
            return self.external_frame(source.as_ref(), &asset.path, key, want, fps);
        }
        let mut slots = self.videos.lock().unwrap();
        let pos = match slots.iter().position(|s| s.key == key) {
            Some(p) => p,
            None => {
                if slots.len() >= self.max_videos {
                    slots.remove(0);
                }
                slots.push(VideoSlot {
                    reader: VideoReader::open(&asset.path, tw, th, fps)?,
                    key,
                    last: None,
                });
                slots.len() - 1
            }
        };
        // Most recently used at the end.
        let mut slot = slots.remove(pos);
        let result = match &slot.last {
            Some((idx, img)) if *idx == want => Ok(Some(img.clone())),
            _ => slot.reader.frame_at(source_ms).map(|f| {
                f.map(|bytes| {
                    let img = Arc::new(SourceImage::from_straight(tw, th, bytes.to_vec()));
                    slot.last = Some((want, img.clone()));
                    img
                })
            }),
        };
        slots.push(slot);
        result
    }

    /// Frame `index` (on the `fps` grid) of a video through a [`VideoFrameSource`].
    fn external_frame(
        &self,
        source: &dyn VideoFrameSource,
        path: &Path,
        video: VideoKey,
        index: u64,
        fps: f64,
    ) -> Result<Option<Arc<SourceImage>>> {
        let (tw, th) = video.size;
        let key = ExternalFrameKey { video, index };
        if let Some(img) = self.external_frames.lock().unwrap().get(&key) {
            return Ok(Some(img));
        }
        let time_ms = (index as f64 * 1000.0 / fps).round() as u64;
        // Decode outside every lock: the source may be slow (platform decoder).
        let Some(frame) = source.frame(path, time_ms, tw, th)? else {
            return Ok(None);
        };
        let (fw, fh) = frame.dimensions();
        let data = if (fw, fh) == (tw, th) {
            frame.into_raw()
        } else {
            resize_rgba(frame.as_raw(), fw, fh, tw, th, false)
        };
        let img = Arc::new(SourceImage::from_straight(tw, th, data));
        self.external_frames.lock().unwrap().insert(key, img.clone(), img.bytes());
        Ok(Some(img))
    }

    fn resolve_layer(&self, project: &Project, layer: &mut LayerPlan, canvas: &Canvas, fps: f64) -> Result<()> {
        let asset = &project.assets[layer.asset_index];
        layer.source = match layer.kind {
            MediaKind::Image => Some(self.image(&asset.path, canvas, layer.max_scale)?),
            MediaKind::Video => self.video_frame(asset, layer.source_ms.unwrap_or(0.0), canvas, layer.max_scale, fps)?,
            MediaKind::Audio => None,
        };
        Ok(())
    }

    /// Fills the sources of every layer of `plan`.
    ///
    /// With `strict` the first failure is returned (export); otherwise
    /// failing sources are logged once, remembered and rendered as empty
    /// layers (preview keeps working while a file is missing).
    pub fn resolve(&self, project: &Project, plan: &mut FramePlan, canvas: &Canvas, fps: f64, strict: bool) -> Result<()> {
        for layer in plan.layers_mut() {
            let path = &project.assets[layer.asset_index].path;
            if !strict && self.failed.lock().unwrap().contains(path) {
                continue;
            }
            if let Err(e) = self.resolve_layer(project, layer, canvas, fps) {
                if strict {
                    return Err(premiere_core::Error::Invalid(format!("{}: {e}", path.display())));
                }
                log::warn!("cannot load {}: {e}", path.display());
                self.failed.lock().unwrap().insert(path.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_evicts_least_recent() {
        let mut l = Lru::new(100);
        l.insert("a", 1, 40);
        l.insert("b", 2, 40);
        assert_eq!(l.get(&"a"), Some(1));
        l.insert("c", 3, 40);
        assert_eq!(l.get(&"b"), None, "b was least recently used");
        assert_eq!(l.get(&"a"), Some(1));
        assert_eq!(l.bytes(), 80);
        l.insert("huge", 4, 1000);
        assert_eq!(l.len(), 1);
        assert_eq!(l.get(&"huge"), Some(4));
    }

    struct Solid(Mutex<Vec<u64>>);
    impl VideoFrameSource for Solid {
        fn frame(&self, _path: &Path, source_ms: u64, width: u32, height: u32) -> Result<Option<RgbaImage>> {
            self.0.lock().unwrap().push(source_ms);
            if source_ms > 10_000 {
                return Ok(None);
            }
            // Deliberately the wrong size: the store must resize.
            Ok(Some(RgbaImage::from_pixel(
                width / 2 + 1,
                height / 2 + 1,
                image::Rgba([0, 200, 0, 255]),
            )))
        }
    }

    #[test]
    fn external_video_source_replaces_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("clip.mp4");
        std::fs::write(&p, b"not really a video").unwrap();
        let mut asset = MediaAsset::from_path(&p).unwrap();
        asset.width = Some(640);
        asset.height = Some(360);
        let store = SourceStore::default();
        let source = Arc::new(Solid(Mutex::new(vec![])));
        store.set_video_source(Some(source.clone()));
        assert!(store.has_video_source());
        let canvas = Canvas {
            width: 320,
            height: 180,
            background: [0; 3],
        };
        let a = store.video_frame(&asset, 1000.0, &canvas, 1.0, 30.0).unwrap().unwrap();
        assert_eq!((a.width, a.height), (320, 180));
        assert!(a.opaque);
        // Same frame index: served from the cache.
        let b = store.video_frame(&asset, 1010.0, &canvas, 1.0, 30.0).unwrap().unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(*source.0.lock().unwrap(), vec![1000]);
        assert!(store.video_frame(&asset, 20_000.0, &canvas, 1.0, 30.0).unwrap().is_none());
    }

    #[test]
    fn prescale_and_image_cache() {
        assert_eq!(prescale_size(4000, 3000, 1920, 1080, 1.0), (1920, 1440));
        assert_eq!(prescale_size(4000, 3000, 1920, 1080, 1.5), (2880, 2160));
        assert_eq!(prescale_size(1000, 3000, 1080, 1920, 1.0), (1080, 3240));
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.png");
        image::RgbaImage::from_pixel(300, 200, image::Rgba([10, 20, 30, 255]))
            .save(&p)
            .unwrap();
        let store = SourceStore::default();
        let canvas = Canvas {
            width: 160,
            height: 90,
            background: [0; 3],
        };
        let a = store.image(&p, &canvas, 1.0).unwrap();
        let b = store.image(&p, &canvas, 1.0).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!((a.width, a.height), (160, 107));
        assert!(a.opaque);
    }
}
