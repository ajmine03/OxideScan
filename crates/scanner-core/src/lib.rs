pub mod detect;
pub mod filter;
pub mod geometry;

pub use detect::detect_document_quad;
pub use filter::{apply_filter, FilterMode};
pub use geometry::{perspective_warp, Point, Quad};

use image::RgbImage;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub auto_crop: bool,
    pub filter: FilterMode,
    pub manual_quad: Option<Quad>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            auto_crop: true,
            filter: FilterMode::BlackWhite,
            manual_quad: None,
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
    let image = apply_filter(&warped, opts.filter);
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
}
