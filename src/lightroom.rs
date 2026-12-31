use crate::edits::EditSettings;
use crate::metadata::xmp::parse_xmp;
use crate::metadata::{ColorLabel, LocationInfo, PhotoMetadata, read_metadata, write_metadata};
use crate::structured_import::{
    MetadataImportMergeMode, StructuredKeywordList, StructuredKeywordNode,
};
use anyhow::{Context, Result, anyhow};
use flate2::read::ZlibDecoder;
use rayon::prelude::*;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// Public Data Model
// ---------------------------------------------------------------------------

/// A root folder registered inside a Lightroom Classic catalog (`AgLibraryRootFolder`).
#[derive(Debug, Clone)]
pub struct LightroomRoot {
    #[allow(dead_code)]
    pub id: i64,
    #[allow(dead_code)]
    pub name: String,
    pub path: PathBuf,
    pub exists_on_disk: bool,
}

/// A keyword node from Lightroom Classic's hierarchical keyword tree (`AgLibraryKeyword`).
#[derive(Debug, Clone)]
pub struct LightroomKeywordNode {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub synonyms: Vec<String>,
    pub include_on_export: bool,
    pub include_parents: bool,
    pub include_synonyms: bool,
    pub is_person: bool,
}

/// A single photo (or virtual copy) read from a Lightroom Classic `.lrcat` database.
#[derive(Debug, Clone)]
pub struct LightroomPhoto {
    pub lr_id: i64,
    /// `Some(master_lr_id)` if this record is a Lightroom Virtual Copy.
    pub master_id: Option<i64>,
    pub copy_name: Option<String>,
    #[allow(dead_code)]
    pub root_id: i64,
    pub resolved_path: PathBuf,
    pub exists_on_disk: bool,
    #[allow(dead_code)]
    pub capture_time: Option<String>,
    pub rating: u8,
    /// `1` = Pick, `-1` = Reject, `0` = Unflagged.
    pub pick: i8,
    pub color_label: ColorLabel,
    pub metadata: PhotoMetadata,
    pub keyword_ids: Vec<i64>,
    /// Lightroom 2-letter orientation code (e.g. `"AB"`, `"BC"`, `"DA"`).
    pub orientation_code: Option<String>,
    /// Optional non-destructive develop settings parsed from `Adobe_imageDevelopSettings.text`.
    pub develop_edits: Option<EditSettings>,
}

/// Complete parsed snapshot of a Lightroom Classic `.lrcat` catalog.
#[derive(Debug, Clone)]
pub struct LightroomCatalog {
    pub catalog_path: PathBuf,
    pub catalog_name: String,
    #[allow(dead_code)]
    pub catalog_id: Option<String>,
    pub is_locked: bool,
    pub roots: Vec<LightroomRoot>,
    pub keywords: Vec<LightroomKeywordNode>,
    pub photos: Vec<LightroomPhoto>,
    pub warnings: Vec<String>,
}

/// User-configurable options for applying a Lightroom catalog import.
#[derive(Debug, Clone)]
pub struct LightroomImportOptions {
    pub merge_mode: MetadataImportMergeMode,
    /// Import Lightroom's hierarchical keyword tree into Aagedal Photo Agent's Structured Keywords.
    pub import_keywords_tree: bool,
    /// Copy Lightroom `keywordType == "person"` keywords into IPTC `Person Shown`.
    pub map_person_keywords_to_persons_shown: bool,
    /// Include exportable ancestor keywords when resolving each photo's keyword list.
    pub include_parent_keywords: bool,
    /// Include keyword synonyms when resolving each photo's keyword list.
    pub include_keyword_synonyms: bool,
    /// Import non-destructive Lightroom develop settings (and virtual copies as named versions).
    pub import_develop_edits: bool,
    /// Add existing catalog root folders to sidebar Favorites.
    pub add_roots_to_favorites: bool,
    /// If true, only write metadata/edits for photos located inside the currently open folder.
    pub scope_to_current_folder: bool,
}

impl Default for LightroomImportOptions {
    fn default() -> Self {
        Self {
            merge_mode: MetadataImportMergeMode::FillEmpty,
            import_keywords_tree: true,
            map_person_keywords_to_persons_shown: true,
            include_parent_keywords: true,
            include_keyword_synonyms: false,
            import_develop_edits: false,
            add_roots_to_favorites: true,
            scope_to_current_folder: false,
        }
    }
}

/// Dry-run preview statistics shown before the user commits a Lightroom catalog import.
#[derive(Debug, Clone, Default)]
pub struct LightroomPreviewStats {
    pub catalog_name: String,
    pub is_locked: bool,
    pub total_roots: usize,
    pub existing_roots: usize,
    #[allow(dead_code)]
    pub missing_roots: usize,
    pub total_master_photos: usize,
    pub matched_on_disk: usize,
    pub missing_on_disk: usize,
    pub virtual_copies: usize,
    pub in_current_folder: usize,
    pub rated_count: usize,
    pub picks_count: usize,
    pub rejected_count: usize,
    pub labeled_count: usize,
    pub with_iptc_text: usize,
    pub with_keywords: usize,
    pub with_people: usize,
    pub with_gps: usize,
    pub with_develop_edits: usize,
    pub keyword_tree_nodes: usize,
    pub person_keyword_nodes: usize,
    pub root_entries: Vec<(String, bool)>,
    pub warnings: Vec<String>,
}

/// Summary returned after applying a Lightroom catalog import to disk.
#[derive(Debug, Clone, Default)]
pub struct LightroomApplyReport {
    pub photos_considered: usize,
    pub photos_updated: usize,
    pub photos_skipped_unchanged: usize,
    pub photos_missing: usize,
    pub photos_failed: usize,
    pub develop_edits_applied: usize,
    pub virtual_copies_saved_as_versions: usize,
    pub keyword_nodes_imported: usize,
    pub favorites_added: usize,
    pub cancelled: bool,
    pub updated_paths: Vec<PathBuf>,
    pub errors: Vec<String>,
}

// ---------------------------------------------------------------------------
// Catalog Lock Detection & Safe Read-Only Snapshot Copy
// ---------------------------------------------------------------------------

/// Check whether Lightroom Classic currently holds a `.lock` file next to `catalog_path`.
pub fn is_catalog_locked(catalog_path: &Path) -> bool {
    sibling_with_suffix(catalog_path, ".lock").exists()
}

fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// Temporary directory guard that copies `.lrcat` (plus `-wal`/`-shm` if present) so we never
/// touch or lock Lightroom's live SQLite database.
struct CatalogTempCopy {
    dir: PathBuf,
    conn: Connection,
}

impl CatalogTempCopy {
    fn open_readonly(source: &Path) -> Result<Self> {
        if !source.is_file() {
            return Err(anyhow!(tr!("Catalog file not found: %@", source.display())));
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "apa-lrcat-import-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("create temp directory {}", dir.display()))?;

        let target = dir.join("catalog.lrcat");
        if let Err(err) = std::fs::copy(source, &target) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(err).with_context(|| format!("copy catalog {}", source.display()));
        }

        for suffix in ["-wal", "-shm"] {
            let side = sibling_with_suffix(source, suffix);
            if side.is_file() {
                let dst = dir.join(format!("catalog.lrcat{suffix}"));
                let _ = std::fs::copy(&side, &dst);
            }
        }

        let conn = Connection::open_with_flags(
            &target,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| {
            let _ = std::fs::remove_dir_all(&dir);
            anyhow!("open SQLite catalog {}: {e}", source.display())
        })?;

        Ok(Self { dir, conn })
    }
}

impl Drop for CatalogTempCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// ---------------------------------------------------------------------------
// SQLite Schema Helpers
// ---------------------------------------------------------------------------

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info(\"{table}\")");
    if let Ok(mut stmt) = conn.prepare(&sql)
        && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1))
    {
        for name in rows.flatten() {
            cols.insert(name.to_ascii_lowercase());
        }
    }
    cols
}

fn col_or_null(cols: &HashSet<String>, name: &str) -> String {
    if cols.contains(&name.to_ascii_lowercase()) {
        format!("\"{name}\"")
    } else {
        "NULL".to_string()
    }
}

fn val_f64(val: ValueRef<'_>) -> Option<f64> {
    match val {
        ValueRef::Integer(i) => Some(i as f64),
        ValueRef::Real(f) if f.is_finite() => Some(f),
        ValueRef::Text(t) => std::str::from_utf8(t).ok()?.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn val_i64(val: ValueRef<'_>) -> Option<i64> {
    match val {
        ValueRef::Integer(i) => Some(i),
        ValueRef::Real(f) if f.is_finite() => Some(f.round() as i64),
        ValueRef::Text(t) => std::str::from_utf8(t)
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .map(|f| f.round() as i64),
        _ => None,
    }
}

fn val_text(val: ValueRef<'_>) -> Option<String> {
    let raw = match val {
        ValueRef::Null => return None,
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => format_lua_number(f),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Blob(b) => decode_text_or_zlib(b)?,
    };
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn val_bool(val: ValueRef<'_>) -> bool {
    match val {
        ValueRef::Text(t) => {
            let lower = String::from_utf8_lossy(t).trim().to_ascii_lowercase();
            lower == "true" || lower.parse::<f64>().is_ok_and(|n| n != 0.0)
        }
        other => val_f64(other).is_some_and(|n| n != 0.0),
    }
}

/// Decode either plain UTF-8 bytes or a Lightroom zlib-compressed BLOB (optional 4-byte length prefix).
fn decode_text_or_zlib(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let looks_plain_text = bytes
        .iter()
        .take(24)
        .all(|&b| b == b'\t' || b == b'\n' || b == b'\r' || (0x20..=0x7e).contains(&b) || b >= 0x80);
    if looks_plain_text && std::str::from_utf8(bytes).is_ok() {
        return Some(String::from_utf8_lossy(bytes).into_owned());
    }
    let try_inflate = |slice: &[u8]| -> Option<String> {
        const MAX_LR_DECOMPRESSED_BYTES: u64 = 32 * 1024 * 1024;
        let mut decoder = ZlibDecoder::new(slice).take(MAX_LR_DECOMPRESSED_BYTES + 1);
        let mut out = String::new();
        decoder.read_to_string(&mut out).ok()?;
        if out.len() as u64 > MAX_LR_DECOMPRESSED_BYTES {
            return None;
        }
        Some(out)
    };
    // Lightroom commonly prefixes compressed XMP/develop blobs with a 4-byte big-endian size header.
    bytes
        .get(4..)
        .and_then(try_inflate)
        .or_else(|| try_inflate(bytes))
}

fn query_each(
    conn: &Connection,
    sql: &str,
    mut f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<()>,
) -> Result<()> {
    let mut stmt = conn
        .prepare(sql)
        .with_context(|| format!("prepare SQL: {sql}"))?;
    let mut rows = stmt.query([]).with_context(|| format!("query SQL: {sql}"))?;
    while let Some(row) = rows.next()? {
        f(row)?;
    }
    Ok(())
}

fn load_interned_table(conn: &Connection, table: &str) -> HashMap<i64, String> {
    let mut map = HashMap::new();
    let cols = table_columns(conn, table);
    if !cols.contains("id_local") || !cols.contains("value") {
        return map;
    }
    let sql = format!("SELECT id_local, value FROM \"{table}\"");
    let _ = query_each(conn, &sql, |row| {
        if let (Some(id), Some(val)) = (val_i64(row.get_ref(0)?), val_text(row.get_ref(1)?)) {
            map.insert(id, val);
        }
        Ok(())
    });
    map
}

// ---------------------------------------------------------------------------
// Path & Timestamp Helpers
// ---------------------------------------------------------------------------

fn resolve_root_path(absolute: &str, relative: Option<&str>, catalog_dir: Option<&Path>) -> PathBuf {
    let normalized = normalize_root_string(absolute);
    let abs_path = PathBuf::from(&normalized);
    if abs_path.exists() {
        return abs_path;
    }
    if let (Some(rel), Some(dir)) = (relative, catalog_dir) {
        let trimmed = rel.trim().trim_end_matches(['/', '\\']);
        if !trimmed.is_empty() {
            let mut candidate = dir.to_path_buf();
            for part in trimmed.split(['/', '\\']) {
                match part {
                    "" | "." => {}
                    ".." => {
                        candidate.pop();
                    }
                    other => candidate.push(other),
                }
            }
            if candidate.is_dir() {
                return candidate.canonicalize().unwrap_or(candidate);
            }
        }
    }
    abs_path
}

fn normalize_root_string(raw: &str) -> String {
    let mut out = raw.trim().to_string();
    let is_windows = (out.len() >= 2 && out.as_bytes()[1] == b':')
        || out.starts_with("\\\\")
        || out.starts_with("//");
    if is_windows {
        out = out.replace('/', "\\");
    }
    while out.len() > 1 && (out.ends_with('/') || out.ends_with('\\')) {
        if out.len() == 3 && out.as_bytes()[1] == b':' {
            break;
        }
        out.pop();
    }
    out
}

fn join_catalog_rel_path(root: &Path, folder_rel: &str, file_name: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for seg in folder_rel.split(['/', '\\']) {
        let s = seg.trim();
        if !s.is_empty() && s != "." && s != ".." {
            path.push(s);
        }
    }
    // Never let an untrusted catalog `file_name` override `root` or traverse upward via `..`
    let safe_name = file_name
        .rsplit(['/', '\\'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .unwrap_or("photo");
    path.push(safe_name);
    path
}

fn normalize_capture_timestamp(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() < 10 {
        return None;
    }
    let b = s.as_bytes();
    let valid_date = b[0..4].iter().all(u8::is_ascii_digit)
        && matches!(b[4], b'-' | b':')
        && b[5..7].iter().all(u8::is_ascii_digit)
        && matches!(b[7], b'-' | b':')
        && b[8..10].iter().all(u8::is_ascii_digit);
    if !valid_date {
        return None;
    }
    let date = format!("{}-{}-{}", &s[0..4], &s[5..7], &s[8..10]);
    if date.starts_with("0000") {
        return None;
    }
    if let Some(rest) = s.get(11..19) {
        let rb = rest.as_bytes();
        if rb[2] == b':' && rb[5] == b':' && rest.bytes().filter(u8::is_ascii_digit).count() == 6 {
            return Some(format!("{date}T{rest}"));
        }
    }
    Some(date)
}

// ---------------------------------------------------------------------------
// Lightroom Orientation Geometry (2-letter Corner Code -> Quarter Turns & Flip)
// ---------------------------------------------------------------------------

/// 2×2 signed integer matrix `[a, b, c, d]` mapping `(x, y) -> (a*x + b*y, c*x + d*y)`.
type Mat2 = [i8; 4];

/// Standard EXIF orientations 1..=8 in top-left image space.
const EXIF_MATS: [Mat2; 8] = [
    [1, 0, 0, 1],   // 1: Normal
    [-1, 0, 0, 1],  // 2: Flip H
    [-1, 0, 0, -1], // 3: Rotate 180
    [1, 0, 0, -1],  // 4: Flip V
    [0, 1, 1, 0],   // 5: Transpose
    [0, -1, 1, 0],  // 6: Rotate 90 CW
    [0, -1, -1, 0], // 7: Transverse
    [0, 1, -1, 0],  // 8: Rotate 270 CW
];

const ROT90_CW: Mat2 = [0, -1, 1, 0];
const FLIP_H: Mat2 = [-1, 0, 0, 1];

fn mul_mat2(second: Mat2, first: Mat2) -> Mat2 {
    [
        second[0] * first[0] + second[1] * first[2],
        second[0] * first[1] + second[1] * first[3],
        second[2] * first[0] + second[3] * first[2],
        second[2] * first[1] + second[3] * first[3],
    ]
}

fn apply_mat2(m: Mat2, (x, y): (i8, i8)) -> (i8, i8) {
    (m[0] * x + m[1] * y, m[2] * x + m[3] * y)
}

/// Decode Lightroom's 2-letter corner orientation code (`"AB"`, `"BC"`, `"CD"`, `"DA"`,
/// `"BA"`, `"AD"`, `"DC"`, `"CB"`) into its corresponding 2×2 orientation matrix.
fn lr_orientation_matrix(code: &str) -> Option<Mat2> {
    let trimmed = code.trim();
    if trimmed.len() != 2 {
        return None;
    }
    let corner_char = |(x, y): (i8, i8)| match (x < 0, y < 0) {
        (true, true) => 'A',   // top-left
        (false, true) => 'B',  // top-right
        (false, false) => 'C', // bottom-right
        (true, false) => 'D',  // bottom-left
    };
    EXIF_MATS.into_iter().find(|&m| {
        let c0 = corner_char(apply_mat2(m, (-1, -1)));
        let c1 = corner_char(apply_mat2(m, (1, -1)));
        let mut chars = trimmed.chars();
        chars.next() == Some(c0) && chars.next() == Some(c1)
    })
}

/// Compute `(rotation_quarter_turns_cw, flip_horizontal)` needed to go from `exif_orientation`
/// (1..=8) to Lightroom's displayed `lr_code`.
pub fn relative_orientation_from_lightroom(
    lr_code: &str,
    exif_orientation: u16,
) -> Option<(u8, bool)> {
    let base = EXIF_MATS
        .get(usize::from(exif_orientation).wrapping_sub(1))
        .copied()
        .unwrap_or(EXIF_MATS[0]);
    let target = lr_orientation_matrix(lr_code)?;
    for turns in 0u8..4 {
        let mut cur = base;
        for _ in 0..turns {
            cur = mul_mat2(ROT90_CW, cur);
        }
        if cur == target {
            return Some((turns, false));
        }
        if mul_mat2(FLIP_H, cur) == target {
            return Some((turns, true));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Minimal Clean-Room Lua Data Table Parser (for Adobe_imageDevelopSettings)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum LuaVal {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    Table(LuaTable),
}

#[derive(Debug, Clone, Default, PartialEq)]
struct LuaTable {
    array: Vec<LuaVal>,
    entries: Vec<(String, LuaVal)>,
}

impl LuaTable {
    fn get(&self, key: &str) -> Option<&LuaVal> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
}

fn format_lua_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

struct LuaParser<'a> {
    bytes: &'a [u8],
    idx: usize,
    depth: usize,
}

impl<'a> LuaParser<'a> {
    fn parse_root(src: &'a str) -> Result<LuaVal> {
        let mut p = Self {
            bytes: src.as_bytes(),
            idx: 0,
            depth: 0,
        };
        p.skip_ws_and_comments();
        // Skip optional leading `return` or `s =` assignment header
        if p.consume_keyword("return") {
            p.skip_ws_and_comments();
        } else {
            let saved = p.idx;
            if p.read_ident().is_some() {
                p.skip_ws_and_comments();
                if p.peek() == Some(b'=') && p.peek_at(1) != Some(b'=') {
                    p.idx += 1;
                    p.skip_ws_and_comments();
                } else {
                    p.idx = saved;
                }
            }
        }
        let val = p.parse_value()?;
        p.skip_ws_and_comments();
        Ok(val)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.idx).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.idx + offset).copied()
    }

    fn consume_keyword(&mut self, kw: &str) -> bool {
        let end = self.idx + kw.len();
        if self.bytes.get(self.idx..end) == Some(kw.as_bytes())
            && !self
                .bytes
                .get(end)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
        {
            self.idx = end;
            true
        } else {
            false
        }
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                self.idx += 1;
            }
            if self.peek() == Some(b'-') && self.peek_at(1) == Some(b'-') {
                self.idx += 2;
                if let Some(level) = self.peek_long_bracket() {
                    let _ = self.read_long_string(level);
                } else {
                    while self.peek().is_some_and(|c| c != b'\n') {
                        self.idx += 1;
                    }
                }
            } else {
                break;
            }
        }
    }

    fn read_ident(&mut self) -> Option<String> {
        let start = self.idx;
        if !self
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        {
            return None;
        }
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            self.idx += 1;
        }
        Some(String::from_utf8_lossy(&self.bytes[start..self.idx]).into_owned())
    }

    fn peek_long_bracket(&self) -> Option<usize> {
        if self.peek() != Some(b'[') {
            return None;
        }
        let mut eq = 0usize;
        let mut cur = self.idx + 1;
        while self.bytes.get(cur) == Some(&b'=') {
            eq += 1;
            cur += 1;
        }
        (self.bytes.get(cur) == Some(&b'[')).then_some(eq)
    }

    fn read_long_string(&mut self, eq: usize) -> Result<String> {
        self.idx += eq + 2;
        if self.peek() == Some(b'\r') {
            self.idx += 1;
        }
        if self.peek() == Some(b'\n') {
            self.idx += 1;
        }
        let mut closer = Vec::with_capacity(eq + 2);
        closer.push(b']');
        closer.extend(std::iter::repeat_n(b'=', eq));
        closer.push(b']');
        let rem = &self.bytes[self.idx..];
        let pos = rem
            .windows(closer.len())
            .position(|w| w == closer.as_slice())
            .ok_or_else(|| anyhow!("unterminated Lua long string"))?;
        let text = String::from_utf8_lossy(&rem[..pos]).into_owned();
        self.idx += pos + closer.len();
        Ok(text)
    }

    fn parse_value(&mut self) -> Result<LuaVal> {
        self.skip_ws_and_comments();
        match self.peek() {
            None => Err(anyhow!("unexpected end of Lua input")),
            Some(b'{') => self.parse_table(),
            Some(b'"') | Some(b'\'') => self.parse_quoted_string().map(LuaVal::Str),
            Some(b'[') => {
                let eq = self
                    .peek_long_bracket()
                    .ok_or_else(|| anyhow!("unexpected '[' at {}", self.idx))?;
                self.read_long_string(eq).map(LuaVal::Str)
            }
            Some(c) if c == b'-' || c == b'+' || c == b'.' || c.is_ascii_digit() => {
                self.parse_number()
            }
            Some(_) => {
                let word = self
                    .read_ident()
                    .ok_or_else(|| anyhow!("unexpected byte at {}", self.idx))?;
                match word.as_str() {
                    "true" => Ok(LuaVal::Bool(true)),
                    "false" => Ok(LuaVal::Bool(false)),
                    "nil" => Ok(LuaVal::Nil),
                    _ => Err(anyhow!("unsupported Lua identifier '{word}'")),
                }
            }
        }
    }

    fn parse_table(&mut self) -> Result<LuaVal> {
        if self.depth >= 64 {
            return Err(anyhow!("Lua table nesting limit exceeded"));
        }
        self.depth += 1;
        self.idx += 1; // skip '{'
        let mut table = LuaTable::default();
        loop {
            self.skip_ws_and_comments();
            match self.peek() {
                None => return Err(anyhow!("unterminated Lua table")),
                Some(b'}') => {
                    self.idx += 1;
                    self.depth -= 1;
                    return Ok(LuaVal::Table(table));
                }
                Some(b'[') if self.peek_long_bracket().is_none() => {
                    self.idx += 1;
                    let key_val = self.parse_value()?;
                    let key = match key_val {
                        LuaVal::Str(s) => s,
                        LuaVal::Num(n) => format_lua_number(n),
                        LuaVal::Bool(b) => b.to_string(),
                        _ => return Err(anyhow!("unsupported Lua bracket key")),
                    };
                    self.skip_ws_and_comments();
                    if self.peek() != Some(b']') {
                        return Err(anyhow!("expected ']' in Lua table at {}", self.idx));
                    }
                    self.idx += 1;
                    self.skip_ws_and_comments();
                    if self.peek() != Some(b'=') {
                        return Err(anyhow!("expected '=' in Lua table at {}", self.idx));
                    }
                    self.idx += 1;
                    let value = self.parse_value()?;
                    table.entries.push((key, value));
                }
                Some(_) => {
                    let saved = self.idx;
                    let mut parsed_field = false;
                    if let Some(name) = self.read_ident() {
                        self.skip_ws_and_comments();
                        if self.peek() == Some(b'=') && self.peek_at(1) != Some(b'=') {
                            self.idx += 1;
                            let value = self.parse_value()?;
                            table.entries.push((name, value));
                            parsed_field = true;
                        } else {
                            self.idx = saved;
                        }
                    }
                    if !parsed_field {
                        let value = self.parse_value()?;
                        table.array.push(value);
                    }
                }
            }
            self.skip_ws_and_comments();
            match self.peek() {
                Some(b',') | Some(b';') => self.idx += 1,
                Some(b'}') => {}
                _ => return Err(anyhow!("expected ',' or '}}' in Lua table at {}", self.idx)),
            }
        }
    }

    fn parse_number(&mut self) -> Result<LuaVal> {
        let mut neg = false;
        if self.peek() == Some(b'-') {
            neg = true;
            self.idx += 1;
            self.skip_ws_and_comments();
        } else if self.peek() == Some(b'+') {
            self.idx += 1;
            self.skip_ws_and_comments();
        }
        let start = self.idx;
        let num = if self
            .bytes
            .get(self.idx..self.idx + 2)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"0x"))
        {
            self.idx += 2;
            while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                self.idx += 1;
            }
            let hex = std::str::from_utf8(&self.bytes[start + 2..self.idx]).unwrap_or("");
            u64::from_str_radix(hex, 16)
                .map(|v| v as f64)
                .map_err(|_| anyhow!("invalid hex number at {start}"))?
        } else {
            while let Some(c) = self.peek() {
                let exp_sign = matches!(c, b'+' | b'-')
                    && self.idx > start
                    && matches!(self.bytes[self.idx - 1], b'e' | b'E');
                if c.is_ascii_digit() || c == b'.' || c == b'e' || c == b'E' || exp_sign {
                    self.idx += 1;
                } else {
                    break;
                }
            }
            let text = std::str::from_utf8(&self.bytes[start..self.idx]).unwrap_or("");
            text.parse::<f64>()
                .map_err(|_| anyhow!("invalid number '{text}' at {start}"))?
        };
        Ok(LuaVal::Num(if neg { -num } else { num }))
    }

    fn parse_quoted_string(&mut self) -> Result<String> {
        let quote = self.bytes[self.idx];
        self.idx += 1;
        let mut out = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(anyhow!("unterminated Lua string"));
            };
            self.idx += 1;
            if c == quote {
                return Ok(String::from_utf8_lossy(&out).into_owned());
            }
            if c != b'\\' {
                out.push(c);
                continue;
            }
            let Some(esc) = self.peek() else {
                return Err(anyhow!("unterminated Lua escape"));
            };
            self.idx += 1;
            match esc {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                b'\'' => out.push(b'\''),
                b'\n' => out.push(b'\n'),
                b'\r' => {
                    out.push(b'\n');
                    if self.peek() == Some(b'\n') {
                        self.idx += 1;
                    }
                }
                b'x' => {
                    let byte = self
                        .bytes
                        .get(self.idx..self.idx + 2)
                        .and_then(|s| std::str::from_utf8(s).ok())
                        .and_then(|s| u8::from_str_radix(s, 16).ok())
                        .ok_or_else(|| anyhow!("bad \\x escape"))?;
                    self.idx += 2;
                    out.push(byte);
                }
                d if d.is_ascii_digit() => {
                    let mut val = u32::from(d - b'0');
                    for _ in 0..2 {
                        if let Some(n) = self.peek()
                            && n.is_ascii_digit()
                        {
                            val = val * 10 + u32::from(n - b'0');
                            self.idx += 1;
                        } else {
                            break;
                        }
                    }
                    out.push(u8::try_from(val).map_err(|_| anyhow!("bad decimal escape"))?);
                }
                other => out.push(other),
            }
        }
    }
}

fn escape_xml_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Convert a Lightroom `Adobe_imageDevelopSettings.text` Lua table into an `EditSettings`.
///
/// Reuses `crate::metadata::xmp::parse_xmp` by serializing flat `crs:*` attributes and curve
/// sequences, plus handles Lightroom's `Sharpness` (0..150 -> 0..100) scale and `-999999` sentinel.
pub fn parse_lightroom_develop_lua(lua_text: &str) -> Option<EditSettings> {
    let root = LuaParser::parse_root(lua_text).ok()?;
    let LuaVal::Table(root_tbl) = root else {
        return None;
    };
    // `.lrtemplate` wraps settings under `value = { ... }`, while `.lrcat` puts them at top-level.
    let tbl = match root_tbl.get("value") {
        Some(LuaVal::Table(inner)) => inner,
        _ => &root_tbl,
    };

    let mut attrs = String::new();
    let mut seqs = String::new();
    let mut lr_sharpness: Option<f32> = None;

    for (key, val) in &tbl.entries {
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        // Skip Lightroom's default-only RAW sharpening (`Sharpness = 25` or `40`) unless scaled cleanly
        if key == "Sharpness" {
            if let LuaVal::Num(n) = val
                && (*n + 999_999.0).abs() > 1e-3
                && *n > 0.0
            {
                lr_sharpness = Some(((*n as f32) / 150.0 * 100.0).clamp(0.0, 100.0));
            }
            continue;
        }
        match val {
            LuaVal::Num(n) if n.is_finite() && (*n + 999_999.0).abs() > 1e-3 => {
                attrs.push_str(&format!("\n   crs:{key}=\"{}\"", format_lua_number(*n)));
            }
            LuaVal::Bool(b) => {
                attrs.push_str(&format!(
                    "\n   crs:{key}=\"{}\"",
                    if *b { "True" } else { "False" }
                ));
            }
            LuaVal::Str(s) => {
                attrs.push_str(&format!("\n   crs:{key}=\"{}\"", escape_xml_attr(s)));
            }
            LuaVal::Table(seq)
                if seq.entries.is_empty()
                    && !seq.array.is_empty()
                    && seq.array.len() % 2 == 0
                    && seq.array.iter().all(|item| matches!(item, LuaVal::Num(_))) =>
            {
                seqs.push_str(&format!("\n   <crs:{key}>\n    <rdf:Seq>"));
                for pair in seq.array.chunks(2) {
                    if let (LuaVal::Num(x), LuaVal::Num(y)) = (&pair[0], &pair[1]) {
                        seqs.push_str(&format!(
                            "\n     <rdf:li>{}, {}</rdf:li>",
                            format_lua_number(*x),
                            format_lua_number(*y)
                        ));
                    }
                }
                seqs.push_str(&format!("\n    </rdf:Seq>\n   </crs:{key}>"));
            }
            _ => {}
        }
    }

    if attrs.is_empty() && seqs.is_empty() && lr_sharpness.is_none() {
        return None;
    }

    let xml = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\"\n   xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"{attrs}>{seqs}\n  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n"
    );

    let mut edits = parse_xmp(&xml).edits.unwrap_or_default();
    if let Some(sh) = lr_sharpness {
        // Ignore Lightroom's untouched default RAW sharpening (25/40) if no other edits exist
        let has_other_edits = !edits.is_identity();
        if has_other_edits || (sh - (25.0 / 150.0 * 100.0)).abs() > 0.5 && (sh - (40.0 / 150.0 * 100.0)).abs() > 0.5 {
            edits.sharpness = (sh * 10.0).round() / 10.0;
        }
    }
    if edits.is_identity() {
        None
    } else {
        Some(edits)
    }
}

// ---------------------------------------------------------------------------
// Lightroom Classic `.lrcat` Reader
// ---------------------------------------------------------------------------

/// Read a Lightroom Classic `.lrcat` catalog safely from a temporary read-only copy.
pub fn read_lightroom_catalog(catalog_path: &Path) -> Result<LightroomCatalog> {
    let locked = is_catalog_locked(catalog_path);
    let copy = CatalogTempCopy::open_readonly(catalog_path)?;
    let mut catalog = read_lightroom_connection(&copy.conn, catalog_path)?;
    catalog.is_locked = locked;
    if locked {
        catalog.warnings.insert(
            0,
            tr!("Lightroom Classic appears to have this catalog open (.lock file present). Close Lightroom first to ensure the latest edits are flushed to disk.").to_string(),
        );
    }
    Ok(catalog)
}

fn read_lightroom_connection(conn: &Connection, catalog_path: &Path) -> Result<LightroomCatalog> {
    for required in [
        "Adobe_images",
        "AgLibraryFile",
        "AgLibraryFolder",
        "AgLibraryRootFolder",
    ] {
        if table_columns(conn, required).is_empty() {
            return Err(anyhow!(tr!(
                "Not a valid Lightroom Classic catalog (missing table %@)",
                required
            )));
        }
    }

    let catalog_name = catalog_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Lightroom Catalog")
        .to_string();
    let catalog_dir = catalog_path.parent();

    let catalog_id = conn
        .query_row(
            "SELECT value FROM Adobe_variablesTable WHERE name = 'Adobe_storeProviderID'",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut warnings = Vec::new();

    // 1. Root folders
    let root_cols = table_columns(conn, "AgLibraryRootFolder");
    let mut roots: Vec<LightroomRoot> = Vec::new();
    let mut root_map: HashMap<i64, PathBuf> = HashMap::new();
    query_each(
        conn,
        &format!(
            "SELECT id_local, absolutePath, {}, {} FROM AgLibraryRootFolder ORDER BY id_local",
            col_or_null(&root_cols, "name"),
            col_or_null(&root_cols, "relativePathFromCatalog")
        ),
        |row| {
            let Some(id) = val_i64(row.get_ref(0)?) else {
                return Ok(());
            };
            let abs = val_text(row.get_ref(1)?).unwrap_or_default();
            let rel = val_text(row.get_ref(3)?);
            let resolved = resolve_root_path(&abs, rel.as_deref(), catalog_dir);
            let name = val_text(row.get_ref(2)?).unwrap_or_else(|| {
                resolved
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Root")
                    .to_string()
            });
            let exists_on_disk = resolved.is_dir();
            root_map.insert(id, resolved.clone());
            roots.push(LightroomRoot {
                id,
                name,
                path: resolved,
                exists_on_disk,
            });
            Ok(())
        },
    )?;

    // 2. Folder map: folder_id -> (root_id, pathFromRoot)
    let mut folders: HashMap<i64, (i64, String)> = HashMap::new();
    query_each(
        conn,
        "SELECT id_local, rootFolder, pathFromRoot FROM AgLibraryFolder",
        |row| {
            if let (Some(id), Some(root_id)) = (val_i64(row.get_ref(0)?), val_i64(row.get_ref(1)?))
            {
                let rel = val_text(row.get_ref(2)?).unwrap_or_default();
                folders.insert(id, (root_id, rel));
            }
            Ok(())
        },
    )?;

    // 3. Images joined with files
    let img_cols = table_columns(conn, "Adobe_images");
    let c = |name: &str| col_or_null(&img_cols, name);
    let img_sql = format!(
        "SELECT i.id_local, {}, {}, {}, {}, {}, {}, {}, f.baseName, f.extension, f.folder \
         FROM Adobe_images i \
         JOIN AgLibraryFile f ON f.id_local = i.rootFile \
         ORDER BY i.id_local",
        c("masterImage"),
        c("copyName"),
        c("captureTime"),
        c("rating"),
        c("pick"),
        c("colorLabels"),
        c("orientation"),
    );

    let mut photos: Vec<LightroomPhoto> = Vec::new();
    let mut index_by_id: HashMap<i64, usize> = HashMap::new();

    query_each(conn, &img_sql, |row| {
        let Some(lr_id) = val_i64(row.get_ref(0)?) else {
            return Ok(());
        };
        let base = val_text(row.get_ref(8)?).unwrap_or_default();
        let ext = val_text(row.get_ref(9)?).unwrap_or_default();
        let Some(folder_id) = val_i64(row.get_ref(10)?) else {
            return Ok(());
        };
        let Some((root_id, folder_rel)) = folders.get(&folder_id) else {
            return Ok(());
        };
        let Some(root_path) = root_map.get(root_id) else {
            return Ok(());
        };

        let file_name = if ext.is_empty() {
            base
        } else {
            format!("{base}.{ext}")
        };
        let resolved_path = join_catalog_rel_path(root_path, folder_rel, &file_name);
        let exists_on_disk = resolved_path.is_file();

        let master_id = val_i64(row.get_ref(1)?).filter(|&m| m != 0 && m != lr_id);
        let copy_name = val_text(row.get_ref(2)?);
        let capture_time = val_text(row.get_ref(3)?)
            .as_deref()
            .and_then(normalize_capture_timestamp);
        let rating = val_f64(row.get_ref(4)?)
            .map(|r| r.round().clamp(0.0, 5.0) as u8)
            .unwrap_or(0);
        let pick_f = val_f64(row.get_ref(5)?).unwrap_or(0.0);
        let pick = if pick_f > 0.5 {
            1
        } else if pick_f < -0.5 {
            -1
        } else {
            0
        };
        let color_label = val_text(row.get_ref(6)?)
            .map(|s| ColorLabel::from_xmp(&s))
            .unwrap_or(ColorLabel::None);
        let orientation_code = val_text(row.get_ref(7)?);

        let mut metadata = PhotoMetadata::default();
        metadata.rating = rating;
        metadata.rejected = pick < 0;
        metadata.color_label = color_label;
        if let Some(ref dt) = capture_time {
            metadata.date_created = Some(dt.clone());
        }

        index_by_id.insert(lr_id, photos.len());
        photos.push(LightroomPhoto {
            lr_id,
            master_id,
            copy_name,
            root_id: *root_id,
            resolved_path,
            exists_on_disk,
            capture_time,
            rating,
            pick,
            color_label,
            metadata,
            keyword_ids: Vec::new(),
            orientation_code,
            develop_edits: None,
        });
        Ok(())
    })?;

    let total_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM Adobe_images", [], |r| r.get(0))
        .unwrap_or(0);
    let orphaned = (total_rows.max(0) as usize).saturating_sub(photos.len());
    if orphaned > 0 {
        warnings.push(tr!(
            "%lld catalog entry(ies) had no valid file/folder record and were skipped",
            orphaned
        ));
    }

    // Clear broken master_id references
    for p in &mut photos {
        if let Some(mid) = p.master_id
            && !index_by_id.contains_key(&mid)
        {
            p.master_id = None;
        }
    }

    // 4. Full XMP packet from Adobe_AdditionalMetadata (gives Headline, Title, Description, Credit, Source, Persons, etc.)
    let add_cols = table_columns(conn, "Adobe_AdditionalMetadata");
    if add_cols.contains("image") && add_cols.contains("xmp") {
        let mut xmp_rows: Vec<(usize, String)> = Vec::new();
        query_each(
            conn,
            "SELECT image, xmp FROM Adobe_AdditionalMetadata",
            |row| {
                if let Some(id) = val_i64(row.get_ref(0)?)
                    && let Some(&idx) = index_by_id.get(&id)
                    && let Some(xmp) = val_text(row.get_ref(1)?)
                {
                    xmp_rows.push((idx, xmp));
                }
                Ok(())
            },
        )?;
        for (idx, xml) in xmp_rows {
            let parsed = parse_xmp(&xml);
            let p = &mut photos[idx];
            // Merge rich descriptive fields from XMP while preserving Adobe_images authoritative rating/pick/label
            let saved_rating = p.rating;
            let saved_rejected = p.pick < 0;
            let saved_label = p.color_label;
            p.metadata.merge_from(&parsed.metadata);
            p.metadata.rating = saved_rating;
            p.metadata.rejected = saved_rejected;
            p.metadata.color_label = saved_label;
        }
    }

    // 5. AgLibraryIPTC (caption, copyright)
    let iptc_cols = table_columns(conn, "AgLibraryIPTC");
    if iptc_cols.contains("image") {
        let sql = format!(
            "SELECT image, {}, {} FROM AgLibraryIPTC",
            col_or_null(&iptc_cols, "caption"),
            col_or_null(&iptc_cols, "copyright"),
        );
        query_each(conn, &sql, |row| {
            if let Some(id) = val_i64(row.get_ref(0)?)
                && let Some(&idx) = index_by_id.get(&id)
            {
                if let Some(cap) = val_text(row.get_ref(1)?) {
                    photos[idx].metadata.description = cap;
                }
                if let Some(cr) = val_text(row.get_ref(2)?) {
                    photos[idx].metadata.copyright = cr;
                }
            }
            Ok(())
        })?;
    }

    // 6. AgHarvestedIptcMetadata + interned string tables
    let harv_cols = table_columns(conn, "AgHarvestedIptcMetadata");
    if harv_cols.contains("image") {
        let creators = load_interned_table(conn, "AgInternedIptcCreator");
        let locations = load_interned_table(conn, "AgInternedIptcLocation");
        let cities = load_interned_table(conn, "AgInternedIptcCity");
        let states = load_interned_table(conn, "AgInternedIptcState");
        let countries = load_interned_table(conn, "AgInternedIptcCountry");
        let codes = load_interned_table(conn, "AgInternedIptcIsoCountryCode");

        let sql = format!(
            "SELECT image, {}, {}, {}, {}, {}, {} FROM AgHarvestedIptcMetadata",
            col_or_null(&harv_cols, "creatorRef"),
            col_or_null(&harv_cols, "locationRef"),
            col_or_null(&harv_cols, "cityRef"),
            col_or_null(&harv_cols, "stateRef"),
            col_or_null(&harv_cols, "countryRef"),
            col_or_null(&harv_cols, "isoCountryCodeRef"),
        );
        query_each(conn, &sql, |row| {
            if let Some(id) = val_i64(row.get_ref(0)?)
                && let Some(&idx) = index_by_id.get(&id)
            {
                let meta = &mut photos[idx].metadata;
                if let Some(cid) = val_i64(row.get_ref(1)?)
                    && let Some(creator) = creators.get(&cid)
                    && meta.creators.is_empty()
                {
                    meta.creators.push(creator.clone());
                }
                let loc = LocationInfo {
                    sublocation: val_i64(row.get_ref(2)?)
                        .and_then(|r| locations.get(&r).cloned())
                        .unwrap_or_default(),
                    city: val_i64(row.get_ref(3)?)
                        .and_then(|r| cities.get(&r).cloned())
                        .unwrap_or_default(),
                    state: val_i64(row.get_ref(4)?)
                        .and_then(|r| states.get(&r).cloned())
                        .unwrap_or_default(),
                    country: val_i64(row.get_ref(5)?)
                        .and_then(|r| countries.get(&r).cloned())
                        .unwrap_or_default(),
                    country_code: val_i64(row.get_ref(6)?)
                        .and_then(|r| codes.get(&r).cloned())
                        .unwrap_or_default(),
                };
                if !loc.sublocation.is_empty() && meta.location_created.sublocation.is_empty() {
                    meta.location_created.sublocation = loc.sublocation;
                }
                if !loc.city.is_empty() && meta.location_created.city.is_empty() {
                    meta.location_created.city = loc.city;
                }
                if !loc.state.is_empty() && meta.location_created.state.is_empty() {
                    meta.location_created.state = loc.state;
                }
                if !loc.country.is_empty() && meta.location_created.country.is_empty() {
                    meta.location_created.country = loc.country;
                }
                if !loc.country_code.is_empty() && meta.location_created.country_code.is_empty() {
                    meta.location_created.country_code = loc.country_code;
                }
            }
            Ok(())
        })?;
    }

    // 7. GPS from AgHarvestedExifMetadata
    let exif_cols = table_columns(conn, "AgHarvestedExifMetadata");
    if exif_cols.contains("image") {
        let sql = format!(
            "SELECT image, {}, {}, {} FROM AgHarvestedExifMetadata",
            col_or_null(&exif_cols, "gpsLatitude"),
            col_or_null(&exif_cols, "gpsLongitude"),
            col_or_null(&exif_cols, "hasGPS"),
        );
        query_each(conn, &sql, |row| {
            if let Some(id) = val_i64(row.get_ref(0)?)
                && let Some(&idx) = index_by_id.get(&id)
            {
                let lat = val_f64(row.get_ref(1)?);
                let lon = val_f64(row.get_ref(2)?);
                let has_gps = match row.get_ref(3)? {
                    ValueRef::Null => true,
                    other => val_bool(other),
                };
                if let (Some(lat), Some(lon), true) = (lat, lon, has_gps) {
                    photos[idx].metadata.gps_latitude = Some(lat);
                    photos[idx].metadata.gps_longitude = Some(lon);
                }
            }
            Ok(())
        })?;
    }

    // 8. Develop settings from Adobe_imageDevelopSettings
    let dev_cols = table_columns(conn, "Adobe_imageDevelopSettings");
    if dev_cols.contains("image") && dev_cols.contains("text") {
        let flag_col = if dev_cols.contains("hasdevelopadjustmentsex") {
            "hasDevelopAdjustmentsEx"
        } else if dev_cols.contains("hasdevelopadjustments") {
            "hasDevelopAdjustments"
        } else {
            "NULL"
        };
        let crop_col = col_or_null(&dev_cols, "croppedWidth");
        let sql = format!(
            "SELECT image, {flag_col}, {crop_col}, text FROM Adobe_imageDevelopSettings"
        );
        let mut dev_rows: Vec<(usize, String)> = Vec::new();
        query_each(conn, &sql, |row| {
            if let Some(id) = val_i64(row.get_ref(0)?)
                && let Some(&idx) = index_by_id.get(&id)
            {
                let edited = match row.get_ref(1)? {
                    ValueRef::Null => flag_col == "NULL",
                    other => val_f64(other).is_some_and(|v| v > 0.0),
                };
                let cropped = val_text(row.get_ref(2)?)
                    .is_some_and(|w| !w.eq_ignore_ascii_case("uncropped"));
                if (edited || cropped)
                    && let Some(text) = val_text(row.get_ref(3)?)
                {
                    dev_rows.push((idx, text));
                }
            }
            Ok(())
        })?;
        for (idx, lua_text) in dev_rows {
            if let Some(edits) = parse_lightroom_develop_lua(&lua_text) {
                photos[idx].develop_edits = Some(edits);
            }
        }
    }

    // 9. Keywords, Synonyms, and Photo-Keyword Assignments
    let keywords = read_keywords_tables(conn, &mut photos, &index_by_id)?;

    // Mark has_saved_metadata accurately
    for p in &mut photos {
        p.metadata.has_saved_metadata = p.metadata.has_descriptive_content();
    }

    Ok(LightroomCatalog {
        catalog_path: catalog_path.to_path_buf(),
        catalog_name,
        catalog_id,
        is_locked: false,
        roots,
        keywords,
        photos,
        warnings,
    })
}

fn read_keywords_tables(
    conn: &Connection,
    photos: &mut [LightroomPhoto],
    index_by_id: &HashMap<i64, usize>,
) -> Result<Vec<LightroomKeywordNode>> {
    let cols = table_columns(conn, "AgLibraryKeyword");
    if cols.is_empty() {
        return Ok(Vec::new());
    }
    let c = |name: &str| col_or_null(&cols, name);
    let sql = format!(
        "SELECT id_local, {}, {}, {}, {}, {}, {} FROM AgLibraryKeyword ORDER BY id_local",
        c("name"),
        c("parent"),
        c("includeOnExport"),
        c("includeParents"),
        c("includeSynonyms"),
        c("keywordType"),
    );

    let mut sentinel_roots: HashSet<i64> = HashSet::new();
    let mut nodes: Vec<LightroomKeywordNode> = Vec::new();
    query_each(conn, &sql, |row| {
        let Some(id) = val_i64(row.get_ref(0)?) else {
            return Ok(());
        };
        let parent_id = val_i64(row.get_ref(2)?);
        let Some(name) = val_text(row.get_ref(1)?) else {
            if parent_id.is_none() {
                sentinel_roots.insert(id);
            }
            return Ok(());
        };
        let flag_default_true = |v: ValueRef<'_>| match v {
            ValueRef::Null => true,
            other => val_bool(other),
        };
        let is_person = val_text(row.get_ref(6)?)
            .is_some_and(|t| t.eq_ignore_ascii_case("person"));
        nodes.push(LightroomKeywordNode {
            id,
            parent_id,
            name,
            synonyms: Vec::new(),
            include_on_export: flag_default_true(row.get_ref(3)?),
            include_parents: flag_default_true(row.get_ref(4)?),
            include_synonyms: flag_default_true(row.get_ref(5)?),
            is_person,
        });
        Ok(())
    })?;

    let known_ids: HashSet<i64> = nodes.iter().map(|n| n.id).collect();
    for node in &mut nodes {
        if node
            .parent_id
            .is_some_and(|pid| sentinel_roots.contains(&pid) || !known_ids.contains(&pid))
        {
            node.parent_id = None;
        }
    }

    let pos_by_id: HashMap<i64, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();

    // Synonyms
    let syn_cols = table_columns(conn, "AgLibraryKeywordSynonym");
    if syn_cols.contains("keyword") && syn_cols.contains("name") {
        query_each(
            conn,
            "SELECT keyword, name FROM AgLibraryKeywordSynonym ORDER BY id_local",
            |row| {
                if let (Some(kw_id), Some(syn)) =
                    (val_i64(row.get_ref(0)?), val_text(row.get_ref(1)?))
                    && let Some(&idx) = pos_by_id.get(&kw_id)
                    && !nodes[idx]
                        .synonyms
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(&syn))
                {
                    nodes[idx].synonyms.push(syn);
                }
                Ok(())
            },
        )?;
    }

    // Photo <-> keyword assignments
    let assign_cols = table_columns(conn, "AgLibraryKeywordImage");
    if assign_cols.contains("image") && assign_cols.contains("tag") {
        query_each(
            conn,
            "SELECT image, tag FROM AgLibraryKeywordImage ORDER BY id_local",
            |row| {
                if let (Some(img_id), Some(tag_id)) =
                    (val_i64(row.get_ref(0)?), val_i64(row.get_ref(1)?))
                    && let Some(&photo_idx) = index_by_id.get(&img_id)
                    && pos_by_id.contains_key(&tag_id)
                    && !photos[photo_idx].keyword_ids.contains(&tag_id)
                {
                    photos[photo_idx].keyword_ids.push(tag_id);
                }
                Ok(())
            },
        )?;
    }

    Ok(nodes)
}

// ---------------------------------------------------------------------------
// Hierarchical Keyword Conversion & Per-Photo Keyword Resolution
// ---------------------------------------------------------------------------

/// Build a `StructuredKeywordList` suitable for Aagedal Photo Agent's Keyword panel
/// from a Lightroom catalog's `AgLibraryKeyword` tree.
pub fn build_structured_keyword_list(catalog: &LightroomCatalog) -> Option<StructuredKeywordList> {
    if catalog.keywords.is_empty() {
        return None;
    }
    let mut children_map: HashMap<Option<i64>, Vec<&LightroomKeywordNode>> = HashMap::new();
    for node in &catalog.keywords {
        children_map.entry(node.parent_id).or_default().push(node);
    }
    for group in children_map.values_mut() {
        group.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    fn build_branch(
        parent_id: Option<i64>,
        map: &HashMap<Option<i64>, Vec<&LightroomKeywordNode>>,
        visited: &mut HashSet<i64>,
        depth: usize,
    ) -> Vec<StructuredKeywordNode> {
        if depth > 32 {
            return Vec::new();
        }
        let Some(items) = map.get(&parent_id) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(items.len());
        for node in items {
            if !visited.insert(node.id) {
                continue;
            }
            let children = build_branch(Some(node.id), map, visited, depth + 1);
            out.push(StructuredKeywordNode {
                name: node.name.clone(),
                non_exportable: !node.include_on_export,
                title: None,
                synonyms: node.synonyms.clone(),
                related_keywords: Vec::new(),
                children,
            });
        }
        out
    }

    let mut visited = HashSet::new();
    let roots = build_branch(None, &children_map, &mut visited, 0);
    if roots.is_empty() {
        return None;
    }

    let stem = catalog
        .catalog_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Lightroom");
    let slug: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();

    Some(StructuredKeywordList {
        id: format!("lr-{}", slug.trim_matches('-')),
        name: format!("Lightroom — {stem}"),
        enabled: true,
        source_format: "lightroom-catalog".to_string(),
        nodes: roots,
    })
}

/// Resolve flat IPTC keywords (`dc:subject`) and person names (`Iptc4xmpExt:PersonInImage`)
/// for a single `LightroomPhoto` given the catalog's keyword table and import options.
fn resolve_photo_keywords_and_people(
    photo: &LightroomPhoto,
    kw_by_id: &HashMap<i64, &LightroomKeywordNode>,
    opts: &LightroomImportOptions,
) -> (Vec<String>, Vec<String>) {
    let mut keywords: Vec<String> = Vec::new();
    let mut people: Vec<String> = Vec::new();

    let push_ci = |dst: &mut Vec<String>, val: &str| {
        let trimmed = val.trim();
        if !trimmed.is_empty() && !dst.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
            dst.push(trimmed.to_string());
        }
    };

    for &kw_id in &photo.keyword_ids {
        let Some(&leaf) = kw_by_id.get(&kw_id) else {
            continue;
        };
        if leaf.is_person && opts.map_person_keywords_to_persons_shown {
            push_ci(&mut people, &leaf.name);
        }
        if leaf.include_on_export {
            push_ci(&mut keywords, &leaf.name);
        }
        if opts.include_keyword_synonyms && leaf.include_synonyms {
            for syn in &leaf.synonyms {
                push_ci(&mut keywords, syn);
            }
        }
        if opts.include_parent_keywords && leaf.include_parents {
            let mut cur_parent = leaf.parent_id;
            let mut guard = 0usize;
            while let Some(pid) = cur_parent {
                guard += 1;
                if guard > 64 {
                    break;
                }
                let Some(&anc) = kw_by_id.get(&pid) else {
                    break;
                };
                if anc.include_on_export {
                    push_ci(&mut keywords, &anc.name);
                }
                if opts.include_keyword_synonyms && anc.include_synonyms {
                    for syn in &anc.synonyms {
                        push_ci(&mut keywords, syn);
                    }
                }
                if !anc.include_parents {
                    break;
                }
                cur_parent = anc.parent_id;
            }
        }
    }

    (keywords, people)
}

// ---------------------------------------------------------------------------
// Preview Computation
// ---------------------------------------------------------------------------

fn path_in_folder(photo: &Path, folder: &Path) -> bool {
    photo.starts_with(folder)
        || photo
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .zip(folder.canonicalize().ok())
            .is_some_and(|(pp, fp)| pp.starts_with(fp))
}

/// Compute dry-run preview statistics for a parsed `LightroomCatalog`.
pub fn build_lightroom_preview(
    catalog: &LightroomCatalog,
    current_folder: Option<&Path>,
) -> LightroomPreviewStats {
    let mut stats = LightroomPreviewStats {
        catalog_name: catalog.catalog_name.clone(),
        is_locked: catalog.is_locked,
        total_roots: catalog.roots.len(),
        existing_roots: catalog.roots.iter().filter(|r| r.exists_on_disk).count(),
        missing_roots: catalog.roots.iter().filter(|r| !r.exists_on_disk).count(),
        keyword_tree_nodes: catalog.keywords.len(),
        person_keyword_nodes: catalog.keywords.iter().filter(|k| k.is_person).count(),
        root_entries: catalog
            .roots
            .iter()
            .map(|r| (r.path.to_string_lossy().into_owned(), r.exists_on_disk))
            .collect(),
        warnings: catalog.warnings.clone(),
        ..Default::default()
    };

    let person_ids: HashSet<i64> = catalog
        .keywords
        .iter()
        .filter(|k| k.is_person)
        .map(|k| k.id)
        .collect();

    for photo in &catalog.photos {
        if photo.master_id.is_some() {
            stats.virtual_copies += 1;
            continue;
        }
        stats.total_master_photos += 1;
        if photo.exists_on_disk {
            stats.matched_on_disk += 1;
            if let Some(dir) = current_folder
                && path_in_folder(&photo.resolved_path, dir)
            {
                stats.in_current_folder += 1;
            }
        } else {
            stats.missing_on_disk += 1;
        }
        if photo.rating > 0 {
            stats.rated_count += 1;
        }
        if photo.pick > 0 {
            stats.picks_count += 1;
        } else if photo.pick < 0 {
            stats.rejected_count += 1;
        }
        if photo.color_label != ColorLabel::None {
            stats.labeled_count += 1;
        }
        if !photo.metadata.title.is_empty()
            || !photo.metadata.headline.is_empty()
            || !photo.metadata.description.is_empty()
        {
            stats.with_iptc_text += 1;
        }
        if !photo.keyword_ids.is_empty() || !photo.metadata.keywords.is_empty() {
            stats.with_keywords += 1;
        }
        if !photo.metadata.person_shown.is_empty()
            || photo.keyword_ids.iter().any(|id| person_ids.contains(id))
        {
            stats.with_people += 1;
        }
        if photo.metadata.gps_latitude.is_some() && photo.metadata.gps_longitude.is_some() {
            stats.with_gps += 1;
        }
        if photo.develop_edits.is_some() {
            stats.with_develop_edits += 1;
        }
    }

    stats
}

// ---------------------------------------------------------------------------
// Merge & Apply Engine
// ---------------------------------------------------------------------------

/// Merge a Lightroom photo's descriptive metadata, culling state, keywords, and people
/// onto an existing `PhotoMetadata` according to `mode`. Returns `true` if any field changed.
fn merge_lightroom_metadata(
    target: &mut PhotoMetadata,
    src: &PhotoMetadata,
    extra_keywords: &[String],
    extra_people: &[String],
    mode: MetadataImportMergeMode,
) -> bool {
    let before = target.clone();

    // Keywords
    let mut all_kw: Vec<String> = src.keywords.clone();
    for kw in extra_keywords {
        if !all_kw.iter().any(|k| k.eq_ignore_ascii_case(kw)) {
            all_kw.push(kw.clone());
        }
    }
    if !all_kw.is_empty() {
        if mode == MetadataImportMergeMode::Overwrite {
            target.keywords.clear();
        }
        for kw in &all_kw {
            target.add_keyword(kw);
        }
    }

    // Persons Shown
    let mut all_people: Vec<String> = src.person_shown.clone();
    for person in extra_people {
        if !all_people.iter().any(|p| p.eq_ignore_ascii_case(person)) {
            all_people.push(person.clone());
        }
    }
    if !all_people.is_empty() {
        if mode == MetadataImportMergeMode::Overwrite {
            target.person_shown.clear();
        }
        for person in &all_people {
            target.add_person(person);
        }
    }

    if mode == MetadataImportMergeMode::AppendTagsOnly {
        target.has_saved_metadata = target.has_descriptive_content();
        return *target != before;
    }

    let overwrite = mode == MetadataImportMergeMode::Overwrite;
    let merge_str = |dst: &mut String, val: &str| {
        if !val.trim().is_empty() && (overwrite || dst.trim().is_empty()) {
            *dst = val.trim().to_string();
        }
    };

    merge_str(&mut target.title, &src.title);
    merge_str(&mut target.headline, &src.headline);
    merge_str(&mut target.description, &src.description);
    merge_str(&mut target.extended_description, &src.extended_description);
    merge_str(&mut target.copyright, &src.copyright);
    merge_str(&mut target.rights_usage_terms, &src.rights_usage_terms);
    merge_str(&mut target.credit, &src.credit);
    merge_str(&mut target.source, &src.source);
    merge_str(&mut target.instructions, &src.instructions);
    merge_str(&mut target.job_id, &src.job_id);
    merge_str(&mut target.caption_writer, &src.caption_writer);
    merge_str(&mut target.creator_job_title, &src.creator_job_title);
    merge_str(&mut target.event, &src.event);
    merge_str(&mut target.intellectual_genre, &src.intellectual_genre);
    merge_str(&mut target.web_statement, &src.web_statement);
    merge_str(&mut target.alt_text, &src.alt_text);

    merge_str(
        &mut target.location_created.sublocation,
        &src.location_created.sublocation,
    );
    merge_str(&mut target.location_created.city, &src.location_created.city);
    merge_str(
        &mut target.location_created.state,
        &src.location_created.state,
    );
    merge_str(
        &mut target.location_created.country,
        &src.location_created.country,
    );
    merge_str(
        &mut target.location_created.country_code,
        &src.location_created.country_code,
    );

    if !src.creators.is_empty() && (overwrite || target.creators.is_empty()) {
        target.creators = src.creators.clone();
    }
    if !src.organisation_in_image.is_empty()
        && (overwrite || target.organisation_in_image.is_empty())
    {
        target.organisation_in_image = src.organisation_in_image.clone();
    }
    if src.rating > 0 && (overwrite || target.rating == 0) {
        target.rating = src.rating.min(5);
    }
    if src.rejected && (overwrite || !target.rejected) {
        target.rejected = true;
    }
    if src.color_label != ColorLabel::None
        && (overwrite || target.color_label == ColorLabel::None)
    {
        target.color_label = src.color_label;
    }
    if src.gps_latitude.is_some()
        && src.gps_longitude.is_some()
        && (overwrite || target.gps_latitude.is_none() || target.gps_longitude.is_none())
    {
        target.gps_latitude = src.gps_latitude;
        target.gps_longitude = src.gps_longitude;
    }
    if src.gps_altitude.is_some() && (overwrite || target.gps_altitude.is_none()) {
        target.gps_altitude = src.gps_altitude;
    }
    if src.date_created.is_some() && (overwrite || target.date_created.is_none()) {
        target.date_created = src.date_created.clone();
    }

    target.has_saved_metadata = target.has_descriptive_content();
    *target != before
}

/// Apply a parsed `LightroomCatalog` to matching photos on disk using Aagedal Photo Agent's
/// lossless IPTC/XMP writer (never modifying RAW sensor data; writes `.xmp` sidecars for RAWs
/// and embeds IPTC+XMP for JPEG/PNG/TIFF/WebP).
pub fn apply_lightroom_catalog(
    catalog: &LightroomCatalog,
    opts: &LightroomImportOptions,
    current_folder: Option<&Path>,
    cancel: &AtomicBool,
) -> LightroomApplyReport {
    let kw_by_id: HashMap<i64, &LightroomKeywordNode> =
        catalog.keywords.iter().map(|k| (k.id, k)).collect();

    // Group virtual copies by master_id so their edits can be saved as named EditVersions
    let mut virtual_copies_by_master: HashMap<i64, Vec<&LightroomPhoto>> = HashMap::new();
    let mut masters: Vec<&LightroomPhoto> = Vec::new();
    for p in &catalog.photos {
        if let Some(mid) = p.master_id {
            virtual_copies_by_master.entry(mid).or_default().push(p);
        } else {
            masters.push(p);
        }
    }

    let mut report = LightroomApplyReport::default();

    // Filter target masters
    let mut work: Vec<&LightroomPhoto> = Vec::new();
    for photo in masters {
        if !photo.exists_on_disk {
            if !opts.scope_to_current_folder {
                report.photos_missing += 1;
            }
            continue;
        }
        if opts.scope_to_current_folder {
            let Some(dir) = current_folder else {
                continue;
            };
            if !path_in_folder(&photo.resolved_path, dir) {
                continue;
            }
        }
        work.push(photo);
    }

    report.photos_considered = work.len();

    enum FileResult {
        Updated {
            path: PathBuf,
            develop_applied: bool,
            versions_added: usize,
        },
        Unchanged,
        Cancelled,
        Failed(String),
    }

    let outcomes: Vec<FileResult> = work
        .par_iter()
        .map(|photo| {
            if cancel.load(Ordering::Relaxed) {
                return FileResult::Cancelled;
            }

            let bundle = read_metadata(&photo.resolved_path);
            let mut merged_meta = bundle.metadata.clone();
            let (kw_list, people_list) =
                resolve_photo_keywords_and_people(photo, &kw_by_id, opts);

            let meta_changed = merge_lightroom_metadata(
                &mut merged_meta,
                &photo.metadata,
                &kw_list,
                &people_list,
                opts.merge_mode,
            );

            let mut merged_edits = bundle.edits.clone();
            let mut develop_applied = false;
            let mut versions_added = 0usize;

            if opts.import_develop_edits {
                let overwrite = opts.merge_mode == MetadataImportMergeMode::Overwrite;
                let existing_is_default = merged_edits
                    .as_ref()
                    .is_none_or(|e| e.is_identity());

                if let Some(mut lr_edits) = photo.develop_edits.clone() {
                    if let Some(ref code) = photo.orientation_code {
                        let exif_ori = bundle.technical.orientation.max(1);
                        if let Some((turns, flip_h)) =
                            relative_orientation_from_lightroom(code, exif_ori)
                        {
                            lr_edits.rotation_quarter_turns = turns;
                            lr_edits.flip_horizontal = flip_h;
                            if flip_h {
                                lr_edits.straighten_degrees = -lr_edits.straighten_degrees;
                            }
                        }
                    }
                    if overwrite || existing_is_default {
                        if let Some(ref existing) = merged_edits {
                            lr_edits.versions = existing.versions.clone();
                            lr_edits.redactions = existing.redactions.clone();
                            lr_edits.layers = existing.layers.clone();
                        }
                        if merged_edits.as_ref() != Some(&lr_edits) {
                            merged_edits = Some(lr_edits);
                            develop_applied = true;
                        }
                    }
                } else if let Some(ref code) = photo.orientation_code {
                    // Orientation-only change in Lightroom without other develop sliders
                    let exif_ori = bundle.technical.orientation.max(1);
                    if let Some((turns, flip_h)) =
                        relative_orientation_from_lightroom(code, exif_ori)
                        && (turns != 0 || flip_h)
                        && (overwrite || existing_is_default)
                    {
                        let mut ed = merged_edits.clone().unwrap_or_default();
                        ed.rotation_quarter_turns = turns;
                        ed.flip_horizontal = flip_h;
                        if merged_edits.as_ref() != Some(&ed) {
                            merged_edits = Some(ed);
                            develop_applied = true;
                        }
                    }
                }

                // Import Lightroom Virtual Copies as named EditVersion snapshots on the master
                if let Some(vcopies) = virtual_copies_by_master.get(&photo.lr_id) {
                    let exif_ori = bundle.technical.orientation.max(1);
                    for (idx, vc) in vcopies.iter().enumerate() {
                        let Some(mut vc_edits) = vc.develop_edits.clone() else {
                            continue;
                        };
                        if let Some(ref code) = vc.orientation_code
                            && let Some((turns, flip_h)) =
                                relative_orientation_from_lightroom(code, exif_ori)
                        {
                            vc_edits.rotation_quarter_turns = turns;
                            vc_edits.flip_horizontal = flip_h;
                        }
                        let name = vc
                            .copy_name
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| format!("Lightroom Copy {}", idx + 1));
                        let target_edits = merged_edits.get_or_insert_with(EditSettings::default);
                        let already = target_edits
                            .versions
                            .iter()
                            .any(|v| v.name.eq_ignore_ascii_case(&name));
                        if !already {
                            let next_id = target_edits
                                .versions
                                .iter()
                                .map(|v| v.id)
                                .max()
                                .unwrap_or(0)
                                + 1;
                            vc_edits.versions.clear();
                            if let Ok(json) = serde_json::to_string(&vc_edits) {
                                target_edits.versions.push(crate::edits::EditVersion {
                                    id: next_id,
                                    name,
                                    settings_json: json,
                                });
                                versions_added += 1;
                            }
                        }
                    }
                }
            }

            let edits_changed = develop_applied || versions_added > 0;
            if !meta_changed && !edits_changed {
                return FileResult::Unchanged;
            }

            let edits_to_write = if edits_changed {
                merged_edits.as_ref()
            } else {
                // Pass None when only descriptive metadata changed so existing crs:/apa: edits stay untouched
                None
            };

            match write_metadata(&photo.resolved_path, &merged_meta, edits_to_write) {
                Ok(_) => FileResult::Updated {
                    path: photo.resolved_path.clone(),
                    develop_applied,
                    versions_added,
                },
                Err(err) => FileResult::Failed(format!(
                    "{}: {err}",
                    photo
                        .resolved_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("photo")
                )),
            }
        })
        .collect();

    for outcome in outcomes {
        match outcome {
            FileResult::Updated {
                path,
                develop_applied,
                versions_added,
            } => {
                report.photos_updated += 1;
                if develop_applied {
                    report.develop_edits_applied += 1;
                }
                report.virtual_copies_saved_as_versions += versions_added;
                report.updated_paths.push(path);
            }
            FileResult::Unchanged => report.photos_skipped_unchanged += 1,
            FileResult::Cancelled => report.cancelled = true,
            FileResult::Failed(msg) => {
                report.photos_failed += 1;
                if report.errors.len() < 25 {
                    report.errors.push(msg);
                }
            }
        }
    }

    report
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    fn unique_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "apa-lr-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zlib_lr_blob(text: &str) -> Vec<u8> {
        let mut out = (text.len() as u32).to_be_bytes().to_vec();
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(text.as_bytes()).unwrap();
        out.extend(enc.finish().unwrap());
        out
    }

    fn create_sample_lrcat(catalog_path: &Path, photo_root: &Path) {
        let conn = Connection::open(catalog_path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE Adobe_variablesTable (name TEXT, value TEXT);
            CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, absolutePath TEXT, name TEXT, relativePathFromCatalog TEXT);
            CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, rootFolder INTEGER, pathFromRoot TEXT);
            CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, baseName TEXT, extension TEXT, folder INTEGER);
            CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, rootFile INTEGER, masterImage INTEGER, copyName TEXT, captureTime TEXT, rating REAL, pick REAL, colorLabels TEXT, orientation TEXT);
            CREATE TABLE AgLibraryIPTC (image INTEGER, caption TEXT, copyright TEXT);
            CREATE TABLE AgHarvestedIptcMetadata (image INTEGER, creatorRef INTEGER, locationRef INTEGER, cityRef INTEGER, stateRef INTEGER, countryRef INTEGER, isoCountryCodeRef INTEGER);
            CREATE TABLE AgInternedIptcCreator (id_local INTEGER PRIMARY KEY, value TEXT);
            CREATE TABLE AgInternedIptcLocation (id_local INTEGER PRIMARY KEY, value TEXT);
            CREATE TABLE AgInternedIptcCity (id_local INTEGER PRIMARY KEY, value TEXT);
            CREATE TABLE AgInternedIptcState (id_local INTEGER PRIMARY KEY, value TEXT);
            CREATE TABLE AgInternedIptcCountry (id_local INTEGER PRIMARY KEY, value TEXT);
            CREATE TABLE AgInternedIptcIsoCountryCode (id_local INTEGER PRIMARY KEY, value TEXT);
            CREATE TABLE AgHarvestedExifMetadata (image INTEGER, gpsLatitude REAL, gpsLongitude REAL, hasGPS INTEGER);
            CREATE TABLE Adobe_AdditionalMetadata (image INTEGER, xmp BLOB);
            CREATE TABLE Adobe_imageDevelopSettings (image INTEGER, hasDevelopAdjustmentsEx INTEGER, croppedWidth TEXT, text BLOB);
            CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, name TEXT, parent INTEGER, includeOnExport INTEGER, includeParents INTEGER, includeSynonyms INTEGER, keywordType TEXT);
            CREATE TABLE AgLibraryKeywordSynonym (id_local INTEGER PRIMARY KEY, keyword INTEGER, name TEXT);
            CREATE TABLE AgLibraryKeywordImage (id_local INTEGER PRIMARY KEY, image INTEGER, tag INTEGER);
            ",
        )
        .unwrap();

        conn.execute(
            "INSERT INTO Adobe_variablesTable VALUES ('Adobe_storeProviderID', 'UUID-TEST-1234')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryRootFolder VALUES (1, ?1, 'Photos', NULL)",
            [photo_root.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute("INSERT INTO AgLibraryFolder VALUES (10, 1, 'Day1/')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryFile VALUES (100, 'IMG_0001', 'CR3', 10)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryFile VALUES (101, 'MISSING_0002', 'NEF', 10)",
            [],
        )
        .unwrap();

        // Master photo + virtual copy + missing photo
        conn.execute(
            "INSERT INTO Adobe_images VALUES (1000, 100, NULL, NULL, '2026-08-14T16:20:05', 4.0, 1.0, 'Green', 'BC')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO Adobe_images VALUES (1001, 100, 1000, 'B&W Print', '2026-08-14T16:20:05', 5.0, 0.0, 'Purple', 'AB')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO Adobe_images VALUES (1002, 101, NULL, NULL, '2026-08-14T17:00:00', 0.0, -1.0, 'Red', 'AB')",
            [],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO AgLibraryIPTC VALUES (1000, 'Skier crossing finish line in Oslo', '© 2026 Press Agency')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO AgInternedIptcCreator VALUES (1, 'Jane Doe')", [])
            .unwrap();
        conn.execute("INSERT INTO AgInternedIptcCity VALUES (2, 'Oslo')", [])
            .unwrap();
        conn.execute("INSERT INTO AgInternedIptcCountry VALUES (3, 'Norway')", [])
            .unwrap();
        conn.execute("INSERT INTO AgInternedIptcIsoCountryCode VALUES (4, 'NOR')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO AgHarvestedIptcMetadata VALUES (1000, 1, NULL, 2, NULL, 3, 4)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgHarvestedExifMetadata VALUES (1000, 59.9139, 10.7522, 1)",
            [],
        )
        .unwrap();

        // Compressed AdditionalMetadata XMP with Headline & Credit
        let add_xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    photoshop:Headline="Winter Cup Finals"
    photoshop:Credit="Nordic Wire"/>
 </rdf:RDF>
</x:xmpmeta>"#;
        conn.execute(
            "INSERT INTO Adobe_AdditionalMetadata VALUES (1000, ?1)",
            [zlib_lr_blob(add_xmp)],
        )
        .unwrap();

        // Develop settings (Lua table, zlib compressed) for master & virtual copy
        let dev_master = r#"s = {
            WhiteBalance = "Custom",
            Temperature = 6500,
            AsShotTemperature = 5500,
            Tint = 15,
            AsShotTint = 0,
            Exposure2012 = 0.75,
            Highlights2012 = -45,
            Shadows2012 = 30,
            HasCrop = true,
            CropLeft = 0.1,
            CropTop = 0.05,
            CropRight = 0.9,
            CropBottom = 0.95,
            CropAngle = -1.5,
            ToneCurvePV2012 = { 0, 0, 128, 140, 255, 255 },
        }"#;
        let dev_vc = r#"s = {
            ConvertToGrayscale = true,
            Contrast2012 = 35,
            GrainAmount = 25,
        }"#;
        conn.execute(
            "INSERT INTO Adobe_imageDevelopSettings VALUES (1000, 1, '4000', ?1)",
            [zlib_lr_blob(dev_master)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO Adobe_imageDevelopSettings VALUES (1001, 1, 'uncropped', ?1)",
            [dev_vc],
        )
        .unwrap();

        // Keyword hierarchy: [Sports] (non-exportable) -> Skiing (synonym: Alpine); People -> Ada Lovelace (person)
        conn.execute(
            "INSERT INTO AgLibraryKeyword VALUES (1, NULL, NULL, 1, 1, 1, NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryKeyword VALUES (2, 'Sports', 1, 0, 1, 1, NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryKeyword VALUES (3, 'Skiing', 2, 1, 1, 1, NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryKeyword VALUES (4, 'Ada Lovelace', 1, 1, 1, 1, 'person')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryKeywordSynonym VALUES (1, 3, 'Alpine')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO AgLibraryKeywordImage VALUES (1, 1000, 3)", [])
            .unwrap();
        conn.execute("INSERT INTO AgLibraryKeywordImage VALUES (2, 1000, 4)", [])
            .unwrap();
    }

    #[test]
    fn parse_lua_develop_handles_wb_crop_curves_and_as_shot_guard() {
        // As Shot must NOT invent a spurious WB shift from absolute Temperature
        let as_shot = r#"s = { WhiteBalance = "As Shot", Temperature = 5400, Tint = 8, Exposure2012 = 0.5 }"#;
        let ed = parse_lightroom_develop_lua(as_shot).expect("parsed edits");
        assert!((ed.exposure - 0.5).abs() < 1e-4);
        assert!(ed.temperature.abs() < 1e-4, "expected 0 temp for As Shot, got {}", ed.temperature);
        assert!(ed.tint.abs() < 1e-4, "expected 0 tint for As Shot, got {}", ed.tint);

        // Custom WB with AsShotTemperature computes mired delta accurately
        let custom = r#"s = { WhiteBalance = "Custom", Temperature = 6500, AsShotTemperature = 5500, Tint = 15, AsShotTint = 0, Highlights2012 = -40 }"#;
        let ed2 = parse_lightroom_develop_lua(custom).expect("parsed custom edits");
        assert!(ed2.temperature > 15.0 && ed2.temperature < 25.0);
        assert!((ed2.tint - 10.0).abs() < 0.1);
        assert!((ed2.highlights - (-40.0)).abs() < 0.1);
    }

    #[test]
    fn orientation_matrix_matches_lightroom_codes() {
        assert_eq!(relative_orientation_from_lightroom("AB", 1), Some((0, false)));
        assert_eq!(relative_orientation_from_lightroom("BC", 1), Some((1, false)));
        assert_eq!(relative_orientation_from_lightroom("CD", 1), Some((2, false)));
        assert_eq!(relative_orientation_from_lightroom("DA", 1), Some((3, false)));
        assert_eq!(relative_orientation_from_lightroom("BA", 1), Some((0, true)));
        // When EXIF already is 6 (90 CW = BC), LR "BC" means zero delta
        assert_eq!(relative_orientation_from_lightroom("BC", 6), Some((0, false)));
    }

    #[test]
    fn end_to_end_lrcat_read_preview_and_apply_to_raw_xmp() {
        let dir = unique_test_dir("e2e");
        let photo_root = dir.join("Photos");
        let day1 = photo_root.join("Day1");
        std::fs::create_dir_all(&day1).unwrap();
        let raw_file = day1.join("IMG_0001.CR3");
        // Write a tiny placeholder RAW file; write_metadata strictly writes adjacent .xmp sidecar for RAWs
        std::fs::write(&raw_file, b"DUMMY_RAW_BYTES").unwrap();

        let catalog_path = dir.join("Editorial.lrcat");
        create_sample_lrcat(&catalog_path, &photo_root);

        let catalog = read_lightroom_catalog(&catalog_path).expect("read catalog");
        assert_eq!(catalog.catalog_id.as_deref(), Some("uuid-test-1234"));
        assert_eq!(catalog.roots.len(), 1);
        assert!(catalog.roots[0].exists_on_disk);
        assert_eq!(catalog.keywords.len(), 3);

        let preview = build_lightroom_preview(&catalog, Some(&day1));
        assert_eq!(preview.total_master_photos, 2);
        assert_eq!(preview.matched_on_disk, 1);
        assert_eq!(preview.missing_on_disk, 1);
        assert_eq!(preview.virtual_copies, 1);
        assert_eq!(preview.in_current_folder, 1);
        assert_eq!(preview.rated_count, 1);
        assert_eq!(preview.picks_count, 1);
        assert_eq!(preview.rejected_count, 1);
        assert_eq!(preview.person_keyword_nodes, 1);

        // Structured keyword list conversion preserves non-exportable & synonyms
        let kw_list = build_structured_keyword_list(&catalog).expect("kw list");
        assert_eq!(kw_list.count_nodes(), 3);
        let sports = kw_list
            .nodes
            .iter()
            .find(|n| n.name == "Sports")
            .expect("Sports category");
        assert!(sports.non_exportable);
        assert_eq!(sports.children[0].name, "Skiing");
        assert_eq!(sports.children[0].synonyms, vec!["Alpine"]);

        // Apply with develop edits + synonyms enabled
        let opts = LightroomImportOptions {
            merge_mode: MetadataImportMergeMode::FillEmpty,
            import_keywords_tree: true,
            map_person_keywords_to_persons_shown: true,
            include_parent_keywords: true,
            include_keyword_synonyms: true,
            import_develop_edits: true,
            add_roots_to_favorites: true,
            scope_to_current_folder: false,
        };
        let cancel = AtomicBool::new(false);
        let report = apply_lightroom_catalog(&catalog, &opts, Some(&day1), &cancel);
        assert_eq!(report.photos_updated, 1);
        assert_eq!(report.photos_missing, 1);
        assert_eq!(report.photos_failed, 0);
        assert_eq!(report.develop_edits_applied, 1);
        assert_eq!(report.virtual_copies_saved_as_versions, 1);

        // Read back the written XMP sidecar and verify everything round-tripped cleanly
        let xmp_path = raw_file.with_extension("xmp");
        assert!(xmp_path.exists(), "expected adjacent .xmp sidecar");
        let bundle = read_metadata(&raw_file);
        assert_eq!(bundle.metadata.rating, 4);
        assert_eq!(bundle.metadata.color_label, ColorLabel::Green);
        assert_eq!(bundle.metadata.headline, "Winter Cup Finals");
        assert_eq!(bundle.metadata.credit, "Nordic Wire");
        assert_eq!(bundle.metadata.description, "Skier crossing finish line in Oslo");
        assert_eq!(bundle.metadata.copyright, "© 2026 Press Agency");
        assert_eq!(bundle.metadata.creators, vec!["Jane Doe"]);
        assert_eq!(bundle.metadata.location_created.city, "Oslo");
        assert_eq!(bundle.metadata.location_created.country, "Norway");
        assert_eq!(bundle.metadata.location_created.country_code, "NOR");
        assert!(bundle.metadata.gps_latitude.is_some());
        assert!(bundle.metadata.keywords.iter().any(|k| k == "Skiing"));
        assert!(bundle.metadata.keywords.iter().any(|k| k == "Alpine"));
        assert!(!bundle.metadata.keywords.iter().any(|k| k == "Sports")); // non-exportable skipped!
        assert!(bundle.metadata.person_shown.iter().any(|p| p == "Ada Lovelace"));

        let edits = bundle.edits.expect("develop edits saved to XMP");
        assert!((edits.exposure - 0.75).abs() < 1e-2);
        assert!((edits.highlights - (-45.0)).abs() < 1.0);
        assert_eq!(edits.rotation_quarter_turns, 1); // BC from EXIF 1
        assert!((edits.crop.x - 0.1).abs() < 1e-3);
        assert_eq!(edits.versions.len(), 1);
        assert_eq!(edits.versions[0].name, "B&W Print");

        // Re-running in FillEmpty mode should be idempotent (0 updates)
        let report2 = apply_lightroom_catalog(&catalog, &opts, Some(&day1), &cancel);
        assert_eq!(report2.photos_updated, 0);
        assert_eq!(report2.photos_skipped_unchanged, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_root_fallback_lock_warning_and_merge_modes_work() {
        let dir = unique_test_dir("rel-lock");
        let photo_root = dir.join("MovedPhotos");
        let sub = photo_root.join("Day1");
        std::fs::create_dir_all(&sub).unwrap();
        let raw_file = sub.join("IMG_0001.CR3");
        std::fs::write(&raw_file, b"DUMMY_RAW_BYTES").unwrap();

        let catalog_path = dir.join("Portable.lrcat");
        // Seed catalog with a non-existent absolutePath, then update relativePathFromCatalog
        create_sample_lrcat(&catalog_path, Path::new("/nonexistent/old/drive/Photos"));
        {
            let conn = Connection::open(&catalog_path).unwrap();
            conn.execute(
                "UPDATE AgLibraryRootFolder SET relativePathFromCatalog = 'MovedPhotos' WHERE id_local = 1",
                [],
            )
            .unwrap();
        }
        // Create .lock sibling to simulate Lightroom Classic currently open
        let lock_path = sibling_with_suffix(&catalog_path, ".lock");
        std::fs::write(&lock_path, b"locked").unwrap();

        let catalog = read_lightroom_catalog(&catalog_path).expect("read catalog with fallback");
        assert!(catalog.is_locked);
        assert!(catalog.warnings.iter().any(|w| w.contains(".lock")));
        assert!(catalog.roots[0].exists_on_disk);
        let preview = build_lightroom_preview(&catalog, Some(&sub));
        assert_eq!(preview.matched_on_disk, 1);
        assert_eq!(preview.in_current_folder, 1);

        // Pre-populate existing caption & headline on photo
        let mut existing = PhotoMetadata::default();
        existing.headline = "Original Wire Headline".to_string();
        existing.description = "Existing editorial caption".to_string();
        write_metadata(&raw_file, &existing, None).unwrap();

        // AppendTagsOnly must preserve existing headline/description while adding keywords & people
        let opts_tags = LightroomImportOptions {
            merge_mode: MetadataImportMergeMode::AppendTagsOnly,
            include_keyword_synonyms: false,
            import_develop_edits: false,
            scope_to_current_folder: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let rep = apply_lightroom_catalog(&catalog, &opts_tags, Some(&sub), &cancel);
        assert_eq!(rep.photos_updated, 1);
        let after_tags = read_metadata(&raw_file);
        assert_eq!(after_tags.metadata.headline, "Original Wire Headline");
        assert_eq!(after_tags.metadata.description, "Existing editorial caption");
        assert!(after_tags.metadata.keywords.iter().any(|k| k == "Skiing"));
        assert!(after_tags.metadata.person_shown.iter().any(|p| p == "Ada Lovelace"));

        // Overwrite replaces existing caption/headline with Lightroom values
        let opts_over = LightroomImportOptions {
            merge_mode: MetadataImportMergeMode::Overwrite,
            import_develop_edits: false,
            scope_to_current_folder: true,
            ..Default::default()
        };
        let rep2 = apply_lightroom_catalog(&catalog, &opts_over, Some(&sub), &cancel);
        assert_eq!(rep2.photos_updated, 1);
        let after_over = read_metadata(&raw_file);
        assert_eq!(after_over.metadata.headline, "Winter Cup Finals");
        assert_eq!(
            after_over.metadata.description,
            "Skier crossing finish line in Oslo"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
