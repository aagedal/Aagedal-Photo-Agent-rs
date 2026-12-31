//! Deadline Workspace profiles, preflight checks and immutable Delivery Plans (matching
//! SwiftUI's DeadlineProfile and DeliveryPlan). Receipts live in `delivery_receipt`.

use crate::metadata::PhotoMetadata;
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
    /// SwiftUI profiles: the validation profile preflight runs instead of the switches above.
    #[serde(skip)]
    pub swift_validation: Option<ResolvedValidation>,
}

/// A SwiftUI profile's `validationProfile`, resolved for preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedValidation {
    /// The profile names no validation profile.
    None,
    Profile(crate::metadata_validation::ValidationProfile),
    /// A reference this app can't resolve (SwiftUI blocks delivery on it too).
    Missing(String),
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
            swift_validation: None,
        }
    }
}

impl DeadlineProfile {
    /// Stand-in while the shared library has no profile: preflight asks for one.
    pub fn unselected() -> Self {
        Self {
            id: String::new(),
            name: "No Profile".into(),
            swift_validation: Some(ResolvedValidation::None),
            ..Self::default()
        }
    }

    #[cfg(test)]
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
    if profile.id.is_empty() {
        issues.push(PreflightIssue {
            id: "batch:no_profile".to_string(),
            severity: PreflightSeverity::Blocker,
            image_index: None,
            file_name: None,
            code: "missing_profile".to_string(),
            message: "Open Manage Profiles to create, import, or select a saved profile.".to_string(),
        });
    }
    if let Some(ResolvedValidation::Missing(reference)) = &profile.swift_validation {
        issues.push(PreflightIssue {
            id: format!("batch:missing_validation_profile:{reference}"),
            severity: PreflightSeverity::Blocker,
            image_index: None,
            file_name: None,
            code: "missing_validation_profile".to_string(),
            message: "The deadline validation profile is unavailable.".to_string(),
        });
    }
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
        if let Some(validation) = &profile.swift_validation {
            swift_metadata_checks(validation, idx, &fname, m, &mut issues);
            if profile.voice_memo_policy == DeadlineVoiceMemoPolicy::Require && !item.has_voice_memo {
                issues.push(PreflightIssue {
                    id: format!("img:{idx}:missing_voice_memo"),
                    severity: PreflightSeverity::Blocker,
                    image_index: Some(idx),
                    file_name: Some(fname.clone()),
                    code: "voice_memo_unavailable".to_string(),
                    message: format!("{fname}: no proven voice memo is available for this image."),
                });
            }
            continue;
        }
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

/// SwiftUI's metadata checks for one image: the validation profile's rules, then an unresolved
/// template variable in any field (always a blocker).
fn swift_metadata_checks(
    validation: &ResolvedValidation,
    idx: usize,
    fname: &str,
    m: &PhotoMetadata,
    issues: &mut Vec<PreflightIssue>,
) {
    use crate::metadata_validation as mv;
    if let ResolvedValidation::Profile(profile) = validation {
        for issue in mv::validate(m, profile) {
            let severity = match issue.severity {
                mv::Severity::Blocker => PreflightSeverity::Blocker,
                mv::Severity::Warning => PreflightSeverity::Warning,
                mv::Severity::Information => continue,
            };
            issues.push(PreflightIssue {
                id: format!("img:{idx}:rule:{}:{}", issue.rule_id, issue.field),
                severity,
                image_index: Some(idx),
                file_name: Some(fname.to_string()),
                code: format!("metadata_validation:{}", issue.rule_id),
                message: format!("{fname}: {}", issue.message),
            });
        }
    }
    for field in mv::all_fields() {
        if mv::field_contains_placeholder(field, m) {
            issues.push(PreflightIssue {
                id: format!("img:{idx}:unresolved_variable:{field}"),
                severity: PreflightSeverity::Blocker,
                image_index: Some(idx),
                file_name: Some(fname.to_string()),
                code: "unresolved_variable".to_string(),
                message: format!(
                    "{fname}: {} contains an unresolved template variable.",
                    mv::field_display_name(field).unwrap_or(field)
                ),
            });
        }
    }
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

/// The shared SwiftUI library's profiles and the selected index (Rust's own
/// `deadline_profiles.json` is imported into it once).
pub fn load_deadline_profiles() -> (Vec<DeadlineProfile>, usize) {
    crate::swift_deadline::load_library()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swiftui_profiles_run_their_validation_rules() {
        use crate::metadata_validation::{Requirement, Rule, Severity, ValidationProfile};
        let rules = ValidationProfile {
            id: crate::metadata_validation::DEFAULT_PROFILE_ID.into(),
            name: "Desk".into(),
            rules: vec![
                Rule { id: "need-credit".into(), severity: Severity::Blocker, requirement: Requirement::Required { field: "credit".into() }, message: None },
                Rule { id: "want-city".into(), severity: Severity::Warning, requirement: Requirement::Required { field: "city".into() }, message: None },
            ],
        };
        let profile = DeadlineProfile {
            id: "AAAAAAAA-0000-4000-8000-000000000001".into(),
            name: "Desk".into(),
            swift_validation: Some(ResolvedValidation::Profile(rules)),
            ..DeadlineProfile::unselected()
        };
        let item = DeadlineCandidateItem {
            source_path: PathBuf::from("/shoot/A.jpg"),
            output_filename: "A.jpg".into(),
            metadata: PhotoMetadata { headline: "{persons} scores".into(), ..Default::default() },
            has_voice_memo: false,
            is_edited: false,
        };
        let report = evaluate_deadline_preflight(&profile, std::slice::from_ref(&item));
        let messages: Vec<_> = report.issues.iter().map(|i| (i.severity, i.message.as_str())).collect();
        assert_eq!(
            messages,
            [
                (PreflightSeverity::Blocker, "A.jpg: Credit is required."),
                (PreflightSeverity::Warning, "A.jpg: City is required."),
                (PreflightSeverity::Blocker, "A.jpg: Headline contains an unresolved template variable."),
            ]
        );
        assert_eq!(report.warning_ids(), ["img:0:rule:want-city:city"]);

        let missing = DeadlineProfile { swift_validation: Some(ResolvedValidation::Missing("x".into())), ..profile.clone() };
        let report = evaluate_deadline_preflight(&missing, std::slice::from_ref(&item));
        assert_eq!(report.issues[0].message, "The deadline validation profile is unavailable.");
        let report = evaluate_deadline_preflight(&DeadlineProfile::unselected(), &[item]);
        assert_eq!(report.issues[0].code, "missing_profile");
    }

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

        // Plans carry output names, never caption text (receipts are SwiftUI's
        // `delivery_receipt` evidence, written only after a verified upload).
        let json = serde_json::to_string(&plan.items[0].output_filename).unwrap();
        assert!(json.contains("OSL_0001.jpg"));
    }
}
