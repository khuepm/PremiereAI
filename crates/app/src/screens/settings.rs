use crate::state::AppState;
use gpui::{Context, Entity, Window, prelude::*};

pub struct SettingsScreen {
    #[allow(dead_code)]
    state: Entity<AppState>,
}

impl SettingsScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

impl Render for SettingsScreen {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("AI Engine Preferences", "ai_engine_preferences_desktop")
    }
}
