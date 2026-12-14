use crate::decoder::bgra8_to_render_image;
use gpui::RenderImage;
use image::{DynamicImage, GenericImageView};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Normalized bounding box (`0.0..=1.0`) in image space.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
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
pub struct FaceDetection {
    pub id: u64,
    pub photo_name: String,
    pub bbox: FaceBox,
    pub confidence: f32,
    pub embedding: Vec<f32>,
    pub cluster_id: u64,
}

/// A cluster of visually similar faces representing one person across a folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceCluster {
    pub id: u64,
    pub name: Option<String>,
    pub face_ids: Vec<u64>,
    pub ignored: bool,
}

/// Folder-local face database persisted in `<folder>/.face_data/faces.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FaceDatabase {
    pub version: u32,
    pub next_id: u64,
    pub detections: Vec<FaceDetection>,
    pub clusters: Vec<FaceCluster>,
}

impl FaceDatabase {
    pub fn new() -> Self {
        Self {
            version: 1,
            next_id: 1,
            detections: Vec::new(),
            clusters: Vec::new(),
        }
    }

    pub fn db_path(folder: &Path) -> PathBuf {
        folder.join(".face_data").join("faces.json")
    }

    pub fn load(folder: &Path) -> Option<Self> {
        let path = Self::db_path(folder);
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        let dir = folder.join(".face_data");
        std::fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(dir.join("faces.json"), json)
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
        let next_face_id = self.detections.iter().map(|d| d.id).max().unwrap_or(0) + 1;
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
            let cid = self.clusters.iter().map(|c| c.id).max().unwrap_or(0) + 1;
            self.clusters.push(FaceCluster {
                id: cid,
                name: trimmed_name.map(str::to_string),
                face_ids: vec![next_face_id],
                ignored: false,
            });
            cid
        };

        self.detections.push(FaceDetection {
            id: next_face_id,
            photo_name,
            bbox,
            confidence: 1.0,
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
        }
        self.clusters.retain(|c| !c.face_ids.is_empty());
        true
    }

    /// Split a misclustered detection out into a brand-new unnamed cluster.
    pub fn split_detection_to_new_cluster(&mut self, face_id: u64) -> Option<u64> {
        let det_idx = self.detections.iter().position(|d| d.id == face_id)?;
        let old_cid = self.detections[det_idx].cluster_id;
        let new_cid = self.clusters.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        if let Some(old) = self.clusters.iter_mut().find(|c| c.id == old_cid) {
            old.face_ids.retain(|&id| id != face_id);
        }
        self.detections[det_idx].cluster_id = new_cid;
        self.clusters.push(FaceCluster {
            id: new_cid,
            name: None,
            face_ids: vec![face_id],
            ignored: false,
        });
        self.clusters.retain(|c| !c.face_ids.is_empty());
        Some(new_cid)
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
        changed
    }

    /// Merge `source_id` into `target_id`.
    pub fn merge_clusters(&mut self, source_id: u64, target_id: u64) {
        if source_id == target_id {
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

    pub fn representative_detection(&self, cluster_id: u64) -> Option<&FaceDetection> {
        self.detections
            .iter()
            .filter(|d| d.cluster_id == cluster_id)
            .max_by(|a, b| {
                let score_a = a.confidence * (a.bbox.w * a.bbox.h).sqrt();
                let score_b = b.confidence * (b.bbox.w * b.bbox.h).sqrt();
                score_a.total_cmp(&score_b)
            })
    }

    /// Build a fresh clustered database from raw per-photo face candidates while preserving
    /// existing cluster names if a previous database exists.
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
                });
                centroids.push((cid, embedding.clone()));
                cid
            };

            db.detections.push(FaceDetection {
                id: face_id,
                photo_name,
                bbox,
                confidence,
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
}

/// Pure-Rust cross-platform face detector + visual descriptor extractor.
///
/// Works on both macOS and Linux with zero native runtime dependencies.
/// Designed so an optional ONNX (`ort` + YuNet/AuraFace) backend can replace
/// `detect_faces_in_image` with identical output types.
pub fn detect_faces_in_image(img: &DynamicImage) -> Vec<(FaceBox, f32, Vec<f32>)> {
    let small = img.thumbnail(320, 320).to_rgb8();
    let (w, h) = small.dimensions();
    if w < 24 || h < 24 {
        return Vec::new();
    }

    let w_us = w as usize;
    let h_us = h as usize;
    let raw = small.as_raw();

    // 1. Build skin-likelihood mask in YCbCr + RGB domain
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

            let is_skin = y_val > 45.0
                && (77.0..=127.0).contains(&cb)
                && (133.0..=178.0).contains(&cr)
                && r > b
                && (r - g).abs() < 95.0;
            mask[y * w_us + x] = is_skin;
        }
    }

    // 2. Light 3x3 majority filter to suppress single-pixel noise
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

    // 3. Connected components (4-connected BFS) to find candidate face blobs
    let mut visited = vec![false; w_us * h_us];
    let mut results = Vec::new();
    let min_area = ((w_us * h_us) as f32 * 0.005).max(120.0) as usize;
    let max_area = ((w_us * h_us) as f32 * 0.45) as usize;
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
            let aspect = bw / bh.max(1.0);
            let fill_ratio = area as f32 / (bw * bh).max(1.0);

            // Faces have plausible bounding aspect ratio and density
            if !(0.48..=1.55).contains(&aspect) || fill_ratio < 0.36 {
                continue;
            }

            // Trim neck/chest if component is tall portrait blob (> 1.35x taller than wide)
            let face_h = if bh > bw * 1.35 { bw * 1.25 } else { bh };
            let fy0 = min_y;
            let fy1 = (min_y as f32 + face_h).min((h_us - 1) as f32) as usize;

            // Facial structure heuristic: check horizontal symmetry & internal feature variance
            // (distinguishes real faces from flat walls/wooden backgrounds)
            let (symmetry, variance) =
                facial_structure_score(&luma, w_us, min_x, fy0, max_x, fy1);
            if variance < 0.004 || symmetry < 0.45 {
                continue;
            }

            // Pad bounding box slightly for clean portrait framing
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
            let confidence = (0.45 * symmetry + 0.35 * fill_ratio + 0.20 * (variance * 25.0).min(1.0))
                .clamp(0.1, 0.99);
            let embedding = extract_face_embedding(&small, bbox);
            results.push((bbox, confidence, embedding));
        }
    }

    // Sort strongest first and keep up to 12 faces per photo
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
    let w = (bbox.w * iw as f32).round().clamp(8.0, (iw - x) as f32) as u32;
    let h = (bbox.h * ih as f32).round().clamp(8.0, (ih - y) as f32) as u32;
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
) -> (f32, f32) {
    let bw = x1.saturating_sub(x0).max(1);
    let bh = y1.saturating_sub(y0).max(1);

    let mut sum = 0.0f32;
    let mut sum_sq = 0.0f32;
    let mut count = 0.0f32;
    let mut sym_diff = 0.0f32;
    let mut sym_count = 0.0f32;

    for y in y0..=y1 {
        let row = y * stride;
        for x in x0..=x1 {
            let v = luma[row + x];
            sum += v;
            sum_sq += v * v;
            count += 1.0;

            if x - x0 < bw / 2 {
                let mirror_x = x1.saturating_sub(x - x0);
                sym_diff += (v - luma[row + mirror_x]).abs();
                sym_count += 1.0;
            }
        }
    }

    let mean = sum / count.max(1.0);
    let variance = (sum_sq / count.max(1.0) - mean * mean).max(0.0);
    let symmetry = (1.0 - (sym_diff / sym_count.max(1.0)) * 2.0).clamp(0.0, 1.0);
    let _ = bh;
    (symmetry, variance)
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

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na < 1e-6 || nb < 1e-6 {
        0.0
    } else {
        dot / (na * nb)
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
}
