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

    /// Kit colour a new team starts with (`MatchSetupTeamSlot.defaultKitColor`).
    pub fn default_kit_color(self) -> KitColor {
        let rgb = match self {
            Slot::Home => [0.2, 0.4, 0.9],
            Slot::Away => [0.85, 0.2, 0.2],
            Slot::Event => [0.2, 0.6, 0.5],
        };
        KitColor::from_rgb(rgb)
    }

    /// The inline creator's heading (`editorTitle`).
    pub fn editor_title(self) -> &'static str {
        match self {
            Slot::Home => "New Home Team",
            Slot::Away => "New Away Team",
            Slot::Event => "New Event Startlist",
        }
    }

    pub fn save_button_title(self) -> &'static str {
        match self {
            Slot::Home => "Save & Use as Home",
            Slot::Away => "Save & Use as Away",
            Slot::Event => "Save & Use Startlist",
        }
    }

    pub fn name_placeholder(self) -> &'static str {
        match self {
            Slot::Home => "e.g. Home FC",
            Slot::Away => "e.g. Away United",
            Slot::Event => "e.g. Oslo Half Marathon",
        }
    }
}

/// The inline "New…" creator in a slot card (SwiftUI `InlineMatchTeamDraft`). Nothing is
/// written until its Save button; then the team goes to the library and into the slot.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineTeamDraft {
    pub slot: Slot,
    pub name: String,
    pub sport: TeamSport,
    pub tagging_key: String,
    pub primary_color: KitColor,
    pub roster_text: String,
    /// Comma- or line-separated coach names; the first becomes head coach.
    pub staff_text: String,
    pub error: Option<String>,
}

/// What the creator shows next to "Tagging key (optional)".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaggingKeyPreview {
    None,
    /// e.g. "@vg7".
    Example(String),
    /// The orange "2–4 letters" warning.
    Invalid,
}

impl InlineTeamDraft {
    pub fn new(slot: Slot, sport: TeamSport) -> Self {
        Self {
            slot,
            name: String::new(),
            sport,
            tagging_key: String::new(),
            primary_color: slot.default_kit_color(),
            roster_text: String::new(),
            staff_text: String::new(),
            error: None,
        }
    }

    pub fn trimmed_name(&self) -> &str {
        self.name.trim()
    }

    pub fn can_save(&self) -> bool {
        !self.trimmed_name().is_empty()
    }

    /// Players parsed from the roster text (`RosterTextImporter.merge(text, into: [])`).
    pub fn parsed_roster(&self) -> Vec<crate::teams::TeamMember> {
        let mut scratch = Team::new_blank("");
        scratch.merge_roster_text(&self.roster_text);
        scratch.members
    }

    pub fn parsed_staff(&self) -> Vec<crate::teams::TeamStaffMember> {
        use crate::teams::TeamStaffMember;
        self.staff_text
            .split([',', '\n', '\r'])
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .enumerate()
            .map(|(i, name)| {
                let role = if i == 0 {
                    TeamStaffMember::HEAD_COACH_ROLE
                } else {
                    TeamStaffMember::DEFAULT_ROLE
                };
                TeamStaffMember::new(name, role)
            })
            .collect()
    }

    /// "12 players" / "1 athlete".
    pub fn parsed_count_text(&self) -> String {
        let count = self.parsed_roster().len();
        match (self.slot == Slot::Event, count) {
            (true, 1) => tr!("1 athlete").to_string(),
            (true, _) => tr!("%lld athletes", count),
            (false, 1) => tr!("1 player").to_string(),
            (false, _) => tr!("%lld players", count),
        }
    }

    pub fn tagging_key_preview(&self) -> TaggingKeyPreview {
        if let Some(key) = crate::teams::sanitized_tagging_key(&self.tagging_key) {
            TaggingKeyPreview::Example(format!("@{key}7"))
        } else if self.tagging_key.trim().is_empty() {
            TaggingKeyPreview::None
        } else {
            TaggingKeyPreview::Invalid
        }
    }

    /// Merges an imported text file into the roster text. `false` when it had no valid rows.
    pub fn merge_imported_text(&mut self, text: &str) -> bool {
        let mut incoming = Team::new_blank("");
        incoming.merge_roster_text(text);
        if incoming.members.is_empty() {
            return false;
        }
        let mut merged = Team::new_blank("");
        merged.members = self.parsed_roster();
        merged.merge_roster_text(text);
        self.roster_text = merged
            .members
            .iter()
            .map(|m| format!("{} {}", m.number, m.name))
            .collect::<Vec<_>>()
            .join("\n");
        true
    }

    /// The team to save (`makeTeam`).
    pub fn make_team(&self) -> Team {
        let mut team = Team::new_blank(self.trimmed_name());
        team.primary_color = self.primary_color;
        team.sport = Some(self.sport);
        team.tagging_key = crate::teams::sanitized_tagging_key(&self.tagging_key);
        team.members = self.parsed_roster();
        team.staff = self.parsed_staff();
        team
    }

    pub fn save_error(&self, cause: &str) -> String {
        if self.slot == Slot::Event {
            tr!("Couldn't save startlist. %@", cause)
        } else {
            tr!("Couldn't save team. %@", cause)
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
    /// The open inline "New…" creator, if any.
    pub creator: Option<InlineTeamDraft>,
}

impl MatchSetupDraft {
    /// Open the sheet on a folder's saved setup: ids no longer in the library are dropped, and a
    /// saved swap is kept only while both kit colours are the ones it was made for (MSV:494-518).
    #[cfg_attr(not(test), allow(dead_code))] // The app opens through `from_roster_in_mode`.
    pub fn from_roster(roster: Option<&MatchRoster>, store: &TeamStore) -> Self {
        Self::from_roster_in_mode(roster, store, None)
    }

    /// [`Self::from_roster`], opening on `initial_mode` instead of the saved one (SwiftUI
    /// `MatchSetupView.initialMode`, PR #189: the match row's "Start list for athletes…" opens
    /// it in event mode, with the creator open when the library has no start list yet).
    pub fn from_roster_in_mode(roster: Option<&MatchRoster>, store: &TeamStore, initial_mode: Option<MatchMode>) -> Self {
        let valid = |id: &Option<String>| id.clone().filter(|id| store.team(id).is_some());
        let mut draft = MatchSetupDraft {
            mode: initial_mode.unwrap_or_else(|| roster.map(|r| r.effective_mode()).unwrap_or_default()),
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
        // First-time guidance: with an empty library the creator opens right away.
        if store.teams.is_empty() {
            draft.start_creating(store, draft.first_slot());
        } else if initial_mode == Some(MatchMode::Event)
            && draft.event_id.is_none()
            && draft.creator.is_none()
            && !store.teams.iter().any(|t| !t.effective_sport().is_team_sport())
        {
            // Asked for a start list and there is none yet: open the creator for one.
            draft.start_creating(store, Slot::Event);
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
    /// has startlists, and vice versa. An open creator follows the mode, keeping what was typed;
    /// with an empty library the creator opens.
    pub fn set_mode(&mut self, store: &TeamStore, mode: MatchMode) {
        if self.mode != mode {
            self.mode = mode;
            self.sport_filter = None;
            self.picker = None;
            let target = self.first_slot();
            if self.creator.is_some() {
                self.retarget_creator(store, target);
            } else if store.teams.is_empty() {
                self.start_creating(store, target);
            }
        }
    }

    /// Home in a team match, the startlist in an event.
    pub fn first_slot(&self) -> Slot {
        if self.mode == MatchMode::Team { Slot::Home } else { Slot::Event }
    }

    /// Sport a new team starts with: the opponent's, else the filter's (`defaultDraftSport`).
    pub fn default_draft_sport(&self, store: &TeamStore, slot: Slot) -> TeamSport {
        let opponent = |other: Slot| self.selected_team(store, other).map(|t| t.effective_sport());
        match slot {
            Slot::Home => opponent(Slot::Away)
                .or(self.sport_filter)
                .unwrap_or(TeamSport::Football),
            Slot::Away => opponent(Slot::Home)
                .or(self.sport_filter)
                .unwrap_or(TeamSport::Football),
            Slot::Event => self.sport_filter.unwrap_or(TeamSport::Athletics),
        }
    }

    /// Opens a fresh creator in `slot` ("New…").
    pub fn start_creating(&mut self, store: &TeamStore, slot: Slot) {
        self.picker = None;
        self.creator = Some(InlineTeamDraft::new(slot, self.default_draft_sport(store, slot)));
    }

    /// Moves the open creator to `slot`, keeping the typed name and roster.
    pub fn retarget_creator(&mut self, store: &TeamStore, slot: Slot) {
        let sport = self.default_draft_sport(store, slot);
        if let Some(creator) = self.creator.as_mut() {
            creator.error = None;
            creator.sport = sport;
            creator.primary_color = slot.default_kit_color();
            creator.slot = slot;
        }
    }

    pub fn creating_in(&self, slot: Slot) -> bool {
        self.creator.as_ref().is_some_and(|c| c.slot == slot)
    }

    /// After the creator's team was saved to the library: put it in its slot and close.
    pub fn finish_creating(&mut self, store: &TeamStore, team_id: &str) {
        let Some(creator) = self.creator.take() else { return };
        match creator.slot {
            Slot::Home => self.select(store, Slot::Home, Some(team_id.to_string())),
            Slot::Away => {
                self.away_id = Some(team_id.to_string());
                if self.home_id.as_deref().is_some_and(|h| ids_match(h, team_id)) {
                    self.home_id = None;
                }
            }
            Slot::Event => self.event_id = Some(team_id.to_string()),
        }
    }

    /// After the nested Teams library closes (`handleTeamsLibraryDismissed`): forget deleted
    /// teams, put a single newly added team into an empty compatible slot, or open the creator
    /// when the library is now empty.
    pub fn library_dismissed(&mut self, store: &TeamStore, ids_before: &[String]) {
        for id in [&mut self.home_id, &mut self.away_id, &mut self.event_id] {
            if id.as_deref().is_some_and(|i| store.team(i).is_none()) {
                *id = None;
            }
        }
        self.kit_edits.retain(|id, _| store.team(id).is_some());
        let added: Vec<&Team> = store
            .teams
            .iter()
            .filter(|t| !ids_before.iter().any(|b| ids_match(b, &t.id)))
            .collect();
        if let [new_team] = added.as_slice() {
            let compatible = |slot: Slot| {
                self.selected_team(store, slot)
                    .is_none_or(|t| match_team_filter::are_compatible(t, new_team))
            };
            match self.mode {
                MatchMode::Team => {
                    if self.home_id.is_none() {
                        if compatible(Slot::Away) {
                            self.home_id = Some(new_team.id.clone());
                        }
                    } else if self.away_id.is_none()
                        && !self.home_id.as_deref().is_some_and(|h| ids_match(h, &new_team.id))
                        && compatible(Slot::Home)
                    {
                        self.away_id = Some(new_team.id.clone());
                    }
                }
                MatchMode::Event => {
                    if self.event_id.is_none() {
                        self.event_id = Some(new_team.id.clone());
                    }
                }
            }
            self.creator = None;
        } else if store.teams.is_empty() && self.creator.is_none() {
            self.start_creating(store, self.first_slot());
        }
    }

    fn valid(&self, store: &TeamStore, slot: Slot) -> Option<String> {
        self.selection(slot)
            .filter(|id| store.team(id).is_some())
            .map(str::to_string)
    }

    /// Whether Save & Resolve is enabled (MSV `canSave`): never while a creator is open.
    pub fn can_save(&self, store: &TeamStore, has_folder: bool) -> bool {
        if !has_folder || self.creator.is_some() {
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
        if self.creator.is_some() {
            return Some(if team {
                "Save the new team above first, or cancel."
            } else {
                "Save the new startlist above first, or cancel."
            });
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// SwiftUI `MatchSetupView.initialMode` (PR #189).
    #[test]
    fn opening_in_event_mode_starts_a_start_list_when_there_is_none() {
        let mut store = TeamStore::default();
        let mut handball = Team::new_blank("Norge");
        handball.sport = Some(TeamSport::Handball);
        store.teams.push(handball);
        let draft = MatchSetupDraft::from_roster_in_mode(None, &store, Some(MatchMode::Event));
        assert_eq!(draft.mode, MatchMode::Event);
        assert_eq!(draft.creator.as_ref().map(|c| c.slot), Some(Slot::Event));

        let mut marathon = Team::new_blank("Oslo Marathon");
        marathon.sport = Some(TeamSport::Athletics);
        store.teams.push(marathon);
        let draft = MatchSetupDraft::from_roster_in_mode(None, &store, Some(MatchMode::Event));
        assert_eq!(draft.mode, MatchMode::Event);
        assert!(draft.creator.is_none());
        assert_eq!(MatchSetupDraft::from_roster(None, &store).mode, MatchMode::Team);
    }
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
        d.set_mode(&s, MatchMode::Event);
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
        d.set_mode(&s, MatchMode::Event);
        d.select(&s, Slot::Event, Some(id(&s, "Oslo Half Marathon")));
        let roster = d.roster_to_save(None, Path::new("/tmp/event"), &s);
        assert_eq!(roster.mode, Some(MatchMode::Event));
        assert_eq!(roster.home_team_id, Some(id(&s, "Oslo Half Marathon")));
        assert!(roster.away_team_id.is_none() && roster.cluster_mapping_confirmed && !roster.cluster_flipped);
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
    fn creator_starts_from_the_opponents_sport_and_slot_colour() {
        let s = store();
        let mut d = MatchSetupDraft::default();
        d.select(&s, Slot::Away, Some(id(&s, "Kolstad")));
        d.start_creating(&s, Slot::Home);
        let c = d.creator.as_ref().unwrap();
        assert_eq!(c.sport, s.team(&id(&s, "Kolstad")).unwrap().effective_sport());
        assert_eq!(c.primary_color, Slot::Home.default_kit_color());
        assert!(d.creating_in(Slot::Home));
        // An open creator blocks Save & Resolve and says why.
        assert!(!d.can_save(&s, true));
        assert_eq!(
            d.save_disabled_hint(&s, true),
            Some("Save the new team above first, or cancel.")
        );

        d.creator.as_mut().unwrap().name = "Typed".into();
        d.set_mode(&s, MatchMode::Event);
        let c = d.creator.as_ref().unwrap();
        assert_eq!((c.slot, c.sport, c.name.as_str()), (Slot::Event, TeamSport::Athletics, "Typed"));
        assert_eq!(c.primary_color, Slot::Event.default_kit_color());

        d.set_mode(&s, MatchMode::Team);
        d.away_id = None;
        d.sport_filter = Some(TeamSport::Handball);
        d.start_creating(&s, Slot::Away);
        assert_eq!(d.creator.as_ref().unwrap().sport, TeamSport::Handball);
    }

    #[test]
    fn creator_parses_roster_coaches_and_tagging_key() {
        let mut c = InlineTeamDraft::new(Slot::Home, TeamSport::Football);
        assert!(!c.can_save());
        c.name = "  Brann ".into();
        assert!(c.can_save());
        c.roster_text = "9 Erling Haaland\n10 Martin Ødegaard\nnot a row".into();
        c.staff_text = "Kari Trener, Per Assistent\nOla Keeper , ".into();
        c.tagging_key = "B".into();
        assert_eq!(c.tagging_key_preview(), TaggingKeyPreview::Invalid);
        c.tagging_key = " VG ".into();
        assert_eq!(c.tagging_key_preview(), TaggingKeyPreview::Example("@vg7".into()));
        assert_eq!(c.parsed_count_text(), "2 players");

        let team = c.make_team();
        assert_eq!(team.name, "Brann");
        assert_eq!(team.tagging_key.as_deref(), Some("vg"));
        assert_eq!(team.sport, Some(TeamSport::Football));
        assert_eq!(team.members.len(), 2);
        let staff: Vec<(&str, &str)> = team
            .staff
            .iter()
            .map(|m| (m.name.as_str(), m.role.as_str()))
            .collect();
        assert_eq!(
            staff,
            [("Kari Trener", "Head coach"), ("Per Assistent", "Coach"), ("Ola Keeper", "Coach")]
        );

        assert!(!c.merge_imported_text("nothing here"));
        assert!(c.merge_imported_text("10 Martin Odegaard\n11 Alexander Sørloth"));
        assert_eq!(c.roster_text, "9 Erling Haaland\n10 Martin Odegaard\n11 Alexander Sørloth");
        let mut event = InlineTeamDraft::new(Slot::Event, TeamSport::Athletics);
        event.roster_text = "101 Jakob Ingebrigtsen".into();
        assert_eq!(event.parsed_count_text(), "1 athlete");
        assert_eq!(event.save_error("Disk full."), "Couldn't save startlist. Disk full.");
    }

    #[test]
    fn saved_creator_team_lands_in_its_slot() {
        let mut s = store();
        let mut d = MatchSetupDraft::default();
        d.home_id = Some(id(&s, "Brann"));
        d.start_creating(&s, Slot::Away);
        d.creator.as_mut().unwrap().name = "Viking".into();
        let new_id = s.upsert_team(d.creator.as_ref().unwrap().make_team());
        d.finish_creating(&s, &new_id);
        assert!(d.creator.is_none());
        assert_eq!(d.away_id.as_deref(), Some(new_id.as_str()));
        assert_eq!(d.home_id, Some(id(&s, "Brann")));
    }

    #[test]
    fn closing_the_library_prunes_and_fills_an_empty_slot() {
        let mut s = store();
        let before: Vec<String> = s.teams.iter().map(|t| t.id.clone()).collect();
        let mut d = MatchSetupDraft::default();
        d.home_id = Some(id(&s, "Brann"));
        d.away_id = Some("deleted".into());
        d.start_creating(&s, Slot::Away);
        let mut viking = Team::new_blank("Viking");
        viking.sport = Some(TeamSport::Football);
        let viking_id = s.upsert_team(viking);
        d.library_dismissed(&s, &before);
        assert_eq!(d.away_id.as_deref(), Some(viking_id.as_str()));
        assert!(d.creator.is_none());

        // A team from another sport isn't put next to an incompatible opponent.
        let before: Vec<String> = s.teams.iter().map(|t| t.id.clone()).collect();
        d.away_id = None;
        let mut hb = Team::new_blank("Elverum");
        hb.sport = Some(TeamSport::Handball);
        s.upsert_team(hb);
        d.library_dismissed(&s, &before);
        assert_eq!(d.away_id, None);

        // An emptied library opens the creator.
        let empty = TeamStore::default();
        let mut d = MatchSetupDraft::default();
        d.library_dismissed(&empty, &before);
        assert!(d.creating_in(Slot::Home));
        assert!(MatchSetupDraft::from_roster(None, &empty).creating_in(Slot::Home));
    }
}
