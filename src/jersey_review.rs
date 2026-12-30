//! The jersey review queue as pure logic: a port of the review model in SwiftUI's
//! `FaceRecognitionViewModel` (FRVM:404-695, 4400-4670): items and reasons, the stable order
//! (matched numbers first, then numbers nobody wears), decisions with one-step undo, number
//! corrections that work without a roster (7ad7f073), Switch Team, rejecting a repeated misread
//! in one step, and the face-group plan applied on confirm (e81ed5a3).
//!
//! [`ReviewSession`] owns the live [`FolderJerseyData`]. Group changes are applied to that copy
//! and queued as [`GroupEdit`]s for the authoritative face store: replay them on the Rust
//! [`FaceDatabase`] with [`apply_group_edits_to_face_database`], or into SwiftUI's
//! `face_data.json` with [`apply_group_edits_to_face_data`].

use crate::face_id::FaceId;
use crate::faces::{FaceCluster, FaceDatabase};
use crate::jersey_data::{
    FolderJerseyData, JerseyFace, JerseyGroup, NumberClaimState, NumberDetection, file_name_of_url,
};
use crate::jersey_resolve::{self, Resolution};
use crate::match_roster::{MatchMode, MatchRoster, TeamSide};
use crate::teams::{Team, TeamMember};
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Undo history depth (SwiftUI keeps 100 steps).
pub const MAX_REVIEW_STEPS: usize = 100;

/// Why a claim is waiting for review (SwiftUI `SportsReviewReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewReason {
    NumberOnly,
    UnconfirmedFace,
    AmbiguousSide,
    NotOnTeamSheet,
}

impl ReviewReason {
    /// The review card's explanation (EFMV:1750-1757).
    pub fn card_text(self) -> &'static str {
        match self {
            ReviewReason::NumberOnly => "number only — no face. Could be a supporter.",
            ReviewReason::UnconfirmedFace => "face not yet identified — verify the number.",
            ReviewReason::AmbiguousSide => "on both teams — pick a side.",
            ReviewReason::NotOnTeamSheet => {
                "nobody on the team sheet has this number. Correct it if it was misread."
            }
        }
    }
}

/// One claim awaiting a decision.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewItem {
    pub detection: NumberDetection,
    pub reason: ReviewReason,
}

impl ReviewItem {
    pub fn id(&self) -> &str {
        &self.detection.id
    }

    /// Whether there is one name to accept as it stands.
    pub fn can_confirm(&self) -> bool {
        matches!(self.reason, ReviewReason::NumberOnly | ReviewReason::UnconfirmedFace)
    }
}

/// The review items of one photo, kept together in the queue.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewPhotoGroup {
    /// The photo's file name in the folder.
    pub file_name: String,
    pub image_url: String,
    pub items: Vec<ReviewItem>,
    pub is_on_team_sheet: bool,
}

impl ReviewPhotoGroup {
    /// A photo can be listed twice: with its matched numbers, and later with the others.
    pub fn id(&self) -> String {
        if self.is_on_team_sheet { self.file_name.clone() } else { format!("unlisted:{}", self.file_name) }
    }
}

/// What a review step did, for the "last decision" bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewAction {
    Confirmed,
    Rejected,
    PickedTeam,
    SwitchedTeam,
    Corrected,
}

impl ReviewAction {
    /// "Last decision" bar label (EFMV:1538-1546).
    pub fn label(self) -> &'static str {
        match self {
            ReviewAction::Confirmed => "Confirmed",
            ReviewAction::Rejected => "Rejected",
            ReviewAction::PickedTeam => "Team picked",
            ReviewAction::SwitchedTeam => "Team switched",
            ReviewAction::Corrected => "Number corrected",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewChange {
    pub before: NumberDetection,
    pub after: NumberDetection,
    pub face_side: Option<TeamSide>,
    pub face_number: Option<u32>,
    pub was_ambiguous: bool,
}

/// One undoable decision; dismissing a whole card is one step.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewStep {
    pub id: u64,
    pub action: ReviewAction,
    pub changes: Vec<ReviewChange>,
    /// Groups and faces before the step, when it changed the groups.
    pub groups_before: Option<(Vec<JerseyGroup>, Vec<JerseyFace>)>,
    pub revision_before: u64,
    pub revision_after: u64,
}

/// What confirming a number does to the face groups (SwiftUI `JerseyGroupPlan`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JerseyGroupPlan {
    /// Nothing changes.
    Existing { group_id: String },
    /// The face joins the player's group.
    MoveFace { face_id: String, group_id: String },
    /// The face's unnamed group is named after the player.
    NameGroup { group_id: String, name: String },
    /// The face starts a group of its own named after the player.
    NewGroup { face_id: String, name: String },
    /// A number without a face for a player with no group: a new confirmed player only.
    NewPlayer { name: String },
}

impl JerseyGroupPlan {
    /// The group the grid marks, when it exists already.
    pub fn target_group_id(&self) -> Option<&str> {
        match self {
            JerseyGroupPlan::Existing { group_id }
            | JerseyGroupPlan::MoveFace { group_id, .. }
            | JerseyGroupPlan::NameGroup { group_id, .. } => Some(group_id),
            _ => None,
        }
    }
}

/// A face-group change to replay on the authoritative face store.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupEdit {
    MoveFaces { face_ids: Vec<String>, to_group: String },
    NameGroup { group_id: String, name: String, known_person_id: Option<String> },
    /// A new group (id chosen here) holding `face_ids`, taken out of their groups.
    NewGroup { group_id: String, face_ids: Vec<String> },
    /// Put groups and face membership back as they were (undo).
    Restore { groups: Vec<JerseyGroup>, faces: Vec<JerseyFace> },
}

/// A confirmed player for the Sports lens (SwiftUI `SportsPlayerCard`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerCard {
    pub name: String,
    pub representative_face_id: Option<String>,
    pub team_side: Option<TeamSide>,
    pub image_count: usize,
    pub detection_ids: Vec<String>,
}

/// Finder-style file name order (`localizedStandardCompare`): case-insensitive, digit runs by
/// value.
pub fn finder_compare(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((d, run)) if *d == digit => run.push(c),
                _ => out.push((digit, c.to_string())),
            }
        }
        out
    }
    let (ca, cb) = (chunks(a), chunks(b));
    for ((da, ra), (db, rb)) in ca.iter().zip(cb.iter()) {
        let ord = if *da && *db {
            let (ta, tb) = (ra.trim_start_matches('0'), rb.trim_start_matches('0'));
            ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb))
        } else {
            ra.to_lowercase().cmp(&rb.to_lowercase())
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ca.len().cmp(&cb.len())
}

fn name_key(name: Option<&str>) -> String {
    name.unwrap_or("").trim().to_lowercase()
}

fn is_same_claim(a: &NumberDetection, b: &NumberDetection) -> bool {
    a.number == b.number
        && a.effective_claim_state() == b.effective_claim_state()
        && a.resolved_player_name == b.resolved_player_name
        && a.manual_team_side == b.manual_team_side
}

/// The jersey review state of one folder.
#[derive(Debug, Clone)]
pub struct ReviewSession {
    pub data: FolderJerseyData,
    pub roster: Option<MatchRoster>,
    /// Claims needing a side (rebuilt by every resolution).
    pub ambiguous: Vec<String>,
    /// Arrival wave per photo file name (0 = present before the scan).
    arrivals: HashMap<String, u32>,
    arrival_wave: u32,
    steps: Vec<ReviewStep>,
    next_step_id: u64,
    /// Bumped by every user edit (SwiftUI `userEditRevision`).
    pub user_edit_revision: u64,
    recording: bool,
    step_changed_groups: bool,
    /// The browser's filter scope as photo file names, when one is set.
    pub photo_scope: Option<HashSet<String>>,
    /// Known People names by id, for roster players linked to a person.
    pub known_person_names: HashMap<String, String>,
    /// Group changes waiting to be replayed on the face store.
    pub pending_group_edits: Vec<GroupEdit>,
    /// Unsaved changes, and whether any came from the user (vs. automatic resolution).
    pub has_unsaved_changes: bool,
    pub has_unsaved_user_edits: bool,
}

impl ReviewSession {
    pub fn new(data: FolderJerseyData, roster: Option<MatchRoster>) -> Self {
        Self {
            data,
            roster,
            ambiguous: Vec::new(),
            arrivals: HashMap::new(),
            arrival_wave: 1,
            steps: Vec::new(),
            next_step_id: 1,
            user_edit_revision: 0,
            recording: false,
            step_changed_groups: false,
            photo_scope: None,
            known_person_names: HashMap::new(),
            pending_group_edits: Vec::new(),
            has_unsaved_changes: false,
            has_unsaved_user_edits: false,
        }
    }

    /// The tagging name for a roster player (Known Person name when linked).
    pub fn display_name(&self, player: &TeamMember) -> String {
        jersey_resolve::display_name(player, &|id| self.known_person_names.get(id).cloned())
    }

    fn commit(&mut self, is_user_edit: bool) {
        self.has_unsaved_changes = true;
        if is_user_edit {
            self.user_edit_revision = self.user_edit_revision.wrapping_add(1);
            self.has_unsaved_user_edits = true;
        }
    }

    /// Record an edit made outside the queue (renaming a group, …) so ⌘Z no longer reaches
    /// past it.
    pub fn note_other_user_edit(&mut self) {
        self.commit(true);
    }

    fn is_ambiguous(&self, id: &str) -> bool {
        self.ambiguous.iter().any(|a| a == id)
    }

    fn remove_ambiguous(&mut self, id: &str) {
        self.ambiguous.retain(|a| a != id);
    }

    fn detection_index(&self, id: &str) -> Option<usize> {
        self.data.number_detections.iter().position(|d| d.id == id)
    }

    // ---- resolution and live numbers -------------------------------------------------

    /// Re-run resolution. Automatic runs (live scan, folder open) are not user edits.
    pub fn resolve(&mut self, is_automatic: bool) {
        let Some(roster) = self.roster.clone() else { return };
        let names = self.known_person_names.clone();
        let display = move |p: &TeamMember| jersey_resolve::display_name(p, &|id| names.get(id).cloned());
        let before = self.data.number_detections.clone();
        let before_faces = self.data.faces.clone();
        if let Some(ambiguous) = jersey_resolve::run_sports_resolution(&mut self.data, &roster, &display) {
            self.ambiguous = ambiguous;
            if before != self.data.number_detections || before_faces != self.data.faces {
                self.commit(!is_automatic);
            }
        }
    }

    /// Start arrival tracking: numbers already present count as wave 0.
    pub fn start_live_numbers(&mut self) {
        self.arrivals.clear();
        for d in &self.data.number_detections {
            self.arrivals.entry(file_name_of_url(&d.image_url)).or_insert(0);
        }
        self.arrival_wave = 1;
    }

    /// Photos whose numbers just appeared join the end of the queue.
    pub fn note_numbers_arrived<'a>(&mut self, file_names: impl IntoIterator<Item = &'a str>) {
        for name in file_names {
            self.arrivals.entry(name.to_string()).or_insert(self.arrival_wave);
        }
    }

    /// Close the current arrival wave (after each live resolution).
    pub fn advance_arrival_wave(&mut self) {
        self.arrival_wave += 1;
    }

    fn arrival(&self, file_name: &str) -> u32 {
        self.arrivals.get(file_name).copied().unwrap_or(0)
    }

    // ---- queue ------------------------------------------------------------------------

    fn matched_groups(&self) -> Vec<ReviewPhotoGroup> {
        let rank = |d: &NumberDetection| if d.associated_face_id.is_none() { 0 } else { 1 };
        let has_name = |d: &NumberDetection| d.resolved_player_name.as_deref().is_some_and(|n| !n.is_empty());
        let mut by_photo: BTreeMap<String, Vec<ReviewItem>> = BTreeMap::new();
        for d in &self.data.number_detections {
            if d.effective_claim_state() != NumberClaimState::Suggested {
                continue;
            }
            let reason = if self.is_ambiguous(&d.id) {
                ReviewReason::AmbiguousSide
            } else if has_name(d) {
                if d.associated_face_id.is_none() { ReviewReason::NumberOnly } else { ReviewReason::UnconfirmedFace }
            } else {
                continue;
            };
            by_photo
                .entry(file_name_of_url(&d.image_url))
                .or_default()
                .push(ReviewItem { detection: d.clone(), reason });
        }
        // Ranked over every claim with a name, not only pending ones, so a decision never
        // reorders the queue.
        let mut photo_rank: HashMap<String, u32> = HashMap::new();
        for d in &self.data.number_detections {
            if has_name(d) || self.is_ambiguous(&d.id) {
                let e = photo_rank.entry(file_name_of_url(&d.image_url)).or_insert(1);
                *e = (*e).min(rank(d));
            }
        }
        let mut groups: Vec<ReviewPhotoGroup> = by_photo
            .into_iter()
            .map(|(file_name, mut items)| {
                items.sort_by(|a, b| {
                    let (x, y) = (&a.detection, &b.detection);
                    rank(x)
                        .cmp(&rank(y))
                        .then(x.bounding_box.min_x().partial_cmp(&y.bounding_box.min_x()).unwrap_or(Ordering::Equal))
                        .then(x.number.cmp(&y.number))
                        .then(x.id.cmp(&y.id))
                });
                ReviewPhotoGroup { image_url: items[0].detection.image_url.clone(), file_name, items, is_on_team_sheet: true }
            })
            .collect();
        groups.sort_by(|a, b| {
            self.arrival(&a.file_name)
                .cmp(&self.arrival(&b.file_name))
                .then(
                    photo_rank.get(&a.file_name).copied().unwrap_or(1).cmp(&photo_rank.get(&b.file_name).copied().unwrap_or(1)),
                )
                .then(finder_compare(&a.file_name, &b.file_name))
                .then(a.id().cmp(&b.id()))
        });
        groups
    }

    fn unlisted_groups(&self) -> Vec<ReviewPhotoGroup> {
        if !self.roster.as_ref().is_some_and(MatchRoster::is_ready) {
            return Vec::new();
        }
        let mut by_photo: BTreeMap<String, Vec<ReviewItem>> = BTreeMap::new();
        for d in &self.data.number_detections {
            if d.effective_claim_state() != NumberClaimState::Suggested
                || d.resolved_player_name.as_deref().is_some_and(|n| !n.is_empty())
                || self.is_ambiguous(&d.id)
            {
                continue;
            }
            let face_group_named = d
                .associated_face_id
                .as_deref()
                .and_then(|f| self.data.group_of_face(f))
                .is_some_and(|g| g.trimmed_name().is_some());
            if face_group_named {
                continue;
            }
            by_photo
                .entry(file_name_of_url(&d.image_url))
                .or_default()
                .push(ReviewItem { detection: d.clone(), reason: ReviewReason::NotOnTeamSheet });
        }
        let mut groups: Vec<ReviewPhotoGroup> = by_photo
            .into_iter()
            .map(|(file_name, mut items)| {
                items.sort_by(|a, b| {
                    a.detection
                        .bounding_box
                        .min_x()
                        .partial_cmp(&b.detection.bounding_box.min_x())
                        .unwrap_or(Ordering::Equal)
                        .then(a.detection.id.cmp(&b.detection.id))
                });
                ReviewPhotoGroup { image_url: items[0].detection.image_url.clone(), file_name, items, is_on_team_sheet: false }
            })
            .collect();
        groups.sort_by(|a, b| {
            self.arrival(&a.file_name)
                .cmp(&self.arrival(&b.file_name))
                .then(finder_compare(&a.file_name, &b.file_name))
                .then(a.id().cmp(&b.id()))
        });
        groups
    }

    /// Everything to review regardless of the browser's filters: matched, then unlisted.
    pub fn all_photo_groups(&self) -> Vec<ReviewPhotoGroup> {
        let mut groups = self.matched_groups();
        groups.extend(self.unlisted_groups());
        groups
    }

    /// The queue as shown: limited to the browser's filter scope when one is set.
    pub fn photo_groups(&self) -> Vec<ReviewPhotoGroup> {
        let all = self.all_photo_groups();
        match &self.photo_scope {
            Some(scope) => all.into_iter().filter(|g| scope.contains(&g.file_name)).collect(),
            None => all,
        }
    }

    /// The flat queue for keyboard navigation.
    pub fn items(&self) -> Vec<ReviewItem> {
        self.photo_groups().into_iter().flat_map(|g| g.items).collect()
    }

    /// How often each unlisted number was read, for rejecting a repeated misread at once.
    pub fn unlisted_number_counts(&self) -> BTreeMap<u32, usize> {
        let mut out = BTreeMap::new();
        for item in self.unlisted_groups().into_iter().flat_map(|g| g.items) {
            *out.entry(item.detection.number).or_insert(0) += 1;
        }
        out
    }

    /// Every number found in the folder, matched or not (SwiftUI `jerseyNumberCount`).
    pub fn jersey_number_count(&self) -> usize {
        let claimed: HashSet<String> = self
            .data
            .number_detections
            .iter()
            .filter_map(|n| n.associated_face_id.as_ref().map(|f| f.to_ascii_uppercase()))
            .collect();
        self.data.number_detections.len()
            + self
                .data
                .faces
                .iter()
                .filter(|f| f.jersey.jersey_number.is_some() && !claimed.contains(&f.id.to_ascii_uppercase()))
                .count()
    }

    /// Confirmed players, most-photographed first (the names Apply writes).
    pub fn confirmed_player_cards(&self) -> Vec<PlayerCard> {
        let mut grouped: BTreeMap<String, Vec<&NumberDetection>> = BTreeMap::new();
        for d in &self.data.number_detections {
            if d.effective_claim_state() != NumberClaimState::Confirmed {
                continue;
            }
            let Some(name) = d.resolved_player_name.as_deref().filter(|n| !n.is_empty()) else { continue };
            grouped.entry(name.to_string()).or_default().push(d);
        }
        let mut face_photos: HashMap<String, HashSet<String>> = HashMap::new();
        for g in &self.data.groups {
            if g.excluded_from_person_shown {
                continue;
            }
            let key = name_key(g.name.as_deref());
            if key.is_empty() {
                continue;
            }
            let photos = face_photos.entry(key).or_default();
            for fid in &g.face_ids {
                if let Some(f) = self.data.face(fid) {
                    photos.insert(f.file_name.clone());
                }
            }
        }
        let mut cards: Vec<PlayerCard> = grouped
            .into_iter()
            .map(|(name, dets)| {
                let mut photos = face_photos.get(&name_key(Some(&name))).cloned().unwrap_or_default();
                photos.extend(dets.iter().map(|d| file_name_of_url(&d.image_url)));
                PlayerCard {
                    representative_face_id: dets.iter().find_map(|d| d.associated_face_id.clone()),
                    team_side: dets.iter().find_map(|d| d.team_side),
                    image_count: photos.len(),
                    detection_ids: dets.iter().map(|d| d.id.clone()).collect(),
                    name,
                }
            })
            .collect();
        cards.sort_by(|a, b| b.image_count.cmp(&a.image_count).then(a.name.cmp(&b.name)));
        cards
    }

    // ---- undo -------------------------------------------------------------------------

    /// Run edits as one undoable step; calls inside `edits` join it.
    pub fn recording_step(&mut self, action: ReviewAction, ids: &[String], edits: impl FnOnce(&mut Self)) {
        if self.recording {
            edits(self);
            return;
        }
        let before = self.data.clone();
        let ambiguous_before = self.ambiguous.clone();
        let revision_before = self.user_edit_revision;
        self.recording = true;
        self.step_changed_groups = false;
        edits(self);
        self.recording = false;

        let ids: HashSet<&String> = ids.iter().collect();
        let after: HashMap<&str, &NumberDetection> =
            self.data.number_detections.iter().map(|d| (d.id.as_str(), d)).collect();
        let changes: Vec<ReviewChange> = before
            .number_detections
            .iter()
            .filter_map(|old| {
                if !ids.contains(&old.id) {
                    return None;
                }
                let new = after.get(old.id.as_str())?;
                if is_same_claim(old, new) {
                    return None;
                }
                let face = old.associated_face_id.as_deref().and_then(|f| before.face(f));
                Some(ReviewChange {
                    before: old.clone(),
                    after: (*new).clone(),
                    face_side: face.and_then(|f| f.jersey.team_side),
                    face_number: face.and_then(|f| f.jersey.jersey_number),
                    was_ambiguous: ambiguous_before.iter().any(|a| a == &old.id),
                })
            })
            .collect();
        if changes.is_empty() {
            return;
        }
        let id = self.next_step_id;
        self.next_step_id += 1;
        self.steps.push(ReviewStep {
            id,
            action,
            changes,
            groups_before: self.step_changed_groups.then(|| (before.groups.clone(), before.faces.clone())),
            revision_before,
            revision_after: self.user_edit_revision,
        });
        if self.steps.len() > MAX_REVIEW_STEPS {
            self.steps.remove(0);
        }
    }

    /// The latest decision still in effect.
    pub fn last_step(&self) -> Option<&ReviewStep> {
        let by_id: HashMap<&str, &NumberDetection> =
            self.data.number_detections.iter().map(|d| (d.id.as_str(), d)).collect();
        let step = self.steps.iter().rev().find(|s| {
            s.changes
                .iter()
                .all(|c| by_id.get(c.after.id.as_str()).is_some_and(|d| is_same_claim(d, &c.after)))
        })?;
        if step.groups_before.is_some() && step.revision_after != self.user_edit_revision {
            return None;
        }
        Some(step)
    }

    /// Whether ⌘Z may undo: only while the decision is the latest edit of any kind.
    pub fn can_undo_with_keyboard(&self) -> bool {
        self.last_step().is_some_and(|s| s.revision_after == self.user_edit_revision)
    }

    /// Undo the latest decision; returns the first restored claim's id (it gets focus).
    pub fn undo(&mut self) -> Option<String> {
        let step = self.last_step()?.clone();
        if let Some((groups, faces)) = &step.groups_before {
            self.data.groups = groups.clone();
            // Restore membership only; jersey fields are restored per change below.
            for face in self.data.faces.iter_mut() {
                if let Some(old) = faces.iter().find(|f| f.id == face.id) {
                    face.group_id = old.group_id.clone();
                }
            }
            self.pending_group_edits.push(GroupEdit::Restore { groups: groups.clone(), faces: faces.clone() });
        }
        for change in &step.changes {
            let Some(i) = self.detection_index(&change.before.id) else { continue };
            let old = &change.before;
            let d = &mut self.data.number_detections[i];
            d.number = old.number;
            d.number_confidence = old.number_confidence;
            d.team_side = old.team_side;
            d.manual_team_side = old.manual_team_side;
            d.resolved_player_name = old.resolved_player_name.clone();
            d.claim_state = old.claim_state;
            if let Some(face_id) = &old.associated_face_id
                && let Some(face) = self.data.face_mut(face_id)
            {
                face.jersey.team_side = change.face_side;
                face.jersey.jersey_number = change.face_number;
            }
        }
        self.commit(true);
        for change in &step.changes {
            self.remove_ambiguous(&change.before.id);
            if change.was_ambiguous {
                self.ambiguous.push(change.before.id.clone());
            }
        }
        if let Some(index) = self.steps.iter().position(|s| s.id == step.id) {
            self.steps.truncate(index);
        }
        let revision = self.user_edit_revision;
        if let Some(last) = self.steps.last_mut()
            && last.revision_after == step.revision_before
        {
            last.revision_after = revision;
        }
        step.changes.first().map(|c| c.before.id.clone())
    }

    // ---- decisions --------------------------------------------------------------------

    fn set_claim_state(&mut self, state: NumberClaimState, id: &str) {
        let Some(i) = self.detection_index(id) else { return };
        self.data.number_detections[i].claim_state = Some(state);
        // A confirmed name must not change when more photos shift which colour is which team.
        if state == NumberClaimState::Confirmed
            && self.data.number_detections[i].manual_team_side.is_none()
            && let Some(roster) = &self.roster
            && roster.effective_mode() == MatchMode::Team
        {
            let d = &self.data.number_detections[i];
            if let Resolution::Resolved(player, side) = jersey_resolve::resolve(d.number, d.team_side, roster) {
                let name = jersey_resolve::display_name(player, &|id| self.known_person_names.get(id).cloned());
                if Some(&name) == d.resolved_player_name.as_ref() {
                    let d = &mut self.data.number_detections[i];
                    d.team_side = Some(side);
                    d.manual_team_side = Some(side);
                }
            }
        }
        self.commit(true);
    }

    /// The team-sheet player a claim names (for the Known People link when naming a group).
    fn roster_player_for(&self, d: &NumberDetection) -> Option<TeamMember> {
        let roster = self.roster.as_ref()?;
        let side = if roster.effective_mode() == MatchMode::Event {
            Some(TeamSide::Home)
        } else {
            d.manual_team_side.or(d.team_side)
        };
        match jersey_resolve::resolve(d.number, side, roster) {
            Resolution::Resolved(player, _) if Some(self.display_name(player)) == d.resolved_player_name => {
                Some(player.clone())
            }
            _ => None,
        }
    }

    /// Accept a claim: its name is written on Apply, and its face joins the player in the face
    /// groups, in the same undo step. Returns the plan that was applied.
    pub fn confirm(&mut self, id: &str) -> Option<JerseyGroupPlan> {
        let detection = self.data.detection(id).cloned();
        let plan = detection.as_ref().and_then(|d| self.jersey_group_plan(d));
        let player = detection.as_ref().and_then(|d| self.roster_player_for(d));
        let applied = plan.clone();
        self.recording_step(ReviewAction::Confirmed, &[id.to_string()], |s| {
            s.set_claim_state(NumberClaimState::Confirmed, id);
            s.remove_ambiguous(id);
            if let Some(plan) = plan {
                s.apply_group_plan(plan, player.as_ref());
            }
        });
        applied
    }

    /// Reject a claim (kept, so re-resolution never resurrects it).
    pub fn reject(&mut self, id: &str) {
        self.recording_step(ReviewAction::Rejected, &[id.to_string()], |s| {
            s.set_claim_state(NumberClaimState::Rejected, id);
            s.remove_ambiguous(id);
        });
    }

    /// Pick a side for an ambiguous claim; it stays suggested.
    pub fn assign_side(&mut self, side: TeamSide, id: &str) {
        self.recording_step(ReviewAction::PickedTeam, &[id.to_string()], |s| s.apply_side(side, id));
    }

    fn apply_side(&mut self, side: TeamSide, id: &str) {
        let Some(roster) = self.roster.clone() else { return };
        let Some(i) = self.detection_index(id) else { return };
        let d = &mut self.data.number_detections[i];
        d.team_side = Some(side);
        d.manual_team_side = Some(side);
        let face_id = d.associated_face_id.clone();
        let number = d.number;
        if let Some(face_id) = face_id
            && let Some(face) = self.data.face_mut(&face_id)
        {
            face.jersey.team_side = Some(side);
        }
        if let Resolution::Resolved(player, _) = jersey_resolve::resolve(number, Some(side), &roster) {
            let name = self.display_name(player);
            self.data.number_detections[i].resolved_player_name = Some(name);
        }
        self.commit(true);
        self.remove_ambiguous(id);
    }

    /// The same number on the other team, for Switch Team.
    pub fn other_team_match(&self, d: &NumberDetection) -> Option<jersey_resolve::RosterNumberMatch> {
        let roster = self.roster.as_ref()?;
        jersey_resolve::other_team_match(roster, d, &|p| self.display_name(p))
    }

    /// The claim's team and the opponent, for the review card.
    pub fn claim_teams(&self, d: &NumberDetection) -> Option<(&Team, Option<&Team>)> {
        jersey_resolve::claim_teams(self.roster.as_ref()?, d)
    }

    /// Move the claim to the other team's player with the same number; stays suggested.
    pub fn switch_team(&mut self, id: &str) -> bool {
        let Some(d) = self.data.detection(id).cloned() else { return false };
        let Some(side) = self.other_team_match(&d).and_then(|m| m.side) else { return false };
        self.recording_step(ReviewAction::SwitchedTeam, &[id.to_string()], |s| s.apply_side(side, id));
        true
    }

    /// Correct a misread number. Works without a match setup (the old name is cleared); with
    /// one, the number is resolved again. The claim goes back to suggested.
    pub fn correct_number(&mut self, id: &str, new_number: u32) {
        self.recording_step(ReviewAction::Corrected, &[id.to_string()], |s| s.apply_correction(new_number, id));
    }

    fn apply_correction(&mut self, new_number: u32, id: &str) {
        let Some(i) = self.detection_index(id) else { return };
        if self.data.number_detections[i].number == new_number || new_number > 99 {
            return;
        }
        let d = &mut self.data.number_detections[i];
        d.number = new_number;
        d.number_confidence = 1.0;
        let face_id = d.associated_face_id.clone();
        let side = d.team_side;
        if let Some(face_id) = face_id
            && let Some(face) = self.data.face_mut(&face_id)
        {
            face.jersey.jersey_number = Some(new_number);
        }
        self.remove_ambiguous(id);
        let resolved_name = match self.roster.as_ref().filter(|r| r.is_ready()) {
            Some(roster) => match jersey_resolve::resolve(new_number, side, roster) {
                Resolution::Resolved(player, _) => Some(self.display_name(player)),
                Resolution::Ambiguous { .. } => {
                    self.ambiguous.push(id.to_string());
                    None
                }
                Resolution::NotFound => None,
            },
            None => None,
        };
        let d = &mut self.data.number_detections[i];
        d.resolved_player_name = resolved_name;
        d.claim_state = Some(NumberClaimState::Suggested);
        self.commit(true);
    }

    /// Reject every unlisted reading of `number` (a digit in a sponsor logo) as one step.
    pub fn reject_unlisted_numbers(&mut self, number: u32) {
        let ids: Vec<String> = self
            .unlisted_groups()
            .into_iter()
            .flat_map(|g| g.items)
            .filter(|i| i.detection.number == number)
            .map(|i| i.detection.id)
            .collect();
        let set: HashSet<String> = ids.iter().cloned().collect();
        self.recording_step(ReviewAction::Rejected, &ids, |s| {
            for d in s.data.number_detections.iter_mut() {
                if set.contains(&d.id) {
                    d.claim_state = Some(NumberClaimState::Rejected);
                }
            }
            s.commit(true);
        });
    }

    /// Drag a number onto a group ("Move to ‹group›"): confirms it with the group's name, or
    /// names an unnamed group after the number's player.
    pub fn bind_number_detection(&mut self, id: &str, group_id: &str) {
        let Some(i) = self.detection_index(id) else { return };
        let Some(group) = self.data.group(group_id).cloned() else { return };
        let representative = group.face_ids.first().cloned();
        self.data.number_detections[i].associated_face_id = representative;
        if let Some(name) = group.trimmed_name() {
            let d = &mut self.data.number_detections[i];
            d.resolved_player_name = Some(name.to_string());
            d.claim_state = Some(NumberClaimState::Confirmed);
            self.commit(true);
        } else if let Some(resolved) = self.data.number_detections[i]
            .resolved_player_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
        {
            self.data.number_detections[i].claim_state = Some(NumberClaimState::Confirmed);
            self.commit(true);
            self.name_group(&group.id, &resolved, None);
        } else {
            self.commit(true);
        }
        self.remove_ambiguous(id);
    }

    /// Detach a number from the face it was attached to (it becomes standalone).
    pub fn detach_number_from_face(&mut self, id: &str) {
        let Some(i) = self.detection_index(id) else { return };
        if let Some(face_id) = self.data.number_detections[i].associated_face_id.clone()
            && let Some(face) = self.data.face_mut(&face_id)
        {
            face.jersey.jersey_number = None;
            face.jersey.number_confidence = None;
            face.jersey.jersey_number_box = None;
        }
        self.data.number_detections[i].associated_face_id = None;
        self.commit(true);
    }

    /// Set or clear a group's display-only number ("Change Number…", "Clear Manual Number").
    pub fn set_manual_number(&mut self, group_id: &str, number: Option<u32>) {
        if let Some(g) = self.data.groups.iter_mut().find(|g| g.id.eq_ignore_ascii_case(group_id)) {
            g.manual_number = number.filter(|n| *n <= 99);
            self.commit(true);
        }
    }

    /// New teams or mode: hand-picked sides referred to the old teams.
    pub fn clear_manual_team_sides(&mut self) {
        if !self.data.number_detections.iter().any(|d| d.manual_team_side.is_some()) {
            return;
        }
        for d in self.data.number_detections.iter_mut() {
            d.manual_team_side = None;
        }
        self.commit(true);
    }

    // ---- face groups ------------------------------------------------------------------

    /// How confirming this number would place it in the face groups, or `None` while it has
    /// no player. The player's group is the largest non-excluded group with their name.
    pub fn jersey_group_plan(&self, d: &NumberDetection) -> Option<JerseyGroupPlan> {
        let name = d.resolved_player_name.as_deref().map(str::trim).filter(|n| !n.is_empty())?.to_string();
        let player_key = name_key(Some(&name));
        let player_group = self
            .data
            .groups
            .iter()
            .filter(|g| !g.excluded_from_person_shown && name_key(g.name.as_deref()) == player_key)
            .max_by_key(|g| g.face_ids.len());
        let face_group = d
            .associated_face_id
            .as_deref()
            .and_then(|f| self.data.face(f))
            .and_then(|f| f.group_id.as_deref().map(|g| (f.id.clone(), g)))
            .and_then(|(fid, gid)| self.data.group(gid).map(|g| (fid, g)));
        let Some((face_id, group)) = face_group else {
            return Some(match player_group {
                Some(g) => JerseyGroupPlan::Existing { group_id: g.id.clone() },
                None => JerseyGroupPlan::NewPlayer { name },
            });
        };
        if name_key(group.name.as_deref()) == player_key {
            return Some(JerseyGroupPlan::Existing { group_id: group.id.clone() });
        }
        if let Some(pg) = player_group {
            return Some(JerseyGroupPlan::MoveFace { face_id, group_id: pg.id.clone() });
        }
        if name_key(group.name.as_deref()).is_empty() {
            let unmatched = group.face_ids.len() == 1 && !group.user_created;
            return Some(if unmatched {
                JerseyGroupPlan::NewGroup { face_id, name }
            } else {
                JerseyGroupPlan::NameGroup { group_id: group.id.clone(), name }
            });
        }
        Some(JerseyGroupPlan::NewGroup { face_id, name })
    }

    fn apply_group_plan(&mut self, plan: JerseyGroupPlan, player: Option<&TeamMember>) {
        let known = player.and_then(|p| p.known_person_id.clone());
        let display = |s: &Self, fallback: &str| player.map(|p| s.display_name(p)).unwrap_or_else(|| fallback.to_string());
        match plan {
            JerseyGroupPlan::Existing { .. } | JerseyGroupPlan::NewPlayer { .. } => return,
            JerseyGroupPlan::MoveFace { face_id, group_id } => self.move_faces(&[face_id], &group_id),
            JerseyGroupPlan::NameGroup { group_id, name } => {
                let name = display(self, &name);
                self.name_group(&group_id, &name, known);
            }
            JerseyGroupPlan::NewGroup { face_id, name } => {
                let name = display(self, &name);
                let Some(group) = self.data.group_of_face(&face_id).cloned() else { return };
                if group.face_ids.len() == 1 && group.trimmed_name().is_none() {
                    self.name_group(&group.id, &name, known);
                } else if let Some(new_id) = self.create_group(&[face_id]) {
                    self.name_group(&new_id, &name, known);
                }
            }
        }
        self.step_changed_groups = true;
    }

    fn remove_faces_from_groups(&mut self, face_ids: &[String]) {
        for fid in face_ids {
            let Some(gid) = self.data.face(fid).and_then(|f| f.group_id.clone()) else { continue };
            if let Some(g) = self.data.groups.iter_mut().find(|g| g.id.eq_ignore_ascii_case(&gid)) {
                g.face_ids.retain(|f| !f.eq_ignore_ascii_case(fid));
            }
        }
        self.data.groups.retain(|g| !g.face_ids.is_empty());
    }

    /// Move faces into an existing group (SwiftUI `moveFaces`).
    pub fn move_faces(&mut self, face_ids: &[String], to_group: &str) {
        self.remove_faces_from_groups(face_ids);
        let Some(target) = self.data.groups.iter().position(|g| g.id.eq_ignore_ascii_case(to_group)) else { return };
        let target_id = self.data.groups[target].id.clone();
        for fid in face_ids {
            self.data.groups[target].face_ids.push(fid.clone());
            if let Some(face) = self.data.face_mut(fid) {
                face.group_id = Some(target_id.clone());
            }
        }
        self.pending_group_edits.push(GroupEdit::MoveFaces { face_ids: face_ids.to_vec(), to_group: target_id });
        self.commit(true);
    }

    /// A new user-created group holding `face_ids` (SwiftUI `createNewGroup(withFaces:)`).
    pub fn create_group(&mut self, face_ids: &[String]) -> Option<String> {
        if face_ids.is_empty() {
            return None;
        }
        self.remove_faces_from_groups(face_ids);
        let id = crate::teams::new_uuid();
        for fid in face_ids {
            if let Some(face) = self.data.face_mut(fid) {
                face.group_id = Some(id.clone());
            }
        }
        self.data.groups.push(JerseyGroup {
            id: id.clone(),
            face_ids: face_ids.to_vec(),
            user_created: true,
            ..Default::default()
        });
        self.pending_group_edits.push(GroupEdit::NewGroup { group_id: id.clone(), face_ids: face_ids.to_vec() });
        self.commit(true);
        Some(id)
    }

    /// Name a group (with the roster player's Known People link when there is one).
    pub fn name_group(&mut self, group_id: &str, name: &str, known_person_id: Option<String>) {
        let Some(g) = self.data.groups.iter_mut().find(|g| g.id.eq_ignore_ascii_case(group_id)) else { return };
        let trimmed = name.trim().to_string();
        g.name = (!trimmed.is_empty()).then(|| trimmed.clone());
        if known_person_id.is_some() {
            g.known_person_id = known_person_id.clone();
        }
        let id = g.id.clone();
        self.pending_group_edits.push(GroupEdit::NameGroup { group_id: id, name: trimmed, known_person_id });
        self.commit(true);
    }

    /// Hand the queued group changes to the caller.
    pub fn take_group_edits(&mut self) -> Vec<GroupEdit> {
        std::mem::take(&mut self.pending_group_edits)
    }

    /// Replace the face/group view after the face store changed (e.g. the Rust face database
    /// assigned real ids to new groups), keeping every number.
    pub fn replace_faces_and_groups(&mut self, faces: Vec<JerseyFace>, groups: Vec<JerseyGroup>) {
        let jerseys: HashMap<String, crate::jersey_data::FaceJersey> =
            self.data.faces.iter().map(|f| (f.id.to_ascii_uppercase(), f.jersey)).collect();
        let manual: HashMap<String, u32> = self
            .data
            .groups
            .iter()
            .filter_map(|g| g.manual_number.map(|n| (g.id.to_ascii_uppercase(), n)))
            .collect();
        self.data.faces = faces
            .into_iter()
            .map(|mut f| {
                if let Some(j) = jerseys.get(&f.id.to_ascii_uppercase()) {
                    f.jersey = *j;
                }
                f
            })
            .collect();
        self.data.groups = groups
            .into_iter()
            .map(|mut g| {
                if g.manual_number.is_none() {
                    g.manual_number = manual.get(&g.id.to_ascii_uppercase()).copied();
                }
                g
            })
            .collect();
    }
}

// -----------------------------------------------------------------------------
// Replaying group edits
// -----------------------------------------------------------------------------

/// Replay group edits on the Rust face database through its own methods. New groups get the
/// database's ids; rebuild the session's view afterwards with
/// [`crate::jersey_data::from_face_database`] + [`ReviewSession::replace_faces_and_groups`].
pub fn apply_group_edits_to_face_database(db: &mut FaceDatabase, edits: &[GroupEdit]) {
    let mut new_ids: HashMap<String, FaceId> = HashMap::new();
    let resolve_group = |id: &str, new_ids: &HashMap<String, FaceId>| -> Option<FaceId> {
        new_ids.get(id).copied().or_else(|| FaceId::parse(id))
    };
    let face_ids = |ids: &[String]| -> Vec<FaceId> { ids.iter().filter_map(|f| FaceId::parse(f)).collect() };
    for edit in edits {
        match edit {
            GroupEdit::MoveFaces { face_ids: f, to_group } => {
                if let Some(target) = resolve_group(to_group, &new_ids) {
                    db.move_detections_to_cluster(&face_ids(f), target);
                }
            }
            GroupEdit::NewGroup { group_id, face_ids: f } => {
                if let Some(id) = db.split_detections_to_new_cluster(&face_ids(f)) {
                    new_ids.insert(group_id.clone(), id);
                }
            }
            GroupEdit::NameGroup { group_id, name, .. } => {
                if let Some(id) = resolve_group(group_id, &new_ids) {
                    let surviving = db.rename_cluster(id, name);
                    if surviving != id {
                        new_ids.insert(group_id.clone(), surviving);
                    }
                }
            }
            GroupEdit::Restore { groups, faces } => restore_face_database_groups(db, groups, faces),
        }
    }
}

/// Undo support for the face database: put clusters and membership back as the snapshot had
/// them, keeping each surviving cluster's other fields.
fn restore_face_database_groups(db: &mut FaceDatabase, groups: &[JerseyGroup], faces: &[JerseyFace]) {
    let old_clusters: HashMap<FaceId, FaceCluster> = db.clusters.iter().map(|c| (c.id, c.clone())).collect();
    db.clusters = groups
        .iter()
        .filter_map(|g| {
            let id = FaceId::parse(&g.id)?;
            let previous = old_clusters.get(&id).cloned();
            let face_ids: Vec<FaceId> = g.face_ids.iter().filter_map(|f| FaceId::parse(f)).collect();
            let mut cluster = previous.clone().unwrap_or_else(|| FaceCluster::new(id, None, Vec::new()));
            cluster.name = g.name.clone();
            cluster.representative_face_id = previous
                .and_then(|c| c.representative_face_id)
                .filter(|r| face_ids.contains(r));
            cluster.face_ids = face_ids;
            if old_clusters.get(&id).is_none() {
                cluster.ignored = g.excluded_from_person_shown;
                cluster.user_created = g.user_created;
            }
            Some(cluster)
        })
        .collect();
    let membership: HashMap<FaceId, FaceId> = faces
        .iter()
        .filter_map(|f| Some((FaceId::parse(&f.id)?, FaceId::parse(f.group_id.as_deref()?)?)))
        .collect();
    for det in db.detections.iter_mut() {
        if let Some(cid) = membership.get(&det.id) {
            det.cluster_id = *cid;
        }
    }
    db.note_user_edit();
}

/// Replay group edits into a parsed SwiftUI `face_data.json`, mirroring `moveFaces`,
/// `createNewGroup` and `nameGroup`: `groups[].faceIDs/name/knownPersonID/representativeFaceID`,
/// new groups with `userCreated`, emptied groups removed, and each moved face's
/// `groupID`/`confirmedGroupID`.
pub fn apply_group_edits_to_face_data(root: &mut Value, edits: &[GroupEdit]) -> anyhow::Result<()> {
    let obj = root.as_object_mut().ok_or_else(|| anyhow::anyhow!("face_data.json is not an object"))?;
    for edit in edits {
        match edit {
            GroupEdit::MoveFaces { face_ids, to_group } => {
                remove_faces_from_json_groups(obj, face_ids);
                if let Some(group) = json_group_mut(obj, to_group) {
                    if let Some(ids) = group.get_mut("faceIDs").and_then(Value::as_array_mut) {
                        ids.extend(face_ids.iter().map(|f| Value::String(f.clone())));
                    }
                    set_json_face_group(obj, face_ids, to_group);
                }
            }
            GroupEdit::NewGroup { group_id, face_ids } => {
                remove_faces_from_json_groups(obj, face_ids);
                let mut g = Map::new();
                g.insert("id".into(), Value::String(group_id.clone()));
                g.insert("faceIDs".into(), Value::Array(face_ids.iter().map(|f| Value::String(f.clone())).collect()));
                if let Some(first) = face_ids.first() {
                    g.insert("representativeFaceID".into(), Value::String(first.clone()));
                }
                g.insert("userCreated".into(), Value::Bool(true));
                if let Some(groups) = obj.get_mut("groups").and_then(Value::as_array_mut) {
                    groups.push(Value::Object(g));
                }
                set_json_face_group(obj, face_ids, group_id);
            }
            GroupEdit::NameGroup { group_id, name, known_person_id } => {
                if let Some(group) = json_group_mut(obj, group_id) {
                    if name.is_empty() {
                        group.remove("name");
                    } else {
                        group.insert("name".into(), Value::String(name.clone()));
                    }
                    if let Some(k) = known_person_id {
                        group.insert("knownPersonID".into(), Value::String(k.clone()));
                    }
                }
            }
            GroupEdit::Restore { groups, faces } => {
                let keep: HashSet<String> = groups.iter().map(|g| g.id.to_ascii_uppercase()).collect();
                if let Some(arr) = obj.get_mut("groups").and_then(Value::as_array_mut) {
                    arr.retain(|g| {
                        g.get("id").and_then(Value::as_str).is_some_and(|id| keep.contains(&id.to_ascii_uppercase()))
                    });
                    for snapshot in groups {
                        let existing = arr.iter_mut().find(|g| {
                            g.get("id").and_then(Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(&snapshot.id))
                        });
                        let ids = Value::Array(snapshot.face_ids.iter().map(|f| Value::String(f.clone())).collect());
                        match existing.and_then(Value::as_object_mut) {
                            Some(g) => {
                                g.insert("faceIDs".into(), ids);
                                match &snapshot.name {
                                    Some(n) => g.insert("name".into(), Value::String(n.clone())),
                                    None => g.remove("name"),
                                };
                                match &snapshot.known_person_id {
                                    Some(k) => g.insert("knownPersonID".into(), Value::String(k.clone())),
                                    None => g.remove("knownPersonID"),
                                };
                                fix_representative(g);
                            }
                            None => {
                                let mut g = Map::new();
                                g.insert("id".into(), Value::String(snapshot.id.clone()));
                                g.insert("faceIDs".into(), ids);
                                if let Some(n) = &snapshot.name {
                                    g.insert("name".into(), Value::String(n.clone()));
                                }
                                if let Some(k) = &snapshot.known_person_id {
                                    g.insert("knownPersonID".into(), Value::String(k.clone()));
                                }
                                if snapshot.user_created {
                                    g.insert("userCreated".into(), Value::Bool(true));
                                }
                                fix_representative(&mut g);
                                arr.push(Value::Object(g));
                            }
                        }
                    }
                }
                let membership: HashMap<String, Option<String>> =
                    faces.iter().map(|f| (f.id.to_ascii_uppercase(), f.group_id.clone())).collect();
                if let Some(arr) = obj.get_mut("faces").and_then(Value::as_array_mut) {
                    for face in arr.iter_mut().filter_map(Value::as_object_mut) {
                        let Some(id) = face.get("id").and_then(Value::as_str).map(str::to_ascii_uppercase) else {
                            continue;
                        };
                        if let Some(group) = membership.get(&id) {
                            match group {
                                Some(g) => face.insert("groupID".into(), Value::String(g.clone())),
                                None => face.remove("groupID"),
                            };
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn json_group_mut<'a>(obj: &'a mut Map<String, Value>, id: &str) -> Option<&'a mut Map<String, Value>> {
    obj.get_mut("groups")?.as_array_mut()?.iter_mut().find_map(|g| {
        let matches = g.get("id").and_then(Value::as_str).is_some_and(|gid| gid.eq_ignore_ascii_case(id));
        if matches { g.as_object_mut() } else { None }
    })
}

fn fix_representative(g: &mut Map<String, Value>) {
    let ids: Vec<String> = g
        .get("faceIDs")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let rep_ok = g
        .get("representativeFaceID")
        .and_then(Value::as_str)
        .is_some_and(|r| ids.iter().any(|f| f.eq_ignore_ascii_case(r)));
    if !rep_ok && let Some(first) = ids.first() {
        g.insert("representativeFaceID".into(), Value::String(first.clone()));
    }
}

fn remove_faces_from_json_groups(obj: &mut Map<String, Value>, face_ids: &[String]) {
    let moving: HashSet<String> = face_ids.iter().map(|f| f.to_ascii_uppercase()).collect();
    let Some(groups) = obj.get_mut("groups").and_then(Value::as_array_mut) else { return };
    for g in groups.iter_mut().filter_map(Value::as_object_mut) {
        if let Some(ids) = g.get_mut("faceIDs").and_then(Value::as_array_mut) {
            ids.retain(|f| f.as_str().is_none_or(|s| !moving.contains(&s.to_ascii_uppercase())));
        }
        fix_representative(g);
    }
    groups.retain(|g| g.get("faceIDs").and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
}

fn set_json_face_group(obj: &mut Map<String, Value>, face_ids: &[String], group_id: &str) {
    let moving: HashSet<String> = face_ids.iter().map(|f| f.to_ascii_uppercase()).collect();
    let Some(faces) = obj.get_mut("faces").and_then(Value::as_array_mut) else { return };
    for f in faces.iter_mut().filter_map(Value::as_object_mut) {
        if f.get("id").and_then(Value::as_str).is_some_and(|id| moving.contains(&id.to_ascii_uppercase())) {
            f.insert("groupID".into(), Value::String(group_id.to_string()));
            f.insert("confirmedGroupID".into(), Value::String(group_id.to_string()));
        }
    }
}

/// Save a session into SwiftUI's `face_data.json`: number keys plus queued group edits, in one
/// reservation-locked read-modify-write. Clears the unsaved flags on success.
pub fn save_session_to_face_data(session: &mut ReviewSession) -> anyhow::Result<crate::jersey_data::SaveOutcome> {
    let edits = session.pending_group_edits.clone();
    let outcome = crate::jersey_data::modify_face_data(&session.data.folder, |root| {
        apply_group_edits_to_face_data(root, &edits)?;
        crate::jersey_data::apply_number_keys(root, &session.data)
    })?;
    if outcome == crate::jersey_data::SaveOutcome::Saved {
        session.pending_group_edits.clear();
        session.has_unsaved_changes = false;
        session.has_unsaved_user_edits = false;
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jersey_data::{FaceJersey, VisionRect};
    use crate::jersey_resolve::test_fixtures::team;
    use std::path::Path;

    const FOLDER: &str = "/synthetic-sports-review";

    fn det(file: &str, number: u32, x: f64, face: Option<&str>, name: Option<&str>) -> NumberDetection {
        let mut d = NumberDetection::new(
            crate::swift_url::file_url_string(&Path::new(FOLDER).join(file), false),
            number,
            0.9,
            VisionRect::new(x, 0.2, 0.1, 0.1),
        );
        d.associated_face_id = face.map(str::to_string);
        d.resolved_player_name = name.map(str::to_string);
        d.claim_state = Some(NumberClaimState::Suggested);
        d
    }

    fn session(numbers: Vec<NumberDetection>) -> ReviewSession {
        let mut data = FolderJerseyData::empty(Path::new(FOLDER));
        data.number_detections = numbers;
        ReviewSession::new(data, None)
    }

    fn numbers(s: &ReviewSession) -> Vec<u32> {
        s.items().iter().map(|i| i.detection.number).collect()
    }

    fn roster_with(home: Team, away: Option<Team>) -> MatchRoster {
        let mut m = MatchRoster::new(Path::new(FOLDER));
        m.home_team_snapshot = Some(home);
        m.away_team_snapshot = away;
        m.mode = Some(MatchMode::Team);
        m
    }

    fn face(id: &str, file: &str, group: &str) -> JerseyFace {
        JerseyFace {
            id: id.into(),
            file_name: file.into(),
            face_rect: VisionRect::default(),
            group_id: Some(group.into()),
            jersey: FaceJersey::default(),
        }
    }

    fn group(id: &str, name: Option<&str>, faces: &[&str]) -> JerseyGroup {
        JerseyGroup {
            id: id.into(),
            name: name.map(str::to_string),
            face_ids: faces.iter().map(|f| f.to_string()).collect(),
            ..Default::default()
        }
    }

    // SportsReviewQueueGroupingTests.groupsMultipleDetectionsPerImage
    #[test]
    fn groups_multiple_detections_per_image() {
        let a1 = det("IMG_001.JPG", 12, 0.6, Some("FA"), Some("Player Twelve"));
        let a2 = det("IMG_001.JPG", 7, 0.2, None, Some("Player Seven"));
        let b = det("IMG_002.JPG", 5, 0.3, Some("FB"), Some("Player Five"));
        let c = det("IMG_003.JPG", 9, 0.4, None, Some("Player Nine"));
        let mut s = session(vec![b, a1.clone(), c, a2.clone()]);
        let groups = s.photo_groups();
        let files: Vec<&str> = groups.iter().map(|g| g.file_name.as_str()).collect();
        assert_eq!(files, ["IMG_001.JPG", "IMG_003.JPG", "IMG_002.JPG"]);
        assert_eq!(groups[0].items.iter().map(|i| i.detection.number).collect::<Vec<_>>(), [7, 12]);
        assert_eq!(
            groups[0].items.iter().map(|i| i.reason).collect::<Vec<_>>(),
            [ReviewReason::NumberOnly, ReviewReason::UnconfirmedFace]
        );
        assert_eq!(numbers(&s), [7, 12, 9, 5]);
        s.confirm(&a2.id);
        assert_eq!(numbers(&s), [12, 9, 5], "deciding one claim must not reorder the rest");
        s.reject(&a1.id);
        assert_eq!(numbers(&s), [9, 5]);
    }

    // SportsReviewQueueGroupingTests.undoesReviewDecisions
    #[test]
    fn undoes_review_decisions() {
        let mk = |n: u32, name: Option<&str>| {
            let mut d = det("IMG_001.JPG", n, n as f64 / 100.0, None, name);
            d.number_confidence = 0.5;
            d
        };
        let seven = mk(7, None);
        let nine = mk(9, Some("Nine"));
        let strays = [mk(80, None), mk(81, None)];
        let mut s = session(vec![seven.clone(), nine.clone(), strays[0].clone(), strays[1].clone()]);
        s.roster = Some(roster_with(
            team("Home", (1.0, 0.0, 0.0), &[(7, "Home Seven")]),
            Some(team("Away", (1.0, 0.0, 0.0), &[(7, "Away Seven")])),
        ));
        s.ambiguous = vec![seven.id.clone()];
        let current = |s: &ReviewSession, id: &str| s.data.detection(id).unwrap().clone();
        assert!(s.last_step().is_none());
        assert_eq!(s.undo(), None);

        s.assign_side(TeamSide::Home, &seven.id);
        s.confirm(&seven.id);
        s.correct_number(&nine.id, 7);
        let stray_ids: Vec<String> = strays.iter().map(|d| d.id.clone()).collect();
        s.recording_step(ReviewAction::Rejected, &stray_ids, |s| {
            for id in &stray_ids {
                s.reject(id);
            }
        });
        assert_eq!(s.last_step().unwrap().changes.len(), 2);

        assert!(s.can_undo_with_keyboard());
        assert_eq!(s.undo().as_deref(), Some(strays[0].id.as_str()));
        assert!(strays.iter().all(|d| current(&s, &d.id).effective_claim_state() == NumberClaimState::Suggested));
        assert!(s.can_undo_with_keyboard());
        assert_eq!(s.undo().as_deref(), Some(nine.id.as_str()));
        assert_eq!(current(&s, &nine.id).number, 9);
        assert_eq!(current(&s, &nine.id).resolved_player_name.as_deref(), Some("Nine"));
        assert!(current(&s, &nine.id).is_uncertain_reading());
        assert!(!s.ambiguous.contains(&nine.id));
        assert_eq!(s.undo().as_deref(), Some(seven.id.as_str()));
        assert_eq!(current(&s, &seven.id).effective_claim_state(), NumberClaimState::Suggested);
        assert_eq!(current(&s, &seven.id).resolved_player_name.as_deref(), Some("Home Seven"));
        assert_eq!(s.undo().as_deref(), Some(seven.id.as_str()));
        assert_eq!(current(&s, &seven.id).manual_team_side, None);
        assert_eq!(s.items().iter().find(|i| i.id() == seven.id).unwrap().reason, ReviewReason::AmbiguousSide);
        assert!(s.last_step().is_none());

        // Another kind of edit in between: the button still works, the shortcut does not.
        s.confirm(&nine.id);
        s.detach_number_from_face(&strays[0].id);
        assert!(s.last_step().is_some());
        assert!(!s.can_undo_with_keyboard());
        // A decision overtaken by a rescan is not offered at all.
        s.data.number_detections.retain(|d| d.id != nine.id);
        assert!(s.last_step().is_none());
    }

    // "A number is corrected even when the folder has no match setup" (7ad7f073)
    #[test]
    fn correction_without_match_roster() {
        let mut misread = det("A.JPG", 8, 0.4, None, Some("Old Eight"));
        misread.number_confidence = 1.0;
        let mut s = session(vec![misread.clone()]);
        assert!(s.roster.is_none());
        assert_eq!(s.items().iter().map(|i| i.id().to_string()).collect::<Vec<_>>(), [misread.id.clone()]);
        s.correct_number(&misread.id, 28);
        let corrected = s.data.detection(&misread.id).unwrap();
        assert_eq!(corrected.number, 28);
        assert_eq!(corrected.resolved_player_name, None);
        assert_eq!(s.last_step().unwrap().action, ReviewAction::Corrected);
        assert_eq!(s.undo().as_deref(), Some(misread.id.as_str()));
        assert_eq!(s.data.number_detections[0].number, 8);
        assert_eq!(s.data.number_detections[0].resolved_player_name.as_deref(), Some("Old Eight"));
    }

    // "Numbers nobody wears are reviewed last, and a corrected one joins the matched numbers"
    #[test]
    fn unlisted_numbers_come_last() {
        let mk = |file: &str, n: u32, name: Option<&str>, face: Option<&str>| {
            let mut d = det(file, n, 0.4, face, name);
            d.number_confidence = 1.0;
            d
        };
        let misread = mk("A.JPG", 1, None, None);
        let matched = mk("B.JPG", 7, Some("Home Seven"), None);
        let logos = [mk("B.JPG", 0, None, None), mk("C.JPG", 0, None, None)];
        let on_unnamed = mk("D.JPG", 55, None, Some("UF"));
        let on_named = mk("D.JPG", 56, None, Some("NF"));
        let mut rejected = mk("D.JPG", 57, None, None);
        rejected.claim_state = Some(NumberClaimState::Rejected);
        let mut s = session(vec![
            misread.clone(),
            matched.clone(),
            on_unnamed.clone(),
            on_named,
            rejected,
            logos[0].clone(),
            logos[1].clone(),
        ]);
        s.data.faces = vec![face("NF", "A.JPG", "NG"), face("UF", "A.JPG", "UG")];
        s.data.groups = vec![group("NG", Some("Known"), &["NF"]), group("UG", None, &["UF"])];
        let ids = |s: &ReviewSession| s.items().iter().map(|i| i.id().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&s), [matched.id.clone()], "without teams no number could match");

        s.roster = Some(roster_with(team("Home", (1.0, 0.0, 0.0), &[(7, "Home Seven"), (11, "Home Eleven")]), None));
        assert_eq!(
            ids(&s),
            [matched.id.clone(), misread.id.clone(), logos[0].id.clone(), logos[1].id.clone(), on_unnamed.id.clone()]
        );
        assert!(s.items()[1..].iter().all(|i| i.reason == ReviewReason::NotOnTeamSheet && !i.can_confirm()));
        let group_ids: HashSet<String> = s.photo_groups().iter().map(ReviewPhotoGroup::id).collect();
        assert_eq!(group_ids.len(), s.photo_groups().len());
        assert_eq!(s.unlisted_number_counts(), BTreeMap::from([(0, 2), (1, 1), (55, 1)]));

        s.reject_unlisted_numbers(0);
        assert_eq!(ids(&s), [matched.id.clone(), misread.id.clone(), on_unnamed.id.clone()]);
        assert_eq!(s.last_step().unwrap().changes.len(), 2);
        assert_eq!(s.undo().as_deref(), Some(logos[0].id.as_str()));
        assert_eq!(s.unlisted_number_counts()[&0], 2);

        s.correct_number(&misread.id, 11);
        let corrected = s.items().into_iter().find(|i| i.id() == misread.id).unwrap();
        assert_eq!(corrected.detection.resolved_player_name.as_deref(), Some("Home Eleven"));
        assert!(corrected.can_confirm());
        assert_eq!(ids(&s)[..2], [misread.id.clone(), matched.id.clone()]);
    }

    // "Switching team keeps the number, stays suggested, and survives re-resolution by colour"
    #[test]
    fn switch_team_is_sticky() {
        let home = team("Norway", (0.9, 0.1, 0.1), &[(9, "Nora Mørk"), (29, "Kristine Breistøl")]);
        let away = team("France", (0.1, 0.1, 0.9), &[(9, "Laura Flippes")]);
        let mut shared = det("A.JPG", 9, 0.4, None, Some("Nora Mørk"));
        shared.claim_state = None;
        shared.team_side = Some(TeamSide::Home);
        shared.jersey_color_rgb = Some(crate::jersey_data::ColorRgb::new(0.9, 0.1, 0.1));
        let mut home_only = det("A.JPG", 29, 0.4, None, None);
        home_only.claim_state = None;
        home_only.team_side = Some(TeamSide::Home);
        let mut s = session(vec![shared.clone(), home_only.clone()]);
        let roster = roster_with(home, Some(away));
        s.roster = Some(roster.clone());

        assert_eq!(s.other_team_match(&shared).unwrap().player_name, "Laura Flippes");
        assert!(s.other_team_match(&home_only).is_none());
        assert!(!s.switch_team(&home_only.id));
        let (current, other) = s.claim_teams(&home_only).unwrap();
        assert_eq!((current.name.as_str(), other.map(|t| t.name.as_str())), ("Norway", Some("France")));

        assert!(s.switch_team(&shared.id));
        let switched = s.data.detection(&shared.id).unwrap().clone();
        assert_eq!(switched.number, 9);
        assert_eq!(switched.resolved_player_name.as_deref(), Some("Laura Flippes"));
        assert_eq!(switched.effective_claim_state(), NumberClaimState::Suggested);
        assert_eq!(s.claim_teams(&switched).unwrap().0.name, "France");

        let resolved = jersey_resolve::reconcile_number_claims(
            Path::new(FOLDER),
            &[],
            &[],
            &s.data.number_detections,
            &roster,
            &|_| Some(TeamSide::Home),
            &|p| p.name.clone(),
        );
        assert_eq!(
            resolved.numbers.iter().find(|n| n.id == shared.id).unwrap().resolved_player_name.as_deref(),
            Some("Laura Flippes")
        );
        assert!(s.switch_team(&shared.id));
        assert_eq!(s.data.detection(&shared.id).unwrap().resolved_player_name.as_deref(), Some("Nora Mørk"));
    }

    fn grouping_session(groups: Vec<JerseyGroup>, faces: Vec<JerseyFace>, claims: Vec<NumberDetection>) -> ReviewSession {
        let mut s = session(claims);
        s.data.groups = groups;
        s.data.faces = faces;
        s
    }

    fn claim_on(face: Option<&JerseyFace>, file: &str, name: &str) -> NumberDetection {
        det(face.map_or(file, |f| f.file_name.as_str()), 7, 0.4, face.map(|f| f.id.as_str()), Some(name))
    }

    // JerseyConfirmGroupingTests.theFacesUnnamedGroupIsNamedAfterThePlayer
    #[test]
    fn unnamed_group_is_named_after_the_player() {
        let a = face("A", "a.jpg", "G");
        let b = face("B", "b.jpg", "G");
        let number = claim_on(Some(&a), "a.jpg", "Nora Mørk");
        let mut s = grouping_session(vec![group("G", None, &["A", "B"])], vec![a, b], vec![number.clone()]);
        assert_eq!(
            s.jersey_group_plan(&number),
            Some(JerseyGroupPlan::NameGroup { group_id: "G".into(), name: "Nora Mørk".into() })
        );
        s.confirm(&number.id);
        assert_eq!(s.data.group("G").unwrap().name.as_deref(), Some("Nora Mørk"));
        assert_eq!(s.data.number_detections[0].effective_claim_state(), NumberClaimState::Confirmed);

        assert_eq!(s.undo().as_deref(), Some(number.id.as_str()));
        assert_eq!(s.data.group("G").unwrap().name, None);
        assert_eq!(s.data.number_detections[0].effective_claim_state(), NumberClaimState::Suggested);

        s.confirm(&number.id);
        s.name_group("G", "Someone Else", None);
        assert!(s.last_step().is_none(), "putting groups back would undo the rename too");
    }

    // JerseyConfirmGroupingTests.theFaceJoinsThePlayersGroup
    #[test]
    fn face_joins_the_players_group() {
        let n = face("N", "a.jpg", "NORA");
        let x = face("X", "b.jpg", "OTHER");
        let y = face("Y", "c.jpg", "OTHER");
        let number = claim_on(Some(&x), "b.jpg", "Nora Mørk");
        let mut s = grouping_session(
            vec![group("NORA", Some("Nora Mørk"), &["N"]), group("OTHER", None, &["X", "Y"])],
            vec![n, x, y],
            vec![number.clone()],
        );
        assert_eq!(
            s.jersey_group_plan(&number),
            Some(JerseyGroupPlan::MoveFace { face_id: "X".into(), group_id: "NORA".into() })
        );
        s.confirm(&number.id);
        assert_eq!(s.data.face("X").unwrap().group_id.as_deref(), Some("NORA"));
        assert_eq!(s.data.group("OTHER").unwrap().face_ids, ["Y"]);
        assert_eq!(s.data.group("OTHER").unwrap().name, None);
        assert_eq!(
            s.take_group_edits(),
            [GroupEdit::MoveFaces { face_ids: vec!["X".into()], to_group: "NORA".into() }]
        );

        s.undo();
        assert_eq!(s.data.face("X").unwrap().group_id.as_deref(), Some("OTHER"));
        let ids: HashSet<&str> = s.data.group("OTHER").unwrap().face_ids.iter().map(String::as_str).collect();
        assert_eq!(ids, HashSet::from(["X", "Y"]));
        assert!(matches!(s.take_group_edits().as_slice(), [GroupEdit::Restore { .. }]));
    }

    // JerseyConfirmGroupingTests.anUnmatchedFaceOrSomeoneElsesFaceStartsANewGroup
    #[test]
    fn unmatched_or_someone_elses_face_starts_a_new_group() {
        let lone = face("LONE", "a.jpg", "LG");
        let k1 = face("K1", "b.jpg", "KARI");
        let k2 = face("K2", "c.jpg", "KARI");
        let on_lone = claim_on(Some(&lone), "a.jpg", "Nora Mørk");
        let on_kari = claim_on(Some(&k2), "c.jpg", "Ida");
        let mut s = grouping_session(
            vec![group("LG", None, &["LONE"]), group("KARI", Some("Kari"), &["K1", "K2"])],
            vec![lone, k1, k2],
            vec![on_lone.clone(), on_kari.clone()],
        );
        assert_eq!(
            s.jersey_group_plan(&on_lone),
            Some(JerseyGroupPlan::NewGroup { face_id: "LONE".into(), name: "Nora Mørk".into() })
        );
        assert_eq!(
            s.jersey_group_plan(&on_kari),
            Some(JerseyGroupPlan::NewGroup { face_id: "K2".into(), name: "Ida".into() })
        );
        s.confirm(&on_lone.id);
        assert_eq!(s.data.group("LG").unwrap().name.as_deref(), Some("Nora Mørk"));
        s.confirm(&on_kari.id);
        let ida = s.data.group_of_face("K2").unwrap();
        assert_eq!(ida.name.as_deref(), Some("Ida"));
        assert_eq!(ida.face_ids, ["K2"]);
        assert_eq!(s.data.group("KARI").unwrap().face_ids, ["K1"]);
    }

    // JerseyConfirmGroupingTests.aNumberWithoutAFaceOnlyAddsAPlayer
    #[test]
    fn number_without_a_face_only_adds_a_player() {
        let n = face("N", "a.jpg", "NORA");
        let known = claim_on(None, "b.jpg", "Nora Mørk");
        let unknown = claim_on(None, "c.jpg", "Ida");
        let mut s =
            grouping_session(vec![group("NORA", Some("Nora Mørk"), &["N"])], vec![n], vec![known.clone(), unknown.clone()]);
        assert_eq!(s.jersey_group_plan(&known), Some(JerseyGroupPlan::Existing { group_id: "NORA".into() }));
        assert_eq!(s.jersey_group_plan(&unknown), Some(JerseyGroupPlan::NewPlayer { name: "Ida".into() }));
        s.confirm(&unknown.id);
        assert_eq!(s.data.groups.len(), 1);
        assert_eq!(s.data.groups[0].name.as_deref(), Some("Nora Mørk"));
        assert_eq!(s.confirmed_player_cards().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Ida"]);
    }

    #[test]
    fn arrivals_put_late_photos_last() {
        let early = det("z.jpg", 7, 0.8, None, Some("Seven"));
        let late = det("a.jpg", 9, 0.8, None, Some("Nine"));
        let mut s = session(vec![]);
        s.start_live_numbers();
        s.data.number_detections.push(early);
        s.note_numbers_arrived(["z.jpg"]);
        s.advance_arrival_wave();
        s.data.number_detections.push(late);
        s.note_numbers_arrived(["a.jpg"]);
        assert_eq!(numbers(&s), [7, 9], "the later photo joins the end");
    }

    #[test]
    fn finder_order_is_natural_and_case_insensitive() {
        let mut names = vec!["IMG_10.jpg", "img_2.jpg", "IMG_1.jpg", "a.jpg"];
        names.sort_by(|a, b| finder_compare(a, b));
        assert_eq!(names, ["a.jpg", "IMG_1.jpg", "img_2.jpg", "IMG_10.jpg"]);
    }

    #[test]
    fn group_edits_replay_on_the_face_database() {
        use crate::faces::{FaceBox, FaceDetection};
        let fid = |n: u32| FaceId::parse(&format!("00000000-0000-0000-0000-{n:012}")).unwrap();
        let mut db = FaceDatabase::new();
        let mk = |id: u32, cluster: u32| FaceDetection {
            id: fid(id),
            photo_name: format!("{id}.jpg"),
            bbox: FaceBox { x: 0.1, y: 0.1, w: 0.1, h: 0.1 },
            confidence: 0.9,
            quality_score: 0.9,
            landmarks: None,
            embedding: vec![],
            cluster_id: fid(cluster),
            confirmed_cluster_id: None,
            rejected_cluster_ids: vec![],
            capture_quality: None,
            swift: Default::default(),
        };
        db.detections = vec![mk(1, 10), mk(2, 11), mk(3, 11)];
        let mut nora = FaceCluster::new(fid(10), Some("Nora".into()), vec![fid(1)]);
        nora.representative_face_id = Some(fid(1));
        let mut other = FaceCluster::new(fid(11), None, vec![fid(2), fid(3)]);
        other.representative_face_id = Some(fid(2));
        db.clusters = vec![nora, other];
        let data = crate::jersey_data::from_face_database(Path::new(FOLDER), &db);
        let mut s = ReviewSession::new(data, None);
        let face2 = fid(2).to_string();
        let mut claim = det("2.jpg", 7, 0.4, Some(face2.as_str()), Some("Nora"));
        claim.claim_state = None;
        s.data.number_detections.push(claim.clone());
        s.confirm(&claim.id);
        apply_group_edits_to_face_database(&mut db, &s.take_group_edits());
        assert_eq!(db.detections.iter().find(|d| d.id == fid(2)).unwrap().cluster_id, fid(10));
        assert_eq!(db.clusters.iter().find(|c| c.id == fid(11)).unwrap().face_ids, [fid(3)]);

        s.undo();
        apply_group_edits_to_face_database(&mut db, &s.take_group_edits());
        assert_eq!(db.detections.iter().find(|d| d.id == fid(2)).unwrap().cluster_id, fid(11));
        let restored = db.clusters.iter().find(|c| c.id == fid(11)).unwrap();
        assert_eq!(restored.face_ids, [fid(2), fid(3)]);
        assert!(
            restored.representative_face_id.is_none_or(|r| restored.face_ids.contains(&r)),
            "the representative is one of the restored faces"
        );
    }

    #[test]
    fn group_edits_replay_into_swift_face_data() {
        let mut root: Value = serde_json::json!({
            "faces": [
                {"id": "A", "groupID": "G1"},
                {"id": "B", "groupID": "G1"},
                {"id": "C", "groupID": "G2"}
            ],
            "groups": [
                {"id": "G1", "faceIDs": ["A", "B"], "representativeFaceID": "A"},
                {"id": "G2", "faceIDs": ["C"], "representativeFaceID": "C", "name": "Nora"}
            ]
        });
        let before = root.clone();
        let snapshot_groups = vec![group("G1", None, &["A", "B"]), group("G2", Some("Nora"), &["C"])];
        let snapshot_faces = vec![face("A", "a", "G1"), face("B", "b", "G1"), face("C", "c", "G2")];
        apply_group_edits_to_face_data(
            &mut root,
            &[
                GroupEdit::MoveFaces { face_ids: vec!["A".into()], to_group: "G2".into() },
                GroupEdit::NewGroup { group_id: "G3".into(), face_ids: vec!["B".into()] },
                GroupEdit::NameGroup { group_id: "G3".into(), name: "Ida".into(), known_person_id: Some("K".into()) },
            ],
        )
        .unwrap();
        assert_eq!(root["groups"].as_array().unwrap().len(), 2, "the emptied group is removed");
        assert_eq!(root["groups"][0]["faceIDs"], serde_json::json!(["C", "A"]));
        assert_eq!(root["groups"][1]["name"], "Ida");
        assert_eq!(root["groups"][1]["knownPersonID"], "K");
        assert_eq!(root["groups"][1]["userCreated"], true);
        assert_eq!(root["faces"][0]["groupID"], "G2");
        assert_eq!(root["faces"][0]["confirmedGroupID"], "G2");
        assert_eq!(root["faces"][1]["groupID"], "G3");

        apply_group_edits_to_face_data(&mut root, &[GroupEdit::Restore { groups: snapshot_groups, faces: snapshot_faces }])
            .unwrap();
        assert_eq!(root["groups"].as_array().unwrap().len(), 2);
        let g1 = root["groups"].as_array().unwrap().iter().find(|g| g["id"] == "G1").unwrap();
        assert_eq!(g1["faceIDs"], before["groups"][0]["faceIDs"]);
        assert_eq!(root["faces"][1]["groupID"], "G1");
    }
}
