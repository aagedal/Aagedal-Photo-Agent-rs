use crate::metadata::model::PhotoMetadata;

/// Standard Photoshop APP13 header identifier.
pub const PHOTOSHOP_3_HEADER: &[u8] = b"Photoshop 3.0\0";
/// 8BIM resource ID for IPTC-NAA record.
const RESOURCE_IPTC_NAA: u16 = 0x0404;
/// Escape sequence indicating UTF-8 in IPTC Record 1:90 (CodedCharacterSet).
const UTF8_CODED_CHARSET: &[u8] = &[0x1B, 0x25, 0x47];

/// Parse IPTC-IIM binary datasets directly from an APP13 Photoshop 3.0 payload.
pub fn parse_app13_iptc(app13_payload: &[u8]) -> Option<PhotoMetadata> {
    if !app13_payload.starts_with(PHOTOSHOP_3_HEADER) {
        return None;
    }
    parse_photoshop_irb(&app13_payload[PHOTOSHOP_3_HEADER.len()..])
}

/// Parse IPTC-IIM binary datasets from raw Photoshop IRB (`8BIM` resource blocks),
/// used by both JPEG APP13 (after `Photoshop 3.0\0`) and TIFF tag `0x8649`.
pub fn parse_photoshop_irb(irb: &[u8]) -> Option<PhotoMetadata> {
    let mut pos = 0usize;
    while pos + 12 <= irb.len() {
        let sig = &irb[pos..pos + 4];
        if sig != b"8BIM" && sig != b"8B64" {
            break;
        }
        pos += 4;
        let resource_id = u16::from_be_bytes([irb[pos], irb[pos + 1]]);
        pos += 2;

        // Pascal string resource name (1-byte length + chars, padded to even total length)
        let name_len = irb[pos] as usize;
        let pascal_total = if (name_len + 1) % 2 == 0 {
            name_len + 1
        } else {
            name_len + 2
        };
        if pos + pascal_total + 4 > irb.len() {
            break;
        }
        pos += pascal_total;

        let data_size = u32::from_be_bytes([
            irb[pos],
            irb[pos + 1],
            irb[pos + 2],
            irb[pos + 3],
        ]) as usize;
        pos += 4;

        if pos + data_size > irb.len() {
            break;
        }
        let data = &irb[pos..pos + data_size];
        if resource_id == RESOURCE_IPTC_NAA {
            return Some(decode_iptc_iim(data));
        }

        pos += data_size;
        if data_size % 2 == 1 && pos < irb.len() {
            pos += 1; // even-byte alignment padding
        }
    }
    None
}

/// Build an APP13 `Photoshop 3.0\0` payload containing an 8BIM `0x0404` IPTC-IIM block.
/// If `existing_app13` is provided, other 8BIM resources (e.g. resolution/print settings)
/// are preserved while replacing the `0x0404` IPTC-NAA block.
pub fn build_app13_iptc(meta: &PhotoMetadata, existing_app13: Option<&[u8]>) -> Vec<u8> {
    let existing_irb = existing_app13
        .and_then(|e| e.strip_prefix(PHOTOSHOP_3_HEADER));
    let irb = build_photoshop_irb(meta, existing_irb);
    let mut out = Vec::with_capacity(PHOTOSHOP_3_HEADER.len() + irb.len());
    out.extend_from_slice(PHOTOSHOP_3_HEADER);
    out.extend_from_slice(&irb);
    out
}

/// Build raw Photoshop IRB (`8BIM` blocks) with an updated `0x0404` IPTC-NAA block,
/// preserving any non-IPTC 8BIM resources from `existing_irb`.
pub fn build_photoshop_irb(meta: &PhotoMetadata, existing_irb: Option<&[u8]>) -> Vec<u8> {
    let iptc_bytes = encode_iptc_iim(meta);
    let mut out = Vec::with_capacity(iptc_bytes.len() + 32);

    if let Some(existing) = existing_irb {
        let mut pos = 0usize;
        while pos + 12 <= existing.len() {
            let block_start = pos;
            let sig = &existing[pos..pos + 4];
            if sig != b"8BIM" && sig != b"8B64" {
                break;
            }
            pos += 4;
            let resource_id = u16::from_be_bytes([existing[pos], existing[pos + 1]]);
            pos += 2;
            let name_len = existing[pos] as usize;
            let pascal_total = if (name_len + 1) % 2 == 0 {
                name_len + 1
            } else {
                name_len + 2
            };
            if pos + pascal_total + 4 > existing.len() {
                break;
            }
            pos += pascal_total;
            let data_size = u32::from_be_bytes([
                existing[pos],
                existing[pos + 1],
                existing[pos + 2],
                existing[pos + 3],
            ]) as usize;
            pos += 4;
            let padded_size = data_size + (data_size % 2);
            if pos + data_size > existing.len() {
                break;
            }
            let block_end = (pos + padded_size).min(existing.len());
            if resource_id != RESOURCE_IPTC_NAA {
                out.extend_from_slice(&existing[block_start..block_end]);
                if (block_end - block_start) % 2 == 1 {
                    out.push(0);
                }
            }
            pos = block_end;
        }
    }

    // Write freshly encoded 8BIM 0x0404 IPTC-NAA block
    out.extend_from_slice(b"8BIM");
    out.extend_from_slice(&RESOURCE_IPTC_NAA.to_be_bytes());
    out.extend_from_slice(&[0u8, 0u8]); // empty Pascal string padded to 2 bytes
    out.extend_from_slice(&(iptc_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(&iptc_bytes);
    if iptc_bytes.len() % 2 == 1 {
        out.push(0);
    }

    out
}

/// Decode raw IPTC-IIM binary stream (0x1C marker datasets) into `PhotoMetadata`.
pub fn decode_iptc_iim(data: &[u8]) -> PhotoMetadata {
    let mut meta = PhotoMetadata::default();
    let mut is_utf8 = false;
    let mut date_part: Option<String> = None;
    let mut time_part: Option<String> = None;

    let mut pos = 0;
    while pos + 5 <= data.len() {
        if data[pos] != 0x1C {
            pos += 1;
            continue;
        }
        let record = data[pos + 1];
        let dataset = data[pos + 2];
        let size_field = u16::from_be_bytes([data[pos + 3], data[pos + 4]]);
        pos += 5;

        let len = if (size_field & 0x8000) == 0 {
            size_field as usize
        } else {
            let count_bytes = (size_field & 0x7FFF) as usize;
            if count_bytes == 0 || count_bytes > 4 || pos + count_bytes > data.len() {
                break;
            }
            let mut ext_len = 0usize;
            for b in &data[pos..pos + count_bytes] {
                ext_len = (ext_len << 8) | (*b as usize);
            }
            pos += count_bytes;
            ext_len
        };

        if pos + len > data.len() {
            break;
        }
        let payload = &data[pos..pos + len];
        pos += len;

        if record == 1 && dataset == 90 {
            // CodedCharacterSet: ESC % G signals UTF-8
            if payload.windows(3).any(|w| w == UTF8_CODED_CHARSET) {
                is_utf8 = true;
            }
            continue;
        }

        if record != 2 {
            continue;
        }

        let decode_str = |bytes: &[u8]| -> String {
            let raw = if is_utf8 {
                String::from_utf8_lossy(bytes).into_owned()
            } else {
                // Try valid UTF-8 first (modern writers often omit 1:90); fallback to ISO-8859-1
                match std::str::from_utf8(bytes) {
                    Ok(s) => s.to_string(),
                    Err(_) => bytes.iter().map(|&b| b as char).collect::<String>(),
                }
            };
            raw.trim_start_matches('\u{FEFF}').trim().to_string()
        };

        match dataset {
            5 => {
                meta.title = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            10 => {
                let u = decode_str(payload);
                if let Ok(v) = u.parse::<u8>()
                    && (1..=8).contains(&v)
                {
                    meta.urgency = Some(v);
                    meta.has_saved_metadata = true;
                }
            }
            12 => {
                // IPTC SubjectReference: "IPTC:11000000:..." or plain 8-digit code
                let raw = decode_str(payload);
                let code = normalize_iim_subject_code(&raw);
                if !code.is_empty() && !meta.subject_code.contains(&code) {
                    meta.subject_code.push(code);
                    meta.has_saved_metadata = true;
                }
            }
            25 => {
                let kw = decode_str(payload);
                meta.add_keyword_from_file(&kw);
                meta.has_saved_metadata = true;
            }
            40 => {
                meta.instructions = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            55 => {
                let d = decode_str(payload);
                if d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()) {
                    date_part = Some(format!("{}-{}-{}", &d[0..4], &d[4..6], &d[6..8]));
                }
            }
            60 => {
                let t = decode_str(payload);
                let tb = t.as_bytes();
                if tb.len() >= 6 && tb[..6].iter().all(|b| b.is_ascii_digit()) {
                    let tz = if tb.len() >= 11
                        && (tb[6] == b'+' || tb[6] == b'-')
                        && tb[7..11].iter().all(|b| b.is_ascii_digit())
                    {
                        format!("{}:{}", &t[6..9], &t[9..11])
                    } else if tb.len() >= 7 && (tb[6] == b'Z' || tb[6] == b'z') {
                        "Z".to_string()
                    } else {
                        String::new()
                    };
                    time_part = Some(format!("{}:{}:{}{tz}", &t[0..2], &t[2..4], &t[4..6]));
                }
            }
            80 => {
                let creator = decode_str(payload);
                if !creator.is_empty() && !meta.creators.contains(&creator) {
                    meta.creators.push(creator);
                }
                meta.has_saved_metadata = true;
            }
            85 => {
                meta.creator_job_title = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            90 => {
                meta.location_created.city = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            92 => {
                meta.location_created.sublocation = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            95 => {
                meta.location_created.state = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            100 => {
                meta.location_created.country_code = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            101 => {
                meta.location_created.country = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            103 => {
                meta.job_id = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            105 => {
                meta.headline = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            110 => {
                meta.credit = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            115 => {
                meta.source = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            116 => {
                meta.copyright = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            120 => {
                meta.description = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            122 => {
                meta.caption_writer = decode_str(payload);
                meta.has_saved_metadata = true;
            }
            _ => {}
        }
    }

    if let Some(d) = date_part {
        meta.date_created = Some(match time_part {
            Some(t) => format!("{d}T{t}"),
            None => d,
        });
    }

    meta
}

fn normalize_iim_subject_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Extract 8-digit code from "IPTC:11000000:..." if present
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() >= 2 && parts[1].len() == 8 && parts[1].bytes().all(|b| b.is_ascii_digit()) {
        return parts[1].to_string();
    }
    trimmed.to_string()
}

/// Encode `PhotoMetadata` to an IPTC-IIM binary stream with explicit UTF-8 `1:90` charset tagging.
pub fn encode_iptc_iim(meta: &PhotoMetadata) -> Vec<u8> {
    let mut buf = Vec::with_capacity(512);

    // Record 1:90 CodedCharacterSet = ESC % G (UTF-8) — ensures Nordic/international text works cleanly
    write_dataset(&mut buf, 1, 90, UTF8_CODED_CHARSET);
    // Record 2:00 Application Record Version = 4
    write_dataset(&mut buf, 2, 0, &[0x00, 0x04]);

    // 2:05 Object Name is strictly dc:title — never populated from Headline
    if !meta.title.trim().is_empty() {
        write_str(&mut buf, 2, 5, meta.title.trim());
    }
    if let Some(u) = meta.urgency
        && (1..=8).contains(&u)
    {
        write_str(&mut buf, 2, 10, &u.to_string());
    }
    for sc in &meta.subject_code {
        let code = sc.trim();
        if !code.is_empty() {
            let iim_val = if code.contains(':') {
                code.to_string()
            } else {
                format!("IPTC:{code}:::")
            };
            write_str(&mut buf, 2, 12, &iim_val);
        }
    }
    for kw in &meta.keywords {
        if !kw.trim().is_empty() {
            write_str(&mut buf, 2, 25, kw.trim());
        }
    }
    if !meta.instructions.trim().is_empty() {
        write_str(&mut buf, 2, 40, meta.instructions.trim());
    }
    if let Some(dt) = &meta.date_created {
        // Preserve explicit timezone offset if present (e.g. "+02:00" or "+0200"), otherwise omit fake UTC
        let trimmed = dt.trim();
        let search_from = trimmed
            .char_indices()
            .find(|&(i, _)| i >= 10)
            .map(|(i, _)| i)
            .unwrap_or(trimmed.len());
        let (date_time_part, tz_suffix) =
            if let Some(pos) = trimmed[search_from..].find(['+', '-']) {
                let split_at = search_from + pos;
                let tz_raw = &trimmed[split_at..];
                let tz_digits: String = tz_raw.chars().filter(|c| c.is_ascii_digit()).collect();
                let sign = &tz_raw[..1];
                let formatted_tz = if tz_digits.len() >= 4 {
                    format!("{sign}{}", &tz_digits[0..4])
                } else {
                    String::new()
                };
                (&trimmed[..split_at], formatted_tz)
            } else if trimmed.ends_with('Z') || trimmed.ends_with('z') {
                (&trimmed[..trimmed.len() - 1], "+0000".to_string())
            } else {
                (trimmed, String::new())
            };
        let digits: String = date_time_part
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        if digits.len() >= 8 {
            write_str(&mut buf, 2, 55, &digits[0..8]);
        }
        if digits.len() >= 14 {
            let time_str = if tz_suffix.is_empty() {
                digits[8..14].to_string()
            } else {
                format!("{}{tz_suffix}", &digits[8..14])
            };
            write_str(&mut buf, 2, 60, &time_str);
        }
    }
    for creator in &meta.creators {
        if !creator.trim().is_empty() {
            write_str(&mut buf, 2, 80, creator.trim());
        }
    }
    if !meta.creator_job_title.trim().is_empty() {
        write_str(&mut buf, 2, 85, meta.creator_job_title.trim());
    }
    if !meta.location_created.city.trim().is_empty() {
        write_str(&mut buf, 2, 90, meta.location_created.city.trim());
    }
    if !meta.location_created.sublocation.trim().is_empty() {
        write_str(&mut buf, 2, 92, meta.location_created.sublocation.trim());
    }
    if !meta.location_created.state.trim().is_empty() {
        write_str(&mut buf, 2, 95, meta.location_created.state.trim());
    }
    if !meta.location_created.country_code.trim().is_empty() {
        write_str(&mut buf, 2, 100, meta.location_created.country_code.trim());
    }
    if !meta.location_created.country.trim().is_empty() {
        write_str(&mut buf, 2, 101, meta.location_created.country.trim());
    }
    if !meta.job_id.trim().is_empty() {
        write_str(&mut buf, 2, 103, meta.job_id.trim());
    }
    if !meta.headline.trim().is_empty() {
        write_str(&mut buf, 2, 105, meta.headline.trim());
    }
    if !meta.credit.trim().is_empty() {
        write_str(&mut buf, 2, 110, meta.credit.trim());
    }
    if !meta.source.trim().is_empty() {
        write_str(&mut buf, 2, 115, meta.source.trim());
    }
    if !meta.copyright.trim().is_empty() {
        write_str(&mut buf, 2, 116, meta.copyright.trim());
    }
    if !meta.description.trim().is_empty() {
        write_str(&mut buf, 2, 120, meta.description.trim());
    }
    if !meta.caption_writer.trim().is_empty() {
        write_str(&mut buf, 2, 122, meta.caption_writer.trim());
    }

    buf
}

fn write_str(buf: &mut Vec<u8>, record: u8, dataset: u8, value: &str) {
    write_dataset(buf, record, dataset, value.as_bytes());
}

fn write_dataset(buf: &mut Vec<u8>, record: u8, dataset: u8, data: &[u8]) {
    buf.push(0x1C);
    buf.push(record);
    buf.push(dataset);
    if data.len() <= 32767 {
        buf.extend_from_slice(&(data.len() as u16).to_be_bytes());
    } else {
        // Extended dataset tag (4-byte length)
        buf.extend_from_slice(&(0x8004u16).to_be_bytes());
        buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    }
    buf.extend_from_slice(data);
}
