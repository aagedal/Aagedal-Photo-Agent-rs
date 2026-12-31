//! Typed bridge to the SwiftUI app's preferences (docs/parity/gap-data-compat.md §2.4, D7).
//!
//! Built on [`crate::swift_defaults`], which reads and writes SwiftUI's `UserDefaults` domain
//! (or a JSON emulation off macOS) and already applies the iCloud-sync rule (D6): while
//! `preferences.iCloudEnabled` is on, writes to synced (P) keys go to a Rust overlay instead of
//! being silently reverted by SwiftUI's next launch. [`SwiftSettings::is_sync_shadowed`] tells
//! the UI when that is the case.
//!
//! Layers:
//! - [`keys`]: key strings from SwiftUI's `UserDefaultsKeys.swift`, with [`sync_class`].
//! - Swift enums with their raw values and SwiftUI defaults (`ThumbnailSortOrder`, …).
//! - [`SwiftSettings`]: typed getters/setters over a [`SwiftDefaults`] handle.
//! - Shared folder lists (`favoriteFolders`, `recentFolders`) and the browser session
//!   (`browserPaneSession.v1`, `lastSessionImagePath.v1`) — D20.
//! - [`WorkspaceSettings`] bindings: fields with a SwiftUI equivalent are read from SwiftUI
//!   when settings load and written back when the user changes them; Rust-only state stays in
//!   `settings.json`. See [`apply_to_workspace`] / [`write_from_workspace`].

#![allow(dead_code)] // Typed accessors for every §2.4 key; consumers land incrementally.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::swift_codable::{
    SwiftJsonFormat, file_url_from_path, new_uuid, normalize_uuid, path_from_file_url,
    to_swift_json, uuid_from_seed,
};
use crate::browser_pane_session::{MAX_PANE_COUNT, SessionSnapshot};
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};
use crate::templates::{MetadataFieldId, MetadataRequirementLevel, WorkspaceSettings};

/// SwiftUI `UserDefaultsKeys` raw strings used by this app.
pub mod keys {
    // U1 browser and session
    pub const FAVORITE_FOLDERS: &str = "favoriteFolders";
    pub const RECENT_FOLDERS: &str = "recentFolders";
    pub const BROWSER_PANE_SESSION: &str = "browserPaneSession.v1";
    pub const LAST_SESSION_IMAGE_PATH: &str = "lastSessionImagePath.v1";
    pub const THUMBNAIL_SCALE: &str = "thumbnailScale";
    pub const THUMBNAIL_SORT_ORDER: &str = "thumbnailSortOrder";
    pub const THUMBNAIL_SORT_REVERSED: &str = "thumbnailSortReversed";
    pub const BROWSER_FILE_VISIBILITY: &str = "browserFileVisibility";
    pub const SHOW_ALL_FILES_LEGACY: &str = "showAllFiles";
    pub const BROWSER_ALWAYS_SHOW_SUBFOLDERS: &str = "browserAlwaysShowSubfolders";
    pub const SHOW_ORIGINAL_THUMBNAILS: &str = "showOriginalThumbnails";
    pub const BROWSER_GRID_LAYOUT_MODE: &str = "browserGridLayoutMode";
    pub const BROWSER_COLOR_LABEL_STYLE: &str = "browserColorLabelStyle";
    pub const BROWSER_STAR_RATING_STYLE: &str = "browserStarRatingStyle";
    pub const BROWSER_SHOW_FILENAMES: &str = "browserShowFilenames";
    pub const LAST_PRIMARY_WORKSPACE_TAB: &str = "lastPrimaryWorkspaceTab";
    pub const PLANNING_VISIBLE_DAY_COUNT: &str = "planningVisibleDayCount";
    pub const TECHNICAL_METADATA_EXPANDED: &str = "technicalMetadataExpanded";
    pub const LUMINANCE_RANGE_EXPANDED: &str = "luminanceRangeExpanded";
    pub const WHATS_NEW_SEEN_RELEASE: &str = "whatsNew.seenRelease";
    // U2 develop
    pub const RAW_DECODE_PROFILE: &str = "rawDecodeProfile";
    pub const RAW_RENDER_AS_HDR: &str = "rawRenderAsHDR";
    pub const DEFAULT_EDIT_DESTINATION: &str = "defaultEditDestination";
    pub const HIDDEN_DEVELOP_SLIDERS: &str = "hiddenDevelopSliders";
    pub const DEVELOP_SECTION_ORDER: &str = "developSectionOrder";
    pub const DEVELOP_SIDEBAR_SCOPES: &str = "developSidebarScopes";
    pub const DEVELOP_SIDEBAR_SCOPE_ORDER: &str = "developSidebarScopeOrder";
    pub const ANALYSIS_SIDEBAR_SCOPES: &str = "analysisSidebarScopes";
    pub const ANALYSIS_SIDEBAR_SCOPE_ORDER: &str = "analysisSidebarScopeOrder";
    pub const SCOPES_EXPANDED: &str = "scopesExpanded";
    // U4 metadata fields
    pub const IPTC_METADATA_FIELD_ORDER: &str = "iptcMetadataFieldOrder";
    pub const HIDDEN_IPTC_METADATA_FIELDS: &str = "hiddenIPTCMetadataFields";
    pub const HIDDEN_STRUCTURED_EDITORIAL_SECTIONS: &str = "hiddenStructuredEditorialSections";
    pub const METADATA_REQUIREMENT_LEVELS: &str = "metadataRequirementLevels";
    pub const METADATA_MINIMUM_LENGTHS: &str = "metadataMinimumLengths";
    pub const MULTI_SELECT_KEYWORDS_MODE: &str = "multiSelectKeywordsMode";
    pub const MULTI_SELECT_PERSON_SHOWN_MODE: &str = "multiSelectPersonShownMode";
    pub const ADD_JOB_ID_TO_KEYWORDS: &str = "addJobIdToKeywords";
    pub const GPS_COORDINATE_DISPLAY_FORMAT: &str = "gpsCoordinateDisplayFormat";
    pub const REVERSE_GEOCODE_LANGUAGE: &str = "reverseGeocodeLanguage";
    pub const SHOW_METADATA_VARIABLE_PROVENANCE: &str = "showMetadataVariableProvenance";
    // U7 export
    pub const EXPORT_FORMAT_SDR: &str = "exportFormatSDR";
    pub const EXPORT_FORMAT_HDR: &str = "exportFormatHDR";
    pub const EXPORT_QUALITY_SDR: &str = "exportQualitySDR";
    pub const EXPORT_QUALITY_HDR: &str = "exportQualityHDR";
    pub const EXPORT_RESOLUTION_LIMIT: &str = "exportResolutionLimit";
    pub const EXPORT_COLOR_GAMUT_SDR: &str = "exportColorGamutSDR";
    pub const EXPORT_COLOR_GAMUT_HDR: &str = "exportColorGamutHDR";
    pub const EXPORT_TIFF_COMPRESSION: &str = "exportTIFFCompression";
    pub const EXPORT_EDIT_VERSIONS_MODE: &str = "exportEditVersionsMode";
    pub const EXPORT_LOCATION_MODE: &str = "exportLocationMode";
    pub const EXPORT_CUSTOM_SUBFOLDER_NAME: &str = "exportCustomSubfolderName";
    // U8 import
    pub const IMPORT_VERIFICATION_MODE: &str = "importVerificationMode";
    pub const IMPORT_BACKUP_VERIFY_AFTER_WRITE: &str = "importBackupVerifyAfterWrite";
    pub const IMPORT_FILE_TYPE_FILTER: &str = "importFileTypeFilter";
    pub const IMPORT_CONFLICT_POLICY: &str = "importConflictPolicy";
    pub const IMPORT_CREATE_SUB_FOLDERS: &str = "importCreateSubFolders";
    pub const IMPORT_SORT_BY_DATE: &str = "importSortByDate";
    pub const IMPORT_GROUP_BY_YEAR: &str = "importGroupByYear";
    pub const IMPORT_DATE_FOLDER_GROUPING: &str = "importDateFolderGrouping";
    pub const IMPORT_SKIP_PREVIOUSLY_IMPORTED: &str = "importSkipPreviouslyImported";
    pub const IMPORT_SPLIT_SHOOTS_INTO_SUBFOLDERS: &str = "importSplitShootsIntoSubfolders";
    pub const IMPORT_AUTO_DRAFT_MODE: &str = "importAutoDraftMode";
    pub const IMPORT_AUTO_FACE_SCAN: &str = "importAutoFaceScan";
    pub const IMPORT_PROCESS_VARIABLES: &str = "importProcessVariables";
    // U9 FTP
    pub const FTP_CONNECTIONS: &str = "ftpConnections";
    pub const LAST_USED_FTP_CONNECTION_ID: &str = "lastUsedFTPConnectionID";
    pub const FTP_ALWAYS_RENDER_RAW: &str = "ftpAlwaysRenderRAW";
    pub const FTP_PROCESS_VARIABLES_BEFORE_UPLOAD: &str = "ftpProcessVariablesBeforeUpload";
    // U10 C2PA
    pub const C2PA_DEFAULT_AUTHOR: &str = "c2paDefaultAuthor";
    pub const C2PA_CERTIFICATE_PATH: &str = "c2paCertificatePath";
    pub const C2PA_USE_TEST_CERTIFICATE: &str = "c2paUseTestCertificate";
    // U14 sync flags
    pub const PREFERENCES_ICLOUD_ENABLED: &str = "preferences.iCloudEnabled";
    pub const TEMPLATES_FOLDER_BOOKMARK: &str = "templatesFolderBookmark";
}

/// How SwiftUI shares a key between devices (§2.4 "Sync" column).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncClass {
    /// In `PreferencesSyncService.syncedKeys`: mirrored through iCloud KVS when sync is on.
    Portable,
    /// Device-local by design.
    Local,
    /// iCloud bookkeeping only (`preferencesSync.lastWriter`); never written by Rust.
    Cloud,
}

/// The sync class of `key`.
pub fn sync_class(key: &str) -> SyncClass {
    if crate::swift_defaults::is_synced_key(key) {
        SyncClass::Portable
    } else if key == "preferencesSync.lastWriter" {
        SyncClass::Cloud
    } else {
        SyncClass::Local
    }
}

/// Note shown in Settings next to a value that is shadowed (D6).
pub const SYNC_SHADOW_NOTE: &str = "Synced from Photo Agent (SwiftUI) via iCloud. This change applies to this app only; change it in Photo Agent, or turn off iCloud preference sync there, to share it.";

// ---------------------------------------------------------------------------
// Swift enums
// ---------------------------------------------------------------------------

/// A `String`-backed Swift enum: raw values plus SwiftUI's default.
pub trait SwiftRawEnum: Sized + Copy + PartialEq + 'static {
    const ALL: &'static [Self];
    const DEFAULT: Self;
    fn raw(self) -> &'static str;
    fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.raw() == raw)
    }
}

macro_rules! swift_enum {
    ($(#[$meta:meta])* $name:ident, default $default:ident, { $($variant:ident => $raw:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }
        impl SwiftRawEnum for $name {
            const ALL: &'static [Self] = &[$(Self::$variant),+];
            const DEFAULT: Self = Self::$default;
            fn raw(self) -> &'static str {
                match self { $(Self::$variant => $raw),+ }
            }
        }
    };
}

swift_enum!(
    /// `BrowserViewModel.SortOrder`.
    ThumbnailSortOrder, default Name, {
    Name => "Name", DateCreated => "Date Created", DateModified => "Date Modified",
    DateAdded => "Date Added", Rating => "Rating", Label => "Label", FileType => "File Type",
    Similarity => "Similarity", Manual => "Manual",
});
swift_enum!(BrowserFileVisibility, default Photos, { Photos => "photos", Media => "media", All => "all" });
swift_enum!(BrowserGridLayoutMode, default Justified, { Uniform => "uniform", Justified => "justified" });
swift_enum!(BrowserColorLabelStyle, default Bar, { Bar => "bar", Border => "border" });
swift_enum!(BrowserStarRatingStyle, default Stars, { Stars => "stars", Compact => "compact" });
swift_enum!(RawDecodeProfile, default Camera, { Camera => "camera", Linear => "linear" });
swift_enum!(
    /// `MetadataRequirementLevel` raw values in `metadataRequirementLevels`.
    RequirementLevel, default Optional, {
    Optional => "optional", WarnOnEmpty => "warnOnEmpty", Require => "require",
});
swift_enum!(MultiSelectFieldMode, default Add, { Overwrite => "overwrite", Add => "add" });
swift_enum!(ExportFormatSdr, default Jpeg, {
    Jpeg => "jpeg", Png => "png", Tiff => "tiff", Heic => "heic", Avif => "avif",
    AvifFfmpeg => "avifFFmpeg", Jxl => "jxl",
});
swift_enum!(ExportFormatHdr, default Jxl, {
    JpegGainMap => "jpegGainMap", Heic10Bit => "heic10bit", Avif10Bit => "avif10bit",
    AvifFfmpeg10Bit => "avifFFmpeg10bit", Jxl => "jxl", Tiff16Bit => "tiff16bit", Png16Bit => "png16bit",
});
swift_enum!(ExportResolutionLimit, default Original, {
    Original => "original", Pixels6000 => "pixels6000", Pixels4000 => "pixels4000",
    Pixels3000 => "pixels3000", Pixels2048 => "pixels2048", Pixels1600 => "pixels1600",
});
swift_enum!(ExportColorGamut, default Srgb, {
    Srgb => "sRGB", DisplayP3 => "displayP3", Rec2020 => "rec2020", AdobeRgb => "adobeRGB",
});
swift_enum!(ExportLocationMode, default FormatSubfolder, {
    AskOnSave => "askOnSave", SpecificFolder => "specificFolder", SameAsOriginal => "sameAsOriginal",
    CustomSubfolder => "customSubfolder", FormatSubfolder => "formatSubfolder",
});
swift_enum!(ImportFileTypeFilter, default Both, { RawOnly => "RAW Only", JpegOnly => "JPEG Only", Both => "Both" });
swift_enum!(ImportConflictPolicy, default RenameWithSuffix, {
    SkipExisting => "skipExisting", RenameWithSuffix => "renameWithSuffix", Overwrite => "overwrite",
});
swift_enum!(ImportDateFolderGrouping, default None, { None => "none", Year => "year", Month => "month" });
swift_enum!(ImportAutoDraftMode, default Off, { Off => "off", Fast => "fast", Advanced => "advanced" });

impl ExportResolutionLimit {
    /// The long-edge limit in pixels (`None` = original size).
    pub fn pixels(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::Pixels6000 => Some(6000),
            Self::Pixels4000 => Some(4000),
            Self::Pixels3000 => Some(3000),
            Self::Pixels2048 => Some(2048),
            Self::Pixels1600 => Some(1600),
        }
    }

    /// The closest preset for a long-edge limit.
    pub fn from_pixels(pixels: Option<u32>) -> Self {
        match pixels {
            None | Some(0) => Self::Original,
            Some(p) => *[
                Self::Pixels6000,
                Self::Pixels4000,
                Self::Pixels3000,
                Self::Pixels2048,
                Self::Pixels1600,
            ]
            .iter()
            .min_by_key(|v| (v.pixels().unwrap_or(0) as i64 - p as i64).abs())
            .unwrap_or(&Self::Original),
        }
    }
}

// ---------------------------------------------------------------------------
// Typed access
// ---------------------------------------------------------------------------

/// Typed view of SwiftUI's preferences.
#[derive(Clone, Copy)]
pub struct SwiftSettings<'a> {
    pub defaults: &'a SwiftDefaults,
}

/// The bridge over SwiftUI's real preferences (or the data-dir override).
pub fn bridge() -> SwiftSettings<'static> {
    SwiftSettings {
        defaults: crate::swift_defaults::shared(),
    }
}

impl<'a> SwiftSettings<'a> {
    pub fn new(defaults: &'a SwiftDefaults) -> Self {
        Self { defaults }
    }

    /// Re-reads SwiftUI's preferences (call before reading values SwiftUI may have changed).
    pub fn refresh(&self) {
        self.defaults.refresh();
    }

    pub fn has(&self, key: &str) -> bool {
        self.defaults.get(key).is_some()
    }

    /// True when Rust holds its own value for synced `key` (show [`SYNC_SHADOW_NOTE`]).
    pub fn is_sync_shadowed(&self, key: &str) -> bool {
        self.defaults.is_sync_shadowed(key)
    }

    /// True when any of `keys` is shadowed.
    pub fn any_sync_shadowed(&self, keys: &[&str]) -> bool {
        keys.iter().any(|k| self.is_sync_shadowed(k))
    }

    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        self.defaults.bool(key).unwrap_or(default)
    }

    pub fn float_or(&self, key: &str, default: f64) -> f64 {
        self.defaults.float(key).unwrap_or(default)
    }

    pub fn string(&self, key: &str) -> Option<String> {
        self.defaults.string(key)
    }

    pub fn enum_value<E: SwiftRawEnum>(&self, key: &str) -> E {
        self.defaults
            .string(key)
            .and_then(|raw| E::from_raw(&raw))
            .unwrap_or(E::DEFAULT)
    }

    pub fn set_enum<E: SwiftRawEnum>(&self, key: &str, value: E) -> anyhow::Result<()> {
        self.defaults.set_string(key, value.raw())
    }

    pub fn string_list(&self, key: &str) -> Vec<String> {
        self.defaults.string_array(key).unwrap_or_default()
    }

    pub fn set_string_list(&self, key: &str, items: &[String]) -> anyhow::Result<()> {
        self.defaults.set(
            key,
            Some(DefaultsValue::Array(
                items.iter().cloned().map(DefaultsValue::String).collect(),
            )),
        )
    }

    /// A JSON `Data` value as `serde_json::Value`.
    pub fn json_value(&self, key: &str) -> Option<Value> {
        self.defaults.json::<Value>(key)
    }

    /// Stores `value` as JSON `Data`, compact like `JSONEncoder` with sorted keys. An equal
    /// value is left as SwiftUI wrote it (its encoder doesn't sort keys).
    pub fn set_json_value(&self, key: &str, value: &Value) -> anyhow::Result<()> {
        if self.json_value(key).as_ref() == Some(value) {
            return Ok(());
        }
        let text = to_swift_json(value, SwiftJsonFormat::COMPACT_SORTED);
        self.defaults
            .set(key, Some(DefaultsValue::data(text.into_bytes())))
    }

    // --- U1
    pub fn thumbnail_scale(&self) -> f64 {
        self.float_or(keys::THUMBNAIL_SCALE, 1.0).clamp(0.5, 2.0)
    }
    pub fn thumbnail_sort_order(&self) -> ThumbnailSortOrder {
        self.enum_value(keys::THUMBNAIL_SORT_ORDER)
    }
    pub fn thumbnail_sort_reversed(&self) -> bool {
        self.bool_or(keys::THUMBNAIL_SORT_REVERSED, false)
    }
    /// `browserFileVisibility`, falling back to the legacy `showAllFiles` flag like SwiftUI.
    pub fn browser_file_visibility(&self) -> BrowserFileVisibility {
        if let Some(v) = self
            .string(keys::BROWSER_FILE_VISIBILITY)
            .and_then(|r| BrowserFileVisibility::from_raw(&r))
        {
            return v;
        }
        if self.bool_or(keys::SHOW_ALL_FILES_LEGACY, false) {
            BrowserFileVisibility::All
        } else {
            BrowserFileVisibility::Photos
        }
    }
    pub fn browser_always_show_subfolders(&self) -> bool {
        self.bool_or(keys::BROWSER_ALWAYS_SHOW_SUBFOLDERS, false)
    }
    pub fn show_original_thumbnails(&self) -> bool {
        self.bool_or(keys::SHOW_ORIGINAL_THUMBNAILS, false)
    }
    pub fn last_session_image_path(&self) -> Option<PathBuf> {
        self.string(keys::LAST_SESSION_IMAGE_PATH)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    }
    pub fn set_last_session_image_path(&self, path: Option<&Path>) -> anyhow::Result<()> {
        match path {
            Some(p) => self
                .defaults
                .set_string(keys::LAST_SESSION_IMAGE_PATH, &p.to_string_lossy()),
            None => self.defaults.remove(keys::LAST_SESSION_IMAGE_PATH),
        }
    }

    // --- U2
    pub fn raw_decode_profile(&self) -> RawDecodeProfile {
        self.enum_value(keys::RAW_DECODE_PROFILE)
    }
    pub fn raw_render_as_hdr(&self) -> bool {
        self.bool_or(keys::RAW_RENDER_AS_HDR, false)
    }
    pub fn hidden_develop_sliders(&self) -> Vec<String> {
        self.string_list(keys::HIDDEN_DEVELOP_SLIDERS)
    }
    pub fn develop_section_order(&self) -> Vec<String> {
        self.string_list(keys::DEVELOP_SECTION_ORDER)
    }

    // --- U4
    pub fn iptc_metadata_field_order(&self) -> Vec<String> {
        self.string_list(keys::IPTC_METADATA_FIELD_ORDER)
    }
    pub fn hidden_iptc_metadata_fields(&self) -> Vec<String> {
        self.string_list(keys::HIDDEN_IPTC_METADATA_FIELDS)
    }
    pub fn metadata_requirement_levels(&self) -> BTreeMap<String, RequirementLevel> {
        self.json_value(keys::METADATA_REQUIREMENT_LEVELS)
            .and_then(|v| v.as_object().cloned())
            .map(|map| {
                map.into_iter()
                    .filter_map(|(k, v)| Some((k, RequirementLevel::from_raw(v.as_str()?)?)))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn metadata_minimum_lengths(&self) -> BTreeMap<String, i64> {
        self.json_value(keys::METADATA_MINIMUM_LENGTHS)
            .and_then(|v| v.as_object().cloned())
            .map(|map| {
                map.into_iter()
                    .filter_map(|(k, v)| Some((k, v.as_i64()?)))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn multi_select_keywords_mode(&self) -> MultiSelectFieldMode {
        self.enum_value(keys::MULTI_SELECT_KEYWORDS_MODE)
    }
    pub fn multi_select_person_shown_mode(&self) -> MultiSelectFieldMode {
        self.enum_value(keys::MULTI_SELECT_PERSON_SHOWN_MODE)
    }
    pub fn add_job_id_to_keywords(&self) -> bool {
        self.bool_or(keys::ADD_JOB_ID_TO_KEYWORDS, false)
    }

    // --- U8 / U9 / U10
    pub fn import_process_variables(&self) -> bool {
        self.bool_or(keys::IMPORT_PROCESS_VARIABLES, true)
    }
    pub fn ftp_process_variables_before_upload(&self) -> bool {
        self.bool_or(keys::FTP_PROCESS_VARIABLES_BEFORE_UPLOAD, true)
    }
    pub fn ftp_always_render_raw(&self) -> bool {
        self.bool_or(keys::FTP_ALWAYS_RENDER_RAW, true)
    }
    pub fn c2pa_default_author(&self) -> Option<String> {
        self.string(keys::C2PA_DEFAULT_AUTHOR)
            .filter(|s| !s.trim().is_empty())
    }
}

// ---------------------------------------------------------------------------
// Folder lists (favoriteFolders / recentFolders) — D20
// ---------------------------------------------------------------------------

/// SwiftUI's `FavoriteFolder` / `RecentFolder`: `{id, url, name, bookmarkData?}`.
#[derive(Clone, Debug, PartialEq)]
pub struct SwiftFolderEntry {
    pub id: String,
    pub path: PathBuf,
    /// The original JSON object, so `bookmarkData` and unknown keys survive.
    pub raw: Map<String, Value>,
}

impl SwiftFolderEntry {
    fn from_json(value: &Value) -> Option<Self> {
        let raw = value.as_object()?.clone();
        let path = path_from_file_url(raw.get("url")?.as_str()?)?;
        let id = raw
            .get("id")
            .and_then(Value::as_str)
            .and_then(normalize_uuid)
            .unwrap_or_else(new_uuid);
        Some(Self { id, path, raw })
    }

    fn new(path: &Path) -> Self {
        Self {
            id: new_uuid(),
            path: path.to_path_buf(),
            raw: Map::new(),
        }
    }

    fn to_json(&self) -> Value {
        let mut map = self.raw.clone();
        map.insert("id".into(), json!(self.id));
        map.insert("url".into(), json!(file_url_from_path(&self.path, true)));
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/".to_string());
        map.insert("name".into(), json!(name));
        Value::Object(map)
    }
}

/// Maximum `recentFolders` entries (SwiftUI `RecentFoldersStore.maxCount`).
pub const MAX_RECENT_FOLDERS: usize = 10;

fn normalize_dir(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches('/');
    PathBuf::from(if trimmed.is_empty() { "/" } else { trimmed })
}

impl SwiftSettings<'_> {
    fn folder_list(&self, key: &str) -> Option<Vec<SwiftFolderEntry>> {
        let value = self.json_value(key)?;
        Some(
            value
                .as_array()?
                .iter()
                .filter_map(SwiftFolderEntry::from_json)
                .collect(),
        )
    }

    /// Writes `paths` as a folder list, reusing ids and bookmarks of existing entries.
    fn set_folder_list(&self, key: &str, paths: &[PathBuf]) -> anyhow::Result<()> {
        let existing = self.folder_list(key).unwrap_or_default();
        let items: Vec<Value> = paths
            .iter()
            .map(|p| {
                let p = normalize_dir(p);
                existing
                    .iter()
                    .find(|e| normalize_dir(&e.path) == p)
                    .cloned()
                    .unwrap_or_else(|| SwiftFolderEntry::new(&p))
                    .to_json()
            })
            .collect();
        self.set_json_value(key, &Value::Array(items))
    }

    /// SwiftUI's favorites, or `None` when SwiftUI never stored any.
    pub fn favorite_folders(&self) -> Option<Vec<PathBuf>> {
        self.folder_list(keys::FAVORITE_FOLDERS)
            .map(|list| list.into_iter().map(|e| e.path).collect())
    }

    pub fn set_favorite_folders(&self, paths: &[PathBuf]) -> anyhow::Result<()> {
        self.set_folder_list(keys::FAVORITE_FOLDERS, paths)
    }

    /// SwiftUI's Open Recent list, most recent first.
    pub fn recent_folders(&self) -> Vec<PathBuf> {
        self.folder_list(keys::RECENT_FOLDERS)
            .map(|list| list.into_iter().map(|e| e.path).collect())
            .unwrap_or_default()
    }

    /// Moves `folder` to the front of `recentFolders` (max 10), like `RecentFoldersStore.track`.
    /// The app itself tracks folders through `crate::recent_folders::track` (which also feeds
    /// the Open Recent menu); this accessor is kept for the bridge API and its tests.
    pub fn track_recent_folder(&self, folder: &Path) -> anyhow::Result<()> {
        let folder = normalize_dir(folder);
        let mut paths = self.recent_folders();
        paths.retain(|p| normalize_dir(p) != folder);
        paths.insert(0, folder);
        paths.truncate(MAX_RECENT_FOLDERS);
        self.set_folder_list(keys::RECENT_FOLDERS, &paths)
    }
}

// ---------------------------------------------------------------------------
// Browser pane session — D20
// ---------------------------------------------------------------------------

/// Open folder tabs restored from (or saved to) `browserPaneSession.v1`, flattened in
/// reading order. Only used when no full layout is known (a legacy Rust `settings.json`);
/// the layout itself round-trips through [`pane_session_from_json`] / [`pane_session_to_json`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionTabs {
    pub tabs: Vec<PathBuf>,
    pub active: usize,
}

/// SwiftUI's stored pane session, decoded and sanitized like `loadRawSnapshot`.
pub fn pane_session_from_json(value: &Value) -> Option<SessionSnapshot> {
    SessionSnapshot::from_json(value)?.sanitized(MAX_PANE_COUNT)
}

/// The JSON to store for `session`. SwiftUI's security-scoped bookmarks carry over from
/// `current` for folders that didn't change, and a session equal to `current` returns it
/// unchanged (so SwiftUI's exact bytes are kept).
pub fn pane_session_to_json(session: &SessionSnapshot, current: Option<&Value>) -> Option<Value> {
    let session = session.sanitized(MAX_PANE_COUNT)?;
    let current_snapshot = current.and_then(SessionSnapshot::from_json);
    let merged = session.with_bookmarks_from(current_snapshot.as_ref());
    if let Some(current) = current
        && current_snapshot.as_ref() == Some(&merged)
    {
        return Some(current.clone());
    }
    Some(merged.to_json())
}

/// The session's folders as tabs in reading order (duplicates collapsed), with the active one.
pub fn session_tabs_of(snapshot: &SessionSnapshot) -> Option<SessionTabs> {
    let tree = crate::browser_pane_tree::PaneTree::from_root(snapshot.root.clone());
    let mut tabs = Vec::new();
    let mut active = 0;
    for id in tree.pane_ids() {
        let Some(folder) = snapshot.pane(&id).and_then(|p| p.folder.clone()) else {
            continue;
        };
        if tabs.contains(&folder) {
            continue;
        }
        if id == snapshot.active {
            active = tabs.len();
        }
        tabs.push(folder);
    }
    (!tabs.is_empty()).then_some(SessionTabs { tabs, active })
}

/// Flattens a SwiftUI pane session (groups and splits) into tabs in reading order.
pub fn session_tabs_from_json(value: &Value) -> Option<SessionTabs> {
    session_tabs_of(&SessionSnapshot::from_json(value)?)
}

/// Builds a session for `tabs`. When `current` already describes the same folders, it is
/// returned unchanged (keeping SwiftUI's split layout and bookmarks); otherwise one tab group
/// is written, reusing pane ids and bookmarks of folders that were already open. New ids are
/// derived from the folders, so equal tabs always produce equal JSON.
pub fn session_to_json(tabs: &SessionTabs, current: Option<&Value>) -> Option<Value> {
    if tabs.tabs.is_empty() {
        return None;
    }
    if let Some(current) = current
        && session_tabs_from_json(current).as_ref() == Some(tabs)
    {
        return Some(current.clone());
    }
    let existing: Vec<&Value> = current
        .and_then(|c| c.get("panes")?.as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let mut panes = Vec::new();
    let mut ids = Vec::new();
    for folder in &tabs.tabs {
        let folder = normalize_dir(folder);
        let reused = existing.iter().find(|p| {
            p.get("folderURL")
                .and_then(Value::as_str)
                .and_then(path_from_file_url)
                .is_some_and(|f| normalize_dir(&f) == folder)
        });
        let mut pane = reused
            .and_then(|p| p.as_object().cloned())
            .unwrap_or_default();
        let id = pane
            .get("id")
            .and_then(Value::as_str)
            .and_then(normalize_uuid)
            .filter(|id| !ids.contains(id))
            .unwrap_or_else(|| {
                uuid_from_seed(&format!("pane:{}:{}", panes.len(), folder.display()))
            });
        pane.insert("id".into(), json!(id));
        pane.insert("folderURL".into(), json!(file_url_from_path(&folder, true)));
        ids.push(id);
        panes.push(Value::Object(pane));
    }
    let active = ids[tabs.active.min(ids.len() - 1)].clone();
    Some(json!({
        "version": 1,
        "panes": panes,
        "primaryPaneID": ids[0],
        "activePaneID": active,
        "root": {"group": {"_0": {"id": uuid_from_seed(&format!("group:{}", ids.join(","))), "paneIDs": ids, "selectedPaneID": active}}},
    }))
}

impl SwiftSettings<'_> {
    pub fn pane_session(&self) -> Option<SessionSnapshot> {
        pane_session_from_json(&self.json_value(keys::BROWSER_PANE_SESSION)?)
    }

    pub fn set_pane_session(&self, session: &SessionSnapshot) -> anyhow::Result<()> {
        let current = self.json_value(keys::BROWSER_PANE_SESSION);
        match pane_session_to_json(session, current.as_ref()) {
            Some(value) if Some(&value) != current.as_ref() => {
                self.set_json_value(keys::BROWSER_PANE_SESSION, &value)
            }
            _ => Ok(()),
        }
    }

    pub fn session_tabs(&self) -> Option<SessionTabs> {
        session_tabs_from_json(&self.json_value(keys::BROWSER_PANE_SESSION)?)
    }

    pub fn set_session_tabs(&self, tabs: &SessionTabs) -> anyhow::Result<()> {
        let current = self.json_value(keys::BROWSER_PANE_SESSION);
        match session_to_json(tabs, current.as_ref()) {
            Some(value) if Some(&value) != current.as_ref() => {
                self.set_json_value(keys::BROWSER_PANE_SESSION, &value)
            }
            _ => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------
// WorkspaceSettings bindings
// ---------------------------------------------------------------------------

/// One `WorkspaceSettings` field group backed by a SwiftUI key.
struct Binding {
    key: &'static str,
    /// Applies SwiftUI's stored value to the Rust settings. Returns false when the value has no
    /// Rust equivalent (the Rust value is then kept).
    apply: fn(&DefaultsValue, &mut WorkspaceSettings) -> bool,
    /// The SwiftUI value for the Rust settings, given the current SwiftUI value. `None` when
    /// the Rust value has no SwiftUI equivalent (it then stays Rust-only).
    to_raw: fn(&WorkspaceSettings, Option<&DefaultsValue>) -> Option<DefaultsValue>,
}

fn as_bool(v: &DefaultsValue) -> Option<bool> {
    match v {
        DefaultsValue::Bool(b) => Some(*b),
        DefaultsValue::Int(i) => Some(*i != 0),
        _ => None,
    }
}

fn as_str(v: &DefaultsValue) -> Option<&str> {
    match v {
        DefaultsValue::String(s) => Some(s),
        _ => None,
    }
}

fn as_strings(v: &DefaultsValue) -> Option<Vec<String>> {
    match v {
        DefaultsValue::Array(items) => Some(
            items
                .iter()
                .filter_map(|i| as_str(i).map(str::to_string))
                .collect(),
        ),
        _ => None,
    }
}

fn as_json(v: &DefaultsValue) -> Option<Value> {
    match v {
        DefaultsValue::Data(d) => serde_json::from_slice(&d.bytes).ok(),
        DefaultsValue::String(s) => serde_json::from_str(s).ok(),
        _ => None,
    }
}

fn json_data(value: &Value) -> DefaultsValue {
    DefaultsValue::data(to_swift_json(value, SwiftJsonFormat::COMPACT_SORTED).into_bytes())
}

/// `value` as JSON `Data`, keeping SwiftUI's exact bytes when they already encode it.
fn json_data_keeping(value: &Value, current: Option<&DefaultsValue>) -> DefaultsValue {
    match current {
        Some(raw) if as_json(raw).as_ref() == Some(value) => raw.clone(),
        _ => json_data(value),
    }
}

fn strings(items: &[String]) -> DefaultsValue {
    DefaultsValue::Array(items.iter().cloned().map(DefaultsValue::String).collect())
}

macro_rules! bool_binding {
    ($key:expr, $field:ident) => {
        Binding {
            key: $key,
            apply: |v, ws| as_bool(v).map(|b| ws.$field = b).is_some(),
            to_raw: |ws, _| Some(DefaultsValue::Bool(ws.$field)),
        }
    };
}

macro_rules! string_binding {
    ($key:expr, $field:ident) => {
        Binding {
            key: $key,
            apply: |v, ws| as_str(v).map(|s| ws.$field = s.to_string()).is_some(),
            to_raw: |ws, _| Some(DefaultsValue::String(ws.$field.clone())),
        }
    };
}

/// A set of expanded scopes (`developSidebarScopes`, `analysisSidebarScopes`). The app
/// re-encodes the set when it saves settings, so compare sets, not spellings: an unchanged set
/// keeps SwiftUI's string and is never written back.
macro_rules! scope_set_binding {
    ($key:expr, $field:ident, $decode:path) => {
        Binding {
            key: $key,
            apply: |v, ws| as_str(v).map(|s| ws.$field = s.to_string()).is_some(),
            to_raw: |ws, current| {
                let canonical = |s: &str| crate::edits::ScopeMode::encode_develop_expanded(&$decode(s));
                let mine = canonical(&ws.$field);
                match current {
                    Some(DefaultsValue::String(cur)) if canonical(cur) == mine => current.cloned(),
                    _ => Some(DefaultsValue::String(mine)),
                }
            },
        }
    };
}

/// Rust `MetadataFieldId` ↔ SwiftUI `MetadataFieldID` raw value.
pub fn metadata_field_raw(field: MetadataFieldId) -> &'static str {
    use MetadataFieldId as F;
    match field {
        // SwiftUI keeps the raw value `title` for Headline (older builds stored it so).
        F::Headline => "title",
        F::Description => "description",
        F::ExtendedDescription => "extendedDescription",
        F::Keywords => "keywords",
        F::PersonShown => "personShown",
        F::OrganisationShownName => "organisationShownName",
        F::OrganisationShownCode => "organisationShownCode",
        F::Urgency => "urgency",
        F::SceneCode => "sceneCode",
        F::SubjectCode => "subjectCode",
        F::MediaTopic => "mediaTopic",
        F::Genre => "genre",
        F::Creator => "creator",
        F::CreatorJobTitle => "creatorJobTitle",
        F::DescriptionWriter => "descriptionWriter",
        F::Credit => "credit",
        F::Copyright => "copyright",
        F::RightsUsageTerms => "rightsUsageTerms",
        F::WebStatementOfRights => "webStatementOfRights",
        F::DigitalImageGuid => "digitalImageGUID",
        F::ImageSupplierImageId => "imageSupplierImageID",
        F::ImageSupplier => "imageSupplier",
        F::JobId => "jobId",
        F::DateCreated => "dateCreated",
        F::City => "city",
        F::Sublocation => "sublocation",
        F::ProvinceState => "provinceState",
        F::Country => "country",
        F::CountryCode => "countryCode",
        F::Event => "event",
        F::Instructions => "instructions",
        F::Source => "source",
    }
}

fn metadata_field_from_raw(raw: &str) -> Option<MetadataFieldId> {
    MetadataFieldId::USER_SELECTABLE
        .iter()
        .copied()
        .find(|f| metadata_field_raw(*f) == raw)
}

fn sort_order_for(key: &str) -> Option<ThumbnailSortOrder> {
    Some(match key {
        "name" => ThumbnailSortOrder::Name,
        "date" => ThumbnailSortOrder::DateCreated,
        "date_added" => ThumbnailSortOrder::DateAdded,
        "rating" => ThumbnailSortOrder::Rating,
        _ => return None,
    })
}

fn sort_key_for(order: ThumbnailSortOrder) -> Option<&'static str> {
    Some(match order {
        ThumbnailSortOrder::Name => "name",
        ThumbnailSortOrder::DateCreated => "date",
        ThumbnailSortOrder::DateAdded => "date_added",
        ThumbnailSortOrder::Rating => "rating",
        _ => return None,
    })
}

/// Rust card width at `thumbnailScale` 1.0, and the Rust slider range.
const THUMB_WIDTH_AT_SCALE_1: f64 = 204.0;
const THUMB_WIDTH_RANGE: (f64, f64) = (132.0, 340.0);

fn bindings() -> Vec<Binding> {
    vec![
        Binding {
            key: keys::THUMBNAIL_SCALE,
            apply: |v, ws| {
                let scale = match v {
                    DefaultsValue::Float(f) => *f,
                    DefaultsValue::Int(i) => *i as f64,
                    _ => return false,
                };
                ws.thumb_card_width = (scale.clamp(0.5, 2.0) * THUMB_WIDTH_AT_SCALE_1)
                    .clamp(THUMB_WIDTH_RANGE.0, THUMB_WIDTH_RANGE.1)
                    as f32;
                true
            },
            to_raw: |ws, _| {
                let scale =
                    (ws.thumb_card_width as f64 / THUMB_WIDTH_AT_SCALE_1 * 10.0).round() / 10.0;
                Some(DefaultsValue::Float(scale.clamp(0.5, 2.0)))
            },
        },
        Binding {
            key: keys::THUMBNAIL_SORT_ORDER,
            apply: |v, ws| {
                let Some(key) = as_str(v)
                    .and_then(ThumbnailSortOrder::from_raw)
                    .and_then(sort_key_for)
                else {
                    return false;
                };
                ws.sort_field = key.to_string();
                true
            },
            to_raw: |ws, _| {
                sort_order_for(&ws.sort_field).map(|o| DefaultsValue::String(o.raw().into()))
            },
        },
        Binding {
            key: keys::THUMBNAIL_SORT_REVERSED,
            apply: |v, ws| as_bool(v).map(|b| ws.sort_ascending = !b).is_some(),
            to_raw: |ws, _| Some(DefaultsValue::Bool(!ws.sort_ascending)),
        },
        bool_binding!(
            keys::BROWSER_ALWAYS_SHOW_SUBFOLDERS,
            browser_always_show_subfolders
        ),
        Binding {
            key: keys::BROWSER_GRID_LAYOUT_MODE,
            apply: |v, ws| {
                as_str(v)
                    .and_then(BrowserGridLayoutMode::from_raw)
                    .map(|m| ws.browser_proportional_rows = m == BrowserGridLayoutMode::Justified)
                    .is_some()
            },
            to_raw: |ws, _| {
                let mode = if ws.browser_proportional_rows {
                    BrowserGridLayoutMode::Justified
                } else {
                    BrowserGridLayoutMode::Uniform
                };
                Some(DefaultsValue::String(mode.raw().into()))
            },
        },
        Binding {
            key: keys::BROWSER_COLOR_LABEL_STYLE,
            apply: |v, ws| {
                as_str(v)
                    .and_then(BrowserColorLabelStyle::from_raw)
                    .map(|s| ws.thumb_color_border = s == BrowserColorLabelStyle::Border)
                    .is_some()
            },
            to_raw: |ws, _| {
                let style = if ws.thumb_color_border {
                    BrowserColorLabelStyle::Border
                } else {
                    BrowserColorLabelStyle::Bar
                };
                Some(DefaultsValue::String(style.raw().into()))
            },
        },
        Binding {
            key: keys::BROWSER_STAR_RATING_STYLE,
            apply: |v, ws| {
                as_str(v)
                    .and_then(BrowserStarRatingStyle::from_raw)
                    .map(|s| ws.thumb_compact_stars = s == BrowserStarRatingStyle::Compact)
                    .is_some()
            },
            to_raw: |ws, _| {
                let style = if ws.thumb_compact_stars {
                    BrowserStarRatingStyle::Compact
                } else {
                    BrowserStarRatingStyle::Stars
                };
                Some(DefaultsValue::String(style.raw().into()))
            },
        },
        bool_binding!(keys::BROWSER_SHOW_FILENAMES, show_filename),
        string_binding!(keys::LAST_PRIMARY_WORKSPACE_TAB, last_primary_workspace_tab),
        Binding {
            key: keys::PLANNING_VISIBLE_DAY_COUNT,
            apply: |v, ws| match v {
                DefaultsValue::Int(i) if *i > 0 => {
                    ws.planning_visible_days =
                        crate::templates::normalize_planning_visible_days(*i as usize);
                    true
                }
                _ => false,
            },
            to_raw: |ws, _| Some(DefaultsValue::Int(ws.planning_visible_days as i64)),
        },
        bool_binding!(
            keys::TECHNICAL_METADATA_EXPANDED,
            technical_metadata_expanded
        ),
        bool_binding!(keys::LUMINANCE_RANGE_EXPANDED, luminance_range_expanded),
        Binding {
            key: keys::RAW_DECODE_PROFILE,
            apply: |v, ws| {
                let Some(profile) = as_str(v).and_then(RawDecodeProfile::from_raw) else {
                    return false;
                };
                ws.default_raw_decode_profile = match profile {
                    RawDecodeProfile::Camera => crate::edits::RawDecodeProfile::Camera,
                    RawDecodeProfile::Linear => crate::edits::RawDecodeProfile::Linear,
                };
                true
            },
            to_raw: |ws, _| {
                let raw = match ws.default_raw_decode_profile {
                    crate::edits::RawDecodeProfile::Camera => RawDecodeProfile::Camera,
                    crate::edits::RawDecodeProfile::Linear => RawDecodeProfile::Linear,
                };
                Some(DefaultsValue::String(raw.raw().into()))
            },
        },
        Binding {
            key: keys::HIDDEN_DEVELOP_SLIDERS,
            apply: |v, ws| {
                as_strings(v)
                    .map(|l| ws.hidden_develop_sliders = l)
                    .is_some()
            },
            to_raw: |ws, _| Some(strings(&ws.hidden_develop_sliders)),
        },
        Binding {
            key: keys::DEVELOP_SECTION_ORDER,
            apply: |v, ws| {
                as_strings(v)
                    .map(|l| ws.develop_section_order = l)
                    .is_some()
            },
            to_raw: |ws, _| Some(strings(&ws.develop_section_order)),
        },
        scope_set_binding!(
            keys::DEVELOP_SIDEBAR_SCOPES,
            develop_expanded_scopes,
            crate::edits::ScopeMode::decode_develop_expanded
        ),
        string_binding!(keys::DEVELOP_SIDEBAR_SCOPE_ORDER, develop_scope_order),
        scope_set_binding!(
            keys::ANALYSIS_SIDEBAR_SCOPES,
            analysis_expanded_scopes,
            crate::edits::ScopeMode::decode_analysis_expanded
        ),
        string_binding!(keys::ANALYSIS_SIDEBAR_SCOPE_ORDER, analysis_scope_order),
        Binding {
            key: keys::IPTC_METADATA_FIELD_ORDER,
            apply: |v, ws| {
                let Some(raw) = as_strings(v) else {
                    return false;
                };
                let mut order: Vec<MetadataFieldId> = raw
                    .iter()
                    .filter_map(|r| metadata_field_from_raw(r))
                    .collect();
                for field in MetadataFieldId::DEFAULT_ORDER {
                    if !order.contains(&field) {
                        order.push(field);
                    }
                }
                ws.metadata_field_order = order;
                true
            },
            to_raw: |ws, current| {
                // SwiftUI orders more fields than Rust knows: keep their positions and only
                // reorder the slots that hold Rust fields.
                let mut list = current.and_then(as_strings).unwrap_or_default();
                let rust: Vec<&str> = ws
                    .metadata_field_order
                    .iter()
                    .map(|f| metadata_field_raw(*f))
                    .collect();
                for raw in &rust {
                    if !list.iter().any(|l| l == raw) {
                        list.push(raw.to_string());
                    }
                }
                let mut slots = rust.iter();
                for item in list.iter_mut() {
                    if metadata_field_from_raw(item).is_some()
                        && let Some(next) = slots.next()
                    {
                        *item = next.to_string();
                    }
                }
                Some(strings(&list))
            },
        },
        Binding {
            key: keys::HIDDEN_STRUCTURED_EDITORIAL_SECTIONS,
            apply: |v, ws| {
                let Some(hidden) = as_strings(v) else {
                    return false;
                };
                let has = |s: &str| hidden.iter().any(|h| h == s);
                ws.show_inspector_contact = !has("creatorContactInfo");
                ws.show_inspector_loc_created = !has("locationsCreated");
                ws.show_inspector_loc_shown = !has("locationsShown");
                true
            },
            to_raw: |ws, current| {
                let mut hidden: Vec<String> = current
                    .and_then(as_strings)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|h| {
                        !matches!(
                            h.as_str(),
                            "creatorContactInfo" | "locationsCreated" | "locationsShown"
                        )
                    })
                    .collect();
                for (shown, raw) in [
                    (ws.show_inspector_contact, "creatorContactInfo"),
                    (ws.show_inspector_loc_created, "locationsCreated"),
                    (ws.show_inspector_loc_shown, "locationsShown"),
                ] {
                    if !shown {
                        hidden.push(raw.to_string());
                    }
                }
                Some(strings(&hidden))
            },
        },
        Binding {
            key: keys::METADATA_REQUIREMENT_LEVELS,
            apply: |v, ws| {
                let Some(map) = as_json(v).and_then(|j| j.as_object().cloned()) else {
                    return false;
                };
                ws.metadata_field_requirements = map
                    .iter()
                    .filter_map(|(k, v)| {
                        let field = metadata_field_from_raw(k)?;
                        let level = match RequirementLevel::from_raw(v.as_str()?)? {
                            RequirementLevel::Optional => return None,
                            RequirementLevel::WarnOnEmpty => MetadataRequirementLevel::Recommended,
                            RequirementLevel::Require => MetadataRequirementLevel::Required,
                        };
                        Some((format!("{field:?}"), level))
                    })
                    .collect();
                true
            },
            to_raw: |ws, current| {
                // Keep levels for fields Rust doesn't know.
                let mut map = current
                    .and_then(as_json)
                    .and_then(|j| j.as_object().cloned())
                    .unwrap_or_default();
                map.retain(|k, _| metadata_field_from_raw(k).is_none());
                for field in MetadataFieldId::USER_SELECTABLE {
                    let level = ws
                        .metadata_field_requirements
                        .get(&format!("{field:?}"))
                        .copied()
                        .unwrap_or_default();
                    let raw = match level {
                        MetadataRequirementLevel::Optional => continue,
                        MetadataRequirementLevel::Recommended => RequirementLevel::WarnOnEmpty,
                        MetadataRequirementLevel::Required => RequirementLevel::Require,
                    };
                    map.insert(metadata_field_raw(field).into(), json!(raw.raw()));
                }
                Some(json_data_keeping(&Value::Object(map), current))
            },
        },
        Binding {
            key: keys::METADATA_MINIMUM_LENGTHS,
            apply: |v, ws| {
                let Some(map) = as_json(v).and_then(|j| j.as_object().cloned()) else {
                    return false;
                };
                let len = |k: &str| map.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
                ws.headline_min_len = len("title");
                ws.description_min_len = len("description");
                ws.metadata_minimum_lengths = MetadataFieldId::USER_SELECTABLE
                    .iter()
                    .filter(|f| !matches!(f, MetadataFieldId::Headline | MetadataFieldId::Description))
                    .filter_map(|f| {
                        let n = len(metadata_field_raw(*f));
                        (n > 0).then(|| (format!("{f:?}"), n))
                    })
                    .collect();
                true
            },
            to_raw: |ws, current| {
                // SwiftUI `saveMinimumLengths`: keys this build doesn't know are kept.
                let mut map = current
                    .and_then(as_json)
                    .and_then(|j| j.as_object().cloned())
                    .unwrap_or_default();
                for field in MetadataFieldId::USER_SELECTABLE {
                    let value = match field {
                        MetadataFieldId::Headline => ws.headline_min_len,
                        MetadataFieldId::Description => ws.description_min_len,
                        _ => ws.metadata_minimum_lengths.get(&format!("{field:?}")).copied().unwrap_or(0),
                    };
                    let key = metadata_field_raw(field);
                    if value > 0 {
                        map.insert(key.into(), json!(value));
                    } else {
                        map.remove(key);
                    }
                }
                Some(json_data_keeping(&Value::Object(map), current))
            },
        },
        bool_binding!(keys::IMPORT_PROCESS_VARIABLES, process_variables_on_import),
        bool_binding!(
            keys::FTP_PROCESS_VARIABLES_BEFORE_UPLOAD,
            process_variables_before_upload
        ),
        Binding {
            key: keys::LAST_SESSION_IMAGE_PATH,
            apply: |v, ws| {
                as_str(v)
                    .filter(|s| !s.is_empty())
                    .map(|s| ws.last_selected_photo_path = Some(PathBuf::from(s)))
                    .is_some()
            },
            to_raw: |ws, _| {
                ws.last_selected_photo_path
                    .as_ref()
                    .map(|p| DefaultsValue::String(p.to_string_lossy().into_owned()))
            },
        },
        Binding {
            key: keys::BROWSER_PANE_SESSION,
            apply: |v, ws| {
                let Some(session) = as_json(v).as_ref().and_then(pane_session_from_json) else {
                    return false;
                };
                let tabs = session_tabs_of(&session).unwrap_or_default();
                ws.last_dir = session.pane(&session.active).and_then(|p| p.folder.clone());
                ws.active_tab_index = tabs.active;
                ws.open_tabs = tabs.tabs;
                ws.browser_pane_session = Some(session.to_json());
                true
            },
            to_raw: |ws, current| {
                let current_json = current.and_then(as_json);
                if let Some(session) = ws
                    .browser_pane_session
                    .as_ref()
                    .and_then(SessionSnapshot::from_json)
                {
                    return pane_session_to_json(&session, current_json.as_ref())
                        .map(|v| json_data_keeping(&v, current));
                }
                let tabs = SessionTabs {
                    tabs: ws.open_tabs.clone(),
                    active: ws.active_tab_index,
                };
                session_to_json(&tabs, current_json.as_ref())
                    .map(|v| json_data_keeping(&v, current))
            },
        },
    ]
}

/// The SwiftUI keys backing `WorkspaceSettings` fields.
pub fn workspace_keys() -> Vec<&'static str> {
    bindings().iter().map(|b| b.key).collect()
}

/// Per-key SwiftUI values as of the last sync, so a later sync can tell which side changed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SyncBaseline {
    values: BTreeMap<String, DefaultsValue>,
}

/// Where the bridge keeps its sync state (`<rust state>/swift_settings_baseline.json`).
pub struct WorkspaceSync<'a> {
    pub settings: SwiftSettings<'a>,
    pub baseline_path: PathBuf,
    pub marker_dir: PathBuf,
}

static BASELINE_LOCK: Mutex<()> = Mutex::new(());

/// The workspace sync over SwiftUI's real preferences.
pub fn workspace_sync() -> WorkspaceSync<'static> {
    let state = crate::app_paths::rust_state_dir();
    WorkspaceSync {
        settings: bridge(),
        baseline_path: state.join("swift_settings_baseline.json"),
        marker_dir: state,
    }
}

impl WorkspaceSync<'_> {
    fn load_baseline(&self) -> SyncBaseline {
        std::fs::read(&self.baseline_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save_baseline(&self, baseline: &SyncBaseline) {
        // Every launch syncs; an unchanged baseline isn't written (and fsynced) again.
        if let Ok(json) = serde_json::to_vec_pretty(baseline)
            && std::fs::read(&self.baseline_path).ok().as_deref() != Some(json.as_slice())
        {
            let _ = crate::swift_codable::write_atomic(&self.baseline_path, &json);
        }
    }

    /// Reads SwiftUI's values into `ws` (called when settings load).
    ///
    /// A SwiftUI value is applied when it changed since the last sync (or on first sync), so a
    /// Rust-only choice (e.g. sort by file size, which SwiftUI can't express) survives until the
    /// user changes the setting in SwiftUI. On the first sync, Rust values the user customized
    /// are copied into absent device-local (L) SwiftUI keys; absent synced (P) keys stay
    /// Rust-local.
    pub fn apply_to_workspace(&self, ws: &mut WorkspaceSettings) {
        let _guard = BASELINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        self.settings.refresh();
        let first_sync =
            !crate::compat_migrations::is_done_in(&self.marker_dir, "settings-import-v1");
        let defaults = WorkspaceSettings::default();
        let mut baseline = self.load_baseline();
        for binding in bindings() {
            let current = self.settings.defaults.get(binding.key);
            match &current {
                Some(value) => {
                    if baseline.values.get(binding.key) != Some(value) {
                        (binding.apply)(value, ws);
                    }
                    baseline
                        .values
                        .insert(binding.key.to_string(), value.clone());
                }
                None => {
                    let customized =
                        (binding.to_raw)(ws, None) != (binding.to_raw)(&defaults, None);
                    if first_sync
                        && customized
                        && sync_class(binding.key) == SyncClass::Local
                        && let Some(raw) = (binding.to_raw)(ws, None)
                        && self
                            .settings
                            .defaults
                            .set(binding.key, Some(raw.clone()))
                            .is_ok()
                    {
                        baseline.values.insert(binding.key.to_string(), raw);
                    } else {
                        baseline.values.remove(binding.key);
                    }
                }
            }
        }
        self.save_baseline(&baseline);
        if first_sync {
            let _ = crate::compat_migrations::mark_done_in(
                &self.marker_dir,
                "settings-import-v1",
                0,
                "",
            );
        }
    }

    /// Writes the bridged fields the user changed in Rust (`previous` → `ws`) to SwiftUI
    /// (called when settings save). Fields left alone are not written, so a value SwiftUI
    /// changed while Rust was running isn't overwritten with Rust's stale copy.
    pub fn write_from_workspace(&self, previous: &WorkspaceSettings, ws: &WorkspaceSettings) {
        let _guard = BASELINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut baseline = self.load_baseline();
        let mut changed = false;
        for binding in bindings() {
            let current = self.settings.defaults.get(binding.key);
            let Some(desired) = (binding.to_raw)(ws, current.as_ref()) else {
                continue; // no SwiftUI equivalent: stays Rust-only
            };
            if (binding.to_raw)(previous, current.as_ref()).as_ref() == Some(&desired) {
                continue; // not changed in Rust
            }
            if current.as_ref() != Some(&desired)
                && self
                    .settings
                    .defaults
                    .set(binding.key, Some(desired.clone()))
                    .is_err()
            {
                continue;
            }
            baseline.values.insert(binding.key.to_string(), desired);
            changed = true;
        }
        if changed {
            self.save_baseline(&baseline);
        }
    }
}

/// The settings as of the last sync with SwiftUI, to tell which fields the user changed.
static LAST_SYNCED: Mutex<Option<WorkspaceSettings>> = Mutex::new(None);

/// Reads SwiftUI's values into freshly loaded settings (macOS defaults domain, or the JSON
/// emulation elsewhere).
pub fn apply_to_workspace(ws: &mut WorkspaceSettings) {
    workspace_sync().apply_to_workspace(ws);
    *LAST_SYNCED.lock().unwrap_or_else(|e| e.into_inner()) = Some(ws.clone());
}

/// Writes changed bridged fields back to SwiftUI's preferences. `on_disk` is the previously
/// saved `settings.json`, used when this process hasn't loaded settings through the bridge.
pub fn write_from_workspace(ws: &WorkspaceSettings, on_disk: Option<WorkspaceSettings>) {
    let mut last = LAST_SYNCED.lock().unwrap_or_else(|e| e.into_inner());
    let previous = last.take().or(on_disk).unwrap_or_default();
    workspace_sync().write_from_workspace(&previous, ws);
    *last = Some(ws.clone());
}

/// [`SYNC_SHADOW_NOTE`] when any of `keys` is currently shadowed, for Settings rows.
pub fn shadow_note(keys: &[&str]) -> Option<&'static str> {
    bridge().any_sync_shadowed(keys).then_some(SYNC_SHADOW_NOTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa-swift-settings-{}", new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sync_for<'a>(defaults: &'a SwiftDefaults, dir: &Path) -> WorkspaceSync<'a> {
        WorkspaceSync {
            settings: SwiftSettings::new(defaults),
            baseline_path: dir.join("baseline.json"),
            marker_dir: dir.to_path_buf(),
        }
    }

    /// Launching the Rust app wrote SwiftUI's absent `analysisSidebarScopes` (smoke run on real
    /// data, 2026-12-31): the app respelled the default set before saving settings.
    #[test]
    fn respelled_scope_sets_are_not_written() {
        let dir = temp_dir();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        defaults
            .set_string(keys::DEVELOP_SIDEBAR_SCOPES, "waveform,vectorscope,parade")
            .unwrap();
        let sync = sync_for(&defaults, &dir);
        let mut ws = WorkspaceSettings::default();
        sync.apply_to_workspace(&mut ws);
        let loaded = ws.clone();
        // What the app writes back after decoding and re-encoding the same sets.
        for field in [&mut ws.develop_expanded_scopes, &mut ws.analysis_expanded_scopes] {
            let modes = crate::edits::ScopeMode::decode_analysis_expanded(field);
            *field = crate::edits::ScopeMode::encode_develop_expanded(&modes);
        }
        assert_ne!(ws.analysis_expanded_scopes, loaded.analysis_expanded_scopes);
        sync.write_from_workspace(&loaded, &ws);
        assert_eq!(
            defaults.string(keys::DEVELOP_SIDEBAR_SCOPES).as_deref(),
            Some("waveform,vectorscope,parade")
        );
        assert_eq!(defaults.string(keys::ANALYSIS_SIDEBAR_SCOPES), None);
        // A real change is written, in SwiftUI's order.
        let mut changed = ws.clone();
        changed.develop_expanded_scopes = "chromaticity,waveform".into();
        sync.write_from_workspace(&ws, &changed);
        assert_eq!(
            defaults.string(keys::DEVELOP_SIDEBAR_SCOPES).as_deref(),
            Some("waveform,chromaticity")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// SwiftUI's `JSONEncoder()` doesn't sort keys. Saving the same favorites (real data,
    /// 2026-12-31) used to re-encode SwiftUI's list with sorted keys.
    #[test]
    fn saving_the_same_folder_list_keeps_swifts_bytes() {
        let dir = temp_dir();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        let swift = br#"[{"url":"file:\/\/\/tmp\/Photos\/","name":"Photos","id":"0B5E7A1C-2D3F-4A6B-8C9D-0E1F2A3B4C5D"}]"#;
        defaults
            .set(keys::FAVORITE_FOLDERS, Some(DefaultsValue::data(swift.to_vec())))
            .unwrap();
        let settings = SwiftSettings::new(&defaults);
        let favorites = settings.favorite_folders().unwrap();
        assert_eq!(favorites, [PathBuf::from("/tmp/Photos")]);
        settings.set_favorite_folders(&favorites).unwrap();
        assert_eq!(defaults.data(keys::FAVORITE_FOLDERS).as_deref(), Some(&swift[..]));
        // A real change is written.
        settings
            .set_favorite_folders(&[PathBuf::from("/tmp/Photos"), PathBuf::from("/tmp/Other")])
            .unwrap();
        assert_eq!(settings.favorite_folders().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swift_values_load_into_workspace_settings() {
        let dir = temp_dir();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        defaults.set_float(keys::THUMBNAIL_SCALE, 1.5).unwrap();
        defaults
            .set_string(keys::THUMBNAIL_SORT_ORDER, "Date Created")
            .unwrap();
        defaults
            .set_bool(keys::THUMBNAIL_SORT_REVERSED, true)
            .unwrap();
        defaults
            .set_string(keys::BROWSER_GRID_LAYOUT_MODE, "justified")
            .unwrap();
        defaults
            .set_string(keys::RAW_DECODE_PROFILE, "linear")
            .unwrap();
        defaults
            .set(
                keys::IPTC_METADATA_FIELD_ORDER,
                Some(strings(&[
                    "extendedDescription".into(),
                    "keywords".into(),
                    "title".into(),
                ])),
            )
            .unwrap();
        defaults
            .set(
                keys::METADATA_REQUIREMENT_LEVELS,
                Some(json_data(
                    &json!({"title": "require", "creator": "warnOnEmpty", "genre": "require"}),
                )),
            )
            .unwrap();
        defaults
            .set(
                keys::METADATA_MINIMUM_LENGTHS,
                Some(json_data(&json!({"title": 10, "description": 40, "creator": 4, "futureField": 7}))),
            )
            .unwrap();
        defaults
            .set_string(keys::LAST_SESSION_IMAGE_PATH, "/Shoots/a/IMG_1.ARW")
            .unwrap();
        let sync = sync_for(&defaults, &dir);

        let mut ws = WorkspaceSettings::default();
        sync.apply_to_workspace(&mut ws);
        assert_eq!(ws.thumb_card_width, 306.0);
        assert_eq!(ws.sort_field, "date");
        assert!(!ws.sort_ascending);
        assert!(ws.browser_proportional_rows);
        assert_eq!(
            ws.default_raw_decode_profile,
            crate::edits::RawDecodeProfile::Linear
        );
        assert_eq!(
            &ws.metadata_field_order[..3],
            &[MetadataFieldId::ExtendedDescription, MetadataFieldId::Keywords, MetadataFieldId::Headline]
        );
        assert_eq!(ws.metadata_field_order.len(), MetadataFieldId::DEFAULT_ORDER.len());
        assert_eq!(
            ws.metadata_field_requirements.get("Headline"),
            Some(&MetadataRequirementLevel::Required)
        );
        assert_eq!(
            ws.metadata_field_requirements.get("Creator"),
            Some(&MetadataRequirementLevel::Recommended)
        );
        assert_eq!((ws.headline_min_len, ws.description_min_len), (10, 40));
        assert_eq!(ws.metadata_minimum_lengths, BTreeMap::from([("Creator".to_string(), 4)]));
        assert_eq!(ws.metadata_field_requirements.get("Genre"), Some(&MetadataRequirementLevel::Required));
        assert_eq!(
            ws.last_selected_photo_path,
            Some(PathBuf::from("/Shoots/a/IMG_1.ARW"))
        );

        // Saving unchanged settings writes nothing back.
        let before = std::fs::read(dir.join("defaults.json")).unwrap();
        let loaded = ws.clone();
        sync.write_from_workspace(&loaded, &ws);
        assert_eq!(std::fs::read(dir.join("defaults.json")).unwrap(), before);

        // A Rust change is written; unknown SwiftUI entries survive.
        ws.metadata_field_order.swap(0, 1);
        ws.metadata_field_requirements.remove("Creator");
        ws.metadata_minimum_lengths.insert("CountryCode".into(), 3);
        ws.sort_field = "size".into(); // no SwiftUI equivalent
        sync.write_from_workspace(&loaded, &ws);
        let reread = SwiftDefaults::json_file(dir.join("defaults.json"));
        let order = reread
            .string_array(keys::IPTC_METADATA_FIELD_ORDER)
            .unwrap();
        assert_eq!(&order[..3], &["keywords", "extendedDescription", "title"]);
        let lengths: Value = reread.json(keys::METADATA_MINIMUM_LENGTHS).unwrap();
        assert_eq!(
            lengths,
            json!({"title": 10, "description": 40, "creator": 4, "countryCode": 3, "futureField": 7})
        );
        let levels: Value = reread.json(keys::METADATA_REQUIREMENT_LEVELS).unwrap();
        assert_eq!(levels, json!({"title": "require", "genre": "require"}));
        assert_eq!(
            reread.string(keys::THUMBNAIL_SORT_ORDER).as_deref(),
            Some("Date Created")
        );

        // The Rust-only sort survives a reload while SwiftUI's value is unchanged…
        let mut ws2 = WorkspaceSettings {
            sort_field: "size".into(),
            ..WorkspaceSettings::default()
        };
        sync.apply_to_workspace(&mut ws2);
        assert_eq!(ws2.sort_field, "size");
        // …until the user picks another order in SwiftUI.
        reread
            .set_string(keys::THUMBNAIL_SORT_ORDER, "Rating")
            .unwrap();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        let sync = sync_for(&defaults, &dir);
        sync.apply_to_workspace(&mut ws2);
        assert_eq!(ws2.sort_field, "rating");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_sync_imports_customized_local_values_only() {
        let dir = temp_dir();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        let sync = sync_for(&defaults, &dir);
        let mut ws = WorkspaceSettings {
            planning_visible_days: 7,             // L key, customized → imported
            browser_always_show_subfolders: true, // P key → stays Rust-local
            ..WorkspaceSettings::default()
        };
        sync.apply_to_workspace(&mut ws);
        assert_eq!(defaults.int(keys::PLANNING_VISIBLE_DAY_COUNT), Some(7));
        assert_eq!(defaults.bool(keys::BROWSER_ALWAYS_SHOW_SUBFOLDERS), None);
        assert_eq!(
            defaults.get(keys::BROWSER_SHOW_FILENAMES),
            None,
            "defaults are not pushed"
        );
        assert!(ws.browser_always_show_subfolders);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pane_session_round_trips_and_keeps_split_layout() {
        let session = json!({
            "version": 1,
            "panes": [
                {"id": "11111111-1111-4111-8111-111111111111", "folderURL": "file:///Shoots/A%20B/", "bookmarkData": "Ym9vaw=="},
                {"id": "22222222-2222-4222-8222-222222222222", "folderURL": "file:///Shoots/C/"}
            ],
            "primaryPaneID": "11111111-1111-4111-8111-111111111111",
            "activePaneID": "22222222-2222-4222-8222-222222222222",
            "root": {"split": {"_0": {"id": "33333333-3333-4333-8333-333333333333", "axis": "horizontal",
                "children": [
                    {"group": {"_0": {"id": "44444444-4444-4444-8444-444444444444", "paneIDs": ["11111111-1111-4111-8111-111111111111"], "selectedPaneID": "11111111-1111-4111-8111-111111111111"}}},
                    {"group": {"_0": {"id": "55555555-5555-4555-8555-555555555555", "paneIDs": ["22222222-2222-4222-8222-222222222222"], "selectedPaneID": "22222222-2222-4222-8222-222222222222"}}}
                ], "fractions": [0.5, 0.5]}}}
        });
        let tabs = session_tabs_from_json(&session).unwrap();
        assert_eq!(
            tabs.tabs,
            vec![PathBuf::from("/Shoots/A B"), PathBuf::from("/Shoots/C")]
        );
        assert_eq!(tabs.active, 1);
        assert_eq!(session_to_json(&tabs, Some(&session)).unwrap(), session);

        let changed = SessionTabs {
            tabs: vec![PathBuf::from("/Shoots/C"), PathBuf::from("/New")],
            active: 0,
        };
        let written = session_to_json(&changed, Some(&session)).unwrap();
        assert_eq!(
            written["panes"][0]["id"],
            "22222222-2222-4222-8222-222222222222"
        );
        assert_eq!(written["panes"][1]["folderURL"], "file:///New/");
        assert_eq!(
            written["root"]["group"]["_0"]["paneIDs"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(session_tabs_from_json(&written).unwrap(), changed);
    }

    /// U28: the full tab/split tree round-trips through the WorkspaceSettings binding.
    #[test]
    fn pane_session_binding_keeps_nested_layout_and_bookmarks() {
        let session = json!({
            "version": 1,
            "panes": [
                {"id": "11111111-1111-4111-8111-111111111111", "folderURL": "file:///Shoots/A/", "bookmarkData": "Ym9vaw=="},
                {"id": "22222222-2222-4222-8222-222222222222", "folderURL": "file:///Shoots/B/"},
                {"id": "33333333-3333-4333-8333-333333333333", "folderURL": "file:///Shoots/C/", "bookmarkData": "Qw=="}
            ],
            "primaryPaneID": "11111111-1111-4111-8111-111111111111",
            "activePaneID": "33333333-3333-4333-8333-333333333333",
            "root": {"split": {"_0": {"id": "AAAAAAAA-0000-4000-8000-000000000001", "axis": "vertical", "fractions": [0.3, 0.7], "children": [
                {"group": {"_0": {"id": "AAAAAAAA-0000-4000-8000-000000000002", "paneIDs": ["11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222"], "selectedPaneID": "11111111-1111-4111-8111-111111111111"}}},
                {"group": {"_0": {"id": "AAAAAAAA-0000-4000-8000-000000000003", "paneIDs": ["33333333-3333-4333-8333-333333333333"], "selectedPaneID": "33333333-3333-4333-8333-333333333333"}}}
            ]}}}
        });
        let raw = json_data(&session);
        let binding = bindings()
            .into_iter()
            .find(|b| b.key == keys::BROWSER_PANE_SESSION)
            .unwrap();
        let mut ws = WorkspaceSettings::default();
        assert!((binding.apply)(&raw, &mut ws));
        assert_eq!(ws.open_tabs.len(), 3);
        assert_eq!(ws.active_tab_index, 2);
        assert_eq!(ws.last_dir, Some(PathBuf::from("/Shoots/C")));
        assert_eq!(ws.browser_pane_session.as_ref(), Some(&session));
        // Unchanged: SwiftUI's bytes are kept exactly.
        assert_eq!((binding.to_raw)(&ws, Some(&raw)), Some(raw.clone()));

        // Rust edits the layout (without bookmarks, which it can't create): the tree is
        // written and SwiftUI's bookmarks stay with their folders.
        let mut edited = SessionSnapshot::from_json(&session).unwrap();
        for pane in &mut edited.panes {
            pane.bookmark = None;
        }
        let mut tree = crate::browser_pane_tree::PaneTree::from_root(edited.root.clone());
        let target = tree.group_containing("33333333-3333-4333-8333-333333333333").unwrap().id.clone();
        assert!(tree.move_pane("22222222-2222-4222-8222-222222222222", &target, crate::browser_pane_tree::DropEdge::Trailing, None));
        edited.root = tree.root().clone();
        ws.browser_pane_session = Some(edited.to_json());
        let written = as_json(&(binding.to_raw)(&ws, Some(&raw)).unwrap()).unwrap();
        let back = SessionSnapshot::from_json(&written).unwrap();
        assert_eq!(back.root, edited.root);
        assert_eq!(back.pane("11111111-1111-4111-8111-111111111111").unwrap().bookmark, Some(json!("Ym9vaw==")));
        assert_eq!(back.pane("33333333-3333-4333-8333-333333333333").unwrap().bookmark, Some(json!("Qw==")));
        assert_eq!(session_tabs_from_json(&written).unwrap().tabs.len(), 3);
    }

    #[test]
    fn folder_lists_keep_ids_and_bookmarks() {
        let dir = temp_dir();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        let settings = SwiftSettings::new(&defaults);
        settings
            .set_json_value(
                keys::FAVORITE_FOLDERS,
                &json!([{"id": "AAAAAAAA-0000-4000-8000-000000000001", "url": "file:///Users/me/Pictures/", "name": "Pictures", "bookmarkData": "Ym9vaw=="}]),
            )
            .unwrap();
        assert_eq!(
            settings.favorite_folders().unwrap(),
            vec![PathBuf::from("/Users/me/Pictures")]
        );
        settings
            .set_favorite_folders(&[
                PathBuf::from("/Users/me/Desktop"),
                PathBuf::from("/Users/me/Pictures/"),
            ])
            .unwrap();
        let stored = settings.json_value(keys::FAVORITE_FOLDERS).unwrap();
        assert_eq!(stored[1]["id"], "AAAAAAAA-0000-4000-8000-000000000001");
        assert_eq!(stored[1]["bookmarkData"], "Ym9vaw==");
        assert_eq!(stored[0]["name"], "Desktop");
        let raw = String::from_utf8(defaults.data(keys::FAVORITE_FOLDERS).unwrap()).unwrap();
        assert!(
            raw.contains("file:\\/\\/\\/Users"),
            "JSONEncoder-style escaping: {raw}"
        );

        for i in 0..12 {
            settings
                .track_recent_folder(Path::new(&format!("/r/{i}")))
                .unwrap();
        }
        settings.track_recent_folder(Path::new("/r/5/")).unwrap();
        let recents = settings.recent_folders();
        assert_eq!(recents.len(), MAX_RECENT_FOLDERS);
        assert_eq!(recents[0], PathBuf::from("/r/5"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Read-only check against this machine's real SwiftUI preferences:
    /// `APA_REAL_DEFAULTS=1 cargo test --bin aagedal-photo-agent -- --ignored real_defaults`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn real_defaults_decode() {
        if std::env::var_os("APA_REAL_DEFAULTS").is_none() {
            return;
        }
        let defaults = SwiftDefaults::cf_domain(crate::app_paths::BUNDLE_ID);
        let mut ws = WorkspaceSettings::default();
        for binding in bindings() {
            if let Some(value) = defaults.get(binding.key) {
                let applied = (binding.apply)(&value, &mut ws);
                let back = (binding.to_raw)(&ws, Some(&value));
                println!(
                    "{:<36} applied={applied} round-trips={}",
                    binding.key,
                    back.as_ref() == Some(&value)
                );
            }
        }
        let settings = SwiftSettings::new(&defaults);
        println!(
            "favorites: {}",
            settings.favorite_folders().map(|f| f.len()).unwrap_or(0)
        );
        println!("recents: {}", settings.recent_folders().len());
        println!(
            "session tabs: {:?}",
            settings.session_tabs().map(|t| (t.tabs.len(), t.active))
        );
        println!(
            "sort={} asc={} width={} order={:?}",
            ws.sort_field, ws.sort_ascending, ws.thumb_card_width, ws.metadata_field_order
        );
        println!(
            "requirements={:?} min=({}, {})",
            ws.metadata_field_requirements, ws.headline_min_len, ws.description_min_len
        );
    }

    #[test]
    fn enums_use_swift_raw_values_and_defaults() {
        assert_eq!(
            ThumbnailSortOrder::from_raw("Date Added"),
            Some(ThumbnailSortOrder::DateAdded)
        );
        assert_eq!(
            ImportFileTypeFilter::from_raw("RAW Only"),
            Some(ImportFileTypeFilter::RawOnly)
        );
        assert_eq!(ExportFormatHdr::DEFAULT.raw(), "jxl");
        assert_eq!(ExportLocationMode::DEFAULT.raw(), "formatSubfolder");
        assert_eq!(
            ExportResolutionLimit::from_pixels(Some(2000)),
            ExportResolutionLimit::Pixels2048
        );
        assert_eq!(sync_class(keys::THUMBNAIL_SORT_ORDER), SyncClass::Portable);
        assert_eq!(sync_class(keys::THUMBNAIL_SCALE), SyncClass::Local);
    }
}

/// The bridge over a copy of SwiftUI's real preferences (`<APA_REAL_DATA_COPY>/defaults.json`,
/// made with `scripts/real-data/defaults_plist_to_json.py`; see `src/real_data_tests.rs`).
/// Here because `bindings()` is private.
#[cfg(test)]
mod real_data_tests {
    use super::*;
    use crate::real_data_tests::{Report, copy_root, show_values};
    use crate::test_support::TempDir;

    type Raw = BTreeMap<String, Value>;

    fn read_raw(path: &Path) -> Raw {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Keys whose stored values differ (values printed only with `APA_REAL_DATA_SHOW_VALUES`).
    fn changed_keys(before: &Raw, after: &Raw) -> Vec<String> {
        let keys: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        keys.into_iter()
            .filter(|k| before.get(*k) != after.get(*k))
            .map(|k| match (before.get(k), after.get(k)) {
                (None, Some(_)) => format!("{k} (added)"),
                (Some(_), None) => format!("{k} (removed)"),
                (Some(a), Some(b)) if show_values() => format!("{k}: {a} -> {b}"),
                _ => format!("{k} (changed)"),
            })
            .collect()
    }

    /// Masked description of how a key's stored value changed: a JSON diff for `Data` holding
    /// JSON, else the value types.
    fn explain(key: &str, before: Option<&Value>, after: Option<&Value>) -> String {
        let decode = |v: Option<&Value>| -> Option<Value> {
            let bytes: Vec<u8> = v?
                .get("$data")?
                .as_array()?
                .iter()
                .filter_map(|b| b.as_u64().map(|b| b as u8))
                .collect();
            serde_json::from_slice(&bytes).ok()
        };
        match (decode(before), decode(after)) {
            (Some(a), Some(b)) => {
                let diff: Vec<String> = crate::real_data_tests::json_diff(&a, &b).all().collect();
                format!("{key}: {diff:?}")
            }
            _ => format!("{key}: {:?} -> {:?}", before.map(|_| "value"), after.map(|_| "value")),
        }
    }

    fn describe(v: &DefaultsValue) -> String {
        if show_values() {
            return format!("{v:?}");
        }
        match v {
            DefaultsValue::Bool(_) => "bool".into(),
            DefaultsValue::Int(_) => "int".into(),
            DefaultsValue::Float(_) => "float".into(),
            DefaultsValue::String(_) => "string".into(),
            DefaultsValue::Data(_) => "data".into(),
            _ => "other".into(),
        }
    }

    /// A fresh copy of the real defaults and a state dir, with the app's overlay.
    fn fixture(root: &Path, tmp: &TempDir) -> Option<(PathBuf, PathBuf, SwiftDefaults)> {
        let path = tmp.join("defaults.json");
        std::fs::copy(root.join("defaults.json"), &path).ok()?;
        let state = tmp.join("rust-state");
        std::fs::create_dir_all(&state).unwrap();
        let defaults = SwiftDefaults::json_file(&path).with_sync_overlay(state.join("preferences_overlay.json"));
        Some((path, state, defaults))
    }

    #[test]
    #[ignore]
    fn real_data_settings_bridge() {
        let Some(root) = copy_root() else { return };
        let tmp = TempDir::new("rd_defaults");
        let Some((path, state, defaults)) = fixture(&root, &tmp) else { return };
        let original = read_raw(&path);
        let overlay = state.join("preferences_overlay.json");

        // 1. Each bound key: SwiftUI's value → Rust → SwiftUI's value.
        let mut report = Report::new("defaults: WorkspaceSettings bindings");
        for b in bindings() {
            let Some(current) = defaults.get(b.key) else {
                report.notes.push(format!("{}: absent", b.key));
                continue;
            };
            report.checked += 1;
            let mut ws = WorkspaceSettings::default();
            if !(b.apply)(&current, &mut ws) {
                report.notes.push(format!("{}: {} value has no Rust equivalent", b.key, describe(&current)));
                continue;
            }
            match (b.to_raw)(&ws, Some(&current)) {
                Some(back) if back == current => {
                    report.byte_identical += 1;
                    report.semantic_identical += 1;
                }
                Some(DefaultsValue::Float(f)) if matches!(current, DefaultsValue::Float(c) if (f - c).abs() < 1e-9) => {
                    // `1.7000000000000002` (SwiftUI's slider steps) reads back as `1.7`; Rust
                    // writes it only when the user changes the setting.
                    report.semantic_identical += 1;
                    report.notes.push(format!("{}: float respelled within 1e-9", b.key));
                }
                Some(back) if as_json(&back).is_some() && as_json(&back) == as_json(&current) => {
                    report.semantic_identical += 1;
                    report.notes.push(format!("{}: same JSON, other bytes", b.key));
                }
                Some(back) => report.problems.push(format!(
                    "{}: round trip changed {} to {}",
                    b.key,
                    describe(&current),
                    describe(&back)
                )),
                None => report.notes.push(format!("{}: Rust writes nothing back", b.key)),
            }
        }
        report.print();

        // 2. First sync with the real Rust settings: SwiftUI's existing values are never
        //    overwritten; absent device-local keys may be seeded from Rust customizations.
        let mut sync_report = Report::new("defaults: first sync, write-back and second launch");
        let rust_settings: WorkspaceSettings = std::fs::read(root.join("rust-state-real/settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| {
                sync_report.notes.push("no real Rust settings.json; using defaults".into());
                WorkspaceSettings::default()
            });
        let sync = WorkspaceSync {
            settings: SwiftSettings::new(&defaults),
            baseline_path: state.join("swift_settings_baseline.json"),
            marker_dir: state.clone(),
        };
        let mut ws = rust_settings.clone();
        sync.apply_to_workspace(&mut ws);
        let after_first = read_raw(&path);
        let changed = changed_keys(&original, &after_first);
        let overwritten: Vec<&String> = changed.iter().filter(|c| !c.ends_with("(added)")).collect();
        if !overwritten.is_empty() {
            sync_report.problems.push(format!("first sync overwrote SwiftUI values: {overwritten:?}"));
        }
        sync_report.notes.push(format!("first sync added: {changed:?}"));
        if read_raw(&overlay).values().any(|_| true) {
            sync_report.notes.push(format!("overlay after first sync: {:?}", read_raw(&overlay).keys()));
        }
        let applied: Vec<&str> = bindings()
            .iter()
            .filter(|b| (b.to_raw)(&rust_settings, None) != (b.to_raw)(&ws, None))
            .map(|b| b.key)
            .collect();
        sync_report.notes.push(format!("Rust settings that took SwiftUI's value: {applied:?}"));

        // Saving settings the user didn't change writes nothing.
        sync.write_from_workspace(&ws.clone(), &ws);
        let changed = changed_keys(&after_first, &read_raw(&path));
        if !changed.is_empty() {
            sync_report.problems.push(format!("a save without changes wrote {changed:?}"));
        }
        // A second launch changes neither side.
        let mut again = ws.clone();
        sync.apply_to_workspace(&mut again);
        if serde_json::to_value(&again).ok() != serde_json::to_value(&ws).ok() {
            sync_report.problems.push("a second launch changed the Rust settings".into());
        }
        let changed = changed_keys(&after_first, &read_raw(&path));
        if !changed.is_empty() {
            sync_report.problems.push(format!("a second launch wrote {changed:?}"));
        }
        // Writing every bound field (as if all were edited) gives back SwiftUI's own values.
        sync.write_from_workspace(&WorkspaceSettings::default(), &ws);
        let changed: Vec<String> = changed_keys(&after_first, &read_raw(&path))
            .into_iter()
            .filter(|c| !c.starts_with(keys::THUMBNAIL_SCALE))
            .collect();
        if !changed.is_empty() {
            sync_report.problems.push(format!("writing every bound field changed {changed:?}"));
        }
        let shadowed: Vec<String> = read_raw(&overlay).keys().cloned().collect();
        if !shadowed.is_empty() {
            sync_report.problems.push(format!("writing SwiftUI's own values left overlay entries {shadowed:?}"));
        }
        sync_report.finish();
        report.finish();
    }

    #[test]
    #[ignore]
    fn real_data_preference_stores() {
        use crate::swift_transfer_prefs as tp;
        let Some(root) = copy_root() else { return };
        let tmp = TempDir::new("rd_prefs");
        let Some((path, state, defaults)) = fixture(&root, &tmp) else { return };
        let original = read_raw(&path);
        let overlay = state.join("preferences_overlay.json");
        let mut report = Report::new("defaults: preference stores");
        // Compares effective values (the overlay included) with the original preferences.
        // Keys SwiftUI never stored may gain SwiftUI's default; existing values must not change.
        let expect_unchanged = |report: &mut Report, what: &str| {
            report.checked += 1;
            let mut keys: std::collections::BTreeSet<String> = original.keys().cloned().collect();
            keys.extend(read_raw(&path).keys().cloned());
            keys.extend(read_raw(&overlay).keys().cloned());
            let (mut added, mut changed) = (Vec::new(), Vec::new());
            for k in keys {
                let before = original.get(&k).cloned();
                let after = defaults.get(&k).map(|v| serde_json::to_value(v).unwrap());
                if before == after {
                    continue;
                }
                if before.is_none() {
                    added.push(k);
                } else {
                    changed.push(explain(&k, before.as_ref(), after.as_ref()));
                }
            }
            if changed.is_empty() {
                report.semantic_identical += 1;
                if added.is_empty() && read_raw(&path) == original {
                    report.byte_identical += 1;
                }
                if !added.is_empty() {
                    report.notes.push(format!("{what}: wrote keys SwiftUI never stored: {added:?}"));
                }
            } else {
                report.problems.push(format!("{what}: changed {changed:?}, added {added:?}"));
            }
        };

        // Export preferences: read, write back unchanged, then write every field.
        let preset = tp::export_preset_from_swift(&defaults, &crate::export::ExportPreset::default());
        tp::write_export_preset_with(&defaults, &preset, &preset);
        expect_unchanged(&mut report, "export prefs, save without changes");
        let mut base = crate::export::ExportPreset::default();
        base.name = tp::DEFAULTS_PRESET_NAME.to_string();
        tp::write_export_preset_with(&defaults, &base, &preset);
        expect_unchanged(&mut report, "export prefs, every field written back");

        // Import preferences.
        let mut config = crate::ingest::IngestConfig::default();
        tp::apply_import_defaults_with(&defaults, &mut config);
        tp::write_import_options_with(&defaults, &config.clone(), &config);
        expect_unchanged(&mut report, "import prefs, save without changes");
        tp::write_import_options_with(&defaults, &crate::ingest::IngestConfig::default(), &config);
        expect_unchanged(&mut report, "import prefs, every field written back");

        // browserPaneSession.v1: the same tabs give back SwiftUI's exact session.
        let settings = SwiftSettings::new(&defaults);
        if let Some(session) = settings.json_value(keys::BROWSER_PANE_SESSION) {
            match session_tabs_from_json(&session) {
                Some(tabs) => {
                    report.notes.push(format!("browserPaneSession.v1: {} tabs", tabs.tabs.len()));
                    if session_to_json(&tabs, Some(&session)).as_ref() != Some(&session) {
                        report.problems.push("browserPaneSession.v1: same tabs, different session".into());
                    }
                    settings.set_session_tabs(&tabs).unwrap();
                    expect_unchanged(&mut report, "browserPaneSession.v1, same tabs saved");
                }
                None => report.decode_failed.push("browserPaneSession.v1".into()),
            }
            // The split-pane snapshot (tab groups, splits, fractions, bookmarks) is lossless.
            match pane_session_from_json(&session) {
                Some(snapshot) => {
                    report.notes.push(format!("browserPaneSession.v1: {} panes", snapshot.panes.len()));
                    let diff = crate::real_data_tests::json_diff(&session, &snapshot.to_json());
                    if !diff.is_empty() {
                        report.problems.push(format!(
                            "browserPaneSession.v1 snapshot round trip: {:?}",
                            diff.all().collect::<Vec<_>>()
                        ));
                    }
                    if pane_session_to_json(&snapshot, Some(&session)).as_ref() != Some(&session) {
                        report.problems.push("browserPaneSession.v1: same snapshot, different session".into());
                    }
                    settings.set_pane_session(&snapshot).unwrap();
                    expect_unchanged(&mut report, "browserPaneSession.v1, same snapshot saved");
                }
                None => report.decode_failed.push("browserPaneSession.v1 (pane snapshot)".into()),
            }
        }

        // recentFolders / favoriteFolders.
        let raw_count = |key: &str| settings.json_value(key).and_then(|v| v.as_array().map(Vec::len));
        let recent = crate::recent_folders::load(&defaults);
        report.notes.push(format!(
            "recentFolders: {} of {:?} entries decoded",
            recent.len(),
            raw_count(keys::RECENT_FOLDERS)
        ));
        if let Some(favorites) = settings.favorite_folders() {
            report.notes.push(format!(
                "favoriteFolders: {} of {:?} entries decoded",
                favorites.len(),
                raw_count(keys::FAVORITE_FOLDERS)
            ));
            settings.set_favorite_folders(&favorites).unwrap();
            expect_unchanged(&mut report, "favoriteFolders, same list saved");
        }

        // ftpConnections, with a throwaway file keychain (no secrets are read).
        let keychain = crate::keychain::Keychain::file(tmp.join("keychain.json"));
        let ftp_state = tmp.join("ftp-state");
        std::fs::create_dir_all(&ftp_state).unwrap();
        let store = crate::swift_ftp::FtpStore::new(&defaults, &keychain, ftp_state);
        let (dests, migrated) = store.load(&[]);
        report.notes.push(format!(
            "ftpConnections: {} of {:?} connections loaded, migrated: {migrated}",
            dests.len(),
            raw_count(keys::FTP_CONNECTIONS)
        ));
        store.save(&dests);
        expect_unchanged(&mut report, "ftpConnections, same list saved");

        // automation.mcp.authorization.v1: decodes as SwiftUI does and re-encodes to its bytes.
        match defaults.get(crate::mcp_authorization::AUTHORIZATION_DEFAULTS_KEY) {
            Some(DefaultsValue::Data(data)) => match crate::mcp_authorization_edit::decode_record(&data.bytes) {
                Ok(record) => {
                    report.checked += 1;
                    let back = crate::mcp_authorization_edit::encode_record(&record);
                    if back == data.bytes {
                        report.byte_identical += 1;
                        report.semantic_identical += 1;
                    } else {
                        report.notes.push(format!(
                            "automation.mcp.authorization.v1: re-encoded bytes differ at {}",
                            crate::real_data_tests::first_difference(&data.bytes, &back)
                        ));
                    }
                    report.notes.push(format!(
                        "automation.mcp.authorization.v1: {} roots, revision: {}",
                        record.roots.len(),
                        record.authorization_revision.is_some()
                    ));
                    let config = crate::mcp_authorization::McpAuthorizationConfig::from_bytes(Some(data.bytes.clone()));
                    report.notes.push(format!("MCP helper read check: {:?}", config.check_read().err()));
                }
                Err(e) => report.decode_failed.push(format!("automation.mcp.authorization.v1: {}", e.message())),
            },
            Some(other) => report.problems.push(format!("automation.mcp.authorization.v1 is {}", describe(&other))),
            None => report.notes.push("automation.mcp.authorization.v1: absent".into()),
        }

        // approvedList.*: read and save the same mode.
        let approved: Vec<&String> = original.keys().filter(|k| k.starts_with("approvedList.")).collect();
        report.notes.push(format!("approvedList keys: {approved:?}"));
        if let Some(mode) = crate::approved_keywords_settings::load_mode(&defaults) {
            crate::approved_keywords_settings::save_mode(&defaults, mode);
            expect_unchanged(&mut report, "approvedList mode, same mode saved");
        }
        let bypass = crate::approved_keywords_settings::allow_structured_bypass(&defaults);
        crate::approved_keywords_settings::save_allow_structured_bypass(&defaults, bypass);
        expect_unchanged(&mut report, "approvedList bypass, same value saved");

        // keyboardShortcutProfile.v1: loading writes nothing.
        let present = original.contains_key(crate::keyboard::registry::STORAGE_KEY);
        let registry = crate::keyboard::registry::Registry::load(
            crate::keyboard::registry::Store::Owned(SwiftDefaults::json_file(&path)),
            crate::keyboard::KeyOs::current(),
        );
        report.notes.push(format!(
            "keyboardShortcutProfile.v1 present: {present}, presets: {}",
            registry.preset_names().len()
        ));
        expect_unchanged(&mut report, "keyboardShortcutProfile.v1, load");
        report.finish();
    }
}
