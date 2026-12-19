//! The durations of the design system, and how far along something that started is. Nothing moves with
//! animations off.

use std::time::{Duration, Instant};

use gpui::{Animation, AnimationExt as _, AnyElement, ElementId, IntoElement, Styled, Window};
use talis_shared::controls::animated;

/// A menu.
pub const MENU: f32 = 0.16;
/// A tab or a row that comes or goes.
pub const ITEM: f32 = 0.2;
/// From one view to another.
pub const VIEW: f32 = 0.25;

pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// From 0 to 1 since `since`, asking for frames until it gets there.
pub fn along(since: Instant, seconds: f32, window: &mut Window) -> f32 {
    if !animated() {
        return 1.0;
    }
    let t = (since.elapsed().as_secs_f32() / seconds).min(1.0);
    if t < 1.0 {
        window.request_animation_frame();
    }
    t
}

/// Runs `with` from 0 to 1 the first time the element with this id is drawn.
pub fn enter<E: IntoElement + Styled + 'static>(element: E, id: impl Into<ElementId>, seconds: f32, with: impl Fn(E, f32) -> E + 'static) -> AnyElement {
    if !animated() {
        return element.into_any_element();
    }
    element.with_animation(id, Animation::new(Duration::from_secs_f32(seconds)).with_easing(ease), with).into_any_element()
}
