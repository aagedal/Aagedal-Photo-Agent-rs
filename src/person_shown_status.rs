//! How far the face names have reached the photos' Person Shown (SwiftUI PR #187,
//! `FaceRecognitionViewModel.PersonShownWriteStatus` and `PersonShownWriteStatusViews.swift`).
//!
//! A face group records the exact name this app (or SwiftUI) wrote into each photo in its
//! `appliedPersonShownNames` (`{filename: name}`), kept in [`FaceCluster::extra`] so both apps
//! read and write the same JSON. A (photo, group) pair is *pending* when the name Write Names
//! would write for the group is not the one recorded for that photo.
//!
//! Face groups only: confirmed jersey players are written by Write Names too, but nothing
//! records which of their names already landed, so they are never counted as written or
//! pending.

use std::collections::{HashMap, HashSet};

use crate::faces::{FaceCluster, FaceDatabase};
use crate::swift_url::{Form, normalize};

/// The JSON key of a group's per-photo applied names (SwiftUI `FaceGroup.appliedPersonShownNames`).
pub const APPLIED_NAMES_KEY: &str = "appliedPersonShownNames";

/// Filename identity for matching photos. Swift compares strings by canonical equivalence, so
/// a filename stored decomposed (as macOS file systems hand them out) still matches.
pub fn photo_key(file_name: &str) -> String {
    normalize(file_name, Form::Nfc)
}

/// The name Write Names writes for a group (SwiftUI `splitPersonNames(rawName).first`): one
/// person, one Person Shown entry, trimmed. A Photo Mechanic style "Last, First" stays whole.
pub fn applied_name(group: &FaceCluster) -> Option<&str> {
    if group.ignored {
        return None;
    }
    group.name.as_deref().map(str::trim).filter(|n| !n.is_empty())
}

impl FaceCluster {
    /// The name this app wrote for this group into the photo `file_name`, if any
    /// (`appliedPersonShownName(forPhoto:)`).
    pub fn applied_person_shown_name(&self, file_name: &str) -> Option<&str> {
        let serde_json::Value::Object(map) = self.extra.get(APPLIED_NAMES_KEY)? else {
            return None;
        };
        if let Some(v) = map.get(file_name) {
            return v.as_str();
        }
        let key = photo_key(file_name);
        map.iter().find(|(k, _)| photo_key(k) == key).and_then(|(_, v)| v.as_str())
    }

    /// Sets (or, with `None`, clears) the recorded applied name for one photo
    /// (`setAppliedPersonShownName(_:forPhoto:)`). Returns whether anything changed.
    pub fn set_applied_person_shown_name(&mut self, name: Option<&str>, file_name: &str) -> bool {
        let mut map = match self.extra.remove(APPLIED_NAMES_KEY) {
            Some(serde_json::Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        };
        // An entry stored under another Unicode form of the same filename is this photo's.
        let key = photo_key(file_name);
        let existing = map.keys().find(|k| k.as_str() == file_name || photo_key(k) == key).cloned();
        let before = existing.as_ref().and_then(|k| map.get(k)).cloned();
        let changed = match name {
            Some(name) => {
                let stored_key = existing.unwrap_or_else(|| file_name.to_string());
                let changed = before.as_ref().and_then(|v| v.as_str()) != Some(name);
                map.insert(stored_key, serde_json::Value::String(name.to_string()));
                changed
            }
            None => {
                if let Some(k) = existing {
                    map.remove(&k);
                }
                before.is_some()
            }
        };
        if !map.is_empty() {
            self.extra.insert(APPLIED_NAMES_KEY.to_string(), serde_json::Value::Object(map));
        }
        changed
    }
}

/// Records `name` as written for every named, non-excluded group with a face in `file_name`
/// (the face-group half of SwiftUI's `appliedNameUpdates` after Write Names). Returns whether
/// any record changed.
pub fn record_written_names(db: &mut FaceDatabase, file_name: &str) -> bool {
    let key = photo_key(file_name);
    let groups: HashSet<_> = db
        .detections
        .iter()
        .filter(|d| d.photo_name == file_name || photo_key(&d.photo_name) == key)
        .map(|d| d.cluster_id)
        .collect();
    let mut changed = false;
    for cluster in db.clusters.iter_mut().filter(|c| groups.contains(&c.id)) {
        let Some(name) = applied_name(cluster).map(str::to_string) else { continue };
        changed |= cluster.set_applied_person_shown_name(Some(&name), file_name);
    }
    changed
}

/// How far the face names have reached the photos' Person Shown, for the browser's photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PersonShownWriteStatus {
    /// Distinct names of named, non-excluded groups with a face in the browser's photos.
    pub named_people_count: usize,
    /// Photos where every group name Write Names would write is already written.
    pub written_photo_count: usize,
    /// Photos with at least one group name Write Names would still write.
    pub pending_photo_count: usize,
}

impl PersonShownWriteStatus {
    pub const EMPTY: Self = Self { named_people_count: 0, written_photo_count: 0, pending_photo_count: 0 };

    pub fn has_names(&self) -> bool {
        self.named_people_count > 0
    }

    /// Mirrors the face-group half of Write Names: a (photo, group) pair is pending when the
    /// photo is among `available` (photo keys, see [`photo_key`]) and the name Write Names
    /// would write for the group is not the one recorded as written to that photo.
    pub fn compute(db: &FaceDatabase, available: &HashSet<String>) -> Self {
        // The name each group would get, worked out once rather than per face; the first group
        // with an id wins, as in SwiftUI's uniquing dictionary.
        let mut applied: HashMap<_, (&FaceCluster, &str)> = HashMap::new();
        for group in &db.clusters {
            if applied.contains_key(&group.id) {
                continue;
            }
            if let Some(name) = applied_name(group) {
                applied.insert(group.id, (group, name));
            }
        }
        if applied.is_empty() {
            return Self::EMPTY;
        }
        let mut key_by_name: HashMap<&str, String> = HashMap::new();
        let mut names: HashSet<String> = HashSet::new();
        let mut named_photos: HashSet<String> = HashSet::new();
        let mut pending_photos: HashSet<String> = HashSet::new();
        for face in &db.detections {
            let Some(&(group, name)) = applied.get(&face.cluster_id) else { continue };
            let key = key_by_name.entry(face.photo_name.as_str()).or_insert_with(|| photo_key(&face.photo_name));
            if !available.contains(key.as_str()) {
                continue;
            }
            names.insert(name.to_lowercase());
            named_photos.insert(key.clone());
            if group.applied_person_shown_name(&face.photo_name) != Some(name) {
                pending_photos.insert(key.clone());
            }
        }
        Self {
            named_people_count: names.len(),
            written_photo_count: named_photos.difference(&pending_photos).count(),
            pending_photo_count: pending_photos.len(),
        }
    }

    // ── Text (shared by the face bar, the expanded face view and the review queue) ────────

    /// Tooltip for a Write Names button. Confirmed jersey players are not tracked, so with them
    /// around "All names are written" would be a promise the status cannot keep.
    pub fn append_help(&self, is_scanning: bool, has_untracked_players: bool) -> String {
        if is_scanning {
            return tr!("Wait for the scan to finish, then click Write Names to write names to photos").to_string();
        }
        let fallback = || tr!("Write all named faces to photo metadata (Person Shown)").to_string();
        if self.pending_photo_count == 0 && has_untracked_players {
            return fallback();
        }
        self.status_help().unwrap_or_else(fallback)
    }

    fn status_help(&self) -> Option<String> {
        match self.pending_photo_count {
            1 => Some(tr!("1 photo has names not yet written. Click to append them to Person Shown.").to_string()),
            n if n > 1 => Some(tr!(
                "%lld photos have names not yet written. Click to append them to Person Shown.",
                n
            )),
            _ => self.has_names().then(|| tr!("All names are written to photos.").to_string()),
        }
    }

    /// The button's accessibility value (also used as a short status line).
    #[allow(dead_code)] // GPUI has no accessibility value yet; kept with its SwiftUI wording.
    pub fn accessibility_value(&self) -> String {
        match self.pending_photo_count {
            1 => tr!("1 photo waiting").to_string(),
            n if n > 1 => tr!("%lld photos waiting", n),
            _ if self.has_names() => tr!("All names written").to_string(),
            _ => String::new(),
        }
    }

    /// "12 people named · 140 photos written · 23 waiting".
    pub fn summary(&self) -> String {
        let people = if self.named_people_count == 1 {
            tr!("1 person named").to_string()
        } else {
            tr!("%lld people named", self.named_people_count)
        };
        let written = if self.written_photo_count == 1 {
            tr!("1 photo written").to_string()
        } else {
            tr!("%lld photos written", self.written_photo_count)
        };
        let mut parts = vec![people, written];
        if self.pending_photo_count > 0 {
            parts.push(tr!("%lld waiting", self.pending_photo_count));
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face_id::FaceId;
    use crate::faces::FaceDetection;

    fn face(photo: &str, group: FaceId) -> FaceDetection {
        FaceDetection { id: FaceId::new(), photo_name: photo.to_string(), cluster_id: group, ..Default::default() }
    }

    fn group(id: FaceId, name: Option<&str>, faces: &[&FaceDetection], applied: &[(&str, &str)], excluded: bool) -> FaceCluster {
        let mut g = FaceCluster::new(id, name.map(str::to_string), faces.iter().map(|f| f.id).collect());
        g.ignored = excluded;
        for (photo, name) in applied {
            g.set_applied_person_shown_name(Some(name), photo);
        }
        g
    }

    fn db(faces: Vec<FaceDetection>, groups: Vec<FaceCluster>) -> FaceDatabase {
        let mut db = FaceDatabase::new();
        db.detections = faces;
        db.clusters = groups;
        db
    }

    fn paths(photos: &[&str]) -> HashSet<String> {
        photos.iter().map(|p| photo_key(p)).collect()
    }

    fn status(written: usize, pending: usize, people: usize) -> PersonShownWriteStatus {
        PersonShownWriteStatus { named_people_count: people, written_photo_count: written, pending_photo_count: pending }
    }

    #[test]
    fn written_and_renamed_groups() {
        let (alice, bob) = (FaceId::new(), FaceId::new());
        let (a1, a2, b2, b3) = (face("1.jpg", alice), face("2.jpg", alice), face("2.jpg", bob), face("3.jpg", bob));
        // Alice written everywhere; Bob was written as "Rob" before the rename, and never to 3.jpg.
        let groups = vec![
            group(alice, Some("Alice"), &[&a1, &a2], &[("1.jpg", "Alice"), ("2.jpg", "Alice")], false),
            group(bob, Some("Bob"), &[&b2, &b3], &[("2.jpg", "Rob")], false),
        ];
        let s = PersonShownWriteStatus::compute(&db(vec![a1, a2, b2, b3], groups), &paths(&["1.jpg", "2.jpg", "3.jpg"]));
        assert_eq!(s, status(1, 2, 2));
    }

    #[test]
    fn excluded_and_unnamed_groups_are_not_counted() {
        let (referee, unnamed) = (FaceId::new(), FaceId::new());
        let (r, u) = (face("1.jpg", referee), face("2.jpg", unnamed));
        let groups = vec![group(referee, Some("Ref"), &[&r], &[], true), group(unnamed, None, &[&u], &[], false)];
        let s = PersonShownWriteStatus::compute(&db(vec![r, u], groups), &paths(&["1.jpg", "2.jpg"]));
        assert_eq!(s, PersonShownWriteStatus::EMPTY);
        assert!(!s.has_names());
    }

    #[test]
    fn comma_name_is_one_person_written_whole() {
        // Photo Mechanic style "Last, First" is one person and one Person Shown entry.
        let id = FaceId::new();
        let (f1, f2) = (face("1.jpg", id), face("2.jpg", id));
        let groups = vec![group(id, Some("  Mørk, Nora "), &[&f1, &f2], &[("1.jpg", "Mørk, Nora"), ("2.jpg", "Mørk")], false)];
        let s = PersonShownWriteStatus::compute(&db(vec![f1, f2], groups), &paths(&["1.jpg", "2.jpg"]));
        assert_eq!(s, status(1, 1, 1));
    }

    #[test]
    fn photos_outside_browser_images_are_not_counted() {
        let id = FaceId::new();
        let (shown, hidden) = (face("shown.jpg", id), face("hidden.jpg", id));
        let data = db(vec![shown.clone(), hidden.clone()], vec![group(id, Some("Alice"), &[&shown, &hidden], &[], false)]);
        assert_eq!(PersonShownWriteStatus::compute(&data, &paths(&["shown.jpg"])), status(0, 1, 1));
        assert_eq!(PersonShownWriteStatus::compute(&data, &paths(&["other.jpg"])), PersonShownWriteStatus::EMPTY);
    }

    #[test]
    fn status_follows_face_edits() {
        let id = FaceId::new();
        let f = face("1.jpg", id);
        let mut data = db(vec![f.clone()], vec![group(id, Some("Alice"), &[&f], &[], false)]);
        let available = paths(&["1.jpg"]);
        assert_eq!(PersonShownWriteStatus::compute(&data, &available).pending_photo_count, 1);
        assert!(record_written_names(&mut data, "1.jpg"));
        assert!(!record_written_names(&mut data, "1.jpg"));
        assert_eq!(PersonShownWriteStatus::compute(&data, &available), status(1, 0, 1));
        data.clusters[0].name = Some("Alicia".into());
        assert_eq!(PersonShownWriteStatus::compute(&data, &available).pending_photo_count, 1);
    }

    #[test]
    fn decomposed_filenames_match_their_composed_records() {
        // SwiftUI's sample data stores "Håndball 1.jpg" decomposed in both the face URL and
        // the applied-names key; the browser lists it composed.
        let id = FaceId::new();
        let f = face("Ha\u{30a}ndball 1.jpg", id);
        let data = db(vec![f.clone()], vec![group(id, Some("Kari"), &[&f], &[("Ha\u{30a}ndball 1.jpg", "Kari")], false)]);
        assert_eq!(PersonShownWriteStatus::compute(&data, &paths(&["H\u{e5}ndball 1.jpg"])), status(1, 0, 1));
        assert_eq!(data.clusters[0].applied_person_shown_name("H\u{e5}ndball 1.jpg"), Some("Kari"));
    }

    #[test]
    fn clearing_the_last_record_removes_the_key() {
        let id = FaceId::new();
        let mut g = FaceCluster::new(id, Some("A".into()), vec![]);
        assert!(g.set_applied_person_shown_name(Some("A"), "1.jpg"));
        assert!(g.extra.contains_key(APPLIED_NAMES_KEY));
        assert!(g.set_applied_person_shown_name(None, "1.jpg"));
        assert!(!g.extra.contains_key(APPLIED_NAMES_KEY));
        assert!(!g.set_applied_person_shown_name(None, "1.jpg"));
    }

    #[test]
    fn summary_and_help_wording() {
        let s = status(140, 23, 12);
        assert_eq!(s.summary(), "12 people named · 140 photos written · 23 waiting");
        assert_eq!(status(1, 0, 1).summary(), "1 person named · 1 photo written");
        assert_eq!(
            s.append_help(false, false),
            "23 photos have names not yet written. Click to append them to Person Shown."
        );
        assert_eq!(status(1, 0, 1).append_help(false, false), "All names are written to photos.");
        assert_eq!(
            status(1, 0, 1).append_help(false, true),
            "Write all named faces to photo metadata (Person Shown)"
        );
        assert_eq!(
            PersonShownWriteStatus::EMPTY.append_help(false, false),
            "Write all named faces to photo metadata (Person Shown)"
        );
        assert_eq!(
            s.append_help(true, false),
            "Wait for the scan to finish, then click Write Names to write names to photos"
        );
        assert_eq!(status(0, 1, 1).accessibility_value(), "1 photo waiting");
        assert_eq!(PersonShownWriteStatus::EMPTY.accessibility_value(), "");
    }

    /// A big event folder: 3,000 photos, 6,000 faces, 400 named people. The status is read on
    /// every render of the face bar and the Write Names buttons (memoized per face-data
    /// revision), and recomputed after every face edit, so it has to stay well under a frame.
    #[test]
    fn status_stays_cheap_for_thousands_of_faces() {
        let group_ids: Vec<FaceId> = (0..600).map(|_| FaceId::new()).collect();
        let mut faces = Vec::new();
        for photo in 0..3_000usize {
            for slot in 0..2usize {
                faces.push(face(&format!("IMG_{photo}.jpg"), group_ids[(photo * 7 + slot * 13) % group_ids.len()]));
            }
        }
        let mut groups = Vec::new();
        for (index, id) in group_ids.iter().enumerate() {
            let members: Vec<&FaceDetection> = faces.iter().filter(|f| f.cluster_id == *id).collect();
            if members.is_empty() {
                continue;
            }
            let name = format!("Person {index}");
            let applied: Vec<(&str, &str)> = if index % 2 == 0 {
                members.iter().map(|f| (f.photo_name.as_str(), name.as_str())).collect()
            } else {
                Vec::new()
            };
            groups.push(group(*id, (index < 400).then_some(name.as_str()), &members, &applied, false));
        }
        let data = db(faces, groups);
        let available: HashSet<String> = (0..3_000).map(|i| photo_key(&format!("IMG_{i}.jpg"))).collect();
        let start = std::time::Instant::now();
        let s = PersonShownWriteStatus::compute(&data, &available);
        let elapsed = start.elapsed();
        println!("PersonShownWriteStatus timing: compute {elapsed:?}");
        assert_eq!(s.named_people_count, 400);
        assert!(s.pending_photo_count > 0 && s.written_photo_count > 0);
        // Loose bound so a busy runner (or a debug build) does not fail it.
        assert!(elapsed < std::time::Duration::from_millis(250), "{elapsed:?}");
    }
}
