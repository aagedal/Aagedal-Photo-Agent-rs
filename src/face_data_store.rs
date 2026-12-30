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
    #[serde(rename = "qualityScore", default, skip_serializing_if = "Option::is_none")]
    quality_score: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confidence: Option<f32>,
    #[serde(rename = "faceSize", default, skip_serializing_if = "Option::is_none")]
    face_size: Option<i64>,
    #[serde(rename = "blurScore", default, skip_serializing_if = "Option::is_none")]
    blur_score: Option<f32>,
    #[serde(rename = "captureQuality", default, skip_serializing_if = "Option::is_none")]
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
    pub extra: Map<String, Value>,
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

// ── Load ────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub enum LoadOutcome {
    /// No face data for this folder.
    Missing,
    Loaded(FaceDatabase),
    /// Converted from the legacy Rust `faces.json`; the caller should save it once.
    MigratedFromLegacy(FaceDatabase),
    /// `face_data.json` could not be decoded; it was moved aside to the given path.
    Corrupt(Option<PathBuf>),
}

pub fn load(folder: &Path) -> LoadOutcome {
    let path = data_file_path(folder);
    match std::fs::read(&path) {
        Ok(bytes) => match decode(&bytes, folder) {
            Some(db) => LoadOutcome::Loaded(db),
            None => LoadOutcome::Corrupt(move_corrupt_aside(&path)),
        },
        Err(_) => {
            let legacy = legacy_rust_file_path(folder);
            match std::fs::read(&legacy)
                .ok()
                .and_then(|b| decode_legacy_rust(&b))
            {
                Some(db) => LoadOutcome::MigratedFromLegacy(db),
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
            let provenance = d.swift.embedding_provenance.clone().or_else(|| {
                (d.embedding.len() == 512).then(current_provenance)
            });
            DiskFace {
                id: d.id,
                image_url,
                face_rect: Some(face_box_to_rect(d.bbox)),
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

/// Persist `db` atomically to `<folder>/.face_data/face_data.json` and delete thumbnails of
/// faces removed since the last save.
pub fn save(db: &FaceDatabase, folder: &Path) -> std::io::Result<()> {
    let dir = face_data_dir(folder);
    std::fs::create_dir_all(&dir)?;
    let bytes = encode(db, folder).map_err(std::io::Error::other)?;
    crate::metadata::jpeg::atomic_write(&dir.join(DATA_FILE_NAME), &bytes)
        .map_err(std::io::Error::other)?;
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
    Ok(())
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
        let db = match load(&dir) {
            LoadOutcome::MigratedFromLegacy(db) => db,
            other => panic!("expected migration, got {other:?}"),
        };
        save(&db, &dir).unwrap();
        match load(&dir) {
            LoadOutcome::Loaded(again) => {
                assert_eq!(again.detections[0].id, db.detections[0].id);
                assert_eq!(again.clusters[0].id, db.clusters[0].id);
            }
            other => panic!("expected face_data.json, got {other:?}"),
        }
        // Corrupt data is moved aside, never silently overwritten.
        std::fs::write(data_file_path(&dir), b"{not json").unwrap();
        match load(&dir) {
            LoadOutcome::Corrupt(Some(p)) => assert!(p.exists()),
            other => panic!("expected corrupt, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
