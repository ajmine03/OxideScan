use image::{imageops, RgbImage};

/// Reads the EXIF Orientation tag (0x0112) from a JPEG byte slice if present.
/// Returns 1..=8 (defaults to 1 = normal when absent or non-JPEG).
pub fn read_jpeg_exif_orientation(bytes: &[u8]) -> u16 {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return 1;
    }
    let mut i = 2usize;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return 1;
        }
        let marker = bytes[i + 1];
        i += 2;
        if marker == 0xD9 || marker == 0xDA {
            break; // EOI or SOS
        }
        if marker == 0x00 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        let seg = &bytes[i + 2..i + seg_len];
        if marker == 0xE1 && seg.len() > 14 && &seg[0..6] == b"Exif\0\0" {
            let tiff = &seg[6..];
            let le = match &tiff[0..2] {
                b"II" => true,
                b"MM" => false,
                _ => return 1,
            };
            let read_u16 = |off: usize| -> Option<u16> {
                let s = tiff.get(off..off + 2)?;
                Some(if le {
                    u16::from_le_bytes([s[0], s[1]])
                } else {
                    u16::from_be_bytes([s[0], s[1]])
                })
            };
            let read_u32 = |off: usize| -> Option<u32> {
                let s = tiff.get(off..off + 4)?;
                Some(if le {
                    u32::from_le_bytes([s[0], s[1], s[2], s[3]])
                } else {
                    u32::from_be_bytes([s[0], s[1], s[2], s[3]])
                })
            };
            let Some(ifd_off) = read_u32(4).map(|v| v as usize) else {
                return 1;
            };
            let Some(count) = read_u16(ifd_off).map(|v| v as usize) else {
                return 1;
            };
            for idx in 0..count {
                let entry = ifd_off + 2 + idx * 12;
                let Some(tag) = read_u16(entry) else {
                    break;
                };
                if tag == 0x0112 {
                    return read_u16(entry + 8).unwrap_or(1);
                }
            }
            return 1;
        }
        i += seg_len;
    }
    1
}

/// Applies an EXIF orientation tag (1..=8) to an RGB image.
pub fn apply_exif_orientation(img: RgbImage, orientation: u16) -> RgbImage {
    match orientation {
        2 => imageops::flip_horizontal(&img),
        3 => imageops::rotate180(&img),
        4 => imageops::flip_vertical(&img),
        5 => imageops::flip_horizontal(&imageops::rotate90(&img)),
        6 => imageops::rotate90(&img),
        7 => imageops::flip_horizontal(&imageops::rotate270(&img)),
        8 => imageops::rotate270(&img),
        _ => img,
    }
}

/// Decodes image bytes (JPEG/PNG/WebP) and automatically applies JPEG EXIF orientation.
pub fn decode_oriented_rgb(bytes: &[u8]) -> Result<RgbImage, image::ImageError> {
    let orient = read_jpeg_exif_orientation(bytes);
    let img = image::load_from_memory(bytes)?.to_rgb8();
    Ok(apply_exif_orientation(img, orient))
}
