//! Polling watcher for SwiftUI's managed list files (SwiftUI `KeywordListsLocalFileWatcher` +
//! `KeywordListsStore.keysForLocalFileChanges`).
//!
//! SwiftUI listens to FSEvents (local folder) or an `NSMetadataQuery` (iCloud). The Rust port
//! polls instead, without new dependencies: once a second it stats the few list files it
//! manages (and their evicted-iCloud placeholders) and reports the lists whose stamp changed.
//! Only the exact list paths are looked at, so editor temp files, `.DS_Store` and other files in
//! the folder never trigger a reload. Whether a change is real is decided later by the
//! `list_store::ListFileTracker` content fingerprint: the app's own writes and rewrites with the
//! same bytes reload nothing.

use crate::swift_lists::icloud_placeholder_path;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How often the app polls the list files.
pub const LIST_WATCH_INTERVAL: Duration = Duration::from_secs(1);

/// What `stat` says about a list file and its iCloud placeholder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    file: Option<FileMeta>,
    placeholder: Option<FileMeta>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileMeta {
    len: u64,
    modified: Option<SystemTime>,
    /// Inode on Unix: an atomic replace changes it even when size and mtime look the same.
    inode: u64,
}

fn file_meta(path: &Path) -> Option<FileMeta> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some(FileMeta {
        len: meta.len(),
        modified: meta.modified().ok(),
        inode,
    })
}

impl FileStamp {
    pub fn of(path: &Path) -> Self {
        Self {
            file: file_meta(path),
            placeholder: file_meta(&icloud_placeholder_path(path)),
        }
    }
}

/// Remembers the last stamp of each watched list file.
#[derive(Debug)]
pub struct ListWatcher<K> {
    entries: Vec<(K, PathBuf, FileStamp)>,
    primed: bool,
}

impl<K> Default for ListWatcher<K> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            primed: false,
        }
    }
}

impl<K: Copy + PartialEq> ListWatcher<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stats `files` and returns the keys to reload: every key on the first poll (the files may
    /// have changed since the app read them), every key whose path changed (the Lists folder
    /// moved between local and iCloud), and every key whose file or placeholder changed.
    pub fn poll(&mut self, files: &[(K, PathBuf)]) -> Vec<K> {
        let mut changed = Vec::new();
        let mut next = Vec::with_capacity(files.len());
        for (key, path) in files {
            let stamp = FileStamp::of(path);
            let previous = self
                .entries
                .iter()
                .find(|(k, p, _)| k == key && p == path)
                .map(|(_, _, s)| s);
            if !self.primed || previous != Some(&stamp) {
                changed.push(*key);
            }
            next.push((*key, path.clone(), stamp));
        }
        self.entries = next;
        self.primed = true;
        changed
    }

    /// Makes the next poll report `keys` again, e.g. when a read raced with the app's own write
    /// and was dropped.
    pub fn forget(&mut self, keys: &[K]) {
        self.entries.retain(|(k, _, _)| !keys.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Key {
        PersonNames,
        Keywords,
        Library,
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "apa-list-watcher-{tag}-{}-{}",
            std::process::id(),
            crate::swift_lists::new_uuid_string()
        ));
        std::fs::create_dir_all(dir.join("structured")).unwrap();
        dir
    }

    fn files(root: &Path) -> Vec<(Key, PathBuf)> {
        vec![
            (Key::PersonNames, root.join("structured/personShown.txt")),
            (Key::Keywords, root.join("structured/keywords.txt")),
            (Key::Library, root.join("structured/library.json")),
        ]
    }

    /// Writes with a fresh inode, like an atomic save, so the stamp changes even within one
    /// mtime tick.
    fn replace(path: &Path, text: &str) {
        let tmp = path.with_extension("tmp-write");
        std::fs::write(&tmp, text).unwrap();
        std::fs::rename(&tmp, path).unwrap();
    }

    #[test]
    fn first_poll_reports_every_list_then_settles() {
        let root = temp_root("first");
        let mut watcher = ListWatcher::new();
        assert_eq!(
            watcher.poll(&files(&root)),
            vec![Key::PersonNames, Key::Keywords, Key::Library]
        );
        assert!(watcher.poll(&files(&root)).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_outside_edit_to_person_names_maps_to_that_list_only() {
        let root = temp_root("person");
        let mut watcher = ListWatcher::new();
        watcher.poll(&files(&root));
        replace(
            &root.join("structured/personShown.txt"),
            "[People]\n\tAda\n",
        );
        assert_eq!(watcher.poll(&files(&root)), vec![Key::PersonNames]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn editor_temp_files_and_unrelated_files_are_ignored() {
        let root = temp_root("unrelated");
        let mut watcher = ListWatcher::new();
        watcher.poll(&files(&root));
        std::fs::write(root.join("structured/personShown.txt.sb-1a2b3c"), "x").unwrap();
        std::fs::write(root.join("structured/.DS_Store"), "x").unwrap();
        std::fs::write(root.join("quick-notes.txt"), "x").unwrap();
        let elsewhere = temp_root("elsewhere");
        std::fs::write(elsewhere.join("structured/personShown.txt"), "x").unwrap();
        assert!(watcher.poll(&files(&root)).is_empty());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn several_lists_change_in_one_poll() {
        let root = temp_root("batch");
        let mut watcher = ListWatcher::new();
        watcher.poll(&files(&root));
        replace(&root.join("structured/keywords.txt"), "Sport\n");
        replace(&root.join("structured/personShown.txt"), "Ada\n");
        assert_eq!(
            watcher.poll(&files(&root)),
            vec![Key::PersonNames, Key::Keywords]
        );
        std::fs::remove_file(root.join("structured/keywords.txt")).unwrap();
        assert_eq!(watcher.poll(&files(&root)), vec![Key::Keywords]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_evicted_placeholder_appearing_is_a_change() {
        let root = temp_root("evicted");
        let path = root.join("structured/personShown.txt");
        replace(&path, "Ada\n");
        let mut watcher = ListWatcher::new();
        watcher.poll(&files(&root));
        std::fs::remove_file(&path).unwrap();
        std::fs::write(icloud_placeholder_path(&path), "plist").unwrap();
        assert_eq!(watcher.poll(&files(&root)), vec![Key::PersonNames]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn moving_the_lists_folder_reloads_every_list() {
        let local = temp_root("local");
        let cloud = temp_root("cloud");
        let mut watcher = ListWatcher::new();
        watcher.poll(&files(&local));
        assert_eq!(
            watcher.poll(&files(&cloud)),
            vec![Key::PersonNames, Key::Keywords, Key::Library]
        );
        let _ = std::fs::remove_dir_all(&local);
        let _ = std::fs::remove_dir_all(&cloud);
    }

    #[cfg(unix)]
    #[test]
    fn a_root_reached_through_a_symlink_still_sees_edits() {
        let real = temp_root("real");
        let link = std::env::temp_dir().join(format!(
            "apa-list-watcher-link-{}-{}",
            std::process::id(),
            crate::swift_lists::new_uuid_string()
        ));
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut watcher = ListWatcher::new();
        watcher.poll(&files(&link));
        replace(&real.join("structured/personShown.txt"), "Ada\n");
        assert_eq!(watcher.poll(&files(&link)), vec![Key::PersonNames]);
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&real);
    }

    #[test]
    fn forgotten_lists_are_reported_again() {
        let root = temp_root("forget");
        let mut watcher = ListWatcher::new();
        watcher.poll(&files(&root));
        watcher.forget(&[Key::Library]);
        assert_eq!(watcher.poll(&files(&root)), vec![Key::Library]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
