//! SwiftUI's Deadline Workspace (`DeadlineWorkspaceView`, `DeadlineDeliveryExecutionModel`) in
//! the Deliver pane: live preflight, the Select › Caption › Verify › Send strip, the overview,
//! planned outputs with filters, Fix Next, warning acceptance, the Confirm Delivery sheet, the
//! staged delivery with progress, Cancel and Resume, and the receipt list.
//!
//! Preflight runs off the main thread whenever its inputs change (checked once a second while
//! the Deliver pane shows). Delivery runs `delivery_workflow::Coordinator` on a background
//! thread with the shared `Delivery Workflows` registry, so a delivery SwiftUI retained can be
//! resumed here and the other way round. The receipt list reloads when `receipts.json`
//! changes, whichever app wrote it.

use super::*;
use crate::deadline_preflight::{
    self as preflight, C2paConsequence, LiveInputs, LiveItem, PreflightRun, Severity,
    VoiceMemoState,
};
use crate::deadline_profile_store::{DeadlineProfileStore, SwiftDeadlineProfile};
use crate::delivery_journal::{FailureCode, Registry, RemoteStatPolicy, Stage, WorkflowSummary};
use crate::delivery_plan::DeliveryPlan;
use crate::delivery_receipt::TransportSecurity;
use crate::delivery_upload::{UploadBatchResult, UploadBatchStatus, UploadItemStage};
use crate::delivery_workflow::{WorkflowProgress, WorkflowResult};
use crate::list_watcher::{FileStamp, LIST_WATCH_INTERVAL};

/// `DeadlineWorkspaceFilter`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DeadlineFilter {
    #[default]
    Blockers,
    Warnings,
    Ready,
}

impl DeadlineFilter {
    const ALL: [Self; 3] = [Self::Blockers, Self::Warnings, Self::Ready];

    fn title(self) -> &'static str {
        match self {
            Self::Blockers => tr!("Blockers"),
            Self::Warnings => tr!("Warnings"),
            Self::Ready => tr!("Ready"),
        }
    }

    /// SwiftUI `DeadlineResultFilter.emptyTitle`.
    fn empty_title(self) -> &'static str {
        match self {
            Self::Blockers => tr!("No Blockers"),
            Self::Warnings => tr!("No Warnings"),
            Self::Ready => tr!("No Ready"),
        }
    }
}

/// `DeadlineDeliveryExecutionModel.State`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum DeliveryState {
    #[default]
    Idle,
    AwaitingWarningAcceptance(Vec<String>),
    Preparing,
    AwaitingConfirmation,
    Executing(Option<WorkflowProgress>),
    Sent(String),
    Failed(Option<FailureCode>),
    Cancelled,
}

/// `DeadlinePreparedDeliveryBatch` plus its confirmation facts.
#[derive(Clone, Debug)]
pub(crate) struct PreparedDelivery {
    workflow_identifier: String,
    plan: DeliveryPlan,
    c2pa: Vec<C2paConsequence>,
    transport_security: Option<TransportSecurity>,
    requires_insecure_acknowledgement: bool,
}

/// What a preflight describes; a difference makes it stale.
#[derive(Clone, Debug, PartialEq)]
struct InputKey {
    profile_id: String,
    profiles: FileStamp,
    /// Path, metadata, and the metadata sidecar's modification time (pending writes).
    items: Vec<(PathBuf, PhotoMetadata, Option<std::time::SystemTime>)>,
    export: String,
    connections: Vec<String>,
}

#[derive(Default)]
pub(crate) struct DeadlineWorkspace {
    run: Option<Arc<PreflightRun>>,
    run_key: Option<InputKey>,
    /// Set by the watcher when the inputs no longer match `run_key` (render never hashes them).
    stale: bool,
    evaluating: bool,
    preflight_error: Option<String>,
    filter: DeadlineFilter,
    state: DeliveryState,
    accepted_warning_ids: BTreeSet<String>,
    prepared: Option<PreparedDelivery>,
    can_resume: bool,
    error: Option<String>,
    upload_failure_summary: Option<String>,
    cancel: Arc<AtomicBool>,
    workflows: Vec<WorkflowSummary>,
    workflows_error: Option<String>,
    workflows_loaded: bool,
}

impl DeadlineWorkspace {
    fn is_busy(&self) -> bool {
        matches!(self.state, DeliveryState::Preparing | DeliveryState::Executing(_))
    }

    fn can_begin_new_batch(&self) -> bool {
        matches!(
            self.state,
            DeliveryState::Idle
                | DeliveryState::Sent(_)
                | DeliveryState::Failed(_)
                | DeliveryState::Cancelled
        )
    }

    /// `synchronizePreflight`: a new preflight clears acceptance and any unconfirmed batch.
    fn synchronize(&mut self) {
        if matches!(self.state, DeliveryState::Executing(_)) {
            return;
        }
        self.accepted_warning_ids.clear();
        self.prepared = None;
        self.can_resume = false;
        self.error = None;
        self.upload_failure_summary = None;
        self.state = DeliveryState::Idle;
    }

    fn reset_completed_batch_acceptance(&mut self) {
        if !self.can_resume {
            self.prepared = None;
            self.accepted_warning_ids.clear();
        }
    }
}

/// `DeadlineSendAvailability`.
enum SendAvailability {
    Ready(usize),
    Evaluating,
    WorkflowBusy,
    ResumeRequired,
    AwaitingUserAction,
    MissingPreflight,
    StalePreflight,
    Blocked(usize),
    UnsupportedWriteStrategy,
    EmptySelection,
}

impl SendAvailability {
    fn is_enabled(&self) -> bool {
        matches!(self, Self::Ready(_))
    }

    fn summary(&self) -> String {
        match self {
            Self::Ready(0) => tr!("Eligible to send").into(),
            Self::Ready(1) => tr!("Eligible after reviewing 1 warning").into(),
            Self::Ready(n) => tr!("Eligible after reviewing %lld warnings", n),
            Self::Evaluating => tr!("Waiting for preflight to finish").into(),
            Self::WorkflowBusy => tr!("A delivery operation is in progress").into(),
            Self::ResumeRequired => tr!("Resume or remove the retained delivery first").into(),
            Self::AwaitingUserAction => tr!("Complete the open warning or confirmation step").into(),
            Self::MissingPreflight => tr!("Run preflight for a saved profile and selection").into(),
            Self::StalePreflight => tr!("Run preflight again because the inputs changed").into(),
            Self::Blocked(1) => tr!("Resolve 1 blocker before sending").into(),
            Self::Blocked(n) => tr!("Resolve %lld blockers before sending", n),
            Self::UnsupportedWriteStrategy => {
                tr!("Choose staged-copy metadata writes in the profile").into()
            }
            Self::EmptySelection => tr!("Select at least one image").into(),
        }
    }
}

/// `DeadlineWorkspaceStage` statuses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StageStatus {
    Complete,
    Current,
    Locked,
}

fn issue_case(code: &serde_json::Value) -> &str {
    code.as_object()
        .and_then(|o| o.keys().next())
        .map(String::as_str)
        .unwrap_or_default()
}

/// `uploadFailureSummary(_:plan:)`.
pub(crate) fn upload_failure_summary(result: &UploadBatchResult, plan: &DeliveryPlan) -> Option<String> {
    let undelivered: Vec<_> = result
        .items
        .iter()
        .filter(|i| i.stage != UploadItemStage::Sent)
        .collect();
    if undelivered.is_empty() || result.status == UploadBatchStatus::Completed {
        return None;
    }
    let name = |index: usize| {
        plan.items
            .iter()
            .find(|i| i.item_index == index)
            .map(|i| i.output_filename.clone())
            .unwrap_or_else(|| tr!("Item %lld", index + 1))
    };
    let failed: Vec<String> = undelivered
        .iter()
        .filter_map(|i| {
            i.failure
                .map(|code| format!("{} — {}", name(i.item_index), code.user_message()))
        })
        .collect();
    let not_attempted = undelivered.len() - failed.len();
    let mut parts = Vec::new();
    if !failed.is_empty() {
        parts.push(failed.iter().take(5).cloned().collect::<Vec<_>>().join("; "));
    }
    if failed.len() > 5 {
        parts.push(tr!("and %lld more failed", failed.len() - 5));
    }
    if not_attempted > 0 {
        parts.push(tr!("%lld not sent", not_attempted));
    }
    let details = parts.join("; ");
    Some(if result.items.len() == 1 {
        tr!(
            "%lld of %lld photo was not delivered: %@. Resume re-sends only these.",
            undelivered.len(),
            result.items.len(),
            details
        )
    } else {
        tr!(
            "%lld of %lld photos were not delivered: %@. Resume re-sends only these.",
            undelivered.len(),
            result.items.len(),
            details
        )
    })
}

/// `voiceMemoSummary(_:policy:)`.
fn voice_memo_summary(state: &VoiceMemoState, policy: &str) -> String {
    match (policy, state) {
        ("exclude", VoiceMemoState::Available { .. }) => tr!("Voice memo: excluded").into(),
        ("exclude", _) => tr!("Voice memo: not delivered").into(),
        (_, VoiceMemoState::Available { memo, .. }) => tr!(
            "Voice memo: include %@",
            memo.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
        ),
        ("includeWhenAvailable", VoiceMemoState::None) => tr!("Voice memo: none").into(),
        ("includeWhenAvailable", VoiceMemoState::Missing(_)) => {
            tr!("Voice memo: missing, skipped").into()
        }
        ("includeWhenAvailable", VoiceMemoState::Invalid) => {
            tr!("Voice memo: unverified, skipped").into()
        }
        (_, VoiceMemoState::None) => tr!("Voice memo: required, none found").into(),
        (_, VoiceMemoState::Missing(_)) => tr!("Voice memo: required, missing").into(),
        (_, VoiceMemoState::Invalid) => tr!("Voice memo: required, unverified").into(),
    }
}

fn byte_count(bytes: i64) -> String {
    let b = bytes as f64;
    if b >= 1_000_000_000.0 {
        tr!("%.1f GB", b / 1_000_000_000.0)
    } else if b >= 1_000_000.0 {
        tr!("%.1f MB", b / 1_000_000.0)
    } else if b >= 1_000.0 {
        tr!("%.0f KB", b / 1_000.0)
    } else {
        tr!("%lld bytes", bytes)
    }
}

impl PhotoApp {
    fn deadline_swift_profile(&self) -> Option<SwiftDeadlineProfile> {
        let id = self.deadline_profiles.get(self.active_deadline_profile_idx)?.id.clone();
        let library = DeadlineProfileStore::shared().snapshot().ok()?;
        library.profiles.into_iter().find(|p| p.id() == id)
    }

    fn deadline_input_key(&self) -> Option<InputKey> {
        let profile = self.deadline_profiles.get(self.active_deadline_profile_idx)?;
        let (indices, _, _, _) = self.deliver_queue_indices();
        let items = indices
            .iter()
            .filter_map(|&i| self.photos.get(i))
            .map(|p| {
                (
                    p.path.clone(),
                    self.metadata_map.get(&p.path).cloned().unwrap_or_default(),
                    crate::metadata_sidecar::sidecar_path(&p.path)
                        .and_then(|s| std::fs::metadata(s).ok())
                        .and_then(|m| m.modified().ok()),
                )
            })
            .collect();
        Some(InputKey {
            profile_id: profile.id.clone(),
            profiles: FileStamp::of(&DeadlineProfileStore::shared().path),
            items,
            export: serde_json::to_string(&self.export_preset).unwrap_or_default(),
            connections: self.deadline_connection_ids(),
        })
    }

    fn deadline_connection_ids(&self) -> Vec<String> {
        self.upload_destinations
            .iter()
            .filter(|d| !matches!(d.protocol, UploadProtocol::LocalFolder))
            .map(|d| d.id.clone())
            .collect()
    }

    fn deadline_preflight_is_current(&self) -> bool {
        self.deadline.run_key.is_some() && self.deadline.run_key == self.deadline_input_key()
    }

    /// Polls `receipts.json` (SwiftUI reloads receipts after its own deliveries only) and keeps
    /// the live preflight current while the Deliver pane shows.
    pub(crate) fn start_deadline_watcher(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let receipts = crate::delivery_receipt::shared_path();
            let mut stamp = FileStamp::of(&receipts);
            loop {
                cx.background_executor().timer(LIST_WATCH_INTERVAL).await;
                let now = FileStamp::of(&receipts);
                let receipts_changed = now != stamp;
                stamp = now;
                let alive = this.update(cx, |app, cx| {
                    if receipts_changed {
                        app.reload_delivery_receipts();
                        cx.notify();
                    }
                    if app.mode == ViewMode::Deliver {
                        if !app.deadline.workflows_loaded {
                            app.reload_delivery_workflows();
                            cx.notify();
                        }
                        app.refresh_deadline_preflight_if_stale(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn reload_delivery_receipts(&mut self) {
        match crate::delivery_receipts::DeliveryReceiptStore::shared().list() {
            Ok(list) => self.delivery_receipts = list,
            Err(err) => eprintln!("[receipts] {err:#}"),
        }
    }

    fn reload_delivery_workflows(&mut self) {
        self.deadline.workflows_loaded = true;
        match Registry::shared().catalog() {
            Ok(list) => {
                self.deadline.workflows = list;
                self.deadline.workflows_error = None;
            }
            Err(err) => {
                self.deadline.workflows.clear();
                self.deadline.workflows_error = Some(err.to_string());
            }
        }
    }

    fn refresh_deadline_preflight_if_stale(&mut self, cx: &mut Context<Self>) {
        let key = self.deadline_input_key();
        let stale = key != self.deadline.run_key;
        if stale != self.deadline.stale {
            self.deadline.stale = stale;
            cx.notify();
        }
        if self.deadline.evaluating || self.deadline.is_busy() {
            return;
        }
        if key.is_none() {
            if self.deadline.run.is_some() {
                self.deadline.run = None;
                self.deadline.run_key = None;
                self.deadline.synchronize();
                cx.notify();
            }
            return;
        }
        if key != self.deadline.run_key {
            self.run_deadline_preflight(cx);
        }
    }

    fn deadline_live_inputs(&self, profile: SwiftDeadlineProfile) -> LiveInputs {
        let (indices, _, _, _) = self.deliver_queue_indices();
        let items: Vec<LiveItem> = indices
            .iter()
            .filter_map(|&i| self.photos.get(i))
            .map(|p| LiveItem {
                path: p.path.clone(),
                metadata: self.metadata_map.get(&p.path).cloned().unwrap_or_default(),
                technical: self.technical_map.get(&p.path).cloned().unwrap_or_default(),
            })
            .collect();
        let rename_presets: Vec<_> = crate::rename_recipe_store::RenameRecipeStore::shared()
            .snapshot()
            .map(|library| {
                library
                    .presets
                    .into_iter()
                    .map(|p| (p.id.clone(), p.recipe.clone(), p.collision_choice))
                    .collect()
            })
            .unwrap_or_default();
        let mut recipes = preflight::Resources::default();
        for (id, recipe, collision) in &rename_presets {
            for key in [id.to_ascii_uppercase(), id.to_ascii_lowercase()] {
                recipes.rename_recipes.insert(key, (recipe.clone(), *collision));
            }
        }
        let rename_plan = match preflight::resolve_rename(&profile, &recipes) {
            Some(Ok((recipe, collision))) => Some(crate::rename::build_rename_plan(
                &self.photos,
                &indices,
                &self.metadata_map,
                &self.technical_map,
                &crate::rename::RenameSettings {
                    recipe: &recipe,
                    collision,
                    include_linked_pairs: false,
                },
            )),
            _ => None,
        };
        LiveInputs {
            profile,
            items,
            template_ids: self.templates.iter().map(|t| t.id.clone()).collect(),
            current_export: crate::delivery_plan::ExportSnapshot::from_preset(&self.export_preset),
            connection_ids: self.deadline_connection_ids(),
            rename_presets,
            rename_plan,
            rename_directory: self.current_dir.clone(),
            staging_root: Some(crate::app_paths::swift_app_support_dir().join("DeliveryStaging")),
            approved_keywords_list_exists: super::structured_lists::lists_root()
                .join(crate::swift_lists::APPROVED_KEYWORDS_REL_PATH)
                .is_file(),
        }
    }

    pub(crate) fn run_deadline_preflight(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.deadline_input_key() else {
            return;
        };
        let Some(profile) = self.deadline_swift_profile() else {
            self.deadline.run = None;
            self.deadline.run_key = None;
            self.deadline.preflight_error =
                Some(tr!("The selected deadline profile could not be loaded.").into());
            cx.notify();
            return;
        };
        let inputs = self.deadline_live_inputs(profile);
        self.deadline.evaluating = true;
        self.deadline.preflight_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let run = cx
                .background_executor()
                .spawn(async move { preflight::capture(&inputs) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.deadline.evaluating = false;
                let changed = app
                    .deadline
                    .run
                    .as_ref()
                    .is_none_or(|old| old.revision != run.revision || old.report != run.report);
                app.deadline.run = Some(Arc::new(run));
                app.deadline.run_key = Some(key);
                app.deadline.stale = false;
                if changed {
                    app.deadline.synchronize();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn deadline_send_availability(&self) -> SendAvailability {
        let ws = &self.deadline;
        if ws.evaluating {
            return SendAvailability::Evaluating;
        }
        if ws.is_busy() {
            return SendAvailability::WorkflowBusy;
        }
        if ws.can_resume {
            return SendAvailability::ResumeRequired;
        }
        if !ws.can_begin_new_batch() {
            return SendAvailability::AwaitingUserAction;
        }
        let Some(run) = &ws.run else {
            return SendAvailability::MissingPreflight;
        };
        if ws.stale {
            return SendAvailability::StalePreflight;
        }
        if run.report.is_blocked() {
            return SendAvailability::Blocked(run.report.count(Severity::Blocker));
        }
        if run.request.profile.to_json().get("metadataWriteStrategy").and_then(|v| v.as_str())
            != Some("stagedCopies")
        {
            return SendAvailability::UnsupportedWriteStrategy;
        }
        if run.request.items.is_empty() {
            return SendAvailability::EmptySelection;
        }
        SendAvailability::Ready(run.report.count(Severity::Warning))
    }

    /// `requestSend`.
    fn deadline_request_send(&mut self, cx: &mut Context<Self>) {
        self.deadline.stale = !self.deadline_preflight_is_current();
        let availability = self.deadline_send_availability();
        let Some(run) = self.deadline.run.clone() else {
            return;
        };
        if !availability.is_enabled() {
            self.deadline.error = Some(if run.report.is_blocked() {
                tr!("Resolve every preflight blocker before sending.").into()
            } else {
                tr!("Run preflight again before sending.").into()
            });
            cx.notify();
            return;
        }
        let warnings = run.report.warning_ids();
        if warnings.iter().cloned().collect::<BTreeSet<_>>() != self.deadline.accepted_warning_ids {
            self.deadline.state = DeliveryState::AwaitingWarningAcceptance(warnings);
            self.deadline.error = None;
            cx.notify();
            return;
        }
        self.deadline_prepare(cx);
    }

    fn deadline_accept_warnings(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &self.deadline.run {
            self.deadline.accepted_warning_ids = run.report.warning_ids().into_iter().collect();
        }
        self.deadline_prepare(cx);
    }

    fn deadline_reject_warnings(&mut self, cx: &mut Context<Self>) {
        self.deadline.accepted_warning_ids.clear();
        self.deadline.prepared = None;
        self.deadline.state = DeliveryState::Idle;
        cx.notify();
    }

    /// `prepare`: freezes the exact plan off the main thread, then asks for confirmation.
    fn deadline_prepare(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.deadline.run.clone() else {
            return;
        };
        if !self.deadline_preflight_is_current() || run.report.is_blocked() {
            self.deadline.error = Some(tr!("Run preflight again before sending.").into());
            self.deadline.state = DeliveryState::Idle;
            cx.notify();
            return;
        }
        if run
            .request
            .items
            .iter()
            .any(|i| crate::pending_metadata::has_pending(&i.source_path))
        {
            self.deadline.error = Some(tr!("Run preflight again before sending.").into());
            self.deadline.state = DeliveryState::Idle;
            cx.notify();
            return;
        }
        let current: Vec<serde_json::Value> = run
            .request
            .items
            .iter()
            .map(|i| {
                let meta = self.metadata_map.get(&i.source_path).cloned().unwrap_or_default();
                crate::iptc_json::to_record(&meta, None)
            })
            .collect();
        let accepted = self.deadline.accepted_warning_ids.clone();
        self.deadline.state = DeliveryState::Preparing;
        self.deadline.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let frozen = cx
                .background_executor()
                .spawn({
                    let run = run.clone();
                    async move { preflight::freeze(&run, &current, &accepted) }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.deadline.state != DeliveryState::Preparing
                    || !app
                        .deadline
                        .run
                        .as_ref()
                        .is_some_and(|now| Arc::ptr_eq(now, &run))
                {
                    return;
                }
                match frozen {
                    Ok(plan) => {
                        let connection = crate::swift_ftp::shared().and_then(|store| {
                            store.connection_json(&plan.destination.connection_identifier)
                        });
                        let transport_security = connection
                            .as_ref()
                            .map(crate::delivery_workflow::transport_security);
                        let requires_insecure_acknowledgement = connection
                            .as_ref()
                            .is_some_and(crate::delivery_workflow::requires_insecure_acknowledgement);
                        app.deadline.prepared = Some(PreparedDelivery {
                            workflow_identifier: crate::swift_codable::new_uuid(),
                            c2pa: run.request.items.iter().map(|i| i.c2pa).collect(),
                            plan,
                            transport_security,
                            requires_insecure_acknowledgement,
                        });
                        app.deadline.can_resume = false;
                        app.deadline.state = DeliveryState::AwaitingConfirmation;
                    }
                    Err(err) => {
                        app.deadline.accepted_warning_ids.clear();
                        app.deadline.error = Some(err.to_string());
                        app.deadline.state = DeliveryState::Idle;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn deadline_cancel_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.deadline.state == DeliveryState::AwaitingConfirmation {
            self.deadline.prepared = None;
            self.deadline.accepted_warning_ids.clear();
            self.deadline.state = DeliveryState::Idle;
            cx.notify();
        }
    }

    /// `confirmAndStart`.
    fn deadline_confirm_and_start(&mut self, cx: &mut Context<Self>) {
        let Some(prepared) = self.deadline.prepared.clone() else {
            return;
        };
        if self.deadline.state != DeliveryState::AwaitingConfirmation {
            return;
        }
        if prepared.requires_insecure_acknowledgement {
            let acknowledged = prepared
                .transport_security
                .as_ref()
                .filter(|s| crate::delivery_workflow::is_insecure(s))
                .zip(crate::swift_ftp::shared())
                .is_some_and(|(security, store)| {
                    store
                        .acknowledge_first_upload(
                            &prepared.plan.destination.connection_identifier,
                            &crate::delivery_workflow::security_json(security),
                        )
                        .is_ok()
                });
            if !acknowledged {
                self.deadline.error = Some(
                    tr!("The insecure connection changed or could not be acknowledged. Review it and confirm again.")
                        .into(),
                );
                cx.notify();
                return;
            }
        }
        self.deadline_execute(prepared, false, cx);
    }

    fn deadline_request_cancellation(&mut self, cx: &mut Context<Self>) {
        if matches!(self.deadline.state, DeliveryState::Executing(_)) {
            self.deadline.cancel.store(true, Ordering::SeqCst);
            cx.notify();
        }
    }

    fn deadline_resume(&mut self, cx: &mut Context<Self>) {
        match self.deadline.prepared.clone().filter(|_| self.deadline.can_resume) {
            Some(prepared) => self.deadline_execute(prepared, true, cx),
            None => {
                self.deadline.error =
                    Some(tr!("No exact verified staged delivery is available to resume.").into());
                cx.notify();
            }
        }
    }

    /// `recover(workflowIdentifier:)`: loads the delivery picked in the retained list.
    fn deadline_recover_workflow(&mut self, identifier: String, cx: &mut Context<Self>) {
        if self.deadline.is_busy() {
            self.deadline.error =
                Some(tr!("No exact verified staged delivery is available to resume.").into());
            cx.notify();
            return;
        }
        match Registry::shared().load(&identifier) {
            Ok(stored) if stored.staging_result.is_some() => {
                let connection = crate::swift_ftp::shared().and_then(|store| {
                    store.connection_json(&stored.plan.destination.connection_identifier)
                });
                self.deadline.prepared = Some(PreparedDelivery {
                    workflow_identifier: stored.identifier.clone(),
                    c2pa: Vec::new(),
                    transport_security: connection
                        .as_ref()
                        .map(crate::delivery_workflow::transport_security),
                    requires_insecure_acknowledgement: false,
                    plan: stored.plan,
                });
                self.deadline.can_resume = true;
                self.deadline.state = DeliveryState::Failed(None);
                self.deadline.error = None;
            }
            _ => {
                self.deadline.prepared = None;
                self.deadline.can_resume = false;
                self.deadline.error =
                    Some(tr!("No exact verified staged delivery is available to resume.").into());
                self.deadline.state = DeliveryState::Failed(None);
            }
        }
        cx.notify();
    }

    fn deadline_remove_workflow(&mut self, identifier: String, cx: &mut Context<Self>) {
        if self
            .deadline
            .prepared
            .as_ref()
            .is_some_and(|p| p.workflow_identifier.eq_ignore_ascii_case(&identifier))
        {
            if self.deadline.is_busy() {
                return;
            }
            self.deadline.prepared = None;
            self.deadline.can_resume = false;
            if self.deadline.state == DeliveryState::Failed(None) {
                self.deadline.state = DeliveryState::Idle;
            }
        }
        if let Err(err) = Registry::shared().remove(&identifier) {
            self.deadline.error = Some(err.to_string());
        }
        self.reload_delivery_workflows();
        cx.notify();
    }

    /// `execute(_:resume:)`: runs the coordinator off the main thread, polling its progress.
    fn deadline_execute(&mut self, prepared: PreparedDelivery, resume: bool, cx: &mut Context<Self>) {
        let wanted = crate::swift_codable::normalize_uuid(&prepared.plan.destination.connection_identifier);
        let destination = self
            .upload_destinations
            .iter()
            .find(|d| {
                !matches!(d.protocol, UploadProtocol::LocalFolder)
                    && crate::swift_codable::normalize_uuid(&d.id) == wanted
            })
            .cloned();
        let Some(destination) = destination else {
            self.deadline.error = Some(tr!("The deadline destination connection is not configured.").into());
            cx.notify();
            return;
        };
        let decoder = self.decoder.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.deadline.cancel = cancel.clone();
        self.deadline.error = None;
        self.deadline.upload_failure_summary = None;
        self.deadline.state = DeliveryState::Executing(None);
        cx.notify();

        let progress: Arc<Mutex<Option<WorkflowProgress>>> = Arc::new(Mutex::new(None));
        let outcome: Arc<Mutex<Option<anyhow::Result<WorkflowResult>>>> = Arc::new(Mutex::new(None));
        {
            let progress = progress.clone();
            let outcome = outcome.clone();
            let prepared = prepared.clone();
            cx.background_executor()
                .spawn(async move {
                    let registry = Registry::shared();
                    let renderer = crate::delivery_staging::ExportRenderer { decoder };
                    let transport = crate::delivery_upload::CurlTransport { destination };
                    let recorder = crate::delivery_receipts::DeliveryReceiptStore::shared();
                    let now = chrono::Utc::now;
                    let coordinator = crate::delivery_workflow::Coordinator {
                        registry: &registry,
                        renderer: &renderer,
                        transport: &transport,
                        recorder: &recorder,
                        transport_security: prepared.transport_security.clone(),
                        cancel: &cancel,
                        now: &now,
                    };
                    let mut report = |p: &WorkflowProgress| {
                        *progress.lock().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
                    };
                    let result = if resume {
                        coordinator.resume(&prepared.workflow_identifier, &mut report)
                    } else {
                        coordinator.start(
                            &prepared.plan,
                            &prepared.plan.fingerprint,
                            &prepared.plan.profile,
                            &prepared.workflow_identifier,
                            RemoteStatPolicy::AttemptIfAvailable,
                            &mut report,
                        )
                    };
                    *outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
                })
                .detach();
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let latest = progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let finished = outcome.lock().unwrap_or_else(|e| e.into_inner()).take();
                let alive = this.update(cx, |app, cx| {
                    if let Some(latest) = latest
                        && matches!(app.deadline.state, DeliveryState::Executing(_))
                    {
                        app.deadline.state = DeliveryState::Executing(Some(latest));
                        cx.notify();
                    }
                    if let Some(result) = finished {
                        app.deadline_finish_execution(prepared.clone(), result, cx);
                        return false;
                    }
                    true
                });
                if !alive.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn deadline_finish_execution(
        &mut self,
        prepared: PreparedDelivery,
        result: anyhow::Result<WorkflowResult>,
        cx: &mut Context<Self>,
    ) {
        let ws = &mut self.deadline;
        match result {
            Ok(result) => {
                let sent = result.manifest.stage == Stage::Sent;
                ws.can_resume = result.manifest.staging_evidence.is_some() && !sent;
                ws.upload_failure_summary = result
                    .upload
                    .as_ref()
                    .and_then(|u| upload_failure_summary(u, &prepared.plan));
                match result.manifest.stage {
                    Stage::Sent => {
                        ws.state = DeliveryState::Sent(
                            result.manifest.completed_receipt_identifier.clone().unwrap_or_default(),
                        );
                        ws.can_resume = false;
                        ws.prepared = None;
                        ws.accepted_warning_ids.clear();
                    }
                    Stage::Cancelled => {
                        ws.state = DeliveryState::Cancelled;
                        ws.prepared = Some(prepared);
                        ws.reset_completed_batch_acceptance();
                    }
                    Stage::Failed => {
                        ws.state = DeliveryState::Failed(result.manifest.failure_code);
                        ws.error = Some(
                            tr!("Delivery did not complete. Verified staged evidence was retained.")
                                .into(),
                        );
                        ws.prepared = Some(prepared);
                        ws.reset_completed_batch_acceptance();
                    }
                    _ => {
                        ws.state = DeliveryState::Failed(None);
                        ws.error = Some(
                            tr!("Delivery did not complete. Verified staged evidence was retained.")
                                .into(),
                        );
                        ws.prepared = Some(prepared);
                        ws.reset_completed_batch_acceptance();
                    }
                }
            }
            Err(err) => {
                eprintln!("[delivery] {err:#}");
                ws.can_resume = false;
                ws.state = DeliveryState::Failed(None);
                ws.error =
                    Some(tr!("Delivery did not complete. Verified staged evidence was retained.").into());
                ws.reset_completed_batch_acceptance();
            }
        }
        self.reload_delivery_receipts();
        self.reload_delivery_workflows();
        cx.notify();
    }

    /// Fix Next / row click: open where the issue can be addressed (SwiftUI's remediation
    /// destinations: the image in Caption, the source image, or the profile settings).
    fn deadline_fix_issue(&mut self, image_index: Option<usize>, code: &serde_json::Value, cx: &mut Context<Self>) {
        let case = issue_case(code);
        let path = image_index.and_then(|i| {
            self.deadline
                .run
                .as_ref()
                .and_then(|run| run.request.items.get(i))
                .map(|item| item.source_path.clone())
        });
        let caption = matches!(
            case,
            "metadataValidation"
                | "unresolvedVariable"
                | "sidecarPending"
                | "sidecarFailed"
                | "staleDescriptiveMetadataConflict"
                | "voiceMemoExcluded"
                | "voiceMemoIncluded"
                | "voiceMemoUnavailable"
        );
        let source = matches!(
            case,
            "sourceUnavailable"
                | "sourceUnreadable"
                | "sourceWritabilityUnknown"
                | "sourceNotWritable"
                | "unsupportedSourceFormat"
                | "sourceCannotDecode"
                | "invalidSourceDimensions"
        );
        if let Some(path) = path.filter(|_| caption || source)
            && let Some(index) = self.photos.iter().position(|p| p.path == path)
        {
            self.selected_indices = std::iter::once(index).collect();
            self.primary_index = Some(index);
            self.sync_form_from_selection();
            if caption {
                self.set_main_view_mode(ViewMode::Caption);
            }
            cx.notify();
            return;
        }
        if case.starts_with("unavailable")
            || matches!(
                case,
                "missingExportConfiguration"
                    | "exportCapabilitiesUnknown"
                    | "invalidExportQuality"
                    | "invalidMaximumOutputByteCount"
                    | "exportWillDownscale"
                    | "outputSizeEstimateUnknown"
                    | "estimatedOutputExceedsMaximum"
                    | "deliverySizeUnknown"
            )
        {
            self.active_drawer = ActiveDrawer::Export;
            cx.notify();
            return;
        }
        self.open_deadline_profiles_sheet(cx);
    }

    fn deadline_fix_next(&mut self, cx: &mut Context<Self>) {
        let next = self.deadline.run.as_ref().and_then(|run| {
            run.report
                .next_issue()
                .filter(|i| i.severity != Severity::Information)
                .map(|i| (i.image_index, i.code.clone()))
        });
        if let Some((index, code)) = next {
            self.deadline_fix_issue(index, &code, cx);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------------------------

    fn deadline_stage_status(&self, stage: usize) -> StageStatus {
        let Some(run) = &self.deadline.run else {
            return if stage == 0 { StageStatus::Current } else { StageStatus::Locked };
        };
        let rows = run.request.items.len();
        let blockers = run.report.count(Severity::Blocker);
        let caption_blocker = run.report.issues.iter().any(|i| {
            i.severity == Severity::Blocker
                && matches!(
                    issue_case(&i.code),
                    "metadataValidation"
                        | "unresolvedVariable"
                        | "unresolvedStructuredVariable"
                        | "sidecarPending"
                        | "sidecarFailed"
                )
        });
        match stage {
            0 => {
                if rows == 0 {
                    StageStatus::Current
                } else {
                    StageStatus::Complete
                }
            }
            1 if rows == 0 => StageStatus::Locked,
            1 if caption_blocker => StageStatus::Current,
            1 => StageStatus::Complete,
            2 if rows == 0 || caption_blocker => StageStatus::Locked,
            2 if blockers > 0 => StageStatus::Current,
            2 => StageStatus::Complete,
            _ if rows == 0 => StageStatus::Locked,
            _ if blockers == 0 => StageStatus::Current,
            _ => StageStatus::Locked,
        }
    }

    fn deadline_current_phase(&self) -> String {
        const STAGES: [&str; 4] = ["Select", "Caption", "Verify", "Send"];
        match &self.deadline.state {
            DeliveryState::Preparing => tr!("Send — freezing plan").into(),
            DeliveryState::Executing(p) => tr!(
                "Send — %@",
                p.as_ref().map(|p| p.stage.title()).unwrap_or(tr!("Queued"))
            ),
            DeliveryState::Sent(_) => tr!("Send — completed").into(),
            DeliveryState::Failed(_) => tr!("Send — failed").into(),
            DeliveryState::Cancelled => tr!("Send — cancelled").into(),
            DeliveryState::AwaitingWarningAcceptance(_) => tr!("Send — review warnings").into(),
            DeliveryState::AwaitingConfirmation => tr!("Send — confirm outputs").into(),
            DeliveryState::Idle => {
                if self.deadline.evaluating {
                    return tr!("Verify — preflight running").into();
                }
                (0..4)
                    .find(|&s| self.deadline_stage_status(s) == StageStatus::Current)
                    .map(|s| crate::l10n::tr(STAGES[s]))
                    .unwrap_or(tr!("Send"))
                    .into()
            }
        }
    }

    fn deadline_next_required_action(&self) -> String {
        let ws = &self.deadline;
        if ws.can_resume {
            return tr!("Resume the retained verified delivery, or remove it from the retained list.")
                .into();
        }
        match &ws.state {
            DeliveryState::Preparing => tr!("Wait while the exact delivery plan is frozen.").into(),
            DeliveryState::Executing(_) => {
                tr!("Monitor delivery, or cancel — the file in transit is stopped and its partial upload removed.")
                    .into()
            }
            DeliveryState::Sent(_) => tr!("Inspect the recorded receipt below.").into(),
            DeliveryState::Failed(_) => tr!("Review the failure and retained evidence below.").into(),
            DeliveryState::Cancelled => {
                tr!("Review the retained evidence before starting another delivery.").into()
            }
            DeliveryState::AwaitingWarningAcceptance(_) => {
                tr!("Review and accept this batch's warning identifiers, or cancel.").into()
            }
            DeliveryState::AwaitingConfirmation => {
                tr!("Confirm the frozen outputs and destination, or cancel.").into()
            }
            DeliveryState::Idle => {
                if ws.evaluating {
                    return tr!("Wait for preflight to finish.").into();
                }
                let Some(run) = &ws.run else {
                    return tr!("Select at least one image for this Deadline profile.").into();
                };
                if let Some(issue) = run
                    .report
                    .next_issue()
                    .filter(|i| i.severity != Severity::Information)
                {
                    return issue.message.clone();
                }
                if run.request.items.is_empty() {
                    return tr!("Select at least one image for this Deadline profile.").into();
                }
                tr!("Review the planned outputs, then start Send.").into()
            }
        }
    }

    /// Section 5 of the Deliver pane.
    pub(super) fn render_deadline_workspace(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let profile = self.active_deadline_profile();
        let has_profile = !self.deadline_profiles.is_empty();
        let ws = &self.deadline;
        let availability = self.deadline_send_availability();
        let run = ws.run.clone();
        let button = |id: &'static str, label: String, enabled: bool, prominent: bool| {
            div()
                .id(id)
                .px_2()
                .py(px(2.5))
                .rounded_sm()
                .text_size(px(10.5))
                .bg(if prominent && enabled {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(0x2a2a31)
                })
                .text_color(if enabled {
                    rgb(TEXT_PRIMARY)
                } else {
                    rgb(TEXT_MUTED)
                })
                .when(enabled, |b| b.cursor_pointer().hover(|s| s.opacity(0.85)))
                .child(label)
        };
        let label = |text: &'static str| {
            div()
                .w(px(108.0))
                .flex_shrink_0()
                .text_size(px(10.0))
                .text_color(rgb(TEXT_MUTED))
                .child(text)
        };
        let value = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(10.5))
                .text_color(rgb(TEXT_SECONDARY))
                .child(text)
        };

        // Header: profile and Manage Profiles…
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr!("Deadline Workspace")),
                    )
                    .child(
                        div()
                            .id("del-cycle-profile")
                            .text_size(px(10.0))
                            .text_color(rgb(0x93c5fd))
                            .cursor_pointer()
                            .tooltip(make_tooltip(tr!("Cycle newsroom Deadline Profile")))
                            .on_click(cx.listener(|app, _, _, cx| {
                                if !app.deadline_profiles.is_empty() {
                                    let next = (app.active_deadline_profile_idx + 1)
                                        % app.deadline_profiles.len();
                                    let id = app.deadline_profiles[next].id.clone();
                                    app.select_deadline_profile(&id, cx);
                                }
                                cx.notify();
                            }))
                            .child(tr!(
                                "Selected profile: %@",
                                if has_profile { profile.name.as_str() } else { tr!("None") }
                            )),
                    ),
            )
            .child(
                button("del-manage-profiles", tr!("Manage Profiles…").into(), true, false)
                    .on_click(cx.listener(|app, _, _, cx| app.open_deadline_profiles_sheet(cx))),
            );

        // Select › Caption › Verify › Send
        let strip = div().flex().items_center().gap_1().children(
            ["Select", "Caption", "Verify", "Send"]
                .into_iter()
                .enumerate()
                .flat_map(|(i, name)| {
                    let status = self.deadline_stage_status(i);
                    let (glyph, color) = match status {
                        StageStatus::Complete => ("✓", 0x86efac),
                        StageStatus::Current => ("●", 0x93c5fd),
                        StageStatus::Locked => ("🔒", TEXT_MUTED),
                    };
                    let chip = div()
                        .text_size(px(10.0))
                        .text_color(rgb(color))
                        .child(format!("{glyph} {}", crate::l10n::tr(name)))
                        .into_any_element();
                    let arrow = (i > 0).then(|| {
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child("›")
                            .into_any_element()
                    });
                    arrow.into_iter().chain(std::iter::once(chip))
                }),
        );

        let readiness = run.as_ref().map(|r| {
            let ready = (0..r.request.items.len())
                .filter(|&i| {
                    r.report
                        .issues_for(i)
                        .all(|iss| iss.severity == Severity::Information)
                })
                .count();
            tr!("%lld of %lld ready", ready, r.request.items.len())
        });
        let overview = div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(div().flex().child(label(tr!("Current phase"))).child(value(self.deadline_current_phase())))
            .child(
                div()
                    .flex()
                    .child(label(tr!("Readiness")))
                    .child(value(readiness.unwrap_or_else(|| "—".into()))),
            )
            .child(
                div()
                    .flex()
                    .child(label(tr!("Next required action")))
                    .child(value(self.deadline_next_required_action())),
            )
            .child(div().flex().child(label(tr!("Send eligibility"))).child(value(availability.summary())));

        let body = match &run {
            _ if !has_profile => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr!("No Deadline Profile Selected")),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("Open Manage Profiles to create, import, or select a saved profile.")),
                )
                .into_any_element(),
            None => div()
                .text_size(px(10.0))
                .text_color(rgb(if ws.preflight_error.is_some() { 0xfca5a5 } else { TEXT_MUTED }))
                .child(
                    ws.preflight_error
                        .clone()
                        .unwrap_or_else(|| tr!("Running preflight…").into()),
                )
                .into_any_element(),
            Some(run) => self.render_deadline_outputs(run, cx).into_any_element(),
        };

        let next_enabled = run.as_ref().is_some_and(|r| {
            r.report
                .next_issue()
                .is_some_and(|i| i.severity != Severity::Information)
        });
        let send_enabled = availability.is_enabled();
        let status: Option<gpui::AnyElement> = match &ws.state {
            DeliveryState::Idle
            | DeliveryState::AwaitingWarningAcceptance(_)
            | DeliveryState::AwaitingConfirmation => ws.error.clone().map(|e| {
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(0xfca5a5))
                    .child(e)
                    .into_any_element()
            }),
            DeliveryState::Preparing => Some(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr!("Freezing exact delivery plan…"))
                    .into_any_element(),
            ),
            DeliveryState::Executing(progress) => {
                let (done, total, title) = progress
                    .as_ref()
                    .map(|p| (p.completed_item_count, p.item_count, p.stage.title()))
                    .unwrap_or((0, 0, tr!("Queued")));
                let fraction = done as f32 / total.max(1) as f32;
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .w(px(80.0))
                                .h(px(4.0))
                                .rounded_sm()
                                .bg(rgb(0x2a2a31))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .w(px(80.0 * fraction)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(format!("{title} {done}/{total}")),
                        )
                        .into_any_element(),
                )
            }
            DeliveryState::Sent(_) => Some(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(0x86efac))
                    .child(format!("✓ {}", tr!("Sent and receipt recorded")))
                    .into_any_element(),
            ),
            DeliveryState::Failed(_) | DeliveryState::Cancelled => {
                let cancelled = ws.state == DeliveryState::Cancelled;
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(if cancelled { TEXT_SECONDARY } else { 0xfca5a5 }))
                                .child(if cancelled {
                                    tr!("Cancelled; evidence retained.").to_string()
                                } else {
                                    ws.error
                                        .clone()
                                        .unwrap_or_else(|| tr!("Delivery failed; evidence retained.").into())
                                }),
                        )
                        .when_some(ws.upload_failure_summary.clone(), |d, summary| {
                            d.child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(summary),
                            )
                        })
                        .into_any_element(),
                )
            }
        };
        let footer = div()
            .flex()
            .flex_col()
            .gap_1()
            .children(status)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        button("del-fix-next", tr!("Fix Next").into(), next_enabled, false)
                            .tooltip(make_tooltip(
                                tr!("Open the exact editor or settings surface for the next issue"),
                            ))
                            .when(next_enabled, |b| {
                                b.on_click(cx.listener(|app, _, _, cx| app.deadline_fix_next(cx)))
                            }),
                    )
                    .child(div().flex_1())
                    .when(ws.can_resume, |row| {
                        row.child(
                            button("del-resume", tr!("Resume").into(), !ws.is_busy(), false)
                                .on_click(cx.listener(|app, _, _, cx| app.deadline_resume(cx))),
                        )
                    })
                    .map(|row| {
                        if ws.is_busy() {
                            row.child(button("del-cancel", tr!("Cancel").into(), true, false).on_click(
                                cx.listener(|app, _, _, cx| app.deadline_request_cancellation(cx)),
                            ))
                        } else {
                            row.child(
                                button("del-send", tr!("Send").into(), send_enabled, true).when(
                                    send_enabled,
                                    |b| {
                                        b.on_click(cx.listener(|app, _, _, cx| {
                                            app.deadline_request_send(cx)
                                        }))
                                    },
                                ),
                            )
                        }
                    }),
            );

        div()
            .pt_2()
            .border_t_1()
            .border_color(rgb(0x2c2c34))
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .child(strip)
            .child(
                div()
                    .p_2()
                    .rounded_sm()
                    .bg(rgb(0x1f1f25))
                    .child(overview),
            )
            .child(body)
            .child(footer)
            .children(self.render_retained_deliveries(cx))
            .children(self.render_recent_receipts())
    }

    fn render_deadline_outputs(&self, run: &PreflightRun, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = &self.deadline;
        let report = &run.report;
        let policy = run.request.profile.voice_memo_policy();
        let profile_json = run.request.profile.to_json();
        let strategy = match profile_json.get("metadataWriteStrategy").and_then(|v| v.as_str()) {
            Some("originals") => tr!("Write metadata to originals"),
            Some("xmpSidecars") => tr!("Write metadata to XMP sidecars"),
            _ => tr!("Write metadata to staged copies"),
        };
        let destination = run
            .request
            .profile
            .destination()
            .map(|(id, path)| format!("{id}: {path}"))
            .unwrap_or_else(|| tr!("No delivery destination configured").into());
        let rows: Vec<(usize, String, Option<String>, usize, usize, String)> = run
            .request
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let blockers = report
                    .issues_for(i)
                    .filter(|x| x.severity == Severity::Blocker)
                    .count();
                let warnings = report
                    .issues_for(i)
                    .filter(|x| x.severity == Severity::Warning)
                    .count();
                let planned = match &report.rename {
                    Some(rows) => rows.get(i).and_then(|r| r.planned_filename.clone()),
                    None => Some(item.file_name()),
                };
                (
                    i,
                    item.file_name(),
                    planned,
                    blockers,
                    warnings,
                    voice_memo_summary(&item.voice_memo, policy.raw()),
                )
            })
            .collect();
        let ready = rows.iter().filter(|r| r.3 == 0 && r.4 == 0).count();
        let filtered: Vec<_> = rows
            .into_iter()
            .filter(|r| match ws.filter {
                DeadlineFilter::Blockers => r.3 > 0,
                DeadlineFilter::Warnings => r.3 == 0 && r.4 > 0,
                DeadlineFilter::Ready => r.3 == 0 && r.4 == 0,
            })
            .collect();
        let counts = |title: &'static str, n: usize, color: u32| {
            div()
                .flex()
                .items_baseline()
                .gap(px(3.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(color))
                        .child(n.to_string()),
                )
                .child(div().text_size(px(9.5)).text_color(rgb(TEXT_MUTED)).child(title))
        };
        const SHOWN: usize = 60;
        let hidden = filtered.len().saturating_sub(SHOWN);
        let filter_scope =
            tr!("Filters show this preflight only. Sent and failed delivery history remains batch-level in the receipts list.");
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr!("Planned Outputs")),
                    )
                    .child(counts(tr!("Ready"), ready, 0x86efac))
                    .child(counts(tr!("Blockers"), report.count(Severity::Blocker), 0xfca5a5))
                    .child(counts(tr!("Warnings"), report.count(Severity::Warning), 0xfdba74)),
            )
            .child(
                div()
                    .id("del-deadline-filter")
                    .flex()
                    .gap_1()
                    .tooltip(make_tooltip(filter_scope))
                    .children(DeadlineFilter::ALL.into_iter().map(|filter| {
                        let selected = ws.filter == filter;
                        div()
                            .id(match filter {
                                DeadlineFilter::Blockers => "del-filter-blockers",
                                DeadlineFilter::Warnings => "del-filter-warnings",
                                DeadlineFilter::Ready => "del-filter-ready",
                            })
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .text_size(px(10.0))
                            .bg(rgb(if selected { 0x253858 } else { 0x2a2a31 }))
                            .text_color(rgb(if selected { 0x93c5fd } else { TEXT_SECONDARY }))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.deadline.filter = filter;
                                cx.notify();
                            }))
                            .child(filter.title())
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .text_size(px(9.5))
                    .text_color(rgb(TEXT_MUTED))
                    .child(strategy)
                    .child(destination)
                    .child(policy.title()),
            )
            .when(filtered.is_empty(), |d| {
                d.child(
                    div()
                        .py_1()
                        .text_size(px(10.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(ws.filter.empty_title()),
                )
            })
            .children(filtered.into_iter().take(SHOWN).map(
                |(index, name, planned, blockers, warnings, memo)| {
                    let remedy = report
                        .issues_for(index)
                        .find(|i| i.severity != Severity::Information)
                        .map(|i| (i.image_index, i.code.clone()));
                    let first_issue = report
                        .issues_for(index)
                        .find(|i| i.severity != Severity::Information)
                        .map(|i| i.message.clone());
                    let (badge, color) = if blockers > 0 {
                        (
                            if blockers == 1 {
                                tr!("1 blocker").to_string()
                            } else {
                                tr!("%lld blockers", blockers)
                            },
                            0xfca5a5,
                        )
                    } else if warnings > 0 {
                        (
                            if warnings == 1 {
                                tr!("1 warning").to_string()
                            } else {
                                tr!("%lld warnings", warnings)
                            },
                            0xfdba74,
                        )
                    } else {
                        (tr!("Ready").to_string(), 0x86efac)
                    };
                    div()
                        .id(("del-deadline-row", index))
                        .px_1p5()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1b1b21))
                        .flex()
                        .items_start()
                        .gap_1()
                        .when_some(remedy, |row, (image, code)| {
                            row.cursor_pointer()
                                .hover(|s| s.bg(rgb(0x24242b)))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.deadline_fix_issue(image, &code, cx)
                                }))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(
                                            planned
                                                .map(|p| tr!("Output: %@", p))
                                                .unwrap_or_else(|| tr!("Output is not planned").into()),
                                        ),
                                )
                                .child(div().text_size(px(9.5)).text_color(rgb(TEXT_MUTED)).child(memo))
                                .when_some(first_issue, |d, message| {
                                    d.child(div().text_size(px(9.5)).text_color(rgb(color)).child(message))
                                }),
                        )
                        .child(div().text_size(px(9.5)).text_color(rgb(color)).child(badge))
                },
            ))
            .when(hidden > 0, |d| {
                d.child(
                    div()
                        .text_size(px(9.5))
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("…and %lld more", hidden)),
                )
            })
            .children(
                report
                    .issues
                    .iter()
                    .filter(|i| i.image_index.is_none())
                    .map(|i| {
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(match i.severity {
                                Severity::Blocker => 0xfca5a5,
                                Severity::Warning => 0xfdba74,
                                Severity::Information => TEXT_MUTED,
                            }))
                            .child(i.message.clone())
                    }),
            )
    }

    fn render_retained_deliveries(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ws = &self.deadline;
        let retained: Vec<&WorkflowSummary> =
            ws.workflows.iter().filter(|w| w.stage != Stage::Sent).collect();
        if retained.is_empty() && ws.workflows_error.is_none() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("RETAINED DELIVERIES (%lld)", retained.len())),
                )
                .when_some(ws.workflows_error.clone(), |d, _| {
                    d.child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(0xfca5a5))
                            .child(tr!("Saved delivery workflows are unavailable.")),
                    )
                })
                .children(retained.into_iter().enumerate().map(|(i, w)| {
                    let id = w.workflow_identifier.clone();
                    let remove_id = id.clone();
                    let busy = ws.is_busy();
                    div()
                        .px_1p5()
                        .py(px(2.5))
                        .rounded_sm()
                        .bg(rgb(0x1b1b21))
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(9.5))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!(
                                    "%1$@ · %2$@ · %3$lld/%4$lld sent",
                                    w.profile_name,
                                    w.failure_code
                                        .map(|c| c.title())
                                        .unwrap_or(w.stage.title()),
                                    w.completed_item_count,
                                    w.item_count
                                )),
                        )
                        .when(w.can_resume(), |row| {
                            row.child(
                                div()
                                    .id(("del-retained-resume", i))
                                    .text_size(px(9.5))
                                    .text_color(rgb(if busy { TEXT_MUTED } else { 0x93c5fd }))
                                    .when(!busy, |b| {
                                        b.cursor_pointer().on_click(cx.listener(move |app, _, _, cx| {
                                            app.deadline_recover_workflow(id.clone(), cx);
                                            app.deadline_resume(cx);
                                        }))
                                    })
                                    .child(tr!("Resume")),
                            )
                        })
                        .child(
                            div()
                                .id(("del-retained-remove", i))
                                .text_size(px(9.5))
                                .text_color(rgb(if busy { TEXT_MUTED } else { 0xfca5a5 }))
                                .when(!busy, |b| {
                                    b.cursor_pointer().on_click(cx.listener(move |app, _, _, cx| {
                                        app.deadline_remove_workflow(remove_id.clone(), cx)
                                    }))
                                })
                                .child(tr!("Remove")),
                        )
                })),
        )
    }

    fn render_recent_receipts(&self) -> Option<impl IntoElement> {
        if self.delivery_receipts.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("RECENT RECEIPTS (%lld)", self.delivery_receipts.len())),
                )
                .children(self.delivery_receipts.iter().take(3).map(|r| {
                    let completed = crate::locale_format::format_local_date_time(
                        &r.completed_at,
                        crate::locale_format::TimeStyle::Shortened,
                    );
                    div()
                        .px_1p5()
                        .py(px(2.5))
                        .rounded_sm()
                        .bg(rgb(0x1b1b21))
                        .text_size(px(9.5))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(format!("{completed} · {}", r.status_title()))
                        .child(div().text_color(rgb(TEXT_MUTED)).child(r.evidence_summary()))
                })),
        )
    }

    /// The "Accept Batch Warnings?" alert and the Confirm Delivery sheet.
    pub(super) fn render_deadline_modals(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ws = &self.deadline;
        let backdrop = |id: &'static str| {
            div()
                .id(id)
                .absolute()
                .inset_0()
                .bg(rgba(0x09090b99))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let panel = |id: &'static str, width: f32| {
            div()
                .id(id)
                .w(px(width))
                .max_h(px(560.0))
                .rounded_lg()
                .bg(rgb(0x232329))
                .border_1()
                .border_color(rgb(0x3a3a44))
                .shadow_lg()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
        };
        let button = |id: &'static str, label: &'static str, prominent: bool| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .bg(rgb(if prominent { ACCENT_BLUE } else { 0x34343c }))
                .text_color(rgb(TEXT_PRIMARY))
                .hover(|s| s.opacity(0.85))
                .child(label)
        };
        match &ws.state {
            DeliveryState::AwaitingWarningAcceptance(ids) => Some(
                backdrop("deadline-warnings-backdrop")
                    .child(
                        panel("deadline-warnings-alert", 420.0)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr!("Accept Batch Warnings?")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(tr!("This acceptance applies only to the warning identifiers in this exact preflight batch. Any input change requires a new acceptance.")),
                            )
                            .children(ws.run.as_ref().map(|run| {
                                div().flex().flex_col().gap(px(2.0)).children(
                                    run.report
                                        .issues
                                        .iter()
                                        .filter(|i| ids.contains(&i.id))
                                        .take(8)
                                        .map(|i| {
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(rgb(0xfdba74))
                                                .child(match i.image_index.and_then(|x| run.request.items.get(x)) {
                                                    Some(item) => format!("{} — {}", item.file_name(), i.message),
                                                    None => i.message.clone(),
                                                })
                                        }),
                                )
                            }))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(button("deadline-warnings-cancel", tr!("Cancel"), false).on_click(
                                        cx.listener(|app, _, _, cx| app.deadline_reject_warnings(cx)),
                                    ))
                                    .child(
                                        button("deadline-warnings-accept", tr!("Accept and Continue"), true)
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.deadline_accept_warnings(cx)
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element(),
            ),
            DeliveryState::AwaitingConfirmation => {
                let prepared = ws.prepared.as_ref()?;
                let plan = &prepared.plan;
                let export = &plan.render_and_write.export;
                let quality = (0.0..=1.0)
                    .contains(&export.sdr_quality)
                    .then(|| tr!("quality %lld%%", (export.sdr_quality * 100.0).round() as i64))
                    .unwrap_or_else(|| tr!("quality n/a").into());
                let policy = crate::deadline_profile_store::SwiftDeadlineProfile::from_json(&plan.profile)
                    .map(|p| p.voice_memo_policy().title())
                    .unwrap_or(tr!("Exclude voice memos"));
                let security = prepared.transport_security.as_ref();
                let insecure = security.is_some_and(crate::delivery_workflow::is_insecure);
                let row = |label: &'static str, text: String, color: u32| {
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .w(px(120.0))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(label),
                        )
                        .child(div().flex_1().text_xs().text_color(rgb(color)).child(text))
                };
                let acknowledgement = prepared
                    .requires_insecure_acknowledgement
                    .then_some(security)
                    .flatten()
                    .map(|s| match s.protocol_kind.as_str() {
                        "ftp" => tr!("Plain FTP exposes credentials and files in transit. Confirming records your acknowledgement for this exact connection state before its first delivery."),
                        "sftp" => tr!("SFTP host verification is disabled. Confirming records your acknowledgement for this exact connection state before its first delivery."),
                        _ => tr!("FTPS certificate verification is disabled. Confirming records your acknowledgement for this exact connection state before its first delivery."),
                    });
                Some(
                    backdrop("deadline-confirm-backdrop")
                        .child(
                            panel("deadline-confirm-sheet", 560.0)
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(tr!("Confirm Delivery")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(tr!("Every output below will be rendered to a unique staged-copy batch, verified from its final bytes, and retained until you remove it.")),
                                )
                                .child(
                                    div()
                                        .id("deadline-confirm-items")
                                        .max_h(px(220.0))
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .p_1()
                                        .rounded_sm()
                                        .bg(rgb(0x1b1b21))
                                        .children(plan.items.iter().map(|item| {
                                            let c2pa = match prepared.c2pa.get(item.item_index).copied().unwrap_or_default() {
                                                C2paConsequence::None => tr!("C2PA: no source manifest detected"),
                                                C2paConsequence::Preserved => tr!("C2PA: manifest preserved"),
                                                C2paConsequence::OriginalWriteInvalidatesManifest => tr!("C2PA: original write would invalidate the manifest"),
                                                C2paConsequence::DerivedOutputDropsManifest => tr!("C2PA: derived output does not carry the source manifest"),
                                                C2paConsequence::RequiresResigning => tr!("C2PA: derived output requires signing for new credentials"),
                                                C2paConsequence::UnsupportedProtectedSource => tr!("C2PA: protected source is unsupported"),
                                            };
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(item.output_filename.clone()))
                                                .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child(format!(
                                                    "{} · {} · {} · {}",
                                                    export.sdr_format, export.sdr_gamut, quality, export.resolution_limit
                                                )))
                                                .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child(c2pa))
                                                .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child(
                                                    item.voice_memo
                                                        .as_ref()
                                                        .map(|m| tr!("Voice memo: include %@", m.output_filename))
                                                        .unwrap_or_else(|| tr!("Voice memo: not included").into()),
                                                ))
                                        })),
                                )
                                .child(row(tr!("Connection"), plan.destination.connection_identifier.clone(), TEXT_PRIMARY))
                                .child(row(tr!("Remote path"), plan.destination.resolved_remote_path.clone(), TEXT_PRIMARY))
                                .child(row(
                                    tr!("Transport"),
                                    security
                                        .map(|s| s.evidence_description())
                                        .unwrap_or_else(|| tr!("Unavailable").into()),
                                    if security.is_none() {
                                        TEXT_MUTED
                                    } else if insecure {
                                        0xfdba74
                                    } else {
                                        0x86efac
                                    },
                                ))
                                .child(row(tr!("Metadata policy"), tr!("Staged copies only").into(), TEXT_PRIMARY))
                                .child(row(tr!("Voice memos"), policy.into(), TEXT_PRIMARY))
                                .child(row(
                                    tr!("Maximum file size"),
                                    export
                                        .maximum_output_byte_count
                                        .map(byte_count)
                                        .unwrap_or_else(|| tr!("No limit").into()),
                                    TEXT_PRIMARY,
                                ))
                                .when_some(acknowledgement, |d, message| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xfdba74))
                                            .child(format!("⚠ {message}")),
                                    )
                                })
                                .when_some(ws.error.clone(), |d, error| {
                                    d.child(div().text_xs().text_color(rgb(0xfca5a5)).child(error))
                                })
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(button("deadline-confirm-cancel", tr!("Cancel"), false).on_click(
                                            cx.listener(|app, _, _, cx| app.deadline_cancel_confirmation(cx)),
                                        ))
                                        .child(
                                            button(
                                                "deadline-confirm-send",
                                                if prepared.requires_insecure_acknowledgement {
                                                    tr!("Acknowledge Insecure Transport and Send")
                                                } else {
                                                    tr!("Stage, Verify, and Send")
                                                },
                                                true,
                                            )
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.deadline_confirm_and_start(cx)
                                            })),
                                        ),
                                ),
                        )
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delivery_journal::tests::BATCH;
    use crate::delivery_plan::tests::{TestDir, sample_plan};
    use crate::delivery_upload::{UploadFailureCode, UploadItemResult};

    #[test]
    fn upload_failure_summary_matches_swiftui() {
        let dir = TestDir::new("summary");
        let source = dir.path().join("photo.jpg");
        std::fs::write(&source, b"x").unwrap();
        let plan = sample_plan(&source);
        let item = |index: usize, stage: UploadItemStage, failure: Option<UploadFailureCode>| UploadItemResult {
            item_index: index,
            stage_input_fingerprint: String::new(),
            stage,
            local_evidence: None,
            acknowledged_at: None,
            remote_confirmation: crate::delivery_journal::RemoteConfirmation::NotRequested,
            failure,
            voice_memo_local_evidence: None,
            voice_memo_acknowledged_at: None,
            voice_memo_remote_confirmation: None,
        };
        let result = UploadBatchResult {
            batch_identifier: BATCH.into(),
            status: UploadBatchStatus::Failed,
            items: vec![
                item(0, UploadItemStage::Failed, Some(UploadFailureCode::LoginDenied)),
                item(1, UploadItemStage::Queued, None),
            ],
            checkpoint: crate::delivery_upload::checkpoint(&plan.fingerprint, BATCH, &[]),
        };
        assert_eq!(
            upload_failure_summary(&result, &plan).unwrap(),
            format!(
                "2 of 2 photos were not delivered: photo.jpg — {}; 1 not sent. Resume re-sends only these.",
                UploadFailureCode::LoginDenied.user_message()
            )
        );
        let done = UploadBatchResult {
            status: UploadBatchStatus::Completed,
            ..result
        };
        assert_eq!(upload_failure_summary(&done, &plan), None);
    }
}
