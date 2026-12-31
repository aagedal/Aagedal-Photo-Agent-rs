//! Export and import preferences shared with SwiftUI (docs/parity/gap-data-compat.md §2.4
//! U7/U8, D22).
//!
//! SwiftUI keeps one flat set of export settings (`exportFormatSDR`, `exportQualitySDR`, …) and
//! the last-used import options (`importVerificationMode`, `importSkipPreviouslyImported`, …).
//! Rust has a list of export presets and an ingest config, so:
//! - the export keys appear as an export preset named [`DEFAULTS_PRESET_NAME`], refreshed from
//!   SwiftUI whenever presets load and written back when that preset is saved; Rust-only fields
//!   (filename pattern, watermark, metadata policy, …) stay in `export_presets.json`;
//! - the import keys seed the default ingest config, and the options of each ingest are written
//!   back, like SwiftUI remembering the last-used options.
//!
//! Values Rust can't express (HEIC, TIFF compression, conflict policy, file-type filter, the
//! HDR format family) are left untouched in SwiftUI.

use std::path::PathBuf;
use std::sync::Mutex;

use crate::export::{
    ExportBitDepth, ExportColorSpace, ExportEditVersionsMode, ExportFormat, ExportLocationMode,
    ExportPreset,
};
use crate::ingest::IngestConfig;
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};
use crate::swift_settings::{
    self, ExportColorGamut, ExportFormatSdr, ExportResolutionLimit, ImportAutoDraftMode,
    ImportDateFolderGrouping, SwiftRawEnum, keys,
};

/// Name of the export preset that mirrors SwiftUI's export settings.
pub const DEFAULTS_PRESET_NAME: &str = "Photo Agent defaults";

const EXPORT_SPECIFIC_FOLDER_BOOKMARK: &str = "exportSpecificFolderBookmark";
const IMPORT_DESTINATION_BOOKMARK: &str = "importDestinationBookmark";

/// One field group of a Rust value mapped to a SwiftUI key.
struct Field<T> {
    key: &'static str,
    /// SwiftUI's value when the key is absent (`None`: leave the Rust value alone).
    swift_default: fn() -> Option<DefaultsValue>,
    /// Applies a SwiftUI value; false when Rust can't express it.
    apply: fn(&DefaultsValue, &mut T) -> bool,
    /// The SwiftUI value for the Rust value (`None`: not expressible, or read-only key).
    to_raw: fn(&T, Option<&DefaultsValue>) -> Option<DefaultsValue>,
}

fn string(v: &DefaultsValue) -> Option<&str> {
    match v {
        DefaultsValue::String(s) => Some(s),
        _ => None,
    }
}

fn boolean(v: &DefaultsValue) -> Option<bool> {
    match v {
        DefaultsValue::Bool(b) => Some(*b),
        DefaultsValue::Int(i) => Some(*i != 0),
        _ => None,
    }
}

fn raw_str(s: &str) -> Option<DefaultsValue> {
    Some(DefaultsValue::String(s.to_string()))
}

fn bookmark(v: &DefaultsValue) -> Option<PathBuf> {
    match v {
        DefaultsValue::Data(d) => crate::swift_codable::bookmark_path(&d.bytes),
        _ => None,
    }
}

fn none() -> Option<DefaultsValue> {
    None
}

/// Applies SwiftUI's values (or its defaults for absent keys) to `target`.
fn overlay<T>(fields: &[Field<T>], defaults: &SwiftDefaults, target: &mut T) {
    for field in fields {
        if let Some(value) = defaults.get(field.key).or_else(field.swift_default) {
            (field.apply)(&value, target);
        }
    }
}

/// Writes the fields that differ between `previous` and `new` (user changes in Rust).
fn write_changed<T>(fields: &[Field<T>], defaults: &SwiftDefaults, previous: &T, new: &T) {
    for field in fields {
        let current = defaults.get(field.key);
        let Some(desired) = (field.to_raw)(new, current.as_ref()) else {
            continue;
        };
        if (field.to_raw)(previous, current.as_ref()).as_ref() == Some(&desired)
            || current.as_ref() == Some(&desired)
        {
            continue;
        }
        if let Err(err) = defaults.set(field.key, Some(desired)) {
            eprintln!(
                "Could not write {} to Photo Agent (SwiftUI) preferences: {err:#}",
                field.key
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Export (U7)
// ---------------------------------------------------------------------------

fn export_fields() -> Vec<Field<ExportPreset>> {
    vec![
        Field {
            key: keys::EXPORT_FORMAT_SDR,
            swift_default: || raw_str(ExportFormatSdr::DEFAULT.raw()),
            apply: |v, p| {
                let format = match string(v).and_then(ExportFormatSdr::from_raw) {
                    Some(ExportFormatSdr::Jpeg) => ExportFormat::Jpeg,
                    Some(ExportFormatSdr::Png) => ExportFormat::Png,
                    Some(ExportFormatSdr::Tiff) => ExportFormat::Tiff,
                    Some(ExportFormatSdr::Avif | ExportFormatSdr::AvifFfmpeg) => ExportFormat::Avif,
                    Some(ExportFormatSdr::Jxl) => ExportFormat::Jxl,
                    Some(ExportFormatSdr::Heic) | None => return false,
                };
                p.format = format;
                p.bit_depth = ExportBitDepth::Bit8;
                true
            },
            to_raw: |p, current| {
                let raw = match p.format {
                    ExportFormat::Jpeg => ExportFormatSdr::Jpeg,
                    ExportFormat::Png => ExportFormatSdr::Png,
                    ExportFormat::Tiff => ExportFormatSdr::Tiff,
                    // Keep SwiftUI's AVIF encoder choice.
                    ExportFormat::Avif => match current.and_then(string) {
                        Some("avifFFmpeg") => ExportFormatSdr::AvifFfmpeg,
                        _ => ExportFormatSdr::Avif,
                    },
                    ExportFormat::Jxl => ExportFormatSdr::Jxl,
                };
                raw_str(raw.raw())
            },
        },
        Field {
            key: keys::EXPORT_QUALITY_SDR,
            swift_default: || Some(DefaultsValue::Float(0.92)),
            apply: |v, p| {
                let q = match v {
                    DefaultsValue::Float(f) => *f,
                    DefaultsValue::Int(i) => *i as f64,
                    _ => return false,
                };
                p.jpeg_quality = (q * 100.0).round().clamp(60.0, 100.0) as u8;
                true
            },
            to_raw: |p, _| Some(DefaultsValue::Float(p.jpeg_quality as f64 / 100.0)),
        },
        Field {
            key: keys::EXPORT_RESOLUTION_LIMIT,
            swift_default: || raw_str(ExportResolutionLimit::DEFAULT.raw()),
            apply: |v, p| {
                string(v)
                    .and_then(ExportResolutionLimit::from_raw)
                    .map(|limit| p.max_long_edge = limit.pixels())
                    .is_some()
            },
            to_raw: |p, _| raw_str(ExportResolutionLimit::from_pixels(p.max_long_edge).raw()),
        },
        Field {
            key: keys::EXPORT_COLOR_GAMUT_SDR,
            swift_default: || raw_str(ExportColorGamut::DEFAULT.raw()),
            apply: |v, p| {
                let Some(gamut) = string(v).and_then(ExportColorGamut::from_raw) else {
                    return false;
                };
                p.color_space = match gamut {
                    ExportColorGamut::Srgb => ExportColorSpace::Srgb,
                    ExportColorGamut::DisplayP3 => ExportColorSpace::DisplayP3,
                    ExportColorGamut::Rec2020 => ExportColorSpace::Rec2020,
                    ExportColorGamut::AdobeRgb => ExportColorSpace::AdobeRgb,
                };
                true
            },
            to_raw: |p, _| {
                let gamut = match p.color_space {
                    ExportColorSpace::Srgb => ExportColorGamut::Srgb,
                    ExportColorSpace::DisplayP3 => ExportColorGamut::DisplayP3,
                    ExportColorSpace::Rec2020 => ExportColorGamut::Rec2020,
                    ExportColorSpace::AdobeRgb => ExportColorGamut::AdobeRgb,
                };
                raw_str(gamut.raw())
            },
        },
        Field {
            key: keys::EXPORT_EDIT_VERSIONS_MODE,
            swift_default: || raw_str("allVersions"),
            apply: |v, p| {
                p.edit_versions_mode = match string(v) {
                    Some("allVersions") => ExportEditVersionsMode::AllVersions,
                    Some("mainOnly") => ExportEditVersionsMode::MainOnly,
                    _ => return false,
                };
                true
            },
            to_raw: |p, _| {
                raw_str(match p.edit_versions_mode {
                    ExportEditVersionsMode::AllVersions => "allVersions",
                    ExportEditVersionsMode::MainOnly => "mainOnly",
                })
            },
        },
        Field {
            key: keys::EXPORT_LOCATION_MODE,
            swift_default: || raw_str(swift_settings::ExportLocationMode::DEFAULT.raw()),
            apply: |v, p| {
                use swift_settings::ExportLocationMode as Swift;
                let Some(mode) = string(v).and_then(Swift::from_raw) else {
                    return false;
                };
                p.location_mode = match mode {
                    Swift::AskOnSave => ExportLocationMode::AskEachTime,
                    Swift::SpecificFolder => ExportLocationMode::SpecificFolder,
                    Swift::SameAsOriginal => ExportLocationMode::BesideOriginals,
                    Swift::CustomSubfolder => ExportLocationMode::CustomSubfolder,
                    Swift::FormatSubfolder => ExportLocationMode::FormatSubfolder,
                };
                true
            },
            to_raw: |p, _| {
                use swift_settings::ExportLocationMode as Swift;
                let mode = match p.location_mode {
                    ExportLocationMode::AskEachTime => Swift::AskOnSave,
                    ExportLocationMode::SpecificFolder => Swift::SpecificFolder,
                    ExportLocationMode::BesideOriginals => Swift::SameAsOriginal,
                    ExportLocationMode::CustomSubfolder => Swift::CustomSubfolder,
                    ExportLocationMode::FormatSubfolder => Swift::FormatSubfolder,
                };
                raw_str(mode.raw())
            },
        },
        Field {
            key: keys::EXPORT_CUSTOM_SUBFOLDER_NAME,
            swift_default: || raw_str("Exports"),
            apply: |v, p| {
                string(v)
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| p.custom_subfolder_name = s.to_string())
                    .is_some()
            },
            to_raw: |p, _| raw_str(&p.custom_subfolder_name),
        },
        Field {
            // Read-only: writing needs a SwiftUI security-scoped bookmark.
            key: EXPORT_SPECIFIC_FOLDER_BOOKMARK,
            swift_default: none,
            apply: |v, p| {
                bookmark(v)
                    .map(|path| p.specific_folder_path = Some(path))
                    .is_some()
            },
            to_raw: |_, _| None,
        },
    ]
}

/// The SwiftUI export settings as an export preset built on `base` (Rust-only fields kept).
pub fn export_preset_from_swift(defaults: &SwiftDefaults, base: &ExportPreset) -> ExportPreset {
    let mut preset = base.clone();
    preset.name = DEFAULTS_PRESET_NAME.to_string();
    overlay(&export_fields(), defaults, &mut preset);
    preset
}

/// True when SwiftUI's preferences exist on this machine, so the defaults preset is meaningful.
fn swift_app_in_use(defaults: &SwiftDefaults) -> bool {
    crate::app_paths::swift_app_support_dir().is_dir()
        || export_fields()
            .iter()
            .any(|f| defaults.get(f.key).is_some())
}

/// Refreshes (or adds, first in the list) the [`DEFAULTS_PRESET_NAME`] preset from SwiftUI.
pub fn sync_export_presets_with(
    defaults: &SwiftDefaults,
    presets: &mut Vec<ExportPreset>,
) -> Option<ExportPreset> {
    let existing: Vec<usize> = presets
        .iter()
        .enumerate()
        .filter(|(_, p)| p.name == DEFAULTS_PRESET_NAME)
        .map(|(i, _)| i)
        .collect();
    if existing.is_empty() && !swift_app_in_use(defaults) {
        return None;
    }
    // A preset saved again under the same name supersedes older copies; keep the newest in
    // the first copy's position.
    let base = existing
        .last()
        .map(|&i| presets[i].clone())
        .unwrap_or_else(|| presets.first().cloned().unwrap_or_default());
    let preset = export_preset_from_swift(defaults, &base);
    match existing.first() {
        Some(&first) => {
            for &i in existing.iter().skip(1).rev() {
                presets.remove(i);
            }
            presets[first] = preset.clone();
        }
        None => presets.insert(0, preset.clone()),
    }
    Some(preset)
}

/// Writes the user's changes to the defaults preset (`previous` → `preset`) to SwiftUI.
pub fn write_export_preset_with(
    defaults: &SwiftDefaults,
    previous: &ExportPreset,
    preset: &ExportPreset,
) {
    write_changed(&export_fields(), defaults, previous, preset);
}

static LAST_EXPORT_DEFAULTS: Mutex<Option<ExportPreset>> = Mutex::new(None);

/// Called after export presets load.
pub fn sync_export_presets(presets: &mut Vec<ExportPreset>) {
    let synced = sync_export_presets_with(swift_settings::bridge().defaults, presets);
    *LAST_EXPORT_DEFAULTS
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = synced;
}

/// Called before export presets are saved.
pub fn write_export_presets(presets: &[ExportPreset]) {
    let Some(preset) = presets
        .iter()
        .rev()
        .find(|p| p.name == DEFAULTS_PRESET_NAME)
    else {
        return;
    };
    let defaults = swift_settings::bridge().defaults;
    let mut last = LAST_EXPORT_DEFAULTS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let previous = last
        .take()
        .unwrap_or_else(|| export_preset_from_swift(defaults, preset));
    write_export_preset_with(defaults, &previous, preset);
    *last = Some(preset.clone());
}

// ---------------------------------------------------------------------------
// Import (U8)
// ---------------------------------------------------------------------------

/// Subfolder patterns equivalent to SwiftUI's folder options.
const TODAY_FOLDER: &str = "{date:YYYY-MM-DD}";
const CAPTURE_DATE_FOLDER: &str = "{dateCaptured:YYYY-MM-DD}";
const CAPTURE_YEAR_FOLDER: &str = "{dateCaptured:YYYY}/{dateCaptured:YYYY-MM-DD}";
const CAPTURE_MONTH_FOLDER: &str =
    "{dateCaptured:YYYY}/{dateCaptured:MM}/{dateCaptured:YYYY-MM-DD}";

/// SwiftUI's date-folder options (`importSortByDate`, `importDateFolderGrouping`) as a Rust
/// subfolder pattern. Without sorting by date, SwiftUI imports into a folder named after
/// today's date (`ImportConfiguration.destinationFolderName`); with it, into capture-date
/// folders. `importCreateSubFolders` is the separate RAW/JPEG split
/// ([`IngestConfig::separate_raw_jpeg_subfolders`]), not a date folder.
pub fn subfolder_pattern_for(sort_by_date: bool, grouping: ImportDateFolderGrouping) -> &'static str {
    match (sort_by_date, grouping) {
        (true, ImportDateFolderGrouping::None) => CAPTURE_DATE_FOLDER,
        (true, ImportDateFolderGrouping::Year) => CAPTURE_YEAR_FOLDER,
        (true, ImportDateFolderGrouping::Month) => CAPTURE_MONTH_FOLDER,
        (false, _) => TODAY_FOLDER,
    }
}

/// The SwiftUI date-folder options for a Rust pattern, when it is one of the equivalent
/// patterns. Others (including no subfolder) can't be expressed in SwiftUI.
fn folder_options_for(pattern: &str) -> Option<(bool, Option<ImportDateFolderGrouping>)> {
    Some(match pattern.trim() {
        TODAY_FOLDER => (false, None),
        CAPTURE_DATE_FOLDER => (true, Some(ImportDateFolderGrouping::None)),
        CAPTURE_YEAR_FOLDER => (true, Some(ImportDateFolderGrouping::Year)),
        CAPTURE_MONTH_FOLDER => (true, Some(ImportDateFolderGrouping::Month)),
        _ => return None,
    })
}

/// The iCloud-synced last-used import options that the ingest drawer writes back to SwiftUI,
/// for the drawer's sync note.
pub const REMEMBERED_IMPORT_KEYS: &[&str] = &[
    keys::IMPORT_VERIFICATION_MODE,
    keys::IMPORT_SKIP_PREVIOUSLY_IMPORTED,
    keys::IMPORT_CREATE_SUB_FOLDERS,
    keys::IMPORT_AUTO_FACE_SCAN,
    keys::IMPORT_AUTO_DRAFT_MODE,
    keys::IMPORT_SORT_BY_DATE,
    keys::IMPORT_DATE_FOLDER_GROUPING,
    keys::IMPORT_GROUP_BY_YEAR,
    keys::IMPORT_PROCESS_VARIABLES,
];

fn import_fields() -> Vec<Field<IngestConfig>> {
    vec![
        Field {
            key: keys::IMPORT_VERIFICATION_MODE,
            swift_default: none,
            apply: |v, c| match string(v) {
                Some("on") => {
                    c.verify_checksum = true;
                    true
                }
                Some("off") => {
                    c.verify_checksum = false;
                    true
                }
                _ => false,
            },
            to_raw: |c, _| raw_str(if c.verify_checksum { "on" } else { "off" }),
        },
        Field {
            key: keys::IMPORT_SKIP_PREVIOUSLY_IMPORTED,
            swift_default: none,
            apply: |v, c| boolean(v).map(|b| c.skip_duplicates = b).is_some(),
            to_raw: |c, _| Some(DefaultsValue::Bool(c.skip_duplicates)),
        },
        Field {
            // "Create RAW and JPEG sub-folders".
            key: keys::IMPORT_CREATE_SUB_FOLDERS,
            swift_default: none,
            apply: |v, c| boolean(v).map(|b| c.separate_raw_jpeg_subfolders = b).is_some(),
            to_raw: |c, _| Some(DefaultsValue::Bool(c.separate_raw_jpeg_subfolders)),
        },
        Field {
            key: keys::IMPORT_AUTO_FACE_SCAN,
            swift_default: none,
            apply: |v, c| boolean(v).map(|b| c.scan_faces_after_import = b).is_some(),
            to_raw: |c, _| Some(DefaultsValue::Bool(c.scan_faces_after_import)),
        },
        Field {
            key: keys::IMPORT_AUTO_DRAFT_MODE,
            swift_default: none,
            apply: |v, c| {
                string(v)
                    .and_then(ImportAutoDraftMode::from_raw)
                    .map(|m| c.auto_draft_after_import = m != ImportAutoDraftMode::Off)
                    .is_some()
            },
            to_raw: |c, current| {
                let current = current
                    .and_then(string)
                    .and_then(ImportAutoDraftMode::from_raw);
                let mode = match (c.auto_draft_after_import, current) {
                    (false, _) => ImportAutoDraftMode::Off,
                    // Keep SwiftUI's Fast/Advanced choice.
                    (true, Some(m)) if m != ImportAutoDraftMode::Off => m,
                    (true, _) => ImportAutoDraftMode::Fast,
                };
                raw_str(mode.raw())
            },
        },
        Field {
            // Read-only: writing needs a SwiftUI security-scoped bookmark.
            key: IMPORT_DESTINATION_BOOKMARK,
            swift_default: none,
            apply: |v, c| {
                bookmark(v)
                    .filter(|p| p.is_dir())
                    .map(|p| c.dest_root = p)
                    .is_some()
            },
            to_raw: |_, _| None,
        },
    ]
}

fn swift_folder_options(defaults: &SwiftDefaults) -> (bool, ImportDateFolderGrouping) {
    let sort = defaults.bool(keys::IMPORT_SORT_BY_DATE).unwrap_or(false);
    let grouping = defaults
        .string(keys::IMPORT_DATE_FOLDER_GROUPING)
        .and_then(|r| ImportDateFolderGrouping::from_raw(&r))
        .unwrap_or_else(|| {
            // Legacy toggle, as in SwiftUI's ImportViewModel.
            if defaults.bool(keys::IMPORT_GROUP_BY_YEAR).unwrap_or(false) {
                ImportDateFolderGrouping::Year
            } else {
                ImportDateFolderGrouping::None
            }
        });
    (sort, grouping)
}

/// Applies SwiftUI's last-used import options to a fresh ingest config.
pub fn apply_import_defaults_with(defaults: &SwiftDefaults, config: &mut IngestConfig) {
    overlay(&import_fields(), defaults, config);
    let folder_keys = [
        keys::IMPORT_SORT_BY_DATE,
        keys::IMPORT_DATE_FOLDER_GROUPING,
        keys::IMPORT_GROUP_BY_YEAR,
    ];
    if folder_keys.iter().any(|k| defaults.get(k).is_some()) {
        let (sort, grouping) = swift_folder_options(defaults);
        config.subfolder_pattern = subfolder_pattern_for(sort, grouping).to_string();
    }
}

/// Writes the options the user changed (`previous` → `config`) as SwiftUI's last-used options.
pub fn write_import_options_with(
    defaults: &SwiftDefaults,
    previous: &IngestConfig,
    config: &IngestConfig,
) {
    write_changed(&import_fields(), defaults, previous, config);
    if previous.subfolder_pattern.trim() == config.subfolder_pattern.trim() {
        return;
    }
    let Some((sort, grouping)) = folder_options_for(&config.subfolder_pattern) else {
        return; // a custom Rust pattern SwiftUI can't express
    };
    let mut writes = vec![(keys::IMPORT_SORT_BY_DATE, DefaultsValue::Bool(sort))];
    if let Some(grouping) = grouping {
        writes.push((
            keys::IMPORT_DATE_FOLDER_GROUPING,
            DefaultsValue::String(grouping.raw().into()),
        ));
        writes.push((
            keys::IMPORT_GROUP_BY_YEAR,
            DefaultsValue::Bool(grouping == ImportDateFolderGrouping::Year),
        ));
    }
    for (key, value) in writes {
        if defaults.get(key).as_ref() != Some(&value)
            && let Err(err) = defaults.set(key, Some(value))
        {
            eprintln!("Could not write {key} to Photo Agent (SwiftUI) preferences: {err:#}");
        }
    }
}

static LAST_IMPORT_OPTIONS: Mutex<Option<IngestConfig>> = Mutex::new(None);

/// Called when the app builds its default ingest config.
pub fn apply_import_defaults(config: &mut IngestConfig) {
    apply_import_defaults_with(swift_settings::bridge().defaults, config);
    *LAST_IMPORT_OPTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(config.clone());
}

/// Called when an ingest starts, like SwiftUI persisting its import options.
pub fn remember_import_options(config: &IngestConfig) {
    let mut last = LAST_IMPORT_OPTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let previous = last.take().unwrap_or_default();
    write_import_options_with(swift_settings::bridge().defaults, &previous, config);
    *last = Some(config.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_defaults() -> (PathBuf, SwiftDefaults) {
        let dir = std::env::temp_dir().join(format!(
            "apa-transfer-prefs-{}",
            crate::swift_codable::new_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        (dir, defaults)
    }

    #[test]
    fn remembered_import_keys_cover_every_written_key() {
        let mut written: Vec<&str> = import_fields().iter().map(|f| f.key).collect();
        written.extend([
            keys::IMPORT_SORT_BY_DATE,
            keys::IMPORT_DATE_FOLDER_GROUPING,
            keys::IMPORT_GROUP_BY_YEAR,
            keys::IMPORT_PROCESS_VARIABLES,
        ]);
        for key in written.into_iter().filter(|k| crate::swift_defaults::is_synced_key(k)) {
            assert!(REMEMBERED_IMPORT_KEYS.contains(&key), "{key} has no sync note");
        }
        for key in REMEMBERED_IMPORT_KEYS {
            assert!(crate::swift_defaults::is_synced_key(key), "{key} is not synced");
        }
    }

    #[test]
    fn swift_export_settings_become_the_defaults_preset() {
        let (dir, defaults) = temp_defaults();
        defaults
            .set_string(keys::EXPORT_FORMAT_SDR, "avifFFmpeg")
            .unwrap();
        defaults.set_float(keys::EXPORT_QUALITY_SDR, 0.85).unwrap();
        defaults
            .set_string(keys::EXPORT_RESOLUTION_LIMIT, "pixels2048")
            .unwrap();
        defaults
            .set_string(keys::EXPORT_COLOR_GAMUT_SDR, "displayP3")
            .unwrap();
        defaults
            .set_string(keys::EXPORT_LOCATION_MODE, "customSubfolder")
            .unwrap();
        defaults
            .set_string(keys::EXPORT_TIFF_COMPRESSION, "zip")
            .unwrap();

        let mut presets = vec![ExportPreset {
            watermark_enabled: true,
            ..ExportPreset::default()
        }];
        let synced = sync_export_presets_with(&defaults, &mut presets).unwrap();
        assert_eq!(presets.len(), 2);
        assert_eq!(presets[0].name, DEFAULTS_PRESET_NAME);
        assert_eq!(synced.format, ExportFormat::Avif);
        assert_eq!(synced.jpeg_quality, 85);
        assert_eq!(synced.max_long_edge, Some(2048));
        assert_eq!(synced.color_space, ExportColorSpace::DisplayP3);
        assert_eq!(synced.location_mode, ExportLocationMode::CustomSubfolder);
        assert_eq!(
            synced.custom_subfolder_name, "Exports",
            "SwiftUI default for an absent key"
        );
        assert!(
            synced.watermark_enabled,
            "Rust-only fields come from the base preset"
        );

        // Saving unchanged writes nothing.
        let before = std::fs::read(dir.join("defaults.json")).unwrap();
        write_export_preset_with(&defaults, &synced, &presets[0]);
        assert_eq!(std::fs::read(dir.join("defaults.json")).unwrap(), before);

        // A user edit writes only the changed key; the AVIF encoder choice survives.
        let mut edited = synced.clone();
        edited.jpeg_quality = 70;
        write_export_preset_with(&defaults, &synced, &edited);
        assert_eq!(defaults.float(keys::EXPORT_QUALITY_SDR), Some(0.7));
        assert_eq!(
            defaults.string(keys::EXPORT_FORMAT_SDR).as_deref(),
            Some("avifFFmpeg")
        );
        assert_eq!(defaults.get(keys::EXPORT_CUSTOM_SUBFOLDER_NAME), None);
        assert_eq!(
            defaults.string(keys::EXPORT_TIFF_COMPRESSION).as_deref(),
            Some("zip")
        );

        // A second save under the same name replaces the first copy on the next sync.
        presets.push(ExportPreset {
            name: DEFAULTS_PRESET_NAME.into(),
            watermark_enabled: false,
            ..edited
        });
        sync_export_presets_with(&defaults, &mut presets);
        assert_eq!(
            presets
                .iter()
                .filter(|p| p.name == DEFAULTS_PRESET_NAME)
                .count(),
            1
        );
        assert!(!presets[0].watermark_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_defaults_preset_without_swiftui_data() {
        let (dir, defaults) = temp_defaults();
        let mut presets = vec![ExportPreset::default()];
        // The real SwiftUI app-support dir may exist on a dev machine; only check the empty
        // defaults case when it doesn't.
        if !crate::app_paths::swift_app_support_dir().is_dir() {
            assert!(sync_export_presets_with(&defaults, &mut presets).is_none());
            assert_eq!(presets.len(), 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_options_round_trip() {
        let (dir, defaults) = temp_defaults();
        defaults
            .set_string(keys::IMPORT_VERIFICATION_MODE, "off")
            .unwrap();
        defaults
            .set_bool(keys::IMPORT_SKIP_PREVIOUSLY_IMPORTED, false)
            .unwrap();
        defaults
            .set_string(keys::IMPORT_AUTO_DRAFT_MODE, "advanced")
            .unwrap();
        defaults.set_bool(keys::IMPORT_SORT_BY_DATE, true).unwrap();
        defaults.set_bool(keys::IMPORT_GROUP_BY_YEAR, true).unwrap();

        let mut config = IngestConfig::default();
        apply_import_defaults_with(&defaults, &mut config);
        assert!(!config.verify_checksum);
        assert!(!config.skip_duplicates);
        assert!(config.auto_draft_after_import);
        assert_eq!(config.subfolder_pattern, CAPTURE_YEAR_FOLDER);

        let loaded = config.clone();
        config.scan_faces_after_import = true;
        config.subfolder_pattern = CAPTURE_MONTH_FOLDER.into();
        write_import_options_with(&defaults, &loaded, &config);
        assert_eq!(defaults.bool(keys::IMPORT_AUTO_FACE_SCAN), Some(true));
        assert_eq!(
            defaults.string(keys::IMPORT_AUTO_DRAFT_MODE).as_deref(),
            Some("advanced")
        );
        assert_eq!(
            defaults
                .string(keys::IMPORT_DATE_FOLDER_GROUPING)
                .as_deref(),
            Some("month")
        );
        assert_eq!(defaults.bool(keys::IMPORT_GROUP_BY_YEAR), Some(false));
        assert_eq!(
            defaults.get(keys::IMPORT_VERIFICATION_MODE),
            Some(DefaultsValue::String("off".into()))
        );

        // A custom pattern stays Rust-only.
        let before = defaults.get(keys::IMPORT_SORT_BY_DATE);
        let mut custom = config.clone();
        custom.subfolder_pattern = "{event}".into();
        write_import_options_with(&defaults, &config, &custom);
        assert_eq!(defaults.get(keys::IMPORT_SORT_BY_DATE), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Read-only check against this machine's real SwiftUI preferences:
    /// `APA_REAL_DEFAULTS=1 cargo test --bin aagedal-photo-agent -- --ignored real_transfer`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn real_transfer_prefs_decode() {
        if std::env::var_os("APA_REAL_DEFAULTS").is_none() {
            return;
        }
        let defaults = SwiftDefaults::cf_domain(crate::app_paths::BUNDLE_ID);
        let preset = export_preset_from_swift(&defaults, &ExportPreset::default());
        println!(
            "export: {:?} q={} limit={:?} gamut={:?} location={:?} subfolder={:?} specific folder resolved={}",
            preset.format,
            preset.jpeg_quality,
            preset.max_long_edge,
            preset.color_space,
            preset.location_mode,
            preset.custom_subfolder_name,
            preset.specific_folder_path.is_some(),
        );
        let mut config = IngestConfig::default();
        let default_root = config.dest_root.clone();
        apply_import_defaults_with(&defaults, &mut config);
        println!(
            "import: verify={} skip={} faces={} draft={} pattern={:?} destination from bookmark={}",
            config.verify_checksum,
            config.skip_duplicates,
            config.scan_faces_after_import,
            config.auto_draft_after_import,
            config.subfolder_pattern,
            config.dest_root != default_root,
        );
    }

    #[test]
    fn folder_patterns_match_swift_options() {
        // Without sorting by date SwiftUI imports into a folder named after today.
        assert_eq!(subfolder_pattern_for(false, ImportDateFolderGrouping::Year), TODAY_FOLDER);
        assert_eq!(
            IngestConfig::default().subfolder_pattern,
            TODAY_FOLDER,
            "Rust and SwiftUI defaults agree"
        );
        assert_eq!(folder_options_for(TODAY_FOLDER), Some((false, None)));
        assert_eq!(folder_options_for(""), None, "SwiftUI always imports into a subfolder");
        for grouping in [ImportDateFolderGrouping::None, ImportDateFolderGrouping::Month] {
            let pattern = subfolder_pattern_for(true, grouping);
            assert_eq!(folder_options_for(pattern), Some((true, Some(grouping))));
        }
    }

    /// SwiftUI's "Create RAW and JPEG sub-folders" (`importCreateSubFolders`) is the RAW/JPEG
    /// split, independent of the date folders. Real preferences (2026-12-31) had it off with
    /// date sorting on, and a Rust import used to turn it on.
    #[test]
    fn create_sub_folders_is_the_raw_jpeg_split() {
        let (dir, defaults) = temp_defaults();
        defaults.set_bool(keys::IMPORT_CREATE_SUB_FOLDERS, false).unwrap();
        defaults.set_bool(keys::IMPORT_SORT_BY_DATE, true).unwrap();
        defaults.set_string(keys::IMPORT_DATE_FOLDER_GROUPING, "year").unwrap();
        let mut config = IngestConfig::default();
        config.separate_raw_jpeg_subfolders = true;
        apply_import_defaults_with(&defaults, &mut config);
        assert!(!config.separate_raw_jpeg_subfolders);
        assert_eq!(config.subfolder_pattern, CAPTURE_YEAR_FOLDER);

        // Writing every option back (as after an import) keeps SwiftUI's values.
        write_import_options_with(&defaults, &IngestConfig::default(), &config);
        assert_eq!(defaults.bool(keys::IMPORT_CREATE_SUB_FOLDERS), Some(false));
        assert_eq!(defaults.bool(keys::IMPORT_SORT_BY_DATE), Some(true));

        // Turning the split on, and dropping date sorting, are separate choices.
        let loaded = config.clone();
        config.separate_raw_jpeg_subfolders = true;
        config.subfolder_pattern = TODAY_FOLDER.into();
        write_import_options_with(&defaults, &loaded, &config);
        assert_eq!(defaults.bool(keys::IMPORT_CREATE_SUB_FOLDERS), Some(true));
        assert_eq!(defaults.bool(keys::IMPORT_SORT_BY_DATE), Some(false));

        // With SwiftUI's split on and no date sorting, Rust imports into today's folder.
        let mut fresh = IngestConfig::default();
        fresh.subfolder_pattern = String::new();
        apply_import_defaults_with(&defaults, &mut fresh);
        assert!(fresh.separate_raw_jpeg_subfolders);
        assert_eq!(fresh.subfolder_pattern, TODAY_FOLDER);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
