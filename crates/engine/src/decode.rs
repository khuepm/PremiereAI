//! Decoding: still images (EXIF-aware), video frames through an FFmpeg
//! rawvideo pipe, and thumbnails.

use crate::encode::Platform;
use crate::err;
use crate::ffmpeg::{FfmpegPaths, run, secs};
use crate::resize::{fit_within, resize_rgba};
use image::{DynamicImage, ImageDecoder, RgbaImage};
use premiere_core::{MediaAsset, MediaKind, Result};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Parses `ffmpeg -hwaccels`.
pub fn parse_hwaccels(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(str::trim)
        .skip_while(|l| !l.ends_with(':'))
        .skip(1)
        .filter(|l| !l.is_empty() && !l.contains(' '))
        .map(str::to_string)
        .collect()
}

/// Hardware decoders of the local FFmpeg build (`ffmpeg -hwaccels`, run once
/// per process; empty if it cannot be run).
pub fn detect_hwaccels() -> &'static BTreeSet<String> {
    static HW: OnceLock<BTreeSet<String>> = OnceLock::new();
    HW.get_or_init(|| {
        let Ok(tools) = FfmpegPaths::get() else { return BTreeSet::new() };
        let mut cmd = tools.ffmpeg_cmd();
        cmd.arg("-hwaccels");
        run(cmd)
            .map(|o| parse_hwaccels(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    })
}

static HARDWARE_DECODE: AtomicBool = AtomicBool::new(true);

/// Enables or disables hardware video decoding for readers spawned from now
/// on (default: enabled). Used by the benchmark to compare both paths.
pub fn set_hardware_decode(enabled: bool) {
    HARDWARE_DECODE.store(enabled, Ordering::Relaxed);
}

/// The `-hwaccel` method for video sources on `platform`, given the methods
/// the FFmpeg build offers. Only VideoToolbox is used: on Apple Silicon it
/// decodes H.264/HEVC/ProRes on the media engine and FFmpeg downloads the
/// frames to system memory for the scaler. CUDA/VAAPI/QSV decoders need a
/// device and a GPU→CPU copy that rarely pays off for short phone clips, so
/// other platforms decode in software.
pub fn decode_hwaccel(platform: Platform, available: &BTreeSet<String>, enabled: bool) -> Option<&'static str> {
    (enabled && platform == Platform::MacOs && available.contains("videotoolbox")).then_some("videotoolbox")
}

/// FFmpeg arguments of a [`VideoReader`] stream: `-hwaccel` (if any) and
/// `-ss` before `-i`, then fps resampling and scaling to `w`x`h` RGBA.
pub fn reader_args(hwaccel: Option<&str>, start_ms: f64, path: &Path, fps: f64, w: u32, h: u32) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    if let Some(hw) = hwaccel {
        // Unsupported codecs fall back to software inside FFmpeg; a failed
        // device init is caught by the reader (no frames → retry).
        a.extend(["-hwaccel".into(), hw.into()]);
    }
    if start_ms > 0.0 {
        a.extend(["-ss".into(), secs(start_ms).into()]);
    }
    a.push("-i".into());
    a.push(path.into());
    let vf = format!("fps={fps},scale={w}:{h}:flags=bicubic");
    for s in ["-an", "-sn", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "-"] {
        a.push(s.into());
    }
    a
}

/// Sequential reader of RGBA frames from a video file, scaled by FFmpeg to
/// a fixed size and resampled to a fixed frame rate.
///
/// Reading forward is cheap (frames are streamed); seeking backwards or far
/// ahead restarts FFmpeg at the requested position (`-ss` before `-i`, which
/// is a fast keyframe seek followed by accurate decoding).
///
/// On macOS the stream is decoded with `-hwaccel videotoolbox` when the
/// FFmpeg build has it. If a hardware stream ends before its first frame,
/// the reader logs it and decodes in software from then on.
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
    /// Buffer of the frame before `last`, reused for the next read.
    spare: Vec<u8>,
    eof: bool,
    /// `-hwaccel` of the current stream.
    hwaccel: Option<&'static str>,
    /// Hardware decoding failed once for this file.
    hw_failed: bool,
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
            spare: Vec::new(),
            eof: false,
            hwaccel: None,
            hw_failed: false,
        })
    }

    /// The hardware decoder of the current stream (`videotoolbox`), if any.
    pub fn hwaccel(&self) -> Option<&'static str> {
        self.hwaccel
    }

    fn frame_len(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    fn spawn(&mut self, start_ms: f64) -> Result<()> {
        self.close();
        let tools = FfmpegPaths::get()?;
        let enabled = HARDWARE_DECODE.load(Ordering::Relaxed) && !self.hw_failed;
        self.hwaccel = decode_hwaccel(Platform::current(), detect_hwaccels(), enabled);
        let mut cmd = tools.ffmpeg_cmd();
        cmd.args(reader_args(self.hwaccel, start_ms, &self.path, self.fps, self.width, self.height));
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

    /// Reads the next frame of the pipe into the spare buffer. A hardware
    /// stream that ends before its first frame is restarted in software.
    fn read_next(&mut self) -> Result<Option<Vec<u8>>> {
        match self.read_pipe()? {
            None if self.hwaccel.is_some() && self.next_index == 0 => {
                let hw = self.hwaccel.unwrap_or_default();
                self.hw_failed = true;
                self.spawn(self.start_ms)?;
                let r = self.read_pipe()?;
                if r.is_some() {
                    log::warn!("{hw} decode of {} produced no frames; decoding it in software", self.path.display());
                } else {
                    // Nothing to decode here (e.g. past the end): not a
                    // hardware failure.
                    self.hw_failed = false;
                }
                Ok(r)
            }
            r => Ok(r),
        }
    }

    fn read_pipe(&mut self) -> Result<Option<Vec<u8>>> {
        let len = self.frame_len();
        let Some((_, stdout)) = self.child.as_mut() else { return Ok(None) };
        let mut buf = std::mem::take(&mut self.spare);
        buf.resize(len, 0);
        let mut filled = 0;
        while filled < len {
            let n = stdout.read(&mut buf[filled..])?;
            if n == 0 {
                self.eof = true;
                self.spare = buf;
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
                    Some(buf) => {
                        if let Some((_, old)) = self.last.replace((base + self.next_index - 1, buf)) {
                            self.spare = old;
                        }
                    }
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
    fn hwaccel_detection_and_reader_arguments() {
        let mac = "Hardware acceleration methods:\nvideotoolbox\n\n";
        let linux = "Hardware acceleration methods:\nvdpau\ncuda\nvaapi\n";
        let (mac, linux) = (parse_hwaccels(mac), parse_hwaccels(linux));
        assert_eq!(mac.iter().collect::<Vec<_>>(), ["videotoolbox"]);
        assert_eq!(linux.len(), 3);
        assert!(parse_hwaccels("").is_empty());
        assert_eq!(decode_hwaccel(Platform::MacOs, &mac, true), Some("videotoolbox"));
        assert_eq!(decode_hwaccel(Platform::MacOs, &mac, false), None, "disabled / failed before");
        assert_eq!(decode_hwaccel(Platform::MacOs, &linux, true), None, "FFmpeg built without VT");
        assert_eq!(decode_hwaccel(Platform::Linux, &linux, true), None);
        assert_eq!(decode_hwaccel(Platform::Windows, &mac, true), None);

        let s = |a: Vec<OsString>| a.iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        let hw = s(reader_args(Some("videotoolbox"), 1500.0, Path::new("in.mov"), 30.0, 640, 360));
        assert_eq!(
            hw,
            "-hwaccel videotoolbox -ss 1.500 -i in.mov -an -sn -vf fps=30,scale=640:360:flags=bicubic -f rawvideo -pix_fmt rgba -"
        );
        let sw = s(reader_args(None, 0.0, Path::new("in.mov"), 29.97, 640, 360));
        assert!(sw.starts_with("-i in.mov") && sw.contains("fps=29.97,"), "{sw}");
    }

    #[test]
    fn video_reader_streams_and_reuses_buffers() {
        let Ok(tools) = FfmpegPaths::get() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("clip.mkv");
        let mut cmd = tools.ffmpeg_cmd();
        cmd.args(["-f", "lavfi", "-i", "testsrc2=size=160x90:rate=30:duration=1", "-c:v", "ffv1", "-y"])
            .arg(&p);
        run(cmd).unwrap();
        let mut r = VideoReader::open(&p, 80, 46, 30.0).unwrap();
        assert!(r.frame_at(0.0).unwrap().is_some());
        assert_eq!(r.hwaccel(), decode_hwaccel(Platform::current(), detect_hwaccels(), true));
        let first = r.frame_at(0.0).unwrap().unwrap().to_vec();
        let f5 = r.frame_at(5.0 * 1000.0 / 30.0).unwrap().unwrap().to_vec();
        assert_eq!(f5.len(), 80 * 46 * 4);
        assert_ne!(first, f5, "testsrc2 moves");
        // Two buffers alternate: `last` and `spare`.
        assert_eq!(r.spare.len(), 80 * 46 * 4);
        // Past the end the last frame is held.
        assert!(r.frame_at(5000.0).unwrap().is_some());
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
