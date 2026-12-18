//! What is being played: the program in front, when it takes the whole screen.

use std::path::Path;

use windows::core::{HSTRING, PWSTR, w};
use windows::Win32::{
    Foundation::{CloseHandle, RECT},
    Graphics::Gdi::*,
    Storage::FileSystem::*,
    System::Threading::*,
    UI::WindowsAndMessaging::*,
};

/// A folder name for what is on screen, or nothing on the desktop and in windows.
pub fn name() -> Option<String> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() || window == GetShellWindow() {
            return None;
        }
        let mut at = RECT::default();
        GetWindowRect(window, &mut at).ok()?;
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor).ok().ok()?;
        let screen = monitor.rcMonitor;
        if at.left > screen.left || at.top > screen.top || at.right < screen.right || at.bottom < screen.bottom {
            return None;
        }
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let done = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        done.ok()?;
        let exe = String::from_utf16_lossy(&buffer[..length as usize]);
        let stem = Path::new(&exe).file_stem()?.to_string_lossy().into_owned();
        // The desktop and this program are not games.
        if stem.eq_ignore_ascii_case("explorer") || stem.eq_ignore_ascii_case("talis-replay") {
            return None;
        }
        tidy(&description(&exe).unwrap_or_default(), &stem)
    }
}

/// The name the program gives itself in its file.
unsafe fn description(exe: &str) -> Option<String> {
    unsafe {
        let file = HSTRING::from(exe);
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut at, mut length) = (std::ptr::null_mut(), 0);
        VerQueryValueW(data.as_ptr().cast(), w!(r"\VarFileInfo\Translation"), &mut at, &mut length).ok().ok()?;
        if length < 4 {
            return None;
        }
        let language = std::slice::from_raw_parts(at as *const u16, 2);
        let key = HSTRING::from(format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", language[0], language[1]));
        VerQueryValueW(data.as_ptr().cast(), &key, &mut at, &mut length).ok().ok()?;
        let text = std::slice::from_raw_parts(at as *const u16, length as usize);
        Some(String::from_utf16_lossy(text).trim_end_matches('\0').to_owned())
    }
}

/// The description, or the file's name when there is none worth using; without what a folder cannot hold.
fn tidy(description: &str, stem: &str) -> Option<String> {
    // Engine templates leave these.
    let generic = ["", "bootstrappackagedgame", "unrealgame", "game", "application"];
    let chosen = if generic.contains(&description.trim().to_ascii_lowercase().as_str()) {
        stem.trim_end_matches("-Win64-Shipping").trim_end_matches("-WinGDK-Shipping")
    } else {
        description
    };
    let clean: String = chosen.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*™®©"#.contains(*c)).take(60).collect();
    let clean = clean.trim().trim_end_matches('.').trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_readable_and_legal() {
        assert_eq!(tidy("Counter-Strike 2", "cs2").as_deref(), Some("Counter-Strike 2"));
        assert_eq!(tidy("", "Hogwarts-Win64-Shipping").as_deref(), Some("Hogwarts"));
        assert_eq!(tidy("BootstrapPackagedGame", "Lethal Company").as_deref(), Some("Lethal Company"));
        assert_eq!(tidy("Half: Life?\u{2122}.", "hl").as_deref(), Some("Half Life"));
        assert_eq!(tidy("..", "x"), None);
    }
}
