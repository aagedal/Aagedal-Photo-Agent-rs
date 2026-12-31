//! The Deliver pane's view of SwiftUI's deadline profiles (policies plus the resolved
//! validation) and Rust's legacy profile file, imported once into the shared library. Preflight
//! and plans live in `deadline_preflight` and `delivery_plan`; receipts in `delivery_receipt`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DeadlineGpsPolicy {
    #[default]
    Retain,
    Strip,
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
            Self::StagedCopies => crate::tr!("Staged Copies"),
            Self::XmpSidecars => crate::tr!("XMP Sidecars"),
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

/// The shared SwiftUI library's profiles and the selected index (Rust's own
/// `deadline_profiles.json` is imported into it once).
pub fn load_deadline_profiles() -> (Vec<DeadlineProfile>, usize) {
    crate::swift_deadline::load_library()
}
