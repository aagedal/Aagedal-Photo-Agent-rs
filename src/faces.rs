use crate::decoder::bgra8_to_render_image;
use crate::face_models::{
    EMBEDDING_VERSION_AURAFACE_V1, EMBEDDING_VERSION_LEGACY, FaceLandmarks, RawFaceDetection,
    align_face_112, detect_faces_scrfd_rgb, embed_face_auraface, estimate_face_quality,
    nms_raw_detections,
};
use gpui::RenderImage;
use image::{DynamicImage, GenericImageView, RgbImage};
use crate::face_data_store::{SwiftFaceFields, SwiftFolderFields};
use crate::face_id::{FaceId, GroupId, PersonId};
pub use crate::known_people::KnownPeopleDatabase;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Default ArcFace cosine similarity threshold (`1.0 - 0.65 = 0.35`, SwiftUI
/// `FaceRecognitionDefaults.clusteringThreshold = 0.65` cosine distance).
#[allow(dead_code)]
pub const AURAFACE_DEFAULT_SIMILARITY_THRESHOLD: f32 = 0.35;

/// Map a user's stored similarity threshold into the active embedding space:
/// - In AuraFace-v1 512-d ArcFace space, similarity `0.27..0.43` (distance `0.57..0.73`);
///   legacy `0.72..0.88` presets map onto it with the old default `0.80` landing on SwiftUI's
///   `0.35` (distance 0.65).
/// - In legacy 64-d appearance space, uses `0.60..0.95` directly.
pub fn effective_similarity_threshold(user_threshold: f32, is_auraface: bool) -> f32 {
    if is_auraface {
        if user_threshold <= 0.55 {
            user_threshold.clamp(0.18, 0.55)
        } else {
            let t = ((user_threshold - 0.72) / (0.88 - 0.72)).clamp(0.0, 1.0);
            0.27 + t * (0.43 - 0.27)
        }
    } else if user_threshold <= 0.55 {
        let t = ((user_threshold - 0.27) / (0.43 - 0.27)).clamp(0.0, 1.0);
        0.72 + t * (0.88 - 0.72)
    } else {
        user_threshold.clamp(0.60, 0.95)
    }
}

/// Cosine-distance clustering threshold for the user's slider value. The default slider value
/// (0.80) gives SwiftUI's fixed `FaceRecognitionDefaults.clusteringThreshold` (0.65); SwiftUI
/// itself has no setting for it (`visionClusteringThreshold` is retired).
pub fn clustering_distance_threshold(user_threshold: f32) -> f32 {
    (1.0 - effective_similarity_threshold(user_threshold, true)).clamp(0.3, 0.9)
}

/// Face detection settings shared with SwiftUI (`detectionConfig`; defaults keys
/// `faceMinConfidence` Double 0.7, `faceMinFaceSize` Int 50, `faceTiledDetection` Bool false).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceDetectionSettings {
    /// Minimum Apple Vision face confidence. Only applied to Vision detections: SCRFD scores
    /// are calibrated differently and keep SCRFD's own 0.5 cut-off.
    pub min_confidence: f32,
    /// Minimum face width in original (oriented) image pixels.
    pub min_face_size: i64,
    pub tiled: bool,
}

pub const FACE_MIN_CONFIDENCE_KEY: &str = "faceMinConfidence";
pub const FACE_MIN_FACE_SIZE_KEY: &str = "faceMinFaceSize";
pub const FACE_TILED_DETECTION_KEY: &str = "faceTiledDetection";
pub const FACE_MIN_QUALITY_KEY: &str = "faceMinQuality";

impl FaceDetectionSettings {
    pub fn current() -> Self {
        let d = crate::swift_defaults::shared();
        Self {
            min_confidence: d.float(FACE_MIN_CONFIDENCE_KEY).map(|v| v as f32).unwrap_or(0.7),
            min_face_size: d.int(FACE_MIN_FACE_SIZE_KEY).unwrap_or(50),
            tiled: d.bool(FACE_TILED_DETECTION_KEY).unwrap_or(false),
        }
    }
}

/// The sharpness filter (`displayQualityThreshold`, defaults key `faceMinQuality`).
pub fn stored_min_face_quality() -> f32 {
    crate::swift_defaults::shared()
        .float(FACE_MIN_QUALITY_KEY)
        .map(|v| v as f32)
        .unwrap_or(crate::face_clustering::defaults::MIN_FACE_QUALITY)
        .clamp(0.0, crate::face_clustering::defaults::MIN_FACE_QUALITY_MAX)
}

/// Width of the visually oriented original image, from its header (the decoded `preview`
/// tells the orientation). Falls back to the preview width (e.g. RAW files).
pub fn original_oriented_width(path: &Path, preview: &DynamicImage) -> u32 {
    let (pw, ph) = preview.dimensions();
    match image::image_dimensions(path) {
        Ok((w, h)) if w > 0 && h > 0 => {
            if (pw >= ph) == (w >= h) {
                w
            } else {
                h
            }
        }
        _ => pw,
    }
}

/// SwiftUI's size rule: `faceSize` is the face width in original pixels, and faces narrower
/// than `min_face_size` are dropped.
pub fn apply_min_face_size(candidates: &mut Vec<DetectedFaceCandidate>, original_width: u32, min_face_size: i64) {
    candidates.retain_mut(|c| {
        let size = (c.bbox.w * original_width as f32).round() as i64;
        c.face_size = Some(size);
        size >= min_face_size
    });
}

/// Enriched per-face detection candidate produced by `detect_faces_in_image_with_options`.
#[derive(Debug, Clone)]
pub struct DetectedFaceCandidate {
    pub bbox: FaceBox,
    pub confidence: f32,
    pub quality_score: f32,
    pub landmarks: Option<FaceLandmarks>,
    pub embedding: Vec<f32>,
    pub embedding_version: u32,
    /// Face width in original-image pixels (SwiftUI `faceSize`).
    pub face_size: Option<i64>,
    /// SwiftUI-style 120 px face thumbnail JPEG (`.face_data/thumbnails/<id>.jpg`).
    pub thumbnail_jpeg: Option<Vec<u8>>,
}

#[cfg(test)]
impl DetectedFaceCandidate {
    /// A sharp, confident face for store tests.
    pub fn test_candidate() -> Self {
        Self {
            bbox: FaceBox { x: 0.4, y: 0.3, w: 0.2, h: 0.2 },
            confidence: 0.95,
            quality_score: 0.9,
            landmarks: None,
            embedding: vec![1.0, 0.0, 0.0, 0.0],
            embedding_version: EMBEDDING_VERSION_LEGACY,
            face_size: Some(200),
            thumbnail_jpeg: None,
        }
    }
}

/// Normalized bounding box (`0.0..=1.0`) in image space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FaceBox {
    pub fn center_x(&self) -> f32 {
        self.x + self.w * 0.5
    }

    /// The stored tight box with portrait framing for display crops: a little room at the
    /// sides, more above (hair) than below (chin), clamped to the image. `faceRect` itself
    /// stays tight like SwiftUI's, because torso/jersey estimates and embeddings assume it.
    pub fn portrait_padded(&self) -> FaceBox {
        let x0 = (self.x - self.w * PORTRAIT_PAD_X).clamp(0.0, 1.0);
        let y0 = (self.y - self.h * PORTRAIT_PAD_TOP).clamp(0.0, 1.0);
        let x1 = (self.x + self.w * (1.0 + PORTRAIT_PAD_X)).clamp(x0, 1.0);
        let y1 = (self.y + self.h * (1.0 + PORTRAIT_PAD_BOTTOM)).clamp(y0, 1.0);
        FaceBox { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }
}

/// Portrait framing added around a tight face box for display (fractions of the box size).
pub const PORTRAIT_PAD_X: f32 = 0.12;
pub const PORTRAIT_PAD_TOP: f32 = 0.20;
pub const PORTRAIT_PAD_BOTTOM: f32 = 0.10;

/// A detector's tight box clamped into the unit square (top-left origin), at least 1 % wide.
pub fn tight_unit_box(x: f32, y: f32, w: f32, h: f32) -> FaceBox {
    let x0 = x.clamp(0.0, 0.99);
    let y0 = y.clamp(0.0, 0.99);
    let x1 = (x + w).clamp(x0 + 0.01, 1.0);
    let y1 = (y + h).clamp(y0 + 0.01, 1.0);
    FaceBox { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// A single detected face inside a photo (SwiftUI `DetectedFace`).
#[derive(Debug, Clone)]
pub struct FaceDetection {
    pub id: FaceId,
    pub photo_name: String,
    /// Normalized, top-left origin (SwiftUI stores Vision's bottom-left `faceRect`).
    pub bbox: FaceBox,
    pub confidence: f32,
    pub quality_score: f32,
    pub landmarks: Option<FaceLandmarks>,
    pub embedding: Vec<f32>,
    /// SwiftUI `groupID`. Every face belongs to a group; unnamed, non-user-created singletons
    /// form the synthetic "Unmatched Faces" pool.
    pub cluster_id: GroupId,
    /// SwiftUI `confirmedGroupID`: the user said this face's match is right.
    pub confirmed_cluster_id: Option<GroupId>,
    /// SwiftUI `rejectedGroupIDs`: groups the user took this face out of.
    pub rejected_cluster_ids: Vec<GroupId>,
    /// Apple capture quality (0…1); drives the "minimum sharpness" filter when present.
    pub capture_quality: Option<f32>,
    /// SwiftUI fields this app doesn't model, preserved on save.
    pub swift: SwiftFaceFields,
}

impl Default for FaceDetection {
    fn default() -> Self {
        Self {
            id: FaceId::NIL,
            photo_name: String::new(),
            bbox: FaceBox {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
            confidence: 0.0,
            quality_score: 0.0,
            landmarks: None,
            embedding: Vec::new(),
            cluster_id: FaceId::NIL,
            confirmed_cluster_id: None,
            rejected_cluster_ids: Vec::new(),
            capture_quality: None,
            swift: SwiftFaceFields::default(),
        }
    }
}

impl FaceDetection {
    /// Whether the user took this face out of `group` before (`hasRejected`).
    pub fn has_rejected(&self, group: GroupId) -> bool {
        self.rejected_cluster_ids.contains(&group)
    }

    /// `noteRejected`.
    pub fn note_rejected(&mut self, group: GroupId) {
        if !self.rejected_cluster_ids.contains(&group) {
            self.rejected_cluster_ids.push(group);
        }
    }

    /// `clearRejection(of:)`: putting the face (back) into `group` overrides a rejection.
    pub fn clear_rejection(&mut self, group: GroupId) {
        self.rejected_cluster_ids.retain(|g| *g != group);
    }
}

/// A group of faces representing one person across a folder (SwiftUI `FaceGroup`).
#[derive(Debug, Clone, Default)]
pub struct FaceCluster {
    pub id: GroupId,
    pub name: Option<String>,
    pub face_ids: Vec<FaceId>,
    /// Hidden from Person Shown (SwiftUI `excludedFromPersonShown`).
    pub ignored: bool,
    pub representative_face_id: Option<FaceId>,
    /// Created by the user (split, move to new group); kept out of the Unmatched pool.
    pub user_created: bool,
    /// The Known People person this group is linked to.
    pub known_person_id: Option<PersonId>,
    /// Named automatically from Known People and not yet confirmed by the user.
    pub auto_named_from_known_people: bool,
    /// Known People the user said this group is not.
    pub rejected_known_person_ids: Vec<PersonId>,
    /// Groups the user said are a different person.
    pub not_same_person_as_cluster_ids: Vec<GroupId>,
    /// SwiftUI group fields this app doesn't model (`manualNumber`, Person Shown bookkeeping…).
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl FaceCluster {
    pub fn new(id: GroupId, name: Option<String>, face_ids: Vec<FaceId>) -> Self {
        Self {
            id,
            name,
            face_ids,
            ..Default::default()
        }
    }

}

/// Monotonic revision source shared by every face database in the process, so a revision
/// captured for one folder never matches a different folder's data.
fn next_face_revision() -> u64 {
    static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Folder-local face database, persisted as SwiftUI's `<folder>/.face_data/face_data.json`.
#[derive(Debug, Clone, Default)]
pub struct FaceDatabase {
    /// Embedding space version (`1` = legacy 64-d, `3` = AuraFace-v1 512-d ArcFace).
    pub embedding_version: u32,
    pub detections: Vec<FaceDetection>,
    pub clusters: Vec<FaceCluster>,
    /// Filenames that completed face detection successfully (failed decodes are excluded so
    /// incremental rescans retry them automatically).
    pub scanned_photos: HashSet<String>,
    /// Filenames whose last face-detection attempt failed to decode (not persisted).
    pub failed_photos: HashSet<String>,
    /// SwiftUI folder fields this app doesn't model, preserved on save.
    pub swift: SwiftFolderFields,
    /// Bumped on every change to faces or groups (`faceDataRevision`).
    pub data_revision: u64,
    /// Bumped on every user edit (`userEditRevision`).
    pub user_edit_revision: u64,
    /// Faces deleted since load whose `.face_data/thumbnails/<id>.jpg` should go on save.
    pub pending_thumbnail_deletions: Vec<FaceId>,
    /// 120 px face thumbnails from scans, written to `.face_data/thumbnails/` on save.
    pub pending_thumbnails: Vec<(FaceId, Vec<u8>)>,
    /// What this database last read or wrote on disk; saves refuse when the file changed.
    pub disk_baseline: crate::face_data_store::DiskBaseline,
}

/// One scanned photo: its detected faces and file signature, or a decode failure.
pub type ScanPhotoResult = (
    String,
    Result<(Vec<DetectedFaceCandidate>, Option<crate::face_scan_signature::FileSignature>), ()>,
);

/// Merge scan results into `folder`'s face data as one reserved read-modify-write: load the
/// current file, merge, save, all without releasing the reservation. Returns the saved
/// database and the number of faces added.
pub fn persist_scan_results_on_disk(
    folder: &Path,
    results: Vec<ScanPhotoResult>,
    similarity_threshold: f32,
) -> std::io::Result<(FaceDatabase, usize)> {
    let reservation = crate::face_data_store::FaceDataReservation::acquire(
        folder,
        crate::face_data_store::SAVE_RESERVATION_WAIT,
    )?;
    let mut db = match FaceDatabase::load_reserved(&reservation) {
        FaceDataLoad::Loaded(db) => db,
        FaceDataLoad::Missing | FaceDataLoad::Corrupt(_) => FaceDatabase::new_for_absent_file(),
    };
    let added = db.apply_scan_results(results, similarity_threshold);
    db.save_reserved(&reservation)?;
    Ok((db, added))
}

/// Result of loading a folder's face data.
pub enum FaceDataLoad {
    Missing,
    Loaded(FaceDatabase),
    /// `face_data.json` was unreadable and moved aside (path, if the move worked).
    Corrupt(Option<PathBuf>),
}

impl FaceDatabase {
    pub fn new() -> Self {
        Self {
            embedding_version: EMBEDDING_VERSION_LEGACY,
            data_revision: next_face_revision(),
            user_edit_revision: next_face_revision(),
            ..Default::default()
        }
    }

    /// Record a data change (scan results, deletions).
    pub fn note_data_change(&mut self) {
        self.data_revision = next_face_revision();
    }

    /// Record a user edit; also a data change (`commitFaceEdit`).
    pub fn note_user_edit(&mut self) {
        self.user_edit_revision = next_face_revision();
        self.data_revision = next_face_revision();
    }

    /// An empty database for a folder whose `face_data.json` is absent: the first save
    /// creates the file, unless another app created one meanwhile.
    pub fn new_for_absent_file() -> Self {
        Self {
            disk_baseline: crate::face_data_store::DiskBaseline::Absent,
            ..Self::new()
        }
    }

    /// Load SwiftUI `face_data.json`, migrating a legacy Rust `faces.json` once when it is
    /// absent. Loads under the folder reservation like SwiftUI; when SwiftUI or its helper
    /// holds it (a face scan), reads the atomically written file without recovery side effects.
    pub fn load_detailed(folder: &Path) -> FaceDataLoad {
        use crate::face_data_store::{FaceDataReservation, LOAD_RESERVATION_WAIT, load_unreserved};
        match FaceDataReservation::acquire(folder, LOAD_RESERVATION_WAIT) {
            Ok(reservation) => Self::load_reserved(&reservation),
            Err(_) => Self::from_outcome(load_unreserved(folder), None),
        }
    }

    /// [`load_detailed`](Self::load_detailed) for a caller that already holds the reservation
    /// (a read-modify-write that must not release it in between).
    pub fn load_reserved(reservation: &crate::face_data_store::FaceDataReservation) -> FaceDataLoad {
        Self::from_outcome(crate::face_data_store::load(reservation), Some(reservation))
    }

    fn from_outcome(
        outcome: crate::face_data_store::LoadOutcome,
        reservation: Option<&crate::face_data_store::FaceDataReservation>,
    ) -> FaceDataLoad {
        use crate::face_data_store::LoadOutcome;
        match outcome {
            LoadOutcome::Missing => FaceDataLoad::Missing,
            LoadOutcome::Corrupt(p) => FaceDataLoad::Corrupt(p),
            LoadOutcome::Loaded(db) => FaceDataLoad::Loaded(db),
            LoadOutcome::MigratedFromLegacy(mut db) => {
                if let Some(reservation) = reservation
                    && let Err(e) = db.save_reserved(reservation)
                {
                    eprintln!("Couldn't save migrated face data: {e}");
                }
                FaceDataLoad::Loaded(db)
            }
        }
    }

    /// Save under the folder reservation (waiting briefly for SwiftUI). Fails with SwiftUI's
    /// Busy message, or "Face data changed on disk…" when another writer replaced the file
    /// since this database read it; callers must surface the error.
    pub fn save(&mut self, folder: &Path) -> std::io::Result<()> {
        let reservation = crate::face_data_store::FaceDataReservation::acquire(
            folder,
            crate::face_data_store::SAVE_RESERVATION_WAIT,
        )?;
        self.save_reserved(&reservation)
    }

    /// [`save`](Self::save) inside a reservation the caller holds.
    pub fn save_reserved(
        &mut self,
        reservation: &crate::face_data_store::FaceDataReservation,
    ) -> std::io::Result<()> {
        self.disk_baseline = crate::face_data_store::save(self, reservation)?;
        self.pending_thumbnails.clear();
        self.pending_thumbnail_deletions.clear();
        Ok(())
    }

    /// Return the subset of `entries` that need detection: never scanned, previously failed,
    /// or changed since the stored scan signature (SwiftUI `storedFacesAreCurrent`). With
    /// `force_full`, every entry.
    pub fn photos_needing_scan(
        &self,
        entries: &[(PathBuf, String)],
        force_full: bool,
    ) -> Vec<(PathBuf, String)> {
        if force_full || self.scanned_photos.is_empty() {
            return entries.to_vec();
        }
        let stored: HashMap<String, crate::face_scan_signature::FileSignature> = self
            .swift
            .scanned_files
            .iter()
            .filter_map(|(path, sig)| {
                let name = Path::new(path).file_name()?.to_string_lossy().into_owned();
                Some((
                    crate::face_data_store::nfc(&name),
                    crate::face_scan_signature::FileSignature::from_json(sig)?,
                ))
            })
            .collect();
        entries
            .iter()
            .filter(|(path, name)| {
                if !self.scanned_photos.contains(name) {
                    return true;
                }
                let Some(stored) = stored.get(&crate::face_data_store::nfc(name)) else {
                    // Scanned by an older Rust build without signatures: trust it.
                    return false;
                };
                let Some(mut current) = crate::face_scan_signature::read_file_facts(path) else {
                    return false;
                };
                if stored.has_same_file_facts(&current) {
                    return false;
                }
                if stored.content_fingerprint.is_some() {
                    current.content_fingerprint = crate::face_scan_signature::content_fingerprint(path);
                }
                !crate::face_scan_signature::FileSignature::stored_faces_are_current(
                    Some(stored),
                    Some(&current),
                )
            })
            .cloned()
            .collect()
    }

    /// Record a decode/detection failure for `photo_name`, keeping it eligible for future
    /// incremental scans instead of falsely marking it complete.
    pub fn record_scan_failure(&mut self, photo_name: &str) {
        self.scanned_photos.remove(photo_name);
        self.failed_photos.insert(photo_name.to_string());
        self.swift.fresh_signatures.remove(photo_name);
    }

    /// Remember the scan signature (`scannedFiles`) captured for `photo_name`.
    pub fn record_scan_signature(
        &mut self,
        photo_name: &str,
        signature: crate::face_scan_signature::FileSignature,
    ) {
        self.swift
            .fresh_signatures
            .insert(photo_name.to_string(), signature);
    }

    /// Merge one batch of scan results (see [`ScanPhotoResult`]). Returns faces added.
    pub fn apply_scan_results(&mut self, results: Vec<ScanPhotoResult>, similarity_threshold: f32) -> usize {
        let mut added = 0;
        for (name, result) in results {
            match result {
                Ok((candidates, signature)) => {
                    added += self.merge_photo_candidates(&name, candidates, similarity_threshold);
                    if let Some(signature) = signature {
                        self.record_scan_signature(&name, signature);
                    }
                }
                Err(()) => self.record_scan_failure(&name),
            }
        }
        added
    }

    /// Mark the end of a completed scan pass (`scanComplete`, `lastScanDate`).
    pub fn mark_scan_complete(&mut self, complete: bool) {
        self.swift.scan_complete = complete;
        self.swift.last_scan_date = crate::swift_codec::apple_now();
    }

    /// Incrementally add newly detected faces for one photo and group them with SwiftUI's
    /// pipeline (`clusterFacesWithAlgorithm`: average-linkage assignment to existing groups,
    /// then quality-gated clustering of the rest). Existing groups, names and user decisions
    /// are never changed. Known People never joins or names groups here; naming from Known
    /// People is a separate, reviewable step.
    ///
    /// `similarity_threshold` is the user's slider value (see [`clustering_distance_threshold`]).
    /// Returns the number of newly added face detections.
    pub fn merge_photo_candidates(
        &mut self,
        photo_name: &str,
        candidates: Vec<DetectedFaceCandidate>,
        similarity_threshold: f32,
    ) -> usize {
        self.failed_photos.remove(photo_name);
        self.scanned_photos.insert(photo_name.to_string());
        let threshold = clustering_distance_threshold(similarity_threshold);

        let mut new_ids = Vec::new();
        let mut changed = false;
        for cand in candidates {
            let is_neural = cand.embedding_version >= EMBEDDING_VERSION_AURAFACE_V1
                || cand.embedding.len() >= 256;
            if is_neural {
                self.embedding_version = EMBEDDING_VERSION_AURAFACE_V1;
            }
            // An existing face on this photo already covers the region: keep it (and its
            // group), upgrading a legacy 64-d embedding in place.
            if let Some(existing) = self
                .detections
                .iter_mut()
                .find(|d| d.photo_name == photo_name && face_box_iou(d.bbox, cand.bbox) >= 0.45)
            {
                if is_neural && existing.embedding.len() < 256 {
                    existing.embedding = cand.embedding;
                    existing.quality_score = cand.quality_score;
                    existing.landmarks = cand.landmarks;
                    existing.confidence = cand.confidence;
                    existing.swift.embedding_provenance =
                        Some(crate::face_data_store::current_provenance());
                    changed = true;
                }
                continue;
            }
            let id = FaceId::new();
            if let Some(jpeg) = cand.thumbnail_jpeg {
                self.pending_thumbnails.push((id, jpeg));
            }
            let mut det = FaceDetection {
                id,
                photo_name: photo_name.to_string(),
                bbox: cand.bbox,
                confidence: cand.confidence,
                quality_score: cand.quality_score,
                landmarks: cand.landmarks,
                embedding: cand.embedding,
                cluster_id: FaceId::NIL,
                ..Default::default()
            };
            det.swift.detected_at = Some(crate::swift_codec::apple_now());
            det.swift.face_size = cand.face_size;
            det.swift.embedding_mode = Some("vision".to_string());
            if det.embedding.len() == 512 {
                det.swift.embedding_provenance = Some(crate::face_data_store::current_provenance());
            }
            self.detections.push(det);
            new_ids.push(id);
        }
        if !new_ids.is_empty() {
            crate::face_clustering::cluster_faces_with_algorithm(self, &new_ids, threshold);
            changed = true;
        }
        if changed {
            self.note_data_change();
        }
        new_ids.len()
    }

    /// Name (or with an empty name, unname) a group — SwiftUI `nameGroup`. Never merges.
    ///
    /// The Known People flag clears when the name changes or a person is given; a given person
    /// links the group, a typed rename drops the link, an unchanged name keeps it.
    /// Returns whether anything changed.
    pub fn name_group(&mut self, group: GroupId, name: &str, person: Option<PersonId>) -> bool {
        let Some(c) = self.clusters.iter_mut().find(|c| c.id == group) else {
            return false;
        };
        let new_name = (!name.is_empty()).then(|| name.to_string());
        let previous = c.name.clone();
        let before = (c.name.clone(), c.auto_named_from_known_people, c.known_person_id);
        c.name = new_name.clone();
        if new_name != previous || person.is_some() {
            c.auto_named_from_known_people = false;
        }
        if let Some(p) = person {
            c.known_person_id = Some(p);
        } else if new_name != previous {
            c.known_person_id = None;
        }
        let changed = before != (c.name.clone(), c.auto_named_from_known_people, c.known_person_id);
        self.note_user_edit();
        changed
    }

    /// Rename a group from a typed name (trimmed). Same as SwiftUI: no merge with a same-named
    /// group. Returns the group id.
    pub fn rename_cluster(&mut self, cluster_id: GroupId, raw_name: &str) -> GroupId {
        self.name_group(cluster_id, raw_name.trim(), None);
        cluster_id
    }

    /// Manually add a face box on `photo_name` (optionally attached to a named person's group).
    /// Returns the group id.
    pub fn add_manual_face(
        &mut self,
        photo_name: String,
        bbox: FaceBox,
        person_name: Option<&str>,
    ) -> GroupId {
        let face_id = FaceId::new();
        let trimmed_name = person_name.map(str::trim).filter(|s| !s.is_empty());
        let cluster_id = if let Some(name) = trimmed_name
            && let Some(existing) = self.clusters.iter_mut().find(|c| {
                !c.ignored
                    && c.name
                        .as_deref()
                        .is_some_and(|n| n.trim().eq_ignore_ascii_case(name))
            }) {
            existing.face_ids.push(face_id);
            existing.id
        } else {
            let mut c = FaceCluster::new(
                FaceId::new(),
                trimmed_name.map(str::to_string),
                vec![face_id],
            );
            c.user_created = true;
            c.representative_face_id = Some(face_id);
            let id = c.id;
            self.clusters.push(c);
            id
        };
        let mut det = FaceDetection {
            id: face_id,
            photo_name,
            bbox,
            confidence: 1.0,
            quality_score: 0.8,
            cluster_id,
            confirmed_cluster_id: Some(cluster_id),
            ..Default::default()
        };
        det.swift.detected_at = Some(crate::swift_codec::apple_now());
        self.detections.push(det);
        self.note_user_edit();
        cluster_id
    }

    fn remove_faces_internal(&mut self, face_ids: &HashSet<FaceId>) -> usize {
        let before = self.detections.len();
        self.detections.retain(|d| !face_ids.contains(&d.id));
        let removed = before - self.detections.len();
        if removed == 0 {
            return 0;
        }
        for c in &mut self.clusters {
            c.face_ids.retain(|f| !face_ids.contains(f));
            if c.representative_face_id.is_some_and(|r| face_ids.contains(&r)) {
                c.representative_face_id = c.face_ids.first().copied();
            }
        }
        self.clusters.retain(|c| !c.face_ids.is_empty());
        self.pending_thumbnail_deletions.extend(face_ids.iter().copied());
        removed
    }

    /// Remove a single face detection (false positive) and prune its group if empty.
    pub fn delete_detection(&mut self, face_id: FaceId) -> bool {
        self.delete_detections(&[face_id]) > 0
    }

    /// Delete faces (SwiftUI `deleteFaces`): groups lose them, emptied groups go.
    pub fn delete_detections(&mut self, face_ids: &[FaceId]) -> usize {
        let set: HashSet<FaceId> = face_ids.iter().copied().collect();
        let removed = self.remove_faces_internal(&set);
        if removed > 0 {
            self.note_user_edit();
        }
        removed
    }

    /// Delete a group and all of its faces.
    pub fn delete_cluster(&mut self, cluster_id: GroupId) -> bool {
        let Some(c) = self.clusters.iter().find(|c| c.id == cluster_id) else {
            return false;
        };
        let faces: HashSet<FaceId> = c.face_ids.iter().copied().collect();
        self.remove_faces_internal(&faces);
        self.clusters.retain(|c| c.id != cluster_id);
        self.note_user_edit();
        true
    }

    /// Pin a face as the group's key photo (`setRepresentativeFace`).
    pub fn set_representative_face(&mut self, cluster_id: GroupId, face_id: FaceId) -> bool {
        if let Some(cluster) = self.clusters.iter_mut().find(|c| c.id == cluster_id)
            && cluster.face_ids.contains(&face_id)
        {
            cluster.representative_face_id = Some(face_id);
            self.note_user_edit();
            return true;
        }
        false
    }

    /// SwiftUI `removeFacesFromGroups`: take faces out of their groups, noting the rejection
    /// when the group still had other faces at that moment. Emptied groups are removed.
    fn remove_faces_from_groups(&mut self, face_ids: &[FaceId]) -> Vec<GroupId> {
        for fid in face_ids {
            let Some(fi) = self.detections.iter().position(|d| d.id == *fid) else {
                continue;
            };
            let old = self.detections[fi].cluster_id;
            let Some(gi) = self.clusters.iter().position(|c| c.id == old) else {
                continue;
            };
            if self.clusters[gi].face_ids.len() > 1 {
                self.detections[fi].note_rejected(old);
            }
            self.clusters[gi].face_ids.retain(|f| f != fid);
            if !self.clusters[gi].face_ids.is_empty()
                && self.clusters[gi].representative_face_id == Some(*fid)
            {
                self.clusters[gi].representative_face_id = self.clusters[gi].face_ids.first().copied();
            }
        }
        let emptied: Vec<GroupId> = self
            .clusters
            .iter()
            .filter(|c| c.face_ids.is_empty())
            .map(|c| c.id)
            .collect();
        self.clusters.retain(|c| !c.face_ids.is_empty());
        emptied
    }

    /// Split one face into a new group of its own.
    pub fn split_detection_to_new_cluster(&mut self, face_id: FaceId) -> Option<GroupId> {
        self.create_new_group(&[face_id])
    }

    /// Split faces into one new group.
    pub fn split_detections_to_new_cluster(&mut self, face_ids: &[FaceId]) -> Option<GroupId> {
        self.create_new_group(face_ids)
    }

    /// SwiftUI `createNewGroup(withFaces:)`: a new user-created group, inserted after the last
    /// source group.
    pub fn create_new_group(&mut self, face_ids: &[FaceId]) -> Option<GroupId> {
        let mut ids: Vec<FaceId> = Vec::new();
        for fid in face_ids {
            if self.detections.iter().any(|d| d.id == *fid) && !ids.contains(fid) {
                ids.push(*fid);
            }
        }
        let first = *ids.first()?;
        let source_groups: HashSet<GroupId> = ids
            .iter()
            .filter_map(|f| self.detections.iter().find(|d| d.id == *f).map(|d| d.cluster_id))
            .collect();
        let max_source_index = self
            .clusters
            .iter()
            .enumerate()
            .filter(|(_, c)| source_groups.contains(&c.id))
            .map(|(i, _)| i as isize)
            .max()
            .unwrap_or(-1);
        let emptied = self.remove_faces_from_groups(&ids);
        let mut group = FaceCluster::new(FaceId::new(), None, ids.clone());
        group.user_created = true;
        group.representative_face_id = Some(first);
        let insertion = if max_source_index >= 0 {
            let removed = source_groups.iter().filter(|g| emptied.contains(g)).count() as isize;
            ((max_source_index - removed + 1).max(0) as usize).min(self.clusters.len())
        } else {
            self.clusters.len()
        };
        let gid = group.id;
        self.clusters.insert(insertion, group);
        for d in &mut self.detections {
            if ids.contains(&d.id) {
                d.cluster_id = gid;
            }
        }
        self.note_user_edit();
        Some(gid)
    }

    /// SwiftUI `moveFaces(_:toGroup:)`: the faces join `target`, which counts as confirming
    /// them there. Returns the number moved.
    pub fn move_detections_to_cluster(&mut self, face_ids: &[FaceId], target_cluster_id: GroupId) -> usize {
        if !self.clusters.iter().any(|c| c.id == target_cluster_id) {
            return 0;
        }
        let ids: Vec<FaceId> = face_ids
            .iter()
            .copied()
            .filter(|f| {
                self.detections
                    .iter()
                    .any(|d| d.id == *f && d.cluster_id != target_cluster_id)
            })
            .collect();
        if ids.is_empty() {
            return 0;
        }
        self.remove_faces_from_groups(&ids);
        let Some(target) = self.clusters.iter_mut().find(|c| c.id == target_cluster_id) else {
            return 0;
        };
        for fid in &ids {
            target.face_ids.push(*fid);
        }
        for d in &mut self.detections {
            if ids.contains(&d.id) {
                d.cluster_id = target_cluster_id;
                d.confirmed_cluster_id = Some(target_cluster_id);
                d.clear_rejection(target_cluster_id);
            }
        }
        self.note_user_edit();
        ids.len()
    }

    /// SwiftUI `moveToUnmatched`: each face leaves its group for a new (not user-created)
    /// singleton in the Unmatched pool, remembering that it doesn't belong to the old group.
    pub fn move_to_unmatched(&mut self, face_ids: &[FaceId]) -> bool {
        let mut changed = false;
        for fid in face_ids {
            let Some(fi) = self.detections.iter().position(|d| d.id == *fid) else {
                continue;
            };
            let old = self.detections[fi].cluster_id;
            let Some(gi) = self.clusters.iter().position(|c| c.id == old) else {
                continue;
            };
            if self.clusters[gi].face_ids.len() == 1 {
                self.clusters[gi].user_created = false;
            } else {
                self.detections[fi].note_rejected(old);
                self.clusters[gi].face_ids.retain(|f| f != fid);
                if self.clusters[gi].representative_face_id == Some(*fid) {
                    self.clusters[gi].representative_face_id = self.clusters[gi].face_ids.first().copied();
                }
                let mut single = FaceCluster::new(FaceId::new(), None, vec![*fid]);
                single.representative_face_id = Some(*fid);
                self.detections[fi].cluster_id = single.id;
                self.clusters.push(single);
            }
            changed = true;
        }
        if changed {
            self.note_user_edit();
        }
        changed
    }

    /// SwiftUI `createSeparateGroups(forFaces:)` ("Add N to Separate Groups"): each face leaves
    /// its group for a user-created group of its own, appended at the end.
    pub fn create_separate_groups(&mut self, face_ids: &[FaceId]) -> Vec<GroupId> {
        let mut ids: Vec<FaceId> = Vec::new();
        for fid in face_ids {
            if self.detections.iter().any(|d| d.id == *fid) && !ids.contains(fid) {
                ids.push(*fid);
            }
        }
        if ids.is_empty() {
            return Vec::new();
        }
        self.remove_faces_from_groups(&ids);
        let mut created = Vec::with_capacity(ids.len());
        for fid in ids {
            let mut group = FaceCluster::new(FaceId::new(), None, vec![fid]);
            group.user_created = true;
            group.representative_face_id = Some(fid);
            if let Some(d) = self.detections.iter_mut().find(|d| d.id == fid) {
                d.cluster_id = group.id;
            }
            created.push(group.id);
            self.clusters.push(group);
        }
        self.note_user_edit();
        created
    }

    /// SwiftUI `splitAllUnmatchedIntoGroups` ("Add All Faces to Separate Groups"): every
    /// unnamed, auto-made singleton becomes user-created, so it leaves the Unmatched pool.
    pub fn split_all_unmatched_into_groups(&mut self) -> bool {
        let mut changed = false;
        for c in &mut self.clusters {
            if c.name.is_none() && !c.user_created && c.face_ids.len() == 1 {
                c.user_created = true;
                changed = true;
            }
        }
        if changed {
            self.note_user_edit();
        }
        changed
    }

    /// SwiftUI `ungroupMultiple` ("Ungroup All"): each group keeps its first face, loses its
    /// name and user-created flag, and every other face becomes an Unmatched singleton.
    pub fn ungroup_multiple(&mut self, group_ids: &[GroupId]) -> bool {
        let mut changed = false;
        for gid in group_ids {
            let Some(gi) = self.clusters.iter().position(|c| c.id == *gid) else {
                continue;
            };
            if self.clusters[gi].face_ids.len() <= 1 {
                continue;
            }
            let first = self.clusters[gi].face_ids[0];
            let remaining: Vec<FaceId> = self.clusters[gi].face_ids.drain(1..).collect();
            let group = &mut self.clusters[gi];
            group.name = None;
            group.user_created = false;
            if group.representative_face_id.is_some_and(|r| r != first) {
                group.representative_face_id = Some(first);
            }
            for fid in remaining {
                let mut single = FaceCluster::new(FaceId::new(), None, vec![fid]);
                single.representative_face_id = Some(fid);
                if let Some(d) = self.detections.iter_mut().find(|d| d.id == fid) {
                    d.cluster_id = single.id;
                }
                self.clusters.push(single);
            }
            changed = true;
        }
        if changed {
            self.note_user_edit();
        }
        changed
    }

    /// SwiftUI `confirmMatches` ("This Match Is Right").
    pub fn confirm_matches(&mut self, face_ids: &[FaceId]) -> bool {
        let mut changed = false;
        for d in &mut self.detections {
            if face_ids.contains(&d.id) && d.confirmed_cluster_id != Some(d.cluster_id) {
                d.confirmed_cluster_id = Some(d.cluster_id);
                changed = true;
            }
        }
        if changed {
            self.note_user_edit();
        }
        changed
    }

    /// SwiftUI `markNotSamePerson`.
    #[allow(dead_code)] // review queue ("Kept groups apart")
    pub fn mark_not_same_person(&mut self, a: GroupId, b: GroupId) -> bool {
        if a == b
            || !self.clusters.iter().any(|c| c.id == a)
            || !self.clusters.iter().any(|c| c.id == b)
        {
            return false;
        }
        for (g, other) in [(a, b), (b, a)] {
            if let Some(c) = self.clusters.iter_mut().find(|c| c.id == g)
                && !c.not_same_person_as_cluster_ids.contains(&other)
            {
                c.not_same_person_as_cluster_ids.push(other);
            }
        }
        self.note_user_edit();
        true
    }

    /// Update stored photo names after a Batch Rename so faces stay attached.
    pub fn rename_photo_references(&mut self, old_name: &str, new_name: &str) -> bool {
        let mut changed = false;
        for det in &mut self.detections {
            if det.photo_name == old_name {
                det.photo_name = new_name.to_string();
                det.swift.image_url = None;
                changed = true;
            }
        }
        if self.scanned_photos.remove(old_name) {
            self.scanned_photos.insert(new_name.to_string());
            changed = true;
        }
        if self.failed_photos.remove(old_name) {
            self.failed_photos.insert(new_name.to_string());
            changed = true;
        }
        if let Some(sig) = self.swift.fresh_signatures.remove(old_name) {
            self.swift.fresh_signatures.insert(new_name.to_string(), sig);
        }
        let renamed_keys: Vec<(String, serde_json::Value)> = self
            .swift
            .scanned_files
            .iter()
            .filter(|(p, _)| Path::new(p).file_name().is_some_and(|n| n.to_string_lossy() == old_name))
            .map(|(p, v)| (p.clone(), v.clone()))
            .collect();
        for (path, sig) in renamed_keys {
            self.swift.scanned_files.remove(&path);
            let new_path = Path::new(&path).with_file_name(new_name);
            self.swift
                .scanned_files
                .insert(new_path.to_string_lossy().into_owned(), sig);
        }
        // Per-photo applied Person Shown records follow the renamed file.
        for c in &mut self.clusters {
            if let Some(serde_json::Value::Object(applied)) = c.extra.get_mut("appliedPersonShownNames")
                && let Some(v) = applied.remove(old_name)
            {
                applied.insert(new_name.to_string(), v);
                changed = true;
            }
        }
        if changed {
            self.note_data_change();
        }
        changed
    }

    /// SwiftUI `mergeGroups(sourceID:into:)`: the target keeps its own name and Known People
    /// link; the user's earlier "no" answers about the source still hold for the merged group.
    pub fn merge_clusters(&mut self, source_id: GroupId, target_id: GroupId) {
        if source_id == target_id || !self.clusters.iter().any(|c| c.id == target_id) {
            return;
        }
        let Some(src_pos) = self.clusters.iter().position(|c| c.id == source_id) else {
            return;
        };
        let src = self.clusters.remove(src_pos);
        for det in &mut self.detections {
            if det.cluster_id == source_id {
                det.cluster_id = target_id;
            }
        }
        if let Some(dst) = self.clusters.iter_mut().find(|c| c.id == target_id) {
            for fid in &src.face_ids {
                if !dst.face_ids.contains(fid) {
                    dst.face_ids.push(*fid);
                }
            }
            inherit_applied_name(dst, &src);
            for id in &src.rejected_known_person_ids {
                if Some(*id) != dst.known_person_id && !dst.rejected_known_person_ids.contains(id) {
                    dst.rejected_known_person_ids.push(*id);
                }
            }
            for id in &src.not_same_person_as_cluster_ids {
                if *id != target_id && !dst.not_same_person_as_cluster_ids.contains(id) {
                    dst.not_same_person_as_cluster_ids.push(*id);
                }
            }
        }
        self.note_user_edit();
    }

    /// Hide a group from Person Shown (`setExcludedFromPersonShown`).
    pub fn set_ignored(&mut self, cluster_id: GroupId, ignored: bool) {
        if let Some(c) = self.clusters.iter_mut().find(|c| c.id == cluster_id)
            && c.ignored != ignored
        {
            c.ignored = ignored;
            self.note_user_edit();
        }
    }

    /// All named persons detected in `photo_name`, left to right.
    pub fn named_persons_left_to_right(&self, photo_name: &str) -> Vec<String> {
        let cluster_names: HashMap<GroupId, &str> = self
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .filter_map(|c| c.name.as_deref().map(|n| (c.id, n)))
            .collect();
        let mut found: Vec<(f32, String)> = self
            .detections
            .iter()
            .filter(|d| d.photo_name == photo_name)
            .filter_map(|d| {
                cluster_names
                    .get(&d.cluster_id)
                    .map(|&name| (d.bbox.center_x(), name.to_string()))
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut deduped: Vec<String> = Vec::new();
        for (_, name) in found {
            if !deduped.iter().any(|existing| existing.eq_ignore_ascii_case(&name)) {
                deduped.push(name);
            }
        }
        deduped
    }

    /// Photo names containing at least one face of `cluster_id`.
    pub fn photos_for_cluster(&self, cluster_id: GroupId) -> HashSet<String> {
        self.detections
            .iter()
            .filter(|d| d.cluster_id == cluster_id)
            .map(|d| d.photo_name.clone())
            .collect()
    }

    /// Faces of `cluster_id`, ordered by photo name then left to right.
    pub fn detections_for_cluster(&self, cluster_id: GroupId) -> Vec<&FaceDetection> {
        let mut out: Vec<&FaceDetection> = self
            .detections
            .iter()
            .filter(|d| d.cluster_id == cluster_id)
            .collect();
        out.sort_by(|a, b| {
            a.photo_name
                .cmp(&b.photo_name)
                .then_with(|| a.bbox.center_x().total_cmp(&b.bbox.center_x()))
        });
        out
    }

    pub fn photo_count_for_cluster(&self, cluster_id: GroupId) -> usize {
        self.photos_for_cluster(cluster_id).len()
    }

    pub fn detection(&self, face_id: FaceId) -> Option<&FaceDetection> {
        self.detections.iter().find(|d| d.id == face_id)
    }

    pub fn cluster(&self, cluster_id: GroupId) -> Option<&FaceCluster> {
        self.clusters.iter().find(|c| c.id == cluster_id)
    }

    pub fn representative_detection(&self, cluster_id: GroupId) -> Option<&FaceDetection> {
        if let Some(rep_id) = self
            .clusters
            .iter()
            .find(|c| c.id == cluster_id)
            .and_then(|c| c.representative_face_id)
            && let Some(det) = self
                .detections
                .iter()
                .find(|d| d.id == rep_id && d.cluster_id == cluster_id)
        {
            return Some(det);
        }
        self.detections
            .iter()
            .filter(|d| d.cluster_id == cluster_id)
            .max_by(|a, b| {
                let qa = if a.quality_score > 0.01 { a.quality_score } else { a.confidence };
                let qb = if b.quality_score > 0.01 { b.quality_score } else { b.confidence };
                let score_a = qa * (a.bbox.w * a.bbox.h).sqrt();
                let score_b = qb * (b.bbox.w * b.bbox.h).sqrt();
                score_a.total_cmp(&score_b)
            })
    }

    fn all_cluster_embedding_sums(&self) -> HashMap<GroupId, Vec<f32>> {
        let mut sums: HashMap<GroupId, Vec<f32>> = HashMap::with_capacity(self.clusters.len());
        for d in &self.detections {
            if d.embedding.is_empty() {
                continue;
            }
            sums.entry(d.cluster_id)
                .and_modify(|acc| {
                    if acc.len() == d.embedding.len() {
                        for (dst, &src) in acc.iter_mut().zip(d.embedding.iter()) {
                            *dst += src;
                        }
                    }
                })
                .or_insert_with(|| d.embedding.clone());
        }
        sums
    }

    /// Normalized average embedding per group.
    pub fn all_cluster_centroids(&self) -> HashMap<GroupId, Vec<f32>> {
        let mut sums = self.all_cluster_embedding_sums();
        for v in sums.values_mut() {
            normalize_vec(v);
        }
        sums
    }

    /// Merge several groups into `target_id`.
    #[allow(dead_code)] // the overview's batch merge; groups now merge by drag and drop
    pub fn merge_multiple_clusters(&mut self, source_ids: &[GroupId], target_id: GroupId) -> usize {
        let mut merged = 0;
        for &sid in source_ids {
            if sid != target_id && self.clusters.iter().any(|c| c.id == sid) {
                self.merge_clusters(sid, target_id);
                merged += 1;
            }
        }
        merged
    }

    /// Visually similar groups for `cluster_id`, best first, leaving out groups the user told
    /// apart from it.
    pub fn suggest_similar_clusters(
        &self,
        cluster_id: GroupId,
        min_similarity: f32,
        limit: usize,
    ) -> Vec<(GroupId, f32)> {
        let centroids = self.all_cluster_centroids();
        let Some(ref_centroid) = centroids.get(&cluster_id) else {
            return Vec::new();
        };
        let Some(this) = self.cluster(cluster_id) else {
            return Vec::new();
        };
        let faces: HashMap<FaceId, &FaceDetection> = self.detections.iter().map(|d| (d.id, d)).collect();
        let mut scored: Vec<(GroupId, f32)> = self
            .clusters
            .iter()
            .filter(|c| c.id != cluster_id && !c.ignored)
            .filter(|c| !crate::face_clustering::merge_is_ruled_out(this, c, &faces))
            .filter_map(|c| {
                let cent = centroids.get(&c.id)?;
                let sim = cosine_similarity(ref_centroid, cent);
                (sim >= min_similarity).then_some((c.id, sim))
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        scored.truncate(limit);
        scored
    }

    /// Re-group the faces of groups the user hasn't touched, with SwiftUI's pipeline.
    ///
    /// Eligible groups: unnamed, not hidden, not user-created, no rejected Known People, no
    /// "not the same person" marks, no confirmed or taken-out faces, and no face taken out of
    /// them. (Rust-only: SwiftUI has no re-cluster command.) Their faces are re-assigned to the
    /// other groups (average linkage, honoring the once-per-photo and taken-out rules) and the
    /// rest re-clustered. Group ids are kept for the new group that overlaps an old one most.
    /// Returns the number of groups after re-clustering that came from eligible faces.
    pub fn recluster_unnamed(&mut self, similarity_threshold: f32) -> usize {
        let threshold = clustering_distance_threshold(similarity_threshold);
        // Groups some face was taken out of: the user split them, so they stay as they are.
        let taken_out_of: HashSet<GroupId> = self
            .detections
            .iter()
            .flat_map(|d| d.rejected_cluster_ids.iter().copied())
            .collect();
        let eligible: Vec<GroupId> = self
            .clusters
            .iter()
            .filter(|c| {
                c.name.is_none()
                    && !c.ignored
                    && !c.user_created
                    && c.rejected_known_person_ids.is_empty()
                    && c.not_same_person_as_cluster_ids.is_empty()
                    && !taken_out_of.contains(&c.id)
                    && !c.face_ids.iter().any(|f| {
                        self.detections.iter().any(|d| {
                            d.id == *f && (d.confirmed_cluster_id == Some(c.id) || !d.rejected_cluster_ids.is_empty())
                        })
                    })
                    // Other groups pointing at this one keep it as is.
                    && !self
                        .clusters
                        .iter()
                        .any(|o| o.not_same_person_as_cluster_ids.contains(&c.id))
            })
            .map(|c| c.id)
            .collect();
        if eligible.is_empty() {
            return 0;
        }
        let eligible_set: HashSet<GroupId> = eligible.iter().copied().collect();
        let old_membership: HashMap<GroupId, HashSet<FaceId>> = self
            .clusters
            .iter()
            .filter(|c| eligible_set.contains(&c.id))
            .map(|c| (c.id, c.face_ids.iter().copied().collect()))
            .collect();
        let face_ids: Vec<FaceId> = self
            .clusters
            .iter()
            .filter(|c| eligible_set.contains(&c.id))
            .flat_map(|c| c.face_ids.iter().copied())
            .collect();
        self.clusters.retain(|c| !eligible_set.contains(&c.id));
        // Stable, deterministic input order: by photo, then left to right.
        let mut ordered = face_ids.clone();
        ordered.sort_by(|a, b| {
            let da = self.detections.iter().find(|d| d.id == *a);
            let db = self.detections.iter().find(|d| d.id == *b);
            match (da, db) {
                (Some(x), Some(y)) => x
                    .photo_name
                    .cmp(&y.photo_name)
                    .then_with(|| x.bbox.center_x().total_cmp(&y.bbox.center_x())),
                _ => std::cmp::Ordering::Equal,
            }
        });
        for d in &mut self.detections {
            if eligible_set.contains(&d.cluster_id) {
                d.cluster_id = FaceId::NIL;
            }
        }
        let created = crate::face_clustering::cluster_faces_with_algorithm(self, &ordered, threshold);
        // Keep old ids where a new group mostly continues an old one.
        let mut used: HashSet<GroupId> = HashSet::new();
        for gid in &created {
            let Some(pos) = self.clusters.iter().position(|c| c.id == *gid) else {
                continue;
            };
            let members: HashSet<FaceId> = self.clusters[pos].face_ids.iter().copied().collect();
            let best = old_membership
                .iter()
                .filter(|(old, _)| !used.contains(*old))
                .map(|(old, set)| (*old, set.intersection(&members).count()))
                .filter(|(_, n)| *n > 0)
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)));
            if let Some((old, _)) = best {
                used.insert(old);
                self.clusters[pos].id = old;
                for d in &mut self.detections {
                    if d.cluster_id == *gid {
                        d.cluster_id = old;
                    }
                }
            }
        }
        self.note_user_edit();
        created.len()
    }
}

/// `FaceGroup.inheritAppliedName(from:)`: keep the source's per-photo Person Shown records
/// whose name the surviving group also shows.
fn inherit_applied_name(target: &mut FaceCluster, source: &FaceCluster) {
    let Some(shown) = target.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let shown = shown.to_string();
    let Some(serde_json::Value::Object(src)) = source.extra.get("appliedPersonShownNames") else {
        return;
    };
    let src = src.clone();
    let entry = target
        .extra
        .entry("appliedPersonShownNames")
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if let serde_json::Value::Object(dst) = entry {
        for (photo, applied) in src {
            if applied.as_str() == Some(shown.as_str()) && !dst.contains_key(&photo) {
                dst.insert(photo, applied);
            }
        }
        if dst.is_empty() {
            target.extra.remove("appliedPersonShownNames");
        }
    }
}

/// Cross-platform neural face detector + identity embedder.
///
/// Detection precedence:
/// 1. **Apple Vision** (`VNDetectFaceLandmarksRequest`, eye centres for alignment) on macOS,
///    as in SwiftUI.
/// 2. **SCRFD-10G (`scrfd_10g_bnkps.onnx`)** via ONNX Runtime off macOS, once the user has
///    downloaded it — CNN detector with 5-point landmarks and an optional 3×2 tiled pass.
/// 3. **Hardened pure-Rust structural heuristic** fallback when no neural detector is available.
///
/// Identity embedding precedence:
/// 1. **AuraFace-v1** — SwiftUI's Core ML `AuraFaceR100.mlmodelc` on macOS when present, else
///    `glintr100.onnx` — 512-dim L2-normalized ArcFace embedding on canonical
///    112×112 eye-aligned crops (identical embedding space to upstream SwiftUI 3.0).
/// 2. **Legacy 64-dim spatial appearance descriptor** when AuraFace-v1 is not installed.
pub fn detect_faces_in_image_with_options(
    img: &DynamicImage,
    tiled: bool,
) -> Vec<DetectedFaceCandidate> {
    let max_dim = if tiled { 4096 } else { 2048 };
    let work: Cow<'_, DynamicImage> = if img.width().max(img.height()) > max_dim {
        Cow::Owned(img.thumbnail(max_dim, max_dim))
    } else {
        Cow::Borrowed(img)
    };
    let (w, h) = work.dimensions();
    if w < 24 || h < 24 {
        return Vec::new();
    }

    // Borrow RGB8 zero-copy when already RGB8, otherwise convert at most once across SCRFD + alignment
    let mut owned_rgb: Option<RgbImage> = None;
    // On macOS faces are found with Apple Vision, as in SwiftUI; SCRFD (InsightFace weights of
    // unclear licence) is used only elsewhere, and only once the user has downloaded it.
    let scrfd_dets = if crate::face_models::SCRFD_SUPPORTED
        && crate::face_models::is_model_installed(&crate::face_models::SCRFD_10G_SPEC)
    {
        let rgb_ref: &RgbImage = match work.as_rgb8() {
            Some(r) => r,
            None => owned_rgb.get_or_insert_with(|| work.to_rgb8()),
        };
        detect_faces_scrfd_rgb(rgb_ref, 0.50, tiled)
    } else {
        None
    };

    let raw_dets: Vec<RawFaceDetection> = if let Some(scrfd) = scrfd_dets {
        scrfd
    } else {
        #[cfg(target_os = "macos")]
        {
            match apple_vision::detect_faces_vision(&work, tiled) {
                Some(dets) => {
                    let min_confidence = FaceDetectionSettings::current().min_confidence;
                    dets.into_iter().filter(|d| d.confidence >= min_confidence).collect()
                }
                None => detect_faces_heuristic(&work)
                    .into_iter()
                    .map(|(b, c)| RawFaceDetection {
                        x: b.x,
                        y: b.y,
                        w: b.w,
                        h: b.h,
                        confidence: c,
                        landmarks: None,
                    })
                    .collect(),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            detect_faces_heuristic(&work)
                .into_iter()
                .map(|(b, c)| RawFaceDetection {
                    x: b.x,
                    y: b.y,
                    w: b.w,
                    h: b.h,
                    confidence: c,
                    landmarks: None,
                })
                .collect()
        }
    };

    if raw_dets.is_empty() {
        return Vec::new();
    }

    let filtered = nms_raw_detections(raw_dets, 0.45);
    let rgb: &RgbImage = match work.as_rgb8() {
        Some(r) => r,
        None => owned_rgb.get_or_insert_with(|| work.to_rgb8()),
    };
    let max_faces = if tiled { 48 } else { 32 };

    let mut results: Vec<DetectedFaceCandidate> = filtered
        .into_iter()
        .take(max_faces)
        .map(|raw| {
            let bbox = FaceBox {
                x: raw.x,
                y: raw.y,
                w: raw.w,
                h: raw.h,
            };
            let aligned = align_face_112(&rgb, (raw.x, raw.y, raw.w, raw.h), raw.landmarks);
            let face_px = (raw.w * w as f32).min(raw.h * h as f32);
            let quality_score = estimate_face_quality(&aligned, raw.confidence, face_px);

            let (embedding, embedding_version) =
                if let Some(arc_emb) = embed_face_auraface(&aligned) {
                    (arc_emb, EMBEDDING_VERSION_AURAFACE_V1)
                } else {
                    (
                        // The legacy descriptor was always taken from a portrait-padded
                        // box; keep that input so older legacy vectors stay comparable.
                        extract_face_embedding(&rgb, bbox.portrait_padded()),
                        EMBEDDING_VERSION_LEGACY,
                    )
                };

            DetectedFaceCandidate {
                bbox,
                confidence: raw.confidence,
                quality_score,
                landmarks: raw.landmarks,
                embedding,
                embedding_version,
                face_size: Some((raw.w * img.width() as f32).round() as i64),
                thumbnail_jpeg: crate::face_data_store::thumbnail_jpeg(&work, bbox, 120),
            }
        })
        .collect();

    results.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    results
}

/// Backwards-compatible wrapper returning `(FaceBox, confidence, embedding)` tuples.
pub fn detect_faces_in_image(img: &DynamicImage) -> Vec<(FaceBox, f32, Vec<f32>)> {
    detect_faces_in_image_with_options(img, false)
        .into_iter()
        .map(|c| (c.bbox, c.confidence, c.embedding))
        .collect()
}

#[allow(dead_code)]
fn box_iou(a: FaceBox, b: FaceBox) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    let inter = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    if inter <= 0.0 {
        return 0.0;
    }
    let union = (a.w * a.h + b.w * b.h - inter).max(1e-6);
    inter / union
}

#[allow(dead_code)]
fn nms_face_boxes(mut boxes: Vec<(FaceBox, f32)>, iou_thresh: f32) -> Vec<(FaceBox, f32)> {
    boxes.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut kept: Vec<(FaceBox, f32)> = Vec::with_capacity(boxes.len());
    for cand in boxes {
        if kept.iter().all(|(k, _)| box_iou(*k, cand.0) <= iou_thresh) {
            kept.push(cand);
        }
    }
    kept
}

/// Maps a Vision eye centre (face-box-relative, bottom-left origin) into full-image normalized
/// coordinates with a top-left origin, as SwiftUI's `computeEyeCenters` followed by its flip.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn vision_eye_to_image_point(
    box_x: f64,
    box_y: f64,
    box_w: f64,
    box_h: f64,
    eye_x: f64,
    eye_y: f64,
) -> (f32, f32) {
    let x = box_x + eye_x * box_w;
    let y = box_y + eye_y * box_h;
    (x as f32, (1.0 - y) as f32)
}

#[cfg(target_os = "macos")]
mod apple_vision {
    use super::vision_eye_to_image_point;
    use crate::face_models::{
        FaceLandmarks, RawFaceDetection, nms_raw_detections, raw_iou, tile_regions_3x2,
    };
    use image::DynamicImage;
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;

    type Id = *mut c_void;
    type Sel = *mut c_void;
    type Class = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Class;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGDataProviderCreateWithData(
            info: *mut c_void,
            data: *const u8,
            size: usize,
            release_data: *const c_void,
        ) -> *mut c_void;
        fn CGDataProviderRelease(provider: *mut c_void);
        fn CGImageCreate(
            width: usize,
            height: usize,
            bits_per_component: usize,
            bits_per_pixel: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
            provider: *mut c_void,
            decode: *const f64,
            should_interpolate: bool,
            intent: i32,
        ) -> *mut c_void;
        fn CGImageRelease(image: *mut c_void);
    }

    // Force-link Vision & Foundation so VNDetectFaceRectanglesRequest is registered at runtime.
    #[link(name = "Vision", kind = "framework")]
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    #[inline]
    unsafe fn sel(name: &CStr) -> Sel {
        unsafe { sel_registerName(name.as_ptr()) }
    }

    #[inline]
    unsafe fn msg_id(obj: Id, s: Sel) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_void(obj: Id, s: Sel) {
        let f: unsafe extern "C" fn(Id, Sel) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_usize(obj: Id, s: Sel) -> usize {
        let f: unsafe extern "C" fn(Id, Sel) -> usize =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_f32(obj: Id, s: Sel) -> f32 {
        let f: unsafe extern "C" fn(Id, Sel) -> f32 =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_cgrect(obj: Id, s: Sel) -> CGRect {
        #[cfg(target_arch = "aarch64")]
        {
            let f: unsafe extern "C" fn(Id, Sel) -> CGRect =
                unsafe { std::mem::transmute(objc_msgSend as *const ()) };
            unsafe { f(obj, s) }
        }
        #[cfg(target_arch = "x86_64")]
        {
            let mut rect = CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    width: 0.0,
                    height: 0.0,
                },
            };
            let f: unsafe extern "C" fn(*mut CGRect, Id, Sel) =
                unsafe { std::mem::transmute(objc_msgSend_stret as *const ()) };
            unsafe { f(&mut rect, obj, s) };
            rect
        }
    }

    /// Detect human faces using Apple Vision (`VNDetectFaceRectanglesRequest`), optionally with
    /// an overlapping 3×2 tile pass for dense group shots.
    pub fn detect_faces_vision(img: &DynamicImage, tiled: bool) -> Option<Vec<RawFaceDetection>> {
        let mut merged = detect_faces_vision_single(img)?;
        if tiled && img.width().max(img.height()) >= 1000 {
            let rgb = img.to_rgb8();
            let (iw, ih) = rgb.dimensions();
            for (tx0, ty0, tw, th) in tile_regions_3x2() {
                let px0 = (tx0 * iw as f32).floor() as u32;
                let py0 = (ty0 * ih as f32).floor() as u32;
                let rem_w = iw.saturating_sub(px0);
                let rem_h = ih.saturating_sub(py0);
                if rem_w < 32 || rem_h < 32 {
                    continue;
                }
                let pw = ((tw * iw as f32).ceil() as u32).clamp(32, rem_w);
                let ph = ((th * ih as f32).ceil() as u32).clamp(32, rem_h);
                let tile_img =
                    DynamicImage::ImageRgb8(image::imageops::crop_imm(&rgb, px0, py0, pw, ph).to_image());
                if let Some(tile_dets) = detect_faces_vision_single(&tile_img) {
                    for d in tile_dets {
                        let fx = (px0 as f32 + d.x * pw as f32) / iw as f32;
                        let fy = (py0 as f32 + d.y * ph as f32) / ih as f32;
                        let fw = (d.w * pw as f32) / iw as f32;
                        let fh = (d.h * ph as f32) / ih as f32;
                        let mapped = RawFaceDetection {
                            x: fx.clamp(0.0, 0.98),
                            y: fy.clamp(0.0, 0.98),
                            w: fw.clamp(0.01, 1.0 - fx.clamp(0.0, 0.98)),
                            h: fh.clamp(0.01, 1.0 - fy.clamp(0.0, 0.98)),
                            confidence: d.confidence,
                            landmarks: d.landmarks.map(|lm| {
                                let map_pt = |(lx, ly): (f32, f32)| {
                                    (
                                        (px0 as f32 + lx * pw as f32) / iw as f32,
                                        (py0 as f32 + ly * ph as f32) / ih as f32,
                                    )
                                };
                                FaceLandmarks {
                                    left_eye: map_pt(lm.left_eye),
                                    right_eye: map_pt(lm.right_eye),
                                    nose: None,
                                    left_mouth: None,
                                    right_mouth: None,
                                }
                            }),
                        };
                        if !merged.iter().any(|existing| raw_iou(*existing, mapped) >= 0.45) {
                            merged.push(mapped);
                        }
                    }
                }
            }
        }
        Some(nms_raw_detections(merged, 0.42))
    }

    /// Centroid of a Vision eye region's points (`computeEyeCenters` in SwiftUI), in
    /// face-box-relative coordinates with Vision's bottom-left origin.
    unsafe fn eye_region_centroid(face_landmarks: Id, region: &CStr) -> Option<(f64, f64)> {
        if face_landmarks.is_null() {
            return None;
        }
        unsafe {
            let region = msg_id(face_landmarks, sel(region));
            if region.is_null() {
                return None;
            }
            let count = msg_usize(region, sel(c"pointCount"));
            let points_fn: unsafe extern "C" fn(Id, Sel) -> *const CGPoint =
                std::mem::transmute(objc_msgSend as *const ());
            let points = points_fn(region, sel(c"normalizedPoints"));
            if count == 0 || points.is_null() {
                return None;
            }
            let points = std::slice::from_raw_parts(points, count);
            let (sx, sy) = points.iter().fold((0.0, 0.0), |(x, y), p| (x + p.x, y + p.y));
            Some((sx / count as f64, sy / count as f64))
        }
    }

    fn detect_faces_vision_single(img: &DynamicImage) -> Option<Vec<RawFaceDetection>> {
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        if w < 16 || h < 16 {
            return Some(Vec::new());
        }
        let bytes = rgba.as_raw();

        unsafe {
            let pool = objc_autoreleasePoolPush();
            let result = (|| -> Option<Vec<RawFaceDetection>> {
                // Landmarks (not just rectangles), as SwiftUI's `detectFaceLandmarks`: the eye centres
                // drive the ArcFace eye alignment, keeping both apps' embeddings in one space.
                let req_cls = objc_getClass(c"VNDetectFaceLandmarksRequest".as_ptr());
                let handler_cls = objc_getClass(c"VNImageRequestHandler".as_ptr());
                let array_cls = objc_getClass(c"NSArray".as_ptr());
                let dict_cls = objc_getClass(c"NSDictionary".as_ptr());
                if req_cls.is_null()
                    || handler_cls.is_null()
                    || array_cls.is_null()
                    || dict_cls.is_null()
                {
                    return None;
                }

                let color_space = CGColorSpaceCreateDeviceRGB();
                if color_space.is_null() {
                    return None;
                }
                let owned_bytes: Box<[u8]> = bytes.to_vec().into_boxed_slice();
                let owned_len = owned_bytes.len();
                let owned_ptr = Box::into_raw(owned_bytes);
                extern "C" fn release_boxed_rgba(
                    info: *mut c_void,
                    _data: *const c_void,
                    size: usize,
                ) {
                    if !info.is_null() {
                        unsafe {
                            let slice_ptr =
                                std::ptr::slice_from_raw_parts_mut(info as *mut u8, size);
                            drop(Box::from_raw(slice_ptr));
                        }
                    }
                }
                let provider = CGDataProviderCreateWithData(
                    owned_ptr as *mut u8 as *mut c_void,
                    owned_ptr as *const u8,
                    owned_len,
                    release_boxed_rgba as *const c_void,
                );
                if provider.is_null() {
                    drop(Box::from_raw(owned_ptr));
                    CGColorSpaceRelease(color_space);
                    return None;
                }
                // kCGImageAlphaNoneSkipLast (5) | kCGBitmapByteOrderDefault (0)
                let cg_image = CGImageCreate(
                    w as usize,
                    h as usize,
                    8,
                    32,
                    (w as usize) * 4,
                    color_space,
                    5,
                    provider,
                    ptr::null(),
                    false,
                    0,
                );
                CGDataProviderRelease(provider);
                CGColorSpaceRelease(color_space);
                if cg_image.is_null() {
                    return None;
                }

                let sel_alloc = sel(c"alloc");
                let sel_init = sel(c"init");
                let sel_release = sel(c"release");

                // request = [[VNDetectFaceLandmarksRequest alloc] init]
                let request = msg_id(msg_id(req_cls, sel_alloc), sel_init);
                if request.is_null() {
                    CGImageRelease(cg_image);
                    return None;
                }

                // options = [NSDictionary dictionary]
                let options = msg_id(dict_cls, sel(c"dictionary"));

                // handler = [[VNImageRequestHandler alloc] initWithCGImage:cg_image options:options]
                let handler_alloc = msg_id(handler_cls, sel_alloc);
                let init_cg: unsafe extern "C" fn(Id, Sel, *mut c_void, Id) -> Id =
                    std::mem::transmute(objc_msgSend as *const ());
                let handler = init_cg(
                    handler_alloc,
                    sel(c"initWithCGImage:options:"),
                    cg_image,
                    options,
                );
                if handler.is_null() {
                    msg_void(request, sel_release);
                    CGImageRelease(cg_image);
                    return None;
                }

                // req_array = [NSArray arrayWithObject:request]
                let array_with_obj: unsafe extern "C" fn(Id, Sel, Id) -> Id =
                    std::mem::transmute(objc_msgSend as *const ());
                let req_array = array_with_obj(array_cls, sel(c"arrayWithObject:"), request);

                // ok = [handler performRequests:req_array error:&err]
                // Objective-C BOOL is `i8` on x86_64; never transmute directly to Rust `bool`.
                let mut err: Id = ptr::null_mut();
                let perform_fn: unsafe extern "C" fn(Id, Sel, Id, *mut Id) -> i8 =
                    std::mem::transmute(objc_msgSend as *const ());
                let ok =
                    perform_fn(handler, sel(c"performRequests:error:"), req_array, &mut err) != 0;

                let mut out = Vec::new();
                if ok {
                    let results = msg_id(request, sel(c"results"));
                    if !results.is_null() {
                        let count = msg_usize(results, sel(c"count"));
                        let obj_at: unsafe extern "C" fn(Id, Sel, usize) -> Id =
                            std::mem::transmute(objc_msgSend as *const ());
                        let sel_obj_at = sel(c"objectAtIndex:");
                        let sel_bbox = sel(c"boundingBox");
                        let sel_conf = sel(c"confidence");

                        for i in 0..count {
                            let obs = obj_at(results, sel_obj_at, i);
                            if obs.is_null() {
                                continue;
                            }
                            let conf = msg_f32(obs, sel_conf);
                            if conf < 0.55 {
                                continue;
                            }
                            let rect = msg_cgrect(obs, sel_bbox);
                            let face_landmarks = msg_id(obs, sel(c"landmarks"));
                            let left_eye = eye_region_centroid(face_landmarks, c"leftEye");
                            let right_eye = eye_region_centroid(face_landmarks, c"rightEye");
                            // SwiftUI keeps only faces with at least one eye (or no landmarks).
                            if !face_landmarks.is_null() && left_eye.is_none() && right_eye.is_none() {
                                continue;
                            }
                            let rw = rect.size.width as f32;
                            let rh = rect.size.height as f32;
                            if rw < 0.015 || rh < 0.015 {
                                continue;
                            }
                            // Vision uses bottom-left normalized coordinates; convert to top-left.
                            // The tight `boundingBox` is stored as-is, like SwiftUI's `faceRect`:
                            // torso/jersey estimates and embedding crops assume it. Display crops
                            // add their own padding (`FaceBox::portrait_padded`).
                            let tight = super::tight_unit_box(
                                rect.origin.x as f32,
                                1.0 - (rect.origin.y as f32 + rh),
                                rw,
                                rh,
                            );

                            let landmarks = left_eye.zip(right_eye).map(|(l, r)| {
                                let to_image = |(px, py): (f64, f64)| {
                                    vision_eye_to_image_point(rect.origin.x, rect.origin.y, rect.size.width, rect.size.height, px, py)
                                };
                                FaceLandmarks {
                                    left_eye: to_image(l),
                                    right_eye: to_image(r),
                                    nose: None,
                                    left_mouth: None,
                                    right_mouth: None,
                                }
                            });
                            out.push(RawFaceDetection {
                                x: tight.x,
                                y: tight.y,
                                w: tight.w,
                                h: tight.h,
                                confidence: conf.clamp(0.1, 0.99),
                                landmarks,
                            });
                        }
                    }
                }

                msg_void(handler, sel_release);
                msg_void(request, sel_release);
                CGImageRelease(cg_image);

                if ok { Some(out) } else { None }
            })();
            objc_autoreleasePoolPop(pool);
            result
        }
    }
}

/// Hardened pure-Rust structural face detector fallback (used on Linux or if Vision fails).
fn detect_faces_heuristic(img: &DynamicImage) -> Vec<(FaceBox, f32)> {
    let small = img.thumbnail(360, 360).to_rgb8();
    let (w, h) = small.dimensions();
    if w < 24 || h < 24 {
        return Vec::new();
    }

    let w_us = w as usize;
    let h_us = h as usize;
    let raw = small.as_raw();

    // 1. Tight skin-likelihood mask in YCbCr + RGB domain
    let mut mask = vec![false; w_us * h_us];
    let mut luma = vec![0.0f32; w_us * h_us];
    for y in 0..h_us {
        for x in 0..w_us {
            let idx = (y * w_us + x) * 3;
            let r = raw[idx] as f32;
            let g = raw[idx + 1] as f32;
            let b = raw[idx + 2] as f32;

            let y_val = 0.299 * r + 0.587 * g + 0.114 * b;
            let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
            let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
            luma[y * w_us + x] = y_val / 255.0;

            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let is_skin = y_val > 55.0
                && y_val < 245.0
                && (80.0..=125.0).contains(&cb)
                && (135.0..=173.0).contains(&cr)
                && r > g
                && g > b
                && (r - g) > 10.0
                && (max_c - min_c) > 18.0;
            mask[y * w_us + x] = is_skin;
        }
    }

    // 2. 3x3 morphological cleanup
    let mut clean = vec![false; w_us * h_us];
    for y in 1..h_us - 1 {
        for x in 1..w_us - 1 {
            let mut count = 0u8;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    if mask[((y as i32 + dy) as usize) * w_us + (x as i32 + dx) as usize] {
                        count += 1;
                    }
                }
            }
            clean[y * w_us + x] = count >= 5;
        }
    }

    // 3. Connected components (4-connected BFS) + facial-feature zone verification
    let mut visited = vec![false; w_us * h_us];
    let mut results = Vec::new();
    let min_area = ((w_us * h_us) as f32 * 0.008).max(180.0) as usize;
    let max_area = ((w_us * h_us) as f32 * 0.30) as usize;
    let mut queue = Vec::with_capacity(256);

    for start_y in 1..h_us - 1 {
        for start_x in 1..w_us - 1 {
            let s_idx = start_y * w_us + start_x;
            if !clean[s_idx] || visited[s_idx] {
                continue;
            }
            visited[s_idx] = true;
            queue.clear();
            queue.push((start_x, start_y));
            let mut head = 0usize;

            let mut min_x = start_x;
            let mut max_x = start_x;
            let mut min_y = start_y;
            let mut max_y = start_y;

            while head < queue.len() {
                let (cx, cy) = queue[head];
                head += 1;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);

                for (nx, ny) in [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ] {
                    if nx < w_us && ny < h_us {
                        let n_idx = ny * w_us + nx;
                        if clean[n_idx] && !visited[n_idx] {
                            visited[n_idx] = true;
                            queue.push((nx, ny));
                        }
                    }
                }
            }

            let area = queue.len();
            if area < min_area || area > max_area {
                continue;
            }

            let bw = (max_x - min_x + 1) as f32;
            let bh = (max_y - min_y + 1) as f32;
            if bw < 14.0 || bh < 16.0 {
                continue;
            }
            let aspect = bw / bh.max(1.0);
            let fill_ratio = area as f32 / (bw * bh).max(1.0);

            if !(0.55..=1.28).contains(&aspect) || !(0.46..=0.96).contains(&fill_ratio) {
                continue;
            }

            let face_h = if bh > bw * 1.35 { bw * 1.25 } else { bh };
            let fy0 = min_y;
            let fy1 = (min_y as f32 + face_h).min((h_us - 1) as f32) as usize;

            let (symmetry, variance, edge_density, eye_band_contrast) =
                facial_structure_score(&luma, w_us, min_x, fy0, max_x, fy1);
            // Reject uniform walls/wood/arms/paper: require real eye-socket contrast, edges, and symmetry
            if variance < 0.008
                || symmetry < 0.56
                || edge_density < 0.032
                || eye_band_contrast < 0.025
            {
                continue;
            }

            // The tight skin-blob box, like Vision's `boundingBox` (no portrait padding).
            let bbox = tight_unit_box(
                min_x as f32 / w as f32,
                fy0 as f32 / h as f32,
                (max_x - min_x + 1) as f32 / w as f32,
                (fy1 - fy0 + 1) as f32 / h as f32,
            );
            let confidence = (0.35 * symmetry
                + 0.25 * fill_ratio
                + 0.20 * (variance * 20.0).min(1.0)
                + 0.20 * (eye_band_contrast * 8.0).min(1.0))
            .clamp(0.1, 0.99);
            results.push((bbox, confidence));
        }
    }

    results.sort_by(|a, b| b.1.total_cmp(&a.1));
    results.truncate(12);
    results
}

/// Crop a 96x96 avatar `RenderImage` for a detected face from an already-loaded image.
pub fn crop_face_avatar(img: &DynamicImage, bbox: FaceBox) -> Option<Arc<RenderImage>> {
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 {
        return None;
    }
    // Stored boxes are tight (SwiftUI `faceRect`); frame the avatar like a portrait.
    let bbox = bbox.portrait_padded();
    let x = (bbox.x * iw as f32).round().clamp(0.0, (iw - 1) as f32) as u32;
    let y = (bbox.y * ih as f32).round().clamp(0.0, (ih - 1) as f32) as u32;
    let max_w = (iw - x).max(1) as f32;
    let max_h = (ih - y).max(1) as f32;
    let min_w = 8.0f32.min(max_w);
    let min_h = 8.0f32.min(max_h);
    let w = (bbox.w * iw as f32).round().clamp(min_w, max_w) as u32;
    let h = (bbox.h * ih as f32).round().clamp(min_h, max_h) as u32;
    let cropped = img.crop_imm(x, y, w, h).resize_to_fill(
        88,
        88,
        image::imageops::FilterType::Triangle,
    );
    let (cw, ch, bgra) = crate::decoder::dynamic_to_bgra8(&cropped);
    bgra8_to_render_image(cw, ch, bgra).map(Arc::new)
}

fn facial_structure_score(
    luma: &[f32],
    stride: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> (f32, f32, f32, f32) {
    let bw = x1.saturating_sub(x0).max(1);
    let bh = y1.saturating_sub(y0).max(1);

    let mut sum = 0.0f32;
    let mut sum_sq = 0.0f32;
    let mut count = 0.0f32;
    let mut sym_diff = 0.0f32;
    let mut sym_count = 0.0f32;
    let mut grad_sum = 0.0f32;
    let mut grad_count = 0.0f32;

    // Band luminance averages: forehead (0.08..0.25), eye sockets (0.25..0.48), cheeks (0.48..0.68)
    let mut forehead_sum = 0.0f32;
    let mut forehead_n = 0.0f32;
    let mut eye_sum = 0.0f32;
    let mut eye_n = 0.0f32;
    let mut cheek_sum = 0.0f32;
    let mut cheek_n = 0.0f32;

    for y in y0..=y1 {
        let row = y * stride;
        let ry = (y - y0) as f32 / bh as f32;
        for x in x0..=x1 {
            let v = luma[row + x];
            let rx = (x - x0) as f32 / bw as f32;
            sum += v;
            sum_sq += v * v;
            count += 1.0;

            if x - x0 < bw / 2 {
                let mirror_x = x1.saturating_sub(x - x0);
                sym_diff += (v - luma[row + mirror_x]).abs();
                sym_count += 1.0;
            }
            if x < x1 && y < y1 {
                let gx = (luma[row + x + 1] - v).abs();
                let gy = (luma[row + stride + x] - v).abs();
                grad_sum += gx + gy;
                grad_count += 1.0;
            }
            // Central 70% horizontally avoids background bleed along edges
            if (0.15..=0.85).contains(&rx) {
                if (0.08..0.25).contains(&ry) {
                    forehead_sum += v;
                    forehead_n += 1.0;
                } else if (0.25..0.48).contains(&ry) {
                    eye_sum += v;
                    eye_n += 1.0;
                } else if (0.48..0.68).contains(&ry) {
                    cheek_sum += v;
                    cheek_n += 1.0;
                }
            }
        }
    }

    let mean = sum / count.max(1.0);
    let variance = (sum_sq / count.max(1.0) - mean * mean).max(0.0);
    let symmetry = (1.0 - (sym_diff / sym_count.max(1.0)) * 2.0).clamp(0.0, 1.0);
    let edge_density = grad_sum / grad_count.max(1.0);

    let forehead_mean = forehead_sum / forehead_n.max(1.0);
    let eye_mean = eye_sum / eye_n.max(1.0);
    let cheek_mean = cheek_sum / cheek_n.max(1.0);
    // Real faces have darker eye sockets relative to forehead/cheeks
    let eye_band_contrast = ((forehead_mean.max(cheek_mean)) - eye_mean).max(0.0);

    (symmetry, variance, edge_density, eye_band_contrast)
}

/// Extract a 64-dimensional L2-normalized spatial appearance descriptor from a face crop
/// (4x4 grid × [mean_luma, horiz_grad, vert_grad, chroma_rg]).
fn extract_face_embedding(img: &image::RgbImage, bbox: FaceBox) -> Vec<f32> {
    let (iw, ih) = img.dimensions();
    let x0 = (bbox.x * iw as f32).clamp(0.0, (iw - 1) as f32) as usize;
    let y0 = (bbox.y * ih as f32).clamp(0.0, (ih - 1) as f32) as usize;
    let bw = ((bbox.w * iw as f32) as usize).max(4).min(iw as usize - x0);
    let bh = ((bbox.h * ih as f32) as usize).max(4).min(ih as usize - y0);

    let mut feat = vec![0.0f32; 64];
    let raw = img.as_raw();
    let stride = iw as usize;

    for gy in 0..4usize {
        let cy0 = y0 + (gy * bh) / 4;
        let cy1 = (y0 + ((gy + 1) * bh) / 4).max(cy0 + 1).min(ih as usize);
        for gx in 0..4usize {
            let cx0 = x0 + (gx * bw) / 4;
            let cx1 = (x0 + ((gx + 1) * bw) / 4).max(cx0 + 1).min(iw as usize);

            let mut luma_sum = 0.0f32;
            let mut gx_sum = 0.0f32;
            let mut gy_sum = 0.0f32;
            let mut rg_sum = 0.0f32;
            let mut n = 0.0f32;

            for y in cy0..cy1 {
                for x in cx0..cx1 {
                    let i = (y * stride + x) * 3;
                    let r = raw[i] as f32 / 255.0;
                    let g = raw[i + 1] as f32 / 255.0;
                    let b = raw[i + 2] as f32 / 255.0;
                    let l = 0.299 * r + 0.587 * g + 0.114 * b;

                    let nx = (x + 1).min(iw as usize - 1);
                    let ny = (y + 1).min(ih as usize - 1);
                    let ix = (y * stride + nx) * 3;
                    let iy = (ny * stride + x) * 3;
                    let lx = (0.299 * raw[ix] as f32
                        + 0.587 * raw[ix + 1] as f32
                        + 0.114 * raw[ix + 2] as f32)
                        / 255.0;
                    let ly = (0.299 * raw[iy] as f32
                        + 0.587 * raw[iy + 1] as f32
                        + 0.114 * raw[iy + 2] as f32)
                        / 255.0;

                    luma_sum += l;
                    gx_sum += (lx - l).abs();
                    gy_sum += (ly - l).abs();
                    rg_sum += r - b;
                    n += 1.0;
                }
            }

            let inv = 1.0 / n.max(1.0);
            let slot = (gy * 4 + gx) * 4;
            feat[slot] = luma_sum * inv;
            feat[slot + 1] = gx_sum * inv * 4.0;
            feat[slot + 2] = gy_sum * inv * 4.0;
            feat[slot + 3] = rg_sum * inv;
        }
    }

    // Zero-mean luma component across the 16 cells for lighting invariance
    let mean_l: f32 = (0..16).map(|i| feat[i * 4]).sum::<f32>() / 16.0;
    for i in 0..16 {
        feat[i * 4] -= mean_l;
    }

    normalize_vec(&mut feat);
    feat
}

fn face_box_iou(a: FaceBox, b: FaceBox) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    let inter_w = (x1 - x0).max(0.0);
    let inter_h = (y1 - y0).max(0.0);
    let inter = inter_w * inter_h;
    let union = (a.w * a.h) + (b.w * b.h) - inter;
    if union <= 1e-6 {
        0.0
    } else {
        inter / union
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na2 = 0.0f32;
    let mut nb2 = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na2 += x * x;
        nb2 += y * y;
    }
    let denom = (na2 * nb2).sqrt();
    if denom < 1e-12 {
        0.0
    } else {
        dot / denom
    }
}

fn normalize_vec(v: &mut [f32]) {
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

#[cfg(test)]
mod tests {
    //! Edit semantics ported from SwiftUI `FaceRecognitionViewModel` (and its tests).
    use super::*;

    fn unit(deg: f32) -> Vec<f32> {
        let r = deg.to_radians();
        vec![r.cos(), r.sin(), 0.0, 0.0]
    }

    fn bx(x: f32) -> FaceBox {
        FaceBox { x, y: 0.2, w: 0.1, h: 0.1 }
    }

    fn cand(x: f32, deg: f32, q: f32) -> DetectedFaceCandidate {
        DetectedFaceCandidate {
            bbox: bx(x),
            confidence: 0.9,
            quality_score: q,
            landmarks: None,
            embedding: unit(deg),
            embedding_version: EMBEDDING_VERSION_LEGACY,
            face_size: Some(120),
            thumbnail_jpeg: None,
        }
    }

    fn group_of(db: &FaceDatabase, face: FaceId) -> GroupId {
        db.detection(face).unwrap().cluster_id
    }

    #[test]
    fn scan_groups_faces_and_orders_names_left_to_right() {
        let mut db = FaceDatabase::new();
        db.merge_photo_candidates("a.jpg", vec![cand(0.6, 0.0, 0.9), cand(0.1, 90.0, 0.9)], 0.8);
        db.merge_photo_candidates("b.jpg", vec![cand(0.3, 3.0, 0.9)], 0.8);
        assert_eq!(db.detections.len(), 3);
        let ola_face = db.detections.iter().find(|d| d.photo_name == "a.jpg" && d.bbox.x > 0.5).unwrap().id;
        let kari_face = db.detections.iter().find(|d| d.photo_name == "a.jpg" && d.bbox.x < 0.5).unwrap().id;
        let b_face = db.detections.iter().find(|d| d.photo_name == "b.jpg").unwrap().id;
        assert_eq!(group_of(&db, ola_face), group_of(&db, b_face));
        assert_ne!(group_of(&db, ola_face), group_of(&db, kari_face));
        let ola = group_of(&db, ola_face);
        let kari = group_of(&db, kari_face);
        db.rename_cluster(ola, " Ola ");
        db.rename_cluster(kari, "Kari");
        assert_eq!(db.named_persons_left_to_right("a.jpg"), vec!["Kari".to_string(), "Ola".to_string()]);
        // Rescanning the same photo doesn't duplicate faces.
        assert_eq!(db.merge_photo_candidates("a.jpg", vec![cand(0.6, 0.0, 0.9)], 0.8), 0);
    }

    #[test]
    fn typed_rename_never_merges_and_tracks_known_people_link() {
        let mut db = FaceDatabase::new();
        db.merge_photo_candidates("a.jpg", vec![cand(0.1, 0.0, 0.9)], 0.8);
        db.merge_photo_candidates("b.jpg", vec![cand(0.1, 90.0, 0.9)], 0.8);
        let (g1, g2) = (db.clusters[0].id, db.clusters[1].id);
        let person = FaceId::new();
        db.name_group(g1, "Ola", Some(person));
        db.clusters[0].auto_named_from_known_people = true;
        // Same name typed on another group: two groups named Ola, no merge.
        assert_eq!(db.rename_cluster(g2, "ola"), g2);
        assert_eq!(db.clusters.len(), 2);
        // Committing the unchanged name keeps the link and the auto flag.
        db.name_group(g1, "Ola", None);
        assert_eq!(db.cluster(g1).unwrap().known_person_id, Some(person));
        assert!(db.cluster(g1).unwrap().auto_named_from_known_people);
        // A different typed name drops both.
        db.name_group(g1, "Ola N", None);
        let c = db.cluster(g1).unwrap();
        assert_eq!(c.known_person_id, None);
        assert!(!c.auto_named_from_known_people);
        // Empty name unnames.
        db.rename_cluster(g1, "  ");
        assert!(db.cluster(g1).unwrap().name.is_none());
    }

    #[test]
    fn moving_faces_records_rejections_and_confirmations() {
        let mut db = FaceDatabase::new();
        for (i, p) in ["a.jpg", "b.jpg", "c.jpg"].iter().enumerate() {
            db.merge_photo_candidates(p, vec![cand(0.1, i as f32, 0.9)], 0.8);
        }
        db.merge_photo_candidates("d.jpg", vec![cand(0.1, 90.0, 0.9)], 0.8);
        let big = db.clusters.iter().find(|c| c.face_ids.len() == 3).unwrap().id;
        let other = db.clusters.iter().find(|c| c.face_ids.len() == 1).unwrap().id;
        let moved = db.cluster(big).unwrap().face_ids[0];
        let rev = db.user_edit_revision;
        assert_eq!(db.move_detections_to_cluster(&[moved], other), 1);
        assert_ne!(db.user_edit_revision, rev);
        let d = db.detection(moved).unwrap();
        assert!(d.has_rejected(big));
        assert_eq!(d.confirmed_cluster_id, Some(other));
        // Moving back clears that rejection.
        db.move_detections_to_cluster(&[moved], big);
        let d = db.detection(moved).unwrap();
        assert!(!d.has_rejected(big));
        assert!(d.has_rejected(other));

        // Move to Unmatched: a new non-user-created singleton.
        db.move_to_unmatched(&[moved]);
        let g = group_of(&db, moved);
        let single = db.cluster(g).unwrap();
        assert!(single.name.is_none() && !single.user_created && single.face_ids.len() == 1);
        assert!(db.detection(moved).unwrap().has_rejected(big));

        // New group: user-created, after the source group.
        let f2 = db.cluster(big).unwrap().face_ids[0];
        let ng = db.create_new_group(&[f2]).unwrap();
        let c = db.cluster(ng).unwrap();
        assert!(c.user_created);
        let big_pos = db.clusters.iter().position(|c| c.id == big).unwrap();
        assert_eq!(db.clusters[big_pos + 1].id, ng);
    }

    #[test]
    fn merge_carries_user_answers_and_delete_prunes_groups() {
        let mut db = FaceDatabase::new();
        db.merge_photo_candidates("a.jpg", vec![cand(0.1, 0.0, 0.9)], 0.8);
        db.merge_photo_candidates("b.jpg", vec![cand(0.1, 90.0, 0.9)], 0.8);
        db.merge_photo_candidates("c.jpg", vec![cand(0.1, 180.0, 0.9)], 0.8);
        let (src, dst, third) = (db.clusters[0].id, db.clusters[1].id, db.clusters[2].id);
        let (p1, p2) = (FaceId::new(), FaceId::new());
        db.name_group(dst, "Ola", Some(p1));
        db.clusters[0].rejected_known_person_ids = vec![p1, p2];
        db.mark_not_same_person(src, third);
        db.merge_clusters(src, dst);
        let c = db.cluster(dst).unwrap();
        assert_eq!(c.face_ids.len(), 2);
        assert_eq!(c.rejected_known_person_ids, vec![p2], "the target's own person is not rejected");
        assert!(c.not_same_person_as_cluster_ids.contains(&third));
        assert_eq!(c.name.as_deref(), Some("Ola"));

        let f = c.face_ids[0];
        assert_eq!(db.delete_detections(&[f]), 1);
        assert!(db.pending_thumbnail_deletions.contains(&f));
        assert!(db.delete_cluster(third));
        assert!(db.cluster(third).is_none());
    }

    #[test]
    fn confirm_matches_and_recluster_keep_user_decisions() {
        let mut db = FaceDatabase::new();
        for (i, p) in ["a.jpg", "b.jpg"].iter().enumerate() {
            db.merge_photo_candidates(p, vec![cand(0.1, i as f32, 0.9)], 0.8);
        }
        db.merge_photo_candidates("c.jpg", vec![cand(0.1, 90.0, 0.9)], 0.8);
        db.merge_photo_candidates("d.jpg", vec![cand(0.1, 92.0, 0.9)], 0.8);
        let pair = db.clusters.iter().find(|c| c.face_ids.len() == 2).unwrap().id;
        let face = db.cluster(pair).unwrap().face_ids[0];
        assert!(db.confirm_matches(&[face]));
        assert_eq!(db.detection(face).unwrap().confirmed_cluster_id, Some(pair));
        // Split the second pair apart by hand; the split face must stay out after recluster.
        let other_pair = db.clusters.iter().find(|c| c.id != pair).unwrap().id;
        let taken = db.cluster(other_pair).unwrap().face_ids[1];
        db.move_to_unmatched(&[taken]);
        db.recluster_unnamed(0.8);
        assert!(db.cluster(pair).is_some(), "a group with a confirmed face is untouched");
        let remaining = db.detection(taken).unwrap().cluster_id;
        assert_ne!(remaining, other_pair);
        assert_ne!(
            db.cluster(remaining).unwrap().face_ids.len(),
            2,
            "taken-out face does not rejoin its old group"
        );
    }

    #[test]
    fn separate_groups_split_unmatched_and_ungroup_all() {
        let mut db = FaceDatabase::new();
        for (i, p) in ["a.jpg", "b.jpg", "c.jpg"].iter().enumerate() {
            db.merge_photo_candidates(p, vec![cand(0.1, i as f32, 0.9)], 0.8);
        }
        db.merge_photo_candidates("d.jpg", vec![cand(0.1, 90.0, 0.9)], 0.8);
        let big = db.clusters.iter().find(|c| c.face_ids.len() == 3).unwrap().id;
        db.rename_cluster(big, "Ola");
        let faces = db.cluster(big).unwrap().face_ids.clone();

        // Add 2 to Separate Groups: two new user-created singletons, rejections noted.
        let made = db.create_separate_groups(&faces[1..]);
        assert_eq!(made.len(), 2);
        for (g, f) in made.iter().zip(&faces[1..]) {
            let c = db.cluster(*g).unwrap();
            assert!(c.user_created && c.face_ids == vec![*f]);
            assert!(db.detection(*f).unwrap().has_rejected(big));
        }

        // Add All Faces to Separate Groups flips only the auto-made unnamed singletons.
        let lone = db.clusters.iter().find(|c| c.face_ids.len() == 1 && !c.user_created && c.name.is_none());
        let lone = lone.unwrap().id;
        assert!(db.split_all_unmatched_into_groups());
        assert!(db.cluster(lone).unwrap().user_created);
        assert!(!db.split_all_unmatched_into_groups());

        // Ungroup All: the first face stays, unnamed; the rest become Unmatched singletons.
        db.move_detections_to_cluster(&faces[1..], big);
        db.set_representative_face(big, faces[2]);
        assert!(db.ungroup_multiple(&[big]));
        let c = db.cluster(big).unwrap();
        assert_eq!(c.face_ids, vec![faces[0]]);
        assert!(c.name.is_none() && !c.user_created);
        assert_eq!(c.representative_face_id, Some(faces[0]));
        for f in &faces[1..] {
            let g = db.cluster(group_of(&db, *f)).unwrap();
            assert!(g.face_ids.len() == 1 && !g.user_created && g.name.is_none());
        }
        assert!(!db.ungroup_multiple(&[big]));
    }

    #[test]
    fn detector_boxes_are_stored_tight_and_padded_only_for_display() {
        // A tight Vision-sized box stays exactly as given (clamped into the image).
        let tight = tight_unit_box(0.40, 0.30, 0.10, 0.12);
        assert!((tight.x - 0.40).abs() < 1e-6 && (tight.w - 0.10).abs() < 1e-6);
        assert!((tight.y - 0.30).abs() < 1e-6 && (tight.h - 0.12).abs() < 1e-6);
        let clamped = tight_unit_box(-0.05, 0.95, 0.2, 0.2);
        assert_eq!(clamped.x, 0.0);
        assert!((clamped.y + clamped.h - 1.0).abs() < 1e-6);

        // Display framing adds room around it, more above than below.
        let padded = tight.portrait_padded();
        assert!((padded.x - (0.40 - 0.10 * PORTRAIT_PAD_X)).abs() < 1e-6);
        assert!((padded.w - 0.10 * (1.0 + 2.0 * PORTRAIT_PAD_X)).abs() < 1e-6);
        assert!((padded.y - (0.30 - 0.12 * PORTRAIT_PAD_TOP)).abs() < 1e-6);
        let bottom = padded.y + padded.h;
        assert!((bottom - (0.42 + 0.12 * PORTRAIT_PAD_BOTTOM)).abs() < 1e-6);

        // Padding never leaves the image.
        let edge = FaceBox { x: 0.0, y: 0.0, w: 0.2, h: 0.2 }.portrait_padded();
        assert_eq!((edge.x, edge.y), (0.0, 0.0));
        let far = FaceBox { x: 0.9, y: 0.9, w: 0.1, h: 0.1 }.portrait_padded();
        assert!(far.x + far.w <= 1.0 + 1e-6 && far.y + far.h <= 1.0 + 1e-6);

        // Round trip through SwiftUI's Vision rect keeps the tight box.
        let rect = crate::face_data_store::face_box_to_rect(tight);
        let back = crate::face_data_store::rect_to_face_box(rect);
        assert!((back.y - tight.y).abs() < 1e-6 && (back.h - tight.h).abs() < 1e-6);
    }
}

