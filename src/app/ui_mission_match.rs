//! The mission editor's "Optional Match / Event Roster" section (S18; SwiftUI
//! `MissionEditorPanelView.peopleAndMatchCard`, `matchModeSelection`, `homeTeamBinding`,
//! `awayTeamBinding`, `missionTeam` and `teamPicker` @ 8fce56c6).
//!
//! Choosing a team stores the library team's current state as the mission's snapshot; a team
//! deleted from the library still shows (and seeds) from its snapshot. Switching to Event
//! Startlist clears the away side. Linked folders pick the change up through the store's
//! linked-folder sync ([`crate::mission_match_seed`]).
//!
//! Not ported: typing to search the team list (SwiftUI's picker has a search field).

use super::*;
use super::ui_match_setup::team_picker_label;
use crate::match_roster::match_team_filter;
use crate::match_roster::{MatchMode, TeamSide};
use crate::mission_compat::MissionMatchConfiguration;
use crate::teams::Team;
use gpui::{AnyElement, Div, Stateful, anchored, deferred};

/// One of the section's pop-ups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MissionMatchPopover {
    Mode,
    Team(TeamSide),
}

/// Which pop-up is open. A click outside closes it; `closed` remembers that for a moment so
/// the same click landing on the pop-up's own button doesn't reopen it.
#[derive(Debug, Default)]
pub(crate) struct MissionMatchPopoverState {
    open: Option<MissionMatchPopover>,
    closed: Option<(MissionMatchPopover, std::time::Instant)>,
}

fn mode_label(mode: Option<MatchMode>) -> &'static str {
    match mode {
        None => "None",
        Some(MatchMode::Team) => "Two-Team Match",
        Some(MatchMode::Event) => "Event Startlist",
    }
}

/// SwiftUI `missionTeam`: the library's team, or the copy saved with the mission when the team
/// has since been deleted.
fn mission_team(config: &MissionMatchConfiguration, side: TeamSide, library: &[Team]) -> Option<Team> {
    let id = match side {
        TeamSide::Home => config.home_team_id.as_deref(),
        TeamSide::Away => config.away_team_id.as_deref(),
    }?;
    library
        .iter()
        .find(|t| crate::teams::ids_match(&t.id, id))
        .cloned()
        .or_else(|| config.team(side).filter(|t| crate::teams::ids_match(&t.id, id)))
}

fn popup_list_base() -> Div {
    div()
        .mt_1()
        .rounded(px(8.0))
        .bg(rgb(0x2c2c33))
        .border_1()
        .border_color(rgb(0x44444e))
        .shadow_lg()
        .p(px(6.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn popup_row(id: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.into()))
        .h(px(28.0))
        .px_2()
        .rounded(px(5.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0x3b82f626)))
}

fn field_button(id: impl Into<SharedString>, open: bool) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.into()))
        .h(px(24.0))
        .px_2()
        .rounded(px(5.0))
        .bg(rgb(0x34343c))
        .border_1()
        .border_color(rgb(if open { ACCENT_BLUE } else { 0x44444e }))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0x3e3e48)))
}

fn note(text: &'static str) -> Div {
    div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child(text)
}

impl PhotoApp {
    /// The section under the mission's prioritized people.
    pub(super) fn render_mission_match_section(&self, mission: &PlannedMission, cx: &mut Context<Self>) -> AnyElement {
        let config = mission.match_configuration.as_ref();
        let mode = config.map(|c| c.mode);
        let mode_open = self.mission_match_popover.open == Some(MissionMatchPopover::Mode);
        let mission_id = mission.id.clone();

        let mut mode_field = div().flex().flex_col().w(px(150.0)).child(
            field_button("m-match-mode", mode_open)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.toggle_mission_match_popover(MissionMatchPopover::Mode);
                    cx.notify();
                }))
                .child(div().flex_1().text_size(px(11.0)).text_color(rgb(TEXT_PRIMARY)).child(mode_label(mode)))
                .child(div().text_size(px(9.0)).text_color(rgb(TEXT_SECONDARY)).child("⌃⌄")),
        );
        if mode_open {
            let rows: Vec<AnyElement> = [None, Some(MatchMode::Team), Some(MatchMode::Event)].into_iter().map(|choice| {
                let mid = mission_id.clone();
                popup_row(format!("m-match-mode-{}", mode_label(choice)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.mission_match_popover.open = None;
                        app.set_mission_match_mode(&mid, choice);
                        cx.notify();
                    }))
                    .child(div().flex_1().text_size(px(12.0)).text_color(rgb(TEXT_PRIMARY)).child(mode_label(choice)))
                    .child(div().w(px(12.0)).text_size(px(11.0)).child(if choice == mode { "✓" } else { "" }))
                    .into_any_element()
            }).collect();
            mode_field = mode_field.child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(8.0))
                        .child(self.popup_list(MissionMatchPopover::Mode, cx).w(px(170.0)).children(rows)),
                )
                    .with_priority(1),
            );
        }

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr!("Optional Match / Event Roster")),
            )
            .child(mode_field);

        let library = &self.team_store.teams;
        let body: AnyElement = match config {
            None => note(tr!("Attach a Team Match or Event Startlist to pre-configure jersey/bib recognition.")).into_any_element(),
            Some(_) if library.is_empty() => {
                note(tr!("No teams or startlists saved yet. Create teams in Tools ▸ Teams & Rosters.")).into_any_element()
            }
            Some(config) if config.mode == MatchMode::Team => {
                let home = mission_team(config, TeamSide::Home, library);
                let away = mission_team(config, TeamSide::Away, library);
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.render_mission_team_picker(&mission_id, TeamSide::Home, tr!("Choose home team…"), home.as_ref(), away.as_ref(), cx))
                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child("vs"))
                            .child(self.render_mission_team_picker(&mission_id, TeamSide::Away, tr!("Choose away team…"), away.as_ref(), home.as_ref(), cx)),
                    )
                    .child(note(tr!(
                        "When accepted on ingest, writes `.face_data/match_roster.json` so jersey OCR is ready immediately."
                    )))
                    .into_any_element()
            }
            Some(config) => {
                let startlist = mission_team(config, TeamSide::Home, library);
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(self.render_mission_team_picker(&mission_id, TeamSide::Home, tr!("Choose startlist…"), startlist.as_ref(), None, cx))
                    .child(note(tr!("Bib numbers resolve directly to athlete names after ingest.")))
                    .into_any_element()
            }
        };

        div()
            .pt_1()
            .mt_1()
            .border_t_1()
            .border_color(rgb(0x2e2e36))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// SwiftUI `teamPicker(label:selected:opponent:selection:)`: library teams (plus the
    /// selected team when only its snapshot is left) filtered by `MatchTeamFilter.options`.
    fn render_mission_team_picker(
        &self,
        mission_id: &str,
        side: TeamSide,
        placeholder: &'static str,
        selected: Option<&Team>,
        opponent: Option<&Team>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.mission_match_popover.open == Some(MissionMatchPopover::Team(side));
        let mut button = field_button(format!("m-match-{}", side.raw_value()), open)
            .flex_1()
            .min_w_0()
            .on_click(cx.listener(move |app, _, _, cx| {
                app.toggle_mission_match_popover(MissionMatchPopover::Team(side));
                cx.notify();
            }));
        button = match selected {
            Some(team) => button.child(team_picker_label(team).flex_1()),
            None => button.child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(placeholder),
            ),
        }
        .child(div().text_size(px(9.0)).text_color(rgb(TEXT_SECONDARY)).child("⌃⌄"));

        let mut field = div().flex().flex_col().flex_1().min_w_0().child(button);
        if open {
            let mut available = self.team_store.teams.clone();
            if let Some(sel) = selected
                && !available.iter().any(|t| crate::teams::ids_match(&t.id, &sel.id))
            {
                available.push(sel.clone());
            }
            let current = selected.map(|t| t.id.clone());
            let options = match_team_filter::options(&available, None, opponent, current.as_deref());
            let rows: Vec<AnyElement> = options
                .into_iter()
                .map(|team| {
                    let mid = mission_id.to_string();
                    let tid = team.id.clone();
                    let checked = current.as_deref().is_some_and(|c| crate::teams::ids_match(c, &team.id));
                    popup_row(format!("m-match-pick-{}-{}", side.raw_value(), team.id))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.mission_match_popover.open = None;
                            app.set_mission_match_team(&mid, side, Some(&tid));
                            cx.notify();
                        }))
                        .child(team_picker_label(team).flex_1())
                        .when(!team.members.is_empty(), |d| {
                            d.child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(team.members.len().to_string()))
                        })
                        .child(div().w(px(12.0)).text_size(px(11.0)).child(if checked { "✓" } else { "" }))
                        .into_any_element()
                })
                .collect();
            let empty = rows.is_empty();
            let list_height = (rows.len() as f32 * 29.0 + 12.0).min(300.0);
            let mut list = self.popup_list(MissionMatchPopover::Team(side), cx).w(px(300.0));
            list = if empty {
                list.child(
                    div()
                        .min_h(px(60.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!("No teams to choose from")),
                )
            } else {
                list.child(
                    div()
                        .id(ElementId::Name(format!("m-match-list-{}", side.raw_value()).into()))
                        .h(px(list_height))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .children(rows),
                )
            };
            if current.is_some() {
                let mid = mission_id.to_string();
                list = list.child(div().h(px(1.0)).bg(rgb(0x44444e))).child(
                    popup_row(format!("m-match-clear-{}", side.raw_value()))
                        .text_size(px(12.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.mission_match_popover.open = None;
                            app.set_mission_match_team(&mid, side, None);
                            cx.notify();
                        }))
                        .child(tr!("Clear Selection")),
                );
            }
            field = field.child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(list)).with_priority(1));
        }
        field.into_any_element()
    }

    fn popup_list(&self, popover: MissionMatchPopover, cx: &mut Context<Self>) -> Div {
        popup_list_base().on_mouse_down_out(cx.listener(move |app, _, _, cx| {
            let state = &mut app.mission_match_popover;
            if state.open == Some(popover) {
                state.open = None;
                state.closed = Some((popover, std::time::Instant::now()));
                cx.notify();
            }
        }))
    }

    fn toggle_mission_match_popover(&mut self, popover: MissionMatchPopover) {
        let state = &mut self.mission_match_popover;
        let just_closed = state
            .closed
            .take()
            .is_some_and(|(p, at)| p == popover && at.elapsed() < std::time::Duration::from_millis(400));
        state.open = if just_closed || state.open == Some(popover) { None } else { Some(popover) };
    }

    /// Applies an edit to the mission's match setup, keeps `match_team_ids` derived from it,
    /// and saves (which schedules the linked-folder sync).
    fn edit_mission_match(&mut self, mission_id: &str, edit: impl FnOnce(&mut Option<MissionMatchConfiguration>)) {
        let Some(m) = self.mission_store.mission_mut(mission_id) else {
            return;
        };
        let before = m.match_configuration.clone();
        edit(&mut m.match_configuration);
        if m.match_configuration == before {
            return;
        }
        m.match_team_ids = m.match_configuration.as_ref().map(MissionMatchConfiguration::team_ids).unwrap_or_default();
        self.mission_store.touch_and_sync_mission(mission_id);
        save_mission_store(&self.mission_store);
        if let Some(cur) = self.current_dir.clone() {
            self.refresh_active_folder_mission_context(&cur);
        }
    }

    /// SwiftUI `matchModeSelection`.
    pub(super) fn set_mission_match_mode(&mut self, mission_id: &str, mode: Option<MatchMode>) {
        self.edit_mission_match(mission_id, |config| match mode {
            None => *config = None,
            Some(mode) => {
                let c = config.get_or_insert_with(|| MissionMatchConfiguration::new(mode));
                c.mode = mode;
                if mode == MatchMode::Event {
                    c.away_team_id = None;
                    c.away_team_snapshot = None;
                }
            }
        });
    }

    /// SwiftUI `homeTeamBinding` / `awayTeamBinding`: the id plus a fresh snapshot of the
    /// library team (none when the team is no longer in the library).
    pub(super) fn set_mission_match_team(&mut self, mission_id: &str, side: TeamSide, team_id: Option<&str>) {
        let library_team = team_id.and_then(|id| self.team_store.team(id)).cloned();
        self.edit_mission_match(mission_id, |config| {
            let Some(c) = config.as_mut() else {
                return;
            };
            match (team_id, library_team) {
                (_, Some(team)) => c.set_team(side, Some(&team)),
                (None, None) => c.set_team(side, None),
                (Some(id), None) => {
                    // Re-picking a deleted team keeps its snapshot (SwiftUI stores the id with
                    // no snapshot; keeping it is what lets the folder still seed).
                    let keep = c.team(side).filter(|t| crate::teams::ids_match(&t.id, id));
                    c.set_team(side, keep.as_ref());
                }
            }
        });
    }
}
