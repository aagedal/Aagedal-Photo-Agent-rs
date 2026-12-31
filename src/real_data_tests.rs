//! Round-trip checks against a COPY of a real Photo Agent (SwiftUI) user's data.
//!
//! These tests never read the real data locations. Make a private copy first with
//! `scripts/real-data/copy_real_swift_data.sh <dest> <photo folder>...`, then run
//!
//! ```text
//! AAGEDAL_PHOTO_AGENT_DATA_DIR=$(mktemp -d) APA_REAL_DATA_COPY=<dest> \
//!     cargo test --bin aagedal-photo-agent real_data -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Layout of `<dest>` (what the script writes):
//! - `app-support/`: `~/Library/Application Support/Aagedal Photo Agent` without models
//! - `secondary/`: `~/Library/Application Support/AagedalPhotoAgent`
//! - `icloud/`: the iCloud container's `Documents`
//! - `defaults.json`: the preferences domain, converted by
//!   `scripts/real-data/defaults_plist_to_json.py`
//! - `rust-state-real/`: the legacy Rust state folder (settings.json, missions.json, …)
//! - `folders/<id>/`: photo folders (top-level files plus `.face_data`, `.photo_metadata`, …)
//! - `import-root/`: a folder holding a `.aagedal_import_ledger.jsonl`
//!
//! Every test clones what it changes into its own temp folder, so the copy stays pristine.
//! Reports name files by their folder id and print JSON paths and counts, never field values,
//! so logs carry no private data. Set `APA_REAL_DATA_SHOW_VALUES=1` to include short values.

#![allow(dead_code)]

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::test_support::TempDir;

/// The copy root from `APA_REAL_DATA_COPY`, if set. Refuses paths inside the real data
/// locations, so a typo can never point these tests at the originals.
pub(crate) fn copy_root() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("APA_REAL_DATA_COPY")?);
    let canonical = root.canonicalize().unwrap_or(root.clone());
    let home = dirs::home_dir().unwrap_or_default();
    for forbidden in [
        "Library/Application Support/Aagedal Photo Agent",
        "Library/Application Support/AagedalPhotoAgent",
        "Library/Application Support/aagedal-photo-agent",
        "Library/Mobile Documents",
        "Pictures",
    ] {
        let real = home.join(forbidden);
        let real = real.canonicalize().unwrap_or(real);
        assert!(
            !canonical.starts_with(&real),
            "APA_REAL_DATA_COPY must point at a copy, not at {}",
            real.display()
        );
    }
    let data_dir = crate::app_paths::data_dir_override()
        .expect("set AAGEDAL_PHOTO_AGENT_DATA_DIR to a scratch folder for real-data tests");
    assert!(
        !data_dir.starts_with(home.join("Library")),
        "AAGEDAL_PHOTO_AGENT_DATA_DIR must be a scratch folder"
    );
    Some(canonical)
}

pub(crate) fn show_values() -> bool {
    std::env::var_os("APA_REAL_DATA_SHOW_VALUES").is_some()
}

/// Every photo folder copy under `<copy>/folders`, with its id.
pub(crate) fn photo_folders(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(root.join("folders"))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Recursively copies `src` into `dst` (APFS clones are not needed; the stores are small).
pub(crate) fn copy_tree(src: &Path, dst: &Path) {
    if src.is_dir() {
        std::fs::create_dir_all(dst).unwrap();
        for entry in std::fs::read_dir(src).unwrap().flatten() {
            copy_tree(&entry.path(), &dst.join(entry.file_name()));
        }
    } else if src.is_file() {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        clone_file(src, dst);
    }
}

/// Copies one file, as an APFS clone when possible (photos are large).
pub(crate) fn clone_file(src: &Path, dst: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn clonefile(src: *const libc::c_char, dst: *const libc::c_char, flags: u32) -> libc::c_int;
        }
        let s = CString::new(src.as_os_str().as_bytes()).unwrap();
        let d = CString::new(dst.as_os_str().as_bytes()).unwrap();
        // SAFETY: two valid NUL-terminated paths.
        if unsafe { clonefile(s.as_ptr(), d.as_ptr(), 0) } == 0 {
            return;
        }
    }
    std::fs::copy(src, dst).unwrap();
}

/// A photo folder clone: top-level files and hidden store folders, not subfolders.
pub(crate) fn clone_photo_folder(src: &Path, label: &str) -> TempDir {
    let tmp = TempDir::new(label);
    for entry in std::fs::read_dir(src).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_file() {
            clone_file(&path, &tmp.path().join(&name));
        } else if path.is_dir() && name.to_string_lossy().starts_with('.') {
            copy_tree(&path, &tmp.path().join(&name));
        }
    }
    tmp
}

/// `relative path → SHA-256` for every file under `root`.
pub(crate) fn snapshot(root: &Path) -> BTreeMap<String, String> {
    use sha2::{Digest, Sha256};
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if let Ok(bytes) = std::fs::read(&path) {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                let digest = Sha256::digest(&bytes);
                out.insert(rel, digest.iter().map(|b| format!("{b:02x}")).collect());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// Files that differ between two snapshots: (created, changed, removed).
pub(crate) fn snapshot_diff(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let created = after.keys().filter(|k| !before.contains_key(*k)).cloned().collect();
    let changed = after
        .iter()
        .filter(|(k, v)| before.get(*k).is_some_and(|b| b != *v))
        .map(|(k, _)| k.clone())
        .collect();
    let removed = before.keys().filter(|k| !after.contains_key(*k)).cloned().collect();
    (created, changed, removed)
}

// ---------------------------------------------------------------------------------------------
// JSON comparison
// ---------------------------------------------------------------------------------------------

/// Differences between an original SwiftUI JSON value and Rust's re-encoding.
#[derive(Debug, Default)]
pub(crate) struct JsonDiff {
    /// Keys SwiftUI wrote that Rust dropped.
    pub missing: Vec<String>,
    /// Keys Rust added.
    pub added: Vec<String>,
    /// Values that decode differently.
    pub changed: Vec<String>,
    /// Same instant, different ISO-8601 spelling.
    pub date_respelled: Vec<String>,
}

impl JsonDiff {
    pub fn is_empty(&self) -> bool {
        self.missing.is_empty() && self.added.is_empty() && self.changed.is_empty()
    }

    pub fn all(&self) -> impl Iterator<Item = String> + '_ {
        self.missing
            .iter()
            .map(|p| format!("missing {p}"))
            .chain(self.added.iter().map(|p| format!("added {p}")))
            .chain(self.changed.iter().map(|p| format!("changed {p}")))
            .chain(self.date_respelled.iter().map(|p| format!("date-respelled {p}")))
    }
}

/// Collapses ids and file paths used as object keys, and array indices, so paths group.
fn generic_key(key: &str) -> String {
    let uuidish = key.len() >= 32
        && key.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    if uuidish || key.contains('/') || key.contains('.') {
        "<key>".to_string()
    } else {
        key.to_string()
    }
}

fn short(value: &Value) -> String {
    if !show_values() {
        return match value {
            Value::Null => "null".into(),
            Value::Bool(_) => "bool".into(),
            Value::Number(_) => "number".into(),
            Value::String(s) => format!("string({})", s.chars().count()),
            Value::Array(a) => format!("array({})", a.len()),
            Value::Object(o) => format!("object({})", o.len()),
        };
    }
    let text = value.to_string();
    text.chars().take(80).collect()
}

fn numbers_equal(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    match (a.as_i64(), b.as_i64()) {
        (Some(x), Some(y)) => x == y,
        _ => a.as_f64() == b.as_f64(),
    }
}

/// Compares `original` (SwiftUI) with `rewritten` (Rust). Numbers compare by value and
/// ISO-8601 strings by instant.
pub(crate) fn json_diff(original: &Value, rewritten: &Value) -> JsonDiff {
    let mut diff = JsonDiff::default();
    diff_into(original, rewritten, "$", &mut diff);
    diff
}

fn diff_into(a: &Value, b: &Value, path: &str, out: &mut JsonDiff) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, va) in x {
                let p = format!("{path}.{}", generic_key(k));
                match y.get(k) {
                    Some(vb) => diff_into(va, vb, &p, out),
                    None => out.missing.push(format!("{p} ({})", short(va))),
                }
            }
            for (k, vb) in y {
                if !x.contains_key(k) {
                    out.added.push(format!("{path}.{} ({})", generic_key(k), short(vb)));
                }
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                out.changed
                    .push(format!("{path} length {} -> {}", x.len(), y.len()));
            }
            for (va, vb) in x.iter().zip(y) {
                diff_into(va, vb, &format!("{path}[]"), out);
            }
        }
        (Value::Number(x), Value::Number(y)) => {
            if !numbers_equal(x, y) {
                out.changed.push(format!("{path} {} -> {}", short(a), short(b)));
            }
        }
        (Value::String(x), Value::String(y)) if x != y => {
            let dx = crate::swift_codable::parse_iso8601(x);
            let dy = crate::swift_codable::parse_iso8601(y);
            match (dx, dy) {
                (Some(dx), Some(dy)) if dx == dy => out.date_respelled.push(path.to_string()),
                _ => out.changed.push(format!("{path} {} -> {}", short(a), short(b))),
            }
        }
        _ if a == b => {}
        _ => out.changed.push(format!("{path} {} -> {}", short(a), short(b))),
    }
}

/// Per-store tally printed at the end of each test.
#[derive(Default)]
pub(crate) struct Report {
    pub store: String,
    pub checked: usize,
    pub decode_failed: Vec<String>,
    pub byte_identical: usize,
    pub semantic_identical: usize,
    /// Generic diff path → number of files showing it.
    pub diffs: BTreeMap<String, usize>,
    /// Free-form problems (no-op save rewrote a file, …).
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

impl Report {
    pub fn new(store: &str) -> Self {
        Self {
            store: store.to_string(),
            ..Default::default()
        }
    }

    /// Records one file's round trip: `original` bytes vs Rust's `rewritten` bytes.
    pub fn record(&mut self, file: &str, original: &[u8], rewritten: &[u8]) -> bool {
        self.checked += 1;
        if original == rewritten {
            self.byte_identical += 1;
            self.semantic_identical += 1;
            return true;
        }
        let (Ok(a), Ok(b)) = (
            serde_json::from_slice::<Value>(original),
            serde_json::from_slice::<Value>(rewritten),
        ) else {
            self.problems.push(format!("{file}: not comparable as JSON"));
            return false;
        };
        let diff = json_diff(&a, &b);
        if diff.is_empty() {
            self.semantic_identical += 1;
            self.notes.push(format!("{file}: same JSON, bytes differ at {}", first_difference(original, rewritten)));
        }
        let mut seen = BTreeSet::new();
        for d in diff.all() {
            if seen.insert(d.clone()) {
                *self.diffs.entry(d).or_default() += 1;
            }
        }
        if !diff.is_empty() && diff.date_respelled.is_empty() && show_values() {
            self.notes.push(format!("{file}: semantic diff"));
        }
        diff.is_empty()
    }

    pub fn print(&self) {
        eprintln!(
            "REPORT {}: checked={} decode_failed={} byte_identical={} semantic_identical={} problems={}",
            self.store,
            self.checked,
            self.decode_failed.len(),
            self.byte_identical,
            self.semantic_identical,
            self.problems.len()
        );
        for f in &self.decode_failed {
            eprintln!("  DECODE-FAILED {f}");
        }
        for (d, n) in &self.diffs {
            eprintln!("  DIFF x{n}: {d}");
        }
        for p in &self.problems {
            eprintln!("  PROBLEM {p}");
        }
        for n in self.notes.iter().take(25) {
            eprintln!("  note {n}");
        }
        if self.notes.len() > 25 {
            eprintln!("  note ... and {} more", self.notes.len() - 25);
        }
    }

    /// Prints, then fails the test on decode failures or problems (semantic diffs are listed
    /// for review; each store's test decides whether they are allowed).
    pub fn finish(&self) {
        self.print();
        assert!(
            self.decode_failed.is_empty() && self.problems.is_empty(),
            "{}: see REPORT above",
            self.store
        );
    }
}

/// Where two byte strings first differ, with letters and digits masked (`x`, `9`) so the
/// context shows the formatting without private text.
pub(crate) fn first_difference(a: &[u8], b: &[u8]) -> String {
    let i = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let context = |t: &[u8]| -> String {
        let lo = i.saturating_sub(24);
        let hi = (i + 24).min(t.len());
        let text = String::from_utf8_lossy(&t[lo.min(hi)..hi]).into_owned();
        if show_values() {
            return text;
        }
        text.chars()
            .map(|c| {
                if c.is_alphabetic() {
                    'x'
                } else if c.is_ascii_digit() {
                    '9'
                } else {
                    c
                }
            })
            .collect()
    };
    format!("byte {i} (len {} vs {}): {:?} vs {:?}", a.len(), b.len(), context(a), context(b))
}

/// Byte- and mtime-level check that a no-op save left `path` alone.
pub(crate) struct FileStamp {
    bytes: Option<Vec<u8>>,
    modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    pub fn of(path: &Path) -> Self {
        Self {
            bytes: std::fs::read(path).ok(),
            modified: std::fs::metadata(path).and_then(|m| m.modified()).ok(),
        }
    }

    /// `None` when untouched, else what changed.
    pub fn changed(&self, path: &Path) -> Option<&'static str> {
        let now = Self::of(path);
        if now.bytes != self.bytes {
            Some("content changed")
        } else if now.modified != self.modified {
            Some("rewritten with identical bytes")
        } else {
            None
        }
    }
}

/// `<folder id>/<relative path>` for reports.
fn label(id: &str, rel: &Path) -> String {
    format!("{id}/{}", rel.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_diff_compares_numbers_by_value_and_dates_by_instant() {
        let a = serde_json::json!({"n": 1, "f": 0.5, "d": "2026-01-02T03:04:05Z", "gone": true, "list": [1, 2]});
        let b = serde_json::json!({"n": 1.0, "f": 0.5, "d": "2026-01-02T03:04:05.000Z", "new": 1, "list": [1]});
        let diff = json_diff(&a, &b);
        assert_eq!(diff.missing.len(), 1);
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.changed, vec!["$.list length 2 -> 1".to_string()]);
        assert_eq!(diff.date_respelled, vec!["$.d".to_string()]);
    }

    #[test]
    fn snapshots_list_created_changed_and_removed_files() {
        let tmp = TempDir::new("snap");
        std::fs::write(tmp.join("a"), b"1").unwrap();
        std::fs::write(tmp.join("b"), b"1").unwrap();
        let before = snapshot(tmp.path());
        std::fs::write(tmp.join("a"), b"2").unwrap();
        std::fs::remove_file(tmp.join("b")).unwrap();
        std::fs::write(tmp.join("c"), b"3").unwrap();
        let (created, changed, removed) = snapshot_diff(&before, &snapshot(tmp.path()));
        assert_eq!((created, changed, removed), (vec!["c".into()], vec!["a".into()], vec!["b".into()]));
    }
}

mod stores;

// ---------------------------------------------------------------------------------------------
// XMP comparison
// ---------------------------------------------------------------------------------------------

/// Short prefixes for namespaces seen in real sidecars, so flattened paths stay readable
/// whatever prefix the writer chose (Apple's ImageIO writes `ns1:` for `aaphoto:`).
fn ns_prefix(uri: &str) -> Option<&'static str> {
    Some(match uri {
        "http://ns.adobe.com/camera-raw-settings/1.0/" => "crs",
        "http://ns.adobe.com/xap/1.0/" => "xmp",
        "http://purl.org/dc/elements/1.1/" => "dc",
        "http://ns.adobe.com/exif/1.0/" => "exif",
        "http://ns.adobe.com/tiff/1.0/" => "tiff",
        "http://ns.adobe.com/photoshop/1.0/" => "photoshop",
        "http://cipa.jp/exif/1.0/" => "exifEX",
        "http://ns.adobe.com/exif/1.0/aux/" => "aux",
        "http://ns.adobe.com/camera-raw-defaults/1.0/" => "crd",
        "http://ns.adobe.com/xap/1.0/mm/" => "xmpMM",
        "http://ns.adobe.com/lightroom/1.0/" => "lr",
        "http://darktable.sf.net/" => "darktable",
        "http://ns.adobe.com/xap/1.0/rights/" => "xmpRights",
        "http://ns.useplus.org/ldf/xmp/1.0/" => "plus",
        "https://aagedal.me/ns/photo-agent/1.0/" => "apa",
        "http://ns.adobe.com/xap/1.0/sType/ResourceEvent#" => "stEvt",
        "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/" => "Iptc4xmpCore",
        "http://iptc.org/std/Iptc4xmpExt/2008-02-29/" => "Iptc4xmpExt",
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#" => "rdf",
        "http://www.w3.org/XML/1998/namespace" => "xml",
        "adobe:ns:meta/" => "x",
        "http://aagedal.me/ns/photo/1.0/" => "aaphoto",
        _ => return None,
    })
}

fn qualified(ns: &quick_xml::name::ResolveResult<'_>, local: &[u8]) -> String {
    use quick_xml::name::ResolveResult;
    let local = String::from_utf8_lossy(local);
    match ns {
        ResolveResult::Bound(ns) => {
            let uri = String::from_utf8_lossy(ns.as_ref()).into_owned();
            match ns_prefix(&uri) {
                Some(p) => format!("{p}:{local}"),
                None if uri.contains("aagedal") => format!("aaphoto:{local}"),
                None => format!("{{{uri}}}{local}"),
            }
        }
        _ => local.into_owned(),
    }
}

#[derive(Debug)]
enum XmpFrame {
    Root,
    Description(String),
    Container { path: String, next: usize, alt: bool },
    Item { path: String, text: String, children: bool },
}

impl XmpFrame {
    fn path(&self) -> &str {
        match self {
            XmpFrame::Root => "",
            XmpFrame::Description(p) | XmpFrame::Container { path: p, .. } => p,
            XmpFrame::Item { path, .. } => path,
        }
    }
}

/// Flattens an XMP packet into `property path → value`, keyed by namespace rather than
/// prefix, with attribute and element forms equal. Array items are `[index]` (`[lang]` in
/// language alternatives); struct fields are `/field`.
pub(crate) fn flatten_xmp(xml: &str) -> BTreeMap<String, String> {
    use quick_xml::NsReader;
    use quick_xml::events::Event;
    let mut out = BTreeMap::new();
    let mut reader = NsReader::from_str(xml);
    let mut stack: Vec<XmpFrame> = Vec::new();
    loop {
        let (ns, event) = match reader.read_resolved_event() {
            Ok(pair) => pair,
            Err(_) => break,
        };
        let (start, empty) = match &event {
            Event::Start(e) => (Some(e.clone()), false),
            Event::Empty(e) => (Some(e.clone()), true),
            _ => (None, false),
        };
        if let Some(e) = start {
            let name = qualified(&ns, e.local_name().as_ref());
            let parent_path = stack.last().map(|f| f.path().to_string()).unwrap_or_default();
            if let Some(XmpFrame::Item { children, .. }) = stack.last_mut() {
                *children = true;
            }
            let mut attrs = Vec::new();
            let mut lang = None;
            for attr in e.attributes().flatten() {
                let (ans, alocal) = reader.resolver().resolve_attribute(attr.key);
                let key = qualified(&ans, alocal.as_ref());
                let raw = attr.key.as_ref();
                if raw.starts_with(b"xmlns") {
                    continue;
                }
                let value = attr
                    .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .map(|v| v.into_owned())
                    .unwrap_or_default();
                match key.as_str() {
                    "rdf:about" | "rdf:parseType" => {}
                    "xml:lang" => lang = Some(value),
                    _ => attrs.push((key, value)),
                }
            }
            let frame = match name.as_str() {
                "x:xmpmeta" | "rdf:RDF" => XmpFrame::Root,
                "rdf:Description" => XmpFrame::Description(parent_path.clone()),
                "rdf:Seq" | "rdf:Bag" | "rdf:Alt" => XmpFrame::Container {
                    path: parent_path.clone(),
                    next: 0,
                    alt: name == "rdf:Alt",
                },
                "rdf:li" => {
                    let path = match stack.last_mut() {
                        Some(XmpFrame::Container { path, next, alt }) => {
                            let key = match (&lang, *alt) {
                                (Some(l), true) => l.clone(),
                                _ => next.to_string(),
                            };
                            *next += 1;
                            format!("{path}[{key}]")
                        }
                        _ => format!("{parent_path}[?]"),
                    };
                    XmpFrame::Item { path, text: String::new(), children: false }
                }
                _ => XmpFrame::Item {
                    path: format!("{parent_path}/{name}"),
                    text: String::new(),
                    children: false,
                },
            };
            let own = frame.path().to_string();
            for (key, value) in attrs {
                if key == "rdf:resource" {
                    out.insert(own.clone(), value);
                } else {
                    out.insert(format!("{own}/{key}"), value);
                }
            }
            if empty {
                if let XmpFrame::Item { path, children: false, .. } = &frame
                    && !out.keys().any(|k| k.starts_with(&format!("{path}/")))
                {
                    out.entry(path.clone()).or_default();
                }
            } else {
                stack.push(frame);
            }
            continue;
        }
        match event {
            Event::Text(t) => {
                if let Some(XmpFrame::Item { text, .. }) = stack.last_mut() {
                    text.push_str(&t.xml10_content().unwrap_or_default());
                }
            }
            Event::CData(t) => {
                if let Some(XmpFrame::Item { text, .. }) = stack.last_mut() {
                    text.push_str(&String::from_utf8_lossy(t.as_ref()));
                }
            }
            Event::GeneralRef(r) => {
                if let Some(XmpFrame::Item { text, .. }) = stack.last_mut() {
                    if let Ok(Some(ch)) = r.resolve_char_ref() {
                        text.push(ch);
                    } else {
                        let name = r.decode().unwrap_or_default();
                        text.push_str(match name.as_ref() {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            _ => "",
                        });
                    }
                }
            }
            Event::End(_) => {
                if let Some(XmpFrame::Item { path, text, children }) = stack.pop()
                    && !children
                    && !out.keys().any(|k| k.starts_with(&format!("{path}/")))
                {
                    out.insert(path, text.trim().to_string());
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

/// True when two XMP values mean the same: numbers by value (`+0.50` = `0.5`), booleans
/// case-insensitively.
pub(crate) fn xmp_values_equal(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(x), Ok(y)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        return (x - y).abs() <= 1e-9 * x.abs().max(1.0);
    }
    let bools = |s: &str| match s.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };
    matches!((bools(a), bools(b)), (Some(x), Some(y)) if x == y)
}

/// Collapses array indices (`[3]` → `[]`) so paths group across files.
pub(crate) fn generic_xmp_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut in_index = false;
    for c in path.chars() {
        match c {
            '[' => {
                in_index = true;
                out.push('[');
            }
            ']' => {
                in_index = false;
                out.push(']');
            }
            _ if in_index => {}
            _ => out.push(c),
        }
    }
    out
}

/// `(missing, added, changed)` paths between two flattened packets.
pub(crate) fn xmp_diff(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let missing = before.keys().filter(|k| !after.contains_key(*k)).cloned().collect();
    let added = after.keys().filter(|k| !before.contains_key(*k)).cloned().collect();
    let changed = before
        .iter()
        .filter(|(k, v)| after.get(*k).is_some_and(|w| !xmp_values_equal(v, w)))
        .map(|(k, v)| {
            if show_values() {
                format!("{k} {v:?} -> {:?}", after[k])
            } else {
                k.clone()
            }
        })
        .collect();
    (missing, added, changed)
}

#[cfg(test)]
mod xmp_tests {
    use super::*;

    #[test]
    fn flattened_xmp_ignores_prefixes_and_attribute_forms() {
        let a = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+0.50">
              <crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurvePV2012>
              <crs:MaskGroupBasedCorrections><rdf:Seq><rdf:li><rdf:Description crs:What="Correction" crs:CorrectionAmount="1"/></rdf:li></rdf:Seq></crs:MaskGroupBasedCorrections>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let b = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:c="http://ns.adobe.com/camera-raw-settings/1.0/"><c:Exposure2012>0.5</c:Exposure2012>
              <c:ToneCurvePV2012><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></c:ToneCurvePV2012>
              <c:MaskGroupBasedCorrections><rdf:Seq><rdf:li rdf:parseType="Resource"><c:What>Correction</c:What><c:CorrectionAmount>1.000</c:CorrectionAmount></rdf:li></rdf:Seq></c:MaskGroupBasedCorrections>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let (fa, fb) = (flatten_xmp(a), flatten_xmp(b));
        assert_eq!(fa.get("/crs:ToneCurvePV2012[1]").map(String::as_str), Some("255, 255"));
        assert!(fa.contains_key("/crs:MaskGroupBasedCorrections[0]/crs:What"), "{fa:?}");
        let (m, ad, c) = xmp_diff(&fa, &fb);
        assert!(m.is_empty() && ad.is_empty() && c.is_empty(), "{m:?} {ad:?} {c:?}\n{fa:?}\n{fb:?}");
    }
}
