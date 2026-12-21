//! What pixelating and blurring do to a picture. No Windows and no window system here.

use image::{Rgba, RgbaImage};

/// `picture` pixelated or blurred, as strong as `level` pixels.
pub fn effect(picture: &RgbaImage, pixelate: bool, level: f32) -> RgbaImage {
    let mut out = picture.clone();
    let (w, h) = (out.width() as usize, out.height() as usize);
    match pixelate {
        true => {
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
        false => {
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
