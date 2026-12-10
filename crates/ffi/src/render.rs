//! Preview frames and the mobile export path.
//!
//! The Rust compositor renders every frame. On phones there is no FFmpeg:
//! * video sources are decoded by the platform through a
//!   [`VideoFrameProvider`] (AVAssetImageGenerator / MediaMetadataRetriever);
//! * export is driven by the platform: it opens an [`ExportSession`], pulls
//!   RGBA frames in order and encodes them (AVAssetWriter / MediaCodec +
//!   MediaMuxer). The engine's audio mix needs FFmpeg to decode audio, so it
//!   is not available here: the session lists the music clips
//!   ([`FfiMusicTrack`]) and the platform muxes the original music file.

use crate::error::{FfiError, FfiResult};
use crate::handle::ProjectHandle;
use crate::types::FfiAspectRatio;
use premiere_core::{AspectRatio, ExportSettings, MediaKind, Project, Resolution};
use premiere_engine::color::{PixelFormat, convert};
use premiere_engine::{Engine, RgbaImage, VideoFrameSource};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

/// Bytes of decoded, pre-scaled sources kept between frames (phones have
/// far less memory than the desktop's 768 MiB default).
const MOBILE_CACHE_BUDGET: usize = 256 * 1024 * 1024;

/// The process-wide engine: one source cache shared by every project and
/// by preview and export.
pub(crate) fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| Engine::with_cache_budget(MOBILE_CACHE_BUDGET))
}

/// A straight (non-premultiplied) RGBA8 image, row-major, `width * height * 4` bytes.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl From<RgbaImage> for FfiFrame {
    fn from(img: RgbaImage) -> Self {
        let (width, height) = img.dimensions();
        Self {
            width,
            height,
            rgba: img.into_raw(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiSize {
    pub width: u32,
    pub height: u32,
}

/// Decodes video frames for the compositor. Implemented natively
/// (AVAssetImageGenerator on iOS, MediaMetadataRetriever on Android).
///
/// Called from Rust worker threads, possibly several at once: the
/// implementation must be thread-safe and must not call back into a
/// `ProjectHandle`.
#[uniffi::export(with_foreign)]
pub trait VideoFrameProvider: Send + Sync {
    /// The frame of the video file at `path` displayed at `time_ms` (time
    /// inside the file), ideally scaled to `width`x`height` (other sizes are
    /// resized). `None` when the file cannot be decoded or has no frame there.
    fn frame_at(&self, path: String, time_ms: u64, width: u32, height: u32) -> Option<FfiFrame>;
}

struct ProviderAdapter(Arc<dyn VideoFrameProvider>);

impl VideoFrameSource for ProviderAdapter {
    fn frame(&self, path: &Path, source_ms: u64, width: u32, height: u32) -> premiere_core::Result<Option<RgbaImage>> {
        let Some(f) = self.0.frame_at(path.to_string_lossy().into_owned(), source_ms, width, height) else {
            return Ok(None);
        };
        let expected = f.width as usize * f.height as usize * 4;
        if f.width == 0 || f.height == 0 || f.rgba.len() != expected {
            return Err(premiere_core::Error::Invalid(format!(
                "video frame provider returned {} bytes for {}x{}",
                f.rgba.len(),
                f.width,
                f.height
            )));
        }
        Ok(RgbaImage::from_raw(f.width, f.height, f.rgba))
    }
}

/// Installs the platform video decoder. Call once at start-up, before any
/// project with video clips is rendered.
#[uniffi::export]
pub fn set_video_frame_provider(provider: Arc<dyn VideoFrameProvider>) {
    engine().store().set_video_source(Some(Arc::new(ProviderAdapter(provider))));
}

/// Removes the platform video decoder (video clips then need FFmpeg, i.e.
/// they render as background on phones).
#[uniffi::export]
pub fn clear_video_frame_provider() {
    engine().store().set_video_source(None);
}

/// True when this build can find and run FFmpeg (desktop builds only).
#[uniffi::export]
pub fn ffmpeg_available() -> bool {
    premiere_engine::ffmpeg_available()
}

/// A thumbnail of a still image fitted within `max_side` (EXIF orientation
/// applied). Videos are thumbnailed by the platform.
#[uniffi::export]
pub fn image_thumbnail(path: String, max_side: u32) -> FfiResult<FfiFrame> {
    let asset = premiere_core::MediaAsset::from_path(&path)?;
    if asset.kind != MediaKind::Image {
        return Err(FfiError::Unsupported(format!("{} is not a still image", asset.name)));
    }
    Ok(premiere_engine::thumbnail(&asset, max_side)?.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiResolution {
    Hd720,
    Hd1080,
    Uhd4k,
}

impl From<FfiResolution> for Resolution {
    fn from(r: FfiResolution) -> Self {
        match r {
            FfiResolution::Hd720 => Self::Hd720,
            FfiResolution::Hd1080 => Self::Hd1080,
            FfiResolution::Uhd4k => Self::Uhd4k,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiExportSettings {
    pub aspect: FfiAspectRatio,
    pub resolution: FfiResolution,
    /// 1..=120
    pub fps: u32,
}

/// A music clip the platform muxer has to place under the video. The
/// platform plays `path` from `source_in_ms`, starting at `start_ms` on the
/// timeline, for `duration_ms` (or until the video ends), at `volume`
/// (linear gain), with fades, looping when `looped` is set.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiMusicTrack {
    pub path: String,
    pub start_ms: u64,
    pub source_in_ms: u64,
    pub duration_ms: Option<u64>,
    pub volume: f32,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
    pub looped: bool,
}

/// Frames rendered per batch (in parallel) by [`ExportSession::render_frame`].
const EXPORT_BATCH: u64 = 8;

struct Batch {
    first: u64,
    frames: Vec<Vec<u8>>,
}

/// A render of a frozen copy of the project, frame by frame, for a native
/// encoder. Frames are rendered in parallel batches; request them in order
/// (`0..frame_count()`) for best speed.
#[derive(uniffi::Object)]
pub struct ExportSession {
    project: Project,
    width: u32,
    height: u32,
    fps: u32,
    frames: u64,
    batch: Mutex<Option<Batch>>,
}

#[uniffi::export]
impl ExportSession {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn fps(&self) -> u32 {
        self.fps
    }

    pub fn frame_count(&self) -> u64 {
        self.frames
    }

    /// Length of the encoded video (frame count / fps).
    pub fn duration_ms(&self) -> u64 {
        (self.frames as f64 * 1000.0 / self.fps as f64).round() as u64
    }

    /// Presentation time of frame `index` in microseconds.
    pub fn frame_time_us(&self, index: u64) -> u64 {
        index * 1_000_000 / self.fps as u64
    }

    /// Music clips to mux under the video (audible ones only).
    pub fn music_tracks(&self) -> Vec<FfiMusicTrack> {
        let video_ms = self.duration_ms();
        self.project
            .timeline
            .music
            .iter()
            .filter(|m| m.volume > 0.0 && m.start_ms < video_ms)
            .filter_map(|m| {
                let asset = self.project.asset(&m.asset_id)?;
                Some(FfiMusicTrack {
                    path: asset.path.to_string_lossy().into_owned(),
                    start_ms: m.start_ms,
                    source_in_ms: m.source_in_ms,
                    duration_ms: m.duration_ms,
                    volume: m.volume,
                    fade_in_ms: m.fade_in_ms,
                    fade_out_ms: m.fade_out_ms,
                    looped: m.looped,
                })
            })
            .collect()
    }

    /// The RGBA8 pixels (`width * height * 4` bytes, straight alpha, always
    /// opaque) of frame `index`.
    pub fn render_frame(&self, index: u64) -> FfiResult<Vec<u8>> {
        if index >= self.frames {
            return Err(FfiError::Invalid(format!("frame {index} out of range (0..{})", self.frames)));
        }
        let mut guard = self.batch.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(b) = guard.as_mut()
            && index >= b.first
            && index < b.first + b.frames.len() as u64
            // Empty: already handed out (a repeated request renders again).
            && !b.frames[(index - b.first) as usize].is_empty()
        {
            return Ok(std::mem::take(&mut b.frames[(index - b.first) as usize]));
        }
        let end = (index + EXPORT_BATCH).min(self.frames);
        let mut frames = Vec::with_capacity((end - index) as usize);
        engine().render_frames(&self.project, self.width, self.height, self.fps, index..end, |_, rgba| {
            frames.push(rgba.to_vec())
        })?;
        let first = std::mem::take(&mut frames[0]);
        *guard = Some(Batch { first: index, frames });
        Ok(first)
    }

    /// Frame `index` in an encoder input layout (see [`FfiPixelFormat`]).
    /// YUV output is BT.709 limited range; tag the encoder accordingly.
    pub fn render_frame_as(&self, index: u64, format: FfiPixelFormat) -> FfiResult<Vec<u8>> {
        let rgba = self.render_frame(index)?;
        let fmt = match format {
            FfiPixelFormat::Rgba => return Ok(rgba),
            FfiPixelFormat::I420 => PixelFormat::Yuv420p,
            FfiPixelFormat::Nv12 => PixelFormat::Nv12,
        };
        let mut out = Vec::new();
        convert(&rgba, self.width, self.height, fmt, &mut out);
        Ok(out)
    }
}

/// Pixel layouts [`ExportSession::render_frame_as`] can produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPixelFormat {
    /// Packed RGBA8, `w*h*4` bytes.
    Rgba,
    /// Planar 4:2:0: Y (`w*h`), then U, then V (`w/2*h/2` each). For MediaCodec.
    I420,
    /// Semi-planar 4:2:0: Y, then interleaved UV. For CVPixelBuffer
    /// `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange`.
    Nv12,
}

#[uniffi::export]
impl ProjectHandle {
    /// Pixel size of a frame of this project's aspect ratio whose short side is `short_side`.
    pub fn frame_size(&self, short_side: u32) -> FfiSize {
        let aspect: AspectRatio = self.aspect().into();
        let (width, height) = aspect.dimensions(short_side.max(2));
        FfiSize { width, height }
    }

    /// Renders the frame at `time_ms` (RGBA8, `width`x`height`). Sources that
    /// cannot be loaded render as background. Blocking: call off the UI thread.
    pub fn render_frame(&self, time_ms: u64, width: u32, height: u32) -> FfiResult<FfiFrame> {
        let project = self.snapshot();
        Ok(engine().render_frame(&project, time_ms, width, height)?.into())
    }

    /// Freezes the current project for a native export (see [`ExportSession`]).
    /// Fails when the timeline is empty or a clip's file is missing.
    pub fn start_export(&self, settings: FfiExportSettings) -> FfiResult<Arc<ExportSession>> {
        let project = self.snapshot();
        if project.timeline.clips.is_empty() {
            return Err(FfiError::Invalid("the timeline is empty".into()));
        }
        if !(1..=120).contains(&settings.fps) {
            return Err(FfiError::Invalid(format!("fps {} out of range 1..=120", settings.fps)));
        }
        for clip in &project.timeline.clips {
            let ids = std::iter::once(&clip.asset_id).chain(clip.overlays.iter().map(|o| &o.asset_id));
            for id in ids {
                let asset = project.asset(id).ok_or_else(|| FfiError::NotFound(format!("asset {id}")))?;
                if !asset.path.is_file() {
                    return Err(FfiError::Io(format!("missing media file: {}", asset.path.display())));
                }
            }
        }
        let export = ExportSettings {
            aspect: settings.aspect.into(),
            resolution: settings.resolution.into(),
            fps: settings.fps,
            ..Default::default()
        };
        let (width, height) = export.dimensions();
        let frames = premiere_engine::frame_count(project.timeline.duration_ms(), settings.fps);
        Ok(Arc::new(ExportSession {
            project,
            width,
            height,
            fps: settings.fps,
            frames,
            batch: Mutex::new(None),
        }))
    }
}
