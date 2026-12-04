# Media sources

`crates/media-sources` (`premiere-media-sources`) implements `premiere_core::MediaSource` for every place media can come from. All APIs are blocking (`ureq`, `tiny_http`); call them from a background executor.

| id | Type | What it is |
|---|---|---|
| `local` | `LocalFolderSource` | Recursive scan of a folder on disk |
| `google_drive` | `GoogleDriveSource` | Drive v3 browse + download |
| `google_photos` | `GooglePhotosSource` | Google Photos **Picker API** (user picks items in Google's UI) |
| `phone` | `PhoneLanSource` | Phone uploads over Wi-Fi after scanning a QR code |
| `device` | `DeviceSource` | Phone / camera / SD card mounted with a `DCIM` folder |

`all_sources(&AppConfig)` returns them as `Vec<Arc<dyn MediaSource>>`. UIs usually want `SourceRegistry::new(&config, listener)` instead: it exposes the concrete types (`registry.photos.create_session()`, `registry.phone.pairing_qr_svg()` ...) and takes a callback that receives the updated `GoogleConfig` after connect/disconnect, so the caller can store it in `AppConfig::google` and save.

Common conventions: `list` returns newest-first pages (`ItemPage.next_page_token`), `download` copies/moves into `dest_dir` with a sanitised, never-overwriting file name (`clip.mp4`, `clip (1).mp4` ...), reports `Progress`, honours `CancelToken` and removes partial files on failure or cancel. Returned `MediaAsset`s have image width/height filled by `probe()`; video/audio duration is left to the engine.

## Google OAuth (desktop)

`GoogleAuth` (shared by Drive and Photos) implements the Authorization Code flow with PKCE (S256) and a loopback redirect (RFC 8252):

1. `connect()` starts a listener on `127.0.0.1:<random port>`, builds the consent URL (`access_type=offline`, `prompt=consent`, random `state`, `code_challenge`) and passes it to the "open browser" callback (default: the `open` crate; replace with `GoogleAuth::with_browser_opener`).
2. It waits (default 5 minutes, `with_connect_timeout`) for the redirect, honouring `CancelToken`. Requests with a wrong `state` are answered with 400 and ignored.
3. The code is exchanged for tokens (`code_verifier` sent), the account e-mail is read from the userinfo endpoint, and `refresh_token` + `account_email` are stored in the `GoogleConfig` (the caller persists `AppConfig`).
4. `access_token()` returns a cached access token and refreshes it with the refresh token one minute before expiry. A revoked/expired refresh token yields `Error::Auth`; the UI should offer to reconnect.

Scopes: `drive.readonly`, `photospicker.mediaitems.readonly`, `userinfo.email`.

All Google URLs (accounts, token, Drive, Photos Picker, userinfo) live in `GoogleEndpoints`; tests point them at a local mock (`GoogleEndpoints::with_base`).

### Creating the Google Cloud OAuth client

1. Open <https://console.cloud.google.com/>, create (or pick) a project.
2. **APIs & Services > Library**: enable **Google Drive API** and **Google Photos Picker API**.
3. **APIs & Services > OAuth consent screen** (Google Auth platform): choose *External*, fill in the app name and your e-mail, and add the three scopes above. While the app is in *Testing*, add your Google account under **Test users**. (In Testing mode refresh tokens expire after 7 days; publish the app, or accept re-consent, for longer-lived logins. `drive.readonly` is a restricted scope: public distribution requires Google's verification.)
4. **Credentials > Create credentials > OAuth client ID**, application type **Desktop app**.
5. Copy the client ID and client secret into PremiereAI's settings (`AppConfig::google.client_id` / `client_secret`). For desktop clients the secret is not confidential, but Google still requires sending it on token requests.

No redirect URI needs to be registered: Desktop clients accept `http://127.0.0.1:<any port>`.

## Google Drive

`list` runs `files.list` with `trashed = false`, `'<folder>' in parents` (default `root`) and a mime filter (`image/`, `video/`, `audio/`, narrowed by `ListQuery::kinds`), ordered by `createdTime desc`, `pageSize` up to 1000, and the fields `id,name,mimeType,size,createdTime,thumbnailLink,imageMediaMetadata,videoMediaMetadata` (so width/height/duration are available without downloading). Shared drives are included. Items whose Drive name has no media extension get one from the mime type.

`list_folders(parent, page_token)` returns sub-folders for a folder browser; use a folder id as `ListQuery::container`.

`download` streams `files/{id}?alt=media` to disk in 64 KiB chunks with progress (from `Content-Length`) and cancellation. Google-native documents (Docs, Sheets) are not media and are filtered out.

## Google Photos (Picker API)

Since 31 March 2025 the Photos Library API can no longer read a user's whole library, only items the app created. The **Picker API** lets the user choose items in Google's own UI instead. Flow:

```rust
let photos = &registry.photos;
photos.connect(progress, cancel)?;                       // OAuth, same login as Drive
let session = photos.create_session(Some(100))?;         // max items is optional
open::that(&session.picker_uri)?;                        // or show a QR code for the phone
photos.wait_for_selection(&session, &progress, &cancel)?; // polls per pollingConfig
let page = photos.list(&ListQuery { container: Some(session.id.clone()), ..Default::default() })?;
let asset = photos.download(&page.items[0], dest, progress, cancel)?;
photos.delete_session(&session.id)?;                      // also forgets the baseUrls
```

Limits to know:

- There is no browsing, search or albums API: the user picks inside Google's UI, and `list` without a session id returns nothing.
- A session expires (`pollingConfig.timeoutIn`, typically ~30 minutes); polling faster than `pollInterval` is not allowed (the crate sleeps for the interval Google returns).
- `baseUrl`s expire after about 60 minutes and are only valid with the bearer token. List again (a new session) after that. The crate keeps the `baseUrl`s in memory, so `download` only works for items returned by a previous `list`.
- Images download with `=d` (original bytes, EXIF kept), videos with `=dv`. Freshly uploaded videos may still be processing and fail until Google finishes.
- File size and video duration are not part of the picker metadata (`size_bytes`/`duration_ms` are `None`). Thumbnails need the bearer token: use `fetch_thumbnail(item_id, max_px)` instead of a plain URL.
- Google may strip some metadata (for example location) from picker downloads.

## Phone over Wi-Fi (`PhoneLanSource`)

`connect()` starts a small HTTP server (`tiny_http`) on the machine's LAN address (detected without sending traffic; falls back to loopback) and a random port. `pairing_url()` is `http://<lan-ip>:<port>/?t=<token>`; `pairing_qr_svg()` and `pairing_qr_matrix()` render it as a QR code for the UI. The phone scans it and gets a single self-contained, mobile-friendly page with a multi-file picker and per-file progress bars. The page sends each file with one raw-body `PUT /upload?t=<token>&name=<file name>` (no multipart), one file at a time.

Received files are stored in `PhoneLanOptions::receive_dir` (default `<data dir>/PremiereAI/phone_inbox`) and appear in `list` immediately (newest first). `download` **moves** the file into the project's `dest_dir` (copy + delete across file systems). `disconnect()` stops the server; already received files stay importable. Every `start` creates a new token.

Security model:

- **Pairing token**: 128 random bits from the OS RNG (32 hex chars), required on every request (page and upload), compared in constant time. Anything else gets `403` with no information. Regenerated each time the server starts. Show the QR code only on the user's own screen.
- **Plain HTTP on the local network**: traffic is not encrypted. Anyone on the same Wi-Fi who can sniff packets (or who sees the QR code) can learn the token for the lifetime of the session, so use it on a trusted network and disconnect when done. The server binds only the LAN interface, never `0.0.0.0`.
- **Allow-list**: only extensions known to `MediaKind::from_path` (images, video, audio) are accepted; everything else gets `415`.
- **File names** are sanitised: directory components, control characters, `<>:"|?*`, leading dots and Windows reserved names are removed, length is capped, and an existing name is never overwritten (`name (1).ext`). Path traversal (`../../x.png`) ends up as `x.png` inside the inbox.
- **Size limit**: `max_file_bytes` (default 8 GiB) is enforced from `Content-Length` (`413`; chunked bodies without a length get `411`) and again while streaming. Uploads are streamed to disk in 64 KiB chunks, never buffered; interrupted or short uploads are deleted.
- At most 8 requests are handled concurrently (`503` beyond that).

## Phone / camera over USB (`DeviceSource`)

Looks for volumes that contain a `DCIM` folder: macOS `/Volumes/*`, Linux `/media/$USER/*`, `/run/media/$USER/*` and `/run/user/$UID/gvfs/*/*` (MTP / gphoto2 mounts by the file manager), Windows drive letters `D:` to `Z:`. Roots are injectable (`DeviceSource::with_roots`); each root may be a volume itself or hold volumes up to two levels below it. `devices()` lists them; their `id` is usable as `ListQuery::container` (default: all devices together).

`list` scans `DCIM` recursively (hidden entries and symlinks skipped), newest first by modification time, paginated through a page token (the scan is cached between pages and refreshed on the first page). `download` copies with progress; it refuses any path that is not inside a connected device's `DCIM` folder.

Phones must be unlocked and set to "File transfer" (Android) or trusted (iOS needs a camera-roll mounting tool; iPhones are not mounted as drives on all platforms). If nothing shows up, use the Wi-Fi source or Google Photos.

## Local folder (`LocalFolderSource`)

`set_folder(Some(path))` (or `ListQuery::container = Some(path)` to scan an arbitrary folder, e.g. a freshly picked one) and `list` scans recursively with the same rules as the USB source. `download` copies the file into `dest_dir`; `import_in_place(item)` registers the original file without copying.
