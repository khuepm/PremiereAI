//! Motion generation: ask the model to animate an image (Ken Burns, push-in,
//! drift ...) and make sure whatever comes back is safe to render.

use crate::llm::{ImageInput, LlmClient, LlmRequest, complete_json};
use premiere_core::{AspectRatio, Easing, Error, Keyframe, MotionSpec, Result, Track};
use serde_json::json;
use std::path::Path;

/// Maximum keyframes kept per track.
pub const MAX_KEYFRAMES: usize = 32;
const MAX_IMAGE_SIDE: u32 = 768;

/// Documentation of the `MotionSpec` JSON format, embedded in prompts.
pub const MOTION_FORMAT_DOC: &str = r#"MotionSpec JSON format (all fields optional; an omitted or empty track means "default"):
{
  "name": "short human readable name",
  "scale":       [{"t": 0.0, "value": 1.0, "easing": "ease_in_out"}, ...],
  "translate_x": [...],
  "translate_y": [...],
  "rotation":    [...],
  "opacity":     [...]
}
Each track is a list of keyframes on the NORMALIZED clip timeline: t is 0.0 (clip start) .. 1.0 (clip end), sorted ascending.
`easing` is the easing used to reach that keyframe from the previous one: "linear" | "ease_in" | "ease_out" | "ease_in_out" (default).
Coordinate conventions (resolution independent):
- scale: 1.0 = the image exactly covers (aspect-fills) the output frame. Allowed range 0.5..3. Values below 1.0 reveal the background, so stay >= 1.0 for full-frame images.
- translate_x / translate_y: offset of the image centre as a FRACTION of the output width / height. 0 = centred, +0.1 = 10% of the frame width to the right (x) or down (y). Range -1..1.
- rotation: degrees, clockwise, range -180..180. Keep it tiny (< 3) for subtle motion.
- opacity: 0.0..1.0.
Because the image is only just larger than the frame at scale 1.0, you must zoom in enough to cover any translation: the covered translation per axis is about (scale - 1) / 2. Example: scale 1.2 allows |translate| up to 0.1.
Aim the motion at the subject: zoom toward faces / the point of interest, pan along leading lines. Prefer slow, smooth motion (scale change of 0.05..0.25 over the clip)."#;

const MOTION_EXAMPLES: &str = r#"Examples:
Slow push in on a centred subject:
{"name":"slow push in","scale":[{"t":0,"value":1.0},{"t":1,"value":1.18,"easing":"ease_in_out"}]}
Pan left to right across a wide landscape, slightly zoomed:
{"name":"pan right","scale":[{"t":0,"value":1.25}],"translate_x":[{"t":0,"value":-0.1},{"t":1,"value":0.1,"easing":"ease_in_out"}]}
Pull back reveal that drifts upward, with a gentle settle:
{"name":"pull back","scale":[{"t":0,"value":1.3},{"t":1,"value":1.05,"easing":"ease_out"}],"translate_y":[{"t":0,"value":0.08},{"t":1,"value":0.0,"easing":"ease_out"}]}
Subtle handheld feel:
{"name":"handheld","scale":[{"t":0,"value":1.1}],"rotation":[{"t":0,"value":-0.6},{"t":0.5,"value":0.5},{"t":1,"value":-0.3}]}"#;

pub fn motion_system_prompt() -> String {
    format!(
        "You are a motion designer for a video editor. You animate a still image so it feels alive when shown for a few seconds.\nReply with a single MotionSpec JSON object and nothing else.\n\n{MOTION_FORMAT_DOC}\n\n{MOTION_EXAMPLES}"
    )
}

/// JSON schema (informational) for a MotionSpec reply.
pub fn motion_schema() -> serde_json::Value {
    let track = json!({"type":"array","items":{"type":"object","required":["t","value"],"properties":{
        "t":{"type":"number"},"value":{"type":"number"},
        "easing":{"type":"string","enum":["linear","ease_in","ease_out","ease_in_out"]}}}});
    json!({"type":"object","properties":{
        "name":{"type":"string"},"scale":track,"translate_x":track,"translate_y":track,"rotation":track,"opacity":track}})
}

/// Downscales an image to at most 768px on the long side and encodes it as
/// JPEG so it can be sent to a provider cheaply (privacy: only this reduced
/// copy leaves the machine).
pub fn downscale_for_llm(path: &Path) -> Result<ImageInput> {
    let img = image::open(path).map_err(|e| Error::Unsupported(format!("cannot read image {}: {e}", path.display())))?;
    let img = if img.width().max(img.height()) > MAX_IMAGE_SIDE {
        img.resize(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let mut bytes = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 80);
    rgb.write_with_encoder(enc)
        .map_err(|e| Error::Invalid(format!("jpeg encode: {e}")))?;
    Ok(ImageInput {
        media_type: "image/jpeg".into(),
        bytes,
    })
}

/// Asks the model for a motion for `image_path` (when given the model sees the
/// downscaled image) following `instruction`, then validates and clamps it.
pub fn generate_motion(
    client: &dyn LlmClient,
    image_path: Option<&Path>,
    instruction: &str,
    duration_ms: u64,
    aspect: AspectRatio,
) -> Result<MotionSpec> {
    let mut req = LlmRequest::new(
        motion_system_prompt(),
        format!(
            "Clip duration: {:.1} seconds. Output aspect ratio: {} ({}).\nInstruction: {}\nReturn the MotionSpec JSON.",
            duration_ms as f32 / 1000.0,
            aspect.label(),
            match aspect {
                AspectRatio::Landscape16x9 => "landscape",
                AspectRatio::Portrait9x16 => "portrait",
                AspectRatio::Square => "square",
                AspectRatio::Portrait4x5 => "portrait",
            },
            if instruction.trim().is_empty() {
                "a tasteful motion that suits the picture"
            } else {
                instruction
            }
        ),
    )
    .with_schema(motion_schema())
    .with_temperature(0.7)
    .with_max_tokens(1500);
    if let Some(p) = image_path {
        match downscale_for_llm(p) {
            Ok(img) => req.images.push(img),
            Err(e) => log::warn!("motion generation continues without the image: {e}"),
        }
    }
    let spec: MotionSpec = complete_json(client, &req)?;
    Ok(sanitize_motion(spec))
}

fn clean_track(track: &Track, lo: f32, hi: f32) -> Track {
    let mut kfs: Vec<Keyframe> = track
        .0
        .iter()
        .filter(|k| k.t.is_finite() && k.value.is_finite())
        .map(|k| Keyframe {
            t: k.t.clamp(0.0, 1.0),
            value: k.value.clamp(lo, hi),
            easing: k.easing,
        })
        .collect();
    kfs.sort_by(|a, b| a.t.total_cmp(&b.t));
    // Keep the last keyframe among equal times.
    let mut out: Vec<Keyframe> = Vec::with_capacity(kfs.len());
    for k in kfs {
        match out.last_mut() {
            Some(last) if (last.t - k.t).abs() < 1e-4 => *last = k,
            _ => out.push(k),
        }
    }
    if out.len() > MAX_KEYFRAMES {
        let n = out.len();
        let keep: Vec<Keyframe> = (0..MAX_KEYFRAMES).map(|i| out[i * (n - 1) / (MAX_KEYFRAMES - 1)]).collect();
        out = keep;
    }
    Track(out)
}

/// Clamps every value of `spec` into its allowed range, sorts keyframes and
/// caps their number. Does not enforce frame coverage.
pub fn clamp_motion(spec: MotionSpec) -> MotionSpec {
    MotionSpec {
        name: spec.name.map(|n| n.chars().take(60).collect()),
        scale: clean_track(&spec.scale, 0.5, 3.0),
        translate_x: clean_track(&spec.translate_x, -1.0, 1.0),
        translate_y: clean_track(&spec.translate_y, -1.0, 1.0),
        rotation: clean_track(&spec.rotation, -180.0, 180.0),
        opacity: clean_track(&spec.opacity, 0.0, 1.0),
    }
}

/// Smallest scale at which a frame-sized layer, rotated by `rot_deg` degrees
/// and offset by (`tx`, `ty`) frame fractions, still covers the whole frame.
fn required_scale(tx: f32, ty: f32, rot_deg: f32) -> f32 {
    let (s, c) = rot_deg.to_radians().sin_cos();
    let mut need = 1.0f32;
    for (cx, cy) in [(-0.5f32, -0.5f32), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
        // Frame corner relative to the layer centre, in the layer's rotated frame.
        let (x, y) = (cx - tx, cy - ty);
        let (lx, ly) = (x * c + y * s, -x * s + y * c);
        need = need.max(2.0 * lx.abs()).max(2.0 * ly.abs());
    }
    need
}

/// Validates a (possibly LLM written) motion: clamps ranges, sorts and caps
/// keyframes, and raises `scale` wherever translation/rotation would reveal
/// the background. The cover guarantee is skipped when opacity is animated
/// below 1 (the motion is then meant for an overlay / fade).
pub fn sanitize_motion(spec: MotionSpec) -> MotionSpec {
    let mut m = clamp_motion(spec);
    let uses_opacity = m.opacity.0.iter().any(|k| k.value < 0.999);
    if uses_opacity {
        return m;
    }
    // Sample on a grid plus every keyframe time.
    let mut times: Vec<f32> = (0..=16).map(|i| i as f32 / 16.0).collect();
    for tr in [&m.scale, &m.translate_x, &m.translate_y, &m.rotation] {
        times.extend(tr.0.iter().map(|k| k.t));
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let needed: Vec<f32> = times
        .iter()
        .map(|&t| {
            let tf = m.sample(t);
            (required_scale(tf.translate_x, tf.translate_y, tf.rotation) * 1.003).min(3.0)
        })
        .collect();
    let violated = times
        .iter()
        .zip(&needed)
        .any(|(&t, &need)| m.scale.sample(t, 1.0) + 1e-4 < need);
    if !violated {
        return m;
    }
    // Rebuild the scale track densely so interpolation cannot dip below `need`.
    let mut kfs: Vec<Keyframe> = Vec::new();
    for (&t, &need) in times.iter().zip(&needed) {
        let value = m.scale.sample(t, 1.0).max(need).min(3.0);
        kfs.push(Keyframe {
            t,
            value,
            easing: Easing::Linear,
        });
    }
    if kfs.len() > MAX_KEYFRAMES {
        kfs = clean_track(&Track(kfs), 0.5, 3.0).0;
    }
    m.scale = Track(kfs);
    m
}

/// A quick Ken Burns style motion that is guaranteed to cover the frame.
pub fn covered_ken_burns(from_scale: f32, to_scale: f32, pan_x: f32, pan_y: f32) -> MotionSpec {
    sanitize_motion(MotionSpec::ken_burns(from_scale, to_scale, pan_x, pan_y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MockResponse, MockServer};
    use crate::{AnthropicClient, llm::LlmClient};

    fn kf(t: f32, value: f32) -> Keyframe {
        Keyframe {
            t,
            value,
            easing: Easing::Linear,
        }
    }

    fn assert_covers(m: &MotionSpec) {
        for i in 0..=200 {
            let t = i as f32 / 200.0;
            let s = m.sample(t);
            let need = required_scale(s.translate_x, s.translate_y, s.rotation);
            assert!(s.scale + 0.01 >= need.min(3.0), "t={t}: scale {} < needed {need}", s.scale);
        }
    }

    #[test]
    fn clamps_sorts_and_caps() {
        let m = MotionSpec {
            name: None,
            scale: Track(vec![kf(1.5, 9.0), kf(-1.0, 0.1), kf(0.5, f32::NAN)]),
            translate_x: Track(vec![kf(0.0, 4.0)]),
            translate_y: Track((0..100).map(|i| kf(i as f32 / 99.0, 0.0)).collect()),
            rotation: Track(vec![kf(0.0, 500.0)]),
            opacity: Track(vec![kf(0.0, -2.0), kf(1.0, 3.0)]),
        };
        let c = clamp_motion(m);
        assert_eq!(c.scale.0.len(), 2);
        assert_eq!(c.scale.0[0], kf(0.0, 0.5));
        assert_eq!(c.scale.0[1], kf(1.0, 3.0));
        assert_eq!(c.translate_x.0[0].value, 1.0);
        assert_eq!(c.translate_y.0.len(), MAX_KEYFRAMES);
        assert_eq!(c.translate_y.0[0].t, 0.0);
        assert_eq!(c.translate_y.0.last().unwrap().t, 1.0);
        assert_eq!(c.rotation.0[0].value, 180.0);
        assert_eq!(c.opacity.0[0].value, 0.0);
        assert_eq!(c.opacity.0[1].value, 1.0);
    }

    #[test]
    fn raises_scale_to_cover_frame() {
        // Pan of 0.3 at scale 1.0 would reveal the background.
        let m = sanitize_motion(MotionSpec {
            translate_x: Track::ramp(-0.15, 0.15, Easing::EaseInOut),
            rotation: Track::ramp(-4.0, 4.0, Easing::Linear),
            ..Default::default()
        });
        assert_covers(&m);
        assert!(m.sample(0.0).scale >= 1.3);
        // Already safe motions are left untouched.
        let ok = MotionSpec::ken_burns(1.2, 1.3, 0.1, 0.0);
        assert_eq!(sanitize_motion(ok.clone()), ok);
        assert_covers(&covered_ken_burns(1.0, 1.0, 0.4, 0.4));
    }

    #[test]
    fn opacity_use_skips_cover() {
        let m = sanitize_motion(MotionSpec {
            translate_x: Track::ramp(-0.4, 0.4, Easing::Linear),
            opacity: Track::ramp(0.0, 1.0, Easing::Linear),
            ..Default::default()
        });
        assert!(m.scale.0.is_empty());
    }

    #[test]
    fn generate_motion_sends_downscaled_jpeg_and_sanitizes() {
        let dir = tempfile::tempdir().unwrap();
        let img_path = dir.path().join("big.png");
        image::RgbaImage::from_pixel(2000, 1000, image::Rgba([10, 120, 200, 255]))
            .save(&img_path)
            .unwrap();
        let reply = r#"{"name":"pan","translate_x":[{"t":1,"value":0.3},{"t":0,"value":-0.3}]}"#;
        let srv = MockServer::start(move |_, _| MockResponse::json(200, json!({"content":[{"type":"text","text":reply}]})));
        let client = AnthropicClient::new("k", "m").with_base_url(&srv.url);
        let spec = generate_motion(&client, Some(&img_path), "pan slowly", 4000, AspectRatio::Landscape16x9).unwrap();
        assert_eq!(spec.translate_x.0[0].t, 0.0);
        assert_covers(&spec);
        let body = srv.recorded()[0].json();
        let content = &body["messages"][0]["content"];
        assert_eq!(content[0]["source"]["media_type"], "image/jpeg");
        let b64 = content[0]["source"]["data"].as_str().unwrap();
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!(decoded.width(), 768);
        assert_eq!(decoded.height(), 384);
        assert!(content[1]["text"].as_str().unwrap().contains("pan slowly"));
        assert!(body["system"].as_str().unwrap().contains("translate_x"));
        let _ = client.name();
    }
}
