use crate::edits::EditSettings;
use crate::metadata::exif::parse_tiff_full;
use crate::metadata::icc::{color_space_from_cicp, inspect_c2pa_payload, parse_icc_description};
use crate::metadata::jpeg::atomic_write;
use crate::metadata::model::{MetadataBundle, PhotoMetadata};
use crate::metadata::xmp::{
    XmpExportOptions, parse_xmp, serialize_export_xmp, serialize_xmp_preserving,
};
use anyhow::{Context, Result, anyhow};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const PNG_XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp";

/// Read embedded EXIF (`eXIf`), ICC (`iCCP`), CICP (`cICP`), C2PA (`caBX`), and XMP (`iTXt`
/// compressed or uncompressed) + dimensions from a PNG file, seeking past multi-MB `IDAT` chunks.
pub fn read_png_metadata(path: &Path) -> Result<MetadataBundle> {
    let file = File::open(path).with_context(|| format!("open png {}", path.display()))?;
    let mut r = BufReader::with_capacity(32 * 1024, file);
    let mut sig = [0u8; 8];
    r.read_exact(&mut sig)
        .with_context(|| format!("read png signature {}", path.display()))?;
    if sig != PNG_SIGNATURE {
        return Err(anyhow!("not a PNG file"));
    }

    let mut filtered = Vec::with_capacity(16 * 1024);
    filtered.extend_from_slice(&PNG_SIGNATURE);

    let mut hdr = [0u8; 8];
    while r.read_exact(&mut hdr).is_ok() {
        let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        let chunk_type = &hdr[4..8];
        let keep = matches!(
            chunk_type,
            b"IHDR" | b"eXIf" | b"iCCP" | b"cICP" | b"sRGB" | b"caBX" | b"iTXt" | b"IEND"
        );
        if keep && len <= 32 * 1024 * 1024 {
            filtered.extend_from_slice(&hdr);
            let old = filtered.len();
            filtered.resize(old + len + 4, 0);
            if r.read_exact(&mut filtered[old..]).is_err() {
                filtered.truncate(old - 8);
                break;
            }
        } else if r.seek(SeekFrom::Current(len as i64 + 4)).is_err() {
            break;
        }
        if chunk_type == b"IEND" {
            break;
        }
    }

    parse_png_bytes(&filtered)
}

pub fn parse_png_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
        return Err(anyhow!("not a PNG file"));
    }
    let mut bundle = MetadataBundle::default();
    let mut ihdr_w = 0u32;
    let mut ihdr_h = 0u32;
    let mut ihdr_bd: Option<u8> = None;
    let mut iccp_name: Option<String> = None;
    let mut cicp_name: Option<String> = None;
    let mut has_srgb_chunk = false;
    let mut xmp_xml: Option<String> = None;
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

        match chunk_type {
            b"IHDR" if data.len() >= 9 => {
                ihdr_w = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                ihdr_h = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                ihdr_bd = Some(data[8]);
            }
            b"eXIf" => {
                if let Some(parsed) = parse_tiff_full(data) {
                    // Preserve C2PA flags if a `caBX` chunk already appeared earlier in the PNG
                    let prev_c2pa = (
                        bundle.technical.has_c2pa,
                        bundle.technical.c2pa_claim_generator.clone(),
                        bundle.technical.c2pa_author.clone(),
                        bundle.technical.c2pa_edited,
                    );
                    bundle.technical = parsed.technical;
                    if prev_c2pa.0 {
                        bundle.technical.has_c2pa = true;
                        bundle.technical.c2pa_claim_generator = prev_c2pa.1;
                        bundle.technical.c2pa_author = prev_c2pa.2;
                        bundle.technical.c2pa_edited = prev_c2pa.3;
                    }
                    if let Some(desc) = parsed.exif_description {
                        bundle.metadata.description = desc;
                    }
                    if let Some(artist) = parsed.exif_artist {
                        bundle.metadata.set_creators_semicolon(&artist);
                    }
                    if let Some(copy) = parsed.exif_copyright {
                        bundle.metadata.copyright = copy;
                    }
                    if let Some(r) = parsed.exif_rating {
                        bundle.metadata.rating = r;
                    }
                }
            }
            b"iCCP" => {
                if let Some(desc) = parse_png_iccp_chunk(data) {
                    iccp_name = Some(desc);
                }
            }
            b"cICP" if data.len() >= 4 => {
                cicp_name = Some(color_space_from_cicp(data[0] as u16, data[1] as u16));
            }
            b"sRGB" => {
                has_srgb_chunk = true;
            }
            b"caBX" => {
                let c2pa = inspect_c2pa_payload(data);
                if c2pa.has_c2pa {
                    bundle.technical.has_c2pa = true;
                    bundle.technical.c2pa_claim_generator = c2pa.claim_generator;
                    bundle.technical.c2pa_author = c2pa.author;
                    bundle.technical.c2pa_edited = c2pa.edited;
                }
            }
            b"iTXt" => {
                if xmp_xml.is_none()
                    && let Some(xml) = extract_png_xmp_itxt(data)
                {
                    xmp_xml = Some(xml);
                }
            }
            _ => {}
        }

        pos = data_end + 4;
        if chunk_type == b"IEND" {
            break;
        }
    }

    // Authoritative pixel dimensions & bit depth come from IHDR
    if ihdr_w > 0 && ihdr_h > 0 {
        bundle.technical.width = ihdr_w;
        bundle.technical.height = ihdr_h;
    }
    if ihdr_bd.is_some() {
        bundle.technical.bit_depth = ihdr_bd;
    }
    // Color space precedence: cICP > iCCP > sRGB > EXIF ColorSpace > fallback sRGB
    if let Some(cs) = cicp_name.or(iccp_name) {
        bundle.technical.color_space = Some(cs);
    } else if has_srgb_chunk || bundle.technical.color_space.is_none() {
        bundle.technical.color_space = Some("sRGB".to_string());
    }

    if let Some(xml) = xmp_xml {
        let parsed = parse_xmp(&xml);
        bundle.metadata.merge_from(&parsed.metadata);
        bundle.edits = parsed.edits;
    }

    if bundle.metadata.gps_latitude.is_none() && bundle.technical.gps_latitude.is_some() {
        bundle.metadata.gps_latitude = bundle.technical.gps_latitude;
        bundle.metadata.gps_longitude = bundle.technical.gps_longitude;
    }
    if bundle.metadata.gps_altitude.is_none() && bundle.technical.gps_altitude.is_some() {
        bundle.metadata.gps_altitude = bundle.technical.gps_altitude;
    }
    if bundle.metadata.date_created.is_none() {
        bundle.metadata.date_created = bundle.technical.captured.clone();
    }
    bundle.metadata.has_saved_metadata = bundle.metadata.has_descriptive_content();

    Ok(bundle)
}

/// Losslessly embed XMP inside a PNG `iTXt` chunk (`XML:com.adobe.xmp`) without re-encoding image data.
/// Verifies read-back before atomically replacing the target file.
pub fn write_png_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<()> {
    let original = std::fs::read(path).with_context(|| format!("read png {}", path.display()))?;
    let updated = rewrite_png_bytes(&original, meta, edits)?;
    let read_back = parse_png_bytes(&updated)
        .context("staged PNG failed metadata read-back parse; original file left untouched")?;
    crate::metadata::verify_written_metadata(meta, &read_back.metadata)
        .context("staged PNG metadata read-back mismatch; original file left untouched")?;
    atomic_write(path, &updated)
}

pub fn rewrite_png_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<Vec<u8>> {
    rewrite_png_bytes_inner(bytes, meta, edits, None, None)
}

/// Rewrite an exported PNG with optional EXIF (`eXIf` chunk) + export XMP (`iTXt`).
pub fn rewrite_export_png_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    exif_tiff: Option<&[u8]>,
    export_opts: &XmpExportOptions<'_>,
) -> Result<Vec<u8>> {
    rewrite_png_bytes_inner(bytes, meta, export_opts.baked_edits, exif_tiff, Some(export_opts))
}

/// Losslessly embed a zlib-compressed `iCCP` ICC color profile chunk directly after `IHDR`
/// (stripping any conflicting `sRGB` / `iCCP` / `gAMA` / `cHRM` chunks per PNG specification).
pub fn inject_png_icc_profile(
    bytes: &[u8],
    profile_name: &str,
    icc_profile: &[u8],
) -> Result<Vec<u8>> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
        return Err(anyhow!("not a PNG file"));
    }
    if icc_profile.is_empty() {
        return Ok(bytes.to_vec());
    }

    let safe_name: String = profile_name
        .chars()
        .filter(|c| c.is_ascii() && !c.is_control())
        .take(79)
        .collect();
    let name_bytes = if safe_name.is_empty() {
        b"ICC Profile".as_slice()
    } else {
        safe_name.as_bytes()
    };

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(icc_profile)?;
    let compressed = encoder.finish()?;

    let mut iccp_data = Vec::with_capacity(name_bytes.len() + 2 + compressed.len());
    iccp_data.extend_from_slice(name_bytes);
    iccp_data.push(0); // null separator
    iccp_data.push(0); // compression method = 0 (deflate)
    iccp_data.extend_from_slice(&compressed);

    let mut out = Vec::with_capacity(bytes.len() + iccp_data.len() + 16);
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut inserted = false;
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let chunk_type = &bytes[pos + 4..pos + 8];
        let total = 12usize.saturating_add(len);
        if pos + total > bytes.len() {
            return Err(anyhow!("truncated PNG chunk"));
        }

        // Per PNG spec, iCCP supersedes sRGB / gAMA / cHRM / old iCCP
        let skip = matches!(chunk_type, b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM");
        if !skip {
            out.extend_from_slice(&bytes[pos..pos + total]);
        }

        if chunk_type == b"IHDR" && !inserted {
            write_png_chunk(&mut out, b"iCCP", &iccp_data);
            inserted = true;
        }

        pos += total;
        if chunk_type == b"IEND" {
            break;
        }
    }
    Ok(out)
}

fn rewrite_png_bytes_inner(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    exif_tiff: Option<&[u8]>,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> Result<Vec<u8>> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
        return Err(anyhow!("not a PNG file"));
    }

    // First scan for existing XMP (compressed or uncompressed) so third-party namespaces are preserved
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

    let xmp_xml = if let Some(opts) = export_opts {
        serialize_export_xmp(existing_xmp.as_deref(), meta, opts)
    } else {
        serialize_xmp_preserving(existing_xmp.as_deref(), meta, edits)
    };
    let mut itxt_data = Vec::with_capacity(PNG_XMP_KEYWORD.len() + 5 + xmp_xml.len());
    itxt_data.extend_from_slice(PNG_XMP_KEYWORD);
    itxt_data.push(0); // null separator after keyword
    itxt_data.push(0); // compression flag = 0 (uncompressed)
    itxt_data.push(0); // compression method = 0
    itxt_data.push(0); // empty language tag
    itxt_data.push(0); // empty translated keyword
    itxt_data.extend_from_slice(xmp_xml.as_bytes());

    let extra_exif_len = exif_tiff.map(|b| b.len() + 12).unwrap_or(0);
    let mut out = Vec::with_capacity(bytes.len() + itxt_data.len() + extra_exif_len + 16);
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut inserted_meta = false;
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

        // Skip any previous XMP iTXt chunk (check exact null terminator!) and replaced eXIf chunk
        let is_old_xmp = chunk_type == b"iTXt"
            && data.starts_with(PNG_XMP_KEYWORD)
            && data.get(PNG_XMP_KEYWORD.len()) == Some(&0);
        let is_old_exif = exif_tiff.is_some() && chunk_type == b"eXIf";

        if !is_old_xmp && !is_old_exif {
            out.extend_from_slice(&bytes[pos..pos + total]);
        }

        if chunk_type == b"IHDR" && !inserted_meta {
            if let Some(exif_bytes) = exif_tiff
                && !exif_bytes.is_empty()
            {
                write_png_chunk(&mut out, b"eXIf", exif_bytes);
            }
            write_png_chunk(&mut out, b"iTXt", &itxt_data);
            inserted_meta = true;
        }

        pos += total;
        if chunk_type == b"IEND" {
            break;
        }
    }

    Ok(out)
}

const MAX_PNG_DECOMPRESSED_BYTES: usize = 8 * 1024 * 1024;

fn decompress_png_zlib_capped(compressed: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = ZlibDecoder::new(compressed).take((MAX_PNG_DECOMPRESSED_BYTES + 1) as u64);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).ok()?;
    if out.len() > MAX_PNG_DECOMPRESSED_BYTES {
        return None;
    }
    Some(out)
}

fn parse_png_iccp_chunk(data: &[u8]) -> Option<String> {
    let nul = data.iter().position(|&b| b == 0)?;
    let fallback_name = String::from_utf8_lossy(&data[..nul]).trim().to_string();
    if nul + 2 >= data.len() {
        return (!fallback_name.is_empty()).then_some(fallback_name);
    }
    // byte at nul + 1 is compression method (0 = deflate)
    let compressed = &data[nul + 2..];
    if let Some(icc_bytes) = decompress_png_zlib_capped(compressed)
        && let Some(desc) = parse_icc_description(&icc_bytes)
    {
        return Some(desc);
    }
    (!fallback_name.is_empty()).then_some(fallback_name)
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
    if comp_flag == 0 {
        Some(String::from_utf8_lossy(&data[p..]).to_string())
    } else if comp_flag == 1 {
        let out = decompress_png_zlib_capped(&data[p..])?;
        Some(String::from_utf8_lossy(&out).to_string())
    } else {
        None
    }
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
