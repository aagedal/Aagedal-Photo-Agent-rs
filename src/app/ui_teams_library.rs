//! The Teams Library sheet (SwiftUI `TeamsLibraryView` / `TeamsLibraryContent` /
//! `TeamEditorView` @ 8fce56c6): a 256 pt team list (search, sport filter, group by sport) next
//! to the team editor (name, sport, tagging key, kits, roster with Person Names badges and face
//! tiles, coaches & staff). Edits autosave 500 ms after the last change.
//!
//! The roster header, badges, staff editor and face tile are also used by the Teams drawer.

use super::color_picker::{ColorTarget, KitSlot};
use super::team_emblem_view::{team_badge, team_category_badge};
use super::teams_names::{CellEdit, CellTarget, FacePicker, LibrarySheet, TnField};
use super::ui_match_setup::{small_button, sport_glyph};
use super::*;
use crate::l10n::tr;
use gpui::{anchored, deferred};
use crate::teams::{Team, TeamCategory, TeamSport, TeamStaffMember};
use crate::teams_library::{self as lib, KnownPersonOption, MemberBadge};

const LIST_WIDTH: f32 = 256.0;
const ROW_HEIGHT: f32 = 30.0;

impl PhotoApp {
    // ── Opening and closing ─────────────────────────────────────────────────────────────────

    /// Opens the sheet. From Match Setup, closing it puts a single new team into an empty slot.
    pub(crate) fn open_teams_library_sheet(&mut self, from_match_setup: bool, cx: &mut Context<Self>) {
        let ids_before = from_match_setup.then(|| self.team_store.teams.iter().map(|t| t.id.clone()).collect());
        self.teams_names.sheet = Some(LibrarySheet { ids_before });
        self.teams_names.group_by_sport = crate::swift_defaults::shared()
            .bool(lib::GROUP_BY_SPORT_KEY)
            .unwrap_or(false);
        if self.teams_names.selected_team.as_deref().is_none_or(|id| self.team_store.team(id).is_none()) {
            self.teams_names.selected_team = self.selected_team_id.clone().or_else(|| self.team_store.teams.first().map(|t| t.id.clone()));
        }
        if let Some(d) = self.sports.match_setup.as_mut() {
            d.picker = None;
            d.sport_menu_open = false;
        }
        self.active_input = None;
        self.start_team_imports_polling(cx);
        cx.notify();
    }

    /// Drops players and staff that never got a name (the editor's save rule), in memory too.
    fn prune_blank_team_rows(&mut self) {
        for team in &mut self.team_store.teams {
            team.members.retain(|m| !m.name.trim().is_empty());
            team.staff.retain(|s| !s.name.trim().is_empty());
        }
    }

    /// Done / Esc: flush pending edits and, from Match Setup, apply `handleTeamsLibraryDismissed`.
    pub(crate) fn close_teams_library_sheet(&mut self, cx: &mut Context<Self>) {
        self.commit_library_cell();
        self.prune_blank_team_rows();
        self.save_team_library_now();
        let Some(sheet) = self.teams_names.sheet.take() else { return };
        self.stop_team_imports_polling();
        self.teams_names.face_picker = None;
        self.teams_names.color_picker = None;
        self.teams_names.confirm_delete_team = None;
        self.teams_names.roster_menu = None;
        self.team_show_bulk_import = false;
        if matches!(self.active_input, Some(InputFieldId::TeamsNames(_) | InputFieldId::TeamBulkImport)) {
            self.active_input = None;
        }
        if let Some(before) = sheet.ids_before
            && let Some(d) = self.sports.match_setup.as_mut()
        {
            d.library_dismissed(&self.team_store, &before);
        }
        cx.notify();
    }

    // ── Cell edits ──────────────────────────────────────────────────────────────────────────

    fn begin_library_cell(&mut self, target: CellTarget, value: String) {
        self.commit_library_cell();
        let mut buf = TextFieldBuffer::single_line(value.clone());
        buf.set_value(value);
        self.teams_names.cell = Some(CellEdit { target, buf });
        self.active_input = Some(InputFieldId::TeamsNames(TnField::Cell));
    }

    pub(super) fn commit_library_cell(&mut self) {
        if self.teams_names.cell.is_some() {
            self.write_library_cell();
            self.teams_names.cell = None;
            if self.active_input == Some(InputFieldId::TeamsNames(TnField::Cell)) {
                self.active_input = None;
            }
        }
    }

    /// Writes the cell being edited into the library (typing autosaves).
    pub(super) fn apply_library_cell(&mut self, cx: &mut Context<Self>) {
        if self.write_library_cell() {
            self.schedule_team_library_save(cx);
        }
    }

    fn write_library_cell(&mut self) -> bool {
        let Some(edit) = self.teams_names.cell.as_ref() else { return false };
        let value = edit.buf.value.clone();
        let target = edit.target.clone();
        let Some(team) = self.team_store.team_mut(target.team_id()) else { return false };
        match target {
            CellTarget::TeamName { .. } => team.name = value,
            CellTarget::TaggingKey { .. } => {
                team.tagging_key = (!value.trim().is_empty()).then(|| value.trim().to_string());
            }
            CellTarget::PlayerNumber { member_id, .. } => {
                let digits: String = value.chars().filter(char::is_ascii_digit).collect();
                if let Some(m) = team.members.iter_mut().find(|m| m.id == member_id) {
                    m.number = digits.trim_start_matches('0').to_string();
                    if m.number.is_empty() && !digits.is_empty() {
                        m.number = "0".into();
                    }
                }
            }
            CellTarget::PlayerName { member_id, .. } => {
                if let Some(m) = team.members.iter_mut().find(|m| m.id == member_id) {
                    m.name = value;
                }
            }
            CellTarget::StaffName { staff_id, .. } => {
                if let Some(s) = team.staff.iter_mut().find(|s| s.id == staff_id) {
                    s.name = value;
                }
            }
            CellTarget::StaffRole { staff_id, .. } => {
                if let Some(s) = team.staff.iter_mut().find(|s| s.id == staff_id) {
                    s.role = value;
                }
            }
        }
        true
    }

    /// A text cell: the field while editing, else its value in a field-like box.
    fn render_library_cell(
        &self,
        id: String,
        target: CellTarget,
        value: &str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if let Some(edit) = self.teams_names.cell.as_ref()
            && edit.target == target
        {
            return self
                .render_text_box(InputFieldId::TeamsNames(TnField::Cell), &edit.buf, placeholder, false, cx)
                .into_any_element();
        }
        let empty = value.trim().is_empty();
        let shown = if empty { placeholder.to_string() } else { value.to_string() };
        let value = value.to_string();
        div()
            .id(ElementId::Name(id.into()))
            .w_full()
            .min_h(px(26.0))
            .py_1()
            .px_2()
            .rounded_sm()
            .bg(rgb(BG_INPUT))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .text_xs()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_color(rgb(if empty { TEXT_MUTED } else { TEXT_PRIMARY }))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, _, cx| {
                    app.begin_library_cell(target.clone(), value.clone());
                    cx.notify();
                }),
            )
            .child(shown)
            .into_any_element()
    }

    // ── Shared pieces (sheet and drawer) ────────────────────────────────────────────────────

    /// "Roster (N) · M not in Person Names" and the "Add to Person Names…" button.
    pub(crate) fn render_team_person_names_header(&self, team: &Team, cx: &mut Context<Self>) -> gpui::AnyElement {
        let links_active = self.person_names_links_active();
        let missing = if links_active {
            lib::missing_count(self.cached_person_names_resolver(), &team.name, &team.members)
        } else {
            0
        };
        let can_add = lib::can_add_to_person_names(team);
        let team_id = team.id.clone();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(lib::roster_header(team.members.len(), missing)),
            )
            .when(self.person_names_can_add(), |d| {
                d.child(
                    div()
                        .id(ElementId::Name(format!("pn-add-team-{}", team.id).into()))
                        .text_size(px(11.0))
                        .text_color(rgb(if can_add { 0x93c5fd } else { TEXT_MUTED }))
                        .tooltip(make_tooltip(tr(lib::add_to_person_names_help(can_add))))
                        .when(can_add, |d| {
                            d.cursor_pointer().hover(|s| s.text_color(rgb(0xbfdbfe))).on_click(cx.listener(
                                move |app, _, _, cx| {
                                    app.commit_library_cell();
                                    app.open_person_names_import(&team_id, None);
                                    cx.notify();
                                },
                            ))
                        })
                        .child(tr!("Add to Person Names…")),
                )
            })
            .into_any_element()
    }

    /// The 18 pt Person Names badge column for a player or staff name (only while Person Names
    /// is in use). Missing and ambiguous names open the import with that member ticked.
    pub(crate) fn render_member_badge(
        &self,
        team: &Team,
        member_id: &str,
        member_name: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.person_names_links_active() {
            return None;
        }
        let badge = lib::member_badge(self.cached_person_names_resolver(), member_name, &team.name);
        let column = div().w(px(18.0)).flex_none().flex().justify_center();
        let Some(badge) = badge else {
            return Some(column.into_any_element());
        };
        let tooltip = badge.tooltip(member_name, &team.name);
        let (glyph, color) = match &badge {
            MemberBadge::NotFound => ("?", TEXT_SECONDARY),
            MemberBadge::Ambiguous => ("⧉", ACCENT_ORANGE),
            MemberBadge::ViaSynonym(_) => ("⇄", ACCENT_BLUE),
        };
        let can_add = lib::can_add_to_person_names(team) && self.person_names_can_add();
        let opens = badge.opens_import();
        let team_id = team.id.clone();
        let member_id = member_id.to_string();
        Some(
            column
                .child(
                    div()
                        .id(ElementId::Name(format!("pn-badge-{member_id}").into()))
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(color))
                        .tooltip(make_tooltip(tooltip))
                        .when(opens && can_add, |d| {
                            d.cursor_pointer().on_click(cx.listener(move |app, _, _, cx| {
                                app.commit_library_cell();
                                app.open_person_names_import(&team_id, Some(member_id.clone()));
                                cx.notify();
                            }))
                        })
                        .child(glyph),
                )
                .into_any_element(),
        )
    }

    /// "Coaches & Staff (N)": inline Name / Role fields, badges, remove, "Add coach or staff".
    pub(crate) fn render_team_staff_editor(&self, team: &Team, cx: &mut Context<Self>) -> gpui::AnyElement {
        let rows: Vec<gpui::AnyElement> = team
            .staff
            .iter()
            .map(|member| {
                let team_id = team.id.clone();
                let staff_id = member.id.clone();
                let name_cell = self.render_library_cell(
                    format!("staff-name-{staff_id}"),
                    CellTarget::StaffName { team_id: team_id.clone(), staff_id: staff_id.clone() },
                    &member.name,
                    tr!("Name"),
                    cx,
                );
                let role_cell = self.render_library_cell(
                    format!("staff-role-{staff_id}"),
                    CellTarget::StaffRole { team_id: team_id.clone(), staff_id: staff_id.clone() },
                    &member.role,
                    TeamStaffMember::DEFAULT_ROLE,
                    cx,
                );
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(div().flex_1().min_w_0().child(name_cell))
                    .children(self.render_member_badge(team, &staff_id, &member.name, cx))
                    .child(div().w(px(160.0)).flex_none().child(role_cell))
                    .child(
                        div()
                            .id(ElementId::Name(format!("staff-rm-{staff_id}").into()))
                            .w(px(22.0))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .hover(|s| s.text_color(rgb(0xe5484d)))
                            .cursor_pointer()
                            .tooltip(make_tooltip(tr!("Remove from staff")))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.commit_library_cell();
                                let index = app
                                    .team_store
                                    .team(&team_id)
                                    .and_then(|t| t.staff.iter().position(|s| s.id == staff_id));
                                if let Some(index) = index
                                    && app.team_store.remove_staff(&team_id, index)
                                {
                                    app.schedule_team_library_save(cx);
                                }
                                cx.notify();
                            }))
                            .child("⊖"),
                    )
                    .into_any_element()
            })
            .collect();
        let team_id = team.id.clone();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(tr!("Coaches & Staff (%lld)", team.staff.len())),
            )
            .children(rows)
            .child(
                div()
                    .id(ElementId::Name(format!("staff-add-{}", team.id).into()))
                    .text_size(px(11.0))
                    .text_color(rgb(0x93c5fd))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(0xbfdbfe)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.commit_library_cell();
                        let Some(team) = app.team_store.team_mut(&team_id) else { return };
                        let member = TeamStaffMember::new("", lib::new_staff_role(team.staff.len()));
                        let staff_id = member.id.clone();
                        team.staff.push(member);
                        // A blank row isn't saved until it has a name (the editor's save rule).
                        app.begin_library_cell(CellTarget::StaffName { team_id: team_id.clone(), staff_id }, String::new());
                        cx.notify();
                    }))
                    .child(format!("+ {}", tr!("Add coach or staff"))),
            )
            .into_any_element()
    }

    /// A player's face tile and its Known Person picker (`PlayerFaceTileButton`).
    pub(crate) fn render_player_face_tile(&self, team_id: &str, member: &TeamMember, cx: &mut Context<Self>) -> gpui::AnyElement {
        let linked = member
            .known_person_id
            .as_deref()
            .and_then(crate::face_id::FaceId::parse)
            .and_then(|id| self.known_people.person(id));
        let thumb = linked.and_then(|p| self.known_people.existing_person_thumbnail_path(p.id));
        let open = self
            .teams_names
            .face_picker
            .as_ref()
            .is_some_and(|f| f.team_id == team_id && f.member_id == member.id);
        let help = lib::face_tile_help(linked.map(|p| p.name.as_str()));
        let (tid, mid) = (team_id.to_string(), member.id.clone());
        let tile = div()
            .id(ElementId::Name(format!("face-tile-{}", member.id).into()))
            .size(px(ROW_HEIGHT))
            .flex_none()
            .relative()
            .rounded(px(6.0))
            .overflow_hidden()
            .border_1()
            .border_color(if open { rgb(ACCENT_BLUE) } else { rgb(0x4a4a55) })
            .bg(rgba(0xffffff0a))
            .cursor_pointer()
            .tooltip(make_tooltip(help))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                app.commit_library_cell();
                let same = app
                    .teams_names
                    .face_picker
                    .as_ref()
                    .is_some_and(|f| f.team_id == tid && f.member_id == mid);
                app.teams_names.face_picker = (!same).then(|| FacePicker { team_id: tid.clone(), member_id: mid.clone() });
                app.teams_names.face_search.clear();
                app.active_input = (!same).then_some(InputFieldId::TeamsNames(TnField::FaceSearch));
                cx.notify();
            }))
            .child(match (linked, thumb) {
                (_, Some(path)) => img(path).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                (Some(p), None) => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(p.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
                    .into_any_element(),
                (None, None) => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child("+")
                    .into_any_element(),
            })
            .when(linked.is_some(), |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(1.0))
                        .bottom(px(0.0))
                        .text_size(px(9.0))
                        .text_color(rgb(ACCENT_GREEN))
                        .child("●"),
                )
            });
        div()
            .child(tile)
            .when(open, |d| {
                d.child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.0))
                            .child(self.render_known_person_picker(team_id, member, cx)),
                    )
                    .with_priority(2),
                )
            })
            .into_any_element()
    }

    fn known_person_options(&self) -> Vec<KnownPersonOption> {
        let mut people: Vec<KnownPersonOption> = self
            .known_people
            .people
            .iter()
            .map(|p| KnownPersonOption { id: p.id.to_string(), name: p.name.clone() })
            .collect();
        people.sort_by_key(|p| p.name.to_lowercase());
        people
    }

    /// Links (or unlinks) a player's face. Picking fills an empty player name.
    fn link_player_face(&mut self, person: Option<KnownPersonOption>, cx: &mut Context<Self>) {
        let Some(picker) = self.teams_names.face_picker.take() else { return };
        if self.active_input == Some(InputFieldId::TeamsNames(TnField::FaceSearch)) {
            self.active_input = None;
        }
        let Some(team) = self.team_store.team_mut(&picker.team_id) else { return };
        let Some(member) = team.members.iter_mut().find(|m| m.id == picker.member_id) else { return };
        match person {
            Some(p) => {
                member.known_person_id = Some(p.id);
                if member.name.trim().is_empty() {
                    member.name = p.name;
                }
            }
            None => member.known_person_id = None,
        }
        self.schedule_team_library_save(cx);
        cx.notify();
    }

    pub(super) fn pick_first_face_option(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.teams_names.face_picker.as_ref() else { return };
        let player_name = self
            .team_store
            .team(&picker.team_id)
            .and_then(|t| t.members.iter().find(|m| m.id == picker.member_id))
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let people = self.known_person_options();
        let search = self.teams_names.face_search.value.clone();
        let first = lib::suggested_matches(&player_name, &search, &people)
            .into_iter()
            .chain(lib::filtered_people(&player_name, &search, &people))
            .next()
            .cloned();
        if first.is_some() {
            self.link_player_face(first, cx);
        }
    }

    fn render_known_person_picker(&self, _team_id: &str, member: &TeamMember, cx: &mut Context<Self>) -> gpui::AnyElement {
        let people = self.known_person_options();
        let search = self.teams_names.face_search.value.clone();
        let suggested: Vec<KnownPersonOption> = lib::suggested_matches(&member.name, &search, &people).into_iter().cloned().collect();
        let rest: Vec<KnownPersonOption> = lib::filtered_people(&member.name, &search, &people).into_iter().cloned().collect();
        let linked = member.known_person_id.clone();
        let person_row = |prefix: &str, p: KnownPersonOption, cx: &mut Context<Self>| {
            let selected = linked.as_deref().is_some_and(|l| crate::teams::ids_match(l, &p.id));
            div()
                .id(ElementId::Name(format!("kp-pick-{prefix}-{}", p.id).into()))
                .px_2()
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(12.0))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0x3b82f633)))
                .child(format!("{}{}", if selected { "✓ " } else { "" }, p.name))
                .on_click(cx.listener(move |app, _, _, cx| app.link_player_face(Some(p.clone()), cx)))
        };
        let mut list: Vec<gpui::AnyElement> = Vec::new();
        if people.is_empty() {
            list.push(div().p_2().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("No Known People")).into_any_element());
        } else if suggested.is_empty() && rest.is_empty() {
            list.push(div().p_2().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("No Matches")).into_any_element());
        } else {
            if !suggested.is_empty() {
                list.push(div().px_2().pt_1().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Suggested Match")).into_any_element());
                for p in suggested {
                    list.push(person_row("s", p, cx).into_any_element());
                }
            }
            for p in rest {
                list.push(person_row("r", p, cx).into_any_element());
            }
        }
        div()
            .id("kp-picker-popover")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(260.0))
            .max_h(px(360.0))
            .p(px(8.0))
            .rounded(px(8.0))
            .bg(rgb(0x2a2a31))
            .border_1()
            .border_color(rgb(0x44444c))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.render_text_box(
                InputFieldId::TeamsNames(TnField::FaceSearch),
                &self.teams_names.face_search,
                tr!("Search known people…"),
                false,
                cx,
            ))
            .child(div().id("kp-picker-list").flex_1().min_h_0().overflow_y_scroll().children(list))
            .when(linked.is_some(), |d| {
                d.child(
                    div()
                        .id("kp-picker-unlink")
                        .px_2()
                        .py(px(3.0))
                        .text_size(px(12.0))
                        .text_color(rgb(0xef4444))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| app.link_player_face(None, cx)))
                        .child(tr!("Unlink Face")),
                )
            })
            .into_any_element()
    }

    // ── The sheet ───────────────────────────────────────────────────────────────────────────

    pub(super) fn render_teams_library_sheet(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.teams_names.sheet.as_ref()?;
        let vp = window.viewport_size();
        // Most of the window, so the team list and a long roster both have room (SwiftUI
        // ebe7aff1: 85 % × 88 % of the screen, 820…1400 × 480…1100 pt), never past its edges.
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let width = (vw * 0.85).clamp(820.0, 1400.0).min(vw - 24.0);
        let height = (vh * 0.88).clamp(480.0, 1100.0).min(vh - 24.0);
        let editor = self
            .teams_names
            .selected_team
            .as_deref()
            .and_then(|id| self.team_store.team(id))
            .map(|team| self.render_library_editor(team, cx))
            .unwrap_or_else(|| {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(if self.team_store.teams.is_empty() { tr!("Add a team with +") } else { tr!("Select a team") })
                    .into_any_element()
            });
        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .p(px(12.0))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .when_some(self.teams_names.save_error.clone(), |d, e| {
                d.child(div().flex_1().text_size(px(11.0)).text_color(rgb(0xef4444)).child(e))
            })
            .child(div().flex_1())
            .child(
                div()
                    .id("teams-library-done")
                    .px_3()
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .bg(rgb(ACCENT_BLUE))
                    .text_size(px(11.5))
                    .text_color(rgb(0xffffff))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| app.close_teams_library_sheet(cx)))
                    .child(tr!("Done")),
            );
        Some(
            div()
                .id("teams-library-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000099))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("teams-library-sheet")
                        .w(px(width))
                        .h(px(height))
                        .rounded_lg()
                        .bg(rgb(0x1e1e23))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .text_color(rgb(TEXT_PRIMARY))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .child(self.render_library_list_pane(cx))
                                .child(div().w(px(1.0)).h_full().bg(rgb(BORDER_SUBTLE)))
                                .child(div().flex_1().min_w_0().h_full().child(editor)),
                        )
                        .child(footer),
                )
                .children(self.render_team_import_review(cx))
                .into_any_element(),
        )
    }

    fn render_library_list_pane(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tn = &self.teams_names;
        let teams = lib::filtered_teams(&self.team_store, &tn.search.value, tn.sport_filter);
        let present = lib::present_sports(&self.team_store);
        let grouped = tn.group_by_sport;
        let search = self.render_text_box(InputFieldId::TeamsNames(TnField::LibrarySearch), &tn.search, tr!("Search teams"), false, cx).into_any_element();

        let filter_label = format!(
            "{} {} ▾",
            tn.sport_filter.map_or("⏷", sport_glyph),
            tr(lib::sport_filter_label(tn.sport_filter))
        );
        let sport_menu = tn.sport_menu_open.then(|| {
            let entry = |id: String, label: String, sport: Option<TeamSport>, checked: bool, cx: &mut Context<Self>| {
                div()
                    .id(ElementId::Name(id.into()))
                    .px_2()
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0x3b82f633)))
                    .child(format!("{}{label}", if checked { "✓ " } else { "   " }))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.teams_names.sport_filter = sport;
                        app.teams_names.sport_menu_open = false;
                        cx.notify();
                    }))
            };
            let mut items = vec![entry("tl-sport-all".into(), tr!("All sports").into(), None, tn.sport_filter.is_none(), cx).into_any_element()];
            if !present.is_empty() {
                items.push(div().h(px(1.0)).my_1().bg(rgb(0x44444c)).into_any_element());
            }
            for sport in &present {
                items.push(
                    entry(
                        format!("tl-sport-{}", sport.raw_value()),
                        format!("{} {}", sport_glyph(*sport), tr(sport.display_name())),
                        Some(*sport),
                        tn.sport_filter == Some(*sport),
                        cx,
                    )
                    .into_any_element(),
                );
            }
            div()
                .id("tl-sport-menu")
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .min_w(px(170.0))
                .p(px(4.0))
                .rounded(px(6.0))
                .bg(rgb(0x2a2a31))
                .border_1()
                .border_color(rgb(0x44444c))
                .shadow_lg()
                .children(items)
        });

        let controls = div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .child(
                        div()
                            .id("tl-sport-filter")
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip(tr!("Show only teams from one sport")))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.teams_names.sport_menu_open = !app.teams_names.sport_menu_open;
                                cx.notify();
                            }))
                            .child(filter_label),
                    )
                    .when_some(sport_menu, |d, menu| {
                        d.child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(menu)).with_priority(2))
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("tl-group-toggle")
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .text_size(px(11.0))
                    .when(grouped, |d| d.bg(rgba(0x3b82f624)))
                    .text_color(rgb(if grouped { ACCENT_BLUE } else { TEXT_SECONDARY }))
                    .cursor_pointer()
                    .tooltip(make_tooltip(tr(lib::group_toggle_help(grouped))))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.teams_names.group_by_sport = !app.teams_names.group_by_sport;
                        let value = app.teams_names.group_by_sport;
                        if let Err(e) = crate::swift_defaults::shared().set_bool(lib::GROUP_BY_SPORT_KEY, value) {
                            eprintln!("Couldn't save the Teams list grouping: {e}");
                        }
                        cx.notify();
                    }))
                    .child("▤"),
            );

        let mut list: Vec<gpui::AnyElement> = Vec::new();
        if grouped {
            for (sport, group) in lib::grouped_by_sport(&teams) {
                list.push(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(format!("{} {}", sport_glyph(sport), lib::group_header(sport, group.len())))
                        .into_any_element(),
                );
                for team in group {
                    list.push(self.render_library_team_row(team, false, cx));
                }
            }
        } else {
            for team in teams {
                list.push(self.render_library_team_row(team, true, cx));
            }
        }

        let selected = tn.selected_team.clone();
        let confirm = tn.confirm_delete_team.clone();
        let bottom = div()
            .flex()
            .items_center()
            .gap_1()
            .p(px(6.0))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                small_button("tl-add-team", "+", true)
                    .tooltip(make_tooltip(tr!("Add a team")))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.commit_library_cell();
                        // Clear filters so the new team is visible.
                        app.teams_names.search.clear();
                        app.teams_names.sport_filter = None;
                        let mut team = Team::new_blank("");
                        team.primary_color = crate::teams::KitColor::from_rgb([0.2, 0.4, 0.9]);
                        let id = app.team_store.upsert_team(team);
                        app.teams_names.selected_team = Some(id.clone());
                        app.save_team_library_now();
                        app.begin_library_cell(CellTarget::TeamName { team_id: id }, String::new());
                        cx.notify();
                    })),
            )
            .child(
                small_button("tl-delete-team", "🗑", selected.is_some())
                    .tooltip(make_tooltip(tr!("Delete the selected team")))
                    .when(selected.is_some(), |d| {
                        d.on_click(cx.listener(|app, _, _, cx| {
                            app.teams_names.confirm_delete_team = app.teams_names.selected_team.clone();
                            cx.notify();
                        }))
                    }),
            )
            .when(confirm.is_none(), |d| {
                d.child(div().flex_1())
                    .child(self.render_review_imports_button(cx))
                    .child(self.render_team_bundle_buttons(cx))
            })
            .when_some(confirm, |d, id| {
                let name = self.team_store.team(&id).map(|t| t.display_name().to_string()).unwrap_or_default();
                d.child(div().flex_1().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Delete “%@”?", name)))
                    .child(small_button("tl-delete-cancel", tr!("Cancel"), true).on_click(cx.listener(|app, _, _, cx| {
                        app.teams_names.confirm_delete_team = None;
                        cx.notify();
                    })))
                    .child(small_button("tl-delete-confirm", tr!("Delete"), true).text_color(rgb(0xef4444)).on_click(cx.listener(
                        move |app, _, _, cx| {
                            app.commit_library_cell();
                            app.teams_names.confirm_delete_team = None;
                            if app.team_store.delete_team(&id) {
                                app.teams_names.selected_team = None;
                                app.save_team_library_now();
                            }
                            cx.notify();
                        },
                    )))
            });

        div()
            .w(px(LIST_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .children(self.render_pending_imports_banner(cx))
            .child(div().p(px(8.0)).flex().flex_col().gap(px(6.0)).child(search).child(controls))
            .child(div().h(px(1.0)).bg(rgb(BORDER_SUBTLE)))
            .child(div().id("tl-list").flex_1().min_h_0().overflow_y_scroll().p(px(4.0)).children(list))
            .child(bottom)
            .into_any_element()
    }

    fn render_library_team_row(&self, team: &Team, shows_sport: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let selected = self.teams_names.selected_team.as_deref() == Some(team.id.as_str());
        let id = team.id.clone();
        let sport = team.effective_sport();
        div()
            .id(ElementId::Name(format!("tl-row-{}", team.id).into()))
            .px_2()
            .py(px(4.0))
            .rounded(px(5.0))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .when(selected, |d| d.bg(rgba(0x3b82f640)))
            .when(!selected, |d| d.hover(|s| s.bg(rgba(0xffffff0d))))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.commit_library_cell();
                app.prune_blank_team_rows();
                app.teams_names.face_picker = None;
                app.teams_names.selected_team = Some(id.clone());
                app.selected_team_id = Some(id.clone());
                cx.notify();
            }))
            .child(team_badge(team, 14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(12.5))
                                    .child(team.display_name().to_string()),
                            )
                            .children(team_category_badge(team.category))
                            .when_some(team.effective_tagging_key(), |d, key| {
                                d.child(
                                    div()
                                        .px(px(4.0))
                                        .rounded_full()
                                        .bg(rgba(0x3b82f61f))
                                        .text_size(px(9.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(ACCENT_BLUE))
                                        .child(format!("@{key}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(lib::row_subtitle(team, shows_sport)),
                    ),
            )
            .child(self.render_team_active_star(&team.id, cx))
            .child(
                div()
                    .id(ElementId::Name(format!("tl-row-sport-{}", team.id).into()))
                    .w(px(18.0))
                    .flex_none()
                    .text_size(px(12.0))
                    .tooltip(make_tooltip(tr(sport.display_name())))
                    .child(sport_glyph(sport)),
            )
            .into_any_element()
    }

    /// The team's women / men / mixed category (SwiftUI's Category picker, PR #189), as a
    /// segmented row: Unspecified, Women, Men, Mixed.
    fn render_library_category_row(&self, team: &Team, cx: &mut Context<Self>) -> gpui::AnyElement {
        let options: [(Option<TeamCategory>, &'static str); 4] = [
            (None, tr!("Unspecified")),
            (Some(TeamCategory::Women), TeamCategory::Women.display_name()),
            (Some(TeamCategory::Men), TeamCategory::Men.display_name()),
            (Some(TeamCategory::Mixed), TeamCategory::Mixed.display_name()),
        ];
        let buttons = options.into_iter().map(|(category, title)| {
            let tid = team.id.clone();
            let selected = team.category == category;
            let raw = category.map_or("none", |c| c.raw_value());
            div()
                .id(ElementId::Name(format!("tl-team-category-{raw}").into()))
                .px_2()
                .py(px(3.0))
                .text_size(px(11.0))
                .cursor_pointer()
                .when(selected, |d| d.bg(rgba(0x3b82f655)).text_color(rgb(TEXT_PRIMARY)))
                .when(!selected, |d| d.text_color(rgb(TEXT_SECONDARY)).hover(|s| s.bg(rgba(0xffffff12))))
                .child(title)
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(team) = app.team_store.team_mut(&tid)
                        && team.category != category
                    {
                        team.category = category;
                        app.schedule_team_library_save(cx);
                    }
                    cx.notify();
                }))
        });
        div()
            .id("tl-category-row")
            .flex()
            .items_center()
            .tooltip(make_tooltip(tr!(
                "Women, men or mixed. Captions can write it with {teamCategory}, so keep it out of the team name."
            )))
            .child(div().w(px(150.0)).flex_none().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Category")))
            .child(
                div()
                    .flex()
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(rgb(0x44444e))
                    .bg(rgb(0x2a2a30))
                    .overflow_hidden()
                    .children(buttons),
            )
            .into_any_element()
    }

    /// "The name still says the category." with a Rename button, when the (typed) name ends in
    /// the category just chosen, e.g. "Norge (Kvinner)" with Women (SwiftUI PR #189).
    fn render_library_category_name_hint(&self, team: &Team, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let category = team.category?;
        let tid = team.id.clone();
        let typed_name = match self.teams_names.cell.as_ref() {
            Some(edit) if edit.target == (CellTarget::TeamName { team_id: tid.clone() }) => edit.buf.value.clone(),
            _ => team.name.clone(),
        };
        let (base, said) = TeamCategory::split_trailing_category(&typed_name)?;
        if said != category {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pl(px(150.0))
                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("The name still says the category.")))
                .child(small_button("tl-category-rename", tr!("Rename to “%@”", base), true).on_click(cx.listener(
                    move |app, _, _, cx| {
                        app.commit_library_cell();
                        if let Some(team) = app.team_store.team_mut(&tid) {
                            team.name = base.clone();
                            app.schedule_team_library_save(cx);
                        }
                        cx.notify();
                    },
                )))
                .into_any_element(),
        )
    }

    fn render_library_editor(&self, team: &Team, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tid = team.id.clone();
        let label = |text: &'static str| div().w(px(150.0)).flex_none().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(text);
        let name_cell = self.render_library_cell(
            format!("tl-name-{tid}"),
            CellTarget::TeamName { team_id: tid.clone() },
            &team.name,
            tr!("Name"),
            cx,
        );
        let key_cell = self.render_library_cell(
            format!("tl-key-{tid}"),
            CellTarget::TaggingKey { team_id: tid.clone() },
            team.tagging_key.as_deref().unwrap_or(""),
            tr!("e.g. vg (2–4 letters)"),
            cx,
        );
        let typed_key = match self.teams_names.cell.as_ref() {
            Some(edit) if edit.target == (CellTarget::TaggingKey { team_id: tid.clone() }) => edit.buf.value.clone(),
            _ => team.tagging_key.clone().unwrap_or_default(),
        };
        let key_preview = match crate::teams::sanitized_tagging_key(&typed_key) {
            Some(key) => Some((format!("@{key}7"), ACCENT_BLUE)),
            None if !typed_key.trim().is_empty() => Some((tr!("2–4 letters").to_string(), ACCENT_ORANGE)),
            None => None,
        };

        let sport = team.effective_sport();
        let sport_menu = self.teams_names.team_sport_menu_open.then(|| {
            div()
                .id("tl-team-sport-menu")
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .min_w(px(180.0))
                .p(px(4.0))
                .rounded(px(6.0))
                .bg(rgb(0x2a2a31))
                .border_1()
                .border_color(rgb(0x44444c))
                .shadow_lg()
                .children(TeamSport::ALL.iter().map(|s| {
                    let s = *s;
                    let tid = tid.clone();
                    div()
                        .id(ElementId::Name(format!("tl-team-sport-{}", s.raw_value()).into()))
                        .px_2()
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .text_size(px(12.0))
                        .cursor_pointer()
                        .hover(|st| st.bg(rgba(0x3b82f633)))
                        .child(format!("{}{} {}", if s == sport { "✓ " } else { "   " }, sport_glyph(s), tr(s.display_name())))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(team) = app.team_store.team_mut(&tid) {
                                team.sport = Some(s);
                                app.schedule_team_library_save(cx);
                            }
                            app.teams_names.team_sport_menu_open = false;
                            cx.notify();
                        }))
                }))
        });

        let kit_row = |label_text: &'static str, slot: KitSlot, color: Option<crate::teams::KitColor>, toggle: Option<&'static str>, cx: &mut Context<Self>| {
            let tid = tid.clone();
            let mut row = div().flex().flex_col().gap_1();
            if let Some(toggle_label) = toggle {
                let on = color.is_some();
                let tid_t = tid.clone();
                row = row.child(
                    div()
                        .id(ElementId::Name(format!("tl-kit-toggle-{slot:?}").into()))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(team) = app.team_store.team_mut(&tid_t) {
                                match slot {
                                    KitSlot::Secondary => {
                                        team.secondary_color = if on { None } else { Some(crate::teams::KitColor::from_rgb([0.95, 0.95, 0.95])) }
                                    }
                                    KitSlot::Goalkeeper => {
                                        team.goalkeeper_color = if on { None } else { Some(crate::teams::KitColor::from_rgb([0.9, 0.8, 0.1])) }
                                    }
                                    KitSlot::Primary => {}
                                }
                                app.schedule_team_library_save(cx);
                            }
                            cx.notify();
                        }))
                        .child(div().text_size(px(14.0)).child(if on { "☑" } else { "☐" }))
                        .child(toggle_label),
                );
            }
            if let Some(color) = color {
                row = row.child(
                    div()
                        .flex()
                        .items_center()
                        .child(label(label_text))
                        .child(self.render_color_well(
                            format!("tl-kit-{slot:?}-{tid}"),
                            ColorTarget::Team { team_id: tid.clone(), kit: slot },
                            color,
                            18.0,
                            None,
                            cx,
                        )),
                );
            }
            row
        };

        let team_section = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().text_size(px(11.0)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT_SECONDARY)).child(tr!("Team")))
            .child(div().flex().items_center().child(label(tr!("Name"))).child(div().flex_1().child(name_cell)))
            .child(
                div().flex().items_center().child(label(tr!("Sport"))).child(
                    div()
                        .child(
                            small_button("tl-team-sport", format!("{} {} ▾", sport_glyph(sport), tr(sport.display_name())), true)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.teams_names.team_sport_menu_open = !app.teams_names.team_sport_menu_open;
                                    cx.notify();
                                })),
                        )
                        .when_some(sport_menu, |d, menu| {
                            d.child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(menu)).with_priority(2))
                        }),
                ),
            )
            .child(self.render_library_category_row(team, cx))
            .children(self.render_library_category_name_hint(team, cx))
            .child(
                div()
                    .id("tl-key-row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .tooltip(make_tooltip(tr!(
                        "Optional 2–4 letter prefix for @ mentions in captions (e.g. @vg7). Home and away teams always also work as @h7 and @a7."
                    )))
                    .child(label(tr!("Tagging key")))
                    .child(div().flex_1().child(key_cell))
                    .when_some(key_preview, |d, (text, color)| {
                        d.child(div().text_size(px(10.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(color)).child(text))
                    }),
            )
            .child(kit_row(tr!("Home kit colour"), KitSlot::Primary, Some(team.primary_color), None, cx))
            .child(kit_row(tr!("Away kit colour"), KitSlot::Secondary, team.secondary_color, Some(tr!("Has an alternate (away) kit")), cx))
            .child(kit_row(tr!("Goalkeeper colour"), KitSlot::Goalkeeper, team.goalkeeper_color, Some(tr!("Goalkeeper wears a different colour")), cx));

        let key = team.effective_tagging_key();
        let roster_rows: Vec<gpui::AnyElement> = team
            .members
            .iter()
            .map(|member| {
                let mid = member.id.clone();
                let number_cell = self.render_library_cell(
                    format!("tl-num-{mid}"),
                    CellTarget::PlayerNumber { team_id: tid.clone(), member_id: mid.clone() },
                    &member.number,
                    tr!("No."),
                    cx,
                );
                let name_cell = self.render_library_cell(
                    format!("tl-player-{mid}"),
                    CellTarget::PlayerName { team_id: tid.clone(), member_id: mid.clone() },
                    &member.name,
                    tr!("Player name"),
                    cx,
                );
                let tid_rm = tid.clone();
                let mid_rm = mid.clone();
                let number = member.number.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().w(px(56.0)).flex_none().child(number_cell))
                    .child(div().flex_1().min_w_0().child(name_cell))
                    .children(self.render_member_badge(team, &mid, &member.name, cx))
                    .when_some(key.clone().filter(|_| !number.is_empty()), |d, key| {
                        let tag = format!("@{key}{number}");
                        d.child(
                            div()
                                .id(ElementId::Name(format!("tl-tag-{mid}").into()))
                                .px(px(4.0))
                                .rounded_full()
                                .bg(rgba(0x3b82f61f))
                                .text_size(px(9.5))
                                .text_color(rgb(ACCENT_BLUE))
                                .tooltip(make_tooltip(tr!("Type @%@%lld in a caption to insert this player", key, number)))
                                .child(tag),
                        )
                    })
                    .child(self.render_player_face_tile(&tid, member, cx))
                    .child(
                        div()
                            .id(ElementId::Name(format!("tl-rm-{mid}").into()))
                            .w(px(22.0))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .hover(|s| s.text_color(rgb(0xe5484d)))
                            .cursor_pointer()
                            .tooltip(make_tooltip(tr!("Remove player %lld", number)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.commit_library_cell();
                                if let Some(team) = app.team_store.team_mut(&tid_rm) {
                                    team.members.retain(|m| m.id != mid_rm);
                                    app.schedule_team_library_save(cx);
                                }
                                cx.notify();
                            }))
                            .child("⊖"),
                    )
                    .into_any_element()
            })
            .collect();
        let tid_add = tid.clone();
        let roster_section = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.render_team_person_names_header(team, cx))
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(div().w(px(56.0)).flex().justify_center().child(tr!("No.")))
                    .child(div().flex_1().child(tr!("Player")))
                    .child(div().w(px(ROW_HEIGHT)).flex().justify_center().child(tr!("Face")))
                    .child(div().w(px(22.0))),
            )
            .children(roster_rows)
            .child(
                div()
                    .id("tl-add-player")
                    .text_size(px(11.0))
                    .text_color(rgb(0x93c5fd))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(0xbfdbfe)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.commit_library_cell();
                        let Some(team) = app.team_store.team_mut(&tid_add) else { return };
                        let next = team.members.iter().filter_map(|m| m.number_value()).max().unwrap_or(0) + 1;
                        let member = TeamMember::player(next.to_string(), "");
                        let member_id = member.id.clone();
                        team.members.push(member);
                        app.begin_library_cell(CellTarget::PlayerName { team_id: tid_add.clone(), member_id }, String::new());
                        cx.notify();
                    }))
                    .child(format!("+ {}", tr!("Add player"))),
            )
            .child(self.render_roster_transfer(team, cx));

        div()
            .id(ElementId::Name(format!("tl-editor-{}", team.id).into()))
            .size_full()
            .overflow_y_scroll()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(team_section)
            .child(self.render_team_emblem_section(team, cx))
            .child(roster_section)
            .child(self.render_team_staff_editor(team, cx))
            .into_any_element()
    }
}
