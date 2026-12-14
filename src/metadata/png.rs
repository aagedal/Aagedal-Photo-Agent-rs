use crate::edits::EditSettings;
use crate::metadata::jpeg::atomic_write;
use crate::metadata::model::{MetadataBundle, PhotoMetadata};
use crate::metadata::xmp::{parse_xmp, serialize_xmp_preserving};
use anyhow::{Context, Result, anyhow};
use std::path::Path;

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const PNG_XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp";

/// Read embedded XMP (`iTXt` chunk with keyword `XML:com.adobe.xmp`) + dimensions from a PNG file.
pub fn read_png_metadata(path: &Path) -> Result<MetadataBundle> {
    let bytes = std::fs::read(path).with_context(|| format!("read png {}", path.display()))?;
    parse_png_bytes(&bytes)
}

pub fn parse_png_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
        return Err(anyhow!("not a PNG file"));
    }
    let mut bundle = MetadataBundle::default();
    let mut pos = 8usize;

    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let chunk_type = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(len);
        if data_end + 4 > bytes.len() {
            break;
        }
        let data = &bytes[data_start..data_end];

        if chunk_type == b"IHDR" && data.len() >= 9 {
            bundle.technical.width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            bundle.technical.height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
            bundle.technical.bit_depth = Some(data[8]);
            bundle.technical.color_space = Some("sRGB".to_string());
        } else if chunk_type == b"iTXt"
            && let Some(xml) = extract_png_xmp_itxt(data)
        {
            let parsed = parse_xmp(&xml);
            bundle.metadata.merge_from(&parsed.metadata);
            bundle.edits = parsed.edits;
        }

        pos = data_end + 4;
        if chunk_type == b"IEND" {
            break;
        }
    }

    Ok(bundle)
}

/// Losslessly embed XMP inside a PNG `iTXt` chunk (`XML:com.adobe.xmp`) without re-encoding image data.
pub fn write_png_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<()> {
    let original = std::fs::read(path).with_context(|| format!("read png {}", path.display()))?;
    let updated = rewrite_png_bytes(&original, meta, edits)?;
    atomic_write(path, &updated)
}

pub fn rewrite_png_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<Vec<u8>> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
        return Err(anyhow!("not a PNG file"));
    }

    // First scan for existing XMP so third-party namespaces are preserved
    let mut existing_xmp: Option<String> = None;
    let mut scan_pos = 8usize;
    while scan_pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([
            bytes[scan_pos],
            bytes[scan_pos + 1],
            bytes[scan_pos + 2],
            bytes[scan_pos + 3],
        ]) as usize;
        let chunk_type = &bytes[scan_pos + 4..scan_pos + 8];
        let total = 12usize.saturating_add(len);
        if scan_pos + total > bytes.len() {
            break;
        }
        if chunk_type == b"iTXt"
            && let Some(xml) = extract_png_xmp_itxt(&bytes[scan_pos + 8..scan_pos + 8 + len])
        {
            existing_xmp = Some(xml);
            break;
        }
        scan_pos += total;
        if chunk_type == b"IEND" {
            break;
        }
    }

    let xmp_xml = serialize_xmp_preserving(existing_xmp.as_deref(), meta, edits);
    let mut itxt_data = Vec::with_capacity(PNG_XMP_KEYWORD.len() + 5 + xmp_xml.len());
    itxt_data.extend_from_slice(PNG_XMP_KEYWORD);
    itxt_data.push(0); // null separator after keyword
    itxt_data.push(0); // compression flag = 0 (uncompressed)
    itxt_data.push(0); // compression method = 0
    itxt_data.push(0); // empty language tag
    itxt_data.push(0); // empty translated keyword
    itxt_data.extend_from_slice(xmp_xml.as_bytes());

    let mut out = Vec::with_capacity(bytes.len() + itxt_data.len() + 16);
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut inserted_xmp = false;
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let chunk_type = &bytes[pos + 4..pos + 8];
        let total = 12usize.saturating_add(len);
        if pos + total > bytes.len() {
            return Err(anyhow!("truncated PNG chunk"));
        }
        let data = &bytes[pos + 8..pos + 8 + len];

        // Skip any previous XMP iTXt chunk
        let is_old_xmp = chunk_type == b"iTXt" && data.starts_with(PNG_XMP_KEYWORD);
        if !is_old_xmp {
            out.extend_from_slice(&bytes[pos..pos + total]);
        }

        // Insert new XMP chunk right after IHDR
        if chunk_type == b"IHDR" && !inserted_xmp {
            write_png_chunk(&mut out, b"iTXt", &itxt_data);
            inserted_xmp = true;
        }

        pos += total;
        if chunk_type == b"IEND" {
            break;
        }
    }

    Ok(out)
}

fn extract_png_xmp_itxt(data: &[u8]) -> Option<String> {
    if !data.starts_with(PNG_XMP_KEYWORD) {
        return None;
    }
    let mut p = PNG_XMP_KEYWORD.len();
    if p + 3 >= data.len() || data[p] != 0 {
        return None;
    }
    p += 1; // null
    let comp_flag = data[p];
    p += 2; // comp_flag + comp_method
    if comp_flag != 0 {
        return None;
    }
    // Skip language tag (null-terminated)
    while p < data.len() && data[p] != 0 {
        p += 1;
    }
    p += 1;
    // Skip translated keyword (null-terminated)
    while p < data.len() && data[p] != 0 {
        p += 1;
    }
    p += 1;
    if p >= data.len() {
        return None;
    }
    Some(String::from_utf8_lossy(&data[p..]).to_string())
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_png(chunk_type, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32_png(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in chunk_type.iter().chain(data.iter()) {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}
