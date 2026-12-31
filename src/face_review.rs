//! Port of SwiftUI's face review queue (`FaceRecognitionViewModel`, "Face review queue") and
//! the Known People actions it drives (suggestions, automatic names, "not this person"), as
//! UI-free logic over a [`FaceDatabase`].
//!
//! The queue asks one question at a time: automatic Known People names, then Known People
//! suggestions, then single faces whose place is doubtful, then possible merges. Every answer
//! is one undoable step (⌘Z), offered only while it is still the latest edit.
//!
//! Known People writes ("not this person" faces) are not done here: they are queued as
//! [`KnownPeopleWrite`]s for the caller to apply, so this module stays free of I/O.
//!
//! The queue itself (items, answers, naming, undo) is the API for the review sidebar, which
//! is not built yet; until then the app uses the Known People actions and match application,
//! and the tests exercise the rest.
#![allow(dead_code)]

use crate::face_clustering::{MergeSuggestion, is_marked_distinct};
use crate::face_doubt::FaceMatchDoubt;
use crate::face_id::{FaceId, GroupId, PersonId};
use crate::faces::{FaceCluster, FaceDatabase, FaceDetection};
use crate::known_people::{KnownPeopleDatabase, normalized_name};
use crate::known_people_match::{
    self as kpm, GroupMatch, KnownPersonSuggestion, MatchGroup, SuggestionAlternative, defaults as kp_defaults,
};
use std::collections::{HashMap, HashSet};

/// Undo history depth (`faceReviewSteps`).
pub const UNDO_DEPTH: usize = 50;

/// SwiftUI `FaceRecognitionViewModel.unmatchedGroupID`: the synthetic "Unmatched Faces" group
/// made of unnamed, not user-created single faces.
pub const UNMATCHED_GROUP_ID: GroupId = FaceId(uuid::Uuid::from_u128(1));

/// One question about faces (`FaceReviewItem.Kind`).
#[derive(Debug, Clone, PartialEq)]
pub enum FaceReviewKind {
    /// A face whose place in its group is borderline (or an unmatched face that fits a named
    /// person).
    UncertainFace { face_id: FaceId, group_id: GroupId, doubt: FaceMatchDoubt },
    /// A group Known People named on its own, not yet confirmed.
    AutoNamed { group_id: GroupId, name: String },
    /// A group that may be a known person.
    KnownPerson(KnownPersonSuggestion),
    /// Two groups that may be the same person (`group_id` would merge into `other_group_id`).
    PossibleMerge { group_id: GroupId, other_group_id: GroupId, similarity: f32 },
}

/// `FaceReviewItem`.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceReviewItem {
    pub kind: FaceReviewKind,
}

/// Where a quick other answer points (`FaceReviewItem.Alternative.Target`).
#[derive(Debug, Clone, PartialEq)]
pub enum AlternativeTarget {
    /// Move the face into this named group.
    Group(GroupId),
    /// The group is this known person instead.
    KnownPerson(SuggestionAlternative),
}

/// `FaceReviewItem.Alternative`.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewAlternative {
    pub name: String,
    pub target: AlternativeTarget,
}

impl FaceReviewItem {
    pub fn new(kind: FaceReviewKind) -> Self {
        Self { kind }
    }

    /// Stable identity (`FaceReviewItem.id`).
    pub fn id(&self) -> String {
        match &self.kind {
            FaceReviewKind::UncertainFace { face_id, .. } => format!("face:{face_id}"),
            FaceReviewKind::AutoNamed { group_id, .. } => format!("named:{group_id}"),
            FaceReviewKind::KnownPerson(s) => format!("person:{}", s.id()),
            FaceReviewKind::PossibleMerge { group_id, other_group_id, .. } => {
                format!("merge:{group_id}-{other_group_id}")
            }
        }
    }

    /// The group the item is about (for a merge, the group that would be merged away).
    pub fn group_id(&self) -> GroupId {
        match &self.kind {
            FaceReviewKind::UncertainFace { group_id, .. }
            | FaceReviewKind::AutoNamed { group_id, .. }
            | FaceReviewKind::PossibleMerge { group_id, .. } => *group_id,
            FaceReviewKind::KnownPerson(s) => s.group_id,
        }
    }

    /// The other answers offered next to Yes, best first.
    pub fn alternatives(&self) -> Vec<ReviewAlternative> {
        match &self.kind {
            FaceReviewKind::UncertainFace { doubt: FaceMatchDoubt::CloserTo { name, group_id }, .. } => {
                vec![ReviewAlternative { name: name.clone(), target: AlternativeTarget::Group(*group_id) }]
            }
            FaceReviewKind::UncertainFace { doubt: FaceMatchDoubt::CouldBe(candidates), .. } => candidates
                .iter()
                .skip(1)
                .map(|c| ReviewAlternative { name: c.name.clone(), target: AlternativeTarget::Group(c.group_id) })
                .collect(),
            FaceReviewKind::KnownPerson(s) => s
                .alternatives
                .iter()
                .map(|a| ReviewAlternative {
                    name: a.person_name.clone(),
                    target: AlternativeTarget::KnownPerson(a.clone()),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The group the question points to: where a Yes puts the face, the group a Yes merges
    /// into, or the group named.
    pub fn target_group_id(&self) -> GroupId {
        match &self.kind {
            FaceReviewKind::UncertainFace { group_id, doubt, .. } => match doubt {
                FaceMatchDoubt::CouldBe(c) if !c.is_empty() => c[0].group_id,
                _ => *group_id,
            },
            FaceReviewKind::AutoNamed { group_id, .. } => *group_id,
            FaceReviewKind::KnownPerson(s) => s.target_group_id.unwrap_or(s.group_id),
            FaceReviewKind::PossibleMerge { other_group_id, .. } => *other_group_id,
        }
    }

    pub fn is_about_one_face(&self) -> bool {
        matches!(self.kind, FaceReviewKind::UncertainFace { .. })
    }
}

/// What the queue's "Name…" answer means for an item (`FaceReviewNaming`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceReviewNaming {
    /// The face stays in its unnamed group, and the group gets the name.
    NameGroup,
    /// The two unnamed groups are one person with this name.
    MergeAndName,
    /// The face is this person: it joins the group with the name, or gets one of its own.
    NameFace,
    /// The group is someone other than the name Known People gave or suggested, or the named
    /// group it may belong with.
    OtherName,
}

/// One "not this person" face stored in Known People (`NegativeExampleRef`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NegativeExampleRef {
    pub person_id: PersonId,
    pub example_id: FaceId,
}

/// A Known People change the caller applies (thumbnails and disk writes live outside).
#[derive(Debug, Clone, PartialEq)]
pub enum KnownPeopleWrite {
    /// Store these faces as not the person: `(example id, face id)`, ids fixed now so an undo
    /// can forget them again.
    RecordNegatives { person_id: PersonId, examples: Vec<(FaceId, FaceId)> },
    /// Undo of a review step: forget the faces it stored.
    ForgetNegatives { person_id: PersonId, example_ids: HashSet<FaceId> },
}

/// The group/assignment part of the face data, which is all a review step can change.
#[derive(Debug, Clone)]
struct FaceEditSnapshot {
    clusters: Vec<FaceCluster>,
    faces: HashMap<FaceId, (GroupId, Option<GroupId>, Vec<GroupId>)>,
}

impl FaceEditSnapshot {
    fn capture(db: &FaceDatabase) -> Self {
        Self {
            clusters: db.clusters.clone(),
            faces: db
                .detections
                .iter()
                .map(|d| (d.id, (d.cluster_id, d.confirmed_cluster_id, d.rejected_cluster_ids.clone())))
                .collect(),
        }
    }

    fn restore(&self, db: &mut FaceDatabase) {
        db.clusters = self.clusters.clone();
        for d in &mut db.detections {
            if let Some((group, confirmed, rejected)) = self.faces.get(&d.id) {
                d.cluster_id = *group;
                d.confirmed_cluster_id = *confirmed;
                d.rejected_cluster_ids = rejected.clone();
            }
        }
        db.note_user_edit();
    }
}

/// One undoable queue decision (`FaceReviewStep`).
#[derive(Debug, Clone)]
pub struct FaceReviewStep {
    pub summary: String,
    before: FaceEditSnapshot,
    suggestions_before: Vec<KnownPersonSuggestion>,
    merge_suggestions_before: Vec<MergeSuggestion>,
    matches_before: HashMap<GroupId, (PersonId, f32)>,
    revision_after: u64,
    data_revision_after: u64,
    negative_examples: Vec<NegativeExampleRef>,
}

/// Review-queue state for the displayed folder. Reset it when the folder changes.
#[derive(Debug, Clone)]
pub struct FaceReviewState {
    /// Faces whose place is doubtful (`matchDoubts`), from [`crate::face_doubt::evaluate`].
    pub doubts: HashMap<FaceId, FaceMatchDoubt>,
    /// `knownPersonSuggestions`.
    pub kp_suggestions: Vec<KnownPersonSuggestion>,
    /// `mergeSuggestions`.
    pub merge_suggestions: Vec<MergeSuggestion>,
    /// Confident Known People matches by group (`knownPersonMatchByGroup`): person, confidence.
    pub kp_match_by_group: HashMap<GroupId, (PersonId, f32)>,
    /// Live sharpness filter (`displayQualityThreshold`, defaults key `faceMinQuality`).
    pub display_quality_threshold: f32,
    /// Photos the browser's filters let through (file names), or `None` for all.
    photo_scope: Option<HashSet<String>>,
    steps: Vec<FaceReviewStep>,
    negatives_in_step: Vec<NegativeExampleRef>,
    /// Known People writes waiting for the caller ([`FaceReviewState::take_known_people_writes`]).
    pending_kp_writes: Vec<KnownPeopleWrite>,
}

impl Default for FaceReviewState {
    fn default() -> Self {
        Self {
            doubts: HashMap::new(),
            kp_suggestions: Vec::new(),
            merge_suggestions: Vec::new(),
            kp_match_by_group: HashMap::new(),
            display_quality_threshold: crate::face_clustering::defaults::MIN_FACE_QUALITY,
            photo_scope: None,
            steps: Vec::new(),
            negatives_in_step: Vec::new(),
            pending_kp_writes: Vec::new(),
        }
    }
}

/// `namesMatch`: trimmed, case- and normalization-insensitive.
pub fn names_match(a: &str, b: &str) -> bool {
    normalized_name(a) == normalized_name(b)
}

/// `FaceRecognitionViewModel.group(_:carries:named:)`.
pub fn group_carries(group: &FaceCluster, person_id: PersonId, name: &str) -> bool {
    if group.known_person_id == Some(person_id) {
        return true;
    }
    match group.name.as_deref().map(str::trim) {
        Some(n) if !n.is_empty() => names_match(n, name),
        _ => false,
    }
}

impl FaceReviewState {
    /// `isVisibleByQuality`: faces without a capture quality are always shown.
    pub fn is_visible(&self, face: &FaceDetection) -> bool {
        face.capture_quality.is_none_or(|q| q >= self.display_quality_threshold)
    }

    /// Follow the browser's filters: the photos it shows, or `None` when it shows them all.
    pub fn set_review_photo_scope<I: IntoIterator<Item = String>>(&mut self, photos: Option<I>) {
        self.photo_scope = photos.map(|p| p.into_iter().collect());
    }

    pub fn is_face_in_review_scope(&self, face: &FaceDetection) -> bool {
        self.photo_scope.as_ref().is_none_or(|s| s.contains(&face.photo_name))
    }

    /// Known People writes queued by the latest actions, in order. Apply them in this order.
    pub fn take_known_people_writes(&mut self) -> Vec<KnownPeopleWrite> {
        std::mem::take(&mut self.pending_kp_writes)
    }

    /// Forget everything about the previous folder.
    pub fn reset(&mut self) {
        let threshold = self.display_quality_threshold;
        let writes = std::mem::take(&mut self.pending_kp_writes);
        *self = Self { display_quality_threshold: threshold, pending_kp_writes: writes, ..Self::default() };
    }

    /// The faces of a group the sharpness filter shows (`faces(in:)`).
    fn visible_faces<'a>(&self, db: &'a FaceDatabase, group: &FaceCluster) -> Vec<&'a FaceDetection> {
        group
            .face_ids
            .iter()
            .filter_map(|id| db.detection(*id))
            .filter(|f| self.is_visible(f))
            .collect()
    }

    fn is_shown(&self, db: &FaceDatabase, group: &FaceCluster) -> bool {
        !group.ignored
            && group
                .face_ids
                .iter()
                .any(|id| db.detection(*id).is_some_and(|f| self.is_visible(f)))
    }

    /// The sidebar order (`sortedGroups`): named groups by name, then multi-face and
    /// user-created groups by size, then the Unmatched pool (which has no per-group order).
    pub fn group_order(&self, db: &FaceDatabase) -> HashMap<GroupId, usize> {
        let visible: Vec<&FaceCluster> = db.clusters.iter().filter(|c| self.has_visible_face(db, c)).collect();
        let mut named: Vec<&FaceCluster> = visible.iter().copied().filter(|c| c.name.is_some()).collect();
        named.sort_by_cached_key(|c| c.name.as_deref().unwrap_or("").to_lowercase());
        let mut multiface: Vec<&FaceCluster> = visible
            .iter()
            .copied()
            .filter(|c| c.name.is_none() && (c.face_ids.len() > 1 || c.user_created))
            .collect();
        multiface.sort_by(|a, b| b.face_ids.len().cmp(&a.face_ids.len()));
        named
            .into_iter()
            .chain(multiface)
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect()
    }

    fn has_visible_face(&self, db: &FaceDatabase, group: &FaceCluster) -> bool {
        group
            .face_ids
            .iter()
            .any(|id| db.detection(*id).is_some_and(|f| self.is_visible(f)))
    }

    /// Everything waiting for a decision in the photos the browser's filters let through
    /// (`faceReviewItems`).
    pub fn items(&self, db: &FaceDatabase) -> Vec<FaceReviewItem> {
        let all = self.all_items(db);
        let Some(scope) = &self.photo_scope else {
            return all;
        };
        let in_scope: HashSet<FaceId> = db
            .detections
            .iter()
            .filter(|d| scope.contains(&d.photo_name))
            .map(|d| d.id)
            .collect();
        all.into_iter()
            .filter(|item| {
                if let FaceReviewKind::UncertainFace { face_id, .. } = &item.kind {
                    return in_scope.contains(face_id);
                }
                db.cluster(item.group_id()).is_some_and(|g| {
                    g.face_ids.iter().any(|id| {
                        in_scope.contains(id) && db.detection(*id).is_some_and(|f| self.is_visible(f))
                    })
                })
            })
            .collect()
    }

    /// Everything waiting for a decision, whatever the browser's filters, most consequential
    /// first: automatic names, Known People suggestions, single faces, possible merges
    /// (`allFaceReviewItems`).
    pub fn all_items(&self, db: &FaceDatabase) -> Vec<FaceReviewItem> {
        let order_map = self.group_order(db);
        let order = |g: GroupId| order_map.get(&g).copied().unwrap_or(usize::MAX);

        let mut items: Vec<FaceReviewItem> = db
            .clusters
            .iter()
            .filter(|g| g.auto_named_from_known_people && self.is_shown(db, g))
            .filter_map(|g| {
                g.name.clone().map(|name| FaceReviewItem::new(FaceReviewKind::AutoNamed { group_id: g.id, name }))
            })
            .collect();
        items.sort_by_key(|i| order(i.group_id()));

        items.extend(
            self.kp_suggestions
                .iter()
                .filter(|s| db.cluster(s.group_id).is_some_and(|g| self.is_shown(db, g)))
                .map(|s| FaceReviewItem::new(FaceReviewKind::KnownPerson(s.clone()))),
        );

        let mut face_items: Vec<(FaceReviewItem, (u8, usize, f32, FaceId))> = self
            .doubts
            .iter()
            .filter_map(|(face_id, doubt)| {
                let face = db.detection(*face_id)?;
                if !self.is_visible(face) {
                    return None;
                }
                let group = db.cluster(face.cluster_id)?;
                if group.ignored {
                    return None;
                }
                Some((
                    FaceReviewItem::new(FaceReviewKind::UncertainFace {
                        face_id: *face_id,
                        group_id: group.id,
                        doubt: doubt.clone(),
                    }),
                    (doubt.rank(), order(group.id), -face.quality_score, *face_id),
                ))
            })
            .collect();
        face_items.sort_by(|a, b| {
            (a.1.0, a.1.1)
                .cmp(&(b.1.0, b.1.1))
                .then(a.1.2.total_cmp(&b.1.2))
                .then(a.1.3.cmp(&b.1.3))
        });
        items.extend(face_items.into_iter().map(|(i, _)| i));

        for s in &self.merge_suggestions {
            let (Some(a), Some(b)) = (db.cluster(s.group1), db.cluster(s.group2)) else {
                continue;
            };
            if !self.is_shown(db, a) || !self.is_shown(db, b) {
                continue;
            }
            // A named group is the one the other would merge into.
            let (target, source) = if a.name.is_none() && b.name.is_some() { (b, a) } else { (a, b) };
            items.push(FaceReviewItem::new(FaceReviewKind::PossibleMerge {
                group_id: source.id,
                other_group_id: target.id,
                similarity: s.similarity,
            }));
        }
        items
    }

    /// The face whose crop and photo the queue shows: for a group, its best visible face (in
    /// the browser's scope when there is one there).
    pub fn focus_face_id(&self, db: &FaceDatabase, item: &FaceReviewItem) -> Option<FaceId> {
        if let FaceReviewKind::UncertainFace { face_id, .. } = &item.kind {
            return Some(*face_id);
        }
        let group = db.cluster(item.group_id())?;
        let visible = self.visible_faces(db, group);
        let in_scope: Vec<&FaceDetection> =
            visible.iter().copied().filter(|f| self.is_face_in_review_scope(f)).collect();
        let pool = if in_scope.is_empty() { &visible } else { &in_scope };
        first_max_by_quality(pool).map(|f| f.id).or(group.representative_face_id)
    }

    /// Whether an item can be answered with a typed name, and what that does.
    pub fn naming(&self, db: &FaceDatabase, item: &FaceReviewItem) -> Option<FaceReviewNaming> {
        let unnamed = |g: GroupId| {
            db.cluster(g)
                .and_then(|c| c.name.as_deref())
                .is_none_or(|n| n.trim().is_empty())
        };
        match &item.kind {
            FaceReviewKind::UncertainFace { group_id, doubt: FaceMatchDoubt::WeakResemblance, .. } => {
                Some(if unnamed(*group_id) { FaceReviewNaming::NameGroup } else { FaceReviewNaming::NameFace })
            }
            FaceReviewKind::UncertainFace { .. } => Some(FaceReviewNaming::NameFace),
            FaceReviewKind::AutoNamed { .. } | FaceReviewKind::KnownPerson(_) => Some(FaceReviewNaming::OtherName),
            FaceReviewKind::PossibleMerge { group_id, other_group_id, .. } => {
                match (unnamed(*group_id), unnamed(*other_group_id)) {
                    (true, true) => Some(FaceReviewNaming::MergeAndName),
                    (true, false) => Some(FaceReviewNaming::OtherName),
                    (false, _) => None,
                }
            }
        }
    }

    /// The latest step ⌘Z may still undo: only while it is the latest edit, and not while the
    /// folder is being scanned (`lastFaceReviewStep`).
    pub fn last_step(&self, db: &FaceDatabase, is_scanning: bool) -> Option<&FaceReviewStep> {
        let last = self.steps.last()?;
        (last.revision_after == db.user_edit_revision && last.data_revision_after == db.data_revision && !is_scanning)
            .then_some(last)
    }

    /// Drop suggestions and matches the face data no longer supports (the in-folder part of
    /// SwiftUI's `rebuildDerivedState`). Call after every face-data change.
    pub fn prune(&mut self, db: &FaceDatabase) {
        let groups: HashMap<GroupId, &FaceCluster> = db.clusters.iter().map(|c| (c.id, c)).collect();
        self.kp_match_by_group.retain(|g, _| groups.contains_key(g));
        self.kp_suggestions = std::mem::take(&mut self.kp_suggestions)
            .into_iter()
            .filter_map(|mut s| {
                let group = groups.get(&s.group_id)?;
                if group.name.as_deref().is_some_and(|n| !n.is_empty())
                    || group.rejected_known_person_ids.contains(&s.person_id)
                {
                    return None;
                }
                if let Some(target) = s.target_group_id
                    && !groups.get(&target).is_some_and(|t| group_carries(t, s.person_id, &s.person_name))
                {
                    s.target_group_id = None;
                }
                s.alternatives.retain(|a| !group.rejected_known_person_ids.contains(&a.person_id));
                for a in &mut s.alternatives {
                    if a.target_group_id.is_some_and(|t| !groups.contains_key(&t)) {
                        a.target_group_id = None;
                    }
                }
                Some(s)
            })
            .collect();
        self.merge_suggestions.retain(|m| match (groups.get(&m.group1), groups.get(&m.group2)) {
            (Some(a), Some(b)) => m.group1 != m.group2 && !is_marked_distinct(a, b),
            _ => false,
        });
    }

    /// The Known People matcher input for every unnamed, shown group: its best visible faces
    /// (`knownPeopleMatchInputs`).
    pub fn match_inputs(&self, db: &FaceDatabase) -> Vec<MatchGroup> {
        db.clusters
            .iter()
            .filter(|g| g.name.is_none() && !g.ignored)
            .filter_map(|g| {
                let faces: Vec<&FaceDetection> = g.face_ids.iter().filter_map(|id| db.detection(*id)).collect();
                let vectors: Vec<Vec<f32>> = best_faces(self, &faces, kpm::MAX_SAMPLED_FACES)
                    .into_iter()
                    .filter(|f| !f.embedding.is_empty())
                    .map(|f| f.embedding.clone())
                    .collect();
                (!vectors.is_empty()).then(|| MatchGroup {
                    id: g.id,
                    face_vectors: vectors,
                    rejected_person_ids: g.rejected_known_person_ids.iter().copied().collect(),
                })
            })
            .collect()
    }
}

/// Swift's `max(by:)` on quality keeps the first of equal maxima.
fn first_max_by_quality<'a>(faces: &[&'a FaceDetection]) -> Option<&'a FaceDetection> {
    let mut best: Option<&FaceDetection> = None;
    for f in faces {
        if best.is_none_or(|b| f.quality_score > b.quality_score) {
            best = Some(f);
        }
    }
    best
}

/// Visible faces (all when none is visible), best quality first, at most `limit`.
fn best_faces<'a>(state: &FaceReviewState, faces: &[&'a FaceDetection], limit: usize) -> Vec<&'a FaceDetection> {
    let visible: Vec<&FaceDetection> = faces.iter().copied().filter(|f| state.is_visible(f)).collect();
    let mut ranked = if visible.is_empty() { faces.to_vec() } else { visible };
    ranked.sort_by(|a, b| b.quality_score.total_cmp(&a.quality_score));
    ranked.truncate(limit);
    ranked
}

/// Review actions over one folder's face data. Each public action is one undoable step.
pub struct FaceReview<'a> {
    pub db: &'a mut FaceDatabase,
    pub state: &'a mut FaceReviewState,
    pub known_people: &'a KnownPeopleDatabase,
}

impl<'a> FaceReview<'a> {
    pub fn new(db: &'a mut FaceDatabase, state: &'a mut FaceReviewState, known_people: &'a KnownPeopleDatabase) -> Self {
        Self { db, state, known_people }
    }

    fn recording(&mut self, summary: String, edits: impl FnOnce(&mut Self)) {
        let before = FaceEditSnapshot::capture(self.db);
        let suggestions = self.state.kp_suggestions.clone();
        let merges = self.state.merge_suggestions.clone();
        let matches = self.state.kp_match_by_group.clone();
        let revision_before = self.db.user_edit_revision;
        self.state.negatives_in_step.clear();
        edits(self);
        let negatives = std::mem::take(&mut self.state.negatives_in_step);
        self.state.prune(self.db);
        if self.db.user_edit_revision == revision_before {
            return;
        }
        self.state.steps.push(FaceReviewStep {
            summary,
            before,
            suggestions_before: suggestions,
            merge_suggestions_before: merges,
            matches_before: matches,
            revision_after: self.db.user_edit_revision,
            data_revision_after: self.db.data_revision,
            negative_examples: negatives,
        });
        if self.state.steps.len() > UNDO_DEPTH {
            self.state.steps.remove(0);
        }
    }

    /// Undo the latest step (`undoLastFaceReviewStep`). Returns its summary.
    pub fn undo(&mut self, is_scanning: bool) -> Option<String> {
        self.state.last_step(self.db, is_scanning)?;
        let step = self.state.steps.pop()?;
        step.before.restore(self.db);
        let mut by_person: HashMap<PersonId, HashSet<FaceId>> = HashMap::new();
        for r in &step.negative_examples {
            by_person.entry(r.person_id).or_default().insert(r.example_id);
        }
        for (person_id, example_ids) in by_person {
            self.state.pending_kp_writes.push(KnownPeopleWrite::ForgetNegatives { person_id, example_ids });
        }
        self.state.kp_suggestions = step.suggestions_before;
        self.state.merge_suggestions = step.merge_suggestions_before;
        self.state.kp_match_by_group = step.matches_before;
        Some(step.summary)
    }

    // ── Queue answers ───────────────────────────────────────────────────────────────────

    /// "Yes" to an item: the face stays, the name is right, the groups are one person.
    pub fn accept(&mut self, item: &FaceReviewItem) {
        match &item.kind {
            FaceReviewKind::UncertainFace { face_id, doubt, .. } => {
                if let FaceMatchDoubt::CouldBe(c) = doubt
                    && let Some(first) = c.first()
                {
                    let (fid, gid) = (*face_id, first.group_id);
                    self.recording(format!("Moved face to {}", first.name), |r| {
                        r.db.move_detections_to_cluster(&[fid], gid);
                    });
                } else {
                    let fid = *face_id;
                    self.recording("Kept face in its group".into(), |r| {
                        r.db.confirm_matches(&[fid]);
                    });
                }
            }
            FaceReviewKind::AutoNamed { group_id, name } => {
                let gid = *group_id;
                self.recording(format!("Confirmed {name}"), |r| r.confirm_auto_name(gid));
            }
            FaceReviewKind::KnownPerson(s) => {
                let s = s.clone();
                self.recording(format!("Confirmed {}", s.person_name), |r| r.accept_known_person_suggestion(&s));
            }
            FaceReviewKind::PossibleMerge { group_id, other_group_id, .. } => {
                let (a, b) = (*group_id, *other_group_id);
                self.recording("Merged groups".into(), |r| {
                    r.db.merge_clusters(a, b);
                    r.remove_merge_suggestion(a, b);
                });
            }
        }
    }

    /// "No" to an item: the face leaves the group, the name goes, the groups stay apart — and
    /// the same question is not asked again.
    pub fn reject(&mut self, item: &FaceReviewItem) {
        match &item.kind {
            FaceReviewKind::UncertainFace { face_id, group_id, doubt } => {
                let (fid, gid) = (*face_id, *group_id);
                if let FaceMatchDoubt::CouldBe(c) = doubt {
                    let groups: Vec<GroupId> = c.iter().map(|c| c.group_id).collect();
                    self.recording("Left face unmatched".into(), |r| r.reject_candidates(&groups, fid));
                } else {
                    self.recording("Moved face to Unmatched".into(), |r| {
                        r.reject_faces(&HashSet::from([fid]), gid);
                    });
                }
            }
            FaceReviewKind::AutoNamed { group_id, name } => {
                let gid = *group_id;
                self.recording(format!("Removed {name}"), |r| r.reject_auto_name(gid));
            }
            FaceReviewKind::KnownPerson(s) => {
                let s = s.clone();
                self.recording(format!("Not {}", s.person_name), |r| r.dismiss_known_person_suggestion(&s));
            }
            FaceReviewKind::PossibleMerge { group_id, other_group_id, .. } => {
                let (a, b) = (*group_id, *other_group_id);
                self.recording("Kept groups apart".into(), |r| r.mark_not_same_person(a, b));
            }
        }
    }

    /// One of the item's other answers (`chooseFaceReviewAlternative`).
    pub fn choose_alternative(&mut self, alternative: &ReviewAlternative, item: &FaceReviewItem) {
        match (&item.kind, &alternative.target) {
            (FaceReviewKind::UncertainFace { face_id, .. }, AlternativeTarget::Group(gid)) => {
                let (fid, gid) = (*face_id, *gid);
                self.recording(format!("Moved face to {}", alternative.name), |r| {
                    r.db.move_detections_to_cluster(&[fid], gid);
                });
            }
            (FaceReviewKind::KnownPerson(s), AlternativeTarget::KnownPerson(other)) => {
                let (s, other) = (s.clone(), other.clone());
                self.recording(format!("Confirmed {}", other.person_name), |r| {
                    let id = s.id();
                    r.state.kp_suggestions.retain(|x| x.id() != id);
                    r.accept_known_person_suggestion(&suggestion_for(&s, &other));
                });
            }
            _ => {}
        }
    }

    /// "Someone else" for a face: a group of its own, and the people it was compared with are
    /// not offered for it again (`newPersonForFaceReviewItem`).
    pub fn new_person(&mut self, item: &FaceReviewItem) {
        let FaceReviewKind::UncertainFace { face_id, doubt, .. } = &item.kind else {
            return;
        };
        let fid = *face_id;
        let ruled_out = ruled_out_groups(doubt);
        self.recording("Made a new group for the face".into(), |r| {
            if !ruled_out.is_empty() {
                r.reject_candidates(&ruled_out, fid);
            }
            r.db.create_new_group(&[fid]);
        });
    }

    /// Answer an item with a name, in one undoable step (`nameFaceReviewItem`). A name another
    /// group already has means that person; the name the item asked about counts as Yes.
    pub fn name_item(&mut self, item: &FaceReviewItem, raw_name: &str) {
        let name: String = raw_name.replace(['\n', '\r'], "").trim().to_string();
        if name.is_empty() {
            return;
        }
        let Some(naming) = self.state.naming(self.db, item) else {
            return;
        };
        let is_named = |other: &str| names_match(other, &name);
        let existing = self.group_named(&name);

        match &item.kind {
            FaceReviewKind::UncertainFace { face_id, group_id, doubt } => {
                let (fid, gid) = (*face_id, *group_id);
                if existing == Some(gid) {
                    self.recording(format!("Kept face in {name}"), |r| {
                        r.db.confirm_matches(&[fid]);
                    });
                } else if let Some(existing) = existing
                    && naming == FaceReviewNaming::NameGroup
                {
                    self.recording(format!("Merged into {name}"), |r| {
                        r.db.confirm_matches(&[fid]);
                        r.name_or_merge(gid, &name, Some(existing));
                    });
                } else if let Some(existing) = existing {
                    self.recording(format!("Moved face to {name}"), |r| {
                        r.db.move_detections_to_cluster(&[fid], existing);
                    });
                } else if naming == FaceReviewNaming::NameGroup {
                    self.recording(format!("Named {name}"), |r| {
                        r.db.confirm_matches(&[fid]);
                        r.db.name_group(gid, &name, None);
                    });
                } else {
                    let ruled_out = ruled_out_groups(doubt);
                    self.recording(format!("Named {name}"), |r| {
                        if !ruled_out.is_empty() {
                            r.reject_candidates(&ruled_out, fid);
                        }
                        if let Some(new_group) = r.db.create_new_group(&[fid]) {
                            r.db.name_group(new_group, &name, None);
                        }
                    });
                }
            }
            FaceReviewKind::AutoNamed { group_id, name: auto_name } => {
                if is_named(auto_name) {
                    return self.accept(item);
                }
                let gid = *group_id;
                self.recording(format!("Named {name}"), |r| {
                    r.reject_auto_name(gid);
                    r.name_or_merge(gid, &name, existing);
                });
            }
            FaceReviewKind::KnownPerson(s) => {
                if is_named(&s.person_name) {
                    return self.accept(item);
                }
                if let Some(alt) = item.alternatives().into_iter().find(|a| is_named(&a.name)) {
                    return self.choose_alternative(&alt, item);
                }
                let s = s.clone();
                self.recording(format!("Named {name}"), |r| {
                    r.dismiss_known_person_suggestion(&s);
                    r.name_or_merge(s.group_id, &name, existing);
                });
            }
            FaceReviewKind::PossibleMerge { group_id, other_group_id, .. } => {
                let (a, b) = (*group_id, *other_group_id);
                if naming == FaceReviewNaming::MergeAndName {
                    self.recording(format!("Merged groups as {name}"), |r| {
                        r.db.merge_clusters(a, b);
                        r.remove_merge_suggestion(a, b);
                        r.name_or_merge(b, &name, existing);
                    });
                } else if self.db.cluster(b).and_then(|c| c.name.as_deref()).is_some_and(is_named) {
                    self.accept(item);
                } else {
                    self.recording(format!("Named {name}"), |r| {
                        r.mark_not_same_person(a, b);
                        r.name_or_merge(a, &name, existing);
                    });
                }
            }
        }
    }

    // ── Known People actions (also used outside the queue) ──────────────────────────────

    /// Apply a finished Known People match (`applyKnownPeopleMatchResults`): confident matches
    /// are remembered, the best confident group per person is named, the rest become
    /// suggestions. Groups are never merged. Returns the number of groups named.
    pub fn apply_match_results(&mut self, matches: &HashMap<GroupId, GroupMatch>) -> usize {
        self.apply_match_results_prioritizing(matches, &|_, _| false)
    }

    /// [`apply_match_results`](Self::apply_match_results) putting the folder's own people
    /// (team sheets, mission) first (`KnownPeopleGroupMatcher.preferring`, SwiftUI PR #183).
    pub fn apply_match_results_prioritizing(
        &mut self,
        raw_matches: &HashMap<GroupId, GroupMatch>,
        is_prioritized: &dyn Fn(PersonId, &str) -> bool,
    ) -> usize {
        let matches = &kpm::preferring(raw_matches, is_prioritized);
        let mut people: HashMap<PersonId, String> = HashMap::new();
        for m in matches.values() {
            people.entry(m.person_id).or_insert_with(|| m.person_name.clone());
        }
        let existing = existing_group_by_known_person(self.db, &people);
        let plan = kpm::plan_prioritizing(matches, &existing, is_prioritized);
        for m in matches.values().filter(|m| m.is_confident) {
            self.state.kp_match_by_group.insert(m.group_id, (m.person_id, m.confidence()));
        }
        self.state.kp_suggestions = plan.suggestions;
        let mut named = 0;
        for m in &plan.auto_names {
            if let Some(g) = self.db.clusters.iter_mut().find(|c| c.id == m.group_id)
                && g.name.is_none()
            {
                g.name = Some(m.person_name.clone());
                g.known_person_id = Some(m.person_id);
                g.auto_named_from_known_people = true;
                named += 1;
            }
        }
        if named > 0 {
            self.db.note_user_edit();
        }
        self.state.prune(self.db);
        named
    }

    /// "Yes, this group is that person": merges into the group that already carries the
    /// person, or names the group when there is none (`acceptKnownPersonSuggestion`).
    pub fn accept_known_person_suggestion(&mut self, s: &KnownPersonSuggestion) {
        let id = s.id();
        self.state.kp_suggestions.retain(|x| x.id() != id);
        if let Some(target) = s.target_group_id
            && target != s.group_id
            && self.db.cluster(target).is_some_and(|t| group_carries(t, s.person_id, &s.person_name))
        {
            self.db.merge_clusters(s.group_id, target);
            self.state.kp_suggestions.retain(|x| x.group_id != s.group_id);
            return;
        }
        self.db.name_group(s.group_id, &s.person_name, Some(s.person_id));
        self.state.kp_match_by_group.insert(s.group_id, (s.person_id, s.confidence));
        // Other groups suggested for the same person now have somewhere to merge into.
        for other in &mut self.state.kp_suggestions {
            if other.person_id == s.person_id && other.target_group_id.is_none() {
                other.target_group_id = Some(s.group_id);
            }
            for a in &mut other.alternatives {
                if a.person_id == s.person_id && a.target_group_id.is_none() {
                    a.target_group_id = Some(s.group_id);
                }
            }
        }
    }

    /// "No, this group is not that person": never suggested again for this group, and its
    /// best faces are stored in Known People as not that person.
    pub fn dismiss_known_person_suggestion(&mut self, s: &KnownPersonSuggestion) {
        let id = s.id();
        self.state.kp_suggestions.retain(|x| x.id() != id);
        if let Some(group) = self.db.cluster(s.group_id) {
            let best = self.best_face_ids_for_negatives(group);
            self.record_negative_examples(&best, s.person_id);
        }
        self.reject_known_person(s.person_id, s.group_id);
    }

    fn reject_known_person(&mut self, person_id: PersonId, group_id: GroupId) {
        let Some(g) = self.db.clusters.iter_mut().find(|c| c.id == group_id) else {
            return;
        };
        if g.rejected_known_person_ids.contains(&person_id) {
            return;
        }
        g.rejected_known_person_ids.push(person_id);
        self.db.note_user_edit();
    }

    /// The known person a group stands for: its link, else a known person with the group's
    /// name (`knownPersonID(forGroup:)`).
    pub fn known_person_id_for_group(&self, group_id: GroupId) -> Option<PersonId> {
        known_person_id_for_group(self.db, self.known_people, group_id)
    }

    /// "Not this person" (`rejectFaces`): the faces leave the group and stay out of it, and
    /// when the group is a known person, Known People remembers them as not that person. When
    /// every face of a named group is rejected, the group keeps its faces and loses its name.
    pub fn reject_faces(&mut self, face_ids: &HashSet<FaceId>, group_id: GroupId) {
        let Some(group) = self.db.cluster(group_id) else {
            return;
        };
        let members: Vec<FaceId> = group.face_ids.iter().copied().filter(|f| face_ids.contains(f)).collect();
        if members.is_empty() {
            return;
        }
        let whole_named_group = group.face_ids.len() == members.len() && group.name.is_some();
        if let Some(person) = self.known_person_id_for_group(group_id) {
            self.record_negative_examples(&members, person);
        }
        if whole_named_group {
            if let Some(g) = self.db.clusters.iter_mut().find(|c| c.id == group_id) {
                if let Some(p) = g.known_person_id
                    && !g.rejected_known_person_ids.contains(&p)
                {
                    g.rejected_known_person_ids.push(p);
                }
                g.name = None;
                g.known_person_id = None;
                g.auto_named_from_known_people = false;
            }
            self.state.kp_match_by_group.remove(&group_id);
            self.db.note_user_edit();
            return;
        }
        self.db.move_to_unmatched(&members);
    }

    /// The user agrees with a name Known People gave automatically.
    pub fn confirm_auto_name(&mut self, group_id: GroupId) {
        if let Some(g) = self.db.clusters.iter_mut().find(|c| c.id == group_id)
            && g.auto_named_from_known_people
        {
            g.auto_named_from_known_people = false;
            self.db.note_user_edit();
        }
    }

    /// An automatic name is wrong: the name goes, and that person is never matched to this
    /// group again.
    pub fn reject_auto_name(&mut self, group_id: GroupId) {
        let Some(group) = self.db.cluster(group_id) else {
            return;
        };
        if let Some(person) = group.known_person_id {
            let best = self.best_face_ids_for_negatives(group);
            self.record_negative_examples(&best, person);
        }
        if let Some(g) = self.db.clusters.iter_mut().find(|c| c.id == group_id) {
            if let Some(p) = g.known_person_id
                && !g.rejected_known_person_ids.contains(&p)
            {
                g.rejected_known_person_ids.push(p);
            }
            g.name = None;
            g.known_person_id = None;
            g.auto_named_from_known_people = false;
        }
        self.state.kp_match_by_group.remove(&group_id);
        self.db.note_user_edit();
    }

    /// The user says these groups show different people.
    pub fn mark_not_same_person(&mut self, a: GroupId, b: GroupId) {
        if self.db.mark_not_same_person(a, b) {
            self.remove_merge_suggestion(a, b);
        }
    }

    /// An unmatched face is none of these people (`rejectCandidates`).
    pub fn reject_candidates(&mut self, group_ids: &[GroupId], face_id: FaceId) {
        if self.db.detection(face_id).is_none() {
            return;
        }
        for gid in group_ids {
            if let Some(face) = self.db.detections.iter_mut().find(|d| d.id == face_id) {
                face.note_rejected(*gid);
            }
            if let Some(person) = self.known_person_id_for_group(*gid) {
                self.record_negative_examples(&[face_id], person);
            }
        }
        self.db.note_user_edit();
    }

    // ── Helpers ─────────────────────────────────────────────────────────────────────────

    fn remove_merge_suggestion(&mut self, a: GroupId, b: GroupId) {
        self.state
            .merge_suggestions
            .retain(|m| !((m.group1 == a && m.group2 == b) || (m.group1 == b && m.group2 == a)));
    }

    /// Names the group, or merges it into the group that already has the name.
    fn name_or_merge(&mut self, group_id: GroupId, name: &str, existing: Option<GroupId>) {
        match existing {
            Some(e) if e != group_id => self.db.merge_clusters(group_id, e),
            _ => {
                self.db.name_group(group_id, name, None);
            }
        }
    }

    /// A group in this folder that already has the name (`groupNamed`).
    fn group_named(&self, name: &str) -> Option<GroupId> {
        let key = normalized_name(name);
        self.db
            .clusters
            .iter()
            .find(|g| {
                g.name
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|n| !n.is_empty() && normalized_name(n) == key)
            })
            .map(|g| g.id)
    }

    /// A group's best faces, stored when the user rejects a person for the whole group.
    fn best_face_ids_for_negatives(&self, group: &FaceCluster) -> Vec<FaceId> {
        let faces: Vec<&FaceDetection> = group.face_ids.iter().filter_map(|id| self.db.detection(*id)).collect();
        best_faces(self.state, &faces, kp_defaults::NEGATIVES_PER_GROUP_REJECTION)
            .into_iter()
            .map(|f| f.id)
            .collect()
    }

    /// Queue faces to be stored in Known People as not the person; the example ids are fixed
    /// now so an undo can forget them.
    fn record_negative_examples(&mut self, face_ids: &[FaceId], person_id: PersonId) {
        let examples: Vec<(FaceId, FaceId)> = face_ids
            .iter()
            .filter(|id| self.db.detection(**id).is_some_and(|f| !f.embedding.is_empty()))
            .map(|id| (FaceId::new(), *id))
            .collect();
        if examples.is_empty() {
            return;
        }
        self.state
            .negatives_in_step
            .extend(examples.iter().map(|(e, _)| NegativeExampleRef { person_id, example_id: *e }));
        self.state.pending_kp_writes.push(KnownPeopleWrite::RecordNegatives { person_id, examples });
    }
}

/// `KnownPersonSuggestion.suggestion(for:)`.
pub fn suggestion_for(s: &KnownPersonSuggestion, alt: &SuggestionAlternative) -> KnownPersonSuggestion {
    KnownPersonSuggestion {
        group_id: s.group_id,
        person_id: alt.person_id,
        person_name: alt.person_name.clone(),
        confidence: alt.confidence,
        sampled_face_count: s.sampled_face_count,
        matched_face_count: 0,
        target_group_id: alt.target_group_id,
        alternatives: Vec::new(),
    }
}

fn ruled_out_groups(doubt: &FaceMatchDoubt) -> Vec<GroupId> {
    match doubt {
        FaceMatchDoubt::CouldBe(c) => c.iter().map(|c| c.group_id).collect(),
        FaceMatchDoubt::CloserTo { group_id, .. } => vec![*group_id],
        FaceMatchDoubt::WeakResemblance => Vec::new(),
    }
}

/// `knownPersonID(forGroup:)`.
pub fn known_person_id_for_group(db: &FaceDatabase, kp: &KnownPeopleDatabase, group_id: GroupId) -> Option<PersonId> {
    let group = db.cluster(group_id)?;
    let name = group.name.as_deref().map(str::trim).filter(|n| !n.is_empty())?;
    if let Some(linked) = group.known_person_id
        && kp.person(linked).is_some_and(|p| names_match(&p.name, name))
    {
        return Some(linked);
    }
    kp.person_by_name(name).map(|p| p.id)
}

/// Groups in the folder that already stand for a known person, by link or by name
/// (`existingGroupByKnownPerson`).
pub fn existing_group_by_known_person(db: &FaceDatabase, people: &HashMap<PersonId, String>) -> HashMap<PersonId, GroupId> {
    let mut result: HashMap<PersonId, GroupId> = HashMap::new();
    for g in &db.clusters {
        if g.name.as_deref().is_none_or(str::is_empty) {
            continue;
        }
        if let Some(p) = g.known_person_id {
            result.entry(p).or_insert(g.id);
        }
    }
    for (person, name) in people {
        if result.contains_key(person) {
            continue;
        }
        if let Some(g) = db
            .clusters
            .iter()
            .find(|g| g.name.as_deref().is_some_and(|n| names_match(n, name)))
        {
            result.insert(*person, g.id);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    //! Port of SwiftUI `FaceReviewQueueTests`.
    use super::*;
    use crate::face_doubt::DoubtCandidate;

    fn planar(deg: f32) -> Vec<f32> {
        let r = deg.to_radians();
        let mut v = vec![0.0f32; 512];
        v[0] = r.cos();
        v[1] = r.sin();
        v
    }

    fn face(deg: f32, photo: &str, group: GroupId, quality: f32) -> FaceDetection {
        FaceDetection {
            id: FaceId::new(),
            photo_name: format!("{photo}.jpg"),
            embedding: planar(deg),
            cluster_id: group,
            quality_score: quality,
            capture_quality: Some(quality),
            ..Default::default()
        }
    }

    fn f(deg: f32, photo: &str, group: GroupId) -> FaceDetection {
        face(deg, photo, group, 0.9)
    }

    fn group(id: GroupId, name: Option<&str>, faces: &[&FaceDetection]) -> FaceCluster {
        let mut g = FaceCluster::new(id, name.map(str::to_string), faces.iter().map(|f| f.id).collect());
        g.representative_face_id = faces.first().map(|f| f.id);
        g
    }

    fn user_group(id: GroupId, name: Option<&str>, faces: &[&FaceDetection]) -> FaceCluster {
        let mut g = group(id, name, faces);
        g.user_created = true;
        g
    }

    struct Model {
        db: FaceDatabase,
        state: FaceReviewState,
        kp: KnownPeopleDatabase,
    }

    impl Model {
        fn new(groups: Vec<FaceCluster>, faces: Vec<FaceDetection>) -> Self {
            let mut db = FaceDatabase::new();
            db.detections = faces;
            db.clusters = groups;
            Self { db, state: FaceReviewState::default(), kp: KnownPeopleDatabase::default() }
        }
        fn review(&mut self) -> FaceReview<'_> {
            FaceReview::new(&mut self.db, &mut self.state, &self.kp)
        }
        fn items(&self) -> Vec<FaceReviewItem> {
            self.state.items(&self.db)
        }
        fn group(&self, id: GroupId) -> Option<&FaceCluster> {
            self.db.cluster(id)
        }
        fn face(&self, id: FaceId) -> &FaceDetection {
            self.db.detection(id).unwrap()
        }
        fn undo(&mut self) {
            self.review().undo(false);
        }
    }

    fn suggestion(group: GroupId, person: PersonId, name: &str, confidence: f32) -> KnownPersonSuggestion {
        KnownPersonSuggestion {
            group_id: group,
            person_id: person,
            person_name: name.into(),
            confidence,
            sampled_face_count: 1,
            matched_face_count: 1,
            target_group_id: None,
            alternatives: Vec::new(),
        }
    }

    fn uncertain(face: FaceId, group: GroupId, doubt: FaceMatchDoubt) -> FaceReviewItem {
        FaceReviewItem::new(FaceReviewKind::UncertainFace { face_id: face, group_id: group, doubt })
    }

    #[test]
    fn automatic_names_are_reviewed_and_a_rejected_person_stays_rejected() {
        let (gid, pid) = (GroupId::new(), PersonId::new());
        let a = f(0.0, "a", gid);
        let mut g = group(gid, Some("Ola"), &[&a]);
        g.known_person_id = Some(pid);
        g.auto_named_from_known_people = true;
        let mut m = Model::new(vec![g], vec![a]);

        let item = m.items().first().cloned().unwrap();
        assert_eq!(item.kind, FaceReviewKind::AutoNamed { group_id: gid, name: "Ola".into() });

        m.review().reject(&item);
        let after = m.group(gid).unwrap();
        assert_eq!(after.name, None);
        assert_eq!(after.rejected_known_person_ids, vec![pid]);
        assert!(m.items().is_empty());
        // The group's best face is stored as not Ola.
        let writes = m.state.take_known_people_writes();
        assert!(matches!(&writes[..], [KnownPeopleWrite::RecordNegatives { person_id, examples }]
            if *person_id == pid && examples.len() == 1));

        m.undo();
        assert_eq!(m.group(gid).unwrap().name.as_deref(), Some("Ola"));
        assert!(m.group(gid).unwrap().auto_named_from_known_people);
        assert!(matches!(&m.state.take_known_people_writes()[..], [KnownPeopleWrite::ForgetNegatives { .. }]));

        m.review().accept(&item);
        assert!(!m.group(gid).unwrap().auto_named_from_known_people);
        assert!(m.items().is_empty());
    }

    #[test]
    fn taking_a_face_out_remembers_the_group() {
        let gid = GroupId::new();
        let (a, b) = (f(0.0, "a", gid), f(5.0, "b", gid));
        let bid = b.id;
        let g = group(gid, None, &[&a, &b]);
        let mut m = Model::new(vec![g], vec![a, b]);
        m.db.move_to_unmatched(&[bid]);
        assert!(m.face(bid).has_rejected(gid));
        assert_ne!(m.face(bid).cluster_id, gid);
    }

    #[test]
    fn rejected_merge_is_remembered_on_both_groups() {
        let (a_id, b_id) = (GroupId::new(), GroupId::new());
        let (a, b) = (f(0.0, "a", a_id), f(5.0, "b", b_id));
        let groups = vec![group(a_id, Some("Nora"), &[&a]), user_group(b_id, None, &[&b])];
        let mut m = Model::new(groups, vec![a, b]);
        m.state.merge_suggestions = vec![MergeSuggestion { group1: a_id, group2: b_id, similarity: 0.5 }];
        let item = m
            .items()
            .into_iter()
            .find(|i| matches!(i.kind, FaceReviewKind::PossibleMerge { .. }))
            .unwrap();
        assert_eq!(
            item.kind,
            FaceReviewKind::PossibleMerge { group_id: b_id, other_group_id: a_id, similarity: 0.5 }
        );
        m.review().reject(&item);
        assert_eq!(m.group(a_id).unwrap().not_same_person_as_cluster_ids, vec![b_id]);
        assert_eq!(m.group(b_id).unwrap().not_same_person_as_cluster_ids, vec![a_id]);
        assert!(m.state.merge_suggestions.is_empty());
    }

    #[test]
    fn accepting_a_known_person_suggestion_merges_into_the_group_that_has_the_person() {
        let (ola_gid, other_id, pid) = (GroupId::new(), GroupId::new(), PersonId::new());
        let (a, b) = (f(0.0, "a", ola_gid), f(5.0, "b", other_id));
        let (aid, bid) = (a.id, b.id);
        let mut ola = group(ola_gid, Some("Ola"), &[&a]);
        ola.known_person_id = Some(pid);
        let other = user_group(other_id, None, &[&b]);
        let mut m = Model::new(vec![ola, other], vec![a, b]);
        let mut s = suggestion(other_id, pid, "Ola", 0.6);
        s.target_group_id = Some(ola_gid);
        m.state.kp_suggestions = vec![s];
        let item = m.items().first().cloned().unwrap();
        m.review().accept(&item);
        assert!(m.group(other_id).is_none());
        let faces: HashSet<FaceId> = m.group(ola_gid).unwrap().face_ids.iter().copied().collect();
        assert_eq!(faces, HashSet::from([aid, bid]));
        assert!(m.state.kp_suggestions.is_empty());
    }

    #[test]
    fn a_runner_up_names_the_group_instead() {
        let (gid, ola, kari) = (GroupId::new(), PersonId::new(), PersonId::new());
        let a = f(0.0, "a", gid);
        let mut m = Model::new(vec![user_group(gid, None, &[&a])], vec![a]);
        let mut s = suggestion(gid, ola, "Ola", 0.4);
        s.alternatives = vec![SuggestionAlternative {
            person_id: kari,
            person_name: "Kari".into(),
            confidence: 0.38,
            target_group_id: None,
        }];
        m.state.kp_suggestions = vec![s];
        let item = m.items().first().cloned().unwrap();
        let alt = item.alternatives().first().cloned().unwrap();
        assert_eq!(alt.name, "Kari");

        m.review().choose_alternative(&alt, &item);
        assert_eq!(m.group(gid).unwrap().name.as_deref(), Some("Kari"));
        assert_eq!(m.group(gid).unwrap().known_person_id, Some(kari));
        assert!(m.items().is_empty());

        m.undo();
        assert_eq!(m.group(gid).unwrap().name, None);
        let names: Vec<String> = m.items()[0].alternatives().into_iter().map(|a| a.name).collect();
        assert_eq!(names, vec!["Kari".to_string()]);
    }

    #[test]
    fn a_face_that_is_someone_else_gets_a_group_of_its_own() {
        let (nora, kari) = (GroupId::new(), GroupId::new());
        let (a, b) = (f(0.0, "a", nora), f(5.0, "b", nora));
        let stray = f(50.0, "c", nora);
        let k = f(55.0, "d", kari);
        let stray_id = stray.id;
        let groups = vec![group(nora, Some("Nora"), &[&a, &b, &stray]), group(kari, Some("Kari"), &[&k])];
        let mut m = Model::new(groups, vec![a, b, stray, k]);
        let item = uncertain(stray_id, nora, FaceMatchDoubt::CloserTo { name: "Kari".into(), group_id: kari });

        m.review().new_person(&item);
        let moved = m.face(stray_id);
        let new_group = m.group(moved.cluster_id).unwrap();
        assert!(new_group.id != nora && new_group.id != kari);
        assert_eq!(new_group.face_ids, vec![stray_id]);
        assert_eq!(new_group.name, None);
        assert!(new_group.user_created);
        assert!(moved.has_rejected(nora));
        assert!(moved.has_rejected(kari));

        m.undo();
        assert_eq!(m.face(stray_id).cluster_id, nora);
    }

    #[test]
    fn groups_whose_faces_are_all_too_blurry_are_not_asked() {
        let (sharp, blurry, pid) = (GroupId::new(), GroupId::new(), PersonId::new());
        let best = face(0.0, "a", sharp, 0.6);
        let other = face(2.0, "b", sharp, 0.3);
        let bl = face(5.0, "c", blurry, 0.01);
        let best_id = best.id;
        let groups = vec![user_group(sharp, None, &[&other, &best]), user_group(blurry, None, &[&bl])];
        let mut m = Model::new(groups, vec![best, other, bl]);
        m.state.display_quality_threshold = 0.15;
        m.state.kp_suggestions = vec![suggestion(sharp, pid, "Ola", 0.4), suggestion(blurry, pid, "Ola", 0.4)];

        let items = m.items();
        assert_eq!(items.iter().map(|i| i.group_id()).collect::<Vec<_>>(), vec![sharp]);
        assert_eq!(m.state.focus_face_id(&m.db, &items[0]), Some(best_id));
    }

    #[test]
    fn the_browsers_filters_limit_the_queue_to_their_photos() {
        let (a_id, b_id, pid) = (GroupId::new(), GroupId::new(), PersonId::new());
        let sharp = face(0.0, "a1", a_id, 0.8);
        let select = face(1.0, "a2", a_id, 0.4);
        let other = f(40.0, "b1", b_id);
        let (sharp_id, select_id) = (sharp.id, select.id);
        let groups = vec![user_group(a_id, None, &[&sharp, &select]), user_group(b_id, None, &[&other])];
        let mut m = Model::new(groups, vec![sharp, select, other]);
        m.state.display_quality_threshold = 0.15;
        m.state.kp_suggestions = vec![suggestion(a_id, pid, "Ola", 0.4), suggestion(b_id, pid, "Ola", 0.4)];
        assert_eq!(m.items().len(), 2);

        m.state.set_review_photo_scope(Some(vec!["a2.jpg".to_string()]));
        let items = m.items();
        assert_eq!(items.iter().map(|i| i.group_id()).collect::<Vec<_>>(), vec![a_id]);
        assert_eq!(m.state.all_items(&m.db).len(), 2);
        assert_eq!(m.state.focus_face_id(&m.db, &items[0]), Some(select_id));

        m.state.set_review_photo_scope(None::<Vec<String>>);
        assert_eq!(m.items().len(), 2);
        let a_item = m.items().into_iter().find(|i| i.group_id() == a_id).unwrap();
        assert_eq!(m.state.focus_face_id(&m.db, &a_item), Some(sharp_id));
    }

    #[test]
    fn naming_a_face_in_an_unnamed_group_keeps_it_there_and_names_the_group() {
        let gid = GroupId::new();
        let (a, b) = (f(0.0, "a", gid), f(5.0, "b", gid));
        let loose = f(30.0, "c", gid);
        let loose_id = loose.id;
        let mut m = Model::new(vec![group(gid, None, &[&a, &b, &loose])], vec![a, b, loose]);
        let item = uncertain(loose_id, gid, FaceMatchDoubt::WeakResemblance);
        assert_eq!(m.state.naming(&m.db, &item), Some(FaceReviewNaming::NameGroup));

        m.review().name_item(&item, "  Nora ");
        assert_eq!(m.group(gid).unwrap().name.as_deref(), Some("Nora"));
        assert_eq!(m.face(loose_id).confirmed_cluster_id, Some(gid));
        assert_eq!(m.state.last_step(&m.db, false).map(|s| s.summary.as_str()), Some("Named Nora"));

        m.undo();
        assert_eq!(m.group(gid).unwrap().name, None);
        assert_eq!(m.face(loose_id).confirmed_cluster_id, None);
    }

    #[test]
    fn a_name_another_group_has_moves_the_face_there_and_a_new_name_gets_a_group() {
        let (nora, lone_id, other_lone_id) = (GroupId::new(), GroupId::new(), GroupId::new());
        let n = f(0.0, "a", nora);
        let lone = f(5.0, "b", lone_id);
        let other_lone = f(60.0, "c", other_lone_id);
        let (lone_face, other_face) = (lone.id, other_lone.id);
        let groups = vec![
            group(nora, Some("Nora"), &[&n]),
            group(lone_id, None, &[&lone]),
            group(other_lone_id, None, &[&other_lone]),
        ];
        let mut m = Model::new(groups, vec![n, lone, other_lone]);
        let unmatched = |face: FaceId, g: GroupId| {
            uncertain(face, g, FaceMatchDoubt::CouldBe(vec![DoubtCandidate { name: "Nora".into(), group_id: nora }]))
        };
        assert_eq!(m.state.naming(&m.db, &unmatched(lone_face, lone_id)), Some(FaceReviewNaming::NameFace));

        m.review().name_item(&unmatched(lone_face, lone_id), "nora");
        assert_eq!(m.face(lone_face).cluster_id, nora);
        assert_eq!(m.group(nora).unwrap().name.as_deref(), Some("Nora"));

        m.review().name_item(&unmatched(other_face, other_lone_id), "Kari");
        let kari = m.group(m.face(other_face).cluster_id).unwrap();
        assert_eq!(kari.name.as_deref(), Some("Kari"));
        assert_eq!(kari.face_ids, vec![other_face]);
        assert!(kari.user_created);
        assert!(m.face(other_face).has_rejected(nora));
    }

    #[test]
    fn another_name_for_a_suggested_person_rejects_the_suggestion() {
        let (gid, ola) = (GroupId::new(), PersonId::new());
        let a = f(0.0, "a", gid);
        let mut m = Model::new(vec![user_group(gid, None, &[&a])], vec![a]);
        m.state.kp_suggestions = vec![suggestion(gid, ola, "Ola", 0.4)];
        let item = m.items().first().cloned().unwrap();
        assert_eq!(m.state.naming(&m.db, &item), Some(FaceReviewNaming::OtherName));

        m.review().name_item(&item, "Per");
        let named = m.group(gid).unwrap();
        assert_eq!(named.name.as_deref(), Some("Per"));
        assert_eq!(named.known_person_id, None);
        assert_eq!(named.rejected_known_person_ids, vec![ola]);
        assert!(m.items().is_empty());

        // Typing the suggested name is the same as Yes.
        m.undo();
        let item = m.items().first().cloned().unwrap();
        m.review().name_item(&item, "ola");
        assert_eq!(m.group(gid).unwrap().name.as_deref(), Some("Ola"));
        assert_eq!(m.group(gid).unwrap().known_person_id, Some(ola));
    }

    #[test]
    fn the_grid_marks_the_group_the_answer_points_to() {
        let (face_id, own, nora, kari, pid) =
            (FaceId::new(), GroupId::new(), GroupId::new(), GroupId::new(), PersonId::new());
        assert_eq!(uncertain(face_id, own, FaceMatchDoubt::WeakResemblance).target_group_id(), own);
        assert_eq!(
            uncertain(face_id, own, FaceMatchDoubt::CloserTo { name: "Kari".into(), group_id: kari })
                .target_group_id(),
            own
        );
        let could_be = FaceMatchDoubt::CouldBe(vec![
            DoubtCandidate { name: "Nora".into(), group_id: nora },
            DoubtCandidate { name: "Kari".into(), group_id: kari },
        ]);
        assert_eq!(uncertain(face_id, own, could_be).target_group_id(), nora);
        let mut s = suggestion(own, pid, "Nora", 0.6);
        s.target_group_id = Some(nora);
        assert_eq!(FaceReviewItem::new(FaceReviewKind::KnownPerson(s)).target_group_id(), nora);
        assert_eq!(
            FaceReviewItem::new(FaceReviewKind::AutoNamed { group_id: own, name: "Nora".into() }).target_group_id(),
            own
        );
        assert_eq!(
            FaceReviewItem::new(FaceReviewKind::PossibleMerge { group_id: own, other_group_id: nora, similarity: 0.5 })
                .target_group_id(),
            nora
        );
    }

    #[test]
    fn two_unnamed_groups_can_be_merged_and_named_at_once() {
        let (a_id, b_id, named) = (GroupId::new(), GroupId::new(), GroupId::new());
        let (a, b) = (f(0.0, "a", a_id), f(5.0, "b", b_id));
        let n = f(40.0, "c", named);
        let (af, bf) = (a.id, b.id);
        let groups = vec![
            user_group(a_id, None, &[&a]),
            user_group(b_id, None, &[&b]),
            group(named, Some("Nora"), &[&n]),
        ];
        let mut m = Model::new(groups, vec![a, b, n]);
        let pair = FaceReviewItem::new(FaceReviewKind::PossibleMerge { group_id: a_id, other_group_id: b_id, similarity: 0.5 });
        let with_named =
            FaceReviewItem::new(FaceReviewKind::PossibleMerge { group_id: a_id, other_group_id: named, similarity: 0.5 });
        assert_eq!(m.state.naming(&m.db, &pair), Some(FaceReviewNaming::MergeAndName));
        assert_eq!(m.state.naming(&m.db, &with_named), Some(FaceReviewNaming::OtherName));

        m.review().name_item(&pair, "Kari");
        assert!(m.group(a_id).is_none());
        assert_eq!(m.group(b_id).unwrap().name.as_deref(), Some("Kari"));
        let faces: HashSet<FaceId> = m.group(b_id).unwrap().face_ids.iter().copied().collect();
        assert_eq!(faces, HashSet::from([af, bf]));
    }

    #[test]
    fn naming_an_unnamed_group_after_another_group_merges_the_whole_group() {
        let (gid, kari) = (GroupId::new(), GroupId::new());
        let (a, b) = (f(0.0, "a", gid), f(5.0, "b", gid));
        let loose = f(30.0, "c", gid);
        let k = f(60.0, "d", kari);
        let all: HashSet<FaceId> = [a.id, b.id, loose.id, k.id].into();
        let loose_id = loose.id;
        let groups = vec![group(gid, None, &[&a, &b, &loose]), group(kari, Some("Kari"), &[&k])];
        let mut m = Model::new(groups, vec![a, b, loose, k]);
        let item = uncertain(loose_id, gid, FaceMatchDoubt::WeakResemblance);
        assert_eq!(m.state.naming(&m.db, &item), Some(FaceReviewNaming::NameGroup));

        m.review().name_item(&item, "kari");
        assert!(m.group(gid).is_none());
        let faces: HashSet<FaceId> = m.group(kari).unwrap().face_ids.iter().copied().collect();
        assert_eq!(faces, all);
    }

    #[test]
    fn yes_to_a_suggestion_names_the_group_when_its_target_lost_the_person() {
        let (gid, target, ola) = (GroupId::new(), GroupId::new(), PersonId::new());
        let (a, t) = (f(0.0, "a", gid), f(5.0, "b", target));
        let t_id = t.id;
        let mut m = Model::new(vec![user_group(gid, None, &[&a]), user_group(target, None, &[&t])], vec![a, t]);
        let mut s = suggestion(gid, ola, "Ola", 0.6);
        s.target_group_id = Some(target);
        m.review().accept_known_person_suggestion(&s);
        assert_eq!(m.group(target).unwrap().face_ids, vec![t_id]);
        assert_eq!(m.group(gid).unwrap().name.as_deref(), Some("Ola"));
        assert_eq!(m.group(gid).unwrap().known_person_id, Some(ola));
    }

    #[test]
    fn merging_keeps_the_source_groups_no_answers() {
        let (a_id, b_id, c_id, per) = (GroupId::new(), GroupId::new(), GroupId::new(), PersonId::new());
        let (a, b, c) = (f(0.0, "a", a_id), f(5.0, "b", b_id), f(60.0, "c", c_id));
        let mut source = user_group(a_id, None, &[&a]);
        source.rejected_known_person_ids = vec![per];
        source.not_same_person_as_cluster_ids = vec![c_id];
        let groups = vec![source, user_group(b_id, None, &[&b]), user_group(c_id, None, &[&c])];
        let mut m = Model::new(groups, vec![a, b, c]);
        m.db.merge_clusters(a_id, b_id);
        let merged = m.group(b_id).unwrap();
        assert_eq!(merged.rejected_known_person_ids, vec![per]);
        assert_eq!(merged.not_same_person_as_cluster_ids, vec![c_id]);
    }

    #[test]
    fn undo_is_not_offered_once_the_face_data_changed_without_the_user() {
        let (gid, pid) = (GroupId::new(), PersonId::new());
        let a = f(0.0, "a", gid);
        let mut g = group(gid, Some("Ola"), &[&a]);
        g.known_person_id = Some(pid);
        g.auto_named_from_known_people = true;
        let mut m = Model::new(vec![g], vec![a]);
        let item = m.items().first().cloned().unwrap();
        m.review().reject(&item);
        assert!(m.state.last_step(&m.db, false).is_some());
        assert!(m.state.last_step(&m.db, true).is_none(), "not while scanning");

        // A scan result lands: undoing the old snapshot would drop it.
        let new_face = f(90.0, "new", gid);
        m.db.detections.push(new_face);
        m.db.note_data_change();
        assert!(m.state.last_step(&m.db, false).is_none());
        m.undo();
        assert_eq!(m.db.detections.len(), 2);
    }

    #[test]
    fn not_this_person_on_a_known_person_group_stores_negatives() {
        let gid = GroupId::new();
        let (a, b) = (f(0.0, "a", gid), f(5.0, "b", gid));
        let bid = b.id;
        let mut m = Model::new(vec![group(gid, Some("Ola"), &[&a, &b])], vec![a, b]);
        let person = crate::known_people::KnownPerson::new("Ola");
        let pid = person.id;
        m.kp.people.push(person);
        assert_eq!(m.review().known_person_id_for_group(gid), Some(pid));
        m.review().reject_faces(&HashSet::from([bid]), gid);
        assert!(m.face(bid).has_rejected(gid));
        let writes = m.state.take_known_people_writes();
        assert!(matches!(&writes[..], [KnownPeopleWrite::RecordNegatives { person_id, examples }]
            if *person_id == pid && examples.len() == 1 && examples[0].1 == bid));
    }

    #[test]
    fn match_results_name_the_best_group_and_suggest_the_rest() {
        let (g1, g2, pid) = (GroupId::new(), GroupId::new(), PersonId::new());
        let (a, b) = (f(0.0, "a", g1), f(5.0, "b", g2));
        let mut m = Model::new(vec![user_group(g1, None, &[&a]), user_group(g2, None, &[&b])], vec![a, b]);
        let gm = |g: GroupId, d: f32| GroupMatch {
            group_id: g,
            person_id: pid,
            person_name: "Ola".into(),
            distance: d,
            sampled_face_count: 1,
            agreeing_face_count: 1,
            vetoed_face_count: 0,
            is_confident: true,
            alternatives: Vec::new(),
        };
        let matches = HashMap::from([(g1, gm(g1, 0.3)), (g2, gm(g2, 0.4))]);
        assert_eq!(m.review().apply_match_results(&matches), 1);
        let named = m.group(g1).unwrap();
        assert_eq!(named.name.as_deref(), Some("Ola"));
        assert!(named.auto_named_from_known_people);
        assert_eq!(m.group(g2).unwrap().name, None, "never merged or double-named");
        assert_eq!(m.state.kp_suggestions.len(), 1);
        assert_eq!(m.state.kp_suggestions[0].group_id, g2);
        assert_eq!(m.state.kp_suggestions[0].target_group_id, Some(g1));
    }
}
