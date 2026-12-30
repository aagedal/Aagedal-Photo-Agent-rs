//! App-wide state for the two structured list files, Person Names
//! (`structured_person_shown.json`) and My Keywords (`structured_keywords.json`).
//!
//! Every write goes through `update_person_names` / `update_keyword_lists`, which refuse to
//! save while the file couldn't be read, check the file against the bytes last read or written
//! (an outside edit is reloaded instead of overwritten), write atomically and report errors.
//! See `crate::list_store` for the file rules.

use super::*;
use crate::list_store::{ListFileTracker, ListReload, ListSaveError, read_list_file};
use crate::structured_import::{
    empty_structured_person_shown, encode_structured_keyword_lists,
    encode_structured_person_shown, parse_structured_keyword_lists_json,
    parse_structured_person_shown_json, seed_structured_keyword_lists, structured_keywords_path,
    structured_person_shown_path,
};

/// Banner titles used in save error messages.
pub(crate) const PERSON_NAMES_TITLE: &str = "Person Names";
pub(crate) const KEYWORD_LISTS_TITLE: &str = "Structured Keywords";

/// Load state, baseline and revision of the structured list files.
#[derive(Debug, Default)]
pub(crate) struct StructuredListsState {
    pub(crate) person_names: ListFileTracker,
    pub(crate) keywords: ListFileTracker,
}

impl StructuredListsState {
    /// Reads both files at launch. A read failure leaves an empty Person Names tree (or the
    /// seed keyword list) in memory for display only: saving stays refused until the file reads.
    pub(super) fn load(
        legacy_keyword_tree: &[KeywordCategory],
    ) -> (Self, Vec<StructuredKeywordList>, StructuredKeywordList) {
        let mut state = Self::default();
        let mut person_names = empty_structured_person_shown();
        if let ListReload::Loaded(list) = state.person_names.apply_read(
            read_list_file(&structured_person_shown_path()),
            parse_structured_person_shown_json,
        ) {
            person_names = list;
        }
        let mut keyword_lists = seed_structured_keyword_lists(legacy_keyword_tree);
        if let ListReload::Loaded(lists) = state.keywords.apply_read(
            read_list_file(&structured_keywords_path()),
            |bytes| parse_structured_keyword_lists_json(bytes, legacy_keyword_tree),
        ) {
            keyword_lists = lists;
        }
        (state, keyword_lists, person_names)
    }

    /// Bumps whenever the installed Person Names tree or its load state changes.
    pub(crate) fn person_names_revision(&self) -> u64 {
        self.person_names.revision()
    }
}

impl PhotoApp {
    pub(crate) fn person_names_read_error(&self) -> Option<&str> {
        self.structured_lists.person_names.state.read_error()
    }

    pub(crate) fn keyword_lists_read_error(&self) -> Option<&str> {
        self.structured_lists.keywords.state.read_error()
    }

    /// Edits the Person Names tree and saves it. The in-memory tree only changes when the save
    /// succeeds; nothing is written when the edit changes nothing. On a conflict the tree is
    /// reloaded from disk so the user sees the outside edit.
    pub(crate) fn update_person_names<R>(
        &mut self,
        edit: impl FnOnce(&mut StructuredKeywordList) -> R,
    ) -> Result<R, ListSaveError> {
        let mut next = self.structured_person_shown.clone();
        let out = edit(&mut next);
        if next == self.structured_person_shown && !self.structured_lists.person_names.state.is_read_failed() {
            return Ok(out);
        }
        let bytes = encode_structured_person_shown(&next).map_err(ListSaveError::Write)?;
        match self
            .structured_lists
            .person_names
            .save(&structured_person_shown_path(), &bytes)
        {
            Ok(()) => {
                self.structured_person_shown = next;
                Ok(out)
            }
            Err(err) => {
                if err == ListSaveError::Conflict {
                    self.reload_person_names_from_disk();
                }
                Err(err)
            }
        }
    }

    /// Edits the My Keywords lists and saves them, with the same rules as `update_person_names`.
    pub(crate) fn update_keyword_lists<R>(
        &mut self,
        edit: impl FnOnce(&mut Vec<StructuredKeywordList>) -> R,
    ) -> Result<R, ListSaveError> {
        let mut next = self.structured_keyword_lists.clone();
        let out = edit(&mut next);
        if next == self.structured_keyword_lists && !self.structured_lists.keywords.state.is_read_failed() {
            return Ok(out);
        }
        let bytes = encode_structured_keyword_lists(&next).map_err(ListSaveError::Write)?;
        match self
            .structured_lists
            .keywords
            .save(&structured_keywords_path(), &bytes)
        {
            Ok(()) => {
                self.structured_keyword_lists = next;
                Ok(out)
            }
            Err(err) => {
                if err == ListSaveError::Conflict {
                    self.reload_keyword_lists_from_disk();
                }
                Err(err)
            }
        }
    }

    /// Re-reads `structured_person_shown.json`. Returns `true` when the installed tree or its
    /// load state changed (an unchanged file, including the app's own write, is a no-op).
    pub(crate) fn reload_person_names_from_disk(&mut self) -> bool {
        let read = read_list_file(&structured_person_shown_path());
        self.install_person_names_read(read)
    }

    pub(super) fn install_person_names_read(&mut self, read: crate::list_store::ListFileRead) -> bool {
        match self
            .structured_lists
            .person_names
            .apply_read(read, parse_structured_person_shown_json)
        {
            ListReload::Unchanged => false,
            ListReload::Loaded(list) => {
                self.structured_person_shown = list;
                true
            }
            ListReload::Missing => {
                self.structured_person_shown = empty_structured_person_shown();
                true
            }
            // Keep the tree in memory as it is; saving is refused until the file reads again.
            ListReload::ReadFailed(_) => true,
        }
    }

    /// Re-reads `structured_keywords.json`, with the same rules as the Person Names reload.
    pub(crate) fn reload_keyword_lists_from_disk(&mut self) -> bool {
        let read = read_list_file(&structured_keywords_path());
        self.install_keyword_lists_read(read)
    }

    pub(super) fn install_keyword_lists_read(&mut self, read: crate::list_store::ListFileRead) -> bool {
        let legacy = self.keyword_tree.clone();
        match self
            .structured_lists
            .keywords
            .apply_read(read, |bytes| parse_structured_keyword_lists_json(bytes, &legacy))
        {
            ListReload::Unchanged => false,
            ListReload::Loaded(lists) => {
                self.structured_keyword_lists = lists;
                true
            }
            ListReload::Missing => {
                self.structured_keyword_lists = seed_structured_keyword_lists(&legacy);
                true
            }
            ListReload::ReadFailed(_) => true,
        }
    }

    /// Re-reads both list files (after Sync Now, Reload, or a watcher tick).
    pub(crate) fn reload_structured_list_files(&mut self) -> bool {
        let person = self.reload_person_names_from_disk();
        let keywords = self.reload_keyword_lists_from_disk();
        person || keywords
    }
}
