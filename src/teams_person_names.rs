//! Teams → Person Names import inputs. Kept out of `teams.rs` because the MCP helper compiles
//! that file without the Person Names modules.

use crate::person_names_team_import::{RosterPlayerInput, StaffMemberInput};
use crate::teams::Team;

/// The roster and staff as the Person Names team import sees them (SwiftUI
/// `PersonNamesTeamImport.members(roster:staff:)` in TeamsLibraryView). Numbers are written as
/// SwiftUI's `Int` would print them; blank or repeated names are dropped later by
/// [`crate::person_names_team_import::members`].
#[allow(dead_code)] // For the wave-2 "Add to Person Names" sheet.
pub fn import_inputs(team: &Team) -> (Vec<RosterPlayerInput>, Vec<StaffMemberInput>) {
    let roster = team
        .members
        .iter()
        .map(|m| RosterPlayerInput {
            id: m.id.clone(),
            number: m
                .number_value()
                .map(|n| n.to_string())
                .unwrap_or_else(|| m.number.trim().to_string()),
            name: m.name.clone(),
        })
        .collect();
    let staff = team
        .staff
        .iter()
        .map(|s| StaffMemberInput {
            id: s.id.clone(),
            name: s.name.clone(),
            role: s.role.clone(),
        })
        .collect();
    (roster, staff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::{TeamMember, TeamSport, TeamStaffMember};

    #[test]
    fn sport_raw_values_match_the_person_names_vocabulary() {
        let raw: Vec<&str> = TeamSport::ALL.iter().map(|s| s.raw_value()).collect();
        assert_eq!(raw, crate::person_names_vocabulary::TEAM_SPORTS.to_vec());
    }

    #[test]
    fn import_inputs_list_players_then_staff() {
        let mut team = Team::new_blank("Brann");
        team.members.push(TeamMember::player("07", "Ola Nordmann"));
        team.staff.push(TeamStaffMember::new("Kari Trener", ""));
        team.staff.push(TeamStaffMember::new("", "Physio"));
        let (roster, staff) = import_inputs(&team);
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].number, "7");
        assert_eq!(roster[0].id, team.members[0].id);
        let members = crate::person_names_team_import::members(&roster, &staff);
        let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Ola Nordmann", "Kari Trener"]);
        assert_eq!(members[0].detail, "#7");
        assert_eq!(members[1].title.as_deref(), Some("Coach"));
    }
}
