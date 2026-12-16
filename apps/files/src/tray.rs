//! How the resident launcher is reached: its global shortcut, the icon next to the clock and messages from
//! the other Talis Files processes (the installer's "Try it now", Settings).

use std::{
    ffi::c_void,
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
    },
};

use futures::channel::mpsc::UnboundedSender;

use crate::{
    config::{self, Config, Hotkey},
    i18n::{tr, trf},
};

/// Name of the hidden window, so other processes can find the launcher.
const CLASS: &str = "TalisFilesLauncherWindow";
const WM_HOTKEY: u32 = 0x312;
/// Open the bar.
const WM_OPEN: u32 = 0x8000 + 1;
/// Mouse on the icon.
const WM_TRAY: u32 = 0x8000 + 2;
/// The settings changed.
const WM_RELOAD: u32 = 0x8000 + 3;
const NOREPEAT: u32 = 0x4000;
const SPACE: u32 = 0x20;
/// A key code that means nothing. Sent while Win is held, Windows no longer takes its release as "open Start".
const NOTHING: u32 = 0xE8;

#[repr(C)]
struct WindowClass {
    style: u32,
    procedure: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu: *const u16,
    name: *const u16,
}

#[repr(C)]
struct IconData {
    size: u32,
    window: isize,
    id: u32,
    flags: u32,
    callback: u32,
    icon: isize,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u8; 16],
    balloon_icon: isize,
}

#[repr(C)]
struct Message {
    window: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: [i32; 2],
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const WindowClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, instance: isize, param: isize) -> isize;
    fn DefWindowProcW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(message: *mut Message, window: isize, first: u32, last: u32) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn PostMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> i32;
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    fn AllowSetForegroundWindow(process: u32) -> i32;
    fn SetForegroundWindow(window: isize) -> i32;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(menu: isize, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(menu: isize, flags: u32, x: i32, y: i32, reserved: i32, window: isize, rect: *const c_void) -> i32;
    fn DestroyMenu(menu: isize) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn LoadImageW(instance: isize, name: usize, kind: u32, w: i32, h: i32, flags: u32) -> isize;
    fn GetSystemMetrics(index: i32) -> i32;
    fn RegisterHotKey(window: isize, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(window: isize, id: i32) -> i32;
    fn SetWindowsHookExW(kind: i32, procedure: unsafe extern "system" fn(i32, usize, isize) -> isize, instance: isize, thread: u32) -> isize;
    fn UnhookWindowsHookEx(hook: isize) -> i32;
    fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
    fn GetAsyncKeyState(key: i32) -> i16;
    fn keybd_event(key: u8, scan: u8, flags: u32, extra: usize);
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(action: u32, data: *const IconData) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

static PRESSED: OnceLock<UnboundedSender<()>> = OnceLock::new();
/// The message Windows sends when the taskbar is created again (Explorer restarted).
static TASKBAR: AtomicU32 = AtomicU32::new(0);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn settings() -> config::LauncherConfig {
    Config::load(&config::file()).0.launcher
}

/// Is no other program using this shortcut?
pub fn available(hotkey: Hotkey) -> bool {
    unsafe {
        let free = RegisterHotKey(0, 99, hotkey.modifiers() | NOREPEAT, SPACE) != 0;
        if free {
            UnregisterHotKey(0, 99);
        }
        free
    }
}

/// Sends the running launcher a message; false if there is none.
fn post(message: u32) -> bool {
    unsafe {
        let window = FindWindowW(wide(CLASS).as_ptr(), std::ptr::null());
        if window == 0 {
            return false;
        }
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        // Without this Windows would open the bar behind the window that asked for it.
        AllowSetForegroundWindow(process);
        PostMessageW(window, message, 0, 0) != 0
    }
}

pub fn open_running() {
    post(WM_OPEN);
}

pub fn reload_running() {
    post(WM_RELOAD);
}

fn icon_data(window: isize) -> IconData {
    // Zeroes are valid for every field.
    let mut data: IconData = unsafe { std::mem::zeroed() };
    data.size = std::mem::size_of::<IconData>() as u32;
    data.window = window;
    data.id = 1;
    data
}

/// Puts, updates or takes away the icon next to the clock.
fn show_icon(window: isize, show: bool, tip: &str) {
    const ADD: u32 = 0;
    const MODIFY: u32 = 1;
    const DELETE: u32 = 2;
    let mut data = icon_data(window);
    if !show {
        unsafe { Shell_NotifyIconW(DELETE, &data) };
        return;
    }
    data.flags = 0x1 | 0x2 | 0x4; // message, icon, tip
    data.callback = WM_TRAY;
    // Resource 1 of the .exe (see build.rs), at the small icon size.
    data.icon = unsafe { LoadImageW(GetModuleHandleW(std::ptr::null()), 1, 1, GetSystemMetrics(49), GetSystemMetrics(50), 0) };
    for (to, from) in data.tip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *to = from;
    }
    unsafe {
        if Shell_NotifyIconW(MODIFY, &data) == 0 {
            Shell_NotifyIconW(ADD, &data);
        }
    }
}

/// The keyboard hook, while the Windows key opens the launcher.
static HOOK: AtomicIsize = AtomicIsize::new(0);
/// The Windows key went down and nothing else has been pressed since.
static ALONE: AtomicBool = AtomicBool::new(false);

/// What to do with a key seen by the hook: (send the meaningless key, open the launcher). `repeat`: it was
/// already down; `modified`: Ctrl, Shift or Alt are held.
fn windows_key(alone: &mut bool, key: u32, down: bool, repeat: bool, modified: bool) -> (bool, bool) {
    let win = key == 0x5B || key == 0x5C;
    match (win, down) {
        (true, true) if !repeat => {
            *alone = !modified;
            (*alone, false)
        }
        (true, false) => {
            let open = std::mem::take(alone);
            // Again on release: having just sent input lets this process take the focus.
            (open, open)
        }
        (false, true) => {
            *alone = false;
            (false, false)
        }
        _ => (false, false),
    }
}

/// Runs on the thread of the hidden window for every key of the system: it only looks and lets it through.
unsafe extern "system" fn keyboard(code: i32, wparam: usize, lparam: isize) -> isize {
    const KEY_DOWN: usize = 0x100;
    const SYSTEM_KEY_DOWN: usize = 0x104;
    if code == 0 {
        // The first field of `KBDLLHOOKSTRUCT`.
        let key = unsafe { *(lparam as *const u32) };
        if key != NOTHING {
            let down = wparam == KEY_DOWN || wparam == SYSTEM_KEY_DOWN;
            // The hook runs before the state changes: "held" means this is a repetition.
            let held = |key: u32| unsafe { GetAsyncKeyState(key as i32) } < 0;
            let mut alone = ALONE.load(Ordering::Relaxed);
            let (mask, open) = windows_key(&mut alone, key, down, held(key), [0x10, 0x11, 0x12].into_iter().any(held));
            ALONE.store(alone, Ordering::Relaxed);
            if mask {
                unsafe {
                    keybd_event(NOTHING as u8, 0, 0, 0);
                    keybd_event(NOTHING as u8, 0, 2, 0);
                }
            }
            if open {
                let _ = PRESSED.get().map(|p| p.unbounded_send(()));
            }
        }
    }
    unsafe { CallNextHookEx(0, code, wparam, lparam) }
}

/// Puts or removes the hook. `true` if it is in place.
fn hook_windows_key(on: bool) -> bool {
    let now = HOOK.load(Ordering::Relaxed);
    if on && now == 0 {
        const KEYBOARD_LOW_LEVEL: i32 = 13;
        let hook = unsafe { SetWindowsHookExW(KEYBOARD_LOW_LEVEL, keyboard, GetModuleHandleW(std::ptr::null()), 0) };
        HOOK.store(hook, Ordering::Relaxed);
    } else if !on && now != 0 {
        unsafe { UnhookWindowsHookEx(now) };
        HOOK.store(0, Ordering::Relaxed);
    }
    HOOK.load(Ordering::Relaxed) != 0
}

/// Registers the shortcut and shows the icon as the settings say. False if there is no way left to open it.
fn apply(window: isize) -> bool {
    let now = settings();
    let registered = unsafe {
        UnregisterHotKey(window, 1);
        RegisterHotKey(window, 1, now.shortcut.modifiers() | NOREPEAT, SPACE) != 0
    };
    let keys = now.shortcut.label();
    let tip = match registered {
        true => format!("Talis Launcher — {keys}"),
        false => trf!("Talis Launcher — {keys} is taken by another program", "Talis Launcher — otro programa usa {keys}"),
    };
    show_icon(window, now.tray_icon, &tip);
    let hooked = hook_windows_key(now.windows_key);
    registered || now.tray_icon || hooked
}

fn menu(window: isize) {
    const OPEN: usize = 1;
    const FILES: usize = 2;
    const HIDE: usize = 3;
    let open = format!("{}\t{}", tr("Open Talis Launcher", "Abrir Talis Launcher"), settings().shortcut.label());
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, 0, OPEN, wide(&open).as_ptr());
        AppendMenuW(menu, 0, FILES, wide(tr("Open Talis Files", "Abrir Talis Files")).as_ptr());
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        AppendMenuW(menu, 0, HIDE, wide(tr("Hide icon", "Quitar icono")).as_ptr());
        let mut at = Point { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // Otherwise clicking outside does not close the menu.
        SetForegroundWindow(window);
        // Returns the chosen entry instead of sending it as a command.
        let chosen = TrackPopupMenu(menu, 0x100 | 0x2, at.x, at.y, 0, window, std::ptr::null());
        DestroyMenu(menu);
        chosen as usize
    };
    match chosen {
        OPEN => {
            let _ = PRESSED.get().map(|p| p.unbounded_send(()));
        }
        FILES => {
            let _ = std::env::current_exe().and_then(|exe| Command::new(exe).spawn());
        }
        HIDE => {
            let path = config::file();
            let (mut config, problem) = Config::load(&path);
            // A file with mistakes is not overwritten.
            if problem.is_none() {
                config.launcher.tray_icon = false;
                if config.save(&path).is_ok() {
                    show_icon(window, false, "");
                }
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn procedure(window: isize, message: u32, wparam: usize, lparam: isize) -> isize {
    const LEFT_UP: u32 = 0x202;
    const RIGHT_UP: u32 = 0x205;
    match message {
        WM_HOTKEY | WM_OPEN => {
            let _ = PRESSED.get().map(|p| p.unbounded_send(()));
        }
        WM_TRAY if lparam as u32 == LEFT_UP => {
            let _ = PRESSED.get().map(|p| p.unbounded_send(()));
        }
        WM_TRAY if lparam as u32 == RIGHT_UP => menu(window),
        WM_RELOAD => {
            apply(window);
        }
        m if m != 0 && m == TASKBAR.load(Ordering::Relaxed) => {
            apply(window);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

/// Listens on a thread with its own message loop; every time the bar is asked for, `pressed` gets one.
pub fn listen(pressed: UnboundedSender<()>) {
    let _ = PRESSED.set(pressed);
    std::thread::spawn(|| unsafe {
        let class = wide(CLASS);
        let instance = GetModuleHandleW(std::ptr::null());
        let definition = WindowClass { style: 0, procedure, class_extra: 0, window_extra: 0, instance, icon: 0, cursor: 0, background: 0, menu: std::ptr::null(), name: class.as_ptr() };
        RegisterClassW(&definition);
        TASKBAR.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
        // Never shown: it only receives.
        let window = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, 0, 0, instance, 0);
        // With the shortcut taken and no icon there is nothing to do: the process exits.
        if window == 0 || !apply(window) {
            std::process::exit(1);
        }
        let mut message: Message = std::mem::zeroed();
        while GetMessageW(&mut message, 0, 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_windows_key_alone_opens() {
        let mut alone = false;
        let mut press = |key, down| windows_key(&mut alone, key, down, false, false);
        assert_eq!((press(0x5B, true), press(0x5B, false)), ((true, false), (true, true)));
        // Win+E is still Windows'.
        press(0x5B, true);
        press(0x45, true);
        press(0x45, false);
        assert_eq!(press(0x5B, false), (false, false));
        // Held down it repeats without starting over, and with Ctrl it is another shortcut.
        let mut alone = false;
        assert_eq!(windows_key(&mut alone, 0x5C, true, false, true), (false, false));
        assert_eq!(windows_key(&mut alone, 0x5C, true, true, false), (false, false));
        assert_eq!(windows_key(&mut alone, 0x5C, false, true, false), (false, false));
    }

    #[test]
    fn the_icon_structure_has_the_size_windows_expects() {
        assert_eq!(std::mem::size_of::<IconData>(), 976);
    }
}
