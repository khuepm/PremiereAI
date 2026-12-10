//! The `.premiere` project format (versioned JSON).

use crate::{Filter, MediaAsset, MotionSpec, Transition};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const PROJECT_FORMAT_VERSION: u32 = 1;
pub const PROJECT_EXTENSION: &str = "premiere";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AspectRatio {
    #[default]
    #[serde(rename = "16:9")]
    Landscape16x9,
    #[serde(rename = "9:16")]
    Portrait9x16,
    #[serde(rename = "1:1")]
    Square,
    #[serde(rename = "4:5")]
    Portrait4x5,
}

impl AspectRatio {
    pub const ALL: [AspectRatio; 4] = [Self::Landscape16x9, Self::Portrait9x16, Self::Square, Self::Portrait4x5];

    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape16x9 => "16:9",
            Self::Portrait9x16 => "9:16",
            Self::Square => "1:1",
            Self::Portrait4x5 => "4:5",
        }
    }
    pub fn ratio(self) -> f32 {
        match self {
            Self::Landscape16x9 => 16.0 / 9.0,
            Self::Portrait9x16 => 9.0 / 16.0,
            Self::Square => 1.0,
            Self::Portrait4x5 => 4.0 / 5.0,
        }
    }
    /// Pixel dimensions (even numbers) whose short side is `short_side`.
    pub fn dimensions(self, short_side: u32) -> (u32, u32) {
        let even = |v: f32| ((v.round() as u32) + 1) & !1;
        let r = self.ratio();
        if r >= 1.0 {
            (even(short_side as f32 * r), short_side)
        } else {
            (short_side, even(short_side as f32 / r))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub aspect: AspectRatio,
    pub fps: u32,
    /// Background colour behind media, `#rrggbb`.
    pub background: String,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            aspect: AspectRatio::default(),
            fps: 30,
            background: "#000000".into(),
        }
    }
}

/// Semantic role of a clip; drives the colour coding of Smart Timeline blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipRole {
    #[default]
    Scene,
    Face,
    Aerial,
    CloseUp,
    Title,
    AiGenerated,
}

/// An extra image composited above a clip (e.g. an AI generated cut-out
/// with a transparent background), with its own motion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayLayer {
    pub id: String,
    pub asset_id: String,
    #[serde(default)]
    pub motion: MotionSpec,
}

/// A block on the main (sequential) video track. Clips play one after the
/// other; `transition_in` overlaps a clip with its predecessor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: String,
    pub asset_id: String,
    pub label: String,
    #[serde(default)]
    pub role: ClipRole,
    /// On-screen duration.
    pub duration_ms: u64,
    /// Offset into the source media (video only).
    #[serde(default)]
    pub source_in_ms: u64,
    #[serde(default)]
    pub motion: MotionSpec,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<Transition>,
    #[serde(default)]
    pub overlays: Vec<OverlayLayer>,
}

impl Clip {
    pub fn new(asset: &MediaAsset, duration_ms: u64) -> Self {
        Self {
            id: crate::new_id(),
            asset_id: asset.id.clone(),
            label: asset.name.clone(),
            role: ClipRole::default(),
            duration_ms,
            source_in_ms: 0,
            motion: MotionSpec::default(),
            filters: Vec::new(),
            transition_in: None,
            overlays: Vec::new(),
        }
    }
}

/// A piece of music / audio placed on the music track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub id: String,
    pub asset_id: String,
    /// Position on the timeline.
    #[serde(default)]
    pub start_ms: u64,
    /// Offset into the source audio.
    #[serde(default)]
    pub source_in_ms: u64,
    /// `None` = play until the end of the timeline (or of the file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Linear gain, 1.0 = unchanged.
    pub volume: f32,
    #[serde(default)]
    pub fade_in_ms: u64,
    #[serde(default)]
    pub fade_out_ms: u64,
    /// Loop the audio when it is shorter than the timeline.
    #[serde(default)]
    pub looped: bool,
}

impl AudioClip {
    pub fn new(asset: &MediaAsset) -> Self {
        Self {
            id: crate::new_id(),
            asset_id: asset.id.clone(),
            start_ms: 0,
            source_in_ms: 0,
            duration_ms: None,
            volume: 1.0,
            fade_in_ms: 500,
            fade_out_ms: 1500,
            looped: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Timeline {
    /// Sequential video/image clips.
    #[serde(default)]
    pub clips: Vec<Clip>,
    /// Music channel that runs alongside the video.
    #[serde(default)]
    pub music: Vec<AudioClip>,
}

impl Timeline {
    /// Start time of clip `index`, accounting for transition overlaps.
    pub fn clip_start_ms(&self, index: usize) -> u64 {
        let mut t: u64 = 0;
        for (i, c) in self.clips.iter().enumerate() {
            let overlap = if i == 0 {
                0
            } else {
                c.transition_in.map(|x| x.duration_ms).unwrap_or(0)
            };
            t = t.saturating_sub(overlap);
            if i == index {
                return t;
            }
            t += c.duration_ms;
        }
        t
    }

    /// Total duration of the video track.
    pub fn duration_ms(&self) -> u64 {
        self.clip_start_ms(self.clips.len())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    #[default]
    H264,
    Hevc,
    ProRes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Resolution {
    #[serde(rename = "720p")]
    Hd720,
    #[default]
    #[serde(rename = "1080p")]
    Hd1080,
    #[serde(rename = "4k")]
    Uhd4k,
}

impl Resolution {
    pub fn short_side(self) -> u32 {
        match self {
            Self::Hd720 => 720,
            Self::Hd1080 => 1080,
            Self::Uhd4k => 2160,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Hd720 => "720p",
            Self::Hd1080 => "1080p",
            Self::Uhd4k => "4K",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSettings {
    pub aspect: AspectRatio,
    pub resolution: Resolution,
    pub fps: u32,
    pub codec: VideoCodec,
    /// 0.0 (smallest) ..= 1.0 (best).
    pub quality: f32,
    /// Prefer hardware encoders (VideoToolbox on macOS) when available.
    pub hardware_acceleration: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            aspect: AspectRatio::default(),
            resolution: Resolution::default(),
            fps: 30,
            codec: VideoCodec::default(),
            quality: 0.75,
            hardware_acceleration: true,
        }
    }
}

impl ExportSettings {
    pub fn dimensions(&self) -> (u32, u32) {
        self.aspect.dimensions(self.resolution.short_side())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub settings: ProjectSettings,
    /// The media bin.
    #[serde(default)]
    pub assets: Vec<MediaAsset>,
    #[serde(default)]
    pub timeline: Timeline,
    /// The natural-language brief the user gave the AI director.
    #[serde(default)]
    pub brief: String,
}

impl Project {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            format_version: PROJECT_FORMAT_VERSION,
            id: crate::new_id(),
            name: name.into(),
            settings: ProjectSettings::default(),
            assets: Vec::new(),
            timeline: Timeline::default(),
            brief: String::new(),
        }
    }

    pub fn asset(&self, id: &str) -> Option<&MediaAsset> {
        self.assets.iter().find(|a| a.id == id)
    }

    /// Adds an asset to the media bin (deduplicated by path) and returns its id.
    pub fn add_asset(&mut self, asset: MediaAsset) -> String {
        if let Some(existing) = self.assets.iter().find(|a| a.path == asset.path) {
            return existing.id.clone();
        }
        let id = asset.id.clone();
        self.assets.push(asset);
        id
    }

    pub fn load(path: &Path) -> crate::Result<Self> {
        let project: Project = serde_json::from_slice(&std::fs::read(path)?)?;
        if project.format_version > PROJECT_FORMAT_VERSION {
            return Err(crate::Error::Unsupported(format!(
                "project format v{} is newer than this build (v{})",
                project.format_version, PROJECT_FORMAT_VERSION
            )));
        }
        Ok(project)
    }

    /// Atomically writes the project as pretty JSON.
    pub fn save(&self, path: &Path) -> crate::Result<()> {
        let tmp = path.with_extension("premiere.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MediaKind, SourceRef};

    fn asset(name: &str) -> MediaAsset {
        MediaAsset {
            id: crate::new_id(),
            name: name.into(),
            kind: MediaKind::Image,
            path: format!("/tmp/{name}").into(),
            source: SourceRef::local(),
            duration_ms: None,
            width: None,
            height: None,
            has_alpha: false,
            tags: vec![],
            thumbnail: None,
        }
    }

    #[test]
    fn timeline_duration_with_transitions() {
        let (a, b) = (asset("a.jpg"), asset("b.jpg"));
        let mut tl = Timeline::default();
        tl.clips.push(Clip::new(&a, 3000));
        let mut c = Clip::new(&b, 3000);
        c.transition_in = Some(Transition::crossfade(500));
        tl.clips.push(c);
        assert_eq!(tl.clip_start_ms(0), 0);
        assert_eq!(tl.clip_start_ms(1), 2500);
        assert_eq!(tl.duration_ms(), 5500);
    }

    #[test]
    fn save_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::new("Project Alpha");
        let a = asset("a.jpg");
        p.timeline.clips.push(Clip::new(&a, 2000));
        p.add_asset(a);
        let path = dir.path().join("alpha.premiere");
        p.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap(), p);
    }

    #[test]
    fn aspect_dimensions() {
        assert_eq!(AspectRatio::Landscape16x9.dimensions(1080), (1920, 1080));
        assert_eq!(AspectRatio::Portrait9x16.dimensions(1080), (1080, 1920));
        assert_eq!(AspectRatio::Portrait4x5.dimensions(1080), (1080, 1350));
    }
}
