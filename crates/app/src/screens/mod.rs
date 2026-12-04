//! One module per screen of the design (`ui/stitch_video/`).
//!
//! Every screen is a GPUI view created with `new(state, window, cx)` that
//! renders only the **main content area**; the top bar and sidebar are
//! provided by [`crate::shell::Shell`].

pub mod assets;
pub mod editor;
mod editor_demo;
mod editor_inspector;
mod editor_timeline;
pub mod export;
pub mod ingest;
pub mod processing;
pub mod settings;
pub mod timeline;

use crate::components::{headline, label};
use crate::theme;
use gpui::{Div, div, prelude::*, px};

/// Temporary body used by screens that are not implemented yet.
pub(crate) fn placeholder(title: &'static str, mockup: &'static str) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .bg(theme::background())
        .child(headline(title, px(36.)))
        .child(label(format!("Design reference: ui/stitch_video/{mockup}")))
}
