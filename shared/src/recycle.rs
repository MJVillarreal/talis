//! Deleting to the Recycle Bin.

use std::path::Path;

#[cfg(windows)]
use windows::{
    Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW},
    core::PCWSTR,
};

/// To the Recycle Bin, never for good.
#[cfg(windows)]
pub fn recycle(path: &Path) -> bool {
    // The list of files ends with two zeros.
    let from: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0) as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut operation) == 0 && !operation.fAnyOperationsAborted.as_bool() }
}

/// To the trash of the desktop (freedesktop.org), never for good.
#[cfg(not(windows))]
pub fn recycle(path: &Path) -> bool {
    trash::delete(path).is_ok()
}
