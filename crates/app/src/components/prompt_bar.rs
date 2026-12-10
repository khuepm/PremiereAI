//! The AI Prompt Bar – the signature component of the design system.

use super::{InputEvent, TextInput, icon};
use crate::theme;
use gpui::{Context, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Window, div, prelude::*, px};

/// Emitted when the user submits a prompt (Enter or the action button).
#[derive(Debug, Clone)]
pub struct PromptSubmitted(pub String);

pub struct PromptBar {
    input: Entity<TextInput>,
    action_label: Option<SharedString>,
}

impl EventEmitter<PromptSubmitted> for PromptBar {}

impl PromptBar {
    /// `action_label`: `Some("Generate")` renders a text button, `None` a round send button.
    pub fn new(placeholder: impl Into<SharedString>, action_label: Option<&str>, cx: &mut Context<Self>) -> Self {
        let placeholder = placeholder.into();
        let input = cx.new(|cx| TextInput::new(placeholder, cx));
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Submit(_) = event {
                this.submit(cx);
            }
        })
        .detach();
        Self {
            input,
            action_label: action_label.map(|s| SharedString::from(s.to_string())),
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.update(cx, |input, cx| input.clear(cx));
        cx.emit(PromptSubmitted(text));
    }
}

impl Focusable for PromptBar {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for PromptBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).is_focused(window);
        let action = match &self.action_label {
            Some(label) => super::ghost_button("prompt-action", label.clone()).into_any_element(),
            None => div()
                .id("prompt-action")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(40.))
                .rounded_full()
                .cursor_pointer()
                .bg(theme::primary_gradient())
                .hover(|s| s.opacity(0.9))
                .child(super::icon_filled("send").text_color(theme::on_primary()))
                .into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .gap_4()
            .w_full()
            .px_6()
            .py_3()
            .rounded_full()
            .bg(theme::glass())
            .border_1()
            .border_color(if focused {
                theme::primary_dim().opacity(0.6)
            } else {
                theme::outline_variant().opacity(0.1)
            })
            .text_size(px(15.))
            .line_height(px(28.))
            .text_color(theme::on_surface())
            .child(icon("auto_awesome").size(px(24.)).text_color(theme::primary()))
            .child(self.input.clone())
            .child(
                div()
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.submit(cx)))
                    .child(action),
            )
    }
}
