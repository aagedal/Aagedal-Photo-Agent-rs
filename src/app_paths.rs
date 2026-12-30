//! On-disk locations shared with the SwiftUI app.
//!
//! The Rust app is a transparent upgrade from the SwiftUI macOS app. It reads and writes the
//! same libraries (Lists, Known People, Teams, Templates, Watermarks), the same per-folder
//! sidecars (`.face_data/`, `.photo_metadata/`, …) and the same preference keys (see
//! [`crate::swift_defaults`]). A user can switch apps, or switch back, and continue where
//! they left off.
//!
//! Every new piece of persisted state should resolve its location through this module rather
//! than `crate::templates::app_config_dir()`, which is the legacy Rust-only directory. Keep
//! reading legacy files only as a one-time migration source.

#![allow(dead_code)] // Foundation API; consumers land incrementally.

use std::path::PathBuf;

/// The SwiftUI app's bundle identifier, which is also its `UserDefaults` domain.
pub const BUNDLE_ID: &str = "aagedal.Aagedal-Photo-Agent";

/// Overrides the shared data directory. Tests, sandboxes and portable installs set it.
///
/// When set:
/// - [`swift_app_support_dir`] returns this directory;
/// - [`swift_secondary_support_dir`] returns `<dir>/AagedalPhotoAgent`;
/// - the iCloud container is ignored;
/// - [`crate::swift_defaults`] stores preferences in `<dir>/defaults.json` instead of the
///   SwiftUI app's real preferences domain.
///
/// Set it in any test that persists app-level data, so tests never touch a real user's
/// SwiftUI data.
pub const DATA_DIR_ENV: &str = "AAGEDAL_PHOTO_AGENT_DATA_DIR";

/// Folder name of the SwiftUI app's iCloud ubiquity container under `~/Library/Mobile Documents`.
pub const ICLOUD_CONTAINER_DIR_NAME: &str = "iCloud~aagedal~Aagedal-Photo-Agent";

/// The value of [`DATA_DIR_ENV`], if set and non-empty.
pub fn data_dir_override() -> Option<PathBuf> {
    std::env::var_os(DATA_DIR_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The SwiftUI app's main data directory.
///
/// SwiftUI: `FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)
/// .first!.appendingPathComponent("Aagedal Photo Agent")`.
///
/// - macOS: `~/Library/Application Support/Aagedal Photo Agent`
/// - Linux: `$XDG_DATA_HOME/Aagedal Photo Agent` (usually `~/.local/share/…`)
/// - Windows: `%APPDATA%\Aagedal Photo Agent`
pub fn swift_app_support_dir() -> PathBuf {
    if let Some(dir) = data_dir_override() {
        return dir;
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Aagedal Photo Agent")
}

/// The SwiftUI app's second data directory, `…/Application Support/AagedalPhotoAgent`.
/// It holds `mission_plans.json` and `WebDownloads/`.
pub fn swift_secondary_support_dir() -> PathBuf {
    if let Some(dir) = data_dir_override() {
        return dir.join("AagedalPhotoAgent");
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("AagedalPhotoAgent")
}

/// Directory for Rust-only state that has no SwiftUI equivalent, such as the preferences sync
/// overlay, map tile cache and migration markers. It is the legacy Rust config directory
/// (`crate::templates::app_config_dir()`), or `<override>/rust-state` when [`DATA_DIR_ENV`]
/// is set.
pub fn rust_state_dir() -> PathBuf {
    if let Some(dir) = data_dir_override() {
        return dir.join("rust-state");
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("aagedal-photo-agent")
}

/// `Documents/` inside the SwiftUI app's iCloud ubiquity container, if it exists on this
/// machine. macOS only. Always `None` when [`DATA_DIR_ENV`] is set.
pub fn icloud_documents_dir() -> Option<PathBuf> {
    if data_dir_override().is_some() {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let dir = dirs::home_dir()?
            .join("Library")
            .join("Mobile Documents")
            .join(ICLOUD_CONTAINER_DIR_NAME)
            .join("Documents");
        dir.is_dir().then_some(dir)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// A library the SwiftUI app can keep either locally or in its iCloud container, chosen per
/// library by a `UserDefaults` flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SharedLibrary {
    /// Keyword lists and Person Names: `Lists/{structured,quick,approved}`.
    Lists,
    /// Known People: `KnownPeople/{people,thumbnails,embedding_thumbnails}`.
    KnownPeople,
    /// Teams library: `Teams/teams/<UUID>.json`.
    Teams,
    /// Metadata templates (`Templates/<UUID>.json`) and develop templates (`Templates/Develop`).
    Templates,
    /// Watermark library: `Watermarks/items`.
    Watermarks,
}

impl SharedLibrary {
    pub const ALL: [SharedLibrary; 5] = [
        SharedLibrary::Lists,
        SharedLibrary::KnownPeople,
        SharedLibrary::Teams,
        SharedLibrary::Templates,
        SharedLibrary::Watermarks,
    ];

    /// The library's folder name, the same locally and in the iCloud container.
    pub fn folder_name(self) -> &'static str {
        match self {
            SharedLibrary::Lists => "Lists",
            SharedLibrary::KnownPeople => "KnownPeople",
            SharedLibrary::Teams => "Teams",
            SharedLibrary::Templates => "Templates",
            SharedLibrary::Watermarks => "Watermarks",
        }
    }

    /// The `UserDefaults` key that is true when SwiftUI keeps this library in iCloud.
    pub fn icloud_defaults_key(self) -> &'static str {
        match self {
            SharedLibrary::Lists => "keywordLists.iCloudEnabled",
            SharedLibrary::KnownPeople => "knownPeople.iCloudEnabled",
            SharedLibrary::Teams => "teams.iCloudEnabled",
            SharedLibrary::Templates => "templates.iCloudEnabled",
            SharedLibrary::Watermarks => "watermarks.iCloudEnabled",
        }
    }

    /// The local copy: `<swift_app_support_dir>/<folder>`.
    pub fn local_dir(self) -> PathBuf {
        swift_app_support_dir().join(self.folder_name())
    }

    /// The iCloud copy: `<iCloud container>/Documents/<folder>`, if the container exists.
    pub fn icloud_dir(self) -> Option<PathBuf> {
        icloud_documents_dir().map(|dir| dir.join(self.folder_name()))
    }

    /// True when the SwiftUI preference says this library lives in iCloud.
    pub fn icloud_enabled(self) -> bool {
        crate::swift_defaults::shared()
            .bool(self.icloud_defaults_key())
            .unwrap_or(false)
    }

    /// The directory the library currently lives in. This is the iCloud copy when the library's
    /// iCloud flag is on and the container exists on this machine; otherwise the local copy.
    ///
    /// Files in iCloud Drive can be evicted to `.<name>.icloud` placeholders. Readers should
    /// treat a placeholder as "present but not downloaded", not as missing data, and must never
    /// overwrite a library whose files could not be read.
    pub fn dir(self) -> PathBuf {
        if self.icloud_enabled()
            && let Some(dir) = self.icloud_dir()
        {
            if self == SharedLibrary::KnownPeople {
                return known_people_cloud_storage_dir(&dir).unwrap_or_else(|| self.local_dir());
            }
            return dir;
        }
        self.local_dir()
    }
}

/// `KnownPeopleCloudGenerationPointer.fileName`: points the iCloud Known People root at one
/// immutable generation directory.
pub const KNOWN_PEOPLE_GENERATION_POINTER: &str = "current-generation.json";
/// `KnownPeopleManagedStoreState.fileName`: marks a managed (digest-verified) Known People root.
pub const KNOWN_PEOPLE_MANAGED_STATE: &str = ".aagedal-known-people-state.json";

/// SwiftUI `ICloudSyncCoordinator.storageURL(syncEnabled:)` for Known People.
///
/// - No `current-generation.json` in the cloud root: the cloud root itself.
/// - A readable pointer whose `generations/<lowercase id>` directory exists: that generation.
/// - A pointer that can't be resolved: the generation this Mac last resolved
///   (`knownPeople.iCloudGenerationID`) if its directory exists, else `None` (use the local
///   library), so retired root records are never reactivated.
///
/// SwiftUI additionally verifies the generation's managed-store digests; this only checks the
/// pointer's shape and that the directory exists.
fn known_people_cloud_storage_dir(cloud: &std::path::Path) -> Option<PathBuf> {
    let pointer = cloud.join(KNOWN_PEOPLE_GENERATION_POINTER);
    if !pointer.exists() {
        return Some(cloud.to_path_buf());
    }
    let generations = cloud.join("generations");
    let from_pointer = std::fs::read(&pointer)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|v| {
            (v.get("format")?.as_str()? == "aagedal-known-people-cloud-generation"
                && v.get("schemaVersion")?.as_i64()? == 1)
                .then(|| v.get("generationID")?.as_str().map(str::to_string))
                .flatten()
        })
        .filter(|id| is_lowercase_uuid(id))
        .map(|id| generations.join(id))
        .filter(|dir| dir.is_dir());
    if from_pointer.is_some() {
        return from_pointer;
    }
    crate::swift_defaults::shared()
        .string("knownPeople.iCloudGenerationID")
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .map(|id| generations.join(id))
        .filter(|dir| dir.is_dir())
}

fn is_lowercase_uuid(s: &str) -> bool {
    uuid::Uuid::parse_str(s)
        .map(|u| u.hyphenated().to_string() == s)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_people_cloud_root_follows_generation_pointer() {
        let root = std::env::temp_dir().join(format!("apa_kp_gen_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(known_people_cloud_storage_dir(&root), Some(root.clone()));
        let id = "0a1b2c3d-0000-4000-8000-00000000abcd";
        std::fs::create_dir_all(root.join("generations").join(id)).unwrap();
        std::fs::write(
            root.join(KNOWN_PEOPLE_GENERATION_POINTER),
            format!(r#"{{"format":"aagedal-known-people-cloud-generation","schemaVersion":1,"generationID":"{id}","libraryID":"{id}","revision":"r","coreRevision":"c","managedProjectionSHA256":"x"}}"#),
        )
        .unwrap();
        assert_eq!(
            known_people_cloud_storage_dir(&root),
            Some(root.join("generations").join(id))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn library_folder_names_and_keys_match_swiftui() {
        assert_eq!(SharedLibrary::Lists.folder_name(), "Lists");
        assert_eq!(SharedLibrary::KnownPeople.folder_name(), "KnownPeople");
        assert_eq!(SharedLibrary::Teams.icloud_defaults_key(), "teams.iCloudEnabled");
        assert_eq!(
            SharedLibrary::Lists.icloud_defaults_key(),
            "keywordLists.iCloudEnabled"
        );
    }
}
