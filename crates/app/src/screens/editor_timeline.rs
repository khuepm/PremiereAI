//! Smart Timeline panel of the editor: toolbar, colour-coded clip blocks,
//! transition markers, music lane and the draggable playhead.

use super::editor::{Drag, EditorScreen, TIMELINE_HEIGHT};
use super::timeline as tl;
use crate::components::drag_slider::{drag_slider, fraction_at};
use crate::components::{format_time, icon};
use crate::theme;
use gpui::{AnyElement, Context, FontWeight, Hsla, MouseButton, MouseDownEvent, Window, div, prelude::*, px};
use premiere_core::{AudioClip, Clip, ClipRole, TransitionKind};

const VIDEO_TRACK_H: f32 = 64.;
const MUSIC_TRACK_H: f32 = 32.;
const TRACK_GAP: f32 = 8.;
const BLOCK_GAP: f32 = 4.;
/// Extra scrollable space after the last clip.
const TAIL_PX: f32 = 240.;

/// Icon, accent and fill colour of a clip block by semantic role.
pub(super) fn role_style(role: ClipRole) -> (&'static str, Hsla, Hsla) {
    match role {
        ClipRole::Face => ("face", theme::secondary(), theme::secondary_container().opacity(0.4)),
        ClipRole::CloseUp => ("movie", theme::secondary(), theme::secondary_container().opacity(0.4)),
        ClipRole::Aerial => ("landscape", theme::primary(), theme::primary_container().opacity(0.4)),
        ClipRole::AiGenerated => ("auto_fix", theme::tertiary(), theme::tertiary_container().opacity(0.4)),
        ClipRole::Title => ("draw", theme::success(), theme::success().opacity(0.16)),
        ClipRole::Scene => ("image", theme::on_surface_variant(), theme::surface_bright().opacity(0.8)),
    }
}

pub(super) fn role_label(role: ClipRole) -> &'static str {
    match role {
        ClipRole::Scene => "Scene",
        ClipRole::Face => "Face",
        ClipRole::Aerial => "Aerial",
        ClipRole::CloseUp => "Close-up",
        ClipRole::Title => "Title",
        ClipRole::AiGenerated => "AI generated",
    }
}

pub(super) const ROLES: [ClipRole; 6] = [
    ClipRole::Scene,
    ClipRole::Face,
    ClipRole::Aerial,
    ClipRole::CloseUp,
    ClipRole::Title,
    ClipRole::AiGenerated,
];

/// Deterministic bar heights (0..1) for the waveform-like music pattern.
pub(super) fn waveform(seed: &str, bars: usize) -> Vec<f32> {
    const SHAPE: [f32; 8] = [0.5, 0.75, 0.25, 1.0, 0.5, 0.75, 1.0, 0.66];
    let mut h = seed.bytes().fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
    (0..bars)
        .map(|i| {
            h ^= h << 13;
            h ^= h >> 17;
            h ^= h << 5;
            let jitter = (h % 100) as f32 / 100.0 * 0.4 - 0.2;
            (SHAPE[i % SHAPE.len()] + jitter).clamp(0.15, 1.0)
        })
        .collect()
}

impl EditorScreen {
    pub(super) fn render_timeline(&self, _window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h(px(TIMELINE_HEIGHT))
            .bg(theme::surface_container_low())
            .p_6()
            .gap_4()
            .child(self.render_toolbar(cx))
            .child(self.render_tracks(cx))
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let zoom = s.timeline_zoom;
        let has_selection = s.selected_clip.is_some();
        let can_split = tl::clip_index_at(&s.project.timeline, s.playhead_ms).is_some();
        let time = format!("{} / {}", format_time(s.playhead_ms), format_time(s.project.timeline.duration_ms()));
        let tool = |id: &'static str, name: &'static str, enabled: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(6.))
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(theme::surface_container_highest())))
                .when(!enabled, |d| d.opacity(0.35))
                .child(icon(name).size(px(18.)))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(theme::primary())
                            .child(icon("tune").text_color(theme::primary()))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).child("Smart Timeline")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(tool("tl-undo", "undo", self.history.can_undo()).on_click(cx.listener(|this, _, _, cx| this.undo(cx))))
                            .child(tool("tl-redo", "redo", self.history.can_redo()).on_click(cx.listener(|this, _, _, cx| this.redo(cx))))
                            .child(tool("tl-split", "content_cut", can_split).on_click(cx.listener(|this, _, _, cx| this.split(cx))))
                            .child(
                                tool("tl-delete", "delete", has_selection).on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().mr_4().text_size(px(12.)).text_color(theme::on_surface_variant()).child(time))
                    .child(
                        tool("tl-zoom-out", "zoom_out", zoom > tl::ZOOM_MIN)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_zoom(zoom / 1.5, cx))),
                    )
                    .child(
                        div().w(px(128.)).child(
                            drag_slider(
                                "tl-zoom",
                                tl::zoom_to_fraction(zoom),
                                self.zoom_bounds.clone(),
                                theme::primary(),
                                px(4.),
                                false,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                    let f = fraction_at(this.zoom_bounds.get(), e.position.x);
                                    this.set_zoom(tl::fraction_to_zoom(f), cx);
                                    this.drag = Some(Drag::Zoom);
                                }),
                            ),
                        ),
                    )
                    .child(
                        tool("tl-zoom-in", "zoom_in", zoom < tl::ZOOM_MAX)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_zoom(zoom * 1.5, cx))),
                    ),
            )
    }

    fn render_tracks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let zoom = s.timeline_zoom;
        let timeline = &s.project.timeline;
        let total_ms = timeline.duration_ms();
        let music_end = timeline
            .music
            .iter()
            .map(|m| m.start_ms + music_len(m, total_ms))
            .max()
            .unwrap_or(0);
        let content_w = tl::ms_to_px(total_ms.max(music_end), zoom) + TAIL_PX;
        let playhead_x = tl::ms_to_px(s.playhead_ms, zoom);
        let selected = s.selected_clip.clone();
        let dragging = match &self.drag {
            Some(Drag::Clip {
                index, dx, moved: true, ..
            }) => Some((*index, *dx)),
            _ => None,
        };

        let mut blocks: Vec<AnyElement> = Vec::new();
        let mut dragged: Option<AnyElement> = None;
        for (i, clip) in timeline.clips.iter().enumerate() {
            let left = tl::ms_to_px(timeline.clip_start_ms(i), zoom);
            let width = (tl::ms_to_px(clip.duration_ms, zoom) - BLOCK_GAP).max(6.);
            let is_selected = selected.as_deref() == Some(clip.id.as_str());
            match dragging {
                Some((index, dx)) if index == i => {
                    dragged = Some(self.clip_block(i, clip, left + dx, width, true, true, cx));
                }
                _ => blocks.push(self.clip_block(i, clip, left, width, is_selected, false, cx)),
            }
        }
        let markers = timeline.clips.iter().enumerate().skip(1).filter_map(|(i, clip)| {
            let t = clip.transition_in.filter(|t| t.kind != TransitionKind::Cut)?;
            let x = tl::ms_to_px(timeline.clip_start_ms(i) + t.duration_ms / 2, zoom);
            Some(transition_marker(i, x))
        });

        let music: Vec<AnyElement> = timeline
            .music
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let left = tl::ms_to_px(m.start_ms, zoom);
                let width = tl::ms_to_px(music_len(m, total_ms), zoom).max(48.);
                music_block(i, m, left, width)
            })
            .collect();
        let add_music = timeline.music.is_empty().then(|| {
            div()
                .id("add-music")
                .absolute()
                .left_0()
                .top_0()
                .h(px(MUSIC_TRACK_H))
                .px_4()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(theme::outline_variant().opacity(0.4))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(theme::on_surface_variant())
                .hover(|s| s.text_color(theme::on_surface()).border_color(theme::primary().opacity(0.5)))
                .child(icon("library_music").size(px(16.)))
                .child("Add music")
                .on_click(cx.listener(|this, _, _, cx| this.import(true, cx)))
        });

        div()
            .id("timeline-tracks")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .track_scroll(&self.track_scroll)
            .child(
                div()
                    .id("timeline-content")
                    .relative()
                    .h_full()
                    .w(px(content_w))
                    .min_w_full()
                    .py_2()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus);
                            let ms = this.content_ms(e.position.x, cx);
                            this.seek(ms, cx);
                            this.drag = Some(Drag::Playhead);
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(VIDEO_TRACK_H))
                            .w_full()
                            .children(blocks)
                            .children(markers)
                            .children(dragged),
                    )
                    .child(
                        div()
                            .relative()
                            .mt(px(TRACK_GAP))
                            .h(px(MUSIC_TRACK_H))
                            .w_full()
                            .children(music)
                            .children(add_music),
                    )
                    .child(
                        // Playhead
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(playhead_x - 1.))
                            .w(px(2.))
                            .bg(theme::secondary())
                            .child(
                                div()
                                    .absolute()
                                    .top(px(-4.))
                                    .left(px(-4.))
                                    .size(px(10.))
                                    .rounded_full()
                                    .bg(theme::secondary()),
                            ),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn clip_block(&self, i: usize, clip: &Clip, left: f32, width: f32, selected: bool, lifted: bool, cx: &Context<Self>) -> AnyElement {
        let (icon_name, accent, fill) = role_style(clip.role);
        let id = clip.id.clone();
        div()
            .id(("clip", i))
            .absolute()
            .top_0()
            .left(px(left))
            .w(px(width))
            .h(px(VIDEO_TRACK_H))
            .flex()
            .items_center()
            .px_3()
            .gap_2()
            .overflow_hidden()
            .rounded(px(8.))
            .bg(theme::surface_container_low())
            .child(div().absolute().inset_0().bg(fill))
            .border_1()
            .border_color(accent.opacity(0.2))
            .when(selected, |d| d.border_2().border_color(accent))
            .when(lifted, |d| d.opacity(0.85))
            .cursor_grab()
            .child(icon(icon_name).size(px(16.)).text_color(accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::on_surface())
                    .child(clip.label.clone()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus);
                    this.select(Some(id.clone()), cx);
                    this.drag = Some(Drag::Clip {
                        index: i,
                        start_x: e.position.x,
                        dx: 0.,
                        moved: false,
                    });
                }),
            )
            .into_any_element()
    }
}

fn music_len(m: &AudioClip, total_ms: u64) -> u64 {
    m.duration_ms.unwrap_or_else(|| total_ms.saturating_sub(m.start_ms))
}

fn transition_marker(i: usize, x: f32) -> AnyElement {
    // Straddles the top edge of the video track so it never hides labels.
    let size = 16.;
    div()
        .id(("transition", i))
        .absolute()
        .top(px(-size / 2.))
        .left(px(x - size / 2.))
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme::surface_container_highest())
        .border_1()
        .border_color(theme::tertiary().opacity(0.5))
        .child(icon("animation").size(px(10.)).text_color(theme::tertiary()))
        .into_any_element()
}

fn music_block(i: usize, m: &AudioClip, left: f32, width: f32) -> AnyElement {
    let inner = (width - 24.).max(0.);
    let bars = ((inner / 5.) as usize).min(600);
    div()
        .id(("music", i))
        .absolute()
        .top_0()
        .left(px(left))
        .w(px(width))
        .h(px(MUSIC_TRACK_H))
        .flex()
        .items_center()
        .px_3()
        .overflow_hidden()
        .rounded(px(8.))
        .bg(theme::surface_container_highest().opacity(0.6))
        .border_1()
        .border_color(theme::outline_variant().opacity(0.1))
        .child(
            div().flex().items_end().gap(px(1.)).h(px(16.)).children(
                waveform(&m.asset_id, bars)
                    .into_iter()
                    .map(|h| div().w(px(4.)).h(px(16. * h)).bg(theme::on_surface_variant().opacity(0.3))),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_is_deterministic_and_bounded() {
        let a = waveform("abc", 50);
        assert_eq!(a, waveform("abc", 50));
        assert_eq!(a.len(), 50);
        assert!(a.iter().all(|h| (0.15..=1.0).contains(h)));
        assert_ne!(a, waveform("xyz", 50));
    }
}
