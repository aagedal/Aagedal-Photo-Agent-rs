//! The Match Setup sheet's state and rules (SwiftUI `Views/Teams/MatchSetupView.swift` @
//! 8fce56c6), kept free of GPUI so the enable rules, hints and the roster it saves are tested.
//! The sheet edits this draft; nothing reaches `match_roster.json` or the Teams library until
//! Save & Resolve.

use crate::match_roster::{MatchMode, MatchRoster, TeamSide, match_team_filter};
use crate::teams::{KitColor, Team, TeamSport, TeamStore, ids_match};
use std::collections::HashMap;

/// A card in the sheet (SwiftUI `MatchSetupTeamSlot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Home,
    Away,
    Event,
}

impl Slot {
    pub fn title(self) -> &'static str {
        match self {
            Slot::Home => "Home",
            Slot::Away => "Away",
            Slot::Event => "Athletes",
        }
    }

    /// The `@` prefix used when the team has no tagging key.
    pub fn fallback_prefix(self) -> &'static str {
        match self {
            Slot::Home => "h",
            Slot::Away => "a",
            Slot::Event => "b",
        }
    }

    pub fn side(self) -> Option<TeamSide> {
        match self {
            Slot::Home => Some(TeamSide::Home),
            Slot::Away => Some(TeamSide::Away),
            Slot::Event => None,
        }
    }
}

/// A kit colour changed in the sheet. It counts only while the library still holds the colour
/// it started from (SwiftUI `KitEdit`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KitEdit {
    pub original: KitColor,
    pub color: KitColor,
}

/// The selected teams with their kit colours; a change means the shirts must be matched again.
#[derive(Debug, Clone, PartialEq)]
pub struct Matchup {
    pub home_id: String,
    pub away_id: String,
    pub home_kits: Vec<KitColor>,
    pub away_kits: Vec<KitColor>,
}

/// The team picker popover (SwiftUI `TeamPickerList`): which slot it is open for, the search
/// text and the highlighted team.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickerState {
    pub query: String,
    pub highlighted: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MatchSetupDraft {
    pub mode: MatchMode,
    /// Limits the team choices to one sport; `None` shows every team.
    pub sport_filter: Option<TeamSport>,
    pub home_id: Option<String>,
    pub away_id: Option<String>,
    pub event_id: Option<String>,
    pub kit_edits: HashMap<String, KitEdit>,
    /// The teams and kit colours for which the photographer swapped the shirt colours.
    pub swapped_matchup: Option<Matchup>,
    pub save_error: Option<String>,
    /// The open team picker, if any.
    pub picker: Option<(Slot, PickerState)>,
    /// Whether the sport filter menu is open.
    pub sport_menu_open: bool,
}

impl MatchSetupDraft {
    /// Open the sheet on a folder's saved setup: ids no longer in the library are dropped, and a
    /// saved swap is kept only while both kit colours are the ones it was made for (MSV:494-518).
    pub fn from_roster(roster: Option<&MatchRoster>, store: &TeamStore) -> Self {
        let valid = |id: &Option<String>| id.clone().filter(|id| store.team(id).is_some());
        let mut draft = MatchSetupDraft {
            mode: roster.map(|r| r.effective_mode()).unwrap_or_default(),
            ..Default::default()
        };
        if let Some(roster) = roster {
            draft.home_id = valid(&roster.home_team_id);
            draft.away_id = valid(&roster.away_team_id);
            if roster.swaps_shirt_colors()
                && let Some(current) = draft.matchup(store)
                && roster.home_team_snapshot.as_ref().map(|t| t.kit_colors()) == Some(current.home_kits.clone())
                && roster.away_team_snapshot.as_ref().map(|t| t.kit_colors()) == Some(current.away_kits.clone())
            {
                draft.swapped_matchup = Some(current);
            }
            if roster.effective_mode() == MatchMode::Event {
                draft.event_id = valid(&roster.home_team_id);
            }
        }
        draft
    }

    pub fn selection(&self, slot: Slot) -> Option<&str> {
        match slot {
            Slot::Home => self.home_id.as_deref(),
            Slot::Away => self.away_id.as_deref(),
            Slot::Event => self.event_id.as_deref(),
        }
    }

    pub fn selected_team<'a>(&self, store: &'a TeamStore, slot: Slot) -> Option<&'a Team> {
        self.selection(slot).and_then(|id| store.team(id))
    }

    fn kit_edit(&self, team: &Team) -> Option<&KitEdit> {
        self.kit_edits
            .get(&team.id)
            .filter(|e| e.original == team.primary_color)
    }

    /// The selected team as it will be saved, including a kit colour changed in the sheet.
    pub fn team_with_kit_edit(&self, store: &TeamStore, slot: Slot) -> Option<Team> {
        let mut team = self.selected_team(store, slot)?.clone();
        if let Some(edit) = self.kit_edit(&team) {
            team.primary_color = edit.color;
        }
        Some(team)
    }

    /// Change a team's primary kit colour in the sheet (saved on Save & Resolve).
    pub fn set_kit_color(&mut self, store: &TeamStore, team_id: &str, color: KitColor) {
        if let Some(stored) = store.team(team_id) {
            self.kit_edits.insert(
                stored.id.clone(),
                KitEdit { original: stored.primary_color, color },
            );
        }
    }

    pub fn matchup(&self, store: &TeamStore) -> Option<Matchup> {
        if self.mode != MatchMode::Team {
            return None;
        }
        let home = self.team_with_kit_edit(store, Slot::Home)?;
        let away = self.team_with_kit_edit(store, Slot::Away)?;
        Some(Matchup {
            home_id: home.id.clone(),
            away_id: away.id.clone(),
            home_kits: home.kit_colors(),
            away_kits: away.kit_colors(),
        })
    }

    pub fn swaps_shirt_colors(&self, store: &TeamStore) -> bool {
        let current = self.matchup(store);
        current.is_some() && self.swapped_matchup == current
    }

    /// "Swap Shirt Colours": toggles the swap for the current teams and kits.
    pub fn toggle_swap(&mut self, store: &TeamStore) {
        self.swapped_matchup = if self.swaps_shirt_colors(store) { None } else { self.matchup(store) };
    }

    pub fn has_sport_mismatch(&self, store: &TeamStore) -> bool {
        match (self.selected_team(store, Slot::Home), self.selected_team(store, Slot::Away)) {
            (Some(home), Some(away)) => !match_team_filter::are_compatible(home, away),
            _ => false,
        }
    }

    /// The team that limits a slot's choices. Away always follows Home; Home follows Away only
    /// while Home is empty, so Home can still be changed to another sport (which clears Away).
    pub fn limiting_opponent<'a>(&self, store: &'a TeamStore, slot: Slot) -> Option<&'a Team> {
        match slot {
            Slot::Home if self.home_id.is_none() => self.selected_team(store, Slot::Away),
            Slot::Home | Slot::Event => None,
            Slot::Away => self.selected_team(store, Slot::Home),
        }
    }

    /// The teams the slot's picker offers.
    pub fn options<'a>(&self, store: &'a TeamStore, slot: Slot) -> Vec<&'a Team> {
        match_team_filter::options(
            &store.teams,
            self.sport_filter,
            self.limiting_opponent(store, slot),
            self.selection(slot),
        )
    }

    /// Choose a slot's team; Home clears Away when their sports now mismatch or both hold the
    /// same team.
    pub fn select(&mut self, store: &TeamStore, slot: Slot, id: Option<String>) {
        match slot {
            Slot::Home => {
                let same = id.is_some() && id == self.away_id;
                self.home_id = id;
                if same || self.has_sport_mismatch(store) {
                    self.away_id = None;
                }
            }
            Slot::Away => self.away_id = id,
            Slot::Event => self.event_id = id,
        }
    }

    /// Choosing a sport starts from that sport: teams from another one are deselected.
    pub fn set_sport_filter(&mut self, store: &TeamStore, sport: Option<TeamSport>) {
        self.sport_filter = sport;
        let Some(sport) = sport else { return };
        let keep = |id: &Option<String>| {
            id.clone()
                .filter(|id| store.team(id).is_some_and(|t| t.effective_sport() == sport))
        };
        if self.mode == MatchMode::Team {
            self.home_id = keep(&self.home_id);
            self.away_id = keep(&self.away_id);
        } else {
            self.event_id = keep(&self.event_id);
        }
    }

    /// Switch between a team match and an individual event; a sport chosen for teams rarely
    /// has startlists, and vice versa.
    pub fn set_mode(&mut self, mode: MatchMode) {
        if self.mode != mode {
            self.mode = mode;
            self.sport_filter = None;
            self.picker = None;
        }
    }

    fn valid(&self, store: &TeamStore, slot: Slot) -> Option<String> {
        self.selection(slot)
            .filter(|id| store.team(id).is_some())
            .map(str::to_string)
    }

    /// Whether Save & Resolve is enabled (MSV `canSave`; the sheet has no inline creator yet).
    pub fn can_save(&self, store: &TeamStore, has_folder: bool) -> bool {
        if !has_folder {
            return false;
        }
        match self.mode {
            MatchMode::Team => {
                let home = self.valid(store, Slot::Home);
                let away = self.valid(store, Slot::Away);
                if home.is_none() && away.is_none() {
                    return false;
                }
                if let (Some(h), Some(a)) = (&home, &away)
                    && ids_match(h, a)
                {
                    return false;
                }
                !self.has_sport_mismatch(store)
            }
            MatchMode::Event => self.valid(store, Slot::Event).is_some(),
        }
    }

    /// Why Save & Resolve is disabled (MSV `saveDisabledHint`), or `None` when it is enabled.
    pub fn save_disabled_hint(&self, store: &TeamStore, has_folder: bool) -> Option<&'static str> {
        if self.can_save(store, has_folder) {
            return None;
        }
        let team = self.mode == MatchMode::Team;
        if store.teams.is_empty() {
            return Some(if team {
                "Create at least one team above to resolve player names."
            } else {
                "Create a startlist above to resolve athlete names."
            });
        }
        if team
            && let (Some(h), Some(a)) = (&self.home_id, &self.away_id)
            && ids_match(h, a)
        {
            return Some("Home and Away must be different teams.");
        }
        if team && self.has_sport_mismatch(store) {
            return Some("Home and Away must play the same sport.");
        }
        Some(if team { "Select or create at least one team." } else { "Select or create a startlist." })
    }

    /// Teams whose kit colour was changed here and differs from the library (`saveKitEdits`).
    pub fn edited_teams(&self, store: &TeamStore) -> Vec<Team> {
        [Slot::Home, Slot::Away]
            .into_iter()
            .filter_map(|slot| {
                let stored = self.selected_team(store, slot)?;
                self.kit_edit(stored)?;
                let edited = self.team_with_kit_edit(store, slot)?;
                (!edited.primary_color.is_same_color(stored.primary_color)).then_some(edited)
            })
            .collect()
    }

    /// The roster Save & Resolve writes (SwiftUI `setMatchTeams` / `setEventStartlist`), with
    /// snapshots from the library. Call after the kit edits are in the library.
    pub fn roster_to_save(&self, current: Option<&MatchRoster>, folder: &std::path::Path, store: &TeamStore) -> MatchRoster {
        let mut roster = current.cloned().unwrap_or_else(|| MatchRoster::new(folder));
        roster.folder_url = crate::swift_url::file_url_string(folder, true);
        let team = |id: &Option<String>| id.as_deref().and_then(|id| store.team(id)).cloned();
        match self.mode {
            MatchMode::Team => {
                let swaps = self.swaps_shirt_colors(store);
                roster.mode = Some(MatchMode::Team);
                roster.home_team_id = self.home_id.clone();
                roster.away_team_id = self.away_id.clone();
                roster.home_team_snapshot = team(&self.home_id);
                roster.away_team_snapshot = team(&self.away_id);
                roster.cluster_mapping_confirmed = swaps;
                roster.cluster_flipped = swaps;
            }
            MatchMode::Event => {
                roster.mode = Some(MatchMode::Event);
                roster.home_team_id = self.event_id.clone();
                roster.away_team_id = None;
                roster.home_team_snapshot = team(&self.event_id);
                roster.away_team_snapshot = None;
                // No colour clustering in event mode.
                roster.cluster_mapping_confirmed = true;
                roster.cluster_flipped = false;
            }
        }
        roster.last_updated = Some(chrono::Utc::now());
        roster
    }

    // -- Team picker ----------------------------------------------------------------------

    /// Open a slot's picker with the highlight on its selection, else the first match.
    pub fn open_picker(&mut self, store: &TeamStore, slot: Slot) {
        let highlighted = self
            .selection(slot)
            .map(str::to_string)
            .or_else(|| self.options(store, slot).first().map(|t| t.id.clone()));
        self.picker = Some((slot, PickerState { query: String::new(), highlighted }));
        self.sport_menu_open = false;
    }

    /// The open picker's matches for its search text.
    pub fn picker_matches<'a>(&self, store: &'a TeamStore) -> Vec<&'a Team> {
        let Some((slot, state)) = &self.picker else { return Vec::new() };
        match_team_filter::search(&self.options(store, *slot), &state.query)
    }

    /// Typing resets the highlight to the first match.
    pub fn set_picker_query(&mut self, store: &TeamStore, query: String) {
        let Some((_, state)) = self.picker.as_mut() else { return };
        state.query = query;
        let first = self.picker_matches(store).first().map(|t| t.id.clone());
        if let Some((_, state)) = self.picker.as_mut() {
            state.highlighted = first;
        }
    }

    /// ↑/↓ in the picker.
    pub fn move_picker_highlight(&mut self, store: &TeamStore, step: isize) {
        let ids: Vec<String> = self.picker_matches(store).iter().map(|t| t.id.clone()).collect();
        let Some((_, state)) = self.picker.as_mut() else { return };
        if ids.is_empty() {
            return;
        }
        let current = state
            .highlighted
            .as_ref()
            .and_then(|h| ids.iter().position(|id| id == h));
        let next = match current {
            Some(i) => (i as isize + step).clamp(0, ids.len() as isize - 1) as usize,
            None => 0,
        };
        state.highlighted = Some(ids[next].clone());
    }

    /// Return in the picker: pick the highlighted match.
    pub fn pick_highlighted(&mut self, store: &TeamStore) -> bool {
        let Some((slot, state)) = self.picker.clone() else { return false };
        let Some(id) = state.highlighted else { return false };
        if !self.picker_matches(store).iter().any(|t| t.id == id) {
            return false;
        }
        self.picker = None;
        if self.selection(slot) != Some(id.as_str()) {
            self.select(store, slot, Some(id));
        }
        true
    }
}

/// SwiftUI `SportsAssistStrip.matchLabel`: the toolbar title for a ready match.
pub fn match_label(roster: &MatchRoster) -> String {
    if roster.effective_mode() == MatchMode::Event {
        return roster
            .event_startlist()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Startlist".to_string());
    }
    match (
        roster.home_team_snapshot.as_ref().map(|t| t.name.as_str()),
        roster.away_team_snapshot.as_ref().map(|t| t.name.as_str()),
    ) {
        (Some(home), Some(away)) => format!("{home} vs {away}"),
        (Some(home), None) => home.to_string(),
        (None, Some(away)) => away.to_string(),
        (None, None) => "—".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::TeamMember;
    use std::path::Path;

    fn store() -> TeamStore {
        let mut store = TeamStore::default();
        for (name, sport, kit) in [
            ("Brann", TeamSport::Football, 0xd02020),
            ("Molde", TeamSport::Football, 0x1030a0),
            ("Kolstad", TeamSport::Handball, 0x20a040),
            ("Oslo Half Marathon", TeamSport::Athletics, 0x30a090),
        ] {
            let mut t = Team::new_blank(name);
            t.sport = Some(sport);
            t.primary_color = KitColor::from_hex(kit);
            t.members.push(TeamMember::player("10", format!("{name} Ten")));
            store.teams.push(t);
        }
        store
    }

    fn id(store: &TeamStore, name: &str) -> String {
        store.teams.iter().find(|t| t.name == name).unwrap().id.clone()
    }

    #[test]
    fn save_needs_one_valid_team_and_explains_why_not() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        assert!(!d.can_save(&s, true));
        assert_eq!(d.save_disabled_hint(&s, true), Some("Select or create at least one team."));
        d.home_id = Some(id(&s, "Brann"));
        assert!(d.can_save(&s, true));
        assert!(!d.can_save(&s, false));
        d.away_id = Some(id(&s, "Brann"));
        assert_eq!(d.save_disabled_hint(&s, true), Some("Home and Away must be different teams."));
        d.away_id = Some(id(&s, "Kolstad"));
        assert_eq!(d.save_disabled_hint(&s, true), Some("Home and Away must play the same sport."));
        d.set_mode(MatchMode::Event);
        assert_eq!(d.save_disabled_hint(&s, true), Some("Select or create a startlist."));
        let empty = TeamStore::default();
        assert_eq!(
            d.save_disabled_hint(&empty, true),
            Some("Create a startlist above to resolve athlete names.")
        );
    }

    #[test]
    fn home_clears_an_incompatible_or_identical_away() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        d.select(&s, Slot::Away, Some(id(&s, "Molde")));
        // Home follows Away only while Home is empty.
        let names: Vec<&str> = d.options(&s, Slot::Home).iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Brann"]);
        d.select(&s, Slot::Home, Some(id(&s, "Brann")));
        assert_eq!(d.away_id, Some(id(&s, "Molde")));
        let names: Vec<&str> = d.options(&s, Slot::Home).iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Brann", "Molde", "Kolstad", "Oslo Half Marathon"]);
        d.select(&s, Slot::Home, Some(id(&s, "Kolstad")));
        assert_eq!(d.away_id, None);
    }

    #[test]
    fn sport_filter_deselects_other_sports() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        d.select(&s, Slot::Home, Some(id(&s, "Kolstad")));
        d.set_sport_filter(&s, Some(TeamSport::Football));
        assert_eq!(d.home_id, None);
        let names: Vec<&str> = d.options(&s, Slot::Home).iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Brann", "Molde"]);
    }

    #[test]
    fn swap_is_cancelled_by_a_kit_change_and_restored_only_for_the_same_kits() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        d.select(&s, Slot::Home, Some(id(&s, "Brann")));
        d.select(&s, Slot::Away, Some(id(&s, "Molde")));
        d.toggle_swap(&s);
        assert!(d.swaps_shirt_colors(&s));
        let folder = Path::new("/tmp/match");
        let saved = d.roster_to_save(None, folder, &s);
        assert!(saved.cluster_mapping_confirmed && saved.cluster_flipped);
        assert!(MatchSetupDraft::from_roster(Some(&saved), &s).swaps_shirt_colors(&s));

        d.set_kit_color(&s, &id(&s, "Brann"), KitColor::from_hex(0xffffff));
        assert!(!d.swaps_shirt_colors(&s));
        assert_eq!(d.edited_teams(&s).len(), 1);

        let mut changed = s.clone();
        changed.team_mut(&id(&s, "Molde")).unwrap().primary_color = KitColor::from_hex(0x000000);
        assert!(!MatchSetupDraft::from_roster(Some(&saved), &changed).swaps_shirt_colors(&changed));
    }

    #[test]
    fn event_roster_uses_the_home_slot_without_clustering() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        d.set_mode(MatchMode::Event);
        d.select(&s, Slot::Event, Some(id(&s, "Oslo Half Marathon")));
        let roster = d.roster_to_save(None, Path::new("/tmp/event"), &s);
        assert_eq!(roster.mode, Some(MatchMode::Event));
        assert_eq!(roster.home_team_id, Some(id(&s, "Oslo Half Marathon")));
        assert!(roster.away_team_id.is_none() && roster.cluster_mapping_confirmed && !roster.cluster_flipped);
        assert_eq!(match_label(&roster), "Oslo Half Marathon");
        let reopened = MatchSetupDraft::from_roster(Some(&roster), &s);
        assert_eq!(reopened.event_id, roster.home_team_id);
    }

    #[test]
    fn picker_search_highlight_and_pick() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        d.open_picker(&s, Slot::Home);
        assert_eq!(d.picker.as_ref().unwrap().1.highlighted, Some(id(&s, "Brann")));
        d.move_picker_highlight(&s, 1);
        assert_eq!(d.picker.as_ref().unwrap().1.highlighted, Some(id(&s, "Molde")));
        d.set_picker_query(&s, "handball".into());
        assert_eq!(d.picker.as_ref().unwrap().1.highlighted, Some(id(&s, "Kolstad")));
        assert!(d.pick_highlighted(&s));
        assert!(d.picker.is_none());
        assert_eq!(d.home_id, Some(id(&s, "Kolstad")));
    }

    #[test]
    fn match_labels_follow_swiftui() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        d.select(&s, Slot::Away, Some(id(&s, "Molde")));
        let folder = Path::new("/tmp/m");
        assert_eq!(match_label(&d.roster_to_save(None, folder, &s)), "Molde");
        d.select(&s, Slot::Home, Some(id(&s, "Brann")));
        assert_eq!(match_label(&d.roster_to_save(None, folder, &s)), "Brann vs Molde");
    }
}
