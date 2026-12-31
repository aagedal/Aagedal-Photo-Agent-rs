//! SwiftUI's deadline profiles (see `deadline_profile_store`) as the Deliver pane's
//! [`DeadlineProfile`]s: policies plus the resolved validation profile the preflight runs.
//!
//! Validation snapshots run as stored. References resolve against the two profiles SwiftUI
//! offers (Photo Agent Default from the shared requirement preferences, and IPTC-IIM
//! Compatibility); anything else is a missing reference, which blocks delivery as in SwiftUI.

use crate::deadline::{
    DeadlineGpsPolicy, DeadlineMetadataWriteStrategy, DeadlineProfile, DeadlineVoiceMemoPolicy,
    ResolvedValidation,
};
use crate::deadline_profile_store::{
    DeadlineProfileStore, GpsPolicy, SwiftDeadlineProfile, ValidationSource,
    VoiceMemoDeliveryPolicy, WriteStrategy,
};

/// The shared library's profiles in SwiftUI's order, and the selected one's index.
pub fn load_library() -> (Vec<DeadlineProfile>, usize) {
    match DeadlineProfileStore::shared().snapshot() {
        Ok(library) => {
            let profiles: Vec<DeadlineProfile> = library.profiles.iter().map(to_rust).collect();
            let selected = library
                .selected_profile_id
                .and_then(|id| profiles.iter().position(|p| p.id == id))
                .unwrap_or(0);
            (profiles, selected)
        }
        Err(err) => {
            eprintln!("[deadline] {err:#}");
            (Vec::new(), 0)
        }
    }
}

/// One SwiftUI profile as the preflight's profile.
pub fn to_rust(profile: &SwiftDeadlineProfile) -> DeadlineProfile {
    let validation = match profile.validation_source() {
        Ok(None) => ResolvedValidation::None,
        Ok(Some(ValidationSource::Snapshot(rules))) => ResolvedValidation::Profile(rules),
        Ok(Some(ValidationSource::Reference { identifier, .. })) => {
            match crate::metadata_validation::resolve_reference(&identifier) {
                Some(rules) => ResolvedValidation::Profile(rules),
                None => ResolvedValidation::Missing(identifier),
            }
        }
        Err(err) => ResolvedValidation::Missing(err.to_string()),
    };
    DeadlineProfile {
        schema_version: 2,
        id: profile.id().to_string(),
        name: profile.name().to_string(),
        require_headline: false,
        require_description: false,
        require_creator: false,
        require_copyright: false,
        require_credit: false,
        require_city: false,
        require_country: false,
        min_keywords: 0,
        block_unresolved_variables: true,
        gps_policy: match profile.gps_policy() {
            Ok(GpsPolicy::Remove) => DeadlineGpsPolicy::Strip,
            _ => DeadlineGpsPolicy::Retain,
        },
        // Rust never writes into originals; staged copies are its nearest equivalent.
        metadata_write_strategy: match profile.write_strategy() {
            Ok(WriteStrategy::XmpSidecars) => DeadlineMetadataWriteStrategy::XmpSidecars,
            _ => DeadlineMetadataWriteStrategy::StagedCopies,
        },
        voice_memo_policy: match profile.voice_memo_policy() {
            VoiceMemoDeliveryPolicy::Exclude => DeadlineVoiceMemoPolicy::Exclude,
            VoiceMemoDeliveryPolicy::IncludeWhenAvailable => {
                DeadlineVoiceMemoPolicy::IncludeIfPresent
            }
            VoiceMemoDeliveryPolicy::Require => DeadlineVoiceMemoPolicy::Require,
        },
        destination_id: profile.destination().map(|(id, _)| id),
        export_preset_name: None,
        swift_validation: Some(validation),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn swift_profiles_resolve_their_validation() {
        let base = |validation: serde_json::Value| {
            let mut value = json!({
                "schemaVersion": 2, "id": "BBBBBBBB-0000-4000-8000-000000000002", "name": "Wire",
                "gpsPolicy": "remove", "metadataWriteStrategy": "stagedCopies",
                "voiceMemoDeliveryPolicy": "require",
                "destination": {"connectionIdentifier": "c0ffee00-0000-4000-8000-000000000003",
                                "remotePathTemplate": "/in"}
            });
            if !validation.is_null() {
                value["validationProfile"] = validation;
            }
            SwiftDeadlineProfile::from_json(&value).unwrap()
        };
        let snapshot = to_rust(&base(json!({"snapshot": {"_0": {"schemaVersion": 2,
            "id": "DDDDDDDD-0000-4000-8000-000000000004", "name": "Wire rules", "rules": [
            {"id": "h", "severity": "blocker", "requirement": {"type": "required", "field": "title"}}]}}})));
        assert_eq!(snapshot.gps_policy, DeadlineGpsPolicy::Strip);
        assert_eq!(snapshot.voice_memo_policy, DeadlineVoiceMemoPolicy::Require);
        assert_eq!(
            snapshot.destination_id.as_deref(),
            Some("c0ffee00-0000-4000-8000-000000000003")
        );
        assert!(
            matches!(snapshot.swift_validation, Some(ResolvedValidation::Profile(ref p)) if p.rules.len() == 1)
        );

        let iim = to_rust(&base(
            json!({"reference": {"_0": {"identifier": "b6cbf166-6a36-4a9d-b4bb-e1cc0a6783e5"}}}),
        ));
        assert!(
            matches!(iim.swift_validation, Some(ResolvedValidation::Profile(ref p)) if p.name == "IPTC-IIM Compatibility")
        );
        let missing = to_rust(&base(
            json!({"reference": {"_0": {"identifier": "newsroom-rules"}}}),
        ));
        assert_eq!(
            missing.swift_validation,
            Some(ResolvedValidation::Missing("newsroom-rules".into()))
        );
        let none = to_rust(&base(serde_json::Value::Null));
        assert_eq!(none.swift_validation, Some(ResolvedValidation::None));
    }
}
