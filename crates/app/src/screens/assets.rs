//! Media library ("Assets"). No dedicated mockup: built in the visual
//! language of the Ingest screen (filter chips, 16:9 cards, provider badges).

pub mod demo;

use crate::components::media_thumb::{kind_icon, media_thumb, provider_badge};
use crate::components::{chip, headline, icon, icon_button, label, primary_button, secondary_button};
use crate::state::{AppState, Screen};
use crate::theme;
use gpui::{Context, Entity, FontWeight, SharedString, Window, div, prelude::*, px, relative};
use premiere_core::{MediaAsset, MediaKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AssetFilter {
    #[default]
    All,
    Images,
    Video,
    Audio,
}

impl AssetFilter {
    pub const ALL: [AssetFilter; 4] = [Self::All, Self::Images, Self::Video, Self::Audio];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Images => "Images",
            Self::Video => "Video",
            Self::Audio => "Audio",
        }
    }

    pub fn matches(self, kind: MediaKind) -> bool {
        match self {
            Self::All => true,
            Self::Images => kind == MediaKind::Image,
            Self::Video => kind == MediaKind::Video,
            Self::Audio => kind == MediaKind::Audio,
        }
    }
}

/// Number of grid columns for a content area `width` px wide.
pub fn grid_columns(width: f32) -> u16 {
    const CARD_MIN: f32 = 220.;
    const GAP: f32 = 20.;
    (((width + GAP) / (CARD_MIN + GAP)).floor() as u16).clamp(2, 8)
}

pub struct AssetsScreen {
    state: Entity<AppState>,
    filter: AssetFilter,
    selected: Option<String>,
    notice: Option<SharedString>,
}

impl AssetsScreen {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            filter: AssetFilter::All,
            selected: None,
            notice: None,
        }
    }

    pub fn set_filter(&mut self, filter: AssetFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        cx.notify();
    }

    /// Removes an asset from the media bin unless the timeline uses it.
    pub fn remove_asset(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut removed = false;
        self.state.update(cx, |s, cx| {
            let timeline = &s.project.timeline;
            let used = timeline
                .clips
                .iter()
                .any(|c| c.asset_id == id || c.overlays.iter().any(|o| o.asset_id == id))
                || timeline.music.iter().any(|m| m.asset_id == id);
            if !used {
                let before = s.project.assets.len();
                s.project.assets.retain(|a| a.id != id);
                removed = s.project.assets.len() != before;
                if removed {
                    s.dirty = true;
                    cx.notify();
                }
            }
        });
        self.notice = Some(if removed {
            "Removed from the media bin".into()
        } else {
            "This asset is used on the timeline; remove its clips first".into()
        });
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        cx.notify();
    }

    fn card(&self, asset: &MediaAsset, cx: &mut Context<Self>) -> impl IntoElement {
        let group = format!("asset-{}", asset.id);
        let selected = self.selected.as_deref() == Some(asset.id.as_str());
        let (provider, provider_icon) = provider_badge(&asset.source.provider);
        let meta: SharedString = match (asset.kind, asset.width.zip(asset.height)) {
            (MediaKind::Audio, _) => "Audio".into(),
            (_, Some((w, h))) => format!("{w}×{h}").into(),
            (MediaKind::Image, None) => "Image".into(),
            (MediaKind::Video, None) => "Video".into(),
        };
        let id = asset.id.clone();
        let remove_id = asset.id.clone();
        div()
            .id(SharedString::from(group.clone()))
            .group(SharedString::from(group.clone()))
            .flex()
            .flex_col()
            .min_w_0()
            .p_2()
            .rounded(px(14.))
            .cursor_pointer()
            .bg(theme::surface_container_low())
            .border_1()
            .border_color(if selected {
                theme::primary().opacity(0.6)
            } else {
                theme::outline_variant().opacity(0.1)
            })
            .hover(|s| s.bg(theme::surface_container()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = if this.selected.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id.clone())
                };
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .map(|mut d| {
                        d.style().aspect_ratio = Some(16. / 9.);
                        d
                    })
                    .child(media_thumb(asset, &group, px(10.)))
                    .child(
                        div()
                            .absolute()
                            .top_2()
                            .right_2()
                            .opacity(0.)
                            .group_hover(SharedString::from(group.clone()), |s| s.opacity(1.))
                            .child(
                                icon_button(SharedString::from(format!("remove-{}", asset.id)), "delete")
                                    .bg(gpui::black().opacity(0.55))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.remove_asset(&remove_id, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_1()
                    .pt_3()
                    .pb_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(kind_icon(asset.kind)).size(px(16.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(asset.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(if asset.source.provider == "ai" {
                                        theme::primary().opacity(0.12)
                                    } else {
                                        theme::surface_container_highest()
                                    })
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if asset.source.provider == "ai" {
                                        theme::primary()
                                    } else {
                                        theme::on_surface_variant()
                                    })
                                    .child(icon(provider_icon).size(px(12.)).text_color(if asset.source.provider == "ai" {
                                        theme::primary()
                                    } else {
                                        theme::on_surface_variant()
                                    }))
                                    .child(provider.to_uppercase()),
                            )
                            .child(label(meta).text_size(px(11.))),
                    ),
            )
    }

    fn empty_state(&self, has_any: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .py(px(96.))
            .rounded(theme::RADIUS_XL)
            .bg(theme::surface_container_low())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(64.))
                    .rounded_full()
                    .bg(theme::primary().opacity(0.1))
                    .child(icon("photo_library").size(px(28.)).text_color(theme::primary())),
            )
            .child(
                div()
                    .font_family(theme::FONT_HEADLINE)
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(20.))
                    .child(if has_any {
                        "Nothing matches this filter"
                    } else {
                        "Your library is empty"
                    }),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_color(theme::on_surface_variant())
                    .child(if has_any {
                        "Try another media type, or import more files."
                    } else {
                        "Import footage, photos and music from your computer, phone or Google Drive to start an AI draft."
                    }),
            )
            .child(
                primary_button("assets-go-ingest", "Import Media")
                    .mt_3()
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.navigate(Screen::Ingest, cx)))),
            )
    }
}

impl Render for AssetsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let assets: Vec<MediaAsset> = self.state.read(cx).project.assets.clone();
        let count = |f: AssetFilter| assets.iter().filter(|a| f.matches(a.kind)).count();
        let chips = AssetFilter::ALL.map(|f| {
            chip(
                SharedString::from(format!("filter-{}", f.label())),
                format!("{}  {}", f.label(), count(f)),
                self.filter == f,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set_filter(f, cx)))
        });
        let visible: Vec<&MediaAsset> = assets.iter().filter(|a| self.filter.matches(a.kind)).collect();
        let content_width = f32::from(window.viewport_size().width) - f32::from(theme::SIDEBAR_WIDTH) - 64.;
        let cols = grid_columns(content_width.min(1280.));
        let total_ms: u64 = assets.iter().filter_map(|a| a.duration_ms).sum();
        let subtitle = format!(
            "{} item{} · {} of footage & audio",
            assets.len(),
            if assets.len() == 1 { "" } else { "s" },
            crate::components::format_time(total_ms)
        );

        let body = if visible.is_empty() {
            self.empty_state(!assets.is_empty(), cx).into_any_element()
        } else {
            let cards: Vec<_> = visible.iter().map(|a| self.card(a, cx).into_any_element()).collect();
            div().grid().grid_cols(cols).gap_5().children(cards).into_any_element()
        };

        div().size_full().bg(theme::background()).child(
            div().id("assets-scroll").size_full().overflow_y_scroll().child(
                div()
                    .flex()
                    .flex_col()
                    .gap_8()
                    .p_8()
                    .pb(px(64.))
                    .max_w(px(1344.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .justify_between()
                            .gap_6()
                            .child(
                                div().flex().flex_col().gap_2().child(headline("Assets", px(40.))).child(
                                    div()
                                        .text_size(px(16.))
                                        .line_height(relative(1.5))
                                        .text_color(theme::on_surface_variant())
                                        .child(subtitle),
                                ),
                            )
                            .child(
                                secondary_button("assets-import", "Import")
                                    .child(icon("add").size(px(18.)))
                                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.navigate(Screen::Ingest, cx)))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(div().flex().flex_wrap().gap_2().children(chips))
                            .when_some(self.notice.clone(), |d, n| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .text_size(px(13.))
                                        .text_color(theme::on_surface_variant())
                                        .child(icon("info").size(px(16.)).text_color(theme::primary()))
                                        .child(n),
                                )
                            }),
                    )
                    .child(body),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_columns() {
        assert!(AssetFilter::All.matches(MediaKind::Audio));
        assert!(AssetFilter::Images.matches(MediaKind::Image));
        assert!(!AssetFilter::Video.matches(MediaKind::Audio));
        assert_eq!(grid_columns(100.), 2);
        assert_eq!(grid_columns(960.), 4);
        assert_eq!(grid_columns(5000.), 8);
    }
}
