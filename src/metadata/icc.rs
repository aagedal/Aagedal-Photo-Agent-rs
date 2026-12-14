//! Pure-Rust ICC profile description parser, CICP/NCLX color space decoder,
//! and C2PA JUMBF presence/claim-generator detector.

/// Parse the human-readable profile description (`desc` ICC v2 or `mluc` ICC v4)
/// from raw ICC profile bytes.
pub fn parse_icc_description(data: &[u8]) -> Option<String> {
    if data.len() < 132 {
        return None;
    }
    // Header bytes 36..40 must be "acsp"
    if &data[36..40] != b"acsp" {
        return None;
    }
    let tag_count = u32::from_be_bytes([data[128], data[129], data[130], data[131]]) as usize;
    let max_tags = tag_count.min(256);
    for i in 0..max_tags {
        let base = 132 + i * 12;
        if base + 12 > data.len() {
            break;
        }
        let sig = &data[base..base + 4];
        if sig != b"desc" {
            continue;
        }
        let offset = u32::from_be_bytes([
            data[base + 4],
            data[base + 5],
            data[base + 6],
            data[base + 7],
        ]) as usize;
        let size = u32::from_be_bytes([
            data[base + 8],
            data[base + 9],
            data[base + 10],
            data[base + 11],
        ]) as usize;
        let end = offset.checked_add(size)?;
        if end > data.len() || size < 12 {
            return None;
        }
        let tag = &data[offset..end];
        let type_sig = &tag[0..4];
        if type_sig == b"desc" && tag.len() >= 12 {
            // ICC v2 textDescriptionType: 4 sig + 4 reserved + 4 ascii_len + ascii_bytes
            let ascii_len = u32::from_be_bytes([tag[8], tag[9], tag[10], tag[11]]) as usize;
            let text_end = (12 + ascii_len).min(tag.len());
            if text_end > 12 {
                let raw = &tag[12..text_end];
                let trimmed = raw
                    .iter()
                    .take_while(|&&b| b != 0)
                    .copied()
                    .collect::<Vec<u8>>();
                let s = String::from_utf8_lossy(&trimmed).trim().to_string();
                if !s.is_empty() {
                    return Some(clean_profile_name(&s));
                }
            }
        } else if type_sig == b"mluc" && tag.len() >= 16 {
            // ICC v4 multiLocalizedUnicodeType:
            // 0..4 "mluc", 4..8 reserved, 8..12 num_records, 12..16 record_size (12)
            let num_rec = u32::from_be_bytes([tag[8], tag[9], tag[10], tag[11]]) as usize;
            let rec_size = u32::from_be_bytes([tag[12], tag[13], tag[14], tag[15]]) as usize;
            if num_rec > 0 && rec_size >= 12 && 16 + rec_size <= tag.len() {
                // Prefer en/US if present, otherwise first record
                let mut best: Option<String> = None;
                for r in 0..num_rec.min(32) {
                    let rpos = 16 + r * rec_size;
                    if rpos + 12 > tag.len() {
                        break;
                    }
                    let lang = &tag[rpos..rpos + 2];
                    let str_len = u32::from_be_bytes([
                        tag[rpos + 4],
                        tag[rpos + 5],
                        tag[rpos + 6],
                        tag[rpos + 7],
                    ]) as usize;
                    let str_off = u32::from_be_bytes([
                        tag[rpos + 8],
                        tag[rpos + 9],
                        tag[rpos + 10],
                        tag[rpos + 11],
                    ]) as usize;
                    let Some(str_end) = str_off.checked_add(str_len) else {
                        continue;
                    };
                    if str_end > tag.len() || str_len < 2 {
                        continue;
                    }
                    let decoded = decode_utf16be(&tag[str_off..str_end]);
                    let trimmed = decoded.trim().to_string();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if lang == b"en" {
                        return Some(clean_profile_name(&trimmed));
                    }
                    if best.is_none() {
                        best = Some(clean_profile_name(&trimmed));
                    }
                }
                if best.is_some() {
                    return best;
                }
            }
        }
    }
    None
}

/// Format CICP / NCLX color primaries and transfer characteristics into a clean name
/// matching SwiftUI `TechnicalMetadata.colorSpaceFromCICPCodes`.
pub fn color_space_from_cicp(primaries: u16, transfer: u16) -> String {
    let gamut = match primaries {
        1 => "sRGB",
        9 => "Rec. 2020",
        11 => "DCI-P3",
        12 => "Display P3",
        _ => return format!("CICP ({primaries}, {transfer})"),
    };
    match transfer {
        16 => format!("{gamut} PQ"),
        18 => format!("{gamut} HLG"),
        8 => format!("{gamut} Linear"),
        _ => gamut.to_string(),
    }
}

pub fn clean_profile_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("sRGB IEC61966-2.1")
        || trimmed.eq_ignore_ascii_case("sRGB built-in")
    {
        return "sRGB".to_string();
    }
    trimmed.to_string()
}

fn decode_utf16be(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Lightweight C2PA Content Credentials inspection from raw JUMBF / box payload.
#[derive(Debug, Clone, Default)]
pub struct C2paSummary {
    pub has_c2pa: bool,
    pub claim_generator: Option<String>,
    pub author: Option<String>,
    pub edited: bool,
}

/// Inspect a raw JUMBF / APP11 / `caBX` / `jumb` / TIFF `0xCD41` byte payload for C2PA markers.
/// Presence is independent of whether every CBOR assertion can be decoded.
pub fn inspect_c2pa_payload(data: &[u8]) -> C2paSummary {
    let mut out = C2paSummary::default();
    if !contains_subslice(data, b"c2pa") {
        return out;
    }
    out.has_c2pa = true;

    // Best-effort extraction of readable ASCII/UTF-8 CBOR strings (`claim_generator`, `parentOf`)
    if contains_subslice(data, b"parentOf") {
        out.edited = true;
    }
    if let Some(generator) = extract_cbor_text_after_key(data, b"claim_generator_info")
        .or_else(|| extract_cbor_text_after_key(data, b"claim_generator"))
    {
        out.claim_generator = Some(generator);
    }
    if let Some(author) = extract_cbor_text_after_key(data, b"author")
        .or_else(|| extract_cbor_text_after_key(data, b"dc:creator"))
    {
        out.author = Some(author);
    }
    out
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Extract a CBOR UTF-8 text string (major type 3: 0x60..=0x79) immediately following `key`.
fn extract_cbor_text_after_key(data: &[u8], key: &[u8]) -> Option<String> {
    let pos = data.windows(key.len()).position(|w| w == key)?;
    let mut p = pos + key.len();
    // Scan up to 32 bytes ahead for a CBOR text string header (e.g. skipping map/array wrapper)
    let limit = (p + 32).min(data.len());
    while p < limit {
        let b = data[p];
        if (0x61..=0x77).contains(&b) {
            let len = (b - 0x60) as usize;
            if p + 1 + len <= data.len()
                && let Ok(s) = std::str::from_utf8(&data[p + 1..p + 1 + len])
                && s.chars().all(|c| !c.is_control())
                && !matches!(s, "name" | "version" | "@type" | "Person")
            {
                return Some(s.trim().to_string());
            }
        } else if b == 0x78 && p + 2 <= data.len() {
            let len = data[p + 1] as usize;
            if len > 0
                && len <= 128
                && p + 2 + len <= data.len()
                && let Ok(s) = std::str::from_utf8(&data[p + 2..p + 2 + len])
                && s.chars().all(|c| !c.is_control())
            {
                return Some(s.trim().to_string());
            }
        }
        p += 1;
    }
    None
}
