//! Talis Shot on Linux: the desktop freezes, the area is chosen and marked, and it is copied or saved. Nothing stays
//! running: the shortcut (Print Screen) starts this program, and it ends with the capture.
//!
//! The picture of the desktop comes from the portal (`org.freedesktop.portal.Screenshot`), which is what Wayland offers
//! to everyone. A window of the compositor's overlay layer covers each monitor with its part of the picture.

use std::{cell::RefCell, io::Write as _, path::PathBuf, process::Command, rc::Rc, sync::Arc};

use gpui::{
    AnyWindowHandle, App, Bounds, Context, FocusHandle, Focusable, Hsla, ImageFormat, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder,
    PlatformDisplay, QuitMode, Render, RenderImage, ScrollDelta, ScrollEvent, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, div, fill, img,
    layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions}, point, prelude::*, px, rgb, rgba, size,
};
use image::{RgbaImage, imageops};
use talis_shared::theme::{self, Lucide, lucide};

use crate::{
    install_linux as install,
    model::{self, COLORS, Grip, Point, Rect, Shape, TOOLS, Tool, arrow_head, grip_at, stroke_width},
    raster,
};

/// What the bar is made of, in pixels: its width is fixed so that it can be placed exactly.
const BAR_WIDTH: i32 = 570;
const BAR_HEIGHT: i32 = 44;
/// How near a side has to be to be grabbed.
const REACH: i32 = 8;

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
        let displays = cx.displays();
        if displays.is_empty() {
            cx.quit();
            return;
        }
        // The desktop is one picture with every monitor in it: each window takes its part.
        let bounds: Vec<Bounds<gpui::Pixels>> = displays.iter().map(|d| d.bounds()).collect();
        let left = bounds.iter().map(|b| f32::from(b.origin.x)).fold(f32::MAX, f32::min);
        let top = bounds.iter().map(|b| f32::from(b.origin.y)).fold(f32::MAX, f32::min);
        let right = bounds.iter().map(|b| f32::from(b.origin.x + b.size.width)).fold(f32::MIN, f32::max);
        let scale = desktop.width() as f32 / (right - left).max(1.0);
        let all: Rc<RefCell<Vec<(usize, AnyWindowHandle)>>> = Rc::default();
        for (index, display) in displays.iter().enumerate() {
            let b = display.bounds();
            let (x, y) = (((f32::from(b.origin.x) - left) * scale) as u32, ((f32::from(b.origin.y) - top) * scale) as u32);
            let (w, h) = (((f32::from(b.size.width)) * scale) as u32, ((f32::from(b.size.height)) * scale) as u32);
            let part = imageops::crop_imm(&desktop, x.min(desktop.width() - 1), y.min(desktop.height() - 1), w.max(1), h.max(1)).to_image();
            open_window(cx, display.clone(), index, part, scale, all.clone());
        }
    });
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

fn open_window(cx: &mut App, display: Rc<dyn PlatformDisplay>, index: usize, part: RgbaImage, scale: f32, all: Rc<RefCell<Vec<(usize, AnyWindowHandle)>>>) {
    let b = display.bounds();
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
    let size = (f32::from(b.size.width) as i32, f32::from(b.size.height) as i32);
    let registry = all.clone();
    let opening = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Shot::new(part, scale, size, index, all, cx));
        window.focus(&view.focus_handle(cx), cx);
        view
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

struct Shot {
    focus: FocusHandle,
    /// What the window shows: the picture of this monitor, as GPUI wants it (BGRA).
    shown: Arc<RenderImage>,
    /// The same, to make the final picture from.
    part: Arc<RgbaImage>,
    /// Pixels of the picture for each unit of the window.
    scale: f32,
    size: (i32, i32),
    index: usize,
    all: Rc<RefCell<Vec<(usize, AnyWindowHandle)>>>,
    area: Option<Rect>,
    drag: Drag,
    shapes: Vec<Shape>,
    undone: Vec<Shape>,
    drawing: Option<Shape>,
    tool: Option<Tool>,
    color: usize,
    width: i32,
}

impl Shot {
    fn new(part: RgbaImage, scale: f32, size: (i32, i32), index: usize, all: Rc<RefCell<Vec<(usize, AnyWindowHandle)>>>, cx: &mut Context<Self>) -> Self {
        // GPUI keeps colors as blue, green, red.
        let mut bgra = part.clone();
        bgra.pixels_mut().for_each(|p| p.0.swap(0, 2));
        let shown = Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]));
        Shot { focus: cx.focus_handle(), shown, part: Arc::new(part), scale, size, index, all, area: None, drag: Drag::None, shapes: Vec::new(), undone: Vec::new(), drawing: None, tool: None, color: 0, width: 3 }
    }

    fn screen(&self) -> Rect {
        Rect { left: 0, top: 0, right: self.size.0, bottom: self.size.1 }
    }

    fn at(&self, p: gpui::Point<gpui::Pixels>) -> Point {
        model::point(f32::from(p.x) as i32, f32::from(p.y) as i32)
    }

    /// The first press on a monitor makes the others go away: that is where the capture is.
    fn alone(&self, cx: &mut Context<Self>) {
        let me = self.index;
        for (index, handle) in self.all.borrow().iter() {
            if *index != me {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        self.all.borrow_mut().retain(|(index, _)| *index == me);
    }

    fn press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let p = self.at(event.position);
        self.alone(cx);
        if let Some(area) = self.area {
            // Marking: with a tool, inside the area.
            if let (Some(tool), true) = (self.tool, area.contains(p)) {
                let shape = Shape { tool, color: COLORS[self.color], width: self.width, points: vec![p], text: String::new(), font: 0, angle: 0.0, straight: None };
                self.drawing = Some(shape);
                self.drag = Drag::Drawing;
                self.undone.clear();
                cx.notify();
                return;
            }
            if let Some(grip) = grip_at(area, p, REACH) {
                self.drag = Drag::Pulling(grip, p);
                return;
            }
        }
        self.drag = Drag::Choosing(p);
        self.area = Some(Rect::between(p, p));
        cx.notify();
    }

    fn moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let p = self.at(event.position);
        match self.drag {
            Drag::Choosing(from) => self.area = Some(Rect::between(from, p).within(self.screen())),
            Drag::Pulling(grip, last) => {
                if let Some(area) = self.area {
                    self.area = Some(model::drag(area, grip, p.x - last.x, p.y - last.y, self.screen()));
                    self.drag = Drag::Pulling(grip, p);
                }
            }
            Drag::Drawing => {
                let keep = self.area.unwrap_or(self.screen());
                if let Some(shape) = &mut self.drawing {
                    shape.extend(model::point(p.x.clamp(keep.left, keep.right), p.y.clamp(keep.top, keep.bottom)), event.modifiers.shift);
                }
            }
            Drag::None => return,
        }
        cx.notify();
    }

    fn release(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            // A click without dragging takes the whole monitor.
            Drag::Choosing(_) if self.area.is_some_and(|a| a.width() < 4 && a.height() < 4) => self.area = Some(self.screen()),
            Drag::Drawing => {
                if let Some(shape) = self.drawing.take().filter(|s| !s.empty()) {
                    self.shapes.push(shape);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(shape) = self.shapes.pop() {
            self.undone.push(shape);
            cx.notify();
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(shape) = self.undone.pop() {
            self.shapes.push(shape);
            cx.notify();
        }
    }

    /// The chosen area with what was drawn on it.
    fn result(&self) -> Option<RgbaImage> {
        let area = self.area.filter(|a| a.width() > 0 && a.height() > 0)?;
        let k = self.scale;
        let (x, y) = ((area.left as f32 * k) as u32, (area.top as f32 * k) as u32);
        let (w, h) = (((area.width() as f32 * k) as u32).max(1), ((area.height() as f32 * k) as u32).max(1));
        let mut picture = imageops::crop_imm(&*self.part, x.min(self.part.width() - 1), y.min(self.part.height() - 1), w, h).to_image();
        raster::paint(&mut picture, &self.shapes, model::point(area.left, area.top), k);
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
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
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
    fn finish(&mut self, served: bool, cx: &mut Context<Self>) {
        if served {
            cx.quit();
            return;
        }
        for (_, handle) in self.all.borrow().iter() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(120)).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    fn copy_and_close(&mut self, cx: &mut Context<Self>) {
        if self.area.is_none() {
            return;
        }
        let served = self.copy(cx);
        self.finish(served, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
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
            "z" if m.control && m.shift => self.redo(cx),
            "z" if m.control => self.undo(cx),
            "y" if m.control => self.redo(cx),
            _ if m.control || m.alt || m.platform => {}
            "p" => self.pick(Tool::Pencil, cx),
            "l" => self.pick(Tool::Line, cx),
            "a" => self.pick(Tool::Arrow, cx),
            "r" => self.pick(Tool::Box, cx),
            "m" => self.pick(Tool::Marker, cx),
            "h" => self.pick(Tool::Cover, cx),
            digit if digit.len() == 1 && ('1'..='6').contains(&digit.chars().next().unwrap_or(' ')) => {
                self.color = digit.parse::<usize>().map_or(0, |n| n - 1);
                cx.notify();
            }
            _ => {}
        }
    }

    fn pick(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = (self.tool != Some(tool)).then_some(tool);
        cx.notify();
    }

    fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let steps = match event.delta {
            ScrollDelta::Lines(l) => l.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / 30.0,
        };
        self.width = (self.width + steps.signum() as i32 * i32::from(steps != 0.0)).clamp(1, 24);
        cx.notify();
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

/// Paints one shape of the drawing.
fn paint_shape(shape: &Shape, origin: gpui::Point<gpui::Pixels>, window: &mut Window) {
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
    match shape.tool {
        Tool::Pencil => stroke(&shape.points.iter().map(at).collect::<Vec<_>>(), ink, window),
        Tool::Marker => stroke(&shape.points.iter().map(at).collect::<Vec<_>>(), ink.opacity(0.4), window),
        Tool::Line if shape.points.len() > 1 => stroke(&[at(&shape.points[0]), at(&shape.points[1])], ink, window),
        Tool::Arrow if shape.points.len() > 1 => {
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
        Tool::Box if shape.points.len() > 1 => {
            let (a, b) = (shape.points[0], shape.points[1]);
            stroke(&[at(&a), at(&model::point(b.x, a.y)), at(&b), at(&model::point(a.x, b.y)), at(&a)], ink, window);
        }
        Tool::Cover if shape.points.len() > 1 => {
            let r = Rect::between(shape.points[0], shape.points[1]);
            window.paint_quad(fill(Bounds::new(at(&model::point(r.left, r.top)), size(px(r.width() as f32), px(r.height() as f32))), ink));
        }
        _ => {}
    }
}

impl Render for Shot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(true);
        let (area, shapes, drawing) = (self.area, self.shapes.clone(), self.drawing.clone());
        let (width, height) = self.size;
        let screen = self.screen();
        let canvas = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let origin = bounds.origin;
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
                    for shape in shapes.iter().chain(drawing.iter()) {
                        paint_shape(shape, origin, window);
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
            .child(canvas)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, cx| this.press(event, cx)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.moved(event, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, cx| this.release(event, cx)))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| this.wheel(event, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key(event, cx)));

        // The bar shows once there is an area, and not while it is being chosen.
        if let (Some(a), false) = (area, matches!(self.drag, Drag::Choosing(_))) {
            let at = model::place_bar(a, BAR_WIDTH, BAR_HEIGHT, screen, 8);
            let (tool, color) = (self.tool, self.color);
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
            let icons = [(Tool::Pencil, Lucide::Pencil), (Tool::Line, Lucide::Minus), (Tool::Arrow, Lucide::MoveUpRight), (Tool::Box, Lucide::Square), (Tool::Marker, Lucide::Highlighter), (Tool::Cover, Lucide::EyeOff)];
            let tools = TOOLS.into_iter().filter_map(|t| icons.iter().find(|(i, _)| *i == t).copied()).enumerate().map(|(i, (t, icon))| {
                button(["tool-pencil", "tool-line", "tool-arrow", "tool-box", "tool-marker", "tool-cover"][i], icon, tool == Some(t)).on_click(cx.listener(move |this, _, _, cx| this.pick(t, cx)))
            });
            let colors = COLORS.into_iter().enumerate().map(|(i, c)| {
                div()
                    .id(("color", i))
                    .flex_none()
                    .size(px(20.0))
                    .rounded_full()
                    .bg(rgb(c))
                    .border_2()
                    .border_color(if color == i { rgb(p.accent) } else { rgb(p.line) })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.color = i;
                        cx.notify();
                    }))
            });
            let separator = || div().flex_none().w(px(1.0)).h(px(22.0)).bg(rgb(p.line));
            let actions = [
                button("undo", Lucide::Undo2, false).on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                button("redo", Lucide::Redo2, false).on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
                button("copy", Lucide::Copy, false).on_click(cx.listener(|this, _, _, cx| this.copy_and_close(cx))),
                button("save", Lucide::Save, false).on_click(cx.listener(|this, _, _, cx| {
                    if this.save() {
                        cx.quit();
                    }
                })),
                button("close", Lucide::X, false).on_click(cx.listener(|_, _, _, cx| cx.quit())),
            ];
            root = root.child(
                div()
                    .absolute()
                    .left(px(at.x as f32))
                    .top(px(at.y as f32))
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
                    .child(separator())
                    .children(actions),
            );
            // Its size, small, on the corner of the area.
            root = root.child(
                div()
                    .absolute()
                    .left(px(a.left as f32))
                    .top(px((a.top - 24).max(0) as f32))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .bg(rgb(p.chrome))
                    .text_size(px(11.0))
                    .text_color(rgb(p.dim))
                    .child(format!("{} × {}", (a.width() as f32 * self.scale) as i32, (a.height() as f32 * self.scale) as i32)),
            );
        }
        let _ = window;
        root
    }
}

#[cfg(test)]
mod tests {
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
