use crate::state::AppState;
use gpui::{Context, Entity, Window, prelude::*};

pub struct ExportScreen {
    #[allow(dead_code)]
    state: Entity<AppState>,
}

impl ExportScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

impl Render for ExportScreen {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Export & Reframe", "4._export_reframe_desktop")
    }
}
