//! Port of SwiftUI's `AtomicJSONDocumentStore` (Services/AtomicJSONDocumentStore.swift).
//!
//! Used by deadline profiles, delivery receipts and batch-rename recipes (and later develop
//! version catalogs and analysis cases). The protocol, which both apps follow:
//!
//! - The document is a JSON object with a positive integer `schemaVersion`. A document with a
//!   **newer** schema opens read-only and is never replaced.
//! - Save: write a staging file in the same directory, fsync it and re-read it; copy the current
//!   primary to `<file>.backup` (only when it is a valid, writable document, so the last good
//!   backup survives a corrupt primary); atomically rename the staging file over the primary;
//!   fsync the parent directory.
//! - Load: read the primary; if it is missing or unreadable, read `<file>.backup`.
//! - Encoding: `[.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]`, dates ISO-8601.
//!
//! Documents are handled as `serde_json::Value`, so keys this app doesn't model survive a
//! save untouched.

#![allow(dead_code)] // Foundation API; consumers land incrementally.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

use crate::swift_codable::{SwiftJsonFormat, new_uuid, to_swift_json};

/// Where a loaded document came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtomicSource {
    Primary,
    Backup,
}

/// Result of [`AtomicJsonStore::load`].
#[derive(Clone, Debug, PartialEq)]
pub enum AtomicLoad {
    /// No primary and no backup.
    Missing,
    /// A writable document.
    Document { value: Value, source: AtomicSource },
    /// A document written by a newer app version. Show it read-only; never save over it.
    NewerSchema {
        schema_version: i64,
        value: Value,
        source: AtomicSource,
    },
}

/// Serializes transactions in this process (SwiftUI's `StorageTransactionAdmission`).
static TRANSACTIONS: Mutex<()> = Mutex::new(());

/// One document file plus its `.backup`.
#[derive(Clone, Debug)]
pub struct AtomicJsonStore {
    pub path: PathBuf,
    pub backup_path: PathBuf,
    pub current_schema: i64,
    /// SwiftUI's `Document.decodeVersion` + `validateForPersistence`. A document that fails it
    /// counts as corrupt: load falls back to the backup, and save neither writes it nor keeps
    /// it as the backup.
    pub validate: Option<fn(&Value) -> Result<()>>,
    /// SwiftUI's `validateCompatibility` (for example a newer nested schema). Its errors are
    /// read-only evidence: they are returned as-is, never recovered from the backup, and they
    /// block every save.
    pub compatibility: Option<fn(&Value) -> Result<()>>,
    /// The document's English name for the newer-format error (see [`Self::named`]).
    pub document: &'static str,
}

impl AtomicJsonStore {
    pub fn new(path: impl Into<PathBuf>, current_schema: i64) -> Self {
        let path = path.into();
        let mut backup = path.clone().into_os_string();
        backup.push(".backup");
        Self {
            path,
            backup_path: PathBuf::from(backup),
            current_schema,
            validate: None,
            compatibility: None,
            document: "",
        }
    }

    /// Names the document in the "saved by a newer version" error ("deadline profile library").
    pub fn named(mut self, document: &'static str) -> Self {
        self.document = document;
        self
    }

    /// Adds the document validation and compatibility checks (see the fields).
    pub fn with_checks(
        mut self,
        validate: fn(&Value) -> Result<()>,
        compatibility: Option<fn(&Value) -> Result<()>>,
    ) -> Self {
        self.validate = Some(validate);
        self.compatibility = compatibility;
        self
    }

    pub fn load(&self) -> Result<AtomicLoad> {
        let _guard = TRANSACTIONS.lock().unwrap_or_else(|e| e.into_inner());
        let primary_err = match std::fs::read(&self.path) {
            Ok(bytes) => {
                self.check_compatibility(&bytes)?;
                match self.decode(&bytes, AtomicSource::Primary) {
                    Ok(load) => return Ok(load),
                    Err(err) => Some(err),
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => Some(anyhow!(err)),
        };
        match std::fs::read(&self.backup_path) {
            Ok(bytes) => {
                self.check_compatibility(&bytes)?;
                match self.decode(&bytes, AtomicSource::Backup) {
                    Ok(load) => Ok(load),
                    Err(err) => Err(primary_err.unwrap_or(err)),
                }
            }
            Err(_) => match primary_err {
                Some(err) => Err(err),
                None => Ok(AtomicLoad::Missing),
            },
        }
    }

    /// Saves `document`. Its `schemaVersion` must equal [`Self::current_schema`].
    pub fn save(&self, document: &Value) -> Result<()> {
        let _guard = TRANSACTIONS.lock().unwrap_or_else(|e| e.into_inner());
        let found = schema_version(document)?;
        if found != self.current_schema {
            bail!(
                "The document uses schema version {found}, but version {} is required when saving.",
                self.current_schema
            );
        }
        let staged = to_swift_json(document, SwiftJsonFormat::PRETTY_SORTED_UNESCAPED);
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        self.refuse_newer(&self.path)?;
        self.refuse_newer(&self.backup_path)?;

        let name = file_name(&self.path);
        let staging = parent.join(format!(".{name}.staging-{}", new_uuid()));
        let result = (|| -> Result<()> {
            write_and_sync(&staging, staged.as_bytes())?;
            let verified = std::fs::read(&staging)?;
            self.decode_writable(&verified)?;
            if let Some(primary) = self.valid_current_primary()? {
                self.install_backup(&primary)?;
            }
            std::fs::rename(&staging, &self.path)
                .with_context(|| format!("replace {}", self.path.display()))?;
            sync_dir(parent);
            Ok(())
        })();
        let _ = std::fs::remove_file(&staging);
        result
    }

    fn decode(&self, bytes: &[u8], source: AtomicSource) -> Result<AtomicLoad> {
        let value: Value = serde_json::from_slice(bytes).context("decode JSON document")?;
        let version = schema_version(&value)?;
        if version > self.current_schema {
            return Ok(AtomicLoad::NewerSchema {
                schema_version: version,
                value,
                source,
            });
        }
        if let Some(validate) = self.validate {
            validate(&value)?;
        }
        Ok(AtomicLoad::Document { value, source })
    }

    fn decode_writable(&self, bytes: &[u8]) -> Result<Value> {
        self.check_compatibility(bytes)?;
        let value: Value = serde_json::from_slice(bytes).context("decode JSON document")?;
        let version = schema_version(&value)?;
        if version > self.current_schema {
            return Err(crate::newer_format::NewerFormatError::new(self.document, version).into());
        }
        if let Some(validate) = self.validate {
            validate(&value)?;
        }
        Ok(value)
    }

    fn check_compatibility(&self, bytes: &[u8]) -> Result<()> {
        if let Some(check) = self.compatibility
            && let Ok(value) = serde_json::from_slice::<Value>(bytes)
        {
            check(&value)?;
        }
        Ok(())
    }

    fn refuse_newer(&self, path: &Path) -> Result<()> {
        let Ok(bytes) = std::fs::read(path) else {
            return Ok(());
        };
        self.check_compatibility(&bytes)?;
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes)
            && let Ok(version) = schema_version(&value)
            && version > self.current_schema
        {
            return Err(crate::newer_format::NewerFormatError::new(self.document, version).into());
        }
        Ok(())
    }

    fn valid_current_primary(&self) -> Result<Option<Vec<u8>>> {
        let Ok(bytes) = std::fs::read(&self.path) else {
            return Ok(None);
        };
        match self.decode_writable(&bytes) {
            Ok(_) => Ok(Some(bytes)),
            // Keep the last known-good backup when another writer corrupted the primary.
            Err(_) => Ok(None),
        }
    }

    fn install_backup(&self, bytes: &[u8]) -> Result<()> {
        let parent = self.backup_path.parent().unwrap_or_else(|| Path::new("."));
        let staging = parent.join(format!(
            ".{}.backup-staging.{}.tmp",
            file_name(&self.backup_path),
            new_uuid()
        ));
        let result = (|| -> Result<()> {
            write_and_sync(&staging, bytes)?;
            self.decode_writable(&std::fs::read(&staging)?)?;
            self.refuse_newer(&self.backup_path)?;
            std::fs::rename(&staging, &self.backup_path)?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&staging);
        result
    }
}

/// The document's positive integer `schemaVersion`.
pub fn schema_version(value: &Value) -> Result<i64> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("The JSON document must contain a top-level object."))?;
    match object.get("schemaVersion").and_then(Value::as_i64) {
        Some(v) if v > 0 => Ok(v),
        _ => bail!("The JSON document has no valid schema version."),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn write_and_sync(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = std::fs::File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa-atomic-{}", new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_keeps_backup_and_recovers_from_corrupt_primary() {
        let dir = temp_dir();
        let store = AtomicJsonStore::new(dir.join("profiles.json"), 2);
        assert_eq!(store.load().unwrap(), AtomicLoad::Missing);
        store.save(&json!({"schemaVersion": 2, "profiles": [], "extra": {"k": "v/w"}})).unwrap();
        store.save(&json!({"schemaVersion": 2, "profiles": [{"id": "A"}]})).unwrap();
        let text = std::fs::read_to_string(&store.path).unwrap();
        assert!(text.contains("\"schemaVersion\" : 2"));
        let backup = std::fs::read_to_string(&store.backup_path).unwrap();
        assert!(backup.contains("\"k\" : \"v/w\""), "unescaped slashes and old content: {backup}");

        std::fs::write(&store.path, b"{not json").unwrap();
        match store.load().unwrap() {
            AtomicLoad::Document { value, source } => {
                assert_eq!(source, AtomicSource::Backup);
                assert_eq!(value["extra"]["k"], "v/w");
            }
            other => panic!("unexpected {other:?}"),
        }
        // Saving over a corrupt primary keeps the good backup.
        store.save(&json!({"schemaVersion": 2, "profiles": []})).unwrap();
        assert!(std::fs::read_to_string(&store.backup_path).unwrap().contains("v/w"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn newer_schema_is_read_only() {
        let dir = temp_dir();
        let store = AtomicJsonStore::new(dir.join("recipes.json"), 1);
        std::fs::write(&store.path, br#"{"schemaVersion": 3, "recipes": []}"#).unwrap();
        assert!(matches!(store.load().unwrap(), AtomicLoad::NewerSchema { schema_version: 3, .. }));
        let err = store.save(&json!({"schemaVersion": 1, "recipes": []})).unwrap_err();
        assert!(crate::newer_format::NewerFormatError::is(&err), "{err}");
        assert!(std::fs::read_to_string(&store.path).unwrap().contains("\"schemaVersion\": 3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_primary_recovers_from_backup_and_compatibility_blocks_saves() {
        fn validate(value: &Value) -> Result<()> {
            match value.get("items").and_then(Value::as_array) {
                Some(_) => Ok(()),
                None => bail!("items missing"),
            }
        }
        fn compatibility(value: &Value) -> Result<()> {
            if value.get("future").is_some() {
                bail!("newer nested schema");
            }
            Ok(())
        }
        let dir = temp_dir();
        let store = AtomicJsonStore::new(dir.join("doc.json"), 1).with_checks(validate, Some(compatibility));
        store.save(&json!({"schemaVersion": 1, "items": [1]})).unwrap();
        store.save(&json!({"schemaVersion": 1, "items": [2]})).unwrap();
        assert!(store.save(&json!({"schemaVersion": 1})).is_err(), "invalid documents are never written");

        // Valid JSON that fails validation counts as corrupt.
        std::fs::write(&store.path, br#"{"schemaVersion": 1, "items": "x"}"#).unwrap();
        match store.load().unwrap() {
            AtomicLoad::Document { value, source } => {
                assert_eq!(source, AtomicSource::Backup);
                assert_eq!(value["items"][0], 1);
            }
            other => panic!("unexpected {other:?}"),
        }

        // Compatibility failures are read-only evidence, not corruption.
        std::fs::write(&store.path, br#"{"schemaVersion": 1, "items": [], "future": 1}"#).unwrap();
        assert!(store.load().is_err());
        assert!(store.save(&json!({"schemaVersion": 1, "items": [3]})).is_err());
        assert!(std::fs::read_to_string(&store.path).unwrap().contains("future"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
