//! Conflict recovery queue, snapshot/generation validation, verified JSON recovery export,
//! and optional discard without backup (parity with SwiftUI `CaptionConflictRecovery`,
//! `VariableConflictRecovery`, and `PrimaryDevelopRecoveryHost` in PR #146).

use crate::edits::EditSettings;
use crate::ingest::{sha256_bytes, sha256_hex};
use crate::metadata::{FileRevision, PhotoMetadata, alt_sidecar_xmp_path, sidecar_xmp_path};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_CONFLICT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_CONFLICT_ID.fetch_add(1, Ordering::Relaxed)
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Which editing flow produced a retained write conflict/failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConflictOrigin {
    CaptionMetadata,
    VariableProcessing,
    PrimaryDevelop,
}

impl ConflictOrigin {
    pub fn review_title(self) -> &'static str {
        match self {
            Self::CaptionMetadata => tr!("Review Queued Metadata Conflict"),
            Self::VariableProcessing => tr!("Review Variable Processing Conflict"),
            Self::PrimaryDevelop => tr!("Review Unsaved Develop Edits"),
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::CaptionMetadata => tr!("Caption / Metadata"),
            Self::VariableProcessing => tr!("Variable Processing"),
            Self::PrimaryDevelop => tr!("Develop Edits"),
        }
    }

    pub fn discard_confirm_title(self) -> &'static str {
        match self {
            Self::CaptionMetadata => tr!("Discard Queued Edits Without Backup?"),
            Self::VariableProcessing => tr!("Discard Unsaved Variable Edits Without Backup?"),
            Self::PrimaryDevelop => tr!("Discard Unsaved Develop Edits Without Backup?"),
        }
    }
}

/// One unsaved metadata / Develop edit retained in memory after an external XMP conflict or write error.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConflictEntry {
    pub id: u64,
    pub origin: ConflictOrigin,
    pub photo_path: PathBuf,
    pub folder_path: PathBuf,
    pub reason: String,
    pub metadata: PhotoMetadata,
    pub edits: Option<EditSettings>,
    pub expected_revision: Option<FileRevision>,
    pub observed_revision: Option<FileRevision>,
    pub created_at_ms: i64,
}

impl ConflictEntry {
    pub fn new(
        origin: ConflictOrigin,
        photo_path: PathBuf,
        reason: impl Into<String>,
        metadata: PhotoMetadata,
        edits: Option<EditSettings>,
        expected_revision: Option<FileRevision>,
        observed_revision: Option<FileRevision>,
    ) -> Self {
        let folder_path = photo_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Self {
            id: next_id(),
            origin,
            photo_path,
            folder_path,
            reason: reason.into(),
            metadata,
            edits,
            expected_revision,
            observed_revision,
            created_at_ms: now_unix_ms(),
        }
    }
}

/// Serializable JSON payload written when exporting a conflict recovery backup file.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ConflictRecoveryBundle {
    schema_version: u32,
    review_id: u64,
    origin: ConflictOrigin,
    photo_path: PathBuf,
    reason: String,
    generation: u64,
    exported_at_ms: i64,
    entries: Vec<ConflictEntry>,
}

/// Immutable snapshot captured when opening conflict review for one photo.
/// Bound to exact `generation`, `entry_ids`, and serialized `export_json` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictSnapshot {
    pub review_id: u64,
    pub origin: ConflictOrigin,
    pub photo_path: PathBuf,
    pub reason: String,
    pub generation: u64,
    pub entry_ids: Vec<u64>,
    pub request_count: usize,
    pub export_json: Vec<u8>,
    pub export_sha256: [u8; 32],
}

/// Proof that `snapshot.export_json` was written safely and verified on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictExportReceipt {
    pub review_id: u64,
    pub generation: u64,
    pub entry_ids: Vec<u64>,
    pub export_path: PathBuf,
    pub sha256: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictDiscardResult {
    pub discarded_count: usize,
    pub used_backup_receipt: bool,
    pub remaining_photo: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictRecoveryError {
    ObsoleteReview,
    UnsafeExport(String),
    ExportVerificationFailed,
    Io(String),
}

impl std::fmt::Display for ConflictRecoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ObsoleteReview => f.write_str(tr!(
                "These unsaved edits changed while under review. Re-open review before discarding."
            )),
            Self::UnsafeExport(detail) => f.write_str(&tr!(
                "Save the recovery file somewhere else, outside hidden photo metadata folders and not overwriting a photo or sidecar (%@).",
                detail
            )),
            Self::ExportVerificationFailed => f.write_str(tr!(
                "The recovery file could not be verified after saving. Nothing was discarded."
            )),
            Self::Io(msg) => f.write_str(&tr!("Recovery I/O error: %@", msg)),
        }
    }
}

impl std::error::Error for ConflictRecoveryError {}

/// Canonical photo key used to group retained conflicts per photo.
pub fn conflict_photo_key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// In-memory queue of retained write conflicts/failures across Caption/Metadata, Variable
/// Processing, and Primary Develop flows.
#[derive(Debug, Default)]
pub struct ConflictRecoveryStore {
    entries: Vec<ConflictEntry>,
    generation: u64,
}

impl ConflictRecoveryStore {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(dead_code)]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_count(&self) -> usize {
        self.entries.len()
    }

    /// Retain a failed/conflicted write entry in memory so user edits are never lost.
    pub fn retain(&mut self, entry: ConflictEntry) -> u64 {
        let id = entry.id;
        self.entries.push(entry);
        self.generation = self.generation.wrapping_add(1);
        id
    }

    /// Distinct photo paths that currently have retained conflicts, in FIFO order.
    pub fn photos_with_conflicts(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for e in &self.entries {
            let key = conflict_photo_key(&e.photo_path);
            if seen.insert(key) {
                out.push(e.photo_path.clone());
            }
        }
        out
    }

    /// First photo currently waiting for conflict resolution.
    pub fn first_conflict_photo(&self) -> Option<PathBuf> {
        self.entries.first().map(|e| e.photo_path.clone())
    }

    pub fn entries_for_photo(&self, photo_path: &Path) -> Vec<ConflictEntry> {
        let key = conflict_photo_key(photo_path);
        self.entries
            .iter()
            .filter(|e| conflict_photo_key(&e.photo_path) == key)
            .cloned()
            .collect()
    }

    /// Capture an immutable review snapshot for `photo_path` bound to the current `generation`
    /// and exact live entry payloads.
    pub fn begin_review(&self, photo_path: &Path) -> Result<ConflictSnapshot, ConflictRecoveryError> {
        let matched = self.entries_for_photo(photo_path);
        if matched.is_empty() {
            return Err(ConflictRecoveryError::ObsoleteReview);
        }
        let review_id = next_id();
        let last = matched.last().unwrap();
        let entry_ids: Vec<u64> = matched.iter().map(|e| e.id).collect();
        let bundle = ConflictRecoveryBundle {
            schema_version: 1,
            review_id,
            origin: last.origin,
            photo_path: last.photo_path.clone(),
            reason: last.reason.clone(),
            generation: self.generation,
            exported_at_ms: now_unix_ms(),
            entries: matched.clone(),
        };
        let export_json = serde_json::to_vec_pretty(&bundle)
            .map_err(|e| ConflictRecoveryError::Io(e.to_string()))?;
        let export_sha256 = sha256_bytes(&export_json);
        Ok(ConflictSnapshot {
            review_id,
            origin: last.origin,
            photo_path: last.photo_path.clone(),
            reason: last.reason.clone(),
            generation: self.generation,
            entry_ids,
            request_count: matched.len(),
            export_json,
            export_sha256,
        })
    }

    /// Validate that `snapshot` still matches the live queue's `generation`, `entry_ids`, and
    /// immutable entry payloads.
    fn validate_snapshot(&self, snapshot: &ConflictSnapshot) -> Result<(), ConflictRecoveryError> {
        if snapshot.generation != self.generation {
            return Err(ConflictRecoveryError::ObsoleteReview);
        }
        let live = self.entries_for_photo(&snapshot.photo_path);
        let live_ids: Vec<u64> = live.iter().map(|e| e.id).collect();
        if live.is_empty() || live_ids != snapshot.entry_ids {
            return Err(ConflictRecoveryError::ObsoleteReview);
        }
        // Verify immutable payload equality against the serialized snapshot bundle
        let bundle: ConflictRecoveryBundle = serde_json::from_slice(&snapshot.export_json)
            .map_err(|_| ConflictRecoveryError::ObsoleteReview)?;
        if bundle.entries != live {
            return Err(ConflictRecoveryError::ObsoleteReview);
        }
        Ok(())
    }

    /// Ensure an export path never overwrites photos, XMP sidecars, hidden `.photo_metadata` /
    /// `.face_data` folders, or traverses a symlink target.
    pub fn validate_export_destination(
        dest: &Path,
        protected_photos: &[PathBuf],
    ) -> Result<(), ConflictRecoveryError> {
        if dest.as_os_str().is_empty() {
            return Err(ConflictRecoveryError::UnsafeExport(tr!("empty path").into()));
        }
        for comp in dest.components() {
            if let std::path::Component::Normal(seg) = comp {
                let s = seg.to_string_lossy();
                if s == ".photo_metadata" || s == ".face_data" || s == ".apa_trash" {
                    return Err(ConflictRecoveryError::UnsafeExport(tr!(
                        "inside protected folder “%@”",
                        s
                    )));
                }
            }
        }
        if let Ok(meta) = std::fs::symlink_metadata(dest)
            && meta.file_type().is_symlink()
        {
            return Err(ConflictRecoveryError::UnsafeExport(
                tr!("destination is a symlink").into(),
            ));
        }
        let dest_norm = dest
            .canonicalize()
            .unwrap_or_else(|_| dest.to_path_buf());
        for photo in protected_photos {
            let candidates = [
                photo.clone(),
                sidecar_xmp_path(photo),
                alt_sidecar_xmp_path(photo),
                EditSettings::sidecar_path(photo),
            ];
            for cand in candidates {
                let cand_norm = cand.canonicalize().unwrap_or(cand);
                if cand_norm == dest_norm {
                    return Err(ConflictRecoveryError::UnsafeExport(
                        tr!("matches a protected photo or sidecar").into(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Atomically export `snapshot` to `dest`, re-read it from disk, and verify SHA-256 + bytes.
    pub fn export_recovery_file(
        &self,
        snapshot: &ConflictSnapshot,
        dest: &Path,
        protected_photos: &[PathBuf],
    ) -> Result<ConflictExportReceipt, ConflictRecoveryError> {
        self.validate_snapshot(snapshot)?;
        let mut all_protected = protected_photos.to_vec();
        all_protected.push(snapshot.photo_path.clone());
        for e in &self.entries {
            all_protected.push(e.photo_path.clone());
        }
        Self::validate_export_destination(dest, &all_protected)?;

        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| ConflictRecoveryError::Io(e.to_string()))?;
        }
        let tmp = dest.with_extension("json.tmp");
        std::fs::write(&tmp, &snapshot.export_json)
            .map_err(|e| ConflictRecoveryError::Io(e.to_string()))?;
        std::fs::rename(&tmp, dest).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            ConflictRecoveryError::Io(e.to_string())
        })?;

        let read_back =
            std::fs::read(dest).map_err(|_| ConflictRecoveryError::ExportVerificationFailed)?;
        let actual_sha = sha256_bytes(&read_back);
        if read_back != snapshot.export_json || actual_sha != snapshot.export_sha256 {
            return Err(ConflictRecoveryError::ExportVerificationFailed);
        }

        // Re-validate live state after disk I/O
        self.validate_snapshot(snapshot)?;

        Ok(ConflictExportReceipt {
            review_id: snapshot.review_id,
            generation: snapshot.generation,
            entry_ids: snapshot.entry_ids.clone(),
            export_path: dest.to_path_buf(),
            sha256: actual_sha,
        })
    }

    /// Verify `snapshot` (and optional `receipt`) and remove ONLY the authorized in-memory entries.
    /// Passing `receipt: None` allows explicit discard without exporting a backup file while
    /// preserving every snapshot/generation/payload validation invariant (PR #146).
    pub fn verify_and_discard(
        &mut self,
        snapshot: &ConflictSnapshot,
        receipt: Option<&ConflictExportReceipt>,
        protected_photos: &[PathBuf],
    ) -> Result<ConflictDiscardResult, ConflictRecoveryError> {
        self.validate_snapshot(snapshot)?;

        if let Some(rcpt) = receipt {
            if rcpt.review_id != snapshot.review_id
                || rcpt.generation != snapshot.generation
                || rcpt.entry_ids != snapshot.entry_ids
            {
                return Err(ConflictRecoveryError::ObsoleteReview);
            }
            let mut all_protected = protected_photos.to_vec();
            all_protected.push(snapshot.photo_path.clone());
            for e in &self.entries {
                all_protected.push(e.photo_path.clone());
            }
            Self::validate_export_destination(&rcpt.export_path, &all_protected)?;
            let on_disk = std::fs::read(&rcpt.export_path)
                .map_err(|_| ConflictRecoveryError::ExportVerificationFailed)?;
            if on_disk != snapshot.export_json || sha256_bytes(&on_disk) != rcpt.sha256 {
                return Err(ConflictRecoveryError::ExportVerificationFailed);
            }
            self.validate_snapshot(snapshot)?;
        }

        let id_set: HashSet<u64> = snapshot.entry_ids.iter().copied().collect();
        let before = self.entries.len();
        self.entries.retain(|e| !id_set.contains(&e.id));
        let discarded_count = before.saturating_sub(self.entries.len());
        self.generation = self.generation.wrapping_add(1);

        Ok(ConflictDiscardResult {
            discarded_count,
            used_backup_receipt: receipt.is_some(),
            remaining_photo: self.first_conflict_photo(),
        })
    }

    /// Pop the latest coalesced entry for `photo_path` (clearing all retained entries for that
    /// photo) so the caller can retry persistence against the latest on-disk baseline.
    pub fn take_for_retry(&mut self, photo_path: &Path) -> Option<ConflictEntry> {
        let key = conflict_photo_key(photo_path);
        let mut matched = Vec::new();
        let mut kept = Vec::with_capacity(self.entries.len());
        for e in self.entries.drain(..) {
            if conflict_photo_key(&e.photo_path) == key {
                matched.push(e);
            } else {
                kept.push(e);
            }
        }
        self.entries = kept;
        if matched.is_empty() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        matched.pop()
    }

    /// Pop the latest coalesced entry per conflicted photo for a "Retry All" action.
    pub fn take_all_for_retry(&mut self) -> Vec<ConflictEntry> {
        if self.entries.is_empty() {
            return Vec::new();
        }
        let mut latest_by_key: HashMap<PathBuf, ConflictEntry> = HashMap::new();
        let mut order: Vec<PathBuf> = Vec::new();
        for e in self.entries.drain(..) {
            let key = conflict_photo_key(&e.photo_path);
            if !latest_by_key.contains_key(&key) {
                order.push(key.clone());
            }
            latest_by_key.insert(key, e);
        }
        self.generation = self.generation.wrapping_add(1);
        order
            .into_iter()
            .filter_map(|k| latest_by_key.remove(&k))
            .collect()
    }

    /// Human-readable short fingerprint for display in recovery receipts.
    #[allow(dead_code)]
    pub fn short_sha256(digest: &[u8; 32]) -> String {
        sha256_hex(digest).chars().take(12).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa_conflict_test_{tag}_{}", next_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discard_without_backup_succeeds_and_still_rejects_stale_or_mutated_snapshots() {
        let dir = temp_dir("discard_no_backup");
        let photo_a = dir.join("a.ARW");
        let photo_b = dir.join("b.JPG");
        std::fs::write(&photo_a, b"raw-a").unwrap();
        std::fs::write(&photo_b, b"jpg-b").unwrap();

        let mut store = ConflictRecoveryStore::new();
        let mut meta_a = PhotoMetadata::default();
        meta_a.headline = "Conflict A".into();
        let mut meta_b = PhotoMetadata::default();
        meta_b.headline = "Conflict B".into();

        store.retain(ConflictEntry::new(
            ConflictOrigin::CaptionMetadata,
            photo_a.clone(),
            "External XMP sidecar changed on disk",
            meta_a,
            None,
            None,
            None,
        ));
        store.retain(ConflictEntry::new(
            ConflictOrigin::PrimaryDevelop,
            photo_b.clone(),
            "Write failed",
            meta_b,
            Some(EditSettings::default()),
            None,
            None,
        ));

        let snap_a = store.begin_review(&photo_a).unwrap();
        assert_eq!(snap_a.request_count, 1);

        // Discard without backup receipt removes only photo_a and leaves photo_b intact
        let res = store
            .verify_and_discard(&snap_a, None, &[photo_a.clone(), photo_b.clone()])
            .unwrap();
        assert_eq!(res.discarded_count, 1);
        assert!(!res.used_backup_receipt);
        assert_eq!(
            res.remaining_photo.as_deref().map(conflict_photo_key),
            Some(conflict_photo_key(&photo_b))
        );

        // Re-submitting the already-discarded snapshot without a receipt must fail validation
        let err = store
            .verify_and_discard(&snap_a, None, &[photo_a.clone(), photo_b.clone()])
            .unwrap_err();
        assert_eq!(err, ConflictRecoveryError::ObsoleteReview);

        // Mutating generation (new conflict arrives) invalidates an open snapshot for photo_b
        let snap_b = store.begin_review(&photo_b).unwrap();
        let mut meta_b2 = PhotoMetadata::default();
        meta_b2.headline = "Newer unsaved edit".into();
        store.retain(ConflictEntry::new(
            ConflictOrigin::VariableProcessing,
            photo_b.clone(),
            "Another failure",
            meta_b2,
            None,
            None,
            None,
        ));
        assert_eq!(
            store.verify_and_discard(&snap_b, None, &[photo_b.clone()]),
            Err(ConflictRecoveryError::ObsoleteReview)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_recovery_file_verifies_sha256_blocks_unsafe_paths_and_authorizes_discard() {
        let dir = temp_dir("export_verify");
        let photo = dir.join("shot.JPG");
        std::fs::write(&photo, b"jpeg-bytes").unwrap();

        let mut store = ConflictRecoveryStore::new();
        let mut meta = PhotoMetadata::default();
        meta.headline = "Unsaved {filename}".into();
        store.retain(ConflictEntry::new(
            ConflictOrigin::VariableProcessing,
            photo.clone(),
            "Injected failure",
            meta,
            None,
            None,
            None,
        ));

        let snap = store.begin_review(&photo).unwrap();

        // Exporting over the photo itself or inside .photo_metadata must be refused
        assert!(matches!(
            store.export_recovery_file(&snap, &photo, &[photo.clone()]),
            Err(ConflictRecoveryError::UnsafeExport(_))
        ));
        let hidden = dir.join(".photo_metadata").join("backup.json");
        assert!(matches!(
            store.export_recovery_file(&snap, &hidden, &[photo.clone()]),
            Err(ConflictRecoveryError::UnsafeExport(_))
        ));

        // Safe external path succeeds and verifies SHA-256
        let backup = dir.join("shot_recovery.json");
        let receipt = store
            .export_recovery_file(&snap, &backup, &[photo.clone()])
            .unwrap();
        assert_eq!(receipt.sha256, snap.export_sha256);

        // Tampering with the exported file on disk blocks discard with receipt
        std::fs::write(&backup, b"tampered").unwrap();
        assert_eq!(
            store.verify_and_discard(&snap, Some(&receipt), &[photo.clone()]),
            Err(ConflictRecoveryError::ExportVerificationFailed)
        );

        // Re-export clean file and discard succeeds
        let fresh_receipt = store
            .export_recovery_file(&snap, &backup, &[photo.clone()])
            .unwrap();
        let res = store
            .verify_and_discard(&snap, Some(&fresh_receipt), &[photo.clone()])
            .unwrap();
        assert_eq!(res.discarded_count, 1);
        assert!(res.used_backup_receipt);
        assert!(store.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
