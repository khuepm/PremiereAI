//! Window chrome: top navigation, side navigation and the screen router.

use crate::components::{icon, icon_filled, label, primary_button};
use crate::screens::ingest::{IngestEvent, SourceStatus};
use crate::screens::processing::ProcessingEvent;
use crate::screens::{
    assets::AssetsScreen, editor::EditorScreen, export::ExportScreen, ingest::IngestScreen, processing::ProcessingScreen,
    settings::SettingsScreen,
};
use crate::services;
use crate::state::{AppState, Screen};
use crate::theme;
use gpui::{AnyView, Context, Entity, FontWeight, Window, div, linear_color_stop, linear_gradient, prelude::*, px};

pub struct Shell {
    state: Entity<AppState>,
    ingest: Entity<IngestScreen>,
    processing: Entity<ProcessingScreen>,
    editor: Entity<EditorScreen>,
    assets: Entity<AssetsScreen>,
    export: Entity<ExportScreen>,
    settings: Entity<SettingsScreen>,
}

impl Shell {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let ingest = cx.new(|cx| IngestScreen::new(state.clone(), window, cx));
        let processing = cx.new(|cx| ProcessingScreen::new(state.clone(), window, cx));
        cx.subscribe(&ingest, Self::on_ingest_event).detach();
        cx.subscribe(&processing, |_, _, event: &ProcessingEvent, cx| match event {
            ProcessingEvent::CancelRequested => services::cancel_ai_draft(cx),
        })
        .detach();
        Self {
            ingest,
            processing,
            editor: cx.new(|cx| EditorScreen::new(state.clone(), window, cx)),
            assets: cx.new(|cx| AssetsScreen::new(state.clone(), window, cx)),
            export: cx.new(|cx| ExportScreen::new(state.clone(), window, cx)),
            settings: cx.new(|cx| SettingsScreen::new(state.clone(), window, cx)),
            state,
        }
    }

    fn on_ingest_event(&mut self, ingest: Entity<IngestScreen>, event: &IngestEvent, cx: &mut Context<Self>) {
        match event {
            IngestEvent::DraftRequested(_) => services::start_ai_draft(&self.state, cx),
            IngestEvent::ConnectSource(ui_id) => {
                // The UI calls the USB source "usb"; the backend id is "device".
                let ui_id = ui_id.clone();
                let backend_id = if ui_id == "usb" { "device".to_string() } else { ui_id.clone() };
                let state = self.state.clone();
                let import_id = backend_id.clone();
                services::connect_source(
                    &self.state,
                    &backend_id,
                    move |result, cx| {
                        let ok = result.is_ok();
                        ingest.update(cx, |screen, cx| {
                            let status = match result {
                                Ok(label) => SourceStatus::Connected(label),
                                Err(err) => SourceStatus::Error(err),
                            };
                            screen.set_source_status(&ui_id, status, cx);
                        });
                        // The phone source delivers files as they are uploaded;
                        // every other source imports right after connecting.
                        if ok && import_id != "phone" {
                            services::import_from_source(&state, &import_id, None, cx);
                        }
                    },
                    cx,
                );
            }
        }
    }

    fn go(&self, screen: Screen, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.navigate(screen, cx));
    }

    fn top_bar(&self, current: Screen, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |name: &'static str, screen: Screen, cx: &mut Context<Self>| {
            let active = current == screen || (screen == Screen::Editor && current == Screen::Processing);
            div()
                .id(name)
                .cursor_pointer()
                .font_family(theme::FONT_HEADLINE)
                .font_weight(FontWeight::BOLD)
                .text_size(px(18.))
                .text_color(if active { theme::primary() } else { theme::on_surface_variant() })
                .hover(|s| s.text_color(theme::on_surface()))
                .on_click(cx.listener(move |this, _, _, cx| this.go(screen, cx)))
                .child(name)
        };
        let dirty = self.state.read(cx).dirty;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(theme::TOP_BAR_HEIGHT)
            .px_6()
            .bg(theme::background())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_8()
                    .child(
                        div()
                            .font_family(theme::FONT_HEADLINE)
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_size(px(20.))
                            .text_color(theme::primary())
                            .child("PremiereAI"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_6()
                            .child(tab("Media", Screen::Ingest, cx))
                            .child(tab("Timeline", Screen::Editor, cx))
                            .child(tab("Assets", Screen::Assets, cx))
                            .child(tab("Exports", Screen::Export, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .py_2()
                            .child(icon_filled("cloud_done"))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::on_surface_variant())
                                    .child(if dirty { "Unsaved" } else { "Saved" }),
                            ),
                    )
                    .child(primary_button("top-export", "Export").on_click(cx.listener(|this, _, _, cx| this.go(Screen::Export, cx))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(32.))
                            .rounded_full()
                            .bg(theme::surface_container_highest())
                            .child(icon("account_circle")),
                    ),
            )
    }

    fn sidebar(&self, current: Screen, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |name: &'static str, icon_name: &'static str, screen: Option<Screen>, cx: &mut Context<Self>| {
            let active = screen == Some(current) || (screen == Some(Screen::Ingest) && current == Screen::Processing);
            div()
                .id(name)
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .cursor_pointer()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .when(active, |d| {
                    d.text_color(theme::on_surface())
                        .border_r_2()
                        .border_color(theme::primary())
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(theme::primary().opacity(0.1), 0.),
                            linear_color_stop(theme::primary().opacity(0.0), 1.),
                        ))
                        .child(icon_filled(icon_name).text_color(theme::on_surface()))
                })
                .when(!active, |d| {
                    d.text_color(theme::on_surface_variant())
                        .hover(|s| s.bg(theme::surface_container_high()).text_color(theme::on_surface()))
                        .child(icon(icon_name))
                })
                .child(name)
                .when_some(screen, |d, screen| {
                    d.on_click(cx.listener(move |this, _, _, cx| this.go(screen, cx)))
                })
        };
        let state = self.state.read(cx);
        let project_name = state.project.name.clone();
        let saved = if state.dirty { "Unsaved changes" } else { "Draft saved" };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(theme::SIDEBAR_WIDTH)
            .h_full()
            .bg(theme::background())
            .border_r_1()
            .border_color(theme::ghost_border())
            .child(
                div()
                    .p_6()
                    .child(
                        div()
                            .mb_6()
                            .child(
                                div()
                                    .font_family(theme::FONT_HEADLINE)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(18.))
                                    .text_color(theme::on_surface())
                                    .child(project_name),
                            )
                            .child(label(saved)),
                    )
                    .child(
                        div()
                            .id("new-ai-draft")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .w_full()
                            .py_3()
                            .mb_8()
                            .rounded(theme::RADIUS_MD)
                            .cursor_pointer()
                            .bg(theme::primary_gradient())
                            .hover(|s| s.opacity(0.9))
                            .text_color(theme::on_primary())
                            .font_weight(FontWeight::BOLD)
                            .child(icon("add").text_color(theme::on_primary()))
                            .child("New AI Draft")
                            .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Ingest, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(item("Media", "video_library", Some(Screen::Ingest), cx))
                            .child(item("Timeline", "view_timeline", Some(Screen::Editor), cx))
                            .child(item("Assets", "folder_open", Some(Screen::Assets), cx))
                            .child(item("Exports", "file_upload", Some(Screen::Export), cx)),
                    ),
            )
            .child(
                div()
                    .mt_auto()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(item("Settings", "settings", Some(Screen::Settings), cx))
                    .child(item("Help", "help_outline", None, cx)),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.state.read(cx).screen;
        let view: AnyView = match current {
            Screen::Ingest => self.ingest.clone().into(),
            Screen::Processing => self.processing.clone().into(),
            Screen::Editor => self.editor.clone().into(),
            Screen::Assets => self.assets.clone().into(),
            Screen::Export => self.export.clone().into(),
            Screen::Settings => self.settings.clone().into(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::background())
            .text_color(theme::on_surface())
            .font_family(theme::FONT_BODY)
            .text_size(px(14.))
            .child(self.top_bar(current, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(current, cx))
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(view)),
            )
    }
}
