//! Encoder capability detection and selection.
//!
//! Selection is a pure function ([`select_encoder`]) over the encoders the
//! local FFmpeg build offers ([`EncoderCaps`]), the export settings, the
//! platform and a hardware self-test callback, so the full decision table is
//! unit tested on every OS without FFmpeg or a Mac.
//!
//! Policy:
//! * macOS + hardware acceleration: VideoToolbox (`h264_videotoolbox`,
//!   `hevc_videotoolbox`, `prores_videotoolbox`). H.264/HEVC are fed NV12
//!   and ProRes is fed UYVY 4:2:2 (both native VT layouts, so FFmpeg runs no
//!   swscale pass), `-allow_sw 1` so it still works on machines/VMs without
//!   the media engine, `-realtime 0` (offline quality), `-tag:v hvc1` for
//!   HEVC so QuickTime/Photos play it.
//! * Other platforms + hardware acceleration: NVENC, QSV, VAAPI.
//! * Every hardware encoder is used only if a short self-test encode
//!   succeeds (listing an encoder does not mean the GPU/driver/media engine
//!   is there). Each skipped candidate leaves a reason in
//!   [`EncoderChoice::notes`], so a software fallback is never silent.
//! * Fallback: libx264 / libx265 / prores_ks.

use crate::color::PixelFormat;
use crate::ffmpeg::FfmpegPaths;
use premiere_core::{ExportSettings, Result, VideoCodec};
use std::collections::{BTreeSet, HashMap};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    MacOs,
    Linux,
    Windows,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Encoders available in the local FFmpeg build (`ffmpeg -encoders`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncoderCaps {
    pub encoders: BTreeSet<String>,
}

impl EncoderCaps {
    /// Parses the output of `ffmpeg -encoders`.
    pub fn parse(text: &str) -> Self {
        let mut encoders = BTreeSet::new();
        let mut in_list = false;
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with("------") {
                in_list = true;
                continue;
            }
            if !in_list {
                continue;
            }
            let mut parts = t.split_whitespace();
            if let (Some(flags), Some(name)) = (parts.next(), parts.next())
                && flags.len() == 6
                && flags.starts_with(['V', 'A', 'S'])
            {
                encoders.insert(name.to_string());
            }
        }
        Self { encoders }
    }

    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            encoders: names.into_iter().map(str::to_string).collect(),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.encoders.contains(name)
    }

    /// Runs `ffmpeg -encoders` once per process.
    pub fn detect() -> Result<&'static EncoderCaps> {
        static CAPS: OnceLock<EncoderCaps> = OnceLock::new();
        if let Some(c) = CAPS.get() {
            return Ok(c);
        }
        let tools = FfmpegPaths::get()?;
        let mut cmd = tools.ffmpeg_cmd();
        cmd.arg("-encoders");
        let out = crate::ffmpeg::run(cmd)?;
        Ok(CAPS.get_or_init(|| Self::parse(&String::from_utf8_lossy(&out.stdout))))
    }
}

/// A fully specified video encoder configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct EncoderChoice {
    pub encoder: String,
    pub hardware: bool,
    /// What the engine writes to FFmpeg's stdin.
    pub input: PixelFormat,
    /// Arguments placed before the first `-i` (e.g. VAAPI device).
    pub global_args: Vec<String>,
    /// Video filter applied before encoding (e.g. VAAPI upload).
    pub filter: Option<String>,
    /// Encoder arguments (`-c:v ...` included).
    pub args: Vec<String>,
    /// Why preferred (hardware) encoders were not chosen, one line each.
    /// Empty when the first choice was taken or hardware was not requested.
    pub notes: Vec<String>,
}

impl EncoderChoice {
    fn new(encoder: &str, hardware: bool, input: PixelFormat) -> Self {
        Self {
            encoder: encoder.into(),
            hardware,
            input,
            global_args: vec![],
            filter: None,
            args: vec!["-c:v".into(), encoder.into()],
            notes: vec![],
        }
    }
    fn arg(mut self, k: &str, v: impl ToString) -> Self {
        self.args.push(k.into());
        self.args.push(v.to_string());
        self
    }
}

/// Target bitrate (bits/s) for bitrate-driven encoders.
pub fn target_bitrate(settings: &ExportSettings) -> u64 {
    let (w, h) = settings.dimensions();
    let q = settings.quality.clamp(0.0, 1.0) as f64;
    // Bits per pixel per frame: ~0.05 (small) .. 0.20 (excellent) for H.264.
    let mut bpp = 0.05 + 0.15 * q;
    if settings.codec == VideoCodec::Hevc {
        bpp *= 0.6;
    }
    (w as f64 * h as f64 * settings.fps.max(1) as f64 * bpp) as u64
}

fn crf(settings: &ExportSettings, best: f32, worst: f32) -> u32 {
    let q = settings.quality.clamp(0.0, 1.0);
    (worst + (best - worst) * q).round() as u32
}

fn hardware_candidates(codec: VideoCodec, platform: Platform) -> &'static [&'static str] {
    match (platform, codec) {
        (Platform::MacOs, VideoCodec::H264) => &["h264_videotoolbox"],
        (Platform::MacOs, VideoCodec::Hevc) => &["hevc_videotoolbox"],
        (Platform::MacOs, VideoCodec::ProRes) => &["prores_videotoolbox"],
        (_, VideoCodec::H264) => &["h264_nvenc", "h264_qsv", "h264_vaapi"],
        (_, VideoCodec::Hevc) => &["hevc_nvenc", "hevc_qsv", "hevc_vaapi"],
        (_, VideoCodec::ProRes) => &[],
    }
}

fn software_candidates(codec: VideoCodec) -> &'static [&'static str] {
    match codec {
        VideoCodec::H264 => &["libx264", "libopenh264"],
        VideoCodec::Hevc => &["libx265"],
        VideoCodec::ProRes => &["prores_ks", "prores"],
    }
}

/// Hardware encoders the selection tries, in priority order, for `codec` on
/// `platform`.
pub fn hardware_encoders(codec: VideoCodec, platform: Platform) -> &'static [&'static str] {
    hardware_candidates(codec, platform)
}

/// Software encoders the selection falls back to, in priority order.
pub fn software_encoders(codec: VideoCodec) -> &'static [&'static str] {
    software_candidates(codec)
}

/// Encoders that must pass a self-test before use: every hardware encoder.
/// VideoToolbox is tested too: its session can fail to open (e.g. HEVC or
/// ProRes on older Intel Macs, sandboxed VMs), and a failed test gives the
/// fallback a logged reason instead of a failed export.
pub fn needs_self_test(encoder: &str) -> bool {
    ["videotoolbox", "nvenc", "qsv", "vaapi", "amf", "mediafoundation"]
        .iter()
        .any(|k| encoder.contains(k))
}

/// Builds the configuration for a specific encoder name.
pub fn configure(encoder: &str, settings: &ExportSettings) -> EncoderChoice {
    let bitrate = target_bitrate(settings);
    let q = settings.quality.clamp(0.0, 1.0);
    let prores_profile = if q >= 0.9 { 3 } else { 2 }; // HQ : standard 422
    match encoder {
        "h264_videotoolbox" | "hevc_videotoolbox" => {
            let hevc = encoder.starts_with("hevc");
            let c = EncoderChoice::new(encoder, true, PixelFormat::Nv12)
                .arg("-b:v", bitrate)
                .arg("-maxrate", bitrate * 3 / 2)
                .arg("-bufsize", bitrate * 2)
                .arg("-allow_sw", 1)
                .arg("-realtime", 0)
                .arg("-profile:v", if hevc { "main" } else { "high" });
            if hevc { c.arg("-tag:v", "hvc1") } else { c }
        }
        "prores_videotoolbox" => EncoderChoice::new(encoder, true, PixelFormat::Uyvy422)
            .arg("-profile:v", prores_profile)
            .arg("-allow_sw", 1),
        "h264_nvenc" | "hevc_nvenc" => {
            let c = EncoderChoice::new(encoder, true, PixelFormat::Yuv420p)
                .arg("-preset", "p5")
                .arg("-tune", "hq")
                .arg("-rc", "vbr")
                .arg("-cq", crf(settings, 19.0, 33.0))
                .arg("-b:v", 0);
            if encoder.starts_with("hevc") { c.arg("-tag:v", "hvc1") } else { c }
        }
        "h264_qsv" | "hevc_qsv" => {
            let c = EncoderChoice::new(encoder, true, PixelFormat::Nv12)
                .arg("-preset", "medium")
                .arg("-global_quality", crf(settings, 19.0, 33.0));
            if encoder.starts_with("hevc") { c.arg("-tag:v", "hvc1") } else { c }
        }
        "h264_vaapi" | "hevc_vaapi" => {
            let mut c = EncoderChoice::new(encoder, true, PixelFormat::Nv12).arg("-qp", crf(settings, 19.0, 33.0));
            if encoder.starts_with("hevc") {
                c = c.arg("-tag:v", "hvc1");
            }
            c.global_args = vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()];
            c.filter = Some("format=nv12,hwupload".into());
            c
        }
        "libx264" => EncoderChoice::new(encoder, false, PixelFormat::Yuv420p)
            .arg("-preset", if q >= 0.9 { "medium" } else { "fast" })
            .arg("-crf", crf(settings, 17.0, 28.0))
            .arg("-profile:v", "high")
            .arg("-pix_fmt", "yuv420p"),
        "libx265" => EncoderChoice::new(encoder, false, PixelFormat::Yuv420p)
            .arg("-preset", "fast")
            .arg("-crf", crf(settings, 20.0, 32.0))
            .arg("-pix_fmt", "yuv420p")
            .arg("-tag:v", "hvc1")
            .arg("-x265-params", "log-level=error"),
        "libopenh264" => EncoderChoice::new(encoder, false, PixelFormat::Yuv420p).arg("-b:v", bitrate),
        "prores_ks" | "prores" => EncoderChoice::new(encoder, false, PixelFormat::Rgba)
            .arg("-profile:v", prores_profile)
            .arg("-vendor", "apl0")
            .arg("-pix_fmt", "yuv422p10le"),
        other => EncoderChoice::new(other, false, PixelFormat::Yuv420p).arg("-pix_fmt", "yuv420p"),
    }
}

/// Result of a hardware self-test: `Err` carries the reason.
pub type SelfTest = std::result::Result<(), String>;

/// Picks the encoder for `settings`.
///
/// `hw_ok(name)` is consulted for encoders where [`needs_self_test`] is
/// true. When hardware acceleration was requested but a software encoder is
/// returned, [`EncoderChoice::notes`] says why for every skipped candidate.
pub fn select_encoder(
    caps: &EncoderCaps,
    settings: &ExportSettings,
    platform: Platform,
    hw_ok: &dyn Fn(&str) -> SelfTest,
) -> Result<EncoderChoice> {
    let mut notes = Vec::new();
    if settings.hardware_acceleration {
        let candidates = hardware_candidates(settings.codec, platform);
        if candidates.is_empty() {
            notes.push(format!("no hardware {:?} encoder is supported on {platform:?}", settings.codec));
        }
        for &enc in candidates {
            if !caps.has(enc) {
                notes.push(format!("{enc}: not in this FFmpeg build"));
                continue;
            }
            if needs_self_test(enc)
                && let Err(why) = hw_ok(enc)
            {
                notes.push(format!("{enc}: self-test failed: {why}"));
                continue;
            }
            let mut c = configure(enc, settings);
            c.notes = notes;
            return Ok(c);
        }
    }
    let mut c = software_encoder(caps, settings)?;
    if settings.hardware_acceleration {
        for n in &notes {
            log::warn!("hardware encoder skipped: {n}");
        }
        log::warn!("using software encoder {} for {:?}", c.encoder, settings.codec);
    }
    c.notes = notes;
    Ok(c)
}

/// The software encoder for `settings.codec`.
pub fn software_encoder(caps: &EncoderCaps, settings: &ExportSettings) -> Result<EncoderChoice> {
    software_candidates(settings.codec)
        .iter()
        .find(|e| caps.has(e))
        .map(|e| configure(e, settings))
        .ok_or_else(|| {
            premiere_core::Error::Unsupported(format!(
                "this FFmpeg build has no encoder for {:?} (looked for {:?})",
                settings.codec,
                software_candidates(settings.codec)
            ))
        })
}

/// FFmpeg arguments of the hardware self-test for `choice`: five 320x240
/// frames in the pixel format the export would send, encoded to `null`.
pub fn self_test_args(choice: &EncoderChoice) -> Vec<String> {
    let mut a: Vec<String> = choice.global_args.clone();
    a.extend(["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=30:duration=0.2"].map(String::from));
    let filter = match (&choice.filter, choice.input) {
        (Some(f), _) => Some(f.clone()),
        (None, PixelFormat::Rgba) => None,
        (None, fmt) => Some(format!("format={}", fmt.ffmpeg_name())),
    };
    if let Some(f) = filter {
        a.extend(["-vf".to_string(), f]);
    }
    a.extend(choice.args.iter().cloned());
    a.extend(["-frames:v", "5", "-f", "null", "-"].map(String::from));
    a
}

/// Encodes a few synthetic frames to `-f null` to check that a hardware
/// encoder actually works here. Results are cached per process.
pub fn self_test(encoder: &str) -> SelfTest {
    static RESULTS: OnceLock<Mutex<HashMap<String, SelfTest>>> = OnceLock::new();
    let results = RESULTS.get_or_init(Default::default);
    if let Some(r) = results.lock().unwrap().get(encoder) {
        return r.clone();
    }
    let started = Instant::now();
    let r = run_self_test(encoder);
    match &r {
        Ok(()) => log::info!("encoder self-test {encoder}: ok ({} ms)", started.elapsed().as_millis()),
        Err(why) => log::warn!("encoder self-test {encoder}: unavailable: {why}"),
    }
    results.lock().unwrap().insert(encoder.to_string(), r.clone());
    r
}

fn run_self_test(encoder: &str) -> SelfTest {
    let tools = FfmpegPaths::get().map_err(|e| e.to_string())?;
    let choice = configure(encoder, &ExportSettings::default());
    let mut cmd = tools.ffmpeg_cmd();
    cmd.args(self_test_args(&choice));
    let mut child = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let _ = std::io::Read::read_to_string(&mut e, &mut s);
        }
        s
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let detail = summarize_stderr(&reader.join().unwrap_or_default());
    match status {
        Some(s) if s.success() => Ok(()),
        Some(s) => Err(format!("ffmpeg exited with {s}: {detail}")),
        None => Err(format!("timed out after 15 s: {detail}")),
    }
}

/// The first two meaningful lines of FFmpeg's stderr, without pointer
/// addresses and generic follow-up errors, at most ~200 bytes.
pub fn summarize_stderr(stderr: &str) -> String {
    const NOISE: &[&str] = &[
        "Nothing was written",
        "Error while filtering",
        "Conversion failed",
        "Error parsing global",
    ];
    let lines: Vec<String> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !NOISE.iter().any(|n| l.contains(n)))
        .map(|l| {
            // "[h264_nvenc @ 0x55d0c0] msg" -> "[h264_nvenc] msg"
            let mut out = String::with_capacity(l.len());
            let mut rest = l;
            while let Some(i) = rest.find(" @ 0x") {
                out.push_str(&rest[..i]);
                let tail = &rest[i + 5..];
                rest = &tail[tail.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(tail.len())..];
            }
            out.push_str(rest);
            out
        })
        .take(2)
        .collect();
    let s = if lines.is_empty() {
        "no error output".to_string()
    } else {
        lines.join("; ")
    };
    if s.len() <= 200 {
        return s;
    }
    let mut end = 200;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

/// Encoder for `settings` on this machine (detected caps, current platform,
/// cached hardware self-tests).
pub fn choose_encoder(settings: &ExportSettings) -> Result<EncoderChoice> {
    select_encoder(EncoderCaps::detect()?, settings, Platform::current(), &self_test)
}

#[cfg(test)]
mod tests {
    use super::*;
    use premiere_core::{AspectRatio, Resolution};

    const ALL: &[&str] = &[
        "libx264",
        "libx265",
        "prores_ks",
        "h264_videotoolbox",
        "hevc_videotoolbox",
        "prores_videotoolbox",
        "h264_nvenc",
        "hevc_nvenc",
        "h264_qsv",
        "h264_vaapi",
        "hevc_vaapi",
        "aac",
    ];

    const VT: &[&str] = &["h264_videotoolbox", "hevc_videotoolbox", "prores_videotoolbox"];

    fn settings(codec: VideoCodec, hw: bool) -> ExportSettings {
        ExportSettings {
            codec,
            hardware_acceleration: hw,
            ..Default::default()
        }
    }

    fn pick(caps: &[&str], codec: VideoCodec, hw: bool, platform: Platform, working: &[&str]) -> Option<String> {
        let caps = EncoderCaps::from_names(caps.iter().copied());
        let ok = |e: &str| {
            if working.contains(&e) {
                Ok(())
            } else {
                Err("no device".to_string())
            }
        };
        select_encoder(&caps, &settings(codec, hw), platform, &ok).ok().map(|c| c.encoder)
    }

    #[test]
    fn selection_table() {
        use Platform::*;
        use VideoCodec::*;
        type Case<'a> = (&'a [&'a str], VideoCodec, bool, Platform, &'a [&'a str], Option<&'a str>);
        let cases: &[Case] = &[
            // macOS: VideoToolbox once its self-test passes.
            (ALL, H264, true, MacOs, VT, Some("h264_videotoolbox")),
            (ALL, Hevc, true, MacOs, VT, Some("hevc_videotoolbox")),
            (ALL, ProRes, true, MacOs, VT, Some("prores_videotoolbox")),
            (ALL, H264, false, MacOs, VT, Some("libx264")),
            (ALL, ProRes, false, MacOs, VT, Some("prores_ks")),
            // VideoToolbox session cannot open (e.g. HEVC on an old Intel Mac).
            (ALL, Hevc, true, MacOs, &["h264_videotoolbox"], Some("libx265")),
            (ALL, H264, true, MacOs, &[], Some("libx264")),
            // NVENC etc. are never tried on macOS.
            (ALL, H264, true, MacOs, &["h264_nvenc"], Some("libx264")),
            // macOS FFmpeg built without VideoToolbox.
            (&["libx264", "libx265"], Hevc, true, MacOs, VT, Some("libx265")),
            // Linux: hardware only after a passing self-test, in priority order.
            (ALL, H264, true, Linux, &[], Some("libx264")),
            (ALL, H264, true, Linux, &["h264_nvenc"], Some("h264_nvenc")),
            (ALL, H264, true, Linux, &["h264_vaapi"], Some("h264_vaapi")),
            (ALL, H264, true, Linux, &["h264_vaapi", "h264_qsv"], Some("h264_qsv")),
            (ALL, Hevc, true, Linux, &["hevc_nvenc"], Some("hevc_nvenc")),
            (ALL, Hevc, false, Linux, &["hevc_nvenc"], Some("libx265")),
            (ALL, ProRes, true, Linux, &[], Some("prores_ks")),
            // VideoToolbox is never chosen off macOS.
            (&["h264_videotoolbox", "libx264"], H264, true, Windows, VT, Some("libx264")),
            (ALL, H264, true, Windows, &["h264_qsv"], Some("h264_qsv")),
            // Nothing suitable.
            (&["aac"], H264, true, Linux, &[], None),
            (&["libopenh264"], H264, false, Linux, &[], Some("libopenh264")),
        ];
        for (caps, codec, hw, platform, working, want) in cases {
            assert_eq!(
                pick(caps, *codec, *hw, *platform, working).as_deref(),
                *want,
                "{codec:?} hw={hw} {platform:?} working={working:?}"
            );
        }
    }

    #[test]
    fn encoder_arguments() {
        let s = ExportSettings {
            aspect: AspectRatio::Landscape16x9,
            resolution: Resolution::Hd1080,
            fps: 30,
            codec: VideoCodec::Hevc,
            quality: 0.75,
            hardware_acceleration: true,
        };
        let vt = configure("hevc_videotoolbox", &s);
        assert_eq!(vt.input, PixelFormat::Nv12);
        let args = vt.args.join(" ");
        assert!(
            args.contains("-allow_sw 1") && args.contains("-tag:v hvc1") && args.contains("-realtime 0"),
            "{args}"
        );
        let b: u64 = vt.args[vt.args.iter().position(|a| a == "-b:v").unwrap() + 1].parse().unwrap();
        assert!((6_000_000..6_100_000).contains(&b), "~6 Mbps for 1080p30 HEVC: {args}");
        let x264 = configure("libx264", &ExportSettings::default());
        assert!(x264.args.join(" ").contains("-crf 20"));
        assert_eq!(x264.input, PixelFormat::Yuv420p);
        let vaapi = configure("h264_vaapi", &s);
        assert!(vaapi.global_args.contains(&"-vaapi_device".to_string()) && vaapi.filter.is_some());
        assert!(needs_self_test("h264_nvenc") && needs_self_test("h264_videotoolbox") && !needs_self_test("libx264"));
        let prores = configure("prores_videotoolbox", &s);
        assert_eq!(prores.input, PixelFormat::Uyvy422, "native VT 4:2:2 layout, no swscale");
        assert!(prores.args.join(" ").contains("-profile:v 2"));
    }

    #[test]
    fn fallback_always_explains_itself() {
        let caps = EncoderCaps::from_names(ALL.iter().copied());
        let fail = |e: &str| -> SelfTest { Err(format!("{e} cannot open session")) };
        let c = select_encoder(&caps, &settings(VideoCodec::H264, true), Platform::MacOs, &fail).unwrap();
        assert_eq!(c.encoder, "libx264");
        assert_eq!(
            c.notes,
            ["h264_videotoolbox: self-test failed: h264_videotoolbox cannot open session"]
        );

        let no_vt = EncoderCaps::from_names(["libx264"]);
        let ok = |_: &str| -> SelfTest { Ok(()) };
        let c = select_encoder(&no_vt, &settings(VideoCodec::H264, true), Platform::MacOs, &ok).unwrap();
        assert_eq!(c.notes, ["h264_videotoolbox: not in this FFmpeg build"]);

        let c = select_encoder(&caps, &settings(VideoCodec::ProRes, true), Platform::Linux, &ok).unwrap();
        assert_eq!(c.encoder, "prores_ks");
        assert_eq!(c.notes.len(), 1, "{:?}", c.notes);

        // Hardware chosen, or hardware not requested: nothing to explain.
        let c = select_encoder(&caps, &settings(VideoCodec::Hevc, true), Platform::MacOs, &ok).unwrap();
        assert!(c.hardware && c.notes.is_empty());
        let c = select_encoder(&caps, &settings(VideoCodec::H264, false), Platform::MacOs, &fail).unwrap();
        assert!(!c.hardware && c.notes.is_empty());

        // Linux: every skipped candidate is listed, in order.
        let c = select_encoder(&caps, &settings(VideoCodec::H264, true), Platform::Linux, &fail).unwrap();
        assert_eq!(c.notes.len(), 3);
        assert!(c.notes[0].starts_with("h264_nvenc") && c.notes[2].starts_with("h264_vaapi"));
    }

    #[test]
    fn summarizes_ffmpeg_errors() {
        let nvenc = "[h264_nvenc @ 0x55742d11ca00] Cannot load libcuda.so.1\n[vost#0:0/h264_nvenc @ 0x55742d11ca00] Error while opening encoder\nError while filtering: Operation not permitted\n[out#0/null @ 0x55742d11b700] Nothing was written into output file\n";
        assert_eq!(
            summarize_stderr(nvenc),
            "[h264_nvenc] Cannot load libcuda.so.1; [vost#0:0/h264_nvenc] Error while opening encoder"
        );
        assert_eq!(summarize_stderr("\n"), "no error output");
        assert!(summarize_stderr(&"x".repeat(500)).len() <= 203);
    }

    #[test]
    fn self_test_uses_the_export_pixel_format() {
        let s = ExportSettings::default();
        let vt = self_test_args(&configure("h264_videotoolbox", &s)).join(" ");
        assert!(vt.contains("-vf format=nv12 -c:v h264_videotoolbox"), "{vt}");
        assert!(vt.ends_with("-frames:v 5 -f null -"), "{vt}");
        let pr = self_test_args(&configure("prores_videotoolbox", &s)).join(" ");
        assert!(pr.contains("-vf format=uyvy422"), "{pr}");
        let va = self_test_args(&configure("h264_vaapi", &s)).join(" ");
        assert!(va.starts_with("-vaapi_device /dev/dri/renderD128 -f lavfi"), "{va}");
        assert!(va.contains("-vf format=nv12,hwupload"), "{va}");
        // No FFmpeg-6-incompatible input options sneak in.
        assert!(!vt.contains("thread_queue_size"));
    }

    #[test]
    fn parses_encoder_list() {
        let text = "Encoders:\n V..... = Video\n A..... = Audio\n ------\n V....D libx264              libx264 H.264\n VFS... prores_ks            Apple ProRes\n A....D aac                  AAC\n";
        let caps = EncoderCaps::parse(text);
        assert_eq!(caps.encoders.len(), 3);
        assert!(caps.has("libx264") && caps.has("prores_ks") && caps.has("aac"));
        assert!(!caps.has("="));
    }
}
