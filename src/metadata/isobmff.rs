//! Pure-Rust ISOBMFF metadata reader for HEIC, HEIF, HIF, and AVIF containers.
//! Parses `meta` (FullBox) -> `iinf`/`infe` + `iloc` + `idat` + `iprp`/`ipco` to extract:
//! - EXIF item (4-byte offset prefix + TIFF)
//! - XMP `mime` (`application/rdf+xml`) item
//! - Image dimensions (`ispe`), bit depth (`pixi`), color profile/CICP (`colr`), and C2PA (`jumb`).

use crate::metadata::exif::parse_tiff_full;
use crate::metadata::icc::{color_space_from_cicp, inspect_c2pa_payload, parse_icc_description};
use crate::metadata::model::MetadataBundle;
use crate::metadata::tiff::bundle_from_parsed_tiff;
use crate::metadata::xmp::parse_xmp;
use anyhow::{Context, Result, anyhow};
use std::collections::HashMap;
use std::path::Path;

pub fn read_isobmff_metadata(path: &Path) -> Result<MetadataBundle> {
    let bytes = std::fs::read(path).with_context(|| format!("read isobmff {}", path.display()))?;
    parse_isobmff_bytes(&bytes)
}

pub fn parse_isobmff_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    if bytes.len() < 12 {
        return Err(anyhow!("ISOBMFF file too small"));
    }

    let mut bundle = MetadataBundle::default();
    let mut meta_payload: Option<&[u8]> = None;
    let mut c2pa_payload: Option<&[u8]> = None;
    let mut has_ftyp = false;

    for (btype, payload) in iter_boxes(bytes) {
        match &btype {
            b"ftyp" => has_ftyp = true,
            b"meta" if meta_payload.is_none() => meta_payload = Some(payload),
            b"jumb" if c2pa_payload.is_none() => c2pa_payload = Some(payload),
            _ => {}
        }
    }
    if !has_ftyp {
        return Err(anyhow!("missing ISOBMFF ftyp box"));
    }

    let mut exif_tiff: Option<Vec<u8>> = None;
    let mut xmp_xml: Option<String> = None;
    let mut dims: Option<(u32, u32)> = None;
    let mut bit_depth: Option<u8> = None;
    let mut color_space: Option<String> = None;

    if let Some(meta) = meta_payload
        && meta.len() >= 4
    {
        // `meta` is a FullBox (4-byte version+flags prefix)
        let children = &meta[4..];
        let mut exif_item_ids: Vec<u32> = Vec::new();
        let mut xmp_item_ids: Vec<u32> = Vec::new();
        let mut iloc_bytes: Option<&[u8]> = None;
        let mut idat_bytes: Option<&[u8]> = None;

        for (btype, payload) in iter_boxes(children) {
            match &btype {
                b"iinf" => {
                    parse_iinf(payload, &mut exif_item_ids, &mut xmp_item_ids);
                }
                b"iloc" => {
                    iloc_bytes = Some(payload);
                }
                b"idat" => {
                    idat_bytes = Some(payload);
                }
                b"iprp" => {
                    for (pt, pp) in iter_boxes(payload) {
                        if &pt == b"ipco" {
                            for (ct, cp) in iter_boxes(pp) {
                                match &ct {
                                    b"ispe" if cp.len() >= 12 => {
                                        let w = u32::from_be_bytes([cp[4], cp[5], cp[6], cp[7]]);
                                        let h = u32::from_be_bytes([cp[8], cp[9], cp[10], cp[11]]);
                                        if dims.is_none_or(|(pw, ph)| (w as u64) * (h as u64) > (pw as u64) * (ph as u64)) {
                                            dims = Some((w, h));
                                        }
                                    }
                                    b"pixi" if cp.len() >= 6 => {
                                        let num_ch = cp[4] as usize;
                                        if num_ch > 0 && cp.len() >= 5 + num_ch {
                                            bit_depth = Some(cp[5]);
                                        }
                                    }
                                    b"colr" if cp.len() >= 8 => {
                                        let ctype = &cp[0..4];
                                        if ctype == b"prof" || ctype == b"rICC" {
                                            if let Some(desc) = parse_icc_description(&cp[4..]) {
                                                color_space = Some(desc);
                                            }
                                        } else if ctype == b"nclx" && cp.len() >= 10 && color_space.is_none() {
                                            let primaries = u16::from_be_bytes([cp[4], cp[5]]);
                                            let transfer = u16::from_be_bytes([cp[6], cp[7]]);
                                            color_space = Some(color_space_from_cicp(primaries, transfer));
                                        }
                                    }
                                    b"Exif" if exif_tiff.is_none() => {
                                        if let Some(t) = strip_exif_prefix(cp) {
                                            exif_tiff = Some(t.to_vec());
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                b"jumb" if c2pa_payload.is_none() => {
                    c2pa_payload = Some(payload);
                }
                _ => {}
            }
        }

        if let Some(iloc) = iloc_bytes {
            let locs = parse_iloc(iloc);
            for id in &exif_item_ids {
                if exif_tiff.is_none()
                    && let Some(raw) = resolve_item_bytes(locs.get(id), bytes, idat_bytes)
                    && let Some(t) = strip_exif_prefix(&raw)
                {
                    exif_tiff = Some(t.to_vec());
                }
            }
            for id in &xmp_item_ids {
                if xmp_xml.is_none()
                    && let Some(raw) = resolve_item_bytes(locs.get(id), bytes, idat_bytes)
                {
                    xmp_xml = Some(String::from_utf8_lossy(&raw).into_owned());
                }
            }
        }
    }

    if let Some(tiff) = &exif_tiff
        && let Some(parsed) = parse_tiff_full(tiff)
    {
        bundle = bundle_from_parsed_tiff(parsed);
    }

    if let Some((w, h)) = dims {
        bundle.technical.width = w;
        bundle.technical.height = h;
    }
    if bit_depth.is_some() {
        bundle.technical.bit_depth = bit_depth;
    }
    if color_space.is_some() {
        bundle.technical.color_space = color_space;
    }

    if let Some(c2pa_bytes) = c2pa_payload {
        let c2pa = inspect_c2pa_payload(c2pa_bytes);
        if c2pa.has_c2pa {
            bundle.technical.has_c2pa = true;
            bundle.technical.c2pa_claim_generator = c2pa.claim_generator;
            bundle.technical.c2pa_author = c2pa.author;
            bundle.technical.c2pa_edited = c2pa.edited;
        }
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

fn strip_exif_prefix(data: &[u8]) -> Option<&[u8]> {
    if data.len() <= 4 {
        return None;
    }
    let off = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let start = 4usize.checked_add(off)?;
    if start < data.len() {
        Some(&data[start..])
    } else {
        None
    }
}

fn iter_boxes(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let size32 = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as usize;
        let btype: [u8; 4] = buf[pos + 4..pos + 8].try_into().unwrap();
        let (hdr, size) = if size32 == 1 {
            if pos.checked_add(16).is_none_or(|end| end > buf.len()) {
                break;
            }
            let Ok(s64) = usize::try_from(u64::from_be_bytes(buf[pos + 8..pos + 16].try_into().unwrap())) else {
                break;
            };
            (16usize, s64)
        } else if size32 == 0 {
            (8usize, buf.len() - pos)
        } else {
            (8usize, size32)
        };
        let Some(box_end) = pos.checked_add(size) else {
            break;
        };
        if size < hdr || box_end > buf.len() {
            break;
        }
        out.push((btype, &buf[pos + hdr..box_end]));
        pos = box_end;
    }
    out
}

fn parse_iinf(payload: &[u8], exif_ids: &mut Vec<u32>, xmp_ids: &mut Vec<u32>) {
    if payload.len() < 6 {
        return;
    }
    let version = payload[0];
    let start = if version == 0 { 6 } else { 8 };
    if start > payload.len() {
        return;
    }
    for (btype, infe) in iter_boxes(&payload[start..]) {
        if &btype != b"infe" || infe.len() < 12 {
            continue;
        }
        let ver = infe[0];
        let (item_id, type_off) = if ver == 2 {
            let id = u16::from_be_bytes([infe[4], infe[5]]) as u32;
            (id, 8usize)
        } else if ver == 3 && infe.len() >= 14 {
            let id = u32::from_be_bytes([infe[4], infe[5], infe[6], infe[7]]);
            (id, 10usize)
        } else {
            continue;
        };
        if type_off + 4 > infe.len() {
            continue;
        }
        let item_type = &infe[type_off..type_off + 4];
        if item_type == b"Exif" {
            exif_ids.push(item_id);
        } else if item_type == b"mime" {
            let tail = &infe[type_off + 4..];
            if tail.windows(19).any(|w| w == b"application/rdf+xml")
                || tail.windows(3).any(|w| w == b"xmp")
            {
                xmp_ids.push(item_id);
            }
        }
    }
}

struct IlocItem {
    construction_method: u8,
    base_offset: u64,
    extents: Vec<(u64, u64)>,
}

fn parse_iloc(payload: &[u8]) -> HashMap<u32, IlocItem> {
    let mut map = HashMap::new();
    if payload.len() < 8 {
        return map;
    }
    let version = payload[0];
    let offset_size = ((payload[4] >> 4) & 0x0F) as usize;
    let length_size = (payload[4] & 0x0F) as usize;
    let base_offset_size = ((payload[5] >> 4) & 0x0F) as usize;
    let index_size = if version == 1 || version == 2 {
        (payload[5] & 0x0F) as usize
    } else {
        0
    };

    let mut pos = 6usize;
    let item_count = if version < 2 {
        if pos + 2 > payload.len() {
            return map;
        }
        let c = u16::from_be_bytes([payload[pos], payload[pos + 1]]) as usize;
        pos += 2;
        c
    } else {
        if pos + 4 > payload.len() {
            return map;
        }
        let c = u32::from_be_bytes([
            payload[pos],
            payload[pos + 1],
            payload[pos + 2],
            payload[pos + 3],
        ]) as usize;
        pos += 4;
        c
    };

    for _ in 0..item_count.min(4096) {
        let item_id = if version < 2 {
            if pos + 2 > payload.len() {
                break;
            }
            let id = u16::from_be_bytes([payload[pos], payload[pos + 1]]) as u32;
            pos += 2;
            id
        } else {
            if pos + 4 > payload.len() {
                break;
            }
            let id = u32::from_be_bytes([
                payload[pos],
                payload[pos + 1],
                payload[pos + 2],
                payload[pos + 3],
            ]);
            pos += 4;
            id
        };

        let construction_method = if version == 1 || version == 2 {
            if pos + 2 > payload.len() {
                break;
            }
            let cm = payload[pos + 1] & 0x0F;
            pos += 2;
            cm
        } else {
            0
        };

        if pos + 2 > payload.len() {
            break;
        }
        pos += 2; // data_reference_index

        let Some(base_offset) = read_sized_uint(payload, &mut pos, base_offset_size) else {
            break;
        };
        if pos + 2 > payload.len() {
            break;
        }
        let extent_count = u16::from_be_bytes([payload[pos], payload[pos + 1]]) as usize;
        pos += 2;

        let mut extents = Vec::with_capacity(extent_count.min(64));
        let mut parse_failed = false;
        for _ in 0..extent_count {
            if (version == 1 || version == 2) && index_size > 0 {
                if read_sized_uint(payload, &mut pos, index_size).is_none() {
                    parse_failed = true;
                    break;
                }
            }
            let Some(ext_off) = read_sized_uint(payload, &mut pos, offset_size) else {
                parse_failed = true;
                break;
            };
            let Some(ext_len) = read_sized_uint(payload, &mut pos, length_size) else {
                parse_failed = true;
                break;
            };
            if extents.len() < 64 {
                extents.push((ext_off, ext_len));
            }
        }
        if parse_failed {
            break;
        }

        map.insert(
            item_id,
            IlocItem {
                construction_method,
                base_offset,
                extents,
            },
        );
    }
    map
}

fn read_sized_uint(buf: &[u8], pos: &mut usize, size: usize) -> Option<u64> {
    if size == 0 {
        return Some(0);
    }
    if size > 8 || *pos + size > buf.len() {
        return None;
    }
    let mut val = 0u64;
    for &b in &buf[*pos..*pos + size] {
        val = (val << 8) | (b as u64);
    }
    *pos += size;
    Some(val)
}

fn resolve_item_bytes(
    item: Option<&IlocItem>,
    file_bytes: &[u8],
    idat: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let item = item?;
    let source = match item.construction_method {
        0 => file_bytes,
        1 => idat?,
        _ => return None,
    };
    let mut out = Vec::new();
    for &(off, len) in &item.extents {
        let start = item.base_offset.checked_add(off)? as usize;
        let end = start.checked_add(len as usize)?;
        if end > source.len() || out.len() + (end - start) > 8 * 1024 * 1024 {
            return None;
        }
        out.extend_from_slice(&source[start..end]);
    }
    if out.is_empty() { None } else { Some(out) }
}
