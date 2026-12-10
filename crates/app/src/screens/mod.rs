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
