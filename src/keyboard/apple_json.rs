//! JSON written byte for byte like Foundation's `JSONEncoder` with
//! `outputFormatting = [.prettyPrinted, .sortedKeys]`, so files Rust shares with the SwiftUI
//! app (such as `.apkeys` keyboard presets) are identical to the ones SwiftUI writes.
//!
//! Verified against `JSONEncoder` on macOS: two-space indent, `"key" : value`, keys sorted by
//! code unit (not case-insensitively), empty containers as `[\n\n<indent>]`, `/` escaped as
//! `\/`, control characters as `\b \f \n \r \t` or `\u00xx`, everything else raw UTF-8, and no
//! trailing newline.

use serde_json::Value;

pub fn to_pretty_sorted(value: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, value, 0);
    out
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_value(out: &mut String, value: &Value, level: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_string(out, s),
        Value::Array(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                indent(out, level + 1);
                write_value(out, item, level + 1);
            }
            out.push('\n');
            indent(out, level);
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            // Foundation sorts by UTF-16 code unit; for keys within the BMP that equals the
            // byte order of their UTF-8 encoding, which is what `str::cmp` compares.
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push_str("{\n");
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                indent(out, level + 1);
                write_string(out, key);
                out.push_str(" : ");
                write_value(out, &map[key], level + 1);
            }
            out.push('\n');
            indent(out, level);
            out.push('}');
        }
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_foundation_json_encoder_output() {
        let value = serde_json::json!({
            "version": 1,
            "format": "f",
            "name": "My \"Keys\" / Ø\ttab\u{1}",
            "shortcuts": {
                "alpha2": [],
                "Zed": [],
                "alpha10": [],
                "labelRed": [{"key": "6", "modifiers": 0}, {"key": "1", "modifiers": 1}],
                "showVariableReference": [{"key": "/", "modifiers": 2}],
            },
            "empty": {},
        });
        // Bytes produced by `JSONEncoder` ([.prettyPrinted, .sortedKeys]) for the same value.
        let expected = "{\n  \"empty\" : {\n\n  },\n  \"format\" : \"f\",\n  \"name\" : \"My \\\"Keys\\\" \\/ Ø\\ttab\\u0001\",\n  \"shortcuts\" : {\n    \"Zed\" : [\n\n    ],\n    \"alpha10\" : [\n\n    ],\n    \"alpha2\" : [\n\n    ],\n    \"labelRed\" : [\n      {\n        \"key\" : \"6\",\n        \"modifiers\" : 0\n      },\n      {\n        \"key\" : \"1\",\n        \"modifiers\" : 1\n      }\n    ],\n    \"showVariableReference\" : [\n      {\n        \"key\" : \"\\/\",\n        \"modifiers\" : 2\n      }\n    ]\n  },\n  \"version\" : 1\n}";
        assert_eq!(to_pretty_sorted(&value), expected);
    }
}
