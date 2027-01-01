use image::{Rgb, RgbImage};
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn dist(self, other: Self) -> f32 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }
}

/// Ordered quadrilateral corners: top-left, top-right, bottom-right, bottom-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub tl: Point,
    pub tr: Point,
    pub br: Point,
    pub bl: Point,
}

impl Quad {
    pub fn full_image(w: u32, h: u32) -> Self {
        let max_x = w.saturating_sub(1) as f32;
        let max_y = h.saturating_sub(1) as f32;
        Self {
            tl: Point::new(0.0, 0.0),
            tr: Point::new(max_x, 0.0),
            br: Point::new(max_x, max_y),
            bl: Point::new(0.0, max_y),
        }
    }

    /// Orders 4 arbitrary points into (tl, tr, br, bl).
    pub fn from_points(pts: [Point; 4]) -> Self {
        let mut tl = pts[0];
        let mut br = pts[0];
        let mut tr = pts[0];
        let mut bl = pts[0];

        let mut min_sum = f32::MAX;
        let mut max_sum = f32::MIN;
        let mut min_diff = f32::MAX;
        let mut max_diff = f32::MIN;

        for p in pts {
            let sum = p.x + p.y;
            let diff = p.y - p.x;
            if sum < min_sum {
                min_sum = sum;
                tl = p;
            }
            if sum > max_sum {
                max_sum = sum;
                br = p;
            }
            if diff < min_diff {
                min_diff = diff;
                tr = p;
            }
            if diff > max_diff {
                max_diff = diff;
                bl = p;
            }
        }
        Self { tl, tr, br, bl }
    }

    pub fn area(&self) -> f32 {
        let pts = [self.tl, self.tr, self.br, self.bl];
        let mut sum = 0.0;
        for i in 0..4 {
            let a = pts[i];
            let b = pts[(i + 1) % 4];
            sum += a.x * b.y - b.x * a.y;
        }
        sum.abs() * 0.5
    }

    pub fn scale(&self, sx: f32, sy: f32) -> Self {
        Self {
            tl: Point::new(self.tl.x * sx, self.tl.y * sy),
            tr: Point::new(self.tr.x * sx, self.tr.y * sy),
            br: Point::new(self.br.x * sx, self.br.y * sy),
            bl: Point::new(self.bl.x * sx, self.bl.y * sy),
        }
    }

    pub fn target_size(&self) -> (u32, u32) {
        let top = self.tl.dist(self.tr);
        let bottom = self.bl.dist(self.br);
        let left = self.tl.dist(self.bl);
        let right = self.tr.dist(self.br);
        let w = top.max(bottom).round().max(1.0) as u32;
        let h = left.max(right).round().max(1.0) as u32;
        (w, h)
    }
}

/// Solves an 8x8 linear system Ax = b via Gaussian elimination with partial pivoting.
fn solve_8x8(mut a: [[f64; 8]; 8], mut b: [f64; 8]) -> Option<[f64; 8]> {
    for col in 0..8 {
        let mut pivot_row = col;
        let mut max_val = a[col][col].abs();
        for row in (col + 1)..8 {
            let v = a[row][col].abs();
            if v > max_val {
                max_val = v;
                pivot_row = row;
            }
        }
        if max_val < 1e-12 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }
        let pivot = a[col][col];
        for row in (col + 1)..8 {
            let factor = a[row][col] / pivot;
            for k in col..8 {
                a[row][k] -= factor * a[col][k];
            }
            b[row] -= factor * b[col];
        }
    }

    let mut x = [0.0f64; 8];
    for row in (0..8).rev() {
        let mut sum = b[row];
        for k in (row + 1)..8 {
            sum -= a[row][k] * x[k];
        }
        x[row] = sum / a[row][row];
    }
    Some(x)
}

/// Computes inverse homography mapping destination rectangle (0..w, 0..h) -> source quad.
fn compute_homography(dst: [Point; 4], src: [Point; 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0f64; 8]; 8];
    let mut b = [0.0f64; 8];

    for i in 0..4 {
        let x = dst[i].x as f64;
        let y = dst[i].y as f64;
        let u = src[i].x as f64;
        let v = src[i].y as f64;

        let r0 = i * 2;
        a[r0] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y];
        b[r0] = u;

        let r1 = i * 2 + 1;
        a[r1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y];
        b[r1] = v;
    }

    let h = solve_8x8(a, b)?;
    Some([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0])
}

#[inline]
fn sample_bilinear(img: &RgbImage, x: f64, y: f64) -> [u8; 3] {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let x = x.clamp(0.0, (w - 1) as f64);
    let y = y.clamp(0.0, (h - 1) as f64);

    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min((w - 1) as u32);
    let y1 = (y0 + 1).min((h - 1) as u32);

    let fx = x - x0 as f64;
    let fy = y - y0 as f64;

    let p00 = img.get_pixel(x0, y0).0;
    let p10 = img.get_pixel(x1, y0).0;
    let p01 = img.get_pixel(x0, y1).0;
    let p11 = img.get_pixel(x1, y1).0;

    let mut out = [0u8; 3];
    for c in 0..3 {
        let top = p00[c] as f64 * (1.0 - fx) + p10[c] as f64 * fx;
        let bot = p01[c] as f64 * (1.0 - fx) + p11[c] as f64 * fx;
        let val = top * (1.0 - fy) + bot * fy;
        out[c] = val.round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Applies perspective warp from `quad` in `src` to a rectified rectangle.
pub fn perspective_warp(src: &RgbImage, quad: &Quad) -> RgbImage {
    let (dst_w, dst_h) = quad.target_size();
    let dst_rect = [
        Point::new(0.0, 0.0),
        Point::new((dst_w - 1) as f32, 0.0),
        Point::new((dst_w - 1) as f32, (dst_h - 1) as f32),
        Point::new(0.0, (dst_h - 1) as f32),
    ];
    let src_pts = [quad.tl, quad.tr, quad.br, quad.bl];

    let Some(h) = compute_homography(dst_rect, src_pts) else {
        return src.clone();
    };

    let mut buf = vec![0u8; (dst_w as usize) * (dst_h as usize) * 3];
    let row_stride = (dst_w as usize) * 3;

    buf.par_chunks_mut(row_stride)
        .enumerate()
        .for_each(|(y, row)| {
            let yf = y as f64;
            for x in 0..dst_w {
                let xf = x as f64;
                let denom = h[6] * xf + h[7] * yf + h[8];
                if denom.abs() < 1e-8 {
                    continue;
                }
                let u = (h[0] * xf + h[1] * yf + h[2]) / denom;
                let v = (h[3] * xf + h[4] * yf + h[5]) / denom;
                let px = sample_bilinear(src, u, v);
                let idx = (x as usize) * 3;
                row[idx] = px[0];
                row[idx + 1] = px[1];
                row[idx + 2] = px[2];
            }
        });

    let mut out = RgbImage::from_raw(dst_w, dst_h, buf).expect("buffer size matches dimensions");
    // Ensure clean write for edge case where image is 1x1
    if dst_w == 1 && dst_h == 1 {
        let p = sample_bilinear(src, quad.tl.x as f64, quad.tl.y as f64);
        out.put_pixel(0, 0, Rgb(p));
    }
    out
}
