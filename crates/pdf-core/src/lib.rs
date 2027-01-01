use image::{codecs::jpeg::JpegEncoder, RgbImage};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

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

/// Writes a PDF directly from already-encoded JPEG byte slices `(width, height, jpeg_bytes)`.
/// Zero re-decoding, zero re-encoding, minimal RAM — ideal for mobile PDF export.
pub fn write_jpegs_pdf<W: Write>(writer: &mut W, pages: &[(u32, u32, Vec<u8>)]) -> io::Result<()> {
    if pages.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at least one page is required",
        ));
    }

    let mut buf = Vec::<u8>::with_capacity(pages.iter().map(|e| e.2.len() + 512).sum());
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let total_objs = 2 + pages.len() * 3;
    let mut offsets = vec![0usize; total_objs + 1];

    offsets[1] = buf.len();
    buf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    offsets[2] = buf.len();
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 5 + i * 3)).collect();
    let pages_obj = format!(
        "2 0 obj\n<< /Type /Pages /Kids [{}] /Count {} >>\nendobj\n",
        kids.join(" "),
        pages.len()
    );
    buf.extend_from_slice(pages_obj.as_bytes());

    for (i, (iw, ih, jpg)) in pages.iter().enumerate() {
        let img_id = 3 + i * 3;
        let content_id = 4 + i * 3;
        let page_id = 5 + i * 3;

        let (page_w, page_h) = if iw >= ih {
            (841.89f32, 595.28f32)
        } else {
            (595.28f32, 841.89f32)
        };
        let scale = (page_w / (*iw).max(1) as f32).min(page_h / (*ih).max(1) as f32);
        let draw_w = *iw as f32 * scale;
        let draw_h = *ih as f32 * scale;
        let tx = (page_w - draw_w) * 0.5;
        let ty = (page_h - draw_h) * 0.5;

        offsets[img_id] = buf.len();
        let img_header = format!(
            "{img_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpg.len()
        );
        buf.extend_from_slice(img_header.as_bytes());
        buf.extend_from_slice(jpg);
        buf.extend_from_slice(b"\nendstream\nendobj\n");

        let content = format!("q\n{draw_w:.2} 0 0 {draw_h:.2} {tx:.2} {ty:.2} cm\n/Im0 Do\nQ\n");
        offsets[content_id] = buf.len();
        let content_obj = format!(
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
            content.len()
        );
        buf.extend_from_slice(content_obj.as_bytes());

        offsets[page_id] = buf.len();
        let page_obj = format!(
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {content_id} 0 R >>\nendobj\n"
        );
        buf.extend_from_slice(page_obj.as_bytes());
    }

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

    writer.write_all(&buf)?;
    writer.flush()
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
    write_jpegs_pdf(writer, &encoded)
}

/// Merges multiple existing PDF files into a single output PDF file.
pub fn merge_pdfs<P: AsRef<Path>>(inputs: &[P], output: P) -> io::Result<()> {
    if inputs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at least one input PDF is required",
        ));
    }

    let mut max_id = 1u32;
    let mut documents_pages: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut documents_objects: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut document = Document::with_version("1.5");

    for path in inputs {
        let mut doc = Document::load(path.as_ref())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;

        for (_, object_id) in doc.get_pages() {
            if let Ok(obj) = doc.get_object(object_id) {
                documents_pages.insert(object_id, obj.clone());
            }
        }
        documents_objects.extend(doc.objects);
    }

    let mut catalog_object: Option<(ObjectId, Object)> = None;
    let mut pages_object: Option<(ObjectId, Object)> = None;

    for (object_id, object) in documents_objects {
        match object.type_name().unwrap_or("") {
            "Catalog" => {
                catalog_object = Some((
                    if let Some((id, _)) = catalog_object { id } else { object_id },
                    object,
                ));
            }
            "Pages" => {
                if let Ok(dictionary) = object.as_dict() {
                    let mut dictionary = dictionary.clone();
                    if let Some((_, ref existing)) = pages_object {
                        if let Ok(old_dict) = existing.as_dict() {
                            dictionary.extend(old_dict);
                        }
                    }
                    pages_object = Some((
                        if let Some((id, _)) = pages_object { id } else { object_id },
                        Object::Dictionary(dictionary),
                    ));
                }
            }
            "Page" | "Outlines" | "Outline" => {}
            _ => {
                document.objects.insert(object_id, object);
            }
        }
    }

    let Some((pages_id, pages_obj)) = pages_object else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Pages root not found"));
    };
    let Some((catalog_id, catalog_obj)) = catalog_object else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Catalog root not found"));
    };

    for (object_id, object) in &documents_pages {
        if let Ok(dictionary) = object.as_dict() {
            let mut dictionary = dictionary.clone();
            dictionary.set("Parent", pages_id);
            document.objects.insert(*object_id, Object::Dictionary(dictionary));
        }
    }

    if let Ok(dictionary) = pages_obj.as_dict() {
        let mut dictionary = dictionary.clone();
        dictionary.set("Count", documents_pages.len() as u32);
        dictionary.set(
            "Kids",
            documents_pages
                .keys()
                .map(|id| Object::Reference(*id))
                .collect::<Vec<_>>(),
        );
        document.objects.insert(pages_id, Object::Dictionary(dictionary));
    }

    if let Ok(dictionary) = catalog_obj.as_dict() {
        let mut dictionary = dictionary.clone();
        dictionary.set("Pages", pages_id);
        dictionary.remove(b"Outlines");
        document.objects.insert(catalog_id, Object::Dictionary(dictionary));
    } else {
        let mut dict = Dictionary::new();
        dict.set("Type", "Catalog");
        dict.set("Pages", pages_id);
        document.objects.insert(catalog_id, Object::Dictionary(dict));
    }

    document.trailer.set("Root", catalog_id);
    document.max_id = document.objects.keys().map(|(id, _)| *id).max().unwrap_or(1);
    document.renumber_objects();
    document.adjust_zero_pages();

    document
        .save(output.as_ref())
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
    Ok(())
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

    #[test]
    fn merges_two_generated_pdfs_into_two_pages() {
        let img1 = RgbImage::from_pixel(64, 64, Rgb([255, 255, 255]));
        let img2 = RgbImage::from_pixel(64, 64, Rgb([200, 200, 200]));
        let p1 = std::env::temp_dir().join("fastscan_merge_t1.pdf");
        let p2 = std::env::temp_dir().join("fastscan_merge_t2.pdf");
        let out = std::env::temp_dir().join("fastscan_merge_out.pdf");

        let mut b1 = Vec::new();
        let mut b2 = Vec::new();
        write_images_pdf(&mut b1, &[img1], 80).unwrap();
        write_images_pdf(&mut b2, &[img2], 80).unwrap();
        std::fs::write(&p1, b1).unwrap();
        std::fs::write(&p2, b2).unwrap();

        merge_pdfs(&[&p1, &p2], &out).unwrap();
        let merged = Document::load(&out).unwrap();
        assert_eq!(merged.get_pages().len(), 2);

        let _ = std::fs::remove_file(p1);
        let _ = std::fs::remove_file(p2);
        let _ = std::fs::remove_file(out);
    }
}
