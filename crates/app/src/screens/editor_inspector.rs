//! Compact clip inspector shown in the editor's right column while a clip
//! is selected (replaces the Media Bin).

use super::editor::{EditorScreen, SIDE_COLUMN_WIDTH, section_title, still_path};
use super::editor_timeline::{ROLES, role_label, role_style};
use super::timeline::{self as tl, MotionPreset};
use crate::components::{chip, icon, icon_button};
use crate::theme;
use gpui::{Context, Div, FontWeight, ObjectFit, SharedString, div, img, prelude::*, px};
use premiere_core::{Clip, Transition};

/// Duration stepper increment.
const STEP_MS: u64 = 500;

fn field(title: &'static str) -> Div {
    div().flex().flex_col().gap_2().child(
        div()
            .text_size(px(10.))
            .font_weight(FontWeight::BOLD)
            .text_color(theme::on_surface_variant())
            .child(title),
    )
}

fn small_chip(id: impl Into<gpui::ElementId>, text: impl Into<SharedString>, selected: bool) -> gpui::Stateful<Div> {
    chip(id, text, selected).px_3().py_1().text_size(px(12.))
}

impl EditorScreen {
    /// Applies `f` to the selected clip through [`EditorScreen::edit`].
    fn edit_selected(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Clip, usize) -> bool) {
        self.edit(cx, |s| {
            let Some(id) = s.selected_clip.clone() else {
                return false;
            };
            let Some(index) = tl::index_of(&s.project.timeline, &id) else {
                return false;
            };
            f(&mut s.project.timeline.clips[index], index)
        });
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let timeline = &s.project.timeline;
        let Some(index) = s.selected_clip.as_deref().and_then(|id| tl::index_of(timeline, id)) else {
            return div();
        };
        let clip = &timeline.clips[index];
        let (role_icon, accent, _) = role_style(clip.role);
        let still = s.project.asset(&clip.asset_id).and_then(still_path);
        let preset = MotionPreset::detect(&clip.motion);
        let transition = clip.transition_in;
        let duration = clip.duration_ms;
        let start = timeline.clip_start_ms(index);

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .mb_2()
            .child(section_title("CLIP INSPECTOR"))
            .child(icon_button("inspector-close", "close").on_click(cx.listener(|this, _, _, cx| this.select(None, cx))));

        let preview = div()
            .relative()
            .flex_none()
            .w_full()
            .h(px(SIDE_COLUMN_WIDTH * 9. / 16. * 0.75))
            .rounded(theme::RADIUS_MD)
            .overflow_hidden()
            .bg(theme::placeholder_gradient(&clip.label))
            .when_some(still, |d, path| {
                d.child(
                    img(path)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(|| div().into_any_element()),
                )
            })
            .child(
                div()
                    .absolute()
                    .left_3()
                    .bottom_3()
                    .right_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(theme::glass())
                    .child(icon(role_icon).size(px(16.)).text_color(accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(clip.label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::on_surface_variant())
                            .child(crate::components::format_time(start)),
                    ),
            );

        let stepper = div()
            .flex()
            .items_center()
            .justify_between()
            .p_1()
            .rounded(px(10.))
            .bg(theme::surface_container_highest())
            .child(icon_button("dur-minus", "remove").on_click(cx.listener(|this, _, _, cx| {
                this.edit_selected(cx, |c, _| {
                    let next = c.duration_ms.saturating_sub(STEP_MS).max(tl::MIN_CLIP_MS);
                    let changed = next != c.duration_ms;
                    c.duration_ms = next;
                    changed
                })
            })))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .child(tl::format_seconds(duration)),
            )
            .child(icon_button("dur-plus", "add").on_click(cx.listener(|this, _, _, cx| {
                this.edit_selected(cx, |c, _| {
                    c.duration_ms += STEP_MS;
                    true
                })
            })));

        let roles = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(ROLES.into_iter().enumerate().map(|(i, role)| {
                small_chip(("role", i), role_label(role), clip.role == role).on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_selected(cx, |c, _| {
                        let changed = c.role != role;
                        c.role = role;
                        changed
                    })
                }))
            }));

        let motions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(MotionPreset::ALL.into_iter().enumerate().map(|(i, p)| {
                small_chip(("motion", i), p.label(), preset == Some(p)).on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_selected(cx, |c, _| {
                        let spec = p.spec();
                        let changed = c.motion != spec;
                        c.motion = spec;
                        changed
                    })
                }))
            }))
            .when(preset.is_none(), |d| d.child(small_chip("motion-custom", "Custom (AI)", true)));

        let transitions = if index == 0 {
            div()
                .text_size(px(12.))
                .text_color(theme::on_surface_variant())
                .child("The first clip has no incoming transition.")
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    small_chip("transition-none", "None", transition.is_none()).on_click(cx.listener(|this, _, _, cx| {
                        this.edit_selected(cx, |c, _| c.transition_in.take().is_some());
                    })),
                )
                .children(tl::TRANSITIONS.into_iter().enumerate().map(|(i, kind)| {
                    let selected = transition.is_some_and(|t| t.kind == kind);
                    small_chip(("transition", i), tl::transition_label(kind), selected).on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_selected(cx, |c, index| {
                            if index == 0 || c.transition_in.is_some_and(|t| t.kind == kind) {
                                return false;
                            }
                            let max = c.duration_ms / 2;
                            c.transition_in = Some(Transition {
                                kind,
                                duration_ms: tl::default_transition_ms(kind).min(max),
                            });
                            true
                        })
                    }))
                }))
        };

        let delete = div()
            .id("inspector-delete")
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .py_3()
            .rounded(theme::RADIUS_MD)
            .cursor_pointer()
            .bg(theme::error().opacity(0.1))
            .hover(|s| s.bg(theme::error().opacity(0.2)))
            .text_color(theme::error())
            .text_size(px(13.))
            .font_weight(FontWeight::BOLD)
            .child(icon("delete").size(px(18.)).text_color(theme::error()))
            .child("Delete clip")
            .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx)));

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDE_COLUMN_WIDTH))
            .h_full()
            .gap_4()
            .child(header)
            .child(
                div()
                    .id("inspector-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap_5()
                    .overflow_y_scroll()
                    .child(preview)
                    .child(field("DURATION").child(stepper))
                    .child(field("ROLE").child(roles))
                    .child(field("MOTION").child(motions))
                    .child(field("TRANSITION IN").child(transitions))
                    .child(delete),
            )
    }
}
