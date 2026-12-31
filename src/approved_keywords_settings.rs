//! SwiftUI's approved keyword list settings (`approvedList.keywords.*`, see
//! `ApprovedListService` and `MCPKeywordSettingsHistory` in the SwiftUI app).
//!
//! SwiftUI stores the switch and the mode separately: `enabled` (Bool, default off) and `mode`
//! (`suggest` | `warn` | `strict`, default `warn`). The Rust `ApprovedKeywordsMode::Off` is
//! "enabled = false"; turning it off leaves SwiftUI's mode as it was.
//!
//! The app writes these keys like `MCPKeywordSettingsHistory.set`: under the
//! `keyword-settings:<preferences suite>` reservation, with a pending
//! `approvedList.keywords.authorityHistory` envelope before the change and a ready one after it.
//! The SwiftUI MCP helper only trusts the approved-list policy while that envelope matches the
//! settings, so a write that skipped it would switch MCP keyword patches off.

use crate::swift_defaults::{DataBytes, DefaultsValue, SwiftDefaults};
use crate::templates::ApprovedKeywordsMode;
use serde::{Deserialize, Serialize};

pub const ENABLED_KEY: &str = "approvedList.keywords.enabled";
pub const MODE_KEY: &str = "approvedList.keywords.mode";
pub const ALLOW_STRUCTURED_BYPASS_KEY: &str = "approvedList.keywords.allowStructuredBypass";
pub const ICLOUD_ENABLED_KEY: &str = "keywordLists.iCloudEnabled";
pub const HISTORY_KEY: &str = "approvedList.keywords.authorityHistory";

/// `MCPKeywordSettingsHistory.settingKeys`: writes to these update the authority history.
const SETTING_KEYS: [&str; 4] = [
    ENABLED_KEY,
    MODE_KEY,
    ALLOW_STRUCTURED_BYPASS_KEY,
    ICLOUD_ENABLED_KEY,
];

/// `MCPServerConstants.preferencesSuiteName`, the reservation id SwiftUI's app setters use.
const RESERVATION_ID: &str = crate::app_paths::BUNDLE_ID;

/// `ApprovedListMode.rawValue`.
pub fn mode_raw_value(mode: ApprovedKeywordsMode) -> Option<&'static str> {
    match mode {
        ApprovedKeywordsMode::Off => None,
        ApprovedKeywordsMode::Suggest => Some("suggest"),
        ApprovedKeywordsMode::Warn => Some("warn"),
        ApprovedKeywordsMode::Strict => Some("strict"),
    }
}

/// The Rust mode for SwiftUI's switch and mode (an unknown mode reads as `warn`, like
/// `ApprovedListService.mode(for:)`).
pub fn mode_from_swift(enabled: bool, mode: Option<&str>) -> ApprovedKeywordsMode {
    if !enabled {
        return ApprovedKeywordsMode::Off;
    }
    match mode {
        Some("suggest") => ApprovedKeywordsMode::Suggest,
        Some("strict") => ApprovedKeywordsMode::Strict,
        _ => ApprovedKeywordsMode::Warn,
    }
}

/// The mode SwiftUI has saved, or `None` when neither key exists yet (the Rust workspace
/// value then still applies).
pub fn load_mode(defaults: &SwiftDefaults) -> Option<ApprovedKeywordsMode> {
    let enabled = defaults.get(ENABLED_KEY);
    let mode = defaults.get(MODE_KEY);
    if enabled.is_none() && mode.is_none() {
        return None;
    }
    Some(mode_from_swift(
        defaults.bool(ENABLED_KEY).unwrap_or(false),
        defaults.string(MODE_KEY).as_deref(),
    ))
}

/// Saves `mode` as SwiftUI's switch and mode. Returns `false` when a write was refused (the
/// settings reservation is busy or the domain couldn't be written).
pub fn save_mode(defaults: &SwiftDefaults, mode: ApprovedKeywordsMode) -> bool {
    save_mode_with(defaults, RESERVATION_ID, mode)
}

fn save_mode_with(
    defaults: &SwiftDefaults,
    reservation_id: &str,
    mode: ApprovedKeywordsMode,
) -> bool {
    let mut writes = Vec::new();
    if let Some(raw) = mode_raw_value(mode) {
        // Mode first, so the list is never switched on with the old mode.
        writes.push((MODE_KEY, DefaultsValue::String(raw.to_string())));
    }
    writes.push((
        ENABLED_KEY,
        DefaultsValue::Bool(mode != ApprovedKeywordsMode::Off),
    ));
    writes.into_iter().all(|(key, value)| {
        defaults.get(key).as_ref() == Some(&value)
            || set_keyword_setting(defaults, reservation_id, key, value)
    })
}

/// "Always allow keywords from a structured list" (`ApprovedListService.allowStructuredBypass`):
/// on until SwiftUI stores a value.
pub fn allow_structured_bypass(defaults: &SwiftDefaults) -> bool {
    defaults.bool(ALLOW_STRUCTURED_BYPASS_KEY).unwrap_or(true)
}

/// Saves the switch like `ApprovedListService.setAllowStructuredBypass`. Returns `false` when
/// the write was refused (the settings reservation is busy or the domain couldn't be written).
pub fn save_allow_structured_bypass(defaults: &SwiftDefaults, allow: bool) -> bool {
    save_allow_structured_bypass_with(defaults, RESERVATION_ID, allow)
}

fn save_allow_structured_bypass_with(
    defaults: &SwiftDefaults,
    reservation_id: &str,
    allow: bool,
) -> bool {
    let value = DefaultsValue::Bool(allow);
    defaults.get(ALLOW_STRUCTURED_BYPASS_KEY).as_ref() == Some(&value)
        || set_keyword_setting(defaults, reservation_id, ALLOW_STRUCTURED_BYPASS_KEY, value)
}

/// SwiftUI's approved keyword checks for one keyword (`ApprovedKeywordPolicy.validate` with its
/// `KeywordSource`): strict mode with a non-empty list rejects keywords outside the list,
/// except ones picked from a structured list while the bypass is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApprovedPolicy {
    /// `isStrict`: the list is on, strict, and not empty.
    pub strict: bool,
    pub allow_structured_bypass: bool,
}

impl ApprovedPolicy {
    pub fn new(mode: ApprovedKeywordsMode, list_is_empty: bool, allow_structured_bypass: bool) -> Self {
        Self {
            strict: mode == ApprovedKeywordsMode::Strict && !list_is_empty,
            allow_structured_bypass,
        }
    }

    /// Whether structured-list keywords are offered and added without checking the list
    /// (SwiftUI's `!approvedStrict || allowStructuredBypass`).
    pub fn structured_unchecked(self) -> bool {
        !self.strict || self.allow_structured_bypass
    }

    /// Whether a keyword may be added. `approved` says whether it is in the list;
    /// `from_structured_list` marks a pick from a structured keyword tree.
    pub fn allows(self, approved: bool, from_structured_list: bool) -> bool {
        approved || !self.strict || (from_structured_list && self.allow_structured_bypass)
    }
}

/// `MCPKeywordSettingsHistory.Settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeywordSettings {
    pub enabled: bool,
    pub mode: String,
    #[serde(rename = "allowStructuredBypass")]
    pub allow_structured_bypass: bool,
    #[serde(rename = "iCloudEnabled")]
    pub icloud_enabled: bool,
}

/// `MCPKeywordSettingsHistory.Envelope`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEnvelope {
    #[serde(rename = "schemaVersion")]
    pub schema_version: i64,
    pub generation: String,
    pub pending: bool,
    pub settings: KeywordSettings,
}

/// `MCPKeywordSettingsHistory.effectiveSettings`: `None` when a value has the wrong type (a
/// number where a Bool belongs, or an unknown mode), which SwiftUI treats as "unavailable".
pub fn effective_settings(get: impl Fn(&str) -> Option<DefaultsValue>) -> Option<KeywordSettings> {
    let flag = |key: &str, fallback: bool| match get(key) {
        None => Some(fallback),
        Some(DefaultsValue::Bool(b)) => Some(b),
        Some(_) => None,
    };
    let mode = match get(MODE_KEY) {
        None => "warn".to_string(),
        Some(DefaultsValue::String(s)) if ["suggest", "warn", "strict"].contains(&s.as_str()) => s,
        Some(_) => return None,
    };
    Some(KeywordSettings {
        enabled: flag(ENABLED_KEY, false)?,
        mode,
        allow_structured_bypass: flag(ALLOW_STRUCTURED_BYPASS_KEY, true)?,
        icloud_enabled: flag(ICLOUD_ENABLED_KEY, false)?,
    })
}

/// Port of `MCPKeywordSettingsHistory.set`. Keys outside the settings set are written as is.
fn set_keyword_setting(
    defaults: &SwiftDefaults,
    reservation_id: &str,
    key: &str,
    value: DefaultsValue,
) -> bool {
    if !SETTING_KEYS.contains(&key) {
        return defaults.set(key, Some(value)).is_ok();
    }
    let Ok(_lease) = crate::reservation_lock::acquire_keyword_settings(reservation_id) else {
        return false;
    };
    let generation = crate::swift_lists::new_uuid_string();
    let retain = |pending: bool| -> bool {
        let envelope = effective_settings(|k| defaults.get(k)).and_then(|settings| {
            serde_json::to_vec(&HistoryEnvelope {
                schema_version: 1,
                generation: generation.clone(),
                pending,
                settings,
            })
            .ok()
        });
        match envelope {
            Some(bytes) => defaults
                .set(HISTORY_KEY, Some(DefaultsValue::Data(DataBytes { bytes })))
                .is_ok(),
            None => {
                // An empty sentinel revokes the old authority; only a pending transition may
                // go ahead past it (a setting repair).
                let written = defaults
                    .set(
                        HISTORY_KEY,
                        Some(DefaultsValue::Data(DataBytes { bytes: Vec::new() })),
                    )
                    .is_ok();
                written && pending
            }
        }
    };
    if !retain(true) {
        return false;
    }
    let previous = defaults.get(key);
    let rollback = || {
        let _ = defaults.set(key, previous.clone());
        // Keep authority revoked; never reinstall the old ready envelope.
        let _ = retain(true);
    };
    if defaults.set(key, Some(value)).is_err() {
        rollback();
        return false;
    }
    if !retain(false) {
        rollback();
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JSON-backed domain in a fresh temp dir (never the real SwiftUI domain).
    fn temp_defaults() -> (TempDir, SwiftDefaults) {
        let dir = std::env::temp_dir().join(format!(
            "apa-approved-settings-{}-{}",
            std::process::id(),
            crate::swift_lists::new_uuid_string()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        (TempDir(dir), defaults)
    }

    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn reservation_id() -> String {
        format!(
            "rust-test-approved-{}",
            crate::swift_lists::new_uuid_string()
        )
    }

    fn history(defaults: &SwiftDefaults) -> HistoryEnvelope {
        match defaults.get(HISTORY_KEY) {
            Some(DefaultsValue::Data(data)) => serde_json::from_slice(&data.bytes).unwrap(),
            other => panic!("no history: {other:?}"),
        }
    }

    #[test]
    fn modes_map_to_swiftui_switch_and_mode() {
        assert_eq!(
            mode_from_swift(false, Some("strict")),
            ApprovedKeywordsMode::Off
        );
        assert_eq!(
            mode_from_swift(true, Some("suggest")),
            ApprovedKeywordsMode::Suggest
        );
        assert_eq!(
            mode_from_swift(true, Some("strict")),
            ApprovedKeywordsMode::Strict
        );
        assert_eq!(mode_from_swift(true, None), ApprovedKeywordsMode::Warn);
        assert_eq!(
            mode_from_swift(true, Some("bogus")),
            ApprovedKeywordsMode::Warn
        );

        let (_dir, defaults) = temp_defaults();
        assert_eq!(load_mode(&defaults), None);
        defaults.set_string(MODE_KEY, "strict").unwrap();
        assert_eq!(load_mode(&defaults), Some(ApprovedKeywordsMode::Off));
        defaults.set_bool(ENABLED_KEY, true).unwrap();
        assert_eq!(load_mode(&defaults), Some(ApprovedKeywordsMode::Strict));
    }

    #[test]
    fn effective_settings_match_swiftui_defaults_and_types() {
        let (_dir, defaults) = temp_defaults();
        assert_eq!(
            effective_settings(|k| defaults.get(k)),
            Some(KeywordSettings {
                enabled: false,
                mode: "warn".into(),
                allow_structured_bypass: true,
                icloud_enabled: false,
            })
        );
        // NSNumber 1 isn't a CFBoolean: SwiftUI refuses it.
        defaults
            .set(ENABLED_KEY, Some(DefaultsValue::Int(1)))
            .unwrap();
        assert_eq!(effective_settings(|k| defaults.get(k)), None);
        defaults.set_bool(ENABLED_KEY, true).unwrap();
        defaults.set_string(MODE_KEY, "reject").unwrap();
        assert_eq!(effective_settings(|k| defaults.get(k)), None);
    }

    #[test]
    fn saving_a_mode_writes_a_ready_history_envelope() {
        let (_dir, defaults) = temp_defaults();
        defaults.set_bool(ICLOUD_ENABLED_KEY, true).unwrap();
        let id = reservation_id();
        assert!(save_mode_with(&defaults, &id, ApprovedKeywordsMode::Strict));
        assert_eq!(defaults.bool(ENABLED_KEY), Some(true));
        assert_eq!(defaults.string(MODE_KEY).as_deref(), Some("strict"));
        let ready = history(&defaults);
        assert_eq!(ready.schema_version, 1);
        assert!(!ready.pending);
        assert!(crate::swift_lists::is_uuid_string(&ready.generation));
        assert_eq!(
            ready.settings,
            KeywordSettings {
                enabled: true,
                mode: "strict".into(),
                allow_structured_bypass: true,
                icloud_enabled: true,
            }
        );

        // Off only flips the switch; SwiftUI's mode stays.
        assert!(save_mode_with(&defaults, &id, ApprovedKeywordsMode::Off));
        assert_eq!(defaults.bool(ENABLED_KEY), Some(false));
        assert_eq!(defaults.string(MODE_KEY).as_deref(), Some("strict"));
        let off = history(&defaults);
        assert!(!off.pending && !off.settings.enabled);
        assert_ne!(off.generation, ready.generation);

        // Saving the mode that is already stored writes nothing.
        assert!(save_mode_with(&defaults, &id, ApprovedKeywordsMode::Off));
        assert_eq!(history(&defaults).generation, off.generation);
    }

    #[test]
    fn structured_bypass_defaults_on_and_writes_history() {
        let (_dir, defaults) = temp_defaults();
        assert!(allow_structured_bypass(&defaults));
        let id = reservation_id();
        assert!(save_allow_structured_bypass_with(&defaults, &id, false));
        assert!(!allow_structured_bypass(&defaults));
        let ready = history(&defaults);
        assert!(!ready.pending);
        assert!(!ready.settings.allow_structured_bypass);
        // Unchanged: nothing is written.
        assert!(save_allow_structured_bypass_with(&defaults, &id, false));
        assert_eq!(history(&defaults).generation, ready.generation);
        assert!(save_allow_structured_bypass_with(&defaults, &id, true));
        assert!(allow_structured_bypass(&defaults));
        assert!(history(&defaults).settings.allow_structured_bypass);
    }

    #[test]
    fn approved_policy_matches_swiftui_validation() {
        use ApprovedKeywordsMode::*;
        // Not strict, or strict with an empty list: everything goes.
        for policy in [
            ApprovedPolicy::new(Warn, false, false),
            ApprovedPolicy::new(Strict, true, false),
        ] {
            assert!(policy.allows(false, false));
            assert!(policy.structured_unchecked());
        }
        let bypass = ApprovedPolicy::new(Strict, false, true);
        assert!(bypass.allows(true, false));
        assert!(!bypass.allows(false, false));
        assert!(bypass.allows(false, true));
        assert!(bypass.structured_unchecked());
        let checked = ApprovedPolicy::new(Strict, false, false);
        assert!(!checked.allows(false, true));
        assert!(checked.allows(true, true));
        assert!(!checked.structured_unchecked());
    }

    #[test]
    fn busy_settings_reservation_refuses_the_write() {
        let (_dir, defaults) = temp_defaults();
        let id = reservation_id();
        let _held = crate::reservation_lock::acquire_keyword_settings(&id).unwrap();
        assert!(!save_mode_with(&defaults, &id, ApprovedKeywordsMode::Warn));
        assert_eq!(defaults.get(ENABLED_KEY), None);
        assert_eq!(defaults.get(HISTORY_KEY), None);
    }

    #[test]
    fn invalid_settings_leave_a_revoking_sentinel() {
        let (_dir, defaults) = temp_defaults();
        defaults
            .set(ALLOW_STRUCTURED_BYPASS_KEY, Some(DefaultsValue::Int(0)))
            .unwrap();
        // The pending sentinel lets the change through, but the ready envelope can't be built,
        // so the change is rolled back and authority stays revoked.
        assert!(!save_mode_with(
            &defaults,
            &reservation_id(),
            ApprovedKeywordsMode::Warn
        ));
        assert_eq!(defaults.get(MODE_KEY), None);
        assert_eq!(
            defaults.get(HISTORY_KEY),
            Some(DefaultsValue::Data(DataBytes { bytes: Vec::new() }))
        );
    }
}
