//! SwiftUI's deadline profile library (Models/DeadlineProfile.swift,
//! Services/DeadlineProfileRepository.swift, Services/DeadlineProfileIO.swift):
//! `<Application Support>/Aagedal Photo Agent/DeadlineProfiles/profiles.json`.
//!
//! Profiles are kept as SwiftUI's JSON objects, so every block this app doesn't edit (metadata
//! template, rename, export, required lists) and any key it doesn't know survive a save. Typed
//! accessors cover what Rust reads and edits. Saves go through the atomic store with SwiftUI's
//! document validation, ordering and `selectedProfileID` rules.
//!
//! Rust's own `deadline_profiles.json` is imported once: its required-field switches become a
//! validation snapshot, then the file is retired to `.pre-swift-compat`.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::atomic_json_store::{AtomicJsonStore, AtomicLoad, AtomicSource};
use crate::metadata_validation::{
    EDITOR_FIELDS, Requirement, Rule, Severity, ValidationProfile, field_display_name,
};
use crate::swift_codable::{SwiftJsonFormat, new_uuid, normalize_uuid, to_swift_json};
use crate::swift_text::{NormalizationForm, fold_case_diacritic_width, normalize, trim_whitespace};

pub const PROFILE_SCHEMA: i64 = 2;
pub const DOCUMENT_SCHEMA: i64 = 2;
pub const MAXIMUM_FILE_SIZE: u64 = 4 * 1_048_576;
const MIGRATION_ID: &str = "deadline-profiles-swift-v2";

/// `DeadlineVoiceMemoDeliveryPolicy`, shared with receipts.
pub use crate::delivery_receipt::VoiceMemoDeliveryPolicy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpsPolicy {
    Retain,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStrategy {
    Originals,
    XmpSidecars,
    StagedCopies,
}

/// `DeadlineValidationProfileSource`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationSource {
    Reference {
        identifier: String,
        display_name: Option<String>,
    },
    Snapshot(ValidationProfile),
}

/// One `DeadlineProfile`, as SwiftUI's canonical JSON object.
#[derive(Clone, Debug, PartialEq)]
pub struct SwiftDeadlineProfile {
    json: Map<String, Value>,
}

fn raw_of<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str)
}

/// Swift's synthesized enum payload: `{"reference": {"_0": …}}`.
fn tagged(value: &Value) -> Option<(&str, &Value)> {
    let (tag, payload) = value.as_object()?.iter().next()?;
    Some((tag.as_str(), payload.get("_0")?))
}

fn reference_parts(value: &Value) -> Result<(String, Option<String>)> {
    let o = value
        .as_object()
        .ok_or_else(|| anyhow!("A deadline reference must be an object."))?;
    Ok((
        raw_of(o, "identifier")
            .ok_or_else(|| anyhow!("A deadline reference needs an identifier."))?
            .to_string(),
        raw_of(o, "displayName").map(str::to_string),
    ))
}

fn source_reference(value: Option<&Value>) -> Option<String> {
    let (tag, payload) = tagged(value?)?;
    (tag == "reference").then(|| raw_of(payload.as_object()?, "identifier").map(str::to_string))?
}

fn field_list(value: Option<&Value>, key: &str) -> Result<Vec<String>> {
    let list = value
        .and_then(|v| v.get(key))
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("captionFields.{key} must be a list."))?;
    list.iter()
        .map(|v| {
            v.as_str()
                .filter(|raw| field_display_name(raw).is_some())
                .map(str::to_string)
                .ok_or_else(|| anyhow!("captionFields.{key} holds an unknown field."))
        })
        .collect()
}

impl SwiftDeadlineProfile {
    /// `DeadlineProfile(id:name:)` defaults.
    pub fn new(id: String, name: &str) -> Self {
        let fields = json!(EDITOR_FIELDS);
        let mut json = Map::new();
        json.insert("schemaVersion".into(), json!(PROFILE_SCHEMA));
        json.insert("id".into(), json!(id));
        json.insert("name".into(), json!(name));
        json.insert(
            "captionFields".into(),
            json!({"orderedFieldIDs": fields, "visibleFieldIDs": fields}),
        );
        json.insert("requiredLists".into(), json!([]));
        json.insert("gpsPolicy".into(), json!("retain"));
        json.insert("metadataWriteStrategy".into(), json!("stagedCopies"));
        json.insert("voiceMemoDeliveryPolicy".into(), json!("exclude"));
        Self { json }
    }

    /// `init(from:)`: schema 1 or 2 with SwiftUI's decoder defaults filled in.
    pub fn from_json(value: &Value) -> Result<Self> {
        let o = value
            .as_object()
            .ok_or_else(|| anyhow!("A deadline profile must be an object."))?;
        let version = match o.get("schemaVersion") {
            None => 1,
            Some(v) => v
                .as_i64()
                .ok_or_else(|| anyhow!("The deadline profile has no valid schema version."))?,
        };
        if version <= 0 {
            bail!("The deadline profile has no valid schema version.");
        }
        if version > PROFILE_SCHEMA {
            bail!(
                "This deadline profile uses schema version {version}, newer than this app supports ({PROFILE_SCHEMA}). It can only be opened read-only."
            );
        }
        let mut json = o.clone();
        json.insert("schemaVersion".into(), json!(PROFILE_SCHEMA));
        let id = match o.get("id") {
            None => new_uuid(),
            Some(v) => v
                .as_str()
                .and_then(normalize_uuid)
                .ok_or_else(|| anyhow!("The deadline profile id must be a UUID."))?,
        };
        json.insert("id".into(), json!(id));
        if !json.get("name").is_some_and(Value::is_string) {
            json.insert("name".into(), json!("Untitled Deadline"));
        }
        let defaults = [
            (
                "captionFields",
                json!({"orderedFieldIDs": EDITOR_FIELDS, "visibleFieldIDs": EDITOR_FIELDS}),
            ),
            ("requiredLists", json!([])),
            ("gpsPolicy", json!("retain")),
            ("metadataWriteStrategy", json!("xmpSidecars")),
            ("voiceMemoDeliveryPolicy", json!("exclude")),
        ];
        for (key, default) in defaults {
            if json.get(key).is_none_or(Value::is_null) {
                json.insert(key.into(), default);
            }
        }
        for key in [
            "validationProfile",
            "metadataTemplate",
            "rename",
            "export",
            "destination",
        ] {
            if json.get(key).is_some_and(Value::is_null) {
                json.remove(key);
            }
        }
        let profile = Self { json };
        // Decode-time shape checks (Swift's Codable would reject these).
        profile.gps_policy()?;
        profile.write_strategy()?;
        profile.voice_memo_policy_checked()?;
        field_list(profile.json.get("captionFields"), "orderedFieldIDs")?;
        field_list(profile.json.get("captionFields"), "visibleFieldIDs")?;
        profile.validation_source()?;
        Ok(profile)
    }

    pub fn to_json(&self) -> Value {
        Value::Object(self.json.clone())
    }

    pub fn id(&self) -> &str {
        raw_of(&self.json, "id").unwrap_or_default()
    }

    pub fn name(&self) -> &str {
        raw_of(&self.json, "name").unwrap_or_default()
    }

    pub fn set_name(&mut self, name: &str) {
        self.json.insert("name".into(), json!(name));
    }

    fn set_id(&mut self, id: &str) {
        self.json.insert("id".into(), json!(id));
    }

    pub fn gps_policy(&self) -> Result<GpsPolicy> {
        match raw_of(&self.json, "gpsPolicy") {
            Some("retain") => Ok(GpsPolicy::Retain),
            Some("remove") => Ok(GpsPolicy::Remove),
            other => bail!("Unknown GPS policy {other:?}."),
        }
    }

    pub fn write_strategy(&self) -> Result<WriteStrategy> {
        match raw_of(&self.json, "metadataWriteStrategy") {
            Some("originals") => Ok(WriteStrategy::Originals),
            Some("xmpSidecars") => Ok(WriteStrategy::XmpSidecars),
            Some("stagedCopies") => Ok(WriteStrategy::StagedCopies),
            other => bail!("Unknown metadata write strategy {other:?}."),
        }
    }

    fn voice_memo_policy_checked(&self) -> Result<VoiceMemoDeliveryPolicy> {
        raw_of(&self.json, "voiceMemoDeliveryPolicy")
            .and_then(VoiceMemoDeliveryPolicy::from_raw)
            .ok_or_else(|| anyhow!("Unknown voice memo delivery policy."))
    }

    pub fn voice_memo_policy(&self) -> VoiceMemoDeliveryPolicy {
        self.voice_memo_policy_checked().unwrap_or_default()
    }

    pub fn set_voice_memo_policy(&mut self, policy: VoiceMemoDeliveryPolicy) {
        self.json
            .insert("voiceMemoDeliveryPolicy".into(), json!(policy.raw()));
    }

    /// `(connectionIdentifier, remotePathTemplate)`.
    pub fn destination(&self) -> Option<(String, String)> {
        let d = self.json.get("destination")?.as_object()?;
        Some((
            raw_of(d, "connectionIdentifier")?.to_string(),
            raw_of(d, "remotePathTemplate")?.to_string(),
        ))
    }

    pub fn validation_source(&self) -> Result<Option<ValidationSource>> {
        let Some(value) = self.json.get("validationProfile") else {
            return Ok(None);
        };
        match tagged(value) {
            Some(("reference", payload)) => {
                let (identifier, display_name) = reference_parts(payload)?;
                Ok(Some(ValidationSource::Reference {
                    identifier,
                    display_name,
                }))
            }
            Some(("snapshot", payload)) => Ok(Some(ValidationSource::Snapshot(
                ValidationProfile::from_json(payload)?,
            ))),
            _ => bail!("The deadline validation profile must be a reference or a snapshot."),
        }
    }

    pub fn set_validation_snapshot(&mut self, profile: &ValidationProfile) {
        self.json.insert(
            "validationProfile".into(),
            json!({"snapshot": {"_0": profile.to_json()}}),
        );
    }

    /// `DeadlineProfileIO.validate`.
    pub fn validate(&self) -> Result<()> {
        if trim_whitespace(self.name()).is_empty() {
            bail!(crate::tr!("The deadline profile must have a name."));
        }
        let order = field_list(self.json.get("captionFields"), "orderedFieldIDs")?;
        let visible = field_list(self.json.get("captionFields"), "visibleFieldIDs")?;
        if order.iter().collect::<HashSet<_>>().len() != order.len() {
            bail!(crate::tr!("The caption field order contains a duplicate field."));
        }
        if visible.iter().collect::<HashSet<_>>().len() != visible.len() {
            bail!(crate::tr!("The visible caption fields contain a duplicate field."));
        }
        if !visible.iter().all(|f| order.contains(f)) {
            bail!(crate::tr!("Every visible caption field must also appear in the ordered field list."));
        }
        let empty_reference =
            || anyhow!(crate::tr!("A referenced deadline resource has no stable identifier."));
        let check_reference = |value: Option<&Value>| -> Result<()> {
            match source_reference(value) {
                Some(id) if trim_whitespace(&id).is_empty() => Err(empty_reference()),
                _ => Ok(()),
            }
        };
        check_reference(self.json.get("validationProfile"))?;
        if let Some(template) = self.json.get("metadataTemplate") {
            check_reference(template.get("source"))?;
            if let Some(("snapshot", snapshot)) = template.get("source").and_then(tagged) {
                let ids: Vec<&str> = snapshot
                    .get("fields")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|f| f.get("fieldID").and_then(Value::as_str))
                    .collect();
                if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
                    bail!(crate::tr!("The metadata template snapshot contains the same field more than once."));
                }
            }
        }
        let mut lists = HashSet::new();
        for list in self
            .json
            .get("requiredLists")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = list
                .get("identifier")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if trim_whitespace(id).is_empty() {
                return Err(empty_reference());
            }
            if !lists.insert(id) {
                bail!(crate::tr!("The deadline profile references list “%@” more than once.", id));
            }
        }
        if let Some(rename) = self.json.get("rename") {
            check_reference(rename.get("recipe"))?;
        }
        if let Some(export) = self.json.get("export") {
            check_reference(Some(export))?;
            if let Some(("snapshot", snapshot)) = tagged(export) {
                let quality = |key: &str| snapshot.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                if !(0.0..=1.0).contains(&quality("sdrQuality"))
                    || !(0.0..=1.0).contains(&quality("hdrQuality"))
                {
                    bail!(crate::tr!("Export quality must be between zero and one."));
                }
                if snapshot
                    .get("maximumOutputByteCount")
                    .and_then(Value::as_i64)
                    .is_some_and(|m| m <= 0)
                {
                    bail!(crate::tr!("The maximum encoded output size must be greater than zero bytes."));
                }
            }
        }
        if let Some(destination) = self.json.get("destination") {
            let id = destination
                .get("connectionIdentifier")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id) {
                bail!(crate::tr!("The deadline destination connection identifier must be a canonical UUID, not “%@”.", id));
            }
            let path = destination
                .get("remotePathTemplate")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if trim_whitespace(path).is_empty() {
                bail!(crate::tr!("The deadline destination must provide a remote path template."));
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------------------------

fn normalized_name(name: &str) -> String {
    trim_whitespace(name).to_string()
}

/// `canonicalProfileName`.
fn canonical_name(name: &str) -> String {
    fold_case_diacritic_width(trim_whitespace(name))
}

fn swift_cmp(a: &str, b: &str) -> Ordering {
    normalize(a, NormalizationForm::Nfc).cmp(&normalize(b, NormalizationForm::Nfc))
}

/// `sortedProfiles`.
fn sort_profiles(profiles: &mut [SwiftDeadlineProfile]) {
    profiles.sort_by(|a, b| {
        swift_cmp(&canonical_name(a.name()), &canonical_name(b.name()))
            .then_with(|| swift_cmp(a.name(), b.name()))
            .then_with(|| {
                a.id()
                    .to_ascii_lowercase()
                    .cmp(&b.id().to_ascii_lowercase())
            })
    });
}

fn duplicate_name(name: &str) -> String {
    crate::tr!("A deadline profile named “%@” already exists.", name)
}

fn not_found(id: &str) -> String {
    crate::tr!("No deadline profile exists with ID %@.", id.to_ascii_lowercase())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileLibrary {
    /// SwiftUI's display order.
    pub profiles: Vec<SwiftDeadlineProfile>,
    pub selected_profile_id: Option<String>,
}

impl ProfileLibrary {
    pub fn selected(&self) -> Option<&SwiftDeadlineProfile> {
        let id = self.selected_profile_id.as_deref()?;
        self.profiles.iter().find(|p| p.id() == id)
    }
}

#[derive(Clone, Debug, Default)]
struct Document {
    library: ProfileLibrary,
    extra: Map<String, Value>,
    migrated: bool,
}

impl Document {
    fn parse(value: &Value) -> Result<Self> {
        let o = value
            .as_object()
            .ok_or_else(|| anyhow!("The deadline profile library must be an object."))?;
        let version = o.get("schemaVersion").and_then(Value::as_i64).unwrap_or(0);
        if !(1..=DOCUMENT_SCHEMA).contains(&version) {
            bail!("The deadline profile library uses unsupported schema version {version}.");
        }
        let mut profiles = o
            .get("profiles")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("The deadline profile library has no profiles list."))?
            .iter()
            .map(SwiftDeadlineProfile::from_json)
            .collect::<Result<Vec<_>>>()?;
        sort_profiles(&mut profiles);
        let selected_profile_id = if version == 1 {
            profiles.first().map(|p| p.id().to_string())
        } else {
            match o.get("selectedProfileID") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    v.as_str()
                        .and_then(normalize_uuid)
                        .ok_or_else(|| anyhow!("selectedProfileID must be a UUID."))?,
                ),
            }
        };
        let mut extra = o.clone();
        for key in ["schemaVersion", "profiles", "selectedProfileID"] {
            extra.remove(key);
        }
        Ok(Self {
            library: ProfileLibrary {
                profiles,
                selected_profile_id,
            },
            extra,
            migrated: version != DOCUMENT_SCHEMA,
        })
    }

    /// `validateForPersistence`.
    fn validate(&self) -> Result<()> {
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for profile in &self.library.profiles {
            profile.validate()?;
            if !ids.insert(profile.id().to_string()) {
                bail!(crate::tr!(
                    "A deadline profile with ID %@ already exists.",
                    profile.id().to_ascii_lowercase()
                ));
            }
            if !names.insert(canonical_name(profile.name())) {
                bail!("{}", duplicate_name(profile.name()));
            }
        }
        match &self.library.selected_profile_id {
            Some(id) if !ids.contains(id) => {
                bail!(crate::tr!(
                    "The selected deadline profile %@ does not exist.",
                    id.to_ascii_lowercase()
                ))
            }
            None if !self.library.profiles.is_empty() => {
                bail!(crate::tr!("A non-empty deadline profile repository must have a selected profile."))
            }
            _ => Ok(()),
        }
    }

    fn to_json(&self) -> Value {
        let mut o = self.extra.clone();
        let mut profiles = self.library.profiles.clone();
        sort_profiles(&mut profiles);
        o.insert("schemaVersion".into(), json!(DOCUMENT_SCHEMA));
        o.insert(
            "profiles".into(),
            Value::Array(profiles.iter().map(SwiftDeadlineProfile::to_json).collect()),
        );
        match &self.library.selected_profile_id {
            Some(id) => o.insert("selectedProfileID".into(), json!(id)),
            None => o.remove("selectedProfileID"),
        };
        Value::Object(o)
    }

    fn index(&self, id: &str) -> Result<usize> {
        self.library
            .profiles
            .iter()
            .position(|p| p.id() == id)
            .ok_or_else(|| anyhow!(not_found(id)))
    }

    fn ensure_unique_name(&self, name: &str, excluding: Option<&str>) -> Result<()> {
        let key = canonical_name(name);
        if self
            .library
            .profiles
            .iter()
            .any(|p| Some(p.id()) != excluding && canonical_name(p.name()) == key)
        {
            bail!("{}", duplicate_name(name));
        }
        Ok(())
    }

    fn ensure_new_id(&self, id: &str) -> Result<()> {
        if self.library.profiles.iter().any(|p| p.id() == id) {
            bail!(crate::tr!(
                "A deadline profile with ID %@ already exists.",
                id.to_ascii_lowercase()
            ));
        }
        Ok(())
    }

    fn next_copy_name(&self, source: &str) -> String {
        let existing: HashSet<String> = self
            .library
            .profiles
            .iter()
            .map(|p| canonical_name(p.name()))
            .collect();
        let first = crate::tr!("%@ Copy", source);
        if !existing.contains(&canonical_name(&first)) {
            return first;
        }
        (2..)
            .map(|n| format!("{first} {n}"))
            .find(|name| !existing.contains(&canonical_name(name)))
            .unwrap_or(first)
    }
}

fn validate_document(value: &Value) -> Result<()> {
    Document::parse(value)?.validate()
}

/// `rejectNewerProfileSchema`: a newer nested profile makes the library read-only.
fn reject_newer_profile_schema(value: &Value) -> Result<()> {
    for profile in value
        .get("profiles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(version) = profile.get("schemaVersion").and_then(Value::as_i64)
            && version > PROFILE_SCHEMA
        {
            bail!(
                "This deadline profile uses schema version {version}, newer than this app supports ({PROFILE_SCHEMA}). It can only be opened read-only."
            );
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Repository
// ---------------------------------------------------------------------------------------------

static ACCESS: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub struct DeadlineProfileStore {
    pub path: PathBuf,
    legacy_path: PathBuf,
    state_dir: PathBuf,
}

impl DeadlineProfileStore {
    pub fn shared() -> Self {
        let state_dir = crate::app_paths::rust_state_dir();
        Self {
            path: crate::app_paths::swift_app_support_dir()
                .join("DeadlineProfiles")
                .join("profiles.json"),
            legacy_path: state_dir.join("deadline_profiles.json"),
            state_dir,
        }
    }

    #[cfg(test)]
    fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join("DeadlineProfiles").join("profiles.json"),
            legacy_path: dir.join("rust-state").join("deadline_profiles.json"),
            state_dir: dir.join("rust-state"),
        }
    }

    fn store(&self) -> AtomicJsonStore {
        AtomicJsonStore::new(&self.path, DOCUMENT_SCHEMA)
            .with_checks(validate_document, Some(reject_newer_profile_schema))
    }

    fn load(&self) -> Result<Document> {
        match self.store().load()? {
            AtomicLoad::Missing => Ok(Document::default()),
            AtomicLoad::NewerSchema { schema_version, .. } => bail!(
                "The deadline profile library uses schema version {schema_version}, newer than this app supports ({DOCUMENT_SCHEMA}). It can only be opened read-only."
            ),
            AtomicLoad::Document { value, source } => {
                let document = Document::parse(&value)?;
                if document.migrated && source == AtomicSource::Primary {
                    self.save(&document)?;
                }
                Ok(document)
            }
        }
    }

    fn save(&self, document: &Document) -> Result<()> {
        document.validate()?;
        self.store().save(&document.to_json())
    }

    fn transact<T>(&self, change: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        let mut document = self.load()?;
        let result = change(&mut document)?;
        self.save(&document)?;
        Ok(result)
    }

    /// Profiles in display order and the selection (imports Rust's legacy profiles first).
    pub fn snapshot(&self) -> Result<ProfileLibrary> {
        self.migrate_legacy_once();
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self.load()?.library)
    }

    /// `create(name:)` plus the library model's selection of the new profile.
    pub fn create(&self, name: &str) -> Result<SwiftDeadlineProfile> {
        self.transact(|doc| {
            let profile = SwiftDeadlineProfile::new(new_uuid(), &normalized_name(name));
            doc.ensure_unique_name(profile.name(), None)?;
            profile.validate()?;
            doc.library.profiles.push(profile.clone());
            doc.library.selected_profile_id = Some(profile.id().to_string());
            Ok(profile)
        })
    }

    pub fn update(&self, profile: &SwiftDeadlineProfile) -> Result<()> {
        self.transact(|doc| {
            let index = doc.index(profile.id())?;
            let mut normalized = profile.clone();
            normalized.set_name(&normalized_name(profile.name()));
            doc.ensure_unique_name(normalized.name(), Some(profile.id()))?;
            normalized.validate()?;
            doc.library.profiles[index] = normalized;
            Ok(())
        })
    }

    /// `duplicate(id:newName:)`, then selects the copy.
    pub fn duplicate(&self, id: &str, new_name: Option<&str>) -> Result<SwiftDeadlineProfile> {
        self.transact(|doc| {
            let source = doc.library.profiles[doc.index(id)?].clone();
            let name = match new_name {
                Some(name) => {
                    let name = normalized_name(name);
                    doc.ensure_unique_name(&name, None)?;
                    name
                }
                None => doc.next_copy_name(source.name()),
            };
            let mut copy = source;
            copy.set_id(&new_uuid());
            copy.set_name(&name);
            copy.validate()?;
            doc.library.profiles.push(copy.clone());
            doc.library.selected_profile_id = Some(copy.id().to_string());
            Ok(copy)
        })
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<SwiftDeadlineProfile> {
        self.transact(|doc| {
            let index = doc.index(id)?;
            let name = normalized_name(name);
            doc.ensure_unique_name(&name, Some(id))?;
            let profile = &mut doc.library.profiles[index];
            profile.set_name(&name);
            profile.validate()?;
            Ok(profile.clone())
        })
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.transact(|doc| {
            let index = doc.index(id)?;
            doc.library.profiles.remove(index);
            if doc.library.selected_profile_id.as_deref() == Some(id) {
                let mut remaining = doc.library.profiles.clone();
                sort_profiles(&mut remaining);
                doc.library.selected_profile_id = remaining.first().map(|p| p.id().to_string());
            }
            Ok(())
        })
    }

    /// `select(id:)`: SwiftUI's `selectedProfileID`.
    pub fn select(&self, id: &str) -> Result<()> {
        self.transact(|doc| {
            doc.index(id)?;
            doc.library.selected_profile_id = Some(id.to_string());
            Ok(())
        })
    }

    /// `importProfile(from:)`, then selects it.
    pub fn import_profile(&self, source: &Path) -> Result<SwiftDeadlineProfile> {
        let size = std::fs::metadata(source)
            .with_context(|| format!("read {}", source.display()))?
            .len();
        if size > MAXIMUM_FILE_SIZE {
            bail!(
                "The deadline profile is {size} bytes; the maximum supported size is {MAXIMUM_FILE_SIZE} bytes."
            );
        }
        let imported = decode_profile_file(&std::fs::read(source)?)?;
        self.transact(|doc| {
            doc.ensure_new_id(imported.id())?;
            doc.ensure_unique_name(imported.name(), None)?;
            doc.library.profiles.push(imported.clone());
            doc.library.selected_profile_id = Some(imported.id().to_string());
            Ok(imported)
        })
    }

    /// `exportProfile(id:to:)`: never overwrites an existing file.
    pub fn export_profile(&self, id: &str, destination: &Path) -> Result<()> {
        let library = self.snapshot()?;
        let profile = library
            .profiles
            .iter()
            .find(|p| p.id() == id)
            .ok_or_else(|| anyhow!(not_found(id)))?;
        if destination.exists() {
            bail!(crate::tr!(
                "The export destination already exists: %@",
                destination.display()
            ));
        }
        crate::rename_recipe_store::write_new_file(destination, &encode_profile_file(profile)?)
    }

    /// Imports Rust's `deadline_profiles.json` once, then retires it.
    pub fn migrate_legacy_once(&self) {
        crate::compat_migrations::run_once_in(&self.state_dir, MIGRATION_ID, || {
            let Ok(bytes) = std::fs::read(&self.legacy_path) else {
                return Ok(0);
            };
            let legacy: Vec<crate::deadline::DeadlineProfile> = serde_json::from_slice(&bytes)
                .context("deadline_profiles.json is not a list of profiles")?;
            let imported = self.transact(|doc| {
                let mut imported = 0;
                for old in &legacy {
                    let profile = profile_from_legacy(old);
                    if doc.ensure_unique_name(profile.name(), None).is_err()
                        || profile.validate().is_err()
                    {
                        continue;
                    }
                    doc.library
                        .selected_profile_id
                        .get_or_insert_with(|| profile.id().to_string());
                    doc.library.profiles.push(profile);
                    imported += 1;
                }
                Ok(imported)
            })?;
            crate::compat_migrations::retire_legacy_file(&self.legacy_path)?;
            Ok(imported)
        });
    }
}

/// A Rust profile as a SwiftUI profile: required-field switches become a validation snapshot.
/// Rust's keyword minimum becomes a "Keywords required" warning (SwiftUI counts characters,
/// not keywords), and its destination (a name, not a connection UUID) is dropped.
fn profile_from_legacy(old: &crate::deadline::DeadlineProfile) -> SwiftDeadlineProfile {
    use crate::deadline::{
        DeadlineGpsPolicy, DeadlineMetadataWriteStrategy, DeadlineVoiceMemoPolicy,
    };
    let id = normalize_uuid(&old.id).unwrap_or_else(|| {
        crate::swift_codable::uuid_from_seed(&format!("deadline-profile:{}", old.id))
    });
    let mut profile = SwiftDeadlineProfile::new(id.clone(), &normalized_name(&old.name));
    let mut rules = Vec::new();
    let mut required = |on: bool, field: &str| {
        if on {
            rules.push(Rule {
                id: format!("rust.required.{field}"),
                severity: Severity::Blocker,
                requirement: Requirement::Required {
                    field: field.into(),
                },
                message: None,
            });
        }
    };
    required(old.require_headline, "title");
    required(old.require_description, "description");
    required(old.require_creator, "creator");
    required(old.require_copyright, "copyright");
    required(old.require_credit, "credit");
    required(old.require_city, "city");
    required(old.require_country, "country");
    if old.min_keywords > 0 {
        rules.push(Rule {
            id: "rust.recommended.keywords".into(),
            severity: Severity::Warning,
            requirement: Requirement::Required {
                field: "keywords".into(),
            },
            message: None,
        });
    }
    profile.set_validation_snapshot(&ValidationProfile {
        id: crate::swift_codable::uuid_from_seed(&format!("deadline-validation:{id}")),
        name: format!("{} Rules", profile.name()),
        rules,
    });
    profile.json.insert(
        "gpsPolicy".into(),
        json!(if old.gps_policy == DeadlineGpsPolicy::Strip {
            "remove"
        } else {
            "retain"
        }),
    );
    profile.json.insert(
        "metadataWriteStrategy".into(),
        json!(match old.metadata_write_strategy {
            DeadlineMetadataWriteStrategy::StagedCopies => "stagedCopies",
            DeadlineMetadataWriteStrategy::XmpSidecars => "xmpSidecars",
        }),
    );
    profile.set_voice_memo_policy(match old.voice_memo_policy {
        DeadlineVoiceMemoPolicy::Exclude => VoiceMemoDeliveryPolicy::Exclude,
        DeadlineVoiceMemoPolicy::IncludeIfPresent => VoiceMemoDeliveryPolicy::IncludeWhenAvailable,
        DeadlineVoiceMemoPolicy::Require => VoiceMemoDeliveryPolicy::Require,
    });
    profile
}

/// `DeadlineProfileIO.encode`: validated, pretty, sorted keys, trailing newline.
pub fn encode_profile_file(profile: &SwiftDeadlineProfile) -> Result<Vec<u8>> {
    profile.validate()?;
    let mut bytes =
        to_swift_json(&profile.to_json(), SwiftJsonFormat::PRETTY_SORTED_UNESCAPED).into_bytes();
    bytes.push(b'\n');
    Ok(bytes)
}

/// `DeadlineProfileIO.decode`: unversioned files are schema 1, newer schemas are refused.
pub fn decode_profile_file(bytes: &[u8]) -> Result<SwiftDeadlineProfile> {
    if bytes.len() as u64 > MAXIMUM_FILE_SIZE {
        bail!(
            "The deadline profile is {} bytes; the maximum supported size is {MAXIMUM_FILE_SIZE} bytes.",
            bytes.len()
        );
    }
    let value: Value =
        serde_json::from_slice(bytes).context("The deadline profile is not valid JSON.")?;
    let profile = SwiftDeadlineProfile::from_json(&value)?;
    profile.validate()?;
    Ok(profile)
}

/// `"<name>.deadline.json"` with `/`, `:` and `\` replaced (SwiftUI's export panel default).
pub fn suggested_export_filename(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let safe = trim_whitespace(&safe);
    format!(
        "{}.deadline.json",
        if safe.is_empty() {
            "Deadline Profile"
        } else {
            safe
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp() -> Temp {
        let dir = std::env::temp_dir().join(format!("apa-deadline-profiles-{}", new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn read(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn edits_write_back_selection_and_keep_unknown_keys() {
        let dir = temp();
        let store = DeadlineProfileStore::in_dir(&dir.0);
        std::fs::create_dir_all(store.path.parent().unwrap()).unwrap();
        // SwiftUI's shape, with blocks and keys Rust doesn't edit.
        let doc = json!({
            "schemaVersion": 2,
            "selectedProfileID": "AAAAAAAA-0000-4000-8000-000000000001",
            "futureLibraryKey": 7,
            "profiles": [{
                "schemaVersion": 2, "id": "AAAAAAAA-0000-4000-8000-000000000001", "name": "TV 2",
                "captionFields": {"orderedFieldIDs": ["title", "description"], "visibleFieldIDs": ["title"]},
                "requiredLists": [{"identifier": "keywords-approved", "displayName": "Approved"}],
                "rename": {"recipe": {"reference": {"_0": {"identifier": "c0ffee00-0000-4000-8000-000000000000"}}},
                           "collisionPolicy": "block"},
                "export": {"snapshot": {"_0": {"sdrFormat": "jpeg", "sdrQuality": 0.85, "sdrGamut": "sRGB",
                    "hdrFormat": "jpegGainMap", "hdrQuality": 0.9, "hdrGamut": "displayP3",
                    "tiffCompression": "lzw", "resolutionLimit": "pixels3000", "maximumOutputByteCount": 5000000}}},
                "destination": {"connectionIdentifier": "0a0b0c0d-0000-4000-8000-000000000000", "remotePathTemplate": "/in/{date}"},
                "validationProfile": {"reference": {"_0": {"identifier": "605c608f-d256-4a31-a986-51eb878fa699"}}},
                "gpsPolicy": "remove", "metadataWriteStrategy": "stagedCopies", "voiceMemoDeliveryPolicy": "exclude",
                "futureProfileKey": {"nested": true}
            }]
        });
        std::fs::write(&store.path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

        let created = store.create("  Wire  ").unwrap();
        assert_eq!(created.name(), "Wire");
        let tv2 = "AAAAAAAA-0000-4000-8000-000000000001";
        store.select(tv2).unwrap();
        let mut edited = store.snapshot().unwrap().selected().unwrap().clone();
        edited.set_voice_memo_policy(VoiceMemoDeliveryPolicy::IncludeWhenAvailable);
        store.update(&edited).unwrap();

        let written = read(&store.path);
        assert_eq!(written["selectedProfileID"], tv2);
        assert_eq!(written["futureLibraryKey"], 7);
        let names: Vec<_> = written["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].clone())
            .collect();
        assert_eq!(names, [json!("TV 2"), json!("Wire")]);
        let stored = &written["profiles"][0];
        assert_eq!(stored["futureProfileKey"], json!({"nested": true}));
        assert_eq!(stored["voiceMemoDeliveryPolicy"], "includeWhenAvailable");
        assert_eq!(stored["export"], doc["profiles"][0]["export"]);
        assert_eq!(stored["rename"], doc["profiles"][0]["rename"]);
        let wire = &written["profiles"][1];
        assert_eq!(wire["metadataWriteStrategy"], "stagedCopies");
        assert_eq!(
            wire["captionFields"]["orderedFieldIDs"]
                .as_array()
                .unwrap()
                .len(),
            32
        );
        assert!(wire.get("validationProfile").is_none());

        let library = store.snapshot().unwrap();
        assert_eq!(library.selected().unwrap().name(), "TV 2");
        assert!(matches!(
            library.selected().unwrap().validation_source().unwrap(),
            Some(ValidationSource::Reference { .. })
        ));
        assert_eq!(
            store.create("tv 2").unwrap_err().to_string(),
            "A deadline profile named “tv 2” already exists."
        );
        let copy = store.duplicate(tv2, None).unwrap();
        assert_eq!(copy.name(), "TV 2 Copy");
        let second = store.duplicate(tv2, None).unwrap();
        assert_eq!(second.name(), "TV 2 Copy 2");
        store.rename(copy.id(), "Sport").unwrap();
        store.delete(second.id()).unwrap();
        let library = store.snapshot().unwrap();
        assert_eq!(library.profiles.len(), 3);
        assert_eq!(
            library.selected().unwrap().name(),
            "Sport",
            "deleting the selection picks the first"
        );
    }

    #[test]
    fn validation_and_newer_schemas_follow_swiftui() {
        let dir = temp();
        let store = DeadlineProfileStore::in_dir(&dir.0);
        let profile = store.create("Desk").unwrap();
        let mut bad = profile.clone();
        bad.json.insert(
            "destination".into(),
            json!({"connectionIdentifier": "Desk FTP", "remotePathTemplate": "/"}),
        );
        assert!(
            store
                .update(&bad)
                .unwrap_err()
                .to_string()
                .contains("canonical UUID")
        );
        bad.json.insert(
            "captionFields".into(),
            json!({"orderedFieldIDs": ["title"], "visibleFieldIDs": ["description"]}),
        );
        assert!(bad.validate().is_err());

        let mut written = read(&store.path);
        written["profiles"][0]["schemaVersion"] = json!(3);
        std::fs::write(&store.path, serde_json::to_vec(&written).unwrap()).unwrap();
        let before = std::fs::read(&store.path).unwrap();
        assert!(
            store
                .snapshot()
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
        assert!(store.create("Other").is_err());
        assert_eq!(std::fs::read(&store.path).unwrap(), before);

        // A v1 library migrates: the first sorted profile becomes the selection.
        std::fs::write(
            &store.path,
            serde_json::to_vec(&json!({"schemaVersion": 1, "profiles": [
                {"id": "BBBBBBBB-0000-4000-8000-000000000002", "name": "Zulu"},
                {"id": "AAAAAAAA-0000-4000-8000-000000000001", "name": "alpha"}]}))
            .unwrap(),
        )
        .unwrap();
        let library = store.snapshot().unwrap();
        assert_eq!(library.selected().unwrap().name(), "alpha");
        let written = read(&store.path);
        assert_eq!(written["schemaVersion"], 2);
        assert_eq!(
            written["profiles"][0]["metadataWriteStrategy"], "xmpSidecars",
            "decoder default"
        );
        assert_eq!(written["profiles"][0]["schemaVersion"], 2);
    }

    #[test]
    fn profile_files_import_and_export() {
        let dir = temp();
        let store = DeadlineProfileStore::in_dir(&dir.0);
        let profile = store.create("Wire: Desk").unwrap();
        let export = dir.0.join(suggested_export_filename(profile.name()));
        assert!(export.ends_with("Wire- Desk.deadline.json"));
        store.export_profile(profile.id(), &export).unwrap();
        assert!(
            store
                .export_profile(profile.id(), &export)
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
        let bytes = std::fs::read(&export).unwrap();
        assert!(bytes.ends_with(b"}\n"));
        assert!(
            store
                .import_profile(&export)
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );

        let unversioned = dir.0.join("old.deadline.json");
        std::fs::write(
            &unversioned,
            br#"{"id": "cccccccc-0000-4000-8000-000000000003", "name": "Old"}"#,
        )
        .unwrap();
        let imported = store.import_profile(&unversioned).unwrap();
        assert_eq!(imported.id(), "CCCCCCCC-0000-4000-8000-000000000003");
        assert_eq!(store.snapshot().unwrap().selected().unwrap().name(), "Old");
        let newer = dir.0.join("new.deadline.json");
        std::fs::write(&newer, br#"{"schemaVersion": 9, "name": "New"}"#).unwrap();
        assert!(
            store
                .import_profile(&newer)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
    }

    #[test]
    fn rust_profiles_are_imported_once() {
        let dir = temp();
        let store = DeadlineProfileStore::in_dir(&dir.0);
        std::fs::create_dir_all(store.legacy_path.parent().unwrap()).unwrap();
        let legacy =
            serde_json::to_vec(&crate::deadline::DeadlineProfile::default_presets()).unwrap();
        std::fs::write(&store.legacy_path, legacy).unwrap();
        let library = store.snapshot().unwrap();
        assert_eq!(library.profiles.len(), 3);
        assert!(!store.legacy_path.exists());
        assert!(
            dir.0
                .join("rust-state/deadline_profiles.json.pre-swift-compat")
                .exists()
        );
        let strict = library
            .profiles
            .iter()
            .find(|p| p.name() == "Wire Desk (Strict)")
            .unwrap();
        assert_eq!(strict.gps_policy().unwrap(), GpsPolicy::Remove);
        let Some(ValidationSource::Snapshot(rules)) = strict.validation_source().unwrap() else {
            panic!("snapshot expected");
        };
        assert_eq!(rules.rules.len(), 8);
        assert_eq!(rules.rules[7].severity, Severity::Warning);
        assert_eq!(
            library.selected_profile_id.as_deref(),
            Some(strict.id()),
            "the first imported is selected"
        );
        // The import doesn't repeat.
        store.delete(strict.id()).unwrap();
        std::fs::write(&store.legacy_path, b"[]").unwrap();
        assert_eq!(store.snapshot().unwrap().profiles.len(), 2);
    }

    /// Read-only against a copy: `APA_DEADLINE_PROFILES_COPY=/tmp/x/profiles.json cargo test
    /// real_profiles_copy -- --ignored`. Writes only inside a temp dir.
    #[test]
    #[ignore]
    fn real_profiles_copy_round_trips() {
        let Ok(source) = std::env::var("APA_DEADLINE_PROFILES_COPY") else {
            return;
        };
        let dir = temp();
        let store = DeadlineProfileStore::in_dir(&dir.0);
        std::fs::create_dir_all(store.path.parent().unwrap()).unwrap();
        std::fs::copy(&source, &store.path).unwrap();
        let original = read(&store.path);
        let library = store.snapshot().unwrap();
        println!("{} profiles, selected {:?}", library.profiles.len(), library.selected().map(|p| p.name().to_string()));
        let first = library.profiles[0].id().to_string();
        store.select(&first).unwrap();
        let written = read(&store.path);
        for (i, profile) in original["profiles"].as_array().unwrap().iter().enumerate() {
            let id = normalize_uuid(profile["id"].as_str().unwrap()).unwrap();
            let after = written["profiles"].as_array().unwrap().iter().find(|p| p["id"] == json!(id)).unwrap();
            for (key, value) in profile.as_object().unwrap() {
                if key != "schemaVersion" && key != "id" {
                    assert_eq!(&after[key], value, "profile {i} key {key}");
                }
            }
        }
    }
}

/// Real-data checks on a temp copy of SwiftUI's library (`scripts/real-data/`). Ignored.
#[cfg(test)]
mod real_data_tests {
    use super::*;
    use crate::real_data_tests::{FileStamp, Report, copy_root, json_diff};
    use crate::test_support::TempDir;

    #[test]
    #[ignore]
    fn real_data_deadline_profile_library() {
        let Some(root) = copy_root() else { return };
        let source = root.join("app-support").join("DeadlineProfiles");
        let Ok(original) = std::fs::read(source.join("profiles.json")) else {
            eprintln!("REPORT DeadlineProfiles: no profiles.json in the copy");
            return;
        };
        let mut report = Report::new("DeadlineProfiles/profiles.json (deadline_profile_store)");
        let original_value: Value = serde_json::from_slice(&original).unwrap();
        if to_swift_json(&original_value, SwiftJsonFormat::PRETTY_SORTED_UNESCAPED).as_bytes() != original {
            report.notes.push("profiles.json is not in the atomic store's byte format".into());
        }
        // What SwiftUI's own save writes: `DeadlineProfile.init(from:)` upgrades a schema 1
        // profile to the current schema and defaults `voiceMemoDeliveryPolicy` to `exclude`.
        let mut upgraded_value = original_value.clone();
        let mut upgraded_profiles = 0;
        for profile in upgraded_value["profiles"].as_array_mut().into_iter().flatten() {
            if profile.get("schemaVersion").and_then(Value::as_i64).unwrap_or(1) < PROFILE_SCHEMA {
                upgraded_profiles += 1;
            }
            profile["schemaVersion"] = json!(PROFILE_SCHEMA);
            if profile.get("voiceMemoDeliveryPolicy").is_none() {
                profile["voiceMemoDeliveryPolicy"] = json!("exclude");
            }
        }
        let upgraded = to_swift_json(&upgraded_value, SwiftJsonFormat::PRETTY_SORTED_UNESCAPED).into_bytes();
        if upgraded_profiles > 0 {
            report.notes.push(format!(
                "{upgraded_profiles} schema 1 profile(s): a save upgrades them as SwiftUI's save does"
            ));
        }
        let tmp = TempDir::new("rd_deadline");
        let fresh = |label: &str| {
            let dir = tmp.path().join(label);
            crate::real_data_tests::copy_tree(&source, &dir.join("DeadlineProfiles"));
            DeadlineProfileStore::in_dir(&dir)
        };

        // Decode and encode the document the way a save would.
        let store = fresh("encode");
        match store.load() {
            Ok(doc) => {
                let encoded = to_swift_json(&doc.to_json(), SwiftJsonFormat::PRETTY_SORTED_UNESCAPED);
                report.record("profiles.json", &upgraded, encoded.as_bytes());
                report.notes.push(format!(
                    "{} profiles, selection {}",
                    doc.library.profiles.len(),
                    if doc.library.selected_profile_id.is_some() { "set" } else { "none" }
                ));
            }
            Err(e) => report.decode_failed.push(format!("profiles.json: {e:#}")),
        }

        // Opening the library (snapshot, which also runs the legacy import) writes nothing.
        let store = fresh("noop");
        let stamp = FileStamp::of(&store.path);
        let backup = FileStamp::of(&store.path.with_extension("json.backup"));
        if let Err(e) = store.snapshot() {
            report.problems.push(format!("snapshot: {e:#}"));
        }
        if let Some(what) = stamp.changed(&store.path) {
            report.problems.push(format!("snapshot without edits: profiles.json {what}"));
        }
        if let Some(what) = backup.changed(&store.path.with_extension("json.backup")) {
            report.problems.push(format!("snapshot without edits: profiles.json.backup {what}"));
        }

        // Saving every profile unchanged keeps SwiftUI's bytes.
        let store = fresh("update");
        if let Ok(library) = store.snapshot() {
            for profile in &library.profiles {
                if let Err(e) = store.update(profile) {
                    report.problems.push(format!("update unchanged profile: {e:#}"));
                }
            }
            let after = std::fs::read(&store.path).unwrap_or_default();
            if after != upgraded {
                let diff = json_diff(&upgraded_value, &serde_json::from_slice(&after).unwrap_or(Value::Null));
                report.problems.push(format!(
                    "update without edits changed the file: {:?}",
                    diff.all().collect::<Vec<_>>()
                ));
            }
        }

        // Renaming a profile changes only its name.
        let store = fresh("rename");
        if let Ok(library) = store.snapshot()
            && let Some(first) = library.profiles.first()
        {
            match store.rename(first.id(), "Rust rename check") {
                Ok(_) => {
                    let after: Value = serde_json::from_slice(&std::fs::read(&store.path).unwrap()).unwrap();
                    let changes: Vec<String> = json_diff(&upgraded_value, &after).all().collect();
                    let unexpected: Vec<&String> =
                        changes.iter().filter(|c| !c.starts_with("changed $.profiles[].name ")).collect();
                    if unexpected.is_empty() {
                        report.notes.push(format!("rename: only the name changed ({changes:?})"));
                    } else {
                        report.problems.push(format!("rename changed more than the name: {unexpected:?}"));
                    }
                }
                Err(e) => report.problems.push(format!("rename: {e:#}")),
            }
        }
        report.finish();
    }
}
