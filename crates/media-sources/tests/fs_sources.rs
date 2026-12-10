mod common;

use common::*;
use premiere_core::{CancelToken, Error, ListQuery, MediaKind, MediaSource, SourceStatus, no_progress};
use premiere_media_sources::{DeviceSource, LocalFolderSource, probe};
use std::path::Path;
use std::time::{Duration, SystemTime};

fn write(path: &Path, bytes: &[u8], age_secs: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(age_secs)).unwrap();
}

#[test]
fn dcim_discovery_listing_and_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let vol = tmp.path().join("Volumes");
    let png = png_bytes(6, 3);
    write(&vol.join("IPHONE/DCIM/100APPLE/old.jpg"), &png, 3000);
    write(&vol.join("IPHONE/DCIM/100APPLE/new.mp4"), &[1u8; 70_000], 10);
    write(&vol.join("IPHONE/DCIM/101APPLE/mid.png"), &png, 500);
    write(&vol.join("IPHONE/DCIM/100APPLE/notes.txt"), b"x", 1);
    write(&vol.join("IPHONE/DCIM/.thumbnails/t.jpg"), &png, 1);
    write(&vol.join("USBSTICK/docs/readme.png"), &png, 1); // no DCIM: not a device
    // gvfs style: <host>/<storage>/DCIM
    let gvfs = tmp.path().join("gvfs");
    write(&gvfs.join("mtp_host=Pixel/Internal storage/DCIM/Camera/pix.jpg"), &png, 100);

    let src = DeviceSource::with_roots(vec![vol.clone(), gvfs, tmp.path().join("does-not-exist")]);
    let devices = src.devices();
    let names: Vec<_> = devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["IPHONE", "Internal storage"]);
    assert!(matches!(src.status(), SourceStatus::Connected { .. }));
    src.connect(no_progress(), CancelToken::new()).unwrap();

    // One device, newest first, paginated.
    let q = ListQuery {
        container: Some(devices[0].id.clone()),
        page_size: Some(2),
        ..Default::default()
    };
    let p1 = src.list(&q).unwrap();
    assert_eq!(p1.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["new.mp4", "mid.png"]);
    let p2 = src
        .list(&ListQuery {
            page_token: p1.next_page_token.clone(),
            ..q.clone()
        })
        .unwrap();
    assert_eq!(p2.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["old.jpg"]);
    assert!(p2.next_page_token.is_none());

    // All devices.
    let all = src.list(&ListQuery::default()).unwrap();
    assert_eq!(all.items.len(), 4);
    assert_eq!(all.items[1].name, "pix.jpg");

    // Kind filter.
    let videos = src
        .list(&ListQuery {
            kinds: vec![MediaKind::Video],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(videos.items.len(), 1);

    // Copy with progress.
    let dest = tmp.path().join("project");
    let (progress, seen) = recording_progress();
    let asset = src.download(&p1.items[0], &dest, progress, CancelToken::new()).unwrap();
    assert_eq!(std::fs::read(&asset.path).unwrap(), vec![1u8; 70_000]);
    assert_eq!(*seen.lock().unwrap().last().unwrap(), 1.0);
    assert_eq!(asset.source.provider, "device");
    let img = src.download(&p2.items[0], &dest, no_progress(), CancelToken::new()).unwrap();
    assert_eq!((img.width, img.height), (Some(6), Some(3)));

    // Files outside any DCIM folder cannot be fetched through a crafted item.
    let mut evil = p1.items[0].clone();
    evil.id = vol.join("USBSTICK/docs/readme.png").to_string_lossy().into_owned();
    assert!(matches!(
        src.download(&evil, &dest, no_progress(), CancelToken::new()),
        Err(Error::Invalid(_))
    ));
    assert!(
        src.list(&ListQuery {
            container: Some("/nope".into()),
            ..Default::default()
        })
        .is_err()
    );
}

#[test]
fn no_device_means_disconnected() {
    let tmp = tempfile::tempdir().unwrap();
    let src = DeviceSource::with_roots(vec![tmp.path().to_path_buf()]);
    assert_eq!(src.status(), SourceStatus::Disconnected);
    assert!(src.connect(no_progress(), CancelToken::new()).is_err());
    assert!(src.list(&ListQuery::default()).unwrap().items.is_empty());
}

#[test]
fn local_folder_scan_and_import() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("media");
    let png = png_bytes(10, 20);
    write(&root.join("a.png"), &png, 300);
    write(&root.join("sub/deeper/b.mp3"), b"mp3", 200);
    write(&root.join("sub/c.mov"), b"mov", 100);
    write(&root.join("sub/readme.md"), b"x", 1);
    write(&root.join(".hidden/d.png"), &png, 1);

    let src = LocalFolderSource::new(None);
    assert_eq!(src.status(), SourceStatus::Disconnected);
    assert!(matches!(src.list(&ListQuery::default()), Err(Error::NotConfigured(_))));

    src.set_folder(Some(root.clone()));
    assert!(matches!(src.status(), SourceStatus::Connected { .. }));
    let page = src.list(&ListQuery::default()).unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["c.mov", "b.mp3", "a.png"]
    );
    assert_eq!(page.items[2].kind, MediaKind::Image);
    assert_eq!(page.items[2].size_bytes, Some(png.len() as u64));
    assert!(page.items[2].created_at.as_deref().unwrap().ends_with('Z'));

    let audio = src
        .list(&ListQuery {
            kinds: vec![MediaKind::Audio],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(audio.items.len(), 1);

    // A container overrides the configured folder.
    let sub = src
        .list(&ListQuery {
            container: Some(root.join("sub").to_string_lossy().into_owned()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(sub.items.len(), 2);

    let dest = tmp.path().join("project");
    let asset = src.download(&page.items[2], &dest, no_progress(), CancelToken::new()).unwrap();
    assert_eq!((asset.width, asset.height), (Some(10), Some(20)));
    assert_ne!(asset.path, root.join("a.png"));
    let in_place = src.import_in_place(&page.items[2]).unwrap();
    assert_eq!(in_place.path, root.join("a.png"));

    // Non-media files are refused.
    let mut bad = page.items[0].clone();
    bad.id = root.join("sub/readme.md").to_string_lossy().into_owned();
    assert!(src.download(&bad, &dest, no_progress(), CancelToken::new()).is_err());
}

#[test]
fn probe_reads_image_dimensions_only() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("x.png");
    std::fs::write(&p, png_bytes(32, 16)).unwrap();
    let mut a = premiere_core::MediaAsset::from_path(&p).unwrap();
    probe(&mut a);
    assert_eq!((a.width, a.height), (Some(32), Some(16)));

    let v = tmp.path().join("v.mp4");
    std::fs::write(&v, b"not really a video").unwrap();
    let mut a = premiere_core::MediaAsset::from_path(&v).unwrap();
    probe(&mut a);
    assert_eq!((a.width, a.height, a.duration_ms), (None, None, None));
}

#[test]
fn registry_lists_all_sources() {
    let ids: Vec<_> = premiere_media_sources::all_sources(&premiere_core::AppConfig::default())
        .iter()
        .map(|s| s.id())
        .collect();
    assert_eq!(ids, ["local", "google_drive", "google_photos", "phone", "device"]);
}
