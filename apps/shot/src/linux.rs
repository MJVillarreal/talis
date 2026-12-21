//! Talis Shot on Linux: the desktop freezes, the area is chosen and marked, and it is copied or saved. Nothing stays
//! running: the shortcut (Print Screen) starts this program, and it ends with the capture.
//!
//! The picture of the desktop comes from the portal (`org.freedesktop.portal.Screenshot`), which is what Wayland offers
//! to everyone. A window of the compositor's overlay layer covers each monitor with its part of the picture.

use std::{cell::RefCell, io::Write as _, path::PathBuf, process::Command, rc::Rc, sync::Arc};

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, FocusHandle, Focusable, Hsla, ImageFormat, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder,
    PlatformDisplay, QuitMode, Render, RenderImage, ScrollDelta, ScrollEvent, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, div, fill, img,
    layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions}, point, prelude::*, px, rgb, rgba, size,
};
use image::{RgbaImage, imageops};
use talis_shared::{
    i18n::tr,
    picker::{ColorPicker, Picked},
    theme::{self, Lucide, lucide},
};

use crate::{
    install_linux as install,
    marks::{Mark, PICKS, Pick},
    model::{self, COLORS, Grip, Point, Rect, arrow_head, grip_at, stroke_width},
    raster,
};

/// What the bar is made of, in pixels: its width is fixed so that it can be placed exactly.
const BAR_WIDTH: i32 = 760;
const BAR_HEIGHT: i32 = 44;
/// The row of options under the bar, and the space between them.
const OPTIONS_HEIGHT: i32 = 38;
const BAR_GAP: i32 = 6;
/// How near a side has to be to be grabbed.
const REACH: i32 = 8;
/// The cross of the cursor is drawn this far up and left of the point the compositor reports, in pixels.
const CROSS: f32 = 1.0;

pub fn main() {
    let done = |result: std::io::Result<()>| {
        if let Err(e) = &result {
            eprintln!("Failed: {e}");
        }
        std::process::exit(i32::from(result.is_err()));
    };
    match std::env::args().nth(1).as_deref() {
        Some("--setup") => return talis_shared::setup::run(install::product()),
        // The same options as the installer, as switches that apply at once.
        Some("--settings") => return talis_shared::setup::manage(install::product()),
        Some("--install") => done(install::install(true)),
        Some("--update") => done(install::update()),
        Some("--uninstall") => done(install::uninstall()),
        // `--capture` or nothing: the same.
        _ => {}
    }
    let Some(desktop) = grab() else {
        eprintln!("Talis Shot: the desktop gave no picture of the screen.");
        std::process::exit(1);
    };
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).with_quit_mode(QuitMode::Explicit).run(move |cx: &mut App| {
        theme::load_fonts(cx);
        gpui_component::init(cx);
        // The windows are as big as the monitor: no outline around them.
        gpui_component::Theme::update(cx, |theme| {
            theme.window_border = gpui::transparent_black();
            theme.window_radius = px(0.0);
        });
        let displays = cx.displays();
        if displays.is_empty() {
            cx.quit();
            return;
        }
        // The desktop is one picture with every monitor in it: each window takes its part.
        let bounds = upright(displays.iter().map(|d| d.bounds()).collect(), (desktop.width(), desktop.height()));
        let left = bounds.iter().map(|b| f32::from(b.origin.x)).fold(f32::MAX, f32::min);
        let top = bounds.iter().map(|b| f32::from(b.origin.y)).fold(f32::MAX, f32::min);
        let right = bounds.iter().map(|b| f32::from(b.origin.x + b.size.width)).fold(f32::MIN, f32::max);
        let scale = desktop.width() as f32 / (right - left).max(1.0);
        if std::env::var_os("TALIS_DEBUG").is_some() {
            eprintln!("desktop {}x{} bounds {bounds:?} scale {scale}", desktop.width(), desktop.height());
        }
        let all: Rc<RefCell<Vec<(usize, AnyWindowHandle)>>> = Rc::default();
        // In units of the monitors, with the top left corner of the desktop at 0, 0.
        let monitors: Vec<Rect> = bounds
            .iter()
            .map(|b| Rect::sized((f32::from(b.origin.x) - left) as i32, (f32::from(b.origin.y) - top) as i32, f32::from(b.size.width) as i32, f32::from(b.size.height) as i32))
            .collect();
        let screen = monitors.iter().skip(1).fold(monitors[0], |all, m| all.union(*m));
        let board = Rc::new(RefCell::new(Board {
            desktop: Arc::new(desktop.clone()),
            scale,
            screen,
            monitors: monitors.clone(),
            all: all.clone(),
            area: None,
            drag: Drag::None,
            marks: Vec::new(),
            undone: Vec::new(),
            drawing: None,
            tool: None,
            color: COLORS[0],
            custom: None,
            width: 3,
            filled: [false, false, true],
            ink: None,
            mouse: None,
            exact: (0.0, 0.0),
        }));
        for (index, display) in displays.iter().enumerate() {
            let b = bounds[index];
            let (x, y) = (((f32::from(b.origin.x) - left) * scale) as u32, ((f32::from(b.origin.y) - top) * scale) as u32);
            let (w, h) = (((f32::from(b.size.width)) * scale) as u32, ((f32::from(b.size.height)) * scale) as u32);
            let part = imageops::crop_imm(&desktop, x.min(desktop.width() - 1), y.min(desktop.height() - 1), w.max(1), h.max(1)).to_image();
            open_window(cx, display.clone(), b, index, part, model::point(monitors[index].left, monitors[index].top), board.clone(), all.clone());
        }
    });
}

/// Wayland gives the size of a monitor as it comes out of the panel: a turned one (portrait) is told as landscape. The
/// real sizes are the ones that make the monitors fill the picture of the desktop, so the turned ones are looked for.
/// What is told is kept when it already fits.
fn upright(told: Vec<Bounds<gpui::Pixels>>, desktop: (u32, u32)) -> Vec<Bounds<gpui::Pixels>> {
    let extent = |sizes: &[(f32, f32)]| {
        let right = told.iter().zip(sizes).map(|(b, s)| f32::from(b.origin.x) + s.0).fold(f32::MIN, f32::max);
        let bottom = told.iter().zip(sizes).map(|(b, s)| f32::from(b.origin.y) + s.1).fold(f32::MIN, f32::max);
        let left = told.iter().map(|b| f32::from(b.origin.x)).fold(f32::MAX, f32::min);
        let top = told.iter().map(|b| f32::from(b.origin.y)).fold(f32::MAX, f32::min);
        (right - left, bottom - top)
    };
    let told_sizes: Vec<(f32, f32)> = told.iter().map(|b| (f32::from(b.size.width), f32::from(b.size.height))).collect();
    let fits = |sizes: &[(f32, f32)]| {
        let (w, h) = extent(sizes);
        // Scaled desktops show a picture bigger than the space of the monitors, by the same amount on both sides.
        let (kx, ky) = (desktop.0 as f32 / w, desktop.1 as f32 / h);
        (kx - ky).abs() < 0.01 && kx >= 0.99
    };
    if told.len() > 12 || fits(&told_sizes) {
        return told;
    }
    for mask in 1u32..(1 << told.len()) {
        let sizes: Vec<(f32, f32)> = told_sizes.iter().enumerate().map(|(i, s)| if mask >> i & 1 == 1 { (s.1, s.0) } else { *s }).collect();
        if fits(&sizes) {
            return told.iter().zip(sizes).map(|(b, s)| Bounds::new(b.origin, size(px(s.0), px(s.1)))).collect();
        }
    }
    told
}

/// The picture of the whole desktop, from the portal or, failing that, from KDE's own tool.
fn grab() -> Option<RgbaImage> {
    let path = from_portal().or_else(from_spectacle)?;
    let picture = image::open(&path).ok()?.to_rgba8();
    // What the desktop saved for us is not kept.
    if path.starts_with(std::env::temp_dir()) || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| path.starts_with(dir)) {
        let _ = std::fs::remove_file(&path);
    }
    Some(picture)
}

fn from_portal() -> Option<PathBuf> {
    use ashpd::desktop::screenshot::Screenshot;
    futures::executor::block_on(async {
        let answer = Screenshot::request().interactive(false).modal(false).send().await.ok()?.response().ok()?;
        file_path(answer.uri().as_str())
    })
}

/// `file:///tmp/Screenshot%20x.png` as a path.
fn file_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

fn from_spectacle() -> Option<PathBuf> {
    let file = std::env::temp_dir().join(format!("talis-shot-{}.png", std::process::id()));
    let done = Command::new("spectacle").args(["-b", "-n", "-f", "-o"]).arg(&file).status().ok()?;
    (done.success() && file.is_file()).then_some(file)
}

fn open_window(cx: &mut App, display: Rc<dyn PlatformDisplay>, b: Bounds<gpui::Pixels>, index: usize, part: RgbaImage, offset: Point, board: Rc<RefCell<Board>>, all: Rc<RefCell<Vec<(usize, AnyWindowHandle)>>>) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(b)),
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Opaque,
        titlebar: None,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "talis-shot".into(),
            layer: Layer::Overlay,
            anchor: Anchor::all(),
            exclusive_zone: Some(px(-1.0)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        is_movable: false,
        ..Default::default()
    };
    let registry = all;
    let opening = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Shot::new(board, part, offset, index, window, cx));
        window.focus(&view.focus_handle(cx), cx);
        cx.new(|cx| gpui_component::Root::new(view, window, cx))
    });
    cx.spawn(async move |cx| {
        let Ok(handle) = opening.await else { return };
        registry.borrow_mut().push((index, handle.into()));
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    })
    .detach();
}

enum Drag {
    None,
    /// A new area is being chosen from this corner.
    Choosing(Point),
    /// A side, a corner or the whole of the area is being pulled; this was the last place of the mouse.
    Pulling(Grip, Point),
    Drawing,
}

/// A mark on the capture, with the picture that pixelates or blurs what is under it, if it is one of those.
struct Placed {
    mark: Mark,
    shade: Option<Arc<RenderImage>>,
}

/// What every window shows together: one selection and its marks over the whole desktop, in the units of the
/// monitors (the top left corner of the desktop is 0, 0).
struct Board {
    /// The picture of the whole desktop, in pixels.
    desktop: Arc<RgbaImage>,
    /// Pixels of the picture for each unit.
    scale: f32,
    screen: Rect,
    monitors: Vec<Rect>,
    all: Rc<RefCell<Vec<(usize, AnyWindowHandle)>>>,
    area: Option<Rect>,
    drag: Drag,
    marks: Vec<Placed>,
    undone: Vec<Placed>,
    drawing: Option<Placed>,
    tool: Option<Pick>,
    color: u32,
    /// A color of one's own, once chosen: it joins the six.
    custom: Option<u32>,
    width: i32,
    /// Whether boxes, ellipses and numbered circles come filled.
    filled: [bool; 3],
    /// The color of the numbers; without one, what suits the circle.
    ink: Option<u32>,
    /// Where the mouse is, and the same without rounding, to center what follows it.
    mouse: Option<Point>,
    exact: (f32, f32),
}

impl Board {
    /// Does the tool in hand come filled?
    fn fill(&self, pick: Pick) -> bool {
        match pick {
            Pick::Box => self.filled[0],
            Pick::Ellipse => self.filled[1],
            Pick::Number => self.filled[2],
            _ => false,
        }
    }

    /// The picture of what a pixelating or blurring mark covers, once done.
    fn shade(&self, mark: &Mark) -> Option<Arc<RenderImage>> {
        if !mark.pick.is_effect() {
            return None;
        }
        let (l, t, r, b) = mark.corners()?;
        let k = self.scale;
        let (x, y) = ((l.max(0) as f32 * k) as u32, (t.max(0) as f32 * k) as u32);
        let (w, h) = ((((r - l.max(0)) as f32 * k) as u32).min(self.desktop.width().saturating_sub(x)), (((b - t.max(0)) as f32 * k) as u32).min(self.desktop.height().saturating_sub(y)));
        if w == 0 || h == 0 {
            return None;
        }
        let mut done = crate::effects::effect(&imageops::crop_imm(&*self.desktop, x, y, w, h).to_image(), mark.pick == Pick::Pixelate, mark.level() * k);
        done.pixels_mut().for_each(|p| p.0.swap(0, 2));
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(done)])))
    }

    fn placed(&self, mark: Mark) -> Placed {
        Placed { shade: self.shade(&mark), mark }
    }

    /// The monitor that has this point, or the whole desktop.
    fn monitor_at(&self, p: Point) -> Rect {
        self.monitors.iter().find(|m| m.contains(p)).copied().unwrap_or(self.screen)
    }

    /// A point of a window as one of the desktop: `off` is where that window is in it.
    fn at(&self, p: gpui::Point<gpui::Pixels>, off: Point) -> Point {
        model::point(f32::from(p.x) as i32 + off.x, f32::from(p.y) as i32 + off.y)
    }

    fn press(&mut self, event: &MouseDownEvent, off: Point) {
        let p = self.at(event.position, off);
        if let Some(area) = self.area {
            // Marking: with a tool, inside the area.
            if let (Some(pick), true) = (self.tool, area.contains(p)) {
                let number = self.marks.iter().filter(|m| m.mark.pick == Pick::Number).count() as u32 + 1;
                // What is drawn is centered on the cross that is seen, not on the point under its corner.
                let seen = model::point((f32::from(event.position.x) - CROSS).floor() as i32 + off.x, (f32::from(event.position.y) - CROSS).floor() as i32 + off.y);
                let mark = Mark::new(pick, self.color, self.width, seen, self.fill(pick), number, self.ink);
                self.undone.clear();
                // A numbered circle is one click; the rest follow the mouse.
                if pick == Pick::Number {
                    let placed = self.placed(mark);
                    self.marks.push(placed);
                } else {
                    self.drawing = Some(Placed { mark, shade: None });
                    self.drag = Drag::Drawing;
                }
                return;
            }
            if let Some(grip) = grip_at(area, p, REACH) {
                self.drag = Drag::Pulling(grip, p);
                return;
            }
        }
        self.drag = Drag::Choosing(p);
        self.area = Some(Rect::between(p, p));
    }

    fn moved(&mut self, event: &MouseMoveEvent, off: Point) {
        let p = self.at(event.position, off);
        if self.tool.is_some() {
            self.mouse = Some(p);
            self.exact = (f32::from(event.position.x) + off.x as f32, f32::from(event.position.y) + off.y as f32);
        }
        match self.drag {
            Drag::Choosing(from) => self.area = Some(Rect::between(from, p).within(self.screen)),
            Drag::Pulling(grip, last) => {
                if let Some(area) = self.area {
                    self.area = Some(model::drag(area, grip, p.x - last.x, p.y - last.y, self.screen));
                    self.drag = Drag::Pulling(grip, p);
                }
            }
            Drag::Drawing => {
                let keep = self.area.unwrap_or(self.screen);
                if let Some(drawing) = &mut self.drawing {
                    drawing.mark.extend(model::point(p.x.clamp(keep.left, keep.right), p.y.clamp(keep.top, keep.bottom)), event.modifiers.shift);
                }
            }
            Drag::None => return,
        }
    }

    fn release(&mut self) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            // A click without dragging takes the whole monitor.
            Drag::Choosing(from) if self.area.is_some_and(|a| a.width() < 4 && a.height() < 4) => self.area = Some(self.monitor_at(from)),
            Drag::Drawing => {
                if let Some(drawing) = self.drawing.take().filter(|d| !d.mark.empty()) {
                    let placed = self.placed(drawing.mark);
                    self.marks.push(placed);
                }
            }
            _ => {}
        }
    }

    fn undo(&mut self) {
        if let Some(placed) = self.marks.pop() {
            self.undone.push(placed);
        }
    }

    fn redo(&mut self) {
        if let Some(placed) = self.undone.pop() {
            self.marks.push(placed);
        }
    }

    /// The chosen area with what was drawn on it.
    fn result(&self) -> Option<RgbaImage> {
        let area = self.area.filter(|a| a.width() > 0 && a.height() > 0)?;
        let k = self.scale;
        let (x, y) = ((area.left as f32 * k) as u32, (area.top as f32 * k) as u32);
        let (w, h) = (((area.width() as f32 * k) as u32).max(1), ((area.height() as f32 * k) as u32).max(1));
        let mut picture = imageops::crop_imm(&*self.desktop, x.min(self.desktop.width() - 1), y.min(self.desktop.height() - 1), w, h).to_image();
        raster::paint(&mut picture, &self.marks.iter().map(|m| m.mark.clone()).collect::<Vec<_>>(), model::point(area.left, area.top), k);
        Some(picture)
    }

    fn png(&self) -> Option<Vec<u8>> {
        let picture = self.result()?;
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(picture).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).ok()?;
        Some(bytes)
    }

    /// To the clipboard. `wl-copy` keeps serving it after this program is gone; without it, the clipboard of GPUI,
    /// which lasts as long as this program does (see `finish`).
    fn copy(&mut self, cx: &mut App) -> bool {
        let Some(bytes) = self.png() else { return false };
        let served = Command::new("wl-copy")
            .args(["--type", "image/png"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()
            .and_then(|mut child| {
                child.stdin.take()?.write_all(&bytes).ok()?;
                child.wait().ok()
            })
            .is_some_and(|status| status.success());
        if !served {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(ImageFormat::Png, bytes)));
        }
        served
    }

    fn save(&mut self) -> bool {
        let Some(bytes) = self.png() else { return false };
        let folder = std::env::var_os("HOME").map_or_else(std::env::temp_dir, |home| PathBuf::from(home).join("Pictures"));
        let _ = std::fs::create_dir_all(&folder);
        let name = format!("Talis Shot {}.png", chrono_like_now());
        std::fs::write(folder.join(name), bytes).is_ok()
    }

    /// Ends. If the clipboard is GPUI's own it must be kept a while: whoever pastes asks this program for it.
    fn finish(&mut self, served: bool, cx: &mut App) {
        if served {
            cx.quit();
            return;
        }
        for (_, handle) in self.all.borrow().iter() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(120)).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    fn copy_and_close(&mut self, cx: &mut App) {
        if self.area.is_none() {
            return;
        }
        let served = self.copy(cx);
        self.finish(served, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut App) {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        match key {
            "escape" => cx.quit(),
            "enter" => self.copy_and_close(cx),
            "c" if m.control => self.copy_and_close(cx),
            "s" if m.control => {
                if self.save() {
                    cx.quit();
                }
            }
            "z" if m.control && m.shift => self.redo(),
            "z" if m.control => self.undo(),
            "y" if m.control => self.redo(),
            _ if m.control || m.alt || m.platform => {}
            "p" => self.pick(Pick::Pencil),
            "l" => self.pick(Pick::Line),
            "a" => self.pick(Pick::Arrow),
            "r" => self.pick(Pick::Box),
            "e" => self.pick(Pick::Ellipse),
            "n" => self.pick(Pick::Number),
            "m" => self.pick(Pick::Marker),
            "x" => self.pick(Pick::Pixelate),
            "b" => self.pick(Pick::Blur),
            digit if digit.len() == 1 && ('1'..='6').contains(&digit.chars().next().unwrap_or(' ')) => {
                self.color = COLORS[digit.parse::<usize>().map_or(0, |n| n - 1)];
            }
            _ => {}
        }
    }

    fn pick(&mut self, pick: Pick) {
        self.tool = (self.tool != Some(pick)).then_some(pick);
    }

    fn wheel(&mut self, event: &ScrollEvent) {
        let steps = match event.delta {
            ScrollDelta::Lines(l) => l.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / 30.0,
        };
        self.width = (self.width + steps.signum() as i32 * i32::from(steps != 0.0)).clamp(1, 24);
    }
}

/// One window: the part of the desktop that is on its monitor. All of them share the `Board`.
struct Shot {
    focus: FocusHandle,
    /// What the window shows: the picture of this monitor, as GPUI wants it (BGRA).
    shown: Arc<RenderImage>,
    /// Where this monitor is in the desktop.
    offset: Point,
    index: usize,
    board: Rc<RefCell<Board>>,
    picker: Entity<ColorPicker>,
}

impl Shot {
    fn new(board: Rc<RefCell<Board>>, part: RgbaImage, offset: Point, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // GPUI keeps colors as blue, green, red.
        let mut bgra = part;
        bgra.pixels_mut().for_each(|p| p.0.swap(0, 2));
        let shown = Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]));
        let picker = cx.new(|cx| ColorPicker::new(window, cx));
        cx.subscribe_in(&picker, window, |this, _, Picked(color), _, cx| {
            {
                let mut board = this.board.borrow_mut();
                board.custom = Some(*color);
                board.color = *color;
            }
            this.sync(cx);
        })
        .detach();
        // To look at the bar without a mouse: TALIS_DEBUG_TOOL=number (or box, ellipse, blur…) starts with an area chosen.
        if let Ok(name) = std::env::var("TALIS_DEBUG_TOOL") {
            let mut b = board.borrow_mut();
            let monitor = b.monitor_at(offset);
            let (w, h) = (monitor.width(), monitor.height());
            if index == 0 {
                let all = b.screen;
                b.area = Some(Rect { left: all.left + all.width() / 4, top: all.top + all.height() / 4, right: all.left + all.width() * 3 / 4, bottom: all.top + all.height() * 3 / 4 });
                b.tool = [("pencil", Pick::Pencil), ("line", Pick::Line), ("arrow", Pick::Arrow), ("box", Pick::Box), ("ellipse", Pick::Ellipse), ("number", Pick::Number), ("marker", Pick::Marker), ("pixelate", Pick::Pixelate), ("blur", Pick::Blur)].into_iter().find(|(n, _)| *n == name).map(|(_, t)| t);
                b.mouse = Some(model::point(monitor.left + w / 2, monitor.top + h / 2));
                b.exact = ((monitor.left + w / 2) as f32, (monitor.top + h / 2) as f32);
                let mark = Mark::new(Pick::Number, b.color, b.width, model::point(monitor.left + w / 2 + 200, monitor.top + h / 2), true, 1, None);
                let placed = b.placed(mark);
                b.marks.push(placed);
            }
        }
        Shot { focus: cx.focus_handle(), shown, offset, index, board, picker }
    }

    /// Every window shows the same selection: all of them are drawn again after a change.
    fn sync(&self, cx: &mut Context<Self>) {
        cx.notify();
        let others: Vec<AnyWindowHandle> = self.board.borrow().all.borrow().iter().filter(|(i, _)| *i != self.index).map(|(_, h)| *h).collect();
        for handle in others {
            let _ = handle.update(cx, |_, window, _| window.refresh());
        }
    }

    /// Something done to the shared board, and then everything shown again.
    fn act(&mut self, cx: &mut Context<Self>, what: impl FnOnce(&mut Board, &mut App)) {
        what(&mut self.board.borrow_mut(), cx);
        self.sync(cx);
    }
}

/// `2026-12-21 15-04-05`, without a library for dates: the clock of the system, in UTC.
fn chrono_like_now() -> String {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Days since 1970 to a date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}-{:02}-{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

impl Focusable for Shot {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Paints one mark of the drawing. Numbered circles and what pixelates are made of elements, not painted here.
fn paint_mark(mark: &Mark, preview: bool, origin: gpui::Point<gpui::Pixels>, window: &mut Window) {
    let shape = &mark.shape;
    let at = |p: &Point| origin + point(px(p.x as f32), px(p.y as f32));
    let ink: Hsla = rgb(shape.color).into();
    let thick = px(stroke_width(shape.tool, shape.width) as f32);
    let stroke = |points: &[gpui::Point<gpui::Pixels>], color: Hsla, window: &mut Window| {
        let mut path = PathBuilder::stroke(thick);
        if let Some((first, rest)) = points.split_first() {
            path.move_to(*first);
            for p in rest {
                path.line_to(*p);
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    let corners = mark.corners();
    match mark.pick {
        Pick::Pencil => stroke(&shape.points.iter().map(at).collect::<Vec<_>>(), ink, window),
        Pick::Marker => stroke(&shape.points.iter().map(at).collect::<Vec<_>>(), ink.opacity(0.4), window),
        Pick::Line if shape.points.len() > 1 => stroke(&[at(&shape.points[0]), at(&shape.points[1])], ink, window),
        Pick::Arrow if shape.points.len() > 1 => {
            let (corners, base) = arrow_head(shape.points[0], shape.points[1], shape.width);
            stroke(&[at(&shape.points[0]), at(&base)], ink, window);
            let mut head = PathBuilder::fill();
            head.move_to(at(&corners[0]));
            head.line_to(at(&corners[1]));
            head.line_to(at(&corners[2]));
            head.close();
            if let Ok(head) = head.build() {
                window.paint_path(head, ink);
            }
        }
        Pick::Box => {
            if let Some((l, t, r, b)) = corners {
                if mark.fill {
                    window.paint_quad(fill(Bounds::new(at(&model::point(l, t)), size(px((r - l) as f32), px((b - t) as f32))), ink));
                } else {
                    let (a, b) = (shape.points[0], shape.points[1]);
                    stroke(&[at(&a), at(&model::point(b.x, a.y)), at(&b), at(&model::point(a.x, b.y)), at(&a)], ink, window);
                }
            }
        }
        Pick::Ellipse => {
            if let Some((l, t, r, b)) = corners {
                let (cx, cy, rx, ry) = ((l + r) as f32 / 2.0, (t + b) as f32 / 2.0, (r - l) as f32 / 2.0, (b - t) as f32 / 2.0);
                let ring: Vec<_> = (0..=64).map(|i| {
                    let angle = i as f32 / 64.0 * std::f32::consts::TAU;
                    origin + point(px(cx + rx * angle.cos()), px(cy + ry * angle.sin()))
                }).collect();
                if mark.fill {
                    let mut path = PathBuilder::fill();
                    path.move_to(ring[0]);
                    for p in &ring[1..] {
                        path.line_to(*p);
                    }
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, ink);
                    }
                } else {
                    stroke(&ring, ink, window);
                }
            }
        }
        // While it is being drawn, the area it will pixelate or blur is only outlined.
        Pick::Pixelate | Pick::Blur if preview => {
            if let Some((l, t, r, b)) = corners {
                let edge = [model::point(l, t), model::point(r, t), model::point(r, b), model::point(l, b), model::point(l, t)];
                let mut path = PathBuilder::stroke(px(1.0));
                path.move_to(at(&edge[0]));
                for p in &edge[1..] {
                    path.line_to(at(p));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(0xffffff));
                }
            }
        }
        _ => {}
    }
}

impl Render for Shot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let board = self.board.clone();
        let b = board.borrow();
        let off = self.offset;
        let p = theme::palette(true);
        let (area, marks, drawing) = (b.area, b.marks.iter().map(|m| m.mark.clone()).collect::<Vec<_>>(), b.drawing.as_ref().map(|d| d.mark.clone()));
        let (width, height) = (b.screen.right, b.screen.bottom);
        let screen = b.screen;
        let canvas = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let origin = bounds.origin - point(px(off.x as f32), px(off.y as f32));
                let quad = |r: Rect, color: gpui::Rgba, window: &mut Window| {
                    window.paint_quad(fill(Bounds::new(origin + point(px(r.left as f32), px(r.top as f32)), size(px(r.width() as f32), px(r.height() as f32))), color));
                };
                let dim = rgba(0x0000_0073);
                let Some(a) = area else {
                    quad(screen, rgba(0x0000_0040), window);
                    return;
                };
                // Everything but the area is darker.
                quad(Rect { left: 0, top: 0, right: width, bottom: a.top }, dim, window);
                quad(Rect { left: 0, top: a.bottom, right: width, bottom: height }, dim, window);
                quad(Rect { left: 0, top: a.top, right: a.left, bottom: a.bottom }, dim, window);
                quad(Rect { left: a.right, top: a.top, right: width, bottom: a.bottom }, dim, window);
                let keep = gpui::ContentMask { bounds: Bounds::new(origin + point(px(a.left as f32), px(a.top as f32)), size(px(a.width() as f32), px(a.height() as f32))) };
                window.with_content_mask(Some(keep), |window| {
                    for mark in &marks {
                        paint_mark(mark, false, origin, window);
                    }
                    if let Some(mark) = &drawing {
                        paint_mark(mark, true, origin, window);
                    }
                });
                // The border of the area and its handles.
                let line = rgba(0x2f7d_f6ff);
                for r in [
                    Rect { left: a.left - 1, top: a.top - 1, right: a.right + 1, bottom: a.top },
                    Rect { left: a.left - 1, top: a.bottom, right: a.right + 1, bottom: a.bottom + 1 },
                    Rect { left: a.left - 1, top: a.top, right: a.left, bottom: a.bottom },
                    Rect { left: a.right, top: a.top, right: a.right + 1, bottom: a.bottom },
                ] {
                    quad(r, line, window);
                }
                let (mx, my) = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
                for (x, y) in [(a.left, a.top), (mx, a.top), (a.right, a.top), (a.left, my), (a.right, my), (a.left, a.bottom), (mx, a.bottom), (a.right, a.bottom)] {
                    quad(Rect::sized(x - 3, y - 3, 6, 6), rgba(0xffff_ffff), window);
                }
            },
        )
        .absolute()
        .size_full();

        let mut root = div()
            .id("shot")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor_crosshair()
            .child(img(self.shown.clone()).absolute().size_full())
            .children(b.marks.iter().filter_map(|placed| {
                let (l, t, r, b) = placed.mark.corners()?;
                let shade = placed.shade.clone()?;
                Some(img(shade).absolute().left(px((l - off.x) as f32)).top(px((t - off.y) as f32)).w(px((r - l) as f32)).h(px((b - t) as f32)))
            }))
            .child(canvas)
            .children(b.marks.iter().filter(|m| m.mark.pick == Pick::Number).map(|placed| {
                let mark = &placed.mark;
                let (diameter, at) = (mark.radius() * 2.0, mark.shape.points[0]);
                let ink = rgb(mark.shape.color);
                div()
                    .absolute()
                    .left(px((at.x - off.x) as f32 + 0.5 - mark.radius()))
                    .top(px((at.y - off.y) as f32 + 0.5 - mark.radius()))
                    .size(px(diameter))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(ink)
                    .when(mark.fill, |d| d.bg(ink))
                    .text_color(rgb(mark.number_color()))
                    .text_size(px(diameter * if mark.number > 9 { 0.46 } else { 0.58 }))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(mark.number.to_string())
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.picker.update(cx, |picker, cx| picker.close(cx));
                let off = this.offset;
                this.act(cx, |board, _| board.press(event, off));
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let busy = {
                    let board = this.board.borrow();
                    board.tool.is_some() || !matches!(board.drag, Drag::None)
                };
                if busy {
                    let off = this.offset;
                    this.act(cx, |board, _| board.moved(event, off));
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.act(cx, |board, _| board.release())))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| this.act(cx, |board, _| board.wheel(event))))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.act(cx, |board, cx| board.key(event, cx))));

        // The bar shows once there is an area, and not while it is being chosen.
        if let (Some(a), false) = (area, matches!(b.drag, Drag::Choosing(_))) {
            // On the monitor that has the bottom right corner of the area.
            let monitor = b.monitor_at(model::point(a.right - 1, a.bottom - 1));
            let at = model::place_bar(a, BAR_WIDTH, BAR_HEIGHT, monitor, 8);
            let (tool, color, custom) = (b.tool, b.color, b.custom);
            let button = |id: &'static str, icon: Lucide, on: bool| {
                div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(32.0))
                    .rounded(px(8.0))
                    .text_color(rgb(p.text))
                    .when(on, |d| d.bg(rgb(p.selected)))
                    .hover(move |s| s.bg(rgb(p.selected)))
                    .cursor_pointer()
                    .child(lucide(icon, 17.0))
            };
            let icons = [
                (Pick::Pencil, Lucide::Pencil, "tool-pencil"),
                (Pick::Line, Lucide::Minus, "tool-line"),
                (Pick::Arrow, Lucide::MoveUpRight, "tool-arrow"),
                (Pick::Box, Lucide::Square, "tool-box"),
                (Pick::Ellipse, Lucide::Circle, "tool-ellipse"),
                (Pick::Number, Lucide::Hash, "tool-number"),
                (Pick::Marker, Lucide::Highlighter, "tool-marker"),
                (Pick::Pixelate, Lucide::Grid3x3, "tool-pixelate"),
                (Pick::Blur, Lucide::Droplet, "tool-blur"),
            ];
            let tools = PICKS.into_iter().filter_map(|t| icons.iter().find(|(i, _, _)| *i == t).copied()).map(|(t, icon, id)| {
                button(id, icon, tool == Some(t)).on_click(cx.listener(move |this, _, _, cx| this.act(cx, |board, _| board.pick(t))))
            });
            // The ring and the color are apart (a gap of a pixel): with the color under the ring its edge shows jagged.
            let swatch = |id: (&'static str, usize), c: u32, on: bool| {
                div()
                    .id(id)
                    .relative()
                    .flex_none()
                    .size(px(22.0))
                    .rounded_full()
                    .border_2()
                    .border_color(if on { rgb(p.accent) } else { rgb(p.line) })
                    .cursor_pointer()
                    .child(div().absolute().inset(px(1.5)).rounded_full().bg(rgb(c)))
            };
            let colors = COLORS.into_iter().enumerate().map(|(i, c)| {
                swatch(("color", i), c, color == c).on_click(cx.listener(move |this, _, _, cx| {
                    this.board.borrow_mut().color = c;
                    this.sync(cx);
                }))
            });
            // A color of one's own: opens the picker, and what is chosen stays here.
            let own = swatch(("color", 99), custom.unwrap_or(0x888888), custom == Some(color) && !COLORS.contains(&color))
                .child(div().absolute().inset(px(0.0)).flex().items_center().justify_center().child(lucide(if custom.is_some() { Lucide::Pipette } else { Lucide::Plus }, 11.0).text_color(rgb(0xffffff))))
                .on_click(cx.listener(|this, _, window, cx| {
                    let color = {
                        let board = this.board.borrow();
                        board.custom.unwrap_or(board.color)
                    };
                    this.picker.update(cx, |picker, cx| picker.toggle(color, true, window, cx));
                }));
            let separator = || div().flex_none().w(px(1.0)).h(px(22.0)).bg(rgb(p.line));
            let actions = [
                button("undo", Lucide::Undo2, false).on_click(cx.listener(|this, _, _, cx| this.act(cx, |board, _| board.undo()))),
                button("redo", Lucide::Redo2, false).on_click(cx.listener(|this, _, _, cx| this.act(cx, |board, _| board.redo()))),
                button("copy", Lucide::Copy, false).on_click(cx.listener(|this, _, _, cx| this.act(cx, |board, cx| board.copy_and_close(cx)))),
                button("save", Lucide::Save, false).on_click(cx.listener(|this, _, _, cx| {
                    if this.board.borrow_mut().save() {
                        cx.quit();
                    }
                })),
                button("close", Lucide::X, false).on_click(cx.listener(|_, _, _, cx| cx.quit())),
            ];
            root = root.child(
                div()
                    .absolute()
                    .left(px((at.x - off.x) as f32))
                    .top(px((at.y - off.y) as f32))
                    .w(px(BAR_WIDTH as f32))
                    .h(px(BAR_HEIGHT as f32))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .rounded(px(12.0))
                    .bg(rgb(p.chrome))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    // A press on the bar is not the start of another area.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(tools)
                    .child(separator())
                    .children(colors)
                    .child(own)
                    .child(separator())
                    .children(actions),
            );
            // Under the bar (or over it, with no room): how the mark in hand comes out.
            let below = at.y + BAR_HEIGHT + BAR_GAP + OPTIONS_HEIGHT <= monitor.bottom;
            let row_top = if below { at.y + BAR_HEIGHT + BAR_GAP } else { at.y - BAR_GAP - OPTIONS_HEIGHT };
            if let Some(pick) = tool {
                let filled = b.fill(pick);
                let option = |id: &'static str, label: &'static str, on: bool| {
                    div()
                        .id(id)
                        .flex_none()
                        .h(px(26.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .text_size(px(12.0))
                        .text_color(rgb(p.text))
                        .when(on, |d| d.bg(rgb(p.selected)))
                        .hover(move |s| s.bg(rgb(p.selected)))
                        .cursor_pointer()
                        .child(label)
                };
                let mut row = div()
                    .absolute()
                    .left(px((at.x - off.x) as f32))
                    .top(px((row_top - off.y) as f32))
                    .h(px(OPTIONS_HEIGHT as f32))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .rounded(px(10.0))
                    .bg(rgb(p.chrome))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                if pick.fills() {
                    let slot = match pick {
                        Pick::Box => 0,
                        Pick::Ellipse => 1,
                        _ => 2,
                    };
                    row = row
                        .child(option("fill-off", tr("Outline", "Sin relleno"), !filled).on_click(cx.listener(move |this, _, _, cx| {
                            this.board.borrow_mut().filled[slot] = false;
                            this.sync(cx);
                        })))
                        .child(option("fill-on", tr("Filled", "Con relleno"), filled).on_click(cx.listener(move |this, _, _, cx| {
                            this.board.borrow_mut().filled[slot] = true;
                            this.sync(cx);
                        })));
                }
                if pick == Pick::Number {
                    // The color of the number: automatic is white on a filled circle and the ring's color on an empty one.
                    let ink = b.ink;
                    row = row.child(div().flex_none().w(px(1.0)).h(px(18.0)).mx(px(2.0)).bg(rgb(p.line)));
                    row = row.child(option("ink-auto", tr("Auto", "Auto"), ink.is_none()).on_click(cx.listener(|this, _, _, cx| {
                        this.board.borrow_mut().ink = None;
                        this.sync(cx);
                    })));
                    for (i, c) in [0xffffffu32, 0x111111, 0xf5c518, 0xe5484d, 0x2f7df6].into_iter().enumerate() {
                        row = row.child(swatch(("ink", i), c, ink == Some(c)).on_click(cx.listener(move |this, _, _, cx| {
                            this.board.borrow_mut().ink = Some(c);
                            this.sync(cx);
                        })));
                    }
                }
                // The wheel changes the thickness of lines, the size of circles and the strength of pixelating and blurring.
                row = row.child(
                    div().px(px(6.0)).flex().items_center().gap(px(6.0)).text_size(px(12.0)).text_color(rgb(p.text)).child(
                        // A mouse of its own, drawn with its wheel filled: the one of the icon set is thin and crooked.
                        div()
                            .relative()
                            .flex_none()
                            .w(px(14.0))
                            .h(px(20.0))
                            .rounded(px(7.0))
                            .border_2()
                            .border_color(rgb(p.text))
                            .child(div().absolute().left(px(4.0)).top(px(2.0)).w(px(2.0)).h(px(5.0)).rounded_full().bg(rgb(p.accent))),
                    )
                    .child(if pick.is_effect() { format!("{} {}%", tr("Strength", "Intensidad"), (b.width * 100 + 12) / 24) } else { tr("Size", "Tamaño").to_owned() }),
                );
                root = root.child(row);
            }
            // The mouse with a tool in hand: the tip of the stroke as big as it will be, and the tool beside it.
            if let (Some(pick), Some(m)) = (tool, b.mouse) {
                let over_bar = (m.x >= at.x && m.x <= at.x + BAR_WIDTH && m.y >= at.y && m.y <= at.y + BAR_HEIGHT) || (m.y >= row_top && m.y <= row_top + OPTIONS_HEIGHT && m.x >= at.x && m.x <= at.x + BAR_WIDTH);
                if a.contains(m) && !over_bar && !matches!(b.drag, Drag::Pulling(..)) {
                    let radius = match pick {
                        Pick::Number => Mark::new(pick, color, b.width, m, false, 0, None).radius(),
                        Pick::Pixelate | Pick::Blur => 2.0,
                        _ => (stroke_width(model::Tool::Box, b.width) as f32 / 2.0).max(2.0),
                    };
                    let icon = icons.iter().find(|(i, _, _)| *i == pick).map_or(Lucide::Pencil, |(_, icon, _)| *icon);
                    let ink = rgb(color);
                    let hollow = pick == Pick::Number && !b.fill(pick);
                    let see = if pick == Pick::Marker { 0.4 } else { 1.0 };
                    let tip = div()
                        .absolute()
                        .left(px((b.exact.0 - CROSS).floor() - off.x as f32 - 0.5 - radius))
                        .top(px((b.exact.1 - CROSS).floor() - off.y as f32 + 0.5 - radius))
                        .size(px(radius * 2.0))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(0xffffff))
                        .when(!hollow && !pick.is_effect(), |d| d.bg(Hsla::from(ink).opacity(see)))
                        .child(div().absolute().inset(px(-2.0)).rounded_full().border_1().border_color(rgba(0x000000c8)));
                    let (bx, by) = ((b.exact.0 - CROSS).floor() - off.x as f32 + radius + 10.0, (b.exact.1 - CROSS).floor() - off.y as f32 + radius + 10.0);
                    let mark = |dx: f32, color: u32| div().absolute().left(px(bx + dx)).top(px(by + dx)).text_color(rgb(color)).child(lucide(icon, 16.0));
                    root = root.child(tip).child(mark(1.0, 0x000000)).child(mark(0.0, 0xffffff));
                }
            }
            // The picker of colors, next to the bar.
            root = root.child(div().absolute().left(px((at.x + BAR_WIDTH / 2 - 108 - off.x) as f32)).top(px((if below { row_top + OPTIONS_HEIGHT + BAR_GAP } else { (row_top - 230).max(monitor.top) } - off.y) as f32)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(self.picker.clone()));
            // Its size, small, on the corner of the area.
            root = root.child(
                div()
                    .absolute()
                    .left(px((a.left - off.x) as f32))
                    .top(px(((a.top - 24).max(0) - off.y) as f32))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .bg(rgb(p.chrome))
                    .text_size(px(11.0))
                    .text_color(rgb(p.dim))
                    .child(format!("{} × {}", (a.width() as f32 * b.scale) as i32, (a.height() as f32 * b.scale) as i32)),
            );
        }
        let _ = window;
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_monitor_is_found_by_the_picture_it_has_to_fill() {
        let at = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        // The right one is portrait but told as landscape.
        let told = vec![at(3840.0, 0.0, 1920.0, 1080.0), at(1920.0, 382.0, 1920.0, 1080.0), at(0.0, 382.0, 1920.0, 1080.0)];
        let real = upright(told.clone(), (4920, 1920));
        assert_eq!((f32::from(real[0].size.width), f32::from(real[0].size.height)), (1080.0, 1920.0));
        assert_eq!(f32::from(real[1].size.width), 1920.0);
        // Already right: nothing changes.
        let fine = vec![at(0.0, 0.0, 1920.0, 1080.0), at(1920.0, 0.0, 1920.0, 1080.0)];
        assert_eq!(upright(fine.clone(), (3840, 1080)), fine);
    }

    #[test]
    fn a_uri_becomes_a_path() {
        assert_eq!(super::file_path("file:///tmp/Screenshot%20a.png"), Some(std::path::PathBuf::from("/tmp/Screenshot a.png")));
        assert_eq!(super::file_path("https://x"), None);
    }

    #[test]
    fn the_date_of_a_file_name() {
        let now = super::chrono_like_now();
        assert_eq!(now.len(), 19);
        assert!(now.starts_with("20"));
    }
}
