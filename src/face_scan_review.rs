//! The native face-scan review behind the face bar's "Review Authorized Face Scan…" (SwiftUI
//! `MCPFaceScanAdmissionService`, `MCPNativeFaceScanReviewService` and
//! `MCPFaceScanReceiptStore` @ 76156ef1).
//!
//! - [`prepare`] captures the exact immediate photo inventory of a folder inside an MCP-authorized
//!   root, with its scan options. Preparing scans nothing.
//! - A [`Review`] lives five minutes ([`LIFETIME`]). Before the scan starts, [`revalidate`]
//!   recaptures the folder and refuses when the photos, their file identities or the
//!   authorization changed.
//! - [`ReceiptStore`] keeps SwiftUI's bounded receipt archive
//!   (`Automation/FaceScanReceipts/operations.json`, `{payload, sha256}` with a base64 payload)
//!   under the same `operations.lock` `flock`, so both apps can share it. A receipt records
//!   counts and face ids, never photo paths or names.
//!
//! Requests from AI clients (SwiftUI's request archive, reached through its code-signed native
//! invocation socket) are not handled here.

use crate::mcp_authorization::{AuthorizationError, McpAuthorizationConfig};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// SwiftUI `MCPFaceScanIntentStore.lifetime`.
pub const LIFETIME: Duration = Duration::from_secs(300);
/// SwiftUI `MCPFaceScanAdmissionService.maximumPhotos`.
pub const MAXIMUM_PHOTOS: usize = 10_000;
/// SwiftUI `MCPFaceScanReceiptStore` archive bounds.
const MAXIMUM_RECEIPTS: usize = 256;
const MAXIMUM_ARCHIVE_BYTES: u64 = 1_048_576;

/// SwiftUI `MCPPhotoFormatCatalog.fileExtensions`.
const SUPPORTED_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "tiff", "tif", "heic", "heif", "bmp", "gif", "webp", "avif", "jxl", "raw", "cr2", "cr3",
    "nef", "nrw", "arw", "raf", "dng", "rw2", "orf", "pef", "srw",
];

fn supported(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SUPPORTED_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

// ── Preparation ─────────────────────────────────────────────────────────────────────────────

/// Why a folder can't be prepared or started (SwiftUI `MCPFaceScanAdmissionService.Failure`
/// plus the authorization errors).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareError {
    Authorization(AuthorizationError),
    InvalidArguments,
    InvalidInventory,
    StaleSnapshot,
    AuthorizationChanged,
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Authorization(e) => f.write_str(e.message()),
            Self::InvalidArguments => f.write_str("Face scan preparation requires an absolute folder path and optional Boolean scan options."),
            Self::InvalidInventory => f.write_str("Face scanning requires a nonempty complete immediate inventory of local regular supported images, without links or pending downloads."),
            Self::StaleSnapshot => f.write_str("The folder image inventory changed. Prepare the face scan again."),
            Self::AuthorizationChanged => f.write_str("Automation folder authorization changed. Prepare the face scan again."),
        }
    }
}

impl std::error::Error for PrepareError {}

/// One photo of the inventory: its name and file identity (SwiftUI `ImageWitness`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageWitness {
    pub name: String,
    device: u64,
    inode: u64,
    size: u64,
    change_seconds: i64,
    change_nanoseconds: i64,
}

/// A captured folder (SwiftUI `PreparedFolder`): the authorized folder, its photos and the
/// scan options. Not a grant to scan.
#[derive(Debug, Clone)]
pub struct PreparedFolder {
    pub folder: PathBuf,
    pub root_id: String,
    folder_identity: (u64, u64),
    pub force_full_scan: bool,
    pub include_jersey_numbers: bool,
    pub images: Vec<ImageWitness>,
    /// `sha256:` over the folder, options and every photo's identity and change time.
    pub snapshot_revision: String,
    authorization: McpAuthorizationConfig,
}

/// SwiftUI `Request(arguments:)`: jersey recognition implies a full scan.
fn normalized_options(force_full_scan: bool, include_jersey_numbers: bool) -> (bool, bool) {
    (force_full_scan || include_jersey_numbers, include_jersey_numbers)
}

/// Captures `folder` for review (SwiftUI `MCPFaceScanAdmissionService.prepare`).
pub fn prepare(folder: &Path, force_full_scan: bool, include_jersey_numbers: bool) -> Result<PreparedFolder, PrepareError> {
    let (force, jerseys) = normalized_options(force_full_scan, include_jersey_numbers);
    capture(&McpAuthorizationConfig::load(), folder, force, jerseys)
}

/// Recaptures a prepared folder and refuses any change (SwiftUI `revalidate`).
pub fn revalidate(prepared: &PreparedFolder) -> Result<PreparedFolder, PrepareError> {
    let current = capture(
        &McpAuthorizationConfig::load(),
        &prepared.folder,
        prepared.force_full_scan,
        prepared.include_jersey_numbers,
    )?;
    check_unchanged(prepared, &current)?;
    Ok(current)
}

fn check_unchanged(prepared: &PreparedFolder, current: &PreparedFolder) -> Result<(), PrepareError> {
    if !current.authorization.same_record(&prepared.authorization) {
        return Err(PrepareError::AuthorizationChanged);
    }
    if current.folder != prepared.folder
        || current.root_id != prepared.root_id
        || current.folder_identity != prepared.folder_identity
        || current.images != prepared.images
        || current.snapshot_revision != prepared.snapshot_revision
    {
        return Err(PrepareError::StaleSnapshot);
    }
    Ok(())
}

fn capture(
    authorization: &McpAuthorizationConfig,
    folder: &Path,
    force_full_scan: bool,
    include_jersey_numbers: bool,
) -> Result<PreparedFolder, PrepareError> {
    let path = folder.to_str().ok_or(PrepareError::InvalidArguments)?;
    if !folder.is_absolute() || path.contains('\0') || path.len() > 4096 {
        return Err(PrepareError::InvalidArguments);
    }
    let target = authorization.authorize_existing_path(path).map_err(PrepareError::Authorization)?;
    // No authorization record means local automation was never turned on (SwiftUI's store
    // loads a disabled default).
    let root_id = target.root_id.clone().ok_or(PrepareError::Authorization(AuthorizationError::Disabled))?;
    if !target.is_directory {
        return Err(PrepareError::InvalidArguments);
    }
    let folder_identity = file_identity(&target.path).ok_or(PrepareError::StaleSnapshot)?;
    let images = inventory(authorization, &target.path, &root_id)?;
    // Recapture the whole ordered set: a folder that changes while it's read is refused.
    if inventory(authorization, &target.path, &root_id)? != images
        || file_identity(&target.path) != Some(folder_identity)
    {
        return Err(PrepareError::StaleSnapshot);
    }
    let snapshot_revision = snapshot_revision(&target.path, &root_id, folder_identity, force_full_scan, include_jersey_numbers, &images);
    Ok(PreparedFolder {
        folder: target.path,
        root_id,
        folder_identity,
        force_full_scan,
        include_jersey_numbers,
        images,
        snapshot_revision,
        authorization: authorization.clone(),
    })
}

fn inventory(authorization: &McpAuthorizationConfig, folder: &Path, root_id: &str) -> Result<Vec<ImageWitness>, PrepareError> {
    let entries = std::fs::read_dir(folder).map_err(|_| PrepareError::StaleSnapshot)?;
    let mut images = Vec::new();
    let mut count = 0usize;
    for entry in entries {
        let entry = entry.map_err(|_| PrepareError::StaleSnapshot)?;
        count += 1;
        if count > 100_000 {
            return Err(PrepareError::InvalidInventory);
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        // An iCloud placeholder for a photo means the inventory isn't complete locally.
        if let Some(logical) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".icloud")) {
            if supported(logical) {
                return Err(PrepareError::InvalidInventory);
            }
        }
        if name.starts_with('.') || !supported(&name) {
            continue;
        }
        let path = folder.join(&name);
        let meta = std::fs::symlink_metadata(&path).map_err(|_| PrepareError::StaleSnapshot)?;
        if meta.is_dir() {
            continue;
        }
        if !meta.file_type().is_file() || link_count(&meta) != 1 {
            return Err(PrepareError::InvalidInventory);
        }
        let authorized = authorization
            .authorize_existing_path(path.to_str().ok_or(PrepareError::InvalidInventory)?)
            .map_err(|_| PrepareError::StaleSnapshot)?;
        if authorized.root_id.as_deref() != Some(root_id) || authorized.is_directory {
            return Err(PrepareError::StaleSnapshot);
        }
        let (device, inode) = metadata_identity(&meta);
        let (change_seconds, change_nanoseconds) = change_time(&meta);
        images.push(ImageWitness { name, device, inode, size: meta.len(), change_seconds, change_nanoseconds });
        if images.len() > MAXIMUM_PHOTOS {
            return Err(PrepareError::InvalidInventory);
        }
    }
    if images.is_empty() {
        return Err(PrepareError::InvalidInventory);
    }
    images.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(images)
}

fn snapshot_revision(
    folder: &Path,
    root_id: &str,
    identity: (u64, u64),
    force_full_scan: bool,
    include_jersey_numbers: bool,
    images: &[ImageWitness],
) -> String {
    let images: Vec<Value> = images
        .iter()
        .map(|i| {
            json!({
                "name": i.name,
                "identity": {"device": i.device, "inode": i.inode, "size": i.size},
                "changeSeconds": i.change_seconds,
                "changeNanoseconds": i.change_nanoseconds,
            })
        })
        .collect();
    let value = json!({
        "canonicalPath": folder.to_string_lossy(),
        "rootID": root_id,
        "folderIdentity": {"device": identity.0, "inode": identity.1},
        "forceFullScan": force_full_scan,
        "includeJerseyNumbers": include_jersey_numbers,
        "images": images,
    });
    format!("sha256:{}", hex(&Sha256::digest(crate::swift_json::to_vec_compact_sorted(&value))))
}

#[cfg(unix)]
fn metadata_identity(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn metadata_identity(_meta: &std::fs::Metadata) -> (u64, u64) {
    (0, 0)
}

#[cfg(unix)]
fn change_time(meta: &std::fs::Metadata) -> (i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (meta.ctime(), meta.ctime_nsec())
}

#[cfg(not(unix))]
fn change_time(meta: &std::fs::Metadata) -> (i64, i64) {
    let modified = meta.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
    modified.map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_nanos() as i64))
}

#[cfg(unix)]
fn link_count(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.nlink()
}

#[cfg(not(unix))]
fn link_count(_meta: &std::fs::Metadata) -> u64 {
    1
}

fn file_identity(path: &Path) -> Option<(u64, u64)> {
    std::fs::symlink_metadata(path).ok().map(|m| metadata_identity(&m))
}

// ── The review ──────────────────────────────────────────────────────────────────────────────

/// A prepared folder shown for consent. It expires five minutes after preparation, on both the
/// wall clock and the monotonic clock (SwiftUI's intent lifetime).
#[derive(Debug, Clone)]
pub struct Review {
    pub prepared: PreparedFolder,
    pub intent_id: uuid::Uuid,
    pub prepared_at: SystemTime,
    pub expires_at: SystemTime,
    started: Instant,
}

impl Review {
    pub fn new(prepared: PreparedFolder) -> Self {
        let prepared_at = SystemTime::now();
        Self { prepared, intent_id: uuid::Uuid::new_v4(), prepared_at, expires_at: prepared_at + LIFETIME, started: Instant::now() }
    }

    pub fn is_fresh(&self) -> bool {
        let now = SystemTime::now();
        now >= self.prepared_at && now < self.expires_at && self.started.elapsed() < LIFETIME
    }

    /// Consent needed to start: always the scan, and the reset for a full scan (SwiftUI
    /// `canStart`).
    pub fn consent_complete(&self, acknowledges_scan: bool, acknowledges_reset: bool) -> bool {
        acknowledges_scan && (!self.prepared.force_full_scan || acknowledges_reset)
    }
}

// ── Receipts ────────────────────────────────────────────────────────────────────────────────

/// SwiftUI `AutomationOperationRegistry.Outcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Verified,
    Failed,
    Cancelled,
    RecoveryRequired,
}

impl Outcome {
    fn raw(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::RecoveryRequired => "recoveryRequired",
        }
    }
}

/// What the scan did, for the receipt (SwiftUI `MCPFaceScanReceiptStore.Completion`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanEvidence {
    pub processed: usize,
    pub failed: usize,
    pub photo_count: usize,
    /// New faces whose thumbnails were saved.
    pub committed_face_ids: Vec<uuid::Uuid>,
    /// Successful `face_data.json` saves.
    pub committed_documents: usize,
    pub persistence_failed: bool,
    pub cancelled: bool,
}

impl ScanEvidence {
    /// SwiftUI `MCPFaceScanOperationService.evidence`: a cancelled scan without saved effects is
    /// `cancelled`; saved effects that didn't finish cleanly need review.
    pub fn outcome(&self) -> Outcome {
        let has_effects = self.committed_documents > 0 || !self.committed_face_ids.is_empty();
        if !self.cancelled && !self.persistence_failed {
            Outcome::Verified
        } else if self.cancelled && !has_effects && !self.persistence_failed {
            Outcome::Cancelled
        } else if has_effects || self.persistence_failed {
            Outcome::RecoveryRequired
        } else {
            Outcome::Failed
        }
    }

    fn completion_value(&self) -> Value {
        let committed = json!({
            "result": "committed",
            "documentCommitted": true,
            "requestedThumbnailDeletionCount": 0,
            "deletedThumbnailIDs": [],
            "failedThumbnailIDs": [],
            "cancellationRequestedAfterCommit": false,
            "authorityRefused": false,
        });
        let mut documents = vec![committed; self.committed_documents];
        if self.persistence_failed {
            documents.push(json!({
                "result": "failedBeforeCommit",
                "documentCommitted": false,
                "requestedThumbnailDeletionCount": 0,
                "deletedThumbnailIDs": [],
                "failedThumbnailIDs": [],
                "cancellationRequestedAfterCommit": false,
                "authorityRefused": false,
            }));
        }
        let processed = self.processed.min(MAXIMUM_PHOTOS);
        json!({
            "outcome": self.outcome().raw(),
            "processedCount": processed,
            "failureCount": self.failed.min(MAXIMUM_PHOTOS),
            "unsignedFileCount": self.photo_count.saturating_sub(processed).min(MAXIMUM_PHOTOS),
            "committedThumbnailCount": self.committed_face_ids.len(),
            "committedDocumentCount": self.committed_documents,
            "resetCommitted": false,
            "persistenceFailed": self.persistence_failed,
            "committedThumbnailIDs": self.committed_face_ids.iter().map(|id| swift_uuid(*id)).collect::<Vec<_>>(),
            "documents": documents,
            "submissionMismatch": false,
            "completionUnavailable": false,
            "coordinationFailed": false,
        })
    }
}

/// A completed receipt's counts, for the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptSummary {
    pub operation_id: uuid::Uuid,
    pub outcome: Outcome,
    pub processed: usize,
    pub failed: usize,
    pub committed_thumbnails: usize,
    pub committed_documents: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptError {
    Capacity,
    InvalidStorage,
    InvalidTransition,
    StorageUnavailable,
}

impl std::fmt::Display for ReceiptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Capacity => "The retained face scan receipt archive is full.",
            Self::InvalidStorage => "The retained face scan receipt archive cannot be verified.",
            Self::InvalidTransition => "The retained face scan receipt cannot enter the requested state.",
            Self::StorageUnavailable => "Private face scan receipt storage is unavailable.",
        })
    }
}

impl std::error::Error for ReceiptError {}

/// SwiftUI's face-scan receipt archive.
pub struct ReceiptStore {
    dir: PathBuf,
}

impl ReceiptStore {
    /// `…/Aagedal Photo Agent/Automation/FaceScanReceipts` (SwiftUI `defaultStorageDirectory`).
    pub fn shared() -> Self {
        Self::at(crate::app_paths::swift_app_support_dir().join("Automation").join("FaceScanReceipts"))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Records an admitted scan before anything runs (SwiftUI `admit`).
    pub fn admit(&self, review: &Review, operation_id: uuid::Uuid) -> Result<(), ReceiptError> {
        let intent = swift_uuid(review.intent_id);
        let operation = swift_uuid(operation_id);
        let prepared = &review.prepared;
        self.transaction(|receipts| {
            let clash = receipts.iter().any(|r| {
                same_uuid(r.get("intentID"), &intent) || same_uuid(r.get("operationID"), &operation)
            });
            if clash {
                return Err(ReceiptError::InvalidTransition);
            }
            if receipts.len() >= MAXIMUM_RECEIPTS {
                return Err(ReceiptError::Capacity);
            }
            receipts.push(json!({
                "intentID": intent,
                "operationID": operation,
                "snapshotRevision": prepared.snapshot_revision,
                "photoCount": prepared.images.len(),
                "forceFullScan": prepared.force_full_scan,
                "includeJerseyNumbers": prepared.include_jersey_numbers,
                "phase": "admitted",
            }));
            Ok(())
        })
    }

    /// Execution may now have effects (SwiftUI `markExecutionPossible`).
    pub fn mark_execution_possible(&self, operation_id: uuid::Uuid) -> Result<(), ReceiptError> {
        self.transition(operation_id, "admitted", |entry| {
            entry.insert("phase".into(), json!("executionPossible"));
        })
    }

    /// Records the finished scan (SwiftUI `complete`).
    pub fn complete(&self, operation_id: uuid::Uuid, evidence: &ScanEvidence) -> Result<ReceiptSummary, ReceiptError> {
        let completion = evidence.completion_value();
        self.transition(operation_id, "executionPossible", |entry| {
            entry.insert("phase".into(), json!("completed"));
            entry.insert("completion".into(), completion);
        })?;
        Ok(ReceiptSummary {
            operation_id,
            outcome: evidence.outcome(),
            processed: evidence.processed.min(MAXIMUM_PHOTOS),
            failed: evidence.failed.min(MAXIMUM_PHOTOS),
            committed_thumbnails: evidence.committed_face_ids.len(),
            committed_documents: evidence.committed_documents,
        })
    }

    /// Every retained receipt, as stored.
    #[cfg(test)]
    pub fn receipts(&self) -> Result<Vec<Value>, ReceiptError> {
        let mut out = Vec::new();
        self.transaction_inner(true, |receipts| {
            out = receipts.clone();
            Ok(())
        })?;
        Ok(out)
    }

    fn transition(&self, operation_id: uuid::Uuid, from: &str, apply: impl FnOnce(&mut Map<String, Value>)) -> Result<(), ReceiptError> {
        let operation = swift_uuid(operation_id);
        self.transaction(|receipts| {
            let entry = receipts
                .iter_mut()
                .find(|r| same_uuid(r.get("operationID"), &operation))
                .and_then(Value::as_object_mut)
                .ok_or(ReceiptError::InvalidTransition)?;
            if entry.get("phase").and_then(Value::as_str) != Some(from) {
                return Err(ReceiptError::InvalidTransition);
            }
            apply(entry);
            Ok(())
        })
    }

    fn transaction(&self, body: impl FnOnce(&mut Vec<Value>) -> Result<(), ReceiptError>) -> Result<(), ReceiptError> {
        self.transaction_inner(false, body)
    }

    fn transaction_inner(&self, read_only: bool, body: impl FnOnce(&mut Vec<Value>) -> Result<(), ReceiptError>) -> Result<(), ReceiptError> {
        if read_only && !self.dir.join("operations.json").exists() {
            return body(&mut Vec::new());
        }
        prepare_private_dir(&self.dir).map_err(|_| ReceiptError::StorageUnavailable)?;
        let lock = ArchiveLock::acquire(&self.dir.join("operations.lock"))?;
        let path = self.dir.join("operations.json");
        let existing = match std::fs::symlink_metadata(&path) {
            Ok(meta) => {
                if !meta.file_type().is_file() || meta.len() > MAXIMUM_ARCHIVE_BYTES {
                    return Err(ReceiptError::InvalidStorage);
                }
                Some(std::fs::read(&path).map_err(|_| ReceiptError::StorageUnavailable)?)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(ReceiptError::StorageUnavailable),
        };
        let mut receipts = match &existing {
            Some(bytes) => decode_archive(bytes)?,
            None => Vec::new(),
        };
        body(&mut receipts)?;
        if !read_only {
            let bytes = encode_archive(&receipts)?;
            if existing.as_deref() != Some(bytes.as_slice()) {
                write_private(&self.dir, &bytes).map_err(|_| ReceiptError::StorageUnavailable)?;
            }
        }
        drop(lock);
        Ok(())
    }
}

/// The envelope keys and the receipt keys SwiftUI's decoder insists on.
fn decode_archive(bytes: &[u8]) -> Result<Vec<Value>, ReceiptError> {
    let outer: Value = serde_json::from_slice(bytes).map_err(|_| ReceiptError::InvalidStorage)?;
    let outer = outer.as_object().ok_or(ReceiptError::InvalidStorage)?;
    if outer.len() != 2 {
        return Err(ReceiptError::InvalidStorage);
    }
    let payload = outer.get("payload").and_then(Value::as_str).ok_or(ReceiptError::InvalidStorage)?;
    let digest = outer.get("sha256").and_then(Value::as_str).ok_or(ReceiptError::InvalidStorage)?;
    let payload = crate::swift_codable::base64_decode(payload).ok_or(ReceiptError::InvalidStorage)?;
    if hex(&Sha256::digest(&payload)) != digest {
        return Err(ReceiptError::InvalidStorage);
    }
    let archive: Value = serde_json::from_slice(&payload).map_err(|_| ReceiptError::InvalidStorage)?;
    let archive = archive.as_object().ok_or(ReceiptError::InvalidStorage)?;
    if archive.len() != 2 || archive.get("version").and_then(Value::as_i64) != Some(1) {
        return Err(ReceiptError::InvalidStorage);
    }
    let receipts = archive.get("receipts").and_then(Value::as_array).ok_or(ReceiptError::InvalidStorage)?;
    const REQUIRED: [&str; 7] =
        ["intentID", "operationID", "snapshotRevision", "photoCount", "forceFullScan", "includeJerseyNumbers", "phase"];
    for receipt in receipts {
        let fields = receipt.as_object().ok_or(ReceiptError::InvalidStorage)?;
        let known = |k: &str| REQUIRED.contains(&k) || k == "completion" || k == "durableAdmission";
        if !REQUIRED.iter().all(|k| fields.contains_key(*k)) || !fields.keys().all(|k| known(k)) {
            return Err(ReceiptError::InvalidStorage);
        }
    }
    if receipts.len() > MAXIMUM_RECEIPTS {
        return Err(ReceiptError::InvalidStorage);
    }
    Ok(receipts.clone())
}

/// `JSONEncoder` with `.sortedKeys`: the payload is the archive, the envelope carries it as
/// base64 with its digest.
fn encode_archive(receipts: &[Value]) -> Result<Vec<u8>, ReceiptError> {
    let payload = crate::swift_json::to_vec_compact_sorted(&json!({"version": 1, "receipts": receipts}));
    let envelope = json!({
        "payload": crate::swift_codable::base64_encode(&payload),
        "sha256": hex(&Sha256::digest(&payload)),
    });
    let bytes = crate::swift_json::to_vec_compact_sorted(&envelope);
    if bytes.len() as u64 > MAXIMUM_ARCHIVE_BYTES {
        return Err(ReceiptError::Capacity);
    }
    Ok(bytes)
}

/// Swift's `UUID` encodes as its uppercase string.
fn swift_uuid(id: uuid::Uuid) -> String {
    id.as_hyphenated().to_string().to_uppercase()
}

fn same_uuid(value: Option<&Value>, upper: &str) -> bool {
    value.and_then(Value::as_str).is_some_and(|v| v.eq_ignore_ascii_case(upper))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SwiftUI refuses a receipt folder other accounts can read (`st_mode & 0o077 == 0`).
fn prepare_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        if !dir.exists() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } {
            return Err(std::io::Error::other("unsafe receipt folder"));
        }
        if meta.mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Writes `operations.json` through a private temporary file and a rename.
fn write_private(dir: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let temp = dir.join(format!(".operations-{}.tmp", uuid::Uuid::new_v4().as_hyphenated().to_string().to_uppercase()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let result = (|| {
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp, dir.join("operations.json"))?;
        if let Ok(dir) = std::fs::File::open(dir) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&temp);
    result
}

/// SwiftUI's nonblocking `flock` on `operations.lock`. The lock file is never removed, so
/// both apps always lock the same file. A short wait covers the other app's brief hold.
struct ArchiveLock {
    _file: std::fs::File,
}

impl ArchiveLock {
    fn acquire(path: &Path) -> Result<Self, ReceiptError> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(path).map_err(|_| ReceiptError::StorageUnavailable)?;
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let mut attempts = 0;
            while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                attempts += 1;
                if attempts >= 40 {
                    return Err(ReceiptError::StorageUnavailable);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        Ok(Self { _file: file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence() -> ScanEvidence {
        ScanEvidence {
            processed: 3,
            failed: 1,
            photo_count: 3,
            committed_face_ids: vec![uuid::Uuid::new_v4(), uuid::Uuid::new_v4()],
            committed_documents: 1,
            persistence_failed: false,
            cancelled: false,
        }
    }

    fn review(dir: &Path) -> Review {
        let images = vec![ImageWitness {
            name: "a.jpg".into(),
            device: 1,
            inode: 2,
            size: 3,
            change_seconds: 4,
            change_nanoseconds: 5,
        }];
        let revision = snapshot_revision(dir, "root", (1, 1), true, false, &images);
        Review::new(PreparedFolder {
            folder: dir.to_path_buf(),
            root_id: "root".into(),
            folder_identity: (1, 1),
            force_full_scan: true,
            include_jersey_numbers: false,
            images,
            snapshot_revision: revision,
            authorization: McpAuthorizationConfig::default(),
        })
    }

    #[test]
    fn jersey_recognition_implies_a_full_scan() {
        assert_eq!(normalized_options(false, true), (true, true));
        assert_eq!(normalized_options(false, false), (false, false));
        assert_eq!(normalized_options(true, false), (true, false));
    }

    #[test]
    fn outcomes_follow_swiftui() {
        let mut e = evidence();
        assert_eq!(e.outcome(), Outcome::Verified);
        e.cancelled = true;
        assert_eq!(e.outcome(), Outcome::RecoveryRequired, "cancelled after saving");
        e.committed_documents = 0;
        e.committed_face_ids.clear();
        assert_eq!(e.outcome(), Outcome::Cancelled);
        e.persistence_failed = true;
        assert_eq!(e.outcome(), Outcome::RecoveryRequired);
    }

    #[test]
    fn consent_needs_reset_approval_for_a_full_scan() {
        let dir = crate::test_support::TempDir::new("face_scan_review");
        let review = review(dir.path());
        assert!(review.is_fresh());
        assert!(!review.consent_complete(true, false));
        assert!(review.consent_complete(true, true));
        assert!(!review.consent_complete(false, true));
    }

    #[test]
    fn receipts_round_trip_in_swiftui_envelope() {
        let dir = crate::test_support::TempDir::new("face_scan_review");
        let store = ReceiptStore::at(dir.path().join("FaceScanReceipts"));
        let review = review(dir.path());
        let operation = uuid::Uuid::new_v4();
        store.admit(&review, operation).unwrap();
        assert_eq!(store.admit(&review, operation), Err(ReceiptError::InvalidTransition));
        assert_eq!(store.complete(operation, &evidence()), Err(ReceiptError::InvalidTransition));
        store.mark_execution_possible(operation).unwrap();
        let summary = store.complete(operation, &evidence()).unwrap();
        assert_eq!(summary.committed_thumbnails, 2);

        let bytes = std::fs::read(dir.path().join("FaceScanReceipts/operations.json")).unwrap();
        let outer: Value = serde_json::from_slice(&bytes).unwrap();
        let keys: Vec<&String> = outer.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["payload", "sha256"]);
        let payload = crate::swift_codable::base64_decode(outer["payload"].as_str().unwrap()).unwrap();
        assert_eq!(hex(&Sha256::digest(&payload)), outer["sha256"]);
        let archive: Value = serde_json::from_slice(&payload).unwrap();
        let receipt = &archive["receipts"][0];
        assert_eq!(receipt["operationID"], swift_uuid(operation));
        assert_eq!(receipt["phase"], "completed");
        assert_eq!(receipt["completion"]["outcome"], "verified");
        assert_eq!(receipt["completion"]["committedThumbnailIDs"].as_array().unwrap().len(), 2);
        assert_eq!(receipt["completion"]["documents"].as_array().unwrap().len(), 1);
        assert!(receipt["completion"].get("reset").is_none());
        assert_eq!(store.receipts().unwrap().len(), 1);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("FaceScanReceipts/operations.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
    }

    #[test]
    fn a_tampered_archive_is_left_alone() {
        let dir = crate::test_support::TempDir::new("face_scan_review");
        let receipts = dir.path().join("FaceScanReceipts");
        let store = ReceiptStore::at(receipts.clone());
        store.admit(&review(dir.path()), uuid::Uuid::new_v4()).unwrap();
        let path = receipts.join("operations.json");
        let mut outer: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        outer["sha256"] = json!("0".repeat(64));
        let tampered = serde_json::to_vec(&outer).unwrap();
        std::fs::write(&path, &tampered).unwrap();
        assert_eq!(store.admit(&review(dir.path()), uuid::Uuid::new_v4()), Err(ReceiptError::InvalidStorage));
        assert_eq!(std::fs::read(&path).unwrap(), tampered);
    }

    #[test]
    fn preparing_needs_an_authorized_folder() {
        let dir = crate::test_support::TempDir::new("face_scan_review");
        std::fs::write(dir.path().join("a.jpg"), b"x").unwrap();
        // No authorization record: local automation was never turned on.
        let none = McpAuthorizationConfig::default();
        assert_eq!(
            capture(&none, dir.path(), false, false).unwrap_err(),
            PrepareError::Authorization(AuthorizationError::Disabled)
        );
    }

    #[test]
    fn inventory_is_exact_and_detects_changes() {
        let dir = crate::test_support::TempDir::new("face_scan_review");
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("b.jpg"), b"x").unwrap();
        std::fs::write(root.join("a.ARW"), b"x").unwrap();
        std::fs::write(root.join("notes.txt"), b"x").unwrap();
        std::fs::write(root.join(".hidden.jpg"), b"x").unwrap();
        std::fs::create_dir(root.join("sub.jpg")).unwrap();
        let config = McpAuthorizationConfig::from_bytes(Some(crate::mcp_authorization::test_record(true, false, &[&root])));
        let prepared = capture(&config, &root, false, true).unwrap();
        let names: Vec<&str> = prepared.images.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["a.ARW", "b.jpg"]);
        assert!(prepared.snapshot_revision.starts_with("sha256:"));
        assert_eq!(prepared.snapshot_revision.len(), 7 + 64);

        let again = capture(&config, &root, false, true).unwrap();
        assert!(check_unchanged(&prepared, &again).is_ok());

        std::fs::write(root.join("c.jpg"), b"x").unwrap();
        let changed = capture(&config, &root, false, true).unwrap();
        assert_eq!(check_unchanged(&prepared, &changed), Err(PrepareError::StaleSnapshot));

        std::fs::write(root.join(".d.jpg.icloud"), b"x").unwrap();
        assert_eq!(capture(&config, &root, false, true).unwrap_err(), PrepareError::InvalidInventory);
    }
}
