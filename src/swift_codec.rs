//! Encodings shared with the SwiftUI app's `JSONEncoder` output.
//!
//! - `Data` is base64 (Foundation's default `dataEncodingStrategy`).
//! - `Date` is a `Double` of seconds since 2001-01-01 UTC (`deferredToDate`).
//! - Face embeddings are FEM2 blobs (`EmbeddingCodec.swift`): `u32 LE magic 0x46454D32`,
//!   `u32 LE count`, then `count` little-endian `f32`s.
//! - `URL`s are absolute `file://` strings with percent-encoded paths.

use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds between 1970-01-01 and 2001-01-01 (Foundation's reference date).
pub const APPLE_REFERENCE_UNIX_OFFSET: f64 = 978_307_200.0;

/// "FEM2" face embedding magic, as a little-endian `u32`.
pub const FEM2_MAGIC: u32 = 0x4645_4D32;

pub fn base64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()
}

/// Encode an embedding the way `EmbeddingCodec.encode` does.
pub fn fem2_encode(vector: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + vector.len() * 4);
    out.extend_from_slice(&FEM2_MAGIC.to_le_bytes());
    out.extend_from_slice(&(vector.len() as u32).to_le_bytes());
    for v in vector {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Decode a FEM2 blob. `None` for empty, legacy (Vision feature print) or corrupt data,
/// exactly like `EmbeddingCodec.decode`.
pub fn fem2_decode(data: &[u8]) -> Option<Vec<f32>> {
    if data.len() < 8 {
        return None;
    }
    let magic = u32::from_le_bytes(data[0..4].try_into().ok()?);
    if magic != FEM2_MAGIC {
        return None;
    }
    let count = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    if count == 0 || data.len() != 8 + count * 4 {
        return None;
    }
    Some(
        data[8..]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
    )
}

/// Current time as a Foundation reference-date `Double`.
pub fn apple_now() -> f64 {
    system_time_to_apple(SystemTime::now())
}

pub fn system_time_to_apple(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64() - APPLE_REFERENCE_UNIX_OFFSET,
        Err(e) => -e.duration().as_secs_f64() - APPLE_REFERENCE_UNIX_OFFSET,
    }
}

pub fn apple_to_chrono_local(t: f64) -> chrono::DateTime<chrono::Local> {
    let unix = t + APPLE_REFERENCE_UNIX_OFFSET;
    let secs = unix.floor() as i64;
    let nanos = ((unix - unix.floor()) * 1e9) as u32;
    chrono::DateTime::from_timestamp(secs, nanos)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
}

/// Swift's `JSONEncoder` writes integral `Double`s without a fraction (`820262300`, not
/// `820262300.0`). Serialize-only helpers matching that, so rewritten files diff cleanly.
pub mod swift_double {
    use super::*;

    fn write<S: Serializer>(v: f64, s: S) -> Result<S::Ok, S::Error> {
        if v.fract() == 0.0 && v.abs() < 9.0e15 {
            s.serialize_i64(v as i64)
        } else {
            s.serialize_f64(v)
        }
    }

    pub fn serialize<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        write(*v, s)
    }

    /// A Swift `Float?`. `JSONEncoder` prints a `Float` with its shortest `Float` digits
    /// (`0.7423096`), so convert through that text rather than widening the bits, which would
    /// print `0.742309570312…` after `serde_json::to_value`.
    pub fn serialize_f32_opt<S: Serializer>(v: &Option<f32>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(v) => write(f32_as_swift_f64(*v), s),
            None => s.serialize_none(),
        }
    }

    /// The `f64` whose shortest digits are `v`'s shortest `f32` digits.
    pub fn f32_as_swift_f64(v: f32) -> f64 {
        if !v.is_finite() {
            return v as f64;
        }
        swift_f32_digits(v).parse().unwrap_or(v as f64)
    }

    /// `v`'s shortest round-tripping digits as Swift's `Float.description` spells them. When
    /// `v` lies exactly halfway between the two shortest candidates (`0.158203125`), Swift
    /// picks the one with an even last digit (`0.15820312`) where Rust rounds up
    /// (`0.15820313`).
    fn swift_f32_digits(v: f32) -> String {
        let shortest = v.to_string();
        let Some((_, digits)) = shortest.split_once('.') else {
            return shortest;
        };
        // The exact decimal value: an `f32` has at most 149 fractional digits.
        let exact = format!("{:.149}", v as f64);
        let exact = exact.trim_end_matches('0');
        let Some((_, exact_digits)) = exact.split_once('.') else {
            return shortest;
        };
        if exact_digits.len() != digits.len() + 1 || !exact_digits.ends_with('5') {
            return shortest;
        }
        let truncated = &exact[..exact.len() - 1];
        let even = truncated.bytes().last().is_some_and(|d| (d - b'0') % 2 == 0);
        if truncated != shortest && even && truncated.parse::<f32>() == Ok(v) {
            return truncated.to_string();
        }
        shortest
    }

    /// `CGRect` as `[[x, y], [w, h]]`.
    pub fn serialize_rect<S: Serializer>(r: &Option<[[f64; 2]; 2]>, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let Some(r) = r else {
            return s.serialize_none();
        };
        struct Pair([f64; 2]);
        impl Serialize for Pair {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let mut seq = s.serialize_seq(Some(2))?;
                seq.serialize_element(&Num(self.0[0]))?;
                seq.serialize_element(&Num(self.0[1]))?;
                seq.end()
            }
        }
        struct Num(f64);
        impl Serialize for Num {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                write(self.0, s)
            }
        }
        let mut seq = s.serialize_seq(Some(2))?;
        seq.serialize_element(&Pair(r[0]))?;
        seq.serialize_element(&Pair(r[1]))?;
        seq.end()
    }
}

/// Serde helpers for `Vec<u8>` fields stored as base64 strings.
pub mod data_base64 {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64_encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        base64_decode(&text).ok_or_else(|| serde::de::Error::custom("invalid base64 data"))
    }
}

/// Serde helpers for `Option<Vec<u8>>` fields stored as base64 strings.
pub mod opt_data_base64 {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => s.serialize_str(&base64_encode(b)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        let text = Option::<String>::deserialize(d)?;
        match text {
            Some(t) => base64_decode(&t)
                .map(Some)
                .ok_or_else(|| serde::de::Error::custom("invalid base64 data")),
            None => Ok(None),
        }
    }
}

/// Characters Foundation leaves unescaped in a file URL path (RFC 3986 `pchar` plus `/`).
fn is_url_path_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'-' | b'.' | b'_' | b'~' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+'
                | b',' | b';' | b'=' | b':' | b'@' | b'/'
        )
}

/// `file://` URL string for `path`, percent-encoding bytes like `URL(fileURLWithPath:)`.
/// Directories get a trailing slash when `is_dir` is set (Foundation's spelling for folders).
pub fn file_url_string(path: &Path, is_dir: bool) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::with_capacity(raw.len() + 16);
    out.push_str("file://");
    for &b in raw.as_bytes() {
        if is_url_path_safe(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    if is_dir && !out.ends_with('/') {
        out.push('/');
    }
    out
}

/// Decode a `file://` URL string into a filesystem path. Returns `None` for other schemes.
pub fn file_url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // Optional authority ("localhost") before the path.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let text = String::from_utf8(out).ok()?;
    let trimmed = if text.len() > 1 {
        text.trim_end_matches('/')
    } else {
        text.as_str()
    };
    Some(PathBuf::from(trimmed))
}

/// Last path component of a `file://` URL (the photo filename for face image URLs).
pub fn file_url_file_name(url: &str) -> Option<String> {
    file_url_to_path(url)?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// Serialize a JSON value exactly as `JSONEncoder` writes it with
/// `[.prettyPrinted, .sortedKeys]`, so rewriting an unchanged SwiftUI file keeps its bytes.
pub fn to_sorted_pretty_json(value: serde_json::Value) -> serde_json::Result<Vec<u8>> {
    Ok(crate::swift_json::to_vec_pretty_sorted(&value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fem2_matches_swift_layout() {
        let v = vec![0.5f32, -1.0, 0.25];
        let bytes = fem2_encode(&v);
        assert_eq!(&bytes[0..4], b"2MEF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 3);
        assert_eq!(fem2_decode(&bytes).unwrap(), v);
        // 512-d blobs start with the base64 prefix seen in real SwiftUI data.
        let blob = fem2_encode(&vec![0.0; 512]);
        assert!(base64_encode(&blob).starts_with("Mk1FRgACAAA"));
        assert!(fem2_decode(b"bogus-data").is_none());
        assert!(fem2_decode(&bytes[..bytes.len() - 1]).is_none());
    }

    #[test]
    fn file_urls_round_trip_with_percent_encoding() {
        let p = Path::new("/Users/me/Pictures/Ha\u{30a}ndball 2024/IMG 1.jpg");
        let url = file_url_string(p, false);
        assert_eq!(
            url,
            "file:///Users/me/Pictures/Ha%CC%8Andball%202024/IMG%201.jpg"
        );
        assert_eq!(file_url_to_path(&url).unwrap(), p);
        assert_eq!(file_url_file_name(&url).unwrap(), "IMG 1.jpg");
        let dir = file_url_string(Path::new("/tmp/x"), true);
        assert_eq!(dir, "file:///tmp/x/");
        assert_eq!(file_url_to_path(&dir).unwrap(), Path::new("/tmp/x"));
    }

    #[test]
    fn apple_dates_use_2001_reference() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(978_307_200 + 10);
        assert!((system_time_to_apple(t) - 10.0).abs() < 1e-6);
    }
}
