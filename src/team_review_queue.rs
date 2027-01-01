//! The app side of SwiftUI's MCP team review queue (`MCPTeamReviewQueue` and
//! `MCPTeamReviewProposal` in Services/Automation/MCPTeamLibrary.swift, the reviewed writes in
//! `RosterLibraryPersistenceService`, @ ebe7aff1).
//!
//! With Teams iCloud sync on, SwiftUI's MCP helper doesn't write the library: it queues
//! `create_team` requests as `<TeamImports>/<team UUID>.json` (a bare team) and `update_team`
//! requests as `<TeamImports>/updates/<proposal UUID>.json` (a proposal with the full proposed
//! team). The app reviews them in Teams › Review Imports and records each decision next to the
//! request as `<UUID>.decision` holding `accepted` or `rejected`; the helper reports that status
//! when the client retries.
//!
//! The Rust app reads the same folder, so requests queued by either helper show up here.

use crate::teams::{Team, ids_match, is_uuid, preserving_face_links};
use anyhow::{Result, anyhow};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const MAX_FILE_BYTES: u64 = 2_097_152;
const MAX_CREATE_PROPOSALS: usize = 256;
const MAX_PROPOSALS: usize = 512;

/// SwiftUI `MCPTeamReviewProposal.Kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProposalKind {
    Create,
    Update,
}

/// SwiftUI `MCPTeamReviewProposal`.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamReviewProposal {
    /// The team id for a create request, the proposal id for an update (uppercase UUID).
    pub id: String,
    pub kind: ProposalKind,
    pub team: Team,
    #[allow(dead_code)] // Kept with the request; SwiftUI's helper matches retries on it.
    pub base_revision: Option<String>,
    pub submitted_at: Option<DateTime<Utc>>,
    /// What the client asked to change beyond the roster.
    pub changes: ReviewedChanges,
}

/// Which parts of a saved team an update request changes (SwiftUI `changesStaff`,
/// `changesCategory`, `changesEmblem`). Approval keeps what the team has at that moment for
/// anything the request leaves alone, including edits made while it was waiting. Older
/// requests carry none of these and changed none of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReviewedChanges {
    pub staff: bool,
    pub category: bool,
    pub emblem: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProposalFile {
    id: String,
    kind: ProposalKind,
    team: Team,
    #[serde(default)]
    base_revision: Option<String>,
    #[serde(default, with = "crate::teams::apple_date_serde")]
    submitted_at: Option<DateTime<Utc>>,
    #[serde(default)]
    changes_staff: Option<bool>,
    #[serde(default)]
    changes_category: Option<bool>,
    #[serde(default)]
    changes_emblem: Option<bool>,
}

/// A request or decision file couldn't be read (SwiftUI `team_storage_unavailable` /
/// `invalid_arguments`). The English text is never shown; the UI words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueError {
    StorageUnavailable,
    InvalidRequest,
    /// A different decision was already recorded (SwiftUI `teamAlreadyExists`).
    AlreadyDecided,
}

impl std::fmt::Display for QueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::StorageUnavailable => "team review storage unavailable",
            Self::InvalidRequest => "invalid team review request",
            Self::AlreadyDecided => "this request was already reviewed",
        })
    }
}

impl std::error::Error for QueueError {}

pub struct TeamReviewQueue {
    dir: PathBuf,
}

impl TeamReviewQueue {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// `~/Library/Application Support/Aagedal Photo Agent/Automation/TeamImports` (SwiftUI
    /// `defaultDirectory()`), under the data-directory override in tests and dev runs.
    pub fn default_dir() -> PathBuf {
        crate::app_paths::swift_app_support_dir().join("Automation").join("TeamImports")
    }

    pub fn shared() -> Self {
        Self::new(Self::default_dir())
    }

    fn updates_dir(&self) -> PathBuf {
        self.dir.join("updates")
    }

    /// `(uppercase UUID, path)` of each `<UUID>.json` in `dir`.
    fn request_files(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|_| QueueError::StorageUnavailable)? {
            let entry = entry.map_err(|_| QueueError::StorageUnavailable)?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if is_uuid(stem) {
                out.push((stem.to_ascii_uppercase(), path));
            }
        }
        Ok(out)
    }

    /// SwiftUI `pendingProposals()`: create requests and update proposals without a decision,
    /// oldest first. Like SwiftUI, one unreadable request fails the whole listing.
    pub fn pending_proposals(&self) -> Result<Vec<TeamReviewProposal>> {
        let mut proposals = Vec::new();
        for (id, path) in Self::request_files(&self.dir)? {
            if read_decision(&self.dir.join(format!("{id}.decision")))?.is_some() {
                continue;
            }
            if proposals.len() >= MAX_CREATE_PROPOSALS {
                return Err(QueueError::StorageUnavailable.into());
            }
            let mut team: Team = serde_json::from_slice(&read_limited(&path, MAX_FILE_BYTES)?)
                .map_err(|_| QueueError::StorageUnavailable)?;
            if !ids_match(&team.id, &id) || team.members.iter().any(|m| m.known_person_id.is_some()) {
                return Err(QueueError::InvalidRequest.into());
            }
            team.normalize_loaded();
            proposals.push(TeamReviewProposal {
                id: id.clone(),
                kind: ProposalKind::Create,
                submitted_at: team.created_at,
                team,
                base_revision: None,
                changes: ReviewedChanges::default(),
            });
        }
        let updates = self.updates_dir();
        for (id, path) in Self::request_files(&updates)? {
            if read_decision(&updates.join(format!("{id}.decision")))?.is_some() {
                continue;
            }
            if proposals.len() >= MAX_PROPOSALS {
                return Err(QueueError::StorageUnavailable.into());
            }
            let file: ProposalFile = serde_json::from_slice(&read_limited(&path, MAX_FILE_BYTES)?)
                .map_err(|_| QueueError::StorageUnavailable)?;
            if !ids_match(&file.id, &id)
                || file.kind != ProposalKind::Update
                || file.team.members.iter().any(|m| m.known_person_id.is_some())
            {
                return Err(QueueError::InvalidRequest.into());
            }
            let mut team = file.team;
            team.normalize_loaded();
            proposals.push(TeamReviewProposal {
                id,
                kind: ProposalKind::Update,
                team,
                base_revision: file.base_revision,
                submitted_at: file.submitted_at,
                changes: ReviewedChanges {
                    staff: file.changes_staff == Some(true),
                    category: file.changes_category == Some(true),
                    emblem: file.changes_emblem == Some(true),
                },
            });
        }
        proposals.sort_by_key(|p| p.submitted_at);
        Ok(proposals)
    }

    /// How many requests wait for review; 0 when the folder can't be read (SwiftUI
    /// `(try? pendingProposals().count) ?? 0`).
    pub fn pending_count(&self) -> usize {
        self.pending_proposals().map(|p| p.len()).unwrap_or(0)
    }

    fn decision_path(&self, proposal: &TeamReviewProposal) -> PathBuf {
        match proposal.kind {
            ProposalKind::Create => self.dir.join(format!("{}.decision", proposal.id)),
            ProposalKind::Update => self.updates_dir().join(format!("{}.decision", proposal.id)),
        }
    }

    /// `Some(true)` accepted, `Some(false)` rejected, `None` still pending.
    pub fn decision(&self, proposal: &TeamReviewProposal) -> Result<Option<bool>> {
        read_decision(&self.decision_path(proposal))
    }

    /// Records the decision (SwiftUI `finishProposal`). Repeating the same decision is fine; a
    /// different one fails with [`QueueError::AlreadyDecided`].
    pub fn finish(&self, proposal: &TeamReviewProposal, accepted: bool) -> Result<()> {
        let path = self.decision_path(proposal);
        if let Some(existing) = read_decision(&path)? {
            return if existing == accepted { Ok(()) } else { Err(QueueError::AlreadyDecided.into()) };
        }
        let text: &[u8] = if accepted { b"accepted" } else { b"rejected" };
        crate::swift_codable::write_atomic(&path, text).map_err(|_| QueueError::StorageUnavailable)?;
        Ok(())
    }
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| QueueError::StorageUnavailable)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(QueueError::StorageUnavailable.into());
    }
    let bytes = std::fs::read(path).map_err(|_| QueueError::StorageUnavailable)?;
    if bytes.len() as u64 > limit {
        return Err(QueueError::StorageUnavailable.into());
    }
    Ok(bytes)
}

fn read_decision(path: &Path) -> Result<Option<bool>> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(QueueError::StorageUnavailable.into()),
        Ok(_) => {}
    }
    match read_limited(path, 32)?.as_slice() {
        b"accepted" => Ok(Some(true)),
        b"rejected" => Ok(Some(false)),
        _ => Err(anyhow!(QueueError::StorageUnavailable)),
    }
}

/// SwiftUI `updateReviewedTeam`: the proposed team merged into the saved one, keeping its id,
/// creation date and face links, the sport and tagging key when the proposal has none, and the
/// staff, category and emblem saved now unless the proposal changes them.
pub fn merged_reviewed_update(existing: &Team, proposed: &Team, changes: ReviewedChanges) -> Team {
    let mut merged = existing.clone();
    merged.name = proposed.name.clone();
    merged.primary_color = proposed.primary_color;
    merged.secondary_color = proposed.secondary_color;
    merged.goalkeeper_color = proposed.goalkeeper_color;
    merged.sport = proposed.sport.or(existing.sport);
    if changes.category {
        // A proposal that changes the category without naming one clears it, as in SwiftUI.
        merged.category = proposed.category;
    }
    merged.tagging_key = proposed.effective_tagging_key().or_else(|| existing.effective_tagging_key());
    merged.members = preserving_face_links(&proposed.members, &existing.members);
    if changes.staff {
        merged.staff = proposed.staff.clone();
    }
    if changes.emblem {
        merged.emblem = proposed.emblem.clone();
    }
    merged.updated_at = Some(Utc::now());
    merged
}

/// SwiftUI's check before accepting a create request whose team id is already saved: a retry
/// after a committed write matches, anything else is "already exists".
pub fn same_reviewed_content(saved: &Team, team: &Team) -> bool {
    let staff = |t: &Team| -> Vec<(String, String)> {
        t.effective_staff()
            .iter()
            .map(|s| (s.trimmed_name().to_string(), s.display_role().to_string()))
            .collect()
    };
    let roster = |t: &Team| -> Vec<(String, String)> {
        t.members.iter().map(|m| (m.number.clone(), m.name.clone())).collect()
    };
    ids_match(&saved.id, &team.id)
        && saved.name == team.name
        && saved.sport == team.sport
        && saved.effective_tagging_key() == team.effective_tagging_key()
        && saved.primary_color == team.primary_color
        && saved.secondary_color == team.secondary_color
        && saved.goalkeeper_color == team.goalkeeper_color
        && roster(saved) == roster(team)
        && staff(saved) == staff(team)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_emblem::{EmblemLayout, TeamEmblem};
    use crate::teams::{KitColor, TeamMember, TeamStaffMember};

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa-team-review-{tag}-{}", crate::teams::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_create_and_update_requests_and_records_decisions() {
        let dir = tmp("queue");
        let queue = TeamReviewQueue::new(dir.clone());
        assert_eq!(queue.pending_count(), 0);

        // A create request as SwiftUI's helper writes it: a bare team file.
        let mut created = Team::new_blank("Norge");
        created.emblem = Some(TeamEmblem::new(EmblemLayout::BorderedNordicCross, vec![KitColor::from_hex(0xBA0C2F)]));
        created.members = vec![TeamMember::player("10", "Ada")];
        std::fs::write(dir.join(format!("{}.json", created.id)), crate::team_storage::encode_team(&created).unwrap())
            .unwrap();

        // An update proposal: Foundation's default JSONEncoder (reference-second dates).
        let proposal_id = crate::teams::new_uuid();
        let mut proposed = Team::new_blank("Sverige");
        proposed.created_at = None;
        let mut team_json = serde_json::to_value(&proposed).unwrap();
        team_json["createdAt"] = serde_json::json!(800000000.5);
        team_json["updatedAt"] = serde_json::json!(800000000.5);
        std::fs::create_dir_all(dir.join("updates")).unwrap();
        std::fs::write(
            dir.join("updates").join(format!("{proposal_id}.json")),
            serde_json::to_vec(&serde_json::json!({
                "id": proposal_id, "kind": "update", "team": team_json,
                "baseRevision": "sha256:abc", "submittedAt": 1.0, "changesStaff": true, "changesEmblem": true,
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();

        let pending = queue.pending_proposals().unwrap();
        assert_eq!(pending.len(), 2);
        // Oldest first: the update was submitted in 2001.
        assert_eq!(pending[0].kind, ProposalKind::Update);
        assert_eq!(pending[0].changes, ReviewedChanges { staff: true, category: false, emblem: true });
        assert_eq!(pending[0].base_revision.as_deref(), Some("sha256:abc"));
        assert_eq!(pending[1].kind, ProposalKind::Create);
        assert_eq!(pending[1].team.emblem, created.emblem);

        queue.finish(&pending[1], false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(format!("{}.decision", created.id))).unwrap(), "rejected");
        queue.finish(&pending[1], false).unwrap();
        assert!(queue.finish(&pending[1], true).is_err());
        queue.finish(&pending[0], true).unwrap();
        assert_eq!(queue.decision(&pending[0]).unwrap(), Some(true));
        assert_eq!(queue.pending_count(), 0);

        // A linked face in a request is refused, and the count falls back to 0.
        let mut linked = Team::new_blank("Linked");
        linked.members = vec![TeamMember { known_person_id: Some(crate::teams::new_uuid()), ..TeamMember::player("1", "A") }];
        std::fs::write(dir.join(format!("{}.json", linked.id)), crate::team_storage::encode_team(&linked).unwrap())
            .unwrap();
        assert!(queue.pending_proposals().is_err());
        assert_eq!(queue.pending_count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reviewed_update_keeps_links_staff_and_identity() {
        let mut existing = Team::new_blank("Brann");
        existing.tagging_key = Some("bra".into());
        existing.members = vec![TeamMember { known_person_id: Some("P1".into()), ..TeamMember::player("9", "Finne") }];
        existing.staff = vec![TeamStaffMember::new("Added Meanwhile", "Coach")];
        existing.emblem = Some(TeamEmblem::new(EmblemLayout::Solid, vec![KitColor::new(1.0, 0.0, 0.0)]));
        let mut proposed = existing.clone();
        proposed.id = existing.id.clone();
        proposed.name = "SK Brann".into();
        proposed.tagging_key = None;
        proposed.members = vec![TeamMember::player("9", "Bard Finne"), TeamMember::player("10", "New")];
        proposed.staff = vec![];
        proposed.emblem = None;

        existing.category = Some(crate::teams::TeamCategory::Women);
        proposed.category = None;
        let merged = merged_reviewed_update(&existing, &proposed, ReviewedChanges::default());
        assert_eq!(merged.name, "SK Brann");
        assert_eq!(merged.created_at, existing.created_at);
        assert_eq!(merged.tagging_key.as_deref(), Some("bra"));
        assert_eq!(merged.members[0].known_person_id.as_deref(), Some("P1"));
        assert_eq!(merged.staff.len(), 1, "staff added while waiting is kept");
        // SwiftUI 3.0.0 (f5e090df): a category or emblem set while the request waited is kept.
        assert_eq!(merged.emblem, existing.emblem);
        assert_eq!(merged.category, existing.category);
        let all = ReviewedChanges { staff: true, category: true, emblem: true };
        let merged = merged_reviewed_update(&existing, &proposed, all);
        assert!(merged.staff.is_empty());
        assert_eq!(merged.emblem, None, "a request that changes the emblem still applies it");
        assert_eq!(merged.category, None);
        assert!(same_reviewed_content(&existing, &existing.clone()));
        assert!(!same_reviewed_content(&existing, &proposed));
    }
}
