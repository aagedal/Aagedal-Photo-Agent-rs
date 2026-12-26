//! Minimal, zero-dependency pure-Rust PDF 1.4 document writer supporting multi-page layouts,
//! Type1 Helvetica fonts, vector primitives (rects, rounded boxes, lines), and embedded JPEG images.
//! Shared by `AnalysisPDFReportRenderer` and `RosterPDFExporter`.

use anyhow::Result;
use image::codecs::jpeg::JpegEncoder;
use image::RgbImage;

/// Standard PDF page sizes in PostScript points (72 pt = 1 inch).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(dead_code)]
pub enum PdfPageFormat {
    #[default]
    A4,
    UsLetter,
}

impl PdfPageFormat {
    pub fn size_pt(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::UsLetter => (612.0, 792.0),
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::UsLetter => "US Letter",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfFont {
    Regular,
    Bold,
    MonoBold,
}

impl PdfFont {
    fn resource_name(self) -> &'static str {
        match self {
            Self::Regular => "F1",
            Self::Bold => "F2",
            Self::MonoBold => "F3",
        }
    }
}

struct PdfImageObject {
    name: String,
    width: u32,
    height: u32,
    jpeg_bytes: Vec<u8>,
}

struct PdfPage {
    width: f32,
    height: f32,
    ops: String,
    image_indices: Vec<usize>,
}

/// Pure-Rust multi-page PDF 1.4 builder with top-left or bottom-left drawing helpers.
pub struct PdfDocument {
    title: String,
    author: String,
    creator: String,
    pages: Vec<PdfPage>,
    images: Vec<PdfImageObject>,
}

impl PdfDocument {
    pub fn new(title: impl Into<String>, author: impl Into<String>, creator: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            author: author.into(),
            creator: creator.into(),
            pages: Vec::new(),
            images: Vec::new(),
        }
    }

    pub fn add_page(&mut self, format: PdfPageFormat) -> usize {
        let (w, h) = format.size_pt();
        self.pages.push(PdfPage {
            width: w,
            height: h,
            ops: String::with_capacity(4096),
            image_indices: Vec::new(),
        });
        self.pages.len() - 1
    }

    /// Encode an `RgbImage` as JPEG and register it as a reusable PDF Image XObject.
    pub fn embed_rgb_image(&mut self, img: &RgbImage, jpeg_quality: u8) -> Result<usize> {
        let mut jpeg_bytes = Vec::new();
        let mut enc = JpegEncoder::new_with_quality(&mut jpeg_bytes, jpeg_quality.clamp(40, 98));
        enc.encode_image(img)?;
        let idx = self.images.len();
        self.images.push(PdfImageObject {
            name: format!("Im{}", idx + 1),
            width: img.width(),
            height: img.height(),
            jpeg_bytes,
        });
        Ok(idx)
    }

    /// Embed a BGRA8 buffer (converting to RGB8 and JPEG-encoding).
    pub fn embed_bgra_image(&mut self, bgra: &[u8], w: u32, h: u32, jpeg_quality: u8) -> Result<usize> {
        let mut rgb = RgbImage::new(w, h);
        for (dst, src) in rgb.as_mut().chunks_exact_mut(3).zip(bgra.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
        }
        self.embed_rgb_image(&rgb, jpeg_quality)
    }

    pub fn page_size(&self, page_idx: usize) -> (f32, f32) {
        let p = &self.pages[page_idx];
        (p.width, p.height)
    }

    /// Draw a filled rectangle. Coordinates use PDF bottom-left origin `(x, y)` with width `w`, height `h`.
    pub fn fill_rect(&mut self, page_idx: usize, x: f32, y: f32, w: f32, h: f32, rgb: (f32, f32, f32)) {
        let ops = &mut self.pages[page_idx].ops;
        ops.push_str(&format!(
            "q {:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} {:.2} re f Q\n",
            rgb.0, rgb.1, rgb.2, x, y, w, h
        ));
    }

    /// Draw a stroked rectangle outline.
    pub fn stroke_rect(
        &mut self,
        page_idx: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        line_w: f32,
        rgb: (f32, f32, f32),
    ) {
        let ops = &mut self.pages[page_idx].ops;
        ops.push_str(&format!(
            "q {:.2} w {:.3} {:.3} {:.3} RG {:.2} {:.2} {:.2} {:.2} re S Q\n",
            line_w, rgb.0, rgb.1, rgb.2, x, y, w, h
        ));
    }

    /// Draw a filled rounded rectangle (Bezier corner approximation).
    pub fn fill_rounded_rect(
        &mut self,
        page_idx: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        rgb: (f32, f32, f32),
    ) {
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
        let k = r * 0.552_284_7;
        let ops = &mut self.pages[page_idx].ops;
        ops.push_str(&format!(
            "q {:.3} {:.3} {:.3} rg \
             {:.2} {:.2} m \
             {:.2} {:.2} l \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
             {:.2} {:.2} l \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
             {:.2} {:.2} l \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
             {:.2} {:.2} l \
             {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c \
             h f Q\n",
            rgb.0, rgb.1, rgb.2,
            x + r, y,
            x + w - r, y,
            x + w - r + k, y, x + w, y + r - k, x + w, y + r,
            x + w, y + h - r,
            x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h,
            x + r, y + h,
            x + r - k, y + h, x, y + h - r + k, x, y + h - r,
            x, y + r,
            x, y + r - k, x + r - k, y, x + r, y,
        ));
    }

    /// Draw a line from `(x0, y0)` to `(x1, y1)`.
    pub fn draw_line(
        &mut self,
        page_idx: usize,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        line_w: f32,
        rgb: (f32, f32, f32),
    ) {
        let ops = &mut self.pages[page_idx].ops;
        ops.push_str(&format!(
            "q {:.2} w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l S Q\n",
            line_w, rgb.0, rgb.1, rgb.2, x0, y0, x1, y1
        ));
    }

    /// Draw a single line of text at baseline `(x, y)`.
    pub fn draw_text(
        &mut self,
        page_idx: usize,
        text: &str,
        x: f32,
        y: f32,
        font: PdfFont,
        size: f32,
        rgb: (f32, f32, f32),
    ) {
        let escaped = escape_pdf_string(text);
        let ops = &mut self.pages[page_idx].ops;
        ops.push_str(&format!(
            "q BT /{f} {size:.2} Tf {r:.3} {g:.3} {b:.3} rg 1 0 0 1 {x:.2} {y:.2} Tm ({escaped}) Tj ET Q\n",
            f = font.resource_name(),
            r = rgb.0,
            g = rgb.1,
            b = rgb.2,
        ));
    }

    /// Draw an embedded JPEG image inside rectangle `(x, y, w, h)` preserving aspect ratio (contain).
    pub fn draw_image_contain(
        &mut self,
        page_idx: usize,
        image_idx: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        let Some(img) = self.images.get(image_idx) else {
            return;
        };
        let iw = img.width.max(1) as f32;
        let ih = img.height.max(1) as f32;
        let scale = (w / iw).min(h / ih);
        let dw = iw * scale;
        let dh = ih * scale;
        let dx = x + (w - dw) * 0.5;
        let dy = y + (h - dh) * 0.5;
        let name = img.name.clone();
        let page = &mut self.pages[page_idx];
        if !page.image_indices.contains(&image_idx) {
            page.image_indices.push(image_idx);
        }
        page.ops.push_str(&format!(
            "q {dw:.2} 0 0 {dh:.2} {dx:.2} {dy:.2} cm /{name} Do Q\n"
        ));
    }

    /// Draw an embedded JPEG image filling `(x, y, w, h)` with rectangular clipping (aspect-fill).
    pub fn draw_image_cover(
        &mut self,
        page_idx: usize,
        image_idx: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        let Some(img) = self.images.get(image_idx) else {
            return;
        };
        let iw = img.width.max(1) as f32;
        let ih = img.height.max(1) as f32;
        let scale = (w / iw).max(h / ih);
        let dw = iw * scale;
        let dh = ih * scale;
        let dx = x + (w - dw) * 0.5;
        let dy = y + (h - dh) * 0.5;
        let name = img.name.clone();
        let page = &mut self.pages[page_idx];
        if !page.image_indices.contains(&image_idx) {
            page.image_indices.push(image_idx);
        }
        page.ops.push_str(&format!(
            "q {x:.2} {y:.2} {w:.2} {h:.2} re W n {dw:.2} 0 0 {dh:.2} {dx:.2} {dy:.2} cm /{name} Do Q\n"
        ));
    }

    /// Serialize the entire document to valid PDF 1.4 bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 * 1024);
        out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

        // Object IDs:
        // 1: Catalog
        // 2: Pages
        // 3: Font F1 (Helvetica)
        // 4: Font F2 (Helvetica-Bold)
        // 5: Font F3 (Courier-Bold)
        // 6: Info dict
        // 7..(7 + images.len()): Image XObjects
        // Remaining pairs: Page dict + Content stream
        let first_img_id = 7usize;
        let first_page_id = first_img_id + self.images.len();
        let mut offsets: Vec<usize> = vec![0]; // 1-indexed; slot 0 unused

        let mut write_obj = |buf: &mut Vec<u8>, id: usize, body: &[u8]| {
            while offsets.len() <= id {
                offsets.push(0);
            }
            offsets[id] = buf.len();
            buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            buf.extend_from_slice(body);
            buf.extend_from_slice(b"\nendobj\n");
        };

        // 1: Catalog
        write_obj(&mut out, 1, b"<< /Type /Catalog /Pages 2 0 R >>");

        // 2: Pages
        let kids: Vec<String> = (0..self.pages.len())
            .map(|i| format!("{} 0 R", first_page_id + i * 2))
            .collect();
        let pages_body = format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            self.pages.len()
        );
        write_obj(&mut out, 2, pages_body.as_bytes());

        // 3, 4, 5: Standard Type1 Fonts (WinAnsiEncoding handles Latin-1 Nordic characters cleanly)
        write_obj(
            &mut out,
            3,
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        );
        write_obj(
            &mut out,
            4,
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
        );
        write_obj(
            &mut out,
            5,
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>",
        );

        // 6: Info
        let info_body = format!(
            "<< /Title ({}) /Author ({}) /Creator ({}) >>",
            escape_pdf_string(&self.title),
            escape_pdf_string(&self.author),
            escape_pdf_string(&self.creator),
        );
        write_obj(&mut out, 6, info_body.as_bytes());

        // Image XObjects
        for (idx, img) in self.images.iter().enumerate() {
            let id = first_img_id + idx;
            let mut body = Vec::with_capacity(img.jpeg_bytes.len() + 256);
            body.extend_from_slice(
                format!(
                    "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                    img.width,
                    img.height,
                    img.jpeg_bytes.len()
                )
                .as_bytes(),
            );
            body.extend_from_slice(&img.jpeg_bytes);
            body.extend_from_slice(b"\nendstream");
            write_obj(&mut out, id, &body);
        }

        // Pages + Content Streams
        for (i, page) in self.pages.iter().enumerate() {
            let page_id = first_page_id + i * 2;
            let content_id = page_id + 1;
            let xobj_entries: Vec<String> = page
                .image_indices
                .iter()
                .map(|&img_idx| {
                    format!(
                        "/{} {} 0 R",
                        self.images[img_idx].name,
                        first_img_id + img_idx
                    )
                })
                .collect();
            let xobj_dict = if xobj_entries.is_empty() {
                String::new()
            } else {
                format!(" /XObject << {} >>", xobj_entries.join(" "))
            };
            let page_body = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >>{} >> /Contents {} 0 R >>",
                page.width, page.height, xobj_dict, content_id
            );
            write_obj(&mut out, page_id, page_body.as_bytes());

            let stream_bytes = page.ops.as_bytes();
            let mut stream_body = Vec::with_capacity(stream_bytes.len() + 64);
            stream_body.extend_from_slice(
                format!("<< /Length {} >>\nstream\n", stream_bytes.len()).as_bytes(),
            );
            stream_body.extend_from_slice(stream_bytes);
            stream_body.extend_from_slice(b"\nendstream");
            write_obj(&mut out, content_id, &stream_body);
        }

        let xref_offset = out.len();
        let total_objs = offsets.len();
        out.extend_from_slice(format!("xref\n0 {total_objs}\n").as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in &offsets[1..] {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {total_objs} /Root 1 0 R /Info 6 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
            )
            .as_bytes(),
        );
        out
    }
}

/// Wrap text cleanly to fit within `max_chars` per line for Helvetica layouts.
pub fn wrap_text(text: &str, max_chars: usize) -> Vec<String> {
    let limit = max_chars.max(12);
    let mut lines = Vec::new();
    for para in text.lines() {
        let trimmed = para.trim();
        if trimmed.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in trimmed.split_whitespace() {
            if current.is_empty() {
                current.push_str(word);
            } else if current.chars().count() + 1 + word.chars().count() <= limit {
                current.push(' ');
                current.push_str(word);
            } else {
                lines.push(current);
                current = word.to_string();
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Escape a UTF-8 string into WinAnsi PDF literal bytes (preserving Nordic æøåÆØÅ and ASCII).
fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\r' | '\n' | '\t' => out.push(' '),
            '•' => out.push_str("\\225"),
            '–' => out.push_str("\\226"),
            '—' => out.push_str("\\227"),
            '·' => out.push_str("\\267"),
            '°' => out.push_str("\\260"),
            '×' => out.push_str("\\327"),
            '…' => out.push_str("..."),
            c if (c as u32) >= 32 && (c as u32) <= 126 => out.push(c),
            c if (c as u32) >= 160 && (c as u32) <= 255 => {
                // Direct WinAnsi octal escape for Latin-1 (includes ÅÆØåæøéüö)
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            _ => out.push('?'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_document_writes_valid_multipage_pdf_with_embedded_jpeg() {
        let mut doc = PdfDocument::new("Forensic Test Report", "Aagedal Photo Agent", "Test");
        let img = RgbImage::from_fn(32, 24, |x, y| {
            image::Rgb([(x * 8) as u8, (y * 10) as u8, 128])
        });
        let img_idx = doc.embed_rgb_image(&img, 85).unwrap();

        let p0 = doc.add_page(PdfPageFormat::A4);
        doc.fill_rounded_rect(p0, 48.0, 740.0, 500.0, 50.0, 6.0, (0.95, 0.96, 0.97));
        doc.draw_text(
            p0,
            "Forensic Report · Ålesund 62.47°N",
            60.0,
            760.0,
            PdfFont::Bold,
            16.0,
            (0.1, 0.1, 0.12),
        );
        doc.draw_image_contain(p0, img_idx, 48.0, 500.0, 240.0, 180.0);

        let p1 = doc.add_page(PdfPageFormat::A4);
        doc.draw_text(p1, "Page 2", 48.0, 780.0, PdfFont::Regular, 12.0, (0.2, 0.2, 0.2));

        let bytes = doc.to_bytes();
        assert!(bytes.starts_with(b"%PDF-1.4\n"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/Subtype /Image"));
        assert!(text.contains("/Filter /DCTDecode"));
        assert!(text.contains("/Im1 Do"));
        assert!(text.contains("startxref"));
        assert!(text.ends_with("%%EOF\n"));
    }
}
