//! The launcher: a background process (`--launcher`) that with its shortcut (Win+Alt+Space by default) opens a floating
//! bar to find programs and open them. The right arrow switches to searching files.

use crate::i18n::{tr, trf};
use std::{cell::RefCell, os::windows::process::CommandExt as _, path::PathBuf, process::Command, rc::Rc, sync::{Arc, Mutex}, time::{Duration, Instant}};

use futures::{StreamExt as _, channel::mpsc::unbounded};
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, MouseButton, QuitMode, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, img, point, prelude::*, px, rgb, size,
};
use gpui_component::{
    Root, Sizable as _, Theme,
    input::{Escape, Input, InputEvent, InputState, MoveDown, MoveLeft, MoveRight, MoveUp},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::{config, extras::{self, Wake}, index::Index, system, tray, theme::{self, Icon, Lucide, lucide}};

const WIDTH: f32 = 620.0;
const BAR: f32 = 58.0;
const ROW: f32 = 46.0;
const SHOWN: usize = 8;
/// Air between the bar and the results.
const GAP: f32 = 10.0;
/// Transparent margin around, for the shadow.
const MARGIN: f32 = 24.0;
/// The selector on top and each of its two tabs.
const TABS: f32 = 36.0;
const TAB: f32 = 134.0;
/// Window height: fixed and transparent, so results grow without jumps.
/// What the results panel adds to its rows: 6 of margin and 1 of border, top and bottom.
const FRAME: f32 = 14.0;
const HEIGHT: f32 = MARGIN * 2.0 + TABS + GAP + BAR + GAP + SHOWN as f32 * ROW + FRAME;
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Programs,
    Files,
}

/// The file index: it does not exist until someone asks to search files, and then it stays.
type Files = Rc<RefCell<Option<Index>>>;

/// What can be done with the computer itself, offered next to the programs.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Power {
    Lock,
    Sleep,
    Restart,
    ShutDown,
}

impl Power {
    const ALL: [Power; 4] = [Power::Lock, Power::Sleep, Power::Restart, Power::ShutDown];

    /// What can be typed to find it, in both languages.
    fn names(self) -> &'static [&'static str] {
        match self {
            Power::Lock => &["lock", "bloquear"],
            Power::Sleep => &["sleep", "suspender", "dormir"],
            Power::Restart => &["restart", "reboot", "reiniciar"],
            Power::ShutDown => &["shutdown", "shut down", "apagar"],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Power::Lock => tr("Lock", "Bloquear"),
            Power::Sleep => tr("Sleep", "Suspender"),
            Power::Restart => tr("Restart", "Reiniciar"),
            Power::ShutDown => tr("Shut down", "Apagar"),
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Power::Lock => Lucide::Lock,
            Power::Sleep => Lucide::Moon,
            Power::Restart => Lucide::RotateCw,
            Power::ShutDown => Lucide::Power,
        }
    }

    fn badge(self) -> (u32, u32) {
        match self {
            Power::Lock => theme::BADGE_BLUE,
            Power::Sleep => theme::BADGE_MOON,
            Power::Restart => theme::BADGE_YELLOW,
            Power::ShutDown => theme::BADGE_RED,
        }
    }

    /// What closes the session is asked twice.
    fn warning(self) -> Option<&'static str> {
        match self {
            Power::Lock | Power::Sleep => None,
            Power::Restart => Some(tr("Press Enter again to restart", "Pulsa Intro otra vez para reiniciar")),
            Power::ShutDown => Some(tr("Press Enter again to shut down", "Pulsa Intro otra vez para apagar")),
        }
    }

    fn run(self) {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn LockWorkStation() -> i32;
        }
        #[link(name = "powrprof")]
        unsafe extern "system" {
            fn SetSuspendState(hibernate: u8, force: u8, no_wake_events: u8) -> u8;
        }
        // Without /f: a program with unsaved work can still ask.
        let shutdown = |option| {
            let _ = Command::new("shutdown.exe").args([option, "/t", "0"]).creation_flags(0x0800_0000).spawn();
        };
        match self {
            Power::Lock => unsafe {
                LockWorkStation();
            },
            // It does not return until the computer wakes up.
            Power::Sleep => {
                std::thread::spawn(|| unsafe { SetSuspendState(0, 0, 0) });
            }
            Power::Restart => shutdown("/r"),
            Power::ShutDown => shutdown("/s"),
        }
    }
}

enum Found {
    Program(Program),
    Power(Power),
}

/// A result row.
#[derive(Clone)]
struct Hit {
    name: String,
    /// The folder it is in, for files.
    detail: Option<String>,
    path: PathBuf,
    /// Drawing if there is no thumbnail (programs always have their own).
    icon: Option<Icon>,
    power: Option<Power>,
}

/// A program as the Start menu lists it (Microsoft Store ones too).
#[derive(Clone)]
struct Program {
    name: String,
    id: String,
}

impl Program {
    /// The name the shell opens it with and gives it an icon.
    fn shell_path(&self) -> PathBuf {
        PathBuf::from(format!(r"shell:AppsFolder\{}", self.id))
    }
}

type Programs = Arc<Mutex<Vec<Program>>>;

fn installed() -> Vec<Program> {
    let script = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-StartApps | ForEach-Object { $_.Name + \"`t\" + $_.AppID }";
    let Ok(out) = Command::new("powershell.exe").args(["-NoProfile", "-Command", script]).creation_flags(0x0800_0000).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(name, id)| Program { name: name.trim().to_owned(), id: id.trim().to_owned() })
        .collect()
}

/// Reads the list again on another thread (about a second): that way newly installed ones show up.
fn refresh(programs: &Programs, wake: Wake) {
    let programs = programs.clone();
    std::thread::spawn(move || {
        let found = installed();
        if !found.is_empty() {
            *programs.lock().unwrap() = found;
            wake.ping();
        }
    });
}

/// Lowercase and without accents, so "camara" finds "Cámara".
fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

/// How close it is: the lower, the better. Starts like that, some word starts like that, contains it, or
/// they are its initials ("vsc" for Visual Studio Code).
fn rank(name: &str, query: &str) -> Option<u8> {
    let (name, query) = (fold(name), fold(query));
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).collect();
    if name.starts_with(&query) {
        Some(0)
    } else if name.split_whitespace().any(|w| w.starts_with(&query)) {
        Some(1)
    } else if name.contains(&query) {
        Some(2)
    } else {
        initials.starts_with(&query).then_some(3)
    }
}

/// The best `SHOWN` for what was typed. With no text nothing is shown: just the bar.
fn matching(programs: &[Program], query: &str) -> Vec<Found> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let programs = programs.iter().filter_map(|p| Some(((rank(&p.name, query)?, false, p.name.len()), Found::Program(p.clone()))));
    // On a tie a program goes first: Enter must not reach for the power button by surprise.
    // Only from two letters, and only if a name or one of its words starts like that.
    let power = Power::ALL.into_iter().filter(|_| query.chars().count() > 1).filter_map(|c| {
        let score = c.names().iter().filter_map(|name| rank(name, query)).filter(|r| *r < 2).min()?;
        Some(((score, true, c.label().len()), Found::Power(c)))
    });
    let mut found: Vec<_> = programs.chain(power).collect();
    found.sort_by_key(|(key, _)| *key);
    found.into_iter().take(SHOWN).map(|(_, found)| found).collect()
}

struct Launcher {
    programs: Programs,
    thumbs: Rc<RefCell<extras::Thumbs>>,
    input: Entity<InputState>,
    mode: Mode,
    /// When the tab was switched: the highlight slides.
    switched: Instant,
    files: Files,
    search: Option<extras::Search>,
    wake: Wake,
    results: Vec<Hit>,
    selected: usize,
    dark: bool,
    /// Length of the animations (0 if they are disabled).
    animation: f32,
    opened: Instant,
    closing: Option<Instant>,
    /// Height of the results box the animation starts from, and when it changed.
    grow: (f32, Instant),
    /// There is something typed waiting for the index to be ready.
    query_waiting: bool,
    /// The last file search ended with nothing.
    none: bool,
    _subscriptions: Vec<Subscription>,
}

impl Launcher {
    fn new(shared: Shared, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Shared { programs, thumbs, files, wake } = shared;
        let general = config::Config::load(&config::file()).0.general;
        let animate = match general.animations {
            config::Animations::On => true,
            config::Animations::Off => false,
            config::Animations::Auto => theme::animations_enabled(),
        };
        let dark = match general.theme {
            config::Theme::Dark => true,
            config::Theme::Light => false,
            config::Theme::Auto => matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark),
        };
        theme::load_look();
        theme::apply(dark, window, cx);
        // The window is transparent: only the bar and the results show. This process is the launcher's alone.
        Theme::update(cx, |theme| theme.colors.background = gpui::transparent_black());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search programs", "Buscar programas")));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    this.find(&query);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.launch(this.selected, window, cx),
                _ => {}
            }),
            // Clicking outside closes it, like the Mac one.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.close(window, cx);
                }
            }),
        ];
        let now = Instant::now();
        let animation = if animate { 0.18 } else { 0.0 };
        Launcher { programs, thumbs, input, mode: Mode::Programs, switched: now - Duration::from_secs(1), files, search: None, wake, results: Vec::new(), selected: 0, dark, animation, opened: now, closing: None, grow: (0.0, now), query_waiting: false, none: false, _subscriptions: subscriptions }
    }

    /// From 0 to 1 since `since`, easing out.
    fn progress(&self, since: Instant) -> f32 {
        let t = (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    /// Height of the results box right now.
    fn card_height(&self) -> f32 {
        let rows = self.results.len() + usize::from(self.indexing() || self.none);
        let target = if rows == 0 { 0.0 } else { rows as f32 * ROW + FRAME };
        let (from, since) = self.grow;
        from + (target - from) * self.progress(since)
    }

    /// Something was typed in Files and the index is still being built.
    fn indexing(&self) -> bool {
        self.mode == Mode::Files && self.results.is_empty() && self.search.is_none() && self.files.borrow().as_ref().is_some_and(|i| !i.status().0) && self.query_waiting
    }

    /// The results of `query` in the current tab.
    fn find(&mut self, query: &str) {
        let from = self.card_height();
        self.search = None;
        self.query_waiting = false;
        match self.mode {
            Mode::Programs => {
                self.results = matching(&self.programs.lock().unwrap(), query)
                    .into_iter()
                    .map(|found| match found {
                        Found::Program(p) => Hit { path: p.shell_path(), name: p.name, detail: None, icon: None, power: None },
                        Found::Power(c) => Hit { path: PathBuf::new(), name: c.label().to_owned(), detail: None, icon: Some(Icon::Badge(c.icon(), c.badge())), power: Some(c) },
                    })
                    .collect();
                self.none = false;
                self.selected = 0;
            }
            Mode::Files => match self.files.borrow().as_ref().filter(|i| i.status().0 && !query.trim().is_empty()) {
                // What was there stays until the answer arrives: emptying it would make the box jump on each letter.
                Some(index) => self.search = Some(index.search(query, false, SHOWN, self.wake.clone())),
                None => {
                    self.results.clear();
                    self.none = false;
                    self.query_waiting = !query.trim().is_empty();
                }
            },
        }
        self.grow = (from, Instant::now());
    }

    /// Collects what the file search has been finding.
    fn receive(&mut self, cx: &mut Context<Self>) {
        // The index finished building with something already typed: search now.
        if self.query_waiting && self.files.borrow().as_ref().is_some_and(|i| i.status().0) {
            let query = self.input.read(cx).value().to_string();
            self.find(&query);
        }
        // Results are swapped all at once, at the end.
        if !self.search.as_ref().is_some_and(extras::Search::finished) {
            return;
        }
        let Some(search) = self.search.take() else {
            return;
        };
        let from = self.card_height();
        self.results = search
            .found
            .try_iter()
            .take(SHOWN)
            .map(|e| Hit {
                detail: e.path.parent().map(|p| p.display().to_string()),
                icon: Some(e.icon()),
                name: e.name,
                path: e.path,
                power: None,
            })
            .collect();
        self.none = self.results.is_empty();
        self.selected = 0;
        self.grow = (from, Instant::now());
    }

    fn switch(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        // What belongs to the other tab does not stay.
        let from = self.card_height();
        self.results.clear();
        self.none = false;
        self.grow = (from, Instant::now());
        self.mode = mode;
        self.switched = Instant::now();
        if mode == Mode::Files {
            let wake = self.wake.clone();
            self.files.borrow_mut().get_or_insert_with(|| Index::start(wake));
        }
        let placeholder = if mode == Mode::Files { tr("Search files", "Buscar archivos") } else { tr("Search programs", "Buscar programas") };
        self.input.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
        let query = self.input.read(cx).value().to_string();
        self.find(&query);
        cx.notify();
    }

    /// The side arrows switch tab only with the cursor at that end; otherwise they move the cursor.
    fn arrow(&mut self, to: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let edge = if to == Mode::Files { input.value().len() } else { 0 };
        if self.mode != to && input.cursor() == edge {
            cx.stop_propagation();
            self.switch(to, window, cx);
        }
    }

    /// The two tabs, with a sliding highlight, like the explorer view selector.
    fn tabs(&self, p: &theme::Palette, cx: &mut Context<Self>) -> gpui::Div {
        let moved = self.progress(self.switched);
        let at = if self.mode == Mode::Files { moved } else { 1.0 - moved };
        let tab = |id: &'static str, mode: Mode, label: &'static str| {
            let on = self.mode == mode;
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(TAB))
                .h_full()
                .text_size(px(12.5))
                .when(!on, |d| d.text_color(rgb(p.dim)))
                .child(label)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.switch(mode, window, cx)))
        };
        let group = div()
            .relative()
            .flex()
            .flex_none()
            .h(px(TABS))
            .p(px(3.0))
            .rounded(px(theme::round(12.0)))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().absolute().top(px(3.0)).bottom(px(3.0)).left(px(3.0 + TAB * at)).w(px(TAB)).rounded(px(theme::round(9.0))).bg(rgb(p.selected)))
            .child(div().relative().flex().h_full().child(tab("programs", Mode::Programs, tr("Programs", "Programas"))).child(tab("files", Mode::Files, tr("Files", "Archivos"))));
        // The key that leads to the other tab, in a little square on that side. Both always take up their
        // space so the selector does not move; one comes out from behind it while the other goes away.
        let key = |id: &'static str, icon, to: Mode, shown: f32, from: f32| {
            div()
                .id(id)
                .relative()
                .left(px(from * (1.0 - shown)))
                .opacity(shown)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(TABS))
                .rounded(px(theme::round(10.0)))
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .shadow_lg()
                .child(lucide(icon, 14.0).text_color(rgb(p.dim)))
                .map(|k| match self.mode == to {
                    true => k,
                    false => k
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.switch(to, window, cx))),
                })
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .child(key("left-key", Lucide::ArrowLeft, Mode::Programs, at, 14.0))
            .child(group)
            .child(key("right-key", Lucide::ArrowRight, Mode::Files, 1.0 - at, -14.0))
    }

    /// Moving elsewhere takes back a pending confirmation.
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        for hit in self.results.iter_mut().filter(|h| h.power.is_some()) {
            hit.detail = None;
        }
        self.selected = index;
        cx.notify();
    }

    /// Fades out and then the window closes.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        self.closing = Some(Instant::now());
        cx.notify();
        let wait = Duration::from_secs_f32(self.animation);
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(wait).await;
            let _ = cx.update(|window, _| window.remove_window());
        })
        .detach();
    }

    fn launch(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        // With a search in progress, what shows belongs to what was typed before: it is not opened.
        if self.search.is_some() {
            return;
        }
        let Some(hit) = self.results.get_mut(index) else {
            return;
        };
        if let Some(power) = hit.power {
            // The warning under the name is what remembers that it was already asked once.
            if let Some(warning) = power.warning().filter(|_| hit.detail.is_none()) {
                hit.detail = Some(warning.to_owned());
                self.selected = index;
                cx.notify();
                return;
            }
            power.run();
        } else if self.mode == Mode::Files {
            if opener::open(&hit.path).is_ok() {
                crate::recent::note(&hit.path);
            }
        } else {
            let _ = Command::new("explorer.exe").arg(&hit.path).spawn();
        }
        self.close(window, cx);
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.receive(cx);
        let p = theme::palette(self.dark);
        // It comes in moving down and appearing; it leaves the other way round.
        let shown = match self.closing {
            // Accelerating: easing out (as on entry) put almost all of the fade in the first frames.
            Some(since) => 1.0 - (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0).powi(2),
            None => self.progress(self.opened),
        };
        let moving = self.closing.is_some() || self.opened.elapsed().as_secs_f32() < self.animation || self.grow.1.elapsed().as_secs_f32() < self.animation || self.switched.elapsed().as_secs_f32() < self.animation;
        if moving {
            window.request_animation_frame();
        }
        // The two pieces: rounded, with their shadow, and a click inside does not close.
        let panel = || {
            div()
                .flex_none()
                .w(px(WIDTH))
                .rounded(px(theme::round(16.0)))
                .overflow_hidden()
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let mut list = div().flex().flex_col().p(px(6.0));
        if self.indexing() {
            let seen = self.files.borrow().as_ref().map_or(0, |i| i.status().1);
            list = list.child(
                div().flex().flex_none().items_center().h(px(ROW)).px(px(10.0)).text_color(rgb(p.dim)).child(trf!("Getting file search ready… {seen} seen", "Preparando la búsqueda de archivos… {seen} vistos")),
            );
        }
        if self.none {
            list = list.child(div().flex().flex_none().items_center().h(px(ROW)).px(px(10.0)).text_color(rgb(p.dim)).child(tr("No results", "Sin resultados")));
        }
        for (i, hit) in self.results.clone().into_iter().enumerate() {
            let chosen = i == self.selected;
            let thumb = extras::has_thumbnail(&hit.path).then(|| self.thumbs.borrow_mut().get(&hit.path)).flatten();
            let picture = match (thumb, hit.icon) {
                (Some(image), _) => img(image).max_w(px(28.0)).max_h(px(28.0)).into_any_element(),
                (None, Some(icon)) => theme::icon(icon, 24.0, if chosen { p.on_accent } else { p.accent_text }),
                (None, None) => div().into_any_element(),
            };
            list = list.child(
                div()
                    .id(("result", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(ROW))
                    .px(px(10.0))
                    .rounded(px(theme::round(10.0)))
                    .map(|r| match chosen {
                        true => r.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                        false => r.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(div().flex().flex_none().items_center().justify_center().size(px(28.0)).child(picture))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(hit.name))
                            .when_some(hit.detail, |d, detail| {
                                d.child(div().truncate().text_size(px(11.0)).when(!chosen, |d| d.text_color(rgb(p.dim))).child(detail))
                            }),
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.launch(i, window, cx))),
            );
        }
        let height = self.card_height();
        div()
            .flex()
            .flex_col()
            .items_center()
            .size_full()
            .pt(px(MARGIN - 12.0 * (1.0 - shown)))
            .gap(px(GAP))
            .opacity(shown)
            .text_color(rgb(p.text))
            .font_family(theme::font())
            // The window is bigger than what shows: a click on the transparent part closes too.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close(window, cx)))
            // The text field turns these keys into its own actions: they are intercepted before it.
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.select((this.selected + 1).min(this.results.len().saturating_sub(1)), cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.select(this.selected.saturating_sub(1), cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveRight, window, cx| this.arrow(Mode::Files, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveLeft, window, cx| this.arrow(Mode::Programs, window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| this.close(window, cx)))
            .child(self.tabs(&p, cx))
            .child(
                panel()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(BAR))
                    .px(px(18.0))
                    .child(lucide(Lucide::Search, 20.0).text_color(rgb(p.dim)))
                    .child(div().flex_1().child(Input::new(&self.input).appearance(false).large())),
            )
            .when(height > 1.0, |d| d.child(panel().h(px(height)).child(list)))
    }
}

/// What survives from one opening to the next.
#[derive(Clone)]
struct Shared {
    programs: Programs,
    thumbs: Rc<RefCell<extras::Thumbs>>,
    files: Files,
    wake: Wake,
}

/// The open window, if any.
type Open = Rc<RefCell<Option<AnyWindowHandle>>>;

/// Opens the bar; if it was already open, closes it.
fn toggle(open: &Open, shared: &Shared, cx: &mut App) {
    let previous = open.borrow_mut().take();
    // If it had already closed itself (Esc or click outside), `update` fails and a new one is opened.
    if let Some(window) = previous
        && window.update(cx, |_, window, _| window.remove_window()).is_ok()
    {
        return;
    }
    let screen = cx.primary_display().map_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0))), |d| d.bounds());
    let window_size = size(px(WIDTH + MARGIN * 2.0), px(HEIGHT));
    let origin = point(screen.origin.x + (screen.size.width - window_size.width) / 2.0, screen.origin.y + screen.size.height * 0.22 - px(MARGIN));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, window_size))),
        window_background: WindowBackgroundAppearance::Transparent,
        // On the way out it no longer has focus, and GPUI would limit the animation to 30 fps.
        inactive_frame_interval: None,
        titlebar: None,
        kind: WindowKind::PopUp,
        // It is created hidden and shown already without a frame: otherwise the frame flickers for an instant.
        show: false,
        is_movable: false,
        ..Default::default()
    };
    let shared = shared.clone();
    let opening = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Launcher::new(shared, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    let open = open.clone();
    cx.spawn(async move |cx| {
        let Ok(handle) = opening.await else {
            return;
        };
        let _ = handle.update(cx, |_, window, _| {
            if let Ok(RawWindowHandle::Win32(native)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                system::remove_frame(native.hwnd.get());
            }
            // Shows it and gives it focus.
            window.activate_window();
        });
        *open.borrow_mut() = Some(handle.into());
    })
    .detach();
}

pub fn run() {
    // Only one: a second process could not register the combination.
    if !system::claim("Talis Files-launcher") {
        return;
    }
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).with_quit_mode(QuitMode::Explicit).run(|cx: &mut App| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        let (pressed, mut presses) = unbounded();
        let (wake, mut woken) = unbounded();
        tray::listen(pressed);
        let programs: Programs = Arc::default();
        refresh(&programs, Wake(wake.clone()));
        let thumbs = Rc::new(RefCell::new(extras::Thumbs::new(Wake(wake.clone()))));
        // Icons and the list arrive from other threads: repaint.
        cx.spawn(async move |cx| {
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                cx.update(|cx| cx.refresh_windows());
            }
        })
        .detach();
        let open: Open = Open::default();
        let shared = Shared { programs: programs.clone(), thumbs, files: Files::default(), wake: Wake(wake.clone()) };
        cx.spawn(async move |cx| {
            while presses.next().await.is_some() {
                cx.update(|cx| {
                    refresh(&programs, Wake(wake.clone()));
                    toggle(&open, &shared, cx);
                });
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_starts_like_that_comes_first() {
        let programs: Vec<Program> = ["Sticky notes", "Cámara", "Notion", "Visual Studio Code"].map(|n| Program { name: n.into(), id: n.into() }).into();
        let names = |q| {
            matching(&programs, q)
                .into_iter()
                .map(|found| match found {
                    Found::Program(p) => p.name,
                    Found::Power(c) => format!("{c:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(names("not"), ["Notion", "Sticky notes"]);
        assert_eq!(names("camara"), ["Cámara"]);
        assert_eq!(names("vsc"), ["Visual Studio Code"]);
        assert!(names("  ").is_empty() && names("zzz").is_empty());
        // Both languages find the computer commands, and a program that matches as well goes first.
        for (query, command) in [("shutdown", "ShutDown"), ("apag", "ShutDown"), ("reinic", "Restart"), ("lock", "Lock"), ("suspender", "Sleep")] {
            assert_eq!(names(query), [command], "{query}");
        }
        assert_eq!(names("s"), ["Sticky notes", "Visual Studio Code"]);
        let locks = [Program { name: "Lockdown".into(), id: "l".into() }];
        assert!(matches!(&matching(&locks, "lock")[..], [Found::Program(_), Found::Power(Power::Lock)]));
    }

    #[test]
    fn installed_programs_have_icons() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut std::ffi::c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let programs = installed();
        assert!(programs.len() > 5, "{}", programs.len());
        let with_icon = programs.iter().take(10).filter(|p| extras::shell_icon(&p.shell_path()).is_some()).count();
        assert!(with_icon >= 8, "{with_icon} of 10");
    }
}
