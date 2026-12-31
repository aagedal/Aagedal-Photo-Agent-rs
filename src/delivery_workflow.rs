//! The staged deadline delivery workflow: SwiftUI's `DeliveryWorkflowCoordinator` (journal and
//! stage transitions), `DeliveryReceiptAssembler` and the resume path.
//!
//! Start: claim a workflow in the registry (immutable plan + queued manifest) → stage → persist
//! staging evidence → reference it from the manifest → upload (checkpointing every delivered
//! item) → assemble the receipt → record its identity in the manifest → write it to the shared
//! receipt library → mark the workflow sent.
//!
//! Resume (after a failure, cancel, crash or quit) never renders: it reloads the workflow,
//! re-hashes the retained staged files, repairs the one intentional two-document window, closes
//! an ambiguous receipt write by looking the receipt up by batch, and otherwise uploads only the
//! items the checkpoint doesn't already prove delivered.

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::delivery_journal::{
    EVIDENCE_SCHEMA, FailureCode, Locations, Manifest, Registry, RemoteConfirmation,
    RemoteStatPolicy, Stage, StagingBatchResult, StagingBatchStatus, StagingEvidenceDocument,
    StagingEvidenceRef, StagingItemStage, evidence_fingerprint, verified_artifacts,
};
use crate::delivery_plan::{DeliveryPlan, fingerprint_value};
use crate::delivery_receipt::{
    DeliveryReceipt, MetadataVerification, ReceiptDestination, ReceiptItem, ReceiptVoiceMemo,
    RemoteStatAcknowledgement, RemoteStatStatus, RenderSettings, SourceIdentity,
    TransportSecurity, UploadAcknowledgement, UploadStatus, VerificationOutcome,
    VoiceMemoDeliveryPolicy,
};
use crate::delivery_staging::{StageRenderer, StagingProgress};
use crate::delivery_upload::{
    DeliveryTransport, UploadBatchResult, UploadBatchStatus, UploadItemResult, UploadItemStage,
};
use crate::swift_codable::{iso8601, parse_iso8601};

/// Where receipts are looked up and recorded.
pub trait ReceiptRecorder: Send + Sync {
    fn receipt_for_batch(&self, batch_identifier: &str) -> Result<Option<DeliveryReceipt>>;
    fn record(&self, receipt: &DeliveryReceipt) -> Result<()>;
}

impl ReceiptRecorder for crate::delivery_receipts::DeliveryReceiptStore {
    fn receipt_for_batch(&self, batch_identifier: &str) -> Result<Option<DeliveryReceipt>> {
        crate::delivery_receipts::DeliveryReceiptStore::receipt_for_batch(self, batch_identifier)
    }

    fn record(&self, receipt: &DeliveryReceipt) -> Result<()> {
        crate::delivery_receipts::DeliveryReceiptStore::record(self, receipt, Utc::now())
    }
}

/// `DeliveryWorkflowProgress`, plus the staging/upload item the stage refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowProgress {
    pub workflow_identifier: String,
    pub stage: Stage,
    pub completed_item_count: usize,
    pub item_count: usize,
    pub failure_code: Option<FailureCode>,
    pub current_item_index: Option<usize>,
}

/// What a run ended with (`DeliveryWorkflowResult`).
#[derive(Clone, Debug)]
pub struct WorkflowResult {
    pub manifest: Manifest,
    #[allow(dead_code)] // Part of SwiftUI's result; the pane reads the manifest.
    pub staging: Option<StagingBatchResult>,
    pub upload: Option<UploadBatchResult>,
    #[allow(dead_code)] // Part of SwiftUI's result; the pane reloads the receipt list.
    pub receipt: Option<DeliveryReceipt>,
}

/// `DeliveryTransportSecurity` of an `FTPConnection` JSON object.
pub fn transport_security(connection: &Value) -> TransportSecurity {
    let flag = |k: &str| connection.get(k).and_then(Value::as_bool).unwrap_or(false);
    let insecure_host = flag("allowInsecureHostVerification");
    if flag("useSFTP") {
        TransportSecurity {
            protocol_kind: "sftp".into(),
            verification_enabled: !insecure_host,
        }
    } else if flag("useTLS") {
        TransportSecurity {
            protocol_kind: "explicitFTPS".into(),
            verification_enabled: !insecure_host,
        }
    } else {
        TransportSecurity {
            protocol_kind: "ftp".into(),
            verification_enabled: false,
        }
    }
}

pub fn is_insecure(security: &TransportSecurity) -> bool {
    security.protocol_kind == "ftp" || !security.verification_enabled
}

pub fn security_json(security: &TransportSecurity) -> Value {
    serde_json::json!({
        "protocolKind": security.protocol_kind,
        "verificationEnabled": security.verification_enabled,
    })
}

/// `requiresInsecureFirstUploadAcknowledgement`.
pub fn requires_insecure_acknowledgement(connection: &Value) -> bool {
    let security = transport_security(connection);
    is_insecure(&security)
        && connection.get("firstUploadAcknowledgedSecurity") != Some(&security_json(&security))
}

/// `DeliveryWorkflowCoordinator.receiptFingerprint`: SHA-256 of the deterministically ordered
/// receipt.
pub fn receipt_fingerprint(receipt: &DeliveryReceipt) -> String {
    let mut ordered = receipt.clone();
    ordered.extra.clear();
    fingerprint_value(&ordered.to_json())
}

fn voice_memo_policy(plan: &DeliveryPlan) -> VoiceMemoDeliveryPolicy {
    match plan.voice_memo_policy() {
        "includeWhenAvailable" => VoiceMemoDeliveryPolicy::IncludeWhenAvailable,
        "require" => VoiceMemoDeliveryPolicy::Require,
        _ => VoiceMemoDeliveryPolicy::Exclude,
    }
}

fn remote_ack(confirmation: &RemoteConfirmation, index: usize) -> Result<RemoteStatAcknowledgement> {
    let at = |t: &str| parse_iso8601(t);
    Ok(match confirmation {
        RemoteConfirmation::NotRequested => RemoteStatAcknowledgement::not_requested(),
        RemoteConfirmation::Unavailable { checked_at: Some(t) }
        | RemoteConfirmation::ExistsSizeUnknown { checked_at: t } => RemoteStatAcknowledgement {
            status: RemoteStatStatus::Unavailable,
            checked_at: at(t),
            observed_byte_size: None,
        },
        RemoteConfirmation::SizeMatches { checked_at, observed_byte_count } => {
            RemoteStatAcknowledgement {
                status: RemoteStatStatus::MatchesDeliveredByteSize,
                checked_at: at(checked_at),
                observed_byte_size: Some(*observed_byte_count),
            }
        }
        RemoteConfirmation::Missing { checked_at } => RemoteStatAcknowledgement {
            status: RemoteStatStatus::NotVisibleAfterUpload,
            checked_at: at(checked_at),
            observed_byte_size: None,
        },
        RemoteConfirmation::Unavailable { checked_at: None } | RemoteConfirmation::SizeMismatch { .. } => {
            bail!("The remote evidence for delivery item {index} is inconsistent.")
        }
    })
}

fn upload_ack(at: Option<&str>) -> UploadAcknowledgement {
    UploadAcknowledgement {
        status: UploadStatus::ProtocolAcknowledged,
        acknowledged_at: at.and_then(parse_iso8601),
    }
}

/// `DeliveryReceiptAssembler.assemble`.
pub fn assemble_receipt(
    plan: &DeliveryPlan,
    staging: &StagingBatchResult,
    upload: &UploadBatchResult,
    started_at: DateTime<Utc>,
    completed_at: DateTime<Utc>,
    transport: Option<TransportSecurity>,
) -> Result<DeliveryReceipt> {
    use chrono::Timelike;
    // Receipts persist whole-second ISO 8601 dates.
    let completed_at = completed_at.with_nanosecond(0).unwrap_or(completed_at);
    let started_at = started_at.with_nanosecond(0).unwrap_or(started_at);
    let artifacts = verified_artifacts(plan, staging)?;
    if upload.status != UploadBatchStatus::Completed
        || upload.items.len() != plan.items.len()
        || !upload.batch_identifier.eq_ignore_ascii_case(&staging.batch_id)
    {
        bail!("The upload did not deliver every staged item.");
    }
    let warning_identifiers = receipt_warning_identifiers(&plan.preflight.issues);
    let batch_warning_identifiers = plan
        .accepted_warning_ids
        .iter()
        .map(|id| {
            warning_identifiers
                .get(id)
                .cloned()
                .ok_or_else(|| anyhow!("The delivery plan is invalid."))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut items = Vec::with_capacity(plan.items.len());
    for (planned, artifact) in plan.items.iter().zip(&artifacts) {
        let index = planned.item_index;
        let staged = &staging.items[index];
        let uploaded = &upload.items[index];
        if uploaded.stage != UploadItemStage::Sent
            || uploaded.local_evidence.as_ref().map(|e| (&e.sha256, e.byte_count))
                != Some((&artifact.expected_sha256, artifact.expected_byte_count))
        {
            bail!("Delivery item {index} has no matching upload evidence.");
        }
        let ack_time = uploaded.acknowledged_at.as_deref().and_then(parse_iso8601);
        if ack_time.is_none_or(|t| t < started_at || t > completed_at) {
            bail!("The receipt completion time precedes its evidence.");
        }
        let settings = &artifact.render_settings;
        if settings.pixel_width <= 0 || settings.pixel_height <= 0 {
            bail!("Delivery item {index} has no rendered dimensions.");
        }
        let voice_memo = match (&planned.voice_memo, &artifact.voice_memo) {
            (Some(memo), Some(staged_memo)) => Some(ReceiptVoiceMemo {
                source_identity: SourceIdentity {
                    sha256: memo.source_revision.sha256.clone(),
                    byte_size: memo.source_revision.byte_count,
                },
                delivered_filename: memo.output_filename.clone(),
                delivered_sha256: staged_memo.expected_sha256.clone(),
                delivered_byte_size: staged_memo.expected_byte_count,
                upload_acknowledgement: upload_ack(uploaded.voice_memo_acknowledged_at.as_deref()),
                remote_stat_acknowledgement: remote_ack(
                    uploaded
                        .voice_memo_remote_confirmation
                        .as_ref()
                        .ok_or_else(|| anyhow!("Voice memo {index} has no remote evidence."))?,
                    index,
                )?,
            }),
            (None, None) => None,
            _ => bail!("Delivery item {index} voice memo evidence is inconsistent."),
        };
        items.push(ReceiptItem {
            source_identity: SourceIdentity {
                sha256: planned.source_revision.sha256.clone(),
                byte_size: planned.source_revision.byte_count,
            },
            delivered_filename: planned.output_filename.clone(),
            delivered_sha256: artifact.expected_sha256.clone(),
            delivered_byte_size: artifact.expected_byte_count,
            metadata_verification: MetadataVerification {
                outcome: VerificationOutcome::Verified,
                controlled_field_identifiers: staged.checked_fields.clone(),
                issue_identifiers: Vec::new(),
            },
            render_settings: RenderSettings {
                format_identifier: settings.format_identifier.clone(),
                color_space_identifier: settings.color_space_identifier.clone(),
                pixel_width: settings.pixel_width,
                pixel_height: settings.pixel_height,
                bit_depth: settings.bit_depth,
                quality: settings.quality,
                maximum_output_byte_count: settings.maximum_output_byte_count,
            },
            upload_acknowledgement: upload_ack(uploaded.acknowledged_at.as_deref()),
            remote_stat_acknowledgement: remote_ack(&uploaded.remote_confirmation, index)?,
            accepted_warning_identifiers: plan
                .preflight
                .issues
                .iter()
                .filter(|i| i.severity == "warning" && i.image_index == Some(index))
                .filter_map(|i| warning_identifiers.get(&i.id).cloned())
                .collect(),
            voice_memo,
        });
    }
    let receipt = DeliveryReceipt {
        id: crate::swift_codable::new_uuid(),
        batch_identifier: staging.batch_id.to_ascii_uppercase(),
        profile_identifier: plan.profile_id().to_ascii_uppercase(),
        marketing_version: env!("CARGO_PKG_VERSION").to_string(),
        build_number: "1".to_string(),
        started_at,
        completed_at,
        destination: ReceiptDestination {
            identifier: plan.destination.connection_identifier.to_ascii_lowercase(),
            path: plan.destination.resolved_remote_path.clone(),
            transport_security: transport,
        },
        accepted_warning_identifiers: batch_warning_identifiers,
        voice_memo_delivery_policy: voice_memo_policy(plan),
        items,
        extra: Default::default(),
    };
    receipt.validate()?;
    Ok(receipt)
}

/// `DeliveryReceiptAssembler.receiptWarningIdentifiers` (SwiftUI PR #186). Preflight issue
/// IDs end in `<checkRank>` and `<occurrence>`, separated by `|` in SwiftUI's plans (which put
/// the image *path* first) and by `:` in this app's. Receipts exclude source paths, so each
/// maps to `warning.<image-N|batch>.<checkRank>.<occurrence>`, or
/// `warning.<scope>.issue-<position>` when the ID has another shape.
pub(crate) fn receipt_warning_identifiers(
    issues: &[crate::delivery_plan::IssueSnapshot],
) -> std::collections::HashMap<String, String> {
    issues
        .iter()
        .enumerate()
        .map(|(position, issue)| {
            let scope = issue
                .image_index
                .map_or_else(|| "batch".to_string(), |i| format!("image-{i}"));
            let parts: Vec<&str> = issue.id.split(['|', ':']).collect();
            let ranked = (parts.len() >= 3)
                .then(|| {
                    let rank = parts[parts.len() - 2].parse::<i64>().ok()?;
                    let occurrence = parts[parts.len() - 1].parse::<i64>().ok()?;
                    Some(format!("warning.{scope}.{rank}.{occurrence}"))
                })
                .flatten();
            let mapped = ranked.unwrap_or_else(|| format!("warning.{scope}.issue-{position}"));
            (issue.id.clone(), mapped)
        })
        .collect()
}

/// `DeliveryWorkflowJournal`: serializes manifest writes and reports progress.
struct Journal<'a> {
    manifest: Manifest,
    locations: Locations,
    persistence_failed: bool,
    now: &'a dyn Fn() -> DateTime<Utc>,
    progress: &'a mut dyn FnMut(&WorkflowProgress),
}

impl Journal<'_> {
    fn stamp(&mut self) {
        let started = parse_iso8601(&self.manifest.started_at).unwrap_or_else(|| (self.now)());
        self.manifest.updated_at = iso8601((self.now)().max(started));
    }

    fn persist(&mut self, completed: Option<usize>, current: Option<usize>) -> Result<()> {
        self.locations.save_manifest(&self.manifest)?;
        let progress = WorkflowProgress {
            workflow_identifier: self.manifest.workflow_identifier.clone(),
            stage: self.manifest.stage,
            completed_item_count: completed
                .unwrap_or_else(|| self.manifest.upload_checkpoint.as_ref().map_or(0, |c| c.items.len())),
            item_count: self.manifest.item_count,
            failure_code: self.manifest.failure_code,
            current_item_index: current,
        };
        (self.progress)(&progress);
        Ok(())
    }

    fn persist_best_effort(&mut self, completed: Option<usize>, current: Option<usize>) {
        if self.persistence_failed {
            return;
        }
        if self.persist(completed, current).is_err() {
            self.persistence_failed = true;
        }
    }

    fn checked(&mut self, completed: Option<usize>) -> Result<()> {
        let result = self.persist(completed, None);
        if result.is_err() {
            self.persistence_failed = true;
        }
        result
    }

    fn transition(&mut self, stage: Stage) -> Result<()> {
        self.manifest.stage = stage;
        self.manifest.failure_code = None;
        self.stamp();
        self.checked(None)
    }

    fn set_verified_staging(&mut self, evidence: StagingEvidenceRef) -> Result<()> {
        self.manifest.staging_evidence = Some(evidence);
        self.manifest.stage = Stage::Queued;
        self.manifest.failure_code = None;
        self.stamp();
        self.checked(None)
    }

    fn set_checkpoint(&mut self, upload: &UploadBatchResult) {
        self.manifest.upload_checkpoint = Some(upload.checkpoint.clone());
        self.stamp();
        self.persist_best_effort(None, None);
    }

    fn set_pending_receipt(&mut self, id: &str, fingerprint: &str) -> Result<()> {
        self.manifest.pending_receipt_identifier = Some(id.to_string());
        self.manifest.pending_receipt_fingerprint = Some(fingerprint.to_string());
        self.manifest.stage = Stage::RecordingReceipt;
        self.manifest.failure_code = None;
        self.stamp();
        self.checked(None)
    }

    fn finish_sent(&mut self, receipt_id: &str) -> Result<()> {
        self.manifest.stage = Stage::Sent;
        self.manifest.failure_code = None;
        self.manifest.completed_receipt_identifier = Some(receipt_id.to_string());
        self.stamp();
        self.checked(Some(self.manifest.item_count))
    }

    fn finish_failed(&mut self, code: FailureCode) {
        self.manifest.stage = Stage::Failed;
        self.manifest.failure_code = Some(code);
        self.manifest.completed_receipt_identifier = None;
        self.stamp();
        self.persist_best_effort(None, None);
    }

    fn finish_cancelled(&mut self) {
        self.manifest.stage = Stage::Cancelled;
        self.manifest.failure_code = None;
        self.manifest.completed_receipt_identifier = None;
        self.stamp();
        self.persist_best_effort(None, None);
    }

    fn record_staging(&mut self, update: &StagingProgress) {
        let active = update
            .current_item_index
            .and_then(|i| update.items.get(i))
            .map(|i| i.stage);
        let stage = match active {
            Some(StagingItemStage::WritingMetadata) => Stage::Writing,
            Some(StagingItemStage::ReadingStagedBytes | StagingItemStage::VerifyingMetadata) => {
                Stage::Verifying
            }
            Some(StagingItemStage::VerifyingPreservation) => Stage::PreservationVerifying,
            Some(StagingItemStage::Failed) => Stage::Failed,
            Some(StagingItemStage::Cancelled) => Stage::Cancelled,
            _ => Stage::Staging,
        };
        self.manifest.stage = stage;
        self.manifest.failure_code = (stage == Stage::Failed).then_some(FailureCode::StagingFailed);
        self.stamp();
        self.persist_best_effort(Some(update.verified_item_count()), update.current_item_index);
    }

    fn record_upload(&mut self, current: Option<usize>, items: &[UploadItemResult], batch: &str) {
        let active = current.and_then(|i| items.get(i)).map(|i| i.stage);
        self.manifest.stage = match active {
            Some(UploadItemStage::Uploading) => Stage::Uploading,
            Some(UploadItemStage::RemoteConfirming) => Stage::RemoteConfirming,
            Some(UploadItemStage::Failed) => Stage::Failed,
            Some(UploadItemStage::Cancelled) => Stage::Cancelled,
            _ => Stage::Queued,
        };
        self.manifest.failure_code =
            (self.manifest.stage == Stage::Failed).then_some(FailureCode::UploadFailed);
        self.manifest.upload_checkpoint = Some(crate::delivery_upload::checkpoint(
            &self.manifest.plan_fingerprint,
            batch,
            items,
        ));
        self.stamp();
        let sent = items.iter().filter(|i| i.stage == UploadItemStage::Sent).count();
        self.persist_best_effort(Some(sent), current);
    }
}

/// Runs and resumes workflows.
pub struct Coordinator<'a> {
    pub registry: &'a Registry,
    pub renderer: &'a dyn StageRenderer,
    pub transport: &'a dyn DeliveryTransport,
    pub recorder: &'a dyn ReceiptRecorder,
    pub transport_security: Option<TransportSecurity>,
    pub cancel: &'a AtomicBool,
    pub now: &'a dyn Fn() -> DateTime<Utc>,
}

impl Coordinator<'_> {
    fn result(journal: &Journal<'_>, staging: Option<&StagingBatchResult>, upload: Option<&UploadBatchResult>, receipt: Option<&DeliveryReceipt>) -> WorkflowResult {
        WorkflowResult {
            manifest: journal.manifest.clone(),
            staging: staging.cloned(),
            upload: upload.cloned(),
            receipt: receipt.cloned(),
        }
    }

    /// `start`: a new workflow for a confirmed plan.
    pub fn start(
        &self,
        plan: &DeliveryPlan,
        expected_fingerprint: &str,
        current_profile: &Value,
        workflow_identifier: &str,
        remote_stat_policy: RemoteStatPolicy,
        progress: &mut dyn FnMut(&WorkflowProgress),
    ) -> Result<WorkflowResult> {
        plan.validate_frozen()
            .map_err(|_| anyhow!(crate::tr!("The frozen delivery plan is invalid or has been modified.")))?;
        if plan.fingerprint != expected_fingerprint {
            bail!(crate::tr!("The delivery plan changed after confirmation."));
        }
        if current_profile != &plan.profile {
            bail!(crate::tr!("The deadline profile changed after the delivery plan was frozen."));
        }
        let started_at = iso8601((self.now)());
        let locations =
            self.registry
                .create_workflow(plan, workflow_identifier, remote_stat_policy, &started_at)?;
        let manifest = locations
            .load_manifest()?
            .ok_or_else(|| anyhow!(crate::tr!("The delivery workflow is only partially stored.")))?;
        let mut journal = Journal {
            manifest,
            locations: locations.clone(),
            persistence_failed: false,
            now: self.now,
            progress,
        };
        journal.transition(Stage::Staging)?;
        if self.cancel.load(Ordering::SeqCst) {
            journal.finish_cancelled();
            return Ok(Self::result(&journal, None, None, None));
        }

        let staged = crate::delivery_staging::stage(
            plan,
            expected_fingerprint,
            current_profile,
            &locations.staging_root,
            self.renderer,
            self.cancel,
            &mut |update| journal.record_staging(update),
        );
        let staging = match staged {
            Ok(result) => result,
            Err(err) if err.downcast_ref::<crate::delivery_staging::Cancelled>().is_some() => {
                journal.finish_cancelled();
                return Ok(Self::result(&journal, None, None, None));
            }
            Err(_) => {
                journal.finish_failed(FailureCode::StagingRefused);
                return Ok(Self::result(&journal, None, None, None));
            }
        };
        if journal.persistence_failed {
            journal.persistence_failed = false;
            journal.finish_failed(FailureCode::ManifestPersistenceFailed);
            return Ok(Self::result(&journal, Some(&staging), None, None));
        }
        match staging.status {
            StagingBatchStatus::Completed => {}
            StagingBatchStatus::Cancelled => {
                journal.finish_cancelled();
                return Ok(Self::result(&journal, Some(&staging), None, None));
            }
            StagingBatchStatus::Failed => {
                journal.finish_failed(FailureCode::StagingFailed);
                return Ok(Self::result(&journal, Some(&staging), None, None));
            }
        }
        verified_artifacts(plan, &staging)?;
        let evidence = StagingEvidenceRef {
            batch_identifier: staging.batch_id.to_ascii_uppercase(),
            evidence_fingerprint: evidence_fingerprint(&staging),
            verified_item_count: staging.verified_item_count(),
        };
        let document = StagingEvidenceDocument {
            schema_version: EVIDENCE_SCHEMA,
            workflow_identifier: journal.manifest.workflow_identifier.clone(),
            plan_fingerprint: plan.fingerprint.clone(),
            staging_result: staging.clone(),
        };
        if locations.save_evidence(&document).is_err() {
            journal.finish_failed(FailureCode::StagingEvidencePersistenceFailed);
            return Ok(Self::result(&journal, Some(&staging), None, None));
        }
        if journal.set_verified_staging(evidence).is_err() {
            journal.persistence_failed = false;
            journal.finish_failed(FailureCode::ManifestPersistenceFailed);
            return Ok(Self::result(&journal, Some(&staging), None, None));
        }
        if self.cancel.load(Ordering::SeqCst) {
            journal.finish_cancelled();
            return Ok(Self::result(&journal, Some(&staging), None, None));
        }
        self.upload_and_record(plan, &staging, None, &mut journal)
    }

    /// `resume`: from verified retained staging only.
    pub fn resume(
        &self,
        workflow_identifier: &str,
        progress: &mut dyn FnMut(&WorkflowProgress),
    ) -> Result<WorkflowResult> {
        let stored = self.registry.load(workflow_identifier)?;
        let Some(staging) = stored.staging_result.clone() else {
            bail!(crate::tr!("This delivery no longer has verified retained staging available to resume."));
        };
        let saved = stored.manifest.clone();
        if saved.stage == Stage::Sent {
            bail!(crate::tr!("This delivery no longer has verified retained staging available to resume."));
        }
        let actual = StagingEvidenceRef {
            batch_identifier: staging.batch_id.to_ascii_uppercase(),
            evidence_fingerprint: evidence_fingerprint(&staging),
            verified_item_count: staging.verified_item_count(),
        };
        let mut journal = Journal {
            manifest: saved.clone(),
            locations: stored.locations.clone(),
            persistence_failed: false,
            now: self.now,
            progress,
        };
        let referenced = match &saved.staging_evidence {
            Some(referenced) => {
                if !referenced.batch_identifier.eq_ignore_ascii_case(&actual.batch_identifier)
                    || referenced.evidence_fingerprint != actual.evidence_fingerprint
                    || referenced.verified_item_count != actual.verified_item_count
                {
                    bail!("The retained staging evidence does not match the saved workflow.");
                }
                referenced.clone()
            }
            None => {
                let repairable = matches!(
                    saved.stage,
                    Stage::Staging | Stage::Writing | Stage::Verifying | Stage::PreservationVerifying
                ) && saved.upload_checkpoint.is_none()
                    && saved.pending_receipt_identifier.is_none();
                if !repairable {
                    bail!(crate::tr!("This delivery no longer has verified retained staging available to resume."));
                }
                journal.set_verified_staging(actual.clone())?;
                actual
            }
        };
        if let (Some(pending_id), Some(pending_fp)) = (
            saved.pending_receipt_identifier.as_deref(),
            saved.pending_receipt_fingerprint.as_deref(),
        ) && let Some(existing) = self.recorder.receipt_for_batch(&referenced.batch_identifier)?
        {
            if !existing.id.eq_ignore_ascii_case(pending_id) || receipt_fingerprint(&existing) != pending_fp {
                bail!("The retained staging evidence does not match the saved workflow.");
            }
            journal.finish_sent(&existing.id)?;
            return Ok(Self::result(&journal, Some(&staging), None, Some(&existing)));
        }
        if self.cancel.load(Ordering::SeqCst) {
            journal.finish_cancelled();
            return Ok(Self::result(&journal, Some(&staging), None, None));
        }
        let checkpoint = saved.upload_checkpoint.clone();
        self.upload_and_record(&stored.plan, &staging, checkpoint.as_ref(), &mut journal)
    }

    fn upload_and_record(
        &self,
        plan: &DeliveryPlan,
        staging: &StagingBatchResult,
        resume: Option<&crate::delivery_journal::UploadCheckpoint>,
        journal: &mut Journal<'_>,
    ) -> Result<WorkflowResult> {
        let artifacts = match verified_artifacts(plan, staging) {
            Ok(a) => a,
            Err(_) => {
                journal.finish_failed(FailureCode::ResumeEvidenceMismatch);
                bail!("The retained staging evidence does not match the saved workflow.");
            }
        };
        journal.transition(Stage::Queued)?;
        let policy = journal.manifest.remote_stat_policy;
        let batch = staging.batch_id.clone();
        let now = || iso8601((self.now)());
        let uploaded = crate::delivery_upload::upload(
            plan,
            &plan.fingerprint,
            &batch,
            &artifacts,
            policy,
            resume,
            self.transport,
            self.cancel,
            &now,
            &mut |current, items| journal.record_upload(current, items, &batch),
        );
        let upload = match uploaded {
            Ok(u) => u,
            Err(_) => {
                journal.finish_failed(FailureCode::UploadRefused);
                return Ok(Self::result(journal, Some(staging), None, None));
            }
        };
        journal.set_checkpoint(&upload);
        if journal.persistence_failed {
            journal.persistence_failed = false;
            journal.finish_failed(FailureCode::ManifestPersistenceFailed);
            return Ok(Self::result(journal, Some(staging), Some(&upload), None));
        }
        match upload.status {
            UploadBatchStatus::Completed => {}
            UploadBatchStatus::Cancelled => {
                journal.finish_cancelled();
                return Ok(Self::result(journal, Some(staging), Some(&upload), None));
            }
            UploadBatchStatus::Failed => {
                journal.finish_failed(FailureCode::UploadFailed);
                return Ok(Self::result(journal, Some(staging), Some(&upload), None));
            }
        }
        if journal.transition(Stage::RecordingReceipt).is_err() {
            journal.persistence_failed = false;
            journal.finish_failed(FailureCode::ManifestPersistenceFailed);
            return Ok(Self::result(journal, Some(staging), Some(&upload), None));
        }
        let started_at = parse_iso8601(&journal.manifest.started_at).unwrap_or_else(|| (self.now)());
        let receipt = match assemble_receipt(
            plan,
            staging,
            &upload,
            started_at,
            (self.now)(),
            self.transport_security.clone(),
        ) {
            Ok(r) => r,
            Err(_) => {
                journal.finish_failed(FailureCode::ReceiptAssemblyFailed);
                return Ok(Self::result(journal, Some(staging), Some(&upload), None));
            }
        };
        if journal
            .set_pending_receipt(&receipt.id, &receipt_fingerprint(&receipt))
            .is_err()
        {
            journal.persistence_failed = false;
            journal.finish_failed(FailureCode::ManifestPersistenceFailed);
            return Ok(Self::result(journal, Some(staging), Some(&upload), Some(&receipt)));
        }
        if self.recorder.record(&receipt).is_err() {
            journal.finish_failed(FailureCode::ReceiptPersistenceFailed);
            return Ok(Self::result(journal, Some(staging), Some(&upload), Some(&receipt)));
        }
        if journal.finish_sent(&receipt.id).is_err() {
            journal.persistence_failed = false;
            journal.finish_failed(FailureCode::ManifestPersistenceFailed);
        }
        Ok(Self::result(journal, Some(staging), Some(&upload), Some(&receipt)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delivery_plan::tests::{TestDir, sample_plan};
    use crate::delivery_receipts::DeliveryReceiptStore;
    use crate::delivery_staging::tests::CopyRenderer;
    use crate::delivery_upload::tests::FakeTransport;
    use crate::delivery_upload::{RemoteObservation, UploadFailureCode};

    const WORKFLOW: &str = "3F2504E0-4F89-11D3-9A0C-0305E82C3301";

    #[test]
    fn receipt_warning_identifiers_are_path_free() {
        // SwiftUI PR #186: SwiftUI's IDs embed the source path; this app's use `:`.
        let issue = |id: &str, image_index| crate::delivery_plan::IssueSnapshot {
            id: id.into(),
            severity: "warning".into(),
            image_index,
            code: Value::Null,
        };
        let ids = receipt_warning_identifiers(&[
            issue("/Volumes/Card A/DCIM|x|y.raw|7|3", Some(2)),
            issue("batch|6|0", None),
            issue("unexpected id", None),
            issue("image-1:9:4", Some(1)),
        ]);
        assert_eq!(ids["/Volumes/Card A/DCIM|x|y.raw|7|3"], "warning.image-2.7.3");
        assert_eq!(ids["batch|6|0"], "warning.batch.6.0");
        assert_eq!(ids["unexpected id"], "warning.batch.issue-2");
        assert_eq!(ids["image-1:9:4"], "warning.image-1.9.4");
        for id in ids.values() {
            assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')), "{id}");
        }
    }

    struct Fixture {
        dir: TestDir,
        plan: DeliveryPlan,
        registry: Registry,
        receipts: DeliveryReceiptStore,
    }

    fn fixture(tag: &str) -> Fixture {
        let dir = TestDir::new(tag);
        let source = dir.path().join("photo.jpg");
        std::fs::write(&source, b"source bytes").unwrap();
        let plan = sample_plan(&source);
        let registry = Registry::at(dir.path().join("Delivery Workflows"));
        let receipts = DeliveryReceiptStore::in_dir(dir.path());
        Fixture { dir, plan, registry, receipts }
    }

    fn sftp() -> Option<TransportSecurity> {
        Some(TransportSecurity {
            protocol_kind: "sftp".into(),
            verification_enabled: true,
        })
    }

    fn run(
        f: &Fixture,
        transport: &FakeTransport,
        cancel: &AtomicBool,
        stages: &mut Vec<Stage>,
    ) -> WorkflowResult {
        let renderer = CopyRenderer { mismatch: vec![] };
        let coordinator = Coordinator {
            registry: &f.registry,
            renderer: &renderer,
            transport,
            recorder: &f.receipts,
            transport_security: sftp(),
            cancel,
            now: &Utc::now,
        };
        coordinator
            .start(
                &f.plan,
                &f.plan.fingerprint,
                &f.plan.profile,
                WORKFLOW,
                RemoteStatPolicy::AttemptIfAvailable,
                &mut |p| stages.push(p.stage),
            )
            .unwrap()
    }

    fn resume(f: &Fixture, transport: &FakeTransport) -> Result<WorkflowResult> {
        let renderer = CopyRenderer { mismatch: vec![] };
        let cancel = AtomicBool::new(false);
        Coordinator {
            registry: &f.registry,
            renderer: &renderer,
            transport,
            recorder: &f.receipts,
            transport_security: sftp(),
            cancel: &cancel,
            now: &Utc::now,
        }
        .resume(WORKFLOW, &mut |_| {})
    }

    #[test]
    fn delivers_records_receipt_and_marks_sent() {
        let f = fixture("wf-sent");
        let transport = FakeTransport {
            stat: Some(|len| RemoteObservation::Exists(Some(len))),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut stages = Vec::new();
        let result = run(&f, &transport, &cancel, &mut stages);
        assert_eq!(result.manifest.stage, Stage::Sent, "{:?}", result.manifest);
        for stage in [Stage::Staging, Stage::Verifying, Stage::Uploading, Stage::RemoteConfirming, Stage::RecordingReceipt, Stage::Sent] {
            assert!(stages.contains(&stage), "missing {stage:?} in {stages:?}");
        }
        assert_eq!(
            transport.files.lock().unwrap().get("/incoming/photo.jpg").map(Vec::as_slice),
            Some(&b"source bytes"[..])
        );

        // The receipt carries every evidence field and passes SwiftUI's validation.
        let receipt = result.receipt.unwrap();
        let stored = f.receipts.read(&receipt.id).unwrap();
        assert_eq!(stored.to_json(), receipt.to_json());
        assert_eq!(receipt_fingerprint(&stored), receipt_fingerprint(&receipt));
        stored.validate().unwrap();
        let item = &stored.items[0];
        assert_eq!(item.delivered_filename, "photo.jpg");
        assert_eq!(item.delivered_byte_size, 12);
        assert_eq!(item.source_identity.sha256, f.plan.items[0].source_revision.sha256);
        assert_eq!(item.metadata_verification.outcome, VerificationOutcome::Verified);
        assert_eq!(item.metadata_verification.controlled_field_identifiers.len(), 40);
        assert_eq!(item.remote_stat_acknowledgement.status, RemoteStatStatus::MatchesDeliveredByteSize);
        assert_eq!(item.remote_stat_acknowledgement.observed_byte_size, Some(12));
        assert_eq!(item.render_settings.quality, Some(90));
        assert_eq!(stored.accepted_warning_identifiers, vec!["warning.batch.9.0".to_string()]);
        assert_eq!(stored.destination.path, "/incoming");
        assert_eq!(stored.batch_identifier, result.staging.unwrap().batch_id);

        // The journal says sent, with the receipt, and SwiftUI's catalog view agrees.
        let catalog = f.registry.catalog().unwrap();
        assert_eq!(catalog[0].stage, Stage::Sent);
        assert_eq!(catalog[0].completed_item_count, 1);
        assert!(!catalog[0].can_resume());
        let manifest = f.registry.load(WORKFLOW).unwrap().manifest;
        assert_eq!(manifest.completed_receipt_identifier.as_deref(), Some(receipt.id.as_str()));
        assert!(resume(&f, &transport).is_err(), "a sent workflow cannot resume");
    }

    /// A workflow interrupted at any journal stage resumes from its verified staging, except a
    /// sent one; stages before verification is recorded repair the missing evidence reference.
    #[test]
    fn resume_from_every_journal_stage() {
        let all = [
            Stage::Queued,
            Stage::Staging,
            Stage::Writing,
            Stage::Verifying,
            Stage::PreservationVerifying,
            Stage::Uploading,
            Stage::RemoteConfirming,
            Stage::RecordingReceipt,
            Stage::Failed,
            Stage::Cancelled,
            Stage::Sent,
        ];
        for stage in all {
            let f = fixture("wf-stage");
            let transport = FakeTransport::default();
            transport
                .fail
                .lock()
                .unwrap()
                .insert("/incoming/photo.jpg".into(), UploadFailureCode::LoginDenied);
            let failed = run(&f, &transport, &AtomicBool::new(false), &mut Vec::new());
            assert_eq!(failed.manifest.stage, Stage::Failed);
            transport.fail.lock().unwrap().clear();

            // Rewrite the journal as if the app stopped at `stage`.
            let locations = f.registry.locations(WORKFLOW).unwrap();
            let mut manifest = locations.load_manifest().unwrap().unwrap();
            manifest.stage = stage;
            manifest.failure_code = (stage == Stage::Failed).then_some(FailureCode::UploadFailed);
            manifest.completed_receipt_identifier =
                (stage == Stage::Sent).then(|| crate::swift_codable::new_uuid());
            let before_verification = matches!(
                stage,
                Stage::Queued
                    | Stage::Staging
                    | Stage::Writing
                    | Stage::Verifying
                    | Stage::PreservationVerifying
            );
            if before_verification {
                manifest.staging_evidence = None;
                manifest.upload_checkpoint = None;
            }
            locations
                .save_manifest(&manifest)
                .unwrap_or_else(|e| panic!("{stage:?}: {e:#}"));

            let outcome = resume(&f, &transport);
            match stage {
                Stage::Sent | Stage::Queued => {
                    assert!(outcome.is_err(), "{stage:?} must not resume");
                    assert!(transport.files.lock().unwrap().is_empty());
                }
                _ => {
                    let resumed = outcome.unwrap_or_else(|e| panic!("{stage:?}: {e:#}"));
                    assert_eq!(resumed.manifest.stage, Stage::Sent, "{stage:?}");
                    assert!(resumed.manifest.staging_evidence.is_some(), "{stage:?}");
                    assert_eq!(f.receipts.list().unwrap().len(), 1, "{stage:?}");
                    let saved = f.registry.load(WORKFLOW).unwrap().manifest;
                    assert_eq!(saved.stage, Stage::Sent, "{stage:?}");
                }
            }
        }
    }

    #[test]
    fn upload_failure_then_resume_sends_only_the_rest() {
        let f = fixture("wf-resume");
        let transport = FakeTransport {
            stat: Some(|_| RemoteObservation::Missing),
            ..Default::default()
        };
        transport
            .fail
            .lock()
            .unwrap()
            .insert("/incoming/photo.jpg".into(), UploadFailureCode::LoginDenied);
        let cancel = AtomicBool::new(false);
        let result = run(&f, &transport, &cancel, &mut Vec::new());
        assert_eq!(result.manifest.stage, Stage::Failed);
        assert_eq!(result.manifest.failure_code, Some(FailureCode::UploadFailed));
        assert!(f.registry.catalog().unwrap()[0].can_resume());
        assert!(f.receipts.list().unwrap().is_empty());

        // Resume after "fixing the password": uploads, never re-renders.
        transport.fail.lock().unwrap().clear();
        let resumed = resume(&f, &transport).unwrap();
        assert_eq!(resumed.manifest.stage, Stage::Sent);
        let receipt = resumed.receipt.unwrap();
        assert_eq!(
            receipt.items[0].remote_stat_acknowledgement.status,
            RemoteStatStatus::NotVisibleAfterUpload
        );
        assert_eq!(f.receipts.list().unwrap().len(), 1);
    }

    #[test]
    fn resume_skips_checkpointed_items_and_closes_ambiguous_receipt_writes() {
        let f = fixture("wf-receipt");
        let transport = FakeTransport::default();
        let cancel = AtomicBool::new(false);
        let result = run(&f, &transport, &cancel, &mut Vec::new());
        assert_eq!(result.manifest.stage, Stage::Sent);
        assert_eq!(transport.uploads.lock().unwrap().len(), 1);

        // Simulate a crash between the receipt write and `finishSent`.
        let locations = f.registry.locations(WORKFLOW).unwrap();
        let mut manifest = locations.load_manifest().unwrap().unwrap();
        manifest.stage = Stage::RecordingReceipt;
        manifest.completed_receipt_identifier = None;
        locations.save_manifest(&manifest).unwrap();
        let resumed = resume(&f, &transport).unwrap();
        assert_eq!(resumed.manifest.stage, Stage::Sent);
        assert_eq!(resumed.receipt.unwrap().id, result.receipt.unwrap().id);
        assert_eq!(transport.uploads.lock().unwrap().len(), 1, "nothing re-uploaded");
        assert_eq!(f.receipts.list().unwrap().len(), 1, "no duplicate receipt");

        // Crash during upload with the item checkpointed: resume records without uploading.
        let mut manifest = locations.load_manifest().unwrap().unwrap();
        manifest.stage = Stage::Uploading;
        manifest.completed_receipt_identifier = None;
        manifest.pending_receipt_identifier = None;
        manifest.pending_receipt_fingerprint = None;
        locations.save_manifest(&manifest).unwrap();
        f.receipts.delete(&f.receipts.list().unwrap()[0].id).unwrap();
        let resumed = resume(&f, &transport).unwrap();
        assert_eq!(resumed.manifest.stage, Stage::Sent);
        assert_eq!(transport.uploads.lock().unwrap().len(), 1, "checkpoint skipped the item");
    }

    #[test]
    fn resume_repairs_the_staging_window_and_refuses_tampered_staging() {
        let f = fixture("wf-repair");
        let transport = FakeTransport::default();
        let cancel = AtomicBool::new(false);
        run(&f, &transport, &cancel, &mut Vec::new());
        let locations = f.registry.locations(WORKFLOW).unwrap();

        // Crash after the evidence document but before the manifest referenced it.
        let mut manifest = locations.load_manifest().unwrap().unwrap();
        manifest.stage = Stage::Verifying;
        manifest.staging_evidence = None;
        manifest.upload_checkpoint = None;
        manifest.pending_receipt_identifier = None;
        manifest.pending_receipt_fingerprint = None;
        manifest.completed_receipt_identifier = None;
        locations.save_manifest(&manifest).unwrap();
        f.receipts.delete(&f.receipts.list().unwrap()[0].id).unwrap();
        let resumed = resume(&f, &transport).unwrap();
        assert_eq!(resumed.manifest.stage, Stage::Sent);
        assert!(resumed.manifest.staging_evidence.is_some());

        // Changed staged bytes: resume refuses (the registry re-hashes them).
        let mut manifest = locations.load_manifest().unwrap().unwrap();
        manifest.stage = Stage::Failed;
        manifest.failure_code = Some(FailureCode::UploadFailed);
        manifest.completed_receipt_identifier = None;
        locations.save_manifest(&manifest).unwrap();
        let staged = f.registry.load(WORKFLOW).unwrap().staging_result.unwrap();
        let path = staged.directory().unwrap().join("photo.jpg");
        std::fs::write(&path, b"other bytes!").unwrap();
        assert!(resume(&f, &transport).is_err());
        let _ = &f.dir;
    }

    #[test]
    fn cancel_and_staging_failures_are_journaled() {
        let f = fixture("wf-cancel");
        let transport = FakeTransport::default();
        let cancel = AtomicBool::new(true);
        let result = run(&f, &transport, &cancel, &mut Vec::new());
        assert_eq!(result.manifest.stage, Stage::Cancelled);
        assert!(transport.uploads.lock().unwrap().is_empty());
        let summary = &f.registry.catalog().unwrap()[0];
        assert_eq!(summary.stage, Stage::Cancelled);
        assert!(!summary.can_resume(), "nothing was staged");

        let g = fixture("wf-mismatch");
        let renderer = CopyRenderer { mismatch: vec!["headline".into()] };
        let never = AtomicBool::new(false);
        let result = Coordinator {
            registry: &g.registry,
            renderer: &renderer,
            transport: &transport,
            recorder: &g.receipts,
            transport_security: None,
            cancel: &never,
            now: &Utc::now,
        }
        .start(&g.plan, &g.plan.fingerprint, &g.plan.profile, WORKFLOW, RemoteStatPolicy::NotRequested, &mut |_| {})
        .unwrap();
        assert_eq!(result.manifest.stage, Stage::Failed);
        assert_eq!(result.manifest.failure_code, Some(FailureCode::StagingFailed));
        assert_eq!(FailureCode::StagingFailed.title(), "Staging failed");
    }

    #[test]
    fn transport_security_follows_ftp_connection_rules() {
        let sftp = serde_json::json!({"useSFTP": true, "allowInsecureHostVerification": false});
        assert_eq!(transport_security(&sftp).protocol_kind, "sftp");
        assert!(!requires_insecure_acknowledgement(&sftp));
        let ftp = serde_json::json!({"useSFTP": false, "useTLS": false});
        assert!(requires_insecure_acknowledgement(&ftp));
        let acknowledged = serde_json::json!({
            "useTLS": false,
            "firstUploadAcknowledgedSecurity": {"protocolKind": "ftp", "verificationEnabled": false}
        });
        assert!(!requires_insecure_acknowledgement(&acknowledged));
        let ftps_off = serde_json::json!({"useTLS": true, "allowInsecureHostVerification": true});
        assert_eq!(
            transport_security(&ftps_off).evidence_description(),
            "FTPS · verification off"
        );
    }
}
