//! Pure Smart Timeline logic used by the editor screen: time <-> pixel
//! mapping, hit testing, split / reorder / delete and an undo history of
//! [`Timeline`] snapshots. No GPUI types here so it is unit-testable.

use premiere_core::{Clip, MotionSpec, Timeline, Track, TransitionKind};

/// Minimum on-screen duration a clip can be trimmed / split to.
pub const MIN_CLIP_MS: u64 = 250;
/// Default on-screen duration of a still image added to the timeline.
pub const IMAGE_CLIP_MS: u64 = 3000;
/// Zoom range of the timeline in pixels per second.
pub const ZOOM_MIN: f32 = 10.0;
pub const ZOOM_MAX: f32 = 400.0;

/// Milliseconds to pixels at `zoom` pixels per second.
pub fn ms_to_px(ms: u64, zoom: f32) -> f32 {
    ms as f32 / 1000.0 * zoom
}

/// Pixels to milliseconds at `zoom` pixels per second (negative clamps to 0).
pub fn px_to_ms(px: f32, zoom: f32) -> u64 {
    if px <= 0.0 || zoom <= 0.0 {
        return 0;
    }
    (px / zoom * 1000.0).round() as u64
}

pub fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(ZOOM_MIN, ZOOM_MAX)
    } else {
        ZOOM_MIN
    }
}

/// Zoom slider position (`0..=1`, logarithmic) for a zoom level.
pub fn zoom_to_fraction(zoom: f32) -> f32 {
    let z = clamp_zoom(zoom);
    (z.ln() - ZOOM_MIN.ln()) / (ZOOM_MAX.ln() - ZOOM_MIN.ln())
}

/// Zoom level for a slider position (`0..=1`, logarithmic).
pub fn fraction_to_zoom(fraction: f32) -> f32 {
    let f = fraction.clamp(0.0, 1.0);
    clamp_zoom((ZOOM_MIN.ln() + f * (ZOOM_MAX.ln() - ZOOM_MIN.ln())).exp())
}

/// Index of the clip playing at `ms` (the later clip wins inside a transition).
pub fn clip_index_at(tl: &Timeline, ms: u64) -> Option<usize> {
    (0..tl.clips.len()).rev().find(|&i| {
        let start = tl.clip_start_ms(i);
        ms >= start && ms < start + tl.clips[i].duration_ms
    })
}

/// Index of the clip with `id`.
pub fn index_of(tl: &Timeline, id: &str) -> Option<usize> {
    tl.clips.iter().position(|c| c.id == id)
}

/// Splits the clip under `ms` in two. Returns the id of the new (right) clip,
/// or `None` when there is no clip there or a half would be too short.
pub fn split_at(tl: &mut Timeline, ms: u64) -> Option<String> {
    let index = clip_index_at(tl, ms)?;
    let start = tl.clip_start_ms(index);
    let left_ms = ms - start;
    let clip = &tl.clips[index];
    if left_ms < MIN_CLIP_MS || clip.duration_ms.saturating_sub(left_ms) < MIN_CLIP_MS {
        return None;
    }
    let mut right: Clip = clip.clone();
    right.id = premiere_core::new_id();
    right.duration_ms = clip.duration_ms - left_ms;
    right.source_in_ms = clip.source_in_ms + left_ms;
    right.transition_in = None;
    let id = right.id.clone();
    tl.clips[index].duration_ms = left_ms;
    tl.clips.insert(index + 1, right);
    Some(id)
}

/// Moves the clip at `from` so it ends up at index `to` (clamped).
/// Returns false when nothing changed.
pub fn move_clip(tl: &mut Timeline, from: usize, to: usize) -> bool {
    if from >= tl.clips.len() {
        return false;
    }
    let to = to.min(tl.clips.len() - 1);
    if from == to {
        return false;
    }
    let clip = tl.clips.remove(from);
    tl.clips.insert(to, clip);
    true
}

/// Removes the clip with `id`; returns the removed clip.
pub fn remove_clip(tl: &mut Timeline, id: &str) -> Option<Clip> {
    let index = index_of(tl, id)?;
    let clip = tl.clips.remove(index);
    // The new first clip cannot transition from nothing.
    if index == 0
        && let Some(first) = tl.clips.first_mut()
    {
        first.transition_in = None;
    }
    Some(clip)
}

/// Target index when the clip at `from` is dropped with its centre at
/// `center_ms` on the timeline.
pub fn drop_index(tl: &Timeline, from: usize, center_ms: u64) -> usize {
    let mut target = 0;
    for i in 0..tl.clips.len() {
        if i == from {
            continue;
        }
        let mid = tl.clip_start_ms(i) + tl.clips[i].duration_ms / 2;
        if center_ms > mid {
            target += 1;
        }
    }
    target.min(tl.clips.len().saturating_sub(1))
}

/// Simple undo / redo stack of timeline snapshots.
#[derive(Debug, Default, Clone)]
pub struct History {
    undo: Vec<Timeline>,
    redo: Vec<Timeline>,
}

impl History {
    const LIMIT: usize = 100;

    /// Records `before` (the state prior to an edit) and clears redo.
    pub fn record(&mut self, before: Timeline) {
        if self.undo.last() == Some(&before) {
            return;
        }
        self.undo.push(before);
        if self.undo.len() > Self::LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Returns the timeline to restore, given the current one.
    pub fn undo(&mut self, current: &Timeline) -> Option<Timeline> {
        let prev = self.undo.pop()?;
        self.redo.push(current.clone());
        Some(prev)
    }

    pub fn redo(&mut self, current: &Timeline) -> Option<Timeline> {
        let next = self.redo.pop()?;
        self.undo.push(current.clone());
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

/// Motion presets offered by the clip inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPreset {
    None,
    KenBurnsIn,
    KenBurnsOut,
    PanLeft,
    PanRight,
}

impl MotionPreset {
    pub const ALL: [MotionPreset; 5] = [Self::None, Self::KenBurnsIn, Self::KenBurnsOut, Self::PanLeft, Self::PanRight];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::KenBurnsIn => "Ken Burns in",
            Self::KenBurnsOut => "Ken Burns out",
            Self::PanLeft => "Pan left",
            Self::PanRight => "Pan right",
        }
    }

    fn name(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::KenBurnsIn => Some("ken_burns_in"),
            Self::KenBurnsOut => Some("ken_burns_out"),
            Self::PanLeft => Some("pan_left"),
            Self::PanRight => Some("pan_right"),
        }
    }

    pub fn spec(self) -> MotionSpec {
        let mut spec = match self {
            Self::None => return MotionSpec::default(),
            Self::KenBurnsIn => MotionSpec::ken_burns(1.0, 1.2, 0.06, 0.0),
            Self::KenBurnsOut => MotionSpec::ken_burns(1.2, 1.0, -0.06, 0.0),
            Self::PanLeft | Self::PanRight => {
                let dx = if self == Self::PanLeft { -0.06 } else { 0.06 };
                MotionSpec {
                    scale: Track::constant(1.15),
                    translate_x: Track::ramp(-dx, dx, premiere_core::Easing::EaseInOut),
                    ..Default::default()
                }
            }
        };
        spec.name = self.name().map(str::to_string);
        spec
    }

    /// Recognises a preset; `None` for custom (e.g. AI generated) motion.
    pub fn detect(spec: &MotionSpec) -> Option<Self> {
        if *spec == MotionSpec::default() {
            return Some(Self::None);
        }
        Self::ALL
            .into_iter()
            .find(|p| p.name().is_some() && p.name() == spec.name.as_deref())
    }
}

pub fn transition_label(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Cut => "Cut",
        TransitionKind::Crossfade => "Crossfade",
        TransitionKind::DipToBlack => "Dip to black",
        TransitionKind::SlideLeft => "Slide left",
        TransitionKind::SlideRight => "Slide right",
        TransitionKind::SlideUp => "Slide up",
        TransitionKind::ZoomIn => "Zoom in",
        TransitionKind::WipeRight => "Wipe right",
    }
}

pub const TRANSITIONS: [TransitionKind; 8] = [
    TransitionKind::Cut,
    TransitionKind::Crossfade,
    TransitionKind::DipToBlack,
    TransitionKind::SlideLeft,
    TransitionKind::SlideRight,
    TransitionKind::SlideUp,
    TransitionKind::ZoomIn,
    TransitionKind::WipeRight,
];

/// Default length of a transition picked in the inspector.
pub fn default_transition_ms(kind: TransitionKind) -> u64 {
    if kind == TransitionKind::Cut { 0 } else { 500 }
}

/// Formats milliseconds as `m:ss` (media bin badges).
pub fn format_short(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Formats milliseconds as `s.s s` (inspector duration).
pub fn format_seconds(ms: u64) -> String {
    format!("{:.1}s", ms as f64 / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use premiere_core::{MediaAsset, Transition};

    fn timeline(durations: &[u64]) -> Timeline {
        let asset = MediaAsset::from_path("/tmp/a.jpg").unwrap();
        Timeline {
            clips: durations
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let mut c = Clip::new(&asset, *d);
                    c.label = format!("c{i}");
                    c
                })
                .collect(),
            music: vec![],
        }
    }

    fn labels(tl: &Timeline) -> Vec<&str> {
        tl.clips.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn time_pixel_mapping_roundtrips() {
        assert_eq!(ms_to_px(1500, 60.0), 90.0);
        assert_eq!(px_to_ms(90.0, 60.0), 1500);
        assert_eq!(px_to_ms(-5.0, 60.0), 0);
        assert_eq!(px_to_ms(10.0, 0.0), 0);
        for ms in [0, 1, 999, 12_345, 600_000] {
            assert!(px_to_ms(ms_to_px(ms, 37.0), 37.0).abs_diff(ms) <= 1);
        }
    }

    #[test]
    fn zoom_slider_mapping() {
        assert!((zoom_to_fraction(ZOOM_MIN)).abs() < 1e-6);
        assert!((zoom_to_fraction(ZOOM_MAX) - 1.0).abs() < 1e-6);
        assert!((fraction_to_zoom(zoom_to_fraction(60.0)) - 60.0).abs() < 1e-3);
        assert_eq!(fraction_to_zoom(2.0), ZOOM_MAX);
        assert_eq!(clamp_zoom(f32::NAN), ZOOM_MIN);
    }

    #[test]
    fn hit_testing() {
        let tl = timeline(&[1000, 2000]);
        assert_eq!(clip_index_at(&tl, 0), Some(0));
        assert_eq!(clip_index_at(&tl, 999), Some(0));
        assert_eq!(clip_index_at(&tl, 1000), Some(1));
        assert_eq!(clip_index_at(&tl, 3000), None);
    }

    #[test]
    fn split_clip_at_playhead() {
        let mut tl = timeline(&[1000, 3000]);
        tl.clips[1].transition_in = Some(Transition::crossfade(200));
        // second clip starts at 800 because of the transition overlap
        let id = split_at(&mut tl, 1800).unwrap();
        assert_eq!(tl.clips.len(), 3);
        assert_eq!(tl.clips[1].duration_ms, 1000);
        assert_eq!(tl.clips[2].duration_ms, 2000);
        assert_eq!(tl.clips[2].source_in_ms, 1000);
        assert_eq!(tl.clips[2].id, id);
        assert!(tl.clips[2].transition_in.is_none());
        assert!(tl.clips[1].transition_in.is_some());
        assert_eq!(tl.duration_ms(), 3800);
        // too close to an edge / outside the timeline
        assert!(split_at(&mut tl, 10).is_none());
        assert!(split_at(&mut tl, 99_000).is_none());
    }

    #[test]
    fn reorder_and_drop_index() {
        let mut tl = timeline(&[1000, 1000, 1000]);
        assert!(move_clip(&mut tl, 0, 2));
        assert_eq!(labels(&tl), ["c1", "c2", "c0"]);
        assert!(!move_clip(&mut tl, 1, 1));
        assert!(!move_clip(&mut tl, 7, 0));
        assert!(!move_clip(&mut tl, 2, 99)); // already last
        assert!(move_clip(&mut tl, 0, 99));
        assert_eq!(labels(&tl), ["c2", "c0", "c1"]);
        let tl = timeline(&[1000, 1000, 1000]);
        assert_eq!(drop_index(&tl, 0, 100), 0);
        assert_eq!(drop_index(&tl, 0, 1600), 1);
        assert_eq!(drop_index(&tl, 0, 2600), 2);
        assert_eq!(drop_index(&tl, 2, 0), 0);
    }

    #[test]
    fn remove_clears_leading_transition() {
        let mut tl = timeline(&[1000, 1000]);
        tl.clips[1].transition_in = Some(Transition::crossfade(200));
        let id = tl.clips[0].id.clone();
        assert!(remove_clip(&mut tl, &id).is_some());
        assert!(tl.clips[0].transition_in.is_none());
        assert!(remove_clip(&mut tl, "missing").is_none());
    }

    #[test]
    fn undo_redo_history() {
        let mut h = History::default();
        let a = timeline(&[1000]);
        let b = timeline(&[1000, 2000]);
        let c = timeline(&[3000]);
        assert!(!h.can_undo());
        h.record(a.clone());
        h.record(b.clone());
        // current is c
        assert_eq!(h.undo(&c), Some(b.clone()));
        assert_eq!(h.undo(&b), Some(a.clone()));
        assert_eq!(h.undo(&a), None);
        assert!(h.can_redo());
        assert_eq!(h.redo(&a), Some(b.clone()));
        assert_eq!(h.redo(&b), Some(c.clone()));
        // a new edit clears redo
        h.undo(&c);
        h.record(b.clone());
        assert!(!h.can_redo());
    }

    #[test]
    fn motion_presets_roundtrip() {
        for p in MotionPreset::ALL {
            assert_eq!(MotionPreset::detect(&p.spec()), Some(p));
        }
        assert_eq!(MotionPreset::detect(&MotionSpec::ken_burns(1.0, 1.3, 0.0, 0.0)), None);
    }

    #[test]
    fn formatting() {
        assert_eq!(format_short(165_000), "2:45");
        assert_eq!(format_seconds(2500), "2.5s");
    }
}
