//! Metadata and Develop templates, shared with SwiftUI's template library.
//!
//! SwiftUI keeps one file per template, `Templates/<UUID>.json` and
//! `Templates/Develop/<UUID>.json`, in its iCloud container when `templates.iCloudEnabled` is on
//! and in Application Support (or the `templatesFolderBookmark` folder) otherwise
//! (`AppPaths.templatesDirectoryResolution`). This module reads and writes those files the way
//! `TemplateStorageService` / `DevelopTemplateStorageService` do:
//!
//! - **Locking:** every write holds SwiftUI's folder reservation on the directory
//!   (`MCPProcessReservation.acquireFolder`).
//! - **Preservation:** an existing file is rewritten as compact sorted-key JSON
//!   (`TemplateJSONPreservation`), keeping keys and fields Rust doesn't model. Only members whose
//!   Rust value changed are rewritten. Rust-only settings go in one top-level string member,
//!   [`EXTENSION_KEY`], which SwiftUI keeps on its own saves (it refuses numeric extensions).
//! - **Deletion:** the file goes to the Trash and a `<UUID>.deleted` tombstone is written; a
//!   tombstone hides only files written before it, and saving clears it (`TemplateTombstone`).
//! - **Concurrency:** saves are three-way: templates Rust didn't change keep whatever SwiftUI
//!   wrote since, and templates SwiftUI added are left alone.
//! - **Migration:** the old `templates.json` / `develop_templates.json` are imported once,
//!   matching by name, then kept as `.pre-swift-compat` backups.
//! - **Bundles:** exports are byte-for-byte SwiftUI's `AagedalTemplates.json` /
//!   `AagedalDevelopTemplates.json`.

use crate::camera_raw_settings::{self, CameraRawJson};
use crate::compat_migrations;
use crate::edits::EditSettings;
use crate::metadata::{ColorLabel, CreatorContactInfo, DigitalSourceType, LocationInfo};
use crate::swift_codable::{self, SwiftJsonFormat};
use crate::templates::{DevelopTemplate, FieldApplyMode, MetadataTemplate};
use crate::variable_provenance::VariableAffixRule;
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Top-level string member holding what only Rust models, as JSON.
pub const EXTENSION_KEY: &str = "aagedalRust";
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const TOMBSTONE_EXTENSION: &str = "deleted";

type Doc = Map<String, Value>;

/// One kind of template file (metadata or Develop).
pub trait TemplateKind {
    type Item: Clone + Serialize;
    const LEGACY_FILE: &'static str;
    const MIGRATION_ID: &'static str;
    const ORDER_FILE: &'static str;
    /// Decodes a file like SwiftUI's `Codable` model does; `None` when SwiftUI would skip it
    /// (including newer schema versions, which stay read-only).
    fn decode(doc: &Doc) -> Option<Self::Item>;
    /// The file for `item`, written over `base` (the current file) when there is one.
    fn encode(item: &Self::Item, base: Option<&Doc>) -> Doc;
    /// The template as SwiftUI's model encodes it, for bundles.
    fn model_json(doc: &Doc) -> Value;
    fn id(item: &Self::Item) -> &str;
    fn set_id(item: &mut Self::Item, id: String);
    fn name(item: &Self::Item) -> &str;
    fn slot(item: &Self::Item) -> Option<u8>;
    fn set_slot(item: &mut Self::Item, slot: Option<u8>);
    fn read_legacy(path: &Path) -> Option<Vec<Self::Item>>;
}

struct Entry {
    doc: Doc,
    hidden: bool,
}

/// A template directory plus what Rust last read from or wrote to it.
pub struct Library<K: TemplateKind> {
    dir: PathBuf,
    state_dir: PathBuf,
    legacy: PathBuf,
    writable: bool,
    /// Template id → the Rust template as last handed out or saved.
    baseline: Mutex<HashMap<String, Value>>,
    _kind: PhantomData<K>,
}

impl<K: TemplateKind> Library<K> {
    /// `writable` is false while Templates sync is on but iCloud is unreachable: SwiftUI then
    /// reads the local folder but refuses to write to it.
    pub fn new(dir: PathBuf, state_dir: PathBuf, legacy: PathBuf, writable: bool) -> Self {
        Self {
            dir,
            state_dir,
            legacy,
            writable,
            baseline: Mutex::new(HashMap::new()),
            _kind: PhantomData,
        }
    }

    fn lock(&self) -> anyhow::Result<crate::reservation_lock::ReservationLease> {
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("create {}", self.dir.display()))?;
        crate::reservation_lock::acquire_folder_waiting(&self.dir, LOCK_TIMEOUT)
            .map_err(|err| anyhow::anyhow!("template folder is busy: {err}"))
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn tombstone(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.{TOMBSTONE_EXTENSION}"))
    }

    /// Every readable template file by id, flagged when a tombstone hides it.
    fn read_docs(&self) -> BTreeMap<String, Entry> {
        let mut docs = BTreeMap::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return docs;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            // `.<name>.json.icloud` placeholders and temp files are skipped.
            if name.starts_with('.') || path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(doc) = std::fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|v| v.as_object().cloned())
            else {
                continue;
            };
            let Some(id) = doc
                .get("id")
                .and_then(Value::as_str)
                .and_then(swift_codable::normalize_uuid)
            else {
                continue;
            };
            let hidden = self.is_hidden(&path, &id);
            docs.entry(id).or_insert(Entry { doc, hidden });
        }
        docs
    }

    /// `TemplateTombstone.hides`: a marker hides a file written (or moved into the folder) no
    /// later than the recorded deletion. Unknown dates count as hidden.
    fn is_hidden(&self, file: &Path, id: &str) -> bool {
        let marker = self.tombstone(id);
        let Ok(marker_meta) = std::fs::metadata(&marker) else {
            return false;
        };
        let deleted_at = std::fs::read(&marker)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| {
                v.get("deletedAt")
                    .and_then(Value::as_str)
                    .and_then(swift_codable::parse_iso8601)
            })
            .map(SystemTime::from)
            .or_else(|| marker_meta.modified().ok());
        let Some(deleted_at) = deleted_at else {
            return true;
        };
        match written_at(file) {
            Some(written) => deleted_at >= written,
            None => true,
        }
    }

    fn write_doc(&self, id: &str, doc: Doc) -> anyhow::Result<()> {
        let bytes = swift_codable::to_swift_json(&Value::Object(doc), SwiftJsonFormat::COMPACT_SORTED);
        let path = self.file(id);
        if std::fs::read(&path).ok().as_deref() != Some(bytes.as_bytes()) {
            swift_codable::write_atomic(&path, bytes.as_bytes())
                .with_context(|| format!("write {}", path.display()))?;
        }
        let marker = self.tombstone(id);
        if marker.exists() {
            std::fs::remove_file(&marker).with_context(|| format!("remove {}", marker.display()))?;
        }
        Ok(())
    }

    fn delete_doc(&self, id: &str) -> anyhow::Result<()> {
        move_to_trash(&self.file(id))?;
        // The template is already gone; a missing marker only risks a stale copy returning.
        let marker = format!(
            r#"{{"id":"{id}","deletedAt":"{}"}}"#,
            swift_codable::iso8601_now()
        );
        if let Err(err) = swift_codable::write_atomic(&self.tombstone(id), marker.as_bytes()) {
            eprintln!("Could not record template deletion: {err}");
        }
        Ok(())
    }

    fn order_path(&self) -> PathBuf {
        self.state_dir.join(K::ORDER_FILE)
    }

    /// Imports the old Rust file once. Templates whose name is already in the library are
    /// skipped, and a shortcut slot another template owns is dropped (`importBundle`).
    fn migrate(&self) -> anyhow::Result<()> {
        if compat_migrations::is_done_in(&self.state_dir, K::MIGRATION_ID) {
            return Ok(());
        }
        let Some(legacy) = K::read_legacy(&self.legacy) else {
            compat_migrations::mark_done_in(&self.state_dir, K::MIGRATION_ID, 0, "no legacy file")?;
            return Ok(());
        };
        if !self.writable {
            bail!("the template library is read-only while iCloud is unavailable");
        }
        let _lease = self.lock()?;
        let docs = self.read_docs();
        let mut names = HashSet::new();
        let mut slots = HashSet::new();
        for entry in docs.values().filter(|e| !e.hidden) {
            if let Some(item) = K::decode(&entry.doc) {
                names.insert(K::name(&item).to_lowercase());
                slots.extend(K::slot(&item));
            }
        }
        let mut imported = 0;
        for mut item in legacy {
            if !names.insert(K::name(&item).to_lowercase()) {
                continue;
            }
            let id = swift_codable::normalize_uuid(K::id(&item))
                .filter(|id| !docs.contains_key(id))
                .unwrap_or_else(|| {
                    swift_codable::uuid_from_seed(&format!("{}:{}", K::MIGRATION_ID, K::id(&item)))
                });
            K::set_id(&mut item, id.clone());
            if let Some(slot) = K::slot(&item)
                && !slots.insert(slot)
            {
                K::set_slot(&mut item, None);
            }
            self.write_doc(&id, K::encode(&item, None))?;
            imported += 1;
        }
        compat_migrations::mark_done_in(&self.state_dir, K::MIGRATION_ID, imported, "")?;
        compat_migrations::retire_legacy_file(&self.legacy)?;
        Ok(())
    }

    /// A cheap fingerprint of the folder (every entry's name, size and modification time, plus
    /// Rust's order file) that changes whenever SwiftUI, iCloud or another Rust instance adds,
    /// rewrites, deletes or tombstones a template, without reading any file.
    pub fn change_stamp(&self) -> Vec<(String, u64, Option<SystemTime>)> {
        let meta = |name: String, path: &Path| {
            std::fs::metadata(path)
                .ok()
                .map(|m| (name, m.len(), m.modified().ok()))
        };
        let mut stamp: Vec<_> = std::fs::read_dir(&self.dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| meta(e.file_name().to_string_lossy().into_owned(), &e.path()))
                    .collect()
            })
            .unwrap_or_default();
        stamp.sort();
        stamp.extend(meta(format!("<order>{}", K::ORDER_FILE), &self.order_path()));
        stamp
    }

    /// The library's templates, in Rust's own order (then by name, as SwiftUI lists them).
    pub fn load(&self) -> Vec<K::Item> {
        let mut pending_legacy = None;
        if let Err(err) = self.migrate() {
            eprintln!("Could not move templates into the shared library: {err:#}");
            pending_legacy = K::read_legacy(&self.legacy);
        }
        let mut items: Vec<K::Item> = self
            .read_docs()
            .values()
            .filter(|e| !e.hidden)
            .filter_map(|e| K::decode(&e.doc))
            .collect();
        let order: Vec<String> = std::fs::read(self.order_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let rank: HashMap<&str, usize> =
            order.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        items.sort_by(|a, b| {
            let ra = rank.get(K::id(a)).copied().unwrap_or(usize::MAX);
            let rb = rank.get(K::id(b)).copied().unwrap_or(usize::MAX);
            ra.cmp(&rb)
                .then_with(|| K::name(a).to_lowercase().cmp(&K::name(b).to_lowercase()))
        });
        *self.baseline.lock().unwrap_or_else(|e| e.into_inner()) = items
            .iter()
            .filter_map(|item| Some((K::id(item).to_string(), serde_json::to_value(item).ok()?)))
            .collect();
        if let Some(legacy) = pending_legacy {
            let names: HashSet<String> = items.iter().map(|i| K::name(i).to_lowercase()).collect();
            items.extend(
                legacy
                    .into_iter()
                    .filter(|i| !names.contains(&K::name(i).to_lowercase())),
            );
        }
        items
    }

    /// Saves Rust's whole list. Templates Rust didn't change since it loaded them are left as
    /// they are on disk; templates Rust dropped are deleted.
    pub fn save(&self, items: &[K::Item]) -> anyhow::Result<()> {
        if !self.writable {
            bail!("the template library is read-only while iCloud is unavailable");
        }
        let items = with_unique_ids::<K>(items);
        let _lease = self.lock()?;
        let docs = self.read_docs();
        let mut baseline = self.baseline.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = HashMap::new();
        for item in &items {
            let id = K::id(item).to_string();
            let value = serde_json::to_value(item)?;
            let unchanged = baseline.get(&id) == Some(&value);
            let entry = docs.get(&id);
            if let Some(visible) = entry.filter(|e| !e.hidden) {
                if !unchanged {
                    self.write_doc(&id, K::encode(item, Some(&visible.doc)))?;
                }
            } else if !unchanged {
                self.write_doc(&id, K::encode(item, entry.map(|e| &e.doc)))?;
            }
            // Otherwise it was deleted elsewhere since Rust loaded it: only a new edit brings it
            // back.
            next.insert(id, value);
        }
        for id in baseline.keys() {
            if !next.contains_key(id)
                && docs.get(id).is_some_and(|e| !e.hidden)
            {
                self.delete_doc(id)?;
            }
        }
        *baseline = next;
        let order: Vec<&str> = items.iter().map(|i| K::id(i)).collect();
        // Skipped when unchanged, so the live-reload fingerprint only moves for real changes.
        if let Ok(json) = serde_json::to_vec(&order)
            && std::fs::read(self.order_path()).ok().as_deref() != Some(json.as_slice())
        {
            let _ = swift_codable::write_atomic(&self.order_path(), &json);
        }
        Ok(())
    }

    /// The SwiftUI bundle (`exportAll`) for `items`: templates as SwiftUI's model encodes them,
    /// sorted by name, pretty-printed with sorted keys.
    pub fn bundle_json(&self, items: &[K::Item], kind: Option<&str>) -> String {
        let docs = self.read_docs();
        let mut templates: Vec<(String, Value)> = with_unique_ids::<K>(items)
            .iter()
            .map(|item| {
                let base = docs.get(K::id(item)).map(|e| &e.doc);
                (K::name(item).to_lowercase(), K::model_json(&K::encode(item, base)))
            })
            .collect();
        templates.sort_by(|a, b| a.0.cmp(&b.0));
        let mut bundle = Map::new();
        bundle.insert("exportedAt".into(), Value::from(swift_codable::iso8601_now()));
        if let Some(kind) = kind {
            bundle.insert("kind".into(), Value::from(kind));
        }
        bundle.insert("schemaVersion".into(), Value::from(1));
        bundle.insert(
            "templates".into(),
            Value::Array(templates.into_iter().map(|(_, t)| t).collect()),
        );
        bundle.insert("version".into(), Value::from(1));
        swift_codable::to_swift_json(&Value::Object(bundle), SwiftJsonFormat::PRETTY_SORTED)
    }
}

/// When a file was last written or moved into its folder (modification or status change).
fn written_at(file: &Path) -> Option<SystemTime> {
    let meta = std::fs::metadata(file).ok()?;
    let modified = meta.modified().ok();
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        u64::try_from(meta.ctime())
            .ok()
            .map(|secs| SystemTime::UNIX_EPOCH + Duration::new(secs, meta.ctime_nsec() as u32))
    };
    #[cfg(not(unix))]
    let changed: Option<SystemTime> = None;
    modified.into_iter().chain(changed).max()
}

/// Template ids as SwiftUI needs them: UUIDs, unique within the list. Rust ids that aren't
/// UUIDs (older Develop presets) and duplicates map to stable derived UUIDs.
fn with_unique_ids<K: TemplateKind>(items: &[K::Item]) -> Vec<K::Item> {
    let mut seen = HashSet::new();
    items
        .iter()
        .map(|item| {
            let mut item = item.clone();
            let raw = K::id(&item).to_string();
            let mut id = swift_codable::normalize_uuid(&raw)
                .unwrap_or_else(|| swift_codable::uuid_from_seed(&raw));
            let mut n = 1;
            while !seen.insert(id.clone()) {
                id = swift_codable::uuid_from_seed(&format!("{raw}#{n}"));
                n += 1;
            }
            K::set_id(&mut item, id);
            item
        })
        .collect()
}

/// `FileManager.trashItem`, as SwiftUI deletes templates. Elsewhere, or if the Trash refuses,
/// the file is removed. Tests never use the real Trash.
fn move_to_trash(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    #[cfg(all(target_os = "macos", not(test)))]
    {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        if NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .is_ok()
        {
            return Ok(());
        }
    }
    std::fs::remove_file(path).with_context(|| format!("delete {}", path.display()))
}

fn schema_version_ok(doc: &Doc, absent_is_legacy: bool) -> bool {
    match doc.get("schemaVersion") {
        None => absent_is_legacy,
        Some(v) => v.as_i64() == Some(1),
    }
}

fn slot_of(doc: &Doc) -> Option<Option<u8>> {
    match doc.get("shortcutSlot") {
        None | Some(Value::Null) => Some(None),
        Some(v) => {
            let slot = v.as_i64()?;
            Some(u8::try_from(slot).ok().filter(|s| (1..=9).contains(s)))
        }
    }
}

/// Sets `shortcutSlot` unless the file's value already means the same to Rust (SwiftUI allows
/// any integer; Rust only uses 1–9).
fn put_slot(doc: &mut Doc, slot: Option<u8>, was: Option<u8>) {
    if slot == was {
        return;
    }
    match slot {
        Some(slot) => {
            doc.insert("shortcutSlot".into(), Value::from(slot));
        }
        None => {
            doc.remove("shortcutSlot");
        }
    }
}

fn extension_json<T: for<'de> Deserialize<'de>>(doc: &Doc) -> Option<T> {
    serde_json::from_str(doc.get(EXTENSION_KEY)?.as_str()?).ok()
}

// ---------------------------------------------------------------------------
// Metadata templates
// ---------------------------------------------------------------------------

/// `Templates/<UUID>.json`: `MetadataTemplate`.
pub struct MetadataKind;

/// Rust template settings with no SwiftUI field.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct MetadataExtension {
    headline_mode: FieldApplyMode,
    description_mode: FieldApplyMode,
    append_keywords: bool,
    append_persons: bool,
    location_shown: LocationInfo,
    gps_latitude: Option<f64>,
    gps_longitude: Option<f64>,
    contact: CreatorContactInfo,
    rating: Option<u8>,
    color_label: Option<ColorLabel>,
}

impl MetadataExtension {
    fn of(t: &MetadataTemplate) -> Self {
        Self {
            headline_mode: t.headline_mode,
            description_mode: t.description_mode,
            append_keywords: t.append_keywords,
            append_persons: t.append_persons,
            location_shown: t.location_shown.clone(),
            gps_latitude: t.gps_latitude,
            gps_longitude: t.gps_longitude,
            contact: t.contact.clone(),
            rating: t.rating,
            color_label: t.color_label,
        }
    }

    fn apply(self, t: &mut MetadataTemplate) {
        t.headline_mode = self.headline_mode;
        t.description_mode = self.description_mode;
        t.append_keywords = self.append_keywords;
        t.append_persons = self.append_persons;
        t.location_shown = self.location_shown;
        t.gps_latitude = self.gps_latitude;
        t.gps_longitude = self.gps_longitude;
        t.contact = self.contact;
        t.rating = self.rating;
        t.color_label = self.color_label;
    }

    fn value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// SwiftUI `TemplateField.fieldKey`s Rust templates carry.
const FIELD_KEYS: [&str; 20] = [
    "title",
    "description",
    "keywords",
    "personShown",
    "creator",
    "copyright",
    "rightsUsageTerms",
    "credit",
    "source",
    "event",
    "instructions",
    "jobId",
    "descriptionWriter",
    "creatorJobTitle",
    "sublocation",
    "city",
    "provinceState",
    "country",
    "countryCode",
    "digitalSourceType",
];

fn normalized_creators(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && seen.insert(v.clone()))
        .collect()
}

/// `IPTCMetadata.creatorTransportValue`: one creator as text, several as a JSON array.
fn creator_transport(creators: &[String]) -> String {
    let values = normalized_creators(creators.iter().cloned());
    match values.len() {
        0 => String::new(),
        1 => values[0].clone(),
        _ => swift_codable::to_swift_json(
            &Value::from(values),
            SwiftJsonFormat {
                pretty: false,
                sorted_keys: false,
                escape_slashes: true,
            },
        ),
    }
}

/// `IPTCMetadata.creators(fromTransportValue:)`.
fn creators_from_transport(value: &str) -> Vec<String> {
    match serde_json::from_str::<Vec<String>>(value) {
        Ok(list) => normalized_creators(list),
        Err(_) => normalized_creators([value.to_string()]),
    }
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn field_value(t: &MetadataTemplate, key: &str) -> String {
    match key {
        "title" => t.headline.clone(),
        "description" => t.description.clone(),
        "keywords" => t.keywords.join(", "),
        "personShown" => t.person_shown.join(", "),
        "creator" => creator_transport(&t.creators),
        "copyright" => t.copyright.clone(),
        "rightsUsageTerms" => t.rights_usage_terms.clone(),
        "credit" => t.credit.clone(),
        "source" => t.source.clone(),
        "event" => t.event.clone(),
        "instructions" => t.instructions.clone(),
        "jobId" => t.job_id.clone(),
        "descriptionWriter" => t.caption_writer.clone(),
        "creatorJobTitle" => t.creator_job_title.clone(),
        "sublocation" => t.location_created.sublocation.clone(),
        "city" => t.location_created.city.clone(),
        "provinceState" => t.location_created.state.clone(),
        "country" => t.location_created.country.clone(),
        "countryCode" => t.location_created.country_code.clone(),
        // SwiftUI stores the NewsCodes identifier (`DigitalSourceType.rawValue`).
        "digitalSourceType" => t
            .digital_source_type
            .uri()
            .and_then(|uri| uri.rsplit('/').next())
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

fn set_field(t: &mut MetadataTemplate, key: &str, value: &str) {
    let text = value.to_string();
    match key {
        "title" => t.headline = text,
        "description" => t.description = text,
        "keywords" => t.keywords = split_list(value),
        "personShown" => t.person_shown = split_list(value),
        "creator" => t.creators = creators_from_transport(value),
        "copyright" => t.copyright = text,
        "rightsUsageTerms" => t.rights_usage_terms = text,
        "credit" => t.credit = text,
        "source" => t.source = text,
        "event" => t.event = text,
        "instructions" => t.instructions = text,
        "jobId" => t.job_id = text,
        "descriptionWriter" => t.caption_writer = text,
        "creatorJobTitle" => t.creator_job_title = text,
        "sublocation" => t.location_created.sublocation = text,
        "city" => t.location_created.city = text,
        "provinceState" => t.location_created.state = text,
        "country" => t.location_created.country = text,
        "countryCode" => t.location_created.country_code = text,
        "digitalSourceType" => t.digital_source_type = DigitalSourceType::from_uri_or_label(value),
        _ => {}
    }
}

/// SwiftUI `VariableAffixRule` (all members required, `id` a UUID).
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct SwiftAffix {
    id: String,
    variable_token: String,
    prefix: String,
    suffix: String,
    is_enabled: bool,
}

/// Per-field affix overrides: Rust key and SwiftUI field key.
const AFFIX_FIELDS: [(&str, &str); 2] = [
    ("description", "description"),
    ("extended_description", "extendedDescription"),
];

fn swift_affixes(rules: Option<&Vec<VariableAffixRule>>) -> Vec<SwiftAffix> {
    rules
        .map(|rules| {
            rules
                .iter()
                .map(|r| SwiftAffix {
                    id: swift_codable::normalize_uuid(&r.id)
                        .unwrap_or_else(|| swift_codable::uuid_from_seed(&r.id)),
                    variable_token: r.variable_token.clone(),
                    prefix: r.prefix.clone(),
                    suffix: r.suffix.clone(),
                    is_enabled: r.is_enabled,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn decode_metadata(doc: &Doc) -> Option<MetadataTemplate> {
    if !schema_version_ok(doc, true) {
        return None;
    }
    let id = swift_codable::normalize_uuid(doc.get("id")?.as_str()?)?;
    let name = doc.get("name")?.as_str()?.to_string();
    let template_type = doc
        .get("templateType")
        .or_else(|| doc.get("presetType"))?
        .as_str()?;
    if !matches!(template_type, "Full" | "Per Field") {
        return None;
    }
    let shortcut_slot = slot_of(doc)?;
    let process_instantly = match doc.get("processInstantly") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool()?,
    };
    let fields: &[Value] = match doc.get("fields") {
        None | Some(Value::Null) => &[],
        Some(v) => v.as_array()?,
    };

    let mut t = MetadataTemplate {
        id,
        name,
        shortcut_slot,
        process_instantly,
        ..Default::default()
    };
    extension_json::<MetadataExtension>(doc)
        .unwrap_or_default()
        .apply(&mut t);
    let mut seen = HashSet::new();
    for field in fields {
        let field = field.as_object()?;
        swift_codable::normalize_uuid(field.get("id")?.as_str()?)?;
        let key = field.get("fieldKey")?.as_str()?;
        let value = field.get("templateValue")?.as_str()?;
        if !seen.insert(key.to_string()) {
            continue;
        }
        set_field(&mut t, key, value);
        if let Some((rust_key, _)) = AFFIX_FIELDS.iter().find(|(_, k)| *k == key)
            && let Some(rules) = field.get("variableAffixes").and_then(|v| {
                serde_json::from_value::<Vec<SwiftAffix>>(v.clone()).ok()
            })
            && !rules.is_empty()
        {
            t.field_affix_overrides.insert(
                rust_key.to_string(),
                rules
                    .into_iter()
                    .map(|r| VariableAffixRule {
                        id: r.id,
                        variable_token: r.variable_token,
                        prefix: r.prefix,
                        suffix: r.suffix,
                        is_enabled: r.is_enabled,
                    })
                    .collect(),
            );
        }
    }
    Some(t)
}

fn encode_metadata(t: &MetadataTemplate, base: Option<&Doc>) -> Doc {
    let was = base.and_then(decode_metadata).unwrap_or_else(|| MetadataTemplate {
        process_instantly: false,
        ..Default::default()
    });
    let mut doc = base.cloned().unwrap_or_default();
    doc.insert("schemaVersion".into(), Value::from(1));
    doc.insert("id".into(), Value::from(t.id.clone()));
    doc.insert("name".into(), Value::from(t.name.clone()));
    let template_type = doc
        .get("templateType")
        .or_else(|| doc.get("presetType"))
        .and_then(Value::as_str)
        .unwrap_or("Full")
        .to_string();
    doc.remove("presetType");
    doc.insert("templateType".into(), Value::from(template_type));
    put_slot(&mut doc, t.shortcut_slot, was.shortcut_slot);
    doc.insert("processInstantly".into(), Value::Bool(t.process_instantly));

    let mut fields: Vec<Value> = doc
        .get("fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let position = |fields: &[Value], key: &str| {
        fields
            .iter()
            .position(|f| f.get("fieldKey").and_then(Value::as_str) == Some(key))
    };
    for key in FIELD_KEYS {
        let new = field_value(t, key);
        if new == field_value(&was, key) {
            continue;
        }
        match position(&fields, key) {
            Some(i) if new.is_empty() => {
                fields.remove(i);
            }
            Some(i) => {
                if let Some(field) = fields[i].as_object_mut() {
                    field.insert("templateValue".into(), Value::from(new));
                }
            }
            None if new.is_empty() => {}
            None => {
                let mut field = Map::new();
                field.insert("id".into(), Value::from(swift_codable::new_uuid()));
                field.insert("fieldKey".into(), Value::from(key));
                field.insert("templateValue".into(), Value::from(new));
                fields.push(Value::Object(field));
            }
        }
    }
    for (rust_key, field_key) in AFFIX_FIELDS {
        let new = swift_affixes(t.field_affix_overrides.get(rust_key));
        if new == swift_affixes(was.field_affix_overrides.get(rust_key)) {
            continue;
        }
        // Affix overrides live on their field; without the field there is nowhere to keep them.
        if let Some(i) = position(&fields, field_key)
            && let Some(field) = fields[i].as_object_mut()
        {
            if new.is_empty() {
                field.remove("variableAffixes");
            } else if let Ok(value) = serde_json::to_value(&new) {
                field.insert("variableAffixes".into(), value);
            }
        }
    }
    doc.insert("fields".into(), Value::Array(fields));

    let extension = MetadataExtension::of(t).value();
    if extension != MetadataExtension::of(&was).value() || base.is_none() {
        if extension == MetadataExtension::default().value() {
            doc.remove(EXTENSION_KEY);
        } else {
            doc.insert(EXTENSION_KEY.into(), Value::from(extension.to_string()));
        }
    }
    doc
}

impl TemplateKind for MetadataKind {
    type Item = MetadataTemplate;
    const LEGACY_FILE: &'static str = "templates.json";
    const MIGRATION_ID: &'static str = "metadata-templates-v1";
    const ORDER_FILE: &'static str = "metadata_template_order.json";

    fn decode(doc: &Doc) -> Option<MetadataTemplate> {
        decode_metadata(doc)
    }

    fn encode(item: &MetadataTemplate, base: Option<&Doc>) -> Doc {
        encode_metadata(item, base)
    }

    fn model_json(doc: &Doc) -> Value {
        let mut out = Map::new();
        let fields: Vec<Value> = doc
            .get("fields")
            .and_then(Value::as_array)
            .map(|fields| {
                fields
                    .iter()
                    .filter_map(Value::as_object)
                    .map(|f| {
                        let mut field = Map::new();
                        for key in ["id", "fieldKey", "templateValue"] {
                            if let Some(v) = f.get(key) {
                                field.insert(key.into(), v.clone());
                            }
                        }
                        if let Some(rules) = f.get("variableAffixes").and_then(Value::as_array)
                            && !rules.is_empty()
                        {
                            field.insert("variableAffixes".into(), Value::from(rules.clone()));
                        }
                        Value::Object(field)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.insert("fields".into(), Value::Array(fields));
        for key in ["id", "name"] {
            if let Some(v) = doc.get(key) {
                out.insert(key.into(), v.clone());
            }
        }
        out.insert(
            "processInstantly".into(),
            doc.get("processInstantly").cloned().unwrap_or(Value::Bool(false)),
        );
        out.insert("schemaVersion".into(), Value::from(1));
        if let Some(slot) = doc.get("shortcutSlot").filter(|v| !v.is_null()) {
            out.insert("shortcutSlot".into(), slot.clone());
        }
        let template_type = doc
            .get("templateType")
            .or_else(|| doc.get("presetType"))
            .cloned()
            .unwrap_or_else(|| Value::from("Full"));
        out.insert("templateType".into(), template_type);
        Value::Object(out)
    }

    fn id(item: &MetadataTemplate) -> &str {
        &item.id
    }

    fn set_id(item: &mut MetadataTemplate, id: String) {
        item.id = id;
    }

    fn name(item: &MetadataTemplate) -> &str {
        &item.name
    }

    fn slot(item: &MetadataTemplate) -> Option<u8> {
        item.shortcut_slot
    }

    fn set_slot(item: &mut MetadataTemplate, slot: Option<u8>) {
        item.shortcut_slot = slot;
    }

    fn read_legacy(path: &Path) -> Option<Vec<MetadataTemplate>> {
        let bytes = std::fs::read(path).ok()?;
        Some(serde_json::from_slice(&bytes).unwrap_or_default())
    }
}

/// Reads an `AagedalTemplates.json` bundle (`TemplateBundle`); `None` if `text` isn't one.
pub fn read_metadata_bundle(text: &str) -> Option<Vec<MetadataTemplate>> {
    read_bundle::<MetadataKind>(text, None)
}

fn read_bundle<K: TemplateKind>(text: &str, kind: Option<&str>) -> Option<Vec<K::Item>> {
    let bundle: Doc = serde_json::from_str(text).ok()?;
    bundle.get("exportedAt")?.as_str()?;
    let version = bundle
        .get("schemaVersion")
        .or_else(|| bundle.get("version"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    if version != 1 {
        return None;
    }
    let found_kind = bundle.get("kind").and_then(Value::as_str);
    match kind {
        Some(expected) if found_kind != Some(expected) => return None,
        None if found_kind.is_some_and(|k| k != "metadata") => return None,
        _ => {}
    }
    let templates = match bundle.get("templates") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => v.as_array()?.clone(),
    };
    Some(
        templates
            .iter()
            .filter_map(Value::as_object)
            .filter_map(K::decode)
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// Develop templates
// ---------------------------------------------------------------------------

/// `Templates/Develop/<UUID>.json`: `DevelopTemplate`.
pub struct DevelopKind;

/// Rust's full settings, valid while the file's `settings` still have `fingerprint`.
#[derive(Serialize, Deserialize)]
struct DevelopExtension {
    fingerprint: String,
    settings: EditSettings,
}

/// Decoder state SwiftUI strips from template settings (`settingsForDevelopTemplate`).
const TEMPLATE_EXCLUDED_SETTINGS: [&str; 6] = [
    "asShotNeutralTemperature",
    "asShotNeutralTint",
    "sourceHasHDRHeadroom",
    "rawDecodeProfile",
    "unparsedMaskCorrections",
    "embeddedRedactionsReviewed",
];

fn settings_of(doc: &Doc) -> Option<&CameraRawJson> {
    doc.get("settings")?.as_object()
}

fn decode_develop(doc: &Doc) -> Option<DevelopTemplate> {
    if !schema_version_ok(doc, true) {
        return None;
    }
    let id = swift_codable::normalize_uuid(doc.get("id")?.as_str()?)?;
    let name = doc.get("name")?.as_str()?.to_string();
    let settings = settings_of(doc)?;
    let shortcut_slot = slot_of(doc)?;
    let include_crop = match doc.get("includesCrop") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool()?,
    };
    let edits = match extension_json::<DevelopExtension>(doc) {
        Some(ext) if ext.fingerprint == camera_raw_settings::fingerprint(settings) => ext.settings,
        // SwiftUI changed the look since Rust saved it: its values win, Rust-only ones stay.
        Some(ext) => {
            let mut edits = ext.settings;
            camera_raw_settings::overlay_camera_raw(settings, &mut edits);
            edits
        }
        None => camera_raw_settings::edits_from_camera_raw(settings),
    };
    Some(DevelopTemplate {
        id,
        name,
        settings: edits,
        include_crop,
        shortcut_slot,
    })
}

fn encode_develop(t: &DevelopTemplate, base: Option<&Doc>) -> Doc {
    let was_slot = base.and_then(decode_develop).and_then(|d| d.shortcut_slot);
    let mut doc = base.cloned().unwrap_or_default();
    doc.insert("schemaVersion".into(), Value::from(1));
    doc.insert("id".into(), Value::from(t.id.clone()));
    doc.insert("name".into(), Value::from(t.name.clone()));
    put_slot(&mut doc, t.shortcut_slot, was_slot);
    doc.insert("includesCrop".into(), Value::Bool(t.include_crop));
    let empty = Map::new();
    let base_settings = base.and_then(settings_of).unwrap_or(&empty);
    let settings = camera_raw_settings::camera_raw_from_edits(&t.settings, base_settings);
    if camera_raw_settings::edits_from_camera_raw(&settings) == t.settings {
        doc.remove(EXTENSION_KEY);
    } else {
        let ext = DevelopExtension {
            fingerprint: camera_raw_settings::fingerprint(&settings),
            settings: t.settings.clone(),
        };
        if let Ok(text) = serde_json::to_string(&ext) {
            doc.insert(EXTENSION_KEY.into(), Value::from(text));
        }
    }
    doc.insert("settings".into(), Value::Object(settings));
    doc
}

impl TemplateKind for DevelopKind {
    type Item = DevelopTemplate;
    const LEGACY_FILE: &'static str = "develop_templates.json";
    const MIGRATION_ID: &'static str = "develop-templates-v1";
    const ORDER_FILE: &'static str = "develop_template_order.json";

    fn decode(doc: &Doc) -> Option<DevelopTemplate> {
        decode_develop(doc)
    }

    fn encode(item: &DevelopTemplate, base: Option<&Doc>) -> Doc {
        encode_develop(item, base)
    }

    fn model_json(doc: &Doc) -> Value {
        let mut out = Map::new();
        for key in ["id", "name"] {
            if let Some(v) = doc.get(key) {
                out.insert(key.into(), v.clone());
            }
        }
        out.insert(
            "includesCrop".into(),
            doc.get("includesCrop").cloned().unwrap_or(Value::Bool(true)),
        );
        out.insert("schemaVersion".into(), Value::from(1));
        let mut settings = settings_of(doc).cloned().unwrap_or_default();
        for key in TEMPLATE_EXCLUDED_SETTINGS {
            settings.remove(key);
        }
        out.insert("settings".into(), Value::Object(settings));
        if let Some(slot) = doc.get("shortcutSlot").filter(|v| !v.is_null()) {
            out.insert("shortcutSlot".into(), slot.clone());
        }
        Value::Object(out)
    }

    fn id(item: &DevelopTemplate) -> &str {
        &item.id
    }

    fn set_id(item: &mut DevelopTemplate, id: String) {
        item.id = id;
    }

    fn name(item: &DevelopTemplate) -> &str {
        &item.name
    }

    fn slot(item: &DevelopTemplate) -> Option<u8> {
        item.shortcut_slot
    }

    fn set_slot(item: &mut DevelopTemplate, slot: Option<u8>) {
        item.shortcut_slot = slot;
    }

    fn read_legacy(path: &Path) -> Option<Vec<DevelopTemplate>> {
        let bytes = std::fs::read(path).ok()?;
        Some(serde_json::from_slice(&bytes).unwrap_or_default())
    }
}

/// Reads an `AagedalDevelopTemplates.json` bundle (`DevelopTemplateBundle`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn read_develop_bundle(text: &str) -> Option<Vec<DevelopTemplate>> {
    read_bundle::<DevelopKind>(text, Some("develop"))
}

// ---------------------------------------------------------------------------
// Shared libraries
// ---------------------------------------------------------------------------

/// SwiftUI's Templates root and whether it may be written (`templatesDirectoryResolution`).
fn templates_root() -> (PathBuf, bool) {
    use crate::app_paths::SharedLibrary;
    let library = SharedLibrary::Templates;
    let local = || {
        crate::swift_defaults::shared()
            .get("templatesFolderBookmark")
            .and_then(|value| match value {
                crate::swift_defaults::DefaultsValue::Data(data) => {
                    swift_codable::bookmark_path(&data.bytes)
                }
                _ => None,
            })
            .unwrap_or_else(|| library.local_dir())
    };
    if library.icloud_enabled() {
        return match library.icloud_dir() {
            Some(dir) => (dir, true),
            None => (local(), false),
        };
    }
    (local(), true)
}

fn library_for<K: TemplateKind>(subdir: Option<&str>) -> Library<K> {
    let (root, writable) = templates_root();
    let dir = match subdir {
        Some(sub) => root.join(sub),
        None => root,
    };
    let state = crate::app_paths::rust_state_dir();
    // Under the data-dir override this is the override's `rust-state`, never the real files.
    let legacy = state.join(K::LEGACY_FILE);
    Library::new(dir, state, legacy, writable)
}

/// The shared metadata template library.
pub fn metadata_library() -> &'static Library<MetadataKind> {
    static LIBRARY: OnceLock<Library<MetadataKind>> = OnceLock::new();
    LIBRARY.get_or_init(|| library_for(None))
}

/// The shared Develop template library.
pub fn develop_library() -> &'static Library<DevelopKind> {
    static LIBRARY: OnceLock<Library<DevelopKind>> = OnceLock::new();
    LIBRARY.get_or_init(|| library_for(Some("Develop")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fixture {
        tmp: PathBuf,
        root: PathBuf,
        state: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.tmp);
        }
    }

    fn fixture() -> Fixture {
        let tmp = std::env::temp_dir().join(format!("apa-templates-{}", swift_codable::new_uuid()));
        let root = tmp.join("Templates");
        let state = tmp.join("rust-state");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        Fixture { tmp, root, state }
    }

    impl Fixture {
        fn metadata(&self) -> Library<MetadataKind> {
            Library::new(
                self.root.clone(),
                self.state.clone(),
                self.state.join("templates.json"),
                true,
            )
        }

        fn develop(&self) -> Library<DevelopKind> {
            Library::new(
                self.root.join("Develop"),
                self.state.clone(),
                self.state.join("develop_templates.json"),
                true,
            )
        }

        fn write(&self, rel: &str, value: &Value) {
            let path = self.root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
        }

        fn read(&self, rel: &str) -> Value {
            serde_json::from_slice(&std::fs::read(self.root.join(rel)).unwrap()).unwrap()
        }
    }

    const ID_A: &str = "11111111-2222-4333-8444-555555555555";
    const ID_B: &str = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE";
    const FIELD_1: &str = "0F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F0";
    const FIELD_2: &str = "1F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F0";

    /// A SwiftUI metadata template with a field and a key Rust doesn't model.
    fn swift_metadata() -> Value {
        json!({
            "fields": [
                {"fieldKey": "creator", "id": FIELD_1, "templateValue": "[\"Ola Nordmann\",\"Kari\"]"},
                {"fieldKey": "urgency", "id": FIELD_2, "templateValue": "2"},
                {"fieldKey": "keywords", "id": "2F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F0",
                 "templateValue": "news,sport", "futureFlag": true},
                {"fieldKey": "description", "id": "3F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F0",
                 "templateValue": "{city}: ", "variableAffixes": [
                    {"id": "4F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F0", "variableToken": "{city}",
                     "prefix": "In ", "suffix": "", "isEnabled": true}]}
            ],
            "id": ID_A, "name": "Sport", "processInstantly": true, "schemaVersion": 1,
            "shortcutSlot": 1, "templateType": "Full", "otherApp": "kept"
        })
    }

    #[test]
    fn swift_metadata_templates_load_and_untouched_ones_stay_byte_identical() {
        let f = fixture();
        f.write(&format!("{ID_A}.json"), &swift_metadata());
        let before = std::fs::read(f.root.join(format!("{ID_A}.json"))).unwrap();
        let lib = f.metadata();
        let items = lib.load();
        assert_eq!(items.len(), 1);
        let t = &items[0];
        assert_eq!((t.id.as_str(), t.name.as_str()), (ID_A, "Sport"));
        assert_eq!(t.creators, vec!["Ola Nordmann", "Kari"]);
        assert_eq!(t.keywords, vec!["news", "sport"]);
        assert_eq!(t.shortcut_slot, Some(1));
        assert!(t.process_instantly);
        assert_eq!(t.field_affix_overrides["description"][0].prefix, "In ");

        lib.save(&items).unwrap();
        assert_eq!(std::fs::read(f.root.join(format!("{ID_A}.json"))).unwrap(), before);
    }

    #[test]
    fn edits_rewrite_only_changed_fields_and_keep_extensions() {
        let f = fixture();
        f.write(&format!("{ID_A}.json"), &swift_metadata());
        let lib = f.metadata();
        let mut items = lib.load();
        items[0].headline = "{event}".into();
        items[0].keywords.push("football".into());
        items[0].creators.clear();
        items[0].append_keywords = true;
        lib.save(&items).unwrap();

        let raw = std::fs::read_to_string(f.root.join(format!("{ID_A}.json"))).unwrap();
        assert!(!raw.contains('\n') && raw.starts_with("{\"aagedalRust\":"), "compact sorted JSON");
        let doc = f.read(&format!("{ID_A}.json"));
        assert_eq!(doc["otherApp"], "kept");
        let fields = doc["fields"].as_array().unwrap();
        let by_key = |k: &str| fields.iter().find(|f| f["fieldKey"] == k).cloned();
        assert!(by_key("creator").is_none(), "cleared field is removed");
        assert_eq!(by_key("urgency").unwrap()["templateValue"], "2");
        let keywords = by_key("keywords").unwrap();
        assert_eq!(keywords["templateValue"], "news, sport, football");
        assert_eq!(keywords["futureFlag"], true, "field extension follows its id");
        assert_eq!(by_key("title").unwrap()["templateValue"], "{event}");
        assert!(by_key("description").unwrap()["variableAffixes"].is_array());
        let ext: Value = serde_json::from_str(doc[EXTENSION_KEY].as_str().unwrap()).unwrap();
        assert_eq!(ext["append_keywords"], true);

        let again = f.metadata().load();
        assert!(again[0].append_keywords);
        assert_eq!(again[0].headline, "{event}");
    }

    #[test]
    fn new_templates_deletions_and_concurrent_swift_edits() {
        let f = fixture();
        f.write(&format!("{ID_A}.json"), &swift_metadata());
        let lib = f.metadata();
        let mut items = lib.load();
        let new = MetadataTemplate {
            name: "Press".into(),
            headline: "News".into(),
            ..Default::default()
        };
        let new_id = new.id.clone();
        items.push(new);
        lib.save(&items).unwrap();
        let doc = f.read(&format!("{new_id}.json"));
        assert_eq!(doc["templateType"], "Full");
        assert_eq!(doc["schemaVersion"], 1);
        assert_eq!(doc["fields"][0]["fieldKey"], "title");

        // SwiftUI edits A meanwhile; Rust saves without touching A.
        let mut swift = swift_metadata();
        swift["name"] = json!("Sport (edited in SwiftUI)");
        f.write(&format!("{ID_A}.json"), &swift);
        // SwiftUI also adds B.
        let mut b = swift_metadata();
        b["id"] = json!(ID_B);
        b["shortcutSlot"] = json!(2);
        f.write(&format!("{ID_B}.json"), &b);
        items.retain(|t| t.id != new_id);
        lib.save(&items).unwrap();
        assert_eq!(f.read(&format!("{ID_A}.json"))["name"], "Sport (edited in SwiftUI)");
        assert!(f.root.join(format!("{ID_B}.json")).exists(), "SwiftUI's new template stays");
        assert!(!f.root.join(format!("{new_id}.json")).exists());
        let marker = f.read(&format!("{new_id}.deleted"));
        assert_eq!(marker["id"], new_id.as_str());
        assert!(swift_codable::parse_iso8601(marker["deletedAt"].as_str().unwrap()).is_some());

        let names: Vec<String> = f.metadata().load().into_iter().map(|t| t.name).collect();
        assert_eq!(names, vec!["Sport (edited in SwiftUI)", "Sport"], "Rust order, then new ones");
    }

    #[test]
    fn tombstones_hide_only_files_written_before_them() {
        let f = fixture();
        f.write(&format!("{ID_A}.json"), &swift_metadata());
        std::fs::write(
            f.root.join(format!("{ID_A}.deleted")),
            format!(r#"{{"id":"{ID_A}","deletedAt":"2999-01-01T00:00:00Z"}}"#),
        )
        .unwrap();
        assert!(f.metadata().load().is_empty());
        std::fs::write(
            f.root.join(format!("{ID_A}.deleted")),
            format!(r#"{{"id":"{ID_A}","deletedAt":"2001-01-01T00:00:00Z"}}"#),
        )
        .unwrap();
        assert_eq!(f.metadata().load().len(), 1);
    }

    #[test]
    fn newer_schemas_and_undecodable_files_are_left_alone() {
        let f = fixture();
        let mut newer = swift_metadata();
        newer["schemaVersion"] = json!(2);
        f.write(&format!("{ID_A}.json"), &newer);
        f.write("broken.json", &json!({"id": ID_B, "name": "No type"}));
        let lib = f.metadata();
        let items = lib.load();
        assert!(items.is_empty());
        lib.save(&items).unwrap();
        assert_eq!(f.read(&format!("{ID_A}.json")), newer);
        assert!(f.root.join("broken.json").exists());
    }

    #[test]
    fn legacy_files_migrate_once_by_name_and_keep_slots_unique() {
        let f = fixture();
        f.write(&format!("{ID_A}.json"), &swift_metadata()); // "Sport", slot 1
        let legacy = vec![
            MetadataTemplate {
                name: "sport".into(),
                headline: "dup".into(),
                ..Default::default()
            },
            MetadataTemplate {
                name: "Legacy".into(),
                headline: "Old".into(),
                shortcut_slot: Some(1),
                append_persons: true,
                ..Default::default()
            },
        ];
        std::fs::write(
            f.state.join("templates.json"),
            serde_json::to_vec_pretty(&legacy).unwrap(),
        )
        .unwrap();
        let items = f.metadata().load();
        let names: Vec<&str> = items.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Legacy", "Sport"]);
        let migrated = items.iter().find(|t| t.name == "Legacy").unwrap();
        assert_eq!(migrated.shortcut_slot, None, "slot 1 already belongs to Sport");
        assert!(migrated.append_persons);
        assert!(!f.state.join("templates.json").exists());
        assert!(f.state.join("templates.json.pre-swift-compat").exists());
        assert!(compat_migrations::is_done_in(&f.state, MetadataKind::MIGRATION_ID));
        assert_eq!(f.metadata().load().len(), 2);
    }

    #[test]
    fn rust_order_is_kept_and_duplicate_ids_get_their_own_files() {
        let f = fixture();
        let lib = f.metadata();
        let a = MetadataTemplate {
            name: "Zulu".into(),
            ..Default::default()
        };
        let mut copy = a.clone();
        copy.name = "Alpha".into();
        lib.save(&[a.clone(), copy]).unwrap();
        let loaded = f.metadata().load();
        let names: Vec<&str> = loaded.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Zulu", "Alpha"]);
        assert_ne!(loaded[0].id, loaded[1].id);
    }

    #[test]
    fn bundles_match_swift_export_and_import() {
        let f = fixture();
        f.write(&format!("{ID_A}.json"), &swift_metadata());
        let lib = f.metadata();
        let items = lib.load();
        let text = lib.bundle_json(&items, None);
        let bundle: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(bundle["schemaVersion"], 1);
        assert_eq!(bundle["version"], 1);
        assert!(bundle.get("kind").is_none());
        let t = &bundle["templates"][0];
        assert!(t.get("otherApp").is_none() && t.get(EXTENSION_KEY).is_none());
        assert!(t["fields"][2].get("futureFlag").is_none());
        assert_eq!(t["fields"][1]["templateValue"], "2", "SwiftUI-only fields are exported");
        assert!(text.starts_with("{\n  \"exportedAt\" : \""));
        assert!(!text.ends_with('\n'));

        let back = read_metadata_bundle(&text).unwrap();
        assert_eq!(back[0].creators, items[0].creators);
        assert!(read_metadata_bundle(r#"{"version":1,"templates":[]}"#).is_none());
        assert!(read_develop_bundle(&text).is_none(), "kinds don't mix");
    }

    fn swift_develop() -> Value {
        json!({
            "id": ID_B, "name": "Warm", "includesCrop": false, "schemaVersion": 1,
            "settings": {"exposure2012": 0.5, "contrast2012": 10, "temperature": 6200,
                         "whiteBalance": "Custom", "hasSettings": true,
                         "hslAdjustments": {"skinTone": {"saturation": -5}},
                         "localAdjustments": [{"id": "6B0E3E52-3C1F-4C53-9D7C-36D4B0B0F2C4",
                                               "exposure": 0.5, "enabled": true}]}
        })
    }

    #[test]
    fn develop_templates_round_trip_and_keep_rust_only_settings() {
        let f = fixture();
        f.write(&format!("Develop/{ID_B}.json"), &swift_develop());
        let before = std::fs::read(f.root.join(format!("Develop/{ID_B}.json"))).unwrap();
        let lib = f.develop();
        let mut items = lib.load();
        assert_eq!(items.len(), 1);
        assert!(!items[0].include_crop);
        assert!((items[0].settings.exposure - 0.5).abs() < 1e-6);
        lib.save(&items).unwrap();
        assert_eq!(std::fs::read(f.root.join(format!("Develop/{ID_B}.json"))).unwrap(), before);

        items[0].settings.split_shadow_sat = 30.0; // Rust-only
        items[0].settings.contrast = 25.0;
        lib.save(&items).unwrap();
        let doc = f.read(&format!("Develop/{ID_B}.json"));
        assert_eq!(doc["settings"]["contrast2012"], 25);
        assert_eq!(doc["settings"]["localAdjustments"], swift_develop()["settings"]["localAdjustments"]);
        assert!(doc[EXTENSION_KEY].is_string());
        let again = f.develop().load();
        assert_eq!(again[0].settings.split_shadow_sat, 30.0);

        // SwiftUI changes exposure and drops nothing else: its value wins, Rust's stay.
        let mut swift = doc.clone();
        swift["settings"]["exposure2012"] = json!(-1.0);
        f.write(&format!("Develop/{ID_B}.json"), &swift);
        let merged = f.develop().load();
        assert_eq!(merged[0].settings.exposure, -1.0);
        assert_eq!(merged[0].settings.split_shadow_sat, 30.0);
        assert_eq!(merged[0].settings.contrast, 25.0);
    }

    #[test]
    fn legacy_develop_presets_get_uuid_files_and_bundle() {
        let f = fixture();
        let mut legacy = DevelopTemplate {
            id: "dtpl_123".into(),
            name: "Mono".into(),
            include_crop: true,
            shortcut_slot: Some(3),
            ..Default::default()
        };
        legacy.settings.black_and_white = true;
        legacy.settings.exposure = 0.25;
        std::fs::write(
            f.state.join("develop_templates.json"),
            serde_json::to_vec(&vec![legacy]).unwrap(),
        )
        .unwrap();
        let lib = f.develop();
        let items = lib.load();
        assert_eq!(items.len(), 1);
        assert!(swift_codable::normalize_uuid(&items[0].id).is_some());
        assert!(items[0].settings.black_and_white);
        assert_eq!(items[0].shortcut_slot, Some(3));

        let text = lib.bundle_json(&items, Some("develop"));
        let bundle: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(bundle["kind"], "develop");
        let t = &bundle["templates"][0];
        assert_eq!(t["settings"]["exposure2012"], 0.25);
        assert!(t.get(EXTENSION_KEY).is_none());
        assert_eq!(read_develop_bundle(&text).unwrap()[0].name, "Mono");
    }

    /// Read-only check against the real SwiftUI template library on this machine:
    /// `APA_REAL_TEMPLATES=1 cargo test real_templates -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_templates_decode_and_round_trip() {
        if std::env::var("APA_REAL_TEMPLATES").is_err() {
            return;
        }
        let (root, _) = templates_root();
        for (dir, develop) in [(root.clone(), false), (root.join("Develop"), true)] {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for path in entries.flatten().map(|e| e.path()) {
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let doc: Doc = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                let (ok, unchanged) = if develop {
                    let t = decode_develop(&doc);
                    let same = t.as_ref().map(|t| encode_develop(t, Some(&doc)) == {
                        let mut d = doc.clone();
                        d.insert("schemaVersion".into(), Value::from(1));
                        d.insert("includesCrop".into(), Value::Bool(t.include_crop));
                        d
                    });
                    (t.is_some(), same)
                } else {
                    let t = decode_metadata(&doc);
                    let same = t.as_ref().map(|t| {
                        let enc = encode_metadata(t, Some(&doc));
                        enc.get("fields") == doc.get("fields")
                            && enc.get(EXTENSION_KEY) == doc.get(EXTENSION_KEY)
                    });
                    (t.is_some(), same)
                };
                println!(
                    "{} develop={develop} decoded={ok} unchanged_round_trip={unchanged:?}",
                    path.file_name().unwrap().to_string_lossy()
                );
                assert!(ok);
                assert_eq!(unchanged, Some(true));
            }
        }
    }
}
