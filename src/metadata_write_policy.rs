//! Where a descriptive-metadata save goes: SwiftUI's write preset and per-category write modes.
//!
//! A port of SwiftUI `MetadataWritePreset` / `MetadataWriteMode` (Models/MetadataWriteMode.swift,
//! Models/MetadataWritePolicy.swift) and `DescriptiveMetadataWriteTargetResolver`. The choice
//! lives in the shared preferences (`swift_defaults`), so both apps follow the same setting:
//!
//! | Preset | RAW | C2PA-signed | Other |
//! |---|---|---|---|
//! | `simple` | sidecar | embedded | embedded |
//! | `professional` (default) | sidecar | sidecar | embedded |
//! | `custom` | `metadataWriteModeRaw` | `metadataWriteModeC2PA` | `metadataWriteModeNonC2PA` |
//!
//! RAW files are never embedded into: any embedding mode becomes a sidecar write.

use std::path::Path;

pub const PRESET_KEY: &str = "metadataWritePreset";
pub const MODE_NON_C2PA_KEY: &str = "metadataWriteModeNonC2PA";
pub const MODE_C2PA_KEY: &str = "metadataWriteModeC2PA";
pub const MODE_RAW_KEY: &str = "metadataWriteModeRaw";
/// The legacy single mode, read as a fallback by the custom preset.
pub const LEGACY_MODE_KEY: &str = "metadataWriteMode";

/// SwiftUI `MetadataWritePreset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritePreset {
    Simple,
    Professional,
    Custom,
}

impl WritePreset {
    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw {
            "simple" => Some(Self::Simple),
            "professional" => Some(Self::Professional),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// SwiftUI `MetadataWriteMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    /// Save to the photo's `.photo_metadata` sidecar only, marked as pending.
    HistoryOnly,
    WriteToFile,
    WriteToXmpSidecar,
    WriteToFileAndXmpSidecar,
}

impl WriteMode {
    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw {
            "historyOnly" => Some(Self::HistoryOnly),
            "writeToFile" => Some(Self::WriteToFile),
            "writeToXMPSidecar" => Some(Self::WriteToXmpSidecar),
            "writeToFileAndXMPSidecar" => Some(Self::WriteToFileAndXmpSidecar),
            _ => None,
        }
    }

    #[allow(dead_code)] // For a settings UI over the shared preference.
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::HistoryOnly => "historyOnly",
            Self::WriteToFile => "writeToFile",
            Self::WriteToXmpSidecar => "writeToXMPSidecar",
            Self::WriteToFileAndXmpSidecar => "writeToFileAndXMPSidecar",
        }
    }

    pub fn writes_embedded(self) -> bool {
        matches!(self, Self::WriteToFile | Self::WriteToFileAndXmpSidecar)
    }
}

/// Where one photo's save physically goes (SwiftUI `DescriptiveMetadataWriteTarget`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteTarget {
    HistoryOnly,
    Embedded,
    XmpSidecar,
    EmbeddedAndXmpSidecar,
}

impl WriteTarget {
    pub fn writes_embedded(self) -> bool {
        matches!(self, Self::Embedded | Self::EmbeddedAndXmpSidecar)
    }

    pub fn writes_sidecar(self) -> bool {
        matches!(self, Self::XmpSidecar | Self::EmbeddedAndXmpSidecar)
    }
}

/// The preference values the policy reads, by key. Production reads the shared SwiftUI defaults;
/// tests pass a map.
pub trait PolicyPrefs {
    fn string(&self, key: &str) -> Option<String>;
    /// Whether the key is set at all (SwiftUI's `object(forKey:) != nil`).
    fn has(&self, key: &str) -> bool {
        self.string(key).is_some()
    }
}

impl PolicyPrefs for crate::swift_defaults::SwiftDefaults {
    fn string(&self, key: &str) -> Option<String> {
        crate::swift_defaults::SwiftDefaults::string(self, key)
    }

    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
}

impl PolicyPrefs for std::collections::HashMap<&str, &str> {
    fn string(&self, key: &str) -> Option<String> {
        self.get(key).map(|v| v.to_string())
    }
}

/// The effective write mode for one file (SwiftUI `MetadataWriteMode.current(forC2PA:isRaw:)`).
pub fn mode_for(prefs: &impl PolicyPrefs, has_c2pa: bool, is_raw: bool) -> WriteMode {
    let preset = prefs
        .string(PRESET_KEY)
        .and_then(|raw| WritePreset::from_raw(&raw))
        .unwrap_or(WritePreset::Professional);
    match preset {
        // Simple embeds everything (C2PA credentials are knowingly invalidated) except RAW.
        WritePreset::Simple if is_raw => WriteMode::WriteToXmpSidecar,
        WritePreset::Simple => WriteMode::WriteToFile,
        // Photo Mechanic semantics, with C2PA treated like RAW so the credential survives.
        WritePreset::Professional if is_raw || has_c2pa => WriteMode::WriteToXmpSidecar,
        WritePreset::Professional => WriteMode::WriteToFile,
        WritePreset::Custom if is_raw => {
            let configured = configured_mode(prefs, MODE_RAW_KEY, WriteMode::WriteToXmpSidecar);
            if configured.writes_embedded() {
                WriteMode::WriteToXmpSidecar
            } else {
                configured
            }
        }
        WritePreset::Custom if has_c2pa => {
            if prefs.has(MODE_C2PA_KEY) {
                return configured_mode(prefs, MODE_C2PA_KEY, WriteMode::WriteToXmpSidecar);
            }
            // Legacy fallback: never let a C2PA file resolve to a file-writing mode.
            let legacy = configured_mode(prefs, LEGACY_MODE_KEY, WriteMode::WriteToXmpSidecar);
            if legacy.writes_embedded() {
                WriteMode::WriteToXmpSidecar
            } else {
                legacy
            }
        }
        WritePreset::Custom => prefs
            .string(MODE_NON_C2PA_KEY)
            .or_else(|| prefs.string(LEGACY_MODE_KEY))
            .and_then(|raw| WriteMode::from_raw(&raw))
            .unwrap_or(WriteMode::WriteToFile),
    }
}

fn configured_mode(prefs: &impl PolicyPrefs, key: &str, fallback: WriteMode) -> WriteMode {
    prefs
        .string(key)
        .and_then(|raw| WriteMode::from_raw(&raw))
        .unwrap_or(fallback)
}

/// The physical target for `mode` (SwiftUI `DescriptiveMetadataWriteTargetResolver`): a RAW
/// is never embedded into, so any embedding mode becomes one sidecar write.
pub fn target_for(path: &Path, mode: WriteMode) -> WriteTarget {
    let is_raw = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(crate::sidecar_ownership::is_raw_file_name);
    match mode {
        WriteMode::HistoryOnly => WriteTarget::HistoryOnly,
        _ if is_raw => WriteTarget::XmpSidecar,
        WriteMode::WriteToFile => WriteTarget::Embedded,
        WriteMode::WriteToXmpSidecar => WriteTarget::XmpSidecar,
        WriteMode::WriteToFileAndXmpSidecar => WriteTarget::EmbeddedAndXmpSidecar,
    }
}

/// The write target for `path` under the user's current shared preferences.
pub fn current_target(path: &Path, has_c2pa: bool) -> WriteTarget {
    let is_raw = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(crate::sidecar_ownership::is_raw_file_name);
    #[cfg(not(test))]
    let mode = mode_for(crate::swift_defaults::shared(), has_c2pa, is_raw);
    // Tests never read the user's real preferences: defaults (Professional) unless a test sets
    // its own with `with_test_prefs`.
    #[cfg(test)]
    let mode = TEST_PREFS.with(|p| mode_for(&*p.borrow(), has_c2pa, is_raw));
    target_for(path, mode)
}

#[cfg(test)]
thread_local! {
    static TEST_PREFS: std::cell::RefCell<std::collections::HashMap<&'static str, &'static str>> =
        Default::default();
}

/// Runs `f` with these write-policy preferences on this thread.
#[cfg(test)]
pub fn with_test_prefs<R>(pairs: &[(&'static str, &'static str)], f: impl FnOnce() -> R) -> R {
    let previous = TEST_PREFS.with(|p| p.replace(pairs.iter().copied().collect()));
    let result = f();
    TEST_PREFS.with(|p| p.replace(previous));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn prefs(pairs: &[(&'static str, &'static str)]) -> HashMap<&'static str, &'static str> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn presets_resolve_like_swiftui() {
        use WriteMode::*;
        let none = prefs(&[]);
        // Professional is the default.
        assert_eq!(mode_for(&none, false, false), WriteToFile);
        assert_eq!(mode_for(&none, true, false), WriteToXmpSidecar);
        assert_eq!(mode_for(&none, false, true), WriteToXmpSidecar);

        let simple = prefs(&[(PRESET_KEY, "simple")]);
        assert_eq!(mode_for(&simple, true, false), WriteToFile);
        assert_eq!(mode_for(&simple, false, true), WriteToXmpSidecar);

        let custom = prefs(&[
            (PRESET_KEY, "custom"),
            (MODE_NON_C2PA_KEY, "historyOnly"),
            (MODE_C2PA_KEY, "historyOnly"),
            (MODE_RAW_KEY, "writeToFileAndXMPSidecar"),
        ]);
        assert_eq!(mode_for(&custom, false, false), HistoryOnly);
        assert_eq!(mode_for(&custom, true, false), HistoryOnly);
        // RAW never resolves to an embedding mode.
        assert_eq!(mode_for(&custom, false, true), WriteToXmpSidecar);

        // The legacy single mode is the fallback, but never embeds into a C2PA file.
        let legacy = prefs(&[(PRESET_KEY, "custom"), (LEGACY_MODE_KEY, "writeToFile")]);
        assert_eq!(mode_for(&legacy, false, false), WriteToFile);
        assert_eq!(mode_for(&legacy, true, false), WriteToXmpSidecar);
        let dual = prefs(&[(PRESET_KEY, "custom"), (MODE_NON_C2PA_KEY, "writeToFileAndXMPSidecar")]);
        assert_eq!(mode_for(&dual, false, false), WriteToFileAndXmpSidecar);
    }

    #[test]
    fn raw_files_are_never_embedded_into() {
        let raw = Path::new("/x/IMG_1.CR3");
        let jpg = Path::new("/x/IMG_1.JPG");
        assert_eq!(target_for(raw, WriteMode::WriteToFile), WriteTarget::XmpSidecar);
        assert_eq!(
            target_for(raw, WriteMode::WriteToFileAndXmpSidecar),
            WriteTarget::XmpSidecar
        );
        assert_eq!(target_for(raw, WriteMode::HistoryOnly), WriteTarget::HistoryOnly);
        assert_eq!(
            target_for(jpg, WriteMode::WriteToFileAndXmpSidecar),
            WriteTarget::EmbeddedAndXmpSidecar
        );
    }
}
