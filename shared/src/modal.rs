//! What a modal is made of: the dimmed background with its panel, and the rounded button.

use gpui::{Div, FontWeight, MouseButton, Role, Stateful, div, prelude::*, px, rgb};

use crate::theme::{self, Palette};

/// Button with text.
pub fn pill(id: &'static str, label: &'static str, fill: u32, color: u32) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .h(px(30.0))
        .px(px(16.0))
        .rounded(px(theme::round(8.0)))
        .bg(rgb(fill))
        .text_color(rgb(color))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.opacity(0.85))
        .child(label)
}

/// Dimmed background and a panel that comes in rising and leaves going down.
pub fn popup(id: &'static str, width: f32, opening: f32, closing: Option<f32>, p: &Palette, panel: Div) -> (Stateful<Div>, Div) {
    const DROP: f32 = 90.0;
    let (drop, opacity) = match closing {
        Some(t) => (DROP * t * t, 1.0 - t),
        // The fade ends well before the movement.
        None => (DROP * (1.0 - opening).powi(3), (opening * 2.5).min(1.0)),
    };
    let veil = div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(gpui::black().opacity(0.39 * opacity));
    let panel = panel
        .relative()
        .top(px(drop))
        .opacity(opacity)
        .flex()
        .flex_col()
        .w(px(width))
        .p(px(18.0))
        .rounded(px(theme::round(14.0)))
        .bg(rgb(p.chrome))
        .border_1()
        .border_color(rgb(p.line))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    (veil, panel)
}
