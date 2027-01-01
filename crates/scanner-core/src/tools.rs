use image::{imageops, Rgb, RgbImage};
use rayon::prelude::*;

/// Rectangular region in image pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    fn clamp_to(&self, img_w: u32, img_h: u32) -> (u32, u32, u32, u32) {
        let x0 = self.x.min(img_w);
        let y0 = self.y.min(img_h);
        let x1 = x0.saturating_add(self.w).min(img_w);
        let y1 = y0.saturating_add(self.h).min(img_h);
        (x0, y0, x1, y1)
    }
}

/// Rotates an image clockwise by 90, 180, or 270 degrees.
pub fn rotate(img: &RgbImage, degrees: u32) -> RgbImage {
    match degrees % 360 {
        90 => imageops::rotate90(img),
        180 => imageops::rotate180(img),
        270 => imageops::rotate270(img),
        _ => img.clone(),
    }
}

/// Fast unsharp-mask sharpening ("HD Enhance") to crisp up text edges.
pub fn sharpen_hd(img: &RgbImage, amount: f32) -> RgbImage {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 3 || h < 3 {
        return img.clone();
    }
    let src = img.as_raw();
    let mut dst = src.clone();
    let stride = w * 3;
    let a = amount.clamp(0.0, 3.0);

    dst.par_chunks_mut(stride)
        .enumerate()
        .for_each(|(y, out_row)| {
            if y == 0 || y + 1 >= h {
                return;
            }
            for x in 1..(w - 1) {
                let idx = x * 3;
                for c in 0..3 {
                    let center = src[y * stride + idx + c] as f32;
                    let up = src[(y - 1) * stride + idx + c] as f32;
                    let down = src[(y + 1) * stride + idx + c] as f32;
                    let left = src[y * stride + idx - 3 + c] as f32;
                    let right = src[y * stride + idx + 3 + c] as f32;
                    let blur = (up + down + left + right) * 0.25;
                    let sharp = center + a * (center - blur);
                    out_row[idx + c] = sharp.round().clamp(0.0, 255.0) as u8;
                }
            }
        });

    RgbImage::from_raw(img.width(), img.height(), dst).expect("valid dimensions")
}

/// Permanently burns a solid blackout redaction box into the pixel buffer.
pub fn redact_rect(img: &mut RgbImage, rect: Rect, color: [u8; 3]) {
    let (x0, y0, x1, y1) = rect.clamp_to(img.width(), img.height());
    let px = Rgb(color);
    for y in y0..y1 {
        for x in x0..x1 {
            img.put_pixel(x, y, px);
        }
    }
}

/// Permanently applies a pixel-level mosaic/pixelation blur to a region.
pub fn mosaic_rect(img: &mut RgbImage, rect: Rect, block_size: u32) {
    let (x0, y0, x1, y1) = rect.clamp_to(img.width(), img.height());
    let bs = block_size.max(2);

    let mut by = y0;
    while by < y1 {
        let bh_end = (by + bs).min(y1);
        let mut bx = x0;
        while bx < x1 {
            let bw_end = (bx + bs).min(x1);
            let mut sum = [0u64; 3];
            let mut count = 0u64;
            for y in by..bh_end {
                for x in bx..bw_end {
                    let p = img.get_pixel(x, y).0;
                    sum[0] += p[0] as u64;
                    sum[1] += p[1] as u64;
                    sum[2] += p[2] as u64;
                    count += 1;
                }
            }
            if count > 0 {
                let avg = Rgb([
                    (sum[0] / count) as u8,
                    (sum[1] / count) as u8,
                    (sum[2] / count) as u8,
                ]);
                for y in by..bh_end {
                    for x in bx..bw_end {
                        img.put_pixel(x, y, avg);
                    }
                }
            }
            bx = bw_end;
        }
        by = bh_end;
    }
}

/// Scales `img` to fit within `(max_w, max_h)` preserving aspect ratio.
fn fit_inside(img: &RgbImage, max_w: u32, max_h: u32) -> RgbImage {
    let iw = img.width().max(1) as f32;
    let ih = img.height().max(1) as f32;
    let scale = (max_w as f32 / iw).min(max_h as f32 / ih);
    let nw = (iw * scale).round().max(1.0) as u32;
    let nh = (ih * scale).round().max(1.0) as u32;
    imageops::resize(img, nw, nh, imageops::FilterType::Triangle)
}

/// Places front and back ID card scans centered on a clean A4-proportioned white canvas.
pub fn compose_id_card_a4(front: &RgbImage, back: &RgbImage, canvas_w: u32) -> RgbImage {
    let cw = canvas_w.max(600);
    let ch = ((cw as f32) * 1.4142).round() as u32; // A4 ratio
    let mut canvas = RgbImage::from_pixel(cw, ch, Rgb([255, 255, 255]));

    let card_max_w = ((cw as f32) * 0.62).round() as u32;
    let card_max_h = ((ch as f32) * 0.30).round() as u32;

    let f_img = fit_inside(front, card_max_w, card_max_h);
    let b_img = fit_inside(back, card_max_w, card_max_h);

    let fx = ((cw - f_img.width()) / 2) as i64;
    let fy = ((ch / 2).saturating_sub(f_img.height() + ch / 18)) as i64;
    let bx = ((cw - b_img.width()) / 2) as i64;
    let by = ((ch / 2) + ch / 18) as i64;

    imageops::overlay(&mut canvas, &f_img, fx, fy);
    imageops::overlay(&mut canvas, &b_img, bx, by);
    canvas
}

/// Arranges multiple page images into a clean white-background grid collage.
pub fn compose_collage(images: &[RgbImage], cols: u32, cell_w: u32, gap: u32) -> RgbImage {
    if images.is_empty() {
        return RgbImage::from_pixel(600, 600, Rgb([255, 255, 255]));
    }
    let cols = cols.max(1).min(images.len() as u32);
    let rows = (images.len() as u32).div_ceil(cols);
    let cell_w = cell_w.max(64);
    let cell_h = ((cell_w as f32) * 1.35).round() as u32;

    let total_w = cols * cell_w + (cols + 1) * gap;
    let total_h = rows * cell_h + (rows + 1) * gap;
    let mut canvas = RgbImage::from_pixel(total_w, total_h, Rgb([255, 255, 255]));

    for (idx, img) in images.iter().enumerate() {
        let r = (idx as u32) / cols;
        let c = (idx as u32) % cols;
        let fitted = fit_inside(img, cell_w, cell_h);
        let x = gap + c * (cell_w + gap) + (cell_w - fitted.width()) / 2;
        let y = gap + r * (cell_h + gap) + (cell_h - fitted.height()) / 2;
        imageops::overlay(&mut canvas, &fitted, x as i64, y as i64);
    }

    canvas
}

/// Alpha-blends a signature/stamp RGBA overlay onto `base` at `(x, y)`.
pub fn stamp_overlay(base: &mut RgbImage, overlay: &image::RgbaImage, x: i64, y: i64, opacity: f32) {
    let op = opacity.clamp(0.0, 1.0);
    let bw = base.width() as i64;
    let bh = base.height() as i64;

    for oy in 0..overlay.height() {
        let ty = y + oy as i64;
        if ty < 0 || ty >= bh {
            continue;
        }
        for ox in 0..overlay.width() {
            let tx = x + ox as i64;
            if tx < 0 || tx >= bw {
                continue;
            }
            let src = overlay.get_pixel(ox, oy).0;
            let alpha = (src[3] as f32 / 255.0) * op;
            if alpha <= 0.001 {
                continue;
            }
            let dst = base.get_pixel(tx as u32, ty as u32).0;
            let inv = 1.0 - alpha;
            base.put_pixel(
                tx as u32,
                ty as u32,
                Rgb([
                    (src[0] as f32 * alpha + dst[0] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                    (src[1] as f32 * alpha + dst[1] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                    (src[2] as f32 * alpha + dst[2] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }
}
