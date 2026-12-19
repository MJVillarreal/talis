//! Switches, segmented choices and dropdowns that move the same way in every program.

use std::{
    rc::Rc,
    sync::atomic::{AtomicU8, Ordering::Relaxed},
    time::Instant,
};

use gpui::{
    App, Div, ElementId, FocusHandle, KeyDownEvent, MouseButton, Role, SharedString, Stateful, Window, anchored, deferred, div, prelude::*, px, rgb,
};
use gpui::Entity;
use gpui_component::input::{Input, InputState};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

use crate::theme::{self, Lucide, Palette, lucide};

/// A text field inside a box of our own, with the size of the text around it: the library's is another one.
pub fn field(state: &Entity<InputState>) -> Input {
    Input::new(state).appearance(false).text_size(px(13.5))
}

/// Seconds a control takes to move.
const TIME: f32 = 0.16;

/// What the program's own setting says: 0 follows Windows, 1 never, 2 always.
static ASKED: AtomicU8 = AtomicU8::new(0);

/// For a program with its own animations setting.
pub fn set_animated(on: bool) {
    ASKED.store(if on { 2 } else { 1 }, Relaxed);
}

/// Off when Windows is set to show no animations, unless the program says otherwise.
pub fn animated() -> bool {
    let asked = ASKED.load(Relaxed);
    if asked != 0 {
        return asked == 2;
    }
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on != 0
}

/// How far along a movement that started at `since` is, from 0 to 1.
fn progress(since: Instant) -> f32 {
    if animated() { (since.elapsed().as_secs_f32() / TIME).min(1.0) } else { 1.0 }
}

#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    since: Instant,
}

impl Glide {
    /// Fast at first, slowing as it arrives.
    fn at(&self, t: f32) -> f32 {
        self.from + (self.to - self.from) * (1.0 - (1.0 - t).powi(3))
    }
}

/// Follows `target`, sliding there when it changes. It is there at once the first time.
fn follow(key: String, target: f32, window: &mut Window, cx: &mut App) -> f32 {
    let state = window.use_keyed_state(ElementId::from(SharedString::from(key)), cx, |_, _| Glide { from: target, to: target, since: Instant::now() });
    let mut glide = *state.read(cx);
    if glide.to != target {
        glide = Glide { from: glide.at(progress(glide.since)), to: target, since: Instant::now() };
        state.update(cx, |state, _| *state = glide);
    }
    let t = progress(glide.since);
    if t < 1.0 {
        window.request_animation_frame();
    }
    glide.at(t)
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let part = |shift: u32| {
        let (a, b) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((a + (b - a) * t).round() as u32) << shift
    };
    part(16) | part(8) | part(0)
}

/// An on and off switch; the caller says what a click does.
pub fn toggle(id: impl Into<ElementId>, on: bool, label: impl Into<SharedString>, p: &Palette, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let id = id.into();
    let t = follow(format!("{id}-knob"), if on { 1.0 } else { 0.0 }, window, cx);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.into())
        .flex()
        .flex_none()
        .items_center()
        .w(px(40.0))
        .h(px(22.0))
        .p(px(2.0))
        .rounded(px(theme::round(11.0)))
        .bg(rgb(mix(p.track, p.accent, t)))
        .child(div().flex_none().ml(px(18.0 * t)).size(px(18.0)).rounded(px(theme::round(9.0))).bg(rgb(p.on_accent)))
        .cursor_pointer()
}

/// A square with only a drawing, for what can be done to an item of a list.
pub fn icon_button(id: impl Into<ElementId>, icon: Lucide, label: &'static str, destructive: bool, p: &Palette) -> Stateful<Div> {
    let (over, ink) = if destructive { (p.danger_fill, p.on_accent) } else { (p.hover, p.text) };
    theme::lucide(icon, 15.0)
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded(px(theme::round(8.0)))
        .hover(move |s| s.bg(rgb(over)).text_color(rgb(ink)))
        .cursor_pointer()
}

/// A row of choices with a highlight that slides to the active one. `items` bring their own look and clicks,
/// without a background: `fill` is it.
pub fn segmented(id: &'static str, items: Vec<Stateful<Div>>, active: usize, fill: u32, window: &mut Window, cx: &mut App) -> Div {
    // Where each item is from the left of the row, and how wide: known after the first frame.
    let places = window.use_keyed_state(ElementId::from(SharedString::from(format!("{id}-places"))), cx, |_, _| Vec::<(f32, f32)>::new());
    let place = places.read(cx).get(active).copied();
    let highlight = place.map(|(left, width)| {
        let (left, width) = (follow(format!("{id}-left"), left, window, cx), follow(format!("{id}-width"), width, window, cx));
        div().absolute().top(px(2.0)).bottom(px(2.0)).left(px(left)).w(px(width)).rounded(px(theme::round(7.0))).bg(rgb(fill))
    });
    let known = highlight.is_some();
    let items = items.into_iter().enumerate().map(|(i, item)| item.when(!known && i == active, |d| d.bg(rgb(fill))));
    div()
        .relative()
        .flex()
        .flex_none()
        .gap(px(2.0))
        .p(px(2.0))
        // The highlight goes first, to be painted under the labels.
        .child(highlight.unwrap_or_else(|| div().absolute()))
        .children(items)
        .on_children_prepainted(move |bounds, _, cx| {
            let Some(first) = bounds.get(1).map(|b| b.origin.x) else { return };
            let now: Vec<(f32, f32)> = bounds[1..].iter().map(|b| (2.0 + f32::from(b.origin.x - first), f32::from(b.size.width))).collect();
            places.update(cx, |places, cx| {
                if *places != now {
                    *places = now;
                    cx.notify();
                }
            });
        })
}

struct Drop {
    open: bool,
    /// When it last opened or closed.
    since: Instant,
    /// The row the arrows are on.
    cursor: usize,
    focus: FocusHandle,
}

impl Drop {
    fn set(&mut self, open: bool, cursor: usize) {
        (self.open, self.since, self.cursor) = (open, Instant::now(), cursor);
    }
}

/// A dropdown: its list comes down and goes back up. Arrows, Enter and Escape work once it has been used.
#[allow(clippy::too_many_arguments)]
pub fn select(
    id: &'static str,
    options: Vec<SharedString>,
    picked: usize,
    width: f32,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    select_fonts(id, options, Vec::new(), picked, width, p, window, cx, pick)
}

/// `select` with each option written in the font of the same place in `fonts`.
#[allow(clippy::too_many_arguments)]
pub fn select_fonts(
    id: &'static str,
    options: Vec<SharedString>,
    fonts: Vec<SharedString>,
    picked: usize,
    width: f32,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let look = move |i: usize, label: Div, _: bool| label.when_some(fonts.get(i).cloned(), |d, f| d.font_family(f));
    select_looks(id, options, look, picked, width, p, window, cx, pick)
}

/// `select` where `look` dresses each option as what it stands for. It gets the place of the option, what its name
/// goes into, and whether that is in the open list (not on the closed control).
#[allow(clippy::too_many_arguments)]
pub fn select_looks(
    id: &'static str,
    options: Vec<SharedString>,
    look: impl Fn(usize, Div, bool) -> Div + 'static,
    picked: usize,
    width: f32,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let state = window.use_keyed_state(ElementId::from(SharedString::from(format!("{id}-drop"))), cx, |_, cx| Drop {
        open: false,
        // Long ago: nothing is on its way out.
        since: Instant::now() - std::time::Duration::from_secs(60),
        cursor: 0,
        focus: cx.focus_handle(),
    });
    let (open, since, cursor, focus) = {
        let drop = state.read(cx);
        (drop.open, drop.since, drop.cursor, drop.focus.clone())
    };
    let t = progress(since);
    if t < 1.0 {
        window.request_animation_frame();
    }
    let hover = p.hover;
    let count = options.len();
    let pick = Rc::new(pick);
    let label = options.get(picked).cloned().unwrap_or_default();

    let face = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .track_focus(&focus)
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .w(px(width))
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(theme::round(8.0)))
        .bg(rgb(p.field))
        .hover(move |s| s.bg(rgb(hover)))
        .text_size(px(13.0))
        .text_color(rgb(p.text))
        .child(look(picked, div().min_w_0().truncate(), false).child(label))
        .child(lucide(Lucide::ChevronDown, 14.0).text_color(rgb(p.dim)))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, {
            let (state, focus) = (state.clone(), focus.clone());
            move |_, window, cx| {
                window.prevent_default();
                focus.focus(window, cx);
                state.update(cx, |drop, cx| {
                    // This same press, outside the list, may have just closed it.
                    if drop.open || drop.since.elapsed().as_millis() > 30 {
                        drop.set(!drop.open, picked);
                        cx.notify();
                    }
                });
            }
        })
        .on_key_down({
            let (state, pick) = (state.clone(), pick.clone());
            move |event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let taken = match (key, open) {
                    ("down" | "up" | "enter" | "space", false) => {
                        state.update(cx, |drop, cx| {
                            drop.set(true, picked);
                            cx.notify();
                        });
                        true
                    }
                    ("down" | "up", true) => {
                        let step = if key == "down" { 1 } else { count.saturating_sub(1) };
                        state.update(cx, |drop, cx| {
                            drop.cursor = (drop.cursor + step) % count.max(1);
                            cx.notify();
                        });
                        true
                    }
                    ("enter" | "space" | "escape", true) => {
                        state.update(cx, |drop, cx| {
                            drop.set(false, drop.cursor);
                            cx.notify();
                        });
                        if key != "escape" {
                            pick(cursor, window, cx);
                        }
                        true
                    }
                    _ => false,
                };
                if taken {
                    cx.stop_propagation();
                }
            }
        });

    // Gone once it has finished closing.
    let list = (open || t < 1.0).then(|| {
        let away = if open { (1.0 - t).powi(3) } else { t * t };
        let rows = options.into_iter().enumerate().map(|(i, option)| {
            let (state, pick) = (state.clone(), pick.clone());
            div()
                .id((id, i))
                .role(Role::Button)
                .aria_label(option.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(theme::round(7.0)))
                .when(i == cursor, |d| d.bg(rgb(hover)))
                .hover(move |s| s.bg(rgb(hover)))
                .cursor_pointer()
                .child(div().flex_none().w(px(14.0)).when(i == picked, |d| d.child(lucide(Lucide::Check, 14.0))))
                .child(look(i, div().min_w_0().truncate(), true).child(option))
                .on_click(move |_, window, cx| {
                    state.update(cx, |drop, cx| {
                        drop.set(false, i);
                        cx.notify();
                    });
                    pick(i, window, cx);
                })
        });
        let state = state.clone();
        let panel = div()
            .id((id, usize::MAX))
            .mt(px(4.0 - 8.0 * away))
            .opacity(1.0 - away)
            .flex()
            .flex_col()
            .w(px(width))
            .max_h(px(260.0))
            .overflow_y_scroll()
            .p(px(4.0))
            .rounded(px(theme::round(10.0)))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .text_size(px(13.0))
            .text_color(rgb(p.text))
            .occlude()
            .children(rows)
            .on_mouse_down_out(move |_, _, cx| {
                state.update(cx, |drop, cx| {
                    if drop.open {
                        drop.set(false, drop.cursor);
                        cx.notify();
                    }
                });
            });
        // Above everything else, and never cut by what scrolls.
        div().h_0().child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(panel)).with_priority(1))
    });

    div().flex().flex_col().flex_none().child(face).children(list)
}
