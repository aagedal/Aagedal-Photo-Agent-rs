//! Edit › Remove All IPTC Metadata, after SwiftUI's `BrowserViewModel` remove-IPTC workflow.
//!
//! - **Image files** (`SwiftExifWriteEngine.stripIPTCAndXMP`): the embedded IPTC-IIM and the
//!   whole XMP packet go; EXIF, ICC profiles and pixels stay. RAW files are never written (they
//!   only have sidecars). Then the photo's unsaved `.photo_metadata` record is discarded.
//! - **XMP sidecars** (`XMPSidecarService.stripIPTCFromSidecarSerialized`): descriptive fields
//!   go, Camera Raw develop settings, orientation and unknown namespaces stay; a sidecar left
//!   with no develop settings is deleted.
//!
//! Writes go through the metadata write path's safeguards: SwiftUI's cross-process photo
//! reservation, the in-process photo I/O lock, a read-back check of the staged bytes and an
//! atomic replace.

use crate::metadata::{self, PhotoMetadata, alt_sidecar_xmp_path, sidecar_xmp_path};
use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};


/// What happened to one image file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStrip {
    Stripped,
    /// Nothing embedded to remove.
    Unchanged,
    /// RAW and sidecar-only formats keep their file untouched.
    SidecarOnly,
    /// The file carries Content Credentials, which a rewrite would invalidate.
    SkippedSigned,
}

/// What happened to a photo's XMP sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarStrip {
    Missing,
    /// Descriptive fields removed; develop settings kept.
    Rewritten,
    /// No develop settings remained, so the sidecar was deleted.
    Deleted,
}

/// The photo's existing XMP sidecars (`<stem>.xmp`, `<name>.xmp`).
pub fn xmp_sidecars(photo: &Path) -> Vec<PathBuf> {
    [sidecar_xmp_path(photo), alt_sidecar_xmp_path(photo)]
        .into_iter()
        .filter(|p| p != photo && p.is_file())
        .collect()
}

pub fn has_xmp_sidecar(photo: &Path) -> bool {
    !xmp_sidecars(photo).is_empty()
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// Removes embedded IPTC and XMP from an image file.
pub fn strip_image_file(photo: &Path) -> Result<FileStrip> {
    if crate::decoder::is_raw_path(photo) || crate::decoder::is_view_only_path(photo) {
        return Ok(FileStrip::SidecarOnly);
    }
    let ext = extension(photo);
    if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "tif" | "tiff") {
        return Ok(FileStrip::SidecarOnly);
    }
    // The photo's write lease (in-process lock and SwiftUI's reservation), held across the
    // read, strip and replace.
    metadata::with_photo_write_lease(photo, |_lease| {
        if metadata::file_has_embedded_c2pa(photo) {
            return Ok(FileStrip::SkippedSigned);
        }
        // New bytes mean a new hash: named develop versions follow them, as after any rewrite.
        let versions = crate::photo_versions::before_rewrite(photo);
        if matches!(ext.as_str(), "tif" | "tiff") {
            // TIFF IFDs can't be dropped byte-wise here; the TIFF writer replaces the XMP and
            // IPTC tags with empty ones.
            metadata::tiff::write_tiff_metadata(photo, &PhotoMetadata::default(), None)?;
            crate::photo_versions::after_rewrite(photo, versions);
            return Ok(FileStrip::Stripped);
        }
        let original = std::fs::read(photo).with_context(|| format!("read {}", photo.display()))?;
        let stripped = match ext.as_str() {
            "png" => strip_png(&original)?,
            "webp" => strip_webp(&original)?,
            _ => strip_jpeg(&original)?,
        };
        if stripped == original {
            return Ok(FileStrip::Unchanged);
        }
        let read_back = match ext.as_str() {
            "png" => metadata::png::parse_png_bytes(&stripped),
            "webp" => metadata::webp::parse_webp_bytes(&stripped),
            _ => metadata::jpeg::parse_jpeg_bytes(&stripped),
        }
        .context(tr!("The stripped file failed to read back; the original was left untouched."))?;
        let left = &read_back.metadata;
        if left.has_descriptive_content() || left.rating != 0 || left.color_label != metadata::ColorLabel::None {
            return Err(anyhow!(tr!("Descriptive metadata remained after stripping; the original was left untouched.")));
        }
        metadata::jpeg::atomic_write(photo, &stripped)?;
        crate::photo_versions::after_rewrite(photo, versions);
        Ok(FileStrip::Stripped)
    })
}

/// Removes descriptive metadata from the photo's XMP sidecars, keeping develop settings.
pub fn strip_sidecar(photo: &Path) -> Result<SidecarStrip> {
    let sidecars = xmp_sidecars(photo);
    if sidecars.is_empty() {
        return Ok(SidecarStrip::Missing);
    }
    let mut outcome = SidecarStrip::Deleted;
    metadata::with_photo_write_lease(photo, |_lease| -> Result<()> {
        for sidecar in sidecars {
            // An unreadable sidecar may hold another tool's develop data: leave it alone.
            let xml = std::fs::read_to_string(&sidecar)
                .with_context(|| format!("read {}", sidecar.display()))?;
            match strip_sidecar_xml(&xml) {
                Some(stripped) => {
                    metadata::jpeg::atomic_write(&sidecar, stripped.as_bytes())?;
                    outcome = SidecarStrip::Rewritten;
                }
                None => std::fs::remove_file(&sidecar)
                    .with_context(|| format!("delete {}", sidecar.display()))?,
            }
        }
        Ok(())
    })?;
    Ok(outcome)
}

/// The sidecar with only develop settings, orientation and unknown namespaces left, or `None`
/// when no develop settings remain (SwiftUI deletes the file then).
pub fn strip_sidecar_xml(xml: &str) -> Option<String> {
    let parsed = metadata::xmp::parse_xmp(xml);
    let has_develop = parsed.edits.as_ref().is_some_and(|e| !e.is_identity());
    if !has_develop {
        return None;
    }
    // `None` edits keep every existing crs:/apa: property byte for byte; orientation and other
    // namespaces the model doesn't manage are preserved too.
    Some(metadata::xmp::serialize_xmp_preserving(Some(xml), &PhotoMetadata::default(), None))
}

/// Discards the photo's unsaved `.photo_metadata` records (current, and the legacy one when it
/// names this photo), as SwiftUI's `deleteSidecarSerialized` does after a strip.
pub fn discard_metadata_records(photo: &Path) -> Result<usize> {
    metadata::with_photo_write_lease(photo, |_lease| {
        let name = photo.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let mut removed = 0;
        let current = crate::metadata_sidecar::sidecar_path(photo);
        let legacy = crate::metadata_sidecar::legacy_sidecar_path(photo);
        for record in [current.clone(), legacy].into_iter().flatten() {
            if !record.is_file() {
                continue;
            }
            let owned = current.as_ref() == Some(&record)
                || crate::sidecar_ownership::record_owner(&record).as_deref() == Some(name);
            if owned {
                std::fs::remove_file(&record).with_context(|| format!("delete {}", record.display()))?;
                removed += 1;
            }
        }
        Ok(removed)
    })
}

// ---------------------------------------------------------------------------
// Byte-level strippers
// ---------------------------------------------------------------------------

const XMP_APP1: &[u8] = metadata::xmp::XMP_APP1_HEADER;
const EXTENDED_XMP_APP1: &[u8] = metadata::xmp::EXTENDED_XMP_APP1_HEADER;
const PHOTOSHOP_3: &[u8] = metadata::iptc::PHOTOSHOP_3_HEADER;
/// Photoshop image resources that carry IPTC: IPTC-NAA and its digest.
const IPTC_RESOURCES: [u16; 2] = [0x0404, 0x0425];

/// A JPEG without its XMP (APP1, standard and extended) and IPTC (APP13 IPTC resources).
pub fn strip_jpeg(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(anyhow!("not a JPEG file"));
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&bytes[..2]);
    let mut photoshop: Vec<u8> = Vec::new();
    let mut photoshop_at: Option<usize> = None;
    let mut pos = 2usize;
    loop {
        if pos + 4 > bytes.len() || bytes[pos] != 0xFF {
            out.extend_from_slice(&bytes[pos.min(bytes.len())..]);
            break;
        }
        let marker = bytes[pos + 1];
        if marker == 0xDA || marker == 0xD9 || marker == 0xFF {
            out.extend_from_slice(&bytes[pos..]);
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            out.extend_from_slice(&bytes[pos..pos + 2]);
            pos += 2;
            continue;
        }
        let len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > bytes.len() {
            return Err(anyhow!("corrupt JPEG segment length"));
        }
        let payload = &bytes[pos + 4..pos + 2 + len];
        let segment = &bytes[pos..pos + 2 + len];
        pos += 2 + len;
        match marker {
            0xE1 if payload.starts_with(XMP_APP1) || payload.starts_with(EXTENDED_XMP_APP1) => {}
            0xED if payload.starts_with(PHOTOSHOP_3) => {
                // Multi-segment IRBs are concatenated, filtered once, then re-split.
                photoshop.extend_from_slice(&payload[PHOTOSHOP_3.len()..]);
                photoshop_at.get_or_insert(out.len());
            }
            _ => out.extend_from_slice(segment),
        }
    }
    if let Some(at) = photoshop_at {
        let kept = filter_irb(&photoshop, &IPTC_RESOURCES);
        if !kept.is_empty() {
            let mut segments = Vec::new();
            let max = u16::MAX as usize - 2 - PHOTOSHOP_3.len();
            for chunk in kept.chunks(max) {
                segments.extend_from_slice(&[0xFF, 0xED]);
                segments.extend_from_slice(&((chunk.len() + PHOTOSHOP_3.len() + 2) as u16).to_be_bytes());
                segments.extend_from_slice(PHOTOSHOP_3);
                segments.extend_from_slice(chunk);
            }
            out.splice(at..at, segments);
        }
    }
    Ok(out)
}

/// Photoshop image resources without the ones in `drop`.
fn filter_irb(irb: &[u8], drop: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(irb.len());
    let mut pos = 0usize;
    while pos + 12 <= irb.len() && &irb[pos..pos + 4] == b"8BIM" {
        let start = pos;
        let id = u16::from_be_bytes([irb[pos + 4], irb[pos + 5]]);
        pos += 6;
        let name_len = irb[pos] as usize;
        let mut name_total = 1 + name_len;
        if name_total % 2 == 1 {
            name_total += 1;
        }
        pos += name_total;
        if pos + 4 > irb.len() {
            break;
        }
        let size = u32::from_be_bytes([irb[pos], irb[pos + 1], irb[pos + 2], irb[pos + 3]]) as usize;
        pos += 4;
        let padded = size + (size % 2);
        if pos + size > irb.len() {
            break;
        }
        let end = (pos + padded).min(irb.len());
        if !drop.contains(&id) {
            out.extend_from_slice(&irb[start..end]);
        }
        pos = end;
    }
    out
}

/// A PNG without XMP (`iTXt XML:com.adobe.xmp`) and ImageMagick-style IPTC/XMP/8BIM text
/// profiles; the `eXIf` chunk and EXIF text profiles stay.
pub fn strip_png(bytes: &[u8]) -> Result<Vec<u8>> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !bytes.starts_with(SIGNATURE) {
        return Err(anyhow!("not a PNG file"));
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(SIGNATURE);
    let mut pos = SIGNATURE.len();
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        let end = pos + 12 + len;
        if end > bytes.len() {
            return Err(anyhow!("corrupt PNG chunk length"));
        }
        let kind = &bytes[pos + 4..pos + 8];
        let data = &bytes[pos + 8..pos + 8 + len];
        let drop = matches!(kind, b"iTXt" | b"tEXt" | b"zTXt") && {
            let keyword = data.split(|&b| b == 0).next().unwrap_or_default();
            let keyword = String::from_utf8_lossy(keyword).to_ascii_lowercase();
            keyword == "xml:com.adobe.xmp"
                || keyword == "raw profile type iptc"
                || keyword == "raw profile type xmp"
                || keyword == "raw profile type 8bim"
        };
        if !drop {
            out.extend_from_slice(&bytes[pos..end]);
        }
        pos = end;
        if kind == b"IEND" {
            break;
        }
    }
    out.extend_from_slice(&bytes[pos.min(bytes.len())..]);
    Ok(out)
}

/// A WebP without its `XMP ` chunk (and the VP8X XMP flag).
pub fn strip_webp(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Err(anyhow!("not a WebP file"));
    }
    let mut body = Vec::with_capacity(bytes.len());
    body.extend_from_slice(b"WEBP");
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let kind = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let end = (pos + 8 + size + (size % 2)).min(bytes.len());
        if pos + 8 + size > bytes.len() {
            return Err(anyhow!("corrupt WebP chunk size"));
        }
        if kind != b"XMP " {
            let at = body.len();
            body.extend_from_slice(&bytes[pos..end]);
            if kind == b"VP8X" && size >= 1 {
                body[at + 8] &= !0x04;
            }
        }
        pos = end;
    }
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_sidecar::tests::temp_folder;

    fn jpeg_with(meta: &PhotoMetadata) -> Vec<u8> {
        // A minimal JPEG: SOI, an EXIF APP1, then SOS + EOI.
        let mut bytes = vec![0xFF, 0xD8];
        let exif = b"Exif\0\0II*\0\x08\0\0\0\0\0";
        bytes.extend_from_slice(&[0xFF, 0xE1]);
        bytes.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(exif);
        bytes.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0x00, 0xFF, 0xD9]);
        metadata::jpeg::rewrite_jpeg_bytes(&bytes, meta, None).unwrap()
    }

    fn described() -> PhotoMetadata {
        PhotoMetadata {
            headline: "Headline".into(),
            description: "A caption".into(),
            keywords: vec!["one".into()],
            rating: 4,
            ..PhotoMetadata::default()
        }
    }

    #[test]
    fn jpeg_strip_drops_iptc_and_xmp_but_keeps_exif() {
        let tagged = jpeg_with(&described());
        assert!(metadata::jpeg::parse_jpeg_bytes(&tagged).unwrap().metadata.has_descriptive_content());
        let stripped = strip_jpeg(&tagged).unwrap();
        let back = metadata::jpeg::parse_jpeg_bytes(&stripped).unwrap().metadata;
        assert!(!back.has_descriptive_content());
        assert_eq!(back.rating, 0);
        assert!(stripped.windows(6).any(|w| w == b"Exif\0\0"));
        assert!(!stripped.windows(XMP_APP1.len()).any(|w| w == XMP_APP1));
        assert!(stripped.ends_with(&[0xFF, 0xD9]));
        // Stripping again changes nothing.
        assert_eq!(strip_jpeg(&stripped).unwrap(), stripped);
    }

    #[test]
    fn irb_filter_keeps_other_resources() {
        let mut irb = Vec::new();
        for (id, data) in [(0x0404u16, &b"iptc"[..]), (0x03EDu16, &b"res"[..])] {
            irb.extend_from_slice(b"8BIM");
            irb.extend_from_slice(&id.to_be_bytes());
            irb.extend_from_slice(&[0, 0]);
            irb.extend_from_slice(&(data.len() as u32).to_be_bytes());
            irb.extend_from_slice(data);
            if data.len() % 2 == 1 {
                irb.push(0);
            }
        }
        let kept = filter_irb(&irb, &IPTC_RESOURCES);
        assert_eq!(&kept[4..6], &0x03EDu16.to_be_bytes());
        assert!(!kept.windows(4).any(|w| w == b"iptc"));
    }

    #[test]
    fn sidecar_strip_keeps_develop_and_deletes_descriptive_only_sidecars() {
        let mut edits = crate::edits::EditSettings::default();
        edits.exposure = 0.5;
        let with_develop = metadata::xmp::serialize_xmp(&described(), Some(&edits));
        let stripped = strip_sidecar_xml(&with_develop).expect("develop settings stay");
        let parsed = metadata::xmp::parse_xmp(&stripped);
        assert!(!parsed.metadata.has_descriptive_content());
        assert_eq!(parsed.metadata.rating, 0);
        assert!(parsed.edits.is_some_and(|e| (e.exposure - 0.5).abs() < 1e-6));

        let descriptive_only = metadata::xmp::serialize_xmp(&described(), None);
        assert!(strip_sidecar_xml(&descriptive_only).is_none());

        let dir = temp_folder("strip");
        let photo = dir.join("R.NEF");
        std::fs::write(&photo, b"raw").unwrap();
        std::fs::write(dir.join("R.xmp"), descriptive_only).unwrap();
        assert_eq!(strip_image_file(&photo).unwrap(), FileStrip::SidecarOnly);
        assert_eq!(strip_sidecar(&photo).unwrap(), SidecarStrip::Deleted);
        assert!(!dir.join("R.xmp").exists());
        assert_eq!(std::fs::read(&photo).unwrap(), b"raw");
    }

    #[test]
    fn image_strip_and_record_discard_on_disk() {
        let dir = temp_folder("strip-file");
        let photo = dir.join("J.jpg");
        std::fs::write(&photo, jpeg_with(&described())).unwrap();
        std::fs::write(dir.join(".photo_metadata/J.jpg.meta.json"), br#"{"sourceFile":"J.jpg"}"#).unwrap();
        std::fs::write(dir.join(".photo_metadata/J.meta.json"), br#"{"sourceFile":"J.png"}"#).unwrap();
        assert_eq!(strip_image_file(&photo).unwrap(), FileStrip::Stripped);
        assert!(!metadata::read_metadata(&photo).metadata.has_descriptive_content());
        assert_eq!(strip_image_file(&photo).unwrap(), FileStrip::Unchanged);
        assert_eq!(discard_metadata_records(&photo).unwrap(), 1);
        // The legacy record names another photo and stays.
        assert!(dir.join(".photo_metadata/J.meta.json").exists());
    }

    #[test]
    fn tiff_strip_runs_under_the_single_write_lease() {
        // The TIFF path writes inside the strip's own lease: taking the photo reservation a
        // second time would wait out the timeout and fail.
        let dir = temp_folder("strip-tiff");
        let photo = dir.join("T.tif");
        let img = image::RgbImage::from_fn(8, 6, |x, y| image::Rgb([(x * 30) as u8, (y * 40) as u8, 90]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Tiff).unwrap();
        std::fs::write(&photo, cursor.into_inner()).unwrap();
        metadata::tiff::write_tiff_metadata(&photo, &described(), None).unwrap();
        assert!(metadata::read_metadata(&photo).metadata.has_descriptive_content());

        let started = std::time::Instant::now();
        assert_eq!(strip_image_file(&photo).unwrap(), FileStrip::Stripped);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(!metadata::read_metadata(&photo).metadata.has_descriptive_content());
    }

    #[test]
    fn png_and_webp_strippers_drop_xmp_chunks() {
        fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
            let mut c = (data.len() as u32).to_be_bytes().to_vec();
            c.extend_from_slice(kind);
            c.extend_from_slice(data);
            c.extend_from_slice(&[0, 0, 0, 0]);
            c
        }
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"IHDR", &[0; 13]));
        png.extend(chunk(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0<x/>"));
        png.extend(chunk(b"tEXt", b"Comment\0hi"));
        png.extend(chunk(b"IEND", &[]));
        let out = strip_png(&png).unwrap();
        assert!(!out.windows(17).any(|w| w == b"XML:com.adobe.xmp"));
        assert!(out.windows(7).any(|w| w == b"Comment"));

        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend_from_slice(b"VP8X");
        webp.extend_from_slice(&10u32.to_le_bytes());
        webp.extend_from_slice(&[0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        webp.extend_from_slice(b"XMP ");
        webp.extend_from_slice(&3u32.to_le_bytes());
        webp.extend_from_slice(b"<x>\0");
        let out = strip_webp(&webp).unwrap();
        assert!(!out.windows(4).any(|w| w == b"XMP "));
        assert_eq!(out[20] & 0x04, 0);
        assert_eq!(u32::from_le_bytes([out[4], out[5], out[6], out[7]]) as usize, out.len() - 8);
    }
}
