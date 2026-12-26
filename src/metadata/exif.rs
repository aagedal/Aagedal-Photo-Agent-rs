use crate::metadata::icc::{inspect_c2pa_payload, parse_icc_description};
use crate::metadata::makernote::{MakerNoteInfo, parse_canon_cmt3, parse_maker_note};
use crate::metadata::model::{PhotoMetadata, TechnicalMeta};

pub const EXIF_APP1_HEADER: &[u8] = b"Exif\0\0";

/// Complete metadata parsed from a TIFF/EXIF container (including embedded XMP/IPTC/ICC/C2PA).
#[derive(Debug, Clone, Default)]
pub struct ParsedTiffMetadata {
    pub technical: TechnicalMeta,
    pub embedded_xmp: Option<String>,
    pub embedded_iptc_naa: Option<Vec<u8>>,
    pub embedded_photoshop_irb: Option<Vec<u8>>,
    pub embedded_icc: Option<Vec<u8>>,
    pub exif_description: Option<String>,
    pub exif_artist: Option<String>,
    pub exif_copyright: Option<String>,
    pub exif_rating: Option<u8>,
}

/// Parse EXIF TIFF IFDs from a JPEG APP1 `Exif\0\0` payload into `TechnicalMeta`.
pub fn parse_exif_app1(payload: &[u8]) -> Option<TechnicalMeta> {
    parse_exif_app1_full(payload).map(|p| p.technical)
}

/// Parse full EXIF + descriptive fallbacks + ICC/C2PA from a JPEG APP1 `Exif\0\0` payload.
pub fn parse_exif_app1_full(payload: &[u8]) -> Option<ParsedTiffMetadata> {
    if !payload.starts_with(EXIF_APP1_HEADER) {
        return None;
    }
    parse_tiff_full(&payload[EXIF_APP1_HEADER.len()..])
}

/// Parse a raw TIFF byte slice (starting with `II` or `MM`) for camera/EXIF/GPS tags.
pub fn parse_tiff_exif(tiff: &[u8]) -> Option<TechnicalMeta> {
    parse_tiff_full(tiff).map(|p| p.technical)
}

/// Locate the embedded TIFF/EXIF byte slice inside any TIFF-based or custom-header RAW container
/// (ARW, NEF, NRW, CR2, DNG, ORF, RW2, PEF, SRW, 3FR, FFF, RAF, MRW, IIQ).
pub fn extract_tiff_from_raw_bytes(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 12 {
        return None;
    }

    // 1. Fujifilm RAF ("FUJIFILMCCD-RAW"): embedded JPEG at big-endian u32 offset 84, len 88
    if bytes.len() >= 108 && bytes.starts_with(b"FUJIFILMCCD-RAW") {
        let jpeg_off = u32::from_be_bytes([bytes[84], bytes[85], bytes[86], bytes[87]]) as usize;
        let jpeg_len = u32::from_be_bytes([bytes[88], bytes[89], bytes[90], bytes[91]]) as usize;
        if jpeg_off > 0
            && jpeg_len > 12
            && let Some(end) = jpeg_off.checked_add(jpeg_len)
            && end <= bytes.len()
        {
            let jpeg = &bytes[jpeg_off..end];
            if let Some(tiff) = find_exif_tiff_in_jpeg_slice(jpeg) {
                return Some(tiff);
            }
        }
        return None;
    }

    // 2. Minolta MRW ("\0MRM" or "\0MRI"): scan header blocks for "TTW"
    if bytes[0] == 0x00 && bytes[1] == b'M' && bytes[2] == b'R' && (bytes[3] == b'M' || bytes[3] == b'I')
    {
        let hdr_len = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        let hdr_end = 8usize.saturating_add(hdr_len).min(bytes.len());
        let mut off = 8usize;
        while off + 8 <= hdr_end {
            let tag = &bytes[off..off + 4];
            let block_len = u32::from_be_bytes([
                bytes[off + 4],
                bytes[off + 5],
                bytes[off + 6],
                bytes[off + 7],
            ]) as usize;
            let body_start = off + 8;
            let body_end = body_start.saturating_add(block_len).min(hdr_end);
            if tag.contains(&b'T') && tag.contains(&b'W') && body_end > body_start + 8 {
                let inner = &bytes[body_start..body_end];
                if is_tiff_like_header(inner) {
                    return Some(inner);
                }
            }
            if body_end <= off {
                break;
            }
            off = body_end;
        }
        return None;
    }

    // 3. Phase One IIQ ("IIIIIIII" variant): TIFF offset at bytes 8..12 LE
    if bytes.len() >= 16 && bytes[..8].iter().all(|&b| b == b'I') {
        let tiff_off = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        if tiff_off > 0 && tiff_off + 8 <= bytes.len() {
            let inner = &bytes[tiff_off..];
            if is_tiff_like_header(inner) {
                return Some(inner);
            }
        }
    }

    // 4. Standard TIFF / BigTIFF / ORF / RW2 header directly at offset 0
    if is_tiff_like_header(bytes) {
        return Some(bytes);
    }

    None
}

fn find_exif_tiff_in_jpeg_slice(jpeg: &[u8]) -> Option<&[u8]> {
    if jpeg.len() < 12 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 4 <= jpeg.len() {
        if jpeg[pos] != 0xFF {
            break;
        }
        while pos < jpeg.len() && jpeg[pos] == 0xFF {
            pos += 1;
        }
        if pos >= jpeg.len() {
            break;
        }
        let marker = jpeg[pos];
        pos += 1;
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue;
        }
        if pos + 2 > jpeg.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([jpeg[pos], jpeg[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > jpeg.len() {
            break;
        }
        let payload = &jpeg[pos + 2..pos + seg_len];
        if marker == 0xE1 && payload.starts_with(EXIF_APP1_HEADER) {
            return Some(&payload[EXIF_APP1_HEADER.len()..]);
        }
        pos += seg_len;
    }
    None
}

fn is_tiff_like_header(buf: &[u8]) -> bool {
    parse_tiff_header(buf).is_some()
}

/// Parse complete TIFF/EXIF/SubIFDs/GPS/MakerNote/XMP/IPTC/ICC/C2PA from raw TIFF bytes.
pub fn parse_tiff_full(tiff: &[u8]) -> Option<ParsedTiffMetadata> {
    let header = parse_tiff_header(tiff)?;
    let mut out = ParsedTiffMetadata::default();

    let ifd0_ptrs = parse_ifd0_into(tiff, header.ifd0_offset, header.le, header.big_tiff, &mut out);

    // Traverse SubIFDs (0x014A) to find full-resolution dimensions & bit depth (DNG, NEF, ARW, TIFF)
    let mut best_area = (out.technical.width as u64) * (out.technical.height as u64);
    for sub_off in ifd0_ptrs.sub_ifds {
        let (sw, sh, sbits, is_full_res) =
            parse_subifd_dimensions(tiff, sub_off, header.le, header.big_tiff);
        let area = (sw as u64) * (sh as u64);
        if area > best_area || (is_full_res && area > 0 && best_area == 0) {
            best_area = area;
            out.technical.width = sw;
            out.technical.height = sh;
            if sbits.is_some() {
                out.technical.bit_depth = sbits;
            }
        }
    }

    if let Some(off) = ifd0_ptrs.exif_ifd {
        let make_copy = out.technical.make.clone();
        parse_exif_ifd_into(
            tiff,
            off,
            header.le,
            header.big_tiff,
            make_copy.as_deref(),
            &mut out.technical,
        );
    }
    if let Some(off) = ifd0_ptrs.gps_ifd {
        parse_gps_ifd_into(tiff, off, header.le, header.big_tiff, &mut out.technical);
    }

    // Apply ICC profile description (preferred over coarse EXIF ColorSpace tag)
    if let Some(icc_bytes) = &out.embedded_icc
        && let Some(desc) = parse_icc_description(icc_bytes)
    {
        out.technical.color_space = Some(desc);
    }

    Some(out)
}

/// Parse Canon CR3 separate TIFF containers (`CMT1` = IFD0, `CMT2` = ExifIFD, `CMT3` = MakerNote, `CMT4` = GPSIFD).
pub fn parse_cr3_tiff_blocks(
    cmt1: Option<&[u8]>,
    cmt2: Option<&[u8]>,
    cmt3: Option<&[u8]>,
    cmt4: Option<&[u8]>,
) -> TechnicalMeta {
    let mut out = ParsedTiffMetadata::default();
    if let Some(b) = cmt1
        && let Some(h) = parse_tiff_header(b)
    {
        parse_ifd0_into(b, h.ifd0_offset, h.le, h.big_tiff, &mut out);
    }
    if let Some(b) = cmt2
        && let Some(h) = parse_tiff_header(b)
    {
        let make_copy = out.technical.make.clone();
        parse_exif_ifd_into(
            b,
            h.ifd0_offset,
            h.le,
            h.big_tiff,
            make_copy.as_deref(),
            &mut out.technical,
        );
    }
    if let Some(b) = cmt3 {
        let mn = parse_canon_cmt3(b);
        apply_makernote_info(&mn, &mut out.technical);
    }
    if let Some(b) = cmt4
        && let Some(h) = parse_tiff_header(b)
    {
        parse_gps_ifd_into(b, h.ifd0_offset, h.le, h.big_tiff, &mut out.technical);
    }
    out.technical
}

fn apply_makernote_info(mn: &MakerNoteInfo, tech: &mut TechnicalMeta) {
    if tech.lens.is_none() && mn.lens_model.is_some() {
        tech.lens = mn.lens_model.clone();
    }
    if tech.lens_id.is_none() && mn.lens_id.is_some() {
        tech.lens_id = mn.lens_id.clone();
    }
    if tech.serial_number.is_none() && mn.serial_number.is_some() {
        tech.serial_number = mn.serial_number.clone();
    }
    if tech.software.is_none() && mn.firmware.is_some() {
        tech.software = mn.firmware.clone();
    }
    if tech.shutter_count.is_none() && mn.shutter_count.is_some() {
        tech.shutter_count = mn.shutter_count;
    }
    if tech.camera_temperature.is_none() && mn.camera_temperature.is_some() {
        tech.camera_temperature = mn.camera_temperature;
    }
}

#[derive(Debug, Clone, Copy)]
struct TiffHeaderInfo {
    le: bool,
    big_tiff: bool,
    ifd0_offset: usize,
}

fn parse_tiff_header(tiff: &[u8]) -> Option<TiffHeaderInfo> {
    if tiff.len() < 8 {
        return None;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let magic = read_u16(tiff, 2, le)?;
    match magic {
        // Classic TIFF (42), Olympus ORF (0x4F52 / 0x5352), Panasonic RW2 (0x0055)
        42 | 0x4F52 | 0x5352 | 0x0055 => {
            let ifd0_offset = read_u32(tiff, 4, le)? as usize;
            if ifd0_offset >= tiff.len() {
                return None;
            }
            Some(TiffHeaderInfo {
                le,
                big_tiff: false,
                ifd0_offset,
            })
        }
        // BigTIFF (43)
        43 => {
            if tiff.len() < 16 {
                return None;
            }
            let off_size = read_u16(tiff, 4, le)?;
            if off_size != 8 {
                return None;
            }
            let ifd0_offset = read_u64(tiff, 8, le)? as usize;
            if ifd0_offset >= tiff.len() {
                return None;
            }
            Some(TiffHeaderInfo {
                le,
                big_tiff: true,
                ifd0_offset,
            })
        }
        _ => None,
    }
}

#[derive(Default)]
struct Ifd0Pointers {
    exif_ifd: Option<usize>,
    gps_ifd: Option<usize>,
    sub_ifds: Vec<usize>,
}

fn parse_ifd0_into(
    tiff: &[u8],
    ifd0_offset: usize,
    le: bool,
    big_tiff: bool,
    out: &mut ParsedTiffMetadata,
) -> Ifd0Pointers {
    let mut ptrs = Ifd0Pointers::default();
    let mut make: Option<String> = None;
    let mut model: Option<String> = None;
    let mut is_thumbnail_ifd0 = false;

    for entry in iter_ifd(tiff, ifd0_offset, le, big_tiff) {
        match entry.tag {
            0x00FE => {
                // NewSubfileType: bit 0 = reduced-resolution thumbnail
                if let Some(v) = read_first_uint(tiff, &entry, le)
                    && (v & 1) != 0
                {
                    is_thumbnail_ifd0 = true;
                }
            }
            0x0100 => {
                if !is_thumbnail_ifd0
                    && out.technical.width == 0
                    && let Some(w) = read_first_uint(tiff, &entry, le)
                {
                    out.technical.width = w as u32;
                }
            }
            0x0101 => {
                if !is_thumbnail_ifd0
                    && out.technical.height == 0
                    && let Some(h) = read_first_uint(tiff, &entry, le)
                {
                    out.technical.height = h as u32;
                }
            }
            0x0102 => {
                if !is_thumbnail_ifd0
                    && out.technical.bit_depth.is_none()
                    && let Some(b) = read_first_uint(tiff, &entry, le)
                    && (1..=32).contains(&b)
                {
                    out.technical.bit_depth = Some(b as u8);
                }
            }
            0x010E => out.exif_description = read_ascii(tiff, &entry),
            0x010F => make = read_ascii(tiff, &entry),
            0x0110 => model = read_ascii(tiff, &entry),
            0x0112 => {
                if let Some(o) = read_first_uint(tiff, &entry, le)
                    && (1..=8).contains(&o)
                {
                    out.technical.orientation = o as u16;
                }
            }
            0x0131 => out.technical.software = read_ascii(tiff, &entry),
            0x0132 => {
                if out.technical.captured.is_none() {
                    out.technical.captured = read_ascii(tiff, &entry).map(normalize_exif_date);
                }
            }
            0x013B => out.exif_artist = read_ascii(tiff, &entry),
            0x014A => {
                // SubIFDs array (offsets to full-res RAW/TIFF sub-IFDs)
                for off in read_uint_vec(tiff, &entry, le, 16) {
                    if (off as usize) < tiff.len() {
                        ptrs.sub_ifds.push(off as usize);
                    }
                }
            }
            // Embedded XMP in TIFF/DNG/RAW (tag 700 / 0x02BC)
            0x02BC => {
                if let Some(bytes) = read_raw_bytes(tiff, &entry, 8 * 1024 * 1024) {
                    let s = String::from_utf8_lossy(bytes)
                        .trim_end_matches('\0')
                        .to_string();
                    if !s.trim().is_empty() {
                        out.embedded_xmp = Some(s);
                    }
                }
            }
            // Windows/EXIF Rating (0x4746) & RatingPercent (0x4749)
            0x4746 => {
                if let Some(r) = read_first_uint(tiff, &entry, le)
                    && r <= 5
                {
                    out.exif_rating = Some(r as u8);
                }
            }
            0x4749 => {
                if out.exif_rating.is_none()
                    && let Some(pct) = read_first_uint(tiff, &entry, le)
                {
                    let stars = match pct {
                        0 => 0,
                        1..=12 => 1,
                        13..=37 => 2,
                        38..=62 => 3,
                        63..=87 => 4,
                        _ => 5,
                    };
                    out.exif_rating = Some(stars);
                }
            }
            0x8298 => out.exif_copyright = read_ascii(tiff, &entry),
            // Embedded IPTC-NAA (tag 33723 / 0x83BB)
            0x83BB => {
                if let Some(bytes) = read_raw_bytes(tiff, &entry, 2 * 1024 * 1024) {
                    out.embedded_iptc_naa = Some(bytes.to_vec());
                }
            }
            // Embedded Photoshop IRB (tag 34377 / 0x8649)
            0x8649 => {
                if let Some(bytes) = read_raw_bytes(tiff, &entry, 4 * 1024 * 1024) {
                    out.embedded_photoshop_irb = Some(bytes.to_vec());
                }
            }
            0x8769 => ptrs.exif_ifd = read_first_uint(tiff, &entry, le).map(|v| v as usize),
            // Embedded ICC Profile (tag 34675 / 0x8773)
            0x8773 => {
                if let Some(bytes) = read_raw_bytes(tiff, &entry, 4 * 1024 * 1024) {
                    out.embedded_icc = Some(bytes.to_vec());
                }
            }
            0x8825 => ptrs.gps_ifd = read_first_uint(tiff, &entry, le).map(|v| v as usize),
            // Embedded C2PA JUMBF in TIFF (0xCD41)
            0xCD41 => {
                if let Some(bytes) = read_raw_bytes(tiff, &entry, 8 * 1024 * 1024) {
                    let c2pa = inspect_c2pa_payload(bytes);
                    if c2pa.has_c2pa {
                        out.technical.has_c2pa = true;
                        out.technical.c2pa_claim_generator = c2pa.claim_generator;
                        out.technical.c2pa_author = c2pa.author;
                        out.technical.c2pa_edited = c2pa.edited;
                    }
                }
            }
            _ => {}
        }
    }

    out.technical.make = make.clone();
    out.technical.model = model.clone();
    out.technical.camera = combine_make_model(make.as_deref(), model.as_deref());

    ptrs
}

fn parse_subifd_dimensions(
    tiff: &[u8],
    offset: usize,
    le: bool,
    big_tiff: bool,
) -> (u32, u32, Option<u8>, bool) {
    let mut w = 0u32;
    let mut h = 0u32;
    let mut bits: Option<u8> = None;
    let mut new_subfile: Option<u64> = None;

    for entry in iter_ifd(tiff, offset, le, big_tiff) {
        match entry.tag {
            0x00FE => new_subfile = read_first_uint(tiff, &entry, le),
            0x0100 => {
                if let Some(v) = read_first_uint(tiff, &entry, le) {
                    w = v as u32;
                }
            }
            0x0101 => {
                if let Some(v) = read_first_uint(tiff, &entry, le) {
                    h = v as u32;
                }
            }
            0x0102 => {
                if let Some(v) = read_first_uint(tiff, &entry, le)
                    && (1..=32).contains(&v)
                {
                    bits = Some(v as u8);
                }
            }
            _ => {}
        }
    }
    let is_full_res = new_subfile == Some(0);
    (w, h, bits, is_full_res)
}

fn parse_exif_ifd_into(
    tiff: &[u8],
    off: usize,
    le: bool,
    big_tiff: bool,
    make: Option<&str>,
    tech: &mut TechnicalMeta,
) {
    let mut apex_shutter: Option<f64> = None;
    let mut apex_aperture: Option<f64> = None;
    let mut date_original: Option<String> = None;
    let mut date_digitized: Option<String> = None;
    let mut offset_time: Option<String> = None;
    let mut offset_time_orig: Option<String> = None;
    let mut subsec_orig: Option<String> = None;
    let mut lens_make: Option<String> = None;
    let mut lens_model: Option<String> = None;
    let mut lens_spec: Option<String> = None;
    let mut iso_legacy: Option<u32> = None;
    let mut iso_extended: Option<u32> = None;

    for entry in iter_ifd(tiff, off, le, big_tiff) {
        match entry.tag {
            0x829A => {
                if let Some((num, den)) = read_first_urational(tiff, &entry, le)
                    && den > 0
                    && num > 0
                {
                    let secs = num as f64 / den as f64;
                    if secs.is_finite() && secs > 0.0 {
                        tech.exposure_time_secs = Some(secs);
                        tech.shutter = Some(format_shutter_speed(secs));
                    }
                }
            }
            0x829D => {
                if let Some((num, den)) = read_first_urational(tiff, &entry, le)
                    && den > 0
                    && num > 0
                {
                    let fnum = num as f64 / den as f64;
                    if fnum.is_finite() && fnum > 0.0 {
                        tech.fnumber = Some(fnum);
                        tech.aperture = Some(format_aperture(fnum));
                    }
                }
            }
            0x8822 => {
                tech.exposure_program = read_first_uint(tiff, &entry, le).and_then(|v| {
                    match v {
                        1 => Some("Manual"),
                        2 => Some("Program AE"),
                        3 => Some("Aperture Priority"),
                        4 => Some("Shutter Priority"),
                        5 => Some("Creative"),
                        6 => Some("Action"),
                        7 => Some("Portrait"),
                        8 => Some("Landscape"),
                        _ => None,
                    }
                    .map(str::to_string)
                });
            }
            // ISOSpeedRatings (0x8827) — 65535 means overflow to 0x8831/0x8832/0x8833
            0x8827 => {
                if let Some(v) = read_first_uint(tiff, &entry, le)
                    && v > 0
                    && v < 65535
                {
                    iso_legacy = Some(v as u32);
                }
            }
            // StandardOutputSensitivity (0x8831), RecommendedExposureIndex (0x8832), ISOSpeed (0x8833)
            0x8831 | 0x8832 | 0x8833 => {
                if let Some(v) = read_first_uint(tiff, &entry, le)
                    && v > 0
                {
                    iso_extended = Some(v as u32);
                }
            }
            0x9003 => date_original = read_ascii(tiff, &entry).map(normalize_exif_date),
            0x9004 => date_digitized = read_ascii(tiff, &entry).map(normalize_exif_date),
            0x9010 => offset_time = read_ascii(tiff, &entry),
            0x9011 => offset_time_orig = read_ascii(tiff, &entry),
            0x9291 => subsec_orig = read_ascii(tiff, &entry),
            // ShutterSpeedValue (APEX, signed rational)
            0x9201 => {
                if let Some((n, d)) = read_first_srational(tiff, &entry, le)
                    && d != 0
                {
                    let tv = n as f64 / d as f64;
                    let secs = 2.0f64.powf(-tv);
                    if secs.is_finite() && secs > 0.0 {
                        apex_shutter = Some(secs);
                    }
                }
            }
            // ApertureValue (APEX, unsigned rational)
            0x9202 => {
                if let Some((n, d)) = read_first_urational(tiff, &entry, le)
                    && d != 0
                {
                    let av = n as f64 / d as f64;
                    let fnum = 2.0f64.powf(av * 0.5);
                    if fnum.is_finite() && fnum > 0.0 {
                        apex_aperture = Some(fnum);
                    }
                }
            }
            // ExposureBiasValue (signed rational EV)
            0x9204 => {
                if let Some((n, d)) = read_first_srational(tiff, &entry, le)
                    && d != 0
                {
                    let ev = n as f64 / d as f64;
                    if ev.is_finite() && ev.abs() < 20.0 {
                        tech.exposure_bias = Some(if ev.abs() < 0.01 {
                            "0 EV".to_string()
                        } else if ev > 0.0 {
                            format!("+{ev:.1} EV")
                        } else {
                            format!("{ev:.1} EV")
                        });
                    }
                }
            }
            0x9207 => {
                tech.metering_mode = read_first_uint(tiff, &entry, le).and_then(|v| {
                    match v {
                        1 => Some("Average"),
                        2 => Some("Center-Weighted"),
                        3 => Some("Spot"),
                        4 => Some("Multi-Spot"),
                        5 => Some("Multi-Segment"),
                        6 => Some("Partial"),
                        _ => None,
                    }
                    .map(str::to_string)
                });
            }
            0x9209 => {
                tech.flash = read_first_uint(tiff, &entry, le).map(|v| {
                    if (v & 1) != 0 {
                        "Fired".to_string()
                    } else {
                        "Did not fire".to_string()
                    }
                });
            }
            0x920A => {
                if let Some((num, den)) = read_first_urational(tiff, &entry, le)
                    && den > 0
                    && num > 0
                {
                    let fl = num as f64 / den as f64;
                    if fl.is_finite() && fl > 0.0 {
                        tech.focal_length_mm = Some(fl);
                        tech.focal_length = Some(format_focal_length(fl));
                    }
                }
            }
            // MakerNote (0x927C)
            0x927C => {
                if let Some(blob) = read_raw_bytes(tiff, &entry, 2 * 1024 * 1024) {
                    let blob_off = entry.value_offset as usize;
                    let mn = parse_maker_note(tiff, blob, blob_off, make, le);
                    apply_makernote_info(&mn, tech);
                }
            }
            0xA001 => {
                if tech.color_space.is_none() {
                    tech.color_space = match read_first_uint(tiff, &entry, le) {
                        Some(1) => Some("sRGB".to_string()),
                        Some(2) => Some("Adobe RGB".to_string()),
                        Some(0xFFFF) => Some("Uncalibrated".to_string()),
                        _ => None,
                    };
                }
            }
            0xA002 => {
                if let Some(w) = read_first_uint(tiff, &entry, le)
                    && w > 0
                    && (tech.width == 0 || w as u32 > tech.width)
                {
                    tech.width = w as u32;
                }
            }
            0xA003 => {
                if let Some(h) = read_first_uint(tiff, &entry, le)
                    && h > 0
                    && (tech.height == 0 || h as u32 > tech.height)
                {
                    tech.height = h as u32;
                }
            }
            0xA403 => {
                tech.white_balance = match read_first_uint(tiff, &entry, le) {
                    Some(0) => Some("Auto".to_string()),
                    Some(1) => Some("Manual".to_string()),
                    _ => None,
                };
            }
            0xA405 => {
                if let Some(fl35) = read_first_uint(tiff, &entry, le)
                    && fl35 > 0
                {
                    tech.focal_length_35mm = Some(format!("{fl35} mm"));
                }
            }
            0xA431 => tech.serial_number = read_ascii(tiff, &entry),
            0xA432 => {
                // LensSpecification: 4 RATIONALs (minFL, maxFL, minF@minFL, minF@maxFL)
                if let Some(vals) = read_n_urationals(tiff, &entry, le, 4) {
                    let fl_str = if (vals[0] - vals[1]).abs() < 0.1 {
                        format!("{:.0}mm", vals[0])
                    } else {
                        format!("{:.0}-{:.0}mm", vals[0], vals[1])
                    };
                    if vals[2] > 0.0 && vals[3] > 0.0 {
                        if (vals[2] - vals[3]).abs() < 0.05 {
                            lens_spec = Some(format!("{fl_str} f/{:.1}", vals[2]));
                        } else {
                            lens_spec = Some(format!("{fl_str} f/{:.1}-{:.1}", vals[2], vals[3]));
                        }
                    } else {
                        lens_spec = Some(fl_str);
                    }
                }
            }
            0xA433 => lens_make = read_ascii(tiff, &entry),
            0xA434 => lens_model = read_ascii(tiff, &entry),
            _ => {}
        }
    }

    if tech.iso.is_none() {
        tech.iso = iso_legacy.or(iso_extended);
    }
    if tech.shutter.is_none()
        && let Some(secs) = apex_shutter
    {
        tech.exposure_time_secs = Some(secs);
        tech.shutter = Some(format_shutter_speed(secs));
    }
    if tech.aperture.is_none()
        && let Some(fnum) = apex_aperture
    {
        tech.fnumber = Some(fnum);
        tech.aperture = Some(format_aperture(fnum));
    }

    let tz = offset_time_orig.or(offset_time);
    tech.offset_time_original = tz.clone();
    tech.subsec_time_original = subsec_orig;
    if let Some(base_dt) = date_original.or(date_digitized) {
        tech.captured = Some(match tz {
            Some(ref off) if !base_dt.contains('+') && !base_dt.ends_with('Z') => {
                format!("{base_dt}{off}")
            }
            _ => base_dt,
        });
    }

    if let Some(lm) = lens_model {
        tech.lens = Some(combine_make_model(lens_make.as_deref(), Some(&lm)).unwrap_or(lm));
    } else if tech.lens.is_none()
        && let Some(spec) = lens_spec
    {
        tech.lens = Some(combine_make_model(lens_make.as_deref(), Some(&spec)).unwrap_or(spec));
    }
}

fn parse_gps_ifd_into(
    tiff: &[u8],
    off: usize,
    le: bool,
    big_tiff: bool,
    tech: &mut TechnicalMeta,
) {
    let mut lat_ref: Option<String> = None;
    let mut lon_ref: Option<String> = None;
    let mut lat_dms: Option<Vec<f64>> = None;
    let mut lon_dms: Option<Vec<f64>> = None;
    let mut alt_ref: u8 = 0;
    let mut alt_val: Option<f64> = None;

    for entry in iter_ifd(tiff, off, le, big_tiff) {
        match entry.tag {
            0x0001 => lat_ref = read_ascii(tiff, &entry),
            0x0002 => lat_dms = read_n_urationals(tiff, &entry, le, 3),
            0x0003 => lon_ref = read_ascii(tiff, &entry),
            0x0004 => lon_dms = read_n_urationals(tiff, &entry, le, 3),
            0x0005 => {
                if let Some(v) = read_first_uint(tiff, &entry, le) {
                    alt_ref = v as u8;
                }
            }
            0x0006 => {
                if let Some((n, d)) = read_first_urational(tiff, &entry, le)
                    && d > 0
                {
                    let a = n as f64 / d as f64;
                    if a.is_finite() {
                        alt_val = Some(a);
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(dms) = lat_dms
        && dms.len() == 3
    {
        let mut val = dms[0] + dms[1] / 60.0 + dms[2] / 3600.0;
        if lat_ref
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("S"))
        {
            val = -val;
        }
        if val.is_finite() && (-90.0..=90.0).contains(&val) {
            tech.gps_latitude = Some(val);
        }
    }
    if let Some(dms) = lon_dms
        && dms.len() == 3
    {
        let mut val = dms[0] + dms[1] / 60.0 + dms[2] / 3600.0;
        if lon_ref
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("W"))
        {
            val = -val;
        }
        if val.is_finite() && (-180.0..=180.0).contains(&val) {
            tech.gps_longitude = Some(val);
        }
    }
    if let Some(a) = alt_val {
        tech.gps_altitude = Some(if alt_ref == 1 { -a } else { a });
    }
}

pub fn combine_make_model(make: Option<&str>, model: Option<&str>) -> Option<String> {
    match (make.map(str::trim), model.map(str::trim)) {
        (Some(mk), Some(md)) if !mk.is_empty() && !md.is_empty() => {
            if md.to_ascii_lowercase().starts_with(&mk.to_ascii_lowercase()) {
                Some(md.to_string())
            } else {
                Some(format!("{mk} {md}"))
            }
        }
        (Some(mk), _) if !mk.is_empty() => Some(mk.to_string()),
        (_, Some(md)) if !md.is_empty() => Some(md.to_string()),
        _ => None,
    }
}

pub fn format_shutter_speed(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return String::new();
    }
    if secs >= 1.0 {
        if (secs - secs.round()).abs() < 0.05 {
            format!("{:.0} s", secs.round())
        } else {
            format!("{secs:.1} s")
        }
    } else if secs >= 0.3 {
        format!("{secs:.1} s")
    } else {
        let denom = (1.0 / secs).round().max(1.0) as u64;
        format!("1/{denom} s")
    }
}

pub fn format_aperture(fnum: f64) -> String {
    if (fnum - fnum.round()).abs() < 0.05 {
        format!("f/{:.0}", fnum.round())
    } else {
        format!("f/{fnum:.1}")
    }
}

pub fn format_focal_length(fl: f64) -> String {
    if (fl - fl.round()).abs() < 0.05 {
        format!("{:.0} mm", fl.round())
    } else {
        format!("{fl:.1} mm")
    }
}

#[derive(Debug, Clone, Copy)]
struct IfdEntry {
    tag: u16,
    typ: u16,
    count: u64,
    inline_bytes: [u8; 8],
    inline_cap: usize,
    value_offset: u64,
}

fn iter_ifd(tiff: &[u8], offset: usize, le: bool, big_tiff: bool) -> Vec<IfdEntry> {
    let mut entries = Vec::new();
    if big_tiff {
        let Some(num) = read_u64(tiff, offset, le) else {
            return entries;
        };
        let mut pos = offset + 8;
        for _ in 0..num.min(1024) {
            if pos + 20 > tiff.len() {
                break;
            }
            let Some(tag) = read_u16(tiff, pos, le) else {
                break;
            };
            let Some(typ) = read_u16(tiff, pos + 2, le) else {
                break;
            };
            let Some(count) = read_u64(tiff, pos + 4, le) else {
                break;
            };
            let mut raw = [0u8; 8];
            raw.copy_from_slice(&tiff[pos + 12..pos + 20]);
            let val_off = if le {
                u64::from_le_bytes(raw)
            } else {
                u64::from_be_bytes(raw)
            };
            entries.push(IfdEntry {
                tag,
                typ,
                count,
                inline_bytes: raw,
                inline_cap: 8,
                value_offset: val_off,
            });
            pos += 20;
        }
    } else {
        let Some(num) = read_u16(tiff, offset, le) else {
            return entries;
        };
        let mut pos = offset + 2;
        for _ in 0..num.min(1024) {
            if pos + 12 > tiff.len() {
                break;
            }
            let Some(tag) = read_u16(tiff, pos, le) else {
                break;
            };
            let Some(typ) = read_u16(tiff, pos + 2, le) else {
                break;
            };
            let Some(count) = read_u32(tiff, pos + 4, le) else {
                break;
            };
            let mut raw = [0u8; 8];
            raw[..4].copy_from_slice(&tiff[pos + 8..pos + 12]);
            let val_off = if le {
                u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as u64
            } else {
                u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) as u64
            };
            entries.push(IfdEntry {
                tag,
                typ,
                count: count as u64,
                inline_bytes: raw,
                inline_cap: 4,
                value_offset: val_off,
            });
            pos += 12;
        }
    }
    entries
}

fn type_unit_size(typ: u16) -> Option<usize> {
    match typ {
        1 | 2 | 6 | 7 => Some(1),      // BYTE, ASCII, SBYTE, UNDEFINED
        3 | 8 => Some(2),              // SHORT, SSHORT
        4 | 9 | 11 | 13 => Some(4),    // LONG, SLONG, FLOAT, IFD
        5 | 10 | 12 => Some(8),        // RATIONAL, SRATIONAL, DOUBLE
        16 | 17 | 18 => Some(8),       // LONG8, SLONG8, IFD8 (BigTIFF)
        _ => None,
    }
}

fn read_raw_bytes<'a>(tiff: &'a [u8], entry: &'a IfdEntry, max_len: usize) -> Option<&'a [u8]> {
    let unit = type_unit_size(entry.typ)?;
    let total = (entry.count as usize).checked_mul(unit)?;
    if total == 0 || total > max_len {
        return None;
    }
    if total <= entry.inline_cap {
        Some(&entry.inline_bytes[..total])
    } else {
        let off = entry.value_offset as usize;
        let end = off.checked_add(total)?;
        if end > tiff.len() {
            return None;
        }
        Some(&tiff[off..end])
    }
}

fn read_ascii(tiff: &[u8], entry: &IfdEntry) -> Option<String> {
    if entry.typ != 2 || entry.count == 0 {
        return None;
    }
    let slice = read_raw_bytes(tiff, entry, 65536)?;
    let trimmed = slice
        .iter()
        .take_while(|&&b| b != 0)
        .copied()
        .collect::<Vec<u8>>();
    let s = String::from_utf8_lossy(&trimmed).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn read_first_uint(tiff: &[u8], entry: &IfdEntry, le: bool) -> Option<u64> {
    if entry.count == 0 {
        return None;
    }
    let bytes = read_raw_bytes(tiff, entry, 65536)?;
    match entry.typ {
        1 | 7 => bytes.first().map(|&b| b as u64),
        3 => (bytes.len() >= 2).then(|| {
            if le {
                u16::from_le_bytes([bytes[0], bytes[1]]) as u64
            } else {
                u16::from_be_bytes([bytes[0], bytes[1]]) as u64
            }
        }),
        4 | 13 => (bytes.len() >= 4).then(|| {
            if le {
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64
            } else {
                u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64
            }
        }),
        16 | 18 => (bytes.len() >= 8).then(|| {
            if le {
                u64::from_le_bytes(bytes[..8].try_into().unwrap())
            } else {
                u64::from_be_bytes(bytes[..8].try_into().unwrap())
            }
        }),
        _ => None,
    }
}

fn read_uint_vec(tiff: &[u8], entry: &IfdEntry, le: bool, limit: usize) -> Vec<u64> {
    let mut out = Vec::new();
    let Some(bytes) = read_raw_bytes(tiff, entry, 65536) else {
        return out;
    };
    let n = (entry.count as usize).min(limit);
    match entry.typ {
        3 => {
            for i in 0..n {
                if i * 2 + 2 > bytes.len() {
                    break;
                }
                let v = if le {
                    u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]) as u64
                } else {
                    u16::from_be_bytes([bytes[i * 2], bytes[i * 2 + 1]]) as u64
                };
                out.push(v);
            }
        }
        4 | 13 => {
            for i in 0..n {
                if i * 4 + 4 > bytes.len() {
                    break;
                }
                let v = if le {
                    u32::from_le_bytes([
                        bytes[i * 4],
                        bytes[i * 4 + 1],
                        bytes[i * 4 + 2],
                        bytes[i * 4 + 3],
                    ]) as u64
                } else {
                    u32::from_be_bytes([
                        bytes[i * 4],
                        bytes[i * 4 + 1],
                        bytes[i * 4 + 2],
                        bytes[i * 4 + 3],
                    ]) as u64
                };
                out.push(v);
            }
        }
        16 | 18 => {
            for i in 0..n {
                if i * 8 + 8 > bytes.len() {
                    break;
                }
                let v = if le {
                    u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap())
                } else {
                    u64::from_be_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap())
                };
                out.push(v);
            }
        }
        _ => {}
    }
    out
}

fn read_first_urational(tiff: &[u8], entry: &IfdEntry, le: bool) -> Option<(u32, u32)> {
    if entry.typ != 5 || entry.count == 0 {
        return None;
    }
    let bytes = read_raw_bytes(tiff, entry, 65536)?;
    if bytes.len() < 8 {
        return None;
    }
    let num = read_u32(bytes, 0, le)?;
    let den = read_u32(bytes, 4, le)?;
    Some((num, den))
}

fn read_first_srational(tiff: &[u8], entry: &IfdEntry, le: bool) -> Option<(i32, i32)> {
    if entry.typ != 10 || entry.count == 0 {
        return None;
    }
    let bytes = read_raw_bytes(tiff, entry, 65536)?;
    if bytes.len() < 8 {
        return None;
    }
    let num = read_u32(bytes, 0, le)? as i32;
    let den = read_u32(bytes, 4, le)? as i32;
    Some((num, den))
}

fn read_n_urationals(tiff: &[u8], entry: &IfdEntry, le: bool, n: usize) -> Option<Vec<f64>> {
    if entry.typ != 5 || (entry.count as usize) < n {
        return None;
    }
    let bytes = read_raw_bytes(tiff, entry, 65536)?;
    if bytes.len() < n * 8 {
        return None;
    }
    let mut vals = Vec::with_capacity(n);
    for i in 0..n {
        let num = read_u32(bytes, i * 8, le)?;
        let den = read_u32(bytes, i * 8 + 4, le)?;
        if den == 0 {
            return None;
        }
        vals.push(num as f64 / den as f64);
    }
    Some(vals)
}

fn read_u16(buf: &[u8], offset: usize, le: bool) -> Option<u16> {
    if offset.checked_add(2)? > buf.len() {
        return None;
    }
    Some(if le {
        u16::from_le_bytes([buf[offset], buf[offset + 1]])
    } else {
        u16::from_be_bytes([buf[offset], buf[offset + 1]])
    })
}

fn read_u32(buf: &[u8], offset: usize, le: bool) -> Option<u32> {
    if offset.checked_add(4)? > buf.len() {
        return None;
    }
    Some(if le {
        u32::from_le_bytes([
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ])
    } else {
        u32::from_be_bytes([
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ])
    })
}

fn read_u64(buf: &[u8], offset: usize, le: bool) -> Option<u64> {
    if offset.checked_add(8)? > buf.len() {
        return None;
    }
    Some(if le {
        u64::from_le_bytes(buf[offset..offset + 8].try_into().ok()?)
    } else {
        u64::from_be_bytes(buf[offset..offset + 8].try_into().ok()?)
    })
}

fn normalize_exif_date(raw: String) -> String {
    // EXIF format "YYYY:MM:DD HH:MM:SS" -> "YYYY-MM-DD HH:MM:SS"
    let bytes = raw.as_bytes();
    if bytes.len() >= 10 && bytes[4] == b':' && bytes[7] == b':' {
        let mut out = raw.into_bytes();
        out[4] = b'-';
        out[7] = b'-';
        String::from_utf8(out).unwrap_or_default()
    } else {
        raw
    }
}

fn to_exif_date_string(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 14 {
        Some(format!(
            "{}:{}:{} {}:{}:{}",
            &digits[0..4],
            &digits[4..6],
            &digits[6..8],
            &digits[8..10],
            &digits[10..12],
            &digits[12..14]
        ))
    } else if digits.len() >= 8 {
        Some(format!(
            "{}:{}:{} 00:00:00",
            &digits[0..4],
            &digits[4..6],
            &digits[6..8]
        ))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Clean EXIF TIFF / APP1 Builder (used for cross-format exports: RAW -> JPEG/PNG/TIFF)
// ---------------------------------------------------------------------------

struct RawIfdEntry {
    tag: u16,
    typ: u16,
    count: u32,
    data: Vec<u8>,
}

impl RawIfdEntry {
    fn ascii(tag: u16, s: &str) -> Self {
        let mut data = s.as_bytes().to_vec();
        data.push(0);
        let count = data.len() as u32;
        Self {
            tag,
            typ: 2,
            count,
            data,
        }
    }

    fn short(tag: u16, val: u16) -> Self {
        Self {
            tag,
            typ: 3,
            count: 1,
            data: val.to_le_bytes().to_vec(),
        }
    }

    fn long(tag: u16, val: u32) -> Self {
        Self {
            tag,
            typ: 4,
            count: 1,
            data: val.to_le_bytes().to_vec(),
        }
    }

    fn urational(tag: u16, num: u32, den: u32) -> Self {
        let mut data = Vec::with_capacity(8);
        data.extend_from_slice(&num.to_le_bytes());
        data.extend_from_slice(&den.to_le_bytes());
        Self {
            tag,
            typ: 5,
            count: 1,
            data,
        }
    }

    fn urationals(tag: u16, pairs: &[(u32, u32)]) -> Self {
        let mut data = Vec::with_capacity(pairs.len() * 8);
        for &(n, d) in pairs {
            data.extend_from_slice(&n.to_le_bytes());
            data.extend_from_slice(&d.to_le_bytes());
        }
        Self {
            tag,
            typ: 5,
            count: pairs.len() as u32,
            data,
        }
    }

    fn byte(tag: u16, val: u8) -> Self {
        Self {
            tag,
            typ: 1,
            count: 1,
            data: vec![val],
        }
    }
}

/// Build a clean, standards-compliant little-endian EXIF TIFF byte block from `TechnicalMeta`
/// and optional `PhotoMetadata`.
///
/// Always omits stale thumbnails, stale PixelX/Y dimensions, and vendor MakerNotes —
/// making it safe and privacy-preserving for rendered exports (including redacted images)
/// and allowing RAW/CR3/JXL/HEIC camera EXIF to survive intact into exported JPEG/PNG/TIFF.
pub fn build_exif_tiff(
    tech: &TechnicalMeta,
    meta: Option<&PhotoMetadata>,
    orientation: u16,
) -> Vec<u8> {
    let mut ifd0: Vec<RawIfdEntry> = Vec::new();
    let mut exif_ifd: Vec<RawIfdEntry> = Vec::new();
    let mut gps_ifd: Vec<RawIfdEntry> = Vec::new();

    if let Some(m) = meta
        && !m.description.trim().is_empty()
    {
        ifd0.push(RawIfdEntry::ascii(0x010E, m.description.trim()));
    }
    if let Some(mk) = tech.make.as_deref().filter(|s| !s.trim().is_empty()) {
        ifd0.push(RawIfdEntry::ascii(0x010F, mk.trim()));
    }
    if let Some(md) = tech
        .model
        .as_deref()
        .or(tech.camera.as_deref())
        .filter(|s| !s.trim().is_empty())
    {
        ifd0.push(RawIfdEntry::ascii(0x0110, md.trim()));
    }
    ifd0.push(RawIfdEntry::short(0x0112, orientation.clamp(1, 8)));
    if let Some(sw) = tech.software.as_deref().filter(|s| !s.trim().is_empty()) {
        ifd0.push(RawIfdEntry::ascii(0x0131, sw.trim()));
    }
    if let Some(dt) = tech.captured.as_deref().and_then(to_exif_date_string) {
        ifd0.push(RawIfdEntry::ascii(0x0132, &dt));
        exif_ifd.push(RawIfdEntry::ascii(0x9003, &dt));
        exif_ifd.push(RawIfdEntry::ascii(0x9004, &dt));
    }
    if let Some(m) = meta {
        if !m.creators.is_empty() {
            ifd0.push(RawIfdEntry::ascii(0x013B, &m.creators.join("; ")));
        }
        if !m.copyright.trim().is_empty() {
            ifd0.push(RawIfdEntry::ascii(0x8298, m.copyright.trim()));
        }
    }

    // Exif sub-IFD technical fields
    if let Some(secs) = tech.exposure_time_secs
        && secs.is_finite()
        && secs > 0.0
    {
        let (n, d) = if secs >= 0.3 {
            ((secs * 10.0).round() as u32, 10u32)
        } else {
            (1u32, (1.0 / secs).round().clamp(1.0, 1_000_000.0) as u32)
        };
        exif_ifd.push(RawIfdEntry::urational(0x829A, n, d));
    }
    if let Some(fnum) = tech.fnumber
        && fnum.is_finite()
        && fnum > 0.0
    {
        exif_ifd.push(RawIfdEntry::urational(
            0x829D,
            (fnum * 10.0).round() as u32,
            10,
        ));
    }
    if let Some(iso) = tech.iso
        && iso > 0
    {
        if iso <= 65534 {
            exif_ifd.push(RawIfdEntry::short(0x8827, iso as u16));
        } else {
            exif_ifd.push(RawIfdEntry::short(0x8827, 65535));
            exif_ifd.push(RawIfdEntry::long(0x8833, iso));
        }
    }
    if let Some(off) = tech
        .offset_time_original
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        exif_ifd.push(RawIfdEntry::ascii(0x9010, off.trim()));
        exif_ifd.push(RawIfdEntry::ascii(0x9011, off.trim()));
    }
    if let Some(ss) = tech
        .subsec_time_original
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        exif_ifd.push(RawIfdEntry::ascii(0x9291, ss.trim()));
    }
    if let Some(fl) = tech.focal_length_mm
        && fl.is_finite()
        && fl > 0.0
    {
        exif_ifd.push(RawIfdEntry::urational(
            0x920A,
            (fl * 10.0).round() as u32,
            10,
        ));
    }
    if let Some(cs) = tech.color_space.as_deref() {
        let code = if cs.eq_ignore_ascii_case("srgb") {
            Some(1u16)
        } else if cs.to_ascii_lowercase().contains("adobe") {
            Some(2u16)
        } else {
            Some(0xFFFFu16)
        };
        if let Some(c) = code {
            exif_ifd.push(RawIfdEntry::short(0xA001, c));
        }
    }
    if let Some(wb) = tech.white_balance.as_deref() {
        let code = if wb.eq_ignore_ascii_case("auto") {
            0u16
        } else {
            1u16
        };
        exif_ifd.push(RawIfdEntry::short(0xA403, code));
    }
    if let Some(fl35) = tech
        .focal_length_35mm
        .as_deref()
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse::<u16>().ok())
        && fl35 > 0
    {
        exif_ifd.push(RawIfdEntry::short(0xA405, fl35));
    }
    if let Some(sn) = tech.serial_number.as_deref().filter(|s| !s.trim().is_empty()) {
        exif_ifd.push(RawIfdEntry::ascii(0xA431, sn.trim()));
    }
    if let Some(lens) = tech.lens.as_deref().filter(|s| !s.trim().is_empty()) {
        exif_ifd.push(RawIfdEntry::ascii(0xA434, lens.trim()));
    }

    // GPS sub-IFD (prefer descriptive metadata GPS, fallback to technical EXIF GPS)
    let gps_lat = meta.and_then(|m| m.gps_latitude).or(tech.gps_latitude);
    let gps_lon = meta.and_then(|m| m.gps_longitude).or(tech.gps_longitude);
    let gps_alt = meta.and_then(|m| m.gps_altitude).or(tech.gps_altitude);
    if let (Some(lat), Some(lon)) = (gps_lat, gps_lon)
        && lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
    {
        gps_ifd.push(RawIfdEntry::ascii(0x0001, if lat < 0.0 { "S" } else { "N" }));
        gps_ifd.push(RawIfdEntry::urationals(0x0002, &deg_to_dms_rationals(lat.abs())));
        gps_ifd.push(RawIfdEntry::ascii(0x0003, if lon < 0.0 { "W" } else { "E" }));
        gps_ifd.push(RawIfdEntry::urationals(0x0004, &deg_to_dms_rationals(lon.abs())));
        if let Some(alt) = gps_alt
            && alt.is_finite()
        {
            gps_ifd.push(RawIfdEntry::byte(0x0005, if alt < 0.0 { 1 } else { 0 }));
            gps_ifd.push(RawIfdEntry::urational(
                0x0006,
                (alt.abs() * 100.0).round() as u32,
                100,
            ));
        }
    }

    // Placeholder pointer slots in IFD0 (patched once ExifIFD / GPSIFD offsets are known)
    let has_exif = !exif_ifd.is_empty();
    let has_gps = !gps_ifd.is_empty();
    if has_exif {
        ifd0.push(RawIfdEntry::long(0x8769, 0));
    }
    if has_gps {
        ifd0.push(RawIfdEntry::long(0x8825, 0));
    }

    ifd0.sort_by_key(|e| e.tag);
    exif_ifd.sort_by_key(|e| e.tag);
    gps_ifd.sort_by_key(|e| e.tag);

    let mut out = Vec::with_capacity(1024);
    // TIFF header: "II", 42, offset 8
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());

    let (exif_ptr_pos, gps_ptr_pos) = write_ifd_block(&mut out, &ifd0);

    if has_exif {
        if out.len() % 2 != 0 {
            out.push(0);
        }
        let exif_off = out.len() as u32;
        if let Some(p) = exif_ptr_pos {
            out[p..p + 4].copy_from_slice(&exif_off.to_le_bytes());
        }
        write_ifd_block(&mut out, &exif_ifd);
    }

    if has_gps {
        if out.len() % 2 != 0 {
            out.push(0);
        }
        let gps_off = out.len() as u32;
        if let Some(p) = gps_ptr_pos {
            out[p..p + 4].copy_from_slice(&gps_off.to_le_bytes());
        }
        write_ifd_block(&mut out, &gps_ifd);
    }

    out
}

/// Build a JPEG APP1 `Exif\0\0` payload from `TechnicalMeta` and optional `PhotoMetadata`.
pub fn build_exif_app1(
    tech: &TechnicalMeta,
    meta: Option<&PhotoMetadata>,
    orientation: u16,
) -> Vec<u8> {
    let tiff = build_exif_tiff(tech, meta, orientation);
    let mut out = Vec::with_capacity(EXIF_APP1_HEADER.len() + tiff.len());
    out.extend_from_slice(EXIF_APP1_HEADER);
    out.extend_from_slice(&tiff);
    out
}

/// In-place patch of the EXIF Orientation tag (0x0112) in an existing APP1 `Exif\0\0` payload
/// without disturbing MakerNotes, thumbnails, or unknown vendor tags.
#[allow(dead_code)]
pub fn patch_exif_app1_orientation(app1: &[u8], new_orientation: u16) -> Option<Vec<u8>> {
    if !app1.starts_with(EXIF_APP1_HEADER) {
        return None;
    }
    let base = EXIF_APP1_HEADER.len();
    let tiff = &app1[base..];
    let h = parse_tiff_header(tiff)?;
    if h.big_tiff {
        return None;
    }
    let count = read_u16(tiff, h.ifd0_offset, h.le)? as usize;
    let mut pos = h.ifd0_offset + 2;
    for _ in 0..count.min(1024) {
        if pos + 12 > tiff.len() {
            break;
        }
        let tag = read_u16(tiff, pos, h.le)?;
        let typ = read_u16(tiff, pos + 2, h.le)?;
        let cnt = read_u32(tiff, pos + 4, h.le)?;
        if tag == 0x0112 && typ == 3 && cnt == 1 {
            let mut patched = app1.to_vec();
            let val = new_orientation.clamp(1, 8);
            let bytes = if h.le {
                val.to_le_bytes()
            } else {
                val.to_be_bytes()
            };
            patched[base + pos + 8] = bytes[0];
            patched[base + pos + 9] = bytes[1];
            return Some(patched);
        }
        pos += 12;
    }
    None
}

fn deg_to_dms_rationals(abs_deg: f64) -> [(u32, u32); 3] {
    let mut d = abs_deg.floor() as u32;
    let rem_m = (abs_deg - d as f64) * 60.0;
    let mut m = rem_m.floor() as u32;
    let s = (rem_m - m as f64) * 60.0;
    let mut s_scaled = (s * 10000.0).round() as u32;
    if s_scaled >= 600_000 {
        s_scaled = 0;
        m += 1;
        if m >= 60 {
            m = 0;
            d += 1;
        }
    }
    [(d, 1), (m, 1), (s_scaled, 10000)]
}

fn write_ifd_block(out: &mut Vec<u8>, entries: &[RawIfdEntry]) -> (Option<usize>, Option<usize>) {
    let ifd_start = out.len();
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let data_base = ifd_start + 2 + entries.len() * 12 + 4;
    let mut extra_data: Vec<u8> = Vec::new();
    let mut exif_ptr_pos = None;
    let mut gps_ptr_pos = None;

    for e in entries {
        out.extend_from_slice(&e.tag.to_le_bytes());
        out.extend_from_slice(&e.typ.to_le_bytes());
        out.extend_from_slice(&e.count.to_le_bytes());
        let val_pos = out.len();
        if e.tag == 0x8769 {
            exif_ptr_pos = Some(val_pos);
        } else if e.tag == 0x8825 {
            gps_ptr_pos = Some(val_pos);
        }

        if e.data.len() <= 4 {
            let mut padded = [0u8; 4];
            padded[..e.data.len()].copy_from_slice(&e.data);
            out.extend_from_slice(&padded);
        } else {
            if extra_data.len() % 2 != 0 {
                extra_data.push(0);
            }
            let off = (data_base + extra_data.len()) as u32;
            out.extend_from_slice(&off.to_le_bytes());
            extra_data.extend_from_slice(&e.data);
        }
    }

    // Next IFD offset = 0
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&extra_data);
    (exif_ptr_pos, gps_ptr_pos)
}
