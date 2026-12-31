//! The Match Setup sheet (SwiftUI `Views/Teams/MatchSetupView.swift` and `TeamPickerField.swift`
//! @ 8fce56c6). The rules live in [`crate::match_setup`]; this file draws them.
//!
//! The inline "New…" creator, the kit colour picker and the nested Teams Library sheet
//! ("Manage All Teams…") live in `ui_match_setup_creator.rs`, `color_picker.rs` and
//! `ui_teams_library.rs`.

use super::*;
use crate::l10n::tr;
use crate::jersey_data::ColorRgb;
use crate::jersey_resolve::{ClusterResult, KitColorCheck, shirt_color_cluster};
use crate::match_roster::{MatchMode, TeamSide};
use crate::match_setup::{MatchSetupDraft, Slot};
use crate::teams::{KitColor, Team, TeamSport};
use gpui::{AnyElement, Div, FontWeight, Stateful, anchored, deferred};

const SHEET_BG: u32 = 0x1e1e23;
const CARD_BG: u32 = 0x25252b;
const CARD_BORDER: u32 = 0x34343c;
const ORANGE: u32 = 0xf59e0b;
const GREEN: u32 = 0x30a46c;
const RED: u32 = 0xef4444;

/// A glyph standing in for the sport's SF Symbol.
pub(super) fn sport_glyph(sport: TeamSport) -> &'static str {
    match sport {
        TeamSport::Football => "⚽",
        TeamSport::Handball => "🤾",
        TeamSport::Basketball => "🏀",
        TeamSport::IceHockey => "🏒",
        TeamSport::Volleyball => "🏐",
        TeamSport::Rugby => "🏉",
        TeamSport::AmericanFootball => "🏈",
        TeamSport::Athletics => "🏃",
        TeamSport::Cycling => "🚴",
        TeamSport::Other => "●",
    }
}

pub(super) fn kit_rgb(c: KitColor) -> gpui::Rgba {
    gpui::Rgba { r: c.r as f32, g: c.g as f32, b: c.b as f32, a: 1.0 }
}

fn seen_rgb(c: ColorRgb) -> gpui::Rgba {
    gpui::Rgba { r: c.r as f32, g: c.g as f32, b: c.b as f32, a: 1.0 }
}

/// A small bordered button in the sheet's style.
pub(super) fn small_button(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .px_2()
        .py(px(3.0))
        .rounded(px(5.0))
        .bg(rgb(if enabled { 0x34343c } else { 0x2a2a30 }))
        .border_1()
        .border_color(rgb(0x44444e))
        .text_size(px(11.0))
        .text_color(rgb(if enabled { TEXT_PRIMARY } else { TEXT_MUTED }))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(rgb(0x3e3e48))))
        .child(label.into())
}

/// The kit colour swatch: primary with an 8 pt strip of the alternate kit (`TeamKitSwatch`).
fn kit_swatch(team: &Team) -> Div {
    div()
        .w(px(24.0))
        .h(px(16.0))
        .flex_none()
        .flex()
        .rounded(px(3.0))
        .overflow_hidden()
        .border_1()
        .border_color(rgba(0xa0a0ad80))
        .child(div().flex_1().h_full().bg(kit_rgb(team.primary_color)))
        .when_some(team.secondary_color, |d, alt| d.child(div().w(px(8.0)).h_full().bg(kit_rgb(alt))))
}

/// Swatch, sport glyph and name (`TeamPickerLabel`).
pub(super) fn team_picker_label(team: &Team) -> Div {
    let sport = team.effective_sport();
    div()
        .flex()
        .items_center()
        .gap_2()
        .min_w_0()
        .when_some(team.emblem.as_ref(), |d, emblem| d.child(super::team_emblem_view::team_emblem(emblem, 16.0)))
        .child(kit_swatch(team))
        .child(div().w(px(18.0)).flex_none().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(sport_glyph(sport)))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.0))
                .text_color(rgb(TEXT_PRIMARY))
                .child(team.display_name().to_string()),
        )
}

impl PhotoApp {
    /// Open the Match Setup sheet on the folder's saved setup.
    pub(crate) fn open_match_setup(&mut self, cx: &mut Context<Self>) {
        self.open_match_setup_in(None, cx);
    }

    /// Opens Match Setup, optionally on a given mode instead of the saved one (the match row's
    /// "Start list for athletes…" opens it in event mode, SwiftUI PR #189).
    pub(crate) fn open_match_setup_in(&mut self, initial_mode: Option<MatchMode>, cx: &mut Context<Self>) {
        self.sports.match_setup = Some(MatchSetupDraft::from_roster_in_mode(
            self.sports.match_roster.as_ref(),
            &self.team_store,
            initial_mode,
        ));
        // Keys go to the sheet, not a text field behind it.
        self.active_input = None;
        let tn = &mut self.teams_names;
        for buf in [&mut tn.creator_name, &mut tn.creator_key, &mut tn.creator_roster, &mut tn.creator_staff] {
            buf.clear();
        }
        // An empty library opens the creator right away: type the name first.
        if self.sports.match_setup.as_ref().is_some_and(|d| d.creator.is_some()) {
            self.active_input = Some(InputFieldId::TeamsNames(super::teams_names::TnField::CreatorName));
        }
        cx.notify();
    }

    pub(crate) fn close_match_setup(&mut self, cx: &mut Context<Self>) {
        self.sports.match_setup = None;
        self.teams_names.color_picker = None;
        if matches!(self.active_input, Some(InputFieldId::TeamsNames(_))) {
            self.active_input = None;
        }
        cx.notify();
    }

    fn match_setup_draft_mut(&mut self) -> Option<&mut MatchSetupDraft> {
        self.sports.match_setup.as_mut()
    }

    /// Shirt colours found in this folder's photos, mapped to the two selected teams.
    fn match_setup_shirt_colors(&self, draft: &MatchSetupDraft) -> Option<ClusterResult> {
        if draft.mode != MatchMode::Team {
            return None;
        }
        let home = draft.team_with_kit_edit(&self.team_store, Slot::Home)?;
        let away = draft.team_with_kit_edit(&self.team_store, Slot::Away)?;
        let session = self.jersey_review_session()?;
        shirt_color_cluster(&session.data, &home, &away)
    }

    /// Save & Resolve (MSV:540-589): kit colours to the library, the match to the folder, then
    /// resolve. The sheet closes only when no ambiguous numbers remain.
    fn save_match_setup(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.sports.match_setup.clone() else { return };
        let Some(folder) = self
            .sports
            .match_roster_owner
            .clone()
            .or_else(|| self.current_dir.clone())
        else {
            return;
        };
        if !draft.can_save(&self.team_store, true) {
            return;
        }
        if draft.mode == MatchMode::Team {
            let edited = draft.edited_teams(&self.team_store);
            if !edited.is_empty() {
                let before = self.team_store.clone();
                for team in &edited {
                    if let Some(stored) = self.team_store.team_mut(&team.id) {
                        stored.primary_color = team.primary_color;
                    }
                }
                let root = crate::team_storage::library_root();
                if let Err(e) = crate::team_storage::save_team_store_to(&root, &self.team_store) {
                    self.team_store = before;
                    if let Some(d) = self.match_setup_draft_mut() {
                        d.save_error = Some(tr!("Couldn't save the kit colour. %@", e));
                    }
                    cx.notify();
                    return;
                }
            }
            // The edited kits are the library's now, so a swap made for them still holds.
            if let Some(d) = self.match_setup_draft_mut() {
                for team in &edited {
                    d.kit_edits.remove(&team.id);
                }
            }
        }
        let draft = self.sports.match_setup.clone().unwrap_or(draft);
        let roster = draft.roster_to_save(self.sports.match_roster.as_ref(), &folder, &self.team_store);
        let saved = self.save_folder_match_roster(roster);
        if !saved {
            let message = self.status_message.clone();
            if let Some(d) = self.match_setup_draft_mut() {
                d.save_error = Some(message);
            }
            cx.notify();
            return;
        }
        let ambiguous_left = self.jersey_review_session().is_some_and(|s| !s.ambiguous.is_empty());
        if ambiguous_left {
            // Stay open with the ambiguous numbers on top.
            if let Some(d) = self.match_setup_draft_mut() {
                d.save_error = None;
                d.picker = None;
            }
        } else {
            self.sports.match_setup = None;
        }
        self.status_message = tr!("Saved the match setup for this folder").to_string();
        cx.notify();
    }

    /// Keys while the sheet is open: the picker's search, ↑/↓ and Return; Esc closes the picker,
    /// then the sheet; Return is Save & Resolve. Returns true when the key was used.
    pub(super) fn handle_match_setup_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        command: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = self.sports.match_setup.as_ref() else { return false };
        let store = &self.team_store;
        if let Some((_, state)) = draft.picker.clone() {
            let mut draft = draft.clone();
            match key {
                "escape" => draft.picker = None,
                "enter" => {
                    draft.pick_highlighted(store);
                }
                "up" => draft.move_picker_highlight(store, -1),
                "down" => draft.move_picker_highlight(store, 1),
                "backspace" => {
                    let mut q = state.query.clone();
                    q.pop();
                    draft.set_picker_query(store, q);
                }
                _ => {
                    if command {
                        return false;
                    }
                    if let Some(text) = key_char.filter(|t| !t.chars().any(char::is_control)) {
                        draft.set_picker_query(store, format!("{}{text}", state.query));
                    }
                }
            }
            self.sports.match_setup = Some(draft);
            cx.notify();
            return true;
        }
        match key {
            "escape" => {
                if draft.sport_menu_open {
                    if let Some(d) = self.match_setup_draft_mut() {
                        d.sport_menu_open = false;
                    }
                    cx.notify();
                } else {
                    self.close_match_setup(cx);
                }
                true
            }
            "enter" if !command => {
                if draft.creator.is_none() {
                    self.save_match_setup(cx);
                }
                true
            }
            _ => !command,
        }
    }

    pub(super) fn render_match_setup_sheet(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let draft = self.sports.match_setup.as_ref()?;
        let store = &self.team_store;
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let width = if draft.mode == MatchMode::Team { (vw - 80.0).max(680.0).min(920.0) } else { 580.0 };
        let height = (vh - 100.0).max(520.0).min(860.0);
        let has_folder = self.current_dir.is_some();
        let shirt_colors = self.match_setup_shirt_colors(draft);
        let hint = draft.save_disabled_hint(store, has_folder);
        let can_save = hint.is_none();
        let team_mode = draft.mode == MatchMode::Team;

        let segment = |id: &'static str, label: &'static str, target: MatchMode| {
            let active = draft.mode == target;
            div()
                .id(id)
                .flex_1()
                .flex()
                .justify_center()
                .py(px(2.0))
                .rounded(px(4.0))
                .when(active, |d| d.bg(rgb(0x4a4a55)))
                .text_size(px(11.5))
                .text_color(rgb(if active { TEXT_PRIMARY } else { TEXT_SECONDARY }))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(d) = app.sports.match_setup.as_mut() {
                        d.set_mode(&app.team_store, target);
                    }
                    cx.notify();
                }))
                .child(label)
        };

        let type_card = div()
            .p(px(14.0))
            .rounded(px(10.0))
            .bg(rgb(CARD_BG))
            .border_1()
            .border_color(rgb(CARD_BORDER))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr!("Type")))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(280.0))
                            .p(px(2.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x2f2f36))
                            .flex()
                            .gap(px(2.0))
                            .child(segment("ms-type-team", tr!("Team match"), MatchMode::Team))
                            .child(segment("ms-type-event", tr!("Individual event"), MatchMode::Event)),
                    ),
            )
            .child(
                div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(if team_mode {
                    tr!("Two teams that may share a number, told apart by kit colour.")
                } else {
                    tr!("One startlist — each bib number maps directly to an athlete, no team colour.")
                }),
            );

        let manage_label = match (store.teams.is_empty(), team_mode) {
            (true, _) => tr!("Open Teams Library…"),
            (false, true) => tr!("Manage All Teams…"),
            (false, false) => tr!("Manage All Startlists…"),
        };
        // A real button since SwiftUI ebe7aff1 (was a link).
        let manage_link = small_button("ms-manage-teams", format!("👥 {manage_label}"), true)
            .tooltip(make_tooltip(tr!("Edit rosters, kit colours and emblems, and review team imports")))
            .on_click(cx.listener(|app, _, _, cx| app.open_teams_library_sheet(true, cx)));

        let sport_filter = self.render_match_setup_sport_filter(draft, cx);
        let section_header = move |title: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                .children(sport_filter)
        };

        let body = if team_mode {
            let swapped = draft.swaps_shirt_colors(store);
            div()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .children(self.render_match_setup_ambiguous(cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            section_header(tr!("Match teams"))
                                .when(shirt_colors.is_some(), |d| {
                                    d.child(
                                        small_button("ms-swap-shirts", format!("⇄ {}", tr!("Swap Shirt Colours")), true)
                                            .when(swapped, |b| b.bg(rgb(0x253858)).text_color(rgb(0x93c5fd)))
                                            .tooltip(make_tooltip(tr!(
                                                "Use this if the shirts found in your photos are shown under the wrong team"
                                            )))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                let store = app.team_store.clone();
                                                if let Some(d) = app.match_setup_draft_mut() {
                                                    d.toggle_swap(&store);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(div().flex_1())
                                .child(manage_link),
                        )
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(12.0))
                                .child(self.render_match_setup_slot(draft, Slot::Home, shirt_colors.as_ref(), height, cx))
                                .child(self.render_match_setup_slot(draft, Slot::Away, shirt_colors.as_ref(), height, cx)),
                        )
                        .child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(if store.teams.is_empty() {
                            tr!("Create a team above with jersey numbers and player names — it is saved to your Teams library and added to this match automatically.")
                        } else {
                            tr!("Pick existing teams or click New… to create one right here. Set both teams to tell same-number players apart by kit colour; one team is enough if you only need to tag that squad.")
                        })),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(section_header(tr!("Startlist")).child(div().flex_1()).child(manage_link))
                .child(self.render_match_setup_slot(draft, Slot::Event, None, height, cx))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!("Pick an existing startlist or click New… to paste bib numbers and athlete names directly.")),
                )
        };

        let footer = div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(rgb(CARD_BORDER))
            .child(
                small_button("ms-close", tr!("Close"), true)
                    .on_click(cx.listener(|app, _, _, cx| app.close_match_setup(cx))),
            )
            .when_some(hint, |d, hint| {
                d.child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(tr(hint)))
            })
            .child(div().flex_1())
            .child(
                div()
                    .id("ms-save-resolve")
                    .px_3()
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(rgb(if can_save { ACCENT_BLUE } else { 0x2a2a30 }))
                    .text_size(px(12.0))
                    .text_color(rgb(if can_save { 0xffffff } else { TEXT_MUTED }))
                    .when(can_save, |d| {
                        d.cursor_pointer().hover(|s| s.bg(rgb(0x2563eb))).on_click(cx.listener(|app, _, _, cx| {
                            app.save_match_setup(cx);
                        }))
                    })
                    .child(tr!("Save & Resolve")),
            );

        Some(
            div()
                .id("match-setup-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000099))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("match-setup-sheet")
                        .w(px(width))
                        .h(px(height))
                        .rounded_lg()
                        .bg(rgb(SHEET_BG))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .text_color(rgb(TEXT_PRIMARY))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .id("match-setup-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(16.0))
                                .flex()
                                .flex_col()
                                .gap(px(16.0))
                                .child(type_card)
                                .when(!has_folder, |d| {
                                    d.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(tr!("Open a folder to set up its match.")),
                                    )
                                })
                                .child(body)
                                .when_some(draft.save_error.clone(), |d, error| {
                                    d.child(
                                        div()
                                            .p(px(10.0))
                                            .rounded(px(8.0))
                                            .bg(rgba(0xef444414))
                                            .text_size(px(11.0))
                                            .text_color(rgb(RED))
                                            .child(error),
                                    )
                                }),
                        )
                        .child(footer),
                ),
        )
    }

    /// "Resolve ambiguous numbers" (MSV:1199-1236): numbers on both teams whose kit colour was
    /// unclear, each with a button per side titled with that side's player.
    fn render_match_setup_ambiguous(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.jersey_review_session()?;
        if session.ambiguous.is_empty() {
            return None;
        }
        let roster = self.sports.match_roster.as_ref();
        let player_name = |side: TeamSide, number: u32, fallback: &str| {
            roster
                .and_then(|r| r.team(side))
                .and_then(|t| t.player_for_number(number))
                .map(|p| p.name.clone())
                .unwrap_or_else(|| fallback.to_string())
        };
        let rows: Vec<AnyElement> = session
            .ambiguous
            .iter()
            .filter_map(|id| session.data.detection(id))
            .map(|det| {
                let id = det.id.clone();
                let file = crate::jersey_data::file_name_of_url(&det.image_url);
                let side_button = |side: TeamSide, label: String| {
                    let id = id.clone();
                    small_button(SharedString::from(format!("ms-amb-{}-{}", side.raw_value(), id)), label, true)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(session) = app.jersey_review_session_mut() {
                                session.assign_side(side, &id);
                            }
                            if app.sports.jersey_pass.is_none() {
                                app.save_jersey_review_session();
                            }
                            cx.notify();
                        }))
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(44.0)).flex_none().text_size(px(15.0)).child(format!("#{}", det.number)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(file),
                    )
                    .child(side_button(TeamSide::Home, player_name(TeamSide::Home, det.number, tr!("Home"))))
                    .child(side_button(TeamSide::Away, player_name(TeamSide::Away, det.number, tr!("Away"))))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(rgb(CARD_BG))
                .border_1()
                .border_color(rgb(CARD_BORDER))
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr!("Resolve ambiguous numbers")))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!("These numbers exist on both teams and the kit colour was unclear. Pick a side.")),
                )
                .children(rows)
                .into_any_element(),
        )
    }

    /// The sport filter menu, shown only when the library has more than one sport.
    fn render_match_setup_sport_filter(&self, draft: &MatchSetupDraft, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sports = crate::match_roster::match_team_filter::sports(&self.team_store.teams);
        if sports.len() < 2 {
            return None;
        }
        let label = draft
            .sport_filter
            .map(|s| tr(s.display_name()))
            .unwrap_or(tr!("All sports"));
        let item = |id: String, text: &'static str, sport: Option<TeamSport>, checked: bool| {
            div()
                .id(SharedString::from(id))
                .px_2()
                .py(px(3.0))
                .rounded(px(4.0))
                .flex()
                .gap_2()
                .text_size(px(11.5))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let store = app.team_store.clone();
                    if let Some(d) = app.match_setup_draft_mut() {
                        d.set_sport_filter(&store, sport);
                        d.sport_menu_open = false;
                    }
                    cx.notify();
                }))
                .child(div().w(px(10.0)).child(if checked { "✓" } else { "" }))
                .child(text)
        };
        let mut menu = div()
            .mt_1()
            .p_1()
            .min_w(px(160.0))
            .rounded(px(6.0))
            .bg(rgb(0x2c2c33))
            .border_1()
            .border_color(rgb(0x44444e))
            .shadow_lg()
            .flex()
            .flex_col()
            .child(item("ms-sport-all".into(), tr!("All sports"), None, draft.sport_filter.is_none()));
        for sport in sports {
            menu = menu.child(item(
                format!("ms-sport-{}", sport.raw_value()),
                sport.display_name(),
                Some(sport),
                draft.sport_filter == Some(sport),
            ));
        }
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    small_button("ms-sport-filter", format!("{label} ▾"), true)
                        .tooltip(make_tooltip(tr!("Show only teams from one sport")))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(d) = app.match_setup_draft_mut() {
                                d.sport_menu_open = !d.sport_menu_open;
                                d.picker = None;
                            }
                            cx.notify();
                        })),
                )
                .when(draft.sport_menu_open, |d| {
                    d.child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(menu)).with_priority(1))
                })
                .into_any_element(),
        )
    }

    /// One team card (MSV `teamSlotCard`): kit strip and check, header, picker, roster preview.
    fn render_match_setup_slot(
        &self,
        draft: &MatchSetupDraft,
        slot: Slot,
        shirt_colors: Option<&ClusterResult>,
        sheet_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.team_store;
        let selected = draft.selected_team(store, slot);
        let edited = draft.team_with_kit_edit(store, slot);
        let opponent = draft.limiting_opponent(store, slot);
        let title = slot.title();
        let is_event = slot == Slot::Event;
        let creating_here = draft.creating_in(slot);
        let selected = selected.filter(|_| !creating_here);

        let mut card = div()
            .flex_1()
            .min_w_0()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(rgb(CARD_BG))
            .border_1()
            .border_color(rgb(CARD_BORDER))
            .flex()
            .flex_col()
            .gap(px(10.0));

        if let (Some(side), Some(team), false) = (slot.side(), edited.as_ref(), creating_here) {
            card = card.child(self.render_match_setup_kit_header(draft, team, side, shirt_colors, cx));
        }

        // Header: side title, player count and tag prefix.
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(match (is_event, selected) {
                (true, Some(team)) => super::team_emblem_view::team_badge(team, 11.0).into_any_element(),
                _ => div()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(if is_event { "☰" } else { "👕" })
                    .into_any_element(),
            })
            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(tr(title).to_string()))
            .child(div().flex_1())
            .when_some(selected, |d, team| {
                let count = team.members.len();
                let count_text = match (is_event, count) {
                    (true, 1) => tr!("1 athlete").to_string(),
                    (true, _) => tr!("%lld athletes", count),
                    (false, 1) => tr!("1 player").to_string(),
                    (false, _) => tr!("%lld players", count),
                };
                let prefix = team
                    .effective_tagging_key()
                    .unwrap_or_else(|| slot.fallback_prefix().to_string());
                d.child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(rgba(0xffffff0f))
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(count_text),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("ms-tag-{title}")))
                        .px(px(5.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(rgba(0x3b82f61f))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT_BLUE))
                        .tooltip(make_tooltip(tr!(
                            "Type @%@<number> in captions to mention a player from %@",
                            prefix,
                            team.name
                        )))
                        .child(format!("@{prefix}#")),
                )
            });
        card = card.child(header);

        if !store.teams.is_empty() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.render_team_picker_field(draft, slot, cx)))
                    .child(self.render_match_setup_new_button(slot, creating_here, cx)),
            );
            if let Some(opponent) = opponent
                && opponent.effective_sport() != TeamSport::Other
                && selected.is_none()
                && !creating_here
            {
                card = card.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!(
                            "Showing %@ teams, to match %@",
                            tr(opponent.effective_sport().display_name()).to_lowercase(),
                            opponent.name
                        )),
                );
            }
        } else if !creating_here {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(if is_event {
                        tr!("No startlists saved yet. Create one with bib numbers and athlete names to use in this event.")
                    } else {
                        tr!("No teams saved yet. Create a team with jersey numbers and player names to use in this match.")
                    }))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                small_button(
                                    SharedString::from(format!("ms-create-first-{title}")),
                                    if is_event { tr!("Create Startlist") } else { tr!("Create First Team") },
                                    true,
                                )
                                .bg(rgb(ACCENT_BLUE))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.start_match_setup_creator(slot);
                                    cx.notify();
                                })),
                            )
                            .child(
                                small_button(SharedString::from(format!("ms-open-library-{title}")), tr!("Open Teams Library…"), true)
                                    .on_click(cx.listener(|app, _, _, cx| app.open_teams_library_sheet(true, cx))),
                            ),
                    ),
            );
        }

        if creating_here {
            card = card
                .child(div().h(px(1.0)).bg(rgb(CARD_BORDER)))
                .child(self.render_match_setup_creator(draft, slot, cx));
        } else if let Some(team) = selected {
            card = card
                .child(div().h(px(1.0)).bg(rgb(CARD_BORDER)))
                .child(self.render_match_setup_roster_preview(team, slot, sheet_height));
        } else if !store.teams.is_empty() {
            card = card.child(
                div()
                    .min_h(px(56.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(match slot {
                        Slot::Event => tr!("No startlist selected."),
                        Slot::Home => tr!("No home team selected yet."),
                        Slot::Away => tr!("No away team selected yet."),
                    }),
            );
        }
        card.into_any_element()
    }

    /// Kit strip and the note on whether it fits the photos (MSV `kitColorHeader`).
    fn render_match_setup_kit_header(
        &self,
        draft: &MatchSetupDraft,
        team: &Team,
        side: TeamSide,
        shirt_colors: Option<&ClusterResult>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.team_store;
        let opponent_slot = if side == TeamSide::Home { Slot::Away } else { Slot::Home };
        let opponent = draft.team_with_kit_edit(store, opponent_slot);
        let check = KitColorCheck::evaluate(side, team, opponent.as_ref(), shirt_colors, draft.swaps_shirt_colors(store));
        let band = |color: KitColor, label: &'static str, id: String| {
            div()
                .id(SharedString::from(id))
                .h_full()
                .rounded(px(6.0))
                .bg(kit_rgb(color))
                .border_1()
                .border_color(rgba(0xa0a0ad66))
                .tooltip(make_tooltip(tr(label)))
        };
        let strip = div()
            .h(px(28.0))
            .flex()
            .gap(px(3.0))
            .child(band(team.primary_color, "Kit colour", format!("ms-kit-{}", side.raw_value())).flex_1())
            .when_some(team.secondary_color, |d, c| {
                d.child(band(c, "Alternate kit", format!("ms-kit-alt-{}", side.raw_value())).w(px(52.0)))
            })
            .when_some(team.goalkeeper_color, |d, c| {
                d.child(band(c, "Goalkeeper kit", format!("ms-kit-gk-{}", side.raw_value())).w(px(52.0)))
            })
            .child(div().flex().items_center().child(self.render_color_well(
                format!("ms-kit-picker-{}", side.raw_value()),
                super::color_picker::ColorTarget::MatchKit { team_id: team.id.clone() },
                team.primary_color,
                22.0,
                Some(tr!(
                    "Change %@'s kit colour. It is saved to the Teams library when you press Save & Resolve.",
                    team.display_name()
                )),
                cx,
            )));

        let (glyph, tint, text, seen): (&str, u32, &str, Option<ColorRgb>) = match check {
            KitColorCheck::NotUsed => ("ⓘ", TEXT_SECONDARY, "Kit colour is used once both teams are set.", None),
            KitColorCheck::NotCompared => (
                "!",
                ACCENT_BLUE,
                "Must match the shirts worn in this match for jersey matching to work.",
                None,
            ),
            KitColorCheck::KitsLookAlike => (
                "⚠",
                ORANGE,
                "Both teams have nearly the same kit colour, so shared numbers can't be told apart.",
                None,
            ),
            KitColorCheck::Matches(c) => (
                "✓",
                GREEN,
                "Shirt colour found in your photos. It fits the kit colour above.",
                Some(c),
            ),
            KitColorCheck::DoesNotMatch(c) => (
                "⚠",
                ORANGE,
                "Shirt colour found in your photos. It doesn't fit the kit colour above.",
                Some(c),
            ),
            KitColorCheck::PhotosLookAlike(c) => (
                "⚠",
                ORANGE,
                "Shirt colour found in your photos. Both teams' shirts look alike, so check this is the right team.",
                Some(c),
            ),
        };
        let note = div()
            .flex()
            .items_start()
            .gap(px(6.0))
            .text_size(px(11.0))
            .child(div().text_color(rgb(tint)).child(glyph))
            .when_some(seen, |d, c| {
                d.child(
                    div()
                        .id(SharedString::from(format!("ms-seen-{}", side.raw_value())))
                        .w(px(22.0))
                        .h(px(14.0))
                        .flex_none()
                        .rounded(px(3.0))
                        .bg(seen_rgb(c))
                        .border_1()
                        .border_color(rgba(0xa0a0ad66))
                        .tooltip(make_tooltip(tr!("Shirt colour found in your photos"))),
                )
            })
            .child(div().flex_1().text_color(rgb(TEXT_SECONDARY)).child(tr(text)));

        let use_photo_colour = match check {
            KitColorCheck::DoesNotMatch(seen) => {
                let team_id = team.id.clone();
                let team_name = team.name.clone();
                Some(
                    small_button(SharedString::from(format!("ms-use-photo-{}", side.raw_value())), tr!("Use Colour from Photos"), true)
                        .tooltip(make_tooltip(tr!(
                            "Set %@'s kit colour to the shirt colour found in your photos",
                            team_name
                        )))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let store = app.team_store.clone();
                            if let Some(d) = app.match_setup_draft_mut() {
                                d.set_kit_color(&store, &team_id, KitColor::new(seen.r, seen.g, seen.b));
                            }
                            cx.notify();
                        })),
                )
            }
            _ => None,
        };

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(strip)
            .child(
                div()
                    .min_h(px(34.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(note)
                    .children(use_photo_colour.map(|b| div().flex().child(b))),
            )
            .into_any_element()
    }

    /// The selected team's players and staff (MSV `selectedTeamRosterPreview`).
    fn render_match_setup_roster_preview(&self, team: &Team, slot: Slot, sheet_height: f32) -> AnyElement {
        let is_event = slot == Slot::Event;
        let sport = team.effective_sport();
        let players = team.sorted_players();
        let mut preview = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(TEXT_SECONDARY))
                .child(format!("{} {}", sport_glyph(sport), tr(sport.display_name()))),
        );
        if players.is_empty() {
            preview = preview.child(
                div().py_2().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(if is_event {
                    tr!("No athletes in roster yet. Add them in Manage All Teams…")
                } else {
                    tr!("No players in roster yet. Add them in Manage All Teams…")
                }),
            );
        } else {
            let rows = players.into_iter().map(|p| {
                let tag = p
                    .number_value()
                    .and_then(|n| team.mention_tag(n, Some(slot.fallback_prefix())));
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .py(px(1.0))
                    .child(
                        div()
                            .w(px(44.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(format!("#{}", p.number.trim())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(12.5))
                            .child(p.name.clone()),
                    )
                    .when_some(tag, |d, tag| {
                        d.child(div().text_size(px(10.5)).text_color(rgb(TEXT_MUTED)).child(format!("@{tag}")))
                    })
            });
            preview = preview.child(
                div()
                    .id(SharedString::from(format!("ms-roster-{}", slot.title())))
                    .h(px((sheet_height - 490.0).max(160.0)))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .children(rows),
            );
        }
        let staff = team.effective_staff();
        if !staff.is_empty() {
            preview = preview.child(div().h(px(1.0)).bg(rgb(CARD_BORDER))).children(staff.into_iter().map(|s| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(12.5))
                            .child(s.trimmed_name().to_string()),
                    )
                    .child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(s.display_role().to_string()))
            }));
        }
        preview.into_any_element()
    }

    /// The team picker button and its popover (`TeamPickerField`, `TeamPickerList`).
    fn render_team_picker_field(&self, draft: &MatchSetupDraft, slot: Slot, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.team_store;
        let selected = draft.selected_team(store, slot);
        let open = draft.picker.as_ref().filter(|(s, _)| *s == slot).map(|(_, state)| state.clone());
        let button = div()
            .id(SharedString::from(format!("ms-picker-{}", slot.title())))
            .flex_1()
            .min_w_0()
            .h(px(26.0))
            .px_2()
            .rounded(px(5.0))
            .bg(rgb(0x34343c))
            .border_1()
            .border_color(rgb(if open.is_some() { ACCENT_BLUE } else { 0x44444e }))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(0x3e3e48)))
            .on_click(cx.listener(move |app, _, _, cx| {
                let store = app.team_store.clone();
                if let Some(d) = app.match_setup_draft_mut() {
                    if d.picker.as_ref().is_some_and(|(s, _)| *s == slot) {
                        d.picker = None;
                    } else {
                        d.open_picker(&store, slot);
                    }
                }
                cx.notify();
            }))
            .child(match selected {
                Some(team) => team_picker_label(team).flex_1().into_any_element(),
                None => div()
                    .flex_1()
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr!("Choose…"))
                    .into_any_element(),
            })
            .child(div().text_size(px(9.0)).text_color(rgb(TEXT_SECONDARY)).child("⌃⌄"));

        let mut field = div().flex().flex_col().child(div().flex().gap_2().child(button));
        if let Some(state) = open {
            field = field.child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(8.0))
                        .child(self.render_team_picker_list(draft, slot, &state, cx)),
                )
                .with_priority(1),
            );
        }
        field.into_any_element()
    }

    fn render_team_picker_list(
        &self,
        draft: &MatchSetupDraft,
        slot: Slot,
        state: &crate::match_setup::PickerState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.team_store;
        let matches = draft.picker_matches(store);
        let selection = draft.selection(slot).map(str::to_string);
        let query = state.query.clone();
        let rows: Vec<AnyElement> = matches
            .iter()
            .map(|team| {
                let id = team.id.clone();
                let highlighted = state.highlighted.as_deref() == Some(team.id.as_str());
                let checked = selection.as_deref() == Some(team.id.as_str());
                div()
                    .id(SharedString::from(format!("ms-pick-{}-{}", slot.title(), team.id)))
                    .h(px(30.0))
                    .px_2()
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .when(highlighted, |d| d.bg(rgba(0x3b82f633)))
                    .hover(|s| s.bg(rgba(0x3b82f626)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let store = app.team_store.clone();
                        if let Some(d) = app.match_setup_draft_mut() {
                            d.picker = None;
                            if d.selection(slot) != Some(id.as_str()) {
                                d.select(&store, slot, Some(id.clone()));
                            }
                        }
                        cx.notify();
                    }))
                    .child(team_picker_label(team).flex_1())
                    .when(!team.members.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(team.members.len().to_string()),
                        )
                    })
                    .child(
                        div()
                            .w(px(12.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if checked { "✓" } else { "" }),
                    )
                    .into_any_element()
            })
            .collect();
        let list_height = (matches.len() as f32 * 31.0 + 12.0).min(340.0);
        div()
            .mt_1()
            .w(px(340.0))
            .rounded(px(8.0))
            .bg(rgb(0x2c2c33))
            .border_1()
            .border_color(rgb(0x44444e))
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .p(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .child(div().text_color(rgb(TEXT_SECONDARY)).child("⌕"))
                    .child(if query.is_empty() {
                        div().text_color(rgb(TEXT_MUTED)).child(tr!("Search by name or sport"))
                    } else {
                        div().text_color(rgb(TEXT_PRIMARY)).child(format!("{query}│"))
                    }),
            )
            .child(div().h(px(1.0)).bg(rgb(0x44444e)))
            .child(if matches.is_empty() {
                div()
                    .min_h(px(80.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(if query.is_empty() {
                        tr!("No teams to choose from").to_string()
                    } else {
                        tr!("No teams match “%@”", query)
                    })
                    .into_any_element()
            } else {
                div()
                    .id(SharedString::from(format!("ms-pick-list-{}", slot.title())))
                    .h(px(list_height))
                    .overflow_y_scroll()
                    .p(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .children(rows)
                    .into_any_element()
            })
            .when(selection.is_some(), |d| {
                d.child(div().h(px(1.0)).bg(rgb(0x44444e))).child(
                    div()
                        .id(SharedString::from(format!("ms-pick-clear-{}", slot.title())))
                        .p(px(10.0))
                        .text_size(px(12.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .cursor_pointer()
                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let store = app.team_store.clone();
                            if let Some(d) = app.match_setup_draft_mut() {
                                d.picker = None;
                                d.select(&store, slot, None);
                            }
                            cx.notify();
                        }))
                        .child(tr!("Clear Selection")),
                )
            })
            .into_any_element()
    }
}
