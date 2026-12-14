//! Pure-Rust MakerNote technical metadata parser (Canon, Nikon, Sony)
//! matching SwiftMediaMetadata + Aagedal Photo Agent SwiftUI TechnicalMetadata extras:
//! - ShutterCount (Canon FileInfo 0x0093, Nikon 0x00A7)
//! - CameraTemperature in °C (Canon ShotInfo 0x0004[12] - 128)
//! - LensModel (Canon 0x0095 — essential for Canon CR3 CMT3!)
//! - LensID / LensSpec (Canon CameraSettings[22], Nikon 0x0084, Sony 0xB027)
//! - SerialNumber & FirmwareVersion fallbacks

#[derive(Debug, Clone, Default)]
pub struct MakerNoteInfo {
    pub lens_model: Option<String>,
    pub lens_id: Option<String>,
    pub serial_number: Option<String>,
    pub firmware: Option<String>,
    pub shutter_count: Option<u32>,
    pub camera_temperature: Option<i32>,
}

/// Parse MakerNote bytes from EXIF tag `0x927C` given camera `make`, parent TIFF endianness,
/// and the TIFF-relative offset where the MakerNote blob begins (used by Canon & Sony5).
pub fn parse_maker_note(
    tiff: &[u8],
    blob: &[u8],
    blob_tiff_offset: usize,
    make: Option<&str>,
    le: bool,
) -> MakerNoteInfo {
    let make_lc = make.unwrap_or("").trim().to_ascii_lowercase();

    if make_lc.contains("canon") {
        // Canon MakerNotes inside JPEG/TIFF/CR2 use TIFF-absolute offsets, while standalone/CR3
        // may use blob-relative offsets. Try TIFF-absolute first if in range, else blob-relative.
        if let Some(info) = parse_canon_ifd(tiff, blob_tiff_offset, le) {
            return info;
        }
        if let Some(info) = parse_canon_ifd(blob, 0, le) {
            return info;
        }
    } else if make_lc.contains("nikon") || blob.starts_with(b"Nikon\0") {
        if let Some(info) = parse_nikon(blob, le) {
            return info;
        }
    } else if make_lc.contains("sony")
        || blob.starts_with(b"SONY DSC ")
        || blob.starts_with(b"SONY CAM ")
    {
        if let Some(info) = parse_sony(tiff, blob, blob_tiff_offset, le) {
            return info;
        }
    }

    MakerNoteInfo::default()
}

/// Parse Canon CR3 `CMT3` box (a complete self-contained TIFF container whose IFD0 is Canon MakerNote).
pub fn parse_canon_cmt3(cmt3: &[u8]) -> MakerNoteInfo {
    if cmt3.len() < 8 {
        return MakerNoteInfo::default();
    }
    let le = match &cmt3[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return MakerNoteInfo::default(),
    };
    let magic = read_u16(cmt3, 2, le).unwrap_or(0);
    if magic != 42 {
        return MakerNoteInfo::default();
    }
    let ifd0_off = read_u32(cmt3, 4, le).unwrap_or(0) as usize;
    parse_canon_ifd(cmt3, ifd0_off, le).unwrap_or_default()
}

fn parse_canon_ifd(base: &[u8], ifd_offset: usize, le: bool) -> Option<MakerNoteInfo> {
    let count = read_u16(base, ifd_offset, le)? as usize;
    if count == 0 || count > 256 || ifd_offset + 2 + count * 12 > base.len() {
        return None;
    }

    let mut info = MakerNoteInfo::default();
    let mut pos = ifd_offset + 2;

    for _ in 0..count {
        let tag = read_u16(base, pos, le)?;
        let typ = read_u16(base, pos + 2, le)?;
        let cnt = read_u32(base, pos + 4, le)? as usize;
        let mut raw4 = [0u8; 4];
        raw4.copy_from_slice(&base[pos + 8..pos + 12]);
        let val_off = if le {
            u32::from_le_bytes(raw4)
        } else {
            u32::from_be_bytes(raw4)
        } as usize;
        pos += 12;

        match tag {
            // CameraSettings (0x0001): SHORT array; index 22 = unsigned Canon LensType
            0x0001 if typ == 3 && cnt > 22 => {
                if let Some(vals) = read_u16_array(base, val_off, cnt.min(64), le) {
                    let lens_type = vals[22];
                    if lens_type != 0 && lens_type != 65535 && info.lens_id.is_none() {
                        info.lens_id = Some(
                            canon_lens_type_name(lens_type)
                                .map(str::to_string)
                                .unwrap_or_else(|| lens_type.to_string()),
                        );
                    }
                }
            }
            // ShotInfo (0x0004): SHORT array; index 12 = CameraTemperature (Celsius + 128, 0 = unset)
            0x0004 if typ == 3 && cnt > 12 => {
                if let Some(vals) = read_u16_array(base, val_off, cnt.min(48), le) {
                    let raw_temp = vals[12] as i16;
                    if raw_temp > 0 && raw_temp < 250 {
                        info.camera_temperature = Some(raw_temp as i32 - 128);
                    }
                }
            }
            // FirmwareVersion (0x0007): ASCII
            0x0007 if typ == 2 => {
                if let Some(s) = read_ascii_entry(base, cnt, raw4, val_off) {
                    info.firmware = Some(s);
                }
            }
            // SerialNumber (0x0006 or 0x000C)
            0x0006 if typ == 2 => {
                if info.serial_number.is_none() {
                    info.serial_number = read_ascii_entry(base, cnt, raw4, val_off);
                }
            }
            0x000C if typ == 4 && cnt == 1 => {
                if info.serial_number.is_none() && val_off != 0 {
                    info.serial_number = Some(format!("{val_off:010}"));
                }
            }
            // FileInfo (0x0093): SHORT array; indices 1..2 = 32-bit ShutterCount (low, high)
            0x0093 if typ == 3 && cnt > 2 => {
                if let Some(vals) = read_u16_array(base, val_off, cnt.min(32), le) {
                    let combined = (vals[1] as u32) | ((vals[2] as u32) << 16);
                    if combined > 0 {
                        info.shutter_count = Some(combined);
                    }
                }
            }
            // LensModel (0x0095): ASCII — primary lens name on Canon CR3!
            0x0095 if typ == 2 => {
                if let Some(s) = read_ascii_entry(base, cnt, raw4, val_off) {
                    info.lens_model = Some(s);
                }
            }
            _ => {}
        }
    }

    if info.lens_model.is_some()
        || info.lens_id.is_some()
        || info.serial_number.is_some()
        || info.firmware.is_some()
        || info.shutter_count.is_some()
        || info.camera_temperature.is_some()
    {
        Some(info)
    } else {
        None
    }
}

fn parse_nikon(blob: &[u8], parent_le: bool) -> Option<MakerNoteInfo> {
    // Nikon Type 3: "Nikon\0" + 2-byte version + 2-byte pad + embedded TIFF header at offset 10
    let (base, ifd_off, le) = if blob.len() > 18 && blob.starts_with(b"Nikon\0") {
        let tiff = &blob[10..];
        let le = match &tiff[0..2] {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let off = read_u32(tiff, 4, le)? as usize;
        (tiff, off, le)
    } else {
        (blob, 0usize, parent_le)
    };

    let count = read_u16(base, ifd_off, le)? as usize;
    if count == 0 || count > 256 || ifd_off + 2 + count * 12 > base.len() {
        return None;
    }

    let mut info = MakerNoteInfo::default();
    let mut pos = ifd_off + 2;

    for _ in 0..count {
        let tag = read_u16(base, pos, le)?;
        let typ = read_u16(base, pos + 2, le)?;
        let cnt = read_u32(base, pos + 4, le)? as usize;
        let mut raw4 = [0u8; 4];
        raw4.copy_from_slice(&base[pos + 8..pos + 12]);
        let val_off = if le {
            u32::from_le_bytes(raw4)
        } else {
            u32::from_be_bytes(raw4)
        } as usize;
        pos += 12;

        match tag {
            // SerialNumber (0x001D)
            0x001D if typ == 2 => {
                info.serial_number = read_ascii_entry(base, cnt, raw4, val_off);
            }
            // LensData / LensSpec (0x0084): 4 RATIONALs (minFL, maxFL, minFN@minFL, minFN@maxFL)
            0x0084 if typ == 5 && cnt >= 4 => {
                if val_off + 32 <= base.len() {
                    let min_fl_n = read_u32(base, val_off, le)?;
                    let min_fl_d = read_u32(base, val_off + 4, le)?;
                    let max_fl_n = read_u32(base, val_off + 8, le)?;
                    let max_fl_d = read_u32(base, val_off + 12, le)?;
                    let min_fn_n = read_u32(base, val_off + 16, le)?;
                    let min_fn_d = read_u32(base, val_off + 20, le)?;
                    let max_fn_n = read_u32(base, val_off + 24, le)?;
                    let max_fn_d = read_u32(base, val_off + 28, le)?;
                    if min_fl_d > 0 && max_fl_d > 0 {
                        let min_fl = min_fl_n as f64 / min_fl_d as f64;
                        let max_fl = max_fl_n as f64 / max_fl_d as f64;
                        let fl_part = if (min_fl - max_fl).abs() < 0.1 {
                            format!("{min_fl:.0}mm")
                        } else {
                            format!("{min_fl:.0}-{max_fl:.0}mm")
                        };
                        let spec = if min_fn_d > 0 && max_fn_d > 0 {
                            let f1 = min_fn_n as f64 / min_fn_d as f64;
                            let f2 = max_fn_n as f64 / max_fn_d as f64;
                            if (f1 - f2).abs() < 0.05 {
                                format!("{fl_part} f/{f1:.1}")
                            } else {
                                format!("{fl_part} f/{f1:.1}-{f2:.1}")
                            }
                        } else {
                            fl_part
                        };
                        info.lens_id = Some(spec);
                    }
                }
            }
            // ShutterCount (0x00A7): LONG (or SHORT)
            0x00A7 if cnt == 1 => {
                let sc = match typ {
                    4 => Some(val_off as u32),
                    3 => Some(if le {
                        u16::from_le_bytes([raw4[0], raw4[1]]) as u32
                    } else {
                        u16::from_be_bytes([raw4[0], raw4[1]]) as u32
                    }),
                    _ => None,
                };
                if let Some(v) = sc
                    && v > 0
                {
                    info.shutter_count = Some(v);
                }
            }
            _ => {}
        }
    }

    Some(info)
}

fn parse_sony(
    tiff: &[u8],
    blob: &[u8],
    blob_tiff_offset: usize,
    le: bool,
) -> Option<MakerNoteInfo> {
    let ifd_start = if blob.len() > 12
        && (blob.starts_with(b"SONY DSC ") || blob.starts_with(b"SONY CAM "))
    {
        12
    } else {
        0
    };
    let count = read_u16(blob, ifd_start, le)? as usize;
    if count == 0 || count > 256 || ifd_start + 2 + count * 12 > blob.len() {
        return None;
    }

    let mut info = MakerNoteInfo::default();
    let mut pos = ifd_start + 2;

    for _ in 0..count {
        let tag = read_u16(blob, pos, le)?;
        let typ = read_u16(blob, pos + 2, le)?;
        let cnt = read_u32(blob, pos + 4, le)? as usize;
        let mut raw4 = [0u8; 4];
        raw4.copy_from_slice(&blob[pos + 8..pos + 12]);
        let val_off = if le {
            u32::from_le_bytes(raw4)
        } else {
            u32::from_be_bytes(raw4)
        } as usize;
        pos += 12;

        // Tag 0xB027 = Sony LensType (u16 or u32)
        if tag == 0xB027 && cnt == 1 {
            let v = match typ {
                3 => Some(if le {
                    u16::from_le_bytes([raw4[0], raw4[1]]) as u32
                } else {
                    u16::from_be_bytes([raw4[0], raw4[1]]) as u32
                }),
                4 => Some(val_off as u32),
                _ => None,
            };
            if let Some(lid) = v
                && lid != 0
                && lid != 65535
            {
                info.lens_id = Some(lid.to_string());
            }
        }
        // Tag 0x9050 / 0x0114 etc. are encrypted Sony sub-blocks; ignore safely.
        let _ = (tiff, blob_tiff_offset);
    }

    Some(info)
}

fn canon_lens_type_name(id: u16) -> Option<&'static str> {
    match id {
        61182 => Some("Canon RF Lens"),
        4144 => Some("Canon EF 70-200mm f/2.8L IS III USM"),
        4154 => Some("Canon EF 24-70mm f/2.8L II USM"),
        4156 => Some("Canon EF 50mm f/1.4 USM"),
        4158 => Some("Canon EF 35mm f/1.4L II USM"),
        502 => Some("Canon EF 28-70mm f/2L USM"),
        _ => None,
    }
}

fn read_u16_array(buf: &[u8], offset: usize, count: usize, le: bool) -> Option<Vec<u16>> {
    let byte_len = count.checked_mul(2)?;
    if offset.checked_add(byte_len)? > buf.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(read_u16(buf, offset + i * 2, le)?);
    }
    Some(out)
}

fn read_ascii_entry(buf: &[u8], count: usize, raw4: [u8; 4], val_off: usize) -> Option<String> {
    if count == 0 {
        return None;
    }
    let len = count.min(256);
    let slice = if len <= 4 {
        &raw4[..len]
    } else {
        if val_off.checked_add(len)? > buf.len() {
            return None;
        }
        &buf[val_off..val_off + len]
    };
    let bytes: Vec<u8> = slice.iter().take_while(|&&b| b != 0).copied().collect();
    let s = String::from_utf8_lossy(&bytes).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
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
