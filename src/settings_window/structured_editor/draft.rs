//! Draft, Save / Revert, conflict handling, inline rename, the title and synonym popovers and the
//! keys of the structured list editors (SwiftUI `StructuredKeywordEditor` @ 8fce56c6).
//!
//! Edits change a draft copy of the list. Save (⌘S) writes the cleaned draft through
//! `PhotoApp::update_person_names` / `update_keyword_lists`; when the stored list moved on since
//! editing began (another window, or another Mac through iCloud) Save shows SwiftUI's
//! "<Title> Changed Elsewhere" alert with Keep Editing / Reload / Overwrite. Revert (and Esc)
//! ask "Discard Changes?" first.

use super::*;
use crate::keyboard::KeyMods;
use crate::structured_edit::{
    add_synonym, add_top_level, cleaned_for_save, remove_if_unnamed_leaf, remove_synonym, rename,
    set_title,
};
use gpui::{anchored, deferred};

/// The list being edited, and the stored tree it started from.
#[derive(Debug, Clone)]
pub(super) struct EditorDraft {
    /// Keyword list id; `None` for Person Names.
    pub(super) list_id: Option<String>,
    /// The stored tree when editing began. Save is refused when the store no longer matches.
    pub(super) baseline: Vec<StructuredKeywordNode>,
    pub(super) list: StructuredKeywordList,
}

impl EditorDraft {
    fn new(stored: &StructuredKeywordList, list_id: Option<String>) -> Self {
        Self {
            list_id,
            baseline: stored.nodes.clone(),
            list: stored.clone(),
        }
    }
}

/// What Save does with a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveCheck {
    Write,
    /// The stored list changed after editing began.
    ChangedElsewhere,
    /// The keyword list was deleted.
    ListGone,
}

pub(super) fn save_check(
    baseline: &[StructuredKeywordNode],
    stored: Option<&[StructuredKeywordNode]>,
    overwriting: bool,
) -> SaveCheck {
    match stored {
        None => SaveCheck::ListGone,
        Some(_) if overwriting => SaveCheck::Write,
        Some(nodes) if nodes == baseline => SaveCheck::Write,
        Some(_) => SaveCheck::ChangedElsewhere,
    }
}

/// Whether saving the draft would change the stored tree (SwiftUI compares the serialized text).
pub(super) fn has_unsaved_changes(
    draft: &[StructuredKeywordNode],
    stored: &[StructuredKeywordNode],
) -> bool {
    cleaned_for_save(draft) != cleaned_for_save(stored)
}

pub(super) fn added_feedback(name: &str) -> String {
    format!("Added \"{name}\" — review and Save to commit.")
}

pub(super) fn conflict_title(list_title: &str) -> String {
    format!("{list_title} Changed Elsewhere")
}

const CONFLICT_MESSAGE: &str = "The list was changed elsewhere after you opened it (for example on another Mac). Reload to see the current list and discard your edits, or Overwrite to replace it with your version.";
const SWITCH_LIST_MESSAGE: &str = "Save or revert your changes before switching to another structured keyword list, or discard them now.";

/// The visible row `delta` steps from `current` (the first row when nothing is selected).
pub(super) fn step_selection(
    rows: &[NodePath],
    current: Option<&[usize]>,
    delta: isize,
) -> Option<NodePath> {
    if rows.is_empty() {
        return None;
    }
    let Some(idx) = current.and_then(|c| rows.iter().position(|r| r.as_slice() == c)) else {
        return rows.first().cloned();
    };
    let next = (idx as isize + delta).clamp(0, rows.len() as isize - 1) as usize;
    rows.get(next).cloned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PopoverKind {
    Title,
    Synonyms,
}

/// Title / synonym popover under a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RowPopover {
    pub(super) target: EditorTarget,
    pub(super) path: NodePath,
    pub(super) kind: PopoverKind,
}

/// The editor's alerts. They are modal: Esc picks Keep Editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EditorAlert {
    /// "Discard Changes?" from Revert or Esc.
    Discard(EditorTarget),
    /// "<Title> Changed Elsewhere" from Save.
    Conflict(EditorTarget),
    /// "Discard Unsaved Changes?" before switching keyword lists.
    SwitchList(usize),
}

impl EditorTarget {
    fn list_kind(self) -> StructuredListKind {
        match self {
            Self::PersonNames => StructuredListKind::PersonNames,
            Self::KeywordList => StructuredListKind::Keywords,
        }
    }
}

impl StructuredEditorState {
    pub(super) fn draft_slot(&mut self, target: EditorTarget) -> &mut Option<EditorDraft> {
        match target {
            EditorTarget::PersonNames => &mut self.person_draft,
            EditorTarget::KeywordList => &mut self.keyword_draft,
        }
    }

    /// Drops the draft (after an import or Clear replaced the list), and the rename or popover
    /// on it.
    pub(in crate::settings_window) fn drop_draft(&mut self, target: EditorTarget) {
        *self.draft_slot(target) = None;
        if self.renaming.as_ref().is_some_and(|(t, _)| *t == target) {
            self.renaming = None;
        }
        if self.popover.as_ref().is_some_and(|p| p.target == target) {
            self.popover = None;
        }
    }
}

impl SettingsWindow {
    /// The editor on screen, if any.
    pub(super) fn visible_editor_target(&self) -> Option<EditorTarget> {
        match self.active_tab {
            SettingsTab::StructuredPersonShown => Some(EditorTarget::PersonNames),
            SettingsTab::Keywords if self.keywords_subtab == KeywordsSettingsSubtab::Structured => {
                Some(EditorTarget::KeywordList)
            }
            _ => None,
        }
    }

    fn selected_keyword_list_id(&self, cx: &App) -> Option<String> {
        self.app
            .read(cx)
            .structured_keyword_lists
            .get(self.selected_kw_list_index)
            .map(|l| l.id.clone())
    }

    /// The stored list a draft belongs to.
    fn stored_list(
        &self,
        target: EditorTarget,
        list_id: Option<&str>,
        cx: &App,
    ) -> Option<StructuredKeywordList> {
        let app = self.app.read(cx);
        match target {
            EditorTarget::PersonNames => Some(app.structured_person_shown.clone()),
            EditorTarget::KeywordList => app
                .structured_keyword_lists
                .iter()
                .find(|l| Some(l.id.as_str()) == list_id)
                .cloned(),
        }
    }

    /// The draft the editor shows: Person Names' draft, or the keyword draft while its list is
    /// selected.
    pub(super) fn active_draft(&self, target: EditorTarget, cx: &App) -> Option<&EditorDraft> {
        match target {
            EditorTarget::PersonNames => self.structured_editor.person_draft.as_ref(),
            EditorTarget::KeywordList => {
                let selected = self.selected_keyword_list_id(cx)?;
                self.structured_editor
                    .keyword_draft
                    .as_ref()
                    .filter(|d| d.list_id.as_deref() == Some(selected.as_str()))
            }
        }
    }

    /// True when Save would change the stored list (a full compare, for Revert, Esc and list
    /// switches).
    pub(super) fn editor_has_unsaved_changes(&self, target: EditorTarget, cx: &App) -> bool {
        let Some(draft) = self.active_draft(target, cx) else {
            return false;
        };
        self.stored_list(target, draft.list_id.as_deref(), cx)
            .is_none_or(|stored| has_unsaved_changes(&draft.list.nodes, &stored.nodes))
    }

    /// The list couldn't be read: editing and saving are refused until it reads again.
    pub(super) fn editor_read_error(&self, target: EditorTarget, cx: &App) -> Option<String> {
        let app = self.app.read(cx);
        match target {
            EditorTarget::PersonNames => app.person_names_read_error(),
            EditorTarget::KeywordList => app.keyword_lists_read_error(),
        }
        .map(str::to_string)
    }

    /// Applies `edit` to the draft, starting one from the stored list.
    pub(in crate::settings_window) fn edit_draft_list<R>(
        &mut self,
        target: EditorTarget,
        edit: impl FnOnce(&mut StructuredKeywordList) -> R,
        cx: &mut Context<Self>,
    ) -> Result<R, ListSaveError> {
        if let Some(err) = self.editor_read_error(target, cx) {
            return Err(ListSaveError::ReadFailed(err));
        }
        let list_id = match target {
            EditorTarget::PersonNames => None,
            EditorTarget::KeywordList => Some(
                self.selected_keyword_list_id(cx)
                    .ok_or_else(|| ListSaveError::Write("no keyword list is selected".into()))?,
            ),
        };
        if self.active_draft(target, cx).is_none() {
            let stored = self
                .stored_list(target, list_id.as_deref(), cx)
                .ok_or_else(|| ListSaveError::Write("the list no longer exists".into()))?;
            *self.structured_editor.draft_slot(target) = Some(EditorDraft::new(&stored, list_id));
        }
        let Some(draft) = self.structured_editor.draft_slot(target).as_mut() else {
            return Err(ListSaveError::Write("the list no longer exists".into()));
        };
        let out = edit(&mut draft.list);
        // SwiftUI clears "Saved" on the next edit.
        if self.structured_editor.feedback(target).map(String::as_str) == Some("Saved") {
            self.structured_editor.set_feedback(target, None);
        }
        cx.notify();
        Ok(out)
    }

    // -----------------------------------------------------------------------
    // Save / Revert / Reload
    // -----------------------------------------------------------------------

    /// Save (⌘S). `overwriting` skips the changed-elsewhere check (the alert's Overwrite).
    pub(super) fn save_structured_draft(
        &mut self,
        target: EditorTarget,
        overwriting: bool,
        cx: &mut Context<Self>,
    ) {
        self.commit_rename(cx);
        self.structured_editor.alert = None;
        let Some(draft) = self.active_draft(target, cx).cloned() else {
            return;
        };
        let stored = self.stored_list(target, draft.list_id.as_deref(), cx);
        match save_check(
            &draft.baseline,
            stored.as_ref().map(|l| l.nodes.as_slice()),
            overwriting,
        ) {
            SaveCheck::ListGone => {
                *self.structured_editor.draft_slot(target) = None;
                self.structured_editor.set_feedback(
                    target,
                    Some("Save failed: the list no longer exists.".to_string()),
                );
                cx.notify();
                return;
            }
            SaveCheck::ChangedElsewhere => {
                self.structured_editor.alert = Some(EditorAlert::Conflict(target));
                cx.notify();
                return;
            }
            SaveCheck::Write => {}
        }
        let cleaned = cleaned_for_save(&draft.list.nodes);
        let list_id = draft.list_id.clone();
        let result = self.app.update(cx, |app, cx| {
            let result = match target {
                EditorTarget::PersonNames => app.update_person_names(|list| list.nodes = cleaned),
                EditorTarget::KeywordList => app.update_keyword_lists(|lists| {
                    if let Some(list) = lists.iter_mut().find(|l| Some(&l.id) == list_id.as_ref()) {
                        list.nodes = cleaned;
                    }
                }),
            };
            cx.notify();
            result
        });
        match result {
            Ok(()) => {
                *self.structured_editor.draft_slot(target) = None;
                self.structured_editor
                    .set_feedback(target, Some("Saved".to_string()));
            }
            // The store reloaded the list from disk.
            Err(ListSaveError::Conflict) => {
                self.structured_editor.alert = Some(EditorAlert::Conflict(target));
            }
            Err(err) => self
                .structured_editor
                .set_feedback(target, Some(format!("Save failed: {err}"))),
        }
        cx.notify();
    }

    /// Revert: ends a rename first (like SwiftUI's Cancel); otherwise asks before discarding.
    pub(super) fn revert_structured_draft(&mut self, target: EditorTarget, cx: &mut Context<Self>) {
        if self.cancel_rename(cx) {
            return;
        }
        if self.active_draft(target, cx).is_none() {
            return;
        }
        if self.editor_has_unsaved_changes(target, cx) {
            self.structured_editor.alert = Some(EditorAlert::Discard(target));
        } else {
            self.structured_editor.drop_draft(target);
        }
        cx.notify();
    }

    /// Discard / Reload: drops the draft and re-reads the list.
    pub(super) fn reload_structured_editor(&mut self, target: EditorTarget, cx: &mut Context<Self>) {
        self.structured_editor.alert = None;
        if self.active_input == Some(SettingsInputId::StructuredRename)
            || self.active_input == Some(SettingsInputId::StructuredPopover)
        {
            self.active_input = None;
        }
        self.structured_editor.drop_draft(target);
        self.app.update(cx, |app, cx| {
            app.reload_structured_list(target.list_kind());
            cx.notify();
        });
        let error = self.editor_read_error(target, cx);
        self.structured_editor.set_feedback(target, error);
        cx.notify();
    }

    /// Clicking another keyword list: asks first when the current list has unsaved edits.
    pub(in crate::settings_window) fn request_keyword_list_switch(&mut self, index: usize, cx: &mut Context<Self>) {
        if index != self.selected_kw_list_index
            && self.editor_has_unsaved_changes(EditorTarget::KeywordList, cx)
        {
            self.structured_editor.alert = Some(EditorAlert::SwitchList(index));
        } else {
            self.selected_kw_list_index = index;
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Adding rows and inline rename
    // -----------------------------------------------------------------------

    /// "Add Name" / "Add Category" (⌘N adds a name): an empty top-level row in rename.
    pub(super) fn add_top_level_row(
        &mut self,
        target: EditorTarget,
        category: bool,
        cx: &mut Context<Self>,
    ) {
        self.commit_rename(cx);
        match self.edit_tree(target, |nodes| add_top_level(nodes, category), cx) {
            Ok(path) => self.start_rename(target, path, cx),
            Err(err) => self.report_edit_error(target, err),
        }
    }

    pub(super) fn start_rename(&mut self, target: EditorTarget, path: NodePath, cx: &mut Context<Self>) {
        self.structured_editor.context_menu = None;
        self.structured_editor.popover = None;
        let roots = self.editor_roots(target, cx);
        let Some(node) = node_at(&roots, &path) else {
            return;
        };
        self.structured_editor.rename_buf = TextFieldBuffer::single_line(node.name.clone());
        self.select_row(target, path.clone(), cx);
        self.structured_editor.renaming = Some((target, path));
        self.active_input = Some(SettingsInputId::StructuredRename);
        cx.notify();
    }

    /// The row being renamed in `target`, while its field has focus.
    pub(super) fn renaming_path(&self, target: EditorTarget) -> Option<&NodePath> {
        if self.active_input != Some(SettingsInputId::StructuredRename) {
            return None;
        }
        self.structured_editor
            .renaming
            .as_ref()
            .filter(|(t, _)| *t == target)
            .map(|(_, p)| p)
    }

    /// Writes the rename field into the draft as you type (SwiftUI binds the row's name).
    fn live_rename(&mut self, cx: &mut Context<Self>) {
        let Some((target, path)) = self.structured_editor.renaming.clone() else {
            return;
        };
        let value = self.structured_editor.rename_buf.value.clone();
        let before = self.editor_roots(target, cx);
        let Some(old) = RowRef::new(&before, path.clone()) else {
            return;
        };
        if old.name == crate::structured_edit::sanitized_single_line(&value) {
            return;
        }
        match self.edit_tree(target, |nodes| rename(nodes, &path, &value), cx) {
            Ok(_) => {
                let after = self.editor_roots(target, cx);
                if let Some(new) = RowRef::new(&after, path) {
                    let expanded = self.structured_editor.expanded_mut(target);
                    if expanded.remove(&old.name_path()) {
                        expanded.insert(new.name_path());
                    }
                    *self.structured_editor.selected_mut(target) = Some(new);
                }
            }
            Err(err) => {
                self.structured_editor.renaming = None;
                self.active_input = None;
                self.report_edit_error(target, err);
            }
        }
    }

    /// Return: ends the rename, keeping the name.
    pub(super) fn commit_rename(&mut self, cx: &mut Context<Self>) {
        if self.structured_editor.renaming.take().is_some() {
            if self.active_input == Some(SettingsInputId::StructuredRename) {
                self.active_input = None;
            }
            cx.notify();
        }
    }

    /// Esc: ends the rename and removes the row if it was never named (an aborted add). Returns
    /// whether a rename was open.
    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((target, path)) = self.structured_editor.renaming.take() else {
            return false;
        };
        if self.active_input == Some(SettingsInputId::StructuredRename) {
            self.active_input = None;
        }
        let roots = self.editor_roots(target, cx);
        let unnamed_leaf = node_at(&roots, &path)
            .is_some_and(|n| n.name.trim().is_empty() && n.children.is_empty());
        if unnamed_leaf
            && let Ok(true) =
                self.edit_tree(target, |nodes| remove_if_unnamed_leaf(nodes, &path), cx)
        {
            *self.structured_editor.selected_mut(target) = None;
        }
        cx.notify();
        true
    }

    // -----------------------------------------------------------------------
    // Title and synonym popovers
    // -----------------------------------------------------------------------

    pub(super) fn open_row_popover(
        &mut self,
        target: EditorTarget,
        path: NodePath,
        kind: PopoverKind,
        cx: &mut Context<Self>,
    ) {
        self.commit_rename(cx);
        self.structured_editor.context_menu = None;
        let roots = self.editor_roots(target, cx);
        let Some(node) = node_at(&roots, &path) else {
            return;
        };
        if kind == PopoverKind::Title && (target != EditorTarget::PersonNames || node.non_exportable)
        {
            return;
        }
        let text = match kind {
            PopoverKind::Title => node.title.clone().unwrap_or_default(),
            PopoverKind::Synonyms => String::new(),
        };
        self.structured_editor.popover_buf = TextFieldBuffer::single_line(text);
        self.select_row(target, path.clone(), cx);
        self.structured_editor.popover = Some(RowPopover { target, path, kind });
        self.active_input = Some(SettingsInputId::StructuredPopover);
        cx.notify();
    }

    pub(super) fn close_row_popover(&mut self, cx: &mut Context<Self>) {
        if self.structured_editor.popover.take().is_some() {
            if self.active_input == Some(SettingsInputId::StructuredPopover) {
                self.active_input = None;
            }
            cx.notify();
        }
    }

    /// Sets the popover row's title (`None` clears it); nothing happens when it is unchanged.
    fn apply_popover_title(&mut self, title: Option<String>, cx: &mut Context<Self>) {
        let Some(popover) = self.structured_editor.popover.clone() else {
            return;
        };
        let roots = self.editor_roots(popover.target, cx);
        let normalized = crate::structured_import::sanitized_structured_title(title.as_deref());
        if node_at(&roots, &popover.path).is_none_or(|n| n.title == normalized) {
            return;
        }
        let path = popover.path.clone();
        if let Err(err) = self.edit_tree(
            popover.target,
            |nodes| set_title(nodes, &path, normalized.as_deref()),
            cx,
        ) {
            self.report_edit_error(popover.target, err);
        }
    }

    /// Title: Done (or Return). Synonyms: Add (or Return).
    pub(super) fn submit_row_popover(&mut self, cx: &mut Context<Self>) {
        let Some(popover) = self.structured_editor.popover.clone() else {
            return;
        };
        let text = self.structured_editor.popover_buf.value.clone();
        match popover.kind {
            PopoverKind::Title => {
                self.apply_popover_title(Some(text), cx);
                self.close_row_popover(cx);
            }
            PopoverKind::Synonyms => {
                let trimmed = text.trim().to_string();
                let roots = self.editor_roots(popover.target, cx);
                let lower = trimmed.to_lowercase();
                let is_new = !trimmed.is_empty()
                    && node_at(&roots, &popover.path)
                        .is_some_and(|n| !n.synonyms.iter().any(|s| s.to_lowercase() == lower));
                if is_new {
                    let path = popover.path.clone();
                    if let Err(err) =
                        self.edit_tree(popover.target, |nodes| add_synonym(nodes, &path, &trimmed), cx)
                    {
                        self.report_edit_error(popover.target, err);
                    }
                }
                self.structured_editor.popover_buf.clear();
                cx.notify();
            }
        }
    }

    fn clear_popover_title(&mut self, cx: &mut Context<Self>) {
        self.structured_editor.popover_buf.clear();
        self.apply_popover_title(None, cx);
        self.close_row_popover(cx);
    }

    fn remove_popover_synonym(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(popover) = self.structured_editor.popover.clone() else {
            return;
        };
        let path = popover.path.clone();
        if let Err(err) =
            self.edit_tree(popover.target, |nodes| remove_synonym(nodes, &path, index), cx)
        {
            self.report_edit_error(popover.target, err);
        }
        cx.notify();
    }

    /// The popover drawn under `row_path` in `target`, if open there.
    pub(super) fn render_row_popover(
        &self,
        target: EditorTarget,
        row_path: &[usize],
        node: &StructuredKeywordNode,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let popover = self
            .structured_editor
            .popover
            .as_ref()
            .filter(|p| p.target == target && p.path.as_slice() == row_path)?;
        let name = if node.name.is_empty() {
            "(unnamed)".to_string()
        } else {
            node.name.clone()
        };
        let buf = &self.structured_editor.popover_buf;
        let heading = |text: String| {
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(text)
        };
        let caption = |text: &'static str| {
            div()
                .text_size(px(11.0))
                .text_color(rgb(TEXT_MUTED))
                .child(text)
        };
        let body = match popover.kind {
            PopoverKind::Title => {
                let can_clear = node.title.is_some() || !buf.value.is_empty();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(heading(format!("Title for \"{name}\"")))
                    .child(caption(
                        "Optional role or job title used by {persons:title}, {persons:titleFirst}, and {persons:titleAfter}.",
                    ))
                    .child(self.render_input(
                        SettingsInputId::StructuredPopover,
                        buf,
                        "e.g. statsminister",
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().when(can_clear, |d| {
                                d.child(
                                    Self::small_button("structured-title-clear".into(), "Clear", true)
                                        .text_color(rgb(0xfca5a5))
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.clear_popover_title(cx);
                                        })),
                                )
                            }))
                            .child(
                                Self::small_button("structured-title-done".into(), "Done", true)
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.submit_row_popover(cx);
                                    })),
                            ),
                    )
            }
            PopoverKind::Synonyms => {
                let can_add = !buf.value.trim().is_empty();
                let synonyms = node.synonyms.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(heading(format!("Synonyms for \"{name}\"")))
                    .child(caption("Synonyms travel with the parent keyword when added to an image."))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().flex_1().child(self.render_input(
                                SettingsInputId::StructuredPopover,
                                buf,
                                "Add synonym",
                                false,
                                cx,
                            )))
                            .child(
                                Self::small_button("structured-synonym-add".into(), "Add", can_add)
                                    .when(can_add, |b| {
                                        b.on_click(cx.listener(|win, _, _, cx| {
                                            win.submit_row_popover(cx);
                                        }))
                                    }),
                            ),
                    )
                    .child(if synonyms.is_empty() {
                        div()
                            .py_2()
                            .flex()
                            .justify_center()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child("No synonyms yet")
                            .into_any_element()
                    } else {
                        div()
                            .id("structured-synonym-list")
                            .max_h(px(200.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .children(synonyms.into_iter().enumerate().map(|(i, synonym)| {
                                let help: SharedString = format!("Remove synonym {synonym}").into();
                                div()
                                    .px_1p5()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_GROUP))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(synonym)
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "structured-synonym-remove-{i}"
                                            ))))
                                            .px_1()
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                            .cursor_pointer()
                                            .tooltip(move |_, cx| {
                                                cx.new(|_| TooltipOwned(help.clone())).into()
                                            })
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.remove_popover_synonym(i, cx);
                                            }))
                                            .child("✕"),
                                    )
                            }))
                            .into_any_element()
                    })
            }
        };
        let card = div()
            .id("structured-row-popover")
            .mt_1()
            .w(px(280.0))
            .p_3()
            .rounded_lg()
            .bg(rgb(BG_WINDOW))
            .border_1()
            .border_color(rgb(BORDER_STRONG))
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|win, _, _, cx| win.close_row_popover(cx)))
            .child(body);
        Some(
            deferred(anchored().snap_to_window_with_margin(px(8.0)).child(card))
                .with_priority(1)
                .into_any_element(),
        )
    }

    // -----------------------------------------------------------------------
    // Footer and alerts
    // -----------------------------------------------------------------------

    /// Feedback or "Unsaved changes", then Revert and Save.
    pub(super) fn render_structured_footer(
        &self,
        target: EditorTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefix = target.id_prefix();
        let dirty = self.active_draft(target, cx).is_some();
        let can_save = dirty && self.editor_read_error(target, cx).is_none();
        let status = match self.structured_editor.feedback(target).cloned() {
            Some(feedback) => div()
                .text_color(rgb(TEXT_SECONDARY))
                .child(feedback)
                .into_any_element(),
            None if dirty => div()
                .text_color(rgb(0xf59e0b))
                .child("Unsaved changes")
                .into_any_element(),
            None => div().into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .pt_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .child(status),
            )
            .child(
                Self::small_button(format!("{prefix}-revert"), "Revert", dirty).when(dirty, |b| {
                    b.on_click(cx.listener(move |win, _, _, cx| {
                        win.revert_structured_draft(target, cx);
                    }))
                }),
            )
            .child(
                Self::small_button(format!("{prefix}-save"), "Save", can_save).when(can_save, |b| {
                    b.bg(rgb(ACCENT_BLUE))
                        .text_color(rgb(0xffffff))
                        .on_click(cx.listener(move |win, _, _, cx| {
                            win.save_structured_draft(target, false, cx);
                        }))
                }),
            )
            .into_any_element()
    }

    pub(super) fn render_structured_alert(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let alert = self.structured_editor.alert?;
        let (title, message) = match alert {
            EditorAlert::Discard(target) => (
                "Discard Changes?".to_string(),
                format!("Your unsaved changes to “{}” will be lost.", target.title()),
            ),
            EditorAlert::Conflict(target) => {
                (conflict_title(target.title()), CONFLICT_MESSAGE.to_string())
            }
            EditorAlert::SwitchList(_) => (
                "Discard Unsaved Changes?".to_string(),
                SWITCH_LIST_MESSAGE.to_string(),
            ),
        };
        let button = |id: &'static str, label: &'static str, destructive: bool| {
            Self::small_button(id.into(), label, true)
                .px_3()
                .py_1()
                .when(destructive, |b| b.text_color(rgb(0xfca5a5)))
        };
        let keep = button("structured-alert-keep", "Keep Editing", false).on_click(cx.listener(
            |win, _, _, cx| {
                win.structured_editor.alert = None;
                cx.notify();
            },
        ));
        let mut buttons = vec![keep.into_any_element()];
        match alert {
            EditorAlert::Discard(target) => buttons.push(
                button("structured-alert-discard", "Discard", true)
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.reload_structured_editor(target, cx);
                    }))
                    .into_any_element(),
            ),
            EditorAlert::Conflict(target) => {
                buttons.push(
                    button("structured-alert-reload", "Reload", false)
                        .on_click(cx.listener(move |win, _, _, cx| {
                            win.reload_structured_editor(target, cx);
                        }))
                        .into_any_element(),
                );
                buttons.push(
                    button("structured-alert-overwrite", "Overwrite", true)
                        .on_click(cx.listener(move |win, _, _, cx| {
                            win.save_structured_draft(target, true, cx);
                        }))
                        .into_any_element(),
                );
            }
            EditorAlert::SwitchList(index) => buttons.push(
                button("structured-alert-switch", "Discard & Switch", true)
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.structured_editor.alert = None;
                        win.structured_editor.drop_draft(EditorTarget::KeywordList);
                        win.selected_kw_list_index = index;
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        }
        Some(
            div()
                .id("structured-alert-backdrop")
                .absolute()
                .inset_0()
                .bg(gpui::rgba(0x00000080))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("structured-alert")
                        .w(px(380.0))
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(BG_WINDOW))
                        .border_1()
                        .border_color(rgb(BORDER_STRONG))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(message),
                        )
                        .child(div().flex().justify_end().gap_2().children(buttons)),
                )
                .into_any_element(),
        )
    }

    // -----------------------------------------------------------------------
    // Keys
    // -----------------------------------------------------------------------

    /// Keys of the structured editors: the alerts, the rename and popover fields, ⌘S, ⌘N, and
    /// with no field focused Return (add sibling), Tab / ⇧Tab (indent / outdent), arrows,
    /// Delete, and Esc (asks before discarding unsaved edits instead of closing Settings).
    pub(in crate::settings_window) fn handle_structured_editor_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = crate::keyboard::canonical_modifiers(&event.keystroke.modifiers);

        if self.structured_editor.alert.is_some() {
            if key == "escape" {
                self.structured_editor.alert = None;
                cx.notify();
            }
            return true;
        }
        match self.active_input {
            Some(SettingsInputId::StructuredRename) => {
                return self.handle_structured_field_key(event, true, cx);
            }
            Some(SettingsInputId::StructuredPopover) => {
                return self.handle_structured_field_key(event, false, cx);
            }
            _ => {}
        }
        let Some(target) = self.visible_editor_target() else {
            return false;
        };
        if mods == KeyMods::COMMAND && key.eq_ignore_ascii_case("s") {
            if self.active_draft(target, cx).is_some() {
                self.save_structured_draft(target, false, cx);
            }
            return true;
        }
        if mods == KeyMods::COMMAND && key.eq_ignore_ascii_case("n") {
            self.active_input = None;
            self.add_top_level_row(target, false, cx);
            return true;
        }
        if self.active_input.is_some() {
            return false;
        }
        if key == "escape" {
            if self.structured_editor.context_menu.take().is_some()
                || self.structured_editor.popover.take().is_some()
                || self.structured_editor.confirm_delete.take().is_some()
            {
                cx.notify();
                return true;
            }
            if self.editor_has_unsaved_changes(target, cx) {
                self.structured_editor.alert = Some(EditorAlert::Discard(target));
                cx.notify();
                return true;
            }
            return false;
        }

        let roots = self.editor_roots(target, cx);
        let selected = self.structured_editor.selected(target).cloned();
        let selected_path = selected.as_ref().and_then(|r| r.resolve(&roots));
        let action = match (key, mods) {
            ("enter", KeyMods::NONE) => Some(RowAction::AddSiblingBelow),
            ("tab", KeyMods::NONE) => Some(RowAction::Indent),
            ("tab", KeyMods::SHIFT) => Some(RowAction::Outdent),
            ("backspace" | "delete", KeyMods::NONE) => Some(RowAction::Delete),
            _ => None,
        };
        if let Some(action) = action {
            let Some(row) = selected.filter(|_| selected_path.is_some()) else {
                return false;
            };
            let path = selected_path.unwrap_or_default();
            let allowed = match action {
                RowAction::Indent => crate::structured_edit::can_indent(&path),
                RowAction::Outdent => crate::structured_edit::can_outdent(&path),
                _ => true,
            };
            if allowed {
                self.row_action(target, row, action, cx);
            }
            return allowed;
        }

        if mods != KeyMods::NONE {
            return false;
        }
        let search = match target {
            EditorTarget::PersonNames => self.person_search_buf.value.trim().to_string(),
            EditorTarget::KeywordList => self.kw_search_buf.value.trim().to_string(),
        };
        let expanded = self.structured_editor.expanded(target).clone();
        let key_for = |path: &[usize]| {
            let mut names = ancestor_names(&roots, path);
            if let Some(n) = node_at(&roots, path) {
                names.push(n.name.clone());
            }
            names
        };
        let is_expanded = |path: &[usize]| expanded.contains(&key_for(path));
        let rows: Vec<NodePath> = visible_rows(&roots, &is_expanded, &search)
            .into_iter()
            .map(|r| r.path)
            .collect();
        let next = match key {
            "up" => step_selection(&rows, selected_path.as_deref(), -1),
            "down" => step_selection(&rows, selected_path.as_deref(), 1),
            "right" | "left" => {
                let Some(path) = selected_path else {
                    return false;
                };
                let has_children = node_at(&roots, &path).is_some_and(|n| !n.children.is_empty());
                let open = has_children && is_expanded(&path);
                if key == "right" {
                    if !has_children {
                        return false;
                    }
                    if !open {
                        self.structured_editor
                            .expanded_mut(target)
                            .insert(key_for(&path));
                        cx.notify();
                        return true;
                    }
                    let mut child = path.clone();
                    child.push(0);
                    Some(child)
                } else {
                    if open {
                        self.structured_editor
                            .expanded_mut(target)
                            .remove(&key_for(&path));
                        cx.notify();
                        return true;
                    }
                    if path.len() < 2 {
                        return false;
                    }
                    Some(path[..path.len() - 1].to_vec())
                }
            }
            _ => return false,
        };
        if let Some(path) = next {
            self.select_row(target, path, cx);
            cx.notify();
        }
        true
    }

    /// Text keys of the rename field (`rename`) or the popover field.
    fn handle_structured_field_key(
        &mut self,
        event: &KeyDownEvent,
        rename: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = crate::keyboard::canonical_modifiers(&event.keystroke.modifiers);
        if mods == KeyMods::COMMAND && event.keystroke.key.eq_ignore_ascii_case("s") {
            if let Some(target) = self.visible_editor_target() {
                self.close_row_popover(cx);
                self.save_structured_draft(target, false, cx);
            }
            return true;
        }
        let clip = cx.read_from_clipboard().and_then(|c| c.text());
        let mut pending_clip = None;
        let buf = if rename {
            &mut self.structured_editor.rename_buf
        } else {
            &mut self.structured_editor.popover_buf
        };
        let action = buf.handle_key(event, clip, |item| pending_clip = Some(item));
        if let Some(item) = pending_clip {
            cx.write_to_clipboard(item);
        }
        match (action, rename) {
            (TextKeyAction::Ignored, _) => return false,
            (TextKeyAction::CursorMoved, _) => {}
            (TextKeyAction::Changed, true) => self.live_rename(cx),
            (TextKeyAction::Changed, false) => {
                // The title applies as you type, like SwiftUI.
                if self
                    .structured_editor
                    .popover
                    .as_ref()
                    .is_some_and(|p| p.kind == PopoverKind::Title)
                {
                    let text = self.structured_editor.popover_buf.value.clone();
                    self.apply_popover_title(Some(text), cx);
                }
            }
            (TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. }, true)
            | (TextKeyAction::Tab(_), true) => self.commit_rename(cx),
            (TextKeyAction::Cancel, true) => {
                self.cancel_rename(cx);
            }
            (TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. }, false) => {
                self.submit_row_popover(cx);
            }
            (TextKeyAction::Cancel, false) => self.close_row_popover(cx),
            (TextKeyAction::Tab(_), false) => {}
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str) -> StructuredKeywordNode {
        StructuredKeywordNode {
            name: name.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn save_is_refused_when_the_stored_list_moved_on() {
        let baseline = vec![node("Anna")];
        let same = baseline.clone();
        let changed = vec![node("Anna"), node("Bo")];
        assert_eq!(save_check(&baseline, Some(&same), false), SaveCheck::Write);
        assert_eq!(
            save_check(&baseline, Some(&changed), false),
            SaveCheck::ChangedElsewhere
        );
        assert_eq!(save_check(&baseline, Some(&changed), true), SaveCheck::Write);
        assert_eq!(save_check(&baseline, None, true), SaveCheck::ListGone);
    }

    #[test]
    fn unsaved_changes_ignore_blank_rows_and_padding() {
        let stored = vec![node("Anna")];
        assert!(!has_unsaved_changes(&[node("Anna "), node("")], &stored));
        assert!(has_unsaved_changes(&[node("Anna"), node("Bo")], &stored));
    }

    #[test]
    fn selection_steps_through_visible_rows() {
        let rows = vec![vec![0], vec![0, 0], vec![1]];
        assert_eq!(step_selection(&rows, None, 1), Some(vec![0]));
        assert_eq!(step_selection(&rows, Some(&[0]), 1), Some(vec![0, 0]));
        assert_eq!(step_selection(&rows, Some(&[1]), 1), Some(vec![1]));
        assert_eq!(step_selection(&rows, Some(&[0]), -1), Some(vec![0]));
        assert_eq!(step_selection(&[], None, 1), None);
    }

    #[test]
    fn messages_follow_swiftui() {
        assert_eq!(
            added_feedback("Anna"),
            "Added \"Anna\" — review and Save to commit."
        );
        assert_eq!(
            conflict_title("Person Names"),
            "Person Names Changed Elsewhere"
        );
    }
}
