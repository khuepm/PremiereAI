# AI layer (`crates/ai`)

All APIs are blocking (`ureq`); call them from a background executor. Every
network client has an overridable base URL, retries 429/5xx/transport errors
with exponential backoff, maps 401/403 to `Error::Auth`, and never logs or
`Debug`-prints API keys.

## Features

| Feature | Entry point | Needs |
|---|---|---|
| LLM clients | `client_from_config(&LlmConfig)`, `AnthropicClient`, `OpenAiClient`, `complete_json` | key of the selected provider |
| Motion for an image | `generate_motion(client, image, instruction, duration_ms, aspect)` | LLM |
| Transparent-background image | `generate_transparent_image(&LlmConfig, prompt, size, dest_dir)` | **OpenAI key** |
| SVG overlay (Claude-side alternative) | `generate_svg_overlay(client, prompt)` | any LLM |
| Decisions | `decision_provider_from_config(&AppConfig)` (Jev -> LLM -> heuristic) | nothing (degrades gracefully) |
| AI director | `Director::new(llm, decisions).draft(...)` | nothing for the offline planner; LLM optional |
| Prompt-bar commands | `interpret_command(client, project, selected, text)` + `apply_ops` | nothing (keyword fallback); LLM optional |

### Keys and endpoints

* `LlmConfig.anthropic_api_key` / `anthropic_model` (default `claude-sonnet-5-5`), base URL `https://api.anthropic.com` (override with `ANTHROPIC_BASE_URL`).
* `LlmConfig.openai_api_key` / `openai_model` / `openai_image_model` (default `gpt-image-1`), base URL `https://api.openai.com` (override with `OPENAI_BASE_URL`).
* A missing key gives `Error::NotConfigured`; use `optional_client_from_config` to get `None` instead and let the offline paths take over.
* **Claude has no image generation.** Transparent PNG generation always uses the OpenAI key, whichever provider is selected for reasoning. With Claude as the reasoning model, `generate_svg_overlay` lets Claude author an SVG overlay with a transparent background instead; rasterizing it (for example with the `resvg` crate) is left to the app. The SVG is validated: no scripts, event handlers, external references or `<image>`/`<foreignObject>`, and no background on the root element.

### Strict JSON

When `LlmRequest.json_schema` is set:

* OpenAI: `response_format: json_schema` is sent.
* Anthropic: the schema is appended to the system prompt as an output-format instruction.
* In both cases the reply is extracted robustly (fenced blocks, leading/trailing prose), checked against the schema's `type`/`required`, and re-asked **once** with the parse error fed back. `complete_json::<T>` adds the same single retry for type mismatches.
* `gpt-5` / `o*` models receive no `temperature` (they reject it).

### Motion generation

The system prompt documents the `MotionSpec` JSON (copied from the doc comments of `premiere-core`: normalized `t`, `scale` 1.0 = aspect-fill, translation as a fraction of the frame, rotation in degrees clockwise) with four examples. The source image is downscaled to at most 768 px and sent as JPEG so the model sees the composition. `sanitize_motion` then clamps (scale 0.5..3, translate +-1, rotation +-180, opacity 0..1), sorts and de-duplicates keyframes, caps tracks at 32 keyframes and raises `scale` wherever translation or rotation would reveal the background (unless opacity is animated, which marks overlay/fade use). Presets (`motion_preset`, `MOTION_PRESETS`) are built the same way.

### AI director

Stages reported through `Progress`: `analyze` -> `decide` -> `plan` -> `motion` -> `assemble`.

1. **analyze**: summarizes assets (kind, size, orientation, tags, name).
2. **decide**: asks the `DecisionProvider` about `pacing`, `opening_shot`, `transition_style`, `music_sync`, `ai_assets` (see [jev-protocol.md](jev-protocol.md)). A provider failure or unknown option falls back to the local heuristic and adds a note.
3. **plan**: with an LLM, requests an `EditPlan` JSON (ordered asset ids, durations, roles, motion preset or custom `MotionSpec`, transition, filters, music + volume) constrained by the decisions, target duration and brief; the plan is validated (unknown ids dropped, durations clamped to 0.6..15 s, filters clamped, at least one clip). Without an LLM, or if the LLM fails, a deterministic local planner builds it: varied Ken Burns style motions, orientation aware, crossfades per style, first audio asset as music at 80 %.
4. **motion**: custom/preset motions are sanitized; with `per_clip_motion_llm` each image clip gets its own `generate_motion` call (falls back to a preset on error).
5. **assemble**: scales clip lengths to `target_duration_ms` exactly (videos are capped at their length), snaps clip start times to `beats_ms` when `music_sync` = `cut_on_beat`, resolves transition overlaps and builds the `Timeline`.

`ai_assets = generate_overlay` is reported as a note; the app then calls `generate_transparent_image` (it needs the OpenAI key and costs money) and attaches the asset as an `OverlayLayer`.

### Prompt-bar commands

`interpret_command` returns `Vec<EditOp>`; `apply_ops` mutates the timeline and returns a log. `GenerateOverlay` and `Redraft` are never applied; they are logged as `Pending: ...` and available through `pending_actions(&ops)`. Unknown clip ids are dropped and parameters clamped. Without an LLM (or when it fails with anything but an auth error) a keyword interpreter handles phrases such as "slower", "remove", "crossfade", "black and white", "zoom in", "pan left", "vignette", "mute", "volume 30%", "move to start".

## Costs and latency (rough, check provider pricing)

* Decisions: 3-5 tiny calls per draft (skipped when Jev answers; heuristics are free).
* Edit plan: one call, a few thousand input tokens (asset summaries), 1-4k output tokens; typically 3-15 s.
* Motion per clip: one call with a <= 768 px JPEG (~ 1k image tokens); 2-6 s each, so `per_clip_motion_llm` on 30 clips is a minute or more and 30 requests. Off by default.
* Prompt-bar command: one small call, 1-4 s.
* Transparent image: one image generation (`gpt-image-1`, roughly 4-6 cents at 1024x1024 medium quality, 20-60 s).
* The offline paths cost nothing and finish instantly.

## Privacy

Nothing leaves the machine unless a key / Jev endpoint is configured. When it is:

* Images are **downscaled to <= 768 px JPEG** and sent to the selected provider (Anthropic or OpenAI) only for motion generation; originals and videos are never uploaded.
* Edit planning, decisions and commands send asset *metadata* (names, kind, size, tags) and the brief, never pixels. Asset names can contain personal information; rename before sharing sensitive material.
* The same metadata is sent to the Jev endpoint if enabled.
* Image prompts for transparent generation go to OpenAI.
* Keys are only sent to their own provider as headers and are never written to logs or `Debug` output.
