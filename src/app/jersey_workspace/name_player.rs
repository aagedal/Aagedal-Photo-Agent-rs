//! "Name player…" (P) on a number nobody on the team sheets wears (SwiftUI PR #183,
//! `PlayerNamingButton` → `FaceRecognitionViewModel.addPlayerToTeamSheet`): the player the
//! sheet was missing is added to the team in Teams and to this match, then the numbers are
//! resolved again, so every reading of the number names them, still waiting for review.

use super::NumberField;
use crate::app::PhotoApp;
use crate::jersey_data::NumberDetection;
use crate::match_roster::{MatchRoster, TeamSide};
use crate::teams::{Team, TeamMember};
use gpui::Context;

/// The open "Add #N to the team sheet" popover of one card.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlayerNaming {
    pub detection_id: String,
    pub number: u32,
    /// The team picked in the popover; the side the number was read for until another is.
    pub side: TeamSide,
    pub field: NumberField,
}

/// The longest player name the field takes.
pub(crate) const MAX_PLAYER_NAME: usize = 80;

/// `teamSheetSideForNewPlayer`: the side the number was read for, else home.
pub(crate) fn team_sheet_side_for_new_player(roster: &MatchRoster, detection: &NumberDetection) -> TeamSide {
    crate::jersey_resolve::claim_side(roster, detection).unwrap_or(TeamSide::Home)
}

/// The match's teams the player can be added to, home first.
pub(crate) fn naming_teams(roster: &MatchRoster) -> Vec<(TeamSide, &Team)> {
    [TeamSide::Home, TeamSide::Away]
        .into_iter()
        .filter_map(|side| roster.team(side).map(|t| (side, t)))
        .collect()
}

/// `chosenSide`: the picked side when that team exists, else the first team's.
pub(crate) fn chosen_side(roster: &MatchRoster, side: TeamSide) -> TeamSide {
    let teams = naming_teams(roster);
    if teams.iter().any(|(s, _)| *s == side) {
        side
    } else {
        teams.first().map_or(TeamSide::Home, |(s, _)| *s)
    }
}

/// Why a player can't be added: someone on that sheet already wears the number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AddPlayerRefusal {
    AlreadyWorn { wearer: String, team: String },
    EmptyName,
}

/// `team` with the player added, sorted by number as SwiftUI sorts the roster.
pub(crate) fn team_with_player(mut team: Team, name: &str, number: u32) -> Result<Team, AddPlayerRefusal> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AddPlayerRefusal::EmptyName);
    }
    if let Some(wearer) = team.player_for_number(number) {
        return Err(AddPlayerRefusal::AlreadyWorn { wearer: wearer.name.clone(), team: team.name.clone() });
    }
    team.members.push(TeamMember::player(number.to_string(), name));
    team.members.sort_by_key(|m| m.number_value().unwrap_or(u32::MAX));
    Ok(team)
}

impl PhotoApp {
    /// P / "Name player…": opens the popover on card `id`.
    pub(crate) fn open_player_naming(&mut self, id: &str) {
        let Some(roster) = self.sports.match_roster.as_ref().filter(|r| r.is_ready()) else { return };
        let Some(item) = self.sports.ui.items().find(|i| i.detection.id == id) else { return };
        if item.reason != crate::jersey_review::ReviewReason::NotOnTeamSheet {
            return;
        }
        let side = chosen_side(roster, team_sheet_side_for_new_player(roster, &item.detection));
        let naming = PlayerNaming {
            detection_id: id.to_string(),
            number: item.detection.number,
            side,
            field: NumberField { detection_id: id.to_string(), text: String::new(), select_all: false },
        };
        self.sports.ui.follows_top = false;
        self.sports.ui.number_field = None;
        self.set_jersey_focus(Some(id.to_string()));
        self.sports.ui.player_naming = Some(naming);
        self.face_ws.keyboard_area = crate::app::face_workspace::FaceKeyboardArea::Queue;
    }

    /// The popover's team picker.
    pub(crate) fn set_player_naming_side(&mut self, side: TeamSide) {
        let Some(roster) = self.sports.match_roster.as_ref() else { return };
        let side = chosen_side(roster, side);
        if let Some(naming) = self.sports.ui.player_naming.as_mut() {
            naming.side = side;
        }
    }

    /// Add: the typed name goes on the picked team's sheet.
    pub(crate) fn commit_player_naming(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = self.sports.ui.player_naming.clone() else { return };
        if naming.field.text.trim().is_empty() {
            return;
        }
        self.sports.ui.player_naming = None;
        self.add_player_to_team_sheet(&naming.field.text, naming.number, naming.side, cx);
        cx.notify();
    }

    /// `addPlayerToTeamSheet(name:number:side:)`: adds a player the team sheet was missing,
    /// wearing `number`, to the team in Teams and to this match, then re-resolves the numbers.
    /// Refuses a number someone on that sheet already wears.
    pub(crate) fn add_player_to_team_sheet(&mut self, name: &str, number: u32, side: TeamSide, cx: &mut Context<Self>) -> bool {
        let trimmed = name.trim().to_string();
        let Some(roster) = self.sports.match_roster.clone() else { return false };
        let team_id = match side {
            TeamSide::Home => roster.home_team_id.clone(),
            TeamSide::Away => roster.away_team_id.clone(),
        };
        let Some(team_id) = team_id else { return false };
        let Some(team) = self.team_store.team(&team_id).cloned().or_else(|| roster.team(side).cloned()) else {
            return false;
        };
        let team_name = team.name.clone();
        let updated = match team_with_player(team, &trimmed, number) {
            Ok(team) => team,
            Err(AddPlayerRefusal::AlreadyWorn { wearer, team }) => {
                self.status_message = tr!("%@ already wears #%lld on %@'s team sheet.", wearer, number, team);
                cx.notify();
                return false;
            }
            Err(_) => return false,
        };
        self.team_store.upsert_team(updated);
        if let Err(e) =
            crate::team_storage::save_team_store_to(&crate::team_storage::library_root(), &self.team_store)
        {
            self.status_message = tr!("%@ couldn't be added to %@'s team sheet. %@", trimmed, team_name, e);
            self.log_activity(self.status_message.clone(), true);
            cx.notify();
            return false;
        }
        // The match's snapshot of that team takes the player; saving it resolves the numbers.
        let Some(mut current) = self.sports.match_roster.clone() else { return false };
        let Some(team) = self.team_store.team(&team_id).cloned() else { return false };
        if current.home_team_id.as_deref() == Some(team_id.as_str()) {
            current.home_team_snapshot = Some(team.clone());
        }
        if current.away_team_id.as_deref() == Some(team_id.as_str()) {
            current.away_team_snapshot = Some(team);
        }
        self.save_folder_match_roster(current);
        self.after_jersey_edit(cx);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team(players: &[(&str, &str)]) -> Team {
        let mut t = Team { id: "T".into(), name: "Norge".into(), ..Default::default() };
        t.members = players.iter().map(|(n, name)| TeamMember::player(*n, *name)).collect();
        t
    }

    #[test]
    fn a_missing_player_joins_the_sheet_in_number_order() {
        let t = team_with_player(team(&[("4", "Ada"), ("10", "Caroline")]), "  Guro  ", 7).unwrap();
        let names: Vec<&str> = t.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Ada", "Guro", "Caroline"]);
        assert_eq!(t.members[1].number_value(), Some(7));
    }

    #[test]
    fn a_number_someone_wears_is_refused() {
        assert_eq!(
            team_with_player(team(&[("7", "Ada")]), "Guro", 7),
            Err(AddPlayerRefusal::AlreadyWorn { wearer: "Ada".into(), team: "Norge".into() })
        );
        assert_eq!(team_with_player(team(&[]), "  ", 7), Err(AddPlayerRefusal::EmptyName));
    }
}
