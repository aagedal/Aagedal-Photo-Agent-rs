//! SwiftUI's `AtomicJSONDocumentStore` protocol for versioned JSON documents
//! (Services/AtomicJSONDocumentStore.swift), used by develop version catalogs.
//!
//! - Every document is a JSON object with an integer `schemaVersion > 0`.
//! - Load: the primary file; if it is missing or unreadable, `<name>.backup`. A newer schema
//!   loads read-only.
//! - Save: refuses to overwrite a newer-schema primary or backup. Writes and fsyncs a staging
//!   file beside the document, copies the current valid primary to `<name>.backup`, then renames
//!   the staging file over the document.
//! - Encoding: `.prettyPrinted, .sortedKeys, .withoutEscapingSlashes`, ISO-8601 dates.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug)]
pub enum StoreError {
    InvalidTopLevelJson,
    MissingOrInvalidSchemaVersion,
    /// Written by a newer version; open read-only.
    NewerSchemaRequiresReadOnly { found: i64, supported: i64 },
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidTopLevelJson => f.write_str("The JSON document must contain a top-level object."),
            Self::MissingOrInvalidSchemaVersion => {
                f.write_str("The JSON document has no valid schema version.")
            }
            Self::NewerSchemaRequiresReadOnly { found, supported } => write!(
                f,
                "Schema version {found} is newer than supported version {supported} and can only be opened read-only."
            ),
            Self::Io(e) => write!(f, "{e}"),
            Self::Json(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// A loaded document (from the primary file, or from the backup when the primary is missing or
/// unreadable).
#[derive(Debug, Clone)]
pub enum Loaded {
    Document(Value),
    /// Written with this newer schema version than `supported`: read-only.
    NewerSchema(i64),
}

pub fn backup_path(document: &Path) -> PathBuf {
    let mut name = document.as_os_str().to_os_string();
    name.push(".backup");
    PathBuf::from(name)
}

fn schema_version(value: &Value) -> Result<i64, StoreError> {
    let obj = value.as_object().ok_or(StoreError::InvalidTopLevelJson)?;
    obj.get("schemaVersion")
        .and_then(Value::as_i64)
        .filter(|v| *v > 0)
        .ok_or(StoreError::MissingOrInvalidSchemaVersion)
}

fn parse(bytes: &[u8], supported: i64) -> Result<Loaded, StoreError> {
    let value: Value = serde_json::from_slice(bytes).map_err(StoreError::Json)?;
    let version = schema_version(&value)?;
    if version > supported {
        return Ok(Loaded::NewerSchema(version));
    }
    Ok(Loaded::Document(value))
}

/// Loads `document`, falling back to its backup. `Ok(None)` when neither exists.
pub fn load(document: &Path, supported: i64) -> Result<Option<Loaded>, StoreError> {
    let primary = match std::fs::read(document) {
        Ok(bytes) => parse(&bytes, supported),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StoreError::Io(e)),
        Err(e) => Err(StoreError::Io(e)),
    };
    match primary {
        Ok(loaded) => Ok(Some(loaded)),
        Err(primary_error) => match std::fs::read(backup_path(document)) {
            Ok(bytes) => match parse(&bytes, supported) {
                Ok(loaded) => Ok(Some(loaded)),
                Err(_) => Err(primary_error),
            },
            Err(_) => match primary_error {
                StoreError::Io(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                other => Err(other),
            },
        },
    }
}

/// Saves `value` (whose `schemaVersion` must equal `supported`) with SwiftUI's staging and
/// backup protocol.
pub fn save(document: &Path, value: &Value, supported: i64) -> Result<(), StoreError> {
    let version = schema_version(value)?;
    if version != supported {
        return Err(StoreError::NewerSchemaRequiresReadOnly {
            found: version,
            supported,
        });
    }
    let bytes = to_json(value);
    let dir = document
        .parent()
        .ok_or_else(|| std::io::Error::other("document has no folder"))?;
    std::fs::create_dir_all(dir)?;
    let backup = backup_path(document);
    for existing in [document, backup.as_path()] {
        if let Ok(data) = std::fs::read(existing)
            && let Ok(Loaded::NewerSchema(found)) = parse(&data, supported)
        {
            return Err(StoreError::NewerSchemaRequiresReadOnly { found, supported });
        }
    }
    let name = document.file_name().and_then(|n| n.to_str()).unwrap_or("document");
    let staging = dir.join(format!(".{name}.staging-{}", crate::metadata_sidecar::new_uuid_string()));
    let result = (|| -> Result<(), StoreError> {
        write_synced(&staging, &bytes)?;
        // Re-read the staged bytes before they can replace anything.
        parse(&std::fs::read(&staging)?, supported)?;
        if let Ok(current) = std::fs::read(document)
            && matches!(parse(&current, supported), Ok(Loaded::Document(..)))
        {
            let backup_name = backup.file_name().and_then(|n| n.to_str()).unwrap_or("backup");
            let backup_staging = dir.join(format!(
                ".{backup_name}.backup-staging.{}.tmp",
                crate::metadata_sidecar::new_uuid_string()
            ));
            let installed = write_synced(&backup_staging, &current)
                .and_then(|_| std::fs::rename(&backup_staging, &backup));
            if installed.is_err() {
                let _ = std::fs::remove_file(&backup_staging);
            }
            installed?;
        }
        std::fs::rename(&staging, document)?;
        sync_dir(dir);
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    result
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// `JSONEncoder` with `.prettyPrinted, .sortedKeys, .withoutEscapingSlashes`.
pub fn to_json(value: &Value) -> Vec<u8> {
    let swift = crate::metadata_sidecar::to_swift_json(value);
    // `to_swift_json` escapes `/` as `\/`; undo exactly those escapes (a `\/` preceded by an
    // even number of backslashes).
    let mut out = Vec::with_capacity(swift.len());
    let mut backslashes = 0usize;
    for &b in &swift {
        if b == b'/' && backslashes % 2 == 1 {
            out.pop();
            out.push(b'/');
            backslashes = 0;
            continue;
        }
        backslashes = if b == b'\\' { backslashes + 1 } else { 0 };
        out.push(b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn save_keeps_a_backup_and_load_falls_back_to_it() {
        let tmp = crate::test_support::TempDir::new("atomic_json");
        let doc = tmp.join("a.versions.json");
        save(&doc, &json!({"schemaVersion": 1, "n": 1, "url": "file:///x/y"}), 1).unwrap();
        let text = std::fs::read_to_string(&doc).unwrap();
        assert!(text.contains("\"url\" : \"file:///x/y\""), "{text}");
        save(&doc, &json!({"schemaVersion": 1, "n": 2}), 1).unwrap();
        let backup: Value = serde_json::from_slice(&std::fs::read(backup_path(&doc)).unwrap()).unwrap();
        assert_eq!(backup["n"], 1);

        std::fs::write(&doc, b"{ torn").unwrap();
        match load(&doc, 1).unwrap() {
            Some(Loaded::Document(v)) => assert_eq!(v["n"], 1),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn newer_schema_is_read_only() {
        let tmp = crate::test_support::TempDir::new("atomic_json_newer");
        let doc = tmp.join("b.json");
        std::fs::write(&doc, br#"{"schemaVersion": 2}"#).unwrap();
        assert!(matches!(load(&doc, 1).unwrap(), Some(Loaded::NewerSchema(2))));
        assert!(save(&doc, &json!({"schemaVersion": 1}), 1).is_err());
        assert_eq!(std::fs::read(&doc).unwrap(), br#"{"schemaVersion": 2}"#);
    }

    #[test]
    fn escaped_backslashes_are_not_mistaken_for_slash_escapes() {
        let v = json!({"p": "a\\/b/c"});
        let out = String::from_utf8(to_json(&v)).unwrap();
        assert!(out.contains(r#""a\\/b/c""#), "{out}");
    }
}
