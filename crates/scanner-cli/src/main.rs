use pdf_core::{merge_pdfs, write_images_pdf};
use scanner_core::{
    apply_filter, compose_collage, compose_id_card_a4, decode_oriented_rgb,
    detect_document_quad_with_info, perspective_warp, rotate, scan_image, sharpen_hd,
    DetectionInfo, FilterMode, Point, Quad, ScanOptions,
};
use image::{Rgb, RgbImage};
use std::env;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;

fn print_usage() {
    eprintln!(
        "oxidescan — lightweight, zero-bloat Rust document scanner\n\n\
         USAGE:\n  \
           oxidescan <output.pdf> <image1> [image2 ...] [OPTIONS]\n  \
           oxidescan --merge <output.pdf> <in1.pdf> <in2.pdf> [...]\n\n\
         OPTIONS:\n  \
           --filter <bw|magic|gray|lighten|orig>   Filter mode (default: bw)\n  \
           --quality <1-100>                       PDF JPEG quality (default: 82)\n  \
           --rotate <0|90|180|270>                 Rotate clockwise (default: 0)\n  \
           --hd                                    Enable HD unsharp-mask sharpening\n  \
           --id-card                               Combine first 2 scans onto 1 A4 page\n  \
           --collage <cols>                        Combine all scans into a grid page\n  \
           --no-crop                               Disable auto edge detection & warp\n  \
           --save-images <dir>                     Also save processed PNG pages\n  \
           --debug-dir <dir>                       Save detected quad & intermediate debug images\n"
    );
}

fn draw_thick_line(img: &mut RgbImage, a: Point, b: Point, color: [u8; 3], thickness: i32) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    let w = img.width() as i32;
    let h = img.height() as i32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = (a.x + dx * t).round() as i32;
        let py = (a.y + dy * t).round() as i32;
        for oy in -thickness..=thickness {
            for ox in -thickness..=thickness {
                let x = px + ox;
                let y = py + oy;
                if x >= 0 && y >= 0 && x < w && y < h {
                    img.put_pixel(x as u32, y as u32, Rgb(color));
                }
            }
        }
    }
}

fn draw_circle(img: &mut RgbImage, c: Point, radius: i32, color: [u8; 3]) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let cx = c.x.round() as i32;
    let cy = c.y.round() as i32;
    let r2 = radius * radius;
    for oy in -radius..=radius {
        for ox in -radius..=radius {
            if ox * ox + oy * oy <= r2 {
                let x = cx + ox;
                let y = cy + oy;
                if x >= 0 && y >= 0 && x < w && y < h {
                    img.put_pixel(x as u32, y as u32, Rgb(color));
                }
            }
        }
    }
}

fn write_debug_bundle(
    debug_root: &Path,
    idx: usize,
    src_path: &str,
    src: &RgbImage,
    warped: &RgbImage,
    final_img: &RgbImage,
    info: &DetectionInfo,
) -> Result<(), Box<dyn std::error::Error>> {
    let stem = Path::new(src_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image");
    let safe_stem: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let dir = debug_root.join(format!("{:02}_{safe_stem}", idx + 1));
    fs::create_dir_all(&dir)?;

    let mut overlay = src.clone();
    let q = &info.quad;
    let edge_color = if info.used_full_image {
        [80, 200, 120] // green = kept full image
    } else {
        [242, 120, 40] // orange = cropped quad
    };
    let thick = ((src.width().max(src.height()) as i32) / 350).clamp(2, 6);
    draw_thick_line(&mut overlay, q.tl, q.tr, edge_color, thick);
    draw_thick_line(&mut overlay, q.tr, q.br, edge_color, thick);
    draw_thick_line(&mut overlay, q.br, q.bl, edge_color, thick);
    draw_thick_line(&mut overlay, q.bl, q.tl, edge_color, thick);

    let r = (thick * 3).clamp(8, 20);
    // Distinct corner colors: TL=green, TR=yellow, BR=red, BL=blue
    draw_circle(&mut overlay, q.tl, r, [40, 220, 80]);
    draw_circle(&mut overlay, q.tr, r, [250, 220, 40]);
    draw_circle(&mut overlay, q.br, r, [235, 60, 60]);
    draw_circle(&mut overlay, q.bl, r, [60, 140, 245]);

    overlay.save(dir.join("01_quad.png"))?;
    warped.save(dir.join("02_warped.png"))?;
    final_img.save(dir.join("04_final.png"))?;

    let iw = src.width().max(1) as f32;
    let ih = src.height().max(1) as f32;
    let json = format!(
        "{{\n  \"source\": \"{}\",\n  \"detector\": \"{}\",\n  \"used_full_image\": {},\n  \"confidence\": {:.4},\n  \"validation\": \"{}\",\n  \"blob_ratio\": {:.4},\n  \"quad_area_ratio\": {:.4},\n  \"input_size\": [{}, {}],\n  \"warped_size\": [{}, {}],\n  \"output_size\": [{}, {}],\n  \"quad_px\": {{\n    \"tl\": [{:.1}, {:.1}],\n    \"tr\": [{:.1}, {:.1}],\n    \"br\": [{:.1}, {:.1}],\n    \"bl\": [{:.1}, {:.1}]\n  }},\n  \"quad_norm\": {{\n    \"tl\": [{:.4}, {:.4}],\n    \"tr\": [{:.4}, {:.4}],\n    \"br\": [{:.4}, {:.4}],\n    \"bl\": [{:.4}, {:.4}]\n  }}\n}}\n",
        src_path.replace('\\', "\\\\").replace('"', "\\\""),
        info.detector,
        info.used_full_image,
        info.confidence,
        info.validation,
        info.blob_ratio,
        info.quad_area_ratio,
        src.width(),
        src.height(),
        warped.width(),
        warped.height(),
        final_img.width(),
        final_img.height(),
        q.tl.x, q.tl.y,
        q.tr.x, q.tr.y,
        q.br.x, q.br.y,
        q.bl.x, q.bl.y,
        q.tl.x / iw, q.tl.y / ih,
        q.tr.x / iw, q.tr.y / ih,
        q.br.x / iw, q.br.y / ih,
        q.bl.x / iw, q.bl.y / ih,
    );
    fs::write(dir.join("quad.json"), json)?;
    Ok(())
}

fn parse_filter(s: &str) -> Result<FilterMode, String> {
    match s.to_lowercase().as_str() {
        "auto" => Ok(FilterMode::Auto),
        "bw" | "blackwhite" => Ok(FilterMode::BlackWhite),
        "magic" | "color" => Ok(FilterMode::MagicColor),
        "gray" | "grey" | "grayscale" => Ok(FilterMode::Grayscale),
        "lighten" | "light" => Ok(FilterMode::Lighten),
        "orig" | "original" | "none" => Ok(FilterMode::Original),
        other => Err(format!("unknown filter: {other}")),
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Ok(());
    }

    if args[0] == "--merge" {
        if args.len() < 4 {
            return Err("usage: oxidescan --merge <output.pdf> <in1.pdf> <in2.pdf> [...]".into());
        }
        let t0 = Instant::now();
        let out = &args[1];
        let inputs: Vec<&str> = args[2..].iter().map(|s| s.as_str()).collect();
        merge_pdfs(&inputs, out)?;
        let size_kb = fs::metadata(out)?.len() as f64 / 1024.0;
        println!(
            "Merged {} PDFs -> {} ({:.1} KB) in {:.1}ms",
            inputs.len(),
            out,
            size_kb,
            t0.elapsed().as_secs_f64() * 1000.0
        );
        return Ok(());
    }

    let mut positionals = Vec::new();
    let mut filter = FilterMode::Auto;
    let mut quality = 82u8;
    let mut auto_crop = true;
    let mut rotate_degrees = 0u32;
    let mut hd_sharpen = false;
    let mut id_card_mode = false;
    let mut collage_cols: Option<u32> = None;
    let mut save_dir: Option<PathBuf> = None;
    let mut debug_dir: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--filter" => {
                i += 1;
                let v = args.get(i).ok_or("--filter requires a value")?;
                filter = parse_filter(v)?;
            }
            "--quality" => {
                i += 1;
                let v = args.get(i).ok_or("--quality requires a value")?;
                quality = v.parse::<u8>()?.clamp(1, 100);
            }
            "--rotate" => {
                i += 1;
                let v = args.get(i).ok_or("--rotate requires degrees (90/180/270)")?;
                rotate_degrees = v.parse::<u32>()?;
            }
            "--hd" => {
                hd_sharpen = true;
            }
            "--id-card" => {
                id_card_mode = true;
            }
            "--collage" => {
                i += 1;
                let v = args.get(i).ok_or("--collage requires column count")?;
                collage_cols = Some(v.parse::<u32>()?.max(1));
            }
            "--no-crop" => {
                auto_crop = false;
            }
            "--save-images" => {
                i += 1;
                let v = args.get(i).ok_or("--save-images requires a directory")?;
                save_dir = Some(PathBuf::from(v));
            }
            "--debug-dir" => {
                i += 1;
                let v = args.get(i).ok_or("--debug-dir requires a directory")?;
                debug_dir = Some(PathBuf::from(v));
            }
            s if s.starts_with('-') => {
                return Err(format!("unknown flag: {s}").into());
            }
            _ => positionals.push(args[i].clone()),
        }
        i += 1;
    }

    if positionals.len() < 2 {
        print_usage();
        return Err("provide output.pdf and at least one input image".into());
    }

    let out_pdf = PathBuf::from(&positionals[0]);
    let inputs = &positionals[1..];
    let opts = ScanOptions {
        auto_crop,
        filter,
        manual_quad: None,
        rotate_degrees,
        hd_sharpen,
    };

    if let Some(dir) = &save_dir {
        fs::create_dir_all(dir)?;
    }
    if let Some(dir) = &debug_dir {
        fs::create_dir_all(dir)?;
    }

    let total_start = Instant::now();
    let mut pages = Vec::with_capacity(inputs.len());

    for (idx, path) in inputs.iter().enumerate() {
        let raw = fs::read(path)?;
        let img = decode_oriented_rgb(&raw)?;

        let final_img = if let Some(droot) = &debug_dir {
            let t0 = Instant::now();
            let info = if opts.auto_crop {
                detect_document_quad_with_info(&img)
            } else {
                DetectionInfo {
                    quad: Quad::full_image(img.width(), img.height()),
                    detector: "disabled",
                    confidence: 1.0,
                    validation: "no_crop",
                    used_full_image: true,
                    blob_ratio: 1.0,
                    quad_area_ratio: 1.0,
                }
            };
            let detect_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let t1 = Instant::now();
            let warped = if opts.auto_crop && !info.used_full_image {
                perspective_warp(&img, &info.quad)
            } else {
                img.clone()
            };
            let warp_ms = t1.elapsed().as_secs_f64() * 1000.0;

            let t2 = Instant::now();
            let mut out = apply_filter(&warped, opts.filter);
            if opts.hd_sharpen {
                out = sharpen_hd(&out, 0.75);
            }
            if opts.rotate_degrees % 360 != 0 {
                out = rotate(&out, opts.rotate_degrees);
            }
            let filter_ms = t2.elapsed().as_secs_f64() * 1000.0;

            write_debug_bundle(droot, idx, path, &img, &warped, &out, &info)?;
            println!(
                "[{}/{}] {} ({}x{}) -> {}x{} | detector={} conf={:.2} val={} | detect={:.1}ms warp={:.1}ms filter={:.1}ms",
                idx + 1,
                inputs.len(),
                path,
                img.width(),
                img.height(),
                out.width(),
                out.height(),
                info.detector,
                info.confidence,
                info.validation,
                detect_ms,
                warp_ms,
                filter_ms,
            );
            out
        } else {
            let res = scan_image(&img, &opts);
            println!(
                "[{}/{}] {} -> {}x{} | detect={:.1}ms warp={:.1}ms filter={:.1}ms",
                idx + 1,
                inputs.len(),
                path,
                res.image.width(),
                res.image.height(),
                res.detect_time.as_secs_f64() * 1000.0,
                res.warp_time.as_secs_f64() * 1000.0,
                res.filter_time.as_secs_f64() * 1000.0,
            );
            res.image
        };

        if let Some(dir) = &save_dir {
            let p = dir.join(format!("page_{:03}.png", idx + 1));
            final_img.save(&p)?;
        }
        pages.push(final_img);
    }

    if id_card_mode && pages.len() >= 2 {
        let combined = compose_id_card_a4(&pages[0], &pages[1], 1654);
        pages = vec![combined];
    } else if let Some(cols) = collage_cols {
        let combined = compose_collage(&pages, cols, 600, 24);
        pages = vec![combined];
    }

    let t_pdf = Instant::now();
    let file = File::create(&out_pdf)?;
    let mut writer = BufWriter::new(file);
    write_images_pdf(&mut writer, &pages, quality)?;
    drop(writer);

    let size_kb = fs::metadata(&out_pdf)?.len() as f64 / 1024.0;
    println!(
        "Done: {} ({:.1} KB, {} page(s)) | pdf={:.1}ms total={:.1}ms",
        out_pdf.display(),
        size_kb,
        pages.len(),
        t_pdf.elapsed().as_secs_f64() * 1000.0,
        total_start.elapsed().as_secs_f64() * 1000.0,
    );
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        process::exit(1);
    }
}
