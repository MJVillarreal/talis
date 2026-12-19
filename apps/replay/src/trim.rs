//! Editing a clip: it plays, two handles on a strip of its pictures cut it, and its sources of sound can be left out.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, AppContext as _, Bounds, Context, DispatchPhase, Div, DragMoveEvent, Empty, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, RenderImage,
    Role, Stateful, StyledImage as _, Window, canvas, div, img, prelude::*, px, relative, rgb,
};
use gpui_component::{Sizable as _, spinner::Spinner, tooltip::Tooltip};
use talis_shared::{
    controls,
    i18n::{tr, trf},
    log,
    modal::pill,
    theme::{self, Lucide, Palette, lucide},
};

use crate::{export, save};
use crate::player::Player;
use crate::settings::Settings;

/// Pictures along the timeline.
const FRAMES: usize = 12;
/// The width of what is beside the video.
const PANEL: f32 = 260.0;
const GAP: f32 = 20.0;
/// Width of each handle; they sit outside the selection, so they never cover each other.
const HANDLE: f32 = 12.0;

/// The size of the video in a window of `width` by `height`: all the room the rest leaves, 16 by 9.
fn video_size(width: f32, height: f32) -> (f32, f32) {
    // Beside it the panel; above and below, the top of the window, the player bar and the timeline.
    let across = (width - PANEL - GAP - 40.0).min((height - 210.0) * 16.0 / 9.0).max(320.0).floor();
    (across, (across * 9.0 / 16.0).floor())
}

/// Removes the sounds mixed to be heard before saving, also the ones a closed window left behind.
fn forget_previews() {
    for file in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        if file.file_name().to_string_lossy().starts_with(PREVIEW_NAME) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

const PREVIEW_NAME: &str = "talis-replay-preview-";

fn open(clip: &Path) -> Option<Player> {
    Player::open(clip).inspect_err(|e| log::note("ERROR", &format!("playing failed: {:#010x}", e.code().0))).ok()
}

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

/// The selection itself being dragged, to take it elsewhere as long as it is.
struct Body;

/// The selection slid to start at `at`, without changing how long it is or leaving the clip.
fn slid(from: f32, to: f32, length: f32, at: f32) -> (f32, f32) {
    let from_now = at.round().min(length - (to - from)).max(0.0);
    (from_now, from_now + (to - from))
}

struct Next {
    player: Player,
    /// The copy the one being left is on.
    old: Option<PathBuf>,
    resume: bool,
    since: Instant,
}

pub struct Trim {
    clip: PathBuf,
    length: f32,
    /// The handle moved last: its time shows, and the arrows move it.
    end: bool,
    strip: Vec<Arc<RenderImage>>,
    from: f32,
    to: f32,
    /// How far from its start the selection was taken hold of.
    grab: f32,
    /// None if Windows could not play it.
    player: Option<Player>,
    /// While the position bar is held: whether it was playing, to go on when let go.
    held: Option<bool>,
    /// The volume bar is being held.
    turning: bool,
    /// The sources of sound kept apart in the clip, which of them stay, and which the player has.
    sources: Vec<String>,
    keep: Vec<bool>,
    heard: Vec<bool>,
    /// The copy with only those sources, while the player is on it.
    mixed: Option<PathBuf>,
    mixing: bool,
    /// The player taking over, while it gets to where the other one is.
    next: Option<Next>,
    /// The room for the picture, in real pixels.
    room: (u32, u32),
    picture: Option<Arc<RenderImage>>,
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
    pub fn start_trim(&mut self, clip: PathBuf, seconds: u64, sources: Vec<String>, cx: &mut Context<Self>) {
        let end = seconds.max(1) as f32;
        self.end_trim(cx);
        forget_previews();
        let keep = vec![true; sources.len()];
        self.library.trim = Some(Trim { clip: clip.clone(), length: end, from: 0.0, to: end, grab: 0.0, end: false, strip: Vec::new(), player: open(&clip).map(|mut player| {
            if let Some(volume) = self.library.volume {
                player.set_volume(volume);
            }
            player
        }), sources, heard: keep.clone(), keep, mixed: None, mixing: false, next: None, room: (0, 0), held: None, turning: false, picture: None, saving: false, failed: false });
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
        drop((trim.player, trim.next));
        forget_previews();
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
        self.seek(if end { (to - 0.1).max(0.0) } else { from }, cx);
        cx.notify();
    }

    fn slide(&mut self, at: f32, cx: &mut Context<Self>) {
        let Some(trim) = &mut self.library.trim else { return };
        let (from, to) = slid(trim.from, trim.to, trim.length, at);
        if (from, to) == (trim.from, trim.to) {
            return;
        }
        (trim.from, trim.to, trim.end, trim.failed) = (from, to, false, false);
        self.seek(from, cx);
    }

    /// The arrows move the handle used last, one second.
    pub fn nudge_trim(&mut self, by: f32, cx: &mut Context<Self>) {
        let Some(trim) = &self.library.trim else { return };
        let (end, at) = (trim.end, if trim.end { trim.to } else { trim.from });
        self.move_handle(end, at + by, cx);
    }

    /// Leaves a source out, or brings it back.
    fn flip_source(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(keep) = self.library.trim.as_mut().and_then(|t| t.keep.get_mut(index)) else { return };
        *keep = !*keep;
        self.hear(cx);
        cx.notify();
    }

    /// Gets the player to sound as what would be saved: a copy with those sources, made if not all of them stay.
    fn hear(&mut self, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut().filter(|t| !t.mixing && t.keep != t.heard) else { return };
        if trim.keep.iter().all(|&k| k) {
            let keep = trim.keep.clone();
            trim.mixing = true;
            return self.change_player(None, keep, cx);
        }
        trim.mixing = true;
        static COPIES: AtomicU32 = AtomicU32::new(0);
        let to = std::env::temp_dir().join(format!("{PREVIEW_NAME}{}-{}.mp4", std::process::id(), COPIES.fetch_add(1, Ordering::Relaxed)));
        let (clip, keep) = (trim.clip.clone(), trim.keep.clone());
        cx.spawn(async move |this, cx| {
            let (from, out, kept) = (clip.clone(), to.clone(), keep.clone());
            let made = cx.background_executor().spawn(async move { export::remix(&from, &kept, &out) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(trim) = this.library.trim.as_mut().filter(|t| t.clip == clip) else { return };
                match made {
                    Ok(()) => this.change_player(Some(to), keep, cx),
                    Err(e) => {
                        trim.mixing = false;
                        log::note("ERROR", &format!("changing the sound failed: {:#010x}", e.code().0));
                        (trim.keep, trim.failed) = (trim.heard.clone(), true);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Gets another file ready at the same moment. The one playing stays on screen until it is.
    fn change_player(&mut self, mixed: Option<PathBuf>, keep: Vec<bool>, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut() else { return };
        let old = std::mem::replace(&mut trim.mixed, mixed);
        trim.heard = keep;
        let (mut at, mut resume, mut muted, mut volume) = (0.0, false, false, 1.0);
        if let Some(player) = &mut trim.player {
            (at, resume, muted, volume) = (player.at(), player.playing(), player.muted(), player.volume());
            player.pause();
        }
        match open(trim.mixed.as_deref().unwrap_or(&trim.clip)) {
            Some(mut player) => {
                player.set_volume(volume);
                if muted {
                    player.mute();
                }
                player.seek(at);
                trim.next = Some(Next { player, old, resume, since: Instant::now() });
            }
            None => (trim.mixing, trim.failed) = (false, true),
        }
        cx.notify();
    }

    /// Lets the new player take over once it has its picture.
    fn take_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut() else { return };
        let Some(next) = &mut trim.next else { return };
        let new = picture(next.player.frame(trim.room));
        if new.is_none() && !next.player.failed() && next.since.elapsed() < Duration::from_secs(3) {
            return window.request_animation_frame();
        }
        let Some(Next { mut player, old, resume, .. }) = trim.next.take() else { return };
        if resume {
            player.play();
        }
        trim.player = Some(player);
        if let Some(old) = old {
            let _ = std::fs::remove_file(old);
        }
        if let Some(new) = new
            && let Some(old) = trim.picture.replace(new)
        {
            cx.drop_image(old, Some(window));
        }
        trim.mixing = false;
        // Changed again while this one was being made.
        self.hear(cx);
        cx.notify();
    }

    /// Stops and shows the moment `at`.
    fn seek(&mut self, at: f32, cx: &mut Context<Self>) {
        if let Some(trim) = self.library.trim.as_mut() {
            if let Some(player) = &mut trim.player {
                player.pause();
                player.seek(at);
            }
            if let Some(next) = &mut trim.next {
                next.player.seek(at);
                next.resume = false;
            }
        }
        cx.notify();
    }

    /// Plays or pauses what would be saved: from the start of the cut when it is outside of it or at its end.
    pub fn play_trim(&mut self, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut() else { return };
        // While another takes over, it is that one that is asked.
        if let Some(next) = &mut trim.next {
            next.resume = !next.resume;
            return cx.notify();
        }
        let Some(player) = &mut trim.player else { return };
        if player.playing() {
            player.pause();
        } else {
            if player.at() < trim.from || player.at() >= trim.to - 0.1 {
                player.seek(trim.from);
            }
            player.play();
        }
        cx.notify();
    }

    /// Takes the picture due and stops at the end of the cut; asks for the next frame while there is something to show.
    pub fn watch_trim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = self.settings;
        let viewport = window.viewport_size();
        let (across, down) = video_size(f32::from(viewport.width), f32::from(viewport.height));
        let scale = window.scale_factor();
        let Some(trim) = self.library.trim.as_mut() else { return };
        trim.room = ((across * scale) as u32, (down * scale) as u32);
        self.take_over(window, cx);
        let Some(trim) = self.library.trim.as_mut() else { return };
        let Some(player) = &mut trim.player else { return };
        if player.playing() && (hidden || player.at() >= trim.to) {
            player.pause();
        }
        if let Some(new) = picture(player.frame(trim.room))
            && let Some(old) = trim.picture.replace(new)
        {
            cx.drop_image(old, Some(window));
        }
        if !hidden && (player.playing() || player.waiting) {
            window.request_animation_frame();
        }
    }

    /// The player bar of Talis Files: play, the time, the position in the whole clip, its length and the sound,
    /// here with how loud.
    fn controls(&self, trim: &Trim, width: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (at, playing, muted, volume) = trim.player.as_ref().map_or((0.0, false, false, 1.0), |player| (player.at(), player.playing(), player.muted(), player.volume()));
        let hover = p.hover;
        let round = |id: &'static str, icon: Lucide, tip: &'static str| {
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
        };
        let play = round("play-cut", if playing { Lucide::Pause } else { Lucide::Play }, tr("Play or pause", "Reproducir o pausar"))
            .on_click(cx.listener(|this, _, _, cx| this.play_trim(cx)));
        let loud = if muted { 0.0 } else { volume };
        let icon = match loud {
            0.0 => Lucide::VolumeX,
            ..0.5 => Lucide::Volume1,
            _ => Lucide::Volume2,
        };
        let sound = round("mute-cut", icon, tr("Mute", "Silenciar")).on_click(cx.listener(|this, _, _, cx| {
            if let Some(player) = this.library.trim.as_mut().and_then(|t| t.player.as_mut()) {
                player.mute();
                cx.notify();
            }
        }));
        let time = |seconds: f32| div().flex_none().w(px(60.0)).text_center().text_size(px(12.5)).text_color(rgb(p.dim)).child(clock(seconds));
        let position = self
            .slider("position", tr("Position", "Posición"), at / trim.length, Self::hold, Self::let_go, p, cx)
            .flex_1();
        let level = self.slider("volume", tr("Volume", "Volumen"), loud, Self::turn, Self::stop_turning, p, cx).flex_none().w(px(80.0));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.0))
            .w(px(width))
            .child(play)
            .child(time(at))
            .child(position)
            .child(time(trim.length))
            .child(div().flex().flex_none().items_center().gap(px(8.0)).pr(px(6.0)).child(sound).child(level))
    }

    /// A bar with a knob at `share` of it. `set` gets where it is pressed or dragged to, and `release` the end of that.
    #[allow(clippy::too_many_arguments)]
    fn slider(
        &self,
        id: &'static str,
        label: &'static str,
        share: f32,
        set: fn(&mut Self, f32, &mut Context<Self>),
        release: fn(&mut Self, &mut Context<Self>),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const KNOB: f32 = 14.0;
        let share = share.clamp(0.0, 1.0);
        let line = |color: u32| div().absolute().top(px(9.5)).left_0().h(px(5.0)).rounded(px(theme::round(2.5))).bg(rgb(color));
        // The press, the move and the release are of the window: the bar is held also with the pointer off it.
        let holder = cx.entity().downgrade();
        let press = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, _, window, _| {
                let to = move |x: Pixels| (f32::from(x - bounds.origin.x) / f32::from(bounds.size.width)).clamp(0.0, 1.0);
                let down = holder.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && bounds.contains(&event.position) {
                        let _ = down.update(cx, |this, cx| set(this, to(event.position.x), cx));
                    }
                });
                let drag = holder.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.dragging() {
                        let _ = drag.update(cx, |this, cx| {
                            let held = this.library.trim.as_ref().is_some_and(|t| if id == "volume" { t.turning } else { t.held.is_some() });
                            if held {
                                set(this, to(event.position.x), cx);
                            }
                        });
                    }
                });
                let up = holder.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = up.update(cx, release);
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

    fn hold(&mut self, share: f32, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut() else { return };
        trim.held.get_or_insert(trim.player.as_ref().is_some_and(Player::playing));
        let at = share * trim.length;
        self.seek(at, cx);
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if self.library.trim.as_mut().and_then(|t| t.held.take()) == Some(true) {
            self.play_trim(cx);
        }
    }

    fn turn(&mut self, share: f32, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut() else { return };
        trim.turning = true;
        if let Some(player) = &mut trim.player {
            player.set_volume(share);
            // Kept for the next clip edited.
            self.library.volume = Some(share);
            cx.notify();
        }
    }

    fn stop_turning(&mut self, _: &mut Context<Self>) {
        if let Some(trim) = &mut self.library.trim {
            trim.turning = false;
        }
    }

    /// Saves a copy with the cut and the sources chosen.
    fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(trim) = self.library.trim.as_mut().filter(|t| !t.saving && !t.mixing && t.changed()) else { return };
        let Some(folder) = trim.clip.parent() else { return };
        let name = format!("{} ({})", trim.clip.file_stem().unwrap_or_default().to_string_lossy(), tr("edited", "editado"));
        let to = save::free_name(folder, &name);
        (trim.saving, trim.failed) = (true, false);
        let source = trim.mixed.clone().unwrap_or_else(|| trim.clip.clone());
        // Up to the end means all of it, also the fraction of a second the whole seconds leave out.
        let (from, until) = (f64::from(trim.from), if trim.to >= trim.length { 1e7 } else { f64::from(trim.to) });
        cx.spawn(async move |this, cx| {
            let made = cx.background_executor().spawn(async move { export::trim(&source, from, until, &to) }).await;
            let _ = this.update(cx, |this, cx| {
                match made {
                    Ok(()) => {
                        this.end_trim(cx);
                        this.refresh(cx);
                    }
                    Err(e) => {
                        log::note("ERROR", &format!("saving the edit failed: {:#010x}", e.code().0));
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
    fn timeline(&self, trim: &Trim, width: f32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let track = width - 2.0 * HANDLE;
        let (from, to) = (trim.from / trim.length, trim.to / trim.length);
        let shade = || div().absolute().top_0().bottom_0().bg(gpui::black().opacity(0.65));
        let edge = || div().absolute().left(relative(from)).w(relative(to - from)).h(px(3.0)).bg(rgb(p.accent));
        let at = if trim.end { trim.to } else { trim.from };
        // Where the player is.
        let now = trim.player.as_ref().map(|player| div().absolute().top_0().bottom_0().left(relative((player.at() / trim.length).clamp(0.0, 1.0))).ml(px(-1.0)).w(px(2.0)).bg(gpui::white()));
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
            .children(trim.strip.iter().map(|frame| img(frame.clone()).flex_none().w(px(track / FRAMES as f32)).h_full().object_fit(ObjectFit::Cover)));
        let holder = cx.entity().downgrade();
        let body = div()
            .id("selection")
            .role(Role::Slider)
            .aria_label(tr("Move the cut", "Mover el recorte"))
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(from))
            .w(relative(to - from))
            .cursor_pointer()
            .on_drag(Body, move |_, offset, _, cx| {
                let _ = holder.update(cx, |this, _| {
                    if let Some(trim) = &mut this.library.trim {
                        trim.grab = f32::from(offset.x);
                    }
                });
                cx.new(|_| Empty)
            });
        div()
            .id("timeline")
            .relative()
            .flex_none()
            .w(px(track))
            .h(px(52.0))
            .mt(px(18.0))
            .child(strip)
            .child(shade().left_0().w(relative(from)))
            .child(shade().left(relative(to)).right_0())
            .child(edge().top_0())
            .child(edge().bottom_0())
            .child(body)
            .child(self.handle(trim, false, p))
            .child(self.handle(trim, true, p))
            .children(now)
            .child(bubble)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Handle>, _, cx| {
                let Handle(end) = *event.drag(cx);
                let Some(length) = this.library.trim.as_ref().map(|t| t.length) else { return };
                // The pointer holds the middle of the handle, which is beside the edge it sets.
                let off = if end { -HANDLE / 2.0 } else { HANDLE / 2.0 };
                let x = f32::from(event.event.position.x - event.bounds.origin.x) + off;
                this.move_handle(end, x / f32::from(event.bounds.size.width) * length, cx);
            }))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Body>, _, cx| {
                let Some((length, grab)) = this.library.trim.as_ref().map(|t| (t.length, t.grab)) else { return };
                let x = f32::from(event.event.position.x - event.bounds.origin.x) - grab;
                this.slide(x / f32::from(event.bounds.size.width) * length, cx);
            }))
            .into_any_element()
    }

    /// A source of sound: what it is and whether it stays.
    fn source(&self, index: usize, name: &str, on: bool, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (icon, label) = match name {
            "voice" => (Lucide::Headphones, "Discord"),
            "mic" => (Lucide::Mic, tr("Microphone", "Micrófono")),
            _ => (Lucide::Volume2, tr("PC sound", "Sonido de la PC")),
        };
        let toggle = controls::toggle(("track", index), on, label, p, window, cx).on_click(cx.listener(move |this, _, _, cx| this.flip_source(index, cx)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .h(px(36.0))
            .child(lucide(icon, 16.0).flex_none().text_color(rgb(if on { p.accent_text } else { p.dim })))
            .child(div().flex_1().min_w_0().child(label))
            .child(toggle)
    }

    /// Beside the video: its sound, what is left of it, and saving.
    fn panel(&self, trim: &Trim, height: f32, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let dim = |text: String| div().text_size(px(12.0)).text_color(rgb(p.dim)).child(text);
        let sources: Vec<Div> = trim.sources.iter().zip(&trim.keep).enumerate().map(|(i, (name, &on))| self.source(i, name, on, p, window, cx)).collect();
        let name = trim.clip.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let save = match (trim.saving, trim.mixing) {
            (true, _) => tr("Saving…", "Guardando…"),
            (_, true) => tr("Preparing the sound…", "Preparando el sonido…"),
            _ => tr("Save copy", "Guardar copia"),
        };
        let ready = !trim.saving && !trim.mixing && trim.changed();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.0))
            .w(px(PANEL))
            .h(px(height))
            .p(px(16.0))
            .rounded(px(theme::round(12.0)))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
            .when(!sources.is_empty(), |d| d.child(div().pt(px(8.0)).child(dim(tr("Sound", "Sonido").to_owned()))).children(sources))
            .child(div().pt(px(8.0)).child(dim(tr("Cut", "Recorte").to_owned())))
            .child(div().child(trf!("From {} to {}", "De {} a {}", clock(trim.from), clock(trim.to))))
            .child(dim(trf!("Lasts {}", "Dura {}", clock(trim.to - trim.from))))
            .child(div().flex_1())
            .child(div().text_size(px(12.0)).text_color(rgb(if trim.failed { p.danger } else { p.dim })).child(match trim.failed {
                true => tr("Could not edit this clip.", "No se pudo editar este clip."),
                false => tr("A copy is saved; the clip stays as it is.", "Se guarda una copia; el clip queda como está."),
            }))
            .child(
                pill("save-edit", save, if ready { p.accent } else { p.field }, if ready { p.on_accent } else { p.dim })
                    .flex_none()
                    .justify_center()
                    .when(ready, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.save_edit(cx)))),
            )
            .child(pill("cancel-edit", tr("Cancel", "Cancelar"), p.field, p.text).flex_none().justify_center().cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                this.end_trim(cx);
            })))
    }

    pub fn trim_page(&self, trim: &Trim, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let viewport = window.viewport_size();
        let (width, height) = video_size(f32::from(viewport.width), f32::from(viewport.height));
        let preview = div()
            .id("preview")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.play_trim(cx)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .rounded(px(theme::round(10.0)))
            .bg(rgb(p.track))
            .map(|d| match &trim.picture {
                Some(picture) => d.child(img(picture.clone()).size_full().object_fit(ObjectFit::Contain)),
                None if trim.player.as_ref().is_none_or(Player::failed) => d.child(lucide(Lucide::Film, 28.0).text_color(rgb(p.dim))),
                None => d.child(Spinner::new().with_size(px(28.0)).color(rgb(p.accent_text).into())),
            });
        let video = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .child(preview)
            .child(self.controls(trim, width, p, cx))
            .child(self.timeline(trim, width, p, cx));
        // As tall as the video, its bar and the timeline together.
        let panel = self.panel(trim, height + 130.0, p, window, cx);
        div().flex().flex_1().min_h_0().items_center().justify_center().gap(px(GAP)).px(px(20.0)).pb(px(20.0)).child(video).child(panel)
    }
}

impl Trim {
    /// Whether the copy would differ from the clip.
    fn changed(&self) -> bool {
        self.from > 0.0 || self.to < self.length || self.keep.contains(&false)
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

    #[test]
    fn the_selection_slides_as_long_as_it_is_and_stays_inside() {
        assert_eq!(slid(6.0, 10.0, 30.0, 12.4), (12.0, 16.0));
        assert_eq!(slid(6.0, 10.0, 30.0, 99.0), (26.0, 30.0));
        assert_eq!(slid(6.0, 10.0, 30.0, -3.0), (0.0, 4.0));
    }
}
