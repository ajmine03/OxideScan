use jni::objects::{JByteArray, JClass, JFloatArray, JObjectArray, JString};
use jni::sys::{jboolean, jbyteArray, jfloatArray, jint, jstring, JNI_TRUE};
use jni::JNIEnv;
use pdf_core::{encode_jpeg, merge_pdfs, write_images_pdf, write_jpegs_pdf};
use scanner_core::{
    compose_collage, compose_id_card_a4, decode_oriented_rgb, detect_document_quad, mosaic_rect,
    redact_rect, scan_image, stamp_overlay, FilterMode, Point, Quad, Rect, ScanOptions,
};
use std::fs::File;
use std::io::BufWriter;

#[cfg(target_os = "android")]
fn log_jni_error(msg: &str) {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};

    extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    const ANDROID_LOG_ERROR: c_int = 6;
    if let (Ok(tag), Ok(text)) = (CString::new("OxideScanDebug"), CString::new(msg)) {
        // SAFETY: tag and text are valid NUL-terminated C strings alive for this call.
        unsafe {
            __android_log_write(ANDROID_LOG_ERROR, tag.as_ptr(), text.as_ptr());
        }
    }
}

#[cfg(not(target_os = "android"))]
fn log_jni_error(msg: &str) {
    eprintln!("[OxideScanDebug] {msg}");
}

fn sniff_image_format(bytes: &[u8]) -> &'static str {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return "jpeg";
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return "png";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "webp";
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return match &bytes[8..12] {
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1" => {
                "heic/heif"
            }
            b"avif" | b"avis" => "avif",
            _ => "isobmff",
        };
    }
    "unknown"
}

fn hex_head(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

fn filter_from_code(code: jint) -> FilterMode {
    match code {
        0 => FilterMode::Original,
        1 => FilterMode::Grayscale,
        2 => FilterMode::BlackWhite,
        3 => FilterMode::MagicColor,
        4 => FilterMode::Lighten,
        5 => FilterMode::Auto,
        _ => FilterMode::Auto,
    }
}

/// Processes raw image bytes (JPEG/PNG/WebP) and returns enhanced JPEG bytes.
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_scanImageToJpeg(
    env: JNIEnv,
    _class: JClass,
    input_bytes: JByteArray,
    auto_crop: jboolean,
    filter_code: jint,
    rotate_deg: jint,
    hd_sharpen: jboolean,
    quality: jint,
) -> jbyteArray {
    let bytes = match env.convert_byte_array(input_bytes) {
        Ok(b) => b,
        Err(e) => {
            log_jni_error(&format!("scanImageToJpeg: convert_byte_array failed: {e}"));
            return std::ptr::null_mut();
        }
    };

    let fmt = sniff_image_format(&bytes);
    let img = match decode_oriented_rgb(&bytes) {
        Ok(i) => i,
        Err(e) => {
            log_jni_error(&format!(
                "scanImageToJpeg: decode failed fmt={fmt} len={} head={}: {e}",
                bytes.len(),
                hex_head(&bytes)
            ));
            return std::ptr::null_mut();
        }
    };

    let opts = ScanOptions {
        auto_crop: auto_crop == JNI_TRUE,
        filter: filter_from_code(filter_code),
        manual_quad: None,
        rotate_degrees: rotate_deg.max(0) as u32,
        hd_sharpen: hd_sharpen == JNI_TRUE,
    };

    let res = scan_image(&img, &opts);
    let q = quality.clamp(1, 100) as u8;
    let jpg = match encode_jpeg(&res.image, q) {
        Ok(j) => j,
        Err(e) => {
            log_jni_error(&format!(
                "scanImageToJpeg: encode failed {}x{} q={q}: {e}",
                res.image.width(),
                res.image.height()
            ));
            return std::ptr::null_mut();
        }
    };

    match env.byte_array_from_slice(&jpg) {
        Ok(arr) => arr.into_raw(),
        Err(e) => {
            log_jni_error(&format!(
                "scanImageToJpeg: byte_array_from_slice failed jpg_len={}: {e}",
                jpg.len()
            ));
            std::ptr::null_mut()
        }
    }
}

/// Detects the 4 document corners as normalized coordinates [tlx, tly, trx, try, brx, bry, blx, bly] in 0..1.
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_detectDocumentQuad(
    env: JNIEnv,
    _class: JClass,
    input_bytes: JByteArray,
) -> jfloatArray {
    let bytes = match env.convert_byte_array(input_bytes) {
        Ok(b) => b,
        Err(e) => {
            log_jni_error(&format!("detectDocumentQuad: convert_byte_array failed: {e}"));
            return std::ptr::null_mut();
        }
    };
    let fmt = sniff_image_format(&bytes);
    let rgb = match decode_oriented_rgb(&bytes) {
        Ok(i) => i,
        Err(e) => {
            log_jni_error(&format!(
                "detectDocumentQuad: decode failed fmt={fmt} len={} head={}: {e}",
                bytes.len(),
                hex_head(&bytes)
            ));
            return std::ptr::null_mut();
        }
    };
    let w = rgb.width().max(1) as f32;
    let h = rgb.height().max(1) as f32;
    let q = detect_document_quad(&rgb);
    let coords = [
        q.tl.x / w, q.tl.y / h,
        q.tr.x / w, q.tr.y / h,
        q.br.x / w, q.br.y / h,
        q.bl.x / w, q.bl.y / h,
    ];
    let out = match env.new_float_array(8) {
        Ok(a) => a,
        Err(e) => {
            log_jni_error(&format!("detectDocumentQuad: new_float_array failed: {e}"));
            return std::ptr::null_mut();
        }
    };
    if let Err(e) = env.set_float_array_region(&out, 0, &coords) {
        log_jni_error(&format!("detectDocumentQuad: set_float_array_region failed: {e}"));
        return std::ptr::null_mut();
    }
    out.into_raw()
}

/// Scans an image using user-adjusted normalized quad corners [tlx, tly, trx, try, brx, bry, blx, bly].
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_scanImageWithQuad(
    env: JNIEnv,
    _class: JClass,
    input_bytes: JByteArray,
    quad_norm: JFloatArray,
    filter_code: jint,
    rotate_deg: jint,
    hd_sharpen: jboolean,
    quality: jint,
) -> jbyteArray {
    let bytes = match env.convert_byte_array(input_bytes) {
        Ok(b) => b,
        Err(e) => {
            log_jni_error(&format!("scanImageWithQuad: convert_byte_array failed: {e}"));
            return std::ptr::null_mut();
        }
    };
    let mut coords = [0f32; 8];
    if let Err(e) = env.get_float_array_region(&quad_norm, 0, &mut coords) {
        log_jni_error(&format!("scanImageWithQuad: get_float_array_region failed: {e}"));
        return std::ptr::null_mut();
    }
    let fmt = sniff_image_format(&bytes);
    let rgb = match decode_oriented_rgb(&bytes) {
        Ok(i) => i,
        Err(e) => {
            log_jni_error(&format!(
                "scanImageWithQuad: decode failed fmt={fmt} len={} head={}: {e}",
                bytes.len(),
                hex_head(&bytes)
            ));
            return std::ptr::null_mut();
        }
    };
    let w = rgb.width().max(1) as f32;
    let h = rgb.height().max(1) as f32;
    let quad = Quad::from_points([
        Point::new(coords[0].clamp(0.0, 1.0) * w, coords[1].clamp(0.0, 1.0) * h),
        Point::new(coords[2].clamp(0.0, 1.0) * w, coords[3].clamp(0.0, 1.0) * h),
        Point::new(coords[4].clamp(0.0, 1.0) * w, coords[5].clamp(0.0, 1.0) * h),
        Point::new(coords[6].clamp(0.0, 1.0) * w, coords[7].clamp(0.0, 1.0) * h),
    ]);
    let opts = ScanOptions {
        auto_crop: false,
        filter: filter_from_code(filter_code),
        manual_quad: Some(quad),
        rotate_degrees: rotate_deg.max(0) as u32,
        hd_sharpen: hd_sharpen == JNI_TRUE,
    };
    let res = scan_image(&rgb, &opts);
    let q = quality.clamp(1, 100) as u8;
    let jpg = match encode_jpeg(&res.image, q) {
        Ok(j) => j,
        Err(e) => {
            log_jni_error(&format!(
                "scanImageWithQuad: encode failed {}x{} q={q}: {e}",
                res.image.width(),
                res.image.height()
            ));
            return std::ptr::null_mut();
        }
    };
    match env.byte_array_from_slice(&jpg) {
        Ok(arr) => arr.into_raw(),
        Err(e) => {
            log_jni_error(&format!(
                "scanImageWithQuad: byte_array_from_slice failed jpg_len={}: {e}",
                jpg.len()
            ));
            std::ptr::null_mut()
        }
    }
}

/// Permanently burns a blackout redaction or mosaic blur box (normalized x,y,w,h in 0..1).
/// `mode == 0` -> solid black redaction, `mode == 1` -> pixel mosaic blur.
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_applyPrivacyRect(
    env: JNIEnv,
    _class: JClass,
    input_bytes: JByteArray,
    x_norm: f32,
    y_norm: f32,
    w_norm: f32,
    h_norm: f32,
    mode: jint,
    block_size: jint,
    quality: jint,
) -> jbyteArray {
    let Ok(bytes) = env.convert_byte_array(input_bytes) else {
        return std::ptr::null_mut();
    };
    let Ok(mut rgb) = decode_oriented_rgb(&bytes) else {
        return std::ptr::null_mut();
    };
    let iw = rgb.width() as f32;
    let ih = rgb.height() as f32;
    let rect = Rect::new(
        (x_norm.clamp(0.0, 1.0) * iw).round() as u32,
        (y_norm.clamp(0.0, 1.0) * ih).round() as u32,
        (w_norm.clamp(0.0, 1.0) * iw).round() as u32,
        (h_norm.clamp(0.0, 1.0) * ih).round() as u32,
    );
    if mode == 1 {
        mosaic_rect(&mut rgb, rect, block_size.max(4) as u32);
    } else {
        redact_rect(&mut rgb, rect, [0, 0, 0]);
    }
    let Ok(jpg) = encode_jpeg(&rgb, quality.clamp(1, 100) as u8) else {
        return std::ptr::null_mut();
    };
    match env.byte_array_from_slice(&jpg) {
        Ok(arr) => arr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Alpha-blends a transparent PNG signature/stamp onto the base image at normalized (x, y).
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_stampSignatureOnJpeg(
    env: JNIEnv,
    _class: JClass,
    base_bytes: JByteArray,
    signature_png: JByteArray,
    x_norm: f32,
    y_norm: f32,
    opacity: f32,
    quality: jint,
) -> jbyteArray {
    let (Ok(bb), Ok(sb)) = (
        env.convert_byte_array(base_bytes),
        env.convert_byte_array(signature_png),
    ) else {
        return std::ptr::null_mut();
    };
    let (Ok(mut base), Ok(sig_img)) = (decode_oriented_rgb(&bb), image::load_from_memory(&sb))
    else {
        return std::ptr::null_mut();
    };
    let sig = sig_img.to_rgba8();
    let x = (x_norm.clamp(0.0, 1.0) * base.width() as f32).round() as i64;
    let y = (y_norm.clamp(0.0, 1.0) * base.height() as f32).round() as i64;
    stamp_overlay(&mut base, &sig, x, y, opacity);
    let Ok(jpg) = encode_jpeg(&base, quality.clamp(1, 100) as u8) else {
        return std::ptr::null_mut();
    };
    match env.byte_array_from_slice(&jpg) {
        Ok(arr) => arr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_composeIdCardA4(
    env: JNIEnv,
    _class: JClass,
    front_bytes: JByteArray,
    back_bytes: JByteArray,
    quality: jint,
) -> jbyteArray {
    let (Ok(fb), Ok(bb)) = (
        env.convert_byte_array(front_bytes),
        env.convert_byte_array(back_bytes),
    ) else {
        return std::ptr::null_mut();
    };
    let (Ok(front), Ok(back)) = (decode_oriented_rgb(&fb), decode_oriented_rgb(&bb)) else {
        return std::ptr::null_mut();
    };
    let a4 = compose_id_card_a4(&front, &back, 1654);
    let jpg = match encode_jpeg(&a4, quality.clamp(1, 100) as u8) {
        Ok(j) => j,
        Err(_) => return std::ptr::null_mut(),
    };
    match env.byte_array_from_slice(&jpg) {
        Ok(arr) => arr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Exports multiple image file paths into a single compressed PDF file.
/// Returns an empty string on success, or an error message on failure.
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_exportImagesToPdf(
    mut env: JNIEnv,
    _class: JClass,
    image_paths: JObjectArray,
    output_path: JString,
    quality: jint,
) -> jstring {
    let make_err = |env: &JNIEnv, msg: &str| -> jstring {
        env.new_string(msg)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut())
    };

    let out_path: String = match env.get_string(&output_path) {
        Ok(s) => s.into(),
        Err(e) => return make_err(&env, &format!("invalid output path: {e}")),
    };

    let len = match env.get_array_length(&image_paths) {
        Ok(l) => l,
        Err(e) => return make_err(&env, &format!("invalid paths array: {e}")),
    };

    let mut jpeg_pages: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(len.max(0) as usize);
    let mut raw_pages = Vec::new();
    let mut all_jpeg = true;
    for i in 0..len {
        let obj = match env.get_object_array_element(&image_paths, i) {
            Ok(o) => o,
            Err(e) => return make_err(&env, &format!("failed reading path[{i}]: {e}")),
        };
        let jstr = JString::from(obj);
        let p: String = match env.get_string(&jstr) {
            Ok(s) => s.into(),
            Err(e) => return make_err(&env, &format!("invalid utf8 path[{i}]: {e}")),
        };
        // Fast path: read dimensions only + embed existing JPEG bytes directly (tiny RAM!)
        let is_jpg = p.to_lowercase().ends_with(".jpg") || p.to_lowercase().ends_with(".jpeg");
        if is_jpg && all_jpeg {
            match (image::image_dimensions(&p), std::fs::read(&p)) {
                (Ok((w, h)), Ok(bytes)) if bytes.starts_with(&[0xFF, 0xD8]) => {
                    jpeg_pages.push((w, h, bytes));
                    continue;
                }
                _ => {
                    all_jpeg = false;
                }
            }
        } else {
            all_jpeg = false;
        }
        match image::open(&p) {
            Ok(img) => raw_pages.push(img.to_rgb8()),
            Err(e) => return make_err(&env, &format!("failed opening {p}: {e}")),
        }
    }

    let file = match File::create(&out_path) {
        Ok(f) => f,
        Err(e) => return make_err(&env, &format!("failed creating pdf: {e}")),
    };
    let mut writer = BufWriter::new(file);
    let write_res = if all_jpeg && !jpeg_pages.is_empty() {
        write_jpegs_pdf(&mut writer, &jpeg_pages)
    } else {
        // Fallback: if some paths were JPEG fast-pathed before a non-JPEG, decode them too
        for (_, _, jpg) in jpeg_pages {
            if let Ok(img) = image::load_from_memory(&jpg) {
                raw_pages.push(img.to_rgb8());
            }
        }
        write_images_pdf(&mut writer, &raw_pages, quality.clamp(1, 100) as u8)
    };
    if let Err(e) = write_res {
        return make_err(&env, &format!("failed writing pdf: {e}"));
    }

    make_err(&env, "")
}

/// Merges multiple existing PDF files into one output PDF.
/// Returns an empty string on success, or an error message on failure.
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_mergePdfs(
    mut env: JNIEnv,
    _class: JClass,
    pdf_paths: JObjectArray,
    output_path: JString,
) -> jstring {
    let make_err = |env: &JNIEnv, msg: &str| -> jstring {
        env.new_string(msg)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut())
    };

    let out_path: String = match env.get_string(&output_path) {
        Ok(s) => s.into(),
        Err(e) => return make_err(&env, &format!("invalid output path: {e}")),
    };
    let len = match env.get_array_length(&pdf_paths) {
        Ok(l) => l,
        Err(e) => return make_err(&env, &format!("invalid pdf_paths array: {e}")),
    };
    let mut inputs = Vec::with_capacity(len.max(0) as usize);
    for i in 0..len {
        let Ok(obj) = env.get_object_array_element(&pdf_paths, i) else {
            return make_err(&env, &format!("failed reading pdf_paths[{i}]"));
        };
        let jstr = JString::from(obj);
        let Ok(p) = env.get_string(&jstr) else {
            return make_err(&env, &format!("invalid utf8 pdf_paths[{i}]"));
        };
        inputs.push(String::from(p));
    }
    if let Err(e) = merge_pdfs(&inputs, out_path) {
        return make_err(&env, &format!("merge failed: {e}"));
    }
    make_err(&env, "")
}

/// Arranges multiple image files into a single grid collage JPEG.
#[no_mangle]
pub extern "system" fn Java_com_fastscan_app_native_FastScanNative_composeCollageToJpeg(
    mut env: JNIEnv,
    _class: JClass,
    image_paths: JObjectArray,
    cols: jint,
    quality: jint,
) -> jbyteArray {
    let len = match env.get_array_length(&image_paths) {
        Ok(l) => l,
        Err(_) => return std::ptr::null_mut(),
    };
    let mut imgs = Vec::with_capacity(len.max(0) as usize);
    for i in 0..len {
        let Ok(obj) = env.get_object_array_element(&image_paths, i) else {
            continue;
        };
        let jstr = JString::from(obj);
        let Ok(p) = env.get_string(&jstr) else {
            continue;
        };
        let path: String = p.into();
        if let Ok(img) = image::open(&path) {
            imgs.push(img.to_rgb8());
        }
    }
    if imgs.is_empty() {
        return std::ptr::null_mut();
    }
    let collage = compose_collage(&imgs, cols.max(1) as u32, 600, 24);
    let Ok(jpg) = encode_jpeg(&collage, quality.clamp(1, 100) as u8) else {
        return std::ptr::null_mut();
    };
    match env.byte_array_from_slice(&jpg) {
        Ok(arr) => arr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}
