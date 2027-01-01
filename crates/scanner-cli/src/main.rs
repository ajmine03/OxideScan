use pdf_core::write_images_pdf;
use scanner_core::{scan_image, FilterMode, ScanOptions};
use std::env;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;
use std::process;
use std::time::Instant;

fn print_usage() {
    eprintln!(
        "fastscan — lightweight, zero-bloat Rust document scanner\n\n\
         USAGE:\n  \
           fastscan <output.pdf> <image1> [image2 ...] [OPTIONS]\n\n\
         OPTIONS:\n  \
           --filter <bw|magic|gray|lighten|orig>   Filter mode (default: bw)\n  \
           --quality <1-100>                       PDF JPEG quality (default: 82)\n  \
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

    let mut positionals = Vec::new();
    let mut filter = FilterMode::BlackWhite;
    let mut quality = 82u8;
    let mut auto_crop = true;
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
    };

    if let Some(dir) = &save_dir {
        fs::create_dir_all(dir)?;
    }

    let total_start = Instant::now();
    let mut pages = Vec::with_capacity(inputs.len());

    for (idx, path) in inputs.iter().enumerate() {
        let img = image::open(path)?.to_rgb8();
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
