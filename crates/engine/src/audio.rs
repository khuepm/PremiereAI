//! Audio: the music-lane mix (as an FFmpeg filter graph), waveform peaks
//! for the timeline UI and a simple energy-based beat detector.

use crate::err;
use crate::ffmpeg::{FfmpegPaths, secs};
use crate::plan::clip_starts;
use crate::probe::MediaInfo;
use premiere_core::{MediaAsset, MediaKind, Project, Result};
use std::fmt::Write;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Output sample rate of the mix.
pub const MIX_RATE: u32 = 48_000;

/// One FFmpeg audio input of the mix.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInput {
    pub path: PathBuf,
    /// Pass `-stream_loop -1` (used to loop files of unknown duration).
    pub stream_loop: bool,
}

/// A `-filter_complex` audio graph producing `[label]`, trimmed/padded to
/// the video duration. Input `k` of `inputs` is FFmpeg input `first_input + k`.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioGraph {
    pub inputs: Vec<AudioInput>,
    pub filter: String,
    pub label: String,
}

fn f3(ms: f64) -> String {
    secs(ms)
}

/// Common head of every chain: decode to 48 kHz stereo float.
fn head(input: usize) -> String {
    format!("[{input}:a]aresample={MIX_RATE},aformat=sample_fmts=fltp:channel_layouts=stereo")
}

fn fades(chain: &mut String, play_ms: f64, fade_in: f64, fade_out: f64) {
    let fi = fade_in.min(play_ms);
    let fo = fade_out.min(play_ms);
    if fi > 0.0 {
        let _ = write!(chain, ",afade=t=in:st=0:d={}", f3(fi));
    }
    if fo > 0.0 {
        let _ = write!(chain, ",afade=t=out:st={}:d={}", f3(play_ms - fo), f3(fo));
    }
}

/// Builds the audio mix of `project` for a video of `total_ms`.
///
/// * Music clips (`Timeline.music`): `atrim` from `source_in_ms`, `aloop`
///   when looping is needed and the source duration is known (otherwise
///   `-stream_loop -1`), `atrim` to the play length, `afade` in/out,
///   `volume`, `adelay` to `start_ms`.
/// * Original audio of video clips (when the file has an audio stream),
///   faded across their transitions.
/// * Everything is `amix`ed without normalisation, limited, padded with
///   silence and trimmed to exactly `total_ms`.
///
/// `info` returns probe results for an asset (duration, has_audio).
/// Returns `None` when there is nothing to mix.
pub fn build_audio_graph(
    project: &Project,
    total_ms: u64,
    first_input: usize,
    info: &dyn Fn(&MediaAsset) -> Option<MediaInfo>,
) -> Option<AudioGraph> {
    let total = total_ms as f64;
    let mut inputs: Vec<AudioInput> = Vec::new();
    let mut chains: Vec<String> = Vec::new();

    for m in &project.timeline.music {
        let Some(asset) = project.asset(&m.asset_id) else {
            log::warn!("music clip {} references missing asset {}", m.id, m.asset_id);
            continue;
        };
        let start = m.start_ms as f64;
        if start >= total || m.volume <= 0.0 {
            continue;
        }
        let src_in = m.source_in_ms as f64;
        let file_ms = info(asset).and_then(|i| i.duration_ms).map(|d| d as f64);
        let remaining = file_ms.map(|d| (d - src_in).max(0.0));
        let mut play = m.duration_ms.map(|d| d as f64).unwrap_or(total - start).min(total - start);
        let needs_loop = m.looped && remaining.is_none_or(|r| r < play);
        if !m.looped
            && let Some(r) = remaining
        {
            play = play.min(r);
        }
        if play <= 0.0 {
            continue;
        }
        let idx = first_input + inputs.len();
        let stream_loop = needs_loop && remaining.is_none();
        inputs.push(AudioInput {
            path: asset.path.clone(),
            stream_loop,
        });
        let mut c = head(idx);
        if src_in > 0.0 {
            let _ = write!(c, ",atrim=start={},asetpts=PTS-STARTPTS", f3(src_in));
        }
        if needs_loop && let Some(r) = remaining.filter(|r| *r > 0.0) {
            let samples = (r / 1000.0 * MIX_RATE as f64).ceil() as u64;
            let _ = write!(c, ",aloop=loop=-1:size={samples}");
        }
        let _ = write!(c, ",atrim=duration={},asetpts=PTS-STARTPTS", f3(play));
        fades(&mut c, play, m.fade_in_ms as f64, m.fade_out_ms as f64);
        if (m.volume - 1.0).abs() > 1e-4 {
            let _ = write!(c, ",volume={:.4}", m.volume);
        }
        if start > 0.0 {
            let _ = write!(c, ",adelay=delays={}:all=1", start.round() as u64);
        }
        chains.push(c);
    }

    // Original sound of video clips.
    let starts = clip_starts(&project.timeline);
    let clips = &project.timeline.clips;
    for (i, clip) in clips.iter().enumerate() {
        let Some(asset) = project.asset(&clip.asset_id) else { continue };
        if asset.kind != MediaKind::Video || !info(asset).is_some_and(|i| i.has_audio) {
            continue;
        }
        let start = starts[i] as f64;
        if start >= total {
            continue;
        }
        let play = (clip.duration_ms as f64).min(total - start);
        let fade_in = if i > 0 {
            clip.transition_in.map_or(0, |t| t.duration_ms)
        } else {
            0
        };
        let fade_out = clips.get(i + 1).and_then(|n| n.transition_in).map_or(0, |t| t.duration_ms);
        let idx = first_input + inputs.len();
        inputs.push(AudioInput {
            path: asset.path.clone(),
            stream_loop: false,
        });
        let mut c = head(idx);
        let _ = write!(
            c,
            ",atrim=start={}:duration={},asetpts=PTS-STARTPTS",
            f3(clip.source_in_ms as f64),
            f3(play)
        );
        fades(&mut c, play, fade_in as f64, fade_out as f64);
        if start > 0.0 {
            let _ = write!(c, ",adelay=delays={}:all=1", start.round() as u64);
        }
        chains.push(c);
    }

    if chains.is_empty() {
        return None;
    }
    let mut filter = String::new();
    for (k, c) in chains.iter().enumerate() {
        let _ = write!(filter, "{c}[a{k}];");
    }
    let tail = format!("apad=whole_dur={},atrim=duration={}", f3(total), f3(total));
    if chains.len() == 1 {
        let _ = write!(filter, "[a0]{tail}[aout]");
    } else {
        for k in 0..chains.len() {
            let _ = write!(filter, "[a{k}]");
        }
        let _ = write!(
            filter,
            "amix=inputs={}:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.97:level=disabled,{tail}[aout]",
            chains.len()
        );
    }
    Some(AudioGraph {
        inputs,
        filter,
        label: "aout".into(),
    })
}

/// Decodes the first audio stream of `path` to mono f32 at `rate` Hz.
pub fn decode_mono(path: &Path, rate: u32) -> Result<Vec<f32>> {
    let tools = FfmpegPaths::get()?;
    let mut cmd = tools.ffmpeg_cmd();
    cmd.arg("-i")
        .arg(path)
        .args(["-vn", "-sn", "-ac", "1", "-ar", &rate.to_string(), "-f", "f32le", "-"]);
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut stderr = child.stderr.take().expect("piped");
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let mut bytes = Vec::new();
    child.stdout.take().expect("piped").read_to_end(&mut bytes)?;
    let status = child.wait()?;
    let stderr = err_thread.join().unwrap_or_default();
    if !status.success() {
        return Err(err(format!(
            "decoding audio of {}: {}",
            path.display(),
            crate::ffmpeg::tail(&stderr, 400)
        )));
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}

/// Peak amplitude (0..=1) of `buckets` equal slices of the file, for drawing
/// a waveform. Files without audio yield silence.
pub fn waveform(path: &Path, buckets: usize) -> Result<Vec<f32>> {
    let samples = decode_mono(path, 8000)?;
    Ok(peaks(&samples, buckets))
}

pub(crate) fn peaks(samples: &[f32], buckets: usize) -> Vec<f32> {
    if buckets == 0 {
        return Vec::new();
    }
    let n = samples.len();
    (0..buckets)
        .map(|b| {
            let (s, e) = (b * n / buckets, ((b + 1) * n / buckets).max(b * n / buckets + 1).min(n));
            samples
                .get(s..e)
                .map_or(0.0, |w| w.iter().fold(0.0f32, |m, v| m.max(v.abs())).min(1.0))
        })
        .collect()
}

/// Suggested cut points (ms): onsets where short-term energy jumps above the
/// local average, at least 250 ms apart.
pub fn detect_beats(path: &Path) -> Result<Vec<u64>> {
    const RATE: u32 = 22_050;
    Ok(beats_from_samples(&decode_mono(path, RATE)?, RATE))
}

pub(crate) fn beats_from_samples(samples: &[f32], rate: u32) -> Vec<u64> {
    const HOP: usize = 512;
    let win = HOP * 2;
    if samples.len() < win * 4 {
        return Vec::new();
    }
    let energies: Vec<f32> = (0..(samples.len() - win) / HOP)
        .map(|i| samples[i * HOP..i * HOP + win].iter().map(|v| v * v).sum::<f32>() / win as f32)
        .collect();
    let hop_ms = HOP as f64 * 1000.0 / rate as f64;
    // ~1 s local history window.
    let hist = ((1000.0 / hop_ms) as usize).max(4);
    let global_mean = energies.iter().sum::<f32>() / energies.len() as f32;
    let min_gap = (250.0 / hop_ms).ceil() as usize;
    let mut beats = Vec::new();
    let mut last: Option<usize> = None;
    for i in 1..energies.len() {
        let lo = i.saturating_sub(hist);
        let hi = (i + hist / 4).min(energies.len());
        let local = energies[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
        let var = energies[lo..hi].iter().map(|e| (e - local).powi(2)).sum::<f32>() / (hi - lo) as f32;
        // Adaptive threshold (Patin 2003 style): stricter when the section is steady.
        let c = (1.55 - 0.5 * (var.sqrt() / (local + 1e-9)).min(1.0)).max(1.2);
        let e = energies[i];
        let rising = e > energies[i - 1];
        let peak = energies.get(i + 1).is_none_or(|n| e >= *n);
        if rising && peak && e > c * local && e > 0.1 * global_mean && last.is_none_or(|l| i - l >= min_gap) {
            beats.push((i as f64 * hop_ms + win as f64 * 500.0 / rate as f64).round() as u64);
            last = Some(i);
        }
    }
    beats
}

#[cfg(test)]
mod tests {
    use super::*;
    use premiere_core::{AudioClip, Clip, Transition};

    fn asset(name: &str, kind: MediaKind) -> MediaAsset {
        let mut a = MediaAsset::from_path(format!("/media/{name}")).unwrap();
        a.kind = kind;
        a
    }

    fn info_for(dur: Option<u64>, audio: bool) -> MediaInfo {
        MediaInfo {
            duration_ms: dur,
            has_audio: audio,
            ..Default::default()
        }
    }

    #[test]
    fn music_graph_loops_fades_and_trims() {
        let mut p = Project::new("t");
        let song = asset("song.mp3", MediaKind::Audio);
        let mut m = AudioClip::new(&song);
        m.source_in_ms = 2000;
        m.start_ms = 500;
        m.volume = 0.8;
        p.add_asset(song);
        p.timeline.music.push(m);
        let g = build_audio_graph(&p, 10_000, 1, &|_| Some(info_for(Some(6000), false))).unwrap();
        assert_eq!(g.inputs.len(), 1);
        assert!(!g.inputs[0].stream_loop);
        let f = &g.filter;
        assert!(f.starts_with("[1:a]aresample=48000"), "{f}");
        assert!(f.contains("atrim=start=2.000"), "{f}");
        // 4 s left in the file, 9.5 s to fill: loop 4 s worth of samples.
        assert!(f.contains("aloop=loop=-1:size=192000"), "{f}");
        assert!(f.contains("atrim=duration=9.500"), "{f}");
        assert!(
            f.contains("afade=t=in:st=0:d=0.500") && f.contains("afade=t=out:st=8.000:d=1.500"),
            "{f}"
        );
        assert!(f.contains("volume=0.8000") && f.contains("adelay=delays=500:all=1"), "{f}");
        assert!(f.ends_with("[a0]apad=whole_dur=10.000,atrim=duration=10.000[aout]"), "{f}");

        // Not looped: stops at the end of the file. Unknown duration + loop: -stream_loop.
        p.timeline.music[0].looped = false;
        let g = build_audio_graph(&p, 10_000, 1, &|_| Some(info_for(Some(6000), false))).unwrap();
        assert!(
            !g.filter.contains("aloop") && g.filter.contains("atrim=duration=4.000"),
            "{}",
            g.filter
        );
        p.timeline.music[0].looped = true;
        let g = build_audio_graph(&p, 10_000, 1, &|_| None).unwrap();
        assert!(g.inputs[0].stream_loop && !g.filter.contains("aloop"));
    }

    #[test]
    fn mixes_video_audio_and_skips_out_of_range() {
        let mut p = Project::new("t");
        let v = asset("clip.mp4", MediaKind::Video);
        let img = asset("still.jpg", MediaKind::Image);
        let song = asset("song.mp3", MediaKind::Audio);
        p.timeline.clips.push(Clip::new(&img, 2000));
        let mut c = Clip::new(&v, 3000);
        c.transition_in = Some(Transition::crossfade(500));
        c.source_in_ms = 1000;
        p.timeline.clips.push(c);
        let mut late = AudioClip::new(&song);
        late.start_ms = 60_000;
        p.timeline.music.push(AudioClip::new(&song));
        p.timeline.music.push(late);
        p.add_asset(v);
        p.add_asset(img);
        p.add_asset(song);
        let g = build_audio_graph(&p, 4500, 1, &|a| Some(info_for(Some(30_000), a.kind != MediaKind::Image))).unwrap();
        assert_eq!(g.inputs.len(), 2, "late music clip skipped");
        assert!(
            g.filter.contains("[2:a]") && g.filter.contains("atrim=start=1.000:duration=3.000"),
            "{}",
            g.filter
        );
        assert!(g.filter.contains("adelay=delays=1500:all=1"));
        assert!(g.filter.contains("amix=inputs=2"));
        // Nothing audible: no graph.
        let mut empty = Project::new("e");
        empty.timeline.clips.push(Clip::new(&asset("x.jpg", MediaKind::Image), 1000));
        assert!(build_audio_graph(&empty, 1000, 1, &|_| None).is_none());
    }

    #[test]
    fn peaks_and_beats_from_synthetic_signal() {
        let rate = 22_050u32;
        let mut s = vec![0.0f32; rate as usize * 4];
        // Quiet noise floor plus a click every 500 ms.
        for (i, v) in s.iter_mut().enumerate() {
            *v = 0.01 * ((i as f32 * 12.9898).sin() * 43758.545).fract();
        }
        for k in 0..8 {
            let at = k * rate as usize / 2 + 1000;
            for j in 0..600 {
                s[at + j] += 0.8 * (j as f32 * 0.3).sin() * (1.0 - j as f32 / 600.0);
            }
        }
        let beats = beats_from_samples(&s, rate);
        assert!(beats.len() >= 7 && beats.len() <= 8, "{beats:?}");
        for b in &beats {
            let off = (*b as i64 - 45) % 500;
            assert!(!(60..=440).contains(&off), "beat {b} not near a click: {beats:?}");
        }
        let p = peaks(&s, 8);
        assert_eq!(p.len(), 8);
        assert!(p.iter().all(|v| *v > 0.5 && *v <= 1.0));
        assert_eq!(peaks(&[], 3), vec![0.0, 0.0, 0.0]);
    }
}
