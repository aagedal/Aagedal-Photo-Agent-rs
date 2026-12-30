//! App-wide state for the structured lists, stored in SwiftUI's managed Lists folder
//! (`app_paths::SharedLibrary::Lists.dir()`, local or iCloud as SwiftUI decides):
//! - Person Names: `structured/personShown.txt`
//! - My Keywords: `structured/keywords.txt`; custom lists and active flags: `structured/library.json`
//!
//! Every write goes through `update_person_names` / `update_keyword_lists` /
//! `clear_person_names`, which refuse to save while a file couldn't be read (including an
//! evicted iCloud placeholder) or while iCloud lists are on but iCloud Drive is unavailable,
//! check the file against the bytes last read or written (an outside edit is reloaded instead
//! of overwritten), write atomically and report errors. See `crate::list_store`.

use super::*;
use crate::app_paths::SharedLibrary;
use crate::list_store::{ListFileRead, ListFileTracker, ListReload, ListSaveError};
use crate::structured_import::{StructuredKeywordNode, empty_structured_person_shown};
use crate::swift_lists::{
    KEYWORDS_REL_PATH, LIBRARY_REL_PATH, LegacyListMigration, LibraryDocument,
    MY_KEYWORDS_LIST_ID, PERSON_SHOWN_REL_PATH, decode_managed_text, keyword_lists_from_swift,
    keyword_lists_to_swift, migrate_legacy_rust_lists, normalize_keyword_lists_for_swift,
    parse_swift_structured_text, read_managed_list_file, request_icloud_download,
    serialize_swift_structured,
};

/// Banner titles used in save error messages.
pub(crate) const PERSON_NAMES_TITLE: &str = "Person Names";
pub(crate) const KEYWORD_LISTS_TITLE: &str = "Structured Keywords";

/// SwiftUI `UserDefaultsKeys.keywordListsDeliberatelyCleared`: relative paths of lists the user
/// emptied on purpose.
const DELIBERATELY_CLEARED_KEY: &str = "keywordLists.deliberatelyCleared";

/// Which structured list file a reload or watcher event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StructuredListFile {
    PersonNames,
    MyKeywords,
    Library,
}

impl StructuredListFile {
    pub(crate) const ALL: [Self; 3] = [Self::PersonNames, Self::MyKeywords, Self::Library];

    pub(crate) fn relative_path(self) -> &'static str {
        match self {
            Self::PersonNames => PERSON_SHOWN_REL_PATH,
            Self::MyKeywords => KEYWORDS_REL_PATH,
            Self::Library => LIBRARY_REL_PATH,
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

/// Load state, baselines and revision of the structured list files.
#[derive(Debug)]
pub(crate) struct StructuredListsState {
    /// The Lists folder the baselines below belong to.
    pub(crate) root: PathBuf,
    pub(crate) person_names: ListFileTracker,
    pub(crate) keywords_text: ListFileTracker,
    pub(crate) library: ListFileTracker,
    /// `library.json` as last read or written (unknown keys kept for rewrites).
    library_doc: LibraryDocument,
    /// What the one-time legacy Rust JSON migration did at launch.
    pub(crate) migration: LegacyListMigration,
}

impl StructuredListsState {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            person_names: ListFileTracker::default(),
            keywords_text: ListFileTracker::default(),
            library: ListFileTracker::default(),
            library_doc: LibraryDocument::default(),
            migration: LegacyListMigration::default(),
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
        }
    }

    /// Migrates the legacy Rust JSON lists (once), then reads the SwiftUI files.
    pub(super) fn load() -> (Self, Vec<StructuredKeywordList>, StructuredKeywordList) {
        let mut state = Self::new(lists_root());
        if !lists_storage_unavailable() {
            state.migration = migrate_legacy_rust_lists(
                &state.root,
                &crate::templates::app_config_dir(),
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
        for file in StructuredListFile::ALL {
            request_icloud_download(&state.path(file));
        }
        let lists = state.keyword_lists_with(my_keywords);
        (state, lists, person_names)
    }

    fn keyword_lists_with(&self, my_keywords: Vec<StructuredKeywordNode>) -> Vec<StructuredKeywordList> {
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
    pub(crate) fn person_names_read_error(&self) -> Option<&str> {
        self.structured_lists.person_names.state.read_error()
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

    pub(crate) fn keyword_lists_path(&self) -> PathBuf {
        self.structured_lists.path(StructuredListFile::MyKeywords)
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
        match self.structured_lists.person_names.save(&path, text.as_bytes()) {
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
        let text_changed = my_nodes(&next) != my_nodes(&self.structured_keyword_lists) || read_failed;
        let library_changed = doc != self.structured_lists.library_doc || read_failed;
        let text_path = self.structured_lists.path(StructuredListFile::MyKeywords);
        let library_path = self.structured_lists.path(StructuredListFile::Library);

        // Check both files before writing either, so a refused save writes nothing.
        let checked = (if text_changed {
            self.structured_lists.keywords_text.check_writable(&text_path)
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
                    self.structured_lists.keywords_text.save(&text_path, text.as_bytes())?;
                    set_deliberately_cleared(KEYWORDS_REL_PATH, text.trim().is_empty());
                }
                Ok(())
            })
            .and_then(|()| {
                if library_changed {
                    self.structured_lists.library.save(&library_path, &doc.encode())?;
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
                match self.structured_lists.person_names.apply_read(read, parse_person_names) {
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
                let nodes = match self.structured_lists.keywords_text.apply_read(read, parse_keywords_text) {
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
                        self.structured_keyword_lists = self.structured_lists.keyword_lists_with(nodes);
                    }
                }
                true
            }
            StructuredListFile::Library => {
                let doc = match self.structured_lists.library.apply_read(read, LibraryDocument::decode) {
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
        }
    }

    /// Follows SwiftUI when the Lists folder moves (iCloud lists turned on or off): forgets the
    /// old baselines and reads every list from the new folder. Returns `true` when it moved.
    pub(crate) fn refresh_structured_lists_root(&mut self) -> bool {
        let root = lists_root();
        if root == self.structured_lists.root {
            return false;
        }
        self.structured_lists.root = root;
        for file in StructuredListFile::ALL {
            self.structured_lists.tracker_mut(file).reset();
        }
        self.structured_lists.library_doc = LibraryDocument::default();
        self.reload_structured_list_files();
        true
    }

    /// Re-reads every list file (Reload button, watcher full rescan).
    pub(crate) fn reload_structured_list_files(&mut self) -> bool {
        let mut changed = false;
        for file in StructuredListFile::ALL {
            changed |= self.reload_structured_list_file(file);
        }
        changed
    }
}
