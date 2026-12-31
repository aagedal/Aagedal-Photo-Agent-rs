//! The staged-delivery journal shared with SwiftUI (Services/DeliveryWorkflowRegistry.swift and
//! the manifest and staging-evidence documents of Services/DeliveryWorkflowCoordinator.swift).
//!
//! Layout, identical in both apps:
//! `<Application Support>/Aagedal Photo Agent/Delivery Workflows/<lowercase UUID>/`
//! - `plan.json`: the immutable frozen plan (`delivery_plan`), never overwritten;
//! - `manifest.json` (+ `.backup`): stage, upload checkpoint and receipt identity, written
//!   through the atomic JSON store;
//! - `staging-evidence.json` (+ `.backup`): the verified staging batch;
//! - `staging/deadline-<lowercase batch UUID>/`: the staged files themselves.
//!
//! Creating the workflow directory (without intermediate directories) is the cross-process
//! claim. Loading re-validates every cross-document identity and re-hashes every retained staged
//! file, and the catalog fails closed when any entry is unsafe or invalid, exactly as SwiftUI's
//! Activity view does.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::atomic_json_store::{AtomicJsonStore, AtomicLoad};
use crate::delivery_plan::{
    DeliveryPlan, NewerSchema, applicable_fields, canonical_path, fingerprint_value, is_sha256,
    sha256_file,
};
use crate::swift_codable::{file_url_from_path, parse_iso8601, path_from_file_url};

pub const MANIFEST_SCHEMA: i64 = 1;
pub const CHECKPOINT_SCHEMA: i64 = 1;
pub const EVIDENCE_SCHEMA: i64 = 1;

const PLAN_FILE: &str = "plan.json";
const MANIFEST_FILE: &str = "manifest.json";
const EVIDENCE_FILE: &str = "staging-evidence.json";
const STAGING_DIR: &str = "staging";

// ---------------------------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------------------------

/// `DeliveryWorkflowStage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    #[serde(rename = "queued")]
    Queued,
    #[serde(rename = "staging")]
    Staging,
    #[serde(rename = "writing")]
    Writing,
    #[serde(rename = "verifying")]
    Verifying,
    #[serde(rename = "preservation-verifying")]
    PreservationVerifying,
    #[serde(rename = "uploading")]
    Uploading,
    #[serde(rename = "remote-confirming")]
    RemoteConfirming,
    #[serde(rename = "recording-receipt")]
    RecordingReceipt,
    #[serde(rename = "sent")]
    Sent,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "cancelled")]
    Cancelled,
}

impl Stage {
    /// `DeliveryWorkflowActivitySummary.stageTitle`.
    pub fn title(self) -> &'static str {
        match self {
            Self::Queued => crate::tr!("Queued"),
            Self::Staging => crate::tr!("Staging"),
            Self::Writing => crate::tr!("Writing metadata"),
            Self::Verifying => crate::tr!("Verifying metadata"),
            Self::PreservationVerifying => crate::tr!("Verifying preservation"),
            Self::Uploading => crate::tr!("Uploading"),
            Self::RemoteConfirming => crate::tr!("Confirming remote file"),
            Self::RecordingReceipt => crate::tr!("Recording receipt"),
            Self::Sent => crate::tr!("Sent"),
            Self::Failed => crate::tr!("Failed"),
            Self::Cancelled => crate::tr!("Cancelled"),
        }
    }

    fn is_pre_upload_staging(self) -> bool {
        matches!(
            self,
            Self::Staging | Self::Writing | Self::Verifying | Self::PreservationVerifying
        )
    }
}

/// `DeliveryWorkflowFailureCode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureCode {
    InvalidPlan,
    ProfileDrift,
    ManifestPersistenceFailed,
    StagingEvidencePersistenceFailed,
    StagingRefused,
    StagingFailed,
    UploadRefused,
    UploadFailed,
    ReceiptAssemblyFailed,
    ReceiptPersistenceFailed,
    ResumeEvidenceMismatch,
}

impl FailureCode {
    /// `DeliveryWorkflowActivitySummary.failureTitle`.
    pub fn title(self) -> &'static str {
        match self {
            Self::InvalidPlan => crate::tr!("Invalid frozen plan"),
            Self::ProfileDrift => crate::tr!("Profile changed"),
            Self::ManifestPersistenceFailed => crate::tr!("Progress recording failed"),
            Self::StagingEvidencePersistenceFailed => crate::tr!("Staging evidence recording failed"),
            Self::StagingRefused => crate::tr!("Staging refused"),
            Self::StagingFailed => crate::tr!("Staging failed"),
            Self::UploadRefused => crate::tr!("Upload refused"),
            Self::UploadFailed => crate::tr!("Upload failed"),
            Self::ReceiptAssemblyFailed => crate::tr!("Receipt creation failed"),
            Self::ReceiptPersistenceFailed => crate::tr!("Receipt recording failed"),
            Self::ResumeEvidenceMismatch => crate::tr!("Retained evidence mismatch"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteStatPolicy {
    NotRequested,
    AttemptIfAvailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagingEvidenceRef {
    pub batch_identifier: String,
    pub evidence_fingerprint: String,
    pub verified_item_count: usize,
}

/// `DeliveryUploadFileEvidence`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEvidence {
    pub sha256: String,
    pub byte_count: i64,
}

/// `DeliveryRemoteFileConfirmation` (dates are ISO 8601 strings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteConfirmation {
    NotRequested,
    Unavailable { checked_at: Option<String> },
    Missing { checked_at: String },
    ExistsSizeUnknown { checked_at: String },
    SizeMatches { checked_at: String, observed_byte_count: i64 },
    SizeMismatch { checked_at: String, observed_byte_count: i64 },
}

impl RemoteConfirmation {
    pub fn to_value(&self) -> Value {
        match self {
            Self::NotRequested => json!({"notRequested": {}}),
            Self::Unavailable { checked_at: None } => json!({"unavailable": {}}),
            Self::Unavailable { checked_at: Some(t) } => json!({"unavailable": {"checkedAt": t}}),
            Self::Missing { checked_at } => json!({"missing": {"checkedAt": checked_at}}),
            Self::ExistsSizeUnknown { checked_at } => {
                json!({"existsSizeUnknown": {"checkedAt": checked_at}})
            }
            Self::SizeMatches { checked_at, observed_byte_count } => json!({"sizeMatches": {
                "checkedAt": checked_at, "observedByteCount": observed_byte_count}}),
            Self::SizeMismatch { checked_at, observed_byte_count } => json!({"sizeMismatch": {
                "checkedAt": checked_at, "observedByteCount": observed_byte_count}}),
        }
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        let (tag, payload) = value.as_object()?.iter().next()?;
        let at = || payload.get("checkedAt").and_then(Value::as_str).map(str::to_string);
        let bytes = || payload.get("observedByteCount").and_then(Value::as_i64);
        Some(match tag.as_str() {
            "notRequested" => Self::NotRequested,
            "unavailable" => Self::Unavailable { checked_at: at() },
            "missing" => Self::Missing { checked_at: at()? },
            "existsSizeUnknown" => Self::ExistsSizeUnknown { checked_at: at()? },
            "sizeMatches" => Self::SizeMatches { checked_at: at()?, observed_byte_count: bytes()? },
            "sizeMismatch" => Self::SizeMismatch { checked_at: at()?, observed_byte_count: bytes()? },
            _ => return None,
        })
    }

    pub fn checked_at(&self) -> Option<&str> {
        match self {
            Self::NotRequested | Self::Unavailable { checked_at: None } => None,
            Self::Unavailable { checked_at: Some(t) }
            | Self::Missing { checked_at: t }
            | Self::ExistsSizeUnknown { checked_at: t }
            | Self::SizeMatches { checked_at: t, .. }
            | Self::SizeMismatch { checked_at: t, .. } => Some(t),
        }
    }
}

impl Serialize for RemoteConfirmation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RemoteConfirmation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(&value).ok_or_else(|| D::Error::custom("invalid remote confirmation"))
    }
}

/// `DeliveryUploadCheckpointItem`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointItem {
    pub item_index: usize,
    pub stage_input_fingerprint: String,
    pub local_evidence: FileEvidence,
    pub upload_acknowledged_at: String,
    pub remote_confirmation: RemoteConfirmation,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub voice_memo_local_evidence: Option<FileEvidence>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub voice_memo_upload_acknowledged_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub voice_memo_remote_confirmation: Option<RemoteConfirmation>,
}

/// `DeliveryUploadCheckpoint`: every delivered item, in plan order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadCheckpoint {
    pub schema_version: i64,
    pub plan_fingerprint: String,
    pub staging_batch_identifier: String,
    pub items: Vec<CheckpointItem>,
}

/// `DeliveryWorkflowManifest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema_version: i64,
    pub workflow_identifier: String,
    pub plan_fingerprint: String,
    pub profile_identifier: String,
    pub item_count: usize,
    pub started_at: String,
    pub updated_at: String,
    pub stage: Stage,
    pub remote_stat_policy: RemoteStatPolicy,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub staging_evidence: Option<StagingEvidenceRef>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub upload_checkpoint: Option<UploadCheckpoint>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pending_receipt_identifier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pending_receipt_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub completed_receipt_identifier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub failure_code: Option<FailureCode>,
}

fn date(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    parse_iso8601(text)
}

fn coherent_memo(item: &CheckpointItem) -> bool {
    match (
        &item.voice_memo_local_evidence,
        &item.voice_memo_upload_acknowledged_at,
        &item.voice_memo_remote_confirmation,
    ) {
        (None, None, None) => true,
        (Some(evidence), Some(acknowledged), Some(confirmation)) => {
            if !is_sha256(&evidence.sha256) || evidence.byte_count < 0 {
                return false;
            }
            let after = |t: &str| date(t) >= date(acknowledged);
            match confirmation {
                RemoteConfirmation::NotRequested => true,
                RemoteConfirmation::Unavailable { checked_at: Some(t) }
                | RemoteConfirmation::ExistsSizeUnknown { checked_at: t }
                | RemoteConfirmation::Missing { checked_at: t } => after(t),
                RemoteConfirmation::SizeMatches { checked_at, observed_byte_count } => {
                    after(checked_at) && *observed_byte_count == evidence.byte_count
                }
                RemoteConfirmation::Unavailable { checked_at: None }
                | RemoteConfirmation::SizeMismatch { .. } => false,
            }
        }
        _ => false,
    }
}

impl Manifest {
    pub fn new(
        workflow_identifier: &str,
        plan: &DeliveryPlan,
        started_at: &str,
        remote_stat_policy: RemoteStatPolicy,
    ) -> Self {
        Self {
            schema_version: MANIFEST_SCHEMA,
            workflow_identifier: workflow_identifier.to_ascii_uppercase(),
            plan_fingerprint: plan.fingerprint.clone(),
            profile_identifier: plan.profile_id().to_ascii_uppercase(),
            item_count: plan.items.len(),
            started_at: started_at.to_string(),
            updated_at: started_at.to_string(),
            stage: Stage::Queued,
            remote_stat_policy,
            staging_evidence: None,
            upload_checkpoint: None,
            pending_receipt_identifier: None,
            pending_receipt_fingerprint: None,
            completed_receipt_identifier: None,
            failure_code: None,
        }
    }

    /// `validateForPersistence`.
    pub fn validate(&self) -> Result<()> {
        let invalid = || anyhow!(crate::tr!("The stored delivery workflow state is invalid."));
        let (Some(started), Some(updated)) = (date(&self.started_at), date(&self.updated_at)) else {
            return Err(invalid());
        };
        if self.schema_version != MANIFEST_SCHEMA
            || !is_sha256(&self.plan_fingerprint)
            || self.item_count == 0
            || started > updated
        {
            return Err(invalid());
        }
        if let Some(evidence) = &self.staging_evidence
            && (!is_sha256(&evidence.evidence_fingerprint)
                || evidence.verified_item_count != self.item_count)
        {
            return Err(invalid());
        }
        if let Some(checkpoint) = &self.upload_checkpoint {
            let batch = self.staging_evidence.as_ref().map(|e| &e.batch_identifier);
            if batch.is_none()
                || checkpoint.schema_version != CHECKPOINT_SCHEMA
                || checkpoint.plan_fingerprint != self.plan_fingerprint
                || !batch.is_some_and(|b| b.eq_ignore_ascii_case(&checkpoint.staging_batch_identifier))
                || checkpoint.items.len() > self.item_count
            {
                return Err(invalid());
            }
            let mut previous: Option<usize> = None;
            for item in &checkpoint.items {
                if previous.is_some_and(|p| item.item_index <= p)
                    || item.item_index >= self.item_count
                    || !is_sha256(&item.stage_input_fingerprint)
                    || !is_sha256(&item.local_evidence.sha256)
                    || item.local_evidence.byte_count < 0
                    || !coherent_memo(item)
                {
                    return Err(invalid());
                }
                previous = Some(item.item_index);
            }
        }
        if self.pending_receipt_identifier.is_some() != self.pending_receipt_fingerprint.is_some()
            || self
                .pending_receipt_fingerprint
                .as_deref()
                .is_some_and(|f| !is_sha256(f))
        {
            return Err(invalid());
        }
        let sent_ok = if self.stage == Stage::Sent {
            self.completed_receipt_identifier.is_some() && self.failure_code.is_none()
        } else {
            self.completed_receipt_identifier.is_none()
        };
        if !sent_ok {
            return Err(invalid());
        }
        if (self.stage == Stage::Failed) != self.failure_code.is_some() {
            return Err(invalid());
        }
        Ok(())
    }

    /// Items delivered so far (`DeliveryWorkflowRegistry.summary`).
    pub fn completed_item_count(&self) -> usize {
        if self.stage == Stage::Sent {
            self.item_count
        } else {
            self.upload_checkpoint.as_ref().map_or(0, |c| c.items.len())
        }
    }
}

fn validate_manifest_value(value: &Value) -> Result<()> {
    let manifest: Manifest = serde_json::from_value(value.clone())?;
    manifest.validate()
}

fn reject_newer_checkpoint(value: &Value) -> Result<()> {
    if value
        .get("uploadCheckpoint")
        .and_then(|c| c.get("schemaVersion"))
        .and_then(Value::as_i64)
        .is_some_and(|v| v > CHECKPOINT_SCHEMA)
    {
        return Err(anyhow!(NewerSchema));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Staging evidence
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StagingItemStage {
    Pending,
    ValidatingSource,
    RenderingOrCopying,
    WritingMetadata,
    ReadingStagedBytes,
    VerifyingMetadata,
    VerifyingPreservation,
    CopyingVoiceMemo,
    Verified,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StagingFailureCode {
    SourceInspectionFailed,
    SourceDrift,
    RenderOrCopyFailed,
    MetadataWriteFailed,
    StagedBytesReadFailed,
    MetadataVerificationFailed,
    MetadataMismatch,
    MetadataPreservationMismatch,
    MetadataPreservationUnconfirmed,
    OutputExceedsMaximumByteCount,
    VoiceMemoCopyFailed,
    VoiceMemoVerificationFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagingItemFailure {
    pub code: StagingFailureCode,
    pub message: String,
}

/// `DeliveryRenderSettings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderSettingsDoc {
    pub format_identifier: String,
    pub color_space_identifier: String,
    pub pixel_width: i64,
    pub pixel_height: i64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bit_depth: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub quality: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub maximum_output_byte_count: Option<i64>,
}

/// `MetadataPreservationDomainResult`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreservationDomain {
    /// `exif`, `iptc`, `xmp` or `cameraRaw`.
    pub domain: String,
    /// `match`, `mismatch`, `unsupported` or `unknown`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source_identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub staged_identity: Option<String>,
}

pub const PRESERVATION_DOMAINS: [&str; 4] = ["exif", "iptc", "xmp", "cameraRaw"];

/// `MetadataPreservationVerificationReport`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreservationReport {
    pub source_format_identifier: String,
    pub staged_format_identifier: String,
    pub domains: Vec<PreservationDomain>,
    /// `C2PACarriageConsequence` raw value.
    pub c2pa_consequence: String,
}

impl PreservationReport {
    /// `isCoherentPreservationEvidence`.
    pub fn is_coherent(&self) -> bool {
        self.domains.iter().map(|d| d.domain.as_str()).eq(PRESERVATION_DOMAINS)
            && self.domains.iter().all(|d| match d.status.as_str() {
                "match" => match (&d.source_identity, &d.staged_identity) {
                    (Some(a), Some(b)) => a == b && is_sha256(a),
                    _ => false,
                },
                "unsupported" => d.source_identity.is_none() && d.staged_identity.is_none(),
                _ => false,
            })
    }
}

/// `DeliveryStagingItemResult`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagingItemResult {
    pub item_index: usize,
    pub stage_input_fingerprint: String,
    pub staged_relative_path: String,
    pub stage: StagingItemStage,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub staged_byte_count: Option<i64>,
    #[serde(rename = "stagedSHA256", skip_serializing_if = "Option::is_none", default)]
    pub staged_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub render_settings: Option<RenderSettingsDoc>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub metadata_preservation: Option<PreservationReport>,
    pub checked_fields: Vec<String>,
    pub mismatched_fields: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub failure: Option<StagingItemFailure>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub voice_memo_staged_relative_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub voice_memo_staged_byte_count: Option<i64>,
    #[serde(rename = "voiceMemoStagedSHA256", skip_serializing_if = "Option::is_none", default)]
    pub voice_memo_staged_sha256: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StagingBatchStatus {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupToken {
    #[serde(rename = "batchID")]
    pub batch_id: String,
    pub plan_fingerprint: String,
    #[serde(rename = "stagingRootURL")]
    pub staging_root_url: String,
    #[serde(rename = "stagingDirectoryURL")]
    pub staging_directory_url: String,
}

/// `DeliveryStagingBatchResult`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagingBatchResult {
    #[serde(rename = "batchID")]
    pub batch_id: String,
    pub plan_fingerprint: String,
    #[serde(rename = "stagingDirectoryURL")]
    pub staging_directory_url: String,
    pub required_bytes: i64,
    pub status: StagingBatchStatus,
    pub items: Vec<StagingItemResult>,
    pub cleanup_token: CleanupToken,
}

impl StagingBatchResult {
    pub fn verified_item_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.stage == StagingItemStage::Verified)
            .count()
    }

    pub fn directory(&self) -> Option<PathBuf> {
        path_from_file_url(&self.staging_directory_url)
    }
}

/// `DeliveryWorkflowStagingEvidenceDocument`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagingEvidenceDocument {
    pub schema_version: i64,
    pub workflow_identifier: String,
    pub plan_fingerprint: String,
    pub staging_result: StagingBatchResult,
}

impl StagingEvidenceDocument {
    pub fn validate(&self) -> Result<()> {
        let r = &self.staging_result;
        if self.schema_version != EVIDENCE_SCHEMA
            || r.status != StagingBatchStatus::Completed
            || r.plan_fingerprint != self.plan_fingerprint
            || r.cleanup_token.plan_fingerprint != self.plan_fingerprint
            || !r.cleanup_token.batch_id.eq_ignore_ascii_case(&r.batch_id)
            || r.items.is_empty()
            || r.items.iter().any(|i| i.stage != StagingItemStage::Verified)
        {
            bail!(crate::tr!("The stored delivery staging evidence is invalid."));
        }
        Ok(())
    }
}

fn validate_evidence_value(value: &Value) -> Result<()> {
    let document: StagingEvidenceDocument = serde_json::from_value(value.clone())?;
    document.validate()
}

/// `DeliveryWorkflowCoordinator.stagingEvidence(plan:result:)`'s fingerprint (also the
/// registry's): the verified facts of every staged item, ISO 8601 dates.
pub fn evidence_fingerprint(result: &StagingBatchResult) -> String {
    let items: Vec<Value> = result
        .items
        .iter()
        .map(|item| {
            let mut o = Map::new();
            o.insert("itemIndex".into(), json!(item.item_index));
            o.insert("stageInputFingerprint".into(), json!(item.stage_input_fingerprint));
            if let Some(count) = item.staged_byte_count {
                o.insert("stagedByteCount".into(), json!(count));
            }
            if let Some(sha) = &item.staged_sha256 {
                o.insert("stagedSHA256".into(), json!(sha));
            }
            if let Some(settings) = &item.render_settings {
                o.insert("renderSettings".into(), serde_json::to_value(settings).unwrap_or_default());
            }
            if let Some(report) = &item.metadata_preservation {
                o.insert(
                    "metadataPreservation".into(),
                    serde_json::to_value(report).unwrap_or_default(),
                );
            }
            o.insert("checkedFields".into(), json!(item.checked_fields));
            Value::Object(o)
        })
        .collect();
    fingerprint_value(&json!({
        "batchIdentifier": result.batch_id.to_ascii_uppercase(),
        "planFingerprint": result.plan_fingerprint,
        "requiredBytes": result.required_bytes,
        "items": items,
    }))
}

/// One staged file ready to upload (`DeliveryVerifiedStagedArtifact`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedArtifact {
    pub item_index: usize,
    pub stage_input_fingerprint: String,
    pub local_path: PathBuf,
    pub output_filename: String,
    pub expected_byte_count: i64,
    pub expected_sha256: String,
    pub render_settings: RenderSettingsDoc,
    pub voice_memo: Option<VerifiedVoiceMemo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedVoiceMemo {
    pub output_filename: String,
    pub local_path: PathBuf,
    pub expected_byte_count: i64,
    pub expected_sha256: String,
}

/// `DeliveryVerifiedStagedBatch.validated(plan:stagingResult:)`.
pub fn verified_artifacts(plan: &DeliveryPlan, result: &StagingBatchResult) -> Result<Vec<VerifiedArtifact>> {
    plan.validate_frozen()?;
    if result.plan_fingerprint != plan.fingerprint
        || result.status != StagingBatchStatus::Completed
        || result.items.len() != plan.items.len()
    {
        bail!("The staged batch does not belong to this plan.");
    }
    let directory = result
        .directory()
        .ok_or_else(|| anyhow!("The staged batch has no local directory."))?;
    let child = |name: &str| -> Result<PathBuf> {
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            bail!("A staged artifact path is unsafe.");
        }
        Ok(directory.join(name))
    };
    let mut artifacts = Vec::with_capacity(plan.items.len());
    for item in &plan.items {
        let staged = &result.items[item.item_index];
        let mismatch = || anyhow!("Staged item {} does not match its plan.", item.item_index + 1);
        let (Some(byte_count), Some(sha256), Some(settings), Some(report)) = (
            staged.staged_byte_count,
            staged.staged_sha256.as_ref(),
            staged.render_settings.as_ref(),
            staged.metadata_preservation.as_ref(),
        ) else {
            return Err(mismatch());
        };
        if staged.item_index != item.item_index
            || staged.stage != StagingItemStage::Verified
            || staged.stage_input_fingerprint != item.stage_input_fingerprint
            || staged.staged_relative_path != item.staged_relative_path
            || staged.checked_fields != applicable_fields(&item.resolved_metadata)
            || !staged.mismatched_fields.is_empty()
            || staged.failure.is_some()
            || byte_count < 0
            || !is_sha256(sha256)
            || !report.is_coherent()
        {
            return Err(mismatch());
        }
        let voice_memo = match &item.voice_memo {
            None => {
                if staged.voice_memo_staged_relative_path.is_some()
                    || staged.voice_memo_staged_byte_count.is_some()
                    || staged.voice_memo_staged_sha256.is_some()
                {
                    return Err(mismatch());
                }
                None
            }
            Some(planned) => {
                let ok = staged.voice_memo_staged_relative_path.as_deref()
                    == Some(planned.staged_relative_path.as_str())
                    && staged.voice_memo_staged_byte_count == Some(planned.source_revision.byte_count)
                    && staged.voice_memo_staged_sha256.as_deref()
                        == Some(planned.source_revision.sha256.as_str());
                if !ok {
                    return Err(mismatch());
                }
                Some(VerifiedVoiceMemo {
                    output_filename: planned.output_filename.clone(),
                    local_path: child(&planned.staged_relative_path)?,
                    expected_byte_count: planned.source_revision.byte_count,
                    expected_sha256: planned.source_revision.sha256.clone(),
                })
            }
        };
        artifacts.push(VerifiedArtifact {
            item_index: item.item_index,
            stage_input_fingerprint: item.stage_input_fingerprint.clone(),
            local_path: child(&item.staged_relative_path)?,
            output_filename: item.output_filename.clone(),
            expected_byte_count: byte_count,
            expected_sha256: sha256.clone(),
            render_settings: settings.clone(),
            voice_memo,
        });
    }
    Ok(artifacts)
}

// ---------------------------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------------------------

/// The files of one workflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locations {
    pub workflow_root: PathBuf,
    pub plan: PathBuf,
    pub manifest: PathBuf,
    pub staging_evidence: PathBuf,
    pub staging_root: PathBuf,
}

impl Locations {
    pub fn manifest_store(&self) -> AtomicJsonStore {
        AtomicJsonStore::new(&self.manifest, MANIFEST_SCHEMA)
            .with_checks(validate_manifest_value, Some(reject_newer_checkpoint))
    }

    pub fn evidence_store(&self) -> AtomicJsonStore {
        AtomicJsonStore::new(&self.staging_evidence, EVIDENCE_SCHEMA)
            .with_checks(validate_evidence_value, None)
    }

    pub fn batch_directory(&self, batch_id: &str) -> PathBuf {
        self.staging_root
            .join(format!("deadline-{}", batch_id.to_ascii_lowercase()))
    }

    pub fn load_manifest(&self) -> Result<Option<Manifest>> {
        match self.manifest_store().load()? {
            AtomicLoad::Missing => Ok(None),
            AtomicLoad::NewerSchema { .. } => Err(anyhow!(NewerSchema)),
            AtomicLoad::Document { value, .. } => Ok(Some(serde_json::from_value(value)?)),
        }
    }

    pub fn save_manifest(&self, manifest: &Manifest) -> Result<()> {
        manifest.validate()?;
        self.manifest_store().save(&serde_json::to_value(manifest)?)?;
        secure_document_and_backup(&self.manifest);
        Ok(())
    }

    pub fn load_evidence(&self) -> Result<Option<StagingEvidenceDocument>> {
        match self.evidence_store().load()? {
            AtomicLoad::Missing => Ok(None),
            AtomicLoad::NewerSchema { .. } => Err(anyhow!(NewerSchema)),
            AtomicLoad::Document { value, .. } => Ok(Some(serde_json::from_value(value)?)),
        }
    }

    pub fn save_evidence(&self, document: &StagingEvidenceDocument) -> Result<()> {
        document.validate()?;
        self.evidence_store().save(&serde_json::to_value(document)?)?;
        secure_document_and_backup(&self.staging_evidence);
        Ok(())
    }

    fn evidence_exists(&self) -> bool {
        let mut backup = self.staging_evidence.clone().into_os_string();
        backup.push(".backup");
        self.staging_evidence.exists() || Path::new(&backup).exists()
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) {}

fn secure_document_and_backup(path: &Path) {
    set_mode(path, 0o600);
    let mut backup = path.to_path_buf().into_os_string();
    backup.push(".backup");
    if Path::new(&backup).exists() {
        set_mode(Path::new(&backup), 0o600);
    }
}

/// A validated workflow (`DeliveryWorkflowRegistry.StoredWorkflow`).
#[derive(Clone, Debug)]
pub struct StoredWorkflow {
    pub identifier: String,
    pub locations: Locations,
    pub plan: DeliveryPlan,
    pub manifest: Manifest,
    pub staging_result: Option<StagingBatchResult>,
}

/// `DeliveryWorkflowRegistrySummary` / `DeliveryWorkflowActivitySummary`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowSummary {
    pub workflow_identifier: String,
    pub stage: Stage,
    pub completed_item_count: usize,
    pub item_count: usize,
    pub has_retained_staging: bool,
    pub failure_code: Option<FailureCode>,
    pub updated_at: String,
    pub profile_name: String,
}

impl WorkflowSummary {
    pub fn can_resume(&self) -> bool {
        self.has_retained_staging && self.stage != Stage::Sent
    }
}

#[derive(Clone, Debug)]
pub struct Registry {
    pub root: PathBuf,
}

/// A lowercase canonical UUID directory name.
fn canonical_identifier(component: &str) -> Option<String> {
    let id = uuid::Uuid::parse_str(component).ok()?;
    (id.hyphenated().to_string() == component).then(|| component.to_ascii_uppercase())
}

impl Registry {
    pub fn shared() -> Self {
        Self::at(crate::app_paths::swift_app_support_dir().join("Delivery Workflows"))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn prepare_root(&self) -> Result<PathBuf> {
        if self.root.exists() {
            let meta = std::fs::symlink_metadata(&self.root)?;
            if !meta.is_dir() {
                bail!(crate::tr!("The private delivery-workflow store is unavailable."));
            }
        } else {
            std::fs::create_dir_all(&self.root)
                .map_err(|_| anyhow!(crate::tr!("The private delivery-workflow store is unavailable.")))?;
        }
        set_mode(&self.root, 0o700);
        canonical_path(&self.root)
    }

    pub fn locations(&self, identifier: &str) -> Result<Locations> {
        let root = self.prepare_root()?;
        Ok(Self::locations_in(&root, identifier))
    }

    fn locations_in(root: &Path, identifier: &str) -> Locations {
        let workflow_root = root.join(identifier.to_ascii_lowercase());
        Locations {
            plan: workflow_root.join(PLAN_FILE),
            manifest: workflow_root.join(MANIFEST_FILE),
            staging_evidence: workflow_root.join(EVIDENCE_FILE),
            staging_root: workflow_root.join(STAGING_DIR),
            workflow_root,
        }
    }

    /// `createWorkflow`: claims the directory, writes the immutable plan and the initial
    /// manifest; rolls back the directory it created on failure.
    pub fn create_workflow(
        &self,
        plan: &DeliveryPlan,
        identifier: &str,
        remote_stat_policy: RemoteStatPolicy,
        created_at: &str,
    ) -> Result<Locations> {
        let bytes = plan.encode().context("The stored frozen delivery plan is invalid.")?;
        let locations = self.locations(identifier)?;
        if locations.workflow_root.exists() {
            bail!(crate::tr!("A delivery workflow with that identity already exists."));
        }
        std::fs::create_dir(&locations.workflow_root).map_err(|_| {
            if locations.workflow_root.exists() {
                anyhow!(crate::tr!("A delivery workflow with that identity already exists."))
            } else {
                anyhow!(crate::tr!("The private delivery workflow could not be stored safely."))
            }
        })?;
        let result = (|| -> Result<()> {
            set_mode(&locations.workflow_root, 0o700);
            std::fs::create_dir(&locations.staging_root)?;
            set_mode(&locations.staging_root, 0o700);
            let temporary = locations
                .workflow_root
                .join(format!(".plan-staging-{}", crate::swift_codable::new_uuid()));
            std::fs::write(&temporary, &bytes)?;
            set_mode(&temporary, 0o600);
            std::fs::rename(&temporary, &locations.plan)?;
            let manifest = Manifest::new(identifier, plan, created_at, remote_stat_policy);
            locations.save_manifest(&manifest)
        })();
        if let Err(err) = result {
            let _ = std::fs::remove_dir_all(&locations.workflow_root);
            return Err(err.context(crate::tr!("The private delivery workflow could not be stored safely.")));
        }
        Ok(locations)
    }

    /// `loadStoredWorkflow`: every identity cross-check plus a re-hash of retained staging.
    pub fn load(&self, identifier: &str) -> Result<StoredWorkflow> {
        let root = self.prepare_root()?;
        let locations = Self::locations_in(&root, identifier);
        require_directory(&locations.workflow_root)?;
        require_directory(&locations.staging_root)?;
        require_regular_file(&locations.plan)?;
        let plan_bytes = std::fs::read(&locations.plan)?;
        let plan = DeliveryPlan::decode(&plan_bytes).map_err(|e| {
            if e.downcast_ref::<NewerSchema>().is_some() {
                e
            } else {
                anyhow!(crate::tr!("The stored frozen delivery plan is invalid."))
            }
        })?;
        let manifest = locations
            .load_manifest()?
            .ok_or_else(|| anyhow!(crate::tr!("The delivery workflow is only partially stored.")))?;
        manifest.validate()?;
        if !manifest.workflow_identifier.eq_ignore_ascii_case(identifier) {
            bail!(crate::tr!("The delivery store contains a duplicate workflow identity."));
        }
        if manifest.plan_fingerprint != plan.fingerprint
            || !manifest.profile_identifier.eq_ignore_ascii_case(&plan.profile_id())
            || manifest.item_count != plan.items.len()
        {
            bail!(crate::tr!("The stored delivery workflow state is invalid."));
        }
        let evidence_exists = locations.evidence_exists();
        if !evidence_exists {
            if manifest.staging_evidence.is_some() {
                bail!(crate::tr!("Verified retained staging bytes are unavailable."));
            }
            return Ok(StoredWorkflow {
                identifier: identifier.to_ascii_uppercase(),
                locations,
                plan,
                manifest,
                staging_result: None,
            });
        }
        let evidence = locations
            .load_evidence()?
            .ok_or_else(|| anyhow!(crate::tr!("The stored delivery staging evidence is invalid.")))?;
        evidence.validate()?;
        if !evidence.workflow_identifier.eq_ignore_ascii_case(identifier)
            || evidence.plan_fingerprint != plan.fingerprint
        {
            bail!(crate::tr!("The stored delivery staging evidence is invalid."));
        }
        let result = evidence.staging_result;
        match &manifest.staging_evidence {
            Some(referenced) => {
                if !referenced.batch_identifier.eq_ignore_ascii_case(&result.batch_id)
                    || referenced.verified_item_count != result.items.len()
                    || referenced.evidence_fingerprint != evidence_fingerprint(&result)
                {
                    bail!(crate::tr!("The stored delivery staging evidence is invalid."));
                }
            }
            None => {
                if !manifest.stage.is_pre_upload_staging()
                    || manifest.upload_checkpoint.is_some()
                    || manifest.pending_receipt_identifier.is_some()
                {
                    bail!(crate::tr!("The stored delivery staging evidence is invalid."));
                }
            }
        }
        validate_retained_staging(&result, &plan, &locations)?;
        Ok(StoredWorkflow {
            identifier: identifier.to_ascii_uppercase(),
            locations,
            plan,
            manifest,
            staging_result: Some(result),
        })
    }

    /// `catalog()`: fails as a whole when any entry is unsafe, duplicated or invalid.
    pub fn catalog(&self) -> Result<Vec<WorkflowSummary>> {
        let root = self.prepare_root()?;
        let mut names: Vec<String> = std::fs::read_dir(&root)
            .map_err(|_| anyhow!(crate::tr!("The private delivery-workflow store is unavailable.")))?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let mut summaries = Vec::new();
        for name in names {
            if name == ".DS_Store" {
                continue;
            }
            let identifier = canonical_identifier(&name)
                .ok_or_else(|| anyhow!(crate::tr!("The delivery workflow contains an unsafe stored path.")))?;
            let stored = self.load(&identifier)?;
            summaries.push(WorkflowSummary {
                workflow_identifier: stored.identifier.clone(),
                stage: stored.manifest.stage,
                completed_item_count: stored.manifest.completed_item_count(),
                item_count: stored.manifest.item_count,
                has_retained_staging: stored.staging_result.is_some(),
                failure_code: stored.manifest.failure_code,
                updated_at: stored.manifest.updated_at.clone(),
                profile_name: stored.plan.profile_name(),
            });
        }
        Ok(summaries)
    }

    /// `removeWorkflow`: only the exact canonical UUID directory.
    pub fn remove(&self, identifier: &str) -> Result<()> {
        let locations = self.locations(identifier)?;
        if !locations.workflow_root.exists() {
            bail!(crate::tr!("The delivery workflow was not found."));
        }
        require_directory(&locations.workflow_root)?;
        std::fs::remove_dir_all(&locations.workflow_root)
            .map_err(|_| anyhow!(crate::tr!("The delivery workflow could not be removed safely.")))
    }
}

fn require_directory(path: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| anyhow!(crate::tr!("The delivery workflow is only partially stored.")))?;
    if !meta.is_dir() {
        bail!(crate::tr!("The delivery workflow contains an unsafe stored path."));
    }
    Ok(())
}

fn require_regular_file(path: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| anyhow!(crate::tr!("The delivery workflow is only partially stored.")))?;
    if !meta.is_file() {
        bail!(crate::tr!("The delivery workflow contains an unsafe stored path."));
    }
    Ok(())
}

/// `validateRetainedStaging`: the batch directory and token point inside this workflow, and
/// every staged file still has its recorded size and SHA-256.
fn validate_retained_staging(
    result: &StagingBatchResult,
    plan: &DeliveryPlan,
    locations: &Locations,
) -> Result<()> {
    let expected = locations.batch_directory(&result.batch_id);
    require_directory(&expected)?;
    let same = |url: &str, path: &Path| {
        path_from_file_url(url)
            .and_then(|p| canonical_path(&p).ok())
            .zip(canonical_path(path).ok())
            .is_some_and(|(a, b)| a == b)
    };
    if !same(&result.staging_directory_url, &expected)
        || !same(&result.cleanup_token.staging_root_url, &locations.staging_root)
        || !same(&result.cleanup_token.staging_directory_url, &expected)
        || !result.cleanup_token.batch_id.eq_ignore_ascii_case(&result.batch_id)
        || result.cleanup_token.plan_fingerprint != plan.fingerprint
        || result.items.len() != plan.items.len()
    {
        bail!(crate::tr!("The delivery workflow contains an unsafe stored path."));
    }
    for (index, item) in result.items.iter().enumerate() {
        let planned = &plan.items[index];
        let (Some(byte_count), Some(sha256)) = (item.staged_byte_count, &item.staged_sha256) else {
            bail!(crate::tr!("The stored delivery staging evidence is invalid."));
        };
        if item.item_index != index
            || item.stage_input_fingerprint != planned.stage_input_fingerprint
            || item.staged_relative_path != planned.staged_relative_path
            || byte_count < 0
        {
            bail!(crate::tr!("The stored delivery staging evidence is invalid."));
        }
        check_retained_file(&expected, &item.staged_relative_path, byte_count, sha256)?;
        if let (Some(path), Some(count), Some(sha)) = (
            &item.voice_memo_staged_relative_path,
            item.voice_memo_staged_byte_count,
            &item.voice_memo_staged_sha256,
        ) {
            check_retained_file(&expected, path, count, sha)?;
        }
    }
    verified_artifacts(plan, result)
        .map(|_| ())
        .map_err(|_| anyhow!(crate::tr!("The stored delivery staging evidence is invalid.")))
}

fn check_retained_file(dir: &Path, relative: &str, byte_count: i64, sha256: &str) -> Result<()> {
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.starts_with('~')
        || relative.split('/').any(|c| c.is_empty() || c == "." || c == "..")
    {
        bail!(crate::tr!("The delivery workflow contains an unsafe stored path."));
    }
    let path = dir.join(relative);
    require_regular_file(&path)?;
    let (actual, len) = sha256_file(&path)?;
    if len as i64 != byte_count || actual != sha256 {
        bail!(crate::tr!("Verified retained staging bytes are unavailable."));
    }
    Ok(())
}

/// `file://` URL of a staging directory, with Foundation's trailing slash.
pub fn directory_url(path: &Path) -> String {
    file_url_from_path(path, true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::delivery_plan::tests::{TestDir, sample_plan};

    pub const WORKFLOW: &str = "3F2504E0-4F89-11D3-9A0C-0305E82C3301";
    pub const BATCH: &str = "9B2E7C1A-5D3F-4E8B-A1C2-1234567890AB";

    /// Writes a verified staged file and returns the batch result for `plan`.
    pub fn staged_result(plan: &DeliveryPlan, locations: &Locations, bytes: &[u8]) -> StagingBatchResult {
        let dir = locations.batch_directory(BATCH);
        std::fs::create_dir_all(&dir).unwrap();
        let item = &plan.items[0];
        std::fs::write(dir.join(&item.staged_relative_path), bytes).unwrap();
        let (sha, len) = sha256_file(&dir.join(&item.staged_relative_path)).unwrap();
        let domains = PRESERVATION_DOMAINS
            .iter()
            .map(|d| PreservationDomain {
                domain: d.to_string(),
                status: "unsupported".into(),
                source_identity: None,
                staged_identity: None,
            })
            .collect();
        StagingBatchResult {
            batch_id: BATCH.into(),
            plan_fingerprint: plan.fingerprint.clone(),
            staging_directory_url: directory_url(&dir),
            required_bytes: 1024,
            status: StagingBatchStatus::Completed,
            items: vec![StagingItemResult {
                item_index: 0,
                stage_input_fingerprint: item.stage_input_fingerprint.clone(),
                staged_relative_path: item.staged_relative_path.clone(),
                stage: StagingItemStage::Verified,
                staged_byte_count: Some(len as i64),
                staged_sha256: Some(sha),
                render_settings: Some(RenderSettingsDoc {
                    format_identifier: "jpeg".into(),
                    color_space_identifier: "sRGB".into(),
                    pixel_width: 64,
                    pixel_height: 48,
                    bit_depth: Some(8),
                    quality: Some(90),
                    maximum_output_byte_count: None,
                }),
                metadata_preservation: Some(PreservationReport {
                    source_format_identifier: "public.jpeg".into(),
                    staged_format_identifier: "public.jpeg".into(),
                    domains,
                    c2pa_consequence: "absentFromBoth".into(),
                }),
                checked_fields: applicable_fields(&item.resolved_metadata),
                mismatched_fields: vec![],
                failure: None,
                voice_memo_staged_relative_path: None,
                voice_memo_staged_byte_count: None,
                voice_memo_staged_sha256: None,
            }],
            cleanup_token: CleanupToken {
                batch_id: BATCH.into(),
                plan_fingerprint: plan.fingerprint.clone(),
                staging_root_url: directory_url(&locations.staging_root),
                staging_directory_url: directory_url(&dir),
            },
        }
    }

    #[test]
    fn workflow_round_trips_and_catalog_fails_closed() {
        let dir = TestDir::new("journal");
        let source = dir.path().join("photo.jpg");
        std::fs::write(&source, b"source").unwrap();
        let plan = sample_plan(&source);
        let registry = Registry::at(dir.path().join("Delivery Workflows"));
        let locations = registry
            .create_workflow(&plan, WORKFLOW, RemoteStatPolicy::AttemptIfAvailable, "2026-12-31T10:00:00Z")
            .unwrap();
        assert!(locations.workflow_root.ends_with(WORKFLOW.to_ascii_lowercase()));
        assert!(registry
            .create_workflow(&plan, WORKFLOW, RemoteStatPolicy::NotRequested, "2026-12-31T10:00:00Z")
            .is_err());

        let manifest_text = std::fs::read_to_string(&locations.manifest).unwrap();
        assert!(manifest_text.contains("\"stage\" : \"queued\""), "{manifest_text}");
        assert!(manifest_text.contains("\"remoteStatPolicy\" : \"attemptIfAvailable\""));
        assert!(manifest_text.contains(&format!("\"workflowIdentifier\" : \"{WORKFLOW}\"")));

        let catalog = registry.catalog().unwrap();
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].stage, Stage::Queued);
        assert!(!catalog[0].can_resume());

        // Verified staging plus manifest reference → resumable.
        let result = staged_result(&plan, &locations, b"staged jpeg");
        locations
            .save_evidence(&StagingEvidenceDocument {
                schema_version: EVIDENCE_SCHEMA,
                workflow_identifier: WORKFLOW.into(),
                plan_fingerprint: plan.fingerprint.clone(),
                staging_result: result.clone(),
            })
            .unwrap();
        let mut manifest = locations.load_manifest().unwrap().unwrap();
        manifest.staging_evidence = Some(StagingEvidenceRef {
            batch_identifier: BATCH.into(),
            evidence_fingerprint: evidence_fingerprint(&result),
            verified_item_count: 1,
        });
        manifest.stage = Stage::Uploading;
        locations.save_manifest(&manifest).unwrap();
        let stored = registry.load(WORKFLOW).unwrap();
        assert_eq!(stored.staging_result.as_ref(), Some(&result));
        assert!(registry.catalog().unwrap()[0].can_resume());

        // A substituted staged byte makes the workflow (and the catalog) unavailable.
        let staged = locations.batch_directory(BATCH).join("photo.jpg");
        std::fs::write(&staged, b"tampered!!!").unwrap();
        assert!(registry.load(WORKFLOW).is_err());
        assert!(registry.catalog().is_err());
        std::fs::write(&staged, b"staged jpeg").unwrap();
        assert!(registry.catalog().is_ok());

        // An unexpected root entry fails the whole catalog, as in SwiftUI.
        std::fs::create_dir(registry.root.join("not-a-uuid")).unwrap();
        assert!(registry.catalog().is_err());
        std::fs::remove_dir(registry.root.join("not-a-uuid")).unwrap();

        registry.remove(WORKFLOW).unwrap();
        assert!(registry.catalog().unwrap().is_empty());
    }

    #[test]
    fn manifest_validation_matches_swiftui_invariants() {
        let dir = TestDir::new("manifest");
        let source = dir.path().join("photo.jpg");
        std::fs::write(&source, b"source").unwrap();
        let plan = sample_plan(&source);
        let base = Manifest::new(WORKFLOW, &plan, "2026-12-31T10:00:00Z", RemoteStatPolicy::NotRequested);
        base.validate().unwrap();
        let mut failed = base.clone();
        failed.stage = Stage::Failed;
        assert!(failed.validate().is_err(), "failed needs a code");
        failed.failure_code = Some(FailureCode::UploadFailed);
        failed.validate().unwrap();
        let mut sent = base.clone();
        sent.stage = Stage::Sent;
        assert!(sent.validate().is_err(), "sent needs a receipt");
        sent.completed_receipt_identifier = Some("A0000000-0000-4000-8000-000000000000".into());
        sent.validate().unwrap();
        let mut pending = base.clone();
        pending.pending_receipt_identifier = Some("A0000000-0000-4000-8000-000000000000".into());
        assert!(pending.validate().is_err(), "pending id needs a fingerprint");
        let mut checkpoint = base.clone();
        checkpoint.upload_checkpoint = Some(UploadCheckpoint {
            schema_version: 1,
            plan_fingerprint: plan.fingerprint.clone(),
            staging_batch_identifier: BATCH.into(),
            items: vec![],
        });
        assert!(checkpoint.validate().is_err(), "checkpoint needs staging evidence");

        let confirmation = RemoteConfirmation::SizeMatches {
            checked_at: "2026-12-31T10:00:01Z".into(),
            observed_byte_count: 5,
        };
        let value = serde_json::to_value(&confirmation).unwrap();
        assert_eq!(
            value,
            json!({"sizeMatches": {"checkedAt": "2026-12-31T10:00:01Z", "observedByteCount": 5}})
        );
        assert_eq!(RemoteConfirmation::from_value(&value), Some(confirmation));
        assert_eq!(
            serde_json::to_value(RemoteConfirmation::Unavailable { checked_at: None }).unwrap(),
            json!({"unavailable": {}})
        );
    }
}
