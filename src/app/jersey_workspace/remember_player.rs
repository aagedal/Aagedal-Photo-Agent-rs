//! "Remember Player for Future Matches", the Sports lens group action (SwiftUI
//! `FaceGroupCardView.menuRememberPlayer` → `FaceRecognitionViewModel.rosterLinkTarget(forGroup:)`
//! and `linkPlayerToKnownPeople`, `RosterStore.linkKnownPerson`).
//!
//! It confirms a named face group is a roster player:
//! 1. the group's faces are added to Known People under the player's roster name (the same
//!    enrollment as "Add to Known People");
//! 2. the new or existing person's id is stamped on the roster player in the Teams library
//!    (`RosterPlayer.knownPersonID`, SwiftUI's team record format);
//! 3. the group is named after the player and linked to that person;
//! 4. the open match's team snapshots take the updated team and are saved.
//!
//! Future matches use the link wherever SwiftUI does: Known People matching names the player's
//! groups and links them, a linked group gets its jersey number from the roster
//! (`jersey_faces::group_numbers`), a resolved number tags the Known Person's name
//! (`jersey_resolve::display_name`), and naming from the team sheet carries the link.

use super::super::face_workspace::{FaceMenuAction, FaceMenuEntry};
use super::JerseyMenuAction;
use crate::app::PhotoApp;
use crate::face_id::GroupId;
use crate::jersey_faces::names_match;
use crate::match_roster::{MatchRoster, TeamSide};
use gpui::Context;
use std::collections::BTreeMap;

/// Who a group would be linked to (`rosterLinkTarget`'s tuple).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RosterLinkTarget {
    pub number: u32,
    pub team_id: String,
    pub player_name: String,
}

/// What `rosterLinkTarget` reads from a group.
#[derive(Debug, Clone, Default)]
pub(crate) struct GroupFacts<'a> {
    pub name: Option<&'a str>,
    /// `group.knownPersonID ?? knownPersonMatchByGroup[group]` (a UUID string).
    pub known_person: Option<String>,
    pub manual_number: Option<u32>,
    /// Each face's OCR'd number, team side and confidence.
    pub face_numbers: Vec<(u32, Option<TeamSide>, f32)>,
}

fn same_id(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// `rosterLinkTarget(forGroup:)`: the roster player a group can be linked to, or `None` when
/// the group (or the player) is already linked or nothing resolves.
pub(crate) fn roster_link_target(group: &GroupFacts, roster: &MatchRoster) -> Option<RosterLinkTarget> {
    let teams = [
        (roster.home_team_snapshot.as_ref(), roster.home_team_id.as_ref()),
        (roster.away_team_snapshot.as_ref(), roster.away_team_id.as_ref()),
    ];
    // An existing bridge needs no repeat action.
    if let Some(person) = &group.known_person {
        let already = teams
            .iter()
            .filter_map(|(t, _)| *t)
            .flat_map(|t| t.members.iter())
            .any(|m| m.known_person_id.as_deref().is_some_and(|k| same_id(k, person)));
        if already {
            return None;
        }
    }
    // A named group links even when OCR missed the shirt: one unique name match on the sheets.
    if let Some(name) = group.name.map(str::trim).filter(|n| !n.is_empty()) {
        let candidates: Vec<_> = teams
            .iter()
            .filter_map(|(t, id)| t.map(|t| (t, *id)))
            .flat_map(|(t, id)| t.members.iter().filter(|m| names_match(&m.name, name)).map(move |m| (m, id)))
            .collect();
        if let [(player, Some(team_id))] = candidates.as_slice()
            && player.known_person_id.is_none()
            && let Some(number) = player.number_value()
        {
            return Some(RosterLinkTarget { number, team_id: (*team_id).clone(), player_name: player.name.clone() });
        }
    }
    // Otherwise vote over the faces' numbers (a hand-assigned number always wins).
    let mut votes: BTreeMap<String, (u64, f64, u32, Option<TeamSide>)> = BTreeMap::new();
    if let Some(manual) = group.manual_number {
        votes.insert("manual".into(), (u64::MAX, f64::MAX, manual, None));
    }
    for &(number, side, confidence) in &group.face_numbers {
        let key = format!("{number}-{}", side.map_or("?", TeamSide::raw_value));
        let vote = votes.entry(key).or_insert((0, 0.0, number, side));
        vote.0 += 1;
        vote.1 += f64::from(confidence);
    }
    let best = votes
        .values()
        .max_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap_or(std::cmp::Ordering::Equal))?;
    let crate::jersey_resolve::Resolution::Resolved(player, side) = crate::jersey_resolve::resolve(best.2, best.3, roster)
    else {
        return None;
    };
    let team_id = match side {
        TeamSide::Home => roster.home_team_id.clone(),
        TeamSide::Away => roster.away_team_id.clone(),
    };
    if player.known_person_id.is_some() {
        return None;
    }
    Some(RosterLinkTarget { number: best.2, team_id: team_id?, player_name: player.name.clone() })
}

impl PhotoApp {
    fn roster_link_facts(&self, group: GroupId) -> Option<GroupFacts<'_>> {
        let cluster = self.face_db.cluster(group)?;
        let mut facts = GroupFacts {
            name: cluster.name.as_deref(),
            known_person: cluster.known_person_id.map(|p| p.to_string()),
            manual_number: cluster
                .extra
                .get("manualNumber")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok()),
            face_numbers: Vec::new(),
        };
        if let Some(session) = self.jersey_review_session() {
            let id = group.to_string();
            if let Some(g) = session.data.groups.iter().find(|g| same_id(&g.id, &id)) {
                facts.manual_number = facts.manual_number.or(g.manual_number);
                for face_id in &g.face_ids {
                    if let Some(face) = session.data.faces.iter().find(|f| same_id(&f.id, face_id))
                        && let Some(n) = face.jersey.jersey_number
                    {
                        facts.face_numbers.push((n, face.jersey.team_side, face.jersey.number_confidence.unwrap_or(0.0)));
                    }
                }
            }
        }
        Some(facts)
    }

    pub(crate) fn roster_link_target_for_group(&self, group: GroupId) -> Option<RosterLinkTarget> {
        let roster = self.sports.match_roster.as_ref()?;
        roster_link_target(&self.roster_link_facts(group)?, roster)
    }

    /// The group menu entry, shown in the Sports lens for a named group that resolves to an
    /// unlinked roster player.
    pub(crate) fn remember_player_entry(&self, group: GroupId) -> Option<FaceMenuEntry> {
        let named = self.face_db.cluster(group).is_some_and(|c| c.name.is_some());
        (self.sports_lens_active() && named && self.roster_link_target_for_group(group).is_some()).then(|| {
            FaceMenuEntry::item(
                tr!("Remember Player for Future Matches"),
                FaceMenuAction::Jersey(JerseyMenuAction::RememberPlayer(group)),
            )
        })
    }

    /// `linkPlayerToKnownPeople(groupID:playerNumber:teamID:)`.
    pub(crate) fn remember_player(&mut self, group: GroupId, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.roster_link_target_for_group(group) else { return false };
        let Some(mut team) = self.team_store.team(&target.team_id).cloned() else { return false };
        let Some(index) = team.members.iter().position(|m| m.number_value() == Some(target.number)) else {
            return false;
        };
        let name = team.members[index].name.trim().to_string();
        if let Some(reason) = self.known_people.read_only_reason() {
            self.status_message = tr!("Failed to link player to Known People: %@", reason);
            cx.notify();
            return false;
        }
        let Some((person, _, _)) = self.enroll_group_in_known_people(group, &name) else {
            self.status_message =
                tr!("Failed to link player to Known People: no usable faces for '%@' (scan with AuraFace first)", name);
            cx.notify();
            return false;
        };
        if !self.save_known_people_logged() {
            cx.notify();
            return false;
        }
        // `RosterStore.linkKnownPerson`: stamp the person on the library's roster player.
        team.members[index].known_person_id = Some(person.to_string());
        self.team_store.upsert_team(team);
        crate::teams::save_team_store(&self.team_store);

        if self.face_db.name_group(group, &name, Some(person)) {
            self.save_face_db_logged();
        }
        // The open match's snapshot of that team takes the link too.
        if let Some(mut roster) = self.sports.match_roster.clone()
            && let Some(updated) = self.team_store.team(&target.team_id).cloned()
        {
            let mut changed = false;
            if roster.home_team_id.as_deref() == Some(target.team_id.as_str()) {
                roster.home_team_snapshot = Some(updated.clone());
                changed = true;
            }
            if roster.away_team_id.as_deref() == Some(target.team_id.as_str()) {
                roster.away_team_snapshot = Some(updated);
                changed = true;
            }
            if changed {
                self.save_folder_match_roster(roster);
            }
        }
        self.sync_jersey_session_with_face_db();
        self.status_message = tr!("Remembered %@ (#%lld) for future matches", name, target.number);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::{Team, TeamMember};

    fn team(id: &str, players: &[(&str, &str)]) -> Team {
        let mut t = Team { id: id.into(), name: id.into(), ..Default::default() };
        t.members = players.iter().map(|(n, name)| TeamMember::player(*n, *name)).collect();
        t
    }

    fn roster(home: Team, away: Team) -> MatchRoster {
        let mut r = MatchRoster::new(std::path::Path::new("/tmp/match"));
        r.home_team_id = Some(home.id.clone());
        r.away_team_id = Some(away.id.clone());
        r.home_team_snapshot = Some(home);
        r.away_team_snapshot = Some(away);
        r
    }

    fn facts(name: Option<&str>) -> GroupFacts<'_> {
        GroupFacts { name, ..Default::default() }
    }

    #[test]
    fn a_unique_name_on_the_sheets_links_without_numbers() {
        let r = roster(team("HOME", &[("9", "Kari Nordmann"), ("10", "Ola")]), team("AWAY", &[("9", "Per")]));
        let t = roster_link_target(&facts(Some(" kari nordmann ")), &r).unwrap();
        assert_eq!(t, RosterLinkTarget { number: 9, team_id: "HOME".into(), player_name: "Kari Nordmann".into() });
    }

    #[test]
    fn falls_back_to_the_majority_number_and_side() {
        let r = roster(team("HOME", &[("7", "Home Seven")]), team("AWAY", &[("7", "Away Seven"), ("8", "Away Eight")]));
        let mut f = facts(Some("Somebody"));
        f.face_numbers = vec![
            (7, Some(TeamSide::Away), 0.9),
            (7, Some(TeamSide::Away), 0.8),
            (8, Some(TeamSide::Away), 0.99),
        ];
        let t = roster_link_target(&f, &r).unwrap();
        assert_eq!((t.number, t.team_id.as_str(), t.player_name.as_str()), (7, "AWAY", "Away Seven"));
        // An unknown side with the number on both teams is ambiguous.
        f.face_numbers = vec![(7, None, 0.9)];
        assert!(roster_link_target(&f, &r).is_none());
        // A hand-assigned number wins over every vote.
        f.manual_number = Some(8);
        assert_eq!(roster_link_target(&f, &r).unwrap().player_name, "Away Eight");
    }

    #[test]
    fn linked_groups_and_players_offer_nothing() {
        let mut home = team("HOME", &[("9", "Kari")]);
        home.members[0].known_person_id = Some("0C8B3C64-2D5A-4C59-9E5E-1C6B5E2B1A11".into());
        let r = roster(home, team("AWAY", &[]));
        // The player is already linked to someone.
        assert!(roster_link_target(&facts(Some("Kari")), &r).is_none());
        let mut f = facts(Some("Unknown"));
        f.face_numbers = vec![(9, Some(TeamSide::Home), 1.0)];
        assert!(roster_link_target(&f, &r).is_none());
        // The group's person is already on a sheet (case-insensitive UUIDs).
        let r2 = roster(team("HOME", &[("9", "Kari")]), team("AWAY", &[("4", "Linked")]));
        let mut r2 = r2;
        r2.away_team_snapshot.as_mut().unwrap().members[0].known_person_id = Some("0c8b3c64-2d5a-4c59-9e5e-1c6b5e2b1a11".into());
        let mut g = facts(Some("Kari"));
        g.known_person = Some("0C8B3C64-2D5A-4C59-9E5E-1C6B5E2B1A11".into());
        assert!(roster_link_target(&g, &r2).is_none());
    }

    #[test]
    fn a_name_on_both_sheets_is_not_unique() {
        let r = roster(team("HOME", &[("9", "Alex")]), team("AWAY", &[("3", "Alex")]));
        assert!(roster_link_target(&facts(Some("Alex")), &r).is_none());
    }
}
