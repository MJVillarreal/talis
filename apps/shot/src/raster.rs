//! What was drawn, put on the picture itself: the capture is saved or copied with the marks in it. Plain pixels, no
//! system call, so the same drawing comes out anywhere. (On Windows Direct2D does it.)

use ab_glyph::{Font as _, FontRef, PxScale, ScaleFont as _};
use image::{Rgba, RgbaImage, imageops};

use crate::{
    marks::{Mark, Pick},
    model::{Point, Shape, Tool, arrow_head, stroke_width},
};

/// The font of the numbers: the one the programs of the suite use.
const FONT: &[u8] = include_bytes!("../../../shared/assets/fonts/Inter-Medium.ttf");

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

/// Draws `marks` on `image`. Their points are in the screen's own units; `origin` is where the image starts in them
/// and `scale` how many pixels of the image each unit is. What pixelates or blurs goes first: it changes the
/// capture, and what is drawn is over it.
pub fn paint(image: &mut RgbaImage, marks: &[Mark], origin: Point, scale: f32) {
    for mark in marks.iter().filter(|m| m.pick.is_effect()) {
        let Some((left, top, right, bottom)) = mark.corners() else { continue };
        let px = |v: i32, o: i32, max: u32| (((v - o) as f32 * scale).round().max(0.0) as u32).min(max);
        let (x0, y0) = (px(left, origin.x, image.width()), px(top, origin.y, image.height()));
        let (x1, y1) = (px(right, origin.x, image.width()), px(bottom, origin.y, image.height()));
        if x1 > x0 && y1 > y0 {
            let part = effect(&imageops::crop_imm(image, x0, y0, x1 - x0, y1 - y0).to_image(), mark.pick, mark.level() * scale);
            imageops::replace(image, &part, i64::from(x0), i64::from(y0));
        }
    }
    for mark in marks.iter().filter(|m| !m.pick.is_effect()) {
        match mark.pick {
            // A filled box is a solid block.
            Pick::Box if mark.fill => paint_one(image, &Shape { tool: Tool::Cover, ..mark.shape.clone() }, origin, scale),
            Pick::Ellipse => {
                if let Some((l, t, r, b)) = mark.corners() {
                    let (cx, cy) = (((l + r) as f32 / 2.0 - origin.x as f32 + 0.5) * scale, ((t + b) as f32 / 2.0 - origin.y as f32 + 0.5) * scale);
                    let (a, b) = ((r - l) as f32 / 2.0 * scale, (b - t) as f32 / 2.0 * scale);
                    ellipse(image, (cx, cy), (a, b), (stroke_width(Tool::Box, mark.shape.width) as f32 * scale).max(1.0), mark.fill, mark.shape.color);
                }
            }
            Pick::Number => number(image, mark, origin, scale),
            _ => paint_one(image, &mark.shape, origin, scale),
        }
    }
}

/// `picture` pixelated or blurred, as strong as `level` pixels.
pub fn effect(picture: &RgbaImage, pick: Pick, level: f32) -> RgbaImage {
    let mut out = picture.clone();
    let (w, h) = (out.width() as usize, out.height() as usize);
    match pick {
        Pick::Pixelate => {
            let block = (level.round() as usize).max(2);
            for y in (0..h).step_by(block) {
                for x in (0..w).step_by(block) {
                    let (xe, ye) = ((x + block).min(w), (y + block).min(h));
                    let mut sum = [0u64; 3];
                    for yy in y..ye {
                        for xx in x..xe {
                            let p = picture.get_pixel(xx as u32, yy as u32);
                            (0..3).for_each(|c| sum[c] += u64::from(p[c]));
                        }
                    }
                    let n = ((xe - x) * (ye - y)) as u64;
                    let mean = Rgba([(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, 255]);
                    for yy in y..ye {
                        for xx in x..xe {
                            out.put_pixel(xx as u32, yy as u32, mean);
                        }
                    }
                }
            }
        }
        _ => {
            // Three passes of a box blur in each direction come close enough to a Gaussian one.
            let radius = (level.round() as usize).max(1);
            let mut data: Vec<[f32; 3]> = picture.pixels().map(|p| [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]).collect();
            for _ in 0..3 {
                blur_pass(&mut data, w, h, radius, true);
                blur_pass(&mut data, w, h, radius, false);
            }
            for (pixel, value) in out.pixels_mut().zip(&data) {
                *pixel = Rgba([value[0].round() as u8, value[1].round() as u8, value[2].round() as u8, 255]);
            }
        }
    }
    out
}

/// One pass of a box blur along the rows or the columns; what is beyond the edge is the edge.
fn blur_pass(data: &mut [[f32; 3]], w: usize, h: usize, radius: usize, rows: bool) {
    let (lines, length) = if rows { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| if rows { line * w + i } else { i * w + line };
    let width = (2 * radius + 1) as f32;
    let mut copy = vec![[0.0f32; 3]; length];
    for line in 0..lines {
        for (i, slot) in copy.iter_mut().enumerate() {
            *slot = data[at(line, i)];
        }
        let edge = |i: isize| copy[i.clamp(0, length as isize - 1) as usize];
        let mut sum = [0.0f32; 3];
        for k in -(radius as isize)..=radius as isize {
            let v = edge(k);
            (0..3).for_each(|c| sum[c] += v[c]);
        }
        for i in 0..length {
            data[at(line, i)] = [sum[0] / width, sum[1] / width, sum[2] / width];
            let (out, into) = (edge(i as isize - radius as isize), edge(i as isize + radius as isize + 1));
            (0..3).for_each(|c| sum[c] += into[c] - out[c]);
        }
    }
}

fn blend(image: &mut RgbaImage, x: u32, y: u32, color: u32, covered: f32) {
    if covered > 0.0 && x < image.width() && y < image.height() {
        let pixel = image.get_pixel_mut(x, y);
        let (r, g, b) = ((color >> 16 & 0xff) as u8, (color >> 8 & 0xff) as u8, (color & 0xff) as u8);
        let mix = |old: u8, new: u8| (f32::from(old) * (1.0 - covered) + f32::from(new) * covered).round() as u8;
        *pixel = Rgba([mix(pixel[0], r), mix(pixel[1], g), mix(pixel[2], b), 255]);
    }
}

/// An ellipse around `center` with these half axes, filled or as a line of `width`.
fn ellipse(image: &mut RgbaImage, center: (f32, f32), axes: (f32, f32), width: f32, fill: bool, color: u32) {
    let (a, b) = (axes.0.max(0.5), axes.1.max(0.5));
    let reach = width + 2.0;
    let x0 = (center.0 - a - reach).floor().max(0.0) as u32;
    let y0 = (center.1 - b - reach).floor().max(0.0) as u32;
    let x1 = ((center.0 + a + reach).ceil().min(image.width() as f32)) as u32;
    let y1 = ((center.1 + b + reach).ceil().min(image.height() as f32)) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let (dx, dy) = (x as f32 + 0.5 - center.0, y as f32 + 0.5 - center.1);
            let (ux, uy) = (dx / a, dy / b);
            let f = ux * ux + uy * uy;
            let slope = 2.0 * ((ux / a).powi(2) + (uy / b).powi(2)).sqrt();
            // How far from the edge, outside positive: close to the real distance near the line.
            let distance = if slope < 1e-6 { -a.min(b) } else { (f - 1.0) / slope };
            let covered = if fill { (0.5 - distance).clamp(0.0, 1.0) } else { (width / 2.0 + 0.5 - distance.abs()).clamp(0.0, 1.0) };
            blend(image, x, y, color, covered);
        }
    }
}

/// A numbered circle: the circle and the number in its middle.
fn number(image: &mut RgbaImage, mark: &Mark, origin: Point, scale: f32) {
    let Some(at) = mark.shape.points.first() else { return };
    let center = (((at.x - origin.x) as f32 + 0.5) * scale, ((at.y - origin.y) as f32 + 0.5) * scale);
    let radius = mark.radius() * scale;
    ellipse(image, center, (radius, radius), (2.0 * scale).max(1.5), mark.fill, mark.shape.color);
    let Ok(font) = FontRef::try_from_slice(FONT) else { return };
    let text = mark.number.to_string();
    // Small enough for two digits to fit.
    let size = radius * if text.len() > 1 { 1.05 } else { 1.25 };
    let scaled = font.as_scaled(PxScale::from(size));
    let width: f32 = text.chars().map(|c| scaled.h_advance(font.glyph_id(c))).sum();
    // The digits stand on a line: half their height above it puts them in the middle.
    let baseline = center.1 + scaled.glyph_bounds(&font.glyph_id('8').with_scale(PxScale::from(size))).height() / 2.0;
    let mut x = center.0 - width / 2.0;
    for c in text.chars() {
        let glyph = font.glyph_id(c).with_scale_and_position(PxScale::from(size), ab_glyph::point(x, baseline));
        x += scaled.h_advance(glyph.id);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, covered| blend(image, (bounds.min.x as i32 + gx as i32).max(0) as u32, (bounds.min.y as i32 + gy as i32).max(0) as u32, mark.number_color(), covered));
        }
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

    /// A mark between two points, in red with a thickness of 4.
    fn mark(pick: Pick, from: Point, to: Point, fill: bool) -> Mark {
        let mut mark = Mark::new(pick, 0xff0000, 4, from, fill, 1, None);
        mark.extend(to, false);
        mark
    }

    fn blank() -> RgbaImage {
        RgbaImage::from_pixel(40, 40, Rgba([255, 255, 255, 255]))
    }

    const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
    const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);

    #[test]
    fn a_line_colors_its_path_and_not_what_is_far() {
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Line, point(5, 20), point(35, 20), false)], point(0, 0), 1.0);
        assert_eq!(*image.get_pixel(20, 20), RED);
        assert_eq!(*image.get_pixel(20, 5), WHITE);
    }

    #[test]
    fn a_filled_box_hides_everything_under_it_and_an_empty_one_does_not() {
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Box, point(10, 10), point(30, 30), true)], point(0, 0), 1.0);
        assert_eq!(*image.get_pixel(15, 15), RED);
        assert_eq!(*image.get_pixel(35, 35), WHITE);
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Box, point(5, 5), point(35, 35), false)], point(0, 0), 1.0);
        assert_eq!(*image.get_pixel(20, 5), RED);
        assert_eq!(*image.get_pixel(20, 20), WHITE);
    }

    #[test]
    fn a_marker_lets_what_is_under_it_show() {
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Marker, point(5, 20), point(35, 20), false)], point(0, 0), 1.0);
        let inked = image.get_pixel(20, 20);
        assert!(inked[0] == 255 && inked[1] > 100 && inked[1] < 200, "{inked:?}");
    }

    #[test]
    fn an_arrow_has_a_head() {
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Arrow, point(5, 20), point(35, 20), false)], point(0, 0), 1.0);
        // Where the head is wider than the line.
        assert_eq!(*image.get_pixel(20, 14), RED);
        assert_eq!(*image.get_pixel(8, 12), WHITE);
    }

    #[test]
    fn an_ellipse_is_hollow_or_filled() {
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Ellipse, point(4, 10), point(36, 30), false)], point(0, 0), 1.0);
        // The ring is on the left and right ends, and the middle is empty.
        assert_eq!(*image.get_pixel(4, 20), RED);
        assert_eq!(*image.get_pixel(20, 20), WHITE);
        // The corner of its box is outside it.
        assert_eq!(*image.get_pixel(5, 11), WHITE);
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Ellipse, point(4, 10), point(36, 30), true)], point(0, 0), 1.0);
        assert_eq!(*image.get_pixel(20, 20), RED);
        assert_eq!(*image.get_pixel(5, 11), WHITE);
    }

    #[test]
    fn a_numbered_circle_has_its_number_in_a_color_of_its_own() {
        let circle = |fill: bool, ink: Option<u32>| {
            let mut image = blank();
            let mark = Mark::new(Pick::Number, 0xff0000, 3, point(20, 20), fill, 8, ink);
            paint(&mut image, &[mark], point(0, 0), 1.0);
            image
        };
        let filled = circle(true, None);
        // Red around, and white strokes of the number inside.
        assert_eq!(*filled.get_pixel(20 - 11, 20), RED);
        let inside = (14..27).flat_map(|x| (14..27).map(move |y| (x, y))).filter(|&(x, y)| *filled.get_pixel(x, y) != RED).count();
        assert!(inside > 15, "{inside}");
        // On an empty circle the middle is not painted but the number is, in the color of the ring.
        let hollow = circle(false, None);
        assert_eq!(*hollow.get_pixel(5, 5), WHITE);
        let painted = (14..27).flat_map(|x| (14..27).map(move |y| (x, y))).filter(|&(x, y)| *hollow.get_pixel(x, y) != WHITE).count();
        assert!(painted > 15, "{painted}");
        // A black number on a filled circle.
        let black = circle(true, Some(0x000000));
        assert!((14..27).flat_map(|x| (14..27).map(move |y| (x, y))).any(|(x, y)| black.get_pixel(x, y)[0] < 60));
    }

    #[test]
    fn pixelating_makes_squares_and_blurring_softens_without_leaving_the_area() {
        let striped = || RgbaImage::from_fn(40, 40, |x, _| if x % 2 == 0 { Rgba([0, 0, 0, 255]) } else { Rgba([255, 255, 255, 255]) });
        let mut image = striped();
        paint(&mut image, &[mark(Pick::Pixelate, point(8, 8), point(32, 32), false)], point(0, 0), 1.0);
        // The stripes inside became one color per square; outside they stay.
        assert_eq!(*image.get_pixel(12, 12), *image.get_pixel(13, 12));
        assert_ne!(*striped().get_pixel(12, 12), *striped().get_pixel(13, 12));
        assert_eq!(*image.get_pixel(2, 2), *striped().get_pixel(2, 2));
        let mut image = striped();
        paint(&mut image, &[mark(Pick::Blur, point(8, 8), point(32, 32), false)], point(0, 0), 1.0);
        let middle = image.get_pixel(20, 20)[0];
        assert!(middle > 80 && middle < 180, "{middle}");
        assert_eq!(*image.get_pixel(2, 2), *striped().get_pixel(2, 2));
    }

    #[test]
    fn the_origin_and_the_scale_move_the_drawing() {
        let mut image = blank();
        paint(&mut image, &[mark(Pick::Box, point(110, 110), point(115, 115), true)], point(100, 100), 2.0);
        assert_eq!(*image.get_pixel(25, 25), RED);
        assert_eq!(*image.get_pixel(5, 5), WHITE);
    }
}
