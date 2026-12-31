//! The expanded face view's match row (SwiftUI `MatchTeamPickerRow` and
//! `MatchTeamPickerPopover`, Views/Teams/MatchTeamPickerRow.swift, PR #189): Team 1 (and Team 2
//! for team sports) as buttons that open a searchable quick pick, with the full Match Setup
//! sheet one click away. The rules live in [`crate::match_quick_pick`]; every pick saves the same
//! `MatchRoster` the Match Setup sheet does.

use super::team_emblem_view::{team_badge, team_category_badge};
use super::ui_match_setup::sport_glyph;
use super::ui_review_queue::small_button;
use super::*;
use crate::match_quick_pick::{self as quick, QuickPickChange, QuickPickSlot};
use crate::match_roster::MatchMode;
use crate::teams::{Team, ids_match};
use gpui::{AnyElement, anchored, deferred};

/// The open quick pick (SwiftUI `MatchTeamPickerPopover` state).
#[derive(Debug, Clone, Default)]
pub(crate) struct MatchRowState {
    pub(crate) open: Option<QuickPickSlot>,
    pub(crate) query: String,
    pub(crate) highlighted: usize,
    pub(crate) error: Option<String>,
}

/// One selectable row of the popover, in display order.
#[derive(Debug, Clone, PartialEq)]
enum Row {
    Team(Team),
    Create(String),
    StartList,
    Clear,
}

impl Row {
    fn id(&self) -> String {
        match self {
            Row::Team(t) => format!("mr-team-{}", t.id),
            Row::Create(_) => "mr-create".to_string(),
            Row::StartList => "mr-start-list".to_string(),
            Row::Clear => "mr-clear".to_string(),
        }
    }
}

fn slot_title(slot: QuickPickSlot) -> &'static str {
    match slot {
        QuickPickSlot::Team1 => tr!("Team 1"),
        QuickPickSlot::Team2 => tr!("Team 2"),
    }
}

impl PhotoApp {
    /// The popover's `(teams, start lists)` for the open slot and its search text.
    fn match_row_candidates(&self, slot: QuickPickSlot) -> (Vec<&Team>, Vec<&Team>) {
        quick::candidates(slot, &self.team_store.teams, self.sports.match_roster.as_ref(), &self.sports.match_row.query)
    }

    /// Every selectable row in display order, for arrow-key navigation.
    fn match_row_rows(&self, slot: QuickPickSlot) -> Vec<Row> {
        let (teams, starts) = self.match_row_candidates(slot);
        let query = self.sports.match_row.query.trim().to_string();
        let found: Vec<&Team> = teams.iter().chain(starts.iter()).copied().collect();
        let mut rows: Vec<Row> = found.iter().map(|t| Row::Team((*t).clone())).collect();
        if !query.is_empty() && !quick::has_exact_match(&query, &found) {
            rows.push(Row::Create(query));
        }
        if slot == QuickPickSlot::Team1 {
            rows.push(Row::StartList);
        }
        if quick::team(slot, self.sports.match_roster.as_ref()).is_some() {
            rows.push(Row::Clear);
        }
        rows
    }

    fn open_match_row(&mut self, slot: QuickPickSlot, cx: &mut Context<Self>) {
        self.sports.match_row = MatchRowState { open: Some(slot), ..Default::default() };
        // Typing goes to the popover's search, not a text field behind it.
        self.active_input = None;
        cx.notify();
    }

    pub(crate) fn close_match_row(&mut self, cx: &mut Context<Self>) {
        self.sports.match_row = MatchRowState::default();
        cx.notify();
    }

    /// Keys while the quick pick is open: search text, ↑/↓, Return and Esc. ⌘ and ⌃ chords
    /// pass through. Returns true when the key was used.
    pub(super) fn handle_match_row_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        command: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slot) = self.sports.match_row.open else { return false };
        let count = self.match_row_rows(slot).len();
        match key {
            "escape" => self.close_match_row(cx),
            "enter" => {
                let row = self.match_row_rows(slot).get(self.sports.match_row.highlighted).cloned();
                if let Some(row) = row {
                    self.activate_match_row(slot, row, cx);
                }
            }
            "up" => self.sports.match_row.highlighted = self.sports.match_row.highlighted.saturating_sub(1),
            "down" => {
                self.sports.match_row.highlighted = (self.sports.match_row.highlighted + 1).min(count.saturating_sub(1));
            }
            "backspace" => {
                self.sports.match_row.query.pop();
                self.sports.match_row.highlighted = 0;
            }
            _ => {
                if command {
                    return false;
                }
                let Some(text) = key_char.filter(|t| !t.chars().any(char::is_control)) else {
                    return true;
                };
                self.sports.match_row.query.push_str(text);
                self.sports.match_row.highlighted = 0;
            }
        }
        cx.notify();
        true
    }

    fn activate_match_row(&mut self, slot: QuickPickSlot, row: Row, cx: &mut Context<Self>) {
        let roster = self.sports.match_roster.as_ref();
        match row {
            Row::Team(team) => {
                let change = quick::change(Some(&team), slot, roster);
                self.apply_match_row_change(change, cx);
            }
            Row::Create(name) => self.create_match_row_team(slot, &name, cx),
            Row::StartList => {
                self.close_match_row(cx);
                self.open_match_setup_in(Some(MatchMode::Event), cx);
            }
            Row::Clear => {
                let change = quick::change(None, slot, roster);
                self.apply_match_row_change(change, cx);
            }
        }
    }

    /// Saves a new library team from the search text, then picks it.
    fn create_match_row_team(&mut self, slot: QuickPickSlot, name: &str, cx: &mut Context<Self>) {
        let Some(team) = quick::new_team(name, slot, self.sports.match_roster.as_ref()) else { return };
        let before = self.team_store.clone();
        let id = self.team_store.upsert_team(team);
        let root = crate::team_storage::library_root();
        if let Err(e) = crate::team_storage::save_team_store_to(&root, &self.team_store) {
            self.team_store = before;
            self.sports.match_row.error = Some(tr!("Couldn't save the team. %@", e));
            cx.notify();
            return;
        }
        let Some(saved) = self.team_store.team(&id).cloned() else {
            self.sports.match_row.error =
                Some(tr!("The new team was saved, but couldn't be found in the Teams library.").to_string());
            cx.notify();
            return;
        };
        let change = quick::change(Some(&saved), slot, self.sports.match_roster.as_ref());
        self.apply_match_row_change(change, cx);
    }

    /// Saves through the same roster rules as the Match Setup sheet, then resolves names.
    fn apply_match_row_change(&mut self, change: QuickPickChange, cx: &mut Context<Self>) {
        let Some(folder) = self.sports.match_roster_owner.clone().or_else(|| self.current_dir.clone()) else {
            return;
        };
        let roster = quick::roster_for_change(&change, self.sports.match_roster.as_ref(), &folder, &self.team_store.teams);
        let status_before = self.status_message.clone();
        if self.save_folder_match_roster(roster) {
            self.status_message = status_before;
            self.close_match_row(cx);
        } else {
            let message = self.status_message.clone();
            self.sports.match_row.error = Some(if message.trim().is_empty() {
                tr!("The match setup for this folder couldn't be saved.").to_string()
            } else {
                message
            });
            cx.notify();
        }
    }

    // ── Rendering ─────────────────────────────────────────────────────────────────────────

    /// 🏟 [Team 1] vs [Team 2] … Details…
    pub(super) fn render_face_match_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let roster = self.sports.match_roster.as_ref();
        let has_folder = self.current_dir.is_some();
        let second = quick::shows_second_team(roster);
        let event_start_list = roster
            .filter(|r| r.effective_mode() == MatchMode::Event && r.event_startlist().is_some())
            .is_some();
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .min_w_0()
            .when(!has_folder, |d| d.opacity(0.5))
            .child(div().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child("🏟"))
            .child(self.render_match_row_slot(QuickPickSlot::Team1, has_folder, cx))
            .when(second, |d| {
                d.child(div().px(px(4.0)).text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("vs")))
                    .child(self.render_match_row_slot(QuickPickSlot::Team2, has_folder, cx))
            })
            .when(!second && event_start_list, |d| {
                d.child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Start list")))
            })
            .child(
                small_button("face-match-details".into(), tr!("Details…"), false)
                    .tooltip(make_tooltip(tr!("Match Setup: team sheets, shirt colours and the 1–9 naming slots")))
                    .when(has_folder, |d| {
                        d.on_click(cx.listener(|app, _, _, cx| {
                            app.close_match_row(cx);
                            app.open_match_setup(cx);
                        }))
                    }),
            )
            .into_any_element()
    }

    fn render_match_row_slot(&self, slot: QuickPickSlot, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let team = quick::team(slot, self.sports.match_roster.as_ref());
        let title = slot_title(slot);
        let tooltip = match team {
            Some(t) => tr!("%@: %@. Click to choose another team.", title, t.name),
            None => tr!("Choose %@ from your Teams library, or create it", title),
        };
        let open = self.sports.match_row.open == Some(slot);
        let label = match team {
            Some(t) => div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(team_badge(t, 14.0))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(t.name.clone()),
                )
                .children(team_category_badge(t.category)),
            None => div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .text_size(px(12.0))
                .text_color(rgb(TEXT_SECONDARY))
                .child("⊕")
                .child(title),
        };
        let id_suffix = if slot == QuickPickSlot::Team1 { "1" } else { "2" };
        div()
            .relative()
            .flex_shrink(1.0)
            .min_w_0()
            .child(
                div()
                    .id(SharedString::from(format!("face-match-slot-{id_suffix}")))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .px(px(8.0))
                    .py(px(3.0))
                    .min_w(px(120.0))
                    .max_w(px(360.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xffffff0d))
                    .border_1()
                    .border_color(if team.is_some() { rgba(0xffffff14) } else { rgba(0xffffff2e) })
                    .when(open, |d| d.border_color(rgb(ACCENT_BLUE)))
                    .tooltip(make_tooltip(&tooltip))
                    .when(enabled, |d| {
                        d.cursor_pointer().hover(|s| s.bg(rgba(0xffffff17))).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, _, _, cx| {
                                cx.stop_propagation();
                                if app.sports.match_row.open == Some(slot) {
                                    app.close_match_row(cx);
                                } else {
                                    app.open_match_row(slot, cx);
                                }
                            }),
                        )
                    })
                    .child(label.flex_1())
                    .child(div().text_size(px(9.0)).text_color(rgb(TEXT_MUTED)).child("▾")),
            )
            .when(open, |d| {
                d.child(
                    deferred(anchored().snap_to_window_with_margin(px(8.0)).child(self.render_match_row_popover(slot, cx)))
                        .with_priority(3),
                )
            })
            .into_any_element()
    }

    fn render_match_row_popover(&self, slot: QuickPickSlot, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.sports.match_row;
        let rows = self.match_row_rows(slot);
        let (teams, starts) = self.match_row_candidates(slot);
        let query = state.query.trim().to_string();
        let current = quick::team(slot, self.sports.match_roster.as_ref()).map(|t| t.id.clone());
        let row_view = |row: Row, cx: &mut Context<Self>| -> AnyElement {
            let index = rows.iter().position(|r| *r == row);
            let highlighted = index == Some(state.highlighted);
            let content: AnyElement = match &row {
                Row::Team(team) => div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(team_badge(team, 14.0))
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(team.name.clone()))
                    .children(team_category_badge(team.category))
                    .child(div().flex_1())
                    .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(sport_glyph(team.effective_sport())))
                    .when(current.as_deref().is_some_and(|c| ids_match(c, &team.id)), |d| {
                        d.child(div().text_size(px(11.0)).text_color(rgb(ACCENT_BLUE)).child("✓"))
                    })
                    .into_any_element(),
                Row::Create(name) => div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().text_color(rgb(ACCENT_BLUE)).child("⊕"))
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(tr!("Create team “%@”", name)))
                    .children(team_category_badge(
                        quick::new_team(name, slot, self.sports.match_roster.as_ref()).and_then(|t| t.category),
                    ))
                    .into_any_element(),
                Row::StartList => div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().text_color(rgb(TEXT_SECONDARY)).child("🏃"))
                    .child(tr!("Start list for athletes…"))
                    .into_any_element(),
                Row::Clear => div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().text_color(rgb(TEXT_SECONDARY)).child("⊗"))
                    .child(if slot == QuickPickSlot::Team1 { tr!("Remove Team 1") } else { tr!("Remove Team 2") })
                    .into_any_element(),
            };
            div()
                .id(SharedString::from(row.id()))
                .mx(px(4.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .text_size(px(12.0))
                .cursor_pointer()
                .when(highlighted, |d| d.bg(rgba(0x3b82f629)))
                .on_hover(cx.listener(move |app, hovering: &bool, _, cx| {
                    if *hovering
                        && let Some(i) = index
                        && app.sports.match_row.highlighted != i
                    {
                        app.sports.match_row.highlighted = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |app, _, _, cx| app.activate_match_row(slot, row.clone(), cx)))
                .child(content)
                .into_any_element()
        };
        let header = |title: &'static str| {
            div()
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(2.0))
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_SECONDARY))
                .child(title)
        };
        let mut list: Vec<AnyElement> = Vec::new();
        if !teams.is_empty() {
            list.push(header(if slot == QuickPickSlot::Team1 { tr!("Teams") } else { tr!("Opponents") }).into_any_element());
            for team in &teams {
                list.push(row_view(Row::Team((*team).clone()), cx));
            }
        }
        if !starts.is_empty() {
            list.push(header(tr!("Start lists")).into_any_element());
            for team in &starts {
                list.push(row_view(Row::Team((*team).clone()), cx));
            }
        }
        if teams.is_empty() && starts.is_empty() {
            let text = if self.team_store.teams.is_empty() {
                tr!("Your Teams library is empty.").to_string()
            } else {
                tr!("No team matches “%@”.", query)
            };
            list.push(div().px(px(10.0)).py(px(8.0)).text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(text).into_any_element());
        }
        let actions: Vec<Row> = rows.iter().filter(|r| !matches!(r, Row::Team(_))).cloned().collect();
        if !actions.is_empty() {
            list.push(div().my(px(4.0)).h(px(1.0)).bg(rgb(BORDER_SUBTLE)).into_any_element());
            for row in actions {
                list.push(row_view(row, cx));
            }
        }
        let placeholder = if slot == QuickPickSlot::Team1 { tr!("Search teams and start lists") } else { tr!("Search opponents") };
        div()
            .id("face-match-popover")
            .occlude()
            .w(px(380.0))
            .mt(px(4.0))
            .rounded(px(8.0))
            .bg(rgb(0x2a2a31))
            .border_1()
            .border_color(rgb(0x44444c))
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|app, _, _, cx| app.close_match_row(cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .p(px(10.0))
                    .text_size(px(12.0))
                    .child(icons::icon(icons::SEARCH, 11.0, TEXT_MUTED))
                    .child(if state.query.is_empty() {
                        div().text_color(rgb(TEXT_MUTED)).child(placeholder).into_any_element()
                    } else {
                        div().child(format!("{}▏", state.query)).into_any_element()
                    }),
            )
            .child(div().h(px(1.0)).bg(rgb(BORDER_SUBTLE)))
            .child(
                div()
                    .id("face-match-popover-list")
                    .max_h(px(340.0))
                    .overflow_y_scroll()
                    .py(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .children(list),
            )
            .when_some(state.error.clone(), |d, error| {
                d.child(div().h(px(1.0)).bg(rgb(BORDER_SUBTLE)))
                    .child(div().p(px(10.0)).text_size(px(11.0)).text_color(rgb(0xef4444)).child(error))
            })
            .into_any_element()
    }
}
