//! Media bin thumbnails shared by the Ingest and Assets screens.

use super::{format_time, icon, icon_filled};
use crate::theme;
use gpui::{Div, FontWeight, ObjectFit, Pixels, SharedString, div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb};
use premiere_core::{MediaAsset, MediaKind};
use std::path::PathBuf;

/// Material Symbols icon for a media kind.
pub fn kind_icon(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "image",
        MediaKind::Video => "movie",
        MediaKind::Audio => "music_note",
    }
}

/// Human label and icon for a [`premiere_core::SourceRef::provider`].
pub fn provider_badge(provider: &str) -> (&'static str, &'static str) {
    match provider {
        "local" => ("Local", "laptop"),
        "google_drive" => ("Drive", "add_to_drive"),
        "google_photos" => ("Photos", "photo_library"),
        "phone" => ("Phone", "smartphone"),
        "usb" => ("USB", "usb"),
        "ai" => ("AI", "auto_awesome"),
        _ => ("Other", "cloud"),
    }
}

/// The file to show as a picture for `asset`, if any.
pub fn preview_path(asset: &MediaAsset) -> Option<PathBuf> {
    asset
        .thumbnail
        .clone()
        .or_else(|| (asset.kind == MediaKind::Image).then(|| asset.path.clone()))
}

/// Gradient + kind icon used when there is no picture (or it fails to load).
pub fn placeholder(name: &str, kind: MediaKind) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::placeholder_gradient(name))
        .child(icon(kind_icon(kind)).size(px(28.)).text_color(theme::on_surface().opacity(0.55)))
}

fn badge_text(asset: &MediaAsset) -> Option<SharedString> {
    match (asset.duration_ms, asset.kind) {
        (Some(ms), _) => Some(format_time(ms).into()),
        (None, MediaKind::Image) => asset.width.zip(asset.height).map(|(w, h)| format!("{w}×{h}").into()),
        _ => None,
    }
}

/// Fills its parent: picture (or placeholder), bottom scrim, duration badge,
/// and a check mark revealed when the parent group `group` is hovered.
/// `radius` rounds the picture itself (GPUI clips children rectangularly).
pub fn media_thumb(asset: &MediaAsset, group: &str, radius: Pixels) -> Div {
    let name = asset.name.clone();
    let kind = asset.kind;
    let picture = match preview_path(asset) {
        Some(path) => img(path)
            .size_full()
            .rounded(radius)
            .object_fit(ObjectFit::Cover)
            .with_fallback(move || placeholder(&name, kind).rounded(radius).into_any_element())
            .into_any_element(),
        None => placeholder(&name, kind).rounded(radius).into_any_element(),
    };
    let group = SharedString::from(group.to_string());
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(radius)
        .bg(theme::surface_container_high())
        .child(picture)
        .child(div().absolute().inset_0().rounded(radius).opacity(0.6).bg(linear_gradient(
            0.,
            linear_color_stop(gpui::black().opacity(0.8), 0.),
            linear_color_stop(gpui::black().opacity(0.0), 0.5),
        )))
        .child(
            div()
                .absolute()
                .bottom_2()
                .left_2()
                .right_2()
                .flex()
                .items_center()
                .justify_between()
                .child(match badge_text(asset) {
                    Some(text) => div()
                        .px_2()
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(gpui::black().opacity(0.5))
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0xffffff))
                        .child(text),
                    None => div(),
                })
                .child(
                    icon_filled("check_circle")
                        .size(px(16.))
                        .text_color(theme::primary())
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_prefers_thumbnail_then_image_path() {
        let mut video = MediaAsset::from_path("/tmp/a.mp4").unwrap();
        assert_eq!(preview_path(&video), None);
        video.thumbnail = Some("/tmp/a.jpg".into());
        assert_eq!(preview_path(&video), Some(PathBuf::from("/tmp/a.jpg")));
        let image = MediaAsset::from_path("/tmp/b.png").unwrap();
        assert_eq!(preview_path(&image), Some(PathBuf::from("/tmp/b.png")));
    }

    #[test]
    fn badges() {
        let mut a = MediaAsset::from_path("/tmp/a.mp4").unwrap();
        assert_eq!(badge_text(&a), None);
        a.duration_ms = Some(75_000);
        assert_eq!(badge_text(&a).map(|s| s.to_string()).as_deref(), Some("01:15"));
        assert_eq!(provider_badge("google_photos"), ("Photos", "photo_library"));
        assert_eq!(provider_badge("???").0, "Other");
    }
}
