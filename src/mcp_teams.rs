//! MCP team tools with SwiftUI parity (`MCPTeamLibrary.swift`): `list_teams`, `get_team`,
//! `create_team` and `update_team` over the shared Teams library
//! (`<Teams>/teams/<UUID>.json`, see [`crate::team_storage`]).
//!
//! Tool names, argument names, validation, result keys, error codes and messages follow the
//! SwiftUI helper so an MCP client sees the same contract whichever app's helper it talks to.
//!
//! Authorization comes from SwiftUI's `automation.mcp.authorization.v1` preference
//! (`isEnabled`, `allowsTeamCreation`). Writes need both, like SwiftUI. Reads need
//! `isEnabled` once that preference exists; with no preference at all (a Rust-only install)
//! reads stay open as before.
//!
//! With Teams iCloud sync on, SwiftUI's helper reads the iCloud library and queues writes for
//! in-app review. The Rust app has no review queue yet, so writes then fail with SwiftUI's
//! `cloud_library_unavailable` error and leave the cloud library untouched.

use crate::team_storage::{
    create_team_file_no_overwrite, encode_team, is_tombstoned, revision_for_bytes,
    team_file_path, teams_dir,
};
use crate::team_emblem::{EmblemLayout, TeamEmblem};
use crate::teams::{
    KitColor, Team, TeamCategory, TeamMember, TeamSport, TeamStaffMember, is_uuid,
    preserving_face_links,
};
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// SwiftUI `MCPServerConstants.configurationKey`.
pub const AUTHORIZATION_DEFAULTS_KEY: &str = "automation.mcp.authorization.v1";
const MAX_FILE_BYTES: u64 = 2_097_152;
const MAX_PLAYERS: usize = 1_000;
const MAX_STAFF: usize = 100;

/// The tool names this module answers.
pub const TEAM_TOOL_NAMES: [&str; 4] = ["list_teams", "get_team", "create_team", "update_team"];

/// A tool failure reported as `{code, message}` structured content (SwiftUI `failure(code:message:)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolFailure {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for ToolFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolFailure {}

/// SwiftUI `MCPTeamLibrary.Failure` plus the authorization/reservation errors team tools raise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    TeamCreationDisabled,
    CloudLibraryUnavailable,
    InvalidArguments,
    TeamAlreadyExists,
    TeamNotFound,
    StaleRevision,
    StorageUnavailable,
    AutomationDisabled,
    Busy,
}

impl Failure {
    pub fn code(self) -> &'static str {
        match self {
            Failure::TeamCreationDisabled => "team_creation_disabled",
            Failure::CloudLibraryUnavailable => "cloud_library_unavailable",
            Failure::InvalidArguments => "invalid_arguments",
            Failure::TeamAlreadyExists => "team_already_exists",
            Failure::TeamNotFound => "team_not_found",
            Failure::StaleRevision => "stale_team_revision",
            Failure::StorageUnavailable => "team_storage_unavailable",
            Failure::AutomationDisabled => "disabled",
            Failure::Busy => "busy",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Failure::TeamCreationDisabled => {
                "Enable local automation and Allow team creation and updates in Photo Agent Settings."
            }
            Failure::CloudLibraryUnavailable => {
                "Direct team writes require Teams iCloud sync to be off; the cloud library was not modified."
            }
            Failure::InvalidArguments => {
                "Supply a UUID teamID, nonempty name, supported sport, RGB colours in 0...1 (or #RRGGBB hex), and up to 1,000 uniquely numbered players (0...9999) with nonempty names, and up to 100 uniquely named staff members. A full roster or staff list cannot be combined with its incremental fields."
            }
            Failure::TeamAlreadyExists => {
                "This teamID already exists with different content or was deleted. Use update_team to modify an existing team, or a new UUID to create another team."
            }
            Failure::TeamNotFound => {
                "No team with that teamID exists in the Teams library. Call list_teams to inspect available teams."
            }
            Failure::StaleRevision => {
                "This team changed since you read it. Call get_team to fetch the latest revision before retrying."
            }
            Failure::StorageUnavailable => {
                "The Teams storage is unavailable or changed. Refresh the review and try again."
            }
            Failure::AutomationDisabled => "Local automation is disabled in Photo Agent Settings.",
            Failure::Busy => {
                "This photo or folder is busy with another task, such as a face scan or rename. Try again when it finishes."
            }
        }
    }
}

impl From<Failure> for anyhow::Error {
    fn from(f: Failure) -> Self {
        anyhow::Error::new(ToolFailure { code: f.code().to_string(), message: f.message().to_string() })
    }
}

/// `{code, message}` for a tool error raised by this module, if it is one.
pub fn failure_payload(err: &anyhow::Error) -> Option<Value> {
    err.downcast_ref::<ToolFailure>()
        .map(|f| json!({ "code": f.code, "message": f.message }))
}

// -----------------------------------------------------------------------------
// Authorization and storage scope
// -----------------------------------------------------------------------------

/// The parts of SwiftUI's `MCPAuthorizationConfiguration` team tools consult.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McpAuthorization {
    /// False when the preference does not exist (Rust-only install).
    pub configured: bool,
    pub is_enabled: bool,
    pub allows_team_creation: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthorizationRecord {
    #[serde(default)]
    schema_version: i64,
    #[serde(default)]
    is_enabled: bool,
    #[serde(default)]
    allows_team_creation: Option<bool>,
}

impl McpAuthorization {
    /// Read SwiftUI's authorization preference (a JSON `Data` blob).
    pub fn load() -> Self {
        let defaults = crate::swift_defaults::shared();
        let Some(bytes) = defaults.data(AUTHORIZATION_DEFAULTS_KEY).or_else(|| {
            defaults.string(AUTHORIZATION_DEFAULTS_KEY).map(String::into_bytes)
        }) else {
            return Self::default();
        };
        match serde_json::from_slice::<AuthorizationRecord>(&bytes) {
            Ok(r) if r.schema_version == 1 => Self {
                configured: true,
                is_enabled: r.is_enabled,
                allows_team_creation: r.is_enabled && r.allows_team_creation == Some(true),
            },
            // An unreadable or newer record denies everything, like SwiftUI.
            _ => Self { configured: true, is_enabled: false, allows_team_creation: false },
        }
    }

    fn check_read(self) -> Result<()> {
        if self.configured && !self.is_enabled {
            return Err(Failure::AutomationDisabled.into());
        }
        Ok(())
    }

    fn check_write(self) -> Result<()> {
        if !(self.is_enabled && self.allows_team_creation) {
            return Err(Failure::TeamCreationDisabled.into());
        }
        Ok(())
    }
}

/// Where the tools read and write teams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamLibraryScope {
    /// The Teams library root (records live in `<root>/teams`).
    pub root: PathBuf,
    /// `"local"` or `"icloud"`.
    pub storage: &'static str,
}

impl TeamLibraryScope {
    /// SwiftUI `resolvedReadScope`: the iCloud library when `teams.iCloudEnabled` is on,
    /// otherwise the local one.
    pub fn resolve() -> Self {
        use crate::app_paths::{SharedLibrary, data_dir_override};
        let teams = SharedLibrary::Teams;
        if data_dir_override().is_none() && teams.icloud_enabled() {
            let root = teams.icloud_dir().unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_default()
                    .join("Library/Mobile Documents")
                    .join(crate::app_paths::ICLOUD_CONTAINER_DIR_NAME)
                    .join("Documents")
                    .join(teams.folder_name())
            });
            return Self { root, storage: "icloud" };
        }
        Self { root: teams.local_dir(), storage: "local" }
    }

    fn writable(&self) -> Result<()> {
        if self.storage != "local" {
            return Err(Failure::CloudLibraryUnavailable.into());
        }
        Ok(())
    }
}

/// The team tools bound to a library and authorization.
pub struct McpTeamLibrary {
    pub scope: TeamLibraryScope,
    pub auth: McpAuthorization,
}

impl McpTeamLibrary {
    /// The live library and SwiftUI authorization, re-read for every call like SwiftUI.
    pub fn from_environment() -> Self {
        Self { scope: TeamLibraryScope::resolve(), auth: McpAuthorization::load() }
    }

    /// Run a team tool; `None` when `name` is not a team tool.
    pub fn call(&self, name: &str, args: &Value) -> Option<Result<Value>> {
        let empty = Map::new();
        let args = match args {
            Value::Object(map) => map,
            Value::Null => &empty,
            _ => return Some(Err(Failure::InvalidArguments.into())),
        };
        Some(match name {
            "list_teams" => self.list(args),
            "get_team" => self.get(args),
            "create_team" => self.create(args),
            "update_team" => self.update(args),
            _ => return None,
        })
    }

    // -------------------------------------------------------------------------
    // Reads
    // -------------------------------------------------------------------------

    pub fn list(&self, args: &Map<String, Value>) -> Result<Value> {
        self.auth.check_read()?;
        only_keys(args, &["sport", "query"])?;
        let sport = match args.get("sport") {
            Some(v) => Some(parse_sport(v)?),
            None => None,
        };
        let query = match args.get("query") {
            Some(Value::String(s)) if s.chars().count() <= 256 => {
                let q = s.trim().to_lowercase();
                (!q.is_empty()).then_some(q)
            }
            Some(_) => return Err(Failure::InvalidArguments.into()),
            None => None,
        };
        let (records, undownloaded) = read_all_teams(&self.scope.root);
        let mut filtered: Vec<&(Team, String)> = records
            .iter()
            .filter(|(t, _)| {
                sport.is_none_or(|s| t.effective_sport() == s)
                    && query.as_ref().is_none_or(|q| t.name.to_lowercase().contains(q))
            })
            .collect();
        filtered.sort_by_key(|(t, _)| t.name.to_lowercase());
        Ok(json!({
            "teams": filtered.iter().map(|(t, rev)| summary_json(t, rev)).collect::<Vec<_>>(),
            "count": filtered.len(),
            "storage": self.scope.storage,
            "teamCreationEnabled": self.auth.is_enabled && self.auth.allows_team_creation,
            "undownloadedCount": undownloaded,
        }))
    }

    pub fn get(&self, args: &Map<String, Value>) -> Result<Value> {
        self.auth.check_read()?;
        if args.len() != 1 {
            return Err(Failure::InvalidArguments.into());
        }
        let id = parse_team_id(args.get("teamID"))?;
        let (team, revision) = read_single_team(&self.scope.root, &id)?;
        let mut detail = summary_fields(&team, &revision);
        detail.remove("linkedFaceCount");
        detail.insert("storage".into(), json!(self.scope.storage));
        detail.insert(
            "roster".into(),
            Value::Array(
                sorted_by_number(&team.members)
                    .iter()
                    .map(|p| {
                        json!({
                            "number": p.number_value().unwrap_or(0),
                            "playerName": p.name,
                            "hasLinkedFace": p.known_person_id.is_some(),
                        })
                    })
                    .collect(),
            ),
        );
        detail.insert(
            "staff".into(),
            Value::Array(
                team.effective_staff()
                    .iter()
                    .map(|s| json!({ "name": s.trimmed_name(), "role": s.display_role() }))
                    .collect(),
            ),
        );
        if let Some(emblem) = &team.emblem {
            detail.insert("emblem".into(), emblem_json(emblem));
        }
        Ok(Value::Object(detail))
    }

    // -------------------------------------------------------------------------
    // Create
    // -------------------------------------------------------------------------

    pub fn create(&self, args: &Map<String, Value>) -> Result<Value> {
        self.auth.check_write()?;
        let team = parse_new_team(args)?;
        self.scope.writable()?;
        let dir = teams_dir(&self.scope.root);
        std::fs::create_dir_all(&dir).map_err(|_| Failure::StorageUnavailable)?;
        let _reservation = reserve(&dir)?;
        if is_tombstoned(&self.scope.root, &team.id) {
            return Err(Failure::TeamAlreadyExists.into());
        }
        let path = team_file_path(&self.scope.root, &team.id);
        if path.exists() {
            let bytes = read_limited(&path).ok_or(Failure::StorageUnavailable)?;
            let saved: Team =
                serde_json::from_slice(&bytes).map_err(|_| Failure::StorageUnavailable)?;
            if !same_created_content(&saved, &team) {
                return Err(Failure::TeamAlreadyExists.into());
            }
            return Ok(write_result(&team, "created", false, &revision_for_bytes(&bytes)));
        }
        let bytes = encode_team(&team).map_err(|_| Failure::StorageUnavailable)?;
        match create_team_file_no_overwrite(&self.scope.root, &team) {
            Ok(true) => {}
            Ok(false) => return Err(Failure::TeamAlreadyExists.into()),
            Err(_) => return Err(Failure::StorageUnavailable.into()),
        }
        Ok(write_result(&team, "created", true, &revision_for_bytes(&bytes)))
    }

    // -------------------------------------------------------------------------
    // Update
    // -------------------------------------------------------------------------

    pub fn update(&self, args: &Map<String, Value>) -> Result<Value> {
        self.auth.check_write()?;
        let patch = UpdatePatch::parse(args)?;
        self.scope.writable()?;
        let dir = teams_dir(&self.scope.root);
        if !dir.is_dir() {
            return Err(Failure::TeamNotFound.into());
        }
        let _reservation = reserve(&dir)?;
        let (existing, revision) = read_single_team(&self.scope.root, &patch.team_id)?;
        if patch.expected_revision.as_ref().is_some_and(|r| *r != revision) {
            return Err(Failure::StaleRevision.into());
        }
        let outcome = patch.apply(&existing)?;
        let bytes = encode_team(&outcome.team).map_err(|_| Failure::StorageUnavailable)?;
        crate::team_storage::atomic_write_file(
            &team_file_path(&self.scope.root, &outcome.team.id),
            &bytes,
        )
        .map_err(|_| Failure::StorageUnavailable)?;
        let mut result = write_result(&outcome.team, "updated", true, &revision_for_bytes(&bytes));
        let mut changes = outcome.changes;
        changes.insert("preservedFaceLinks".into(), json!(outcome.preserved_face_links));
        result["changes"] = Value::Object(changes.into_iter().collect());
        Ok(result)
    }
}

/// Tool definitions with SwiftUI's names, descriptions and input schemas.
pub fn tool_definitions() -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str], read_only: bool| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": properties,
                "required": required,
            },
            "annotations": { "readOnlyHint": read_only },
        })
    };
    vec![
        tool(
            "list_teams",
            "List existing teams in the Photo Agent Teams library (IDs, names, sports, kit colours, player and staff counts, and revisions). Requires Enable local automation. Use this before creating or updating a team so you avoid duplicates and have the teamID and revision needed for get_team or update_team.",
            json!({
                "sport": sport_schema(),
                "query": { "type": "string", "maxLength": 256, "description": "Optional case-insensitive substring filter on team name." },
            }),
            &[],
            true,
        ),
        tool(
            "get_team",
            "Read one existing team's full details, numbered player roster, and coaches and staff with their roles (plus its current sha256 revision and whether each player has a linked face). Requires Enable local automation. Use this before calling update_team to inspect and correct an existing roster.",
            json!({
                "teamID": { "type": "string", "format": "uuid", "description": "UUID of the team from list_teams." },
            }),
            &["teamID"],
            true,
        ),
        tool(
            "create_team",
            "Create a new team with its complete numbered roster and, optionally, its coaches and other staff (staff: name and role, no jersey number). Requires Enable local automation and Allow team creation and updates in Settings. Call list_teams first to check whether the team already exists (use update_team to modify an existing team). Colours accept either {r, g, b} in 0...1 or #RRGGBB hex. An optional emblem (layout plus up to three colours) draws the team's flag or club colours as its icon. Put a women's, men's or mixed team's gender in category (women, men, mixed), never in the name. With Teams iCloud sync enabled, queues a local proposal for manual review in Photo Agent Teams > Review Imports; awaiting_confirmation means no team has been added yet. Research the current team sheet using the client's web tools first; do not invent names, numbers or kit colours. Supply a new UUID as teamID and reuse it for retries.",
            json!({
                "teamID": { "type": "string", "format": "uuid", "description": "Client-generated UUID; reuse the same ID and content when retrying." },
                "name": name_schema(),
                "sport": sport_schema(),
                "category": category_schema(false),
                "primaryColor": color_schema(false),
                "secondaryColor": color_schema(false),
                "goalkeeperColor": color_schema(false),
                "roster": roster_schema(None),
                "staff": staff_schema("Optional coaches, trainers and other staff without jersey numbers, in display order."),
                "emblem": emblem_schema(false),
            }),
            &["teamID", "name", "sport", "primaryColor", "roster"],
            false,
        ),
        tool(
            "update_team",
            "Correct or update an existing team's name, sport, category (women, men, mixed; null clears it), kit colours, player roster, or coaches and staff. Requires Enable local automation and Allow team creation and updates in Settings. Call list_teams and get_team first to get the teamID and revision. Pass only the fields to change: use upsertPlayers and/or removeNumbers for targeted fixes, or roster to replace the whole squad; use upsertStaff and/or removeStaff to add, re-role or remove individual coaches and staff, or staff to replace the whole list; set emblem to give the team a flag-like icon (pass null for secondaryColor, goalkeeperColor or emblem to clear it). Existing face links are preserved automatically. With Teams iCloud sync enabled, queues an update proposal for review in Photo Agent Teams > Review Imports.",
            json!({
                "teamID": { "type": "string", "format": "uuid", "description": "UUID of the existing team to update (from list_teams or get_team)." },
                "expectedRevision": { "type": "string", "description": "Optional sha256 revision from list_teams or get_team to guard against concurrent edits." },
                "name": name_schema(),
                "sport": sport_schema(),
                "category": category_schema(true),
                "primaryColor": color_schema(false),
                "secondaryColor": color_schema(true),
                "goalkeeperColor": color_schema(true),
                "emblem": emblem_schema(true),
                "roster": roster_schema(Some("Complete replacement roster. Existing linked faces are preserved automatically by player name and jersey number. Cannot be combined with upsertPlayers or removeNumbers.")),
                "upsertPlayers": roster_schema(Some("Add or update individual players by jersey number without replacing untouched players. Existing face links are preserved. Cannot be combined with roster.")),
                "removeNumbers": {
                    "type": "array", "maxItems": 1000,
                    "description": "Jersey numbers to remove from the roster. Cannot be combined with roster.",
                    "items": { "type": "integer", "minimum": 0, "maximum": 9999 },
                },
                "staff": staff_schema("Complete replacement list of coaches and staff, in display order; an empty array clears it. Cannot be combined with upsertStaff or removeStaff."),
                "upsertStaff": staff_schema("Add coaches or staff, or change the role of people already listed, matched by name ignoring case. Omitting role keeps an existing person's role. To correct a misspelled name, list the old name in removeStaff and add the right one here with its role. Cannot be combined with staff."),
                "removeStaff": {
                    "type": "array", "maxItems": 100,
                    "description": "Names of coaches or staff to remove, ignoring case. Cannot be combined with staff.",
                    "items": name_schema(),
                },
            }),
            &["teamID"],
            false,
        ),
    ]
}

fn name_schema() -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": 256 })
}

fn sport_schema() -> Value {
    json!({ "type": "string", "enum": TeamSport::ALL.iter().map(|s| s.raw_value()).collect::<Vec<_>>() })
}

/// Wire value for a team without a category (SwiftUI `MCPTeamLibrary.unspecifiedCategory`).
const UNSPECIFIED_CATEGORY: &str = "unspecified";

fn category_values() -> Vec<Value> {
    TeamCategory::ALL
        .iter()
        .map(|c| json!(c.raw_value()))
        .chain(std::iter::once(json!(UNSPECIFIED_CATEGORY)))
        .collect()
}

fn category_schema(nullable: bool) -> Value {
    if nullable {
        let mut values = category_values();
        values.push(Value::Null);
        json!({
            "type": ["string", "null"],
            "enum": values,
            "description": "Gender category: women, men or mixed. unspecified (or null) clears it; omit it to leave the category unchanged. Keep it out of the team name.",
        })
    } else {
        json!({
            "type": "string",
            "enum": category_values(),
            "description": "Optional gender category: women, men, mixed or unspecified (the default). Keep it out of the team name: use name \"Norway\" with category \"women\", not \"Norway (Women)\".",
        })
    }
}

/// SwiftUI `parseCategory`: `"unspecified"` means no category; JSON null is handled by the
/// caller where it is allowed (update).
fn parse_category(v: &Value) -> Result<Option<TeamCategory>> {
    let s = v.as_str().ok_or(Failure::InvalidArguments)?;
    if s == UNSPECIFIED_CATEGORY {
        return Ok(None);
    }
    Ok(Some(TeamCategory::from_raw_value(s).ok_or(Failure::InvalidArguments)?))
}

/// The category as returned by the read tools.
fn category_json(category: Option<TeamCategory>) -> Value {
    json!(category.map(|c| c.raw_value()).unwrap_or(UNSPECIFIED_CATEGORY))
}

fn color_schema(nullable: bool) -> Value {
    let rgb = json!({
        "type": "object", "additionalProperties": false,
        "required": ["r", "g", "b"],
        "properties": {
            "r": { "type": "number", "minimum": 0, "maximum": 1 },
            "g": { "type": "number", "minimum": 0, "maximum": 1 },
            "b": { "type": "number", "minimum": 0, "maximum": 1 },
        },
    });
    if nullable {
        json!({
            "oneOf": [rgb, { "type": "string", "pattern": "^#?[0-9A-Fa-f]{6}$" }, { "type": "null" }],
            "description": "RGB object (0...1), #RRGGBB hex string, or null to clear this optional kit colour.",
        })
    } else {
        json!({
            "oneOf": [rgb, { "type": "string", "description": "Hex colour like #C8102E", "pattern": "^#?[0-9A-Fa-f]{6}$" }],
            "description": "RGB object with r, g, b in 0...1, or #RRGGBB hex string.",
        })
    }
}

const EMBLEM_DESCRIPTION: &str = "Optional flag-like emblem shown in place of the kit-colour dot: a layout and its colours, e.g. Norway = borderedNordicCross [#BA0C2F, #FFFFFF, #00205B], Spain = horizontalTribandWideCenter [#AA151B, #F1BF00, #AA151B]. Independent of the kit colours that shirt matching uses.";

/// SwiftUI `emblemSchema` / `nullableEmblemSchema`.
fn emblem_schema(nullable: bool) -> Value {
    let roles = EmblemLayout::ALL
        .iter()
        .map(|l| format!("{}: {}", l.raw_value(), l.color_roles().join(", ")))
        .collect::<Vec<_>>()
        .join("; ");
    let object = json!({
        "type": "object", "additionalProperties": false,
        "required": ["layout", "colors"],
        "properties": {
            "layout": {
                "type": "string",
                "enum": EmblemLayout::ALL.iter().map(|l| l.raw_value()).collect::<Vec<_>>(),
            },
            "colors": {
                "type": "array", "minItems": 1, "maxItems": TeamEmblem::MAX_COLORS,
                "items": color_schema(false),
                "description": format!("The layout's colours in order ({roles})."),
            },
        },
    });
    if nullable {
        json!({
            "oneOf": [object, { "type": "null" }],
            "description": format!("{EMBLEM_DESCRIPTION} Pass null to remove it."),
        })
    } else {
        json!({ "oneOf": [object], "description": EMBLEM_DESCRIPTION })
    }
}

/// SwiftUI `parseEmblem`: exactly `layout` (a known raw value) and one to three colours.
fn parse_emblem(v: &Value) -> Result<TeamEmblem> {
    let obj = v.as_object().ok_or(Failure::InvalidArguments)?;
    if obj.len() != 2 || !obj.contains_key("layout") || !obj.contains_key("colors") {
        return Err(Failure::InvalidArguments.into());
    }
    let layout = obj
        .get("layout")
        .and_then(Value::as_str)
        .and_then(EmblemLayout::from_raw_value)
        .ok_or(Failure::InvalidArguments)?;
    let Some(Value::Array(items)) = obj.get("colors") else {
        return Err(Failure::InvalidArguments.into());
    };
    if !(1..=TeamEmblem::MAX_COLORS).contains(&items.len()) {
        return Err(Failure::InvalidArguments.into());
    }
    let colors = items.iter().map(|c| parse_color(Some(c))).collect::<Result<Vec<_>>>()?;
    Ok(TeamEmblem::new(layout, colors))
}

fn emblem_json(emblem: &TeamEmblem) -> Value {
    json!({
        "layout": emblem.layout.raw_value(),
        "colors": emblem.colors.iter().map(|c| color_json(*c)).collect::<Vec<_>>(),
    })
}

fn roster_schema(description: Option<&str>) -> Value {
    let mut v = json!({
        "type": "array", "maxItems": 1000,
        "items": {
            "type": "object", "additionalProperties": false,
            "required": ["number", "playerName"],
            "properties": {
                "number": { "type": "integer", "minimum": 0, "maximum": 9999 },
                "playerName": name_schema(),
            },
        },
    });
    if let Some(d) = description {
        v["description"] = json!(d);
    }
    v
}

fn staff_schema(description: &str) -> Value {
    json!({
        "type": "array", "maxItems": MAX_STAFF,
        "description": description,
        "items": {
            "type": "object", "additionalProperties": false,
            "required": ["name"],
            "properties": {
                "name": name_schema(),
                "role": {
                    "type": "string", "minLength": 1, "maxLength": 256,
                    "description": format!("Role such as Head coach, Assistant coach or Physio. Defaults to {} for a new person.", TeamStaffMember::DEFAULT_ROLE),
                },
            },
        },
    })
}

// -----------------------------------------------------------------------------
// Parsing (SwiftUI's strict validation)
// -----------------------------------------------------------------------------

fn only_keys(args: &Map<String, Value>, allowed: &[&str]) -> Result<()> {
    if args.keys().all(|k| allowed.contains(&k.as_str())) {
        Ok(())
    } else {
        Err(Failure::InvalidArguments.into())
    }
}

fn parse_team_id(v: Option<&Value>) -> Result<String> {
    match v {
        Some(Value::String(s)) if is_uuid(s) => Ok(s.to_ascii_uppercase()),
        _ => Err(Failure::InvalidArguments.into()),
    }
}

fn parse_sport(v: &Value) -> Result<TeamSport> {
    v.as_str()
        .and_then(TeamSport::from_raw_value)
        .ok_or_else(|| Failure::InvalidArguments.into())
}

/// Unicode `Cc`/`Cf` characters (Foundation's `CharacterSet.controlCharacters`).
fn is_control_character(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x180E | 0x200B..=0x200F
            | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB)
}

fn parse_name(v: Option<&Value>) -> Result<String> {
    let Some(Value::String(raw)) = v else {
        return Err(Failure::InvalidArguments.into());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || raw.chars().count() > 256
        || raw.len() > 1_024
        || trimmed.chars().any(is_control_character)
    {
        return Err(Failure::InvalidArguments.into());
    }
    Ok(trimmed.to_string())
}

fn parse_color(v: Option<&Value>) -> Result<KitColor> {
    match v {
        Some(Value::String(hex)) => {
            let t = hex.trim();
            let digits = t.strip_prefix('#').unwrap_or(t);
            if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(Failure::InvalidArguments.into());
            }
            let packed = u32::from_str_radix(digits, 16).map_err(|_| Failure::InvalidArguments)?;
            Ok(KitColor::new(
                ((packed >> 16) & 0xFF) as f64 / 255.0,
                ((packed >> 8) & 0xFF) as f64 / 255.0,
                (packed & 0xFF) as f64 / 255.0,
            ))
        }
        Some(Value::Object(obj)) => {
            if obj.len() != 3 {
                return Err(Failure::InvalidArguments.into());
            }
            let component = |k: &str| -> Result<f64> {
                let n = obj.get(k).and_then(Value::as_f64).ok_or(Failure::InvalidArguments)?;
                if !n.is_finite() || !(0.0..=1.0).contains(&n) {
                    return Err(Failure::InvalidArguments.into());
                }
                Ok(n)
            };
            Ok(KitColor::new(component("r")?, component("g")?, component("b")?))
        }
        _ => Err(Failure::InvalidArguments.into()),
    }
}

/// `(number, playerName)` rows, unique numbers, sorted by number.
fn parse_roster_rows(v: Option<&Value>) -> Result<Vec<(u32, String)>> {
    let Some(Value::Array(rows)) = v else {
        return Err(Failure::InvalidArguments.into());
    };
    if rows.len() > MAX_PLAYERS {
        return Err(Failure::InvalidArguments.into());
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(obj) = row.as_object() else {
            return Err(Failure::InvalidArguments.into());
        };
        if obj.len() != 2 || !obj.contains_key("number") || !obj.contains_key("playerName") {
            return Err(Failure::InvalidArguments.into());
        }
        let number = obj
            .get("number")
            .and_then(|n| if n.is_i64() || n.is_u64() { n.as_i64() } else { None })
            .filter(|n| (0..=9999).contains(n))
            .ok_or(Failure::InvalidArguments)? as u32;
        if !seen.insert(number) {
            return Err(Failure::InvalidArguments.into());
        }
        out.push((number, parse_name(obj.get("playerName"))?));
    }
    out.sort_by_key(|(n, _)| *n);
    Ok(out)
}

/// A requested staff row; `role` is `None` when the caller left it out.
#[derive(Debug, Clone)]
struct StaffRow {
    name: String,
    role: Option<String>,
}

fn staff_key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn parse_staff_rows(v: Option<&Value>) -> Result<Vec<StaffRow>> {
    let Some(Value::Array(rows)) = v else {
        return Err(Failure::InvalidArguments.into());
    };
    if rows.len() > MAX_STAFF {
        return Err(Failure::InvalidArguments.into());
    }
    let mut names = HashSet::new();
    rows.iter()
        .map(|row| {
            let obj = row.as_object().ok_or(Failure::InvalidArguments)?;
            if !obj.keys().all(|k| k == "name" || k == "role") {
                return Err(Failure::InvalidArguments.into());
            }
            let name = parse_name(obj.get("name"))?;
            if !names.insert(staff_key(&name)) {
                return Err(Failure::InvalidArguments.into());
            }
            let role = match obj.get("role") {
                Some(r) => Some(parse_name(Some(r))?),
                None => None,
            };
            Ok(StaffRow { name, role })
        })
        .collect()
}

const CREATE_KEYS: [&str; 10] = [
    "teamID", "name", "sport", "category", "primaryColor", "secondaryColor", "goalkeeperColor", "roster",
    "staff", "emblem",
];

/// SwiftUI `MCPTeamLibrary.parse`: a brand-new team from `create_team` arguments.
fn parse_new_team(args: &Map<String, Value>) -> Result<Team> {
    only_keys(args, &CREATE_KEYS)?;
    let id = parse_team_id(args.get("teamID"))?;
    let sport = parse_sport(args.get("sport").ok_or(Failure::InvalidArguments)?)?;
    let roster = parse_roster_rows(args.get("roster"))?;
    let mut team = Team::new_blank(parse_name(args.get("name"))?);
    team.id = id;
    team.sport = Some(sport);
    team.category = args.get("category").map(parse_category).transpose()?.flatten();
    team.primary_color = parse_color(args.get("primaryColor"))?;
    team.secondary_color = args.get("secondaryColor").map(|v| parse_color(Some(v))).transpose()?;
    team.goalkeeper_color = args.get("goalkeeperColor").map(|v| parse_color(Some(v))).transpose()?;
    team.members = roster.into_iter().map(|(n, name)| TeamMember::player(n.to_string(), name)).collect();
    if let Some(v) = args.get("staff") {
        team.staff = parse_staff_rows(Some(v))?
            .into_iter()
            .map(|r| {
                TeamStaffMember::new(r.name, r.role.unwrap_or_else(|| TeamStaffMember::DEFAULT_ROLE.into()))
            })
            .collect();
    }
    team.emblem = args.get("emblem").map(parse_emblem).transpose()?;
    team.normalize_loaded();
    Ok(team)
}

/// SwiftUI's idempotent-retry comparison for `create_team` on an existing id.
fn same_created_content(saved: &Team, team: &Team) -> bool {
    let roster = |t: &Team| -> Vec<String> {
        sorted_by_number(&t.members)
            .iter()
            .map(|p| format!("{}:{}", p.number_value().unwrap_or(0), p.name))
            .collect()
    };
    let staff = |t: &Team| -> Vec<(String, String)> {
        t.effective_staff()
            .iter()
            .map(|s| (s.trimmed_name().to_string(), s.display_role().to_string()))
            .collect()
    };
    saved.id.eq_ignore_ascii_case(&team.id)
        && saved.name == team.name
        && saved.sport == team.sport
        && saved.category == team.category
        && saved.primary_color == team.primary_color
        && saved.secondary_color == team.secondary_color
        && saved.goalkeeper_color == team.goalkeeper_color
        && roster(saved) == roster(team)
        && staff(saved) == staff(team)
}

enum ColorPatch {
    Unchanged,
    Clear,
    Set(KitColor),
}

struct UpdatePatch {
    team_id: String,
    expected_revision: Option<String>,
    name: Option<String>,
    sport: Option<TeamSport>,
    /// `None` leaves the category alone; `Some(None)` clears it.
    category: Option<Option<TeamCategory>>,
    primary_color: Option<KitColor>,
    secondary_color: ColorPatch,
    goalkeeper_color: ColorPatch,
    /// `None` leaves the emblem alone; `Some(None)` removes it.
    emblem: Option<Option<TeamEmblem>>,
    roster_replacement: Option<Vec<(u32, String)>>,
    upsert_players: Option<Vec<(u32, String)>>,
    remove_numbers: Option<HashSet<u32>>,
    staff_replacement: Option<Vec<StaffRow>>,
    upsert_staff: Option<Vec<StaffRow>>,
    remove_staff: Option<HashSet<String>>,
}

struct UpdateOutcome {
    team: Team,
    preserved_face_links: usize,
    changes: BTreeMap<String, Value>,
}

const UPDATE_KEYS: [&str; 15] = [
    "teamID", "expectedRevision", "name", "sport", "category", "primaryColor", "secondaryColor",
    "goalkeeperColor", "emblem", "roster", "upsertPlayers", "removeNumbers", "staff", "upsertStaff",
    "removeStaff",
];

impl UpdatePatch {
    fn parse(args: &Map<String, Value>) -> Result<Self> {
        only_keys(args, &UPDATE_KEYS)?;
        let team_id = parse_team_id(args.get("teamID"))?;
        let expected_revision = match args.get("expectedRevision") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            Some(_) => return Err(Failure::InvalidArguments.into()),
            None => None,
        };
        let name = args.get("name").map(|v| parse_name(Some(v))).transpose()?;
        let sport = args.get("sport").map(parse_sport).transpose()?;
        let category = match args.get("category") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(parse_category(v)?),
        };
        let primary_color = args.get("primaryColor").map(|v| parse_color(Some(v))).transpose()?;
        let optional_color = |k: &str| -> Result<ColorPatch> {
            Ok(match args.get(k) {
                None => ColorPatch::Unchanged,
                Some(Value::Null) => ColorPatch::Clear,
                Some(v) => ColorPatch::Set(parse_color(Some(v))?),
            })
        };
        let secondary_color = optional_color("secondaryColor")?;
        let goalkeeper_color = optional_color("goalkeeperColor")?;
        let emblem = match args.get("emblem") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(Some(parse_emblem(v)?)),
        };
        let has_replacement = args.contains_key("roster");
        let has_incremental = args.contains_key("upsertPlayers") || args.contains_key("removeNumbers");
        if has_replacement && has_incremental {
            return Err(Failure::InvalidArguments.into());
        }
        let roster_replacement = args.get("roster").map(|v| parse_roster_rows(Some(v))).transpose()?;
        let upsert_players = args.get("upsertPlayers").map(|v| parse_roster_rows(Some(v))).transpose()?;
        let remove_numbers = match args.get("removeNumbers") {
            Some(Value::Array(items)) if items.len() <= MAX_PLAYERS => Some(
                items
                    .iter()
                    .map(|i| {
                        i.as_i64()
                            .filter(|n| (i.is_i64() || i.is_u64()) && (0..=9999).contains(n))
                            .map(|n| n as u32)
                            .ok_or_else(|| anyhow::Error::from(Failure::InvalidArguments))
                    })
                    .collect::<Result<HashSet<u32>>>()?,
            ),
            Some(_) => return Err(Failure::InvalidArguments.into()),
            None => None,
        };
        if args.contains_key("staff")
            && (args.contains_key("upsertStaff") || args.contains_key("removeStaff"))
        {
            return Err(Failure::InvalidArguments.into());
        }
        let staff_replacement = args.get("staff").map(|v| parse_staff_rows(Some(v))).transpose()?;
        let upsert_staff = args.get("upsertStaff").map(|v| parse_staff_rows(Some(v))).transpose()?;
        let remove_staff = match args.get("removeStaff") {
            Some(Value::Array(items)) if items.len() <= MAX_STAFF => Some(
                items
                    .iter()
                    .map(|i| parse_name(Some(i)).map(|n| staff_key(&n)))
                    .collect::<Result<HashSet<String>>>()?,
            ),
            Some(_) => return Err(Failure::InvalidArguments.into()),
            None => None,
        };
        let patch = Self {
            team_id,
            expected_revision,
            name,
            sport,
            category,
            primary_color,
            secondary_color,
            goalkeeper_color,
            emblem,
            roster_replacement,
            upsert_players,
            remove_numbers,
            staff_replacement,
            upsert_staff,
            remove_staff,
        };
        let has_change = patch.name.is_some()
            || patch.sport.is_some()
            || patch.category.is_some()
            || patch.primary_color.is_some()
            || !matches!(patch.secondary_color, ColorPatch::Unchanged)
            || !matches!(patch.goalkeeper_color, ColorPatch::Unchanged)
            || patch.emblem.is_some()
            || patch.roster_replacement.is_some()
            || patch.upsert_players.is_some()
            || patch.remove_numbers.is_some()
            || patch.changes_staff();
        if !has_change {
            return Err(Failure::InvalidArguments.into());
        }
        Ok(patch)
    }

    fn changes_staff(&self) -> bool {
        self.staff_replacement.is_some() || self.upsert_staff.is_some() || self.remove_staff.is_some()
    }

    /// SwiftUI `staff(applying:to:)`: listed people keep their id, and their role when none
    /// is given.
    fn apply_staff(&self, existing: &[TeamStaffMember]) -> Result<Vec<TeamStaffMember>> {
        let merged = |row: &StaffRow, current: Option<&TeamStaffMember>| -> TeamStaffMember {
            match current {
                None => TeamStaffMember::new(
                    row.name.clone(),
                    row.role.clone().unwrap_or_else(|| TeamStaffMember::DEFAULT_ROLE.into()),
                ),
                Some(c) => {
                    let mut m = c.clone();
                    m.name = row.name.clone();
                    if let Some(role) = &row.role {
                        m.role = role.clone();
                    }
                    m
                }
            }
        };
        if let Some(replacement) = &self.staff_replacement {
            return Ok(replacement
                .iter()
                .map(|row| merged(row, existing.iter().find(|e| staff_key(&e.name) == staff_key(&row.name))))
                .collect());
        }
        let mut result: Vec<TeamStaffMember> = existing
            .iter()
            .filter(|e| !self.remove_staff.as_ref().is_some_and(|r| r.contains(&staff_key(&e.name))))
            .cloned()
            .collect();
        for row in self.upsert_staff.iter().flatten() {
            if let Some(i) = result.iter().position(|e| staff_key(&e.name) == staff_key(&row.name)) {
                result[i] = merged(row, Some(&result[i]));
            } else {
                result.push(merged(row, None));
            }
        }
        if result.len() > MAX_STAFF.max(existing.len()) {
            return Err(Failure::InvalidArguments.into());
        }
        Ok(result)
    }

    /// SwiftUI `apply(_:to:preserveFaceLinks: true)`.
    fn apply(&self, existing: &Team) -> Result<UpdateOutcome> {
        let unlinked = |m: &TeamMember| TeamMember { known_person_id: None, ..m.clone() };
        let final_roster: Vec<TeamMember> = if let Some(replacement) = &self.roster_replacement {
            let incoming: Vec<TeamMember> = replacement
                .iter()
                .map(|(n, name)| TeamMember::player(n.to_string(), name.clone()))
                .collect();
            preserving_face_links(&incoming, &existing.members)
        } else if self.upsert_players.is_some() || self.remove_numbers.is_some() {
            let mut by_number: BTreeMap<u32, TeamMember> = BTreeMap::new();
            for m in &existing.members {
                if let Some(n) = m.number_value() {
                    by_number.entry(n).or_insert_with(|| m.clone());
                }
            }
            for n in self.remove_numbers.iter().flatten() {
                by_number.remove(n);
            }
            for (n, name) in self.upsert_players.iter().flatten() {
                match by_number.get_mut(n) {
                    Some(current) => current.name = name.clone(),
                    None => {
                        by_number.insert(*n, TeamMember::player(n.to_string(), name.clone()));
                    }
                }
            }
            if by_number.len() > MAX_PLAYERS {
                return Err(Failure::InvalidArguments.into());
            }
            let stripped: Vec<TeamMember> = by_number.values().map(unlinked).collect();
            preserving_face_links(&stripped, &existing.members)
        } else {
            sorted_by_number(&existing.members).into_iter().cloned().collect()
        };

        let names = |ms: &[TeamMember]| -> HashMap<u32, String> {
            let mut map = HashMap::new();
            for m in ms {
                if let Some(n) = m.number_value() {
                    map.entry(n).or_insert_with(|| m.name.clone());
                }
            }
            map
        };
        let old = names(&existing.members);
        let new = names(&final_roster);
        let added = new.keys().filter(|k| !old.contains_key(k)).count();
        let removed = old.keys().filter(|k| !new.contains_key(k)).count();
        let renamed = new.iter().filter(|(k, v)| old.get(k).is_some_and(|o| o != *v)).count();
        let preserved = final_roster.iter().filter(|m| m.known_person_id.is_some()).count();

        let old_staff: Vec<TeamStaffMember> = existing.effective_staff().into_iter().cloned().collect();
        let final_staff =
            if self.changes_staff() { self.apply_staff(&old_staff)? } else { old_staff.clone() };
        let old_by_id: HashMap<&str, &TeamStaffMember> =
            old_staff.iter().map(|s| (s.id.as_str(), s)).collect();
        let new_ids: HashSet<&str> = final_staff.iter().map(|s| s.id.as_str()).collect();

        let mut team = existing.clone();
        if let Some(n) = &self.name {
            team.name = n.clone();
        }
        team.sport = Some(self.sport.unwrap_or_else(|| existing.effective_sport()));
        if let Some(category) = self.category {
            team.category = category;
        }
        if let Some(c) = self.primary_color {
            team.primary_color = c;
        }
        match self.secondary_color {
            ColorPatch::Unchanged => {}
            ColorPatch::Clear => team.secondary_color = None,
            ColorPatch::Set(c) => team.secondary_color = Some(c),
        }
        match self.goalkeeper_color {
            ColorPatch::Unchanged => {}
            ColorPatch::Clear => team.goalkeeper_color = None,
            ColorPatch::Set(c) => team.goalkeeper_color = Some(c),
        }
        if let Some(emblem) = &self.emblem {
            team.emblem = emblem.clone();
        }
        team.tagging_key = existing.effective_tagging_key();
        team.staff = final_staff.clone();
        team.members = final_roster;
        team.updated_at = Some(Utc::now());
        if team.created_at.is_none() {
            team.created_at = team.updated_at;
        }

        let mut changes = BTreeMap::new();
        changes.insert("playersAdded".to_string(), json!(added));
        changes.insert("playersUpdated".to_string(), json!(renamed));
        changes.insert("playersRemoved".to_string(), json!(removed));
        changes.insert(
            "staffAdded".to_string(),
            json!(new_ids.iter().filter(|id| !old_by_id.contains_key(*id)).count()),
        );
        changes.insert(
            "staffUpdated".to_string(),
            json!(final_staff
                .iter()
                .filter(|m| old_by_id.get(m.id.as_str()).is_some_and(|o| o != m))
                .count()),
        );
        changes.insert(
            "staffRemoved".to_string(),
            json!(old_by_id.keys().filter(|id| !new_ids.contains(*id)).count()),
        );
        Ok(UpdateOutcome { team, preserved_face_links: preserved, changes })
    }
}

// -----------------------------------------------------------------------------
// Read-only file access (no pruning or repair; that is the app's job)
// -----------------------------------------------------------------------------

fn read_limited(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read(path).ok().filter(|b| b.len() as u64 <= MAX_FILE_BYTES)
}

/// SwiftUI `readAllTeams`: decodable `<UUID>.json` records that are not tombstoned, with
/// their revisions, plus the number of undownloaded iCloud placeholders.
fn read_all_teams(root: &Path) -> (Vec<(Team, String)>, usize) {
    let dir = teams_dir(root);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (Vec::new(), 0);
    };
    let names: Vec<String> =
        entries.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect();
    let tombstoned: HashSet<String> = names
        .iter()
        .filter_map(|n| n.strip_suffix(".deleted"))
        .filter(|s| is_uuid(s))
        .map(|s| s.to_ascii_uppercase())
        .collect();
    let undownloaded = names.iter().filter(|n| n.starts_with('.') && n.ends_with(".json.icloud")).count();
    let mut out = Vec::new();
    for name in &names {
        let Some(stem) = name.strip_suffix(".json") else { continue };
        if !is_uuid(stem) || tombstoned.contains(&stem.to_ascii_uppercase()) {
            continue;
        }
        let Some(bytes) = read_limited(&dir.join(name)) else { continue };
        let Ok(mut team) = serde_json::from_slice::<Team>(&bytes) else { continue };
        if !team.id.eq_ignore_ascii_case(stem) {
            continue;
        }
        team.normalize_loaded();
        out.push((team, revision_for_bytes(&bytes)));
    }
    (out, undownloaded)
}

fn read_single_team(root: &Path, id: &str) -> Result<(Team, String)> {
    if is_tombstoned(root, id) {
        return Err(Failure::TeamNotFound.into());
    }
    let path = team_file_path(root, id);
    if !path.exists() {
        return Err(Failure::TeamNotFound.into());
    }
    let bytes = read_limited(&path).ok_or(Failure::StorageUnavailable)?;
    let mut team: Team = serde_json::from_slice(&bytes).map_err(|_| Failure::StorageUnavailable)?;
    if !team.id.eq_ignore_ascii_case(id) {
        return Err(Failure::StorageUnavailable.into());
    }
    team.normalize_loaded();
    Ok((team, revision_for_bytes(&bytes)))
}

fn reserve(dir: &Path) -> Result<crate::reservation_lock::ReservationLease> {
    crate::reservation_lock::acquire_folder(dir).map_err(|e| match e {
        crate::reservation_lock::ReservationError::Busy => Failure::Busy.into(),
        crate::reservation_lock::ReservationError::Unavailable => Failure::StorageUnavailable.into(),
    })
}

// -----------------------------------------------------------------------------
// Result JSON
// -----------------------------------------------------------------------------

fn sorted_by_number(members: &[TeamMember]) -> Vec<&TeamMember> {
    let mut v: Vec<&TeamMember> = members.iter().filter(|m| m.number_value().is_some()).collect();
    v.sort_by_key(|m| m.number_value());
    v
}

fn color_json(c: KitColor) -> Value {
    json!({ "r": c.r, "g": c.g, "b": c.b })
}

fn iso8601(d: Option<DateTime<Utc>>) -> String {
    d.unwrap_or_else(Utc::now).to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn players(team: &Team) -> usize {
    team.members.iter().filter(|m| m.number_value().is_some()).count()
}

fn summary_fields(team: &Team, revision: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("teamID".into(), json!(team.id.to_ascii_lowercase()));
    m.insert("name".into(), json!(team.name));
    m.insert("sport".into(), json!(team.effective_sport().raw_value()));
    m.insert("primaryColor".into(), color_json(team.primary_color));
    m.insert("playerCount".into(), json!(players(team)));
    m.insert("staffCount".into(), json!(team.effective_staff().len()));
    m.insert(
        "linkedFaceCount".into(),
        json!(team.members.iter().filter(|p| p.known_person_id.is_some()).count()),
    );
    m.insert("updatedAt".into(), json!(iso8601(team.updated_at)));
    m.insert("revision".into(), json!(revision));
    if let Some(c) = team.secondary_color {
        m.insert("secondaryColor".into(), color_json(c));
    }
    if let Some(c) = team.goalkeeper_color {
        m.insert("goalkeeperColor".into(), color_json(c));
    }
    m.insert("category".into(), category_json(team.category));
    m
}

fn summary_json(team: &Team, revision: &str) -> Value {
    Value::Object(summary_fields(team, revision))
}

fn write_result(team: &Team, flag: &str, value: bool, revision: &str) -> Value {
    json!({
        "teamID": team.id.to_ascii_lowercase(),
        "name": team.name,
        "sport": team.effective_sport().raw_value(),
        "category": category_json(team.category),
        "playerCount": players(team),
        "staffCount": team.effective_staff().len(),
        flag: value,
        "storage": "local",
        "revision": revision,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::new_uuid;

    fn library(tag: &str, auth: McpAuthorization) -> McpTeamLibrary {
        let root = std::env::temp_dir().join(format!("apa_mcp_teams_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        McpTeamLibrary { scope: TeamLibraryScope { root, storage: "local" }, auth }
    }

    const WRITER: McpAuthorization =
        McpAuthorization { configured: true, is_enabled: true, allows_team_creation: true };

    fn call(lib: &McpTeamLibrary, name: &str, args: Value) -> Result<Value> {
        lib.call(name, &args).unwrap()
    }

    fn code(r: Result<Value>) -> String {
        failure_payload(&r.unwrap_err()).unwrap()["code"].as_str().unwrap().to_string()
    }

    /// SwiftUI "MCP sets, reads, keeps and clears a team emblem" (MCPServerCoreTests @ ebe7aff1).
    #[test]
    fn manages_team_emblem() {
        let lib = library("emblem", WRITER);
        let id = new_uuid();
        let saved = || -> Option<TeamEmblem> {
            let bytes = std::fs::read(team_file_path(&lib.scope.root, &id)).unwrap();
            serde_json::from_slice::<Team>(&bytes).unwrap().emblem
        };
        call(&lib, "create_team", json!({
            "teamID": id, "name": "Norge", "sport": "football", "primaryColor": "#BA0C2F",
            "roster": [ { "number": 10, "playerName": "Ada" } ],
            "emblem": { "layout": "borderedNordicCross",
                        "colors": ["#BA0C2F", "#FFFFFF", { "r": 0, "g": 0.125, "b": 0.357 }] },
        }))
        .unwrap();
        assert_eq!(saved().unwrap().layout, EmblemLayout::BorderedNordicCross);
        assert_eq!(saved().unwrap().colors.len(), 3);
        let read = call(&lib, "get_team", json!({ "teamID": id })).unwrap();
        assert_eq!(read["emblem"]["layout"], "borderedNordicCross");
        assert_eq!(read["emblem"]["colors"][2]["g"].as_f64(), Some(0.125));

        call(&lib, "update_team", json!({ "teamID": id, "name": "Renamed" })).unwrap();
        assert_eq!(saved().unwrap().layout, EmblemLayout::BorderedNordicCross);
        call(&lib, "update_team", json!({ "teamID": id, "emblem": {
            "layout": "horizontalTribandWideCenter", "colors": ["#AA151B", "#F1BF00"] } }))
        .unwrap();
        assert_eq!(saved().unwrap().layout, EmblemLayout::HorizontalTribandWideCenter);
        // A missing colour repeats the last one.
        assert_eq!(saved().unwrap().resolved_colors().len(), 3);
        call(&lib, "update_team", json!({ "teamID": id, "emblem": null })).unwrap();
        assert_eq!(saved(), None);
        let raw: Value =
            serde_json::from_slice(&std::fs::read(team_file_path(&lib.scope.root, &id)).unwrap()).unwrap();
        assert!(raw.get("emblem").is_none());
        assert!(call(&lib, "get_team", json!({ "teamID": id })).unwrap().get("emblem").is_none());

        for invalid in [
            json!({ "layout": "hexagon", "colors": ["#FFFFFF"] }),
            json!({ "layout": "solid", "colors": [] }),
            json!({ "layout": "solid", "colors": ["#FFFFFF", "#FFFFFF", "#FFFFFF", "#FFFFFF"] }),
            json!({ "layout": "solid" }),
            json!({ "layout": "solid", "colors": ["#FFFFFF"], "extra": 1 }),
        ] {
            let r = call(&lib, "update_team", json!({ "teamID": id, "emblem": invalid }));
            assert_eq!(code(r), "invalid_arguments", "{invalid}");
        }
        let schema = tool_definitions();
        let update = schema.iter().find(|t| t["name"] == "update_team").unwrap();
        assert_eq!(update["inputSchema"]["properties"]["emblem"]["oneOf"][1]["type"], "null");
    }

    #[test]
    fn create_list_get_update_round_trip_with_swiftui_contract() {
        let lib = library("roundtrip", WRITER);
        let id = "7fe3db33-9a3f-4165-b84c-acc82fe082be";
        let created = call(&lib, "create_team", json!({
            "teamID": id, "name": "Vålerenga", "sport": "football",
            "primaryColor": "#1E3A8A", "goalkeeperColor": { "r": 1, "g": 0.5, "b": 0 },
            "roster": [ { "number": 9, "playerName": "Ola" }, { "number": 1, "playerName": "Keeper" } ],
            "staff": [ { "name": "Kari", "role": "Head coach" }, { "name": "Per" } ],
        }))
        .unwrap();
        assert_eq!(created["teamID"], id);
        assert_eq!(created["created"], true);
        assert_eq!(created["playerCount"], 2);
        assert_eq!(created["staffCount"], 2);
        // The file is a SwiftUI team record.
        let raw: Value = serde_json::from_slice(
            &std::fs::read(team_file_path(&lib.scope.root, id)).unwrap(),
        )
        .unwrap();
        assert_eq!(raw["id"], id.to_ascii_uppercase());
        assert_eq!(raw["roster"][0]["number"], 1);
        assert_eq!(raw["staff"][1]["role"], "Coach");
        assert_eq!(raw["sport"], "football");

        // Retrying with identical content is idempotent; different content is refused.
        let retry = call(&lib, "create_team", json!({
            "teamID": id, "name": "Vålerenga", "sport": "football",
            "primaryColor": "#1E3A8A", "goalkeeperColor": { "r": 1, "g": 0.5, "b": 0 },
            "roster": [ { "number": 1, "playerName": "Keeper" }, { "number": 9, "playerName": "Ola" } ],
            "staff": [ { "name": "Kari", "role": "Head coach" }, { "name": "Per" } ],
        }))
        .unwrap();
        assert_eq!(retry["created"], false);
        assert_eq!(retry["revision"], created["revision"]);
        let conflict = call(&lib, "create_team", json!({
            "teamID": id, "name": "Other", "sport": "football", "primaryColor": "#000000", "roster": [],
        }));
        assert_eq!(code(conflict), "team_already_exists");

        let list = call(&lib, "list_teams", json!({ "query": "VÅL" })).unwrap();
        assert_eq!(list["count"], 1);
        assert_eq!(list["storage"], "local");
        assert_eq!(list["teamCreationEnabled"], true);
        assert_eq!(list["teams"][0]["goalkeeperColor"]["g"], 0.5);
        assert!(list["teams"][0].get("secondaryColor").is_none());
        let none = call(&lib, "list_teams", json!({ "sport": "handball" })).unwrap();
        assert_eq!(none["count"], 0);

        let got = call(&lib, "get_team", json!({ "teamID": id })).unwrap();
        assert_eq!(got["roster"][1], json!({ "number": 9, "playerName": "Ola", "hasLinkedFace": false }));
        assert_eq!(got["staff"][0], json!({ "name": "Kari", "role": "Head coach" }));
        let revision = got["revision"].as_str().unwrap().to_string();

        let updated = call(&lib, "update_team", json!({
            "teamID": id, "expectedRevision": revision,
            "upsertPlayers": [ { "number": 9, "playerName": "Ola Nordmann" }, { "number": 10, "playerName": "New" } ],
            "removeNumbers": [1],
            "upsertStaff": [ { "name": "per", "role": "Physio" } ],
            "removeStaff": ["Kari"],
            "goalkeeperColor": null,
        }))
        .unwrap();
        assert_eq!(updated["updated"], true);
        assert_eq!(updated["changes"]["playersAdded"], 1);
        assert_eq!(updated["changes"]["playersUpdated"], 1);
        assert_eq!(updated["changes"]["playersRemoved"], 1);
        assert_eq!(updated["changes"]["staffUpdated"], 1);
        assert_eq!(updated["changes"]["staffRemoved"], 1);
        assert_eq!(updated["staffCount"], 1);
        let stale = call(&lib, "update_team", json!({ "teamID": id, "expectedRevision": revision, "name": "X" }));
        assert_eq!(code(stale), "stale_team_revision");
        let got = call(&lib, "get_team", json!({ "teamID": id })).unwrap();
        assert!(got.get("goalkeeperColor").is_none());
        assert_eq!(got["staff"][0], json!({ "name": "per", "role": "Physio" }));
        let _ = std::fs::remove_dir_all(&lib.scope.root);
    }

    #[test]
    fn update_preserves_face_links_and_unknown_keys() {
        let lib = library("links", WRITER);
        let id = "0C8B3C64-2D5A-4C59-9E5E-1C6B5E2B1A11";
        let file = json!({
            "id": id, "name": "Brann", "sport": "football", "futureKey": 7,
            "primaryColor": { "r": 1, "g": 0, "b": 0 },
            "roster": [ { "id": "4B02CB30-AA45-4FB6-AAB5-C7976FECEB57", "number": 9, "playerName": "Bard Finne",
                          "knownPersonID": "AF0432BA-E616-49E3-AE6F-1EF5A0CA4FF1" } ],
            "createdAt": 800000000.5, "updatedAt": 800000000.5,
        });
        std::fs::create_dir_all(teams_dir(&lib.scope.root)).unwrap();
        std::fs::write(team_file_path(&lib.scope.root, id), serde_json::to_vec(&file).unwrap()).unwrap();
        let r = call(&lib, "update_team", json!({
            "teamID": id, "roster": [ { "number": 9, "playerName": "Bård Finne" } ],
        }))
        .unwrap();
        assert_eq!(r["changes"]["preservedFaceLinks"], 1);
        let raw: Value = serde_json::from_slice(
            &std::fs::read(team_file_path(&lib.scope.root, id)).unwrap(),
        )
        .unwrap();
        assert_eq!(raw["roster"][0]["knownPersonID"], "AF0432BA-E616-49E3-AE6F-1EF5A0CA4FF1");
        assert_eq!(raw["futureKey"], 7);
        assert_eq!(raw["createdAt"], 800000000.5);
        let _ = std::fs::remove_dir_all(&lib.scope.root);
    }

    #[test]
    fn validation_and_authorization_follow_swiftui() {
        let lib = library("gate", WRITER);
        let id = new_uuid();
        let bad = |args: Value| code(call(&lib, "create_team", args));
        assert_eq!(bad(json!({ "teamID": "nope", "name": "A", "sport": "football", "primaryColor": "#000000", "roster": [] })), "invalid_arguments");
        assert_eq!(bad(json!({ "teamID": id, "name": "A", "sport": "Football", "primaryColor": "#000000", "roster": [] })), "invalid_arguments");
        assert_eq!(bad(json!({ "teamID": id, "name": "A", "sport": "football", "primaryColor": "#000000",
            "roster": [ { "number": 1, "playerName": "X" }, { "number": 1, "playerName": "Y" } ] })), "invalid_arguments");
        assert_eq!(bad(json!({ "teamID": id, "name": "A", "sport": "football", "primaryColor": { "r": 2, "g": 0, "b": 0 }, "roster": [] })), "invalid_arguments");
        assert_eq!(bad(json!({ "teamID": id, "name": "A", "sport": "football", "primaryColor": "#000000", "roster": [], "extra": 1 })), "invalid_arguments");
        assert_eq!(code(call(&lib, "update_team", json!({ "teamID": id, "roster": [], "removeNumbers": [1] }))), "invalid_arguments");
        assert_eq!(code(call(&lib, "update_team", json!({ "teamID": id }))), "invalid_arguments");
        assert_eq!(code(call(&lib, "update_team", json!({ "teamID": id, "name": "B" }))), "team_not_found");

        let reader = library("gate_ro", McpAuthorization { configured: true, is_enabled: true, allows_team_creation: false });
        assert_eq!(code(call(&reader, "update_team", json!({ "teamID": id, "name": "B" }))), "team_creation_disabled");
        assert_eq!(call(&reader, "list_teams", json!({})).unwrap()["teamCreationEnabled"], false);
        let off = library("gate_off", McpAuthorization { configured: true, is_enabled: false, allows_team_creation: false });
        assert_eq!(code(call(&off, "list_teams", json!({}))), "disabled");
        let unconfigured = library("gate_none", McpAuthorization::default());
        assert!(call(&unconfigured, "list_teams", json!({})).is_ok());
        assert_eq!(code(call(&unconfigured, "create_team", json!({}))), "team_creation_disabled");
        let cloud = McpTeamLibrary {
            scope: TeamLibraryScope { root: lib.scope.root.clone(), storage: "icloud" },
            auth: WRITER,
        };
        assert_eq!(code(call(&cloud, "create_team", json!({ "teamID": id, "name": "A", "sport": "football", "primaryColor": "#000000", "roster": [] }))), "cloud_library_unavailable");
        for l in [lib, reader, off, unconfigured] {
            let _ = std::fs::remove_dir_all(&l.scope.root);
        }
    }
    /// SwiftUI `MCPServerCoreTests.teamCategoryRoundTrip` (PR #189).
    #[test]
    fn team_category_round_trip() {
        let lib = library("category", WRITER);
        let id = new_uuid();
        let file = team_file_path(&lib.scope.root, &id);
        let saved = || -> Team { serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap() };

        // The schemas offer the category on both write tools.
        let defs = tool_definitions();
        let props = |name: &str| {
            defs.iter().find(|d| d["name"] == name).unwrap()["inputSchema"]["properties"].clone()
        };
        assert_eq!(props("create_team")["category"]["enum"], json!(["women", "men", "mixed", "unspecified"]));
        assert_eq!(props("update_team")["category"]["enum"], json!(["women", "men", "mixed", "unspecified", null]));
        assert_eq!(props("update_team")["category"]["type"], json!(["string", "null"]));

        // Create with a category.
        let mut args = json!({
            "teamID": id, "name": "Norge", "sport": "handball", "primaryColor": "#BA0C2F",
            "roster": [ { "number": 7, "playerName": "Ada" } ], "category": "women",
        });
        let created = call(&lib, "create_team", args.clone()).unwrap();
        assert_eq!(created["category"], "women");
        assert_eq!(saved().category, Some(TeamCategory::Women));
        // A retry with the same content is idempotent; a different category is a different team.
        assert_eq!(call(&lib, "create_team", args.clone()).unwrap()["created"], false);
        args["category"] = json!("men");
        assert_eq!(code(call(&lib, "create_team", args)), "team_already_exists");

        // Read tools return it.
        let listed = call(&lib, "list_teams", json!({})).unwrap();
        assert_eq!(listed["teams"][0]["category"], "women");
        assert_eq!(call(&lib, "get_team", json!({ "teamID": id })).unwrap()["category"], "women");

        // Updating something else leaves the category alone.
        call(&lib, "update_team", json!({ "teamID": id, "name": "Norway" })).unwrap();
        assert_eq!(saved().name, "Norway");
        assert_eq!(saved().category, Some(TeamCategory::Women));

        // Update the category.
        let updated = call(&lib, "update_team", json!({ "teamID": id, "category": "mixed" })).unwrap();
        assert_eq!(updated["category"], "mixed");
        assert_eq!(saved().category, Some(TeamCategory::Mixed));

        // Clear it, with "unspecified" and with null.
        call(&lib, "update_team", json!({ "teamID": id, "category": "unspecified" })).unwrap();
        assert_eq!(saved().category, None);
        assert_eq!(call(&lib, "get_team", json!({ "teamID": id })).unwrap()["category"], "unspecified");
        assert!(!String::from_utf8(std::fs::read(&file).unwrap()).unwrap().contains("category"));
        call(&lib, "update_team", json!({ "teamID": id, "category": "men" })).unwrap();
        assert_eq!(saved().category, Some(TeamCategory::Men));
        call(&lib, "update_team", json!({ "teamID": id, "category": null })).unwrap();
        assert_eq!(saved().category, None);

        // Unknown values are rejected on both tools, and nothing changes.
        let before = std::fs::read(&file).unwrap();
        assert_eq!(code(call(&lib, "update_team", json!({ "teamID": id, "category": "Kvinner" }))), "invalid_arguments");
        assert_eq!(code(call(&lib, "update_team", json!({ "teamID": id, "category": 1 }))), "invalid_arguments");
        let other = new_uuid();
        let mut invalid = json!({ "teamID": other, "name": "A", "sport": "football", "primaryColor": "#000000", "roster": [], "category": "ladies" });
        assert_eq!(code(call(&lib, "create_team", invalid.clone())), "invalid_arguments");
        invalid["category"] = Value::Null;
        assert_eq!(code(call(&lib, "create_team", invalid)), "invalid_arguments");
        assert_eq!(std::fs::read(&file).unwrap(), before);
        let _ = std::fs::remove_dir_all(&lib.scope.root);
    }
}
