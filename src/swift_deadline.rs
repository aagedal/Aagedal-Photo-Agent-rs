//! SwiftUI's Deadline profiles (`DeadlineProfiles/profiles.json`), read into Rust's simpler
//! [`DeadlineProfile`].
//!
//! SwiftUI stores `{schemaVersion 2, profiles: [DeadlineProfile], selectedProfileID}` through
//! `AtomicJSONDocumentStore` (primary plus `.backup`). Its profile carries a validation profile,
//! caption field layout, template, rename, export and destination settings; Rust's has
//! required-field switches and delivery policies. Rust has no profile editor, so this is
//! read-only: SwiftUI's profiles replace Rust's own list while they exist, the selected one
//! first so it is the active profile. Rules Rust can't express, and validation profiles stored
//! by reference rather than as a snapshot, are not applied.

use crate::atomic_json_store::{AtomicJsonStore, AtomicLoad};
use crate::deadline::{
    DeadlineGpsPolicy, DeadlineMetadataWriteStrategy, DeadlineProfile, DeadlineVoiceMemoPolicy,
};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// `DeadlineProfileStore`'s document schema.
const SCHEMA_VERSION: i64 = 2;

/// `<Application Support>/Aagedal Photo Agent/DeadlineProfiles/profiles.json`.
pub fn profiles_path() -> PathBuf {
    crate::app_paths::swift_app_support_dir()
        .join("DeadlineProfiles")
        .join("profiles.json")
}

/// SwiftUI's profiles as Rust profiles, the selected one first. `None` when SwiftUI has none
/// (or the file can't be read).
pub fn load_profiles() -> Option<Vec<DeadlineProfile>> {
    load_profiles_from(&profiles_path())
}

fn load_profiles_from(path: &Path) -> Option<Vec<DeadlineProfile>> {
    let document = match AtomicJsonStore::new(path, SCHEMA_VERSION).load().ok()? {
        AtomicLoad::Missing => return None,
        AtomicLoad::Document { value, .. } | AtomicLoad::NewerSchema { value, .. } => value,
    };
    let selected = document
        .get("selectedProfileID")
        .and_then(Value::as_str)
        .and_then(crate::swift_codable::normalize_uuid);
    let mut profiles: Vec<DeadlineProfile> = document
        .get("profiles")?
        .as_array()?
        .iter()
        .filter_map(Value::as_object)
        .map(profile_from_swift)
        .collect();
    if let Some(selected) = selected
        && let Some(i) = profiles.iter().position(|p| p.id == selected)
    {
        let profile = profiles.remove(i);
        profiles.insert(0, profile);
    }
    (!profiles.is_empty()).then_some(profiles)
}

/// The blocking rules of a snapshot validation profile.
fn blocker_rules(profile: &Map<String, Value>) -> Vec<&Map<String, Value>> {
    profile
        .get("validationProfile")
        .and_then(|v| v.get("snapshot"))
        .and_then(|v| v.get("_0"))
        .and_then(|v| v.get("rules"))
        .and_then(Value::as_array)
        .map(|rules| {
            rules
                .iter()
                .filter_map(Value::as_object)
                .filter(|r| r.get("severity").and_then(Value::as_str) == Some("blocker"))
                .filter_map(|r| r.get("requirement").and_then(Value::as_object))
                .collect()
        })
        .unwrap_or_default()
}

fn profile_from_swift(p: &Map<String, Value>) -> DeadlineProfile {
    let text = |key: &str| p.get(key).and_then(Value::as_str);
    let mut profile = DeadlineProfile {
        schema_version: 2,
        id: text("id")
            .and_then(crate::swift_codable::normalize_uuid)
            .unwrap_or_else(crate::swift_codable::new_uuid),
        name: text("name").unwrap_or("Untitled Deadline").to_string(),
        require_headline: false,
        require_description: false,
        require_creator: false,
        require_copyright: false,
        require_credit: false,
        require_city: false,
        require_country: false,
        min_keywords: 0,
        block_unresolved_variables: false,
        // SwiftUI's decoder defaults: retain GPS, XMP sidecars, exclude voice memos.
        gps_policy: match text("gpsPolicy") {
            Some("remove") => DeadlineGpsPolicy::Strip,
            _ => DeadlineGpsPolicy::Retain,
        },
        // Rust never writes into originals; staged copies are its nearest equivalent.
        metadata_write_strategy: match text("metadataWriteStrategy") {
            Some("stagedCopies") | Some("originals") => DeadlineMetadataWriteStrategy::StagedCopies,
            _ => DeadlineMetadataWriteStrategy::XmpSidecars,
        },
        voice_memo_policy: match text("voiceMemoDeliveryPolicy") {
            Some("includeWhenAvailable") => DeadlineVoiceMemoPolicy::IncludeIfPresent,
            Some("require") => DeadlineVoiceMemoPolicy::Require,
            _ => DeadlineVoiceMemoPolicy::Exclude,
        },
        destination_id: p
            .get("destination")
            .and_then(|d| d.get("connectionIdentifier"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        export_preset_name: None,
    };
    for rule in blocker_rules(p) {
        let field = rule.get("field").and_then(Value::as_str).unwrap_or("");
        let count = rule.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
        match rule.get("type").and_then(Value::as_str) {
            Some("required") => match field {
                "title" => profile.require_headline = true,
                "description" => profile.require_description = true,
                "creator" => profile.require_creator = true,
                "copyright" => profile.require_copyright = true,
                "credit" => profile.require_credit = true,
                "city" => profile.require_city = true,
                "country" => profile.require_country = true,
                "keywords" => profile.min_keywords = profile.min_keywords.max(1),
                _ => {}
            },
            Some("minimumLength") if field == "keywords" => {
                profile.min_keywords = profile.min_keywords.max(count);
            }
            Some("forbidsPlaceholder") => profile.block_unresolved_variables = true,
            _ => {}
        }
    }
    profile
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(dir: &Path, name: &str, value: &Value) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
        path
    }

    #[test]
    fn swift_profiles_map_to_rust_with_the_selected_one_first() {
        let dir = std::env::temp_dir().join(format!("apa-deadline-{}", crate::swift_codable::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = json!({
            "schemaVersion": 2,
            "selectedProfileID": "bbbbbbbb-0000-4000-8000-000000000002",
            "profiles": [
                {"schemaVersion": 2, "id": "AAAAAAAA-0000-4000-8000-000000000001", "name": "Plain",
                 "captionFields": {"orderedFieldIDs": ["title"], "visibleFieldIDs": ["title"]},
                 "requiredLists": []},
                {"schemaVersion": 2, "id": "BBBBBBBB-0000-4000-8000-000000000002", "name": "Wire",
                 "gpsPolicy": "remove", "metadataWriteStrategy": "stagedCopies",
                 "voiceMemoDeliveryPolicy": "require",
                 "destination": {"connectionIdentifier": "C0FFEE00-0000-4000-8000-000000000003",
                                 "remotePathTemplate": "/in"},
                 "validationProfile": {"snapshot": {"_0": {"schemaVersion": 2,
                    "id": "DDDDDDDD-0000-4000-8000-000000000004", "name": "Wire rules", "rules": [
                    {"id": "h", "severity": "blocker", "requirement": {"type": "required", "field": "title"}},
                    {"id": "c", "severity": "blocker", "requirement": {"type": "required", "field": "copyright"}},
                    {"id": "k", "severity": "blocker", "requirement": {"type": "minimumLength", "field": "keywords", "count": 3}},
                    {"id": "p", "severity": "blocker", "requirement": {"type": "forbidsPlaceholder", "field": "description"}},
                    {"id": "w", "severity": "warning", "requirement": {"type": "required", "field": "city"}}]}}}}
            ]
        });
        let path = write(&dir, "profiles.json", &doc);
        let profiles = load_profiles_from(&path).unwrap();
        assert_eq!(profiles.len(), 2);
        let wire = &profiles[0];
        assert_eq!(wire.name, "Wire");
        assert!(wire.require_headline && wire.require_copyright);
        assert!(!wire.require_city, "warnings don't block in SwiftUI either");
        assert_eq!(wire.min_keywords, 3);
        assert!(wire.block_unresolved_variables);
        assert_eq!(wire.gps_policy, DeadlineGpsPolicy::Strip);
        assert_eq!(wire.metadata_write_strategy, DeadlineMetadataWriteStrategy::StagedCopies);
        assert_eq!(wire.voice_memo_policy, DeadlineVoiceMemoPolicy::Require);
        assert_eq!(wire.destination_id.as_deref(), Some("C0FFEE00-0000-4000-8000-000000000003"));
        let plain = &profiles[1];
        assert_eq!(plain.gps_policy, DeadlineGpsPolicy::Retain);
        assert_eq!(plain.metadata_write_strategy, DeadlineMetadataWriteStrategy::XmpSidecars);
        assert!(!plain.require_headline && plain.min_keywords == 0);

        // An unreadable primary falls back to the backup, as SwiftUI's store does.
        std::fs::write(&path, b"{ torn").unwrap();
        write(&dir, "profiles.json.backup", &doc);
        assert_eq!(load_profiles_from(&path).unwrap().len(), 2);
        assert!(load_profiles_from(&dir.join("missing.json")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Read-only: `APA_REAL_DEADLINE=1 cargo test real_deadline -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_deadline_profiles_decode() {
        if std::env::var("APA_REAL_DEADLINE").is_err() {
            return;
        }
        let profiles = load_profiles().unwrap_or_default();
        println!("{} SwiftUI deadline profiles", profiles.len());
        assert!(!profiles.is_empty());
    }
}
