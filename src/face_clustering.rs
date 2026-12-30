//! Face grouping, ported from SwiftUI `FaceDetectionService` / `HierarchicalClusterer`.
//!
//! All distances are cosine distances (`1 - dot`, clamped to `0…2`) between L2-normalized
//! AuraFace embeddings. Rules the user relies on:
//! - two faces from the same photo never share a group;
//! - a face the user took out of a group (`rejected_cluster_ids`) never goes back by itself;
//! - a near tie between two groups known to be different people leaves the face unassigned
//!   (its own singleton) so the review queue can ask.

use crate::face_id::{FaceId, GroupId};
use crate::faces::{FaceCluster, FaceDatabase, FaceDetection};
use std::collections::{HashMap, HashSet};

/// `FaceRecognitionDefaults` (cosine-distance space).
pub mod defaults {
    /// Maximum distance for two faces to be grouped as the same person.
    pub const CLUSTERING_THRESHOLD: f32 = 0.65;
    /// Average distance to the rest of its group from which a face is "uncertain".
    pub const UNCERTAIN_MATCH_DISTANCE: f32 = 0.60;
    /// Minimum face quality to seed the first (high-quality) clustering pass.
    pub const QUALITY_GATE_THRESHOLD: f32 = 0.50;
    /// Near-tie margin between two groups known to be different people.
    pub const AMBIGUOUS_ASSIGNMENT_MARGIN: f32 = 0.03;
    /// Merge suggestions cover `(t, t * (1 + margin)]`.
    pub const MERGE_SUGGESTION_MARGIN: f32 = 0.15;
    /// Default "minimum sharpness" (capture quality) filter.
    pub const MIN_FACE_QUALITY: f32 = 0.15;
    /// Upper end of the sharpness slider.
    pub const MIN_FACE_QUALITY_MAX: f32 = 0.5;
}

/// Cosine distance in `[0, 2]`; `None` for empty or mismatched vectors.
pub fn cosine_distance(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.is_empty() || a.len() != b.len() {
        return None;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    Some((1.0 - dot).clamp(0.0, 2.0))
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Photo identity for the once-per-photo rule.
pub fn photo_key(face: &FaceDetection) -> &str {
    &face.photo_name
}

fn normalized_group_name(name: Option<&str>) -> Option<String> {
    let n = name?.trim().to_lowercase();
    (!n.is_empty()).then_some(n)
}

/// `FaceGroup.isMarkedDistinct(from:)`.
pub fn is_marked_distinct(a: &FaceCluster, b: &FaceCluster) -> bool {
    a.not_same_person_as_cluster_ids.contains(&b.id) || b.not_same_person_as_cluster_ids.contains(&a.id)
}

/// `areKnownDistinct`: marked "not the same person", or two different names.
pub fn are_known_distinct(a: &FaceCluster, b: &FaceCluster) -> bool {
    if is_marked_distinct(a, b) {
        return true;
    }
    match (normalized_group_name(a.name.as_deref()), normalized_group_name(b.name.as_deref())) {
        (Some(x), Some(y)) => x != y,
        _ => false,
    }
}

/// `mergeIsRuledOut`: marked distinct, or a face in one was taken out of the other.
pub fn merge_is_ruled_out(a: &FaceCluster, b: &FaceCluster, faces: &HashMap<FaceId, &FaceDetection>) -> bool {
    if is_marked_distinct(a, b) {
        return true;
    }
    a.face_ids.iter().any(|f| faces.get(f).is_some_and(|d| d.has_rejected(b.id)))
        || b.face_ids.iter().any(|f| faces.get(f).is_some_and(|d| d.has_rejected(a.id)))
}

// ── Average-linkage agglomerative clustering ────────────────────────────────────────────────

/// `HierarchicalClusterer.cluster`: deterministic average-linkage clustering of `n` items.
///
/// `conflict_keys[i]` (if given) is item `i`'s photo key: clusters sharing a key never merge.
/// Ties between equal distances resolve like SwiftUI (lowest cluster ids first). Returns
/// clusters of item indices ordered by cluster id (originals first, then merges in order).
pub fn hierarchical_cluster(
    n: usize,
    threshold: f32,
    conflict_keys: Option<&[String]>,
    distance: impl Fn(usize, usize) -> Option<f32>,
) -> Vec<Vec<usize>> {
    if n == 0 {
        return Vec::new();
    }
    // Slot-based storage; `order[slot]` is the SwiftUI cluster id (for tie-breaking/output).
    let mut members: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut order: Vec<usize> = (0..n).collect();
    let mut active: Vec<bool> = vec![true; n];
    let mut keys: Vec<HashSet<String>> = match conflict_keys {
        Some(k) => k.iter().map(|s| HashSet::from([s.clone()])).collect(),
        None => vec![HashSet::new(); n],
    };
    let mut dist = vec![f32::INFINITY; n * n];
    let conflicts = |keys: &Vec<HashSet<String>>, a: usize, b: usize| !keys[a].is_disjoint(&keys[b]);
    for i in 0..n {
        for j in (i + 1)..n {
            if conflict_keys.is_some() && conflicts(&keys, i, j) {
                continue;
            }
            if let Some(d) = distance(i, j) {
                dist[i * n + j] = d;
                dist[j * n + i] = d;
            }
        }
    }
    let mut next_id = n;
    let mut active_count = n;
    // Cached nearest neighbour per slot: (distance, partner slot).
    let pair_less = |order: &Vec<usize>, d1: f32, a1: usize, b1: usize, d2: f32, a2: usize, b2: usize| -> bool {
        if d1 != d2 {
            return d1 < d2;
        }
        let k1 = (order[a1].min(order[b1]), order[a1].max(order[b1]));
        let k2 = (order[a2].min(order[b2]), order[a2].max(order[b2]));
        k1 < k2
    };
    let compute_nn = |slot: usize, active: &Vec<bool>, dist: &Vec<f32>, order: &Vec<usize>| -> Option<(f32, usize)> {
        let mut best: Option<(f32, usize)> = None;
        for other in 0..n {
            if other == slot || !active[other] {
                continue;
            }
            let d = dist[slot * n + other];
            if !d.is_finite() {
                continue;
            }
            match best {
                None => best = Some((d, other)),
                Some((bd, bo)) => {
                    if pair_less(order, d, slot, other, bd, slot, bo) {
                        best = Some((d, other));
                    }
                }
            }
        }
        best
    };
    let mut nn: Vec<Option<(f32, usize)>> = (0..n).map(|s| compute_nn(s, &active, &dist, &order)).collect();

    while active_count > 1 {
        // Global closest pair.
        let mut best: Option<(f32, usize, usize)> = None;
        for s in 0..n {
            if !active[s] {
                continue;
            }
            if let Some((d, o)) = nn[s] {
                let better = match best {
                    None => true,
                    Some((bd, ba, bb)) => pair_less(&order, d, s, o, bd, ba, bb),
                };
                if better {
                    best = Some((d, s, o));
                }
            }
        }
        let Some((d, a, b)) = best else { break };
        if d > threshold {
            break;
        }
        // Merge b into a's slot; the merged cluster gets the next id (SwiftUI `nextClusterID`).
        let (na, nb) = (members[a].len() as f32, members[b].len() as f32);
        let moved = std::mem::take(&mut members[b]);
        // SwiftUI orders merged members left (lower id) + right.
        let (left_slot, right_slot) = if order[a] < order[b] { (a, b) } else { (b, a) };
        let merged_members: Vec<usize> = if left_slot == a {
            let mut m = std::mem::take(&mut members[a]);
            m.extend(moved);
            m
        } else {
            let mut m = moved;
            m.extend(std::mem::take(&mut members[a]));
            m
        };
        let _ = right_slot;
        members[a] = merged_members;
        active[b] = false;
        active_count -= 1;
        order[a] = next_id;
        next_id += 1;
        let kb = std::mem::take(&mut keys[b]);
        keys[a].extend(kb);
        // Lance–Williams average-linkage update (exact: non-conflicting clusters have every
        // pairwise item distance).
        for k in 0..n {
            if !active[k] || k == a {
                continue;
            }
            let dak = dist[a * n + k];
            let dbk = dist[b * n + k];
            let merged = if conflict_keys.is_some() && conflicts(&keys, a, k) {
                f32::INFINITY
            } else if dak.is_finite() && dbk.is_finite() {
                (na * dak + nb * dbk) / (na + nb)
            } else {
                f32::INFINITY
            };
            dist[a * n + k] = merged;
            dist[k * n + a] = merged;
        }
        for k in 0..n {
            dist[b * n + k] = f32::INFINITY;
            dist[k * n + b] = f32::INFINITY;
        }
        // Refresh nearest neighbours that may have changed.
        nn[b] = None;
        nn[a] = compute_nn(a, &active, &dist, &order);
        for k in 0..n {
            if !active[k] || k == a {
                continue;
            }
            match nn[k] {
                Some((_, p)) if p == a || p == b => nn[k] = compute_nn(k, &active, &dist, &order),
                _ => {
                    let dka = dist[k * n + a];
                    if dka.is_finite() {
                        let better = match nn[k] {
                            None => true,
                            Some((bd, bo)) => pair_less(&order, dka, k, a, bd, k, bo),
                        };
                        if better {
                            nn[k] = Some((dka, a));
                        }
                    }
                }
            }
        }
    }

    let mut out: Vec<(usize, Vec<usize>)> = (0..n)
        .filter(|s| active[*s])
        .map(|s| (order[s], std::mem::take(&mut members[s])))
        .collect();
    out.sort_by_key(|(id, _)| *id);
    out.into_iter().map(|(_, m)| m).collect()
}

/// Average-linkage distance between two face sets (`HierarchicalClusterer.averageLinkage`).
pub fn average_linkage(a: &[&[f32]], b: &[&[f32]]) -> Option<f32> {
    let mut total = 0.0f32;
    let mut count = 0usize;
    for x in a {
        for y in b {
            if let Some(d) = cosine_distance(x, y) {
                total += d;
                count += 1;
            }
        }
    }
    (count > 0).then(|| total / count as f32)
}

// ── Quality-gated two-pass clustering ───────────────────────────────────────────────────────

fn quality(face: &FaceDetection) -> f32 {
    face.quality_score
}

/// `clusterFacesQualityGated`: pass 1 clusters faces with quality ≥ 0.5 by average linkage
/// (representative = best quality); pass 2 attaches each other face to the group whose
/// representative is closest (below the threshold, honoring the photo and rejection rules),
/// or makes it a singleton.
pub fn cluster_faces_quality_gated(faces: &[&FaceDetection], threshold: f32) -> Vec<FaceCluster> {
    if faces.is_empty() {
        return Vec::new();
    }
    let (high, low): (Vec<&FaceDetection>, Vec<&FaceDetection>) = faces
        .iter()
        .copied()
        .partition(|f| quality(f) >= defaults::QUALITY_GATE_THRESHOLD);
    let high_by_id: HashMap<FaceId, &FaceDetection> = high.iter().map(|f| (f.id, *f)).collect();

    let mut groups: Vec<FaceCluster> = Vec::new();
    if !high.is_empty() {
        let keys: Vec<String> = high.iter().map(|f| photo_key(f).to_string()).collect();
        let clusters = hierarchical_cluster(high.len(), threshold, Some(&keys), |i, j| {
            cosine_distance(&high[i].embedding, &high[j].embedding)
        });
        for members in clusters {
            let mut sorted: Vec<&FaceDetection> = members.iter().map(|&i| high[i]).collect();
            // Stable sort: equal qualities keep cluster order, like Swift's `sorted`.
            sorted.sort_by(|a, b| quality(b).total_cmp(&quality(a)));
            let Some(rep) = sorted.first() else { continue };
            let mut group = FaceCluster::new(FaceId::new(), None, members.iter().map(|&i| high[i].id).collect());
            group.representative_face_id = Some(rep.id);
            groups.push(group);
        }
    }
    let mut group_photos: Vec<HashSet<String>> = groups
        .iter()
        .map(|g| {
            g.face_ids
                .iter()
                .filter_map(|id| high_by_id.get(id).map(|f| photo_key(f).to_string()))
                .collect()
        })
        .collect();

    for face in low {
        let mut best: Option<(usize, f32)> = None;
        if !face.embedding.is_empty() {
            let mut best_distance = threshold;
            for (index, group) in groups.iter().enumerate() {
                if group_photos[index].contains(photo_key(face)) || face.has_rejected(group.id) {
                    continue;
                }
                let Some(rep) = group.representative_face_id.and_then(|r| high_by_id.get(&r)) else {
                    continue;
                };
                let Some(d) = cosine_distance(&face.embedding, &rep.embedding) else {
                    continue;
                };
                if d < best_distance {
                    best_distance = d;
                    best = Some((index, d));
                }
            }
        }
        match best {
            Some((index, _)) => {
                groups[index].face_ids.push(face.id);
                group_photos[index].insert(photo_key(face).to_string());
            }
            None => {
                let mut g = FaceCluster::new(FaceId::new(), None, vec![face.id]);
                g.representative_face_id = Some(face.id);
                groups.push(g);
                group_photos.push(HashSet::from([photo_key(face).to_string()]));
            }
        }
    }
    groups
}

/// Running sum of a group's normalized embeddings: `1 - dot(v, sum)/n` is the average cosine
/// distance from `v` to every member (`GroupEmbeddingAccumulator`).
#[derive(Default, Clone)]
struct Accumulator {
    sum: Vec<f32>,
    count: usize,
}

impl Accumulator {
    fn add(&mut self, v: &[f32]) {
        if v.is_empty() {
            return;
        }
        if self.sum.is_empty() {
            self.sum = v.to_vec();
            self.count = 1;
            return;
        }
        if self.sum.len() != v.len() {
            return;
        }
        for (s, x) in self.sum.iter_mut().zip(v) {
            *s += x;
        }
        self.count += 1;
    }

    fn average_distance(&self, v: &[f32]) -> Option<f32> {
        if self.count == 0 || self.sum.len() != v.len() {
            return None;
        }
        Some((1.0 - dot(v, &self.sum) / self.count as f32).clamp(0.0, 2.0))
    }
}

/// `clusterFacesWithAlgorithm`: assign each of `new_face_ids` (which must not be in any group
/// yet) to the nearest existing group by average cosine distance, then cluster the leftovers
/// with the quality-gated pass and append those groups. Updates `cluster_id` on the faces.
/// Returns the ids of groups created.
pub fn cluster_faces_with_algorithm(db: &mut FaceDatabase, new_face_ids: &[FaceId], threshold: f32) -> Vec<GroupId> {
    if new_face_ids.is_empty() {
        return Vec::new();
    }
    let face_index: HashMap<FaceId, usize> = db.detections.iter().enumerate().map(|(i, d)| (d.id, i)).collect();

    let mut accumulators: HashMap<GroupId, Accumulator> = HashMap::new();
    let mut photos: HashMap<GroupId, HashSet<String>> = HashMap::new();
    for group in &db.clusters {
        let mut acc = Accumulator::default();
        let mut set = HashSet::new();
        for fid in &group.face_ids {
            let Some(&i) = face_index.get(fid) else { continue };
            let f = &db.detections[i];
            set.insert(photo_key(f).to_string());
            acc.add(&f.embedding);
        }
        if acc.count > 0 {
            accumulators.insert(group.id, acc);
        }
        photos.insert(group.id, set);
    }

    let mut remaining: Vec<FaceId> = Vec::new();
    for fid in new_face_ids {
        let Some(&fi) = face_index.get(fid) else { continue };
        let face = &db.detections[fi];
        if face.embedding.is_empty() {
            remaining.push(*fid);
            continue;
        }
        let mut best: Option<(usize, f32)> = None;
        let mut runner_up: Option<(usize, f32)> = None;
        for (index, group) in db.clusters.iter().enumerate() {
            if photos.get(&group.id).is_some_and(|p| p.contains(photo_key(face))) || face.has_rejected(group.id) {
                continue;
            }
            let Some(d) = accumulators.get(&group.id).and_then(|a| a.average_distance(&face.embedding)) else {
                continue;
            };
            if d >= threshold {
                continue;
            }
            if d < best.map_or(f32::INFINITY, |b| b.1) {
                runner_up = best;
                best = Some((index, d));
            } else if d < runner_up.map_or(f32::INFINITY, |r| r.1) {
                runner_up = Some((index, d));
            }
        }
        if let (Some(b), Some(r)) = (best, runner_up)
            && r.1 - b.1 < defaults::AMBIGUOUS_ASSIGNMENT_MARGIN
            && are_known_distinct(&db.clusters[b.0], &db.clusters[r.0])
        {
            remaining.push(*fid);
            continue;
        }
        match best {
            Some((index, _)) => {
                let gid = db.clusters[index].id;
                let embedding = db.detections[fi].embedding.clone();
                let key = photo_key(&db.detections[fi]).to_string();
                db.clusters[index].face_ids.push(*fid);
                accumulators.entry(gid).or_default().add(&embedding);
                photos.entry(gid).or_default().insert(key);
                db.detections[fi].cluster_id = gid;
            }
            None => remaining.push(*fid),
        }
    }

    let mut created = Vec::new();
    if !remaining.is_empty() {
        let faces: Vec<&FaceDetection> = remaining
            .iter()
            .filter_map(|id| face_index.get(id).map(|&i| &db.detections[i]))
            .collect();
        let new_groups = cluster_faces_quality_gated(&faces, threshold);
        let assignments: Vec<(FaceId, GroupId)> = new_groups
            .iter()
            .flat_map(|g| g.face_ids.iter().map(move |f| (*f, g.id)))
            .collect();
        for (fid, gid) in assignments {
            if let Some(&i) = face_index.get(&fid) {
                db.detections[i].cluster_id = gid;
            }
        }
        created.extend(new_groups.iter().map(|g| g.id));
        db.clusters.extend(new_groups);
    }
    created
}

// ── Merge and refinement suggestions ────────────────────────────────────────────────────────

/// SwiftUI `MergeSuggestion`: two groups that might be one person.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeSuggestion {
    pub group1: GroupId,
    pub group2: GroupId,
    /// `1 - average distance`, higher = more similar.
    pub similarity: f32,
}

fn group_vectors<'a>(db: &'a FaceDatabase, faces: &HashMap<FaceId, &'a FaceDetection>, g: &FaceCluster) -> Vec<&'a [f32]> {
    let _ = db;
    g.face_ids
        .iter()
        .filter_map(|f| faces.get(f))
        .map(|d| d.embedding.as_slice())
        .filter(|e| !e.is_empty())
        .collect()
}

/// `computeMergeSuggestions`: pairs of groups whose average linkage is in
/// `(threshold, threshold * 1.15]`, excluding pairs the user told apart. Sorted best first.
pub fn compute_merge_suggestions(db: &FaceDatabase, threshold: f32) -> Vec<MergeSuggestion> {
    let faces: HashMap<FaceId, &FaceDetection> = db.detections.iter().map(|d| (d.id, d)).collect();
    let vectors: Vec<Vec<&[f32]>> = db.clusters.iter().map(|g| group_vectors(db, &faces, g)).collect();
    let margin = threshold * defaults::MERGE_SUGGESTION_MARGIN;
    let mut out = Vec::new();
    for i in 0..db.clusters.len() {
        for j in (i + 1)..db.clusters.len() {
            let (a, b) = (&db.clusters[i], &db.clusters[j]);
            if are_known_distinct(a, b) || merge_is_ruled_out(a, b, &faces) {
                continue;
            }
            if a.face_ids.is_empty() || b.face_ids.is_empty() {
                continue;
            }
            let d = average_linkage(&vectors[i], &vectors[j]).unwrap_or(f32::INFINITY);
            if d > threshold && d <= threshold + margin {
                out.push(MergeSuggestion {
                    group1: a.id,
                    group2: b.id,
                    similarity: (1.0 - d).max(0.0),
                });
            }
        }
    }
    out.sort_by(|x, y| y.similarity.total_cmp(&x.similarity));
    out
}

/// `computeRefinementSuggestions`: for each unnamed group, the closest named group within
/// `threshold * 1.15` (user-named) or `threshold` (auto-named from Known People).
/// `group1` is the named group.
#[allow(dead_code)] // SwiftUI 8fce56c6 has no UI calling `refineWithNamedGroups` either
pub fn compute_refinement_suggestions(db: &FaceDatabase, threshold: f32) -> Vec<MergeSuggestion> {
    let faces: HashMap<FaceId, &FaceDetection> = db.detections.iter().map(|d| (d.id, d)).collect();
    let named: Vec<&FaceCluster> = db.clusters.iter().filter(|g| g.name.is_some()).collect();
    let unnamed: Vec<&FaceCluster> = db.clusters.iter().filter(|g| g.name.is_none()).collect();
    if named.is_empty() || unnamed.is_empty() {
        return Vec::new();
    }
    let named_vectors: Vec<Vec<&[f32]>> = named.iter().map(|g| group_vectors(db, &faces, g)).collect();
    let mut out = Vec::new();
    for u in unnamed {
        let uv = group_vectors(db, &faces, u);
        if u.face_ids.is_empty() {
            continue;
        }
        let mut best: Option<(&FaceCluster, f32)> = None;
        for (k, n) in named.iter().enumerate() {
            if merge_is_ruled_out(u, n, &faces) || n.face_ids.is_empty() {
                continue;
            }
            let d = average_linkage(&uv, &named_vectors[k]).unwrap_or(f32::INFINITY);
            let limit = if n.auto_named_from_known_people { threshold } else { threshold * 1.15 };
            if d <= limit && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((n, d));
            }
        }
        if let Some((n, d)) = best {
            out.push(MergeSuggestion {
                group1: n.id,
                group2: u.id,
                similarity: (1.0 - d).max(0.0),
            });
        }
    }
    out.sort_by(|x, y| y.similarity.total_cmp(&x.similarity));
    out
}

#[cfg(test)]
mod tests {
    //! Port of SwiftUI `FaceClusteringRulesTests` (and the clustering parts of
    //! `FaceDetectionServiceTests`).
    use super::*;

    fn unit(angle_deg: f32) -> Vec<f32> {
        // 2-D unit vectors padded to 4-D: cosine distance = 1 - cos(angle difference).
        let r = angle_deg.to_radians();
        vec![r.cos(), r.sin(), 0.0, 0.0]
    }

    fn face(photo: &str, v: Vec<f32>, q: f32) -> FaceDetection {
        FaceDetection {
            id: FaceId::new(),
            photo_name: photo.to_string(),
            quality_score: q,
            embedding: v,
            ..Default::default()
        }
    }

    #[test]
    fn hierarchical_clustering_groups_close_items_and_respects_conflicts() {
        let vs = [unit(0.0), unit(5.0), unit(90.0), unit(93.0)];
        let groups = hierarchical_cluster(4, 0.2, None, |i, j| cosine_distance(&vs[i], &vs[j]));
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().any(|g| g.contains(&0) && g.contains(&1)));
        // Same photo for 0 and 1: never grouped.
        let keys = vec!["a".to_string(), "a".into(), "b".into(), "c".into()];
        let groups = hierarchical_cluster(4, 0.2, Some(&keys), |i, j| cosine_distance(&vs[i], &vs[j]));
        assert!(!groups.iter().any(|g| g.contains(&0) && g.contains(&1)));
        assert!(groups.iter().any(|g| g.contains(&2) && g.contains(&3)));
    }

    #[test]
    fn faces_from_one_photo_never_share_a_group() {
        let a = face("p1.jpg", unit(0.0), 0.9);
        let b = face("p1.jpg", unit(1.0), 0.9);
        let c = face("p2.jpg", unit(2.0), 0.9);
        let groups = cluster_faces_quality_gated(&[&a, &b, &c], 0.65);
        for g in &groups {
            assert!(!(g.face_ids.contains(&a.id) && g.face_ids.contains(&b.id)));
        }
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn low_quality_faces_attach_to_the_closest_representative() {
        let a = face("p1.jpg", unit(0.0), 0.9);
        let b = face("p2.jpg", unit(3.0), 0.8);
        let low = face("p3.jpg", unit(10.0), 0.1);
        let far = face("p4.jpg", unit(120.0), 0.1);
        let groups = cluster_faces_quality_gated(&[&a, &b, &low, &far], 0.65);
        let main = groups.iter().find(|g| g.face_ids.contains(&a.id)).unwrap();
        assert!(main.face_ids.contains(&low.id));
        assert_eq!(main.representative_face_id, Some(a.id));
        assert!(groups.iter().any(|g| g.face_ids == vec![far.id]));
    }

    fn db_with(groups: Vec<(Option<&str>, Vec<FaceDetection>)>) -> FaceDatabase {
        let mut db = FaceDatabase::new();
        for (name, faces) in groups {
            let gid = FaceId::new();
            let ids: Vec<FaceId> = faces.iter().map(|f| f.id).collect();
            for mut f in faces {
                f.cluster_id = gid;
                db.detections.push(f);
            }
            db.clusters.push(FaceCluster::new(gid, name.map(str::to_string), ids));
        }
        db
    }

    #[test]
    fn incremental_assignment_uses_average_linkage_and_skips_rejected_groups() {
        let mut db = db_with(vec![
            (Some("Ola"), vec![face("a.jpg", unit(0.0), 0.9), face("b.jpg", unit(4.0), 0.9)]),
            (Some("Kari"), vec![face("c.jpg", unit(90.0), 0.9)]),
        ]);
        let ola = db.clusters[0].id;
        let mut new = face("d.jpg", unit(2.0), 0.9);
        new.cluster_id = FaceId::NIL;
        let nid = new.id;
        db.detections.push(new);
        cluster_faces_with_algorithm(&mut db, &[nid], 0.65);
        assert_eq!(db.detections.iter().find(|d| d.id == nid).unwrap().cluster_id, ola);

        // A face the user took out of Ola never goes back on its own.
        let mut back = face("e.jpg", unit(1.0), 0.9);
        back.rejected_cluster_ids = vec![ola];
        let bid = back.id;
        db.detections.push(back);
        cluster_faces_with_algorithm(&mut db, &[bid], 0.65);
        assert_ne!(db.detections.iter().find(|d| d.id == bid).unwrap().cluster_id, ola);

        // Same photo as a member: not assigned there.
        let same_photo = face("a.jpg", unit(1.0), 0.9);
        let sid = same_photo.id;
        db.detections.push(same_photo);
        cluster_faces_with_algorithm(&mut db, &[sid], 0.65);
        assert_ne!(db.detections.iter().find(|d| d.id == sid).unwrap().cluster_id, ola);
    }

    #[test]
    fn near_tie_between_known_distinct_groups_leaves_face_unassigned() {
        let mut db = db_with(vec![
            (Some("Ola"), vec![face("a.jpg", unit(0.0), 0.9)]),
            (Some("Per"), vec![face("b.jpg", unit(40.0), 0.9)]),
        ]);
        let (ola, per) = (db.clusters[0].id, db.clusters[1].id);
        let mid = face("c.jpg", unit(20.0), 0.9);
        let mid_id = mid.id;
        db.detections.push(mid);
        cluster_faces_with_algorithm(&mut db, &[mid_id], 0.65);
        let gid = db.detections.iter().find(|d| d.id == mid_id).unwrap().cluster_id;
        assert!(gid != ola && gid != per, "left out of both named groups");
        let g = db.clusters.iter().find(|g| g.id == gid).unwrap();
        assert_eq!(g.face_ids, vec![mid_id]);

        // Two unnamed groups that close are probably one person split in two: no hold-back.
        let mut db = db_with(vec![
            (None, vec![face("a.jpg", unit(0.0), 0.9)]),
            (None, vec![face("b.jpg", unit(40.0), 0.9)]),
        ]);
        let (a, b) = (db.clusters[0].id, db.clusters[1].id);
        let mid = face("c.jpg", unit(20.0), 0.9);
        let mid_id = mid.id;
        db.detections.push(mid);
        cluster_faces_with_algorithm(&mut db, &[mid_id], 0.65);
        let gid = db.detections.iter().find(|d| d.id == mid_id).unwrap().cluster_id;
        assert!(gid == a || gid == b, "joined one of the unnamed groups");
    }

    #[test]
    fn merge_suggestions_skip_pairs_the_user_told_apart() {
        // Distance between the two groups ≈ 1 - cos(70°) ≈ 0.658: just past 0.65.
        let mut db = db_with(vec![
            (None, vec![face("a.jpg", unit(0.0), 0.9)]),
            (None, vec![face("b.jpg", unit(70.0), 0.9)]),
        ]);
        let s = compute_merge_suggestions(&db, 0.65);
        assert_eq!(s.len(), 1);
        let other = db.clusters[1].id;
        db.clusters[0].not_same_person_as_cluster_ids.push(other);
        assert!(compute_merge_suggestions(&db, 0.65).is_empty());
        db.clusters[0].not_same_person_as_cluster_ids.clear();
        let first_group = db.clusters[0].id;
        let bface = db.clusters[1].face_ids[0];
        db.detections.iter_mut().find(|d| d.id == bface).unwrap().note_rejected(first_group);
        assert!(compute_merge_suggestions(&db, 0.65).is_empty());
    }

    #[test]
    fn refinement_uses_relaxed_threshold_only_for_user_names() {
        let mut db = db_with(vec![
            (Some("Ola"), vec![face("a.jpg", unit(0.0), 0.9)]),
            (None, vec![face("b.jpg", unit(72.0), 0.9)]),
        ]);
        // d ≈ 0.691: inside 0.65 * 1.15 = 0.7475, outside 0.65.
        assert_eq!(compute_refinement_suggestions(&db, 0.65).len(), 1);
        db.clusters[0].auto_named_from_known_people = true;
        assert!(compute_refinement_suggestions(&db, 0.65).is_empty());
    }
}
