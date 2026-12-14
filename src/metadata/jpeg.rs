use crate::edits::EditSettings;
use crate::metadata::exif::{EXIF_APP1_HEADER, parse_exif_app1};
use crate::metadata::iptc::{PHOTOSHOP_3_HEADER, build_app13_iptc, parse_app13_iptc};
use crate::metadata::model::{MetadataBundle, PhotoMetadata};
use crate::metadata::xmp::{XMP_APP1_HEADER, parse_xmp, serialize_xmp_preserving};
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Extract raw EXIF APP1 payload (including `Exif\0\0` header) from a JPEG file, if present.
pub fn extract_jpeg_exif_app1(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 2 <= bytes.len() {
        if bytes[pos] != 0xFF {
            break;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue;
        }
        if pos + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 2..pos + seg_len];
        if marker == 0xE1 && payload.starts_with(EXIF_APP1_HEADER) {
            return Some(payload.to_vec());
        }
        pos += seg_len;
    }
    None
}

/// Inject an EXIF APP1 payload right after SOI/APP0 in an encoded JPEG buffer (used by Export).
pub fn inject_jpeg_exif_app1(jpeg_bytes: &[u8], exif_app1: &[u8]) -> Vec<u8> {
    if jpeg_bytes.len() < 4
        || jpeg_bytes[0] != 0xFF
        || jpeg_bytes[1] != 0xD8
        || exif_app1.len() + 2 > u16::MAX as usize
    {
        return jpeg_bytes.to_vec();
    }
    let mut out = Vec::with_capacity(jpeg_bytes.len() + exif_app1.len() + 4);
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut pos = 2usize;
    // Keep APP0 (JFIF) first if present
    if pos + 4 <= jpeg_bytes.len() && jpeg_bytes[pos] == 0xFF && jpeg_bytes[pos + 1] == 0xE0 {
        let len = u16::from_be_bytes([jpeg_bytes[pos + 2], jpeg_bytes[pos + 3]]) as usize;
        if len >= 2 && pos + 2 + len <= jpeg_bytes.len() {
            out.extend_from_slice(&jpeg_bytes[pos..pos + 2 + len]);
            pos += 2 + len;
        }
    }
    write_jpeg_segment(&mut out, 0xE1, exif_app1);
    out.extend_from_slice(&jpeg_bytes[pos..]);
    out
}

/// Read EXIF, IPTC-IIM (APP13), and XMP (APP1) from a JPEG file in-process without external tools.
pub fn read_jpeg_metadata(path: &Path) -> Result<MetadataBundle> {
    let bytes = std::fs::read(path).with_context(|| format!("read jpeg {}", path.display()))?;
    parse_jpeg_bytes(&bytes)
}

pub fn parse_jpeg_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(anyhow!("not a JPEG file"));
    }

    let mut bundle = MetadataBundle::default();
    let mut iptc_meta: Option<PhotoMetadata> = None;
    let mut xmp_parsed: Option<crate::metadata::xmp::ParsedXmp> = None;

    let mut pos = 2usize;
    while pos + 2 <= bytes.len() {
        if bytes[pos] != 0xFF {
            break;
        }
        // Skip fill 0xFF bytes
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;

        // Start of Scan (0xDA) or End of Image (0xD9): metadata segments end here
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        // Standalone markers without length
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue;
        }

        if pos + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 2..pos + seg_len];

        match marker {
            // SOF0 / SOF1 / SOF2 — grab exact image dimensions & bit depth
            0xC0 | 0xC1 | 0xC2 if payload.len() >= 5 => {
                bundle.technical.bit_depth = Some(payload[0]);
                bundle.technical.height = u16::from_be_bytes([payload[1], payload[2]]) as u32;
                bundle.technical.width = u16::from_be_bytes([payload[3], payload[4]]) as u32;
            }
            // APP1: EXIF or XMP
            0xE1 => {
                if payload.starts_with(EXIF_APP1_HEADER) {
                    if let Some(tech) = parse_exif_app1(payload) {
                        let prev_w = bundle.technical.width;
                        let prev_h = bundle.technical.height;
                        let prev_bd = bundle.technical.bit_depth;
                        bundle.technical = tech;
                        if bundle.technical.width == 0 {
                            bundle.technical.width = prev_w;
                        }
                        if bundle.technical.height == 0 {
                            bundle.technical.height = prev_h;
                        }
                        if bundle.technical.bit_depth.is_none() {
                            bundle.technical.bit_depth = prev_bd;
                        }
                    }
                } else if payload.starts_with(XMP_APP1_HEADER) {
                    let xml_bytes = &payload[XMP_APP1_HEADER.len()..];
                    let xml = String::from_utf8_lossy(xml_bytes);
                    xmp_parsed = Some(parse_xmp(&xml));
                }
            }
            // APP13: Photoshop 3.0 / 8BIM / IPTC-IIM
            0xED => {
                if payload.starts_with(PHOTOSHOP_3_HEADER) {
                    iptc_meta = parse_app13_iptc(payload);
                }
            }
            _ => {}
        }

        pos += seg_len;
    }

    // Reconcile IPTC-IIM + XMP (XMP takes precedence over legacy IPTC when both exist,
    // matching MWG / SwiftMediaMetadata guidance, while keeping IPTC-only fields).
    if let Some(iptc) = iptc_meta {
        bundle.metadata = iptc;
    }
    if let Some(xmp) = xmp_parsed {
        bundle.metadata.merge_from(&xmp.metadata);
        bundle.edits = xmp.edits;
    }
    if bundle.metadata.gps_latitude.is_none() && bundle.technical.gps_latitude.is_some() {
        bundle.metadata.gps_latitude = bundle.technical.gps_latitude;
        bundle.metadata.gps_longitude = bundle.technical.gps_longitude;
    }
    if bundle.metadata.date_created.is_none() {
        bundle.metadata.date_created = bundle.technical.captured.clone();
    }

    Ok(bundle)
}

/// Losslessly embed synchronized XMP (APP1) and IPTC-IIM (APP13 8BIM) into a JPEG file
/// without recompressing image pixels or touching EXIF/ICC profiles.
pub fn write_jpeg_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<()> {
    let original = std::fs::read(path).with_context(|| format!("read jpeg {}", path.display()))?;
    let updated = rewrite_jpeg_bytes(&original, meta, edits)?;
    atomic_write(path, &updated)
}

pub fn rewrite_jpeg_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<Vec<u8>> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(anyhow!("not a JPEG file"));
    }

    let mut before_meta: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut after_meta: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut existing_app13: Option<Vec<u8>> = None;
    let mut existing_xmp: Option<String> = None;
    let mut remainder_start = bytes.len();

    // Scan ALL header segments up to SOS (0xDA) so XMP/APP13 placed after DQT/DHT are never duplicated
    let mut pos = 2usize;
    while pos + 2 <= bytes.len() {
        let seg_start = pos;
        if bytes[pos] != 0xFF {
            remainder_start = seg_start;
            break;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            remainder_start = seg_start;
            break;
        }
        let marker = bytes[pos];
        pos += 1;

        if marker == 0xDA || marker == 0xD9 {
            remainder_start = seg_start;
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue;
        }

        if pos + 2 > bytes.len() {
            return Err(anyhow!("truncated JPEG segment header"));
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            return Err(anyhow!("corrupt JPEG segment length"));
        }
        let payload = &bytes[pos + 2..pos + seg_len];
        pos += seg_len;

        match marker {
            // Keep APP0 (JFIF) and EXIF APP1 ahead of our XMP/IPTC
            0xE0 => before_meta.push((marker, payload.to_vec())),
            0xE1 if payload.starts_with(EXIF_APP1_HEADER) => {
                before_meta.push((marker, payload.to_vec()));
            }
            // Capture existing XMP so unknown third-party namespaces are preserved verbatim
            0xE1 if payload.starts_with(XMP_APP1_HEADER) => {
                let xml_bytes = &payload[XMP_APP1_HEADER.len()..];
                existing_xmp = Some(String::from_utf8_lossy(xml_bytes).into_owned());
            }
            // Save existing Photoshop APP13 so non-IPTC 8BIM resources are preserved
            0xED if payload.starts_with(PHOTOSHOP_3_HEADER) => {
                if existing_app13.is_none() {
                    existing_app13 = Some(payload.to_vec());
                }
            }
            // Keep all other segments (ICC APP2, Adobe APP14, DQT, DHT, SOF, DRI, COM, etc.)
            other => after_meta.push((other, payload.to_vec())),
        }
    }

    // Build synchronized XMP APP1 payload preserving third-party namespaces.
    // If heavy brush-dab LayersJson pushes APP1 past 64KB, omit LayersJson inside JPEG APP1
    // (full edits remain safe in any companion sidecar).
    let mut xmp_xml = serialize_xmp_preserving(existing_xmp.as_deref(), meta, edits);
    if XMP_APP1_HEADER.len() + xmp_xml.len() + 2 > u16::MAX as usize
        && let Some(e) = edits
    {
        let mut compact = e.clone();
        compact.layers.clear();
        compact.versions.clear();
        xmp_xml = serialize_xmp_preserving(existing_xmp.as_deref(), meta, Some(&compact));
    }
    let mut xmp_payload = Vec::with_capacity(XMP_APP1_HEADER.len() + xmp_xml.len());
    xmp_payload.extend_from_slice(XMP_APP1_HEADER);
    xmp_payload.extend_from_slice(xmp_xml.as_bytes());
    if xmp_payload.len() + 2 > u16::MAX as usize {
        return Err(anyhow!("XMP packet exceeds 64KB standard JPEG APP1 limit"));
    }

    // Build synchronized IPTC-IIM APP13 payload
    let app13_payload = build_app13_iptc(meta, existing_app13.as_deref());
    if app13_payload.len() + 2 > u16::MAX as usize {
        return Err(anyhow!("IPTC APP13 segment exceeds 64KB JPEG limit"));
    }

    let mut out = Vec::with_capacity(bytes.len() + xmp_payload.len() + app13_payload.len() + 16);
    out.extend_from_slice(&[0xFF, 0xD8]); // SOI

    for (m, p) in before_meta {
        write_jpeg_segment(&mut out, m, &p);
    }
    write_jpeg_segment(&mut out, 0xE1, &xmp_payload);
    write_jpeg_segment(&mut out, 0xED, &app13_payload);
    for (m, p) in after_meta {
        write_jpeg_segment(&mut out, m, &p);
    }

    // Copy SOS + entropy-coded scan data untouched
    out.extend_from_slice(&bytes[remainder_start..]);
    Ok(out)
}

fn write_jpeg_segment(out: &mut Vec<u8>, marker: u8, payload: &[u8]) {
    out.push(0xFF);
    out.push(marker);
    let len = (payload.len() + 2) as u16;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("file has no parent directory"))?;
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("photo");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{file_name}.apa_tmp_{}_{}",
        std::process::id(),
        seq
    ));
    std::fs::write(&tmp_path, data)
        .with_context(|| format!("write temp file {}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, path)
        .with_context(|| format!("atomic rename {} -> {}", tmp_path.display(), path.display()))?;
    Ok(())
}
