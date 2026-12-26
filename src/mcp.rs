//! Local Model Context Protocol (MCP) automation server core, durable IPTC patch plan store,
//! and operation registry (matching SwiftUI `MCPServerCore`, `MCPIPTCPatchPlanStore`, and
//! `AutomationOperationRegistry`).
//!
//! Shared between the main GUI app (for human review/approval of queued agent plans) and the
//! standalone `photo-agent-mcp` stdio JSON-RPC 2.0 server binary.

use anyhow::{Result, anyhow};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub fn mcp_config_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("APA_CONFIG_DIR")
        && !override_dir.trim().is_empty()
    {
        return PathBuf::from(override_dir);
    }
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("aagedal-photo-agent")
}

pub fn automation_dir() -> PathBuf {
    mcp_config_dir().join("automation")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchPlanStatus {
    PendingReview,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IptcPatchPlanItem {
    pub photo_path: String,
    pub set_fields: BTreeMap<String, String>,
    pub add_keywords: Vec<String>,
    pub add_persons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IptcPatchPlan {
    pub id: String,
    pub title: String,
    pub rationale: String,
    pub created_at_utc: String,
    pub updated_at_utc: String,
    pub status: PatchPlanStatus,
    pub items: Vec<IptcPatchPlanItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationOperationRecord {
    pub id: String,
    pub timestamp_utc: String,
    pub tool_name: String,
    pub summary: String,
    pub outcome: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IptcPatchPlanStore {
    pub plans: Vec<IptcPatchPlan>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationOperationRegistry {
    pub operations: Vec<AutomationOperationRecord>,
}

pub fn load_patch_plan_store_from(dir: &Path) -> IptcPatchPlanStore {
    let path = dir.join("iptc_patch_plans.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_patch_plan_store_to(dir: &Path, store: &IptcPatchPlanStore) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("iptc_patch_plans.json");
    let json = serde_json::to_string_pretty(store)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn load_operation_registry_from(dir: &Path) -> AutomationOperationRegistry {
    let path = dir.join("operations.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn append_operation_to(
    dir: &Path,
    tool_name: &str,
    summary: impl Into<String>,
    outcome: &str,
) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut reg = load_operation_registry_from(dir);
    let now = Utc::now();
    reg.operations.insert(
        0,
        AutomationOperationRecord {
            id: format!("op-{}", now.timestamp_millis()),
            timestamp_utc: now.to_rfc3339(),
            tool_name: tool_name.to_string(),
            summary: summary.into(),
            outcome: outcome.to_string(),
        },
    );
    if reg.operations.len() > 250 {
        reg.operations.truncate(250);
    }
    let path = dir.join("operations.json");
    let json = serde_json::to_string_pretty(&reg)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

#[allow(dead_code)]
pub fn load_patch_plan_store() -> IptcPatchPlanStore {
    load_patch_plan_store_from(&automation_dir())
}

#[allow(dead_code)]
pub fn review_patch_plan_in(dir: &Path, plan_id: &str, approve: bool) -> Result<IptcPatchPlan> {
    let mut store = load_patch_plan_store_from(dir);
    let plan = store
        .plans
        .iter_mut()
        .find(|p| p.id == plan_id)
        .ok_or_else(|| anyhow!("IPTC patch plan '{plan_id}' not found"))?;
    plan.status = if approve {
        PatchPlanStatus::Approved
    } else {
        PatchPlanStatus::Rejected
    };
    plan.updated_at_utc = Utc::now().to_rfc3339();
    let updated = plan.clone();
    save_patch_plan_store_to(dir, &store)?;
    let _ = append_operation_to(
        dir,
        "review_iptc_patch_plan",
        format!(
            "{} plan '{}' ({} item(s))",
            if approve { "Approved" } else { "Rejected" },
            updated.title,
            updated.items.len()
        ),
        if approve { "approved" } else { "rejected" },
    );
    Ok(updated)
}

/// Pure JSON-RPC 2.0 MCP request dispatcher.
pub struct McpServer {
    pub config_dir: PathBuf,
}

impl McpServer {
    pub fn new(config_dir: PathBuf) -> Self {
        Self { config_dir }
    }

    fn auto_dir(&self) -> PathBuf {
        self.config_dir.join("automation")
    }

    pub fn tool_definitions(&self) -> Value {
        json!([
            {
                "name": "list_folder_photos",
                "description": "List photo files and adjacent .xmp / .WAV sidecars inside a folder.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "folder": { "type": "string", "description": "Absolute folder path" }
                    },
                    "required": ["folder"]
                }
            },
            {
                "name": "list_templates",
                "description": "List saved metadata templates from Aagedal Photo Agent configuration.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_teams",
                "description": "List saved sports/editorial team rosters and active assignment teams.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_missions",
                "description": "List planning missions and editorial assignments.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_delivery_receipts",
                "description": "List privacy-preserving delivery receipts recorded by the Deliver workspace.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "create_iptc_patch_plan",
                "description": "Stage a reviewed IPTC metadata patch plan (never writes directly until approved by the photographer).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "rationale": { "type": "string" },
                        "items": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "photo_path": { "type": "string" },
                                    "set_fields": { "type": "object" },
                                    "add_keywords": { "type": "array", "items": { "type": "string" } },
                                    "add_persons": { "type": "array", "items": { "type": "string" } }
                                },
                                "required": ["photo_path"]
                            }
                        }
                    },
                    "required": ["title", "items"]
                }
            },
            {
                "name": "list_iptc_patch_plans",
                "description": "List pending, approved, and rejected IPTC metadata patch plans.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "review_iptc_patch_plan",
                "description": "Approve or reject a staged IPTC metadata patch plan by plan_id.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "plan_id": { "type": "string" },
                        "approve": { "type": "boolean" }
                    },
                    "required": ["plan_id", "approve"]
                }
            },
            {
                "name": "list_automation_operations",
                "description": "Inspect the durable MCP automation operation audit history.",
                "inputSchema": { "type": "object", "properties": {} }
            }
        ])
    }

    /// Handle a single JSON-RPC 2.0 request object; returns `None` for notifications with no `id`.
    pub fn handle_request(&self, req: &Value) -> Option<Value> {
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);

        if method == "notifications/initialized" && id.is_none() {
            return None;
        }
        let id = id?;

        match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": "photo-agent-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            })),
            "ping" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            })),
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": self.tool_definitions() }
            })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match self.dispatch_tool(name, &args) {
                    Ok(payload) => Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
                            }],
                            "structuredContent": payload
                        }
                    })),
                    Err(e) => Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": true,
                            "content": [{ "type": "text", "text": e.to_string() }]
                        }
                    })),
                }
            }
            _ => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            })),
        }
    }

    fn read_json_file_or_empty(&self, file_name: &str) -> Value {
        let path = self.config_dir.join(file_name);
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .unwrap_or_else(|| json!([]))
    }

    fn dispatch_tool(&self, name: &str, args: &Value) -> Result<Value> {
        match name {
            "list_folder_photos" => {
                let folder = args
                    .get("folder")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing required parameter 'folder'"))?;
                let dir = Path::new(folder);
                if !dir.is_dir() {
                    return Err(anyhow!("Folder does not exist: {folder}"));
                }
                let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file())
                    .collect();
                entries.sort();
                let mut photos = Vec::new();
                for p in &entries {
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let is_photo = matches!(
                        ext.as_str(),
                        "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp" | "jxl" | "heic" | "heif"
                            | "arw" | "cr2" | "cr3" | "nef" | "nrw" | "dng" | "raf" | "orf" | "rw2" | "pef"
                    );
                    if !is_photo {
                        continue;
                    }
                    let has_xmp = p.with_extension("xmp").is_file()
                        || p.with_extension(format!("{ext}.xmp")).is_file();
                    let has_wav = p.with_extension("WAV").is_file() || p.with_extension("wav").is_file();
                    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                    photos.push(json!({
                        "file_name": p.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                        "path": p.to_string_lossy(),
                        "extension": ext,
                        "size_bytes": size,
                        "has_xmp_sidecar": has_xmp,
                        "has_voice_memo_wav": has_wav
                    }));
                }
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Listed {} photo(s) in {folder}", photos.len()),
                    "ok",
                );
                Ok(json!({ "folder": folder, "count": photos.len(), "photos": photos }))
            }
            "list_templates" => Ok(json!({ "templates": self.read_json_file_or_empty("templates.json") })),
            "list_teams" => Ok(json!({ "teams": self.read_json_file_or_empty("teams.json") })),
            "list_missions" => Ok(json!({ "missions": self.read_json_file_or_empty("missions.json") })),
            "list_delivery_receipts" => {
                Ok(json!({ "receipts": self.read_json_file_or_empty("delivery_receipts.json") }))
            }
            "create_iptc_patch_plan" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("Missing required 'title'"))?
                    .to_string();
                let rationale = args
                    .get("rationale")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let raw_items = args
                    .get("items")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("Missing required 'items' array"))?;
                if raw_items.is_empty() {
                    return Err(anyhow!("IPTC patch plan must include at least one item"));
                }
                let mut items = Vec::with_capacity(raw_items.len());
                for it in raw_items {
                    let photo_path = it
                        .get("photo_path")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow!("Item missing 'photo_path'"))?
                        .to_string();
                    let mut set_fields = BTreeMap::new();
                    if let Some(obj) = it.get("set_fields").and_then(Value::as_object) {
                        for (k, v) in obj {
                            if let Some(s) = v.as_str() {
                                set_fields.insert(k.clone(), s.to_string());
                            }
                        }
                    }
                    let add_keywords = it
                        .get("add_keywords")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let add_persons = it
                        .get("add_persons")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    items.push(IptcPatchPlanItem {
                        photo_path,
                        set_fields,
                        add_keywords,
                        add_persons,
                    });
                }
                let now = Utc::now();
                let plan = IptcPatchPlan {
                    id: format!("plan-{}", now.timestamp_millis()),
                    title: title.clone(),
                    rationale,
                    created_at_utc: now.to_rfc3339(),
                    updated_at_utc: now.to_rfc3339(),
                    status: PatchPlanStatus::PendingReview,
                    items,
                };
                let mut store = load_patch_plan_store_from(&self.auto_dir());
                store.plans.insert(0, plan.clone());
                save_patch_plan_store_to(&self.auto_dir(), &store)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Staged IPTC patch plan '{title}' ({} item(s))", plan.items.len()),
                    "pending_review",
                );
                Ok(serde_json::to_value(plan)?)
            }
            "list_iptc_patch_plans" => {
                let store = load_patch_plan_store_from(&self.auto_dir());
                Ok(serde_json::to_value(store)?)
            }
            "review_iptc_patch_plan" => {
                let plan_id = args
                    .get("plan_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'plan_id'"))?;
                let approve = args
                    .get("approve")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| anyhow!("Missing boolean 'approve'"))?;
                let updated = review_patch_plan_in(&self.auto_dir(), plan_id, approve)?;
                Ok(serde_json::to_value(updated)?)
            }
            "list_automation_operations" => {
                let reg = load_operation_registry_from(&self.auto_dir());
                Ok(serde_json::to_value(reg)?)
            }
            other => Err(anyhow!("Unknown MCP tool: {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_server_handles_initialize_tools_folder_scan_and_patch_plan_lifecycle() {
        let tmp = std::env::temp_dir().join("apa_mcp_server_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let cfg = tmp.join("config");
        let shoot = tmp.join("shoot");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&shoot).unwrap();
        std::fs::write(shoot.join("DSC0001.ARW"), b"raw").unwrap();
        std::fs::write(shoot.join("DSC0001.xmp"), b"<xmp/>").unwrap();
        std::fs::write(shoot.join("DSC0001.WAV"), b"RIFF").unwrap();

        let server = McpServer::new(cfg.clone());

        // Initialize + tools/list
        let init_resp = server
            .handle_request(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
            .unwrap();
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "photo-agent-mcp");

        let list_resp = server
            .handle_request(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .unwrap();
        assert!(list_resp["result"]["tools"].as_array().unwrap().len() >= 9);

        // Folder scan detects photo + XMP + WAV voice memo
        let scan_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "list_folder_photos",
                    "arguments": { "folder": shoot.to_string_lossy() }
                }
            }))
            .unwrap();
        let sc = &scan_resp["result"]["structuredContent"];
        assert_eq!(sc["count"], 1);
        assert_eq!(sc["photos"][0]["has_xmp_sidecar"], true);
        assert_eq!(sc["photos"][0]["has_voice_memo_wav"], true);

        // Stage an IPTC patch plan, list it, approve it, and verify durable operation registry
        let create_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "create_iptc_patch_plan",
                    "arguments": {
                        "title": "Match Headline Draft",
                        "rationale": "Drafted from voice memo",
                        "items": [{
                            "photo_path": shoot.join("DSC0001.ARW").to_string_lossy(),
                            "set_fields": { "headline": "Oslo derby kickoff" },
                            "add_keywords": ["football"],
                            "add_persons": ["Erling Haaland"]
                        }]
                    }
                }
            }))
            .unwrap();
        let plan_id = create_resp["result"]["structuredContent"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            create_resp["result"]["structuredContent"]["status"],
            "pending_review"
        );

        let rev_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "review_iptc_patch_plan",
                    "arguments": { "plan_id": plan_id, "approve": true }
                }
            }))
            .unwrap();
        assert_eq!(
            rev_resp["result"]["structuredContent"]["status"],
            "approved"
        );

        let ops_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": { "name": "list_automation_operations", "arguments": {} }
            }))
            .unwrap();
        assert!(
            ops_resp["result"]["structuredContent"]["operations"]
                .as_array()
                .unwrap()
                .len()
                >= 3
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
