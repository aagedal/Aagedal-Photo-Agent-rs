use crate::edits::EditSettings;
use crate::metadata::exif::{EXIF_APP1_HEADER, parse_exif_app1_full};
use crate::metadata::icc::{inspect_c2pa_payload, parse_icc_description};
use crate::metadata::iptc::{PHOTOSHOP_3_HEADER, build_app13_iptc, parse_app13_iptc};
use crate::metadata::model::{MetadataBundle, PhotoMetadata};
use crate::metadata::xmp::{
    EXTENDED_XMP_APP1_HEADER, XMP_APP1_HEADER, XmpExportOptions, parse_xmp, serialize_export_xmp,
    serialize_xmp_preserving,
};
use anyhow::{Context, Result, anyhow};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const ICC_PROFILE_HEADER: &[u8] = b"ICC_PROFILE\0";

/// Extract raw EXIF APP1 payload (including `Exif\0\0` header) from a JPEG file, if present.
/// Streams only segment headers until SOS/EOI without reading compressed scan data.
pub fn extract_jpeg_exif_app1(path: &Path) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut r = BufReader::with_capacity(16 * 1024, file);
    let mut soi = [0u8; 2];
    r.read_exact(&mut soi).ok()?;
    if soi != [0xFF, 0xD8] {
        return None;
    }
    let mut b = [0u8; 1];
    loop {
        if r.read_exact(&mut b).is_err() || b[0] != 0xFF {
            break;
        }
        let mut marker = 0xFFu8;
        while marker == 0xFF {
            if r.read_exact(&mut b).is_err() {
                return None;
            }
            marker = b[0];
        }
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue;
        }
        let mut len_buf = [0u8; 2];
        if r.read_exact(&mut len_buf).is_err() {
            break;
        }
        let seg_len = u16::from_be_bytes(len_buf) as usize;
        if seg_len < 2 {
            break;
        }
        let payload_len = seg_len - 2;
        if marker == 0xE1 && payload_len >= EXIF_APP1_HEADER.len() {
            let mut prefix = [0u8; 6];
            if r.read_exact(&mut prefix).is_err() {
                break;
            }
            if prefix == EXIF_APP1_HEADER {
                let mut payload = vec![0u8; payload_len];
                payload[..6].copy_from_slice(&prefix);
                r.read_exact(&mut payload[6..]).ok()?;
                return Some(payload);
            }
            let remaining = (payload_len - 6) as i64;
            if r.seek(SeekFrom::Current(remaining)).is_err() {
                break;
            }
        } else if r.seek(SeekFrom::Current(payload_len as i64)).is_err() {
            break;
        }
    }
    None
}

/// Read only the JPEG header segments up to SOS (`0xDA`) / EOI (`0xD9`), avoiding loading
/// multi-megabyte compressed scan data when only metadata/dimensions are needed.
fn read_jpeg_header_bytes(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("open jpeg {}", path.display()))?;
    let mut r = BufReader::with_capacity(64 * 1024, file);
    let mut soi = [0u8; 2];
    r.read_exact(&mut soi)
        .with_context(|| format!("read jpeg SOI {}", path.display()))?;
    if soi != [0xFF, 0xD8] {
        return Err(anyhow!("not a JPEG file"));
    }

    let mut out = Vec::with_capacity(64 * 1024);
    out.extend_from_slice(&soi);

    let mut b = [0u8; 1];
    while r.read_exact(&mut b).is_ok() {
        if b[0] != 0xFF {
            break;
        }
        let mut marker = 0xFFu8;
        while marker == 0xFF {
            if r.read_exact(&mut b).is_err() {
                return Ok(out);
            }
            marker = b[0];
        }
        if marker == 0xDA || marker == 0xD9 {
            out.push(0xFF);
            out.push(marker);
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            out.push(0xFF);
            out.push(marker);
            continue;
        }
        let mut len_buf = [0u8; 2];
        if r.read_exact(&mut len_buf).is_err() {
            break;
        }
        let seg_len = u16::from_be_bytes(len_buf) as usize;
        if seg_len < 2 {
            break;
        }
        let payload_len = seg_len - 2;
        let is_metadata_or_sof = matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xE1 | 0xE2 | 0xEB | 0xED
        );
        if is_metadata_or_sof {
            out.push(0xFF);
            out.push(marker);
            out.extend_from_slice(&len_buf);
            let old_len = out.len();
            out.resize(old_len + payload_len, 0);
            if r.read_exact(&mut out[old_len..]).is_err() {
                out.truncate(old_len - 4);
                break;
            }
        } else if r.seek(SeekFrom::Current(payload_len as i64)).is_err() {
            break;
        }
    }

    Ok(out)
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

/// Inject an ICC color profile as APP2 (`ICC_PROFILE\0`) segment(s) in an encoded JPEG buffer,
/// replacing any pre-existing APP2 ICC segments without touching image scan data.
pub fn inject_jpeg_icc_profile(jpeg_bytes: &[u8], icc_profile: &[u8]) -> Vec<u8> {
    if jpeg_bytes.len() < 4
        || jpeg_bytes[0] != 0xFF
        || jpeg_bytes[1] != 0xD8
        || icc_profile.is_empty()
    {
        return jpeg_bytes.to_vec();
    }
    const MAX_CHUNK: usize = 65533 - 14; // 65519 bytes per APP2 chunk (max 255 chunks)
    let chunks: Vec<&[u8]> = icc_profile.chunks(MAX_CHUNK).collect();
    if chunks.len() > 255 {
        return jpeg_bytes.to_vec();
    }
    let total_chunks = chunks.len() as u8;

    let mut out = Vec::with_capacity(jpeg_bytes.len() + icc_profile.len() + chunks.len() * 18);
    out.extend_from_slice(&[0xFF, 0xD8]);

    let mut pos = 2usize;
    let mut inserted = false;
    while pos + 2 <= jpeg_bytes.len() {
        let seg_start = pos;
        if jpeg_bytes[pos] != 0xFF {
            break;
        }
        while pos < jpeg_bytes.len() && jpeg_bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= jpeg_bytes.len() {
            pos = seg_start;
            break;
        }
        let marker = jpeg_bytes[pos];
        pos += 1;
        if marker == 0xDA || marker == 0xD9 {
            pos = seg_start;
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            out.extend_from_slice(&jpeg_bytes[seg_start..pos]);
            continue;
        }
        if pos + 2 > jpeg_bytes.len() {
            pos = seg_start;
            break;
        }
        let seg_len = u16::from_be_bytes([jpeg_bytes[pos], jpeg_bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > jpeg_bytes.len() {
            pos = seg_start;
            break;
        }
        let payload = &jpeg_bytes[pos + 2..pos + seg_len];
        let seg_end = pos + seg_len;
        pos = seg_end;

        // Drop any old APP2 ICC segments
        if marker == 0xE2 && payload.starts_with(ICC_PROFILE_HEADER) {
            continue;
        }
        // Keep APP0 (JFIF) and APP1 (EXIF) before ICC; insert ICC right after them
        let keep_before = marker == 0xE0
            || (marker == 0xE1 && payload.starts_with(EXIF_APP1_HEADER));
        if keep_before {
            out.extend_from_slice(&jpeg_bytes[seg_start..seg_end]);
        } else {
            if !inserted {
                for (i, chunk) in chunks.iter().enumerate() {
                    let mut p = Vec::with_capacity(14 + chunk.len());
                    p.extend_from_slice(ICC_PROFILE_HEADER);
                    p.push((i + 1) as u8);
                    p.push(total_chunks);
                    p.extend_from_slice(chunk);
                    write_jpeg_segment(&mut out, 0xE2, &p);
                }
                inserted = true;
            }
            out.extend_from_slice(&jpeg_bytes[seg_start..seg_end]);
        }
    }

    if !inserted {
        for (i, chunk) in chunks.iter().enumerate() {
            let mut p = Vec::with_capacity(14 + chunk.len());
            p.extend_from_slice(ICC_PROFILE_HEADER);
            p.push((i + 1) as u8);
            p.push(total_chunks);
            p.extend_from_slice(chunk);
            write_jpeg_segment(&mut out, 0xE2, &p);
        }
    }
    out.extend_from_slice(&jpeg_bytes[pos..]);
    out
}

/// Read EXIF, ICC, C2PA, IPTC-IIM (APP13), and XMP (standard + ExtendedXMP APP1) from a JPEG file.
pub fn read_jpeg_metadata(path: &Path) -> Result<MetadataBundle> {
    let bytes = read_jpeg_header_bytes(path)?;
    parse_jpeg_bytes(&bytes)
}

pub fn parse_jpeg_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(anyhow!("not a JPEG file"));
    }

    let mut bundle = MetadataBundle::default();
    let mut app13_combined: Vec<u8> = Vec::new();
    let mut xmp_main_xml: Option<String> = None;
    let mut ext_xmp_chunks: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let mut icc_chunks: BTreeMap<u8, Vec<u8>> = BTreeMap::new();
    let mut app11_c2pa_buf: Vec<u8> = Vec::new();
    let mut exif_desc_fallback: Option<(Option<String>, Option<String>, Option<String>, Option<u8>)> =
        None;
    let mut parsed_exif = false;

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

        match marker {
            // All SOF markers (baseline, extended, progressive, lossless, arithmetic)
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF if payload.len() >= 5 => {
                bundle.technical.bit_depth = Some(payload[0]);
                bundle.technical.height = u16::from_be_bytes([payload[1], payload[2]]) as u32;
                bundle.technical.width = u16::from_be_bytes([payload[3], payload[4]]) as u32;
            }
            // APP1: EXIF, Standard XMP, or Extended XMP
            0xE1 => {
                if payload.starts_with(EXIF_APP1_HEADER) && !parsed_exif {
                    if let Some(parsed) = parse_exif_app1_full(payload) {
                        parsed_exif = true;
                        let prev_w = bundle.technical.width;
                        let prev_h = bundle.technical.height;
                        let prev_bd = bundle.technical.bit_depth;
                        bundle.technical = parsed.technical;
                        // Prefer SOF dimensions if already read (they reflect actual coded pixels)
                        if prev_w > 0 && prev_h > 0 {
                            bundle.technical.width = prev_w;
                            bundle.technical.height = prev_h;
                        }
                        if bundle.technical.bit_depth.is_none() {
                            bundle.technical.bit_depth = prev_bd;
                        }
                        exif_desc_fallback = Some((
                            parsed.exif_description,
                            parsed.exif_artist,
                            parsed.exif_copyright,
                            parsed.exif_rating,
                        ));
                    }
                } else if payload.starts_with(XMP_APP1_HEADER) && xmp_main_xml.is_none() {
                    let xml_bytes = &payload[XMP_APP1_HEADER.len()..];
                    xmp_main_xml = Some(String::from_utf8_lossy(xml_bytes).into_owned());
                } else if payload.starts_with(EXTENDED_XMP_APP1_HEADER) {
                    // Extended XMP layout: header (35) + 32-byte ASCII GUID + 4-byte full_len + 4-byte offset + data
                    let hdr = EXTENDED_XMP_APP1_HEADER.len();
                    if payload.len() > hdr + 40 {
                        let offset = u32::from_be_bytes([
                            payload[hdr + 36],
                            payload[hdr + 37],
                            payload[hdr + 38],
                            payload[hdr + 39],
                        ]);
                        ext_xmp_chunks.insert(offset, payload[hdr + 40..].to_vec());
                    }
                }
            }
            // APP2: ICC Profile (multi-chunk reassembly)
            0xE2 if payload.starts_with(ICC_PROFILE_HEADER) && payload.len() > 14 => {
                let seq = payload[12];
                if seq > 0 {
                    icc_chunks.insert(seq, payload[14..].to_vec());
                }
            }
            // APP11: JPEG XT / JUMBF (C2PA Content Credentials)
            0xEB => {
                if app11_c2pa_buf.len() < 4 * 1024 * 1024 {
                    app11_c2pa_buf.extend_from_slice(payload);
                }
            }
            // APP13: Photoshop 3.0 / 8BIM / IPTC-IIM (handle multi-segment APP13)
            0xED if payload.starts_with(PHOTOSHOP_3_HEADER) => {
                if app13_combined.is_empty() {
                    app13_combined.extend_from_slice(payload);
                } else {
                    app13_combined.extend_from_slice(&payload[PHOTOSHOP_3_HEADER.len()..]);
                }
            }
            _ => {}
        }

        pos += seg_len;
    }

    // Reassemble ICC profile description (more accurate than EXIF ColorSpace)
    if !icc_chunks.is_empty() {
        let mut icc_bytes = Vec::new();
        for chunk in icc_chunks.values() {
            icc_bytes.extend_from_slice(chunk);
        }
        if let Some(desc) = parse_icc_description(&icc_bytes) {
            bundle.technical.color_space = Some(desc);
        }
    }

    // Inspect C2PA JUMBF presence in APP11
    if !app11_c2pa_buf.is_empty() {
        let c2pa = inspect_c2pa_payload(&app11_c2pa_buf);
        if c2pa.has_c2pa {
            bundle.technical.has_c2pa = true;
            bundle.technical.c2pa_claim_generator = c2pa.claim_generator;
            bundle.technical.c2pa_author = c2pa.author;
            bundle.technical.c2pa_edited = c2pa.edited;
        }
    }

    // Parse IPTC-IIM (APP13)
    let iptc_meta = if !app13_combined.is_empty() {
        parse_app13_iptc(&app13_combined)
    } else {
        None
    };

    // Parse standard XMP + optional Extended XMP
    let mut xmp_parsed = xmp_main_xml.as_deref().map(parse_xmp);
    if !ext_xmp_chunks.is_empty() {
        let mut ext_bytes = Vec::new();
        for chunk in ext_xmp_chunks.values() {
            ext_bytes.extend_from_slice(chunk);
        }
        let ext_xml = String::from_utf8_lossy(&ext_bytes);
        let ext_parsed = parse_xmp(&ext_xml);
        if let Some(main) = &mut xmp_parsed {
            main.metadata.merge_from(&ext_parsed.metadata);
            if main.edits.is_none() {
                main.edits = ext_parsed.edits;
            }
        } else {
            xmp_parsed = Some(ext_parsed);
        }
    }

    // Reconcile EXIF descriptive fallbacks -> IPTC-IIM -> XMP (MWG precedence: XMP > IPTC > EXIF)
    if let Some((desc, artist, copy, rating)) = exif_desc_fallback {
        if let Some(d) = desc {
            bundle.metadata.description = d;
        }
        if let Some(a) = artist {
            bundle.metadata.set_creators_semicolon(&a);
        }
        if let Some(c) = copy {
            bundle.metadata.copyright = c;
        }
        if let Some(r) = rating {
            bundle.metadata.rating = r;
        }
    }
    if let Some(iptc) = iptc_meta {
        bundle.metadata.merge_from(&iptc);
    }
    if let Some(xmp) = xmp_parsed {
        bundle.metadata.merge_from(&xmp.metadata);
        bundle.edits = xmp.edits;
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

/// Losslessly embed synchronized XMP (APP1) and IPTC-IIM (APP13 8BIM) into a JPEG file
/// without recompressing image pixels or touching EXIF/ICC profiles.
/// Performs read-back verification before atomically replacing the target file.
pub fn write_jpeg_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<()> {
    let original = std::fs::read(path).with_context(|| format!("read jpeg {}", path.display()))?;
    let updated = rewrite_jpeg_bytes(&original, meta, edits)?;
    // Verify the staged JPEG bytes parse back cleanly & match intended metadata before touching disk
    let read_back = parse_jpeg_bytes(&updated)
        .context("staged JPEG failed metadata read-back parse; original file left untouched")?;
    crate::metadata::verify_written_metadata(meta, &read_back.metadata)
        .context("staged JPEG metadata read-back mismatch; original file left untouched")?;
    atomic_write(path, &updated)
}

pub fn rewrite_jpeg_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<Vec<u8>> {
    rewrite_jpeg_bytes_inner(bytes, meta, edits, None)
}

/// Losslessly embed export XMP + IPTC-IIM into an encoded export JPEG (with CreatorTool,
/// `crs:AlreadyApplied="True"`, orientation normalization, and redaction region stripping).
pub fn rewrite_export_jpeg_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    export_opts: &XmpExportOptions<'_>,
) -> Result<Vec<u8>> {
    rewrite_jpeg_bytes_inner(bytes, meta, export_opts.baked_edits, Some(export_opts))
}

fn rewrite_jpeg_bytes_inner(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> Result<Vec<u8>> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(anyhow!("not a JPEG file"));
    }

    let mut before_meta: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut after_meta: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut existing_app13: Option<Vec<u8>> = None;
    let mut existing_xmp: Option<String> = None;
    let mut remainder_start = bytes.len();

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
            0xE0 => before_meta.push((marker, payload.to_vec())),
            0xE1 if payload.starts_with(EXIF_APP1_HEADER) => {
                before_meta.push((marker, payload.to_vec()));
            }
            0xE1 if payload.starts_with(XMP_APP1_HEADER) => {
                let xml_bytes = &payload[XMP_APP1_HEADER.len()..];
                existing_xmp = Some(String::from_utf8_lossy(xml_bytes).into_owned());
            }
            // Drop any stale ExtendedXMP segments so they never conflict with the freshly written XMP
            0xE1 if payload.starts_with(EXTENDED_XMP_APP1_HEADER) => {}
            0xED if payload.starts_with(PHOTOSHOP_3_HEADER) => {
                if let Some(buf) = existing_app13.as_mut() {
                    buf.extend_from_slice(&payload[PHOTOSHOP_3_HEADER.len()..]);
                } else {
                    existing_app13 = Some(payload.to_vec());
                }
            }
            other => after_meta.push((other, payload.to_vec())),
        }
    }

    let xmp_xml = if let Some(opts) = export_opts {
        let mut candidate = serialize_export_xmp(existing_xmp.as_deref(), meta, opts);
        // For rendered exports, baked develop metadata is optional — drop baked crs if >64KB
        // rather than losing descriptive IPTC/XMP metadata (matching SwiftExifWriteEngine).
        if XMP_APP1_HEADER.len() + candidate.len() + 2 > u16::MAX as usize
            && opts.baked_edits.is_some()
        {
            let slim_opts = XmpExportOptions {
                creator_tool: opts.creator_tool,
                baked_edits: None,
                strip_redaction_regions: opts.strip_redaction_regions,
                normalize_orientation: opts.normalize_orientation,
            };
            candidate = serialize_export_xmp(existing_xmp.as_deref(), meta, &slim_opts);
        }
        candidate
    } else {
        serialize_xmp_preserving(existing_xmp.as_deref(), meta, edits)
    };

    let mut xmp_payload = Vec::with_capacity(XMP_APP1_HEADER.len() + xmp_xml.len());
    xmp_payload.extend_from_slice(XMP_APP1_HEADER);
    xmp_payload.extend_from_slice(xmp_xml.as_bytes());
    if xmp_payload.len() + 2 > u16::MAX as usize {
        return Err(anyhow!(
            "XMP packet ({} bytes) exceeds 64 KB JPEG APP1 limit; file was not modified to prevent metadata loss",
            xmp_payload.len()
        ));
    }

    let app13_payload = build_app13_iptc(meta, existing_app13.as_deref());
    if app13_payload.len() + 2 > u16::MAX as usize {
        return Err(anyhow!(
            "IPTC APP13 segment ({} bytes) exceeds 64 KB JPEG limit; file was not modified",
            app13_payload.len()
        ));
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

/// Durable atomic write: writes to a private sibling temp file, fsyncs (`sync_all`),
/// preserves existing file permissions if present, atomically renames over `path`,
/// and cleans up the temp file on any failure.
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("file has no parent directory"))?;
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("photo");
    let existing_perms = std::fs::metadata(path).ok().map(|m| m.permissions());
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{file_name}.apa_tmp_{}_{}",
        std::process::id(),
        seq
    ));

    let write_res = (|| -> Result<()> {
        let mut f = std::fs::File::create(&tmp_path)
            .with_context(|| format!("create temp file {}", tmp_path.display()))?;
        f.write_all(data)
            .with_context(|| format!("write temp file {}", tmp_path.display()))?;
        f.sync_all()
            .with_context(|| format!("sync temp file {}", tmp_path.display()))?;
        if let Some(perms) = existing_perms {
            let _ = std::fs::set_permissions(&tmp_path, perms);
        }
        std::fs::rename(&tmp_path, path).with_context(|| {
            format!("atomic rename {} -> {}", tmp_path.display(), path.display())
        })?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res
}
