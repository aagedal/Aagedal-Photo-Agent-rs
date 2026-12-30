//! SwiftUI's local-automation authorization record (`MCPAuthorizationConfiguration` and
//! `MCPAuthorizationStore.authorizeExistingPath` in `Services/Automation/MCPServerCore.swift`),
//! for the MCP planning and template tools.
//!
//! The record is a JSON `Data` blob under `automation.mcp.authorization.v1` in SwiftUI's
//! preferences domain: `{schemaVersion: 1, isEnabled, allowsTeamCreation?,
//! allowsPlanningMutations?, roots: [{id, displayName, canonicalPath, identity: {device, inode},
//! bookmarkData?}]}`.
//!
//! - **Reads** need `isEnabled` once the record exists. With no record at all (a Rust-only
//!   install) reads stay open and any existing absolute path is accepted, as in
//!   [`crate::mcp_teams`].
//! - **Planning writes** need `isEnabled` and `allowsPlanningMutations`; an absent record denies
//!   them, like SwiftUI.
//! - **Paths** must sit inside an authorized root whose device and inode still match, with no
//!   symlinks, `..` or private app folders on the way (SwiftUI `authorizeExistingPath`).
//!
//! Depends only on [`crate::swift_defaults`] and external crates, so the MCP binary can include
//! it with `#[path]`.

#![allow(dead_code)]

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

/// SwiftUI `MCPServerConstants.configurationKey`.
pub const AUTHORIZATION_DEFAULTS_KEY: &str = "automation.mcp.authorization.v1";

/// SwiftUI `MCPAuthorizationError`. The code is the Swift case name, which is what SwiftUI's
/// helper reports (`String(describing: error)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorizationError {
    Disabled,
    InvalidConfiguration,
    RelativePath,
    Traversal,
    Unavailable,
    RootChanged,
    OutsideAuthorizedRoots,
    AliasOrSymbolicLink,
    SpecialFile,
    PrivateAppStorage,
}

impl AuthorizationError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::InvalidConfiguration => "invalidConfiguration",
            Self::RelativePath => "relativePath",
            Self::Traversal => "traversal",
            Self::Unavailable => "unavailable",
            Self::RootChanged => "rootChanged",
            Self::OutsideAuthorizedRoots => "outsideAuthorizedRoots",
            Self::AliasOrSymbolicLink => "aliasOrSymbolicLink",
            Self::SpecialFile => "specialFile",
            Self::PrivateAppStorage => "privateAppStorage",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Disabled => "Local automation is disabled in Photo Agent Settings.",
            Self::InvalidConfiguration => "The local automation authorization record is invalid.",
            Self::RelativePath => "Relative paths are not accepted.",
            Self::Traversal => "Parent-directory path traversal is not accepted.",
            Self::Unavailable => "The target is unavailable.",
            Self::RootChanged => {
                "An authorized folder changed identity and must be authorized again."
            }
            Self::OutsideAuthorizedRoots => {
                "The target is outside the explicitly authorized folders."
            }
            Self::AliasOrSymbolicLink => {
                "Aliases and symbolic links are not accepted as automation targets."
            }
            Self::SpecialFile => "Only regular files and directories can be automation targets.",
            Self::PrivateAppStorage => {
                "Photo Agent private storage cannot be used as an automation target."
            }
        }
    }
}

/// One explicitly authorized folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedRoot {
    /// Lowercase UUID, as SwiftUI's helper reports `rootID`.
    pub id: String,
    pub canonical_path: PathBuf,
    pub device: u64,
    pub inode: u64,
}

/// An authorized existing path (SwiftUI `MCPAuthorizedTarget`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedTarget {
    pub path: PathBuf,
    /// `None` when there is no authorization record (Rust-only install).
    pub root_id: Option<String>,
    pub is_directory: bool,
}

/// The parts of `MCPAuthorizationConfiguration` the Rust helper consults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpAuthorizationConfig {
    /// False when the preference does not exist (Rust-only install).
    pub configured: bool,
    pub is_enabled: bool,
    pub allows_team_creation: bool,
    pub allows_planning_mutations: bool,
    pub roots: Vec<AuthorizedRoot>,
    /// The stored bytes, to tell whether the record changed during a write.
    raw: Option<Vec<u8>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(default)]
    schema_version: i64,
    #[serde(default)]
    is_enabled: bool,
    #[serde(default)]
    allows_team_creation: Option<bool>,
    #[serde(default)]
    allows_planning_mutations: Option<bool>,
    #[serde(default)]
    roots: Vec<RootRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RootRecord {
    id: String,
    canonical_path: String,
    identity: Identity,
}

#[derive(Deserialize)]
struct Identity {
    device: u64,
    inode: u64,
}

impl McpAuthorizationConfig {
    /// Reads SwiftUI's record from its preferences (or the data-dir `defaults.json`).
    pub fn load() -> Self {
        let defaults = crate::swift_defaults::shared();
        defaults.refresh();
        let bytes = defaults
            .data(AUTHORIZATION_DEFAULTS_KEY)
            .or_else(|| defaults.string(AUTHORIZATION_DEFAULTS_KEY).map(String::into_bytes));
        Self::from_bytes(bytes)
    }

    /// Parses a stored record; `None` is "no record". An unreadable or newer record denies
    /// everything, like SwiftUI.
    pub fn from_bytes(bytes: Option<Vec<u8>>) -> Self {
        let Some(bytes) = bytes else {
            return Self::default();
        };
        let denied = Self { configured: true, raw: Some(bytes.clone()), ..Self::default() };
        let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
            return denied;
        };
        if record.schema_version != 1 {
            return denied;
        }
        Self {
            configured: true,
            is_enabled: record.is_enabled,
            allows_team_creation: record.is_enabled && record.allows_team_creation == Some(true),
            allows_planning_mutations: record.is_enabled
                && record.allows_planning_mutations == Some(true),
            roots: record
                .roots
                .into_iter()
                .map(|r| AuthorizedRoot {
                    id: r.id.to_ascii_lowercase(),
                    canonical_path: PathBuf::from(r.canonical_path),
                    device: r.identity.device,
                    inode: r.identity.inode,
                })
                .collect(),
            raw: Some(bytes),
        }
    }

    /// Reads require `isEnabled` once a record exists.
    pub fn check_read(&self) -> Result<(), AuthorizationError> {
        if self.configured && !self.is_enabled {
            return Err(AuthorizationError::Disabled);
        }
        Ok(())
    }

    /// True when `other` is the same stored record (SwiftUI re-checks it just before writing).
    pub fn same_record(&self, other: &Self) -> bool {
        self.raw == other.raw
    }

    /// SwiftUI `authorizeExistingPath`.
    pub fn authorize_existing_path(&self, path: &str) -> Result<AuthorizedTarget, AuthorizationError> {
        self.check_read()?;
        if path.contains('\0') || path.len() > 4096 {
            return Err(AuthorizationError::Traversal);
        }
        let candidate = Path::new(path);
        if !candidate.is_absolute() {
            return Err(AuthorizationError::RelativePath);
        }
        if candidate.components().any(|c| c == Component::ParentDir) {
            return Err(AuthorizationError::Traversal);
        }
        let candidate = lexically_normalized(candidate);
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            return Err(AuthorizationError::Unavailable);
        };
        if !self.configured {
            if meta.file_type().is_symlink() {
                return Err(AuthorizationError::AliasOrSymbolicLink);
            }
            if !meta.is_dir() && !meta.is_file() {
                return Err(AuthorizationError::SpecialFile);
            }
            return Ok(AuthorizedTarget {
                path: candidate,
                root_id: None,
                is_directory: meta.is_dir(),
            });
        }
        let mut saw_changed_root = false;
        for root in &self.roots {
            let root_path = lexically_normalized(&root.canonical_path);
            let Ok(relative) = candidate.strip_prefix(&root_path) else {
                continue;
            };
            if !root_still_matches(root, &root_path) {
                saw_changed_root = true;
                continue;
            }
            let resolved = std::fs::canonicalize(&candidate).map_err(|_| AuthorizationError::Unavailable)?;
            if !resolved.starts_with(&root_path) {
                return Err(AuthorizationError::AliasOrSymbolicLink);
            }
            let components: Vec<String> = relative
                .components()
                .filter_map(|c| match c {
                    Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect();
            if components.iter().any(|c| is_private_app_component(c)) {
                return Err(AuthorizationError::PrivateAppStorage);
            }
            let mut cursor = root_path.clone();
            for component in &components {
                cursor.push(component);
                let item = std::fs::symlink_metadata(&cursor).map_err(|_| AuthorizationError::Unavailable)?;
                if item.file_type().is_symlink() {
                    return Err(AuthorizationError::AliasOrSymbolicLink);
                }
            }
            if !meta.is_dir() && !meta.is_file() {
                return Err(AuthorizationError::SpecialFile);
            }
            if meta.is_file() && link_count(&meta) != 1 {
                return Err(AuthorizationError::AliasOrSymbolicLink);
            }
            return Ok(AuthorizedTarget {
                path: candidate,
                root_id: Some(root.id.clone()),
                is_directory: meta.is_dir(),
            });
        }
        Err(if saw_changed_root {
            AuthorizationError::RootChanged
        } else {
            AuthorizationError::OutsideAuthorizedRoots
        })
    }
}

/// `URL.standardizedFileURL` for an absolute path: drops `.` and duplicate separators.
fn lexically_normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// SwiftUI `revalidate(_:at:)`: the root is still a real directory with the same identity.
fn root_still_matches(root: &AuthorizedRoot, root_path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(root_path) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    if std::fs::canonicalize(root_path).ok().as_deref() != Some(root_path) {
        return false;
    }
    identity(&meta) == Some((root.device, root.inode))
}

#[cfg(unix)]
fn identity(meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn identity(_meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn link_count(meta: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(meta)
}

#[cfg(not(unix))]
fn link_count(_meta: &std::fs::Metadata) -> u64 {
    1
}

/// SwiftUI `isPrivateAppComponent`.
pub fn is_private_app_component(component: &str) -> bool {
    let normalized = component.to_lowercase();
    matches!(
        normalized.as_str(),
        ".photo_metadata" | ".face_data" | ".photo_analysis" | ".photo_versions"
    ) || [".aagedal-photo-agent", ".copy-metadata-", ".relocate-", ".caption-recovery-"]
        .iter()
        .any(|p| normalized.starts_with(p))
}

/// A record authorizing `roots` (canonical paths), for tests.
#[cfg(test)]
pub fn test_record(is_enabled: bool, planning: bool, roots: &[&Path]) -> Vec<u8> {
    let roots: Vec<serde_json::Value> = roots
        .iter()
        .map(|root| {
            let canonical = std::fs::canonicalize(root).unwrap();
            let meta = std::fs::metadata(&canonical).unwrap();
            let (device, inode) = identity(&meta).unwrap_or((0, 0));
            serde_json::json!({
                "id": "0F2C3D4E-5A6B-4C7D-8E9F-0A1B2C3D4E5F",
                "displayName": "Test",
                "canonicalPath": canonical.to_string_lossy(),
                "identity": { "device": device, "inode": inode },
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 1,
        "isEnabled": is_enabled,
        "allowsPlanningMutations": planning,
        "roots": roots,
    }))
    .unwrap()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa_mcp_auth_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    }

    #[test]
    fn records_gate_reads_writes_and_paths_like_swiftui() {
        let open = McpAuthorizationConfig::from_bytes(None);
        assert!(open.check_read().is_ok());
        assert!(!open.allows_planning_mutations);

        let root = tmp("roots");
        let inside = root.join("Shoot");
        std::fs::create_dir_all(inside.join(".face_data")).unwrap();
        let outside = tmp("outside");

        let disabled = McpAuthorizationConfig::from_bytes(Some(test_record(false, true, &[&root])));
        assert_eq!(disabled.check_read(), Err(AuthorizationError::Disabled));
        assert!(!disabled.allows_planning_mutations);

        let config = McpAuthorizationConfig::from_bytes(Some(test_record(true, true, &[&root])));
        assert!(config.allows_planning_mutations);
        let target = config.authorize_existing_path(inside.to_str().unwrap()).unwrap();
        assert!(target.is_directory);
        assert_eq!(target.root_id.as_deref(), Some("0f2c3d4e-5a6b-4c7d-8e9f-0a1b2c3d4e5f"));
        assert_eq!(
            config.authorize_existing_path(outside.to_str().unwrap()),
            Err(AuthorizationError::OutsideAuthorizedRoots)
        );
        assert_eq!(
            config.authorize_existing_path(inside.join(".face_data").to_str().unwrap()),
            Err(AuthorizationError::PrivateAppStorage)
        );
        assert_eq!(config.authorize_existing_path("Shoot"), Err(AuthorizationError::RelativePath));
        let traversal = format!("{}/../x", inside.display());
        assert_eq!(config.authorize_existing_path(&traversal), Err(AuthorizationError::Traversal));
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        assert_eq!(
            config.authorize_existing_path(root.join("link").to_str().unwrap()),
            Err(AuthorizationError::AliasOrSymbolicLink)
        );

        let garbage = McpAuthorizationConfig::from_bytes(Some(b"{".to_vec()));
        assert!(garbage.configured && !garbage.is_enabled);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
