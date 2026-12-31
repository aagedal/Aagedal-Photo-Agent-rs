//! SwiftUI's deadline preflight (`DeadlinePreflightService`) and delivery planning
//! (`DeliveryPlanningService.makePlan`), plus the live snapshot its Deliver pane feeds them
//! (`DeadlinePreflightLiveSnapshotAdapter`).
//!
//! The checks, their order, severities, check ranks and messages are SwiftUI's. Issue codes
//! carry Swift's `DeadlinePreflightIssueCode` JSON so a frozen plan records them as SwiftUI
//! does. One deliberate difference: SwiftUI's issue IDs embed the image path
//! (`/path/a.jpg|3|7`), which its own receipt identifier rule (`[A-Za-z0-9._:-]`) refuses, so
//! every accepted warning makes its receipt assembly fail. This port uses `image-<i>:<rank>:<n>`
//! and `batch:<rank>:<n>` instead, which receipts accept.
//!
//! The live snapshot records each source's size and modification time; freezing hashes the
//! bytes and refuses a source that changed since preflight, so preflight itself stays cheap.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::deadline_profile_store::{SwiftDeadlineProfile, ValidationSource};
use crate::delivery_plan::{
    DeliveryPlan, DestinationSnapshot, ExportSnapshot, ImageResultSnapshot, IssueSnapshot,
    PLAN_SCHEMA, PlanItem, PlanVoiceMemo, PreflightSnapshot, RemotePathState,
    RenderWriteSnapshot, RevisionToken, SourceRevision, WRITABLE_FIELDS,
    is_canonical_connection_identifier, is_safe_resolved_remote_path, is_valid_output_filename,
    output_filename, stage_fingerprint,
};
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::metadata_validation::{self as validation, ValidationProfile};
use crate::rename::{RenameItemStatus, RenamePlanItem};
use crate::rename_recipe_store::CollisionChoice;
use crate::swift_rename_recipe::BatchRenameRecipe;
use crate::swift_text::{NormalizationForm, normalize};

/// `DeadlineLiveResourceIdentifier.approvedKeywords`.
pub const APPROVED_KEYWORDS_LIST: &str = "photo-agent.approved-list.keywords.v1";

/// Formats this app's renderer encodes (SwiftUI's production adapter offers JPEG and TIFF).
pub const RENDER_SDR_FORMATS: [&str; 6] = ["jpeg", "png", "tiff", "avif", "avifFFmpeg", "jxl"];
pub const RENDER_GAMUTS: [&str; 4] = ["sRGB", "displayP3", "rec2020", "adobeRGB"];

// ---------------------------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------------------------

/// `DeadlinePreflightSeverity`, in sort order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Blocker,
    Warning,
    Information,
}

impl Severity {
    pub fn raw(self) -> &'static str {
        match self {
            Self::Blocker => "blocker",
            Self::Warning => "warning",
            Self::Information => "information",
        }
    }

    fn from_validation(severity: validation::Severity) -> Self {
        match severity {
            validation::Severity::Blocker => Self::Blocker,
            validation::Severity::Warning => Self::Warning,
            validation::Severity::Information => Self::Information,
        }
    }
}

/// `DeadlinePreflightIssue`.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub id: String,
    pub severity: Severity,
    pub image_index: Option<usize>,
    /// `DeadlinePreflightIssueCode` as Swift encodes it.
    pub code: Value,
    pub message: String,
    pub detail: Option<String>,
    check_rank: u8,
    occurrence: usize,
}

/// One row of SwiftUI's rename plan: what happens to the image and its planned file name.
#[derive(Clone, Debug, PartialEq)]
pub struct RenameEntry {
    pub status: RenameItemStatus,
    pub planned_filename: Option<String>,
}

/// `DeadlinePreflightReport`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Sorted by severity, check rank, image order, then occurrence.
    pub issues: Vec<Issue>,
    /// `imageReports`: each image's issue IDs, in report order.
    pub image_issue_ids: Vec<Vec<String>>,
    /// Present when the profile renames.
    pub rename: Option<Vec<RenameEntry>>,
}

impl Report {
    pub fn count(&self, severity: Severity) -> usize {
        self.issues.iter().filter(|i| i.severity == severity).count()
    }

    pub fn is_blocked(&self) -> bool {
        self.count(Severity::Blocker) > 0
    }

    /// Sorted warning IDs (SwiftUI's acceptance set).
    pub fn warning_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
            .map(|i| i.id.clone())
            .collect();
        ids.sort();
        ids
    }

    /// `nextIssue`: what "Fix Next" goes to.
    pub fn next_issue(&self) -> Option<&Issue> {
        self.issues.first()
    }

    pub fn issues_for(&self, image_index: usize) -> impl Iterator<Item = &Issue> {
        self.issues
            .iter()
            .filter(move |i| i.image_index == Some(image_index))
    }

    /// `DeliveryPreflightSnapshot(publication:)`.
    pub fn snapshot(&self, revision: &RevisionToken) -> PreflightSnapshot {
        PreflightSnapshot {
            revision: revision.clone(),
            issues: self
                .issues
                .iter()
                .map(|i| IssueSnapshot {
                    id: i.id.clone(),
                    severity: i.severity.raw().into(),
                    image_index: i.image_index,
                    code: i.code.clone(),
                })
                .collect(),
            image_results: self
                .image_issue_ids
                .iter()
                .enumerate()
                .map(|(image_index, ids)| ImageResultSnapshot {
                    image_index,
                    issue_ids: ids.clone(),
                })
                .collect(),
            rename_plan: None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Request
// ---------------------------------------------------------------------------------------------

/// `DeadlineSidecarStateSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum SidecarState {
    Clean,
    Pending,
    /// SwiftUI's live adapter never reports it either (it knows only pending changes).
    #[allow(dead_code)]
    Failed(String),
}

/// `DeadlineSourceSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceFacts {
    pub available: bool,
    pub readable: bool,
    pub writable: bool,
    pub writability_known: bool,
    pub supported_format: bool,
    pub can_decode: bool,
    pub byte_count: Option<i64>,
    pub pixel_width: Option<i64>,
    pub pixel_height: Option<i64>,
    pub is_hdr: bool,
}

impl Default for SourceFacts {
    fn default() -> Self {
        Self {
            available: true,
            readable: true,
            writable: true,
            writability_known: true,
            supported_format: true,
            can_decode: true,
            byte_count: None,
            pixel_width: None,
            pixel_height: None,
            is_hdr: false,
        }
    }
}

/// `DeadlineC2PAConsequence`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum C2paConsequence {
    #[default]
    None,
    Preserved,
    OriginalWriteInvalidatesManifest,
    DerivedOutputDropsManifest,
    RequiresResigning,
    /// Not produced by SwiftUI's live adapter either.
    #[allow(dead_code)]
    UnsupportedProtectedSource,
}

impl C2paConsequence {
    pub fn raw(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Preserved => "preserved",
            Self::OriginalWriteInvalidatesManifest => "originalWriteInvalidatesManifest",
            Self::DerivedOutputDropsManifest => "derivedOutputDropsManifest",
            Self::RequiresResigning => "requiresResigning",
            Self::UnsupportedProtectedSource => "unsupportedProtectedSource",
        }
    }
}

/// `DeadlineVoiceMemoSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceMemoState {
    None,
    Available {
        memo: PathBuf,
        profile_identifier: String,
    },
    Missing(String),
    Invalid,
}

/// `DeadlinePreflightItemSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemSnapshot {
    pub source_path: PathBuf,
    pub metadata: PhotoMetadata,
    /// The metadata as SwiftUI's `IPTCMetadata` JSON (see `iptc_json`).
    pub record: Value,
    pub exif_orientation: Option<u16>,
    pub sidecar: SidecarState,
    pub source: SourceFacts,
    /// `staleXMPSidecarDiffersFromEmbedded(detail:)`.
    pub stale_conflict: Option<Option<String>>,
    pub c2pa: C2paConsequence,
    pub estimated_output_bytes: Option<i64>,
    pub voice_memo: VoiceMemoState,
    /// Size and whole-second modification time at preflight; freezing refuses a change.
    pub stat: Option<(u64, i64)>,
}

impl ItemSnapshot {
    pub fn new(source_path: PathBuf, metadata: PhotoMetadata) -> Self {
        let record = crate::iptc_json::to_record(&metadata, None);
        Self {
            source_path,
            metadata,
            record,
            exif_orientation: None,
            sidecar: SidecarState::Clean,
            source: SourceFacts::default(),
            stale_conflict: None,
            c2pa: C2paConsequence::None,
            estimated_output_bytes: None,
            voice_memo: VoiceMemoState::None,
            stat: None,
        }
    }

    pub fn file_name(&self) -> String {
        self.source_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// `DeadlinePreflightResourceSnapshot`.
#[derive(Clone, Debug, Default)]
pub struct Resources {
    pub validation_profiles: HashMap<String, ValidationProfile>,
    pub metadata_template_ids: HashSet<String>,
    pub list_ids: HashSet<String>,
    pub rename_recipes: HashMap<String, (BatchRenameRecipe, CollisionChoice)>,
    pub export_configurations: HashMap<String, ExportSnapshot>,
}

/// `DeadlineExportCapabilitySnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub struct Capabilities {
    pub known: bool,
    pub sdr_formats: Vec<String>,
    pub hdr_formats: Vec<String>,
    pub sdr_gamuts: Vec<String>,
    pub hdr_gamuts: Vec<String>,
}

impl Capabilities {
    /// What this app's renderer produces. Native HDR sources get SwiftUI's HDR carriers
    /// (`crate::hdr_delivery`): gain-map JPEG on macOS and half-float TIFF everywhere.
    pub fn renderer() -> Self {
        let strings = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        Self {
            known: true,
            sdr_formats: strings(&RENDER_SDR_FORMATS),
            hdr_formats: crate::hdr_delivery::supported_hdr_formats(),
            sdr_gamuts: strings(&RENDER_GAMUTS),
            hdr_gamuts: strings(&crate::hdr_delivery::HDR_GAMUTS),
        }
    }
}

/// `DeadlineStagingStateSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum StagingState {
    NotRequired,
    Ready,
    Unavailable(String),
    InsufficientSpace { required: i64, available: i64 },
}

/// `DeadlineConnectionStateSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum ConnectionState {
    NotConfigured,
    ReachabilityUnknown,
    /// SwiftUI's live adapter never probes the network, so these never occur live.
    #[allow(dead_code)]
    Reachable,
    #[allow(dead_code)]
    Unreachable(String),
}

/// `DeadlineBatchDeliverySnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub struct DeliveryFacts {
    pub destination_available_bytes: Option<i64>,
    pub estimated_required_bytes: Option<i64>,
    pub staging: StagingState,
    pub staging_root: Option<PathBuf>,
    pub connections: HashMap<String, ConnectionState>,
    pub remote_path: Option<RemotePathState>,
    pub supported_strategies: Vec<String>,
}

impl Default for DeliveryFacts {
    fn default() -> Self {
        Self {
            destination_available_bytes: None,
            estimated_required_bytes: None,
            staging: StagingState::NotRequired,
            staging_root: None,
            connections: HashMap::new(),
            remote_path: None,
            supported_strategies: vec![
                "originals".into(),
                "xmpSidecars".into(),
                "stagedCopies".into(),
            ],
        }
    }
}

/// `DeadlinePreflightRequest`. The rename plan comes from this app's planner, run by the
/// caller over the same images (see [`evaluate`]).
#[derive(Clone, Debug)]
pub struct Request {
    pub profile: SwiftDeadlineProfile,
    pub items: Vec<ItemSnapshot>,
    pub resources: Resources,
    pub capabilities: Capabilities,
    pub delivery: DeliveryFacts,
    /// `RenamePlanningEnvironment.isComplete`: the folder's existing files could be listed.
    pub rename_environment_complete: bool,
}

// ---------------------------------------------------------------------------------------------
// Profile blocks
// ---------------------------------------------------------------------------------------------

/// Swift's synthesized payload: `{"reference": {"_0": …}}`.
fn tagged(value: Option<&Value>) -> Option<(&str, &Value)> {
    let (tag, payload) = value?.as_object()?.iter().next()?;
    Some((tag.as_str(), payload.get("_0")?))
}

fn reference_id(payload: &Value) -> String {
    payload
        .get("identifier")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

enum Resolution<T> {
    None,
    Value(T),
    Missing(String),
}

fn resolve_validation(request: &Request) -> Resolution<ValidationProfile> {
    match request.profile.validation_source() {
        Ok(None) => Resolution::None,
        Ok(Some(ValidationSource::Snapshot(profile))) => Resolution::Value(profile),
        Ok(Some(ValidationSource::Reference { identifier, .. })) => request
            .resources
            .validation_profiles
            .get(&identifier)
            .cloned()
            .map_or(Resolution::Missing(identifier), Resolution::Value),
        Err(err) => Resolution::Missing(err.to_string()),
    }
}

/// The profile's export block: a snapshot, or a reference into `exportConfigurations`.
fn resolve_export(profile: &Value, resources: &Resources) -> Resolution<ExportSnapshot> {
    match tagged(profile.get("export")) {
        None => Resolution::None,
        Some(("snapshot", payload)) => ExportSnapshot::from_json(payload)
            .map_or_else(|e| Resolution::Missing(e.to_string()), Resolution::Value),
        Some((_, payload)) => {
            let id = reference_id(payload);
            resources
                .export_configurations
                .get(&id)
                .cloned()
                .map_or(Resolution::Missing(id), Resolution::Value)
        }
    }
}

/// `RenameCollisionPolicy` → this app's collision choice.
fn collision_choice(policy: Option<&Value>) -> CollisionChoice {
    let case = policy.and_then(|p| match p {
        Value::String(raw) => Some(raw.as_str()),
        Value::Object(o) => o.keys().next().map(String::as_str),
        _ => None,
    });
    match case {
        Some("skip") => CollisionChoice::Skip,
        Some("appendDeterministicSuffix") => CollisionChoice::DeterministicSuffix,
        _ => CollisionChoice::Block,
    }
}

/// The profile's rename recipe: `None` without a rename block, `Err(id)` for a reference the
/// recipe library doesn't hold.
pub fn resolve_rename(
    profile: &SwiftDeadlineProfile,
    resources: &Resources,
) -> Option<std::result::Result<(BatchRenameRecipe, CollisionChoice), String>> {
    let json = profile.to_json();
    let rename = json.get("rename")?;
    let collision = collision_choice(rename.get("collisionPolicy"));
    Some(match tagged(rename.get("recipe")) {
        Some(("snapshot", payload)) => BatchRenameRecipe::from_json(payload)
            .map(|recipe| (recipe, collision))
            .map_err(|e| e.to_string()),
        Some((_, payload)) => {
            let id = reference_id(payload);
            resources
                .rename_recipes
                .get(&id)
                .map(|(recipe, _)| (recipe.clone(), collision))
                .ok_or(id)
        }
        None => Err(String::new()),
    })
}

fn write_strategy(profile: &Value) -> &str {
    profile
        .get("metadataWriteStrategy")
        .and_then(Value::as_str)
        .unwrap_or("stagedCopies")
}

// ---------------------------------------------------------------------------------------------
// Evaluation
// ---------------------------------------------------------------------------------------------

fn code(case: &str, payload: Value) -> Value {
    json!({ case: payload })
}

fn bare(case: &str) -> Value {
    json!({ case: {} })
}

fn reference_code(case: &str, reference: &str) -> Value {
    code(case, json!({"reference": reference}))
}

fn identifier_code(case: &str, identifier: &str) -> Value {
    code(case, json!({"identifier": identifier}))
}

fn unlabeled(case: &str, value: impl Into<Value>) -> Value {
    code(case, json!({"_0": value.into()}))
}

#[derive(Default)]
struct Builder {
    issues: Vec<Issue>,
    occurrence: usize,
}

impl Builder {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        severity: Severity,
        check_rank: u8,
        image_index: Option<usize>,
        code: Value,
        message: impl Into<String>,
        detail: Option<String>,
    ) {
        let occurrence = self.occurrence;
        let id = match image_index {
            Some(index) => format!("image-{index}:{check_rank}:{occurrence}"),
            None => format!("batch:{check_rank}:{occurrence}"),
        };
        self.issues.push(Issue {
            id,
            severity,
            image_index,
            code,
            message: message.into(),
            detail,
            check_rank,
            occurrence,
        });
        self.occurrence += 1;
    }

    fn finish(mut self, item_count: usize, rename: Option<Vec<RenameEntry>>) -> Report {
        self.issues.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then(a.check_rank.cmp(&b.check_rank))
                .then(
                    a.image_index
                        .unwrap_or(usize::MAX)
                        .cmp(&b.image_index.unwrap_or(usize::MAX)),
                )
                .then(a.occurrence.cmp(&b.occurrence))
                .then(a.id.cmp(&b.id))
        });
        let mut image_issue_ids = vec![Vec::new(); item_count];
        for issue in &self.issues {
            if let Some(ids) = issue.image_index.and_then(|i| image_issue_ids.get_mut(i)) {
                ids.push(issue.id.clone());
            }
        }
        Report {
            issues: self.issues,
            image_issue_ids,
            rename,
        }
    }
}

/// `DeadlinePreflightService.evaluate`. `plan_rename` runs this app's rename planner over the
/// request's images (in order) with the profile's resolved recipe.
pub fn evaluate(
    request: &Request,
    plan_rename: &dyn Fn(&BatchRenameRecipe, CollisionChoice) -> Vec<RenamePlanItem>,
) -> Report {
    let mut b = Builder::default();
    let profile = request.profile.to_json();
    let validation = resolve_validation(request);
    let export = resolve_export(&profile, &request.resources);
    if let Resolution::Missing(reference) = &validation {
        b.push(
            Severity::Blocker,
            0,
            None,
            reference_code("missingValidationProfile", reference),
            crate::tr!("The deadline validation profile is unavailable."),
            Some(reference.clone()),
        );
    }
    append_missing_dependencies(request, &profile, &mut b);

    let strategy = write_strategy(&profile).to_string();
    let policy = request.profile.voice_memo_policy().raw();
    for (index, item) in request.items.iter().enumerate() {
        let at = Some(index);
        if let Resolution::Value(rules) = &validation {
            for issue in validation::validate(&item.metadata, rules) {
                b.push(
                    Severity::from_validation(issue.severity),
                    0,
                    at,
                    code(
                        "metadataValidation",
                        json!({"ruleID": issue.rule_id, "field": issue.field}),
                    ),
                    issue.message,
                    issue.detail,
                );
            }
        }
        for field in validation::all_fields() {
            if validation::field_contains_placeholder(field, &item.metadata) {
                let name = validation::field_display_name(field).unwrap_or(field);
                b.push(
                    Severity::Blocker,
                    1,
                    at,
                    code("unresolvedVariable", json!({"field": field})),
                    crate::tr!("%@ contains an unresolved template variable.", crate::l10n::tr(name)),
                    None,
                );
            }
        }
        for (path, field) in structured_placeholder_fields(&item.record) {
            b.push(
                Severity::Blocker,
                1,
                at,
                code("unresolvedStructuredVariable", json!({"field": field})),
                crate::tr!("Structured metadata contains an unresolved template variable."),
                Some(path),
            );
        }
        match &item.sidecar {
            SidecarState::Clean => {}
            SidecarState::Pending => b.push(
                Severity::Blocker,
                2,
                at,
                bare("sidecarPending"),
                crate::tr!("Metadata changes are still pending sidecar persistence."),
                None,
            ),
            SidecarState::Failed(message) => b.push(
                Severity::Blocker,
                2,
                at,
                bare("sidecarFailed"),
                crate::tr!("The latest sidecar write failed."),
                Some(message.clone()),
            ),
        }
        append_source_issues(item, index, &strategy, &mut b);
        if let Some(detail) = &item.stale_conflict {
            b.push(
                Severity::Blocker,
                5,
                at,
                bare("staleDescriptiveMetadataConflict"),
                crate::tr!("The XMP sidecar and embedded descriptive metadata conflict."),
                detail.clone(),
            );
        }
        append_c2pa_issue(item.c2pa, index, &mut b);
        append_voice_memo_issue(&item.voice_memo, policy, index, &mut b);
        if let Resolution::Value(export) = &export {
            append_export_issues(export, &request.capabilities, item, index, &mut b);
        }
    }
    if let Resolution::Missing(reference) = &export {
        b.push(
            Severity::Blocker,
            7,
            None,
            reference_code("missingExportConfiguration", reference),
            crate::tr!("The deadline export configuration is unavailable."),
            Some(reference.clone()),
        );
    }
    let rename = plan_rename_issues(request, plan_rename, &mut b);
    append_batch_delivery_issues(request, &profile, &strategy, &mut b);
    b.finish(request.items.len(), rename)
}

fn append_missing_dependencies(request: &Request, profile: &Value, b: &mut Builder) {
    if let Some(("reference", payload)) =
        tagged(profile.get("metadataTemplate").and_then(|t| t.get("source")))
    {
        let id = reference_id(payload);
        if !request.resources.metadata_template_ids.contains(&id) {
            b.push(
                Severity::Blocker,
                0,
                None,
                reference_code("missingMetadataTemplate", &id),
                crate::tr!("The deadline metadata template is unavailable."),
                Some(id.clone()),
            );
        }
    }
    for list in profile
        .get("requiredLists")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = reference_id(list);
        if !request.resources.list_ids.contains(&id) {
            b.push(
                Severity::Blocker,
                0,
                None,
                reference_code("missingRequiredList", &id),
                crate::tr!("A required deadline list is unavailable."),
                Some(id.clone()),
            );
        }
    }
}

fn append_source_issues(item: &ItemSnapshot, index: usize, strategy: &str, b: &mut Builder) {
    let source = &item.source;
    let at = Some(index);
    if !source.available {
        b.push(
            Severity::Blocker,
            4,
            at,
            bare("sourceUnavailable"),
            crate::tr!("The source image is unavailable."),
            None,
        );
    }
    if source.available && !source.readable {
        b.push(
            Severity::Blocker,
            4,
            at,
            bare("sourceUnreadable"),
            crate::tr!("The source image cannot be read with the current permissions."),
            None,
        );
    }
    if strategy == "originals" && source.available {
        if !source.writability_known {
            b.push(
                Severity::Blocker,
                4,
                at,
                bare("sourceWritabilityUnknown"),
                crate::tr!("Source writability has not been verified for original-file metadata updates."),
                None,
            );
        } else if !source.writable {
            b.push(
                Severity::Blocker,
                4,
                at,
                bare("sourceNotWritable"),
                crate::tr!("The source image cannot be updated with the current permissions."),
                None,
            );
        }
    }
    if !source.supported_format {
        let extension = item
            .source_path
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        b.push(
            Severity::Blocker,
            4,
            at,
            bare("unsupportedSourceFormat"),
            crate::tr!("The source image format is not supported."),
            Some(extension),
        );
    }
    if source.supported_format && !source.can_decode {
        b.push(
            Severity::Blocker,
            4,
            at,
            bare("sourceCannotDecode"),
            crate::tr!("The source image cannot be decoded for export."),
            None,
        );
    }
}

fn append_c2pa_issue(consequence: C2paConsequence, index: usize, b: &mut Builder) {
    use C2paConsequence::*;
    let (severity, message) = match consequence {
        None => return,
        Preserved => (Severity::Information, crate::tr!("The C2PA manifest will be preserved.")),
        OriginalWriteInvalidatesManifest => (
            Severity::Blocker,
            crate::tr!("Writing the original would invalidate its C2PA manifest."),
        ),
        DerivedOutputDropsManifest => (
            Severity::Warning,
            crate::tr!("The derived output will not retain the source C2PA manifest."),
        ),
        RequiresResigning => (
            Severity::Warning,
            crate::tr!("The delivered output must be signed with a new C2PA manifest."),
        ),
        UnsupportedProtectedSource => (
            Severity::Blocker,
            crate::tr!("The configured pipeline cannot safely process this C2PA-protected source."),
        ),
    };
    b.push(
        severity,
        6,
        Some(index),
        unlabeled("c2pa", consequence.raw()),
        message,
        Option::None,
    );
}

fn append_voice_memo_issue(state: &VoiceMemoState, policy: &str, index: usize, b: &mut Builder) {
    use VoiceMemoState::*;
    let (severity, case, message, detail) = match (policy, state) {
        ("exclude", Available { .. }) => (
            Severity::Information,
            "voiceMemoExcluded",
            crate::tr!("The associated voice memo will be excluded from delivery."),
            Option::None,
        ),
        ("exclude", Missing(_) | Invalid) => (
            Severity::Information,
            "voiceMemoExcluded",
            crate::tr!("Voice-memo delivery is excluded; unavailable companion evidence will not block Send."),
            Option::None,
        ),
        ("includeWhenAvailable" | "require", Available { .. }) => (
            Severity::Information,
            "voiceMemoIncluded",
            crate::tr!("The proven voice-memo WAV will be staged, verified, and sent with this image."),
            Option::None,
        ),
        ("includeWhenAvailable", Missing(filename)) => (
            Severity::Warning,
            "voiceMemoUnavailable",
            crate::tr!("The saved voice memo is missing and will not be delivered."),
            Some(filename.clone()),
        ),
        ("includeWhenAvailable", Invalid) => (
            Severity::Warning,
            "voiceMemoUnavailable",
            crate::tr!("The voice-memo relationship could not be verified and will not be delivered."),
            Option::None,
        ),
        ("require", None) => (
            Severity::Blocker,
            "voiceMemoUnavailable",
            crate::tr!("This profile requires a voice memo for every image."),
            Option::None,
        ),
        ("require", Missing(filename)) => (
            Severity::Blocker,
            "voiceMemoUnavailable",
            crate::tr!("The required saved voice memo is missing."),
            Some(filename.clone()),
        ),
        ("require", Invalid) => (
            Severity::Blocker,
            "voiceMemoUnavailable",
            crate::tr!("The required voice-memo relationship could not be verified."),
            Option::None,
        ),
        _ => return,
    };
    b.push(severity, 6, Some(index), bare(case), message, detail);
}

fn append_export_issues(
    export: &ExportSnapshot,
    capabilities: &Capabilities,
    item: &ItemSnapshot,
    index: usize,
    b: &mut Builder,
) {
    let at = Some(index);
    if !(0.0..=1.0).contains(&export.sdr_quality) || !(0.0..=1.0).contains(&export.hdr_quality) {
        b.push(
            Severity::Blocker,
            7,
            at,
            bare("invalidExportQuality"),
            crate::tr!("The configured export quality is outside the supported range."),
            None,
        );
    }
    if let Some(maximum) = export.maximum_output_byte_count.filter(|m| *m <= 0) {
        b.push(
            Severity::Blocker,
            7,
            at,
            bare("invalidMaximumOutputByteCount"),
            crate::tr!("The configured maximum encoded output size is invalid."),
            Some(crate::tr!("Maximum: %lld bytes.", maximum)),
        );
    }
    if let Some(maximum) = export.maximum_output_byte_count.filter(|m| *m > 0) {
        match item.estimated_output_bytes.filter(|e| *e >= 0) {
            Some(estimate) if estimate > maximum => b.push(
                Severity::Blocker,
                7,
                at,
                code(
                    "estimatedOutputExceedsMaximum",
                    json!({"estimatedBytes": estimate, "maximumBytes": maximum}),
                ),
                crate::tr!("The estimated encoded output exceeds the configured per-file limit."),
                Some(crate::tr!(
                    "Estimated: %lld bytes; maximum: %lld bytes.",
                    estimate,
                    maximum
                )),
            ),
            Some(_) => {}
            None => b.push(
                Severity::Warning,
                7,
                at,
                code("outputSizeEstimateUnknown", json!({"maximumBytes": maximum})),
                crate::tr!("The encoded output size cannot be predicted reliably before rendering."),
                Some(crate::tr!(
                    "The final staged file will be refused above %lld bytes.",
                    maximum
                )),
            ),
        }
    }
    if !capabilities.known {
        b.push(
            Severity::Blocker,
            7,
            at,
            bare("exportCapabilitiesUnknown"),
            crate::tr!("Export format and gamut capabilities have not been captured."),
            None,
        );
        return;
    }
    let (formats, gamuts, format, gamut, range) = if item.source.is_hdr {
        (
            &capabilities.hdr_formats,
            &capabilities.hdr_gamuts,
            &export.hdr_format,
            &export.hdr_gamut,
            "HDR",
        )
    } else {
        (
            &capabilities.sdr_formats,
            &capabilities.sdr_gamuts,
            &export.sdr_format,
            &export.sdr_gamut,
            "SDR",
        )
    };
    if !formats.contains(format) {
        b.push(
            Severity::Blocker,
            7,
            at,
            unlabeled(&format!("unavailable{range}ExportFormat"), format.clone()),
            if range == "HDR" {
                crate::tr!("The configured HDR export format is unavailable.")
            } else {
                crate::tr!("The configured SDR export format is unavailable.")
            },
            Some(format.clone()),
        );
    }
    if !gamuts.contains(gamut) {
        b.push(
            Severity::Blocker,
            7,
            at,
            unlabeled(&format!("unavailable{range}ExportGamut"), gamut.clone()),
            if range == "HDR" {
                crate::tr!("The configured HDR export gamut is unavailable.")
            } else {
                crate::tr!("The configured SDR export gamut is unavailable.")
            },
            Some(gamut.clone()),
        );
    }
    if let (Some(width), Some(height)) = (item.source.pixel_width, item.source.pixel_height) {
        if width <= 0 || height <= 0 {
            b.push(
                Severity::Blocker,
                7,
                at,
                bare("invalidSourceDimensions"),
                crate::tr!("The source image dimensions are invalid."),
                Some(format!("{width} × {height}")),
            );
            return;
        }
        if let Some(limit) = export.maximum_dimension()
            && width.max(height) > i64::from(limit)
        {
            b.push(
                Severity::Information,
                7,
                at,
                code("exportWillDownscale", json!({"maximumDimension": limit})),
                crate::tr!(
                    "Export will downscale the image to a maximum dimension of %lld pixels.",
                    limit
                ),
                Some(crate::tr!("Source: %lld × %lld", width, height)),
            );
        }
    }
}

/// `RenamePlanIssue.Kind` for one of this app's rename planner notes.
fn rename_kind(text: &str) -> &'static str {
    if text.starts_with("Missing ") {
        "missingValue"
    } else if text.starts_with("Invalid regular expression") {
        "recipeProblem"
    } else if text.starts_with("Duplicates row") {
        "duplicateTarget"
    } else if text.starts_with("Already exists") {
        "existingDestination"
    } else if text.starts_with("Could not find a free suffix") {
        "deterministicSuffixExhausted"
    } else if text.starts_with("Conflict resolved") {
        "deterministicSuffixApplied"
    } else if text.starts_with("Case-only rename") {
        "caseOnlyRename"
    } else if text.starts_with("No recognized image extension") {
        "unrecognizedImageExtension"
    } else {
        "invalidFilename"
    }
}

/// `renameMessage(for:)`.
fn rename_message(kind: &str) -> &'static str {
    match kind {
        "missingValue" => crate::tr!("The rename recipe is missing a required value."),
        "recipeProblem" => crate::tr!("The rename recipe could not be evaluated."),
        "duplicateTarget" => crate::tr!("Multiple planned artifacts have the same destination."),
        "existingDestination" => crate::tr!("A planned rename destination already exists."),
        "caseInsensitiveCollision" => {
            crate::tr!("A planned rename conflicts on a case-insensitive filesystem.")
        }
        "unrecognizedImageExtension" => {
            crate::tr!("The rename removes the recognized image extension. The file will no longer appear in image views.")
        }
        "caseOnlyRename" => crate::tr!("The rename changes only filename capitalization."),
        "deterministicSuffixApplied" => crate::tr!("A deterministic suffix will resolve a rename conflict."),
        "deterministicSuffixExhausted" => crate::tr!("No available deterministic rename suffix was found."),
        "originalFilenameXMPSidecarMissing" => {
            crate::tr!("Original-filename preservation requires an existing XMP sidecar for this RAW file.")
        }
        "sharedArtifactSplit" => crate::tr!("Files that share a sidecar would be renamed to different names."),
        _ => crate::tr!("The rename recipe produced an invalid filename."),
    }
}

/// `makeRenamePlan`.
fn plan_rename_issues(
    request: &Request,
    plan_rename: &dyn Fn(&BatchRenameRecipe, CollisionChoice) -> Vec<RenamePlanItem>,
    b: &mut Builder,
) -> Option<Vec<RenameEntry>> {
    let (recipe, collision) = match resolve_rename(&request.profile, &request.resources)? {
        Ok(resolved) => resolved,
        Err(reference) => {
            b.push(
                Severity::Blocker,
                3,
                None,
                reference_code("missingRenameRecipe", &reference),
                crate::tr!("The deadline rename recipe is unavailable."),
                Some(reference.clone()),
            );
            return None;
        }
    };
    let plan = plan_rename(&recipe, collision);
    if !request.rename_environment_complete {
        b.push(
            Severity::Blocker,
            3,
            None,
            bare("renameEnvironmentUnavailable"),
            crate::tr!("The rename preview has not been checked against the destination's existing files."),
            None,
        );
    }
    let mut entries = Vec::with_capacity(request.items.len());
    for (index, item) in request.items.iter().enumerate() {
        let row = plan.iter().find(|row| row.original == item.source_path);
        let Some(row) = row else {
            entries.push(RenameEntry {
                status: RenameItemStatus::Blocked,
                planned_filename: None,
            });
            continue;
        };
        for issue in &row.issues {
            let kind = rename_kind(&issue.text);
            b.push(
                if issue.blocking {
                    Severity::Blocker
                } else {
                    Severity::Warning
                },
                3,
                Some(index),
                unlabeled("rename", kind),
                rename_message(kind),
                Some(issue.text.clone()),
            );
        }
        entries.push(RenameEntry {
            status: row.status,
            planned_filename: matches!(row.status, RenameItemStatus::Rename | RenameItemStatus::Unchanged)
                .then(|| row.target.file_name().map(|n| n.to_string_lossy().into_owned()))
                .flatten(),
        });
    }
    Some(entries)
}

fn append_batch_delivery_issues(
    request: &Request,
    profile: &Value,
    strategy: &str,
    b: &mut Builder,
) {
    let delivery = &request.delivery;
    if !delivery.supported_strategies.iter().any(|s| s == strategy) {
        b.push(
            Severity::Blocker,
            8,
            None,
            unlabeled("unsupportedDeliveryWriteStrategy", strategy),
            crate::tr!("The live delivery adapter does not support this metadata write strategy."),
            Some(strategy.to_string()),
        );
    }
    if let Some(required) = delivery.estimated_required_bytes {
        match delivery.destination_available_bytes {
            Some(available) if required > available => b.push(
                Severity::Blocker,
                8,
                None,
                code(
                    "insufficientDestinationSpace",
                    json!({"requiredBytes": required, "availableBytes": available}),
                ),
                crate::tr!("The destination does not have enough free space."),
                Some(crate::tr!(
                    "Required: %lld bytes; available: %lld bytes.",
                    required,
                    available
                )),
            ),
            Some(_) => {}
            None => b.push(
                Severity::Warning,
                8,
                None,
                bare("destinationSpaceUnknown"),
                crate::tr!("Destination free space has not been measured."),
                None,
            ),
        }
    } else if profile.get("export").is_some() || strategy == "stagedCopies" {
        b.push(
            Severity::Warning,
            8,
            None,
            bare("deliverySizeUnknown"),
            crate::tr!("The required delivery size has not been estimated."),
            None,
        );
    }
    match &delivery.staging {
        StagingState::NotRequired if strategy == "stagedCopies" => b.push(
            Severity::Blocker,
            8,
            None,
            bare("stagingUnavailable"),
            crate::tr!("The staged-copy workflow has no validated staging location."),
            None,
        ),
        StagingState::NotRequired | StagingState::Ready => {}
        StagingState::Unavailable(reason) => b.push(
            Severity::Blocker,
            8,
            None,
            bare("stagingUnavailable"),
            crate::tr!("The staging location is unavailable."),
            Some(reason.clone()),
        ),
        StagingState::InsufficientSpace {
            required,
            available,
        } => b.push(
            Severity::Blocker,
            8,
            None,
            code(
                "stagingInsufficientSpace",
                json!({"requiredBytes": required, "availableBytes": available}),
            ),
            crate::tr!("The staging location does not have enough free space."),
            Some(crate::tr!(
                "Required: %lld bytes; available: %lld bytes.",
                required,
                available
            )),
        ),
    }
    let Some((identifier, template)) = request.profile.destination() else {
        return;
    };
    match delivery
        .connections
        .get(&identifier)
        .unwrap_or(&ConnectionState::NotConfigured)
    {
        ConnectionState::NotConfigured => b.push(
            Severity::Blocker,
            9,
            None,
            identifier_code("connectionNotConfigured", &identifier),
            crate::tr!("The deadline destination connection is not configured."),
            Some(identifier.clone()),
        ),
        ConnectionState::ReachabilityUnknown => b.push(
            Severity::Warning,
            9,
            None,
            identifier_code("connectionReachabilityUnknown", &identifier),
            crate::tr!("The deadline destination has not been reachability-checked."),
            Some(identifier.clone()),
        ),
        ConnectionState::Reachable => {}
        ConnectionState::Unreachable(reason) => b.push(
            Severity::Blocker,
            9,
            None,
            identifier_code("connectionUnreachable", &identifier),
            crate::tr!("The deadline destination is not reachable."),
            Some(reason.clone()),
        ),
    }
    match &delivery.remote_path {
        None => b.push(
            Severity::Blocker,
            10,
            None,
            bare("remotePathInvalid"),
            crate::tr!("The remote delivery path has not been validated."),
            Some(template),
        ),
        Some(RemotePathState::Valid(_)) => {}
        Some(RemotePathState::Invalid(reason)) => b.push(
            Severity::Blocker,
            10,
            None,
            bare("remotePathInvalid"),
            crate::tr!("The remote delivery path is invalid."),
            Some(reason.clone()),
        ),
        Some(RemotePathState::UnresolvedVariables(variables)) => b.push(
            Severity::Blocker,
            10,
            None,
            unlabeled("remotePathHasUnresolvedVariables", json!(variables)),
            "The remote delivery path contains unresolved variables.",
            Some(variables.join(", ")),
        ),
    }
}

/// `structuredPlaceholderFields(in:)` over the `IPTCMetadata` JSON: each hit's technical path
/// and its `DeadlineStructuredMetadataField` JSON.
fn structured_placeholder_fields(record: &Value) -> Vec<(String, Value)> {
    let has = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(validation::contains_placeholder);
    let list = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect()
    };
    let suffix = |i: Option<usize>| i.map(|i| format!("[{i}]")).unwrap_or_default();
    let mut fields = Vec::new();
    if let Some(contact) = record.get("creatorContactInfo").filter(|c| c.is_object()) {
        let mut push = |field: &str, value_index: Option<usize>| {
            let mut payload = json!({"field": field});
            if let Some(i) = value_index {
                payload["valueIndex"] = json!(i);
            }
            fields.push((
                format!("creatorContactInfo.{field}{}", suffix(value_index)),
                json!({"creatorContact": payload}),
            ));
        };
        for (i, value) in list(contact.get("addressLines")).iter().enumerate() {
            if validation::contains_placeholder(value) {
                push("addressLine", Some(i));
            }
        }
        for (field, key) in [
            ("city", "city"),
            ("region", "region"),
            ("postalCode", "postalCode"),
            ("country", "country"),
        ] {
            if has(contact.get(key)) {
                push(field, None);
            }
        }
        for (field, key) in [
            ("email", "emails"),
            ("phoneNumber", "phoneNumbers"),
            ("webURL", "webURLs"),
        ] {
            for (i, value) in list(contact.get(key)).iter().enumerate() {
                if validation::contains_placeholder(value) {
                    push(field, Some(i));
                }
            }
        }
    }
    for (key, case, shown) in [
        ("locationsCreated", "locationCreated", false),
        ("locationsShown", "locationShown", true),
    ] {
        let _ = shown;
        for (location_index, location) in record
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let mut push = |field: &str, value_index: Option<usize>| {
                let mut payload = json!({"locationIndex": location_index, "field": field});
                if let Some(i) = value_index {
                    payload["valueIndex"] = json!(i);
                }
                fields.push((
                    format!("{key}[{location_index}].{field}{}", suffix(value_index)),
                    json!({ case: payload }),
                ));
            };
            for (i, value) in list(location.get("identifiers")).iter().enumerate() {
                if validation::contains_placeholder(value) {
                    push("identifier", Some(i));
                }
            }
            for field in [
                "name",
                "sublocation",
                "city",
                "provinceState",
                "countryName",
                "countryCode",
                "worldRegion",
            ] {
                if has(location.get(field)) {
                    push(field, None);
                }
            }
        }
    }
    fields
}

// ---------------------------------------------------------------------------------------------
// Live snapshot
// ---------------------------------------------------------------------------------------------

/// One selected image as the app holds it.
#[derive(Clone, Debug)]
pub struct LiveItem {
    pub path: PathBuf,
    pub metadata: PhotoMetadata,
    pub technical: TechnicalMeta,
}

/// Everything the live adapter reads from the app, copied so it can run off the main thread.
#[derive(Clone, Debug)]
pub struct LiveInputs {
    pub profile: SwiftDeadlineProfile,
    pub items: Vec<LiveItem>,
    /// `MetadataTemplate.id`s.
    pub template_ids: Vec<String>,
    /// The app's current export settings (`photo-agent.export.current.v1`).
    pub current_export: ExportSnapshot,
    /// Configured FTP/SFTP connection IDs.
    pub connection_ids: Vec<String>,
    /// The rename recipe library: (preset ID, recipe, collision choice).
    pub rename_presets: Vec<(String, BatchRenameRecipe, CollisionChoice)>,
    /// This app's rename plan for `items`, run with the profile's recipe when it resolves.
    pub rename_plan: Option<Vec<RenamePlanItem>>,
    /// The folder the rename plan checks for existing names.
    pub rename_directory: Option<PathBuf>,
    /// `<Application Support>/Aagedal Photo Agent/DeliveryStaging`.
    pub staging_root: Option<PathBuf>,
    /// The approved keywords list file, when it exists.
    pub approved_keywords_list_exists: bool,
}

/// A finished live preflight: the exact request, its report, and the revision it describes.
#[derive(Clone, Debug)]
pub struct PreflightRun {
    pub request: Request,
    pub report: Report,
    pub revision: RevisionToken,
}

/// `DeadlineLiveResourceIdentifier.persisted`: both UUID spellings resolve.
fn both_spellings(id: &str) -> [String; 2] {
    [id.to_ascii_uppercase(), id.to_ascii_lowercase()]
}

fn file_stat(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Some((meta.len(), modified))
}

/// `DeadlineLiveVoiceMemoCapture.live`, without hashing (freezing hashes the memo).
pub fn voice_memo_state(photo: &Path) -> VoiceMemoState {
    match crate::sidecar_ownership::voice_memo_link(photo) {
        Ok(None) => VoiceMemoState::None,
        Ok(Some((link, memo))) => {
            if !memo.is_file() {
                return VoiceMemoState::Missing(
                    memo.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            }
            VoiceMemoState::Available {
                memo: crate::delivery_plan::canonical_path(&memo).unwrap_or(memo),
                profile_identifier: link.profile_identifier,
            }
        }
        Err(_) => VoiceMemoState::Invalid,
    }
}

/// `sourceSnapshot(_:profile:)`.
fn source_snapshot(item: &LiveItem, strategy: &str, has_export: bool) -> ItemSnapshot {
    let path = &item.path;
    let available = path.is_file();
    let readable = available && std::fs::File::open(path).is_ok();
    let tech = &item.technical;
    let native = (readable && tech.width > 0 && tech.height > 0)
        .then_some((i64::from(tech.width), i64::from(tech.height)))
        .or_else(|| {
            readable
                .then(|| image::image_dimensions(path).ok())
                .flatten()
                .map(|(w, h)| (i64::from(w), i64::from(h)))
        });
    let orientation = (tech.orientation > 0).then_some(tech.orientation);
    let dimensions = native.map(|(w, h)| {
        if (5..=8).contains(&tech.orientation) {
            (h, w)
        } else {
            (w, h)
        }
    });
    let mut snapshot = ItemSnapshot::new(path.clone(), item.metadata.clone());
    snapshot.exif_orientation = orientation;
    // `hasPendingMetadataChanges`, read here so the main thread never parses sidecars.
    snapshot.sidecar = if crate::pending_metadata::has_pending(path) {
        SidecarState::Pending
    } else {
        SidecarState::Clean
    };
    snapshot.source = SourceFacts {
        available,
        readable,
        writable: false,
        writability_known: false,
        supported_format: crate::decoder::is_supported_photo(path),
        can_decode: native.is_some(),
        byte_count: std::fs::metadata(path).ok().map(|m| m.len() as i64),
        pixel_width: dimensions.map(|d| d.0),
        pixel_height: dimensions.map(|d| d.1),
        // `ImageFile.isNativeHDR`.
        is_hdr: readable && crate::hdr_delivery::source_is_native_hdr(path),
    };
    snapshot.c2pa = if !tech.has_c2pa {
        C2paConsequence::None
    } else {
        match strategy {
            "originals" => C2paConsequence::OriginalWriteInvalidatesManifest,
            "xmpSidecars" => C2paConsequence::Preserved,
            _ if has_export => C2paConsequence::DerivedOutputDropsManifest,
            _ => C2paConsequence::RequiresResigning,
        }
    };
    snapshot.voice_memo = voice_memo_state(path);
    snapshot.stat = if readable { file_stat(path) } else { None };
    snapshot
}

/// `prepareAndVerifyApplicationStagingRoot` plus the capacity check.
fn staging_state(root: Option<&Path>, required: Option<i64>) -> StagingState {
    let Some(root) = root else {
        return StagingState::Unavailable(
            crate::tr!("The application staging root is unavailable.").into(),
        );
    };
    let verified = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(root)?;
        let probe = root.join(format!(".probe-{}", uuid::Uuid::new_v4()));
        std::fs::write(&probe, b"")?;
        std::fs::remove_file(&probe)
    })();
    if verified.is_err() || !root.is_dir() {
        return StagingState::Unavailable(
            crate::tr!("The application staging root could not be verified.").into(),
        );
    }
    match crate::delivery_staging::available_capacity(root) {
        Some(available) => match required {
            Some(required) if required > available => {
                StagingState::InsufficientSpace { required, available }
            }
            _ => StagingState::Ready,
        },
        None => StagingState::Unavailable(
            crate::tr!("The application staging root could not be verified.").into(),
        ),
    }
}

fn revision_part(value: &impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    // Keep within a double's exact integers: Swift decodes it as `UInt64`.
    hasher.finish() & ((1 << 52) - 1)
}

/// `DeadlinePreflightLiveSnapshotAdapter.capture` and `evaluate` in one step.
pub fn capture(inputs: &LiveInputs) -> PreflightRun {
    let profile_json = inputs.profile.to_json();
    let strategy = write_strategy(&profile_json).to_string();
    let has_export = profile_json.get("export").is_some();

    let mut resources = Resources::default();
    if let Ok(Some(ValidationSource::Reference { identifier, .. })) =
        inputs.profile.validation_source()
        && let Some(rules) = validation::resolve_reference(&identifier)
    {
        resources.validation_profiles.insert(identifier, rules);
    }
    for id in &inputs.template_ids {
        resources.metadata_template_ids.insert(id.clone());
        resources.metadata_template_ids.extend(both_spellings(id));
    }
    if inputs.approved_keywords_list_exists {
        resources.list_ids.insert(APPROVED_KEYWORDS_LIST.into());
    }
    for (id, recipe, collision) in &inputs.rename_presets {
        for key in both_spellings(id) {
            resources
                .rename_recipes
                .insert(key, (recipe.clone(), *collision));
        }
    }
    resources.export_configurations.insert(
        crate::delivery_plan::LIVE_EXPORT_REFERENCE.into(),
        inputs.current_export.clone(),
    );

    let mut connections = HashMap::new();
    for id in &inputs.connection_ids {
        if let Ok(uuid) = uuid::Uuid::parse_str(id) {
            connections.insert(uuid.hyphenated().to_string(), ConnectionState::ReachabilityUnknown);
        }
    }
    let remote_path = inputs
        .profile
        .destination()
        .map(|(_, template)| crate::delivery_plan::remote_path_state(&template));
    let (staging, staging_root) = if strategy == "stagedCopies" {
        (
            staging_state(inputs.staging_root.as_deref(), None),
            inputs.staging_root.clone(),
        )
    } else {
        (StagingState::NotRequired, None)
    };
    let delivery = DeliveryFacts {
        destination_available_bytes: None,
        estimated_required_bytes: None,
        staging,
        staging_root,
        connections,
        remote_path,
        supported_strategies: vec!["stagedCopies".into()],
    };
    let items: Vec<ItemSnapshot> = inputs
        .items
        .iter()
        .map(|item| source_snapshot(item, &strategy, has_export))
        .collect();
    let request = Request {
        profile: inputs.profile.clone(),
        items,
        resources,
        capabilities: Capabilities::renderer(),
        delivery,
        rename_environment_complete: inputs.rename_directory.as_deref().is_some_and(Path::is_dir),
    };
    let planned = inputs.rename_plan.clone().unwrap_or_default();
    let report = evaluate(&request, &|_, _| planned.clone());
    let revision = RevisionToken {
        selection_source_revision: revision_part(
            &request
                .items
                .iter()
                .map(|i| (i.source_path.clone(), i.stat))
                .collect::<Vec<_>>(),
        ),
        metadata_revision: revision_part(
            &request
                .items
                .iter()
                .map(|i| i.record.to_string())
                .collect::<Vec<_>>(),
        ),
        profile_revision: revision_part(&profile_json.to_string()),
        resource_revision: revision_part(&(
            inputs.template_ids.clone(),
            inputs.approved_keywords_list_exists,
            inputs.current_export.to_json().to_string(),
            inputs
                .rename_presets
                .iter()
                .map(|p| (p.0.clone(), p.1.to_json().to_string()))
                .collect::<Vec<_>>(),
        )),
        rename_environment_revision: revision_part(&(
            inputs.rename_directory.clone(),
            report.rename.as_ref().map(|r| {
                r.iter()
                    .map(|e| e.planned_filename.clone())
                    .collect::<Vec<_>>()
            }),
        )),
        export_capability_revision: revision_part(&RENDER_SDR_FORMATS),
        delivery_snapshot_revision: revision_part(&(
            inputs.connection_ids.clone(),
            inputs.staging_root.clone(),
            format!("{:?}", request.delivery.staging),
        )),
    };
    PreflightRun {
        request,
        report,
        revision,
    }
}

// ---------------------------------------------------------------------------------------------
// Freezing
// ---------------------------------------------------------------------------------------------

fn swift_key(name: &str) -> String {
    normalize(name, NormalizationForm::Nfc).to_lowercase()
}

/// `DeliveryPlanningService.makePlan`: the exact plan for a finished preflight. `current` is
/// each image's metadata JSON now; the sources are hashed here and must not have changed.
pub fn freeze(
    run: &PreflightRun,
    current: &[Value],
    accepted_warning_ids: &BTreeSet<String>,
) -> Result<DeliveryPlan> {
    let request = &run.request;
    let report = &run.report;
    if request.items.is_empty() {
        bail!(crate::tr!("A delivery plan requires at least one selected image."));
    }
    if current.len() != request.items.len() {
        bail!(crate::tr!(
            "Preflight contains %lld item(s), but %lld delivery input(s) were supplied.",
            request.items.len(),
            current.len()
        ));
    }
    request.profile.validate()?;
    if report.is_blocked() {
        bail!(crate::tr!(
            "The delivery plan cannot be frozen while preflight has %lld blocker(s).",
            report.count(Severity::Blocker)
        ));
    }
    let warnings: BTreeSet<String> = report.warning_ids().into_iter().collect();
    let missing: Vec<&String> = warnings.difference(accepted_warning_ids).collect();
    if !missing.is_empty() {
        bail!(crate::tr!(
            "Every warning must be accepted before freezing the plan: %@.",
            missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    let unexpected: Vec<&String> = accepted_warning_ids.difference(&warnings).collect();
    if !unexpected.is_empty() {
        bail!(crate::tr!(
            "The warning acceptance contains stale or unknown issues: %@.",
            unexpected.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if report.image_issue_ids.len() != request.items.len() {
        bail!(crate::tr!("The preflight result does not describe the supplied preflight request."));
    }
    let profile_json = request.profile.to_json();
    let rename_configured = profile_json.get("rename").is_some();
    if rename_configured {
        let rows = report.rename.as_ref().ok_or_else(|| {
            anyhow!(crate::tr!("The selected profile requires rename output, but preflight has no rename plan."))
        })?;
        if rows.len() != request.items.len() {
            bail!(crate::tr!("The preflight result does not describe the supplied preflight request."));
        }
    }

    let export = match resolve_export(&profile_json, &request.resources) {
        Resolution::Value(export) => export,
        _ => bail!(crate::tr!("The selected profile has no resolved export configuration.")),
    };
    let (connection, _) = request
        .profile
        .destination()
        .ok_or_else(|| anyhow!(crate::tr!("The selected profile has no delivery destination.")))?;
    if !is_canonical_connection_identifier(&connection) {
        bail!(crate::tr!("The resolved destination does not match the selected profile."));
    }
    let Some(RemotePathState::Valid(remote_path)) = &request.delivery.remote_path else {
        bail!(crate::tr!("The remote delivery path is not fully resolved."));
    };
    if !is_safe_resolved_remote_path(remote_path) {
        bail!(crate::tr!("The resolved destination path is not a safe remote path."));
    }
    let gps_remove = profile_json.get("gpsPolicy").and_then(Value::as_str) == Some("remove");
    let render_and_write = RenderWriteSnapshot {
        export: export.clone(),
        metadata_write_strategy: write_strategy(&profile_json).to_string(),
        gps_policy: profile_json
            .get("gpsPolicy")
            .and_then(Value::as_str)
            .unwrap_or("keep")
            .to_string(),
        verification_fields: WRITABLE_FIELDS.iter().map(|s| s.to_string()).collect(),
    };
    let policy = request.profile.voice_memo_policy().raw();

    let mut items = Vec::with_capacity(request.items.len());
    let mut sources = HashSet::new();
    let mut outputs = HashSet::new();
    for (index, item) in request.items.iter().enumerate() {
        if current[index] != item.record {
            bail!(crate::tr!("Resolved metadata for item %lld changed after preflight.", index));
        }
        let pixel_size = item
            .source
            .pixel_width
            .zip(item.source.pixel_height)
            .map(|(w, h)| (w.max(0) as u32, h.max(0) as u32));
        let revision = SourceRevision::capture(&item.source_path, pixel_size, item.exif_orientation)
            .map_err(|_| anyhow!(crate::tr!("The source bytes for item %lld changed after preflight.", index)))?;
        let unchanged = item.stat.is_some_and(|(len, modified)| {
            revision.byte_count == len as i64
                && revision.content_modification_date == (modified * 1000) as f64
        });
        if !unchanged {
            bail!(crate::tr!("The source bytes for item %lld changed after preflight.", index));
        }
        let source_path = revision.path().unwrap_or_else(|| item.source_path.clone());
        if !sources.insert(source_path.clone()) {
            bail!(crate::tr!(
                "The source %@ occurs more than once in the delivery plan.",
                item.file_name()
            ));
        }

        let named = if rename_configured {
            let entry = report
                .rename
                .as_ref()
                .and_then(|rows| rows.get(index))
                .ok_or_else(|| {
                    anyhow!(crate::tr!("The selected profile requires rename output, but preflight has no rename plan."))
                })?;
            match (&entry.status, &entry.planned_filename) {
                (RenameItemStatus::Rename | RenameItemStatus::Unchanged, Some(name)) => {
                    name.clone()
                }
                _ => bail!(crate::tr!("The rename output for item %lld is incomplete.", index)),
            }
        } else {
            item.file_name()
        };
        let stem = Path::new(&named)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let output = output_filename(&stem, item.source.is_hdr, &export)
            .ok_or_else(|| anyhow!(crate::tr!("The planned output filename for item %lld is invalid.", index)))?;
        if !outputs.insert(swift_key(&output)) {
            bail!(crate::tr!("More than one staged output would be named %@.", output));
        }

        let mut metadata = item.record.clone();
        if let Some(fields) = metadata.as_object_mut() {
            fields.remove("cameraRaw");
            fields.remove("exifOrientation");
            if gps_remove {
                fields.remove("latitude");
                fields.remove("longitude");
            }
        }

        let voice_memo = match (&item.voice_memo, policy) {
            (_, "exclude") => None,
            (VoiceMemoState::Available { memo, profile_identifier }, _) => {
                let stale = || anyhow!(crate::tr!("The preflight result does not describe the supplied preflight request."));
                match voice_memo_state(&item.source_path) {
                    VoiceMemoState::Available {
                        memo: now,
                        profile_identifier: now_profile,
                    } if &now == memo && &now_profile == profile_identifier => {}
                    _ => return Err(stale()),
                }
                if !memo
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
                {
                    bail!(crate::tr!("The planned output filename for item %lld is invalid.", index));
                }
                let memo_output = format!("{stem}.WAV");
                if !is_valid_output_filename(&memo_output) {
                    bail!(crate::tr!("The planned output filename for item %lld is invalid.", index));
                }
                if !outputs.insert(swift_key(&memo_output)) {
                    bail!(crate::tr!("More than one staged output would be named %@.", memo_output));
                }
                let revision = SourceRevision::capture(memo, None, None).map_err(|_| stale())?;
                Some(PlanVoiceMemo {
                    source_revision: revision,
                    output_filename: memo_output.clone(),
                    staged_relative_path: memo_output,
                })
            }
            (_, "require") => {
                bail!(crate::tr!("The preflight result does not describe the supplied preflight request."))
            }
            _ => None,
        };

        let mut planned = PlanItem {
            item_index: index,
            source_revision: revision,
            resolved_metadata: metadata,
            output_filename: output.clone(),
            staged_relative_path: output,
            is_hdr: item.source.is_hdr,
            develop_snapshot: None,
            stage_input_fingerprint: String::new(),
            voice_memo,
        };
        planned.stage_input_fingerprint = stage_fingerprint(&planned, &render_and_write);
        items.push(planned);
    }

    let mut plan = DeliveryPlan {
        schema_version: PLAN_SCHEMA,
        fingerprint: String::new(),
        profile: profile_json,
        preflight: report.snapshot(&run.revision),
        render_and_write,
        destination: DestinationSnapshot {
            connection_identifier: connection,
            resolved_remote_path: remote_path.clone(),
        },
        accepted_warning_ids: accepted_warning_ids.iter().cloned().collect(),
        items,
    };
    plan.fingerprint = plan.compute_fingerprint();
    plan.validate_frozen()?;
    Ok(plan)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::delivery_plan::tests::{CONNECTION, TestDir, export, profile_json};
    use crate::rename::RenameIssue;

    pub fn profile(change: impl FnOnce(&mut Value)) -> SwiftDeadlineProfile {
        let mut value = profile_json();
        change(&mut value);
        SwiftDeadlineProfile::from_json(&value).unwrap()
    }

    fn meta(headline: &str) -> PhotoMetadata {
        PhotoMetadata {
            headline: headline.into(),
            ..PhotoMetadata::default()
        }
    }

    /// A request that passes every check except the live-adapter warnings.
    pub fn request(profile: SwiftDeadlineProfile, items: Vec<ItemSnapshot>) -> Request {
        let mut connections = HashMap::new();
        connections.insert(CONNECTION.to_string(), ConnectionState::ReachabilityUnknown);
        let mut resources = Resources::default();
        resources.export_configurations.insert(
            crate::delivery_plan::LIVE_EXPORT_REFERENCE.into(),
            export(),
        );
        Request {
            profile,
            items,
            resources,
            capabilities: Capabilities::renderer(),
            delivery: DeliveryFacts {
                staging: StagingState::Ready,
                connections,
                remote_path: Some(RemotePathState::Valid("/incoming".into())),
                supported_strategies: vec!["stagedCopies".into()],
                ..DeliveryFacts::default()
            },
            rename_environment_complete: true,
        }
    }

    fn no_rename(_: &BatchRenameRecipe, _: CollisionChoice) -> Vec<RenamePlanItem> {
        Vec::new()
    }

    fn messages(report: &Report) -> Vec<(Severity, Option<usize>, &str)> {
        report
            .issues
            .iter()
            .map(|i| (i.severity, i.image_index, i.message.as_str()))
            .collect()
    }

    #[test]
    fn live_defaults_warn_about_size_and_reachability_only() {
        let report = evaluate(
            &request(profile(|_| {}), vec![ItemSnapshot::new("/tmp/a.jpg".into(), meta("A"))]),
            &no_rename,
        );
        assert_eq!(
            messages(&report),
            vec![
                (
                    Severity::Warning,
                    None,
                    "The required delivery size has not been estimated."
                ),
                (
                    Severity::Warning,
                    None,
                    "The deadline destination has not been reachability-checked."
                ),
            ]
        );
        assert_eq!(report.warning_ids(), vec!["batch:8:0", "batch:9:1"]);
        assert_eq!(
            report.issues[1].code,
            json!({"connectionReachabilityUnknown": {"identifier": CONNECTION}})
        );
        assert_eq!(report.issues[0].code, json!({"deliverySizeUnknown": {}}));
        assert_eq!(report.image_issue_ids, vec![Vec::<String>::new()]);
    }

    #[test]
    fn checks_follow_swiftui_order_severity_and_messages() {
        let prof = profile(|p| {
            p["voiceMemoDeliveryPolicy"] = json!("require");
            p["metadataTemplate"] = json!({"source": {"reference": {"_0": {"identifier": "T1"}}},
                                           "variablePolicy": "block"});
            p["requiredLists"] = json!([{"identifier": APPROVED_KEYWORDS_LIST}]);
            p["validationProfile"] =
                json!({"reference": {"_0": {"identifier": "missing-rules"}}});
            p["export"] = json!({"snapshot": {"_0": {
                "sdrFormat": "heic", "sdrQuality": 0.8, "sdrGamut": "sRGB",
                "hdrFormat": "jpegGainMap", "hdrQuality": 0.8, "hdrGamut": "displayP3",
                "tiffCompression": "lzw", "resolutionLimit": "pixels2048",
                "maximumOutputByteCount": 1000}}});
        });
        let mut first = ItemSnapshot::new("/tmp/a.jpg".into(), meta("Goal by {persons}"));
        first.sidecar = SidecarState::Pending;
        first.source.pixel_width = Some(6000);
        first.source.pixel_height = Some(4000);
        first.c2pa = C2paConsequence::DerivedOutputDropsManifest;
        let mut second = ItemSnapshot::new("/tmp/b.jpg".into(), meta("B"));
        second.source.available = false;
        second.voice_memo = VoiceMemoState::Missing("b.WAV".into());
        second.record["locationsShown"] = json!([{"identifiers": [], "city": "{gps:city}"}]);
        let mut req = request(prof, vec![first, second]);
        req.delivery.connections.clear();
        req.delivery.remote_path =
            Some(RemotePathState::UnresolvedVariables(vec!["date".into()]));
        let report = evaluate(&req, &no_rename);
        let got = messages(&report);
        let expected = vec![
            (Severity::Blocker, None, "The deadline validation profile is unavailable."),
            (Severity::Blocker, None, "The deadline metadata template is unavailable."),
            (Severity::Blocker, None, "A required deadline list is unavailable."),
            (Severity::Blocker, Some(0), "Headline contains an unresolved template variable."),
            (Severity::Blocker, Some(1), "Structured metadata contains an unresolved template variable."),
            (Severity::Blocker, Some(0), "Metadata changes are still pending sidecar persistence."),
            (Severity::Blocker, Some(1), "The source image is unavailable."),
            (Severity::Blocker, Some(0), "This profile requires a voice memo for every image."),
            (Severity::Blocker, Some(1), "The required saved voice memo is missing."),
            (Severity::Blocker, Some(0), "The configured SDR export format is unavailable."),
            (Severity::Blocker, Some(1), "The configured SDR export format is unavailable."),
            (Severity::Blocker, None, "The deadline destination connection is not configured."),
            (Severity::Blocker, None, "The remote delivery path contains unresolved variables."),
            (Severity::Warning, Some(0), "The derived output will not retain the source C2PA manifest."),
            (Severity::Warning, Some(0), "The encoded output size cannot be predicted reliably before rendering."),
            (Severity::Warning, Some(1), "The encoded output size cannot be predicted reliably before rendering."),
            (Severity::Warning, None, "The required delivery size has not been estimated."),
            (Severity::Information, Some(0), "Export will downscale the image to a maximum dimension of 2048 pixels."),
        ];
        assert_eq!(got, expected);
        let by_message = |m: &str| report.issues.iter().find(|i| i.message == m).unwrap();
        assert_eq!(
            by_message("Headline contains an unresolved template variable.").code,
            json!({"unresolvedVariable": {"field": "title"}})
        );
        let structured =
            by_message("Structured metadata contains an unresolved template variable.");
        assert_eq!(
            structured.code,
            json!({"unresolvedStructuredVariable": {"field":
                {"locationShown": {"locationIndex": 0, "field": "city"}}}})
        );
        assert_eq!(structured.detail.as_deref(), Some("locationsShown[0].city"));
        assert_eq!(
            by_message("The remote delivery path contains unresolved variables.").code,
            json!({"remotePathHasUnresolvedVariables": {"_0": ["date"]}})
        );
        assert_eq!(
            by_message("The configured SDR export format is unavailable.").code,
            json!({"unavailableSDRExportFormat": {"_0": "heic"}})
        );
        assert_eq!(
            by_message("The derived output will not retain the source C2PA manifest.").code,
            json!({"c2pa": {"_0": "derivedOutputDropsManifest"}})
        );
        assert_eq!(
            by_message("Export will downscale the image to a maximum dimension of 2048 pixels.")
                .detail
                .as_deref(),
            Some("Source: 6000 × 4000")
        );
        // Every ID is unique and accepted by receipts.
        let ids: HashSet<&str> = report.issues.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids.len(), report.issues.len());
        assert!(report.issues.iter().all(|i| i
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".:_-".contains(c))));
        assert_eq!(report.image_issue_ids.len(), 2);
        assert_eq!(report.next_issue().unwrap().message, expected[0].2);
    }

    #[test]
    fn validation_rules_run_with_their_own_severity() {
        let prof = profile(|p| {
            p["validationProfile"] = json!({"snapshot": {"_0": {"schemaVersion": 2,
                "id": "DDDDDDDD-0000-4000-8000-000000000004", "name": "Wire rules", "rules": [
                {"id": "need-title", "severity": "blocker", "requirement": {"type": "required", "field": "title"}},
                {"id": "need-city", "severity": "information", "requirement": {"type": "required", "field": "city"}}]}}});
        });
        let report = evaluate(
            &request(prof, vec![ItemSnapshot::new("/tmp/a.jpg".into(), meta(""))]),
            &no_rename,
        );
        let rules: Vec<(Severity, Value)> = report
            .issues
            .iter()
            .filter(|i| i.image_index == Some(0))
            .map(|i| (i.severity, i.code.clone()))
            .collect();
        assert_eq!(
            rules,
            vec![
                (
                    Severity::Blocker,
                    json!({"metadataValidation": {"ruleID": "need-title", "field": "title"}})
                ),
                (
                    Severity::Information,
                    json!({"metadataValidation": {"ruleID": "need-city", "field": "city"}})
                ),
            ]
        );
        assert_eq!(report.count(Severity::Information), 1);
        assert_eq!(report.image_issue_ids[0], vec!["image-0:0:0", "image-0:0:1"]);
    }

    #[test]
    fn voice_memo_policies_match_swiftui() {
        let cases = [
            ("exclude", VoiceMemoState::Available { memo: "/m.wav".into(), profile_identifier: "p".into() },
             Some((Severity::Information, "The associated voice memo will be excluded from delivery."))),
            ("exclude", VoiceMemoState::Invalid,
             Some((Severity::Information, "Voice-memo delivery is excluded; unavailable companion evidence will not block Send."))),
            ("exclude", VoiceMemoState::None, None),
            ("includeWhenAvailable", VoiceMemoState::Available { memo: "/m.wav".into(), profile_identifier: "p".into() },
             Some((Severity::Information, "The proven voice-memo WAV will be staged, verified, and sent with this image."))),
            ("includeWhenAvailable", VoiceMemoState::None, None),
            ("includeWhenAvailable", VoiceMemoState::Missing("a.WAV".into()),
             Some((Severity::Warning, "The saved voice memo is missing and will not be delivered."))),
            ("includeWhenAvailable", VoiceMemoState::Invalid,
             Some((Severity::Warning, "The voice-memo relationship could not be verified and will not be delivered."))),
            ("require", VoiceMemoState::Invalid,
             Some((Severity::Blocker, "The required voice-memo relationship could not be verified."))),
        ];
        for (policy, state, expected) in cases {
            let mut item = ItemSnapshot::new("/tmp/a.jpg".into(), meta("A"));
            item.voice_memo = state;
            let report = evaluate(
                &request(profile(|p| p["voiceMemoDeliveryPolicy"] = json!(policy)), vec![item]),
                &no_rename,
            );
            let memo: Vec<(Severity, &str)> = report
                .issues
                .iter()
                .filter(|i| i.image_index == Some(0))
                .map(|i| (i.severity, i.message.as_str()))
                .collect();
            assert_eq!(memo, expected.into_iter().collect::<Vec<_>>(), "{policy}");
        }
    }

    #[test]
    fn rename_and_staging_issues_use_swiftui_kinds() {
        let recipe_id = "C0FFEE00-0000-4000-8000-000000000000";
        let prof = profile(|p| {
            p["rename"] = json!({"recipe": {"reference": {"_0": {"identifier": recipe_id.to_ascii_lowercase()}}},
                                 "collisionPolicy": {"appendDeterministicSuffix": {"separator": " ", "startAt": 2, "maximumAttempts": 10000}}});
        });
        let items = vec![
            ItemSnapshot::new("/tmp/a.jpg".into(), meta("A")),
            ItemSnapshot::new("/tmp/b.jpg".into(), meta("B")),
        ];
        let mut req = request(prof.clone(), items);
        // Unknown recipe: one batch blocker, no plan.
        let report = evaluate(&req, &no_rename);
        assert_eq!(report.issues[0].message, "The deadline rename recipe is unavailable.");
        assert_eq!(
            report.issues[0].code,
            json!({"missingRenameRecipe": {"reference": recipe_id.to_ascii_lowercase()}})
        );
        assert!(report.rename.is_none());

        let recipe = BatchRenameRecipe::new("Wire", vec![]);
        req.resources.rename_recipes.insert(
            recipe_id.to_ascii_lowercase(),
            (recipe, CollisionChoice::Block),
        );
        req.rename_environment_complete = false;
        req.delivery.staging = StagingState::InsufficientSpace {
            required: 10,
            available: 5,
        };
        let seen = std::cell::Cell::new(None);
        let planner = |_: &BatchRenameRecipe, collision: CollisionChoice| {
            seen.set(Some(collision));
            vec![
                RenamePlanItem {
                    photo_index: 0,
                    original: "/tmp/a.jpg".into(),
                    target: "/tmp/Wire 2.jpg".into(),
                    linked: vec![],
                    changed: true,
                    status: RenameItemStatus::Rename,
                    requested: Some("Wire.jpg".into()),
                    issues: vec![RenameIssue {
                        blocking: false,
                        text: "Conflict resolved: Wire.jpg → Wire 2.jpg".into(),
                    }],
                },
                RenamePlanItem {
                    photo_index: 1,
                    original: "/tmp/b.jpg".into(),
                    target: "/tmp/b.jpg".into(),
                    linked: vec![],
                    changed: false,
                    status: RenameItemStatus::Blocked,
                    requested: None,
                    issues: vec![RenameIssue {
                        blocking: true,
                        text: "Missing city (blocked)".into(),
                    }],
                },
            ]
        };
        let report = evaluate(&req, &planner);
        assert_eq!(seen.get(), Some(CollisionChoice::DeterministicSuffix));
        assert_eq!(
            messages(&report),
            vec![
                (Severity::Blocker, Some(1), "The rename recipe is missing a required value."),
                (Severity::Blocker, None, "The rename preview has not been checked against the destination's existing files."),
                (Severity::Blocker, None, "The staging location does not have enough free space."),
                (Severity::Warning, Some(0), "A deterministic suffix will resolve a rename conflict."),
                (Severity::Warning, None, "The required delivery size has not been estimated."),
                (Severity::Warning, None, "The deadline destination has not been reachability-checked."),
            ]
        );
        assert_eq!(
            report.issues[0].code,
            json!({"rename": {"_0": "missingValue"}})
        );
        assert_eq!(
            report.rename,
            Some(vec![
                RenameEntry {
                    status: RenameItemStatus::Rename,
                    planned_filename: Some("Wire 2.jpg".into()),
                },
                RenameEntry {
                    status: RenameItemStatus::Blocked,
                    planned_filename: None,
                },
            ])
        );
    }

    fn write_source(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        image::RgbImage::from_pixel(8, 6, image::Rgb([10, 20, 30]))
            .save(&path)
            .unwrap();
        path
    }

    fn live_inputs(dir: &Path, prof: SwiftDeadlineProfile, paths: &[PathBuf]) -> LiveInputs {
        LiveInputs {
            profile: prof,
            items: paths
                .iter()
                .map(|p| LiveItem {
                    path: p.clone(),
                    metadata: PhotoMetadata {
                        headline: "Headline".into(),
                        keywords: vec!["a".into()],
                        gps_latitude: Some(59.9),
                        gps_longitude: Some(10.7),
                        ..PhotoMetadata::default()
                    },
                    technical: TechnicalMeta::default(),
                })
                .collect(),
            template_ids: vec![],
            current_export: export(),
            connection_ids: vec![CONNECTION.to_ascii_uppercase()],
            rename_presets: vec![],
            rename_plan: None,
            rename_directory: Some(dir.to_path_buf()),
            staging_root: Some(dir.join("DeliveryStaging")),
            approved_keywords_list_exists: false,
        }
    }

    #[test]
    fn freezes_profile_export_destination_and_rename_into_a_valid_plan() {
        let dir = TestDir::new("freeze");
        let a = write_source(dir.path(), "a.png");
        let b = write_source(dir.path(), "b.png");
        let prof = profile(|p| {
            p["export"] = json!({"reference": {"_0": {"identifier": crate::delivery_plan::LIVE_EXPORT_REFERENCE}}});
            p["rename"] = json!({"recipe": {"snapshot": {"_0": BatchRenameRecipe::new("Wire", vec![]).to_json()}},
                                 "collisionPolicy": {"block": {}}});
            p["destination"]["remotePathTemplate"] = json!("/wire/in");
        });
        let mut inputs = live_inputs(dir.path(), prof, &[a.clone(), b.clone()]);
        inputs.rename_plan = Some(vec![
            RenamePlanItem {
                photo_index: 0,
                original: a.clone(),
                target: dir.path().join("Wire-001.png"),
                linked: vec![],
                changed: true,
                status: RenameItemStatus::Rename,
                requested: Some("Wire-001.png".into()),
                issues: vec![],
            },
            RenamePlanItem {
                photo_index: 1,
                original: b.clone(),
                target: b.clone(),
                linked: vec![],
                changed: false,
                status: RenameItemStatus::Unchanged,
                requested: Some("b.png".into()),
                issues: vec![],
            },
        ]);
        let run = capture(&inputs);
        assert!(!run.report.is_blocked(), "{:?}", run.report.issues);
        assert_eq!(run.request.items[0].source.pixel_width, Some(8));
        let current: Vec<Value> = run.request.items.iter().map(|i| i.record.clone()).collect();
        let accepted: BTreeSet<String> = run.report.warning_ids().into_iter().collect();

        // Warnings must be accepted exactly.
        let err = freeze(&run, &current, &BTreeSet::new()).unwrap_err();
        assert!(err.to_string().starts_with("Every warning must be accepted"), "{err}");

        let plan = freeze(&run, &current, &accepted).unwrap();
        plan.validate_frozen().unwrap();
        assert_eq!(plan.destination.resolved_remote_path, "/wire/in");
        assert_eq!(plan.destination.connection_identifier, CONNECTION);
        assert_eq!(plan.render_and_write.export, export());
        assert_eq!(plan.items[0].output_filename, "Wire-001.jpg");
        assert_eq!(plan.items[1].output_filename, "b.jpg");
        assert!(plan.items[0].resolved_metadata.get("latitude").is_none(), "GPS removed");
        assert_eq!(plan.items[0].resolved_metadata["title"], json!("Headline"));
        assert_eq!(plan.accepted_warning_ids, accepted.iter().cloned().collect::<Vec<_>>());
        assert_eq!(plan.preflight.issues.len(), run.report.issues.len());

        // Edited metadata or bytes after preflight are refused.
        let mut edited = current.clone();
        edited[1]["title"] = json!("Changed");
        let err = freeze(&run, &edited, &accepted).unwrap_err();
        assert_eq!(err.to_string(), "Resolved metadata for item 1 changed after preflight.");
        std::fs::write(&a, b"different bytes").unwrap();
        let err = freeze(&run, &current, &accepted).unwrap_err();
        assert_eq!(err.to_string(), "The source bytes for item 0 changed after preflight.");
    }

    #[test]
    fn live_capture_reports_missing_resources_and_unsafe_paths() {
        let dir = TestDir::new("live");
        let a = write_source(dir.path(), "a.png");
        let prof = profile(|p| {
            p["export"] = json!({"reference": {"_0": {"identifier": "photo-agent.export.other"}}});
            p["destination"]["remotePathTemplate"] = json!("in/../x");
        });
        let mut inputs = live_inputs(dir.path(), prof, &[a]);
        inputs.connection_ids.clear();
        let run = capture(&inputs);
        let blockers: Vec<&str> = run
            .report
            .issues
            .iter()
            .filter(|i| i.severity == Severity::Blocker)
            .map(|i| i.message.as_str())
            .collect();
        assert_eq!(
            blockers,
            vec![
                "The deadline export configuration is unavailable.",
                "The deadline destination connection is not configured.",
                "The remote delivery path is invalid.",
            ]
        );
        let current: Vec<Value> = run.request.items.iter().map(|i| i.record.clone()).collect();
        let err = freeze(&run, &current, &BTreeSet::new()).unwrap_err();
        assert!(err.to_string().contains("3 blocker(s)"), "{err}");
    }
}
