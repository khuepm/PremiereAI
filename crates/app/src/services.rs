//! Bridges the UI to the blocking backend crates.
//!
//! Every backend call runs on its own OS thread (they are blocking and can
//! take minutes); progress and results are marshalled back to the GPUI
//! foreground through a channel and applied to [`AppState`].
#![allow(dead_code)]

use crate::state::{AppState, Job, Screen};
use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{App, Entity, Global};
use premiere_ai::{Director, DraftOptions, EditOp, ImageSize};
use premiere_core::{
    AppConfig, CancelToken, ItemPage, ListQuery, MediaAsset, MediaSource, OverlayLayer, Progress, ProgressUpdate, Project, SourceStatus,
};
use premiere_media_sources::SourceRegistry;
use std::path::PathBuf;
use std::sync::Arc;

/// Long-lived backend handles, stored as a GPUI global.
pub struct Services {
    pub sources: Arc<SourceRegistry>,
    pub engine: premiere_engine::Engine,
    preview_busy: bool,
    preview_queued: Option<PreviewRequest>,
    draft_cancel: Option<CancelToken>,
    export_cancel: Option<CancelToken>,
    source_cancel: Option<CancelToken>,
}

impl Global for Services {}

/// Creates the service layer. Call once at startup.
pub fn init(config: &AppConfig, cx: &mut App) {
    // Google credentials change on a worker thread after OAuth; persist them
    // straight to the config file (the in-memory copy is refreshed on completion).
    let persist = Box::new(|google: &premiere_core::GoogleConfig| {
        let mut config = AppConfig::load();
        config.google = google.clone();
        if let Err(err) = config.save() {
            log::error!("failed to persist Google credentials: {err}");
        }
    });
    cx.set_global(Services {
        sources: Arc::new(SourceRegistry::new(config, Some(persist))),
        engine: premiere_engine::Engine::new(),
        preview_busy: false,
        preview_queued: None,
        draft_cancel: None,
        export_cancel: None,
        source_cancel: None,
    });
}

enum Msg<T> {
    Progress(ProgressUpdate),
    Done(T),
}

/// Runs `work` on a dedicated thread. `on_progress` and `on_done` run on
/// the foreground with access to the app.
pub fn run_job<T: Send + 'static>(
    cx: &mut App,
    work: impl FnOnce(Progress) -> T + Send + 'static,
    on_progress: impl Fn(ProgressUpdate, &mut App) + 'static,
    on_done: impl FnOnce(T, &mut App) + 'static,
) {
    let (tx, mut rx) = mpsc::unbounded::<Msg<T>>();
    let progress_tx = tx.clone();
    let progress: Progress = Arc::new(move |update| {
        let _ = progress_tx.unbounded_send(Msg::Progress(update));
    });
    std::thread::Builder::new()
        .name("premiere-job".into())
        .spawn(move || {
            let result = work(progress);
            let _ = tx.unbounded_send(Msg::Done(result));
        })
        .expect("failed to spawn worker thread");
    cx.spawn(async move |cx| {
        let mut on_done = Some(on_done);
        while let Some(msg) = rx.next().await {
            let finished = matches!(msg, Msg::Done(_));
            let _ = cx.update(|cx| match msg {
                Msg::Progress(update) => on_progress(update, cx),
                Msg::Done(result) => {
                    if let Some(done) = on_done.take() {
                        done(result, cx)
                    }
                }
            });
            if finished {
                break;
            }
        }
    })
    .detach();
}

fn notice(state: &Entity<AppState>, text: impl Into<String>, cx: &mut App) {
    let text = text.into();
    state.update(cx, |s, cx| {
        s.notice = Some(text);
        cx.notify();
    });
}

pub fn imports_dir(provider: &str) -> PathBuf {
    AppConfig::data_dir().join("imports").join(provider)
}

// ---------------------------------------------------------------- media

/// Adds local files (dropped or browsed) to the media bin.
pub fn import_paths(state: &Entity<AppState>, paths: Vec<PathBuf>, cx: &mut App) {
    let state = state.clone();
    run_job(
        cx,
        move |_| {
            let mut assets = Vec::new();
            let mut skipped = 0usize;
            for path in expand_dirs(paths) {
                match MediaAsset::from_path(&path) {
                    Ok(mut asset) => {
                        crate::media::probe(&mut asset);
                        assets.push(asset);
                    }
                    Err(_) => skipped += 1,
                }
            }
            (assets, skipped)
        },
        |_, _| {},
        move |(assets, skipped), cx| add_assets(&state, assets, skipped, cx),
    );
}

fn expand_dirs(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = paths;
    stack.reverse();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                let mut children: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                children.sort();
                children.reverse();
                stack.extend(children);
            }
        } else {
            out.push(path);
        }
    }
    out
}

fn add_assets(state: &Entity<AppState>, assets: Vec<MediaAsset>, skipped: usize, cx: &mut App) {
    state.update(cx, |s, cx| {
        let added = assets.len();
        for asset in assets {
            s.project.add_asset(asset);
        }
        if added > 0 {
            s.dirty = true;
        }
        s.notice = Some(match (added, skipped) {
            (0, 0) => "Nothing to import".to_string(),
            (a, 0) => format!("Imported {a} file(s)"),
            (a, k) => format!("Imported {a} file(s), skipped {k} unsupported"),
        });
        cx.notify();
    });
}

/// Status of every media source, for the "Link Cloud Drive" panel.
pub fn source_statuses(cx: &App) -> Vec<(&'static str, &'static str, SourceStatus)> {
    cx.global::<Services>()
        .sources
        .all()
        .iter()
        .map(|s| (s.id(), s.display_name(), s.status()))
        .collect()
}

fn source_by_id(cx: &App, id: &str) -> Option<Arc<dyn MediaSource>> {
    cx.global::<Services>().sources.all().into_iter().find(|s| s.id() == id)
}

/// Runs a source's interactive connection flow (OAuth in the browser,
/// starting the phone pairing server ...). `on_done` receives the account /
/// pairing label on success or the error message.
pub fn connect_source(
    state: &Entity<AppState>,
    id: &str,
    on_done: impl FnOnce(Result<Option<String>, String>, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(source) = source_by_id(cx, id) else {
        on_done(Err("Unknown source".into()), cx);
        return;
    };
    let cancel = CancelToken::new();
    cx.global_mut::<Services>().source_cancel = Some(cancel.clone());
    let name = source.display_name();
    notice(state, format!("Connecting {name}…"), cx);
    let (state_p, state_d) = (state.clone(), state.clone());
    let registry = cx.global::<Services>().sources.clone();
    let worker_source = source.clone();
    run_job(
        cx,
        move |progress| worker_source.connect(progress, cancel),
        move |update, cx| notice(&state_p, update.message, cx),
        move |result, cx| {
            let pairing = registry.phone.pairing_url();
            let google = registry.google_auth.config();
            let is_phone = source.id() == registry.phone.id();
            state_d.update(cx, |s, cx| {
                s.config.google = google;
                s.phone_pairing_url = pairing.clone();
                s.notice = Some(match &result {
                    Ok(()) if is_phone => format!("Open {} on your phone to send photos", pairing.clone().unwrap_or_default()),
                    Ok(()) => format!("{name} connected"),
                    Err(err) => format!("{name}: {err}"),
                });
                cx.notify();
            });
            let outcome = match result {
                Ok(()) if is_phone => Ok(pairing),
                Ok(()) => Ok(match source.status() {
                    SourceStatus::Connected { account } => account,
                    _ => None,
                }),
                Err(err) => Err(err.to_string()),
            };
            if is_phone && outcome.is_ok() {
                watch_phone_uploads(&state_d, cx);
            }
            on_done(outcome, cx);
        },
    );
}

/// While the phone pairing server runs, moves files it receives into the
/// media bin every few seconds.
fn watch_phone_uploads(state: &Entity<AppState>, cx: &mut App) {
    let state = state.clone();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            let Ok(keep_going) = cx.update(|cx| {
                let phone = cx.global::<Services>().sources.phone.clone();
                if !phone.is_running() {
                    return false;
                }
                if phone.received_count() > 0 {
                    import_received_from_phone(&state, cx);
                }
                true
            }) else {
                break;
            };
            if !keep_going {
                break;
            }
        }
    })
    .detach();
}

fn import_received_from_phone(state: &Entity<AppState>, cx: &mut App) {
    let phone = cx.global::<Services>().sources.phone.clone();
    let dest = imports_dir(phone.id());
    // Listing and moving local files is quick; do it inline to avoid overlapping imports.
    let mut assets = Vec::new();
    if std::fs::create_dir_all(&dest).is_ok()
        && let Ok(page) = phone.list(&ListQuery::default())
    {
        for item in &page.items {
            if let Ok(mut asset) = phone.download(item, &dest, premiere_core::no_progress(), CancelToken::new()) {
                crate::media::probe(&mut asset);
                assets.push(asset);
            }
        }
    }
    if !assets.is_empty() {
        add_assets(state, assets, 0, cx);
    }
}

pub fn disconnect_source(state: &Entity<AppState>, id: &str, cx: &mut App) {
    let Some(source) = source_by_id(cx, id) else { return };
    let result = source.disconnect();
    let registry = cx.global::<Services>().sources.clone();
    state.update(cx, |s, cx| {
        s.config.google = registry.google_auth.config();
        s.phone_pairing_url = registry.phone.pairing_url();
        s.notice = Some(match result {
            Ok(()) => format!("{} disconnected", source.display_name()),
            Err(err) => err.to_string(),
        });
        cx.notify();
    });
}

/// Cancels a running connect / import.
pub fn cancel_source_job(cx: &mut App) {
    if let Some(cancel) = cx.global_mut::<Services>().source_cancel.take() {
        cancel.cancel();
    }
}

/// Maximum number of items pulled by one "import everything" action.
const IMPORT_LIMIT: usize = 200;

/// Imports media from a connected source into the media bin.
///
/// * Google Photos opens the Photos picker in the browser and imports the
///   user's selection.
/// * Other sources import their most recent items (up to [`IMPORT_LIMIT`]),
///   optionally from `container` (a Drive folder id, a local folder path ...).
pub fn import_from_source(state: &Entity<AppState>, id: &str, container: Option<String>, cx: &mut App) {
    let Some(source) = source_by_id(cx, id) else { return };
    let registry = cx.global::<Services>().sources.clone();
    let cancel = CancelToken::new();
    cx.global_mut::<Services>().source_cancel = Some(cancel.clone());
    let name = source.display_name();
    let is_photos = id == registry.photos.id();
    notice(state, format!("Importing from {name}…"), cx);
    let (state_p, state_d) = (state.clone(), state.clone());
    run_job(
        cx,
        move |progress| -> premiere_core::Result<Vec<MediaAsset>> {
            let dest = imports_dir(source.id());
            std::fs::create_dir_all(&dest)?;
            let mut session_to_delete = None;
            let container = if is_photos {
                let session = registry.photos.create_session(None)?;
                progress(ProgressUpdate::new(
                    0.0,
                    "pick",
                    "Choose photos in the browser window that just opened",
                ));
                if let Err(err) = open_in_browser(&session.picker_uri) {
                    progress(ProgressUpdate::new(
                        0.0,
                        "pick",
                        format!("Open this link to pick photos: {} ({err})", session.picker_uri),
                    ));
                }
                let session = registry.photos.wait_for_selection(&session, &progress, &cancel)?;
                session_to_delete = Some(session.id.clone());
                Some(session.id)
            } else {
                container
            };
            let mut items = Vec::new();
            let mut query = ListQuery {
                container,
                page_size: Some(100),
                ..Default::default()
            };
            loop {
                cancel.check()?;
                let ItemPage {
                    items: page,
                    next_page_token,
                } = source.list(&query)?;
                items.extend(page);
                if next_page_token.is_none() || items.len() >= IMPORT_LIMIT {
                    break;
                }
                query.page_token = next_page_token;
            }
            items.truncate(IMPORT_LIMIT);
            let total = items.len().max(1);
            let mut assets = Vec::new();
            for (i, item) in items.iter().enumerate() {
                cancel.check()?;
                progress(ProgressUpdate::new(
                    i as f32 / total as f32,
                    "download",
                    format!("Downloading {} ({}/{})", item.name, i + 1, items.len()),
                ));
                let mut asset = source.download(item, &dest, premiere_core::no_progress(), cancel.clone())?;
                crate::media::probe(&mut asset);
                assets.push(asset);
            }
            if let Some(session_id) = session_to_delete {
                let _ = registry.photos.delete_session(&session_id);
            }
            Ok(assets)
        },
        move |update, cx| notice(&state_p, update.message, cx),
        move |result, cx| match result {
            Ok(assets) => add_assets(&state_d, assets, 0, cx),
            Err(err) => notice(&state_d, format!("{name}: {err}"), cx),
        },
    );
}

fn open_in_browser(url: &str) -> std::io::Result<()> {
    let (program, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(target_os = "windows") {
        ("cmd", vec!["/C", "start", "", url])
    } else {
        ("xdg-open", vec![url])
    };
    std::process::Command::new(program).args(args).spawn().map(|_| ())
}

// ------------------------------------------------------------------- AI

/// Starts an AI draft of the whole timeline from the project's brief and
/// media bin, and shows the Processing screen.
pub fn start_ai_draft(state: &Entity<AppState>, cx: &mut App) {
    if let Some(previous) = cx.global_mut::<Services>().draft_cancel.take() {
        previous.cancel();
    }
    let cancel = CancelToken::new();
    cx.global_mut::<Services>().draft_cancel = Some(cancel.clone());
    let (project, config) = state.update(cx, |s, cx| {
        s.ai_job = Some(Job::new("AI Draft"));
        s.decisions.clear();
        s.screen = Screen::Processing;
        cx.notify();
        (s.project.clone(), s.config.clone())
    });
    let (state_p, state_d) = (state.clone(), state.clone());
    run_job(
        cx,
        move |progress| {
            let mut project = project;
            progress(ProgressUpdate::new(
                0.02,
                "analyze",
                format!("Analyzing {} media file(s)", project.assets.len()),
            ));
            crate::media::analyze_project(&mut project, &cancel);
            let beats_ms = crate::media::music_beats(&project);
            let llm = premiere_ai::optional_client_from_config(&config.llm);
            if llm.is_none() {
                progress(ProgressUpdate::new(
                    0.05,
                    "analyze",
                    "No LLM API key configured: using the built-in planner",
                ));
            }
            let director = Director::new(llm, premiere_ai::decision_provider_from_config(&config));
            let opts = DraftOptions {
                beats_ms,
                ..Default::default()
            };
            let outcome = director.draft(&project, &opts, progress, cancel);
            (project.assets, outcome)
        },
        move |update, cx| {
            state_p.update(cx, |s, cx| {
                if let Some(job) = s.ai_job.as_mut() {
                    job.apply(update);
                }
                cx.notify();
            })
        },
        move |(assets, outcome), cx| {
            state_d.update(cx, |s, cx| {
                // Keep probing results (durations, dimensions, thumbnails).
                for analyzed in assets {
                    if let Some(asset) = s.project.assets.iter_mut().find(|a| a.id == analyzed.id) {
                        *asset = analyzed;
                    }
                }
                let job = s.ai_job.get_or_insert_with(|| Job::new("AI Draft"));
                match outcome {
                    Ok(outcome) => {
                        s.project.timeline = outcome.timeline;
                        s.decisions = outcome.decisions;
                        job.log.extend(outcome.notes);
                        job.fraction = 1.0;
                        job.stage = "done".into();
                        s.playhead_ms = 0;
                        s.selected_clip = None;
                        s.dirty = true;
                    }
                    Err(premiere_core::Error::Cancelled) => job.error = Some("Cancelled".into()),
                    Err(err) => job.error = Some(err.to_string()),
                }
                job.finished = true;
                cx.notify();
            })
        },
    );
}

pub fn cancel_ai_draft(cx: &mut App) {
    if let Some(cancel) = cx.global_mut::<Services>().draft_cancel.take() {
        cancel.cancel();
    }
}

/// Interprets a prompt-bar instruction and applies it to the timeline.
pub fn run_prompt(state: &Entity<AppState>, text: String, cx: &mut App) {
    let (project, config, selected) = state.update(cx, |s, cx| {
        s.activity.push(format!("You: {text}"));
        cx.notify();
        (s.project.clone(), s.config.clone(), s.selected_clip.clone())
    });
    let state = state.clone();
    run_job(
        cx,
        move |_| {
            let llm = premiere_ai::optional_client_from_config(&config.llm);
            premiere_ai::interpret_command(llm.as_deref(), &project, selected.as_deref(), &text)
        },
        |_, _| {},
        move |result, cx| match result {
            Ok(ops) => apply_edit_ops(&state, ops, cx),
            Err(err) => state.update(cx, |s, cx| {
                s.activity.push(format!("AI: {err}"));
                cx.notify();
            }),
        },
    );
}

fn apply_edit_ops(state: &Entity<AppState>, ops: Vec<EditOp>, cx: &mut App) {
    let pending: Vec<EditOp> = premiere_ai::pending_actions(&ops).into_iter().cloned().collect();
    state.update(cx, |s, cx| {
        let log = premiere_ai::apply_ops(&mut s.project, &ops);
        if !log.is_empty() {
            s.dirty = true;
        }
        s.activity.extend(log.into_iter().map(|l| format!("AI: {l}")));
        cx.notify();
    });
    for op in pending {
        match op {
            EditOp::GenerateOverlay { clip_id, prompt } => generate_overlay(state, clip_id, prompt, cx),
            EditOp::Redraft { brief } => {
                state.update(cx, |s, _| s.project.brief = brief);
                start_ai_draft(state, cx);
            }
            _ => {}
        }
    }
}

/// Generates a transparent-background image and layers it over a clip.
pub fn generate_overlay(state: &Entity<AppState>, clip_id: String, prompt: String, cx: &mut App) {
    let config = state.update(cx, |s, cx| {
        s.activity.push(format!("AI: generating overlay “{prompt}”…"));
        cx.notify();
        s.config.clone()
    });
    let state = state.clone();
    run_job(
        cx,
        move |_| {
            let dest = AppConfig::data_dir().join("generated");
            std::fs::create_dir_all(&dest)?;
            premiere_ai::generate_transparent_image(&config.llm, &prompt, ImageSize::Auto, &dest)
        },
        |_, _| {},
        move |result: premiere_core::Result<MediaAsset>, cx| {
            state.update(cx, |s, cx| {
                match result {
                    Ok(asset) => {
                        let asset_id = s.project.add_asset(asset);
                        if let Some(clip) = s.project.timeline.clips.iter_mut().find(|c| c.id == clip_id) {
                            clip.overlays.push(OverlayLayer {
                                id: premiere_core::new_id(),
                                asset_id,
                                motion: Default::default(),
                            });
                            s.activity.push(format!("AI: overlay added to “{}”", clip.label));
                        } else {
                            s.activity.push("AI: overlay added to the media bin".into());
                        }
                        s.dirty = true;
                    }
                    Err(err) => s.activity.push(format!("AI: could not generate the overlay: {err}")),
                }
                cx.notify();
            })
        },
    );
}

// ---------------------------------------------------------------- render

/// A rendered preview frame (RGBA8).
pub struct PreviewFrame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub time_ms: u64,
}

type PreviewCallback = Box<dyn FnOnce(PreviewFrame, &mut App)>;

struct PreviewRequest {
    project: Project,
    time_ms: u64,
    width: u32,
    height: u32,
    on_frame: PreviewCallback,
}

/// Renders one preview frame of `project` off the UI thread. Requests are
/// coalesced: while a frame is rendering only the latest request is kept.
pub fn request_preview(
    project: Project,
    time_ms: u64,
    width: u32,
    height: u32,
    on_frame: impl FnOnce(PreviewFrame, &mut App) + 'static,
    cx: &mut App,
) {
    let request = PreviewRequest {
        project,
        time_ms,
        width,
        height,
        on_frame: Box::new(on_frame),
    };
    let services = cx.global_mut::<Services>();
    if services.preview_busy {
        services.preview_queued = Some(request);
        return;
    }
    services.preview_busy = true;
    run_preview(request, cx);
}

fn run_preview(request: PreviewRequest, cx: &mut App) {
    let engine = cx.global::<Services>().engine.clone();
    let PreviewRequest {
        project,
        time_ms,
        width,
        height,
        on_frame,
    } = request;
    run_job(
        cx,
        move |_| engine.render_frame(&project, time_ms, width, height),
        |_, _| {},
        move |result, cx| {
            match result {
                Ok(image) => {
                    let (width, height) = image.dimensions();
                    on_frame(
                        PreviewFrame {
                            rgba: image.into_raw(),
                            width,
                            height,
                            time_ms,
                        },
                        cx,
                    );
                }
                Err(err) => log::warn!("preview render failed: {err}"),
            }
            let services = cx.global_mut::<Services>();
            match services.preview_queued.take() {
                Some(next) => run_preview(next, cx),
                None => services.preview_busy = false,
            }
        },
    );
}

/// Exports the project to `output` with the settings in `state.export`.
pub fn start_export(state: &Entity<AppState>, output: PathBuf, cx: &mut App) {
    if let Some(previous) = cx.global_mut::<Services>().export_cancel.take() {
        previous.cancel();
    }
    let cancel = CancelToken::new();
    cx.global_mut::<Services>().export_cancel = Some(cancel.clone());
    let engine = cx.global::<Services>().engine.clone();
    let (project, settings) = state.update(cx, |s, cx| {
        s.export_job = Some(Job::new("Export"));
        s.last_export = None;
        cx.notify();
        (s.project.clone(), s.export.clone())
    });
    let (state_p, state_d) = (state.clone(), state.clone());
    let out = output.clone();
    run_job(
        cx,
        move |progress| engine.export(&project, &settings, &out, progress, cancel),
        move |update, cx| {
            state_p.update(cx, |s, cx| {
                if let Some(job) = s.export_job.as_mut() {
                    job.apply(update);
                }
                cx.notify();
            })
        },
        move |result, cx| {
            state_d.update(cx, |s, cx| {
                let job = s.export_job.get_or_insert_with(|| Job::new("Export"));
                match result {
                    Ok(report) => {
                        job.fraction = 1.0;
                        job.stage = "done".into();
                        job.log.push(format!(
                            "Exported {}x{} in {:.1}s ({:.0} fps, {}, {:.1} MB)",
                            report.width,
                            report.height,
                            report.elapsed.as_secs_f64(),
                            report.render_fps,
                            report.encoder,
                            report.output_bytes as f64 / 1_048_576.0
                        ));
                        s.last_export = Some(output);
                    }
                    Err(premiere_core::Error::Cancelled) => job.error = Some("Cancelled".into()),
                    Err(err) => job.error = Some(err.to_string()),
                }
                job.finished = true;
                cx.notify();
            })
        },
    );
}

pub fn cancel_export(cx: &mut App) {
    if let Some(cancel) = cx.global_mut::<Services>().export_cancel.take() {
        cancel.cancel();
    }
}

// -------------------------------------------------------------- project

pub fn save_project(state: &Entity<AppState>, path: Option<PathBuf>, cx: &mut App) {
    state.update(cx, |s, cx| {
        let Some(path) = path.or_else(|| s.project_path.clone()) else {
            return;
        };
        match s.project.save(&path) {
            Ok(()) => {
                s.project_path = Some(path);
                s.dirty = false;
                s.notice = Some("Project saved".into());
            }
            Err(err) => s.notice = Some(format!("Could not save: {err}")),
        }
        cx.notify();
    });
}

pub fn open_project(state: &Entity<AppState>, path: PathBuf, cx: &mut App) {
    state.update(cx, |s, cx| {
        match Project::load(&path) {
            Ok(project) => {
                s.project = project;
                s.project_path = Some(path);
                s.dirty = false;
                s.playhead_ms = 0;
                s.selected_clip = None;
                s.screen = Screen::Editor;
            }
            Err(err) => s.notice = Some(format!("Could not open: {err}")),
        }
        cx.notify();
    });
}
