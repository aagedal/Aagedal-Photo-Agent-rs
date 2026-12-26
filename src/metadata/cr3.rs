use crate::metadata::exif::parse_cr3_tiff_blocks;
use crate::metadata::model::MetadataBundle;
use crate::metadata::xmp::parse_xmp;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Canon CR3 metadata UUID (`85c0b687-820f-11e0-8111-f4ce462b6a48`).
const UUID_CANON_META: [u8; 16] = [
    0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a,
    0x48,
];

/// Canon CR3 preview UUID (`eaf42b5e-1c98-4b88-b9fb-b7dc406e4d16`), containing `PRVW`.
const UUID_CANON_PRVW: [u8; 16] = [
    0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40, 0x6e, 0x4d,
    0x16,
];

/// Adobe XMP UUID (`be7acfcb-97a9-42e8-9c71-999491e3afac`).
const UUID_XMP: [u8; 16] = [
    0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf,
    0xac,
];

#[derive(Debug, Default)]
struct Cr3Index {
    cmt1: Option<Vec<u8>>,
    cmt2: Option<Vec<u8>>,
    cmt3: Option<Vec<u8>>,
    cmt4: Option<Vec<u8>>,
    xmp: Option<String>,
    c2pa_payload: Option<Vec<u8>>,
    thmb_range: Option<(u64, u64)>,
    prvw_range: Option<(u64, u64)>,
    full_jpeg_range: Option<(u64, u64)>,
}

pub fn is_cr3_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cr3"))
}

/// Read EXIF technical metadata + embedded XMP directly from a Canon CR3 ISOBMFF container
/// without requiring camera-model support in `rawler`.
pub fn read_cr3_metadata(path: &Path) -> Option<MetadataBundle> {
    let mut file = File::open(path).ok()?;
    let index = scan_cr3(&mut file, false)?;

    let mut bundle = MetadataBundle::default();
    let mut tech = parse_cr3_tiff_blocks(
        index.cmt1.as_deref(),
        index.cmt2.as_deref(),
        index.cmt3.as_deref(),
        index.cmt4.as_deref(),
    );
    if tech.bit_depth.is_none() {
        tech.bit_depth = Some(14);
    }
    if tech.color_space.is_none() {
        tech.color_space = Some("Canon CR3 RAW".to_string());
    }
    if let Some(c2pa_bytes) = &index.c2pa_payload {
        let c2pa = crate::metadata::icc::inspect_c2pa_payload(c2pa_bytes);
        if c2pa.has_c2pa {
            tech.has_c2pa = true;
            tech.c2pa_claim_generator = c2pa.claim_generator;
            tech.c2pa_author = c2pa.author;
            tech.c2pa_edited = c2pa.edited;
        }
    }
    bundle.technical = tech;

    if let Some(xml) = &index.xmp {
        let parsed = parse_xmp(xml);
        bundle.metadata.merge_from(&parsed.metadata);
        if parsed.edits.is_some() {
            bundle.edits = parsed.edits;
        }
    }
    if bundle.metadata.date_created.is_none() {
        bundle.metadata.date_created = bundle.technical.captured.clone();
    }
    if bundle.metadata.gps_latitude.is_none() && bundle.technical.gps_latitude.is_some() {
        bundle.metadata.gps_latitude = bundle.technical.gps_latitude;
        bundle.metadata.gps_longitude = bundle.technical.gps_longitude;
    }

    Some(bundle)
}

/// Extract an embedded JPEG preview/thumbnail or full-resolution JPEG from a Canon CR3 file,
/// along with its EXIF orientation (`1..=8`).
///
/// - When `want_full == false`: prefers `PRVW` (typically ~1620px HD JPEG), then `THMB`, then Track 1 full JPEG.
/// - When `want_full == true`: prefers Track 1 full-resolution embedded JPEG inside `mdat`, then `PRVW`, then `THMB`.
pub fn extract_cr3_jpeg(path: &Path, want_full: bool) -> Option<(Vec<u8>, u16, &'static str)> {
    let mut file = File::open(path).ok()?;
    let index = scan_cr3(&mut file, true)?;

    let orientation = parse_cr3_tiff_blocks(index.cmt1.as_deref(), None, None, None).orientation;

    let candidates: [(Option<(u64, u64)>, &'static str); 3] = if want_full {
        [
            (index.full_jpeg_range, "cr3-full-jpeg"),
            (index.prvw_range, "cr3-prvw"),
            (index.thmb_range, "cr3-thmb"),
        ]
    } else {
        [
            (index.prvw_range, "cr3-prvw"),
            (index.thmb_range, "cr3-thmb"),
            (index.full_jpeg_range, "cr3-full-jpeg"),
        ]
    };

    for (range_opt, kind) in candidates {
        if let Some((offset, len)) = range_opt
            && let Some(raw) = read_range(&mut file, offset, len)
            && let Some(jpeg) = extract_jpeg_slice(&raw)
        {
            return Some((jpeg, orientation, kind));
        }
    }
    None
}

fn scan_cr3<R: Read + Seek>(reader: &mut R, find_images: bool) -> Option<Cr3Index> {
    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;

    // Quick ftyp verification
    let mut head = [0u8; 16];
    if reader.read_exact(&mut head).is_err() {
        return None;
    }
    if &head[4..8] != b"ftyp" || &head[8..12] != b"crx " {
        return None;
    }

    let mut index = Cr3Index::default();
    let mut pos = 0u64;

    while pos + 8 <= file_len {
        let Some((btype, header_len, box_size)) = read_box_header(reader, pos, file_len) else {
            break;
        };
        let payload_start = pos + header_len;
        let box_end = pos + box_size;

        match &btype {
            b"moov" => {
                // `moov` is tiny (~50–150 KB); read it in one shot for fast zero-seek parsing
                if box_size <= 4 * 1024 * 1024
                    && let Some(moov_bytes) = read_range(reader, payload_start, box_end - payload_start)
                {
                    parse_moov(&moov_bytes, payload_start, &mut index, find_images);
                }
            }
            b"uuid" => {
                if box_end - payload_start >= 16 {
                    let mut uuid = [0u8; 16];
                    if reader.seek(SeekFrom::Start(payload_start)).is_ok()
                        && reader.read_exact(&mut uuid).is_ok()
                    {
                        if uuid == UUID_XMP {
                            let xml_len = (box_end - payload_start - 16).min(2 * 1024 * 1024);
                            if let Some(xml_bytes) =
                                read_range(reader, payload_start + 16, xml_len)
                            {
                                index.xmp = Some(String::from_utf8_lossy(&xml_bytes).into_owned());
                            }
                        } else if find_images && uuid == UUID_CANON_PRVW {
                            // Canon PRVW uuid has an 8-byte header before the nested `PRVW` box
                            let sub_start = payload_start + 16 + 8;
                            if sub_start + 8 <= box_end
                                && let Some((sub_type, sub_hdr, sub_size)) =
                                    read_box_header(reader, sub_start, box_end)
                                && &sub_type == b"PRVW"
                            {
                                index.prvw_range =
                                    Some((sub_start + sub_hdr, sub_size.saturating_sub(sub_hdr)));
                            }
                        }
                    }
                }
            }
            b"jumb" => {
                let len = (box_end - payload_start).min(4 * 1024 * 1024);
                if let Some(jumb_bytes) = read_range(reader, payload_start, len) {
                    index.c2pa_payload = Some(jumb_bytes);
                }
            }
            b"mdat" => {
                // Skip past sensor data without reading it
            }
            _ => {}
        }

        pos = box_end;
    }

    Some(index)
}

fn parse_moov(buf: &[u8], moov_file_offset: u64, index: &mut Cr3Index, find_images: bool) {
    let mut pos = 0usize;
    let mut first_trak_seen = false;

    while pos + 8 <= buf.len() {
        let Some((btype, hdr, size)) = parse_box_header_slice(buf, pos) else {
            break;
        };
        let payload = &buf[pos + hdr..pos + size];
        let payload_file_off = moov_file_offset + (pos + hdr) as u64;

        match &btype {
            b"uuid" if payload.len() >= 16 && payload[..16] == UUID_CANON_META => {
                parse_canon_meta_boxes(&payload[16..], payload_file_off + 16, index, find_images);
            }
            b"trak" if find_images && !first_trak_seen => {
                first_trak_seen = true;
                if let Some((off, len)) = extract_trak_first_sample(payload) {
                    index.full_jpeg_range = Some((off, len));
                }
            }
            _ => {}
        }

        pos += size;
    }
}

fn parse_canon_meta_boxes(
    buf: &[u8],
    base_file_offset: u64,
    index: &mut Cr3Index,
    find_images: bool,
) {
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let Some((btype, hdr, size)) = parse_box_header_slice(buf, pos) else {
            break;
        };
        let payload = &buf[pos + hdr..pos + size];
        match &btype {
            b"CMT1" => index.cmt1 = Some(payload.to_vec()),
            b"CMT2" => index.cmt2 = Some(payload.to_vec()),
            b"CMT3" => index.cmt3 = Some(payload.to_vec()),
            b"CMT4" => index.cmt4 = Some(payload.to_vec()),
            b"THMB" if find_images => {
                index.thmb_range = Some((
                    base_file_offset + (pos + hdr) as u64,
                    (size - hdr) as u64,
                ));
            }
            _ => {}
        }
        pos += size;
    }
}

/// Walk `trak -> mdia -> minf -> stbl` and extract `(file_offset, byte_len)` of sample 0
/// (Track 1 in Canon CR3 holds the full-resolution embedded JPEG!).
fn extract_trak_first_sample(trak: &[u8]) -> Option<(u64, u64)> {
    let mdia = find_child_box(trak, b"mdia")?;
    let minf = find_child_box(mdia, b"minf")?;
    let stbl = find_child_box(minf, b"stbl")?;

    let stsz = find_child_box(stbl, b"stsz")?;
    if stsz.len() < 12 {
        return None;
    }
    let sample_size = u32::from_be_bytes([stsz[4], stsz[5], stsz[6], stsz[7]]) as u64;
    let len = if sample_size > 0 {
        sample_size
    } else if stsz.len() >= 16 {
        u32::from_be_bytes([stsz[12], stsz[13], stsz[14], stsz[15]]) as u64
    } else {
        return None;
    };

    let offset = if let Some(co64) = find_child_box(stbl, b"co64")
        && co64.len() >= 16
    {
        u64::from_be_bytes([
            co64[8], co64[9], co64[10], co64[11], co64[12], co64[13], co64[14], co64[15],
        ])
    } else if let Some(stco) = find_child_box(stbl, b"stco")
        && stco.len() >= 12
    {
        u32::from_be_bytes([stco[8], stco[9], stco[10], stco[11]]) as u64
    } else {
        return None;
    };

    if len > 128 && len < 64 * 1024 * 1024 {
        Some((offset, len))
    } else {
        None
    }
}

fn find_child_box<'a>(parent: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
    let mut pos = 0usize;
    while pos + 8 <= parent.len() {
        let (btype, hdr, size) = parse_box_header_slice(parent, pos)?;
        if &btype == target {
            return Some(&parent[pos + hdr..pos + size]);
        }
        pos += size;
    }
    None
}

fn parse_box_header_slice(buf: &[u8], pos: usize) -> Option<([u8; 4], usize, usize)> {
    if pos + 8 > buf.len() {
        return None;
    }
    let size32 = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as u64;
    let btype = [buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]];
    let (hdr, size) = if size32 == 1 {
        if pos + 16 > buf.len() {
            return None;
        }
        let s64 = u64::from_be_bytes([
            buf[pos + 8],
            buf[pos + 9],
            buf[pos + 10],
            buf[pos + 11],
            buf[pos + 12],
            buf[pos + 13],
            buf[pos + 14],
            buf[pos + 15],
        ]);
        (16usize, usize::try_from(s64).ok()?)
    } else if size32 == 0 {
        (8usize, buf.len() - pos)
    } else {
        (8usize, size32 as usize)
    };
    if size < hdr || pos.checked_add(size).is_none_or(|end| end > buf.len()) {
        return None;
    }
    Some((btype, hdr, size))
}

fn read_box_header<R: Read + Seek>(
    reader: &mut R,
    pos: u64,
    limit: u64,
) -> Option<([u8; 4], u64, u64)> {
    if pos.checked_add(8).is_none_or(|end| end > limit) {
        return None;
    }
    reader.seek(SeekFrom::Start(pos)).ok()?;
    let mut hdr8 = [0u8; 8];
    reader.read_exact(&mut hdr8).ok()?;
    let size32 = u32::from_be_bytes([hdr8[0], hdr8[1], hdr8[2], hdr8[3]]) as u64;
    let btype = [hdr8[4], hdr8[5], hdr8[6], hdr8[7]];

    let (hdr_len, box_size) = if size32 == 1 {
        if pos.checked_add(16).is_none_or(|end| end > limit) {
            return None;
        }
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext).ok()?;
        (16u64, u64::from_be_bytes(ext))
    } else if size32 == 0 {
        (8u64, limit - pos)
    } else {
        (8u64, size32)
    };

    if box_size < hdr_len || pos.checked_add(box_size).is_none_or(|end| end > limit) {
        return None;
    }
    Some((btype, hdr_len, box_size))
}

fn read_range<R: Read + Seek>(reader: &mut R, offset: u64, len: u64) -> Option<Vec<u8>> {
    if len == 0 || len > 64 * 1024 * 1024 {
        return None;
    }
    reader.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// Locate the JPEG SOI (`FF D8 FF`) within a CR3 `PRVW` / `THMB` / Track 1 payload and return the JPEG bytes.
fn extract_jpeg_slice(raw: &[u8]) -> Option<Vec<u8>> {
    let search_limit = raw.len().min(64);
    for i in 0..search_limit.saturating_sub(2) {
        if raw[i] == 0xFF && raw[i + 1] == 0xD8 && raw[i + 2] == 0xFF {
            return Some(raw[i..].to_vec());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn make_box(btype: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn parses_synthetic_cr3_prvw_and_xmp_boxes() {
        // Minimal synthetic CR3 containing ftyp + moov + XMP uuid + PRVW uuid
        let mut file_bytes = Vec::new();
        file_bytes.extend_from_slice(&make_box(b"ftyp", b"crx \0\0\0\x01crx isom"));

        let mut canon_meta = Vec::new();
        canon_meta.extend_from_slice(&UUID_CANON_META);
        let thmb_payload = [0u8; 16]
            .into_iter()
            .chain([0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x04, 0xFF, 0xD9])
            .collect::<Vec<_>>();
        canon_meta.extend_from_slice(&make_box(b"THMB", &thmb_payload));
        let moov = make_box(b"moov", &make_box(b"uuid", &canon_meta));
        file_bytes.extend_from_slice(&moov);

        let mut xmp_payload = Vec::new();
        xmp_payload.extend_from_slice(&UUID_XMP);
        xmp_payload.extend_from_slice(
            br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description photoshop:Headline="Canon R1 Test" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"/></rdf:RDF></x:xmpmeta>"#,
        );
        file_bytes.extend_from_slice(&make_box(b"uuid", &xmp_payload));

        let mut prvw_inner = vec![0u8; 16];
        prvw_inner.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0xFF, 0xD9]);
        let mut prvw_uuid = Vec::new();
        prvw_uuid.extend_from_slice(&UUID_CANON_PRVW);
        prvw_uuid.extend_from_slice(&[0u8; 8]);
        prvw_uuid.extend_from_slice(&make_box(b"PRVW", &prvw_inner));
        file_bytes.extend_from_slice(&make_box(b"uuid", &prvw_uuid));

        let mut cursor = Cursor::new(&file_bytes);
        let idx = scan_cr3(&mut cursor, true).expect("scan synthetic cr3");
        assert!(idx.thmb_range.is_some());
        assert!(idx.prvw_range.is_some());
        assert!(idx.xmp.as_deref().unwrap().contains("Canon R1 Test"));

        let (off, len) = idx.prvw_range.unwrap();
        let raw = read_range(&mut cursor, off, len).unwrap();
        let jpeg = extract_jpeg_slice(&raw).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8, 0xFF, 0xE0]));
    }

    #[test]
    fn real_cr3_smoke_if_env_provided() {
        let Ok(path_str) = std::env::var("APA_TEST_CR3") else {
            return;
        };
        let path = Path::new(&path_str);
        let bundle = read_cr3_metadata(path).expect("read cr3 metadata");
        let (prvw, orient, kind) = extract_cr3_jpeg(path, false).expect("extract preview");
        let prvw_img = image::load_from_memory(&prvw).expect("decode preview jpeg");
        let (full, _, full_kind) = extract_cr3_jpeg(path, true).expect("extract full jpeg");
        let full_img = image::load_from_memory(&full).expect("decode full jpeg");
        eprintln!(
            "CR3 OK: camera={:?} lens={:?} iso={:?} shutter={:?} ap={:?} fl={:?} orient={} prvw={}({}x{}) full={}({}x{})",
            bundle.technical.camera,
            bundle.technical.lens,
            bundle.technical.iso,
            bundle.technical.shutter,
            bundle.technical.aperture,
            bundle.technical.focal_length,
            orient,
            kind,
            prvw_img.width(),
            prvw_img.height(),
            full_kind,
            full_img.width(),
            full_img.height(),
        );
        assert!(bundle.technical.camera.is_some());
        assert!(prvw_img.width() >= 160);
        assert!(full_img.width() >= prvw_img.width());
    }
}
