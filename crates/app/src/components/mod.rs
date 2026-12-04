//! Obsidian Flow component kit.
//!
//! Small builder functions returning GPUI elements, so screens can keep
//! chaining style / event methods. Everything here follows the design
//! rules documented in [`crate::theme`].
#![allow(dead_code)]

pub mod media_thumb;
pub mod drag_slider;
pub mod prompt_bar;
pub mod slider;
pub mod text_input;

#[allow(unused_imports)]
pub use prompt_bar::{PromptBar, PromptSubmitted};
#[allow(unused_imports)]
pub use text_input::{InputEvent, TextInput};

use crate::theme;
use gpui::{Div, ElementId, FontWeight, Hsla, Pixels, SharedString, Stateful, Svg, div, prelude::*, px, relative, svg};

/// A Material Symbols icon by name (`assets/icons/<name>.svg`), 20px,
/// `on-surface-variant` by default. Use `icon_filled` for the FILL=1 variant.
pub fn icon(name: &str) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(20.))
        .flex_none()
        .text_color(theme::on_surface_variant())
}

pub fn icon_filled(name: &str) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}-fill.svg")))
        .size(px(20.))
        .flex_none()
        .text_color(theme::on_surface_variant())
}

fn button_base(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap_2()
        .cursor_pointer()
        .font_weight(FontWeight::BOLD)
        .text_size(px(14.))
}

/// Primary (AI action) button: gradient fill, `on-primary` text, pill shape.
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button_base(id)
        .px_6()
        .py_2()
        .rounded_full()
        .bg(theme::primary_gradient())
        .text_color(theme::on_primary())
        .hover(|s| s.opacity(0.9))
        .child(label.into())
}

/// Secondary (utility) button: tonal surface, white text.
pub fn secondary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button_base(id)
        .px_6()
        .py_3()
        .rounded(theme::RADIUS_MD)
        .bg(theme::surface_container_highest())
        .text_color(theme::on_surface())
        .hover(|s| s.bg(theme::surface_bright()))
        .child(label.into())
}

/// Tertiary (minimal) button: no background, lavender text.
pub fn ghost_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button_base(id)
        .px_4()
        .py_2()
        .rounded_full()
        .bg(theme::primary().opacity(0.1))
        .text_color(theme::primary())
        .hover(|s| s.bg(theme::primary().opacity(0.2)))
        .child(label.into())
}

/// Square icon-only button.
pub fn icon_button(id: impl Into<ElementId>, name: &str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_container_highest()))
        .child(icon(name))
}

/// Tonal card container (`surface-container-low`, large radius, no border).
pub fn card() -> Div {
    div().bg(theme::surface_container_low()).rounded(theme::RADIUS_LG).p_6()
}

/// Manrope headline text.
pub fn headline(text: impl Into<SharedString>, size: Pixels) -> Div {
    div()
        .font_family(theme::FONT_HEADLINE)
        .font_weight(FontWeight::EXTRA_BOLD)
        .text_size(size)
        .line_height(relative(1.15))
        .text_color(theme::on_surface())
        .child(text.into())
}

/// Receded secondary label (`on-surface-variant`).
pub fn label(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).text_color(theme::on_surface_variant()).child(text.into())
}

/// Uppercase tracking label used above sections ("MEDIA BIN").
pub fn overline(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::on_surface_variant())
        .child(SharedString::from(text.into().to_uppercase()))
}

/// Pill switch. Attach `.on_click(..)` to toggle.
pub fn toggle(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let knob = div()
        .size(px(18.))
        .rounded_full()
        .bg(if on { theme::on_primary() } else { theme::on_surface_variant() });
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(44.))
        .h(px(24.))
        .px(px(3.))
        .rounded_full()
        .cursor_pointer()
        .when(on, |d| d.bg(theme::primary()).justify_end())
        .when(!on, |d| d.bg(theme::surface_container_highest()).justify_start())
        .child(knob)
}

/// Thin progress bar; `fraction` in `0..=1`.
pub fn progress_bar(fraction: f32, color: Hsla) -> Div {
    div()
        .w_full()
        .h(px(6.))
        .rounded_full()
        .bg(theme::surface_container_highest())
        .overflow_hidden()
        .child(div().h_full().rounded_full().bg(color).w(relative(fraction.clamp(0.0, 1.0))))
}

/// Selectable chip (aspect ratios, presets ...).
pub fn chip(id: impl Into<ElementId>, text: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .px_4()
        .py_2()
        .rounded_full()
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .when(selected, |d| d.bg(theme::primary().opacity(0.15)).text_color(theme::primary()))
        .when(!selected, |d| {
            d.bg(theme::surface_container_high())
                .text_color(theme::on_surface_variant())
                .hover(|s| s.text_color(theme::on_surface()))
        })
        .child(text.into())
}

/// Formats milliseconds as `MM:SS`.
pub fn format_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}", s / 60, s % 60)
}
