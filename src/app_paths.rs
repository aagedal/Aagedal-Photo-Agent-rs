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
            return dir;
        }
        self.local_dir()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
