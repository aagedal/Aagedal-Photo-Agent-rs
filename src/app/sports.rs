//! Sports state for the open folder: its match setup (SwiftUI `MatchRoster`) and, later, the
//! jersey scan. Kept in one sub-struct so the sports engine touches `PhotoApp` in one place.

use super::*;
use crate::match_roster::{self, MatchRoster};
use crate::teams::Team;

#[derive(Default)]
pub(crate) struct SportsState {
    /// The open folder's match setup, from its own `.face_data/match_roster.json`, its parent
    /// shoot folder's (RAW/JPEG subfolders), or derived in memory from a linked mission.
    pub(crate) match_roster: Option<MatchRoster>,
    /// The folder whose `match_roster.json` holds [`Self::match_roster`] (where saves go).
    /// `None` while the roster is only derived in memory.
    pub(crate) match_roster_owner: Option<PathBuf>,
}

impl PhotoApp {
    /// Load the match setup for `dir` the way SwiftUI resolves it. Snapshots refresh from the
    /// live Teams library in memory; the file is only rewritten when the photographer saves.
    pub(super) fn load_folder_match_roster(&mut self, dir: &Path) {
        self.sports.match_roster = None;
        self.sports.match_roster_owner = None;
        if let Some((mut roster, owner)) = match_roster::load_for_folder(dir, &self.team_store) {
            roster.refresh_snapshots(&self.team_store);
            self.sports.match_roster = Some(roster);
            self.sports.match_roster_owner = Some(owner);
            return;
        }
        // A folder linked to a mission with attached teams resolves names from them until a
        // match setup is saved (SwiftUI seeds match_roster.json when the mission is linked).
        let team_ids = self
            .active_folder_mission_context
            .as_ref()
            .and_then(|c| self.mission_store.mission(&c.mission_id))
            .map(|m| m.match_team_ids.clone())
            .unwrap_or_default();
        self.sports.match_roster = MatchRoster::seeded(dir, &self.team_store, &team_ids);
    }

    /// Persist `roster` as the open folder's match setup (or its owning shoot folder's).
    /// Reports SwiftUI's message when the folder cannot be written.
    pub(super) fn save_folder_match_roster(&mut self, roster: MatchRoster) -> bool {
        let Some(folder) = self
            .sports
            .match_roster_owner
            .clone()
            .or_else(|| self.current_dir.clone())
        else {
            return false;
        };
        match match_roster::save(&folder, &roster) {
            Ok(saved) => {
                self.sports.match_roster = Some(saved);
                self.sports.match_roster_owner = Some(folder);
                true
            }
            Err(e) => {
                self.sports.match_roster = Some(roster);
                self.status_message = format!(
                    "The match setup for this folder couldn't be saved, so it will be gone when you reopen the folder. {e}"
                );
                false
            }
        }
    }

    /// Seed `folder`'s match setup from a mission's attached teams, like SwiftUI does when a
    /// mission is linked to a folder or a shoot is ingested into it.
    pub(super) fn seed_match_roster_from_mission(&mut self, folder: &Path, team_ids: &[String]) {
        let Some(roster) = MatchRoster::seeded(folder, &self.team_store, team_ids) else {
            return;
        };
        let is_open_folder = self.current_dir.as_deref() == Some(folder);
        match match_roster::save(folder, &roster) {
            Ok(saved) if is_open_folder => {
                self.sports.match_roster = Some(saved);
                self.sports.match_roster_owner = Some(folder.to_path_buf());
            }
            Ok(_) => {}
            Err(e) => eprintln!("Could not save match setup for {}: {e}", folder.display()),
        }
    }
}

// -----------------------------------------------------------------------------
// Match Setup card (Teams drawer). Labels follow SwiftUI's MatchSetupView; the full sheet with
// inline team creation and kit-colour checks is a later UI step.
// -----------------------------------------------------------------------------

impl PhotoApp {
    /// The open folder's setup being edited, created on first use.
    fn match_roster_draft(&mut self) -> Option<&mut MatchRoster> {
        let dir = self.current_dir.clone()?;
        Some(self.sports.match_roster.get_or_insert_with(|| MatchRoster::new(&dir)))
    }

    /// Cycle a slot through the teams SwiftUI would offer it (same sport as the opponent, never
    /// the opponent itself), then back to none.
    fn cycle_match_slot(&mut self, side: crate::match_roster::TeamSide) {
        use crate::match_roster::match_team_filter;
        let teams = self.team_store.teams.clone();
        let Some(roster) = self.match_roster_draft() else { return };
        let current = roster.team(side).map(|t| t.id.clone());
        let opponent = match roster.effective_mode() {
            crate::match_roster::MatchMode::Event => None,
            crate::match_roster::MatchMode::Team => roster.team(side.opposite()).cloned(),
        };
        let options: Vec<Team> =
            match_team_filter::options(&teams, None, opponent.as_ref(), current.as_deref())
                .into_iter()
                .cloned()
                .collect();
        let next = match current {
            None => options.first(),
            Some(cur) => options
                .iter()
                .position(|t| t.id == cur)
                .and_then(|i| options.get(i + 1)),
        };
        roster.set_team(side, next);
    }

    pub(super) fn render_match_setup_card(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::match_roster::{MatchMode, TeamSide};
        let roster = self.sports.match_roster.clone();
        let mode = roster.as_ref().map(|r| r.effective_mode()).unwrap_or_default();
        let has_folder = self.current_dir.is_some();
        let segment = |id: &'static str, label: &'static str, target: MatchMode| {
            let active = mode == target;
            div()
                .id(id)
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .bg(rgb(if active { 0x253858 } else { 0x282c38 }))
                .text_size(px(10.5))
                .text_color(rgb(if active { 0x93c5fd } else { TEXT_SECONDARY }))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(r) = app.match_roster_draft() {
                        r.mode = Some(target);
                    }
                    cx.notify();
                }))
                .child(label)
        };
        let slot = |id: &'static str, title: &'static str, side: TeamSide| {
            let team = roster.as_ref().and_then(|r| r.team(side)).cloned();
            let prefix = match (mode, side) {
                (MatchMode::Event, _) => "b",
                (MatchMode::Team, TeamSide::Home) => "h",
                (MatchMode::Team, TeamSide::Away) => "a",
            };
            let detail = team.as_ref().map(|t| {
                let n = t.members.iter().filter(|m| m.number_value().is_some()).count();
                let noun = if mode == MatchMode::Event { "athlete" } else { "player" };
                let key = t.effective_tagging_key().unwrap_or_else(|| prefix.to_string());
                format!("{n} {noun}{} · @{key}#", if n == 1 { "" } else { "s" })
            });
            div()
                .id(id)
                .flex_1()
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .flex()
                .flex_col()
                .cursor_pointer()
                .tooltip(make_tooltip("Click to pick the next team"))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.cycle_match_slot(side);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(format!(
                            "{title}: {}",
                            team.as_ref().map(|t| t.display_name().to_string()).unwrap_or_else(|| {
                                if mode == MatchMode::Event {
                                    "No startlist selected.".to_string()
                                } else {
                                    format!("No {} team selected yet.", title.to_lowercase())
                                }
                            })
                        )),
                )
                .when_some(detail, |d, text| {
                    d.child(div().text_size(px(9.5)).text_color(rgb(TEXT_SECONDARY)).child(text))
                })
        };
        let both = roster.as_ref().is_some_and(|r| r.has_both_teams()) && mode == MatchMode::Team;
        let swapped = roster.as_ref().is_some_and(|r| r.swaps_shirt_colors());
        div()
            .p_2()
            .rounded_md()
            .bg(rgb(0x1f222a))
            .border_1()
            .border_color(rgb(0x2f3442))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0x93c5fd))
                            .child("Match Setup"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(segment("ms-mode-team", "Team match", MatchMode::Team))
                            .child(segment("ms-mode-event", "Individual event", MatchMode::Event)),
                    ),
            )
            .child(
                div().text_size(px(10.0)).text_color(rgb(TEXT_SECONDARY)).child(
                    if mode == MatchMode::Team {
                        "Two teams that may share a number, told apart by kit colour."
                    } else {
                        "One startlist — each bib number maps directly to an athlete, no team colour."
                    },
                ),
            )
            .when(!has_folder, |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child("Open a folder to set up its match."),
                )
            })
            .when(has_folder, |d| {
                d.child(if mode == MatchMode::Team {
                    div()
                        .flex()
                        .gap_1p5()
                        .child(slot("ms-slot-home", "Home", TeamSide::Home))
                        .child(slot("ms-slot-away", "Away", TeamSide::Away))
                        .into_any_element()
                } else {
                    slot("ms-slot-event", "Athletes", TeamSide::Home).into_any_element()
                })
                .when(both, |d| {
                    d.child(
                        div()
                            .id("ms-swap-shirts")
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(if swapped { 0x253858 } else { 0x282c38 }))
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip(
                                "Use this if the shirts found in your photos are shown under the wrong team",
                            ))
                            .on_click(cx.listener(|app, _, _, cx| {
                                if let Some(r) = app.match_roster_draft() {
                                    let flip = !r.swaps_shirt_colors();
                                    r.cluster_flipped = flip;
                                    r.cluster_mapping_confirmed = true;
                                }
                                cx.notify();
                            }))
                            .child(if swapped { "⇄ Swap Shirt Colours (swapped)" } else { "⇄ Swap Shirt Colours" }),
                    )
                })
                .child(
                    div()
                        .id("ms-save-resolve")
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x253858))
                        .hover(|s| s.bg(rgb(0x2f4870)))
                        .text_xs()
                        .text_color(rgb(0x93c5fd))
                        .flex()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(roster) = app.sports.match_roster.clone() {
                                if app.save_folder_match_roster(roster) {
                                    app.status_message = "Saved the match setup for this folder".to_string();
                                }
                            }
                            cx.notify();
                        }))
                        .child("Save & Resolve"),
                )
            })
            .into_any_element()
    }
}
