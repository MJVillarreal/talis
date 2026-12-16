//! What stays running: the shortcut, the icon next to the clock and its menu.

use std::{
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
    time::Duration,
};

use talis_shared::{
    i18n::{tr, trf},
    update,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

use crate::{draw::wide, overlay};

/// Name of the hidden window, so other processes can find the running one.
const CLASS: &str = "TalisShotWindow";
const WM_CAPTURE: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_LEAVE: u32 = WM_APP + 3;
const HOTKEY: i32 = 1;
/// Retries Print Screen while another program holds it.
const RETRY: usize = 1;

pub const RELEASES: update::Source = update::Source { app: "shot", asset: "TalisShot-Setup.exe", version: env!("CARGO_PKG_VERSION") };

/// The message Windows sends when the taskbar is created again.
static TASKBAR: AtomicU32 = AtomicU32::new(0);
/// Holds Print Screen.
static OURS: AtomicBool = AtomicBool::new(false);
static NEWER: Mutex<Option<update::Release>> = Mutex::new(None);
static STARTED: OnceLock<()> = OnceLock::new();

fn running() -> HWND {
    unsafe { FindWindowW(wide(CLASS).as_ptr(), std::ptr::null()) }
}

/// Asks the running one for a capture; false if there is none.
pub fn ask_capture() -> bool {
    let window = running();
    if window.is_null() {
        return false;
    }
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        // Without this the capture screen would not get the keyboard.
        AllowSetForegroundWindow(process);
        PostMessageW(window, WM_CAPTURE, 0, 0) != 0
    }
}

/// Closes the running one and waits for it, so the executable can be replaced.
pub fn stop() {
    let window = running();
    if window.is_null() {
        return;
    }
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let handle = OpenProcess(SYNCHRONIZE, 0, process);
        PostMessageW(window, WM_LEAVE, 0, 0);
        if !handle.is_null() {
            WaitForSingleObject(handle, 10_000);
            CloseHandle(handle);
        }
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    // Zeroes are valid for every field.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data
}

fn shortcut() -> &'static str {
    tr("Print Screen", "ImprPant")
}

/// Puts or refreshes the icon next to the clock.
fn show_icon(window: HWND) {
    let mut data = icon_data(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    // Resource 1 of the .exe (see build.rs), at the small icon size.
    data.hIcon = unsafe { LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as *const u16, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0) };
    let tip = match OURS.load(Relaxed) {
        true => trf!("Talis Shot: {} to capture", "Talis Shot: {} para capturar", shortcut()),
        false => trf!("Talis Shot: another program is using {}", "Talis Shot: otro programa usa {}", shortcut()),
    };
    for (to, from) in data.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *to = from;
    }
    unsafe {
        if Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
            Shell_NotifyIconW(NIM_ADD, &data);
        }
    }
}

/// Takes Print Screen; while another program has it, tries again later.
fn register(window: HWND) {
    unsafe {
        UnregisterHotKey(window, HOTKEY);
        let ours = RegisterHotKey(window, HOTKEY, MOD_NOREPEAT, u32::from(VK_SNAPSHOT)) != 0;
        OURS.store(ours, Relaxed);
        if ours {
            KillTimer(window, RETRY);
        } else {
            SetTimer(window, RETRY, 5_000, None);
        }
    }
    show_icon(window);
}

fn menu(window: HWND) {
    const CAPTURE: usize = 1;
    const UPDATE: usize = 2;
    const EXIT: usize = 3;
    let newer = NEWER.lock().ok().and_then(|n| n.clone());
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        let capture = format!("{}\t{}", tr("Capture", "Capturar"), shortcut());
        AppendMenuW(menu, MF_STRING, CAPTURE, wide(&capture).as_ptr());
        if let Some(release) = &newer {
            AppendMenuW(menu, MF_STRING, UPDATE, wide(&trf!("Update to {}", "Actualizar a {}", release.version)).as_ptr());
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, EXIT, wide(tr("Exit", "Salir")).as_ptr());
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // Otherwise clicking outside does not close the menu.
        SetForegroundWindow(window);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, window, std::ptr::null());
        DestroyMenu(menu);
        chosen as usize
    };
    match chosen {
        CAPTURE => {
            // The menu takes a moment to fade: it must not end up in the capture.
            std::thread::sleep(Duration::from_millis(200));
            overlay::capture(false);
        }
        UPDATE => {
            if let Some(release) = newer {
                // The installer it downloads closes this process.
                std::thread::spawn(move || {
                    if let Err(e) = update::apply(&release) {
                        unsafe { MessageBoxW(std::ptr::null_mut(), wide(&e.to_string()).as_ptr(), wide("Talis Shot").as_ptr(), MB_ICONERROR) };
                    }
                });
            }
        }
        EXIT => unsafe {
            DestroyWindow(window);
        },
        _ => {}
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_HOTKEY | WM_CAPTURE => overlay::capture(false),
        WM_TRAY if lparam as u32 == WM_LBUTTONUP => overlay::capture(false),
        WM_TRAY if lparam as u32 == WM_RBUTTONUP => menu(window),
        WM_TIMER if wparam == RETRY => register(window),
        WM_LEAVE => unsafe {
            DestroyWindow(window);
        },
        WM_DESTROY => unsafe {
            Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
            PostQuitMessage(0);
        },
        m if m != 0 && m == TASKBAR.load(Relaxed) => show_icon(window),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

/// Runs until "Exit" (or an installer) closes it.
pub fn run() {
    if STARTED.set(()).is_err() || !running().is_null() {
        return;
    }
    std::thread::spawn(|| {
        if let Some(release) = update::check(&RELEASES) {
            if let Ok(mut newer) = NEWER.lock() {
                *newer = Some(release);
            }
        }
    });
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let definition = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&definition);
        TASKBAR.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Relaxed);
        // Never shown: it only receives.
        let window = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
        if window.is_null() {
            return;
        }
        register(window);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
