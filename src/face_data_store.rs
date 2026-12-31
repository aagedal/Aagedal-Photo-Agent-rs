//! `<folder>/.face_data/face_data.json` in SwiftUI's `FolderFaceData` schema.
//!
//! Mirrors `Models/FaceData.swift` and `Services/FaceDataStorageService.swift`:
//! - keys sorted, UUIDs as uppercase strings, `Date`s as reference-date `Double`s;
//! - `faceRect` / `jerseyNumberBox` as CGRect arrays `[[x, y], [w, h]]` in Vision's normalized,
//!   bottom-left-origin space (the in-memory `FaceBox` is top-left);
//! - `featurePrintData` as base64 FEM2 blobs;
//! - every field this app does not model (sports/jersey data, `numberDetections`, lens states,
//!   Person Shown bookkeeping, anything newer) is kept verbatim and written back.
//!
//! The legacy Rust `.face_data/faces.json` (u64 ids) is read once when `face_data.json` is
//! absent and converted.

use crate::face_id::{FaceId, GroupId};
use crate::face_scan_signature::FileSignature;
use crate::faces::{FaceBox, FaceCluster, FaceDatabase, FaceDetection};
use crate::swift_codec::{self, base64_decode, base64_encode, fem2_decode, fem2_encode, swift_double};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

pub const FACE_DATA_DIR: &str = ".face_data";
pub const DATA_FILE_NAME: &str = "face_data.json";
pub const LEGACY_RUST_FILE_NAME: &str = "faces.json";
pub const THUMBNAILS_DIR: &str = "thumbnails";

/// `FaceEmbeddingProvenance.current` in SwiftUI. Written on embeddings this app produces with
/// the same AuraFace-v1 (glintr100) model, eye-aligned 112 px RGB preprocessing and FEM2
/// float32 encoding, so both apps compare them in one embedding space.
pub fn current_provenance() -> Value {
    serde_json::json!({
        "componentID": "auraface-r100-coreml",
        "dimension": 512,
        "embeddingSpaceVersion": 3,
        "l2Normalized": true,
        "modelID": "AuraFace-v1/glintr100",
        "preprocessingRevision": "photo-agent-eyes112-rgb-v3",
        "vectorEncoding": "fem2-float32-le",
    })
}

/// SwiftUI's `FaceRecognitionDefaults.embeddingVersion`.
pub const SWIFT_EMBEDDING_VERSION: u32 = 3;

// ── Disk schema ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskFolder {
    #[serde(rename = "folderURL", default)]
    folder_url: String,
    #[serde(default)]
    faces: Vec<DiskFace>,
    #[serde(default)]
    groups: Vec<DiskGroup>,
    #[serde(rename = "lastScanDate", default, serialize_with = "swift_double::serialize")]
    last_scan_date: f64,
    #[serde(rename = "scanComplete", default)]
    scan_complete: bool,
    #[serde(rename = "scannedFiles", default)]
    scanned_files: Map<String, Value>,
    #[serde(rename = "embeddingVersion", default, skip_serializing_if = "Option::is_none")]
    embedding_version: Option<i64>,
    #[serde(rename = "numberDetections", default, skip_serializing_if = "Option::is_none")]
    number_detections: Option<Vec<Value>>,
    #[serde(rename = "activeLens", default, skip_serializing_if = "Option::is_none")]
    active_lens: Option<String>,
    #[serde(rename = "lensStates", default, skip_serializing_if = "Option::is_none")]
    lens_states: Option<Value>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskFace {
    id: FaceId,
    #[serde(rename = "imageURL", default)]
    image_url: String,
    #[serde(rename = "faceRect", default, serialize_with = "swift_double::serialize_rect")]
    face_rect: Option<[[f64; 2]; 2]>,
    #[serde(rename = "featurePrintData", default)]
    feature_print_data: String,
    #[serde(rename = "embeddingProvenance", default, skip_serializing_if = "Option::is_none")]
    embedding_provenance: Option<Value>,
    #[serde(rename = "groupID", default, skip_serializing_if = "Option::is_none")]
    group_id: Option<FaceId>,
    #[serde(rename = "confirmedGroupID", default, skip_serializing_if = "Option::is_none")]
    confirmed_group_id: Option<FaceId>,
    #[serde(rename = "rejectedGroupIDs", default, skip_serializing_if = "Option::is_none")]
    rejected_group_ids: Option<Vec<FaceId>>,
    #[serde(rename = "detectedAt", default, serialize_with = "swift_double::serialize")]
    detected_at: f64,
    #[serde(rename = "qualityScore", default, skip_serializing_if = "Option::is_none", serialize_with = "swift_double::serialize_f32_opt")]
    quality_score: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "swift_double::serialize_f32_opt")]
    confidence: Option<f32>,
    #[serde(rename = "faceSize", default, skip_serializing_if = "Option::is_none")]
    face_size: Option<i64>,
    #[serde(rename = "blurScore", default, skip_serializing_if = "Option::is_none", serialize_with = "swift_double::serialize_f32_opt")]
    blur_score: Option<f32>,
    #[serde(rename = "captureQuality", default, skip_serializing_if = "Option::is_none", serialize_with = "swift_double::serialize_f32_opt")]
    capture_quality: Option<f32>,
    #[serde(rename = "embeddingMode", default, skip_serializing_if = "Option::is_none")]
    embedding_mode: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskGroup {
    id: GroupId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(rename = "representativeFaceID", default, skip_serializing_if = "Option::is_none")]
    representative_face_id: Option<FaceId>,
    #[serde(rename = "faceIDs", default)]
    face_ids: Vec<FaceId>,
    #[serde(rename = "userCreated", default, skip_serializing_if = "Option::is_none")]
    user_created: Option<bool>,
    #[serde(rename = "knownPersonID", default, skip_serializing_if = "Option::is_none")]
    known_person_id: Option<FaceId>,
    #[serde(rename = "excludedFromPersonShown", default, skip_serializing_if = "Option::is_none")]
    excluded_from_person_shown: Option<bool>,
    #[serde(rename = "autoNamedFromKnownPeople", default, skip_serializing_if = "Option::is_none")]
    auto_named_from_known_people: Option<bool>,
    #[serde(rename = "rejectedKnownPersonIDs", default, skip_serializing_if = "Option::is_none")]
    rejected_known_person_ids: Option<Vec<FaceId>>,
    #[serde(rename = "notSamePersonAsGroupIDs", default, skip_serializing_if = "Option::is_none")]
    not_same_person_as_group_ids: Option<Vec<FaceId>>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

// ── Preserved SwiftUI state on the in-memory model ──────────────────────────────────────────

/// Folder-level `FolderFaceData` fields this app does not model, kept for round-tripping.
#[derive(Debug, Clone, Default)]
pub struct SwiftFolderFields {
    pub folder_url: Option<String>,
    pub last_scan_date: f64,
    pub scan_complete: bool,
    /// `scannedFiles` keyed by plain path, raw signature objects.
    pub scanned_files: BTreeMap<String, Value>,
    /// Sports/jersey detections (`Models/NumberDetection.swift`), verbatim.
    pub number_detections: Option<Vec<Value>>,
    pub active_lens: Option<String>,
    pub lens_states: Option<Value>,
    pub extra: Map<String, Value>,
    /// Signatures captured by this app's scans since load, keyed by filename.
    pub fresh_signatures: HashMap<String, FileSignature>,
}

/// Per-face `DetectedFace` fields this app does not model, kept for round-tripping.
#[derive(Debug, Clone, Default)]
pub struct SwiftFaceFields {
    /// Original `imageURL` spelling, reused while the photo name is unchanged.
    pub image_url: Option<String>,
    pub detected_at: Option<f64>,
    pub face_size: Option<i64>,
    pub blur_score: Option<f32>,
    pub quality_missing: bool,
    pub confidence_missing: bool,
    pub embedding_provenance: Option<Value>,
    pub embedding_mode: Option<String>,
    /// A `featurePrintData` blob that is not FEM2 (legacy Vision feature print), verbatim.
    pub raw_feature_print: Option<Vec<u8>>,
    /// The `faceRect` exactly as read (f64). Written back unchanged while the in-memory `f32`
    /// box still matches it, so loading and saving never rounds SwiftUI's coordinates.
    pub face_rect: Option<[[f64; 2]; 2]>,
    pub extra: Map<String, Value>,
}

/// The rect to write for a face: the one read from disk while the box is unedited, else the
/// box converted back to Vision's bottom-left space.
pub fn stored_face_rect(bbox: FaceBox, original: Option<[[f64; 2]; 2]>) -> [[f64; 2]; 2] {
    match original {
        Some(r) if rect_to_face_box(r) == bbox => r,
        _ => face_box_to_rect(bbox),
    }
}

// ── Paths ───────────────────────────────────────────────────────────────────────────────────

pub fn face_data_dir(folder: &Path) -> PathBuf {
    folder.join(FACE_DATA_DIR)
}

pub fn data_file_path(folder: &Path) -> PathBuf {
    face_data_dir(folder).join(DATA_FILE_NAME)
}

pub fn legacy_rust_file_path(folder: &Path) -> PathBuf {
    face_data_dir(folder).join(LEGACY_RUST_FILE_NAME)
}

/// Files in `.face_data` that a face-data reset keeps (SwiftUI
/// `FaceDataWriteCapability.keptOnReset`): the match setup and the mission context.
pub const KEPT_ON_RESET: [&str; 2] = ["match_roster.json", "mission_context.json"];

/// Delete a folder's face data the way SwiftUI's `deleteFaceData` does: everything in
/// `.face_data` except [`KEPT_ON_RESET`], and the directory itself only when none of those
/// remain. Takes the folder's face-data reservation so no save races the removal.
pub fn delete_face_data(folder: &Path) -> std::io::Result<()> {
    let dir = face_data_dir(folder);
    if !dir.exists() {
        return Ok(());
    }
    let _reservation = FaceDataReservation::acquire(folder, SAVE_RESERVATION_WAIT)?;
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if KEPT_ON_RESET.iter().any(|k| name == std::ffi::OsStr::new(k)) {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    let kept = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .any(|e| KEPT_ON_RESET.iter().any(|k| e.file_name() == std::ffi::OsStr::new(k)));
    if !kept {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

pub fn thumbnail_path(folder: &Path, face_id: FaceId) -> PathBuf {
    face_data_dir(folder)
        .join(THUMBNAILS_DIR)
        .join(format!("{face_id}.jpg"))
}

// ── Geometry ────────────────────────────────────────────────────────────────────────────────

/// Vision bottom-left normalized rect → top-left `FaceBox`.
pub fn rect_to_face_box(r: [[f64; 2]; 2]) -> FaceBox {
    let (x, y, w, h) = (r[0][0] as f32, r[0][1] as f32, r[1][0] as f32, r[1][1] as f32);
    FaceBox {
        x,
        y: 1.0 - y - h,
        w,
        h,
    }
}

/// Top-left `FaceBox` → Vision bottom-left normalized rect.
pub fn face_box_to_rect(b: FaceBox) -> [[f64; 2]; 2] {
    [
        [b.x as f64, (1.0 - b.y - b.h) as f64],
        [b.w as f64, b.h as f64],
    ]
}

// ── Unicode-insensitive filename matching ───────────────────────────────────────────────────

pub fn nfc(s: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfc()
        .normalize(s)
        .into_owned()
}

/// Map NFC(filename) → on-disk filename for the folder's direct children.
fn folder_name_index(folder: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(folder) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            map.entry(nfc(&name)).or_insert(name);
        }
    }
    map
}

// ── Reservation ─────────────────────────────────────────────────────────────────────────────

/// SwiftUI's message when `face_data.json` changed since this app last read or wrote it
/// (`persistWithFolderReservation(expectedSnapshot:)`).
pub const CHANGED_ON_DISK_MESSAGE: &str =
    "Face data changed on disk. Reload the folder and reapply the edit.";

/// True for the "changed on disk" refusal from [`save`].
pub fn is_changed_on_disk(error: &std::io::Error) -> bool {
    let message = error.to_string();
    message == CHANGED_ON_DISK_MESSAGE || message == crate::l10n::tr(CHANGED_ON_DISK_MESSAGE)
}

/// How long a face-data write waits for SwiftUI or its helper to release the folder.
pub const SAVE_RESERVATION_WAIT: Duration = Duration::from_secs(1);
/// How long a folder load waits before reading without the reservation (and without
/// recovery or migration side effects).
pub const LOAD_RESERVATION_WAIT: Duration = Duration::from_millis(250);

/// The exclusive right to read-modify-write one folder's face data.
///
/// Holds SwiftUI's `MCPProcessReservation.acquireFolder` lease (a `folder:` flock shared with
/// SwiftUI and its MCP helper) plus an in-process claim. flock conflicts are per open file, so
/// two Rust threads taking the flock would report Busy to each other; the claim makes them
/// queue instead. Released on drop.
pub struct FaceDataReservation {
    key: PathBuf,
    folder: PathBuf,
    lease: Option<crate::reservation_lock::ReservationLease>,
}

fn claimed_folders() -> &'static (Mutex<HashSet<PathBuf>>, Condvar) {
    static CLAIMS: OnceLock<(Mutex<HashSet<PathBuf>>, Condvar)> = OnceLock::new();
    CLAIMS.get_or_init(|| (Mutex::new(HashSet::new()), Condvar::new()))
}

impl FaceDataReservation {
    /// Waits for other Rust threads using this folder, then for SwiftUI (up to `wait`).
    /// Fails with SwiftUI's Busy / Unavailable message.
    pub fn acquire(folder: &Path, wait: Duration) -> std::io::Result<Self> {
        let key = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        let (lock, cvar) = claimed_folders();
        {
            let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
            while held.contains(&key) {
                held = cvar.wait(held).unwrap_or_else(|e| e.into_inner());
            }
            held.insert(key.clone());
        }
        let mut reservation = Self {
            key,
            folder: folder.to_path_buf(),
            lease: None,
        };
        // Dropping `reservation` on error releases the in-process claim.
        let lease = crate::reservation_lock::acquire_folder_waiting(folder, wait)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        reservation.lease = Some(lease);
        Ok(reservation)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Drop for FaceDataReservation {
    fn drop(&mut self) {
        // Release the flock before letting the next Rust thread take it.
        drop(self.lease.take());
        let (lock, cvar) = claimed_folders();
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
        cvar.notify_all();
    }
}

/// What a database last saw of its `face_data.json`: SwiftUI's durable baseline snapshot.
/// A save is refused when the file no longer matches, so edits never replace changes another
/// app (or a Rust background task) wrote in between.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DiskBaseline {
    /// Not tied to a file (fresh databases, tests): saves don't check.
    #[default]
    Unknown,
    /// The file did not exist.
    Absent,
    /// SHA-256 of the file bytes; length and modification time are a fast path.
    Contents {
        sha256: [u8; 32],
        len: u64,
        modified: Option<SystemTime>,
    },
}

impl DiskBaseline {
    fn of_bytes(bytes: &[u8], meta: Option<&std::fs::Metadata>) -> Self {
        use sha2::{Digest, Sha256};
        DiskBaseline::Contents {
            sha256: Sha256::digest(bytes).into(),
            len: bytes.len() as u64,
            modified: meta.and_then(|m| m.modified().ok()),
        }
    }

    /// True when `folder`'s `face_data.json` is still what this baseline recorded.
    pub fn matches_disk(&self, folder: &Path) -> std::io::Result<bool> {
        let path = data_file_path(folder);
        let meta = match std::fs::metadata(&path) {
            Ok(m) => Some(m),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(match (self, meta) {
            (DiskBaseline::Unknown, _) => true,
            (DiskBaseline::Absent, None) => true,
            (DiskBaseline::Absent, Some(_)) | (DiskBaseline::Contents { .. }, None) => false,
            (DiskBaseline::Contents { sha256, len, modified }, Some(meta)) => {
                if meta.len() != *len {
                    false
                } else if modified.is_some() && meta.modified().ok() == *modified {
                    true
                } else {
                    let bytes = std::fs::read(&path)?;
                    matches!(DiskBaseline::of_bytes(&bytes, None), DiskBaseline::Contents { sha256: s, .. } if s == *sha256)
                }
            }
        })
    }
}

// ── Load ────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub enum LoadOutcome {
    /// No face data for this folder.
    Missing,
    Loaded(FaceDatabase),
    /// Converted from the legacy Rust `faces.json`; the caller should save it once.
    MigratedFromLegacy(FaceDatabase),
    /// `face_data.json` could not be decoded. It was moved aside to the given path, or left
    /// in place (`None`) when the move failed or the load had no reservation.
    Corrupt(Option<PathBuf>),
}

/// Load a folder's face data while holding its reservation (SwiftUI loads under
/// `acquireFolder` too). A corrupt file is moved aside to `face_data.json.corrupt.<time>`.
pub fn load(reservation: &FaceDataReservation) -> LoadOutcome {
    load_impl(reservation.folder(), true)
}

/// Load without the reservation (another process holds it): no recovery side effects, and a
/// legacy migration is only saved later, by a reserved save.
pub fn load_unreserved(folder: &Path) -> LoadOutcome {
    load_impl(folder, false)
}

fn load_impl(folder: &Path, may_move_corrupt: bool) -> LoadOutcome {
    let path = data_file_path(folder);
    match std::fs::read(&path) {
        Ok(bytes) => match decode(&bytes, folder) {
            Some(mut db) => {
                db.disk_baseline =
                    DiskBaseline::of_bytes(&bytes, std::fs::metadata(&path).ok().as_ref());
                LoadOutcome::Loaded(db)
            }
            None if may_move_corrupt => LoadOutcome::Corrupt(move_corrupt_aside(&path)),
            None => LoadOutcome::Corrupt(None),
        },
        Err(_) => {
            let legacy = legacy_rust_file_path(folder);
            match std::fs::read(&legacy)
                .ok()
                .and_then(|b| decode_legacy_rust(&b))
            {
                Some(mut db) => {
                    db.disk_baseline = DiskBaseline::Absent;
                    LoadOutcome::MigratedFromLegacy(db)
                }
                None => LoadOutcome::Missing,
            }
        }
    }
}

fn move_corrupt_aside(path: &Path) -> Option<PathBuf> {
    let stamp = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%SZ");
    let backup = path.with_file_name(format!("{DATA_FILE_NAME}.corrupt.{stamp}"));
    std::fs::rename(path, &backup).ok().map(|_| backup)
}

/// Decode SwiftUI `face_data.json` bytes for `folder`.
pub fn decode(bytes: &[u8], folder: &Path) -> Option<FaceDatabase> {
    let disk: DiskFolder = serde_json::from_slice(bytes).ok()?;
    Some(from_disk(disk, folder))
}

fn from_disk(disk: DiskFolder, folder: &Path) -> FaceDatabase {
    let names = folder_name_index(folder);
    let resolve_name = |url: &str| -> String {
        let decoded = swift_codec::file_url_file_name(url).unwrap_or_else(|| url.to_string());
        names.get(&nfc(&decoded)).cloned().unwrap_or(decoded)
    };

    let mut db = FaceDatabase::new();
    db.embedding_version = disk.embedding_version.unwrap_or(0).max(0) as u32;

    // Faces (first occurrence of an id wins, like `removeDuplicateIdentities`).
    let mut seen = HashSet::new();
    let mut group_of: HashMap<FaceId, Option<GroupId>> = HashMap::new();
    for f in disk.faces {
        if !seen.insert(f.id) {
            continue;
        }
        let raw = base64_decode(&f.feature_print_data).unwrap_or_default();
        let (embedding, raw_feature_print) = match fem2_decode(&raw) {
            Some(v) => (v, None),
            None if raw.is_empty() => (Vec::new(), None),
            None => (Vec::new(), Some(raw)),
        };
        let bbox = f.face_rect.map(rect_to_face_box).unwrap_or(FaceBox {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        });
        group_of.insert(f.id, f.group_id);
        db.detections.push(FaceDetection {
            id: f.id,
            photo_name: resolve_name(&f.image_url),
            bbox,
            confidence: f.confidence.unwrap_or(0.0),
            quality_score: f.quality_score.unwrap_or(0.0),
            landmarks: None,
            embedding,
            cluster_id: f.group_id.unwrap_or_default(),
            confirmed_cluster_id: f.confirmed_group_id,
            rejected_cluster_ids: f.rejected_group_ids.unwrap_or_default(),
            capture_quality: f.capture_quality,
            swift: SwiftFaceFields {
                image_url: Some(f.image_url),
                detected_at: Some(f.detected_at),
                face_size: f.face_size,
                blur_score: f.blur_score,
                quality_missing: f.quality_score.is_none(),
                confidence_missing: f.confidence.is_none(),
                embedding_provenance: f.embedding_provenance,
                embedding_mode: f.embedding_mode,
                raw_feature_print,
                face_rect: f.face_rect,
                extra: f.extra,
            },
        });
    }

    // Groups: dedupe ids, keep only existing faces, one group per face.
    let face_ids: HashSet<FaceId> = db.detections.iter().map(|d| d.id).collect();
    let mut seen_groups = HashSet::new();
    let mut owner: HashMap<FaceId, GroupId> = HashMap::new();
    for g in disk.groups {
        if !seen_groups.insert(g.id) {
            continue;
        }
        let mut members = Vec::with_capacity(g.face_ids.len());
        for fid in g.face_ids {
            if face_ids.contains(&fid) && !owner.contains_key(&fid) {
                owner.insert(fid, g.id);
                members.push(fid);
            }
        }
        let mut cluster = FaceCluster::new(g.id, g.name, members);
        cluster.representative_face_id = g.representative_face_id;
        cluster.user_created = g.user_created.unwrap_or(false);
        cluster.known_person_id = g.known_person_id;
        cluster.ignored = g.excluded_from_person_shown.unwrap_or(false);
        cluster.auto_named_from_known_people = g.auto_named_from_known_people.unwrap_or(false);
        cluster.rejected_known_person_ids = g.rejected_known_person_ids.unwrap_or_default();
        cluster.not_same_person_as_cluster_ids = g.not_same_person_as_group_ids.unwrap_or_default();
        cluster.extra = g.extra;
        db.clusters.push(cluster);
    }
    // A face whose group is missing (hand-edited or older data) gets its own singleton group so
    // it stays visible in the Unmatched pool.
    for det in &mut db.detections {
        match owner.get(&det.id) {
            Some(gid) => det.cluster_id = *gid,
            None => {
                let gid = FaceId::new();
                det.cluster_id = gid;
                db.clusters.push(FaceCluster::new(gid, None, vec![det.id]));
            }
        }
    }
    db.clusters.retain(|c| !c.face_ids.is_empty());
    for c in &mut db.clusters {
        if c.representative_face_id.is_some_and(|r| !c.face_ids.contains(&r)) {
            c.representative_face_id = c.face_ids.first().copied();
        }
    }
    let _ = group_of;

    for path in disk.scanned_files.keys() {
        if let Some(name) = Path::new(path).file_name() {
            let name = name.to_string_lossy();
            db.scanned_photos
                .insert(names.get(&nfc(&name)).cloned().unwrap_or(name.into_owned()));
        }
    }
    db.swift = SwiftFolderFields {
        folder_url: Some(disk.folder_url).filter(|s| !s.is_empty()),
        last_scan_date: disk.last_scan_date,
        scan_complete: disk.scan_complete,
        scanned_files: disk.scanned_files.into_iter().collect(),
        number_detections: disk.number_detections,
        active_lens: disk.active_lens,
        lens_states: disk.lens_states,
        extra: disk.extra,
        fresh_signatures: HashMap::new(),
    };
    db
}

// ── Save ────────────────────────────────────────────────────────────────────────────────────

/// Encode `db` for `folder` as SwiftUI `face_data.json` bytes (sorted keys, pretty-printed).
pub fn encode(db: &FaceDatabase, folder: &Path) -> serde_json::Result<Vec<u8>> {
    let disk = to_disk(db, folder);
    swift_codec::to_sorted_pretty_json(serde_json::to_value(&disk)?)
}

fn image_url_for(folder: &Path, photo_name: &str) -> String {
    swift_codec::file_url_string(&folder.join(photo_name), false)
}

fn to_disk(db: &FaceDatabase, folder: &Path) -> DiskFolder {
    let faces = db
        .detections
        .iter()
        .map(|d| {
            let image_url = d
                .swift
                .image_url
                .clone()
                .filter(|u| {
                    swift_codec::file_url_file_name(u)
                        .is_some_and(|n| nfc(&n) == nfc(&d.photo_name))
                })
                .unwrap_or_else(|| image_url_for(folder, &d.photo_name));
            let feature_print = match &d.swift.raw_feature_print {
                Some(raw) if d.embedding.is_empty() => base64_encode(raw),
                _ if d.embedding.is_empty() => String::new(),
                _ => base64_encode(&fem2_encode(&d.embedding)),
            };
            // Never invent a provenance: SwiftUI keeps faces written before provenance existed
            // as unknown, and fresh scans here set `current_provenance()` themselves.
            let provenance = d.swift.embedding_provenance.clone();
            DiskFace {
                id: d.id,
                image_url,
                face_rect: Some(stored_face_rect(d.bbox, d.swift.face_rect)),
                feature_print_data: feature_print,
                embedding_provenance: provenance,
                group_id: Some(d.cluster_id),
                confirmed_group_id: d.confirmed_cluster_id,
                rejected_group_ids: (!d.rejected_cluster_ids.is_empty())
                    .then(|| d.rejected_cluster_ids.clone()),
                detected_at: d.swift.detected_at.unwrap_or_else(swift_codec::apple_now),
                quality_score: (!d.swift.quality_missing).then_some(d.quality_score),
                confidence: (!d.swift.confidence_missing).then_some(d.confidence),
                face_size: d.swift.face_size,
                blur_score: d.swift.blur_score,
                capture_quality: d.capture_quality,
                embedding_mode: d
                    .swift
                    .embedding_mode
                    .clone()
                    .or_else(|| (!d.embedding.is_empty()).then(|| "vision".to_string())),
                extra: d.swift.extra.clone(),
            }
        })
        .collect();

    let groups = db
        .clusters
        .iter()
        .filter(|c| !c.face_ids.is_empty())
        .map(|c| DiskGroup {
            id: c.id,
            name: c.name.clone(),
            representative_face_id: c
                .representative_face_id
                .filter(|r| c.face_ids.contains(r))
                .or_else(|| db.representative_detection(c.id).map(|d| d.id))
                .or_else(|| c.face_ids.first().copied()),
            face_ids: c.face_ids.clone(),
            user_created: c.user_created.then_some(true),
            known_person_id: c.known_person_id,
            excluded_from_person_shown: c.ignored.then_some(true),
            auto_named_from_known_people: c.auto_named_from_known_people.then_some(true),
            rejected_known_person_ids: (!c.rejected_known_person_ids.is_empty())
                .then(|| c.rejected_known_person_ids.clone()),
            not_same_person_as_group_ids: (!c.not_same_person_as_cluster_ids.is_empty())
                .then(|| c.not_same_person_as_cluster_ids.clone()),
            extra: c.extra.clone(),
        })
        .collect();

    // scannedFiles: keep stored signatures for photos still marked scanned, add fresh ones.
    let mut scanned_files = Map::new();
    let mut covered: HashSet<String> = HashSet::new();
    for (path, sig) in &db.swift.scanned_files {
        let Some(name) = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned())
        else {
            continue;
        };
        let key = nfc(&name);
        let still_scanned = db.scanned_photos.iter().any(|p| nfc(p) == key);
        if !still_scanned {
            continue;
        }
        if let Some(fresh) = db
            .swift
            .fresh_signatures
            .iter()
            .find(|(n, _)| nfc(n) == key)
            .map(|(_, s)| s)
        {
            scanned_files.insert(path.clone(), fresh.to_json());
        } else {
            scanned_files.insert(path.clone(), sig.clone());
        }
        covered.insert(key);
    }
    let mut extra_names: Vec<&String> = db
        .scanned_photos
        .iter()
        .filter(|n| !covered.contains(&nfc(n)))
        .collect();
    extra_names.sort();
    for name in extra_names {
        let path = folder.join(name);
        let sig = db
            .swift
            .fresh_signatures
            .get(name)
            .cloned()
            .or_else(|| crate::face_scan_signature::read_file_facts(&path));
        if let Some(sig) = sig {
            scanned_files.insert(path.to_string_lossy().into_owned(), sig.to_json());
        }
    }

    let embedding_version = if db.embedding_version > 0 {
        Some(db.embedding_version as i64)
    } else if db.detections.iter().any(|d| d.embedding.len() == 512) {
        Some(SWIFT_EMBEDDING_VERSION as i64)
    } else {
        None
    };

    DiskFolder {
        folder_url: db
            .swift
            .folder_url
            .clone()
            .unwrap_or_else(|| swift_codec::file_url_string(folder, true)),
        faces,
        groups,
        last_scan_date: if db.swift.last_scan_date != 0.0 {
            db.swift.last_scan_date
        } else {
            swift_codec::apple_now()
        },
        scan_complete: db.swift.scan_complete,
        scanned_files,
        embedding_version,
        number_detections: db.swift.number_detections.clone(),
        active_lens: db.swift.active_lens.clone(),
        lens_states: db.swift.lens_states.clone(),
        extra: db.swift.extra.clone(),
    }
}

/// Persist `db` atomically to `<folder>/.face_data/face_data.json` and apply its pending
/// thumbnail writes and deletions, under the folder's reservation. Refuses with
/// [`CHANGED_ON_DISK_MESSAGE`] when the file no longer matches `db.disk_baseline`. Returns the
/// baseline of the written file; the caller records it and clears the pending thumbnails.
pub fn save(db: &FaceDatabase, reservation: &FaceDataReservation) -> std::io::Result<DiskBaseline> {
    let folder = reservation.folder();
    if !db.disk_baseline.matches_disk(folder)? {
        return Err(std::io::Error::other(crate::l10n::tr(CHANGED_ON_DISK_MESSAGE)));
    }
    let dir = face_data_dir(folder);
    std::fs::create_dir_all(&dir)?;
    let bytes = encode(db, folder).map_err(std::io::Error::other)?;
    let path = dir.join(DATA_FILE_NAME);
    crate::metadata::jpeg::atomic_write(&path, &bytes).map_err(std::io::Error::other)?;
    let baseline = DiskBaseline::of_bytes(&bytes, std::fs::metadata(&path).ok().as_ref());
    for id in &db.pending_thumbnail_deletions {
        let _ = std::fs::remove_file(thumbnail_path(folder, *id));
    }
    for (id, jpeg) in &db.pending_thumbnails {
        let path = thumbnail_path(folder, *id);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = crate::metadata::jpeg::atomic_write(&path, jpeg);
    }
    Ok(baseline)
}

pub fn thumbnail_jpeg(img: &image::DynamicImage, bbox: FaceBox, size: u32) -> Option<Vec<u8>> {
    use image::GenericImageView;
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 || bbox.w <= 0.0 || bbox.h <= 0.0 {
        return None;
    }
    // expandBoundingBox(by: 0.15)
    let ex = bbox.w * 0.15;
    let ey = bbox.h * 0.15;
    let x0 = (bbox.x - ex / 2.0).max(0.0);
    let y0 = (bbox.y - ey / 2.0).max(0.0);
    let x1 = (bbox.x + bbox.w + ex / 2.0).min(1.0);
    let y1 = (bbox.y + bbox.h + ey / 2.0).min(1.0);
    let px = (x0 * iw as f32).floor() as u32;
    let py = (y0 * ih as f32).floor() as u32;
    let pw = (((x1 - x0) * iw as f32).round() as u32).clamp(1, iw - px.min(iw - 1));
    let ph = (((y1 - y0) * ih as f32).round() as u32).clamp(1, ih - py.min(ih - 1));
    let crop = img.crop_imm(px.min(iw - 1), py.min(ih - 1), pw, ph);
    let thumb = crop.resize_to_fill(size, size, image::imageops::FilterType::Triangle);
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
    enc.encode_image(&thumb.to_rgb8()).ok()?;
    Some(out)
}

pub fn load_thumbnail(folder: &Path, face_id: FaceId) -> Option<Vec<u8>> {
    std::fs::read(thumbnail_path(folder, face_id)).ok()
}

// ── Legacy Rust faces.json ──────────────────────────────────────────────────────────────────

#[derive(Deserialize, Default)]
#[serde(default)]
struct LegacyDb {
    embedding_version: u32,
    detections: Vec<LegacyDetection>,
    clusters: Vec<LegacyCluster>,
    scanned_photos: HashSet<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LegacyDetection {
    id: u64,
    photo_name: String,
    bbox: Option<FaceBox>,
    confidence: f32,
    quality_score: f32,
    embedding: Vec<f32>,
    cluster_id: u64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LegacyCluster {
    id: u64,
    name: Option<String>,
    face_ids: Vec<u64>,
    ignored: bool,
    representative_face_id: Option<u64>,
}

fn decode_legacy_rust(bytes: &[u8]) -> Option<FaceDatabase> {
    let legacy: LegacyDb = serde_json::from_slice(bytes).ok()?;
    let mut db = FaceDatabase::new();
    db.embedding_version = if legacy.embedding_version >= SWIFT_EMBEDDING_VERSION {
        SWIFT_EMBEDDING_VERSION
    } else {
        legacy.embedding_version
    };
    let mut face_map: HashMap<u64, FaceId> = HashMap::new();
    let mut group_map: HashMap<u64, GroupId> = HashMap::new();
    for c in &legacy.clusters {
        group_map.entry(c.id).or_insert_with(FaceId::new);
    }
    for d in legacy.detections {
        if face_map.contains_key(&d.id) {
            continue;
        }
        let fid = FaceId::new();
        face_map.insert(d.id, fid);
        let gid = *group_map.entry(d.cluster_id).or_insert_with(FaceId::new);
        let mut det = FaceDetection {
            id: fid,
            photo_name: d.photo_name,
            bbox: d.bbox.unwrap_or(FaceBox {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            }),
            confidence: d.confidence,
            quality_score: d.quality_score,
            embedding: d.embedding,
            cluster_id: gid,
            ..FaceDetection::default()
        };
        det.swift.embedding_provenance =
            (det.embedding.len() == 512).then(current_provenance);
        db.detections.push(det);
    }
    let mut seen = HashSet::new();
    for c in legacy.clusters {
        let Some(gid) = group_map.get(&c.id).copied() else {
            continue;
        };
        if !seen.insert(gid) {
            continue;
        }
        let members: Vec<FaceId> = c
            .face_ids
            .iter()
            .filter_map(|id| face_map.get(id).copied())
            .filter(|fid| db.detections.iter().any(|d| d.id == *fid && d.cluster_id == gid))
            .collect();
        let mut cluster = FaceCluster::new(gid, c.name, members);
        cluster.ignored = c.ignored;
        cluster.representative_face_id = c.representative_face_id.and_then(|r| face_map.get(&r).copied());
        db.clusters.push(cluster);
    }
    // Faces whose cluster record was missing.
    let grouped: HashSet<FaceId> = db.clusters.iter().flat_map(|c| c.face_ids.iter().copied()).collect();
    let orphans: Vec<(FaceId, GroupId)> = db
        .detections
        .iter()
        .filter(|d| !grouped.contains(&d.id))
        .map(|d| (d.id, d.cluster_id))
        .collect();
    for (fid, gid) in orphans {
        if let Some(c) = db.clusters.iter_mut().find(|c| c.id == gid) {
            c.face_ids.push(fid);
        } else {
            db.clusters.push(FaceCluster::new(gid, None, vec![fid]));
        }
    }
    db.clusters.retain(|c| !c.face_ids.is_empty());
    db.scanned_photos = legacy.scanned_photos;
    db.swift.scan_complete = true;
    Some(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "activeLens" : "sports",
      "embeddingVersion" : 3,
      "faces" : [
        {
          "blurScore" : 0.12,
          "captureQuality" : 0.41,
          "confidence" : 0.98,
          "detectedAt" : 820262200.5,
          "embeddingMode" : "vision",
          "embeddingProvenance" : {"componentID":"auraface-r100-coreml","dimension":512,"embeddingSpaceVersion":3,"l2Normalized":true,"modelID":"AuraFace-v1\/glintr100","preprocessingRevision":"photo-agent-eyes112-rgb-v3","vectorEncoding":"fem2-float32-le"},
          "faceRect" : [[0.25,0.5],[0.1,0.2]],
          "faceSize" : 180,
          "featurePrintData" : "FEATURE",
          "groupID" : "11111111-1111-1111-1111-111111111111",
          "id" : "AAAAAAAA-0000-0000-0000-000000000001",
          "imageURL" : "file:\/\/\/tmp\/fold\/Ha%CC%8Andball%201.jpg",
          "jerseyColorRGB" : {"b":0.1,"g":0.2,"r":0.3},
          "jerseyNumber" : 7,
          "numberConfidence" : 0.9,
          "qualityScore" : 0.77,
          "rejectedGroupIDs" : ["22222222-2222-2222-2222-222222222222"],
          "teamSide" : "home"
        }
      ],
      "folderURL" : "file:\/\/\/tmp\/fold\/",
      "futureTopLevel" : {"x":1},
      "groups" : [
        {
          "appliedPersonShownNames" : {"Ha\u030andball 1.jpg":"Kari"},
          "autoNamedFromKnownPeople" : true,
          "faceIDs" : ["AAAAAAAA-0000-0000-0000-000000000001"],
          "id" : "11111111-1111-1111-1111-111111111111",
          "knownPersonID" : "33333333-3333-3333-3333-333333333333",
          "manualNumber" : 7,
          "name" : "Kari",
          "representativeFaceID" : "AAAAAAAA-0000-0000-0000-000000000001"
        }
      ],
      "lastScanDate" : 820262300,
      "numberDetections" : [
        {"boundingBox":[[0.1,0.2],[0.05,0.08]],"claimState":"suggested","id":"44444444-4444-4444-4444-444444444444","imageURL":"file:\/\/\/tmp\/fold\/x.jpg","jerseyColorRGB":{"b":0.1,"g":0.2,"r":0.3},"number":12,"numberConfidence":0.8,"resolvedPlayerName":"Ola","teamSide":"away"}
      ],
      "scanComplete" : true,
      "scannedFiles" : {
        "\/tmp\/fold\/Ha\u030andball 1.jpg" : {"contentFingerprint":"jpeg-v2:abc","fileSize":1234,"modificationDate":820262164}
      }
    }"#;

    fn sample_json() -> String {
        let mut v = vec![0.0f32; 512];
        v[0] = 1.0;
        SAMPLE.replace("FEATURE", &base64_encode(&fem2_encode(&v)))
    }

    #[test]
    fn decodes_swift_schema_and_round_trips_unknown_fields() {
        let folder = Path::new("/nonexistent-face-folder");
        let db = decode(sample_json().as_bytes(), folder).expect("decode");
        assert_eq!(db.embedding_version, 3);
        assert_eq!(db.detections.len(), 1);
        let d = &db.detections[0];
        assert_eq!(d.photo_name, "Ha\u{30a}ndball 1.jpg");
        assert_eq!(d.embedding.len(), 512);
        assert!((d.bbox.y - (1.0 - 0.5 - 0.2)).abs() < 1e-6);
        assert_eq!(d.rejected_cluster_ids.len(), 1);
        assert_eq!(d.capture_quality, Some(0.41));
        let c = &db.clusters[0];
        assert_eq!(c.name.as_deref(), Some("Kari"));
        assert!(c.auto_named_from_known_people);
        assert!(c.known_person_id.is_some());
        assert!(db.scanned_photos.contains("Ha\u{30a}ndball 1.jpg"));

        let out = encode(&db, folder).unwrap();
        let back: Value = serde_json::from_slice(&out).unwrap();
        let orig: Value = serde_json::from_str(&sample_json()).unwrap();
        // Everything we don't model survives byte-for-byte as JSON values.
        for key in ["numberDetections", "futureTopLevel", "activeLens", "scannedFiles", "folderURL", "embeddingVersion", "lastScanDate"] {
            assert_eq!(back[key], orig[key], "{key}");
        }
        let (bf, of) = (&back["faces"][0], &orig["faces"][0]);
        for key in ["jerseyNumber", "jerseyColorRGB", "teamSide", "numberConfidence", "imageURL", "embeddingProvenance", "featurePrintData", "id", "groupID", "rejectedGroupIDs", "detectedAt", "faceSize", "embeddingMode"] {
            assert_eq!(bf[key], of[key], "face.{key}");
        }
        for (i, row) in [[0.25, 0.5], [0.1, 0.2]].iter().enumerate() {
            for (j, want) in row.iter().enumerate() {
                assert!((bf["faceRect"][i][j].as_f64().unwrap() - want).abs() < 1e-6);
            }
        }
        let (bg, og) = (&back["groups"][0], &orig["groups"][0]);
        for key in ["appliedPersonShownNames", "manualNumber", "knownPersonID", "autoNamedFromKnownPeople", "faceIDs", "representativeFaceID", "name", "id"] {
            assert_eq!(bg[key], og[key], "group.{key}");
        }
        // Keys are written sorted.
        let text = String::from_utf8(out).unwrap();
        assert!(text.find("\"activeLens\"").unwrap() < text.find("\"faces\"").unwrap());
    }

    #[test]
    fn migrates_legacy_rust_faces_json() {
        let legacy = r#"{"version":1,"embedding_version":3,"next_id":10,
            "detections":[{"id":1,"photo_name":"a.jpg","bbox":{"x":0.1,"y":0.2,"w":0.3,"h":0.3},"confidence":0.9,"quality_score":0.8,"embedding":[1.0,0.0],"cluster_id":5},
                          {"id":2,"photo_name":"b.jpg","bbox":{"x":0.1,"y":0.2,"w":0.3,"h":0.3},"confidence":0.9,"quality_score":0.8,"embedding":[1.0,0.0],"cluster_id":5}],
            "clusters":[{"id":5,"name":"Ola","face_ids":[1,2],"ignored":false,"representative_face_id":2}],
            "scanned_photos":["a.jpg","b.jpg"],"failed_photos":[]}"#;
        let db = decode_legacy_rust(legacy.as_bytes()).unwrap();
        assert_eq!(db.detections.len(), 2);
        assert_eq!(db.clusters.len(), 1);
        let c = &db.clusters[0];
        assert_eq!(c.name.as_deref(), Some("Ola"));
        assert_eq!(c.face_ids.len(), 2);
        assert_eq!(c.representative_face_id, Some(db.detections[1].id));
        assert!(db.detections.iter().all(|d| d.cluster_id == c.id));
        assert_eq!(db.scanned_photos.len(), 2);
    }

    #[test]
    fn load_prefers_face_data_json_and_migrates_legacy_once() {
        let dir = std::env::temp_dir().join(format!("apa_face_store_{}", FaceId::new()));
        std::fs::create_dir_all(dir.join(FACE_DATA_DIR)).unwrap();
        std::fs::write(
            legacy_rust_file_path(&dir),
            r#"{"detections":[{"id":1,"photo_name":"a.jpg","embedding":[1.0],"cluster_id":2}],"clusters":[{"id":2,"face_ids":[1]}]}"#,
        )
        .unwrap();
        let reservation = FaceDataReservation::acquire(&dir, SAVE_RESERVATION_WAIT).unwrap();
        let db = match load(&reservation) {
            LoadOutcome::MigratedFromLegacy(db) => db,
            other => panic!("expected migration, got {other:?}"),
        };
        save(&db, &reservation).unwrap();
        match load(&reservation) {
            LoadOutcome::Loaded(again) => {
                assert_eq!(again.detections[0].id, db.detections[0].id);
                assert_eq!(again.clusters[0].id, db.clusters[0].id);
            }
            other => panic!("expected face_data.json, got {other:?}"),
        }
        // Corrupt data is moved aside, never silently overwritten.
        std::fs::write(data_file_path(&dir), b"{not json").unwrap();
        // Without the reservation nothing is moved.
        assert!(matches!(load_unreserved(&dir), LoadOutcome::Corrupt(None)));
        assert!(data_file_path(&dir).exists());
        match load(&reservation) {
            LoadOutcome::Corrupt(Some(p)) => assert!(p.exists()),
            other => panic!("expected corrupt, got {other:?}"),
        }
        drop(reservation);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unedited_face_rect_round_trips_without_f32_rounding() {
        let json = r#"{"folderURL":"file:///tmp/x/","faces":[{"id":"8292252F-1B5A-4C3E-9D7A-0123456789AB","imageURL":"file:///tmp/x/a.jpg","faceRect":[[0.123456789012345,0.6543210987654321],[0.0987654321098765,0.1111111111111111]],"featurePrintData":"","detectedAt":0}],"groups":[],"lastScanDate":0,"scanComplete":false,"scannedFiles":{}}"#;
        let folder = Path::new("/tmp/x");
        let db = decode(json.as_bytes(), folder).unwrap();
        let out: Value = serde_json::from_slice(&encode(&db, folder).unwrap()).unwrap();
        let rect = &out["faces"][0]["faceRect"];
        assert_eq!(rect[0][0].as_f64().unwrap(), 0.123456789012345);
        assert_eq!(rect[0][1].as_f64().unwrap(), 0.6543210987654321);
        assert_eq!(rect[1][1].as_f64().unwrap(), 0.1111111111111111);

        // An edited box is written from the new value.
        let mut edited = db.clone();
        edited.detections[0].bbox.x = 0.5;
        let out: Value = serde_json::from_slice(&encode(&edited, folder).unwrap()).unwrap();
        assert!((out["faces"][0]["faceRect"][0][0].as_f64().unwrap() - 0.5).abs() < 1e-6);
    }

    /// SwiftUI writes `face_data.json` with `[.prettyPrinted, .sortedKeys]`, so a save without
    /// edits must give back the same bytes (real data, 2026-12-31: 7 of 7 files did).
    #[test]
    fn unchanged_database_encodes_to_swifts_bytes() {
        let swift = "{\n  \"embeddingVersion\" : 3,\n  \"faces\" : [\n\n  ],\n  \"folderURL\" : \"file:\\/\\/\\/tmp\\/x\\/\",\n  \"groups\" : [\n\n  ],\n  \"lastScanDate\" : 820262300.5,\n  \"scanComplete\" : true,\n  \"scannedFiles\" : {\n\n  }\n}";
        let folder = Path::new("/tmp/x");
        let db = decode(swift.as_bytes(), folder).unwrap();
        assert_eq!(String::from_utf8(encode(&db, folder).unwrap()).unwrap(), swift);
    }

    /// Real SwiftUI data (2026-12-31): Float scores are printed with their shortest Float
    /// digits, and faces written before embedding provenance existed carry none.
    #[test]
    fn swift_floats_and_unknown_provenance_round_trip_unchanged() {
        let embedding = base64_encode(&fem2_encode(&vec![0.03; 512]));
        let json = format!(
            r#"{{"folderURL":"file:///tmp/x/","faces":[{{"id":"8292252F-1B5A-4C3E-9D7A-0123456789AB","imageURL":"file:///tmp/x/a.jpg","faceRect":[[0.1,0.2],[0.3,0.4]],"featurePrintData":"{embedding}","detectedAt":818891952.810954,"qualityScore":0.7423096,"confidence":1,"blurScore":0.0070509426,"captureQuality":0.48461914,"embeddingMode":"vision"}}],"groups":[],"lastScanDate":0,"scanComplete":true,"scannedFiles":{{}}}}"#
        );
        let folder = Path::new("/tmp/x");
        let db = decode(json.as_bytes(), folder).unwrap();
        let text = String::from_utf8(encode(&db, folder).unwrap()).unwrap();
        for digits in ["0.7423096", "0.0070509426", "0.48461914", "\"confidence\" : 1,"] {
            assert!(text.contains(digits), "{digits} missing from\n{text}");
        }
        let out: Value = serde_json::from_str(&text).unwrap();
        assert!(
            out["faces"][0].get("embeddingProvenance").is_none(),
            "an unknown provenance must stay unknown"
        );
        assert_eq!(swift_double::f32_as_swift_f64(0.1f32), 0.1);
        // Exact ties between two shortest spellings go to the even last digit, as in Swift.
        assert_eq!(swift_double::f32_as_swift_f64(0.158203125f32), 0.15820312);
        assert_eq!(swift_double::f32_as_swift_f64(0.130859375f32), 0.13085938);
        assert_eq!(swift_double::f32_as_swift_f64(-0.158203125f32), -0.15820312);
    }

    fn temp_folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa_face_{tag}_{}", FaceId::new()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn one_face_db() -> FaceDatabase {
        let mut db = FaceDatabase::new();
        db.merge_photo_candidates("a.jpg", vec![crate::faces::DetectedFaceCandidate::test_candidate()], 0.8);
        db
    }

    #[test]
    fn save_refuses_when_face_data_changed_on_disk() {
        let dir = temp_folder("baseline");
        let mut db = one_face_db();
        db.disk_baseline = DiskBaseline::Absent;
        db.save(&dir).unwrap();
        // Unchanged file: saving again works.
        db.save(&dir).unwrap();

        // Another app rewrites the file: the next save must not replace it.
        let foreign = b"{\"faces\":[],\"groups\":[]}";
        std::fs::write(data_file_path(&dir), foreign).unwrap();
        let err = db.save(&dir).unwrap_err();
        assert!(is_changed_on_disk(&err), "{err}");
        assert_eq!(std::fs::read(data_file_path(&dir)).unwrap(), foreign);

        // A database made for a missing file refuses once some other writer created one.
        let mut fresh = FaceDatabase::new_for_absent_file();
        assert!(is_changed_on_disk(&fresh.save(&dir).unwrap_err()));

        // Reloading takes the new baseline.
        let mut reloaded = match FaceDatabase::load_detailed(&dir) {
            crate::faces::FaceDataLoad::Loaded(db) => db,
            _ => panic!("expected the foreign file to load"),
        };
        reloaded.save(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_drains_pending_thumbnails() {
        let dir = temp_folder("thumbs");
        let mut db = one_face_db();
        let id = db.detections[0].id;
        db.pending_thumbnails.push((id, vec![0xFF, 0xD8, 0xFF, 0xD9]));
        db.save(&dir).unwrap();
        assert!(thumbnail_path(&dir, id).exists());
        assert!(db.pending_thumbnails.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_reports_swiftui_busy_message_while_another_process_holds_the_folder() {
        let dir = temp_folder("busy");
        // A separate flock on the same key stands in for SwiftUI's MCPProcessReservation.
        let other = crate::reservation_lock::acquire_folder(&dir).unwrap();
        let mut db = one_face_db();
        let err = db.save(&dir).unwrap_err();
        assert_eq!(err.to_string(), crate::reservation_lock::ReservationError::Busy.to_string());
        assert!(!data_file_path(&dir).exists());
        // Loads still read (without side effects) while busy.
        assert!(matches!(FaceDatabase::load_detailed(&dir), crate::faces::FaceDataLoad::Missing));
        drop(other);
        db.save(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rust_threads_queue_on_the_same_folder_instead_of_failing() {
        let dir = temp_folder("queue");
        let held = FaceDataReservation::acquire(&dir, SAVE_RESERVATION_WAIT).unwrap();
        let dir2 = dir.clone();
        let waiter = std::thread::spawn(move || {
            let mut db = one_face_db();
            db.save(&dir2).map(|_| ())
        });
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!waiter.is_finished(), "second writer should wait for the first");
        drop(held);
        waiter.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_results_merge_into_the_file_on_disk() {
        let dir = temp_folder("scanmerge");
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            std::fs::write(dir.join(name), b"photo").unwrap();
        }
        let mut first = one_face_db();
        first.save(&dir).unwrap();
        let results: Vec<crate::faces::ScanPhotoResult> = vec![
            ("b.jpg".into(), Ok((vec![crate::faces::DetectedFaceCandidate::test_candidate()], None))),
            ("c.jpg".into(), Err(())),
        ];
        let (db, added) = crate::faces::persist_scan_results_on_disk(&dir, results, 0.8).unwrap();
        assert_eq!(added, 1);
        assert_eq!(db.detections.len(), 2);
        assert!(db.scanned_photos.contains("a.jpg") && db.scanned_photos.contains("b.jpg"));
        // The earlier in-memory database is now stale and must not overwrite the merge.
        assert!(is_changed_on_disk(&first.save(&dir).unwrap_err()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Real-data check: `APA_FACE_FIXTURE_DIR=<folder> cargo test real_face_data -- --ignored`.
    /// Copies `<folder>/.face_data/face_data.json` into a temp folder (the original is only
    /// read), then checks that decoding and re-encoding keeps every face, group and key, and
    /// that a second round trip changes nothing.
    #[test]
    #[ignore]
    fn real_face_data_round_trips_without_losing_fields() {
        use serde_json::Value;
        let Some(source) = std::env::var_os("APA_FACE_FIXTURE_DIR") else {
            return;
        };
        let dir = temp_folder("fixture");
        let folder = dir.clone();
        std::fs::create_dir_all(face_data_dir(&folder)).unwrap();
        std::fs::copy(data_file_path(Path::new(&source)), data_file_path(&folder)).expect("face_data.json");
        let original = std::fs::read(data_file_path(&folder)).unwrap();
        let db = decode(&original, &folder).expect("decodes");
        let once = encode(&db, &folder).unwrap();
        let twice = encode(&decode(&once, &folder).unwrap(), &folder).unwrap();
        assert_eq!(once, twice, "second round trip changed the file");

        fn keys(v: &Value) -> std::collections::BTreeSet<String> {
            v.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default()
        }
        fn by_id(v: &Value, list: &str) -> BTreeMap<String, Value> {
            v[list]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| (item["id"].as_str().unwrap_or_default().to_string(), item.clone()))
                .collect()
        }
        let before: Value = serde_json::from_slice(&original).unwrap();
        let after: Value = serde_json::from_slice(&once).unwrap();
        let missing_top: Vec<_> = keys(&before).difference(&keys(&after)).cloned().collect();
        assert!(missing_top.is_empty(), "lost top-level keys {missing_top:?}");
        for list in ["faces", "groups"] {
            let (b, a) = (by_id(&before, list), by_id(&after, list));
            assert_eq!(b.len(), a.len(), "{list} count");
            for (id, item) in &b {
                let other = a.get(id).unwrap_or_else(|| panic!("{list} {id} missing"));
                let lost: Vec<_> = keys(item).difference(&keys(other)).cloned().collect();
                assert!(lost.is_empty(), "{list} {id} lost {lost:?}");
            }
        }
        eprintln!(
            "{} faces, {} groups round-tripped",
            by_id(&after, "faces").len(),
            by_id(&after, "groups").len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod reset_tests {
    use super::*;

    fn folder(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("apa_face_reset_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(face_data_dir(&p).join(THUMBNAILS_DIR)).unwrap();
        std::fs::write(data_file_path(&p), b"{}").unwrap();
        std::fs::write(face_data_dir(&p).join(THUMBNAILS_DIR).join("a.jpg"), b"x").unwrap();
        p
    }

    #[test]
    fn reset_keeps_the_match_setup_and_mission_context() {
        let p = folder("keep");
        std::fs::write(face_data_dir(&p).join("match_roster.json"), b"{}").unwrap();
        std::fs::write(face_data_dir(&p).join("mission_context.json"), b"{}").unwrap();
        delete_face_data(&p).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(face_data_dir(&p))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["match_roster.json", "mission_context.json"]);
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn reset_removes_the_directory_when_nothing_is_kept() {
        let p = folder("gone");
        delete_face_data(&p).unwrap();
        assert!(!face_data_dir(&p).exists());
        assert!(p.exists(), "the photo folder stays");
        delete_face_data(&p).unwrap();
        let _ = std::fs::remove_dir_all(&p);
    }
}
