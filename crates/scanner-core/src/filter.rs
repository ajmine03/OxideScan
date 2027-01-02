use image::{imageops::FilterType, RgbImage};
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterMode {
    Original,
    Grayscale,
    /// Adaptive threshold (Bradley-Roth integral image) — crisp document B&W.
    BlackWhite,
    /// Soft illumination normalization — removes uneven shadows while keeping
    /// faint pencil, small handwriting, and colored ink readable.
    MagicColor,
    /// Mild brightness & contrast lift without hard thresholding.
    Lighten,
    /// Automatically detects document vs. ordinary photo:
    /// ordinary photos stay Original; documents receive soft MagicColor enhancement.
    #[default]
    Auto,
}

pub fn apply_filter(img: &RgbImage, mode: FilterMode) -> RgbImage {
    match mode {
        FilterMode::Original => img.clone(),
        FilterMode::Grayscale => to_grayscale_rgb(img),
        FilterMode::BlackWhite => adaptive_bw(img, 0.14),
        FilterMode::MagicColor => magic_color(img),
        FilterMode::Lighten => lighten(img),
        FilterMode::Auto => {
            if looks_like_document(img) {
                magic_color(img)
            } else {
                img.clone()
            }
        }
    }
}

/// Estimates whether an image is a document (paper/receipt/notes/form) or an
/// ordinary photo using color and luminance statistics on a small thumbnail.
/// Independent of DocAligner so receipts/tests that ML rejects can still enhance.
pub fn looks_like_document(img: &RgbImage) -> bool {
    let w = img.width();
    let h = img.height();
    if w < 16 || h < 16 {
        return false;
    }
    let scale = (256.0 / w.max(h) as f32).min(1.0);
    let sw = ((w as f32 * scale).round() as u32).max(16);
    let sh = ((h as f32 * scale).round() as u32).max(16);
    let small = image::imageops::resize(img, sw, sh, FilterType::Triangle);
    let raw = small.as_raw();
    let total = (sw * sh) as f32;

    let mut hist = [0u32; 256];
    let mut neutral = 0u32;
    let mut neutral_bright = 0u32;
    let mut vivid = 0u32;

    for px in raw.chunks_exact(3) {
        let r = px[0];
        let g = px[1];
        let b = px[2];
        let l = ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as usize;
        let c = r.max(g).max(b) - r.min(g).min(b);
        hist[l.min(255)] += 1;
        if c <= 34 {
            neutral += 1;
            if l >= 95 {
                neutral_bright += 1;
            }
        }
        if c >= 65 {
            vivid += 1;
        }
    }

    let percentile = |pct: u32| -> u8 {
        let target = ((total as u64) * pct as u64) / 100;
        let mut cum = 0u64;
        for (val, &cnt) in hist.iter().enumerate() {
            cum += cnt as u64;
            if cum >= target {
                return val as u8;
            }
        }
        255
    };

    let p10 = percentile(10) as i32;
    let p80 = percentile(80) as i32;
    let p85 = percentile(85) as i32;

    let mut near_paper = 0u32;
    let lo = (p80 - 35).max(0) as usize;
    let hi = (p80 + 35).min(255) as usize;
    for &cnt in &hist[lo..=hi] {
        near_paper += cnt;
    }

    let neutral_frac = neutral as f32 / total;
    let neutral_bright_frac = neutral_bright as f32 / total;
    let vivid_frac = vivid as f32 / total;
    let paper_mode_frac = near_paper as f32 / total;
    let dynamic_range = p80 - p10;

    neutral_frac >= 0.72
        && neutral_bright_frac >= 0.62
        && vivid_frac <= 0.08
        && p85 >= 115
        && paper_mode_frac >= 0.42
        && dynamic_range >= 40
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

/// Computes a smooth RGB background illumination field on a downscaled copy.
/// Using a radius proportional to image dimensions (~10% of the long side)
/// avoids halos on 3000 px+ camera originals while staying fast.
fn estimate_background_rgb(img: &RgbImage) -> (Vec<f32>, usize, usize) {
    let orig_w = img.width();
    let orig_h = img.height();
    let scale = (256.0 / orig_w.max(orig_h) as f32).min(1.0);
    let bw = ((orig_w as f32 * scale).round() as usize).max(16);
    let bh = ((orig_h as f32 * scale).round() as usize).max(16);
    let small = image::imageops::resize(img, bw as u32, bh as u32, FilterType::Triangle);

    let radius = (bw.max(bh) / 10).clamp(12, 32);
    let raw = small.as_raw();
    let mut cur = vec![0f32; bw * bh * 3];
    for (i, &v) in raw.iter().enumerate() {
        cur[i] = v as f32;
    }

    // Two separable box-blur passes approximate a wide, smooth Gaussian surface.
    let mut tmp = vec![0f32; bw * bh * 3];
    for _pass in 0..2 {
        // Horizontal pass
        for y in 0..bh {
            let row = y * bw * 3;
            let mut sum = [0f32; 3];
            let r_init = radius.min(bw - 1);
            for x in 0..=r_init {
                for c in 0..3 {
                    sum[c] += cur[row + x * 3 + c];
                }
            }
            for x in 0..bw {
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(bw - 1);
                let count = (x1 - x0 + 1) as f32;
                for c in 0..3 {
                    tmp[row + x * 3 + c] = sum[c] / count;
                }
                if x >= radius {
                    for c in 0..3 {
                        sum[c] -= cur[row + (x - radius) * 3 + c];
                    }
                }
                let next_x = x + radius + 1;
                if next_x < bw {
                    for c in 0..3 {
                        sum[c] += cur[row + next_x * 3 + c];
                    }
                }
            }
        }
        // Vertical pass
        for x in 0..bw {
            let mut sum = [0f32; 3];
            let r_init = radius.min(bh - 1);
            for y in 0..=r_init {
                let idx = (y * bw + x) * 3;
                for c in 0..3 {
                    sum[c] += tmp[idx + c];
                }
            }
            for y in 0..bh {
                let y0 = y.saturating_sub(radius);
                let y1 = (y + radius).min(bh - 1);
                let count = (y1 - y0 + 1) as f32;
                let out_idx = (y * bw + x) * 3;
                for c in 0..3 {
                    cur[out_idx + c] = sum[c] / count;
                }
                if y >= radius {
                    let rem_idx = ((y - radius) * bw + x) * 3;
                    for c in 0..3 {
                        sum[c] -= tmp[rem_idx + c];
                    }
                }
                let next_y = y + radius + 1;
                if next_y < bh {
                    let add_idx = (next_y * bw + x) * 3;
                    for c in 0..3 {
                        sum[c] += tmp[add_idx + c];
                    }
                }
            }
        }
    }

    (cur, bw, bh)
}

#[inline]
fn sample_bg_bilinear(bg: &[f32], bw: usize, bh: usize, u: f32, v: f32) -> [f32; 3] {
    let x = u.clamp(0.0, (bw - 1) as f32);
    let y = v.clamp(0.0, (bh - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(bw - 1);
    let y1 = (y0 + 1).min(bh - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let i00 = (y0 * bw + x0) * 3;
    let i10 = (y0 * bw + x1) * 3;
    let i01 = (y1 * bw + x0) * 3;
    let i11 = (y1 * bw + x1) * 3;

    let mut out = [0f32; 3];
    for c in 0..3 {
        let top = bg[i00 + c] * (1.0 - fx) + bg[i10 + c] * fx;
        let bot = bg[i01 + c] * (1.0 - fx) + bg[i11 + c] * fx;
        out[c] = top * (1.0 - fy) + bot * fy;
    }
    out
}

/// Soft illumination normalization ("Magic Color"):
/// - Estimates background on a downscaled copy with a radius proportional to image size.
/// - Divides out uneven lighting gently without blowing highlights or crushing shadows.
/// - Uses a mild gamma (1.18) with NO hard white snap and NO black-point crush so faint
///   pencil and fine handwriting remain readable.
/// - Applies a gentle unsharp pass for subtle crispness without noise blow-up.
fn magic_color(img: &RgbImage) -> RgbImage {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let (bg, bw, bh) = estimate_background_rgb(img);
    let sx = if w > 1 { (bw - 1) as f32 / (w - 1) as f32 } else { 0.0 };
    let sy = if h > 1 { (bh - 1) as f32 / (h - 1) as f32 } else { 0.0 };

    let src = img.as_raw();
    let mut dst = vec![0u8; src.len()];
    let row_bytes = w * 3;

    dst.par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, out_row)| {
            let in_row = &src[y * row_bytes..(y + 1) * row_bytes];
            let v = y as f32 * sy;
            for x in 0..w {
                let idx = x * 3;
                let u = x as f32 * sx;
                let raw_bg = sample_bg_bilinear(&bg, bw, bh, u, v);
                // Blend per-channel background slightly toward its mean so colored
                // stamps, logos, and banners keep natural hues.
                let avg_bg = (raw_bg[0] + raw_bg[1] + raw_bg[2]) / 3.0;
                // Gentle +4% upward bias prevents dense ink from pulling paper ref down.
                let r_bg = ((raw_bg[0] * 0.55 + avg_bg * 0.45) * 1.04).clamp(32.0, 255.0);
                let g_bg = ((raw_bg[1] * 0.55 + avg_bg * 0.45) * 1.04).clamp(32.0, 255.0);
                let b_bg = ((raw_bg[2] * 0.55 + avg_bg * 0.45) * 1.04).clamp(32.0, 255.0);
                let bgs = [r_bg, g_bg, b_bg];

                let pr = in_row[idx] as f32;
                let pg = in_row[idx + 1] as f32;
                let pb = in_row[idx + 2] as f32;
                let chroma = pr.max(pg).max(pb) - pr.min(pg).min(pb);
                // Ease correction slightly on vivid colored inks/elements.
                let strength = if chroma > 45.0 { 0.78 } else { 0.92 };

                for c in 0..3 {
                    let orig = in_row[idx + c] as f32;
                    let ratio = (orig / bgs[c]).clamp(0.0, 1.08);
                    // Soft tone curve: no hard white snap, no bottom-14% black crush.
                    let mapped = (ratio * 0.96).clamp(0.0, 1.0).powf(1.18) * 255.0;
                    let blended = mapped * strength + orig * (1.0 - strength);
                    out_row[idx + c] = blended.round().clamp(0.0, 255.0) as u8;
                }
            }
        });

    let normalized = RgbImage::from_raw(img.width(), img.height(), dst).expect("valid dimensions");
    // Mild unsharp pass keeps small handwriting crisp without harsh halos.
    crate::tools::sharpen_hd(&normalized, 0.25)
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
