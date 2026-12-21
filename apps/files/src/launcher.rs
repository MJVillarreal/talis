//! The launcher: a background process (`--launcher`) that with its shortcut (Win+Alt+Space by default) opens a floating
//! bar to find programs and open them. The right arrow switches to searching files.

use crate::i18n::{tr, trf};
use talis_shared::menu;
#[cfg(windows)]
use crate::sys::Quiet as _;
use std::{cell::RefCell, path::{Path, PathBuf}, process::Command, rc::Rc, sync::{Arc, Mutex}, time::{Duration, Instant}};

use futures::{StreamExt as _, channel::mpsc::unbounded};
use gpui::{
    AnyWindowHandle, App, Bounds, Context, DismissEvent, Entity, Keystroke, MouseButton, MouseDownEvent, Pixels, Point, QuitMode, Role, ScrollEvent, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, img, point, prelude::*, px, rgb, size,
};
use gpui_component::{
    Root, Sizable as _, Theme,
    input::{Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveLeft, MoveRight, MoveUp},
    menu::{PopupMenu, PopupMenuItem, ShowContextMenu},
};
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

mod more;
pub use more::shell_execute_in;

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
/// The line under the results that says which key opens the options.
const HINT: f32 = 32.0;
/// The line of computer commands under the results (with nothing typed): small chips.
const POWER: f32 = 30.0;
const HEIGHT: f32 = MARGIN * 2.0 + TABS + GAP + BAR + GAP + SHOWN as f32 * ROW + FRAME + HINT + GAP + POWER;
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
    SignOut,
    Sleep,
    Hibernate,
    Restart,
    ShutDown,
}

impl Power {
    const ALL: [Power; 6] = [Power::Lock, Power::SignOut, Power::Sleep, Power::Hibernate, Power::Restart, Power::ShutDown];

    /// What can be typed to find it, in both languages.
    fn names(self) -> &'static [&'static str] {
        match self {
            Power::Lock => &["lock", "bloquear"],
            Power::SignOut => &["sign out", "log off", "logout", "cerrar sesión"],
            Power::Sleep => &["sleep", "suspender", "dormir"],
            Power::Hibernate => &["hibernate", "hibernar"],
            Power::Restart => &["restart", "reboot", "reiniciar"],
            Power::ShutDown => &["shutdown", "shut down", "apagar"],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Power::Lock => tr("Lock", "Bloquear"),
            Power::SignOut => tr("Sign out", "Cerrar sesión"),
            Power::Sleep => tr("Sleep", "Suspender"),
            Power::Hibernate => tr("Hibernate", "Hibernar"),
            Power::Restart => tr("Restart", "Reiniciar"),
            Power::ShutDown => tr("Shut down", "Apagar"),
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Power::Lock => Lucide::Lock,
            Power::SignOut => Lucide::LogOut,
            Power::Sleep => Lucide::Moon,
            Power::Hibernate => Lucide::Snowflake,
            Power::Restart => Lucide::RotateCw,
            Power::ShutDown => Lucide::Power,
        }
    }

    fn badge(self) -> (u32, u32) {
        match self {
            Power::Lock => theme::BADGE_BLUE,
            Power::SignOut => theme::BADGE_YELLOW,
            Power::Sleep | Power::Hibernate => theme::BADGE_MOON,
            Power::Restart => theme::BADGE_YELLOW,
            Power::ShutDown => theme::BADGE_RED,
        }
    }

    /// What closes the session is asked twice.
    fn warning(self) -> Option<&'static str> {
        match self {
            Power::Lock | Power::Sleep | Power::Hibernate => None,
            Power::SignOut => Some(tr("Press Enter again to sign out", "Pulsa Intro otra vez para cerrar sesión")),
            Power::Restart => Some(tr("Press Enter again to restart", "Pulsa Intro otra vez para reiniciar")),
            Power::ShutDown => Some(tr("Press Enter again to shut down", "Pulsa Intro otra vez para apagar")),
        }
    }

    #[cfg(windows)]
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
        let shutdown = |options: &[&str]| {
            let _ = Command::new("shutdown.exe").args(options).quiet().spawn();
        };
        match self {
            Power::Lock => unsafe {
                LockWorkStation();
            },
            // It does not return until the computer wakes up.
            Power::Sleep => {
                std::thread::spawn(|| unsafe { SetSuspendState(0, 0, 0) });
            }
            Power::SignOut => shutdown(&["/l"]),
            Power::Hibernate => shutdown(&["/h"]),
            Power::Restart => shutdown(&["/r", "/t", "0"]),
            Power::ShutDown => shutdown(&["/s", "/t", "0"]),
        }
    }

    /// Through logind and systemd: they ask whoever has to say yes (the session itself, polkit).
    #[cfg(not(windows))]
    fn run(self) {
        let command = |program: &str, args: &[&str]| {
            let _ = Command::new(program).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        };
        match self {
            Power::Lock => command("loginctl", &["lock-session"]),
            Power::SignOut => command("loginctl", &["terminate-session", &std::env::var("XDG_SESSION_ID").unwrap_or_else(|_| "self".into())]),
            Power::Sleep => command("systemctl", &["suspend"]),
            Power::Hibernate => command("systemctl", &["hibernate"]),
            Power::Restart => command("systemctl", &["reboot"]),
            Power::ShutDown => command("systemctl", &["poweroff"]),
        }
    }
}

enum Found {
    Program(Program),
    Power(Power),
    /// Its place in `more::SETTINGS`.
    Setting(usize),
}

/// What a row is, besides a file or a command of the computer.
#[derive(Clone, PartialEq, Debug)]
enum Extra {
    /// Its Start menu id.
    Program(String),
    Setting(&'static str),
    /// The row that lists every program.
    All,
    /// What is typed, offered to be run when nothing else was found.
    Run,
}

/// A result row.
#[derive(Clone, Default)]
struct Hit {
    name: String,
    /// The folder it is in, for files.
    detail: Option<String>,
    path: PathBuf,
    /// Drawing if there is no thumbnail (programs always have their own).
    icon: Option<Icon>,
    power: Option<Power>,
    /// The executable of a program, when Windows says which it is.
    target: Option<PathBuf>,
    extra: Option<Extra>,
    /// Why it is offered without having been asked for: pinned or recent.
    tag: Option<Lucide>,
}

/// A program as the Start menu lists it (Microsoft Store ones too).
#[derive(Clone)]
struct Program {
    name: String,
    id: String,
    /// The program file it stands for; empty for the Store ones.
    target: String,
}

impl Program {
    /// The name the shell opens it with and gives it an icon.
    #[cfg(windows)]
    fn shell_path(&self) -> PathBuf {
        PathBuf::from(format!(r"shell:AppsFolder\{}", self.id))
    }

    /// On Linux the id is the `.desktop` file itself.
    #[cfg(not(windows))]
    fn shell_path(&self) -> PathBuf {
        PathBuf::from(&self.id)
    }
}

type Programs = Arc<Mutex<Vec<Program>>>;

#[cfg(not(windows))]
fn installed() -> Vec<Program> {
    crate::desktop_linux::programs()
        .into_iter()
        .map(|e| Program { name: e.name, id: e.file.display().to_string(), target: e.target.map(|t| t.display().to_string()).unwrap_or_default() })
        .collect()
}

#[cfg(windows)]
fn installed() -> Vec<Program> {
    // The folder behind the Start menu's list: also says where each program is.
    let script = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; (New-Object -ComObject Shell.Application).NameSpace('shell:AppsFolder').Items() | ForEach-Object { $_.Name + \"`t\" + $_.Path + \"`t\" + $_.ExtendedProperty('System.Link.TargetParsingPath') }";
    let Ok(out) = Command::new("powershell.exe").args(["-NoProfile", "-Command", script]).quiet().output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t').map(str::trim);
            Some(Program { name: parts.next()?.to_owned(), id: parts.next()?.to_owned(), target: parts.next().unwrap_or_default().to_owned() })
        })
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

/// The row behind a command: its color, faded into the panel's so the drawing stands out on it.
fn tint(color: u32, over: u32) -> u32 {
    let part = |shift: u32| ((color >> shift & 0xff) * 40 + (over >> shift & 0xff) * 60) / 100;
    part(16) << 16 | part(8) << 8 | part(0)
}

/// Like `rank`, also by the name of the program's file: "cmd" finds the Command Prompt.
fn rank_program(program: &Program, query: &str) -> Option<u8> {
    let file = Path::new(&program.target).file_stem().map(|s| fold(&s.to_string_lossy())).unwrap_or_default();
    let in_file = (query.chars().count() > 1 && file.starts_with(&fold(query))).then(|| u8::from(file != fold(query)));
    rank(&program.name, query).into_iter().chain(in_file).min()
}

/// The best `SHOWN` for what was typed.
fn matching(programs: &[Program], query: &str) -> Vec<Found> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let letters = query.chars().count();
    // The key is (how close, what it is, how long): on a tie a program goes first, so Enter does not reach
    // for the power button by surprise.
    let programs = programs.iter().filter_map(|p| Some(((rank_program(p, query)?, 0, p.name.len()), Found::Program(p.clone()))));
    // Commands and settings only from two and three letters, and only if a name or one of its words starts so.
    let close = |names: &mut dyn Iterator<Item = &str>| names.filter_map(|name| rank(name, query)).filter(|r| *r < 2).min();
    let power = Power::ALL.into_iter().filter(|_| letters > 1).filter_map(|c| {
        Some(((close(&mut c.names().iter().copied())?, 1, c.label().len()), Found::Power(c)))
    });
    let settings = more::SETTINGS.iter().enumerate().filter(|_| letters > 2).filter_map(|(i, (en, es, words, _))| {
        Some(((close(&mut [*en, *es].into_iter().chain(words.iter().copied()))?, 2, en.len()), Found::Setting(i)))
    });
    let mut found: Vec<_> = programs.chain(power).chain(settings).collect();
    found.sort_by_key(|(key, _)| *key);
    found.into_iter().take(SHOWN).map(|(_, found)| found).collect()
}

fn program_hit(program: &Program, tag: Option<Lucide>) -> Hit {
    Hit {
        name: program.name.clone(),
        path: program.shell_path(),
        target: Some(PathBuf::from(&program.target)).filter(|t| t.is_file()),
        extra: Some(Extra::Program(program.id.clone())),
        tag,
        ..Default::default()
    }
}

fn hit(found: Found) -> Hit {
    match found {
        Found::Program(p) => program_hit(&p, None),
        Found::Power(c) => Hit { name: c.label().to_owned(), icon: Some(Icon::Badge(c.icon(), c.badge())), power: Some(c), ..Default::default() },
        Found::Setting(i) => {
            let (en, es, _, page) = more::SETTINGS[i];
            Hit {
                name: tr(en, es).to_owned(),
                detail: Some(if cfg!(windows) { tr("Windows settings", "Configuración de Windows") } else { tr("System settings", "Ajustes del sistema") }.to_owned()),
                icon: Some(Icon::Badge(Lucide::Settings, theme::BADGE_MOON)),
                extra: Some(Extra::Setting(page)),
                ..Default::default()
            }
        }
    }
}

/// With nothing typed: what is pinned, what was opened last and the way to everything else.
fn home(programs: &[Program], history: &more::History, recent: bool) -> Vec<Hit> {
    if programs.is_empty() {
        return Vec::new();
    }
    let recent = history.recent.iter().filter(|id| recent && !history.pinned.contains(id));
    let listed = history.pinned.iter().map(|id| (id, Lucide::Pin)).chain(recent.map(|id| (id, Lucide::Clock)));
    let mut hits: Vec<Hit> = listed.filter_map(|(id, tag)| Some(program_hit(programs.iter().find(|p| &p.id == id)?, Some(tag)))).take(SHOWN - 1).collect();
    hits.push(Hit { name: tr("All programs", "Todos los programas").to_owned(), icon: Some(Icon::Badge(Lucide::LayoutGrid, theme::BADGE_MOON)), extra: Some(Extra::All), ..Default::default() });
    hits
}

/// Every program, by name.
fn every(programs: &[Program]) -> Vec<Hit> {
    let mut hits: Vec<Hit> = programs.iter().map(|p| program_hit(p, None)).collect();
    hits.sort_by_cached_key(|h| fold(&h.name));
    hits
}

/// Through the Start menu entry, so its arguments go along; if Windows cannot, the file itself.
#[cfg(not(windows))]
fn run_as_admin(_entry: &Path, file: &Path) {
    crate::desktop_linux::start_as_admin(file);
}

#[cfg(windows)]
fn run_as_admin(entry: &Path, file: &Path) {
    if !more::shell_execute("runas", entry.as_os_str(), "") {
        more::shell_execute("runas", file.as_os_str(), "");
    }
}

/// Starts a program of the list.
fn open_program(path: &Path) {
    #[cfg(windows)]
    let _ = Command::new("explorer.exe").arg(path).spawn();
    #[cfg(not(windows))]
    crate::desktop_linux::start(path);
}

/// A page of the system settings.
fn open_page(page: &str) {
    #[cfg(windows)]
    more::shell_execute("open", page.as_ref(), "");
    #[cfg(not(windows))]
    more::open_setting(page);
}

/// Where programs are removed from: Windows' own list, or the software center. Guessing each program's
/// uninstaller could remove the wrong one.
fn open_uninstall() {
    #[cfg(windows)]
    open_page("ms-settings:appsfeatures");
    #[cfg(not(windows))]
    open_page("discover:");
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
    /// How many programs the results were made from: when the list arrives or changes, what is typed is searched again.
    listed: usize,
    /// The last file search ended with nothing.
    none: bool,
    /// The first row in sight, when there are more than fit.
    first: usize,
    /// Listing every program.
    all: bool,
    /// What `Ctrl+Enter` would run with what is typed.
    run: Option<more::Run>,
    history: more::History,
    /// Whether the programs opened last are noted and offered.
    recent: bool,
    /// What the mouse wheel has moved and did not add up to a row yet.
    wheel: f32,
    /// The open menu of a program, where, and what closes it.
    menu: Option<menu::Menu>,
    /// The command of the strip that was clicked once and waits for a second click.
    confirming: Option<Power>,
    /// The strip is unfolded, and since when it last changed (it fans out and folds with an animation).
    power_open: (bool, Instant),
    /// The one just closed, while it fades.
    old_menu: Option<menu::Menu>,
    _subscriptions: Vec<Subscription>,
}

impl Launcher {
    fn new(shared: Shared, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Shared { programs, thumbs, files, wake } = shared;
        let config = config::Config::load(&config::file()).0;
        let general = config.general;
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
        Theme::update(cx, |theme| {
            theme.colors.background = gpui::transparent_black();
            // The window is bigger than the bar: no outline around the transparent part.
            theme.window_border = gpui::transparent_black();
            theme.window_radius = px(0.0);
        });
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search programs", "Buscar programas")));
        input.update(cx, |input, cx| input.focus(window, cx));
        let view = cx.entity().downgrade();
        let runner = view.clone();
        let subscriptions = vec![
            // Ctrl+Enter runs what is typed, like Win+R; with Shift too, as administrator.
            cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "enter" && event.keystroke.modifiers.control {
                    let admin = event.keystroke.modifiers.shift;
                    let _ = runner.update(cx, |this, cx| {
                        if this.menu.is_none() && this.run.is_some() {
                            this.run_typed(admin, window, cx);
                            cx.stop_propagation();
                        }
                    });
                }
            }),
            // With the options open, Tab and Esc close only them. Taken before any other binding: the menu
            // does not have Tab, and whoever had it moved the focus and the next Esc closed the launcher.
            cx.intercept_keystrokes(move |event, window, cx| {
                if matches!(event.keystroke.key.as_str(), "tab" | "escape") {
                    let _ = view.update(cx, |this, cx| {
                        if this.drop_menu() {
                            this.input.update(cx, |input, cx| input.focus(window, cx));
                            cx.stop_propagation();
                            cx.notify();
                        }
                    });
                }
            }),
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
        // `--query=text` opens it with that typed, for screenshots (see `--show`).
        let typed = std::env::args().find_map(|a| a.strip_prefix("--query=").map(str::to_owned)).unwrap_or_default();
        if !typed.is_empty() {
            input.update(cx, |input, cx| input.set_value(typed.clone(), window, cx));
        }
        let now = Instant::now();
        let animation = if animate { 0.18 } else { 0.0 };
        let mut launcher = Launcher { programs, thumbs, input, mode: Mode::Programs, switched: now - Duration::from_secs(1), files, search: None, wake, results: Vec::new(), selected: 0, dark, animation, opened: now, closing: None, grow: (0.0, now), query_waiting: false, listed: 0, none: false, first: 0, all: false, run: None, history: more::History::load(), recent: config.launcher.recent, wheel: 0.0, menu: None, confirming: None, power_open: (false, now - Duration::from_secs(1)), old_menu: None, _subscriptions: subscriptions };
        launcher.find(&typed);
        launcher
    }

    /// From 0 to 1 since `since`, easing out.
    fn progress(&self, since: Instant) -> f32 {
        let t = (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    /// Height of the results box right now.
    fn card_height(&self) -> f32 {
        let rows = self.results.len().min(SHOWN) + usize::from(self.indexing() || self.none);
        let hint = if self.has_hint() { HINT } else { 0.0 };
        let target = if rows == 0 && hint == 0.0 { 0.0 } else { rows as f32 * ROW + FRAME + hint };
        let (from, since) = self.grow;
        from + (target - from) * self.progress(since)
    }

    /// Some result is a program: it has a menu.
    fn has_options(&self) -> bool {
        self.mode == Mode::Programs && self.results.iter().any(|h| matches!(h.extra, Some(Extra::Program(_))))
    }

    /// Whether there is a line of keys under the results.
    fn has_hint(&self) -> bool {
        self.has_options() || self.run.is_some()
    }

    /// Every program in place of the suggestions.
    fn show_all(&mut self, cx: &mut Context<Self>) {
        let from = self.card_height();
        self.results = every(&self.programs.lock().unwrap());
        (self.all, self.first, self.selected) = (true, 0, 0);
        self.grow = (from, Instant::now());
        cx.notify();
    }

    /// Notes a program opened from here, unless that is turned off.
    fn opened(&mut self, id: &str) {
        if self.recent {
            self.history.opened(id);
            self.history.save();
        }
    }

    /// Runs what is typed, as Win+R would.
    fn run_typed(&mut self, admin: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = &self.run else {
            return;
        };
        more::shell_execute(if admin { "runas" } else { "open" }, run.file.as_ref(), &run.args);
        self.close(window, cx);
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
        self.confirming = None;
        self.power_open = (false, Instant::now() - Duration::from_secs(1));
        (self.all, self.first, self.selected, self.run) = (false, 0, 0, None);
        match self.mode {
            Mode::Programs => {
                self.results = match query.trim().is_empty() {
                    true => home(&self.programs.lock().unwrap(), &self.history, self.recent),
                    false => matching(&self.programs.lock().unwrap(), query).into_iter().map(hit).collect(),
                };
                self.run = more::command(query);
                // Nothing found but it can be run: it shows as the result, so it is seen and `Enter` runs it.
                if let Some(run) = self.run.as_ref().filter(|_| self.results.is_empty()) {
                    let icon = if Path::new(&run.file).is_dir() { Lucide::FolderOpen } else { Lucide::SquareTerminal };
                    self.results.push(Hit { name: query.trim().to_owned(), detail: Some(tr("Run", "Ejecutar").to_owned()), icon: Some(Icon::Badge(icon, theme::BADGE_MOON)), extra: Some(Extra::Run), ..Default::default() });
                }
                self.none = false;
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
        // The list of programs arrived after opening.
        if self.mode == Mode::Programs && self.results.is_empty() && self.input.read(cx).value().is_empty() && !self.programs.lock().unwrap().is_empty() {
            self.find("");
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
                ..Default::default()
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
        self.first = self.first.clamp((index + 1).saturating_sub(SHOWN), index);
        cx.notify();
    }

    /// The mouse wheel moves what is in sight; the chosen one stays inside it.
    fn scroll(&mut self, by: f32, cx: &mut Context<Self>) {
        self.wheel -= by;
        let rows = (self.wheel / ROW).trunc();
        self.wheel -= rows * ROW;
        let last = self.results.len().saturating_sub(SHOWN);
        self.first = self.first.saturating_add_signed(rows as isize).min(last);
        self.selected = self.selected.clamp(self.first, self.first + SHOWN - 1);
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

    /// Closes the menu, which leaves fading. True if there was one.
    fn drop_menu(&mut self) -> bool {
        let Some(mut menu) = self.menu.take() else { return false };
        menu.close();
        self.old_menu = Some(menu);
        true
    }

    /// What the Start menu offers on a right click on a program.
    fn open_menu(&mut self, index: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(index).filter(|_| self.mode == Mode::Programs).cloned() else {
            return;
        };
        let Some(Extra::Program(id)) = hit.extra.clone() else {
            return;
        };
        self.select(index, cx);
        let view = cx.entity().downgrade();
        let danger = theme::palette(self.dark).danger;
        let pinned = self.history.pinned.contains(&id);
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            type Choose = Box<dyn Fn(&mut Launcher, &mut Window, &mut Context<Launcher>)>;
            let item = |icon: Lucide, label: &'static str, color: Option<u32>, run: Choose| {
                let view = view.clone();
                PopupMenuItem::element(move |_, _| {
                    let row = div().flex().items_center().w_full().gap(px(12.0)).py(px(3.0));
                    row.when_some(color, |d, c| d.text_color(rgb(c))).child(lucide(icon, 15.0)).child(label)
                })
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| run(this, window, cx));
                })
            };
            let (shell, chosen, pin) = (hit.path.clone(), id.clone(), id.clone());
            let (pin_icon, pin_label) = match pinned {
                true => (Lucide::PinOff, tr("Unpin", "Desanclar")),
                false => (Lucide::Pin, tr("Pin", "Anclar")),
            };
            let mut menu = menu
                .min_w(px(230.0))
                .item(item(Lucide::ExternalLink, tr("Open", "Abrir"), None, Box::new(move |this, window, cx| {
                    this.opened(&chosen);
                    open_program(&shell);
                    this.close(window, cx);
                })))
                .item(item(pin_icon, pin_label, None, Box::new(move |this, window, cx| {
                    this.history.toggle_pin(&pin);
                    this.history.save();
                    if this.input.read(cx).value().is_empty() {
                        this.find("");
                    }
                    this.input.update(cx, |input, cx| input.focus(window, cx));
                    cx.notify();
                })));
            // Only for programs with a file of their own: the Store ones offer neither.
            if let Some(target) = hit.target.clone() {
                let (shell, file) = (hit.path.clone(), target.clone());
                menu = menu
                    .item(item(Lucide::Shield, tr("Run as administrator", "Ejecutar como administrador"), None, Box::new(move |this, window, cx| {
                        run_as_admin(&shell, &file);
                        this.close(window, cx);
                    })))
                    .item(item(Lucide::FolderOpen, tr("Open file location", "Abrir ubicación del archivo"), None, Box::new(move |this, window, cx| {
                        let _ = std::env::current_exe().and_then(|exe| Command::new(exe).arg(&target).spawn());
                        this.close(window, cx);
                    })));
            }
            menu.item(item(Lucide::Trash2, tr("Uninstall", "Desinstalar"), Some(danger), Box::new(|this, window, cx| {
                open_uninstall();
                this.close(window, cx);
            })))
        });
        let closed = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.drop_menu();
            this.input.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
        });
        gpui::Focusable::focus_handle(&menu, cx).focus(window, cx);
        self.menu = Some(menu::Menu::new(menu, at, closed));
        cx.notify();
    }

    /// The menu of the chosen program, from the keyboard: beside its row and with the first entry chosen,
    /// so `Enter` works right away.
    fn open_chosen_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = MARGIN + TABS + GAP + BAR + GAP + 6.0 + (self.selected.saturating_sub(self.first) as f32 + 0.5) * ROW;
        let at = point(window.viewport_size().width / 2.0, px(row));
        self.open_menu(self.selected, at, window, cx);
        if self.menu.is_some() {
            // Once the menu has been drawn, it gets the key.
            window.on_next_frame(|window, _| {
                window.on_next_frame(|window, cx| {
                    if let Ok(down) = Keystroke::parse("down") {
                        window.dispatch_keystroke(down, cx);
                    }
                });
            });
        }
    }

    /// The strip is offered with nothing typed, in the programs tab and not over the list of every program.
    fn has_power_strip(&self, cx: &App) -> bool {
        self.mode == Mode::Programs && !self.all && self.input.read(cx).value().is_empty()
    }

    /// The one chip that unfolds the others, or folds them again.
    fn toggle_power(&mut self, cx: &mut Context<Self>) {
        self.power_open = (!self.power_open.0, Instant::now());
        self.confirming = None;
        cx.notify();
    }

    /// A click on the strip: the commands that ask twice (as `Enter` does) wait for a second click.
    fn run_power(&mut self, power: Power, window: &mut Window, cx: &mut Context<Self>) {
        if power.warning().is_some() && self.confirming != Some(power) {
            self.confirming = Some(power);
            cx.notify();
            return;
        }
        power.run();
        self.close(window, cx);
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
        } else if hit.extra == Some(Extra::Run) {
            self.run_typed(false, window, cx);
            return;
        } else if hit.extra == Some(Extra::All) {
            self.show_all(cx);
            return;
        } else if let Some(Extra::Setting(page)) = hit.extra {
            open_page(page);
        } else if self.mode == Mode::Files {
            if opener::open(&hit.path).is_ok() {
                crate::recent::note(&hit.path);
            }
        } else {
            open_program(&hit.path);
            if let Some(Extra::Program(id)) = hit.extra.clone() {
                self.opened(&id);
            }
        }
        self.close(window, cx);
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.receive(cx);
        // The list of programs is read on another thread (about a second): what was typed before it arrived found nothing.
        let known = self.programs.lock().unwrap().len();
        if known != self.listed {
            self.listed = known;
            if self.mode == Mode::Programs {
                let typed = self.input.read(cx).value().to_string();
                self.find(&typed);
            }
        }
        let p = theme::palette(self.dark);
        // It comes in moving down and appearing; it leaves the other way round.
        let shown = match self.closing {
            // Accelerating: easing out (as on entry) put almost all of the fade in the first frames.
            Some(since) => 1.0 - (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0).powi(2),
            None => self.progress(self.opened),
        };
        let moving = self.closing.is_some() || self.opened.elapsed().as_secs_f32() < self.animation || self.grow.1.elapsed().as_secs_f32() < self.animation || self.switched.elapsed().as_secs_f32() < self.animation || self.power_open.1.elapsed().as_secs_f32() < self.animation;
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
        for (i, hit) in self.results.clone().into_iter().enumerate().skip(self.first).take(SHOWN) {
            let chosen = i == self.selected;
            let thumb = extras::has_thumbnail(&hit.path).then(|| self.thumbs.borrow_mut().get(&hit.path)).flatten();
            // The computer commands are chosen in the color of their own drawing, not in the accent.
            let command = hit.power.filter(|_| chosen).map(|c| c.badge().0);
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
                    .map(|r| match (chosen, command) {
                        (true, Some(color)) => r.bg(rgb(tint(color, p.chrome))),
                        (true, None) => r.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                        (false, _) => r.hover(|s| s.bg(rgb(p.hover))),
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
                    .when_some(hit.tag, |r, tag| r.child(lucide(tag, 13.0).flex_none().opacity(0.65)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.launch(i, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| this.open_menu(i, event.position, window, cx))),
            );
        }
        if self.has_hint() {
            // Drawn as keys of the keyboard.
            let key = |name: &'static str| div().px(px(6.0)).py(px(1.0)).rounded(px(theme::round(5.0))).bg(rgb(p.field)).border_1().border_color(rgb(p.line)).child(name);
            let hint = |keys: &[&'static str], what: &'static str| div().flex().items_center().gap(px(5.0)).children(keys.iter().map(|k| key(k))).child(what);
            let count = self.all.then(|| format!("{} / {}", self.selected + 1, self.results.len()));
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(14.0))
                    .h(px(HINT))
                    .px(px(10.0))
                    .text_size(px(11.0))
                    .text_color(rgb(p.dim))
                    .child(div().flex_1().children(count))
                    .when(self.run.is_some(), |d| {
                        // Alone on the list, `Enter` is enough.
                        let alone = self.results.first().is_some_and(|h| h.extra == Some(Extra::Run));
                        d.child(hint(if alone { &["Enter"] } else { &["Ctrl", "Enter"] }, tr("Run", "Ejecutar")))
                    })
                    .when(self.has_options(), |d| d.child(hint(&["Tab"], tr("Options", "Opciones")))),
            );
        }
        let height = self.card_height();
        let strip = self.has_power_strip(cx).then(|| {
            // 0 folded, 1 unfolded: the chips grow out of the one at the end and fade in.
            let moved = self.progress(self.power_open.1);
            let unfolded = if self.power_open.0 { moved } else { 1.0 - moved };
            // Each chip is named with the word that finds it in this language ("Apagar", "Shut down").
            // The chip that unfolds them stays in the middle, under the mouse: the ones used most are next to it
            // (shut down, then restart, then lock...), the rarest at the far sides.
            let left = [Power::Hibernate, Power::Sleep, Power::Restart];
            let right = [Power::ShutDown, Power::Lock, Power::SignOut];
            let chip = |c: Power| {
                let asked = self.confirming == Some(c);
                let name = if asked { tr("Confirm", "Confirmar") } else { c.label() };
                let group = format!("power-{}", c as usize);
                let (color, _) = c.badge();
                div()
                    .id(("power", c as usize))
                    .group(group.clone())
                    .role(Role::Button)
                    .aria_label(c.label())
                    .flex()
                    // Each takes what its name needs plus an equal share of what is left: "Cerrar sesión" is longer.
                    .flex_auto()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .h(px(POWER))
                    .px(px(8.0))
                    .rounded(px(theme::round(10.0)))
                    .border_1()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .opacity(unfolded)
                    .text_size(px(11.0))
                    .map(|t| match asked {
                        true => t.bg(rgb(tint(c.badge().0, p.chrome))).border_color(rgb(c.badge().0)).text_color(rgb(p.text)),
                        false => t.bg(rgb(p.chrome)).border_color(rgb(p.line)).text_color(rgb(p.dim)).hover(move |s| s.bg(rgb(tint(color, p.chrome))).border_color(rgb(color)).text_color(rgb(p.text))),
                    })
                    .child(lucide(c.icon(), 14.0).group_hover(group, move |s| s.text_color(rgb(color))))
                    .child(name)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.run_power(c, window, cx)))
            };
            // No gap between the three pieces while folded: the chip would not be in the middle by what the gaps add up to.
            let gap = 4.0 * unfolded;
            let side = || div().flex().flex_1().min_w_0().gap(px(4.0)).overflow_hidden();
            // The same chip in the middle: power while folded, a cross to fold them again.
            let open = self.power_open.0;
            let toggle = div()
                .id("power-toggle")
                .role(Role::Button)
                .aria_label(if open { tr("Hide power commands", "Ocultar comandos de energía") } else { tr("Power commands", "Comandos de energía") })
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(POWER))
                .rounded(px(theme::round(10.0)))
                .border_1()
                .bg(rgb(p.chrome))
                .border_color(rgb(p.line))
                .text_color(rgb(p.dim))
                .hover(move |s| s.text_color(rgb(p.text)))
                .child(lucide(if open { Lucide::X } else { Lucide::Power }, 14.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.toggle_power(cx)));
            // In the middle: the strip widens to both sides.
            let wide = POWER + (WIDTH - POWER) * unfolded;
            div().flex().flex_none().w(px(WIDTH)).justify_center().occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(div().flex().flex_none().w(px(wide)).child(side().mr(px(gap)).children(left.into_iter().filter(|_| unfolded > 0.0).map(chip))).child(toggle).child(side().ml(px(gap)).children(right.into_iter().filter(|_| unfolded > 0.0).map(chip))))
        });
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
            // Out of the list of every program first; then the launcher.
            .capture_action(cx.listener(|this, _: &Escape, window, cx| match this.all {
                true => {
                    let query = this.input.read(cx).value().to_string();
                    this.find(&query);
                    cx.notify();
                }
                false => this.close(window, cx),
            }))
            // Tab (which the text field calls indent) or Shift+F10: the options of the chosen program.
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.open_chosen_menu(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &ShowContextMenu, window, cx| {
                this.open_chosen_menu(window, cx);
                cx.stop_propagation();
            }))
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
            .when(height > 1.0, |d| {
                let scroll = cx.listener(|this, event: &ScrollEvent, _, cx| this.scroll(f32::from(event.delta.pixel_delta(px(ROW)).y), cx));
                d.child(panel().h(px(height)).on_scroll(scroll).child(list))
            })
            .children(strip)
            .children(self.menu.as_ref().or(self.old_menu.as_ref()).and_then(|menu| menu.element(window)))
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

/// The screen the mouse pointer is on.
#[cfg(not(windows))]
fn cursor_display(_: &App) -> Option<Rc<dyn gpui::PlatformDisplay>> {
    // Wayland does not tell where the pointer is: the compositor puts the bar on the screen in use.
    None
}

#[cfg(windows)]
fn cursor_display(cx: &App) -> Option<Rc<dyn gpui::PlatformDisplay>> {
    let monitor = extras::cursor_monitor()?;
    // On Windows GPUI names each display by its handle.
    cx.displays().into_iter().find(|d| u64::from(d.id()) == monitor as u64)
}

/// A floating window on Windows. On Linux a layer of the compositor: it comes over everything, takes no frame and
/// is placed from the top edge, which a normal window cannot ask for on Wayland.
fn bar_kind(top: Pixels) -> WindowKind {
    #[cfg(windows)]
    {
        let _ = top;
        WindowKind::PopUp
    }
    #[cfg(not(windows))]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        WindowKind::LayerShell(LayerShellOptions {
            namespace: "talis-launcher".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP,
            margin: Some((top, px(0.0), px(0.0), px(0.0))),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        })
    }
}

/// Opens the bar; if it was already open, closes it.
fn toggle(open: &Open, shared: &Shared, cx: &mut App) {
    let previous = open.borrow_mut().take();
    // If it had already closed itself (Esc or click outside), `update` fails and a new one is opened.
    if let Some(window) = previous
        && window.update(cx, |_, window, _| window.remove_window()).is_ok()
    {
        return;
    }
    // The monitor chosen in Settings, if it is still connected; otherwise the one in use.
    let chosen = config::Config::load(&config::file()).0.launcher.screen;
    let display = crate::screens::find(cx, &chosen).or_else(|| cursor_display(cx)).or_else(|| cx.primary_display());
    let screen = display.as_ref().map_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0))), |d| d.bounds());
    let window_size = size(px(WIDTH + MARGIN * 2.0), px(HEIGHT));
    let origin = point(screen.origin.x + (screen.size.width - window_size.width) / 2.0, screen.origin.y + screen.size.height * 0.22 - px(MARGIN));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, window_size))),
        display_id: display.map(|d| d.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        // On the way out it no longer has focus, and GPUI would limit the animation to 30 fps.
        inactive_frame_interval: None,
        titlebar: None,
        kind: bar_kind(origin.y),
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
            #[cfg(windows)]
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
    // `--show` opens it at once and without the shortcut or the single-instance claim: for screenshots and checking
    // the look while the installed launcher keeps running.
    let show = std::env::args().any(|a| a == "--show");
    // Only one: a second process could not register the combination.
    if !show && !system::claim("Talis Files-launcher") {
        return;
    }
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).with_quit_mode(QuitMode::Explicit).run(move |cx: &mut App| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        let (pressed, mut presses) = unbounded();
        let (wake, mut woken) = unbounded();
        if show {
            let _ = pressed.unbounded_send(());
        } else {
            tray::listen(pressed);
        }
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
        let programs: Vec<Program> = ["Sticky notes", "Cámara", "Notion", "Visual Studio Code"].map(|n| Program { name: n.into(), id: n.into(), target: String::new() }).into();
        let names = |q| {
            matching(&programs, q)
                .into_iter()
                .map(|found| match found {
                    Found::Program(p) => p.name,
                    Found::Power(c) => format!("{c:?}"),
                    Found::Setting(i) => more::SETTINGS[i].0.to_owned(),
                })
                .collect::<Vec<_>>()
        };
        // A program goes before a setting that starts the same.
        assert_eq!(names("not"), ["Notion", "Notifications", "Sticky notes"]);
        assert_eq!(names("camara"), ["Cámara", "Privacy and security"]);
        assert_eq!(names("vsc"), ["Visual Studio Code"]);
        assert!(names("  ").is_empty() && names("zzz").is_empty());
        // Both languages find the computer commands, and a program that matches as well goes first.
        for (query, command) in [("shutdown", "ShutDown"), ("apag", "ShutDown"), ("reinic", "Restart"), ("lock", "Lock"), ("suspender", "Sleep")] {
            assert_eq!(names(query), [command], "{query}");
        }
        assert_eq!(names("s"), ["Sticky notes", "Visual Studio Code"]);
        let locks = [Program { name: "Lockdown".into(), id: "l".into(), target: String::new() }];
        assert!(matches!(&matching(&locks, "lock")[..], [Found::Program(_), Found::Power(Power::Lock)]));
        for (query, expected) in [("wifi", "Wi-Fi"), ("resolucion", "Display"), ("sonido", "Sound"), ("cerrar ses", "SignOut"), ("hibern", "Hibernate")] {
            assert_eq!(names(query), [expected], "{query}");
        }
        // The name of the file finds the program, whatever it is called.
        let (target, typed) = if cfg!(windows) { (r"C:\Windows\System32\cmd.exe", "cmd") } else { ("/usr/bin/gnome-terminal", "gnome-term") };
        let prompt = [Program { name: "Símbolo del sistema".into(), id: "p".into(), target: target.into() }];
        assert!(matches!(&matching(&prompt, typed)[..], [Found::Program(_)]));
    }

    #[test]
    fn with_nothing_typed_pinned_and_recent_are_offered() {
        let programs: Vec<Program> = ["a", "b", "c"].map(|n| Program { name: n.into(), id: n.into(), target: String::new() }).into();
        let history = more::History { pinned: vec!["c".into()], recent: vec!["a".into(), "c".into(), "gone".into()] };
        let hits = home(&programs, &history, true);
        assert_eq!(hits.iter().map(|h| h.name.as_str()).take(2).collect::<Vec<_>>(), ["c", "a"]);
        assert_eq!((hits.len(), &hits[2].extra), (3, &Some(Extra::All)));
        // With the recent ones turned off, only the pinned.
        assert_eq!(home(&programs, &history, false).len(), 2);
    }

    /// In a window that is never shown; nothing is really run.
    #[gpui::test]
    fn what_is_typed_runs_with_ctrl_enter(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (wake, _woken) = unbounded();
        let shared = Shared { programs: Programs::default(), thumbs: Rc::new(RefCell::new(extras::Thumbs::new(Wake(wake.clone())))), files: Files::default(), wake: Wake(wake) };
        let launcher = Rc::new(RefCell::new(None));
        let made = launcher.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Launcher::new(shared, window, cx));
            *made.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = launcher.borrow().clone().unwrap();
        for (keys, verb) in [("ctrl-enter", "open"), ("ctrl-shift-enter", "runas"), ("enter", "open")] {
            view.update(cx, |this, cx| {
                this.closing = None;
                this.find(if cfg!(windows) { "regedit" } else { "uname" });
                cx.notify();
            });
            cx.run_until_parked();
            // With no program found, what was typed is the result.
            assert_eq!(view.read_with(cx, |this, _| this.results[0].extra.clone()), Some(Extra::Run));
            cx.simulate_keystrokes(keys);
            let asked = more::ASKED.take();
            assert_eq!(asked.len(), 1, "{keys}: {asked:?}");
            assert!(asked[0].starts_with(verb) && asked[0].to_lowercase().contains(if cfg!(windows) { "regedit.exe" } else { "/uname" }), "{keys}: {asked:?}");
        }
    }

    #[test]
    fn a_chosen_command_reads_well_in_both_themes() {
        for dark in [true, false] {
            let p = theme::palette(dark);
            for command in Power::ALL {
                let row = tint(command.badge().0, p.chrome);
                assert!(theme::contrast(p.text, row) >= 4.5, "{command:?} dark={dark}");
            }
        }
    }

    /// In a window that is never shown.
    #[gpui::test]
    fn tab_and_esc_close_only_the_options(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (wake, _woken) = unbounded();
        let shared = Shared { programs: Programs::default(), thumbs: Rc::new(RefCell::new(extras::Thumbs::new(Wake(wake.clone())))), files: Files::default(), wake: Wake(wake) };
        let launcher = Rc::new(RefCell::new(None));
        let made = launcher.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Launcher::new(shared, window, cx));
            *made.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = launcher.borrow().clone().unwrap();
        view.update(cx, |this, cx| {
            this.results = vec![Hit { name: "Notes".into(), extra: Some(Extra::Program("notes".into())), ..Default::default() }];
            cx.notify();
        });
        cx.run_until_parked();
        let state = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |this, _| (this.menu.is_some(), this.closing.is_some()));
        for close in ["tab", "escape"] {
            cx.simulate_keystrokes("tab");
            assert_eq!(state(cx), (true, false), "tab opens");
            cx.simulate_keystrokes(close);
            assert_eq!(state(cx), (false, false), "{close} closes the options only");
        }
        // And with nothing open Esc closes the launcher, as always.
        cx.simulate_keystrokes("escape");
        assert_eq!(state(cx), (false, true));
    }

    #[test]
    fn installed_programs_have_icons() {
        #[cfg(windows)]
        {
            #[link(name = "ole32")]
            unsafe extern "system" {
                fn OleInitialize(reserved: *mut std::ffi::c_void) -> i32;
            }
            unsafe { OleInitialize(std::ptr::null_mut()) };
        }
        let programs = installed();
        assert!(programs.len() > 5, "{}", programs.len());
        let with_icon = programs.iter().take(10).filter(|p| extras::shell_icon(&p.shell_path()).is_some()).count();
        // Some programs of a Linux menu name an icon the theme does not have.
        assert!(with_icon >= if cfg!(windows) { 8 } else { 6 }, "{with_icon} of 10");
    }
}

#[cfg(test)]
mod menu_tests {
    use gpui::{Context, Modifiers, MouseButton, Render, Window, div, point, prelude::*, px};
    use gpui_component::menu::PopupMenuItem;
    use talis_shared::menu::AnimatedMenu as _;

    #[derive(Default)]
    struct Nested {
        built: std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>,
    }

    impl Render for Nested {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let entry = |built: std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>, name: &'static str| {
                move |menu: gpui_component::menu::PopupMenu, _: &mut Window, _: &mut Context<gpui_component::menu::PopupMenu>| {
                    built.borrow_mut().push(name);
                    menu.item(PopupMenuItem::new(name))
                }
            };
            let inner = div().id("inner").size(px(100.0)).animated_menu("inner-menu", entry(self.built.clone(), "inner"));
            div().id("outer").size(px(300.0)).child(inner).animated_menu("outer-menu", entry(self.built.clone(), "outer"))
        }
    }

    /// In a window that is never shown: a right press opens one menu, the innermost.
    #[gpui::test]
    fn the_innermost_menu_wins(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        talis_shared::controls::set_animated(false);
        let built = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = built.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Nested { built: seen });
        cx.run_until_parked();
        for (at, expected) in [(50.0, "inner"), (200.0, "outer")] {
            cx.simulate_mouse_down(point(px(at), px(at)), MouseButton::Right, Modifiers::default());
            cx.run_until_parked();
            assert_eq!(built.borrow_mut().drain(..).collect::<Vec<_>>(), [expected]);
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
    }
}
