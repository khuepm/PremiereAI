mod common;

use common::*;
use premiere_core::{CancelToken, ListQuery, MediaKind, MediaSource, SourceStatus, no_progress};
use premiere_media_sources::{PhoneLanOptions, PhoneLanSource};
use std::net::{IpAddr, Ipv4Addr};

fn started(max_file_bytes: u64) -> (PhoneLanSource, tempfile::TempDir, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let src = PhoneLanSource::new(PhoneLanOptions {
        bind_ip: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        receive_dir: tmp.path().join("inbox"),
        max_file_bytes,
        ..Default::default()
    });
    src.connect(no_progress(), CancelToken::new()).unwrap();
    let base = format!("http://{}", src.local_addr().unwrap());
    let token = src.pairing_token().unwrap();
    (src, tmp, base, token)
}

fn put(base: &str, token: &str, name: &str, body: &[u8]) -> Result<ureq::Response, u16> {
    let url = format!(
        "{base}/upload?t={token}&name={}",
        url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>()
    );
    match ureq::put(&url).send_bytes(body) {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(code, _)) => Err(code),
        Err(e) => panic!("transport error: {e}"),
    }
}

#[test]
fn pairing_url_qr_and_page() {
    let (src, _tmp, base, token) = started(1 << 20);
    assert_eq!(token.len(), 32, "128-bit token as hex");
    assert_eq!(src.pairing_url().unwrap(), format!("{base}/?t={token}"));
    assert!(matches!(src.status(), SourceStatus::Connected { .. }));

    let svg = src.pairing_qr_svg().unwrap();
    assert!(svg.contains("<svg"));
    let m = src.pairing_qr_matrix().unwrap();
    assert_eq!(m.modules.len(), m.width * m.width);
    assert!(m.modules.iter().any(|d| *d) && m.modules.iter().any(|d| !*d));

    let page = ureq::get(&src.pairing_url().unwrap()).call().unwrap().into_string().unwrap();
    assert!(page.contains("Send to PremiereAI") && page.contains("multiple"));

    // Wrong or missing token: no page.
    for url in [format!("{base}/?t=nope"), format!("{base}/")] {
        assert!(matches!(ureq::get(&url).call(), Err(ureq::Error::Status(403, _))));
    }
}

#[test]
fn upload_end_to_end_and_import() {
    let (src, tmp, base, token) = started(1 << 20);
    let png = png_bytes(5, 4);
    put(&base, &token, "IMG_0001.png", &png).unwrap();
    put(&base, &token, "movie.mp4", &[9u8; 300_000]).unwrap();

    let page = src.list(&ListQuery::default()).unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].name, "movie.mp4", "newest first");
    assert_eq!(page.items[0].kind, MediaKind::Video);
    assert_eq!(page.items[0].size_bytes, Some(300_000));
    assert_eq!(page.items[1].kind, MediaKind::Image);

    let dest = tmp.path().join("project");
    let asset = src.download(&page.items[1], &dest, no_progress(), CancelToken::new()).unwrap();
    assert_eq!(std::fs::read(&asset.path).unwrap(), png);
    assert_eq!((asset.width, asset.height), (Some(5), Some(4)));
    assert_eq!(asset.source.provider, "phone");
    assert!(asset.path.starts_with(&dest));
    // The file was moved, not copied.
    assert_eq!(src.received_count(), 1);
    assert_eq!(std::fs::read_dir(tmp.path().join("inbox")).unwrap().count(), 1);
    assert!(src.download(&page.items[1], &dest, no_progress(), CancelToken::new()).is_err());

    src.disconnect().unwrap();
    assert_eq!(src.status(), SourceStatus::Disconnected);
}

#[test]
fn upload_security_checks() {
    let (src, tmp, base, token) = started(1000);

    // Bad / missing token.
    assert_eq!(put(&base, "wrong", "a.png", b"x").err(), Some(403));
    let no_token = ureq::put(&format!("{base}/upload?name=a.png")).send_bytes(b"x");
    assert!(matches!(no_token, Err(ureq::Error::Status(403, _))));

    // Disallowed extensions.
    assert_eq!(put(&base, &token, "evil.exe", b"MZ").err(), Some(415));
    assert_eq!(put(&base, &token, "script.sh", b"#!/bin/sh").err(), Some(415));
    assert_eq!(put(&base, &token, "noext", b"x").err(), Some(415));

    // Too large and empty.
    assert_eq!(put(&base, &token, "big.mp4", &[0u8; 1001]).err(), Some(413));
    assert_eq!(put(&base, &token, "empty.mp4", b"").err(), Some(400));

    // Path traversal is flattened into the inbox.
    put(&base, &token, "../../escape.png", b"data").unwrap();
    put(&base, &token, "..\\..\\escape2.png", b"data").unwrap();
    assert!(!tmp.path().join("escape.png").exists());
    assert!(!tmp.path().parent().unwrap().join("escape.png").exists());
    let inbox = tmp.path().join("inbox");
    let mut names: Vec<String> = std::fs::read_dir(&inbox)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["escape.png", "escape2.png"]);

    // Same name twice never overwrites.
    put(&base, &token, "escape.png", b"other").unwrap();
    assert_eq!(std::fs::read_dir(&inbox).unwrap().count(), 3);

    // Nothing was registered for rejected uploads.
    assert_eq!(src.received_count(), 3);
}

#[test]
fn restart_rotates_the_token() {
    let (src, _tmp, base, token) = started(1000);
    src.stop();
    assert!(src.pairing_url().is_none());
    src.start().unwrap();
    let new_token = src.pairing_token().unwrap();
    assert_ne!(new_token, token);
    let base2 = format!("http://{}", src.local_addr().unwrap());
    assert_eq!(put(&base2, &token, "a.png", b"x").err(), Some(403));
    put(&base2, &new_token, "a.png", b"x").unwrap();
    let _ = base;
}
