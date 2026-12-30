//! JSON text exactly as Foundation's `JSONEncoder` writes it with
//! `outputFormatting = [.prettyPrinted, .sortedKeys]`, the format of every SwiftUI data file
//! the Rust app shares (team records, `match_roster.json`, `face_data.json`).
//!
//! Matching the bytes, not just the values, keeps a Rust rewrite of an unchanged record
//! identical to SwiftUI's, so `sha256` revisions and iCloud sync do not churn:
//! - two-space indent and `"key" : value` separators;
//! - keys sorted (serde_json's default `Map` is a `BTreeMap`);
//! - `/` escaped as `\/`, non-ASCII written as UTF-8;
//! - empty arrays and objects written as `[\n\n<indent>]` / `{\n\n<indent>}`;
//! - whole doubles without a fraction (`1`), exponents as `1e-05` / `1e+16`.
//!
//! Depends only on `serde_json`, so the MCP binary can include it with `#[path]`.

use serde_json::Value;

/// Pretty, key-sorted JSON in Foundation's format.
pub fn to_vec_pretty_sorted(value: &Value) -> Vec<u8> {
    let mut out = String::new();
    write_value(value, 0, &mut out);
    out.into_bytes()
}

/// Serialize any `Serialize` value through [`Value`] (sorting its keys) in Foundation's format.
pub fn encode_pretty_sorted<T: serde::Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
    Ok(to_vec_pretty_sorted(&serde_json::to_value(value)?))
}

/// Compact, key-sorted JSON as `JSONEncoder` writes it with `outputFormatting = [.sortedKeys]`
/// (no whitespace, `/` escaped). SwiftUI hashes this form for MCP `sha256:` revisions.
pub fn to_vec_compact_sorted(value: &Value) -> Vec<u8> {
    let mut out = String::new();
    write_compact(value, &mut out);
    out.into_bytes()
}

fn write_compact(value: &Value, out: &mut String) {
    match value {
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_compact(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_compact(&map[key.as_str()], out);
            }
            out.push('}');
        }
        other => write_value(other, 0, out),
    }
}

fn indent(level: usize, out: &mut String) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_value(value: &Value, level: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(n, out),
        Value::String(s) => write_string(s, out),
        Value::Array(items) => {
            out.push('[');
            out.push('\n');
            if items.is_empty() {
                out.push('\n');
            }
            for (i, item) in items.iter().enumerate() {
                indent(level + 1, out);
                write_value(item, level + 1, out);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(level, out);
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            out.push('\n');
            if map.is_empty() {
                out.push('\n');
            }
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (i, key) in keys.iter().enumerate() {
                indent(level + 1, out);
                write_string(key, out);
                out.push_str(" : ");
                write_value(&map[key.as_str()], level + 1, out);
                if i + 1 < keys.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(level, out);
            out.push('}');
        }
    }
}

fn write_number(n: &serde_json::Number, out: &mut String) {
    if n.is_i64() || n.is_u64() {
        out.push_str(&n.to_string());
        return;
    }
    let Some(f) = n.as_f64() else {
        out.push_str(&n.to_string());
        return;
    };
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 {
        out.push_str(&format!("{}", f as i64));
        return;
    }
    // Swift's `description` switches to exponent form below 1e-4 and from 1e16, spelled
    // `1e-05` / `1.5e+16`; Rust's `{:e}` gives the same shortest digits as `1e-5` / `1.5e16`.
    let a = f.abs();
    if f.is_finite() && a != 0.0 && !(1e-4..1e16).contains(&a) {
        let text = format!("{f:e}");
        if let Some((mantissa, exp)) = text.split_once('e') {
            let (sign, digits) = match exp.strip_prefix('-') {
                Some(d) => ('-', d),
                None => ('+', exp),
            };
            out.push_str(mantissa);
            out.push('e');
            out.push(sign);
            if digits.len() < 2 {
                out.push('0');
            }
            out.push_str(digits);
            return;
        }
    }
    out.push_str(&n.to_string());
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches_foundation_pretty_sorted_output() {
        let v = json!({
            "roster": [],
            "name": "Bodø/Glimt \"BG\"",
            "primaryColor": { "r": 1.0, "g": 0.5, "b": 0 },
            "createdAt": 820273260.700252,
            "tiny": 0.00001,
            "meta": {},
        });
        let text = String::from_utf8(to_vec_pretty_sorted(&v)).unwrap();
        assert_eq!(
            text,
            "{\n  \"createdAt\" : 820273260.700252,\n  \"meta\" : {\n\n  },\n  \"name\" : \"Bodø\\/Glimt \\\"BG\\\"\",\n  \"primaryColor\" : {\n    \"b\" : 0,\n    \"g\" : 0.5,\n    \"r\" : 1\n  },\n  \"roster\" : [\n\n  ],\n  \"tiny\" : 1e-05\n}"
        );
        let back: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back["name"], "Bodø/Glimt \"BG\"");
    }
}
