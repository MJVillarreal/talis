//! Windows integration: a single window (other launches pass it the folder and
//! close) and registration in the folder menu.

use crate::i18n::{tr, trf};
use std::{
    ffi::c_void,
    fs,
    io::{self, Read, Write},
    os::windows::{io::FromRawHandle, process::CommandExt},
    path::Path,
    process::Command,
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};

use crate::extras::Wake;
use talis_shared::install::{env_dir, install_dir, log_failure, replace_exe, roll_back, start_menu_link, start_menu_shortcut, start_staying, words};
pub use talis_shared::install::run_registry;

/// What other launches sent and the window has not picked up yet.
static INBOX: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OWNER: AtomicBool = AtomicBool::new(false);
/// Who is told when something arrives: the open window, or the program itself when there is none.
static WAKE: Mutex<Option<Wake>> = Mutex::new(None);
static LISTENING: AtomicBool = AtomicBool::new(false);
/// Set when the program must really end (an update is replacing it), whatever "keep running" says.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// What a launch sends to an idle resident program to make it end.
const QUIT_IF_IDLE: &str = "--quit-if-idle";

pub const APP: &str = "Talis Files";
/// The launcher's name.
pub const LAUNCHER_NAME: &str = "Talis Launcher";
const EXE: &str = "talis-files.exe";
/// The previous name: installing removes what it left and moves its data to the new one.
const OLD: &str = "Lumifile";
const OLD_EXE: &str = "lumifile.exe";

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *const c_void, owner: i32, name: *const u16) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, max: u32, out: u32, input: u32, timeout: u32, attributes: *const c_void) -> *mut c_void;
    fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn AllowSetForegroundWindow(pid: u32) -> i32;
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
}

fn user() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

fn pipe_name() -> String {
    format!(r"\\.\pipe\{APP}-{}", user())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// `true` if no other process of the user holds this mark yet. Lasts until the process ends.
pub fn claim(what: &str) -> bool {
    let name = wide(&format!("Local\\{what}-{}", user()));
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        const ALREADY_EXISTS: u32 = 183;
        handle.is_null() || GetLastError() != ALREADY_EXISTS
    }
}

/// `true` if this is the user's first window.
pub fn first_instance() -> bool {
    let first = claim(APP);
    OWNER.store(first, Relaxed);
    first
}

/// Passes the folder (or nothing) to the window already open. `false` if it does not answer.
pub fn forward(arg: &str) -> bool {
    // This process just got the focus from the user: it hands it over to the open window.
    unsafe { AllowSetForegroundWindow(u32::MAX) };
    for _ in 0..20 {
        if let Ok(mut pipe) = fs::OpenOptions::new().write(true).open(pipe_name()) {
            return pipe.write_all(arg.as_bytes()).is_ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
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
    // `TALIS_STAY=1` stands for the option in a build that is not installed, to try it without touching the registry.
    is_owner() && !LEAVING.load(Relaxed) && (std::env::var_os("TALIS_STAY").is_some() || installed() && background_on())
}

/// Is it chosen that Talis Files stays running in the background?
pub fn background_on() -> bool {
    reg_query(RUN, &["/v", BACKGROUND]).is_some()
}

/// Passes `arg` to the program that listens, once and without waiting. `true` if someone received it.
fn tell_running(arg: &str) -> bool {
    fs::OpenOptions::new().write(true).open(pipe_name()).is_ok_and(|mut pipe| pipe.write_all(arg.as_bytes()).is_ok())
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
    std::thread::spawn(move || {
        let name = wide(&pipe_name());
        loop {
            const INBOUND: u32 = 1;
            const INVALID: isize = -1;
            let pipe = unsafe { CreateNamedPipeW(name.as_ptr(), INBOUND, 0, 255, 0, 4096, 0, std::ptr::null()) };
            if pipe.is_null() || pipe as isize == INVALID {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            const PIPE_CONNECTED: u32 = 535; // the client connected before we waited for it
            let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) != 0 || GetLastError() == PIPE_CONNECTED };
            // The `File` closes the end when dropped.
            let mut file = unsafe { fs::File::from_raw_handle(pipe) };
            let mut text = String::new();
            if connected && file.read_to_string(&mut text).is_ok() {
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

/// Removes the frame Windows gives a window created without a style (GPUI does this with
/// popups): without this a border shows around the transparent part.
pub fn remove_frame(hwnd: isize) {
    const GWL_STYLE: i32 = -16;
    const WS_POPUP: u32 = 0x8000_0000;
    // NOSIZE | NOMOVE | NOZORDER | NOACTIVATE | FRAMECHANGED
    const REFRAME: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x20;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, WS_POPUP as i32 as isize);
        SetWindowPos(hwnd, 0, 0, 0, 0, 0, REFRAME);
    }
}

const CLASSES: &str = r"HKCU\Software\Classes";
const VERB: &str = APP;
/// What Win+E and the Explorer icon launch: defining it in HKCU overrides Windows' for this user only.
const WIN_E: &str = r"HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow";

/// The `reg.exe` commands that register "Open in Talis Files" on folders, folder backgrounds and
/// drives. With `default`, they also make it the default action of folders and drives, and of Win+E.
pub fn register_commands(exe: &str, default: bool) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for (place, arg) in [("Directory", "%1"), ("Directory\\Background", "%V"), ("Drive", "%1")] {
        let key = format!(r"{CLASSES}\{place}\shell\{VERB}");
        all.push(vec!["add".into(), key.clone(), "/ve".into(), "/d".into(), trf!("Open in {APP}", "Abrir en {APP}"), "/f".into()]);
        all.push(vec!["add".into(), format!(r"{key}\command"), "/ve".into(), "/d".into(), format!("\"{exe}\" \"{arg}\""), "/f".into()]);
    }
    if default {
        for place in ["Directory", "Drive"] {
            all.push(vec!["add".into(), format!(r"{CLASSES}\{place}\shell"), "/ve".into(), "/d".into(), VERB.into(), "/f".into()]);
        }
        let command = format!(r"{WIN_E}\command");
        all.push(vec!["add".into(), command.clone(), "/ve".into(), "/d".into(), format!("\"{exe}\""), "/f".into()]);
        // Empty: without this Windows keeps using its own handler and ignores the command.
        all.push(vec!["add".into(), command, "/v".into(), "DelegateExecute".into(), "/d".into(), "".into(), "/f".into()]);
    }
    all
}

/// The opposite: removes everything `register_commands` adds, touching nothing else.
pub fn unregister_commands() -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for place in ["Directory", "Directory\\Background", "Drive"] {
        all.push(vec!["delete".into(), format!(r"{CLASSES}\{place}\shell\{VERB}"), "/f".into()]);
    }
    all.extend(default_off_commands());
    all
}

/// Gives folders, drives and Win+E back to Windows; the "Open in" entries stay.
fn default_off_commands() -> Vec<Vec<String>> {
    let mut all: Vec<_> = ["Directory", "Drive"].iter().map(|place| words(&["delete", &format!(r"{CLASSES}\{place}\shell"), "/ve", "/f"])).collect();
    all.push(words(&["delete", WIN_E, "/f"]));
    all
}

/// This executable is the installed one (not a build nor a download).
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| install_dir(APP).is_ok_and(|dir| exe.starts_with(dir)))
}

/// What starts with the user session.
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const LAUNCHER: &str = "TalisFilesLauncher";
/// Starts the program without a window, so that opening a folder does not have to start it.
const BACKGROUND: &str = "TalisFilesBackground";
/// The "Installed apps" entry.
const UNINSTALL: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Talis Files";

/// Closes the running launcher (and nothing else), so the executable can be replaced.
fn stop_launcher(exe: &str) {
    let script = format!("Get-CimInstance Win32_Process -Filter \"name='{exe}'\" | Where-Object CommandLine -like '*--launcher*' | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force; Wait-Process -Id $_.ProcessId -ErrorAction SilentlyContinue }}");
    let _ = Command::new("powershell.exe").args(["-NoProfile", "-Command", &script]).creation_flags(0x0800_0000).status();
}

/// The data (settings, tabs, tags and index) moves from the folder with the previous name to the new one.
fn migrate(base: &Path) {
    let (old, new) = (base.join(OLD), base.join(APP));
    if !old.is_dir() {
        return;
    }
    // An empty new folder (opening the program without installing is enough) must not prevent it; it is only
    // removed if it really has nothing.
    let _ = fs::remove_dir(&new);
    if !new.exists() {
        // If something holds it open it stays where it is, losing nothing.
        let _ = fs::rename(old, new);
    }
}

/// Removes the installation with the previous name, if any, keeping its data and its mpv.
fn retire_old(dir: &Path) -> io::Result<()> {
    let old = install_dir(OLD)?;
    if !old.exists() {
        return Ok(());
    }
    stop_launcher(OLD_EXE);
    let mut commands: Vec<_> = ["Directory", "Directory\\Background", "Drive"]
        .iter()
        .map(|place| words(&["delete", &format!(r"{CLASSES}\{place}\shell\{OLD}"), "/f"]))
        .collect();
    commands.push(words(&["delete", RUN, "/v", "LumifileLanzador", "/f"]));
    commands.push(words(&["delete", &UNINSTALL.replace(APP, OLD), "/f"]));
    run_registry(commands, true)?;
    let _ = fs::remove_file(start_menu_link(OLD)?);
    if !dir.join("mpv").exists() {
        let _ = fs::rename(old.join("mpv"), dir.join("mpv"));
    }
    // With an old window open the .exe stays in use: harmless.
    let _ = fs::remove_dir_all(old);
    Ok(())
}

/// Copies this executable to its place, records the version and (re)starts the launcher.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    let (was_launcher, was_background) = (options().launcher, background_on());
    stop_launcher(EXE);
    stop_idle();
    let old = dir.join("talis-files.old.exe");
    let swapped = source != target;
    let done = (|| {
        if swapped {
            replace_exe(&source, &target, &old)?;
        }
        let exe = target.display().to_string();
        let entry = [("DisplayName", APP.to_owned()), ("DisplayVersion", crate::VERSION.to_owned()), ("DisplayIcon", exe.clone()), ("Publisher", APP.to_owned()), ("UninstallString", format!("\"{exe}\" --uninstall"))];
        run_registry(entry.iter().map(|(name, value)| words(&["add", UNINSTALL, "/v", name, "/d", value, "/f"])).collect(), false)?;
        if was_launcher {
            start_staying({
                let mut command = Command::new(&target);
                command.arg("--launcher");
                command
            })?;
        }
        if was_background {
            Command::new(&target).arg("--background").spawn()?;
        }
        Ok(())
    })();
    if let Err(e) = &done {
        // The previous version comes back; if there is none to bring back and the installed one is gone, the
        // default explorer is given up so that Windows opens folders again.
        let restored = swapped && roll_back(&target, &old);
        if !target.is_file() {
            let _ = run_registry(default_off_commands(), true);
        }
        log_failure(&dir, crate::VERSION, e, restored);
        if restored && was_launcher {
            let _ = Command::new(&target).arg("--launcher").spawn();
        }
    }
    done
}

/// What is chosen when installing and later changed in Settings. The registry is the truth.
#[derive(Clone, Copy)]
pub struct Options {
    pub default_explorer: bool,
    pub launcher: bool,
    /// The launcher takes the Windows key.
    pub windows_key: bool,
    /// Talis Files stays running without a window, so that opening a folder is instant.
    pub background: bool,
}

fn reg_query(key: &str, value: &[&str]) -> Option<String> {
    let out = Command::new("reg.exe").args(["query", key]).args(value).creation_flags(0x0800_0000).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn options() -> Options {
    Options {
        default_explorer: reg_query(&format!(r"{CLASSES}\Directory\shell"), &["/ve"]).is_some_and(|out| out.contains(APP)),
        launcher: reg_query(RUN, &["/v", LAUNCHER]).is_some(),
        windows_key: crate::config::Config::load(&crate::config::file()).0.launcher.windows_key,
        background: background_on(),
    }
}

/// What is proposed when installing: what was already chosen or, from scratch, everything.
pub fn proposed() -> Options {
    let fresh = !install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file());
    if fresh { Options { default_explorer: true, launcher: true, windows_key: false, background: false } } else { options() }
}

pub fn set_default_explorer(on: bool) -> io::Result<()> {
    if on {
        let target = install_dir(APP)?.join(EXE);
        run_registry(register_commands(&target.display().to_string(), true), false)
    } else if options().default_explorer {
        run_registry(default_off_commands(), true)
    } else {
        // The default is another one: not touched.
        Ok(())
    }
}

/// Writes in the settings whether the launcher takes the Windows key; the running one is told.
pub fn set_windows_key(on: bool) -> io::Result<()> {
    let file = crate::config::file();
    let (mut config, problem) = crate::config::Config::load(&file);
    // A file with mistakes is not overwritten.
    if problem.is_none() && config.launcher.windows_key != on {
        config.launcher.windows_key = on;
        config.save(&file)?;
        crate::tray::reload_running();
    }
    Ok(())
}

/// Turns "keep running in the background" on or off: its start with Windows and the process itself.
pub fn set_background(on: bool) -> io::Result<()> {
    let target = install_dir(APP)?.join(EXE);
    if on {
        let autostart = format!("\"{}\" --background", target.display());
        run_registry(vec![words(&["add", RUN, "/v", BACKGROUND, "/d", &autostart, "/f"])], false)?;
        // If it is already running (with or without a window) the new one finds out and ends at once.
        Command::new(target).arg("--background").spawn()?;
    } else {
        run_registry(vec![words(&["delete", RUN, "/v", BACKGROUND, "/f"])], true)?;
        stop_idle();
    }
    Ok(())
}

/// Turns the launcher on or off: its start with Windows and the process that listens for the shortcut.
pub fn set_launcher(on: bool) -> io::Result<()> {
    let target = install_dir(APP)?.join(EXE);
    if on {
        let autostart = format!("\"{}\" --launcher", target.display());
        run_registry(vec![words(&["add", RUN, "/v", LAUNCHER, "/d", &autostart, "/f"])], false)?;
        Command::new(target).arg("--launcher").spawn()?;
    } else {
        run_registry(vec![words(&["delete", RUN, "/v", LAUNCHER, "/f"])], true)?;
        stop_launcher(EXE);
    }
    Ok(())
}

/// What is shown when the installer is opened by hand.
pub fn product() -> crate::setup::Product {
    use crate::{setup, theme::Lucide};
    let now = proposed();
    let keys = crate::config::Config::load(&crate::config::file()).0.launcher.shortcut.label();
    setup::Product {
        name: APP,
        version: crate::VERSION,
        icon: Lucide::FolderOpen,
        installed: install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file()),
        choices: vec![
            setup::Choice { icon: Lucide::FolderOpen, title: tr("Default file explorer", "Explorador predeterminado").into(), detail: tr("Folders and Win+E open Talis Files.", "Las carpetas y Win+E abren Talis Files.").into(), on: now.default_explorer },
            setup::Choice { icon: Lucide::Search, title: LAUNCHER_NAME.into(), detail: trf!("{keys} to open programs and files. Starts with Windows.", "{keys} para abrir programas y archivos. Arranca con Windows.").into(), on: now.launcher },
            setup::Choice { icon: Lucide::LayoutGrid, title: tr("Windows key", "Tecla Windows").into(), detail: tr("Opens the launcher instead of Start.", "Abre el launcher en vez de Inicio.").into(), on: now.windows_key },
            setup::Choice { icon: Lucide::Zap, title: tr("Keep running in the background", "Mantener en segundo plano").into(), detail: tr("Folders open instantly. Uses some memory all the time.", "Las carpetas abren al instante. Usa algo de memoria todo el tiempo.").into(), on: now.background },
        ],
        install: |on| install(Options { default_explorer: on[0], launcher: on[1], windows_key: on[2], background: on[3] }),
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

/// Installs: the program (and mpv, if present), the Start menu, "Open in" and what was chosen.
pub fn install(chosen: Options) -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    // The launcher watches the settings folder: it is closed before bringing the data over.
    stop_launcher(EXE);
    stop_launcher(OLD_EXE);
    stop_idle();
    migrate(&env_dir("APPDATA")?);
    migrate(&env_dir("LOCALAPPDATA")?);
    retire_old(&dir)?;
    // Before the launcher starts: it reads it then.
    set_windows_key(chosen.windows_key)?;
    // mpv is next to the executable or at the project root (two levels above target\release).
    let mpv = source.ancestors().skip(1).take(3).map(|a| a.join(r"mpv\mpv.exe")).find(|p| p.is_file());
    let installed_mpv = dir.join(r"mpv\mpv.exe");
    if let Some(mpv) = mpv.filter(|m| *m != installed_mpv) {
        fs::create_dir_all(dir.join("mpv"))?;
        fs::copy(mpv, installed_mpv)?;
    }
    update()?;
    start_menu_shortcut(APP, &target)?;
    run_registry(register_commands(&target.display().to_string(), false), false)?;
    set_default_explorer(chosen.default_explorer)?;
    set_background(chosen.background)?;
    // The Windows key needs the launcher running.
    set_launcher(chosen.launcher || chosen.windows_key)
}

/// Waits (10 s at most) for process `pid` to end: the window that was updated.
pub fn wait_for(pid: u32) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        let process = OpenProcess(SYNCHRONIZE, 0, pid);
        if process != 0 {
            WaitForSingleObject(process, 10_000);
            CloseHandle(process);
        }
    }
}

/// Undoes `install`. Settings and tags are kept.
pub fn uninstall() -> io::Result<()> {
    run_registry(unregister_commands(), true)?;
    run_registry(vec![words(&["delete", RUN, "/v", LAUNCHER, "/f"]), words(&["delete", RUN, "/v", BACKGROUND, "/f"]), words(&["delete", UNINSTALL, "/f"])], true)?;
    stop_idle();
    // The key goes back to Start with the process gone; a later install does not take it again by itself.
    stop_launcher(EXE);
    let _ = set_windows_key(false);
    let _ = fs::remove_file(start_menu_link(APP)?);
    if let Some(index) = crate::index::cache_file() {
        let _ = fs::remove_file(index);
    }
    let dir = install_dir(APP)?;
    if installed() {
        // A running executable cannot be deleted: a hidden console does it a moment later.
        Command::new("cmd.exe")
            .raw_arg(format!("/c ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display()))
            .current_dir(std::env::temp_dir())
            .creation_flags(0x0800_0000)
            .spawn()?;
    } else if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_from_the_old_name_moves_to_the_new_one() {
        let base = std::env::temp_dir().join(format!("talis-migrate-{}", std::process::id()));
        fs::create_dir_all(base.join(OLD)).unwrap();
        fs::write(base.join(OLD).join("tags.txt"), "a").unwrap();
        fs::create_dir_all(base.join(APP)).unwrap();
        migrate(&base);
        assert_eq!(fs::read_to_string(base.join(APP).join("tags.txt")).unwrap(), "a");
        // What already exists under the new name is not overwritten.
        fs::create_dir_all(base.join(OLD)).unwrap();
        migrate(&base);
        assert!(base.join(OLD).is_dir() && base.join(APP).join("tags.txt").is_file());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_request_to_end_is_not_taken_for_a_folder() {
        INBOX.lock().unwrap().extend([QUIT_IF_IDLE.to_owned()]);
        assert!(!has_launches());
        INBOX.lock().unwrap().push(r"C:\x".to_owned());
        assert!(has_launches() && take_quit());
        // Only the request left; the folder stays for the window.
        assert_eq!(take_inbox(), vec![r"C:\x".to_owned()]);
        assert!(!take_quit());
    }

    #[test]
    fn the_registry_only_touches_the_users_own_keys() {
        let add = register_commands(r"C:\x\talis-files.exe", true);
        for args in add.iter().chain(&unregister_commands()) {
            // Never in HKLM and always inside the user's Classes.
            assert!(args[1].starts_with(r"HKCU\Software\Classes\"), "{args:?}");
        }
        // The open command carries the quoted path and the folder as an argument.
        let open = "\"C:\\x\\talis-files.exe\" \"%1\"".to_owned();
        assert!(add.iter().any(|a| a.contains(&open)));
        // Without `default` the default action of folders and drives does not change.
        let plain = register_commands("x", false);
        assert!(plain.iter().all(|a| a[1].contains(&format!("shell\\{VERB}"))));
        // Going back to Windows only deletes the default value and Win+E: the "Open in" entries stay.
        assert!(default_off_commands().iter().all(|a| a[1] == WIN_E || (a[1].ends_with(r"\shell") && a.contains(&"/ve".to_owned()))));
        // Win+E is set and removed.
        assert!(add.iter().any(|a| a[1].starts_with(WIN_E)) && unregister_commands().iter().any(|a| a[1] == WIN_E));
    }
}
