//! Deterministic local decision rules (no network, no randomness).

use super::validate_decision;
use premiere_core::{Decision, DecisionProvider, DecisionRequest, Error, Result};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default)]
pub struct HeuristicDecisionProvider;

fn brief(ctx: &Value) -> String {
    ctx.get("brief").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase()
}

fn has_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

fn has_option(req: &DecisionRequest, id: &str) -> bool {
    req.options.iter().any(|o| o.id == id)
}

const FAST_WORDS: &[&str] = &[
    "fast",
    "energetic",
    "energy",
    "quick",
    "hype",
    "upbeat",
    "dynamic",
    "action",
    "party",
    "tiktok",
    "reel",
    "nhanh",
];
const SLOW_WORDS: &[&str] = &[
    "slow",
    "calm",
    "relax",
    "peaceful",
    "gentle",
    "nostalg",
    "emotional",
    "wedding",
    "memory",
    "memories",
    "chậm",
];
const CINEMA_WORDS: &[&str] = &["cinematic", "film", "movie", "trailer", "epic", "dramatic"];

/// Score of an asset as an opening shot (higher = better).
pub(crate) fn opening_score(asset: &Value) -> i64 {
    let mut s = 0i64;
    if let Some(tags) = asset.get("tags").and_then(Value::as_array) {
        for t in tags.iter().filter_map(Value::as_str) {
            let t = t.to_ascii_lowercase();
            if has_any(
                &t,
                &[
                    "hero",
                    "aerial",
                    "wide",
                    "establishing",
                    "landscape",
                    "sunrise",
                    "sunset",
                    "skyline",
                ],
            ) {
                s += 30;
            }
            if has_any(&t, &["face", "portrait", "close"]) {
                s += 10;
            }
            if has_any(&t, &["blurry", "dark", "bad"]) {
                s -= 40;
            }
        }
    }
    if asset.get("orientation").and_then(Value::as_str) == Some("landscape") {
        s += 5;
    }
    let px = asset.get("width").and_then(Value::as_u64).unwrap_or(0) * asset.get("height").and_then(Value::as_u64).unwrap_or(0);
    s += (px / 500_000).min(10) as i64;
    if asset.get("kind").and_then(Value::as_str) == Some("video") {
        s += 3;
    }
    s
}

impl HeuristicDecisionProvider {
    fn choose(&self, req: &DecisionRequest) -> (String, String, f32) {
        let ctx = &req.context;
        let text = brief(ctx);
        let first = req.options[0].id.clone();
        let pick = |id: &str, why: &str, conf: f32| -> Option<(String, String, f32)> {
            has_option(req, id).then(|| (id.to_string(), why.to_string(), conf))
        };
        let found = match req.topic.as_str() {
            "pacing" => {
                let target = ctx.get("target_duration_ms").and_then(Value::as_u64);
                let visuals = ctx.get("visual_asset_count").and_then(Value::as_u64).filter(|n| *n > 0);
                if has_any(&text, FAST_WORDS) {
                    pick("fast", "the brief asks for an energetic feel", 0.7)
                } else if has_any(&text, SLOW_WORDS) {
                    pick("slow", "the brief asks for a calm feel", 0.7)
                } else if let (Some(t), Some(n)) = (target, visuals) {
                    let per = t / n;
                    if per < 2200 {
                        pick("fast", "many assets for the target duration", 0.5)
                    } else if per > 5000 {
                        pick("slow", "few assets for the target duration", 0.5)
                    } else {
                        pick("medium", "balanced asset count for the target duration", 0.5)
                    }
                } else {
                    pick("medium", "no strong signal; balanced pacing", 0.4)
                }
            }
            "transition_style" => {
                if has_any(&text, CINEMA_WORDS) {
                    pick("cinematic", "cinematic wording in the brief", 0.7)
                } else if has_any(&text, FAST_WORDS) {
                    pick("dynamic", "energetic wording in the brief", 0.6)
                } else {
                    pick("clean", "crossfades suit most material", 0.5)
                }
            }
            "music_sync" => {
                let has_music = ctx.get("has_music").and_then(Value::as_bool).unwrap_or(false);
                let beats = ctx.get("beat_count").and_then(Value::as_u64).unwrap_or(0);
                if has_music && beats > 0 {
                    pick("cut_on_beat", "music with a known beat grid is present", 0.8)
                } else {
                    pick("free", "no beat grid available", 0.8)
                }
            }
            "ai_assets" => {
                if has_any(&text, &["overlay", "sticker", "graphic", "logo", "title card", "transparent"]) {
                    pick("generate_overlay", "the brief mentions graphic elements", 0.5)
                } else {
                    pick("none", "generated assets cost money and are not requested", 0.6)
                }
            }
            "opening_shot" => {
                let assets = ctx.get("assets").and_then(Value::as_array);
                let best = req
                    .options
                    .iter()
                    .enumerate()
                    .map(|(i, o)| {
                        let score = assets
                            .and_then(|a| a.iter().find(|x| x.get("id").and_then(Value::as_str) == Some(&o.id)))
                            .map(opening_score)
                            .unwrap_or(0);
                        (score, std::cmp::Reverse(i), o.id.clone())
                    })
                    .max();
                best.map(|(_, _, id)| (id, "best scoring candidate by tags, orientation and resolution".to_string(), 0.5))
            }
            _ => None,
        };
        found.unwrap_or((first, "no specific rule for this topic; first option".into(), 0.2))
    }
}

impl DecisionProvider for HeuristicDecisionProvider {
    fn id(&self) -> &'static str {
        "heuristic"
    }

    fn decide(&self, request: &DecisionRequest) -> Result<Decision> {
        if request.options.is_empty() {
            return Err(Error::Invalid("decision request has no options".into()));
        }
        let (option_id, rationale, confidence) = self.choose(request);
        let d = Decision {
            request_id: request.id.clone(),
            option_id,
            rationale,
            confidence,
            decided_by: self.id().into(),
        };
        validate_decision(request, &d)?;
        Ok(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decisions::{option, topics};
    use serde_json::json;

    fn req(topic: &str, opts: &[&str], ctx: Value) -> DecisionRequest {
        DecisionRequest {
            id: "r1".into(),
            topic: topic.into(),
            question: "?".into(),
            options: opts.iter().map(|o| option(o, o, "")).collect(),
            context: ctx,
        }
    }

    #[test]
    fn rules() {
        let h = HeuristicDecisionProvider;
        let d = h
            .decide(&req(
                topics::PACING,
                &["slow", "medium", "fast"],
                json!({"brief":"An energetic party reel"}),
            ))
            .unwrap();
        assert_eq!((d.option_id.as_str(), d.decided_by.as_str()), ("fast", "heuristic"));
        let d = h
            .decide(&req(topics::PACING, &["slow", "medium", "fast"], json!({"brief":"calm memories"})))
            .unwrap();
        assert_eq!(d.option_id, "slow");
        let d = h.decide(&req(topics::PACING, &["slow", "medium", "fast"], json!({}))).unwrap();
        assert_eq!(d.option_id, "medium");
        let d = h
            .decide(&req(
                topics::MUSIC_SYNC,
                &["cut_on_beat", "free"],
                json!({"has_music":true,"beat_count":12}),
            ))
            .unwrap();
        assert_eq!(d.option_id, "cut_on_beat");
        let d = h.decide(&req(topics::AI_ASSETS, &["generate_overlay", "none"], json!({}))).unwrap();
        assert_eq!(d.option_id, "none");
        let ctx = json!({"assets":[{"id":"a","tags":[]},{"id":"b","tags":["aerial"]}]});
        let d = h.decide(&req(topics::OPENING_SHOT, &["a", "b"], ctx)).unwrap();
        assert_eq!(d.option_id, "b");
        let d = h.decide(&req("weird", &["x", "y"], json!({}))).unwrap();
        assert_eq!(d.option_id, "x");
        assert!(h.decide(&req("weird", &[], json!({}))).is_err());
    }

    #[test]
    fn deterministic() {
        let h = HeuristicDecisionProvider;
        let r = req(topics::OPENING_SHOT, &["a", "b", "c"], json!({"assets":[]}));
        assert_eq!(h.decide(&r).unwrap(), h.decide(&r).unwrap());
        assert_eq!(h.decide(&r).unwrap().option_id, "a");
    }
}
