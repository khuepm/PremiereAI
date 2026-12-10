//! PremiereAI video engine.
//!
//! Renders a [`premiere_core::Project`] into a video file and renders single
//! frames for the editor preview.
//!
//! Architecture (see `docs/engine-research.md`):
//! * an own Rust compositor ([`CpuCompositor`], behind the [`FrameCompositor`]
//!   trait so a wgpu backend can replace it) produces RGBA frames;
//! * frames are converted to the encoder's native pixel format in parallel
//!   and piped as raw video into an **FFmpeg subprocess** that encodes
//!   (VideoToolbox on macOS, NVENC/QSV/VAAPI after a self-test elsewhere,
//!   libx264/libx265/prores_ks as fallback) and muxes the music mix;
//! * FFmpeg / ffprobe are also used to probe and decode video sources, and
//!   to decode audio for waveforms and beat detection.
//!
//! All APIs are blocking. Long operations take a [`premiere_core::Progress`]
//! callback and a [`premiere_core::CancelToken`].
//!
//! Quick start:
//! ```no_run
//! use premiere_core::{CancelToken, ExportSettings, Project, no_progress};
//! # fn main() -> premiere_core::Result<()> {
//! let project = Project::load("demo.premiere".as_ref())?;
//! let report = premiere_engine::export(&project, &ExportSettings::default(), "out.mp4".as_ref(), no_progress(), CancelToken::new())?;
//! println!("{} frames at {:.1} fps with {}", report.frames, report.fps, report.encoder);
//! let mut preview = premiere_engine::PreviewRenderer::new();
//! let frame = preview.render_frame(&project, 1500, 640, 360)?;
//! # Ok(()) }
//! ```

pub mod audio;
pub mod cache;
pub mod color;
pub mod compositor;
pub mod decode;
pub mod encode;
mod export;
pub mod ffmpeg;
pub mod plan;
pub mod presets;
mod preview;
pub mod probe;
pub mod resize;

pub use audio::{detect_beats, waveform};
pub use cache::VideoFrameSource;
pub use compositor::{CpuCompositor, FrameCompositor, SourceImage};
pub use decode::{VideoReader, load_image, thumbnail, thumbnail_cached};
pub use encode::{EncoderCaps, EncoderChoice, Platform, select_encoder};
pub use export::{Engine, ExportReport, ExportStats, export, frame_count};
pub use ffmpeg::{FfmpegPaths, ffmpeg_available};
pub use image::RgbaImage;
pub use plan::{Active, ClipAt, active_clips};
pub use presets::auto_motion;
pub use preview::{PreviewRenderer, render_frame};
pub use probe::{MediaInfo, probe, probe_asset};

pub(crate) fn err(msg: impl Into<String>) -> premiere_core::Error {
    premiere_core::Error::Other(anyhow::anyhow!(msg.into()))
}
