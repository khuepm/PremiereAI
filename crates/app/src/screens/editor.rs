//! Screen 3, Main Editor: Center Stage preview, AI Prompt Bar, Media Bin / clip
//! inspector and the Smart Timeline (`ui/stitch_video/3._main_editor_desktop`).
//!
//! The timeline panel lives in `editor_timeline.rs`, the clip inspector in
//! `editor_inspector.rs` and the pure editing logic in `timeline.rs`.

use super::timeline::{self as tl, History};
use crate::components::drag_slider::SharedBounds;
use crate::components::{PromptBar, PromptSubmitted, format_time, icon, icon_filled};
use crate::state::AppState;
use crate::theme;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, ObjectFit,
    PathPromptOptions, Pixels, RenderImage, ScrollHandle, Task, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px,
};
use premiere_core::{AudioClip, Clip, MediaAsset, MediaKind, Timeline};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Height of the Smart Timeline panel (`h-64`).
pub(super) const TIMELINE_HEIGHT: f32 = 256.;
/// Width of the right column (Media Bin / inspector, `w-80`).
pub(super) const SIDE_COLUMN_WIDTH: f32 = 320.;
const BIN_GAP: f32 = 12.;

/// One entry of the in-screen "AI activity" list.
#[derive(Debug, Clone)]
pub struct AiActivity {
    pub prompt: String,
    pub status: String,
}

/// An in-progress pointer interaction.
#[derive(Debug, Clone)]
pub(super) enum Drag {
    /// Scrubbing the playhead.
    Playhead,
    /// Dragging the zoom slider.
    Zoom,
    /// Dragging the clip at `index` to reorder it.
    Clip {
        index: usize,
        start_x: Pixels,
        dx: f32,
        moved: bool,
    },
}

pub struct EditorScreen {
    pub(super) state: Entity<AppState>,
    pub(super) focus: FocusHandle,
    prompt: Entity<PromptBar>,
    /// Latest frame pushed by the engine (see [`Self::set_preview_frame`]).
    preview: Option<Arc<RenderImage>>,
    /// (playhead, fingerprint of what is being rendered) of the last requested engine frame.
    preview_key: Option<(u64, u64)>,
    pub(super) activity: Vec<AiActivity>,
    pub(super) history: History,
    play_task: Option<Task<()>>,
    pub(super) drag: Option<Drag>,
    pub(super) track_scroll: ScrollHandle,
    pub(super) zoom_bounds: SharedBounds,
}

impl EditorScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this: &mut Self, _, cx| {
            this.sync_activity(cx);
            this.refresh_preview(cx);
            cx.notify();
        })
        .detach();
        state.update(cx, |s, _| super::editor_demo::apply_from_env(s));
        let prompt = cx.new(|cx| {
            PromptBar::new(
                "Ask AI to 'remove the background' or 'add cinematic lighting'...",
                Some("Generate"),
                cx,
            )
        });
        cx.subscribe(&prompt, |this, _, event: &PromptSubmitted, cx| this.on_prompt(event.0.clone(), cx))
            .detach();
        Self {
            state,
            focus: cx.focus_handle(),
            prompt,
            preview: None,
            preview_key: None,
            activity: Vec::new(),
            history: History::default(),
            play_task: None,
            drag: None,
            track_scroll: ScrollHandle::new(),
            zoom_bounds: SharedBounds::default(),
        }
    }

    // ---------------------------------------------------------------------
    // Integration points (wired by the coordinator)
    // ---------------------------------------------------------------------

    /// Shows a rendered RGBA8 frame (e.g. from the engine) in the Center
    /// Stage instead of the clip's still image.
    #[allow(dead_code)] // integration point for the coordinator
    pub fn set_preview_frame(&mut self, mut rgba: Vec<u8>, width: u32, height: u32, cx: &mut Context<Self>) {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            log::warn!("set_preview_frame: invalid {width}x{height} frame ({} bytes)", rgba.len());
            return;
        }
        // GPUI textures are BGRA.
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let Some(buffer) = image::RgbaImage::from_raw(width, height, rgba) else {
            return;
        };
        let frame = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(old) = self.preview.replace(frame) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    /// Drops the engine frame; the preview falls back to the clip's image.
    #[allow(dead_code)] // integration point for the coordinator
    pub fn clear_preview_frame(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.preview.take() {
            cx.drop_image(old, None);
            cx.notify();
        }
    }

    /// Called when the user submits the AI Prompt Bar: the instruction is
    /// interpreted by the AI (`premiere-ai`) and applied to the timeline.
    pub fn on_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        self.activity.insert(
            0,
            AiActivity {
                prompt: text.clone(),
                status: "Working…".into(),
            },
        );
        let before = self.state.read(cx).project.timeline.clone();
        self.history.record(before);
        crate::services::run_prompt(&self.state, text, cx);
        cx.notify();
    }

    /// Mirrors the AI's replies (logged in `state.activity`) onto the newest entry.
    fn sync_activity(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.activity.first_mut() else { return };
        let log = &self.state.read(cx).activity;
        let Some(start) = log.iter().rposition(|l| l.starts_with("You: ")) else {
            return;
        };
        let replies: Vec<&str> = log[start + 1..].iter().filter_map(|l| l.strip_prefix("AI: ")).collect();
        if !replies.is_empty() {
            entry.status = replies.join(" · ");
        }
    }

    /// Asks the engine for the frame under the playhead whenever the
    /// playhead or the edit changed. Falls back to still images without clips.
    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        use std::hash::{Hash, Hasher};
        let state = self.state.read(cx);
        if state.project.timeline.clips.is_empty() {
            if self.preview_key.take().is_some() {
                self.clear_preview_frame(cx);
            }
            return;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(&state.project.timeline).unwrap_or_default().hash(&mut hasher);
        state.project.settings.aspect.hash(&mut hasher);
        state.project.assets.len().hash(&mut hasher);
        let key = (state.playhead_ms, hasher.finish());
        if self.preview_key == Some(key) {
            return;
        }
        self.preview_key = Some(key);
        let scale = state.config.render.preview_scale.clamp(0.2, 1.0);
        let (width, height) = state.project.settings.aspect.dimensions(((1080.0 * scale) as u32).max(240) & !1);
        let project = state.project.clone();
        let this = cx.entity().downgrade();
        crate::services::request_preview(
            project,
            key.0,
            width,
            height,
            move |frame, cx| {
                let _ = this.update(cx, |this, cx| this.set_preview_frame(frame.rgba, frame.width, frame.height, cx));
            },
            cx,
        );
    }

    /// Read-only view of the AI activity list (newest first).
    #[allow(dead_code)] // integration point for the coordinator
    pub fn activity(&self) -> &[AiActivity] {
        &self.activity
    }

    // ---------------------------------------------------------------------
    // Timeline mutations (all go through `state.update`)
    // ---------------------------------------------------------------------

    /// Applies an edit to the project; `f` returns whether anything changed.
    /// Changed edits are recorded in the undo history and mark the project dirty.
    pub(super) fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppState) -> bool) {
        let before = self.state.read(cx).project.timeline.clone();
        let changed = self.state.update(cx, |s, cx| {
            let changed = f(s);
            if changed {
                s.dirty = true;
                cx.notify();
            }
            changed
        });
        if changed {
            self.history.record(before);
        }
    }

    fn restore(&mut self, timeline: Timeline, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            s.project.timeline = timeline;
            if let Some(id) = &s.selected_clip
                && tl::index_of(&s.project.timeline, id).is_none()
            {
                s.selected_clip = None;
            }
            s.playhead_ms = s.playhead_ms.min(s.project.timeline.duration_ms());
            s.dirty = true;
            cx.notify();
        });
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let current = self.state.read(cx).project.timeline.clone();
        if let Some(prev) = self.history.undo(&current) {
            self.restore(prev, cx);
        }
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        let current = self.state.read(cx).project.timeline.clone();
        if let Some(next) = self.history.redo(&current) {
            self.restore(next, cx);
        }
    }

    pub(super) fn split(&mut self, cx: &mut Context<Self>) {
        self.edit(cx, |s| {
            let at = s.playhead_ms;
            match tl::split_at(&mut s.project.timeline, at) {
                Some(id) => {
                    s.selected_clip = Some(id);
                    true
                }
                None => false,
            }
        });
    }

    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        self.edit(cx, |s| {
            let Some(id) = s.selected_clip.take() else {
                return false;
            };
            let removed = tl::remove_clip(&mut s.project.timeline, &id).is_some();
            s.playhead_ms = s.playhead_ms.min(s.project.timeline.duration_ms());
            removed
        });
    }

    pub(super) fn select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            if s.selected_clip != id {
                s.selected_clip = id;
                cx.notify();
            }
        });
    }

    pub(super) fn seek(&mut self, ms: u64, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            let ms = ms.min(s.project.timeline.duration_ms());
            if s.playhead_ms != ms {
                s.playhead_ms = ms;
                cx.notify();
            }
        });
    }

    pub(super) fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let zoom = tl::clamp_zoom(zoom);
        self.state.update(cx, |s, cx| {
            if (s.timeline_zoom - zoom).abs() > f32::EPSILON {
                s.timeline_zoom = zoom;
                cx.notify();
            }
        });
    }

    /// Appends a media-bin asset to the timeline (audio goes to the music lane).
    fn add_to_timeline(&mut self, asset_id: String, cx: &mut Context<Self>) {
        self.edit(cx, |s| {
            let Some(asset) = s.project.asset(&asset_id).cloned() else {
                return false;
            };
            let timeline = &mut s.project.timeline;
            if asset.kind == MediaKind::Audio {
                let mut clip = AudioClip::new(&asset);
                clip.start_ms = music_end_ms(timeline);
                timeline.music.push(clip);
            } else {
                let ms = match asset.kind {
                    MediaKind::Video => asset.duration_ms.unwrap_or(tl::IMAGE_CLIP_MS).max(tl::MIN_CLIP_MS),
                    _ => tl::IMAGE_CLIP_MS,
                };
                let clip = Clip::new(&asset, ms);
                s.selected_clip = Some(clip.id.clone());
                timeline.clips.push(clip);
            }
            true
        });
    }

    /// Opens a file dialog and adds the chosen files to the media bin.
    /// With `to_music`, audio files are also placed on the music lane.
    pub(super) fn import(&mut self, to_music: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(if to_music { "Add music" } else { "Import" }.into()),
        });
        cx.spawn(async move |this, cx| {
            let paths: Vec<PathBuf> = match rx.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(err)) => {
                    log::warn!("file dialog failed: {err:#}");
                    return;
                }
                _ => return,
            };
            this.update(cx, |this, cx| {
                let mut music = Vec::new();
                this.state.update(cx, |s, cx| {
                    for path in paths {
                        match MediaAsset::from_path(&path) {
                            Ok(asset) => {
                                let is_audio = asset.kind == MediaKind::Audio;
                                let id = s.project.add_asset(asset);
                                if to_music && is_audio {
                                    music.push(id);
                                }
                            }
                            Err(err) => log::warn!("skipping {}: {err}", path.display()),
                        }
                    }
                    s.dirty = true;
                    cx.notify();
                });
                for id in music {
                    this.add_to_timeline(id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    // ---------------------------------------------------------------------
    // Playback
    // ---------------------------------------------------------------------

    pub(super) fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.state.read(cx).playing {
            self.state.update(cx, |s, cx| {
                s.playing = false;
                cx.notify();
            });
            self.play_task = None;
        } else {
            self.play(cx);
        }
    }

    fn play(&mut self, cx: &mut Context<Self>) {
        let started = self.state.update(cx, |s, cx| {
            let end = s.project.timeline.duration_ms();
            if end == 0 {
                return false;
            }
            if s.playhead_ms >= end {
                s.playhead_ms = 0;
            }
            s.playing = true;
            cx.notify();
            true
        });
        if !started {
            return;
        }
        let state = self.state.clone();
        self.play_task = Some(cx.spawn(async move |_, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let now = Instant::now();
                let elapsed = now.duration_since(last).as_millis() as u64;
                last = now;
                let keep_going = state.update(cx, |s, cx| {
                    if !s.playing {
                        return false;
                    }
                    let end = s.project.timeline.duration_ms();
                    s.playhead_ms = (s.playhead_ms + elapsed).min(end);
                    if s.playhead_ms >= end {
                        s.playing = false;
                    }
                    cx.notify();
                    s.playing
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn skip_next(&mut self, cx: &mut Context<Self>) {
        let s = self.state.read(cx);
        let timeline = &s.project.timeline;
        let at = s.playhead_ms;
        let next = (0..timeline.clips.len())
            .map(|i| timeline.clip_start_ms(i))
            .find(|&start| start > at)
            .unwrap_or_else(|| timeline.duration_ms());
        self.seek(next, cx);
    }

    // ---------------------------------------------------------------------
    // Pointer / keyboard
    // ---------------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Only when the editor itself (not the prompt input) has focus.
        if !self.focus.is_focused(window) {
            return;
        }
        let ks = &event.keystroke;
        let cmd = ks.modifiers.platform || ks.modifiers.control;
        match ks.key.as_str() {
            "delete" | "backspace" => self.delete_selected(cx),
            "space" => self.toggle_play(cx),
            "z" if cmd && ks.modifiers.shift => self.redo(cx),
            "z" if cmd => self.undo(cx),
            "y" if cmd => self.redo(cx),
            "s" if !cmd => self.split(cx),
            "escape" => self.select(None, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.clone() else {
            return;
        };
        if !event.dragging() {
            // Button released outside the window.
            self.finish_drag(cx);
            return;
        }
        match drag {
            Drag::Playhead => {
                let ms = self.content_ms(event.position.x, cx);
                self.seek(ms, cx);
            }
            Drag::Zoom => {
                let f = crate::components::drag_slider::fraction_at(self.zoom_bounds.get(), event.position.x);
                self.set_zoom(tl::fraction_to_zoom(f), cx);
            }
            Drag::Clip { index, start_x, moved, .. } => {
                let dx = f32::from(event.position.x - start_x);
                self.drag = Some(Drag::Clip {
                    index,
                    start_x,
                    dx,
                    moved: moved || dx.abs() > 4.0,
                });
                cx.notify();
            }
        }
    }

    pub(super) fn finish_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if let Drag::Clip {
            index, dx, moved: true, ..
        } = drag
        {
            self.edit(cx, |s| {
                let timeline = &mut s.project.timeline;
                let Some(clip) = timeline.clips.get(index) else {
                    return false;
                };
                let center = timeline.clip_start_ms(index) as f32 + clip.duration_ms as f32 / 2.0 + dx / s.timeline_zoom * 1000.0;
                let target = tl::drop_index(timeline, index, center.max(0.0) as u64);
                tl::move_clip(timeline, index, target)
            });
        }
        cx.notify();
    }

    /// Timeline position (ms) of a window x coordinate inside the tracks area.
    pub(super) fn content_ms(&self, x: Pixels, cx: &Context<Self>) -> u64 {
        let bounds = self.track_scroll.bounds();
        let offset = self.track_scroll.offset();
        let local = f32::from(x - bounds.origin.x - offset.x);
        tl::px_to_ms(local, self.state.read(cx).timeline_zoom)
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    /// Size of the preview player fitted into the space left by the chrome.
    fn player_size(&self, aspect: f32, window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        let avail_w = f32::from(vp.width) - f32::from(theme::SIDEBAR_WIDTH) - 48. - SIDE_COLUMN_WIDTH - 24.;
        let avail_h = f32::from(vp.height) - f32::from(theme::TOP_BAR_HEIGHT) - TIMELINE_HEIGHT - 48. - 64. - 16.;
        fit(aspect, avail_w.max(160.), avail_h.max(120.))
    }

    fn render_player(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let (w, h) = self.player_size(s.project.settings.aspect.ratio(), window);
        let timeline = &s.project.timeline;
        let total = timeline.duration_ms();
        let playing = s.playing;
        let time = format!("{} / {}", format_time(s.playhead_ms), format_time(total));

        let content: AnyElement = if let Some(frame) = &self.preview {
            img(frame.clone())
                .size_full()
                .rounded(theme::RADIUS_LG)
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            let clip = tl::clip_index_at(timeline, s.playhead_ms.min(total.saturating_sub(1))).map(|i| &timeline.clips[i]);
            let asset = clip.and_then(|c| s.project.asset(&c.asset_id));
            let seed = clip.map(|c| c.label.clone()).unwrap_or_else(|| s.project.name.clone());
            let still = asset.and_then(still_path);
            div()
                .size_full()
                .rounded(theme::RADIUS_LG)
                .bg(theme::placeholder_gradient(&seed))
                .when(timeline.clips.is_empty(), |d| {
                    d.flex().items_center().justify_center().child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .text_color(theme::on_surface_variant())
                            .text_size(px(13.))
                            .child(icon("movie").size(px(36.)))
                            .child("Click a clip in the Media Bin to start your timeline"),
                    )
                })
                .when_some(still, |d, path| {
                    d.child(
                        img(path)
                            .size_full()
                            .rounded(theme::RADIUS_LG)
                            .object_fit(ObjectFit::Cover)
                            .with_fallback(|| div().into_any_element()),
                    )
                })
                .into_any_element()
        };

        let control = |id: &'static str, name: &str, filled: bool| {
            div().id(id).cursor_pointer().hover(|s| s.opacity(0.8)).child(
                if filled { icon_filled(name) } else { icon(name) }
                    .size(px(24.))
                    .text_color(theme::on_surface()),
            )
        };

        div()
            .id("player")
            .group("player")
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .rounded(theme::RADIUS_LG)
            .overflow_hidden()
            .bg(theme::surface_container_lowest())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx)))
            .child(div().size_full().rounded(theme::RADIUS_LG).opacity(0.8).child(content))
            .child(
                // Hover overlay with transport controls.
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .p_6()
                    .rounded(theme::RADIUS_LG)
                    .opacity(0.0)
                    .group_hover("player", |s| s.opacity(1.0))
                    .bg(linear_gradient(
                        0.,
                        linear_color_stop(gpui::black().opacity(0.6), 0.),
                        linear_color_stop(gpui::black().opacity(0.0), 0.5),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_4()
                                    .child(control("player-play", if playing { "pause" } else { "play_arrow" }, true).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_play(cx);
                                        }),
                                    ))
                                    .child(control("player-next", "skip_next", false).on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.skip_next(cx);
                                    })))
                                    .child(div().text_size(px(12.)).text_color(theme::on_surface()).child(time)),
                            )
                            .child(
                                control("player-fullscreen", "fullscreen", false).on_click(cx.listener(|_, _, window, cx| {
                                    cx.stop_propagation();
                                    window.toggle_fullscreen();
                                })),
                            ),
                    ),
            )
    }

    fn render_activity(&self) -> impl IntoElement {
        div()
            .id("ai-activity")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .overflow_y_scroll()
            .when(!self.activity.is_empty(), |d| {
                d.child(section_title("AI ACTIVITY").mb_1())
                    .children(self.activity.iter().enumerate().map(|(i, a)| {
                        div()
                            .id(("activity", i))
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .py_3()
                            .rounded(theme::RADIUS_MD)
                            .bg(theme::surface_container_low())
                            .child(icon("auto_awesome").size(px(16.)).text_color(theme::primary()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .text_color(theme::on_surface())
                                    .truncate()
                                    .child(a.prompt.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(theme::on_surface_variant())
                                    .child(a.status.clone()),
                            )
                    }))
            })
    }

    fn render_media_bin(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let square = (SIDE_COLUMN_WIDTH - BIN_GAP) / 2.;
        let wide_h = SIDE_COLUMN_WIDTH * 9. / 16.;

        // Bento layout: two squares, then one wide tile, repeated.
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut pending: Vec<AnyElement> = Vec::new();
        for (i, asset) in s.project.assets.iter().enumerate() {
            if i % 3 == 2 {
                rows.push(self.bin_tile(i, asset, SIDE_COLUMN_WIDTH, wide_h, cx).into_any_element());
            } else {
                pending.push(self.bin_tile(i, asset, square, square, cx).into_any_element());
                if pending.len() == 2 {
                    rows.push(bin_row(std::mem::take(&mut pending)));
                }
            }
        }
        let import = div()
            .id("bin-import")
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_1()
            .size(px(square))
            .rounded(theme::RADIUS_MD)
            .bg(theme::surface_container())
            .border_2()
            .border_dashed()
            .border_color(theme::outline_variant().opacity(0.3))
            .cursor_pointer()
            .hover(|s| s.border_color(theme::primary().opacity(0.5)))
            .child(icon("add_to_photos"))
            .child(div().text_size(px(10.)).text_color(theme::on_surface_variant()).child("Import"))
            .on_click(cx.listener(|this, _, _, cx| this.import(false, cx)));
        pending.push(import.into_any_element());
        rows.push(bin_row(pending));

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDE_COLUMN_WIDTH))
            .h_full()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_2()
                    .child(section_title("MEDIA BIN"))
                    .child(icon("filter_list").size(px(16.))),
            )
            .child(
                div()
                    .id("media-bin")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(BIN_GAP))
                    .overflow_y_scroll()
                    .children(rows),
            )
    }

    fn bin_tile(&self, i: usize, asset: &MediaAsset, w: f32, h: f32, cx: &Context<Self>) -> impl IntoElement {
        let id = asset.id.clone();
        let kind_icon = match asset.kind {
            MediaKind::Video => "movie",
            MediaKind::Image => "image",
            MediaKind::Audio => "music_note",
        };
        let badge = match (asset.kind, asset.duration_ms) {
            (MediaKind::Image, _) => None,
            (_, Some(ms)) => Some(tl::format_short(ms)),
            _ => None,
        };
        let large = w > SIDE_COLUMN_WIDTH / 2.;
        div()
            .id(("bin-asset", i))
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .rounded(theme::RADIUS_MD)
            .overflow_hidden()
            .bg(theme::placeholder_gradient(&asset.name))
            .border_2()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .hover(|s| s.border_color(theme::primary()))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(kind_icon).size(px(28.)).text_color(theme::on_surface().opacity(0.35))),
            )
            .when_some(still_path(asset), |d, path| {
                d.child(
                    img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(|| div().into_any_element()),
                )
            })
            .child(
                div()
                    .absolute()
                    .left_2()
                    .bottom_1()
                    .max_w(px(w - 56.))
                    .truncate()
                    .text_size(px(10.))
                    .text_color(theme::on_surface().opacity(0.7))
                    .child(asset.name.clone()),
            )
            .when_some(badge, |d, badge| {
                d.child(
                    div()
                        .absolute()
                        .right(px(if large { 8. } else { 4. }))
                        .bottom(px(if large { 8. } else { 4. }))
                        .px(px(if large { 8. } else { 4. }))
                        .rounded(px(4.))
                        .bg(gpui::black().opacity(0.5))
                        .text_size(px(if large { 12. } else { 10. }))
                        .text_color(theme::on_surface())
                        .child(badge),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.add_to_timeline(id.clone(), cx)))
    }
}

/// Fits a box of `aspect` (w / h) into `max_w` x `max_h`.
pub(super) fn fit(aspect: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    let aspect = if aspect > 0.0 { aspect } else { 16. / 9. };
    let (mut w, mut h) = (max_w, max_w / aspect);
    if h > max_h {
        h = max_h;
        w = h * aspect;
    }
    (w.floor(), h.floor())
}

/// Still image usable as a thumbnail / preview for an asset.
pub(super) fn still_path(asset: &MediaAsset) -> Option<PathBuf> {
    asset
        .thumbnail
        .clone()
        .or_else(|| (asset.kind == MediaKind::Image).then(|| asset.path.clone()))
}

fn music_end_ms(timeline: &Timeline) -> u64 {
    timeline
        .music
        .iter()
        .map(|m| m.start_ms + m.duration_ms.unwrap_or_else(|| timeline.duration_ms().saturating_sub(m.start_ms)))
        .max()
        .unwrap_or(0)
}

fn bin_row(children: Vec<AnyElement>) -> AnyElement {
    div().flex().flex_none().gap(px(BIN_GAP)).children(children).into_any_element()
}

/// "MEDIA BIN"-style section header (Manrope, bold, receded).
pub(super) fn section_title(text: &'static str) -> gpui::Div {
    div()
        .font_family(theme::FONT_HEADLINE)
        .font_weight(FontWeight::BOLD)
        .text_size(px(14.))
        .text_color(theme::on_surface_variant())
        .child(text)
}

impl Focusable for EditorScreen {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for EditorScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inspector = self
            .state
            .read(cx)
            .selected_clip
            .as_ref()
            .is_some_and(|id| tl::index_of(&self.state.read(cx).project.timeline, id).is_some());
        let side: AnyElement = if inspector {
            self.render_inspector(cx).into_any_element()
        } else {
            self.render_media_bin(cx).into_any_element()
        };
        div()
            .id("editor")
            .track_focus(&self.focus)
            .key_context("Editor")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::background())
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_drag(cx)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .p_6()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_4()
                            .items_center()
                            .child(self.render_player(window, cx))
                            .child(div().w_full().child(self.prompt.clone()))
                            .child(div().w_full().flex_1().min_h_0().flex().flex_col().child(self.render_activity())),
                    )
                    .child(side),
            )
            .child(self.render_timeline(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_respects_both_bounds() {
        assert_eq!(fit(16. / 9., 640., 1000.), (640., 360.));
        assert_eq!(fit(9. / 16., 640., 400.), (225., 400.));
        assert_eq!(fit(0.0, 160., 90.), (160., 90.));
    }

    #[test]
    fn music_appends_after_existing_beds() {
        let audio = MediaAsset::from_path("/tmp/a.mp3").unwrap();
        let mut timeline = Timeline::default();
        assert_eq!(music_end_ms(&timeline), 0);
        let mut bed = AudioClip::new(&audio);
        bed.start_ms = 1000;
        bed.duration_ms = Some(4000);
        timeline.music.push(bed);
        assert_eq!(music_end_ms(&timeline), 5000);
    }
}
