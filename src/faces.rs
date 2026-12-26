use crate::decoder::bgra8_to_render_image;
use crate::face_models::{
    EMBEDDING_VERSION_AURAFACE_V1, EMBEDDING_VERSION_LEGACY, FaceLandmarks, RawFaceDetection,
    align_face_112, detect_faces_scrfd_rgb, embed_face_auraface, estimate_face_quality,
    nms_raw_detections,
};
use gpui::RenderImage;
use image::{DynamicImage, GenericImageView, RgbImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Default ArcFace cosine similarity threshold (`1.0 - 0.70 = 0.30`, matching upstream SwiftUI
/// `FaceRecognitionDefaults.clusteringThreshold = 0.70` cosine distance).
#[allow(dead_code)]
pub const AURAFACE_DEFAULT_SIMILARITY_THRESHOLD: f32 = 0.30;

/// Minimum similarity gap between the best and second-best Known People match to prevent
/// ambiguous auto-naming (matching SwiftUI `FaceRecognitionDefaults.knownPeopleMinConfidenceGap`).
pub const KNOWN_PEOPLE_MIN_SIMILARITY_GAP: f32 = 0.04;

/// Map a user's stored similarity threshold into the active embedding space:
/// - In AuraFace-v1 512-d ArcFace space, similarity `0.24..0.38` (distance `0.62..0.76`) cleanly
///   separates identities; legacy `0.72..0.88` presets map smoothly onto `0.24..0.38`.
/// - In legacy 64-d appearance space, uses `0.60..0.95` directly.
pub fn effective_similarity_threshold(user_threshold: f32, is_auraface: bool) -> f32 {
    if is_auraface {
        if user_threshold <= 0.55 {
            user_threshold.clamp(0.18, 0.55)
        } else {
            // Map legacy [0.72, 0.88] -> ArcFace [0.24, 0.38] (with 0.80 -> 0.31)
            let t = ((user_threshold - 0.72) / (0.88 - 0.72)).clamp(0.0, 1.0);
            0.24 + t * (0.38 - 0.24)
        }
    } else if user_threshold <= 0.55 {
        let t = ((user_threshold - 0.24) / (0.38 - 0.24)).clamp(0.0, 1.0);
        0.72 + t * (0.88 - 0.72)
    } else {
        user_threshold.clamp(0.60, 0.95)
    }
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
}

/// Per-folder face-database I/O lock so background face-scan persistence and live face-group
/// edits / metadata-apply saves never race on `<folder>/.face_data/faces.json`.
fn folder_face_locks() -> &'static Mutex<HashMap<PathBuf, Arc<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn with_folder_face_lock<T>(folder: &Path, f: impl FnOnce() -> T) -> T {
    let key = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let lock = {
        let mut map = folder_face_locks().lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    };
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    f()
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
}

/// A single detected face inside a photo.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FaceDetection {
    pub id: u64,
    pub photo_name: String,
    pub bbox: FaceBox,
    pub confidence: f32,
    pub quality_score: f32,
    pub landmarks: Option<FaceLandmarks>,
    pub embedding: Vec<f32>,
    pub cluster_id: u64,
}

impl Default for FaceDetection {
    fn default() -> Self {
        Self {
            id: 0,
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
            cluster_id: 0,
        }
    }
}

/// A cluster of visually similar faces representing one person across a folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceCluster {
    pub id: u64,
    pub name: Option<String>,
    pub face_ids: Vec<u64>,
    pub ignored: bool,
    #[serde(default)]
    pub representative_face_id: Option<u64>,
}

/// Folder-local face database persisted in `<folder>/.face_data/faces.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FaceDatabase {
    pub version: u32,
    /// Embedding space version (`1` = legacy 64-d, `3` = AuraFace-v1 512-d ArcFace).
    pub embedding_version: u32,
    pub next_id: u64,
    pub detections: Vec<FaceDetection>,
    pub clusters: Vec<FaceCluster>,
    /// Filenames that completed face detection successfully (failed decodes are excluded so
    /// incremental rescans retry them automatically).
    pub scanned_photos: HashSet<String>,
    /// Filenames whose last face-detection attempt failed to decode.
    pub failed_photos: HashSet<String>,
}

impl FaceDatabase {
    pub fn new() -> Self {
        Self {
            version: 1,
            embedding_version: EMBEDDING_VERSION_LEGACY,
            next_id: 1,
            detections: Vec::new(),
            clusters: Vec::new(),
            scanned_photos: HashSet::new(),
            failed_photos: HashSet::new(),
        }
    }

    pub fn is_auraface_space(&self) -> bool {
        self.embedding_version >= EMBEDDING_VERSION_AURAFACE_V1
            || self.detections.iter().any(|d| d.embedding.len() >= 256)
    }

    pub fn db_path(folder: &Path) -> PathBuf {
        folder.join(".face_data").join("faces.json")
    }

    pub fn load(folder: &Path) -> Option<Self> {
        with_folder_face_lock(folder, || {
            let path = Self::db_path(folder);
            let text = std::fs::read_to_string(path).ok()?;
            serde_json::from_str(&text).ok()
        })
    }

    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        with_folder_face_lock(folder, || {
            let dir = folder.join(".face_data");
            std::fs::create_dir_all(&dir)?;
            let json = serde_json::to_string_pretty(self)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
            crate::metadata::jpeg::atomic_write(&dir.join("faces.json"), json.as_bytes())
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
        })
    }

    /// Return the subset of `entries` not yet successfully scanned (always retrying previously
    /// failed photos unless `force_full` is set, in which case all photos are returned).
    pub fn photos_needing_scan(
        &self,
        entries: &[(PathBuf, String)],
        force_full: bool,
    ) -> Vec<(PathBuf, String)> {
        if force_full || self.scanned_photos.is_empty() {
            return entries.to_vec();
        }
        entries
            .iter()
            .filter(|(_, name)| !self.scanned_photos.contains(name))
            .cloned()
            .collect()
    }

    /// Record a decode/detection failure for `photo_name`, keeping it eligible for future
    /// incremental scans instead of falsely marking it complete.
    pub fn record_scan_failure(&mut self, photo_name: &str) {
        self.scanned_photos.remove(photo_name);
        self.failed_photos.insert(photo_name.to_string());
    }

    /// Incrementally merge newly detected faces for a single photo into `self` while preserving
    /// all live user edits (renames, merges, splits, manual boxes, ignored flags).
    /// Returns the number of newly added face detections.
    #[allow(dead_code)]
    pub fn merge_photo_detections(
        &mut self,
        photo_name: &str,
        candidates: Vec<(FaceBox, f32, Vec<f32>)>,
        similarity_threshold: f32,
        known_people: Option<&KnownPeopleDatabase>,
    ) -> usize {
        let enriched = candidates
            .into_iter()
            .map(|(bbox, confidence, embedding)| {
                let embedding_version = if embedding.len() >= 256 {
                    EMBEDDING_VERSION_AURAFACE_V1
                } else {
                    EMBEDDING_VERSION_LEGACY
                };
                DetectedFaceCandidate {
                    bbox,
                    confidence,
                    quality_score: confidence,
                    landmarks: None,
                    embedding,
                    embedding_version,
                }
            })
            .collect();
        self.merge_photo_candidates(photo_name, enriched, similarity_threshold, known_people)
    }

    /// Incrementally merge enriched face candidates (with quality scores & 5-pt landmarks) into `self`.
    pub fn merge_photo_candidates(
        &mut self,
        photo_name: &str,
        candidates: Vec<DetectedFaceCandidate>,
        similarity_threshold: f32,
        known_people: Option<&KnownPeopleDatabase>,
    ) -> usize {
        if self.version == 0 {
            self.version = 1;
        }
        let min_next_id = self
            .detections
            .iter()
            .map(|d| d.id)
            .chain(self.clusters.iter().map(|c| c.id))
            .max()
            .unwrap_or(0)
            + 1;
        if self.next_id < min_next_id {
            self.next_id = min_next_id;
        }
        self.failed_photos.remove(photo_name);
        self.scanned_photos.insert(photo_name.to_string());

        // Precompute running unnormalized embedding sum per cluster in O(D) once;
        // cosine_similarity is scale-invariant, so updating on match is O(dim) instead of O(C*D).
        let mut cluster_sums: HashMap<u64, Vec<f32>> = if candidates.is_empty() {
            HashMap::new()
        } else {
            self.all_cluster_embedding_sums()
        };

        let mut added = 0usize;
        for cand in candidates {
            let is_neural = cand.embedding_version >= EMBEDDING_VERSION_AURAFACE_V1
                || cand.embedding.len() >= 256;
            if is_neural {
                self.embedding_version = EMBEDDING_VERSION_AURAFACE_V1;
            }
            let eff_threshold = effective_similarity_threshold(similarity_threshold, is_neural);

            // Skip if an existing detection on this photo already covers the same face region
            // (unless upgrading a legacy 64-d embedding to a 512-d AuraFace embedding in-place!)
            if let Some(existing) = self
                .detections
                .iter_mut()
                .find(|d| d.photo_name == photo_name && face_box_iou(d.bbox, cand.bbox) >= 0.45)
            {
                if is_neural && existing.embedding.len() < 256 {
                    let upgraded_cid = existing.cluster_id;
                    existing.embedding = cand.embedding;
                    existing.quality_score = cand.quality_score;
                    existing.landmarks = cand.landmarks;
                    existing.confidence = cand.confidence;
                    // Refresh upgraded cluster's sum vector
                    if let Some(cent) = self.cluster_centroid(upgraded_cid) {
                        cluster_sums.insert(upgraded_cid, cent);
                    }
                }
                continue;
            }

            // Find best matching existing cluster centroid (only compares matching embedding dims)
            let mut best_cid: Option<(u64, f32)> = None;
            if !cand.embedding.is_empty() {
                for cluster in &self.clusters {
                    if let Some(sum_vec) = cluster_sums.get(&cluster.id) {
                        if sum_vec.len() != cand.embedding.len() {
                            continue;
                        }
                        let sim = cosine_similarity(&cand.embedding, sum_vec);
                        if sim >= eff_threshold
                            && best_cid.map(|(_, b)| sim > b).unwrap_or(true)
                        {
                            best_cid = Some((cluster.id, sim));
                        }
                    }
                }
            }

            let face_id = self.next_id;
            self.next_id += 1;

            let cluster_id = if let Some((cid, _)) = best_cid {
                if let Some(c) = self.clusters.iter_mut().find(|c| c.id == cid) {
                    c.face_ids.push(face_id);
                }
                cid
            } else {
                // Check Known People library with ambiguity-gap guard
                let known_name = known_people.and_then(|kp| {
                    if cand.embedding.is_empty() {
                        None
                    } else {
                        let kp_thr = if is_neural {
                            eff_threshold.max(0.32)
                        } else {
                            eff_threshold
                        };
                        kp.find_best_match(&cand.embedding, kp_thr)
                            .map(|(p, _)| p.name.clone())
                    }
                });

                if let Some(ref matched_name) = known_name
                    && let Some(existing_cid) = self
                        .clusters
                        .iter()
                        .find(|c| {
                            !c.ignored
                                && c.name
                                    .as_deref()
                                    .map(|n| n.eq_ignore_ascii_case(matched_name))
                                    .unwrap_or(false)
                        })
                        .map(|c| c.id)
                {
                    if let Some(c) = self.clusters.iter_mut().find(|c| c.id == existing_cid) {
                        c.face_ids.push(face_id);
                    }
                    existing_cid
                } else {
                    let cid = self.next_id;
                    self.next_id += 1;
                    self.clusters.push(FaceCluster {
                        id: cid,
                        name: known_name,
                        face_ids: vec![face_id],
                        ignored: false,
                        representative_face_id: None,
                    });
                    cid
                }
            };

            if !cand.embedding.is_empty() {
                cluster_sums
                    .entry(cluster_id)
                    .and_modify(|sum| {
                        if sum.len() == cand.embedding.len() {
                            for (dst, &src) in sum.iter_mut().zip(cand.embedding.iter()) {
                                *dst += src;
                            }
                        } else {
                            *sum = cand.embedding.clone();
                        }
                    })
                    .or_insert_with(|| cand.embedding.clone());
            }

            self.detections.push(FaceDetection {
                id: face_id,
                photo_name: photo_name.to_string(),
                bbox: cand.bbox,
                confidence: cand.confidence,
                quality_score: cand.quality_score,
                landmarks: cand.landmarks,
                embedding: cand.embedding,
                cluster_id,
            });
            added += 1;
        }

        if added > 0 {
            self.clusters.sort_by(|a, b| {
                b.name
                    .is_some()
                    .cmp(&a.name.is_some())
                    .then_with(|| b.face_ids.len().cmp(&a.face_ids.len()))
            });
        }
        added
    }

    /// Rename a cluster; if another non-ignored cluster already has that exact name,
    /// automatically merge them into one person identity. Returns the surviving `cluster_id`.
    pub fn rename_cluster(&mut self, cluster_id: u64, raw_name: &str) -> u64 {
        let trimmed = raw_name.trim();
        let new_name = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };

        if let Some(target_name) = &new_name
            && let Some(existing_id) = self
                .clusters
                .iter()
                .find(|c| {
                    c.id != cluster_id
                        && !c.ignored
                        && c.name
                            .as_deref()
                            .map(|n| n.eq_ignore_ascii_case(target_name))
                            .unwrap_or(false)
                })
                .map(|c| c.id)
        {
            self.merge_clusters(cluster_id, existing_id);
            return existing_id;
        }

        if let Some(cluster) = self.clusters.iter_mut().find(|c| c.id == cluster_id) {
            cluster.name = new_name;
        }
        cluster_id
    }

    /// Manually add a face bounding box on `photo_name` (and optionally attach it to a named person).
    /// Returns the cluster ID of the created/matched cluster.
    pub fn add_manual_face(
        &mut self,
        photo_name: String,
        bbox: FaceBox,
        person_name: Option<&str>,
    ) -> u64 {
        let next_face_id = self
            .detections
            .iter()
            .map(|d| d.id)
            .chain(self.clusters.iter().map(|c| c.id))
            .max()
            .unwrap_or(0)
            .max(self.next_id.saturating_sub(1))
            + 1;
        self.next_id = next_face_id + 1;
        let trimmed_name = person_name.map(str::trim).filter(|s| !s.is_empty());

        let cluster_id = if let Some(name) = trimmed_name
            && let Some(existing) = self.clusters.iter_mut().find(|c| {
                !c.ignored
                    && c.name
                        .as_deref()
                        .map(|n| n.eq_ignore_ascii_case(name))
                        .unwrap_or(false)
            }) {
            existing.face_ids.push(next_face_id);
            existing.id
        } else {
            let cid = self.next_id;
            self.next_id += 1;
            self.clusters.push(FaceCluster {
                id: cid,
                name: trimmed_name.map(str::to_string),
                face_ids: vec![next_face_id],
                ignored: false,
                representative_face_id: None,
            });
            cid
        };

        self.detections.push(FaceDetection {
            id: next_face_id,
            photo_name,
            bbox,
            confidence: 1.0,
            quality_score: 0.8,
            landmarks: None,
            cluster_id,
            embedding: Vec::new(),
        });
        cluster_id
    }

    /// Remove a single face detection (e.g. false positive) and prune its cluster if empty.
    pub fn delete_detection(&mut self, face_id: u64) -> bool {
        let Some(pos) = self.detections.iter().position(|d| d.id == face_id) else {
            return false;
        };
        let det = self.detections.remove(pos);
        if let Some(cluster) = self.clusters.iter_mut().find(|c| c.id == det.cluster_id) {
            cluster.face_ids.retain(|&id| id != face_id);
            if cluster.representative_face_id == Some(face_id) {
                cluster.representative_face_id = None;
            }
        }
        self.clusters.retain(|c| !c.face_ids.is_empty());
        true
    }

    /// Delete multiple detections at once and prune any emptied clusters.
    pub fn delete_detections(&mut self, face_ids: &[u64]) -> usize {
        let mut removed = 0;
        for &fid in face_ids {
            if self.delete_detection(fid) {
                removed += 1;
            }
        }
        removed
    }

    /// Delete an entire face cluster and all of its detections.
    pub fn delete_cluster(&mut self, cluster_id: u64) -> bool {
        let before = self.clusters.len();
        self.clusters.retain(|c| c.id != cluster_id);
        if self.clusters.len() == before {
            return false;
        }
        self.detections.retain(|d| d.cluster_id != cluster_id);
        true
    }

    /// Pin a specific detection as the key representative avatar for `cluster_id`.
    pub fn set_representative_face(&mut self, cluster_id: u64, face_id: u64) -> bool {
        if let Some(cluster) = self.clusters.iter_mut().find(|c| c.id == cluster_id)
            && cluster.face_ids.contains(&face_id)
        {
            cluster.representative_face_id = Some(face_id);
            return true;
        }
        false
    }

    /// Split a misclustered detection out into a brand-new unnamed cluster.
    pub fn split_detection_to_new_cluster(&mut self, face_id: u64) -> Option<u64> {
        self.split_detections_to_new_cluster(&[face_id])
    }

    /// Split one or more selected detections into a single new unnamed cluster.
    pub fn split_detections_to_new_cluster(&mut self, face_ids: &[u64]) -> Option<u64> {
        let valid_ids: Vec<u64> = face_ids
            .iter()
            .copied()
            .filter(|fid| self.detections.iter().any(|d| d.id == *fid))
            .collect();
        if valid_ids.is_empty() {
            return None;
        }
        let valid_set: HashSet<u64> = valid_ids.iter().copied().collect();
        let new_cid = self
            .clusters
            .iter()
            .map(|c| c.id)
            .chain(self.detections.iter().map(|d| d.id))
            .max()
            .unwrap_or(0)
            .max(self.next_id.saturating_sub(1))
            + 1;
        self.next_id = new_cid + 1;

        for cluster in &mut self.clusters {
            cluster.face_ids.retain(|id| !valid_set.contains(id));
            if let Some(rep) = cluster.representative_face_id
                && valid_set.contains(&rep)
            {
                cluster.representative_face_id = None;
            }
        }
        for det in &mut self.detections {
            if valid_set.contains(&det.id) {
                det.cluster_id = new_cid;
            }
        }
        let mut deduped = Vec::new();
        for fid in valid_ids {
            if !deduped.contains(&fid) {
                deduped.push(fid);
            }
        }
        self.clusters.push(FaceCluster {
            id: new_cid,
            name: None,
            face_ids: deduped,
            ignored: false,
            representative_face_id: None,
        });
        self.clusters.retain(|c| !c.face_ids.is_empty());
        Some(new_cid)
    }

    /// Move one or more detections into an existing `target_cluster_id`.
    /// Returns the number of detections moved.
    pub fn move_detections_to_cluster(&mut self, face_ids: &[u64], target_cluster_id: u64) -> usize {
        if !self.clusters.iter().any(|c| c.id == target_cluster_id) {
            return 0;
        }
        let move_set: HashSet<u64> = face_ids.iter().copied().collect();
        let mut moved_ids = Vec::new();

        for det in &mut self.detections {
            if move_set.contains(&det.id) && det.cluster_id != target_cluster_id {
                det.cluster_id = target_cluster_id;
                moved_ids.push(det.id);
            }
        }
        if moved_ids.is_empty() {
            return 0;
        }
        let moved_set: HashSet<u64> = moved_ids.iter().copied().collect();
        for cluster in &mut self.clusters {
            if cluster.id == target_cluster_id {
                for &fid in &moved_ids {
                    if !cluster.face_ids.contains(&fid) {
                        cluster.face_ids.push(fid);
                    }
                }
            } else {
                cluster.face_ids.retain(|id| !moved_set.contains(id));
                if let Some(rep) = cluster.representative_face_id
                    && moved_set.contains(&rep)
                {
                    cluster.representative_face_id = None;
                }
            }
        }
        self.clusters.retain(|c| !c.face_ids.is_empty());
        moved_ids.len()
    }

    /// Update stored `photo_name` keys after a Batch Rename so face boxes stay attached.
    pub fn rename_photo_references(&mut self, old_name: &str, new_name: &str) -> bool {
        let mut changed = false;
        for det in &mut self.detections {
            if det.photo_name == old_name {
                det.photo_name = new_name.to_string();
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
        changed
    }

    /// Merge `source_id` into `target_id`.
    pub fn merge_clusters(&mut self, source_id: u64, target_id: u64) {
        if source_id == target_id {
            return;
        }
        if !self.clusters.iter().any(|c| c.id == target_id) {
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
            for fid in src.face_ids {
                if !dst.face_ids.contains(&fid) {
                    dst.face_ids.push(fid);
                }
            }
            if dst.name.is_none() && src.name.is_some() {
                dst.name = src.name;
            }
        }
    }

    pub fn set_ignored(&mut self, cluster_id: u64, ignored: bool) {
        if let Some(c) = self.clusters.iter_mut().find(|c| c.id == cluster_id) {
            c.ignored = ignored;
        }
    }

    /// Return all named persons detected in `photo_name`, strictly ordered left-to-right.
    pub fn named_persons_left_to_right(&self, photo_name: &str) -> Vec<String> {
        let cluster_names: HashMap<u64, &str> = self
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

        let mut deduped = Vec::new();
        for (_, name) in found {
            if !deduped
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&name))
            {
                deduped.push(name);
            }
        }
        deduped
    }

    /// Return set of photo file names that contain at least one face in `cluster_id`.
    pub fn photos_for_cluster(&self, cluster_id: u64) -> HashSet<String> {
        self.detections
            .iter()
            .filter(|d| d.cluster_id == cluster_id)
            .map(|d| d.photo_name.clone())
            .collect()
    }

    /// Return all detections belonging to `cluster_id`, ordered by photo name then left-to-right.
    pub fn detections_for_cluster(&self, cluster_id: u64) -> Vec<&FaceDetection> {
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

    /// Count distinct photos containing at least one face from `cluster_id`.
    pub fn photo_count_for_cluster(&self, cluster_id: u64) -> usize {
        self.photos_for_cluster(cluster_id).len()
    }

    pub fn representative_detection(&self, cluster_id: u64) -> Option<&FaceDetection> {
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
                let qa = if a.quality_score > 0.01 {
                    a.quality_score
                } else {
                    a.confidence
                };
                let qb = if b.quality_score > 0.01 {
                    b.quality_score
                } else {
                    b.confidence
                };
                let score_a = qa * (a.bbox.w * a.bbox.h).sqrt();
                let score_b = qb * (b.bbox.w * b.bbox.h).sqrt();
                score_a.total_cmp(&score_b)
            })
    }

    /// Build a fresh clustered database from raw per-photo face candidates while preserving
    /// existing cluster names if a previous database exists.
    #[allow(dead_code)]
    pub fn build_from_candidates(
        candidates: Vec<(String, FaceBox, f32, Vec<f32>)>,
        similarity_threshold: f32,
        previous: Option<&FaceDatabase>,
    ) -> Self {
        let mut db = Self::new();

        // Remember previously named prototypes so re-scanning preserves assigned names
        let named_prototypes: Vec<(String, Vec<f32>)> = previous
            .map(|prev| {
                prev.clusters
                    .iter()
                    .filter(|c| !c.ignored)
                    .filter_map(|c| {
                        let name = c.name.as_ref()?;
                        let embs: Vec<&[f32]> = prev
                            .detections
                            .iter()
                            .filter(|d| d.cluster_id == c.id && !d.embedding.is_empty())
                            .map(|d| d.embedding.as_slice())
                            .collect();
                        if embs.is_empty() {
                            return None;
                        }
                        Some((name.clone(), average_embedding(&embs)))
                    })
                    .collect()
            })
            .unwrap_or_default();

        // Greedy centroid clustering with cosine similarity
        let mut centroids: Vec<(u64, Vec<f32>)> = Vec::new();

        for (photo_name, bbox, confidence, embedding) in candidates {
            let mut best_cluster: Option<(usize, f32)> = None;
            for (idx, (_, centroid)) in centroids.iter().enumerate() {
                let sim = cosine_similarity(&embedding, centroid);
                if sim >= similarity_threshold
                    && best_cluster.map(|(_, b)| sim > b).unwrap_or(true)
                {
                    best_cluster = Some((idx, sim));
                }
            }

            let face_id = db.next_id;
            db.next_id += 1;

            let cluster_id = if let Some((c_idx, _)) = best_cluster {
                let cid = centroids[c_idx].0;
                // Update running centroid
                let n = db.clusters[c_idx].face_ids.len() as f32;
                for (c, &e) in centroids[c_idx].1.iter_mut().zip(embedding.iter()) {
                    *c = (*c * n + e) / (n + 1.0);
                }
                normalize_vec(&mut centroids[c_idx].1);
                db.clusters[c_idx].face_ids.push(face_id);
                cid
            } else {
                let cid = db.next_id;
                db.next_id += 1;
                // Check if this matches a previously named person prototype
                let matched_name = named_prototypes
                    .iter()
                    .map(|(name, proto)| (name, cosine_similarity(&embedding, proto)))
                    .filter(|(_, sim)| *sim >= similarity_threshold)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(name, _)| name.clone());

                db.clusters.push(FaceCluster {
                    id: cid,
                    name: matched_name,
                    face_ids: vec![face_id],
                    ignored: false,
                    representative_face_id: None,
                });
                centroids.push((cid, embedding.clone()));
                cid
            };

            db.detections.push(FaceDetection {
                id: face_id,
                photo_name,
                bbox,
                confidence,
                quality_score: confidence,
                landmarks: None,
                embedding,
                cluster_id,
            });
        }

        // Sort clusters: named people first, then largest clusters first
        db.clusters.sort_by(|a, b| {
            b.name
                .is_some()
                .cmp(&a.name.is_some())
                .then_with(|| b.face_ids.len().cmp(&a.face_ids.len()))
        });

        db
    }

    /// Compute unnormalized embedding sums for every cluster in a single O(D) pass.
    fn all_cluster_embedding_sums(&self) -> HashMap<u64, Vec<f32>> {
        let mut sums: HashMap<u64, Vec<f32>> = HashMap::with_capacity(self.clusters.len());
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

    /// Compute normalized average embedding centroids for all clusters in a single O(D) pass.
    pub fn all_cluster_centroids(&self) -> HashMap<u64, Vec<f32>> {
        let mut sums = self.all_cluster_embedding_sums();
        for v in sums.values_mut() {
            normalize_vec(v);
        }
        sums
    }

    /// Compute the normalized average embedding centroid for `cluster_id`.
    pub fn cluster_centroid(&self, cluster_id: u64) -> Option<Vec<f32>> {
        let mut acc: Vec<f32> = Vec::new();
        for d in &self.detections {
            if d.cluster_id != cluster_id || d.embedding.is_empty() {
                continue;
            }
            if acc.is_empty() {
                acc = d.embedding.clone();
            } else if acc.len() == d.embedding.len() {
                for (dst, &src) in acc.iter_mut().zip(d.embedding.iter()) {
                    *dst += src;
                }
            }
        }
        if acc.is_empty() {
            return None;
        }
        normalize_vec(&mut acc);
        Some(acc)
    }

    /// Merge multiple clusters into `target_id` in one batch operation.
    pub fn merge_multiple_clusters(&mut self, source_ids: &[u64], target_id: u64) -> usize {
        let mut merged = 0;
        for &sid in source_ids {
            if sid != target_id && self.clusters.iter().any(|c| c.id == sid) {
                self.merge_clusters(sid, target_id);
                merged += 1;
            }
        }
        merged
    }

    /// Suggest visually similar non-ignored clusters for `cluster_id` sorted by descending similarity.
    pub fn suggest_similar_clusters(
        &self,
        cluster_id: u64,
        min_similarity: f32,
        limit: usize,
    ) -> Vec<(u64, f32)> {
        let centroids = self.all_cluster_centroids();
        let Some(ref_centroid) = centroids.get(&cluster_id) else {
            return Vec::new();
        };
        let mut scored: Vec<(u64, f32)> = self
            .clusters
            .iter()
            .filter(|c| c.id != cluster_id && !c.ignored)
            .filter_map(|c| {
                let cent = centroids.get(&c.id)?;
                let sim = cosine_similarity(ref_centroid, cent);
                if sim >= min_similarity {
                    Some((c.id, sim))
                } else {
                    None
                }
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        scored.truncate(limit);
        scored
    }

    /// Re-cluster all non-ignored UNNAMED faces using a deterministic two-pass quality-gated
    /// average-linkage agglomerative algorithm (mirroring upstream SwiftUI `FaceDetectionService`),
    /// leaving all named and hidden/ignored clusters untouched!
    ///
    /// - **Pass 1**: Cluster high-quality faces (`quality_score >= 0.45`, or all faces when legacy
    ///   quality scores are absent) via average-linkage agglomerative clustering, picking the
    ///   highest-quality face as representative.
    /// - **Pass 2**: Assign lower-quality faces to their nearest high-quality cluster (without
    ///   overriding the high-quality representative), or create singletons.
    pub fn recluster_unnamed(&mut self, similarity_threshold: f32) -> usize {
        let unnamed_cids: HashSet<u64> = self
            .clusters
            .iter()
            .filter(|c| !c.ignored && c.name.is_none())
            .map(|c| c.id)
            .collect();
        if unnamed_cids.is_empty() {
            return 0;
        }

        // Remove old unnamed clusters
        self.clusters.retain(|c| !unnamed_cids.contains(&c.id));

        let eff_thresh =
            effective_similarity_threshold(similarity_threshold, self.is_auraface_space());
        let det_indices: Vec<usize> = self
            .detections
            .iter()
            .enumerate()
            .filter(|(_, d)| unnamed_cids.contains(&d.cluster_id))
            .map(|(i, _)| i)
            .collect();
        if det_indices.is_empty() {
            return 0;
        }

        let has_quality = det_indices
            .iter()
            .any(|&i| self.detections[i].quality_score > 0.01);
        const QUALITY_GATE: f32 = 0.45;

        let mut high_q: Vec<usize> = Vec::new();
        let mut low_q: Vec<usize> = Vec::new();
        for &i in &det_indices {
            if !has_quality || self.detections[i].quality_score >= QUALITY_GATE {
                high_q.push(i);
            } else {
                low_q.push(i);
            }
        }
        if high_q.is_empty() {
            std::mem::swap(&mut high_q, &mut low_q);
        }

        // Pass 1: Deterministic UPGMA (average-linkage agglomerative) clustering on high-quality faces.
        // Uses Lance-Williams recurrence + nearest-neighbor cache for O(N^2) total complexity.
        let m = high_q.len();
        let mut sim_mat = vec![0.0f32; m * m];
        if m >= 32 {
            let dets = &self.detections;
            let hq = &high_q;
            sim_mat
                .par_chunks_mut(m)
                .enumerate()
                .for_each(|(a, row)| {
                    let ea = &dets[hq[a]].embedding;
                    if ea.is_empty() {
                        return;
                    }
                    for b in 0..m {
                        if a == b {
                            continue;
                        }
                        let eb = &dets[hq[b]].embedding;
                        if ea.len() == eb.len() {
                            row[b] = cosine_similarity(ea, eb);
                        }
                    }
                });
        } else {
            for a in 0..m {
                let ea = &self.detections[high_q[a]].embedding;
                for b in (a + 1)..m {
                    let eb = &self.detections[high_q[b]].embedding;
                    let s = if !ea.is_empty() && ea.len() == eb.len() {
                        cosine_similarity(ea, eb)
                    } else {
                        0.0
                    };
                    sim_mat[a * m + b] = s;
                    sim_mat[b * m + a] = s;
                }
            }
        }

        // Maintain active cluster slots (0..m), their members, and cached best active neighbor.
        let mut hq_groups: Vec<Vec<usize>> = (0..m).map(|i| vec![i]).collect();
        let mut active: Vec<bool> = vec![true; m];
        let mut active_list: Vec<usize> = (0..m).collect();
        let mut best_nbr: Vec<(usize, f32)> = vec![(usize::MAX, f32::NEG_INFINITY); m];

        let find_best_nbr = |i: usize, active_list: &[usize], sim_mat: &[f32]| -> (usize, f32) {
            let row = i * m;
            let mut best_j = usize::MAX;
            let mut best_s = f32::NEG_INFINITY;
            for &j in active_list {
                if j == i {
                    continue;
                }
                let s = sim_mat[row + j];
                if s > best_s || (s == best_s && j < best_j) {
                    best_s = s;
                    best_j = j;
                }
            }
            (best_j, best_s)
        };

        for &i in &active_list {
            best_nbr[i] = find_best_nbr(i, &active_list, &sim_mat);
        }

        while active_list.len() > 1 {
            let mut best_pair: Option<(usize, usize, f32)> = None;
            for &ga in &active_list {
                let (gb, avg) = best_nbr[ga];
                if gb == usize::MAX || !active[gb] || avg < eff_thresh {
                    continue;
                }
                let (lo, hi) = if ga < gb { (ga, gb) } else { (gb, ga) };
                let better = match best_pair {
                    None => true,
                    Some((prev_lo, prev_hi, prev_s)) => {
                        avg > prev_s || (avg == prev_s && (lo, hi) < (prev_lo, prev_hi))
                    }
                };
                if better {
                    best_pair = Some((lo, hi, avg));
                }
            }

            let Some((ga, gb, _)) = best_pair else {
                break;
            };

            let na = hq_groups[ga].len() as f32;
            let nb = hq_groups[gb].len() as f32;
            let inv_n = 1.0 / (na + nb);

            let merged = std::mem::take(&mut hq_groups[gb]);
            hq_groups[ga].extend(merged);
            active[gb] = false;
            if let Some(pos) = active_list.iter().position(|&x| x == gb) {
                active_list.swap_remove(pos);
            }

            // Lance-Williams exact average-linkage update: O(active_list.len())
            let row_a = ga * m;
            let row_b = gb * m;
            let mut ga_best_j = usize::MAX;
            let mut ga_best_s = f32::NEG_INFINITY;
            for &k in &active_list {
                if k == ga {
                    continue;
                }
                let new_s = (sim_mat[row_a + k] * na + sim_mat[row_b + k] * nb) * inv_n;
                sim_mat[row_a + k] = new_s;
                sim_mat[k * m + ga] = new_s;
                if new_s > ga_best_s || (new_s == ga_best_s && k < ga_best_j) {
                    ga_best_s = new_s;
                    ga_best_j = k;
                }
            }
            best_nbr[ga] = (ga_best_j, ga_best_s);

            // Refresh affected nearest neighbors
            for &k in &active_list {
                if k == ga {
                    continue;
                }
                let (cur_j, cur_s) = best_nbr[k];
                let s_ga = sim_mat[k * m + ga];
                if cur_j == ga || cur_j == gb {
                    best_nbr[k] = find_best_nbr(k, &active_list, &sim_mat);
                } else if s_ga > cur_s || (s_ga == cur_s && ga < cur_j) {
                    best_nbr[k] = (ga, s_ga);
                }
            }
        }

        let mut groups: Vec<Vec<usize>> = Vec::with_capacity(active_list.len());
        for (slot, g) in hq_groups.into_iter().enumerate() {
            if active[slot] && !g.is_empty() {
                groups.push(g.into_iter().map(|local_i| high_q[local_i]).collect());
            }
        }

        // Compute normalized centroid & pick highest-quality representative for each Pass-1 group
        let mut group_centroids: Vec<Vec<f32>> = groups
            .iter()
            .map(|members| {
                let embs: Vec<&[f32]> = members
                    .iter()
                    .filter(|&&i| !self.detections[i].embedding.is_empty())
                    .map(|&i| self.detections[i].embedding.as_slice())
                    .collect();
                if embs.is_empty() {
                    Vec::new()
                } else {
                    average_embedding(&embs)
                }
            })
            .collect();
        let mut group_reps: Vec<Option<u64>> = groups
            .iter()
            .map(|members| {
                members
                    .iter()
                    .max_by(|&&a, &&b| {
                        self.detections[a]
                            .quality_score
                            .total_cmp(&self.detections[b].quality_score)
                    })
                    .map(|&i| self.detections[i].id)
            })
            .collect();

        // Pass 2: Assign lower-quality faces to nearest Pass-1 group or singleton
        let pass2_thresh = eff_thresh * 0.94;
        for idx in low_q {
            let emb = &self.detections[idx].embedding;
            let best_g = if emb.is_empty() {
                None
            } else {
                group_centroids
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| !c.is_empty() && c.len() == emb.len())
                    .map(|(gi, c)| (gi, cosine_similarity(emb, c)))
                    .filter(|(_, s)| *s >= pass2_thresh)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
            };
            if let Some((gi, _)) = best_g {
                groups[gi].push(idx);
            } else {
                groups.push(vec![idx]);
                group_centroids.push(emb.clone());
                group_reps.push(Some(self.detections[idx].id));
            }
        }

        let mut next_cid = self
            .clusters
            .iter()
            .map(|c| c.id)
            .chain(self.detections.iter().map(|d| d.id))
            .max()
            .unwrap_or(0)
            + 1;
        let mut new_clusters = Vec::with_capacity(groups.len());
        for (gi, members) in groups.into_iter().enumerate() {
            let cid = next_cid;
            next_cid += 1;
            let mut face_ids = Vec::with_capacity(members.len());
            for idx in members {
                self.detections[idx].cluster_id = cid;
                face_ids.push(self.detections[idx].id);
            }
            new_clusters.push(FaceCluster {
                id: cid,
                name: None,
                face_ids,
                ignored: false,
                representative_face_id: group_reps[gi],
            });
        }
        self.next_id = self.next_id.max(next_cid);

        let created = new_clusters.len();
        self.clusters.extend(new_clusters);
        self.clusters.sort_by(|a, b| {
            b.name
                .is_some()
                .cmp(&a.name.is_some())
                .then_with(|| b.face_ids.len().cmp(&a.face_ids.len()))
        });
        created
    }

    /// Match unnamed, non-ignored clusters against the global `KnownPeopleDatabase`.
    /// Returns the number of clusters automatically named/merged.
    pub fn match_against_known_people(
        &mut self,
        known: &KnownPeopleDatabase,
        threshold: f32,
    ) -> usize {
        if known.people.is_empty() {
            return 0;
        }
        let unnamed_ids: Vec<u64> = self
            .clusters
            .iter()
            .filter(|c| !c.ignored && c.name.is_none())
            .map(|c| c.id)
            .collect();
        if unnamed_ids.is_empty() {
            return 0;
        }

        let centroids = self.all_cluster_centroids();
        let mut matches: Vec<(u64, String)> = Vec::new();
        for cid in unnamed_ids {
            let Some(cent) = centroids.get(&cid) else {
                continue;
            };
            if let Some((person, _sim)) = known.find_best_match(cent, threshold) {
                matches.push((cid, person.name.clone()));
            }
        }

        let count = matches.len();
        for (cid, name) in matches {
            self.rename_cluster(cid, &name);
        }
        count
    }
}

/// A saved identity in the global Known People database (persisted across all folders).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KnownPerson {
    pub id: u64,
    pub name: String,
    pub aliases: Vec<String>,
    pub embedding: Vec<f32>,
    pub sample_count: usize,
    pub notes: String,
}

/// Portable archive container for Known People backup & cross-device migration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownPeopleArchive {
    pub schema_version: u32,
    pub exported_at_utc: String,
    pub people: Vec<KnownPerson>,
}

/// Embedding-space migration report for the Known People library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KnownPeopleMigrationSummary {
    pub total_people: usize,
    pub total_samples: usize,
    pub auraface_v1_people: usize,
    pub legacy_64d_people: usize,
    pub no_embedding_people: usize,
}

/// Global Known People library stored in `app_config_dir()/known_people.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KnownPeopleDatabase {
    pub version: u32,
    pub next_id: u64,
    pub people: Vec<KnownPerson>,
}

impl KnownPeopleDatabase {
    pub fn load() -> Self {
        let path = crate::templates::app_config_dir().join("known_people.json");
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(db) = serde_json::from_str::<Self>(&text)
        {
            return db;
        }
        Self {
            version: 1,
            next_id: 1,
            people: Vec::new(),
        }
    }

    pub fn save(&self) {
        let dir = crate::templates::app_config_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = crate::metadata::jpeg::atomic_write(&dir.join("known_people.json"), json.as_bytes());
        }
    }

    /// Add or update a known person from a named cluster's centroid embedding.
    pub fn upsert_from_cluster(&mut self, name: &str, embedding: Vec<f32>, sample_count: usize) -> u64 {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return 0;
        }
        if let Some(existing) = self
            .people
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(trimmed))
        {
            if !embedding.is_empty() {
                if existing.embedding.len() == embedding.len() {
                    let old_w = existing.sample_count.max(1) as f32;
                    let new_w = sample_count.max(1) as f32;
                    for (dst, &src) in existing.embedding.iter_mut().zip(embedding.iter()) {
                        *dst = (*dst * old_w + src * new_w) / (old_w + new_w);
                    }
                    normalize_vec(&mut existing.embedding);
                    existing.sample_count = existing.sample_count.saturating_add(sample_count.max(1));
                } else if embedding.len() > existing.embedding.len() {
                    // Upgrade legacy 64-d embedding to 512-d AuraFace (never downgrade 512-d -> 64-d)
                    existing.embedding = embedding;
                    existing.sample_count = sample_count.max(1);
                }
            }
            return existing.id;
        }

        let id = self.next_id.max(self.people.iter().map(|p| p.id).max().unwrap_or(0) + 1);
        self.next_id = id + 1;
        self.people.push(KnownPerson {
            id,
            name: trimmed.to_string(),
            aliases: Vec::new(),
            embedding,
            sample_count: sample_count.max(1),
            notes: String::new(),
        });
        self.people
            .sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        id
    }

    pub fn rename_person(&mut self, id: u64, new_name: &str) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(p) = self.people.iter_mut().find(|p| p.id == id) {
            p.name = trimmed.to_string();
            self.people
                .sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
            return true;
        }
        false
    }

    pub fn delete_person(&mut self, id: u64) -> bool {
        let before = self.people.len();
        self.people.retain(|p| p.id != id);
        self.people.len() != before
    }

    /// Merge `source_id` identity into `target_id` (combining aliases, sample counts, and weighted
    /// embeddings when dimensions match).
    pub fn merge_people(&mut self, source_id: u64, target_id: u64) -> bool {
        if source_id == target_id {
            return false;
        }
        let Some(src_pos) = self.people.iter().position(|p| p.id == source_id) else {
            return false;
        };
        if !self.people.iter().any(|p| p.id == target_id) {
            return false;
        }
        let src = self.people.remove(src_pos);
        if let Some(dst) = self.people.iter_mut().find(|p| p.id == target_id) {
            if !src.name.eq_ignore_ascii_case(&dst.name)
                && !dst
                    .aliases
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(&src.name))
            {
                dst.aliases.push(src.name.clone());
            }
            for al in src.aliases {
                if !dst.aliases.iter().any(|a| a.eq_ignore_ascii_case(&al)) {
                    dst.aliases.push(al);
                }
            }
            if !src.embedding.is_empty() {
                if dst.embedding.len() == src.embedding.len() {
                    let dw = dst.sample_count.max(1) as f32;
                    let sw = src.sample_count.max(1) as f32;
                    for (d, s) in dst.embedding.iter_mut().zip(src.embedding.iter()) {
                        *d = (*d * dw + *s * sw) / (dw + sw);
                    }
                    normalize_vec(&mut dst.embedding);
                } else if src.embedding.len() > dst.embedding.len() {
                    // Prefer higher-dimensional AuraFace-v1 512-d over legacy 64-d
                    dst.embedding = src.embedding;
                }
            }
            dst.sample_count = dst.sample_count.saturating_add(src.sample_count);
            return true;
        }
        false
    }

    /// Summarize embedding-space migration status (AuraFace-v1 512-d vs legacy 64-d vs empty).
    pub fn migration_summary(&self) -> KnownPeopleMigrationSummary {
        let mut s = KnownPeopleMigrationSummary {
            total_people: self.people.len(),
            ..Default::default()
        };
        for p in &self.people {
            s.total_samples += p.sample_count;
            if p.embedding.len() >= 256 {
                s.auraface_v1_people += 1;
            } else if !p.embedding.is_empty() {
                s.legacy_64d_people += 1;
            } else {
                s.no_embedding_people += 1;
            }
        }
        s
    }

    /// Export a portable Known People archive JSON (`.apa-people.json`) for backup or device migration.
    pub fn export_archive_to(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let archive = KnownPeopleArchive {
            schema_version: 2,
            exported_at_utc: chrono::Utc::now().to_rfc3339(),
            people: self.people.clone(),
        };
        let json = serde_json::to_string_pretty(&archive)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Import a Known People archive JSON, either merging into existing identities or replacing them.
    pub fn import_archive_from(&mut self, path: &Path, merge: bool) -> anyhow::Result<usize> {
        let text = std::fs::read_to_string(path)?;
        let archive: KnownPeopleArchive = serde_json::from_str(&text)?;
        if !merge {
            self.people.clear();
            self.next_id = 1;
        }
        let mut imported = 0usize;
        for person in archive.people {
            self.upsert_from_cluster(&person.name, person.embedding, person.sample_count);
            if let Some(dst) = self
                .people
                .iter_mut()
                .find(|p| p.name.eq_ignore_ascii_case(&person.name))
            {
                for al in person.aliases {
                    if !dst.aliases.iter().any(|a| a.eq_ignore_ascii_case(&al)) {
                        dst.aliases.push(al);
                    }
                }
                if dst.notes.is_empty() && !person.notes.is_empty() {
                    dst.notes = person.notes;
                }
            }
            imported += 1;
        }
        Ok(imported)
    }

    /// Privacy lifecycle action: strip legacy 64-d embeddings (forcing fresh AuraFace-v1 enrollment).
    pub fn prune_legacy_embeddings(&mut self) -> usize {
        let mut pruned = 0usize;
        for p in &mut self.people {
            if !p.embedding.is_empty() && p.embedding.len() < 256 {
                p.embedding.clear();
                pruned += 1;
            }
        }
        pruned
    }

    /// Privacy lifecycle action: permanently purge all biometric face embeddings (retaining or
    /// clearing names based on `clear_names`).
    pub fn purge_biometric_data(&mut self, clear_names: bool) -> usize {
        let count = self.people.len();
        if clear_names {
            self.people.clear();
        } else {
            for p in &mut self.people {
                p.embedding.clear();
                p.sample_count = 0;
            }
        }
        count
    }

    pub fn contains_name(&self, name: &str) -> bool {
        let trimmed = name.trim();
        self.people
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(trimmed))
    }

    pub fn find_best_match(&self, embedding: &[f32], threshold: f32) -> Option<(&KnownPerson, f32)> {
        if embedding.is_empty() {
            return None;
        }
        let is_neural = embedding.len() >= 256;
        let eff_thresh = effective_similarity_threshold(threshold, is_neural);

        let mut best: Option<(&KnownPerson, f32)> = None;
        let mut second_sim: Option<f32> = None;
        for p in &self.people {
            if p.embedding.is_empty() || p.embedding.len() != embedding.len() {
                continue;
            }
            let sim = cosine_similarity(embedding, &p.embedding);
            match best {
                None => best = Some((p, sim)),
                Some((_, best_sim)) if sim > best_sim => {
                    second_sim = Some(best_sim);
                    best = Some((p, sim));
                }
                _ => {
                    if second_sim.is_none_or(|s| sim > s) {
                        second_sim = Some(sim);
                    }
                }
            }
        }

        let (best_person, best_sim) = best?;
        if best_sim < eff_thresh {
            return None;
        }
        // Ambiguity-gap guard (matching SwiftUI FaceRecognitionDefaults.knownPeopleMinConfidenceGap = 0.04)
        if let Some(sec) = second_sim
            && (best_sim - sec) < KNOWN_PEOPLE_MIN_SIMILARITY_GAP
        {
            return None;
        }
        Some((best_person, best_sim))
    }

    /// Search known people by name or alias for inline face-rename autocomplete.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&KnownPerson> {
        let q = query.trim().to_ascii_lowercase();
        self.people
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_ascii_lowercase().contains(&q)
                    || p.aliases
                        .iter()
                        .any(|a| a.to_ascii_lowercase().contains(&q))
            })
            .take(limit)
            .collect()
    }
}

/// Cross-platform neural face detector + identity embedder.
///
/// Detection precedence:
/// 1. **SCRFD-10G (`scrfd_10g_bnkps.onnx`)** via ONNX Runtime — high-recall CNN detector with
///    5-point landmarks and optional 3×2 overlapping tiled pass for group shots (Linux & macOS).
/// 2. **Apple Vision** (`VNDetectFaceLandmarksRequest` / `VNDetectFaceRectanglesRequest`) on macOS.
/// 3. **Hardened pure-Rust structural heuristic** fallback when no neural detector is installed.
///
/// Identity embedding precedence:
/// 1. **AuraFace-v1 (`glintr100.onnx`)** 512-dim L2-normalized ArcFace embedding on canonical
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
    let scrfd_dets = if crate::face_models::is_model_installed(&crate::face_models::SCRFD_10G_SPEC)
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
                Some(dets) => dets,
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
                        extract_face_embedding(&rgb, bbox),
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

#[cfg(target_os = "macos")]
mod apple_vision {
    use crate::face_models::{RawFaceDetection, nms_raw_detections, raw_iou, tile_regions_3x2};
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
                            landmarks: None,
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
                let req_cls = objc_getClass(c"VNDetectFaceRectanglesRequest".as_ptr());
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

                // request = [[VNDetectFaceRectanglesRequest alloc] init]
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
                            let rw = rect.size.width as f32;
                            let rh = rect.size.height as f32;
                            if rw < 0.015 || rh < 0.015 {
                                continue;
                            }
                            // Vision uses bottom-left normalized coordinates; convert to top-left
                            let rx = rect.origin.x as f32;
                            let ry = 1.0 - (rect.origin.y as f32 + rh);

                            // Slight portrait padding around the tight Vision face box
                            let pad_x = rw * 0.12;
                            let pad_top = rh * 0.20;
                            let pad_bot = rh * 0.10;
                            let x0 = (rx - pad_x).clamp(0.0, 0.96);
                            let y0 = (ry - pad_top).clamp(0.0, 0.96);
                            let x1 = (rx + rw + pad_x).clamp(x0 + 0.02, 1.0);
                            let y1 = (ry + rh + pad_bot).clamp(y0 + 0.02, 1.0);

                            out.push(RawFaceDetection {
                                x: x0,
                                y: y0,
                                w: x1 - x0,
                                h: y1 - y0,
                                confidence: conf.clamp(0.1, 0.99),
                                landmarks: None,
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

            let pad_x = bw * 0.14;
            let pad_y = face_h * 0.16;
            let x0 = ((min_x as f32 - pad_x) / w as f32).clamp(0.0, 0.95);
            let y0 = ((fy0 as f32 - pad_y) / h as f32).clamp(0.0, 0.95);
            let x1 = ((max_x as f32 + pad_x) / w as f32).clamp(x0 + 0.04, 1.0);
            let y1 = ((fy1 as f32 + pad_y) / h as f32).clamp(y0 + 0.04, 1.0);

            let bbox = FaceBox {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            };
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

fn average_embedding(embs: &[&[f32]]) -> Vec<f32> {
    let len = embs.first().map(|e| e.len()).unwrap_or(0);
    let mut avg = vec![0.0f32; len];
    for e in embs {
        for (dst, &src) in avg.iter_mut().zip(e.iter()) {
            *dst += src;
        }
    }
    normalize_vec(&mut avg);
    avg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters_faces_and_orders_left_to_right() {
        let emb_a = vec![1.0, 0.0, 0.0, 0.0];
        let emb_a2 = vec![0.98, 0.15, 0.0, 0.0];
        let emb_b = vec![0.0, 0.0, 1.0, 0.0];

        let candidates = vec![
            (
                "group.jpg".to_string(),
                FaceBox {
                    x: 0.65,
                    y: 0.2,
                    w: 0.15,
                    h: 0.2,
                },
                0.9,
                emb_b,
            ),
            (
                "group.jpg".to_string(),
                FaceBox {
                    x: 0.15,
                    y: 0.2,
                    w: 0.15,
                    h: 0.2,
                },
                0.92,
                emb_a,
            ),
            (
                "solo.jpg".to_string(),
                FaceBox {
                    x: 0.4,
                    y: 0.2,
                    w: 0.2,
                    h: 0.25,
                },
                0.88,
                emb_a2,
            ),
        ];

        let mut db = FaceDatabase::build_from_candidates(candidates, 0.85, None);
        assert_eq!(db.clusters.len(), 2);

        let id_a = db.detections[1].cluster_id;
        let id_b = db.detections[0].cluster_id;
        assert_eq!(db.detections[2].cluster_id, id_a);

        db.rename_cluster(id_a, "Anna Berg");
        db.rename_cluster(id_b, "Jonathan Holm");

        // In group.jpg, Anna is at x=0.15 (left) and Jonathan is at x=0.65 (right)
        let ordered = db.named_persons_left_to_right("group.jpg");
        assert_eq!(ordered, vec!["Anna Berg", "Jonathan Holm"]);
    }

    #[test]
    fn manual_face_split_delete_and_ignored_rename_work() {
        let mut db = FaceDatabase::default();
        let cid1 = db.add_manual_face(
            "img01.jpg".to_string(),
            FaceBox {
                x: 0.1,
                y: 0.2,
                w: 0.2,
                h: 0.2,
            },
            Some("Alice"),
        );
        let cid2 = db.add_manual_face(
            "img01.jpg".to_string(),
            FaceBox {
                x: 0.6,
                y: 0.2,
                w: 0.2,
                h: 0.2,
            },
            Some("Alice"),
        );
        assert_eq!(cid1, cid2);
        assert_eq!(db.detections.len(), 2);

        // Split the second detection into its own cluster
        let second_face_id = db.detections[1].id;
        let split_cid = db
            .split_detection_to_new_cluster(second_face_id)
            .expect("split should succeed");
        assert_ne!(split_cid, cid1);

        // Ignore an old cluster named "Bob" and verify renaming split_cid to "Bob" doesn't merge into ignored
        let ignored_cid = db.add_manual_face(
            "img02.jpg".to_string(),
            FaceBox {
                x: 0.2,
                y: 0.2,
                w: 0.2,
                h: 0.2,
            },
            Some("Bob"),
        );
        db.set_ignored(ignored_cid, true);
        let surviving = db.rename_cluster(split_cid, "Bob");
        assert_eq!(surviving, split_cid);
        assert_eq!(
            db.named_persons_left_to_right("img01.jpg"),
            vec!["Alice", "Bob"]
        );

        // Delete the first detection
        assert!(db.delete_detection(db.detections[0].id));
        assert_eq!(db.named_persons_left_to_right("img01.jpg"), vec!["Bob"]);
    }

    #[test]
    fn expanded_group_key_face_move_batch_split_and_delete_cluster_work() {
        let mut db = FaceDatabase::default();
        let b = FaceBox {
            x: 0.2,
            y: 0.2,
            w: 0.2,
            h: 0.2,
        };
        let cid_a = db.add_manual_face("p1.jpg".into(), b, Some("Alice"));
        db.add_manual_face("p2.jpg".into(), b, Some("Alice"));
        db.add_manual_face("p3.jpg".into(), b, Some("Alice"));
        let cid_b = db.add_manual_face("p4.jpg".into(), b, Some("Bob"));

        assert_eq!(db.photo_count_for_cluster(cid_a), 3);
        let dets_a: Vec<u64> = db.detections_for_cluster(cid_a).iter().map(|d| d.id).collect();
        assert_eq!(dets_a.len(), 3);

        // Pin key representative face
        assert!(db.set_representative_face(cid_a, dets_a[1]));
        assert_eq!(db.representative_detection(cid_a).map(|d| d.id), Some(dets_a[1]));

        // Move pinned face to Bob's cluster — Alice's pin clears, Bob gets the detection
        let moved = db.move_detections_to_cluster(&[dets_a[1]], cid_b);
        assert_eq!(moved, 1);
        assert_eq!(db.detections_for_cluster(cid_a).len(), 2);
        assert_eq!(db.detections_for_cluster(cid_b).len(), 2);
        assert_eq!(
            db.clusters.iter().find(|c| c.id == cid_a).unwrap().representative_face_id,
            None
        );

        // Batch split remaining 2 faces of Alice into a new unnamed cluster (pruning empty cid_a)
        let new_cid = db
            .split_detections_to_new_cluster(&[dets_a[0], dets_a[2]])
            .expect("batch split succeeds");
        assert!(db.clusters.iter().all(|c| c.id != cid_a));
        assert_eq!(db.detections_for_cluster(new_cid).len(), 2);

        // Delete entire cluster
        assert!(db.delete_cluster(new_cid));
        assert!(db.detections_for_cluster(new_cid).is_empty());
        assert_eq!(db.detections.len(), 2);
    }

    #[test]
    fn rejects_skin_colored_walls_and_uniform_wood_backgrounds() {
        // Warm beige/wooden gradient that previously triggered naive skin-blob false positives
        let mut buf = image::RgbImage::new(320, 240);
        for y in 0..240 {
            for x in 0..320 {
                let r = (195 + ((x + y) % 12)) as u8;
                let g = (145 + ((x / 4) % 10)) as u8;
                let b = (110 + ((y / 4) % 8)) as u8;
                buf.put_pixel(x, y, image::Rgb([r, g, b]));
            }
        }
        let img = DynamicImage::ImageRgb8(buf);
        let faces = detect_faces_in_image(&img);
        assert!(
            faces.is_empty(),
            "Uniform warm/wooden background should not produce false-positive faces, got {}",
            faces.len()
        );
    }

    #[test]
    fn known_people_matching_similarity_suggestions_and_recluster_work() {
        let b = FaceBox {
            x: 0.2,
            y: 0.2,
            w: 0.2,
            h: 0.2,
        };
        let candidates = vec![
            ("p1.jpg".into(), b, 0.9, vec![1.0, 0.0, 0.0, 0.0]),
            ("p2.jpg".into(), b, 0.9, vec![0.92, 0.39, 0.0, 0.0]),
            ("p3.jpg".into(), b, 0.9, vec![0.0, 0.0, 1.0, 0.0]),
        ];
        // Strict threshold splits p1 and p2 into separate unnamed clusters
        let mut db = FaceDatabase::build_from_candidates(candidates, 0.96, None);
        assert_eq!(db.clusters.len(), 3);

        // Suggest similar clusters finds p2 as top match for p1
        let c1 = db.detections[0].cluster_id;
        let c2 = db.detections[1].cluster_id;
        let sims = db.suggest_similar_clusters(c1, 0.80, 5);
        assert_eq!(sims.len(), 1);
        assert_eq!(sims[0].0, c2);

        // Known People matching automatically names matching clusters
        let mut known = KnownPeopleDatabase::default();
        known.upsert_from_cluster("Erling Haaland", vec![0.99, 0.14, 0.0, 0.0], 2);
        let matched = db.match_against_known_people(&known, 0.90);
        assert_eq!(matched, 2);
        // Both matching clusters auto-merged into one named cluster
        assert_eq!(db.clusters.len(), 2);
        assert!(db
            .clusters
            .iter()
            .any(|c| c.name.as_deref() == Some("Erling Haaland") && c.face_ids.len() == 2));

        // Re-cluster unnamed leaves named cluster untouched
        let created = db.recluster_unnamed(0.75);
        assert_eq!(created, 1);
        assert_eq!(db.clusters.len(), 2);
    }

    #[test]
    fn incremental_merge_preserves_live_edits_and_retries_failed_photos() {
        let b1 = FaceBox {
            x: 0.1,
            y: 0.1,
            w: 0.2,
            h: 0.2,
        };
        let b2 = FaceBox {
            x: 0.5,
            y: 0.1,
            w: 0.2,
            h: 0.2,
        };
        let mut db = FaceDatabase::new();

        // Batch 1 detects photo 1 and fails photo 2
        let added1 = db.merge_photo_detections(
            "p1.jpg",
            vec![(b1, 0.92, vec![1.0, 0.0, 0.0, 0.0])],
            0.85,
            None,
        );
        assert_eq!(added1, 1);
        db.record_scan_failure("p2.jpg");

        // User renames cluster live while scan is still running
        let cid = db.clusters[0].id;
        db.rename_cluster(cid, "Martin Ødegaard");
        assert_eq!(db.clusters[0].name.as_deref(), Some("Martin Ødegaard"));

        // Batch 2 detects matching face in photo 3 -> merges directly into the live-named cluster!
        let added3 = db.merge_photo_detections(
            "p3.jpg",
            vec![(b2, 0.90, vec![0.98, 0.19, 0.0, 0.0])],
            0.85,
            None,
        );
        assert_eq!(added3, 1);
        assert_eq!(db.clusters.len(), 1);
        assert_eq!(db.clusters[0].name.as_deref(), Some("Martin Ødegaard"));
        assert_eq!(db.clusters[0].face_ids.len(), 2);

        // Re-merging p1.jpg with overlapping box does NOT duplicate detection
        let dup = db.merge_photo_detections(
            "p1.jpg",
            vec![(b1, 0.91, vec![1.0, 0.0, 0.0, 0.0])],
            0.85,
            None,
        );
        assert_eq!(dup, 0);

        // Incremental scan eligibility includes failed p2.jpg and new p4.jpg, skips p1/p3
        let all = vec![
            (PathBuf::from("/tmp/p1.jpg"), "p1.jpg".to_string()),
            (PathBuf::from("/tmp/p2.jpg"), "p2.jpg".to_string()),
            (PathBuf::from("/tmp/p3.jpg"), "p3.jpg".to_string()),
            (PathBuf::from("/tmp/p4.jpg"), "p4.jpg".to_string()),
        ];
        let todo = db.photos_needing_scan(&all, false);
        let todo_names: Vec<&str> = todo.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(todo_names, vec!["p2.jpg", "p4.jpg"]);
    }

    #[test]
    fn quality_gated_agglomerative_clustering_and_known_people_ambiguity_gap_work() {
        // Construct 512-dim ArcFace-like unit vectors for two distinct people
        let mut p1_a = vec![0.0f32; 512];
        p1_a[0] = 0.90;
        p1_a[1] = 0.43589;
        let mut p1_b = vec![0.0f32; 512];
        p1_b[0] = 0.85;
        p1_b[1] = 0.52678;
        let mut p1_blur = vec![0.0f32; 512];
        p1_blur[0] = 0.80;
        p1_blur[1] = 0.60;
        let mut p2 = vec![0.0f32; 512];
        p2[10] = 1.0;

        let b = FaceBox {
            x: 0.2,
            y: 0.2,
            w: 0.2,
            h: 0.2,
        };
        let mut db = FaceDatabase::new();
        db.embedding_version = EMBEDDING_VERSION_AURAFACE_V1;
        // Start each as its own singleton unnamed cluster with differing quality scores
        for (i, (emb, q)) in [
            (p1_a.clone(), 0.90f32),
            (p1_b.clone(), 0.75),
            (p1_blur.clone(), 0.20), // low-quality face -> Pass 2
            (p2.clone(), 0.88),
        ]
        .into_iter()
        .enumerate()
        {
            let id = (i + 1) as u64;
            let cid = (i + 10) as u64;
            db.detections.push(FaceDetection {
                id,
                photo_name: format!("p{id}.jpg"),
                bbox: b,
                confidence: 0.95,
                quality_score: q,
                landmarks: None,
                embedding: emb,
                cluster_id: cid,
            });
            db.clusters.push(FaceCluster {
                id: cid,
                name: None,
                face_ids: vec![id],
                ignored: false,
                representative_face_id: None,
            });
        }
        db.next_id = 100;

        // Recluster using AuraFace default similarity (0.30 -> cosine distance 0.70)
        let created = db.recluster_unnamed(AURAFACE_DEFAULT_SIMILARITY_THRESHOLD);
        assert_eq!(created, 2, "p1_a + p1_b + p1_blur should form 1 cluster, p2 another");
        let big = db.clusters.iter().find(|c| c.face_ids.len() == 3).unwrap();
        // High-quality face #1 (quality 0.90) must be chosen as representative, NOT blurry face #3
        assert_eq!(big.representative_face_id, Some(1));

        // Known People ambiguity-gap guard: two nearly tied candidates (gap < 0.04) must NOT auto-assign
        let mut kp = KnownPeopleDatabase::default();
        let mut twin_a = vec![0.0f32; 512];
        twin_a[0] = 0.80;
        twin_a[1] = 0.60;
        let mut twin_b = vec![0.0f32; 512];
        twin_b[0] = 0.78;
        twin_b[1] = 0.62578;
        kp.upsert_from_cluster("Twin A", twin_a, 1);
        kp.upsert_from_cluster("Twin B", twin_b, 1);
        let mut query = vec![0.0f32; 512];
        query[0] = 0.79;
        query[1] = 0.61311;
        assert!(
            kp.find_best_match(&query, 0.30).is_none(),
            "ambiguous match with gap < 0.04 must be rejected"
        );

        // Clear winner (distinct person p2) matches cleanly
        kp.upsert_from_cluster("Distinct Person", p2.clone(), 1);
        let (matched, sim) = kp.find_best_match(&p2, 0.30).expect("clear match accepted");
        assert_eq!(matched.name, "Distinct Person");
        assert!(sim > 0.99);
    }

    #[test]
    fn known_people_archive_merge_migration_and_privacy_purge_work() {
        let mut db = KnownPeopleDatabase::default();
        let id_a = db.upsert_from_cluster("Erling Haaland", vec![0.1; 512], 4);
        let id_b = db.upsert_from_cluster("E. Haaland", vec![0.2; 64], 2);
        let id_c = db.upsert_from_cluster("Martin Ødegaard", vec![0.3; 64], 3);

        let sum = db.migration_summary();
        assert_eq!(sum.total_people, 3);
        assert_eq!(sum.auraface_v1_people, 1);
        assert_eq!(sum.legacy_64d_people, 2);

        // Merge duplicate into primary identity
        assert!(db.merge_people(id_b, id_a));
        assert_eq!(db.people.len(), 2);
        let erling = db.people.iter().find(|p| p.id == id_a).unwrap();
        assert_eq!(erling.sample_count, 6);
        assert!(erling.aliases.iter().any(|a| a == "E. Haaland"));

        // Export & re-import archive
        let tmp = std::env::temp_dir().join("apa_known_people_archive_test.json");
        db.export_archive_to(&tmp).unwrap();
        let mut restored = KnownPeopleDatabase::default();
        let imported = restored.import_archive_from(&tmp, false).unwrap();
        assert_eq!(imported, 2);
        let _ = std::fs::remove_file(&tmp);

        // Prune legacy 64-d embeddings, keeping AuraFace-v1 512-d intact
        let pruned = db.prune_legacy_embeddings();
        assert_eq!(pruned, 1);
        assert!(db.people.iter().find(|p| p.id == id_c).unwrap().embedding.is_empty());
        assert_eq!(db.people.iter().find(|p| p.id == id_a).unwrap().embedding.len(), 512);

        // Privacy lifecycle biometric purge clears all embeddings while retaining names
        let purged = db.purge_biometric_data(false);
        assert_eq!(purged, 2);
        assert!(db.people.iter().all(|p| p.embedding.is_empty() && p.sample_count == 0));
    }
}
