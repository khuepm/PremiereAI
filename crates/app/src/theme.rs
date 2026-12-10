//! Obsidian Flow design tokens (see `ui/stitch_video/obsidian_flow/DESIGN.md`).
//!
//! Rules of the system, enforced by convention:
//! * **No-Line rule** – never section the UI with 1px solid borders; use
//!   tonal shifts between `surface*` tokens. When a border is unavoidable
//!   use [`ghost_border`].
//! * Depth comes from tonal layering, not drop shadows.
//! * Primary CTAs use [`primary_gradient`]; AI surfaces use [`glass`].
#![allow(dead_code)]

use gpui::{Background, Hsla, Pixels, linear_color_stop, linear_gradient, px, rgb};

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn background() -> Hsla {
    c(0x0e0e0e)
}
pub fn surface() -> Hsla {
    c(0x0e0e0e)
}
pub fn surface_container_lowest() -> Hsla {
    c(0x000000)
}
pub fn surface_container_low() -> Hsla {
    c(0x131313)
}
pub fn surface_container() -> Hsla {
    c(0x1a1a1a)
}
pub fn surface_container_high() -> Hsla {
    c(0x20201f)
}
pub fn surface_container_highest() -> Hsla {
    c(0x262626)
}
pub fn surface_variant() -> Hsla {
    c(0x262626)
}
pub fn surface_bright() -> Hsla {
    c(0x2c2c2c)
}

pub fn on_surface() -> Hsla {
    c(0xffffff)
}
pub fn on_surface_variant() -> Hsla {
    c(0xadaaaa)
}
pub fn outline() -> Hsla {
    c(0x767575)
}
pub fn outline_variant() -> Hsla {
    c(0x484847)
}

pub fn primary() -> Hsla {
    c(0xb6a0ff)
}
pub fn primary_dim() -> Hsla {
    c(0x7e51ff)
}
pub fn primary_container() -> Hsla {
    c(0xa98fff)
}
pub fn on_primary() -> Hsla {
    c(0x340090)
}
pub fn secondary() -> Hsla {
    c(0x00e3fd)
}
pub fn secondary_container() -> Hsla {
    c(0x006875)
}
pub fn on_secondary_container() -> Hsla {
    c(0xe8fbff)
}
pub fn tertiary() -> Hsla {
    c(0xff96bb)
}
pub fn tertiary_container() -> Hsla {
    c(0xfb81ae)
}
pub fn error() -> Hsla {
    c(0xff6e84)
}
pub fn success() -> Hsla {
    c(0x6ee7a0)
}

/// "Ghost border": `outline-variant` at 15% opacity.
pub fn ghost_border() -> Hsla {
    outline_variant().opacity(0.15)
}

/// Glassmorphism fill: `surface-variant` at 60% (GPUI has no backdrop blur,
/// so glass panels should sit on dark, low-contrast content).
pub fn glass() -> Hsla {
    surface_variant().opacity(0.6)
}

/// Signature CTA gradient: primary → primary-dim at 135°.
pub fn primary_gradient() -> Background {
    linear_gradient(135., linear_color_stop(primary(), 0.), linear_color_stop(primary_dim(), 1.))
}

/// Vertical tonal shift used behind large panels.
pub fn tonal_shift() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(surface_container_low(), 0.),
        linear_color_stop(surface(), 1.),
    )
}

/// Deterministic pleasant gradient for media without a thumbnail.
pub fn placeholder_gradient(seed: &str) -> Background {
    let h = seed.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let hue = (h % 360) as f32 / 360.0;
    let a = gpui::hsla(hue, 0.45, 0.32, 1.0);
    let b = gpui::hsla((hue + 0.12).fract(), 0.55, 0.14, 1.0);
    linear_gradient(150., linear_color_stop(a, 0.), linear_color_stop(b, 1.))
}

pub const FONT_HEADLINE: &str = "Manrope";
pub const FONT_BODY: &str = "Inter";

// Radii
pub const RADIUS_MD: Pixels = px(12.);
pub const RADIUS_LG: Pixels = px(16.);
pub const RADIUS_XL: Pixels = px(24.);

// Layout
pub const TOP_BAR_HEIGHT: Pixels = px(64.);
pub const SIDEBAR_WIDTH: Pixels = px(256.);
