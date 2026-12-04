use crate::state::AppState;
use gpui::{Context, Entity, Window, prelude::*};

pub struct ProcessingScreen {
    #[allow(dead_code)]
    state: Entity<AppState>,
}

impl ProcessingScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

impl Render for ProcessingScreen {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("AI Processing", "2._ai_processing_desktop")
    }
}
