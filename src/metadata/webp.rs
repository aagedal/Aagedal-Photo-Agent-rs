//! Pure-Rust WebP RIFF container metadata reader & lossless XMP writer.
//! Supports EXIF (`EXIF`), XMP (`XMP `), ICC (`ICCP`), C2PA (`C2PA`), and exact VP8/VP8L/VP8X dimensions.

use crate::edits::EditSettings;
use crate::metadata::exif::{EXIF_APP1_HEADER, parse_tiff_full};
use crate::metadata::icc::{inspect_c2pa_payload, parse_icc_description};
use crate::metadata::jpeg::atomic_write;
use crate::metadata::model::{MetadataBundle, PhotoMetadata};
use crate::metadata::tiff::bundle_from_parsed_tiff;
use crate::metadata::xmp::{parse_xmp, serialize_xmp_preserving};
use anyhow::{Context, Result, anyhow};
use std::path::Path;

pub fn read_webp_metadata(path: &Path) -> Result<MetadataBundle> {
    let bytes = std::fs::read(path).with_context(|| format!("read webp {}", path.display()))?;
    parse_webp_bytes(&bytes)
}

pub fn parse_webp_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Err(anyhow!("not a WebP file"));
    }

    let mut bundle = MetadataBundle::default();
    let mut dims: Option<(u32, u32)> = None;
    let mut icc_desc: Option<String> = None;
    let mut xmp_xml: Option<String> = None;
    let mut has_c2pa = false;
    let mut c2pa_summary = crate::metadata::icc::C2paSummary::default();

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let fourcc = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let Some(payload_end) = payload_start
            .checked_add(size)
            .filter(|&end| end <= bytes.len())
        else {
            break;
        };
        let data = &bytes[payload_start..payload_end];

        match fourcc {
            b"VP8X" if data.len() >= 10 => {
                let w = 1 + (data[4] as u32 | ((data[5] as u32) << 8) | ((data[6] as u32) << 16));
                let h = 1 + (data[7] as u32 | ((data[8] as u32) << 8) | ((data[9] as u32) << 16));
                dims = Some((w, h));
            }
            b"VP8 " if dims.is_none() && data.len() >= 10 => {
                // VP8 keyframe sync code 0x9D 0x01 0x2A at bytes 3..6
                if data[3] == 0x9D && data[4] == 0x01 && data[5] == 0x2A {
                    let w = (u16::from_le_bytes([data[6], data[7]]) & 0x3FFF) as u32;
                    let h = (u16::from_le_bytes([data[8], data[9]]) & 0x3FFF) as u32;
                    dims = Some((w, h));
                }
            }
            b"VP8L" if dims.is_none() && data.len() >= 5 => {
                if data[0] == 0x2F {
                    let bits = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
                    let w = (bits & 0x3FFF) + 1;
                    let h = ((bits >> 14) & 0x3FFF) + 1;
                    dims = Some((w, h));
                }
            }
            b"EXIF" => {
                let tiff = data.strip_prefix(EXIF_APP1_HEADER).unwrap_or(data);
                if let Some(parsed) = parse_tiff_full(tiff) {
                    bundle = bundle_from_parsed_tiff(parsed);
                }
            }
            b"XMP " => {
                xmp_xml = Some(String::from_utf8_lossy(data).into_owned());
            }
            b"ICCP" => {
                icc_desc = parse_icc_description(data);
            }
            b"C2PA" => {
                let c2pa = inspect_c2pa_payload(data);
                if c2pa.has_c2pa {
                    has_c2pa = true;
                    c2pa_summary = c2pa;
                }
            }
            _ => {}
        }

        let padded = size.saturating_add(size & 1);
        pos = payload_start.saturating_add(padded);
    }

    if let Some((w, h)) = dims {
        bundle.technical.width = w;
        bundle.technical.height = h;
    }
    if bundle.technical.bit_depth.is_none() {
        bundle.technical.bit_depth = Some(8);
    }
    if let Some(desc) = icc_desc {
        bundle.technical.color_space = Some(desc);
    } else if bundle.technical.color_space.is_none() {
        bundle.technical.color_space = Some("sRGB".to_string());
    }
    if has_c2pa {
        bundle.technical.has_c2pa = true;
        bundle.technical.c2pa_claim_generator = c2pa_summary.claim_generator;
        bundle.technical.c2pa_author = c2pa_summary.author;
        bundle.technical.c2pa_edited = c2pa_summary.edited;
    }
    if let Some(xml) = xmp_xml {
        let parsed = parse_xmp(&xml);
        bundle.metadata.merge_from(&parsed.metadata);
        if parsed.edits.is_some() {
            bundle.edits = parsed.edits;
        }
    }
    if bundle.metadata.date_created.is_none() {
        bundle.metadata.date_created = bundle.technical.captured.clone();
    }
    bundle.metadata.has_saved_metadata = bundle.metadata.has_descriptive_content();
    Ok(bundle)
}

/// Losslessly embed XMP into a WebP RIFF file (upgrading simple VP8/VP8L to VP8X if needed),
/// preserving pixels, EXIF, ICCP, alpha, and animation chunks, and verifying read-back before commit.
pub fn write_webp_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<()> {
    let original = std::fs::read(path).with_context(|| format!("read webp {}", path.display()))?;
    let updated = rewrite_webp_bytes(&original, meta, edits)?;
    let read_back = parse_webp_bytes(&updated)
        .context("staged WebP failed metadata read-back parse; original file left untouched")?;
    crate::metadata::verify_written_metadata(meta, &read_back.metadata)
        .context("staged WebP metadata read-back mismatch; original file left untouched")?;
    atomic_write(path, &updated)
}

pub fn rewrite_webp_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<Vec<u8>> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Err(anyhow!("not a WebP file"));
    }

    let mut chunks: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut existing_xmp: Option<String> = None;
    let mut has_vp8x = false;
    let mut has_icc = false;
    let mut has_exif = false;
    let mut has_alpha = false;
    let mut dims: Option<(u32, u32)> = None;

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let fourcc: [u8; 4] = bytes[pos..pos + 4].try_into().unwrap();
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start
            .checked_add(size)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| anyhow!("truncated WebP chunk ({:?})", std::str::from_utf8(&fourcc).unwrap_or("????")))?;
        let data = &bytes[payload_start..payload_end];

        match &fourcc {
            b"XMP " => {
                existing_xmp = Some(String::from_utf8_lossy(data).into_owned());
            }
            b"VP8X" => {
                has_vp8x = true;
                chunks.push((fourcc, data.to_vec()));
            }
            b"ICCP" => {
                has_icc = true;
                chunks.push((fourcc, data.to_vec()));
            }
            b"EXIF" => {
                has_exif = true;
                chunks.push((fourcc, data.to_vec()));
            }
            b"ALPH" => {
                has_alpha = true;
                chunks.push((fourcc, data.to_vec()));
            }
            b"VP8 " => {
                if data.len() >= 10 && data[3] == 0x9D && data[4] == 0x01 && data[5] == 0x2A {
                    let w = (u16::from_le_bytes([data[6], data[7]]) & 0x3FFF) as u32;
                    let h = (u16::from_le_bytes([data[8], data[9]]) & 0x3FFF) as u32;
                    dims = Some((w, h));
                }
                chunks.push((fourcc, data.to_vec()));
            }
            b"VP8L" => {
                if data.len() >= 5 && data[0] == 0x2F {
                    let bits = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
                    let w = (bits & 0x3FFF) + 1;
                    let h = ((bits >> 14) & 0x3FFF) + 1;
                    if (bits >> 28) & 1 != 0 {
                        has_alpha = true;
                    }
                    dims = Some((w, h));
                }
                chunks.push((fourcc, data.to_vec()));
            }
            _ => {
                chunks.push((fourcc, data.to_vec()));
            }
        }

        let padded = size.saturating_add(size & 1);
        pos = payload_start.saturating_add(padded);
    }

    let xmp_xml = serialize_xmp_preserving(existing_xmp.as_deref(), meta, edits);
    let xmp_bytes = xmp_xml.into_bytes();

    // Ensure VP8X chunk exists and has the XMP flag bit (0x04) set
    if has_vp8x {
        if let Some((_, vp8x_data)) = chunks.iter_mut().find(|(cc, _)| cc == b"VP8X")
            && !vp8x_data.is_empty()
        {
            vp8x_data[0] |= 0x04; // XMP metadata bit
        }
    } else {
        let (w, h) = dims.ok_or_else(|| anyhow!("cannot determine WebP dimensions for VP8X"))?;
        let mut flags: u8 = 0x04; // XMP
        if has_icc {
            flags |= 0x20;
        }
        if has_alpha {
            flags |= 0x10;
        }
        if has_exif {
            flags |= 0x08;
        }
        let wm1 = w.saturating_sub(1);
        let hm1 = h.saturating_sub(1);
        let vp8x = vec![
            flags,
            0,
            0,
            0,
            (wm1 & 0xFF) as u8,
            ((wm1 >> 8) & 0xFF) as u8,
            ((wm1 >> 16) & 0xFF) as u8,
            (hm1 & 0xFF) as u8,
            ((hm1 >> 8) & 0xFF) as u8,
            ((hm1 >> 16) & 0xFF) as u8,
        ];
        chunks.insert(0, (*b"VP8X", vp8x));
    }

    chunks.push((*b"XMP ", xmp_bytes));

    let mut body = Vec::with_capacity(bytes.len() + 2048);
    body.extend_from_slice(b"WEBP");
    for (cc, data) in chunks {
        body.extend_from_slice(&cc);
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(&data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }

    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}
