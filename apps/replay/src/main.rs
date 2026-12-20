//! Talis Replay: keeps the last seconds of the screen and its sound in memory, and saves them on a shortcut.

// No console window in the program that is installed.
#![windows_subsystem = "windows"]

mod audio;
mod config;
mod engine;
mod export;
mod game;
mod install;
mod library;
mod pointer;
mod save;
mod select;
mod settings;
mod toast;
mod trim;

use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
};

use talis_shared::{
    controls,
    i18n::{tr, trf},
    log, setup, theme, update,
};
use windows::core::{HSTRING, PCWSTR, Result, w};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::CoTaskMemFree, Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

/// Name of the hidden window, so a second launch can find the running one.
pub const CLASS: PCWSTR = w!("TalisReplayWindow");
const WM_TRAY: u32 = WM_APP + 2;
/// A save ended: wparam says whether it worked.
pub const WM_SAVED: u32 = WM_APP + 3;
/// The settings changed; answers whether the shortcut could be taken.
pub const WM_RELOAD: u32 = WM_APP + 4;
const HOTKEY: i32 = 1;
/// Retries the shortcut while another program holds it.
const RETRY: usize = 1;

/// The message Windows sends when the taskbar is created again.
static TASKBAR: AtomicU32 = AtomicU32::new(0);
/// Holds the shortcut.
static OURS: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// The clip of the last save that ended; none if it failed.
static SAVED: Mutex<Option<PathBuf>> = Mutex::new(None);
static ENGINE: std::sync::OnceLock<mpsc::Sender<engine::Command>> = std::sync::OnceLock::new();
/// A recording is running.
static RECORDING: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
/// A recording ended: wparam says nothing, the file is in `SAVED`.
const WM_RECORDED: u32 = WM_APP + 5;
/// Words from the updater to show on a card.
const WM_NOTE: u32 = WM_APP + 6;
/// Asked by the window: [`IDLE`], [`ROLLING`] or [`HELD`].
pub const WM_STATE: u32 = WM_APP + 7;
/// Holds the recording, or goes on with it.
pub const WM_PAUSE: u32 = WM_APP + 8;
/// The window's update button.
pub const WM_UPDATE: u32 = WM_APP + 9;
pub const IDLE: isize = 0;
pub const ROLLING: isize = 1;
pub const HELD: isize = 2;
const RELEASES: update::Source = update::Source { app: "replay", asset: "TalisReplay-Setup.exe", version: env!("CARGO_PKG_VERSION") };
static NOTE: Mutex<String> = Mutex::new(String::new());
static NEWER: Mutex<Option<update::Release>> = Mutex::new(None);
/// An update is under way.
static UPDATING: AtomicBool = AtomicBool::new(false);
/// Makes the dot of the recording icon go on and off.
const BLINK: usize = 2;
static LIT: AtomicBool = AtomicBool::new(true);
const HOTKEY2: i32 = 2;
const HOTKEY_RECORD: i32 = 3;

/// Tells the tray, from any thread, how a save ended.
pub fn saved(result: Result<PathBuf>) {
    tell(result, WM_SAVED);
}

/// The same when a recording ends, however it did.
pub fn recorded(result: Result<PathBuf>) {
    RECORDING.store(false, Relaxed);
    tell(result, WM_RECORDED);
}

fn tell(result: Result<PathBuf>, message: u32) {
    if let Err(e) = &result {
        log::note("ERROR", &format!("saving failed: {:#010x}", e.code().0));
    }
    if let Ok(mut clip) = SAVED.lock() {
        *clip = result.ok();
    }
    let window = HWND(WINDOW.load(Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(0));
    }
}

/// Stops a recording and waits for its file to be whole: without that it cannot be played.
fn finish_recording() {
    if !RECORDING.load(Relaxed) {
        return;
    }
    if let Some(engine) = ENGINE.get() {
        let _ = engine.send(engine::Command::Stop);
    }
    for _ in 0..200 {
        if !RECORDING.load(Relaxed) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Removes the oldest clips while the folder is over the chosen size.
fn keep_within_limit() {
    let limit = u64::from(config::current().limit_gb) * 1_000_000_000;
    let Ok(folder) = clips_folder() else { return };
    if limit > 0 {
        std::thread::spawn(move || {
            for clip in library::over_limit(&library::scan(&folder), limit) {
                if !talis_shared::recycle::recycle(&clip) {
                    log::note("WARN", "a clip over the space limit could not be removed");
                }
            }
        });
    }
}

pub fn clips_folder() -> Result<PathBuf> {
    let chosen = config::current().folder;
    if !chosen.is_empty() {
        return Ok(PathBuf::from(chosen));
    }
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None)?;
        let videos = PathBuf::from(raw.to_string().unwrap_or_default());
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(videos.join("Talis Clips"))
    }
}

/// A new file for what is on screen: in the folder of the game, when that is chosen.
fn new_file(kind: &str) -> Result<PathBuf> {
    // Asked first: what is in front now is what the clip is of.
    let game = config::current().per_game.then(game::name).flatten();
    let folder = clips_folder()?;
    let folder = game.map_or(folder.clone(), |game| folder.join(game));
    std::fs::create_dir_all(&folder)?;
    Ok(save::free_name(&folder, &save::stamp(kind)))
}

/// Asks the engine to write the last `seconds`.
fn save(seconds: u32) {
    match new_file("Replay") {
        Ok(path) => {
            if let Some(engine) = ENGINE.get() {
                let _ = engine.send(engine::Command::Save(path, seconds));
            }
        }
        Err(e) => saved(Err(e)),
    }
}

/// Starts a recording, or ends the one running.
fn record(window: HWND) {
    let Some(engine) = ENGINE.get() else { return };
    if RECORDING.load(Relaxed) {
        let _ = engine.send(engine::Command::Stop);
        return;
    }
    match new_file("Recording") {
        Ok(path) => {
            RECORDING.store(true, Relaxed);
            PAUSED.store(false, Relaxed);
            let _ = engine.send(engine::Command::Record(path));
            let c = config::current();
            if c.card {
                let detail = match c.record_shortcut.is_empty() {
                    true => tr("Stop it from the icon next to the clock", "Frenala desde el ícono junto al reloj").to_owned(),
                    false => trf!("{} stops it", "{} la frena", c.record_shortcut),
                };
                toast::note(tr("Recording", "Grabando"), &detail, None, c.corner);
            }
            toast::recording(true);
            LIT.store(true, Relaxed);
            // Steady when Windows is set to show no animations.
            if controls::animated() {
                unsafe { SetTimer(Some(window), BLINK, 600, None) };
            }
            show_icon(window);
        }
        Err(e) => recorded(Err(e)),
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

fn put(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    for (to, from) in to.iter_mut().zip(text.encode_utf16().take(room)) {
        *to = from;
    }
}

/// Puts or refreshes the icon next to the clock.
fn show_icon(window: HWND) {
    let mut data = icon_data(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    let c = config::current();
    let tip = match OURS.load(Relaxed) {
        _ if PAUSED.load(Relaxed) => tr("Talis Replay: recording paused. Click to stop", "Talis Replay: grabación en pausa. Clic para frenar").to_owned(),
        _ if RECORDING.load(Relaxed) => tr("Talis Replay: recording. Click to stop", "Talis Replay: grabando. Clic para frenar").to_owned(),
        true => trf!("Talis Replay: {} saves the last {} s", "Talis Replay: {} guarda los últimos {} s", c.shortcut, c.seconds),
        false => tr("Talis Replay: another program is using one of its shortcuts", "Talis Replay: otro programa usa uno de sus atajos").to_owned(),
    };
    put(&mut data.szTip, &tip);
    unsafe {
        // Resource 1 of the .exe (see build.rs), at the small icon size.
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let side = GetSystemMetrics(SM_CXSMICON);
        let mut loaded = None;
        if let Ok(icon) = LoadImageW(Some(instance.into()), PCWSTR(1 as *const u16), IMAGE_ICON, side, side, LR_DEFAULTCOLOR) {
            data.hIcon = HICON(icon.0);
            loaded = Some(data.hIcon);
        }
        let dotted = if RECORDING.load(Relaxed) && LIT.load(Relaxed) { with_dot(data.hIcon, side) } else { None };
        if let Some(dotted) = dotted {
            data.hIcon = dotted;
        }
        if !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
        }
        // The tray keeps its own copy.
        for icon in [loaded, dotted].into_iter().flatten() {
            let _ = DestroyIcon(icon);
        }
    }
}

/// The icon with a red dot at the bottom right: recording.
unsafe fn with_dot(icon: HICON, side: i32) -> Option<HICON> {
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dc = CreateCompatibleDC(None);
        let before = SelectObject(dc, color.into());
        let drawn = DrawIconEx(dc, 0, 0, icon, side, side, 0, None, DI_NORMAL);
        let _ = GdiFlush();
        let red = theme::palette(true).danger_fill;
        let dot = side as f32 * 0.6;
        for (i, pixel) in std::slice::from_raw_parts_mut(bits as *mut u32, (side * side) as usize).iter_mut().enumerate() {
            let (x, y) = ((i as i32 % side) as f32 + 0.5, (i as i32 / side) as f32 + 0.5);
            let at = side as f32 - dot;
            let cover = toast::coverage(x - at, y - at, dot, dot, dot / 2.0);
            // Over what is there, both with their alpha already applied.
            let part = |shift: u32, over: u32| (((over >> shift) & 0xff) as f32 * cover + ((*pixel >> shift) & 0xff) as f32 * (1.0 - cover)) as u32;
            let solid = red | 0xff00_0000;
            *pixel = part(24, solid) << 24 | part(16, solid) << 16 | part(8, solid) << 8 | part(0, solid);
        }
        SelectObject(dc, before);
        let _ = DeleteDC(dc);
        let mask = CreateBitmap(side, side, 1, 1, None);
        let made = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() });
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        drawn.ok().and(made.ok())
    }
}

/// The dot stays lit while held, and blinks again after.
fn pause(window: HWND) {
    let Some(engine) = ENGINE.get().filter(|_| RECORDING.load(Relaxed)) else { return };
    let held = !PAUSED.fetch_xor(true, Relaxed);
    let _ = engine.send(engine::Command::Pause(held));
    toast::recording(!held);
    LIT.store(true, Relaxed);
    unsafe {
        if held {
            let _ = KillTimer(Some(window), BLINK);
        } else if controls::animated() {
            SetTimer(Some(window), BLINK, 600, None);
        }
    }
    show_icon(window);
}

fn register(window: HWND) {
    let c = config::current();
    let mut ours = true;
    unsafe {
        for (id, text) in [(HOTKEY, &c.shortcut), (HOTKEY2, &c.shortcut2), (HOTKEY_RECORD, &c.record_shortcut)] {
            let _ = UnregisterHotKey(Some(window), id);
            if !text.is_empty() {
                ours &= config::keys(text).is_some_and(|(modifiers, key)| RegisterHotKey(Some(window), id, HOT_KEY_MODIFIERS(modifiers) | MOD_NOREPEAT, key).is_ok());
            }
        }
        OURS.store(ours, Relaxed);
        if ours {
            let _ = KillTimer(Some(window), RETRY);
        } else {
            SetTimer(Some(window), RETRY, 5_000, None);
        }
    }
    show_icon(window);
}

/// A card with words from another thread.
fn say(window: usize, text: String) {
    if let Ok(mut note) = NOTE.lock() {
        *note = text;
    }
    unsafe {
        let _ = PostMessageW(Some(HWND(window as *mut _)), WM_NOTE, WPARAM(0), LPARAM(0));
    }
}

fn message(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(settings::TITLE), MB_ICONINFORMATION) };
}

/// Looks for a newer version and, if there is one, downloads and installs it.
fn update_now(window: HWND) {
    // The installer it downloads closes this process.
    if RECORDING.load(Relaxed) {
        return message(tr("Stop the recording before updating.", "Hay que detener la grabación antes de actualizar."));
    }
    if UPDATING.swap(true, Relaxed) {
        return;
    }
    let window = window.0 as usize;
    std::thread::spawn(move || {
        match update::latest(&RELEASES) {
            Ok(Some(release)) => {
                say(window, trf!("Downloading {}. It restarts by itself.", "Descargando {}. Se reinicia solo.", release.version));
                if let Err(e) = update::apply(&release, |_| {}) {
                    message(&e.to_string());
                }
            }
            Ok(None) => message(&trf!("You have the latest version ({}).", "Ya está instalada la última versión ({}).", RELEASES.version)),
            Err(e) => message(&e.to_string()),
        }
        UPDATING.store(false, Relaxed);
    });
}

/// On starting, the newest version installs itself: a security fix reaches everyone with the next restart.
fn update_on_start(window: usize) {
    // At logon the network may not be up yet.
    let mut found = update::latest(&RELEASES);
    for _ in 0..10 {
        if found.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(30));
        found = update::latest(&RELEASES);
    }
    let Ok(Some(release)) = found else { return };
    if let Ok(mut newer) = NEWER.lock() {
        *newer = Some(release.clone());
    }
    // A development build must not install itself over the installed one.
    if !install::running_installed() {
        return;
    }
    // One try per version: a release that installs but still reads as older would restart forever.
    let tried = std::env::temp_dir().join("talis-replay-update.txt");
    if std::fs::read_to_string(&tried).is_ok_and(|version| version == release.version) {
        return;
    }
    // Not in the middle of a recording: the installer closes this process.
    while RECORDING.load(Relaxed) {
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
    if UPDATING.swap(true, Relaxed) {
        return;
    }
    if std::fs::write(&tried, &release.version).is_ok() {
        say(window, trf!("Updating to {}. It restarts by itself.", "Actualizando a {}. Se reinicia solo.", release.version));
        if update::apply(&release, |_| {}).is_err() {
            // The next start tries again.
            let _ = std::fs::remove_file(&tried);
        }
    }
    UPDATING.store(false, Relaxed);
}

/// Opens the window in its own process, which gives its memory back when closed.
fn show(page: &str) {
    if std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(page).spawn()).is_err() {
        log::note("ERROR", "the window could not be opened");
    }
}

fn menu(window: HWND) {
    const SAVE: usize = 1;
    const FOLDER: usize = 2;
    const EXIT: usize = 3;
    const SETTINGS: usize = 4;
    const LIBRARY: usize = 5;
    const RECORD: usize = 6;
    const UPDATE: usize = 7;
    const PAUSE: usize = 8;
    let chosen = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let label = HSTRING::from(format!("{}\t{}", tr("Save clip", "Guardar clip"), config::current().shortcut));
        let _ = AppendMenuW(menu, MF_STRING, SAVE, &label);
        let c = config::current();
        let text = if RECORDING.load(Relaxed) { tr("Stop recording", "Frenar la grabación") } else { tr("Start recording", "Empezar a grabar") };
        let _ = AppendMenuW(menu, MF_STRING, RECORD, &HSTRING::from(format!("{text}\t{}", c.record_shortcut)));
        if RECORDING.load(Relaxed) {
            let text = if PAUSED.load(Relaxed) { tr("Resume recording", "Reanudar la grabación") } else { tr("Pause recording", "Pausar la grabación") };
            let _ = AppendMenuW(menu, MF_STRING, PAUSE, &HSTRING::from(text));
        }
        let _ = AppendMenuW(menu, MF_STRING, FOLDER, &HSTRING::from(tr("Open clips folder", "Abrir carpeta de clips")));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, LIBRARY, &HSTRING::from(tr("Clips", "Clips")));
        let _ = AppendMenuW(menu, MF_STRING, SETTINGS, &HSTRING::from(tr("Settings", "Ajustes")));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let newer = NEWER.lock().ok().and_then(|newer| newer.as_ref().map(|release| release.version.clone()));
        let update = newer.map_or_else(|| tr("Update", "Actualizar").to_owned(), |version| trf!("Update to {}", "Actualizar a {}", version));
        let _ = AppendMenuW(menu, MF_STRING, UPDATE, &HSTRING::from(update));
        let _ = AppendMenuW(menu, MF_STRING, EXIT, &HSTRING::from(tr("Exit", "Salir")));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Otherwise clicking outside does not close the menu.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
        chosen.0 as usize
    };
    match chosen {
        SAVE => save(config::current().seconds),
        RECORD => record(window),
        PAUSE => pause(window),
        UPDATE => update_now(window),
        SETTINGS => show("--settings"),
        LIBRARY => show("--library"),
        FOLDER => {
            if let Ok(folder) = clips_folder() {
                let _ = std::fs::create_dir_all(&folder);
                // The default action, not "open": that one skips a file manager set as the default.
                unsafe { ShellExecuteW(None, None, &HSTRING::from(folder.as_path()), None, None, SW_SHOWNORMAL) };
            }
        }
        EXIT => unsafe {
            let _ = DestroyWindow(window);
        },
        _ => {}
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_STATE => {
            return LRESULT(match (RECORDING.load(Relaxed), PAUSED.load(Relaxed)) {
                (false, _) => IDLE,
                (true, false) => ROLLING,
                (true, true) => HELD,
            });
        }
        WM_PAUSE => pause(window),
        WM_UPDATE => update_now(window),
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_RECORD => record(window),
        WM_HOTKEY if wparam.0 as i32 == HOTKEY2 => save(config::current().seconds2),
        WM_HOTKEY => save(config::current().seconds),
        WM_RECORDED => {
            toast::recording(false);
            PAUSED.store(false, Relaxed);
            unsafe {
                let _ = KillTimer(Some(window), BLINK);
            }
            show_icon(window);
            unsafe {
                let _ = PostMessageW(Some(window), WM_SAVED, WPARAM(0), LPARAM(0));
            }
        }
        // The session is ending: the file has to be closed now.
        WM_ENDSESSION if wparam.0 != 0 => finish_recording(),
        WM_RELOAD => {
            config::reload();
            register(window);
            return LRESULT(OURS.load(Relaxed) as isize);
        }
        WM_SAVED => {
            // A sound too: nothing shows over a game in exclusive full screen.
            let clip = SAVED.lock().ok().and_then(|mut c| c.take());
            if clip.is_some() {
                keep_within_limit();
            }
            let c = config::current();
            if c.sound {
                unsafe {
                    let _ = MessageBeep(if clip.is_some() { MB_ICONASTERISK } else { MB_ICONHAND });
                }
            }
            if c.card {
                toast::show(clip, c.corner);
            }
        }
        WM_NOTE => {
            let note = NOTE.lock().map(|n| n.clone()).unwrap_or_default();
            toast::note(settings::TITLE, &note, None, config::current().corner);
        }
        WM_TRAY if lparam.0 as u32 == WM_LBUTTONUP && RECORDING.load(Relaxed) => record(window),
        WM_TRAY if lparam.0 as u32 == WM_LBUTTONUP => show("--library"),
        WM_TRAY if lparam.0 as u32 == WM_RBUTTONUP => menu(window),
        WM_TIMER if wparam.0 == RETRY => register(window),
        WM_TIMER if wparam.0 == BLINK => {
            LIT.fetch_xor(true, Relaxed);
            show_icon(window);
        }
        WM_DESTROY => unsafe {
            finish_recording();
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
            PostQuitMessage(0);
        },
        m if m != 0 && m == TASKBAR.load(Relaxed) => show_icon(window),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn main() -> Result<()> {
    let exe = std::env::current_exe().unwrap_or_default().display().to_string().to_lowercase();
    let done = |result: std::io::Result<()>| {
        if let Err(e) = &result {
            eprintln!("Failed: {e}");
        }
        std::process::exit(i32::from(result.is_err()));
    };
    // Before the DPI call below: the window library sets its own.
    // Before the window too: what makes it close has to be left written.
    if let Some(data) = std::env::var_os("APPDATA") {
        log::init(&PathBuf::from(data).join("Talis Replay"));
    }
    match std::env::args().nth(1).as_deref() {
        Some("--install") => done(install::install(install::proposed())),
        Some("--update") => done(install::update()),
        Some("--uninstall") => done(install::uninstall()),
        // Opened by hand as TalisReplay-Setup.exe: it is the installer.
        None if exe.ends_with("setup.exe") => {
            setup::run(install::product());
            return Ok(());
        }
        Some(page @ ("--settings" | "--library")) => {
            settings::run(page == "--settings");
            return Ok(());
        }
        _ => {}
    }
    unsafe {
        // Opened again while running (from the Start menu): the clips.
        if FindWindowW(CLASS, None).is_ok() {
            show("--library");
            return Ok(());
        }
        // Real pixels: the desktop is captured at its true size.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&class);
        TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        // Never shown: it only receives.
        let window = CreateWindowExW(Default::default(), CLASS, CLASS, Default::default(), 0, 0, 0, 0, None, None, Some(instance.into()), None)?;
        WINDOW.store(window.0 as isize, Relaxed);
        register(window);
        let (sender, requests) = mpsc::channel();
        let _ = ENGINE.set(sender);
        std::thread::spawn(move || engine::run(requests));
        let owner = window.0 as usize;
        std::thread::spawn(move || update_on_start(owner));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
