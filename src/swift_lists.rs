//! SwiftUI's managed keyword list files, read and written in SwiftUI's formats so both apps
//! work on the same lists (`KeywordListsStore`, `StructuredKeywordService`,
//! `StructuredKeywordLibrary` at SwiftUI 8fce56c6).
//!
//! Layout under the Lists root (`app_paths::SharedLibrary::Lists.dir()`):
//! - `structured/personShown.txt`: Person Names, tab-indented text.
//! - `structured/keywords.txt`: "My Keywords", tab-indented text.
//! - `structured/library.json`: custom keyword lists and which lists are active.
//!
//! The text format is parsed and serialized exactly as SwiftUI's `StructuredKeywordParser` and
//! `StructuredKeywordSerializer` do, so a file SwiftUI wrote round-trips byte for byte. (The
//! older, more lenient `structured_import::parse_structured_keywords_text` stays for importing
//! Photo Mechanic files.)

use crate::list_store::ListFileRead;
use crate::structured_import::{StructuredKeywordList, StructuredKeywordNode};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub const PERSON_SHOWN_REL_PATH: &str = "structured/personShown.txt";
pub const KEYWORDS_REL_PATH: &str = "structured/keywords.txt";
pub const LIBRARY_REL_PATH: &str = "structured/library.json";
/// The approved keywords list (`KeywordListsStore.Key.approved(.keywords)`).
pub const APPROVED_KEYWORDS_REL_PATH: &str = "approved/keywords.txt";

/// `StructuredKeywordLibraryDocument.legacyID`: "My Keywords", stored in `keywords.txt`.
pub const MY_KEYWORDS_LIST_ID: &str = "legacy-keywords";
/// `StructuredKeywordLibraryDocument.iptcID`.
pub const IPTC_MEDIA_TOPICS_LIST_ID: &str = "iptc-media-topics";
pub const MY_KEYWORDS_LIST_NAME: &str = "My Keywords";

/// SwiftUI's `StructuredKeywordParser.maximumDepth`.
const MAXIMUM_DEPTH: usize = 64;
/// `StructuredKeywordParser.escapableLeadingCharacters`.
const ESCAPABLE_LEADING: [char; 5] = ['#', '{', '[', '@', '\\'];

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// The hidden placeholder iCloud Drive leaves when it evicts `path`: `.<name>.icloud`.
pub fn icloud_placeholder_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.icloud"))
}

/// Read error for a list file iCloud Drive has evicted from this Mac.
pub const EVICTED_MESSAGE: &str =
    "The file is in iCloud Drive but hasn't been downloaded to this Mac yet.";

/// Reads a managed list file. An evicted iCloud placeholder counts as an unreadable file,
/// never as a missing one, so it can't be replaced by an empty list.
pub fn read_managed_list_file(path: &Path) -> ListFileRead {
    match crate::list_store::read_list_file(path) {
        ListFileRead::Missing if icloud_placeholder_path(path).exists() => {
            ListFileRead::Unreadable(EVICTED_MESSAGE.to_string())
        }
        other => other,
    }
}

/// True when the file or its iCloud placeholder exists (SwiftUI `CloudCoordinatedIO.itemExists`).
pub fn managed_item_exists(path: &Path) -> bool {
    path.exists() || icloud_placeholder_path(path).exists()
}

/// Asks iCloud Drive to download an evicted list file. Harmless when it isn't evicted.
pub fn request_icloud_download(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        if icloud_placeholder_path(path).exists() {
            let child = std::process::Command::new("/usr/bin/brctl")
                .arg("download")
                .arg(path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(mut child) = child {
                // Reap it off the UI thread so repeated requests don't leave zombies.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

/// Managed lists are UTF-8 (`KeywordListsStore.decodeManagedText`). Lossy decoding would turn
/// damaged bytes into an accepted baseline and overwrite the only recoverable copy.
pub fn decode_managed_text(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| "The file isn't valid UTF-8 text.".to_string())
}

// ---------------------------------------------------------------------------
// Tab-indented text (StructuredKeywordParser / StructuredKeywordSerializer)
// ---------------------------------------------------------------------------

/// Swift `CharacterSet.whitespacesAndNewlines` approximated with Unicode `White_Space`.
fn trim_ws(s: &str) -> &str {
    s.trim_matches(char::is_whitespace)
}

fn split_indent(line: &str) -> (usize, &str) {
    let mut depth = 0usize;
    let mut pending_spaces = 0usize;
    for (idx, ch) in line.char_indices() {
        if ch == '\t' {
            depth += 1;
            pending_spaces = 0;
        } else if ch == ' ' {
            pending_spaces += 1;
            if pending_spaces == 4 {
                depth += 1;
                pending_spaces = 0;
            }
        } else {
            return (depth, &line[idx..]);
        }
    }
    (depth, "")
}

fn extract_wrapped(s: &str, open: char, close: char) -> Option<String> {
    if s.chars().count() < 2 || !s.starts_with(open) || !s.ends_with(close) {
        return None;
    }
    let inner = trim_ws(&s[open.len_utf8()..s.len() - close.len_utf8()]);
    (!inner.is_empty()).then(|| inner.to_string())
}

fn extract_prefixed(s: &str, prefix: char) -> Option<String> {
    if s.chars().count() < 2 || !s.starts_with(prefix) {
        return None;
    }
    let inner = trim_ws(&s[prefix.len_utf8()..]);
    (!inner.is_empty()).then(|| inner.to_string())
}

/// Swift `String.enumerateLines`: splits on `\n`, `\r\n`, `\r` and the Unicode line and
/// paragraph separators.
fn swift_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        let is_break = matches!(
            ch,
            '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
        );
        if is_break {
            lines.push(&text[start..idx]);
            let mut end = idx + ch.len_utf8();
            if ch == '\r'
                && let Some(&(next_idx, '\n')) = chars.peek()
            {
                chars.next();
                end = next_idx + 1;
            }
            start = end;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Parses tab-indented text exactly as SwiftUI's `StructuredKeywordParser.parseString`.
pub fn parse_swift_structured_text(raw: &str) -> Vec<StructuredKeywordNode> {
    let cleaned = raw.replace('\u{feff}', "").replace('\u{00a0}', " ");
    // `stack[i]` holds the index path of the most recent node at file depth `i - 1`;
    // `stack[0]` is the synthetic root (an empty path).
    let mut roots: Vec<StructuredKeywordNode> = Vec::new();
    let mut stack: Vec<Vec<usize>> = vec![Vec::new()];

    fn node_mut<'a>(
        roots: &'a mut [StructuredKeywordNode],
        path: &[usize],
    ) -> Option<&'a mut StructuredKeywordNode> {
        let (&first, rest) = path.split_first()?;
        let mut cur = roots.get_mut(first)?;
        for &i in rest {
            cur = cur.children.get_mut(i)?;
        }
        Some(cur)
    }

    fn push_child(
        roots: &mut Vec<StructuredKeywordNode>,
        stack: &mut Vec<Vec<usize>>,
        node: StructuredKeywordNode,
    ) {
        let parent = stack.last().cloned().unwrap_or_default();
        let path = if parent.is_empty() {
            roots.push(node);
            vec![roots.len() - 1]
        } else if let Some(p) = node_mut(roots, &parent) {
            p.children.push(node);
            let mut path = parent.clone();
            path.push(p.children.len() - 1);
            path
        } else {
            return;
        };
        stack.push(path);
    }

    for line in swift_lines(&cleaned) {
        let (indent, payload) = split_indent(line);
        let depth = indent.min(MAXIMUM_DEPTH);
        let trimmed = trim_ws(payload);
        if trimmed.is_empty() {
            continue;
        }

        // `\#MeToo` (also `\{`, `\[`, `\@`, `\\`): a keyword whose name starts with a marker.
        let mut chars = trimmed.chars();
        if trimmed.chars().count() >= 2
            && chars.next() == Some('\\')
            && chars.next().is_some_and(|c| ESCAPABLE_LEADING.contains(&c))
        {
            stack.truncate(depth + 1);
            push_child(
                &mut roots,
                &mut stack,
                StructuredKeywordNode {
                    name: trimmed['\\'.len_utf8()..].to_string(),
                    ..Default::default()
                },
            );
            continue;
        }

        // `{synonym}`, `#related` and `@title` at depth D belong to the owner at stack[D].
        if let Some(synonym) = extract_wrapped(trimmed, '{', '}') {
            if depth >= 1
                && depth < stack.len()
                && let Some(owner) = node_mut(&mut roots, &stack[depth])
            {
                owner.synonyms.push(synonym);
            }
            continue;
        }
        if let Some(related) = extract_prefixed(trimmed, '#') {
            if depth >= 1
                && depth < stack.len()
                && let Some(owner) = node_mut(&mut roots, &stack[depth])
            {
                owner.related_keywords.push(related);
            }
            continue;
        }
        if let Some(title) = extract_prefixed(trimmed, '@') {
            if depth >= 1
                && depth < stack.len()
                && let Some(owner) = node_mut(&mut roots, &stack[depth])
            {
                owner.title = Some(title);
            }
            continue;
        }

        // Malformed files may skip indent levels: attach to the deepest known parent.
        stack.truncate(depth + 1);
        let node = match extract_wrapped(trimmed, '[', ']') {
            Some(name) => StructuredKeywordNode {
                name,
                non_exportable: true,
                ..Default::default()
            },
            None => StructuredKeywordNode {
                name: trimmed.to_string(),
                ..Default::default()
            },
        };
        push_child(&mut roots, &mut stack, node);
    }
    roots
}

/// `StructuredKeywordSerializer.sanitizedSingleLine`.
fn sanitized_single_line(value: &str) -> String {
    swift_lines(value)
        .into_iter()
        .map(|part| part.trim_matches(|c: char| c.is_whitespace() && !is_line_break(c)))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// `StructuredKeyword.sanitizedTitle`.
fn sanitized_title(raw: Option<&str>) -> Option<String> {
    let line = sanitized_single_line(raw?);
    (!line.is_empty()).then_some(line)
}

/// Serializes a tree exactly as SwiftUI's `StructuredKeywordSerializer.serialize`: `\n`-joined
/// lines with a trailing newline, or an empty string for an empty tree.
pub fn serialize_swift_structured(roots: &[StructuredKeywordNode]) -> String {
    fn emit(node: &StructuredKeywordNode, depth: usize, lines: &mut Vec<String>) {
        let name = sanitized_single_line(&node.name);
        if name.is_empty() {
            // Never emit a bare `[]` or a blank line; lift the children instead.
            for child in &node.children {
                emit(child, depth, lines);
            }
            return;
        }
        let indent = "\t".repeat(depth);
        let header = if node.non_exportable {
            format!("[{name}]")
        } else if name.starts_with(ESCAPABLE_LEADING) {
            format!("\\{name}")
        } else {
            name
        };
        lines.push(format!("{indent}{header}"));
        let child_indent = "\t".repeat(depth + 1);
        if !node.non_exportable
            && let Some(title) = sanitized_title(node.title.as_deref())
        {
            lines.push(format!("{child_indent}@{title}"));
        }
        for synonym in &node.synonyms {
            let clean = sanitized_single_line(synonym);
            if !clean.is_empty() {
                lines.push(format!("{child_indent}{{{clean}}}"));
            }
        }
        for related in &node.related_keywords {
            let clean = sanitized_single_line(related);
            if !clean.is_empty() {
                lines.push(format!("{child_indent}#{clean}"));
            }
        }
        for child in &node.children {
            emit(child, depth + 1, lines);
        }
    }
    let mut lines = Vec::new();
    for root in roots {
        emit(root, 0, &mut lines);
    }
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n") + "\n"
    }
}

// ---------------------------------------------------------------------------
// structured/library.json (StructuredKeywordLibraryDocument)
// ---------------------------------------------------------------------------

/// One custom keyword list in `library.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryList {
    pub id: String,
    pub name: String,
    pub text: String,
}

/// `structured/library.json`, kept as raw JSON so fields this app doesn't know survive a
/// rewrite.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryDocument {
    raw: Map<String, Value>,
}

impl Default for LibraryDocument {
    /// SwiftUI's defaults: schema 1, multiple selection, IPTC Media Topics and My Keywords active.
    fn default() -> Self {
        let mut raw = Map::new();
        raw.insert("schemaVersion".into(), Value::from(1));
        raw.insert("mode".into(), Value::from("multiple"));
        raw.insert(
            "activeIDs".into(),
            Value::from(vec![IPTC_MEDIA_TOPICS_LIST_ID, MY_KEYWORDS_LIST_ID]),
        );
        raw.insert("lists".into(), Value::Array(Vec::new()));
        Self { raw }
    }
}

/// Swift `UUID(uuidString:)`: 8-4-4-4-12 hex digits.
pub fn is_uuid_string(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, len)| g.len() == len && g.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A random version-4 UUID string in Swift's `uuidString` form (uppercase).
pub fn new_uuid_string() -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut words = [0u64; 2];
    for word in &mut words {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        *word = hasher.finish();
    }
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&words[0].to_be_bytes());
    bytes[8..].copy_from_slice(&words[1].to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

impl LibraryDocument {
    /// Decodes and validates like `StructuredKeywordLibraryDocument.decode`.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let text = decode_managed_text(bytes)?;
        let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let Value::Object(mut raw) = value else {
            return Err(Self::invalid());
        };
        // Missing keys take SwiftUI's defaults (Codable synthesized defaults).
        for (key, default) in Self::default().raw {
            raw.entry(key).or_insert(default);
        }
        let doc = Self { raw };
        doc.validate()?;
        Ok(doc)
    }

    fn invalid() -> String {
        "The structured keyword library has an unsupported format or invalid list data.".to_string()
    }

    fn validate(&self) -> Result<(), String> {
        let schema_ok = self.raw.get("schemaVersion").and_then(Value::as_i64) == Some(1);
        let mode_ok = matches!(self.mode().as_str(), "single" | "multiple");
        let lists = self.lists_checked().ok_or_else(Self::invalid)?;
        let active = self.active_ids_checked().ok_or_else(Self::invalid)?;
        let ids: Vec<&str> = lists.iter().map(|l| l.id.as_str()).collect();
        let mut unique_ids = ids.clone();
        unique_ids.sort_unstable();
        unique_ids.dedup();
        let mut unique_active = active.clone();
        unique_active.sort_unstable();
        unique_active.dedup();
        let known = |id: &str| {
            ids.contains(&id) || id == IPTC_MEDIA_TOPICS_LIST_ID || id == MY_KEYWORDS_LIST_ID
        };
        let language_ok = match self.raw.get("languageOverride") {
            None | Some(Value::Null) | Some(Value::String(_)) => true,
            Some(_) => false,
        };
        let valid = schema_ok
            && mode_ok
            && language_ok
            && unique_ids.len() == ids.len()
            && !ids.contains(&IPTC_MEDIA_TOPICS_LIST_ID)
            && !ids.contains(&MY_KEYWORDS_LIST_ID)
            && lists
                .iter()
                .all(|l| is_uuid_string(&l.id) && !l.name.trim().is_empty())
            && unique_active.len() == active.len()
            && active.iter().all(|id| known(id))
            && (self.mode() != "single" || active.len() <= 1);
        if valid { Ok(()) } else { Err(Self::invalid()) }
    }

    pub fn mode(&self) -> String {
        self.raw
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("multiple")
            .to_string()
    }

    fn lists_checked(&self) -> Option<Vec<LibraryList>> {
        let Value::Array(items) = self.raw.get("lists")? else {
            return None;
        };
        items
            .iter()
            .map(|item| {
                let obj = item.as_object()?;
                Some(LibraryList {
                    id: obj.get("id")?.as_str()?.to_string(),
                    name: obj.get("name")?.as_str()?.to_string(),
                    text: obj.get("text")?.as_str()?.to_string(),
                })
            })
            .collect()
    }

    fn active_ids_checked(&self) -> Option<Vec<String>> {
        let Value::Array(items) = self.raw.get("activeIDs")? else {
            return None;
        };
        items
            .iter()
            .map(|v| v.as_str().map(str::to_string))
            .collect()
    }

    pub fn lists(&self) -> Vec<LibraryList> {
        self.lists_checked().unwrap_or_default()
    }

    pub fn active_ids(&self) -> Vec<String> {
        self.active_ids_checked().unwrap_or_default()
    }

    /// Replaces the custom lists and the active flags of every list this app shows. The IPTC
    /// Media Topics flag, the selection mode, the language and unknown keys are kept; list
    /// objects keep their unknown keys too.
    pub fn with_lists(&self, lists: &[LibraryList], active: &[(String, bool)]) -> Self {
        let mut raw = self.raw.clone();
        let previous: Vec<Map<String, Value>> = match raw.get("lists") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|v| v.as_object().cloned())
                .collect(),
            _ => Vec::new(),
        };
        let new_lists: Vec<Value> = lists
            .iter()
            .map(|list| {
                let mut obj = previous
                    .iter()
                    .find(|o| o.get("id").and_then(Value::as_str) == Some(list.id.as_str()))
                    .cloned()
                    .unwrap_or_default();
                obj.insert("id".into(), Value::from(list.id.clone()));
                obj.insert("name".into(), Value::from(list.name.clone()));
                obj.insert("text".into(), Value::from(list.text.clone()));
                Value::Object(obj)
            })
            .collect();
        raw.insert("lists".into(), Value::Array(new_lists));

        // Keep the existing order of active IDs, drop deactivated or deleted ones, and append
        // newly activated ones (SwiftUI `setActive` appends).
        let known: Vec<&str> = lists
            .iter()
            .map(|l| l.id.as_str())
            .chain([IPTC_MEDIA_TOPICS_LIST_ID, MY_KEYWORDS_LIST_ID])
            .collect();
        let wanted =
            |id: &str| -> Option<bool> { active.iter().find(|(a, _)| a == id).map(|(_, on)| *on) };
        let mut ids: Vec<String> = self
            .active_ids()
            .into_iter()
            .filter(|id| known.contains(&id.as_str()) && wanted(id) != Some(false))
            .collect();
        for (id, on) in active {
            if *on && !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        if self.mode() == "single" && ids.len() > 1 {
            // Single selection keeps the most recently activated list.
            let last = ids.pop().unwrap_or_default();
            ids = vec![last];
        }
        raw.insert(
            "activeIDs".into(),
            Value::Array(ids.into_iter().map(Value::from).collect()),
        );
        Self { raw }
    }

    /// Encodes like Swift's `JSONEncoder` with `[.prettyPrinted, .sortedKeys]`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        write_apple_json(&Value::Object(self.raw.clone()), 0, &mut out);
        out.into_bytes()
    }
}

/// Foundation's pretty-printed JSON: two-space indent, `" : "` separators, sorted keys,
/// escaped `/`, empty containers as `[\n\n]` / `{\n\n}`, no trailing newline.
fn write_apple_json(value: &Value, indent: usize, out: &mut String) {
    let pad = |n: usize| "  ".repeat(n);
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_apple_json_string(s, out),
        Value::Array(items) => {
            out.push_str("[\n");
            if items.is_empty() {
                out.push('\n');
            }
            for (i, item) in items.iter().enumerate() {
                out.push_str(&pad(indent + 1));
                write_apple_json(item, indent + 1, out);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&pad(indent));
            out.push(']');
        }
        Value::Object(map) => {
            out.push_str("{\n");
            if map.is_empty() {
                out.push('\n');
            }
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (i, key) in keys.iter().enumerate() {
                out.push_str(&pad(indent + 1));
                write_apple_json_string(key, out);
                out.push_str(" : ");
                write_apple_json(&map[*key], indent + 1, out);
                if i + 1 < keys.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&pad(indent));
            out.push('}');
        }
    }
}

fn write_apple_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

// ---------------------------------------------------------------------------
// Mapping SwiftUI's keyword files to the Rust keyword lists
// ---------------------------------------------------------------------------

/// The Rust keyword lists for SwiftUI's `keywords.txt` (My Keywords, always first) and the
/// custom lists in `library.json`. `enabled` mirrors the library's active IDs.
pub fn keyword_lists_from_swift(
    keywords_text: &str,
    library: &LibraryDocument,
) -> Vec<StructuredKeywordList> {
    let active = library.active_ids();
    let mut out = vec![StructuredKeywordList {
        id: MY_KEYWORDS_LIST_ID.to_string(),
        name: MY_KEYWORDS_LIST_NAME.to_string(),
        enabled: active.iter().any(|id| id == MY_KEYWORDS_LIST_ID),
        source_format: "my-keywords".to_string(),
        nodes: parse_swift_structured_text(keywords_text),
    }];
    for list in library.lists() {
        out.push(StructuredKeywordList {
            enabled: active.contains(&list.id),
            id: list.id,
            name: list.name,
            source_format: "custom".to_string(),
            nodes: parse_swift_structured_text(&list.text),
        });
    }
    out
}

/// Older Rust lists (legacy JSON, backups) have no My Keywords list: the first list is the one
/// the editor added to, so it becomes SwiftUI's My Keywords (`keywords.txt`).
pub fn adopt_legacy_rust_keyword_lists(lists: &mut [StructuredKeywordList]) {
    if !lists.iter().any(|l| l.id == MY_KEYWORDS_LIST_ID)
        && let Some(first) = lists.first_mut()
    {
        first.id = MY_KEYWORDS_LIST_ID.to_string();
    }
}

/// Makes the Rust lists storable in SwiftUI's files: My Keywords exists exactly once and comes
/// first, every other list has a UUID id and a non-empty name.
pub fn normalize_keyword_lists_for_swift(lists: &mut Vec<StructuredKeywordList>) {
    let my_idx = lists.iter().position(|l| l.id == MY_KEYWORDS_LIST_ID);
    match my_idx {
        Some(0) => {}
        Some(idx) => {
            let my = lists.remove(idx);
            lists.insert(0, my);
        }
        None => lists.insert(
            0,
            StructuredKeywordList {
                id: MY_KEYWORDS_LIST_ID.to_string(),
                name: MY_KEYWORDS_LIST_NAME.to_string(),
                enabled: true,
                source_format: "my-keywords".to_string(),
                nodes: Vec::new(),
            },
        ),
    }
    lists[0].name = MY_KEYWORDS_LIST_NAME.to_string();
    let mut seen: Vec<String> = Vec::new();
    for list in lists.iter_mut().skip(1) {
        if !is_uuid_string(&list.id)
            || seen.contains(&list.id)
            || list.id == IPTC_MEDIA_TOPICS_LIST_ID
            || list.id == MY_KEYWORDS_LIST_ID
        {
            list.id = new_uuid_string();
        }
        if list.name.trim().is_empty() {
            list.name = "Keywords".to_string();
        }
        seen.push(list.id.clone());
    }
}

/// `keywords.txt` text and the updated `library.json` for normalized Rust lists.
pub fn keyword_lists_to_swift(
    lists: &[StructuredKeywordList],
    base_library: &LibraryDocument,
) -> (String, LibraryDocument) {
    let my_keywords = lists
        .iter()
        .find(|l| l.id == MY_KEYWORDS_LIST_ID)
        .map(|l| serialize_swift_structured(&l.nodes))
        .unwrap_or_default();
    let custom: Vec<LibraryList> = lists
        .iter()
        .filter(|l| l.id != MY_KEYWORDS_LIST_ID)
        .map(|l| LibraryList {
            id: l.id.clone(),
            name: l.name.trim().to_string(),
            text: serialize_swift_structured(&l.nodes),
        })
        .collect();
    let active: Vec<(String, bool)> = lists.iter().map(|l| (l.id.clone(), l.enabled)).collect();
    (my_keywords, base_library.with_lists(&custom, &active))
}

// ---------------------------------------------------------------------------
// One-time migration of the legacy Rust JSON lists
// ---------------------------------------------------------------------------

/// Legacy Rust Person Names file in the legacy Rust config folder (`app_paths::rust_state_dir()`).
pub const LEGACY_PERSON_NAMES_JSON: &str = "structured_person_shown.json";
/// Legacy Rust keyword lists file in the legacy Rust config folder (`app_paths::rust_state_dir()`).
pub const LEGACY_KEYWORD_LISTS_JSON: &str = "structured_keywords.json";

/// What `migrate_legacy_rust_lists` did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LegacyListMigration {
    pub person_names: bool,
    pub keyword_lists: bool,
    pub errors: Vec<String>,
}

/// Moves the legacy Rust JSON lists into SwiftUI's files, once. A list migrates only when
/// none of its SwiftUI files exist (an evicted iCloud placeholder counts as existing) and the
/// user didn't clear it on purpose (`keywordLists.deliberatelyCleared`). A migrated JSON file is
/// renamed to `*.json.migrated`, so it is never imported again but stays recoverable.
pub fn migrate_legacy_rust_lists(
    root: &Path,
    legacy_dir: &Path,
    deliberately_cleared: &[String],
) -> LegacyListMigration {
    let mut report = LegacyListMigration::default();
    let cleared = |rel: &str| deliberately_cleared.iter().any(|p| p == rel);
    let retire = |legacy: &Path, report: &mut LegacyListMigration| {
        let target = legacy.with_extension("json.migrated");
        if let Err(e) = std::fs::rename(legacy, &target) {
            report
                .errors
                .push(format!("Couldn't rename {}: {e}", legacy.display()));
        }
    };

    let legacy = legacy_dir.join(LEGACY_PERSON_NAMES_JSON);
    let dest = root.join(PERSON_SHOWN_REL_PATH);
    if legacy.is_file() && !managed_item_exists(&dest) && !cleared(PERSON_SHOWN_REL_PATH) {
        match std::fs::read(&legacy)
            .map_err(|e| e.to_string())
            .and_then(|b| {
                serde_json::from_slice::<StructuredKeywordList>(&b).map_err(|e| e.to_string())
            }) {
            Ok(list) => {
                let text = serialize_swift_structured(&list.nodes);
                let written = text.is_empty()
                    || crate::list_store::write_list_file_checked(&dest, text.as_bytes(), None)
                        .is_ok();
                if written {
                    report.person_names = !text.is_empty();
                    retire(&legacy, &mut report);
                }
            }
            Err(e) => report
                .errors
                .push(format!("Couldn't migrate {}: {e}", legacy.display())),
        }
    }

    let legacy = legacy_dir.join(LEGACY_KEYWORD_LISTS_JSON);
    let keywords_dest = root.join(KEYWORDS_REL_PATH);
    let library_dest = root.join(LIBRARY_REL_PATH);
    if legacy.is_file()
        && !managed_item_exists(&keywords_dest)
        && !managed_item_exists(&library_dest)
        && !cleared(KEYWORDS_REL_PATH)
    {
        match std::fs::read(&legacy)
            .map_err(|e| e.to_string())
            .and_then(|b| {
                serde_json::from_slice::<Vec<StructuredKeywordList>>(&b).map_err(|e| e.to_string())
            }) {
            Ok(mut lists) => {
                adopt_legacy_rust_keyword_lists(&mut lists);
                let mut ok = true;
                if !lists.is_empty() {
                    normalize_keyword_lists_for_swift(&mut lists);
                    let base = LibraryDocument::default();
                    let (text, library) = keyword_lists_to_swift(&lists, &base);
                    if !text.is_empty() {
                        ok &= crate::list_store::write_list_file_checked(
                            &keywords_dest,
                            text.as_bytes(),
                            None,
                        )
                        .is_ok();
                    }
                    if ok && library != base {
                        ok &= crate::list_store::write_list_file_checked(
                            &library_dest,
                            &library.encode(),
                            None,
                        )
                        .is_ok();
                    }
                }
                if ok {
                    report.keyword_lists = !lists.is_empty();
                    retire(&legacy, &mut report);
                }
            }
            Err(e) => report
                .errors
                .push(format!("Couldn't migrate {}: {e}", legacy.display())),
        }
    }
    report
}

// ---------------------------------------------------------------------------
// Approved lists (ApprovedKeywordPolicyValues.parseString / ApprovedListParser.encodedEntries)
// ---------------------------------------------------------------------------

/// Entries of an approved list: BOM dropped, no-break spaces as spaces, one entry per line,
/// blank lines and `#` comments skipped, surrounding quotes stripped, exact repeats dropped.
pub fn parse_approved_list(raw: &str) -> Vec<String> {
    let cleaned = raw.replace('\u{FEFF}', "").replace('\u{00A0}', " ");
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for line in swift_lines(&cleaned) {
        let trimmed = trim_ws(line);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let unquoted = trim_ws(strip_surrounding_quotes(trimmed));
        if !unquoted.is_empty() && seen.insert(unquoted.to_string()) {
            out.push(unquoted.to_string());
        }
    }
    out
}

fn strip_surrounding_quotes(s: &str) -> &str {
    // Straight quotes only, like SwiftUI; a lone `"` is left alone.
    if s.chars().count() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        return &s[1..s.len() - 1];
    }
    s
}

/// `KeywordListEditorPersistenceService.normalizedEntries`: trimmed, non-empty, first spelling
/// of each exact repeat.
pub fn normalized_approved_entries(entries: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    entries
        .iter()
        .map(|e| trim_ws(e).to_string())
        .filter(|e| !e.is_empty() && seen.insert(e.clone()))
        .collect()
}

/// The text SwiftUI writes for an approved list: normalized entries, one per line, with a
/// trailing newline (empty list: empty file).
pub fn encode_approved_list(entries: &[String]) -> String {
    let ordered = normalized_approved_entries(entries);
    if ordered.is_empty() {
        String::new()
    } else {
        format!("{}\n", ordered.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "apa-swift-lists-{tag}-{}-{}",
            std::process::id(),
            new_uuid_string()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn legacy_person_names_json(names: &[&str]) -> String {
        let list = StructuredKeywordList {
            id: "structured-person-shown".to_string(),
            name: "Structured Person Shown".to_string(),
            enabled: true,
            source_format: "person-shown".to_string(),
            nodes: vec![StructuredKeywordNode {
                name: "Politikk".to_string(),
                non_exportable: true,
                children: names
                    .iter()
                    .map(|n| StructuredKeywordNode {
                        name: n.to_string(),
                        title: Some("Statsråd".to_string()),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
        };
        serde_json::to_string_pretty(&list).unwrap()
    }

    #[test]
    fn legacy_rust_person_names_migrate_once_into_swift_text() {
        let root = temp_dir("mig-root");
        let legacy = temp_dir("mig-legacy");
        std::fs::write(
            legacy.join(LEGACY_PERSON_NAMES_JSON),
            legacy_person_names_json(&["Kari Nordmann"]),
        )
        .unwrap();
        let report = migrate_legacy_rust_lists(&root, &legacy, &[]);
        assert!(report.person_names, "{report:?}");
        assert_eq!(
            std::fs::read_to_string(root.join(PERSON_SHOWN_REL_PATH)).unwrap(),
            "[Politikk]\n\tKari Nordmann\n\t\t@Statsråd\n"
        );
        assert!(!legacy.join(LEGACY_PERSON_NAMES_JSON).exists());
        assert!(
            legacy
                .join("structured_person_shown.json.migrated")
                .exists()
        );
        // Never again, even after the SwiftUI file is deleted (cleared).
        std::fs::remove_file(root.join(PERSON_SHOWN_REL_PATH)).unwrap();
        let again = migrate_legacy_rust_lists(&root, &legacy, &[]);
        assert!(!again.person_names);
        assert!(!root.join(PERSON_SHOWN_REL_PATH).exists());
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(legacy);
    }

    #[test]
    fn swift_files_win_over_legacy_rust_lists() {
        let root = temp_dir("mig-wins-root");
        let legacy = temp_dir("mig-wins-legacy");
        std::fs::create_dir_all(root.join("structured")).unwrap();
        std::fs::write(root.join(PERSON_SHOWN_REL_PATH), "Swift Person\n").unwrap();
        std::fs::write(
            legacy.join(LEGACY_PERSON_NAMES_JSON),
            legacy_person_names_json(&["Rust Person"]),
        )
        .unwrap();
        // An evicted My Keywords file also counts as existing.
        std::fs::write(icloud_placeholder_path(&root.join(KEYWORDS_REL_PATH)), b"").unwrap();
        std::fs::write(legacy.join(LEGACY_KEYWORD_LISTS_JSON), "[]").unwrap();
        let report = migrate_legacy_rust_lists(&root, &legacy, &[]);
        assert_eq!(report, LegacyListMigration::default());
        assert_eq!(
            std::fs::read_to_string(root.join(PERSON_SHOWN_REL_PATH)).unwrap(),
            "Swift Person\n"
        );
        assert!(legacy.join(LEGACY_PERSON_NAMES_JSON).exists());
        assert!(legacy.join(LEGACY_KEYWORD_LISTS_JSON).exists());

        // A list the user cleared on purpose in SwiftUI isn't brought back.
        std::fs::remove_file(root.join(PERSON_SHOWN_REL_PATH)).unwrap();
        let report =
            migrate_legacy_rust_lists(&root, &legacy, &[PERSON_SHOWN_REL_PATH.to_string()]);
        assert!(!report.person_names);
        assert!(!root.join(PERSON_SHOWN_REL_PATH).exists());
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(legacy);
    }

    #[test]
    fn legacy_rust_keyword_lists_become_my_keywords_and_library_lists() {
        let root = temp_dir("mig-kw-root");
        let legacy = temp_dir("mig-kw-legacy");
        let lists = vec![
            StructuredKeywordList {
                id: "editorial-default".to_string(),
                name: "Editorial Keywords".to_string(),
                enabled: true,
                source_format: "built-in".to_string(),
                nodes: parse_swift_structured_text("News\n\tPolitics\n"),
            },
            StructuredKeywordList {
                id: "custom-venues".to_string(),
                name: "Venues".to_string(),
                enabled: false,
                source_format: "custom".to_string(),
                nodes: parse_swift_structured_text("Ullevaal\n"),
            },
        ];
        std::fs::write(
            legacy.join(LEGACY_KEYWORD_LISTS_JSON),
            serde_json::to_string(&lists).unwrap(),
        )
        .unwrap();
        let report = migrate_legacy_rust_lists(&root, &legacy, &[]);
        assert!(report.keyword_lists, "{report:?}");
        assert_eq!(
            std::fs::read_to_string(root.join(KEYWORDS_REL_PATH)).unwrap(),
            "News\n\tPolitics\n"
        );
        let library =
            LibraryDocument::decode(&std::fs::read(root.join(LIBRARY_REL_PATH)).unwrap()).unwrap();
        let back = keyword_lists_from_swift("News\n\tPolitics\n", &library);
        assert_eq!(back.len(), 2);
        assert_eq!(back[1].name, "Venues");
        assert!(!back[1].enabled);
        assert!(back[0].enabled);
        assert!(legacy.join("structured_keywords.json.migrated").exists());
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(legacy);
    }

    #[test]
    fn unparseable_legacy_file_is_left_alone() {
        let root = temp_dir("mig-bad-root");
        let legacy = temp_dir("mig-bad-legacy");
        std::fs::write(legacy.join(LEGACY_PERSON_NAMES_JSON), "{not json").unwrap();
        let report = migrate_legacy_rust_lists(&root, &legacy, &[]);
        assert!(!report.person_names);
        assert_eq!(report.errors.len(), 1);
        assert!(legacy.join(LEGACY_PERSON_NAMES_JSON).exists());
        assert!(!root.join(PERSON_SHOWN_REL_PATH).exists());
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(legacy);
    }

    fn names(nodes: &[StructuredKeywordNode]) -> Vec<String> {
        nodes.iter().map(|n| n.name.clone()).collect()
    }

    #[test]
    fn swift_text_round_trips_byte_for_byte() {
        let text = "[Sport]\n\t[Fotball]\n\t\t[Viking]\n\t\t\tOle Olsen\n\t\t\t\t@Spiss\n\t\t\t\t{Ole M. Olsen}\n\t\t\t\t#fotball\n\t\t[Brann]\n[Politikk]\n\tNorway\n\t\tKari Nordmann\n\t\\#MeToo\n[Empty]\n";
        let roots = parse_swift_structured_text(text);
        assert_eq!(serialize_swift_structured(&roots), text);
        assert_eq!(names(&roots), ["Sport", "Politikk", "Empty"]);
        let ole = &roots[0].children[0].children[0].children[0];
        assert_eq!(ole.title.as_deref(), Some("Spiss"));
        assert_eq!(ole.synonyms, ["Ole M. Olsen"]);
        assert_eq!(ole.related_keywords, ["fotball"]);
        assert_eq!(roots[1].children[1].name, "#MeToo");
        assert_eq!(serialize_swift_structured(&[]), "");
    }

    #[test]
    fn parses_edge_cases_like_swiftui() {
        // An inline brace stays part of the name, and `{a} {b}` is one synonym.
        let roots = parse_swift_structured_text("Name {x}\n\t{a} {b}\n");
        assert_eq!(roots[0].name, "Name {x}");
        assert_eq!(roots[0].synonyms, ["a} {b"]);
        // `//` lines are keywords, duplicates are kept, a top-level synonym is dropped.
        let roots = parse_swift_structured_text("// note\n{orphan}\nA\n\t{s}\n\t{s}\n");
        assert_eq!(names(&roots), ["// note", "A"]);
        assert_eq!(roots[1].synonyms, ["s", "s"]);
        // `[]` is a keyword literally named "[]"; skipped levels attach to the deepest parent.
        let roots = parse_swift_structured_text("[]\nA\n\t\t\tDeep\n");
        assert_eq!(names(&roots), ["[]", "A"]);
        assert_eq!(roots[1].children[0].name, "Deep");
        // Spaces as soft indent, CRLF line endings and a BOM.
        let roots = parse_swift_structured_text("\u{feff}A\r\n    B\r\n");
        assert_eq!(roots[0].children[0].name, "B");
        // A title on a container is read but never written back.
        let roots = parse_swift_structured_text("[Cat]\n\t@Role\n");
        assert_eq!(serialize_swift_structured(&roots), "[Cat]\n");
    }

    #[test]
    fn serializer_sanitizes_names_like_swiftui() {
        let node = StructuredKeywordNode {
            name: "  Kari\n Nordmann ".to_string(),
            title: Some(" Head\ncoach ".to_string()),
            synonyms: vec!["".to_string(), "K. N.".to_string()],
            ..Default::default()
        };
        let lifted = StructuredKeywordNode {
            name: "  ".to_string(),
            children: vec![StructuredKeywordNode {
                name: "@handle".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            serialize_swift_structured(&[node, lifted]),
            "Kari Nordmann\n\t@Head coach\n\t{K. N.}\n\\@handle\n"
        );
    }

    #[test]
    fn library_document_matches_swiftui_encoding() {
        let swift = "{\n  \"activeIDs\" : [\n    \"iptc-media-topics\",\n    \"legacy-keywords\"\n  ],\n  \"languageOverride\" : \"no-NB\",\n  \"lists\" : [\n\n  ],\n  \"mode\" : \"multiple\",\n  \"schemaVersion\" : 1\n}";
        let doc = LibraryDocument::decode(swift.as_bytes()).unwrap();
        assert_eq!(String::from_utf8(doc.encode()).unwrap(), swift);
        assert_eq!(doc.active_ids(), ["iptc-media-topics", "legacy-keywords"]);

        let id = "0B5E3C2A-1111-4222-8333-444455556666";
        let lists = vec![LibraryList {
            id: id.to_string(),
            name: "Places/Venues".to_string(),
            text: "Oslo\n\t{Kristiania}\n".to_string(),
        }];
        let updated = doc.with_lists(
            &lists,
            &[
                (MY_KEYWORDS_LIST_ID.to_string(), false),
                (id.to_string(), true),
            ],
        );
        let encoded = String::from_utf8(updated.encode()).unwrap();
        assert!(encoded.contains("\"name\" : \"Places\\/Venues\""));
        assert!(encoded.contains("\"text\" : \"Oslo\\n\\t{Kristiania}\\n\""));
        assert!(encoded.contains("\"languageOverride\" : \"no-NB\""));
        let reread = LibraryDocument::decode(encoded.as_bytes()).unwrap();
        assert_eq!(reread.active_ids(), ["iptc-media-topics", id]);
        assert_eq!(reread.lists(), lists);
    }

    #[test]
    fn library_document_rejects_invalid_documents_and_keeps_unknown_keys() {
        assert!(LibraryDocument::decode(b"{\"schemaVersion\": 99}").is_err());
        assert!(
            LibraryDocument::decode(
                b"{\"lists\": [{\"id\": \"not-a-uuid\", \"name\": \"A\", \"text\": \"\"}]}"
            )
            .is_err()
        );
        assert!(LibraryDocument::decode(b"{\"activeIDs\": [\"unknown\"]}").is_err());
        assert!(LibraryDocument::decode(b"[1, 2]").is_err());
        assert!(LibraryDocument::decode(b"\xff\xfe").is_err());
        let doc = LibraryDocument::decode(b"{\"futureKey\": {\"a\": 1}}").unwrap();
        assert_eq!(doc.mode(), "multiple");
        assert!(
            String::from_utf8(doc.encode())
                .unwrap()
                .contains("\"futureKey\" : {\n    \"a\" : 1\n  }")
        );
    }

    #[test]
    fn keyword_lists_map_to_swift_files_and_back() {
        let doc = LibraryDocument::default();
        let mut lists = keyword_lists_from_swift("Oslo\n", &doc);
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].id, MY_KEYWORDS_LIST_ID);
        assert!(lists[0].enabled);
        lists.push(StructuredKeywordList {
            id: "custom-teams".to_string(),
            name: "Teams".to_string(),
            enabled: false,
            source_format: "custom".to_string(),
            nodes: parse_swift_structured_text("Brann\n"),
        });
        normalize_keyword_lists_for_swift(&mut lists);
        assert!(is_uuid_string(&lists[1].id));
        let (my_text, library) = keyword_lists_to_swift(&lists, &doc);
        assert_eq!(my_text, "Oslo\n");
        let back = keyword_lists_from_swift(&my_text, &library);
        assert_eq!(back[1].name, "Teams");
        assert!(!back[1].enabled);
        assert_eq!(back[1].nodes[0].name, "Brann");
        assert_eq!(
            library.active_ids(),
            ["iptc-media-topics", "legacy-keywords"]
        );

        // My Keywords moved or missing is put back first.
        let mut odd = vec![back[1].clone()];
        normalize_keyword_lists_for_swift(&mut odd);
        assert_eq!(odd[0].id, MY_KEYWORDS_LIST_ID);
        assert_eq!(odd.len(), 2);
    }

    #[test]
    fn evicted_icloud_file_is_unreadable_not_missing() {
        let dir = std::env::temp_dir().join(format!(
            "apa-swift-lists-icloud-{}-{}",
            std::process::id(),
            new_uuid_string()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("personShown.txt");
        assert_eq!(read_managed_list_file(&path), ListFileRead::Missing);
        std::fs::write(icloud_placeholder_path(&path), b"plist").unwrap();
        assert!(matches!(
            read_managed_list_file(&path),
            ListFileRead::Unreadable(_)
        ));
        assert!(managed_item_exists(&path));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn uuid_strings() {
        let id = new_uuid_string();
        assert!(is_uuid_string(&id), "{id}");
        assert_ne!(id, new_uuid_string());
        assert!(!is_uuid_string("legacy-keywords"));
    }

    /// Validates the parser against a real SwiftUI list: set `APA_SWIFT_LIST_SAMPLE` to a COPY
    /// of a `personShown.txt` / `keywords.txt` file. Skipped otherwise.
    #[test]
    fn real_swift_list_sample_round_trips() {
        let Some(path) = std::env::var_os("APA_SWIFT_LIST_SAMPLE") else {
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let text = decode_managed_text(&bytes).unwrap();
        let roots = parse_swift_structured_text(text);
        assert_eq!(serialize_swift_structured(&roots), text);
    }

    #[test]
    fn approved_list_parses_and_encodes_like_swiftui() {
        let raw = "\u{FEFF}# Agency list\nFotball\n\n  \"Håndball\"  \nSki\u{00A0}hopp\nFotball\r\n'Is'\n";
        assert_eq!(parse_approved_list(raw), ["Fotball", "Håndball", "Ski hopp", "Is"]);
        let entries: Vec<String> = ["  Fotball ", "", "Ski", "Fotball"].iter().map(|s| s.to_string()).collect();
        assert_eq!(encode_approved_list(&entries), "Fotball\nSki\n");
        assert_eq!(encode_approved_list(&[]), "");
    }
}
