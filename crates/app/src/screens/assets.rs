use crate::state::AppState;
use gpui::{Context, Entity, Window, prelude::*};

pub struct AssetsScreen {
    #[allow(dead_code)]
    state: Entity<AppState>,
}

impl AssetsScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

impl Render for AssetsScreen {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Assets", "1._ingest_setup_desktop")
    }
}
