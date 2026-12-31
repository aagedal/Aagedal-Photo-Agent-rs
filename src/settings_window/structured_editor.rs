//! Tree editor shared by Settings › Person Names and Settings › Keywords › Structured
//! (SwiftUI `StructuredKeywordEditor` @ 8fce56c6): selectable rows that expand and collapse, a
//! right-click row menu, Move To… / Move to Category… (⇧⌘T) with SwiftUI's picker sheet, and
//! navigation requests from the inspector chips (show / show entry / add), Add Name / Add
//! Category (⌘N), inline rename, and the title and synonym popovers.
//!
//! Edits change a draft (see `draft`): the footer shows "Unsaved changes" with Revert and Save
//! (⌘S), and a save over a list that changed elsewhere asks first. A list that couldn't be read
//! refuses edits with the store's message.

use super::*;
use crate::app::{StructuredListKind, StructuredListRequest, StructuredListRequestKind};
use crate::list_store::ListSaveError;
use crate::structured_edit::{
    MoveDestination, NodePath, add_child, add_sibling_below, ancestor_names, can_indent,
    can_outdent, convert_kind, filter_destinations, find_by_name, find_path, has_exact_match,
    indent, leaf_count, move_destinations, move_down, move_into_new_category, move_node, move_up,
    moved_feedback, new_category_name, node_at, outdent, visible_rows,
};
use draft::{EditorAlert, EditorDraft, PopoverKind, RowPopover, added_feedback};
use gpui::{AnyElement, AppContext as _, ClickEvent, Div, Pixels, Point, Stateful, anchored};
use std::collections::HashSet;

mod draft;

/// Rows drawn at most; the search narrows a long list.
const MAX_VISIBLE_ROWS: usize = 400;

/// Which editor a row or action belongs to. Keyword edits go to the selected keyword list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EditorTarget {
    PersonNames,
    KeywordList,
}

impl EditorTarget {
    fn title(self) -> &'static str {
        match self {
            Self::PersonNames => PERSON_NAMES_TITLE,
            Self::KeywordList => KEYWORD_LISTS_TITLE,
        }
    }

    /// "1 keyword" / "N keywords" (or names), translated.
    fn count_label(self, count: usize) -> String {
        match (self, count) {
            (Self::PersonNames, 1) => tr!("1 name").to_string(),
            (Self::PersonNames, n) => tr!("%lld names", n),
            (Self::KeywordList, 1) => tr!("1 keyword").to_string(),
            (Self::KeywordList, n) => tr!("%lld keywords", n),
        }
    }

    /// The empty-tree text: nothing yet, or nothing matching the search.
    fn empty_label(self, has_rows: bool) -> &'static str {
        match (self, has_rows) {
            (Self::PersonNames, false) => tr!("No names yet"),
            (Self::PersonNames, true) => tr!("No matching names"),
            (Self::KeywordList, false) => tr!("No keywords yet"),
            (Self::KeywordList, true) => tr!("No matching keywords"),
        }
    }

    fn convert_to_leaf_label(self) -> &'static str {
        match self {
            Self::PersonNames => tr!("Convert to Name"),
            Self::KeywordList => tr!("Convert to Keyword"),
        }
    }

    fn add_child_leaf_label(self) -> &'static str {
        match self {
            Self::PersonNames => tr!("Add Child Name"),
            Self::KeywordList => tr!("Add Child Keyword"),
        }
    }

    fn id_prefix(self) -> &'static str {
        match self {
            Self::PersonNames => "sps",
            Self::KeywordList => "kwl",
        }
    }
}

/// A selected row: its index path, plus its name and the names above it to find it again after
/// the list reloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RowRef {
    pub path: NodePath,
    pub name: String,
    pub ancestors: Vec<String>,
}

impl RowRef {
    fn new(roots: &[StructuredKeywordNode], path: NodePath) -> Option<Self> {
        let node = node_at(roots, &path)?;
        Some(Self {
            name: node.name.clone(),
            ancestors: ancestor_names(roots, &path),
            path,
        })
    }

    /// The row's current path: the stored one while it still names the same row, else found by
    /// name.
    fn resolve(&self, roots: &[StructuredKeywordNode]) -> Option<NodePath> {
        if node_at(roots, &self.path).is_some_and(|n| n.name == self.name)
            && ancestor_names(roots, &self.path) == self.ancestors
        {
            return Some(self.path.clone());
        }
        find_path(roots, &self.name, &self.ancestors)
    }

    fn name_path(&self) -> Vec<String> {
        let mut p = self.ancestors.clone();
        p.push(self.name.clone());
        p
    }
}

/// Move to Category… sheet.
pub(super) struct MoveSheet {
    target: EditorTarget,
    row: RowRef,
    moves_children: bool,
    pub(super) query: TextFieldBuffer,
    highlighted: usize,
}

#[derive(Default)]
pub(super) struct StructuredEditorState {
    person_selected: Option<RowRef>,
    keyword_selected: Option<RowRef>,
    /// Expanded rows by name path, so expansion survives reloads.
    person_expanded: HashSet<Vec<String>>,
    keyword_expanded: HashSet<Vec<String>>,
    context_menu: Option<(EditorTarget, RowRef, Point<Pixels>)>,
    pub(super) move_sheet: Option<MoveSheet>,
    confirm_delete: Option<(EditorTarget, RowRef)>,
    pub(super) confirm_clear_person_names: bool,
    pub(super) language_menu_open: bool,
    person_feedback: Option<String>,
    keyword_feedback: Option<String>,
    last_request_id: u64,
    /// Unsaved edits. The keyword draft belongs to one list (by id).
    person_draft: Option<EditorDraft>,
    keyword_draft: Option<EditorDraft>,
    /// The row whose inline rename field is open.
    renaming: Option<(EditorTarget, NodePath)>,
    pub(super) rename_buf: TextFieldBuffer,
    popover: Option<RowPopover>,
    pub(super) popover_buf: TextFieldBuffer,
    alert: Option<EditorAlert>,
    /// An inspector request waiting for "Discard & Switch" to My Keywords.
    pending_switch_request: Option<StructuredListRequest>,
}

impl StructuredEditorState {
    fn selected(&self, target: EditorTarget) -> Option<&RowRef> {
        match target {
            EditorTarget::PersonNames => self.person_selected.as_ref(),
            EditorTarget::KeywordList => self.keyword_selected.as_ref(),
        }
    }

    fn selected_mut(&mut self, target: EditorTarget) -> &mut Option<RowRef> {
        match target {
            EditorTarget::PersonNames => &mut self.person_selected,
            EditorTarget::KeywordList => &mut self.keyword_selected,
        }
    }

    fn expanded(&self, target: EditorTarget) -> &HashSet<Vec<String>> {
        match target {
            EditorTarget::PersonNames => &self.person_expanded,
            EditorTarget::KeywordList => &self.keyword_expanded,
        }
    }

    fn expanded_mut(&mut self, target: EditorTarget) -> &mut HashSet<Vec<String>> {
        match target {
            EditorTarget::PersonNames => &mut self.person_expanded,
            EditorTarget::KeywordList => &mut self.keyword_expanded,
        }
    }

    fn feedback(&self, target: EditorTarget) -> Option<&String> {
        match target {
            EditorTarget::PersonNames => self.person_feedback.as_ref(),
            EditorTarget::KeywordList => self.keyword_feedback.as_ref(),
        }
    }

    fn set_feedback(&mut self, target: EditorTarget, message: Option<String>) {
        match target {
            EditorTarget::PersonNames => self.person_feedback = message,
            EditorTarget::KeywordList => self.keyword_feedback = message,
        }
    }

    /// Expands every row above `path` so it is visible.
    fn reveal(&mut self, target: EditorTarget, roots: &[StructuredKeywordNode], path: &[usize]) {
        let expanded = self.expanded_mut(target);
        for len in 1..path.len() {
            let mut names = ancestor_names(roots, &path[..len]);
            if let Some(node) = node_at(roots, &path[..len]) {
                names.push(node.name.clone());
            }
            expanded.insert(names);
        }
    }
}

impl SettingsWindow {
    /// The tree being edited: the draft, else the stored list.
    fn editor_roots(&self, target: EditorTarget, cx: &App) -> Vec<StructuredKeywordNode> {
        if let Some(draft) = self.active_draft(target, cx) {
            return draft.list.nodes.clone();
        }
        let app = self.app.read(cx);
        match target {
            EditorTarget::PersonNames => app.structured_person_shown.nodes.clone(),
            EditorTarget::KeywordList => app
                .structured_keyword_lists
                .get(self.selected_kw_list_index)
                .map(|l| l.nodes.clone())
                .unwrap_or_default(),
        }
    }

    /// Applies `edit` to the draft. Refused while the list couldn't be read.
    fn edit_tree<R>(
        &mut self,
        target: EditorTarget,
        edit: impl FnOnce(&mut Vec<StructuredKeywordNode>) -> R,
        cx: &mut Context<Self>,
    ) -> Result<R, ListSaveError> {
        self.edit_draft_list(target, |list| edit(&mut list.nodes), cx)
    }

    fn report_edit_error(&mut self, target: EditorTarget, err: ListSaveError) {
        let message = err.message(tr(target.title()));
        self.structured_editor
            .set_feedback(target, Some(message.clone()));
        self.set_banner(false, message);
    }

    fn select_row(&mut self, target: EditorTarget, path: NodePath, cx: &App) {
        let roots = self.editor_roots(target, cx);
        let row = RowRef::new(&roots, path.clone());
        self.structured_editor.reveal(target, &roots, &path);
        *self.structured_editor.selected_mut(target) = row;
    }

    // -----------------------------------------------------------------------
    // Navigation requests (SwiftUI pendingStructured…Request)
    // -----------------------------------------------------------------------

    /// Applies a new navigation request from the main window once. Called from `render`; the
    /// edit runs deferred so the app entity isn't updated mid-render.
    pub(super) fn apply_pending_structured_request(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.app.read(cx).structured_lists.pending_request.clone() else {
            return;
        };
        if request.id == self.structured_editor.last_request_id {
            return;
        }
        self.structured_editor.last_request_id = request.id;
        cx.defer_in(window, move |win, _, cx| {
            win.apply_structured_request(request, cx);
            cx.notify();
        });
    }

    fn apply_structured_request(&mut self, request: StructuredListRequest, cx: &mut Context<Self>) {
        let target = match request.list {
            StructuredListKind::PersonNames => {
                self.select_tab(SettingsTab::StructuredPersonShown, cx);
                EditorTarget::PersonNames
            }
            StructuredListKind::Keywords => {
                self.select_keywords_subtab(KeywordsSettingsSubtab::Structured, cx);
                // Requests target My Keywords, the list the inspector adds to. Unsaved edits to
                // another list are kept until the user picks Discard & Switch.
                if !self.request_keyword_list_switch(0, cx) {
                    self.structured_editor.pending_switch_request = Some(request);
                    return;
                }
                EditorTarget::KeywordList
            }
        };
        let roots = self.editor_roots(target, cx);
        match request.kind {
            StructuredListRequestKind::Show => {}
            StructuredListRequestKind::ShowEntry(name) => match find_by_name(&roots, &name) {
                Some(path) => {
                    self.select_row(target, path, cx);
                    self.structured_editor.set_feedback(target, None);
                }
                None => self.structured_editor.set_feedback(
                    target,
                    Some(tr!("\"%@\" was not found in this list.", name)),
                ),
            },
            StructuredListRequestKind::Add(name) => self.quick_add(target, name, cx),
        }
    }

    /// Adds `name` at the top level unless the list already has it (SwiftUI's search-bar
    /// "Add “…”" and the inspector's "+ List"), then selects it.
    fn quick_add(&mut self, target: EditorTarget, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let roots = self.editor_roots(target, cx);
        if let Some(path) = find_by_name(&roots, &name) {
            self.select_row(target, path, cx);
            self.structured_editor
                .set_feedback(target, Some(tr!("\"%@\" is already in this list.", name)));
            return;
        }
        let added = self.edit_tree(
            target,
            |nodes| {
                nodes.push(StructuredKeywordNode {
                    name: name.clone(),
                    ..Default::default()
                });
                vec![nodes.len() - 1]
            },
            cx,
        );
        match added {
            Ok(path) => {
                self.select_row(target, path, cx);
                self.structured_editor
                    .set_feedback(target, Some(added_feedback(&name)));
            }
            Err(err) => self.report_edit_error(target, err),
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Row actions
    // -----------------------------------------------------------------------

    fn row_action(
        &mut self,
        target: EditorTarget,
        row: RowRef,
        action: RowAction,
        cx: &mut Context<Self>,
    ) {
        self.structured_editor.context_menu = None;
        let roots = self.editor_roots(target, cx);
        let Some(path) = row.resolve(&roots) else {
            return;
        };
        match action {
            RowAction::Rename => self.start_rename(target, path, cx),
            RowAction::EditTitle => self.open_row_popover(target, path, PopoverKind::Title, cx),
            RowAction::AddSynonym => {
                self.open_row_popover(target, path, PopoverKind::Synonyms, cx)
            }
            RowAction::AddChild { .. } | RowAction::AddSiblingBelow => {
                self.commit_rename(cx);
                let result = self.edit_tree(
                    target,
                    |nodes| match action {
                        RowAction::AddChild { category } => add_child(nodes, &path, category),
                        _ => add_sibling_below(nodes, &path),
                    },
                    cx,
                );
                match result {
                    Ok(Some(new_path)) => self.start_rename(target, new_path, cx),
                    Ok(None) => {}
                    Err(err) => self.report_edit_error(target, err),
                }
            }
            RowAction::MoveUp
            | RowAction::MoveDown
            | RowAction::Indent
            | RowAction::Outdent
            | RowAction::ToggleCategory => {
                let result = self.edit_tree(
                    target,
                    |nodes| match action {
                        RowAction::MoveUp => move_up(nodes, &path),
                        RowAction::MoveDown => move_down(nodes, &path),
                        RowAction::Indent => indent(nodes, &path),
                        RowAction::Outdent => outdent(nodes, &path),
                        _ => convert_kind(nodes, &path).map(|_| path.clone()),
                    },
                    cx,
                );
                match result {
                    Ok(Some(new_path)) => self.select_row(target, new_path, cx),
                    Ok(None) => {}
                    Err(err) => self.report_edit_error(target, err),
                }
            }
            RowAction::MoveToCategory => self.open_move_sheet(target, row, cx),
            RowAction::Delete => {
                let has_children = node_at(&roots, &path).is_some_and(|n| !n.children.is_empty());
                if has_children {
                    self.structured_editor.confirm_delete = Some((target, row));
                } else {
                    self.delete_row(target, row, cx);
                }
            }
        }
        cx.notify();
    }

    fn delete_row(&mut self, target: EditorTarget, row: RowRef, cx: &mut Context<Self>) {
        self.structured_editor.confirm_delete = None;
        let roots = self.editor_roots(target, cx);
        let Some(path) = row.resolve(&roots) else {
            return;
        };
        match self.edit_tree(
            target,
            |nodes| crate::structured_edit::delete(nodes, &path),
            cx,
        ) {
            Ok(_) => {
                *self.structured_editor.selected_mut(target) = None;
                self.structured_editor.set_feedback(target, None);
            }
            Err(err) => self.report_edit_error(target, err),
        }
    }

    // -----------------------------------------------------------------------
    // Move to Category…
    // -----------------------------------------------------------------------

    fn open_move_sheet(&mut self, target: EditorTarget, row: RowRef, cx: &mut Context<Self>) {
        let roots = self.editor_roots(target, cx);
        let Some(path) = row.resolve(&roots) else {
            return;
        };
        let moves_children = node_at(&roots, &path).is_some_and(|n| !n.children.is_empty());
        *self.structured_editor.selected_mut(target) = RowRef::new(&roots, path);
        self.structured_editor.context_menu = None;
        self.structured_editor.move_sheet = Some(MoveSheet {
            target,
            row,
            moves_children,
            query: TextFieldBuffer::single_line(""),
            highlighted: 0,
        });
        self.active_input = Some(SettingsInputId::MoveSheetSearch);
        cx.notify();
    }

    /// ⇧⌘T: Move To… for the selected row of the editor on screen.
    pub(super) fn move_selected_row_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.visible_editor_target() else {
            return false;
        };
        let Some(row) = self.structured_editor.selected(target).cloned() else {
            return false;
        };
        self.open_move_sheet(target, row, cx);
        true
    }

    fn move_sheet_choices(&self, cx: &App) -> (Vec<MoveDestination>, Option<String>) {
        let Some(sheet) = &self.structured_editor.move_sheet else {
            return (Vec::new(), None);
        };
        let roots = self.editor_roots(sheet.target, cx);
        let Some(path) = sheet.row.resolve(&roots) else {
            return (Vec::new(), None);
        };
        let destinations = move_destinations(&roots, &path);
        let filtered = filter_destinations(&destinations, &sheet.query.value)
            .into_iter()
            .cloned()
            .collect();
        let new_category = new_category_name(&destinations, &sheet.query.value);
        (filtered, new_category)
    }

    /// Keys while the Move sheet is open: ↑/↓ pick, Return moves, Esc cancels. Other keys go to
    /// its search field.
    pub(super) fn handle_move_sheet_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.structured_editor.move_sheet.is_none() {
            return false;
        }
        let (choices, new_category) = self.move_sheet_choices(cx);
        let count = choices.len() + usize::from(new_category.is_some());
        let Some(sheet) = self.structured_editor.move_sheet.as_mut() else {
            return false;
        };
        match key {
            "escape" => {
                self.structured_editor.move_sheet = None;
                self.active_input = None;
            }
            "up" => sheet.highlighted = sheet.highlighted.saturating_sub(1),
            "down" => sheet.highlighted = (sheet.highlighted + 1).min(count.saturating_sub(1)),
            "enter" => self.commit_move_sheet(None, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Clamps the highlight after the search changed.
    pub(super) fn move_sheet_query_changed(&mut self) {
        if let Some(sheet) = self.structured_editor.move_sheet.as_mut() {
            sheet.highlighted = 0;
        }
    }

    /// Moves the row to the highlighted (or `pick`ed) choice.
    fn commit_move_sheet(&mut self, pick: Option<usize>, cx: &mut Context<Self>) {
        let (choices, new_category) = self.move_sheet_choices(cx);
        let Some(sheet) = self.structured_editor.move_sheet.take() else {
            return;
        };
        self.active_input = None;
        let index = pick.unwrap_or(sheet.highlighted);
        let target = sheet.target;
        let roots = self.editor_roots(target, cx);
        let Some(from) = sheet.row.resolve(&roots) else {
            return;
        };
        let name = sheet.row.name.clone();
        let result = if let Some(destination) = choices.get(index).cloned() {
            let full_path = destination.full_path();
            self.edit_tree(
                target,
                |nodes| move_node(nodes, &from, destination.parent.as_deref()),
                cx,
            )
            .map(|moved| moved.map(|p| (p, full_path)))
        } else if index == choices.len()
            && let Some(category) = new_category
        {
            self.edit_tree(
                target,
                |nodes| move_into_new_category(nodes, &from, &category),
                cx,
            )
            .map(|moved| moved.map(|p| (p, vec![category.clone()])))
        } else {
            return;
        };
        match result {
            Ok(Some((path, full_path))) => {
                self.select_row(target, path, cx);
                let display = if name.is_empty() {
                    tr!("(empty)")
                } else {
                    name.as_str()
                };
                self.structured_editor
                    .set_feedback(target, Some(moved_feedback(display, &full_path)));
            }
            Ok(None) => {}
            Err(err) => self.report_edit_error(target, err),
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------

    fn small_button(id: String, label: &'static str, enabled: bool) -> Stateful<Div> {
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .px_2()
            .py(px(3.0))
            .rounded_sm()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .text_size(px(10.5))
            .text_color(if enabled {
                rgb(TEXT_PRIMARY)
            } else {
                rgb(TEXT_MUTED)
            })
            .when(enabled, |d| {
                d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
            })
            .child(label)
    }

    /// Header (title, count), toolbar, tree and feedback line of one editor.
    pub(super) fn render_structured_tree_editor(
        &self,
        target: EditorTarget,
        search: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roots = self.editor_roots(target, cx);
        let prefix = target.id_prefix();
        let state = &self.structured_editor;
        let expanded = state.expanded(target);
        let is_expanded = |path: &[usize]| {
            let mut names = ancestor_names(&roots, path);
            if let Some(n) = node_at(&roots, path) {
                names.push(n.name.clone());
            }
            expanded.contains(&names)
        };
        let rows = visible_rows(&roots, &is_expanded, search);
        let selected_path = state.selected(target).and_then(|r| r.resolve(&roots));
        let count = leaf_count(&roots);
        let total_rows = rows.len();
        let selected_row = state.selected(target).cloned();
        let renaming_path = self.renaming_path(target).cloned();

        let trimmed_search = search.trim().to_string();
        let search_badge = (!trimmed_search.is_empty()).then(|| {
            if has_exact_match(&roots, &trimmed_search) {
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(0x86efac))
                    .child(tr!("✓ In list"))
                    .into_any_element()
            } else {
                let name = trimmed_search.clone();
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "{prefix}-quick-add"
                    ))))
                    .px_2()
                    .py(px(3.0))
                    .rounded_sm()
                    .bg(rgb(ACCENT_BLUE))
                    .hover(|s| s.bg(rgb(0x2563eb)))
                    .text_size(px(10.5))
                    .text_color(rgb(0xffffff))
                    .cursor_pointer()
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.quick_add(target, name.clone(), cx);
                    }))
                    .child(tr!("Add “%@”", trimmed_search))
                    .into_any_element()
            }
        });
        let (add_label, add_help) = match target {
            EditorTarget::PersonNames => (tr!("Add Name"), tr!("Add a top-level name (⌘N)")),
            EditorTarget::KeywordList => (tr!("Add Keyword"), tr!("Add a top-level keyword (⌘N)")),
        };
        let toolbar = div()
            .flex()
            .items_center()
            .gap_1p5()
            .children(search_badge)
            .child(
                Self::small_button(format!("{prefix}-add-leaf"), add_label, true)
                    .tooltip(move |_, cx| cx.new(|_| TooltipText(add_help)).into())
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.add_top_level_row(target, false, cx);
                    })),
            )
            .child(
                Self::small_button(format!("{prefix}-add-category"), tr!("Add Category"), true)
                    .tooltip(|_, cx| {
                        cx.new(|_| {
                            TooltipText(tr!("Add a top-level [bracketed] category that groups keywords without itself being one"))
                        })
                        .into()
                    })
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.add_top_level_row(target, true, cx);
                    })),
            )
            .child(
                Self::small_button(format!("{prefix}-move-to"), tr!("Move To…"), selected_row.is_some())
                    .tooltip(|_, cx| {
                        cx.new(|_| {
                            TooltipText(tr!("Move the selected row and everything under it to another category (⇧⌘T)"))
                        })
                        .into()
                    })
                    .on_click(cx.listener(move |win, _, _, cx| {
                        if let Some(row) = win.structured_editor.selected(target).cloned() {
                            win.open_move_sheet(target, row, cx);
                        }
                    })),
            );

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(tr(target.title())),
            )
            .child(
                div().flex().items_center().gap_2().child(toolbar).child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(target.count_label(count)),
                ),
            );

        let tree = div()
            .id(ElementId::Name(SharedString::from(format!(
                "{prefix}-tree-scroll"
            ))))
            .max_h(px(360.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .children(rows.into_iter().take(MAX_VISIBLE_ROWS).map(|row| {
                let node = node_at(&roots, &row.path).cloned().unwrap_or_default();
                let selected = selected_path.as_deref() == Some(row.path.as_slice());
                let row_ref = RowRef::new(&roots, row.path.clone());
                let row_ref_click = row_ref.clone();
                let row_ref_menu = row_ref.clone();
                let row_ref_toggle = row_ref.clone();
                let indent = row.depth as f32 * 16.0;
                let path_click = row.path.clone();
                let path_menu = row.path.clone();
                let path_title = row.path.clone();
                let path_synonyms = row.path.clone();
                let renaming_here = renaming_path.as_deref() == Some(row.path.as_slice());
                let titled = target == EditorTarget::PersonNames && !node.non_exportable;
                let id = format!(
                    "{prefix}-row-{}",
                    row.path
                        .iter()
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>()
                        .join("-")
                );
                let row_el = div()
                    .id(ElementId::Name(SharedString::from(id.clone())))
                    .pl(px(4.0 + indent))
                    .pr_2()
                    .py(px(3.0))
                    .rounded_sm()
                    .bg(if selected {
                        rgb(ACCENT_BLUE_DIM)
                    } else {
                        rgb(BG_GROUP)
                    })
                    .border_1()
                    .border_color(if selected {
                        rgb(ACCENT_BLUE)
                    } else {
                        rgb(BG_GROUP)
                    })
                    .hover(|s| {
                        s.bg(if selected {
                            rgb(ACCENT_BLUE_DIM)
                        } else {
                            rgb(BG_CARD)
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .on_click(cx.listener(move |win, ev: &ClickEvent, _, cx| {
                        let renaming = win.structured_editor.renaming.clone();
                        if renaming.as_ref().is_some_and(|r| *r == (target, path_click.clone())) {
                            // Clicks inside this row's open rename field stay in the field; a
                            // rename that lost focus just ends.
                            if win.renaming_path(target).is_some() {
                                return;
                            }
                            win.commit_rename(cx);
                        }
                        // Clicking another row ends a rename (and drops a row never named),
                        // which can shift this row's path.
                        let mut path = path_click.clone();
                        if win.structured_editor.renaming.is_some() && win.cancel_rename(cx) {
                            let roots = win.editor_roots(target, cx);
                            match row_ref_click.as_ref().and_then(|r| r.resolve(&roots)) {
                                Some(p) => path = p,
                                None => return,
                            }
                        }
                        if ev.click_count() >= 2 {
                            win.start_rename(target, path, cx);
                        } else {
                            win.select_row(target, path, cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |win, ev: &MouseDownEvent, _, cx| {
                            win.select_row(target, path_menu.clone(), cx);
                            if let Some(row) = row_ref_menu.clone() {
                                win.structured_editor.context_menu =
                                    Some((target, row, ev.position));
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!("{id}-chevron"))))
                            .w(px(14.0))
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .when(row.has_children, |d| {
                                d.child(if row.expanded { "▾" } else { "▸" })
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(r) = &row_ref_toggle {
                                            let key = r.name_path();
                                            let set = win.structured_editor.expanded_mut(target);
                                            if !set.remove(&key) {
                                                set.insert(key);
                                            }
                                        }
                                        cx.notify();
                                    }))
                            }),
                    )
                    .child(if renaming_here {
                        div()
                            .flex_1()
                            .child(self.render_input(
                                SettingsInputId::StructuredRename,
                                &state.rename_buf,
                                tr!("Name"),
                                false,
                                cx,
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .font_weight(if node.non_exportable {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if node.name.is_empty() {
                                rgb(TEXT_MUTED)
                            } else if node.non_exportable {
                                rgb(0x93c5fd)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .child(if node.name.is_empty() {
                                tr!("(empty)").to_string()
                            } else if node.non_exportable {
                                format!("[{}]", node.name)
                            } else {
                                node.name.clone()
                            })
                            .into_any_element()
                    })
                    .when_some(node.title.clone().filter(|_| titled), |r, t| {
                        let help: SharedString = tr!("Title: %@ — click to edit", t).into();
                        let path = path_title.clone();
                        r.child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!("{id}-title"))))
                                .px_1p5()
                                .rounded_sm()
                                .bg(rgb(0x2b2342))
                                .text_size(px(10.0))
                                .text_color(rgb(0xc4b5fd))
                                .cursor_pointer()
                                .tooltip(move |_, cx| cx.new(|_| TooltipOwned(help.clone())).into())
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    cx.stop_propagation();
                                    win.open_row_popover(target, path.clone(), PopoverKind::Title, cx);
                                }))
                                .child(format!("@{t}")),
                        )
                    })
                    .when(titled && node.title.is_none() && selected && !renaming_here, |r| {
                        let help: SharedString = tr!(
                            "Add an optional title for %@",
                            node.name
                        )
                        .into();
                        let path = path_title.clone();
                        r.child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!("{id}-add-title"))))
                                .px_1p5()
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .text_size(px(10.0))
                                .text_color(rgb(TEXT_MUTED))
                                .cursor_pointer()
                                .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                .tooltip(move |_, cx| cx.new(|_| TooltipOwned(help.clone())).into())
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    cx.stop_propagation();
                                    win.open_row_popover(target, path.clone(), PopoverKind::Title, cx);
                                }))
                                .child(tr!("+ title")),
                        )
                    })
                    .when(!node.synonyms.is_empty(), |r| {
                        let help: SharedString = node.synonyms.join(", ").into();
                        let path = path_synonyms.clone();
                        r.child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!("{id}-synonyms"))))
                                .text_size(px(10.0))
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .tooltip(move |_, cx| cx.new(|_| TooltipOwned(help.clone())).into())
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    cx.stop_propagation();
                                    win.open_row_popover(
                                        target,
                                        path.clone(),
                                        PopoverKind::Synonyms,
                                        cx,
                                    );
                                }))
                                .child(format!("{{{}}}", node.synonyms.join(", "))),
                        )
                    })
                    .when(!node.related_keywords.is_empty(), |r| {
                        r.child(
                            div().text_size(px(10.0)).text_color(rgb(0x86efac)).child(
                                node.related_keywords
                                    .iter()
                                    .map(|k| format!("#{k}"))
                                    .collect::<Vec<_>>()
                                    .join(" "),
                            ),
                        )
                    });
                match self.render_row_popover(target, &row.path, &node, cx) {
                    Some(popover) => div()
                        .flex()
                        .flex_col()
                        .child(row_el)
                        .child(popover)
                        .into_any_element(),
                    None => row_el.into_any_element(),
                }
            }));

        let empty_text = if roots.is_empty() {
            Some(target.empty_label(false))
        } else if total_rows == 0 {
            Some(target.empty_label(true))
        } else {
            None
        };

        let confirm_delete = state
            .confirm_delete
            .as_ref()
            .filter(|(t, _)| *t == target)
            .map(|(_, row)| row.clone());

        // Person Names shows these in its header card, like SwiftUI.
        let (keyword_load_error, keyword_storage_unavailable) =
            if target == EditorTarget::KeywordList {
                let app = self.app.read(cx);
                (
                    app.keyword_lists_read_error().map(str::to_string),
                    crate::app::lists_storage_unavailable(),
                )
            } else {
                (None, false)
            };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .when(keyword_storage_unavailable, |d| {
                d.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(0xf59e0b))
                        .child(tr!("⚠ iCloud Drive is unavailable — changes can't be saved until it's back.")),
                )
            })
            .when_some(keyword_load_error, |d, err| {
                d.child(div().text_size(px(11.0)).text_color(rgb(0xf59e0b)).child(format!("⚠ {err}")))
            })
            .when_some(confirm_delete, |d, row| {
                let row_delete = row.clone();
                d.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(0x361d22))
                        .border_1()
                        .border_color(rgb(0x7f1d1d))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0xfca5a5))
                                .child(tr!("Delete “%@” and everything under it?", row.name)),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1p5()
                                .child(Self::small_button(format!("{prefix}-del-cancel"), tr!("Cancel"), true).on_click(
                                    cx.listener(|win, _, _, cx| {
                                        win.structured_editor.confirm_delete = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(Self::small_button(format!("{prefix}-del-confirm"), tr!("Delete"), true).on_click(
                                    cx.listener(move |win, _, _, cx| {
                                        win.delete_row(target, row_delete.clone(), cx);
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            .child(match empty_text {
                Some(text) => div()
                    .py_5()
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(text)
                    .into_any_element(),
                None => tree.into_any_element(),
            })
            .when(total_rows > MAX_VISIBLE_ROWS, |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("Showing %lld of %lld rows. Search to narrow the list.", MAX_VISIBLE_ROWS, total_rows)),
                )
            })
            .child(self.render_structured_footer(target, cx))
            .into_any_element()
    }

    /// Row context menu and Move sheet, drawn over the whole Settings window.
    pub(super) fn render_structured_editor_overlays(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some((target, row, pos)) = self.structured_editor.context_menu.clone() {
            out.push(self.render_row_context_menu(target, row, pos, cx));
        }
        if self.structured_editor.move_sheet.is_some() {
            out.push(self.render_move_sheet(cx));
        }
        out.extend(self.render_structured_alert(cx));
        out
    }

    fn render_row_context_menu(
        &self,
        target: EditorTarget,
        row: RowRef,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roots = self.editor_roots(target, cx);
        let path = row.resolve(&roots).unwrap_or_default();
        let node = node_at(&roots, &path).cloned().unwrap_or_default();
        let siblings = if path.len() <= 1 {
            roots.len()
        } else {
            node_at(&roots, &path[..path.len() - 1]).map_or(0, |p| p.children.len())
        };
        let index = path.last().copied().unwrap_or(0);
        let convert_label = if node.non_exportable {
            target.convert_to_leaf_label().to_string()
        } else {
            tr!("Convert to Category").to_string()
        };
        let item = |id: &'static str,
                    label: String,
                    enabled: bool,
                    destructive: bool,
                    action: RowAction,
                    cx: &mut Context<Self>| {
            let row = row.clone();
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_sm()
                .text_xs()
                .text_color(if !enabled {
                    rgb(TEXT_MUTED)
                } else if destructive {
                    rgb(0xfca5a5)
                } else {
                    rgb(TEXT_PRIMARY)
                })
                .when(enabled, |d| {
                    d.hover(|s| s.bg(rgb(ACCENT_BLUE)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |win, _, _, cx| {
                            win.row_action(target, row.clone(), action, cx);
                        }))
                })
                .child(label)
        };
        let separator = || div().h(px(1.0)).my(px(2.0)).bg(rgb(0x35353f));
        div()
            .id("structured-row-menu-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|win, _, _, cx| {
                    win.structured_editor.context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|win, _, _, cx| {
                    win.structured_editor.context_menu = None;
                    cx.notify();
                }),
            )
            .child(anchored().position(pos).snap_to_window_with_margin(px(8.0)).child(
                div()
                    .id("structured-row-menu")
                    .w(px(260.0))
                    .p_1()
                    .rounded_md()
                    .bg(rgb(0x232329))
                    .border_1()
                    .border_color(rgb(0x3a3a44))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(item(
                        "structured-menu-rename",
                        tr!("Rename").into(),
                        true,
                        false,
                        RowAction::Rename,
                        cx,
                    ))
                    .when(target == EditorTarget::PersonNames && !node.non_exportable, |m| {
                        m.child(item(
                            "structured-menu-title",
                            if node.title.is_none() {
                                tr!("Set Title…").into()
                            } else {
                                tr!("Edit Title…").into()
                            },
                            true,
                            false,
                            RowAction::EditTitle,
                            cx,
                        ))
                    })
                    .child(item(
                        "structured-menu-synonym",
                        tr!("Add Synonym…").into(),
                        true,
                        false,
                        RowAction::AddSynonym,
                        cx,
                    ))
                    .child(separator())
                    .child(item(
                        "structured-menu-add-child",
                        target.add_child_leaf_label().into(),
                        true,
                        false,
                        RowAction::AddChild { category: false },
                        cx,
                    ))
                    .child(item(
                        "structured-menu-add-child-category",
                        tr!("Add Child Category").into(),
                        true,
                        false,
                        RowAction::AddChild { category: true },
                        cx,
                    ))
                    .child(item(
                        "structured-menu-add-sibling",
                        tr!("Add Sibling Below").into(),
                        true,
                        false,
                        RowAction::AddSiblingBelow,
                        cx,
                    ))
                    .child(separator())
                    .child(item(
                        "structured-menu-indent",
                        tr!("Indent (make child of previous sibling)").into(),
                        can_indent(&path),
                        false,
                        RowAction::Indent,
                        cx,
                    ))
                    .child(item(
                        "structured-menu-outdent",
                        tr!("Outdent (move out of parent)").into(),
                        can_outdent(&path),
                        false,
                        RowAction::Outdent,
                        cx,
                    ))
                    .child(item(
                        "structured-menu-up",
                        tr!("Move Up").into(),
                        index > 0,
                        false,
                        RowAction::MoveUp,
                        cx,
                    ))
                    .child(item(
                        "structured-menu-down",
                        tr!("Move Down").into(),
                        index + 1 < siblings,
                        false,
                        RowAction::MoveDown,
                        cx,
                    ))
                    .child(item(
                        "structured-menu-move",
                        tr!("Move to Category…").into(),
                        true,
                        false,
                        RowAction::MoveToCategory,
                        cx,
                    ))
                    .child(separator())
                    .child(item(
                        "structured-menu-convert",
                        convert_label,
                        true,
                        false,
                        RowAction::ToggleCategory,
                        cx,
                    ))
                    .child(separator())
                    .child(item(
                        "structured-menu-delete",
                        tr!("Delete").into(),
                        true,
                        true,
                        RowAction::Delete,
                        cx,
                    )),
            ))
            .into_any_element()
    }

    fn render_move_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(sheet) = &self.structured_editor.move_sheet else {
            return div().into_any_element();
        };
        let (choices, new_category) = self.move_sheet_choices(cx);
        let roots = self.editor_roots(sheet.target, cx);
        let has_destinations = sheet
            .row
            .resolve(&roots)
            .is_some_and(|p| !move_destinations(&roots, &p).is_empty());
        let highlighted = sheet.highlighted;
        let row_name = if sheet.row.name.is_empty() {
            tr!("(empty)").to_string()
        } else {
            sheet.row.name.clone()
        };
        let choice_count = choices.len() + usize::from(new_category.is_some());
        let list = div()
            .id("move-sheet-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .children(choices.iter().enumerate().map(|(i, d)| {
                let active = i == highlighted;
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "move-choice-{i}"
                    ))))
                    .px_2()
                    .py(px(4.0))
                    .rounded_sm()
                    .bg(if active {
                        rgb(ACCENT_BLUE)
                    } else {
                        rgb(BG_GROUP)
                    })
                    .hover(|s| {
                        s.bg(if active {
                            rgb(ACCENT_BLUE)
                        } else {
                            rgb(BG_CARD)
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .on_click(cx.listener(move |win, ev: &ClickEvent, _, cx| {
                        if ev.click_count() >= 2 {
                            win.commit_move_sheet(Some(i), cx);
                        } else if let Some(sheet) = win.structured_editor.move_sheet.as_mut() {
                            sheet.highlighted = i;
                            cx.notify();
                        }
                    }))
                    .map(|row| {
                        if d.is_top_level() {
                            row.child(format!("⤒ {}", tr!("Top Level")))
                        } else {
                            row.child(div().text_color(rgb(TEXT_MUTED)).child(if d.is_container {
                                "▣"
                            } else {
                                "#"
                            }))
                            .child(if d.name.is_empty() {
                                tr!("(empty)").to_string()
                            } else {
                                d.name.clone()
                            })
                            .when(!d.path.is_empty(), |r| {
                                r.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(if active {
                                            rgb(0xdbeafe)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .child(d.path.join(" › ")),
                                )
                            })
                        }
                    })
            }))
            .when_some(new_category.clone(), |l, name| {
                let i = choices.len();
                let active = i == highlighted;
                l.child(
                    div()
                        .id("move-choice-new")
                        .px_2()
                        .py(px(4.0))
                        .rounded_sm()
                        .bg(if active {
                            rgb(ACCENT_BLUE)
                        } else {
                            rgb(BG_GROUP)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .on_click(cx.listener(move |win, ev: &ClickEvent, _, cx| {
                            if ev.click_count() >= 2 {
                                win.commit_move_sheet(Some(i), cx);
                            } else if let Some(sheet) = win.structured_editor.move_sheet.as_mut() {
                                sheet.highlighted = i;
                                cx.notify();
                            }
                        }))
                        .child(tr!("New top-level category “%@”", name)),
                )
            });

        div()
            .id("move-sheet-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::rgba(0x00000080))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("move-sheet")
                    .w(px(440.0))
                    .h(px(440.0))
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(BG_WINDOW))
                    .border_1()
                    .border_color(rgb(BORDER_STRONG))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(tr!("Move “%@”", row_name)),
                            )
                            .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(
                                if sheet.moves_children {
                                    tr!("Everything under it moves too.")
                                } else {
                                    tr!("Choose where it should go.")
                                },
                            )),
                    )
                    .child(self.render_input(
                        SettingsInputId::MoveSheetSearch,
                        &sheet.query,
                        tr!("Search categories"),
                        false,
                        cx,
                    ))
                    .child(if choice_count == 0 {
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(if has_destinations {
                                tr!("No matching categories")
                            } else {
                                tr!("There are no other categories yet.")
                            })
                            .into_any_element()
                    } else {
                        list.into_any_element()
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Self::small_button("move-sheet-cancel".into(), tr!("Cancel"), true)
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.structured_editor.move_sheet = None;
                                        win.active_input = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Self::small_button(
                                    "move-sheet-move".into(),
                                    tr!("Move"),
                                    choice_count > 0,
                                )
                                .when(choice_count > 0, |b| {
                                    b.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)).on_click(
                                        cx.listener(|win, _, _, cx| {
                                            win.commit_move_sheet(None, cx);
                                        }),
                                    )
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// Row menu entries (SwiftUI `rowMenu(for:)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowAction {
    Rename,
    EditTitle,
    AddSynonym,
    AddChild { category: bool },
    AddSiblingBelow,
    Indent,
    Outdent,
    MoveUp,
    MoveDown,
    MoveToCategory,
    ToggleCategory,
    Delete,
}

/// Tooltip with text built at render time.
struct TooltipOwned(SharedString);

impl Render for TooltipOwned {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        TooltipText::bubble(self.0.clone())
    }
}

/// Plain-text tooltip.
pub(super) struct TooltipText(pub(super) &'static str);

impl TooltipText {
    fn bubble(text: SharedString) -> Div {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(0x232329))
            .border_1()
            .border_color(rgb(0x3a3a44))
            .text_xs()
            .text_color(rgb(TEXT_PRIMARY))
            .child(text)
    }
}

impl Render for TooltipText {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(0x232329))
            .border_1()
            .border_color(rgb(0x3a3a44))
            .text_xs()
            .text_color(rgb(TEXT_PRIMARY))
            .child(self.0)
    }
}
