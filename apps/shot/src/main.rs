// No console window in the program that is installed.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod effects;
#[cfg(windows)]
mod draw;
#[cfg(windows)]
mod install;
#[cfg_attr(not(windows), allow(dead_code))]
mod model;
#[cfg(windows)]
mod overlay;
#[cfg(not(windows))]
mod raster;
#[cfg(windows)]
mod shortcut;
#[cfg(windows)]
mod tray;

#[cfg(not(windows))]
mod install_linux;
#[cfg(not(windows))]
mod linux;
#[cfg(not(windows))]
mod marks;

#[cfg(not(windows))]
fn main() {
    linux::main();
}

#[cfg(windows)]
use talis_shared::setup;
#[cfg(windows)]
use windows_sys::Win32::UI::{HiDpi::*, WindowsAndMessaging::*};

#[cfg(windows)]
fn main() {
    let exe = std::env::current_exe().unwrap_or_default().display().to_string().to_lowercase();
    let option = std::env::args().nth(1);
    let done = |result: std::io::Result<()>| {
        if let Err(e) = &result {
            eprintln!("Failed: {e}");
        }
        std::process::exit(i32::from(result.is_err()));
    };
    match option.as_deref() {
        Some("--install") => done(install::install(install::proposed())),
        Some("--update") => done(install::update()),
        Some("--uninstall") => done(install::uninstall()),
        // Opened by hand as TalisShot-Setup.exe: it is the installer (GPUI sets its own DPI mode).
        None if exe.ends_with("setup.exe") => return setup::run(install::product()),
        _ => {}
    }
    // Real pixels on every monitor.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match option.as_deref() {
        // One capture and out.
        Some("--capture") => {
            overlay::capture(true);
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                while overlay::open() && GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        // Opened again (from the Start menu) while running: capture.
        _ => {
            if !tray::ask_capture() {
                tray::run();
            }
        }
    }
}
