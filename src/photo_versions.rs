//! SwiftUI's named develop versions (`DevelopVersionCatalog` in Models/DevelopVersionCatalog.swift
//! and `DevelopVersionCatalogRepository` in Services/DevelopVersionCatalogRepository.swift).
//!
//! A catalog is `<folder>/.photo_versions/catalogs/<sha256>.versions.json`, an
//! [`AtomicJsonStore`] document (with a `.backup`) named after the SHA-256 of the photo's exact
//! bytes. When the folder can't be written, SwiftUI uses
//! `<Application Support>/DevelopVersions/catalogs` plus an `index.versions.json`. A catalog
//! belongs to a photo only while its recorded hash and size match the file: SwiftUI shows "this
//! photo has changed" for a catalog that matches only by path and leaves it untouched, and so
//! does this app. A catalog written by a newer schema is read-only.
//!
//! Each catalog version becomes an [`EditVersion`]: its `id` comes from the version's UUID, and
//! its settings from `snapshot.settings` through [`crate::camera_raw_settings`]. What a
//! `CameraRawSettings` object can't hold (rotation, flips, this app's layers and watermarks, tone
//! mapping, redactions, the extra HSL bands and curve points) is kept in a companion file,
//! `.photo_versions/rust/<version UUID>.json`, beside `catalogs/`. SwiftUI only lists
//! `catalogs/`, and copies `.photo_versions` whole when it archives a project.
//!
//! Older Rust builds kept versions in `apa:VersionsJson`. They are shown until the next save,
//! which moves them into the catalog and drops the property: a one-time migration.
//!
//! Saving is a three-way merge against the catalog as it was read ([`CatalogReadState`]):
//! - a version this app didn't change keeps SwiftUI's bytes;
//! - versions SwiftUI added after the read are kept;
//! - only versions removed in this app are deleted.
//!
//! When this app rewrites a photo's embedded metadata, the photo's hash changes. The catalog then
//! follows the new bytes, as SwiftUI's own metadata-only rewrites do (`reassociate`, then
//! `removeSupersededCatalog`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::atomic_json_store::{AtomicJsonStore, AtomicLoad};
use crate::edits::{EditSettings, EditVersion};
use crate::metadata::develop_xmp::{self, DevelopGeometry};
use crate::metadata::model::TechnicalMeta;
use crate::metadata_sidecar::{iso8601, parse_iso8601, uuid_from_seed};

/// `DevelopVersionCatalog.currentSchemaVersion`.
pub const SCHEMA_VERSION: i64 = 1;
/// `DevelopVersionSnapshot.currentSettingsSchemaVersion`.
const SETTINGS_SCHEMA_VERSION: i64 = 1;
/// `DevelopVersionFallbackIndex.currentSchemaVersion`.
const INDEX_SCHEMA_VERSION: i64 = 1;
/// Schema of this app's companion files in `.photo_versions/rust/`.
const EXTRAS_SCHEMA_VERSION: i64 = 1;
/// `createdByAppBuild` for versions created here (SwiftUI writes its build number).
const APP_BUILD: &str = "rust";

/// Settings keys whose content `DevelopVersionSnapshot.dependencyManifest` must describe.
const DEPENDENCY_KEYS: [&str; 3] = ["watermarkLayers", "localAdjustments", "unparsedMaskCorrections"];

/// The catalog versions a set of develop settings was read with: the base of the merge on save.
#[derive(Debug, Clone, Default)]
pub struct CatalogReadState {
    /// The photo whose catalog this is (settings copied to another photo don't carry it over).
    photo: PathBuf,
    /// `(version UUID in upper case, the version as attached)`.
    versions: Vec<(String, EditVersion)>,
    /// `defaultVersionID` as read, upper case.
    default_version: Option<String>,
}

impl CatalogReadState {
    fn version(&self, uuid: &str) -> Option<&EditVersion> {
        self.versions.iter().find(|(u, _)| u == uuid).map(|(_, v)| v)
    }
}

// ---------------------------------------------------------------------------------------------
// Locations
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Storage {
    Folder,
    Fallback,
}

/// The two places a photo's catalog can live, each a directory holding `catalogs/` (and, for
/// this app, `rust/`).
#[derive(Debug, Clone)]
struct Roots {
    /// `<photo folder>/.photo_versions`
    folder: PathBuf,
    /// `<Application Support>/DevelopVersions`
    fallback: Option<PathBuf>,
}

impl Roots {
    fn for_photo(photo: &Path) -> Option<Self> {
        let folder = photo.parent()?;
        Some(Self {
            folder: folder.join(".photo_versions"),
            fallback: fallback_root(),
        })
    }

    fn root(&self, storage: Storage) -> Option<&Path> {
        match storage {
            Storage::Folder => Some(&self.folder),
            Storage::Fallback => self.fallback.as_deref(),
        }
    }
}

/// SwiftUI's Application Support fallback. Tests only ever see the data-dir override.
fn fallback_root() -> Option<PathBuf> {
    #[cfg(test)]
    {
        crate::app_paths::data_dir_override().map(|dir| dir.join("DevelopVersions"))
    }
    #[cfg(not(test))]
    {
        Some(crate::app_paths::swift_app_support_dir().join("DevelopVersions"))
    }
}

fn catalogs_dir(root: &Path) -> PathBuf {
    root.join("catalogs")
}

fn catalog_file(root: &Path, sha256: &str) -> PathBuf {
    catalogs_dir(root).join(format!("{sha256}.versions.json"))
}

fn extras_file(root: &Path, uuid: &str) -> PathBuf {
    root.join("rust").join(format!("{}.json", uuid.to_ascii_uppercase()))
}

// ---------------------------------------------------------------------------------------------
// Source revisions
// ---------------------------------------------------------------------------------------------

/// The facts a `SourceImageRevision` records about the photo's current bytes.
#[derive(Debug, Clone)]
struct FileFacts {
    sha256: String,
    byte_count: i64,
    modified: i64,
}

type HashCache = HashMap<PathBuf, (u64, Option<SystemTime>, String)>;

fn hash_cache() -> &'static Mutex<HashCache> {
    static CACHE: OnceLock<Mutex<HashCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// SHA-256 of the photo, cached by size and modification time.
fn file_facts(photo: &Path) -> Option<FileFacts> {
    let meta = std::fs::metadata(photo).ok()?;
    let len = meta.len();
    let mtime = meta.modified().ok();
    let modified = mtime
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let cached = hash_cache().lock().ok().and_then(|map| {
        map.get(photo)
            .filter(|(l, m, _)| *l == len && *m == mtime && mtime.is_some())
            .map(|(_, _, sha)| sha.clone())
    });
    let sha256 = match cached {
        Some(sha) => sha,
        None => {
            let sha = crate::ingest::sha256_hex(&crate::ingest::sha256_file(photo).ok()?);
            if let Ok(mut map) = hash_cache().lock() {
                if map.len() > 4096 {
                    map.clear();
                }
                map.insert(photo.to_path_buf(), (len, mtime, sha.clone()));
            }
            sha
        }
    };
    Some(FileFacts {
        sha256,
        byte_count: len as i64,
        modified,
    })
}

/// `URL.standardizedFileURL.resolvingSymlinksInPath()`, which also drops a `/private` prefix
/// when the shorter path exists.
fn canonical_path(photo: &Path) -> PathBuf {
    let path = std::fs::canonicalize(photo).unwrap_or_else(|_| photo.to_path_buf());
    if cfg!(target_os = "macos")
        && let Ok(rest) = path.strip_prefix("/private")
    {
        let short = Path::new("/").join(rest);
        if short.exists() {
            return short;
        }
    }
    path
}

/// A `file://` URL as Foundation's `absoluteString` writes it.
fn file_url(path: &Path) -> String {
    let mut out = String::from("file://");
    for &b in path.to_string_lossy().as_bytes() {
        let keep = b.is_ascii_alphanumeric() || b"-._~!$&'()*+,=:@/".contains(&b);
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `canonicalURL` for the photo at its current path.
pub fn source_url(photo: &Path) -> String {
    file_url(&canonical_path(photo))
}

/// The path of a `file://` URL, percent-decoded.
fn path_from_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

fn file_name(photo: &Path) -> String {
    photo
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A `SourceImageRevision` for the photo's current bytes (`fileResourceIdentifier` and pixel
/// size are optional hints this app doesn't record).
fn source_revision(photo: &Path, facts: &FileFacts, orientation: Option<u16>) -> Value {
    let mut source = Map::new();
    source.insert("byteCount".into(), json!(facts.byte_count));
    source.insert("canonicalURL".into(), json!(source_url(photo)));
    source.insert("contentModificationDate".into(), json!(iso8601(facts.modified)));
    if let Some(orientation) = orientation {
        source.insert("exifOrientation".into(), json!(orientation));
    }
    source.insert("filenameAtCreation".into(), json!(file_name(photo)));
    source.insert("hashCompletedAt".into(), json!(now_iso()));
    source.insert("sha256".into(), json!(facts.sha256));
    Value::Object(source)
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

fn now_iso() -> String {
    iso8601(now_secs())
}

fn date(v: &Value) -> Option<i64> {
    v.as_str().and_then(parse_iso8601)
}

/// A loaded [`AtomicJsonStore`] document.
enum Loaded {
    Document(Value),
    /// Written with this newer schema: read-only.
    Newer(i64),
}

fn load_doc(path: &Path, schema: i64) -> Result<Option<Loaded>> {
    Ok(match AtomicJsonStore::new(path, schema).load()? {
        AtomicLoad::Missing => None,
        AtomicLoad::Document { value, .. } => Some(Loaded::Document(value)),
        AtomicLoad::NewerSchema { schema_version, .. } => Some(Loaded::Newer(schema_version)),
    })
}

fn save_doc(path: &Path, value: &Value, schema: i64) -> Result<()> {
    AtomicJsonStore::new(path, schema).save(value)
}

fn backup_path(path: &Path) -> PathBuf {
    AtomicJsonStore::new(path, SCHEMA_VERSION).backup_path
}

// ---------------------------------------------------------------------------------------------
// Finding a photo's catalog
// ---------------------------------------------------------------------------------------------

/// What a catalog file says about its source, enough to pick candidates before hashing a photo.
#[derive(Debug, Clone)]
struct Summary {
    path: PathBuf,
    storage: Storage,
    sha256: String,
    byte_count: i64,
    updated_at: i64,
    /// Written by a newer schema: only its file name can be interpreted.
    newer: bool,
}

type SummaryCache = HashMap<PathBuf, (SystemTime, Vec<Summary>)>;

fn summary_cache() -> &'static Mutex<SummaryCache> {
    static CACHE: OnceLock<Mutex<SummaryCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn invalidate(dir: &Path) {
    if let Ok(mut map) = summary_cache().lock() {
        map.remove(dir);
    }
}

/// The catalogs in one `catalogs/` directory, cached until the directory changes. Like SwiftUI,
/// lists only visible `*.versions.json` files and skips documents that don't validate.
fn summaries(dir: &Path, storage: Storage) -> Vec<Summary> {
    let Ok(mtime) = std::fs::metadata(dir).and_then(|m| m.modified()) else {
        return Vec::new();
    };
    if let Some(hit) = summary_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(dir).filter(|(m, _)| *m == mtime).map(|(_, s)| s.clone()))
    {
        return hit;
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !name.ends_with(".versions.json") {
            continue;
        }
        let path = entry.path();
        let sha_from_name = name.trim_end_matches(".versions.json").to_string();
        match load_doc(&path, SCHEMA_VERSION) {
            Ok(Some(Loaded::Document(doc))) if validate(&doc).is_ok() => out.push(Summary {
                path,
                storage,
                sha256: doc["source"]["sha256"].as_str().unwrap_or_default().to_string(),
                byte_count: doc["source"]["byteCount"].as_i64().unwrap_or(-1),
                updated_at: date(&doc["updatedAt"]).unwrap_or(0),
                newer: false,
            }),
            Ok(Some(Loaded::Newer(_))) => out.push(Summary {
                path,
                storage,
                sha256: sha_from_name,
                byte_count: -1,
                updated_at: 0,
                newer: true,
            }),
            _ => {}
        }
    }
    if let Ok(mut map) = summary_cache().lock() {
        if map.len() > 1024 {
            map.clear();
        }
        map.insert(dir.to_path_buf(), (mtime, out.clone()));
    }
    out
}

#[derive(Debug, Clone)]
struct Found {
    path: PathBuf,
    storage: Storage,
    catalog: Value,
}

enum Lookup {
    None,
    Exact(Found),
    /// A newer-schema catalog is named after this photo's hash: read-only.
    Newer,
}

/// The catalog of the photo's exact bytes (SwiftUI's `.exact` match, most recently updated,
/// folder-local first on a tie). The photo is hashed only when some catalog has its size.
fn find(photo: &Path, roots: &Roots) -> Lookup {
    let Ok(size) = std::fs::metadata(photo).map(|m| m.len() as i64) else {
        return Lookup::None;
    };
    let mut all = summaries(&catalogs_dir(&roots.folder), Storage::Folder);
    if let Some(fallback) = &roots.fallback {
        all.extend(summaries(&catalogs_dir(fallback), Storage::Fallback));
    }
    let worth_hashing = all.iter().any(|s| s.newer || s.byte_count == size);
    if !worth_hashing {
        return Lookup::None;
    }
    let Some(facts) = file_facts(photo) else {
        return Lookup::None;
    };
    if all.iter().any(|s| s.newer && s.sha256 == facts.sha256) {
        return Lookup::Newer;
    }
    let best = all
        .iter()
        .filter(|s| !s.newer && s.byte_count == size && s.sha256 == facts.sha256)
        .max_by_key(|s| (s.updated_at, s.storage == Storage::Folder));
    let Some(best) = best else {
        return Lookup::None;
    };
    match load_doc(&best.path, SCHEMA_VERSION) {
        Ok(Some(Loaded::Document(catalog))) => Lookup::Exact(Found {
            path: best.path.clone(),
            storage: best.storage,
            catalog,
        }),
        Ok(Some(Loaded::Newer(_))) => Lookup::Newer,
        _ => Lookup::None,
    }
}

// ---------------------------------------------------------------------------------------------
// Versions ↔ EditVersion
// ---------------------------------------------------------------------------------------------

/// The [`EditVersion::id`] for a catalog version: 52 bits of its UUID above bit 52, so it never
/// meets the small ids older Rust builds used and leaves room for `max + 1`.
pub fn version_id_for_uuid(uuid: &str) -> u64 {
    let hex: String = uuid.chars().filter(char::is_ascii_hexdigit).take(13).collect();
    let bits = u64::from_str_radix(&hex, 16).unwrap_or(0);
    (1u64 << 52) | (bits & ((1u64 << 52) - 1))
}

/// The UUID a version created in this app (id `id`) gets in the catalog created at
/// `catalog_created_at`. Stable, so saving twice before the next read finds the same version.
fn seeded_uuid(catalog_created_at: &str, id: u64) -> String {
    uuid_from_seed(&format!("photo-agent-version:{catalog_created_at}#{id}"))
}

fn uuid_of(version: &Value) -> Option<String> {
    version["id"].as_str().map(str::to_ascii_uppercase)
}

fn is_raw_photo(photo: &Path) -> bool {
    photo
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(crate::sidecar_ownership::is_raw_file_name)
}

fn load_extras(root: &Path, uuid: &str) -> Option<Value> {
    match load_doc(&extras_file(root, uuid), EXTRAS_SCHEMA_VERSION) {
        Ok(Some(Loaded::Document(doc))) => Some(doc),
        _ => None,
    }
}

fn save_extras(root: &Path, uuid: &str, catalog_settings: &Value, settings: &EditSettings) -> Result<()> {
    let doc = json!({
        "schemaVersion": EXTRAS_SCHEMA_VERSION,
        "catalogSettings": catalog_settings,
        "settings": serde_json::to_value(settings)?,
    });
    save_doc(&extras_file(root, uuid), &doc, EXTRAS_SCHEMA_VERSION)?;
    Ok(())
}

fn remove_extras(root: &Path, uuid: &str) {
    let path = extras_file(root, uuid);
    let _ = std::fs::remove_file(backup_path(&path));
    let _ = std::fs::remove_file(path);
}

/// JSON equality where numbers compare by value (Swift writes `1.0` as `1`).
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| json_eq(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

/// A catalog version's settings as this app models them. The companion file supplies the exact
/// settings this app saved while SwiftUI hasn't changed the version since, and otherwise just
/// the fields SwiftUI has no key for.
fn version_settings(
    settings: &Value,
    extras: Option<&Value>,
    is_raw: bool,
    geometry: Option<DevelopGeometry>,
) -> EditSettings {
    let saved = extras.and_then(|x| {
        let full = serde_json::from_value::<EditSettings>(x.get("settings")?.clone()).ok()?;
        let current = x.get("catalogSettings").is_some_and(|c| json_eq(c, settings));
        Some((current, full))
    });
    let mut e = match saved {
        Some((true, full)) => full,
        Some((false, full)) => {
            let mut e = crate::camera_raw_settings::to_edit_settings(settings, is_raw, geometry);
            develop_xmp::copy_apa_only(&mut e, &full);
            // The catalog's HSL has no orange or purple band: the companion keeps them.
            crate::camera_raw_settings::keep_rust_only_hsl(&mut e, &full);
            e
        }
        None => crate::camera_raw_settings::to_edit_settings(settings, is_raw, geometry),
    };
    e.versions.clear();
    e.default_version_id = None;
    e.xmp_provenance = Default::default();
    e
}

fn version_snapshot_settings(e: &EditSettings) -> EditSettings {
    let mut e = e.clone();
    e.versions.clear();
    e.default_version_id = None;
    e.xmp_provenance = Default::default();
    e
}

fn parse_version_settings(json: &str) -> Option<EditSettings> {
    serde_json::from_str::<EditSettings>(json)
        .ok()
        .map(|e| version_snapshot_settings(&e))
}

fn same_settings(a: &str, b: &str) -> bool {
    match (parse_version_settings(a), parse_version_settings(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

// ---------------------------------------------------------------------------------------------
// Read
// ---------------------------------------------------------------------------------------------

/// Shows the photo's catalog versions as its named versions (called by `read_metadata`).
///
/// The catalog wins over `apa:VersionsJson`; versions only the property has (an older Rust
/// build's, not yet migrated) are listed after the catalog's. A photo with no develop settings
/// but catalog versions gets identity settings to carry them.
pub fn attach(photo: &Path, edits: &mut Option<EditSettings>, technical: &TechnicalMeta) {
    let Some(roots) = Roots::for_photo(photo) else {
        return;
    };
    let Lookup::Exact(found) = find(photo, &roots) else {
        return;
    };
    let Some(root) = roots.root(found.storage) else {
        return;
    };
    let is_raw = is_raw_photo(photo);
    let geometry = DevelopGeometry::from_technical(technical);
    let mut attached = Vec::new();
    for v in found.catalog["versions"].as_array().into_iter().flatten() {
        let Some(uuid) = uuid_of(v) else { continue };
        let settings = version_settings(
            &v["snapshot"]["settings"],
            load_extras(root, &uuid).as_ref(),
            is_raw,
            geometry,
        );
        let version = EditVersion {
            id: version_id_for_uuid(&uuid),
            name: v["name"].as_str().unwrap_or_default().to_string(),
            settings_json: serde_json::to_string(&settings).unwrap_or_default(),
        };
        attached.push((uuid, version));
    }
    let state = CatalogReadState {
        photo: photo.to_path_buf(),
        versions: attached.clone(),
        default_version: found.catalog["defaultVersionID"].as_str().map(str::to_ascii_uppercase),
    };
    if attached.is_empty() && edits.as_ref().is_none_or(|e| e.versions.is_empty()) {
        if let Some(e) = edits.as_mut() {
            e.xmp_provenance.set_catalog(state);
        }
        return;
    }
    let e = edits.get_or_insert_with(|| {
        let mut e = EditSettings::default();
        // A basis without versions: they live in the catalog, not in any packet.
        develop_xmp::attach_read_context(&mut e, photo, photo, technical);
        e
    });
    let created_at = found.catalog["createdAt"].as_str().unwrap_or_default();
    let legacy_default = e.default_version_id;
    let legacy: Vec<EditVersion> = std::mem::take(&mut e.versions)
        .into_iter()
        .filter(|v| {
            let seeded = seeded_uuid(created_at, v.id);
            !attached.iter().any(|(u, a)| a.id == v.id || *u == seeded)
        })
        .collect();
    e.versions = attached.iter().map(|(_, v)| v.clone()).chain(legacy).collect();
    e.default_version_id = match &state.default_version {
        Some(uuid) => attached.iter().find(|(u, _)| u == uuid).map(|(_, v)| v.id),
        None => legacy_default.filter(|id| e.versions.iter().any(|v| v.id == *id)),
    };
    e.xmp_provenance.set_catalog(state);
}

// ---------------------------------------------------------------------------------------------
// Write
// ---------------------------------------------------------------------------------------------

/// Stores `edits.versions` in the photo's version catalog before a save. Returns whether the
/// catalog holds them, in which case the carriers drop `apa:VersionsJson`; otherwise (a
/// newer-schema catalog, an unwritable folder and fallback) the property keeps them.
///
/// `geometry` is called only when a crop has to be converted and the read didn't record one.
pub fn sync(
    photo: &Path,
    edits: &EditSettings,
    geometry: impl FnOnce() -> Option<DevelopGeometry>,
) -> bool {
    let Some(roots) = Roots::for_photo(photo) else {
        return false;
    };
    match sync_with(photo, edits, &roots, geometry) {
        Ok(in_catalog) => in_catalog,
        Err(err) => {
            eprintln!(
                "[photo-versions] Named versions stay in the XMP for {}: {err:#}",
                photo.display()
            );
            false
        }
    }
}

fn sync_with(
    photo: &Path,
    edits: &EditSettings,
    roots: &Roots,
    geometry: impl FnOnce() -> Option<DevelopGeometry>,
) -> Result<bool> {
    let state = edits
        .xmp_provenance
        .catalog()
        .filter(|s| s.photo == photo || canonical_path(&s.photo) == canonical_path(photo));
    let mut geometry = LazyGeometry::new(
        edits.xmp_provenance.data().and_then(|d| d.geometry),
        geometry,
    );
    let (mut catalog, storage) = match find(photo, roots) {
        Lookup::Newer => return Ok(false),
        Lookup::Exact(found) => (found.catalog, Some(found.storage)),
        Lookup::None => {
            if edits.versions.is_empty() {
                return Ok(true);
            }
            let facts = file_facts(photo).context("hash the photo")?;
            let orientation = geometry.get().map(|g| g.orientation);
            let now = iso8601(now_secs());
            let catalog = json!({
                "schemaVersion": SCHEMA_VERSION,
                "source": source_revision(photo, &facts, orientation),
                "createdAt": now,
                "updatedAt": now,
                "versions": [],
            });
            (catalog, None)
        }
    };
    let is_raw = is_raw_photo(photo);
    let created_at_text = catalog["createdAt"].as_str().unwrap_or_default().to_string();
    let created_at = date(&catalog["createdAt"]).context("catalog createdAt")?;
    let now = now_secs().max(created_at);
    let read_root = storage.and_then(|s| roots.root(s)).unwrap_or(&roots.folder).to_path_buf();

    let existing: Vec<Value> = catalog["versions"].as_array().cloned().unwrap_or_default();
    let mut out: Vec<Option<Value>> = existing.iter().cloned().map(Some).collect();
    let mut appended = Vec::new();
    let mut kept: HashSet<String> = HashSet::new();
    let mut id_to_uuid: HashMap<u64, String> = HashMap::new();
    let mut extras: Vec<(String, Value, EditSettings)> = Vec::new();
    let mut changed = false;

    for rv in &edits.versions {
        let seeded = seeded_uuid(&created_at_text, rv.id);
        let index = existing
            .iter()
            .position(|v| uuid_of(v).is_some_and(|u| version_id_for_uuid(&u) == rv.id))
            .or_else(|| existing.iter().position(|v| uuid_of(v).as_deref() == Some(seeded.as_str())));
        let uuid = index.and_then(|i| uuid_of(&existing[i])).unwrap_or(seeded);
        id_to_uuid.insert(rv.id, uuid.clone());
        if !kept.insert(uuid.clone()) {
            continue;
        }
        let rust_settings = parse_version_settings(&rv.settings_json)
            .with_context(|| format!("read named version \"{}\"", rv.name))?;
        let name = rv.name.trim();

        let Some(i) = index else {
            let settings = snapshot_settings(&rust_settings, None, is_raw, geometry.get());
            let manifest = dependency_manifest(&settings, None)?;
            let name = if name.is_empty() {
                format!("Version {}", existing.len() + appended.len() + 1)
            } else {
                name.to_string()
            };
            appended.push(json!({
                "createdAt": iso8601(now),
                "createdByAppBuild": APP_BUILD,
                "createdByAppVersion": env!("CARGO_PKG_VERSION"),
                "id": uuid,
                "name": name,
                "snapshot": {
                    "dependencyManifest": manifest,
                    "settings": settings,
                    "settingsSchemaVersion": SETTINGS_SCHEMA_VERSION,
                },
                "updatedAt": iso8601(now),
            }));
            extras.push((uuid, settings, rust_settings));
            changed = true;
            continue;
        };

        let current = &existing[i];
        let current_name = current["name"].as_str().unwrap_or_default();
        // What this app changed: against the version as read, else as it is now.
        let (name_changed, settings_changed) = match state.and_then(|s| s.version(&uuid)) {
            Some(read) => (
                rv.name != read.name,
                !same_settings(&read.settings_json, &rv.settings_json),
            ),
            None => {
                let now_settings = version_settings(
                    &current["snapshot"]["settings"],
                    load_extras(&read_root, &uuid).as_ref(),
                    is_raw,
                    geometry.get(),
                );
                (rv.name != current_name, rust_settings != now_settings)
            }
        };
        let name_changed = name_changed && !name.is_empty() && name != current_name;
        if !name_changed && !settings_changed {
            continue;
        }
        let mut v = current.clone();
        if name_changed {
            v["name"] = json!(name);
        }
        if settings_changed {
            let previous = &current["snapshot"];
            let settings = snapshot_settings(
                &rust_settings,
                Some(&previous["settings"]),
                is_raw,
                geometry.get(),
            );
            let manifest = dependency_manifest(&settings, Some(previous))?;
            v["snapshot"] = json!({
                "dependencyManifest": manifest,
                "settings": settings,
                "settingsSchemaVersion": SETTINGS_SCHEMA_VERSION,
            });
            extras.push((uuid.clone(), settings, rust_settings));
        }
        let version_created = date(&current["createdAt"]).unwrap_or(now);
        v["updatedAt"] = json!(iso8601(now.max(version_created)));
        out[i] = Some(v);
        changed = true;
    }

    // Versions removed here. Only those these settings were read with: one SwiftUI added after
    // the read is kept.
    let mut removed = Vec::new();
    for (i, v) in existing.iter().enumerate() {
        let Some(uuid) = uuid_of(v) else { continue };
        if !kept.contains(&uuid) && state.is_some_and(|s| s.version(&uuid).is_some()) {
            out[i] = None;
            removed.push(uuid);
            changed = true;
        }
    }
    let versions: Vec<Value> = out.into_iter().flatten().chain(appended).collect();
    let ids: HashSet<String> = versions.iter().filter_map(uuid_of).collect();

    let current_default = catalog["defaultVersionID"].as_str().map(str::to_ascii_uppercase);
    let rust_default = edits
        .default_version_id
        .and_then(|id| id_to_uuid.get(&id).cloned());
    let rust_changed_default = match state {
        Some(s) => rust_default != s.default_version,
        None => rust_default.is_some(),
    };
    let default = if rust_changed_default {
        rust_default
    } else {
        current_default.clone()
    }
    .filter(|u| ids.contains(u));
    let current_active = catalog["activeVersionID"].as_str().map(str::to_ascii_uppercase);
    let active = current_active.clone().filter(|u| ids.contains(u));
    changed |= default != current_default || active != current_active;
    if !changed {
        return Ok(true);
    }

    let latest_version = versions
        .iter()
        .filter_map(|v| date(&v["updatedAt"]))
        .max()
        .unwrap_or(now);
    let updated_at = date(&catalog["updatedAt"]).unwrap_or(now).max(now).max(latest_version);
    let obj = catalog.as_object_mut().context("catalog is not an object")?;
    obj.insert("versions".into(), Value::Array(versions));
    set_optional(obj, "defaultVersionID", default);
    set_optional(obj, "activeVersionID", active);
    obj.insert("updatedAt".into(), json!(iso8601(updated_at)));
    validate(&catalog)?;

    let root = save_catalog(&catalog, roots)?;
    for (uuid, settings, rust) in &extras {
        save_extras(&root, uuid, settings, rust)
            .with_context(|| format!("save {}", extras_file(&root, uuid).display()))?;
    }
    for uuid in &removed {
        remove_extras(&root, uuid);
        if root != read_root {
            remove_extras(&read_root, uuid);
        }
    }
    Ok(true)
}

fn set_optional(obj: &mut Map<String, Value>, key: &str, value: Option<String>) {
    match value {
        Some(v) => {
            obj.insert(key.into(), json!(v));
        }
        None => {
            obj.remove(key);
        }
    }
}

/// Geometry from the read, or computed once on first use.
struct LazyGeometry<F: FnOnce() -> Option<DevelopGeometry>> {
    value: Option<Option<DevelopGeometry>>,
    compute: Option<F>,
}

impl<F: FnOnce() -> Option<DevelopGeometry>> LazyGeometry<F> {
    fn new(known: Option<DevelopGeometry>, compute: F) -> Self {
        Self {
            value: known.map(Some),
            compute: Some(compute),
        }
    }

    fn get(&mut self) -> Option<DevelopGeometry> {
        if self.value.is_none() {
            self.value = Some(self.compute.take().and_then(|f| f()));
        }
        self.value.flatten()
    }
}

/// `snapshot.settings` for `e`, merged into the version's previous settings. Like SwiftUI's
/// `DevelopVersionSnapshot`, never keeps the transient `sourceHasHDRHeadroom`.
fn snapshot_settings(
    e: &EditSettings,
    previous: Option<&Value>,
    is_raw: bool,
    geometry: Option<DevelopGeometry>,
) -> Value {
    let mut settings = crate::camera_raw_settings::from_edit_settings(e, previous, is_raw, geometry);
    if let Some(obj) = settings.as_object_mut() {
        obj.remove("sourceHasHDRHeadroom");
    }
    settings
}

/// `snapshot.dependencyManifest`. This app never changes masks, watermarks or preserved
/// corrections in a snapshot, so the previous manifest still describes them.
fn dependency_manifest(settings: &Value, previous: Option<&Value>) -> Result<Value> {
    if let Some(previous) = previous
        && DEPENDENCY_KEYS
            .iter()
            .all(|k| previous["settings"].get(*k) == settings.get(*k))
    {
        return Ok(previous
            .get("dependencyManifest")
            .cloned()
            .unwrap_or_else(|| json!([])));
    }
    if has_dependencies(settings) {
        bail!("this app can't record the mask and watermark dependencies of a changed version");
    }
    Ok(json!([]))
}

fn has_dependencies(settings: &Value) -> bool {
    DEPENDENCY_KEYS.iter().any(|k| {
        settings
            .get(*k)
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    })
}

/// The checks SwiftUI's `validateForPersistence` makes on load and save (a catalog that fails
/// them is ignored there), except the hashes of embedded LUT and AI-mask payloads.
fn validate(catalog: &Value) -> Result<()> {
    let sha = catalog["source"]["sha256"].as_str().unwrap_or_default();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        bail!("invalid source hash");
    }
    let created = date(&catalog["createdAt"]).context("invalid createdAt")?;
    let updated = date(&catalog["updatedAt"]).context("invalid updatedAt")?;
    if updated < created {
        bail!("updatedAt precedes createdAt");
    }
    let versions = catalog["versions"].as_array().context("no versions array")?;
    let mut ids = HashSet::new();
    for v in versions {
        let id = uuid_of(v)
            .filter(|u| crate::metadata_sidecar::is_uuid_string(u))
            .context("invalid version id")?;
        if !ids.insert(id) {
            bail!("duplicate version id");
        }
        let v_created = date(&v["createdAt"]).context("invalid version createdAt")?;
        let v_updated = date(&v["updatedAt"]).context("invalid version updatedAt")?;
        if v_created < created || v_updated < v_created || v_updated > updated {
            bail!("version timestamps out of order");
        }
        if v["name"].as_str().is_none_or(|n| n.trim().is_empty()) {
            bail!("empty version name");
        }
        for key in ["createdByAppVersion", "createdByAppBuild"] {
            if !v[key].is_string() {
                bail!("missing {key}");
            }
        }
        let snapshot = &v["snapshot"];
        if snapshot["settingsSchemaVersion"].as_i64() != Some(SETTINGS_SCHEMA_VERSION)
            || !snapshot["settings"].is_object()
            || snapshot["settings"].get("sourceHasHDRHeadroom").is_some_and(|v| !v.is_null())
        {
            bail!("invalid version snapshot");
        }
        let manifest = snapshot["dependencyManifest"].as_array().context("no dependency manifest")?;
        if manifest.is_empty() && has_dependencies(&snapshot["settings"]) {
            // Masks with LUT or AI payloads, watermarks and preserved corrections need entries;
            // plain masks don't.
            let needs = snapshot["settings"]["watermarkLayers"].as_array().is_some_and(|a| !a.is_empty())
                || snapshot["settings"]["unparsedMaskCorrections"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
                || snapshot["settings"]["localAdjustments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|m| m.get("aiMask").is_some_and(|x| !x.is_null()) || m.get("colorTransform").is_some_and(|x| x["lutData"].is_string()));
            if needs {
                bail!("version snapshot is missing its dependency manifest");
            }
        }
    }
    for key in ["activeVersionID", "defaultVersionID"] {
        if let Some(id) = catalog[key].as_str()
            && !ids.contains(&id.to_ascii_uppercase())
        {
            bail!("{key} names no version");
        }
    }
    Ok(())
}

/// Saves under the source hash: in the photo folder, or in the Application Support fallback
/// when the folder can't be written (SwiftUI's `save`). Returns the root written to.
fn save_catalog(catalog: &Value, roots: &Roots) -> Result<PathBuf> {
    let sha = catalog["source"]["sha256"].as_str().context("catalog has no hash")?;
    match save_doc(&catalog_file(&roots.folder, sha), catalog, SCHEMA_VERSION) {
        Ok(()) => {
            invalidate(&catalogs_dir(&roots.folder));
            return Ok(roots.folder.clone());
        }
        Err(e) if is_unwritable(&e) => {}
        Err(e) => return Err(e.into()),
    }
    let fallback = roots
        .fallback
        .as_ref()
        .ok_or_else(|| anyhow!("the photo folder can't be written"))?;
    let index_path = fallback.join("index.versions.json");
    let mut index = match load_doc(&index_path, INDEX_SCHEMA_VERSION)? {
        None => json!({"schemaVersion": INDEX_SCHEMA_VERSION, "entries": []}),
        Some(Loaded::Document(doc)) => doc,
        Some(Loaded::Newer(found)) => {
            bail!("the fallback index was written by a newer version of Photo Agent (schema {found})")
        }
    };
    record_in_index(&mut index, &catalog["source"]);
    save_doc(&catalog_file(fallback, sha), catalog, SCHEMA_VERSION)?;
    save_doc(&index_path, &index, INDEX_SCHEMA_VERSION)?;
    invalidate(&catalogs_dir(fallback));
    Ok(fallback.clone())
}

fn is_unwritable(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|io| {
        matches!(
            io.kind(),
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
        )
    })
}

/// `DevelopVersionFallbackIndex.record`: one entry per hash, sorted by hash.
fn record_in_index(index: &mut Value, source: &Value) {
    let sha = source["sha256"].as_str().unwrap_or_default().to_string();
    let entry = json!({"catalogFilename": format!("{sha}.versions.json"), "source": source});
    let entries = match index.get_mut("entries").and_then(Value::as_array_mut) {
        Some(entries) => entries,
        None => {
            index["entries"] = json!([]);
            index["entries"].as_array_mut().expect("just set")
        }
    };
    entries.retain(|e| e["source"]["sha256"].as_str() != Some(sha.as_str()));
    entries.push(entry);
    entries.sort_by(|a, b| {
        a["source"]["sha256"]
            .as_str()
            .unwrap_or_default()
            .cmp(b["source"]["sha256"].as_str().unwrap_or_default())
    });
}

fn remove_from_index(fallback: &Path, sha: &str, photo: &Path) {
    let index_path = fallback.join("index.versions.json");
    let Ok(Some(Loaded::Document(mut index))) = load_doc(&index_path, INDEX_SCHEMA_VERSION)
    else {
        return;
    };
    let target = canonical_path(photo);
    if let Some(entries) = index.get_mut("entries").and_then(Value::as_array_mut) {
        let before = entries.len();
        entries.retain(|e| {
            !(e["source"]["sha256"].as_str() == Some(sha)
                && e["source"]["canonicalURL"]
                    .as_str()
                    .and_then(path_from_file_url)
                    .is_some_and(|p| p == target))
        });
        if entries.len() != before {
            let _ = save_doc(&index_path, &index, INDEX_SCHEMA_VERSION);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Following this app's own rewrites of the photo
// ---------------------------------------------------------------------------------------------

/// The catalog of the photo's bytes before this app rewrites its embedded metadata.
pub struct BeforeRewrite {
    found: Found,
}

/// Call before rewriting a photo's embedded metadata; pass the result to [`after_rewrite`].
pub fn before_rewrite(photo: &Path) -> Option<BeforeRewrite> {
    let roots = Roots::for_photo(photo)?;
    match find(photo, &roots) {
        Lookup::Exact(found) => Some(BeforeRewrite { found }),
        _ => None,
    }
}

/// Moves the catalog to the photo's new hash after this app rewrote its metadata, then removes
/// the superseded catalog (SwiftUI's `reassociate` + `removeSupersededCatalog`). Best effort:
/// on failure the old catalog stays where SwiftUI can still offer to reassociate it.
pub fn after_rewrite(photo: &Path, before: Option<BeforeRewrite>) {
    let Some(BeforeRewrite { found }) = before else {
        return;
    };
    if let Err(err) = follow_rewrite(photo, found) {
        eprintln!(
            "[photo-versions] Named versions could not follow the rewrite of {}: {err:#}",
            photo.display()
        );
    }
}

fn follow_rewrite(photo: &Path, found: Found) -> Result<()> {
    let roots = Roots::for_photo(photo).context("photo has no folder")?;
    let old_sha = found.catalog["source"]["sha256"].as_str().unwrap_or_default().to_string();
    let facts = file_facts(photo).context("hash the photo")?;
    if facts.sha256 == old_sha {
        return Ok(());
    }
    let mut catalog = found.catalog;
    let source = catalog
        .get_mut("source")
        .and_then(Value::as_object_mut)
        .context("catalog has no source")?;
    source.insert("sha256".into(), json!(facts.sha256));
    source.insert("byteCount".into(), json!(facts.byte_count));
    source.insert("contentModificationDate".into(), json!(iso8601(facts.modified)));
    source.insert("hashCompletedAt".into(), json!(now_iso()));
    source.insert("canonicalURL".into(), json!(source_url(photo)));
    source.insert("filenameAtCreation".into(), json!(file_name(photo)));
    // The rewrite replaced the file, so its old filesystem identity is gone.
    source.remove("fileResourceIdentifier");
    let updated = date(&catalog["updatedAt"]).unwrap_or(0).max(now_secs());
    catalog["updatedAt"] = json!(iso8601(updated));
    validate(&catalog)?;
    let root = save_catalog(&catalog, &roots)?;

    // `removeSupersededCatalog`: only a catalog recorded for this photo's path.
    let target = canonical_path(photo);
    let recorded_here = |doc: &Value| {
        doc["source"]["canonicalURL"]
            .as_str()
            .and_then(path_from_file_url)
            .is_some_and(|p| p == target)
    };
    let mut old = vec![(found.path.clone(), found.storage)];
    for storage in [Storage::Folder, Storage::Fallback] {
        if let Some(r) = roots.root(storage) {
            let path = catalog_file(r, &old_sha);
            if path != found.path {
                old.push((path, storage));
            }
        }
    }
    for (path, storage) in old {
        if path == catalog_file(&root, &facts.sha256) {
            continue;
        }
        let Ok(Some(Loaded::Document(doc))) = load_doc(&path, SCHEMA_VERSION) else {
            continue;
        };
        if doc["source"]["sha256"].as_str() != Some(old_sha.as_str()) || !recorded_here(&doc) {
            continue;
        }
        let _ = std::fs::remove_file(backup_path(&path));
        let _ = std::fs::remove_file(&path);
        if let Some(dir) = path.parent() {
            invalidate(dir);
        }
        if storage == Storage::Fallback
            && let Some(fallback) = &roots.fallback
        {
            remove_from_index(fallback, &old_sha, photo);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ids_come_from_the_uuid_and_stay_clear_of_old_rust_ids() {
        let id = version_id_for_uuid("8F1C2A34-5B6D-4E7F-8091-A2B3C4D5E6F7");
        assert_eq!(id, version_id_for_uuid("8f1c2a34-5b6d-4e7f-8091-a2b3c4d5e6f7"));
        assert!(id >= 1 << 52 && id < 1 << 53);
        assert_ne!(id, version_id_for_uuid("8F1C2A34-5B6D-4E7F-8091-A2B3C4D5E6F8") ^ 1);
    }

    #[test]
    fn file_urls_round_trip_like_foundation_writes_them() {
        let path = Path::new("/Users/me/Pictures/Fjord trip/Ærøy #1.jpg");
        let url = file_url(path);
        assert_eq!(url, "file:///Users/me/Pictures/Fjord%20trip/%C3%86r%C3%B8y%20%231.jpg");
        assert_eq!(path_from_file_url(&url).as_deref(), Some(path));
    }

    #[test]
    fn orange_and_purple_survive_a_swiftui_change_to_the_version() {
        let mut full = EditSettings::default();
        full.hsl[1].saturation = 25.0; // Orange
        full.hsl[6].hue = -12.0; // Purple
        full.hsl[0].saturation = 5.0;
        let extras = json!({"settings": serde_json::to_value(&full).unwrap(), "catalogSettings": {"exposure": 0.1}});
        // SwiftUI changed the version: its catalog values win, the bands it can't hold stay.
        let swift = json!({"exposure2012": 0.5, "hslAdjustments": {"red": {"saturation": 30}}});
        let e = version_settings(&swift, Some(&extras), false, None);
        assert!((e.exposure - 0.5).abs() < 1e-6);
        assert_eq!(e.hsl[0].saturation, 30.0);
        assert_eq!(e.hsl[1].saturation, 25.0);
        assert_eq!(e.hsl[6].hue, -12.0);
    }

    #[test]
    fn numbers_compare_by_value_after_swift_reencodes_them() {
        assert!(json_eq(&json!({"a": 1.0, "b": [0.5]}), &json!({"b": [0.5], "a": 1})));
        assert!(!json_eq(&json!({"a": 1.0}), &json!({"a": 1.5})));
    }

    #[test]
    fn validation_rejects_what_swiftui_would_ignore() {
        let good = json!({
            "schemaVersion": 1,
            "source": {"sha256": "a".repeat(64), "byteCount": 1},
            "createdAt": "2026-03-01T10:00:00Z",
            "updatedAt": "2026-03-01T11:00:00Z",
            "defaultVersionID": "8F1C2A34-5B6D-4E7F-8091-A2B3C4D5E6F7",
            "versions": [{
                "id": "8F1C2A34-5B6D-4E7F-8091-A2B3C4D5E6F7",
                "name": "Warm",
                "createdAt": "2026-03-01T10:30:00Z",
                "updatedAt": "2026-03-01T10:45:00Z",
                "createdByAppVersion": "3.0.0",
                "createdByAppBuild": "746",
                "snapshot": {"settingsSchemaVersion": 1, "settings": {}, "dependencyManifest": []},
            }],
        });
        validate(&good).expect("valid");
        let mut late = good.clone();
        late["versions"][0]["updatedAt"] = json!("2026-03-01T12:00:00Z");
        assert!(validate(&late).is_err());
        let mut dangling = good.clone();
        dangling["defaultVersionID"] = json!("00000000-0000-4000-8000-000000000000");
        assert!(validate(&dangling).is_err());
        let mut unnamed = good.clone();
        unnamed["versions"][0]["name"] = json!("  ");
        assert!(validate(&unnamed).is_err());
        let mut watermark = good;
        watermark["versions"][0]["snapshot"]["settings"]["watermarkLayers"] = json!([{}]);
        assert!(validate(&watermark).is_err());
    }
}
