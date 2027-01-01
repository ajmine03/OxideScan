use image::{codecs::jpeg::JpegEncoder, RgbImage};
use std::io::{self, Write};

/// Ready-to-use PDF size/quality presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompressionPreset {
    /// Crisp archival quality (JPEG q=90)
    High,
    /// Good quality & small size (JPEG q=78)
    #[default]
    Balanced,
    /// Smallest file for email/chat sharing (JPEG q=52)
    Compact,
}

impl CompressionPreset {
    pub const fn jpeg_quality(self) -> u8 {
        match self {
            Self::High => 90,
            Self::Balanced => 78,
            Self::Compact => 52,
        }
    }
}

/// Writes a PDF using a named compression preset.
pub fn write_images_pdf_with_preset<W: Write>(
    writer: &mut W,
    pages: &[RgbImage],
    preset: CompressionPreset,
) -> io::Result<()> {
    write_images_pdf(writer, pages, preset.jpeg_quality())
}

/// Encodes an RGB image into JPEG bytes with the given quality (1..=100).
pub fn encode_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>, image::ImageError> {
    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    enc.encode_image(img)?;
    Ok(out)
}

/// Writes a multi-page PDF 1.4 directly from RGB images using embedded JPEG streams.
///
/// Zero external PDF crate bloat; each page is fitted cleanly onto an A4 portrait/landscape
/// page (595.28 x 841.89 pt) while preserving aspect ratio.
pub fn write_images_pdf<W: Write>(
    writer: &mut W,
    pages: &[RgbImage],
    jpeg_quality: u8,
) -> io::Result<()> {
    if pages.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at least one page is required",
        ));
    }

    let mut encoded = Vec::with_capacity(pages.len());
    for img in pages {
        let jpg = encode_jpeg(img, jpeg_quality)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
        encoded.push((img.width(), img.height(), jpg));
    }

    let mut buf = Vec::<u8>::with_capacity(encoded.iter().map(|e| e.2.len() + 512).sum());
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    // Object numbering:
    // 1: Catalog
    // 2: Pages
    // For each page i (0..n):
    //   img_id     = 3 + i * 3
    //   content_id = 4 + i * 3
    //   page_id    = 5 + i * 3
    let total_objs = 2 + pages.len() * 3;
    let mut offsets = vec![0usize; total_objs + 1];

    // 1: Catalog
    offsets[1] = buf.len();
    buf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // 2: Pages
    offsets[2] = buf.len();
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 5 + i * 3)).collect();
    let pages_obj = format!(
        "2 0 obj\n<< /Type /Pages /Kids [{}] /Count {} >>\nendobj\n",
        kids.join(" "),
        pages.len()
    );
    buf.extend_from_slice(pages_obj.as_bytes());

    for (i, (iw, ih, jpg)) in encoded.iter().enumerate() {
        let img_id = 3 + i * 3;
        let content_id = 4 + i * 3;
        let page_id = 5 + i * 3;

        // Pick A4 portrait or landscape to match image orientation
        let (page_w, page_h) = if iw >= ih {
            (841.89f32, 595.28f32)
        } else {
            (595.28f32, 841.89f32)
        };
        let scale = (page_w / *iw as f32).min(page_h / *ih as f32);
        let draw_w = *iw as f32 * scale;
        let draw_h = *ih as f32 * scale;
        let tx = (page_w - draw_w) * 0.5;
        let ty = (page_h - draw_h) * 0.5;

        // Image XObject
        offsets[img_id] = buf.len();
        let img_header = format!(
            "{img_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpg.len()
        );
        buf.extend_from_slice(img_header.as_bytes());
        buf.extend_from_slice(jpg);
        buf.extend_from_slice(b"\nendstream\nendobj\n");

        // Page content stream
        let content = format!("q\n{draw_w:.2} 0 0 {draw_h:.2} {tx:.2} {ty:.2} cm\n/Im0 Do\nQ\n");
        offsets[content_id] = buf.len();
        let content_obj = format!(
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
            content.len()
        );
        buf.extend_from_slice(content_obj.as_bytes());

        // Page object
        offsets[page_id] = buf.len();
        let page_obj = format!(
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {content_id} 0 R >>\nendobj\n"
        );
        buf.extend_from_slice(page_obj.as_bytes());
    }

    // Cross-reference table
    let xref_pos = buf.len();
    buf.extend_from_slice(format!("xref\n0 {}\n", total_objs + 1).as_bytes());
    buf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets[1..] {
        buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }

    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
        total_objs + 1
    );
    buf.extend_from_slice(trailer.as_bytes());

    writer.write_all(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn generates_valid_pdf_header_and_eof() {
        let img = RgbImage::from_pixel(64, 64, Rgb([255, 255, 255]));
        let mut pdf = Vec::new();
        write_images_pdf(&mut pdf, &[img], 80).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert!(pdf.windows(b"/DCTDecode".len()).any(|w| w == b"/DCTDecode"));
    }

    #[test]
    fn compact_preset_is_smaller_than_high_on_detailed_image() {
        let img = RgbImage::from_fn(200, 200, |x, y| {
            let v = ((x * 37 + y * 91) % 255) as u8;
            Rgb([v, v.wrapping_mul(3), 255 - v])
        });
        let mut high = Vec::new();
        let mut compact = Vec::new();
        write_images_pdf_with_preset(&mut high, &[img.clone()], CompressionPreset::High).unwrap();
        write_images_pdf_with_preset(&mut compact, &[img], CompressionPreset::Compact).unwrap();
        assert!(compact.len() < high.len());
    }
}
