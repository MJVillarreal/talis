//! The buttons of the title bar every window draws for itself.

use gpui::{Div, Role, Window, WindowControlArea, div, prelude::*, px, rgb};
use lucide_icons::Icon as Lucide;

use crate::{
    i18n::tr,
    theme::{self, Palette, lucide},
};

/// Minimize, maximize (or restore) and close: rounded squares away from the edges.
pub fn buttons(window: &Window, p: &Palette) -> Div {
    let (danger, hover, on_danger) = (p.danger_fill, p.hover, p.on_accent);
    let button = |id: &'static str, icon: Div, name: &'static str, area: WindowControlArea| {
        let close = area == WindowControlArea::Close;
        let fill = rgb(if close { danger } else { hover });
        icon.id(id)
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .items_center()
            .justify_center()
            .size(px(32.0))
            .rounded(px(theme::round(8.0)))
            .cursor_pointer()
            .window_control_area(area)
            .hover(move |s| match close {
                true => s.bg(fill).text_color(rgb(on_danger)),
                false => s.bg(fill),
            })
    };
    // Lucide drawings do not fill their box equally (the X, only half): the size evens them out.
    let maximize = match window.is_maximized() {
        true => div().child(gpui::svg().data(theme::RESTORE).size(px(13.0)).text_color(rgb(p.text))),
        false => lucide(Lucide::Square, 13.0),
    };
    div()
        .flex()
        .flex_none()
        .gap(px(4.0))
        .pr(px(8.0))
        .child(button("minimize", lucide(Lucide::Minus, 16.0), tr("Minimize", "Minimizar"), WindowControlArea::Min))
        .child(button("maximize", maximize, tr("Maximize or restore", "Maximizar o restaurar"), WindowControlArea::Max))
        .child(button("close", lucide(Lucide::X, 17.5), tr("Close", "Cerrar"), WindowControlArea::Close))
}
