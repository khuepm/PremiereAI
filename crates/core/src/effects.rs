//! Declarative description of motion, filters and transitions.
//!
//! These types are plain data: the engine interprets them when rendering,
//! and LLMs generate them as JSON (see `premiere-ai`). Keep them stable,
//! additive and self-describing.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    #[default]
    EaseInOut,
}

impl Easing {
    /// Maps linear progress `t` in `0..=1` to eased progress.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::EaseIn => t * t * t,
            Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
            Easing::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
        }
    }
}

/// A keyframe on a normalized clip timeline (`t` in `0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub t: f32,
    pub value: f32,
    /// Easing used to reach this keyframe from the previous one.
    #[serde(default)]
    pub easing: Easing,
}

/// An animated scalar. An empty track means "use the default value".
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Track(pub Vec<Keyframe>);

impl Track {
    pub fn constant(value: f32) -> Self {
        Self(vec![Keyframe {
            t: 0.0,
            value,
            easing: Easing::Linear,
        }])
    }
    pub fn ramp(from: f32, to: f32, easing: Easing) -> Self {
        Self(vec![
            Keyframe {
                t: 0.0,
                value: from,
                easing: Easing::Linear,
            },
            Keyframe { t: 1.0, value: to, easing },
        ])
    }
    /// Samples the track at normalized time `t`, returning `default` when empty.
    pub fn sample(&self, t: f32, default: f32) -> f32 {
        let k = &self.0;
        match k.len() {
            0 => default,
            1 => k[0].value,
            _ => {
                if t <= k[0].t {
                    return k[0].value;
                }
                for w in k.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    if t <= b.t {
                        let span = (b.t - a.t).max(f32::EPSILON);
                        let p = b.easing.apply((t - a.t) / span);
                        return a.value + (b.value - a.value) * p;
                    }
                }
                k[k.len() - 1].value
            }
        }
    }
}

/// Animated 2D transform + opacity for an image or video layer.
///
/// Coordinate conventions (resolution independent):
/// * `scale`: 1.0 = the layer "covers" the output frame (aspect-fill).
/// * `translate_x` / `translate_y`: offset of the layer centre as a fraction
///   of the output width / height (0.0 = centred, 0.5 = half a frame right/down).
/// * `rotation`: degrees, clockwise.
/// * `opacity`: 0.0..=1.0.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MotionSpec {
    /// Optional human readable name ("slow push in", "parallax drift").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub scale: Track,
    #[serde(default)]
    pub translate_x: Track,
    #[serde(default)]
    pub translate_y: Track,
    #[serde(default)]
    pub rotation: Track,
    #[serde(default)]
    pub opacity: Track,
}

/// A sampled [`MotionSpec`] at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform2D {
    pub scale: f32,
    pub translate_x: f32,
    pub translate_y: f32,
    pub rotation: f32,
    pub opacity: f32,
}

impl MotionSpec {
    pub fn sample(&self, t: f32) -> Transform2D {
        Transform2D {
            scale: self.scale.sample(t, 1.0),
            translate_x: self.translate_x.sample(t, 0.0),
            translate_y: self.translate_y.sample(t, 0.0),
            rotation: self.rotation.sample(t, 0.0),
            opacity: self.opacity.sample(t, 1.0),
        }
    }

    /// Classic Ken Burns: slow zoom from `from_scale` to `to_scale` with a pan.
    pub fn ken_burns(from_scale: f32, to_scale: f32, pan_x: f32, pan_y: f32) -> Self {
        Self {
            name: Some("ken_burns".into()),
            scale: Track::ramp(from_scale, to_scale, Easing::EaseInOut),
            translate_x: Track::ramp(-pan_x / 2.0, pan_x / 2.0, Easing::EaseInOut),
            translate_y: Track::ramp(-pan_y / 2.0, pan_y / 2.0, Easing::EaseInOut),
            ..Default::default()
        }
    }
}

/// Per-clip image filters, applied in order after the transform.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Filter {
    /// `brightness`: -1..1 (0 = unchanged); `contrast`/`saturation`: 0..2 (1 = unchanged).
    ColorGrade { brightness: f32, contrast: f32, saturation: f32 },
    /// Colour temperature shift, -1 (cool) .. 1 (warm).
    Temperature { amount: f32 },
    /// Darkened corners, 0..1.
    Vignette { amount: f32 },
    /// Gaussian blur radius as a fraction of frame height (0.01 = subtle).
    Blur { radius: f32 },
    /// Film grain intensity 0..1.
    Grain { amount: f32 },
    /// Cinematic letterbox bars for the given aspect (e.g. 2.39).
    Letterbox { aspect: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Cut,
    Crossfade,
    DipToBlack,
    SlideLeft,
    SlideRight,
    SlideUp,
    ZoomIn,
    WipeRight,
}

/// Transition from the previous clip into this one. The two clips overlap
/// for `duration_ms`, shortening the total timeline by that amount.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration_ms: u64,
}

impl Transition {
    pub fn crossfade(duration_ms: u64) -> Self {
        Self {
            kind: TransitionKind::Crossfade,
            duration_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_sampling() {
        let t = Track::ramp(1.0, 2.0, Easing::Linear);
        assert_eq!(t.sample(0.0, 0.0), 1.0);
        assert!((t.sample(0.5, 0.0) - 1.5).abs() < 1e-6);
        assert_eq!(t.sample(1.0, 0.0), 2.0);
        assert_eq!(Track::default().sample(0.3, 7.0), 7.0);
    }

    #[test]
    fn motion_json_roundtrip() {
        let m = MotionSpec::ken_burns(1.0, 1.2, 0.1, 0.0);
        let s = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<MotionSpec>(&s).unwrap(), m);
        // LLM-style minimal JSON must parse.
        let m: MotionSpec = serde_json::from_str(r#"{"scale":[{"t":0,"value":1},{"t":1,"value":1.3,"easing":"ease_out"}]}"#).unwrap();
        assert!((m.sample(1.0).scale - 1.3).abs() < 1e-6);
    }
}
