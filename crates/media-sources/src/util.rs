//! Helpers shared by all sources: file names, streaming copies, time
//! formatting, HTTP error mapping.

use premiere_core::{CancelToken, Error, MediaAsset, MediaKind, Progress, ProgressUpdate, Result, SourceRef};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_NAME_LEN: usize = 120;
const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4",
    "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Turns an untrusted file name (from a phone, a Drive item ...) into a safe
/// single path component: no directory parts, no control or reserved
/// characters, no leading dots, bounded length. Never returns an empty string.
pub fn sanitize_file_name(name: &str) -> String {
    // Keep only the last component, whatever separator the sender used.
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    let mut out = if cleaned.is_empty() { "file".to_string() } else { cleaned };

    // Bound the length but keep the extension.
    if out.chars().count() > MAX_NAME_LEN {
        let path = Path::new(&out);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.chars().take(10).collect::<String>());
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
        let keep = MAX_NAME_LEN - ext.as_ref().map(|e| e.chars().count() + 1).unwrap_or(0);
        let stem: String = stem.chars().take(keep).collect();
        out = match ext {
            Some(e) => format!("{stem}.{e}"),
            None => stem,
        };
    }
    let stem_lower = Path::new(&out)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if WINDOWS_RESERVED.contains(&stem_lower.as_str()) {
        out = format!("_{out}");
    }
    out
}

/// Atomically reserves a not-yet-existing file named `name` (or `name (1)`,
/// `name (2)` ...) in `dir` and returns its path and an open handle.
pub(crate) fn create_unique(dir: &Path, name: &str) -> Result<(PathBuf, File)> {
    std::fs::create_dir_all(dir)?;
    let name = sanitize_file_name(name);
    let p = Path::new(&name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file").to_string();
    let ext = p.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    for n in 0..10_000u32 {
        let candidate = if n == 0 {
            format!("{stem}{ext}")
        } else {
            format!("{stem} ({n}){ext}")
        };
        let path = dir.join(candidate);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Invalid(format!("cannot find a free file name for {name}")))
}

/// Copies `reader` into `file` in 64 KiB chunks, honouring cancellation,
/// reporting progress and enforcing an optional byte limit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn stream_copy(
    reader: &mut dyn Read,
    file: &mut File,
    total: Option<u64>,
    limit: Option<u64>,
    stage: &str,
    label: &str,
    progress: &Progress,
    cancel: &CancelToken,
) -> Result<u64> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    let mut last_reported = -1.0f32;
    loop {
        cancel.check()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if let Some(limit) = limit.filter(|l| written > *l) {
            return Err(Error::Invalid(format!("file exceeds the size limit of {limit} bytes")));
        }
        file.write_all(&buf[..n])?;
        if let Some(total) = total.filter(|t| *t > 0) {
            let f = (written as f32 / total as f32).min(1.0);
            if f - last_reported >= 0.01 {
                last_reported = f;
                progress(ProgressUpdate::new(f, stage, format!("{label}: {written}/{total} bytes")));
            }
        }
    }
    file.flush()?;
    progress(ProgressUpdate::new(1.0, stage, format!("{label}: done")));
    Ok(written)
}

/// Runs `f` with a freshly reserved unique file in `dir`; removes the file if
/// `f` fails.
pub(crate) fn with_unique_file<T>(dir: &Path, name: &str, f: impl FnOnce(&mut File) -> Result<T>) -> Result<(PathBuf, T)> {
    let (path, mut file) = create_unique(dir, name)?;
    match f(&mut file) {
        Ok(v) => Ok((path, v)),
        Err(e) => {
            drop(file);
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

/// Copies a local file into `dest_dir` with progress; returns the new path.
pub(crate) fn copy_with_progress(src: &Path, dest_dir: &Path, progress: &Progress, cancel: &CancelToken) -> Result<PathBuf> {
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let mut input = File::open(src)?;
    let total = input.metadata().ok().map(|m| m.len());
    let (path, _) = with_unique_file(dest_dir, name, |out| {
        stream_copy(&mut input, out, total, None, "copy", name, progress, cancel)
    })?;
    Ok(path)
}

/// Builds an asset for a downloaded file whose kind is already known.
pub(crate) fn make_asset(path: PathBuf, kind: MediaKind, source: SourceRef) -> MediaAsset {
    MediaAsset {
        id: premiere_core::new_id(),
        name: path.file_name().and_then(|n| n.to_str()).unwrap_or("untitled").to_string(),
        kind,
        path,
        source,
        duration_ms: None,
        width: None,
        height: None,
        has_alpha: false,
        tags: Vec::new(),
        thumbnail: None,
    }
}

/// RFC 3339 (UTC) representation of a timestamp.
pub(crate) fn rfc3339(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("OS random number generator unavailable");
    b
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time equality for secrets of equal public length.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Maps a `ureq` error onto the workspace error type. Never includes request
/// headers, so bearer tokens cannot leak.
pub(crate) fn http_err(e: ureq::Error) -> Error {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let snippet: String = body.chars().take(300).collect();
            let msg = format!("HTTP {code}: {snippet}");
            if code == 401 || code == 403 {
                Error::Auth(msg)
            } else {
                Error::Network(msg)
            }
        }
        ureq::Error::Transport(t) => Error::Network(t.to_string()),
    }
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent("PremiereAI")
        .build()
}

/// Parses the duration strings Google APIs use, e.g. `"5s"` or `"0.5s"`.
pub(crate) fn parse_duration_str(s: &str) -> Option<std::time::Duration> {
    let secs: f64 = s.trim().strip_suffix('s')?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then(|| std::time::Duration::from_secs_f64(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_traversal_and_junk() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("..\\..\\win\\evil.mp4"), "evil.mp4");
        assert_eq!(sanitize_file_name("a:b*c?.jpg"), "a_b_c_.jpg");
        assert_eq!(sanitize_file_name("..."), "file");
        assert_eq!(sanitize_file_name(""), "file");
        assert_eq!(sanitize_file_name(".hidden.png"), "hidden.png");
        assert_eq!(sanitize_file_name("CON.mp4"), "_CON.mp4");
        let long = format!("{}.mp4", "x".repeat(500));
        let s = sanitize_file_name(&long);
        assert!(s.chars().count() <= MAX_NAME_LEN && s.ends_with(".mp4"));
    }

    #[test]
    fn unique_names_do_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let (a, _) = create_unique(dir.path(), "clip.mp4").unwrap();
        let (b, _) = create_unique(dir.path(), "clip.mp4").unwrap();
        assert_eq!(a.file_name().unwrap(), "clip.mp4");
        assert_eq!(b.file_name().unwrap(), "clip (1).mp4");
    }

    #[test]
    fn rfc3339_formats() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339(UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)),
            "2023-11-14T22:13:20Z"
        );
    }

    #[test]
    fn durations_parse() {
        assert_eq!(parse_duration_str("5s"), Some(std::time::Duration::from_secs(5)));
        assert_eq!(parse_duration_str("0.5s"), Some(std::time::Duration::from_millis(500)));
        assert_eq!(parse_duration_str("x"), None);
    }

    #[test]
    fn ct_eq_works() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
    }
}
