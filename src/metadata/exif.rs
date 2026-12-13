use crate::metadata::model::TechnicalMeta;

pub const EXIF_APP1_HEADER: &[u8] = b"Exif\0\0";

/// Parse EXIF TIFF IFDs from a JPEG APP1 `Exif\0\0` payload into `TechnicalMeta`.
pub fn parse_exif_app1(payload: &[u8]) -> Option<TechnicalMeta> {
    if !payload.starts_with(EXIF_APP1_HEADER) {
        return None;
    }
    parse_tiff_exif(&payload[EXIF_APP1_HEADER.len()..])
}

/// Parse a raw TIFF byte slice (starting with `II` or `MM`) for camera/EXIF/GPS tags.
pub fn parse_tiff_exif(tiff: &[u8]) -> Option<TechnicalMeta> {
    let (le, ifd0_offset) = parse_tiff_header(tiff)?;
    let mut tech = TechnicalMeta::default();
    let (exif_ifd_offset, gps_ifd_offset) = parse_ifd0_into(tiff, ifd0_offset, le, &mut tech);

    if let Some(off) = exif_ifd_offset {
        parse_exif_ifd_into(tiff, off, le, &mut tech);
    }
    if let Some(off) = gps_ifd_offset {
        parse_gps_ifd_into(tiff, off, le, &mut tech);
    }

    Some(tech)
}

/// Parse Canon CR3 separate TIFF containers (`CMT1` = IFD0, `CMT2` = ExifIFD, `CMT4` = GPSIFD).
pub fn parse_cr3_tiff_blocks(
    cmt1: Option<&[u8]>,
    cmt2: Option<&[u8]>,
    cmt4: Option<&[u8]>,
) -> TechnicalMeta {
    let mut tech = TechnicalMeta::default();
    if let Some(b) = cmt1
        && let Some((le, off)) = parse_tiff_header(b)
    {
        parse_ifd0_into(b, off, le, &mut tech);
    }
    if let Some(b) = cmt2
        && let Some((le, off)) = parse_tiff_header(b)
    {
        parse_exif_ifd_into(b, off, le, &mut tech);
    }
    if let Some(b) = cmt4
        && let Some((le, off)) = parse_tiff_header(b)
    {
        parse_gps_ifd_into(b, off, le, &mut tech);
    }
    tech
}

fn parse_tiff_header(tiff: &[u8]) -> Option<(bool, usize)> {
    if tiff.len() < 8 {
        return None;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let magic = read_u16(tiff, 2, le)?;
    if magic != 42 {
        return None;
    }
    let ifd0_offset = read_u32(tiff, 4, le)? as usize;
    Some((le, ifd0_offset))
}

fn parse_ifd0_into(
    tiff: &[u8],
    ifd0_offset: usize,
    le: bool,
    tech: &mut TechnicalMeta,
) -> (Option<usize>, Option<usize>) {
    let mut make: Option<String> = None;
    let mut model: Option<String> = None;
    let mut exif_ifd_offset: Option<usize> = None;
    let mut gps_ifd_offset: Option<usize> = None;

    for entry in iter_ifd(tiff, ifd0_offset, le) {
        match entry.tag {
            0x0100 => {
                if tech.width == 0
                    && let Some(w) = read_first_u32(tiff, &entry, le)
                        .or_else(|| read_first_u16(tiff, &entry, le).map(|v| v as u32))
                {
                    tech.width = w;
                }
            }
            0x0101 => {
                if tech.height == 0
                    && let Some(h) = read_first_u32(tiff, &entry, le)
                        .or_else(|| read_first_u16(tiff, &entry, le).map(|v| v as u32))
                {
                    tech.height = h;
                }
            }
            0x010F => make = read_ascii(tiff, &entry),
            0x0110 => model = read_ascii(tiff, &entry),
            0x0112 => tech.orientation = read_first_u16(tiff, &entry, le).unwrap_or(1),
            0x0132 => {
                if tech.captured.is_none() {
                    tech.captured = read_ascii(tiff, &entry).map(normalize_exif_date);
                }
            }
            0x8769 => exif_ifd_offset = read_first_u32(tiff, &entry, le).map(|v| v as usize),
            0x8825 => gps_ifd_offset = read_first_u32(tiff, &entry, le).map(|v| v as usize),
            _ => {}
        }
    }

    tech.camera = match (make.as_deref().map(str::trim), model.as_deref().map(str::trim)) {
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
    };

    (exif_ifd_offset, gps_ifd_offset)
}

fn parse_exif_ifd_into(tiff: &[u8], off: usize, le: bool, tech: &mut TechnicalMeta) {
    for entry in iter_ifd(tiff, off, le) {
        match entry.tag {
            0x829A => {
                if let Some((num, den)) = read_first_urational(tiff, &entry, le)
                    && den > 0
                    && num > 0
                {
                    let secs = num as f64 / den as f64;
                    tech.shutter = Some(if secs >= 1.0 {
                        format!("{secs:.1} s")
                    } else {
                        let denom = (1.0 / secs).round() as u32;
                        format!("1/{denom} s")
                    });
                }
            }
            0x829D => {
                if let Some((num, den)) = read_first_urational(tiff, &entry, le)
                    && den > 0
                    && num > 0
                {
                    let fnum = num as f64 / den as f64;
                    tech.aperture = Some(if (fnum.fract()).abs() < 0.05 {
                        format!("f/{:.0}", fnum)
                    } else {
                        format!("f/{:.1}", fnum)
                    });
                }
            }
            0x8827 | 0x8833 => {
                if tech.iso.is_none() {
                    tech.iso = read_first_u16(tiff, &entry, le)
                        .map(|v| v as u32)
                        .or_else(|| read_first_u32(tiff, &entry, le));
                }
            }
            0x9003 => {
                if let Some(dt) = read_ascii(tiff, &entry) {
                    tech.captured = Some(normalize_exif_date(dt));
                }
            }
            0x920A => {
                if let Some((num, den)) = read_first_urational(tiff, &entry, le)
                    && den > 0
                    && num > 0
                {
                    tech.focal_length = Some(format!("{:.0} mm", num as f64 / den as f64));
                }
            }
            0xA001 => {
                tech.color_space = match read_first_u16(tiff, &entry, le) {
                    Some(1) => Some("sRGB".to_string()),
                    Some(2) => Some("Adobe RGB".to_string()),
                    Some(65535) => Some("Uncalibrated / Wide".to_string()),
                    _ => None,
                };
            }
            0xA002 => {
                if let Some(w) = read_first_u32(tiff, &entry, le)
                    .or_else(|| read_first_u16(tiff, &entry, le).map(|v| v as u32))
                {
                    tech.width = w;
                }
            }
            0xA003 => {
                if let Some(h) = read_first_u32(tiff, &entry, le)
                    .or_else(|| read_first_u16(tiff, &entry, le).map(|v| v as u32))
                {
                    tech.height = h;
                }
            }
            0xA403 => {
                tech.white_balance = match read_first_u16(tiff, &entry, le) {
                    Some(0) => Some("Auto".to_string()),
                    Some(1) => Some("Manual".to_string()),
                    _ => None,
                };
            }
            0xA431 => tech.serial_number = read_ascii(tiff, &entry),
            0xA434 => tech.lens = read_ascii(tiff, &entry),
            _ => {}
        }
    }
}

fn parse_gps_ifd_into(tiff: &[u8], off: usize, le: bool, tech: &mut TechnicalMeta) {
    let mut lat_ref: Option<String> = None;
    let mut lon_ref: Option<String> = None;
    let mut lat_dms: Option<[f64; 3]> = None;
    let mut lon_dms: Option<[f64; 3]> = None;

    for entry in iter_ifd(tiff, off, le) {
        match entry.tag {
            0x0001 => lat_ref = read_ascii(tiff, &entry),
            0x0002 => lat_dms = read_3_urationals(tiff, &entry, le),
            0x0003 => lon_ref = read_ascii(tiff, &entry),
            0x0004 => lon_dms = read_3_urationals(tiff, &entry, le),
            _ => {}
        }
    }

    if let Some([d, m, s]) = lat_dms {
        let mut val = d + m / 60.0 + s / 3600.0;
        if lat_ref.as_deref() == Some("S") {
            val = -val;
        }
        tech.gps_latitude = Some(val);
    }
    if let Some([d, m, s]) = lon_dms {
        let mut val = d + m / 60.0 + s / 3600.0;
        if lon_ref.as_deref() == Some("W") {
            val = -val;
        }
        tech.gps_longitude = Some(val);
    }
}

#[derive(Debug, Clone, Copy)]
struct IfdEntry {
    tag: u16,
    typ: u16,
    count: u32,
    value_offset_bytes: [u8; 4],
    value_offset_u32: u32,
}

fn iter_ifd(tiff: &[u8], offset: usize, le: bool) -> Vec<IfdEntry> {
    let mut entries = Vec::new();
    let Some(num) = read_u16(tiff, offset, le) else {
        return entries;
    };
    let mut pos = offset + 2;
    for _ in 0..num.min(256) {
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
        let mut raw = [0u8; 4];
        raw.copy_from_slice(&tiff[pos + 8..pos + 12]);
        let val_off = if le {
            u32::from_le_bytes(raw)
        } else {
            u32::from_be_bytes(raw)
        };
        entries.push(IfdEntry {
            tag,
            typ,
            count,
            value_offset_bytes: raw,
            value_offset_u32: val_off,
        });
        pos += 12;
    }
    entries
}

fn read_ascii(tiff: &[u8], entry: &IfdEntry) -> Option<String> {
    if entry.typ != 2 || entry.count == 0 {
        return None;
    }
    let len = (entry.count as usize).min(256);
    let slice = if len <= 4 {
        &entry.value_offset_bytes[..len]
    } else {
        let off = entry.value_offset_u32 as usize;
        if off.checked_add(len)? > tiff.len() {
            return None;
        }
        &tiff[off..off + len]
    };
    let trimmed = slice
        .iter()
        .take_while(|&&b| b != 0)
        .copied()
        .collect::<Vec<u8>>();
    let s = String::from_utf8_lossy(&trimmed).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn read_first_u16(tiff: &[u8], entry: &IfdEntry, le: bool) -> Option<u16> {
    if entry.typ != 3 || entry.count == 0 {
        return None;
    }
    if entry.count <= 2 {
        let b = entry.value_offset_bytes;
        Some(if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    } else {
        read_u16(tiff, entry.value_offset_u32 as usize, le)
    }
}

fn read_first_u32(tiff: &[u8], entry: &IfdEntry, le: bool) -> Option<u32> {
    if entry.typ != 4 || entry.count == 0 {
        return None;
    }
    if entry.count == 1 {
        Some(entry.value_offset_u32)
    } else {
        read_u32(tiff, entry.value_offset_u32 as usize, le)
    }
}

fn read_first_urational(tiff: &[u8], entry: &IfdEntry, le: bool) -> Option<(u32, u32)> {
    if entry.typ != 5 || entry.count == 0 {
        return None;
    }
    let off = entry.value_offset_u32 as usize;
    let num = read_u32(tiff, off, le)?;
    let den = read_u32(tiff, off + 4, le)?;
    Some((num, den))
}

fn read_3_urationals(tiff: &[u8], entry: &IfdEntry, le: bool) -> Option<[f64; 3]> {
    if entry.typ != 5 || entry.count < 3 {
        return None;
    }
    let off = entry.value_offset_u32 as usize;
    let mut vals = [0.0f64; 3];
    for (i, slot) in vals.iter_mut().enumerate() {
        let n = read_u32(tiff, off + i * 8, le)?;
        let d = read_u32(tiff, off + i * 8 + 4, le)?;
        if d == 0 {
            return None;
        }
        *slot = n as f64 / d as f64;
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
