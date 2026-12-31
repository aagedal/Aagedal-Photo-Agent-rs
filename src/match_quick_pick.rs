//! Pure rules behind the expanded face view's match row (SwiftUI `MatchTeamQuickPick`,
//! Views/Teams/MatchTeamPickerRow.swift, PR #189). Every pick produces the same `MatchRoster`
//! as SwiftUI's `setMatchTeams` / `setEventStartlist`, which the Match Setup sheet also uses.

use crate::match_roster::{MatchMode, MatchRoster, match_team_filter};
use crate::teams::{KitColor, Team, TeamCategory, ids_match};

/// Which button of the match row a quick pick is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickPickSlot {
    Team1,
    Team2,
}

/// What a pick asks to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickPickChange {
    Teams { home: Option<String>, away: Option<String>, swaps_shirt_colors: bool },
    EventStartlist(Option<String>),
}

fn same_id(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => ids_match(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Team 2 shows when Team 1 plays a team sport (or a Team 2 is already set). Individual events
/// (athletics, cycling) have one start list and no opponent.
pub fn shows_second_team(roster: Option<&MatchRoster>) -> bool {
    let Some(roster) = roster.filter(|r| r.effective_mode() == MatchMode::Team) else {
        return false;
    };
    if roster.away_team_snapshot.is_some() {
        return true;
    }
    roster.home_team_snapshot.as_ref().is_some_and(|t| t.effective_sport().is_team_sport())
}

/// The team shown on a slot's button.
pub fn team(slot: QuickPickSlot, roster: Option<&MatchRoster>) -> Option<&Team> {
    let roster = roster?;
    match slot {
        QuickPickSlot::Team1 => roster.home_team_snapshot.as_ref(),
        QuickPickSlot::Team2 => {
            if roster.effective_mode() == MatchMode::Team {
                roster.away_team_snapshot.as_ref()
            } else {
                None
            }
        }
    }
}

/// The change for picking `picked` (`None` clears the slot).
pub fn change(picked: Option<&Team>, slot: QuickPickSlot, roster: Option<&MatchRoster>) -> QuickPickChange {
    let is_team_match = roster.map(|r| r.effective_mode()).unwrap_or_default() == MatchMode::Team;
    let current_home = if is_team_match { roster.and_then(|r| r.home_team_snapshot.as_ref()) } else { None };
    let current_away = if is_team_match { roster.and_then(|r| r.away_team_snapshot.as_ref()) } else { None };

    // The shirt-colour swap belongs to one pairing; any other pairing starts unswapped.
    let keeping_swap = |home: Option<String>, away: Option<String>| -> QuickPickChange {
        let same_pairing = is_team_match
            && roster.is_some_and(|r| {
                same_id(r.home_team_id.as_deref(), home.as_deref())
                    && same_id(r.away_team_id.as_deref(), away.as_deref())
            });
        let swaps = same_pairing && roster.is_some_and(|r| r.swaps_shirt_colors());
        QuickPickChange::Teams { home, away, swaps_shirt_colors: swaps }
    };

    match slot {
        QuickPickSlot::Team1 => {
            let Some(picked) = picked else {
                return if is_team_match {
                    keeping_swap(None, current_away.map(|t| t.id.clone()))
                } else {
                    QuickPickChange::EventStartlist(None)
                };
            };
            if !picked.effective_sport().is_team_sport() {
                return QuickPickChange::EventStartlist(Some(picked.id.clone()));
            }
            let away = current_away
                .filter(|o| !ids_match(&o.id, &picked.id) && match_team_filter::are_compatible(picked, o))
                .map(|o| o.id.clone());
            keeping_swap(Some(picked.id.clone()), away)
        }
        QuickPickSlot::Team2 => {
            let away = picked
                .filter(|p| !current_home.is_some_and(|h| ids_match(&h.id, &p.id)))
                .map(|p| p.id.clone());
            keeping_swap(current_home.map(|t| t.id.clone()), away)
        }
    }
}

/// Library teams offered for a slot, filtered by the search text: `(teams, start_lists)`.
/// Team 1 offers every team plus individual-sport start lists; Team 2 only team-sport
/// opponents of Team 1.
pub fn candidates<'a>(
    slot: QuickPickSlot,
    library: &'a [Team],
    roster: Option<&MatchRoster>,
    query: &str,
) -> (Vec<&'a Team>, Vec<&'a Team>) {
    let team_sports: Vec<&Team> = library.iter().filter(|t| t.effective_sport().is_team_sport()).collect();
    match slot {
        QuickPickSlot::Team1 => {
            let start_lists: Vec<&Team> =
                library.iter().filter(|t| !t.effective_sport().is_team_sport()).collect();
            (match_team_filter::search(&team_sports, query), match_team_filter::search(&start_lists, query))
        }
        QuickPickSlot::Team2 => {
            let home = team(QuickPickSlot::Team1, roster);
            let current = team(QuickPickSlot::Team2, roster).map(|t| t.id.clone());
            let owned: Vec<Team> = team_sports.iter().map(|t| (*t).clone()).collect();
            let allowed: Vec<String> = match_team_filter::options(&owned, None, home, current.as_deref())
                .into_iter()
                .filter(|t| !home.is_some_and(|h| ids_match(&h.id, &t.id)))
                .map(|t| t.id.clone())
                .collect();
            let options: Vec<&Team> = team_sports
                .into_iter()
                .filter(|t| allowed.iter().any(|id| ids_match(id, &t.id)))
                .collect();
            (match_team_filter::search(&options, query), Vec::new())
        }
    }
}

/// A new library team from the search text. A trailing "(Kvinner)", "(Women)", "Men" etc.
/// becomes the category; otherwise the opponent's category and sport are borrowed.
pub fn new_team(text: &str, slot: QuickPickSlot, roster: Option<&MatchRoster>) -> Option<Team> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let opponent = team(
        if slot == QuickPickSlot::Team1 { QuickPickSlot::Team2 } else { QuickPickSlot::Team1 },
        roster,
    );
    let split = TeamCategory::split_trailing_category(trimmed);
    // Match Setup's home blue and away red.
    let color = if slot == QuickPickSlot::Team1 {
        KitColor::new(0.2, 0.4, 0.9)
    } else {
        KitColor::new(0.85, 0.2, 0.2)
    };
    let sport = opponent.filter(|o| o.effective_sport().is_team_sport()).and_then(|o| o.sport);
    let (name, category) = match split {
        Some((name, category)) => (name, Some(category)),
        None => (trimmed.to_string(), opponent.and_then(|o| o.category)),
    };
    let mut team = Team::new_blank(name);
    team.primary_color = color;
    team.sport = sport;
    team.category = category;
    team.normalize_loaded();
    Some(team)
}

/// Whether the search text already names a listed team, so no "Create" row is needed
/// (case- and diacritic-insensitive).
pub fn has_exact_match(text: &str, teams: &[&Team]) -> bool {
    let fold = |s: &str| crate::match_roster::fold(s.trim());
    let typed = fold(text);
    teams.iter().any(|t| fold(&t.name) == typed)
}

/// The roster a change saves: SwiftUI `setMatchTeams` / `setEventStartlist`, snapshots taken
/// from the live library.
pub fn roster_for_change(
    change: &QuickPickChange,
    current: Option<&MatchRoster>,
    folder: &std::path::Path,
    library: &[Team],
) -> MatchRoster {
    let mut roster = current.cloned().unwrap_or_else(|| MatchRoster::new(folder));
    roster.folder_url = crate::swift_url::file_url_string(folder, true);
    let snapshot = |id: &Option<String>| {
        id.as_deref().and_then(|id| library.iter().find(|t| ids_match(&t.id, id))).cloned()
    };
    match change {
        QuickPickChange::Teams { home, away, swaps_shirt_colors } => {
            roster.mode = Some(MatchMode::Team);
            roster.home_team_id = home.clone();
            roster.away_team_id = away.clone();
            roster.home_team_snapshot = snapshot(home);
            roster.away_team_snapshot = snapshot(away);
            roster.cluster_mapping_confirmed = *swaps_shirt_colors;
            roster.cluster_flipped = *swaps_shirt_colors;
        }
        QuickPickChange::EventStartlist(id) => {
            roster.mode = Some(MatchMode::Event);
            roster.home_team_id = id.clone();
            roster.away_team_id = None;
            roster.home_team_snapshot = snapshot(id);
            roster.away_team_snapshot = None;
            // No colour clustering in event mode.
            roster.cluster_mapping_confirmed = true;
            roster.cluster_flipped = false;
        }
    }
    roster.last_updated = Some(chrono::Utc::now());
    roster
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::TeamSport;
    use std::path::Path;

    fn team(name: &str, sport: Option<TeamSport>, category: Option<TeamCategory>) -> Team {
        let mut t = Team::new_blank(name);
        t.sport = sport;
        t.category = category;
        t
    }

    fn roster_with(home: Option<&Team>, away: Option<&Team>, mode: Option<MatchMode>) -> MatchRoster {
        let mut r = MatchRoster::new(Path::new("/tmp/match"));
        r.home_team_id = home.map(|t| t.id.clone());
        r.away_team_id = away.map(|t| t.id.clone());
        r.home_team_snapshot = home.cloned();
        r.away_team_snapshot = away.cloned();
        r.mode = mode;
        r
    }

    /// SwiftUI `MatchTeamQuickPickTests.secondTeamFollowsSport`.
    #[test]
    fn second_team_follows_sport() {
        use TeamSport::*;
        for sport in [Football, Handball, Basketball, IceHockey, Volleyball, Rugby, AmericanFootball, Other] {
            assert!(sport.is_team_sport());
            let a = team("A", Some(sport), None);
            assert!(shows_second_team(Some(&roster_with(Some(&a), None, Some(MatchMode::Team)))));
        }
        let legacy = team("A", None, None);
        assert!(shows_second_team(Some(&roster_with(Some(&legacy), None, None))));
        for sport in [Athletics, Cycling] {
            assert!(!sport.is_team_sport());
            let list = team("Start list", Some(sport), None);
            assert!(!shows_second_team(Some(&roster_with(Some(&list), None, Some(MatchMode::Team)))));
        }
        assert!(!shows_second_team(None));
        assert!(!shows_second_team(Some(&MatchRoster::new(Path::new("/tmp/match")))));
        let marathon = team("Marathon", Some(Athletics), None);
        assert!(!shows_second_team(Some(&roster_with(Some(&marathon), None, Some(MatchMode::Event)))));
        // An away team already set stays visible.
        let b = team("B", Some(Football), None);
        assert!(shows_second_team(Some(&roster_with(None, Some(&b), None))));
    }

    /// SwiftUI `MatchTeamQuickPickTests.picksMapToSetupCalls`.
    #[test]
    fn picks_map_to_setup_calls() {
        let norway = team("Norge", Some(TeamSport::Handball), Some(TeamCategory::Women));
        let montenegro = team("Montenegro", Some(TeamSport::Handball), Some(TeamCategory::Women));
        let brann = team("Brann", Some(TeamSport::Football), None);
        let marathon = team("Oslo Marathon", Some(TeamSport::Athletics), None);
        let mut roster = roster_with(Some(&norway), Some(&montenegro), Some(MatchMode::Team));
        roster.cluster_mapping_confirmed = true;
        roster.cluster_flipped = true;
        let r = Some(&roster);
        let teams = |home: Option<&Team>, away: Option<&Team>, swaps: bool| QuickPickChange::Teams {
            home: home.map(|t| t.id.clone()),
            away: away.map(|t| t.id.clone()),
            swaps_shirt_colors: swaps,
        };

        // Re-picking the same pairing keeps the shirt-colour swap.
        assert_eq!(change(Some(&norway), QuickPickSlot::Team1, r), teams(Some(&norway), Some(&montenegro), true));
        // A different Team 2 starts unswapped.
        let denmark = team("Danmark", Some(TeamSport::Handball), None);
        assert_eq!(change(Some(&denmark), QuickPickSlot::Team2, r), teams(Some(&norway), Some(&denmark), false));
        // A Team 1 from another sport drops the incompatible opponent.
        assert_eq!(change(Some(&brann), QuickPickSlot::Team1, r), teams(Some(&brann), None, false));
        // An individual-sport start list switches to an event.
        assert_eq!(
            change(Some(&marathon), QuickPickSlot::Team1, r),
            QuickPickChange::EventStartlist(Some(marathon.id.clone()))
        );
        // Clearing.
        assert_eq!(change(None, QuickPickSlot::Team2, r), teams(Some(&norway), None, false));
        assert_eq!(change(None, QuickPickSlot::Team1, r), teams(None, Some(&montenegro), false));
        // Team 2 can never be Team 1 itself.
        assert_eq!(change(Some(&norway), QuickPickSlot::Team2, r), teams(Some(&norway), None, false));
        // From an event, picking a team sport team starts a fresh match.
        let event = roster_with(Some(&marathon), None, Some(MatchMode::Event));
        assert_eq!(change(Some(&norway), QuickPickSlot::Team1, Some(&event)), teams(Some(&norway), None, false));
    }

    /// SwiftUI `MatchTeamQuickPickTests.candidatesFilter`.
    #[test]
    fn candidates_filter() {
        let norway = team("Norge", Some(TeamSport::Handball), Some(TeamCategory::Women));
        let montenegro = team("Montenegro", Some(TeamSport::Handball), None);
        let brann = team("Brann", Some(TeamSport::Football), None);
        let marathon = team("Oslo Marathon", Some(TeamSport::Athletics), None);
        let library = vec![norway.clone(), montenegro.clone(), brann.clone(), marathon.clone()];
        let roster = roster_with(Some(&norway), None, None);
        let ids = |v: &[&Team]| -> Vec<String> {
            let mut ids: Vec<String> = v.iter().map(|t| t.id.clone()).collect();
            ids.sort();
            ids
        };

        let (teams, starts) = candidates(QuickPickSlot::Team1, &library, Some(&roster), "");
        let mut expected = vec![norway.id.clone(), montenegro.id.clone(), brann.id.clone()];
        expected.sort();
        assert_eq!(ids(&teams), expected);
        assert_eq!(ids(&starts), vec![marathon.id.clone()]);
        let (teams, starts) = candidates(QuickPickSlot::Team2, &library, Some(&roster), "");
        assert_eq!(ids(&teams), vec![montenegro.id.clone()]);
        assert!(starts.is_empty());
        let (teams, _) = candidates(QuickPickSlot::Team1, &library, Some(&roster), "mon");
        assert_eq!(ids(&teams), vec![montenegro.id.clone()]);
    }

    /// SwiftUI `MatchTeamQuickPickTests.newTeamFromSearchText`.
    #[test]
    fn new_team_from_search_text() {
        let norway = team("Norge", Some(TeamSport::Handball), Some(TeamCategory::Women));
        let roster = roster_with(Some(&norway), None, None);
        let typed = new_team("Montenegro (Kvinner)", QuickPickSlot::Team2, Some(&roster)).unwrap();
        assert_eq!(typed.name, "Montenegro");
        assert_eq!(typed.category, Some(TeamCategory::Women));
        assert_eq!(typed.sport, Some(TeamSport::Handball));
        assert_eq!(typed.primary_color, KitColor::new(0.85, 0.2, 0.2));
        let borrowed = new_team("Danmark", QuickPickSlot::Team2, Some(&roster)).unwrap();
        assert_eq!(borrowed.name, "Danmark");
        assert_eq!(borrowed.category, Some(TeamCategory::Women));
        assert!(new_team("  ", QuickPickSlot::Team1, Some(&roster)).is_none());
        assert!(has_exact_match("norge", &[&norway]));
        assert!(has_exact_match(" NÖRGE ", &[&norway]));
    }

    #[test]
    fn changes_save_like_setmatchteams_and_seteventstartlist() {
        let norway = team("Norge", Some(TeamSport::Handball), None);
        let marathon = team("Oslo Marathon", Some(TeamSport::Athletics), None);
        let library = vec![norway.clone(), marathon.clone()];
        let folder = Path::new("/tmp/match");
        let saved = roster_for_change(
            &QuickPickChange::Teams { home: Some(norway.id.clone()), away: None, swaps_shirt_colors: true },
            None,
            folder,
            &library,
        );
        assert_eq!(saved.mode, Some(MatchMode::Team));
        assert_eq!(saved.home_team_snapshot.as_ref().map(|t| t.name.as_str()), Some("Norge"));
        assert!(saved.swaps_shirt_colors());
        let event = roster_for_change(
            &QuickPickChange::EventStartlist(Some(marathon.id.clone())),
            Some(&saved),
            folder,
            &library,
        );
        assert_eq!(event.mode, Some(MatchMode::Event));
        assert_eq!(event.away_team_snapshot, None);
        assert!(event.cluster_mapping_confirmed && !event.cluster_flipped);
    }
}
