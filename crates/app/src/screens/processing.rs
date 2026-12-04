//! 2. AI Processing (`ui/stitch_video/2._ai_processing_desktop`).
//!
//! Driven by `state.ai_job` and `state.decisions`. The five pipeline
//! stages (analyze → plan → decide → motion → assemble) are shown as a
//! bento grid; the overall headline, waveform and ring animate while the
//! job runs.

use crate::components::media_thumb::{placeholder, preview_path};
use crate::components::{headline, icon, icon_filled, primary_button};
use crate::state::{AppState, Job, Screen};
use crate::theme;
use gpui::{
    Animation, AnimationExt as _, BoxShadow, Context, Entity, EventEmitter, FontWeight, Hsla, ObjectFit, SharedString, Window, div, img,
    point, prelude::*, pulsating_between, px, relative,
};
use std::time::{Duration, Instant};

/// Requests for the coordinator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessingEvent {
    /// The user pressed "Cancel Processing" (the job is already marked as cancelled).
    CancelRequested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageState {
    Done,
    Active,
    Pending,
}

pub struct StageInfo {
    /// Canonical `Job::stage` value for this stage.
    #[allow(dead_code)]
    pub key: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub headline: &'static str,
}

pub const STAGES: [StageInfo; 5] = [
    StageInfo {
        key: "analyze",
        title: "Clip Analysis",
        icon: "face",
        headline: "AI is analyzing",
    },
    StageInfo {
        key: "plan",
        title: "Edit Planning",
        icon: "psychology",
        headline: "AI is planning your edit",
    },
    StageInfo {
        key: "decide",
        title: "Jev Decisions",
        icon: "hub",
        headline: "Jev is weighing creative decisions",
    },
    StageInfo {
        key: "motion",
        title: "Motion Design",
        icon: "animation",
        headline: "Generating motion & effects",
    },
    StageInfo {
        key: "assemble",
        title: "Assembly",
        icon: "view_timeline",
        headline: "Assembling your timeline",
    },
];

/// Index into [`STAGES`] for a job's `stage` string, falling back to the
/// overall `fraction` when the stage is not recognised.
pub fn stage_index(stage: &str, fraction: f32) -> usize {
    let s = stage.to_ascii_lowercase();
    let by_name = [
        &["analy", "scan", "detect", "probe"][..],
        &["plan", "brief", "script"][..],
        &["decid", "decision", "jev"][..],
        &["motion", "effect", "generat", "image"][..],
        &["assembl", "timeline", "render", "finish"][..],
    ]
    .iter()
    .position(|keys| keys.iter().any(|k| s.contains(k)));
    by_name.unwrap_or_else(|| ((fraction.clamp(0.0, 1.0) * STAGES.len() as f32) as usize).min(STAGES.len() - 1))
}

/// State and progress (`0..=1`) of stage `index` for `job`.
pub fn stage_progress(job: &Job, index: usize) -> (StageState, f32) {
    if job.finished {
        return (StageState::Done, 1.0);
    }
    let current = stage_index(&job.stage, job.fraction);
    let n = STAGES.len() as f32;
    if index < current {
        (StageState::Done, 1.0)
    } else if index > current {
        (StageState::Pending, 0.0)
    } else {
        let local = (job.fraction * n - index as f32).clamp(0.0, 1.0);
        (StageState::Active, local)
    }
}

fn stage_color(index: usize) -> Hsla {
    match index % 3 {
        0 => theme::primary(),
        1 => theme::secondary(),
        _ => theme::tertiary(),
    }
}

/// Human friendly option id: `"fast_cuts"` → `"Fast cuts"`.
fn pretty(id: &str) -> String {
    let s = id.replace(['_', '-'], " ");
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub struct ProcessingScreen {
    state: Entity<AppState>,
    started: Option<Instant>,
}

impl EventEmitter<ProcessingEvent> for ProcessingScreen {}

impl ProcessingScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, state, cx| {
            match state.read(cx).ai_job.as_ref() {
                None => this.started = None,
                Some(job) if job.fraction <= 0.0 && !job.finished => this.started = Some(Instant::now()),
                Some(_) => {
                    this.started.get_or_insert_with(Instant::now);
                }
            }
            cx.notify();
        })
        .detach();
        Self { state, started: None }
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            if let Some(job) = s.ai_job.as_mut()
                && !job.finished
                && job.error.is_none()
            {
                job.error = Some("Cancelled by user".into());
                job.log.push("Processing cancelled".into());
                cx.notify();
            }
        });
        cx.emit(ProcessingEvent::CancelRequested);
    }

    fn go(&self, screen: Screen, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.navigate(screen, cx));
    }

    fn eta(&self, job: &Job) -> String {
        match self.started {
            Some(start) if job.fraction > 0.02 && job.fraction < 1.0 => {
                let elapsed = start.elapsed().as_secs_f32();
                let remaining = (elapsed * (1.0 - job.fraction) / job.fraction).round() as u64;
                if remaining < 2 {
                    "Almost there…".into()
                } else if remaining < 90 {
                    format!("Estimated completion in {remaining} seconds")
                } else {
                    format!("Estimated completion in {} minutes", remaining.div_ceil(60))
                }
            }
            _ => "Estimating time remaining…".into(),
        }
    }

    fn visualizer(&self, animate: bool) -> impl IntoElement {
        // (height in px, colour, opacity) from the mockup.
        let bars: [(f32, Hsla, f32); 13] = [
            (32., theme::primary(), 0.2),
            (64., theme::primary(), 0.4),
            (96., theme::primary(), 0.6),
            (128., theme::primary(), 1.0),
            (80., theme::secondary(), 1.0),
            (112., theme::primary(), 1.0),
            (56., theme::primary(), 0.6),
            (40., theme::primary(), 0.3),
            (64., theme::primary(), 0.2),
            (112., theme::secondary(), 0.6),
            (128., theme::primary(), 1.0),
            (48., theme::primary(), 0.4),
            (24., theme::primary(), 0.2),
        ];
        let bars = bars.into_iter().enumerate().map(move |(i, (h, color, alpha))| {
            let bar = div().w(px(6.)).h(px(h)).rounded_full().bg(color.opacity(alpha));
            if animate {
                let phase = i as f32 * 0.37;
                bar.with_animation(
                    ("wave-bar", i),
                    Animation::new(Duration::from_millis(1400)).repeat(),
                    move |bar, t| {
                        let wave = ((t + phase) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                        bar.h(px((h * (0.45 + 0.55 * wave)).max(8.)))
                    },
                )
                .into_any_element()
            } else {
                bar.opacity(0.5).into_any_element()
            }
        });
        let ring = div()
            .size(px(300.))
            .rounded_full()
            .border_1()
            .border_color(theme::primary().opacity(0.2));
        let ring = if animate {
            ring.with_animation("ping-ring", Animation::new(Duration::from_millis(2000)).repeat(), |ring, t| {
                let size = 260. + 120. * t;
                ring.size(px(size)).opacity(0.35 * (1.0 - t))
            })
            .into_any_element()
        } else {
            ring.opacity(0.2).into_any_element()
        };
        div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(px(300.))
            .child(div().absolute().inset_0().flex().items_center().justify_center().child(ring))
            .child(div().flex().items_center().gap_1().h(px(128.)).children(bars))
    }

    fn stage_card(&self, job: &Job, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let info = &STAGES[index];
        let color = stage_color(index);
        let (state, progress) = stage_progress(job, index);
        let failed = job.error.is_some() && state == StageState::Active;
        let status: gpui::AnyElement = if failed {
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::error())
                .child("Stopped")
                .into_any_element()
        } else {
            match state {
                StageState::Done => div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(color)
                    .child(icon_filled("check_circle").size(px(14.)).text_color(color))
                    .child("Done")
                    .into_any_element(),
                StageState::Active => div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(color)
                    .child(format!("{}%", (progress * 100.).round() as u32))
                    .into_any_element(),
                StageState::Pending => div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div().size(px(8.)).rounded_full().bg(color).with_animation(
                            ("pending-dot", index),
                            Animation::new(Duration::from_millis(1200))
                                .repeat()
                                .with_easing(pulsating_between(0.3, 1.0)),
                            |d, t| d.opacity(t),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(color)
                            .child("Pending"),
                    )
                    .into_any_element(),
            }
        };
        let note: SharedString = if failed {
            job.error.clone().unwrap_or_default().into()
        } else {
            match state {
                StageState::Done => "Completed".into(),
                StageState::Active => job.log.last().cloned().unwrap_or_else(|| "Working…".into()).into(),
                StageState::Pending => format!("Waiting for {} to complete...", STAGES[index - 1].title.to_lowercase()).into(),
            }
        };
        let bar_fill = match state {
            StageState::Pending => color.opacity(0.2),
            _ if failed => theme::error(),
            _ => color,
        };
        let footer = if index == 0 {
            self.face_stack(cx).into_any_element()
        } else {
            div()
                .mt_4()
                .text_size(px(12.))
                .italic()
                .text_color(theme::on_surface_variant())
                .line_clamp(2)
                .child(note.clone())
                .into_any_element()
        };
        div()
            .p_6()
            .rounded(theme::RADIUS_LG)
            .bg(theme::glass())
            .border_1()
            .border_color(theme::ghost_border())
            .when(state == StageState::Active && !failed, |d| d.border_color(color.opacity(0.35)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .mb_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .p_2()
                                    .rounded(px(8.))
                                    .bg(color.opacity(0.1))
                                    .child(icon(info.icon).text_color(color)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(theme::FONT_HEADLINE)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(16.))
                                    .child(info.title),
                            ),
                    )
                    .child(status),
            )
            .child(
                div()
                    .h(px(6.))
                    .w_full()
                    .rounded_full()
                    .bg(theme::surface_container())
                    .overflow_hidden()
                    .child(div().h_full().rounded_full().bg(bar_fill).w(relative(progress.max(0.0)))),
            )
            .child(footer)
            .when(index == 0, |d| {
                d.child(
                    div()
                        .mt_2()
                        .text_size(px(12.))
                        .italic()
                        .text_color(theme::on_surface_variant())
                        .truncate()
                        .child(note),
                )
            })
    }

    /// Overlapping round thumbnails of the first clips (the mockup's faces).
    fn face_stack(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let assets = &self.state.read(cx).project.assets;
        let shown: Vec<_> = assets
            .iter()
            .filter(|a| a.kind != premiere_core::MediaKind::Audio)
            .take(2)
            .collect();
        let extra = assets.len().saturating_sub(shown.len());
        let avatar = |content: gpui::AnyElement| {
            div()
                .size(px(32.))
                .ml(px(-8.))
                .rounded_full()
                .overflow_hidden()
                .border_2()
                .border_color(theme::surface())
                .child(content)
        };
        let mut row = div().mt_4().flex().pl(px(8.));
        for asset in shown {
            let name = asset.name.clone();
            let kind = asset.kind;
            let content = match preview_path(asset) {
                Some(p) => img(p)
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(move || placeholder(&name, kind).rounded_full().into_any_element())
                    .into_any_element(),
                None => placeholder(&asset.name, asset.kind).rounded_full().into_any_element(),
            };
            row = row.child(avatar(content));
        }
        if extra > 0 {
            row = row.child(avatar(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme::surface_container_high())
                    .text_size(px(10.))
                    .text_color(theme::on_surface_variant())
                    .child(format!("+{extra}"))
                    .into_any_element(),
            ));
        }
        row
    }

    fn decisions_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let decisions = &self.state.read(cx).decisions;
        let color = theme::tertiary();
        let rows: Vec<_> = decisions
            .iter()
            .rev()
            .take(3)
            .map(|d| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(format!(
                                "{} → {}",
                                pretty(&d.request_id),
                                pretty(&d.option_id)
                            )))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .bg(color.opacity(0.1))
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(color)
                                    .child(format!(
                                        "{} · {}%",
                                        if d.decided_by.is_empty() {
                                            "ai".into()
                                        } else {
                                            d.decided_by.to_uppercase()
                                        },
                                        (d.confidence.clamp(0.0, 1.0) * 100.).round() as u32
                                    )),
                            ),
                    )
                    .when(!d.rationale.is_empty(), |e| {
                        e.child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .italic()
                                .text_color(theme::on_surface_variant())
                                .child(d.rationale.clone()),
                        )
                    })
            })
            .collect();
        div()
            .p_6()
            .rounded(theme::RADIUS_LG)
            .bg(theme::glass())
            .border_1()
            .border_color(theme::ghost_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .p_2()
                                    .rounded(px(8.))
                                    .bg(color.opacity(0.1))
                                    .child(icon("neurology").text_color(color)),
                            )
                            .child(
                                div()
                                    .font_family(theme::FONT_HEADLINE)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(16.))
                                    .child("Decision Log"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(color)
                            .child(decisions.len().to_string()),
                    ),
            )
            .child(if rows.is_empty() {
                div()
                    .text_size(px(12.))
                    .italic()
                    .text_color(theme::on_surface_variant())
                    .child("No decisions yet. Forks in the edit are delegated to Jev as they come up.")
            } else {
                div().flex().flex_col().gap_3().children(rows)
            })
    }

    fn activity(&self, job: &Job) -> impl IntoElement {
        let lines =
            job.log.iter().rev().take(6).enumerate().map(|(i, line)| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_size(px(13.))
                    .text_color(if i == 0 { theme::on_surface() } else { theme::on_surface_variant() })
                    .child(div().flex_none().size(px(6.)).rounded_full().bg(if i == 0 {
                        theme::secondary()
                    } else {
                        theme::outline_variant()
                    }))
                    .child(div().truncate().child(line.clone()))
            });
        div()
            .w_full()
            .p_6()
            .rounded(theme::RADIUS_LG)
            .bg(theme::surface_container().opacity(0.6))
            .child(
                div()
                    .mb_3()
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::on_surface_variant())
                    .child("ACTIVITY"),
            )
            .child(div().flex().flex_col().gap_2().children(lines))
    }

    fn footer(&self, job: &Job, cx: &mut Context<Self>) -> impl IntoElement {
        let config = &self.state.read(cx).config;
        let (provider, model) = match config.llm.provider {
            premiere_core::LlmProviderKind::Anthropic => ("Claude", config.llm.anthropic_model.clone()),
            premiere_core::LlmProviderKind::OpenAi => ("ChatGPT", config.llm.openai_model.clone()),
        };
        let deciding = if config.jev.enabled {
            "Decisions by Jev"
        } else {
            "Decisions by local heuristics"
        };
        let action = if job.finished {
            primary_button("open-editor", "Open in Editor")
                .px_8()
                .py_4()
                .text_size(px(16.))
                .child(icon("arrow_forward").text_color(theme::on_primary()))
                .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Editor, cx)))
                .into_any_element()
        } else if job.error.is_some() {
            self.big_button("back-to-media", "arrow_back", "Back to Media")
                .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Ingest, cx)))
                .into_any_element()
        } else {
            self.big_button("cancel-processing", "close", "Cancel Processing")
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                .into_any_element()
        };
        div()
            .mt_16()
            .flex()
            .flex_wrap()
            .justify_center()
            .items_center()
            .gap_6()
            .child(action)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .text_size(px(14.))
                    .text_color(theme::on_surface_variant())
                    .child(div().w(px(1.)).h_8().bg(theme::outline_variant().opacity(0.3)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::on_surface())
                                    .child(format!("{provider} · {model}")),
                            )
                            .child(deciding),
                    ),
            )
    }

    fn big_button(&self, id: &'static str, icon_name: &'static str, text: &'static str) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_3()
            .px_8()
            .py_4()
            .rounded(theme::RADIUS_LG)
            .cursor_pointer()
            .bg(theme::glass())
            .font_weight(FontWeight::BOLD)
            .text_size(px(16.))
            .hover(|s| s.bg(theme::surface_bright()))
            .child(icon(icon_name).text_color(theme::on_surface()))
            .child(text)
    }

    fn empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_timeline = !self.state.read(cx).project.timeline.clips.is_empty();
        div()
            .flex()
            .flex_col()
            .items_center()
            .child(self.visualizer(false))
            .child(headline("No AI draft running", px(30.)).mb_2())
            .child(
                div()
                    .max_w(px(520.))
                    .text_center()
                    .text_color(theme::on_surface_variant())
                    .font_weight(FontWeight::MEDIUM)
                    .child("Add footage on the Media screen and describe the video you want. Progress of the AI draft will show up here."),
            )
            .child(
                div()
                    .mt_10()
                    .flex()
                    .gap_3()
                    .child(
                        primary_button("empty-go-media", "Go to Media")
                            .py_3()
                            .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Ingest, cx))),
                    )
                    .when(has_timeline, |d| {
                        d.child(
                            crate::components::secondary_button("empty-open-editor", "Open Editor")
                                .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Editor, cx))),
                        )
                    }),
            )
    }
}

impl Render for ProcessingScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let job = self.state.read(cx).ai_job.clone();
        let clip_count = self
            .state
            .read(cx)
            .project
            .assets
            .iter()
            .filter(|a| a.kind != premiere_core::MediaKind::Audio)
            .count();
        let content_width = f32::from(window.viewport_size().width) - f32::from(theme::SIDEBAR_WIDTH) - 64.;
        let cols: u16 = if content_width >= 900. { 3 } else { 2 };

        let content = match &job {
            None => self.empty(cx).into_any_element(),
            Some(job) => {
                let running = !job.finished && job.error.is_none();
                let index = stage_index(&job.stage, job.fraction);
                let (title, subtitle): (String, String) = if job.finished {
                    (
                        "Your AI draft is ready".into(),
                        format!("{clip_count} clips assembled · review it in the editor"),
                    )
                } else if let Some(err) = &job.error {
                    ("Processing stopped".into(), err.clone())
                } else if index == 0 {
                    (
                        format!("AI is analyzing {clip_count} clip{}...", if clip_count == 1 { "" } else { "s" }),
                        self.eta(job),
                    )
                } else {
                    (format!("{}...", STAGES[index].headline), self.eta(job))
                };
                let cards: Vec<_> = (0..STAGES.len()).map(|i| self.stage_card(job, i, cx).into_any_element()).collect();
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .w_full()
                    .child(self.visualizer(running))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .mb_12()
                            .child(headline(title, px(30.)).mb_2().text_center())
                            .child(
                                div()
                                    .text_center()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(16.))
                                    .text_color(if job.error.is_some() {
                                        theme::error()
                                    } else {
                                        theme::on_surface_variant()
                                    })
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(cols)
                            .gap_6()
                            .w_full()
                            .children(cards)
                            .child(self.decisions_card(cx)),
                    )
                    .child(self.footer(job, cx))
                    .when(!job.log.is_empty(), |d| d.child(div().mt_10().w_full().child(self.activity(job))))
                    .into_any_element()
            }
        };

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme::surface_container_low())
            // Neural glow behind the visualizer.
            .child(div().absolute().top(px(40.)).left_0().right_0().flex().justify_center().child(
                div().size(px(560.)).rounded_full().shadow(vec![BoxShadow {
                    color: theme::primary().opacity(0.06),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(240.),
                    spread_radius: px(40.),
                }]),
            ))
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .p_12()
                    .opacity(0.05)
                    .child(icon("neurology").size(px(300.)).text_color(theme::on_surface())),
            )
            .child(
                div().id("processing-scroll").size_full().overflow_y_scroll().child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .min_h_full()
                        .p_8()
                        .pb_16()
                        .child(div().w_full().max_w(px(1152.)).child(content)),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_names_and_fallback() {
        assert_eq!(stage_index("Analyzing clips", 0.9), 0);
        assert_eq!(stage_index("plan", 0.0), 1);
        assert_eq!(stage_index("Asking Jev", 0.0), 2);
        assert_eq!(stage_index("motion", 0.0), 3);
        assert_eq!(stage_index("assemble", 0.0), 4);
        assert_eq!(stage_index("", 0.0), 0);
        assert_eq!(stage_index("", 0.5), 2);
        assert_eq!(stage_index("", 1.0), 4);
        assert_eq!(stage_index("", f32::NAN), 0);
    }

    #[test]
    fn per_stage_progress() {
        let mut job = Job::new("t");
        job.stage = "decide".into();
        job.fraction = 0.5;
        assert_eq!(stage_progress(&job, 0), (StageState::Done, 1.0));
        let (state, p) = stage_progress(&job, 2);
        assert_eq!(state, StageState::Active);
        assert!((p - 0.5).abs() < 1e-4);
        assert_eq!(stage_progress(&job, 4), (StageState::Pending, 0.0));
        job.finished = true;
        assert_eq!(stage_progress(&job, 4), (StageState::Done, 1.0));
        assert_eq!(pretty("fast_cuts"), "Fast cuts");
        assert_eq!(pretty(""), "");
    }
}
