//! Playing video and sound inside a window, for any program: Windows' media engine (or ffmpeg, elsewhere) does the decoding, the sound
//! and keeping the two together; its pictures are copied to where the window can draw them. And the bar that
//! drives it.


use std::sync::Arc;

use gpui::{
    Bounds, Context, DispatchPhase, Div, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, RenderImage, Role, Stateful, Window, canvas, div,
    prelude::*, px, relative, rgb,
};
use gpui_component::tooltip::Tooltip;

use crate::{
    i18n::tr,
    theme::{self, Lucide, Palette, lucide},
};

#[cfg(windows)]
#[path = "player_windows.rs"]
mod engine;
#[cfg(not(windows))]
#[path = "player_ffmpeg.rs"]
mod engine;

pub use engine::Player;

/// BGRA pixels with their width and height, as something to draw.
pub fn image_of(frame: Option<(u32, u32, Vec<u8>)>) -> Option<Arc<RenderImage>> {
    let (width, height, pixels) = frame?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(width, height, pixels)?)])))
}

/// What the bar shows.
#[derive(Clone, Copy)]
pub struct Shown {
    pub at: f32,
    pub length: f32,
    pub playing: bool,
    pub muted: bool,
    pub volume: f32,
}

impl Default for Shown {
    fn default() -> Self {
        Shown { at: 0.0, length: 0.0, playing: false, muted: false, volume: 1.0 }
    }
}

/// What is asked of the bar's program.
#[derive(Clone, Copy)]
pub enum Control {
    Play,
    Mute,
    /// The position bar is pressed or dragged at this share of the whole.
    Seek(f32),
    /// And now it is let go.
    LetGo,
    /// From 0 to 1.
    Volume(f32),
}

fn clock(seconds: f32) -> String {
    let s = seconds as u32;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        hours => format!("{hours}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// The player bar: play, the time, the position in the whole, its length and the sound, with how loud.
pub fn bar<V: 'static>(shown: Shown, width: f32, p: &Palette, window: &mut Window, cx: &mut Context<V>, act: fn(&mut V, Control, &mut Context<V>)) -> Div {
    let hover = p.hover;
    let round = |id: &'static str, icon: Lucide, tip: &'static str, control: Control, cx: &mut Context<V>| {
        lucide(icon, 16.0)
            .id(id)
            .role(Role::Button)
            .aria_label(tip)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(36.0))
            .rounded(px(theme::round(18.0)))
            .hover(move |s| s.bg(rgb(hover)))
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| act(this, control, cx)))
    };
    let loud = if shown.muted { 0.0 } else { shown.volume };
    let speaker = match loud {
        0.0 => Lucide::VolumeX,
        ..0.5 => Lucide::Volume1,
        _ => Lucide::Volume2,
    };
    let play = round("player-play", if shown.playing { Lucide::Pause } else { Lucide::Play }, tr("Play or pause", "Reproducir o pausar"), Control::Play, cx);
    let sound = round("player-mute", speaker, tr("Mute", "Silenciar"), Control::Mute, cx);
    let time = |seconds: f32| div().flex_none().w(px(60.0)).text_center().text_size(px(12.5)).text_color(rgb(p.dim)).child(clock(seconds));
    let share = if shown.length > 0.0 { shown.at / shown.length } else { 0.0 };
    let position = slider("player-position", tr("Position", "Posición"), share, Control::Seek, Some(Control::LetGo), p, window, cx, act).flex_1();
    let level = slider("player-volume", tr("Volume", "Volumen"), loud, Control::Volume, None, p, window, cx, act).flex_none().w(px(80.0));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(14.0))
        .w(px(width))
        .child(play)
        .child(time(shown.at))
        .child(position)
        .child(time(shown.length))
        .child(div().flex().flex_none().items_center().gap(px(8.0)).pr(px(6.0)).child(sound).child(level))
}

/// A bar with a knob at `share` of it. `set` is asked where it is pressed or dragged to, and `release` at the
/// end of that.
#[allow(clippy::too_many_arguments)]
pub fn slider<V: 'static>(
    id: &'static str,
    label: &'static str,
    share: f32,
    set: fn(f32) -> Control,
    release: Option<Control>,
    p: &Palette,
    window: &mut Window,
    cx: &mut Context<V>,
    act: impl Fn(&mut V, Control, &mut Context<V>) + Clone + 'static,
) -> Stateful<Div> {
    const KNOB: f32 = 14.0;
    let share = share.clamp(0.0, 1.0);
    let line = |color: u32| div().absolute().top(px(9.5)).left_0().h(px(5.0)).rounded(px(theme::round(2.5))).bg(rgb(color));
    // The press, the move and the release are of the window: the bar is held also with the pointer off it.
    let held = window.use_keyed_state(ElementId::Name(id.into()), cx, |_, _| false);
    let view = cx.entity().downgrade();
    let press = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let to = move |x: Pixels| (f32::from(x - bounds.origin.x) / f32::from(bounds.size.width)).clamp(0.0, 1.0);
            let (down, taken, pressed) = (view.clone(), held.clone(), act.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && bounds.contains(&event.position) {
                    taken.update(cx, |held, _| *held = true);
                    let _ = down.update(cx, |this, cx| pressed(this, set(to(event.position.x)), cx));
                }
            });
            let (drag, taken, dragged) = (view.clone(), held.clone(), act.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.dragging() && *taken.read(cx) {
                    let _ = drag.update(cx, |this, cx| dragged(this, set(to(event.position.x)), cx));
                }
            });
            let (up, taken) = (view.clone(), held.clone());
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && taken.update(cx, |held, _| std::mem::take(held)) {
                    if let Some(control) = release {
                        let _ = up.update(cx, |this, cx| act(this, control, cx));
                    }
                }
            });
        },
    )
    .absolute()
    .size_full();
    div()
        .id(id)
        .role(Role::Slider)
        .aria_label(label)
        .relative()
        .h(px(24.0))
        .cursor_pointer()
        .child(line(p.track).w_full())
        .child(line(p.accent).w(relative(share)))
        .child(div().absolute().top(px(5.0)).left(relative(share)).ml(px(-KNOB / 2.0)).size(px(KNOB)).rounded(px(theme::round(7.0))).bg(rgb(p.text)))
        .child(press)
}

