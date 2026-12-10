mod common;

use common::*;
use premiere_core::{CancelToken, Error, GoogleConfig, ListQuery, MediaKind, MediaSource, SourceStatus, no_progress};
use premiere_media_sources::google::pkce_challenge;
use premiere_media_sources::{GoogleAuth, GoogleDriveSource, GoogleEndpoints, GooglePhotosSource};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn connected_config() -> GoogleConfig {
    GoogleConfig {
        client_id: "cid".into(),
        client_secret: "sec".into(),
        refresh_token: "rt-1".into(),
        account_email: "me@example.com".into(),
    }
}

/// Mock Google: token endpoint always hands out `at-<n>` valid for `expires_in`.
fn token_reply(rec: &Recorded, n: usize, expires_in: u64) -> Reply {
    assert_eq!(rec.method, "POST");
    Reply::json(json!({ "access_token": format!("at-{n}"), "expires_in": expires_in, "refresh_token": "rt-new", "token_type": "Bearer" }))
}

#[test]
fn oauth_connect_pkce_state_and_exchange() {
    let challenge: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mock = Mock::start(|rec, _| match rec.path() {
        "/token" => token_reply(rec, 1, 3600),
        "/userinfo" => {
            assert_eq!(rec.headers["authorization"], "Bearer at-1");
            Reply::json(json!({ "email": "user@example.com" }))
        }
        _ => Reply::status(404),
    });
    let auth = GoogleAuth::with_endpoints(
        GoogleConfig {
            client_id: "cid".into(),
            client_secret: "sec".into(),
            ..Default::default()
        },
        GoogleEndpoints::with_base(&mock.base),
    )
    .with_connect_timeout(Duration::from_secs(10));

    let saved: Arc<Mutex<Vec<GoogleConfig>>> = Arc::default();
    let s = saved.clone();
    auth.on_config_changed(move |c| s.lock().unwrap().push(c.clone()));

    let seen_url = challenge.clone();
    let auth = auth.with_browser_opener(Arc::new(move |consent: &str| {
        let u = url::Url::parse(consent).unwrap();
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(u.path(), "/auth");
        assert_eq!(q["client_id"], "cid");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["access_type"], "offline");
        for scope in ["drive.readonly", "photospicker.mediaitems.readonly", "userinfo.email"] {
            assert!(q["scope"].contains(scope), "missing scope {scope}");
        }
        assert!(q["redirect_uri"].starts_with("http://127.0.0.1:"));
        *seen_url.lock().unwrap() = Some(q["code_challenge"].clone());
        let redirect = q["redirect_uri"].clone();
        let state = q["state"].clone();
        std::thread::spawn(move || {
            // A forged redirect with the wrong state must be rejected and ignored.
            let bad = ureq::get(&format!("{redirect}/?code=evil&state=wrong")).call();
            assert!(matches!(bad, Err(ureq::Error::Status(400, _))));
            ureq::get(&format!("{redirect}/?code=the-code&state={state}")).call().unwrap();
        });
        Ok(())
    }));

    assert!(matches!(auth.config().refresh_token.as_str(), ""));
    auth.connect(no_progress(), CancelToken::new()).unwrap();

    let cfg = auth.config();
    assert_eq!(cfg.refresh_token, "rt-new");
    assert_eq!(cfg.account_email, "user@example.com");
    assert_eq!(saved.lock().unwrap().last().unwrap().refresh_token, "rt-new");

    let token_req = mock.recorded().into_iter().find(|r| r.path() == "/token").unwrap();
    assert_eq!(token_req.form("grant_type").unwrap(), "authorization_code");
    assert_eq!(token_req.form("code").unwrap(), "the-code");
    assert_eq!(token_req.form("client_secret").unwrap(), "sec");
    let verifier = token_req.form("code_verifier").unwrap();
    assert_eq!(&pkce_challenge(&verifier), challenge.lock().unwrap().as_ref().unwrap());
    assert_eq!(mock.count("/token"), 1, "the forged redirect must not reach the token endpoint");

    // The access token from the exchange is cached.
    assert_eq!(auth.access_token().unwrap(), "at-1");
    assert_eq!(mock.count("/token"), 1);

    auth.disconnect();
    assert!(!auth.is_connected());
    assert!(matches!(auth.access_token(), Err(Error::Auth(_))));
    assert_eq!(saved.lock().unwrap().last().unwrap().refresh_token, "");
}

#[test]
fn oauth_connect_times_out_and_can_be_cancelled() {
    let mock = Mock::start(|_, _| Reply::status(404));
    let cfg = GoogleConfig {
        client_id: "cid".into(),
        ..Default::default()
    };
    let noop: premiere_media_sources::google::OpenBrowser = Arc::new(|_| Ok(()));
    let auth = GoogleAuth::with_endpoints(cfg.clone(), GoogleEndpoints::with_base(&mock.base))
        .with_browser_opener(noop.clone())
        .with_connect_timeout(Duration::from_millis(300));
    assert!(matches!(auth.connect(no_progress(), CancelToken::new()), Err(Error::Auth(_))));

    let cancel = CancelToken::new();
    let c = cancel.clone();
    let auth = GoogleAuth::with_endpoints(cfg, GoogleEndpoints::with_base(&mock.base)).with_browser_opener(Arc::new(move |_| {
        c.cancel();
        Ok(())
    }));
    assert!(matches!(auth.connect(no_progress(), cancel), Err(Error::Cancelled)));

    let unconfigured = GoogleAuth::new(GoogleConfig::default());
    assert!(matches!(
        unconfigured.connect(no_progress(), CancelToken::new()),
        Err(Error::NotConfigured(_))
    ));
}

#[test]
fn access_token_refreshes_and_caches() {
    let n = Arc::new(Mutex::new(0usize));
    let counter = n.clone();
    let mock = Mock::start(move |rec, _| {
        let mut n = counter.lock().unwrap();
        *n += 1;
        token_reply(rec, *n, 3600)
    });
    let auth = GoogleAuth::with_endpoints(connected_config(), GoogleEndpoints::with_base(&mock.base));
    assert_eq!(auth.access_token().unwrap(), "at-1");
    assert_eq!(auth.access_token().unwrap(), "at-1");
    assert_eq!(mock.count("/token"), 1);
    let req = &mock.recorded()[0];
    assert_eq!(req.form("grant_type").unwrap(), "refresh_token");
    assert_eq!(req.form("refresh_token").unwrap(), "rt-1");

    // Tokens about to expire are refreshed on every use.
    let mock = Mock::start(|rec, _| token_reply(rec, 7, 5));
    let auth = GoogleAuth::with_endpoints(connected_config(), GoogleEndpoints::with_base(&mock.base));
    auth.access_token().unwrap();
    auth.access_token().unwrap();
    assert_eq!(mock.count("/token"), 2);
}

#[test]
fn revoked_refresh_token_is_an_auth_error() {
    let mock = Mock::start(|_, _| Reply {
        status: 400,
        content_type: "application/json",
        body: br#"{"error":"invalid_grant"}"#.to_vec(),
    });
    let auth = GoogleAuth::with_endpoints(connected_config(), GoogleEndpoints::with_base(&mock.base));
    assert!(matches!(auth.access_token(), Err(Error::Auth(_))));
}

#[test]
fn status_reflects_configuration() {
    let auth = Arc::new(GoogleAuth::new(GoogleConfig::default()));
    let drive = GoogleDriveSource::new(auth);
    assert!(matches!(drive.status(), SourceStatus::NotConfigured(_)));
    let auth = Arc::new(GoogleAuth::new(GoogleConfig {
        client_id: "x".into(),
        ..Default::default()
    }));
    assert_eq!(GoogleDriveSource::new(auth).status(), SourceStatus::Disconnected);
    let auth = Arc::new(GoogleAuth::new(connected_config()));
    assert_eq!(
        GoogleDriveSource::new(auth).status(),
        SourceStatus::Connected {
            account: Some("me@example.com".into())
        }
    );
}

fn drive_mock(content: Vec<u8>) -> Mock {
    Mock::start(move |rec, _| match rec.path() {
        "/token" => token_reply(rec, 1, 3600),
        "/drive/v3/files" => {
            assert_eq!(rec.headers["authorization"], "Bearer at-1");
            let q = rec.query("q").unwrap();
            if q.contains("application/vnd.google-apps.folder") {
                assert!(q.contains("'abc' in parents"));
                return Reply::json(json!({ "files": [{ "id": "f1", "name": "Trip", "mimeType": "application/vnd.google-apps.folder" }] }));
            }
            assert!(q.contains("'root' in parents"), "query: {q}");
            assert!(q.contains("trashed = false"));
            assert!(
                q.contains("mimeType contains 'image/'")
                    && q.contains("mimeType contains 'video/'")
                    && q.contains("mimeType contains 'audio/'")
            );
            let fields = rec.query("fields").unwrap();
            for f in ["thumbnailLink", "imageMediaMetadata", "videoMediaMetadata", "size", "createdTime"] {
                assert!(fields.contains(f), "fields lack {f}");
            }
            match rec.query("pageToken").as_deref() {
                None => Reply::json(json!({
                    "nextPageToken": "p2",
                    "files": [
                        { "id": "v1", "name": "clip.mp4", "mimeType": "video/mp4", "size": "300000", "createdTime": "2025-01-02T03:04:05Z",
                          "thumbnailLink": "https://t/v1", "videoMediaMetadata": { "width": 1920, "height": 1080, "durationMillis": "12500" } },
                        { "id": "i1", "name": "photo", "mimeType": "image/jpeg", "size": "1000",
                          "imageMediaMetadata": { "width": 4000, "height": 3000 } }
                    ]
                })),
                Some("p2") => {
                    Reply::json(json!({ "files": [ { "id": "a1", "name": "song.mp3", "mimeType": "audio/mpeg", "size": "10" } ] }))
                }
                Some(other) => panic!("unexpected page token {other}"),
            }
        }
        "/drive/v3/files/v1" => {
            assert_eq!(rec.query("alt").as_deref(), Some("media"));
            assert_eq!(rec.headers["authorization"], "Bearer at-1");
            Reply::bytes(content.clone())
        }
        _ => Reply::status(404),
    })
}

fn drive_source(mock: &Mock) -> GoogleDriveSource {
    GoogleDriveSource::new(Arc::new(GoogleAuth::with_endpoints(
        connected_config(),
        GoogleEndpoints::with_base(&mock.base),
    )))
}

#[test]
fn drive_lists_pages_and_folders() {
    let mock = drive_mock(Vec::new());
    let drive = drive_source(&mock);
    let page1 = drive.list(&ListQuery::default()).unwrap();
    assert_eq!(page1.next_page_token.as_deref(), Some("p2"));
    assert_eq!(page1.items.len(), 2);
    let v = &page1.items[0];
    assert_eq!(
        (v.kind, v.size_bytes, v.width, v.height, v.duration_ms),
        (MediaKind::Video, Some(300_000), Some(1920), Some(1080), Some(12_500))
    );
    assert_eq!(v.thumbnail_url.as_deref(), Some("https://t/v1"));
    assert_eq!(v.created_at.as_deref(), Some("2025-01-02T03:04:05Z"));
    // Names without an extension get one from the mime type.
    assert_eq!(page1.items[1].name, "photo.jpg");
    assert_eq!((page1.items[1].width, page1.items[1].height), (Some(4000), Some(3000)));

    let page2 = drive
        .list(&ListQuery {
            page_token: page1.next_page_token,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].kind, MediaKind::Audio);
    assert!(page2.next_page_token.is_none());

    let folders = drive.list_folders(Some("abc"), None).unwrap();
    assert_eq!(folders.folders.len(), 1);
    assert_eq!(folders.folders[0].name, "Trip");
}

#[test]
fn drive_download_reports_progress_and_writes_unique_files() {
    let content: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let mock = drive_mock(content.clone());
    let drive = drive_source(&mock);
    let item = drive.list(&ListQuery::default()).unwrap().items.remove(0);
    let dir = tempfile::tempdir().unwrap();

    let (progress, seen) = recording_progress();
    let asset = drive.download(&item, dir.path(), progress, CancelToken::new()).unwrap();
    assert_eq!(std::fs::read(&asset.path).unwrap(), content);
    assert_eq!(asset.source.provider, "google_drive");
    assert_eq!(asset.source.remote_id.as_deref(), Some("v1"));
    assert_eq!(asset.kind, MediaKind::Video);
    let seen = seen.lock().unwrap();
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "progress must not go backwards: {seen:?}");
    assert_eq!(*seen.last().unwrap(), 1.0);
    assert!(seen.len() > 3);

    // A second download of the same item never overwrites the first.
    let again = drive.download(&item, dir.path(), no_progress(), CancelToken::new()).unwrap();
    assert_ne!(again.path, asset.path);
    assert_eq!(again.path.file_name().unwrap(), "clip (1).mp4");
}

#[test]
fn drive_download_can_be_cancelled() {
    let mock = drive_mock(vec![7u8; 1_000_000]);
    let drive = drive_source(&mock);
    let item = drive.list(&ListQuery::default()).unwrap().items.remove(0);
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancelToken::new();
    let c = cancel.clone();
    let progress: premiere_core::Progress = Arc::new(move |u| {
        if u.fraction > 0.2 {
            c.cancel();
        }
    });
    let err = drive.download(&item, dir.path(), progress, cancel).unwrap_err();
    assert!(matches!(err, Error::Cancelled));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "partial file must be removed");
}

#[test]
fn photos_picker_full_flow() {
    let polls = Arc::new(Mutex::new(0usize));
    let p = polls.clone();
    let png = png_bytes(8, 6);
    let png2 = png.clone();
    let mock = Mock::start(move |rec, base| match (rec.method.as_str(), rec.path()) {
        (_, "/token") => token_reply(rec, 1, 3600),
        ("POST", "/photos/v1/sessions") => Reply::json(json!({
            "id": "sess1", "pickerUri": "https://photos.google.com/picker/sess1",
            "pollingConfig": { "pollInterval": "0.05s", "timeoutIn": "30s" }, "mediaItemsSet": false
        })),
        ("GET", "/photos/v1/sessions/sess1") => {
            let mut n = p.lock().unwrap();
            *n += 1;
            Reply::json(
                json!({ "id": "sess1", "pollingConfig": { "pollInterval": "0.05s", "timeoutIn": "30s" }, "mediaItemsSet": *n >= 3 }),
            )
        }
        ("GET", "/photos/v1/mediaItems") => {
            assert_eq!(rec.query("sessionId").as_deref(), Some("sess1"));
            assert_eq!(rec.headers["authorization"], "Bearer at-1");
            match rec.query("pageToken").as_deref() {
                None => Reply::json(json!({
                    "nextPageToken": "n2",
                    "mediaItems": [{ "id": "m1", "createTime": "2025-05-05T10:00:00Z", "type": "PHOTO",
                        "mediaFile": { "baseUrl": format!("{base}/dl/m1"), "mimeType": "image/png", "filename": "IMG_1.png",
                                       "mediaFileMetadata": { "width": 8, "height": 6 } } }]
                })),
                Some("n2") => Reply::json(json!({
                    "mediaItems": [{ "id": "m2", "type": "VIDEO",
                        "mediaFile": { "baseUrl": format!("{base}/dl/m2"), "mimeType": "video/mp4", "filename": "MOV_2.mp4" } }]
                })),
                _ => Reply::status(400),
            }
        }
        ("GET", "/dl/m1=d") => Reply::bytes(png2.clone()),
        ("GET", "/dl/m2=dv") => Reply::bytes(vec![1, 2, 3, 4, 5]),
        ("DELETE", "/photos/v1/sessions/sess1") => Reply::json(json!({})),
        _ => Reply::status(404),
    });
    let photos = GooglePhotosSource::new(Arc::new(GoogleAuth::with_endpoints(
        connected_config(),
        GoogleEndpoints::with_base(&mock.base),
    )));

    // Without a session there is nothing to browse.
    assert!(photos.list(&ListQuery::default()).unwrap().items.is_empty());

    let session = photos.create_session(Some(50)).unwrap();
    assert_eq!(session.picker_uri, "https://photos.google.com/picker/sess1");
    assert_eq!(session.poll_interval, Duration::from_millis(50));
    assert!(!session.media_items_set);
    let create = mock
        .recorded()
        .into_iter()
        .find(|r| r.method == "POST" && r.path() == "/photos/v1/sessions")
        .unwrap();
    assert!(String::from_utf8_lossy(&create.body).contains("maxItemCount"));

    let done = photos.wait_for_selection(&session, &no_progress(), &CancelToken::new()).unwrap();
    assert!(done.media_items_set);
    assert_eq!(*polls.lock().unwrap(), 3);

    let query = ListQuery {
        container: Some(session.id.clone()),
        ..Default::default()
    };
    let page1 = photos.list(&query).unwrap();
    assert_eq!(page1.items.len(), 1);
    assert_eq!((page1.items[0].width, page1.items[0].height), (Some(8), Some(6)));
    let page2 = photos
        .list(&ListQuery {
            page_token: page1.next_page_token.clone(),
            ..query.clone()
        })
        .unwrap();
    assert_eq!(page2.items[0].kind, MediaKind::Video);

    let dir = tempfile::tempdir().unwrap();
    let img = photos
        .download(&page1.items[0], dir.path(), no_progress(), CancelToken::new())
        .unwrap();
    assert_eq!(std::fs::read(&img.path).unwrap(), png);
    assert_eq!((img.width, img.height), (Some(8), Some(6)));
    assert_eq!(img.source.provider, "google_photos");
    let vid = photos
        .download(&page2.items[0], dir.path(), no_progress(), CancelToken::new())
        .unwrap();
    assert_eq!(std::fs::read(&vid.path).unwrap(), vec![1, 2, 3, 4, 5]);
    assert_eq!(vid.kind, MediaKind::Video);
    // Downloads of the bytes use the bearer token too.
    assert!(
        mock.recorded()
            .iter()
            .filter(|r| r.path().starts_with("/dl/"))
            .all(|r| r.headers["authorization"] == "Bearer at-1")
    );

    photos.delete_session(&session.id).unwrap();
    assert_eq!(mock.count("/photos/v1/sessions/sess1"), 4);
    // Base URLs are forgotten with the session.
    assert!(
        photos
            .download(&page1.items[0], dir.path(), no_progress(), CancelToken::new())
            .is_err()
    );
}

#[test]
fn photos_wait_can_be_cancelled() {
    let mock = Mock::start(|rec, _| match rec.path() {
        "/token" => token_reply(rec, 1, 3600),
        _ => Reply::json(json!({ "id": "s", "pollingConfig": { "pollInterval": "0.05s", "timeoutIn": "30s" }, "mediaItemsSet": false })),
    });
    let photos = GooglePhotosSource::new(Arc::new(GoogleAuth::with_endpoints(
        connected_config(),
        GoogleEndpoints::with_base(&mock.base),
    )));
    let session = photos.create_session(None).unwrap();
    let cancel = CancelToken::new();
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c.cancel();
    });
    assert!(matches!(
        photos.wait_for_selection(&session, &no_progress(), &cancel),
        Err(Error::Cancelled)
    ));
}
