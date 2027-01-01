use crate::geometry::{Point, Quad};
use image::{imageops::FilterType, RgbImage};

/// Fast automatic document quad detector.
///
/// Downscales the image, computes Sobel edge magnitude, thresholds strong edges,
/// and finds extreme corners by diagonal projection. Falls back to the full
/// image bounds if no plausible document quadrilateral is found.
pub fn detect_document_quad(img: &RgbImage) -> Quad {
    let orig_w = img.width();
    let orig_h = img.height();
    if orig_w < 32 || orig_h < 32 {
        return Quad::full_image(orig_w, orig_h);
    }

    let max_dim = 512u32;
    let scale = (max_dim as f32 / orig_w.max(orig_h) as f32).min(1.0);
    let sw = ((orig_w as f32 * scale).round() as u32).max(16);
    let sh = ((orig_h as f32 * scale).round() as u32).max(16);

    let small = image::imageops::resize(img, sw, sh, FilterType::Triangle);
    let mut gray = vec![0u8; (sw * sh) as usize];
    for (i, px) in small.pixels().enumerate() {
        gray[i] = ((px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000) as u8;
    }

    // 3x3 box blur to suppress noise
    let mut blurred = gray.clone();
    let w = sw as usize;
    let h = sh as usize;
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let mut sum = 0u32;
            for ky in -1isize..=1 {
                for kx in -1isize..=1 {
                    let yy = (y as isize + ky) as usize;
                    let xx = (x as isize + kx) as usize;
                    sum += gray[yy * w + xx] as u32;
                }
            }
            blurred[y * w + x] = (sum / 9) as u8;
        }
    }

    // Sobel gradient magnitude
    let mut mag = vec![0u32; w * h];
    let mut max_mag = 0u32;
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let tl = blurred[(y - 1) * w + (x - 1)] as i32;
            let tc = blurred[(y - 1) * w + x] as i32;
            let tr = blurred[(y - 1) * w + (x + 1)] as i32;
            let ml = blurred[y * w + (x - 1)] as i32;
            let mr = blurred[y * w + (x + 1)] as i32;
            let bl = blurred[(y + 1) * w + (x - 1)] as i32;
            let bc = blurred[(y + 1) * w + x] as i32;
            let br = blurred[(y + 1) * w + (x + 1)] as i32;

            let gx = -tl + tr - 2 * ml + 2 * mr - bl + br;
            let gy = -tl - 2 * tc - tr + bl + 2 * bc + br;
            let m = (gx.abs() + gy.abs()) as u32;
            mag[y * w + x] = m;
            if m > max_mag {
                max_mag = m;
            }
        }
    }

    if max_mag < 40 {
        return Quad::full_image(orig_w, orig_h);
    }

    // Keep strong edges (top ~25% of max gradient, clamped reasonably)
    let threshold = (max_mag / 4).max(60);

    // Track extreme corners using diagonal sums/diffs on strong edge points
    let mut min_sum = i32::MAX;
    let mut max_sum = i32::MIN;
    let mut min_diff = i32::MAX;
    let mut max_diff = i32::MIN;

    let mut tl = Point::new(0.0, 0.0);
    let mut tr = Point::new((sw - 1) as f32, 0.0);
    let mut br = Point::new((sw - 1) as f32, (sh - 1) as f32);
    let mut bl = Point::new(0.0, (sh - 1) as f32);
    let mut edge_count = 0usize;

    // Ignore 2px border to avoid frame artifacts
    for y in 2..(h - 2) {
        for x in 2..(w - 2) {
            if mag[y * w + x] >= threshold {
                edge_count += 1;
                let xi = x as i32;
                let yi = y as i32;
                let sum = xi + yi;
                let diff = yi - xi;

                if sum < min_sum {
                    min_sum = sum;
                    tl = Point::new(x as f32, y as f32);
                }
                if sum > max_sum {
                    max_sum = sum;
                    br = Point::new(x as f32, y as f32);
                }
                if diff < min_diff {
                    min_diff = diff;
                    tr = Point::new(x as f32, y as f32);
                }
                if diff > max_diff {
                    max_diff = diff;
                    bl = Point::new(x as f32, y as f32);
                }
            }
        }
    }

    if edge_count < 20 {
        return Quad::full_image(orig_w, orig_h);
    }

    let candidate = Quad { tl, tr, br, bl };
    let img_area = (sw * sh) as f32;
    let area_ratio = candidate.area() / img_area;

    // Sanity check: document should occupy between 15% and 98% of frame
    if !(0.15..=0.98).contains(&area_ratio) {
        return Quad::full_image(orig_w, orig_h);
    }

    let inv_sx = orig_w as f32 / sw as f32;
    let inv_sy = orig_h as f32 / sh as f32;
    candidate.scale(inv_sx, inv_sy)
}
