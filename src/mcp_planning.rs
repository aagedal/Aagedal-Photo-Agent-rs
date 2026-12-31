//! MCP planning tools with SwiftUI parity (`Services/Automation/MCPPlanningLibrary.swift` @
//! 8fce56c6): `list_missions`, `get_mission`, `list_mission_presets`,
//! `suggest_missions_for_folder`, `get_folder_mission_context`, `create_mission`,
//! `update_mission` and `delete_mission`, over SwiftUI's shared `mission_plans.json`.
//!
//! Tool names, argument names and limits, result keys, error codes and messages follow the
//! SwiftUI helper, so an MCP client sees one contract whichever app's helper it talks to.
//!
//! **Writes** follow SwiftUI's helper exactly (see [`crate::mission_plans_file`]): take the
//! non-waiting `folder:` reservation of the file's directory, read the file, apply the change,
//! write `.mcp-missions-<UUID>.tmp` (mode 0600) and fsync it, re-check that the authorization
//! record did not change, rename it over `mission_plans.json`, fsync the directory and post
//! `com.aagedal.photo-agent.mission-plans-changed`. Unlike SwiftUI's helper, which round-trips
//! the typed model, the document is edited as JSON, so keys neither helper models (SwiftUI's
//! `linkedFolderBookmarks`, the Rust app's extension keys, keys from newer versions) survive.
//!
//! **Revisions** are `"sha256:" + hex(sha256(compact sorted-key JSON of the mission))`, the
//! bytes SwiftUI hashes, so a mission SwiftUI wrote has the same revision in both helpers.
//!
//! **Authorization:** reads need `Enable local automation`; create, update and delete also need
//! `Allow mission planning creation and updates` ([`crate::mcp_authorization`]). Folder paths
//! must be inside an authorized root.
//!
//! Depends on [`crate::mcp_authorization`], [`crate::mcp_teams`] (failure payloads and the
//! Teams library location), [`crate::team_storage`], [`crate::teams`],
//! [`crate::reservation_lock`], [`crate::swift_json`], [`crate::mission_plans_file`] and
//! [`crate::app_paths`], all of which the MCP binary includes with `#[path]`.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{Map, Value, json};

use crate::mcp_authorization::{AuthorizationError, McpAuthorizationConfig};
use crate::mcp_teams::ToolFailure;

/// The tool names this module answers.
pub const PLANNING_TOOL_NAMES: [&str; 8] = [
    "list_missions",
    "get_mission",
    "list_mission_presets",
    "suggest_missions_for_folder",
    "get_folder_mission_context",
    "create_mission",
    "update_mission",
    "delete_mission",
];

const MAX_STORE_BYTES: u64 = 16_777_216;
const MAX_CONTEXT_BYTES: u64 = 2_097_152;
const DEFAULT_DURATION_MINUTES: i64 = 120;
const DEFAULT_COLOR: &str = "#2563EB";
const PRIVACY_NOTE: &str =
    "shootNotes and contacts are private assignment metadata and are never written to IPTC/XMP.";

/// SwiftUI `QuickMissionPreset.defaults`, used when the file has no `quickPresets`.
const DEFAULT_PRESETS: &[(&str, &str, &str, &[&str], Option<&str>)] = &[
    ("11111111-1111-1111-1111-111111111101", "Sports Match", "#2563EB", &["sports"], Some("team")),
    ("11111111-1111-1111-1111-111111111102", "Press Briefing", "#0D9488", &["news", "press"], None),
    ("11111111-1111-1111-1111-111111111103", "Editorial Portrait", "#9333EA", &["portrait", "editorial"], None),
];

// -----------------------------------------------------------------------------
// Failures
// -----------------------------------------------------------------------------

/// SwiftUI `MCPPlanningLibrary.Failure`, plus the reservation errors writes can raise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    PlanningMutationsDisabled,
    InvalidArguments,
    UnknownArgument,
    MissionAlreadyExists,
    MissionNotFound,
    PresetNotFound,
    TeamNotFound,
    StaleRevision,
    StorageUnavailable,
    Busy,
    ReservationUnavailable,
}

impl Failure {
    pub fn code(self) -> &'static str {
        match self {
            Failure::PlanningMutationsDisabled => "planning_mutations_disabled",
            Failure::InvalidArguments | Failure::UnknownArgument => "invalid_arguments",
            Failure::MissionAlreadyExists => "mission_already_exists",
            Failure::MissionNotFound => "mission_not_found",
            Failure::PresetNotFound => "mission_preset_not_found",
            Failure::TeamNotFound => "mission_team_not_found",
            Failure::StaleRevision => "stale_mission_revision",
            Failure::StorageUnavailable => "mission_storage_unavailable",
            Failure::Busy => "busy",
            Failure::ReservationUnavailable => "unavailable",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Failure::PlanningMutationsDisabled => {
                "Enable local automation and Allow mission planning creation and updates in Photo Agent Settings."
            }
            Failure::InvalidArguments => {
                "Supply valid mission identifiers, ISO-8601 dates, #RRGGBB colors, editorial metadata, people, or contacts."
            }
            Failure::UnknownArgument => "Unknown tool argument",
            Failure::MissionAlreadyExists => {
                "This missionID already exists with different content. Use update_mission to modify it, or a new UUID to create another mission."
            }
            Failure::MissionNotFound => {
                "No planned mission with that missionID exists. Call list_missions to inspect available missions."
            }
            Failure::PresetNotFound => {
                "No quick mission preset with that presetID exists. Call list_mission_presets to inspect available presets."
            }
            Failure::TeamNotFound => {
                "A teamID referenced by matchConfiguration was not found in the Teams library. Call list_teams first."
            }
            Failure::StaleRevision => {
                "This mission changed since you read it. Call get_mission to fetch the latest revision before retrying."
            }
            Failure::StorageUnavailable => "The Planning mission store is unavailable or unreadable.",
            Failure::Busy => {
                "This photo or folder is busy with another task, such as a face scan or rename. Try again when it finishes."
            }
            Failure::ReservationUnavailable => {
                "Photo Agent couldn't prepare this folder for changes. Try again."
            }
        }
    }
}

impl From<Failure> for anyhow::Error {
    fn from(f: Failure) -> Self {
        anyhow::Error::new(ToolFailure { code: f.code().to_string(), message: f.message().to_string() })
    }
}

fn auth_error(e: AuthorizationError) -> anyhow::Error {
    anyhow::Error::new(ToolFailure { code: e.code().to_string(), message: e.message().to_string() })
}

fn reservation_error(e: crate::reservation_lock::ReservationError) -> anyhow::Error {
    match e {
        crate::reservation_lock::ReservationError::Busy => Failure::Busy.into(),
        crate::reservation_lock::ReservationError::Unavailable => Failure::ReservationUnavailable.into(),
    }
}

// -----------------------------------------------------------------------------
// The library
// -----------------------------------------------------------------------------

/// The planning tools bound to a store and an authorization record.
pub struct McpPlanningLibrary {
    /// `mission_plans.json`.
    pub store_path: PathBuf,
    /// The Teams library root (`<root>/teams/<UUID>.json`) for `matchConfiguration` team ids.
    pub teams_root: PathBuf,
    pub auth: McpAuthorizationConfig,
    /// Re-reads the authorization record just before a write (SwiftUI re-checks it).
    pub current_auth: Box<dyn Fn() -> McpAuthorizationConfig>,
    /// Post SwiftUI's change notification after writes.
    pub notify: bool,
}

impl McpPlanningLibrary {
    /// The live store, Teams library and SwiftUI authorization, re-read for every call.
    pub fn from_environment() -> Self {
        Self {
            store_path: crate::mission_plans_file::path(),
            teams_root: crate::mcp_teams::TeamLibraryScope::resolve().root,
            auth: McpAuthorizationConfig::load(),
            current_auth: Box::new(McpAuthorizationConfig::load),
            notify: crate::app_paths::data_dir_override().is_none(),
        }
    }

    /// Run a planning tool; `None` when `name` is not one.
    pub fn call(&self, name: &str, args: &Value) -> Option<Result<Value>> {
        let empty = Map::new();
        let args = match args {
            Value::Object(map) => map,
            Value::Null => &empty,
            _ => return Some(Err(Failure::UnknownArgument.into())),
        };
        let accepted: &[&str] = match name {
            "list_missions" => &["fromDate", "toDate", "query", "ingestedOnly", "uningestedOnly"],
            "get_mission" => &["missionID"],
            "list_mission_presets" => &[],
            "suggest_missions_for_folder" => {
                &["path", "captureDate", "captureTimes", "nearbyDayTolerance", "limit"]
            }
            "get_folder_mission_context" => &["path"],
            "create_mission" => CREATE_KEYS,
            "update_mission" => UPDATE_KEYS,
            "delete_mission" => &["missionID", "expectedRevision"],
            _ => return None,
        };
        // SwiftUI's server rejects unknown arguments before the tool runs.
        if args.keys().any(|k| !accepted.contains(&k.as_str())) {
            return Some(Err(Failure::UnknownArgument.into()));
        }
        Some(match name {
            "list_missions" => self.list_missions(args),
            "get_mission" => self.get_mission(args),
            "list_mission_presets" => self.list_presets(),
            "suggest_missions_for_folder" => self.suggest_missions(args),
            "get_folder_mission_context" => self.folder_mission_context(args),
            "create_mission" => self.create_mission(args),
            "update_mission" => self.update_mission(args),
            "delete_mission" => self.delete_mission(args),
            _ => return None,
        })
    }

    fn check_read(&self) -> Result<()> {
        self.auth.check_read().map_err(auth_error)
    }

    fn check_write(&self) -> Result<()> {
        if !(self.auth.is_enabled && self.auth.allows_planning_mutations) {
            return Err(Failure::PlanningMutationsDisabled.into());
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Reads
    // -------------------------------------------------------------------------

    pub fn list_missions(&self, args: &Map<String, Value>) -> Result<Value> {
        self.check_read()?;
        let from = args.get("fromDate").map(parse_iso_arg).transpose()?;
        let to = args.get("toDate").map(parse_iso_arg).transpose()?;
        if let (Some(from), Some(to)) = (from, to)
            && from > to
        {
            return Err(Failure::InvalidArguments.into());
        }
        let query = match args.get("query") {
            Some(v) => {
                let s = v.as_str().ok_or(Failure::InvalidArguments)?;
                if s.chars().count() > 256 {
                    return Err(Failure::InvalidArguments.into());
                }
                let trimmed = s.trim().to_lowercase();
                (!trimmed.is_empty()).then_some(trimmed)
            }
            None => None,
        };
        let ingested_only = optional_bool(args.get("ingestedOnly"))?.unwrap_or(false);
        let uningested_only = optional_bool(args.get("uningestedOnly"))?.unwrap_or(false);
        if ingested_only && uningested_only {
            return Err(Failure::InvalidArguments.into());
        }
        let doc = self.read_document()?;
        let mut filtered: Vec<Mission> = doc
            .missions()
            .into_iter()
            .filter(|m| {
                if from.is_some_and(|f| m.end < f) || to.is_some_and(|t| m.start > t) {
                    return false;
                }
                if (ingested_only && !m.is_ingested()) || (uningested_only && m.is_ingested()) {
                    return false;
                }
                if let Some(q) = &query {
                    let meta = m.metadata();
                    let haystack = [
                        m.title().to_string(),
                        m.display_title(),
                        meta_str(&meta, "title").unwrap_or_default().to_string(),
                        meta_str(&meta, "event").unwrap_or_default().to_string(),
                        meta_str(&meta, "city").unwrap_or_default().to_string(),
                        meta_str(&meta, "sublocation").unwrap_or_default().to_string(),
                        m.str("shootNotes").unwrap_or_default().to_string(),
                    ]
                    .join(" ")
                    .to_lowercase();
                    if !haystack.contains(q.as_str()) {
                        return false;
                    }
                }
                true
            })
            .collect();
        filtered.sort_by_key(|m| m.start);
        let total = doc.mission_values().len();
        Ok(json!({
            "missions": filtered.iter().map(Mission::summary_json).collect::<Vec<_>>(),
            "count": filtered.len(),
            "totalMissionCount": total,
            "planningMutationsEnabled": self.auth.is_enabled && self.auth.allows_planning_mutations,
            "storage": "local",
        }))
    }

    pub fn get_mission(&self, args: &Map<String, Value>) -> Result<Value> {
        self.check_read()?;
        if args.len() != 1 {
            return Err(Failure::InvalidArguments.into());
        }
        let id = uuid_arg(args.get("missionID"))?;
        let doc = self.read_document()?;
        let mission = doc
            .missions()
            .into_iter()
            .find(|m| m.id == id)
            .ok_or(Failure::MissionNotFound)?;
        Ok(Value::Object(mission.detail_json()))
    }

    pub fn list_presets(&self) -> Result<Value> {
        self.check_read()?;
        let doc = self.read_document()?;
        let presets = doc.presets();
        let items: Vec<Value> = presets
            .iter()
            .filter_map(Value::as_object)
            .map(|p| {
                let mut obj = Map::new();
                let id = p.get("id").and_then(Value::as_str).unwrap_or_default();
                obj.insert("presetID".into(), json!(id.to_ascii_lowercase()));
                obj.insert("title".into(), json!(p.get("title").and_then(Value::as_str).unwrap_or_default()));
                obj.insert("colorHex".into(), json!(p.get("colorHex").and_then(Value::as_str).unwrap_or(DEFAULT_COLOR)));
                obj.insert("durationMinutes".into(), json!(preset_duration(p)));
                obj.insert("keywords".into(), json!(string_list(p.get("keywords"))));
                obj.insert("shootNotes".into(), json!(p.get("shootNotes").and_then(Value::as_str).unwrap_or_default()));
                for key in ["matchMode", "defaultEvent", "defaultCity", "defaultSublocation"] {
                    if let Some(v) = p.get(key).and_then(Value::as_str) {
                        obj.insert(key.into(), json!(v));
                    }
                }
                Value::Object(obj)
            })
            .collect();
        Ok(json!({ "presets": items, "count": items.len() }))
    }

    pub fn suggest_missions(&self, args: &Map<String, Value>) -> Result<Value> {
        self.check_read()?;
        let tolerance = match args.get("nearbyDayTolerance") {
            Some(v) => v.as_i64().filter(|n| (0..=30).contains(n) && v.is_i64()).ok_or(Failure::InvalidArguments)?,
            None => 2,
        };
        let limit = match args.get("limit") {
            Some(v) => v.as_i64().filter(|n| (1..=25).contains(n) && v.is_i64()).ok_or(Failure::InvalidArguments)? as usize,
            None => 5,
        };
        let capture_date = match args.get("captureDate") {
            Some(v) => {
                let s = v.as_str().filter(|s| s.chars().count() == 10).ok_or(Failure::InvalidArguments)?;
                Some(s.to_string())
            }
            None => None,
        };
        let mut capture_times: Vec<DateTime<Utc>> = Vec::new();
        if let Some(raw) = args.get("captureTimes") {
            let items = raw.as_array().filter(|a| a.len() <= 64).ok_or(Failure::InvalidArguments)?;
            for item in items {
                capture_times.push(parse_iso_arg(item)?);
            }
        }
        let mut canonical_path = None;
        let mut scanned = None;
        if let Some(raw) = args.get("path") {
            let path = raw.as_str().ok_or(Failure::InvalidArguments)?;
            let target = self.auth.authorize_existing_path(path).map_err(auth_error)?;
            if !target.is_directory {
                return Err(Failure::InvalidArguments.into());
            }
            let (dates, count) = sample_capture_dates(&target.path);
            scanned = Some(count);
            capture_times.extend(dates);
            canonical_path = Some(target.path);
        }
        if canonical_path.is_none() && capture_date.is_none() && capture_times.is_empty() {
            return Err(Failure::InvalidArguments.into());
        }
        let doc = self.read_document()?;
        let missions = doc.missions();
        let suggestions =
            match_suggestions(capture_date.as_deref(), &capture_times, &missions, Utc::now(), tolerance, limit);
        let mut result = Map::new();
        result.insert(
            "suggestions".into(),
            Value::Array(
                suggestions
                    .iter()
                    .map(|s| json!({ "mission": s.mission.summary_json(), "reason": s.reason, "score": s.score }))
                    .collect(),
            ),
        );
        result.insert("count".into(), json!(suggestions.len()));
        result.insert("evaluatedMissionCount".into(), json!(missions.len()));
        if let Some(path) = canonical_path {
            result.insert("canonicalPath".into(), json!(path.to_string_lossy()));
        }
        if let Some(count) = scanned {
            result.insert("scannedPhotoCount".into(), json!(count));
        }
        if let Some(min) = capture_times.iter().min() {
            result.insert("earliestCaptureTime".into(), json!(iso8601(*min)));
        }
        if let Some(max) = capture_times.iter().max() {
            result.insert("latestCaptureTime".into(), json!(iso8601(*max)));
        }
        Ok(Value::Object(result))
    }

    pub fn folder_mission_context(&self, args: &Map<String, Value>) -> Result<Value> {
        self.check_read()?;
        let path = match (args.len(), args.get("path").and_then(Value::as_str)) {
            (1, Some(p)) => p,
            _ => return Err(Failure::InvalidArguments.into()),
        };
        let target = self.auth.authorize_existing_path(path).map_err(auth_error)?;
        if !target.is_directory {
            return Err(Failure::InvalidArguments.into());
        }
        let _lease = crate::reservation_lock::acquire_folder(&target.path).map_err(reservation_error)?;
        let canonical = json!(target.path.to_string_lossy());
        let root_id = target.root_id.clone().map(Value::String).unwrap_or(Value::Null);
        let unlinked = || json!({ "canonicalPath": canonical, "rootID": root_id, "linked": false, "context": null });
        let file = target.path.join(".photo_metadata").join("mission_context.json");
        let meta = match std::fs::symlink_metadata(&file) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(unlinked()),
            Err(_) => return Err(Failure::StorageUnavailable.into()),
        };
        let bytes = read_regular_file(&file, &meta, MAX_CONTEXT_BYTES).ok_or(Failure::StorageUnavailable)?;
        let context: Map<String, Value> = serde_json::from_slice(&bytes)
            .ok()
            .and_then(|v: Value| v.as_object().cloned())
            .ok_or(Failure::StorageUnavailable)?;
        let mission_id = context
            .get("missionID")
            .and_then(Value::as_str)
            .and_then(normalize_uuid)
            .ok_or(Failure::StorageUnavailable)?;
        let linked_at = context.get("linkedAt").and_then(date_value).ok_or(Failure::StorageUnavailable)?;
        let updated_at = context.get("updatedAt").and_then(date_value).unwrap_or(linked_at);
        let people: Vec<Value> = context
            .get("prioritizedPeople")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_object).map(person_json).collect())
            .unwrap_or_default();
        let contacts: Vec<Value> = effective_contacts(&context)
            .iter()
            .filter(|c| !contact_is_empty(c))
            .map(|c| contact_json(c))
            .collect();
        let mut ctx = Map::new();
        ctx.insert("missionID".into(), json!(mission_id.to_ascii_lowercase()));
        ctx.insert("missionTitle".into(), json!(context.get("missionTitle").and_then(Value::as_str).unwrap_or_default()));
        ctx.insert("prioritizedPeople".into(), Value::Array(people));
        ctx.insert("shootNotes".into(), json!(context.get("shootNotes").and_then(Value::as_str).unwrap_or_default()));
        ctx.insert("contacts".into(), Value::Array(contacts));
        ctx.insert("linkedAt".into(), json!(iso8601(linked_at)));
        ctx.insert("updatedAt".into(), json!(iso8601(updated_at)));
        if let Some(start) = context.get("scheduledStart").and_then(date_value) {
            ctx.insert("scheduledStart".into(), json!(iso8601(start)));
        }
        if let Some(end) = context.get("scheduledEnd").and_then(date_value) {
            ctx.insert("scheduledEnd".into(), json!(iso8601(end)));
        }
        Ok(json!({
            "canonicalPath": canonical,
            "rootID": root_id,
            "linked": true,
            "context": Value::Object(ctx),
            "privacyNote": PRIVACY_NOTE,
        }))
    }

    // -------------------------------------------------------------------------
    // Writes
    // -------------------------------------------------------------------------

    pub fn create_mission(&self, args: &Map<String, Value>) -> Result<Value> {
        self.check_write()?;
        let mission_id = uuid_arg(args.get("missionID"))?;
        let start = parse_iso_arg(args.get("startDate").ok_or(Failure::InvalidArguments)?)?;
        let explicit_end = args.get("endDate").map(parse_iso_arg).transpose()?;
        let preset_id = args.get("presetID").map(|v| uuid_arg(Some(v))).transpose()?;
        let explicit_title = args.get("title").map(parse_short_text).transpose()?;
        let explicit_color = args.get("colorHex").map(parse_hex_color).transpose()?;
        let explicit_gps = optional_bool(args.get("includeGPS"))?;
        let explicit_people = args.get("prioritizedPeople").map(parse_people).transpose()?;
        let explicit_contacts = args.get("contacts").map(parse_contacts).transpose()?;
        let explicit_notes = args.get("shootNotes").map(parse_notes).transpose()?;
        let explicit_match = args.get("matchConfiguration").map(|v| self.parse_match_configuration(v)).transpose()?;
        if explicit_title.is_none() && preset_id.is_none() {
            return Err(Failure::InvalidArguments.into());
        }
        self.mutate_document(|doc| {
            let presets = doc.presets();
            let preset = match &preset_id {
                Some(id) => Some(
                    presets
                        .iter()
                        .filter_map(Value::as_object)
                        .find(|p| p.get("id").and_then(Value::as_str).and_then(normalize_uuid).as_deref() == Some(id))
                        .cloned()
                        .ok_or(Failure::PresetNotFound)?,
                ),
                None => None,
            };
            let end = match (explicit_end, &preset) {
                (Some(end), _) => {
                    if end <= start {
                        return Err(Failure::InvalidArguments.into());
                    }
                    end
                }
                (None, Some(p)) => start + Duration::minutes(preset_duration(p)),
                (None, None) => start + Duration::minutes(DEFAULT_DURATION_MINUTES),
            };
            // `PlannedMission.init` keeps missions at least 15 minutes long.
            let end = end.max(start + Duration::minutes(15));
            let mut metadata = default_metadata();
            if let Some(p) = &preset {
                metadata.insert("keywords".into(), json!(string_list(p.get("keywords"))));
                for (from, to) in [("defaultEvent", "event"), ("defaultCity", "city"), ("defaultSublocation", "sublocation")] {
                    if let Some(v) = p.get(from).and_then(Value::as_str) {
                        metadata.insert(to.into(), json!(v));
                    }
                }
            }
            if let Some(raw) = args.get("metadata") {
                apply_metadata_patch(raw, &mut metadata)?;
            }
            let title = explicit_title
                .clone()
                .or_else(|| preset.as_ref().and_then(|p| p.get("title").and_then(Value::as_str)).map(str::to_string))
                .unwrap_or_else(|| "New Mission".to_string());
            if meta_str(&metadata, "title").is_none_or(|t| t.trim().is_empty()) {
                metadata.insert("title".into(), json!(title));
            }
            let match_config = explicit_match.clone().or_else(|| {
                preset
                    .as_ref()
                    .and_then(|p| p.get("matchMode").and_then(Value::as_str))
                    .map(|mode| json!({ "mode": mode }))
            });
            let now = iso8601(Utc::now());
            let contacts = explicit_contacts.clone().unwrap_or_default();
            let mut mission = Map::new();
            mission.insert("schemaVersion".into(), json!(1));
            mission.insert("id".into(), json!(mission_id));
            mission.insert("title".into(), json!(title));
            mission.insert("startDate".into(), json!(iso8601(start)));
            mission.insert("endDate".into(), json!(iso8601(end)));
            mission.insert(
                "colorHex".into(),
                json!(explicit_color.clone().unwrap_or_else(|| {
                    preset
                        .as_ref()
                        .and_then(|p| p.get("colorHex").and_then(Value::as_str))
                        .unwrap_or(DEFAULT_COLOR)
                        .to_string()
                })),
            );
            mission.insert("metadata".into(), Value::Object(metadata));
            mission.insert("includeGPS".into(), json!(explicit_gps.unwrap_or(false)));
            mission.insert("prioritizedPeople".into(), Value::Array(explicit_people.clone().unwrap_or_default()));
            if let Some(config) = match_config {
                mission.insert("matchConfiguration".into(), config);
            }
            mission.insert(
                "shootNotes".into(),
                json!(explicit_notes.clone().unwrap_or_else(|| {
                    preset
                        .as_ref()
                        .and_then(|p| p.get("shootNotes").and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_string()
                })),
            );
            set_contacts(&mut mission, contacts);
            mission.insert("linkedFolderPaths".into(), json!([]));
            mission.insert("createdAt".into(), json!(now));
            mission.insert("updatedAt".into(), json!(now));
            let candidate = Mission::from_map(&mission).ok_or(Failure::InvalidArguments)?;

            if let Some(existing) = doc.missions().into_iter().find(|m| m.id == mission_id) {
                if !same_mission_content(&existing, &candidate) {
                    return Err(Failure::MissionAlreadyExists.into());
                }
                let mut detail = existing.detail_json();
                detail.insert("created".into(), json!(false));
                return Ok((Value::Object(detail), false));
            }
            doc.mission_values_mut().push(Value::Object(mission));
            doc.sort_missions();
            let mut detail = candidate.detail_json();
            detail.insert("created".into(), json!(true));
            Ok((Value::Object(detail), true))
        })
    }

    pub fn update_mission(&self, args: &Map<String, Value>) -> Result<Value> {
        self.check_write()?;
        let mission_id = uuid_arg(args.get("missionID"))?;
        let expected = match args.get("expectedRevision") {
            Some(v) => Some(v.as_str().filter(|s| !s.is_empty()).ok_or(Failure::InvalidArguments)?.to_string()),
            None => None,
        };
        if !args.keys().any(|k| k != "missionID" && k != "expectedRevision") {
            return Err(Failure::InvalidArguments.into());
        }
        let new_title = args.get("title").map(parse_short_text).transpose()?;
        let new_start = args.get("startDate").map(parse_iso_arg).transpose()?;
        let new_end = args.get("endDate").map(parse_iso_arg).transpose()?;
        let new_color = args.get("colorHex").map(parse_hex_color).transpose()?;
        let new_gps = optional_bool(args.get("includeGPS"))?;
        let new_people = args.get("prioritizedPeople").map(parse_people).transpose()?;
        let new_notes = args.get("shootNotes").map(parse_notes).transpose()?;
        let new_contacts = args.get("contacts").map(parse_contacts).transpose()?;
        let match_patch = match args.get("matchConfiguration") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(Some(self.parse_match_configuration(v)?)),
        };
        self.mutate_document(|doc| {
            let index = doc
                .missions()
                .iter()
                .position(|m| m.id == mission_id)
                .ok_or(Failure::MissionNotFound)?;
            let missions = doc.mission_values_mut();
            let raw = missions[index].as_object_mut().ok_or(Failure::StorageUnavailable)?;
            let current = Mission::from_map(raw).ok_or(Failure::StorageUnavailable)?;
            if expected.as_ref().is_some_and(|e| *e != current.revision()) {
                return Err(Failure::StaleRevision.into());
            }
            let mut mission = raw.clone();
            if let Some(title) = &new_title {
                update_title(&mut mission, title);
            }
            let start = new_start.unwrap_or(current.start);
            let end = new_end.unwrap_or(current.end);
            if end <= start {
                return Err(Failure::InvalidArguments.into());
            }
            mission.insert("startDate".into(), json!(iso8601(start)));
            mission.insert("endDate".into(), json!(iso8601(end)));
            if let Some(color) = &new_color {
                mission.insert("colorHex".into(), json!(color));
            }
            if let Some(raw_meta) = args.get("metadata") {
                let mut metadata = mission
                    .get("metadata")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_else(default_metadata);
                apply_metadata_patch(raw_meta, &mut metadata)?;
                mission.insert("metadata".into(), Value::Object(metadata));
            }
            if let Some(gps) = new_gps {
                mission.insert("includeGPS".into(), json!(gps));
            }
            if let Some(people) = &new_people {
                mission.insert("prioritizedPeople".into(), Value::Array(people.clone()));
            }
            if let Some(notes) = &new_notes {
                mission.insert("shootNotes".into(), json!(notes));
            }
            if let Some(contacts) = &new_contacts {
                set_contacts(&mut mission, contacts.clone());
            }
            if let Some(patch) = &match_patch {
                match patch {
                    Some(config) => mission.insert("matchConfiguration".into(), config.clone()),
                    None => mission.remove("matchConfiguration"),
                };
                // The Rust app's legacy team-id extension would otherwise outlive the change.
                mission.remove("rustMatchTeamIDs");
            }
            mission.insert("updatedAt".into(), json!(iso8601(Utc::now())));
            let updated = Mission::from_map(&mission).ok_or(Failure::StorageUnavailable)?;
            *raw = mission;
            doc.sort_missions();
            let mut detail = updated.detail_json();
            detail.insert("updated".into(), json!(true));
            Ok((Value::Object(detail), true))
        })
    }

    pub fn delete_mission(&self, args: &Map<String, Value>) -> Result<Value> {
        self.check_write()?;
        if args.len() != 2 {
            return Err(Failure::InvalidArguments.into());
        }
        let mission_id = uuid_arg(args.get("missionID"))?;
        let expected = args
            .get("expectedRevision")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(Failure::InvalidArguments)?
            .to_string();
        self.mutate_document(|doc| {
            let missions = doc.missions();
            let index = missions.iter().position(|m| m.id == mission_id).ok_or(Failure::MissionNotFound)?;
            if missions[index].revision() != expected {
                return Err(Failure::StaleRevision.into());
            }
            let removed = missions[index].clone();
            doc.mission_values_mut().remove(index);
            Ok((
                json!({
                    "missionID": removed.id.to_ascii_lowercase(),
                    "title": removed.display_title(),
                    "deleted": true,
                }),
                true,
            ))
        })
    }

    /// SwiftUI `parseMatchConfiguration`: resolves team ids against the Teams library and
    /// stores fresh snapshots.
    fn parse_match_configuration(&self, value: &Value) -> Result<Value> {
        let obj = value.as_object().ok_or(Failure::InvalidArguments)?;
        if obj.keys().any(|k| !["mode", "homeTeamID", "awayTeamID"].contains(&k.as_str())) {
            return Err(Failure::InvalidArguments.into());
        }
        let mode = obj
            .get("mode")
            .and_then(Value::as_str)
            .filter(|m| *m == "team" || *m == "event")
            .ok_or(Failure::InvalidArguments)?;
        let resolve = |key: &str| -> Result<Option<(String, Value)>> {
            let Some(raw) = obj.get(key) else { return Ok(None) };
            let id = raw.as_str().and_then(normalize_uuid).ok_or(Failure::InvalidArguments)?;
            let snapshot = load_team_snapshot(&self.teams_root, &id).ok_or(Failure::TeamNotFound)?;
            Ok(Some((id, snapshot)))
        };
        let home = resolve("homeTeamID")?;
        let away = if mode == "team" { resolve("awayTeamID")? } else { None };
        if mode == "event" && obj.contains_key("awayTeamID") {
            return Err(Failure::InvalidArguments.into());
        }
        let mut config = Map::new();
        config.insert("mode".into(), json!(mode));
        if let Some((id, snapshot)) = home {
            config.insert("homeTeamID".into(), json!(id));
            config.insert("homeTeamSnapshot".into(), snapshot);
        }
        if let Some((id, snapshot)) = away {
            config.insert("awayTeamID".into(), json!(id));
            config.insert("awayTeamSnapshot".into(), snapshot);
        }
        Ok(Value::Object(config))
    }

    // -------------------------------------------------------------------------
    // Persistence
    // -------------------------------------------------------------------------

    fn read_document(&self) -> Result<Document> {
        Document::read(&self.store_path).map_err(Into::into)
    }

    fn mutate_document<T>(&self, body: impl FnOnce(&mut Document) -> Result<(T, bool)>) -> Result<T> {
        let dir = self.store_path.parent().map(Path::to_path_buf).unwrap_or_default();
        std::fs::create_dir_all(&dir).map_err(|_| Failure::StorageUnavailable)?;
        if std::fs::symlink_metadata(&dir).map(|m| !m.is_dir()).unwrap_or(true) {
            return Err(Failure::StorageUnavailable.into());
        }
        let _lease = crate::reservation_lock::acquire_folder(&dir).map_err(reservation_error)?;
        let mut doc = Document::read(&self.store_path)?;
        let (result, should_write) = body(&mut doc)?;
        if !should_write {
            if !(self.current_auth)().same_record(&self.auth) {
                return Err(Failure::PlanningMutationsDisabled.into());
            }
            return Ok(result);
        }
        let bytes = crate::swift_json::to_vec_pretty_sorted(&Value::Object(doc.root));
        let temp = dir.join(format!(".mcp-missions-{}.tmp", uuid::Uuid::new_v4().to_string().to_ascii_uppercase()));
        let written = (|| -> std::io::Result<()> {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()
        })();
        let outcome = (|| -> Result<()> {
            written.map_err(|_| Failure::StorageUnavailable)?;
            if !(self.current_auth)().same_record(&self.auth) {
                return Err(Failure::PlanningMutationsDisabled.into());
            }
            if std::fs::symlink_metadata(&dir).map(|m| !m.is_dir()).unwrap_or(true) {
                return Err(Failure::StorageUnavailable.into());
            }
            std::fs::rename(&temp, &self.store_path).map_err(|_| Failure::StorageUnavailable)?;
            #[cfg(unix)]
            if let Ok(d) = std::fs::File::open(&dir) {
                let _ = d.sync_all();
            }
            Ok(())
        })();
        if outcome.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        outcome?;
        if self.notify {
            crate::mission_plans_file::post_changed();
        }
        Ok(result)
    }
}

// -----------------------------------------------------------------------------
// Tool definitions (SwiftUI schemas)
// -----------------------------------------------------------------------------

const CREATE_KEYS: &[&str] = &[
    "missionID", "title", "presetID", "startDate", "endDate", "colorHex", "metadata", "includeGPS",
    "prioritizedPeople", "matchConfiguration", "shootNotes", "contacts",
];
const UPDATE_KEYS: &[&str] = &[
    "missionID", "expectedRevision", "title", "startDate", "endDate", "colorHex", "metadata",
    "includeGPS", "prioritizedPeople", "matchConfiguration", "shootNotes", "contacts",
];

fn definition(name: &str, description: &str, properties: Value, required: &[&str], read_only: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        },
    })
}

fn hex_color_schema() -> Value {
    json!({ "type": "string", "pattern": "^#[0-9A-Fa-f]{6}$", "description": "Hex color such as #2563EB (defaults to #2563EB)." })
}

fn metadata_schema() -> Value {
    let text = |max: u64| json!({ "type": "string", "maxLength": max });
    json!({
        "type": "object",
        "additionalProperties": false,
        "description": "Pre-programmed IPTC metadata suggested at ingest. Never includes per-image personShown or private shoot notes.",
        "properties": {
            "title": text(1024), "description": text(8192),
            "keywords": { "type": "array", "maxItems": 128, "items": text(256) },
            "city": text(256), "sublocation": text(256), "provinceState": text(256), "country": text(256),
            "countryCode": text(16), "event": text(512), "jobId": text(256), "credit": text(512),
            "copyright": text(512), "creator": text(512), "instructions": text(4096), "source": text(512),
            "latitude": { "type": "number", "minimum": -90, "maximum": 90 },
            "longitude": { "type": "number", "minimum": -180, "maximum": 180 },
        },
    })
}

fn people_schema() -> Value {
    json!({
        "type": "array",
        "maxItems": 500,
        "description": "People expected on this shoot for Person Shown autocomplete and face naming.",
        "items": {
            "type": "object",
            "additionalProperties": false,
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "minLength": 1, "maxLength": 256 },
                "role": { "type": "string", "maxLength": 256 },
                "category": { "type": "string", "maxLength": 256 },
            },
        },
    })
}

fn contacts_schema() -> Value {
    json!({
        "type": "array",
        "maxItems": 32,
        "description": "Private assignment contact details. Stored only in Planning and folder mission context, never written to IPTC/XMP.",
        "items": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "name": { "type": "string", "maxLength": 256 },
                "role": { "type": "string", "maxLength": 256 },
                "phone": { "type": "string", "maxLength": 128 },
                "email": { "type": "string", "maxLength": 256 },
            },
        },
    })
}

fn match_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["mode"],
        "properties": {
            "mode": { "type": "string", "enum": ["team", "event"] },
            "homeTeamID": { "type": "string", "format": "uuid" },
            "awayTeamID": { "type": "string", "format": "uuid" },
        },
    })
}

/// The eight planning tools with SwiftUI's names, descriptions and schemas.
pub fn tool_definitions() -> Vec<Value> {
    let uuid = || json!({ "type": "string", "format": "uuid" });
    vec![
        definition(
            "list_missions",
            "List planned shoots/missions in Photo Agent's Planning workspace (IDs, titles, start/end dates, colors, ingestion links, metadata/people counts, match summaries, and revisions). Requires Enable local automation. Supports date-range, search query, and ingestion status filters.",
            json!({
                "fromDate": { "type": "string", "description": "Optional ISO-8601 lower bound; includes missions ending on or after this instant." },
                "toDate": { "type": "string", "description": "Optional ISO-8601 upper bound; includes missions starting on or before this instant." },
                "query": { "type": "string", "maxLength": 256, "description": "Optional case-insensitive substring match against title, event, city, or shoot notes." },
                "ingestedOnly": { "type": "boolean" },
                "uningestedOnly": { "type": "boolean" },
            }),
            &[],
            true,
        ),
        definition(
            "get_mission",
            "Read one planned mission's complete schedule, pre-programmed IPTC metadata, prioritized people, sports/event match configuration, linked folders, revision, and private shoot notes/contacts. Requires Enable local automation.",
            json!({ "missionID": uuid() }),
            &["missionID"],
            true,
        ),
        definition(
            "list_mission_presets",
            "List reusable Quick Mission Presets configured in Photo Agent's Planning sidebar (IDs, titles, default durations, colors, keywords, match modes, and default locations/notes). Requires Enable local automation.",
            json!({}),
            &[],
            true,
        ),
        definition(
            "suggest_missions_for_folder",
            "Match planned missions against an explicitly authorized photo folder (by sampling EXIF capture timestamps) or explicit captureDate/captureTimes using Photo Agent's MissionSuggestionMatcher. Read-only.",
            json!({
                "path": { "type": "string", "description": "Optional authorized folder path whose immediate photos supply capture dates/timestamps." },
                "captureDate": { "type": "string", "description": "Optional YYYY-MM-DD capture date string when matching without scanning a folder." },
                "captureTimes": { "type": "array", "maxItems": 64, "items": { "type": "string" }, "description": "Optional ISO-8601 capture timestamps." },
                "nearbyDayTolerance": { "type": "integer", "minimum": 0, "maximum": 30 },
                "limit": { "type": "integer", "minimum": 1, "maximum": 25 },
            }),
            &[],
            true,
        ),
        definition(
            "get_folder_mission_context",
            "Read the private mission context (<folder>/.photo_metadata/mission_context.json) linked to an explicitly authorized photo folder, including prioritized people, shoot notes, and contacts. Read-only.",
            json!({ "path": { "type": "string", "description": "Absolute canonical path to an explicitly authorized photo folder." } }),
            &["path"],
            true,
        ),
        definition(
            "create_mission",
            "Create a new planned mission in Photo Agent's Planning workspace. Requires Enable local automation and Allow mission planning creation and updates in Settings. Supply a new UUID as missionID and reuse it with identical content for idempotent retries. Optional presetID seeds defaults from a Quick Mission Preset; optional matchConfiguration references teamIDs from list_teams.",
            json!({
                "missionID": { "type": "string", "format": "uuid", "description": "Client-generated UUID; reuse the same ID and content for idempotent retries." },
                "title": { "type": "string", "minLength": 1, "maxLength": 256 },
                "presetID": { "type": "string", "format": "uuid", "description": "Optional Quick Mission Preset UUID from list_mission_presets to seed defaults." },
                "startDate": { "type": "string", "description": "ISO-8601 start timestamp (e.g. 2026-06-15T14:00:00Z)." },
                "endDate": { "type": "string", "description": "Optional ISO-8601 end timestamp (defaults to startDate + preset duration or 2 hours)." },
                "colorHex": hex_color_schema(),
                "metadata": metadata_schema(),
                "includeGPS": { "type": "boolean" },
                "prioritizedPeople": people_schema(),
                "matchConfiguration": match_schema(),
                "shootNotes": { "type": "string", "maxLength": 16384 },
                "contacts": contacts_schema(),
            }),
            &["missionID", "startDate"],
            false,
        ),
        definition(
            "update_mission",
            "Update an existing planned mission's schedule, title, color, pre-programmed IPTC metadata, prioritized people, match configuration, shoot notes, or contacts. Requires Enable local automation and Allow mission planning creation and updates in Settings. Pass expectedRevision from get_mission to guard against concurrent edits.",
            json!({
                "missionID": uuid(),
                "expectedRevision": { "type": "string", "description": "Optional sha256 revision from list_missions or get_mission to prevent clobbering concurrent edits." },
                "title": { "type": "string", "minLength": 1, "maxLength": 256 },
                "startDate": { "type": "string" },
                "endDate": { "type": "string" },
                "colorHex": hex_color_schema(),
                "metadata": metadata_schema(),
                "includeGPS": { "type": "boolean" },
                "prioritizedPeople": people_schema(),
                "matchConfiguration": {
                    "oneOf": [match_schema(), { "type": "null" }],
                    "description": "Updated sports/event match setup, or null to clear.",
                },
                "shootNotes": { "type": "string", "maxLength": 16384 },
                "contacts": contacts_schema(),
            }),
            &["missionID"],
            false,
        ),
        definition(
            "delete_mission",
            "Delete a planned mission from Photo Agent's Planning workspace. Requires Enable local automation, Allow mission planning creation and updates in Settings, and the exact expectedRevision from get_mission.",
            json!({
                "missionID": uuid(),
                "expectedRevision": { "type": "string", "description": "Required sha256 revision from get_mission or list_missions." },
            }),
            &["missionID", "expectedRevision"],
            false,
        ),
    ]
}

// -----------------------------------------------------------------------------
// The document
// -----------------------------------------------------------------------------

/// `mission_plans.json` as JSON: `{schemaVersion, missions, quickPresets?}` plus anything else.
struct Document {
    root: Map<String, Value>,
}

impl Document {
    /// SwiftUI `readDocument`: a missing file is an empty library; a symlink, hard link,
    /// oversized or undecodable file is `mission_storage_unavailable`.
    fn read(path: &Path) -> std::result::Result<Self, Failure> {
        let empty = || {
            let mut root = Map::new();
            root.insert("schemaVersion".into(), json!(1));
            root.insert("missions".into(), json!([]));
            Self { root }
        };
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty()),
            Err(_) => return Err(Failure::StorageUnavailable),
        };
        let bytes = read_regular_file(path, &meta, MAX_STORE_BYTES).ok_or(Failure::StorageUnavailable)?;
        let root = match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(root)) => root,
            _ => return Err(Failure::StorageUnavailable),
        };
        // SwiftUI decodes the whole library; any undecodable mission fails the read.
        if root.get("schemaVersion").and_then(Value::as_i64).is_none() {
            return Err(Failure::StorageUnavailable);
        }
        let missions = root.get("missions").and_then(Value::as_array).ok_or(Failure::StorageUnavailable)?;
        if missions.iter().any(|m| m.as_object().and_then(Mission::from_map).is_none()) {
            return Err(Failure::StorageUnavailable);
        }
        if let Some(presets) = root.get("quickPresets")
            && !presets.is_null()
            && !presets.as_array().is_some_and(|a| a.iter().all(|p| p.get("id").and_then(Value::as_str).and_then(normalize_uuid).is_some()))
        {
            return Err(Failure::StorageUnavailable);
        }
        Ok(Self { root })
    }

    fn mission_values(&self) -> &[Value] {
        self.root.get("missions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
    }

    fn mission_values_mut(&mut self) -> &mut Vec<Value> {
        if !self.root.get("missions").is_some_and(Value::is_array) {
            self.root.insert("missions".into(), json!([]));
        }
        self.root.get_mut("missions").and_then(Value::as_array_mut).expect("missions array")
    }

    fn missions(&self) -> Vec<Mission> {
        self.mission_values().iter().filter_map(Value::as_object).filter_map(Mission::from_map).collect()
    }

    /// `doc.quickPresets ?? QuickMissionPreset.defaults`.
    fn presets(&self) -> Vec<Value> {
        match self.root.get("quickPresets").and_then(Value::as_array) {
            Some(items) => items.clone(),
            None => DEFAULT_PRESETS
                .iter()
                .map(|(id, title, color, keywords, mode)| {
                    let mut p = json!({
                        "id": id, "title": title, "colorHex": color, "durationMinutes": DEFAULT_DURATION_MINUTES,
                        "keywords": keywords, "shootNotes": "",
                    });
                    if let Some(mode) = mode {
                        p["matchMode"] = json!(mode);
                    }
                    p
                })
                .collect(),
        }
    }

    /// `missions.sort { $0.startDate < $1.startDate }` (stable).
    fn sort_missions(&mut self) {
        self.mission_values_mut().sort_by_key(|m| {
            m.as_object().and_then(|m| m.get("startDate")).and_then(date_value).unwrap_or(DateTime::<Utc>::MIN_UTC)
        });
    }
}

/// A stored `PlannedMission` with the fields the tools compute from.
#[derive(Clone)]
struct Mission {
    raw: Map<String, Value>,
    /// Uppercase UUID.
    id: String,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

impl Mission {
    /// The keys SwiftUI's decoder requires: `id` (UUID), `title`, `startDate`, `endDate`.
    fn from_map(raw: &Map<String, Value>) -> Option<Self> {
        let id = raw.get("id").and_then(Value::as_str).and_then(normalize_uuid)?;
        raw.get("title").and_then(Value::as_str)?;
        let start = raw.get("startDate").and_then(date_value)?;
        let end = raw.get("endDate").and_then(date_value)?;
        Some(Self { raw: raw.clone(), id, start, end })
    }

    fn str(&self, key: &str) -> Option<&str> {
        self.raw.get(key).and_then(Value::as_str)
    }

    fn title(&self) -> &str {
        self.str("title").unwrap_or_default()
    }

    fn metadata(&self) -> Map<String, Value> {
        self.raw.get("metadata").and_then(Value::as_object).cloned().unwrap_or_default()
    }

    fn include_gps(&self) -> bool {
        self.raw.get("includeGPS").and_then(Value::as_bool).unwrap_or(false)
    }

    fn linked_folder_paths(&self) -> Vec<String> {
        string_list(self.raw.get("linkedFolderPaths"))
    }

    fn is_ingested(&self) -> bool {
        !self.linked_folder_paths().is_empty()
    }

    fn people(&self) -> Vec<Map<String, Value>> {
        self.raw
            .get("prioritizedPeople")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_object).cloned().collect())
            .unwrap_or_default()
    }

    fn non_empty_contacts(&self) -> Vec<Map<String, Value>> {
        effective_contacts(&self.raw).into_iter().filter(|c| !contact_is_empty(c)).collect()
    }

    fn match_configuration(&self) -> Option<&Map<String, Value>> {
        self.raw.get("matchConfiguration").and_then(Value::as_object)
    }

    fn date_or_now(&self, key: &str) -> DateTime<Utc> {
        self.raw.get(key).and_then(date_value).unwrap_or_else(Utc::now)
    }

    fn created_at(&self) -> DateTime<Utc> {
        self.date_or_now("createdAt")
    }

    fn updated_at(&self) -> DateTime<Utc> {
        self.raw.get("updatedAt").and_then(date_value).unwrap_or_else(|| self.created_at())
    }

    /// SwiftUI `displayTitle`.
    fn display_title(&self) -> String {
        let title = self.title().trim();
        let meta = self.metadata();
        let headline = meta_str(&meta, "title").unwrap_or_default().trim();
        if !title.is_empty() && title != "New Mission" {
            return title.to_string();
        }
        if !headline.is_empty() {
            return headline.to_string();
        }
        if title.is_empty() { "Untitled Mission".to_string() } else { title.to_string() }
    }

    /// SwiftUI `effectiveMetadataForIngest()`.
    fn effective_metadata(&self) -> Map<String, Value> {
        let mut meta = self.metadata();
        meta.insert("personShown".into(), json!([]));
        if !self.include_gps() {
            meta.remove("latitude");
            meta.remove("longitude");
        }
        let title = self.title().trim();
        if meta_str(&meta, "title").is_none_or(|t| t.trim().is_empty()) && !title.is_empty() && title != "New Mission" {
            meta.insert("title".into(), json!(title));
        }
        meta
    }

    /// SwiftUI `hasPreprogrammedMetadata`.
    fn has_preprogrammed_metadata(&self) -> bool {
        let m = self.effective_metadata();
        let set = |key: &str| meta_str(&m, key).is_some_and(|v| !v.trim().is_empty());
        ["title", "description", "city", "sublocation", "country", "event", "jobId", "credit", "copyright"]
            .iter()
            .any(|k| set(k))
            || !string_list(m.get("keywords")).is_empty()
            || creator(&m).is_some_and(|c| !c.trim().is_empty())
            || (m.get("latitude").is_some_and(Value::is_number) && m.get("longitude").is_some_and(Value::is_number))
    }

    /// SwiftUI `MissionMatchConfiguration.summaryLabel`.
    fn match_summary(&self) -> Option<String> {
        let config = self.match_configuration()?;
        let name = |key: &str| {
            config.get(key).and_then(Value::as_object).and_then(|t| t.get("name")).and_then(Value::as_str).map(str::to_string)
        };
        let (home, away) = (name("homeTeamSnapshot"), name("awayTeamSnapshot"));
        if config.get("mode").and_then(Value::as_str) == Some("event") {
            return home;
        }
        match (home, away) {
            (Some(h), Some(a)) => Some(format!("{h} vs {a}")),
            (h, a) => h.or(a),
        }
    }

    /// SwiftUI `ingestCapabilitySummary`.
    fn ingest_capability_summary(&self) -> String {
        let mut parts = Vec::new();
        let meta = self.metadata();
        if self.has_preprogrammed_metadata() {
            parts.push("Metadata".to_string());
        }
        let keywords = string_list(meta.get("keywords"));
        if !keywords.is_empty() {
            parts.push(format!("{} kw", keywords.len()));
        }
        if self.include_gps() && meta.get("latitude").is_some_and(Value::is_number) && meta.get("longitude").is_some_and(Value::is_number) {
            parts.push("GPS".to_string());
        }
        if let Some(summary) = self.match_summary() {
            parts.push(format!("Match: {summary}"));
        }
        let people = self.people().len();
        if people > 0 {
            parts.push(format!("{people} priority {}", if people == 1 { "person" } else { "people" }));
        }
        if parts.is_empty() { "Folder title & shoot link".to_string() } else { parts.join(" · ") }
    }

    fn revision(&self) -> String {
        mission_revision(&self.raw)
    }

    fn summary_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("missionID".into(), json!(self.id.to_ascii_lowercase()));
        obj.insert("title".into(), json!(self.title()));
        obj.insert("displayTitle".into(), json!(self.display_title()));
        obj.insert("startDate".into(), json!(iso8601(self.start)));
        obj.insert("endDate".into(), json!(iso8601(self.end)));
        obj.insert("colorHex".into(), json!(self.str("colorHex").unwrap_or(DEFAULT_COLOR)));
        obj.insert("isIngested".into(), json!(self.is_ingested()));
        obj.insert("linkedFolderCount".into(), json!(self.linked_folder_paths().len()));
        obj.insert("hasPreprogrammedMetadata".into(), json!(self.has_preprogrammed_metadata()));
        obj.insert("prioritizedPeopleCount".into(), json!(self.people().len()));
        obj.insert("ingestCapabilitySummary".into(), json!(self.ingest_capability_summary()));
        obj.insert("updatedAt".into(), json!(iso8601(self.updated_at())));
        obj.insert("revision".into(), json!(self.revision()));
        if let Some(summary) = self.match_summary() {
            obj.insert("matchSummary".into(), json!(summary));
        }
        Value::Object(obj)
    }

    fn detail_json(&self) -> Map<String, Value> {
        let effective = self.effective_metadata();
        let raw_meta = self.metadata();
        let mut meta = Map::new();
        for key in ["title", "description"] {
            if let Some(v) = meta_str(&effective, key) {
                meta.insert(key.into(), json!(v));
            }
        }
        let keywords = string_list(effective.get("keywords"));
        if !keywords.is_empty() {
            meta.insert("keywords".into(), json!(keywords));
        }
        for key in ["city", "sublocation", "provinceState", "country", "countryCode", "event", "jobId", "credit", "copyright"] {
            if let Some(v) = meta_str(&effective, key) {
                meta.insert(key.into(), json!(v));
            }
        }
        if let Some(c) = creator(&effective) {
            meta.insert("creator".into(), json!(c));
        }
        for key in ["instructions", "source"] {
            if let Some(v) = meta_str(&effective, key) {
                meta.insert(key.into(), json!(v));
            }
        }
        // SwiftUI reports the stored coordinates here even when includeGPS is off.
        for key in ["latitude", "longitude"] {
            if let Some(v) = raw_meta.get(key).filter(|v| v.is_number()) {
                meta.insert(key.into(), v.clone());
            }
        }
        let mut obj = Map::new();
        obj.insert("missionID".into(), json!(self.id.to_ascii_lowercase()));
        obj.insert("title".into(), json!(self.title()));
        obj.insert("displayTitle".into(), json!(self.display_title()));
        obj.insert("startDate".into(), json!(iso8601(self.start)));
        obj.insert("endDate".into(), json!(iso8601(self.end)));
        obj.insert("colorHex".into(), json!(self.str("colorHex").unwrap_or(DEFAULT_COLOR)));
        obj.insert("metadata".into(), Value::Object(meta));
        obj.insert("includeGPS".into(), json!(self.include_gps()));
        obj.insert("prioritizedPeople".into(), Value::Array(self.people().iter().map(person_json).collect()));
        obj.insert("shootNotes".into(), json!(self.str("shootNotes").unwrap_or_default()));
        obj.insert("contacts".into(), Value::Array(self.non_empty_contacts().iter().map(contact_json).collect()));
        obj.insert("isIngested".into(), json!(self.is_ingested()));
        obj.insert("linkedFolderPaths".into(), json!(self.linked_folder_paths()));
        obj.insert("createdAt".into(), json!(iso8601(self.created_at())));
        obj.insert("updatedAt".into(), json!(iso8601(self.updated_at())));
        obj.insert("revision".into(), json!(self.revision()));
        obj.insert("privacyNote".into(), json!(PRIVACY_NOTE));
        let config = self.match_configuration().map(|config| {
            let mut m = Map::new();
            m.insert("mode".into(), json!(config.get("mode").and_then(Value::as_str).unwrap_or("team")));
            for (id_key, snap_key, name_key) in [
                ("homeTeamID", "homeTeamSnapshot", "homeTeamName"),
                ("awayTeamID", "awayTeamSnapshot", "awayTeamName"),
            ] {
                if let Some(id) = config.get(id_key).and_then(Value::as_str).and_then(normalize_uuid) {
                    m.insert(id_key.into(), json!(id.to_ascii_lowercase()));
                }
                if let Some(name) = config.get(snap_key).and_then(|t| t.get("name")).and_then(Value::as_str) {
                    m.insert(name_key.into(), json!(name));
                }
            }
            Value::Object(m)
        });
        obj.insert("matchConfiguration".into(), config.unwrap_or(Value::Null));
        obj
    }
}

/// `"sha256:" + hex(sha256(JSONEncoder [.sortedKeys] bytes))` of a stored mission.
pub fn mission_revision(raw: &Map<String, Value>) -> String {
    crate::team_storage::revision_for_bytes(&crate::swift_json::to_vec_compact_sorted(&Value::Object(raw.clone())))
}

/// SwiftUI `sameMissionContent` (idempotent `create_mission` retries).
fn same_mission_content(a: &Mission, b: &Mission) -> bool {
    let people = |m: &Mission| -> Vec<String> {
        m.people()
            .iter()
            .map(|p| {
                let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                format!("{}|{}|{}", s("name"), s("role"), s("category"))
            })
            .collect()
    };
    let contacts = |m: &Mission| -> Vec<[String; 4]> {
        m.non_empty_contacts()
            .iter()
            .map(|c| ["name", "role", "phone", "email"].map(|k| c.get(k).and_then(Value::as_str).unwrap_or_default().to_string()))
            .collect()
    };
    let (ma, mb) = (a.metadata(), b.metadata());
    let meta_same = [
        "title", "description", "keywords", "city", "sublocation", "provinceState", "country", "countryCode", "event",
        "jobId", "credit", "copyright", "instructions", "source", "latitude", "longitude",
    ]
    .iter()
    .all(|k| ma.get(*k).unwrap_or(&Value::Null) == mb.get(*k).unwrap_or(&Value::Null))
        && creators(&ma) == creators(&mb);
    a.id == b.id
        && a.title() == b.title()
        && a.start.timestamp() == b.start.timestamp()
        && a.end.timestamp() == b.end.timestamp()
        && a.str("colorHex").unwrap_or_default().to_uppercase() == b.str("colorHex").unwrap_or_default().to_uppercase()
        && a.include_gps() == b.include_gps()
        && a.str("shootNotes").unwrap_or_default() == b.str("shootNotes").unwrap_or_default()
        && a.match_configuration() == b.match_configuration()
        && people(a) == people(b)
        && contacts(a) == contacts(b)
        && meta_same
}

// -----------------------------------------------------------------------------
// Field helpers
// -----------------------------------------------------------------------------

fn meta_str<'a>(meta: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    meta.get(key).and_then(Value::as_str)
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

/// `IPTCMetadata.creators` as SwiftUI decodes it: `creators`, else the legacy `creator`.
fn creators(meta: &Map<String, Value>) -> Vec<String> {
    let raw = match meta.get("creators").and_then(Value::as_array) {
        Some(_) => string_list(meta.get("creators")),
        None => meta_str(meta, "creator").map(|c| vec![c.to_string()]).unwrap_or_default(),
    };
    let mut seen = HashSet::new();
    raw.into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty() && seen.insert(c.clone())).collect()
}

fn creator(meta: &Map<String, Value>) -> Option<String> {
    creators(meta).into_iter().next()
}

fn default_metadata() -> Map<String, Value> {
    let mut meta = Map::new();
    for key in [
        "keywords", "personShown", "organisationsShownNames", "organisationsShownCodes", "sceneCodes", "subjectCodes",
        "mediaTopics", "genres", "creators", "imageSuppliers", "locationsCreated", "locationsShown",
    ] {
        meta.insert(key.into(), json!([]));
    }
    meta
}

/// `MissionPerson` → MCP person.
fn person_json(person: &Map<String, Value>) -> Value {
    let mut obj = Map::new();
    obj.insert("name".into(), json!(person.get("name").and_then(Value::as_str).unwrap_or_default()));
    for key in ["role", "category"] {
        if let Some(v) = person.get(key).and_then(Value::as_str) {
            obj.insert(key.into(), json!(v));
        }
    }
    if person.get("knownPersonID").is_some_and(|v| !v.is_null()) {
        obj.insert("hasLinkedFace".into(), json!(true));
    }
    Value::Object(obj)
}

fn contact_json(contact: &Map<String, Value>) -> Value {
    let s = |k: &str| contact.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    json!({ "name": s("name"), "role": s("role"), "phone": s("phone"), "email": s("email") })
}

fn contact_is_empty(contact: &Map<String, Value>) -> bool {
    ["name", "role", "phone", "email"]
        .iter()
        .all(|k| contact.get(*k).and_then(Value::as_str).unwrap_or_default().trim().is_empty())
}

/// `contacts`, else the legacy single `contact` when it isn't empty.
fn effective_contacts(raw: &Map<String, Value>) -> Vec<Map<String, Value>> {
    if let Some(list) = raw.get("contacts").and_then(Value::as_array) {
        return list.iter().filter_map(Value::as_object).cloned().collect();
    }
    raw.get("contact")
        .and_then(Value::as_object)
        .filter(|c| !contact_is_empty(c))
        .map(|c| vec![c.clone()])
        .unwrap_or_default()
}

/// Sets `contacts` and the legacy `contact` mirror SwiftUI writes beside it.
fn set_contacts(mission: &mut Map<String, Value>, contacts: Vec<Value>) {
    let primary = contacts
        .iter()
        .filter_map(Value::as_object)
        .find(|c| !contact_is_empty(c))
        .map(|c| Value::Object(c.clone()))
        .unwrap_or_else(|| json!({ "id": new_uuid(), "name": "", "role": "", "phone": "", "email": "" }));
    mission.insert("contacts".into(), Value::Array(contacts));
    mission.insert("contact".into(), primary);
}

/// SwiftUI `PlannedMission.updateTitle`: the Headline follows the title while it was empty or
/// matched the old title.
fn update_title(mission: &mut Map<String, Value>, new_value: &str) {
    let previous_title = mission.get("title").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let metadata = mission.entry("metadata").or_insert_with(|| Value::Object(default_metadata()));
    if let Some(meta) = metadata.as_object_mut() {
        let previous_headline = meta_str(meta, "title").unwrap_or_default().trim().to_string();
        if previous_headline.is_empty() || previous_headline == previous_title {
            if new_value.trim().is_empty() {
                meta.remove("title");
            } else {
                meta.insert("title".into(), json!(new_value));
            }
        }
    }
    mission.insert("title".into(), json!(new_value));
}

fn preset_duration(preset: &Map<String, Value>) -> i64 {
    preset.get("durationMinutes").and_then(Value::as_i64).unwrap_or(DEFAULT_DURATION_MINUTES).clamp(15, 24 * 60)
}

/// The team file's JSON with ISO 8601 dates, as SwiftUI's encoder writes a `Team` snapshot into
/// `mission_plans.json`. `None` when the team is missing, tombstoned or unreadable.
pub fn load_team_snapshot(teams_root: &Path, id: &str) -> Option<Value> {
    if crate::team_storage::is_tombstoned(teams_root, id) {
        return None;
    }
    let path = crate::team_storage::team_file_path(teams_root, id);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    let bytes = read_regular_file(&path, &meta, 2_097_152)?;
    let team: crate::teams::Team = serde_json::from_slice(&bytes).ok()?;
    if !team.id.eq_ignore_ascii_case(id) {
        return None;
    }
    let mut value: Value = serde_json::from_slice(&bytes).ok()?;
    let obj = value.as_object_mut()?;
    for key in ["createdAt", "updatedAt"] {
        if let Some(date) = obj.get(key).and_then(date_value) {
            obj.insert(key.into(), json!(iso8601(date)));
        }
    }
    Some(value)
}

// -----------------------------------------------------------------------------
// Argument parsing (SwiftUI's validators)
// -----------------------------------------------------------------------------

fn uuid_arg(value: Option<&Value>) -> Result<String> {
    value.and_then(Value::as_str).and_then(normalize_uuid).ok_or_else(|| Failure::InvalidArguments.into())
}

fn optional_bool(value: Option<&Value>) -> Result<Option<bool>> {
    match value {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(Failure::InvalidArguments.into()),
    }
}

fn parse_iso_arg(value: &Value) -> Result<DateTime<Utc>> {
    let s = value.as_str().filter(|s| !s.is_empty() && s.len() <= 64).ok_or(Failure::InvalidArguments)?;
    DateTime::parse_from_rfc3339(s).map(|d| d.with_timezone(&Utc)).map_err(|_| Failure::InvalidArguments.into())
}

fn is_control(c: char) -> bool {
    c.is_control() || ('\u{80}'..='\u{9f}').contains(&c)
}

fn parse_short_text(value: &Value) -> Result<String> {
    let raw = value.as_str().ok_or(Failure::InvalidArguments)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || raw.chars().count() > 256 || raw.len() > 1024 || trimmed.chars().any(is_control) {
        return Err(Failure::InvalidArguments.into());
    }
    Ok(trimmed.to_string())
}

fn parse_hex_color(value: &Value) -> Result<String> {
    let trimmed = value.as_str().ok_or(Failure::InvalidArguments)?.trim();
    if trimmed.chars().count() != 7 || !trimmed.starts_with('#') || !trimmed[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Failure::InvalidArguments.into());
    }
    Ok(trimmed.to_uppercase())
}

fn parse_notes(value: &Value) -> Result<String> {
    let raw = value.as_str().filter(|s| s.len() <= 16_384 && !s.contains('\0')).ok_or(Failure::InvalidArguments)?;
    Ok(raw.to_string())
}

/// `[MissionPerson]` JSON with fresh ids.
fn parse_people(value: &Value) -> Result<Vec<Value>> {
    let items = value.as_array().filter(|a| a.len() <= 500).ok_or(Failure::InvalidArguments)?;
    items
        .iter()
        .map(|item| {
            let obj = item.as_object().ok_or(Failure::InvalidArguments)?;
            if obj.keys().any(|k| !["name", "role", "category"].contains(&k.as_str())) {
                return Err(Failure::InvalidArguments.into());
            }
            let name = parse_short_text(obj.get("name").ok_or(Failure::InvalidArguments)?)?;
            let mut person = Map::new();
            person.insert("id".into(), json!(new_uuid()));
            person.insert("name".into(), json!(name));
            for key in ["role", "category"] {
                if let Some(v) = obj.get(key) {
                    person.insert(key.into(), json!(parse_short_text(v)?));
                }
            }
            Ok(Value::Object(person))
        })
        .collect()
}

/// `[MissionContact]` JSON with fresh ids.
fn parse_contacts(value: &Value) -> Result<Vec<Value>> {
    let items = value.as_array().filter(|a| a.len() <= 32).ok_or(Failure::InvalidArguments)?;
    items
        .iter()
        .map(|item| {
            let obj = item.as_object().ok_or(Failure::InvalidArguments)?;
            if obj.keys().any(|k| !["name", "role", "phone", "email"].contains(&k.as_str())) {
                return Err(Failure::InvalidArguments.into());
            }
            let text = |key: &str, limit: usize| -> Result<String> {
                match obj.get(key) {
                    None => Ok(String::new()),
                    Some(v) => {
                        let s = v.as_str().filter(|s| s.chars().count() <= limit && !s.contains('\0')).ok_or(Failure::InvalidArguments)?;
                        Ok(s.trim().to_string())
                    }
                }
            };
            Ok(json!({
                "id": new_uuid(),
                "name": text("name", 256)?,
                "role": text("role", 256)?,
                "phone": text("phone", 128)?,
                "email": text("email", 256)?,
            }))
        })
        .collect()
}

/// SwiftUI `applyMetadataPatch` on `IPTCMetadata` JSON.
fn apply_metadata_patch(value: &Value, meta: &mut Map<String, Value>) -> Result<()> {
    let obj = value.as_object().ok_or(Failure::InvalidArguments)?;
    const TEXT: &[(&str, usize)] = &[
        ("title", 1024), ("description", 8192), ("city", 1024), ("sublocation", 1024), ("provinceState", 1024),
        ("country", 1024), ("countryCode", 16), ("event", 1024), ("jobId", 1024), ("credit", 1024),
        ("copyright", 1024), ("creator", 1024), ("instructions", 4096), ("source", 1024),
    ];
    let allowed = |k: &str| TEXT.iter().any(|(t, _)| *t == k) || matches!(k, "keywords" | "latitude" | "longitude");
    if obj.keys().any(|k| !allowed(k)) {
        return Err(Failure::InvalidArguments.into());
    }
    for (key, max) in TEXT {
        let Some(v) = obj.get(*key) else { continue };
        let s = v.as_str().filter(|s| s.len() <= *max && !s.contains('\0')).ok_or(Failure::InvalidArguments)?;
        if *key == "creator" {
            // `creator` is a first-item alias of `creators`.
            let normalized: Vec<String> = [s.trim()].iter().filter(|c| !c.is_empty()).map(|c| c.to_string()).collect();
            match normalized.first() {
                Some(first) => meta.insert("creator".into(), json!(first)),
                None => meta.remove("creator"),
            };
            meta.insert("creators".into(), json!(normalized));
        } else {
            meta.insert((*key).into(), json!(s));
        }
    }
    if let Some(raw) = obj.get("keywords") {
        let items = raw.as_array().filter(|a| a.len() <= 128).ok_or(Failure::InvalidArguments)?;
        let mut keywords = Vec::new();
        for item in items {
            let s = item
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.contains('\0'))
                .ok_or(Failure::InvalidArguments)?;
            keywords.push(s.trim().to_string());
        }
        meta.insert("keywords".into(), json!(keywords));
    }
    for (key, limit) in [("latitude", 90.0), ("longitude", 180.0)] {
        let Some(v) = obj.get(key) else { continue };
        v.as_f64().filter(|n| n.is_finite() && (-limit..=limit).contains(n)).ok_or(Failure::InvalidArguments)?;
        meta.insert(key.into(), v.clone());
    }
    Ok(())
}

// -----------------------------------------------------------------------------
// Dates, ids and files
// -----------------------------------------------------------------------------

/// `Date.ISO8601Format()` / `JSONEncoder .iso8601`: UTC, whole seconds, `Z`.
fn iso8601(date: DateTime<Utc>) -> String {
    date.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// A stored date: an ISO 8601 string, or Foundation reference seconds (team files).
fn date_value(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::String(s) => DateTime::parse_from_rfc3339(s.trim()).ok().map(|d| d.with_timezone(&Utc)),
        Value::Number(n) => {
            let secs = n.as_f64()? + 978_307_200.0;
            Utc.timestamp_millis_opt((secs * 1000.0).round() as i64).single()
        }
        _ => None,
    }
}

fn normalize_uuid(text: &str) -> Option<String> {
    uuid::Uuid::parse_str(text.trim()).ok().map(|u| u.to_string().to_ascii_uppercase())
}

fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string().to_ascii_uppercase()
}

/// A regular, singly linked file no larger than `max` bytes (SwiftUI's `O_NOFOLLOW` reads).
fn read_regular_file(path: &Path, meta: &std::fs::Metadata, max: u64) -> Option<Vec<u8>> {
    if !meta.is_file() || meta.len() > max {
        return None;
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(meta) != 1 {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

// -----------------------------------------------------------------------------
// MissionSuggestionMatcher
// -----------------------------------------------------------------------------

struct Suggestion {
    mission: Mission,
    reason: String,
    score: i64,
}

fn start_of_local_day(date: DateTime<Utc>) -> NaiveDate {
    date.with_timezone(&Local).date_naive()
}

/// SwiftUI `MissionSuggestionMatcher.suggestions` (local calendar days).
fn match_suggestions(
    capture_date: Option<&str>,
    capture_times: &[DateTime<Utc>],
    missions: &[Mission],
    reference: DateTime<Utc>,
    tolerance: i64,
    limit: usize,
) -> Vec<Suggestion> {
    if missions.is_empty() || limit == 0 {
        return Vec::new();
    }
    let min_time = capture_times.iter().min().copied();
    let max_time = capture_times.iter().max().copied();
    let (anchor, interval) = match (min_time, max_time) {
        (Some(min), Some(max)) => (start_of_local_day(min), Some((min, max.max(min)))),
        _ => match capture_date.and_then(parse_capture_date) {
            Some(day) => (day, None),
            None => (start_of_local_day(reference), None),
        },
    };
    let grace = Duration::minutes(45);
    let mut ranked = Vec::new();
    for mission in missions {
        let start_day = start_of_local_day(mission.start);
        let end_day = start_of_local_day(mission.end);
        let day_delta = (start_day - anchor).num_days();
        let spans_anchor = anchor >= start_day && anchor <= end_day;
        let mut reason = None;
        let mut score = 0;
        if let Some((cap_start, cap_end)) = interval {
            let padded_start = mission.start - grace;
            let padded_end = (mission.end + grace).max(padded_start);
            // `DateInterval.intersects` includes touching endpoints.
            if padded_start <= cap_end && cap_start <= padded_end {
                let overlap = (padded_end.min(cap_end) - padded_start.max(cap_start)).num_seconds().max(0) / 60;
                reason = Some("Exact time match".to_string());
                score = 10_000 + overlap.min(1_440);
            }
        }
        if reason.is_none() && spans_anchor {
            reason = Some("Same day".to_string());
            let bonus = match min_time {
                Some(first) => {
                    let hours = (first - mission.start).num_milliseconds().abs() as f64 / 3_600_000.0;
                    (500 - (hours * 20.0) as i64).max(0)
                }
                None => 0,
            };
            score = 5_000 + bonus;
        }
        if reason.is_none() && day_delta.abs() <= tolerance {
            reason = Some(match day_delta {
                -1 => "Day before".to_string(),
                1 => "Day after".to_string(),
                d if d < 0 => format!("{} days earlier", -d),
                d => format!("{d} days later"),
            });
            score = 1_000 - day_delta.abs() * 200 - if day_delta > 0 { 50 } else { 0 };
        }
        if let Some(reason) = reason {
            let bonus = if mission.is_ingested() { 0 } else { 25 };
            ranked.push(Suggestion { mission: mission.clone(), reason, score: score + bonus });
        }
    }
    ranked.sort_by(|a, b| b.score.cmp(&a.score).then(a.mission.start.cmp(&b.mission.start)));
    ranked.truncate(limit);
    ranked
}

fn parse_capture_date(value: &str) -> Option<NaiveDate> {
    let prefix: String = value.chars().take(10).collect();
    let parts: Vec<&str> = prefix.split(['-', ':']).collect();
    if parts.len() != 3 {
        return None;
    }
    NaiveDate::from_ymd_opt(parts[0].parse().ok()?, parts[1].parse().ok()?, parts[2].parse().ok()?)
}

/// Photo extensions sampled for capture dates (SwiftUI `MCPPhotoFormatCatalog`).
const PHOTO_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "tif", "tiff", "heic", "heif", "webp", "jxl", "avif", "dng", "arw", "cr2", "cr3", "nef",
    "nrw", "raf", "orf", "rw2", "pef", "srw", "x3f", "3fr", "iiq", "erf", "mos", "mrw", "rwl",
];

/// SwiftUI `sampleCaptureDates`: the folder's immediate photos (sorted, no dot files, regular
/// singly linked files), with the EXIF capture date of the first 256, or the file date.
fn sample_capture_dates(folder: &Path) -> (Vec<DateTime<Utc>>, usize) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return (Vec::new(), 0);
    };
    let mut names: Vec<String> = entries.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect();
    names.sort();
    let mut dates = Vec::new();
    let mut count = 0;
    for name in names {
        if name.starts_with('.') {
            continue;
        }
        let ext = Path::new(&name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !PHOTO_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let path = folder.join(&name);
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if !meta.is_file() {
            continue;
        }
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
            continue;
        }
        count += 1;
        if dates.len() >= 256 {
            continue;
        }
        let date = exif_capture_date(&path)
            .and_then(|naive| Local.from_local_datetime(&naive).earliest())
            .map(|d| d.with_timezone(&Utc))
            .or_else(|| meta.modified().ok().map(DateTime::<Utc>::from));
        if let Some(date) = date {
            dates.push(date);
        }
    }
    (dates, count)
}

/// EXIF `DateTimeOriginal` (else `DateTimeDigitized`) from a JPEG or TIFF-based file (most
/// RAW formats), as a local time like ImageIO reports it.
pub fn exif_capture_date(path: &Path) -> Option<NaiveDateTime> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(512 * 1024).read_to_end(&mut head).ok()?;
    let tiff: &[u8] = if head.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        let mut found = None;
        while i + 4 <= head.len() {
            if head[i] != 0xFF {
                break;
            }
            let marker = head[i + 1];
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            let len = u16::from_be_bytes([head[i + 2], head[i + 3]]) as usize;
            let body = head.get(i + 4..i + 2 + len)?;
            if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
                found = Some(&body[6..]);
                break;
            }
            i += 2 + len;
        }
        found?
    } else {
        &head
    };
    let little = match tiff.get(0..4)? {
        [b'I', b'I', 42, 0] => true,
        [b'M', b'M', 0, 42] => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let b = tiff.get(o..o + 2)?;
        Some(if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let b = tiff.get(o..o + 4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if little { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    };
    let find = |ifd: usize, tag: u16| -> Option<usize> {
        let n = u16_at(ifd)? as usize;
        (0..n.min(512)).map(|k| ifd + 2 + k * 12).find(|&e| u16_at(e) == Some(tag))
    };
    let ifd0 = u32_at(4)? as usize;
    let exif_ifd = u32_at(find(ifd0, 0x8769)? + 8)? as usize;
    let entry = find(exif_ifd, 0x9003).or_else(|| find(exif_ifd, 0x9004))?;
    let count = u32_at(entry + 4)? as usize;
    let offset = if count <= 4 { entry + 8 } else { u32_at(entry + 8)? as usize };
    let text = std::str::from_utf8(tiff.get(offset..offset + count.min(32))?).ok()?;
    NaiveDateTime::parse_from_str(text.trim_end_matches('\0').trim(), "%Y:%m:%d %H:%M:%S").ok()
}

// -----------------------------------------------------------------------------
// Tests
// -----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        dir: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn fixture(tag: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("apa_mcp_planning_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("AagedalPhotoAgent")).unwrap();
        std::fs::create_dir_all(dir.join("Teams/teams")).unwrap();
        Fixture { dir: std::fs::canonicalize(&dir).unwrap() }
    }

    fn library(f: &Fixture, record: Option<Vec<u8>>) -> McpPlanningLibrary {
        let auth = McpAuthorizationConfig::from_bytes(record.clone());
        McpPlanningLibrary {
            store_path: f.dir.join("AagedalPhotoAgent/mission_plans.json"),
            teams_root: f.dir.join("Teams"),
            auth,
            current_auth: Box::new(move || McpAuthorizationConfig::from_bytes(record.clone())),
            notify: false,
        }
    }

    fn writer(f: &Fixture) -> McpPlanningLibrary {
        library(f, Some(crate::mcp_authorization::test_record(true, true, &[&f.dir])))
    }

    fn call(lib: &McpPlanningLibrary, name: &str, args: Value) -> Result<Value> {
        lib.call(name, &args).unwrap()
    }

    fn code(r: Result<Value>) -> String {
        crate::mcp_teams::failure_payload(&r.unwrap_err()).unwrap()["code"].as_str().unwrap().to_string()
    }

    const SWIFT_STORE: &str = r##"{
  "missions" : [
    {
      "colorHex" : "#0D9488",
      "contact" : { "email" : "", "id" : "6A1B6A43-5AB6-4C3C-9C59-6E0F0A1F2C11", "name" : "Desk", "phone" : "", "role" : "" },
      "contacts" : [ { "email" : "", "id" : "6A1B6A43-5AB6-4C3C-9C59-6E0F0A1F2C11", "name" : "Desk", "phone" : "", "role" : "" } ],
      "createdAt" : "2026-06-01T10:00:00Z",
      "endDate" : "2026-06-15T16:00:00Z",
      "id" : "2F1E0D9C-8B7A-4654-9321-0FEDCBA98765",
      "includeGPS" : false,
      "linkedFolderBookmarks" : { "\/Shoots\/A" : "Ym9va21hcms=" },
      "linkedFolderPaths" : [ "\/Shoots\/A" ],
      "metadata" : { "city" : "Oslo", "creators" : [ "Ann" ], "creator" : "Ann", "keywords" : [ "football" ], "latitude" : 59.9, "longitude" : 10.7, "personShown" : [ ] },
      "prioritizedPeople" : [ { "id" : "0B0B0B0B-1111-4222-8333-444455556666", "knownPersonID" : "0C0C0C0C-1111-4222-8333-444455556666", "name" : "Erling", "role" : "#9" } ],
      "schemaVersion" : 1,
      "shootNotes" : "Gate 4",
      "startDate" : "2026-06-15T14:00:00Z",
      "title" : "Cup Final",
      "updatedAt" : "2026-06-02T10:00:00Z"
    }
  ],
  "schemaVersion" : 1
}"##;

    #[test]
    fn reads_match_swiftui_shapes() {
        let f = fixture("reads");
        let lib = writer(&f);
        std::fs::write(&lib.store_path, SWIFT_STORE).unwrap();

        let list = call(&lib, "list_missions", json!({})).unwrap();
        assert_eq!(list["count"], 1);
        assert_eq!(list["totalMissionCount"], 1);
        assert_eq!(list["planningMutationsEnabled"], true);
        assert_eq!(list["storage"], "local");
        let summary = &list["missions"][0];
        assert_eq!(summary["missionID"], "2f1e0d9c-8b7a-4654-9321-0fedcba98765");
        assert_eq!(summary["isIngested"], true);
        assert_eq!(summary["linkedFolderCount"], 1);
        assert_eq!(summary["ingestCapabilitySummary"], "Metadata · 1 kw · 1 priority person");
        assert!(summary["revision"].as_str().unwrap().starts_with("sha256:"));

        // Revision = sha256 of the compact sorted-key encoding SwiftUI hashes.
        let raw: Value = serde_json::from_str(SWIFT_STORE).unwrap();
        let expected = crate::team_storage::revision_for_bytes(&crate::swift_json::to_vec_compact_sorted(&raw["missions"][0]));
        assert_eq!(summary["revision"], expected);

        assert_eq!(call(&lib, "list_missions", json!({ "query": "gate" })).unwrap()["count"], 1);
        assert_eq!(call(&lib, "list_missions", json!({ "uningestedOnly": true })).unwrap()["count"], 0);
        assert_eq!(call(&lib, "list_missions", json!({ "fromDate": "2026-07-01T00:00:00Z" })).unwrap()["count"], 0);
        assert_eq!(code(call(&lib, "list_missions", json!({ "ingestedOnly": true, "uningestedOnly": true }))), "invalid_arguments");
        assert_eq!(code(call(&lib, "list_missions", json!({ "bogus": 1 }))), "invalid_arguments");

        let detail = call(&lib, "get_mission", json!({ "missionID": "2F1E0D9C-8B7A-4654-9321-0FEDCBA98765" })).unwrap();
        assert_eq!(detail["metadata"]["title"], "Cup Final");
        assert_eq!(detail["metadata"]["creator"], "Ann");
        assert_eq!(detail["metadata"]["latitude"], 59.9);
        assert_eq!(detail["prioritizedPeople"][0], json!({ "name": "Erling", "role": "#9", "hasLinkedFace": true }));
        assert_eq!(detail["contacts"][0]["name"], "Desk");
        assert_eq!(detail["matchConfiguration"], Value::Null);
        assert_eq!(detail["privacyNote"], PRIVACY_NOTE);
        assert_eq!(code(call(&lib, "get_mission", json!({ "missionID": new_uuid() }))), "mission_not_found");

        let presets = call(&lib, "list_mission_presets", json!({})).unwrap();
        assert_eq!(presets["count"], 3);
        assert_eq!(presets["presets"][0]["presetID"], "11111111-1111-1111-1111-111111111101");
        assert_eq!(presets["presets"][0]["matchMode"], "team");

        let suggest = call(&lib, "suggest_missions_for_folder", json!({ "captureTimes": ["2026-06-15T15:00:00Z"] })).unwrap();
        assert_eq!(suggest["count"], 1);
        assert_eq!(suggest["suggestions"][0]["reason"], "Exact time match");
        assert_eq!(code(call(&lib, "suggest_missions_for_folder", json!({}))), "invalid_arguments");

        // Reads are refused while local automation is off.
        let off = library(&f, Some(crate::mcp_authorization::test_record(false, false, &[&f.dir])));
        assert_eq!(code(call(&off, "list_missions", json!({}))), "disabled");
    }

    #[test]
    fn create_update_delete_follow_swiftui_and_keep_unknown_keys() {
        let f = fixture("writes");
        let lib = writer(&f);
        std::fs::write(&lib.store_path, SWIFT_STORE).unwrap();
        let team_id = "7FE3DB33-9A3F-4165-B84C-ACC82FE082BE";
        std::fs::write(
            f.dir.join(format!("Teams/teams/{team_id}.json")),
            format!(r#"{{"createdAt":800000000,"id":"{team_id}","name":"Vålerenga","primaryColor":{{"b":0.5,"g":0.1,"r":0.1}},"roster":[],"updatedAt":800000000}}"#),
        )
        .unwrap();

        let id = "AB2C9B6E-0D53-4C55-9A3B-6B61F2C1D001";
        let args = json!({
            "missionID": id,
            "title": "League match",
            "startDate": "2026-08-01T16:00:00Z",
            "metadata": { "city": "Oslo", "keywords": [" football "] },
            "prioritizedPeople": [{ "name": "Coach", "role": "Head coach" }],
            "matchConfiguration": { "mode": "team", "homeTeamID": team_id },
            "contacts": [{ "name": "Desk", "phone": "123" }],
        });
        let created = call(&lib, "create_mission", args.clone()).unwrap();
        assert_eq!(created["created"], true);
        assert_eq!(created["endDate"], "2026-08-01T18:00:00Z");
        assert_eq!(created["metadata"]["title"], "League match");
        assert_eq!(created["metadata"]["keywords"], json!(["football"]));
        assert_eq!(created["matchConfiguration"]["homeTeamName"], "Vålerenga");
        // A retry with the same content is idempotent; different content is refused.
        let retry = call(&lib, "create_mission", args.clone()).unwrap();
        assert_eq!(retry["created"], false);
        let mut changed = args.clone();
        changed["title"] = json!("Other");
        assert_eq!(code(call(&lib, "create_mission", changed)), "mission_already_exists");

        let text = std::fs::read_to_string(&lib.store_path).unwrap();
        assert!(text.contains("\"linkedFolderBookmarks\" : {"), "SwiftUI keys survive");
        assert!(text.contains("\"homeTeamSnapshot\" : {"));
        assert!(text.contains("\"createdAt\" : \"2026-05-09T06:13:20Z\""), "snapshot dates become ISO 8601");
        let doc: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc["missions"][1]["id"], id, "sorted by start date");
        assert!(!f.dir.join("AagedalPhotoAgent").read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));

        let revision = created["revision"].as_str().unwrap().to_string();
        let updated = call(&lib, "update_mission", json!({ "missionID": id, "expectedRevision": revision, "title": "Derby", "matchConfiguration": null })).unwrap();
        assert_eq!(updated["updated"], true);
        assert_eq!(updated["title"], "Derby");
        assert_eq!(updated["metadata"]["title"], "Derby", "headline follows the title");
        assert_eq!(updated["matchConfiguration"], Value::Null);
        assert_eq!(code(call(&lib, "update_mission", json!({ "missionID": id, "expectedRevision": revision, "title": "X" }))), "stale_mission_revision");
        assert_eq!(code(call(&lib, "update_mission", json!({ "missionID": id }))), "invalid_arguments");
        assert_eq!(code(call(&lib, "update_mission", json!({ "missionID": id, "endDate": "2026-08-01T15:00:00Z" }))), "invalid_arguments");
        assert_eq!(
            code(call(&lib, "update_mission", json!({ "missionID": id, "matchConfiguration": { "mode": "team", "homeTeamID": new_uuid() } }))),
            "mission_team_not_found"
        );

        let rev = updated["revision"].as_str().unwrap();
        assert_eq!(code(call(&lib, "delete_mission", json!({ "missionID": id, "expectedRevision": "sha256:00" }))), "stale_mission_revision");
        let deleted = call(&lib, "delete_mission", json!({ "missionID": id, "expectedRevision": rev })).unwrap();
        assert_eq!(deleted, json!({ "missionID": id.to_ascii_lowercase(), "title": "Derby", "deleted": true }));
        assert_eq!(call(&lib, "list_missions", json!({})).unwrap()["count"], 1);

        // A preset seeds defaults, including the match mode.
        let from_preset = call(
            &lib,
            "create_mission",
            json!({ "missionID": new_uuid(), "presetID": "11111111-1111-1111-1111-111111111101", "startDate": "2026-09-01T10:00:00Z" }),
        )
        .unwrap();
        assert_eq!(from_preset["title"], "Sports Match");
        assert_eq!(from_preset["matchConfiguration"], json!({ "mode": "team" }));
        assert_eq!(
            code(call(&lib, "create_mission", json!({ "missionID": new_uuid(), "presetID": new_uuid(), "startDate": "2026-09-01T10:00:00Z" }))),
            "mission_preset_not_found"
        );
    }

    #[test]
    fn writes_need_the_planning_opt_in_and_a_readable_store() {
        let f = fixture("gates");
        let args = json!({ "missionID": new_uuid(), "title": "T", "startDate": "2026-08-01T16:00:00Z" });
        for lib in [library(&f, None), library(&f, Some(crate::mcp_authorization::test_record(true, false, &[&f.dir])))] {
            assert_eq!(code(call(&lib, "create_mission", args.clone())), "planning_mutations_disabled");
        }
        let lib = writer(&f);
        std::fs::write(&lib.store_path, "{ not json").unwrap();
        assert_eq!(code(call(&lib, "create_mission", args.clone())), "mission_storage_unavailable");
        assert_eq!(code(call(&lib, "list_missions", json!({}))), "mission_storage_unavailable");
        assert_eq!(std::fs::read_to_string(&lib.store_path).unwrap(), "{ not json", "never written over");

        // A changed authorization record between read and write aborts the write.
        std::fs::remove_file(&lib.store_path).unwrap();
        let record = crate::mcp_authorization::test_record(true, true, &[&f.dir]);
        let mut lib = writer(&f);
        lib.auth = McpAuthorizationConfig::from_bytes(Some(record));
        lib.current_auth = Box::new(|| McpAuthorizationConfig::from_bytes(None));
        assert_eq!(code(call(&lib, "create_mission", args)), "planning_mutations_disabled");
        assert!(!lib.store_path.exists());
    }

    #[test]
    fn folder_context_reads_the_sidecar_inside_authorized_roots() {
        let f = fixture("context");
        let lib = writer(&f);
        let folder = f.dir.join("Shoot");
        std::fs::create_dir_all(folder.join(".photo_metadata")).unwrap();
        let unlinked = call(&lib, "get_folder_mission_context", json!({ "path": folder.to_str().unwrap() })).unwrap();
        assert_eq!(unlinked["linked"], false);
        std::fs::write(
            folder.join(".photo_metadata/mission_context.json"),
            r#"{"schemaVersion":1,"missionID":"2F1E0D9C-8B7A-4654-9321-0FEDCBA98765","missionTitle":"Cup Final","prioritizedPeople":[{"id":"0B0B0B0B-1111-4222-8333-444455556666","name":"Erling"}],"shootNotes":"Gate 4","contacts":[{"id":"6A1B6A43-5AB6-4C3C-9C59-6E0F0A1F2C11","name":"Desk","role":"","phone":"","email":""}],"linkedAt":"2026-06-15T13:00:00Z","scheduledStart":"2026-06-15T14:00:00Z"}"#,
        )
        .unwrap();
        let linked = call(&lib, "get_folder_mission_context", json!({ "path": folder.to_str().unwrap() })).unwrap();
        assert_eq!(linked["linked"], true);
        assert_eq!(linked["context"]["missionID"], "2f1e0d9c-8b7a-4654-9321-0fedcba98765");
        assert_eq!(linked["context"]["updatedAt"], "2026-06-15T13:00:00Z");
        assert_eq!(linked["context"]["scheduledStart"], "2026-06-15T14:00:00Z");
        assert_eq!(linked["context"]["contacts"][0]["name"], "Desk");
        let outside = std::env::temp_dir();
        assert_eq!(code(call(&lib, "get_folder_mission_context", json!({ "path": outside.canonicalize().unwrap().to_str().unwrap() }))), "outsideAuthorizedRoots");
    }

    #[test]
    fn suggestions_rank_like_mission_suggestion_matcher() {
        let mission = |id: &str, start: &str, end: &str, linked: bool| {
            let raw = json!({ "id": id, "title": id, "startDate": start, "endDate": end, "linkedFolderPaths": if linked { json!(["/x"]) } else { json!([]) } });
            Mission::from_map(raw.as_object().unwrap()).unwrap()
        };
        let a = mission("2F1E0D9C-8B7A-4654-9321-0FEDCBA98761", "2026-06-15T12:00:00Z", "2026-06-15T13:00:00Z", false);
        let b = mission("2F1E0D9C-8B7A-4654-9321-0FEDCBA98762", "2026-06-17T12:00:00Z", "2026-06-17T13:00:00Z", true);
        // A single capture time is a zero-length interval: it overlaps without minutes.
        let one = [Utc.with_ymd_and_hms(2026, 6, 15, 12, 30, 0).unwrap()];
        assert_eq!(match_suggestions(None, &one, &[a.clone()], Utc::now(), 2, 5)[0].score, 10_000 + 25);
        let times = [one[0], Utc.with_ymd_and_hms(2026, 6, 15, 13, 30, 0).unwrap()];
        let got = match_suggestions(None, &times, &[b.clone(), a.clone()], Utc::now(), 2, 5);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].reason, "Exact time match");
        assert_eq!(got[0].score, 10_000 + 60 + 25);
        assert_eq!(got[1].reason, "2 days later");
        assert_eq!(got[1].score, 1_000 - 400 - 50);
    }

    #[test]
    fn exif_dates_are_read_from_jpeg_app1() {
        // Minimal big-endian TIFF: IFD0 → ExifIFD → DateTimeOriginal.
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend_from_slice(&[0, 1, 0x87, 0x69, 0, 4, 0, 0, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0]);
        tiff.extend_from_slice(&[0, 1, 0x90, 0x03, 0, 2, 0, 0, 0, 20, 0, 0, 0, 44, 0, 0, 0, 0]);
        tiff.extend_from_slice(b"2026:06:15 14:05:09\0");
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let len = (2 + 6 + tiff.len()) as u16;
        jpeg.extend_from_slice(&len.to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        let path = std::env::temp_dir().join(format!("apa_exif_{}.jpg", std::process::id()));
        std::fs::write(&path, &jpeg).unwrap();
        let date = exif_capture_date(&path).unwrap();
        assert_eq!(date.to_string(), "2026-06-15 14:05:09");
        let _ = std::fs::remove_file(&path);
    }
}
