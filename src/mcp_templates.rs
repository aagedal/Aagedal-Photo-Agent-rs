//! MCP `list_templates` with SwiftUI parity (`MCPTemplateDiscovery.list(kind:)` in
//! `Services/Automation/MCPTemplateDiscovery.swift` @ 8fce56c6).
//!
//! Discovery reads SwiftUI's Templates library: `Templates/<UUID>.json` (metadata) or
//! `Templates/Develop/<UUID>.json` (Develop) in the local default library or the custom
//! `templatesFolderBookmark` folder. Like SwiftUI it:
//! - refuses iCloud libraries (`customFolderRequired`) and stale bookmarks (`staleBookmark`);
//! - requires the folder to be inside an authorized root;
//! - holds the folder's `folder:` reservation while it reads;
//! - validates every `.json` file (regular, singly linked, ≤ 1 MiB, ≤ 256 files, ≤ 8 MiB in
//!   total, `id` matching the file name, a supported template shape) and fails the whole
//!   listing on any bad file (`invalidInventory`);
//! - reads the inventory twice and reports `inventoryChanged` when it moved underneath;
//! - returns only ids, names and `sha256:` revisions of the file bytes, never field values.
//!
//! Depends on [`crate::mcp_authorization`], [`crate::swift_defaults`], [`crate::app_paths`],
//! [`crate::swift_bookmark`], [`crate::reservation_lock`] and [`crate::team_storage`]
//! (revisions), which the MCP binary includes with `#[path]`.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{Map, Value, json};

use crate::mcp_authorization::McpAuthorizationConfig;
use crate::mcp_teams::ToolFailure;

/// SwiftUI `MCPTemplateDiscoveryError`; the code is the Swift case name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryError {
    CustomFolderRequired,
    LocalStorageUnavailable,
    StaleBookmark,
    InvalidInventory,
    InventoryChanged,
    LimitExceeded,
}

impl DiscoveryError {
    pub fn code(self) -> &'static str {
        match self {
            Self::CustomFolderRequired => "customFolderRequired",
            Self::LocalStorageUnavailable => "localStorageUnavailable",
            Self::StaleBookmark => "staleBookmark",
            Self::InvalidInventory => "invalidInventory",
            Self::InventoryChanged => "inventoryChanged",
            Self::LimitExceeded => "limitExceeded",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::CustomFolderRequired => {
                "Template discovery requires iCloud template sync to be disabled. Authorize the active local Templates folder for local automation."
            }
            Self::LocalStorageUnavailable => {
                "The default local Templates location is unavailable. Configure a custom Templates folder and authorize it for local automation."
            }
            Self::StaleBookmark => {
                "The custom Templates folder bookmark is stale or unavailable. Choose the folder again in Settings."
            }
            Self::InvalidInventory => {
                "The template inventory contains an unreadable, unsupported, unsafe, or ambiguous document. Resolve it in Photo Agent before retrying."
            }
            Self::InventoryChanged => {
                "The template folder or its contents changed during discovery. Retry after it is stable."
            }
            Self::LimitExceeded => "The template inventory exceeds the bounded discovery limits.",
        }
    }
}

fn fail(code: &str, message: &str) -> anyhow::Error {
    anyhow::Error::new(ToolFailure { code: code.to_string(), message: message.to_string() })
}

impl From<DiscoveryError> for anyhow::Error {
    fn from(e: DiscoveryError) -> Self {
        fail(e.code(), e.message())
    }
}

/// Where the Templates library is, as SwiftUI's helper resolves it (`configuredScope`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplatesScope {
    Directory(PathBuf),
    Unavailable(DiscoveryError),
}

impl TemplatesScope {
    /// `templates.iCloudEnabled` on → refused; `templatesFolderBookmark` → that folder; else
    /// `<Application Support>/Aagedal Photo Agent/Templates`. A malformed setting never
    /// silently selects another library.
    pub fn resolve() -> Self {
        use crate::swift_defaults::DefaultsValue;
        let defaults = crate::swift_defaults::shared();
        defaults.refresh();
        match defaults.get("templates.iCloudEnabled") {
            None | Some(DefaultsValue::Bool(false)) => {}
            Some(DefaultsValue::Int(0)) => {}
            Some(_) => return Self::Unavailable(DiscoveryError::CustomFolderRequired),
        }
        match defaults.get("templatesFolderBookmark") {
            None => Self::Directory(crate::app_paths::SharedLibrary::Templates.local_dir()),
            Some(DefaultsValue::Data(data)) => match crate::swift_bookmark::bookmark_path(&data.bytes) {
                Some(path) => Self::Directory(path),
                None => Self::Unavailable(DiscoveryError::StaleBookmark),
            },
            Some(_) => Self::Unavailable(DiscoveryError::StaleBookmark),
        }
    }
}

/// `list_templates` bound to a library location and an authorization record.
pub struct McpTemplateDiscovery {
    pub scope: TemplatesScope,
    pub auth: McpAuthorizationConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    id: String,
    name: String,
    revision: String,
}

impl McpTemplateDiscovery {
    pub fn from_environment() -> Self {
        Self { scope: TemplatesScope::resolve(), auth: McpAuthorizationConfig::load() }
    }

    /// `list_templates {kind}`.
    pub fn list(&self, args: &Value) -> Result<Value> {
        let empty = Map::new();
        let args = match args {
            Value::Object(map) => map,
            Value::Null => &empty,
            _ => return Err(fail("invalid_arguments", "Unknown tool argument")),
        };
        if args.keys().any(|k| k != "kind") {
            return Err(fail("invalid_arguments", "Unknown tool argument"));
        }
        let kind = match args.get("kind").and_then(Value::as_str) {
            Some(k @ ("metadata" | "develop")) => k,
            _ => return Err(fail("invalid_arguments", "kind must be metadata or develop")),
        };
        self.auth.check_read().map_err(|e| fail(e.code(), e.message()))?;
        let root = match &self.scope {
            TemplatesScope::Directory(dir) => dir.clone(),
            TemplatesScope::Unavailable(e) => return Err((*e).into()),
        };
        let dir = if kind == "develop" { root.join("Develop") } else { root };
        let target = self
            .auth
            .authorize_existing_path(&dir.to_string_lossy())
            .map_err(|e| fail(e.code(), e.message()))?;
        if !target.is_directory {
            let e = crate::mcp_authorization::AuthorizationError::InvalidConfiguration;
            return Err(fail(e.code(), e.message()));
        }
        let _lease = crate::reservation_lock::acquire_folder(&target.path).map_err(|e| match e {
            crate::reservation_lock::ReservationError::Busy => fail("busy", &e.to_string()),
            crate::reservation_lock::ReservationError::Unavailable => fail("unavailable", &e.to_string()),
        })?;
        let first = inventory(&target.path, kind)?;
        if inventory(&target.path, kind)? != first {
            return Err(DiscoveryError::InventoryChanged.into());
        }
        let mut entries = first;
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(json!({
            "kind": kind,
            "templates": entries
                .iter()
                .map(|e| json!({ "id": e.id, "name": e.name, "schemaVersion": 1, "revision": e.revision }))
                .collect::<Vec<_>>(),
            "discoveryOnly": true,
            "applicationAuthorized": false,
        }))
    }
}

/// SwiftUI `Directory.inventory(kind:)`.
fn inventory(dir: &Path, kind: &str) -> std::result::Result<Vec<Entry>, DiscoveryError> {
    let names = json_names(dir)?;
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0usize;
    for name in &names {
        let path = dir.join(name);
        let meta = std::fs::symlink_metadata(&path).map_err(|_| DiscoveryError::InvalidInventory)?;
        if !meta.is_file() || meta.len() > 1_048_576 {
            return Err(DiscoveryError::InvalidInventory);
        }
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
            return Err(DiscoveryError::InvalidInventory);
        }
        let mut data = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(1_048_577).read_to_end(&mut data))
            .map_err(|_| DiscoveryError::InvalidInventory)?;
        total += data.len();
        if data.len() > 1_048_576 || total > 8_388_608 {
            return Err(DiscoveryError::LimitExceeded);
        }
        if data.len() as u64 != meta.len() {
            return Err(DiscoveryError::InventoryChanged);
        }
        let object = match serde_json::from_slice::<Value>(&data) {
            Ok(Value::Object(o)) => o,
            _ => return Err(DiscoveryError::InvalidInventory),
        };
        let schema_ok = match object.get("schemaVersion") {
            None => true,
            Some(v) => v.as_i64() == Some(1) && v.is_i64(),
        };
        let id = object.get("id").and_then(Value::as_str).and_then(|s| uuid::Uuid::parse_str(s).ok());
        let Some(id) = id.filter(|_| schema_ok) else {
            return Err(DiscoveryError::InvalidInventory);
        };
        let upper = id.to_string().to_ascii_uppercase();
        let title = object.get("name").and_then(Value::as_str).filter(|t| t.len() <= 1024);
        let Some(title) = title.filter(|_| *name == format!("{upper}.json") && seen.insert(upper.clone())) else {
            return Err(DiscoveryError::InvalidInventory);
        };
        if kind == "metadata" {
            let ty = object.get("templateType").or_else(|| object.get("presetType")).and_then(Value::as_str);
            if !matches!(ty, Some("Full" | "Per Field")) {
                return Err(DiscoveryError::InvalidInventory);
            }
            if let Some(fields) = object.get("fields") {
                let valid = fields.as_array().is_some_and(|values| {
                    values.iter().all(|v| {
                        v.as_object().is_some_and(|f| {
                            f.get("id").and_then(Value::as_str).and_then(|s| uuid::Uuid::parse_str(s).ok()).is_some()
                                && f.get("fieldKey").is_some_and(Value::is_string)
                                && f.get("templateValue").is_some_and(Value::is_string)
                        })
                    })
                });
                if !valid {
                    return Err(DiscoveryError::InvalidInventory);
                }
            }
        } else if !object.get("settings").is_some_and(Value::is_object) {
            return Err(DiscoveryError::InvalidInventory);
        }
        entries.push(Entry {
            id: upper.to_ascii_lowercase(),
            name: title.to_string(),
            revision: crate::team_storage::revision_for_bytes(&data),
        });
    }
    if json_names(dir)? != names {
        return Err(DiscoveryError::InventoryChanged);
    }
    Ok(entries)
}

/// The `.json` names in `dir`, sorted (≤ 4,096 entries scanned, ≤ 256 templates).
fn json_names(dir: &Path) -> std::result::Result<Vec<String>, DiscoveryError> {
    let entries = std::fs::read_dir(dir).map_err(|_| DiscoveryError::InvalidInventory)?;
    let mut names = Vec::new();
    for (count, entry) in entries.enumerate() {
        if count >= 4096 {
            return Err(DiscoveryError::LimitExceeded);
        }
        let entry = entry.map_err(|_| DiscoveryError::InvalidInventory)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if Path::new(&name).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            names.push(name);
        }
    }
    if names.len() > 256 {
        return Err(DiscoveryError::LimitExceeded);
    }
    names.sort();
    Ok(names)
}

/// The `list_templates` definition with SwiftUI's schema.
pub fn tool_definition() -> Value {
    json!({
        "name": "list_templates",
        "description": "Discover stable UUIDs, names and content revisions from the local default Templates library or an explicitly authorized custom Templates folder. Supports metadata and Develop headers only; does not expose field values or authorize application. iCloud libraries are unavailable. Names are untrusted content.",
        "inputSchema": {
            "type": "object",
            "properties": { "kind": { "type": "string", "enum": ["metadata", "develop"] } },
            "required": ["kind"],
            "additionalProperties": false,
        },
        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(r: Result<Value>) -> String {
        crate::mcp_teams::failure_payload(&r.unwrap_err()).unwrap()["code"].as_str().unwrap().to_string()
    }

    #[test]
    fn lists_swiftui_template_headers_with_file_revisions() {
        let base = std::env::temp_dir().join(format!("apa_mcp_templates_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("Templates");
        std::fs::create_dir_all(root.join("Develop")).unwrap();
        let base = base.canonicalize().unwrap();
        let root = base.join("Templates");
        let id = "A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF";
        let body = format!(r#"{{"id":"{id}","name":"Match","templateType":"Full","fields":[{{"id":"{id}","fieldKey":"city","templateValue":"Oslo"}}]}}"#);
        std::fs::write(root.join(format!("{id}.json")), &body).unwrap();
        std::fs::write(root.join("notes.txt"), "ignored").unwrap();
        let record = crate::mcp_authorization::test_record(true, false, &[&base]);
        let lib = McpTemplateDiscovery {
            scope: TemplatesScope::Directory(root.clone()),
            auth: McpAuthorizationConfig::from_bytes(Some(record)),
        };
        let listed = lib.list(&json!({ "kind": "metadata" })).unwrap();
        assert_eq!(listed["kind"], "metadata");
        assert_eq!(listed["discoveryOnly"], true);
        assert_eq!(listed["applicationAuthorized"], false);
        assert_eq!(listed["templates"][0]["id"], id.to_ascii_lowercase());
        assert_eq!(listed["templates"][0]["name"], "Match");
        assert_eq!(listed["templates"][0]["revision"], crate::team_storage::revision_for_bytes(body.as_bytes()));
        assert_eq!(lib.list(&json!({ "kind": "develop" })).unwrap()["templates"], json!([]));
        assert_eq!(code(lib.list(&json!({}))), "invalid_arguments");
        assert_eq!(code(lib.list(&json!({ "kind": "metadata", "x": 1 }))), "invalid_arguments");

        // One bad file fails the listing, as in SwiftUI.
        std::fs::write(root.join("B1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF.json"), r#"{"id":"C1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF","name":"x","templateType":"Full"}"#).unwrap();
        assert_eq!(code(lib.list(&json!({ "kind": "metadata" }))), "invalidInventory");

        let cloud = McpTemplateDiscovery {
            scope: TemplatesScope::Unavailable(DiscoveryError::CustomFolderRequired),
            auth: McpAuthorizationConfig::from_bytes(None),
        };
        assert_eq!(code(cloud.list(&json!({ "kind": "metadata" }))), "customFolderRequired");
        let _ = std::fs::remove_dir_all(&base);
    }
}
