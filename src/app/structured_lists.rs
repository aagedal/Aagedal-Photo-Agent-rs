//! App-wide state for the structured lists, stored in SwiftUI's managed Lists folder
//! (`app_paths::SharedLibrary::Lists.dir()`, local or iCloud as SwiftUI decides):
//! - Person Names: `structured/personShown.txt`
//! - My Keywords: `structured/keywords.txt`; custom lists and active flags: `structured/library.json`
//! - Approved keywords: `approved/keywords.txt` (switch and mode in `approvedList.keywords.*`, see
//!   `crate::approved_keywords_settings`)
//!
//! Every write goes through `update_person_names` / `update_keyword_lists` /
//! `clear_person_names` / `update_approved_keywords`, which refuse to save while a file couldn't be read (including an
//! evicted iCloud placeholder) or while iCloud lists are on but iCloud Drive is unavailable,
//! check the file against the bytes last read or written (an outside edit is reloaded instead
//! of overwritten), write atomically and report errors. See `crate::list_store`.

use super::*;
use crate::app_paths::SharedLibrary;
use crate::list_store::{ListFileRead, ListFileTracker, ListReload, ListSaveError};
use crate::list_watcher::{LIST_WATCH_INTERVAL, ListWatcher};
use crate::structured_import::{StructuredKeywordNode, empty_structured_person_shown};
use crate::swift_lists::{
    APPROVED_KEYWORDS_REL_PATH, EVICTED_MESSAGE, KEYWORDS_REL_PATH, LIBRARY_REL_PATH,
    LegacyListMigration, LibraryDocument, MY_KEYWORDS_LIST_ID, PERSON_SHOWN_REL_PATH,
    decode_managed_text, encode_approved_list, icloud_placeholder_path, keyword_lists_from_swift,
    keyword_lists_to_swift, migrate_legacy_rust_lists, normalize_keyword_lists_for_swift,
    normalized_approved_entries, parse_approved_list, parse_swift_structured_text,
    read_managed_list_file, request_icloud_download, serialize_swift_structured,
};

/// Banner titles used in save error messages.
pub(crate) const PERSON_NAMES_TITLE: &str = "Person Names";
pub(crate) const KEYWORD_LISTS_TITLE: &str = "Structured Keywords";
pub(crate) const APPROVED_KEYWORDS_TITLE: &str = "Approved Keywords";

/// SwiftUI `UserDefaultsKeys.keywordListsDeliberatelyCleared`: relative paths of lists the user
/// emptied on purpose.
const DELIBERATELY_CLEARED_KEY: &str = "keywordLists.deliberatelyCleared";

/// SwiftUI `UserDefaultsKeys.structuredPersonShownCategoriesAsKeywords`.
const CATEGORIES_AS_KEYWORDS_KEY: &str = "structuredPersonShown.categoriesAsKeywords";

/// "Add category names as keywords": SwiftUI's preference when it has one, else the value from
/// the Rust workspace settings (which keeps working for backups and device sync).
pub(crate) fn categories_as_keywords_setting(workspace_value: bool) -> bool {
    crate::swift_defaults::shared()
        .bool(CATEGORIES_AS_KEYWORDS_KEY)
        .unwrap_or(workspace_value)
}

pub(crate) fn save_categories_as_keywords_setting(value: bool) {
    let _ = crate::swift_defaults::shared().set_bool(CATEGORIES_AS_KEYWORDS_KEY, value);
}

/// The approved keywords mode: SwiftUI's `approvedList.keywords.enabled` / `.mode` when either
/// is set. Otherwise the Rust workspace mode applies, and is written to SwiftUI's keys once
/// (when it isn't Off, which is SwiftUI's default anyway).
pub(crate) fn approved_keywords_mode_setting(
    workspace_mode: ApprovedKeywordsMode,
) -> ApprovedKeywordsMode {
    let defaults = crate::swift_defaults::shared();
    if let Some(mode) = crate::approved_keywords_settings::load_mode(defaults) {
        return mode;
    }
    if workspace_mode != ApprovedKeywordsMode::Off {
        crate::approved_keywords_settings::save_mode(defaults, workspace_mode);
    }
    workspace_mode
}

/// Saves the approved keywords mode to SwiftUI's keys. `false` when the write was refused
/// (SwiftUI or its MCP helper is changing keyword settings right now).
pub(crate) fn save_approved_keywords_mode_setting(mode: ApprovedKeywordsMode) -> bool {
    crate::approved_keywords_settings::save_mode(crate::swift_defaults::shared(), mode)
}

/// Which structured list editor a navigation request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StructuredListKind {
    PersonNames,
    /// The keyword lists; requests target My Keywords (the first list).
    Keywords,
}

/// What the Settings editor should do when it opens (SwiftUI `pendingStructuredPersonShownRequest`
/// / `pendingStructuredKeywordsRequest`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StructuredListRequestKind {
    /// Just show the list.
    Show,
    /// Select and reveal the entry with this name (or synonym).
    ShowEntry(String),
    /// Add the name at the top level unless it is already in the list, then select it.
    Add(String),
}

/// A navigation request into the Settings structured list editors. `id` grows with every
/// request so the editor applies each one once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StructuredListRequest {
    pub id: u64,
    pub list: StructuredListKind,
    pub kind: StructuredListRequestKind,
}

/// Which structured list file a reload or watcher event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StructuredListFile {
    PersonNames,
    MyKeywords,
    Library,
    ApprovedKeywords,
}

impl StructuredListFile {
    pub(crate) const ALL: [Self; 4] = [
        Self::PersonNames,
        Self::MyKeywords,
        Self::Library,
        Self::ApprovedKeywords,
    ];

    pub(crate) fn relative_path(self) -> &'static str {
        match self {
            Self::PersonNames => PERSON_SHOWN_REL_PATH,
            Self::MyKeywords => KEYWORDS_REL_PATH,
            Self::Library => LIBRARY_REL_PATH,
            Self::ApprovedKeywords => APPROVED_KEYWORDS_REL_PATH,
        }
    }
}

/// The Lists folder SwiftUI currently uses.
pub(crate) fn lists_root() -> PathBuf {
    SharedLibrary::Lists.dir()
}

/// SwiftUI refuses saves while iCloud lists are on but the container isn't available
/// (`KeywordListsStore.isSettledRoute`): writing the local fallback would split the list from
/// its iCloud copy.
pub(crate) fn lists_storage_unavailable() -> bool {
    SharedLibrary::Lists.icloud_enabled() && SharedLibrary::Lists.icloud_dir().is_none()
}

fn deliberately_cleared_paths() -> Vec<String> {
    crate::swift_defaults::shared()
        .string_array(DELIBERATELY_CLEARED_KEY)
        .unwrap_or_default()
}

/// SwiftUI `KeywordListsStore.setDeliberatelyCleared`: an in-app write that leaves a list
/// empty marks it as cleared on purpose; content clears the mark.
fn set_deliberately_cleared(relative_path: &str, cleared: bool) {
    let mut paths = deliberately_cleared_paths();
    let present = paths.iter().any(|p| p == relative_path);
    if cleared == present {
        return;
    }
    if cleared {
        paths.push(relative_path.to_string());
    } else {
        paths.retain(|p| p != relative_path);
    }
    paths.sort();
    let value = crate::swift_defaults::DefaultsValue::Array(
        paths
            .into_iter()
            .map(crate::swift_defaults::DefaultsValue::String)
            .collect(),
    );
    let _ = crate::swift_defaults::shared().set(DELIBERATELY_CLEARED_KEY, Some(value));
}

/// A save next to an evicted `.<name>.icloud` placeholder would fork the iCloud copy, so it is
/// refused like a read failure (the watcher may not have seen the eviction yet).
fn refuse_beside_placeholder(path: &Path) -> Result<(), ListSaveError> {
    if icloud_placeholder_path(path).exists() && !path.exists() {
        request_icloud_download(path);
        return Err(ListSaveError::ReadFailed(EVICTED_MESSAGE.to_string()));
    }
    Ok(())
}

fn parse_person_names(bytes: &[u8]) -> Result<StructuredKeywordList, String> {
    let text = decode_managed_text(bytes)?;
    Ok(StructuredKeywordList {
        nodes: parse_swift_structured_text(text),
        ..empty_structured_person_shown()
    })
}

fn parse_keywords_text(bytes: &[u8]) -> Result<Vec<StructuredKeywordNode>, String> {
    decode_managed_text(bytes).map(parse_swift_structured_text)
}

/// `KeywordListsStore` reads approved lists as strict UTF-8 through `ApprovedListParser`.
fn parse_approved_keywords(bytes: &[u8]) -> Result<Vec<String>, String> {
    decode_managed_text(bytes).map(parse_approved_list)
}

/// Load state, baselines and revision of the structured list files.
#[derive(Debug)]
pub(crate) struct StructuredListsState {
    /// The Lists folder the baselines below belong to.
    pub(crate) root: PathBuf,
    pub(crate) person_names: ListFileTracker,
    pub(crate) keywords_text: ListFileTracker,
    pub(crate) library: ListFileTracker,
    pub(crate) approved: ListFileTracker,
    /// `library.json` as last read or written (unknown keys kept for rewrites).
    library_doc: LibraryDocument,
    /// What the one-time legacy Rust JSON migration did at launch.
    pub(crate) migration: LegacyListMigration,
    /// Bumps before every write, so the watcher can drop a read that raced with one.
    write_generation: u64,
    /// The latest navigation request for the Settings editors (see `request_structured_list`).
    pub(crate) pending_request: Option<StructuredListRequest>,
}

impl StructuredListsState {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            person_names: ListFileTracker::default(),
            keywords_text: ListFileTracker::default(),
            library: ListFileTracker::default(),
            approved: ListFileTracker::default(),
            library_doc: LibraryDocument::default(),
            migration: LegacyListMigration::default(),
            write_generation: 0,
            pending_request: None,
        }
    }

    pub(super) fn path(&self, file: StructuredListFile) -> PathBuf {
        self.root.join(file.relative_path())
    }

    fn tracker_mut(&mut self, file: StructuredListFile) -> &mut ListFileTracker {
        match file {
            StructuredListFile::PersonNames => &mut self.person_names,
            StructuredListFile::MyKeywords => &mut self.keywords_text,
            StructuredListFile::Library => &mut self.library,
            StructuredListFile::ApprovedKeywords => &mut self.approved,
        }
    }

    /// Forgets every baseline when the Lists folder moves (iCloud lists turned on or off in
    /// the SwiftUI app); the watcher then reads every list from the new folder.
    fn adopt_root(&mut self, root: PathBuf) {
        self.root = root;
        for file in StructuredListFile::ALL {
            self.tracker_mut(file).reset();
        }
        self.library_doc = LibraryDocument::default();
    }

    /// Migrates the legacy Rust JSON lists (once), then reads the SwiftUI files. Returns the
    /// state, the keyword lists, Person Names and the approved keywords.
    ///
    /// `legacy_approved_keywords` are the approved keywords from the Rust workspace settings;
    /// they seed `approved/keywords.txt` when SwiftUI has no approved list yet and nobody
    /// cleared it on purpose.
    pub(super) fn load(
        legacy_approved_keywords: &[String],
    ) -> (
        Self,
        Vec<StructuredKeywordList>,
        StructuredKeywordList,
        Vec<String>,
    ) {
        let mut state = Self::new(lists_root());
        if !lists_storage_unavailable() {
            state.migration = migrate_legacy_rust_lists(
                &state.root,
                // The legacy Rust config folder (redirected with AAGEDAL_PHOTO_AGENT_DATA_DIR).
                &crate::app_paths::rust_state_dir(),
                &deliberately_cleared_paths(),
            );
        }
        let mut person_names = empty_structured_person_shown();
        let path = state.path(StructuredListFile::PersonNames);
        if let ListReload::Loaded(list) = state
            .person_names
            .apply_read(read_managed_list_file(&path), parse_person_names)
        {
            person_names = list;
        }
        let mut my_keywords = Vec::new();
        let path = state.path(StructuredListFile::MyKeywords);
        if let ListReload::Loaded(nodes) = state
            .keywords_text
            .apply_read(read_managed_list_file(&path), parse_keywords_text)
        {
            my_keywords = nodes;
        }
        let path = state.path(StructuredListFile::Library);
        if let ListReload::Loaded(doc) = state
            .library
            .apply_read(read_managed_list_file(&path), LibraryDocument::decode)
        {
            state.library_doc = doc;
        }
        let approved = state.load_approved_keywords(legacy_approved_keywords);
        for file in StructuredListFile::ALL {
            request_icloud_download(&state.path(file));
        }
        let lists = state.keyword_lists_with(my_keywords);
        (state, lists, person_names, approved)
    }

    fn load_approved_keywords(&mut self, legacy: &[String]) -> Vec<String> {
        let path = self.path(StructuredListFile::ApprovedKeywords);
        match self
            .approved
            .apply_read(read_managed_list_file(&path), parse_approved_keywords)
        {
            ListReload::Loaded(entries) => entries,
            ListReload::Missing
                if !lists_storage_unavailable()
                    && !deliberately_cleared_paths()
                        .iter()
                        .any(|p| p == APPROVED_KEYWORDS_REL_PATH) =>
            {
                let entries = normalized_approved_entries(legacy);
                if entries.is_empty() {
                    return entries;
                }
                let text = encode_approved_list(&entries);
                if let Err(err) = self.approved.save(&path, text.as_bytes()) {
                    // Keep them for this session; the next launch tries again.
                    eprintln!(
                        "Could not move the approved keywords to {}: {}",
                        path.display(),
                        err.message(APPROVED_KEYWORDS_TITLE)
                    );
                }
                entries
            }
            _ => Vec::new(),
        }
    }

    fn keyword_lists_with(
        &self,
        my_keywords: Vec<StructuredKeywordNode>,
    ) -> Vec<StructuredKeywordList> {
        let mut lists = keyword_lists_from_swift("", &self.library_doc);
        if let Some(first) = lists.first_mut() {
            first.nodes = my_keywords;
        }
        lists
    }

    /// Bumps whenever the installed Person Names tree or its load state changes.
    pub(crate) fn person_names_revision(&self) -> u64 {
        self.person_names.revision()
    }
}

impl PhotoApp {
    /// SwiftUI's approved keyword checks right now: the mode, whether the list has entries, and
    /// "Always allow keywords from a structured list".
    pub(crate) fn approved_keyword_policy(&self) -> crate::approved_keywords_settings::ApprovedPolicy {
        crate::approved_keywords_settings::ApprovedPolicy::new(
            self.approved_keywords_mode,
            self.approved_keywords.is_empty(),
            crate::approved_keywords_settings::allow_structured_bypass(
                crate::swift_defaults::shared(),
            ),
        )
    }

    /// Whether the approved list has `keyword` (compared like SwiftUI's normalized keys).
    pub(crate) fn keyword_is_approved(&self, keyword: &str) -> bool {
        let key = crate::structured_import::canonical_keyword_key(keyword);
        self.approved_keywords
            .iter()
            .any(|k| crate::structured_import::canonical_keyword_key(k) == key)
    }

    /// Opens Settings on Person Names or the keyword lists and asks the editor to show or add an
    /// entry. The editor applies the request once (by id), so a repeat request works too.
    pub(crate) fn request_structured_list(
        &mut self,
        list: StructuredListKind,
        kind: StructuredListRequestKind,
        cx: &mut Context<Self>,
    ) {
        let id = self
            .structured_lists
            .pending_request
            .as_ref()
            .map_or(1, |r| r.id + 1);
        self.structured_lists.pending_request = Some(StructuredListRequest { id, list, kind });
        let tab = match list {
            StructuredListKind::PersonNames => SettingsTab::StructuredPersonShown,
            StructuredListKind::Keywords => {
                self.pending_settings_keywords_subtab = Some(KeywordsSettingsSubtab::Structured);
                SettingsTab::Keywords
            }
        };
        self.open_settings_window_inner(tab, None, None, cx);
        cx.notify();
    }

    pub(crate) fn person_names_read_error(&self) -> Option<&str> {
        self.structured_lists.person_names.state.read_error()
    }

    pub(crate) fn approved_keywords_read_error(&self) -> Option<&str> {
        self.structured_lists.approved.state.read_error()
    }

    pub(crate) fn keyword_lists_read_error(&self) -> Option<&str> {
        self.structured_lists
            .keywords_text
            .state
            .read_error()
            .or_else(|| self.structured_lists.library.state.read_error())
    }

    /// The Person Names file, for "Reveal File" and messages.
    pub(crate) fn person_names_path(&self) -> PathBuf {
        self.structured_lists.path(StructuredListFile::PersonNames)
    }

    /// Edits the Person Names tree and saves `personShown.txt`. The in-memory tree only changes
    /// when the save succeeds; nothing is written when the edit changes nothing. On a conflict
    /// the tree is reloaded from disk so the user sees the outside edit.
    pub(crate) fn update_person_names<R>(
        &mut self,
        edit: impl FnOnce(&mut StructuredKeywordList) -> R,
    ) -> Result<R, ListSaveError> {
        let mut next = self.structured_person_shown.clone();
        let out = edit(&mut next);
        let tracker = &self.structured_lists.person_names;
        if next.nodes == self.structured_person_shown.nodes && !tracker.state.is_read_failed() {
            self.structured_person_shown = next;
            return Ok(out);
        }
        if lists_storage_unavailable() {
            return Err(ListSaveError::Unavailable);
        }
        let text = serialize_swift_structured(&next.nodes);
        let path = self.person_names_path();
        if let Err(err) = refuse_beside_placeholder(&path) {
            self.reload_structured_list_file(StructuredListFile::PersonNames);
            return Err(err);
        }
        self.structured_lists.write_generation += 1;
        match self
            .structured_lists
            .person_names
            .save(&path, text.as_bytes())
        {
            Ok(()) => {
                set_deliberately_cleared(PERSON_SHOWN_REL_PATH, text.trim().is_empty());
                self.structured_person_shown = next;
                Ok(out)
            }
            Err(err) => {
                if err == ListSaveError::Conflict {
                    self.reload_structured_list_file(StructuredListFile::PersonNames);
                }
                Err(err)
            }
        }
    }

    /// Clears Person Names the way SwiftUI does: removes `personShown.txt` (through the baseline
    /// check) and remembers that the list was emptied on purpose.
    pub(crate) fn clear_person_names(&mut self) -> Result<(), ListSaveError> {
        if lists_storage_unavailable() {
            return Err(ListSaveError::Unavailable);
        }
        let path = self.person_names_path();
        if let Err(err) = refuse_beside_placeholder(&path) {
            self.reload_structured_list_file(StructuredListFile::PersonNames);
            return Err(err);
        }
        self.structured_lists.write_generation += 1;
        match self.structured_lists.person_names.delete(&path) {
            Ok(()) => {
                set_deliberately_cleared(PERSON_SHOWN_REL_PATH, true);
                self.structured_person_shown = empty_structured_person_shown();
                Ok(())
            }
            Err(err) => {
                if err == ListSaveError::Conflict {
                    self.reload_structured_list_file(StructuredListFile::PersonNames);
                }
                Err(err)
            }
        }
    }

    /// Edits the keyword lists and saves the SwiftUI files that changed (`keywords.txt` for My
    /// Keywords, `library.json` for custom lists and active flags), with the same rules as
    /// `update_person_names`. My Keywords always stays first; other lists get UUID ids.
    pub(crate) fn update_keyword_lists<R>(
        &mut self,
        edit: impl FnOnce(&mut Vec<StructuredKeywordList>) -> R,
    ) -> Result<R, ListSaveError> {
        let mut next = self.structured_keyword_lists.clone();
        let out = edit(&mut next);
        normalize_keyword_lists_for_swift(&mut next);
        let read_failed = self.keyword_lists_read_error().is_some();
        if next == self.structured_keyword_lists && !read_failed {
            return Ok(out);
        }
        if lists_storage_unavailable() {
            return Err(ListSaveError::Unavailable);
        }
        let my_nodes = |lists: &[StructuredKeywordList]| {
            lists
                .iter()
                .find(|l| l.id == MY_KEYWORDS_LIST_ID)
                .map(|l| l.nodes.clone())
                .unwrap_or_default()
        };
        let (text, doc) = keyword_lists_to_swift(&next, &self.structured_lists.library_doc);
        let text_changed =
            my_nodes(&next) != my_nodes(&self.structured_keyword_lists) || read_failed;
        let library_changed = doc != self.structured_lists.library_doc || read_failed;
        let text_path = self.structured_lists.path(StructuredListFile::MyKeywords);
        let library_path = self.structured_lists.path(StructuredListFile::Library);
        self.structured_lists.write_generation += 1;

        // Check both files before writing either, so a refused save writes nothing.
        let beside_placeholder = refuse_beside_placeholder(&text_path)
            .and_then(|()| refuse_beside_placeholder(&library_path));
        if let Err(err) = beside_placeholder {
            self.reload_structured_list_file(StructuredListFile::MyKeywords);
            self.reload_structured_list_file(StructuredListFile::Library);
            return Err(err);
        }
        let checked = (if text_changed {
            self.structured_lists
                .keywords_text
                .check_writable(&text_path)
        } else {
            Ok(())
        })
        .and_then(|()| {
            if library_changed {
                self.structured_lists.library.check_writable(&library_path)
            } else {
                Ok(())
            }
        });
        let saved = checked
            .and_then(|()| {
                if text_changed {
                    self.structured_lists
                        .keywords_text
                        .save(&text_path, text.as_bytes())?;
                    set_deliberately_cleared(KEYWORDS_REL_PATH, text.trim().is_empty());
                }
                Ok(())
            })
            .and_then(|()| {
                if library_changed {
                    self.structured_lists
                        .library
                        .save(&library_path, &doc.encode())?;
                    self.structured_lists.library_doc = doc;
                }
                Ok(())
            });
        match saved {
            Ok(()) => {
                self.structured_keyword_lists = next;
                Ok(out)
            }
            Err(err) => {
                if err == ListSaveError::Conflict {
                    self.reload_structured_list_file(StructuredListFile::MyKeywords);
                    self.reload_structured_list_file(StructuredListFile::Library);
                }
                Err(err)
            }
        }
    }

    /// Edits the approved keywords and saves `approved/keywords.txt` the way SwiftUI's editor
    /// does (trimmed, unique entries, one per line), with the same rules as
    /// `update_person_names`. An empty list is saved as an empty file and marked as cleared on
    /// purpose.
    pub(crate) fn update_approved_keywords<R>(
        &mut self,
        edit: impl FnOnce(&mut Vec<String>) -> R,
    ) -> Result<R, ListSaveError> {
        let mut next = self.approved_keywords.clone();
        let out = edit(&mut next);
        let next = normalized_approved_entries(&next);
        if next == self.approved_keywords && !self.structured_lists.approved.state.is_read_failed()
        {
            return Ok(out);
        }
        if lists_storage_unavailable() {
            return Err(ListSaveError::Unavailable);
        }
        let path = self
            .structured_lists
            .path(StructuredListFile::ApprovedKeywords);
        if let Err(err) = refuse_beside_placeholder(&path) {
            self.reload_structured_list_file(StructuredListFile::ApprovedKeywords);
            return Err(err);
        }
        self.structured_lists.write_generation += 1;
        let text = encode_approved_list(&next);
        match self.structured_lists.approved.save(&path, text.as_bytes()) {
            Ok(()) => {
                set_deliberately_cleared(APPROVED_KEYWORDS_REL_PATH, next.is_empty());
                self.approved_keywords = next;
                Ok(out)
            }
            Err(err) => {
                if err == ListSaveError::Conflict {
                    self.reload_structured_list_file(StructuredListFile::ApprovedKeywords);
                }
                Err(err)
            }
        }
    }

    /// Re-reads Person Names or the keyword list files (the list editors' Reload and Discard).
    pub(crate) fn reload_structured_list(&mut self, list: StructuredListKind) {
        match list {
            StructuredListKind::PersonNames => {
                self.reload_structured_list_file(StructuredListFile::PersonNames);
            }
            StructuredListKind::Keywords => {
                self.reload_structured_list_file(StructuredListFile::MyKeywords);
                self.reload_structured_list_file(StructuredListFile::Library);
            }
        }
    }

    /// Re-reads one list file. Returns `true` when the installed list or its load state changed;
    /// an unchanged file (including the app's own write) is a no-op.
    pub(crate) fn reload_structured_list_file(&mut self, file: StructuredListFile) -> bool {
        let path = self.structured_lists.path(file);
        let read = read_managed_list_file(&path);
        if matches!(read, ListFileRead::Unreadable(_)) {
            request_icloud_download(&path);
        }
        self.install_structured_list_read(file, read)
    }

    pub(super) fn install_structured_list_read(
        &mut self,
        file: StructuredListFile,
        read: ListFileRead,
    ) -> bool {
        match file {
            StructuredListFile::PersonNames => {
                match self
                    .structured_lists
                    .person_names
                    .apply_read(read, parse_person_names)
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
                    // Keep the tree in memory as it is; saving is refused until it reads again.
                    ListReload::ReadFailed(_) => true,
                }
            }
            StructuredListFile::MyKeywords => {
                let nodes = match self
                    .structured_lists
                    .keywords_text
                    .apply_read(read, parse_keywords_text)
                {
                    ListReload::Unchanged => return false,
                    ListReload::Loaded(nodes) => nodes,
                    ListReload::Missing => Vec::new(),
                    ListReload::ReadFailed(_) => return true,
                };
                match self
                    .structured_keyword_lists
                    .iter_mut()
                    .find(|l| l.id == MY_KEYWORDS_LIST_ID)
                {
                    Some(my) => my.nodes = nodes,
                    None => {
                        self.structured_keyword_lists =
                            self.structured_lists.keyword_lists_with(nodes);
                    }
                }
                true
            }
            StructuredListFile::Library => {
                let doc = match self
                    .structured_lists
                    .library
                    .apply_read(read, LibraryDocument::decode)
                {
                    ListReload::Unchanged => return false,
                    ListReload::Loaded(doc) => doc,
                    ListReload::Missing => LibraryDocument::default(),
                    ListReload::ReadFailed(_) => return true,
                };
                self.structured_lists.library_doc = doc;
                let my_nodes = self
                    .structured_keyword_lists
                    .iter()
                    .find(|l| l.id == MY_KEYWORDS_LIST_ID)
                    .map(|l| l.nodes.clone())
                    .unwrap_or_default();
                self.structured_keyword_lists = self.structured_lists.keyword_lists_with(my_nodes);
                true
            }
            StructuredListFile::ApprovedKeywords => {
                match self
                    .structured_lists
                    .approved
                    .apply_read(read, parse_approved_keywords)
                {
                    ListReload::Unchanged => false,
                    ListReload::Loaded(entries) => {
                        self.approved_keywords = entries;
                        true
                    }
                    ListReload::Missing => {
                        self.approved_keywords.clear();
                        true
                    }
                    ListReload::ReadFailed(_) => true,
                }
            }
        }
    }

    /// Polls SwiftUI's list files once a second (SwiftUI `KeywordListsLocalFileWatcher`) and
    /// installs outside edits: the SwiftUI app, another Mac through iCloud Drive, a text editor.
    /// Stat and reads run off the UI thread; unchanged content (including the app's own
    /// writes) is a no-op.
    pub(crate) fn start_structured_list_watcher(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut watcher = ListWatcher::<StructuredListFile>::new();
            loop {
                cx.background_executor().timer(LIST_WATCH_INTERVAL).await;
                let Ok(generation) =
                    this.update(cx, |app, _| app.structured_lists.write_generation)
                else {
                    break;
                };
                let (returned, root, reads) = cx
                    .background_executor()
                    .spawn(async move {
                        let root = lists_root();
                        let files: Vec<_> = StructuredListFile::ALL
                            .iter()
                            .map(|file| (*file, root.join(file.relative_path())))
                            .collect();
                        let reads: Vec<_> = watcher
                            .poll(&files)
                            .into_iter()
                            .map(|file| {
                                let path = root.join(file.relative_path());
                                let read = read_managed_list_file(&path);
                                if matches!(read, ListFileRead::Unreadable(_)) {
                                    request_icloud_download(&path);
                                }
                                (file, read)
                            })
                            .collect();
                        (watcher, root, reads)
                    })
                    .await;
                watcher = returned;
                if reads.is_empty() {
                    continue;
                }
                let Ok(stale) = this.update(cx, |app, cx| {
                    app.apply_list_watch(generation, root, reads, cx)
                }) else {
                    break;
                };
                watcher.forget(&stale);
            }
        })
        .detach();
    }

    /// Installs the watcher's reads. Returns the lists whose read was dropped because the app
    /// wrote in the meantime (the watcher looks at them again on the next poll).
    fn apply_list_watch(
        &mut self,
        generation: u64,
        root: PathBuf,
        reads: Vec<(StructuredListFile, ListFileRead)>,
        cx: &mut Context<Self>,
    ) -> Vec<StructuredListFile> {
        if generation != self.structured_lists.write_generation {
            return reads.into_iter().map(|(file, _)| file).collect();
        }
        let mut changed = false;
        if root != self.structured_lists.root {
            self.structured_lists.adopt_root(root);
            changed = true;
        }
        for (file, read) in reads {
            changed |= self.install_structured_list_read(file, read);
        }
        if changed {
            cx.notify();
        }
        Vec::new()
    }
}
