//! The folder priority list as numbered slots with `@` codes (SwiftUI
//! `FolderPrioritizedPeopleMerger.slots` and `FolderPrioritizedSlot`, `Models/PlannedMission.swift`).
//!
//! Order: Mission people first, then the folder's Match/Event Roster players (home before away,
//! by number), then coaches and staff. Staff come last so adding one never renumbers a player.
//! Each slot's codes are `["<slot number>"]` followed by its roster tags (`vg7`, `h7`, `ht1`).
//! A Mission person who is also on the roster keeps the Mission position and inherits the
//! player's roster codes.
//!
//! The face grid's 1–9 naming, the Person Shown priority strip, the `@` mention engine and the
//! Person Shown typeahead all read this one list, so their numbers always agree with SwiftUI.

use std::collections::{HashMap, HashSet};

use crate::inline_mentions::MentionSlot;
use crate::match_roster::MatchRoster;
use crate::planning::MissionPerson;

/// SwiftUI `FolderPrioritizedSlot.staffBadge`.
pub const STAFF_BADGE: &str = MentionSlot::STAFF_BADGE;
pub const MISSION_BADGE: &str = "Mission";
pub const ROSTER_BADGE: &str = "Roster";

/// One slot and the person behind it (SwiftUI `FolderPrioritizedSlot.person`).
#[derive(Debug, Clone, PartialEq)]
pub struct FolderSlot {
    pub slot: MentionSlot,
    pub person: MissionPerson,
}

/// SwiftUI `FolderPrioritizedPeopleMerger.normalizedKey`: trimmed, case- and
/// diacritic-insensitive (`å` → `a`, `é` → `e`; letters without a decomposition such as `ø`
/// stay as they are, like Foundation's `.diacriticInsensitive` folding).
pub fn normalized_key(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_ascii() {
        return trimmed.to_lowercase();
    }
    let decomposed = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd().normalize(trimmed);
    decomposed
        .chars()
        .filter(|c| !matches!(*c, '\u{0300}'..='\u{036f}'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// `"#7 Team"`, or `"#7"` without a team name.
fn roster_role(number: u32, team_name: &str) -> String {
    if team_name.is_empty() {
        format!("#{number}")
    } else {
        format!("#{number} {team_name}")
    }
}

fn non_empty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

/// SwiftUI `FolderPrioritizedPeopleMerger.slots(missionPeople:matchRoster:)`.
pub fn folder_prioritized_slots(
    mission_people: &[MissionPerson],
    roster: Option<&MatchRoster>,
) -> Vec<FolderSlot> {
    let players = roster.map(MatchRoster::tagged_players).unwrap_or_default();
    let staff = roster.map(MatchRoster::tagged_staff).unwrap_or_default();

    // Roster codes by person, for Mission people who are also on the roster (first wins).
    let mut roster_by_name: HashMap<String, (Option<String>, Vec<String>)> = HashMap::new();
    for entry in &players {
        let trimmed = entry.player.name.trim();
        if trimmed.is_empty() {
            continue;
        }
        roster_by_name
            .entry(normalized_key(trimmed))
            .or_insert_with(|| (Some(entry.primary_tag.clone()), entry.all_codes.clone()));
    }
    for entry in &staff {
        roster_by_name
            .entry(normalized_key(entry.member.trimmed_name()))
            .or_insert_with(|| (entry.primary_tag.clone(), entry.all_codes.clone()));
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<FolderSlot> = Vec::new();
    let mut append = |person: MissionPerson, badge: &str, roster_tag: Option<String>, extra: &[String]| {
        let slot_number = out.len() + 1;
        let mut codes = vec![slot_number.to_string()];
        for code in extra {
            if !codes.contains(code) {
                codes.push(code.clone());
            }
        }
        out.push(FolderSlot {
            slot: MentionSlot {
                slot_number,
                name: person.name.clone(),
                title: None,
                roster_tag,
                shortcut_codes: codes,
                source_badge: badge.to_string(),
            },
            person,
        });
    };

    for person in mission_people {
        let trimmed = person.name.trim();
        if trimmed.is_empty() || !seen.insert(normalized_key(trimmed)) {
            continue;
        }
        let (tag, codes) = roster_by_name
            .get(&normalized_key(trimmed))
            .cloned()
            .unwrap_or((None, Vec::new()));
        append(person.clone(), MISSION_BADGE, tag, &codes);
    }

    for entry in &players {
        let trimmed = entry.player.name.trim();
        if trimmed.is_empty() || !seen.insert(normalized_key(trimmed)) {
            continue;
        }
        let number = entry.player.number_value().unwrap_or(0);
        let mut person = MissionPerson::new(
            trimmed,
            Some(roster_role(number, &entry.team_name)),
            non_empty(&entry.team_name),
        );
        person.swift_known_person_id = entry.player.known_person_id.clone();
        append(person, ROSTER_BADGE, Some(entry.primary_tag.clone()), &entry.all_codes);
    }

    for entry in &staff {
        let name = entry.member.trimmed_name();
        if !seen.insert(normalized_key(name)) {
            continue;
        }
        let role = if entry.team_name.is_empty() {
            entry.member.display_role().to_string()
        } else {
            format!("{} {}", entry.member.display_role(), entry.team_name)
        };
        let person = MissionPerson::new(name, Some(role), non_empty(&entry.team_name));
        append(person, STAFF_BADGE, entry.primary_tag.clone(), &entry.all_codes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::match_roster::MatchMode;
    use crate::teams::{Team, TeamMember, TeamStaffMember};
    use std::path::Path;

    fn member(number: &str, name: &str) -> TeamMember {
        TeamMember {
            number: number.to_string(),
            name: name.to_string(),
            ..Default::default()
        }
    }

    fn team(name: &str, key: Option<&str>, players: &[(&str, &str)], staff: &[&str]) -> Team {
        let mut t = Team::new_blank(name);
        t.tagging_key = key.map(str::to_string);
        t.members = players.iter().map(|(n, p)| member(n, p)).collect();
        t.staff = staff.iter().map(|s| TeamStaffMember::new(*s, "")).collect();
        t
    }

    fn roster(home: Team, away: Option<Team>) -> MatchRoster {
        let mut r = MatchRoster::new(Path::new("/tmp/match"));
        r.home_team_snapshot = Some(home);
        r.away_team_snapshot = away;
        r
    }

    fn codes(slots: &[FolderSlot]) -> Vec<Vec<String>> {
        slots.iter().map(|s| s.slot.shortcut_codes.clone()).collect()
    }

    // SwiftUI InlineMentionServiceTests: slots resolve `@vg7`, `h10` and `3`.
    #[test]
    fn slot_codes_follow_swiftui() {
        let home = team("Vålerenga", Some("vg"), &[("10", "Per Olsen"), ("7", "Kari Hansen")], &[]);
        let away = team("Brann", None, &[("9", "Ola Nordmann")], &[]);
        let slots = folder_prioritized_slots(&[], Some(&roster(home, Some(away))));
        assert_eq!(
            codes(&slots),
            vec![
                vec!["1".to_string(), "vg7".into(), "h7".into()],
                vec!["2".to_string(), "vg10".into(), "h10".into()],
                vec!["3".to_string(), "a9".into()],
            ]
        );
        assert_eq!(slots[0].slot.slot_badge(), "1 · vg7");
        assert_eq!(slots[2].slot.slot_badge(), "3 · a9");
        assert!(slots[0].slot.matches_code_exactly("@vg7"));
        assert!(slots[1].slot.matches_code_exactly("h10"));
        assert!(slots[2].slot.matches_code_exactly("3"));
        assert_eq!(slots[0].person.role.as_deref(), Some("#7 Vålerenga"));
        assert_eq!(slots[0].person.category.as_deref(), Some("Vålerenga"));
        assert_eq!(slots[0].slot.source_badge, ROSTER_BADGE);
    }

    #[test]
    fn mission_people_come_first_and_inherit_roster_codes() {
        let home = team("Vålerenga", Some("vg"), &[("7", "Kari Hansen"), ("10", "Per Olsen")], &[]);
        let mission = vec![
            MissionPerson::new("Statsminister", None, None),
            MissionPerson::new("per olsen", Some("Kaptein".into()), None),
        ];
        let slots = folder_prioritized_slots(&mission, Some(&roster(home, None)));
        let names: Vec<&str> = slots.iter().map(|s| s.slot.name.as_str()).collect();
        assert_eq!(names, ["Statsminister", "per olsen", "Kari Hansen"]);
        assert_eq!(slots[1].slot.shortcut_codes, ["2", "vg10", "h10"]);
        assert_eq!(slots[1].slot.roster_tag.as_deref(), Some("vg10"));
        assert_eq!(slots[1].slot.source_badge, MISSION_BADGE);
        assert_eq!(slots[1].person.role.as_deref(), Some("Kaptein"));
        assert_eq!(slots[0].slot.shortcut_codes, ["1"]);
        assert_eq!(slots[0].slot.slot_badge(), "1");
        assert_eq!(slots[2].slot.shortcut_codes, ["3", "vg7", "h7"]);
    }

    #[test]
    fn staff_come_last_with_t_codes_and_stay_visible() {
        let players: Vec<(String, String)> = (1..=14).map(|n| (n.to_string(), format!("Player {n}"))).collect();
        let refs: Vec<(&str, &str)> = players.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let home = team("Lyn", Some("lyn"), &refs, &["Trener Te"]);
        let slots = folder_prioritized_slots(&[], Some(&roster(home, None)));
        let last = slots.last().unwrap();
        assert_eq!(last.slot.name, "Trener Te");
        assert_eq!(last.slot.slot_number, 15);
        assert_eq!(last.slot.shortcut_codes, ["15", "lynt1", "ht1"]);
        assert_eq!(last.slot.slot_badge(), "15 · lynt1");
        assert_eq!(last.slot.source_badge, STAFF_BADGE);
        assert_eq!(last.person.role.as_deref(), Some("Coach Lyn"));
        let visible = MentionSlot::visible(&slots.iter().map(|s| s.slot.clone()).collect::<Vec<_>>(), 12);
        assert_eq!(visible.len(), 13, "the first 12 players plus the staff row");
        assert_eq!(visible.last().unwrap().name, "Trener Te");
    }

    #[test]
    fn event_mode_uses_bib_codes_and_only_the_startlist() {
        let mut r = roster(team("Startliste", None, &[("101", "Løper En")], &[]), Some(team("X", None, &[("1", "Ignored")], &[])));
        r.mode = Some(MatchMode::Event);
        let slots = folder_prioritized_slots(&[], Some(&r));
        assert_eq!(codes(&slots), vec![vec!["1".to_string(), "b101".into()]]);
    }

    #[test]
    fn duplicates_fold_case_and_diacritics() {
        let mission = vec![
            MissionPerson::new("Åse Berg", None, None),
            MissionPerson::new("ase berg", None, None),
            MissionPerson::new("  ", None, None),
        ];
        let slots = folder_prioritized_slots(&mission, None);
        assert_eq!(slots.len(), 1);
        assert_eq!(normalized_key(" Émile Ødegård "), "emile ødegard");
    }

    // SwiftUI ApprovedListServiceTests `prioritizedSuggestions(prioritizedWithCodes:)` (P3-3).
    #[test]
    fn typeahead_pins_exact_then_prefix_code_matches() {
        use crate::planning::{PrioritizedMatchKind, prioritized_suggestions_with_codes};
        let home = team("Vålerenga", Some("vg"), &[("7", "Kari Hansen"), ("70", "Ola Vik"), ("10", "Per Olsen")], &[]);
        let slots = folder_prioritized_slots(&[], Some(&roster(home, None)));
        let entries: Vec<(String, Option<String>, Vec<String>)> = slots
            .iter()
            .map(|s| (s.person.name.clone(), Some(s.slot.slot_badge()), s.slot.shortcut_codes.clone()))
            .collect();
        let other = vec!["Vgard Aas".to_string()];
        let none = HashSet::new();
        let run = |q: &str| prioritized_suggestions_with_codes(q, &entries, &other, &none, &none, 16);

        let vg7 = run("@VG7");
        let names: Vec<&str> = vg7.iter().map(|s| s.canonical.as_str()).collect();
        assert_eq!(names, ["Kari Hansen", "Ola Vik"], "exact @vg7 first, then the vg70 prefix");
        assert_eq!(vg7[0].match_kind, PrioritizedMatchKind::Prioritized);
        assert_eq!(vg7[0].badge.as_deref(), Some("1 · vg7"));

        let slot = run("3");
        assert_eq!(slot[0].canonical, "Ola Vik");
        let h10 = run("h10");
        assert_eq!(h10[0].canonical, "Per Olsen");

        // Names still match by prefix; other candidates follow the pinned slots.
        let by_name = run("vg");
        let names: Vec<&str> = by_name.iter().map(|s| s.canonical.as_str()).collect();
        assert_eq!(names, ["Kari Hansen", "Per Olsen", "Ola Vik", "Vgard Aas"]);

        let empty = run("");
        assert_eq!(empty.len(), 3, "an empty query lists only the prioritized slots");
    }
}
