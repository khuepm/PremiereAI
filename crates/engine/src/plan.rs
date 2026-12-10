//! Timeline → per-frame render plan.
//!
//! Planning is pure and cheap: it decides which clip(s) are visible at an
//! output time, samples their motion and lists the sources they need. The
//! sources are then resolved (decoded / pre-scaled, see [`crate::cache`]) in
//! timeline order and the plan is rendered by a [`crate::FrameCompositor`].

use crate::compositor::SourceImage;
use premiere_core::{Clip, Filter, MediaKind, MotionSpec, Project, Timeline, Transform2D, TransitionKind};
use std::sync::Arc;

/// A clip at a local time (milliseconds since the clip's start on the timeline).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipAt {
    pub index: usize,
    pub local_ms: f64,
}

/// What is visible at one instant of the main track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Active {
    /// Empty timeline.
    None,
    Single(ClipAt),
    /// Two clips overlap: `to` has a transition in from `from`.
    /// `progress` runs linearly from 0 (all `from`) to 1 (all `to`).
    Transition {
        from: ClipAt,
        to: ClipAt,
        kind: TransitionKind,
        progress: f32,
    },
}

/// Start times of every clip (same rules as [`Timeline::clip_start_ms`]).
pub fn clip_starts(tl: &Timeline) -> Vec<u64> {
    let mut starts = Vec::with_capacity(tl.clips.len());
    let mut t: u64 = 0;
    for (i, c) in tl.clips.iter().enumerate() {
        if i > 0 {
            t = t.saturating_sub(c.transition_in.map(|x| x.duration_ms).unwrap_or(0));
        }
        starts.push(t);
        t += c.duration_ms;
    }
    starts
}

/// Maps an output time to the visible clip(s). Times past the end show the
/// last frame of the last clip.
pub fn active_clips(tl: &Timeline, time_ms: f64) -> Active {
    active_with_starts(tl, &clip_starts(tl), time_ms)
}

pub(crate) fn active_with_starts(tl: &Timeline, starts: &[u64], time_ms: f64) -> Active {
    let n = tl.clips.len();
    if n == 0 {
        return Active::None;
    }
    let total = tl.duration_ms() as f64;
    let t = time_ms.clamp(0.0, (total - 0.001).max(0.0));
    let covering = |i: usize| {
        let s = starts[i] as f64;
        t >= s && t < s + tl.clips[i].duration_ms as f64
    };
    // The latest clip containing t, and the one before it (if it also does).
    let Some(to) = (0..n).rev().find(|&i| covering(i)) else {
        // Only reachable with zero-length clips: show the last non-empty one before t.
        let idx = (0..n).rev().find(|&i| starts[i] as f64 <= t).unwrap_or(0);
        return Active::Single(ClipAt { index: idx, local_ms: 0.0 });
    };
    let at = |i: usize| ClipAt {
        index: i,
        local_ms: t - starts[i] as f64,
    };
    let from = (0..to).rev().find(|&i| covering(i));
    match (from, tl.clips[to].transition_in) {
        (Some(from), Some(tr)) if tr.duration_ms > 0 => {
            let progress = (((t - starts[to] as f64) / tr.duration_ms as f64) as f32).clamp(0.0, 1.0);
            if tr.kind == TransitionKind::Cut {
                // A cut with an overlap switches at the middle of the overlap.
                return Active::Single(at(if progress < 0.5 { from } else { to }));
            }
            Active::Transition {
                from: at(from),
                to: at(to),
                kind: tr.kind,
                progress,
            }
        }
        _ => Active::Single(at(to)),
    }
}

/// One image layer of a clip (the clip's media or an overlay).
#[derive(Debug, Clone)]
pub struct LayerPlan {
    pub asset_index: usize,
    pub kind: MediaKind,
    /// Time into the source (video only).
    pub source_ms: Option<f64>,
    pub transform: Transform2D,
    /// Largest scale the motion reaches over the clip (used to size the
    /// pre-scaled source once per clip instead of per frame).
    pub max_scale: f32,
    /// Filled by source resolution; `None` renders nothing for the layer.
    pub source: Option<Arc<SourceImage>>,
}

/// A clip rendered as an opaque frame: background, media, overlays, filters.
#[derive(Debug, Clone)]
pub struct ClipPlan {
    pub clip_index: usize,
    pub layers: Vec<LayerPlan>,
    pub filters: Vec<Filter>,
    /// Seed for time-varying effects (film grain).
    pub seed: u64,
}

/// Everything needed to render one output frame.
#[derive(Debug, Clone)]
pub enum FramePlan {
    Background,
    Single(ClipPlan),
    Transition {
        from: ClipPlan,
        to: ClipPlan,
        kind: TransitionKind,
        progress: f32,
    },
}

/// Output frame description shared by all frames of a render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub background: [u8; 3],
}

/// Largest value of the scale track (at least 1), quantized to 1/4 steps
/// so that similar motions share pre-scaled sources.
pub fn max_scale(m: &MotionSpec) -> f32 {
    let max = m.scale.0.iter().map(|k| k.value).fold(1.0f32, f32::max);
    ((max.clamp(1.0, 4.0) * 4.0).ceil()) / 4.0
}

fn layer(project: &Project, asset_id: &str, motion: &MotionSpec, norm_t: f32, source_ms: f64) -> Option<LayerPlan> {
    let asset_index = project.assets.iter().position(|a| a.id == asset_id)?;
    let kind = project.assets[asset_index].kind;
    if kind == MediaKind::Audio {
        return None;
    }
    Some(LayerPlan {
        asset_index,
        kind,
        source_ms: (kind == MediaKind::Video).then_some(source_ms),
        transform: motion.sample(norm_t),
        max_scale: max_scale(motion),
        source: None,
    })
}

pub(crate) fn plan_clip(project: &Project, at: ClipAt) -> ClipPlan {
    let clip: &Clip = &project.timeline.clips[at.index];
    let norm_t = if clip.duration_ms > 0 {
        (at.local_ms / clip.duration_ms as f64) as f32
    } else {
        0.0
    };
    let mut layers = Vec::with_capacity(1 + clip.overlays.len());
    match layer(
        project,
        &clip.asset_id,
        &clip.motion,
        norm_t,
        clip.source_in_ms as f64 + at.local_ms,
    ) {
        Some(l) => layers.push(l),
        None => log::debug!("clip {} references a missing or audio asset {}", clip.id, clip.asset_id),
    }
    for o in &clip.overlays {
        if let Some(l) = layer(project, &o.asset_id, &o.motion, norm_t, at.local_ms) {
            layers.push(l);
        }
    }
    ClipPlan {
        clip_index: at.index,
        layers,
        filters: clip.filters.clone(),
        seed: (at.local_ms as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ at.index as u64,
    }
}

/// Plans the frame at `time_ms` (no sources resolved yet).
pub fn plan_frame(project: &Project, starts: &[u64], time_ms: f64) -> FramePlan {
    match active_with_starts(&project.timeline, starts, time_ms) {
        Active::None => FramePlan::Background,
        Active::Single(at) => FramePlan::Single(plan_clip(project, at)),
        Active::Transition { from, to, kind, progress } => FramePlan::Transition {
            from: plan_clip(project, from),
            to: plan_clip(project, to),
            kind,
            progress,
        },
    }
}

impl FramePlan {
    pub fn layers_mut(&mut self) -> impl Iterator<Item = &mut LayerPlan> {
        let (a, b): (&mut [LayerPlan], &mut [LayerPlan]) = match self {
            FramePlan::Background => (&mut [], &mut []),
            FramePlan::Single(c) => (&mut c.layers, &mut []),
            FramePlan::Transition { from, to, .. } => (&mut from.layers, &mut to.layers),
        };
        a.iter_mut().chain(b.iter_mut())
    }
}

/// Parses `#rrggbb` (or `rrggbb`, `#rgb`); invalid input yields black.
pub fn parse_hex_color(s: &str) -> [u8; 3] {
    let h = s.trim().trim_start_matches('#');
    let parse = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    match h.len() {
        6 => match (parse(0, 2), parse(2, 2), parse(4, 2)) {
            (Some(r), Some(g), Some(b)) => [r, g, b],
            _ => [0, 0, 0],
        },
        3 => match (parse(0, 1), parse(1, 1), parse(2, 1)) {
            (Some(r), Some(g), Some(b)) => [r * 17, g * 17, b * 17],
            _ => [0, 0, 0],
        },
        _ => [0, 0, 0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use premiere_core::{MediaAsset, Transition};

    fn timeline(spec: &[(u64, Option<(TransitionKind, u64)>)]) -> Timeline {
        let asset = MediaAsset::from_path("/tmp/x.jpg").unwrap();
        let mut tl = Timeline::default();
        for &(d, tr) in spec {
            let mut c = Clip::new(&asset, d);
            c.transition_in = tr.map(|(kind, duration_ms)| Transition { kind, duration_ms });
            tl.clips.push(c);
        }
        tl
    }

    #[test]
    fn maps_time_to_clips_with_overlaps() {
        let tl = timeline(&[
            (2000, None),
            (2000, Some((TransitionKind::Crossfade, 500))),
            (1000, None),
            (2000, Some((TransitionKind::Cut, 400))),
        ]);
        assert_eq!(clip_starts(&tl), vec![0, 1500, 3500, 4100]);
        assert_eq!(tl.duration_ms(), 6100);
        assert_eq!(active_clips(&tl, 0.0), Active::Single(ClipAt { index: 0, local_ms: 0.0 }));
        assert_eq!(
            active_clips(&tl, 1000.0),
            Active::Single(ClipAt {
                index: 0,
                local_ms: 1000.0
            })
        );
        match active_clips(&tl, 1750.0) {
            Active::Transition { from, to, kind, progress } => {
                assert_eq!((from.index, to.index, kind), (0, 1, TransitionKind::Crossfade));
                assert_eq!(to.local_ms, 250.0);
                assert_eq!(from.local_ms, 1750.0);
                assert!((progress - 0.5).abs() < 1e-6);
            }
            other => panic!("{other:?}"),
        }
        // Exactly at the end of the overlap the incoming clip is alone.
        assert_eq!(active_clips(&tl, 2000.0), Active::Single(ClipAt { index: 1, local_ms: 500.0 }));
        // No transition: hard switch at the boundary.
        assert_eq!(
            active_clips(&tl, 3499.0).clone(),
            Active::Single(ClipAt {
                index: 1,
                local_ms: 1999.0
            })
        );
        assert_eq!(active_clips(&tl, 3500.0), Active::Single(ClipAt { index: 2, local_ms: 0.0 }));
        // Cut with an overlap switches at its middle.
        assert!(matches!(active_clips(&tl, 4200.0), Active::Single(ClipAt { index: 2, .. })));
        assert!(matches!(active_clips(&tl, 4350.0), Active::Single(ClipAt { index: 3, .. })));
        // Past the end: last clip's last instant.
        match active_clips(&tl, 99_999.0) {
            Active::Single(c) => assert!(c.index == 3 && c.local_ms > 1999.0),
            other => panic!("{other:?}"),
        }
        assert_eq!(active_clips(&Timeline::default(), 10.0), Active::None);
    }

    #[test]
    fn colors_and_scale() {
        assert_eq!(parse_hex_color("#ff8000"), [255, 128, 0]);
        assert_eq!(parse_hex_color("#fff"), [255, 255, 255]);
        assert_eq!(parse_hex_color("nope"), [0, 0, 0]);
        assert_eq!(max_scale(&MotionSpec::ken_burns(1.0, 1.3, 0.1, 0.0)), 1.5);
        assert_eq!(max_scale(&MotionSpec::default()), 1.0);
    }
}
