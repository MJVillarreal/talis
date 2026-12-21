//! Linux integration: a single window (other launches pass it the folder and close), installation in the user's
//! folders, the default file manager and starting in the background. Nothing here needs administrator rights.
//!
//! The first copy listens on a socket in the runtime folder. The thread waits in `accept`, so a copy that nobody
//! talks to costs nothing.

#![allow(dead_code)]

use crate::i18n::{tr, trf};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    process::Command,
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};

use crate::extras::Wake;
use talis_shared::plasma_keys;
use talis_shared::install::{data_home, desktop_entry, install_icon, remove_icon, install_dir, installed_version, log_failure, replace_exe, roll_back, start_menu_link, start_staying, write_version};

/// What other launches sent and the window has not picked up yet.
static INBOX: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OWNER: AtomicBool = AtomicBool::new(false);
/// Who is told when something arrives: the open window, or the program itself when there is none.
static WAKE: Mutex<Option<Wake>> = Mutex::new(None);
static LISTENER: Mutex<Option<UnixListener>> = Mutex::new(None);
static LISTENING: AtomicBool = AtomicBool::new(false);
/// Set when the program must really end (an update is replacing it), whatever "keep running" says.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// What a launch sends to an idle resident program to make it end.
const QUIT_IF_IDLE: &str = "--quit-if-idle";

pub const APP: &str = "Talis Files";
/// The launcher's name.
pub const LAUNCHER_NAME: &str = "Talis Launcher";
const EXE: &str = "talis-files";
/// The file the default file manager is chosen with.
const DESKTOP: &str = "talis-files.desktop";
/// The kind of thing a file manager opens.
const FOLDERS: &str = "inode/directory";

/// `true` if no other process of the user holds this mark yet. Lasts until the process ends.
pub fn claim(what: &str) -> bool {
    use std::os::fd::IntoRawFd as _;
    let name: String = what.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    let path = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join(format!("{name}.lock"));
    let Ok(file) = fs::OpenOptions::new().create(true).truncate(false).write(true).open(path) else { return true };
    // The lock goes with the descriptor, which is kept open on purpose.
    unsafe { libc::flock(file.into_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join("talis-files.sock")
}

/// `true` if this is the user's first window.
pub fn first_instance() -> bool {
    let path = socket();
    if UnixStream::connect(&path).is_ok() {
        return false;
    }
    // Nobody answered: whatever file is there was left by a copy that did not close well.
    let _ = fs::remove_file(&path);
    match UnixListener::bind(&path) {
        Ok(listener) => {
            *LISTENER.lock().unwrap() = Some(listener);
            OWNER.store(true, Relaxed);
            true
        }
        // Without a socket there is no way to tell: every window stands alone.
        Err(_) => true,
    }
}

/// Passes the folder (or nothing) to the window already open. `false` if it does not answer.
pub fn forward(arg: &str) -> bool {
    for _ in 0..20 {
        if tell_running(arg) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Passes `arg` to the program that listens, once and without waiting. `true` if someone received it.
fn tell_running(arg: &str) -> bool {
    UnixStream::connect(socket()).and_then(|mut stream| stream.write_all(arg.as_bytes())).is_ok()
}

/// This process is the user's first (the one that other launches talk to).
pub fn is_owner() -> bool {
    OWNER.load(Relaxed)
}

/// The program must end with its last window even if it is meant to stay running.
pub fn leave() {
    LEAVING.store(true, Relaxed);
}

/// Should the program stay running when its last window closes? Only the installed copy, only if chosen.
pub fn stays_running() -> bool {
    // `TALIS_STAY=1` stands for the option in a build that is not installed.
    is_owner() && !LEAVING.load(Relaxed) && (std::env::var_os("TALIS_STAY").is_some() || installed() && background_on())
}

/// Is it chosen that Talis Files stays running in the background?
pub fn background_on() -> bool {
    autostart().is_ok_and(|file| file.is_file())
}

/// What starts with the session: a `.desktop` file in `~/.config/autostart`.
fn autostart() -> io::Result<PathBuf> {
    Ok(talis_shared::theme::config_dir().join("autostart").join("talis-files-background.desktop"))
}

/// Asks the resident program, if it has no window open, to end. Whoever has a window open is not closed.
pub fn stop_idle() {
    tell_running(QUIT_IF_IDLE);
}

/// Was the end asked for? Takes that request out of the inbox.
pub fn take_quit() -> bool {
    INBOX.lock().map(|mut inbox| {
        let before = inbox.len();
        inbox.retain(|text| text != QUIT_IF_IDLE);
        inbox.len() != before
    }).unwrap_or(false)
}

/// Is there something in the inbox that is not a request to end?
pub fn has_launches() -> bool {
    INBOX.lock().is_ok_and(|inbox| inbox.iter().any(|text| text != QUIT_IF_IDLE))
}

/// The owner listens to the other launches, and tells `wake` when one arrives: calling it again changes who is told.
pub fn listen(wake: Wake) {
    if let Ok(mut current) = WAKE.lock() {
        *current = Some(wake);
    }
    if !OWNER.load(Relaxed) || LISTENING.swap(true, Relaxed) {
        return;
    }
    let Some(listener) = LISTENER.lock().ok().and_then(|mut l| l.take()) else { return };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut text = String::new();
            // A launch sends one short line: a stuck one cannot hold the others.
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            if stream.take(1 << 16).read_to_string(&mut text).is_ok() {
                if let Ok(mut inbox) = INBOX.lock() {
                    inbox.push(text);
                }
                if let Some(wake) = WAKE.lock().ok().and_then(|w| w.clone()) {
                    wake.ping();
                }
            }
        }
    });
}

pub fn take_inbox() -> Vec<String> {
    INBOX.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default()
}

/// Is this the installed copy?
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| install_dir(APP).is_ok_and(|dir| exe.starts_with(dir)))
}

/// Copies this executable to its place, records the version and starts it again if it ran in the background.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    let was_background = background_on();
    stop_idle();
    // Gives the resident copy a moment to leave: it is the one that is replaced.
    std::thread::sleep(Duration::from_millis(300));
    // A copy with a window open stays: the new one would end at once for finding it, which is not a failure.
    let another_runs = UnixStream::connect(socket()).is_ok();
    let old = dir.join("talis-files.old");
    let swapped = source != target;
    let done = (|| {
        if swapped {
            replace_exe(&source, &target, &old)?;
        }
        write_version(&dir, crate::VERSION)?;
        if was_background && !another_runs {
            start_staying({
                let mut command = Command::new(&target);
                command.arg("--background");
                command
            })?;
        }
        Ok(())
    })();
    if let Err(e) = &done {
        let restored = swapped && roll_back(&target, &old);
        log_failure(&dir, crate::VERSION, e, restored);
        if restored && was_background {
            let _ = Command::new(&target).arg("--background").spawn();
        }
    }
    let _ = fs::remove_file(old);
    done
}

/// Plasma is the desktop that lets a program take the Meta key.
pub fn plasma() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_lowercase().contains("kde"))
}

/// What is chosen when installing and later changed in Settings. The system is the truth.
#[derive(Clone, Copy)]
pub struct Options {
    pub default_explorer: bool,
    /// The launcher: a bar to open programs and files, with a shortcut.
    pub launcher: bool,
    /// Not on Linux.
    pub windows_key: bool,
    /// Talis Files stays running without a window, so that opening a folder is instant.
    pub background: bool,
}

fn default_for_folders() -> Option<String> {
    let out = Command::new("xdg-mime").args(["query", "default", FOLDERS]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|name| !name.is_empty())
}

pub fn options() -> Options {
    Options { default_explorer: default_for_folders().as_deref() == Some(DESKTOP), launcher: launcher_on(), windows_key: crate::config::Config::load(&crate::config::file()).0.launcher.windows_key, background: background_on() }
}

/// What a new installation starts with: nothing that changes how the rest of the desktop works.
pub fn proposed() -> Options {
    Options { default_explorer: false, launcher: true, windows_key: false, background: false }
}

/// Where the manager that was the default is remembered, to give it back.
fn previous_file() -> PathBuf {
    talis_shared::theme::config_dir().join("Talis Files").join("previous-file-manager")
}

fn xdg_default(desktop: &str) -> io::Result<()> {
    match Command::new("xdg-mime").args(["default", desktop, FOLDERS]).status()?.success() {
        true => Ok(()),
        false => Err(io::Error::other(tr("could not change the default file manager", "no se pudo cambiar el explorador predeterminado"))),
    }
}

/// Meta+E, which Windows gives to its explorer and Plasma to its own file manager.
const META_E: i32 = 0x1000_0000 | 0x45;

/// Where it is remembered that Meta+E was taken from the program that had it, to give it back.
fn explorer_key_file() -> PathBuf {
    previous_file().with_file_name("meta-e-taken")
}

fn explorer_key() -> plasma_keys::Ours<'static> {
    plasma_keys::Ours { component: DESKTOP, action: "_launch", name: APP }
}

/// Meta+E (Win+E) opens this program while it is the default explorer, and goes back to the one that had it when it
/// stops being. It is only touched when it is not so already. Only Plasma lets a program do this.
pub fn sync_explorer_key() {
    if plasma_keys::plasma() && (default_for_folders().as_deref() == Some(DESKTOP)) != plasma_keys::taken(&explorer_key_file()) {
        let _ = match plasma_keys::taken(&explorer_key_file()) {
            true => plasma_keys::give_back(&explorer_key(), &explorer_key_file()),
            false => plasma_keys::take(META_E, &explorer_key(), &explorer_key_file()),
        };
    }
}

pub fn set_default_explorer(on: bool) -> io::Result<()> {
    if on {
        if let Some(current) = default_for_folders().filter(|name| name != DESKTOP) {
            fs::create_dir_all(previous_file().parent().unwrap_or(&PathBuf::new()))?;
            fs::write(previous_file(), current)?;
        }
        xdg_default(DESKTOP)?;
        sync_explorer_key();
        return Ok(());
    }
    let result = match fs::read_to_string(previous_file()) {
        Ok(previous) if !previous.trim().is_empty() => {
            let _ = fs::remove_file(previous_file());
            xdg_default(previous.trim())
        }
        // Nothing was remembered: the desktop's own choice comes back when the entry is gone.
        _ => Ok(()),
    };
    // The entry is still the default for a moment if nothing was remembered: Meta+E goes back anyway.
    if plasma_keys::taken(&explorer_key_file()) {
        let _ = plasma_keys::give_back(&explorer_key(), &explorer_key_file());
    }
    result
}

/// Writes in the settings whether the launcher takes the Meta key (the Windows key); the running one is told.
/// Only Plasma lets a program ask for that.
pub fn set_windows_key(on: bool) -> io::Result<()> {
    let file = crate::config::file();
    let (mut config, problem) = crate::config::Config::load(&file);
    if on && !plasma() {
        return Err(io::Error::other(tr("this needs the KDE Plasma desktop", "esto necesita el escritorio KDE Plasma")));
    }
    // A file with mistakes is not overwritten.
    if problem.is_some() || config.launcher.windows_key == on {
        return Ok(());
    }
    config.launcher.windows_key = on;
    config.save(&file)?;
    // The launcher takes the key (or gives it back); without one running, giving it back is done here.
    if !crate::tray::send("reload") && !on {
        crate::tray::sync_windows_key(false);
    }
    Ok(())
}

/// Starts the launcher in a scope of its own named after it. The desktop's portal knows a program by the scope it
/// runs in: started from the installer it would be taken for whoever started the installer.
fn start_launcher(exe: &std::path::Path) -> io::Result<()> {
    let unit = format!("--unit=app-{}-{}.scope", crate::tray::APP_ID, std::process::id());
    let quiet = std::process::Stdio::null;
    let scoped = Command::new("systemd-run").args(["--user", "--scope", "--quiet", "--collect", &unit]).arg(exe).arg("--launcher").stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn();
    match scoped {
        Ok(_) => Ok(()),
        Err(_) => Command::new(exe).arg("--launcher").spawn().map(drop),
    }
}

/// The launcher starts with the session: a `.desktop` file in `~/.config/autostart`.
fn launcher_autostart() -> PathBuf {
    talis_shared::theme::config_dir().join("autostart").join(format!("{}.desktop", crate::tray::APP_ID))
}

/// The entry the desktop's shortcut settings show the launcher under: it has to carry the portal's name for it.
fn launcher_entry() -> io::Result<PathBuf> {
    Ok(data_home()?.join("applications").join(format!("{}.desktop", crate::tray::APP_ID)))
}

pub fn launcher_on() -> bool {
    launcher_autostart().is_file()
}

fn quoted(path: &std::path::Path) -> String {
    path.display().to_string().replace('\\', r"\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`")
}

/// Turns the launcher on or off: its start with the session and the process that listens for the shortcut.
pub fn set_launcher(on: bool) -> io::Result<()> {
    if !on {
        for file in [launcher_autostart(), launcher_entry()?] {
            match fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        // Without the launcher nobody answers the key: it goes back to the application menu.
        crate::tray::sync_windows_key(false);
        crate::tray::send("quit");
        return Ok(());
    }
    // The name it had in the first versions.
    let _ = fs::remove_file(talis_shared::theme::config_dir().join("autostart").join("talis-files-launcher.desktop"));
    let exe = install_dir(APP)?.join(EXE);
    let entry = format!("[Desktop Entry]\nType=Application\nName={LAUNCHER_NAME}\nExec=\"{}\" --launcher\nIcon=system-search\nTerminal=false\nNoDisplay=true\n", quoted(&exe));
    let menu = launcher_entry()?;
    for (file, text) in [(menu, entry.clone()), (launcher_autostart(), format!("{entry}X-GNOME-Autostart-enabled=true\n"))] {
        fs::create_dir_all(file.parent().unwrap_or(&PathBuf::new()))?;
        fs::write(file, text)?;
    }
    // If it is already running, the new one finds out and ends at once.
    start_launcher(&exe)
}

pub fn set_background(on: bool) -> io::Result<()> {
    let file = autostart()?;
    if !on {
        return match fs::remove_file(file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = install_dir(APP)?.join(EXE);
    fs::create_dir_all(file.parent().unwrap_or(&PathBuf::new()))?;
    let exec = exe.display().to_string().replace('\\', r"\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`");
    fs::write(file, format!("[Desktop Entry]\nType=Application\nName={APP}\nExec=\"{exec}\" --background\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"))
}

/// What is shown when the installer is opened by hand (`--setup`).
pub fn product() -> crate::setup::Product {
    use crate::{setup, theme::Lucide};
    let now = proposed();
    let keys = crate::config::Config::load(&crate::config::file()).0.launcher.shortcut.label();
    let mut choices = vec![
            setup::Choice { icon: Lucide::FolderOpen, title: tr("Default file manager", "Explorador predeterminado").into(), detail: tr("Folders open in Talis Files.", "Las carpetas abren en Talis Files.").into(), on: now.default_explorer },
            setup::Choice { icon: Lucide::Search, title: LAUNCHER_NAME.into(), detail: trf!("{keys} to open programs and files. Starts with the system.", "{keys} para abrir programas y archivos. Arranca con el sistema.").into(), on: now.launcher },
        ];
    if plasma() {
        choices.push(setup::Choice { icon: Lucide::LayoutGrid, title: tr("Meta key", "Tecla Meta").into(), detail: tr("Opens the launcher instead of the application menu.", "Abre el launcher en vez del menú de aplicaciones.").into(), on: now.windows_key });
    }
    choices.push(setup::Choice { icon: Lucide::Zap, title: tr("Keep running in the background", "Mantener en segundo plano").into(), detail: tr("Folders open instantly. Uses some memory all the time.", "Las carpetas abren al instante. Usa algo de memoria todo el tiempo.").into(), on: now.background });
    setup::Product {
        name: APP,
        version: crate::VERSION,
        icon: Lucide::FolderOpen,
        installed: install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file() && installed_version(&dir).is_some()),
        choices,
        install: |on| match plasma() {
            true => install(Options { default_explorer: on[0], launcher: on[1], windows_key: on[2], background: on[3] }),
            false => install(Options { default_explorer: on[0], launcher: on[1], windows_key: false, background: on[2] }),
        },
        open: || Command::new(install_dir(APP)?.join(EXE)).spawn().map(drop),
        tip: Some(setup::Tip {
            choice: 1,
            keys: keys.split('+').map(|k| k.to_owned().into()).collect(),
            text: trf!("opens {LAUNCHER_NAME} from anywhere", "abre {LAUNCHER_NAME} desde cualquier lado").into(),
            button: tr("Try it now", "Probarlo ahora").into(),
            run: crate::tray::open_running,
        }),
    }
}

/// Installs: the program, the application menu, and what was chosen.
pub fn install(chosen: Options) -> io::Result<()> {
    let target = install_dir(APP)?.join(EXE);
    update()?;
    install_icon(APP, include_bytes!("../assets/talis-files.ico"))?;
    desktop_entry(APP, &target, &[FOLDERS])?;
    // The entry has to carry the name `xdg-mime` is given.
    let link = start_menu_link(APP)?;
    if let Some(wanted) = link.parent().map(|dir| dir.join(DESKTOP)).filter(|wanted| *wanted != link) {
        fs::rename(&link, wanted)?;
    }
    set_default_explorer(chosen.default_explorer)?;
    set_background(chosen.background)?;
    set_launcher(chosen.launcher || chosen.windows_key)?;
    set_windows_key(chosen.windows_key)
}

/// Waits (10 s at most) for process `pid` to end: the window that was updated.
pub fn wait_for(pid: u32) {
    let alive = PathBuf::from(format!("/proc/{pid}"));
    for _ in 0..100 {
        if !alive.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Undoes `install`. Settings and tags are kept.
pub fn uninstall() -> io::Result<()> {
    stop_idle();
    let _ = set_default_explorer(false);
    let _ = set_background(false);
    let _ = set_windows_key(false);
    let _ = set_launcher(false);
    let _ = fs::remove_file(data_home()?.join("applications").join(DESKTOP));
    remove_icon(APP);
    if let Some(index) = crate::index::cache_file() {
        let _ = fs::remove_file(index);
    }
    let dir = install_dir(APP)?;
    if dir.exists() {
        // Linux lets a running program be deleted.
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}
