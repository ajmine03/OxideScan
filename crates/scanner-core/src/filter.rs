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

/// Local shadow removal + background whitening (scanner "Magic Color").
/// Keeps fine text, thin diagram lines, and colored logos rich and readable
/// while turning shadowed/gray paper cleanly white.
fn magic_color(img: &RgbImage) -> RgbImage {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let radius = (w.max(h) / 22).clamp(16, 56);
    let (sat, stride, _) = build_integral_luma(img);
    let src = img.as_raw();
    let mut dst = vec![0u8; src.len()];
    let row_bytes = w * 3;

    dst.par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, out_row)| {
            let in_row = &src[y * row_bytes..(y + 1) * row_bytes];
            for x in 0..w {
                let idx = x * 3;
                let mean = box_mean(&sat, stride, w, h, x, y, radius).max(28.0);
                // Estimate local paper brightness slightly above the window mean so
                // dark text doesn't pull the denominator down and wash out thin ink.
                let paper_ref = (mean * 1.06).min(255.0);
                for c in 0..3 {
                    let ratio = (in_row[idx + c] as f32 / paper_ref).clamp(0.0, 1.2);
                    // Only pure bright paper becomes 255; ink strokes are darkened via gamma curve
                    let cleaned = if ratio >= 0.96 {
                        255.0
                    } else {
                        (ratio / 0.96).powf(2.1) * 255.0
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
