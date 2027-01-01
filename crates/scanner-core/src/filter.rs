use image::RgbImage;
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterMode {
    Original,
    Grayscale,
    /// Adaptive threshold (Bradley-Roth integral image) — crisp document B&W.
    #[default]
    BlackWhite,
    /// Local illumination normalization + contrast lift (shadow removal).
    MagicColor,
    /// Mild brightness & contrast lift without hard thresholding.
    Lighten,
}

pub fn apply_filter(img: &RgbImage, mode: FilterMode) -> RgbImage {
    match mode {
        FilterMode::Original => img.clone(),
        FilterMode::Grayscale => to_grayscale_rgb(img),
        FilterMode::BlackWhite => adaptive_bw(img, 0.14),
        FilterMode::MagicColor => magic_color(img),
        FilterMode::Lighten => lighten(img),
    }
}

fn to_grayscale_rgb(img: &RgbImage) -> RgbImage {
    let w = img.width();
    let h = img.height();
    let src = img.as_raw();
    let mut dst = vec![0u8; src.len()];

    dst.par_chunks_mut(3)
        .zip(src.par_chunks(3))
        .for_each(|(out, px)| {
            let l = ((px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000) as u8;
            out[0] = l;
            out[1] = l;
            out[2] = l;
        });

    RgbImage::from_raw(w, h, dst).expect("valid dimensions")
}

/// Computes summed-area table (integral image) of grayscale luminance.
fn build_integral_luma(img: &RgbImage) -> (Vec<u64>, usize, usize) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let stride = w + 1;
    let mut sat = vec![0u64; stride * (h + 1)];
    let raw = img.as_raw();

    for y in 0..h {
        let mut row_sum = 0u64;
        let sat_row = (y + 1) * stride;
        let prev_sat_row = y * stride;
        let img_row = y * w * 3;
        for x in 0..w {
            let idx = img_row + x * 3;
            let l = ((raw[idx] as u32 * 299 + raw[idx + 1] as u32 * 587 + raw[idx + 2] as u32 * 114) / 1000) as u64;
            row_sum += l;
            sat[sat_row + x + 1] = sat[prev_sat_row + x + 1] + row_sum;
        }
    }
    (sat, stride, w)
}

#[inline]
fn box_mean(sat: &[u64], stride: usize, w: usize, h: usize, x: usize, y: usize, radius: usize) -> f32 {
    let x0 = x.saturating_sub(radius);
    let y0 = y.saturating_sub(radius);
    let x1 = (x + radius).min(w - 1);
    let y1 = (y + radius).min(h - 1);

    let sum = sat[(y1 + 1) * stride + (x1 + 1)]
        + sat[y0 * stride + x0]
        - sat[(y1 + 1) * stride + x0]
        - sat[y0 * stride + (x1 + 1)];
    let count = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
    sum as f32 / count
}

/// Fast O(W*H) adaptive document binarization using integral images.
fn adaptive_bw(img: &RgbImage, sensitivity: f32) -> RgbImage {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let radius = (w.max(h) / 20).clamp(15, 48);
    let (sat, stride, _) = build_integral_luma(img);
    let src = img.as_raw();
    let mut dst = vec![0u8; src.len()];
    let row_bytes = w * 3;
    let thresh_scale = 1.0 - sensitivity;

    dst.par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, out_row)| {
            let in_row = &src[y * row_bytes..(y + 1) * row_bytes];
            for x in 0..w {
                let idx = x * 3;
                let l = (in_row[idx] as u32 * 299
                    + in_row[idx + 1] as u32 * 587
                    + in_row[idx + 2] as u32 * 114) as f32
                    / 1000.0;
                let mean = box_mean(&sat, stride, w, h, x, y, radius);
                let v = if l < mean * thresh_scale { 0u8 } else { 255u8 };
                out_row[idx] = v;
                out_row[idx + 1] = v;
                out_row[idx + 2] = v;
            }
        });

    RgbImage::from_raw(img.width(), img.height(), dst).expect("valid dimensions")
}

/// Computes per-channel (R, G, B) summed-area tables (integral images).
fn build_integral_rgb(img: &RgbImage) -> ([Vec<u64>; 3], usize, usize) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let stride = w + 1;
    let mut sat = [
        vec![0u64; stride * (h + 1)],
        vec![0u64; stride * (h + 1)],
        vec![0u64; stride * (h + 1)],
    ];
    let raw = img.as_raw();

    for y in 0..h {
        let mut row_sum = [0u64; 3];
        let sat_row = (y + 1) * stride;
        let prev_sat_row = y * stride;
        let img_row = y * w * 3;
        for x in 0..w {
            let idx = img_row + x * 3;
            for c in 0..3 {
                row_sum[c] += raw[idx + c] as u64;
                sat[c][sat_row + x + 1] = sat[c][prev_sat_row + x + 1] + row_sum[c];
            }
        }
    }
    (sat, stride, w)
}

/// Per-channel (R, G, B) illumination flattening + auto white-balance ("Magic Color").
/// Removes warm/yellow indoor color casts and uneven shadows while keeping black ink
/// deep/crisp and preserving colored logos and stamps.
fn magic_color(img: &RgbImage) -> RgbImage {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let radius = (w.max(h) / 18).clamp(20, 64);
    let (sat_rgb, stride, _) = build_integral_rgb(img);
    let src = img.as_raw();
    let mut dst = vec![0u8; src.len()];
    let row_bytes = w * 3;

    dst.par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, out_row)| {
            let in_row = &src[y * row_bytes..(y + 1) * row_bytes];
            for x in 0..w {
                let idx = x * 3;
                // Estimate local paper background color independently per RGB channel.
                // Scaling slightly upward (+7%) keeps dark ink from pulling paper_ref down.
                let mut r_bg = (box_mean(&sat_rgb[0], stride, w, h, x, y, radius) * 1.07).clamp(32.0, 255.0);
                let mut g_bg = (box_mean(&sat_rgb[1], stride, w, h, x, y, radius) * 1.07).clamp(32.0, 255.0);
                let mut b_bg = (box_mean(&sat_rgb[2], stride, w, h, x, y, radius) * 1.07).clamp(32.0, 255.0);

                // Avoid over-correcting very vivid colored regions (like blue banners or red LEDs)
                let avg_bg = (r_bg + g_bg + b_bg) / 3.0;
                r_bg = r_bg * 0.72 + avg_bg * 0.28;
                g_bg = g_bg * 0.72 + avg_bg * 0.28;
                b_bg = b_bg * 0.72 + avg_bg * 0.28;
                let bgs = [r_bg, g_bg, b_bg];

                for c in 0..3 {
                    let ratio = (in_row[idx + c] as f32 / bgs[c]).clamp(0.0, 1.25);
                    // Clean white paper snap + deeper black-point tone curve for crisp ink
                    let cleaned = if ratio >= 0.94 {
                        255.0
                    } else {
                        let norm = (ratio / 0.94).clamp(0.0, 1.0);
                        // Gentle black-point crush + gamma 2.25 for deep rich text
                        let bp = ((norm - 0.14) / 0.86).clamp(0.0, 1.0);
                        bp.powf(2.25) * 255.0
                    };
                    out_row[idx + c] = cleaned.round().clamp(0.0, 255.0) as u8;
                }
            }
        });

    RgbImage::from_raw(img.width(), img.height(), dst).expect("valid dimensions")
}

fn lighten(img: &RgbImage) -> RgbImage {
    let src = img.as_raw();
    let mut dst = vec![0u8; src.len()];

    dst.par_chunks_mut(3)
        .zip(src.par_chunks(3))
        .for_each(|(out, px)| {
            for c in 0..3 {
                let n = (px[c] as f32 / 255.0).powf(0.82) * 255.0;
                let stretched = (n - 128.0) * 1.10 + 136.0;
                out[c] = stretched.round().clamp(0.0, 255.0) as u8;
            }
        });

    RgbImage::from_raw(img.width(), img.height(), dst).expect("valid dimensions")
}
