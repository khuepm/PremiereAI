//! FFI-friendly mirrors of the core model types.
//!
//! Only what native UIs need to render lists and inspectors is mirrored;
//! richer data (motion keyframes, filters) travels as JSON strings.

use premiere_core::{AspectRatio, AudioClip, Clip, ClipRole, MediaAsset, MediaKind, TransitionKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMediaKind {
    Image,
    Video,
    Audio,
}

impl From<MediaKind> for FfiMediaKind {
    fn from(k: MediaKind) -> Self {
        match k {
            MediaKind::Image => Self::Image,
            MediaKind::Video => Self::Video,
            MediaKind::Audio => Self::Audio,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAspectRatio {
    Landscape16x9,
    Portrait9x16,
    Square,
    Portrait4x5,
}

impl From<AspectRatio> for FfiAspectRatio {
    fn from(a: AspectRatio) -> Self {
        match a {
            AspectRatio::Landscape16x9 => Self::Landscape16x9,
            AspectRatio::Portrait9x16 => Self::Portrait9x16,
            AspectRatio::Square => Self::Square,
            AspectRatio::Portrait4x5 => Self::Portrait4x5,
        }
    }
}

impl From<FfiAspectRatio> for AspectRatio {
    fn from(a: FfiAspectRatio) -> Self {
        match a {
            FfiAspectRatio::Landscape16x9 => Self::Landscape16x9,
            FfiAspectRatio::Portrait9x16 => Self::Portrait9x16,
            FfiAspectRatio::Square => Self::Square,
            FfiAspectRatio::Portrait4x5 => Self::Portrait4x5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransitionKind {
    Cut,
    Crossfade,
    DipToBlack,
    SlideLeft,
    SlideRight,
    SlideUp,
    ZoomIn,
    WipeRight,
}

impl From<TransitionKind> for FfiTransitionKind {
    fn from(k: TransitionKind) -> Self {
        match k {
            TransitionKind::Cut => Self::Cut,
            TransitionKind::Crossfade => Self::Crossfade,
            TransitionKind::DipToBlack => Self::DipToBlack,
            TransitionKind::SlideLeft => Self::SlideLeft,
            TransitionKind::SlideRight => Self::SlideRight,
            TransitionKind::SlideUp => Self::SlideUp,
            TransitionKind::ZoomIn => Self::ZoomIn,
            TransitionKind::WipeRight => Self::WipeRight,
        }
    }
}

impl From<FfiTransitionKind> for TransitionKind {
    fn from(k: FfiTransitionKind) -> Self {
        match k {
            FfiTransitionKind::Cut => Self::Cut,
            FfiTransitionKind::Crossfade => Self::Crossfade,
            FfiTransitionKind::DipToBlack => Self::DipToBlack,
            FfiTransitionKind::SlideLeft => Self::SlideLeft,
            FfiTransitionKind::SlideRight => Self::SlideRight,
            FfiTransitionKind::SlideUp => Self::SlideUp,
            FfiTransitionKind::ZoomIn => Self::ZoomIn,
            FfiTransitionKind::WipeRight => Self::WipeRight,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiClipRole {
    Scene,
    Face,
    Aerial,
    CloseUp,
    Title,
    AiGenerated,
}

impl From<ClipRole> for FfiClipRole {
    fn from(r: ClipRole) -> Self {
        match r {
            ClipRole::Scene => Self::Scene,
            ClipRole::Face => Self::Face,
            ClipRole::Aerial => Self::Aerial,
            ClipRole::CloseUp => Self::CloseUp,
            ClipRole::Title => Self::Title,
            ClipRole::AiGenerated => Self::AiGenerated,
        }
    }
}

impl From<FfiClipRole> for ClipRole {
    fn from(r: FfiClipRole) -> Self {
        match r {
            FfiClipRole::Scene => Self::Scene,
            FfiClipRole::Face => Self::Face,
            FfiClipRole::Aerial => Self::Aerial,
            FfiClipRole::CloseUp => Self::CloseUp,
            FfiClipRole::Title => Self::Title,
            FfiClipRole::AiGenerated => Self::AiGenerated,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiAsset {
    pub id: String,
    pub name: String,
    pub kind: FfiMediaKind,
    pub path: String,
    pub duration_ms: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_alpha: bool,
    pub tags: Vec<String>,
    pub thumbnail: Option<String>,
}

impl From<&MediaAsset> for FfiAsset {
    fn from(a: &MediaAsset) -> Self {
        Self {
            id: a.id.clone(),
            name: a.name.clone(),
            kind: a.kind.into(),
            path: a.path.to_string_lossy().into_owned(),
            duration_ms: a.duration_ms,
            width: a.width,
            height: a.height,
            has_alpha: a.has_alpha,
            tags: a.tags.clone(),
            thumbnail: a.thumbnail.as_ref().map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

/// Metadata the platform read from a video / audio file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct FfiMediaInfo {
    pub duration_ms: Option<u64>,
    /// Display size (rotation already applied).
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl FfiMediaInfo {
    pub(crate) fn apply(&self, asset: &mut MediaAsset) {
        asset.duration_ms = self.duration_ms.or(asset.duration_ms);
        asset.width = self.width.filter(|w| *w > 0).or(asset.width);
        asset.height = self.height.filter(|h| *h > 0).or(asset.height);
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiClip {
    pub id: String,
    pub asset_id: String,
    pub label: String,
    pub role: FfiClipRole,
    pub duration_ms: u64,
    pub source_in_ms: u64,
    /// Start on the timeline, accounting for transition overlaps.
    pub start_ms: u64,
    pub transition_kind: Option<FfiTransitionKind>,
    pub transition_duration_ms: u64,
    /// Name of the clip's motion preset, when it has one.
    pub motion_name: Option<String>,
    /// Filter types in order (`color_grade`, `vignette`, ...).
    pub filter_names: Vec<String>,
    /// Number of overlay layers (e.g. AI generated graphics).
    pub overlay_count: u32,
}

impl FfiClip {
    pub(crate) fn from_clip(c: &Clip, start_ms: u64) -> Self {
        Self {
            id: c.id.clone(),
            asset_id: c.asset_id.clone(),
            label: c.label.clone(),
            role: c.role.into(),
            duration_ms: c.duration_ms,
            source_in_ms: c.source_in_ms,
            start_ms,
            transition_kind: c.transition_in.map(|t| t.kind.into()),
            transition_duration_ms: c.transition_in.map(|t| t.duration_ms).unwrap_or(0),
            motion_name: c.motion.name.clone(),
            filter_names: c
                .filters
                .iter()
                .filter_map(|f| {
                    serde_json::to_value(f)
                        .ok()
                        .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_string))
                })
                .collect(),
            overlay_count: c.overlays.len() as u32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiAudioClip {
    pub id: String,
    pub asset_id: String,
    pub start_ms: u64,
    pub source_in_ms: u64,
    pub duration_ms: Option<u64>,
    pub volume: f32,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
    pub looped: bool,
}

impl From<&AudioClip> for FfiAudioClip {
    fn from(a: &AudioClip) -> Self {
        Self {
            id: a.id.clone(),
            asset_id: a.asset_id.clone(),
            start_ms: a.start_ms,
            source_in_ms: a.source_in_ms,
            duration_ms: a.duration_ms,
            volume: a.volume,
            fade_in_ms: a.fade_in_ms,
            fade_out_ms: a.fade_out_ms,
            looped: a.looped,
        }
    }
}
