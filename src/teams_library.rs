//! Teams library list and editor rules (SwiftUI `TeamsLibraryView`, `TeamEditorView` and
//! `KnownPersonPickerPopover` in Views/Teams/TeamsLibraryView.swift @ 8fce56c6): the search and
//! sport filter, "Football · 3 players" rows, Person Names badges and the "not in Person Names"
//! count, and the Known Person suggestions on a player's face tile.

use crate::l10n::tr;
use crate::person_names_links::{PersonNamesLinkResolver, PersonNamesLinkStatus};
use crate::teams::{Team, TeamMember, TeamSport, TeamStore};

/// `@AppStorage("teamsListGroupBySport")`.
pub const GROUP_BY_SPORT_KEY: &str = "teamsListGroupBySport";

/// Teams matching the search (team name, case-insensitive) and the sport filter, in library
/// order (sorted by name).
pub fn filtered_teams<'a>(
    store: &'a TeamStore,
    search: &str,
    sport: Option<TeamSport>,
) -> Vec<&'a Team> {
    let query = search.trim().to_lowercase();
    store
        .teams
        .iter()
        .filter(|t| sport.is_none_or(|s| t.effective_sport() == s))
        .filter(|t| query.is_empty() || t.name.to_lowercase().contains(&query))
        .collect()
}

/// Sports that have at least one team, in `TeamSport` order (the filter menu's entries).
pub fn present_sports(store: &TeamStore) -> Vec<TeamSport> {
    TeamSport::ALL
        .iter()
        .copied()
        .filter(|s| store.teams.iter().any(|t| t.effective_sport() == *s))
        .collect()
}

/// Teams grouped by sport in `TeamSport` order, empty groups left out.
pub fn grouped_by_sport<'a>(teams: &[&'a Team]) -> Vec<(TeamSport, Vec<&'a Team>)> {
    TeamSport::ALL
        .iter()
        .filter_map(|sport| {
            let group: Vec<&Team> = teams
                .iter()
                .copied()
                .filter(|t| t.effective_sport() == *sport)
                .collect();
            (!group.is_empty()).then_some((*sport, group))
        })
        .collect()
}

/// "Football (3)" section header.
pub fn group_header(sport: TeamSport, count: usize) -> String {
    tr!("%@ (%lld)", tr(sport.display_name()), count)
}

/// "3 players" / "1 player".
pub fn player_count_text(count: usize) -> String {
    if count == 1 { tr!("1 player").to_string() } else { tr!("%lld players", count) }
}

/// Row subtitle: "Football · 3 players" in the flat list, "3 players" inside a sport group.
pub fn row_subtitle(team: &Team, shows_sport: bool) -> String {
    let count = player_count_text(team.members.len());
    if shows_sport {
        format!("{} · {count}", tr(team.effective_sport().display_name()))
    } else {
        count
    }
}

/// The label of the sport filter menu.
pub fn sport_filter_label(sport: Option<TeamSport>) -> &'static str {
    sport.map_or("All sports", TeamSport::display_name)
}

pub fn group_toggle_help(grouped: bool) -> &'static str {
    if grouped {
        "Grouped by sport — click for a flat list"
    } else {
        "Group teams by sport"
    }
}

// ---------------------------------------------------------------------------
// Person Names badges (TeamEditorView.personNamesBadge / rosterNamesMissingFromPersonNames)
// ---------------------------------------------------------------------------

/// The marker after a player or staff name that needs attention in Person Names. Linked names
/// get none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberBadge {
    NotFound,
    Ambiguous,
    /// Listed under this entry name, as one of its synonyms.
    ViaSynonym(String),
}

impl MemberBadge {
    /// Missing and ambiguous names open the team import with just that person ticked.
    pub fn opens_import(&self) -> bool {
        matches!(self, Self::NotFound | Self::Ambiguous)
    }

    pub fn tooltip(&self, member_name: &str, team_name: &str) -> String {
        let member = member_name.trim();
        match self {
            Self::NotFound => tr!("“%@” is not in Person Names. Click to add.", member),
            Self::Ambiguous if team_name.is_empty() => tr!(
                "More than one “%@” in Person Names, and none under this team. Click to add one under the team.",
                member
            ),
            Self::Ambiguous => tr!(
                "More than one “%@” in Person Names, and none under “%@”. Click to add one under the team.",
                member,
                team_name
            ),
            Self::ViaSynonym(entry) => tr!("Listed as “%@” in Person Names", entry),
        }
    }
}

/// `PersonNamesLinks.status(forTeamMember:teamName:)`: `None` for a blank name.
pub fn member_status(
    resolver: &PersonNamesLinkResolver,
    member_name: &str,
    team_name: &str,
) -> Option<PersonNamesLinkStatus> {
    if member_name.trim().is_empty() {
        return None;
    }
    Some(resolver.resolve_team_member(member_name, Some(team_name)))
}

/// The badge for a name, or `None` when it is linked, moved or blank.
pub fn member_badge(
    resolver: &PersonNamesLinkResolver,
    member_name: &str,
    team_name: &str,
) -> Option<MemberBadge> {
    match member_status(resolver, member_name, team_name)? {
        PersonNamesLinkStatus::NotFound => Some(MemberBadge::NotFound),
        PersonNamesLinkStatus::Ambiguous(_) => Some(MemberBadge::Ambiguous),
        PersonNamesLinkStatus::LinkedViaSynonym(entry) => Some(MemberBadge::ViaSynonym(entry.name)),
        PersonNamesLinkStatus::Linked(_) | PersonNamesLinkStatus::Moved(_) => None,
    }
}

/// Players (not staff) whose name isn't in Person Names at all.
pub fn missing_count(
    resolver: &PersonNamesLinkResolver,
    team_name: &str,
    players: &[TeamMember],
) -> usize {
    players
        .iter()
        .filter(|p| {
            matches!(
                member_status(resolver, &p.name, team_name),
                Some(PersonNamesLinkStatus::NotFound)
            )
        })
        .count()
}

/// "Roster (12)" or "Roster (12) · 3 not in Person Names".
pub fn roster_header(player_count: usize, missing: usize) -> String {
    if missing > 0 {
        tr!("Roster (%lld) · %lld not in Person Names", player_count, missing)
    } else {
        tr!("Roster (%lld)", player_count)
    }
}

/// "Add to Person Names…" needs a team name and at least one named player or staff member.
pub fn can_add_to_person_names(team: &Team) -> bool {
    if team.name.trim().is_empty() {
        return false;
    }
    let (roster, staff) = crate::teams_person_names::import_inputs(team);
    !crate::person_names_team_import::members(&roster, &staff).is_empty()
}

pub fn add_to_person_names_help(enabled: bool) -> &'static str {
    if enabled {
        "Add this team's players and staff to Person Names, under the team's category"
    } else {
        "Name the team and its players first"
    }
}

/// Role for a new "Add coach or staff" row: the first one is the head coach.
pub fn new_staff_role(existing_staff: usize) -> &'static str {
    if existing_staff == 0 {
        crate::teams::TeamStaffMember::HEAD_COACH_ROLE
    } else {
        crate::teams::TeamStaffMember::DEFAULT_ROLE
    }
}

// ---------------------------------------------------------------------------
// Known Person picker on a player's face tile (KnownPersonPickerPopover)
// ---------------------------------------------------------------------------

/// A Known Person as the picker lists it (sorted by name, case-insensitive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPersonOption {
    pub id: String,
    pub name: String,
}

/// "Suggested Match": up to three people whose name matches the player's, shown only while the
/// search is empty and the player name has at least two letters.
pub fn suggested_matches<'a>(
    player_name: &str,
    search: &str,
    people: &'a [KnownPersonOption],
) -> Vec<&'a KnownPersonOption> {
    if !search.trim().is_empty() {
        return Vec::new();
    }
    let wanted = player_name.trim().to_lowercase();
    if wanted.chars().count() < 2 {
        return Vec::new();
    }
    let tokens: Vec<&str> = wanted.split_whitespace().collect();
    people
        .iter()
        .filter(|p| {
            let candidate = p.name.to_lowercase();
            if candidate == wanted || candidate.contains(&wanted) || wanted.contains(&candidate) {
                return true;
            }
            tokens.len() > 1 && tokens.iter().all(|t| candidate.contains(t))
        })
        .take(3)
        .collect()
}

/// The rest of the list: everyone not suggested when the search is empty, else name matches.
pub fn filtered_people<'a>(
    player_name: &str,
    search: &str,
    people: &'a [KnownPersonOption],
) -> Vec<&'a KnownPersonOption> {
    let query = search.trim().to_lowercase();
    if query.is_empty() {
        let suggested: Vec<&str> = suggested_matches(player_name, search, people)
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        return people
            .iter()
            .filter(|p| !suggested.contains(&p.id.as_str()))
            .collect();
    }
    people
        .iter()
        .filter(|p| p.name.to_lowercase().contains(&query))
        .collect()
}

pub fn face_tile_help(linked_name: Option<&str>) -> String {
    match linked_name {
        Some(name) => tr!("Linked to %@ — click to change or unlink.", name),
        None => tr!("Click to link a known face to this player.").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swift_lists::parse_swift_structured_text;
    use crate::teams::TeamStaffMember;

    fn team(name: &str, sport: TeamSport, players: &[(&str, &str)]) -> Team {
        let mut t = Team::new_blank(name);
        t.sport = Some(sport);
        t.members = players
            .iter()
            .map(|(n, p)| TeamMember::player(*n, *p))
            .collect();
        t
    }

    fn store() -> TeamStore {
        let mut store = TeamStore::default();
        store.teams = vec![
            team("Brann", TeamSport::Football, &[("9", "Ola"), ("10", "Kari")]),
            team("Oslo Maraton", TeamSport::Athletics, &[("101", "Jakob")]),
            team("Viking", TeamSport::Football, &[]),
        ];
        store
    }

    #[test]
    fn search_and_sport_filter_narrow_the_list() {
        let store = store();
        let names = |teams: Vec<&Team>| teams.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        assert_eq!(filtered_teams(&store, "", None).len(), 3);
        assert_eq!(names(filtered_teams(&store, " bra ", None)), ["Brann"]);
        assert_eq!(
            names(filtered_teams(&store, "", Some(TeamSport::Football))),
            ["Brann", "Viking"]
        );
        assert!(filtered_teams(&store, "oslo", Some(TeamSport::Football)).is_empty());
        assert_eq!(
            present_sports(&store),
            [TeamSport::Football, TeamSport::Athletics]
        );
        assert_eq!(sport_filter_label(None), "All sports");
        assert_eq!(sport_filter_label(Some(TeamSport::Football)), "Football");
    }

    #[test]
    fn rows_and_groups_read_like_swiftui() {
        let store = store();
        assert_eq!(row_subtitle(&store.teams[0], true), "Football · 2 players");
        assert_eq!(row_subtitle(&store.teams[1], true), "Athletics · 1 player");
        assert_eq!(row_subtitle(&store.teams[2], false), "0 players");
        let all = filtered_teams(&store, "", None);
        let groups = grouped_by_sport(&all);
        assert_eq!(groups.len(), 2);
        assert_eq!(group_header(groups[0].0, groups[0].1.len()), "Football (2)");
        assert_eq!(groups[1].1[0].name, "Oslo Maraton");
    }

    const NAMES: &str = "[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tOla\n\t\t\t\t{Ola Nordmann}\n\t[Viking]\n\t\tKari\n\t[Lyn]\n\t\tKari\n\t\tPer\n\n";

    #[test]
    fn badges_and_the_missing_count_follow_the_link_status() {
        let resolver = PersonNamesLinkResolver::new(&parse_swift_structured_text(NAMES));
        assert_eq!(member_badge(&resolver, "Ola", "Brann"), None);
        assert_eq!(member_badge(&resolver, "  ", "Brann"), None);
        assert_eq!(
            member_badge(&resolver, "Ola Nordmann", "Brann"),
            Some(MemberBadge::ViaSynonym("Ola".into()))
        );
        assert_eq!(
            member_badge(&resolver, "Kari", "Brann"),
            Some(MemberBadge::Ambiguous)
        );
        // A category named like the team settles the tie.
        assert_eq!(member_badge(&resolver, "Kari", "Viking"), None);
        assert_eq!(
            member_badge(&resolver, "Nobody", "Brann"),
            Some(MemberBadge::NotFound)
        );
        assert!(MemberBadge::NotFound.opens_import());
        assert!(!MemberBadge::ViaSynonym("x".into()).opens_import());
        assert_eq!(
            MemberBadge::Ambiguous.tooltip(" Kari ", ""),
            "More than one “Kari” in Person Names, and none under this team. Click to add one under the team."
        );
        assert_eq!(
            MemberBadge::NotFound.tooltip("Nobody", "Brann"),
            "“Nobody” is not in Person Names. Click to add."
        );

        let brann = team(
            "Brann",
            TeamSport::Football,
            &[("9", "Ola"), ("10", "Nobody"), ("11", ""), ("12", "Kari"), ("13", "Else")],
        );
        // Only players missing outright count: ambiguous and blank names don't.
        let missing = missing_count(&resolver, &brann.name, &brann.members);
        assert_eq!(missing, 2);
        assert_eq!(roster_header(5, missing), "Roster (5) · 2 not in Person Names");
        assert_eq!(roster_header(5, 0), "Roster (5)");
    }

    #[test]
    fn adding_to_person_names_needs_a_team_name_and_a_named_member() {
        let mut t = team("", TeamSport::Football, &[("9", "Ola")]);
        assert!(!can_add_to_person_names(&t));
        t.name = "Brann".into();
        assert!(can_add_to_person_names(&t));
        t.members.clear();
        assert!(!can_add_to_person_names(&t));
        t.staff.push(TeamStaffMember::new("Kari Trener", ""));
        assert!(can_add_to_person_names(&t));
        assert_eq!(new_staff_role(0), "Head coach");
        assert_eq!(new_staff_role(1), "Coach");
    }

    #[test]
    fn face_picker_suggests_up_to_three_matches_and_lists_the_rest() {
        let people: Vec<KnownPersonOption> = [
            "Erling Haaland",
            "Haaland",
            "Martin Ødegaard",
            "Erling Braut Haaland",
            "Alf-Inge Haaland",
        ]
        .iter()
        .enumerate()
        .map(|(i, n)| KnownPersonOption {
            id: i.to_string(),
            name: n.to_string(),
        })
        .collect();
        let names = |v: Vec<&KnownPersonOption>| v.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!(
            names(suggested_matches("erling haaland", "", &people)),
            ["Erling Haaland", "Haaland", "Erling Braut Haaland"]
        );
        assert!(suggested_matches("E", "", &people).is_empty());
        assert!(suggested_matches("Erling Haaland", "mar", &people).is_empty());
        assert_eq!(
            names(filtered_people("Erling Haaland", "", &people)),
            ["Martin Ødegaard", "Alf-Inge Haaland"]
        );
        assert_eq!(
            names(filtered_people("Erling Haaland", "ØDE", &people)),
            ["Martin Ødegaard"]
        );
        assert_eq!(
            face_tile_help(Some("Kari")),
            "Linked to Kari — click to change or unlink."
        );
    }
}
