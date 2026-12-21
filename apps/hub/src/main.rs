//! Talis: one portable window that installs and updates the programs of the suite, and replaces itself.

// No console window (on Windows).
#![windows_subsystem = "windows"]

use talis_shared::window::WindowArea as _;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, atomic::{AtomicU8, Ordering::Relaxed}},
    time::Duration,
};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight,
    KeyDownEvent, Role, SharedString, Stateful, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use talis_shared::{
    i18n::{tr, trf},
    install::install_dir,
    theme::{self, Lucide, Palette, lucide},
    update::{self, Release, Source},
};

/// What a file is called on each system: the installer on Windows, the program itself on Linux.
const fn named(windows: &'static str, linux: &'static str) -> &'static str {
    if cfg!(windows) { windows } else { linux }
}

struct Program {
    /// The start of its release tags.
    app: &'static str,
    /// Also its folder and its "Installed apps" entry.
    name: &'static str,
    setup: &'static str,
    exe: &'static str,
    icon: Lucide,
    about: (&'static str, &'static str),
}

/// A new program of the suite is added here, and a new version of this one published.
const CATALOG: &[Program] = &[
    Program { app: "files", name: "Talis Files", setup: named("TalisFiles-Setup.exe", "TalisFiles-linux-x86_64"), exe: named("talis-files.exe", "talis-files"), icon: Lucide::FolderOpen, about: ("File explorer with tabs, previews and a launcher", "Explorador con pestañas, vistas previas y launcher") },
    Program { app: "shot", name: "Talis Shot", setup: named("TalisShot-Setup.exe", "TalisShot-linux-x86_64"), exe: named("talis-shot.exe", "talis-shot"), icon: Lucide::Crop, about: ("Screenshots you can draw on", "Capturas de pantalla para dibujar encima") },
    Program { app: "replay", name: "Talis Replay", setup: named("TalisReplay-Setup.exe", "TalisReplay-linux-x86_64"), exe: named("talis-replay.exe", "talis-replay"), icon: Lucide::Rewind, about: ("Saves what just happened on screen", "Guarda lo que acaba de pasar en la pantalla") },
    Program { app: "notes", name: "Talis Notes", setup: named("TalisNotes-Setup.exe", "TalisNotes-linux-x86_64"), exe: named("talis-notes.exe", "talis-notes"), icon: Lucide::NotebookPen, about: ("Notes in markdown and plain text", "Notas en markdown y texto plano") },
];

const ME: Source = Source { app: "hub", asset: named("Talis.exe", "Talis-linux-x86_64"), version: env!("CARGO_PKG_VERSION") };

/// Where the progress goes past the download: it is being installed.
const INSTALLING: u8 = 101;

#[derive(Default)]
struct Item {
    latest: Option<Release>,
    installed: Option<String>,
    error: Option<SharedString>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Status {
    Missing,
    Outdated,
    Current,
}

fn status(installed: Option<&str>, latest: Option<&str>) -> Status {
    match (installed, latest) {
        (None, _) => Status::Missing,
        (Some(have), Some(new)) if update::numbers(new) > update::numbers(have) => Status::Outdated,
        _ => Status::Current,
    }
}

/// The installed version, from the file its installer left, if the program is really there.
#[cfg(not(windows))]
fn installed(program: &Program) -> Option<String> {
    let dir = install_dir(program.name).ok().filter(|dir| dir.join(program.exe).is_file())?;
    talis_shared::install::installed_version(&dir).filter(|v| update::numbers(v).is_some())
}

/// The installed version, from "Installed apps", if the program is really there.
#[cfg(windows)]
fn installed(program: &Program) -> Option<String> {
    use std::os::windows::process::CommandExt as _;
    install_dir(program.name).ok().filter(|dir| dir.join(program.exe).is_file())?;
    let key = format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{}", program.name);
    let out = Command::new("reg.exe").args(["query", &key, "/v", "DisplayVersion"]).creation_flags(0x0800_0000).output().ok()?;
    String::from_utf8_lossy(&out.stdout).split_whitespace().last().filter(|v| update::numbers(v).is_some()).map(str::to_owned)
}

fn temp() -> PathBuf {
    std::env::temp_dir().join(format!("talis-hub-{}", std::process::id()))
}

/// Downloads and installs: a new one through its own installer, so its options are chosen there.
fn install(release: &Release, fresh: bool, progress: &AtomicU8) -> io::Result<()> {
    let dir = temp();
    let done = update::download(release, &dir, |p| progress.store(p, Relaxed)).and_then(|file| {
        progress.store(INSTALLING, Relaxed);
        let mut command = Command::new(file);
        match (fresh, cfg!(windows)) {
            (false, _) => drop(command.arg("--update")),
            // Windows opens its installer by the file's name; here it is asked for.
            (true, false) => drop(command.arg("--setup")),
            (true, true) => {}
        }
        match command.status()?.success() {
            true => Ok(()),
            false => Err(io::Error::other(tr("installation failed", "no se pudo instalar"))),
        }
    });
    let _ = fs::remove_dir_all(dir);
    done
}

/// Puts `new` where `me` is. A running .exe cannot be overwritten, but it can be set aside.
fn swap(new: &Path, me: &Path) -> io::Result<()> {
    let old = me.with_extension("old");
    let _ = fs::remove_file(&old);
    fs::rename(me, &old)?;
    fs::copy(new, me).map(drop).inspect_err(|_| {
        let _ = fs::rename(&old, me);
    })
}

/// Replaces this file with the release and opens it.
fn replace_myself(release: &Release, progress: &AtomicU8) -> io::Result<()> {
    let me = std::env::current_exe()?;
    let dir = temp();
    let done = update::download(release, &dir, |p| progress.store(p, Relaxed)).and_then(|new| swap(&new, &me));
    let _ = fs::remove_dir_all(dir);
    done?;
    Command::new(me).spawn().map(drop)
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Checking,
    Myself,
    Program(usize),
}

struct Hub {
    items: Vec<Item>,
    busy: Option<Task>,
    /// What is left of "install all".
    queue: Vec<usize>,
    progress: Arc<AtomicU8>,
    /// Why the releases could not be read, or this program could not replace itself.
    problem: Option<SharedString>,
    focus: FocusHandle,
}

impl Hub {
    fn status(&self, i: usize) -> Status {
        let item = &self.items[i];
        status(item.installed.as_deref(), item.latest.as_ref().map(|r| r.version.as_str()))
    }

    /// Those with something to install or update.
    fn pending(&self) -> Vec<usize> {
        (0..CATALOG.len()).filter(|&i| self.status(i) != Status::Current && self.items[i].latest.is_some()).collect()
    }

    /// Runs `work` off the window thread and redraws while it lasts, so its progress is seen.
    fn run<T: Send + 'static>(&mut self, task: Task, work: impl FnOnce(&AtomicU8) -> T + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.busy = Some(task);
        self.progress.store(0, Relaxed);
        let progress = self.progress.clone();
        let work = cx.background_executor().spawn(async move { work(&progress) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                then(this, result, cx);
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let busy = this.update(cx, |this, cx| {
                    cx.notify();
                    this.busy.is_some()
                });
                if !busy.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Reads what is published and what is installed; first of all, whether this program is old.
    fn check(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        let work = |_: &AtomicU8| {
            let releases = update::fetch()?;
            let me = update::parse(&releases, &ME);
            let programs: Vec<_> = CATALOG
                .iter()
                .map(|p| (update::parse(&releases, &Source { app: p.app, asset: p.setup, version: "0.0.0" }), installed(p)))
                .collect();
            io::Result::Ok((me, programs))
        };
        self.run(Task::Checking, work, |this, result, cx| match result {
            Ok((me, programs)) => {
                for (item, (latest, installed)) in this.items.iter_mut().zip(programs) {
                    *item = Item { latest, installed, error: None };
                }
                if let Some(release) = me {
                    this.update_myself(release, cx);
                }
            }
            Err(e) => {
                for (item, program) in this.items.iter_mut().zip(CATALOG) {
                    item.installed = installed(program);
                }
                this.problem = Some(e.to_string().into());
            }
        }, cx);
    }

    fn update_myself(&mut self, release: Release, cx: &mut Context<Self>) {
        self.run(Task::Myself, move |progress| replace_myself(&release, progress), |this, result, cx| match result {
            Ok(()) => cx.quit(),
            Err(e) => this.problem = Some(trf!("Could not update Talis: {e}", "No se pudo actualizar Talis: {e}").into()),
        }, cx);
    }

    /// The next of the queue, one at a time.
    fn next(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.queue.is_empty() {
            return;
        }
        let i = self.queue.remove(0);
        let Some(release) = self.items[i].latest.clone() else { return };
        let fresh = self.status(i) == Status::Missing;
        self.items[i].error = None;
        self.run(Task::Program(i), move |progress| install(&release, fresh, progress), move |this, result, cx| {
            this.items[i].installed = installed(&CATALOG[i]);
            this.items[i].error = result.err().map(|e| e.to_string().into());
            this.next(cx);
        }, cx);
    }

    fn start(&mut self, which: Vec<usize>, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            self.queue = which;
            self.next(cx);
        }
    }

    fn open(&mut self, i: usize, cx: &mut Context<Self>) {
        let program = &CATALOG[i];
        let opened = install_dir(program.name).and_then(|dir| Command::new(dir.join(program.exe)).spawn());
        self.items[i].error = opened.err().map(|e| e.to_string().into());
        cx.notify();
    }

    fn row(&self, i: usize, p: &Palette, animated: bool, cx: &mut Context<Self>) -> AnyElement {
        let (program, item) = (&CATALOG[i], &self.items[i]);
        let status = self.status(i);
        let latest = item.latest.as_ref().map(|r| r.version.clone());
        let versions = match (&item.installed, &latest) {
            _ if self.busy == Some(Task::Checking) => tr("Checking…", "Buscando…").to_owned(),
            (Some(have), Some(new)) if status == Status::Outdated => trf!("{have} installed, {new} available", "{have} instalada, {new} disponible"),
            (Some(have), _) => trf!("{have} installed", "{have} instalada"),
            (None, Some(new)) => trf!("Version {new}", "Versión {new}"),
            (None, None) => tr("Not available", "No disponible").to_owned(),
        };

        let working = self.busy == Some(Task::Program(i));
        let queued = self.queue.contains(&i);
        let action: AnyElement = if working || queued || self.busy == Some(Task::Checking) {
            div().into_any_element()
        } else {
            match status {
                Status::Current => button(("open", i), tr("Open", "Abrir"), false, true, p, cx.listener(move |this, _, _, cx| this.open(i, cx))).into_any_element(),
                _ if item.latest.is_none() => div().into_any_element(),
                _ => {
                    let label = if status == Status::Missing { tr("Install", "Instalar") } else { tr("Update", "Actualizar") };
                    button(("get", i), label, true, self.busy.is_none(), p, cx.listener(move |this, _, _, cx| this.start(vec![i], cx))).into_any_element()
                }
            }
        };

        let under = if working {
            let done = self.progress.load(Relaxed);
            let text = match done {
                INSTALLING if status == Status::Missing => tr("Waiting for its installer…", "Esperando a su instalador…").to_owned(),
                INSTALLING => tr("Installing…", "Instalando…").to_owned(),
                _ => trf!("Downloading {done}%", "Descargando {done}%"),
            };
            Some(bar(done, text, p, animated))
        } else if queued {
            Some(note(tr("Waiting…", "En espera…"), p.dim))
        } else {
            item.error.clone().map(|why| note(why, p.danger))
        };

        let row = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(10.0))
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(rgb(p.field))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(badge(program.icon, 44.0, p))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.0)).child(program.name))
                            .child(note(tr(program.about.0, program.about.1), p.dim))
                            .child(note(versions, if status == Status::Outdated { p.accent_text } else { p.dim })),
                    )
                    .child(action),
            )
            .children(under);

        // They arrive one after another.
        match animated {
            true => {
                let delay = i as f32 * 0.18;
                row.relative()
                    .with_animation(("row", i), Animation::new(Duration::from_millis(420)), move |row, t| {
                        let t = ((t - delay) / (1.0 - delay)).clamp(0.0, 1.0);
                        let eased = 1.0 - (1.0 - t).powi(3);
                        row.opacity(eased).top(px((1.0 - eased) * 12.0))
                    })
                    .into_any_element()
            }
            false => row.into_any_element(),
        }
    }
}

fn badge(icon: Lucide, side: f32, p: &Palette) -> Div {
    lucide(icon, side * 0.46)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px(side * 0.24))
        .bg(rgb(p.accent))
        .text_color(rgb(p.on_accent))
}

fn note(text: impl Into<SharedString>, color: u32) -> Div {
    div().text_size(px(12.0)).text_color(rgb(color)).child(text.into())
}

/// The download's bar; while installing there is no telling how far it is, so it slides.
fn bar(done: u8, text: String, p: &Palette, animated: bool) -> Div {
    let fill = div().absolute().top_0().h_full().rounded(px(3.0)).bg(rgb(p.accent));
    let fill = match done {
        INSTALLING if animated => fill
            .w(gpui::relative(0.3))
            .with_animation("slide", Animation::new(Duration::from_millis(1100)).repeat(), |d, t| d.left(gpui::relative(t * 1.3 - 0.3)))
            .into_any_element(),
        _ => fill.left_0().w(gpui::relative(f32::from(done.min(100)) / 100.0)).into_any_element(),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().relative().overflow_hidden().w_full().h(px(6.0)).rounded(px(3.0)).bg(rgb(p.track)).child(fill))
        .child(note(text, p.dim))
}

fn button(id: impl Into<gpui::ElementId>, label: &str, primary: bool, enabled: bool, p: &Palette, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let label: SharedString = label.to_owned().into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(32.0))
        .px(px(16.0))
        .rounded(px(8.0))
        .font_weight(FontWeight::SEMIBOLD)
        .map(|d| match primary {
            true => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
            false => d.bg(rgb(p.surface)).text_color(rgb(p.accent_text)),
        })
        .child(label)
        .map(|d| match enabled {
            true => d.hover(|s| s.opacity(0.85)).cursor_pointer().on_click(click),
            false => d.opacity(0.5),
        })
}

impl Render for Hub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
        let p = theme::palette(dark);
        let animated = theme::animations_enabled();

        let control = |id: &'static str, icon: Lucide, name: &'static str, area: WindowControlArea| {
            lucide(icon, 17.5).id(id).role(Role::Button).aria_label(name).flex().items_center().justify_center().w(px(46.0)).h(px(40.0)).window_area(area)
        };
        let top = div()
            .flex()
            .flex_none()
            .h(px(40.0))
            .child(div().flex_1().h_full().window_area(WindowControlArea::Drag))
            .child(control("min", Lucide::Minus, tr("Minimize", "Minimizar"), WindowControlArea::Min).hover(|s| s.bg(rgb(p.hover))))
            .child(control("close", Lucide::X, tr("Close", "Cerrar"), WindowControlArea::Close).hover(|s| s.bg(rgb(p.danger_fill)).text_color(rgb(p.on_accent))));

        let head = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(badge(Lucide::Star, 56.0, &p))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(24.0)).child("Talis"))
                    .child(note(trf!("Version {}", "Versión {}", ME.version), p.dim)),
            );

        let myself = (self.busy == Some(Task::Myself)).then(|| {
            let done = self.progress.load(Relaxed);
            bar(done, trf!("Updating Talis {done}%. It reopens by itself.", "Actualizando Talis {done}%. Se vuelve a abrir solo."), &p, animated)
        });
        let problem = self.problem.clone().map(|why| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(note(why, p.danger).flex_1())
                .child(button("retry", tr("Retry", "Reintentar"), false, self.busy.is_none(), &p, cx.listener(|this, _, _, cx| this.check(cx))))
        });

        let rows: Vec<_> = (0..CATALOG.len()).map(|i| self.row(i, &p, animated, cx)).collect();
        let list = div().id("programs").flex().flex_col().flex_1().min_h_0().gap(px(10.0)).overflow_y_scroll().children(rows);

        let pending = self.pending();
        let label = if self.busy == Some(Task::Checking) {
            tr("Checking…", "Buscando…")
        } else if pending.is_empty() {
            tr("Everything is up to date", "Todo está al día")
        } else if pending.iter().all(|&i| self.status(i) == Status::Outdated) {
            tr("Update all", "Actualizar todo")
        } else {
            tr("Install all", "Instalar todo")
        };
        let enabled = self.busy.is_none() && !pending.is_empty();
        let all = button("all", label, true, enabled, &p, cx.listener(|this, _, _, cx| this.start(this.pending(), cx))).h(px(40.0)).rounded(px(10.0));

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                "enter" => this.start(this.pending(), cx),
                "escape" if this.busy.is_none() => window.remove_window(),
                _ => {}
            }))
            .flex()
            .flex_col()
            .size_full()
            .font_family("Inter")
            .text_size(px(13.5))
            .bg(rgb(p.surface))
            .text_color(rgb(p.text))
            .child(top)
            .child(div().flex().flex_col().flex_1().min_h_0().gap(px(16.0)).px(px(24.0)).pb(px(24.0)).child(head).children(myself).children(problem).child(list).child(all))
    }
}

fn main() {
    talis_shared::gpu::lean_vulkan();
    // What the previous version left behind when it replaced itself.
    if let Ok(me) = std::env::current_exe() {
        let _ = fs::remove_file(me.with_extension("old"));
    }
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).run(|cx: &mut App| {
        theme::load_fonts(cx);
        talis_shared::memory::give_back_when_minimized();
        let options = WindowOptions {
            window_decorations: talis_shared::window::decorations(),
            #[cfg(not(windows))]
            app_id: Some("talis-hub".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(520.0), px(500.0)), cx))),
            titlebar: Some(TitlebarOptions { title: Some("Talis".into()), appears_transparent: true, ..Default::default() }),
            is_resizable: false,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| {
                let mut hub = Hub {
                    items: CATALOG.iter().map(|_| Item::default()).collect(),
                    busy: None,
                    queue: Vec::new(),
                    progress: Arc::default(),
                    problem: None,
                    focus: cx.focus_handle(),
                };
                hub.check(cx);
                hub
            });
            view.read(cx).focus.clone().focus(window, cx);
            let closing = view.downgrade();
            // Closing while something installs would leave it halfway.
            talis_shared::window::on_should_close(window, cx, move |_, cx| closing.upgrade().is_none_or(|v| matches!(v.read(cx).busy, None | Some(Task::Checking))));
            view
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_program_needs() {
        assert_eq!(status(None, Some("1.0.0")), Status::Missing);
        assert_eq!(status(Some("0.9.0"), Some("0.10.0")), Status::Outdated);
        assert_eq!(status(Some("1.0.0"), Some("1.0.0")), Status::Current);
        // A build newer than what is published, or no network: nothing to install.
        assert_eq!(status(Some("1.1.0"), Some("1.0.0")), Status::Current);
        assert_eq!(status(Some("1.0.0"), None), Status::Current);
    }

    #[test]
    fn replaces_the_file_and_restores_it_if_it_cannot() {
        let dir = std::env::temp_dir().join(format!("talis-swap-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (me, new) = (dir.join("Talis"), dir.join("new"));
        fs::write(&me, "old").unwrap();
        assert!(swap(&new, &me).is_err());
        assert_eq!(fs::read_to_string(&me).unwrap(), "old");
        fs::write(&new, "new").unwrap();
        swap(&new, &me).unwrap();
        assert_eq!(fs::read_to_string(&me).unwrap(), "new");
        let _ = fs::remove_dir_all(dir);
    }
}
