//! End-to-end: synthetic images + sine-wave WAV → MP4, verified with ffprobe.
//! Skips (passes) when FFmpeg is not installed.

use premiere_core::{
    AspectRatio, AudioClip, CancelToken, Clip, ExportSettings, Filter, MediaAsset, Project, Resolution, Transition, TransitionKind,
    VideoCodec, no_progress,
};
use premiere_engine::{FfmpegPaths, ffmpeg_available, presets};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

fn write_wav(path: &Path, secs: f32, freq: f32) {
    let rate = 44_100u32;
    let n = (secs * rate as f32) as u32;
    let mut data = Vec::with_capacity(n as usize * 2);
    for i in 0..n {
        let v = (i as f32 / rate as f32 * freq * std::f32::consts::TAU).sin() * 0.4;
        data.extend_from_slice(&((v * i16::MAX as f32) as i16).to_le_bytes());
    }
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    std::fs::write(path, wav).unwrap();
}

fn write_image(path: &Path, w: u32, h: u32, seed: u32) {
    image::RgbImage::from_fn(w, h, |x, y| {
        let r = (x * 255 / w) as u8;
        let g = (y * 255 / h) as u8;
        let b = ((x / 40 + y / 40 + seed) % 2 * 200) as u8;
        image::Rgb([r, g, b])
    })
    .save(path)
    .unwrap();
}

/// 3 images (landscape, portrait, panoramic) with crossfade + slide, music
/// that must loop, filters on one clip.
fn build_project(dir: &Path) -> Project {
    let mut p = Project::new("e2e");
    let specs = [(800, 600), (600, 800), (1000, 500)];
    let mut ids = Vec::new();
    for (i, (w, h)) in specs.iter().enumerate() {
        let path = dir.join(format!("img{i}.png"));
        write_image(&path, *w, *h, i as u32);
        let mut a = MediaAsset::from_path(&path).unwrap();
        premiere_engine::probe_asset(&mut a).unwrap();
        ids.push(p.add_asset(a));
    }
    for (i, _) in specs.iter().enumerate() {
        let asset = p.asset(&ids[i]).unwrap().clone();
        let mut c = Clip::new(&asset, 2000);
        c.motion = presets::auto_motion(i);
        c.transition_in = match i {
            1 => Some(Transition::crossfade(500)),
            2 => Some(Transition {
                kind: TransitionKind::SlideLeft,
                duration_ms: 400,
            }),
            _ => None,
        };
        if i == 2 {
            c.filters = vec![Filter::Vignette { amount: 0.5 }, Filter::Grain { amount: 0.2 }];
        }
        p.timeline.clips.push(c);
    }
    let wav = dir.join("tone.wav");
    write_wav(&wav, 3.0, 440.0);
    let mut music = MediaAsset::from_path(&wav).unwrap();
    premiere_engine::probe_asset(&mut music).unwrap();
    let mut m = AudioClip::new(&music);
    m.looped = true;
    p.add_asset(music);
    p.timeline.music.push(m);
    p
}

#[derive(Debug, Default)]
struct Probed {
    video: Option<(u32, u32, f64)>,
    audio_duration: Option<f64>,
    format_duration: f64,
}

fn ffprobe(path: &Path) -> Probed {
    let out = Command::new(&FfmpegPaths::get().unwrap().ffprobe)
        .args(["-v", "error", "-show_streams", "-show_format", "-of", "json"])
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut p = Probed {
        format_duration: json["format"]["duration"].as_str().unwrap().parse().unwrap(),
        ..Default::default()
    };
    for s in json["streams"].as_array().unwrap() {
        let dur = s["duration"].as_str().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
        match s["codec_type"].as_str() {
            Some("video") => p.video = Some((s["width"].as_u64().unwrap() as u32, s["height"].as_u64().unwrap() as u32, dur)),
            Some("audio") => p.audio_duration = Some(dur),
            _ => {}
        }
    }
    p
}

fn export_and_check(aspect: AspectRatio, hardware: bool) -> PathBuf {
    let dir = tempfile::tempdir().unwrap().keep();
    let project = build_project(&dir);
    let settings = ExportSettings {
        aspect,
        resolution: Resolution::Hd720,
        fps: 30,
        codec: VideoCodec::H264,
        quality: 0.4,
        hardware_acceleration: hardware,
    };
    let out = dir.join(format!("out_{}.mp4", aspect.label().replace(':', "x")));
    let updates = Arc::new(Mutex::new(Vec::new()));
    let u = updates.clone();
    let progress: premiere_core::Progress = Arc::new(move |p| u.lock().unwrap().push(p));
    let report = premiere_engine::export(&project, &settings, &out, progress, CancelToken::new()).unwrap();

    let expected_ms = project.timeline.duration_ms();
    assert_eq!(expected_ms, 5100);
    assert_eq!(report.frames, 153);
    assert!(report.has_audio);
    assert!(report.output_bytes > 10_000);
    let (w, h) = settings.dimensions();
    let probed = ffprobe(&out);
    let (vw, vh, vdur) = probed.video.expect("video stream");
    assert_eq!((vw, vh), (w, h));
    let frame = 1.0 / 30.0;
    assert!((vdur - 5.1).abs() <= frame + 1e-3, "video duration {vdur}");
    assert!(
        (probed.format_duration - 5.1).abs() <= frame + 0.03,
        "format duration {}",
        probed.format_duration
    );
    let adur = probed.audio_duration.expect("audio stream");
    assert!(
        (adur - 5.1).abs() <= frame + 0.03,
        "audio duration {adur} (music must loop to the end)"
    );

    let updates = updates.lock().unwrap();
    assert!(updates.iter().any(|p| p.stage == "render"));
    assert_eq!(updates.last().unwrap().fraction, 1.0);
    // A software encode after a hardware request always says why.
    if hardware && !report.hardware {
        assert!(!report.encoder_notes.is_empty(), "{report:?}");
    }
    if !hardware {
        assert!(report.encoder_notes.is_empty(), "{report:?}");
    }
    let s = &report.stats;
    assert!(s.render_ms > 0.0 && s.finalize_ms > 0.0, "{s:?}");
    assert_eq!(s.bytes_piped, 153 * (w as u64 * h as u64 * 3 / 2), "4:2:0 input for H.264: {s:?}");
    eprintln!("{report:?}");
    out
}

#[test]
fn exports_landscape_16x9() {
    if !ffmpeg_available() {
        eprintln!("ffmpeg not found; skipping");
        return;
    }
    let out = export_and_check(AspectRatio::Landscape16x9, false);
    // The middle of the crossfade differs from both neighbouring clips.
    let dir = out.parent().unwrap();
    let project = build_project(dir);
    let mut preview = premiere_engine::PreviewRenderer::new();
    let a = preview.render_frame(&project, 1000, 320, 180).unwrap();
    let mid = preview.render_frame(&project, 1750, 320, 180).unwrap();
    let b = preview.render_frame(&project, 2600, 320, 180).unwrap();
    assert_eq!(mid.dimensions(), (320, 180));
    assert!(mid != a && mid != b);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn exports_portrait_9x16_with_hardware_preference() {
    if !ffmpeg_available() {
        eprintln!("ffmpeg not found; skipping");
        return;
    }
    // On a machine without a usable GPU encoder this exercises the
    // self-test + software fallback path.
    let out = export_and_check(AspectRatio::Portrait9x16, true);
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

#[test]
fn cancelled_export_leaves_no_file() {
    if !ffmpeg_available() {
        eprintln!("ffmpeg not found; skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let project = build_project(dir.path());
    let out = dir.path().join("cancelled.mp4");
    let cancel = CancelToken::new();
    cancel.cancel();
    let res = premiere_engine::export(&project, &ExportSettings::default(), &out, no_progress(), cancel);
    assert!(matches!(res, Err(premiere_core::Error::Cancelled)), "{res:?}");
    assert!(!out.exists());
    // ProRes requires .mov.
    let prores = ExportSettings {
        codec: VideoCodec::ProRes,
        ..Default::default()
    };
    assert!(premiere_engine::export(&project, &prores, &out, no_progress(), CancelToken::new()).is_err());
}

#[test]
fn probes_waveform_and_beats_of_generated_audio() {
    if !ffmpeg_available() {
        eprintln!("ffmpeg not found; skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("t.wav");
    write_wav(&wav, 2.0, 220.0);
    let info = premiere_engine::probe(&wav).unwrap();
    assert_eq!(info.kind, Some(premiere_core::MediaKind::Audio));
    assert!((info.duration_ms.unwrap() as i64 - 2000).abs() <= 5);
    let peaks = premiere_engine::waveform(&wav, 50).unwrap();
    assert_eq!(peaks.len(), 50);
    assert!(peaks.iter().all(|p| (*p - 0.4).abs() < 0.05), "{peaks:?}");
    // A steady tone has no onsets after the start.
    let beats = premiere_engine::detect_beats(&wav).unwrap();
    assert!(beats.len() <= 1, "{beats:?}");
    // Audio thumbnail = waveform strip.
    let asset = MediaAsset::from_path(&wav).unwrap();
    assert_eq!(premiere_engine::thumbnail(&asset, 120).unwrap().dimensions(), (120, 40));
}

/// Every pixel format the engine pipes decodes back to the source colours
/// in FFmpeg (checks byte order and the BT.709 limited-range tags).
#[test]
fn piped_pixel_formats_round_trip_through_ffmpeg() {
    use premiere_engine::color::{PixelFormat, convert};
    use std::io::Write;
    let Ok(tools) = FfmpegPaths::get() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let (w, h) = (16u32, 8u32);
    // Left half red, right half blue.
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|i| if i % w < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })
        .collect();
    for fmt in [PixelFormat::Yuv420p, PixelFormat::Nv12, PixelFormat::Uyvy422] {
        let mut raw = Vec::new();
        convert(&rgba, w, h, fmt, &mut raw);
        let mut child = Command::new(&tools.ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                fmt.ffmpeg_name(),
            ])
            .args([
                "-color_range",
                "tv",
                "-colorspace",
                "bt709",
                "-s",
                &format!("{w}x{h}"),
                "-i",
                "pipe:0",
            ])
            .args([
                "-vf",
                "scale=in_color_matrix=bt709:in_range=tv",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "-",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&raw).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{fmt}");
        let px = |x: u32, y: u32| {
            let i = ((y * w + x) * 3) as usize;
            [out.stdout[i], out.stdout[i + 1], out.stdout[i + 2]]
        };
        for (x, want) in [(2, [255u8, 0, 0]), (13, [0, 0, 255])] {
            let got = px(x, 3);
            assert!(
                got.iter().zip(want).all(|(g, w)| (*g as i32 - w as i32).abs() <= 6),
                "{fmt}: pixel {x} = {got:?}, want {want:?}"
            );
        }
    }
}
