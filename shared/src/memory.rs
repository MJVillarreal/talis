//! A minimized window keeps nothing it is not using: Windows takes its pages out of memory and brings back,
//! as they are touched, the few it takes to show the window again.

use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::{GetCurrentProcess, GetCurrentProcessId, SetProcessWorkingSetSize},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook},
        WindowsAndMessaging::{EVENT_SYSTEM_MINIMIZESTART, WINEVENT_OUTOFCONTEXT},
    },
};

unsafe extern "system" fn minimized(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    // -1 for both sizes asks for every page that can go.
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// Call once, from the thread that runs the windows: the notice arrives with its messages.
pub fn give_back_when_minimized() {
    unsafe {
        SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, std::ptr::null_mut(), Some(minimized), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
    }
}
