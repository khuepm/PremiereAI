//! Media probing (dimensions, duration, frame rate, audio/alpha presence).

use crate::err;
use crate::ffmpeg::{FfmpegPaths, run};
use image::ImageDecoder;
use image::metadata::Orientation;
use premiere_core::{MediaAsset, MediaKind, Result};
use serde_json::Value;
use std::path::Path;

/// Technical information about a media file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaInfo {
    pub kind: Option<MediaKind>,
    /// `None` for still images.
    pub duration_ms: Option<u64>,
    /// Display width (after EXIF / rotation metadata is applied).
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f32>,
    pub has_audio: bool,
    pub has_alpha: bool,
    /// Codec of the primary stream (`h264`, `png`, `aac` ...), when known.
    pub codec: Option<String>,
}

/// Probes a media file. Still images are read with the `image` crate (fast,
/// honours EXIF orientation); everything else (and image formats the crate
/// cannot decode, e.g. HEIC) goes through `ffprobe`.
pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.exists() {
        return Err(premiere_core::Error::Invalid(format!("file not found: {}", path.display())));
    }
    let kind = MediaKind::from_path(path);
    if kind == Some(MediaKind::Image)
        && let Ok(info) = probe_image(path)
    {
        return Ok(info);
    }
    probe_ffprobe(path, kind)
}

/// Probes `asset.path` and fills duration, dimensions and `has_alpha`.
pub fn probe_asset(asset: &mut MediaAsset) -> Result<MediaInfo> {
    let info = probe(&asset.path)?;
    if let Some(kind) = info.kind {
        asset.kind = kind;
    }
    asset.duration_ms = info.duration_ms.or(asset.duration_ms);
    asset.width = info.width.or(asset.width);
    asset.height = info.height.or(asset.height);
    asset.has_alpha = info.has_alpha;
    Ok(info)
}

fn probe_image(path: &Path) -> Result<MediaInfo> {
    let mut decoder = image::ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()
        .map_err(|e| err(format!("{}: {e}", path.display())))?;
    let (mut w, mut h) = decoder.dimensions();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    if swaps_axes(orientation) {
        std::mem::swap(&mut w, &mut h);
    }
    Ok(MediaInfo {
        kind: Some(MediaKind::Image),
        duration_ms: None,
        width: Some(w),
        height: Some(h),
        fps: None,
        has_audio: false,
        has_alpha: decoder.color_type().has_alpha(),
        codec: None,
    })
}

pub(crate) fn swaps_axes(o: Orientation) -> bool {
    matches!(
        o,
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
    )
}

fn probe_ffprobe(path: &Path, kind_hint: Option<MediaKind>) -> Result<MediaInfo> {
    let tools = FfmpegPaths::get()?;
    let mut cmd = tools.ffprobe_cmd();
    cmd.args(["-print_format", "json", "-show_format", "-show_streams"]).arg(path);
    let out = run(cmd)?;
    let json: Value = serde_json::from_slice(&out.stdout)?;
    Ok(parse_ffprobe(&json, kind_hint))
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn rational(v: &Value) -> Option<f32> {
    let s = v.as_str()?;
    let (a, b) = s.split_once('/').unwrap_or((s, "1"));
    let (a, b): (f32, f32) = (a.parse().ok()?, b.parse().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

/// Interprets `ffprobe -show_format -show_streams` JSON.
pub(crate) fn parse_ffprobe(json: &Value, kind_hint: Option<MediaKind>) -> MediaInfo {
    let streams = json["streams"].as_array().cloned().unwrap_or_default();
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64() != Some(1));
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let format_name = json["format"]["format_name"].as_str().unwrap_or("");
    let is_still = format_name.ends_with("_pipe") || format_name == "image2" || kind_hint == Some(MediaKind::Image);

    let mut info = MediaInfo {
        has_audio: audio.is_some(),
        ..Default::default()
    };
    if let Some(v) = video {
        let (mut w, mut h) = (v["width"].as_u64().map(|x| x as u32), v["height"].as_u64().map(|x| x as u32));
        let rotation = v["tags"]["rotate"]
            .as_str()
            .and_then(|r| r.parse::<i64>().ok())
            .or_else(|| {
                v["side_data_list"]
                    .as_array()
                    .and_then(|l| l.iter().find_map(|sd| sd["rotation"].as_i64()))
            })
            .unwrap_or(0);
        if rotation.rem_euclid(180) == 90 {
            std::mem::swap(&mut w, &mut h);
        }
        info.width = w;
        info.height = h;
        let pix = v["pix_fmt"].as_str().unwrap_or("");
        info.has_alpha = pix.starts_with("yuva")
            || pix.starts_with("rgba")
            || pix.starts_with("bgra")
            || pix.starts_with("argb")
            || pix.starts_with("abgr")
            || pix.starts_with("gbrap")
            || pix.starts_with("ya");
        info.codec = v["codec_name"].as_str().map(str::to_string);
        if !is_still {
            info.fps = rational(&v["avg_frame_rate"]).or_else(|| rational(&v["r_frame_rate"]));
        }
    } else if let Some(a) = audio {
        info.codec = a["codec_name"].as_str().map(str::to_string);
    }
    info.kind = if video.is_some() && is_still {
        Some(MediaKind::Image)
    } else if video.is_some() {
        Some(MediaKind::Video)
    } else if audio.is_some() {
        Some(MediaKind::Audio)
    } else {
        kind_hint
    };
    if info.kind != Some(MediaKind::Image) {
        let dur = num(&json["format"]["duration"])
            .or_else(|| video.and_then(|v| num(&v["duration"])))
            .or_else(|| audio.and_then(|a| num(&a["duration"])));
        info.duration_ms = dur.filter(|d| d.is_finite() && *d >= 0.0).map(|d| (d * 1000.0).round() as u64);
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffprobe_video_json() {
        let json: Value = serde_json::from_str(
            r#"{"streams":[
                {"codec_type":"video","codec_name":"h264","width":1920,"height":1080,"pix_fmt":"yuv420p",
                 "avg_frame_rate":"30000/1001","side_data_list":[{"rotation":-90}]},
                {"codec_type":"audio","codec_name":"aac"}],
               "format":{"format_name":"mov,mp4,m4a,3gp,3g2,mj2","duration":"12.5"}}"#,
        )
        .unwrap();
        let info = parse_ffprobe(&json, Some(MediaKind::Video));
        assert_eq!(info.kind, Some(MediaKind::Video));
        assert_eq!((info.width, info.height), (Some(1080), Some(1920)));
        assert_eq!(info.duration_ms, Some(12500));
        assert!(info.has_audio && !info.has_alpha);
        assert!((info.fps.unwrap() - 29.97).abs() < 0.01);
    }

    #[test]
    fn parses_ffprobe_audio_and_still() {
        let json: Value = serde_json::from_str(
            r#"{"streams":[{"codec_type":"audio","codec_name":"mp3"}],"format":{"format_name":"mp3","duration":"3.2"}}"#,
        )
        .unwrap();
        let info = parse_ffprobe(&json, None);
        assert_eq!(info.kind, Some(MediaKind::Audio));
        assert_eq!(info.duration_ms, Some(3200));
        let json: Value = serde_json::from_str(
            r#"{"streams":[{"codec_type":"video","codec_name":"png","width":10,"height":20,"pix_fmt":"rgba"}],"format":{"format_name":"png_pipe"}}"#,
        )
        .unwrap();
        let info = parse_ffprobe(&json, None);
        assert_eq!(info.kind, Some(MediaKind::Image));
        assert!(info.has_alpha);
        assert_eq!(info.duration_ms, None);
    }

    #[test]
    fn probes_png_with_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        image::RgbaImage::from_pixel(8, 4, image::Rgba([1, 2, 3, 100])).save(&p).unwrap();
        let mut asset = MediaAsset::from_path(&p).unwrap();
        let info = probe_asset(&mut asset).unwrap();
        assert_eq!((info.width, info.height), (Some(8), Some(4)));
        assert!(asset.has_alpha);
        assert_eq!(asset.width, Some(8));
    }
}
