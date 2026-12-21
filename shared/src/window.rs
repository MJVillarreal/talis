//! The buttons of the title bar every window draws for itself.

use gpui::{App, Div, Role, Window, WindowControlArea, div, prelude::*, px, rgb};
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
            .window_area(area)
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

/// What a window asks of its system for the frame. Windows draws our title bar inside its own frame; Linux desktops
/// would add a bar of their own on top of ours, so there the program is asked to be left without one.
pub fn decorations() -> Option<gpui::WindowDecorations> {
    cfg!(not(windows)).then_some(gpui::WindowDecorations::Client)
}

/// Gives an element the job of a window control. Windows finds them by where the mouse is (`window_control_area`);
/// elsewhere nobody does, so each one asks for its move, minimize, zoom or close when pressed.
pub trait WindowArea: InteractiveElement + Sized {
    fn window_area(self, area: WindowControlArea) -> Self {
        #[cfg(windows)]
        {
            self.window_control_area(area)
        }
        #[cfg(not(windows))]
        {
            use gpui::MouseButton::Left;
            match area {
                WindowControlArea::Drag => self.on_mouse_down(Left, |event, window, _| match event.click_count {
                    2 => window.zoom_window(),
                    _ => window.start_window_move(),
                }),
                WindowControlArea::Min => self.on_mouse_up(Left, |_, window, _| window.minimize_window()),
                WindowControlArea::Max => self.on_mouse_up(Left, |_, window, _| window.zoom_window()),
                WindowControlArea::Close => self.on_mouse_up(Left, |_, window, cx| close(window, cx)),
            }
        }
    }
}

impl<T: InteractiveElement + Sized> WindowArea for T {}

type Guard = std::rc::Rc<dyn Fn(&mut Window, &mut App) -> bool>;

thread_local! {
    static GUARDS: std::cell::RefCell<std::collections::HashMap<gpui::WindowId, Guard>> = std::cell::RefCell::default();
}

/// `Window::on_window_should_close`, also for the close button of our own title bar: the system only asks the
/// program when its own button is pressed, so without this a window could not refuse to close from ours.
pub fn on_should_close(window: &Window, cx: &App, ask: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    let ask: Guard = std::rc::Rc::new(ask);
    GUARDS.with_borrow_mut(|guards| guards.insert(window.window_handle().window_id(), ask.clone()));
    window.on_window_should_close(cx, move |window, cx| ask(window, cx));
}

/// Closes the window unless it asked not to be (see `on_should_close`).
pub fn close(window: &mut Window, cx: &mut App) {
    let ask = GUARDS.with_borrow(|guards| guards.get(&window.window_handle().window_id()).cloned());
    if ask.is_none_or(|ask| ask(window, cx)) {
        window.remove_window();
    }
}
