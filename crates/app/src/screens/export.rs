//! Screen 4, Export & Reframe (`ui/stitch_video/4._export_reframe_desktop`):
//! reframed preview, platform presets, encoder settings and the export job.

use super::editor::{fit, still_path};
use super::timeline as tl;
use crate::components::drag_slider::{SharedBounds, drag_slider, fraction_at};
use crate::components::{icon, icon_filled};
use crate::state::{AppState, Job, Screen};
use crate::theme;
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, SharedString, Window, div, img,
    prelude::*, px, relative,
};
use premiere_core::{AspectRatio, CancelToken, ExportSettings, Resolution, VideoCodec};
use std::path::PathBuf;

/// Width of the settings panel (`w-[420px]`).
const PANEL_WIDTH: f32 = 420.;

/// A platform preset card of the Auto-Reframe grid.
struct Preset {
    title: &'static str,
    subtitle: &'static str,
    icon: &'static str,
    aspect: AspectRatio,
}

const PRESETS: [Preset; 4] = [
    Preset {
        title: "TikTok / Reels",
        subtitle: "9:16 Portrait",
        icon: "smartphone",
        aspect: AspectRatio::Portrait9x16,
    },
    Preset {
        title: "YouTube",
        subtitle: "16:9 Cinema",
        icon: "laptop",
        aspect: AspectRatio::Landscape16x9,
    },
    Preset {
        title: "Instagram Post",
        subtitle: "1:1 Square",
        icon: "square",
        aspect: AspectRatio::Square,
    },
    Preset {
        title: "Instagram Portrait",
        subtitle: "4:5 Feed",
        icon: "aspect_ratio",
        aspect: AspectRatio::Portrait4x5,
    },
];

const RESOLUTIONS: [Resolution; 3] = [Resolution::Hd720, Resolution::Hd1080, Resolution::Uhd4k];
const FPS: [u32; 3] = [24, 30, 60];
const CODECS: [VideoCodec; 3] = [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::ProRes];

pub fn codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "H.264",
        VideoCodec::Hevc => "HEVC",
        VideoCodec::ProRes => "ProRes 422",
    }
}

/// Estimated video bitrate in bits per second for the export settings.
pub fn estimate_bitrate(settings: &ExportSettings) -> f64 {
    let (w, h) = settings.dimensions();
    // Bits per pixel per frame at best quality.
    let bpp = match settings.codec {
        VideoCodec::H264 => 0.2,
        VideoCodec::Hevc => 0.12,
        VideoCodec::ProRes => 2.4,
    };
    let q = settings.quality.clamp(0.0, 1.0) as f64;
    let scale = match settings.codec {
        VideoCodec::ProRes => 0.8 + 0.2 * q,
        _ => 0.25 + 0.75 * q,
    };
    w as f64 * h as f64 * settings.fps as f64 * bpp * scale
}

/// Audio bitrate assumed by the estimate (AAC 192 kbps).
const AUDIO_BPS: f64 = 192_000.0;

/// Estimated output size in bytes.
pub fn estimate_size_bytes(settings: &ExportSettings, duration_ms: u64) -> u64 {
    ((estimate_bitrate(settings) + AUDIO_BPS) * duration_ms as f64 / 1000.0 / 8.0) as u64
}

/// `142.4 MB` style size.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut v = bytes as f64 / 1000.0;
    let mut unit = 0;
    while v >= 1000.0 && unit < UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    format!("{v:.1} {}", UNITS[unit])
}

/// `00:45:12` (hours, minutes, seconds).
pub fn format_hms(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Default file name of an export.
pub fn suggested_file_name(project_name: &str, codec: VideoCodec) -> String {
    let stem: String = project_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim();
    let stem = if stem.is_empty() { "export" } else { stem };
    let ext = if codec == VideoCodec::ProRes { "mov" } else { "mp4" };
    format!("{stem}.{ext}")
}

pub struct ExportScreen {
    state: Entity<AppState>,
    quality_bounds: SharedBounds,
    dragging_quality: bool,
    /// Cancellation of the running export; pass it to the engine.
    pub cancel: Option<CancelToken>,
}

impl ExportScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        state.update(cx, |s, _| super::editor_demo::apply_from_env(s));
        Self {
            state,
            quality_bounds: SharedBounds::default(),
            dragging_quality: false,
            cancel: None,
        }
    }

    fn update_settings(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut ExportSettings)) {
        self.state.update(cx, |s, cx| {
            let before = s.export.clone();
            f(&mut s.export);
            if s.export != before {
                s.dirty = true;
                cx.notify();
            }
        });
    }

    fn is_running(&self, cx: &Context<Self>) -> bool {
        self.state.read(cx).export_job.as_ref().is_some_and(|j| !j.finished)
    }

    /// Asks for the output path, then starts the export.
    fn choose_path_and_export(&mut self, cx: &mut Context<Self>) {
        if self.is_running(cx) {
            return;
        }
        let s = self.state.read(cx);
        let name = suggested_file_name(&s.project.name, s.export.codec);
        let dir = s
            .last_export
            .as_ref()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .or_else(dirs_videos)
            .unwrap_or_else(|| PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| match rx.await {
            Ok(Ok(Some(path))) => {
                this.update(cx, |this, cx| this.start_export(path, cx)).ok();
            }
            Ok(Err(err)) => log::warn!("save dialog failed: {err:#}"),
            _ => {}
        })
        .detach();
    }

    /// INTEGRATION POINT: starts exporting `state.project` with
    /// `state.export` to `path`. For now it only creates the job; the
    /// coordinator wires this to `premiere-engine` on a background
    /// executor, feeding `Job::apply(ProgressUpdate)`, honouring
    /// `self.cancel`, then setting `finished` / `error` and
    /// `state.last_export = Some(path)`.
    pub fn start_export(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let token = CancelToken::new();
        self.cancel = Some(token);
        self.state.update(cx, |s, cx| {
            let mut job = Job::new("Export");
            job.stage = "queued".into();
            job.log.push(format!("Exporting to {}", path.display()));
            s.export_job = Some(job);
            cx.notify();
        });
    }

    /// Requests cancellation of the running export and marks the job cancelled.
    pub fn cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.cancel.take() {
            token.cancel();
        }
        self.state.update(cx, |s, cx| {
            if let Some(job) = s.export_job.as_mut().filter(|j| !j.finished) {
                job.finished = true;
                job.error = Some("Cancelled".into());
                cx.notify();
            }
        });
    }

    fn reset_job(&mut self, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            s.export_job = None;
            cx.notify();
        });
    }

    fn set_quality_from(&mut self, x: gpui::Pixels, cx: &mut Context<Self>) {
        let q = (fraction_at(self.quality_bounds.get(), x) * 100.0).round() / 100.0;
        self.update_settings(cx, |e| e.quality = q);
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    fn render_preview(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let source_aspect = s.project.settings.aspect.ratio();
        let target = s.export.aspect;
        let vp = window.viewport_size();
        // Available space of the preview box (see `render` paddings).
        let box_w = f32::from(vp.width) - f32::from(theme::SIDEBAR_WIDTH) - PANEL_WIDTH - 64.;
        let box_h = f32::from(vp.height) - f32::from(theme::TOP_BAR_HEIGHT) - 64. - 64. - 24. - 96. - 24.;
        let (src_w, src_h) = fit(source_aspect, box_w.max(200.) - 40., box_h.max(200.) - 40.);
        // Crop region of the target aspect inside the source frame.
        let (crop_w, crop_h) = fit(target.ratio(), src_w, src_h);

        let timeline = &s.project.timeline;
        let clip = tl::clip_index_at(timeline, s.playhead_ms.min(timeline.duration_ms().saturating_sub(1)))
            .or((!timeline.clips.is_empty()).then_some(0))
            .map(|i| &timeline.clips[i]);
        let seed = clip.map(|c| c.label.clone()).unwrap_or_else(|| s.project.name.clone());
        let still = clip.and_then(|c| s.project.asset(&c.asset_id)).and_then(still_path);
        let caption = (!s.project.brief.is_empty()).then(|| format!("\"{}\"", s.project.brief));
        let same = (target.ratio() - source_aspect).abs() < 0.01;

        let shade = |w: f32, h: f32| div().flex_none().w(px(w)).h(px(h)).bg(gpui::black().opacity(0.55));
        let (side_w, side_h) = ((src_w - crop_w) / 2., (src_h - crop_h) / 2.);

        div()
            .relative()
            .flex_1()
            .min_h(px(240.))
            .rounded(theme::RADIUS_LG)
            .overflow_hidden()
            .bg(theme::surface_container_lowest())
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .relative()
                    .w(px(src_w))
                    .h(px(src_h))
                    .rounded(theme::RADIUS_MD)
                    .overflow_hidden()
                    .bg(theme::placeholder_gradient(&seed))
                    .when_some(still, |d, path| {
                        d.child(
                            img(path)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .with_fallback(|| div().into_any_element()),
                        )
                    })
                    // Dim everything outside the reframed region.
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .when(side_w >= 1., |d| {
                                d.flex_row()
                                    .child(shade(side_w, src_h))
                                    .child(div().flex_none().w(px(crop_w)))
                                    .child(shade(side_w, src_h))
                            })
                            .when(side_w < 1., |d| {
                                d.flex_col()
                                    .child(shade(src_w, side_h))
                                    .child(div().flex_none().h(px(crop_h)))
                                    .child(shade(src_w, side_h))
                            }),
                    )
                    .child(
                        div().absolute().inset_0().flex().items_center().justify_center().child(
                            div()
                                .w(px(crop_w))
                                .h(px(crop_h))
                                .rounded(theme::RADIUS_MD)
                                .border_1()
                                .border_dashed()
                                .border_color(theme::primary().opacity(0.5))
                                .bg(theme::primary().opacity(0.05))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_full()
                                        .bg(theme::surface().opacity(0.8))
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::primary())
                                        .child(if same {
                                            SharedString::from(format!("ORIGINAL {}", target.label()))
                                        } else {
                                            SharedString::from(format!("AUTO-REFRAME {}", target.label()))
                                        }),
                                ),
                        ),
                    ),
            )
            .when_some(caption, |d, caption| {
                d.child(
                    div().absolute().bottom_8().left_0().right_0().flex().justify_center().child(
                        div()
                            .max_w(px(420.))
                            .px_6()
                            .py_3()
                            .rounded_full()
                            .bg(theme::glass())
                            .border_1()
                            .border_color(gpui::white().opacity(0.05))
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(caption),
                    ),
                )
            })
    }

    fn render_stats(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let duration = s.project.timeline.duration_ms();
        let size = estimate_size_bytes(&s.export, duration);
        let (status, color) = match &s.export_job {
            Some(job) if job.error.is_some() => (
                if job.error.as_deref() == Some("Cancelled") {
                    "Cancelled"
                } else {
                    "Failed"
                }
                .to_string(),
                theme::error(),
            ),
            Some(job) if job.finished => ("Done".to_string(), theme::success()),
            Some(job) => (format!("{:.0}%", job.fraction * 100.0), theme::primary()),
            None if duration == 0 => ("Empty".to_string(), theme::on_surface_variant()),
            None => ("Ready".to_string(), theme::secondary()),
        };
        let stat = |title: &'static str, value: AnyElement| {
            div()
                .flex_1()
                .min_w_0()
                .p_4()
                .rounded(theme::RADIUS_MD)
                .bg(theme::surface_container_low())
                .child(caps(title).mb_1())
                .child(value)
        };
        let value = |text: String| {
            div()
                .font_family(theme::FONT_HEADLINE)
                .font_weight(FontWeight::BOLD)
                .text_size(px(18.))
                .child(text)
                .into_any_element()
        };
        div()
            .flex()
            .flex_none()
            .gap_4()
            .child(stat("DURATION", value(format_hms(duration))))
            .child(stat("TOTAL SIZE", value(format!("~{}", format_bytes(size)))))
            .child(stat("CODEC", value(codec_label(s.export.codec).to_string())))
            .child(stat(
                "STATUS",
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_color(color)
                    .child(div().size(px(8.)).rounded_full().bg(color))
                    .child(value(status))
                    .into_any_element(),
            ))
    }

    fn render_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let export = s.export.clone();
        let running = s.export_job.as_ref().is_some_and(|j| !j.finished);

        let presets = PRESETS.iter().enumerate().map(|(i, p)| {
            let selected = export.aspect == p.aspect;
            let aspect = p.aspect;
            div()
                .id(("preset", i))
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .p_3()
                .rounded(theme::RADIUS_LG)
                .cursor_pointer()
                .border_2()
                .when(selected, |d| {
                    d.bg(theme::surface_container_highest()).border_color(theme::primary())
                })
                .when(!selected, |d| {
                    d.bg(theme::surface_container())
                        .border_color(theme::outline_variant().opacity(0.1))
                        .hover(|s| s.bg(theme::surface_container_highest()))
                })
                .child(
                    icon_filled(p.icon)
                        .size(px(30.))
                        .text_color(if selected { theme::primary() } else { theme::on_surface_variant() }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(div().text_size(px(12.)).font_weight(FontWeight::BOLD).child(p.title))
                        .child(div().text_size(px(10.)).text_color(theme::on_surface_variant()).child(p.subtitle)),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.update_settings(cx, |e| e.aspect = aspect)))
        });
        let mut grid: Vec<AnyElement> = Vec::new();
        let mut row: Vec<AnyElement> = Vec::new();
        for card in presets {
            row.push(div().flex_1().min_w_0().flex().child(card).into_any_element());
            if row.len() == 2 {
                grid.push(div().w_full().flex().gap_3().children(std::mem::take(&mut row)).into_any_element());
            }
        }

        let resolutions = div().w_full().flex().gap_2().children(RESOLUTIONS.into_iter().map(|r| {
            let selected = export.resolution == r;
            div()
                .id(SharedString::from(format!("res-{}", r.label())))
                .flex_1()
                .flex()
                .justify_center()
                .py_2()
                .rounded(px(8.))
                .cursor_pointer()
                .text_size(px(12.))
                .when(selected, |d| {
                    d.bg(theme::primary()).text_color(theme::on_primary()).font_weight(FontWeight::BOLD)
                })
                .when(!selected, |d| {
                    d.bg(theme::surface_container_highest())
                        .border_1()
                        .border_color(theme::outline_variant().opacity(0.2))
                        .font_weight(FontWeight::MEDIUM)
                        .hover(|s| s.bg(theme::surface_bright()))
                })
                .child(match r {
                    Resolution::Uhd4k => "4K Ultra HD",
                    other => other.label(),
                })
                .on_click(cx.listener(move |this, _, _, cx| this.update_settings(cx, |e| e.resolution = r)))
        }));

        let fps = export.fps;
        let codec = export.codec;
        let selectors =
            div()
                .w_full()
                .flex()
                .gap_4()
                .pt_2()
                .child(div().flex_1().flex().flex_col().gap_2().child(caps("FRAME RATE")).child(
                    cycler("fps", format!("{fps} FPS")).on_click(cx.listener(move |this, _, _, cx| {
                        let next = FPS[(FPS.iter().position(|f| *f == fps).map_or(0, |i| i + 1)) % FPS.len()];
                        this.update_settings(cx, |e| e.fps = next);
                    })),
                ))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(caps("CODEC"))
                        .child(cycler("codec", codec_label(codec)).on_click(cx.listener(move |this, _, _, cx| {
                            let next = CODECS[(CODECS.iter().position(|c| *c == codec).map_or(0, |i| i + 1)) % CODECS.len()];
                            this.update_settings(cx, |e| e.codec = next);
                        }))),
                );

        let mbps = estimate_bitrate(&export) / 1_000_000.0;
        let quality = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pt_2()
            .child(
                div().w_full().flex().justify_between().child(caps("QUALITY")).child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::on_surface_variant())
                        .child(format!("{:.0}%  ~{mbps:.1} Mbps VBR", export.quality * 100.0)),
                ),
            )
            .child(
                drag_slider(
                    "quality",
                    export.quality,
                    self.quality_bounds.clone(),
                    theme::primary(),
                    px(6.),
                    true,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        this.dragging_quality = true;
                        this.set_quality_from(e.position.x, cx);
                    }),
                ),
            );

        let hw = export.hardware_acceleration;
        let advanced = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .pt_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().h(px(1.)).bg(theme::outline_variant().opacity(0.1)))
                    .child(caps("ADVANCED"))
                    .child(div().flex_1().h(px(1.)).bg(theme::outline_variant().opacity(0.1))),
            )
            .child(
                div()
                    .id("hw-accel")
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(icon("memory").text_color(theme::tertiary()))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_size(px(14.)).child("Hardware Acceleration"))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(theme::on_surface_variant())
                                            .child("VideoToolbox / GPU encoder when available"),
                                    ),
                            ),
                    )
                    .child(small_toggle(hw))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.update_settings(cx, |e| e.hardware_acceleration = !e.hardware_acceleration)),
                    ),
            );

        div()
            .id("export-panel")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(PANEL_WIDTH))
            .h_full()
            .p_8()
            .bg(theme::surface_container_low())
            .overflow_y_scroll()
            .child(
                // Fixed-width column: percentages do not resolve inside the scroll container.
                div()
                    .w(px(PANEL_WIDTH - 64.))
                    .min_h_full()
                    .flex()
                    .flex_col()
                    .gap_8()
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .mb_4()
                                    .child(panel_title("Auto-Reframe"))
                                    .child(
                                        div()
                                            .px_2()
                                            .py(px(2.))
                                            .rounded_full()
                                            .bg(theme::primary().opacity(0.2))
                                            .text_color(theme::primary())
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::BOLD)
                                            .child("AI POWERED"),
                                    ),
                            )
                            .child(div().flex().flex_col().gap_3().children(grid)),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .pt_4()
                            .child(panel_title("Export Settings").mb_4())
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap_4()
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .gap_2()
                                            .child(caps("RESOLUTION"))
                                            .child(resolutions),
                                    )
                                    .child(selectors)
                                    .child(quality)
                                    .child(advanced),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .mt_auto()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(self.render_job(cx))
                            .child(self.render_actions(running, cx)),
                    ),
            )
    }

    /// Summary / progress box above the CTA.
    fn render_job(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let duration = s.project.timeline.duration_ms();
        let (w, h) = s.export.dimensions();
        let boxed = div()
            .w_full()
            .p_4()
            .rounded(theme::RADIUS_LG)
            .bg(theme::surface_container_highest().opacity(0.5));
        let row = |left: String, right: String| {
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .mb_2()
                .child(div().text_size(px(12.)).text_color(theme::on_surface_variant()).child(left))
                .child(div().text_size(px(12.)).font_weight(FontWeight::BOLD).child(right))
        };
        match &s.export_job {
            None => boxed
                .child(row(
                    format!("Estimated size, {w}x{h} @ {} fps", s.export.fps),
                    format!("~{}", format_bytes(estimate_size_bytes(&s.export, duration))),
                ))
                .child(crate::components::progress_bar(s.export.quality, theme::primary_dim())),
            Some(job) => {
                let last = job.log.last().cloned().unwrap_or_default();
                let (title, color) = if let Some(err) = &job.error {
                    (err.clone(), theme::error())
                } else if job.finished {
                    ("Export complete".to_string(), theme::success())
                } else {
                    (
                        if job.stage.is_empty() {
                            "Exporting".to_string()
                        } else {
                            capitalize(&job.stage)
                        },
                        theme::primary_dim(),
                    )
                };
                let fraction = if job.finished && job.error.is_none() { 1.0 } else { job.fraction };
                boxed
                    .child(row(title, format!("{:.0}%", fraction * 100.0)))
                    .child(crate::components::progress_bar(fraction, color))
                    .when(!last.is_empty(), |d| {
                        d.child(
                            div()
                                .mt_2()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(theme::on_surface_variant())
                                .child(last),
                        )
                    })
            }
        }
    }

    fn render_actions(&self, running: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let finished_ok = s.export_job.as_ref().is_some_and(|j| j.finished && j.error.is_none());
        let failed = s.export_job.as_ref().is_some_and(|j| j.error.is_some());
        let last = s.last_export.clone();
        let empty = s.project.timeline.clips.is_empty();

        let secondary = |id: &'static str, icon_name: &'static str, text: &'static str| {
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .py_4()
                .rounded(theme::RADIUS_LG)
                .cursor_pointer()
                .bg(theme::surface_container_highest())
                .hover(|s| s.bg(theme::surface_bright()))
                .font_weight(FontWeight::BOLD)
                .child(icon(icon_name).text_color(theme::on_surface()))
                .child(text)
        };
        let left = if running {
            secondary("export-cancel", "close", "Cancel")
                .on_click(cx.listener(|this, _, _, cx| this.cancel_export(cx)))
                .into_any_element()
        } else if finished_ok && last.is_some() {
            let path = last.clone().unwrap_or_default();
            secondary("export-reveal", "folder_open", "Reveal in folder")
                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path)))
                .into_any_element()
        } else {
            secondary("export-preview", "play_arrow", "Preview")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.update(cx, |s, cx| s.navigate(Screen::Editor, cx));
                }))
                .into_any_element()
        };
        let label = if running {
            "Exporting..."
        } else if finished_ok {
            "Export again"
        } else if failed {
            "Retry export"
        } else {
            "Export & Share"
        };
        let disabled = running || empty;
        let cta = div()
            .id("export-cta")
            // `flex-[2]`: twice the width of the secondary button.
            .flex_basis(relative(0.))
            .map(|mut d| {
                d.style().flex_grow = Some(if finished_ok { 1.2 } else { 2. });
                d
            })
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .py_4()
            .rounded(theme::RADIUS_LG)
            .bg(theme::primary_gradient())
            .text_color(theme::on_primary())
            .font_weight(FontWeight::EXTRA_BOLD)
            .when(disabled, |d| d.opacity(0.5))
            .when(!disabled, |d| d.cursor_pointer().hover(|s| s.opacity(0.9)))
            .child(icon_filled("file_upload").text_color(theme::on_primary()))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if finished_ok || failed {
                    this.reset_job(cx);
                }
                if !empty {
                    this.choose_path_and_export(cx);
                }
            }));
        div().w_full().flex().gap_3().child(left).child(cta)
    }
}

/// Default folder of the save dialog: `~/Movies` (or `~/Videos`), else home.
fn dirs_videos() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    ["Movies", "Videos"]
        .iter()
        .map(|d| home.join(d))
        .find(|p| p.is_dir())
        .or(Some(home))
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// 10px bold uppercase field label.
fn caps(text: &'static str) -> Div {
    div()
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::on_surface_variant())
        .child(text)
}

fn panel_title(text: &'static str) -> Div {
    div()
        .font_family(theme::FONT_HEADLINE)
        .font_weight(FontWeight::BOLD)
        .text_size(px(18.))
        .child(text)
}

/// Dropdown-looking value box that cycles through options on click.
fn cycler(id: &'static str, value: impl Into<SharedString>) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .px_4()
        .py(px(10.))
        .rounded(px(8.))
        .cursor_pointer()
        .bg(theme::surface_container_highest())
        .hover(|s| s.bg(theme::surface_bright()))
        .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(value.into()))
        .child(icon("unfold_more").size(px(16.)))
}

/// Compact pill switch from the mockup (`w-10 h-5`, tertiary when on).
fn small_toggle(on: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(40.))
        .h(px(20.))
        .px(px(2.))
        .rounded_full()
        .when(on, |d| d.bg(theme::tertiary()).justify_end())
        .when(!on, |d| d.bg(theme::surface_variant()).justify_start())
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .bg(if on { theme::on_surface() } else { theme::on_surface_variant() }),
        )
}

impl Render for ExportScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.state.read(cx).project.name.clone();
        div()
            .size_full()
            .flex()
            .bg(theme::background())
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.dragging_quality {
                    if e.dragging() {
                        this.set_quality_from(e.position.x, cx);
                    } else {
                        this.dragging_quality = false;
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging_quality = false))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .p_8()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .child(
                                div()
                                    .child(
                                        div()
                                            .mb_1()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::primary())
                                            .child("PREVIEW"),
                                    )
                                    .child(crate::components::headline(name, px(30.))),
                            )
                            .child(
                                div()
                                    .id("export-fullscreen")
                                    .p_2()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .bg(theme::surface_container_high())
                                    .hover(|s| s.bg(theme::surface_bright()))
                                    .child(icon("fullscreen"))
                                    .on_click(|_, window, _| window.toggle_fullscreen()),
                            ),
                    )
                    .child(self.render_preview(window, cx))
                    .child(self.render_stats(cx)),
            )
            .child(self.render_panel(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_estimate_scales_with_settings() {
        let base = ExportSettings::default();
        let one_min = estimate_size_bytes(&base, 60_000);
        assert!(one_min > 10_000_000 && one_min < 200_000_000, "{one_min}");
        let uhd = ExportSettings {
            resolution: Resolution::Uhd4k,
            ..base.clone()
        };
        assert!(estimate_size_bytes(&uhd, 60_000) > one_min * 3);
        let prores = ExportSettings {
            codec: VideoCodec::ProRes,
            ..base.clone()
        };
        assert!(estimate_size_bytes(&prores, 60_000) > one_min * 5);
        let low = ExportSettings { quality: 0.0, ..base };
        assert!(estimate_size_bytes(&low, 60_000) < one_min);
        assert_eq!(estimate_size_bytes(&low, 0), 0);
    }

    #[test]
    fn formatting_helpers() {
        assert_eq!(format_bytes(142_400_000), "142.4 MB");
        assert_eq!(format_bytes(1_200_000_000), "1.2 GB");
        assert_eq!(format_hms(45_000 + 12 * 60_000), "00:12:45");
        assert_eq!(format_hms(3_600_000), "01:00:00");
        assert_eq!(suggested_file_name("Project Alpha", VideoCodec::H264), "Project Alpha.mp4");
        assert_eq!(suggested_file_name("a/b", VideoCodec::ProRes), "a_b.mov");
        assert_eq!(suggested_file_name("  ", VideoCodec::Hevc), "export.mp4");
        assert_eq!(capitalize("encode"), "Encode");
    }
}
