use super::*;
use std::sync::Mutex;

fn touch(dir: &std::path::Path, name: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, b"x").unwrap();
    p.to_string_lossy().into_owned()
}

fn project_with_three_clips() -> (Arc<ProjectHandle>, Vec<String>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("Demo".into());
    let mut ids = vec![];
    for n in ["a.jpg", "b.png", "c.mp4"] {
        let asset = h.add_asset_from_path(touch(dir.path(), n)).unwrap();
        ids.push(h.append_clip(asset, 2000).unwrap());
    }
    (h, ids, dir)
}

#[test]
fn json_and_file_round_trip() {
    let (h, ids, dir) = project_with_three_clips();
    h.set_brief("sunset reel".into());
    h.set_aspect(FfiAspectRatio::Portrait9x16);
    let path = dir.path().join("demo.premiere").to_string_lossy().into_owned();
    h.save(path.clone()).unwrap();

    let loaded = ProjectHandle::load(path).unwrap();
    assert_eq!(loaded.name(), "Demo");
    assert_eq!(loaded.brief(), "sunset reel");
    assert_eq!(loaded.aspect(), FfiAspectRatio::Portrait9x16);
    assert_eq!(loaded.clips(), h.clips());
    assert_eq!(loaded.clips()[0].id, ids[0]);

    let again = ProjectHandle::from_json(h.to_json().unwrap()).unwrap();
    assert_eq!(again.assets(), h.assets());
    assert_eq!(again.id(), h.id());
}

#[test]
fn clip_operations() {
    let (h, ids, _dir) = project_with_three_clips();
    assert_eq!(h.duration_ms(), 6000);
    assert_eq!(h.clip_start_ms(2), 4000);

    h.move_clip(ids[2].clone(), 0).unwrap();
    let order: Vec<_> = h.clips().into_iter().map(|c| c.id).collect();
    assert_eq!(order, vec![ids[2].clone(), ids[0].clone(), ids[1].clone()]);

    h.set_clip_duration(ids[0].clone(), 3000).unwrap();
    h.set_clip_transition(ids[0].clone(), FfiTransitionKind::Crossfade, 500).unwrap();
    // 2000 + (3000 - 500) + 2000
    assert_eq!(h.duration_ms(), 6500);
    let c = &h.clips()[1];
    assert_eq!(c.transition_kind, Some(FfiTransitionKind::Crossfade));
    assert_eq!(c.start_ms, 1500);

    h.set_clip_transition(ids[0].clone(), FfiTransitionKind::Cut, 500).unwrap();
    assert_eq!(h.duration_ms(), 7000);

    h.remove_clip(ids[1].clone()).unwrap();
    assert_eq!(h.clips().len(), 2);
}

#[test]
fn motion_json() {
    let (h, ids, _dir) = project_with_three_clips();
    let motion = serde_json::to_string(&premiere_core::MotionSpec::ken_burns(1.0, 1.2, 0.1, 0.0)).unwrap();
    h.set_clip_motion_json(ids[0].clone(), motion).unwrap();
    assert_eq!(h.clips()[0].motion_name.as_deref(), Some("ken_burns"));
    assert!(h.clip_motion_json(ids[0].clone()).unwrap().contains("scale"));
    assert!(matches!(
        h.set_clip_motion_json(ids[0].clone(), "{nope".into()),
        Err(FfiError::Serialization(_))
    ));
}

#[test]
fn music_track() {
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("m".into());
    let img = h.add_asset_from_path(touch(dir.path(), "a.jpg")).unwrap();
    let song = h.add_asset_from_path(touch(dir.path(), "s.mp3")).unwrap();
    assert!(matches!(h.add_music(img.clone()), Err(FfiError::Invalid(_))));
    assert!(matches!(h.append_clip(song.clone(), 1000), Err(FfiError::Invalid(_))));
    let m = h.add_music(song.clone()).unwrap();
    h.set_music_volume(m.clone(), 0.5).unwrap();
    assert_eq!(h.music()[0].volume, 0.5);
    assert!(matches!(h.set_music_volume(m.clone(), f32::NAN), Err(FfiError::Invalid(_))));
    // Removing the asset removes its music clip.
    h.remove_asset(song).unwrap();
    assert!(h.music().is_empty());
    assert_eq!(h.assets().len(), 1);
}

#[test]
fn remove_asset_cascades_to_clips() {
    let (h, _ids, _dir) = project_with_three_clips();
    let first = h.assets()[0].id.clone();
    h.remove_asset(first).unwrap();
    assert_eq!(h.clips().len(), 2);
    assert_eq!(h.assets().len(), 2);
}

#[test]
fn asset_dedup_and_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("d".into());
    let p = touch(dir.path(), "v.mov");
    let a = h.add_asset_from_path(p.clone()).unwrap();
    assert_eq!(h.add_asset_from_path(p).unwrap(), a);
    assert_eq!(h.assets()[0].kind, FfiMediaKind::Video);
}

#[test]
fn error_mapping() {
    let h = ProjectHandle::new("e".into());
    assert!(matches!(h.remove_clip("nope".into()), Err(FfiError::NotFound(_))));
    assert!(matches!(h.append_clip("nope".into(), 1), Err(FfiError::NotFound(_))));
    assert!(matches!(
        h.add_asset_from_path("/definitely/missing.jpg".into()),
        Err(FfiError::Io(_))
    ));
    assert!(matches!(
        ProjectHandle::load("/definitely/missing.premiere".into()),
        Err(FfiError::Io(_))
    ));
    assert!(matches!(
        ProjectHandle::from_json("not json".into()),
        Err(FfiError::Serialization(_))
    ));
    let dir = tempfile::tempdir().unwrap();
    let txt = touch(dir.path(), "notes.txt");
    assert!(matches!(h.add_asset_from_path(txt), Err(FfiError::Unsupported(_))));

    let newer = r#"{"format_version":999,"id":"x","name":"n"}"#;
    assert!(matches!(ProjectHandle::from_json(newer.into()), Err(FfiError::Unsupported(_))));

    use premiere_core::Error;
    assert!(matches!(FfiError::from(Error::Cancelled), FfiError::Cancelled));
    assert!(matches!(FfiError::from(Error::Auth("x".into())), FfiError::Auth(_)));
    assert!(matches!(FfiError::from(Error::Network("x".into())), FfiError::Network(_)));
    assert!(matches!(
        FfiError::from(Error::NotConfigured("x".into())),
        FfiError::NotConfigured(_)
    ));
    assert!(matches!(FfiError::from(Error::Other(anyhow_err())), FfiError::Other(_)));
    assert_eq!(FfiError::from(Error::Invalid("bad".into())).to_string(), "invalid input: bad");
}

fn anyhow_err() -> anyhow::Error {
    anyhow::Error::msg("boom")
}

#[test]
fn move_and_duration_validation() {
    let (h, ids, _dir) = project_with_three_clips();
    assert!(matches!(h.move_clip(ids[0].clone(), 3), Err(FfiError::Invalid(_))));
    assert!(matches!(h.set_clip_duration(ids[0].clone(), 0), Err(FfiError::Invalid(_))));
}

struct Recorder(Mutex<Vec<(f32, String, String)>>);
impl ProgressListener for Recorder {
    fn on_progress(&self, fraction: f32, stage: String, message: String) {
        self.0.lock().unwrap().push((fraction, stage, message));
    }
}

#[test]
fn progress_listener_called() {
    let (h, _ids, dir) = project_with_three_clips();
    let rec = Arc::new(Recorder(Mutex::new(vec![])));
    h.save_with_progress(dir.path().join("p.premiere").to_string_lossy().into_owned(), rec.clone())
        .unwrap();
    let got = rec.0.lock().unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].0, 0.0);
    assert_eq!(got[1].0, 1.0);
    assert_eq!(got[1].1, "save");
}

#[test]
fn handle_is_thread_safe() {
    let (h, ids, _dir) = project_with_three_clips();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let h = h.clone();
            let id = ids[0].clone();
            std::thread::spawn(move || {
                for i in 1..50u64 {
                    h.set_clip_duration(id.clone(), i * 10).unwrap();
                    let _ = h.clips();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(h.clips().len(), 3);
}

#[test]
fn version_string() {
    assert!(core_version().starts_with("premiere-ffi "));
}

// ---- media import, rendering, export ------------------------------------

fn png(dir: &std::path::Path, name: &str, w: u32, h: u32, rgb: [u8; 3]) -> String {
    let p = dir.join(name);
    image::RgbaImage::from_pixel(w, h, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
        .save(&p)
        .unwrap();
    p.to_string_lossy().into_owned()
}

fn photo_project(n: usize) -> (Arc<ProjectHandle>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("Photos".into());
    for i in 0..n {
        let v = (40 * i as u8).wrapping_add(30);
        let path = png(dir.path(), &format!("p{i}.png"), 160, 90, [v, 255 - v, 90]);
        let asset = h.import_media(path, None).unwrap();
        h.append_clip(asset.id, 1000).unwrap();
    }
    (h, dir)
}

fn no_motion() -> String {
    serde_json::to_string(&premiere_core::MotionSpec::default()).unwrap()
}

#[test]
fn import_media_probes_images_and_takes_platform_info() {
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("i".into());
    let img = h.import_media(png(dir.path(), "a.png", 64, 32, [1, 2, 3]), None).unwrap();
    assert_eq!((img.width, img.height), (Some(64), Some(32)));
    assert_eq!(img.kind, FfiMediaKind::Image);
    // Same path again: the existing asset.
    let again = h.import_media(img.path.clone(), None).unwrap();
    assert_eq!(again.id, img.id);

    let video = touch(dir.path(), "v.mp4");
    let info = FfiMediaInfo {
        duration_ms: Some(4200),
        width: Some(1920),
        height: Some(1080),
    };
    let v = h.import_media(video, Some(info)).unwrap();
    assert_eq!((v.duration_ms, v.width, v.height), (Some(4200), Some(1920), Some(1080)));
    h.set_asset_info(
        v.id.clone(),
        FfiMediaInfo {
            duration_ms: Some(5000),
            ..Default::default()
        },
    )
    .unwrap();
    let v = h.assets().into_iter().find(|a| a.id == v.id).unwrap();
    assert_eq!((v.duration_ms, v.width), (Some(5000), Some(1920)));

    // A file with an image extension that is not an image is rejected.
    let fake = touch(dir.path(), "fake.jpg");
    let r = h.import_media(fake, None);
    assert!(matches!(r, Err(FfiError::Invalid(_))), "{r:?}");
    assert!(matches!(
        h.import_media("/definitely/missing.png".into(), None),
        Err(FfiError::Io(_))
    ));
    assert!(matches!(
        h.set_asset_info("nope".into(), FfiMediaInfo::default()),
        Err(FfiError::NotFound(_))
    ));
}

#[test]
fn render_frame_returns_rgba_of_the_timeline() {
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("r".into());
    let red = h.import_media(png(dir.path(), "red.png", 320, 180, [255, 0, 0]), None).unwrap();
    let clip = h.append_clip(red.id, 2000).unwrap();
    h.set_clip_motion_json(clip, no_motion()).unwrap();
    let size = h.frame_size(90);
    assert_eq!((size.width, size.height), (160, 90));
    let f = h.render_frame(500, size.width, size.height).unwrap();
    assert_eq!((f.width, f.height), (160, 90));
    assert_eq!(f.rgba.len(), 160 * 90 * 4);
    let mid = (45 * 160 + 80) * 4;
    assert!(
        f.rgba[mid] > 240 && f.rgba[mid + 1] < 15 && f.rgba[mid + 3] == 255,
        "{:?}",
        &f.rgba[mid..mid + 4]
    );

    h.set_aspect(FfiAspectRatio::Portrait9x16);
    let s = h.frame_size(90);
    assert_eq!((s.width, s.height), (90, 160));
    assert!(matches!(h.render_frame(0, 0, 10), Err(FfiError::Invalid(_))));
}

#[test]
fn image_thumbnails() {
    let dir = tempfile::tempdir().unwrap();
    let t = image_thumbnail(png(dir.path(), "big.png", 400, 200, [9, 9, 9]), 100).unwrap();
    assert_eq!((t.width, t.height), (100, 50));
    assert_eq!(t.rgba.len(), 100 * 50 * 4);
    assert!(matches!(
        image_thumbnail(touch(dir.path(), "s.mp3"), 100),
        Err(FfiError::Unsupported(_))
    ));
}

struct GreenVideo(Mutex<Vec<(String, u64)>>);
impl VideoFrameProvider for GreenVideo {
    fn frame_at(&self, path: String, time_ms: u64, width: u32, height: u32) -> Option<FfiFrame> {
        self.0.lock().unwrap().push((path, time_ms));
        Some(FfiFrame {
            width,
            height,
            rgba: [0u8, 255, 0, 255].repeat((width * height) as usize),
        })
    }
}

/// Serialises the tests that install a provider on the process-wide engine.
static PROVIDER_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn video_clips_render_through_the_platform_provider() {
    let _guard = PROVIDER_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("v".into());
    let info = FfiMediaInfo {
        duration_ms: Some(10_000),
        width: Some(640),
        height: Some(360),
    };
    let v = h.import_media(touch(dir.path(), "clip.mov"), Some(info)).unwrap();
    let clip = h.append_clip(v.id, 3000).unwrap();
    h.set_clip_motion_json(clip, no_motion()).unwrap();
    let provider = Arc::new(GreenVideo(Mutex::new(vec![])));
    set_video_frame_provider(provider.clone());
    let f = h.render_frame(1000, 64, 36);
    clear_video_frame_provider();
    let f = f.unwrap();
    let mid = (18 * 64 + 32) * 4;
    assert_eq!(&f.rgba[mid..mid + 4], &[0, 255, 0, 255]);
    let calls = provider.0.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].0.ends_with("clip.mov"));
    assert_eq!(calls[0].1, 1000);
}

struct BadVideo;
impl VideoFrameProvider for BadVideo {
    fn frame_at(&self, _path: String, _time_ms: u64, width: u32, height: u32) -> Option<FfiFrame> {
        Some(FfiFrame {
            width,
            height,
            rgba: vec![0; 3],
        })
    }
}

#[test]
fn malformed_provider_frames_render_as_background() {
    let _guard = PROVIDER_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("b".into());
    let info = FfiMediaInfo {
        duration_ms: Some(1000),
        width: Some(64),
        height: Some(36),
    };
    let v = h.import_media(touch(dir.path(), "bad.mp4"), Some(info)).unwrap();
    h.append_clip(v.id, 1000).unwrap();
    set_video_frame_provider(Arc::new(BadVideo));
    // The preview never fails because of one bad source.
    let f = h.render_frame(0, 32, 18);
    clear_video_frame_provider();
    assert_eq!(&f.unwrap().rgba[0..4], &[0, 0, 0, 255]);
}

#[test]
fn export_session_renders_every_frame_in_order() {
    let (h, dir) = photo_project(2);
    let song = h.import_media(touch(dir.path(), "song.m4a"), None).unwrap();
    let m = h.add_music(song.id).unwrap();
    h.set_music_volume(m, 0.7).unwrap();
    let settings = FfiExportSettings {
        aspect: FfiAspectRatio::Square,
        resolution: FfiResolution::Hd720,
        fps: 10,
    };
    let s = h.start_export(settings).unwrap();
    assert_eq!((s.width(), s.height(), s.fps()), (720, 720, 10));
    assert_eq!(s.frame_count(), 20);
    assert_eq!(s.duration_ms(), 2000);
    assert_eq!(s.frame_time_us(15), 1_500_000);
    for i in 0..s.frame_count() {
        let f = s.render_frame(i).unwrap();
        assert_eq!(f.len(), 720 * 720 * 4, "frame {i}");
        assert_eq!(f[3], 255);
    }
    // Out of order / repeated requests still work.
    assert_eq!(s.render_frame(3).unwrap().len(), 720 * 720 * 4);
    assert_eq!(s.render_frame(3).unwrap().len(), 720 * 720 * 4);
    assert!(matches!(s.render_frame(20), Err(FfiError::Invalid(_))));
    let tracks = s.music_tracks();
    assert_eq!(tracks.len(), 1);
    assert!(tracks[0].path.ends_with("song.m4a"));
    assert_eq!(tracks[0].volume, 0.7);

    // The session is a frozen copy: later edits do not change it.
    h.remove_clip(h.clips()[0].id.clone()).unwrap();
    assert_eq!(s.frame_count(), 20);
}

#[test]
fn export_session_yuv_layouts() {
    let dir = tempfile::tempdir().unwrap();
    let h = ProjectHandle::new("y".into());
    let white = h.import_media(png(dir.path(), "w.png", 64, 64, [255, 255, 255]), None).unwrap();
    let clip = h.append_clip(white.id, 500).unwrap();
    h.set_clip_motion_json(clip, no_motion()).unwrap();
    let s = h
        .start_export(FfiExportSettings {
            aspect: FfiAspectRatio::Landscape16x9,
            resolution: FfiResolution::Hd720,
            fps: 4,
        })
        .unwrap();
    let (w, h_px) = (s.width() as usize, s.height() as usize);
    assert_eq!((w, h_px), (1280, 720));
    let i420 = s.render_frame_as(0, FfiPixelFormat::I420).unwrap();
    let nv12 = s.render_frame_as(1, FfiPixelFormat::Nv12).unwrap();
    let rgba = s.render_frame_as(0, FfiPixelFormat::Rgba).unwrap();
    assert_eq!(i420.len(), w * h_px * 3 / 2);
    assert_eq!(nv12.len(), w * h_px * 3 / 2);
    assert_eq!(rgba.len(), w * h_px * 4);
    // White in BT.709 limited range: Y = 235, U = V = 128.
    assert_eq!(i420[w * h_px / 2 + w / 2], 235);
    assert_eq!(i420[w * h_px + 10], 128);
    assert_eq!(nv12[w * h_px + 11], 128);
}

#[test]
fn export_validation() {
    let h = ProjectHandle::new("e".into());
    let settings = FfiExportSettings {
        aspect: FfiAspectRatio::Landscape16x9,
        resolution: FfiResolution::Hd1080,
        fps: 30,
    };
    assert!(matches!(h.start_export(settings), Err(FfiError::Invalid(_))));
    let (h, dir) = photo_project(1);
    assert!(matches!(
        h.start_export(FfiExportSettings { fps: 0, ..settings }),
        Err(FfiError::Invalid(_))
    ));
    drop(dir); // deletes the image files
    assert!(matches!(h.start_export(settings), Err(FfiError::Io(_))));
}

// ---- config --------------------------------------------------------------

#[test]
fn config_store_round_trip_and_validation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg").join("config.json");
    let store = ConfigStore::open(path.to_string_lossy().into_owned());
    assert_eq!(store.get(), default_config());
    assert!(!store.has_llm_key());

    let mut c = store.get();
    c.provider = FfiLlmProvider::OpenAi;
    c.openai_api_key = "  sk-test-123  ".into();
    c.creativity = 7.0;
    c.jev_enabled = true;
    c.jev_endpoint = "https://jev.example".into();
    store.set(c).unwrap();
    assert!(store.has_llm_key());

    let reopened = ConfigStore::open(store.path());
    let got = reopened.get();
    assert_eq!(got.provider, FfiLlmProvider::OpenAi);
    assert_eq!(got.openai_api_key, "sk-test-123");
    assert_eq!(got.creativity, 1.0);
    assert_eq!(got.jev_endpoint, "https://jev.example");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // Fields the mobile record does not carry survive a save.
    let mut full = premiere_core::AppConfig::load_from(&path);
    full.google.account_email = "someone@example.com".into();
    full.save_to(&path).unwrap();
    let store = ConfigStore::open(store.path());
    store.set(store.get()).unwrap();
    assert_eq!(
        premiere_core::AppConfig::load_from(&path).google.account_email,
        "someone@example.com"
    );

    let mut bad = store.get();
    bad.jev_endpoint = "jev.example".into();
    assert!(matches!(store.set(bad), Err(FfiError::Invalid(_))));
}

#[test]
fn config_debug_never_shows_secrets() {
    let mut c = default_config();
    c.anthropic_api_key = "sk-ant-secret".into();
    c.jev_api_token = "jev-secret".into();
    let s = format!("{c:?}");
    assert!(!s.contains("secret"), "{s}");
    assert!(s.contains("<redacted>"));
}

// ---- AI (offline: no API keys, no network) --------------------------------

#[test]
fn ai_draft_offline_builds_a_timeline() {
    let (h, _dir) = photo_project(4);
    for c in h.clips() {
        h.remove_clip(c.id).unwrap();
    }
    h.set_brief("calm travel recap".into());
    let rec = Arc::new(Recorder(Mutex::new(vec![])));
    let result = h.ai_draft(default_config(), Some(8000), rec.clone(), CancelHandle::new()).unwrap();
    assert!(result.clip_count >= 2, "{result:?}");
    assert_eq!(result.clip_count as usize, h.clips().len());
    assert_eq!(result.duration_ms, h.duration_ms());
    assert!(!result.decisions.is_empty());
    let got = rec.0.lock().unwrap();
    assert!(got.len() >= 3);
    assert_eq!(got.last().unwrap().0, 1.0);
    assert!(got.windows(2).all(|w| w[0].0 <= w[1].0), "fractions never go backwards");
}

#[test]
fn ai_draft_cancel_and_empty_bin() {
    let (h, _dir) = photo_project(2);
    let before = h.clips();
    let cancel = CancelHandle::new();
    cancel.cancel();
    assert!(cancel.is_cancelled());
    let rec = Arc::new(Recorder(Mutex::new(vec![])));
    assert!(matches!(
        h.ai_draft(default_config(), None, rec.clone(), cancel),
        Err(FfiError::Cancelled)
    ));
    assert_eq!(h.clips(), before, "a cancelled draft leaves the project untouched");

    let empty = ProjectHandle::new("none".into());
    assert!(matches!(
        empty.ai_draft(default_config(), None, rec, CancelHandle::new()),
        Err(FfiError::Invalid(_))
    ));
}

#[test]
fn prompt_commands_offline() {
    let (h, _dir) = photo_project(2);
    let r = h.run_prompt(default_config(), None, "make it black and white".into()).unwrap();
    assert!(!r.log.is_empty());
    assert!(r.pending.is_empty());
    assert!(h.clips().iter().all(|c| c.filter_names == vec!["color_grade".to_string()]));

    let first = h.clips()[0].id.clone();
    h.clear_clip_filters(first).unwrap();
    assert!(h.clips()[0].filter_names.is_empty());
    assert_eq!(h.clips()[1].filter_names.len(), 1);

    let r = h
        .run_prompt(default_config(), None, "redraft as an upbeat party video".into())
        .unwrap();
    assert_eq!(
        r.pending,
        vec![FfiPendingAction::Redraft {
            brief: "redraft as an upbeat party video".into()
        }]
    );
    assert_eq!(h.brief(), "redraft as an upbeat party video");

    assert!(matches!(
        h.run_prompt(default_config(), None, "   ".into()),
        Err(FfiError::Invalid(_))
    ));
}

#[test]
fn generate_overlay_needs_a_key_and_a_clip() {
    let (h, dir) = photo_project(1);
    let clip = h.clips()[0].id.clone();
    let dest = dir.path().join("generated").to_string_lossy().into_owned();
    assert!(matches!(
        h.generate_overlay(default_config(), "nope".into(), "a sun".into(), dest.clone()),
        Err(FfiError::NotFound(_))
    ));
    // No OpenAI key: fails before any network access.
    assert!(matches!(
        h.generate_overlay(default_config(), clip, "a sun".into(), dest),
        Err(FfiError::NotConfigured(_))
    ));
}

#[test]
fn motion_presets_apply() {
    let (h, _dir) = photo_project(1);
    let id = h.clips()[0].id.clone();
    let presets = motion_presets();
    assert!(presets.contains(&"pan_left".to_string()));
    for p in &presets {
        h.set_clip_motion_preset(id.clone(), p.clone()).unwrap();
    }
    h.set_clip_motion_preset(id.clone(), "push_in".into()).unwrap();
    assert_eq!(h.clips()[0].motion_name.as_deref(), Some("push_in"));
    assert!(matches!(h.set_clip_motion_preset(id, "spin".into()), Err(FfiError::Invalid(_))));
}

// ---- library ---------------------------------------------------------------

#[test]
fn project_library_lists_saved_projects() {
    let dir = tempfile::tempdir().unwrap();
    assert!(list_projects(dir.path().join("missing").to_string_lossy().into_owned()).is_empty());
    let (a, _media) = photo_project(2);
    a.set_name("Alpha".into());
    a.save(dir.path().join("a.premiere").to_string_lossy().into_owned()).unwrap();
    let b = ProjectHandle::new("Beta".into());
    b.save(dir.path().join("b.premiere").to_string_lossy().into_owned()).unwrap();
    std::fs::write(dir.path().join("broken.premiere"), b"{").unwrap();
    std::fs::write(dir.path().join("notes.txt"), b"x").unwrap();
    let list = list_projects(dir.path().to_string_lossy().into_owned());
    assert_eq!(list.len(), 2);
    let alpha = list.iter().find(|p| p.name == "Alpha").unwrap();
    assert_eq!((alpha.clip_count, alpha.asset_count, alpha.duration_ms), (2, 2, 2000));
    assert_eq!(alpha.id, a.id());
    assert!(alpha.modified_ms > 0);
    assert!(list[0].modified_ms >= list[1].modified_ms);
}
