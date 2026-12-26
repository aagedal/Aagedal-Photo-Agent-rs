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
    #[serde(default)]
    pub cancellation_requested: bool,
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
            cancellation_requested: false,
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
pub fn load_workflow_plans() -> WorkflowPlansStore {
    load_workflow_plans_from(&automation_dir())
}

#[allow(dead_code)]
pub fn load_operation_registry() -> AutomationOperationRegistry {
    load_operation_registry_from(&automation_dir())
}

/// Request cooperative cancellation on a recorded automation operation (matches SwiftUI `7b76fd6d`).
pub fn cancel_operation_in(dir: &Path, op_id: &str) -> Result<AutomationOperationRecord> {
    let mut reg = load_operation_registry_from(dir);
    let rec = reg
        .operations
        .iter_mut()
        .find(|o| o.id == op_id)
        .ok_or_else(|| anyhow!("Operation '{op_id}' not found"))?;
    rec.cancellation_requested = true;
    if rec.outcome == "pending_review" || rec.outcome == "running" {
        rec.outcome = "cancelled".to_string();
    }
    let out = rec.clone();
    std::fs::create_dir_all(dir)?;
    let path = dir.join("operations.json");
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&reg)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(out)
}

/// Shared review helper for staged WorkflowPlans (Auto Draft, Ingest, Export, Voice Transcription).
pub fn review_workflow_plan_in(dir: &Path, plan_id: &str, approve: bool) -> Result<(String, PatchPlanStatus)> {
    let next_status = if approve {
        PatchPlanStatus::Approved
    } else {
        PatchPlanStatus::Rejected
    };
    let now = Utc::now().to_rfc3339();
    let mut store = load_workflow_plans_from(dir);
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
    let title = matched_title.ok_or_else(|| anyhow!("Workflow plan '{plan_id}' not found"))?;
    save_workflow_plans_to(dir, &store)?;
    let _ = append_operation_to(
        dir,
        "review_workflow_plan",
        format!(
            "{} workflow plan '{title}'",
            if approve { "Approved" } else { "Rejected" }
        ),
        if approve { "approved" } else { "rejected" },
    );
    Ok((title, next_status))
}

fn is_private_app_component(comp: &str) -> bool {
    matches!(
        comp,
        ".photo_metadata" | ".face_data" | ".apa_trash" | ".git" | ".DS_Store"
    ) || comp.starts_with('.')
}

/// Sanitize a single export subfolder name (matches SwiftUI commit `7b76fd6d`).
pub fn sanitize_mcp_subfolder_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 128
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// Validate an output directory path that may not exist yet: requires absolute path, rejects `..`,
/// NUL bytes, private app components, and symlinks along any existing prefix (`7b76fd6d`).
pub fn authorize_output_directory_path(raw: &str) -> Result<PathBuf> {
    if raw.contains('\0') || raw.len() > 4096 {
        return Err(anyhow!("Invalid output directory path"));
    }
    let normalized_raw: String = {
        #[cfg(target_os = "macos")]
        {
            if raw == "/var" || raw.starts_with("/var/") {
                format!("/private{raw}")
            } else if raw == "/tmp" || raw.starts_with("/tmp/") {
                format!("/private{raw}")
            } else if raw == "/etc" || raw.starts_with("/etc/") {
                format!("/private{raw}")
            } else {
                raw.to_string()
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            raw.to_string()
        }
    };
    let path = Path::new(&normalized_raw);
    if !path.is_absolute() {
        return Err(anyhow!("Output directory must be an absolute path: {raw}"));
    }
    let mut cursor = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::ParentDir => {
                return Err(anyhow!("Path traversal ('..') is refused in output directory: {raw}"));
            }
            std::path::Component::Normal(os) => {
                let s = os.to_string_lossy();
                if is_private_app_component(&s) {
                    return Err(anyhow!("Refusing private/hidden path component '{s}' in {raw}"));
                }
                cursor.push(os);
                if let Ok(meta) = std::fs::symlink_metadata(&cursor) {
                    if meta.file_type().is_symlink() {
                        return Err(anyhow!(
                            "Refusing symlink component '{}' in output path",
                            cursor.display()
                        ));
                    }
                    if !meta.is_dir() {
                        return Err(anyhow!(
                            "Non-directory path component '{}' in output path",
                            cursor.display()
                        ));
                    }
                }
            }
            std::path::Component::RootDir => cursor.push("/"),
            std::path::Component::Prefix(p) => cursor.push(p.as_os_str()),
            std::path::Component::CurDir => {}
        }
    }
    Ok(cursor)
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
        let mut tools = json!([
            {
                "name": "get_server_capabilities",
                "description": "Return supported MCP automation capabilities, protocol version, and tool domains.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_folder_contents",
                "description": "Paginated read-only listing of photos (with RAW/sidecar/WAV flags) and non-private subfolders inside a folder.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "folder": { "type": "string", "description": "Absolute folder path" },
                        "offset": { "type": "integer", "minimum": 0 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                    },
                    "required": ["folder"]
                }
            },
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
                "name": "get_team",
                "description": "Fetch a single team roster by team id or short code.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "team_id": { "type": "string" },
                        "code": { "type": "string" }
                    }
                }
            },
            {
                "name": "update_team",
                "description": "Update an existing team's name, sport, kit color, or roster while preserving linked Known People face IDs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "team_id": { "type": "string" },
                        "name": { "type": "string" },
                        "code": { "type": "string" },
                        "sport": { "type": "string" },
                        "members": { "type": "array" }
                    },
                    "required": ["team_id"]
                }
            },
            {
                "name": "list_missions",
                "description": "List planning missions and editorial assignments.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "get_mission",
                "description": "Fetch a single planned mission by mission id.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "mission_id": { "type": "string" } },
                    "required": ["mission_id"]
                }
            },
            {
                "name": "list_mission_presets",
                "description": "List saved Quick Mission Presets from Planning.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "get_folder_mission_context",
                "description": "Read a folder's .photo_metadata/mission_context.json (with parent fallback for RAW/JPEG subfolders).",
                "inputSchema": {
                    "type": "object",
                    "properties": { "folder": { "type": "string" } },
                    "required": ["folder"]
                }
            },
            {
                "name": "suggest_missions_for_folder",
                "description": "Suggest matching planned missions for a folder based on linked folders or YYYY-MM-DD folder name prefix.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "folder": { "type": "string" } },
                    "required": ["folder"]
                }
            },
            {
                "name": "create_mission",
                "description": "Create a new planned mission in missions.json (idempotent when matching title/schedule/metadata already exists).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "start_date": { "type": "string" },
                        "start_time": { "type": "string" },
                        "end_time": { "type": "string" },
                        "headline": { "type": "string" },
                        "description": { "type": "string" },
                        "city": { "type": "string" },
                        "country": { "type": "string" },
                        "event": { "type": "string" },
                        "job_id": { "type": "string" },
                        "keywords": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["title"]
                }
            },
            {
                "name": "update_mission",
                "description": "Update an existing planned mission by mission_id (supports optimistic expected_updated_at check).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "mission_id": { "type": "string" },
                        "expected_updated_at": { "type": "string" },
                        "title": { "type": "string" },
                        "headline": { "type": "string" },
                        "description": { "type": "string" },
                        "city": { "type": "string" },
                        "country": { "type": "string" },
                        "event": { "type": "string" },
                        "job_id": { "type": "string" }
                    },
                    "required": ["mission_id"]
                }
            },
            {
                "name": "delete_mission",
                "description": "Delete a planned mission by mission_id.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "mission_id": { "type": "string" } },
                    "required": ["mission_id"]
                }
            },
            {
                "name": "inspect_ingest_source",
                "description": "Read-only inspection of an SD card or source folder: counts RAW, JPEG, WAV companions, and date buckets.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "source_dir": { "type": "string" } },
                    "required": ["source_dir"]
                }
            },
            {
                "name": "plan_ingest",
                "description": "Read-only ingest preflight: validates output directory, computes dated subfolder layout, and reports destination collisions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "source_dir": { "type": "string" },
                        "destination_dir": { "type": "string" },
                        "subfolder_name": { "type": "string" },
                        "separate_raw_jpeg": { "type": "boolean" }
                    },
                    "required": ["source_dir", "destination_dir"]
                }
            }
        ])
        .as_array()
        .cloned()
        .unwrap_or_default();
        tools.extend(
            json!([
            {
                "name": "get_export_settings",
                "description": "Return saved Export Studio presets and supported formats, HDR modes, and output location modes.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "plan_export",
                "description": "Read-only export preflight: authorizes output directory, resolves HDR/SDR format folder, and reports existing-file collisions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "photo_paths": { "type": "array", "items": { "type": "string" } },
                        "format": { "type": "string" },
                        "hdr": { "type": "boolean" },
                        "location_mode": { "type": "string" },
                        "custom_subfolder_name": { "type": "string" },
                        "destination_dir": { "type": "string" }
                    },
                    "required": ["photo_paths"]
                }
            },
            {
                "name": "cancel_operation",
                "description": "Request cooperative cancellation of a recorded automation operation by operation_id.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "operation_id": { "type": "string" } },
                    "required": ["operation_id"]
                }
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
            .as_array()
            .cloned()
            .unwrap_or_default(),
        );
        Value::Array(tools)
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
            "get_server_capabilities" => Ok(json!({
                "server": "photo-agent-mcp",
                "version": env!("CARGO_PKG_VERSION"),
                "protocol_version": MCP_PROTOCOL_VERSION,
                "capabilities": [
                    "folder-browsing",
                    "iptc-patch-review",
                    "planning-read-write",
                    "team-library",
                    "auto-draft-staging",
                    "ingest-planning",
                    "export-planning",
                    "voice-transcription-staging",
                    "operation-cancellation"
                ]
            })),
            "list_folder_contents" => {
                let folder = args
                    .get("folder")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing required parameter 'folder'"))?;
                let dir = Path::new(folder);
                if !dir.is_dir() {
                    return Err(anyhow!("Folder does not exist: {folder}"));
                }
                let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(200)
                    .clamp(1, 500) as usize;

                let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
                    .flatten()
                    .map(|e| e.path())
                    .collect();
                entries.sort();
                let mut subfolders = Vec::new();
                let mut all_photos = Vec::new();
                for p in &entries {
                    let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if is_private_app_component(fname) {
                        continue;
                    }
                    if p.is_dir() {
                        subfolders.push(json!({
                            "name": fname,
                            "path": p.to_string_lossy()
                        }));
                        continue;
                    }
                    if !p.is_file() {
                        continue;
                    }
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let is_raw = matches!(
                        ext.as_str(),
                        "arw" | "cr2" | "cr3" | "nef" | "nrw" | "dng" | "raf" | "orf" | "rw2" | "pef" | "srw"
                    );
                    let is_photo = is_raw
                        || matches!(
                            ext.as_str(),
                            "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp" | "jxl" | "heic" | "heif" | "avif"
                        );
                    if !is_photo {
                        continue;
                    }
                    let has_xmp = p.with_extension("xmp").is_file()
                        || p.with_extension(format!("{ext}.xmp")).is_file();
                    let has_wav = p.with_extension("WAV").is_file() || p.with_extension("wav").is_file();
                    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                    all_photos.push(json!({
                        "file_name": fname,
                        "path": p.to_string_lossy(),
                        "extension": ext,
                        "is_raw": is_raw,
                        "size_bytes": size,
                        "has_xmp_sidecar": has_xmp,
                        "has_voice_memo_wav": has_wav
                    }));
                }
                let total_photos = all_photos.len();
                let paged: Vec<Value> = all_photos.into_iter().skip(offset).take(limit).collect();
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!(
                        "Listed {total_photos} photo(s) & {} subfolder(s) in {folder}",
                        subfolders.len()
                    ),
                    "ok",
                );
                Ok(json!({
                    "folder": folder,
                    "total_photos": total_photos,
                    "offset": offset,
                    "limit": limit,
                    "has_more": offset + paged.len() < total_photos,
                    "photos": paged,
                    "subfolders": subfolders
                }))
            }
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
            "get_team" => {
                let team_id = args.get("team_id").and_then(Value::as_str);
                let code = args.get("code").and_then(Value::as_str);
                let store = self.read_json_file_or_empty("teams.json");
                let found = store
                    .get("teams")
                    .and_then(Value::as_array)
                    .and_then(|arr| {
                        arr.iter().find(|t| {
                            team_id.is_some_and(|id| t.get("id").and_then(Value::as_str) == Some(id))
                                || code.is_some_and(|c| {
                                    t.get("code")
                                        .and_then(Value::as_str)
                                        .is_some_and(|tc| tc.eq_ignore_ascii_case(c))
                                })
                        })
                    })
                    .cloned()
                    .ok_or_else(|| anyhow!("Team not found"))?;
                Ok(found)
            }
            "update_team" => {
                let team_id = args
                    .get("team_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'team_id'"))?;
                let teams_path = self.config_dir.join("teams.json");
                let mut store: Value = std::fs::read_to_string(&teams_path)
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or_else(|| json!({ "teams": [], "active_team_ids": [] }));
                let teams = store
                    .get_mut("teams")
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| anyhow!("Invalid teams.json store"))?;
                let team = teams
                    .iter_mut()
                    .find(|t| t.get("id").and_then(Value::as_str) == Some(team_id))
                    .ok_or_else(|| anyhow!("Team '{team_id}' not found"))?;
                if let Some(n) = args.get("name").and_then(Value::as_str) {
                    team["name"] = json!(n.trim());
                }
                if let Some(c) = args.get("code").and_then(Value::as_str) {
                    team["code"] = json!(c.trim());
                }
                if let Some(sp) = args.get("sport").and_then(Value::as_str) {
                    team["sport"] = json!(sp.trim());
                }
                if let Some(new_members) = args.get("members").and_then(Value::as_array) {
                    // Preserve existing linked Known People face IDs by member number/name (`PR #149/#152`)
                    let existing_links: BTreeMap<String, Value> = team
                        .get("members")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|m| {
                                    let link = m.get("linked_known_person_id")?.clone();
                                    if link.is_null() {
                                        return None;
                                    }
                                    let key = m
                                        .get("number")
                                        .and_then(Value::as_str)
                                        .filter(|s| !s.is_empty())
                                        .or_else(|| m.get("name").and_then(Value::as_str))?
                                        .to_ascii_lowercase();
                                    Some((key, link))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut merged = Vec::with_capacity(new_members.len());
                    for m in new_members {
                        let mut mc = m.clone();
                        if mc.get("linked_known_person_id").is_none()
                            || mc["linked_known_person_id"].is_null()
                        {
                            let key = mc
                                .get("number")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .or_else(|| mc.get("name").and_then(Value::as_str))
                                .map(|s| s.to_ascii_lowercase());
                            if let Some(k) = key
                                && let Some(link) = existing_links.get(&k)
                            {
                                mc["linked_known_person_id"] = link.clone();
                            }
                        }
                        merged.push(mc);
                    }
                    team["members"] = Value::Array(merged);
                }
                let updated = team.clone();
                std::fs::create_dir_all(&self.config_dir)?;
                let tmp = teams_path.with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_string_pretty(&store)?)?;
                std::fs::rename(&tmp, &teams_path)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Updated team '{team_id}'"),
                    "ok",
                );
                Ok(updated)
            }
            "list_missions" => Ok(json!({ "missions": self.read_json_file_or_empty("missions.json") })),
            "get_mission" => {
                let mission_id = args
                    .get("mission_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'mission_id'"))?;
                let store = self.read_json_file_or_empty("missions.json");
                let found = store
                    .get("missions")
                    .and_then(Value::as_array)
                    .and_then(|arr| {
                        arr.iter()
                            .find(|m| m.get("id").and_then(Value::as_str) == Some(mission_id))
                    })
                    .cloned()
                    .ok_or_else(|| anyhow!("Mission '{mission_id}' not found"))?;
                Ok(found)
            }
            "list_mission_presets" => {
                let store = self.read_json_file_or_empty("missions.json");
                let presets = store
                    .get("quick_presets")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                Ok(json!({ "presets": presets }))
            }
            "get_folder_mission_context" => {
                let folder = args
                    .get("folder")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'folder'"))?;
                let dir = Path::new(folder);
                let direct = dir.join(".photo_metadata").join("mission_context.json");
                let resolved = if direct.is_file() {
                    Some(direct)
                } else if dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("RAW") || n.eq_ignore_ascii_case("JPEG"))
                {
                    dir.parent()
                        .map(|p| p.join(".photo_metadata").join("mission_context.json"))
                        .filter(|p| p.is_file())
                } else {
                    None
                };
                if let Some(p) = resolved {
                    let val: Value = serde_json::from_str(&std::fs::read_to_string(&p)?)?;
                    Ok(json!({ "folder": folder, "source_path": p.to_string_lossy(), "context": val }))
                } else {
                    Ok(json!({ "folder": folder, "context": Value::Null }))
                }
            }
            "suggest_missions_for_folder" => {
                let folder = args
                    .get("folder")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'folder'"))?;
                let folder_name = Path::new(folder)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let date_prefix = folder_name.get(0..10).unwrap_or("");
                let store = self.read_json_file_or_empty("missions.json");
                let suggestions: Vec<Value> = store
                    .get("missions")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter(|m| {
                                let linked = m
                                    .get("linked_folders")
                                    .and_then(Value::as_array)
                                    .is_some_and(|lf| {
                                        lf.iter().any(|x| x.as_str() == Some(folder))
                                    });
                                let date_match = !date_prefix.is_empty()
                                    && m.get("start_utc")
                                        .and_then(Value::as_str)
                                        .is_some_and(|s| s.starts_with(date_prefix));
                                linked || date_match
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(json!({ "folder": folder, "count": suggestions.len(), "suggestions": suggestions }))
            }
            "create_mission" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("Missing required 'title'"))?
                    .to_string();
                let start_date = args
                    .get("start_date")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let start_time = args
                    .get("start_time")
                    .and_then(Value::as_str)
                    .unwrap_or("12:00")
                    .trim()
                    .to_string();
                let end_time = args
                    .get("end_time")
                    .and_then(Value::as_str)
                    .unwrap_or("14:00")
                    .trim()
                    .to_string();
                let now = Utc::now();
                let date_str = if start_date.len() == 10 {
                    start_date
                } else {
                    now.format("%Y-%m-%d").to_string()
                };
                let start_utc = format!("{date_str}T{start_time}:00Z");
                let end_utc = format!("{date_str}T{end_time}:00Z");

                let missions_path = self.config_dir.join("missions.json");
                let mut store: Value = std::fs::read_to_string(&missions_path)
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or_else(|| json!({ "missions": [], "quick_presets": [] }));
                if store.get("missions").and_then(Value::as_array).is_none() {
                    store["missions"] = json!([]);
                }
                let headline = args.get("headline").and_then(Value::as_str).unwrap_or(&title);
                let description = args.get("description").and_then(Value::as_str).unwrap_or("");
                let city = args.get("city").and_then(Value::as_str).unwrap_or("");
                let country = args.get("country").and_then(Value::as_str).unwrap_or("");
                let event = args.get("event").and_then(Value::as_str).unwrap_or("");
                let job_id = args.get("job_id").and_then(Value::as_str).unwrap_or("");
                let keywords = args.get("keywords").cloned().unwrap_or_else(|| json!([]));

                // Full idempotency check across title, schedule, and editorial metadata (`7b76fd6d`)
                if let Some(existing) = store["missions"].as_array().and_then(|arr| {
                    arr.iter().find(|m| {
                        m.get("title").and_then(Value::as_str) == Some(title.as_str())
                            && m.get("start_utc").and_then(Value::as_str) == Some(start_utc.as_str())
                            && m.get("end_utc").and_then(Value::as_str) == Some(end_utc.as_str())
                            && m.pointer("/metadata/headline").and_then(Value::as_str)
                                == Some(headline)
                            && m.pointer("/metadata/description").and_then(Value::as_str)
                                == Some(description)
                            && m.pointer("/metadata/city").and_then(Value::as_str) == Some(city)
                            && m.pointer("/metadata/country").and_then(Value::as_str)
                                == Some(country)
                            && m.pointer("/metadata/event").and_then(Value::as_str) == Some(event)
                            && m.pointer("/metadata/job_id").and_then(Value::as_str) == Some(job_id)
                    })
                }) {
                    return Ok(json!({ "idempotent": true, "mission": existing }));
                }

                let id = format!("mission-{}", now.timestamp_millis());
                let mission = json!({
                    "id": id,
                    "title": title,
                    "start_utc": start_utc,
                    "end_utc": end_utc,
                    "updated_at": now.to_rfc3339(),
                    "metadata": {
                        "headline": headline,
                        "description": description,
                        "city": city,
                        "country": country,
                        "event": event,
                        "job_id": job_id,
                        "keywords": keywords
                    },
                    "linked_folders": []
                });
                store["missions"].as_array_mut().unwrap().push(mission.clone());
                std::fs::create_dir_all(&self.config_dir)?;
                let tmp = missions_path.with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_string_pretty(&store)?)?;
                std::fs::rename(&tmp, &missions_path)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Created mission '{}'", mission["title"].as_str().unwrap_or("")),
                    "ok",
                );
                Ok(json!({ "idempotent": false, "mission": mission }))
            }
            "update_mission" => {
                let mission_id = args
                    .get("mission_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'mission_id'"))?;
                let missions_path = self.config_dir.join("missions.json");
                let mut store: Value = std::fs::read_to_string(&missions_path)
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .ok_or_else(|| anyhow!("No missions.json found"))?;
                let arr = store
                    .get_mut("missions")
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| anyhow!("Invalid missions.json"))?;
                let mission = arr
                    .iter_mut()
                    .find(|m| m.get("id").and_then(Value::as_str) == Some(mission_id))
                    .ok_or_else(|| anyhow!("Mission '{mission_id}' not found"))?;
                if let Some(expected) = args.get("expected_updated_at").and_then(Value::as_str) {
                    let current = mission.get("updated_at").and_then(Value::as_str).unwrap_or("");
                    if current != expected {
                        return Err(anyhow!(
                            "Optimistic concurrency mismatch: expected updated_at '{expected}', found '{current}'"
                        ));
                    }
                }
                if let Some(t) = args.get("title").and_then(Value::as_str) {
                    mission["title"] = json!(t.trim());
                }
                if mission.get("metadata").and_then(Value::as_object).is_none() {
                    mission["metadata"] = json!({});
                }
                for key in ["headline", "description", "city", "country", "event", "job_id"] {
                    if let Some(v) = args.get(key).and_then(Value::as_str) {
                        mission["metadata"][key] = json!(v);
                    }
                }
                mission["updated_at"] = json!(Utc::now().to_rfc3339());
                let updated = mission.clone();
                let tmp = missions_path.with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_string_pretty(&store)?)?;
                std::fs::rename(&tmp, &missions_path)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Updated mission '{mission_id}'"),
                    "ok",
                );
                Ok(updated)
            }
            "delete_mission" => {
                let mission_id = args
                    .get("mission_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'mission_id'"))?;
                let missions_path = self.config_dir.join("missions.json");
                let mut store: Value = std::fs::read_to_string(&missions_path)
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .ok_or_else(|| anyhow!("No missions.json found"))?;
                let arr = store
                    .get_mut("missions")
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| anyhow!("Invalid missions.json"))?;
                let before = arr.len();
                arr.retain(|m| m.get("id").and_then(Value::as_str) != Some(mission_id));
                if arr.len() == before {
                    return Err(anyhow!("Mission '{mission_id}' not found"));
                }
                let tmp = missions_path.with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_string_pretty(&store)?)?;
                std::fs::rename(&tmp, &missions_path)?;
                let _ = append_operation_to(
                    &self.auto_dir(),
                    name,
                    format!("Deleted mission '{mission_id}'"),
                    "ok",
                );
                Ok(json!({ "deleted": true, "mission_id": mission_id }))
            }
            "inspect_ingest_source" => {
                let source_dir = args
                    .get("source_dir")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'source_dir'"))?;
                let root = Path::new(source_dir);
                if !root.is_dir() {
                    return Err(anyhow!("Source directory does not exist: {source_dir}"));
                }
                let mut stack = vec![root.to_path_buf()];
                let mut raw_count = 0usize;
                let mut jpeg_count = 0usize;
                let mut wav_count = 0usize;
                let mut total_bytes = 0u64;
                let mut date_counts: BTreeMap<String, usize> = BTreeMap::new();
                while let Some(dir) = stack.pop() {
                    let Ok(rd) = std::fs::read_dir(&dir) else {
                        continue;
                    };
                    for entry in rd.flatten() {
                        let p = entry.path();
                        let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                        if is_private_app_component(fname) {
                            continue;
                        }
                        if p.is_dir() {
                            stack.push(p);
                        } else if p.is_file() {
                            let ext = p
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            let meta = std::fs::metadata(&p).ok();
                            let bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                            if matches!(
                                ext.as_str(),
                                "arw" | "cr2" | "cr3" | "nef" | "nrw" | "dng" | "raf" | "orf" | "rw2" | "pef"
                            ) {
                                raw_count += 1;
                                total_bytes += bytes;
                            } else if matches!(ext.as_str(), "jpg" | "jpeg" | "heic" | "jxl" | "png") {
                                jpeg_count += 1;
                                total_bytes += bytes;
                            } else if ext == "wav" {
                                wav_count += 1;
                                total_bytes += bytes;
                                continue;
                            } else {
                                continue;
                            }
                            if let Some(modified) = meta.and_then(|m| m.modified().ok()) {
                                let dt: chrono::DateTime<Utc> = modified.into();
                                *date_counts.entry(dt.format("%Y-%m-%d").to_string()).or_insert(0) += 1;
                            }
                        }
                    }
                }
                Ok(json!({
                    "source_dir": source_dir,
                    "raw_count": raw_count,
                    "jpeg_count": jpeg_count,
                    "wav_count": wav_count,
                    "total_photos": raw_count + jpeg_count,
                    "total_bytes": total_bytes,
                    "date_groups": date_counts
                }))
            }
            "plan_ingest" => {
                let source_dir = args
                    .get("source_dir")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'source_dir'"))?;
                let dest_raw = args
                    .get("destination_dir")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'destination_dir'"))?;
                let dest_root = authorize_output_directory_path(dest_raw)?;
                let sub_opt = match args.get("subfolder_name").and_then(Value::as_str) {
                    Some(s) if !s.trim().is_empty() => Some(
                        sanitize_mcp_subfolder_name(s)
                            .ok_or_else(|| anyhow!("Invalid subfolder_name '{s}'"))?,
                    ),
                    _ => None,
                };
                let target_dir = match sub_opt {
                    Some(ref s) => authorize_output_directory_path(&dest_root.join(s).to_string_lossy())?,
                    None => dest_root,
                };
                let separate = args
                    .get("separate_raw_jpeg")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let src = Path::new(source_dir);
                if !src.is_dir() {
                    return Err(anyhow!("Source directory does not exist: {source_dir}"));
                }
                let mut collisions = Vec::new();
                let mut planned = 0usize;
                for entry in std::fs::read_dir(src)?.flatten() {
                    let p = entry.path();
                    if !p.is_file() {
                        continue;
                    }
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let is_raw = matches!(
                        ext.as_str(),
                        "arw" | "cr2" | "cr3" | "nef" | "nrw" | "dng" | "raf" | "orf" | "rw2" | "pef"
                    );
                    if !is_raw && !matches!(ext.as_str(), "jpg" | "jpeg" | "heic" | "jxl" | "png") {
                        continue;
                    }
                    planned += 1;
                    let fname = p.file_name().unwrap_or_default();
                    let dst_dir = if separate {
                        target_dir.join(if is_raw { "RAW" } else { "JPEG" })
                    } else {
                        target_dir.clone()
                    };
                    let dst = dst_dir.join(fname);
                    if dst.exists() {
                        collisions.push(dst.to_string_lossy().to_string());
                    }
                }
                Ok(json!({
                    "source_dir": source_dir,
                    "resolved_destination": target_dir.to_string_lossy(),
                    "separate_raw_jpeg": separate,
                    "planned_files": planned,
                    "collision_count": collisions.len(),
                    "collisions": collisions
                }))
            }
            "get_export_settings" => Ok(json!({
                "presets": self.read_json_file_or_empty("export_presets.json"),
                "supported_formats": ["jpeg", "png", "tiff", "avif", "jxl"],
                "supported_hdr_modes": ["sdr", "hdr10_pq", "hdr10_hlg"],
                "supported_location_modes": ["ask", "beside", "format_subfolder", "custom_subfolder", "specific_folder"]
            })),
            "plan_export" => {
                let raw_paths = args
                    .get("photo_paths")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("Missing required 'photo_paths' array"))?;
                let fmt = args
                    .get("format")
                    .and_then(Value::as_str)
                    .unwrap_or("jpeg")
                    .to_ascii_lowercase();
                let is_hdr = args.get("hdr").and_then(Value::as_bool).unwrap_or(false);
                let loc_mode = args
                    .get("location_mode")
                    .and_then(Value::as_str)
                    .unwrap_or("format_subfolder");
                let custom_sub = match args.get("custom_subfolder_name").and_then(Value::as_str) {
                    Some(s) => sanitize_mcp_subfolder_name(s)
                        .ok_or_else(|| anyhow!("Invalid custom_subfolder_name '{s}'"))?,
                    None => "Edited".to_string(),
                };
                let format_dir = match (fmt.as_str(), is_hdr) {
                    ("jpeg" | "jpg", true) => "Edited_JPEG_HDR_Gain_Map",
                    ("jpeg" | "jpg", false) => "Edited_JPEG",
                    ("avif", true) => "Edited_AVIF_10bit",
                    ("avif", false) => "Edited_AVIF",
                    ("jxl", true) => "Edited_JXL_HDR",
                    ("jxl", false) => "Edited_JXL",
                    ("png", _) => "Edited_PNG",
                    ("tiff" | "tif", _) => "Edited_TIFF",
                    _ => "Edited",
                };
                let ext = match fmt.as_str() {
                    "jpg" | "jpeg" => "jpg",
                    "png" => "png",
                    "tif" | "tiff" => "tif",
                    "avif" => "avif",
                    "jxl" => "jxl",
                    _ => "jpg",
                };
                let fixed_dest = if let Some(d) = args.get("destination_dir").and_then(Value::as_str) {
                    Some(authorize_output_directory_path(d)?)
                } else {
                    None
                };
                let mut items = Vec::new();
                let mut collisions = 0usize;
                for v in raw_paths {
                    let Some(ps) = v.as_str() else { continue };
                    let p = Path::new(ps);
                    let parent = p.parent().unwrap_or_else(|| Path::new("/"));
                    let out_dir = if let Some(ref fd) = fixed_dest {
                        fd.clone()
                    } else {
                        let candidate = match loc_mode {
                            "beside" => parent.to_path_buf(),
                            "custom_subfolder" => parent.join(&custom_sub),
                            _ => parent.join(format_dir),
                        };
                        authorize_output_directory_path(&candidate.to_string_lossy())?
                    };
                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
                    let out_file = out_dir.join(format!("{stem}.{ext}"));
                    let exists = out_file.exists();
                    if exists {
                        collisions += 1;
                    }
                    items.push(json!({
                        "source": ps,
                        "source_exists": p.is_file(),
                        "output_dir": out_dir.to_string_lossy(),
                        "output_path": out_file.to_string_lossy(),
                        "collision": exists
                    }));
                }
                Ok(json!({
                    "format": fmt,
                    "hdr": is_hdr,
                    "count": items.len(),
                    "collision_count": collisions,
                    "items": items
                }))
            }
            "cancel_operation" => {
                let op_id = args
                    .get("operation_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Missing 'operation_id'"))?;
                let rec = cancel_operation_in(&self.auto_dir(), op_id)?;
                Ok(serde_json::to_value(rec)?)
            }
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
                let (title, status) = review_workflow_plan_in(&self.auto_dir(), plan_id, approve)?;
                Ok(json!({ "plan_id": plan_id, "title": title, "status": status }))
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
        let ops_arr = ops_resp["result"]["structuredContent"]["operations"]
            .as_array()
            .unwrap();
        assert!(ops_arr.len() >= 3);

        // New SwiftUI PR #155 & `7b76fd6d` MCP capabilities: list_folder_contents, Planning CRUD,
        // Teams face-link preservation, Ingest/Export preflight, path traversal refusal, cancel_operation
        std::fs::create_dir_all(shoot.join("Day1")).unwrap();
        std::fs::create_dir_all(shoot.join(".photo_metadata")).unwrap();
        let fc_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "list_folder_contents",
                    "arguments": { "folder": shoot.to_string_lossy(), "limit": 10 }
                }
            }))
            .unwrap();
        assert_eq!(fc_resp["result"]["structuredContent"]["total_photos"], 1);
        assert_eq!(
            fc_resp["result"]["structuredContent"]["subfolders"]
                .as_array()
                .unwrap()
                .len(),
            1,
            "private .photo_metadata must be omitted"
        );

        // Mission create + idempotent retry + optimistic concurrency update + delete
        let cm1 = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "create_mission",
                    "arguments": {
                        "title": "Press Conference",
                        "start_date": "2026-12-26",
                        "city": "Oslo",
                        "country": "Norway"
                    }
                }
            }))
            .unwrap();
        assert_eq!(cm1["result"]["structuredContent"]["idempotent"], false);
        let mid = cm1["result"]["structuredContent"]["mission"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let cm2 = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {
                    "name": "create_mission",
                    "arguments": {
                        "title": "Press Conference",
                        "start_date": "2026-12-26",
                        "city": "Oslo",
                        "country": "Norway"
                    }
                }
            }))
            .unwrap();
        assert_eq!(cm2["result"]["structuredContent"]["idempotent"], true);

        let upd_bad = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "update_mission",
                    "arguments": { "mission_id": mid, "expected_updated_at": "stale", "city": "Bergen" }
                }
            }))
            .unwrap();
        assert_eq!(upd_bad["result"]["isError"], true);

        // plan_export HDR Gain Map folder naming & traversal refusal
        let pe_hdr = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "plan_export",
                    "arguments": {
                        "photo_paths": [shoot.join("DSC0001.ARW").to_string_lossy()],
                        "format": "jpeg",
                        "hdr": true
                    }
                }
            }))
            .unwrap();
        assert!(
            pe_hdr["result"]["structuredContent"]["items"][0]["output_dir"]
                .as_str()
                .unwrap()
                .ends_with("Edited_JPEG_HDR_Gain_Map")
        );
        let pe_bad = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "plan_export",
                    "arguments": {
                        "photo_paths": [shoot.join("DSC0001.ARW").to_string_lossy()],
                        "custom_subfolder_name": "../escape"
                    }
                }
            }))
            .unwrap();
        assert_eq!(pe_bad["result"]["isError"], true);

        // Cooperative cancel_operation
        let first_op_id = ops_arr[0]["id"].as_str().unwrap();
        let cancel_resp = server
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "cancel_operation",
                    "arguments": { "operation_id": first_op_id }
                }
            }))
            .unwrap();
        assert_eq!(cancel_resp["result"]["structuredContent"]["cancellation_requested"], true);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
