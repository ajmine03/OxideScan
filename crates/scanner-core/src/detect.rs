use crate::geometry::{Point, Quad};
use image::{imageops::FilterType, RgbImage};
use std::collections::VecDeque;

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
    let h_ratio = top.max(bottom) / top.min(bottom);
    let v_ratio = left.max(right) / left.min(right);
    if h_ratio > 1.55 || v_ratio > 1.55 {
        return false;
    }
    let angles = [
        angle_deg(q.bl, q.tl, q.tr),
        angle_deg(q.tl, q.tr, q.br),
        angle_deg(q.tr, q.br, q.bl),
        angle_deg(q.br, q.bl, q.tl),
    ];
    if angles.iter().any(|&a| !(50.0..=130.0).contains(&a)) {
        return false;
    }
    true
}

/// Detects clean digital screenshots / already-flat white pages so we never
/// warp them into skewed trapezoids.
fn looks_like_flat_page_or_screenshot(gray: &[u8], w: usize, h: usize) -> bool {
    if w < 16 || h < 16 {
        return true;
    }
    let mut white_border = 0usize;
    let mut total_border = 0usize;
    let mut left_bright = 0usize;
    let mut right_bright = 0usize;

    for y in 0..h {
        if gray[y * w] >= 230 {
            left_bright += 1;
            white_border += 1;
        }
        if gray[y * w + (w - 1)] >= 230 {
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
    border_frac > 0.65 || (left_frac > 0.72 && right_frac > 0.72)
}

/// Finds the largest 4-connected region in a binary mask and returns its pixel indices.
fn largest_connected_component(mask: &[bool], w: usize, h: usize) -> Vec<(usize, usize)> {
    let mut visited = vec![false; w * h];
    let mut best: Vec<(usize, usize)> = Vec::new();
    let mut queue = VecDeque::new();

    for y in 0..h {
        for x in 0..w {
            let start = y * w + x;
            if !mask[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            queue.clear();
            queue.push_back((x, y));
            let mut comp = Vec::new();

            while let Some((cx, cy)) = queue.pop_front() {
                comp.push((cx, cy));
                let neighbors = [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ];
                for (nx, ny) in neighbors {
                    if nx < w && ny < h {
                        let ni = ny * w + nx;
                        if mask[ni] && !visited[ni] {
                            visited[ni] = true;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }

            if comp.len() > best.len() {
                best = comp;
            }
        }
    }
    best
}

/// Builds a binary mask of bright, low-saturation paper pixels (rejecting skin,
/// wood, colored clothes, shoes, and dark backgrounds).
fn build_paper_mask(small: &RgbImage) -> Vec<bool> {
    let w = small.width() as usize;
    let h = small.height() as usize;
    let raw = small.as_raw();

    // Compute luminance histogram to adapt threshold to dim indoor lighting
    let mut hist = [0u32; 256];
    let total = (w * h).max(1);
    for px in raw.chunks_exact(3) {
        let l = ((px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000) as usize;
        hist[l.min(255)] += 1;
    }

    // Estimate bright paper level (75th percentile luminance)
    let target = (total * 75) / 100;
    let mut cum = 0u32;
    let mut p75 = 160u8;
    for (val, &cnt) in hist.iter().enumerate() {
        cum += cnt;
        if cum >= target as u32 {
            p75 = val as u8;
            break;
        }
    }
    // Paper threshold stays adaptive even for shadowed indoor quiz sheets
    let luma_thresh = (p75 as i32 - 38).clamp(105, 195) as u8;

    let mut mask = vec![false; w * h];
    for (i, px) in raw.chunks_exact(3).enumerate() {
        let r = px[0];
        let g = px[1];
        let b = px[2];
        let l = ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        // White/off-white paper is bright AND neutral (low color saturation)
        if l >= luma_thresh && chroma <= 42 {
            mask[i] = true;
        }
    }

    // Light morphological closing (2x dilate then 2x erode) to bridge thick printed borders/tables inside the sheet
    let dilate = |src: &[bool]| -> Vec<bool> {
        let mut out = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut any = false;
                let y0 = y.saturating_sub(1);
                let y1 = (y + 1).min(h - 1);
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);
                'outer: for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        if src[yy * w + xx] {
                            any = true;
                            break 'outer;
                        }
                    }
                }
                out[y * w + x] = any;
            }
        }
        out
    };

    let erode = |src: &[bool]| -> Vec<bool> {
        let mut out = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut all = true;
                let y0 = y.saturating_sub(1);
                let y1 = (y + 1).min(h - 1);
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);
                'outer2: for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        if !src[yy * w + xx] {
                            all = false;
                            break 'outer2;
                        }
                    }
                }
                out[y * w + x] = all;
            }
        }
        out
    };

    let d1 = dilate(&mask);
    let d2 = dilate(&d1);
    let e1 = erode(&d2);
    erode(&e1)
}

/// Fast automatic document quad detector.
///
/// 1. Keeps clean digital screenshots untouched.
/// 2. Segments the bright, low-saturation paper sheet on any cluttered background
///    (hands, desk, floor, shoes, clothes).
/// 3. Isolates the single largest connected paper region and extracts its 4 corners.
/// 4. Validates convexity, angles, and opposite-side ratios.
pub fn detect_document_quad(img: &RgbImage) -> Quad {
    let orig_w = img.width();
    let orig_h = img.height();
    if orig_w < 32 || orig_h < 32 {
        return Quad::full_image(orig_w, orig_h);
    }

    let max_dim = 320u32;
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

    let mask = build_paper_mask(&small);
    let blob = largest_connected_component(&mask, w, h);
    let img_area = (w * h) as f32;
    let blob_ratio = blob.len() as f32 / img_area;

    if !(0.12..=0.96).contains(&blob_ratio) {
        return Quad::full_image(orig_w, orig_h);
    }

    // Extract the 4 extreme corners of the largest paper blob
    let mut min_sum = i32::MAX;
    let mut max_sum = i32::MIN;
    let mut min_diff = i32::MAX;
    let mut max_diff = i32::MIN;

    let mut tl = Point::new(0.0, 0.0);
    let mut tr = Point::new((sw - 1) as f32, 0.0);
    let mut br = Point::new((sw - 1) as f32, (sh - 1) as f32);
    let mut bl = Point::new(0.0, (sh - 1) as f32);

    for &(x, y) in &blob {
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

    let candidate = Quad { tl, tr, br, bl };
    let quad_area_ratio = candidate.area() / img_area;

    if !(0.15..=0.97).contains(&quad_area_ratio) || !is_plausible_document_quad(&candidate) {
        return Quad::full_image(orig_w, orig_h);
    }

    let inv_sx = orig_w as f32 / sw as f32;
    let inv_sy = orig_h as f32 / sh as f32;
    candidate.scale(inv_sx, inv_sy)
}
