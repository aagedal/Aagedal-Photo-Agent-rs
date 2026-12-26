#![allow(dead_code)]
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
    Executed,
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
    #[serde(default)]
    pub executed_at_utc: Option<String>,
    #[serde(default)]
    pub execution_summary: Option<String>,
}

/// Staged Auto Draft Develop plan item (per-photo exposure/WB/tone adjustments awaiting review).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoDraftPlanItem {
    pub photo_path: String,
    #[serde(default)]
    pub exposure_ev: f32,
    #[serde(default)]
    pub temperature: f32,
    #[serde(default)]
    pub tint: f32,
    #[serde(default)]
    pub highlights: f32,
    #[serde(default)]
    pub shadows: f32,
    #[serde(default)]
    pub contrast: f32,
    #[serde(default)]
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoDraftPlan {
    pub id: String,
    pub title: String,
    pub created_at_utc: String,
    pub updated_at_utc: String,
    pub status: PatchPlanStatus,
    pub items: Vec<AutoDraftPlanItem>,
}

/// Staged Ingest plan (source -> destination copy/move with rename & metadata template).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestPlan {
    pub id: String,
    pub title: String,
    pub source_dir: String,
    pub destination_dir: String,
    #[serde(default)]
    pub rename_pattern: String,
    #[serde(default)]
    pub template_name: Option<String>,
    #[serde(default)]
    pub verify_sha256: bool,
    pub created_at_utc: String,
    pub updated_at_utc: String,
    pub status: PatchPlanStatus,
}

/// Staged Export plan (preset, destination folder, codec/C2PA options, and target photos).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportPlan {
    pub id: String,
    pub title: String,
    pub output_dir: String,
    pub format: String,
    #[serde(default)]
    pub preset_name: Option<String>,
    #[serde(default)]
    pub sign_c2pa: bool,
    pub photo_paths: Vec<String>,
    pub created_at_utc: String,
    pub updated_at_utc: String,
    pub status: PatchPlanStatus,
}

/// Staged Voice Memo Transcription plan (paired photo <-> WAV memos + Whisper/VAD parameters).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTranscriptionPlanItem {
    pub photo_path: String,
    pub wav_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTranscriptionPlan {
    pub id: String,
    pub title: String,
    pub language: String,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub use_silero_vad: bool,
    pub items: Vec<VoiceTranscriptionPlanItem>,
    pub created_at_utc: String,
    pub updated_at_utc: String,
    pub status: PatchPlanStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkflowPlansStore {
    pub auto_draft_plans: Vec<AutoDraftPlan>,
    pub ingest_plans: Vec<IngestPlan>,
    pub export_plans: Vec<ExportPlan>,
    pub voice_transcription_plans: Vec<VoiceTranscriptionPlan>,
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

pub fn load_workflow_plans_from(dir: &Path) -> WorkflowPlansStore {
    let path = dir.join("workflow_plans.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_workflow_plans_to(dir: &Path, store: &WorkflowPlansStore) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("workflow_plans.json");
    let json = serde_json::to_string_pretty(store)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Write/merge an `IptcPatchPlanItem` directly into the photo's adjacent `.xmp` sidecar
/// so both Aagedal Photo Agent and external XMP-aware tools pick up the approved patch.
pub fn apply_iptc_patch_item_to_xmp(item: &IptcPatchPlanItem) -> Result<PathBuf> {
    let photo = Path::new(&item.photo_path);
    if !photo.is_file() {
        return Err(anyhow!(
            "Target photo does not exist on disk: {}",
            photo.display()
        ));
    }
    let ext = photo
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    const PHOTO_EXTS: &[&str] = &[
        "jpg", "jpeg", "png", "tif", "tiff", "webp", "jxl", "heic", "heif", "hif", "avif",
        "arw", "cr2", "cr3", "nef", "nrw", "raf", "dng", "orf", "rw2", "pef", "srw", "x3f",
    ];
    if !PHOTO_EXTS.contains(&ext.as_str()) {
        return Err(anyhow!(
            "Refusing to write XMP sidecar for non-photo path: {}",
            photo.display()
        ));
    }
    let xmp_path = photo.with_extension("xmp");

    let existing = std::fs::read_to_string(&xmp_path).unwrap_or_default();
    let mut attrs = Vec::new();
    let mut body_blocks = Vec::new();

    for (raw_key, val) in &item.set_fields {
        let key = raw_key.trim().to_ascii_lowercase();
        let esc = xml_escape(val.trim());
        match key.as_str() {
            "headline" => attrs.push(format!("photoshop:Headline=\"{esc}\"")),
            "credit" => attrs.push(format!("photoshop:Credit=\"{esc}\"")),
            "source" => attrs.push(format!("photoshop:Source=\"{esc}\"")),
            "city" => attrs.push(format!("photoshop:City=\"{esc}\"")),
            "state" | "province" => attrs.push(format!("photoshop:State=\"{esc}\"")),
            "country" => attrs.push(format!("photoshop:Country=\"{esc}\"")),
            "sublocation" | "location" => attrs.push(format!("Iptc4xmpCore:Location=\"{esc}\"")),
            "job_id" | "transmission_reference" => {
                attrs.push(format!("photoshop:TransmissionReference=\"{esc}\""))
            }
            "instructions" => attrs.push(format!("photoshop:Instructions=\"{esc}\"")),
            "caption_writer" => attrs.push(format!("photoshop:CaptionWriter=\"{esc}\"")),
            "description" | "caption" => body_blocks.push(format!(
                "      <dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{esc}</rdf:li></rdf:Alt></dc:description>"
            )),
            "title" => body_blocks.push(format!(
                "      <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{esc}</rdf:li></rdf:Alt></dc:title>"
            )),
            "copyright" | "rights" => body_blocks.push(format!(
                "      <dc:rights><rdf:Alt><rdf:li xml:lang=\"x-default\">{esc}</rdf:li></rdf:Alt></dc:rights>"
            )),
            "creator" | "byline" => body_blocks.push(format!(
                "      <dc:creator><rdf:Seq><rdf:li>{esc}</rdf:li></rdf:Seq></dc:creator>"
            )),
            _ => {}
        }
    }

    if !item.add_keywords.is_empty() {
        let lis: String = item
            .add_keywords
            .iter()
            .filter(|k| !k.trim().is_empty())
            .map(|k| format!("<rdf:li>{}</rdf:li>", xml_escape(k.trim())))
            .collect();
        if !lis.is_empty() {
            body_blocks.push(format!("      <dc:subject><rdf:Bag>{lis}</rdf:Bag></dc:subject>"));
        }
    }

    if !item.add_persons.is_empty() {
        let lis: String = item
            .add_persons
            .iter()
            .filter(|p| !p.trim().is_empty())
            .map(|p| format!("<rdf:li>{}</rdf:li>", xml_escape(p.trim())))
            .collect();
        if !lis.is_empty() {
            body_blocks.push(format!(
                "      <Iptc4xmpExt:PersonInImage><rdf:Bag>{lis}</rdf:Bag></Iptc4xmpExt:PersonInImage>"
            ));
        }
    }

    let attr_str = if attrs.is_empty() {
        String::new()
    } else {
        format!("\n      {}", attrs.join("\n      "))
    };
    let body_str = if body_blocks.is_empty() {
        String::new()
    } else {
        format!("\n{}\n    ", body_blocks.join("\n"))
    };

    let xmp_doc = if existing.contains("</rdf:RDF>") {
        let patch_desc = format!(
            "    <rdf:Description rdf:about=\"\"\n      xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n      xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"\n      xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\"\n      xmlns:Iptc4xmpExt=\"http://iptc.org/std/Iptc4xmpExt/2008-02-29/\"{attr_str}>{body_str}</rdf:Description>\n"
        );
        existing.replacen("</rdf:RDF>", &format!("{patch_desc}  </rdf:RDF>"), 1)
    } else {
        format!(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n  <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n    <rdf:Description rdf:about=\"\"\n      xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n      xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"\n      xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\"\n      xmlns:Iptc4xmpExt=\"http://iptc.org/std/Iptc4xmpExt/2008-02-29/\"{attr_str}>{body_str}</rdf:Description>\n  </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n"
        )
    };

    let tmp = xmp_path.with_extension("xmp.tmp");
    std::fs::write(&tmp, xmp_doc)?;
    std::fs::rename(&tmp, &xmp_path)?;
    Ok(xmp_path)
}

/// Execute an **already-approved** IPTC patch plan by writing XMP sidecar patches for each item.
pub fn execute_iptc_patch_plan_in(dir: &Path, plan_id: &str) -> Result<IptcPatchPlan> {
    let mut store = load_patch_plan_store_from(dir);
    let plan = store
        .plans
        .iter_mut()
        .find(|p| p.id == plan_id)
        .ok_or_else(|| anyhow!("IPTC patch plan '{plan_id}' not found"))?;
    if plan.status != PatchPlanStatus::Approved {
        return Err(anyhow!(
            "Plan '{plan_id}' must be approved before execution (current status: {:?})",
            plan.status
        ));
    }
    let mut written = 0usize;
    let mut errors = Vec::new();
    for item in &plan.items {
        match apply_iptc_patch_item_to_xmp(item) {
            Ok(_) => written += 1,
            Err(e) => errors.push(format!("{}: {e}", item.photo_path)),
        }
    }
    if written == 0 && !errors.is_empty() {
        return Err(anyhow!(
            "Failed to execute plan '{plan_id}': {}",
            errors.join("; ")
        ));
    }
    let now = Utc::now().to_rfc3339();
    plan.status = PatchPlanStatus::Executed;
    plan.updated_at_utc = now.clone();
    plan.executed_at_utc = Some(now);
    plan.execution_summary = Some(if errors.is_empty() {
        format!("Applied XMP IPTC patches to {written} photo(s).")
    } else {
        format!(
            "Applied XMP IPTC patches to {written}/{} photo(s); {} error(s).",
            plan.items.len(),
            errors.len()
        )
    });
    let updated = plan.clone();
    save_patch_plan_store_to(dir, &store)?;
    let _ = append_operation_to(
        dir,
        "execute_iptc_patch_plan",
        format!(
            "Executed plan '{}' ({written}/{} XMP sidecars written)",
            updated.title,
            updated.items.len()
        ),
        "executed",
    );
    Ok(updated)
}

#[allow(dead_code)]
pub fn review_patch_plan_in(dir: &Path, plan_id: &str, approve: bool) -> Result<IptcPatchPlan> {
    let mut store = load_patch_plan_store_from(dir);
    let plan = store
        .plans
        .iter_mut()
        .find(|p| p.id == plan_id)
        .ok_or_else(|| anyhow!("IPTC patch plan '{plan_id}' not found"))?;
    if plan.status == PatchPlanStatus::Executed {
        return Err(anyhow!(
            "IPTC patch plan '{plan_id}' was already executed and cannot be re-reviewed"
        ));
    }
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
                "name": "execute_iptc_patch_plan",
                "description": "Execute an approved IPTC patch plan by writing XMP sidecars for every photo item.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "plan_id": { "type": "string" }
                    },
                    "required": ["plan_id"]
                }
            },
            {
                "name": "create_auto_draft_plan",
                "description": "Stage a Develop Auto Draft adjustment plan (exposure/WB/tone per photo) for photographer review.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "items": { "type": "array" }
                    },
                    "required": ["title", "items"]
                }
            },
            {
                "name": "create_ingest_plan",
                "description": "Stage an Ingest plan (source card -> destination folder with rename pattern and optional template).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "source_dir": { "type": "string" },
                        "destination_dir": { "type": "string" },
                        "rename_pattern": { "type": "string" },
                        "template_name": { "type": "string" },
                        "verify_sha256": { "type": "boolean" }
                    },
                    "required": ["title", "source_dir", "destination_dir"]
                }
            },
            {
                "name": "create_export_plan",
                "description": "Stage a Delivery Export plan (output directory, format/preset, C2PA signing flag, photo list).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "output_dir": { "type": "string" },
                        "format": { "type": "string" },
                        "preset_name": { "type": "string" },
                        "sign_c2pa": { "type": "boolean" },
                        "photo_paths": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["title", "output_dir", "photo_paths"]
                }
            },
            {
                "name": "create_voice_transcription_plan",
                "description": "Stage a Voice Memo Whisper + Silero VAD transcription plan for a folder or explicit photo/WAV pairs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "folder": { "type": "string" },
                        "language": { "type": "string" },
                        "model_name": { "type": "string" },
                        "use_silero_vad": { "type": "boolean" },
                        "items": { "type": "array" }
                    },
                    "required": ["title"]
                }
            },
            {
                "name": "list_workflow_plans",
                "description": "List staged Auto Draft, Ingest, Export, and Voice Transcription plans.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "review_workflow_plan",
                "description": "Approve or reject a staged Auto Draft, Ingest, Export, or Voice Transcription plan by plan_id.",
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
                    executed_at_utc: None,
                    execution_summary: None,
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
            "execute_iptc_patch_plan" => {
                let plan_id = args
                    .get("plan_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'plan_id'"))?;
                let executed = execute_iptc_patch_plan_in(&self.auto_dir(), plan_id)?;
                Ok(serde_json::to_value(executed)?)
            }
            "create_auto_draft_plan" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("Missing required 'title'"))?
                    .to_string();
                let raw_items = args
                    .get("items")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("Missing required 'items' array"))?;
                let mut items = Vec::with_capacity(raw_items.len());
                for it in raw_items {
                    items.push(serde_json::from_value::<AutoDraftPlanItem>(it.clone())?);
                }
                let now = Utc::now();
                let plan = AutoDraftPlan {
                    id: format!("autodraft-{}", now.timestamp_millis()),
                    title: title.clone(),
                    created_at_utc: now.to_rfc3339(),
                    updated_at_utc: now.to_rfc3339(),
                    status: PatchPlanStatus::PendingReview,
                    items,
                };
                let mut store = load_workflow_plans_from(&self.auto_dir());
                store.auto_draft_plans.insert(0, plan.clone());
                save_workflow_plans_to(&self.auto_dir(), &store)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Staged Auto Draft plan '{title}' ({} photo(s))", plan.items.len()),
                    "pending_review",
                );
                Ok(serde_json::to_value(plan)?)
            }
            "create_ingest_plan" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("Missing required 'title'"))?
                    .to_string();
                let source_dir = args
                    .get("source_dir")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing required 'source_dir'"))?
                    .to_string();
                let destination_dir = args
                    .get("destination_dir")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing required 'destination_dir'"))?
                    .to_string();
                let now = Utc::now();
                let plan = IngestPlan {
                    id: format!("ingest-{}", now.timestamp_millis()),
                    title: title.clone(),
                    source_dir,
                    destination_dir,
                    rename_pattern: args
                        .get("rename_pattern")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    template_name: args
                        .get("template_name")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    verify_sha256: args
                        .get("verify_sha256")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    created_at_utc: now.to_rfc3339(),
                    updated_at_utc: now.to_rfc3339(),
                    status: PatchPlanStatus::PendingReview,
                };
                let mut store = load_workflow_plans_from(&self.auto_dir());
                store.ingest_plans.insert(0, plan.clone());
                save_workflow_plans_to(&self.auto_dir(), &store)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Staged Ingest plan '{title}'"),
                    "pending_review",
                );
                Ok(serde_json::to_value(plan)?)
            }
            "create_export_plan" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("Missing required 'title'"))?
                    .to_string();
                let output_dir = args
                    .get("output_dir")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing required 'output_dir'"))?
                    .to_string();
                let photo_paths: Vec<String> = args
                    .get("photo_paths")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("Missing required 'photo_paths' array"))?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                let now = Utc::now();
                let plan = ExportPlan {
                    id: format!("export-{}", now.timestamp_millis()),
                    title: title.clone(),
                    output_dir,
                    format: args
                        .get("format")
                        .and_then(Value::as_str)
                        .unwrap_or("jpeg")
                        .to_string(),
                    preset_name: args
                        .get("preset_name")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    sign_c2pa: args
                        .get("sign_c2pa")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    photo_paths,
                    created_at_utc: now.to_rfc3339(),
                    updated_at_utc: now.to_rfc3339(),
                    status: PatchPlanStatus::PendingReview,
                };
                let mut store = load_workflow_plans_from(&self.auto_dir());
                store.export_plans.insert(0, plan.clone());
                save_workflow_plans_to(&self.auto_dir(), &store)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Staged Export plan '{title}' ({} photo(s))", plan.photo_paths.len()),
                    "pending_review",
                );
                Ok(serde_json::to_value(plan)?)
            }
            "create_voice_transcription_plan" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("Missing required 'title'"))?
                    .to_string();
                let mut items: Vec<VoiceTranscriptionPlanItem> = args
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| serde_json::from_value::<VoiceTranscriptionPlanItem>(v.clone()).ok())
                            .collect()
                    })
                    .unwrap_or_default();
                if items.is_empty()
                    && let Some(folder) = args.get("folder").and_then(Value::as_str)
                {
                    let dir = Path::new(folder);
                    if dir.is_dir() {
                        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
                            .flatten()
                            .map(|e| e.path())
                            .filter(|p| p.is_file())
                            .collect();
                        entries.sort();
                        for p in &entries {
                            let ext = p
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            if matches!(
                                ext.as_str(),
                                "jpg" | "jpeg" | "arw" | "cr2" | "cr3" | "nef" | "dng" | "raf" | "orf"
                            ) {
                                let wav_upper = p.with_extension("WAV");
                                let wav_lower = p.with_extension("wav");
                                let found = if wav_upper.is_file() {
                                    Some(wav_upper)
                                } else if wav_lower.is_file() {
                                    Some(wav_lower)
                                } else {
                                    None
                                };
                                if let Some(w) = found {
                                    items.push(VoiceTranscriptionPlanItem {
                                        photo_path: p.to_string_lossy().to_string(),
                                        wav_path: w.to_string_lossy().to_string(),
                                    });
                                }
                            }
                        }
                    }
                }
                let now = Utc::now();
                let plan = VoiceTranscriptionPlan {
                    id: format!("voice-{}", now.timestamp_millis()),
                    title: title.clone(),
                    language: args
                        .get("language")
                        .and_then(Value::as_str)
                        .unwrap_or("auto")
                        .to_string(),
                    model_name: args
                        .get("model_name")
                        .and_then(Value::as_str)
                        .unwrap_or("ggml-base.bin")
                        .to_string(),
                    use_silero_vad: args
                        .get("use_silero_vad")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    items,
                    created_at_utc: now.to_rfc3339(),
                    updated_at_utc: now.to_rfc3339(),
                    status: PatchPlanStatus::PendingReview,
                };
                let mut store = load_workflow_plans_from(&self.auto_dir());
                store.voice_transcription_plans.insert(0, plan.clone());
                save_workflow_plans_to(&self.auto_dir(), &store)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!(
                        "Staged Voice Transcription plan '{title}' ({} memo(s))",
                        plan.items.len()
                    ),
                    "pending_review",
                );
                Ok(serde_json::to_value(plan)?)
            }
            "list_workflow_plans" => {
                let store = load_workflow_plans_from(&self.auto_dir());
                Ok(serde_json::to_value(store)?)
            }
            "review_workflow_plan" => {
                let plan_id = args
                    .get("plan_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'plan_id'"))?;
                let approve = args
                    .get("approve")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| anyhow!("Missing boolean 'approve'"))?;
                let next_status = if approve {
                    PatchPlanStatus::Approved
                } else {
                    PatchPlanStatus::Rejected
                };
                let now = Utc::now().to_rfc3339();
                let mut store = load_workflow_plans_from(&self.auto_dir());
                let mut matched_title: Option<String> = None;
                for p in &mut store.auto_draft_plans {
                    if p.id == plan_id {
                        p.status = next_status;
                        p.updated_at_utc = now.clone();
                        matched_title = Some(p.title.clone());
                    }
                }
                for p in &mut store.ingest_plans {
                    if p.id == plan_id {
                        p.status = next_status;
                        p.updated_at_utc = now.clone();
                        matched_title = Some(p.title.clone());
                    }
                }
                for p in &mut store.export_plans {
                    if p.id == plan_id {
                        p.status = next_status;
                        p.updated_at_utc = now.clone();
                        matched_title = Some(p.title.clone());
                    }
                }
                for p in &mut store.voice_transcription_plans {
                    if p.id == plan_id {
                        p.status = next_status;
                        p.updated_at_utc = now.clone();
                        matched_title = Some(p.title.clone());
                    }
                }
                let title = matched_title
                    .ok_or_else(|| anyhow!("Workflow plan '{plan_id}' not found"))?;
                save_workflow_plans_to(&self.auto_dir(), &store)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!(
                        "{} workflow plan '{title}'",
                        if approve { "Approved" } else { "Rejected" }
                    ),
                    if approve { "approved" } else { "rejected" },
                );
                Ok(json!({ "plan_id": plan_id, "title": title, "status": next_status }))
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

        // Execute approved IPTC patch plan -> writes valid XMP sidecar with patched headline/keywords/persons
        let exec_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 55,
                "method": "tools/call",
                "params": { "name": "execute_iptc_patch_plan", "arguments": { "plan_id": plan_id } }
            }))
            .unwrap();
        assert_eq!(
            exec_resp["result"]["structuredContent"]["status"],
            "executed"
        );
        let written_xmp = std::fs::read_to_string(shoot.join("DSC0001.xmp")).unwrap();
        assert!(written_xmp.contains("Oslo derby kickoff"));
        assert!(written_xmp.contains("Erling Haaland"));

        // Stage Auto Draft, Ingest, Export, and Voice Transcription plans
        let voice_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 56,
                "method": "tools/call",
                "params": {
                    "name": "create_voice_transcription_plan",
                    "arguments": { "title": "Transcribe Shoot", "folder": shoot.to_string_lossy(), "language": "no" }
                }
            }))
            .unwrap();
        assert_eq!(
            voice_resp["result"]["structuredContent"]["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let export_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 57,
                "method": "tools/call",
                "params": {
                    "name": "create_export_plan",
                    "arguments": {
                        "title": "Wire Desk Export",
                        "output_dir": tmp.join("out").to_string_lossy(),
                        "format": "avif",
                        "sign_c2pa": true,
                        "photo_paths": [shoot.join("DSC0001.ARW").to_string_lossy()]
                    }
                }
            }))
            .unwrap();
        let exp_id = export_resp["result"]["structuredContent"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let rev_wf = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 58,
                "method": "tools/call",
                "params": {
                    "name": "review_workflow_plan",
                    "arguments": { "plan_id": exp_id, "approve": true }
                }
            }))
            .unwrap();
        assert_eq!(rev_wf["result"]["structuredContent"]["status"], "approved");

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
