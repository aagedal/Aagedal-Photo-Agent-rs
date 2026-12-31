//! Port of SwiftUI `FaceMatchDoubtEvaluator`: faces whose place in their group deserves a
//! second look (the "?" marker and the review queue's doubt questions).

use crate::face_clustering::{defaults, dot, photo_key};
use crate::face_id::{FaceId, GroupId};
use crate::faces::{FaceCluster, FaceDetection};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub struct DoubtCandidate {
    pub name: String,
    pub group_id: GroupId,
}

/// `FaceMatchDoubt`.
#[derive(Debug, Clone, PartialEq)]
pub enum FaceMatchDoubt {
    /// The face only loosely resembles the other faces in its group.
    WeakResemblance,
    /// The face resembles another named person more than the group it is in.
    CloserTo { name: String, group_id: GroupId },
    /// An unmatched face that would fit one or two named people.
    CouldBe(Vec<DoubtCandidate>),
}

impl FaceMatchDoubt {
    pub fn explanation(&self) -> String {
        match self {
            FaceMatchDoubt::WeakResemblance => {
                tr!("Uncertain match: this face only loosely resembles the others in the group.").to_string()
            }
            FaceMatchDoubt::CloserTo { name, .. } => {
                tr!("Uncertain match: this face looks more like %@.", name)
            }
            FaceMatchDoubt::CouldBe(candidates) => {
                let names = candidates
                    .iter()
                    .map(|c| c.name.clone())
                    .reduce(|a, b| tr!("%@ or %@", a, b))
                    .unwrap_or_default();
                tr!("Unmatched face that looks like %@.", names)
            }
        }
    }

    /// Review-queue ranking: `closerTo` 0, `couldBe` 1, `weakResemblance` 2.
    #[allow(dead_code)] // review queue ordering
    pub fn rank(&self) -> u8 {
        match self {
            FaceMatchDoubt::CloserTo { .. } => 0,
            FaceMatchDoubt::CouldBe(_) => 1,
            FaceMatchDoubt::WeakResemblance => 2,
        }
    }
}

struct Member<'a> {
    face: &'a FaceDetection,
    vector: &'a [f32],
}

struct Entry<'a> {
    group: &'a FaceCluster,
    name_key: String,
    members: Vec<Member<'a>>,
    sum: Vec<f32>,
    photos: HashSet<&'a str>,
}

/// `FaceMatchDoubtEvaluator.evaluate` over the given groups and (visible) faces.
pub fn evaluate(groups: &[FaceCluster], faces: &[&FaceDetection]) -> HashMap<FaceId, FaceMatchDoubt> {
    evaluate_with(
        groups,
        faces,
        defaults::UNCERTAIN_MATCH_DISTANCE,
        defaults::CLUSTERING_THRESHOLD,
    )
}

pub fn evaluate_with(
    groups: &[FaceCluster],
    faces: &[&FaceDetection],
    weak_distance: f32,
    match_distance: f32,
) -> HashMap<FaceId, FaceMatchDoubt> {
    let mut by_id: HashMap<FaceId, &FaceDetection> = HashMap::new();
    for f in faces {
        by_id.entry(f.id).or_insert(*f);
    }
    let mut dimension: Option<usize> = None;
    let mut singles: Vec<(&FaceCluster, Member)> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    for group in groups {
        let mut members: Vec<Member> = Vec::new();
        let mut sum: Vec<f32> = Vec::new();
        for fid in &group.face_ids {
            let Some(face) = by_id.get(fid) else { continue };
            let v = face.embedding.as_slice();
            if v.is_empty() || dimension.is_some_and(|d| d != v.len()) {
                continue;
            }
            dimension = Some(v.len());
            if sum.is_empty() {
                sum = v.to_vec();
            } else {
                for (s, x) in sum.iter_mut().zip(v) {
                    *s += x;
                }
            }
            members.push(Member { face, vector: v });
        }
        let key = group.name.as_deref().unwrap_or("").trim().to_lowercase();
        if group.face_ids.len() == 1 && members.len() == 1 && key.is_empty() && !group.user_created {
            singles.push((group, Member { face: members[0].face, vector: members[0].vector }));
        }
        if members.len() > 1 || (!key.is_empty() && members.len() == 1) {
            let photos = members.iter().map(|m| photo_key(m.face)).collect();
            entries.push(Entry { group, name_key: key, members, sum, photos });
        }
    }

    let named: Vec<&Entry> = entries.iter().filter(|e| !e.name_key.is_empty()).collect();
    let may_join = |face: &FaceDetection, other: &Entry| -> bool {
        !face.has_rejected(other.group.id) && !other.photos.contains(photo_key(face))
    };

    let mut doubts = HashMap::new();
    for entry in entries.iter().filter(|e| e.members.len() > 1) {
        for member in &entry.members {
            if member.face.confirmed_cluster_id == Some(entry.group.id) {
                continue;
            }
            let v = member.vector;
            let own = 1.0 - (dot(v, &entry.sum) - dot(v, v)) / (entry.members.len() - 1) as f32;
            let mut closest: Option<(&str, GroupId, f32)> = None;
            if !entry.name_key.is_empty() {
                for other in &named {
                    if other.name_key == entry.name_key || !may_join(member.face, other) {
                        continue;
                    }
                    let d = 1.0 - dot(v, &other.sum) / other.members.len() as f32;
                    if d < own && d < closest.map_or(f32::INFINITY, |c| c.2) {
                        closest = Some((other.group.name.as_deref().unwrap_or(""), other.group.id, d));
                    }
                }
            }
            match closest {
                Some((name, gid, d)) if d < match_distance => {
                    doubts.insert(
                        member.face.id,
                        FaceMatchDoubt::CloserTo {
                            name: name.to_string(),
                            group_id: gid,
                        },
                    );
                }
                _ if own >= weak_distance => {
                    doubts.insert(member.face.id, FaceMatchDoubt::WeakResemblance);
                }
                _ => {}
            }
        }
    }

    for (group, member) in &singles {
        if member.face.confirmed_cluster_id == Some(group.id) {
            continue;
        }
        let v = member.vector;
        let mut scored: Vec<(&Entry, f32)> = named
            .iter()
            .filter(|other| may_join(member.face, other))
            .filter_map(|other| {
                let d = 1.0 - dot(v, &other.sum) / other.members.len() as f32;
                (d < match_distance).then_some((*other, d))
            })
            .collect();
        scored.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut seen = HashSet::new();
        let mut candidates = Vec::new();
        for (other, _) in scored {
            if !seen.insert(other.name_key.clone()) {
                continue;
            }
            candidates.push(DoubtCandidate {
                name: other.group.name.clone().unwrap_or_default(),
                group_id: other.group.id,
            });
            if candidates.len() == 2 {
                break;
            }
        }
        if !candidates.is_empty() {
            doubts.insert(member.face.id, FaceMatchDoubt::CouldBe(candidates));
        }
    }
    doubts
}

#[cfg(test)]
mod tests {
    //! Port of SwiftUI `FaceMatchDoubtTests`.
    use super::*;

    fn unit(deg: f32) -> Vec<f32> {
        let r = deg.to_radians();
        vec![r.cos(), r.sin(), 0.0]
    }

    fn face(photo: &str, deg: f32) -> FaceDetection {
        FaceDetection {
            id: FaceId::new(),
            photo_name: photo.into(),
            embedding: unit(deg),
            quality_score: 0.9,
            ..Default::default()
        }
    }

    fn group(name: Option<&str>, faces: &[&FaceDetection]) -> FaceCluster {
        FaceCluster::new(FaceId::new(), name.map(str::to_string), faces.iter().map(|f| f.id).collect())
    }

    #[test]
    fn weak_member_is_flagged_and_confirmed_face_is_not() {
        let a = face("1", 0.0);
        let b = face("2", 3.0);
        let c = face("3", 75.0); // avg distance to a,b ≈ 0.72
        let g = group(Some("Ola"), &[&a, &b, &c]);
        let doubts = evaluate(&[g.clone()], &[&a, &b, &c]);
        assert_eq!(doubts.get(&c.id), Some(&FaceMatchDoubt::WeakResemblance));
        assert!(!doubts.contains_key(&a.id));
        assert_eq!(
            doubts[&c.id].explanation(),
            "Uncertain match: this face only loosely resembles the others in the group."
        );
        let mut c2 = c.clone();
        c2.confirmed_cluster_id = Some(g.id);
        let doubts = evaluate(&[g], &[&a, &b, &c2]);
        assert!(!doubts.contains_key(&c.id), "This Match Is Right silences the doubt");
    }

    #[test]
    fn member_closer_to_another_named_person_says_so() {
        let a = face("1", 0.0);
        let b = face("2", 2.0);
        let stray = face("3", 58.0);
        let k1 = face("4", 60.0);
        let k2 = face("5", 62.0);
        let ola = group(Some("Ola"), &[&a, &b, &stray]);
        let kari = group(Some("Kari"), &[&k1, &k2]);
        let doubts = evaluate(&[ola, kari.clone()], &[&a, &b, &stray, &k1, &k2]);
        assert_eq!(
            doubts.get(&stray.id),
            Some(&FaceMatchDoubt::CloserTo { name: "Kari".into(), group_id: kari.id })
        );
        assert_eq!(doubts[&stray.id].explanation(), "Uncertain match: this face looks more like Kari.");

        // Not offered when the face was taken out of Kari, or Kari already has its photo.
        let mut s2 = stray.clone();
        s2.note_rejected(kari.id);
        let ola2 = group(Some("Ola"), &[&a, &b, &s2]);
        let doubts = evaluate(&[ola2, kari.clone()], &[&a, &b, &s2, &k1, &k2]);
        assert_ne!(doubts.get(&stray.id).map(|d| d.rank()), Some(0));
    }

    #[test]
    fn unmatched_single_lists_up_to_two_named_candidates() {
        let o1 = face("1", 0.0);
        let o2 = face("2", 2.0);
        let k1 = face("3", 30.0);
        let k2 = face("4", 32.0);
        let p1 = face("5", 34.0);
        let single = face("6", 20.0);
        let groups = vec![
            group(Some("Ola"), &[&o1, &o2]),
            group(Some("Kari"), &[&k1, &k2]),
            group(Some("Per"), &[&p1]),
            group(None, &[&single]),
        ];
        let doubts = evaluate(&groups, &[&o1, &o2, &k1, &k2, &p1, &single]);
        match doubts.get(&single.id) {
            Some(FaceMatchDoubt::CouldBe(c)) => {
                assert_eq!(c.len(), 2);
                assert_eq!(c[0].name, "Kari");
                assert_eq!(c[1].name, "Per");
            }
            other => panic!("expected couldBe, got {other:?}"),
        }
        assert_eq!(
            doubts[&single.id].explanation(),
            "Unmatched face that looks like Kari or Per."
        );
        // A user-created single is not "unmatched".
        let mut g = groups.clone();
        g[3].user_created = true;
        assert!(!evaluate(&g, &[&o1, &o2, &k1, &k2, &p1, &single]).contains_key(&single.id));
    }
}
