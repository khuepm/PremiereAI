//! Draggable horizontal slider and an element-bounds tracker.
//!
//! GPUI mouse events carry window coordinates, so interactive widgets that
//! need local positions (sliders, timelines) record their laid-out bounds
//! every frame with [`bounds_tracker`] and convert with [`fraction_at`].

use crate::theme;
use gpui::{Bounds, Div, ElementId, Hsla, Pixels, Stateful, canvas, div, prelude::*, px, relative};
use std::cell::Cell;
use std::rc::Rc;

/// Shared, frame-updated bounds of an element.
pub type SharedBounds = Rc<Cell<Bounds<Pixels>>>;

/// An invisible, absolutely positioned element filling its parent that
/// stores the parent's bounds into `cell` on every prepaint. The parent
/// must be `.relative()`.
pub fn bounds_tracker(cell: SharedBounds) -> impl IntoElement {
    canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// Horizontal position of `x` (window coordinates) inside `bounds`, as a
/// fraction in `0..=1`.
pub fn fraction_at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    let w = f32::from(bounds.size.width);
    if w <= 0.0 {
        return 0.0;
    }
    (f32::from(x - bounds.origin.x) / w).clamp(0.0, 1.0)
}

/// A thin slider track with a filled part and a round knob. Attach
/// `.on_mouse_down(..)` and compute the value with [`fraction_at`] using
/// the same `bounds` cell; keep dragging with a parent `on_mouse_move`.
/// `knob` adds a round handle at the end of the fill.
pub fn drag_slider(
    id: impl Into<ElementId>,
    fraction: f32,
    bounds: SharedBounds,
    accent: Hsla,
    height: Pixels,
    knob: bool,
) -> Stateful<Div> {
    let f = fraction.clamp(0.0, 1.0);
    let knob_size = px(14.);
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .h(px(16.))
        .cursor_pointer()
        .child(bounds_tracker(bounds))
        .child(
            div()
                .w_full()
                .h(height)
                .rounded_full()
                .bg(theme::surface_container_highest())
                .overflow_hidden()
                .child(div().h_full().rounded_full().bg(accent).w(relative(f))),
        )
        .when(knob, |d| {
            // Knob, centred on the fill end.
            d.child(
                div()
                    .absolute()
                    .top(px(1.))
                    .left(relative(f))
                    .ml(-knob_size / 2.)
                    .size(knob_size)
                    .rounded_full()
                    .bg(theme::on_surface())
                    .border_2()
                    .border_color(accent),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn fraction_is_clamped() {
        let b = Bounds::new(point(px(100.), px(0.)), size(px(200.), px(10.)));
        assert_eq!(fraction_at(b, px(100.)), 0.0);
        assert_eq!(fraction_at(b, px(200.)), 0.5);
        assert_eq!(fraction_at(b, px(400.)), 1.0);
        assert_eq!(fraction_at(b, px(0.)), 0.0);
        assert_eq!(fraction_at(Bounds::default(), px(5.)), 0.0);
    }
}
