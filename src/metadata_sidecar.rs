//! SwiftUI's per-photo metadata sidecar, `<folder>/.photo_metadata/<filename>.meta.json`
//! (`Models/MetadataSidecar.swift`, `Services/MetadataSidecarService.swift`).
//!
//! The file can be the only copy of edits that are not yet written to the image
//! (`pendingChanges`), so this app never replaces it wholesale:
//! - Every key it does not model is kept as is. That includes `metadata`,
//!   `imageMetadataSnapshot` and `history`, which pass through as raw JSON until a typed model
//!   lands.
//! - [`modify`] reads, mutates and atomically rewrites the file while holding the photo's
//!   cross-process reservation, the same lock SwiftUI takes.
//! - A file that cannot be parsed is moved aside as `<name>.corrupt.<ISO>`, as SwiftUI does,
//!   instead of being overwritten.
//! - A file with a newer schema is read-only.
//! - A file whose `sourceFile` names another photo is left alone.
//! - Files are never deleted.
//!
//! Output matches SwiftUI's encoder (`.prettyPrinted, .sortedKeys`, ISO-8601 dates): two-space
//! indent, `"key" : value`, keys sorted, `/` escaped.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const DIRECTORY_NAME: &str = ".photo_metadata";
pub const CURRENT_SCHEMA_VERSION: i64 = 1;
/// SwiftUI `MetadataSidecar.historyLimit`.
pub const HISTORY_LIMIT: usize = 20;
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// SwiftUI `MetadataSidecar`. Unknown keys live in `extra` and are written back unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSidecar {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<i64>,
    /// The legacy key SwiftUI 2.x requires. Written alongside `schemaVersion`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    #[serde(default)]
    pub source_file: String,
    /// ISO-8601, kept verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub pending_changes: bool,
    /// SwiftUI `IPTCMetadata` (camelCase keys), passed through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_metadata_snapshot: Option<Value>,
    /// SwiftUI `MetadataHistoryEntry` values, passed through.
    #[serde(default)]
    pub history: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation_draft: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable_provenance: Option<SidecarVariableProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_memo_transcript: Option<VoiceMemoTranscriptRecord>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl MetadataSidecar {
    /// A new sidecar for `filename`, shaped like the ones SwiftUI writes.
    pub fn new(filename: &str) -> Self {
        Self {
            schema_version: Some(CURRENT_SCHEMA_VERSION),
            version: Some(CURRENT_SCHEMA_VERSION),
            source_file: filename.to_string(),
            last_modified: Some(iso8601_now()),
            pending_changes: false,
            metadata: None,
            image_metadata_snapshot: None,
            history: Vec::new(),
            orientation_draft: None,
            variable_provenance: None,
            voice_memo_transcript: None,
            extra: Map::new(),
        }
    }

    /// `schemaVersion`, else `version`, else 1 (SwiftUI's decoder).
    pub fn effective_schema_version(&self) -> i64 {
        self.schema_version.or(self.version).unwrap_or(1)
    }

    /// An older Rust build wrote `{"schema_version", "variable_provenance"}` with snake_case
    /// keys. The provenance comes back as raw JSON for the caller to convert; the legacy keys
    /// are dropped so the next write is SwiftUI-shaped.
    pub fn take_legacy_rust_provenance(&mut self) -> Option<Value> {
        let legacy = self.extra.remove("variable_provenance");
        if legacy.is_some() {
            self.extra.remove("schema_version");
        }
        legacy
    }
}

/// SwiftUI `MetadataVariableProvenance`, as persisted. Offsets are UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarVariableProvenance {
    #[serde(default = "one")]
    pub schema_version: i64,
    /// Keyed by SwiftUI `MetadataFieldID` raw value (`title`, `description`, …).
    #[serde(default)]
    pub fields: BTreeMap<String, SidecarFieldProvenance>,
    #[serde(default)]
    pub history_snapshots: Vec<SidecarProvenanceHistoryEntry>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn one() -> i64 {
    1
}

/// SwiftUI `FieldVariableProvenance`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarFieldProvenance {
    #[serde(default)]
    pub last_resolved_text: String,
    #[serde(default)]
    pub spans: Vec<SidecarProvenanceSpan>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// SwiftUI `VariableProvenanceSpan`. `location`/`length` are UTF-16 units; `id` is a UUID.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarProvenanceSpan {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub location: i64,
    #[serde(default)]
    pub length: i64,
    #[serde(default)]
    pub variable_token: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    #[serde(default)]
    pub has_custom_affixes: bool,
    #[serde(default)]
    pub resolved_value: String,
    #[serde(default)]
    pub rendered_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_coordinate: Option<SidecarCoordinate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_name: Option<String>,
    /// ISO-8601 (whole seconds).
    #[serde(default)]
    pub resolved_at: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SidecarCoordinate {
    pub latitude: f64,
    pub longitude: f64,
}

/// SwiftUI `VariableProvenanceHistoryEntry`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarProvenanceHistoryEntry {
    #[serde(default)]
    pub id: String,
    /// ISO-8601.
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub field_key: String,
    #[serde(default)]
    pub previous_text: String,
    #[serde(default)]
    pub previous_provenance: SidecarFieldProvenance,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// SwiftUI `VoiceMemoTranscriptRecord`: review state for one exact voice memo revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceMemoTranscriptRecord {
    #[serde(default = "one")]
    pub schema_version: i64,
    #[serde(default)]
    pub source_image_filename: String,
    #[serde(default)]
    pub source_memo_filename: String,
    #[serde(default)]
    pub memo_byte_count: i64,
    #[serde(rename = "memoSHA256", default)]
    pub memo_sha256: String,
    #[serde(default)]
    pub association_profile_identifier: String,
    #[serde(default)]
    pub locale_identifier: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub provider_model: String,
    /// ISO-8601.
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub generated_text: String,
    #[serde(default)]
    pub reviewed_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whisper_provenance: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Why a sidecar could not be read or written.
#[derive(Debug)]
pub enum SidecarError {
    /// The photo path has no folder or file name.
    InvalidPath,
    /// Another process holds the photo's reservation.
    Busy(crate::reservation_lock::ReservationError),
    /// Written by a newer SwiftUI version; read-only here.
    NewerSchema(i64),
    /// `sourceFile` names another photo.
    Foreign(String),
    /// Valid JSON this app cannot model (for example a field of an unexpected type). SwiftUI
    /// may still read it, so it is left alone rather than quarantined.
    Unsupported(String),
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl std::fmt::Display for SidecarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPath => f.write_str(tr!("The photo path has no metadata sidecar location.")),
            Self::Busy(e) => write!(f, "{e}"),
            Self::NewerSchema(v) => f.write_str(&tr!(
                "This photo's metadata sidecar was written by a newer Photo Agent (schema %lld) and is read-only here.",
                v
            )),
            Self::Foreign(name) => f.write_str(&tr!("The metadata sidecar belongs to %@.", name)),
            Self::Unsupported(e) => f.write_str(&tr!(
                "This photo's metadata sidecar has content this app cannot edit safely (%@).",
                e
            )),
            Self::Io(e) => write!(f, "{e}"),
            Self::Json(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SidecarError {}

impl From<std::io::Error> for SidecarError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// `<folder>/.photo_metadata/<full filename>.meta.json`.
pub fn sidecar_path(photo: &Path) -> Option<PathBuf> {
    let folder = photo.parent()?;
    let name = photo.file_name()?.to_str()?;
    Some(folder.join(DIRECTORY_NAME).join(format!("{name}.meta.json")))
}

/// The legacy `<basename>.meta.json` name (read fallback only).
pub fn legacy_sidecar_path(photo: &Path) -> Option<PathBuf> {
    let folder = photo.parent()?;
    let stem = photo.file_stem()?.to_str()?;
    Some(folder.join(DIRECTORY_NAME).join(format!("{stem}.meta.json")))
}

fn photo_filename(photo: &Path) -> Option<String> {
    photo.file_name()?.to_str().map(str::to_string)
}

/// Whether `source_file` names this photo (NFC, case-insensitive, like SwiftUI's lookups).
fn belongs_to(sidecar: &MetadataSidecar, filename: &str) -> bool {
    let key = crate::reservation_lock::normalize_key_component;
    sidecar.source_file.is_empty() || key(&sidecar.source_file) == key(filename)
}

enum Read {
    Missing,
    Parsed(MetadataSidecar),
    /// A JSON object that does not fit the model.
    Unsupported(String),
    /// Not a JSON object at all; SwiftUI quarantines these too.
    Unreadable,
}

fn read_at(path: &Path) -> std::io::Result<Read> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Read::Missing),
        Err(e) => return Err(e),
    };
    let value = match serde_json::from_slice::<Value>(&bytes) {
        Ok(value @ Value::Object(_)) => value,
        _ => return Ok(Read::Unreadable),
    };
    Ok(match serde_json::from_value::<MetadataSidecar>(value) {
        Ok(sidecar) => Read::Parsed(sidecar),
        Err(e) => Read::Unsupported(e.to_string()),
    })
}

/// Reads the photo's sidecar without locking. `Ok(None)` when there is none, it cannot be
/// parsed, or it belongs to another photo.
pub fn load(photo: &Path) -> Result<Option<MetadataSidecar>, SidecarError> {
    let filename = photo_filename(photo).ok_or(SidecarError::InvalidPath)?;
    match read_at(&sidecar_path(photo).ok_or(SidecarError::InvalidPath)?)? {
        Read::Missing => {}
        Read::Unreadable | Read::Unsupported(_) => return Ok(None),
        Read::Parsed(sidecar) => {
            if sidecar.effective_schema_version() > CURRENT_SCHEMA_VERSION {
                return Err(SidecarError::NewerSchema(sidecar.effective_schema_version()));
            }
            return Ok(belongs_to(&sidecar, &filename).then_some(sidecar));
        }
    }
    Ok(read_legacy(photo, &filename)?)
}

/// The legacy `<basename>.meta.json`, when it is readable and describes this photo (a RAW and
/// its JPEG share the basename).
fn read_legacy(photo: &Path, filename: &str) -> std::io::Result<Option<MetadataSidecar>> {
    let Some(path) = legacy_sidecar_path(photo) else { return Ok(None) };
    if Some(&path) == sidecar_path(photo).as_ref() {
        return Ok(None);
    }
    Ok(match read_at(&path)? {
        Read::Parsed(sidecar)
            if sidecar.effective_schema_version() <= CURRENT_SCHEMA_VERSION
                && belongs_to(&sidecar, filename) =>
        {
            Some(sidecar)
        }
        _ => None,
    })
}

/// How a rewrite treats `lastModified` (SwiftUI `MetadataSidecarService.saveSidecar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stamp {
    /// A metadata save: `lastModified` becomes now.
    Now,
    /// An extension-only update (voice-memo transcript, variable provenance): an existing
    /// sidecar keeps its `lastModified`; a new one gets now.
    PreserveExisting,
}

/// Reads, mutates and atomically rewrites the photo's sidecar under its reservation. A missing
/// sidecar starts as [`MetadataSidecar::new`]; nothing is written when `mutate` leaves it
/// unchanged. A change stamps `lastModified` with now, like every SwiftUI metadata save.
pub fn modify<R>(
    photo: &Path,
    mutate: impl FnOnce(&mut MetadataSidecar) -> R,
) -> Result<R, SidecarError> {
    let _lease = crate::reservation_lock::acquire_photo_waiting(photo, LOCK_TIMEOUT)
        .map_err(SidecarError::Busy)?;
    modify_reserved(photo, mutate, Stamp::Now)
}

/// [`modify`] for extension-only updates (the voice-memo transcript, variable provenance):
/// SwiftUI keeps an existing sidecar's `lastModified` for these, so they never look like a
/// newer metadata edit.
pub fn modify_extension<R>(
    photo: &Path,
    mutate: impl FnOnce(&mut MetadataSidecar) -> R,
) -> Result<R, SidecarError> {
    let _lease = crate::reservation_lock::acquire_photo_waiting(photo, LOCK_TIMEOUT)
        .map_err(SidecarError::Busy)?;
    modify_reserved(photo, mutate, Stamp::PreserveExisting)
}

/// [`modify`] for a caller that already holds the photo's reservation, such as a metadata
/// write that updates the sidecar after the image file. `flock` on a second descriptor is not
/// re-entrant, so taking the reservation again here would wait on this process's own lock.
pub fn modify_under<R>(
    lease: &crate::reservation_lock::ReservationLease,
    photo: &Path,
    mutate: impl FnOnce(&mut MetadataSidecar) -> R,
) -> Result<R, SidecarError> {
    if !lease.covers_photo(photo) {
        return Err(SidecarError::Busy(
            crate::reservation_lock::ReservationError::Unavailable,
        ));
    }
    modify_reserved(photo, mutate, Stamp::Now)
}

fn modify_reserved<R>(
    photo: &Path,
    mutate: impl FnOnce(&mut MetadataSidecar) -> R,
    stamp: Stamp,
) -> Result<R, SidecarError> {
    let filename = photo_filename(photo).ok_or(SidecarError::InvalidPath)?;
    let path = sidecar_path(photo).ok_or(SidecarError::InvalidPath)?;

    let mut sidecar = match read_at(&path)? {
        Read::Parsed(sidecar) => sidecar,
        Read::Unsupported(e) => return Err(SidecarError::Unsupported(e)),
        Read::Unreadable => {
            quarantine(&path)?;
            MetadataSidecar::new(&filename)
        }
        Read::Missing => read_legacy(photo, &filename)?
            .unwrap_or_else(|| MetadataSidecar::new(&filename)),
    };
    if sidecar.effective_schema_version() > CURRENT_SCHEMA_VERSION {
        return Err(SidecarError::NewerSchema(sidecar.effective_schema_version()));
    }
    if !belongs_to(&sidecar, &filename) {
        return Err(SidecarError::Foreign(sidecar.source_file.clone()));
    }
    let existed = path.exists();
    // SwiftUI always writes both version keys at the current version. Compare against the
    // file as it would be written so that filling in a legacy file's missing key alone (107 of
    // 401 real sidecars have only `version`) never counts as a change: a no-op must not
    // rewrite or re-stamp SwiftUI's file.
    let stamp_versions = |s: &mut MetadataSidecar| {
        s.schema_version = Some(CURRENT_SCHEMA_VERSION);
        s.version = Some(CURRENT_SCHEMA_VERSION);
    };
    let before = {
        let mut normalized = sidecar.clone();
        stamp_versions(&mut normalized);
        serde_json::to_value(&normalized).map_err(SidecarError::Json)?
    };
    let previous_modified = sidecar.last_modified.clone();
    let result = mutate(&mut sidecar);
    if sidecar.source_file.is_empty() {
        sidecar.source_file = filename;
    }
    stamp_versions(&mut sidecar);
    let after = serde_json::to_value(&sidecar).map_err(SidecarError::Json)?;
    if existed && after == before {
        return Ok(result);
    }
    if !existed && sidecar_is_blank(&sidecar) {
        return Ok(result);
    }
    sidecar.last_modified = match stamp {
        Stamp::PreserveExisting if existed => previous_modified,
        _ => Some(iso8601_now()),
    };
    let after = serde_json::to_value(&sidecar).map_err(SidecarError::Json)?;
    write_atomically(&path, &to_swift_json(&after))?;
    Ok(result)
}

/// A new sidecar that would hold nothing worth a file.
fn sidecar_is_blank(sidecar: &MetadataSidecar) -> bool {
    !sidecar.pending_changes
        && sidecar.metadata.is_none()
        && sidecar.image_metadata_snapshot.is_none()
        && sidecar.history.is_empty()
        && sidecar.orientation_draft.is_none()
        && sidecar.variable_provenance.is_none()
        && sidecar.voice_memo_transcript.is_none()
        && sidecar.extra.is_empty()
}

/// Moves an unreadable sidecar aside as `<name>.corrupt.<YYYY-MM-DDTHH-MM-SSZ>`.
fn quarantine(path: &Path) -> std::io::Result<PathBuf> {
    let stamp = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%SZ");
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("sidecar.meta.json");
    let mut target = path.with_file_name(format!("{name}.corrupt.{stamp}"));
    let mut n = 1;
    while target.exists() {
        target = path.with_file_name(format!("{name}.corrupt.{stamp}-{n}"));
        n += 1;
    }
    std::fs::rename(path, &target)?;
    Ok(target)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no parent"))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("sidecar");
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// ISO-8601 with whole seconds, like Foundation's `.iso8601` strategy.
pub fn iso8601(unix_seconds: i64) -> String {
    chrono::DateTime::from_timestamp(unix_seconds, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn iso8601_now() -> String {
    iso8601(chrono::Utc::now().timestamp())
}

/// Parses Foundation's `.iso8601` dates (fractional seconds tolerated).
pub fn parse_iso8601(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text.trim()).ok().map(|d| d.timestamp())
}

/// Serializes like SwiftUI's `JSONEncoder` with `.prettyPrinted, .sortedKeys`.
pub fn to_swift_json(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_value(&mut out, value, 0);
    out
}

fn write_value(out: &mut Vec<u8>, value: &Value, depth: usize) {
    let indent = |out: &mut Vec<u8>, depth: usize| out.extend(std::iter::repeat_n(b' ', depth * 2));
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Number(n) => out.extend_from_slice(n.to_string().as_bytes()),
        Value::String(s) => write_string(out, s),
        Value::Array(items) if items.is_empty() => out.extend_from_slice(b"[\n\n"),
        Value::Array(items) => {
            out.extend_from_slice(b"[\n");
            for (i, item) in items.iter().enumerate() {
                indent(out, depth + 1);
                write_value(out, item, depth + 1);
                if i + 1 < items.len() {
                    out.push(b',');
                }
                out.push(b'\n');
            }
            indent(out, depth);
            out.push(b']');
        }
        Value::Object(map) if map.is_empty() => out.extend_from_slice(b"{\n\n"),
        Value::Object(map) => {
            out.extend_from_slice(b"{\n");
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (i, key) in keys.iter().enumerate() {
                indent(out, depth + 1);
                write_string(out, key);
                out.extend_from_slice(b" : ");
                write_value(out, &map[*key], depth + 1);
                if i + 1 < keys.len() {
                    out.push(b',');
                }
                out.push(b'\n');
            }
            indent(out, depth);
            out.push(b'}');
        }
    }
    // Empty containers: Foundation prints the opening line, a blank line and the closing
    // bracket at the current indent.
    if let Value::Array(items) = value
        && items.is_empty()
    {
        indent(out, depth);
        out.push(b']');
    }
    if let Value::Object(map) = value
        && map.is_empty()
    {
        indent(out, depth);
        out.push(b'}');
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    out.push(b'"');
    for c in s.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '/' => out.extend_from_slice(b"\\/"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            '\u{08}' => out.extend_from_slice(b"\\b"),
            '\u{0c}' => out.extend_from_slice(b"\\f"),
            c if (c as u32) < 0x20 => out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes()),
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out.push(b'"');
}

/// A random UUID in Foundation's `UUID().uuidString` form (uppercase, version 4).
pub fn new_uuid_string() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let state = std::collections::hash_map::RandomState::new();
    let mut bytes = [0u8; 16];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        let mut h = state.build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        h.write_usize(i);
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    format_uuid(bytes)
}

/// A stable UUID derived from `seed`, for ids written by older builds that are not UUIDs.
pub fn uuid_from_seed(seed: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut bytes = [0u8; 16];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        #[allow(deprecated)]
        let mut h = std::hash::SipHasher::new_with_keys(0x5157_4946_5455_4944, i as u64);
        seed.hash(&mut h);
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    format_uuid(bytes)
}

fn format_uuid(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// Whether `text` is a UUID string Foundation's `UUID(uuidString:)` accepts.
pub fn is_uuid_string(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(g, n)| {
            g.len() == n && g.chars().all(|c| c.is_ascii_hexdigit())
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn temp_folder(tag: &str) -> PathBuf {
        let dir = crate::dictation::real_temp_dir()
            .join(format!("apa-sidecar-{tag}-{}-{}", std::process::id(), new_uuid_string()));
        std::fs::create_dir_all(dir.join(DIRECTORY_NAME)).unwrap();
        dir
    }

    /// A SwiftUI sidecar with every key this app does not model.
    pub(crate) const SWIFT_FIXTURE: &str = r#"{
  "history" : [
    {
      "eventID" : "4F2CFDF3-8165-40B7-89CC-15E3263F3641",
      "fieldID" : "description",
      "fieldName" : "Description",
      "newValueSummary" : "21 characters",
      "timestamp" : "2026-10-02T21:35:37Z",
      "valueStorage" : "summarized"
    }
  ],
  "imageMetadataSnapshot" : {
    "keywords" : [
      "a\/b"
    ],
    "title" : "Old"
  },
  "lastModified" : "2026-12-18T00:25:42Z",
  "metadata" : {
    "description" : "Pending caption",
    "futureField" : {
      "x" : 1
    },
    "keywords" : [
      "2026-10-04_TRA_001"
    ],
    "personShown" : [
      "Jonas Gahr Støre"
    ],
    "title" : "New"
  },
  "pendingChanges" : true,
  "schemaVersion" : 1,
  "someFutureKey" : "kept",
  "sourceFile" : "IMG_1.jpg",
  "version" : 1,
  "voiceMemoTranscript" : {
    "associationProfileIdentifier" : "sony-dual-card-exact-capture-v1",
    "generatedAt" : "2026-10-04T18:15:59Z",
    "generatedText" : "Dette er bilde to.",
    "localeIdentifier" : "auto",
    "memoByteCount" : 4047404,
    "memoSHA256" : "57493a4a62519e5479d7ad4a3d7ff00f57766da9fcd04e5e814f69675e331d9c",
    "provider" : "FFmpeg Whisper",
    "providerModel" : "nb-small",
    "reviewedText" : "Dette er bilde to.",
    "schemaVersion" : 1,
    "sourceImageFilename" : "IMG_1.jpg",
    "sourceMemoFilename" : "IMG_1.WAV"
  }
}"#;

    #[test]
    fn untouched_swift_keys_round_trip_byte_for_byte() {
        let original: Value = serde_json::from_str(SWIFT_FIXTURE).unwrap();
        let sidecar: MetadataSidecar = serde_json::from_str(SWIFT_FIXTURE).unwrap();
        let rewritten = to_swift_json(&serde_json::to_value(&sidecar).unwrap());
        assert_eq!(String::from_utf8(rewritten).unwrap(), SWIFT_FIXTURE);
        assert_eq!(serde_json::to_value(&sidecar).unwrap(), original);
        assert!(sidecar.pending_changes);
        assert_eq!(sidecar.voice_memo_transcript.unwrap().provider_model, "nb-small");
    }

    #[test]
    fn modify_keeps_every_other_key_and_writes_swift_formatting() {
        let folder = temp_folder("modify");
        let photo = folder.join("IMG_1.jpg");
        let path = sidecar_path(&photo).unwrap();
        std::fs::write(&path, SWIFT_FIXTURE).unwrap();

        modify_extension(&photo, |s| {
            s.variable_provenance = Some(SidecarVariableProvenance {
                schema_version: 1,
                fields: BTreeMap::new(),
                history_snapshots: Vec::new(),
                extra: Map::new(),
            });
        })
        .unwrap();

        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let original: Value = serde_json::from_str(SWIFT_FIXTURE).unwrap();
        for (key, value) in original.as_object().unwrap() {
            assert_eq!(&written[key], value, "{key} changed");
        }
        assert_eq!(written["variableProvenance"]["schemaVersion"], 1);
        let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        assert!(text.contains("\"pendingChanges\" : true"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn metadata_saves_stamp_last_modified_and_extension_updates_keep_it() {
        let folder = temp_folder("stamp");
        let photo = folder.join("IMG_1.jpg");
        let path = sidecar_path(&photo).unwrap();
        std::fs::write(&path, SWIFT_FIXTURE).unwrap();
        let stamp = || load(&photo).unwrap().unwrap().last_modified.unwrap();
        let fixture = "2026-12-18T00:25:42Z";

        modify_extension(&photo, |s| {
            if let Some(t) = s.voice_memo_transcript.as_mut() {
                t.reviewed_text = "Reviewed.".into();
            }
        })
        .unwrap();
        assert_eq!(stamp(), fixture, "a transcript update keeps lastModified");

        modify(&photo, |s| s.pending_changes = false).unwrap();
        let now = stamp();
        assert_ne!(now, fixture);
        assert!(parse_iso8601(&now).is_some() && !now.contains('.'), "whole seconds: {now}");

        // Unchanged saves never restamp.
        let bytes = std::fs::read(&path).unwrap();
        modify(&photo, |_| ()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        // A new sidecar written by an extension update gets a date.
        let other = folder.join("IMG_2.jpg");
        modify_extension(&other, |s| s.extra.insert("x".into(), Value::Bool(true))).unwrap();
        assert!(load(&other).unwrap().unwrap().last_modified.is_some());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn unchanged_modify_does_not_touch_the_file() {
        let folder = temp_folder("noop");
        let photo = folder.join("IMG_1.jpg");
        let path = sidecar_path(&photo).unwrap();
        let compact = serde_json::to_string(&serde_json::from_str::<Value>(SWIFT_FIXTURE).unwrap()).unwrap();
        std::fs::write(&path, &compact).unwrap();
        modify(&photo, |_| ()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), compact);
        // Nothing to store: no file is created.
        let other = folder.join("IMG_2.jpg");
        modify(&other, |_| ()).unwrap();
        assert!(!sidecar_path(&other).unwrap().exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Real SwiftUI data has sidecars with only `version` (older builds) or only
    /// `schemaVersion`. A no-op must not add the missing key, re-stamp `lastModified` or
    /// rewrite the file; a real change still writes both keys.
    #[test]
    fn unchanged_modify_leaves_legacy_version_keys_alone() {
        let folder = temp_folder("noop-legacy");
        let photo = folder.join("IMG_1.jpg");
        let path = sidecar_path(&photo).unwrap();
        for (drop, keep) in [("schemaVersion", "version"), ("version", "schemaVersion")] {
            let mut value: Value = serde_json::from_str(SWIFT_FIXTURE).unwrap();
            value.as_object_mut().unwrap().remove(drop);
            value[keep] = Value::from(1);
            let original = serde_json::to_string(&value).unwrap();
            std::fs::write(&path, &original).unwrap();
            modify(&photo, |_| ()).unwrap();
            modify_extension(&photo, |_| ()).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original, "only {keep}");

            modify(&photo, |s| s.pending_changes = !s.pending_changes).unwrap();
            let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!((written["schemaVersion"].as_i64(), written["version"].as_i64()), (Some(1), Some(1)));
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn unreadable_sidecars_are_quarantined_not_overwritten() {
        let folder = temp_folder("corrupt");
        let photo = folder.join("IMG_1.jpg");
        let path = sidecar_path(&photo).unwrap();
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(load(&photo).unwrap().is_none());
        modify(&photo, |s| s.pending_changes = false).unwrap();
        let names: Vec<String> = std::fs::read_dir(folder.join(DIRECTORY_NAME))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let corrupt = names
            .iter()
            .find(|n| n.starts_with("IMG_1.jpg.meta.json.corrupt."))
            .expect("quarantined copy");
        assert_eq!(
            std::fs::read(folder.join(DIRECTORY_NAME).join(corrupt)).unwrap(),
            b"{ not json"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn newer_and_foreign_sidecars_are_read_only() {
        let folder = temp_folder("readonly");
        let photo = folder.join("IMG_1.jpg");
        let path = sidecar_path(&photo).unwrap();
        std::fs::write(&path, r#"{"schemaVersion": 2, "sourceFile": "IMG_1.jpg"}"#).unwrap();
        assert!(matches!(modify(&photo, |s| s.pending_changes = true), Err(SidecarError::NewerSchema(2))));
        std::fs::write(&path, r#"{"version": 1, "sourceFile": "OTHER.jpg"}"#).unwrap();
        assert!(matches!(modify(&photo, |s| s.pending_changes = true), Err(SidecarError::Foreign(_))));
        assert!(load(&photo).unwrap().is_none());
        // Case and normalization differences still match.
        std::fs::write(&path, r#"{"version": 1, "sourceFile": "img_1.JPG"}"#).unwrap();
        assert!(load(&photo).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn valid_json_this_app_cannot_model_is_left_alone() {
        let folder = temp_folder("unsupported");
        let photo = folder.join("IMG_1.jpg");
        let path = sidecar_path(&photo).unwrap();
        let odd = r#"{"version": 1, "sourceFile": "IMG_1.jpg", "pendingChanges": "yes"}"#;
        std::fs::write(&path, odd).unwrap();
        assert!(load(&photo).unwrap().is_none());
        assert!(matches!(modify(&photo, |s| s.pending_changes = true), Err(SidecarError::Unsupported(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), odd);
        assert_eq!(std::fs::read_dir(folder.join(DIRECTORY_NAME)).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_legacy_basename_sidecar_for_the_raw_is_not_used_for_the_jpeg() {
        let folder = temp_folder("legacyname");
        let jpeg = folder.join("IMG_1.jpg");
        let legacy = legacy_sidecar_path(&jpeg).unwrap();
        std::fs::write(&legacy, r#"{"version": 1, "sourceFile": "IMG_1.CR3", "pendingChanges": true}"#).unwrap();
        assert!(load(&jpeg).unwrap().is_none());
        modify(&jpeg, |s| s.orientation_draft = Some(Value::from(6))).unwrap();
        let written = load(&jpeg).unwrap().unwrap();
        assert_eq!(written.source_file, "IMG_1.jpg");
        assert!(!written.pending_changes);
        assert!(load(&folder.join("IMG_1.CR3")).unwrap().unwrap().pending_changes);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn legacy_rust_envelope_is_recognized_and_dropped_on_rewrite() {
        let mut sidecar: MetadataSidecar = serde_json::from_str(
            r#"{"schema_version": 1, "variable_provenance": {"schema_version": 1, "fields": {}}}"#,
        )
        .unwrap();
        assert!(sidecar.take_legacy_rust_provenance().is_some());
        assert!(sidecar.extra.is_empty());
    }

    #[test]
    fn uuids_look_like_foundation_ones() {
        let a = new_uuid_string();
        assert!(is_uuid_string(&a), "{a}");
        assert_ne!(a, new_uuid_string());
        assert_eq!(&a[14..15], "4");
        assert_eq!(uuid_from_seed("span-1-2"), uuid_from_seed("span-1-2"));
        assert!(is_uuid_string(&uuid_from_seed("span-1-2")));
        assert!(!is_uuid_string("span-1-2"));
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(parse_iso8601("2026-10-04T18:15:59Z"), Some(1_791_137_759));
    }
}
