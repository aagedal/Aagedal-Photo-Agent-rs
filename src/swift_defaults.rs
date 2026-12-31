//! Preferences store that shares the SwiftUI app's `UserDefaults` keys.
//!
//! On macOS this reads and writes the SwiftUI app's real preferences domain
//! ([`crate::app_paths::BUNDLE_ID`]) through `CFPreferences`, so both apps see the same
//! settings. Elsewhere, or when [`crate::app_paths::DATA_DIR_ENV`] is set, a JSON file
//! (`<data dir>/defaults.json`) emulates the same key space, so settings code is identical on
//! every platform.
//!
//! Keys and value shapes must match SwiftUI's `Models/UserDefaultsKeys.swift` and the code
//! that reads them. Examples: `@AppStorage` booleans and strings, and Codable values stored as
//! JSON `Data` (see [`SwiftDefaults::json`]).
//!
//! This module and [`crate::app_paths`] only depend on each other and external crates, so the
//! standalone MCP binary can include both with `#[path]`.
//!
//! # iCloud preference sync
//!
//! When `preferences.iCloudEnabled` is on, SwiftUI's `PreferencesSyncService` copies the
//! cloud value of every key in [`SYNCED_KEYS`] over the local one each time SwiftUI launches,
//! and Rust cannot write the cloud store (it needs SwiftUI's signing team and KVS
//! entitlement). A Rust write to such a key would therefore be reverted silently.
//!
//! While sync is on, a write to a synced key goes to a Rust-side overlay file instead. The
//! overlay remembers the SwiftUI value it replaced. Reads return the overlay value until
//! SwiftUI's own value changes, which means the user changed that setting in SwiftUI more
//! recently; then the overlay entry is dropped and SwiftUI's value wins. Both apps keep the
//! setting the user last chose in them. Rust's choice simply doesn't propagate to SwiftUI
//! until SwiftUI gains an external-writer handshake (docs/parity/gap-data-compat.md, D6).
//! Use [`SwiftDefaults::is_sync_shadowed`] to tell the user in Settings.

#![allow(dead_code)] // Foundation API; consumers land incrementally.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// A property-list value as stored in `UserDefaults`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DefaultsValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    /// Raw bytes. In the JSON backend this is `{"$data": [u8…]}`, so it stays distinct from
    /// an array of integers.
    Data(DataBytes),
    Array(Vec<DefaultsValue>),
    Dict(BTreeMap<String, DefaultsValue>),
}

/// Wrapper that gives [`DefaultsValue::Data`] an unambiguous JSON form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataBytes {
    #[serde(rename = "$data")]
    pub bytes: Vec<u8>,
}

impl DefaultsValue {
    pub fn data(bytes: Vec<u8>) -> Self {
        DefaultsValue::Data(DataBytes { bytes })
    }
}

enum Backend {
    #[cfg(target_os = "macos")]
    CfPreferences { domain: String },
    JsonFile {
        path: PathBuf,
        cache: Mutex<Option<BTreeMap<String, DefaultsValue>>>,
    },
}

/// SwiftUI's `UserDefaultsKeys.preferencesICloudEnabled`.
pub const PREFERENCES_ICLOUD_ENABLED_KEY: &str = "preferences.iCloudEnabled";

/// SwiftUI's `PreferencesSyncService.syncedKeys` (8fce56c6), resolved to their raw key strings.
/// Keep in sync with SwiftUI.
pub const SYNCED_KEYS: &[&str] = &[
    "rawRenderAsHDR", "rawDecodeProfile", "rawDecoderVersionPreference", "showAllFiles",
    "browserFileVisibility", "browserAlwaysShowSubfolders", "showOriginalThumbnails", "defaultEditDestination",
    "hiddenDevelopSliders", "developSectionOrder", "thumbnailSortOrder", "thumbnailSortReversed",
    "previewMode", "metadataWritePreset", "metadataWriteModeNonC2PA", "metadataWriteModeC2PA",
    "metadataWriteModeRaw", "multiSelectKeywordsMode", "multiSelectPersonShownMode", "addJobIdToKeywords",
    "variableListSeparators", "captionNameList.directionPhrase", "captionNameList.conjunction", "variableAffixRules",
    "structuredPersonShown.categoriesAsKeywords", "structuredPersonShown.categoryLanguage", "structuredPersonShown.sportCategoryPaths", "hiddenIPTCMetadataFields",
    "hiddenStructuredEditorialSections", "iptcMetadataFieldOrder", "metadataRequirementLevels", "metadataMinimumLengths",
    "faceCleanupPolicy", "faceMinConfidence", "faceMinFaceSize", "faceMinQuality",
    "faceTiledDetection", "knownPeopleMinConfidence", "exportFormatSDR", "exportFormatHDR",
    "exportQualitySDR", "exportQualityHDR", "exportResolutionLimit", "exportEditVersionsMode",
    "exportTIFFCompression", "exportColorGamutSDR", "exportColorGamutHDR", "importVerificationMode",
    "importBackupVerifyAfterWrite", "importFileTypeFilter", "importConflictPolicy", "importCreateSubFolders",
    "importSortByDate", "importGroupByYear", "importDateFolderGrouping", "importSkipPreviouslyImported",
    "importSplitShootsIntoSubfolders", "importAutoDraftMode", "importAutoFaceScan", "importProcessVariables",
    "c2paDefaultAuthor",
];

/// True when SwiftUI mirrors `key` through iCloud preference sync.
pub fn is_synced_key(key: &str) -> bool {
    SYNCED_KEYS.contains(&key)
}

/// One overlay entry: the value Rust chose, and the SwiftUI value it shadowed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct OverlayEntry {
    value: Option<DefaultsValue>,
    shadowed: Option<DefaultsValue>,
}

/// Handle to one preferences domain.
pub struct SwiftDefaults {
    backend: Backend,
    /// Rust-side overlay for synced keys while iCloud preference sync is on (module docs).
    overlay: Option<Overlay>,
}

struct Overlay {
    path: PathBuf,
    cache: Mutex<Option<BTreeMap<String, OverlayEntry>>>,
}

impl Overlay {
    fn new(path: PathBuf) -> Self {
        Overlay {
            path,
            cache: Mutex::new(None),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut BTreeMap<String, OverlayEntry>, &Path) -> R) -> R {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(|| {
            std::fs::read(&self.path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        });
        f(map, &self.path)
    }
}

/// Number of [`SwiftDefaults::get`] calls, for the opt-in performance log.
pub static READ_COUNT: AtomicU64 = AtomicU64::new(0);

/// The shared store for the SwiftUI app's preferences.
///
/// When [`crate::app_paths::DATA_DIR_ENV`] is set, this is the JSON file
/// `<that dir>/defaults.json`. Otherwise it is the real `UserDefaults` domain on macOS, and
/// `<swift_app_support_dir>/defaults.json` elsewhere.
pub fn shared() -> &'static SwiftDefaults {
    static SHARED: OnceLock<SwiftDefaults> = OnceLock::new();
    SHARED.get_or_init(|| {
        if let Some(dir) = crate::app_paths::data_dir_override() {
            return SwiftDefaults::json_file(dir.join("defaults.json"))
                .with_sync_overlay(dir.join("rust-state").join("preferences_overlay.json"));
        }
        let overlay = crate::app_paths::rust_state_dir().join("preferences_overlay.json");
        #[cfg(target_os = "macos")]
        {
            SwiftDefaults::cf_domain(crate::app_paths::BUNDLE_ID).with_sync_overlay(overlay)
        }
        #[cfg(not(target_os = "macos"))]
        {
            SwiftDefaults::json_file(crate::app_paths::swift_app_support_dir().join("defaults.json"))
                .with_sync_overlay(overlay)
        }
    })
}

impl SwiftDefaults {
    /// A `CFPreferences` application domain (macOS).
    #[cfg(target_os = "macos")]
    pub fn cf_domain(domain: &str) -> Self {
        SwiftDefaults {
            backend: Backend::CfPreferences {
                domain: domain.to_string(),
            },
            overlay: None,
        }
    }

    /// A JSON-file-backed store. Used off macOS, and in tests.
    pub fn json_file(path: impl Into<PathBuf>) -> Self {
        SwiftDefaults {
            backend: Backend::JsonFile {
                path: path.into(),
                cache: Mutex::new(None),
            },
            overlay: None,
        }
    }

    /// Adds the iCloud-sync overlay (module docs), stored at `path`.
    pub fn with_sync_overlay(mut self, path: impl Into<PathBuf>) -> Self {
        self.overlay = Some(Overlay::new(path.into()));
        self
    }

    /// Re-reads the domain from disk. CFPreferences caches values per process, so call this
    /// before reading values SwiftUI may have changed while Rust is running (SwiftUI's MCP
    /// helper does the same before each authorization read).
    pub fn refresh(&self) {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::CfPreferences { domain } => cf::synchronize(domain),
            Backend::JsonFile { cache, .. } => {
                *cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        if let Some(overlay) = &self.overlay {
            *overlay.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// True when SwiftUI's iCloud preference sync is on.
    pub fn preferences_sync_enabled(&self) -> bool {
        matches!(
            self.backend_get(PREFERENCES_ICLOUD_ENABLED_KEY),
            Some(DefaultsValue::Bool(true)) | Some(DefaultsValue::Int(1))
        )
    }

    /// True when `key` is a synced key and Rust currently holds its own value for it, which
    /// SwiftUI won't see until preference sync is turned off. Show a note in Settings.
    pub fn is_sync_shadowed(&self, key: &str) -> bool {
        let Some(overlay) = &self.overlay else {
            return false;
        };
        if !is_synced_key(key) || !self.preferences_sync_enabled() {
            return false;
        }
        let current = self.backend_get(key);
        overlay.with(|map, _| map.get(key).is_some_and(|entry| entry.shadowed == current))
    }

    /// The value for `key`, if present. Takes the sync overlay into account.
    pub fn get(&self, key: &str) -> Option<DefaultsValue> {
        READ_COUNT.fetch_add(1, Ordering::Relaxed);
        if let Some(overlay) = &self.overlay
            && is_synced_key(key)
            && self.preferences_sync_enabled()
        {
            let current = self.backend_get(key);
            return overlay.with(|map, path| match map.get(key) {
                Some(entry) if entry.shadowed == current => entry.value.clone(),
                Some(_) => {
                    // SwiftUI changed the setting after Rust did: SwiftUI's choice is newer.
                    map.remove(key);
                    let _ = save_json_file(path, map);
                    current
                }
                None => current,
            });
        }
        self.backend_get(key)
    }

    /// Sets (`Some`) or removes (`None`) `key`, and writes the change through. Writes to
    /// synced keys go to the overlay while iCloud preference sync is on (module docs).
    pub fn set(&self, key: &str, value: Option<DefaultsValue>) -> Result<()> {
        if let Some(overlay) = &self.overlay
            && is_synced_key(key)
        {
            if self.preferences_sync_enabled() {
                let shadowed = self.backend_get(key);
                return overlay.with(|map, path| {
                    if value == shadowed {
                        map.remove(key);
                    } else {
                        map.insert(key.to_string(), OverlayEntry { value, shadowed });
                    }
                    save_json_file(path, map)
                });
            }
            // Sync is off: write SwiftUI's value directly and retire any stale overlay entry.
            overlay.with(|map, path| {
                if map.remove(key).is_some() {
                    let _ = save_json_file(path, map);
                }
            });
        }
        self.backend_set(key, value)
    }

    fn backend_get(&self, key: &str) -> Option<DefaultsValue> {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::CfPreferences { domain } => cf::copy_app_value(domain, key),
            Backend::JsonFile { path, cache } => {
                let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                let map = guard.get_or_insert_with(|| load_json_map(path));
                map.get(key).cloned()
            }
        }
    }

    fn backend_set(&self, key: &str, value: Option<DefaultsValue>) -> Result<()> {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::CfPreferences { domain } => cf::set_app_value(domain, key, value.as_ref()),
            Backend::JsonFile { path, cache } => {
                let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                let map = guard.get_or_insert_with(|| load_json_map(path));
                match value {
                    Some(value) => {
                        map.insert(key.to_string(), value);
                    }
                    None => {
                        map.remove(key);
                    }
                }
                save_json_file(path, map)
            }
        }
    }

    /// The value as a boolean, read leniently like `UserDefaults.bool(forKey:)`: numbers are
    /// true when non-zero, and "YES"/"true"/"1" strings are true.
    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            DefaultsValue::Bool(b) => Some(b),
            DefaultsValue::Int(i) => Some(i != 0),
            DefaultsValue::Float(f) => Some(f != 0.0),
            DefaultsValue::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "yes" | "true" | "1" => Some(true),
                "no" | "false" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            DefaultsValue::Int(i) => Some(i),
            DefaultsValue::Float(f) => Some(f as i64),
            DefaultsValue::Bool(b) => Some(b as i64),
            DefaultsValue::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn float(&self, key: &str) -> Option<f64> {
        match self.get(key)? {
            DefaultsValue::Float(f) => Some(f),
            DefaultsValue::Int(i) => Some(i as f64),
            DefaultsValue::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn string(&self, key: &str) -> Option<String> {
        match self.get(key)? {
            DefaultsValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn data(&self, key: &str) -> Option<Vec<u8>> {
        match self.get(key)? {
            DefaultsValue::Data(d) => Some(d.bytes),
            DefaultsValue::String(s) => Some(s.into_bytes()),
            _ => None,
        }
    }

    pub fn string_array(&self, key: &str) -> Option<Vec<String>> {
        match self.get(key)? {
            DefaultsValue::Array(items) => Some(
                items
                    .into_iter()
                    .filter_map(|v| match v {
                        DefaultsValue::String(s) => Some(s),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    /// Decodes a Codable value that SwiftUI stored as JSON, either as `Data` (the usual
    /// `JSONEncoder` + `UserDefaults.set(data, forKey:)` pattern) or as a JSON string
    /// (`@AppStorage` with a `String` raw value).
    pub fn json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let bytes = self.data(key)?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Stores `value` as JSON `Data`, the way SwiftUI stores Codable values.
    pub fn set_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let bytes = serde_json::to_vec(value).context("encode defaults JSON")?;
        self.set(key, Some(DefaultsValue::data(bytes)))
    }

    pub fn set_bool(&self, key: &str, value: bool) -> Result<()> {
        self.set(key, Some(DefaultsValue::Bool(value)))
    }

    pub fn set_int(&self, key: &str, value: i64) -> Result<()> {
        self.set(key, Some(DefaultsValue::Int(value)))
    }

    pub fn set_float(&self, key: &str, value: f64) -> Result<()> {
        self.set(key, Some(DefaultsValue::Float(value)))
    }

    pub fn set_string(&self, key: &str, value: &str) -> Result<()> {
        self.set(key, Some(DefaultsValue::String(value.to_string())))
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.set(key, None)
    }

    /// Writes a security-sensitive `Data` value the way SwiftUI's
    /// `MCPAuthorizationStore.writePreferences` does: refresh the domain first, set the value,
    /// synchronize, and if that fails drop the unsaved value again so a later read can't pick
    /// up a grant that never reached disk. Bypasses the sync overlay (such keys never sync).
    pub fn write_authority_data(&self, key: &str, bytes: Vec<u8>) -> Result<()> {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::CfPreferences { domain } => cf::write_authority_data(domain, key, bytes),
            Backend::JsonFile { cache, .. } => {
                *cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.backend_set(key, Some(DefaultsValue::data(bytes)))
            }
        }
    }
}

fn load_json_map(path: &Path) -> BTreeMap<String, DefaultsValue> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_json_file<T: Serialize>(path: &Path, map: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create {}", parent.display()))?;
    }
    let json = serde_json::to_vec_pretty(map).context("encode preferences JSON")?;
    // Self-contained atomic write (temp file + rename) so this module has no crate-internal
    // dependencies and can be `#[path]`-included by the standalone MCP binary.
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, &json).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

#[cfg(target_os = "macos")]
mod cf {
    use super::{DataBytes, DefaultsValue};
    use anyhow::{Result, bail};
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::CFData;
    use core_foundation::date::CFDate;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::propertylist::{CFPropertyList, CFPropertyListSubClass};
    use core_foundation::string::CFString;
    use core_foundation_sys::number::CFNumberIsFloatType;
    use core_foundation_sys::preferences::{
        CFPreferencesAppSynchronize, CFPreferencesCopyAppValue, CFPreferencesSetAppValue,
    };
    use std::collections::BTreeMap;

    /// Seconds between the Unix epoch and the Core Foundation reference date (2001-01-01).
    const CF_ABSOLUTE_TIME_UNIX_OFFSET: f64 = 978_307_200.0;

    pub(super) fn synchronize(domain: &str) {
        let domain = CFString::new(domain);
        // SAFETY: valid CFString for the duration of the call.
        unsafe {
            CFPreferencesAppSynchronize(domain.as_concrete_TypeRef());
        }
    }

    /// `MCPAuthorizationStore.writePreferences`: see `SwiftDefaults::write_authority_data`.
    pub(super) fn write_authority_data(domain: &str, key: &str, bytes: Vec<u8>) -> Result<()> {
        let key = CFString::new(key);
        let domain = CFString::new(domain);
        let data = CFData::from_buffer(&bytes);
        // SAFETY: valid CF objects for the duration of the calls; a null value removes the key.
        unsafe {
            if CFPreferencesAppSynchronize(domain.as_concrete_TypeRef()) == 0 {
                bail!("CFPreferencesAppSynchronize failed before writing");
            }
            CFPreferencesSetAppValue(
                key.as_concrete_TypeRef(),
                data.as_CFTypeRef(),
                domain.as_concrete_TypeRef(),
            );
            if CFPreferencesAppSynchronize(domain.as_concrete_TypeRef()) == 0 {
                CFPreferencesSetAppValue(
                    key.as_concrete_TypeRef(),
                    std::ptr::null(),
                    domain.as_concrete_TypeRef(),
                );
                bail!("CFPreferencesAppSynchronize failed");
            }
        }
        Ok(())
    }

    pub(super) fn copy_app_value(domain: &str, key: &str) -> Option<DefaultsValue> {
        let key = CFString::new(key);
        let domain = CFString::new(domain);
        // SAFETY: both strings are valid CFStrings for the duration of the call. The result
        // follows the Create rule, and wrap_under_create_rule takes ownership of it.
        let raw = unsafe {
            CFPreferencesCopyAppValue(key.as_concrete_TypeRef(), domain.as_concrete_TypeRef())
        };
        if raw.is_null() {
            return None;
        }
        let plist = unsafe { CFPropertyList::wrap_under_create_rule(raw) };
        from_plist(&plist)
    }

    pub(super) fn set_app_value(domain: &str, key: &str, value: Option<&DefaultsValue>) -> Result<()> {
        let key = CFString::new(key);
        let domain = CFString::new(domain);
        let plist = value.map(to_plist);
        // SAFETY: valid CF objects for the duration of the calls. A null value removes the key.
        let ok = unsafe {
            CFPreferencesSetAppValue(
                key.as_concrete_TypeRef(),
                plist
                    .as_ref()
                    .map(|p| p.as_concrete_TypeRef())
                    .unwrap_or(std::ptr::null()),
                domain.as_concrete_TypeRef(),
            );
            CFPreferencesAppSynchronize(domain.as_concrete_TypeRef())
        };
        if ok == 0 {
            bail!("CFPreferencesAppSynchronize failed");
        }
        Ok(())
    }

    fn from_cftype(value: &CFType) -> Option<DefaultsValue> {
        // Every value inside a property list is itself a property-list type.
        let plist = unsafe { CFPropertyList::wrap_under_get_rule(value.as_CFTypeRef()) };
        from_plist(&plist)
    }

    fn from_plist(plist: &CFPropertyList) -> Option<DefaultsValue> {
        if let Some(b) = plist.downcast::<CFBoolean>() {
            return Some(DefaultsValue::Bool(bool::from(b)));
        }
        if let Some(n) = plist.downcast::<CFNumber>() {
            let is_float = unsafe { CFNumberIsFloatType(n.as_concrete_TypeRef()) } != 0;
            return if is_float {
                n.to_f64().map(DefaultsValue::Float)
            } else {
                n.to_i64().map(DefaultsValue::Int)
            };
        }
        if let Some(s) = plist.downcast::<CFString>() {
            return Some(DefaultsValue::String(s.to_string()));
        }
        if let Some(d) = plist.downcast::<CFData>() {
            return Some(DefaultsValue::Data(DataBytes {
                bytes: d.bytes().to_vec(),
            }));
        }
        if let Some(date) = plist.downcast::<CFDate>() {
            // Dates are rare in SwiftUI's defaults (Sparkle uses them). Expose them as Unix
            // seconds.
            return Some(DefaultsValue::Float(date.abs_time() + CF_ABSOLUTE_TIME_UNIX_OFFSET));
        }
        if let Some(array) = plist.downcast::<CFArray>() {
            let array: CFArray<CFType> = unsafe { CFArray::wrap_under_get_rule(array.as_concrete_TypeRef()) };
            return Some(DefaultsValue::Array(
                array.iter().filter_map(|item| from_cftype(&item)).collect(),
            ));
        }
        if let Some(dict) = plist.downcast::<CFDictionary>() {
            let (keys, values) = dict.get_keys_and_values();
            let mut out = BTreeMap::new();
            for (k, v) in keys.into_iter().zip(values) {
                let key = unsafe { CFType::wrap_under_get_rule(k) };
                let Some(key) = key.downcast::<CFString>() else {
                    continue;
                };
                let value = unsafe { CFType::wrap_under_get_rule(v) };
                if let Some(value) = from_cftype(&value) {
                    out.insert(key.to_string(), value);
                }
            }
            return Some(DefaultsValue::Dict(out));
        }
        None
    }

    fn to_plist(value: &DefaultsValue) -> CFPropertyList {
        match value {
            DefaultsValue::Bool(b) => {
                if *b {
                    CFBoolean::true_value().to_CFPropertyList()
                } else {
                    CFBoolean::false_value().to_CFPropertyList()
                }
            }
            DefaultsValue::Int(i) => CFNumber::from(*i).to_CFPropertyList(),
            DefaultsValue::Float(f) => CFNumber::from(*f).to_CFPropertyList(),
            DefaultsValue::String(s) => CFString::new(s).to_CFPropertyList(),
            DefaultsValue::Data(d) => CFData::from_buffer(&d.bytes).to_CFPropertyList(),
            DefaultsValue::Array(items) => {
                let items: Vec<CFType> = items.iter().map(|v| to_plist(v).as_CFType()).collect();
                CFArray::from_CFTypes(&items).to_untyped().to_CFPropertyList()
            }
            DefaultsValue::Dict(map) => {
                let pairs: Vec<(CFType, CFType)> = map
                    .iter()
                    .map(|(k, v)| (CFString::new(k).as_CFType(), to_plist(v).as_CFType()))
                    .collect();
                CFDictionary::from_CFType_pairs(&pairs)
                    .to_untyped()
                    .to_CFPropertyList()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_backend_round_trips_values() {
        let dir = std::env::temp_dir().join(format!("apa-defaults-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SwiftDefaults::json_file(dir.join("defaults.json"));
        store.set_bool("sports.modeEnabled", true).unwrap();
        store.set_int("thumbnailScale", 3).unwrap();
        store.set_string("captionNameList.conjunction", "og").unwrap();
        store
            .set_json("metadataRequirementLevels", &serde_json::json!({"headline": "require"}))
            .unwrap();
        store
            .set(
                "favoriteFolders",
                Some(DefaultsValue::Array(vec![DefaultsValue::String("/a".into())])),
            )
            .unwrap();

        // A fresh handle re-reads the file.
        let reread = SwiftDefaults::json_file(dir.join("defaults.json"));
        assert_eq!(reread.bool("sports.modeEnabled"), Some(true));
        assert_eq!(reread.int("thumbnailScale"), Some(3));
        assert_eq!(reread.string("captionNameList.conjunction").as_deref(), Some("og"));
        let levels: serde_json::Value = reread.json("metadataRequirementLevels").unwrap();
        assert_eq!(levels["headline"], "require");
        assert_eq!(reread.string_array("favoriteFolders"), Some(vec!["/a".to_string()]));

        reread.remove("thumbnailScale").unwrap();
        assert_eq!(
            SwiftDefaults::json_file(dir.join("defaults.json")).int("thumbnailScale"),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn synced_keys_go_to_the_overlay_while_icloud_sync_is_on() {
        let dir = std::env::temp_dir().join(format!("apa-defaults-overlay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let swift = SwiftDefaults::json_file(dir.join("defaults.json"));
        swift.set_bool(PREFERENCES_ICLOUD_ENABLED_KEY, true).unwrap();
        swift.set_string("captionNameList.conjunction", "and").unwrap();
        let store = SwiftDefaults::json_file(dir.join("defaults.json"))
            .with_sync_overlay(dir.join("overlay.json"));

        // A Rust write to a synced key leaves SwiftUI's value alone but reads back.
        store.set_string("captionNameList.conjunction", "og").unwrap();
        assert_eq!(store.string("captionNameList.conjunction").as_deref(), Some("og"));
        assert!(store.is_sync_shadowed("captionNameList.conjunction"));
        let raw = SwiftDefaults::json_file(dir.join("defaults.json"));
        assert_eq!(raw.string("captionNameList.conjunction").as_deref(), Some("and"));

        // Unsynced keys are written straight through.
        store.set_bool("sports.modeEnabled", true).unwrap();
        assert_eq!(
            SwiftDefaults::json_file(dir.join("defaults.json")).bool("sports.modeEnabled"),
            Some(true)
        );

        // The user later changes it in SwiftUI: SwiftUI's newer choice wins in Rust too.
        raw.set_string("captionNameList.conjunction", "und").unwrap();
        let store = SwiftDefaults::json_file(dir.join("defaults.json"))
            .with_sync_overlay(dir.join("overlay.json"));
        assert_eq!(store.string("captionNameList.conjunction").as_deref(), Some("und"));
        assert!(!store.is_sync_shadowed("captionNameList.conjunction"));

        // With sync off, writes go to SwiftUI's value directly.
        raw.set_bool(PREFERENCES_ICLOUD_ENABLED_KEY, false).unwrap();
        let store = SwiftDefaults::json_file(dir.join("defaults.json"))
            .with_sync_overlay(dir.join("overlay.json"));
        store.set_string("captionNameList.conjunction", "og").unwrap();
        assert_eq!(
            SwiftDefaults::json_file(dir.join("defaults.json"))
                .string("captionNameList.conjunction")
                .as_deref(),
            Some("og")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cf_backend_round_trips_values_in_a_scratch_domain() {
        // A throwaway domain, never the SwiftUI app's real one.
        // One fixed scratch domain (keys are unique per process and removed afterwards).
        let store = SwiftDefaults::cf_domain("aagedal.Aagedal-Photo-Agent.rust-tests");
        let k = |name: &str| format!("{name}.{}", std::process::id());
        store.set_bool(&k("flag"), true).unwrap();
        store.set_float(&k("ratio"), 0.65).unwrap();
        store.set_json(&k("blob"), &vec![1, 2, 3]).unwrap();
        let mut dict = BTreeMap::new();
        dict.insert("k".to_string(), DefaultsValue::Int(7));
        store.set(&k("dict"), Some(DefaultsValue::Dict(dict))).unwrap();

        assert_eq!(store.bool(&k("flag")), Some(true));
        assert_eq!(store.float(&k("ratio")), Some(0.65));
        assert_eq!(store.json::<Vec<i32>>(&k("blob")), Some(vec![1, 2, 3]));
        match store.get(&k("dict")) {
            Some(DefaultsValue::Dict(map)) => assert_eq!(map.get("k"), Some(&DefaultsValue::Int(7))),
            other => panic!("unexpected {other:?}"),
        }
        for key in ["flag", "ratio", "blob", "dict"] {
            store.remove(&k(key)).unwrap();
        }
        assert_eq!(store.get(&k("flag")), None);
    }
}
