//! What was drawn, put on the picture itself: the capture is saved or copied with the marks in it. Plain pixels, no
//! system call, so the same drawing comes out anywhere. (On Windows Direct2D does it.)

use image::{Rgba, RgbaImage};

use crate::model::{Point, Shape, Tool, arrow_head, stroke_width};

/// Marker ink lets what is under it show.
const MARKER_ALPHA: f32 = 0.4;

/// How much of the pixel at (x, y) a line of `width` from `a` to `b` covers, with soft edges.
fn segment(x: f32, y: f32, a: (f32, f32), b: (f32, f32), width: f32) -> f32 {
    let (vx, vy, wx, wy) = (b.0 - a.0, b.1 - a.1, x - a.0, y - a.1);
    let along = ((vx * wx + vy * wy) / (vx * vx + vy * vy).max(1e-6)).clamp(0.0, 1.0);
    let distance = (wx - along * vx).hypot(wy - along * vy);
    (width / 2.0 + 0.5 - distance).clamp(0.0, 1.0)
}

/// Is the point inside the triangle?
fn inside(p: (f32, f32), t: &[(f32, f32); 3]) -> bool {
    let side = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let (d1, d2, d3) = (side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0]));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

/// Draws `shapes` on `image`. Their points are in the screen's own units; `origin` is where the image starts in them
/// and `scale` how many pixels of the image each unit is.
pub fn paint(image: &mut RgbaImage, shapes: &[Shape], origin: Point, scale: f32) {
    for shape in shapes {
        paint_one(image, shape, origin, scale);
    }
}

fn paint_one(image: &mut RgbaImage, shape: &Shape, origin: Point, scale: f32) {
    let at = |p: &Point| (((p.x - origin.x) as f32 + 0.5) * scale, ((p.y - origin.y) as f32 + 0.5) * scale);
    let points: Vec<(f32, f32)> = shape.points.iter().map(at).collect();
    if points.len() < 2 {
        return;
    }
    let width = (stroke_width(shape.tool, shape.width) as f32 * scale).max(1.0);
    // What the line covers: pieces from point to point (a box is four of them, an arrow stops where its head starts).
    let mut pieces: Vec<((f32, f32), (f32, f32))> = Vec::new();
    let mut head: Option<[(f32, f32); 3]> = None;
    let mut solid: Option<((f32, f32), (f32, f32))> = None;
    match shape.tool {
        Tool::Pencil | Tool::Marker => pieces.extend(points.windows(2).map(|w| (w[0], w[1]))),
        Tool::Line => pieces.push((points[0], points[1])),
        Tool::Arrow => {
            let (corners, base) = arrow_head(shape.points[0], shape.points[1], shape.width);
            let base = at(&base);
            // The head is measured in the screen's units; the line ends inside it.
            pieces.push((points[0], (base.0, base.1)));
            head = Some([at(&corners[0]), at(&corners[1]), at(&corners[2])]);
        }
        Tool::Box => {
            let (a, b) = (points[0], points[1]);
            let corners = [a, (b.0, a.1), b, (a.0, b.1), a];
            pieces.extend(corners.windows(2).map(|w| (w[0], w[1])));
        }
        Tool::Cover => solid = Some((points[0], points[1])),
        Tool::Text => return,
    }
    let alpha = if shape.tool == Tool::Marker { MARKER_ALPHA } else { 1.0 };
    let (r, g, b) = ((shape.color >> 16 & 0xff) as u8, (shape.color >> 8 & 0xff) as u8, (shape.color & 0xff) as u8);
    // The box that holds all of it.
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &points {
        (left, top, right, bottom) = (left.min(p.0), top.min(p.1), right.max(p.0), bottom.max(p.1));
    }
    let reach = width + 2.0 + head.map_or(0.0, |_| width * 6.0 + 12.0);
    let x0 = ((left - reach).floor().max(0.0)) as u32;
    let y0 = ((top - reach).floor().max(0.0)) as u32;
    let x1 = ((right + reach).ceil().min(image.width() as f32)) as u32;
    let y1 = ((bottom + reach).ceil().min(image.height() as f32)) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut covered = pieces.iter().map(|&(a, b)| segment(cx, cy, a, b, width)).fold(0.0f32, f32::max);
            if let Some(t) = &head {
                // Four samples inside the pixel: soft enough edges for a triangle.
                let share = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)].iter().filter(|(dx, dy)| inside((x as f32 + dx, y as f32 + dy), t)).count() as f32 / 4.0;
                covered = covered.max(share);
            }
            if let Some((a, b)) = solid {
                let (l, t, rr, bb) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
                covered = if cx >= l && cx < rr && cy >= t && cy < bb { 1.0 } else { 0.0 };
            }
            if covered > 0.0 {
                let pixel = image.get_pixel_mut(x, y);
                let k = covered * alpha;
                let mix = |old: u8, new: u8| (old as f32 * (1.0 - k) + new as f32 * k).round() as u8;
                *pixel = Rgba([mix(pixel[0], r), mix(pixel[1], g), mix(pixel[2], b), 255]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::point;

    fn shape(tool: Tool, points: Vec<Point>) -> Shape {
        Shape { tool, color: 0xff0000, width: 4, points, text: String::new(), font: 0, angle: 0.0, straight: None }
    }

    fn blank() -> RgbaImage {
        RgbaImage::from_pixel(40, 40, Rgba([255, 255, 255, 255]))
    }

    #[test]
    fn a_line_colors_its_path_and_not_what_is_far() {
        let mut image = blank();
        paint(&mut image, &[shape(Tool::Line, vec![point(5, 20), point(35, 20)])], point(0, 0), 1.0);
        assert_eq!(*image.get_pixel(20, 20), Rgba([255, 0, 0, 255]));
        assert_eq!(*image.get_pixel(20, 5), Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn a_cover_hides_everything_under_it() {
        let mut image = blank();
        paint(&mut image, &[shape(Tool::Cover, vec![point(10, 10), point(30, 30)])], point(0, 0), 1.0);
        assert_eq!(*image.get_pixel(15, 15), Rgba([255, 0, 0, 255]));
        assert_eq!(*image.get_pixel(35, 35), Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn a_marker_lets_what_is_under_it_show() {
        let mut image = blank();
        paint(&mut image, &[shape(Tool::Marker, vec![point(5, 20), point(35, 20)])], point(0, 0), 1.0);
        let inked = image.get_pixel(20, 20);
        assert!(inked[0] == 255 && inked[1] > 100 && inked[1] < 200, "{inked:?}");
    }

    #[test]
    fn an_arrow_has_a_head_and_a_box_is_hollow() {
        let mut image = blank();
        paint(&mut image, &[shape(Tool::Arrow, vec![point(5, 20), point(35, 20)])], point(0, 0), 1.0);
        // Where the head is wider than the line.
        assert_eq!(*image.get_pixel(20, 14), Rgba([255, 0, 0, 255]));
        assert_eq!(*image.get_pixel(8, 12), Rgba([255, 255, 255, 255]));
        let mut image = blank();
        paint(&mut image, &[shape(Tool::Box, vec![point(5, 5), point(35, 35)])], point(0, 0), 1.0);
        assert_eq!(*image.get_pixel(20, 5), Rgba([255, 0, 0, 255]));
        assert_eq!(*image.get_pixel(20, 20), Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn the_origin_and_the_scale_move_the_drawing() {
        let mut image = blank();
        paint(&mut image, &[shape(Tool::Cover, vec![point(110, 110), point(115, 115)])], point(100, 100), 2.0);
        assert_eq!(*image.get_pixel(25, 25), Rgba([255, 0, 0, 255]));
        assert_eq!(*image.get_pixel(5, 5), Rgba([255, 255, 255, 255]));
    }
}
