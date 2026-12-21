//! The selection, what is drawn over it and where the toolbar goes. No Windows here.

use unicode_segmentation::UnicodeSegmentation as _;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

pub fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// The rectangle between two corners, whichever way it was dragged.
    pub fn between(a: Point, b: Point) -> Rect {
        Rect { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
    }

    pub fn sized(left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect { left, top, right: left + width, bottom: top + height }
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }

    pub fn union(&self, other: Rect) -> Rect {
        Rect { left: self.left.min(other.left), top: self.top.min(other.top), right: self.right.max(other.right), bottom: self.bottom.max(other.bottom) }
    }

    pub fn inflate(&self, by: i32) -> Rect {
        Rect { left: self.left - by, top: self.top - by, right: self.right + by, bottom: self.bottom + by }
    }

    /// Keeps what falls inside `outer`.
    pub fn within(&self, outer: Rect) -> Rect {
        let (left, top) = (self.left.clamp(outer.left, outer.right), self.top.clamp(outer.top, outer.bottom));
        Rect { left, top, right: self.right.clamp(left, outer.right), bottom: self.bottom.clamp(top, outer.bottom) }
    }
}

/// What part of the selection is grabbed: the whole of it, or the sides that follow the mouse.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Grip {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

pub const MOVE: Grip = Grip { left: true, top: true, right: true, bottom: true };

/// The grip under a point: a side or a corner within `reach`, the inside, or nothing.
pub fn grip_at(r: Rect, p: Point, reach: i32) -> Option<Grip> {
    let near = Rect { left: r.left - reach, top: r.top - reach, right: r.right + reach, bottom: r.bottom + reach };
    if !near.contains(p) {
        return None;
    }
    let grip = Grip {
        left: (p.x - r.left).abs() <= reach,
        top: (p.y - r.top).abs() <= reach,
        right: (p.x - r.right).abs() <= reach,
        bottom: (p.y - r.bottom).abs() <= reach,
    };
    // Tiny selections: one side of each pair.
    let grip = Grip { left: grip.left && !grip.right, top: grip.top && !grip.bottom, ..grip };
    Some(if grip.left || grip.top || grip.right || grip.bottom { grip } else { MOVE })
}

/// The selection after dragging `grip` by (dx, dy); it stays inside `screen`.
pub fn drag(r: Rect, grip: Grip, dx: i32, dy: i32, screen: Rect) -> Rect {
    if grip == MOVE {
        let left = (r.left + dx).clamp(screen.left, screen.right - r.width());
        let top = (r.top + dy).clamp(screen.top, screen.bottom - r.height());
        return Rect::sized(left, top, r.width(), r.height());
    }
    let add = |on: bool, v: i32, d: i32| if on { v + d } else { v };
    // Dragging a side past the other one turns the rectangle over.
    Rect::between(
        point(add(grip.left, r.left, dx), add(grip.top, r.top, dy)),
        point(add(grip.right, r.right, dx), add(grip.bottom, r.bottom, dy)),
    )
    .within(screen)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pencil,
    Line,
    Arrow,
    Box,
    Ellipse,
    /// A circle with the number of the order it was put in.
    Number,
    Text,
    Marker,
    /// What is under it turns into big squares.
    Pixelate,
    Blur,
}

pub const TOOLS: [Tool; 10] = [Tool::Pencil, Tool::Line, Tool::Arrow, Tool::Box, Tool::Ellipse, Tool::Number, Tool::Text, Tool::Marker, Tool::Pixelate, Tool::Blur];

impl Tool {
    /// Boxes, ellipses and numbered circles can come filled.
    pub fn fills(self) -> bool {
        matches!(self, Tool::Box | Tool::Ellipse | Tool::Number)
    }

    /// Changes the capture under it instead of drawing over it.
    pub fn is_effect(self) -> bool {
        matches!(self, Tool::Pixelate | Tool::Blur)
    }
}

/// The radius of a numbered circle, from the thickness.
pub fn number_radius(width: i32) -> f32 {
    (14.0 + 4.0 * width as f32) / 2.0
}

/// How strong pixelating and blurring are, from the thickness (the wheel).
pub fn effect_level(tool: Tool, width: i32) -> f32 {
    if tool == Tool::Pixelate { 3.0 + 2.0 * width as f32 } else { 2.0 + width as f32 }
}

/// The wheel's range as a percentage: 2 is 0 and 16 is 100.
pub fn width_percent(width: i32) -> i32 {
    ((width - 2) * 100 + 7) / 14
}

/// Drawing colors (content, not interface): red, yellow, green, blue, black, white.
pub const COLORS: [u32; 6] = [0xe5484d, 0xf5c518, 0x30a46c, 0x2f7df6, 0x111111, 0xffffff];

#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    pub tool: Tool,
    pub color: u32,
    pub width: i32,
    /// Pencil and marker: the whole stroke. The others: start and end. Text: where it starts.
    pub points: Vec<Point>,
    pub text: String,
    /// Which of `FONTS` a text is written in.
    pub font: usize,
    /// Degrees it is turned, clockwise, around `pivot`.
    pub angle: f32,
    /// Pencil and marker with Shift held: the point the straight piece starts at.
    pub straight: Option<usize>,
    /// Boxes, ellipses and numbered circles: filled, or only their line.
    pub fill: bool,
    /// The number written in a numbered circle.
    pub number: u32,
    /// The color of that number; without one, what suits the circle.
    pub ink: Option<u32>,
}

impl Shape {
    /// Follows the mouse while it is being drawn; `straight` (Shift) keeps to multiples of 45°.
    pub fn extend(&mut self, p: Point, straight: bool) {
        let far = |a: Point| (a.x - p.x).abs() + (a.y - p.y).abs() >= 3;
        match self.tool {
            Tool::Text | Tool::Number => {}
            Tool::Pencil | Tool::Marker if straight => {
                // The corner goes twice so the curve does not bend the straight piece.
                let from = *self.straight.get_or_insert_with(|| {
                    let last = self.points.len() - 1;
                    self.points.push(self.points[last]);
                    last + 1
                });
                self.points.truncate(from + 1);
                self.points.push(snap(self.points[from], p));
            }
            Tool::Pencil | Tool::Marker => {
                if self.straight.take().is_some() {
                    self.points.extend(self.points.last().copied());
                }
                if self.points.last().is_none_or(|&l| far(l)) {
                    self.points.push(p);
                }
            }
            _ => {
                self.points.truncate(1);
                let start = self.points[0];
                let end = match self.tool {
                    _ if !straight => p,
                    Tool::Line | Tool::Arrow => snap(start, p),
                    // A box becomes a square.
                    _ => {
                        let side = (p.x - start.x).abs().max((p.y - start.y).abs());
                        point(start.x + side * (p.x - start.x).signum(), start.y + side * (p.y - start.y).signum())
                    }
                };
                self.points.push(end);
            }
        }
    }

    /// Nothing to see: a click without dragging, or a text left empty.
    pub fn empty(&self) -> bool {
        match self.tool {
            Tool::Text => self.text.trim().is_empty(),
            Tool::Number => false,
            Tool::Pencil | Tool::Marker => self.points.len() < 2,
            _ => self.points.len() < 2 || self.points[0] == self.points[1],
        }
    }
}

/// `to` moved to the closest horizontal, vertical or diagonal line from `from`.
pub fn snap(from: Point, to: Point) -> Point {
    let (dx, dy) = ((to.x - from.x) as f32, (to.y - from.y) as f32);
    let eighth = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / eighth).round() * eighth;
    let (ux, uy) = (angle.cos(), angle.sin());
    let length = dx * ux + dy * uy;
    point(from.x + (length * ux).round() as i32, from.y + (length * uy).round() as i32)
}

/// A color as the picker sees it: hue (0 to 1 around the wheel), saturation and brightness.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn rgb(self) -> u32 {
        let channel = |n: f32| {
            let k = (n + self.h * 6.0) % 6.0;
            let value = self.v - self.v * self.s * k.min(4.0 - k).clamp(0.0, 1.0);
            (value * 255.0).round() as u32
        };
        channel(5.0) << 16 | channel(3.0) << 8 | channel(1.0)
    }

    pub fn of(rgb: u32) -> Hsv {
        let [r, g, b] = [16, 8, 0].map(|shift| (rgb >> shift & 255) as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = match () {
            _ if d == 0.0 => 0.0,
            _ if max == r => ((g - b) / d).rem_euclid(6.0),
            _ if max == g => (b - r) / d + 2.0,
            _ => (r - g) / d + 4.0,
        };
        Hsv { h: h / 6.0, s: if max == 0.0 { 0.0 } else { d / max }, v: max }
    }
}

/// The color picker: its size, the saturation and brightness square and the hue strip under it.
pub fn picker(scale: f32) -> (i32, i32, Rect, Rect) {
    let px = |v: f32| (v * scale).round() as i32;
    let square = Rect::sized(px(10.0), px(10.0), px(200.0), px(130.0));
    let hue = Rect::sized(square.left, square.bottom + px(10.0), square.width(), px(14.0));
    (square.right + px(10.0), hue.bottom + px(32.0), square, hue)
}

/// The key alone that presses a button, for those that have one (virtual key codes are these characters).
fn key_of(button: Button) -> Option<u8> {
    Some(match button {
        Button::Tool(Tool::Pencil) => b'P',
        Button::Tool(Tool::Line) => b'L',
        Button::Tool(Tool::Arrow) => b'A',
        Button::Tool(Tool::Box) => b'R',
        Button::Tool(Tool::Ellipse) => b'E',
        Button::Tool(Tool::Number) => b'N',
        Button::Tool(Tool::Text) => b'T',
        Button::Tool(Tool::Marker) => b'M',
        Button::Tool(Tool::Pixelate) => b'X',
        Button::Tool(Tool::Blur) => b'B',
        Button::Color(i) => b'1' + i as u8,
        Button::Mix => b'1' + COLORS.len() as u8,
        _ => return None,
    })
}

/// The button a key presses.
pub fn button_for(key: u16) -> Option<Button> {
    toolbar(1.0).2.into_iter().map(|p| p.0).find(|&b| key_of(b).map(u16::from) == Some(key))
}

/// The shortcut as the tooltip writes it.
pub fn shortcut(button: Button) -> String {
    match button {
        Button::Undo => "Ctrl+Z".into(),
        Button::Redo => "Ctrl+Y".into(),
        Button::Copy => "Ctrl+C".into(),
        Button::Save => "Ctrl+S".into(),
        Button::Share => "Ctrl+Shift+S".into(),
        Button::Close => "Esc".into(),
        _ => key_of(button).map(|k| char::from(k).to_string()).unwrap_or_default(),
    }
}

/// What of a selected element is being pulled.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grab {
    Rotate,
    /// A corner of its box: 0 top left, then clockwise.
    Corner(usize),
    /// An end of a line or arrow.
    End(usize),
}

pub fn turn(p: Point, around: Point, degrees: f32) -> Point {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = ((p.x - around.x) as f32, (p.y - around.y) as f32);
    point(around.x + (x * cos - y * sin).round() as i32, around.y + (x * sin + y * cos).round() as i32)
}

/// How thick a tool draws with the chosen width.
pub fn stroke_width(tool: Tool, width: i32) -> i32 {
    if tool == Tool::Marker { width * 5 } else { width }
}

fn segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let (vx, vy, wx, wy) = ((b.x - a.x) as f32, (b.y - a.y) as f32, (p.x - a.x) as f32, (p.y - a.y) as f32);
    let along = ((vx * wx + vy * wy) / (vx * vx + vy * vy).max(1.0)).clamp(0.0, 1.0);
    (wx - along * vx).hypot(wy - along * vy)
}

impl Shape {
    /// The box around its points, before turning.
    pub fn around(&self) -> Rect {
        let first = self.points.first().copied().unwrap_or(point(0, 0));
        self.points.iter().fold(Rect::between(first, first), |r, &p| r.union(Rect::between(p, p)))
    }

    /// What it turns around: a text its start, which does not move as it is written; the rest their middle.
    pub fn pivot(&self) -> Point {
        let r = self.around();
        match self.tool {
            Tool::Text => point(r.left, r.top),
            _ => point((r.left + r.right) / 2, (r.top + r.bottom) / 2),
        }
    }

    /// A point of the screen as the shape sees it before turning, and the way back.
    pub fn local(&self, p: Point) -> Point {
        turn(p, self.pivot(), -self.angle)
    }

    pub fn shown(&self, p: Point) -> Point {
        turn(p, self.pivot(), self.angle)
    }

    pub fn shift(&mut self, dx: i32, dy: i32) {
        for p in &mut self.points {
            *p = point(p.x + dx, p.y + dy);
        }
    }

    /// Moved so that `fixed` (a local point) stays where `before` had it on screen.
    fn held(mut self, before: &Shape, fixed: Point) -> Shape {
        let (was, is) = (before.shown(fixed), self.shown(fixed));
        self.shift(was.x - is.x, was.y - is.y);
        self
    }

    /// Turned as the mouse goes from `from` to `to` around its `middle` (local); `snap` (Shift) in steps of 15°.
    pub fn rotated(&self, middle: Point, from: Point, to: Point, snap: bool) -> Shape {
        let center = self.shown(middle);
        let angle = |p: Point| ((p.y - center.y) as f32).atan2((p.x - center.x) as f32).to_degrees();
        let mut shape = self.clone();
        shape.angle = (self.angle + angle(to) - angle(from)).rem_euclid(360.0);
        if snap {
            shape.angle = (shape.angle / 15.0).round() * 15.0;
        }
        shape.held(self, middle)
    }

    /// Resized by a corner, or one end of a line moved; the opposite side stays.
    pub fn pulled(&self, grab: Grab, from: Point, to: Point, straight: bool) -> Shape {
        let (from, to) = (self.local(from), self.local(to));
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        let mut shape = self.clone();
        match grab {
            Grab::Rotate => shape,
            Grab::End(i) => {
                let fixed = self.points[1 - i];
                let end = point(self.points[i].x + dx, self.points[i].y + dy);
                shape.points[i] = if straight { snap(fixed, end) } else { end };
                shape.held(self, fixed)
            }
            Grab::Corner(i) => {
                let r = self.around();
                let corners = [point(r.left, r.top), point(r.right, r.top), point(r.right, r.bottom), point(r.left, r.bottom)];
                let (corner, fixed) = (corners[i], corners[(i + 2) % 4]);
                // A side without size (a flat stroke) cannot be scaled.
                let ratio = |moved: i32, size: i32| if size == 0 { 1.0 } else { (size + moved) as f32 / size as f32 };
                let (sx, sy) = (ratio(dx, corner.x - fixed.x), ratio(dy, corner.y - fixed.y));
                for p in &mut shape.points {
                    *p = point(fixed.x + ((p.x - fixed.x) as f32 * sx).round() as i32, fixed.y + ((p.y - fixed.y) as f32 * sy).round() as i32);
                }
                shape.held(self, fixed)
            }
        }
    }

    /// Is `p` on the drawing? A box only on its border, so what it frames can still be reached.
    /// Texts need their letters measured: see `draw::on_text`.
    pub fn hits(&self, p: Point) -> bool {
        let p = self.local(p);
        let reach = stroke_width(self.tool, self.width) / 2 + 6;
        match self.tool {
            Tool::Text => false,
            Tool::Box if self.fill => self.around().inflate(4).contains(p),
            Tool::Box => self.around().inflate(reach).contains(p) && !self.around().inflate(-reach).contains(p),
            Tool::Pixelate | Tool::Blur => self.around().inflate(4).contains(p),
            Tool::Number => self.points.first().is_some_and(|c| ((p.x - c.x) as f32).hypot((p.y - c.y) as f32) <= number_radius(self.width) + 4.0),
            Tool::Ellipse => {
                let r = self.around();
                let (a, b) = (r.width() as f32 / 2.0 + 0.5, r.height() as f32 / 2.0 + 0.5);
                let (x, y) = (p.x as f32 - (r.left + r.right) as f32 / 2.0, p.y as f32 - (r.top + r.bottom) as f32 / 2.0);
                let inside = (x / a).powi(2) + (y / b).powi(2);
                // Near its line (in the scale of the line's width), or anywhere inside a filled one.
                let near = reach as f32 / a.min(b).max(1.0);
                if self.fill { inside <= 1.0 + near } else { (inside.sqrt() - 1.0).abs() <= near }
            }
            _ => self.points.windows(2).any(|s| segment_distance(p, s[0], s[1]) <= reach as f32),
        }
    }
}

/// Where the text cursor goes with the keyboard.
#[derive(Clone, Copy)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

/// Where the cursor can stop, in characters: between what reads as one letter (an emoji can be several).
fn stops(text: &str) -> Vec<usize> {
    let mut at = 0;
    let mut stops = vec![0];
    stops.extend(text.graphemes(true).map(|g| {
        at += g.chars().count();
        at
    }));
    stops
}

/// The text cursor and the other end of what is selected, counted in characters.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Edit {
    pub at: usize,
    pub anchor: usize,
}

impl Edit {
    pub fn selected(&self) -> std::ops::Range<usize> {
        self.at.min(self.anchor)..self.at.max(self.anchor)
    }

    /// Moves the cursor; `select` (Shift) leaves the other end where it was.
    pub fn go(&mut self, to: usize, select: bool) {
        self.at = to;
        if !select {
            self.anchor = to;
        }
    }

    pub fn all(&mut self, text: &str) {
        *self = Edit { anchor: 0, at: text.chars().count() };
    }

    /// Writes `with` over what is selected.
    pub fn replace(&mut self, text: &mut String, with: &str) {
        let range = self.selected();
        let byte = |i: usize| text.char_indices().nth(i).map_or(text.len(), |c| c.0);
        let bytes = byte(range.start)..byte(range.end);
        text.replace_range(bytes, with);
        self.go(range.start + with.chars().count(), false);
    }

    /// Writes what is still being composed (the emoji panel, accents of other languages) over the `before`
    /// characters composed until now, and says how many it takes.
    pub fn compose(&mut self, text: &mut String, before: usize, with: &str) -> usize {
        if before > 0 {
            self.anchor = self.at.saturating_sub(before);
        }
        if before > 0 || !with.is_empty() {
            self.replace(text, with);
        }
        with.chars().count()
    }

    /// Backspace (`back`) or Delete: what is selected, or the character on that side.
    pub fn erase(&mut self, text: &mut String, back: bool) {
        if self.selected().is_empty() {
            let stops = stops(text);
            let to = if back { stops.iter().rev().find(|&&s| s < self.at) } else { stops.iter().find(|&&s| s > self.at) }.copied().unwrap_or(self.at);
            self.go(to, true);
        }
        self.replace(text, "");
    }

    pub fn step(&mut self, text: &str, to: Move, select: bool) {
        let chars: Vec<char> = text.chars().collect();
        let start = |i: usize| chars[..i].iter().rposition(|&c| c == '\n').map_or(0, |n| n + 1);
        let end = |i: usize| chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |n| i + n);
        let (at, range) = (self.at, self.selected());
        let column = at - start(at);
        let to = match to {
            // Without Shift, the arrows first drop the selection on their side.
            Move::Left if !select && !range.is_empty() => range.start,
            Move::Right if !select && !range.is_empty() => range.end,
            Move::Left => stops(text).into_iter().rev().find(|&s| s < at).unwrap_or(0),
            Move::Right => stops(text).into_iter().find(|&s| s > at).unwrap_or(at),
            Move::Home => start(at),
            Move::End => end(at),
            Move::Up if start(at) == 0 => 0,
            Move::Up => (start(start(at) - 1) + column).min(start(at) - 1),
            Move::Down if end(at) == chars.len() => chars.len(),
            Move::Down => (end(at) + 1 + column).min(end(end(at) + 1)),
        };
        // Up and down count characters: never into the middle of an emoji.
        let to = stops(text).into_iter().rev().find(|&s| s <= to).unwrap_or(0);
        self.go(to, select);
    }
}

/// A card that asks something: its size and its two buttons, at the bottom right. `big` leaves room for a large line.
pub fn dialog_places(scale: f32, big: bool) -> (i32, i32, [Rect; 2]) {
    let px = |v: f32| (v * scale).round() as i32;
    let (width, height) = (px(380.0), px(if big { 188.0 } else { 148.0 }));
    let button = |right: i32| Rect::sized(right - px(132.0), height - px(48.0), px(132.0), px(30.0));
    let last = button(width - px(18.0));
    (width, height, [button(last.left - px(8.0)), last])
}

/// The fonts for typed text: all come with Windows.
pub const FONTS: [&str; 6] = ["Segoe UI", "Arial", "Times New Roman", "Consolas", "Comic Sans MS", "Impact"];

/// The row of fonts: its size and the place of each name.
pub fn font_row(scale: f32) -> (i32, i32, Vec<Rect>) {
    let px = |v: f32| (v * scale).round() as i32;
    let mut x = px(5.0);
    let places = FONTS
        .iter()
        .map(|name| {
            let r = Rect::sized(x, px(5.0), px(name.len() as f32 * 7.5 + 22.0), px(28.0));
            x = r.right + px(2.0);
            r
        })
        .collect();
    (x + px(3.0), px(38.0), places)
}

/// What the row of options under the bar can set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Setting {
    Outline,
    Filled,
    /// The color of the numbers: one of `INKS`, or automatic.
    Ink(Option<u32>),
}

/// The colors a number can be written in.
pub const INKS: [u32; 5] = [0xffffff, 0x111111, 0xf5c518, 0xe5484d, 0x2f7df6];

/// The row of options of a tool: its size, the place of each button and where the wheel's label goes (a mouse and
/// what the wheel changes).
pub fn settings_row(tool: Tool, scale: f32) -> (i32, i32, Vec<(Setting, Rect)>, Rect) {
    let px = |v: f32| (v * scale).round() as i32;
    let mut x = px(5.0);
    let mut places = Vec::new();
    let mut put = |setting: Setting, width: f32, gap: f32, x: &mut i32| {
        places.push((setting, Rect::sized(*x, px(5.0), px(width), px(28.0))));
        *x += px(width + gap);
    };
    if tool.fills() {
        put(Setting::Outline, 92.0, 2.0, &mut x);
        put(Setting::Filled, 92.0, 2.0, &mut x);
    }
    if tool == Tool::Number {
        x += px(8.0);
        put(Setting::Ink(None), 52.0, 4.0, &mut x);
        INKS.into_iter().for_each(|c| put(Setting::Ink(Some(c)), 24.0, 2.0, &mut x));
    }
    if !places.is_empty() {
        x += px(8.0);
    }
    let label = Rect::sized(x, px(5.0), px(if tool.is_effect() { 150.0 } else { 90.0 }), px(28.0));
    (label.right + px(5.0), px(38.0), places, label)
}

/// The two back corners and the tip of an arrow from `from` to `to`, and where its line ends.
pub fn arrow_head(from: Point, to: Point, width: i32) -> ([Point; 3], Point) {
    let (dx, dy) = ((to.x - from.x) as f32, (to.y - from.y) as f32);
    let length = dx.hypot(dy).max(1.0);
    let (ux, uy) = (dx / length, dy / length);
    // Grows with the line, but never longer than the arrow itself.
    let long = (width as f32 * 4.0 + 6.0).min(length);
    let wide = long * 0.55;
    let back = (to.x as f32 - ux * long, to.y as f32 - uy * long);
    let at = |x: f32, y: f32| point(x.round() as i32, y.round() as i32);
    let head = [to, at(back.0 - uy * wide, back.1 + ux * wide), at(back.0 + uy * wide, back.1 - ux * wide)];
    (head, at(to.x as f32 - ux * long * 0.8, to.y as f32 - uy * long * 0.8))
}

/// A button of the toolbar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Tool(Tool),
    Color(usize),
    /// The custom color, which opens the picker.
    Mix,
    Undo,
    Redo,
    Copy,
    Save,
    /// Opens the ways of sharing.
    Share,
    Close,
}

/// Width of the bar, height and each button's place inside it, at a screen scale.
pub fn toolbar(scale: f32) -> (i32, i32, Vec<(Button, Rect)>) {
    let px = |v: f32| (v * scale).round() as i32;
    let (pad, big, small, gap) = (px(5.0), px(32.0), px(22.0), px(11.0));
    let mut x = pad;
    let mut places = Vec::new();
    let mut put = |button, wide: i32, x: &mut i32| {
        places.push((button, Rect::sized(*x, pad + (big - wide) / 2, wide, wide)));
        *x += wide;
    };
    TOOLS.into_iter().for_each(|t| put(Button::Tool(t), big, &mut x));
    x += gap;
    (0..COLORS.len()).for_each(|i| put(Button::Color(i), small, &mut x));
    put(Button::Mix, small, &mut x);
    x += gap;
    [Button::Undo, Button::Redo, Button::Copy, Button::Save, Button::Share, Button::Close].into_iter().for_each(|b| put(b, big, &mut x));
    (x + pad, big + pad * 2, places)
}

/// The menu of the share button: its size and the row of the QR inside it.
pub fn share_menu(scale: f32) -> (i32, i32, Rect) {
    let px = |v: f32| (v * scale).round() as i32;
    let row = Rect::sized(px(5.0), px(5.0), px(140.0), px(32.0));
    (row.right + px(5.0), row.bottom + px(5.0), row)
}

/// Where the bar goes: under the selection, above it, or inside, always on `screen` (that of one monitor).
pub fn place_bar(selection: Rect, width: i32, height: i32, screen: Rect, gap: i32) -> Point {
    let x = (selection.right - width).clamp(screen.left, (screen.right - width).max(screen.left));
    let below = selection.bottom + gap;
    let above = selection.top - gap - height;
    let y = if below + height <= screen.bottom {
        below
    } else if above >= screen.top {
        above
    } else {
        (selection.bottom - gap - height).clamp(screen.top, (screen.bottom - height).max(screen.top))
    };
    point(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { left: 0, top: 0, right: 1000, bottom: 800 };

    #[test]
    fn the_selection_is_grabbed_moved_and_resized() {
        let r = Rect::between(point(300, 200), point(100, 100));
        assert_eq!(r, Rect { left: 100, top: 100, right: 300, bottom: 200 });
        assert_eq!(grip_at(r, point(200, 150), 6), Some(MOVE));
        assert_eq!(grip_at(r, point(302, 150), 6), Some(Grip { left: false, top: false, right: true, bottom: false }));
        assert_eq!(grip_at(r, point(99, 99), 6), Some(Grip { left: true, top: true, right: false, bottom: false }));
        assert_eq!(grip_at(r, point(400, 150), 6), None);
        // Moving stops at the edge; a side dragged past the other turns it over.
        assert_eq!(drag(r, MOVE, -500, 0, SCREEN), Rect { left: 0, top: 100, right: 200, bottom: 200 });
        let right = Grip { left: false, top: false, right: true, bottom: false };
        assert_eq!(drag(r, right, -250, 0, SCREEN), Rect { left: 50, top: 100, right: 100, bottom: 200 });
    }

    #[test]
    fn a_click_without_dragging_draws_nothing() {
        let mut line = Shape { tool: Tool::Line, color: 0, width: 4, points: vec![point(1, 1)], text: String::new(), font: 0, angle: 0.0, straight: None, fill: false, number: 0, ink: None };
        assert!(line.empty());
        line.extend(point(5, 5), false);
        line.extend(point(9, 9), false);
        assert_eq!(line.points, [point(1, 1), point(9, 9)]);
        assert!(!line.empty());
    }

    #[test]
    fn shift_keeps_to_45_degrees() {
        assert_eq!(snap(point(0, 0), point(100, 8)), point(100, 0));
        assert_eq!(snap(point(0, 0), point(90, 100)), point(95, 95));
        let mut stroke = Shape { tool: Tool::Pencil, color: 0, width: 4, points: vec![point(0, 0)], text: String::new(), font: 0, angle: 0.0, straight: None, fill: false, number: 0, ink: None };
        stroke.extend(point(50, 4), true);
        stroke.extend(point(80, 6), true);
        assert_eq!(stroke.points, [point(0, 0), point(0, 0), point(80, 0)]);
        let mut square = Shape { tool: Tool::Box, ..stroke };
        square.points.truncate(1);
        square.extend(point(40, -10), true);
        assert_eq!(square.points[1], point(40, -40));
    }

    #[test]
    fn colors_go_to_the_picker_and_back() {
        assert_eq!(COLORS.map(|c| Hsv::of(c).rgb()), COLORS);
        assert_eq!(Hsv { h: 1.0 / 3.0, s: 1.0, v: 1.0 }.rgb(), 0x00ff00);
    }

    #[test]
    fn every_button_has_its_own_shortcut() {
        let all: Vec<Button> = toolbar(1.0).2.into_iter().map(|p| p.0).collect();
        let mut keys: Vec<String> = all.iter().map(|&b| shortcut(b)).collect();
        assert!(keys.iter().all(|k| !k.is_empty()));
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), all.len());
        assert_eq!(button_for(u16::from(b'A')), Some(Button::Tool(Tool::Arrow)));
    }

    #[test]
    fn text_is_selected_and_written_over() {
        let mut text = String::from("año\nde luz");
        let mut edit = Edit::default();
        edit.step(&text, Move::Down, false);
        edit.step(&text, Move::End, true);
        assert_eq!(edit.selected(), 4..10);
        edit.replace(&mut text, "sol");
        assert_eq!(text, "año\nsol");
        edit.step(&text, Move::Up, false);
        edit.erase(&mut text, true);
        assert_eq!((text.as_str(), edit.at), ("añ\nsol", 2));
        edit.all(&text);
        edit.erase(&mut text, false);
        assert!(text.is_empty());
    }

    #[test]
    fn elements_are_hit_turned_and_resized() {
        let line = Shape { tool: Tool::Line, color: 0, width: 4, points: vec![point(0, 0), point(100, 0)], text: String::new(), font: 0, angle: 0.0, straight: None, fill: false, number: 0, ink: None };
        assert!(line.hits(point(50, 5)) && !line.hits(point(50, 30)));
        // A quarter turn around the middle stands it up.
        let up = line.rotated(point(50, 0), point(100, 0), point(50, 50), false);
        assert_eq!(up.angle, 90.0);
        assert!(up.hits(point(50, 40)) && !up.hits(point(90, 0)));
        let longer = up.pulled(Grab::End(1), point(50, 50), point(50, 90), false);
        assert_eq!((longer.shown(longer.points[0]), longer.shown(longer.points[1])), (point(50, -50), point(50, 90)));
        let square = Shape { tool: Tool::Box, points: vec![point(10, 10), point(30, 30)], ..line };
        assert!(square.hits(point(10, 20)) && !square.hits(point(20, 20)));
        assert_eq!(square.pulled(Grab::Corner(2), point(30, 30), point(50, 70), false).points, [point(10, 10), point(50, 70)]);
    }

    #[test]
    fn what_is_composed_is_written_over_until_it_is_done() {
        let mut text = String::from("ab");
        let mut edit = Edit { at: 1, anchor: 1 };
        let one = edit.compose(&mut text, 0, "x");
        assert_eq!((text.as_str(), one), ("axb", 1));
        let two = edit.compose(&mut text, one, "xy");
        assert_eq!((text.as_str(), two, edit.at), ("axyb", 2, 3));
        // Given up: nothing of it stays.
        edit.compose(&mut text, two, "");
        assert_eq!((text.as_str(), edit.at), ("ab", 1));
    }

    #[test]
    fn an_emoji_is_one_letter() {
        // A family is five characters and a flag two.
        let mut text = String::from("a👨\u{200d}👩\u{200d}👧b🇦🇷");
        let mut edit = Edit::default();
        edit.step(&text, Move::Right, false);
        edit.step(&text, Move::Right, false);
        assert_eq!(edit.at, 6);
        edit.erase(&mut text, true);
        assert_eq!(text, "ab🇦🇷");
        edit.step(&text, Move::End, false);
        edit.erase(&mut text, true);
        assert_eq!(text, "ab");
    }

    #[test]
    fn the_arrow_points_to_its_end() {
        let ([tip, a, b], end) = arrow_head(point(0, 0), point(100, 0), 4);
        assert_eq!(tip, point(100, 0));
        assert_eq!((a.x, b.x, a.y), (78, 78, -b.y));
        assert!(end.x > a.x && end.x < tip.x);
    }

    #[test]
    fn the_bar_stays_on_screen() {
        let (width, height, places) = toolbar(1.0);
        assert!(places.iter().all(|(_, r)| r.left >= 0 && r.right <= width && r.bottom <= height));
        let low = Rect { left: 0, top: 700, right: 200, bottom: 800 };
        assert_eq!(place_bar(low, width, height, SCREEN, 8), point(0, 700 - 8 - height));
        let all = place_bar(SCREEN, width, height, SCREEN, 8);
        assert_eq!(all, point(1000 - width, 800 - 8 - height));
    }

    fn mark(tool: Tool, points: &[(i32, i32)], fill: bool) -> Shape {
        Shape { tool, color: 0, width: 4, points: points.iter().map(|&(x, y)| point(x, y)).collect(), text: String::new(), font: 0, angle: 0.0, straight: None, fill, number: 1, ink: None }
    }

    #[test]
    fn a_numbered_circle_is_one_click_and_the_new_tools_have_keys() {
        assert!(!mark(Tool::Number, &[(5, 5)], true).empty());
        assert!(mark(Tool::Ellipse, &[(5, 5)], false).empty());
        for (key, tool) in [(b'E', Tool::Ellipse), (b'N', Tool::Number), (b'X', Tool::Pixelate), (b'B', Tool::Blur)] {
            assert_eq!(button_for(u16::from(key)), Some(Button::Tool(tool)));
        }
        assert!(TOOLS.contains(&Tool::Pixelate) && TOOLS.len() == 10);
    }

    #[test]
    fn an_ellipse_is_hit_on_its_line_or_anywhere_inside_when_filled() {
        let ring = mark(Tool::Ellipse, &[(0, 0), (100, 60)], false);
        assert!(ring.hits(point(0, 30)));
        assert!(!ring.hits(point(50, 30)));
        assert!(!ring.hits(point(0, 0)));
        let filled = mark(Tool::Ellipse, &[(0, 0), (100, 60)], true);
        assert!(filled.hits(point(50, 30)));
        assert!(!filled.hits(point(2, 2)));
        assert!(mark(Tool::Number, &[(50, 50)], false).hits(point(55, 50)));
        assert!(!mark(Tool::Number, &[(50, 50)], false).hits(point(120, 50)));
    }

    #[test]
    fn the_row_of_options_has_what_each_tool_can_set() {
        let (_, _, pencil, _) = settings_row(Tool::Pencil, 1.0);
        assert!(pencil.is_empty());
        let (_, _, boxed, _) = settings_row(Tool::Box, 1.0);
        assert_eq!(boxed.iter().map(|b| b.0).collect::<Vec<_>>(), [Setting::Outline, Setting::Filled]);
        let (width, _, number, label) = settings_row(Tool::Number, 1.0);
        assert_eq!(number.len(), 2 + 1 + INKS.len());
        assert!(number.iter().all(|(_, r)| r.right <= label.left && r.right < width));
        assert_eq!((width_percent(2), width_percent(16)), (0, 100));
    }
}
