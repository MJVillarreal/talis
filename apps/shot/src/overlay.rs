//! The capture screen: the frozen desktop over every monitor, where the area is chosen and drawn on.

use std::{cell::RefCell, path::PathBuf, ptr::null_mut};

use talis_shared::{i18n::tr, share};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, SystemInformation::GetLocalTime},
    UI::{Controls::Dialogs::*, HiDpi::*, Input::Ime::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use crate::{
    draw::{self, Dib, Scene, wide},
    model::*,
};

const CLASS: &str = "TalisShotOverlay";
const CF_DIB: u32 = 8;
/// The timer that blinks the text cursor.
const BLINK: usize = 1;
/// The wait before a button under the mouse says its name and shortcut.
const TIP: usize = 2;

enum Drag {
    /// From the first corner.
    Select(Point),
    /// The grip, where it was pressed and the selection then.
    Adjust(Grip, Point, Rect),
    Draw,
    /// Selecting letters of the text being written.
    Letters,
    /// Moving the selected element (none) or pulling one of its handles, from here.
    Change(Option<Grab>, Point),
    /// In the picker: the square (true) or the hue strip.
    Pick(bool),
}

struct Overlay {
    shot: Dib,
    dim: Dib,
    back: Dib,
    /// The capture with the first `baked` shapes on it, so each frame only draws the one in progress.
    base: Dib,
    baked: usize,
    caret: bool,
    /// The last brush cursor made and for what.
    brush: Option<((Tool, i32, u32), HCURSOR)>,
    /// Where the window's (0, 0) is on the desktop.
    origin: Point,
    selection: Option<Rect>,
    shapes: Vec<Shape>,
    /// The drawings at each step, to go back and forth, and as of the last step.
    history: Vec<Vec<Shape>>,
    future: Vec<Vec<Shape>>,
    saved: Vec<Shape>,
    /// The selected element and how it was when the mouse took it.
    picked: Option<usize>,
    original: Option<Shape>,
    tool: Option<Tool>,
    color: u32,
    custom: u32,
    /// The picker is open, with this choice.
    picking: Option<Hsv>,
    width: i32,
    drag: Option<Drag>,
    /// The text being written: its place in `shapes`, its cursor and whether it is new.
    typing: Option<(usize, Edit, bool)>,
    hovered: Option<Button>,
    tip: bool,
    /// Which of `FONTS` the next text is written in.
    font: usize,
    hovered_font: Option<usize>,
    /// Whether boxes, ellipses and numbered circles come filled.
    filled: [bool; 3],
    /// The color of the numbers; without one, what suits the circle.
    ink: Option<u32>,
    hovered_setting: Option<Setting>,
    mouse: Point,
    sharing: Option<Sharing>,
    /// Asking whether to throw the drawings away.
    confirm: bool,
    /// The first half of a character that arrives in two, as emoji do.
    half: Option<u16>,
    /// How many characters before the cursor are still being composed.
    composing: usize,
    /// Quit the process when closed (one-shot captures).
    quits: bool,
}

/// What must be done after letting go of the state: dialogs and closing run their own message loops.
enum After {
    Nothing,
    Close,
    Save,
    Share,
}

/// Sharing: choosing how, or with the QR up. Dropping it stops serving and removes the copy.
enum Sharing {
    Menu,
    Qr(share::Server, PathBuf),
}

impl Drop for Sharing {
    fn drop(&mut self) {
        if let Sharing::Qr(server, file) = self {
            server.stop();
            // A download under way may still hold it: it stays in the temporary folder.
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Where the custom color is remembered between captures.
fn color_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join(r"Talis Shot\color.txt"))
}

fn saved_color() -> u32 {
    let saved = color_file().and_then(|f| std::fs::read_to_string(f).ok());
    saved.and_then(|s| u32::from_str_radix(s.trim(), 16).ok()).unwrap_or(0x9d6ce8) & 0x00ff_ffff
}

fn save_color(color: u32) {
    if let Some(file) = color_file() {
        // Forgetting it is harmless: no error is shown.
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, format!("{color:06x}"));
    }
}

/// Is the capture screen already up?
pub fn open() -> bool {
    unsafe { !FindWindowW(wide(CLASS).as_ptr(), std::ptr::null()).is_null() }
}

/// Freezes the desktop and shows it. The caller runs the message loop.
pub fn capture(quits: bool) {
    let up = unsafe { FindWindowW(wide(CLASS).as_ptr(), std::ptr::null()) };
    if !up.is_null() {
        // It may have been left behind another window: asking again brings it back.
        unsafe { SetForegroundWindow(up) };
        return;
    }
    draw::start();
    talis_shared::theme::load_look();
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (width, height) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let Some(shot) = Dib::new(width, height) else { return };
        let screen = GetDC(null_mut());
        BitBlt(shot.dc, 0, 0, width, height, screen, x, y, SRCCOPY | CAPTUREBLT);
        ReleaseDC(null_mut(), screen);
        let (Some(dim), Some(back), Some(base)) = (draw::dimmed(&shot), Dib::new(width, height), Dib::new(width, height)) else { return };
        base.copy(point(0, 0), &shot, Rect::sized(0, 0, width, height));
        let state = Overlay { shot, dim, back, base, baked: 0, caret: true, brush: None, origin: point(x, y), selection: None, shapes: Vec::new(), history: Vec::new(), future: Vec::new(), saved: Vec::new(), picked: None, original: None, tool: None, color: COLORS[0], custom: saved_color(), picking: None, width: 4, drag: None, typing: None, hovered: None, tip: false, font: 0, hovered_font: None, filled: [false, false, true], ink: None, hovered_setting: None, mouse: point(0, 0), sharing: None, confirm: false, half: None, composing: 0, quits };
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let definition = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        // Registering twice fails and leaves the first, which is the same.
        RegisterClassW(&definition);
        let state = Box::into_raw(Box::new(RefCell::new(state)));
        let window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class.as_ptr(), wide("Talis Shot").as_ptr(), WS_POPUP, x, y, width, height, null_mut(), null_mut(), instance, state.cast());
        if window.is_null() {
            drop(Box::from_raw(state));
            return;
        }
        SetTimer(window, BLINK, GetCaretBlinkTime().clamp(200, 1200), None);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        SetFocus(window);
    }
}

/// The monitor holding `p` (window coordinates) and its scale.
fn monitor(p: Point, origin: Point) -> (Rect, f32) {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: p.x + origin.x, y: p.y + origin.y }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut other) = (96u32, 96u32);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut other);
        let r = info.rcMonitor;
        (Rect { left: r.left - origin.x, top: r.top - origin.y, right: r.right - origin.x, bottom: r.bottom - origin.y }, dpi as f32 / 96.0)
    }
}

impl Overlay {
    fn screen(&self) -> Rect {
        Rect::sized(0, 0, self.shot.width, self.shot.height)
    }

    /// Where the toolbar is: hidden while the mouse is selecting or drawing.
    fn bar(&self) -> Option<(Point, f32)> {
        // Picking a color drags too, but the bar stays.
        self.bar_place().filter(|_| matches!(self.drag, None | Some(Drag::Pick(_))))
    }

    fn bar_place(&self) -> Option<(Point, f32)> {
        let selection = self.selection?;
        let (screen, scale) = monitor(point(selection.right - 1, selection.bottom - 1), self.origin);
        let (width, height, _) = toolbar(scale);
        Some((place_bar(selection, width, height, screen, (8.0 * scale) as i32), scale))
    }

    fn button_at(&self, p: Point) -> Option<Option<Button>> {
        let (at, scale) = self.bar()?;
        let (width, height, places) = toolbar(scale);
        if !Rect::sized(at.x, at.y, width, height).contains(p) {
            return None;
        }
        // Over the bar, on a button or between two.
        Some(places.iter().find(|(_, r)| r.contains(point(p.x - at.x, p.y - at.y))).map(|b| b.0))
    }

    /// Removes the last shape for good (empty or abandoned ones) or returns it.
    fn discard(&mut self) {
        if self.shapes.pop().is_some() && self.baked > self.shapes.len() {
            self.rebake();
        }
    }

    /// Once nothing is being drawn, dragged or written, a change becomes a step that can be undone.
    fn settle(&mut self) {
        if self.drag.is_none() && self.typing.is_none() && self.shapes != self.saved {
            self.history.push(std::mem::replace(&mut self.saved, self.shapes.clone()));
            self.future.clear();
        }
    }

    fn deselect(&mut self) {
        if self.picked.take().is_some() {
            self.rebake();
        }
    }

    /// Selects the element under `p`, the one on top; the tools take its color, font and size.
    fn pick_at(&mut self, p: Point) -> bool {
        self.deselect();
        let Some(i) = self.shapes.iter().rposition(|s| s.hits(p) || draw::on_text(s, p)) else { return false };
        let shape = &self.shapes[i];
        (self.color, self.font, self.width) = (shape.color, shape.font, shape.width);
        self.picked = Some(i);
        self.rebake();
        true
    }

    /// The handle of the selected element under `p`, or `Some(None)` on its body.
    fn grab_at(&self, p: Point) -> Option<Option<Grab>> {
        let shape = self.shapes.get(self.picked?)?;
        let scale = monitor(p, self.origin).1;
        let near = (9.0 * scale) as i32;
        let handle = draw::handles(shape, scale).1.into_iter().find(|(_, at)| (at.x - p.x).abs() <= near && (at.y - p.y).abs() <= near);
        handle.map(|h| Some(h.0)).or_else(|| (shape.hits(p) || draw::on_text(shape, p)).then_some(None))
    }

    /// What colors, fonts and the wheel change: the text being written or the selected element.
    fn target(&mut self) -> Option<&mut Shape> {
        let i = self.typing.map(|t| t.0).or(self.picked)?;
        self.shapes.get_mut(i)
    }

    /// The finished shapes changed: the picture under the one in progress is started over.
    fn rebake(&mut self) {
        self.base.copy(point(0, 0), &self.shot, self.screen());
        self.baked = 0;
    }

    /// The text being written.
    fn written(&mut self) -> Option<(&mut Shape, &mut Edit)> {
        let (i, edit, _) = self.typing.as_mut()?;
        Some((self.shapes.get_mut(*i)?, edit))
    }

    fn set_color(&mut self, color: u32) {
        self.color = color;
        if let Some(shape) = self.target() {
            shape.color = color;
        }
    }

    /// Writes again on a text already there; the tools take its color, font and size.
    fn reopen(&mut self, i: usize, p: Point) {
        let shape = &self.shapes[i];
        (self.color, self.font, self.width) = (shape.color, shape.font, shape.width);
        let at = draw::text_index(shape, p);
        self.typing = Some((i, Edit { at, anchor: at }, false));
        self.caret = true;
        self.rebake();
    }

    fn undo(&mut self) {
        self.step(true);
    }

    fn redo(&mut self) {
        self.step(false);
    }

    fn step(&mut self, back: bool) {
        self.commit();
        self.deselect();
        self.settle();
        let (from, to) = if back { (&mut self.history, &mut self.future) } else { (&mut self.future, &mut self.history) };
        if let Some(shapes) = from.pop() {
            to.push(std::mem::replace(&mut self.shapes, shapes));
            self.saved = self.shapes.clone();
            self.rebake();
        }
    }

    /// Where the row of fonts goes while writing: under the bar, or over it at the bottom of the monitor.
    fn fonts_at(&self) -> Option<(Point, f32)> {
        let (at, scale) = self.bar().filter(|_| self.tool == Some(Tool::Text))?;
        let bar_height = toolbar(scale).1;
        let (width, height, _) = font_row(scale);
        let screen = monitor(at, self.origin).0;
        let below = at.y + bar_height + (6.0 * scale) as i32;
        let y = if below + height <= screen.bottom { below } else { at.y - height - (6.0 * scale) as i32 };
        let x = at.x.clamp(screen.left, (screen.right - width).max(screen.left));
        Some((point(x, y), scale))
    }

    /// Over the row of fonts: `Some(None)` is between two names.
    fn font_under(&self, p: Point) -> Option<Option<usize>> {
        let (at, scale) = self.fonts_at()?;
        let (width, height, places) = font_row(scale);
        Rect::sized(at.x, at.y, width, height).contains(p).then(|| places.iter().position(|r| r.contains(point(p.x - at.x, p.y - at.y))))
    }

    /// Where the row of options of the tool goes: where the fonts go, for the tools that are not the text.
    fn settings_at(&self) -> Option<(Point, f32, Tool)> {
        let tool = self.tool.filter(|t| *t != Tool::Text)?;
        let (at, scale) = self.bar()?;
        let bar_height = toolbar(scale).1;
        let (width, height, ..) = settings_row(tool, scale);
        let screen = monitor(at, self.origin).0;
        let below = at.y + bar_height + (6.0 * scale) as i32;
        let y = if below + height <= screen.bottom { below } else { at.y - height - (6.0 * scale) as i32 };
        let x = at.x.clamp(screen.left, (screen.right - width).max(screen.left));
        Some((point(x, y), scale, tool))
    }

    /// Over the row of options: `Some(None)` is between two buttons.
    fn setting_under(&self, p: Point) -> Option<Option<Setting>> {
        let (at, scale, tool) = self.settings_at()?;
        let (width, height, places, _) = settings_row(tool, scale);
        Rect::sized(at.x, at.y, width, height).contains(p).then(|| places.iter().find(|(_, r)| r.contains(point(p.x - at.x, p.y - at.y))).map(|s| s.0))
    }

    /// An option chosen: for what comes next and for the element being drawn, if there is one.
    fn choose_setting(&mut self, setting: Setting) {
        let tool = self.target().map(|s| s.tool).or(self.tool);
        let slot = match tool {
            Some(Tool::Box) => Some(0),
            Some(Tool::Ellipse) => Some(1),
            Some(Tool::Number) => Some(2),
            _ => None,
        };
        match setting {
            Setting::Outline | Setting::Filled => {
                let fill = setting == Setting::Filled;
                if let Some(slot) = slot {
                    self.filled[slot] = fill;
                }
                if let Some(shape) = self.target().filter(|s| s.tool.fills()) {
                    shape.fill = fill;
                }
            }
            Setting::Ink(ink) => {
                self.ink = ink;
                if let Some(shape) = self.target().filter(|s| s.tool == Tool::Number) {
                    shape.ink = ink;
                }
            }
        }
    }

    /// The font for what is being written and what comes after.
    fn choose_font(&mut self, font: usize) {
        self.font = font;
        if let Some(shape) = self.target() {
            shape.font = font;
        }
    }

    /// The height of the tooltip: under the bar, or over it at the bottom of the monitor.
    fn tip_at(&self) -> Option<i32> {
        let (at, scale) = self.bar().filter(|_| self.tip && self.hovered.is_some())?;
        let height = toolbar(scale).1;
        let screen = monitor(at, self.origin).0;
        let below = at.y + height + (18.0 * scale) as i32;
        // Not over the row of fonts.
        let taken = self.fonts_at().is_some_and(|(row, _)| row.y > at.y) || self.settings_at().is_some_and(|(row, ..)| row.y > at.y);
        Some(if !taken && below + (12.0 * scale) as i32 <= screen.bottom { below } else { at.y - (18.0 * scale) as i32 })
    }

    /// What of the screen differs from the darkened capture: the selection, its marks and the bar.
    fn damage(&self) -> Rect {
        let Some(selection) = self.selection else { return Rect::default() };
        let scale = monitor(point(selection.left, selection.top), self.origin).1;
        let px = |v: f32| (v * scale) as i32;
        let label = Rect::sized(selection.left, selection.top - px(30.0), px(130.0), px(52.0));
        let mut all = selection.inflate(px(8.0)).union(label);
        if let Some((at, scale)) = self.bar() {
            let (width, height, _) = toolbar(scale);
            // With room over and under it for the tooltip.
            all = all.union(Rect::sized(at.x, at.y, width, height).inflate((34.0 * scale) as i32));
        }
        if let Some(shape) = self.picked.and_then(|i| self.shapes.get(i)) {
            // Its handles can stick out of the capture.
            let (corners, grips) = draw::handles(shape, scale);
            for p in corners.into_iter().chain(grips.into_iter().map(|g| g.1)) {
                all = all.union(Rect::between(p, p).inflate(px(8.0)));
            }
        }
        if let Some((at, scale)) = self.fonts_at() {
            let (width, height, _) = font_row(scale);
            all = all.union(Rect::sized(at.x, at.y, width, height).inflate(2));
        }
        if let Some((at, scale, tool)) = self.settings_at() {
            let (width, height, ..) = settings_row(tool, scale);
            all = all.union(Rect::sized(at.x, at.y, width, height).inflate(2));
        }
        if let Some((at, scale)) = self.picker_at() {
            let (width, height, ..) = picker(scale);
            all = all.union(Rect::sized(at.x, at.y, width, height).inflate(2));
        }
        if let Some((at, scale)) = self.share_menu_at() {
            let (width, height, _) = share_menu(scale);
            all = all.union(Rect::sized(at.x, at.y, width, height).inflate(2));
        }
        if self.qr_at().is_some() || self.confirm {
            all = all.union(self.screen());
        }
        all
    }

    /// Where the picker goes: above the bar, or under it if there is no room.
    fn picker_at(&self) -> Option<(Point, f32)> {
        self.picking?;
        let (bar, scale) = self.bar_place()?;
        let (screen, _) = monitor(bar, self.origin);
        let (bar_width, bar_height, places) = toolbar(scale);
        let (width, height, ..) = picker(scale);
        let swatch = places.iter().find(|p| p.0 == Button::Mix).map_or(bar_width / 2, |p| (p.1.left + p.1.right) / 2);
        let x = (bar.x + swatch - width / 2).clamp(screen.left, (screen.right - width).max(screen.left));
        let above = bar.y - height - (8.0 * scale) as i32;
        let y = if above >= screen.top { above } else { bar.y + bar_height + (8.0 * scale) as i32 };
        Some((point(x, y), scale))
    }

    /// Where the menu of the share button goes: over it, or under the bar if there is no room.
    fn share_menu_at(&self) -> Option<(Point, f32)> {
        if !matches!(self.sharing, Some(Sharing::Menu)) {
            return None;
        }
        let (bar, scale) = self.bar_place()?;
        let (screen, _) = monitor(bar, self.origin);
        let (_, bar_height, places) = toolbar(scale);
        let (width, height, _) = share_menu(scale);
        let button = places.iter().find(|p| p.0 == Button::Share)?.1;
        let x = (bar.x + (button.left + button.right - width) / 2).clamp(screen.left, (screen.right - width).max(screen.left));
        let above = bar.y - height - (8.0 * scale) as i32;
        let y = if above >= screen.top { above } else { bar.y + bar_height + (8.0 * scale) as i32 };
        Some((point(x, y), scale))
    }

    /// The QR panel: in the middle of the monitor of the selection.
    fn qr_at(&self) -> Option<(Point, f32)> {
        if !matches!(self.sharing, Some(Sharing::Qr(..))) {
            return None;
        }
        let selection = self.selection?;
        let (screen, scale) = monitor(point(selection.right - 1, selection.bottom - 1), self.origin);
        let card = draw::qr_card(scale);
        Some((point((screen.left + screen.right - card.width) / 2, (screen.top + screen.bottom - card.height) / 2), scale))
    }

    /// Where the question about discarding goes: in the middle of the selection's monitor.
    fn confirm_at(&self) -> Option<(Point, f32)> {
        if !self.confirm {
            return None;
        }
        let selection = self.selection?;
        let (screen, scale) = monitor(point(selection.right - 1, selection.bottom - 1), self.origin);
        let (width, height, _) = dialog_places(scale, false);
        Some((point((screen.left + screen.right - width) / 2, (screen.top + screen.bottom - height) / 2), scale))
    }

    fn confirm_button(&self, p: Point) -> Option<usize> {
        let (at, scale) = self.confirm_at()?;
        dialog_places(scale, false).2.iter().position(|r| r.contains(point(p.x - at.x, p.y - at.y)))
    }

    /// Closes, asking first if something drawn would be lost.
    fn leave(&mut self) -> After {
        self.commit();
        if self.shapes.is_empty() || self.selection.is_none() {
            return After::Close;
        }
        self.picking = None;
        self.confirm = true;
        After::Nothing
    }

    fn on_share_row(&self, p: Point) -> bool {
        self.share_menu_at().is_some_and(|(at, scale)| share_menu(scale).2.contains(point(p.x - at.x, p.y - at.y)))
    }

    /// The color under the mouse in the square or the strip becomes the chosen one.
    fn pick(&mut self, p: Point, square: bool) {
        let (Some((at, scale)), Some(mut hsv)) = (self.picker_at(), self.picking) else { return };
        let (.., field, strip) = picker(scale);
        let r = if square { field } else { strip };
        let along = |v: i32, from: i32, size: i32| ((v - from) as f32 / (size - 1).max(1) as f32).clamp(0.0, 1.0);
        let (x, y) = (along(p.x - at.x, r.left, r.width()), along(p.y - at.y, r.top, r.height()));
        match square {
            true => (hsv.s, hsv.v) = (x, 1.0 - y),
            false => hsv.h = x,
        }
        self.picking = Some(hsv);
        self.custom = hsv.rgb();
        self.set_color(hsv.rgb());
    }

    /// Ends the text being written; an empty one is not kept.
    fn commit(&mut self) {
        if let Some((i, ..)) = self.typing.take() {
            if self.shapes.get(i).is_some_and(Shape::empty) {
                self.shapes.remove(i);
            }
            self.rebake();
        }
    }

    fn press(&mut self, p: Point, window: HWND) -> After {
        if self.confirm {
            match self.confirm_button(p) {
                Some(1) => return After::Close,
                Some(_) => self.confirm = false,
                None => {}
            }
            return After::Nothing;
        }
        match self.sharing {
            // "OK" or a click outside closes it.
            Some(Sharing::Qr(..)) => {
                let stays = self.qr_at().is_some_and(|(at, scale)| {
                    let card = draw::qr_card(scale);
                    let inside = point(p.x - at.x, p.y - at.y);
                    Rect::sized(at.x, at.y, card.width, card.height).contains(p) && !card.ok.contains(inside)
                });
                if !stays {
                    self.sharing = None;
                }
                return After::Nothing;
            }
            Some(Sharing::Menu) => {
                if self.on_share_row(p) {
                    return After::Share;
                }
                self.sharing = None;
                // On its button, that was all: it closes.
                if self.button_at(p).is_some() {
                    return After::Nothing;
                }
            }
            None => {}
        }
        let on_picker = self.picker_at().is_some_and(|(at, scale)| {
            let (width, height, ..) = picker(scale);
            Rect::sized(at.x, at.y, width, height).contains(p)
        });
        if let Some(font) = self.font_under(p).filter(|_| !on_picker) {
            if let Some(font) = font {
                self.choose_font(font);
            }
            return After::Nothing;
        }
        if let Some(setting) = self.setting_under(p).filter(|_| !on_picker) {
            if let Some(setting) = setting {
                self.choose_setting(setting);
            }
            return After::Nothing;
        }
        if let (Some((at, scale)), true) = (self.picker_at(), self.button_at(p).is_none()) {
            let (width, height, field, strip) = picker(scale);
            let inside = point(p.x - at.x, p.y - at.y);
            if Rect::sized(at.x, at.y, width, height).contains(p) {
                let part = if field.contains(inside) { Some(true) } else { strip.inflate((4.0 * scale) as i32).contains(inside).then_some(false) };
                if let Some(square) = part {
                    self.drag = Some(Drag::Pick(square));
                    self.pick(p, square);
                }
            } else {
                // A click outside only closes it: nothing gets drawn by mistake.
                self.picking = None;
            }
            return After::Nothing;
        }
        if let Some(button) = self.button_at(p) {
            return match button {
                Some(button) => {
                    // Colors apply to the text being written; anything else ends it.
                    if !matches!(button, Button::Color(_) | Button::Mix) {
                        self.commit();
                        self.deselect();
                    }
                    self.click(button, window)
                }
                None => After::Nothing,
            };
        }
        let reach = (6.0 * monitor(p, self.origin).1) as i32;
        let grip = self.selection.and_then(|s| grip_at(s, p, reach).map(|g| (g, s)));
        // The selected element comes first, with any tool: its handles and its body.
        if let Some(grab) = self.grab_at(p) {
            self.original = self.picked.and_then(|i| self.shapes.get(i).cloned());
            self.drag = Some(Drag::Change(grab, p));
            return After::Nothing;
        }
        self.deselect();
        // Without a tool, an element is taken and moved in one go.
        if self.tool.is_none() && grip.is_some_and(|g| g.0 == MOVE) && self.pick_at(p) {
            self.original = self.picked.and_then(|i| self.shapes.get(i).cloned());
            self.drag = Some(Drag::Change(None, p));
            return After::Nothing;
        }
        if self.tool == Some(Tool::Text) && grip.is_some_and(|g| g.0 == MOVE) {
            // On the text being written: its letters get selected.
            if let Some((shape, edit)) = self.written()
                && draw::on_text(shape, p)
            {
                let at = draw::text_index(shape, p);
                edit.go(at, unsafe { GetKeyState(VK_SHIFT as i32) } < 0);
                self.caret = true;
                self.drag = Some(Drag::Letters);
                return After::Nothing;
            }
            self.commit();
            if let Some(i) = self.shapes.iter().rposition(|s| draw::on_text(s, p)) {
                self.reopen(i, p);
                self.drag = Some(Drag::Letters);
                return After::Nothing;
            }
        }
        self.commit();
        match (grip, self.tool) {
            // Sides and corners resize with or without a tool; inside, the tool draws.
            (Some((grip, selection)), tool) if tool.is_none() || grip != MOVE => self.drag = Some(Drag::Adjust(grip, p, selection)),
            (_, Some(tool)) if self.selection.is_some() => {
                let fill = match tool {
                    Tool::Box => self.filled[0],
                    Tool::Ellipse => self.filled[1],
                    Tool::Number => self.filled[2],
                    _ => false,
                };
                let number = self.shapes.iter().filter(|s| s.tool == Tool::Number).count() as u32 + 1;
                self.shapes.push(Shape { tool, color: self.color, width: self.width, points: vec![p], text: String::new(), font: self.font, angle: 0.0, straight: None, fill, number, ink: self.ink });
                match tool {
                    Tool::Text => (self.typing, self.caret) = (Some((self.shapes.len() - 1, Edit::default(), true)), true),
                    // A numbered circle is one click.
                    Tool::Number => {}
                    _ => self.drag = Some(Drag::Draw),
                }
            }
            // Outside: a new selection. Drawings stay where they were put.
            _ => {
                self.selection = None;
                self.drag = Some(Drag::Select(p));
            }
        }
        After::Nothing
    }

    fn moved(&mut self, p: Point) {
        self.mouse = p;
        let screen = self.screen();
        match self.drag {
            Some(Drag::Select(from)) => self.selection = Some(Rect::between(from, p).within(screen)),
            Some(Drag::Adjust(grip, from, then)) => self.selection = Some(drag(then, grip, p.x - from.x, p.y - from.y, screen)),
            Some(Drag::Draw) => {
                let straight = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
                if let Some(shape) = self.shapes.last_mut() {
                    shape.extend(p, straight);
                }
            }
            Some(Drag::Pick(square)) => self.pick(p, square),
            Some(Drag::Change(grab, from)) => {
                let straight = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
                let (Some(original), Some(i)) = (&self.original, self.picked) else { return };
                let changed = match grab {
                    None => {
                        let mut shape = original.clone();
                        shape.shift(p.x - from.x, p.y - from.y);
                        shape
                    }
                    Some(Grab::Rotate) => original.rotated(draw::middle(original), from, p, straight),
                    Some(grab) => original.pulled(grab, from, p, straight),
                };
                if let Some(shape) = self.shapes.get_mut(i) {
                    *shape = changed;
                }
            }
            Some(Drag::Letters) => {
                if let Some((shape, edit)) = self.written() {
                    let at = draw::text_index(shape, p);
                    edit.go(at, true);
                }
            }
            None => {
                self.hovered = self.button_at(p).flatten();
                self.hovered_font = self.font_under(p).flatten();
                self.hovered_setting = self.setting_under(p).flatten();
            }
        }
    }

    fn release(&mut self) {
        match self.drag.take() {
            // A click without dragging takes the whole monitor under it.
            Some(Drag::Select(from)) if self.selection.is_none_or(|s| s.width() < 3 || s.height() < 3) => self.selection = Some(monitor(from, self.origin).0),
            // A click with a drawing tool, without dragging, selects what is under it.
            Some(Drag::Draw) if self.shapes.last().is_some_and(Shape::empty) => {
                self.discard();
                self.pick_at(self.mouse);
            }
            Some(Drag::Pick(_)) => save_color(self.custom),
            _ => {}
        }
    }

    fn click(&mut self, button: Button, window: HWND) -> After {
        match button {
            Button::Tool(tool) => self.tool = (self.tool != Some(tool)).then_some(tool),
            Button::Color(i) => {
                self.picking = None;
                self.set_color(COLORS[i]);
            }
            Button::Mix => {
                self.picking = match self.picking {
                    Some(_) => None,
                    None => {
                        self.set_color(self.custom);
                        Some(Hsv::of(self.custom))
                    }
                }
            }
            Button::Undo => self.undo(),
            Button::Redo => self.redo(),
            Button::Copy => return self.copy(window),
            Button::Save => return After::Save,
            Button::Share => {
                self.picking = None;
                self.sharing = Some(Sharing::Menu);
            }
            Button::Close => return self.leave(),
        }
        After::Nothing
    }

    fn picture(&self) -> Option<Dib> {
        let selection = self.selection.filter(|s| s.width() > 0 && s.height() > 0)?;
        draw::export(&self.shot, selection, &self.shapes)
    }

    fn copy(&mut self, window: HWND) -> After {
        self.commit();
        match self.picture() {
            // If the clipboard is busy the capture stays up to try again.
            Some(picture) if to_clipboard(window, &draw::clipboard_dib(&picture)) => After::Close,
            _ => After::Nothing,
        }
    }

    fn key(&mut self, key: u16, window: HWND) -> After {
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        if self.confirm {
            match key {
                VK_ESCAPE => self.confirm = false,
                VK_RETURN => return After::Close,
                _ => {}
            }
            return After::Nothing;
        }
        // While sharing only Esc does something: what was shared does not change under the QR.
        if self.sharing.is_some() {
            if key == VK_ESCAPE || key == VK_RETURN {
                self.sharing = None;
            }
            return After::Nothing;
        }
        if let Some((shape, edit)) = self.written() {
            let step = match key {
                VK_LEFT => Some(Move::Left),
                VK_RIGHT => Some(Move::Right),
                VK_UP => Some(Move::Up),
                VK_DOWN => Some(Move::Down),
                VK_HOME => Some(Move::Home),
                VK_END => Some(Move::End),
                _ => None,
            };
            let handled = match step {
                Some(to) => {
                    edit.step(&shape.text, to, shift);
                    true
                }
                None if key == VK_DELETE => {
                    edit.erase(&mut shape.text, false);
                    true
                }
                None if ctrl && key == 0x41 => {
                    edit.all(&shape.text);
                    true
                }
                None => false,
            };
            if handled {
                self.caret = true;
                return After::Nothing;
            }
        }
        match key {
            VK_DELETE | VK_BACK if self.typing.is_none() => {
                if let Some(i) = self.picked.take() {
                    self.shapes.remove(i);
                    self.rebake();
                }
            }
            // Tab goes through the fonts, also in the middle of a text; with Shift, backwards.
            VK_TAB if self.tool == Some(Tool::Text) => {
                let step = if unsafe { GetKeyState(VK_SHIFT as i32) } < 0 { FONTS.len() - 1 } else { 1 };
                self.choose_font((self.font + step) % FONTS.len());
            }
            // Esc drops a text just started; one written before is only left.
            VK_ESCAPE if self.typing.is_some() => {
                let new = self.typing.is_some_and(|t| t.2);
                if new {
                    self.typing = None;
                    self.discard();
                } else {
                    self.commit();
                }
            }
            VK_ESCAPE if self.picking.is_some() => self.picking = None,
            VK_ESCAPE if self.picked.is_some() => self.deselect(),
            // Pressing or letting go of Shift straightens at once, without moving the mouse.
            VK_SHIFT if matches!(self.drag, Some(Drag::Draw | Drag::Change(..))) => self.moved(self.mouse),
            VK_ESCAPE => return self.leave(),
            0x43 if ctrl => return self.copy(window), // C
            // Ctrl+Shift+S shares.
            0x53 if ctrl && shift => {
                self.commit();
                self.deselect();
                if self.bar().is_some() {
                    return self.click(Button::Share, window);
                }
            }
            0x53 if ctrl => {
                self.commit();
                return After::Save;
            }
            0x5A if ctrl && unsafe { GetKeyState(VK_SHIFT as i32) } < 0 => self.redo(), // Z
            0x5A if ctrl => self.undo(),
            0x59 if ctrl => self.redo(), // Y
            0x41 if ctrl => self.selection = Some(monitor(self.mouse, self.origin).0),
            VK_RETURN if self.typing.is_none() => return self.copy(window),
            // Letters and numbers choose tools and colors; while writing they are text.
            key if !ctrl && self.typing.is_none() && self.bar().is_some() => {
                if let Some(button) = button_for(key) {
                    return self.click(button, window);
                }
            }
            _ => {}
        }
        After::Nothing
    }

    fn compose(&mut self, with: &str, done: bool) {
        let before = self.composing;
        let Some((shape, edit)) = self.written() else { return };
        let length = edit.compose(&mut shape.text, before, with);
        self.composing = if done { 0 } else { length };
        self.caret = true;
    }

    fn typed(&mut self, unit: u16) {
        if self.confirm {
            return;
        }
        if (0xd800..0xdc00).contains(&unit) {
            self.half = Some(unit);
            return;
        }
        let half = self.half.take();
        self.caret = true;
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        let Some((shape, edit)) = self.written() else { return };
        match unit {
            8 => edit.erase(&mut shape.text, true),
            // Enter ends the text; with Shift it starts a new line.
            13 if shift => edit.replace(&mut shape.text, "\n"),
            13 => self.commit(),
            // Emoji arrive in two halves.
            0xdc00..0xe000 => {
                if let Some(Ok(c)) = half.and_then(|first| char::decode_utf16([first, unit]).next()) {
                    edit.replace(&mut shape.text, c.encode_utf8(&mut [0; 4]));
                }
            }
            // 127 is what Ctrl+Backspace sends.
            unit if unit >= 32 && unit != 127 => {
                if let Some(c) = char::from_u32(u32::from(unit)) {
                    edit.replace(&mut shape.text, c.encode_utf8(&mut [0; 4]));
                }
            }
            _ => {}
        }
    }

    fn paint(&mut self, target: HDC, damage: Rect) {
        let drawing = matches!(self.drag, Some(Drag::Draw)).then(|| self.shapes.len().checked_sub(1)).flatten();
        let active = self.typing.map(|t| t.0).or(drawing).or(self.picked);
        while self.baked < self.shapes.len() {
            if Some(self.baked) != active {
                draw::Canvas::over(&self.base).shape(&self.shapes[self.baked], point(0, 0));
            } else if active == drawing {
                // Still growing: it is baked once it is let go.
                break;
            }
            self.baked += 1;
        }
        let damage = damage.within(self.screen());
        let picking = self.picker_at().zip(self.picking).map(|((at, scale), hsv)| (at, scale, hsv));
        let scene = Scene { selection: self.selection, active: active.and_then(|i| self.shapes.get(i)), edit: self.typing.map(|t| (t.1, self.caret)), picked: self.picked.map(|_| monitor(self.mouse, self.origin).1), tool: self.tool, color: self.color, custom: self.custom, picker: picking, hovered: self.hovered, history: (!self.history.is_empty() || self.shapes != self.saved, !self.future.is_empty()), settings: self.settings_at().map(|(at, scale, tool)| draw::SettingsView { at, scale, tool, fill: match tool { Tool::Box => self.filled[0], Tool::Ellipse => self.filled[1], Tool::Number => self.filled[2], _ => false }, ink: self.ink, width: self.width, hovered: self.hovered_setting }), fonts: self.fonts_at().map(|(at, scale)| (at, scale, self.font, self.hovered_font)), tip: self.tip_at().filter(|_| self.sharing.is_none()), bar: self.bar(), share_menu: self.share_menu_at().map(|(at, scale)| (at, scale, self.on_share_row(self.mouse))), confirm: self.confirm_at().map(|(at, scale)| (at, scale, self.confirm_button(self.mouse))), qr: self.qr_at().and_then(|(at, scale)| match &self.sharing {
            Some(Sharing::Qr(server, _)) => Some((at, scale, server.code, server.url.as_str())),
            _ => None,
        }) };
        draw::scene(&self.back, &self.base, &self.dim, damage, &scene);
        unsafe { BitBlt(target, damage.left, damage.top, damage.width(), damage.height(), self.back.dc, damage.left, damage.top, SRCCOPY) };
    }

    fn cursor(&mut self) -> HCURSOR {
        let p = self.mouse;
        let system = |id| unsafe { LoadCursorW(null_mut(), id) };
        let over_picker = self.picker_at().is_some_and(|(at, scale)| {
            let (width, height, ..) = picker(scale);
            Rect::sized(at.x, at.y, width, height).contains(p)
        });
        // A hand over everything that can be pressed, the arrow over the rest of what floats.
        let pressed = |on: bool| system(if on { IDC_HAND } else { IDC_ARROW });
        if self.confirm {
            return pressed(self.confirm_button(p).is_some());
        }
        if let Some((at, scale)) = self.qr_at() {
            return pressed(draw::qr_card(scale).ok.contains(point(p.x - at.x, p.y - at.y)));
        }
        if over_picker {
            let on = self.picker_at().is_some_and(|(at, scale)| {
                let (.., field, strip) = picker(scale);
                let inside = point(p.x - at.x, p.y - at.y);
                field.contains(inside) || strip.inflate((4.0 * scale) as i32).contains(inside)
            });
            return pressed(on);
        }
        if let Some(button) = self.button_at(p) {
            let off = match button {
                Some(Button::Undo) => self.history.is_empty() && self.shapes == self.saved,
                Some(Button::Redo) => self.future.is_empty(),
                _ => false,
            };
            return pressed(button.is_some() && !off);
        }
        if let Some(font) = self.font_under(p) {
            return pressed(font.is_some());
        }
        if let Some(setting) = self.setting_under(p) {
            return pressed(setting.is_some());
        }
        if self.sharing.is_some() {
            return pressed(self.on_share_row(p));
        }
        let reach = (6.0 * monitor(p, self.origin).1) as i32;
        let grip = self.selection.and_then(|s| grip_at(s, p, reach));
        let drawing = matches!(self.drag, Some(Drag::Draw));
        let held = match self.drag {
            Some(Drag::Change(grab, _)) => Some(grab),
            None => self.grab_at(p),
            _ => None,
        };
        match held {
            Some(Some(Grab::Rotate)) => return system(IDC_HAND),
            Some(Some(Grab::Corner(0 | 2))) => return system(IDC_SIZENWSE),
            Some(Some(Grab::Corner(_))) => return system(IDC_SIZENESW),
            Some(_) => return system(IDC_SIZEALL),
            None => {}
        }
        if self.tool.is_none() && grip == Some(MOVE) && self.shapes.iter().any(|s| s.hits(p) || draw::on_text(s, p)) {
            return system(IDC_SIZEALL);
        }
        match (self.tool, grip) {
            // Over where it would draw: the tip of the stroke, as big as it will be.
            (Some(tool @ (Tool::Pencil | Tool::Marker | Tool::Line | Tool::Arrow | Tool::Box | Tool::Ellipse | Tool::Number)), grip) if drawing || grip == Some(MOVE) => {
                let key = (tool, self.width, self.color);
                if self.brush.is_none_or(|b| b.0 != key) {
                    if let Some((_, old)) = self.brush.take() {
                        unsafe { DestroyCursor(old) };
                    }
                    self.brush = Some((key, draw::brush_cursor(tool, self.width, self.color)));
                }
                self.brush.map_or_else(|| system(IDC_CROSS), |b| b.1)
            }
            (Some(Tool::Text), Some(MOVE)) => system(IDC_IBEAM),
            (None, Some(MOVE)) => system(IDC_SIZEALL),
            (_, Some(MOVE) | None) => system(IDC_CROSS),
            (_, Some(g)) if (g.left && g.top) || (g.right && g.bottom) => system(IDC_SIZENWSE),
            (_, Some(g)) if (g.right && g.top) || (g.left && g.bottom) => system(IDC_SIZENESW),
            (_, Some(g)) if g.left || g.right => system(IDC_SIZEWE),
            _ => system(IDC_SIZENS),
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Some((_, cursor)) = self.brush.take() {
            unsafe { DestroyCursor(cursor) };
        }
    }
}

fn to_clipboard(window: HWND, dib: &[u8]) -> bool {
    unsafe {
        if OpenClipboard(window) == 0 {
            return false;
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, dib.len());
        let to = GlobalLock(memory);
        let mut done = false;
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(dib.as_ptr(), to.cast(), dib.len());
            GlobalUnlock(memory);
            // From here the memory belongs to the clipboard.
            done = !SetClipboardData(CF_DIB, memory).is_null();
        }
        CloseClipboard();
        done
    }
}

/// "Talis Shot" with the date and time.
fn picture_name() -> String {
    let mut now = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut now) };
    format!("Talis Shot {:04}-{:02}-{:02} {:02}-{:02}-{:02}.png", now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond)
}

fn write_png(picture: &Dib, path: &std::path::Path) -> Result<(), String> {
    image::save_buffer(path, &draw::rgb(picture), picture.width as u32, picture.height as u32, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())
}

/// Offers a copy of the capture to the phone and puts its QR up.
fn share_by_qr(window: HWND, state: &RefCell<Overlay>) {
    let Some(picture) = state.borrow().picture() else { return };
    let file = std::env::temp_dir().join(picture_name());
    let started = write_png(&picture, &file).and_then(|()| share::start(vec![file.clone()]).map_err(|e| e.to_string()));
    match started {
        Ok(server) => {
            state.borrow_mut().sharing = Some(Sharing::Qr(server, file));
            // Not on top of everything: the first time, the Windows firewall asks and has to be seen.
            unsafe { SetWindowPos(window, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) };
        }
        Err(e) => {
            state.borrow_mut().sharing = None;
            unsafe { MessageBoxW(window, wide(&format!("{}: {e}", tr("Could not share", "No se pudo compartir"))).as_ptr(), wide("Talis Shot").as_ptr(), MB_ICONERROR) };
        }
    }
    unsafe { InvalidateRect(window, std::ptr::null(), 0) };
}

/// Asks where to save; `None` if cancelled.
fn ask_path(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let name = picture_name();
        let mut file = [0u16; 1024];
        for (to, from) in file.iter_mut().zip(name.encode_utf16()) {
            *to = from;
        }
        let filter = wide(&format!("{} (*.png)\0*.png\0", tr("PNG image", "Imagen PNG")));
        let folder = std::env::var_os("USERPROFILE").map(|home| wide(&PathBuf::from(home).join("Pictures").display().to_string()));
        let extension = wide("png");
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.lpstrInitialDir = folder.as_ref().map_or(std::ptr::null(), |f| f.as_ptr());
        dialog.lpstrDefExt = extension.as_ptr();
        dialog.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        (GetSaveFileNameW(&mut dialog) != 0).then(|| {
            let end = file.iter().position(|&c| c == 0).unwrap_or(file.len());
            PathBuf::from(String::from_utf16_lossy(&file[..end]))
        })
    }
}

fn save(window: HWND, state: &RefCell<Overlay>) {
    let Some(picture) = state.borrow().picture() else { return };
    // Nothing is borrowed while the dialog is up: it repaints this window.
    let Some(path) = ask_path(window) else { return };
    match write_png(&picture, &path) {
        Ok(()) => unsafe {
            DestroyWindow(window);
        },
        Err(e) => unsafe {
            MessageBoxW(window, wide(&format!("{}: {e}", tr("Could not save", "No se pudo guardar"))).as_ptr(), wide("Talis Shot").as_ptr(), MB_ICONERROR);
        },
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<Overlay>;
        if state.is_null() {
            return DefWindowProcW(window, message, wparam, lparam);
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            let state = Box::from_raw(state);
            if state.borrow().quits {
                PostQuitMessage(0);
            }
            return 0;
        }
        let state = &*state;
        match message {
            // What is being composed is drawn in the text itself, not in Windows' own box in a corner.
            WM_IME_SETCONTEXT => return DefWindowProcW(window, message, wparam, lparam & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)),
            WM_IME_STARTCOMPOSITION => return 0,
            // A click ends it first, so it stays where it was being written.
            WM_LBUTTONDOWN | WM_RBUTTONUP => {
                let context = ImmGetContext(window);
                ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_COMPLETE, 0);
                ImmReleaseContext(window, context);
            }
            _ => {}
        }
        let at = || point(i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
        // Messages that arrive while the state is in use (from a call made here) take the default.
        let Ok(mut overlay) = state.try_borrow_mut() else { return DefWindowProcW(window, message, wparam, lparam) };
        // What was on screen before this message, to repaint it too.
        let before = if message == WM_PAINT { Rect::default() } else { overlay.damage() };
        let hovered = overlay.hovered;
        let showed_qr = matches!(overlay.sharing, Some(Sharing::Qr(..)));
        let after = match message {
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(window, &mut paint);
                let r = paint.rcPaint;
                overlay.paint(dc, Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom });
                EndPaint(window, &paint);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_SETCURSOR => {
                SetCursor(overlay.cursor());
                return 1;
            }
            WM_LBUTTONDOWN => {
                KillTimer(window, TIP);
                overlay.tip = false;
                SetCapture(window);
                overlay.press(at(), window)
            }
            WM_MOUSEMOVE => {
                overlay.moved(at());
                After::Nothing
            }
            WM_LBUTTONUP => {
                overlay.release();
                ReleaseCapture();
                After::Nothing
            }
            // The right button backs out, like Esc.
            WM_RBUTTONUP => overlay.key(VK_ESCAPE, window),
            WM_MOUSEWHEEL if !overlay.confirm => {
                let step = if ((wparam >> 16) as u16 as i16) > 0 { 1 } else { -1 };
                overlay.width = (overlay.width + step).clamp(2, 16);
                let width = overlay.width;
                if let Some(shape) = overlay.target() {
                    shape.width = width;
                }
                After::Nothing
            }
            WM_KEYDOWN => overlay.key(wparam as u16, window),
            WM_KEYUP if wparam as u16 == VK_SHIFT => overlay.key(VK_SHIFT, window),
            WM_IME_COMPOSITION => {
                let context = ImmGetContext(window);
                let read = |what| {
                    let bytes = ImmGetCompositionStringW(context, what, null_mut(), 0).max(0);
                    let mut units = vec![0u16; bytes as usize / 2];
                    ImmGetCompositionStringW(context, what, units.as_mut_ptr().cast(), bytes as u32);
                    String::from_utf16_lossy(&units)
                };
                if lparam as u32 & GCS_RESULTSTR != 0 {
                    overlay.compose(&read(GCS_RESULTSTR), true);
                }
                if lparam as u32 & GCS_COMPSTR != 0 || lparam == 0 {
                    overlay.compose(&read(GCS_COMPSTR), false);
                }
                ImmReleaseContext(window, context);
                After::Nothing
            }
            WM_CHAR => {
                overlay.typed(wparam as u16);
                After::Nothing
            }
            WM_TIMER if wparam == TIP => {
                KillTimer(window, TIP);
                overlay.tip = true;
                After::Nothing
            }
            WM_TIMER if overlay.typing.is_some() => {
                overlay.caret = !overlay.caret;
                After::Nothing
            }
            WM_TIMER => return 0,
            _ => return DefWindowProcW(window, message, wparam, lparam),
        };
        if overlay.hovered != hovered {
            // Another button (or none): the wait starts over.
            overlay.tip = false;
            match overlay.hovered {
                Some(_) => SetTimer(window, TIP, 500, None),
                None => KillTimer(window, TIP) as usize,
            };
        }
        overlay.settle();
        let back_on_top = showed_qr && overlay.sharing.is_none();
        let now = overlay.damage();
        // With the mouse held Windows does not ask for the cursor: it is set here.
        let cursor = overlay.cursor();
        let changed = match (before == Rect::default(), now == Rect::default()) {
            (true, _) => now,
            (_, true) => before,
            _ => before.union(now),
        };
        drop(overlay);
        if back_on_top {
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }
        if message != WM_TIMER {
            SetCursor(cursor);
        }
        match after {
            After::Nothing => {
                if changed != Rect::default() {
                    let r = RECT { left: changed.left, top: changed.top, right: changed.right, bottom: changed.bottom };
                    InvalidateRect(window, &r, 0);
                }
            }
            After::Close => {
                DestroyWindow(window);
            }
            After::Save => save(window, state),
            After::Share => share_by_qr(window, state),
        }
        0
    }
}
