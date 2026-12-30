//! Deadline Workspace profiles, preflight checks, immutable Delivery Plans, and
//! privacy-preserving Delivery Receipts (matching SwiftUI DeadlineProfile, DeliveryPlan,
//! and DeliveryReceipt).

use crate::metadata::PhotoMetadata;
use crate::templates::app_config_dir;
use anyhow::{Result, anyhow};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DeadlineGpsPolicy {
    #[default]
    Retain,
    Strip,
}

impl DeadlineGpsPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Retain => "Retain GPS",
            Self::Strip => "Strip GPS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DeadlineMetadataWriteStrategy {
    #[default]
    StagedCopies,
    XmpSidecars,
}

impl DeadlineMetadataWriteStrategy {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::StagedCopies => "Staged Copies",
            Self::XmpSidecars => "XMP Sidecars",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DeadlineVoiceMemoPolicy {
    #[default]
    Exclude,
    IncludeIfPresent,
    Require,
}

impl DeadlineVoiceMemoPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Exclude => "Exclude Memos",
            Self::IncludeIfPresent => "Include If Present",
            Self::Require => "Require Memo",
        }
    }
}

/// Portable, secret-free newsroom Deadline Profile (schema v2).
/// Never stores credentials, passwords, or host secrets — only stable destination identifiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeadlineProfile {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub require_headline: bool,
    pub require_description: bool,
    pub require_creator: bool,
    pub require_copyright: bool,
    pub require_credit: bool,
    pub require_city: bool,
    pub require_country: bool,
    pub min_keywords: usize,
    pub block_unresolved_variables: bool,
    pub gps_policy: DeadlineGpsPolicy,
    pub metadata_write_strategy: DeadlineMetadataWriteStrategy,
    pub voice_memo_policy: DeadlineVoiceMemoPolicy,
    pub destination_id: Option<String>,
    pub export_preset_name: Option<String>,
}

impl Default for DeadlineProfile {
    fn default() -> Self {
        Self {
            schema_version: 2,
            id: "wire-desk-strict".to_string(),
            name: "Wire Desk (Strict)".to_string(),
            require_headline: true,
            require_description: true,
            require_creator: true,
            require_copyright: true,
            require_credit: true,
            require_city: true,
            require_country: true,
            min_keywords: 1,
            block_unresolved_variables: true,
            gps_policy: DeadlineGpsPolicy::Strip,
            metadata_write_strategy: DeadlineMetadataWriteStrategy::StagedCopies,
            voice_memo_policy: DeadlineVoiceMemoPolicy::Exclude,
            destination_id: None,
            export_preset_name: None,
        }
    }
}

impl DeadlineProfile {
    pub fn default_presets() -> Vec<Self> {
        vec![
            Self::default(),
            Self {
                id: "editorial-feature".to_string(),
                name: "Editorial Feature".to_string(),
                require_headline: true,
                require_description: true,
                require_creator: true,
                require_copyright: false,
                require_credit: false,
                require_city: false,
                require_country: false,
                min_keywords: 0,
                block_unresolved_variables: true,
                gps_policy: DeadlineGpsPolicy::Retain,
                metadata_write_strategy: DeadlineMetadataWriteStrategy::StagedCopies,
                voice_memo_policy: DeadlineVoiceMemoPolicy::IncludeIfPresent,
                ..Self::default()
            },
            Self {
                id: "fast-sports-pitch".to_string(),
                name: "Fast Sports Pitch".to_string(),
                require_headline: true,
                require_description: true,
                require_creator: false,
                require_copyright: false,
                require_credit: false,
                require_city: false,
                require_country: false,
                min_keywords: 0,
                block_unresolved_variables: true,
                gps_policy: DeadlineGpsPolicy::Strip,
                metadata_write_strategy: DeadlineMetadataWriteStrategy::StagedCopies,
                voice_memo_policy: DeadlineVoiceMemoPolicy::Exclude,
                ..Self::default()
            },
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreflightSeverity {
    Blocker,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightIssue {
    pub id: String,
    pub severity: PreflightSeverity,
    pub image_index: Option<usize>,
    pub file_name: Option<String>,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeadlinePreflightReport {
    pub issues: Vec<PreflightIssue>,
}

impl DeadlinePreflightReport {
    pub fn blocker_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == PreflightSeverity::Blocker)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == PreflightSeverity::Warning)
            .count()
    }

    pub fn warning_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .issues
            .iter()
            .filter(|i| i.severity == PreflightSeverity::Warning)
            .map(|i| i.id.clone())
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }
}

/// Input item for preflight evaluation & delivery plan freezing.
#[derive(Debug, Clone)]
pub struct DeadlineCandidateItem {
    pub source_path: PathBuf,
    pub output_filename: String,
    pub metadata: PhotoMetadata,
    pub has_voice_memo: bool,
    pub is_edited: bool,
}

fn contains_unresolved_variable(s: &str) -> bool {
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after_open = &rest[open + 1..];
        let Some(close_rel) = after_open.find('}') else {
            break;
        };
        let inner = after_open[..close_rel].trim();
        let valid_var = !inner.is_empty()
            && inner
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && inner
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-' | '.' | '/' | '|'));
        if valid_var {
            return true;
        }
        rest = &after_open[close_rel + 1..];
    }
    false
}

/// Evaluate all newsroom preflight checks for a batch of candidate delivery items.
pub fn evaluate_deadline_preflight(
    profile: &DeadlineProfile,
    items: &[DeadlineCandidateItem],
) -> DeadlinePreflightReport {
    let mut issues = Vec::new();
    if items.is_empty() {
        issues.push(PreflightIssue {
            id: "batch:empty".to_string(),
            severity: PreflightSeverity::Blocker,
            image_index: None,
            file_name: None,
            code: "empty_batch".to_string(),
            message: "No photos queued for delivery.".to_string(),
        });
        return DeadlinePreflightReport { issues };
    }

    let mut seen_names: HashSet<String> = HashSet::new();
    for (idx, item) in items.iter().enumerate() {
        let fname = item.output_filename.clone();
        let norm_name = fname.to_ascii_lowercase();
        if !seen_names.insert(norm_name) {
            issues.push(PreflightIssue {
                id: format!("img:{idx}:duplicate_output_filename"),
                severity: PreflightSeverity::Blocker,
                image_index: Some(idx),
                file_name: Some(fname.clone()),
                code: "duplicate_output_filename".to_string(),
                message: format!("{fname}: duplicate output filename in delivery batch"),
            });
        }

        let m = &item.metadata;
        let mut req_check = |required: bool, empty: bool, code: &str, label: &str| {
            if required && empty {
                issues.push(PreflightIssue {
                    id: format!("img:{idx}:missing_{code}"),
                    severity: PreflightSeverity::Blocker,
                    image_index: Some(idx),
                    file_name: Some(fname.clone()),
                    code: format!("missing_{code}"),
                    message: format!("{fname}: missing required {label}"),
                });
            }
        };
        req_check(profile.require_headline, m.headline.trim().is_empty(), "headline", "Headline");
        req_check(profile.require_description, m.description.trim().is_empty(), "description", "Caption/Description");
        req_check(profile.require_creator, m.creators.is_empty(), "creator", "Creator");
        req_check(profile.require_copyright, m.copyright.trim().is_empty(), "copyright", "Copyright");
        req_check(profile.require_credit, m.credit.trim().is_empty(), "credit", "Credit");
        req_check(profile.require_city, m.location_created.city.trim().is_empty(), "city", "City");
        req_check(profile.require_country, m.location_created.country.trim().is_empty(), "country", "Country");

        if profile.min_keywords > 0 && m.keywords.len() < profile.min_keywords {
            issues.push(PreflightIssue {
                id: format!("img:{idx}:insufficient_keywords"),
                severity: PreflightSeverity::Warning,
                image_index: Some(idx),
                file_name: Some(fname.clone()),
                code: "insufficient_keywords".to_string(),
                message: format!(
                    "{fname}: has {} keyword(s), profile recommends at least {}",
                    m.keywords.len(),
                    profile.min_keywords
                ),
            });
        }

        if profile.block_unresolved_variables
            && (contains_unresolved_variable(&m.headline)
                || contains_unresolved_variable(&m.description)
                || contains_unresolved_variable(&m.credit))
        {
            issues.push(PreflightIssue {
                id: format!("img:{idx}:unresolved_variable"),
                severity: PreflightSeverity::Blocker,
                image_index: Some(idx),
                file_name: Some(fname.clone()),
                code: "unresolved_variable".to_string(),
                message: format!("{fname}: contains unexpanded {{variable}} placeholder"),
            });
        }

        if profile.voice_memo_policy == DeadlineVoiceMemoPolicy::Require && !item.has_voice_memo {
            issues.push(PreflightIssue {
                id: format!("img:{idx}:missing_voice_memo"),
                severity: PreflightSeverity::Blocker,
                image_index: Some(idx),
                file_name: Some(fname.clone()),
                code: "missing_voice_memo".to_string(),
                message: format!("{fname}: profile requires an associated WAV voice memo"),
            });
        }

        if profile.gps_policy == DeadlineGpsPolicy::Strip
            && (m.gps_latitude.is_some() || m.gps_longitude.is_some())
        {
            issues.push(PreflightIssue {
                id: format!("img:{idx}:gps_will_be_stripped"),
                severity: PreflightSeverity::Warning,
                image_index: Some(idx),
                file_name: Some(fname.clone()),
                code: "gps_will_be_stripped".to_string(),
                message: format!("{fname}: embedded GPS will be stripped on staged export"),
            });
        }
    }

    DeadlinePreflightReport { issues }
}

/// Frozen per-item stage specification inside an immutable `DeliveryPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryPlanStageItem {
    pub item_index: usize,
    pub source_file_name: String,
    pub output_filename: String,
    pub is_edited: bool,
    pub include_voice_memo: bool,
}

/// Immutable delivery contract frozen after preflight passes (schema v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryPlan {
    pub schema_version: u32,
    pub fingerprint: String,
    pub created_at_utc: String,
    pub profile: DeadlineProfile,
    pub destination_id: String,
    pub resolved_remote_path: String,
    pub accepted_warning_ids: Vec<String>,
    pub items: Vec<DeliveryPlanStageItem>,
}

fn fnv1a_64_hex(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Freeze an immutable `DeliveryPlan` if and only if there are 0 blockers and every warning is accepted.
pub fn freeze_delivery_plan(
    profile: &DeadlineProfile,
    preflight: &DeadlinePreflightReport,
    destination_id: impl Into<String>,
    resolved_remote_path: impl Into<String>,
    accepted_warning_ids: &BTreeSet<String>,
    items: &[DeadlineCandidateItem],
) -> Result<DeliveryPlan> {
    if preflight.blocker_count() > 0 {
        return Err(anyhow!(
            "Cannot freeze delivery plan: {} preflight blocker(s) remain",
            preflight.blocker_count()
        ));
    }
    let unaccepted: Vec<String> = preflight
        .warning_ids()
        .into_iter()
        .filter(|id| !accepted_warning_ids.contains(id))
        .collect();
    if !unaccepted.is_empty() {
        return Err(anyhow!(
            "Cannot freeze delivery plan: {} warning(s) must be accepted first",
            unaccepted.len()
        ));
    }

    let destination_id = destination_id.into();
    let resolved_remote_path = resolved_remote_path.into();
    let mut accepted_sorted: Vec<String> = accepted_warning_ids.iter().cloned().collect();
    accepted_sorted.sort();
    accepted_sorted.dedup();

    let stage_items: Vec<DeliveryPlanStageItem> = items
        .iter()
        .enumerate()
        .map(|(i, item)| DeliveryPlanStageItem {
            item_index: i,
            source_file_name: item
                .source_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("photo")
                .to_string(),
            output_filename: item.output_filename.clone(),
            is_edited: item.is_edited,
            include_voice_memo: match profile.voice_memo_policy {
                DeadlineVoiceMemoPolicy::Exclude => false,
                DeadlineVoiceMemoPolicy::IncludeIfPresent => item.has_voice_memo,
                DeadlineVoiceMemoPolicy::Require => true,
            },
        })
        .collect();

    let mut sig_input = format!(
        "v2|{}|{}|{}|",
        profile.id, destination_id, resolved_remote_path
    );
    for it in &stage_items {
        sig_input.push_str(&format!(
            "{}:{}:{}:{};",
            it.item_index, it.output_filename, it.is_edited, it.include_voice_memo
        ));
    }
    let fingerprint = fnv1a_64_hex(sig_input.as_bytes());

    Ok(DeliveryPlan {
        schema_version: 2,
        fingerprint,
        created_at_utc: Utc::now().to_rfc3339(),
        profile: profile.clone(),
        destination_id,
        resolved_remote_path,
        accepted_warning_ids: accepted_sorted,
        items: stage_items,
    })
}

/// Privacy-preserving per-item delivery receipt entry (never stores captions, names, or credentials).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryReceiptItem {
    pub item_index: usize,
    pub delivered_filename: String,
    pub sha256_hex: Option<String>,
    pub delivered_voice_memo_filename: Option<String>,
    pub accepted_warning_ids: Vec<String>,
    pub verified_remote: bool,
}

/// Privacy-preserving evidence for a completed delivery batch (schema v3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryReceipt {
    pub schema_version: u32,
    pub id: String,
    pub plan_fingerprint: String,
    pub profile_id: String,
    pub profile_name: String,
    pub app_version: String,
    pub started_at_utc: String,
    pub completed_at_utc: String,
    pub destination_id: String,
    pub destination_path: String,
    pub accepted_warning_ids: Vec<String>,
    pub voice_memo_policy: DeadlineVoiceMemoPolicy,
    pub items: Vec<DeliveryReceiptItem>,
}

impl DeliveryReceipt {
    pub fn from_plan(
        plan: &DeliveryPlan,
        started_at_utc: String,
        completed_at_utc: String,
        verified_remote: bool,
    ) -> Self {
        let now_ms = Utc::now().timestamp_millis();
        let items: Vec<DeliveryReceiptItem> = plan
            .items
            .iter()
            .map(|it| {
                let prefix = format!("img:{}:", it.item_index);
                let item_warns: Vec<String> = plan
                    .accepted_warning_ids
                    .iter()
                    .filter(|id| id.starts_with(&prefix))
                    .cloned()
                    .collect();
                let memo_name = it.include_voice_memo.then(|| {
                    let stem = it
                        .output_filename
                        .rsplit_once('.')
                        .map(|(s, _)| s)
                        .unwrap_or(&it.output_filename);
                    format!("{stem}.WAV")
                });
                DeliveryReceiptItem {
                    item_index: it.item_index,
                    delivered_filename: it.output_filename.clone(),
                    sha256_hex: None,
                    delivered_voice_memo_filename: memo_name,
                    accepted_warning_ids: item_warns,
                    verified_remote,
                }
            })
            .collect();
        Self {
            schema_version: 3,
            id: format!("rcpt-{now_ms}-{}", plan.fingerprint),
            plan_fingerprint: plan.fingerprint.clone(),
            profile_id: plan.profile.id.clone(),
            profile_name: plan.profile.name.clone(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            started_at_utc,
            completed_at_utc,
            destination_id: plan.destination_id.clone(),
            destination_path: plan.resolved_remote_path.clone(),
            accepted_warning_ids: plan.accepted_warning_ids.clone(),
            voice_memo_policy: plan.profile.voice_memo_policy,
            items,
        }
    }

    pub fn validate_for_persistence(&self) -> Result<()> {
        if self.schema_version != 3 {
            return Err(anyhow!("Unsupported receipt schema {}", self.schema_version));
        }
        if self.started_at_utc > self.completed_at_utc {
            return Err(anyhow!("Receipt started_at_utc must be <= completed_at_utc"));
        }
        if self.items.is_empty() {
            return Err(anyhow!("Receipt must contain at least one delivered item"));
        }
        let batch_warns: HashSet<&str> = self
            .accepted_warning_ids
            .iter()
            .map(String::as_str)
            .collect();
        let mut names = HashSet::new();
        for item in &self.items {
            if !names.insert(item.delivered_filename.to_ascii_lowercase()) {
                return Err(anyhow!(
                    "Duplicate delivered filename in receipt: {}",
                    item.delivered_filename
                ));
            }
            for w in &item.accepted_warning_ids {
                if !batch_warns.contains(w.as_str()) {
                    return Err(anyhow!(
                        "Item accepted warning '{w}' missing from batch accepted warnings"
                    ));
                }
            }
            match (self.voice_memo_policy, &item.delivered_voice_memo_filename) {
                (DeadlineVoiceMemoPolicy::Exclude, Some(_)) => {
                    return Err(anyhow!("Voice memo present despite Exclude policy"));
                }
                (DeadlineVoiceMemoPolicy::Require, None) => {
                    return Err(anyhow!("Voice memo missing despite Require policy"));
                }
                (_, Some(m)) => {
                    if !names.insert(m.to_ascii_lowercase()) {
                        return Err(anyhow!("Duplicate voice memo filename: {m}"));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

pub fn deadline_profiles_path() -> PathBuf {
    app_config_dir().join("deadline_profiles.json")
}

/// SwiftUI's Deadline profiles while it has any (read-only, see `swift_deadline`), else
/// Rust's own list.
pub fn load_deadline_profiles() -> Vec<DeadlineProfile> {
    if let Some(profiles) = crate::swift_deadline::load_profiles() {
        return profiles;
    }
    let path = deadline_profiles_path();
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<DeadlineProfile>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    DeadlineProfile::default_presets()
}

#[allow(dead_code)]
pub fn save_deadline_profiles(profiles: &[DeadlineProfile]) {
    let path = deadline_profiles_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(profiles) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub fn delivery_receipts_path() -> PathBuf {
    app_config_dir().join("delivery_receipts.json")
}

pub fn load_delivery_receipts() -> Vec<DeliveryReceipt> {
    let path = delivery_receipts_path();
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn append_delivery_receipt(receipt: DeliveryReceipt) -> Result<Vec<DeliveryReceipt>> {
    receipt.validate_for_persistence()?;
    let mut receipts = load_delivery_receipts();
    receipts.insert(0, receipt);
    if receipts.len() > 200 {
        receipts.truncate(200);
    }
    let path = delivery_receipts_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&receipts)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(receipts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_preflight_blocks_missing_fields_and_unresolved_vars() {
        let profile = DeadlineProfile::default();
        let bad_item = DeadlineCandidateItem {
            source_path: PathBuf::from("/shoot/IMG_001.NEF"),
            output_filename: "IMG_001.jpg".into(),
            metadata: PhotoMetadata {
                headline: "Match vs {opponent}".into(),
                description: String::new(),
                ..Default::default()
            },
            has_voice_memo: false,
            is_edited: true,
        };
        let report = evaluate_deadline_preflight(&profile, &[bad_item]);
        assert!(report.blocker_count() >= 5);
        assert!(report.issues.iter().any(|i| i.code == "unresolved_variable"));
        assert!(report.issues.iter().any(|i| i.code == "missing_description"));
    }

    #[test]
    fn delivery_plan_freezes_and_validates_privacy_preserving_receipt() {
        let mut profile = DeadlineProfile::default();
        profile.gps_policy = DeadlineGpsPolicy::Strip;
        profile.min_keywords = 1;
        let mut meta = PhotoMetadata {
            headline: "Goal celebration in Oslo".into(),
            description: "Striker celebrates opening goal.".into(),
            creators: vec!["Truls Aagedal".into()],
            copyright: "© 2026 Aagedal".into(),
            credit: "NTB".into(),
            keywords: vec!["football".into()],
            gps_latitude: Some(59.91),
            gps_longitude: Some(10.75),
            ..Default::default()
        };
        meta.location_created.city = "Oslo".into();
        meta.location_created.country = "Norway".into();

        let item = DeadlineCandidateItem {
            source_path: PathBuf::from("/shoot/DSC0001.ARW"),
            output_filename: "OSL_0001.jpg".into(),
            metadata: meta,
            has_voice_memo: false,
            is_edited: true,
        };
        let preflight = evaluate_deadline_preflight(&profile, &[item.clone()]);
        assert_eq!(preflight.blocker_count(), 0);
        assert_eq!(preflight.warning_count(), 1); // gps_will_be_stripped

        // Must fail without accepting warnings
        assert!(
            freeze_delivery_plan(
                &profile,
                &preflight,
                "dest-wire",
                "/incoming/sports",
                &BTreeSet::new(),
                &[item.clone()],
            )
            .is_err()
        );

        let accepted: BTreeSet<String> = preflight.warning_ids().into_iter().collect();
        let plan = freeze_delivery_plan(
            &profile,
            &preflight,
            "dest-wire",
            "/incoming/sports",
            &accepted,
            &[item],
        )
        .unwrap();
        assert_eq!(plan.items.len(), 1);
        assert!(!plan.fingerprint.is_empty());

        let receipt = DeliveryReceipt::from_plan(
            &plan,
            "2026-12-26T10:00:00Z".into(),
            "2026-12-26T10:00:05Z".into(),
            true,
        );
        receipt.validate_for_persistence().unwrap();
        // Verify privacy: receipt JSON must NOT contain caption text
        let json = serde_json::to_string(&receipt).unwrap();
        assert!(!json.contains("Goal celebration"));
        assert!(json.contains("OSL_0001.jpg"));
    }
}
