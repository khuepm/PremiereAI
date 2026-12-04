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
