//! Editing SwiftUI's local-automation authorization record from Settings › Automation
//! (SwiftUI `MCPAuthorizationStore` and `AutomationSettingsModel` @ 8fce56c6). The MCP helpers
//! read the record through [`crate::mcp_authorization`]; only the app writes it.
//!
//! The record grants a local AI client access to folders, so the editor follows SwiftUI exactly:
//!
//! - **Decoding is as strict as Swift's `JSONDecoder`**: `schemaVersion` (must be 1),
//!   `isEnabled` and `roots` are required; root ids and `authorizationRevision` must be
//!   hyphenated UUIDs; `bookmarkData` must be base64. A record that doesn't decode can't be
//!   edited ("The local automation authorization record is invalid."), as in SwiftUI, so Rust
//!   never turns a record SwiftUI denies into one it accepts.
//! - **Every change reloads first** and saves the whole record with a fresh
//!   `authorizationRevision`, which tells SwiftUI's review lists that grants changed.
//! - **Encoding matches `JSONEncoder()`**: compact, nil optionals left out, UUIDs uppercase,
//!   `Data` as base64, `/` escaped as `\/`. Unknown keys are dropped, as Swift's
//!   decode-and-encode drops them. Keys are written in declaration order; SwiftUI's own
//!   unsorted `JSONEncoder()` uses hash order, which changes per launch, so only the decoded
//!   record (not its bytes) is comparable across the two apps.
//! - **Writing** refreshes the domain, sets the `Data` value and synchronizes, and drops the
//!   unsaved value if that fails ([`crate::swift_defaults::SwiftDefaults::write_authority_data`]).
//! - **Adding a folder** applies `validatedCanonicalRoot`: an absolute, existing directory, not
//!   `/`, no Photo Agent private folder anywhere in the path, no symlink anywhere on it (the
//!   path must equal its resolved form, with Foundation's `/private` rule), identity from
//!   `lstat`. A folder already granted is replaced, and roots stay in Finder order.
//!
//! Rust writes no `bookmarkData` for new folders. SwiftUI creates one with `try?` and never
//! reads it back, so leaving it out is a valid record; existing bookmarks are kept.

use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::mcp_authorization::{AUTHORIZATION_DEFAULTS_KEY, AuthorizationError, is_private_app_component};
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};

/// SwiftUI `MCPAuthorizationConfiguration.schemaVersion`.
pub const SCHEMA_VERSION: i64 = 1;

/// SwiftUI `MCPAuthorizationConfiguration`, field for field and in declaration order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizationRecord {
    pub schema_version: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_uuid"
    )]
    pub authorization_revision: Option<String>,
    pub is_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_team_creation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_planning_mutations: Option<bool>,
    pub roots: Vec<AuthorizedRootRecord>,
}

impl Default for AuthorizationRecord {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            authorization_revision: None,
            is_enabled: false,
            allows_team_creation: None,
            allows_planning_mutations: None,
            roots: Vec::new(),
        }
    }
}

/// SwiftUI `MCPAuthorizedRoot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedRootRecord {
    #[serde(deserialize_with = "required_uuid")]
    pub id: String,
    pub display_name: String,
    pub canonical_path: String,
    pub identity: FileIdentity,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "base64_data",
        deserialize_with = "optional_base64_data"
    )]
    pub bookmark_data: Option<Vec<u8>>,
}

/// SwiftUI `MCPFileIdentity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    pub device: u64,
    pub inode: u64,
}

/// Why an automation setting couldn't be changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    Authorization(AuthorizationError),
    /// SwiftUI `MCPAuthorizationError.rootTooBroad`.
    RootTooBroad,
    /// SwiftUI `MCPAuthorizationStore.PersistenceError`.
    WriteFailed,
}

impl EditError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Authorization(e) => e.message(),
            Self::RootTooBroad => "The filesystem root cannot be authorized for local automation.",
            Self::WriteFailed => "The automation settings couldn't be saved.",
        }
    }
}

impl From<AuthorizationError> for EditError {
    fn from(e: AuthorizationError) -> Self {
        Self::Authorization(e)
    }
}

const INVALID: EditError = EditError::Authorization(AuthorizationError::InvalidConfiguration);

/// `UUID(uuidString:)`: 8-4-4-4-12 hex digits.
fn is_swift_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn required_uuid<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let s = String::deserialize(d)?;
    if !is_swift_uuid(&s) {
        return Err(serde::de::Error::custom("invalid UUID"));
    }
    Ok(s.to_ascii_uppercase())
}

fn optional_uuid<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<String>::deserialize(d)? {
        None => Ok(None),
        Some(s) if is_swift_uuid(&s) => Ok(Some(s.to_ascii_uppercase())),
        Some(_) => Err(serde::de::Error::custom("invalid UUID")),
    }
}

fn base64_data<S: Serializer>(data: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
    match data {
        Some(bytes) => s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes)),
        None => s.serialize_none(),
    }
}

fn optional_base64_data<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
    match Option::<String>::deserialize(d)? {
        None => Ok(None),
        Some(s) => base64::engine::general_purpose::STANDARD
            .decode(s.as_bytes())
            .map(Some)
            .map_err(|_| serde::de::Error::custom("invalid base64 data")),
    }
}

/// A new UUID as Swift's `UUID().uuidString` writes it.
fn new_swift_uuid() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string().to_ascii_uppercase()
}

/// Decodes a stored record like `MCPAuthorizationStore.load()`.
pub fn decode_record(bytes: &[u8]) -> Result<AuthorizationRecord, EditError> {
    let record: AuthorizationRecord = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if record.schema_version != SCHEMA_VERSION {
        return Err(INVALID);
    }
    Ok(record)
}

/// Encodes a record the way `JSONEncoder()` does.
pub fn encode_record(record: &AuthorizationRecord) -> Vec<u8> {
    let json = serde_json::to_string(record).expect("the authorization record always encodes");
    // `/` only occurs inside strings in JSON, so escaping every one is what JSONEncoder does.
    json.replace('/', "\\/").into_bytes()
}

/// The current record, read fresh: the default (disabled, no folders) when there is none.
pub fn load_record(defaults: &SwiftDefaults) -> Result<AuthorizationRecord, EditError> {
    defaults.refresh();
    match defaults.get(AUTHORIZATION_DEFAULTS_KEY) {
        None => Ok(AuthorizationRecord::default()),
        Some(DefaultsValue::Data(data)) => decode_record(&data.bytes),
        // SwiftUI only accepts `Data` here.
        Some(_) => Err(INVALID),
    }
}

/// `MCPAuthorizationStore.save`: a fresh revision, then the SwiftUI-style write.
fn save_record(defaults: &SwiftDefaults, mut record: AuthorizationRecord) -> Result<AuthorizationRecord, EditError> {
    if record.schema_version != SCHEMA_VERSION {
        return Err(INVALID);
    }
    record.authorization_revision = Some(new_swift_uuid());
    defaults
        .write_authority_data(AUTHORIZATION_DEFAULTS_KEY, encode_record(&record))
        .map_err(|_| EditError::WriteFailed)?;
    Ok(record)
}

/// Reloads, changes and saves the record (each SwiftUI setter does exactly this).
fn modify(
    defaults: &SwiftDefaults,
    change: impl FnOnce(&mut AuthorizationRecord) -> Result<(), EditError>,
) -> Result<AuthorizationRecord, EditError> {
    let mut record = load_record(defaults)?;
    change(&mut record)?;
    save_record(defaults, record)
}

/// "Enable local automation".
pub fn set_enabled(defaults: &SwiftDefaults, enabled: bool) -> Result<AuthorizationRecord, EditError> {
    modify(defaults, |r| {
        r.is_enabled = enabled;
        Ok(())
    })
}

/// "Allow team creation and updates".
pub fn set_team_creation(defaults: &SwiftDefaults, enabled: bool) -> Result<AuthorizationRecord, EditError> {
    modify(defaults, |r| {
        r.allows_team_creation = Some(enabled);
        Ok(())
    })
}

/// "Allow mission planning creation and updates".
pub fn set_planning_mutations(
    defaults: &SwiftDefaults,
    enabled: bool,
) -> Result<AuthorizationRecord, EditError> {
    modify(defaults, |r| {
        r.allows_planning_mutations = Some(enabled);
        Ok(())
    })
}

/// "Add Folder…" (`addRoot`).
pub fn add_root(defaults: &SwiftDefaults, folder: &Path) -> Result<AuthorizationRecord, EditError> {
    let canonical = validated_canonical_root(folder)?;
    let identity = lstat_identity(&canonical)?;
    let canonical_path = canonical.to_str().ok_or(AuthorizationError::Unavailable)?.to_string();
    let display_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| canonical_path.clone());
    let root = AuthorizedRootRecord {
        id: new_swift_uuid(),
        display_name,
        canonical_path,
        identity,
        bookmark_data: None,
    };
    modify(defaults, move |r| {
        r.roots.retain(|existing| existing.canonical_path != root.canonical_path);
        r.roots.push(root);
        r.roots.sort_by(|a, b| crate::jersey_review::finder_compare(&a.canonical_path, &b.canonical_path));
        Ok(())
    })
}

/// "Remove" (`removeRoot(id:)`).
pub fn remove_root(defaults: &SwiftDefaults, id: &str) -> Result<AuthorizationRecord, EditError> {
    let id = id.to_ascii_uppercase();
    modify(defaults, |r| {
        r.roots.retain(|root| root.id != id);
        Ok(())
    })
}

/// SwiftUI `validatedCanonicalRoot`.
fn validated_canonical_root(folder: &Path) -> Result<PathBuf, EditError> {
    if !folder.is_absolute() {
        return Err(AuthorizationError::RelativePath.into());
    }
    if folder.components().any(|c| c == Component::ParentDir) {
        return Err(AuthorizationError::Traversal.into());
    }
    let presented: PathBuf = folder.components().filter(|c| *c != Component::CurDir).collect();
    if presented == Path::new("/") {
        return Err(EditError::RootTooBroad);
    }
    if presented.components().any(|c| match c {
        Component::Normal(name) => is_private_app_component(&name.to_string_lossy()),
        _ => false,
    }) {
        return Err(AuthorizationError::PrivateAppStorage.into());
    }
    let meta = std::fs::symlink_metadata(&presented).map_err(|_| AuthorizationError::Unavailable)?;
    if meta.file_type().is_symlink() {
        return Err(AuthorizationError::AliasOrSymbolicLink.into());
    }
    if !meta.is_dir() {
        return Err(AuthorizationError::SpecialFile.into());
    }
    let resolved = std::fs::canonicalize(&presented).map_err(|_| AuthorizationError::Unavailable)?;
    // Both the Rust helper (plain `realpath`) and SwiftUI (`resolvingSymlinksInPath`, which
    // also drops a leading `/private` when the shorter path exists) must see the same path.
    if resolved != presented || foundation_resolved(&resolved) != presented {
        return Err(AuthorizationError::AliasOrSymbolicLink.into());
    }
    Ok(presented)
}

/// Foundation's `/private` rule for `resolvingSymlinksInPath`.
fn foundation_resolved(resolved: &Path) -> PathBuf {
    if let Ok(rest) = resolved.strip_prefix("/private")
        && rest.components().next().is_some()
    {
        let stripped = Path::new("/").join(rest);
        if stripped.exists() {
            return stripped;
        }
    }
    resolved.to_path_buf()
}

#[cfg(unix)]
fn lstat_identity(path: &Path) -> Result<FileIdentity, EditError> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).map_err(|_| AuthorizationError::Unavailable)?;
    Ok(FileIdentity { device: meta.dev(), inode: meta.ino() })
}

#[cfg(not(unix))]
fn lstat_identity(_path: &Path) -> Result<FileIdentity, EditError> {
    Err(AuthorizationError::Unavailable.into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::mcp_authorization::McpAuthorizationConfig;

    /// A scratch directory inside the build tree. The system temp dir sits under `/var`, a
    /// symlink, which the record rightly refuses to authorize.
    fn scratch(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-scratch")
            .join(format!("mcp_auth_edit_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    }

    fn temp_defaults(dir: &Path) -> SwiftDefaults {
        SwiftDefaults::json_file(dir.join("defaults.json"))
    }

    fn stored(defaults: &SwiftDefaults) -> Vec<u8> {
        defaults.refresh();
        defaults.data(AUTHORIZATION_DEFAULTS_KEY).unwrap()
    }

    #[test]
    fn records_round_trip_in_json_encoder_form() {
        // What SwiftUI's JSONEncoder writes for a record with one folder and a bookmark.
        let swift = br#"{"schemaVersion":1,"authorizationRevision":"6A0F6B8E-2C1D-4E5F-9A0B-1C2D3E4F5A6B","isEnabled":true,"allowsPlanningMutations":false,"roots":[{"id":"0F2C3D4E-5A6B-4C7D-8E9F-0A1B2C3D4E5F","displayName":"Shoots","canonicalPath":"\/Volumes\/Photos\/Shoots","identity":{"device":16777233,"inode":42},"bookmarkData":"Ym9vaw=="}]}"#;
        let record = decode_record(swift).unwrap();
        assert_eq!(record.roots[0].canonical_path, "/Volumes/Photos/Shoots");
        assert_eq!(record.roots[0].bookmark_data.as_deref(), Some(&b"book"[..]));
        assert_eq!(record.allows_team_creation, None);
        assert_eq!(encode_record(&record), swift.to_vec());

        // Lowercase ids decode (UUID parsing ignores case) and are written back uppercase.
        let lower = String::from_utf8(swift.to_vec()).unwrap().replace("0F2C3D4E", "0f2c3d4e");
        assert_eq!(encode_record(&decode_record(lower.as_bytes()).unwrap()), swift.to_vec());
    }

    #[test]
    fn records_swift_cannot_decode_cannot_be_edited() {
        for bad in [
            &br#"{"schemaVersion":2,"isEnabled":true,"roots":[]}"#[..],
            br#"{"schemaVersion":1,"roots":[]}"#,
            br#"{"schemaVersion":1,"isEnabled":false}"#,
            br#"{"schemaVersion":1,"isEnabled":false,"roots":[],"authorizationRevision":"not-a-uuid"}"#,
            br#"{"schemaVersion":1,"isEnabled":false,"roots":[{"id":"0F2C3D4E5A6B4C7D8E9F0A1B2C3D4E5F","displayName":"A","canonicalPath":"\/A","identity":{"device":1,"inode":2}}]}"#,
            br#"{"schemaVersion":1,"isEnabled":false,"roots":[{"id":"0F2C3D4E-5A6B-4C7D-8E9F-0A1B2C3D4E5F","displayName":"A","canonicalPath":"\/A","identity":{"device":-1,"inode":2}}]}"#,
            br#"{"schemaVersion":1,"isEnabled":false,"roots":[{"id":"0F2C3D4E-5A6B-4C7D-8E9F-0A1B2C3D4E5F","displayName":"A","canonicalPath":"\/A","identity":{"device":1,"inode":2},"bookmarkData":"%%"}]}"#,
            b"{",
        ] {
            assert_eq!(decode_record(bad), Err(INVALID), "{}", String::from_utf8_lossy(bad));
        }

        let dir = scratch("invalid");
        let defaults = temp_defaults(&dir);
        let corrupt = br#"{"schemaVersion":1,"isEnabled":false}"#.to_vec();
        defaults.set(AUTHORIZATION_DEFAULTS_KEY, Some(DefaultsValue::data(corrupt.clone()))).unwrap();
        assert_eq!(set_enabled(&defaults, true), Err(INVALID));
        assert_eq!(stored(&defaults), corrupt, "an invalid record is left alone");
        // A string where SwiftUI expects Data is invalid too.
        defaults.set_string(AUTHORIZATION_DEFAULTS_KEY, "{}").unwrap();
        assert_eq!(load_record(&defaults), Err(INVALID));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edits_follow_swiftui_and_the_helper_honours_them() {
        let dir = scratch("edits");
        let defaults = temp_defaults(&dir);
        let photos = dir.join("Photos");
        let shoots = dir.join("Shoots 10");
        let shoots_2 = dir.join("Shoots 2");
        for d in [&photos, &shoots, &shoots_2] {
            std::fs::create_dir_all(d).unwrap();
        }

        // No record: the default, disabled.
        assert_eq!(load_record(&defaults).unwrap(), AuthorizationRecord::default());

        let first = set_enabled(&defaults, true).unwrap();
        let revision = first.authorization_revision.clone().unwrap();
        assert!(is_swift_uuid(&revision) && revision == revision.to_ascii_uppercase());
        // Nil opt-ins stay out of the record until they're set.
        let bytes = stored(&defaults);
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            format!(r#"{{"schemaVersion":1,"authorizationRevision":"{revision}","isEnabled":true,"roots":[]}}"#)
        );

        // Every save rotates the revision, even when nothing else changes.
        let again = set_enabled(&defaults, true).unwrap();
        assert_ne!(again.authorization_revision, first.authorization_revision);

        set_planning_mutations(&defaults, true).unwrap();
        set_team_creation(&defaults, false).unwrap();
        for folder in [&shoots, &photos, &shoots_2] {
            add_root(&defaults, folder).unwrap();
        }
        // Re-adding a folder replaces its grant (new id), and roots stay in Finder order.
        let before = load_record(&defaults).unwrap();
        let readded = add_root(&defaults, &photos).unwrap();
        let names: Vec<&str> = readded.roots.iter().map(|r| r.display_name.as_str()).collect();
        assert_eq!(names, ["Photos", "Shoots 2", "Shoots 10"]);
        assert_ne!(before.roots[0].id, readded.roots[0].id);
        let photos_root = readded.roots[0].clone();
        assert_eq!(photos_root.canonical_path, photos.to_str().unwrap());
        assert!(photos_root.bookmark_data.is_none());
        assert!(String::from_utf8(stored(&defaults)).unwrap().contains(r#""canonicalPath":"\/"#));

        // The MCP helper's reader accepts what was written.
        let config = McpAuthorizationConfig::from_bytes(Some(stored(&defaults)));
        assert!(config.is_enabled && config.allows_planning_mutations && !config.allows_team_creation);
        let target = config.authorize_existing_path(photos.to_str().unwrap()).unwrap();
        assert_eq!(target.root_id.as_deref(), Some(photos_root.id.to_ascii_lowercase().as_str()));

        // Removing (by any-case id) revokes the folder.
        let removed = remove_root(&defaults, &photos_root.id.to_ascii_lowercase()).unwrap();
        assert_eq!(removed.roots.len(), 2);
        let config = McpAuthorizationConfig::from_bytes(Some(stored(&defaults)));
        assert_eq!(
            config.authorize_existing_path(photos.to_str().unwrap()),
            Err(AuthorizationError::OutsideAuthorizedRoots)
        );

        // Turning automation off denies the helper even with folders granted.
        set_enabled(&defaults, false).unwrap();
        let config = McpAuthorizationConfig::from_bytes(Some(stored(&defaults)));
        assert_eq!(config.check_read(), Err(AuthorizationError::Disabled));
        assert!(!config.allows_planning_mutations);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_real_folders_outside_private_storage_can_be_added() {
        let dir = scratch("roots");
        let defaults = temp_defaults(&dir);
        let real = dir.join("Real");
        std::fs::create_dir_all(real.join(".face_data")).unwrap();
        std::fs::write(dir.join("photo.jpg"), b"x").unwrap();
        std::os::unix::fs::symlink(&real, dir.join("Link")).unwrap();

        let err = |p: &Path| add_root(&defaults, p).unwrap_err();
        assert_eq!(err(Path::new("/")), EditError::RootTooBroad);
        assert_eq!(err(Path::new("Real")), AuthorizationError::RelativePath.into());
        assert_eq!(err(&real.join("..").join("Real")), AuthorizationError::Traversal.into());
        assert_eq!(err(&real.join(".face_data")), AuthorizationError::PrivateAppStorage.into());
        assert_eq!(err(&dir.join("Link")), AuthorizationError::AliasOrSymbolicLink.into());
        assert_eq!(err(&dir.join("Link").join(".")), AuthorizationError::AliasOrSymbolicLink.into());
        assert_eq!(err(&dir.join("photo.jpg")), AuthorizationError::SpecialFile.into());
        assert_eq!(err(&dir.join("Missing")), AuthorizationError::Unavailable.into());
        // The system temp dir is reached through the /var symlink.
        let tmp = std::env::temp_dir().join(format!("apa_mcp_auth_edit_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        if std::fs::canonicalize(&tmp).unwrap() != tmp {
            assert_eq!(err(&tmp), AuthorizationError::AliasOrSymbolicLink.into());
            assert_eq!(err(&std::fs::canonicalize(&tmp).unwrap()), AuthorizationError::AliasOrSymbolicLink.into());
        }
        let _ = std::fs::remove_dir_all(&tmp);
        // Nothing was written by the refusals.
        assert_eq!(defaults.data(AUTHORIZATION_DEFAULTS_KEY), None);

        let added = add_root(&defaults, &real.join(".")).unwrap();
        assert_eq!(added.roots[0].canonical_path, real.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
