//! AI Engine Preferences (`ui/stitch_video/ai_engine_preferences_desktop`).
//!
//! Every control writes straight into `state.config`; "Save Changes"
//! persists it with `AppConfig::save()` and "Revert" restores the last
//! saved snapshot.

use crate::components::slider::slider;
use crate::components::{InputEvent, TextInput, icon, icon_filled, primary_button, toggle};
use crate::state::AppState;
use crate::theme;
use gpui::{
    AnyElement, Context, Div, Entity, Focusable, FontWeight, Hsla, SharedString, Transformation, Window, div, linear_color_stop,
    linear_gradient, percentage, prelude::*, px, relative,
};
use premiere_core::{AppConfig, LlmProviderKind};
use std::collections::{HashMap, HashSet};

/// Text fields of the settings form, each bound to one `AppConfig` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    AnthropicKey,
    AnthropicModel,
    OpenAiKey,
    OpenAiModel,
    OpenAiImageModel,
    JevEndpoint,
    JevToken,
    JevTimeout,
    GoogleClientId,
    GoogleClientSecret,
    WorkerThreads,
}

impl Field {
    pub const ALL: [Field; 11] = [
        Self::AnthropicKey,
        Self::AnthropicModel,
        Self::OpenAiKey,
        Self::OpenAiModel,
        Self::OpenAiImageModel,
        Self::JevEndpoint,
        Self::JevToken,
        Self::JevTimeout,
        Self::GoogleClientId,
        Self::GoogleClientSecret,
        Self::WorkerThreads,
    ];

    pub fn masked(self) -> bool {
        matches!(
            self,
            Self::AnthropicKey | Self::OpenAiKey | Self::JevToken | Self::GoogleClientSecret
        )
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::AnthropicKey => "sk-ant-…",
            Self::AnthropicModel => "claude-sonnet-5-5",
            Self::OpenAiKey => "sk-…",
            Self::OpenAiModel => "gpt-5",
            Self::OpenAiImageModel => "gpt-image-1",
            Self::JevEndpoint => "https://jev.example.com",
            Self::JevToken => "Bearer token",
            Self::JevTimeout => "10",
            Self::GoogleClientId => "1234-abc.apps.googleusercontent.com",
            Self::GoogleClientSecret => "GOCSPX-…",
            Self::WorkerThreads => "0 = automatic",
        }
    }

    pub fn get(self, c: &AppConfig) -> String {
        match self {
            Self::AnthropicKey => c.llm.anthropic_api_key.clone(),
            Self::AnthropicModel => c.llm.anthropic_model.clone(),
            Self::OpenAiKey => c.llm.openai_api_key.clone(),
            Self::OpenAiModel => c.llm.openai_model.clone(),
            Self::OpenAiImageModel => c.llm.openai_image_model.clone(),
            Self::JevEndpoint => c.jev.endpoint.clone(),
            Self::JevToken => c.jev.api_token.clone(),
            Self::JevTimeout => match c.jev.timeout_secs {
                0 => String::new(),
                n => n.to_string(),
            },
            Self::GoogleClientId => c.google.client_id.clone(),
            Self::GoogleClientSecret => c.google.client_secret.clone(),
            Self::WorkerThreads => match c.render.worker_threads {
                0 => String::new(),
                n => n.to_string(),
            },
        }
    }

    /// Writes `value` into `c`. Numeric fields reject invalid input and
    /// leave the config unchanged.
    pub fn set(self, c: &mut AppConfig, value: &str) -> Result<(), &'static str> {
        let v = value.trim();
        match self {
            Self::AnthropicKey => c.llm.anthropic_api_key = v.to_string(),
            Self::AnthropicModel => c.llm.anthropic_model = v.to_string(),
            Self::OpenAiKey => c.llm.openai_api_key = v.to_string(),
            Self::OpenAiModel => c.llm.openai_model = v.to_string(),
            Self::OpenAiImageModel => c.llm.openai_image_model = v.to_string(),
            Self::JevEndpoint => {
                if !(v.is_empty() || v.starts_with("http://") || v.starts_with("https://")) {
                    c.jev.endpoint = v.to_string();
                    return Err("Must start with http:// or https://");
                }
                c.jev.endpoint = v.to_string();
            }
            Self::JevToken => c.jev.api_token = v.to_string(),
            Self::JevTimeout => {
                c.jev.timeout_secs = match v {
                    "" => 0,
                    _ => v
                        .parse::<u64>()
                        .ok()
                        .filter(|n| *n <= 600)
                        .ok_or("Whole seconds between 0 and 600")?,
                }
            }
            Self::GoogleClientId => c.google.client_id = v.to_string(),
            Self::GoogleClientSecret => c.google.client_secret = v.to_string(),
            Self::WorkerThreads => {
                c.render.worker_threads = match v {
                    "" => 0,
                    _ => v.parse::<u32>().ok().filter(|n| *n <= 256).ok_or("A number between 0 and 256")?,
                }
            }
        }
        Ok(())
    }
}

/// Preview scale stored in the config (`0.25..=1.0`) ↔ slider position (`0..=1`).
pub fn preview_scale_from_slider(t: f32) -> f32 {
    let scale = 0.25 + 0.75 * t.clamp(0.0, 1.0);
    (scale * 20.).round() / 20.
}

pub fn preview_scale_to_slider(scale: f32) -> f32 {
    ((scale - 0.25) / 0.75).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Section {
    Advanced,
    Jev,
    Google,
    Render,
}

pub struct SettingsScreen {
    state: Entity<AppState>,
    inputs: Vec<(Field, Entity<TextInput>)>,
    errors: HashMap<Field, &'static str>,
    collapsed: HashSet<Section>,
    /// Last persisted config, for "Revert" and the unsaved indicator.
    saved: AppConfig,
    status: Option<(bool, SharedString)>,
}

impl SettingsScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let config = state.read(cx).config.clone();
        let inputs = Field::ALL
            .into_iter()
            .map(|field| {
                let initial = field.get(&config);
                let input = cx.new(|cx| TextInput::new(field.placeholder(), cx).masked(field.masked()).with_text(initial));
                cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
                    if let InputEvent::Change(text) = event {
                        this.on_field_change(field, text, cx);
                    }
                })
                .detach();
                (field, input)
            })
            .collect();
        Self {
            state,
            inputs,
            errors: HashMap::new(),
            collapsed: HashSet::new(),
            saved: config,
            status: None,
        }
    }

    fn on_field_change(&mut self, field: Field, text: &str, cx: &mut Context<Self>) {
        let result = self.state.update(cx, |s, cx| {
            let r = field.set(&mut s.config, text);
            cx.notify();
            r
        });
        match result {
            Ok(()) => self.errors.remove(&field),
            Err(e) => self.errors.insert(field, e),
        };
        self.status = None;
        cx.notify();
    }

    fn update_config(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppConfig)) {
        self.state.update(cx, |s, cx| {
            f(&mut s.config);
            cx.notify();
        });
        self.status = None;
        cx.notify();
    }

    /// Persists `state.config` with [`AppConfig::save`].
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if !self.errors.is_empty() {
            self.status = Some((false, "Fix the highlighted fields first".into()));
            cx.notify();
            return;
        }
        let config = self.state.read(cx).config.clone();
        self.status = Some(match config.save() {
            Ok(()) => {
                self.saved = config;
                (true, "Settings saved".into())
            }
            Err(err) => (false, format!("Could not save: {err}").into()),
        });
        cx.notify();
    }

    /// Restores the last saved configuration.
    pub fn revert(&mut self, cx: &mut Context<Self>) {
        let saved = self.saved.clone();
        self.state.update(cx, |s, cx| {
            s.config = saved.clone();
            cx.notify();
        });
        for (field, input) in &self.inputs {
            let text = field.get(&saved);
            input.update(cx, |i, cx| i.set_text(text, cx));
        }
        self.errors.clear();
        self.status = None;
        cx.notify();
    }

    fn input(&self, field: Field) -> Entity<TextInput> {
        self.inputs
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, i)| i.clone())
            .expect("every Field has an input")
    }

    fn field(&self, field: Field, label: &'static str, hint: Option<&'static str>, window: &Window, cx: &App) -> Div {
        let input = self.input(field);
        let focused = input.focus_handle(cx).is_focused(window);
        let error = self.errors.get(&field).copied();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::on_surface())
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(40.))
                    .px_4()
                    .rounded(px(10.))
                    .bg(theme::surface_container())
                    .border_1()
                    .border_color(match (error, focused) {
                        (Some(_), _) => theme::error().opacity(0.7),
                        (None, true) => theme::primary_dim().opacity(0.6),
                        (None, false) => theme::outline_variant().opacity(0.15),
                    })
                    .text_size(px(14.))
                    .text_color(theme::on_surface())
                    .when(field.masked(), |d| d.child(icon("key").size(px(16.)).mr_2()))
                    .child(input),
            )
            .when_some(error.or(hint), |d, text| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(if error.is_some() {
                            theme::error()
                        } else {
                            theme::on_surface_variant()
                        })
                        .child(text),
                )
            })
    }

    fn section_title(title: &'static str, subtitle: Option<&'static str>, aside: Option<&'static str>) -> Div {
        div()
            .flex()
            .items_end()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_family(theme::FONT_HEADLINE)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(20.))
                            .text_color(theme::on_surface())
                            .child(title),
                    )
                    .when_some(subtitle, |d, s| {
                        d.child(div().text_size(px(14.)).text_color(theme::on_surface_variant()).child(s))
                    }),
            )
            .when_some(aside, |d, a| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::on_surface_variant())
                        .child(SharedString::from(a.to_uppercase())),
                )
            })
    }

    fn tag(text: &'static str, color: Hsla) -> Div {
        div()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(color.opacity(0.1))
            .text_color(color)
            .text_size(px(10.))
            .font_weight(FontWeight::BOLD)
            .child(text)
    }

    fn provider_card(&self, kind: LlmProviderKind, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.state.read(cx).config.llm.provider == kind;
        let (id, title, by, desc, tags): (&str, &str, &str, &str, Vec<Div>) = match kind {
            LlmProviderKind::Anthropic => (
                "provider-claude",
                "Claude",
                "by Anthropic",
                "Deep contextual understanding. Best for complex briefs, precise highlight extraction, and nuanced pacing decisions.",
                vec![
                    Self::tag("HIGH QUALITY", theme::primary()),
                    Self::tag("LONG CONTEXT", theme::secondary()),
                ],
            ),
            LlmProviderKind::OpenAi => (
                "provider-chatgpt",
                "ChatGPT",
                "by OpenAI",
                "Fast, versatile reasoning for quick drafts and auto-cuts. Also powers transparent image generation for overlays.",
                vec![Self::tag("FAST", theme::secondary()), Self::tag("IMAGE GEN", theme::tertiary())],
            ),
        };
        let radio = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(24.))
            .rounded_full()
            .border_2()
            .border_color(if selected { theme::primary() } else { theme::outline_variant() })
            .when(selected, |d| {
                d.bg(theme::primary())
                    .child(div().size(px(10.)).rounded_full().bg(theme::on_primary()))
            });
        div()
            .id(id)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .p_6()
            .rounded(px(12.))
            .cursor_pointer()
            .border_2()
            .when(selected, |d| {
                d.bg(theme::surface_container_high()).border_color(theme::primary().opacity(0.5))
            })
            .when(!selected, |d| {
                d.bg(theme::surface_container_low())
                    .border_color(theme::outline_variant().opacity(0.1))
                    .hover(|s| s.border_color(theme::primary().opacity(0.3)))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.update_config(cx, |c| c.llm.provider = kind)))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .mb_4()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(theme::FONT_HEADLINE)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(18.))
                                    .child(title),
                            )
                            .child(div().text_size(px(12.)).text_color(theme::on_surface_variant()).child(by)),
                    )
                    .child(radio),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .mb_6()
                    .text_size(px(14.))
                    .line_height(relative(1.6))
                    .text_color(theme::on_surface_variant())
                    .child(desc),
            )
            .child(div().flex().gap_2().children(tags))
    }

    fn status_dot(ok: bool, ok_text: &'static str, missing_text: &'static str) -> Div {
        let color = if ok { theme::success() } else { theme::outline() };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().size(px(8.)).rounded_full().bg(color))
            .child(
                div()
                    .text_size(px(13.))
                    .italic()
                    .text_color(theme::on_surface_variant())
                    .child(if ok { ok_text } else { missing_text }),
            )
    }

    fn credentials_card(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let config = &self.state.read(cx).config;
        let active = config.llm.provider;
        let has_anthropic = !config.llm.anthropic_api_key.is_empty();
        let has_openai = !config.llm.openai_api_key.is_empty();
        let header = |icon_name: &'static str, name: &'static str, status: Div, is_active: bool| {
            div()
                .flex()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(48.))
                        .rounded(px(12.))
                        .bg(theme::primary().opacity(0.1))
                        .child(icon(icon_name).size(px(28.)).text_color(theme::primary())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap_1()
                        .child(
                            div()
                                .font_family(theme::FONT_HEADLINE)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(18.))
                                .child(name),
                        )
                        .child(status),
                )
                .when(is_active, |d| d.child(Self::tag("ACTIVE", theme::primary())))
        };
        let cx_app: &App = cx;
        div()
            .flex()
            .flex_col()
            .gap_6()
            .p_6()
            .rounded(px(12.))
            .bg(theme::surface_container_low())
            .border_1()
            .border_color(theme::outline_variant().opacity(0.1))
            .child(header(
                "temp_preferences_custom",
                "Anthropic Claude",
                Self::status_dot(has_anthropic, "API key saved on this device", "No API key"),
                active == LlmProviderKind::Anthropic,
            ))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_4()
                    .child(self.field(Field::AnthropicKey, "API key", None, window, cx_app))
                    .child(self.field(Field::AnthropicModel, "Model", None, window, cx_app)),
            )
            .child(div().h(px(1.)).bg(theme::outline_variant().opacity(0.1)))
            .child(header(
                "auto_awesome",
                "OpenAI ChatGPT",
                Self::status_dot(
                    has_openai,
                    "API key saved on this device",
                    "No API key (needed for generated images)",
                ),
                active == LlmProviderKind::OpenAi,
            ))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_4()
                    .child(self.field(Field::OpenAiKey, "API key", None, window, cx_app))
                    .child(self.field(Field::OpenAiModel, "Text model", None, window, cx_app))
                    .child(self.field(
                        Field::OpenAiImageModel,
                        "Image model",
                        Some("Transparent-background stickers and overlays"),
                        window,
                        cx_app,
                    )),
            )
    }

    fn collapsible(
        &self,
        section: Section,
        icon_name: &'static str,
        title: &'static str,
        trailing: Option<AnyElement>,
        body: Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = !self.collapsed.contains(&section);
        let chevron = icon("expand_more").with_transformation(Transformation::rotate(percentage(if open { 0.5 } else { 0.0 })));
        div()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .overflow_hidden()
            .bg(theme::surface_container_low())
            .border_1()
            .border_color(theme::outline_variant().opacity(0.05))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .p_6()
                    .child(
                        div()
                            .id(SharedString::from(format!("section-{section:?}")))
                            .flex()
                            .flex_1()
                            .items_center()
                            .gap_3()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.collapsed.remove(&section) {
                                    this.collapsed.insert(section);
                                }
                                cx.notify();
                            }))
                            .child(icon(icon_name))
                            .child(
                                div()
                                    .font_family(theme::FONT_HEADLINE)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(16.))
                                    .child(title),
                            ),
                    )
                    .children(trailing)
                    .child(chevron),
            )
            .when(open, |d| d.child(body.px_8().pb_8().pt_2()))
            .into_any_element()
    }

    fn toggle_row(
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        set: impl Fn(&mut AppConfig, bool) + 'static,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().text_size(px(12.)).text_color(theme::on_surface_variant()).child(subtitle)),
            )
            .child(toggle(id, on).on_click(cx.listener(move |this, _, _, cx| this.update_config(cx, |c| set(c, !on)))))
    }

    #[allow(clippy::too_many_arguments)]
    fn slider_block(
        &self,
        id: &'static str,
        title: &'static str,
        value_text: String,
        position: f32,
        marks: [&'static str; 3],
        cx: &mut Context<Self>,
        set: impl Fn(&mut AppConfig, f32) + 'static,
    ) -> Div {
        let state = self.state.clone();
        let this = cx.entity().downgrade();
        let set = std::rc::Rc::new(set);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(title))
                    .child(
                        div()
                            .px_2()
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(theme::primary().opacity(0.1))
                            .text_color(theme::primary())
                            .text_size(px(12.))
                            .child(value_text),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .pt_1()
                    .child(slider(id, position, move |t, _, cx| {
                        let set = set.clone();
                        state.update(cx, |s, cx| {
                            set(&mut s.config, t);
                            cx.notify();
                        });
                        this.update(cx, |this, cx| {
                            this.status = None;
                            cx.notify();
                        })
                        .ok();
                    }))
                    .child(div().flex().justify_between().mt_4().children(marks.map(|m| {
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(div().text_size(px(10.)).text_color(theme::on_surface_variant()).child(m))
                            .child(div().mt_1().h_1().w(px(1.)).bg(theme::outline_variant()))
                    }))),
            )
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let unsaved = self.state.read(cx).config != self.saved;
        let (status, color): (Option<SharedString>, Hsla) = match &self.status {
            Some((true, msg)) => (Some(msg.clone()), theme::success()),
            Some((false, msg)) => (Some(msg.clone()), theme::error()),
            None if unsaved => (Some("Unsaved changes".into()), theme::tertiary()),
            None => (None, theme::on_surface_variant()),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_4()
            .h(px(64.))
            .px_8()
            .bg(theme::background().opacity(0.8))
            .border_b_1()
            .border_color(theme::outline_variant().opacity(0.1))
            .child(
                div()
                    .font_family(theme::FONT_HEADLINE)
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(18.))
                    .child("AI Engine Settings"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when_some(status, |d, s| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(13.))
                                .text_color(color)
                                .child(div().size(px(6.)).rounded_full().bg(color))
                                .child(s),
                        )
                    })
                    .when(unsaved, |d| {
                        d.child(
                            div()
                                .id("settings-revert")
                                .px_4()
                                .py_2()
                                .rounded(px(8.))
                                .cursor_pointer()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::on_surface_variant())
                                .hover(|s| s.bg(theme::surface_container_high()).text_color(theme::on_surface()))
                                .child("Revert")
                                .on_click(cx.listener(|this, _, _, cx| this.revert(cx))),
                        )
                    })
                    .child(
                        primary_button("settings-save", "Save Changes")
                            .rounded(px(12.))
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }
}

use gpui::App;

impl Render for SettingsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let config = self.state.read(cx).config.clone();

        let provider = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(Self::section_title(
                "AI Provider",
                Some("Choose the model that writes edit plans and motion specs"),
                Some("Core Engine"),
            ))
            .child(
                // Flex instead of grid: wrapped text in the last grid column is
                // measured at max-content width by GPUI's grid layout.
                div()
                    .flex()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_basis(px(0.))
                            .min_w_0()
                            .child(self.provider_card(LlmProviderKind::Anthropic, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_basis(px(0.))
                            .min_w_0()
                            .child(self.provider_card(LlmProviderKind::OpenAi, cx)),
                    ),
            )
            .child(self.credentials_card(window, cx));

        let creativity = config.llm.creativity.clamp(0.0, 1.0);
        let advanced_body = div().flex().flex_col().gap_8().child(self.slider_block(
            "creativity-slider",
            "AI Creativity",
            format!("{}%", (creativity * 100.).round() as u32),
            creativity,
            ["STRICT", "BALANCED", "CREATIVE"],
            cx,
            |c, t| c.llm.creativity = (t * 100.).round() / 100.,
        ));
        let advanced = self.collapsible(Section::Advanced, "tune", "Advanced Settings", None, advanced_body, cx);

        let cx_app: &App = cx;
        let jev_fields = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(relative(1.6))
                    .text_color(theme::on_surface_variant())
                    .child("Jev resolves creative forks (pacing, opening shot, music sync). When it is off or does not answer in time, PremiereAI falls back to local heuristics."),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_4()
                    .child(self.field(Field::JevEndpoint, "Endpoint", None, window, cx_app))
                    .child(self.field(Field::JevToken, "API token", None, window, cx_app))
                    .child(self.field(Field::JevTimeout, "Timeout (seconds)", Some("Empty uses the default"), window, cx_app)),
            );
        let jev_toggle = toggle("jev-enabled", config.jev.enabled)
            .on_click(cx.listener(|this, _, _, cx| this.update_config(cx, |c| c.jev.enabled = !c.jev.enabled)))
            .into_any_element();
        let jev = self.collapsible(Section::Jev, "hub", "Jev Decision Engine", Some(jev_toggle), jev_fields, cx);

        let google_connected = !config.google.refresh_token.is_empty();
        let account = if config.google.account_email.is_empty() {
            "Connected".to_string()
        } else {
            format!("Connected ({})", config.google.account_email)
        };
        let cx_app: &App = cx;
        let google_body = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_4()
                    .child(self.field(
                        Field::GoogleClientId,
                        "OAuth client ID",
                        Some("Google Cloud \"Desktop app\" client"),
                        window,
                        cx_app,
                    ))
                    .child(self.field(Field::GoogleClientSecret, "OAuth client secret", None, window, cx_app)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .p_4()
                    .rounded(px(10.))
                    .bg(theme::surface_container())
                    .child(
                        div().flex().items_center().gap_3().child(icon("account_circle")).child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child("Connected account"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .text_size(px(12.))
                                        .italic()
                                        .text_color(theme::on_surface_variant())
                                        .child(div().size(px(6.)).rounded_full().bg(if google_connected {
                                            theme::success()
                                        } else {
                                            theme::outline()
                                        }))
                                        .child(if google_connected {
                                            account
                                        } else {
                                            "Not connected · use Media › Link Cloud Drive".to_string()
                                        }),
                                ),
                        ),
                    )
                    .when(google_connected, |d| {
                        d.child(
                            div()
                                .id("google-disconnect")
                                .px_4()
                                .py_2()
                                .rounded(px(8.))
                                .cursor_pointer()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::error())
                                .hover(|s| s.bg(theme::error().opacity(0.1)))
                                .child("Disconnect")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_config(cx, |c| {
                                        c.google.refresh_token.clear();
                                        c.google.account_email.clear();
                                    })
                                })),
                        )
                    }),
            );
        let google = self.collapsible(Section::Google, "cloud", "Google Drive & Photos", None, google_body, cx);

        let scale = config.render.preview_scale;
        let render_body = div()
            .flex()
            .flex_col()
            .gap_8()
            .child(self.slider_block(
                "preview-scale-slider",
                "Preview Quality",
                format!("{}%", (scale.clamp(0.0, 1.0) * 100.).round() as u32),
                preview_scale_to_slider(scale),
                ["QUARTER", "HALF", "FULL"],
                cx,
                |c, t| c.render.preview_scale = preview_scale_from_slider(t),
            ))
            .child(div().h(px(1.)).bg(theme::outline_variant().opacity(0.1)))
            .child(Self::toggle_row(
                "hw-accel",
                "Hardware Acceleration",
                "Use VideoToolbox, NVENC or VAAPI encoders when available",
                config.render.hardware_acceleration,
                cx,
                |c, on| c.render.hardware_acceleration = on,
            ))
            .child(div().w(px(240.)).child(self.field(
                Field::WorkerThreads,
                "Worker threads",
                Some("Empty = one per CPU core"),
                window,
                cx,
            )));
        let render = self.collapsible(Section::Render, "speed", "Render & Performance", None, render_body, cx);

        let privacy = div()
            .relative()
            .overflow_hidden()
            .p_8()
            .rounded(theme::RADIUS_LG)
            .bg(linear_gradient(
                135.,
                linear_color_stop(theme::primary().opacity(0.1), 0.),
                linear_color_stop(theme::secondary().opacity(0.08), 1.),
            ))
            .border_1()
            .border_color(gpui::white().opacity(0.05))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_6()
                    .child(icon_filled("key").size(px(32.)).text_color(theme::primary()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(theme::FONT_HEADLINE)
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_size(px(22.))
                                    .child("Your keys stay on this device"),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme::on_surface_variant())
                                    .child(format!("Stored in {} with owner-only permissions.", AppConfig::path().display())),
                            ),
                    ),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .child(self.top_bar(cx))
            .child(
                div().id("settings-scroll").flex_1().min_h_0().overflow_y_scroll().child(
                    div().flex().justify_center().child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_12()
                            .w_full()
                            .max_w(px(896.))
                            .px_10()
                            .pt_10()
                            .pb_16()
                            .child(provider)
                            .child(advanced)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_6()
                                    .child(Self::section_title("Connections", Some("Decision service and media sources"), None))
                                    .child(jev)
                                    .child(google),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_6()
                                    .child(Self::section_title("Rendering", None, None))
                                    .child(render),
                            )
                            .child(privacy),
                    ),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_roundtrip_and_validate() {
        let mut c = AppConfig::default();
        for f in Field::ALL {
            let v = f.get(&c);
            f.set(&mut c, &v).unwrap();
        }
        assert_eq!(c, AppConfig::default());

        Field::AnthropicKey.set(&mut c, "  sk-ant-x ").unwrap();
        assert_eq!(c.llm.anthropic_api_key, "sk-ant-x");
        Field::JevTimeout.set(&mut c, "30").unwrap();
        assert_eq!(c.jev.timeout_secs, 30);
        assert!(Field::JevTimeout.set(&mut c, "abc").is_err());
        assert_eq!(c.jev.timeout_secs, 30);
        Field::JevTimeout.set(&mut c, "").unwrap();
        assert_eq!(c.jev.timeout_secs, 0);
        assert!(Field::WorkerThreads.set(&mut c, "-1").is_err());
        assert!(Field::JevEndpoint.set(&mut c, "jev.local").is_err());
        Field::JevEndpoint.set(&mut c, "https://jev.local").unwrap();
        assert!(Field::JevToken.masked() && !Field::JevEndpoint.masked());
    }

    #[test]
    fn preview_scale_mapping() {
        assert_eq!(preview_scale_from_slider(0.0), 0.25);
        assert_eq!(preview_scale_from_slider(1.0), 1.0);
        assert_eq!(preview_scale_from_slider(1.0 / 3.0), 0.5);
        assert!((preview_scale_to_slider(0.5) - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(preview_scale_to_slider(5.0), 1.0);
    }
}
