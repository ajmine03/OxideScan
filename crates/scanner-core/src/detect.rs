use crate::geometry::{Point, Quad};
use image::{imageops::FilterType, RgbImage};

fn cross(o: Point, a: Point, b: Point) -> f32 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

fn is_convex_quad(q: &Quad) -> bool {
    let pts = [q.tl, q.tr, q.br, q.bl];
    let mut sign = 0i8;
    for i in 0..4 {
        let c = cross(pts[i], pts[(i + 1) % 4], pts[(i + 2) % 4]);
        if c.abs() < 1e-3 {
            return false;
        }
        let s = if c > 0.0 { 1 } else { -1 };
        if sign == 0 {
            sign = s;
        } else if sign != s {
            return false;
        }
    }
    true
}

fn angle_deg(a: Point, vertex: Point, b: Point) -> f32 {
    let v1x = a.x - vertex.x;
    let v1y = a.y - vertex.y;
    let v2x = b.x - vertex.x;
    let v2y = b.y - vertex.y;
    let n1 = (v1x * v1x + v1y * v1y).sqrt();
    let n2 = (v2x * v2x + v2y * v2y).sqrt();
    if n1 < 1e-3 || n2 < 1e-3 {
        return 0.0;
    }
    let cos = ((v1x * v2x + v1y * v2y) / (n1 * n2)).clamp(-1.0, 1.0);
    cos.acos().to_degrees()
}

/// Checks whether a candidate quad looks like a plausible rectangular sheet of paper
/// (convex, no extreme diagonal shear/trapezoid distortion, balanced opposite sides).
fn is_plausible_document_quad(q: &Quad) -> bool {
    if !is_convex_quad(q) {
        return false;
    }

    let top = q.tl.dist(q.tr);
    let bottom = q.bl.dist(q.br);
    let left = q.tl.dist(q.bl);
    let right = q.tr.dist(q.br);

    if top.min(bottom) < 20.0 || left.min(right) < 20.0 {
        return false;
    }

    // Reject skewed trapezoids caused by locking onto internal UI/text edges
    let h_ratio = top.max(bottom) / top.min(bottom);
    let v_ratio = left.max(right) / left.min(right);
    if h_ratio > 1.38 || v_ratio > 1.38 {
        return false;
    }

    // All 4 interior angles must be reasonably close to 90 degrees
    let angles = [
        angle_deg(q.bl, q.tl, q.tr),
        angle_deg(q.tl, q.tr, q.br),
        angle_deg(q.tr, q.br, q.bl),
        angle_deg(q.br, q.bl, q.tl),
    ];
    if angles.iter().any(|&a| !(55.0..=125.0).contains(&a)) {
        return false;
    }

    true
}

/// Detects clean digital screenshots / already-flat white pages so we never
/// accidentally warp them into skewed trapezoids.
fn looks_like_flat_page_or_screenshot(gray: &[u8], w: usize, h: usize) -> bool {
    if w < 16 || h < 16 {
        return true;
    }
    let mut white_border = 0usize;
    let mut total_border = 0usize;
    let mut left_bright = 0usize;
    let mut right_bright = 0usize;

    for y in 0..h {
        let l = gray[y * w];
        let r = gray[y * w + (w - 1)];
        if l >= 230 {
            left_bright += 1;
            white_border += 1;
        }
        if r >= 230 {
            right_bright += 1;
            white_border += 1;
        }
        total_border += 2;
    }
    for x in 0..w {
        if gray[x] >= 230 {
            white_border += 1;
        }
        if gray[(h - 1) * w + x] >= 230 {
            white_border += 1;
        }
        total_border += 2;
    }

    let left_frac = left_bright as f32 / h as f32;
    let right_frac = right_bright as f32 / h as f32;
    let border_frac = white_border as f32 / total_border as f32;

    // Classic screenshot / flat white page: both vertical margins are mostly bright white
    // (even if there is a dark browser header or nav bar at top/bottom).
    border_frac > 0.65 || (left_frac > 0.72 && right_frac > 0.72)
}

/// Fast automatic document quad detector.
///
/// Downscales the image, checks for flat pages/screenshots first, computes Sobel
/// edge magnitude, finds extreme corners by diagonal projection, and validates
/// convexity, corner angles, and opposite-side ratios. Falls back to full image
/// bounds whenever no plausible rectangular sheet is found.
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

    let w = sw as usize;
    let h = sh as usize;
    if looks_like_flat_page_or_screenshot(&gray, w, h) {
        return Quad::full_image(orig_w, orig_h);
    }

    // 3x3 box blur to suppress noise
    let mut blurred = gray.clone();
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

    // Keep strong edges
    let threshold = (max_mag / 4).max(60);

    let mut min_sum = i32::MAX;
    let mut max_sum = i32::MIN;
    let mut min_diff = i32::MAX;
    let mut max_diff = i32::MIN;

    let mut tl = Point::new(0.0, 0.0);
    let mut tr = Point::new((sw - 1) as f32, 0.0);
    let mut br = Point::new((sw - 1) as f32, (sh - 1) as f32);
    let mut bl = Point::new(0.0, (sh - 1) as f32);
    let mut edge_count = 0usize;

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

    if !(0.15..=0.98).contains(&area_ratio) || !is_plausible_document_quad(&candidate) {
        return Quad::full_image(orig_w, orig_h);
    }

    let inv_sx = orig_w as f32 / sw as f32;
    let inv_sy = orig_h as f32 / sh as f32;
    candidate.scale(inv_sx, inv_sy)
}
