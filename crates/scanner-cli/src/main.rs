use pdf_core::{merge_pdfs, write_images_pdf};
use scanner_core::{compose_collage, compose_id_card_a4, decode_oriented_rgb, scan_image, FilterMode, ScanOptions};
use std::env;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;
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
           --save-images <dir>                     Also save processed PNG pages\n"
    );
}

fn parse_filter(s: &str) -> Result<FilterMode, String> {
    match s.to_lowercase().as_str() {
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
    let mut filter = FilterMode::BlackWhite;
    let mut quality = 82u8;
    let mut auto_crop = true;
    let mut rotate_degrees = 0u32;
    let mut hd_sharpen = false;
    let mut id_card_mode = false;
    let mut collage_cols: Option<u32> = None;
    let mut save_dir: Option<PathBuf> = None;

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

    let total_start = Instant::now();
    let mut pages = Vec::with_capacity(inputs.len());

    for (idx, path) in inputs.iter().enumerate() {
        let raw = fs::read(path)?;
        let img = decode_oriented_rgb(&raw)?;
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
        if let Some(dir) = &save_dir {
            let p = dir.join(format!("page_{:03}.png", idx + 1));
            res.image.save(&p)?;
        }
        pages.push(res.image);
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
