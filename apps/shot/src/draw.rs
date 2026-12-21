//! Painting with GDI and GDI+: the same code draws on the screen and on the image that is copied or saved.

use std::{cell::Cell, ptr::null_mut};

use lucide_icons::{Icon, LUCIDE_FONT_BYTES};
use talis_shared::theme::{self, Palette};
use talis_shared::{i18n::tr, qr};
use windows_sys::Win32::{
    Graphics::{Gdi::*, GdiPlus, GdiPlus::*},
    UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, GetIconInfo, HCURSOR, ICONINFO},
};

use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
    },
    core::{HSTRING, w},
};
use windows_numerics::{Matrix3x2, Vector2};

// Ours, not the GDI+ ones with the same names.
use crate::model::{Setting, number_radius, effect_level, width_percent, settings_row, Button, COLORS, Edit, Hsv, Point, Rect, Shape, Tool, arrow_head, FONTS, font_row, Grab, picker, point, shortcut, stroke_width, toolbar, share_menu, dialog_places};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A picture in memory, 32 bits per pixel, top row first, that GDI can draw on.
pub struct Dib {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub width: i32,
    pub height: i32,
}

impl Dib {
    pub fn new(width: i32, height: i32) -> Option<Dib> {
        let (width, height) = (width.max(1), height.max(1));
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            Some(Dib { dc, bitmap, old, bits: bits.cast(), width, height })
        }
    }

    pub fn pixels(&self) -> &[u32] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.width * self.height) as usize) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize) }
    }

    /// Copies `from` of another picture to `at` in this one.
    pub fn copy(&self, at: Point, source: &Dib, from: Rect) {
        unsafe { BitBlt(self.dc, at.x, at.y, from.width(), from.height(), source.dc, from.left, from.top, SRCCOPY) };
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// GDI+ must be started once per process.
pub fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..std::mem::zeroed() };
        let mut token = 0;
        GdiplusStartup(&mut token, &input, null_mut());
    });
}

fn argb(rgb: u32, alpha: u8) -> u32 {
    u32::from(alpha) << 24 | rgb
}

/// A GDI+ drawing session over a device context, with smooth edges.
pub struct Canvas {
    graphics: *mut GpGraphics,
    /// The picture drawn on, for what GDI+ does not draw.
    dc: HDC,
    size: (i32, i32),
    limit: Cell<Option<Rect>>,
    /// The pixels of the picture drawn on, for what has to read them (pixelating, blurring); none without a picture.
    bits: *mut u32,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe { GdipDeleteGraphics(self.graphics) };
    }
}

impl Canvas {
    pub fn over(dib: &Dib) -> Canvas {
        start();
        let mut graphics = null_mut();
        unsafe {
            GdipCreateFromHDC(dib.dc, &mut graphics);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);
        }
        Canvas { graphics, dc: dib.dc, size: (dib.width, dib.height), limit: Cell::new(None), bits: dib.bits }
    }

    /// Nothing is painted outside `r` from here on; `None` removes the limit.
    pub fn clip(&self, r: Option<Rect>) {
        self.limit.set(r);
        unsafe {
            match r {
                Some(r) => GdipSetClipRectI(self.graphics, r.left, r.top, r.width(), r.height(), CombineModeReplace),
                None => GdipResetClip(self.graphics),
            };
        }
    }

    fn brush(&self, color: u32, paint: impl FnOnce(*mut GpBrush)) {
        unsafe {
            let mut brush = null_mut();
            GdipCreateSolidFill(color, &mut brush);
            paint(brush.cast());
            GdipDeleteBrush(brush.cast());
        }
    }

    fn pen(&self, color: u32, width: f32, paint: impl FnOnce(*mut GpPen)) {
        unsafe {
            let mut pen = null_mut();
            GdipCreatePen1(color, width, UnitPixel, &mut pen);
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
            paint(pen);
            GdipDeletePen(pen);
        }
    }

    pub fn fill(&self, r: Rect, color: u32) {
        self.brush(argb(color, 255), |b| unsafe {
            GdipFillRectangleI(self.graphics, b, r.left, r.top, r.width(), r.height());
        });
    }

    pub fn rounded(&self, r: Rect, radius: i32, color: u32) {
        let d = (radius * 2).min(r.width()).min(r.height()).max(1);
        self.brush(argb(color, 255), |b| unsafe {
            let mut path = null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            GdipAddPathArcI(path, r.left, r.top, d, d, 180.0, 90.0);
            GdipAddPathArcI(path, r.right - d, r.top, d, d, 270.0, 90.0);
            GdipAddPathArcI(path, r.right - d, r.bottom - d, d, d, 0.0, 90.0);
            GdipAddPathArcI(path, r.left, r.bottom - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(path);
            GdipFillPath(self.graphics, b, path);
            GdipDeletePath(path);
        });
    }

    pub fn dot(&self, center: Point, radius: i32, color: u32) {
        self.brush(argb(color, 255), |b| unsafe {
            GdipFillEllipseI(self.graphics, b, center.x - radius, center.y - radius, radius * 2, radius * 2);
        });
    }

    fn line(&self, from: Point, to: Point, color: u32) {
        self.stroke(&[from, to], 1, argb(color, 255));
    }

    pub fn frame(&self, r: Rect, width: f32, color: u32) {
        self.pen(argb(color, 255), width, |p| unsafe {
            GdipDrawRectangleI(self.graphics, p, r.left, r.top, r.width(), r.height());
        });
    }

    fn stroke(&self, points: &[Point], width: i32, color: u32) {
        let points: Vec<GdiPlus::Point> = points.iter().map(|p| GdiPlus::Point { X: p.x, Y: p.y }).collect();
        if points.len() >= 2 {
            self.pen(color, width as f32, |p| unsafe {
                GdipDrawLinesI(self.graphics, p, points.as_ptr(), points.len() as i32);
            });
        }
    }

    /// A freehand stroke, rounded between the points the mouse reported.
    fn curve(&self, points: &[Point], width: i32, color: u32) {
        let points: Vec<GdiPlus::Point> = points.iter().map(|p| GdiPlus::Point { X: p.x, Y: p.y }).collect();
        if points.len() >= 2 {
            self.pen(color, width as f32, |p| unsafe {
                GdipDrawCurve2I(self.graphics, p, points.as_ptr(), points.len() as i32, 0.5);
            });
        }
    }

    /// Text in a system font; `centered` puts its middle on `at`, otherwise `at` is its top left.
    fn write(&self, text: &str, family: *mut GpFontFamily, size: f32, bold: bool, color: u32, at: Point, centered: bool) {
        unsafe {
            let mut font = null_mut();
            GdipCreateFont(family, size, if bold { FontStyleBold } else { FontStyleRegular }, UnitPixel, &mut font);
            let mut format = null_mut();
            GdipCreateStringFormat(0, 0, &mut format);
            if centered {
                GdipSetStringFormatAlign(format, StringAlignmentCenter);
                GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
            }
            let text = wide(text);
            // A zero size means no wrapping and no limit.
            let layout = RectF { X: at.x as f32, Y: at.y as f32, Width: 0.0, Height: 0.0 };
            self.brush(argb(color, 255), |b| {
                GdipDrawString(self.graphics, text.as_ptr(), -1, font, &layout, format, b);
            });
            GdipDeleteStringFormat(format);
            GdipDeleteFont(font);
        }
    }

    /// Text in one of the fonts that can be typed with.
    pub fn text(&self, text: &str, font: usize, size: f32, color: u32, at: Point, centered: bool) {
        unsafe {
            let mut family = null_mut();
            GdipCreateFontFamilyFromName(wide(FONTS[font]).as_ptr(), null_mut(), &mut family);
            // Impact is heavy already: making it bold only smears it.
            self.write(text, family, size, FONTS[font] != "Impact", color, at, centered);
            GdipDeleteFontFamily(family);
        }
    }

    /// Text of the interface, in Inter like the rest of the suite, centered on `at`.
    fn label(&self, text: &str, size: f32, color: u32, at: Point) {
        self.write(text, inter_family(), size, false, color, at, true);
    }

    /// A text shape from `at`, turned around `pivot` and kept inside the canvas' limit.
    fn typed(&self, shape: &Shape, at: Point, pivot: Point) {
        // GDI+ draws what it has pending before another draws on the same picture.
        unsafe { GdipFlush(self.graphics, FlushIntentionSync) };
        // Without DirectWrite there is no text, and nothing else is lost.
        let _ = Type::of(shape).draw(self, shape, at, pivot);
    }

    /// The marks of a text being written: behind it what is selected, over it the cursor.
    fn editing(&self, shape: &Shape, edit: Edit, caret: bool, behind: bool) {
        let (places, height) = cursors(shape);
        if behind {
            let range = edit.selected();
            for (i, c) in shape.text.chars().enumerate() {
                if range.contains(&i) {
                    // A selected line break shows as a narrow mark at the end of its line.
                    let right = if c == '\n' { places[i].x + height / 4 } else { places[i + 1].x };
                    self.brush(argb(theme::palette(true).accent_text, 110), |b| unsafe {
                        GdipFillRectangleI(self.graphics, b, places[i].x, places[i].y, right - places[i].x, height);
                    });
                }
            }
        } else if caret && let Some(at) = places.get(edit.at) {
            self.fill(Rect::sized(at.x, at.y, 2, height), shape.color);
        }
    }

    /// A Lucide icon centered on `at`.
    pub fn icon(&self, icon: Icon, size: f32, color: u32, at: Point) {
        let text = wide(&char::from(icon).to_string());
        unsafe {
            let mut path = null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            let layout = RectF { X: 0.0, Y: 0.0, Width: 0.0, Height: 0.0 };
            GdipAddPathString(path, text.as_ptr(), -1, icon_family(), FontStyleRegular, size, &layout, std::ptr::null());
            let mut drawn = RectF { X: 0.0, Y: 0.0, Width: 0.0, Height: 0.0 };
            GdipGetPathWorldBounds(path, &mut drawn, std::ptr::null(), std::ptr::null());
            let mut matrix = null_mut();
            GdipCreateMatrix2(1.0, 0.0, 0.0, 1.0, at.x as f32 - drawn.X - drawn.Width / 2.0, at.y as f32 - drawn.Y - drawn.Height / 2.0, &mut matrix);
            GdipTransformPath(path, matrix);
            self.brush(argb(color, 255), |b| {
                GdipFillPath(self.graphics, b, path);
            });
            GdipDeleteMatrix(matrix);
            GdipDeletePath(path);
        }
    }

    /// Paints with everything turned `degrees` around `center`.
    fn turned(&self, center: Point, degrees: f32, paint: impl FnOnce()) {
        unsafe {
            let (x, y) = (center.x as f32, center.y as f32);
            GdipTranslateWorldTransform(self.graphics, x, y, MatrixOrderPrepend);
            GdipRotateWorldTransform(self.graphics, degrees, MatrixOrderPrepend);
            GdipTranslateWorldTransform(self.graphics, -x, -y, MatrixOrderPrepend);
            paint();
            GdipResetWorldTransform(self.graphics);
        }
    }

    /// What was drawn over the capture, moved by `offset`.
    pub fn shape(&self, shape: &Shape, offset: Point) {
        let pivot = shape.pivot();
        self.turned(point(pivot.x + offset.x, pivot.y + offset.y), shape.angle, || self.flat(shape, offset));
    }

    fn flat(&self, shape: &Shape, offset: Point) {
        let points: Vec<Point> = shape.points.iter().map(|p| point(p.x + offset.x, p.y + offset.y)).collect();
        let color = argb(shape.color, 255);
        let Some(&start) = points.first() else { return };
        let end = points.last().copied().unwrap_or(start);
        match shape.tool {
            Tool::Line => self.stroke(&points, shape.width, color),
            Tool::Pencil => self.curve(&points, shape.width, color),
            // Wide and see-through, so what is underneath can still be read.
            Tool::Marker => self.curve(&points, stroke_width(Tool::Marker, shape.width), argb(shape.color, MARKER_ALPHA)),
            Tool::Arrow => {
                let (head, neck) = arrow_head(start, end, shape.width);
                self.stroke(&[start, neck], shape.width, color);
                let head: Vec<_> = head.iter().map(|p| GdiPlus::Point { X: p.x, Y: p.y }).collect();
                self.brush(color, |b| unsafe {
                    GdipFillPolygonI(self.graphics, b, head.as_ptr(), 3, FillModeAlternate);
                });
            }
            // Filled it is solid.
            Tool::Box if shape.fill => self.fill(Rect::between(start, end), shape.color),
            Tool::Box => self.frame(Rect::between(start, end), shape.width as f32, shape.color),
            Tool::Ellipse => {
                let r = Rect::between(start, end);
                if shape.fill {
                    self.brush(color, |b| unsafe {
                        GdipFillEllipseI(self.graphics, b, r.left, r.top, r.width(), r.height());
                    });
                } else {
                    self.pen(color, shape.width as f32, |p| unsafe {
                        GdipDrawEllipseI(self.graphics, p, r.left, r.top, r.width(), r.height());
                    });
                }
            }
            Tool::Number => self.numbered(shape, start),
            Tool::Pixelate | Tool::Blur => self.censor(shape, Rect::between(start, end)),
            Tool::Text => {
                let pivot = shape.pivot();
                self.typed(shape, start, point(pivot.x + offset.x, pivot.y + offset.y));
            }
        }
    }
}

const MARKER_ALPHA: u8 = 90;

impl Canvas {
    /// A circle with its number in the middle.
    fn numbered(&self, shape: &Shape, center: Point) {
        let radius = number_radius(shape.width).round() as i32;
        if shape.fill {
            self.dot(center, radius, shape.color);
        } else {
            self.pen(argb(shape.color, 255), 2.0, |p| unsafe {
                GdipDrawEllipseI(self.graphics, p, center.x - radius, center.y - radius, radius * 2, radius * 2);
            });
        }
        let ink = shape.ink.unwrap_or(if shape.fill { 0xffffff } else { shape.color });
        // Two digits need a smaller number to fit.
        let size = radius as f32 * if shape.number > 9 { 1.0 } else { 1.25 };
        self.write(&shape.number.to_string(), inter_family(), size, false, ink, center, true);
    }

    /// What is in `r` of the picture made of big squares or blurred.
    fn censor(&self, shape: &Shape, r: Rect) {
        let r = r.within(Rect { left: 0, top: 0, right: self.size.0, bottom: self.size.1 });
        if self.bits.is_null() || r.width() < 2 || r.height() < 2 {
            return;
        }
        // What GDI+ has drawn so far has to be in the pixels before they are read.
        unsafe { GdiFlush() };
        let (width, height, stride) = (r.width() as u32, r.height() as u32, self.size.0 as usize);
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize) };
        let at = |x: u32, y: u32| (r.top as usize + y as usize) * stride + r.left as usize + x as usize;
        let mut part = image::RgbaImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let v = pixels[at(x, y)];
                part.put_pixel(x, y, image::Rgba([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]));
            }
        }
        let done = crate::effects::effect(&part, shape.tool == Tool::Pixelate, effect_level(shape.tool, shape.width));
        for y in 0..height {
            for x in 0..width {
                let p = done.get_pixel(x, y);
                let slot = &mut pixels[at(x, y)];
                *slot = (*slot & 0xff00_0000) | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]);
            }
        }
    }
}

/// How typed text is laid out: the same for drawing it and for placing the cursor between its letters.
struct Type {
    layout: Option<IDWriteTextLayout>,
}

impl Type {
    fn of(shape: &Shape) -> Type {
        thread_local! {
            static WRITE: Option<IDWriteFactory> = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.ok();
        }
        let layout = WRITE.with(|write| unsafe {
            let write = write.as_ref()?;
            // Impact is heavy already: making it bold only smears it.
            let weight = if FONTS[shape.font] == "Impact" { DWRITE_FONT_WEIGHT_REGULAR } else { DWRITE_FONT_WEIGHT_BOLD };
            let format = write.CreateTextFormat(&HSTRING::from(FONTS[shape.font]), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, text_size(shape.width), w!("en-us")).ok()?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
            let text: Vec<u16> = shape.text.encode_utf16().collect();
            write.CreateTextLayout(&text, &format, 100_000.0, 100_000.0).ok()
        });
        Type { layout }
    }

    /// The top of the cursor before each character (and after the last), and the height of a line.
    fn cursors(&self, text: &str) -> (Vec<Point>, i32) {
        let mut height = 0;
        let mut units = 0;
        let places = std::iter::once(0).chain(text.chars().map(|c| {
            units += c.len_utf16() as u32;
            units
        }));
        let places = places
            .map(|position| unsafe {
                let (mut x, mut y, mut metrics) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
                if let Some(layout) = &self.layout {
                    let _ = layout.HitTestTextPosition(position, false, &mut x, &mut y, &mut metrics);
                }
                height = height.max(metrics.height.ceil() as i32);
                point(x.round() as i32, y.round() as i32)
            })
            .collect();
        (places, height)
    }

    fn draw(&self, canvas: &Canvas, shape: &Shape, at: Point, pivot: Point) -> Option<()> {
        thread_local! {
            static TARGET: Option<ID2D1DCRenderTarget> = unsafe {
                D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).and_then(|factory| {
                    factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        ..Default::default()
                    })
                }).ok()
            };
        }
        let layout = self.layout.as_ref()?;
        TARGET.with(|target| unsafe {
            let target = target.as_ref()?;
            let whole = RECT { left: 0, top: 0, right: canvas.size.0, bottom: canvas.size.1 };
            target.BindDC(windows::Win32::Graphics::Gdi::HDC(canvas.dc), &whole).ok()?;
            let [r, g, b] = [16, 8, 0].map(|shift| (shape.color >> shift & 255) as f32 / 255.0);
            let brush = target.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a: 1.0 }, None).ok()?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.BeginDraw();
            let limit = canvas.limit.get().unwrap_or(Rect::sized(0, 0, canvas.size.0, canvas.size.1));
            let limit = D2D_RECT_F { left: limit.left as f32, top: limit.top as f32, right: limit.right as f32, bottom: limit.bottom as f32 };
            target.PushAxisAlignedClip(&limit, D2D1_ANTIALIAS_MODE_ALIASED);
            let (sin, cos) = shape.angle.to_radians().sin_cos();
            let (x, y) = (pivot.x as f32, pivot.y as f32);
            target.SetTransform(&Matrix3x2 { M11: cos, M12: sin, M21: -sin, M22: cos, M31: x - x * cos + y * sin, M32: y - x * sin - y * cos });
            target.DrawTextLayout(Vector2 { X: at.x as f32, Y: at.y as f32 }, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            target.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
            target.PopAxisAlignedClip();
            target.EndDraw(None, None).ok()
        })
    }
}

/// The cursor positions of a text on screen and the height of its lines.
fn cursors(shape: &Shape) -> (Vec<Point>, i32) {
    let origin = shape.points[0];
    let (places, height) = Type::of(shape).cursors(&shape.text);
    (places.iter().map(|p| point(origin.x + p.x, origin.y + p.y)).collect(), height)
}

/// The box of an element before turning, with a little air.
fn bounds(shape: &Shape) -> Rect {
    if shape.tool == Tool::Number {
        return shape.around().inflate(number_radius(shape.width) as i32 + 4);
    }
    if shape.tool != Tool::Text {
        return shape.around().inflate(stroke_width(shape.tool, shape.width) / 2 + 4);
    }
    let (places, height) = cursors(shape);
    let start = shape.points[0];
    let right = places.iter().map(|c| c.x).max().unwrap_or(start.x);
    let bottom = places.last().map_or(start.y, |c| c.y) + height;
    Rect { left: start.x, top: start.y, right: right.max(start.x + 10), bottom }.inflate(4)
}

/// The middle of the box, before turning: what an element is rotated around by hand.
pub fn middle(shape: &Shape) -> Point {
    let r = bounds(shape);
    point((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

/// The frame of a selected element on screen and where it can be pulled from.
pub fn handles(shape: &Shape, scale: f32) -> ([Point; 4], Vec<(Grab, Point)>) {
    let r = bounds(shape);
    let corners = [point(r.left, r.top), point(r.right, r.top), point(r.right, r.bottom), point(r.left, r.bottom)].map(|p| shape.shown(p));
    let knob = shape.shown(point((r.left + r.right) / 2, r.top - (22.0 * scale) as i32));
    // Squares of pixels and circles with a number do not turn.
    let mut grips = if matches!(shape.tool, Tool::Number | Tool::Pixelate | Tool::Blur) { vec![] } else { vec![(Grab::Rotate, knob)] };
    match shape.tool {
        // A text grows with the wheel, and so does a number.
        Tool::Text | Tool::Number => {}
        Tool::Line | Tool::Arrow => grips.extend(shape.points.iter().take(2).enumerate().map(|(i, &p)| (Grab::End(i), shape.shown(p)))),
        _ => grips.extend(corners.iter().enumerate().map(|(i, &p)| (Grab::Corner(i), p))),
    }
    (corners, grips)
}

/// Is `p` on the letters of this text (or right beside them)?
pub fn on_text(shape: &Shape, p: Point) -> bool {
    shape.tool == Tool::Text && bounds(shape).inflate(1).contains(shape.local(p))
}

/// The cursor position closest to `p`: its line first, then across it.
pub fn text_index(shape: &Shape, p: Point) -> usize {
    let p = shape.local(p);
    let (places, height) = cursors(shape);
    let far = |c: &Point| (((c.y + height / 2 - p.y).abs() / height.max(1)), (c.x - p.x).abs());
    places.iter().enumerate().min_by_key(|(_, c)| far(c)).map_or(0, |c| c.0)
}

/// A mouse cursor that is the tip of the stroke (its size and color) with the tool beside it.
pub fn brush_cursor(tool: Tool, width: i32, color: u32) -> HCURSOR {
    start();
    let radius = if tool == Tool::Number { number_radius(width) as i32 } else { (stroke_width(tool, width) / 2).max(2) };
    let side = radius * 2 + 28;
    let hot = radius + 3;
    unsafe {
        let mut bitmap = null_mut();
        const ARGB_32: i32 = 0x26200a;
        GdipCreateBitmapFromScan0(side, side, 0, ARGB_32, std::ptr::null(), &mut bitmap);
        let mut graphics = null_mut();
        GdipGetImageGraphicsContext(bitmap.cast(), &mut graphics);
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        let canvas = Canvas { graphics, dc: null_mut(), size: (side, side), limit: Cell::new(None), bits: null_mut() };
        let center = point(hot, hot);
        let alpha = if tool == Tool::Marker { MARKER_ALPHA } else { 255 };
        canvas.brush(argb(color, alpha), |b| {
            GdipFillEllipseI(graphics, b, hot - radius, hot - radius, radius * 2, radius * 2);
        });
        // A light ring and a dark one around it: visible over anything.
        for (grow, ring) in [(1, 0xffffff), (2, 0x000000)] {
            let r = radius + grow;
            canvas.pen(argb(ring, 200), 1.0, |p| {
                GdipDrawEllipseI(graphics, p, center.x - r, center.y - r, r * 2, r * 2);
            });
        }
        let beside = point(hot + radius + 10, hot + radius + 10);
        canvas.icon(button_icon(Button::Tool(tool)), 17.0, 0x000000, point(beside.x + 1, beside.y + 1));
        canvas.icon(button_icon(Button::Tool(tool)), 16.0, 0xffffff, beside);
        drop(canvas);
        let mut icon = null_mut();
        GdipCreateHICONFromBitmap(bitmap, &mut icon);
        GdipDisposeImage(bitmap.cast());
        let mut info: ICONINFO = std::mem::zeroed();
        GetIconInfo(icon, &mut info);
        (info.fIcon, info.xHotspot, info.yHotspot) = (0, hot as u32, hot as u32);
        let cursor = CreateIconIndirect(&info);
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
        DestroyIcon(icon);
        cursor
    }
}

/// Letter height for a line width, so the wheel changes both.
pub fn text_size(width: i32) -> f32 {
    12.0 + width as f32 * 3.0
}

/// The suite's text font, in the TrueType version GDI+ can read.
static INTER: &[u8] = include_bytes!("../../../shared/assets/fonts/Inter-Medium.ttf");

/// The bundled icon font, loaded once.
fn icon_family() -> *mut GpFontFamily {
    static FAMILY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    load(&FAMILY, LUCIDE_FONT_BYTES)
}

fn inter_family() -> *mut GpFontFamily {
    static FAMILY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    load(&FAMILY, INTER)
}

/// The family of a font embedded in the program.
fn load(family: &std::sync::OnceLock<usize>, bytes: &'static [u8]) -> *mut GpFontFamily {
    *family.get_or_init(|| unsafe {
        let mut collection = null_mut();
        GdipNewPrivateFontCollection(&mut collection);
        GdipPrivateAddMemoryFont(collection, bytes.as_ptr().cast(), bytes.len() as i32);
        let (mut family, mut found) = (null_mut(), 0);
        GdipGetFontCollectionFamilyList(collection, 1, &mut family, &mut found);
        family as usize
    }) as *mut GpFontFamily
}

/// The row of options under the bar: its place, screen scale, the tool, what is chosen and what is under the mouse.
pub struct SettingsView {
    pub at: Point,
    pub scale: f32,
    pub tool: Tool,
    pub fill: bool,
    pub ink: Option<u32>,
    pub width: i32,
    pub hovered: Option<Setting>,
}

/// What the screen shows while capturing.
pub struct Scene<'a> {
    pub selection: Option<Rect>,
    /// The shape being drawn or written; the finished ones are already in `base`.
    pub active: Option<&'a Shape>,
    /// The cursor of the text being written and whether it is in the visible half of its blink.
    pub edit: Option<(Edit, bool)>,
    /// The element being drawn is selected (not written): its frame and handles, at this screen scale.
    pub picked: Option<f32>,
    pub tool: Option<Tool>,
    pub color: u32,
    /// The color kept in the picker's swatch.
    pub custom: u32,
    /// The picker's place, screen scale and choice, if open.
    pub picker: Option<(Point, f32, Hsv)>,
    pub hovered: Option<Button>,
    /// There are steps to undo and to redo.
    pub history: (bool, bool),
    /// The row of fonts, when writing: its place, screen scale, the chosen one and the one under the mouse.
    pub fonts: Option<(Point, f32, usize, Option<usize>)>,
    /// The row of options of the tool: what it shows and where.
    pub settings: Option<SettingsView>,
    /// The height to name the hovered button at, once the mouse has stayed on it.
    pub tip: Option<i32>,
    /// The bar's place and its screen scale; none while the mouse is drawing or selecting.
    pub bar: Option<(Point, f32)>,
    /// The menu of the share button: its place, screen scale and whether the mouse is on its row.
    pub share_menu: Option<(Point, f32, bool)>,
    /// Asking whether to throw the drawings away: the card's place, screen scale and the button under the mouse.
    pub confirm: Option<(Point, f32, Option<usize>)>,
    /// The QR being shared: its panel's place, screen scale, the modules and the address.
    pub qr: Option<(Point, f32, [[bool; qr::SIZE]; qr::SIZE], &'a str)>,
}

/// Rebuilds `damage` of the screen. `base` is the capture with the finished shapes, `dim` the darkened capture.
pub fn scene(back: &Dib, base: &Dib, dim: &Dib, damage: Rect, scene: &Scene) {
    back.copy(point(damage.left, damage.top), dim, damage);
    let Some(selection) = scene.selection else { return };
    let lit = selection.within(damage);
    back.copy(point(lit.left, lit.top), base, lit);
    let canvas = Canvas::over(back);
    let p: Palette = theme::palette(true);
    if let Some(shape) = scene.active {
        canvas.clip(Some(selection));
        if let Some((edit, caret)) = scene.edit {
            let pivot = shape.pivot();
            canvas.turned(pivot, shape.angle, || canvas.editing(shape, edit, caret, true));
            canvas.shape(shape, point(0, 0));
            canvas.turned(pivot, shape.angle, || canvas.editing(shape, edit, caret, false));
        } else if shape.tool.is_effect() {
            // Only its area is outlined while it is drawn or held: it takes effect once it is let go.
            canvas.frame(shape.around(), 1.0, 0xffffff);
        } else {
            canvas.shape(shape, point(0, 0));
        }
        canvas.clip(None);
    }
    let scale = scene.bar.map_or(1.0, |b| b.1);
    canvas.frame(selection, 1.0, p.accent_text);
    let (xs, ys) = ([selection.left, (selection.left + selection.right) / 2, selection.right], [selection.top, (selection.top + selection.bottom) / 2, selection.bottom]);
    for (i, &x) in xs.iter().enumerate() {
        for (j, &y) in ys.iter().enumerate() {
            if (i, j) != (1, 1) {
                canvas.dot(point(x, y), (4.0 * scale) as i32, p.accent_text);
            }
        }
    }
    if let (Some(shape), Some(scale)) = (scene.active, scene.picked) {
        let (corners, grips) = handles(shape, scale);
        for i in 0..4 {
            canvas.line(corners[i], corners[(i + 1) % 4], p.accent_text);
        }
        let top = point((corners[0].x + corners[1].x) / 2, (corners[0].y + corners[1].y) / 2);
        for (grab, at) in grips {
            if grab == Grab::Rotate {
                canvas.line(top, at, p.accent_text);
            }
            canvas.dot(at, (5.0 * scale) as i32, p.accent_text);
            canvas.dot(at, (3.0 * scale) as i32, 0xffffff);
        }
    }
    // The size of the capture, over its top left corner.
    let label = format!("{} x {}", selection.width(), selection.height());
    let tag = Rect::sized(selection.left, (selection.top - (26.0 * scale) as i32).max(0), ((label.len() as f32 * 7.5 + 14.0) * scale) as i32, (20.0 * scale) as i32);
    canvas.rounded(tag, (6.0 * scale) as i32, p.chrome);
    canvas.label(&label, 12.0 * scale, p.text, point((tag.left + tag.right) / 2, (tag.top + tag.bottom) / 2));

    let Some((at, scale)) = scene.bar else { return };
    let (width, height, places) = toolbar(scale);
    canvas.rounded(Rect::sized(at.x, at.y, width, height), (12.0 * scale) as i32, p.chrome);
    for (button, r) in places {
        let off = (button == Button::Undo && !scene.history.0) || (button == Button::Redo && !scene.history.1);
        let r = Rect::sized(at.x + r.left, at.y + r.top, r.width(), r.height());
        let middle = point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let swatch = match button {
            Button::Color(i) => Some((COLORS[i], COLORS[i] == scene.color)),
            Button::Mix => Some((scene.custom, !COLORS.contains(&scene.color))),
            _ => None,
        };
        if let Some((color, chosen)) = swatch {
            // A ring marks the chosen color.
            if chosen {
                canvas.dot(middle, (9.0 * scale) as i32, p.text);
                canvas.dot(middle, (7.5 * scale) as i32, p.chrome);
            }
            canvas.dot(middle, (6.0 * scale) as i32, color);
            // A plus: here any color can be made.
            if button == Button::Mix {
                canvas.icon(Icon::Plus, 9.0 * scale, if Hsv::of(color).v > 0.6 { 0x000000 } else { 0xffffff }, middle);
            }
            continue;
        }
        let active = matches!(button, Button::Tool(t) if Some(t) == scene.tool);
        if active || scene.hovered == Some(button) && !off {
            canvas.rounded(r, (8.0 * scale) as i32, if active { p.accent } else { p.hover });
        }
        // Halfway to the bar's own color: there is nothing to step to.
        let faded = ((p.dim & 0xfefefe) >> 1) + ((p.chrome & 0xfefefe) >> 1);
        let color = if off { faded } else if active { p.on_accent } else { p.text };
        canvas.icon(button_icon(button), 17.0 * scale, color, middle);
    }
    if let Some((at, scale, chosen, hovered)) = scene.fonts {
        let (width, height, places) = font_row(scale);
        canvas.rounded(Rect::sized(at.x, at.y, width, height), (12.0 * scale) as i32, p.chrome);
        for (i, r) in places.into_iter().enumerate() {
            let r = Rect::sized(at.x + r.left, at.y + r.top, r.width(), r.height());
            if i == chosen {
                canvas.rounded(r, (8.0 * scale) as i32, p.accent);
            } else if hovered == Some(i) {
                canvas.rounded(r, (8.0 * scale) as i32, p.hover);
            }
            // Each name in its own letters.
            canvas.text(FONTS[i], i, 12.5 * scale, if i == chosen { p.on_accent } else { p.text }, point((r.left + r.right) / 2, (r.top + r.bottom) / 2), true);
        }
    }
    if let Some(view) = &scene.settings {
        let (at, scale) = (view.at, view.scale);
        let (width, height, places, label) = settings_row(view.tool, scale);
        canvas.rounded(Rect::sized(at.x, at.y, width, height), (12.0 * scale) as i32, p.chrome);
        let moved = |r: Rect| Rect::sized(at.x + r.left, at.y + r.top, r.width(), r.height());
        for (setting, r) in places {
            let r = moved(r);
            let on = match setting {
                Setting::Outline => !view.fill,
                Setting::Filled => view.fill,
                Setting::Ink(ink) => view.ink == ink,
            };
            let middle = point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            if let Setting::Ink(Some(color)) = setting {
                // The ring is apart from the color: with the color under it, its edge shows jagged.
                canvas.dot(middle, (11.0 * scale) as i32, if on { p.accent } else { p.line });
                canvas.dot(middle, (9.0 * scale) as i32, p.chrome);
                canvas.dot(middle, (7.5 * scale) as i32, color);
                continue;
            }
            if on {
                canvas.rounded(r, (8.0 * scale) as i32, p.accent);
            } else if view.hovered == Some(setting) {
                canvas.rounded(r, (8.0 * scale) as i32, p.hover);
            }
            let name = match setting {
                Setting::Outline => tr("Outline", "Sin relleno"),
                Setting::Filled => tr("Filled", "Con relleno"),
                _ => tr("Auto", "Auto"),
            };
            canvas.label(name, 12.5 * scale, if on { p.on_accent } else { p.text }, middle);
        }
        // A mouse with its wheel painted, and what the wheel changes.
        let label = moved(label);
        let (mouse_w, mouse_h) = ((14.0 * scale) as i32, (20.0 * scale) as i32);
        let body = Rect::sized(label.left + (4.0 * scale) as i32, (label.top + label.bottom) / 2 - mouse_h / 2, mouse_w, mouse_h);
        canvas.rounded(body, mouse_w / 2, p.text);
        canvas.rounded(body.inflate(-((2.0 * scale) as i32).max(1)), mouse_w / 2 - 2, p.chrome);
        canvas.rounded(Rect::sized((body.left + body.right) / 2 - (scale as i32).max(1), body.top + (3.5 * scale) as i32, ((2.0 * scale) as i32).max(2), (5.0 * scale) as i32), (scale as i32).max(1), p.accent);
        let words = if view.tool.is_effect() { format!("{} {}%", tr("Strength", "Intensidad"), width_percent(view.width)) } else { tr("Size", "Tamaño").to_owned() };
        let start = body.right + (8.0 * scale) as i32;
        canvas.label(&words, 12.5 * scale, p.text, point(start + (words.chars().count() as f32 * 3.4 * scale) as i32, (label.top + label.bottom) / 2));
    }
    if let Some((at, scale, hsv)) = scene.picker {
        color_picker(back, &canvas, &p, at, scale, hsv);
    }
    if let Some((at, scale, hovered)) = scene.share_menu {
        let (width, height, row) = share_menu(scale);
        canvas.rounded(Rect::sized(at.x, at.y, width, height), (10.0 * scale) as i32, p.chrome);
        let row = Rect::sized(at.x + row.left, at.y + row.top, row.width(), row.height());
        if hovered {
            canvas.rounded(row, (8.0 * scale) as i32, p.hover);
        }
        let middle = (row.top + row.bottom) / 2;
        canvas.icon(Icon::QrCode, 17.0 * scale, p.text, point(row.left + (18.0 * scale) as i32, middle));
        canvas.label(tr("QR code", "Código QR"), 12.5 * scale, p.text, point(row.left + (82.0 * scale) as i32, middle));
    }
    if let Some((at, scale, code, url)) = scene.qr {
        canvas.brush(argb(0x000000, 100), |b| unsafe {
            GdipFillRectangleI(canvas.graphics, b, damage.left, damage.top, damage.width(), damage.height());
        });
        qr_view(back, &canvas, &p, at, scale, &code, url);
    }
    if let (Some(button), Some(y)) = (scene.hovered, scene.tip) {
        tooltip(&canvas, &p, at, scale, button, y);
    }
    if let Some((at, scale, hovered)) = scene.confirm {
        canvas.brush(argb(0x000000, 100), |b| unsafe {
            GdipFillRectangleI(canvas.graphics, b, damage.left, damage.top, damage.width(), damage.height());
        });
        let buttons = [tr("Keep editing", "Seguir editando"), tr("Discard", "Descartar")];
        let body = tr("What you drew on it will be lost.", "Se va a perder lo que dibujaste.");
        dialog(back, &canvas, &p, at, scale, &Dialog { title: tr("Discard this capture?", "¿Descartar la captura?"), body, big: None, buttons, danger: true, hovered });
    }
}

fn name(button: Button) -> &'static str {
    match button {
        Button::Tool(Tool::Pencil) => tr("Pencil", "Lápiz"),
        Button::Tool(Tool::Line) => tr("Line", "Línea"),
        Button::Tool(Tool::Arrow) => tr("Arrow", "Flecha"),
        Button::Tool(Tool::Box) => tr("Box", "Recuadro"),
        Button::Tool(Tool::Ellipse) => tr("Ellipse", "Elipse"),
        Button::Tool(Tool::Number) => tr("Number", "Número"),
        Button::Tool(Tool::Text) => tr("Text", "Texto"),
        Button::Tool(Tool::Marker) => tr("Marker", "Resaltador"),
        Button::Tool(Tool::Pixelate) => tr("Pixelate", "Pixelar"),
        Button::Tool(Tool::Blur) => tr("Blur", "Desenfocar"),
        Button::Color(_) => tr("Color", "Color"),
        Button::Mix => tr("Custom color", "Otro color"),
        Button::Undo => tr("Undo", "Deshacer"),
        Button::Redo => tr("Redo", "Rehacer"),
        Button::Copy => tr("Copy", "Copiar"),
        Button::Save => tr("Save", "Guardar"),
        Button::Share => tr("Share", "Compartir"),
        Button::Close => tr("Close", "Cerrar"),
    }
}

/// "Arrow (A)" centered on the button, without leaving the width of the bar.
fn tooltip(canvas: &Canvas, p: &Palette, at: Point, scale: f32, button: Button, middle_y: i32) {
    let (bar_width, _, places) = toolbar(scale);
    let Some(&(_, r)) = places.iter().find(|b| b.0 == button) else { return };
    let text = format!("{} ({})", name(button), shortcut(button));
    let width = ((text.chars().count() as f32 * 6.8 + 18.0) * scale) as i32;
    let height = (24.0 * scale) as i32;
    let left = (at.x + (r.left + r.right - width) / 2).clamp(at.x, at.x + bar_width - width);
    canvas.rounded(Rect::sized(left, middle_y - height / 2, width, height), (6.0 * scale) as i32, p.chrome);
    canvas.label(&text, 12.0 * scale, p.text, point(left + width / 2, middle_y));
}

/// The very fonts of the suite, the ones Talis Files draws with: GDI reads them, GDI+ does not.
#[derive(Clone, Copy)]
enum Weight {
    Regular,
    Medium,
    SemiBold,
}

/// Text is drawn this many times bigger and shrunk: the letters keep their shape and spacing, as in the
/// rest of the suite, instead of being fitted to the pixels.
const SUPER: i32 = 4;

/// A GDI font of `size` pixels, already `SUPER` times bigger.
fn suite_font(weight: Weight, size: f32) -> HFONT {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        for bytes in [
            &include_bytes!("../../../shared/assets/fonts/Inter-Regular.otf")[..],
            include_bytes!("../../../shared/assets/fonts/Inter-Medium.otf"),
            include_bytes!("../../../shared/assets/fonts/Inter-SemiBold.otf"),
        ] {
            let mut count = 0;
            unsafe { AddFontMemResourceEx(bytes.as_ptr().cast(), bytes.len() as u32, std::ptr::null_mut(), &mut count) };
        }
    });
    let (face, heavy) = match weight {
        Weight::Regular => ("Inter", 400),
        Weight::Medium => ("Inter Medium", 500),
        Weight::SemiBold => ("Inter Semi Bold", 600),
    };
    // A negative height is the size of the letter, not of its line.
    let height = -(size * SUPER as f32).round() as i32;
    unsafe { CreateFontW(height, 0, 0, 0, heavy, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, ANTIALIASED_QUALITY as u32, 0, wide(face).as_ptr()) }
}

/// Breaks `text` into the lines that fit in `width` pixels.
fn wrap(text: &str, weight: Weight, size: f32, width: i32) -> Vec<String> {
    let Some(scratch) = Dib::new(1, 1) else { return Vec::new() };
    unsafe {
        let font = suite_font(weight, size);
        let old = SelectObject(scratch.dc, font);
        let wide_of = |line: &str| {
            let letters: Vec<u16> = line.encode_utf16().collect();
            let mut box_ = std::mem::zeroed();
            GetTextExtentPoint32W(scratch.dc, letters.as_ptr(), letters.len() as i32, &mut box_);
            box_.cx
        };
        let mut lines = vec![String::new()];
        for word in text.split(' ') {
            let line = lines.last().map_or("", String::as_str);
            let longer = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if line.is_empty() || wide_of(&longer) <= width * SUPER {
                *lines.last_mut().expect("there is always one") = longer;
            } else {
                lines.push(word.to_owned());
            }
        }
        SelectObject(scratch.dc, old);
        DeleteObject(font);
        lines
    }
}

/// One line of text with its left side at `at.x`, centered in a line `height` tall that starts at `at.y`.
/// Returns how wide it is.
fn line_of_text(back: &Dib, text: &str, weight: Weight, size: f32, color: u32, at: Point, height: i32) -> i32 {
    let letters: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let font = suite_font(weight, size);
        let Some(scratch) = Dib::new(1, 1) else { return 0 };
        let old = SelectObject(scratch.dc, font);
        let mut extent = std::mem::zeroed();
        GetTextExtentPoint32W(scratch.dc, letters.as_ptr(), letters.len() as i32, &mut extent);
        SelectObject(scratch.dc, old);
        let width = (extent.cx + SUPER - 1) / SUPER + 1;
        // White on black, big: how much of each pixel the letters cover.
        if let (Some(big), Some(mut under)) = (Dib::new(width * SUPER, height * SUPER), Dib::new(width, height)) {
            let old = SelectObject(big.dc, font);
            SetBkMode(big.dc, TRANSPARENT as i32);
            SetTextColor(big.dc, 0x00ff_ffff);
            TextOutW(big.dc, 0, (height * SUPER - extent.cy) / 2, letters.as_ptr(), letters.len() as i32);
            SelectObject(big.dc, old);
            under.copy(point(0, 0), back, Rect::sized(at.x, at.y, width, height));
            GdiFlush();
            let covered = big.pixels();
            for (i, pixel) in under.pixels_mut().iter_mut().enumerate() {
                let (x, y) = (i as i32 % width * SUPER, i as i32 / width * SUPER);
                let samples = (0..SUPER).flat_map(|dy| (0..SUPER).map(move |dx| ((y + dy) * width * SUPER + x + dx) as usize));
                let alpha = samples.map(|s| (covered[s] >> 8) & 0xff).sum::<u32>() / (SUPER * SUPER) as u32;
                let mix = |shift: u32| (((color >> shift) & 0xff) * alpha + ((*pixel >> shift) & 0xff) * (255 - alpha)) / 255;
                *pixel = mix(16) << 16 | mix(8) << 8 | mix(0);
            }
            back.copy(at, &under, Rect::sized(0, 0, width, height));
        }
        DeleteObject(font);
        width
    }
}

/// A paragraph of the card: its lines, where it starts, its letters and their line height.
struct Paragraph {
    lines: Vec<String>,
    y: i32,
    size: f32,
    line: i32,
    dim: bool,
}

/// The measures of the card with the QR, the same as the dialog of Talis Files.
pub struct Card {
    pub width: i32,
    pub height: i32,
    /// The "OK" button.
    pub ok: Rect,
    qr: Rect,
    module: i32,
    texts: Vec<Paragraph>,
    /// Where the address goes.
    url: i32,
}

/// Lays the card out: how tall each paragraph is depends on where its lines break.
pub fn qr_card(scale: f32) -> Card {
    let px = |v: f32| (v * scale).round() as i32;
    let (width, pad, gap) = (px(420.0), px(18.0), px(8.0));
    let module = px(7.0).max(1);
    // With the white margin of 4 modules that cameras need.
    let side = (qr::SIZE as i32 + 8) * module;
    // The title's line is 28 tall, and the body starts 8 under it.
    let qr = Rect::sized((width - side) / 2, pad + px(28.0) + gap, side, side);
    let paragraphs = [
        (tr("Scan it with the phone's camera to download the file.", "Para bajar el archivo, escanea el código con la cámara del celular."), 13.5, false),
        (tr("Both on the same network. Closing this stops sharing. The transfer is not encrypted: avoid public networks.", "Los dos en la misma red. Al cerrar esto se deja de compartir. La transferencia no va cifrada: mejor no usarla en redes públicas."), 11.5, true),
        (tr("If it does not open, allow Talis Shot in the Windows firewall (private networks).", "Si no abre, hay que permitir Talis Shot en el firewall de Windows (redes privadas)."), 11.5, true),
    ];
    let (mut y, mut url) = (qr.bottom + gap, 0);
    let mut texts = Vec::new();
    for (i, (text, size, dim)) in paragraphs.into_iter().enumerate() {
        // The line height of the rest of the suite.
        let (size, line) = (size * scale, px(size * 1.618));
        let lines = wrap(text, Weight::Regular, size, width - 2 * pad);
        let tall = lines.len() as i32 * line;
        texts.push(Paragraph { lines, y, size, line, dim });
        y += tall + gap;
        if i == 0 {
            url = y;
            y += px(19.0) + gap;
        }
    }
    let ok = Rect::sized(width - pad - px(78.0), y - gap + px(14.0), px(78.0), px(30.0));
    Card { width, height: ok.bottom + pad, ok, qr, module, texts, url }
}

/// The QR, black on white whatever the theme (what cameras read), and what to do with it.
fn qr_view(back: &Dib, canvas: &Canvas, p: &Palette, at: Point, scale: f32, code: &[[bool; qr::SIZE]; qr::SIZE], url: &str) {
    let px = |v: f32| (v * scale).round() as i32;
    let card = qr_card(scale);
    let place = |r: Rect| Rect::sized(at.x + r.left, at.y + r.top, r.width(), r.height());
    let outer = Rect::sized(at.x, at.y, card.width, card.height);
    canvas.rounded(outer.inflate(1), px(15.0), p.line);
    canvas.rounded(outer, px(14.0), p.chrome);
    let ok = place(card.ok);
    canvas.rounded(ok, px(8.0), p.accent);
    if let Some(mut picture) = Dib::new(card.qr.width(), card.qr.height()) {
        let side = card.qr.width();
        for (i, pixel) in picture.pixels_mut().iter_mut().enumerate() {
            let (x, y) = ((i as i32 % side) / card.module - 4, (i as i32 / side) / card.module - 4);
            let dark = (0..qr::SIZE as i32).contains(&x) && (0..qr::SIZE as i32).contains(&y) && code[y as usize][x as usize];
            *pixel = if dark { 0x000000 } else { 0xffffff };
        }
        unsafe { GdiFlush() };
        let to = place(card.qr);
        back.copy(point(to.left, to.top), &picture, Rect::sized(0, 0, side, side));
    }
    let left = at.x + px(18.0);
    line_of_text(back, tr("Transfer by QR", "Transferir por QR"), Weight::SemiBold, 17.0 * scale, p.text, point(left, at.y + px(18.0)), px(28.0));
    for text in &card.texts {
        let color = if text.dim { p.dim } else { p.text };
        for (n, line) in text.lines.iter().enumerate() {
            line_of_text(back, line, Weight::Regular, text.size, color, point(left, at.y + text.y + n as i32 * text.line), text.line);
        }
    }
    line_of_text(back, url, Weight::Regular, 11.5 * scale, p.dim, point(left, at.y + card.url), px(19.0));
    // The button's word, in the middle: measured by drawing it where it will not show first.
    let label = tr("OK", "Aceptar");
    let wide_of = Dib::new(card.ok.width() * 2, card.ok.height()).map_or(0, |d| line_of_text(&d, label, Weight::Medium, 13.5 * scale, p.on_accent, point(0, 0), d.height));
    line_of_text(back, label, Weight::Medium, 13.5 * scale, p.on_accent, point((ok.left + ok.right - wide_of) / 2, ok.top), ok.height());
}

/// A card that asks something, with two buttons.
pub struct Dialog<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// A large line under the body.
    pub big: Option<&'a str>,
    pub buttons: [&'a str; 2],
    /// The second one destroys something.
    pub danger: bool,
    pub hovered: Option<usize>,
}

pub fn dialog(back: &Dib, canvas: &Canvas, p: &Palette, at: Point, scale: f32, card: &Dialog) {
    let px = |v: f32| (v * scale).round() as i32;
    let (width, height, places) = dialog_places(scale, card.big.is_some());
    let outer = Rect::sized(at.x, at.y, width, height);
    canvas.rounded(outer, px(14.0), p.line);
    canvas.rounded(outer.inflate(-1), px(13.0), p.chrome);
    let left = at.x + px(18.0);
    let buttons = places.map(|r| Rect::sized(at.x + r.left, at.y + r.top, r.width(), r.height()));
    for (i, r) in buttons.into_iter().enumerate() {
        let color = match (i, card.danger) {
            (1, true) => p.danger,
            _ if card.hovered == Some(i) => p.hover,
            _ => p.field,
        };
        if i == 1 && card.danger && card.hovered == Some(1) {
            canvas.rounded(r.inflate(2), px(10.0), p.text);
        }
        canvas.rounded(r, px(8.0), color);
    }
    unsafe { GdiFlush() };
    line_of_text(back, card.title, Weight::SemiBold, 17.0 * scale, p.text, point(left, at.y + px(16.0)), px(28.0));
    for (n, line) in wrap(card.body, Weight::Regular, 13.0 * scale, width - px(36.0)).iter().enumerate() {
        line_of_text(back, line, Weight::Regular, 13.0 * scale, p.dim, point(left, at.y + px(52.0) + n as i32 * px(20.0)), px(20.0));
    }
    if let Some(big) = card.big {
        line_of_text(back, big, Weight::SemiBold, 20.0 * scale, p.text, point(left, at.y + px(98.0)), px(32.0));
    }
    for (i, (label, r)) in card.buttons.into_iter().zip(buttons).enumerate() {
        let color = if i == 1 && card.danger { p.on_accent } else { p.text };
        // Measured by drawing it where it will not show, to put it in the middle.
        let wide_of = Dib::new(r.width() * 2, r.height()).map_or(0, |d| line_of_text(&d, label, Weight::Medium, 13.0 * scale, color, point(0, 0), d.height));
        line_of_text(back, label, Weight::Medium, 13.0 * scale, color, point((r.left + r.right - wide_of) / 2, r.top), r.height());
    }
}

/// A square of saturation and brightness, a hue strip and the code of the color.
fn color_picker(back: &Dib, canvas: &Canvas, p: &Palette, at: Point, scale: f32, hsv: Hsv) {
    let (width, height, square, hue) = picker(scale);
    canvas.rounded(Rect::sized(at.x, at.y, width, height), (12.0 * scale) as i32, p.chrome);
    // The gradients are filled pixel by pixel in a picture of their own.
    let gradient = |r: Rect, color: &dyn Fn(f32, f32) -> u32| {
        let Some(mut picture) = Dib::new(r.width(), r.height()) else { return };
        let (w, h) = (r.width().max(2), r.height().max(2));
        for (i, pixel) in picture.pixels_mut().iter_mut().enumerate() {
            let (x, y) = (i as i32 % r.width(), i as i32 / r.width());
            *pixel = color(x as f32 / (w - 1) as f32, y as f32 / (h - 1) as f32);
        }
        unsafe { GdiFlush() };
        back.copy(point(at.x + r.left, at.y + r.top), &picture, Rect::sized(0, 0, r.width(), r.height()));
    };
    gradient(square, &|x, y| Hsv { h: hsv.h, s: x, v: 1.0 - y }.rgb());
    gradient(hue, &|x, _| Hsv { h: x, s: 1.0, v: 1.0 }.rgb());
    let mark = |r: Rect, x: f32, y: f32| {
        let center = point(at.x + r.left + (x * (r.width() - 1) as f32) as i32, at.y + r.top + (y * (r.height() - 1) as f32) as i32);
        canvas.dot(center, (7.0 * scale) as i32, 0x000000);
        canvas.dot(center, (6.0 * scale) as i32, 0xffffff);
        center
    };
    let chosen = mark(square, hsv.s, 1.0 - hsv.v);
    canvas.dot(chosen, (4.0 * scale) as i32, hsv.rgb());
    let chosen = mark(hue, hsv.h, 0.5);
    canvas.dot(chosen, (4.0 * scale) as i32, Hsv { h: hsv.h, s: 1.0, v: 1.0 }.rgb());
    let line = at.y + height - (16.0 * scale) as i32;
    canvas.dot(point(at.x + (18.0 * scale) as i32, line), (8.0 * scale) as i32, hsv.rgb());
    canvas.label(&format!("#{:06X}", hsv.rgb()), 12.5 * scale, p.text, point(at.x + (68.0 * scale) as i32, line));
}

fn button_icon(button: Button) -> Icon {
    match button {
        Button::Tool(Tool::Pencil) => Icon::Pencil,
        Button::Tool(Tool::Line) => Icon::Slash,
        Button::Tool(Tool::Arrow) => Icon::MoveUpRight,
        Button::Tool(Tool::Box) => Icon::Square,
        Button::Tool(Tool::Ellipse) => Icon::Circle,
        Button::Tool(Tool::Number) => Icon::Hash,
        Button::Tool(Tool::Text) => Icon::Type,
        Button::Tool(Tool::Marker) => Icon::Highlighter,
        Button::Tool(Tool::Pixelate) => Icon::Grid3x3,
        Button::Tool(Tool::Blur) => Icon::Droplet,
        Button::Undo => Icon::Undo2,
        Button::Redo => Icon::Redo2,
        Button::Copy => Icon::Copy,
        Button::Save => Icon::Save,
        Button::Share => Icon::Share2,
        Button::Close | Button::Color(_) | Button::Mix => Icon::X,
    }
}

/// The finished picture: the selected part of the capture with what was drawn on it.
pub fn export(shot: &Dib, selection: Rect, shapes: &[Shape]) -> Option<Dib> {
    let out = Dib::new(selection.width(), selection.height())?;
    out.copy(point(0, 0), shot, selection);
    let canvas = Canvas::over(&out);
    let offset = point(-selection.left, -selection.top);
    for shape in shapes {
        canvas.shape(shape, offset);
    }
    drop(canvas);
    Some(out)
}

/// The whole capture darkened, to tell the selection apart.
pub fn dimmed(shot: &Dib) -> Option<Dib> {
    let mut dim = Dib::new(shot.width, shot.height)?;
    for (to, &from) in dim.pixels_mut().iter_mut().zip(shot.pixels()) {
        // A bit over half the light, in the three channels at once.
        *to = ((from >> 1) & 0x007f_7f7f) + ((from >> 3) & 0x001f_1f1f);
    }
    Some(dim)
}

/// Rows of red, green and blue, as PNG wants them.
pub fn rgb(picture: &Dib) -> Vec<u8> {
    unsafe { GdiFlush() };
    picture.pixels().iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect()
}

/// A `CF_DIB` for the clipboard: header and rows from the bottom up.
pub fn clipboard_dib(picture: &Dib) -> Vec<u8> {
    unsafe { GdiFlush() };
    let (width, height) = (picture.width as usize, picture.height as usize);
    let size = std::mem::size_of::<BITMAPINFOHEADER>();
    let mut out = Vec::with_capacity(size + width * height * 4);
    out.extend((size as u32).to_le_bytes());
    out.extend(picture.width.to_le_bytes());
    out.extend(picture.height.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.resize(24, 0);
    // 96 DPI: with 0 some programs assume 72 and enlarge the picture, which blurs it.
    out.extend([3780u32.to_le_bytes(), 3780u32.to_le_bytes()].concat());
    out.resize(size, 0);
    for row in picture.pixels().chunks_exact(width).rev() {
        out.extend(row.iter().flat_map(|p| p.to_le_bytes()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::place_bar;

    /// A made-up screen: nothing of the real one ends up in a file.
    fn sample() -> Dib {
        let mut shot = Dib::new(900, 500).unwrap();
        for (i, pixel) in shot.pixels_mut().iter_mut().enumerate() {
            let (x, y) = (i % 900, i / 900);
            *pixel = if (x / 90 + y / 90) % 2 == 0 { 0x00e8e8ee } else { 0x00c9ccd6 };
        }
        shot
    }

    fn shapes() -> Vec<Shape> {
        let shape = |tool, color, points: &[(i32, i32)], text: &str| Shape { tool, color: COLORS[color], width: 4, points: points.iter().map(|&(x, y)| point(x, y)).collect(), text: text.into(), font: 0, angle: 0.0, straight: None, fill: false, number: 0, ink: None };
        vec![
            shape(Tool::Arrow, 0, &[(150, 300), (330, 180)], ""),
            shape(Tool::Box, 3, &[(360, 120), (520, 210)], ""),
            shape(Tool::Line, 2, &[(150, 100), (300, 100)], ""),
            shape(Tool::Pencil, 0, &[(560, 130), (600, 170), (640, 130), (680, 180)], ""),
            shape(Tool::Marker, 1, &[(150, 340), (420, 340)], ""),
            Shape { fill: true, ..shape(Tool::Box, 4, &[(460, 320), (640, 350)], "") },
            shape(Tool::Text, 0, &[(380, 230)], "Talis Shot"),
        ]
    }

    #[test]
    fn icons_are_centered() {
        let picture = Dib::new(64, 64).unwrap();
        for icon in [Icon::Pencil, Icon::Type, Icon::Highlighter, Icon::EyeOff, Icon::Copy, Icon::X] {
            unsafe { GdiFlush() };
            let mut blank = Dib::new(64, 64).unwrap();
            blank.pixels_mut().fill(0);
            picture.copy(point(0, 0), &blank, Rect::sized(0, 0, 64, 64));
            Canvas::over(&picture).icon(icon, 32.0, 0xffffff, point(32, 32));
            unsafe { GdiFlush() };
            let ink: Vec<(i32, i32)> = picture.pixels().iter().enumerate().filter(|(_, p)| **p & 0xff > 40).map(|(i, _)| (i as i32 % 64, i as i32 / 64)).collect();
            let middle = |v: Vec<i32>| (v.iter().min().unwrap() + v.iter().max().unwrap()) as f32 / 2.0;
            let (x, y) = (middle(ink.iter().map(|p| p.0).collect()), middle(ink.iter().map(|p| p.1).collect()));
            assert!((x - 32.0).abs() <= 1.0 && (y - 32.0).abs() <= 1.0, "{icon:?} at {x},{y}");
        }
    }

    #[test]
    fn the_copy_says_its_size_and_96_dpi() {
        let dib = clipboard_dib(&Dib::new(3, 2).unwrap());
        let field = |at: usize| u32::from_le_bytes(dib[at..at + 4].try_into().unwrap());
        assert_eq!((field(4), field(8), field(24), field(28), dib.len()), (3, 2, 3780, 3780, 40 + 24));
    }

    #[test]
    fn the_cursor_falls_between_the_letters() {
        let shape = Shape { tool: Tool::Text, color: 0, width: 4, points: vec![point(10, 10)], text: "Hi \nyou".into(), font: 0, angle: 0.0, straight: None, fill: false, number: 0, ink: None };
        let (places, height) = cursors(&shape);
        assert_eq!(places.len(), 8);
        assert!(places[..4].windows(2).all(|w| w[1].x > w[0].x) && places[4] == point(10, 10 + height));
        assert_eq!(text_index(&shape, point(places[2].x + 1, 12)), 2);
        assert_eq!(text_index(&shape, point(500, 10 + height + 2)), 7);
        assert!(on_text(&shape, point(12, 12)) && !on_text(&shape, point(200, 12)));
    }

    #[test]
    fn typed_text_is_in_the_copy_and_turns_with_its_shape() {
        let shot = Dib::new(200, 200).unwrap();
        let red = |angle: f32| {
            let text = Shape { tool: Tool::Text, color: COLORS[0], width: 4, points: vec![point(100, 100)], text: "HHHH".into(), font: 0, angle, straight: None, fill: false, number: 0, ink: None };
            let out = export(&shot, Rect::sized(0, 0, 200, 200), &[text]).unwrap();
            unsafe { GdiFlush() };
            let inked: Vec<(usize, usize)> = out.pixels().iter().enumerate().filter(|(_, p)| (**p >> 16) & 0xff > 100).map(|(i, _)| (i % 200, i / 200)).collect();
            assert!(!inked.is_empty(), "no text at {angle}");
            inked
        };
        // Flat it goes right of its start and down; a quarter turn takes it down and to the left.
        assert!(red(0.0).iter().all(|&(x, y)| x >= 100 && y >= 100));
        assert!(red(90.0).iter().all(|&(x, y)| x <= 100 && y >= 100));
    }

    #[test]
    fn the_brush_cursor_is_made() {
        assert!(!brush_cursor(Tool::Marker, 16, COLORS[0]).is_null());
    }

    #[test]
    fn what_is_drawn_ends_up_in_the_copy() {
        let shot = sample();
        let selection = Rect { left: 100, top: 60, right: 760, bottom: 380 };
        let out = export(&shot, selection, &shapes()).unwrap();
        assert_eq!((out.width, out.height), (660, 320));
        let at = |x: i32, y: i32| out.pixels()[((y - 60) * 660 + x - 100) as usize] & 0xffffff;
        unsafe { GdiFlush() };
        // Covered is solid, the line is its color and far from everything it is the capture.
        assert_eq!(at(550, 335), COLORS[4]);
        assert_eq!(at(220, 100), COLORS[2]);
        assert_eq!(at(720, 80), shot.pixels()[(80 * 900 + 720) as usize] & 0xffffff);
        assert_eq!(clipboard_dib(&out).len(), 40 + 660 * 320 * 4);
    }

    /// `TALIS_PREVIEW=file.png cargo test -p talis-shot preview` writes how the capture screen looks.
    /// A made-up desktop with a window on it, for the pictures of the README.
    fn desktop() -> Dib {
        let mut shot = Dib::new(900, 500).unwrap();
        for (i, pixel) in shot.pixels_mut().iter_mut().enumerate() {
            let (x, y) = ((i % 900) as u32, (i / 900) as u32);
            *pixel = ((40 + x / 12) << 16) | ((70 + y / 8) << 8) | (120 + x / 10);
        }
        let canvas = Canvas::over(&shot);
        let write = |text: &str, size: f32, color: u32, x: i32, y: i32| canvas.text(text, 0, size, color, point(x, y), false);
        canvas.rounded(Rect::sized(70, 30, 760, 410), 12, 0xfafafc);
        canvas.fill(Rect::sized(70, 72, 760, 1), 0xe2e3e8);
        for (i, color) in [0xff5f57, 0xfebc2e, 0x28c840].into_iter().enumerate() {
            canvas.dot(point(94 + 20 * i as i32, 51), 6, color);
        }
        write("Monthly report", 22.0, 0x1d1d1f, 130, 92);
        write("Visits grew in every region. The south leads this month.", 13.0, 0x5f6368, 130, 128);
        write("Access key:  7F3A-91C2-D04B-66E8", 13.0, 0x5f6368, 130, 152);
        for (i, height) in [70, 96, 84, 120, 108, 170].into_iter().enumerate() {
            let x = 160 + 100 * i as i32;
            canvas.rounded(Rect::sized(x, 390 - height, 46, height), 6, if i == 5 { 0x2f7df6 } else { 0xc7d8f8 });
            write(["Jan", "Feb", "Mar", "Apr", "May", "Jun"][i], 12.0, 0x8a8d93, x + 10, 400);
        }
        drop(canvas);
        shot
    }

    #[test]
    fn preview() {
        let Some(path) = std::env::var_os("TALIS_PREVIEW") else { return };
        let second = std::env::var_os("TALIS_SECOND").is_some();
        let shot = desktop();
        let dim = dimmed(&shot).unwrap();
        let back = Dib::new(900, 500).unwrap();
        let screen = Rect::sized(0, 0, 900, 500);
        let selection = Rect { left: 100, top: 82, right: 800, bottom: 424 };
        let (width, height, _) = toolbar(1.0);
        let bar = if second { point(225, 376) } else { place_bar(selection, width, height, screen, 8) };
        let shape = |tool, color, points: &[(i32, i32)], text: &str| Shape { tool, color: COLORS[color], width: 4, points: points.iter().map(|&(x, y)| point(x, y)).collect(), text: text.into(), font: 0, angle: 0.0, straight: None, fill: false, number: 0, ink: None };
        let shapes = [
            Shape { fill: true, ..shape(Tool::Box, 4, &[(207, 151), (356, 171)], "") },
            shape(Tool::Marker, 1, &[(330, 137), (478, 137)], ""),
            shape(Tool::Box, 0, &[(648, 208), (722, 396)], ""),
            shape(Tool::Arrow, 0, &[(530, 196), (636, 244)], ""),
            shape(Tool::Text, 0, &[(410, 168)], "Best month so far"),
        ];
        let base = desktop();
        for shape in &shapes {
            Canvas::over(&base).shape(shape, point(0, 0));
        }
        let picked = Shape { angle: 350.0, font: 4, ..shape(Tool::Text, 3, &[(190, 222)], "Look at June!") };
        if !second {
            Canvas::over(&base).shape(&shape(Tool::Pencil, 2, &[(300, 262), (330, 244), (362, 258), (396, 232), (430, 240)], ""), point(0, 0));
        }
        let active = second.then_some(&picked);
        scene(&back, &base, &dim, screen, &Scene { selection: Some(selection), active, edit: None, picked: second.then_some(1.0), tool: Some(if second { Tool::Text } else { Tool::Arrow }), color: COLORS[if second { 3 } else { 0 }], custom: 0x9d6ce8, picker: None, hovered: None, history: (true, false), settings: None, fonts: second.then(|| (point(225, 424), 1.0, 4, None)), tip: None, bar: Some((bar, 1.0)), share_menu: None, confirm: None, qr: None });
        image::save_buffer(path, &rgb(&back), 900, 500, image::ExtendedColorType::Rgb8).unwrap();
    }
}
