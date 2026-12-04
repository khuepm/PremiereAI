//! Draggable horizontal slider (Obsidian Flow style).
//!
//! Stateless builder: the caller owns the value and receives new values
//! through `on_change` while the user clicks or drags anywhere on the track
//! (dragging keeps tracking outside the element until the mouse is released).

use crate::theme;
use gpui::{
    App, Bounds, BoxShadow, Div, ElementId, EmptyView, MouseButton, Pixels, Point, Stateful, Window, canvas, div, point, prelude::*, px,
    relative,
};
use std::cell::Cell;
use std::rc::Rc;

/// Drag payload identifying which slider is being dragged.
#[derive(Clone)]
struct SliderDrag(ElementId);

const THUMB: f32 = 18.;
const HEIGHT: f32 = 24.;

/// Maps a window position onto `0..=1` along `bounds`.
pub fn fraction_at(position: Point<Pixels>, bounds: Bounds<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0.0 {
        return 0.0;
    }
    (f32::from(position.x - bounds.origin.x) / width).clamp(0.0, 1.0)
}

/// A slider for `value` in `0..=1`. `on_change` receives the new value.
pub fn slider(id: impl Into<ElementId>, value: f32, on_change: impl Fn(f32, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let id: ElementId = id.into();
    let value = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
    let on_change = Rc::new(on_change);
    let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

    let track = div()
        .absolute()
        .left_0()
        .right_0()
        .top(px((HEIGHT - 6.) / 2.))
        .h(px(6.))
        .rounded_full()
        .bg(theme::surface_container_highest())
        .overflow_hidden()
        .child(div().h_full().w(relative(value)).bg(theme::primary().opacity(0.35)));

    let thumb = div()
        .absolute()
        .top(px((HEIGHT - THUMB) / 2.))
        .left(relative(value))
        .ml(px(-THUMB / 2.))
        .size(px(THUMB))
        .rounded_full()
        .bg(theme::primary())
        .shadow(vec![BoxShadow {
            color: theme::primary().opacity(0.45),
            offset: point(px(0.), px(0.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
        }]);

    let drag_id = id.clone();
    let down_change = on_change.clone();
    let down_bounds = bounds.clone();
    let capture_bounds = bounds.clone();
    div()
        .id(id.clone())
        .relative()
        .w_full()
        .h(px(HEIGHT))
        .cursor_pointer()
        .child(
            canvas(move |b, _, _| capture_bounds.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(track)
        .child(thumb)
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            if let Some(b) = down_bounds.get() {
                down_change(fraction_at(event.position, b), window, cx);
            }
        })
        .on_drag(SliderDrag(id), |_, _, _, cx| cx.new(|_| EmptyView))
        .on_drag_move::<SliderDrag>(move |event, window, cx| {
            if event.drag(cx).0 == drag_id {
                on_change(fraction_at(event.event.position, event.bounds), window, cx);
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn fraction_is_clamped_and_relative_to_bounds() {
        let b = Bounds::new(point(px(100.), px(0.)), size(px(200.), px(20.)));
        assert_eq!(fraction_at(point(px(100.), px(5.)), b), 0.0);
        assert_eq!(fraction_at(point(px(200.), px(5.)), b), 0.5);
        assert_eq!(fraction_at(point(px(400.), px(5.)), b), 1.0);
        assert_eq!(fraction_at(point(px(0.), px(5.)), b), 0.0);
        let empty = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(0.)));
        assert_eq!(fraction_at(point(px(10.), px(0.)), empty), 0.0);
    }
}
