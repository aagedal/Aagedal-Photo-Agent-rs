//! Upload of a verified staged batch: SwiftUI's `VerifiedDeliveryUploadCoordinator` over a
//! transport trait.
//!
//! Each file is re-hashed immediately before transfer and refused if it changed since staging.
//! After the protocol acknowledges a transfer the remote file is optionally observed: a size
//! mismatch fails the item, "missing" is recorded as sent but not visible (write-only drop boxes
//! and hot folders). File-level failures let the batch continue; server-level failures stop it.
//! A resume checkpoint marks already-delivered items so they are never sent twice.
//!
//! The production transport uploads with the app's existing curl uploader to the profile's
//! connection; tests use [`tests::FakeTransport`] and never touch the network.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow, bail};

use crate::delivery_journal::{
    CheckpointItem, FileEvidence, RemoteConfirmation, RemoteStatPolicy, UploadCheckpoint,
    VerifiedArtifact, CHECKPOINT_SCHEMA,
};
use crate::delivery_plan::{DeliveryPlan, sha256_file};
use crate::swift_codable::parse_iso8601;

/// `DeliveryUploadFailureCode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadFailureCode {
    LocalArtifactInspectionFailed,
    LocalArtifactChanged,
    UploadRejected,
    /// Declared by SwiftUI, which never reports it either (a missing file is a confirmation).
    #[allow(dead_code)]
    RemoteFileMissing,
    RemoteByteCountMismatch,
    ConnectionUnavailable,
    LoginDenied,
    AccessDenied,
    ServerUnreachable,
    FtpsUnsupported,
    CertificateUntrusted,
    SecureConnectionFailed,
    TimedOut,
}

impl UploadFailureCode {
    /// Every remaining file would fail the same way, so the batch stops.
    pub fn is_server_level(self) -> bool {
        matches!(
            self,
            Self::ConnectionUnavailable
                | Self::LoginDenied
                | Self::AccessDenied
                | Self::ServerUnreachable
                | Self::FtpsUnsupported
                | Self::CertificateUntrusted
                | Self::SecureConnectionFailed
        )
    }

    /// `userMessage` (FTPFailureCategory texts for transfer categories).
    pub fn user_message(self) -> &'static str {
        match self {
            Self::LocalArtifactInspectionFailed => crate::tr!("The staged file could not be read."),
            Self::LocalArtifactChanged => crate::tr!("The staged file changed after verification."),
            Self::UploadRejected => crate::tr!("The server did not accept the file."),
            Self::RemoteFileMissing => crate::tr!("The file was not visible on the server after upload."),
            Self::RemoteByteCountMismatch => {
                crate::tr!("The file size on the server doesn't match the delivered file.")
            }
            Self::ConnectionUnavailable => {
                crate::tr!("The saved delivery connection or its password is unavailable.")
            }
            Self::LoginDenied => crate::tr!("Login denied — check the user name and password."),
            Self::AccessDenied => {
                crate::tr!("The server denied access to the remote folder — check the folder and its permissions.")
            }
            Self::ServerUnreachable => {
                crate::tr!("The server couldn't be reached — check the host, port and network.")
            }
            Self::FtpsUnsupported => {
                crate::tr!("The server doesn't support FTPS — edit the server to use plain FTP or a different port.")
            }
            Self::CertificateUntrusted => crate::tr!("The server's certificate isn't trusted."),
            Self::SecureConnectionFailed => crate::tr!("The secure (TLS) connection to the server failed."),
            Self::TimedOut => crate::tr!("The transfer stalled and timed out."),
        }
    }

    /// Fixed category for a curl error text; unknown errors are file-level rejections.
    pub fn from_transport_text(text: &str) -> Self {
        let t = text.to_ascii_lowercase();
        if t.contains("login denied") || t.contains("530") || t.contains("authentication") {
            Self::LoginDenied
        } else if t.contains("access denied") || t.contains("permission denied") {
            Self::AccessDenied
        } else if t.contains("could not resolve")
            || t.contains("couldn't connect")
            || t.contains("failed to connect")
            || t.contains("connection refused")
        {
            Self::ServerUnreachable
        } else if t.contains("ssl certificate") || t.contains("certificate") {
            Self::CertificateUntrusted
        } else if t.contains("auth tls") || t.contains("requested ssl level failed") {
            Self::FtpsUnsupported
        } else if t.contains("ssl") || t.contains("tls") {
            Self::SecureConnectionFailed
        } else if t.contains("timed out") || t.contains("timeout") {
            Self::TimedOut
        } else {
            Self::UploadRejected
        }
    }
}

/// How a transfer ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferError {
    Cancelled,
    Failed(UploadFailureCode),
}

/// `DeliveryRemoteStatObservation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteObservation {
    Unavailable,
    Missing,
    Exists(Option<i64>),
}

/// One transfer (`DeliveryUploadTransfer`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer<'a> {
    pub connection_identifier: &'a str,
    pub remote_directory: &'a str,
    pub output_filename: &'a str,
    pub local_path: &'a Path,
    pub expected_byte_count: i64,
    pub expected_sha256: &'a str,
}

pub trait DeliveryTransport: Send + Sync {
    fn upload(&self, transfer: &Transfer<'_>, cancel: &AtomicBool) -> Result<(), TransferError>;
    /// `None` when the transport cannot observe remote files.
    fn remote_stat(&self, transfer: &Transfer<'_>) -> Option<RemoteObservation>;
}

/// `DeliveryUploadItemStage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadItemStage {
    Queued,
    Uploading,
    RemoteConfirming,
    Sent,
    Failed,
    Cancelled,
}

/// `DeliveryUploadItemResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadItemResult {
    pub item_index: usize,
    pub stage_input_fingerprint: String,
    pub stage: UploadItemStage,
    pub local_evidence: Option<FileEvidence>,
    /// ISO 8601 protocol acknowledgement time.
    pub acknowledged_at: Option<String>,
    pub remote_confirmation: RemoteConfirmation,
    pub failure: Option<UploadFailureCode>,
    pub voice_memo_local_evidence: Option<FileEvidence>,
    pub voice_memo_acknowledged_at: Option<String>,
    pub voice_memo_remote_confirmation: Option<RemoteConfirmation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadBatchStatus {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadBatchResult {
    pub batch_identifier: String,
    pub status: UploadBatchStatus,
    pub items: Vec<UploadItemResult>,
    pub checkpoint: UploadCheckpoint,
}

/// `DeliveryWorkflowJournal.checkpoint`: every delivered item (not just a prefix), in order.
pub fn checkpoint(plan_fingerprint: &str, batch: &str, items: &[UploadItemResult]) -> UploadCheckpoint {
    let mut sorted: Vec<&UploadItemResult> = items.iter().collect();
    sorted.sort_by_key(|i| i.item_index);
    let completed = sorted
        .into_iter()
        .filter_map(|item| {
            if item.stage != UploadItemStage::Sent {
                return None;
            }
            let evidence = item.local_evidence.clone()?;
            let acknowledged = item.acknowledged_at.clone()?;
            if item.voice_memo_local_evidence.is_some()
                && (item.voice_memo_acknowledged_at.is_none()
                    || item.voice_memo_remote_confirmation.is_none())
            {
                return None;
            }
            let memo = item.voice_memo_local_evidence.is_some();
            Some(CheckpointItem {
                item_index: item.item_index,
                stage_input_fingerprint: item.stage_input_fingerprint.clone(),
                local_evidence: evidence,
                upload_acknowledged_at: acknowledged,
                remote_confirmation: item.remote_confirmation.clone(),
                voice_memo_local_evidence: item.voice_memo_local_evidence.clone(),
                voice_memo_upload_acknowledged_at: memo
                    .then(|| item.voice_memo_acknowledged_at.clone())
                    .flatten(),
                voice_memo_remote_confirmation: memo
                    .then(|| item.voice_memo_remote_confirmation.clone())
                    .flatten(),
            })
        })
        .collect();
    UploadCheckpoint {
        schema_version: CHECKPOINT_SCHEMA,
        plan_fingerprint: plan_fingerprint.to_string(),
        staging_batch_identifier: batch.to_ascii_uppercase(),
        items: completed,
    }
}

fn successful_confirmation(c: &RemoteConfirmation) -> bool {
    !matches!(c, RemoteConfirmation::SizeMismatch { .. })
}

fn coherent_timestamp(c: &RemoteConfirmation, acknowledged: &str) -> bool {
    match c.checked_at() {
        None => true,
        Some(t) => parse_iso8601(t) >= parse_iso8601(acknowledged),
    }
}

fn inspect(path: &Path) -> Result<FileEvidence> {
    let (sha256, len) = sha256_file(path)?;
    Ok(FileEvidence {
        sha256,
        byte_count: len as i64,
    })
}

enum FileStep {
    Delivered,
    Cancelled,
    Failed(UploadFailureCode),
}

/// `VerifiedDeliveryUploadCoordinator.upload`.
#[allow(clippy::too_many_arguments)]
pub fn upload(
    plan: &DeliveryPlan,
    expected_fingerprint: &str,
    batch_identifier: &str,
    artifacts: &[VerifiedArtifact],
    remote_stat_policy: RemoteStatPolicy,
    resume: Option<&UploadCheckpoint>,
    transport: &dyn DeliveryTransport,
    cancel: &AtomicBool,
    now: &dyn Fn() -> String,
    progress: &mut dyn FnMut(Option<usize>, &[UploadItemResult]),
) -> Result<UploadBatchResult> {
    plan.validate_frozen()
        .map_err(|_| anyhow!(crate::tr!("The frozen delivery plan is invalid or has been modified.")))?;
    if plan.fingerprint != expected_fingerprint {
        bail!(crate::tr!("The delivery plan changed after confirmation."));
    }
    if artifacts.len() != plan.items.len() {
        bail!("The staged batch does not match the delivery plan.");
    }
    let mut results = Vec::with_capacity(plan.items.len());
    for item in &plan.items {
        let artifact = &artifacts[item.item_index];
        if artifact.item_index != item.item_index {
            bail!("The staged batch does not match the delivery plan.");
        }
        let image = inspect(&artifact.local_path).ok();
        let memo = artifact
            .voice_memo
            .as_ref()
            .and_then(|m| inspect(&m.local_path).ok());
        results.push(UploadItemResult {
            item_index: item.item_index,
            stage_input_fingerprint: item.stage_input_fingerprint.clone(),
            stage: UploadItemStage::Queued,
            local_evidence: image,
            acknowledged_at: None,
            remote_confirmation: RemoteConfirmation::NotRequested,
            failure: None,
            voice_memo_local_evidence: memo.clone(),
            voice_memo_acknowledged_at: None,
            voice_memo_remote_confirmation: memo.map(|_| RemoteConfirmation::NotRequested),
        });
    }
    if let Some(saved) = resume {
        apply_checkpoint(saved, plan, batch_identifier, &mut results)?;
    }
    let finish = |status, results: Vec<UploadItemResult>| UploadBatchResult {
        batch_identifier: batch_identifier.to_ascii_uppercase(),
        status,
        checkpoint: checkpoint(&plan.fingerprint, batch_identifier, &results),
        items: results,
    };
    progress(None, &results);

    let cancel_queued = |results: &mut Vec<UploadItemResult>| {
        for r in results.iter_mut() {
            if r.stage == UploadItemStage::Queued {
                r.stage = UploadItemStage::Cancelled;
            }
        }
    };
    let mut any_failed = false;
    for item in &plan.items {
        let index = item.item_index;
        if results[index].stage == UploadItemStage::Sent {
            continue;
        }
        let stopped = |any_failed: bool| {
            if any_failed {
                UploadBatchStatus::Failed
            } else {
                UploadBatchStatus::Cancelled
            }
        };
        if cancel.load(Ordering::SeqCst) {
            cancel_queued(&mut results);
            progress(None, &results);
            return Ok(finish(stopped(any_failed), results));
        }
        let artifact = &artifacts[index];

        let files: Vec<(bool, &Path, &str, i64, &str)> = std::iter::once((
            false,
            artifact.local_path.as_path(),
            item.output_filename.as_str(),
            artifact.expected_byte_count,
            artifact.expected_sha256.as_str(),
        ))
        .chain(artifact.voice_memo.as_ref().map(|m| {
            (
                true,
                m.local_path.as_path(),
                m.output_filename.as_str(),
                m.expected_byte_count,
                m.expected_sha256.as_str(),
            )
        }))
        .collect();

        let mut item_failed = false;
        for (is_memo, local, filename, expected_len, expected_sha) in files {
            if is_memo && cancel.load(Ordering::SeqCst) {
                results[index].stage = UploadItemStage::Cancelled;
                cancel_queued(&mut results);
                progress(Some(index), &results);
                return Ok(finish(stopped(any_failed), results));
            }
            let original = if is_memo {
                results[index].voice_memo_local_evidence.clone()
            } else {
                results[index].local_evidence.clone()
            };
            let fresh = match inspect(local) {
                Ok(e) => e,
                Err(_) => {
                    any_failed = true;
                    item_failed = true;
                    if mark_failed(&mut results, index, UploadFailureCode::LocalArtifactInspectionFailed, progress) {
                        return Ok(finish(UploadBatchStatus::Failed, results));
                    }
                    break;
                }
            };
            if Some(&fresh) != original.as_ref()
                || fresh.byte_count != expected_len
                || fresh.sha256 != expected_sha
            {
                any_failed = true;
                item_failed = true;
                if mark_failed(&mut results, index, UploadFailureCode::LocalArtifactChanged, progress) {
                    return Ok(finish(UploadBatchStatus::Failed, results));
                }
                break;
            }
            let transfer = Transfer {
                connection_identifier: &plan.destination.connection_identifier,
                remote_directory: &plan.destination.resolved_remote_path,
                output_filename: filename,
                local_path: local,
                expected_byte_count: fresh.byte_count,
                expected_sha256: &fresh.sha256,
            };
            match deliver_file(&transfer, index, is_memo, remote_stat_policy, transport, cancel, now, &mut results, progress) {
                FileStep::Delivered => {}
                FileStep::Cancelled => {
                    results[index].stage = UploadItemStage::Cancelled;
                    cancel_queued(&mut results);
                    progress(Some(index), &results);
                    return Ok(finish(stopped(any_failed), results));
                }
                FileStep::Failed(code) => {
                    any_failed = true;
                    item_failed = true;
                    if mark_failed(&mut results, index, code, progress) {
                        return Ok(finish(UploadBatchStatus::Failed, results));
                    }
                    break;
                }
            }
        }
        if !item_failed {
            results[index].stage = UploadItemStage::Sent;
            progress(Some(index), &results);
        }
    }
    let status = if any_failed {
        UploadBatchStatus::Failed
    } else {
        UploadBatchStatus::Completed
    };
    Ok(finish(status, results))
}

/// Marks an item failed; true when the batch must stop here.
fn mark_failed(
    results: &mut [UploadItemResult],
    index: usize,
    code: UploadFailureCode,
    progress: &mut dyn FnMut(Option<usize>, &[UploadItemResult]),
) -> bool {
    results[index].stage = UploadItemStage::Failed;
    results[index].failure = Some(code);
    progress(Some(index), results);
    code.is_server_level()
}

#[allow(clippy::too_many_arguments)]
fn deliver_file(
    transfer: &Transfer<'_>,
    index: usize,
    is_memo: bool,
    policy: RemoteStatPolicy,
    transport: &dyn DeliveryTransport,
    cancel: &AtomicBool,
    now: &dyn Fn() -> String,
    results: &mut Vec<UploadItemResult>,
    progress: &mut dyn FnMut(Option<usize>, &[UploadItemResult]),
) -> FileStep {
    results[index].stage = UploadItemStage::Uploading;
    progress(Some(index), results);
    match transport.upload(transfer, cancel) {
        Ok(()) => {}
        Err(TransferError::Cancelled) => return FileStep::Cancelled,
        Err(TransferError::Failed(code)) => return FileStep::Failed(code),
    }
    let acknowledged = now();
    if is_memo {
        results[index].voice_memo_acknowledged_at = Some(acknowledged);
    } else {
        results[index].acknowledged_at = Some(acknowledged);
    }
    if policy != RemoteStatPolicy::AttemptIfAvailable {
        return FileStep::Delivered;
    }
    results[index].stage = UploadItemStage::RemoteConfirming;
    progress(Some(index), results);
    let checked_at = now();
    let observation = transport
        .remote_stat(transfer)
        .unwrap_or(RemoteObservation::Unavailable);
    let mut failure = None;
    let confirmation = match observation {
        RemoteObservation::Unavailable => RemoteConfirmation::Unavailable {
            checked_at: Some(checked_at),
        },
        RemoteObservation::Missing => RemoteConfirmation::Missing { checked_at },
        RemoteObservation::Exists(None) => RemoteConfirmation::ExistsSizeUnknown { checked_at },
        RemoteObservation::Exists(Some(observed)) if observed == transfer.expected_byte_count => {
            RemoteConfirmation::SizeMatches {
                checked_at,
                observed_byte_count: observed,
            }
        }
        RemoteObservation::Exists(Some(observed)) => {
            failure = Some(UploadFailureCode::RemoteByteCountMismatch);
            RemoteConfirmation::SizeMismatch {
                checked_at,
                observed_byte_count: observed,
            }
        }
    };
    if is_memo {
        results[index].voice_memo_remote_confirmation = Some(confirmation);
    } else {
        results[index].remote_confirmation = confirmation;
    }
    match failure {
        Some(code) => FileStep::Failed(code),
        None => FileStep::Delivered,
    }
}

/// `applyResumeCheckpoint`: delivered items become `sent` again, but only when their evidence
/// is exactly the current staged bytes.
fn apply_checkpoint(
    saved: &UploadCheckpoint,
    plan: &DeliveryPlan,
    batch: &str,
    results: &mut [UploadItemResult],
) -> Result<()> {
    if saved.schema_version != CHECKPOINT_SCHEMA {
        bail!("The upload resume checkpoint is invalid.");
    }
    if saved.plan_fingerprint != plan.fingerprint
        || !saved.staging_batch_identifier.eq_ignore_ascii_case(batch)
    {
        bail!("The upload resume checkpoint belongs to a different batch.");
    }
    let ordered = saved.items.windows(2).all(|w| w[0].item_index < w[1].item_index);
    if !ordered || saved.items.iter().any(|i| i.item_index >= results.len()) {
        bail!("The upload resume checkpoint is invalid.");
    }
    for item in &saved.items {
        let current = &mut results[item.item_index];
        let memo_ok = match &current.voice_memo_local_evidence {
            Some(expected) => {
                item.voice_memo_local_evidence.as_ref() == Some(expected)
                    && item.voice_memo_upload_acknowledged_at.is_some()
                    && item.voice_memo_remote_confirmation.as_ref().is_some_and(|c| {
                        successful_confirmation(c)
                            && coherent_timestamp(c, item.voice_memo_upload_acknowledged_at.as_deref().unwrap_or(""))
                    })
            }
            None => {
                item.voice_memo_local_evidence.is_none()
                    && item.voice_memo_upload_acknowledged_at.is_none()
                    && item.voice_memo_remote_confirmation.is_none()
            }
        };
        if item.stage_input_fingerprint != current.stage_input_fingerprint
            || current.local_evidence.as_ref() != Some(&item.local_evidence)
            || !successful_confirmation(&item.remote_confirmation)
            || !coherent_timestamp(&item.remote_confirmation, &item.upload_acknowledged_at)
            || !memo_ok
        {
            bail!("The upload resume checkpoint no longer matches the staged files.");
        }
        current.stage = UploadItemStage::Sent;
        current.acknowledged_at = Some(item.upload_acknowledged_at.clone());
        current.remote_confirmation = item.remote_confirmation.clone();
        current.voice_memo_acknowledged_at = item.voice_memo_upload_acknowledged_at.clone();
        if item.voice_memo_remote_confirmation.is_some() {
            current.voice_memo_remote_confirmation = item.voice_memo_remote_confirmation.clone();
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Production transport
// ---------------------------------------------------------------------------------------------

/// Uploads with `upload::upload_file_to_destination_cancellable` to the connection's host and
/// the plan's resolved remote directory.
pub struct CurlTransport {
    /// The connection as an upload destination (`target` = `host[:port]/<any path>`).
    pub destination: crate::upload::UploadDestination,
}

impl CurlTransport {
    /// The destination with its path replaced by `remote_directory`.
    pub fn destination_for(&self, remote_directory: &str) -> crate::upload::UploadDestination {
        let mut dest = self.destination.clone();
        let target = dest.target.trim();
        let host = target.split('/').next().unwrap_or(target);
        dest.target = format!("{host}{remote_directory}");
        dest
    }
}

impl DeliveryTransport for CurlTransport {
    fn upload(&self, transfer: &Transfer<'_>, cancel: &AtomicBool) -> Result<(), TransferError> {
        if self.destination.target.trim().is_empty() {
            return Err(TransferError::Failed(UploadFailureCode::ConnectionUnavailable));
        }
        let dest = self.destination_for(transfer.remote_directory);
        match crate::upload::upload_file_to_destination_cancellable(transfer.local_path, &dest, cancel) {
            Ok(_) => Ok(()),
            Err(_) if cancel.load(Ordering::SeqCst) => Err(TransferError::Cancelled),
            Err(err) => Err(TransferError::Failed(UploadFailureCode::from_transport_text(
                &err.to_string(),
            ))),
        }
    }

    fn remote_stat(&self, transfer: &Transfer<'_>) -> Option<RemoteObservation> {
        let dest = self.destination_for(transfer.remote_directory);
        let never = AtomicBool::new(false);
        Some(
            match crate::upload::remote_file_size(transfer.output_filename, &dest, &never) {
                Ok(None) => RemoteObservation::Missing,
                Ok(Some(size)) => RemoteObservation::Exists(size),
                Err(_) => RemoteObservation::Unavailable,
            },
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// An in-process "server": a map of remote paths to bytes, with scripted failures.
    #[derive(Default)]
    pub struct FakeTransport {
        pub files: Mutex<HashMap<String, Vec<u8>>>,
        pub fail: Mutex<HashMap<String, UploadFailureCode>>,
        pub stat: Option<fn(i64) -> RemoteObservation>,
        pub uploads: Mutex<Vec<String>>,
    }

    impl DeliveryTransport for FakeTransport {
        fn upload(&self, transfer: &Transfer<'_>, cancel: &AtomicBool) -> Result<(), TransferError> {
            if cancel.load(Ordering::SeqCst) {
                return Err(TransferError::Cancelled);
            }
            let remote = format!("{}/{}", transfer.remote_directory, transfer.output_filename);
            self.uploads.lock().unwrap().push(remote.clone());
            if let Some(code) = self.fail.lock().unwrap().get(&remote) {
                return Err(TransferError::Failed(*code));
            }
            let bytes = std::fs::read(transfer.local_path).map_err(|_| TransferError::Failed(UploadFailureCode::UploadRejected))?;
            self.files.lock().unwrap().insert(remote, bytes);
            Ok(())
        }

        fn remote_stat(&self, transfer: &Transfer<'_>) -> Option<RemoteObservation> {
            let stat = self.stat?;
            let remote = format!("{}/{}", transfer.remote_directory, transfer.output_filename);
            let len = self.files.lock().unwrap().get(&remote).map(|b| b.len() as i64);
            Some(match len {
                Some(len) => stat(len),
                None => RemoteObservation::Missing,
            })
        }
    }

    #[test]
    fn transport_text_maps_to_fixed_categories() {
        assert_eq!(
            UploadFailureCode::from_transport_text("curl: (67) Access denied: 530"),
            UploadFailureCode::LoginDenied
        );
        assert_eq!(
            UploadFailureCode::from_transport_text("curl: (7) Failed to connect to host"),
            UploadFailureCode::ServerUnreachable
        );
        assert_eq!(
            UploadFailureCode::from_transport_text("curl: (28) Operation timed out"),
            UploadFailureCode::TimedOut
        );
        assert_eq!(
            UploadFailureCode::from_transport_text("curl: (25) Upload failed"),
            UploadFailureCode::UploadRejected
        );
        assert!(UploadFailureCode::LoginDenied.is_server_level());
        assert!(!UploadFailureCode::TimedOut.is_server_level());
    }
}
