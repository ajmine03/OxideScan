pub mod detect;
pub mod exif;
pub mod filter;
pub mod geometry;
pub mod tools;

pub use detect::{detect_document_quad, detect_document_quad_with_info, DetectionInfo};
pub use exif::{apply_exif_orientation, decode_oriented_rgb, read_jpeg_exif_orientation};
pub use filter::{apply_filter, looks_like_document, FilterMode};
pub use geometry::{perspective_warp, validate_quad, validate_quad_normalized, Point, Quad};
pub use tools::{
    compose_collage, compose_id_card_a4, mosaic_rect, redact_rect, rotate, sharpen_hd,
    stamp_overlay, Rect,
};

use image::RgbImage;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub auto_crop: bool,
    pub filter: FilterMode,
    pub manual_quad: Option<Quad>,
    pub rotate_degrees: u32,
    pub hd_sharpen: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            auto_crop: true,
            filter: FilterMode::Auto,
            manual_quad: None,
            rotate_degrees: 0,
            hd_sharpen: false,
        }
    }
}

#[derive(Debug)]
pub struct ScanResult {
    pub image: RgbImage,
    pub quad: Quad,
    pub detect_time: Duration,
    pub warp_time: Duration,
    pub filter_time: Duration,
}

pub fn scan_image(src: &RgbImage, opts: &ScanOptions) -> ScanResult {
    let t0 = Instant::now();
    let quad = if let Some(q) = opts.manual_quad {
        q
    } else if opts.auto_crop {
        detect_document_quad(src)
    } else {
        Quad::full_image(src.width(), src.height())
    };
    let detect_time = t0.elapsed();

    let t1 = Instant::now();
    let warped = if opts.auto_crop || opts.manual_quad.is_some() {
        perspective_warp(src, &quad)
    } else {
        src.clone()
    };
    let warp_time = t1.elapsed();

    let t2 = Instant::now();
    let mut image = apply_filter(&warped, opts.filter);
    if opts.hd_sharpen {
        image = sharpen_hd(&image, 0.75);
    }
    if opts.rotate_degrees % 360 != 0 {
        image = rotate(&image, opts.rotate_degrees);
    }
    let filter_time = t2.elapsed();

    ScanResult {
        image,
        quad,
        detect_time,
        warp_time,
        filter_time,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn perspective_warp_preserves_dimensions_for_rect() {
        let img = RgbImage::from_pixel(200, 120, Rgb([240, 240, 240]));
        let quad = Quad::full_image(200, 120);
        let out = perspective_warp(&img, &quad);
        assert_eq!(out.width(), 199);
        assert_eq!(out.height(), 119);
    }

    #[test]
    fn adaptive_bw_separates_dark_text_on_light_bg() {
        let mut img = RgbImage::from_pixel(120, 120, Rgb([235, 235, 235]));
        // Draw a realistic dark text stroke (8px wide)
        for y in 40..80 {
            for x in 56..64 {
                img.put_pixel(x, y, Rgb([30, 30, 30]));
            }
        }
        let bw = apply_filter(&img, FilterMode::BlackWhite);
        assert_eq!(bw.get_pixel(10, 10).0, [255, 255, 255]);
        assert_eq!(bw.get_pixel(60, 60).0, [0, 0, 0]);
    }

    #[test]
    fn redact_and_mosaic_modify_pixels_permanently() {
        let mut img = RgbImage::from_pixel(64, 64, Rgb([200, 100, 50]));
        redact_rect(&mut img, Rect::new(10, 10, 20, 20), [0, 0, 0]);
        assert_eq!(img.get_pixel(15, 15).0, [0, 0, 0]);
        assert_eq!(img.get_pixel(5, 5).0, [200, 100, 50]);

        mosaic_rect(&mut img, Rect::new(8, 8, 16, 16), 8);
        // Mixed block should now be darker than original background
        assert!(img.get_pixel(12, 12).0[0] < 200);
    }

    #[test]
    fn id_card_a4_and_collage_produce_expected_layouts() {
        let front = RgbImage::from_pixel(400, 250, Rgb([220, 220, 220]));
        let back = RgbImage::from_pixel(400, 250, Rgb([180, 180, 180]));
        let a4 = compose_id_card_a4(&front, &back, 1000);
        assert_eq!(a4.width(), 1000);
        assert!(a4.height() > 1400);

        let collage = compose_collage(&[front, back], 2, 300, 16);
        assert_eq!(collage.width(), 2 * 300 + 3 * 16);
    }

    #[test]
    fn exif_orientation_rotates_and_parses_jpeg_header() {
        let img = RgbImage::from_pixel(40, 20, Rgb([10, 20, 30]));
        let rotated = apply_exif_orientation(img, 6);
        assert_eq!((rotated.width(), rotated.height()), (20, 40));

        // Minimal JPEG with APP1 Exif (little-endian) orientation tag = 6
        let mut fake_jpeg = vec![
            0xFF, 0xD8, // SOI
            0xFF, 0xE1, 0x00, 0x1E, // APP1 length = 30
        ];
        fake_jpeg.extend_from_slice(b"Exif\0\0");
        fake_jpeg.extend_from_slice(b"II"); // little endian
        fake_jpeg.extend_from_slice(&42u16.to_le_bytes());
        fake_jpeg.extend_from_slice(&8u32.to_le_bytes()); // IFD offset
        fake_jpeg.extend_from_slice(&1u16.to_le_bytes()); // 1 entry
        fake_jpeg.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation tag
        fake_jpeg.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        fake_jpeg.extend_from_slice(&1u32.to_le_bytes()); // count
        fake_jpeg.extend_from_slice(&6u16.to_le_bytes()); // value = 6
        fake_jpeg.extend_from_slice(&0u16.to_le_bytes()); // pad
        fake_jpeg.extend_from_slice(&[0xFF, 0xD9]); // EOI
        assert_eq!(read_jpeg_exif_orientation(&fake_jpeg), 6);
    }

    #[test]
    fn screenshot_with_dark_header_is_not_warped_into_trapezoid() {
        let (w, h) = (360u32, 780u32);
        let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
        // Dark browser top bar
        for y in 0..80 {
            for x in 0..w {
                img.put_pixel(x, y, Rgb([32, 33, 36]));
            }
        }
        // Internal UI button & text rows
        for y in 160..195 {
            for x in 20..(w - 20) {
                img.put_pixel(x, y, Rgb([70, 58, 120]));
            }
        }
        for row in 0..8 {
            let y0 = 240 + row * 45;
            for y in y0..(y0 + 10) {
                for x in 30..(w - 50) {
                    img.put_pixel(x, y, Rgb([40, 40, 40]));
                }
            }
        }
        let q = detect_document_quad(&img);
        assert_eq!(q, Quad::full_image(w, h));
    }

    #[test]
    fn tilted_paper_on_cluttered_background_is_cropped_tightly() {
        let (w, h) = (400u32, 520u32);
        // Cluttered brownish desk/floor background
        let mut img = RgbImage::from_fn(w, h, |x, y| {
            let n = ((x * 13 + y * 29) % 35) as u8;
            Rgb([120 + n / 2, 95 + n / 2, 70 + n / 2])
        });
        // Tilted bright white paper sheet inside frame
        for y in 60..440 {
            let left = 55 + (y - 60) / 14;
            let right = 340 + (y - 60) / 20;
            for x in left..right.min(w) {
                let shade = 205u8.saturating_sub(((x + y) / 40) as u8);
                img.put_pixel(x, y, Rgb([shade, shade, shade]));
            }
        }
        let q = detect_document_quad(&img);
        assert_ne!(q, Quad::full_image(w, h));
        // Should crop tightly around the sheet, not include top/bottom background
        assert!(q.tl.y > 40.0 && q.tl.y < 85.0);
        assert!(q.br.y > 410.0 && q.br.y < 460.0);
        assert!(q.tl.x > 35.0 && q.tl.x < 80.0);
    }

    #[test]
    fn magic_color_keeps_fine_gray_ink_readable_while_whitening_paper() {
        let mut img = RgbImage::from_pixel(120, 120, Rgb([210, 210, 210]));
        // Draw a fine gray printed line (similar to thin circuit/text ink)
        for y in 40..80 {
            img.put_pixel(60, y, Rgb([145, 145, 145]));
            img.put_pixel(61, y, Rgb([145, 145, 145]));
        }
        let mc = apply_filter(&img, FilterMode::MagicColor);
        let bg = mc.get_pixel(10, 10).0[0];
        let ink = mc.get_pixel(60, 60).0[0];
        assert!(bg >= 220 && bg <= 252, "expected bright natural paper without harsh snap, got {bg}");
        assert!(ink <= 170 && ink >= 60, "expected readable faint ink without crushing, got {ink}");
    }

    #[test]
    fn auto_mode_enhances_documents_and_keeps_vivid_photos_original() {
        // Document-like neutral page with dark text strokes
        let mut doc = RgbImage::from_pixel(160, 200, Rgb([205, 205, 200]));
        for row in 0..8 {
            let y0 = 20 + row * 20;
            for y in y0..(y0 + 4) {
                for x in 20..140 {
                    doc.put_pixel(x, y, Rgb([45, 45, 45]));
                }
            }
        }
        assert!(looks_like_document(&doc));
        let auto_doc = apply_filter(&doc, FilterMode::Auto);
        assert_ne!(auto_doc.get_pixel(10, 10).0, doc.get_pixel(10, 10).0);

        // Vivid colorful photo-like image
        let photo = RgbImage::from_fn(160, 200, |x, y| {
            Rgb([
                ((x * 2) % 256) as u8,
                ((y * 2) % 256) as u8,
                (((x + y) * 3) % 256) as u8,
            ])
        });
        assert!(!looks_like_document(&photo));
        let auto_photo = apply_filter(&photo, FilterMode::Auto);
        assert_eq!(auto_photo, photo);
    }

    #[test]
    fn quad_from_points_orders_rotated_corners_consistently() {
        // Rotated ~35 deg rectangle — naive x+y / y-x ordering can duplicate or flip corners.
        let pts = [
            Point::new(300.0, 200.0),
            Point::new(150.0, 60.0),
            Point::new(40.0, 240.0),
            Point::new(190.0, 380.0),
        ];
        let q = Quad::from_points(pts);
        // Must preserve all 4 distinct input vertices
        let mut out_set = [q.tl, q.tr, q.br, q.bl];
        assert!(q.signed_area() > 0.0, "expected CW winding in image coords");
        assert!(validate_quad(&q, 400, 450).is_ok());
        for p in pts {
            assert!(out_set.iter().any(|o| o.dist(p) < 1e-3));
        }
        // TL should be the vertex with smallest x+y
        out_set.sort_by(|a, b| (a.x + a.y).total_cmp(&(b.x + b.y)));
        assert!(q.tl.dist(out_set[0]) < 1e-3);
    }

    #[test]
    fn validate_quad_rejects_bad_crops_and_allows_tilted_pages() {
        // Concave (dart) quad must fail
        let concave = Quad {
            tl: Point::new(50.0, 50.0),
            tr: Point::new(350.0, 50.0),
            br: Point::new(200.0, 150.0),
            bl: Point::new(50.0, 450.0),
        };
        assert!(validate_quad(&concave, 400, 500).is_err());

        // Extreme thin sliver must fail
        let sliver = Quad {
            tl: Point::new(10.0, 200.0),
            tr: Point::new(390.0, 200.0),
            br: Point::new(390.0, 240.0),
            bl: Point::new(10.0, 240.0),
        };
        assert!(validate_quad(&sliver, 400, 500).is_err());

        // Moderately tilted perspective trapezoid must pass
        let tilted = Quad {
            tl: Point::new(80.0, 60.0),
            tr: Point::new(320.0, 75.0),
            br: Point::new(370.0, 440.0),
            bl: Point::new(30.0, 425.0),
        };
        assert!(validate_quad(&tilted, 400, 500).is_ok());
    }
}
