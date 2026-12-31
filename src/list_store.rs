//! Safe on-disk list files (Person Names, My Keywords).
//!
//! - A file that exists but can't be read or parsed is a **read failure**, kept apart from a
//!   missing file. While a list is in that state, saving is refused, so an unreadable file is
//!   never replaced by an empty or seed list (the Rust side of SwiftUI b706a388).
//! - Writes are atomic (`metadata::jpeg::atomic_write`) and report their errors.
//! - Every write first compares the file with the bytes last read or written (the baseline,
//!   SwiftUI's `saveTree(expectedText:)`), so an outside edit is never silently overwritten.
//! - A reload that finds what is already installed is a no-op (SwiftUI 380c7113), so the
//!   app's own writes and unchanged rewrites never bump the revision.

use std::fmt;
use std::path::Path;

/// Content identity of a list file's bytes: length plus 64-bit FNV-1a.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentFingerprint {
    len: u64,
    hash: u64,
}

impl ContentFingerprint {
    pub fn of(bytes: &[u8]) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self {
            len: bytes.len() as u64,
            hash,
        }
    }
}

/// What the last read of a list file found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ListLoadState {
    /// No file yet: the list is empty (or seeded) and safe to save.
    #[default]
    Missing,
    /// The file was read and parsed.
    Loaded,
    /// The file exists but couldn't be read or parsed. Saves are refused until it reads again.
    ReadFailed(String),
}

impl ListLoadState {
    pub fn is_read_failed(&self) -> bool {
        matches!(self, Self::ReadFailed(_))
    }

    pub fn read_error(&self) -> Option<&str> {
        match self {
            Self::ReadFailed(msg) => Some(msg),
            _ => None,
        }
    }
}

/// Raw result of reading a list file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListFileRead {
    Missing,
    Bytes(Vec<u8>),
    Unreadable(String),
}

pub fn read_list_file(path: &Path) -> ListFileRead {
    match std::fs::read(path) {
        Ok(bytes) => ListFileRead::Bytes(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ListFileRead::Missing,
        Err(e) => ListFileRead::Unreadable(e.to_string()),
    }
}

/// Why a list wasn't saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListSaveError {
    /// The list couldn't be read, so saving would overwrite whatever is in the file.
    ReadFailed(String),
    /// The file changed on disk since it was last read or written.
    Conflict,
    /// Serializing or writing failed.
    Write(String),
    /// The list's storage can't be written right now (SwiftUI `ICloudStorageUnavailableError`).
    Unavailable,
}

impl ListSaveError {
    /// One-line message for a banner, e.g. `message("Person Names")`.
    pub fn message(&self, list_title: &str) -> String {
        match self {
            Self::ReadFailed(_) => tr!(
                "%@ couldn't be read, so nothing was saved. Check the list file and press Reload.",
                list_title
            ),
            Self::Conflict => tr!(
                "%@ changed elsewhere, so this change wasn't saved. The list now shows the current version; try again.",
                list_title
            ),
            Self::Write(err) => tr!("%1$@ wasn't saved: %2$@", list_title, err),
            Self::Unavailable => {
                tr!("iCloud Drive is unavailable — changes can't be saved until it's back.").to_string()
            }
        }
    }
}

impl fmt::Display for ListSaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadFailed(msg) => write!(f, "the list couldn't be read ({msg})"),
            Self::Conflict => write!(f, "the list changed on disk since it was read"),
            Self::Write(err) => write!(f, "{err}"),
            Self::Unavailable => write!(f, "the list's storage is unavailable"),
        }
    }
}

impl std::error::Error for ListSaveError {}

/// Writes `bytes` atomically unless the file on disk no longer matches `expected`, the
/// fingerprint of the bytes last read or written (`None` = the file was missing).
/// How long a list write waits for another process (the SwiftUI app, its MCP helper) to finish
/// writing the same list.
const RESERVATION_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// SwiftUI's `managed-keyword-list:<path>` reservation (`MCPKeywordListReservation`), held around
/// the baseline check and the write so no other process writes the list in between.
fn reserve_list(path: &Path) -> Result<crate::reservation_lock::ReservationLease, ListSaveError> {
    crate::reservation_lock::acquire_managed_list_waiting(path, RESERVATION_WAIT)
        .map_err(|e| ListSaveError::Write(e.to_string()))
}

pub fn write_list_file_checked(
    path: &Path,
    bytes: &[u8],
    expected: Option<ContentFingerprint>,
) -> Result<ContentFingerprint, ListSaveError> {
    let _reservation = reserve_list(path)?;
    let current = match read_list_file(path) {
        ListFileRead::Missing => None,
        ListFileRead::Bytes(existing) => Some(ContentFingerprint::of(&existing)),
        ListFileRead::Unreadable(msg) => {
            return Err(ListSaveError::Write(format!(
                "couldn't check the file before saving ({msg})"
            )));
        }
    };
    if current != expected {
        return Err(ListSaveError::Conflict);
    }
    let fresh = ContentFingerprint::of(bytes);
    if current == Some(fresh) {
        // Same bytes: nothing to write (and no mtime churn for watchers or sync).
        return Ok(fresh);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| ListSaveError::Write(e.to_string()))?;
    }
    crate::metadata::jpeg::atomic_write(path, bytes)
        .map_err(|e| ListSaveError::Write(format!("{e:#}")))?;
    Ok(fresh)
}

/// What a reload should do to the in-memory list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListReload<T> {
    /// Same bytes, same missing state or same error as before: nothing to do.
    Unchanged,
    /// New contents to install.
    Loaded(T),
    /// The file is gone: install the empty (or seed) list.
    Missing,
    /// The file can't be read: keep the list in memory as it is, saves are refused.
    ReadFailed(String),
}

/// Bookkeeping for one list file: load state, the fingerprint of the bytes last read or
/// written, and a revision that changes whenever the installed list or its state does.
#[derive(Debug, Clone, Default)]
pub struct ListFileTracker {
    pub state: ListLoadState,
    fingerprint: Option<ContentFingerprint>,
    revision: u64,
    /// False until the file was first read, saved or deleted (and again after `reset`), so the
    /// first read of a missing file reports `Missing` and the caller installs an empty list.
    settled: bool,
}

impl ListFileTracker {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Applies a fresh read of the file. `parse` turns bytes into the list or an error message.
    pub fn apply_read<T>(
        &mut self,
        read: ListFileRead,
        parse: impl FnOnce(&[u8]) -> Result<T, String>,
    ) -> ListReload<T> {
        let settled = std::mem::replace(&mut self.settled, true);
        match read {
            ListFileRead::Missing => {
                if settled && self.state == ListLoadState::Missing && self.fingerprint.is_none() {
                    return ListReload::Unchanged;
                }
                self.state = ListLoadState::Missing;
                self.fingerprint = None;
                self.bump();
                ListReload::Missing
            }
            ListFileRead::Bytes(bytes) => {
                let fp = ContentFingerprint::of(&bytes);
                if self.fingerprint == Some(fp) && self.state != ListLoadState::Missing {
                    // Loaded: the app's own write or an unchanged rewrite. ReadFailed: the
                    // same bad bytes as before.
                    return ListReload::Unchanged;
                }
                self.fingerprint = Some(fp);
                self.bump();
                match parse(&bytes) {
                    Ok(value) => {
                        self.state = ListLoadState::Loaded;
                        ListReload::Loaded(value)
                    }
                    Err(msg) => {
                        self.state = ListLoadState::ReadFailed(msg.clone());
                        ListReload::ReadFailed(msg)
                    }
                }
            }
            ListFileRead::Unreadable(msg) => {
                if self.fingerprint.is_none() && self.state.read_error() == Some(msg.as_str()) {
                    return ListReload::Unchanged;
                }
                self.state = ListLoadState::ReadFailed(msg.clone());
                self.fingerprint = None;
                self.bump();
                ListReload::ReadFailed(msg)
            }
        }
    }

    /// Forgets the baseline, e.g. after the storage root moved. The next read installs anew.
    pub fn reset(&mut self) {
        self.state = ListLoadState::Missing;
        self.fingerprint = None;
        self.settled = false;
        self.bump();
    }

    /// Fails like `save` would (read failure or an outside edit) without writing anything.
    pub fn check_writable(&self, path: &Path) -> Result<(), ListSaveError> {
        if let ListLoadState::ReadFailed(msg) = &self.state {
            return Err(ListSaveError::ReadFailed(msg.clone()));
        }
        let current = match read_list_file(path) {
            ListFileRead::Missing => None,
            ListFileRead::Bytes(existing) => Some(ContentFingerprint::of(&existing)),
            ListFileRead::Unreadable(msg) => {
                return Err(ListSaveError::Write(format!(
                    "couldn't check the file before saving ({msg})"
                )));
            }
        };
        if current != self.fingerprint {
            return Err(ListSaveError::Conflict);
        }
        Ok(())
    }

    /// Deletes the file through the baseline check (SwiftUI clears a structured list by removing
    /// its file). Refused while the list couldn't be read.
    pub fn delete(&mut self, path: &Path) -> Result<(), ListSaveError> {
        let _reservation = reserve_list(path)?;
        self.check_writable(path)?;
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(ListSaveError::Write(e.to_string())),
        }
        if self.state != ListLoadState::Missing || self.fingerprint.is_some() {
            self.state = ListLoadState::Missing;
            self.fingerprint = None;
            self.bump();
        }
        self.settled = true;
        Ok(())
    }

    /// Saves `bytes` through the baseline check. Refused while the list couldn't be read.
    pub fn save(&mut self, path: &Path, bytes: &[u8]) -> Result<(), ListSaveError> {
        if let ListLoadState::ReadFailed(msg) = &self.state {
            return Err(ListSaveError::ReadFailed(msg.clone()));
        }
        let fp = write_list_file_checked(path, bytes, self.fingerprint)?;
        let changed = self.fingerprint != Some(fp) || self.state != ListLoadState::Loaded;
        self.fingerprint = Some(fp);
        self.state = ListLoadState::Loaded;
        self.settled = true;
        if changed {
            self.bump();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "apa-list-store-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn parse_lines(bytes: &[u8]) -> Result<Vec<String>, String> {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        if text.starts_with('!') {
            return Err("invalid list".to_string());
        }
        Ok(text.lines().map(str::to_string).collect())
    }

    #[test]
    fn missing_file_is_not_a_read_failure_and_reload_is_a_no_op() {
        let dir = temp_dir("missing");
        let path = dir.join("list.json");
        let mut tracker = ListFileTracker::default();
        // The first read reports the missing file, so callers install (or seed) an empty list.
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Missing
        );
        assert_eq!(tracker.state, ListLoadState::Missing);
        let rev = tracker.revision();
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Unchanged
        );
        assert_eq!(tracker.revision(), rev);
        // After a root move the next read installs anew, even when the file is missing there.
        tracker.reset();
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Missing
        );
        // A missing list may be saved (first save creates the file).
        tracker.save(&path, b"Ada\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"Ada\n");
        assert_eq!(tracker.state, ListLoadState::Loaded);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unreadable_list_refuses_saves_and_keeps_the_file() {
        let dir = temp_dir("invalid");
        let path = dir.join("list.json");
        std::fs::write(&path, b"!broken").unwrap();
        let mut tracker = ListFileTracker::default();
        let reload = tracker.apply_read(read_list_file(&path), parse_lines);
        assert_eq!(reload, ListReload::ReadFailed("invalid list".to_string()));
        assert!(tracker.state.is_read_failed());
        assert_eq!(
            tracker.save(&path, b"Seed\n"),
            Err(ListSaveError::ReadFailed("invalid list".to_string()))
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"!broken");

        // The same bad bytes again: no-op, same error, same revision.
        let rev = tracker.revision();
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Unchanged
        );
        assert_eq!(tracker.revision(), rev);

        // Fixed outside the app: loads again and saving works.
        std::fs::write(&path, b"Ada\n").unwrap();
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Loaded(vec!["Ada".to_string()])
        );
        tracker.save(&path, b"Ada\nGrace\n").unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn own_writes_and_unchanged_rewrites_do_not_reload() {
        let dir = temp_dir("own");
        let path = dir.join("list.json");
        std::fs::write(&path, b"Ada\n").unwrap();
        let mut tracker = ListFileTracker::default();
        assert!(matches!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Loaded(_)
        ));
        tracker.save(&path, b"Ada\nGrace\n").unwrap();
        let rev = tracker.revision();
        // The app's own write.
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Unchanged
        );
        // Same bytes written again by someone else (new mtime, same content).
        std::fs::write(&path, b"Ada\nGrace\n").unwrap();
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Unchanged
        );
        assert_eq!(tracker.revision(), rev);
        // Saving identical content doesn't bump either.
        tracker.save(&path, b"Ada\nGrace\n").unwrap();
        assert_eq!(tracker.revision(), rev);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn outside_edit_is_a_conflict_not_an_overwrite() {
        let dir = temp_dir("conflict");
        let path = dir.join("list.json");
        std::fs::write(&path, b"Ada\n").unwrap();
        let mut tracker = ListFileTracker::default();
        let _ = tracker.apply_read(read_list_file(&path), parse_lines);
        std::fs::write(&path, b"Ada\nOutside\n").unwrap();
        assert_eq!(
            tracker.save(&path, b"Ada\nMine\n"),
            Err(ListSaveError::Conflict)
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"Ada\nOutside\n");
        // After a reload the save goes through.
        assert!(matches!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Loaded(_)
        ));
        tracker.save(&path, b"Ada\nOutside\nMine\n").unwrap();

        // A file created while the app thought it was missing is a conflict too.
        let other = dir.join("other.json");
        let mut fresh = ListFileTracker::default();
        let _ = fresh.apply_read(read_list_file(&other), parse_lines);
        std::fs::write(&other, b"Created elsewhere\n").unwrap();
        assert_eq!(fresh.save(&other, b"Mine\n"), Err(ListSaveError::Conflict));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deleted_file_reloads_as_missing_once() {
        let dir = temp_dir("deleted");
        let path = dir.join("list.json");
        std::fs::write(&path, b"Ada\n").unwrap();
        let mut tracker = ListFileTracker::default();
        let _ = tracker.apply_read(read_list_file(&path), parse_lines);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Missing
        );
        let rev = tracker.revision();
        assert_eq!(
            tracker.apply_read(read_list_file(&path), parse_lines),
            ListReload::Unchanged
        );
        assert_eq!(tracker.revision(), rev);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn delete_goes_through_the_baseline_check() {
        let dir = temp_dir("delete");
        let path = dir.join("list.txt");
        std::fs::write(&path, b"Ada\n").unwrap();
        let mut tracker = ListFileTracker::default();
        let _ = tracker.apply_read(read_list_file(&path), parse_lines);
        std::fs::write(&path, b"Outside\n").unwrap();
        assert_eq!(tracker.delete(&path), Err(ListSaveError::Conflict));
        assert!(path.exists());
        let _ = tracker.apply_read(read_list_file(&path), parse_lines);
        tracker.delete(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(tracker.state, ListLoadState::Missing);
        // Deleting again, or deleting a missing file, is fine.
        tracker.delete(&path).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fingerprint_tells_contents_apart() {
        assert_eq!(
            ContentFingerprint::of(b"abc"),
            ContentFingerprint::of(b"abc")
        );
        assert_ne!(
            ContentFingerprint::of(b"abc"),
            ContentFingerprint::of(b"abd")
        );
        assert_ne!(ContentFingerprint::of(b""), ContentFingerprint::of(b"\0"));
    }
}
