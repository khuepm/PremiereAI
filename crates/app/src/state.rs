//! Application state shared by every screen.
#![allow(dead_code)] // fields are consumed by the screens as they are implemented

use premiere_core::{AppConfig, Decision, ExportSettings, ProgressUpdate, Project};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Screen {
    /// 1. Ingest & Setup ("Media")
    Ingest,
    /// 2. AI Processing
    Processing,
    /// 3. Main Editor ("Timeline")
    Editor,
    /// Media library ("Assets")
    Assets,
    /// 4. Export & Reframe ("Exports")
    Export,
    /// AI Engine Preferences ("Settings")
    Settings,
}

impl Screen {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "ingest" | "media" => Self::Ingest,
            "processing" => Self::Processing,
            "editor" | "timeline" => Self::Editor,
            "assets" => Self::Assets,
            "export" | "exports" => Self::Export,
            "settings" | "preferences" => Self::Settings,
            _ => return None,
        })
    }
}

/// A long running background job (AI draft, export ...) surfaced in the UI.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub title: String,
    pub fraction: f32,
    pub stage: String,
    /// Chronological log lines.
    pub log: Vec<String>,
    pub finished: bool,
    pub error: Option<String>,
}

impl Job {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            fraction: 0.0,
            stage: String::new(),
            log: Vec::new(),
            finished: false,
            error: None,
        }
    }

    pub fn apply(&mut self, update: ProgressUpdate) {
        self.fraction = update.fraction;
        self.stage = update.stage;
        if !update.message.is_empty() {
            self.log.push(update.message);
        }
    }
}

/// Single source of truth for the UI. Held in an `Entity<AppState>`;
/// mutate it with `state.update(cx, |s, cx| { ...; cx.notify() })` and
/// screens re-render through `cx.observe(&state, ..)`.
pub struct AppState {
    pub screen: Screen,
    pub project: Project,
    pub project_path: Option<PathBuf>,
    /// True when the project has unsaved changes.
    pub dirty: bool,
    pub config: AppConfig,
    /// The AI draft / analysis job shown on the Processing screen.
    pub ai_job: Option<Job>,
    /// The export job shown on the Export screen.
    pub export_job: Option<Job>,
    /// Decisions taken by Jev / heuristics during the last AI draft.
    pub decisions: Vec<Decision>,
    pub export: ExportSettings,
    /// Last exported file, when any.
    pub last_export: Option<PathBuf>,
    pub playhead_ms: u64,
    pub playing: bool,
    pub selected_clip: Option<String>,
    /// Timeline zoom: pixels per second.
    pub timeline_zoom: f32,
    /// Latest status line from background services (imports, connections ...).
    pub notice: Option<String>,
    /// Log of AI prompt-bar activity, newest last.
    pub activity: Vec<String>,
    /// Pairing URL of the phone upload server while it is running.
    pub phone_pairing_url: Option<String>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            screen: Screen::Ingest,
            project: Project::new("Project Alpha"),
            project_path: None,
            dirty: false,
            config: AppConfig::load(),
            ai_job: None,
            export_job: None,
            decisions: Vec::new(),
            export: ExportSettings::default(),
            last_export: None,
            playhead_ms: 0,
            playing: false,
            selected_clip: None,
            timeline_zoom: 60.0,
            notice: None,
            activity: Vec::new(),
            phone_pairing_url: None,
        }
    }

    pub fn navigate(&mut self, screen: Screen, cx: &mut gpui::Context<Self>) {
        if self.screen != screen {
            self.screen = screen;
            cx.notify();
        }
    }
}
