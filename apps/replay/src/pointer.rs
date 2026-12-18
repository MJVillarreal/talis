//! The mouse pointer. Desktop Duplication leaves it out of the picture, so it is drawn on each frame.

use windows::core::{Interface, Result};
use windows::Win32::{
    Graphics::{Direct3D11::*, Dxgi::IDXGISurface1, Gdi::DeleteObject},
    UI::WindowsAndMessaging::*,
};

/// What is showing and where; a change means the picture changed.
#[derive(Clone, Copy, PartialEq)]
pub struct Pointer {
    cursor: isize,
    x: i32,
    y: i32,
}

impl Pointer {
    /// The same, counted from the corner of a monitor.
    pub fn from(self, left: i32, top: i32) -> Pointer {
        Pointer { x: self.x - left, y: self.y - top, ..self }
    }
}

/// `None` while it is hidden, as games do.
pub fn current() -> Option<Pointer> {
    let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut info).ok()? };
    (info.flags.0 & CURSOR_SHOWING.0 != 0).then(|| Pointer { cursor: info.hCursor.0 as isize, x: info.ptScreenPos.x, y: info.ptScreenPos.y })
}

/// Side of the square GDI draws on: bigger than any pointer.
pub const PATCH: u32 = 128;

/// Draws on `frame`, a picture of the recorded monitor. Only the square under the pointer
/// goes through `patch`, a GDI compatible BGRA texture of `PATCH` a side: handing GDI the whole frame is costly.
pub unsafe fn draw(context: &ID3D11DeviceContext, frame: &ID3D11Texture2D, patch: &ID3D11Texture2D, pointer: Pointer, width: u32, height: u32) -> Result<()> {
    unsafe {
        let cursor = HCURSOR(pointer.cursor as *mut _);
        let mut icon = ICONINFO::default();
        GetIconInfo(cursor.into(), &mut icon)?;
        // They come as copies that must be freed.
        let _ = DeleteObject(icon.hbmMask.into());
        let _ = DeleteObject(icon.hbmColor.into());
        let (x, y) = (pointer.x - icon.xHotspot as i32, pointer.y - icon.yHotspot as i32);
        // The square stays inside the frame; the pointer is placed within it.
        let left = x.clamp(0, width.saturating_sub(PATCH) as i32);
        let top = y.clamp(0, height.saturating_sub(PATCH) as i32);
        if x - left >= PATCH as i32 || y - top >= PATCH as i32 || x + (PATCH as i32) < 0 || y + (PATCH as i32) < 0 {
            return Ok(()); // on another monitor
        }
        let under = D3D11_BOX { left: left as u32, top: top as u32, front: 0, right: left as u32 + PATCH, bottom: top as u32 + PATCH, back: 1 };
        context.CopySubresourceRegion(patch, 0, 0, 0, 0, frame, 0, Some(&under));
        let surface: IDXGISurface1 = patch.cast()?;
        let dc = surface.GetDC(false)?;
        let drawn = DrawIconEx(dc, x - left, y - top, cursor.into(), 0, 0, 0, None, DI_NORMAL);
        surface.ReleaseDC(None)?;
        context.CopySubresourceRegion(frame, 0, left as u32, top as u32, 0, patch, 0, None);
        drawn
    }
}
