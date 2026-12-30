//! Per-folder match setup, stored exactly like SwiftUI's `MatchRoster`
//! (`Models/MatchRoster.swift`, `Services/MatchRosterService.swift`) in
//! `<folder>/.face_data/match_roster.json`.
//!
//! The home/away teams are kept by id (to re-link to the live library) and as embedded
//! snapshots, so a folder keeps resolving names even if the library team is later edited or
//! deleted. The file lives beside the face data but is separate from it, so a face-data reset
//! keeps the match setup (SwiftUI 7ad7f073).
//!
//! The legacy Rust `<folder>/.photo_metadata/match_setup.json` is read once as a migration
//! source when no `match_roster.json` exists.

// Tagging helpers (TaggedPlayer, TeamSheet, mention tags) are for tagging from teams (S17).
#![allow(dead_code)]

use crate::teams::{
    Team, TeamMember, TeamSport, TeamStaffMember, TeamStore, apple_date_serde, ids_match,
};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const FACE_DATA_DIR_NAME: &str = ".face_data";
pub const FILE_NAME: &str = "match_roster.json";
const LEGACY_DIR_NAME: &str = ".photo_metadata";
const LEGACY_FILE_NAME: &str = "match_setup.json";

/// Which side of a match a detection belongs to (SwiftUI `TeamSide`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TeamSide {
    Home,
    Away,
}

impl TeamSide {
    pub const ALL: [TeamSide; 2] = [TeamSide::Home, TeamSide::Away];

    pub fn raw_value(self) -> &'static str {
        match self {
            TeamSide::Home => "home",
            TeamSide::Away => "away",
        }
    }

    pub fn opposite(self) -> TeamSide {
        match self {
            TeamSide::Home => TeamSide::Away,
            TeamSide::Away => TeamSide::Home,
        }
    }
}

/// How a folder's numbers map to people (SwiftUI `MatchMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MatchMode {
    /// Two teams that may share a number, told apart by kit colour.
    #[default]
    Team,
    /// One startlist where a bib maps straight to an athlete; no colour clustering.
    Event,
}

/// A roster player with the `@` mention tags SwiftUI derives for it.
#[derive(Debug, Clone, PartialEq)]
pub struct TaggedPlayer {
    pub player: TeamMember,
    pub side: TeamSide,
    pub team_name: String,
    pub primary_tag: String,
    pub all_codes: Vec<String>,
}

/// A coach or staff member with SwiftUI's `<prefix>t<n>` mention tags.
#[derive(Debug, Clone, PartialEq)]
pub struct TaggedStaff {
    pub member: TeamStaffMember,
    pub side: TeamSide,
    pub team_name: String,
    pub primary_tag: Option<String>,
    pub all_codes: Vec<String>,
}

/// SwiftUI `MatchRoster`, serialized with its exact keys. Unknown keys are preserved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchRoster {
    /// Foundation file URL of the folder (`file:///…/`), see [`crate::swift_url`].
    #[serde(rename = "folderURL", default)]
    pub folder_url: String,
    #[serde(rename = "homeTeamID", default, skip_serializing_if = "Option::is_none")]
    pub home_team_id: Option<String>,
    #[serde(rename = "awayTeamID", default, skip_serializing_if = "Option::is_none")]
    pub away_team_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_team_snapshot: Option<Team>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away_team_snapshot: Option<Team>,
    /// `None` on rosters written before event mode existed; means [`MatchMode::Team`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<MatchMode>,
    /// Whether `cluster_flipped` is the photographer's decision for the current teams.
    #[serde(default)]
    pub cluster_mapping_confirmed: bool,
    /// The confirmed flip choice (swaps which colour cluster maps to home vs away).
    #[serde(default)]
    pub cluster_flipped: bool,
    #[serde(default, with = "apple_date_serde")]
    pub last_updated: Option<DateTime<Utc>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl MatchRoster {
    /// An empty setup for `folder` (SwiftUI `MatchRoster(folderURL:)`).
    pub fn new(folder: &Path) -> Self {
        Self {
            folder_url: crate::swift_url::file_url_string(folder, true),
            home_team_id: None,
            away_team_id: None,
            home_team_snapshot: None,
            away_team_snapshot: None,
            mode: None,
            cluster_mapping_confirmed: false,
            cluster_flipped: false,
            last_updated: Some(Utc::now()),
            extra: Map::new(),
        }
    }

    /// Whether the photographer swapped which shirt colour belongs to which team.
    pub fn swaps_shirt_colors(&self) -> bool {
        self.cluster_mapping_confirmed && self.cluster_flipped
    }

    pub fn effective_mode(&self) -> MatchMode {
        self.mode.unwrap_or_default()
    }

    pub fn team(&self, side: TeamSide) -> Option<&Team> {
        match side {
            TeamSide::Home => self.home_team_snapshot.as_ref(),
            TeamSide::Away => self.away_team_snapshot.as_ref(),
        }
    }

    /// In event mode the single startlist sits in the home slot.
    pub fn event_startlist(&self) -> Option<&Team> {
        self.home_team_snapshot.as_ref()
    }

    /// At least one team or startlist is set, enough to start resolving names.
    pub fn is_ready(&self) -> bool {
        self.home_team_snapshot.is_some() || self.away_team_snapshot.is_some()
    }

    /// Both sides set: the case where kit-colour clustering means something.
    pub fn has_both_teams(&self) -> bool {
        self.home_team_snapshot.is_some() && self.away_team_snapshot.is_some()
    }

    /// The sides that hold teams in this mode (event mode only uses home).
    pub fn sides(&self) -> &'static [TeamSide] {
        match self.effective_mode() {
            MatchMode::Event => &[TeamSide::Home],
            MatchMode::Team => &TeamSide::ALL,
        }
    }

    fn fallback_prefix(&self, side: TeamSide) -> &'static str {
        match (self.effective_mode(), side) {
            (MatchMode::Event, _) => "b",
            (MatchMode::Team, TeamSide::Home) => "h",
            (MatchMode::Team, TeamSide::Away) => "a",
        }
    }

    /// Preferred display tag and every `@` code for a number on a side: the team's custom
    /// tagging key (`<key><n>`) first when set, always followed by `h<n>`/`a<n>`/`b<n>`.
    pub fn mention_tags(&self, number: u32, side: TeamSide) -> (String, Vec<String>) {
        let fallback = format!("{}{number}", self.fallback_prefix(side));
        if let Some(key) = self.team(side).and_then(Team::effective_tagging_key) {
            let custom = format!("{key}{number}");
            return (custom.clone(), vec![custom, fallback]);
        }
        (fallback.clone(), vec![fallback])
    }

    /// Roster players, home then away, sorted by (number, name), with mention tags.
    pub fn tagged_players(&self) -> Vec<TaggedPlayer> {
        let mut out = Vec::new();
        for &side in self.sides() {
            let Some(team) = self.team(side) else { continue };
            let team_name = team.name.trim().to_string();
            let mut players: Vec<&TeamMember> =
                team.members.iter().filter(|m| m.number_value().is_some()).collect();
            players.sort_by(|a, b| {
                (a.number_value(), &a.name).cmp(&(b.number_value(), &b.name))
            });
            for p in players {
                let n = p.number_value().unwrap_or(0);
                let (primary_tag, all_codes) = self.mention_tags(n, side);
                out.push(TaggedPlayer {
                    player: p.clone(),
                    side,
                    team_name: team_name.clone(),
                    primary_tag,
                    all_codes,
                });
            }
        }
        out
    }

    /// Coaches and staff, home then away, tagged `<prefix>t<position>` (`ht1`, `vgt1`); a code
    /// that would shadow a player's tag is dropped.
    pub fn tagged_staff(&self) -> Vec<TaggedStaff> {
        let mut used: HashSet<String> =
            self.tagged_players().into_iter().flat_map(|p| p.all_codes).collect();
        let mut out = Vec::new();
        for &side in self.sides() {
            let Some(team) = self.team(side) else { continue };
            let team_name = team.name.trim().to_string();
            let prefixes: Vec<String> = team
                .effective_tagging_key()
                .into_iter()
                .chain(std::iter::once(self.fallback_prefix(side).to_string()))
                .collect();
            for (i, member) in team.effective_staff().into_iter().enumerate() {
                let codes: Vec<String> = prefixes
                    .iter()
                    .map(|p| format!("{p}t{}", i + 1))
                    .filter(|c| used.insert(c.clone()))
                    .collect();
                out.push(TaggedStaff {
                    member: member.clone(),
                    side,
                    team_name: team_name.clone(),
                    primary_tag: codes.first().cloned(),
                    all_codes: codes,
                });
            }
        }
        out
    }

    /// Resolve a typed `@` code (`h7`, `vg7`, `ht1`, `b12`) to a player or staff name.
    pub fn lookup_code(&self, code: &str) -> Option<String> {
        let code = code.trim().trim_start_matches('@').to_lowercase();
        if code.is_empty() {
            return None;
        }
        if let Some(p) = self.tagged_players().into_iter().find(|p| p.all_codes.contains(&code)) {
            return Some(p.player.name.trim().to_string());
        }
        self.tagged_staff()
            .into_iter()
            .find(|s| s.all_codes.contains(&code))
            .map(|s| s.member.trimmed_name().to_string())
    }

    /// The configured teams (home, then away in team mode).
    pub fn teams(&self) -> Vec<&Team> {
        self.sides().iter().filter_map(|&s| self.team(s)).collect()
    }

    /// Set a side from the live library team (or clear it), keeping id and snapshot in step.
    /// A changed team invalidates the confirmed colour mapping.
    pub fn set_team(&mut self, side: TeamSide, team: Option<&Team>) {
        let (id_slot, snap_slot) = match side {
            TeamSide::Home => (&mut self.home_team_id, &mut self.home_team_snapshot),
            TeamSide::Away => (&mut self.away_team_id, &mut self.away_team_snapshot),
        };
        let changed = id_slot.as_deref() != team.map(|t| t.id.as_str());
        *id_slot = team.map(|t| t.id.clone());
        *snap_slot = team.cloned();
        if changed {
            self.cluster_mapping_confirmed = false;
            self.cluster_flipped = false;
        }
    }

    /// Refresh snapshots from the live library (teams edited since the setup was saved).
    /// Returns true when a snapshot changed. Deleted library teams keep their snapshot.
    pub fn refresh_snapshots(&mut self, store: &TeamStore) -> bool {
        let mut changed = false;
        for side in TeamSide::ALL {
            let id = match side {
                TeamSide::Home => self.home_team_id.clone(),
                TeamSide::Away => self.away_team_id.clone(),
            };
            let Some(id) = id else { continue };
            let Some(live) = store.team(&id) else { continue };
            let slot = match side {
                TeamSide::Home => &mut self.home_team_snapshot,
                TeamSide::Away => &mut self.away_team_snapshot,
            };
            if slot.as_ref() != Some(live) {
                *slot = Some(live.clone());
                changed = true;
            }
        }
        changed
    }

    /// The snapshots as a throwaway [`TeamStore`] (ids in `team_ids` order), for code that
    /// resolves names through a store.
    pub fn snapshot_store(&self) -> (TeamStore, Vec<String>) {
        let teams: Vec<Team> = self.teams().into_iter().cloned().collect();
        let ids = teams.iter().map(|t| t.id.clone()).collect();
        (TeamStore { teams, ..Default::default() }, ids)
    }

    /// A setup seeded from a mission's attached teams (Planning / Ingest), like SwiftUI's
    /// `MatchConfiguration.makeMatchRoster(for:)`: the first team is home, the second away; a
    /// single athletics or cycling startlist becomes an event.
    pub fn seeded(folder: &Path, store: &TeamStore, team_ids: &[String]) -> Option<Self> {
        let teams: Vec<&Team> = team_ids.iter().filter_map(|id| store.team(id)).collect();
        let home = *teams.first()?;
        let mut roster = MatchRoster::new(folder);
        let event = teams.len() == 1
            && matches!(home.effective_sport(), TeamSport::Athletics | TeamSport::Cycling);
        roster.mode = Some(if event { MatchMode::Event } else { MatchMode::Team });
        roster.set_team(TeamSide::Home, Some(home));
        if !event && let Some(away) = teams.get(1) {
            roster.set_team(TeamSide::Away, Some(away));
        }
        Some(roster)
    }
}

/// SwiftUI `TeamSheet`: the match's names laid out for picking, one column per side.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamSheet {
    pub columns: Vec<TeamSheetColumn>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TeamSheetColumn {
    pub side: TeamSide,
    pub team_name: String,
    pub entries: Vec<TeamSheetEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TeamSheetEntry {
    pub id: String,
    pub name: String,
    /// Set for players.
    pub number: Option<u32>,
    /// Set for staff.
    pub role: Option<String>,
}

impl TeamSheet {
    pub fn new(roster: &MatchRoster) -> Self {
        let players = roster.tagged_players();
        let staff = roster.tagged_staff();
        let is_event = roster.effective_mode() == MatchMode::Event;
        let columns = roster
            .sides()
            .iter()
            .filter_map(|&side| {
                let team = roster.team(side)?;
                let name = team.name.trim();
                let fallback = if is_event {
                    "Startlist"
                } else if side == TeamSide::Home {
                    "Home"
                } else {
                    "Away"
                };
                let mut entries: Vec<TeamSheetEntry> = players
                    .iter()
                    .filter(|p| p.side == side)
                    .map(|p| TeamSheetEntry {
                        id: format!("{}-{}", side.raw_value(), p.player.id),
                        name: p.player.name.clone(),
                        number: p.player.number_value(),
                        role: None,
                    })
                    .collect();
                entries.extend(staff.iter().filter(|s| s.side == side).map(|s| TeamSheetEntry {
                    id: format!("{}-{}", side.raw_value(), s.member.id),
                    name: s.member.trimmed_name().to_string(),
                    number: None,
                    role: Some(s.member.display_role().to_string()),
                }));
                Some(TeamSheetColumn {
                    side,
                    team_name: if name.is_empty() { fallback.to_string() } else { name.to_string() },
                    entries,
                })
            })
            .collect();
        Self { columns }
    }

    /// Entries matching typed text: a number matches exactly that number, other text matches
    /// part of a name or role (case- and diacritic-insensitive). Empty text matches nothing.
    pub fn matches(&self, text: &str) -> Vec<&TeamSheetEntry> {
        let query = text.trim_matches(|c: char| c == '#' || c.is_whitespace());
        if query.is_empty() {
            return Vec::new();
        }
        let entries = self.columns.iter().flat_map(|c| c.entries.iter());
        if let Ok(n) = query.parse::<u32>() {
            return entries.filter(|e| e.number == Some(n)).collect();
        }
        let q = fold(query);
        entries
            .filter(|e| fold(&e.name).contains(&q) || e.role.as_deref().is_some_and(|r| fold(r).contains(&q)))
            .collect()
    }
}

/// Lowercase and strip combining marks after NFD (diacritic-insensitive matching).
fn fold(s: &str) -> String {
    crate::swift_url::normalize(s, crate::swift_url::Form::Nfd)
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Which library teams can be offered for one side of a match (SwiftUI `MatchTeamFilter`).
pub mod match_team_filter {
    use super::fold;
    use crate::teams::{Team, TeamSport, ids_match};

    /// Teams face each other only within one sport; `Other` (or unset) fits everything.
    pub fn are_compatible(a: &Team, b: &Team) -> bool {
        let (sa, sb) = (a.effective_sport(), b.effective_sport());
        sa == sb || sa == TeamSport::Other || sb == TeamSport::Other
    }

    /// Options for a slot: never the opponent itself, only compatible sports, optionally one
    /// sport. The current selection is always kept.
    pub fn options<'a>(
        teams: &'a [Team],
        sport: Option<TeamSport>,
        opponent: Option<&Team>,
        current_id: Option<&str>,
    ) -> Vec<&'a Team> {
        teams
            .iter()
            .filter(|t| {
                if current_id.is_some_and(|id| ids_match(&t.id, id)) {
                    return true;
                }
                if sport.is_some_and(|s| t.effective_sport() != s) {
                    return false;
                }
                match opponent {
                    None => true,
                    Some(o) => !ids_match(&t.id, &o.id) && are_compatible(t, o),
                }
            })
            .collect()
    }

    /// Teams whose name or sport contains every typed word (case/accent-insensitive); names
    /// starting with the text first.
    pub fn search<'a>(teams: &[&'a Team], query: &str) -> Vec<&'a Team> {
        let q = fold(query.trim());
        if q.is_empty() {
            return teams.to_vec();
        }
        let words: Vec<&str> = q.split_whitespace().collect();
        let matches: Vec<&'a Team> = teams
            .iter()
            .copied()
            .filter(|t| {
                let text = fold(&format!("{} {}", t.name, t.effective_sport().display_name()));
                words.iter().all(|w| text.contains(w))
            })
            .collect();
        let (mut first, rest): (Vec<&Team>, Vec<&Team>) =
            matches.into_iter().partition(|t| fold(&t.name).starts_with(&q));
        first.extend(rest);
        first
    }

    /// Sports worth offering as a filter: those with a team in the library, in enum order.
    pub fn sports(teams: &[Team]) -> Vec<TeamSport> {
        TeamSport::ALL
            .iter()
            .copied()
            .filter(|s| teams.iter().any(|t| t.effective_sport() == *s))
            .collect()
    }
}

// -----------------------------------------------------------------------------
// Persistence (MatchRosterService)
// -----------------------------------------------------------------------------

pub fn file_path(folder: &Path) -> PathBuf {
    folder.join(FACE_DATA_DIR_NAME).join(FILE_NAME)
}

/// Read `match_roster.json`; a missing or undecodable file is `None` (SwiftUI logs and
/// treats a decode failure as no setup).
pub fn load(folder: &Path) -> Option<MatchRoster> {
    let bytes = std::fs::read(file_path(folder)).ok()?;
    let mut roster: MatchRoster = serde_json::from_slice(&bytes).ok()?;
    for team in [&mut roster.home_team_snapshot, &mut roster.away_team_snapshot]
        .into_iter()
        .flatten()
    {
        team.normalize_loaded();
    }
    Some(roster)
}

/// SwiftUI `MatchRosterService.save`: stamp `lastUpdated`, point `folderURL` at `folder`,
/// write pretty sorted JSON atomically into `.face_data/` under the folder reservation.
pub fn save(folder: &Path, roster: &MatchRoster) -> Result<MatchRoster> {
    // Same folder reservation SwiftUI takes for the folder's other `.face_data` writes.
    let _reservation = crate::reservation_lock::acquire_folder_waiting(
        folder,
        std::time::Duration::from_secs(2),
    )?;
    let mut to_save = roster.clone();
    to_save.last_updated = Some(Utc::now());
    to_save.folder_url = crate::swift_url::file_url_string(folder, true);
    let bytes = crate::swift_json::encode_pretty_sorted(&to_save)?;
    crate::team_storage::atomic_write_file(&file_path(folder), &bytes)?;
    Ok(to_save)
}

/// The setup for a folder as SwiftUI resolves it: the folder's own `match_roster.json`, else
/// the parent shoot folder's when viewing a `RAW`/`JPEG` subfolder, else a one-time migration
/// of the legacy Rust `.photo_metadata/match_setup.json`.
/// Returns the roster and the folder that owns it.
pub fn load_for_folder(folder: &Path, store: &TeamStore) -> Option<(MatchRoster, PathBuf)> {
    if let Some(r) = load(folder) {
        return Some((r, folder.to_path_buf()));
    }
    let leaf = folder.file_name().and_then(|n| n.to_str()).unwrap_or("").to_uppercase();
    if (leaf == "RAW" || leaf == "JPEG")
        && let Some(parent) = folder.parent()
        && let Some(r) = load(parent)
    {
        return Some((r, parent.to_path_buf()));
    }
    let migrated = migrate_legacy(folder, store)?;
    Some((migrated, folder.to_path_buf()))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LegacyMatchSetup {
    mode: String,
    home_team_id: Option<String>,
    away_team_id: Option<String>,
    event_team_id: Option<String>,
}

/// Convert a legacy Rust `match_setup.json` (team ids into the old store) into a SwiftUI
/// `match_roster.json`, written once. Old slug ids resolve through [`ids_match`].
pub fn migrate_legacy(folder: &Path, store: &TeamStore) -> Option<MatchRoster> {
    let legacy = folder.join(LEGACY_DIR_NAME).join(LEGACY_FILE_NAME);
    let text = std::fs::read_to_string(&legacy).ok()?;
    let cfg: LegacyMatchSetup = serde_json::from_str(&text).ok()?;
    let find = |id: &Option<String>| -> Option<&Team> {
        let id = id.as_deref()?;
        store.teams.iter().find(|t| ids_match(&t.id, id))
    };
    let mut roster = MatchRoster::new(folder);
    if cfg.mode == "IndividualEvent" {
        let team = find(&cfg.event_team_id)?;
        roster.mode = Some(MatchMode::Event);
        roster.set_team(TeamSide::Home, Some(team));
    } else {
        let home = find(&cfg.home_team_id);
        let away = find(&cfg.away_team_id);
        if home.is_none() && away.is_none() {
            return None;
        }
        roster.mode = Some(MatchMode::Team);
        roster.set_team(TeamSide::Home, home);
        roster.set_team(TeamSide::Away, away);
    }
    match save(folder, &roster) {
        Ok(saved) => Some(saved),
        Err(_) => Some(roster),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::KitColor;

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("apa_match_roster_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn team(name: &str, key: Option<&str>, players: &[(u32, &str)], staff: &[&str]) -> Team {
        let mut t = Team::new_blank(name);
        t.sport = Some(TeamSport::Football);
        t.tagging_key = key.map(str::to_string);
        t.members = players.iter().map(|(n, p)| TeamMember::player(n.to_string(), *p)).collect();
        t.staff = staff.iter().map(|s| TeamStaffMember::new(*s, "Head coach")).collect();
        t
    }

    /// A `match_roster.json` exactly as SwiftUI writes it.
    const SWIFT_ROSTER: &str = r#"{
  "awayTeamID" : "2B3C4D5E-2222-4B6C-9D0E-000000000202",
  "awayTeamSnapshot" : {
    "createdAt" : 820273577.506598,
    "id" : "2B3C4D5E-2222-4B6C-9D0E-000000000202",
    "name" : "Spania (Kvinner)",
    "primaryColor" : {
      "b" : 0.10588234663009644,
      "g" : 0.08235294371843338,
      "r" : 0.6666666865348816
    },
    "roster" : [
      {
        "id" : "3AA27C61-C1E4-4063-81D3-C66A5B1BE560",
        "number" : 2,
        "playerName" : "Elba Álvarez Torrado"
      }
    ],
    "sport" : "handball",
    "updatedAt" : 820273577.506598
  },
  "clusterFlipped" : true,
  "clusterMappingConfirmed" : true,
  "folderURL" : "file:\/\/\/Users\/x\/Kristin_Ha%CC%8Andball\/",
  "homeTeamID" : "1A2B3C4D-1111-4A5B-8C9D-000000000101",
  "homeTeamSnapshot" : {
    "createdAt" : 820273577.506598,
    "id" : "1A2B3C4D-1111-4A5B-8C9D-000000000101",
    "name" : "Norge (Kvinner)",
    "primaryColor" : {
      "b" : 0,
      "g" : 0,
      "r" : 1
    },
    "roster" : [
      {
        "id" : "6B6C8F51-6A7C-4E21-9B7A-21E1D3C0D0A1",
        "number" : 25,
        "playerName" : "Henny Ella Reistad"
      }
    ],
    "sport" : "handball",
    "staff" : [
      {
        "id" : "B1C2D3E4-0000-4000-8000-000000000001",
        "name" : "Ole Gustav Gjekstad",
        "role" : "Head coach"
      }
    ],
    "taggingKey" : "nor",
    "updatedAt" : 820273577.506598
  },
  "lastUpdated" : 820351026.847739,
  "mode" : "team"
}"#;

    #[test]
    fn swift_match_roster_round_trips_byte_identically() {
        let roster: MatchRoster = serde_json::from_str(SWIFT_ROSTER).unwrap();
        assert!(roster.swaps_shirt_colors());
        assert_eq!(roster.effective_mode(), MatchMode::Team);
        assert!(roster.has_both_teams());
        assert_eq!(roster.team(TeamSide::Away).unwrap().name, "Spania (Kvinner)");
        let bytes = crate::swift_json::encode_pretty_sorted(&roster).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), SWIFT_ROSTER);
    }

    #[test]
    fn mention_tags_and_lookup_follow_swiftui() {
        let mut r = MatchRoster::new(Path::new("/tmp/x"));
        r.set_team(TeamSide::Home, Some(&team("Vålerenga", Some("vg"), &[(7, "Ola"), (1, "Keeper")], &["Kari"])));
        r.set_team(TeamSide::Away, Some(&team("Brann", None, &[(7, "Per")], &["Eirik", "Hans"])));
        assert_eq!(r.mention_tags(7, TeamSide::Home), ("vg7".into(), vec!["vg7".into(), "h7".into()]));
        assert_eq!(r.mention_tags(7, TeamSide::Away), ("a7".into(), vec!["a7".into()]));
        let players = r.tagged_players();
        assert_eq!(players.iter().map(|p| p.primary_tag.as_str()).collect::<Vec<_>>(), ["vg1", "vg7", "a7"]);
        let staff = r.tagged_staff();
        assert_eq!(staff[0].all_codes, ["vgt1", "ht1"]);
        assert_eq!(staff[2].primary_tag.as_deref(), Some("at2"));
        assert_eq!(r.lookup_code("@VG7").as_deref(), Some("Ola"));
        assert_eq!(r.lookup_code("h7").as_deref(), Some("Ola"));
        assert_eq!(r.lookup_code("a7").as_deref(), Some("Per"));
        assert_eq!(r.lookup_code("ht1").as_deref(), Some("Kari"));
        assert_eq!(r.lookup_code("at2").as_deref(), Some("Hans"));
        assert!(r.lookup_code("b7").is_none());

        r.mode = Some(MatchMode::Event);
        assert_eq!(r.mention_tags(7, TeamSide::Home).1, vec!["vg7".to_string(), "b7".to_string()]);
        assert_eq!(r.tagged_players().len(), 2, "event mode ignores the away slot");
        assert_eq!(r.lookup_code("b1").as_deref(), Some("Keeper"));
    }

    #[test]
    fn team_sheet_columns_and_matching() {
        let mut r = MatchRoster::new(Path::new("/tmp/x"));
        r.set_team(TeamSide::Home, Some(&team("", None, &[(9, "Erling Håland")], &["Ståle"])));
        r.set_team(TeamSide::Away, Some(&team("Spain", None, &[(9, "Pedri")], &[])));
        let sheet = TeamSheet::new(&r);
        assert_eq!(sheet.columns[0].team_name, "Home");
        assert_eq!(sheet.columns[0].entries.len(), 2);
        assert_eq!(sheet.columns[0].entries[1].role.as_deref(), Some("Head coach"));
        assert_eq!(sheet.matches("#9").len(), 2);
        assert_eq!(sheet.matches("haland")[0].name, "Erling Håland");
        assert_eq!(sheet.matches("coach").len(), 1);
        assert!(sheet.matches("  ").is_empty());
    }

    #[test]
    fn save_load_inherit_and_survive_face_data_reset() {
        let shoot = tmp("save");
        let raw = shoot.join("RAW");
        std::fs::create_dir_all(&raw).unwrap();
        let mut r = MatchRoster::new(&shoot);
        let mut home = team("Home FC", None, &[(10, "Ten")], &[]);
        home.primary_color = KitColor::new(1.0, 0.0, 0.0);
        r.set_team(TeamSide::Home, Some(&home));
        r.cluster_mapping_confirmed = true;
        let saved = save(&shoot, &r).unwrap();
        assert!(saved.last_updated.is_some());
        let text = std::fs::read_to_string(file_path(&shoot)).unwrap();
        assert!(text.contains("\"clusterMappingConfirmed\" : true"));
        assert!(text.contains("\"folderURL\" : \"file:\\/\\/\\/"));

        let store = TeamStore::default();
        let (inherited, owner) = load_for_folder(&raw, &store).unwrap();
        assert_eq!(owner, shoot);
        assert_eq!(inherited.home_team_snapshot.unwrap().name, "Home FC");

        // Resetting face data removes face_data.json only; the match setup stays.
        std::fs::write(shoot.join(FACE_DATA_DIR_NAME).join("face_data.json"), "{}").unwrap();
        std::fs::remove_file(shoot.join(FACE_DATA_DIR_NAME).join("face_data.json")).unwrap();
        assert!(load(&shoot).is_some());

        std::fs::write(file_path(&shoot), "{not json").unwrap();
        assert!(load(&shoot).is_none());
        let _ = std::fs::remove_dir_all(&shoot);
    }

    #[test]
    fn legacy_match_setup_migrates_once_and_mission_teams_seed() {
        let folder = tmp("legacy");
        let mut store = TeamStore::default();
        let home = store.create_team("Rosenborg".into(), "RBK".into(), "Football".into(), String::new());
        let away = store.create_team("Molde".into(), "MFK".into(), "Football".into(), String::new());
        std::fs::create_dir_all(folder.join(LEGACY_DIR_NAME)).unwrap();
        std::fs::write(
            folder.join(LEGACY_DIR_NAME).join(LEGACY_FILE_NAME),
            format!(r#"{{"mode":"TeamMatch","home_team_id":"{home}","away_team_id":"{away}"}}"#),
        )
        .unwrap();
        let (r, _) = load_for_folder(&folder, &store).unwrap();
        assert_eq!(r.home_team_id.as_deref(), Some(home.as_str()));
        assert_eq!(r.away_team_snapshot.as_ref().unwrap().name, "Molde");
        assert!(file_path(&folder).exists(), "migration writes match_roster.json");

        let seeded = MatchRoster::seeded(&folder, &store, &[away.clone(), home.clone()]).unwrap();
        assert_eq!(seeded.home_team_snapshot.unwrap().name, "Molde");
        assert_eq!(seeded.mode, Some(MatchMode::Team));
        let mut athletics = Team::new_blank("Startlist");
        athletics.sport = Some(TeamSport::Athletics);
        let id = store.upsert_team(athletics);
        let event = MatchRoster::seeded(&folder, &store, &[id]).unwrap();
        assert_eq!(event.mode, Some(MatchMode::Event));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn match_team_filter_follows_swiftui() {
        use match_team_filter::*;
        let mut a = team("Vålerenga", None, &[], &[]);
        a.sport = Some(TeamSport::Football);
        let mut b = team("Brann", None, &[], &[]);
        b.sport = Some(TeamSport::Football);
        let mut c = team("Vipers", None, &[], &[]);
        c.sport = Some(TeamSport::Handball);
        let mut d = team("Mixed", None, &[], &[]);
        d.sport = None;
        let teams = vec![a.clone(), b.clone(), c.clone(), d.clone()];
        let names = |v: Vec<&Team>| v.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(options(&teams, None, Some(&a), None)), ["Brann", "Mixed"]);
        assert_eq!(names(options(&teams, None, Some(&a), Some(&c.id))), ["Brann", "Vipers", "Mixed"]);
        assert_eq!(names(options(&teams, Some(TeamSport::Handball), None, None)), ["Vipers"]);
        let all: Vec<&Team> = teams.iter().collect();
        assert_eq!(names(search(&all, "vale")), ["Vålerenga"]);
        assert_eq!(names(search(&all, "football bra")), ["Brann"]);
        assert_eq!(names(search(&all, "")).len(), 4);
        assert_eq!(sports(&teams), [TeamSport::Football, TeamSport::Handball, TeamSport::Other]);
    }
}
