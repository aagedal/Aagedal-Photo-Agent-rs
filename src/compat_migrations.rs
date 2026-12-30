//! One-shot imports of Rust-only legacy files into the SwiftUI-shared stores.
//!
//! Each import runs once. Completion is recorded in `compat_migrations.json` in
//! [`crate::app_paths::rust_state_dir`], so a second launch (or a launch after the user deleted
//! an imported item in SwiftUI) never re-imports. The legacy source file is kept next to its
//! original location as `<name>.pre-swift-compat`, so nothing is lost.
//!
//! See docs/parity/gap-data-compat.md §4.2 ("Migration marker").

#![allow(dead_code)] // Foundation API; consumers land incrementally.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Marker file name inside [`crate::app_paths::rust_state_dir`].
pub const MARKER_FILE: &str = "compat_migrations.json";
/// Suffix appended to a legacy file once it has been imported.
pub const BACKUP_SUFFIX: &str = ".pre-swift-compat";

/// One completed migration.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MigrationRecord {
    /// ISO-8601 completion time.
    pub completed_at: String,
    /// Number of items imported (informational).
    pub imported: usize,
    /// Free-form note, e.g. the backup path.
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct MarkerFile {
    migrations: BTreeMap<String, MigrationRecord>,
}

static LOCK: Mutex<()> = Mutex::new(());

fn marker_path_in(dir: &Path) -> PathBuf {
    dir.join(MARKER_FILE)
}

/// The marker file in the current Rust state directory.
pub fn marker_path() -> PathBuf {
    marker_path_in(&crate::app_paths::rust_state_dir())
}

fn load(path: &Path) -> MarkerFile {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// True when migration `id` already ran (marker in `dir`).
pub fn is_done_in(dir: &Path, id: &str) -> bool {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load(&marker_path_in(dir)).migrations.contains_key(id)
}

/// Records migration `id` as done (marker in `dir`).
pub fn mark_done_in(dir: &Path, id: &str, imported: usize, note: &str) -> std::io::Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = marker_path_in(dir);
    let mut file = load(&path);
    file.migrations.insert(
        id.to_string(),
        MigrationRecord {
            completed_at: crate::swift_codable::iso8601_now(),
            imported,
            note: note.to_string(),
        },
    );
    let json = serde_json::to_vec_pretty(&file).map_err(std::io::Error::other)?;
    crate::swift_codable::write_atomic(&path, &json)
}

/// Runs `import` once for `id` (marker in the Rust state dir). `import` returns the number of
/// items imported, or an error, in which case the migration is retried on the next launch.
pub fn run_once(id: &str, import: impl FnOnce() -> anyhow::Result<usize>) -> Option<usize> {
    run_once_in(&crate::app_paths::rust_state_dir(), id, import)
}

/// [`run_once`] with an explicit marker directory (tests).
pub fn run_once_in(
    dir: &Path,
    id: &str,
    import: impl FnOnce() -> anyhow::Result<usize>,
) -> Option<usize> {
    if is_done_in(dir, id) {
        return None;
    }
    match import() {
        Ok(count) => {
            if let Err(err) = mark_done_in(dir, id, count, "") {
                eprintln!("[compat] could not record migration {id}: {err}");
            }
            Some(count)
        }
        Err(err) => {
            eprintln!("[compat] migration {id} failed (will retry next launch): {err:#}");
            None
        }
    }
}

/// Renames an imported legacy file to `<name>.pre-swift-compat` (keeping any older backup by
/// adding a numeric suffix). Returns the backup path. Missing files are not an error.
pub fn retire_legacy_file(path: &Path) -> std::io::Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut backup = parent.join(format!("{name}{BACKUP_SUFFIX}"));
    let mut n = 2;
    while backup.exists() {
        backup = parent.join(format!("{name}{BACKUP_SUFFIX}-{n}"));
        n += 1;
    }
    std::fs::rename(path, &backup)?;
    Ok(Some(backup))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_run_once_and_retire_files() {
        let dir = std::env::temp_dir().join(format!("apa-compat-mig-{}", crate::swift_codable::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut runs = 0;
        assert_eq!(run_once_in(&dir, "x", || { runs += 1; Ok(3) }), Some(3));
        assert_eq!(run_once_in(&dir, "x", || { runs += 1; Ok(3) }), None);
        assert_eq!(runs, 1);
        // A failing import is retried later.
        assert_eq!(run_once_in(&dir, "y", || anyhow::bail!("nope")), None);
        assert!(!is_done_in(&dir, "y"));

        let legacy = dir.join("templates.json");
        std::fs::write(&legacy, b"[]").unwrap();
        let backup = retire_legacy_file(&legacy).unwrap().unwrap();
        assert!(!legacy.exists());
        assert!(backup.ends_with("templates.json.pre-swift-compat"));
        std::fs::write(&legacy, b"[]").unwrap();
        let second = retire_legacy_file(&legacy).unwrap().unwrap();
        assert!(second.to_string_lossy().ends_with(".pre-swift-compat-2"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
