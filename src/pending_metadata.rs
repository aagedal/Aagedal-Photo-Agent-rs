//! Pending descriptive metadata in `.photo_metadata/<file>.meta.json`.
//!
//! SwiftUI keeps edits that are not yet in the image file in the photo's metadata sidecar with
//! `pendingChanges: true`: everything saved under "Save History Only", and drafts whose file
//! write failed. It shows them as the photo's metadata, with Write enabled, until Write / Write
//! All Pending (⇧⌘W) puts them in the file and clears the flag. This module gives Rust the same
//! model:
//!
//! - [`overlay_pending`]: reads apply a pending record over what the file holds.
//! - [`store_pending`]: a save under `historyOnly` records the edit as pending, with history.
//! - [`acknowledge_written`]: after a file write, an existing sidecar records the written values
//!   and history, and its pending flag is cleared.
//! - [`write_all_pending`]: the Write All Pending backend.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};

use crate::metadata::PhotoMetadata;
use crate::metadata_sidecar::{self, MetadataSidecar};
use crate::reservation_lock::ReservationLease;

/// Applies the photo's pending SwiftUI record over `meta` (the file's metadata). Returns whether
/// there was one.
pub fn overlay_pending(photo: &Path, meta: &mut PhotoMetadata) -> bool {
    let Ok(Some(sidecar)) = metadata_sidecar::load(photo) else {
        return false;
    };
    match pending_record(&sidecar) {
        Some(record) => {
            *meta = crate::iptc_json::apply(record, meta);
            true
        }
        None => false,
    }
}

/// Whether the photo has edits that aren't in the file yet.
pub fn has_pending(photo: &Path) -> bool {
    matches!(metadata_sidecar::load(photo), Ok(Some(s)) if s.pending_changes)
}

fn pending_record(sidecar: &MetadataSidecar) -> Option<&serde_json::Value> {
    if sidecar.pending_changes {
        sidecar.metadata.as_ref()
    } else {
        None
    }
}

/// `modify` under a reservation this thread already holds (flock isn't re-entrant).
fn modify<R>(
    lease: Option<&ReservationLease>,
    photo: &Path,
    mutate: impl FnOnce(&mut MetadataSidecar) -> R,
) -> Result<R> {
    let result = match lease {
        Some(lease) => metadata_sidecar::modify_under(lease, photo, mutate),
        None => metadata_sidecar::modify(photo, mutate),
    };
    result.map_err(|e| anyhow!("{e}"))
}

fn append_history(sidecar: &mut MetadataSidecar, entries: Vec<serde_json::Value>) {
    sidecar.history.extend(entries);
    let excess = sidecar
        .history
        .len()
        .saturating_sub(metadata_sidecar::HISTORY_LIMIT);
    sidecar.history.drain(..excess);
}

/// Records `edited` as the photo's pending metadata (a `historyOnly` save). `on_disk` is what
/// the file holds. History entries describe the change from the previous pending state.
pub fn store_pending(
    lease: Option<&ReservationLease>,
    photo: &Path,
    on_disk: &PhotoMetadata,
    edited: &PhotoMetadata,
) -> Result<()> {
    modify(lease, photo, |sidecar| {
        let previous = match pending_record(sidecar) {
            Some(record) => crate::iptc_json::apply(record, on_disk),
            None => on_disk.clone(),
        };
        let now = metadata_sidecar::iso8601_now();
        let changes = crate::iptc_json::history_changes(&previous, edited, &now);
        // Nothing new to record (a develop-only save, or the same pending values again).
        if changes.is_empty() {
            return;
        }
        if sidecar.image_metadata_snapshot.is_none() {
            sidecar.image_metadata_snapshot = Some(crate::iptc_json::to_record(on_disk, None));
        }
        sidecar.metadata = Some(crate::iptc_json::to_record(edited, sidecar.metadata.as_ref()));
        sidecar.pending_changes = true;
        sidecar.last_modified = Some(now);
        append_history(sidecar, changes);
    })
}

/// After `written` went into the file: an existing sidecar records it as the saved state (with
/// history from the previous state) and is no longer pending. No sidecar is created.
pub fn acknowledge_written(
    lease: Option<&ReservationLease>,
    photo: &Path,
    on_disk_before: &PhotoMetadata,
    written: &PhotoMetadata,
) -> Result<()> {
    let exists = metadata_sidecar::sidecar_path(photo).is_some_and(|p| p.exists())
        || metadata_sidecar::legacy_sidecar_path(photo).is_some_and(|p| p.exists());
    if !exists {
        return Ok(());
    }
    modify(lease, photo, |sidecar| {
        let previous = match pending_record(sidecar) {
            Some(record) => crate::iptc_json::apply(record, on_disk_before),
            None => on_disk_before.clone(),
        };
        let now = metadata_sidecar::iso8601_now();
        let changes = crate::iptc_json::history_changes(&previous, written, &now);
        let record = crate::iptc_json::to_record(written, sidecar.metadata.as_ref());
        let still_pending = sidecar.orientation_draft.is_some();
        if changes.is_empty()
            && sidecar.pending_changes == still_pending
            && sidecar.metadata.as_ref() == Some(&record)
        {
            return;
        }
        sidecar.image_metadata_snapshot = Some(record.clone());
        sidecar.metadata = Some(record);
        // SwiftUI keeps a sidecar pending while it holds an orientation draft.
        sidecar.pending_changes = still_pending;
        sidecar.last_modified = Some(now);
        append_history(sidecar, changes);
    })
}

/// Photos in `folder` whose sidecar has pending changes.
pub fn photos_with_pending(folder: &Path) -> Vec<PathBuf> {
    let dir = folder.join(metadata_sidecar::DIRECTORY_NAME);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut photos: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let photo_name = name.strip_suffix(".meta.json")?;
            let photo = folder.join(photo_name);
            (photo.is_file() && has_pending(&photo)).then_some(photo)
        })
        .collect();
    photos.sort();
    photos
}

/// What [`write_all_pending`] did.
#[derive(Debug, Default)]
pub struct PendingWriteSummary {
    pub written: Vec<PathBuf>,
    /// The write mode for these photos is Save History Only.
    pub history_only: Vec<PathBuf>,
    /// C2PA-signed photos the write mode would embed into (breaking their Content
    /// Credentials), left alone because `skip_c2pa` was set.
    pub skipped_c2pa: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
}

impl PendingWriteSummary {
    /// A one-line status, like SwiftUI's Write All result.
    pub fn status_line(&self) -> String {
        let mut parts = vec![format!("Wrote pending metadata to {} photo(s).", self.written.len())];
        if !self.history_only.is_empty() {
            parts.push(format!(
                "{} photo(s) use Save History Only and were not changed.",
                self.history_only.len()
            ));
        }
        if !self.skipped_c2pa.is_empty() {
            parts.push(format!(
                "Skipped {} C2PA-signed photo(s): writing into them would break their Content \
                 Credentials (use Write Anyway in the inspector to embed).",
                self.skipped_c2pa.len()
            ));
        }
        if !self.failed.is_empty() {
            parts.push(format!("{} photo(s) failed.", self.failed.len()));
        }
        parts.join(" ")
    }
}

/// Writes each photo's pending metadata to the file, following the write-mode preference, and
/// clears its pending flag (SwiftUI `PendingMetadataWriteService`, Write All Pending ⇧⌘W).
/// Develop settings are not touched. With `skip_c2pa` (SwiftUI's "Skip C2PA" choice), a
/// C2PA-signed photo is written only when its write mode keeps the signature (a sidecar).
pub fn write_all_pending(photos: &[PathBuf], skip_c2pa: bool) -> PendingWriteSummary {
    let mut summary = PendingWriteSummary::default();
    for photo in photos {
        match metadata_sidecar::load(photo) {
            Ok(Some(sidecar)) if sidecar.pending_changes => {
                if sidecar.orientation_draft.is_some() {
                    summary.failed.push((
                        photo.clone(),
                        "It has a pending orientation change; save it in Photo Agent for Mac first."
                            .into(),
                    ));
                    continue;
                }
            }
            Ok(_) => continue,
            Err(e) => {
                summary.failed.push((photo.clone(), e.to_string()));
                continue;
            }
        }
        let has_c2pa = crate::metadata::file_has_embedded_c2pa(photo);
        let target = crate::metadata_write_policy::current_target(photo, has_c2pa);
        if has_c2pa && skip_c2pa && target.writes_embedded() {
            summary.skipped_c2pa.push(photo.clone());
            continue;
        }
        if target == crate::metadata_write_policy::WriteTarget::HistoryOnly {
            summary.history_only.push(photo.clone());
            continue;
        }
        let meta = crate::metadata::read_metadata(photo).metadata;
        match crate::metadata::write_metadata(photo, &meta, None) {
            Ok(_) => summary.written.push(photo.clone()),
            Err(e) => summary.failed.push((photo.clone(), format!("{e:#}"))),
        }
    }
    summary
}
