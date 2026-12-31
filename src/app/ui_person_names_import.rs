//! "Add “team” to Person Names" preview sheet (SwiftUI `PersonNamesTeamImportSheet` @
//! 8fce56c6). Nothing is written until Add, and then as one save against the list the preview
//! was built from; an outside change rebuilds the preview and asks to press Add again.

use super::teams_names::TnField;
use super::ui_match_setup::small_button;
use super::*;
use crate::l10n::tr;
use gpui::{anchored, deferred};
use crate::person_names_team_import::{
    self as import, Decision, Member, PERSON_NAMES_CHANGED_MESSAGE,
    PERSON_NAMES_UNREADABLE_MESSAGE, Row, RowState,
};
use crate::person_names_vocabulary::{
    CategoryLanguage, CategoryLanguageSetting, PICKER_HELP, PICKER_LABEL, picker_option_label,
};
use crate::structured_import::StructuredKeywordNode;
use crate::teams::TeamSport;
use std::collections::HashMap;

pub(crate) struct ImportSheet {
    pub team_name: String,
    pub sport: TeamSport,
    pub members: Vec<Member>,
    /// Opened from one member's badge: only that member starts ticked.
    pub preselected: Option<String>,
    /// The list the preview was built from, and its revision.
    pub roots: Vec<StructuredKeywordNode>,
    pub revision: u64,
    pub category: TextFieldBuffer,
    pub destination_edited: bool,
    pub rows: Vec<Row>,
    pub decisions: HashMap<String, Decision>,
    pub chooser_open: bool,
    pub chooser_search: TextFieldBuffer,
    pub language_menu_open: bool,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl ImportSheet {
    fn destination(&self) -> Vec<String> {
        import::parse_path(&self.category.value)
    }

    fn propose_destination(&mut self) {
        let language = CategoryLanguageSetting::load().resolved(&self.roots, CategoryLanguage::interface());
        let remembered = crate::person_names_vocabulary::remembered_sport_paths();
        let path = import::proposed_destination(
            &self.team_name,
            self.sport.raw_value(),
            &self.roots,
            language,
            remembered.get(self.sport.raw_value()).map(Vec::as_slice),
        );
        self.category.set_value(import::format_path(&path));
        self.refresh_rows();
    }

    fn refresh_rows(&mut self) {
        self.rows = import::rows(&self.members, &self.roots, &self.destination());
        import::refresh_decisions(&self.rows, &mut self.decisions, self.preselected.as_deref());
    }

    /// `prepare`: take the current list; keep a typed destination, else propose one.
    fn prepare(&mut self, roots: Vec<StructuredKeywordNode>, revision: u64) {
        self.roots = roots;
        self.revision = revision;
        if self.destination_edited {
            self.refresh_rows();
        } else {
            self.propose_destination();
        }
    }
}

impl PhotoApp {
    /// Opens the sheet for a team ("Add to Person Names…", or a member's badge).
    pub(crate) fn open_person_names_import(&mut self, team_id: &str, preselected: Option<String>) {
        if !self.person_names_can_add() {
            return;
        }
        let Some(team) = self.team_store.team(team_id) else { return };
        let (roster, staff) = crate::teams_person_names::import_inputs(team);
        let mut sheet = ImportSheet {
            team_name: team.name.trim().to_string(),
            sport: team.effective_sport(),
            members: import::members(&roster, &staff),
            preselected,
            roots: Vec::new(),
            revision: 0,
            category: TextFieldBuffer::single_line(""),
            destination_edited: false,
            rows: Vec::new(),
            decisions: HashMap::new(),
            chooser_open: false,
            chooser_search: TextFieldBuffer::single_line(""),
            language_menu_open: false,
            notice: None,
            error: None,
        };
        sheet.prepare(
            self.structured_person_shown.nodes.clone(),
            self.structured_lists.person_names_revision(),
        );
        self.teams_names.face_picker = None;
        self.teams_names.cell = None;
        self.active_input = None;
        self.teams_names.import = Some(sheet);
    }

    pub(crate) fn close_person_names_import(&mut self, cx: &mut Context<Self>) {
        self.teams_names.import = None;
        if matches!(self.active_input, Some(InputFieldId::TeamsNames(_))) {
            self.active_input = None;
        }
        cx.notify();
    }

    pub(super) fn person_names_import_category_changed(&mut self) {
        if let Some(sheet) = self.teams_names.import.as_mut() {
            sheet.destination_edited = true;
            sheet.refresh_rows();
        }
    }

    pub(super) fn pick_first_import_category(&mut self) {
        let Some(sheet) = self.teams_names.import.as_ref() else { return };
        let paths: Vec<Vec<String>> = import::category_paths(&sheet.roots).into_iter().map(|(p, _)| p).collect();
        let first = if sheet.chooser_search.value.trim().is_empty() {
            Some(Vec::new())
        } else {
            import::filter_category_paths(&paths, &sheet.chooser_search.value).into_iter().next()
        };
        if let Some(path) = first {
            self.pick_import_category(path);
        }
    }

    fn pick_import_category(&mut self, category: Vec<String>) {
        let Some(sheet) = self.teams_names.import.as_mut() else { return };
        let placed = import::placing_team(&category, &sheet.team_name);
        sheet.category.set_value(import::format_path(&placed));
        sheet.destination_edited = true;
        sheet.chooser_open = false;
        sheet.refresh_rows();
        self.active_input = None;
    }

    /// Add (Return): one save against the previewed list.
    pub(crate) fn submit_person_names_import(&mut self, cx: &mut Context<Self>) {
        let revision = self.structured_lists.person_names_revision();
        let Some(sheet) = self.teams_names.import.as_mut() else { return };
        let target = sheet.destination();
        if target.is_empty() {
            return;
        }
        if import::counts(&sheet.rows, &sheet.decisions) == (0, 0) {
            return;
        }
        if self.structured_lists.person_names.state.is_read_failed() {
            sheet.error = Some(tr(PERSON_NAMES_UNREADABLE_MESSAGE).to_string());
            cx.notify();
            return;
        }
        if revision != sheet.revision {
            // The list changed under the preview: show the current one first.
            let roots = self.structured_person_shown.nodes.clone();
            sheet.prepare(roots, revision);
            sheet.notice = Some(tr(PERSON_NAMES_CHANGED_MESSAGE).to_string());
            cx.notify();
            return;
        }
        let result = import::apply(&sheet.rows, &sheet.decisions, &sheet.roots, &target);
        if !result.changes_something() {
            self.close_person_names_import(cx);
            return;
        }
        let sport = sheet.sport;
        let team_name = sheet.team_name.clone();
        match self.update_person_names(|list| list.nodes = result.roots) {
            Ok(()) => {
                if let Some(path) =
                    crate::person_names_vocabulary::sport_path_to_remember(sport.raw_value(), &team_name, &target)
                    && let Err(e) = crate::person_names_vocabulary::remember_sport_path(sport.raw_value(), path)
                {
                    eprintln!("Couldn't remember the sport's Person Names category: {e}");
                }
                self.refresh_person_names_links();
                self.close_person_names_import(cx);
            }
            Err(err) => {
                let roots = self.structured_person_shown.nodes.clone();
                let revision = self.structured_lists.person_names_revision();
                let Some(sheet) = self.teams_names.import.as_mut() else { return };
                match err {
                    crate::list_store::ListSaveError::Conflict => {
                        sheet.prepare(roots, revision);
                        sheet.notice = Some(tr(PERSON_NAMES_CHANGED_MESSAGE).to_string());
                    }
                    crate::list_store::ListSaveError::ReadFailed(_) => {
                        sheet.error = Some(tr(PERSON_NAMES_UNREADABLE_MESSAGE).to_string());
                    }
                    crate::list_store::ListSaveError::Write(_) => {
                        sheet.error = Some(tr!("Person Names wasn't saved. Try again.").to_string());
                    }
                    other => sheet.error = Some(other.message(tr(super::structured_lists::PERSON_NAMES_TITLE))),
                }
                cx.notify();
            }
        }
    }

    pub(super) fn render_person_names_import_sheet(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let sheet = self.teams_names.import.as_ref()?;
        let destination = sheet.destination();
        let (added, moved) = import::counts(&sheet.rows, &sheet.decisions);
        let can_add = !destination.is_empty() && (added, moved) != (0, 0);
        let new_rows: Vec<&Row> = sheet.rows.iter().filter(|r| r.state == RowState::New).collect();
        let ticked = new_rows
            .iter()
            .filter(|r| import::decision_for(r, &sheet.decisions) == Decision::Add)
            .count();

        let category_box = self.render_text_box(
            InputFieldId::TeamsNames(TnField::ImportCategory),
            &sheet.category,
            tr!("Sport › Football › Team"),
            false,
            cx,
        ).into_any_element();
        let destination_row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().w(px(64.0)).flex_none().text_size(px(12.0)).child(tr!("Category")))
            .child(
                div()
                    .id("pn-import-category")
                    .flex_1()
                    .tooltip(make_tooltip(tr!("Where the names go. Separate levels with › or >.")))
                    .child(category_box),
            )
            .child(
                div()
                    .child(small_button("pn-import-choose", tr!("Choose…"), true).on_click(cx.listener(|app, _, _, cx| {
                        if let Some(sheet) = app.teams_names.import.as_mut() {
                            sheet.chooser_open = !sheet.chooser_open;
                            sheet.chooser_search.clear();
                            sheet.language_menu_open = false;
                        }
                        app.active_input = Some(InputFieldId::TeamsNames(TnField::ImportChooserSearch));
                        cx.notify();
                    })))
                    .when(sheet.chooser_open, |d| {
                        d.child(
                            deferred(anchored().snap_to_window_with_margin(px(8.0)).child(self.render_import_chooser(sheet, cx)))
                                .with_priority(2),
                        )
                    }),
            )
            .when(sheet.destination_edited, |d| {
                d.child(
                    small_button("pn-import-revert", "↩", true)
                        .tooltip(make_tooltip(tr!("Back to the suggested category")))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(sheet) = app.teams_names.import.as_mut() {
                                sheet.destination_edited = false;
                                sheet.propose_destination();
                            }
                            cx.notify();
                        })),
                )
            });

        let creates = import::creates_categories(&destination, &sheet.roots);
        let hint_row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().w(px(64.0)).flex_none())
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(import::destination_hint(&destination, &sheet.roots)),
            )
            .when(creates, |d| d.child(self.render_import_language_picker(sheet, cx)));

        let selection_bar = (new_rows.len() > 1).then(|| {
            let all = ticked == new_rows.len();
            let mark = if all { "☑" } else if ticked == 0 { "☐" } else { "⊟" };
            div()
                .flex()
                .items_center()
                .gap_2()
                .pl(px(9.0))
                .child(
                    div()
                        .id("pn-import-all")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .tooltip(make_tooltip(tr!("Tick or clear every new name")))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(sheet) = app.teams_names.import.as_mut() {
                                let next = if all { Decision::Skip } else { Decision::Add };
                                for row in sheet.rows.iter().filter(|r| r.state == RowState::New) {
                                    sheet.decisions.insert(row.id().to_string(), next);
                                }
                            }
                            cx.notify();
                        }))
                        .child(div().text_size(px(14.0)).child(mark))
                        .child(div().text_size(px(12.0)).child(tr!("All new names"))),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!("%lld of %lld new names ticked", ticked, new_rows.len())),
                )
        });

        let rows: Vec<gpui::AnyElement> = sheet
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| self.render_import_row(i, row, &sheet.decisions, cx))
            .collect();
        let row_list = div()
            .id("pn-import-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .bg(rgb(0x1a1a1e))
            .when(rows.is_empty(), |d| {
                d.flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr!("This team has no named players or staff yet.")),
                    )
            })
            .children(rows);

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(import::summary(added, moved)),
            )
            .child(
                small_button("pn-import-cancel", tr!("Cancel"), true)
                    .on_click(cx.listener(|app, _, _, cx| app.close_person_names_import(cx))),
            )
            .child(
                div()
                    .id("pn-import-add")
                    .px_3()
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .text_size(px(11.0))
                    .bg(rgb(if can_add { ACCENT_BLUE } else { 0x2a2a30 }))
                    .text_color(rgb(if can_add { 0xffffff } else { TEXT_MUTED }))
                    .when(can_add, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| app.submit_person_names_import(cx)))
                    })
                    .child(tr!("Add")),
            );

        let body = div()
            .id("pn-import-sheet")
            .w(px(580.0))
            .h(px(540.0))
            .p(px(16.0))
            .rounded_lg()
            .bg(rgb(0x1e1e23))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(rgb(TEXT_PRIMARY))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr!("Add “%@” to Person Names", sheet.team_name)),
            )
            .child(div().flex().flex_col().gap(px(6.0)).child(destination_row).child(hint_row))
            .children(selection_bar)
            .child(row_list)
            .when_some(sheet.notice.clone(), |d, notice| {
                d.child(div().text_size(px(11.0)).text_color(rgb(ACCENT_ORANGE)).child(format!("↻ {notice}")))
            })
            .when_some(sheet.error.clone(), |d, error| {
                d.child(div().text_size(px(11.0)).text_color(rgb(0xef4444)).child(format!("⚠ {error}")))
            })
            .child(footer);

        Some(
            div()
                .id("pn-import-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000099))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(body)
                .into_any_element(),
        )
    }

    fn render_import_row(
        &self,
        index: usize,
        row: &Row,
        decisions: &HashMap<String, Decision>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let id = row.id().to_string();
        let decision = import::decision_for(row, decisions);
        let checkbox = match row.state {
            RowState::New => {
                let id = id.clone();
                let ticked = decision == Decision::Add;
                div()
                    .id(ElementId::Name(format!("pn-row-check-{index}").into()))
                    .cursor_pointer()
                    .text_size(px(14.0))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(sheet) = app.teams_names.import.as_mut() {
                            sheet
                                .decisions
                                .insert(id.clone(), if ticked { Decision::Skip } else { Decision::Add });
                        }
                        cx.notify();
                    }))
                    .child(if ticked { "☑" } else { "☐" })
                    .into_any_element()
            }
            _ => div().into_any_element(),
        };
        let trailing = match &row.state {
            RowState::New => div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("New")).into_any_element(),
            RowState::AlreadyHere => div()
                .text_size(px(11.0))
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr!("Already here"))
                .into_any_element(),
            RowState::Elsewhere(_) => div()
                .flex()
                .gap(px(2.0))
                .children(row.available_decisions().into_iter().map(|d| {
                    let id = id.clone();
                    let selected = d == decision;
                    div()
                        .id(ElementId::Name(format!("pn-row-{index}-{d:?}").into()))
                        .px_1p5()
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(px(10.5))
                        .cursor_pointer()
                        .bg(rgb(if selected { 0x3b4a66 } else { 0x2a2a30 }))
                        .text_color(rgb(if selected { TEXT_PRIMARY } else { TEXT_SECONDARY }))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(sheet) = app.teams_names.import.as_mut() {
                                sheet.decisions.insert(id.clone(), d);
                            }
                            cx.notify();
                        }))
                        .child(tr(import::decision_label(d)))
                }))
                .into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(4.0))
            .when(index % 2 == 1, |d| d.bg(rgba(0xffffff08)))
            .child(div().w(px(18.0)).flex_none().child(checkbox))
            .child(
                div()
                    .w(px(38.0))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(if row.member.is_staff { String::new() } else { row.member.detail.clone() }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(12.0)).child(row.member.name.clone()))
                    .when_some(import::caption(row), |d, caption| {
                        d.child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(caption))
                    }),
            )
            .child(trailing)
            .into_any_element()
    }

    fn render_import_chooser(&self, sheet: &ImportSheet, cx: &mut Context<Self>) -> gpui::AnyElement {
        let paths: Vec<Vec<String>> = import::category_paths(&sheet.roots).into_iter().map(|(p, _)| p).collect();
        let searching = !sheet.chooser_search.value.trim().is_empty();
        let filtered = import::filter_category_paths(&paths, &sheet.chooser_search.value);
        let pick_row = |id: String, title: String, path: Vec<String>, cx: &mut Context<Self>| {
            div()
                .id(ElementId::Name(id.into()))
                .px_2()
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(12.0))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0x3b82f633)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.pick_import_category(path.clone());
                    cx.notify();
                }))
                .child(title)
        };
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        if !searching {
            rows.push(pick_row("pn-cat-top".into(), tr!("Top level").into(), Vec::new(), cx).into_any_element());
        }
        for (i, path) in filtered.into_iter().enumerate() {
            rows.push(pick_row(format!("pn-cat-{i}"), import::format_path(&path), path, cx).into_any_element());
        }
        div()
            .id("pn-import-chooser")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(380.0))
            .h(px(380.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(rgb(0x2a2a31))
            .border_1()
            .border_color(rgb(0x44444c))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(import::chooser_title(&sheet.team_name)),
            )
            .child(self.render_text_box(
                InputFieldId::TeamsNames(TnField::ImportChooserSearch),
                &sheet.chooser_search,
                tr!("Search categories"),
                false,
                cx,
            ))
            .child(div().id("pn-import-chooser-list").flex_1().min_h_0().overflow_y_scroll().children(rows))
            .into_any_element()
    }

    fn render_import_language_picker(&self, sheet: &ImportSheet, cx: &mut Context<Self>) -> gpui::AnyElement {
        let current = CategoryLanguageSetting::load();
        let options: Vec<CategoryLanguageSetting> = std::iter::once(CategoryLanguageSetting::Automatic)
            .chain(CategoryLanguage::ALL.iter().map(|l| CategoryLanguageSetting::Fixed(*l)))
            .collect();
        let label = picker_option_label(current, &sheet.roots);
        let menu = sheet.language_menu_open.then(|| {
            div()
                .id("pn-import-language-menu")
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .min_w(px(180.0))
                .p(px(4.0))
                .rounded(px(6.0))
                .bg(rgb(0x2a2a31))
                .border_1()
                .border_color(rgb(0x44444c))
                .shadow_lg()
                .children(options.into_iter().enumerate().map(|(i, option)| {
                    let selected = option == current;
                    div()
                        .id(ElementId::Name(format!("pn-lang-{i}").into()))
                        .px_2()
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .text_size(px(12.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0x3b82f633)))
                        .child(format!(
                            "{}{}",
                            if selected { "✓ " } else { "   " },
                            picker_option_label(option, &sheet.roots)
                        ))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Err(e) = option.save() {
                                eprintln!("Couldn't save the category language: {e}");
                            }
                            if let Some(sheet) = app.teams_names.import.as_mut() {
                                sheet.language_menu_open = false;
                                if !sheet.destination_edited {
                                    sheet.propose_destination();
                                }
                            }
                            cx.notify();
                        }))
                }))
        });
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(tr(PICKER_LABEL)))
            .child(
                div()
                    .child(
                        small_button("pn-import-language", format!("{label} ▾"), true)
                            .tooltip(make_tooltip(tr(PICKER_HELP)))
                            .on_click(cx.listener(|app, _, _, cx| {
                                if let Some(sheet) = app.teams_names.import.as_mut() {
                                    sheet.language_menu_open = !sheet.language_menu_open;
                                    sheet.chooser_open = false;
                                }
                                cx.notify();
                            })),
                    )
                    .when_some(menu, |d, menu| {
                        d.child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(menu)).with_priority(2))
                    }),
            )
            .into_any_element()
    }
}
