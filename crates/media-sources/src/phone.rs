//! Phone over the local network: a small upload server the phone reaches by
//! scanning a QR code. See `docs/media-sources.md` for the security model.

use crate::fsscan::ListingCache;
use crate::util::{create_unique, ct_eq, hex, make_asset, random_bytes, rfc3339, stream_copy, with_unique_file};
use premiere_core::{
    AppConfig, CancelToken, Error, ItemPage, ListQuery, MediaAsset, MediaKind, MediaSource, Progress, ProgressUpdate, RemoteItem, Result,
    SourceRef, SourceStatus, no_progress,
};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

const MAX_CONCURRENT_UPLOADS: usize = 8;
const UPLOAD_PAGE: &str = include_str!("upload_page.html");

#[derive(Debug, Clone)]
pub struct PhoneLanOptions {
    /// Interface to bind. `None` = the machine's LAN address (falls back to loopback).
    pub bind_ip: Option<IpAddr>,
    /// TCP port, `0` = pick a free one.
    pub port: u16,
    /// Host name or IP put in the pairing URL (`None` = the bound address).
    pub advertised_host: Option<String>,
    /// Where uploads are stored until imported.
    pub receive_dir: PathBuf,
    /// Largest accepted upload.
    pub max_file_bytes: u64,
}

impl Default for PhoneLanOptions {
    fn default() -> Self {
        Self {
            bind_ip: None,
            port: 0,
            advertised_host: None,
            receive_dir: AppConfig::data_dir().join("phone_inbox"),
            max_file_bytes: 8 * 1024 * 1024 * 1024,
        }
    }
}

/// Row-major QR code modules for custom rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub width: usize,
    /// `width * width` entries, `true` = dark module (no quiet zone).
    pub modules: Vec<bool>,
}

#[derive(Debug, Clone)]
struct Received {
    id: String,
    name: String,
    path: PathBuf,
    kind: MediaKind,
    size: u64,
    created_at: String,
}

struct Shared {
    received: Mutex<Vec<Received>>,
    active_uploads: AtomicUsize,
    opts: PhoneLanOptions,
}

struct Running {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    token: String,
    addr: SocketAddr,
    pairing_url: String,
}

pub struct PhoneLanSource {
    shared: Arc<Shared>,
    running: Mutex<Option<Running>>,
    cache: ListingCache,
}

impl PhoneLanSource {
    pub fn new(options: PhoneLanOptions) -> Self {
        Self {
            shared: Arc::new(Shared {
                received: Mutex::new(Vec::new()),
                active_uploads: AtomicUsize::new(0),
                opts: options,
            }),
            running: Mutex::new(None),
            cache: ListingCache::default(),
        }
    }

    /// Starts the upload server if it is not running. Each start uses a fresh pairing token.
    pub fn start(&self) -> Result<()> {
        let mut running = self.running.lock().unwrap();
        if running.is_some() {
            return Ok(());
        }
        let opts = &self.shared.opts;
        let ip = opts.bind_ip.or_else(detect_lan_ip).unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let server = tiny_http::Server::http(SocketAddr::new(ip, opts.port))
            .map_err(|e| Error::Network(format!("cannot start the phone upload server: {e}")))?;
        let addr = server
            .server_addr()
            .to_ip()
            .ok_or_else(|| Error::Network("upload server has no IP address".into()))?;
        let token = hex(&random_bytes::<16>());
        let host = opts.advertised_host.clone().unwrap_or_else(|| match addr.ip() {
            IpAddr::V6(v6) => format!("[{v6}]"),
            v4 => v4.to_string(),
        });
        let pairing_url = format!("http://{host}:{}/?t={token}", addr.port());

        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            let token = token.clone();
            let shared = self.shared.clone();
            std::thread::Builder::new()
                .name("phone-lan-server".into())
                .spawn(move || serve(server, stop, token, shared))
                .map_err(Error::Io)?
        };
        *running = Some(Running {
            stop,
            thread: Some(thread),
            token,
            addr,
            pairing_url,
        });
        Ok(())
    }

    /// Stops the server. Files already received stay importable.
    pub fn stop(&self) {
        let Some(mut r) = self.running.lock().unwrap().take() else { return };
        r.stop.store(true, Ordering::SeqCst);
        if let Some(t) = r.thread.take() {
            let _ = t.join();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.lock().unwrap().is_some()
    }

    /// Address the server is bound to.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.running.lock().unwrap().as_ref().map(|r| r.addr)
    }

    /// The current pairing token (also contained in the pairing URL).
    pub fn pairing_token(&self) -> Option<String> {
        self.running.lock().unwrap().as_ref().map(|r| r.token.clone())
    }

    /// URL the phone opens, e.g. `http://192.168.1.20:41234/?t=<token>`.
    pub fn pairing_url(&self) -> Option<String> {
        self.running.lock().unwrap().as_ref().map(|r| r.pairing_url.clone())
    }

    /// The pairing URL as a ready-to-draw SVG QR code.
    pub fn pairing_qr_svg(&self) -> Option<String> {
        let code = qrcode::QrCode::new(self.pairing_url()?.as_bytes()).ok()?;
        Some(
            code.render::<qrcode::render::svg::Color>()
                .min_dimensions(256, 256)
                .quiet_zone(true)
                .dark_color(qrcode::render::svg::Color("#000000"))
                .light_color(qrcode::render::svg::Color("#ffffff"))
                .build(),
        )
    }

    /// The pairing URL as a QR module matrix.
    pub fn pairing_qr_matrix(&self) -> Option<QrMatrix> {
        let code = qrcode::QrCode::new(self.pairing_url()?.as_bytes()).ok()?;
        Some(QrMatrix {
            width: code.width(),
            modules: code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect(),
        })
    }

    /// Number of uploads waiting to be imported.
    pub fn received_count(&self) -> usize {
        self.shared.received.lock().unwrap().len()
    }
}

impl Drop for PhoneLanSource {
    fn drop(&mut self) {
        self.stop();
    }
}

fn detect_lan_ip() -> Option<IpAddr> {
    // Connecting a UDP socket sends nothing; it only selects the outgoing interface.
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

fn serve(server: tiny_http::Server, stop: Arc<AtomicBool>, token: String, shared: Arc<Shared>) {
    let token = Arc::new(token);
    while !stop.load(Ordering::SeqCst) {
        let req = match server.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(_) => break,
        };
        if shared.active_uploads.load(Ordering::SeqCst) >= MAX_CONCURRENT_UPLOADS {
            let _ = req.respond(text("too many concurrent requests", 503));
            continue;
        }
        shared.active_uploads.fetch_add(1, Ordering::SeqCst);
        let shared = shared.clone();
        let token = token.clone();
        std::thread::spawn(move || {
            handle(req, &token, &shared);
            shared.active_uploads.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

type Resp = tiny_http::Response<std::io::Cursor<Vec<u8>>>;

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header")
}

fn text(msg: &str, status: u16) -> Resp {
    tiny_http::Response::from_string(msg)
        .with_status_code(status)
        .with_header(header("Content-Type", "text/plain; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn json(value: serde_json::Value, status: u16) -> Resp {
    tiny_http::Response::from_string(value.to_string())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json"))
        .with_header(header("Cache-Control", "no-store"))
}

fn handle(mut req: tiny_http::Request, token: &str, shared: &Shared) {
    let resp = route(&mut req, token, shared);
    let _ = req.respond(resp);
}

fn route(req: &mut tiny_http::Request, token: &str, shared: &Shared) -> Resp {
    let Ok(url) = url::Url::parse(&format!("http://phone.local{}", req.url())) else {
        return text("bad request", 400);
    };
    let query = |key: &str| url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    let authorised = query("t").is_some_and(|t| ct_eq(t.as_bytes(), token.as_bytes()));
    if !authorised {
        return text("forbidden", 403);
    }
    match (req.method(), url.path()) {
        (tiny_http::Method::Get, "/") => tiny_http::Response::from_string(UPLOAD_PAGE)
            .with_header(header("Content-Type", "text/html; charset=utf-8"))
            .with_header(header("Cache-Control", "no-store"))
            .with_header(header("Referrer-Policy", "no-referrer"))
            .with_header(header("X-Content-Type-Options", "nosniff")),
        (tiny_http::Method::Put | tiny_http::Method::Post, "/upload") => match query("name") {
            Some(name) => upload(req, &name, shared),
            None => text("missing file name", 400),
        },
        _ => text("not found", 404),
    }
}

fn upload(req: &mut tiny_http::Request, raw_name: &str, shared: &Shared) -> Resp {
    let name = crate::util::sanitize_file_name(raw_name);
    let Some(kind) = MediaKind::from_path(Path::new(&name)) else {
        return text("file type not allowed", 415);
    };
    let Some(len) = req.body_length() else {
        return text("Content-Length required", 411);
    };
    let len = len as u64;
    if len == 0 {
        return text("empty file", 400);
    }
    if len > shared.opts.max_file_bytes {
        return text("file too large", 413);
    }
    let noop = no_progress();
    let cancel = CancelToken::new();
    let result = with_unique_file(&shared.opts.receive_dir, &name, |file| {
        let mut body = req.as_reader().take(len);
        let n = stream_copy(&mut body, file, Some(len), Some(len), "upload", &name, &noop, &cancel)?;
        if n != len {
            return Err(Error::Invalid("upload interrupted".into()));
        }
        Ok(n)
    });
    match result {
        Ok((path, size)) => {
            let stored_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
            let id = premiere_core::new_id();
            shared.received.lock().unwrap().push(Received {
                id: id.clone(),
                name: stored_name.clone(),
                path,
                kind,
                size,
                created_at: rfc3339(SystemTime::now()),
            });
            json(serde_json::json!({ "id": id, "name": stored_name, "size": size }), 200)
        }
        Err(Error::Io(_)) => text("storage error", 500),
        Err(_) => text("upload failed", 400),
    }
}

impl MediaSource for PhoneLanSource {
    fn id(&self) -> &'static str {
        "phone"
    }

    fn display_name(&self) -> &'static str {
        "Phone (Wi-Fi)"
    }

    fn status(&self) -> SourceStatus {
        match self.local_addr() {
            Some(a) => SourceStatus::Connected {
                account: Some(a.to_string()),
            },
            None => SourceStatus::Disconnected,
        }
    }

    /// Starts the upload server; read the QR code / URL from
    /// [`PhoneLanSource::pairing_qr_svg`] / [`PhoneLanSource::pairing_url`].
    fn connect(&self, progress: Progress, cancel: CancelToken) -> Result<()> {
        cancel.check()?;
        self.start()?;
        let msg = match self.local_addr() {
            Some(a) => format!("Phone upload server listening on {a}"),
            None => "Phone upload server started".to_string(),
        };
        progress(ProgressUpdate::new(1.0, "connect", msg));
        Ok(())
    }

    fn disconnect(&self) -> Result<()> {
        self.stop();
        Ok(())
    }

    fn list(&self, query: &ListQuery) -> Result<ItemPage> {
        Ok(self.cache.page("phone", query, || {
            let mut items: Vec<RemoteItem> = self
                .shared
                .received
                .lock()
                .unwrap()
                .iter()
                .rev()
                .map(|r| RemoteItem {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    kind: r.kind,
                    size_bytes: Some(r.size),
                    width: None,
                    height: None,
                    duration_ms: None,
                    thumbnail_url: url::Url::from_file_path(&r.path).ok().map(|u| u.to_string()),
                    created_at: Some(r.created_at.clone()),
                })
                .collect();
            items.shrink_to_fit();
            items
        }))
    }

    /// Moves the received file into `dest_dir`.
    fn download(&self, item: &RemoteItem, dest_dir: &Path, progress: Progress, cancel: CancelToken) -> Result<MediaAsset> {
        cancel.check()?;
        let rec = self
            .shared
            .received
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.id == item.id)
            .cloned()
            .ok_or_else(|| Error::Invalid(format!("unknown phone upload: {}", item.id)))?;
        let (dest, file) = create_unique(dest_dir, &rec.name)?;
        drop(file);
        if std::fs::rename(&rec.path, &dest).is_err() {
            // Different file system: copy then delete.
            let mut input = std::fs::File::open(&rec.path)?;
            let mut out = std::fs::OpenOptions::new().write(true).truncate(true).open(&dest)?;
            let res = stream_copy(&mut input, &mut out, Some(rec.size), None, "copy", &rec.name, &progress, &cancel);
            if let Err(e) = res {
                drop(out);
                let _ = std::fs::remove_file(&dest);
                return Err(e);
            }
            std::fs::remove_file(&rec.path)?;
        } else {
            progress(ProgressUpdate::new(1.0, "copy", format!("{}: done", rec.name)));
        }
        self.shared.received.lock().unwrap().retain(|r| r.id != rec.id);
        let mut asset = make_asset(dest, rec.kind, SourceRef::new(self.id(), &rec.id));
        crate::probe(&mut asset);
        Ok(asset)
    }
}
