//! Windows keeps invisible borders around a window, to resize it from. The acrylic look paints them, and they
//! show as a strip sticking out. While it is on they are removed, and resizing works from inside the window.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongPtrW(window: isize, index: i32, value: isize) -> isize;
    fn CallWindowProcW(previous: isize, window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
    fn GetWindowRect(window: isize, rect: *mut Rect) -> i32;
    fn SetWindowPos(window: isize, after: isize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn IsZoomed(window: isize) -> i32;
    fn GetDpiForWindow(window: isize) -> u32;
    fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
}

/// The window procedure of the interface library, which ours goes in front of.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);

/// How thick the invisible borders are.
fn border(window: isize) -> i32 {
    const SIZE_FRAME: i32 = 32;
    const PADDED_BORDER: i32 = 92;
    unsafe {
        let dpi = GetDpiForWindow(window);
        GetSystemMetricsForDpi(SIZE_FRAME, dpi) + GetSystemMetricsForDpi(PADDED_BORDER, dpi)
    }
}

/// What the pointer is over, near the edges of `rect`: the Windows code to resize from there. The plain top
/// edge is left to the interface library, which already handles it.
fn edge(rect: &Rect, border: i32, x: i32, y: i32) -> Option<isize> {
    let (left, right) = (x < rect.left + border, x >= rect.right - border);
    let (top, bottom) = (y < rect.top + border, y >= rect.bottom - border);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => 13,
        (_, true, true, _) => 14,
        (true, _, _, true) => 16,
        (_, true, _, true) => 17,
        (true, ..) => 10,
        (_, true, ..) => 11,
        (_, _, _, true) => 15,
        _ => return None,
    })
}

unsafe extern "system" fn procedure(window: isize, message: u32, wparam: usize, lparam: isize) -> isize {
    const NCCALCSIZE: u32 = 0x83;
    const NCHITTEST: u32 = 0x84;
    if ON.load(Relaxed) {
        let zoomed = unsafe { IsZoomed(window) != 0 };
        if message == NCCALCSIZE && wparam != 0 {
            // Maximized, the window reaches past the screen by the border: what is inside must not.
            if zoomed {
                // The first rectangle of the structure is the one to answer with.
                let rect = unsafe { &mut *(lparam as *mut Rect) };
                let by = border(window);
                (rect.left, rect.top, rect.right, rect.bottom) = (rect.left + by, rect.top + by, rect.right - by, rect.bottom - by);
            }
            return 0;
        }
        if message == NCHITTEST && !zoomed {
            let (x, y) = (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
            let mut rect = Rect::default();
            unsafe { GetWindowRect(window, &mut rect) };
            if let Some(code) = edge(&rect, border(window), x, y) {
                return code;
            }
        }
    }
    unsafe { CallWindowProcW(PREVIOUS.load(Relaxed), window, message, wparam, lparam) }
}

/// Removes or puts back the invisible borders of the program's window, without changing what is seen of it.
/// Not to be called while the window is painting: it resizes it.
pub fn borderless(window: isize, on: bool) {
    const PROCEDURE: i32 = -4;
    const KEEP_ORDER_AND_FOCUS_AND_RECALCULATE: u32 = 0x4 | 0x10 | 0x20;
    if ON.load(Relaxed) == on {
        return;
    }
    if PREVIOUS.load(Relaxed) == 0 {
        PREVIOUS.store(unsafe { SetWindowLongPtrW(window, PROCEDURE, procedure as *const () as isize) }, Relaxed);
    }
    ON.store(on, Relaxed);
    let mut r = Rect::default();
    unsafe {
        GetWindowRect(window, &mut r);
        if IsZoomed(window) == 0 {
            let by = if on { border(window) } else { -border(window) };
            (r.left, r.right, r.bottom) = (r.left + by, r.right - by, r.bottom - by);
        }
        SetWindowPos(window, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, KEEP_ORDER_AND_FOCUS_AND_RECALCULATE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners_resize() {
        let r = Rect { left: 100, top: 100, right: 300, bottom: 300 };
        let at = |x, y| edge(&r, 8, x, y);
        assert_eq!((at(101, 200), at(299, 200), at(200, 299)), (Some(10), Some(11), Some(15)));
        assert_eq!((at(101, 101), at(299, 101), at(101, 299), at(299, 299)), (Some(13), Some(14), Some(16), Some(17)));
        assert_eq!((at(200, 200), at(200, 101)), (None, None));
    }
}
