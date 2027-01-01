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
    // Paper threshold stays adaptive even for shadowed indoor quiz sheets,
    // without letting slightly darker gray floor tiles merge with the sheet.
    let luma_thresh = (p75 as i32 - 28).clamp(115, 205) as u8;

    // Relax chroma slightly when pixel is very bright so tinted receipts/tickets
    // (like blue bus ticket headers) stay part of the document.
    let mut mask = vec![false; w * h];
    for (i, px) in raw.chunks_exact(3).enumerate() {
        let r = px[0];
        let g = px[1];
        let b = px[2];
        let l = ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        if (l >= luma_thresh && chroma <= 30) || (l >= 185 && chroma <= 65) {
            mask[i] = true;
        }
    }

    // Morphological helpers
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

    // Open (erode -> dilate) breaks thin bridges to floor/wires/rulers,
    // then close (dilate -> erode) bridges dark printed lines inside the sheet.
    let opened = dilate(&erode(&mask));
    let core = erode(&dilate(&opened));

    // Seed-grow from the largest bright paper core into smoothly shadowed regions
    // of the SAME sheet (prevents cutting off shadowed bottom of MOSFET or top of ESP32!).
    let seed_blob = largest_connected_component(&core, w, h);
    if seed_blob.is_empty() {
        return core;
    }

    let mut grown = vec![false; w * h];
    let mut visited = vec![false; w * h];
    let mut queue = VecDeque::with_capacity(seed_blob.len());

    let luma_at = |i: usize| -> i32 {
        let p = i * 3;
        ((raw[p] as u32 * 299 + raw[p + 1] as u32 * 587 + raw[p + 2] as u32 * 114) / 1000) as i32
    };
    let chroma_at = |i: usize| -> u8 {
        let p = i * 3;
        let (r, g, b) = (raw[p], raw[p + 1], raw[p + 2]);
        r.max(g).max(b) - r.min(g).min(b)
    };

    for &(x, y) in &seed_blob {
        let idx = y * w + x;
        grown[idx] = true;
        visited[idx] = true;
        queue.push_back((x, y, luma_at(idx)));
    }

    // Shadow floor: don't grow into very dark backgrounds (desk/breadboard/black bezel)
    let min_shadow_luma = 82i32;

    while let Some((cx, cy, cl)) = queue.pop_front() {
        let neighbors = [
            (cx.wrapping_sub(1), cy),
            (cx + 1, cy),
            (cx, cy.wrapping_sub(1)),
            (cx, cy + 1),
        ];
        for (nx, ny) in neighbors {
            if nx >= w || ny >= h {
                continue;
            }
            let ni = ny * w + nx;
            if visited[ni] {
                continue;
            }
            visited[ni] = true;
            let nl = luma_at(ni);
            let nc = chroma_at(ni);
            // Smooth shadow gradient along neutral paper passes; sharp edges or colored
            // desk/hands/shirt/book-cover stop immediately.
            if nl >= min_shadow_luma && nc <= 24 && (nl - cl).abs() <= 9 {
                grown[ni] = true;
                queue.push_back((nx, ny, nl));
            }
        }
    }

    // One light close to bridge thin dark lines/tables sitting inside the shadowed area
    erode(&dilate(&grown))
}

/// Computes the counter-clockwise convex hull of a point set using Andrew's monotone chain.
fn convex_hull(mut pts: Vec<(i32, i32)>) -> Vec<Point> {
    pts.sort_unstable();
    pts.dedup();
    if pts.len() <= 3 {
        return pts.into_iter().map(|(x, y)| Point::new(x as f32, y as f32)).collect();
    }
    let cross_i = |o: (i32, i32), a: (i32, i32), b: (i32, i32)| -> i64 {
        (a.0 - o.0) as i64 * (b.1 - o.1) as i64 - (a.1 - o.1) as i64 * (b.0 - o.0) as i64
    };

    let mut lower = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross_i(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross_i(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower.into_iter().map(|(x, y)| Point::new(x as f32, y as f32)).collect()
}

/// Simplifies a convex hull polygon to its 4 best document corners by maximizing
/// the enclosed quadrilateral area (robust against fingers/slight edge dents).
fn best_quad_from_hull(hull: &[Point]) -> Option<Quad> {
    if hull.len() < 4 {
        return None;
    }
    // Subsample if hull is unusually dense to keep search instantaneous
    let step = (hull.len() / 28).max(1);
    let h: Vec<Point> = hull.iter().step_by(step).copied().collect();
    let n = h.len();
    if n < 4 {
        return None;
    }

    let tri_area = |a: Point, b: Point, c: Point| -> f32 {
        ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs() * 0.5
    };

    let mut best_area = 0.0f32;
    let mut best_pts = [h[0], h[1], h[2], h[3]];

    for i in 0..n {
        for j in (i + 1)..n {
            for k in (j + 1)..n {
                let a1 = tri_area(h[i], h[j], h[k]);
                if a1 < best_area * 0.2 {
                    continue;
                }
                for l in (k + 1)..n {
                    let area = a1 + tri_area(h[i], h[k], h[l]);
                    if area > best_area {
                        best_area = area;
                        best_pts = [h[i], h[j], h[k], h[l]];
                    }
                }
            }
        }
    }

    if best_area < 1.0 {
        return None;
    }
    Some(Quad::from_points(best_pts))
}

/// Fast automatic document quad detector.
///
/// 1. Keeps clean digital screenshots untouched.
/// 2. Segments the bright, low-saturation paper sheet on any cluttered background
///    (hands, desk, floor, shoes, clothes).
/// 3. Isolates the single largest connected paper region, builds its convex hull,
///    and selects the maximum-area inscribed quadrilateral (classic CV approach).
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

    // Build convex hull of the largest paper blob and pick the max-area 4 corners
    let pts: Vec<(i32, i32)> = blob.iter().map(|&(x, y)| (x as i32, y as i32)).collect();
    let hull = convex_hull(pts);
    let Some(candidate) = best_quad_from_hull(&hull) else {
        return Quad::full_image(orig_w, orig_h);
    };

    let quad_area_ratio = candidate.area() / img_area;

    if !(0.15..=0.97).contains(&quad_area_ratio) || !is_plausible_document_quad(&candidate) {
        return Quad::full_image(orig_w, orig_h);
    }

    let inv_sx = orig_w as f32 / sw as f32;
    let inv_sy = orig_h as f32 / sh as f32;
    let scaled = candidate.scale(inv_sx, inv_sy);

    // Add a tiny safety margin (~1.2%) outward so thin colored borders/headers
    // (e.g. receipt badges or table edges) are never shaved off by rounding/erosion.
    let mx = orig_w as f32 * 0.012;
    let my = orig_h as f32 * 0.012;
    let max_x = orig_w.saturating_sub(1) as f32;
    let max_y = orig_h.saturating_sub(1) as f32;
    Quad {
        tl: Point::new((scaled.tl.x - mx).clamp(0.0, max_x), (scaled.tl.y - my).clamp(0.0, max_y)),
        tr: Point::new((scaled.tr.x + mx).clamp(0.0, max_x), (scaled.tr.y - my).clamp(0.0, max_y)),
        br: Point::new((scaled.br.x + mx).clamp(0.0, max_x), (scaled.br.y + my).clamp(0.0, max_y)),
        bl: Point::new((scaled.bl.x - mx).clamp(0.0, max_x), (scaled.bl.y + my).clamp(0.0, max_y)),
    }
}
