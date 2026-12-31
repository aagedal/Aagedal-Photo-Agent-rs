//! Known People interchange in SwiftUI's two formats.
//!
//! **People Library** (`.aagedalpeople` directory package or `.aagedalpeople.zip`), shared with
//! Aagedal FTP Sync. SwiftUI: `Services/KnownPeoplePackageManifest.swift`,
//! `KnownPeoplePackageEditorPayload.swift`, `KnownPeoplePackageArchive.swift`,
//! `KnownPeopleLocalStoreSnapshotBuilder.swift` (export) and
//! `KnownPeoplePackageDirectoryReader.swift` (import projection). Layout, at the package root:
//!
//! - `manifest.json`: format, schema 2 (3 with `upgrade_sources/`), library id, revisions,
//!   exporter, embedding contract, counts and a SHA-256 declaration of every other file;
//! - `people.json`: `{"people":[{id, name, examples:[{id, embeddingPath, thumbnailPath?,
//!   upgradeSourcePath?}], thumbnailPath?}]}`;
//! - `embeddings/<id>.fem2` (FEM2, 512 L2-normalised little-endian floats);
//! - `thumbnails/<personID>.jpg`, `embedding_thumbnails/<exampleID>.jpg`,
//!   `upgrade_sources/<exampleID>.jpg` (schema 3);
//! - `editor/photo-agent.json`: roles, notes, representative sample, dates, sample sources.
//!
//! All ids are lowercase. JSON is `JSONEncoder` with `[.sortedKeys, .withoutEscapingSlashes]`.
//! The ZIP is ZIP32 STORED with entries sorted by path at the archive root. Import replaces
//! the whole local library (after confirmation). Negative examples and Person Names links are
//! app-private and not part of the format, exactly as in SwiftUI.
//!
//! **Legacy ZIP** (`KnownPeopleArchiveService`): a `ditto -c -k --keepParent` archive of one
//! folder with `manifest.json`, `people.json` (the full `[KnownPerson]` records, pretty and
//! sorted), `thumbnails/<ID>.jpg` and `embedding_thumbnails/<ID>.jpg`. Import only adds people
//! whose UUID is not in the library yet (nor has a record or tombstone on disk).

use crate::face_id::{FaceId, PersonId};
use crate::known_people::{KnownPeopleDatabase, KnownPerson, PersonEmbedding};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Package path → bytes.
pub type Files = BTreeMap<String, Vec<u8>>;

pub const FORMAT: &str = "aagedal-known-people";
pub const MANIFEST: &str = "manifest.json";
pub const PAYLOAD: &str = "people.json";
pub const EDITOR_PATH: &str = "editor/photo-agent.json";
pub const EDITOR_MEDIA_TYPE: &str = "application/vnd.aagedal.photo-agent-known-people+json;version=1";
pub const EDITOR_FORMAT: &str = "aagedal-photo-agent-known-people-editor";
/// ZIP transport suffix; a bare `.aagedalpeople` item is a directory package.
pub const ZIP_SUFFIX: &str = ".aagedalpeople.zip";
pub const PACKAGE_EXTENSION: &str = "aagedalpeople";
/// Default names of SwiftUI's save panels.
pub const DEFAULT_ZIP_NAME: &str = "Known People.aagedalpeople.zip";
pub const DEFAULT_PACKAGE_NAME: &str = "Known People.aagedalpeople";
pub const DEFAULT_LEGACY_NAME: &str = "KnownPeople-Legacy.zip";

const MAX_PEOPLE: usize = 10_000;
const MAX_EMBEDDINGS: usize = 100_000;
const MAX_FILES: usize = 300_001;
const MAX_FILE_BYTES: usize = 16_777_216;
const MAX_TOTAL_BYTES: usize = 500_000_000;
const MAX_NAME_BYTES: usize = 1_024;
const MAX_ARCHIVE_BYTES: usize = 536_870_912;
const MAX_ENTRIES: usize = 65_534;
const MAX_PATH_BYTES: usize = 96;
const FEM2_DIMENSION: usize = 512;
const FEM2_BYTES: usize = 8 + FEM2_DIMENSION * 4;
/// `KnownPeopleManagedStoreState.fileName`.
const MANAGED_STATE: &str = crate::app_paths::KNOWN_PEOPLE_MANAGED_STATE;
/// Seconds between 1970-01-01 and 2001-01-01 (Foundation's reference date).
const APPLE_EPOCH_OFFSET: f64 = 978_307_200.0;

// ── Small helpers ───────────────────────────────────────────────────────────────────────────

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Foundation's `uuidString.lowercased()`.
fn lower(id: &FaceId) -> String {
    id.0.hyphenated().to_string()
}

fn lower_hex(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A canonical lowercase, non-nil UUID string.
fn parse_lower_id(text: &str) -> Result<FaceId> {
    let id = FaceId::parse(text).ok_or_else(|| anyhow!("invalid identifier"))?;
    if lower(&id) != text || id.is_nil() {
        bail!("invalid identifier");
    }
    Ok(id)
}

/// `KnownPeoplePackageCoding.text`: non-blank, bounded, no NUL.
fn valid_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.contains('\0')
}

/// `JSONEncoder` with `[.sortedKeys, .withoutEscapingSlashes]`.
fn canonical_json(value: &Value) -> Vec<u8> {
    let escaped = crate::swift_json::to_vec_compact_sorted(value);
    // swift_json escapes `/` like Foundation's default; undo exactly those escapes.
    let mut out = Vec::with_capacity(escaped.len());
    let mut i = 0;
    while i < escaped.len() {
        if escaped[i] == b'\\' && i + 1 < escaped.len() {
            if escaped[i + 1] != b'/' {
                out.push(b'\\');
            }
            out.push(escaped[i + 1]);
            i += 2;
        } else {
            out.push(escaped[i]);
            i += 1;
        }
    }
    out
}

/// `yyyy-MM-dd'T'HH:mm:ss.SSS'Z'` in UTC (`exportedAt`).
pub fn exported_at_now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

fn exported_at_to_apple(text: &str) -> Option<f64> {
    let parsed = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    if text.len() != 24 || parsed.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string() != text {
        return None;
    }
    Some(parsed.timestamp_millis() as f64 / 1000.0 - APPLE_EPOCH_OFFSET)
}

fn obj<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>> {
    value.as_object().ok_or_else(|| anyhow!(tr!("%@ is not a JSON object", what)))
}

/// `KnownPeoplePackageCoding.object`: exactly the required keys plus optional ones.
fn check_keys(map: &Map<String, Value>, required: &[&str], optional: &[&str], what: &str) -> Result<()> {
    let ok = required.iter().all(|k| map.contains_key(*k))
        && map.keys().all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()));
    if !ok {
        bail!(tr!("%@ has an unexpected set of fields", what));
    }
    Ok(())
}

fn get_str<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    map.get(key).and_then(Value::as_str).ok_or_else(|| anyhow!(tr!("%@ is not a string", key)))
}

fn get_int(map: &Map<String, Value>, key: &str) -> Result<i64> {
    map.get(key).and_then(Value::as_i64).ok_or_else(|| anyhow!(tr!("%@ is not an integer", key)))
}

fn opt_str(map: &Map<String, Value>, key: &str) -> Result<Option<String>> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => bail!(tr!("%@ is not a string", key)),
    }
}

/// Foundation's keyed containers can't see duplicate keys, so SwiftUI scans the raw JSON
/// first (`KnownPeoplePackageCoding.validateJSON`): duplicate keys, nesting over 64 and
/// trailing content are rejected. serde_json would silently keep the last duplicate.
fn validate_json_structure(bytes: &[u8]) -> Result<()> {
    struct Scanner<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl Scanner<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], 9 | 10 | 13 | 32) {
                self.i += 1;
            }
        }
        fn consume(&mut self, c: u8) -> Result<()> {
            self.ws();
            if self.i < self.b.len() && self.b[self.i] == c {
                self.i += 1;
                Ok(())
            } else {
                bail!("malformed JSON")
            }
        }
        fn string(&mut self) -> Result<(usize, usize)> {
            self.ws();
            let start = self.i;
            self.consume(b'"')?;
            while self.i < self.b.len() {
                let c = self.b[self.i];
                self.i += 1;
                if c == b'"' {
                    return Ok((start, self.i));
                }
                if c < 32 {
                    bail!("malformed JSON");
                }
                if c == b'\\' {
                    if self.i >= self.b.len() {
                        bail!("malformed JSON");
                    }
                    self.i += 1;
                }
            }
            bail!("malformed JSON")
        }
        fn value(&mut self, depth: usize) -> Result<()> {
            if depth >= 64 {
                bail!(tr!("JSON nests too deeply"));
            }
            self.ws();
            if self.i >= self.b.len() {
                bail!("malformed JSON");
            }
            match self.b[self.i] {
                b'{' => {
                    self.i += 1;
                    self.ws();
                    if self.i < self.b.len() && self.b[self.i] == b'}' {
                        self.i += 1;
                        return Ok(());
                    }
                    let mut keys = HashSet::new();
                    loop {
                        let (s, e) = self.string()?;
                        let key: String = serde_json::from_slice(&self.b[s..e])?;
                        if !keys.insert(key) {
                            bail!(tr!("JSON has a duplicate key"));
                        }
                        self.consume(b':')?;
                        self.value(depth + 1)?;
                        self.ws();
                        if self.i < self.b.len() && self.b[self.i] == b'}' {
                            self.i += 1;
                            return Ok(());
                        }
                        self.consume(b',')?;
                    }
                }
                b'[' => {
                    self.i += 1;
                    self.ws();
                    if self.i < self.b.len() && self.b[self.i] == b']' {
                        self.i += 1;
                        return Ok(());
                    }
                    loop {
                        self.value(depth + 1)?;
                        self.ws();
                        if self.i < self.b.len() && self.b[self.i] == b']' {
                            self.i += 1;
                            return Ok(());
                        }
                        self.consume(b',')?;
                    }
                }
                b'"' => self.string().map(|_| ()),
                _ => {
                    let start = self.i;
                    while self.i < self.b.len() && !matches!(self.b[self.i], 9 | 10 | 13 | 32 | 44 | 93 | 125) {
                        self.i += 1;
                    }
                    if self.i == start {
                        bail!("malformed JSON");
                    }
                    Ok(())
                }
            }
        }
    }
    let mut s = Scanner { b: bytes, i: 0 };
    s.value(0)?;
    s.ws();
    if s.i != bytes.len() {
        bail!(tr!("JSON has trailing content"));
    }
    Ok(())
}

fn parse_json(bytes: &[u8], what: &str) -> Result<Value> {
    validate_json_structure(bytes).map_err(|e| anyhow!("{what}: {e}"))?;
    serde_json::from_slice(bytes).map_err(|e| anyhow!("{what}: {e}"))
}

// ── FEM2 and JPEG admission ─────────────────────────────────────────────────────────────────

/// `FaceEmbeddingInterchangeCodec.validate`: exactly 2,056 bytes, FEM2 magic, dimension 512,
/// finite values and an L2 norm within 0.0001 of 1.
pub fn fem2_validate(bytes: &[u8]) -> Result<Vec<f32>> {
    if bytes.len() != FEM2_BYTES {
        bail!(tr!("The face embedding has %lld bytes; FEM2-512 requires exactly 2,056.", bytes.len()));
    }
    if &bytes[0..4] != b"2MEF" {
        bail!(tr!("The face embedding does not have the FEM2 header."));
    }
    let dimension = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if dimension != FEM2_DIMENSION {
        bail!(tr!("The face embedding has dimension %lld; this library requires 512.", dimension));
    }
    let mut vector = Vec::with_capacity(FEM2_DIMENSION);
    let mut squared = 0.0f64;
    for (index, chunk) in bytes[8..].chunks_exact(4).enumerate() {
        let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        if !value.is_finite() {
            bail!(tr!("The face embedding contains a non-finite value at index %lld.", index));
        }
        squared += f64::from(value) * f64::from(value);
        vector.push(value);
    }
    if squared <= 0.0 {
        bail!(tr!("The face embedding is a zero vector."));
    }
    let norm = squared.sqrt();
    if (norm - 1.0).abs() > 0.0001 {
        bail!(tr!("The face embedding has L2 norm %@; this library requires a normalized vector.", norm));
    }
    Ok(vector)
}

/// What SwiftUI requires of package thumbnails: one complete JPEG, 1…4096 px each side.
fn valid_thumbnail(bytes: &[u8]) -> bool {
    if image::guess_format(bytes).ok() != Some(image::ImageFormat::Jpeg) {
        return false;
    }
    let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
    match reader.into_dimensions() {
        Ok((w, h)) => w > 0 && h > 0 && w <= 4096 && h <= 4096,
        Err(_) => false,
    }
}

// ── Paths ───────────────────────────────────────────────────────────────────────────────────

/// `KnownPeoplePackageCoding.validatePath`.
fn validate_path(path: &str) -> Result<()> {
    if path == PAYLOAD || path == EDITOR_PATH {
        return Ok(());
    }
    let parts: Vec<&str> = path.split('/').collect();
    let bad = || anyhow!("unexpected package path {path}");
    if parts.len() != 2 {
        return Err(bad());
    }
    let suffix = match parts[0] {
        "embeddings" => ".fem2",
        "thumbnails" | "embedding_thumbnails" | "upgrade_sources" => ".jpg",
        _ => return Err(bad()),
    };
    let stem = parts[1].strip_suffix(suffix).ok_or_else(bad)?;
    parse_lower_id(stem).map_err(|_| bad())?;
    Ok(())
}

// ── Manifest ────────────────────────────────────────────────────────────────────────────────

/// `KnownPeoplePackageManifest.Exporter`.
#[derive(Debug, Clone, PartialEq)]
pub struct Exporter {
    pub app: String,
    pub version: String,
    pub source_revision: String,
}

impl Exporter {
    /// This build. `AAGEDAL_SOURCE_REVISION` (40 lowercase hex digits) may be set at build time;
    /// otherwise the all-zero revision keeps the manifest valid.
    pub fn current() -> Self {
        let revision = option_env!("AAGEDAL_SOURCE_REVISION")
            .filter(|r| r.len() == 40 && lower_hex(r))
            .unwrap_or("0000000000000000000000000000000000000000");
        let version = env!("CARGO_PKG_VERSION");
        Self {
            app: "Aagedal Photo Agent".into(),
            version: format!("{version} (build {version})"),
            source_revision: revision.into(),
        }
    }

    fn to_value(&self) -> Value {
        json!({"app": self.app, "version": self.version, "sourceRevision": self.source_revision})
    }
}

#[derive(Debug, Clone, PartialEq)]
struct FileDeclaration {
    path: String,
    byte_count: usize,
    sha256: String,
}

impl FileDeclaration {
    fn of(path: &str, bytes: &[u8]) -> Self {
        Self { path: path.to_string(), byte_count: bytes.len(), sha256: sha256_hex(bytes) }
    }
    fn to_value(&self) -> Value {
        json!({"byteCount": self.byte_count, "path": self.path, "sha256": self.sha256})
    }
}

/// The embedding contract (`EmbeddingContract.auraFaceV1`), identical to the current sample
/// provenance.
fn contract_value() -> Value {
    crate::face_data_store::current_provenance()
}

/// Decoded, validated `manifest.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub schema_version: i64,
    pub library_id: FaceId,
    pub revision: String,
    pub core_revision: String,
    pub exported_at: String,
    pub exporter: Exporter,
    pub people_count: usize,
    pub embedding_count: usize,
    files: Vec<FileDeclaration>,
    editor: Option<FileDeclaration>,
}

/// `KnownPeoplePackageManifest.revision`: SHA-256 of the canonical core description, files
/// sorted by path; the editor payload, export time and exporter are excluded.
fn core_revision(schema: i64, library: &FaceId, people: usize, embeddings: usize, files: &[FileDeclaration]) -> String {
    let mut sorted: Vec<&FileDeclaration> = files.iter().filter(|f| f.path != EDITOR_PATH).collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let value = json!({
        "format": FORMAT,
        "schemaVersion": schema,
        "libraryID": lower(library),
        "contract": contract_value(),
        "peopleCount": people,
        "embeddingCount": embeddings,
        "files": sorted.iter().map(|f| f.to_value()).collect::<Vec<_>>(),
    });
    sha256_hex(&canonical_json(&value))
}

fn editor_descriptor_value(editor: &FileDeclaration) -> Value {
    json!({"byteCount": editor.byte_count, "mediaType": EDITOR_MEDIA_TYPE, "path": EDITOR_PATH, "sha256": editor.sha256})
}

/// `overallRevision`: a separate domain so an editor-only change keeps the core revision.
fn overall_revision(schema: i64, core: &str, editor: Option<&FileDeclaration>) -> String {
    let mut value = json!({"format": "aagedal-known-people-snapshot", "schemaVersion": schema, "coreRevision": core});
    if let Some(editor) = editor {
        value["editorPayload"] = editor_descriptor_value(editor);
    }
    sha256_hex(&canonical_json(&value))
}

impl Manifest {
    fn build(
        library_id: FaceId,
        exported_at: &str,
        exporter: &Exporter,
        people_count: usize,
        embedding_count: usize,
        files: &Files,
        editor: Option<FileDeclaration>,
    ) -> Self {
        let declarations: Vec<FileDeclaration> = files.iter().map(|(p, b)| FileDeclaration::of(p, b)).collect();
        let schema = if files.keys().any(|p| p.starts_with("upgrade_sources/")) { 3 } else { 2 };
        let core = core_revision(schema, &library_id, people_count, embedding_count, &declarations);
        let revision = overall_revision(schema, &core, editor.as_ref());
        Self {
            schema_version: schema,
            library_id,
            revision,
            core_revision: core,
            exported_at: exported_at.to_string(),
            exporter: exporter.clone(),
            people_count,
            embedding_count,
            files: declarations,
            editor,
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut value = json!({
            "format": FORMAT,
            "schemaVersion": self.schema_version,
            "libraryID": lower(&self.library_id),
            "revision": self.revision,
            "coreRevision": self.core_revision,
            "exportedAt": self.exported_at,
            "exporter": self.exporter.to_value(),
            "contract": contract_value(),
            "peopleCount": self.people_count,
            "embeddingCount": self.embedding_count,
            "files": self.files.iter().map(|f| f.to_value()).collect::<Vec<_>>(),
        });
        if let Some(editor) = &self.editor {
            value["editorPayload"] = editor_descriptor_value(editor);
        }
        canonical_json(&value)
    }

    /// `KnownPeoplePackageManifest.decode` + `validate()`.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_FILE_BYTES {
            bail!(tr!("The manifest is too large."));
        }
        let value = parse_json(bytes, "manifest.json")?;
        let m = obj(&value, "manifest.json")?;
        check_keys(
            m,
            &["format", "schemaVersion", "libraryID", "revision", "coreRevision", "exportedAt", "exporter", "contract", "peopleCount", "embeddingCount", "files"],
            &["editorPayload"],
            "manifest.json",
        )?;
        let schema = get_int(m, "schemaVersion")?;
        if get_str(m, "format")? != FORMAT || !(schema == 2 || schema == 3) {
            bail!(tr!("This is not a supported People Library (format or schema version)."));
        }
        // The contract must be exactly AuraFace v1: other embedding spaces or model versions
        // can't be compared with this library's samples.
        let contract = obj(m.get("contract").unwrap_or(&Value::Null), "contract")?;
        check_keys(
            contract,
            &["embeddingSpaceVersion", "componentID", "modelID", "preprocessingRevision", "vectorEncoding", "dimension", "l2Normalized"],
            &[],
            "contract",
        )?;
        if Value::Object(contract.clone()) != contract_value() {
            bail!(tr!("The People Library uses a different face model or embedding version."));
        }
        let library_id = parse_lower_id(get_str(m, "libraryID")?)?;
        let revision = get_str(m, "revision")?.to_string();
        let core = get_str(m, "coreRevision")?.to_string();
        let exporter_map = obj(m.get("exporter").unwrap_or(&Value::Null), "exporter")?;
        check_keys(exporter_map, &["app", "version", "sourceRevision"], &[], "exporter")?;
        let exporter = Exporter {
            app: get_str(exporter_map, "app")?.to_string(),
            version: get_str(exporter_map, "version")?.to_string(),
            source_revision: get_str(exporter_map, "sourceRevision")?.to_string(),
        };
        if !valid_text(&exporter.app, 128)
            || !valid_text(&exporter.version, 128)
            || exporter.source_revision.len() != 40
            || !lower_hex(&exporter.source_revision)
        {
            bail!(tr!("The manifest's exporter is invalid."));
        }
        let exported_at = get_str(m, "exportedAt")?.to_string();
        let people_count = usize::try_from(get_int(m, "peopleCount")?)?;
        let embedding_count = usize::try_from(get_int(m, "embeddingCount")?)?;
        let file_values = m.get("files").and_then(Value::as_array).ok_or_else(|| anyhow!("files is not an array"))?;
        if file_values.len() > MAX_FILES {
            bail!(tr!("The package declares too many files."));
        }
        let mut files = Vec::with_capacity(file_values.len());
        for f in file_values {
            let f = obj(f, "file declaration")?;
            check_keys(f, &["path", "byteCount", "sha256"], &[], "file declaration")?;
            let path = get_str(f, "path")?.to_string();
            validate_path(&path)?;
            let byte_count = usize::try_from(get_int(f, "byteCount")?)?;
            let sha256 = get_str(f, "sha256")?.to_string();
            if byte_count == 0 || byte_count > MAX_FILE_BYTES {
                bail!(tr!("%@ has an invalid size.", path));
            }
            if sha256.len() != 64 || !lower_hex(&sha256) {
                bail!(tr!("%@ has an invalid hash.", path));
            }
            if path.starts_with("embeddings/") && byte_count != FEM2_BYTES {
                bail!(tr!("%@ is not a FEM2-512 embedding.", path));
            }
            files.push(FileDeclaration { path, byte_count, sha256 });
        }
        let editor = match m.get("editorPayload") {
            None => None,
            Some(v) => {
                let e = obj(v, "editorPayload")?;
                check_keys(e, &["path", "mediaType", "byteCount", "sha256"], &[], "editorPayload")?;
                if get_str(e, "path")? != EDITOR_PATH || get_str(e, "mediaType")? != EDITOR_MEDIA_TYPE {
                    bail!(tr!("The editor payload descriptor is not supported."));
                }
                Some(FileDeclaration {
                    path: EDITOR_PATH.into(),
                    byte_count: usize::try_from(get_int(e, "byteCount")?)?,
                    sha256: get_str(e, "sha256")?.to_string(),
                })
            }
        };
        let manifest = Self {
            schema_version: schema,
            library_id,
            revision,
            core_revision: core,
            exported_at,
            exporter,
            people_count,
            embedding_count,
            files,
            editor,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<()> {
        let has_upgrade = self.files.iter().any(|f| f.path.starts_with("upgrade_sources/"));
        if self.schema_version == 2 && has_upgrade {
            bail!(tr!("A schema 2 People Library can't contain upgrade sources."));
        }
        if self.revision.len() != 64 || !lower_hex(&self.revision) {
            bail!(tr!("The manifest revision is invalid."));
        }
        if exported_at_to_apple(&self.exported_at).is_none() {
            bail!(tr!("The manifest export date is invalid."));
        }
        if self.people_count > MAX_PEOPLE
            || self.embedding_count > MAX_EMBEDDINGS
            || self.embedding_count < self.people_count
            || (self.people_count == 0) != (self.embedding_count == 0)
        {
            bail!(tr!("The manifest counts are inconsistent."));
        }
        let mut seen = HashSet::new();
        let mut total = 0usize;
        for f in &self.files {
            if !seen.insert(f.path.to_lowercase()) {
                bail!(tr!("The manifest declares %@ twice.", f.path));
            }
            total += f.byte_count;
            if total > MAX_TOTAL_BYTES {
                bail!(tr!("The package is larger than 500 MB."));
            }
        }
        if !seen.contains(PAYLOAD) || self.files.iter().filter(|f| f.path.starts_with("embeddings/")).count() != self.embedding_count {
            bail!(tr!("The manifest counts are inconsistent."));
        }
        let editor_files: Vec<&FileDeclaration> = self.files.iter().filter(|f| f.path == EDITOR_PATH).collect();
        match &self.editor {
            Some(e) => {
                if editor_files.len() != 1 || editor_files[0].byte_count != e.byte_count || editor_files[0].sha256 != e.sha256 {
                    bail!(tr!("The editor payload descriptor doesn't match its file."));
                }
            }
            None => {
                if !editor_files.is_empty() {
                    bail!(tr!("The package has an undeclared editor payload."));
                }
            }
        }
        let core = core_revision(self.schema_version, &self.library_id, self.people_count, self.embedding_count, &self.files);
        if core != self.core_revision || overall_revision(self.schema_version, &core, self.editor.as_ref()) != self.revision {
            bail!(tr!("The manifest revision doesn't match its contents."));
        }
        Ok(())
    }
}

// ── people.json ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
struct PayloadExample {
    id: FaceId,
    thumbnail: bool,
    upgrade_source: bool,
}

impl PayloadExample {
    fn embedding_path(&self) -> String {
        format!("embeddings/{}.fem2", lower(&self.id))
    }
    fn thumbnail_path(&self) -> Option<String> {
        self.thumbnail.then(|| format!("embedding_thumbnails/{}.jpg", lower(&self.id)))
    }
    fn upgrade_path(&self) -> Option<String> {
        self.upgrade_source.then(|| format!("upgrade_sources/{}.jpg", lower(&self.id)))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct PayloadPerson {
    id: PersonId,
    name: String,
    examples: Vec<PayloadExample>,
    thumbnail: bool,
}

impl PayloadPerson {
    fn thumbnail_path(&self) -> Option<String> {
        self.thumbnail.then(|| format!("thumbnails/{}.jpg", lower(&self.id)))
    }
}

fn encode_payload(people: &[PayloadPerson]) -> Vec<u8> {
    let people: Vec<Value> = people
        .iter()
        .map(|p| {
            let examples: Vec<Value> = p
                .examples
                .iter()
                .map(|e| {
                    let mut v = json!({"id": lower(&e.id), "embeddingPath": e.embedding_path()});
                    if let Some(t) = e.thumbnail_path() {
                        v["thumbnailPath"] = t.into();
                    }
                    if let Some(u) = e.upgrade_path() {
                        v["upgradeSourcePath"] = u.into();
                    }
                    v
                })
                .collect();
            let mut v = json!({"id": lower(&p.id), "name": p.name, "examples": examples});
            if let Some(t) = p.thumbnail_path() {
                v["thumbnailPath"] = t.into();
            }
            v
        })
        .collect();
    canonical_json(&json!({ "people": people }))
}

fn decode_payload(bytes: &[u8]) -> Result<Vec<PayloadPerson>> {
    if bytes.len() > MAX_FILE_BYTES {
        bail!(tr!("people.json is too large."));
    }
    let value = parse_json(bytes, "people.json")?;
    let root = obj(&value, "people.json")?;
    check_keys(root, &["people"], &[], "people.json")?;
    let list = root["people"].as_array().ok_or_else(|| anyhow!("people is not an array"))?;
    if list.len() > MAX_PEOPLE {
        bail!(tr!("The People Library has more than 10,000 people."));
    }
    let mut people = Vec::with_capacity(list.len());
    let mut person_ids = HashSet::new();
    let mut example_ids = HashSet::new();
    for p in list {
        let p = obj(p, "person")?;
        check_keys(p, &["id", "name", "examples"], &["thumbnailPath"], "person")?;
        let id = parse_lower_id(get_str(p, "id")?)?;
        let name = get_str(p, "name")?.to_string();
        let examples_json = p["examples"].as_array().ok_or_else(|| anyhow!("examples is not an array"))?;
        if !valid_text(&name, MAX_NAME_BYTES) || examples_json.is_empty() {
            bail!(tr!("Person %@ has a blank or overlong name, or no face examples.", lower(&id)));
        }
        let thumbnail = match opt_str(p, "thumbnailPath")? {
            None => false,
            Some(t) if t == format!("thumbnails/{}.jpg", lower(&id)) => true,
            Some(_) => bail!(tr!("Person %@ has an unexpected thumbnail path.", lower(&id))),
        };
        if !person_ids.insert(id) {
            bail!(tr!("Person ID %@ appears more than once.", lower(&id)));
        }
        let mut examples = Vec::with_capacity(examples_json.len());
        for e in examples_json {
            let e = obj(e, "example")?;
            check_keys(e, &["id", "embeddingPath"], &["thumbnailPath", "upgradeSourcePath"], "example")?;
            let eid = parse_lower_id(get_str(e, "id")?)?;
            let key = lower(&eid);
            if get_str(e, "embeddingPath")? != format!("embeddings/{key}.fem2") {
                bail!(tr!("Face example %@ has an unexpected embedding path.", key));
            }
            let thumb = match opt_str(e, "thumbnailPath")? {
                None => false,
                Some(t) if t == format!("embedding_thumbnails/{key}.jpg") => true,
                Some(_) => bail!(tr!("Face example %@ has an unexpected thumbnail path.", key)),
            };
            let upgrade = match opt_str(e, "upgradeSourcePath")? {
                None => false,
                Some(t) if t == format!("upgrade_sources/{key}.jpg") => true,
                Some(_) => bail!(tr!("Face example %@ has an unexpected upgrade source path.", key)),
            };
            if example_ids.len() >= MAX_EMBEDDINGS {
                bail!(tr!("The People Library has more than 100,000 face examples."));
            }
            if !example_ids.insert(eid) {
                bail!(tr!("Face example ID %@ appears more than once.", key));
            }
            examples.push(PayloadExample { id: eid, thumbnail: thumb, upgrade_source: upgrade });
        }
        people.push(PayloadPerson { id, name, examples, thumbnail });
    }
    Ok(people)
}

// ── Editor payload ──────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq)]
struct EditorPerson {
    role: Option<String>,
    notes: Option<String>,
    representative: Option<FaceId>,
    created_at: f64,
    updated_at: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct EditorExample {
    source_description: Option<String>,
    added_at: f64,
    recognition_mode: Option<String>,
}

/// `KnownPeoplePackageEditorPayload.RecognitionMode` raw values (the same as
/// `FaceRecognitionMode`'s).
fn editor_mode(mode: Option<&str>) -> Option<String> {
    mode.filter(|m| *m == "vision" || *m == "faceClothing").map(str::to_string)
}

fn encode_editor(
    library_id: &FaceId,
    core_revision: &str,
    people: &BTreeMap<String, EditorPerson>,
    examples: &BTreeMap<String, EditorExample>,
) -> Vec<u8> {
    let people: Map<String, Value> = people
        .iter()
        .map(|(k, p)| {
            let mut v = json!({"createdAt": p.created_at, "updatedAt": p.updated_at});
            if let Some(r) = &p.role {
                v["role"] = r.clone().into();
            }
            if let Some(n) = &p.notes {
                v["notes"] = n.clone().into();
            }
            if let Some(r) = &p.representative {
                v["representativeThumbnailID"] = lower(r).into();
            }
            (k.clone(), v)
        })
        .collect();
    let examples: Map<String, Value> = examples
        .iter()
        .map(|(k, e)| {
            let mut v = json!({ "addedAt": e.added_at });
            if let Some(s) = &e.source_description {
                v["sourceDescription"] = s.clone().into();
            }
            if let Some(m) = &e.recognition_mode {
                v["recognitionMode"] = m.clone().into();
            }
            (k.clone(), v)
        })
        .collect();
    canonical_json(&json!({
        "format": EDITOR_FORMAT,
        "schemaVersion": 1,
        "libraryID": lower(library_id),
        "coreRevision": core_revision,
        "people": people,
        "examples": examples,
    }))
}

type Editor = (HashMap<FaceId, EditorPerson>, HashMap<FaceId, EditorExample>);

fn decode_editor(bytes: &[u8], manifest: &Manifest, payload: &[PayloadPerson]) -> Result<Editor> {
    let value = parse_json(bytes, "editor payload")?;
    let root = obj(&value, "editor payload")?;
    check_keys(root, &["format", "schemaVersion", "libraryID", "coreRevision", "people", "examples"], &[], "editor payload")?;
    if get_str(root, "format")? != EDITOR_FORMAT || get_int(root, "schemaVersion")? != 1 {
        bail!(tr!("The editor payload format is not supported."));
    }
    if parse_lower_id(get_str(root, "libraryID")?)? != manifest.library_id || get_str(root, "coreRevision")? != manifest.core_revision {
        bail!(tr!("The editor payload belongs to a different library revision."));
    }
    let finite = |m: &Map<String, Value>, key: &str| -> Result<f64> {
        m.get(key).and_then(Value::as_f64).filter(|f| f.is_finite()).ok_or_else(|| anyhow!(tr!("%@ is not a finite number", key)))
    };
    let mut people = HashMap::new();
    for (key, v) in obj(&root["people"], "editor people")? {
        let id = parse_lower_id(key)?;
        let p = obj(v, "editor person")?;
        check_keys(p, &["createdAt", "updatedAt"], &["role", "notes", "representativeThumbnailID"], "editor person")?;
        let role = opt_str(p, "role")?;
        let notes = opt_str(p, "notes")?;
        if role.as_ref().is_some_and(|r| r.len() > 4096) || notes.as_ref().is_some_and(|n| n.len() > 1_048_576) {
            bail!(tr!("An editor note is too long."));
        }
        let representative = opt_str(p, "representativeThumbnailID")?.map(|r| parse_lower_id(&r)).transpose()?;
        people.insert(
            id,
            EditorPerson { role, notes, representative, created_at: finite(p, "createdAt")?, updated_at: finite(p, "updatedAt")? },
        );
    }
    let mut examples = HashMap::new();
    for (key, v) in obj(&root["examples"], "editor examples")? {
        let id = parse_lower_id(key)?;
        let e = obj(v, "editor example")?;
        check_keys(e, &["addedAt"], &["sourceDescription", "recognitionMode"], "editor example")?;
        let source = opt_str(e, "sourceDescription")?;
        if source.as_ref().is_some_and(|s| s.len() > 65_536) {
            bail!(tr!("An editor source description is too long."));
        }
        let mode = opt_str(e, "recognitionMode")?;
        if mode.is_some() && editor_mode(mode.as_deref()).is_none() {
            bail!(tr!("The editor payload has an unknown recognition mode."));
        }
        examples.insert(id, EditorExample { source_description: source, added_at: finite(e, "addedAt")?, recognition_mode: mode });
    }
    let person_ids: HashSet<FaceId> = payload.iter().map(|p| p.id).collect();
    let example_ids: HashSet<FaceId> = payload.iter().flat_map(|p| p.examples.iter().map(|e| e.id)).collect();
    if people.keys().copied().collect::<HashSet<_>>() != person_ids || examples.keys().copied().collect::<HashSet<_>>() != example_ids {
        bail!(tr!("The editor payload doesn't describe exactly the package's people and examples."));
    }
    for p in payload {
        if let Some(rep) = people.get(&p.id).and_then(|e| e.representative)
            && !p.examples.iter().any(|e| e.id == rep)
        {
            bail!(tr!("The editor payload names a representative sample the person doesn't have."));
        }
    }
    Ok((people, examples))
}

// ── Export (`KnownPeopleLocalStoreSnapshotBuilder.build`) ──────────────────────────────────

/// `KnownPeopleInterchangeEligibility.validate` with SwiftUI's messages: every person needs a
/// valid name and at least one sample, and every sample must be a current-model FEM2 vector.
pub fn check_eligibility(people: &[KnownPerson]) -> Result<()> {
    if people.len() > MAX_PEOPLE {
        bail!(tr!("The library has %lld people; interchange supports at most 10,000.", people.len()));
    }
    let mut person_ids = HashSet::new();
    let mut example_ids = HashSet::new();
    let mut count = 0usize;
    for p in people {
        let pid = lower(&p.id);
        if p.id.is_nil() {
            bail!(tr!("A person has the reserved all-zero identifier."));
        }
        if !person_ids.insert(p.id) {
            bail!(tr!("Person ID %@ appears more than once.", pid));
        }
        if p.name.trim().is_empty() || p.name.contains('\0') || p.name.len() > MAX_NAME_BYTES {
            bail!(tr!("Person %@ has a blank, invalid, or overlong name.", pid));
        }
        if p.embeddings.is_empty() {
            bail!(tr!("Person %@ has no face examples for companion matching.", pid));
        }
        for e in &p.embeddings {
            count += 1;
            let eid = lower(&e.id);
            if count > MAX_EMBEDDINGS {
                bail!(tr!("The library has %lld face examples; interchange supports at most 100,000.", count));
            }
            if e.id.is_nil() {
                bail!(tr!("Person %@ has a face example with the reserved all-zero identifier.", pid));
            }
            if !example_ids.insert(e.id) {
                bail!(tr!("Face example ID %@ appears more than once.", eid));
            }
            if !e.provenance.as_ref().is_some_and(crate::known_people::provenance_is_current) {
                bail!(tr!("Face example %@ for person %@ has unknown or incompatible model provenance. Re-enroll it before companion export.", eid, pid));
            }
            if let Err(reason) = fem2_validate(&e.feature_print_data) {
                bail!(tr!("Face example %@ for person %@ is not a valid portable FEM2 vector: %@", eid, pid, reason));
            }
        }
    }
    Ok(())
}

/// Build the package files for `people`. `thumbnail` returns a person's or sample's local
/// thumbnail bytes (`thumbnails/<ID>.jpg`, `embedding_thumbnails/<ID>.jpg`); thumbnails that
/// aren't valid package JPEGs are left out rather than failing the export.
pub fn build_package(
    people: &[KnownPerson],
    library_id: FaceId,
    exported_at: &str,
    exporter: &Exporter,
    person_thumbnail: &dyn Fn(PersonId) -> Option<Vec<u8>>,
    embedding_thumbnail: &dyn Fn(FaceId) -> Option<Vec<u8>>,
) -> Result<Files> {
    check_eligibility(people)?;
    let mut sorted: Vec<KnownPerson> = people.to_vec();
    // SwiftUI sorts by `uuidString` (uppercase), which orders like the lowercase form.
    sorted.sort_by_key(|p| lower(&p.id));
    for p in &mut sorted {
        p.embeddings.sort_by_key(|e| lower(&e.id));
    }
    let mut files = Files::new();
    let mut payload = Vec::with_capacity(sorted.len());
    let mut editor_people = BTreeMap::new();
    let mut editor_examples = BTreeMap::new();
    for p in &sorted {
        let mut examples = Vec::with_capacity(p.embeddings.len());
        for e in &p.embeddings {
            let key = lower(&e.id);
            files.insert(format!("embeddings/{key}.fem2"), e.feature_print_data.clone());
            let thumb = embedding_thumbnail(e.id).filter(|b| valid_thumbnail(b));
            let has_thumb = thumb.is_some();
            if let Some(bytes) = thumb {
                files.insert(format!("embedding_thumbnails/{key}.jpg"), bytes);
            }
            examples.push(PayloadExample { id: e.id, thumbnail: has_thumb, upgrade_source: false });
            editor_examples.insert(
                key,
                EditorExample {
                    source_description: e.source_description.clone(),
                    added_at: e.added_at,
                    recognition_mode: editor_mode(e.recognition_mode.as_deref()),
                },
            );
        }
        let key = lower(&p.id);
        let thumb = person_thumbnail(p.id).filter(|b| valid_thumbnail(b));
        let has_thumb = thumb.is_some();
        if let Some(bytes) = thumb {
            files.insert(format!("thumbnails/{key}.jpg"), bytes);
        }
        payload.push(PayloadPerson { id: p.id, name: p.name.clone(), examples, thumbnail: has_thumb });
        let representative = p.representative_thumbnail_id.filter(|r| p.embeddings.iter().any(|e| e.id == *r));
        editor_people.insert(
            key,
            EditorPerson {
                role: p.role.clone(),
                notes: p.notes.clone(),
                representative,
                created_at: p.created_at,
                updated_at: p.updated_at,
            },
        );
    }
    files.insert(PAYLOAD.into(), encode_payload(&payload));
    let embedding_count: usize = sorted.iter().map(|p| p.embeddings.len()).sum();
    let core = Manifest::build(library_id, exported_at, exporter, sorted.len(), embedding_count, &files, None);
    let editor_bytes = encode_editor(&library_id, &core.core_revision, &editor_people, &editor_examples);
    let editor = FileDeclaration::of(EDITOR_PATH, &editor_bytes);
    files.insert(EDITOR_PATH.into(), editor_bytes);
    let manifest = Manifest::build(library_id, exported_at, exporter, sorted.len(), embedding_count, &files, Some(editor));
    debug_assert_eq!(manifest.core_revision, core.core_revision);
    files.insert(MANIFEST.into(), manifest.encode());
    let total: usize = files.values().map(Vec::len).sum();
    if total > MAX_TOTAL_BYTES {
        bail!(tr!("The People Library is larger than 500 MB."));
    }
    Ok(files)
}

// ── Import (`KnownPeoplePackageDirectoryReader` + `validateFiles`) ─────────────────────────

/// An admitted package, projected to local records.
#[derive(Debug, Clone)]
pub struct AdmittedPackage {
    pub manifest: Manifest,
    pub has_editor: bool,
    pub people: Vec<KnownPerson>,
    pub person_thumbnails: HashMap<PersonId, Vec<u8>>,
    pub embedding_thumbnails: HashMap<FaceId, Vec<u8>>,
}

impl AdmittedPackage {
    pub fn embedding_count(&self) -> usize {
        self.people.iter().map(|p| p.embeddings.len()).sum()
    }
}

/// Validate the complete file set exactly as SwiftUI does and project it to `KnownPerson`
/// records (the reader's projection: contract provenance; editor dates or the export date).
pub fn admit(files: &Files) -> Result<AdmittedPackage> {
    let manifest_bytes = files.get(MANIFEST).ok_or_else(|| anyhow!(tr!("The package has no manifest.json.")))?;
    let payload_bytes = files.get(PAYLOAD).ok_or_else(|| anyhow!(tr!("The package has no people.json.")))?;
    let manifest = Manifest::decode(manifest_bytes)?;
    let payload = decode_payload(payload_bytes)?;

    // `validate(payload:)`: every referenced file declared exactly once, nothing else.
    let mut referenced: HashSet<String> = HashSet::from([PAYLOAD.to_string()]);
    if manifest.editor.is_some() {
        referenced.insert(EDITOR_PATH.into());
    }
    let mut examples = 0usize;
    for p in &payload {
        for path in p.thumbnail_path().into_iter().chain(p.examples.iter().flat_map(|e| {
            examples += 1;
            std::iter::once(e.embedding_path()).chain(e.thumbnail_path()).chain(e.upgrade_path())
        })) {
            if !referenced.insert(path.clone()) {
                bail!(tr!("The package references %@ twice.", path));
            }
        }
    }
    if payload.len() != manifest.people_count || examples != manifest.embedding_count {
        bail!(tr!("people.json doesn't match the manifest counts."));
    }
    let declared: HashSet<String> = manifest.files.iter().map(|f| f.path.clone()).collect();
    if referenced != declared {
        bail!(tr!("The manifest and people.json reference different files."));
    }
    let mut expected: HashSet<String> = declared.clone();
    expected.insert(MANIFEST.into());
    if files.keys().cloned().collect::<HashSet<_>>() != expected {
        bail!(tr!("The package contains files the manifest doesn't declare, or is missing some."));
    }
    for decl in &manifest.files {
        let bytes = &files[&decl.path];
        if bytes.len() != decl.byte_count || sha256_hex(bytes) != decl.sha256 {
            bail!(tr!("%@ doesn't match its manifest hash.", decl.path));
        }
        if decl.path.ends_with(".fem2") {
            fem2_validate(bytes)?;
        } else if decl.path.starts_with("upgrade_sources/") {
            if image::guess_format(bytes).ok() != Some(image::ImageFormat::Jpeg) {
                bail!(tr!("%@ is not a JPEG.", decl.path));
            }
        } else if decl.path.ends_with(".jpg") && !valid_thumbnail(bytes) {
            bail!(tr!("%@ is not a valid thumbnail JPEG.", decl.path));
        }
    }
    let (editor_people, editor_examples) = match &manifest.editor {
        Some(_) => decode_editor(&files[EDITOR_PATH], &manifest, &payload)?,
        None => (HashMap::new(), HashMap::new()),
    };

    let exported = exported_at_to_apple(&manifest.exported_at).unwrap_or(0.0);
    let provenance = contract_value();
    let mut people = Vec::with_capacity(payload.len());
    let mut person_thumbnails = HashMap::new();
    let mut embedding_thumbnails = HashMap::new();
    for p in &payload {
        let detail = editor_people.get(&p.id);
        let embeddings = p
            .examples
            .iter()
            .map(|e| {
                let meta = editor_examples.get(&e.id);
                if let Some(path) = e.thumbnail_path() {
                    embedding_thumbnails.insert(e.id, files[&path].clone());
                }
                PersonEmbedding {
                    id: e.id,
                    feature_print_data: files[&e.embedding_path()].clone(),
                    source_description: meta.and_then(|m| m.source_description.clone()),
                    added_at: meta.map_or(exported, |m| m.added_at),
                    recognition_mode: meta.and_then(|m| m.recognition_mode.clone()),
                    provenance: Some(provenance.clone()),
                    extra: Map::new(),
                }
            })
            .collect();
        if let Some(path) = p.thumbnail_path() {
            person_thumbnails.insert(p.id, files[&path].clone());
        }
        let mut person = KnownPerson::new(&p.name);
        person.id = p.id;
        person.name = p.name.clone();
        person.role = detail.and_then(|d| d.role.clone());
        person.notes = detail.and_then(|d| d.notes.clone());
        person.embeddings = embeddings;
        person.representative_thumbnail_id = detail.and_then(|d| d.representative);
        person.created_at = detail.map_or(exported, |d| d.created_at);
        person.updated_at = detail.map_or(exported, |d| d.updated_at);
        people.push(person);
    }
    check_eligibility(&people)?;
    Ok(AdmittedPackage { has_editor: manifest.editor.is_some(), manifest, people, person_thumbnails, embedding_thumbnails })
}

// ── ZIP32 STORED (`KnownPeoplePackageArchiveCodec`) ─────────────────────────────────────────

fn u16_at(d: &[u8], o: usize) -> u32 {
    u32::from(d[o]) | (u32::from(d[o + 1]) << 8)
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    u16_at(d, o) | (u16_at(d, o + 2) << 16)
}

fn push16(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&(v as u16).to_le_bytes());
}

fn push32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

const S_IFREG: u32 = 0o100000;
const S_IFDIR: u32 = 0o040000;
const S_IFMT: u32 = 0o170000;

/// The archive's file paths must be package paths (or `manifest.json`).
fn validate_archive_path(path: &str) -> Result<()> {
    if path == MANIFEST {
        return Ok(());
    }
    validate_path(path)
}

/// SwiftUI's ZIP profile: STORED only, no ZIP64, extras, comments, data descriptors, links or
/// directory entries; flags exactly UTF-8; fixed 1980-01-01 timestamps; entries sorted.
pub fn encode_zip(files: &Files) -> Result<Vec<u8>> {
    admit(files)?;
    if files.len() > MAX_ENTRIES {
        bail!(tr!("The People Library has too many files for a ZIP archive."));
    }
    let mut local = Vec::new();
    let mut central = Vec::new();
    for (path, bytes) in files {
        let name = path.as_bytes();
        let crc = crc32(bytes);
        let offset = local.len();
        if offset + bytes.len() + name.len() + 30 > MAX_ARCHIVE_BYTES {
            bail!(tr!("The People Library is too large for a ZIP archive."));
        }
        push32(&mut local, 0x0403_4b50);
        push16(&mut local, 20);
        push16(&mut local, 0x800);
        push16(&mut local, 0);
        push16(&mut local, 0);
        push16(&mut local, 0x21);
        push32(&mut local, crc);
        push32(&mut local, bytes.len() as u32);
        push32(&mut local, bytes.len() as u32);
        push16(&mut local, name.len() as u32);
        push16(&mut local, 0);
        local.extend_from_slice(name);
        local.extend_from_slice(bytes);

        push32(&mut central, 0x0201_4b50);
        push16(&mut central, 0x0314);
        push16(&mut central, 20);
        push16(&mut central, 0x800);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0x21);
        push32(&mut central, crc);
        push32(&mut central, bytes.len() as u32);
        push32(&mut central, bytes.len() as u32);
        push16(&mut central, name.len() as u32);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push32(&mut central, (S_IFREG | 0o600) << 16);
        push32(&mut central, offset as u32);
        central.extend_from_slice(name);
    }
    let central_offset = local.len();
    let central_len = central.len();
    local.extend_from_slice(&central);
    push32(&mut local, 0x0605_4b50);
    push16(&mut local, 0);
    push16(&mut local, 0);
    push16(&mut local, files.len() as u32);
    push16(&mut local, files.len() as u32);
    push32(&mut local, central_len as u32);
    push32(&mut local, central_offset as u32);
    push16(&mut local, 0);
    if local.len() > MAX_ARCHIVE_BYTES {
        bail!(tr!("The People Library is too large for a ZIP archive."));
    }
    Ok(local)
}

/// `KnownPeoplePackageArchiveCodec.decode`: the strict reader. Returns the validated files.
pub fn decode_zip(data: &[u8]) -> Result<Files> {
    let invalid = || anyhow!(tr!("This is not a People Library ZIP archive (or it was rewritten by another ZIP tool)."));
    if data.len() < 22 || data.len() > MAX_ARCHIVE_BYTES {
        return Err(invalid());
    }
    let end = data.len() - 22;
    if u32_at(data, end) != 0x0605_4b50 || u16_at(data, end + 4) != 0 || u16_at(data, end + 6) != 0 || u16_at(data, end + 20) != 0 {
        return Err(invalid());
    }
    let count = u16_at(data, end + 10) as usize;
    let central = u32_at(data, end + 16) as usize;
    let central_size = u32_at(data, end + 12) as usize;
    if count < 2
        || count > MAX_ENTRIES
        || u16_at(data, end + 8) as usize != count
        || central > end
        || central_size != end - central
        || central_size > count * (46 + MAX_PATH_BYTES)
    {
        return Err(invalid());
    }
    struct Entry {
        path: String,
        name_len: usize,
        size: usize,
        crc: u32,
        offset: usize,
        timestamp: u32,
    }
    let mut entries = Vec::with_capacity(count);
    let mut keys = HashSet::new();
    let mut cursor = central;
    let mut total = 0usize;
    for _ in 0..count {
        if cursor + 46 > end || u32_at(data, cursor) != 0x0201_4b50 {
            return Err(invalid());
        }
        let name_len = u16_at(data, cursor + 28) as usize;
        let size = u32_at(data, cursor + 24) as usize;
        if name_len == 0
            || name_len > MAX_PATH_BYTES
            || cursor + 46 + name_len > end
            || u16_at(data, cursor + 6) != 20
            || u16_at(data, cursor + 8) != 0x800
            || u16_at(data, cursor + 10) != 0
            || u16_at(data, cursor + 30) != 0
            || u16_at(data, cursor + 32) != 0
            || u16_at(data, cursor + 34) != 0
            || u16_at(data, cursor + 36) != 0
            || u32_at(data, cursor + 20) as usize != size
            || size == 0
            || size > MAX_FILE_BYTES
        {
            return Err(invalid());
        }
        let host = u16_at(data, cursor + 4) >> 8;
        let attributes = u32_at(data, cursor + 38);
        let file_type = (attributes >> 16) & S_IFMT;
        let type_ok = if host == 3 || host == 19 { file_type == S_IFREG } else { file_type == 0 || file_type == S_IFREG };
        if attributes & 0x10 != 0 || !type_ok {
            bail!(tr!("The People Library ZIP contains a link, folder or special file."));
        }
        let path = std::str::from_utf8(&data[cursor + 46..cursor + 46 + name_len])
            .map_err(|_| anyhow!(tr!("The People Library ZIP has a non-UTF-8 path.")))?
            .to_string();
        validate_archive_path(&path)?;
        if !keys.insert(path.to_lowercase()) {
            bail!(tr!("The People Library ZIP contains %@ twice.", path));
        }
        total += size;
        if total > MAX_TOTAL_BYTES + MAX_FILE_BYTES {
            bail!(tr!("The People Library ZIP is too large."));
        }
        entries.push(Entry {
            path,
            name_len,
            size,
            crc: u32_at(data, cursor + 16),
            offset: u32_at(data, cursor + 42) as usize,
            timestamp: u32_at(data, cursor + 12),
        });
        cursor += 46 + name_len;
    }
    if cursor != end {
        return Err(invalid());
    }
    let mut by_offset: Vec<&Entry> = entries.iter().collect();
    by_offset.sort_by_key(|e| e.offset);
    let mut next = 0usize;
    for e in by_offset {
        let o = e.offset;
        if o != next
            || o + 30 > central
            || u32_at(data, o) != 0x0403_4b50
            || u16_at(data, o + 4) != 20
            || u16_at(data, o + 6) != 0x800
            || u16_at(data, o + 8) != 0
            || u32_at(data, o + 10) != e.timestamp
            || u32_at(data, o + 14) != e.crc
            || u32_at(data, o + 18) as usize != e.size
            || u32_at(data, o + 22) as usize != e.size
            || u16_at(data, o + 26) as usize != e.name_len
            || u16_at(data, o + 28) != 0
        {
            return Err(invalid());
        }
        let start = o + 30 + e.name_len;
        if start > central || e.size > central - start || &data[o + 30..start] != e.path.as_bytes() {
            return Err(invalid());
        }
        next = start + e.size;
    }
    if next != central {
        return Err(invalid());
    }
    let mut files = Files::new();
    for e in &entries {
        let start = e.offset + 30 + e.name_len;
        let bytes = &data[start..start + e.size];
        if crc32(bytes) != e.crc {
            bail!(tr!("The People Library ZIP is damaged (%@ fails its checksum).", e.path));
        }
        files.insert(e.path.clone(), bytes.to_vec());
    }
    admit(&files)?;
    Ok(files)
}

// ── Directory package ───────────────────────────────────────────────────────────────────────

/// Read a `.aagedalpeople` directory: exactly the package's regular files, no links.
pub fn read_directory(dir: &Path) -> Result<Files> {
    let mut files = Files::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((path, prefix)) = stack.pop() {
        for entry in std::fs::read_dir(&path)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = std::fs::symlink_metadata(entry.path())?;
            let rel = format!("{prefix}{name}");
            if meta.file_type().is_symlink() {
                bail!(tr!("The People Library package contains a link (%@).", rel));
            }
            if meta.is_dir() {
                if !prefix.is_empty()
                    || !["embeddings", "thumbnails", "embedding_thumbnails", "upgrade_sources", "editor"].contains(&name.as_str())
                {
                    bail!(tr!("The People Library package contains an unexpected folder (%@).", rel));
                }
                stack.push((entry.path(), format!("{rel}/")));
            } else {
                if meta.len() as usize > MAX_FILE_BYTES {
                    bail!(tr!("%@ is too large.", rel));
                }
                validate_archive_path(&rel)?;
                files.insert(rel, std::fs::read(entry.path())?);
            }
            if files.len() > MAX_FILES {
                bail!(tr!("The People Library package has too many files."));
            }
        }
    }
    admit(&files)?;
    Ok(files)
}

/// Write a directory package: staged next to `dest`, then renamed into place (replacing an
/// existing package only when `overwrite`).
pub fn write_directory(files: &Files, dest: &Path, overwrite: bool) -> Result<()> {
    admit(files)?;
    let parent = dest.parent().ok_or_else(|| anyhow!(tr!("The destination has no parent folder.")))?;
    if dest.exists() && !overwrite {
        bail!(tr!("%@ already exists.", dest.display()));
    }
    let stage = parent.join(format!(".KnownPeople-package-{}", uuid::Uuid::new_v4()));
    let write = || -> Result<()> {
        for (rel, bytes) in files {
            let path = stage.join(rel);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, bytes)?;
        }
        if dest.exists() {
            let old = parent.join(format!(".KnownPeople-replaced-{}", uuid::Uuid::new_v4()));
            std::fs::rename(dest, &old)?;
            if let Err(e) = std::fs::rename(&stage, dest) {
                let _ = std::fs::rename(&old, dest);
                return Err(e.into());
            }
            let _ = std::fs::remove_dir_all(&old);
        } else {
            std::fs::rename(&stage, dest)?;
        }
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&stage);
    }
    result
}

/// Write bytes to `dest` through a staged sibling and a rename.
pub fn write_file_atomically(dest: &Path, bytes: &[u8]) -> Result<()> {
    let parent = dest.parent().ok_or_else(|| anyhow!(tr!("The destination has no parent folder.")))?;
    let name = dest.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let stage = parent.join(format!(".{name}.{}.partial", uuid::Uuid::new_v4()));
    std::fs::write(&stage, bytes)?;
    if let Err(e) = std::fs::rename(&stage, dest) {
        let _ = std::fs::remove_file(&stage);
        return Err(e.into());
    }
    Ok(())
}

/// Read a People Library from a `.aagedalpeople` directory or a `.aagedalpeople.zip` file.
pub fn read_package(path: &Path) -> Result<AdmittedPackage> {
    let files = if path.is_dir() {
        read_directory(path)?
    } else {
        let len = std::fs::metadata(path)?.len() as usize;
        if len > MAX_ARCHIVE_BYTES {
            bail!(tr!("The People Library ZIP is too large."));
        }
        decode_zip(&std::fs::read(path)?)?
    };
    admit(&files)
}

// ── Library identity ────────────────────────────────────────────────────────────────────────

/// Rust's record of each Known People root's library id (SwiftUI keeps it in the managed
/// state file, which only its managed replacement can write).
fn identity_file() -> PathBuf {
    crate::templates::app_config_dir().join("known_people_library_ids.json")
}

fn identity_key(root: &Path) -> String {
    root.to_string_lossy().to_string()
}

/// The library id SwiftUI recorded for `root` (`.aagedal-known-people-state.json`).
pub fn managed_library_id(root: &Path) -> Option<FaceId> {
    let bytes = std::fs::read(root.join(MANAGED_STATE)).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    parse_lower_id(value.get("libraryID")?.as_str()?).ok()
}

fn remembered_library_id(file: &Path, root: &Path) -> Option<FaceId> {
    let bytes = std::fs::read(file).ok()?;
    let map: BTreeMap<String, String> = serde_json::from_slice(&bytes).ok()?;
    map.get(&identity_key(root)).and_then(|s| parse_lower_id(s).ok())
}

/// Remember `id` as the library id of `root`.
pub fn remember_library_id(root: &Path, id: FaceId) {
    remember_library_id_in(&identity_file(), root, id);
}

fn remember_library_id_in(path: &Path, root: &Path, id: FaceId) {
    let mut map: BTreeMap<String, String> =
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    map.insert(identity_key(root), lower(&id));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&map) {
        let _ = write_file_atomically(path, &bytes);
    }
}

/// The current library id of `root`, if it has one.
pub fn current_library_id(root: &Path) -> Option<FaceId> {
    current_library_id_in(&identity_file(), root)
}

fn current_library_id_in(file: &Path, root: &Path) -> Option<FaceId> {
    managed_library_id(root).or_else(|| remembered_library_id(file, root))
}

/// The id to export `root` under: its existing id, else a new one that is remembered so
/// every later export keeps the same identity.
pub fn library_id_for_export(root: &Path) -> FaceId {
    library_id_for_export_in(&identity_file(), root)
}

fn library_id_for_export_in(file: &Path, root: &Path) -> FaceId {
    if let Some(id) = current_library_id_in(file, root) {
        return id;
    }
    let id = FaceId::new();
    remember_library_id_in(file, root, id);
    id
}

// ── High-level operations ───────────────────────────────────────────────────────────────────

/// People Library export format (`KnownPeopleInterchangeFormat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageFormat {
    Directory,
    Zip,
}

/// `KnownPeopleInterchangeAvailability`: interchange needs local storage.
pub fn unavailable_reason() -> Option<&'static str> {
    crate::app_paths::SharedLibrary::KnownPeople
        .icloud_enabled()
        .then_some("Turn off Known People iCloud sync to import or export a People Library.")
}

/// Export `db` as a People Library at `dest`.
pub fn export_library(db: &KnownPeopleDatabase, root: &Path, dest: &Path, format: PackageFormat) -> Result<()> {
    let name = dest.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match format {
        PackageFormat::Zip if !name.ends_with(ZIP_SUFFIX) => bail!(tr!("A People Library ZIP must end in %@.", ZIP_SUFFIX)),
        PackageFormat::Directory if dest.extension().and_then(|e| e.to_str()) != Some(PACKAGE_EXTENSION) => {
            bail!(tr!("A People Library package must end in .%@.", PACKAGE_EXTENSION))
        }
        _ => {}
    }
    let library_id = library_id_for_export(root);
    let files = build_package(
        &db.people,
        library_id,
        &exported_at_now(),
        &Exporter::current(),
        &|id| db.existing_person_thumbnail_path(id).and_then(|p| std::fs::read(p).ok()),
        &|id| db.embedding_thumbnail_path(id).and_then(|p| std::fs::read(p).ok()),
    )?;
    match format {
        PackageFormat::Zip => write_file_atomically(dest, &encode_zip(&files)?),
        PackageFormat::Directory => write_directory(&files, dest, true),
    }
}

/// How the incoming library relates to the local one (`KnownPeopleInterchangeImportPrompt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relationship {
    SameLibrary,
    DifferentLibrary,
    Untracked,
}

/// Title and message of the replacement confirmation (`KnownPeopleInterchangePromptCopy`).
pub fn import_prompt(
    package: &AdmittedPackage,
    current_id: Option<FaceId>,
    current_people: usize,
    current_embeddings: usize,
) -> (String, String) {
    let relationship = match current_id {
        None => Relationship::Untracked,
        Some(id) if id == package.manifest.library_id => Relationship::SameLibrary,
        Some(_) => Relationship::DifferentLibrary,
    };
    let empty = package.people.is_empty();
    let (title, relation) = match relationship {
        Relationship::SameLibrary => (
            if empty { tr!("Replace This Library with an Empty Library?") } else { tr!("Replace This People Library?") },
            tr!("The package belongs to the same library as the local data."),
        ),
        Relationship::DifferentLibrary => (
            if empty { tr!("Replace with a Different Empty Library?") } else { tr!("Replace with a Different People Library?") },
            tr!("The package belongs to a different library."),
        ),
        Relationship::Untracked => (
            if empty { tr!("Replace Untracked Data with an Empty Library?") } else { tr!("Replace Untracked Local Data?") },
            tr!("The current local data has no library identity, so it cannot be matched to this package."),
        ),
    };
    let counts = |people: usize, embeddings: usize| {
        let p = if people == 1 { tr!("1 person").to_string() } else { tr!("%lld people", people) };
        let e = if embeddings == 1 { tr!("1 face sample").to_string() } else { tr!("%lld face samples", embeddings) };
        format!("{p}, {e}")
    };
    let current = current_id.map(|id| id.to_string()).unwrap_or_else(|| tr!("Untracked").into());
    let mut paragraphs = vec![
        relation.to_string(),
        tr!("Current: %@\nLibrary ID: %@", counts(current_people, current_embeddings), current),
        tr!(
            "Incoming: %@\nLibrary ID: %@",
            counts(package.people.len(), package.embedding_count()),
            package.manifest.library_id
        ),
        tr!("This replaces the complete local Known People library, including names, removals, face samples, and reference thumbnails.").into(),
    ];
    if empty {
        paragraphs.push(tr!("The incoming library is empty. Continuing removes every person and face sample from the current library.").into());
    }
    if !package.has_editor {
        paragraphs.push(tr!("This package does not include editor metadata. Core people and face data can be restored, but roles, notes, representative-photo choices, added and updated dates, source descriptions, and recognition metadata will be unavailable or use defaults.").into());
    }
    (title.to_string(), paragraphs.join("\n\n"))
}

/// Replace the whole library with an admitted package, then record its library id.
pub fn replace_library(db: &mut KnownPeopleDatabase, root: &Path, package: AdmittedPackage) -> Result<usize> {
    let count = package.people.len();
    let library_id = package.manifest.library_id;
    db.replace_library(package.people, package.person_thumbnails, package.embedding_thumbnails)?;
    remember_library_id(root, library_id);
    Ok(count)
}

// ── Legacy ZIP ──────────────────────────────────────────────────────────────────────────────

/// A legacy archive's records and thumbnails (`KnownPeopleArchiveImportPayload`).
#[derive(Debug, Clone, Default)]
pub struct LegacyPayload {
    pub people: Vec<KnownPerson>,
    pub person_thumbnails: HashMap<PersonId, Vec<u8>>,
    pub embedding_thumbnails: HashMap<FaceId, Vec<u8>>,
}

/// `KnownPeopleManifest` as `JSONEncoder()` writes it (unsorted, compact, `exportedBy` absent).
fn legacy_manifest(people: usize, embeddings: usize) -> Vec<u8> {
    let created = crate::swift_codec::apple_now();
    let created = crate::swift_json::to_vec_compact_sorted(&json!(created));
    let os = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let os = String::from_utf8(crate::swift_json::to_vec_compact_sorted(&json!(os))).unwrap_or_default();
    format!(
        "{{\"version\":\"1.0\",\"macOSVersion\":{os},\"createdAt\":{},\"peopleCount\":{people},\"embeddingCount\":{embeddings}}}",
        String::from_utf8_lossy(&created)
    )
    .into_bytes()
}

/// `KnownPeopleArchiveService.export`: every person's full record plus its thumbnails, inside
/// one folder as `ditto -c -k --keepParent` writes it.
pub fn export_legacy_zip(db: &KnownPeopleDatabase) -> Result<Vec<u8>> {
    let folder = uuid::Uuid::new_v4().hyphenated().encode_upper(&mut uuid::Uuid::encode_buffer()).to_string();
    let embeddings: usize = db.people.iter().map(|p| p.embeddings.len()).sum();
    let people: Vec<Value> = db.people.iter().map(serde_json::to_value).collect::<serde_json::Result<_>>()?;
    let mut entries: Vec<(String, Option<Vec<u8>>)> = vec![
        (format!("{folder}/"), None),
        (format!("{folder}/manifest.json"), Some(legacy_manifest(db.people.len(), embeddings))),
        (format!("{folder}/people.json"), Some(crate::swift_json::to_vec_pretty_sorted(&Value::Array(people)))),
        (format!("{folder}/thumbnails/"), None),
        (format!("{folder}/embedding_thumbnails/"), None),
    ];
    for p in &db.people {
        if let Some(bytes) = db.existing_person_thumbnail_path(p.id).and_then(|path| std::fs::read(path).ok()) {
            entries.push((format!("{folder}/thumbnails/{}.jpg", p.id), Some(bytes)));
        }
        for e in &p.embeddings {
            if let Some(bytes) = db.embedding_thumbnail_path(e.id).and_then(|path| std::fs::read(path).ok()) {
                entries.push((format!("{folder}/embedding_thumbnails/{}.jpg", e.id), Some(bytes)));
            }
        }
    }
    Ok(write_plain_zip(&entries))
}

/// A plain STORED ZIP with folder entries (what `ditto -x -k` and other unzippers accept).
fn write_plain_zip(entries: &[(String, Option<Vec<u8>>)]) -> Vec<u8> {
    let mut local = Vec::new();
    let mut central = Vec::new();
    for (path, bytes) in entries {
        let data: &[u8] = bytes.as_deref().unwrap_or(&[]);
        let name = path.as_bytes();
        let crc = crc32(data);
        let offset = local.len() as u32;
        let (mode, dos) = if bytes.is_some() { (S_IFREG | 0o644, 0u32) } else { (S_IFDIR | 0o755, 0x10u32) };
        push32(&mut local, 0x0403_4b50);
        push16(&mut local, 20);
        push16(&mut local, 0x800);
        push16(&mut local, 0);
        push16(&mut local, 0);
        push16(&mut local, 0x21);
        push32(&mut local, crc);
        push32(&mut local, data.len() as u32);
        push32(&mut local, data.len() as u32);
        push16(&mut local, name.len() as u32);
        push16(&mut local, 0);
        local.extend_from_slice(name);
        local.extend_from_slice(data);
        push32(&mut central, 0x0201_4b50);
        push16(&mut central, 0x0314);
        push16(&mut central, 20);
        push16(&mut central, 0x800);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0x21);
        push32(&mut central, crc);
        push32(&mut central, data.len() as u32);
        push32(&mut central, data.len() as u32);
        push16(&mut central, name.len() as u32);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push32(&mut central, (mode << 16) | dos);
        push32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let central_offset = local.len() as u32;
    let central_len = central.len() as u32;
    local.extend_from_slice(&central);
    push32(&mut local, 0x0605_4b50);
    push16(&mut local, 0);
    push16(&mut local, 0);
    push16(&mut local, entries.len() as u32);
    push16(&mut local, entries.len() as u32);
    push32(&mut local, central_len);
    push32(&mut local, central_offset);
    push16(&mut local, 0);
    local
}

/// Read any ordinary ZIP (STORED or DEFLATE, as `ditto` writes it), skipping folders and
/// macOS metadata (`__MACOSX/`, `._*`), with the zip-bomb caps of `GuardedZipExtraction`.
fn read_plain_zip(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    use std::io::Read;
    let invalid = || anyhow!(tr!("This file is not a ZIP archive."));
    if data.len() < 22 {
        return Err(invalid());
    }
    let search_start = data.len().saturating_sub(22 + 65_535);
    let end = (search_start..=data.len() - 22).rev().find(|&i| u32_at(data, i) == 0x0605_4b50).ok_or_else(invalid)?;
    let count = u16_at(data, end + 10) as usize;
    let mut cursor = u32_at(data, end + 16) as usize;
    let mut out = BTreeMap::new();
    let mut total = 0usize;
    const MAX_TOTAL: usize = 4 * 1_073_741_824;
    for _ in 0..count {
        if cursor + 46 > data.len() || u32_at(data, cursor) != 0x0201_4b50 {
            return Err(invalid());
        }
        let method = u16_at(data, cursor + 10);
        let crc = u32_at(data, cursor + 16);
        let compressed = u32_at(data, cursor + 20) as usize;
        let size = u32_at(data, cursor + 24) as usize;
        let name_len = u16_at(data, cursor + 28) as usize;
        let extra_len = u16_at(data, cursor + 30) as usize;
        let comment_len = u16_at(data, cursor + 32) as usize;
        let attributes = u32_at(data, cursor + 38);
        let offset = u32_at(data, cursor + 42) as usize;
        if cursor + 46 + name_len > data.len() {
            return Err(invalid());
        }
        let name = String::from_utf8_lossy(&data[cursor + 46..cursor + 46 + name_len]).to_string();
        cursor += 46 + name_len + extra_len + comment_len;
        let file_type = (attributes >> 16) & S_IFMT;
        if name.ends_with('/') || file_type == S_IFDIR {
            continue;
        }
        if name.starts_with('/') || name.contains('\\') || name.split('/').any(|c| c == ".." || c.is_empty()) {
            bail!(tr!("The archive contains an unsafe path."));
        }
        if file_type != 0 && file_type != S_IFREG {
            bail!(tr!("The archive contains a link or special file."));
        }
        if name.starts_with("__MACOSX/") || name.rsplit('/').next().is_some_and(|n| n.starts_with("._")) {
            continue;
        }
        total += size;
        if total > MAX_TOTAL || out.len() >= 400_000 {
            bail!(tr!("The archive is too large."));
        }
        if offset + 30 > data.len() || u32_at(data, offset) != 0x0403_4b50 {
            return Err(invalid());
        }
        let start = offset + 30 + u16_at(data, offset + 26) as usize + u16_at(data, offset + 28) as usize;
        if start + compressed > data.len() {
            return Err(invalid());
        }
        let raw = &data[start..start + compressed];
        let bytes = match method {
            0 => raw.to_vec(),
            8 => {
                let mut buf = Vec::with_capacity(size);
                flate2::read::DeflateDecoder::new(raw).take(size as u64 + 1).read_to_end(&mut buf)?;
                buf
            }
            _ => bail!(tr!("The archive uses an unsupported compression method.")),
        };
        if bytes.len() != size || crc32(&bytes) != crc {
            bail!(tr!("The archive is damaged (%@).", name));
        }
        out.insert(name, bytes);
    }
    Ok(out)
}

/// `KnownPeopleArchiveService.prepareImport`: `people.json` at the root, else in exactly one
/// top-level folder; thumbnails beside it, looked up by each record's id.
pub fn parse_legacy_zip(data: &[u8]) -> Result<LegacyPayload> {
    let entries = read_plain_zip(data)?;
    let prefix = if entries.contains_key("people.json") {
        String::new()
    } else {
        let candidates: Vec<&str> = entries
            .keys()
            .filter_map(|k| k.strip_suffix("/people.json"))
            .filter(|dir| !dir.contains('/'))
            .collect();
        match candidates.as_slice() {
            [] => bail!(tr!("Invalid archive: missing people.json")),
            [one] => format!("{one}/"),
            _ => bail!(tr!("Invalid archive: multiple folders contain people.json")),
        }
    };
    let people: Vec<KnownPerson> = serde_json::from_slice(&entries[&format!("{prefix}people.json")])
        .map_err(|e| anyhow!(tr!("The archive's people.json could not be read: %@", e)))?;
    let mut payload = LegacyPayload::default();
    for p in &people {
        if let Some(bytes) = entries.get(&format!("{prefix}thumbnails/{}.jpg", p.id)) {
            payload.person_thumbnails.insert(p.id, bytes.clone());
        }
        for e in &p.embeddings {
            if let Some(bytes) = entries.get(&format!("{prefix}embedding_thumbnails/{}.jpg", e.id)) {
                payload.embedding_thumbnails.insert(e.id, bytes.clone());
            }
        }
    }
    payload.people = people;
    Ok(payload)
}

/// `importFromZip`: add the archive's people whose UUIDs are new. Returns how many were added.
pub fn import_legacy(db: &mut KnownPeopleDatabase, payload: LegacyPayload) -> Result<usize> {
    let added = db.add_unseen_people(payload.people, payload.person_thumbnails, payload.embedding_thumbnails);
    db.save()?;
    Ok(added)
}

/// Import a legacy file: a SwiftUI Legacy ZIP, or the earlier Rust `.apa-people.json`
/// archive (merged by name, as before).
pub fn import_legacy_file(db: &mut KnownPeopleDatabase, path: &Path) -> Result<usize> {
    let is_json = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if is_json {
        let n = db.import_archive_from(path, true)?;
        db.save()?;
        return Ok(n);
    }
    let bytes = std::fs::read(path)?;
    import_legacy(db, parse_legacy_zip(&bytes)?)
}

#[cfg(test)]
mod tests;
