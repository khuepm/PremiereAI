# Jev decision protocol

PremiereAI delegates *forks* in the editing process (pacing, which shot opens
the video, ...) to a [`DecisionProvider`](../crates/core/src/decision.rs).
Jev is an external decision service that implements one such provider over
HTTP.

> **Status: proposed protocol.** The real Jev API is not known to us. This
> document is the contract the client in `crates/ai/src/decisions/jev.rs`
> implements. All wire-format knowledge (URLs, body shape, response parsing)
> lives in the small `wire` module of that file (`decisions::jev_wire`), so
> adapting to the real API means editing that module only.

Chain used by the app (`decision_provider_from_config`):
**Jev -> configured LLM -> local heuristic**. Whatever fails (network, timeout,
HTTP error, malformed answer, unknown option) silently falls through to the
next provider; the final `Decision.decided_by` says who really answered
(`"jev"`, `"llm"`, `"heuristic"`).

## Configuration

`AppConfig.jev`:

| field | meaning |
|---|---|
| `enabled` | use Jev at all |
| `endpoint` | base URL, e.g. `https://jev.example.com` (no trailing path) |
| `api_token` | sent as `Authorization: Bearer <token>` (omitted when empty) |
| `timeout_secs` | overall budget for one decision incl. polling (0 = 20 s) |

## Endpoints

### `POST {endpoint}/v1/decisions`

Headers: `Authorization: Bearer <token>`, `Content-Type: application/json`,
`Accept: application/json`.

Body = `DecisionRequest`:

```json
{
  "id": "6b0c0f0e-2c1f-4c2e-9a53-0d9d3a1f1b11",
  "topic": "pacing",
  "question": "How fast should the edit cut between shots?",
  "options": [
    {"id": "slow",   "label": "Slow",   "description": "Long, calm shots (about 4-5 s)"},
    {"id": "medium", "label": "Medium", "description": "Balanced rhythm (about 3 s)"},
    {"id": "fast",   "label": "Fast",   "description": "Quick, energetic cuts (about 1.5-2 s)"}
  ],
  "context": {
    "brief": "A calm family trip to the coast",
    "target_duration_ms": 30000,
    "aspect": "16:9",
    "visual_asset_count": 12,
    "has_music": true,
    "beat_count": 64,
    "assets": [
      {"id": "a1", "name": "IMG_0001.jpg", "kind": "image", "width": 4000, "height": 3000,
       "orientation": "landscape", "tags": ["aerial"], "has_alpha": false}
    ]
  }
}
```

Synchronous answer, `200 OK`, body = `Decision`:

```json
{
  "request_id": "6b0c0f0e-2c1f-4c2e-9a53-0d9d3a1f1b11",
  "option_id": "slow",
  "rationale": "Calm brief, few assets for the length",
  "confidence": 0.82
}
```

Also accepted: the decision wrapped as `{ "decision": { ... } }`. Only
`option_id` is mandatory; `request_id` defaults to the request id, `rationale`
to empty and `confidence` to 0. `decided_by` is always set to `"jev"` by the
client.

`option_id` **must** be one of the offered `options[].id`; otherwise the answer
is rejected and the next provider in the chain decides.

### Asynchronous variant

When the decision needs time (a human or a longer pipeline), Jev may answer

```
202 Accepted
{"id": "job-9", "status": "pending"}
```

(`status` may also be `queued`, `processing` or `running`). The client then
polls `GET {endpoint}/v1/decisions/{id}` (same headers) every 500 ms until the
response is a decision (either shape above, optionally with
`"status": "decided"`) or the overall `timeout_secs` elapses (then the
fallback chain takes over). A poll answering `"status": "failed"` /
`"error"` / `"rejected"` / `"cancelled"` aborts immediately.

### Errors

Any non-2xx status is an error (`401/403` map to `Error::Auth`); there are no
client retries, the fallback chain is the recovery path.

## Decision topics

Sent by the AI director (`crates/ai/src/director.rs`). Option ids are stable.

| `topic` | question | option ids |
|---|---|---|
| `pacing` | How fast should the edit cut? | `slow`, `medium`, `fast` |
| `opening_shot` | Which asset opens the video? (asked only with >= 2 visual assets; up to 5 candidates, best first) | asset ids |
| `transition_style` | Which transition style fits? | `clean` (crossfades), `dynamic` (slides/wipes/zooms), `cinematic` (slow dissolves + filmic grade) |
| `music_sync` | Should cuts land on the beats? (asked only when the project has an audio asset) | `cut_on_beat`, `free` |
| `ai_assets` | Add an AI generated transparent overlay graphic? | `none`, `generate_overlay` |

New topics can be added without protocol changes: unknown topics are simply
options + context; the local heuristic picks the first option for topics it
does not know.

`context` is free-form JSON assembled by the director (see example above); a
decision service may use any of it and must ignore what it does not need.
