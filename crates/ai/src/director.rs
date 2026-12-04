//! The AI director: turns a project's media bin and brief into a first-draft
//! [`Timeline`].
//!
//! Pipeline (progress stages): `analyze` -> `decide` -> `plan` -> `motion` ->
//! `assemble`. It works fully offline: without an LLM a deterministic local
//! planner builds the edit.

use crate::decisions::{HeuristicDecisionProvider, opening_score, option, topics};
use crate::llm::{LlmClient, LlmRequest, complete_json};
use crate::motion::{MOTION_FORMAT_DOC, generate_motion, sanitize_motion};
use premiere_core::{
    AspectRatio, AudioClip, CancelToken, Clip, ClipRole, Decision, DecisionProvider, DecisionRequest, Easing, Error, Filter, MediaAsset,
    MediaKind, MotionSpec, Progress, ProgressUpdate, Project, Result, Timeline, Track, Transition, TransitionKind,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const MIN_CLIP_MS: u64 = 600;
pub const MAX_CLIP_MS: u64 = 15_000;

#[derive(Debug, Clone, Default)]
pub struct DraftOptions {
    /// Desired length of the video track. `None` = whatever the plan adds up to.
    pub target_duration_ms: Option<u64>,
    /// Beat positions of the music (ms from the start of the timeline).
    /// Clip starts are snapped to them when the `music_sync` decision says so.
    pub beats_ms: Vec<u64>,
    /// Ask the LLM (with the image) for a custom motion for every image clip.
    pub per_clip_motion_llm: bool,
}

#[derive(Debug, Clone)]
pub struct DraftOutcome {
    pub timeline: Timeline,
    pub decisions: Vec<Decision>,
    /// Human readable remarks (fallbacks taken, ids dropped, overlay requests ...).
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------------------
// Plan format (what the LLM returns)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EditPlan {
    #[serde(default)]
    pub clips: Vec<PlanClip>,
    #[serde(default)]
    pub music: Option<PlanMusic>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanClip {
    pub asset_id: String,
    /// How long this clip takes on the timeline (ms).
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub role: Option<ClipRole>,
    /// One of [`MOTION_PRESETS`].
    #[serde(default)]
    pub motion_preset: Option<String>,
    /// A full custom motion; wins over `motion_preset`.
    #[serde(default)]
    pub motion: Option<MotionSpec>,
    /// Transition from the previous clip (ignored for the first clip).
    #[serde(default)]
    pub transition: Option<PlanTransition>,
    #[serde(default)]
    pub filters: Vec<Filter>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlanTransition {
    pub kind: TransitionKind,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanMusic {
    pub asset_id: String,
    /// Linear gain 0..1.5, default 0.8.
    #[serde(default)]
    pub volume: Option<f32>,
}

// ---------------------------------------------------------------------------
// Motion presets
// ---------------------------------------------------------------------------

pub const MOTION_PRESETS: &[&str] = &[
    "push_in",
    "pull_out",
    "pan_left",
    "pan_right",
    "tilt_down",
    "tilt_up",
    "drift",
    "handheld",
    "static",
];

/// Ken Burns style presets built directly from [`MotionSpec`]. `variant`
/// varies the intensity a little so repeated presets do not look identical.
/// Every result keeps the frame covered.
pub fn motion_preset(name: &str, variant: usize) -> Option<MotionSpec> {
    let k = (variant % 3) as f32 * 0.03;
    let mut m = match name {
        "push_in" => MotionSpec::ken_burns(1.0, 1.14 + k, 0.03, 0.0),
        "pull_out" => MotionSpec {
            scale: Track::ramp(1.2 + k, 1.0, Easing::EaseOut),
            ..Default::default()
        },
        "pan_left" => MotionSpec {
            scale: Track::constant(1.18 + k),
            translate_x: Track::ramp(0.07, -0.07, Easing::EaseInOut),
            ..Default::default()
        },
        "pan_right" => MotionSpec {
            scale: Track::constant(1.18 + k),
            translate_x: Track::ramp(-0.07, 0.07, Easing::EaseInOut),
            ..Default::default()
        },
        "tilt_down" => MotionSpec {
            scale: Track::constant(1.18 + k),
            translate_y: Track::ramp(-0.07, 0.07, Easing::EaseInOut),
            ..Default::default()
        },
        "tilt_up" => MotionSpec {
            scale: Track::constant(1.18 + k),
            translate_y: Track::ramp(0.07, -0.07, Easing::EaseInOut),
            ..Default::default()
        },
        "drift" => MotionSpec {
            scale: Track::ramp(1.08, 1.18 + k, Easing::EaseInOut),
            translate_x: Track::ramp(-0.02, 0.03, Easing::EaseInOut),
            translate_y: Track::ramp(0.015, -0.015, Easing::EaseInOut),
            ..Default::default()
        },
        "handheld" => MotionSpec {
            scale: Track::constant(1.1),
            rotation: Track(vec![
                premiere_core::Keyframe {
                    t: 0.0,
                    value: -0.5,
                    easing: Easing::Linear,
                },
                premiere_core::Keyframe {
                    t: 0.5,
                    value: 0.5,
                    easing: Easing::EaseInOut,
                },
                premiere_core::Keyframe {
                    t: 1.0,
                    value: -0.3,
                    easing: Easing::EaseInOut,
                },
            ]),
            ..Default::default()
        },
        "static" => return Some(MotionSpec::default()),
        _ => return None,
    };
    m.name = Some(name.to_string());
    Some(sanitize_motion(m))
}

/// Preset cycle used by the local planner; orientation aware (tall images
/// tilt, wide images pan).
fn auto_preset(index: usize, orientation: &str) -> &'static str {
    const WIDE: [&str; 6] = ["push_in", "pan_right", "pull_out", "pan_left", "drift", "push_in"];
    const TALL: [&str; 6] = ["push_in", "tilt_down", "pull_out", "tilt_up", "drift", "push_in"];
    if orientation == "portrait" {
        TALL[index % 6]
    } else {
        WIDE[index % 6]
    }
}

// ---------------------------------------------------------------------------
// Asset summaries
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
struct AssetSummary {
    id: String,
    name: String,
    kind: MediaKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    orientation: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    tags: Vec<String>,
    has_alpha: bool,
}

fn orientation(a: &MediaAsset) -> &'static str {
    match (a.width, a.height) {
        (Some(w), Some(h)) if w > h => "landscape",
        (Some(w), Some(h)) if h > w => "portrait",
        (Some(_), Some(_)) => "square",
        _ => "unknown",
    }
}

fn summarize(a: &MediaAsset) -> AssetSummary {
    AssetSummary {
        id: a.id.clone(),
        name: a.name.clone(),
        kind: a.kind,
        width: a.width,
        height: a.height,
        orientation: orientation(a),
        duration_ms: a.duration_ms,
        tags: a.tags.clone(),
        has_alpha: a.has_alpha,
    }
}

// ---------------------------------------------------------------------------
// Decisions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct Choices {
    pacing: String,
    opening: Option<String>,
    transition_style: String,
    cut_on_beat: bool,
    ai_overlay: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            pacing: "medium".into(),
            opening: None,
            transition_style: "clean".into(),
            cut_on_beat: false,
            ai_overlay: false,
        }
    }
}

fn base_duration_ms(pacing: &str) -> u64 {
    match pacing {
        "slow" => 4500,
        "fast" => 1800,
        _ => 3000,
    }
}

// ---------------------------------------------------------------------------
// Director
// ---------------------------------------------------------------------------

pub struct Director {
    llm: Option<Box<dyn LlmClient>>,
    decisions: Arc<dyn DecisionProvider>,
}

impl Director {
    pub fn new(llm: Option<Box<dyn LlmClient>>, decisions: Arc<dyn DecisionProvider>) -> Self {
        Self { llm, decisions }
    }

    /// Drafts a timeline for `project` (its media bin and `brief`). Does not
    /// modify the project; the caller assigns `outcome.timeline`.
    pub fn draft(&self, project: &Project, opts: &DraftOptions, progress: Progress, cancel: CancelToken) -> Result<DraftOutcome> {
        let report = |f: f32, stage: &str, msg: &str| progress(ProgressUpdate::new(f, stage, msg));
        let mut notes: Vec<String> = Vec::new();

        // ---- analyze -------------------------------------------------------
        cancel.check()?;
        report(0.02, "analyze", "Analyzing media");
        let visuals: Vec<&MediaAsset> = project.assets.iter().filter(|a| a.kind != MediaKind::Audio).collect();
        if visuals.is_empty() {
            return Err(Error::Invalid("the project has no images or videos to edit".into()));
        }
        let music_asset = project.assets.iter().find(|a| a.kind == MediaKind::Audio);
        let summaries: Vec<AssetSummary> = visuals.iter().map(|a| summarize(a)).collect();
        let context = json!({
            "brief": project.brief,
            "target_duration_ms": opts.target_duration_ms,
            "aspect": project.settings.aspect.label(),
            "visual_asset_count": visuals.len(),
            "has_music": music_asset.is_some(),
            "beat_count": opts.beats_ms.len(),
            "assets": summaries,
        });
        report(
            0.1,
            "analyze",
            &format!("{} visual assets, {} audio", visuals.len(), project.assets.len() - visuals.len()),
        );

        // ---- decide --------------------------------------------------------
        let mut requests: Vec<DecisionRequest> = vec![
            DecisionRequest {
                id: premiere_core::new_id(),
                topic: topics::PACING.into(),
                question: "How fast should the edit cut between shots?".into(),
                options: vec![
                    option("slow", "Slow", "Long, calm shots (about 4-5 s)"),
                    option("medium", "Medium", "Balanced rhythm (about 3 s)"),
                    option("fast", "Fast", "Quick, energetic cuts (about 1.5-2 s)"),
                ],
                context: context.clone(),
            },
            DecisionRequest {
                id: premiere_core::new_id(),
                topic: topics::TRANSITION_STYLE.into(),
                question: "Which transition style fits this video?".into(),
                options: vec![
                    option("clean", "Clean", "Simple crossfades"),
                    option("dynamic", "Dynamic", "Slides, wipes and zooms"),
                    option("cinematic", "Cinematic", "Slow dissolves with a filmic grade"),
                ],
                context: context.clone(),
            },
        ];
        if visuals.len() >= 2 {
            let mut candidates: Vec<(i64, usize, &MediaAsset)> = visuals
                .iter()
                .enumerate()
                .map(|(i, a)| (opening_score(&serde_json::to_value(summarize(a)).unwrap_or(Value::Null)), i, *a))
                .collect();
            candidates.sort_by_key(|(s, i, _)| (std::cmp::Reverse(*s), *i));
            requests.push(DecisionRequest {
                id: premiere_core::new_id(),
                topic: topics::OPENING_SHOT.into(),
                question: "Which asset should open the video?".into(),
                options: candidates
                    .iter()
                    .take(5)
                    .map(|(_, _, a)| option(&a.id, &a.name, &format!("{:?} {}", a.kind, a.tags.join(", "))))
                    .collect(),
                context: context.clone(),
            });
        }
        if music_asset.is_some() {
            requests.push(DecisionRequest {
                id: premiere_core::new_id(),
                topic: topics::MUSIC_SYNC.into(),
                question: "Should cuts land on the beats of the music?".into(),
                options: vec![
                    option("cut_on_beat", "Cut on beat", "Snap clip starts to the beat grid"),
                    option("free", "Free", "Cut where the pictures want to"),
                ],
                context: context.clone(),
            });
        }
        requests.push(DecisionRequest {
            id: premiere_core::new_id(),
            topic: topics::AI_ASSETS.into(),
            question: "Should an AI generated transparent overlay graphic be added?".into(),
            options: vec![
                option("none", "No", "Use only the user's media"),
                option(
                    "generate_overlay",
                    "Generate overlay",
                    "Costs money; adds a generated graphic over a clip",
                ),
            ],
            context: context.clone(),
        });

        let heuristic = HeuristicDecisionProvider;
        let mut decisions = Vec::new();
        let n = requests.len();
        for (i, req) in requests.iter().enumerate() {
            cancel.check()?;
            report(0.1 + 0.3 * i as f32 / n as f32, "decide", &req.question);
            let d = match self.decisions.decide(req) {
                Ok(d) if req.options.iter().any(|o| o.id == d.option_id) => d,
                other => {
                    notes.push(format!(
                        "decision `{}` fell back to the local heuristic ({})",
                        req.topic,
                        match other {
                            Ok(d) => format!("provider returned unknown option `{}`", d.option_id),
                            Err(e) => e.to_string(),
                        }
                    ));
                    heuristic.decide(req)?
                }
            };
            decisions.push(d);
        }
        let choices = choices_from(&requests, &decisions);
        report(0.4, "decide", "Decisions made");

        // ---- plan ----------------------------------------------------------
        cancel.check()?;
        report(0.42, "plan", "Planning the edit");
        let visual_ids: Vec<&str> = visuals.iter().map(|a| a.id.as_str()).collect();
        let base_ms = base_duration_ms(&choices.pacing);
        let mut plan = None;
        if let Some(llm) = &self.llm {
            match self.llm_plan(llm.as_ref(), project, opts, &summaries, &choices, music_asset) {
                Ok(p) => plan = Some(validate_plan(p, project, &visual_ids, &mut notes)),
                Err(e) => notes.push(format!("LLM planning failed ({e}); used the local planner")),
            }
        }
        let mut plan = match plan {
            Some(p) if !p.clips.is_empty() => p,
            other => {
                if other.is_some() {
                    notes.push("the LLM plan contained no usable clips; used the local planner".into());
                }
                local_plan(project, &visuals, music_asset, &choices, opts)
            }
        };
        if plan.music.is_none()
            && let Some(m) = music_asset
        {
            plan.music = Some(PlanMusic {
                asset_id: m.id.clone(),
                volume: Some(0.8),
            });
        }
        if choices.ai_overlay {
            notes.push("overlay requested: generate a transparent image (generate_transparent_image) and attach it to a clip".into());
        }
        report(0.6, "plan", &format!("{} clips planned", plan.clips.len()));

        // ---- motion --------------------------------------------------------
        let total = plan.clips.len();
        let aspect = project.settings.aspect;
        let mut motions: Vec<MotionSpec> = Vec::with_capacity(total);
        for (i, pc) in plan.clips.iter().enumerate() {
            cancel.check()?;
            report(
                0.6 + 0.3 * i as f32 / total as f32,
                "motion",
                &format!("Motion for clip {}/{}", i + 1, total),
            );
            let asset = project.asset(&pc.asset_id);
            let is_image = asset.map(|a| a.kind == MediaKind::Image).unwrap_or(false);
            let orient = asset.map(orientation).unwrap_or("unknown");
            let motion = if let Some(m) = &pc.motion {
                sanitize_motion(m.clone())
            } else if let (true, Some(llm), true, Some(a)) = (opts.per_clip_motion_llm, &self.llm, is_image, asset) {
                match generate_motion(
                    llm.as_ref(),
                    Some(&a.path),
                    &motion_instruction(&choices, &project.brief),
                    pc.duration_ms.unwrap_or(base_ms),
                    aspect,
                ) {
                    Ok(m) => m,
                    Err(e) => {
                        notes.push(format!("motion for `{}` fell back to a preset ({e})", a.name));
                        motion_preset(auto_preset(i, orient), i).unwrap_or_default()
                    }
                }
            } else if let Some(m) = pc.motion_preset.as_deref().and_then(|p| motion_preset(p, i)) {
                m
            } else if is_image {
                motion_preset(auto_preset(i, orient), i).unwrap_or_default()
            } else {
                MotionSpec::default()
            };
            motions.push(motion);
        }

        // ---- assemble ------------------------------------------------------
        cancel.check()?;
        report(0.92, "assemble", "Assembling timeline");
        let timeline = assemble(project, &plan, motions, &choices, opts, &mut notes);
        report(1.0, "assemble", &format!("Timeline ready: {} ms", timeline.duration_ms()));
        Ok(DraftOutcome {
            timeline,
            decisions,
            notes,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn llm_plan(
        &self,
        llm: &dyn LlmClient,
        project: &Project,
        opts: &DraftOptions,
        summaries: &[AssetSummary],
        choices: &Choices,
        music: Option<&MediaAsset>,
    ) -> Result<EditPlan> {
        let mut lines = vec![
            format!(
                "Brief: {}",
                if project.brief.trim().is_empty() {
                    "(none; make a pleasing edit)"
                } else {
                    project.brief.trim()
                }
            ),
            format!("Output aspect ratio: {}", project.settings.aspect.label()),
        ];
        if let Some(t) = opts.target_duration_ms {
            lines.push(format!("Target total duration: {t} ms (the clip durations should add up to this)."));
        } else {
            lines.push(format!(
                "No target duration; typical clip length for this pacing is {} ms.",
                base_duration_ms(&choices.pacing)
            ));
        }
        lines.push(format!(
            "Fixed decisions (do not contradict them): pacing={}, transition_style={}, opening_shot={}, cut_on_beat={}.",
            choices.pacing,
            choices.transition_style,
            choices.opening.as_deref().unwrap_or("(your choice)"),
            choices.cut_on_beat
        ));
        if let Some(m) = music {
            lines.push(format!("Music asset available: id={} name={}", m.id, m.name));
        }
        lines.push(format!("Assets (JSON): {}", serde_json::to_string(summaries)?));
        lines.push("Return the EditPlan JSON.".into());
        let req = LlmRequest::new(plan_system_prompt(), lines.join("\n"))
            .with_schema(plan_schema())
            .with_temperature(0.4 + 0.5 * 0.5)
            .with_max_tokens(4000);
        complete_json(llm, &req)
    }
}

fn motion_instruction(choices: &Choices, brief: &str) -> String {
    format!(
        "Pacing is {}; transition style {}. Video brief: {}. Choose a motion that suits the composition.",
        choices.pacing,
        choices.transition_style,
        if brief.trim().is_empty() { "none" } else { brief.trim() }
    )
}

fn choices_from(requests: &[DecisionRequest], decisions: &[Decision]) -> Choices {
    let mut c = Choices::default();
    for (r, d) in requests.iter().zip(decisions) {
        match r.topic.as_str() {
            topics::PACING => c.pacing = d.option_id.clone(),
            topics::TRANSITION_STYLE => c.transition_style = d.option_id.clone(),
            topics::MUSIC_SYNC => c.cut_on_beat = d.option_id == "cut_on_beat",
            topics::AI_ASSETS => c.ai_overlay = d.option_id == "generate_overlay",
            topics::OPENING_SHOT => c.opening = Some(d.option_id.clone()),
            _ => {}
        }
    }
    c
}

fn plan_system_prompt() -> String {
    format!(
        "You are the film editor of an automated video editor. You receive a media bin (images and videos), a brief and a set of fixed decisions, and you return an edit plan as ONE JSON object.\n\
EditPlan format:\n\
{{\n  \"clips\": [ {{\n    \"asset_id\": \"<id from the asset list>\",\n    \"duration_ms\": 3000,\n    \"role\": \"scene|face|aerial|close_up|title|ai_generated\",\n    \"motion_preset\": \"{}\",\n    \"motion\": <optional full MotionSpec, overrides the preset>,\n    \"transition\": {{\"kind\": \"cut|crossfade|dip_to_black|slide_left|slide_right|slide_up|zoom_in|wipe_right\", \"duration_ms\": 500}},\n    \"filters\": [ {{\"type\":\"color_grade\",\"brightness\":0.0,\"contrast\":1.1,\"saturation\":1.0}}, {{\"type\":\"temperature\",\"amount\":0.2}}, {{\"type\":\"vignette\",\"amount\":0.2}}, {{\"type\":\"blur\",\"radius\":0.01}}, {{\"type\":\"grain\",\"amount\":0.1}}, {{\"type\":\"letterbox\",\"aspect\":2.39}} ]\n  }} ],\n  \"music\": {{\"asset_id\": \"<audio asset id>\", \"volume\": 0.8}}\n}}\n\
Rules: use only asset ids from the list; order the clips as the story should unfold (the chosen opening shot, if any, comes first); you may skip weak assets; durations are in milliseconds (600..15000) and should add up to the target duration when one is given; `transition` describes the transition INTO that clip (omit for the first clip); vary the motion presets between neighbouring clips; keep filters subtle and consistent across the video; honour the fixed decisions.\n\
Optional custom motion uses the MotionSpec format:\n{}",
        MOTION_PRESETS.join("|"),
        MOTION_FORMAT_DOC
    )
}

fn plan_schema() -> Value {
    json!({"type":"object","required":["clips"],"properties":{
        "clips":{"type":"array","items":{"type":"object","required":["asset_id"]}},
        "music":{"type":"object"}}})
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Clamps a filter's parameters to their documented ranges.
pub fn sanitize_filter(f: Filter) -> Filter {
    let c = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { (lo + hi) / 2.0 };
    match f {
        Filter::ColorGrade {
            brightness,
            contrast,
            saturation,
        } => Filter::ColorGrade {
            brightness: c(brightness, -1.0, 1.0),
            contrast: c(contrast, 0.0, 2.0),
            saturation: c(saturation, 0.0, 2.0),
        },
        Filter::Temperature { amount } => Filter::Temperature {
            amount: c(amount, -1.0, 1.0),
        },
        Filter::Vignette { amount } => Filter::Vignette {
            amount: c(amount, 0.0, 1.0),
        },
        Filter::Blur { radius } => Filter::Blur {
            radius: c(radius, 0.0, 0.1),
        },
        Filter::Grain { amount } => Filter::Grain {
            amount: c(amount, 0.0, 1.0),
        },
        Filter::Letterbox { aspect } => Filter::Letterbox {
            aspect: c(aspect, 1.0, 3.0),
        },
    }
}

/// Validates an LLM plan against the project: unknown / non-visual asset ids
/// are dropped, durations clamped, motions and filters sanitized.
fn validate_plan(plan: EditPlan, project: &Project, visual_ids: &[&str], notes: &mut Vec<String>) -> EditPlan {
    let mut out = EditPlan::default();
    let mut dropped = 0;
    for mut c in plan.clips {
        if !visual_ids.contains(&c.asset_id.as_str()) {
            dropped += 1;
            continue;
        }
        c.duration_ms = c.duration_ms.map(|d| d.clamp(MIN_CLIP_MS, MAX_CLIP_MS));
        c.motion = c.motion.map(sanitize_motion);
        if let Some(p) = &c.motion_preset
            && !MOTION_PRESETS.contains(&p.as_str())
        {
            c.motion_preset = None;
        }
        c.filters = c.filters.into_iter().take(4).map(sanitize_filter).collect();
        if let Some(t) = &mut c.transition {
            t.duration_ms = t.duration_ms.map(|d| d.min(2000));
        }
        out.clips.push(c);
    }
    if dropped > 0 {
        notes.push(format!(
            "dropped {dropped} plan clip(s) referencing unknown or non-visual asset ids"
        ));
    }
    if let Some(m) = plan.music {
        match project.asset(&m.asset_id) {
            Some(a) if a.kind == MediaKind::Audio => {
                out.music = Some(PlanMusic {
                    asset_id: m.asset_id,
                    volume: m.volume.map(|v| if v.is_finite() { v.clamp(0.0, 1.5) } else { 0.8 }),
                })
            }
            _ => notes.push("ignored the plan's music asset (unknown id or not audio)".into()),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Local (offline) planner
// ---------------------------------------------------------------------------

fn role_for(a: &MediaAsset) -> ClipRole {
    let tags: Vec<String> = a.tags.iter().map(|t| t.to_ascii_lowercase()).collect();
    let has = |words: &[&str]| tags.iter().any(|t| words.iter().any(|w| t.contains(w)));
    if a.source.provider == "ai" || has(&["ai"]) && a.has_alpha {
        ClipRole::AiGenerated
    } else if has(&["face", "portrait", "selfie"]) {
        ClipRole::Face
    } else if has(&["aerial", "drone"]) {
        ClipRole::Aerial
    } else if has(&["close", "macro", "detail"]) {
        ClipRole::CloseUp
    } else if has(&["title", "text"]) {
        ClipRole::Title
    } else {
        ClipRole::Scene
    }
}

fn style_transition(style: &str, index: usize, base_ms: u64) -> Option<PlanTransition> {
    let (kind, ms) = match style {
        "dynamic" => match index % 4 {
            0 => (TransitionKind::SlideLeft, 350),
            1 => (TransitionKind::ZoomIn, 300),
            2 => (TransitionKind::WipeRight, 350),
            _ => (TransitionKind::Cut, 0),
        },
        "cinematic" => (TransitionKind::Crossfade, 900),
        _ => (TransitionKind::Crossfade, 500),
    };
    // Never let a transition eat more than a third of an average clip.
    Some(PlanTransition {
        kind,
        duration_ms: Some(ms.min(base_ms / 3)),
    })
}

fn local_plan(project: &Project, visuals: &[&MediaAsset], music: Option<&MediaAsset>, choices: &Choices, opts: &DraftOptions) -> EditPlan {
    // Order: project order, chosen opening shot first.
    let mut order: Vec<&MediaAsset> = visuals.to_vec();
    if let Some(open) = &choices.opening
        && let Some(pos) = order.iter().position(|a| &a.id == open)
    {
        let a = order.remove(pos);
        order.insert(0, a);
    }
    let base = base_duration_ms(&choices.pacing);
    // Long targets with few assets: cycle the assets instead of holding a still for ages.
    if let Some(t) = opts.target_duration_ms {
        let per_asset = t / order.len() as u64;
        if per_asset > 8000 {
            let wanted = (t / (base * 2)).max(order.len() as u64) as usize;
            let seq = order.clone();
            order = (0..wanted).map(|i| seq[i % seq.len()]).collect();
        }
    }
    let filters: Vec<Filter> = if choices.transition_style == "cinematic" {
        let mut f = vec![
            Filter::ColorGrade {
                brightness: 0.0,
                contrast: 1.1,
                saturation: 0.95,
            },
            Filter::Vignette { amount: 0.2 },
        ];
        if project.settings.aspect == AspectRatio::Landscape16x9 {
            f.push(Filter::Letterbox { aspect: 2.39 });
        }
        f
    } else {
        Vec::new()
    };
    let clips = order
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let dur = match (a.kind, a.duration_ms) {
                (MediaKind::Video, Some(d)) => d.min(base * 3 / 2).max(MIN_CLIP_MS),
                _ => base,
            };
            PlanClip {
                asset_id: a.id.clone(),
                duration_ms: Some(dur),
                role: Some(role_for(a)),
                motion_preset: (a.kind == MediaKind::Image).then(|| auto_preset(i, orientation(a)).to_string()),
                motion: None,
                transition: if i == 0 {
                    None
                } else {
                    style_transition(&choices.transition_style, i, base)
                },
                filters: filters.clone(),
            }
        })
        .collect();
    EditPlan {
        clips,
        music: music.map(|m| PlanMusic {
            asset_id: m.id.clone(),
            volume: Some(0.8),
        }),
    }
}

// ---------------------------------------------------------------------------
// Assembly
// ---------------------------------------------------------------------------

/// Scales `slots` to sum to `target` (each within `MIN_CLIP_MS..=caps[i]`).
fn fit_slots(slots: &mut Vec<u64>, caps: &mut Vec<u64>, target: u64, notes: &mut Vec<String>) {
    let max_clips = (target / MIN_CLIP_MS).max(1) as usize;
    if slots.len() > max_clips {
        notes.push(format!("target duration only fits {max_clips} clip(s); the rest were dropped"));
        slots.truncate(max_clips);
        caps.truncate(max_clips);
    }
    let sum: u64 = slots.iter().sum::<u64>().max(1);
    let scale = target as f64 / sum as f64;
    for (s, &cap) in slots.iter_mut().zip(caps.iter()) {
        *s = ((*s as f64 * scale).round() as u64).clamp(MIN_CLIP_MS, cap.max(MIN_CLIP_MS));
    }
    // Hand the rounding / clamping difference to the clips that can take it.
    loop {
        let sum: u64 = slots.iter().sum();
        if sum == target {
            return;
        }
        if sum < target {
            let pick = (0..slots.len())
                .filter(|&i| slots[i] < caps[i])
                .max_by_key(|&i| (caps[i] - slots[i], std::cmp::Reverse(i)));
            let Some(i) = pick else { break };
            slots[i] += (target - sum).min(caps[i] - slots[i]);
        } else {
            let pick = (0..slots.len())
                .filter(|&i| slots[i] > MIN_CLIP_MS)
                .max_by_key(|&i| (slots[i], std::cmp::Reverse(i)));
            let Some(i) = pick else { break };
            slots[i] -= (sum - target).min(slots[i] - MIN_CLIP_MS);
        }
    }
    notes.push("could not reach the exact target duration with the available clips".into());
}

/// Snaps slot boundaries (clip start times) to the nearest beat.
fn snap_to_beats(slots: &mut [u64], beats: &[u64], total: u64) {
    if slots.len() < 2 || beats.is_empty() {
        return;
    }
    let mut beats = beats.to_vec();
    beats.sort_unstable();
    let tolerance = total / slots.len() as u64 / 2;
    let mut starts: Vec<u64> = Vec::with_capacity(slots.len());
    let mut acc = 0;
    for s in slots.iter() {
        starts.push(acc);
        acc += s;
    }
    let mut prev = 0u64;
    for i in 1..starts.len() {
        let orig = starts[i];
        let lo = prev + MIN_CLIP_MS;
        let hi = total.saturating_sub(MIN_CLIP_MS * (starts.len() - i) as u64);
        let best = beats
            .iter()
            .copied()
            .filter(|&b| b >= lo && b <= hi)
            .min_by_key(|&b| (b.abs_diff(orig), b));
        starts[i] = match best {
            Some(b) if b.abs_diff(orig) <= tolerance => b,
            _ => orig.clamp(lo, hi.max(lo)),
        };
        prev = starts[i];
    }
    for i in 0..slots.len() {
        let end = if i + 1 < starts.len() { starts[i + 1] } else { total };
        slots[i] = end.saturating_sub(starts[i]);
    }
}

fn assemble(
    project: &Project,
    plan: &EditPlan,
    motions: Vec<MotionSpec>,
    choices: &Choices,
    opts: &DraftOptions,
    notes: &mut Vec<String>,
) -> Timeline {
    let base = base_duration_ms(&choices.pacing);
    let mut slots: Vec<u64> = plan
        .clips
        .iter()
        .map(|c| c.duration_ms.unwrap_or(base).clamp(MIN_CLIP_MS, MAX_CLIP_MS))
        .collect();
    let mut clips_plan: Vec<&PlanClip> = plan.clips.iter().collect();
    let mut motions = motions;
    if let Some(t) = opts.target_duration_ms {
        let mut caps: Vec<u64> = clips_plan
            .iter()
            .map(|c| match project.asset(&c.asset_id) {
                Some(a) if a.kind == MediaKind::Video => a.duration_ms.unwrap_or(MAX_CLIP_MS).min(MAX_CLIP_MS),
                _ => MAX_CLIP_MS,
            })
            .collect();
        fit_slots(&mut slots, &mut caps, t.max(MIN_CLIP_MS), notes);
        clips_plan.truncate(slots.len());
        motions.truncate(slots.len());
    }
    let total: u64 = slots.iter().sum();
    if choices.cut_on_beat {
        if opts.beats_ms.is_empty() {
            notes.push("music_sync=cut_on_beat but no beat grid was supplied; cuts are not snapped".into());
        } else {
            snap_to_beats(&mut slots, &opts.beats_ms, total);
        }
    }

    // Resolve transitions (overlap shortens the previous clip's slot, so
    // the previous clip is extended by the overlap to keep slot starts).
    let n = slots.len();
    let mut transitions: Vec<Option<Transition>> = vec![None; n];
    for i in 1..n {
        if let Some(pt) = clips_plan[i].transition {
            if pt.kind == TransitionKind::Cut {
                continue;
            }
            let want = pt.duration_ms.unwrap_or(500);
            let cap = (slots[i - 1].min(slots[i]) * 2 / 5).min(1500);
            let ms = want.min(cap);
            if ms >= 100 {
                transitions[i] = Some(Transition {
                    kind: pt.kind,
                    duration_ms: ms,
                });
            }
        }
    }
    let mut tl = Timeline::default();
    for i in 0..n {
        let pc = clips_plan[i];
        let asset = project.asset(&pc.asset_id);
        let overlap_next = transitions.get(i + 1).and_then(|t| *t).map(|t| t.duration_ms).unwrap_or(0);
        let mut dur = slots[i] + overlap_next;
        if let Some(a) = asset
            && a.kind == MediaKind::Video
            && let Some(vd) = a.duration_ms
            && dur > vd
        {
            notes.push(format!("clip `{}` shortened to the video length ({} ms)", a.name, vd));
            dur = vd.max(MIN_CLIP_MS.min(vd));
        }
        let mut clip = match asset {
            Some(a) => Clip::new(a, dur),
            None => continue,
        };
        clip.role = pc.role.unwrap_or_else(|| asset.map(role_for).unwrap_or_default());
        clip.motion = motions[i].clone();
        clip.filters = pc.filters.clone();
        clip.transition_in = transitions[i];
        tl.clips.push(clip);
    }
    if let Some(pm) = &plan.music
        && let Some(a) = project.asset(&pm.asset_id)
    {
        let mut ac = AudioClip::new(a);
        ac.volume = pm.volume.unwrap_or(0.8);
        let total = tl.duration_ms();
        ac.fade_out_ms = ac.fade_out_ms.min(total / 4);
        tl.music.push(ac);
    }
    tl
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::ScriptedLlm;
    use premiere_core::{SourceRef, no_progress};
    use std::sync::Mutex;

    fn asset(name: &str, kind: MediaKind, w: u32, h: u32, tags: &[&str]) -> MediaAsset {
        let mut a = MediaAsset::from_path(format!("/tmp/{name}")).unwrap();
        a.kind = kind;
        a.id = format!("id-{name}");
        a.width = Some(w);
        a.height = Some(h);
        a.tags = tags.iter().map(|s| s.to_string()).collect();
        a.source = SourceRef::local();
        a
    }

    fn project() -> Project {
        let mut p = Project::new("t");
        p.brief = "calm family trip memories".into();
        p.add_asset(asset("a.jpg", MediaKind::Image, 4000, 3000, &[]));
        p.add_asset(asset("b.jpg", MediaKind::Image, 3000, 4000, &["face"]));
        p.add_asset(asset("c.jpg", MediaKind::Image, 4000, 3000, &["aerial"]));
        p.add_asset(asset("d.jpg", MediaKind::Image, 4000, 3000, &[]));
        let mut v = asset("e.mp4", MediaKind::Video, 1920, 1080, &[]);
        v.duration_ms = Some(2000);
        p.add_asset(v);
        let mut m = asset("song.mp3", MediaKind::Audio, 0, 0, &[]);
        m.width = None;
        m.height = None;
        p.add_asset(m);
        p
    }

    fn director(llm: Option<Box<dyn LlmClient>>) -> Director {
        Director::new(llm, Arc::new(HeuristicDecisionProvider))
    }

    /// Comparable view of a timeline ignoring random ids.
    type Shape = (String, u64, MotionSpec, Option<Transition>, Vec<Filter>);
    fn shape(tl: &Timeline) -> Vec<Shape> {
        tl.clips
            .iter()
            .map(|c| {
                (
                    c.asset_id.clone(),
                    c.duration_ms,
                    c.motion.clone(),
                    c.transition_in,
                    c.filters.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn offline_planner_is_deterministic_and_sensible() {
        let p = project();
        let d = director(None);
        let a = d.draft(&p, &DraftOptions::default(), no_progress(), CancelToken::new()).unwrap();
        let b = d.draft(&p, &DraftOptions::default(), no_progress(), CancelToken::new()).unwrap();
        assert_eq!(shape(&a.timeline), shape(&b.timeline));
        assert_eq!(a.timeline.clips.len(), 5);
        // "calm" brief -> slow pacing -> 4500 ms images.
        assert!(a.decisions.iter().any(|d| d.option_id == "slow"));
        assert!(a.timeline.clips[..4].iter().all(|c| c.motion != MotionSpec::default()));
        // Varied motions.
        let names: std::collections::HashSet<_> = a.timeline.clips.iter().filter_map(|c| c.motion.name.clone()).collect();
        assert!(names.len() >= 4, "{names:?}");
        // Crossfades, none on the first clip, music is the audio asset.
        assert!(a.timeline.clips[0].transition_in.is_none());
        assert_eq!(a.timeline.clips[1].transition_in.unwrap().kind, TransitionKind::Crossfade);
        assert_eq!(a.timeline.music.len(), 1);
        assert_eq!(a.timeline.music[0].asset_id, "id-song.mp3");
        // Opening shot decision: the aerial asset wins and goes first.
        assert_eq!(a.timeline.clips[0].asset_id, "id-c.jpg");
        assert_eq!(a.timeline.clips[0].role, ClipRole::Aerial);
        // Video clip is capped at its length and keeps default motion.
        let v = a.timeline.clips.iter().find(|c| c.asset_id == "id-e.mp4").unwrap();
        assert!(v.duration_ms <= 2000 + 1500);
        assert_eq!(v.motion, MotionSpec::default());
    }

    #[test]
    fn offline_planner_respects_target_duration_and_beats() {
        let p = project();
        let beats: Vec<u64> = (1..40).map(|i| i * 500).collect();
        let opts = DraftOptions {
            target_duration_ms: Some(12_000),
            beats_ms: beats,
            per_clip_motion_llm: false,
        };
        let out = director(None).draft(&p, &opts, no_progress(), CancelToken::new()).unwrap();
        assert_eq!(out.timeline.duration_ms(), 12_000, "{:?}", out.notes);
        assert!(out.decisions.iter().any(|d| d.option_id == "cut_on_beat"));
        for i in 0..out.timeline.clips.len() {
            assert_eq!(out.timeline.clip_start_ms(i) % 500, 0, "clip {i} not on a beat");
        }
        // Different target, different length.
        let opts = DraftOptions {
            target_duration_ms: Some(20_000),
            ..Default::default()
        };
        let out = director(None).draft(&p, &opts, no_progress(), CancelToken::new()).unwrap();
        assert_eq!(out.timeline.duration_ms(), 20_000);
    }

    #[test]
    fn progress_stages_and_cancel() {
        let p = project();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let progress: Progress = Arc::new(move |u| {
            let mut g = s2.lock().unwrap();
            if g.last() != Some(&u.stage) {
                g.push(u.stage);
            }
        });
        director(None)
            .draft(&p, &DraftOptions::default(), progress, CancelToken::new())
            .unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["analyze", "decide", "plan", "motion", "assemble"]);
        let c = CancelToken::new();
        c.cancel();
        assert!(matches!(
            director(None).draft(&p, &DraftOptions::default(), no_progress(), c),
            Err(Error::Cancelled)
        ));
        assert!(
            director(None)
                .draft(&Project::new("empty"), &DraftOptions::default(), no_progress(), CancelToken::new())
                .is_err()
        );
    }

    #[test]
    fn llm_plan_with_invalid_ids_is_validated() {
        let p = project();
        let plan = json!({
            "clips": [
                {"asset_id": "id-d.jpg", "duration_ms": 999999, "role": "scene", "motion_preset": "pan_left",
                 "filters": [{"type":"vignette","amount":9.0}]},
                {"asset_id": "does-not-exist", "duration_ms": 2000},
                {"asset_id": "id-song.mp3", "duration_ms": 2000},
                {"asset_id": "id-a.jpg", "duration_ms": 10, "motion_preset": "warp_speed",
                 "motion": {"translate_x":[{"t":0,"value":-0.4},{"t":1,"value":0.4}]},
                 "transition": {"kind":"slide_left","duration_ms":400}}
            ],
            "music": {"asset_id": "id-a.jpg", "volume": 0.5}
        })
        .to_string();
        let llm = ScriptedLlm::new(&[&plan]);
        let out = Director::new(Some(Box::new(llm)), Arc::new(HeuristicDecisionProvider))
            .draft(&p, &DraftOptions::default(), no_progress(), CancelToken::new())
            .unwrap();
        let tl = &out.timeline;
        assert_eq!(tl.clips.len(), 2);
        assert_eq!(tl.clips[0].asset_id, "id-d.jpg");
        assert_eq!(
            tl.clips[0].duration_ms,
            MAX_CLIP_MS + tl.clips[1].transition_in.unwrap().duration_ms
        );
        assert_eq!(tl.clips[0].filters, vec![Filter::Vignette { amount: 1.0 }]);
        assert_eq!(tl.clips[0].motion.name.as_deref(), Some("pan_left"));
        // Custom motion wins, was sanitized to keep the frame covered.
        assert!(tl.clips[1].motion.sample(0.0).scale >= 1.8);
        assert_eq!(tl.clips[1].transition_in.unwrap().kind, TransitionKind::SlideLeft);
        assert!(tl.clips[1].duration_ms >= MIN_CLIP_MS);
        // Invalid music (not audio) ignored -> falls back to the audio asset.
        assert_eq!(tl.music[0].asset_id, "id-song.mp3");
        assert!(out.notes.iter().any(|n| n.contains("dropped 2")), "{:?}", out.notes);
    }

    #[test]
    fn llm_prompt_contains_decisions_and_failure_falls_back() {
        let p = project();
        let llm = Arc::new(ScriptedLlm::new(&["definitely not json"]));
        struct Shared(Arc<ScriptedLlm>);
        impl LlmClient for Shared {
            fn complete(&self, r: &LlmRequest) -> Result<String> {
                self.0.complete(r)
            }
        }
        let out = director(Some(Box::new(Shared(llm.clone()))))
            .draft(
                &p,
                &DraftOptions {
                    target_duration_ms: Some(10_000),
                    ..Default::default()
                },
                no_progress(),
                CancelToken::new(),
            )
            .unwrap();
        assert_eq!(out.timeline.duration_ms(), 10_000);
        assert!(out.notes.iter().any(|n| n.contains("local planner")), "{:?}", out.notes);
        let reqs = llm.requests.lock().unwrap();
        let first = &reqs[0];
        assert!(first.user_text.contains("pacing=slow"));
        assert!(first.user_text.contains("Target total duration: 10000"));
        assert!(first.system.contains("EditPlan"));
    }

    #[test]
    fn per_clip_llm_motion_uses_generate_motion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.png");
        image::RgbaImage::from_pixel(64, 48, image::Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        let mut p = Project::new("m");
        let mut a = MediaAsset::from_path(&path).unwrap();
        a.width = Some(64);
        a.height = Some(48);
        p.add_asset(a);
        let motion = r#"{"name":"llm motion","scale":[{"t":0,"value":1.3},{"t":1,"value":1.5}]}"#;
        let plan = r#"{"clips":[]}"#;
        // 1st reply: plan with no clips (-> local plan), 2nd: motion.
        let llm = ScriptedLlm::new(&[plan, motion]);
        let out = director(Some(Box::new(llm)))
            .draft(
                &p,
                &DraftOptions {
                    per_clip_motion_llm: true,
                    ..Default::default()
                },
                no_progress(),
                CancelToken::new(),
            )
            .unwrap();
        assert_eq!(out.timeline.clips[0].motion.name.as_deref(), Some("llm motion"));
    }

    #[test]
    fn presets_cover_the_frame() {
        for name in MOTION_PRESETS {
            for v in 0..3 {
                let m = motion_preset(name, v).unwrap();
                for i in 0..=20 {
                    let s = m.sample(i as f32 / 20.0);
                    assert!(s.scale >= 1.0 || *name == "static", "{name}: {s:?}");
                    if *name != "static" {
                        assert!(s.translate_x.abs() <= (s.scale - 1.0) / 2.0 + 0.02, "{name} {s:?}");
                        assert!(s.translate_y.abs() <= (s.scale - 1.0) / 2.0 + 0.02, "{name} {s:?}");
                    }
                }
            }
        }
        assert!(motion_preset("nope", 0).is_none());
    }
}
