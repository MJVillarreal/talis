//! The shortcut that captures: where it is kept and the card to change it.

use std::{cell::Cell, path::PathBuf, ptr::null_mut};

use talis_shared::{i18n::tr, shortcut, theme};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use crate::{
    draw::{self, Dib, wide},
    model::{Point, Rect, dialog_places, point},
    tray,
};

const CLASS: &str = "TalisShotShortcut";
const DEFAULT: &str = "PrintScreen";

fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join(r"Talis Shot\shortcut.txt"))
}

pub fn current() -> String {
    let saved = file().and_then(|f| std::fs::read_to_string(f).ok());
    saved.map(|s| s.trim().to_owned()).filter(|s| shortcut::keys(s).is_some()).unwrap_or_else(|| DEFAULT.into())
}

/// The shortcut as the person reads it.
pub fn label(text: &str) -> String {
    text.replace(DEFAULT, tr("Print Screen", "ImprPant"))
}

struct State {
    scale: f32,
    hovered: Cell<Option<usize>>,
}

/// Shows the card that waits for the new keys, in the middle of the monitor under the mouse.
pub fn choose() {
    unsafe {
        if !FindWindowW(wide(CLASS).as_ptr(), std::ptr::null()).is_null() {
            return;
        }
        draw::start();
        theme::load_look();
        let mut mouse = POINT { x: 0, y: 0 };
        GetCursorPos(&mut mouse);
        let monitor = MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut other) = (96u32, 96u32);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut other);
        let scale = dpi as f32 / 96.0;
        let (width, height, _) = dialog_places(scale, true);
        let r = info.rcMonitor;
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let definition = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&definition);
        let state = Box::into_raw(Box::new(State { scale, hovered: Cell::new(None) }));
        let window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class.as_ptr(), wide("Talis Shot").as_ptr(), WS_POPUP, (r.left + r.right - width) / 2, (r.top + r.bottom - height) / 2, width, height, null_mut(), null_mut(), instance, state.cast());
        if window.is_null() {
            drop(Box::from_raw(state));
            return;
        }
        let round = (28.0 * scale) as i32;
        SetWindowRgn(window, CreateRoundRectRgn(0, 0, width + 1, height + 1, round, round), 0);
        // While choosing, the current one must reach this window instead of capturing.
        tray::hold(false);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        SetFocus(window);
    }
}

/// A shortcut another program holds never gets here: its keys go to that program.
fn keep(window: HWND, text: &str) {
    if let Some(file) = file() {
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, text);
    }
    unsafe { DestroyWindow(window) };
}

fn paint(window: HWND, state: &State) {
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(window, &mut paint);
        let (width, height, _) = dialog_places(state.scale, true);
        if let Some(back) = Dib::new(width, height) {
            let note = tr("Press the new keys. Esc leaves it as it is.", "Presiona las teclas nuevas. Con Esc queda como está.");
            let text = label(&current());
            let buttons = [tr("Use Print Screen", "Usar ImprPant"), tr("Cancel", "Cancelar")];
            let card = draw::Dialog { title: tr("Capture shortcut", "Atajo para capturar"), body: note, big: Some(&text), buttons, danger: false, hovered: state.hovered.get() };
            draw::dialog(&back, &draw::Canvas::over(&back), &theme::palette(true), point(0, 0), state.scale, &card);
            BitBlt(dc, 0, 0, width, height, back.dc, 0, 0, SRCCOPY);
        }
        EndPaint(window, &paint);
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut State;
        if state.is_null() {
            return DefWindowProcW(window, message, wparam, lparam);
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            drop(Box::from_raw(state));
            tray::hold(true);
            return 0;
        }
        let state = &*state;
        let at: Point = point(i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
        let button = || dialog_places(state.scale, true).2.iter().position(|r: &Rect| r.contains(at));
        match message {
            WM_PAINT => paint(window, state),
            WM_ERASEBKGND => return 1,
            WM_MOUSEMOVE => {
                if state.hovered.replace(button()) != button() {
                    InvalidateRect(window, std::ptr::null(), 0);
                }
                // Here and not in WM_SETCURSOR, which comes before this says what is under the mouse.
                SetCursor(LoadCursorW(null_mut(), if button().is_some() { IDC_HAND } else { IDC_ARROW }));
            }
            WM_SETCURSOR => return 1,
            WM_LBUTTONUP => match button() {
                Some(0) => keep(window, DEFAULT),
                Some(_) => _ = DestroyWindow(window),
                None => {}
            },
            // Print Screen only says when it is let go.
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                let key = wparam as u16;
                let released = matches!(message, WM_KEYUP | WM_SYSKEYUP);
                if key == VK_ESCAPE && !released {
                    DestroyWindow(window);
                } else if released == (key == VK_SNAPSHOT) {
                    let down = |k: u16| GetKeyState(i32::from(k)) < 0;
                    let modifiers = u32::from(down(VK_MENU)) | u32::from(down(VK_CONTROL)) << 1 | u32::from(down(VK_SHIFT)) << 2 | u32::from(down(VK_LWIN) || down(VK_RWIN)) << 3;
                    if let Some(text) = shortcut::text(modifiers, u32::from(key)) {
                        keep(window, &text);
                    }
                }
            }
            _ => return DefWindowProcW(window, message, wparam, lparam),
        }
        0
    }
}
