//! The "clip saved" card: drawn here, slides in at the top right, opens the clip on click.

use std::{cell::RefCell, path::PathBuf, time::Instant};

use talis_shared::{i18n::tr, theme};
use windows::core::{HSTRING, PCWSTR, w};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForSystem, Shell::ShellExecuteW, WindowsAndMessaging::*},
};

const CLASS: PCWSTR = w!("TalisReplayToast");
const TICK: usize = 1;
// Seconds.
const IN: f32 = 0.22;
const STAY: f32 = 4.5;
const OUT: f32 = 0.3;

struct Card {
    window: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    size: SIZE,
    /// Where it rests, and how far to the right it starts from.
    at: POINT,
    slide: i32,
    /// Seconds shown; the pointer over it holds the count.
    age: f32,
    /// Clicked: it leaves even with the pointer still over it.
    leaving: bool,
    ticked: Instant,
    clip: Option<PathBuf>,
}

thread_local!(static CARD: RefCell<Option<Card>> = const { RefCell::new(None) });

/// How much of the pixel at (x, y) is inside a rounded rectangle: 0 to 1.
pub fn coverage(x: f32, y: f32, width: f32, height: f32, radius: f32) -> f32 {
    let dx = (radius - x).max(x - (width - radius)).max(0.0);
    let dy = (radius - y).max(y - (height - radius)).max(0.0);
    (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
}

/// The age after `elapsed` seconds. The pointer over the card brings it back whole and restarts its stay.
fn advance(age: f32, elapsed: f32, held: bool) -> f32 {
    // A stall (opening the player) must not skip the animation.
    let next = age + elapsed.min(0.05);
    if held && next >= IN { IN } else { next }
}

/// Visibility (0 to 1) and remaining slide (1 to 0) at an age; `None` once gone.
fn pose(age: f32) -> Option<(f32, f32)> {
    if age < IN {
        let left = (1.0 - age / IN).powi(3); // ease out
        Some((1.0 - left, left))
    } else if age < IN + STAY {
        Some((1.0, 0.0))
    } else if age < IN + STAY + OUT {
        let gone = (age - IN - STAY) / OUT;
        let away = gone.powi(2); // ease in, the entrance backwards
        Some((1.0 - away, away))
    } else {
        None
    }
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xff) << 16 | rgb & 0xff00 | rgb >> 16)
}

/// The finished picture, premultiplied, in a memory DC.
unsafe fn draw(title: &str, detail: &str, scale: f32) -> Option<(HDC, HBITMAP, SIZE)> {
    unsafe {
        let px = |v: f32| (v * scale).round() as i32;
        let size = SIZE { cx: px(320.0), cy: px(76.0) };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy, // top down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dc = CreateCompatibleDC(None);
        SelectObject(dc, bitmap.into());
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size.cx * size.cy) as usize);

        let colors = theme::palette(true);
        pixels.fill(colors.chrome);
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let side = px(40.0);
        if let Ok(icon) = LoadImageW(Some(instance.into()), PCWSTR(1 as *const u16), IMAGE_ICON, side, side, LR_DEFAULTCOLOR) {
            let _ = DrawIconEx(dc, px(16.0), (size.cy - side) / 2, HICON(icon.0), side, side, 0, None, DI_NORMAL);
        }
        SetBkMode(dc, TRANSPARENT);
        for (text, top, height, weight, color) in [(title, 17.0, 17.0, FW_SEMIBOLD, colors.text), (detail, 42.0, 14.0, FW_NORMAL, colors.dim)] {
            let font = CreateFontW(-px(height), 0, 0, 0, weight.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"));
            let old = SelectObject(dc, font.into());
            SetTextColor(dc, colorref(color));
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let mut area = RECT { left: px(68.0), top: px(top), right: size.cx - px(14.0), bottom: size.cy };
            DrawTextW(dc, &mut wide, &mut area, DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        }
        let _ = GdiFlush();

        // GDI leaves no alpha: rounded corners and a thin border are set here.
        let (width, height, radius, line) = (size.cx as f32, size.cy as f32, 12.0 * scale, scale.round().max(1.0));
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % size.cx) as f32 + 0.5, (i as i32 / size.cx) as f32 + 0.5);
            let alpha = coverage(x, y, width, height, radius);
            let inner = coverage(x - line, y - line, width - 2.0 * line, height - 2.0 * line, radius - line);
            let color = if inner < 0.5 { colors.line } else { *pixel };
            let part = |shift: u32| ((((color >> shift) & 0xff) as f32 * alpha) as u32) << shift;
            *pixel = ((alpha * 255.0) as u32) << 24 | part(16) | part(8) | part(0);
        }
        Some((dc, bitmap, size))
    }
}

fn discard(card: Card) {
    unsafe {
        let _ = DestroyWindow(card.window);
        let _ = DeleteDC(card.dc);
        let _ = DeleteObject(card.bitmap.into());
    }
}

fn close() {
    // Taken out first: destroying the window calls back into this thread.
    if let Some(card) = CARD.take() {
        discard(card);
    }
}

fn tick() {
    let gone = CARD.with_borrow_mut(|card| {
        let Some(card) = card else { return false };
        let elapsed = card.ticked.elapsed().as_secs_f32();
        card.ticked = Instant::now();
        unsafe {
            let (mut pointer, mut area) = (POINT::default(), RECT::default());
            let _ = GetCursorPos(&mut pointer);
            let _ = GetWindowRect(card.window, &mut area);
            let held = !card.leaving && PtInRect(&area, pointer).as_bool();
            card.age = advance(card.age, elapsed, held);
            let Some((visible, away)) = pose(card.age) else { return true };
            let at = POINT { x: card.at.x + (card.slide as f32 * away) as i32, y: card.at.y };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (visible * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(card.window, None, Some(&at), Some(&card.size), Some(card.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
        false
    });
    if gone {
        close();
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => tick(),
        // Clicking it must not take the game's focus.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => unsafe {
            let clickable = CARD.with_borrow(|c| c.as_ref().is_some_and(|c| c.clip.is_some()));
            SetCursor(LoadCursorW(None, if clickable { IDC_HAND } else { IDC_ARROW }).ok());
            return LRESULT(1);
        },
        WM_LBUTTONUP => {
            let clip = CARD.with_borrow_mut(|c| {
                let card = c.as_mut().filter(|c| !c.leaving)?;
                card.leaving = true;
                card.age = card.age.max(IN + STAY);
                card.clip.clone()
            });
            if let Some(clip) = clip {
                unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(clip.as_path()), None, None, SW_SHOWNORMAL) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Shows the card for a saved clip, or for a failure (`None`). Call from the thread with the message loop.
pub fn show(clip: Option<PathBuf>, corner: u32) {
    let (title, detail) = match &clip {
        Some(_) => (tr("Clip saved", "Clip guardado"), tr("Click to open it", "Clic para abrirlo")),
        None => (tr("The clip could not be saved", "No se pudo guardar el clip"), tr("Try again in a few seconds", "Se puede volver a probar en unos segundos")),
    };
    note(title, detail, clip, corner);
}

/// The card with any words; a click opens `clip`.
pub fn note(title: &str, detail: &str, clip: Option<PathBuf>, corner: u32) {
    close();
    unsafe {
        let scale = GetDpiForSystem() as f32 / 96.0;
        let Some((dc, bitmap, size)) = draw(title, detail, scale) else { return };
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&class); // fails harmlessly after the first time
        let Ok(window) = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, CLASS, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None) else {
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bitmap.into());
            return;
        };
        // Not part of the next clip. TALIS_CAPTURABLE lets a screenshot of it be taken.
        if std::env::var_os("TALIS_CAPTURABLE").is_none() {
            let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        }
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), Default::default());
        let margin = (16.0 * scale) as i32;
        let (left, top) = (corner % 2 == 0, corner < 2);
        let at = POINT {
            x: if left { work.left + margin } else { work.right - size.cx - margin },
            y: if top { work.top + margin } else { work.bottom - size.cy - margin },
        };
        CARD.set(Some(Card { window, dc, bitmap, size, at, slide: (if left { -48.0 } else { 48.0 } * scale) as i32, age: 0.0, leaving: false, ticked: Instant::now(), clip }));
        tick();
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        SetTimer(Some(window), TICK, 15, None);
    }
}

thread_local!(static DOT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });

/// A red dot at the top left while recording: clicks go through it and it is not in the picture.
pub fn recording(on: bool) {
    unsafe {
        let old = DOT.replace(0);
        if old != 0 {
            let _ = DestroyWindow(HWND(old as *mut _));
        }
        if !on {
            return;
        }
        let scale = GetDpiForSystem() as f32 / 96.0;
        let side = (14.0 * scale).round() as i32;
        let margin = (14.0 * scale) as i32;
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let Ok(window) = CreateWindowExW(style, w!("STATIC"), None, WS_POPUP, margin, margin, side, side, None, None, None, None) else { return };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
        let dc = CreateCompatibleDC(None);
        SelectObject(dc, bitmap.into());
        let red = theme::palette(true).danger_fill;
        for (i, pixel) in std::slice::from_raw_parts_mut(bits as *mut u32, (side * side) as usize).iter_mut().enumerate() {
            let (x, y) = ((i as i32 % side) as f32 + 0.5, (i as i32 / side) as f32 + 0.5);
            let alpha = coverage(x, y, side as f32, side as f32, side as f32 / 2.0);
            let part = |shift: u32| ((((red >> shift) & 0xff) as f32 * alpha) as u32) << shift;
            *pixel = ((alpha * 255.0) as u32) << 24 | part(16) | part(8) | part(0);
        }
        if std::env::var_os("TALIS_CAPTURABLE").is_none() {
            let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let size = SIZE { cx: side, cy: side };
        let _ = UpdateLayeredWindow(window, None, None, Some(&size), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());
        DOT.set(window.0 as isize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_holds_the_card_and_brings_it_back() {
        assert_eq!(advance(IN + 4.0, 0.015, true), IN);
        assert_eq!(advance(IN + STAY + 0.1, 0.015, true), IN);
        assert_eq!(advance(1.0, 0.015, false), 1.0 + 0.015);
        assert_eq!(advance(IN + STAY, 2.0, false), IN + STAY + 0.05);
    }

    #[test]
    fn corners_are_cut_and_the_card_comes_and_goes() {
        assert_eq!(coverage(0.5, 0.5, 320.0, 76.0, 12.0), 0.0);
        assert_eq!(coverage(160.0, 0.5, 320.0, 76.0, 12.0), 1.0);
        assert_eq!(pose(0.0), Some((0.0, 1.0)));
        assert_eq!(pose(1.0), Some((1.0, 0.0)));
        assert_eq!(pose(IN + STAY + OUT), None);
    }
}
