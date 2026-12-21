//! A minimized window keeps nothing it is not using: the system takes its pages out of memory and brings back,
//! as they are touched, the few it takes to show the window again.

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::{GetCurrentProcess, GetCurrentProcessId, SetProcessWorkingSetSize},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook},
        WindowsAndMessaging::{EVENT_SYSTEM_MINIMIZESTART, WINEVENT_OUTOFCONTEXT},
    },
};

#[cfg(windows)]
unsafe extern "system" fn minimized(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    // -1 for both sizes asks for every page that can go.
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// Call once, from the thread that runs the windows: the notice arrives with its messages.
#[cfg(windows)]
pub fn give_back_when_minimized() {
    unsafe {
        SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, std::ptr::null_mut(), Some(minimized), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
    }
}

/// Wayland does not tell a program that its window was minimized, so there is nothing to wait for here: a program
/// calls `trim` itself when its window loses the focus. The function exists so both systems share the call.
#[cfg(not(windows))]
pub fn give_back_when_minimized() {}

/// Gives back to the system the memory the allocator holds free. Cheap when there is little to give.
#[cfg(not(windows))]
pub fn trim() {
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(windows)]
pub fn trim() {
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}
