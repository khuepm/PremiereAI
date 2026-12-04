//! Decoding: still images (EXIF-aware), video frames through an FFmpeg
//! rawvideo pipe, and thumbnails.

use crate::err;
use crate::ffmpeg::{FfmpegPaths, run, secs};
use crate::resize::{fit_within, resize_rgba};
use image::{DynamicImage, ImageDecoder, RgbaImage};
use premiere_core::{MediaAsset, MediaKind, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};

/// Decodes a still image to straight RGBA, applying its EXIF orientation.
/// Formats the `image` crate cannot read (HEIC, TIFF, ...) are decoded by FFmpeg.
pub fn load_image(path: &Path) -> Result<RgbaImage> {
    match load_with_image_crate(path) {
        Ok(img) => Ok(img),
        Err(e) => {
            log::debug!("image crate failed on {}: {e}; trying ffmpeg", path.display());
            load_with_ffmpeg(path, None, None)
        }
    }
}

fn load_with_image_crate(path: &Path) -> Result<RgbaImage> {
    let reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(|e| err(e.to_string()))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| err(e.to_string()))?;
    img.apply_orientation(orientation);
    Ok(img.into_rgba8())
}

/// One frame through FFmpeg as PNG (keeps alpha), optionally at `seek_ms`
/// and fitted within `max_side`.
fn load_with_ffmpeg(path: &Path, seek_ms: Option<u64>, max_side: Option<u32>) -> Result<RgbaImage> {
    let tools = FfmpegPaths::get()?;
    let mut cmd = tools.ffmpeg_cmd();
    if let Some(ms) = seek_ms {
        cmd.args(["-ss", &secs(ms as f64)]);
    }
    cmd.arg("-i").arg(path).args(["-frames:v", "1", "-an"]);
    if let Some(m) = max_side {
        cmd.args([
            "-vf",
            &format!("scale=w={m}:h={m}:force_original_aspect_ratio=decrease:force_divisible_by=2"),
        ]);
    }
    cmd.args(["-f", "image2pipe", "-c:v", "png", "-pix_fmt", "rgba", "-"]);
    let out = run(cmd)?;
    if out.stdout.is_empty() {
        return Err(err(format!("ffmpeg produced no frame for {}", path.display())));
    }
    Ok(image::load_from_memory(&out.stdout).map_err(|e| err(e.to_string()))?.into_rgba8())
}

/// Sequential reader of RGBA frames from a video file, scaled by FFmpeg to
/// a fixed size and resampled to a fixed frame rate.
///
/// Reading forward is cheap (frames are streamed); seeking backwards or far
/// ahead restarts FFmpeg at the requested position (`-ss` before `-i`, which
/// is a fast keyframe seek followed by accurate decoding).
pub struct VideoReader {
    path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    child: Option<(Child, ChildStdout)>,
    /// Source time (ms) of the stream start.
    start_ms: f64,
    /// Index (relative to `start_ms`) of the next frame the pipe will yield.
    next_index: u64,
    last: Option<(u64, Vec<u8>)>,
    eof: bool,
}

impl std::fmt::Debug for VideoReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoReader")
            .field("path", &self.path)
            .field("size", &(self.width, self.height))
            .field("fps", &self.fps)
            .finish()
    }
}

/// How far ahead (in frames) we read through instead of re-seeking.
const MAX_SKIP_FRAMES: u64 = 90;

impl VideoReader {
    /// Opens `path`, delivering `width`x`height` frames (aspect-fill crop
    /// is *not* applied: the caller passes a size with the source aspect).
    pub fn open(path: &Path, width: u32, height: u32, fps: f64) -> Result<Self> {
        FfmpegPaths::get()?;
        Ok(Self {
            path: path.to_path_buf(),
            width: width.max(2),
            height: height.max(2),
            fps: if fps > 0.0 { fps } else { 30.0 },
            child: None,
            start_ms: 0.0,
            next_index: 0,
            last: None,
            eof: false,
        })
    }

    fn frame_len(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    fn spawn(&mut self, start_ms: f64) -> Result<()> {
        self.close();
        let tools = FfmpegPaths::get()?;
        let mut cmd = tools.ffmpeg_cmd();
        if cfg!(target_os = "macos") {
            // Hardware decode; FFmpeg falls back to software if unsupported.
            cmd.args(["-hwaccel", "videotoolbox"]);
        }
        if start_ms > 0.0 {
            cmd.args(["-ss", &secs(start_ms)]);
        }
        cmd.arg("-i").arg(&self.path).args([
            "-an",
            "-sn",
            "-vf",
            &format!("fps={},scale={}:{}:flags=bicubic", self.fps, self.width, self.height),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ]);
        let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let stdout = child.stdout.take().ok_or_else(|| err("no ffmpeg stdout"))?;
        self.child = Some((child, stdout));
        self.start_ms = start_ms;
        self.next_index = 0;
        self.eof = false;
        Ok(())
    }

    fn close(&mut self) {
        if let Some((mut child, _)) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Reads the next frame of the pipe into a new buffer.
    fn read_next(&mut self) -> Result<Option<Vec<u8>>> {
        let len = self.frame_len();
        let Some((_, stdout)) = self.child.as_mut() else { return Ok(None) };
        let mut buf = vec![0u8; len];
        let mut filled = 0;
        while filled < len {
            let n = stdout.read(&mut buf[filled..])?;
            if n == 0 {
                self.eof = true;
                return Ok(None);
            }
            filled += n;
        }
        self.next_index += 1;
        Ok(Some(buf))
    }

    /// The frame displayed at source time `time_ms` (straight RGBA), or
    /// `None` when the source has no frame there (and none was read before).
    /// Past the end of the file the last frame is held.
    pub fn frame_at(&mut self, time_ms: f64) -> Result<Option<&[u8]>> {
        let frame_ms = 1000.0 / self.fps;
        // Frame number of the request on the fixed-rate grid.
        let want = (time_ms.max(0.0) / frame_ms + 1e-6).floor() as u64;
        let held = matches!(&self.last, Some((idx, _)) if *idx == want);
        if !held {
            let base = (self.start_ms / frame_ms).round() as u64;
            let pos = base + self.next_index;
            let past_end = self.eof && want >= pos;
            if !past_end && (self.child.is_none() || want < pos || want > pos + MAX_SKIP_FRAMES) {
                self.spawn(want as f64 * frame_ms)?;
            }
            let base = (self.start_ms / frame_ms).round() as u64;
            while !self.eof && base + self.next_index <= want {
                match self.read_next()? {
                    Some(buf) => self.last = Some((base + self.next_index - 1, buf)),
                    None => break,
                }
            }
        }
        Ok(self.last.as_ref().map(|(_, b)| b.as_slice()))
    }
}

impl Drop for VideoReader {
    fn drop(&mut self) {
        self.close();
    }
}

/// A thumbnail fitted within `max_side` (straight RGBA). Videos use a frame
/// one second in (or the middle of short clips); audio files render a
/// waveform strip.
pub fn thumbnail(asset: &MediaAsset, max_side: u32) -> Result<RgbaImage> {
    let max_side = max_side.max(8);
    match asset.kind {
        MediaKind::Image => {
            let img = load_image(&asset.path)?;
            let (w, h) = img.dimensions();
            let (tw, th) = fit_within(w, h, max_side);
            let data = resize_rgba(img.as_raw(), w, h, tw, th, false);
            Ok(RgbaImage::from_raw(tw, th, data).expect("sized buffer"))
        }
        MediaKind::Video => {
            let seek = asset.duration_ms.map(|d| (d / 2).min(1000)).unwrap_or(0);
            load_with_ffmpeg(&asset.path, Some(seek), Some(max_side)).or_else(|_| load_with_ffmpeg(&asset.path, None, Some(max_side)))
        }
        MediaKind::Audio => {
            let (w, h) = (max_side, (max_side / 3).max(8));
            let peaks = crate::audio::waveform(&asset.path, w as usize)?;
            Ok(waveform_image(&peaks, w, h))
        }
    }
}

fn waveform_image(peaks: &[f32], w: u32, h: u32) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(w, h, image::Rgba([24, 24, 28, 255]));
    let mid = h as f32 / 2.0;
    for (x, p) in peaks.iter().take(w as usize).enumerate() {
        let half = (p.clamp(0.0, 1.0) * mid).max(0.5);
        for y in (mid - half).floor() as u32..((mid + half).ceil() as u32).min(h) {
            img.put_pixel(x as u32, y, image::Rgba([186, 158, 255, 255]));
        }
    }
    img
}

/// Default thumbnail cache directory (`<cache>/PremiereAI/thumbnails`).
pub fn default_thumbnail_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("PremiereAI")
        .join("thumbnails")
}

/// Renders (or reuses) a thumbnail on disk and returns its path. The file
/// name is derived from the source path, size, mtime and `max_side`, so a
/// modified source gets a fresh thumbnail. JPEG for opaque media, PNG when
/// the asset has alpha. `cache_dir = None` uses [`default_thumbnail_dir`].
pub fn thumbnail_cached(asset: &MediaAsset, max_side: u32, cache_dir: Option<&Path>) -> Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    let dir = cache_dir.map(Path::to_path_buf).unwrap_or_else(default_thumbnail_dir);
    std::fs::create_dir_all(&dir)?;
    let meta = std::fs::metadata(&asset.path)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    asset.path.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    max_side.hash(&mut h);
    let ext = if asset.has_alpha { "png" } else { "jpg" };
    let path = dir.join(format!("{:016x}.{ext}", h.finish()));
    if path.is_file() {
        return Ok(path);
    }
    let img = thumbnail(asset, max_side)?;
    let tmp = path.with_extension(format!("{ext}.tmp"));
    let res = if asset.has_alpha {
        img.save_with_format(&tmp, image::ImageFormat::Png)
    } else {
        DynamicImage::ImageRgba8(img)
            .into_rgb8()
            .save_with_format(&tmp, image::ImageFormat::Jpeg)
    };
    res.map_err(|e| err(e.to_string()))?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_free_png_and_thumbnail_cache() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.png");
        RgbaImage::from_fn(400, 200, |x, _| image::Rgba([(x % 256) as u8, 0, 0, 255]))
            .save(&p)
            .unwrap();
        let img = load_image(&p).unwrap();
        assert_eq!(img.dimensions(), (400, 200));
        let asset = MediaAsset::from_path(&p).unwrap();
        let t = thumbnail(&asset, 100).unwrap();
        assert_eq!(t.dimensions(), (100, 50));
        let cache = dir.path().join("cache");
        let a = thumbnail_cached(&asset, 64, Some(&cache)).unwrap();
        let b = thumbnail_cached(&asset, 64, Some(&cache)).unwrap();
        assert_eq!(a, b);
        assert!(a.extension().unwrap() == "jpg");
        assert_eq!(image::image_dimensions(&a).unwrap(), (64, 32));
    }

    #[test]
    fn applies_exif_orientation() {
        // Minimal JPEG with an EXIF Orientation=6 (rotate 90 CW) APP1 segment.
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain.jpg");
        image::RgbImage::from_pixel(40, 20, image::Rgb([200, 10, 10])).save(&plain).unwrap();
        let jpeg = std::fs::read(&plain).unwrap();
        let exif: Vec<u8> = {
            let mut tiff = b"MM\x00\x2a\x00\x00\x00\x08\x00\x01".to_vec();
            tiff.extend_from_slice(&[0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00]);
            tiff.extend_from_slice(&[0, 0, 0, 0]);
            let mut seg = b"Exif\x00\x00".to_vec();
            seg.extend_from_slice(&tiff);
            let mut app1 = vec![0xFF, 0xE1];
            app1.extend_from_slice(&((seg.len() + 2) as u16).to_be_bytes());
            app1.extend_from_slice(&seg);
            app1
        };
        let mut rotated = jpeg[..2].to_vec();
        rotated.extend_from_slice(&exif);
        rotated.extend_from_slice(&jpeg[2..]);
        let p = dir.path().join("rot.jpg");
        std::fs::write(&p, rotated).unwrap();
        assert_eq!(load_image(&p).unwrap().dimensions(), (20, 40));
        assert_eq!(crate::probe(&p).unwrap().width, Some(20));
    }
}
