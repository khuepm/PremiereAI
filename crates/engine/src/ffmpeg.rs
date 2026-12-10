//! Locating and running the `ffmpeg` / `ffprobe` binaries.
//!
//! Lookup order:
//! 1. `PREMIEREAI_FFMPEG` — path to the `ffmpeg` binary (or to a directory
//!    containing `ffmpeg` and `ffprobe`); `ffprobe` is looked up next to it.
//! 2. A copy bundled next to the running executable (app bundles ship it in
//!    `Contents/MacOS` or `../Resources`).
//! 3. `PATH`.
//! 4. Common install locations (Homebrew on Apple Silicon / Intel, MacPorts,
//!    `/usr/bin`).

use crate::err;
use premiere_core::Result;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Resolved paths of the FFmpeg tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegPaths {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

/// A `Command` for a console tool that does not flash a console window
/// when spawned from the GUI app on Windows.
pub(crate) fn tool_command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn exe(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{EXE}"))
}

fn is_file(p: &Path) -> bool {
    p.is_file()
}

fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(cur) = std::env::current_exe()
        && let Some(dir) = cur.parent()
    {
        dirs.push(dir.to_path_buf());
        dirs.push(dir.join("../Resources"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin", "/snap/bin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs
}

/// Finds `ffmpeg` and `ffprobe` without caching (see [`FfmpegPaths::get`]).
pub fn locate() -> Option<FfmpegPaths> {
    if let Some(over) = std::env::var_os("PREMIEREAI_FFMPEG") {
        let over = PathBuf::from(over);
        let (ffmpeg, dir) = if over.is_dir() {
            (exe(&over, "ffmpeg"), over.clone())
        } else {
            (over.clone(), over.parent().map(Path::to_path_buf).unwrap_or_default())
        };
        if is_file(&ffmpeg) {
            let probe = exe(&dir, "ffprobe");
            let ffprobe = if is_file(&probe) {
                probe
            } else {
                find_in(&candidate_dirs(), "ffprobe")?
            };
            return Some(FfmpegPaths { ffmpeg, ffprobe });
        }
        log::warn!("PREMIEREAI_FFMPEG={} does not point to an ffmpeg binary", over.display());
    }
    let dirs = candidate_dirs();
    // Prefer a directory that has both tools so versions match.
    for d in &dirs {
        let (f, p) = (exe(d, "ffmpeg"), exe(d, "ffprobe"));
        if is_file(&f) && is_file(&p) {
            return Some(FfmpegPaths { ffmpeg: f, ffprobe: p });
        }
    }
    Some(FfmpegPaths {
        ffmpeg: find_in(&dirs, "ffmpeg")?,
        ffprobe: find_in(&dirs, "ffprobe")?,
    })
}

fn find_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| exe(d, name)).find(|p| is_file(p))
}

impl FfmpegPaths {
    /// The process-wide located tools (looked up once).
    ///
    /// Every FFmpeg-backed code path goes through here, so a build without
    /// the `ffmpeg` feature (iOS / Android) fails cleanly with
    /// [`premiere_core::Error::Unsupported`] and never spawns a process.
    #[cfg(not(feature = "ffmpeg"))]
    pub fn get() -> Result<&'static FfmpegPaths> {
        Err(premiere_core::Error::Unsupported(
            "FFmpeg is not part of this build: video decoding, audio mixing and FFmpeg export are unavailable".into(),
        ))
    }

    /// The process-wide located tools (looked up once).
    #[cfg(feature = "ffmpeg")]
    pub fn get() -> Result<&'static FfmpegPaths> {
        use std::sync::OnceLock;
        static PATHS: OnceLock<Option<FfmpegPaths>> = OnceLock::new();
        PATHS.get_or_init(locate).as_ref().ok_or_else(|| {
            premiere_core::Error::NotConfigured(
                "ffmpeg/ffprobe not found: install FFmpeg (e.g. `brew install ffmpeg`) or set PREMIEREAI_FFMPEG".into(),
            )
        })
    }

    pub fn ffmpeg_cmd(&self) -> Command {
        let mut c = tool_command(&self.ffmpeg);
        c.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
        c.stdin(Stdio::null());
        c
    }

    pub fn ffprobe_cmd(&self) -> Command {
        let mut c = tool_command(&self.ffprobe);
        c.args(["-v", "error"]);
        c.stdin(Stdio::null());
        c
    }
}

/// True when both `ffmpeg` and `ffprobe` were found.
pub fn ffmpeg_available() -> bool {
    FfmpegPaths::get().is_ok()
}

/// Runs a command to completion, failing with its stderr on a non-zero exit.
pub(crate) fn run(mut cmd: Command) -> Result<Output> {
    let out = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(err(format!(
            "{:?} failed ({}): {}",
            cmd.get_program(),
            out.status,
            tail(&stderr, 800)
        )));
    }
    Ok(out)
}

/// The last `max` bytes of a message (on a char boundary).
pub(crate) fn tail(s: &str, max: usize) -> &str {
    let s = s.trim();
    if s.len() <= max {
        return s;
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

/// Formats milliseconds as FFmpeg seconds (`12.345`).
pub(crate) fn secs(ms: f64) -> String {
    format!("{:.3}", ms.max(0.0) / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_seconds_and_tail() {
        assert_eq!(secs(1500.0), "1.500");
        assert_eq!(secs(-3.0), "0.000");
        assert_eq!(tail("hello world", 5), "world");
    }
}
