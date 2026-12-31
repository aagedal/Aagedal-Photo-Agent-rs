//! Known People library in SwiftUI's on-disk format.
//!
//! Location: [`crate::app_paths::SharedLibrary::KnownPeople`] (local Application Support or
//! the iCloud container, following SwiftUI's generation pointer). Layout, as written by
//! `Services/KnownPeopleService.swift`:
//!
//! - `people/<UUID>.json` — one `KnownPerson` per file, pretty-printed with sorted keys;
//! - `people/<UUID>.deleted` — tombstone `{"deletedAt", "id"}` so a delete propagates;
//! - `thumbnails/<personUUID>.jpg`, `embedding_thumbnails/<embeddingUUID>.jpg`;
//! - optional legacy `database.json` (read for people without a per-person file).
//!
//! Only people this app changed are rewritten (byte comparison against what was loaded), and a
//! person is only removed after an explicit delete/merge, so people that could not be read
//! (iCloud placeholders, newer formats) are never overwritten or discarded.
//!
//! The legacy Rust `known_people.json` (one averaged embedding per person) is migrated once.

use crate::app_paths::{KNOWN_PEOPLE_MANAGED_STATE, SharedLibrary};
use crate::face_data_store::current_provenance;
use crate::face_id::{FaceId, PersonId};
use crate::faces::FaceDetection;
use crate::swift_codec::{self, apple_now, data_base64, fem2_decode, fem2_encode, opt_data_base64, swift_double};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Most "not this person" faces kept per person (`knownPeopleMaxNegativeExamples`).
pub const MAX_NEGATIVE_EXAMPLES: usize = 40;
/// SwiftUI `UserDefaultsKeys.knownPeopleEmbeddingVersion`.
pub const EMBEDDING_VERSION_KEY: &str = "knownPeople.embeddingVersion";
/// SwiftUI `FaceRecognitionDefaults.embeddingVersion`.
pub const CURRENT_EMBEDDING_VERSION: i64 = 3;

// ── Model ───────────────────────────────────────────────────────────────────────────────────

/// One gallery sample (SwiftUI `PersonEmbedding`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PersonEmbedding {
    pub id: FaceId,
    #[serde(rename = "featurePrintData", with = "data_base64")]
    pub feature_print_data: Vec<u8>,
    #[serde(rename = "sourceDescription", default, skip_serializing_if = "Option::is_none")]
    pub source_description: Option<String>,
    #[serde(rename = "addedAt", default, serialize_with = "swift_double::serialize")]
    pub added_at: f64,
    #[serde(rename = "recognitionMode", default, skip_serializing_if = "Option::is_none")]
    pub recognition_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PersonEmbedding {
    /// `PersonEmbedding(detectedFace:)`.
    pub fn from_face(face: &FaceDetection) -> Option<Self> {
        if face.embedding.is_empty() {
            return None;
        }
        Some(Self {
            id: FaceId::new(),
            feature_print_data: fem2_encode(&face.embedding),
            source_description: Some(face.photo_name.clone()),
            added_at: apple_now(),
            recognition_mode: Some(
                face.swift
                    .embedding_mode
                    .clone()
                    .unwrap_or_else(|| "vision".to_string()),
            ),
            provenance: face_provenance(face),
            extra: Map::new(),
        })
    }

    pub fn vector(&self) -> Option<Vec<f32>> {
        fem2_decode(&self.feature_print_data)
    }

    /// `KnownPeopleService.comparableVectors` rule for one sample: a known provenance must equal
    /// the current one; a missing provenance is trusted (embedding space version 3).
    pub fn is_comparable(&self) -> bool {
        match &self.provenance {
            Some(p) => provenance_is_current(p),
            None => true,
        }
    }
}

/// A face the user said is not this person (SwiftUI `KnownPersonNegativeExample`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NegativeExample {
    pub id: FaceId,
    #[serde(rename = "featurePrintData", with = "data_base64")]
    pub feature_print_data: Vec<u8>,
    /// ~80 px JPEG of the face.
    #[serde(
        rename = "thumbnailData",
        default,
        with = "opt_data_base64",
        skip_serializing_if = "Option::is_none"
    )]
    pub thumbnail_data: Option<Vec<u8>>,
    #[serde(rename = "sourceDescription", default, skip_serializing_if = "Option::is_none")]
    pub source_description: Option<String>,
    #[serde(rename = "addedAt", default, serialize_with = "swift_double::serialize")]
    pub added_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl NegativeExample {
    pub fn from_face(face: &FaceDetection, id: FaceId, thumbnail: Option<Vec<u8>>) -> Option<Self> {
        if face.embedding.is_empty() {
            return None;
        }
        Some(Self {
            id,
            feature_print_data: fem2_encode(&face.embedding),
            thumbnail_data: thumbnail,
            source_description: Some(face.photo_name.clone()),
            added_at: apple_now(),
            provenance: face_provenance(face),
            extra: Map::new(),
        })
    }

    /// Unlike gallery samples, a negative without provenance is never trusted.
    pub fn is_comparable(&self) -> bool {
        self.provenance.as_ref().is_some_and(provenance_is_current)
    }

    /// `KnownPersonNegativeExample.merged`.
    pub fn merged(
        lists: &[&[NegativeExample]],
        excluding_gallery: &HashSet<Vec<u8>>,
        limit: usize,
    ) -> Vec<NegativeExample> {
        let mut seen_ids = HashSet::new();
        let mut seen_data: HashSet<Vec<u8>> = excluding_gallery.clone();
        let mut result = Vec::new();
        for example in lists.iter().flat_map(|l| l.iter()) {
            if !seen_ids.insert(example.id) {
                continue;
            }
            if !seen_data.insert(example.feature_print_data.clone()) {
                continue;
            }
            result.push(example.clone());
        }
        if result.len() <= limit {
            return result;
        }
        result.sort_by(|a, b| {
            b.added_at
                .total_cmp(&a.added_at)
                .then_with(|| b.id.to_string().cmp(&a.id.to_string()))
        });
        result.truncate(limit);
        result
    }
}

fn face_provenance(face: &FaceDetection) -> Option<Value> {
    face.swift
        .embedding_provenance
        .clone()
        .or_else(|| (face.embedding.len() == 512).then(current_provenance))
}

/// `KnownPeopleAdditionThumbnailService.encode`: re-encode a face thumbnail as JPEG, filled
/// into a `size`×`size` square when given (embedding thumbnails: 80 px, quality 0.7;
/// person thumbnail: original size, quality 0.85).
pub fn addition_thumbnail(data: &[u8], size: Option<u32>, quality: u8) -> Option<Vec<u8>> {
    let img = image::load_from_memory(data).ok()?;
    let img = match size {
        Some(s) => img.resize_to_fill(s, s, image::imageops::FilterType::Triangle),
        None => img,
    };
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    enc.encode_image(&img.to_rgb8()).ok()?;
    Some(out)
}

pub fn provenance_is_current(p: &Value) -> bool {
    *p == current_provenance()
}

/// A known person (SwiftUI `KnownPerson`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KnownPerson {
    pub id: PersonId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default)]
    pub embeddings: Vec<PersonEmbedding>,
    #[serde(rename = "representativeThumbnailID", default, skip_serializing_if = "Option::is_none")]
    pub representative_thumbnail_id: Option<FaceId>,
    #[serde(rename = "createdAt", default, serialize_with = "swift_double::serialize")]
    pub created_at: f64,
    #[serde(rename = "updatedAt", default, serialize_with = "swift_double::serialize")]
    pub updated_at: f64,
    /// Where this person was found in Person Names (`PersonNamesLinkNote`), verbatim.
    #[serde(rename = "personNamesLink", default, skip_serializing_if = "Option::is_none")]
    pub person_names_link: Option<Value>,
    #[serde(rename = "negativeExamples", default, skip_serializing_if = "Option::is_none")]
    pub negative_examples: Option<Vec<NegativeExample>>,
    /// Alternative spellings from the earlier Rust library. SwiftUI ignores this key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl KnownPerson {
    pub fn new(name: &str) -> Self {
        let now = apple_now();
        Self {
            id: FaceId::new(),
            name: name.trim().to_string(),
            role: None,
            notes: None,
            embeddings: Vec::new(),
            representative_thumbnail_id: None,
            created_at: now,
            updated_at: now,
            person_names_link: None,
            negative_examples: None,
            aliases: Vec::new(),
            extra: Map::new(),
        }
    }

    pub fn sample_count(&self) -> usize {
        self.embeddings.len()
    }

    pub fn negatives(&self) -> &[NegativeExample] {
        self.negative_examples.as_deref().unwrap_or(&[])
    }

    /// Gallery vectors in the current embedding space (`comparableVectors`).
    pub fn comparable_vectors(&self) -> Vec<Vec<f32>> {
        self.embeddings
            .iter()
            .filter(|e| e.is_comparable())
            .filter_map(|e| e.vector())
            .collect()
    }

    /// "Not this person" vectors in the current embedding space (`comparableNegativeVectors`).
    pub fn comparable_negative_vectors(&self) -> Vec<Vec<f32>> {
        self.negatives()
            .iter()
            .filter(|e| e.is_comparable())
            .filter_map(|e| fem2_decode(&e.feature_print_data))
            .collect()
    }

    fn touch(&mut self) {
        self.updated_at = apple_now();
    }

    /// Parse a person from the SwiftUI schema or the legacy Rust schema
    /// (`{id: u64, name, aliases, embedding, sample_count, notes}`).
    pub fn from_any_json(value: Value) -> Option<Self> {
        let is_legacy = value.get("id").is_some_and(|id| id.is_u64())
            || value.get("embedding").is_some_and(|e| e.is_array());
        if !is_legacy {
            return serde_json::from_value(value).ok();
        }
        let name = value.get("name")?.as_str()?.trim().to_string();
        let mut person = KnownPerson::new(&name);
        person.aliases = value
            .get("aliases")
            .and_then(|a| a.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        person.notes = value
            .get("notes")
            .and_then(|n| n.as_str())
            .filter(|n| !n.is_empty())
            .map(str::to_string);
        let embedding: Vec<f32> = value
            .get("embedding")
            .and_then(|e| e.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect())
            .unwrap_or_default();
        // The legacy library kept one averaged AuraFace vector per person. It becomes the
        // person's first gallery sample; legacy 64-d appearance vectors are not comparable with
        // any current model and are dropped (the person and name are kept).
        if embedding.len() == 512 {
            person.embeddings.push(PersonEmbedding {
                id: FaceId::new(),
                feature_print_data: fem2_encode(&embedding),
                source_description: Some("Migrated from earlier Known People".to_string()),
                added_at: person.created_at,
                recognition_mode: Some("vision".to_string()),
                provenance: Some(current_provenance()),
                extra: Map::new(),
            });
        }
        Some(person)
    }
}

/// Portable archive container for Known People backup (`.apa-people.json`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct KnownPeopleArchive {
    pub schema_version: u32,
    pub exported_at_utc: String,
    pub people: Vec<KnownPerson>,
}

/// Embedding-space report for the Known People library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KnownPeopleMigrationSummary {
    pub total_people: usize,
    pub total_samples: usize,
    pub auraface_v1_people: usize,
    pub legacy_64d_people: usize,
    pub no_embedding_people: usize,
}

// ── Library ─────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct KnownPeopleDatabase {
    pub people: Vec<KnownPerson>,
    /// Library directory this database reads and writes. `None` = in-memory only.
    root: Option<PathBuf>,
    /// Encoded bytes of each person as last read or written.
    saved: HashMap<PersonId, Vec<u8>>,
    /// Set when the library must not be written by this app (managed SwiftUI store).
    read_only_reason: Option<String>,
    /// Thumbnails waiting for the next save: (relative path, JPEG bytes).
    pending_thumbnails: Vec<(PathBuf, Vec<u8>)>,
}

impl Serialize for KnownPeopleDatabase {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Out<'a> {
            people: &'a [KnownPerson],
        }
        Out {
            people: &self.people,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for KnownPeopleDatabase {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            people: Vec<Value>,
        }
        let raw = In::deserialize(d)?;
        Ok(Self {
            people: raw
                .people
                .into_iter()
                .filter_map(KnownPerson::from_any_json)
                .collect(),
            ..Default::default()
        })
    }
}

impl PartialEq for KnownPeopleDatabase {
    fn eq(&self, other: &Self) -> bool {
        self.people == other.people
    }
}

fn encode_person(p: &KnownPerson) -> Vec<u8> {
    serde_json::to_value(p)
        .and_then(swift_codec::to_sorted_pretty_json)
        .unwrap_or_default()
}

fn person_id_from_file(path: &Path, ext: &str) -> Option<PersonId> {
    if path.extension()?.to_str()? != ext {
        return None;
    }
    FaceId::parse(path.file_stem()?.to_str()?)
}

pub fn normalized_name(name: &str) -> String {
    crate::face_data_store::nfc(name.trim()).to_lowercase()
}

impl KnownPeopleDatabase {
    /// The SwiftUI library for this machine, plus a one-time migration of the legacy Rust
    /// `known_people.json`.
    pub fn load() -> Self {
        let root = SharedLibrary::KnownPeople.dir();
        let mut db = Self::load_from(&root);
        db.stamp_embedding_version_if_needed(&root);
        db.migrate_legacy_rust_library(&crate::templates::app_config_dir().join("known_people.json"));
        db
    }

    pub fn read_only_reason(&self) -> Option<&str> {
        self.read_only_reason.as_deref()
    }

    /// Read every person under `root` (tombstoned people are skipped).
    pub fn load_from(root: &Path) -> Self {
        let mut db = Self {
            root: Some(root.to_path_buf()),
            ..Default::default()
        };
        if root.join(KNOWN_PEOPLE_MANAGED_STATE).exists() {
            db.read_only_reason = Some(
                "This Known People library is managed by Aagedal Photo Agent's iCloud replacement; \
                 edit it in the Mac app."
                    .to_string(),
            );
        }
        let people_dir = root.join("people");
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&people_dir)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        entries.sort();
        let tombstoned: HashSet<PersonId> = entries
            .iter()
            .filter_map(|p| person_id_from_file(p, "deleted"))
            .collect();
        let mut seen = HashSet::new();
        for path in &entries {
            let Some(file_id) = person_id_from_file(path, "json") else {
                continue;
            };
            if tombstoned.contains(&file_id) {
                continue;
            }
            let Some(person) = std::fs::read(path)
                .ok()
                .and_then(|b| serde_json::from_slice::<KnownPerson>(&b).ok())
            else {
                continue;
            };
            if person.id != file_id || !seen.insert(person.id) {
                continue;
            }
            db.saved.insert(person.id, encode_person(&person));
            db.people.push(person);
        }
        // Legacy single-file `database.json`: people without a per-person file are adopted and
        // written as per-person files on the next save (SwiftUI removes the old file itself).
        if let Some(legacy) = std::fs::read(root.join("database.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            && let Some(list) = legacy.get("people").and_then(|p| p.as_array())
        {
            for value in list {
                if let Ok(person) = serde_json::from_value::<KnownPerson>(value.clone())
                    && !tombstoned.contains(&person.id)
                    && seen.insert(person.id)
                    && !people_dir.join(format!("{}.json", person.id)).exists()
                {
                    db.people.push(person);
                }
            }
        }
        db
    }

    /// `migrateEmbeddingVersionIfNeeded`, minus SwiftUI's backup-and-reset branch: stamp the
    /// current version when SwiftUI would (empty library, or the shared iCloud library on an
    /// unstamped Mac). Never resets the library.
    fn stamp_embedding_version_if_needed(&self, root: &Path) {
        let defaults = crate::swift_defaults::shared();
        if defaults.int(EMBEDDING_VERSION_KEY).is_some() || self.read_only_reason.is_some() {
            return;
        }
        let is_icloud = SharedLibrary::KnownPeople
            .icloud_dir()
            .is_some_and(|cloud| root.starts_with(cloud));
        if self.people.is_empty() || is_icloud {
            let _ = defaults.set_int(EMBEDDING_VERSION_KEY, CURRENT_EMBEDDING_VERSION);
        }
    }

    /// Adopt people from the legacy Rust `known_people.json` whose names aren't in the library
    /// yet, save them, then rename the legacy file so this runs once.
    pub fn migrate_legacy_rust_library(&mut self, legacy_path: &Path) -> usize {
        if self.read_only_reason.is_some() || !legacy_path.exists() {
            return 0;
        }
        let Some(legacy) = std::fs::read(legacy_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<KnownPeopleDatabase>(&b).ok())
        else {
            return 0;
        };
        let existing: HashSet<String> = self.people.iter().map(|p| normalized_name(&p.name)).collect();
        let mut added = 0;
        for person in legacy.people {
            if person.name.trim().is_empty() || existing.contains(&normalized_name(&person.name)) {
                continue;
            }
            self.people.push(person);
            added += 1;
        }
        if self.save().is_ok() {
            let _ = std::fs::rename(legacy_path, legacy_path.with_extension("json.migrated"));
        }
        added
    }

    /// Write every changed person, remove explicitly deleted ones (with tombstones), and flush
    /// pending thumbnails.
    pub fn save(&mut self) -> std::io::Result<()> {
        let Some(root) = self.root.clone() else {
            return Ok(());
        };
        if self.read_only_reason.is_some() {
            return Ok(());
        }
        let people_dir = root.join("people");
        std::fs::create_dir_all(&people_dir)?;
        let mut result = Ok(());
        let current_ids: HashSet<PersonId> = self.people.iter().map(|p| p.id).collect();

        // Embedding thumbnails of samples removed from a person since the last save.
        let mut stale_embedding_thumbs: Vec<FaceId> = Vec::new();
        for person in &self.people {
            let bytes = encode_person(person);
            if self.saved.get(&person.id) == Some(&bytes) {
                continue;
            }
            if let Some(old) = self
                .saved
                .get(&person.id)
                .and_then(|b| serde_json::from_slice::<KnownPerson>(b).ok())
            {
                let keep: HashSet<FaceId> = person.embeddings.iter().map(|e| e.id).collect();
                stale_embedding_thumbs.extend(old.embeddings.iter().map(|e| e.id).filter(|id| !keep.contains(id)));
            }
            match crate::metadata::jpeg::atomic_write(&people_dir.join(format!("{}.json", person.id)), &bytes) {
                Ok(()) => {
                    self.saved.insert(person.id, bytes);
                }
                Err(e) => result = Err(std::io::Error::other(e)),
            }
        }

        let removed: Vec<PersonId> = self
            .saved
            .keys()
            .filter(|id| !current_ids.contains(id))
            .copied()
            .collect();
        for id in removed {
            let old = self
                .saved
                .get(&id)
                .and_then(|b| serde_json::from_slice::<KnownPerson>(b).ok());
            let tombstone = serde_json::json!({ "deletedAt": apple_now(), "id": id.to_string() });
            let tomb_bytes = swift_codec::to_sorted_pretty_json(tombstone).unwrap_or_default();
            if let Err(e) =
                crate::metadata::jpeg::atomic_write(&people_dir.join(format!("{id}.deleted")), &tomb_bytes)
            {
                result = Err(std::io::Error::other(e));
                continue;
            }
            let _ = std::fs::remove_file(people_dir.join(format!("{id}.json")));
            let _ = std::fs::remove_file(root.join("thumbnails").join(format!("{id}.jpg")));
            if let Some(old) = old {
                // Samples moved to a merge target keep their thumbnails.
                let kept: HashSet<FaceId> = self
                    .people
                    .iter()
                    .flat_map(|p| p.embeddings.iter().map(|e| e.id))
                    .collect();
                stale_embedding_thumbs.extend(old.embeddings.iter().map(|e| e.id).filter(|e| !kept.contains(e)));
            }
            self.saved.remove(&id);
        }
        for id in stale_embedding_thumbs {
            let _ = std::fs::remove_file(root.join("embedding_thumbnails").join(format!("{id}.jpg")));
        }
        for (rel, bytes) in std::mem::take(&mut self.pending_thumbnails) {
            let path = root.join(rel);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = crate::metadata::jpeg::atomic_write(&path, &bytes);
        }
        result
    }

    // ── Thumbnails ──────────────────────────────────────────────────────────────────────────

    /// The person's picture (`thumbnails/<id>.jpg`), shown by the face review queue.
    pub fn person_thumbnail_path(&self, person_id: PersonId) -> Option<PathBuf> {
        self.root.as_ref().map(|r| r.join("thumbnails").join(format!("{person_id}.jpg")))
    }

    pub fn embedding_thumbnail_path(&self, embedding_id: FaceId) -> Option<PathBuf> {
        self.root
            .as_ref()
            .map(|r| r.join("embedding_thumbnails").join(format!("{embedding_id}.jpg")))
    }

    pub fn queue_embedding_thumbnail(&mut self, embedding_id: FaceId, jpeg: Vec<u8>) {
        self.pending_thumbnails
            .push((PathBuf::from("embedding_thumbnails").join(format!("{embedding_id}.jpg")), jpeg));
    }

    pub fn queue_person_thumbnail(&mut self, person_id: PersonId, jpeg: Vec<u8>) {
        self.pending_thumbnails
            .push((PathBuf::from("thumbnails").join(format!("{person_id}.jpg")), jpeg));
    }

    // ── Queries ─────────────────────────────────────────────────────────────────────────────

    pub fn person(&self, id: PersonId) -> Option<&KnownPerson> {
        self.people.iter().find(|p| p.id == id)
    }

    pub fn person_mut(&mut self, id: PersonId) -> Option<&mut KnownPerson> {
        self.people.iter_mut().find(|p| p.id == id)
    }

    /// `person(byName:)`: trimmed, case-insensitive.
    pub fn person_by_name(&self, name: &str) -> Option<&KnownPerson> {
        let key = normalized_name(name);
        if key.is_empty() {
            return None;
        }
        self.people.iter().find(|p| normalized_name(&p.name) == key)
    }

    pub fn contains_name(&self, name: &str) -> bool {
        self.person_by_name(name).is_some()
    }

    /// Search by name or alias for inline face-rename autocomplete.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&KnownPerson> {
        let q = query.trim().to_lowercase();
        self.people
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_lowercase().contains(&q)
                    || p.aliases.iter().any(|a| a.to_lowercase().contains(&q))
            })
            .take(limit)
            .collect()
    }

    pub fn migration_summary(&self) -> KnownPeopleMigrationSummary {
        let mut s = KnownPeopleMigrationSummary {
            total_people: self.people.len(),
            ..Default::default()
        };
        for p in &self.people {
            s.total_samples += p.sample_count();
            let dims: Vec<usize> = p.embeddings.iter().filter_map(|e| e.vector()).map(|v| v.len()).collect();
            if dims.iter().any(|d| *d >= 256) {
                s.auraface_v1_people += 1;
            } else if !dims.is_empty() {
                s.legacy_64d_people += 1;
            } else {
                s.no_embedding_people += 1;
            }
        }
        s
    }

    // ── Mutations (KnownPeopleService) ──────────────────────────────────────────────────────

    /// `addOrMergePerson`: a new person, or new samples (deduped by bytes) for the person with
    /// that name. Faces added to a gallery stop being "not this person".
    /// Returns `(person id, added to existing)`.
    pub fn add_or_merge_person(
        &mut self,
        name: &str,
        embeddings: Vec<PersonEmbedding>,
        embedding_thumbnails: HashMap<FaceId, Vec<u8>>,
        person_thumbnail: Option<Vec<u8>>,
    ) -> Option<(PersonId, bool)> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(existing_id) = self.person_by_name(trimmed).map(|p| p.id) {
            let added_ids = self.add_embeddings_deduped(existing_id, embeddings);
            for (id, jpeg) in embedding_thumbnails {
                if added_ids.contains(&id) {
                    self.queue_embedding_thumbnail(id, jpeg);
                }
            }
            return Some((existing_id, true));
        }
        let mut person = KnownPerson::new(trimmed);
        person.representative_thumbnail_id = embeddings.first().map(|e| e.id);
        person.embeddings = embeddings;
        let id = person.id;
        self.people.push(person);
        if let Some(jpeg) = person_thumbnail {
            self.queue_person_thumbnail(id, jpeg);
        }
        for (eid, jpeg) in embedding_thumbnails {
            self.queue_embedding_thumbnail(eid, jpeg);
        }
        Some((id, false))
    }

    /// `addEmbeddingsDeduped`. Returns the ids actually added.
    pub fn add_embeddings_deduped(&mut self, person_id: PersonId, embeddings: Vec<PersonEmbedding>) -> HashSet<FaceId> {
        let Some(person) = self.person_mut(person_id) else {
            return HashSet::new();
        };
        let existing: HashSet<Vec<u8>> = person.embeddings.iter().map(|e| e.feature_print_data.clone()).collect();
        let mut seen = existing.clone();
        let new: Vec<PersonEmbedding> = embeddings
            .into_iter()
            .filter(|e| seen.insert(e.feature_print_data.clone()))
            .collect();
        if new.is_empty() {
            return HashSet::new();
        }
        let added_data: HashSet<Vec<u8>> = new.iter().map(|e| e.feature_print_data.clone()).collect();
        let ids = new.iter().map(|e| e.id).collect();
        person.embeddings.extend(new);
        if let Some(negs) = person.negative_examples.take() {
            let kept: Vec<NegativeExample> = negs
                .into_iter()
                .filter(|n| !added_data.contains(&n.feature_print_data))
                .collect();
            person.negative_examples = (!kept.is_empty()).then_some(kept);
        }
        if person.representative_thumbnail_id.is_none() {
            person.representative_thumbnail_id = person.embeddings.first().map(|e| e.id);
        }
        person.touch();
        ids
    }

    /// `removeEmbedding`.
    pub fn remove_embedding(&mut self, person_id: PersonId, embedding_id: FaceId) -> bool {
        let Some(person) = self.person_mut(person_id) else {
            return false;
        };
        let before = person.embeddings.len();
        person.embeddings.retain(|e| e.id != embedding_id);
        if person.embeddings.len() == before {
            return false;
        }
        if person.representative_thumbnail_id == Some(embedding_id) {
            person.representative_thumbnail_id = person.embeddings.first().map(|e| e.id);
        }
        person.touch();
        true
    }

    /// "Set as Key Face": the sample becomes the representative, and its thumbnail the
    /// person's thumbnail (re-encoded at quality 0.85, like SwiftUI).
    pub fn set_representative(&mut self, person_id: PersonId, embedding_id: FaceId) -> bool {
        let thumb = self
            .embedding_thumbnail_path(embedding_id)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|data| addition_thumbnail(&data, None, 85));
        let Some(person) = self.person_mut(person_id) else {
            return false;
        };
        if !person.embeddings.iter().any(|e| e.id == embedding_id) {
            return false;
        }
        person.representative_thumbnail_id = Some(embedding_id);
        person.touch();
        if let Some(jpeg) = thumb {
            self.queue_person_thumbnail(person_id, jpeg);
        }
        true
    }

    /// `recordNegativeExamples`: faces in the gallery are not stored.
    pub fn record_negative_examples(&mut self, person_id: PersonId, examples: Vec<NegativeExample>) -> bool {
        if examples.is_empty() {
            return false;
        }
        let Some(person) = self.person_mut(person_id) else {
            return false;
        };
        let gallery: HashSet<Vec<u8>> = person.embeddings.iter().map(|e| e.feature_print_data.clone()).collect();
        let current = person.negatives().to_vec();
        let merged = NegativeExample::merged(&[&current, &examples], &gallery, MAX_NEGATIVE_EXAMPLES);
        if merged == current {
            return false;
        }
        person.negative_examples = (!merged.is_empty()).then_some(merged);
        person.touch();
        true
    }

    /// `removeNegativeExamples`.
    pub fn remove_negative_examples(&mut self, person_id: PersonId, ids: &HashSet<FaceId>) -> bool {
        let Some(person) = self.person_mut(person_id) else {
            return false;
        };
        let before = person.negatives().len();
        let after: Vec<NegativeExample> = person
            .negatives()
            .iter()
            .filter(|n| !ids.contains(&n.id))
            .cloned()
            .collect();
        if after.len() == before {
            return false;
        }
        person.negative_examples = (!after.is_empty()).then_some(after);
        person.touch();
        true
    }

    /// Stores a person's Person Names link note (`updatePersonNamesLinkInBackground`). A note
    /// found on its own is not an edit of the person and leaves `updatedAt` alone; one the user
    /// confirmed is. Returns whether anything changed.
    pub fn set_person_names_link(&mut self, id: PersonId, note: Value, user_confirmed: bool) -> bool {
        let Some(person) = self.person_mut(id) else {
            return false;
        };
        if person.person_names_link.as_ref() == Some(&note) {
            return false;
        }
        person.person_names_link = Some(note);
        if user_confirmed {
            person.touch();
        }
        true
    }

    /// Sets a person's role (the sidebar's Role field). Blank clears it.
    pub fn set_role(&mut self, id: PersonId, role: &str) -> bool {
        let trimmed = role.trim();
        let next = (!trimmed.is_empty()).then(|| trimmed.to_string());
        let Some(person) = self.person_mut(id) else {
            return false;
        };
        if person.role == next {
            return false;
        }
        person.role = next;
        person.touch();
        true
    }

    /// `thumbnails/<personUUID>.jpg`, only when the file exists (the Teams Library face tile
    /// falls back to the person's initial otherwise).
    pub fn existing_person_thumbnail_path(&self, id: PersonId) -> Option<PathBuf> {
        self.person_thumbnail_path(id).filter(|path| path.exists())
    }

    pub fn rename_person(&mut self, id: PersonId, new_name: &str) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(person) = self.person_mut(id) else {
            return false;
        };
        if person.name == trimmed {
            return false;
        }
        person.name = trimmed.to_string();
        person.touch();
        true
    }

    pub fn delete_person(&mut self, id: PersonId) -> bool {
        let before = self.people.len();
        self.people.retain(|p| p.id != id);
        self.people.len() != before
    }

    /// `mergePeople(sourceID:intoTargetID:)`: samples (deduped by bytes) and negatives move to
    /// the target; the source is deleted. Rust-only aliases carry the source's name.
    pub fn merge_people(&mut self, source_id: PersonId, target_id: PersonId) -> bool {
        if source_id == target_id {
            return false;
        }
        let Some(src_pos) = self.people.iter().position(|p| p.id == source_id) else {
            return false;
        };
        if self.person(target_id).is_none() {
            return false;
        }
        let source = self.people.remove(src_pos);
        let Some(target) = self.person_mut(target_id) else {
            return false;
        };
        let existing: HashSet<Vec<u8>> = target.embeddings.iter().map(|e| e.feature_print_data.clone()).collect();
        let new: Vec<PersonEmbedding> = source
            .embeddings
            .iter()
            .filter(|e| !existing.contains(&e.feature_print_data))
            .cloned()
            .collect();
        target.embeddings.extend(new);
        let gallery: HashSet<Vec<u8>> = target.embeddings.iter().map(|e| e.feature_print_data.clone()).collect();
        let current = target.negatives().to_vec();
        let merged = NegativeExample::merged(&[&current, source.negatives()], &gallery, MAX_NEGATIVE_EXAMPLES);
        target.negative_examples = (!merged.is_empty()).then_some(merged);
        if normalized_name(&source.name) != normalized_name(&target.name)
            && !target.aliases.iter().any(|a| normalized_name(a) == normalized_name(&source.name))
        {
            target.aliases.push(source.name.clone());
        }
        for alias in source.aliases {
            if !target.aliases.iter().any(|a| normalized_name(a) == normalized_name(&alias)) {
                target.aliases.push(alias);
            }
        }
        if target.person_names_link.is_none() {
            target.person_names_link = source.person_names_link;
        }
        target.touch();
        true
    }

    /// Privacy action: drop samples that are not 512-d AuraFace vectors.
    pub fn prune_legacy_embeddings(&mut self) -> usize {
        let mut pruned = 0;
        for p in &mut self.people {
            let before = p.embeddings.len();
            p.embeddings.retain(|e| e.vector().is_some_and(|v| v.len() >= 256));
            if p.embeddings.len() != before {
                pruned += 1;
                p.touch();
            }
        }
        pruned
    }

    /// Privacy action: remove all face data (and, with `clear_names`, the people themselves).
    pub fn purge_biometric_data(&mut self, clear_names: bool) -> usize {
        let count = self.people.len();
        if clear_names {
            self.people.clear();
        } else {
            for p in &mut self.people {
                p.embeddings.clear();
                p.negative_examples = None;
                p.representative_thumbnail_id = None;
                p.touch();
            }
        }
        count
    }

    /// Export a portable archive JSON (`.apa-people.json`).
    pub fn export_archive_to(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let archive = KnownPeopleArchive {
            schema_version: 3,
            exported_at_utc: chrono::Utc::now().to_rfc3339(),
            people: self.people.clone(),
        };
        let json = serde_json::to_string_pretty(&archive)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Import an archive (current or legacy Rust schema), merging by name or replacing.
    pub fn import_archive_from(&mut self, path: &Path, merge: bool) -> anyhow::Result<usize> {
        let bytes = std::fs::read(path)?;
        let archive: KnownPeopleDatabase = serde_json::from_slice(&bytes)?;
        if !merge {
            self.people.clear();
        }
        Ok(self.import_people(archive.people))
    }

    /// Replace the whole library with `people` (People Library import). Like SwiftUI's
    /// managed replacement, which swaps in a fresh root, everything else under `people/`,
    /// `thumbnails/` and `embedding_thumbnails/` goes — including tombstones, which would
    /// otherwise hide re-imported people — and so does a legacy `database.json`.
    pub fn replace_library(
        &mut self,
        people: Vec<KnownPerson>,
        person_thumbnails: HashMap<PersonId, Vec<u8>>,
        embedding_thumbnails: HashMap<FaceId, Vec<u8>>,
    ) -> std::io::Result<()> {
        if let Some(reason) = &self.read_only_reason {
            return Err(std::io::Error::other(reason.clone()));
        }
        let Some(root) = self.root.clone() else {
            self.people = people;
            return Ok(());
        };
        let keep_people: HashSet<String> = people.iter().map(|p| format!("{}.json", p.id)).collect();
        let keep_person_thumbs: HashSet<String> = person_thumbnails.keys().map(|id| format!("{id}.jpg")).collect();
        let keep_embedding_thumbs: HashSet<String> =
            embedding_thumbnails.keys().map(|id| format!("{id}.jpg")).collect();
        let prune = |dir: &Path, keep: &HashSet<String>| {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !keep.contains(&name) && entry.path().is_file() {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        };
        let people_dir = root.join("people");
        std::fs::create_dir_all(&people_dir)?;
        for person in &people {
            crate::metadata::jpeg::atomic_write(&people_dir.join(format!("{}.json", person.id)), &encode_person(person))
                .map_err(std::io::Error::other)?;
        }
        for (dir, files) in [
            ("thumbnails", person_thumbnails.iter().map(|(id, b)| (id.to_string(), b)).collect::<Vec<_>>()),
            ("embedding_thumbnails", embedding_thumbnails.iter().map(|(id, b)| (id.to_string(), b)).collect()),
        ] {
            let dir = root.join(dir);
            std::fs::create_dir_all(&dir)?;
            for (id, bytes) in files {
                crate::metadata::jpeg::atomic_write(&dir.join(format!("{id}.jpg")), bytes).map_err(std::io::Error::other)?;
            }
        }
        prune(&people_dir, &keep_people);
        prune(&root.join("thumbnails"), &keep_person_thumbs);
        prune(&root.join("embedding_thumbnails"), &keep_embedding_thumbs);
        let _ = std::fs::remove_file(root.join("database.json"));
        self.saved = people.iter().map(|p| (p.id, encode_person(p))).collect();
        self.people = people;
        self.pending_thumbnails.clear();
        Ok(())
    }

    /// Legacy ZIP import (`importFromZip`): add people whose UUID is new to the library and
    /// has neither a record nor a tombstone on disk (an unreadable record or a deletion is
    /// never overwritten). Thumbnails are queued for the next save. Returns how many were added.
    pub fn add_unseen_people(
        &mut self,
        people: Vec<KnownPerson>,
        person_thumbnails: HashMap<PersonId, Vec<u8>>,
        embedding_thumbnails: HashMap<FaceId, Vec<u8>>,
    ) -> usize {
        let mut admitted: HashSet<PersonId> = self.people.iter().map(|p| p.id).collect();
        let mut added = 0;
        for person in people {
            if !admitted.insert(person.id) {
                continue;
            }
            if let Some(root) = &self.root {
                let dir = root.join("people");
                if dir.join(format!("{}.json", person.id)).exists() || dir.join(format!("{}.deleted", person.id)).exists() {
                    continue;
                }
            }
            if let Some(bytes) = person_thumbnails.get(&person.id) {
                self.queue_person_thumbnail(person.id, bytes.clone());
            }
            for e in &person.embeddings {
                if let Some(bytes) = embedding_thumbnails.get(&e.id) {
                    self.queue_embedding_thumbnail(e.id, bytes.clone());
                }
            }
            self.people.push(person);
            added += 1;
        }
        added
    }

    /// Merge people into the library (by name; new ids when an id is taken). Never removes
    /// anyone. Returns the number imported.
    pub fn import_people(&mut self, people: Vec<KnownPerson>) -> usize {
        let mut imported = 0usize;
        for person in people {
            if let Some(existing) = self.person_by_name(&person.name).map(|p| p.id) {
                self.add_embeddings_deduped(existing, person.embeddings.clone());
                if !person.negatives().is_empty() {
                    self.record_negative_examples(existing, person.negatives().to_vec());
                }
                if let Some(dst) = self.person_mut(existing) {
                    for al in person.aliases {
                        if !dst.aliases.iter().any(|a| a.eq_ignore_ascii_case(&al)) {
                            dst.aliases.push(al);
                        }
                    }
                    if dst.notes.is_none() {
                        dst.notes = person.notes;
                    }
                }
            } else {
                let mut person = person;
                if self.person(person.id).is_some() {
                    person.id = FaceId::new();
                }
                self.people.push(person);
            }
            imported += 1;
        }
        imported
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(dim: usize, i: usize) -> Vec<f32> {
        let mut v = vec![0.0; dim];
        v[i] = 1.0;
        v
    }

    fn emb(v: &[f32]) -> PersonEmbedding {
        PersonEmbedding {
            id: FaceId::new(),
            feature_print_data: fem2_encode(v),
            source_description: Some("x.jpg".into()),
            added_at: 1.0,
            recognition_mode: Some("vision".into()),
            provenance: None,
            extra: Map::new(),
        }
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa_kp_{tag}_{}", FaceId::new()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const SWIFT_PERSON: &str = r#"{
      "createdAt" : 788000000.5,
      "embeddings" : [
        {"addedAt" : 788000001, "featurePrintData" : "FEATURE", "id" : "0B6B4E8E-1D7C-4C1B-9E4D-111111111111", "recognitionMode" : "vision", "sourceDescription" : "IMG_1.jpg"}
      ],
      "id" : "8292252F-1B5A-4C3E-9D7A-0123456789AB",
      "name" : "Kari Nordmann",
      "personNamesLink" : {"name" : "Kari Nordmann", "nameWasShared" : false, "path" : ["Team", "Players"]},
      "representativeThumbnailID" : "0B6B4E8E-1D7C-4C1B-9E4D-111111111111",
      "updatedAt" : 788000002,
      "futureKey" : 42
    }"#;

    fn swift_person_json() -> String {
        SWIFT_PERSON.replace("FEATURE", &swift_codec::base64_encode(&fem2_encode(&unit(512, 3))))
    }

    #[test]
    fn reads_swift_people_and_rewrites_only_changed_ones() {
        let root = temp_root("rw");
        let people = root.join("people");
        std::fs::create_dir_all(&people).unwrap();
        let path = people.join("8292252F-1B5A-4C3E-9D7A-0123456789AB.json");
        std::fs::write(&path, swift_person_json()).unwrap();
        // A tombstoned person is skipped; an unreadable file is left alone.
        std::fs::write(people.join("11111111-2222-3333-4444-555555555555.json"), "{oops").unwrap();
        let tomb_id = "AAAAAAAA-2222-3333-4444-555555555555";
        std::fs::write(people.join(format!("{tomb_id}.deleted")), r#"{"deletedAt":1,"id":"AAAAAAAA-2222-3333-4444-555555555555"}"#).unwrap();
        let mut dead = serde_json::from_str::<Value>(&swift_person_json()).unwrap();
        dead["id"] = tomb_id.into();
        std::fs::write(people.join(format!("{tomb_id}.json")), dead.to_string()).unwrap();

        let mut db = KnownPeopleDatabase::load_from(&root);
        assert_eq!(db.people.len(), 1);
        let p = &db.people[0];
        assert_eq!(p.name, "Kari Nordmann");
        assert_eq!(p.comparable_vectors().len(), 1, "provenance-less samples are trusted");
        assert!(p.person_names_link.is_some());

        // Unchanged → nothing rewritten (file keeps SwiftUI's exact bytes).
        let before = std::fs::read(&path).unwrap();
        db.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Changed → rewritten in the SwiftUI schema, unknown keys preserved.
        let pid = db.people[0].id;
        assert!(db.rename_person(pid, "Kari N."));
        db.save().unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["name"], "Kari N.");
        assert_eq!(v["futureKey"], 42);
        assert_eq!(v["personNamesLink"]["path"][1], "Players");
        assert!(people.join("11111111-2222-3333-4444-555555555555.json").exists());

        // Delete writes a tombstone and removes the record.
        assert!(db.delete_person(pid));
        db.save().unwrap();
        assert!(!path.exists());
        let tomb: Value = serde_json::from_slice(
            &std::fs::read(people.join("8292252F-1B5A-4C3E-9D7A-0123456789AB.deleted")).unwrap(),
        )
        .unwrap();
        assert_eq!(tomb["id"], "8292252F-1B5A-4C3E-9D7A-0123456789AB");
        assert!(tomb["deletedAt"].as_f64().unwrap() > 0.0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrates_legacy_rust_known_people_once() {
        let root = temp_root("legacy");
        let legacy = root.join("known_people.json");
        let centroid: Vec<f32> = unit(512, 7);
        std::fs::write(
            &legacy,
            serde_json::json!({"version":1,"next_id":3,"people":[
                {"id":1,"name":"Ola","aliases":["Ola N"],"embedding":centroid,"sample_count":4,"notes":"Coach"},
                {"id":2,"name":"Kari","aliases":[],"embedding":[0.1,0.2],"sample_count":1,"notes":""}
            ]})
            .to_string(),
        )
        .unwrap();
        let lib = root.join("KnownPeople");
        let mut db = KnownPeopleDatabase::load_from(&lib);
        assert_eq!(db.migrate_legacy_rust_library(&legacy), 2);
        assert!(!legacy.exists());
        assert!(root.join("known_people.json.migrated").exists());
        let again = KnownPeopleDatabase::load_from(&lib);
        assert_eq!(again.people.len(), 2);
        let ola = again.person_by_name("ola").unwrap();
        assert_eq!(ola.sample_count(), 1);
        assert_eq!(ola.aliases, vec!["Ola N".to_string()]);
        assert_eq!(ola.notes.as_deref(), Some("Coach"));
        assert!(ola.embeddings[0].provenance.as_ref().is_some_and(provenance_is_current));
        // Legacy 64-d vectors are dropped but the person is kept.
        assert_eq!(again.person_by_name("Kari").unwrap().sample_count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn negatives_merge_dedupe_and_cap_like_swift() {
        let mk = |i: usize, added: f64| NegativeExample {
            id: FaceId::new(),
            feature_print_data: fem2_encode(&unit(8, i % 8)),
            thumbnail_data: None,
            source_description: None,
            added_at: added,
            provenance: Some(current_provenance()),
            extra: Map::new(),
        };
        let a = mk(1, 1.0);
        let dup_bytes = NegativeExample { id: FaceId::new(), ..a.clone() };
        let b = mk(2, 2.0);
        let gallery: HashSet<Vec<u8>> = [b.feature_print_data.clone()].into_iter().collect();
        let merged = NegativeExample::merged(&[&[a.clone()], &[dup_bytes, a.clone(), b]], &gallery, 40);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, a.id);

        let many: Vec<NegativeExample> = (0..6).map(|i| NegativeExample {
            feature_print_data: fem2_encode(&[i as f32 + 1.0]),
            ..mk(i, i as f64)
        }).collect();
        let capped = NegativeExample::merged(&[&many], &HashSet::new(), 3);
        let added: Vec<f64> = capped.iter().map(|n| n.added_at).collect();
        assert_eq!(added, vec![5.0, 4.0, 3.0]);
    }

    #[test]
    fn add_merge_and_negative_bookkeeping() {
        let mut db = KnownPeopleDatabase::default();
        let e1 = emb(&unit(512, 1));
        let (id, existed) = db.add_or_merge_person("Ola", vec![e1.clone()], HashMap::new(), None).unwrap();
        assert!(!existed);
        let neg = NegativeExample {
            id: FaceId::new(),
            feature_print_data: fem2_encode(&unit(512, 2)),
            thumbnail_data: None,
            source_description: None,
            added_at: 1.0,
            provenance: Some(current_provenance()),
            extra: Map::new(),
        };
        assert!(db.record_negative_examples(id, vec![neg.clone()]));
        // A gallery face is never stored as a negative.
        let in_gallery = NegativeExample { id: FaceId::new(), feature_print_data: e1.feature_print_data.clone(), ..neg.clone() };
        assert!(!db.record_negative_examples(id, vec![in_gallery]));
        // Adding the negative's face to the gallery forgets the negative.
        let (same, existed) = db
            .add_or_merge_person(" ola ", vec![emb(&unit(512, 2)), emb(&unit(512, 1))], HashMap::new(), None)
            .unwrap();
        assert!(existed);
        assert_eq!(same, id);
        let p = db.person(id).unwrap();
        assert_eq!(p.sample_count(), 2, "duplicates by bytes are skipped");
        assert!(p.negative_examples.is_none());

        let (kari, _) = db.add_or_merge_person("Kari", vec![emb(&unit(512, 5))], HashMap::new(), None).unwrap();
        db.record_negative_examples(kari, vec![NegativeExample { id: FaceId::new(), feature_print_data: fem2_encode(&unit(512, 9)), ..neg }]);
        assert!(db.merge_people(kari, id));
        let p = db.person(id).unwrap();
        assert_eq!(p.sample_count(), 3);
        assert_eq!(p.negatives().len(), 1);
        assert_eq!(p.aliases, vec!["Kari".to_string()]);
        assert!(db.person(kari).is_none());
    }

    #[test]
    fn foreign_provenance_samples_are_not_compared() {
        let mut p = KnownPerson::new("X");
        let mut foreign = emb(&unit(512, 0));
        foreign.provenance = Some(serde_json::json!({"componentID":"other"}));
        p.embeddings = vec![foreign, emb(&unit(512, 1))];
        assert_eq!(p.comparable_vectors().len(), 1);
        p.negative_examples = Some(vec![NegativeExample {
            id: FaceId::new(),
            feature_print_data: fem2_encode(&unit(512, 2)),
            thumbnail_data: None,
            source_description: None,
            added_at: 0.0,
            provenance: None,
            extra: Map::new(),
        }]);
        assert!(p.comparable_negative_vectors().is_empty(), "negatives need provenance");
    }
}

/// Round trips over a copy of real SwiftUI data (`APA_REAL_DATA_COPY`, see
/// `src/real_data_tests.rs`). Here because `encode_person` is private.
#[cfg(test)]
mod real_data_tests {
    use super::*;
    use crate::real_data_tests::{Report, copy_root, copy_tree, json_diff, snapshot, snapshot_diff};
    use crate::test_support::TempDir;

    #[test]
    #[ignore]
    fn real_data_known_people() {
        let Some(root) = copy_root() else { return };
        let mut report = Report::new("KnownPeople/people/*.json");
        let mut rename = Report::new("KnownPeople rename a person");
        for lib in ["app-support", "icloud"] {
            let dir = root.join(lib).join("KnownPeople");
            let people = dir.join("people");
            let Ok(rd) = std::fs::read_dir(&people) else { continue };
            let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            files.sort();
            let tombstones = files.iter().filter(|p| person_id_from_file(p, "deleted").is_some()).count();
            for path in files.iter().filter(|p| person_id_from_file(p, "json").is_some()) {
                let name = format!("{lib}/people/<id>.json");
                let bytes = std::fs::read(path).unwrap();
                match serde_json::from_slice::<KnownPerson>(&bytes) {
                    Ok(p) => {
                        report.record(&name, &bytes, &encode_person(&p));
                    }
                    Err(e) => report.decode_failed.push(format!("{name}: {e}")),
                }
            }

            // Load and save a copy without edits: nothing may change.
            let tmp = TempDir::new("rd_people");
            copy_tree(&dir, tmp.path());
            let before = snapshot(tmp.path());
            let mut db = KnownPeopleDatabase::load_from(tmp.path());
            report.notes.push(format!(
                "{lib}: {} person files, {tombstones} tombstones, {} people loaded, read-only: {}",
                files.len() - tombstones,
                db.people.len(),
                db.read_only_reason.is_some()
            ));
            db.save().unwrap();
            let (created, changed, removed) = snapshot_diff(&before, &snapshot(tmp.path()));
            if !(created.is_empty() && changed.is_empty() && removed.is_empty()) {
                report.problems.push(format!(
                    "{lib}: save without edits created {created:?}, changed {changed:?}, removed {removed:?}"
                ));
            }

            // Rename one person: only that file changes, and only its name and modification date.
            let Some(first) = db.people.first().map(|p| p.id) else { continue };
            if db.read_only_reason.is_some() {
                continue;
            }
            let path = tmp.path().join("people").join(format!("{first}.json"));
            let original: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let new_name = format!("{} renamed", db.person(first).unwrap().name);
            assert!(db.rename_person(first, &new_name));
            db.save().unwrap();
            let (created, changed, removed) = snapshot_diff(&before, &snapshot(tmp.path()));
            rename.checked += 1;
            if !created.is_empty() || !removed.is_empty() || changed.len() != 1 {
                rename.problems.push(format!(
                    "{lib}: a rename created {created:?}, changed {changed:?}, removed {removed:?}"
                ));
            }
            let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let diff = json_diff(&original, &after);
            let other: Vec<String> = diff
                .all()
                .filter(|d| !d.contains("$.name") && !d.contains("updatedAt"))
                .collect();
            if other.is_empty() {
                rename.semantic_identical += 1;
            } else {
                rename.problems.push(format!("{lib}: a rename also changed {other:?}"));
            }
            rename.notes.push(format!("{lib}: rename changed {:?}", diff.all().collect::<Vec<_>>()));
        }
        report.finish();
        rename.finish();
    }
}
