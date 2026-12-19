//! The settings window: its own process, so closing it gives all its memory back.
//! Every change is saved and applied at once.

use std::os::windows::process::CommandExt as _;

use gpui::{Focusable as _, 
    App, Bounds, Context, Div, FocusHandle, FontWeight, KeyDownEvent, PathPromptOptions, Role, SharedString, Stateful,
    Entity, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions, div, prelude::*, px, rgb, size,
};
use talis_shared::{
    controls,
    i18n::{tr, trf},
    install::{run_registry, words},
    theme::{self, Lucide, Palette, lucide},
    update,
};
use windows::Win32::{
    System::{ProcessStatus::*, SystemInformation::*, Threading::*},
    UI::WindowsAndMessaging::*,
};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::core::HSTRING;

use gpui_component::{
    Root,
    input::{InputEvent, InputState},
};

use crate::audio;
use crate::config::{self, Config};
use crate::engine;
use crate::library::{self, Library};

pub const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const AUTOSTART: &str = "TalisReplay";

pub const TITLE: &str = "Talis Replay";
/// The window width from which the settings go in two columns.
const WIDE: f32 = 1040.0;

pub fn autostarts() -> bool {
    std::process::Command::new("reg.exe").args(["query", RUN, "/v", AUTOSTART]).creation_flags(0x0800_0000).output().is_ok_and(|out| out.status.success())
}

fn set_autostart(on: bool) -> std::io::Result<()> {
    if !on {
        return run_registry(vec![words(&["delete", RUN, "/v", AUTOSTART, "/f"])], true);
    }
    let command = format!("\"{}\"", std::env::current_exe()?.display());
    run_registry(vec![words(&["add", RUN, "/v", AUTOSTART, "/d", &command, "/f"])], false)
}

/// MB the recording program is using right now.
fn using_now() -> Option<f64> {
    unsafe {
        let window = FindWindowW(crate::CLASS, None).ok()?;
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let done = GetProcessMemoryInfo(process, &mut m as *mut _ as *mut _, size_of_val(&m) as u32);
        let _ = windows::Win32::Foundation::CloseHandle(process);
        done.ok().map(|()| m.PrivateUsage as f64 / 1e6)
    }
}

fn recording_state() -> Option<isize> {
    unsafe {
        let window = FindWindowW(crate::CLASS, None).ok()?;
        let mut state = 0;
        let sent = SendMessageTimeoutW(window, crate::WM_STATE, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut state));
        (sent.0 != 0).then_some(state as isize)
    }
}

/// Posted, not sent: the other program makes calls of its own to answer.
pub fn tell_recorder(message: u32, wparam: i32) {
    unsafe {
        if let Ok(window) = FindWindowW(crate::CLASS, None) {
            let _ = PostMessageW(Some(window), message, WPARAM(wparam as usize), LPARAM(0));
        }
    }
}

fn installed_mb() -> f64 {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut status);
    }
    status.ullTotalPhys as f64 / 1e6
}

#[derive(Clone, Copy, PartialEq)]
enum Shortcut {
    Save,
    Second,
    Record,
}

impl Shortcut {
    fn of(self, c: &mut Config) -> &mut String {
        match self {
            Shortcut::Save => &mut c.shortcut,
            Shortcut::Second => &mut c.shortcut2,
            Shortcut::Record => &mut c.record_shortcut,
        }
    }
}

pub struct Settings {
    pub config: Config,
    pub library: Library,
    pub search: Entity<InputState>,
    pub dark: bool,
    /// The settings are showing, not the clips.
    pub(crate) settings: bool,
    autostart: bool,
    /// Which shortcut is waiting for its new keys.
    capturing: Option<Shortcut>,
    /// The recording program could not take the shortcut.
    taken: bool,
    now: Option<f64>,
    /// What the recording program is doing; nothing if it is not running.
    pub recording: Option<isize>,
    /// A version newer than this one, waiting to be installed.
    newer: Option<String>,
    pub focus: FocusHandle,
}

impl Settings {
    /// Lists the clips again and reads, one by one, what is still missing of them.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        // The card on its way out stays on the list until it is gone.
        if self.library.leaving.is_some() {
            return;
        }
        let clips = crate::clips_folder().map(|f| library::scan(&f)).unwrap_or_default();
        if clips != self.library.clips {
            // A clip still being written is read again once it changes.
            let old = std::mem::replace(&mut self.library.clips, clips);
            // What was not there a second ago comes in with a movement; the first listing just shows.
            let new: Vec<_> = self.library.clips.iter().filter(|c| !old.iter().any(|o| o.path == c.path)).map(|c| c.path.clone()).collect();
            if !old.is_empty() && !new.is_empty() {
                self.library.arriving = Some((new, std::time::Instant::now()));
            }
            for c in &old {
                if !self.library.clips.contains(c) {
                    self.library.info.remove(&c.path);
                }
            }
            cx.notify();
        }
        if self.library.loading {
            return;
        }
        let missing: Vec<_> = self.library.clips.iter().filter(|c| !c.writing && !self.library.info.contains_key(&c.path)).map(|c| c.path.clone()).collect();
        if missing.is_empty() {
            return;
        }
        self.library.loading = true;
        cx.spawn(async move |this, cx| {
            for path in missing {
                let wanted = path.clone();
                let info = cx.background_executor().spawn(async move { library::read(&wanted) }).await;
                let shown = this.update(cx, |this, cx| {
                    this.library.info.insert(path, info);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, _| this.library.loading = false);
        })
        .detach();
    }

    fn change(&mut self, cx: &mut Context<Self>, what: impl FnOnce(&mut Config)) {
        what(&mut self.config);
        config::save(&self.config);
        // The recording program answers whether it holds the shortcut.
        self.taken = unsafe { FindWindowW(crate::CLASS, None).is_ok_and(|w| SendMessageW(w, crate::WM_RELOAD, None, None).0 == 0) };
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke.key;
        // A question on screen takes the keys.
        if self.library.asking.is_some() {
            if key == "escape" || key == "enter" {
                self.answer(key == "enter", cx);
            }
            return;
        }
        // The keys of the grid; a text field being typed in keeps its own.
        let typing = self.library.renaming.is_some() || self.search.focus_handle(cx).is_focused(window);
        if !self.settings && self.library.trim.is_none() && !typing {
            match key.as_str() {
                "escape" if !self.library.picked.clips.is_empty() => {
                    self.library.picked.clear();
                    return cx.notify();
                }
                "a" if event.keystroke.modifiers.control => {
                    self.library.picked.all();
                    return cx.notify();
                }
                "delete" => return self.delete_picked(cx),
                _ => {}
            }
        }
        let Some(which) = self.capturing else {
            if key == "escape" && self.close_menu(cx) {
                return;
            }
            if key == "escape" {
                // While a name is typed or a clip is cut, it only leaves that.
                if self.library.renaming.take().is_some() || self.end_trim(cx) {
                    cx.notify();
                } else {
                    window.remove_window();
                }
            } else if key == "space" {
                self.play_trim(cx);
            } else if key == "left" || key == "right" {
                self.nudge_trim(if key == "left" { -1.0 } else { 1.0 }, cx);
            }
            return;
        };
        if key == "escape" {
            self.capturing = None;
            return cx.notify();
        }
        // The two extra ones can be off.
        if (key == "backspace" || key == "delete") && which != Shortcut::Save {
            self.capturing = None;
            return self.change(cx, |c| which.of(c).clear());
        }
        let m = &event.keystroke.modifiers;
        let mut text = String::new();
        for (on, name) in [(m.control, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+"), (m.platform, "Win+")] {
            if on {
                text.push_str(name);
            }
        }
        text.push_str(&key.to_ascii_uppercase());
        // A lone modifier or a key that cannot be a shortcut: keep waiting.
        if config::keys(&text).is_some() {
            self.capturing = None;
            self.change(cx, |c| *which.of(c) = text);
        }
    }

    fn shortcut_button(&self, id: &'static str, which: Shortcut, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut c = self.config.clone();
        let text = which.of(&mut c).clone();
        let text_is_empty = text.is_empty();
        let label: SharedString = match () {
            _ if self.capturing == Some(which) => tr("Press the keys…", "Esperando las teclas…").into(),
            _ if text.is_empty() => tr("Off", "Sin atajo").into(),
            _ => text.into(),
        };
        let button = self.button(id, label, p).on_click(cx.listener(move |this, _, window, cx| {
            this.capturing = Some(which);
            this.focus.clone().focus(window, cx);
            cx.notify();
        }));
        // The extra ones can be taken away, in sight.
        let clear = (which != Shortcut::Save && !text_is_empty).then(|| {
            let hover = rgb(p.hover);
            lucide(Lucide::X, 14.0)
                .id((id, 1usize))
                .role(Role::Button)
                .aria_label(tr("Turn this shortcut off", "Quitar este atajo"))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .rounded(px(theme::round(8.0)))
                .text_color(rgb(p.dim))
                .hover(move |s| s.bg(hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.capturing = None;
                    this.change(cx, |c| which.of(c).clear());
                }))
        });
        div().flex().items_center().gap(px(4.0)).child(button).children(clear)
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                if let Some(path) = paths.first() {
                    let path = path.display().to_string();
                    let _ = this.update(cx, |this, cx| this.change(cx, |c| c.folder = path));
                }
            }
        })
        .detach();
    }

    /// A row of options where one is on.
    #[allow(clippy::too_many_arguments)]
    fn choose(&self, id: &'static str, options: Vec<(SharedString, u32)>, current: u32, set: fn(&mut Config, u32), p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let active = options.iter().position(|o| o.1 == current).unwrap_or(0);
        let items = options
            .into_iter()
            .map(|(label, value)| {
                let on = value == current;
                div()
                    .id((id, value as usize))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(7.0))
                    .map(|d| match on {
                        true => d.text_color(rgb(p.on_accent)),
                        false => d.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(label)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.change(cx, |c| set(c, value))))
            })
            .collect();
        controls::segmented(id, items, active, p.accent, window, cx).rounded(px(9.0)).bg(rgb(p.field))
    }

    /// The first of `list` is the default, and its value is empty.
    #[allow(clippy::too_many_arguments)]
    fn picker(&self, id: &'static str, list: Vec<(String, String)>, chosen: String, set: fn(&mut Config, String), p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // A chosen one that is unplugged shows, and records, as the default.
        let picked = list.iter().position(|(id, _)| *id == chosen).unwrap_or(0);
        let (ids, names): (Vec<String>, Vec<SharedString>) = list.into_iter().map(|(id, name)| (id, name.into())).unzip();
        let view = cx.entity();
        controls::select(id, names, picked, 280.0, p, window, cx, move |i, _, cx| {
            let chosen = ids[i].clone();
            view.update(cx, |this, cx| this.change(cx, |c| set(c, chosen)));
        })
    }

    fn switch(&self, id: &'static str, on: bool, flip: fn(&mut Settings, &mut Context<Settings>), p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        controls::toggle(id, on, if on { tr("on", "sí") } else { tr("off", "no") }, p, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| flip(this, cx)))
    }

    pub fn button(&self, id: impl Into<gpui::ElementId>, label: SharedString, p: &Palette) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .px(px(12.0))
            .py(px(5.0))
            .rounded(px(8.0))
            .bg(rgb(p.field))
            .text_color(rgb(p.accent_text))
            .hover(|s| s.bg(rgb(p.hover)))
            .child(label)
            .cursor_pointer()
    }
}

fn row(icon: Lucide, label: &'static str, control: impl IntoElement, p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .h(px(36.0))
        .child(lucide(icon, 17.0).flex_none().text_color(rgb(p.accent_text)))
        .child(div().flex_1().min_w_0().child(label))
        .child(control)
}

/// A control that belongs to the option above it.
fn under(control: impl IntoElement) -> Div {
    div().flex().flex_none().justify_end().items_center().h(px(36.0)).child(control)
}

fn heading(text: &'static str, p: &Palette) -> Div {
    div().pt(px(10.0)).pb(px(2.0)).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.dim)).child(text)
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
        self.dark = dark;
        let p = theme::palette(dark);
        let c = self.config.clone();
        let tab = |id: &'static str, icon: Lucide, label: &'static str, settings: bool, cx: &mut Context<Self>| {
            let on = self.settings == settings;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(theme::round(8.0)))
                .map(|d| match on {
                    true => d.font_weight(FontWeight::SEMIBOLD),
                    false => d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
                })
                .child(lucide(icon, 15.0))
                .child(label)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings = settings;
                    this.capturing = None;
                    cx.notify();
                }))
        };
        let items = vec![tab("clips-tab", Lucide::Film, tr("Clips", "Clips"), false, cx), tab("settings-tab", Lucide::Settings, tr("Settings", "Ajustes"), true, cx)];
        // The margin goes around it: the highlight is placed from the edge of the row.
        let tabs = div().flex().pl(px(20.0)).child(controls::segmented("tabs", items, usize::from(self.settings), p.field, window, cx));

        let maximize = match window.is_maximized() {
            true => div().child(gpui::svg().data(theme::RESTORE).size(px(13.0)).text_color(rgb(p.text))),
            false => lucide(Lucide::Square, 13.0),
        };
        // The window buttons of Talis Files: rounded squares away from the edge.
        let caption = |id: &'static str, icon: Div, name: &'static str, area: WindowControlArea| {
            let close = area == WindowControlArea::Close;
            let fill = rgb(if close { p.danger_fill } else { p.hover });
            icon.id(id)
                .role(Role::Button)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .size(px(32.0))
                .rounded(px(theme::round(8.0)))
                .window_control_area(area)
                .hover(move |s| match close {
                    true => s.bg(fill).text_color(rgb(p.on_accent)),
                    false => s.bg(fill),
                })
                .cursor_pointer()
        };
        let top = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(44.0))
            .child(tabs)
            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
            // Only the program in the background can install it: without it there is no button.
            .when_some(self.newer.clone().filter(|_| self.recording.is_some()), |d, version| {
                d.child(
                    div()
                        .id("update")
                        .role(Role::Button)
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.0))
                        .h(px(30.0))
                        .px(px(12.0))
                        .mr(px(8.0))
                        .rounded(px(theme::round(8.0)))
                        .bg(rgb(p.accent))
                        .text_color(rgb(p.on_accent))
                        .hover(|s| s.opacity(0.85))
                        .cursor_pointer()
                        .child(lucide(Lucide::Download, 15.0))
                        .child(trf!("Update to {}", "Actualizar a {}", version))
                        .on_click(cx.listener(|_, _, _, _| tell_recorder(crate::WM_UPDATE, 0))),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.0))
                    .pr(px(8.0))
                    .child(caption("minimize", lucide(Lucide::Minus, 16.0), tr("Minimize", "Minimizar"), WindowControlArea::Min))
                    .child(caption("maximize", maximize, tr("Maximize or restore", "Maximizar o restaurar"), WindowControlArea::Max))
                    .child(caption("close", lucide(Lucide::X, 17.5), tr("Close", "Cerrar"), WindowControlArea::Close)),
            );

        let durations = config::DURATIONS.iter().map(|&s| (if s < 60 { format!("{s} s") } else { format!("{} min", s / 60) }.into(), s)).collect();
        let qualities = vec![(tr("Low", "Baja").into(), config::LOW), (tr("Medium", "Media").into(), config::MEDIUM), (tr("High", "Alta").into(), config::HIGH)];
        let sizes = vec![(tr("Screen", "Pantalla").into(), 0), ("1080p".into(), 1080), ("720p".into(), 720)];
        let rates = vec![("30".into(), 30), ("60".into(), 60)];
        let mut microphones = audio::microphones();
        microphones.insert(0, (String::new(), tr("Default", "Por defecto").to_owned()));
        let found = engine::screens();
        let mut screens: Vec<(String, String)> = vec![(String::new(), tr("Main", "Principal").to_owned())];
        screens.extend(found.iter().map(|s| s.name.clone()).zip(engine::labels(&found)));
        let encodings = vec![(tr("Fast", "Rápida").into(), 0), (tr("Quality", "Calidad").into(), 1)];
        let volumes = [50, 100, 150, 200].map(|v| (format!("{v}%").into(), v)).to_vec();
        let limits = [10, 50, 500].map(|v| (format!("{v} MB").into(), v)).to_vec();
        let corners = vec![("↖".into(), 0), ("↗".into(), 1), ("↙".into(), 2), ("↘".into(), 3)];

        let lengths: Vec<(SharedString, u32)> = config::DURATIONS.iter().map(|&s| (if s < 60 { format!("{s} s") } else { format!("{} min", s / 60) }.into(), s)).collect();
        let caps: Vec<(SharedString, u32)> = config::LIMITS.iter().map(|&g| (if g == 0 { tr("None", "Sin límite").into() } else { format!("{g} GB").into() }, g)).collect();
        let shortcut = self.shortcut_button("shortcut", Shortcut::Save, &p, cx);
        let second = self.shortcut_button("shortcut2", Shortcut::Second, &p, cx);
        let recording = self.shortcut_button("record-shortcut", Shortcut::Record, &p, cx);
        let hint = |text: &'static str| div().flex_none().pl(px(27.0)).pb(px(4.0)).text_size(px(12.0)).text_color(rgb(p.dim)).child(text);
        let folder: SharedString = if c.folder.is_empty() { tr("Videos\\Talis Clips", "Videos\\Talis Clips").into() } else { c.folder.clone().into() };
        let folder = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().max_w(px(220.0)).truncate().text_color(rgb(p.dim)).child(folder))
            .child(self.button("folder", tr("Change", "Cambiar").into(), &p).on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))));

        let screen = unsafe { (GetSystemMetrics(SM_CXSCREEN) as u32, GetSystemMetrics(SM_CYSCREEN) as u32) };
        let screen = engine::screens().into_iter().find(|s| s.name == c.monitor).map_or(screen, |s| (s.width, s.height));
        let (width, height) = c.size(screen.0, screen.1);
        let memory = c.memory_mb(width, height);
        // What keeping the second shortcut's length costs over the first one's.
        let extra = memory - Config { shortcut2: String::new(), ..c.clone() }.memory_mb(width, height);
        let wide = f32::from(window.viewport_size().width) >= WIDE;
        let column = || div().flex().flex_col().flex_1().min_w_0().max_w(px(560.0)).px(px(20.0)).gap(px(2.0));
        let first = column()
            .child(heading(tr("Video", "Video"), &p))
            .when(found.len() > 1, |d| d.child(row(Lucide::Monitor, tr("Screen to record", "Pantalla a grabar"), self.picker("screen", screens, c.monitor.clone(), |c, v| c.monitor = v, &p, window, cx), &p)))
            .child(row(Lucide::Timer, tr("Clip length", "Duración del clip"), self.choose("seconds", durations, c.seconds, |c, v| c.seconds = v, &p, window, cx), &p))
            .child(row(Lucide::Gauge, tr("Quality", "Calidad"), self.choose("quality", qualities, c.quality, |c, v| c.quality = v, &p, window, cx), &p))
            .child(row(Lucide::Monitor, tr("Resolution", "Resolución"), self.choose("height", sizes, c.height, |c, v| c.height = v, &p, window, cx), &p))
            .child(row(Lucide::Film, tr("Frames a second", "Cuadros por segundo"), self.choose("fps", rates, c.fps, |c, v| c.fps = v, &p, window, cx), &p))
            .child(row(Lucide::Cpu, tr("Encoding", "Codificación"), self.choose("careful", encodings, u32::from(c.careful), |c, v| c.careful = v == 1, &p, window, cx), &p))
            .child(row(Lucide::MousePointer2, tr("Show the mouse pointer", "Mostrar el puntero del mouse"), self.switch("cursor", c.cursor, |s, cx| s.change(cx, |c| c.cursor = !c.cursor), &p, window, cx), &p))
            .child(heading(tr("Sound", "Sonido"), &p))
            .child(row(Lucide::Volume2, tr("Record system sound", "Grabar el sonido del sistema"), self.switch("audio", c.audio, |s, cx| s.change(cx, |c| c.audio = !c.audio), &p, window, cx), &p))
            .child(row(Lucide::Mic, tr("Record the microphone", "Grabar el micrófono"), self.switch("mic", c.mic, |s, cx| s.change(cx, |c| c.mic = !c.mic), &p, window, cx), &p))
            .when(c.mic, |d| {
                d.child(under(self.picker("microphone", microphones, c.mic_device.clone(), |c, v| c.mic_device = v, &p, window, cx)))
                    .child(row(Lucide::Gauge, tr("Microphone volume", "Volumen del micrófono"), self.choose("mic-volume", volumes, c.mic_volume, |c, v| c.mic_volume = v, &p, window, cx), &p))
            })
            .when(c.audio || c.mic, |d| {
                d.child(row(Lucide::SlidersVertical, tr("Keep PC, Discord and mic apart", "Separar PC, Discord y micrófono"), self.switch("tracks", c.tracks, |s, cx| s.change(cx, |c| c.tracks = !c.tracks), &p, window, cx), &p))
            })
;
        let second_column = column()
            .child(heading(tr("Saving", "Guardado"), &p))
            .child(row(Lucide::Keyboard, tr("Save the clip", "Guardar el clip"), shortcut, &p))
            .child(row(Lucide::Keyboard, tr("Save another length", "Guardar otra duración"), second, &p))
            .when(!c.shortcut2.is_empty(), |d| d.child(under(self.choose("seconds2", lengths, c.seconds2, |c, v| c.seconds2 = v, &p, window, cx))))
            .when(extra >= 1.0, |d| d.child(div().flex_none().pl(px(27.0)).pb(px(4.0)).text_size(px(12.0)).text_color(rgb(p.dim)).child(trf!("It adds up to ~{extra:.0} MB of memory.", "Suma hasta ~{extra:.0} MB de memoria."))))
            .child(row(Lucide::Video, tr("Start and stop recording", "Empezar y frenar grabación"), recording, &p))
            .when(self.capturing.is_some_and(|which| which != Shortcut::Save), |d| d.child(hint(tr("Backspace turns it off.", "Con Retroceso queda sin atajo."))))
            .when(self.taken, |d| d.child(div().flex_none().text_size(px(12.0)).text_color(rgb(p.danger)).child(tr("Another program is using one of these shortcuts.", "Otro programa está usando uno de estos atajos."))))
            .child(row(Lucide::Folder, tr("Folder", "Carpeta"), folder, &p))
            .child(row(Lucide::HardDrive, tr("Space for clips", "Espacio para clips"), self.choose("limit", caps, c.limit_gb, |c, v| c.limit_gb = v, &p, window, cx), &p))
            .when(c.limit_gb > 0, |d| d.child(hint(tr("The oldest clips go to the Recycle Bin. Renamed ones and recordings stay.", "Los clips más viejos van a la Papelera. Los renombrados y las grabaciones quedan."))))
            .child(row(Lucide::Gamepad2, tr("A folder for each game", "Una carpeta por juego"), self.switch("per-game", c.per_game, |s, cx| s.change(cx, |c| c.per_game = !c.per_game), &p, window, cx), &p))
            .child(row(Lucide::Send, tr("Copy for Discord, up to", "Copia para Discord, hasta"), self.choose("discord", limits, c.discord_mb, |c, v| c.discord_mb = v, &p, window, cx), &p))
            .child(row(Lucide::Power, tr("Start with Windows", "Arrancar con Windows"), self.switch("autostart", self.autostart, |s, cx| {
                if set_autostart(!s.autostart).is_ok() {
                    s.autostart = !s.autostart;
                }
                cx.notify();
            }, &p, window, cx), &p))
            .child(heading(tr("Notice", "Aviso"), &p))
            .child(row(Lucide::MessageSquare, tr("Show a card", "Mostrar una tarjeta"), self.switch("card", c.card, |s, cx| s.change(cx, |c| c.card = !c.card), &p, window, cx), &p))
            .when(c.card, |d| d.child(under(self.choose("corner", corners, c.corner, |c, v| c.corner = v, &p, window, cx))))
            .child(row(Lucide::Bell, tr("Play a sound", "Reproducir un sonido"), self.switch("sound", c.sound, |s, cx| s.change(cx, |c| c.sound = !c.sound), &p, window, cx), &p));

        // What it costs, at the screen's real size.
        let line = |label: &'static str, value: String| div().flex().child(div().flex_1().text_color(rgb(p.dim)).child(label)).child(div().font_weight(FontWeight::SEMIBOLD).child(value));
        let cost = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.0))
            .m(px(16.0))
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .child(line(tr("Memory while recording", "Memoria mientras graba"), trf!("up to ~{memory:.0} MB", "hasta ~{memory:.0} MB")))
            .child(line(tr("Each saved clip", "Cada clip guardado"), {
                let clip = c.clip_mb(width, height);
                trf!("up to ~{clip:.0} MB", "hasta ~{clip:.0} MB")
            }))
            .child(line(tr("In use right now", "En uso ahora"), self.now.map_or_else(|| tr("not recording", "no está grabando").to_owned(), |mb| format!("{mb:.0} MB"))))
            .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(trf!(
                "{width} x {height}. Changing quality, resolution, frames or encoding starts the buffer over.",
                "{width} x {height}. Cambiar calidad, resolución, cuadros o codificación vacía el buffer."
            )))
            .when(memory > installed_mb() * 0.1, |d| d.child(div().text_size(px(12.0)).text_color(rgb(p.danger)).child(tr("That is more than a tenth of this PC's memory.", "Es más de la décima parte de la memoria de esta PC."))));

        self.watch_trim(window, cx);
        let question = self.question(window, &p, cx);
        // Side by side with the cost under the second column; or one after the other, with the cost always in view.
        let (first, second_column, pinned) = match wide {
            true => (first, second_column.child(cost.mx_0()), None),
            false => (first, second_column, Some(div().flex().justify_center().flex_none().child(cost.w_full().max_w(px(528.0))))),
        };
        let body = div().id("body").flex_1().min_h_0().overflow_y_scroll().child(
            div().flex().justify_center().pb(px(16.0)).map(|d| match wide {
                true => d.items_start().gap(px(24.0)).child(first).child(second_column),
                false => d.flex_col().items_center().child(first.w_full().flex_none()).child(second_column.w_full().flex_none()),
            }),
        );
        div()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .size_full()
            .font_family("Inter")
            .text_size(px(13.5))
            .bg(rgb(p.surface))
            .text_color(rgb(p.text))
            .child(top)
            .map(|d| match self.settings {
                true => d.child(body).children(pinned),
                false => match &self.library.trim {
                    Some(trim) => d.child(self.trim_page(trim, &p, window, cx)),
                    None => d.child(self.clips_page(window, &p, cx)),
                },
            })
            .children(question)
    }
}

pub fn run(settings: bool) {
    // Already open: it gives way to the one asked for.
    unsafe {
        if let Ok(open) = FindWindowW(None, &HSTRING::from(TITLE)) {
            let _ = PostMessageW(Some(open), WM_CLOSE, Default::default(), Default::default());
        }
    }
    theme::load_look();
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).run(move |cx: &mut App| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        talis_shared::memory::give_back_when_minimized();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(890.0), px(800.0)), cx))),
            window_min_size: Some(size(px(600.0), px(480.0))),
            titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), appears_transparent: true, ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
            theme::apply(dark, window, cx);
            let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search clips", "Buscar clips")));
            let view = cx.new(|cx| {
                cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
                // Looked for on opening, and now and then for a window left open.
                cx.spawn(async move |this, cx| {
                    loop {
                        let found = cx.background_executor().spawn(async { update::latest(&crate::RELEASES) }).await;
                        if this.update(cx, |this: &mut Settings, cx| {
                            if let Ok(Some(release)) = found {
                                this.newer = Some(release.version);
                                cx.notify();
                            }
                        }).is_err() {
                            break;
                        }
                        cx.background_executor().timer(std::time::Duration::from_secs(6 * 3600)).await;
                    }
                })
                .detach();
                // The "in use" line follows the recording program.
                cx.spawn(async move |this, cx| {
                    for tick in 1u32.. {
                        cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                        if this.update(cx, |this: &mut Settings, cx| {
                            let recording = recording_state();
                            if recording != this.recording {
                                this.recording = recording;
                                cx.notify();
                            }
                            if tick % 4 == 0 {
                                this.now = using_now();
                                this.refresh(cx);
                                cx.notify();
                            }
                        }).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                let mut view = Settings {
                    config: config::current(),
                    library: Library::default(),
                    search: search.clone(),
                    dark,
                    settings,
                    autostart: autostarts(),
                    capturing: None,
                    taken: false,
                    now: using_now(),
                    recording: recording_state(),
                    newer: None,
                    focus: cx.focus_handle(),
                };
                view.refresh(cx);
                view
            });
            view.read(cx).focus.clone().focus(window, cx);
            cx.new(|cx| Root::new(view, window, cx))
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
