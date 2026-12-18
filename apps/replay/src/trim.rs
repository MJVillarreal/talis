//! Cutting a clip: two handles on a strip of its pictures and the picture at the one being moved.

use std::{path::PathBuf, sync::Arc};

use gpui::{
    AnyElement, AppContext as _, Context, Div, DragMoveEvent, Empty, FontWeight, ObjectFit, RenderImage, Role, Stateful, StyledImage as _, div, img,
    prelude::*, px, relative, rgb,
};
use gpui_component::{Sizable as _, spinner::Spinner};
use talis_shared::{
    i18n::{tr, trf},
    log,
    theme::{self, Palette},
};

use crate::export;
use crate::settings::Settings;

/// Pictures along the timeline.
const FRAMES: usize = 7;
/// Width of each handle; they sit outside the selection, so they never cover each other.
const HANDLE: f32 = 12.0;
const TRACK: f32 = export::PREVIEW as f32 - 2.0 * HANDLE;

/// A handle being dragged: the one at the end, or at the start.
#[derive(Clone, Copy)]
struct Handle(bool);

/// The selection after a handle goes to `at`: whole seconds, at least one between them.
fn moved(from: f32, to: f32, length: f32, end: bool, at: f32) -> (f32, f32) {
    match end {
        true => (from, at.round().min(length).max(from + 1.0)),
        false => (at.round().min(to - 1.0).max(0.0), to),
    }
}

pub struct Trim {
    clip: PathBuf,
    length: f32,
    /// The handle moved last: its time shows, and the arrows move it.
    end: bool,
    strip: Vec<Arc<RenderImage>>,
    from: f32,
    to: f32,
    /// The moment whose picture is wanted, and the one shown.
    wanted: f32,
    shown: Option<f32>,
    picture: Option<Arc<RenderImage>>,
    loading: bool,
    saving: bool,
    failed: bool,
}

fn clock(seconds: f32) -> String {
    let s = seconds as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

fn picture(frame: Option<(u32, u32, Vec<u8>)>) -> Option<Arc<RenderImage>> {
    let (width, height, pixels) = frame?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(width, height, pixels)?)])))
}

impl Settings {
    pub fn start_trim(&mut self, clip: PathBuf, seconds: u64, cx: &mut Context<Self>) {
        let end = seconds.max(1) as f32;
        self.end_trim(cx);
        self.library.trim = Some(Trim { clip: clip.clone(), length: end, from: 0.0, to: end, end: false, strip: Vec::new(), wanted: 0.0, shown: None, picture: None, loading: false, saving: false, failed: false });
        self.look(cx);
        cx.spawn(async move |this, cx| {
            for i in 0..FRAMES {
                let from = clip.clone();
                let at = ((i as f32 + 0.5) * end / FRAMES as f32).floor();
                let found = cx.background_executor().spawn(async move { picture(export::frame(&from, f64::from(at))) }).await;
                // Closed, or another clip: the rest is not wanted.
                let kept = this.update(cx, |this, cx| {
                    let Some(trim) = this.library.trim.as_mut().filter(|t| t.clip == clip) else { return false };
                    trim.strip.extend(found);
                    cx.notify();
                    true
                });
                if !matches!(kept, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Back to the list. The pictures are also taken off the graphics card.
    pub fn end_trim(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(trim) = self.library.trim.take() else { return false };
        for image in trim.picture.into_iter().chain(trim.strip) {
            cx.drop_image(image, None);
        }
        cx.notify();
        true
    }

    fn move_handle(&mut self, end: bool, at: f32, cx: &mut Context<Self>) {
        let Some(trim) = &mut self.library.trim else { return };
        let (from, to) = moved(trim.from, trim.to, trim.length, end, at);
        if (from, to) == (trim.from, trim.to) {
            return;
        }
        (trim.from, trim.to, trim.end, trim.failed) = (from, to, end, false);
        // The handle that moved is the one to look at.
        trim.wanted = if end { (to - 0.1).max(0.0) } else { from };
        self.look(cx);
        cx.notify();
    }

    /// The arrows move the handle used last, one second.
    pub fn nudge_trim(&mut self, by: f32, cx: &mut Context<Self>) {
        let Some(trim) = &self.library.trim else { return };
        let (end, at) = (trim.end, if trim.end { trim.to } else { trim.from });
        self.move_handle(end, at + by, cx);
    }

    /// Reads the wanted picture, one at a time: while it comes, only the last request is remembered.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(trim) = &mut self.library.trim else { return };
        if trim.loading || trim.shown == Some(trim.wanted) {
            return;
        }
        trim.loading = true;
        let (clip, at) = (trim.clip.clone(), trim.wanted);
        cx.spawn(async move |this, cx| {
            let from = clip.clone();
            let picture = cx.background_executor().spawn(async move { export::frame(&from, f64::from(at)) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(trim) = this.library.trim.as_mut().filter(|t| t.clip == clip) else { return };
                (trim.loading, trim.shown) = (false, Some(at));
                if let Some(new) = self::picture(picture)
                    && let Some(old) = trim.picture.replace(new)
                {
                    cx.drop_image(old, None);
                }
                this.look(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut().filter(|t| !t.saving) else { return };
        (trim.saving, trim.failed) = (true, false);
        let (clip, from, to) = (trim.clip.clone(), trim.from, trim.to);
        let name = format!("{} ({})", clip.file_stem().unwrap_or_default().to_string_lossy(), tr("cut", "recorte"));
        cx.spawn(async move |this, cx| {
            let source = clip.clone();
            let made = cx.background_executor().spawn(async move { export::trim(&source, f64::from(from), f64::from(to), &name) }).await;
            let _ = this.update(cx, |this, cx| {
                match made {
                    Ok(_) => {
                        this.end_trim(cx);
                        this.refresh(cx);
                    }
                    Err(e) => {
                        log::note("ERROR", &format!("cutting failed: {:#010x}", e.code().0));
                        if let Some(trim) = &mut this.library.trim {
                            (trim.saving, trim.failed) = (false, true);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn handle(&self, trim: &Trim, end: bool, p: &Palette) -> Stateful<Div> {
        let at = if end { trim.to } else { trim.from } / trim.length;
        div()
            .id(("handle", usize::from(end)))
            .role(Role::Slider)
            .aria_label(if end { tr("End of the cut", "Final del recorte") } else { tr("Start of the cut", "Inicio del recorte") })
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(at))
            .w(px(HANDLE))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.accent))
            .map(|d| if end { d.rounded_r(px(6.0)) } else { d.ml(px(-HANDLE)).rounded_l(px(6.0)) })
            .child(div().w(px(2.0)).h(px(16.0)).rounded(px(1.0)).bg(rgb(p.on_accent)))
            .cursor_pointer()
            .on_drag(Handle(end), |_, _, _, cx| cx.new(|_| Empty))
    }

    /// The pictures of the clip with the part that stays framed, and a handle at each side.
    fn timeline(&self, trim: &Trim, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (from, to) = (trim.from / trim.length, trim.to / trim.length);
        let shade = || div().absolute().top_0().bottom_0().bg(gpui::black().opacity(0.65));
        let edge = || div().absolute().left(relative(from)).w(relative(to - from)).h(px(3.0)).bg(rgb(p.accent));
        let at = if trim.end { trim.to } else { trim.from };
        let bubble = div().absolute().top(px(-26.0)).left(relative(at / trim.length)).ml(px(-22.0)).w(px(44.0)).flex().justify_center().child(
            div().px(px(6.0)).py(px(2.0)).rounded(px(5.0)).bg(rgb(p.accent)).text_color(rgb(p.on_accent)).text_size(px(12.0)).child(clock(at)),
        );
        let strip = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right_0()
            .flex()
            .overflow_hidden()
            .bg(rgb(p.track))
            .children(trim.strip.iter().map(|frame| img(frame.clone()).flex_none().w(px(TRACK / FRAMES as f32)).h_full().object_fit(ObjectFit::Cover)));
        div()
            .id("timeline")
            .relative()
            .flex_none()
            .w(px(TRACK))
            .h(px(52.0))
            .mt(px(18.0))
            .child(strip)
            .child(shade().left_0().w(relative(from)))
            .child(shade().left(relative(to)).right_0())
            .child(edge().top_0())
            .child(edge().bottom_0())
            .child(self.handle(trim, false, p))
            .child(self.handle(trim, true, p))
            .child(bubble)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Handle>, _, cx| {
                let Handle(end) = *event.drag(cx);
                let Some(length) = this.library.trim.as_ref().map(|t| t.length) else { return };
                // The pointer holds the middle of the handle, which is beside the edge it sets.
                let off = if end { -HANDLE / 2.0 } else { HANDLE / 2.0 };
                let x = f32::from(event.event.position.x - event.bounds.origin.x) + off;
                this.move_handle(end, x / f32::from(event.bounds.size.width) * length, cx);
            }))
            .into_any_element()
    }

    pub fn trim_page(&self, trim: &Trim, p: &Palette, cx: &mut Context<Self>) -> Div {
        let preview = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(export::PREVIEW as f32))
            .h(px(export::PREVIEW as f32 * 9.0 / 16.0))
            .overflow_hidden()
            .rounded(px(theme::round(10.0)))
            .bg(rgb(p.track))
            .map(|d| match &trim.picture {
                Some(picture) => d.child(img(picture.clone()).size_full().object_fit(ObjectFit::Contain)),
                None => d.child(Spinner::new().with_size(px(28.0)).color(rgb(p.accent_text).into())),
            });
        let length = clock(trim.to - trim.from);
        let range = trf!("From {} to {}, {length}", "De {} a {}, {length}", clock(trim.from), clock(trim.to));
        let save = if trim.saving { tr("Saving…", "Guardando…") } else { tr("Save the cut", "Guardar el recorte") };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(14.0))
            .px(px(20.0))
            .pb(px(20.0))
            .child(preview)
            .child(self.timeline(trim, p, cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(range))
            .child(div().text_size(px(12.0)).text_color(rgb(if trim.failed { p.danger } else { p.dim })).child(match trim.failed {
                true => tr("Could not cut this clip.", "No se pudo recortar este clip."),
                false => tr("A copy is saved; the clip stays as it is.", "Se guarda una copia; el clip queda como está."),
            }))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(self.button("cancel-trim", tr("Cancel", "Cancelar").into(), p).on_click(cx.listener(|this, _, _, cx| {
                        this.end_trim(cx);
                    })))
                    .child(self.button("save-trim", save.into(), p).on_click(cx.listener(|this, _, _, cx| this.cut(cx)))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handles_never_cross_or_leave_the_clip() {
        assert_eq!(moved(0.0, 30.0, 30.0, false, 6.4), (6.0, 30.0));
        assert_eq!(moved(0.0, 20.0, 30.0, false, 25.0), (19.0, 20.0));
        assert_eq!(moved(6.0, 20.0, 30.0, true, 2.0), (6.0, 7.0));
        assert_eq!(moved(6.0, 20.0, 30.0, true, 99.0), (6.0, 30.0));
        assert_eq!(moved(6.0, 20.0, 30.0, false, -5.0), (0.0, 20.0));
    }
}
