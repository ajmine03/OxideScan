use jni::objects::{JByteArray, JClass, JObjectArray, JString};
use jni::sys::{jboolean, jbyteArray, jint, jstring, JNI_TRUE};
use jni::JNIEnv;
use pdf_core::{encode_jpeg, write_images_pdf};
use scanner_core::{
    compose_collage, compose_id_card_a4, scan_image, FilterMode, ScanOptions,
};
use std::fs::File;
use std::io::BufWriter;

fn filter_from_code(code: jint) -> FilterMode {
    match code {
        0 => FilterMode::Original,
        1 => FilterMode::Grayscale,
        2 => FilterMode::BlackWhite,
        3 => FilterMode::MagicColor,
        4 => FilterMode::Lighten,
        _ => FilterMode::BlackWhite,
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
        Err(_) => return std::ptr::null_mut(),
    };

    let img = match image::load_from_memory(&bytes) {
        Ok(i) => i.to_rgb8(),
        Err(_) => return std::ptr::null_mut(),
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
        Err(_) => return std::ptr::null_mut(),
    };

    match env.byte_array_from_slice(&jpg) {
        Ok(arr) => arr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Combines front & back ID card images onto a single A4 JPEG page.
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
    let (Ok(front), Ok(back)) = (image::load_from_memory(&fb), image::load_from_memory(&bb)) else {
        return std::ptr::null_mut();
    };
    let a4 = compose_id_card_a4(&front.to_rgb8(), &back.to_rgb8(), 1654);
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

    let mut pages = Vec::with_capacity(len.max(0) as usize);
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
        match image::open(&p) {
            Ok(img) => pages.push(img.to_rgb8()),
            Err(e) => return make_err(&env, &format!("failed opening {p}: {e}")),
        }
    }

    let file = match File::create(&out_path) {
        Ok(f) => f,
        Err(e) => return make_err(&env, &format!("failed creating pdf: {e}")),
    };
    let mut writer = BufWriter::new(file);
    if let Err(e) = write_images_pdf(&mut writer, &pages, quality.clamp(1, 100) as u8) {
        return make_err(&env, &format!("failed writing pdf: {e}"));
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
