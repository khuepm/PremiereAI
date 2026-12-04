use crate::state::AppState;
use gpui::{Context, Entity, Window, prelude::*};

pub struct EditorScreen {
    #[allow(dead_code)]
    state: Entity<AppState>,
}

impl EditorScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

impl Render for EditorScreen {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Main Editor", "3._main_editor_desktop")
    }
}
