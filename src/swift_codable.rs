//! Swift `Codable` conventions on disk, shared by every SwiftUI-compatible store.
//!
//! - [`to_swift_json`]: `JSONEncoder` / `JSONSerialization` output byte-for-byte, including
//!   `.prettyPrinted` (two-space indent, `"key" : value`, empty containers as `[\n\n  ]`),
//!   `.sortedKeys`, slash escaping (`\/`, unless `.withoutEscapingSlashes`) and Swift's number
//!   formatting (`1.0` encodes as `1`).
//! - ISO-8601 dates as written by `.iso8601` (`2026-12-25T11:15:00Z`, UTC, no fraction; a
//!   fraction would make SwiftUI's decoder fail) and refdate Doubles (seconds since 2001-01-01).
//! - Uppercase UUID strings.
//! - `URL` values (`file:///…`) for local paths, percent-encoded like `URL(fileURLWithPath:)`.
//!
//! See docs/parity/gap-data-compat.md §2.1.

#![allow(dead_code)] // Foundation API; consumers land incrementally.

use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

/// Seconds between the Unix epoch and the Core Foundation reference date (2001-01-01).
pub const REFDATE_UNIX_OFFSET: f64 = 978_307_200.0;

// ---------------------------------------------------------------------------
// JSON writer
// ---------------------------------------------------------------------------

/// Output options matching `JSONEncoder.OutputFormatting`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwiftJsonFormat {
    pub pretty: bool,
    pub sorted_keys: bool,
    pub escape_slashes: bool,
}

impl SwiftJsonFormat {
    /// `[.prettyPrinted, .sortedKeys]`: most SwiftUI stores, exports and `mission_plans.json`.
    pub const PRETTY_SORTED: Self = Self {
        pretty: true,
        sorted_keys: true,
        escape_slashes: true,
    };
    /// `[.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]`: `AtomicJSONDocumentStore`.
    pub const PRETTY_SORTED_UNESCAPED: Self = Self {
        pretty: true,
        sorted_keys: true,
        escape_slashes: false,
    };
    /// `[.sortedKeys]`: template files rewritten through `TemplateJSONPreservation`.
    pub const COMPACT_SORTED: Self = Self {
        pretty: false,
        sorted_keys: true,
        escape_slashes: true,
    };
}

/// Serializes `value` the way Swift's `JSONEncoder` does with `format`.
pub fn to_swift_json(value: &Value, format: SwiftJsonFormat) -> String {
    let mut out = String::new();
    write_value(&mut out, value, format, 0);
    out
}

/// [`to_swift_json`] for any `Serialize` value.
pub fn to_swift_json_from<T: serde::Serialize>(
    value: &T,
    format: SwiftJsonFormat,
) -> serde_json::Result<String> {
    Ok(to_swift_json(&serde_json::to_value(value)?, format))
}

fn write_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_value(out: &mut String, value: &Value, f: SwiftJsonFormat, level: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&format_number(n)),
        Value::String(s) => write_string(out, s, f.escape_slashes),
        Value::Array(items) => {
            out.push('[');
            if f.pretty {
                out.push('\n');
            }
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if f.pretty {
                        out.push('\n');
                    }
                }
                if f.pretty {
                    write_indent(out, level + 1);
                }
                write_value(out, item, f, level + 1);
            }
            if f.pretty {
                out.push('\n');
                write_indent(out, level);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            if f.pretty {
                out.push('\n');
            }
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            if f.sorted_keys {
                entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            }
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if f.pretty {
                        out.push('\n');
                    }
                }
                if f.pretty {
                    write_indent(out, level + 1);
                }
                write_string(out, key, f.escape_slashes);
                out.push_str(if f.pretty { " : " } else { ":" });
                write_value(out, item, f, level + 1);
            }
            if f.pretty {
                out.push('\n');
                write_indent(out, level);
            }
            out.push('}');
        }
    }
}

fn write_string(out: &mut String, s: &str, escape_slashes: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if escape_slashes => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Swift's `Double.description`, minus a trailing `.0` (as `JSONEncoder` writes it).
fn format_number(n: &serde_json::Number) -> String {
    if n.is_i64() || n.is_u64() {
        return n.to_string();
    }
    let Some(f) = n.as_f64() else {
        return n.to_string();
    };
    format_swift_double(f)
}

/// Formats `f` like Swift's `Double.description` (shortest round-trip digits; exponential
/// notation below 1e-4 or from 2^53 up), dropping a trailing `.0`.
pub fn format_swift_double(f: f64) -> String {
    if !f.is_finite() {
        return "0".to_string();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    // Rust's `{:e}` yields the shortest round-trip digits, e.g. `4.998135875783562e1`.
    let sci = format!("{f:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if negative { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let mut m = digits[..1].to_string();
        if digits.len() > 1 {
            m.push('.');
            m.push_str(&digits[1..]);
        }
        let exp_sign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{m}e{exp_sign}{:02}", exp.abs());
    }
    let point = exp + 1; // digits before the decimal point
    let body = if point <= 0 {
        format!("0.{}{}", "0".repeat((-point) as usize), digits)
    } else if (point as usize) >= digits.len() {
        format!("{}{}", digits, "0".repeat(point as usize - digits.len()))
    } else {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    };
    format!("{sign}{body}")
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

/// `JSONEncoder.dateEncodingStrategy = .iso8601`: UTC, whole seconds, `Z`.
pub fn iso8601(date: DateTime<Utc>) -> String {
    date.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// [`iso8601`] for Unix milliseconds.
pub fn iso8601_from_unix_ms(ms: i64) -> String {
    iso8601(Utc.timestamp_millis_opt(ms).single().unwrap_or_else(Utc::now))
}

/// The current time as SwiftUI would encode it.
pub fn iso8601_now() -> String {
    iso8601(Utc::now())
}

/// Parses an ISO-8601 date as written by Swift (`…Z`), also accepting fractional seconds,
/// numeric offsets and a missing zone (read as UTC).
pub fn parse_iso8601(text: &str) -> Option<DateTime<Utc>> {
    let text = text.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(text, fmt) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    None
}

/// Converts a refdate (seconds since 2001-01-01) to Unix seconds.
pub fn refdate_to_unix(refdate: f64) -> f64 {
    refdate + REFDATE_UNIX_OFFSET
}

/// Converts Unix seconds to a refdate.
pub fn unix_to_refdate(unix: f64) -> f64 {
    unix - REFDATE_UNIX_OFFSET
}

/// Reads a Swift `Date` in either encoding: an ISO-8601 string or a refdate number.
pub fn date_from_value(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::String(s) => parse_iso8601(s),
        Value::Number(n) => {
            let unix = refdate_to_unix(n.as_f64()?);
            Utc.timestamp_millis_opt((unix * 1000.0).round() as i64).single()
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// UUIDs
// ---------------------------------------------------------------------------

/// A new random UUID in Swift's `uuidString` form (uppercase).
pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string().to_ascii_uppercase()
}

/// The canonical uppercase form of `text`, if it is a UUID.
pub fn normalize_uuid(text: &str) -> Option<String> {
    uuid::Uuid::parse_str(text.trim())
        .ok()
        .map(|u| u.to_string().to_ascii_uppercase())
}

/// A stable UUID derived from `seed`, for migrating Rust ids that aren't UUIDs (so a repeated
/// import maps the same item to the same UUID).
pub fn uuid_from_seed(seed: &str) -> String {
    if let Some(existing) = normalize_uuid(seed) {
        return existing;
    }
    let digest = crate::ingest::sha256_bytes(seed.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0F) | 0x50; // version 5-style marker (name-based)
    bytes[8] = (bytes[8] & 0x3F) | 0x80; // RFC 4122 variant
    uuid::Uuid::from_bytes(bytes)
        .to_string()
        .to_ascii_uppercase()
}

// ---------------------------------------------------------------------------
// File URLs
// ---------------------------------------------------------------------------

/// `URL(fileURLWithPath:isDirectory:).absoluteString` for a local path. Directories end in `/`.
pub fn file_url_from_path(path: &Path, is_directory: bool) -> String {
    let raw = path.to_string_lossy();
    let mut encoded = String::from("file://");
    for b in raw.as_bytes() {
        let c = *b as char;
        let keep = c.is_ascii_alphanumeric()
            || matches!(c, '/' | '-' | '.' | '_' | '~' | '!' | '$' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | ';' | '=' | ':' | '@');
        if keep {
            encoded.push(c);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    if is_directory && !encoded.ends_with('/') {
        encoded.push('/');
    }
    encoded
}

/// The local path of a `file://` URL string (percent-decoded). Plain absolute paths are
/// accepted too.
pub fn path_from_file_url(url: &str) -> Option<PathBuf> {
    let rest = if let Some(rest) = url.strip_prefix("file://") {
        // `file://localhost/path` is valid too.
        rest.strip_prefix("localhost").unwrap_or(rest)
    } else if url.starts_with('/') {
        return Some(PathBuf::from(url));
    } else {
        return None;
    };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let mut text = String::from_utf8(out).ok()?;
    if text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    if text.is_empty() {
        return None;
    }
    Some(PathBuf::from(text))
}

// ---------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64, as Swift encodes `Data`.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Decodes standard base64 (padding optional, whitespace ignored).
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Bookmarks
// ---------------------------------------------------------------------------

/// The folder a SwiftUI bookmark (`URL.bookmarkData`) points to, resolved without UI or
/// mounting volumes. Rust isn't sandboxed, so it needs the path only, not the security scope.
/// `None` off macOS, where bookmarks can't be resolved.
#[cfg(target_os = "macos")]
pub fn bookmark_path(bytes: &[u8]) -> Option<PathBuf> {
    use core_foundation::base::TCFType;
    use core_foundation::data::CFData;
    use core_foundation::url::CFURL;
    use core_foundation_sys::base::{Boolean, CFRelease, kCFAllocatorDefault};
    use core_foundation_sys::error::CFErrorRef;
    use core_foundation_sys::url::{
        CFURLCreateByResolvingBookmarkData, kCFURLBookmarkResolutionWithoutMountingMask,
        kCFURLBookmarkResolutionWithoutUIMask,
    };
    if bytes.is_empty() {
        return None;
    }
    let data = CFData::from_buffer(bytes);
    let mut stale: Boolean = 0;
    let mut error: CFErrorRef = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the call; the returned URL follows the create rule.
    let url = unsafe {
        CFURLCreateByResolvingBookmarkData(
            kCFAllocatorDefault,
            data.as_concrete_TypeRef(),
            kCFURLBookmarkResolutionWithoutUIMask | kCFURLBookmarkResolutionWithoutMountingMask,
            std::ptr::null(),
            std::ptr::null(),
            &mut stale,
            &mut error,
        )
    };
    if url.is_null() {
        if !error.is_null() {
            // SAFETY: the error was returned under the create rule.
            unsafe { CFRelease(error as _) };
        }
        return None;
    }
    // SAFETY: non-null URL returned under the create rule.
    unsafe { CFURL::wrap_under_create_rule(url) }.to_path()
}

#[cfg(not(target_os = "macos"))]
pub fn bookmark_path(_bytes: &[u8]) -> Option<PathBuf> {
    None
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// Writes `bytes` atomically: a uniquely named temp file in the same directory, fsync, then
/// rename over `path`. Creates the parent directory.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let tmp = parent.join(format!(".{name}.tmp-{}-{}", std::process::id(), new_uuid()));
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Merges `known` into `target`, keeping every other key of `target` (unknown keys written by
/// SwiftUI or a newer version). `Null` values in `known` remove the key.
pub fn merge_known_keys(target: &mut serde_json::Map<String, Value>, known: serde_json::Map<String, Value>) {
    for (key, value) in known {
        if value.is_null() {
            target.remove(&key);
        } else {
            target.insert(key, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pretty_sorted_matches_json_encoder() {
        let value = json!({
            "missions": [{"id": "A", "linkedFolderPaths": [], "path": "/a/b", "n": 1.0, "x": 0.92}],
            "schemaVersion": 1,
            "empty": {}
        });
        let text = to_swift_json(&value, SwiftJsonFormat::PRETTY_SORTED);
        let expected = "{\n  \"empty\" : {\n\n  },\n  \"missions\" : [\n    {\n      \"id\" : \"A\",\n      \"linkedFolderPaths\" : [\n\n      ],\n      \"n\" : 1,\n      \"path\" : \"\\/a\\/b\",\n      \"x\" : 0.92\n    }\n  ],\n  \"schemaVersion\" : 1\n}";
        assert_eq!(text, expected);
        // Still valid JSON that round-trips.
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["missions"][0]["path"], "/a/b");
        let compact = to_swift_json(&json!({"b": [1, 2], "a": "x/y"}), SwiftJsonFormat::COMPACT_SORTED);
        assert_eq!(compact, "{\"a\":\"x\\/y\",\"b\":[1,2]}");
    }

    #[test]
    fn doubles_format_like_swift() {
        assert_eq!(format_swift_double(1.0), "1");
        assert_eq!(format_swift_double(0.92), "0.92");
        assert_eq!(format_swift_double(1.7000000000000002), "1.7000000000000002");
        assert_eq!(format_swift_double(-12.5), "-12.5");
        assert_eq!(format_swift_double(0.0001), "0.0001");
        assert_eq!(format_swift_double(0.00001), "1e-05");
        assert_eq!(format_swift_double(1e16), "1e+16");
        assert_eq!(format_swift_double(120.0), "120");
        assert_eq!(format_swift_double(49.98135875783562), "49.98135875783562");
    }

    #[test]
    fn dates_and_urls_round_trip() {
        let d = parse_iso8601("2026-12-25T11:15:00Z").unwrap();
        assert_eq!(iso8601(d), "2026-12-25T11:15:00Z");
        assert_eq!(iso8601(parse_iso8601("2026-12-25T12:15:00.250+01:00").unwrap()), "2026-12-25T11:15:00Z");
        let from_ref = date_from_value(&json!(0.0)).unwrap();
        assert_eq!(from_ref.timestamp(), 978_307_200);

        let url = file_url_from_path(Path::new("/Users/a b/Bilder/Æøå#1"), true);
        assert_eq!(url, "file:///Users/a%20b/Bilder/%C3%86%C3%B8%C3%A5%231/");
        assert_eq!(path_from_file_url(&url).unwrap(), PathBuf::from("/Users/a b/Bilder/Æøå#1"));
        assert_eq!(path_from_file_url("/plain/path").unwrap(), PathBuf::from("/plain/path"));
    }

    #[test]
    fn uuids_and_base64() {
        let id = new_uuid();
        assert_eq!(id, id.to_ascii_uppercase());
        assert_eq!(normalize_uuid(&id.to_lowercase()).unwrap(), id);
        assert_eq!(uuid_from_seed("m-abc-1"), uuid_from_seed("m-abc-1"));
        assert!(normalize_uuid(&uuid_from_seed("m-abc-1")).is_some());
        for sample in [&b""[..], b"f", b"fo", b"foo", b"foobar\xff\x00"] {
            assert_eq!(base64_decode(&base64_encode(sample)).unwrap(), sample);
        }
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bookmarks_resolve_to_their_folder() {
        use core_foundation::base::TCFType;
        use core_foundation::data::CFData;
        use core_foundation::url::CFURL;
        use core_foundation_sys::url::CFURLCreateBookmarkData;
        let dir = std::env::temp_dir().join(format!("apa-bookmark-{}", new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = CFURL::from_path(&dir, true).unwrap();
        // SAFETY: valid URL; the returned data follows the create rule.
        let data = unsafe {
            CFURLCreateBookmarkData(
                std::ptr::null(),
                url.as_concrete_TypeRef(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        assert!(!data.is_null());
        let bytes = unsafe { CFData::wrap_under_create_rule(data) }.bytes().to_vec();
        let resolved = bookmark_path(&bytes).unwrap();
        assert_eq!(resolved.canonicalize().unwrap(), dir.canonicalize().unwrap());
        assert_eq!(bookmark_path(b"not a bookmark"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
