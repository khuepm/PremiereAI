//! Prompt-bar commands: natural language -> [`EditOp`]s -> timeline edits.

use crate::director::{MAX_CLIP_MS, MIN_CLIP_MS, MOTION_PRESETS, motion_preset, sanitize_filter};
use crate::llm::{LlmClient, LlmRequest, extract_json};
use crate::motion::{MOTION_FORMAT_DOC, sanitize_motion};
use premiere_core::{Error, Filter, MotionSpec, Project, Result, Transition, TransitionKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditOp {
    SetMotion {
        clip_id: String,
        motion: MotionSpec,
    },
    SetTransition {
        clip_id: String,
        transition: Transition,
    },
    AddFilter {
        clip_id: String,
        filter: Filter,
    },
    ClearFilters {
        clip_id: String,
    },
    SetDuration {
        clip_id: String,
        duration_ms: u64,
    },
    RemoveClip {
        clip_id: String,
    },
    MoveClip {
        clip_id: String,
        to_index: usize,
    },
    SetMusicVolume {
        volume: f32,
    },
    /// Pending action: the app generates the overlay and attaches it.
    GenerateOverlay {
        clip_id: String,
        prompt: String,
    },
    /// Pending action: the app re-runs the AI director with this brief.
    Redraft {
        brief: String,
    },
}

impl EditOp {
    /// True for ops [`apply_ops`] does not execute (the caller must).
    pub fn is_pending_action(&self) -> bool {
        matches!(self, EditOp::GenerateOverlay { .. } | EditOp::Redraft { .. })
    }

    fn clip_id(&self) -> Option<&str> {
        match self {
            EditOp::SetMotion { clip_id, .. }
            | EditOp::SetTransition { clip_id, .. }
            | EditOp::AddFilter { clip_id, .. }
            | EditOp::ClearFilters { clip_id }
            | EditOp::SetDuration { clip_id, .. }
            | EditOp::RemoveClip { clip_id }
            | EditOp::MoveClip { clip_id, .. }
            | EditOp::GenerateOverlay { clip_id, .. } => Some(clip_id),
            EditOp::SetMusicVolume { .. } | EditOp::Redraft { .. } => None,
        }
    }
}

/// The ops of `ops` that [`apply_ops`] leaves to the caller.
pub fn pending_actions(ops: &[EditOp]) -> Vec<&EditOp> {
    ops.iter().filter(|o| o.is_pending_action()).collect()
}

fn system_prompt() -> String {
    format!(
        "You translate a user's instruction for a video editor into edit operations on the current timeline.\n\
Reply with ONE JSON object: {{\"ops\": [ ... ]}}. Each op has an \"op\" field:\n\
- {{\"op\":\"set_motion\",\"clip_id\":ID,\"motion\":<MotionSpec>}}   (preset names for inspiration: {})\n\
- {{\"op\":\"set_transition\",\"clip_id\":ID,\"transition\":{{\"kind\":\"cut|crossfade|dip_to_black|slide_left|slide_right|slide_up|zoom_in|wipe_right\",\"duration_ms\":500}}}}  (transition INTO that clip)\n\
- {{\"op\":\"add_filter\",\"clip_id\":ID,\"filter\":{{\"type\":\"color_grade\",\"brightness\":0,\"contrast\":1,\"saturation\":1}} | {{\"type\":\"temperature\",\"amount\":0.3}} | {{\"type\":\"vignette\",\"amount\":0.3}} | {{\"type\":\"blur\",\"radius\":0.01}} | {{\"type\":\"grain\",\"amount\":0.2}} | {{\"type\":\"letterbox\",\"aspect\":2.39}}}}\n\
  (black and white = color_grade with saturation 0)\n\
- {{\"op\":\"clear_filters\",\"clip_id\":ID}}\n\
- {{\"op\":\"set_duration\",\"clip_id\":ID,\"duration_ms\":3000}}\n\
- {{\"op\":\"remove_clip\",\"clip_id\":ID}}\n\
- {{\"op\":\"move_clip\",\"clip_id\":ID,\"to_index\":0}}\n\
- {{\"op\":\"set_music_volume\",\"volume\":0.5}}  (linear, 1.0 = unchanged)\n\
- {{\"op\":\"generate_overlay\",\"clip_id\":ID,\"prompt\":\"...\"}}  (an AI generated transparent graphic over the clip)\n\
- {{\"op\":\"redraft\",\"brief\":\"...\"}}  (rebuild the whole edit from a new brief)\n\
Use only clip ids from the timeline. When the user does not name a clip, use the selected clip; if there is none and the instruction is general, emit the op for every clip. If you cannot do anything useful return {{\"ops\": []}}.\n\
MotionSpec format:\n{}",
        MOTION_PRESETS.join(", "),
        MOTION_FORMAT_DOC
    )
}

fn timeline_summary(project: &Project) -> Value {
    let clips: Vec<Value> = project
        .timeline
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| {
            json!({
                "index": i,
                "id": c.id,
                "label": c.label,
                "duration_ms": c.duration_ms,
                "motion": c.motion.name,
                "filters": c.filters,
                "transition_in": c.transition_in,
            })
        })
        .collect();
    json!({"clips": clips, "has_music": !project.timeline.music.is_empty()})
}

/// Interprets a prompt-bar instruction. With an LLM the model produces the
/// ops (validated against the project); without one - or when the model is
/// unreachable - a small keyword interpreter handles common phrases.
pub fn interpret_command(
    client: Option<&dyn LlmClient>,
    project: &Project,
    selected_clip: Option<&str>,
    text: &str,
) -> Result<Vec<EditOp>> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Invalid("empty command".into()));
    }
    let selected = selected_clip.filter(|id| project.timeline.clips.iter().any(|c| c.id == *id));
    if let Some(client) = client {
        match llm_ops(client, project, selected, text) {
            Ok(ops) => return finish(ops),
            Err(e @ (Error::Auth(_) | Error::Cancelled)) => return Err(e),
            Err(e) => log::warn!("command interpretation fell back to keywords: {e}"),
        }
    }
    finish(keyword_ops(project, selected, text))
}

fn finish(ops: Vec<EditOp>) -> Result<Vec<EditOp>> {
    if ops.is_empty() {
        Err(Error::Invalid("I could not turn that into an edit".into()))
    } else {
        Ok(ops)
    }
}

fn llm_ops(client: &dyn LlmClient, project: &Project, selected: Option<&str>, text: &str) -> Result<Vec<EditOp>> {
    let user = format!(
        "Timeline: {}\nSelected clip id: {}\nProject brief: {}\nInstruction: {}",
        timeline_summary(project),
        selected.unwrap_or("(none)"),
        if project.brief.is_empty() { "(none)" } else { &project.brief },
        text
    );
    let req = LlmRequest::new(system_prompt(), user)
        .with_schema(json!({"type":"object","required":["ops"]}))
        .with_temperature(0.2)
        .with_max_tokens(2500);
    let reply = client.complete(&req)?;
    let v = extract_json(&reply).map_err(Error::Invalid)?;
    let raw_ops = match &v {
        Value::Array(a) => a.clone(),
        other => other.get("ops").and_then(Value::as_array).cloned().unwrap_or_default(),
    };
    let mut out = Vec::new();
    for mut raw in raw_ops {
        // Default a missing clip id to the selected clip.
        if let (Some(obj), Some(sel)) = (raw.as_object_mut(), selected) {
            let needs_clip = !matches!(obj.get("op").and_then(Value::as_str), Some("set_music_volume" | "redraft"));
            if needs_clip && obj.get("clip_id").and_then(Value::as_str).map(str::is_empty).unwrap_or(true) {
                obj.insert("clip_id".into(), Value::String(sel.into()));
            }
        }
        match serde_json::from_value::<EditOp>(raw) {
            Ok(op) => {
                if let Some(op) = sanitize_op(project, op) {
                    out.push(op);
                }
            }
            Err(e) => log::warn!("dropped an unparsable op: {e}"),
        }
    }
    Ok(out)
}

/// Drops ops that reference unknown clips and clamps parameters.
fn sanitize_op(project: &Project, op: EditOp) -> Option<EditOp> {
    if let Some(id) = op.clip_id()
        && !project.timeline.clips.iter().any(|c| c.id == id)
    {
        return None;
    }
    Some(match op {
        EditOp::SetMotion { clip_id, motion } => EditOp::SetMotion {
            clip_id,
            motion: sanitize_motion(motion),
        },
        EditOp::SetTransition { clip_id, transition } => EditOp::SetTransition {
            clip_id,
            transition: Transition {
                kind: transition.kind,
                duration_ms: transition.duration_ms.min(2000),
            },
        },
        EditOp::AddFilter { clip_id, filter } => EditOp::AddFilter {
            clip_id,
            filter: sanitize_filter(filter),
        },
        EditOp::SetDuration { clip_id, duration_ms } => EditOp::SetDuration {
            clip_id,
            duration_ms: duration_ms.clamp(MIN_CLIP_MS, MAX_CLIP_MS),
        },
        EditOp::MoveClip { clip_id, to_index } => EditOp::MoveClip {
            clip_id,
            to_index: to_index.min(project.timeline.clips.len().saturating_sub(1)),
        },
        EditOp::SetMusicVolume { volume } => EditOp::SetMusicVolume {
            volume: if volume.is_finite() { volume.clamp(0.0, 1.5) } else { 1.0 },
        },
        EditOp::GenerateOverlay { clip_id, prompt } => {
            if prompt.trim().is_empty() {
                return None;
            }
            EditOp::GenerateOverlay { clip_id, prompt }
        }
        EditOp::Redraft { brief } => {
            if brief.trim().is_empty() {
                return None;
            }
            EditOp::Redraft { brief }
        }
        other => other,
    })
}

fn contains_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// Parses "50%" / "volume to 30" style numbers into 0..1.5.
fn parse_volume(text: &str) -> Option<f32> {
    let words: Vec<&str> = text.split_whitespace().collect();
    for w in &words {
        let t = w.trim_end_matches(['.', ',', '!']);
        if let Some(p) = t.strip_suffix('%')
            && let Ok(v) = p.parse::<f32>()
        {
            return Some((v / 100.0).clamp(0.0, 1.5));
        }
    }
    None
}

/// Offline keyword interpreter. Handles the common phrases; anything else
/// yields no ops.
pub fn keyword_ops(project: &Project, selected: Option<&str>, text: &str) -> Vec<EditOp> {
    let t = text.to_lowercase();
    let targets: Vec<String> = match selected {
        Some(id) => vec![id.to_string()],
        None => project.timeline.clips.iter().map(|c| c.id.clone()).collect(),
    };
    let mut ops = Vec::new();
    let each = |ops: &mut Vec<EditOp>, f: &dyn Fn(&str) -> EditOp| {
        for id in &targets {
            ops.push(f(id));
        }
    };
    let duration_of = |id: &str| {
        project
            .timeline
            .clips
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.duration_ms)
            .unwrap_or(3000)
    };

    // Whole-project requests first.
    if contains_any(&t, &["redraft", "start over", "redo the edit", "regenerate the edit", "re-edit"]) {
        return vec![EditOp::Redraft {
            brief: text.trim().to_string(),
        }];
    }
    if contains_any(&t, &["volume", "louder", "quieter", "mute", "music down", "music up"]) {
        let v = if t.contains("mute") && !t.contains("unmute") {
            0.0
        } else if let Some(p) = parse_volume(&t) {
            p
        } else if contains_any(&t, &["quieter", "lower", "down", "softer"]) {
            0.4
        } else {
            1.0
        };
        ops.push(EditOp::SetMusicVolume { volume: v });
    }

    // Filters.
    let clearing = contains_any(
        &t,
        &[
            "clear filter",
            "remove filter",
            "no filter",
            "remove the filter",
            "reset filter",
            "remove all filter",
        ],
    );
    if clearing {
        each(&mut ops, &|id| EditOp::ClearFilters { clip_id: id.into() });
    }
    let add = |f: Filter, ops: &mut Vec<EditOp>| {
        each(ops, &|id| EditOp::AddFilter {
            clip_id: id.into(),
            filter: f.clone(),
        })
    };
    if !clearing {
        if contains_any(
            &t,
            &[
                "black and white",
                "black & white",
                "b&w",
                "monochrome",
                "grayscale",
                "greyscale",
                "black-and-white",
            ],
        ) {
            add(
                Filter::ColorGrade {
                    brightness: 0.0,
                    contrast: 1.1,
                    saturation: 0.0,
                },
                &mut ops,
            );
        }
        if contains_any(&t, &["warm", "golden"]) {
            add(Filter::Temperature { amount: 0.4 }, &mut ops);
        }
        if contains_any(&t, &["cool", "cold", "blue tone"]) {
            add(Filter::Temperature { amount: -0.4 }, &mut ops);
        }
        if t.contains("vignette") {
            add(Filter::Vignette { amount: 0.35 }, &mut ops);
        }
        if t.contains("blur") {
            add(Filter::Blur { radius: 0.01 }, &mut ops);
        }
        if t.contains("grain") {
            add(Filter::Grain { amount: 0.25 }, &mut ops);
        }
        if contains_any(&t, &["letterbox", "cinematic bars", "widescreen"]) {
            add(Filter::Letterbox { aspect: 2.39 }, &mut ops);
        }
        if contains_any(&t, &["brighter", "lighten", "brighten"]) {
            add(
                Filter::ColorGrade {
                    brightness: 0.15,
                    contrast: 1.0,
                    saturation: 1.0,
                },
                &mut ops,
            );
        }
        if contains_any(&t, &["darker", "darken", "dim "]) {
            add(
                Filter::ColorGrade {
                    brightness: -0.15,
                    contrast: 1.0,
                    saturation: 1.0,
                },
                &mut ops,
            );
        }
        if contains_any(&t, &["more contrast", "higher contrast", "punchy"]) {
            add(
                Filter::ColorGrade {
                    brightness: 0.0,
                    contrast: 1.25,
                    saturation: 1.1,
                },
                &mut ops,
            );
        }
        if contains_any(&t, &["desaturate", "muted", "less saturat"]) {
            add(
                Filter::ColorGrade {
                    brightness: 0.0,
                    contrast: 1.0,
                    saturation: 0.6,
                },
                &mut ops,
            );
        }
        if contains_any(&t, &["more saturat", "vibrant", "colorful", "colourful"]) {
            add(
                Filter::ColorGrade {
                    brightness: 0.0,
                    contrast: 1.0,
                    saturation: 1.4,
                },
                &mut ops,
            );
        }
    }

    // Transitions.
    let transition = if contains_any(&t, &["dip to black", "fade to black", "fade through black"]) {
        Some((TransitionKind::DipToBlack, 700))
    } else if contains_any(&t, &["crossfade", "cross-fade", "cross fade", "dissolve"]) {
        Some((TransitionKind::Crossfade, 600))
    } else if t.contains("slide") {
        Some((
            if t.contains("right") {
                TransitionKind::SlideRight
            } else {
                TransitionKind::SlideLeft
            },
            400,
        ))
    } else if t.contains("wipe") {
        Some((TransitionKind::WipeRight, 400))
    } else if contains_any(&t, &["zoom transition", "zoom-in transition"]) {
        Some((TransitionKind::ZoomIn, 350))
    } else if contains_any(&t, &["hard cut", "no transition", "straight cut"]) {
        Some((TransitionKind::Cut, 0))
    } else {
        None
    };
    if let Some((kind, ms)) = transition {
        each(&mut ops, &|id| EditOp::SetTransition {
            clip_id: id.into(),
            transition: Transition { kind, duration_ms: ms },
        });
    }

    // Motion.
    let preset = if contains_any(&t, &["zoom in", "push in", "zoom-in", "closer"]) {
        Some("push_in")
    } else if contains_any(&t, &["zoom out", "pull out", "pull back", "zoom-out", "wider"]) {
        Some("pull_out")
    } else if t.contains("pan left") {
        Some("pan_left")
    } else if t.contains("pan right") {
        Some("pan_right")
    } else if contains_any(&t, &["tilt down", "pan down"]) {
        Some("tilt_down")
    } else if contains_any(&t, &["tilt up", "pan up"]) {
        Some("tilt_up")
    } else if t.contains("drift") {
        Some("drift")
    } else if t.contains("handheld") || t.contains("shaky") {
        Some("handheld")
    } else if contains_any(&t, &["no motion", "static", "freeze", "hold still"]) {
        Some("static")
    } else {
        None
    };
    if let Some(p) = preset {
        for (i, id) in targets.iter().enumerate() {
            if let Some(m) = motion_preset(p, i) {
                ops.push(EditOp::SetMotion {
                    clip_id: id.clone(),
                    motion: m,
                });
            }
        }
    }

    // Timing (only when it is not about the music).
    if contains_any(&t, &["slower", "longer", "slow down", "linger", "more time"]) {
        each(&mut ops, &|id| EditOp::SetDuration {
            clip_id: id.into(),
            duration_ms: (duration_of(id) * 5 / 4).clamp(MIN_CLIP_MS, MAX_CLIP_MS),
        });
    } else if contains_any(&t, &["faster", "shorter", "speed up", "quicker", "snappier"]) {
        each(&mut ops, &|id| EditOp::SetDuration {
            clip_id: id.into(),
            duration_ms: (duration_of(id) * 4 / 5).clamp(MIN_CLIP_MS, MAX_CLIP_MS),
        });
    }

    // Structure (needs a selected clip).
    if let Some(sel) = selected {
        let len = project.timeline.clips.len();
        if contains_any(&t, &["remove", "delete", "drop this", "get rid of"]) && !clearing {
            ops.push(EditOp::RemoveClip { clip_id: sel.into() });
        }
        if contains_any(
            &t,
            &[
                "move to start",
                "move to the start",
                "move to the beginning",
                "make it first",
                "to the front",
            ],
        ) {
            ops.push(EditOp::MoveClip {
                clip_id: sel.into(),
                to_index: 0,
            });
        } else if contains_any(&t, &["move to end", "move to the end", "make it last", "to the back"]) {
            ops.push(EditOp::MoveClip {
                clip_id: sel.into(),
                to_index: len.saturating_sub(1),
            });
        }
    }
    if contains_any(&t, &["overlay", "sticker", "transparent graphic"])
        && let Some(sel) = selected
            .map(str::to_string)
            .or_else(|| project.timeline.clips.first().map(|c| c.id.clone()))
    {
        ops.push(EditOp::GenerateOverlay {
            clip_id: sel,
            prompt: text.trim().to_string(),
        });
    }
    ops
}

/// Applies `ops` to `project.timeline` and returns a human readable log.
/// [`EditOp::GenerateOverlay`] and [`EditOp::Redraft`] are *not* applied: they
/// are reported as pending for the caller (see [`pending_actions`]).
pub fn apply_ops(project: &mut Project, ops: &[EditOp]) -> Vec<String> {
    let mut log = Vec::new();
    for op in ops {
        let tl = &mut project.timeline;
        let find = |tl: &premiere_core::Timeline, id: &str| tl.clips.iter().position(|c| c.id == id);
        let label = |tl: &premiere_core::Timeline, i: usize| format!("clip {} (\"{}\")", i + 1, tl.clips[i].label);
        match op {
            EditOp::SetMotion { clip_id, motion } => match find(tl, clip_id) {
                Some(i) => {
                    tl.clips[i].motion = motion.clone();
                    log.push(format!(
                        "Set motion of {} to {}",
                        label(tl, i),
                        motion.name.as_deref().unwrap_or("custom motion")
                    ));
                }
                None => log.push(format!("Skipped: unknown clip {clip_id}")),
            },
            EditOp::SetTransition { clip_id, transition } => match find(tl, clip_id) {
                Some(0) => log.push("Skipped: the first clip has no incoming transition".into()),
                Some(i) => {
                    tl.clips[i].transition_in =
                        (transition.kind != TransitionKind::Cut && transition.duration_ms > 0).then_some(*transition);
                    log.push(format!(
                        "Set transition into {} to {:?} ({} ms)",
                        label(tl, i),
                        transition.kind,
                        transition.duration_ms
                    ));
                }
                None => log.push(format!("Skipped: unknown clip {clip_id}")),
            },
            EditOp::AddFilter { clip_id, filter } => match find(tl, clip_id) {
                Some(i) => {
                    if tl.clips[i].filters.len() >= 8 {
                        tl.clips[i].filters.remove(0);
                    }
                    tl.clips[i].filters.push(filter.clone());
                    log.push(format!("Added {} to {}", filter_name(filter), label(tl, i)));
                }
                None => log.push(format!("Skipped: unknown clip {clip_id}")),
            },
            EditOp::ClearFilters { clip_id } => match find(tl, clip_id) {
                Some(i) => {
                    tl.clips[i].filters.clear();
                    log.push(format!("Cleared filters of {}", label(tl, i)));
                }
                None => log.push(format!("Skipped: unknown clip {clip_id}")),
            },
            EditOp::SetDuration { clip_id, duration_ms } => match find(tl, clip_id) {
                Some(i) => {
                    let d = (*duration_ms).clamp(MIN_CLIP_MS, MAX_CLIP_MS);
                    tl.clips[i].duration_ms = d;
                    log.push(format!("Set duration of {} to {} ms", label(tl, i), d));
                }
                None => log.push(format!("Skipped: unknown clip {clip_id}")),
            },
            EditOp::RemoveClip { clip_id } => match find(tl, clip_id) {
                Some(i) => {
                    let l = label(tl, i);
                    tl.clips.remove(i);
                    if let Some(first) = tl.clips.first_mut() {
                        first.transition_in = None;
                    }
                    log.push(format!("Removed {l}"));
                }
                None => log.push(format!("Skipped: unknown clip {clip_id}")),
            },
            EditOp::MoveClip { clip_id, to_index } => match find(tl, clip_id) {
                Some(i) => {
                    let to = (*to_index).min(tl.clips.len() - 1);
                    let clip = tl.clips.remove(i);
                    let l = format!("\"{}\"", clip.label);
                    tl.clips.insert(to, clip);
                    if let Some(first) = tl.clips.first_mut() {
                        first.transition_in = None;
                    }
                    log.push(format!("Moved {l} to position {}", to + 1));
                }
                None => log.push(format!("Skipped: unknown clip {clip_id}")),
            },
            EditOp::SetMusicVolume { volume } => {
                if tl.music.is_empty() {
                    log.push("Skipped: the timeline has no music".into());
                } else {
                    let v = volume.clamp(0.0, 1.5);
                    for m in &mut tl.music {
                        m.volume = v;
                    }
                    log.push(format!("Set music volume to {:.0}%", v * 100.0));
                }
            }
            EditOp::GenerateOverlay { clip_id, prompt } => {
                log.push(format!("Pending: generate overlay \"{prompt}\" for clip {clip_id}"));
            }
            EditOp::Redraft { brief } => {
                log.push(format!("Pending: redraft the edit with brief \"{brief}\""));
            }
        }
    }
    log
}

fn filter_name(f: &Filter) -> &'static str {
    match f {
        Filter::ColorGrade { saturation, .. } if *saturation == 0.0 => "black and white grade",
        Filter::ColorGrade { .. } => "colour grade",
        Filter::Temperature { .. } => "temperature shift",
        Filter::Vignette { .. } => "vignette",
        Filter::Blur { .. } => "blur",
        Filter::Grain { .. } => "film grain",
        Filter::Letterbox { .. } => "letterbox",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::ScriptedLlm;
    use premiere_core::{AudioClip, Clip, MediaAsset};

    fn project() -> Project {
        let mut p = Project::new("p");
        for (i, n) in ["a.jpg", "b.jpg", "c.jpg"].iter().enumerate() {
            let a = MediaAsset::from_path(format!("/tmp/{n}")).unwrap();
            let mut c = Clip::new(&a, 3000);
            c.id = format!("c{i}");
            if i > 0 {
                c.transition_in = Some(Transition::crossfade(500));
            }
            p.timeline.clips.push(c);
            p.add_asset(a);
        }
        let song = MediaAsset::from_path("/tmp/s.mp3").unwrap();
        p.timeline.music.push(AudioClip::new(&song));
        p.add_asset(song);
        p
    }

    #[test]
    fn llm_ops_are_validated_and_applied() {
        let mut p = project();
        let reply = json!({"ops":[
            {"op":"set_motion","motion":{"name":"zoom","scale":[{"t":0,"value":1.0},{"t":1,"value":1.4}]}},
            {"op":"add_filter","clip_id":"c1","filter":{"type":"vignette","amount":5.0}},
            {"op":"remove_clip","clip_id":"ghost"},
            {"op":"set_duration","clip_id":"c2","duration_ms":1},
            {"op":"set_transition","clip_id":"c2","transition":{"kind":"dip_to_black","duration_ms":99999}},
            {"op":"set_music_volume","volume":9},
            {"op":"nonsense"},
            {"op":"generate_overlay","clip_id":"c0","prompt":"a star"},
            {"op":"redraft","brief":"make it shorter"}
        ]})
        .to_string();
        let llm = ScriptedLlm::new(&[&reply]);
        let ops = interpret_command(Some(&llm), &p, Some("c0"), "zoom the first clip and so on").unwrap();
        assert_eq!(ops.len(), 7, "{ops:?}");
        // Missing clip_id defaulted to the selected clip.
        assert!(matches!(&ops[0], EditOp::SetMotion { clip_id, .. } if clip_id == "c0"));
        assert!(matches!(&ops[1], EditOp::AddFilter { filter: Filter::Vignette { amount }, .. } if *amount == 1.0));
        assert!(matches!(&ops[2], EditOp::SetDuration { duration_ms, .. } if *duration_ms == MIN_CLIP_MS));
        assert!(matches!(&ops[3], EditOp::SetTransition { transition, .. } if transition.duration_ms == 2000));
        assert!(matches!(&ops[4], EditOp::SetMusicVolume { volume } if *volume == 1.5));
        assert_eq!(pending_actions(&ops).len(), 2);
        // The prompt carries the timeline.
        assert!(llm.requests.lock().unwrap()[0].user_text.contains("\"id\":\"c2\""));

        let log = apply_ops(&mut p, &ops);
        assert_eq!(log.len(), 7);
        assert_eq!(p.timeline.clips[0].motion.name.as_deref(), Some("zoom"));
        assert_eq!(p.timeline.clips[1].filters, vec![Filter::Vignette { amount: 1.0 }]);
        assert_eq!(p.timeline.clips[2].duration_ms, MIN_CLIP_MS);
        assert_eq!(p.timeline.clips[2].transition_in.unwrap().kind, TransitionKind::DipToBlack);
        assert_eq!(p.timeline.music[0].volume, 1.5);
        assert!(log[5].starts_with("Pending: generate overlay"));
        assert!(log[6].starts_with("Pending: redraft"));
    }

    #[test]
    fn llm_failure_falls_back_to_keywords_and_garbage_errors() {
        let p = project();
        let llm = ScriptedLlm::new(&["I refuse to produce JSON"]);
        let ops = interpret_command(Some(&llm), &p, Some("c1"), "make it black and white").unwrap();
        assert!(
            matches!(&ops[0], EditOp::AddFilter { clip_id, filter: Filter::ColorGrade { saturation, .. } } if clip_id == "c1" && *saturation == 0.0)
        );
        assert!(interpret_command(None, &p, None, "tell me a joke").is_err());
        assert!(interpret_command(None, &p, None, "  ").is_err());
    }

    #[test]
    fn keyword_fallback() {
        let mut p = project();
        let ops = interpret_command(None, &p, Some("c1"), "slower please, with a crossfade").unwrap();
        assert!(ops.contains(&EditOp::SetDuration {
            clip_id: "c1".into(),
            duration_ms: 3750
        }));
        assert!(
            ops.iter()
                .any(|o| matches!(o, EditOp::SetTransition { transition, .. } if transition.kind == TransitionKind::Crossfade))
        );

        let ops = interpret_command(None, &p, Some("c2"), "zoom in on this").unwrap();
        assert!(matches!(&ops[0], EditOp::SetMotion { motion, .. } if motion.name.as_deref() == Some("push_in")));

        // No selection: applies to all clips.
        let ops = interpret_command(None, &p, None, "add a vignette").unwrap();
        assert_eq!(ops.len(), 3);

        let ops = interpret_command(None, &p, Some("c0"), "remove this clip").unwrap();
        assert_eq!(ops, vec![EditOp::RemoveClip { clip_id: "c0".into() }]);
        let log = apply_ops(&mut p, &ops);
        assert_eq!(p.timeline.clips.len(), 2);
        assert!(p.timeline.clips[0].transition_in.is_none());
        assert_eq!(log.len(), 1);

        let ops = interpret_command(None, &p, Some("c2"), "move to start").unwrap();
        apply_ops(&mut p, &ops);
        assert_eq!(p.timeline.clips[0].id, "c2");

        let ops = interpret_command(None, &p, None, "set music volume to 30%").unwrap();
        assert_eq!(ops, vec![EditOp::SetMusicVolume { volume: 0.3 }]);
        assert!(matches!(
            &interpret_command(None, &p, None, "mute the music").unwrap()[0],
            EditOp::SetMusicVolume { volume } if *volume == 0.0
        ));
        let ops = interpret_command(None, &p, Some("c1"), "remove filters").unwrap();
        assert_eq!(ops, vec![EditOp::ClearFilters { clip_id: "c1".into() }]);
        assert!(matches!(
            &interpret_command(None, &p, None, "redraft this as a fast trailer").unwrap()[0],
            EditOp::Redraft { .. }
        ));
    }

    #[test]
    fn apply_ops_edge_cases() {
        let mut p = project();
        let log = apply_ops(
            &mut p,
            &[
                EditOp::SetTransition {
                    clip_id: "c0".into(),
                    transition: Transition::crossfade(500),
                },
                EditOp::MoveClip {
                    clip_id: "c0".into(),
                    to_index: 99,
                },
                EditOp::SetTransition {
                    clip_id: "c1".into(),
                    transition: Transition {
                        kind: TransitionKind::Cut,
                        duration_ms: 0,
                    },
                },
                EditOp::RemoveClip { clip_id: "zzz".into() },
            ],
        );
        assert!(log[0].starts_with("Skipped"));
        assert_eq!(p.timeline.clips.last().unwrap().id, "c0");
        assert_eq!(p.timeline.clips[0].id, "c1");
        assert!(p.timeline.clips[0].transition_in.is_none());
        assert!(log[3].starts_with("Skipped"));
        // Serde roundtrip of the op wire format.
        let op = EditOp::SetMusicVolume { volume: 0.5 };
        assert_eq!(serde_json::to_value(&op).unwrap(), json!({"op":"set_music_volume","volume":0.5}));
    }
}
