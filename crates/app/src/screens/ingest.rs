//! 1. Ingest & Setup (`ui/stitch_video/1._ingest_setup_desktop`).
//!
//! Drop zone (external file drops + file picker), cloud / device source
//! picker, music upload, "Recent Media" strip and the AI prompt bar that
//! starts a draft.

use crate::components::media_thumb::media_thumb;
use crate::components::{PromptBar, PromptSubmitted, headline, icon, icon_filled};
use crate::state::{AppState, Job, Screen};
use crate::theme;
use gpui::{
    BoxShadow, Context, Entity, EventEmitter, ExternalPaths, FontWeight, PathPromptOptions, SharedString, Window, div, point, prelude::*,
    px, relative,
};
use premiere_core::{MediaAsset, MediaKind};
use std::path::PathBuf;

/// Connection state of a media source shown in the "Link Cloud Drive" panel.
#[allow(dead_code)] // `Error` is reported by the coordinator
#[derive(Debug, Clone, PartialEq)]
pub enum SourceStatus {
    Disconnected,
    Connecting,
    /// Connected, optionally with the account / device name.
    Connected(Option<String>),
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceEntry {
    /// Matches `premiere_core::MediaSource::id` (`"google_drive"`, `"google_photos"`, `"phone"`, `"usb"`).
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub description: &'static str,
    pub status: SourceStatus,
}

/// Requests the coordinator (the code wiring backends to the UI) acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum IngestEvent {
    /// The user pressed "Connect" for a source (`SourceEntry::id`).
    ConnectSource(String),
    /// The user submitted a brief; `state.ai_job` has been created and the
    /// app navigated to the Processing screen.
    DraftRequested(String),
}

/// Result of importing local paths into the media bin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    pub duplicates: usize,
    pub skipped: usize,
}

impl ImportReport {
    pub fn summary(&self) -> Option<String> {
        if self.added + self.duplicates + self.skipped == 0 {
            return None;
        }
        let mut parts = vec![format!("Added {} file{}", self.added, if self.added == 1 { "" } else { "s" })];
        if self.duplicates > 0 {
            parts.push(format!("{} already in the bin", self.duplicates));
        }
        if self.skipped > 0 {
            parts.push(format!("{} unsupported skipped", self.skipped));
        }
        Some(parts.join(" · "))
    }
}

/// Expands directories (one level deep) and keeps files whose kind is
/// supported, optionally restricted to `only`.
pub fn collect_media(paths: &[PathBuf], only: Option<MediaKind>) -> (Vec<MediaAsset>, usize) {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(path) {
                let mut inner: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_file()).collect();
                inner.sort();
                files.extend(inner);
            }
        } else {
            files.push(path.clone());
        }
    }
    let mut skipped = 0;
    let mut assets = Vec::new();
    for file in files {
        match MediaAsset::from_path(file) {
            Ok(mut asset) if only.is_none_or(|k| k == asset.kind) => {
                if only == Some(MediaKind::Audio) {
                    asset.tags.push("music".into());
                }
                assets.push(asset);
            }
            _ => skipped += 1,
        }
    }
    (assets, skipped)
}

fn default_sources(state: &AppState) -> Vec<SourceEntry> {
    let google = if state.config.google.refresh_token.is_empty() {
        SourceStatus::Disconnected
    } else {
        let email = &state.config.google.account_email;
        SourceStatus::Connected((!email.is_empty()).then(|| email.clone()))
    };
    vec![
        SourceEntry {
            id: "google_drive",
            name: "Google Drive",
            icon: "add_to_drive",
            description: "Footage and music from your Drive folders",
            status: google.clone(),
        },
        SourceEntry {
            id: "google_photos",
            name: "Google Photos",
            icon: "photo_library",
            description: "Albums and recent photos & videos",
            status: google,
        },
        SourceEntry {
            id: "phone",
            name: "Phone",
            icon: "smartphone",
            description: "Pair over Wi-Fi with a QR code",
            status: SourceStatus::Disconnected,
        },
        SourceEntry {
            id: "usb",
            name: "USB device",
            icon: "usb",
            description: "Cameras, phones and drives plugged into this computer",
            status: SourceStatus::Disconnected,
        },
    ]
}

pub struct IngestScreen {
    state: Entity<AppState>,
    prompt: Entity<PromptBar>,
    sources: Vec<SourceEntry>,
    sources_open: bool,
    notice: Option<SharedString>,
}

impl EventEmitter<IngestEvent> for IngestScreen {}

impl IngestScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        if let Some(mode) = super::assets::demo::mode() {
            state.update(cx, |s, cx| {
                super::assets::demo::apply(s, mode);
                cx.notify();
            });
        }
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let prompt = cx.new(|cx| PromptBar::new("Ask AI to draft an edit from these clips...", None, cx));
        cx.subscribe(&prompt, |this, _, event: &PromptSubmitted, cx| {
            this.start_draft(event.0.clone(), cx)
        })
        .detach();
        let sources = default_sources(state.read(cx));
        Self {
            state,
            prompt,
            sources,
            sources_open: false,
            notice: None,
        }
    }

    #[allow(dead_code)] // integration API
    pub fn sources(&self) -> &[SourceEntry] {
        &self.sources
    }

    /// Stub: marks the source as connecting and emits
    /// [`IngestEvent::ConnectSource`]; the coordinator performs the actual
    /// connection and reports back with [`Self::set_source_status`].
    pub fn connect_source(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.sources.iter_mut().find(|s| s.id == id) else {
            return;
        };
        if matches!(source.status, SourceStatus::Connecting) {
            return;
        }
        source.status = SourceStatus::Connecting;
        cx.emit(IngestEvent::ConnectSource(id.to_string()));
        cx.notify();
    }

    #[allow(dead_code)] // integration API
    pub fn set_source_status(&mut self, id: &str, status: SourceStatus, cx: &mut Context<Self>) {
        if let Some(source) = self.sources.iter_mut().find(|s| s.id == id) {
            source.status = status;
            cx.notify();
        }
    }

    /// Adds local files / folders to the media bin. `only` restricts the
    /// accepted kind (the "Add music" button passes `Some(Audio)`).
    pub fn import_paths(&mut self, paths: Vec<PathBuf>, only: Option<MediaKind>, cx: &mut Context<Self>) -> ImportReport {
        let (assets, skipped) = collect_media(&paths, only);
        let mut report = ImportReport {
            skipped,
            ..Default::default()
        };
        self.state.update(cx, |s, cx| {
            for asset in assets {
                let before = s.project.assets.len();
                s.project.add_asset(asset);
                if s.project.assets.len() > before {
                    report.added += 1;
                } else {
                    report.duplicates += 1;
                }
            }
            if report.added > 0 {
                s.dirty = true;
            }
            cx.notify();
        });
        self.notice = report.summary().map(Into::into);
        cx.notify();
        report
    }

    fn browse(&mut self, only: Option<MediaKind>, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: only.is_none(),
            multiple: true,
            prompt: Some(
                if only == Some(MediaKind::Audio) {
                    "Add music"
                } else {
                    "Import media"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let paths = match rx.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(err)) => {
                    let msg: SharedString = format!("Could not open the file picker: {err}").into();
                    this.update(cx, |this, cx| {
                        this.notice = Some(msg);
                        cx.notify();
                    })
                    .ok();
                    return;
                }
                _ => return,
            };
            this.update(cx, |this, cx| {
                this.import_paths(paths, only, cx);
            })
            .ok();
        })
        .detach();
    }

    fn start_draft(&mut self, brief: String, cx: &mut Context<Self>) {
        if self.state.read(cx).project.assets.is_empty() {
            self.notice = Some("Add some media first, then describe the edit you want.".into());
            cx.notify();
            return;
        }
        self.state.update(cx, |s, cx| {
            s.project.brief = brief.clone();
            s.dirty = true;
            let mut job = Job::new("AI Draft");
            job.stage = "analyze".into();
            s.ai_job = Some(job);
            s.decisions.clear();
            s.navigate(Screen::Processing, cx);
            cx.notify();
        });
        self.notice = None;
        cx.emit(IngestEvent::DraftRequested(brief));
    }

    fn header(&self) -> impl IntoElement {
        let title_size = px(48.);
        div()
            .flex()
            .flex_col()
            .max_w(px(1024.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(14.))
                    .child(headline("1. Ingest &", title_size))
                    .child(headline("Setup", title_size).text_color(theme::primary())),
            )
            .child(
                div()
                    .mt_3()
                    .max_w(px(672.))
                    .text_size(px(18.))
                    .line_height(relative(1.55))
                    .text_color(theme::on_surface_variant())
                    .child(
                        "Ready your workspace. Drop your raw footage here and let AI analyze the depth, lighting, and key subjects for an effortless edit.",
                    ),
            )
    }

    fn zone_button(id: &'static str, icon_name: &'static str, text: &'static str, active: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .px_6()
            .py_3()
            .rounded(px(12.))
            .cursor_pointer()
            .bg(theme::surface_container_highest())
            .border_1()
            .border_color(if active {
                theme::primary().opacity(0.5)
            } else {
                theme::outline_variant().opacity(0.2)
            })
            .text_size(px(15.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::on_surface())
            .hover(|s| s.bg(theme::surface_bright()))
            .child(
                icon(icon_name)
                    .size(px(18.))
                    .text_color(if active { theme::primary() } else { theme::on_surface_variant() }),
            )
            .child(text)
    }

    fn drop_zone(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let upload_icon = div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(80.))
            .mb_6()
            .rounded_full()
            .bg(theme::primary_gradient())
            .shadow(vec![BoxShadow {
                color: theme::primary().opacity(0.3),
                offset: point(px(0.), px(0.)),
                blur_radius: px(40.),
                spread_radius: px(0.),
            }])
            .child(icon_filled("upload_file").size(px(36.)).text_color(theme::on_primary()));

        let buttons = div()
            .mt_8()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap_3()
            .child(
                Self::zone_button("browse-files", "folder_open", "Browse Files", false)
                    .on_click(cx.listener(|this, _, _, cx| this.browse(None, cx))),
            )
            .child(
                Self::zone_button("link-cloud", "cloud", "Link Cloud Drive", self.sources_open).on_click(cx.listener(|this, _, _, cx| {
                    this.sources_open = !this.sources_open;
                    cx.notify();
                })),
            )
            .child(
                Self::zone_button("add-music", "library_music", "Add Music", false)
                    .on_click(cx.listener(|this, _, _, cx| this.browse(Some(MediaKind::Audio), cx))),
            );

        div()
            .id("drop-zone")
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .min_h(px(400.))
            .rounded(theme::RADIUS_XL)
            .bg(theme::surface_container_low())
            .border_2()
            .border_dashed()
            .border_color(theme::outline_variant().opacity(0.5))
            .hover(|s| s.bg(theme::surface_container()))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::surface_container()).border_color(theme::primary().opacity(0.8)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import_paths(paths.paths().to_vec(), None, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .p_12()
                    .child(upload_icon)
                    .child(
                        div()
                            .mb_2()
                            .font_family(theme::FONT_HEADLINE)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(24.))
                            .child("Drag & Drop Media"),
                    )
                    .child(
                        div()
                            .max_w(px(384.))
                            .text_center()
                            .text_size(px(16.))
                            .line_height(relative(1.5))
                            .text_color(theme::on_surface_variant())
                            .child("Support for 4K ProRes, H.264, and RAW files. Your AI analysis will begin immediately upon upload."),
                    )
                    .child(buttons)
                    .when(self.sources_open, |d| d.child(self.sources_panel(cx)))
                    .when_some(self.notice.clone(), |d, notice| {
                        d.child(
                            div()
                                .mt_6()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(13.))
                                .text_color(theme::on_surface_variant())
                                .child(icon("info").size(px(16.)).text_color(theme::primary()))
                                .child(notice),
                        )
                    }),
            )
    }

    fn sources_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.sources.iter().map(|source| {
            let (status_text, status_color): (SharedString, _) = match &source.status {
                SourceStatus::Disconnected => ("Not connected".into(), theme::outline()),
                SourceStatus::Connecting => ("Connecting…".into(), theme::secondary()),
                SourceStatus::Connected(Some(who)) => (format!("Connected · {who}").into(), theme::success()),
                SourceStatus::Connected(None) => ("Connected".into(), theme::success()),
                SourceStatus::Error(err) => (err.clone().into(), theme::error()),
            };
            let id = source.id;
            let action = match source.status {
                SourceStatus::Connected(_) => div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::success())
                    .child(icon_filled("check_circle").size(px(16.)).text_color(theme::success()))
                    .child("Linked")
                    .into_any_element(),
                SourceStatus::Connecting => div()
                    .text_size(px(12.))
                    .text_color(theme::on_surface_variant())
                    .child("Waiting…")
                    .into_any_element(),
                _ => div()
                    .id(SharedString::from(format!("connect-{id}")))
                    .px_4()
                    .py(px(6.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(theme::primary().opacity(0.12))
                    .text_color(theme::primary())
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .hover(|s| s.bg(theme::primary().opacity(0.22)))
                    .child(if matches!(source.status, SourceStatus::Error(_)) {
                        "Retry"
                    } else {
                        "Connect"
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.connect_source(id, window, cx)))
                    .into_any_element(),
            };
            div()
                .flex()
                .items_center()
                .gap_3()
                .p_3()
                .rounded(px(12.))
                .hover(|s| s.bg(theme::surface_container_highest().opacity(0.6)))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(40.))
                        .rounded(px(10.))
                        .bg(theme::primary().opacity(0.1))
                        .child(icon(source.icon).text_color(theme::primary())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).child(source.name))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::on_surface_variant())
                                .truncate()
                                .child(source.description),
                        )
                        .child(
                            div()
                                .mt_1()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(11.))
                                .text_color(status_color)
                                .child(div().size(px(6.)).rounded_full().bg(status_color))
                                .child(status_text),
                        ),
                )
                .child(action)
        });
        div()
            .id("sources-panel")
            .mt_6()
            .w(px(460.))
            .max_w_full()
            .p_3()
            .rounded(theme::RADIUS_LG)
            .bg(theme::glass())
            .border_1()
            .border_color(theme::ghost_border())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .pt_1()
                    .pb_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::on_surface_variant())
                            .child("LINK A SOURCE"),
                    )
                    .child(
                        crate::components::icon_button("close-sources", "close").on_click(cx.listener(|this, _, _, cx| {
                            this.sources_open = false;
                            cx.notify();
                        })),
                    ),
            )
            .children(rows)
    }

    fn recent_media(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content_width = f32::from(window.viewport_size().width) - f32::from(theme::SIDEBAR_WIDTH) - 64.;
        let cols: usize = if content_width >= 960. { 5 } else { 4 };
        let assets = &self.state.read(cx).project.assets;
        let recent: Vec<&MediaAsset> = assets.iter().rev().take(cols - 1).collect();
        let tiles = recent.into_iter().enumerate().map(|(i, asset)| {
            let group = format!("recent-{i}");
            div()
                .id(SharedString::from(group.clone()))
                .group(SharedString::from(group.clone()))
                .relative()
                .w_full()
                .map(|mut d| {
                    d.style().aspect_ratio = Some(16. / 9.);
                    d
                })
                .rounded(px(12.))
                .border_1()
                .border_color(theme::outline_variant().opacity(0.1))
                .cursor_pointer()
                .child(media_thumb(asset, &group, px(12.)))
                .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.navigate(Screen::Assets, cx))))
        });
        let add_tile = div()
            .id("recent-add")
            .group("recent-add")
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .map(|mut d| {
                d.style().aspect_ratio = Some(16. / 9.);
                d
            })
            .rounded(px(12.))
            .border_1()
            .border_dashed()
            .border_color(theme::outline_variant().opacity(0.3))
            .cursor_pointer()
            .hover(|s| s.bg(theme::surface_container_low()))
            .child(
                icon("add")
                    .size(px(24.))
                    .group_hover("recent-add", |s| s.text_color(theme::primary())),
            )
            .on_click(cx.listener(|this, _, _, cx| this.browse(None, cx)));
        let count = assets.len();
        div()
            .mt_4()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_6()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_3()
                            .child(
                                div()
                                    .font_family(theme::FONT_HEADLINE)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(20.))
                                    .child("Recent Media"),
                            )
                            .when(count > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme::on_surface_variant())
                                        .child(format!("{count} in bin")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("view-library")
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(14.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::primary())
                            .hover(|s| s.opacity(0.8))
                            .child("View Library")
                            .child(icon("arrow_forward").size(px(14.)).text_color(theme::primary()))
                            .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.navigate(Screen::Assets, cx)))),
                    ),
            )
            .child(div().grid().grid_cols(cols as u16).gap_4().children(tiles).child(add_tile))
    }
}

impl Render for IngestScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .bg(theme::background())
            .child(
                div().id("ingest-scroll").size_full().overflow_y_scroll().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_8()
                        .min_h_full()
                        .p_8()
                        .pb(px(128.))
                        .child(self.header())
                        .child(self.drop_zone(cx))
                        .child(self.recent_media(window, cx)),
                ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_8()
                    .flex()
                    .justify_center()
                    .px_6()
                    .child(div().w_full().max_w(px(768.)).child(self.prompt.clone())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_media_filters_and_expands_dirs() {
        let dir = tempdir();
        for name in ["a.mp4", "b.png", "c.wav", "notes.txt"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let (all, skipped) = collect_media(std::slice::from_ref(&dir), None);
        assert_eq!(all.len(), 3);
        assert_eq!(skipped, 1);
        let (music, skipped) = collect_media(&[dir.join("a.mp4"), dir.join("c.wav")], Some(MediaKind::Audio));
        assert_eq!(music.len(), 1);
        assert_eq!(music[0].tags, vec!["music".to_string()]);
        assert_eq!(skipped, 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn report_summary() {
        assert_eq!(ImportReport::default().summary(), None);
        let r = ImportReport {
            added: 1,
            duplicates: 2,
            skipped: 0,
        };
        assert_eq!(r.summary().unwrap(), "Added 1 file · 2 already in the bin");
    }

    fn tempdir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("premiereai-ingest-test-{}", premiere_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
