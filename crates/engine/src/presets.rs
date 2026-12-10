//! Motion presets for still images.
//!
//! Every preset keeps the frame covered for its whole duration (scale is
//! always large enough for the pan / rotation it does), whatever the source
//! and output aspect ratios — see the `presets_keep_frame_covered` test.

use premiere_core::{Easing, Keyframe, MotionSpec, Track};

fn named(name: &str, m: MotionSpec) -> MotionSpec {
    MotionSpec {
        name: Some(name.into()),
        ..m
    }
}

fn keys(points: &[(f32, f32)], easing: Easing) -> Track {
    Track(
        points
            .iter()
            .enumerate()
            .map(|(i, &(t, value))| Keyframe {
                t,
                value,
                easing: if i == 0 { Easing::Linear } else { easing },
            })
            .collect(),
    )
}

/// Slow zoom in with a gentle diagonal pan.
pub fn ken_burns_in() -> MotionSpec {
    named(
        "ken_burns_in",
        MotionSpec {
            scale: Track::ramp(1.05, 1.3, Easing::EaseInOut),
            translate_x: Track::ramp(-0.02, 0.02, Easing::EaseInOut),
            translate_y: Track::ramp(0.015, -0.015, Easing::EaseInOut),
            ..Default::default()
        },
    )
}

/// Slow zoom out with a gentle diagonal pan.
pub fn ken_burns_out() -> MotionSpec {
    named(
        "ken_burns_out",
        MotionSpec {
            scale: Track::ramp(1.3, 1.05, Easing::EaseInOut),
            translate_x: Track::ramp(0.02, -0.02, Easing::EaseInOut),
            translate_y: Track::ramp(-0.015, 0.015, Easing::EaseInOut),
            ..Default::default()
        },
    )
}

/// The image travels right to left, revealing its right-hand side.
pub fn pan_left() -> MotionSpec {
    named(
        "pan_left",
        MotionSpec {
            scale: Track::constant(1.22),
            translate_x: Track::ramp(0.09, -0.09, Easing::EaseInOut),
            ..Default::default()
        },
    )
}

/// The image travels left to right.
pub fn pan_right() -> MotionSpec {
    named(
        "pan_right",
        MotionSpec {
            scale: Track::constant(1.22),
            translate_x: Track::ramp(-0.09, 0.09, Easing::EaseInOut),
            ..Default::default()
        },
    )
}

/// Faster, centred zoom that accelerates (good for an energetic beat).
pub fn push_in() -> MotionSpec {
    named(
        "push_in",
        MotionSpec {
            scale: Track::ramp(1.0, 1.35, Easing::EaseIn),
            ..Default::default()
        },
    )
}

/// Barely-there linear drift for calm moments.
pub fn drift() -> MotionSpec {
    named(
        "drift",
        MotionSpec {
            scale: Track::constant(1.12),
            translate_x: Track::ramp(0.03, -0.03, Easing::Linear),
            translate_y: Track::ramp(-0.02, 0.02, Easing::Linear),
            ..Default::default()
        },
    )
}

/// Floating, slightly rotating "2.5D" feel.
pub fn parallax_float() -> MotionSpec {
    named(
        "parallax_float",
        MotionSpec {
            scale: Track::ramp(1.16, 1.22, Easing::EaseInOut),
            translate_y: keys(&[(0.0, 0.025), (0.5, -0.025), (1.0, 0.02)], Easing::EaseInOut),
            translate_x: Track::ramp(-0.015, 0.015, Easing::EaseInOut),
            rotation: keys(&[(0.0, -0.8), (0.5, 0.4), (1.0, 0.8)], Easing::EaseInOut),
            ..Default::default()
        },
    )
}

/// Breathing zoom pulses (two per clip) — pair with beat-synced cuts.
pub fn pulse() -> MotionSpec {
    named(
        "pulse",
        MotionSpec {
            scale: keys(
                &[(0.0, 1.06), (0.25, 1.14), (0.5, 1.06), (0.75, 1.14), (1.0, 1.06)],
                Easing::EaseInOut,
            ),
            ..Default::default()
        },
    )
}

/// All presets with their names.
pub fn all() -> Vec<(&'static str, MotionSpec)> {
    vec![
        ("ken_burns_in", ken_burns_in()),
        ("ken_burns_out", ken_burns_out()),
        ("pan_left", pan_left()),
        ("pan_right", pan_right()),
        ("push_in", push_in()),
        ("drift", drift()),
        ("parallax_float", parallax_float()),
        ("pulse", pulse()),
    ]
}

/// Looks a preset up by name.
pub fn by_name(name: &str) -> Option<MotionSpec> {
    all().into_iter().find(|(n, _)| *n == name).map(|(_, m)| m)
}

/// A varied motion for the `index`-th clip of a slideshow: consecutive
/// clips never repeat and zoom directions alternate.
pub fn auto_motion(index: usize) -> MotionSpec {
    const ORDER: [fn() -> MotionSpec; 8] = [
        ken_burns_in,
        pan_left,
        ken_burns_out,
        parallax_float,
        push_in,
        pan_right,
        drift,
        pulse,
    ];
    ORDER[index % ORDER.len()]()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::raster::{covers_frame, layer_affine};

    #[test]
    fn presets_keep_frame_covered() {
        // Outputs 16:9, 9:16, 1:1 against landscape and portrait sources.
        let outputs = [(1920, 1080), (1080, 1920), (1080, 1080)];
        let sources = [(4000, 3000), (3000, 4000), (1920, 1080)];
        for (name, m) in all() {
            assert_eq!(m.name.as_deref(), Some(name));
            for &(dw, dh) in &outputs {
                for &(sw, sh) in &sources {
                    for i in 0..=40 {
                        let t = i as f32 / 40.0;
                        let tf = m.sample(t);
                        let a = layer_affine(&tf, sw, sh, dw, dh).unwrap();
                        assert!(
                            covers_frame(&a, sw, sh, dw, dh),
                            "{name} uncovered at t={t} {sw}x{sh} -> {dw}x{dh}: {tf:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn auto_motion_varies() {
        for i in 0..20 {
            assert_ne!(auto_motion(i).name, auto_motion(i + 1).name);
        }
        assert!(by_name("drift").is_some() && by_name("nope").is_none());
        let s = push_in().sample(1.0).scale;
        assert!((s - 1.35).abs() < 1e-6);
    }
}
