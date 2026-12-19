//! The picker of an accent color of one's own: saturation and brightness, a hue bar and the code of the color.

use std::{cell::Cell, rc::Rc};

use gpui::{Bounds, Pixels, Point, canvas, linear_color_stop, linear_gradient};

use super::*;

const WIDTH: f32 = 216.0;
const AREA: f32 = 132.0;

/// Where the picker is at. Hue, saturation and value are kept apart from the color: with a gray there would be
/// no hue to remember.
pub(super) struct Picker {
    open: bool,
    hue: f32,
    saturation: f32,
    value: f32,
    hex: Entity<InputState>,
    area: Rc<Cell<Bounds<Pixels>>>,
    bar: Rc<Cell<Bounds<Pixels>>>,
    _typed: Subscription,
}

#[derive(Clone, Copy)]
struct DragArea;
#[derive(Clone, Copy)]
struct DragBar;

/// Hue, saturation and value, all from 0 to 1, to 0xrrggbb.
fn rgb_of(h: f32, s: f32, v: f32) -> u32 {
    let channel = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u32
    };
    channel(5.0) << 16 | channel(3.0) << 8 | channel(1.0)
}

fn hsv_of(color: u32) -> (f32, f32, f32) {
    let [r, g, b] = [16, 8, 0].map(|shift| (color >> shift & 255) as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let delta = max - min;
    let hue = match () {
        _ if delta == 0.0 => 0.0,
        _ if max == r => ((g - b) / delta).rem_euclid(6.0),
        _ if max == g => (b - r) / delta + 2.0,
        _ => (r - g) / delta + 4.0,
    };
    (hue / 6.0, if max == 0.0 { 0.0 } else { delta / max }, max)
}

/// "#rrggbb" or "rrggbb".
fn typed_color(text: &str) -> Option<u32> {
    let hex = text.trim().trim_start_matches('#');
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(hex, 16).ok())?
}

/// Where `at` falls inside `bounds`, from 0 to 1 on each side.
fn place(bounds: Bounds<Pixels>, at: Point<Pixels>) -> (f32, f32) {
    let part = |from: Pixels, size: Pixels, p: Pixels| (f32::from(p - from) / f32::from(size).max(1.0)).clamp(0.0, 1.0);
    (part(bounds.left(), bounds.size.width, at.x), part(bounds.top(), bounds.size.height, at.y))
}

/// Records where an element was painted, to know what a click on it means.
fn measure(into: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    canvas(move |bounds, _, _| into.set(bounds), |_, _, _, _| {}).absolute().size_full()
}

/// The round handle, centered on a point given in parts of its parent.
fn handle(x: f32, y: f32, color: u32) -> Div {
    div().absolute().left(gpui::relative(x)).top(gpui::relative(y)).ml(px(-8.0)).mt(px(-8.0)).size(px(16.0)).rounded_full().border_2().border_color(rgb(0xffffff)).bg(rgb(color)).shadow_md()
}

impl Explorer {
    fn picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &mut Picker {
        if self.settings.picker.is_none() {
            let hex = cx.new(|cx| InputState::new(window, cx));
            let typed = cx.subscribe_in(&hex, window, |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(color) = typed_color(&input.read(cx).value())
                {
                    let (h, s, v) = hsv_of(color);
                    this.pick(h, s, v, window, cx);
                }
            });
            self.settings.picker = Some(Picker { open: false, hue: 0.0, saturation: 0.0, value: 0.0, hex, area: Rc::default(), bar: Rc::default(), _typed: typed });
        }
        self.settings.picker.as_mut().expect("just set")
    }

    /// Takes a color as the accent, at once.
    fn pick(&mut self, hue: f32, saturation: f32, value: f32, window: &mut Window, cx: &mut Context<Self>) {
        let picker = self.picker(window, cx);
        (picker.hue, picker.saturation, picker.value) = (hue, saturation, value);
        let code = format!("#{:06x}", rgb_of(hue, saturation, value));
        picker.hex.clone().update(cx, |input, cx| input.set_value(code.clone(), window, cx));
        let saved = theme::set_accent(&code);
        self.edit_theme(saved, window, cx);
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let color = theme::palette(self.dark).accent;
        let picker = self.picker(window, cx);
        picker.open = !picker.open;
        (picker.hue, picker.saturation, picker.value) = hsv_of(color);
        picker.hex.clone().update(cx, |input, cx| input.set_value(format!("#{color:06x}"), window, cx));
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.settings.picker {
            picker.open = false;
            cx.notify();
        }
    }

    /// The dot that opens the picker (filled with the color when it is one's own) and, open, its panel.
    pub(super) fn custom_color(&mut self, own: bool, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let picker = self.picker(window, cx);
        let (open, hue, saturation, value, hex, area, bar) = (picker.open, picker.hue, picker.saturation, picker.value, picker.hex.clone(), picker.area.clone(), picker.bar.clone());
        let name = tr("Your own color", "Color propio");
        let trigger = div()
            .id("own-color")
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .items_center()
            .justify_center()
            .size(px(34.0))
            .rounded_full()
            .border_2()
            .border_color(if own { gpui::Hsla::from(rgb(p.text)) } else { gpui::transparent_black() })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded_full()
                    .map(|d| if own { d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)) } else { d.bg(glass(p.surface)).text_color(rgb(p.text)).hover(|s| s.bg(rgb(p.hover))) })
                    .child(lucide(Lucide::Pipette, 13.0)),
            )
            .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx)));
        if !open {
            return div().child(trigger);
        }
        let at_area = area.clone();
        let at_bar = bar.clone();
        let pure = rgb_of(hue, 1.0, 1.0);
        let layer = || div().absolute().size_full().rounded(px(theme::round(8.0)));
        let shade = div()
            .id("color-area")
            .relative()
            .w(px(WIDTH))
            .h(px(AREA))
            .cursor_crosshair()
            .child(layer().bg(rgb(pure)))
            .child(layer().bg(linear_gradient(90.0, linear_color_stop(gpui::white(), 0.0), linear_color_stop(gpui::white().opacity(0.0), 1.0))))
            .child(layer().bg(linear_gradient(180.0, linear_color_stop(gpui::black().opacity(0.0), 0.0), linear_color_stop(gpui::black(), 1.0))))
            // The layers underneath show through the soft edge of the black one, as a light rim: a ring of the
            // panel's own color covers it.
            .child(div().absolute().top(px(-1.0)).left(px(-1.0)).right(px(-1.0)).bottom(px(-1.0)).rounded(px(theme::round(8.0) + 1.0)).border_2().border_color(rgb(p.chrome)))
            .child(measure(area))
            .child(handle(saturation, 1.0 - value, rgb_of(hue, saturation, value)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                let (x, y) = place(at_area.get(), e.position);
                this.pick(hue, x, 1.0 - y, window, cx);
            }))
            .on_drag(DragArea, |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<DragArea>, window, cx| {
                let (x, y) = place(e.bounds, e.event.position);
                this.pick(hue, x, 1.0 - y, window, cx);
            }));
        // Six blends of two colors make the whole wheel.
        let mut wheel = div().flex().size_full().rounded_full().overflow_hidden();
        for i in 0..6u8 {
            let stop = |n: u8, at: f32| linear_color_stop(rgb(rgb_of(f32::from(n % 6) / 6.0, 1.0, 1.0)), at);
            let round = theme::round(7.0);
            wheel = wheel.child(
                div()
                    .flex_1()
                    .h_full()
                    .when(i == 0, |d| d.rounded_l(px(round)))
                    .when(i == 5, |d| d.rounded_r(px(round)))
                    .bg(linear_gradient(90.0, stop(i, 0.0), stop(i + 1, 1.0))),
            );
        }
        let hues = div()
            .id("color-hue")
            .relative()
            .w(px(WIDTH))
            .h(px(14.0))
            .cursor_pointer()
            .child(wheel)
            .child(measure(bar))
            .child(handle(hue, 0.5, pure))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                // Just short of 1, which would be the same red as 0 with the handle at the other end.
                let x = place(at_bar.get(), e.position).0.min(0.999);
                this.pick(x, saturation.max(0.05), value.max(0.05), window, cx);
            }))
            .on_drag(DragBar, |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<DragBar>, window, cx| {
                let x = place(e.bounds, e.event.position).0.min(0.999);
                this.pick(x, saturation.max(0.05), value.max(0.05), window, cx);
            }));
        let code = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_none().size(px(30.0)).rounded(px(theme::round(8.0))).bg(rgb(p.accent)))
            .child(div().flex_1().h(px(30.0)).flex().items_center().rounded(px(theme::round(8.0))).bg(glass(p.field)).child(Input::new(&hex).appearance(false)));
        let panel = div()
            .id("color-panel")
            .occlude()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(12.0))
            .mt(px(6.0))
            .rounded(px(theme::round(12.0)))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .child(shade)
            .child(hues)
            .child(code)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_picker(cx)));
        div().child(trigger).child(gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.0)).child(panel)).with_priority(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_go_to_the_picker_and_back() {
        for color in [0x000000, 0xffffff, 0x808080, 0xff0000, 0x00ff00, 0x0000ff, 0x0a64c8, 0xff6a00, 0xc42b7c] {
            let (h, s, v) = hsv_of(color);
            assert_eq!(rgb_of(h, s, v), color, "{color:06x}");
        }
        assert_eq!((typed_color(" #0A64C8 "), typed_color("0a64c8"), typed_color("#abc")), (Some(0x0a64c8), Some(0x0a64c8), None));
    }
}
