//! Teams library storage in SwiftUI's format and location (SwiftUI `RosterStore`), plus the
//! `TeamLibraryBundle` share format.
//!
//! Layout under the library root ([`library_root`] = `SharedLibrary::Teams.dir()`, i.e.
//! `~/Library/Application Support/Aagedal Photo Agent/Teams` or the iCloud container when
//! SwiftUI's `teams.iCloudEnabled` is on):
//! - `teams/<UUID>.json` — one [`Team`] per file, pretty-printed with sorted keys, written
//!   atomically (exactly SwiftUI's `JSONEncoder` output shape; unknown keys preserved).
//! - `teams/<UUID>.deleted` — tombstone `{"deletedAt": <reference seconds>, "id": <UUID>}`,
//!   kept 30 days; a `.json` with a tombstone is removed on load.
//! - `.<name>.json.icloud` — an evicted iCloud file: counted as "not downloaded", never
//!   overwritten.
//!
//! The legacy Rust `teams.json` (in the old Rust config dir) is migrated once into the library
//! and renamed `teams.json.migrated`. This module depends only on `teams.rs` and `app_paths.rs`
//! so the MCP binary can include it.

use crate::teams::{
    KitColor, Team, TeamMember, TeamSport, TeamStore, apple_date_serde, ids_match, is_uuid,
    new_uuid, sanitized_tagging_key, uuid_for_legacy_id,
};
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// SwiftUI's Teams library root for this machine (local or iCloud per `teams.iCloudEnabled`).
pub fn library_root() -> PathBuf {
    crate::app_paths::SharedLibrary::Teams.dir()
}

/// The legacy Rust config dir (`templates::app_config_dir()`, which the MCP binary doesn't
/// include). Only read as a one-time migration source. It follows
/// `AAGEDAL_PHOTO_AGENT_DATA_DIR` like every other Rust settings file (`<dir>/rust-state`), so
/// tests and smoke runs never migrate (and rename) a real user's `teams.json`.
pub fn legacy_rust_config_dir() -> PathBuf {
    crate::app_paths::rust_state_dir()
}

pub const TEAMS_DIR_NAME: &str = "teams";
pub const LEGACY_FILE_NAME: &str = "teams.json";
pub const TOMBSTONE_RETENTION_DAYS: i64 = 30;
/// SwiftUI `TeamLibraryBundle.currentSchemaVersion`.
pub const BUNDLE_SCHEMA_VERSION: i64 = 1;

pub fn teams_dir(root: &Path) -> PathBuf {
    root.join(TEAMS_DIR_NAME)
}

/// SwiftUI names team files by `UUID.uuidString`; only UUID ids can be stored.
pub fn is_storable_team_id(id: &str) -> bool {
    is_uuid(id)
}

fn canonical_id(id: &str) -> String {
    id.to_ascii_uppercase()
}

pub fn team_file_path(root: &Path, id: &str) -> PathBuf {
    teams_dir(root).join(format!("{}.json", canonical_id(id)))
}

pub fn tombstone_path(root: &Path, id: &str) -> PathBuf {
    teams_dir(root).join(format!("{}.deleted", canonical_id(id)))
}

/// SwiftUI `TeamTombstone` (default `JSONEncoder`: reference-seconds date).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Tombstone {
    id: String,
    #[serde(rename = "deletedAt", with = "apple_date_serde")]
    deleted_at: Option<DateTime<Utc>>,
}

// -----------------------------------------------------------------------------
// Baselines: what each team looked like when this process last loaded/saved it.
// -----------------------------------------------------------------------------

fn baselines() -> &'static Mutex<HashMap<(PathBuf, String), u64>> {
    static B: OnceLock<Mutex<HashMap<(PathBuf, String), u64>>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Content hash ignoring `updated_at`, so a save only rewrites teams that really changed.
fn content_hash(team: &Team) -> u64 {
    // `apple_date_serde` writes a missing date as "now", so pin both dates to a constant
    // (`updated_at` never counts as a change; a missing `created_at` is stamped on write).
    let mut t = team.clone();
    t.updated_at = Some(DateTime::<Utc>::UNIX_EPOCH);
    t.created_at.get_or_insert(DateTime::<Utc>::UNIX_EPOCH);
    let json = serde_json::to_string(&t).unwrap_or_default();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    json.hash(&mut h);
    h.finish()
}

fn set_baseline(root: &Path, team: &Team) {
    if let Ok(mut map) = baselines().lock() {
        map.insert((root.to_path_buf(), team.id.clone()), content_hash(team));
    }
}

fn baseline_matches(root: &Path, team: &Team) -> bool {
    baselines()
        .lock()
        .ok()
        .and_then(|map| map.get(&(root.to_path_buf(), team.id.clone())).copied())
        == Some(content_hash(team))
}

fn clear_baseline(root: &Path, id: &str) {
    if let Ok(mut map) = baselines().lock() {
        map.remove(&(root.to_path_buf(), id.to_string()));
    }
}

// -----------------------------------------------------------------------------
// Low-level file IO
// -----------------------------------------------------------------------------

/// Atomic write: temp file in the same directory, then rename over the target.
pub fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or_else(|| anyhow!("path has no parent"))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("team");
    let tmp = dir.join(format!(
        ".{name}.tmp_{}_{}",
        std::process::id(),
        tmp_counter()
    ));
    std::fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("rename into {}", path.display()));
    }
    Ok(())
}

fn tmp_counter() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static C: AtomicU64 = AtomicU64::new(0);
    C.fetch_add(1, Ordering::Relaxed)
}

/// SwiftUI's `JSONEncoder` with `[.prettyPrinted, .sortedKeys]`: going through `Value` (a
/// `BTreeMap`) sorts the keys.
pub fn encode_team(team: &Team) -> Result<Vec<u8>> {
    Ok(crate::swift_json::encode_pretty_sorted(team)?)
}

/// `"sha256:" + hex(file bytes)` — the MCP `revision` of a team file.
pub fn revision_for_bytes(bytes: &[u8]) -> String {
    let digest = sha256(bytes);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// Read one team file: the normalized team plus its revision.
#[allow(dead_code)] // Used by the MCP helper binary and tests.
pub fn read_team_file(root: &Path, id: &str) -> Option<(Team, String)> {
    if !is_storable_team_id(id) {
        return None;
    }
    let bytes = std::fs::read(team_file_path(root, id)).ok()?;
    let mut team: Team = serde_json::from_slice(&bytes).ok()?;
    if !team.id.eq_ignore_ascii_case(id) {
        return None;
    }
    team.normalize_loaded();
    Some((team, revision_for_bytes(&bytes)))
}

/// Write (create or replace) a team file atomically and return its new revision.
pub fn write_team_file(root: &Path, team: &Team) -> Result<String> {
    if !is_storable_team_id(&team.id) {
        return Err(anyhow!("team id '{}' cannot be stored", team.id));
    }
    let bytes = encode_team(team)?;
    atomic_write_file(&team_file_path(root, &team.id), &bytes)?;
    set_baseline(root, team);
    Ok(revision_for_bytes(&bytes))
}

/// Publish a new team file without ever overwriting an existing one (SwiftUI `linkat`).
/// Returns `Ok(false)` when a file for this id already exists.
pub fn create_team_file_no_overwrite(root: &Path, team: &Team) -> Result<bool> {
    if !is_storable_team_id(&team.id) {
        return Err(anyhow!("team id '{}' cannot be stored", team.id));
    }
    let dir = teams_dir(root);
    std::fs::create_dir_all(&dir)?;
    let target = team_file_path(root, &team.id);
    let tmp = dir.join(format!(
        ".{}.json.new_{}_{}",
        canonical_id(&team.id),
        std::process::id(),
        tmp_counter()
    ));
    std::fs::write(&tmp, encode_team(team)?)?;
    let linked = std::fs::hard_link(&tmp, &target);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => {
            set_baseline(root, team);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub fn is_tombstoned(root: &Path, id: &str) -> bool {
    tombstone_path(root, id).exists()
}

/// Delete a team: write the tombstone, verify it, then remove the record (SwiftUI order).
pub fn delete_team_file(root: &Path, id: &str) -> Result<()> {
    if !is_storable_team_id(id) {
        return Ok(());
    }
    let marker = Tombstone {
        id: canonical_id(id),
        deleted_at: Some(Utc::now()),
    };
    let path = tombstone_path(root, id);
    atomic_write_file(&path, &serde_json::to_vec(&marker)?)?;
    let verified = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Tombstone>(&b).ok())
        .is_some_and(|t| t.id.eq_ignore_ascii_case(id));
    if !verified {
        return Err(anyhow!("could not verify the deletion marker for team {id}"));
    }
    let record = team_file_path(root, id);
    if record.exists() {
        std::fs::remove_file(&record)?;
    }
    clear_baseline(root, id);
    Ok(())
}

// -----------------------------------------------------------------------------
// Library load / save
// -----------------------------------------------------------------------------

/// Result of reading the `teams/` directory.
#[derive(Debug, Default)]
pub struct LibraryScan {
    pub teams: Vec<Team>,
    /// Canonical (uppercase) ids with a live tombstone.
    pub tombstoned: HashSet<String>,
    /// iCloud placeholders (`.<UUID>.json.icloud`) not yet downloaded.
    pub undownloaded: usize,
}

/// Read every team file with SwiftUI's load rules: tombstones older than 30 days are pruned,
/// records with a live tombstone are removed, non-UUID names and files whose id differs from
/// their name are ignored, a corrupt file is copied to `<file>.corrupt.<ISO8601>`; teams sort
/// by name, case-insensitive.
pub fn scan_library(root: &Path) -> LibraryScan {
    let dir = teams_dir(root);
    let mut scan = LibraryScan::default();
    let Ok(read) = std::fs::read_dir(&dir) else {
        return scan;
    };
    let mut entries: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
    entries.sort();
    let now = Utc::now();
    let retention = chrono::Duration::days(TOMBSTONE_RETENTION_DAYS);
    for path in &entries {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        if name.starts_with('.') && name.ends_with(".json.icloud") {
            scan.undownloaded += 1;
        }
    }
    for path in entries.iter().filter(|p| p.extension().is_some_and(|e| e == "deleted")) {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        match std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Tombstone>(&b).ok())
        {
            Some(t) if t.deleted_at.is_some_and(|d| now - d >= retention) => {
                let _ = std::fs::remove_file(path);
            }
            Some(t) => {
                scan.tombstoned.insert(canonical_id(&t.id));
            }
            None if is_uuid(stem) => {
                scan.tombstoned.insert(canonical_id(stem));
            }
            None => {}
        }
    }
    for path in entries.iter().filter(|p| p.extension().is_some_and(|e| e == "json")) {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_uuid(stem) {
            continue;
        }
        if scan.tombstoned.contains(&canonical_id(stem)) {
            let _ = std::fs::remove_file(path);
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        match serde_json::from_slice::<Team>(&bytes) {
            Ok(mut team) => {
                if !team.id.eq_ignore_ascii_case(stem) {
                    continue;
                }
                team.normalize_loaded();
                scan.teams.push(team);
            }
            Err(_) => {
                let stamp = now
                    .to_rfc3339_opts(SecondsFormat::Secs, true)
                    .replace(':', "-");
                let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or(stem);
                let backup = path.with_file_name(format!("{file_name}.corrupt.{stamp}"));
                let _ = std::fs::write(backup, &bytes);
            }
        }
    }
    scan.teams
        .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    scan
}

/// The Rust-only demo teams that older builds showed before anything was saved. A legacy
/// `teams.json` that still holds them untouched does not import them into the shared library.
const LEGACY_DEMO_IDS: [&str; 2] = ["norway-mens", "editorial-press"];

/// One-time migration of the legacy Rust `teams.json` (snake_case) into the SwiftUI library.
/// Teams already present (same migrated UUID, or same name and sport) are skipped, as are the
/// untouched legacy demo teams. Rust's global "active" flags have no SwiftUI equivalent and are
/// dropped (folder match setups replace them). Returns the number of teams written.
pub fn migrate_legacy_store(root: &Path, legacy_dir: &Path) -> Result<usize> {
    let legacy = legacy_dir.join(LEGACY_FILE_NAME);
    if !legacy.exists() {
        return Ok(0);
    }
    let text = std::fs::read_to_string(&legacy)?;
    let store: LegacyStore = serde_json::from_str(&text)
        .with_context(|| format!("parse legacy {}", legacy.display()))?;
    let existing = scan_library(root);
    let mut written = 0;
    let mut known: Vec<Team> = existing.teams;
    for legacy_team in store.teams {
        if LEGACY_DEMO_IDS.contains(&legacy_team.id.as_str()) && legacy_team.is_untouched_demo() {
            continue;
        }
        let team = legacy_team.into_team();
        if existing.tombstoned.contains(&canonical_id(&team.id))
            || matching_existing_team(&team, &known).is_some()
        {
            continue;
        }
        write_team_file(root, &team)?;
        known.push(team);
        written += 1;
    }
    std::fs::rename(&legacy, legacy_dir.join(format!("{LEGACY_FILE_NAME}.migrated")))?;
    Ok(written)
}

/// Load the library rooted at `root`, migrating the legacy Rust `teams.json` once.
pub fn load_team_store_from(root: &Path) -> TeamStore {
    load_team_store_with_legacy(root, Some(&legacy_rust_config_dir()))
}

/// Load the library; `legacy_dir` (the old Rust config dir) is migrated when given.
pub fn load_team_store_with_legacy(root: &Path, legacy_dir: Option<&Path>) -> TeamStore {
    if let Some(dir) = legacy_dir
        && let Err(e) = migrate_legacy_store(root, dir)
    {
        eprintln!("Teams library migration failed: {e}");
    }
    let scan = scan_library(root);
    for team in &scan.teams {
        set_baseline(root, team);
    }
    TeamStore {
        teams: scan.teams,
        active_team_ids: Vec::new(),
        deleted_ids: Vec::new(),
        tombstoned_ids: scan.tombstoned,
    }
}

/// Persist `store` under `root`: tombstones for `deleted_ids` and changed teams (stamped
/// `updated_at`). Unchanged teams are not rewritten.
pub fn save_team_store_to(root: &Path, store: &TeamStore) -> Result<()> {
    std::fs::create_dir_all(teams_dir(root))?;
    // The MCP helpers (SwiftUI's and ours) write team files under this folder reservation.
    // A busy library fails the save; the changes stay in memory and the next save retries.
    let _reservation = crate::reservation_lock::acquire_folder_waiting(
        &teams_dir(root),
        std::time::Duration::from_secs(2),
    )?;
    for id in &store.deleted_ids {
        if store.teams.iter().any(|t| ids_match(&t.id, id)) || !is_uuid(id) {
            continue;
        }
        if !is_tombstoned(root, id) || team_file_path(root, id).exists() {
            delete_team_file(root, id)?;
        }
    }
    let mut first_err = None;
    for team in &store.teams {
        if baseline_matches(root, team) {
            continue;
        }
        if !is_storable_team_id(&team.id) {
            eprintln!("Team '{}' has a non-UUID id {}; not saved", team.name, team.id);
            continue;
        }
        if is_tombstoned(root, &team.id) {
            eprintln!(
                "Team '{}' was deleted on disk; not resurrecting id {}",
                team.name, team.id
            );
            continue;
        }
        let mut stamped = team.clone();
        stamped.updated_at = Some(Utc::now());
        if stamped.created_at.is_none() {
            stamped.created_at = stamped.updated_at;
        }
        if let Err(e) = write_team_file(root, &stamped) {
            first_err.get_or_insert(e);
        } else {
            // Baseline on the in-memory content so the next save skips it.
            set_baseline(root, team);
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

// -----------------------------------------------------------------------------
// Legacy Rust (snake_case) team format — migration and old bundles only.
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LegacyMember {
    number: String,
    name: String,
    role: String,
    code: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LegacyTeam {
    id: String,
    name: String,
    short_code: String,
    category: String,
    organization: String,
    default_keywords: Vec<String>,
    kit_color_hex: Option<u32>,
    members: Vec<LegacyMember>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LegacyStore {
    teams: Vec<LegacyTeam>,
}

impl LegacyTeam {
    fn is_untouched_demo(&self) -> bool {
        matches!(
            (self.id.as_str(), self.name.as_str(), self.members.len()),
            ("norway-mens", "Norway National Team", 6) | ("editorial-press", "Editorial & Event VIPs", 2)
        )
    }

    fn into_team(self) -> Team {
        let id = uuid_for_legacy_id(&self.id);
        let now = Utc::now();
        let mut team = Team {
            id: id.clone(),
            name: self.name.trim().to_string(),
            primary_color: self
                .kit_color_hex
                .map(KitColor::from_hex)
                .unwrap_or_else(|| KitColor::from_hex(0x2563eb)),
            sport: TeamSport::from_category(&self.category),
            tagging_key: sanitized_tagging_key(&self.short_code),
            short_code: self.short_code.trim().to_ascii_uppercase(),
            sport_label: self.category.trim().to_string(),
            organization: self.organization.trim().to_string(),
            default_keywords: self.default_keywords,
            created_at: Some(now),
            updated_at: Some(now),
            ..Default::default()
        };
        team.members = self
            .members
            .into_iter()
            .map(|m| TeamMember {
                // Stable per (team, number, name) so a re-run maps to the same member.
                id: uuid_for_legacy_id(&format!("{}#{}#{}", self.id, m.number.trim(), m.name.trim())),
                number: m.number.trim().to_string(),
                name: m.name.trim().to_string(),
                role: m.role.trim().to_string(),
                code: m.code.trim().to_string(),
                ..Default::default()
            })
            .collect();
        team.normalize_loaded();
        crate::teams::sort_roster(&mut team.members);
        team
    }
}

// -----------------------------------------------------------------------------
// SwiftUI TeamLibraryBundle share format
// -----------------------------------------------------------------------------

/// Strip Known People links and normalise roster order for portable sharing
/// (SwiftUI `sanitizedForSharing`): sport becomes the effective sport, the tagging key is
/// sanitised, and keys SwiftUI's `Team` doesn't model are dropped.
pub fn sanitized_for_sharing(team: &Team) -> Team {
    let mut t = team.clone();
    for m in &mut t.members {
        m.known_person_id = None;
        m.extra.clear();
    }
    t.members.sort_by(|a, b| {
        a.number_value()
            .cmp(&b.number_value())
            .then_with(|| a.name.cmp(&b.name))
    });
    t.sport = Some(t.effective_sport());
    t.tagging_key = t.effective_tagging_key();
    t.extra.clear();
    t
}

/// ISO 8601 without fractional seconds — what Foundation's `.iso8601` strategy writes/reads.
fn iso_date(d: DateTime<Utc>) -> Value {
    Value::String(d.to_rfc3339_opts(SecondsFormat::Secs, true))
}

/// Encode teams as a SwiftUI `TeamLibraryBundle`: `{"exportedAt", "schemaVersion": 1,
/// "teams": […]}`, ISO 8601 dates, sorted keys, teams sorted by name, links stripped.
pub fn export_bundle_json(teams: &[Team], exported_at: DateTime<Utc>) -> Result<String> {
    let mut sorted: Vec<Team> = teams.iter().map(sanitized_for_sharing).collect();
    sorted.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let now = Utc::now();
    let mut team_values = Vec::with_capacity(sorted.len());
    for team in &sorted {
        let mut v = serde_json::to_value(team)?;
        if let Some(obj) = v.as_object_mut() {
            obj.insert("createdAt".into(), iso_date(team.created_at.unwrap_or(now)));
            obj.insert("updatedAt".into(), iso_date(team.updated_at.unwrap_or(now)));
            obj.insert("id".into(), Value::String(uuid_for_legacy_id(&team.id)));
        }
        team_values.push(v);
    }
    let bundle = serde_json::json!({
        "schemaVersion": BUNDLE_SCHEMA_VERSION,
        "exportedAt": iso_date(exported_at),
        "teams": team_values,
    });
    Ok(serde_json::to_string_pretty(&bundle)?)
}

/// The exact SwiftUI error texts for bundle decoding.
pub const BUNDLE_INVALID: &str = "The selected file is not a valid Photo Agent teams export.";
pub const BUNDLE_EMPTY: &str = "The selected file does not contain any teams.";

pub fn bundle_newer_version_message(version: i64) -> String {
    crate::tr!(
        "This teams file uses a newer format (version %lld) than this version of Photo Agent supports.",
        version
    )
}

fn looks_swift_team(v: &Value) -> bool {
    v.get("primaryColor").is_some() || v.get("roster").is_some()
}

fn looks_legacy_rust_team(v: &Value) -> bool {
    v.is_object()
        && (v.get("members").is_some() || v.get("kit_color_hex").is_some() || v.get("short_code").is_some())
}

fn swift_teams_from(value: Value) -> Result<Vec<Team>> {
    let mut teams: Vec<Team> = serde_json::from_value(value).map_err(|_| anyhow!(crate::l10n::tr(BUNDLE_INVALID)))?;
    for t in &mut teams {
        if !is_uuid(&t.id) {
            return Err(anyhow!(crate::l10n::tr(BUNDLE_INVALID)));
        }
        t.normalize_loaded();
    }
    Ok(teams)
}

fn legacy_teams_from(value: Value) -> Result<Vec<Team>> {
    let teams: Vec<LegacyTeam> = serde_json::from_value(value).map_err(|_| anyhow!(crate::l10n::tr(BUNDLE_INVALID)))?;
    Ok(teams.into_iter().map(LegacyTeam::into_team).collect())
}

/// Decode a bundle in any supported shape (SwiftUI `decodeTeams`): a `TeamLibraryBundle`, a
/// bare team array, or a single team — ISO 8601 or Foundation reference-second dates. Older
/// Rust snake_case bundles/arrays/teams are also read. Teams come back sanitised for sharing
/// and deduplicated by id (newest `updated_at` wins).
pub fn decode_bundle_teams(json: &str) -> Result<Vec<Team>> {
    let text = json.strip_prefix('\u{feff}').unwrap_or(json);
    let value: Value = serde_json::from_str(text).map_err(|_| anyhow!(crate::l10n::tr(BUNDLE_INVALID)))?;
    let teams: Vec<Team> = if let Some(version) = value.get("schemaVersion").and_then(Value::as_i64) {
        if version > BUNDLE_SCHEMA_VERSION {
            return Err(anyhow!(bundle_newer_version_message(version)));
        }
        swift_teams_from(value.get("teams").cloned().unwrap_or(Value::Null))?
    } else if let Some(version) = value.get("schema_version").and_then(Value::as_i64) {
        if version > BUNDLE_SCHEMA_VERSION {
            return Err(anyhow!(bundle_newer_version_message(version)));
        }
        legacy_teams_from(value.get("teams").cloned().unwrap_or(Value::Null))?
    } else if let Some(arr) = value.as_array() {
        match arr.first() {
            Some(first) if looks_swift_team(first) => swift_teams_from(value)?,
            Some(first) if looks_legacy_rust_team(first) => legacy_teams_from(value)?,
            Some(_) => return Err(anyhow!(crate::l10n::tr(BUNDLE_INVALID))),
            None => Vec::new(),
        }
    } else if looks_swift_team(&value) {
        swift_teams_from(Value::Array(vec![value]))?
    } else if looks_legacy_rust_team(&value) {
        legacy_teams_from(Value::Array(vec![value]))?
    } else if value.get("teams").is_some_and(Value::is_array) {
        legacy_teams_from(value.get("teams").cloned().unwrap_or(Value::Null))?
    } else {
        return Err(anyhow!(crate::l10n::tr(BUNDLE_INVALID)));
    };
    let teams: Vec<Team> = deduplicated(teams.iter().map(sanitized_for_sharing).collect());
    if teams.is_empty() {
        return Err(anyhow!(crate::l10n::tr(BUNDLE_EMPTY)));
    }
    Ok(teams)
}

/// Deduplicate by id, keeping the newest `updated_at` (SwiftUI `deduplicated`).
pub fn deduplicated(teams: Vec<Team>) -> Vec<Team> {
    let mut order: Vec<String> = Vec::new();
    let mut by_id: HashMap<String, Team> = HashMap::new();
    for team in teams {
        let key = canonical_id(&team.id);
        match by_id.get(&key) {
            Some(existing) => {
                if team.updated_at >= existing.updated_at {
                    by_id.insert(key, team);
                }
            }
            None => {
                order.push(key.clone());
                by_id.insert(key, team);
            }
        }
    }
    order.into_iter().filter_map(|id| by_id.remove(&id)).collect()
}

/// Import conflict strategies (SwiftUI `TeamLibraryBundle.ImportConflictStrategy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportConflictStrategy {
    #[default]
    UpdateExistingPreservingFaces,
    SkipExisting,
    #[allow(dead_code)] // Offered by the Teams import sheet (S14), with ALL and title.
    ImportAsNewCopies,
}

#[allow(dead_code)] // For the Teams import sheet (S14).
impl ImportConflictStrategy {
    pub const ALL: [ImportConflictStrategy; 3] = [
        ImportConflictStrategy::UpdateExistingPreservingFaces,
        ImportConflictStrategy::SkipExisting,
        ImportConflictStrategy::ImportAsNewCopies,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::UpdateExistingPreservingFaces => "Update existing (keep face links)",
            Self::SkipExisting => "Skip existing teams",
            Self::ImportAsNewCopies => "Import as new copies",
        }
    }
}

/// An existing team matching `incoming` by id, or by trimmed case-insensitive name **and** the
/// same effective sport and a compatible category (SwiftUI `matchingExistingTeam`).
pub fn matching_existing_team<'a>(incoming: &Team, existing: &'a [Team]) -> Option<&'a Team> {
    if let Some(exact) = existing.iter().find(|t| ids_match(&t.id, &incoming.id)) {
        return Some(exact);
    }
    let name = incoming.name.trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    existing.iter().find(|t| {
        t.effective_sport() == incoming.effective_sport()
            // "Norge" women and "Norge" men are different teams; unset matches either.
            && (t.category.is_none() || incoming.category.is_none() || t.category == incoming.category)
            && t.name.trim().to_lowercase() == name
    })
}

/// The team records to upsert for `strategy` (SwiftUI `prepareImport`).
pub fn prepare_import(
    incoming: &[Team],
    existing: &[Team],
    strategy: ImportConflictStrategy,
    now: DateTime<Utc>,
) -> Vec<Team> {
    let mut working: Vec<Team> = existing.to_vec();
    let mut out: Vec<Team> = Vec::new();
    for raw in incoming {
        let clean = sanitized_for_sharing(raw);
        let matched = matching_existing_team(&clean, &working).cloned();
        match strategy {
            ImportConflictStrategy::SkipExisting => {
                if matched.is_some() {
                    continue;
                }
                let mut ready = clean;
                ready.updated_at = Some(now);
                working.push(ready.clone());
                out.push(ready);
            }
            ImportConflictStrategy::UpdateExistingPreservingFaces => {
                if let Some(m) = matched {
                    let mut updated = clean.clone();
                    updated.id = m.id.clone();
                    updated.members =
                        crate::teams::preserving_face_links(&clean.members, &m.members);
                    updated.tagging_key = clean.effective_tagging_key().or(m.effective_tagging_key());
                    updated.category = clean.category.or(m.category);
                    if clean.staff.is_empty() {
                        updated.staff = m.staff.clone();
                    }
                    if updated.emblem.is_none() {
                        updated.emblem = m.emblem.clone();
                    }
                    if updated.short_code.trim().is_empty() {
                        updated.short_code = m.short_code.clone();
                    }
                    if updated.organization.trim().is_empty() {
                        updated.organization = m.organization.clone();
                    }
                    if updated.default_keywords.is_empty() {
                        updated.default_keywords = m.default_keywords.clone();
                    }
                    updated.created_at = m.created_at;
                    updated.updated_at = Some(now);
                    if let Some(i) = out.iter().position(|t| t.id == m.id) {
                        out[i] = updated.clone();
                    } else {
                        out.push(updated.clone());
                    }
                    if let Some(i) = working.iter().position(|t| t.id == m.id) {
                        working[i] = updated;
                    }
                } else {
                    let mut ready = clean;
                    ready.updated_at = Some(now);
                    working.push(ready.clone());
                    out.push(ready);
                }
            }
            ImportConflictStrategy::ImportAsNewCopies => {
                let mut ready = clean;
                if matched.is_some() {
                    ready.id = new_uuid();
                    for m in &mut ready.members {
                        m.id = new_uuid();
                        m.known_person_id = None;
                    }
                    ready.created_at = Some(now);
                }
                ready.updated_at = Some(now);
                working.push(ready.clone());
                out.push(ready);
            }
        }
    }
    out
}

// -----------------------------------------------------------------------------
// Minimal SHA-256 (FIPS 180-4): MCP team revisions; no crypto dependency.
// -----------------------------------------------------------------------------

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::TeamStaffMember;

    fn tmp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "apa_team_storage_{tag}_{}_{}",
            std::process::id(),
            tmp_counter()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            revision_for_bytes(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            revision_for_bytes(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    /// A team file exactly as SwiftUI's `RosterStore` writes it.
    pub(super) const SWIFT_TEAM: &str = r#"{
  "createdAt" : 806014692.016883,
  "futureKey" : { "nested" : [1, 2] },
  "goalkeeperColor" : { "b" : 0.25882354378700256, "g" : 0.9372549057006836, "r" : 0.992156982421875 },
  "id" : "7FE3DB33-9A3F-4165-B84C-ACC82FE082BE",
  "name" : "Vålerenga",
  "primaryColor" : { "b" : 0.8999999761581421, "g" : 0.39999979734420776, "r" : 0.19999994337558746 },
  "roster" : [
    { "id" : "4B02CB30-AA45-4FB6-AAB5-C7976FECEB57", "number" : 1, "playerName" : "Yehvann Diouf",
      "knownPersonID" : "0C8B3C64-2D5A-4C59-9E5E-1C6B5E2B1A11", "playerExtra" : true }
  ],
  "sport" : "football",
  "staff" : [ { "id" : "AF0432BA-E616-49E3-AE6F-1EF5A0CA4FF1", "name" : "Kari", "role" : "Head coach" } ],
  "taggingKey" : "vif",
  "updatedAt" : 819735767.798521
}"#;

    #[test]
    fn swift_team_file_round_trips_with_unknown_keys_and_exact_colours() {
        let team: Team = serde_json::from_str(SWIFT_TEAM).unwrap();
        assert_eq!(team.sport, Some(TeamSport::Football));
        assert_eq!(team.members[0].number, "1");
        assert_eq!(team.members[0].name, "Yehvann Diouf");
        assert_eq!(
            team.members[0].known_person_id.as_deref(),
            Some("0C8B3C64-2D5A-4C59-9E5E-1C6B5E2B1A11")
        );
        assert_eq!(team.staff[0].role, "Head coach");
        assert_eq!(team.primary_color.r, 0.19999994337558746);
        let bytes = encode_team(&team).unwrap();
        let back: Value = serde_json::from_slice(&bytes).unwrap();
        let orig: Value = serde_json::from_str(SWIFT_TEAM).unwrap();
        assert_eq!(back, orig, "a Rust rewrite must preserve every SwiftUI key and value");
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.find("\"createdAt\"").unwrap() < text.find("\"futureKey\"").unwrap());
    }

    #[test]
    fn library_scan_follows_swiftui_rules() {
        let root = tmp_root("scan");
        let dir = teams_dir(&root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("7FE3DB33-9A3F-4165-B84C-ACC82FE082BE.json"), SWIFT_TEAM).unwrap();
        // Expired tombstone, live tombstone shadowing a record, a mismatched id, a non-UUID
        // name, a corrupt file and an iCloud placeholder.
        let old = format!(
            "{{\"deletedAt\":{},\"id\":\"11111111-1111-4111-8111-111111111111\"}}",
            apple_date_serde::to_apple_seconds(Utc::now() - chrono::Duration::days(31))
        );
        std::fs::write(dir.join("11111111-1111-4111-8111-111111111111.deleted"), old).unwrap();
        let live = format!(
            "{{\"deletedAt\":{},\"id\":\"22222222-2222-4222-8222-222222222222\"}}",
            apple_date_serde::to_apple_seconds(Utc::now())
        );
        std::fs::write(dir.join("22222222-2222-4222-8222-222222222222.deleted"), live).unwrap();
        std::fs::write(
            dir.join("22222222-2222-4222-8222-222222222222.json"),
            SWIFT_TEAM.replace("7FE3DB33-9A3F-4165-B84C-ACC82FE082BE", "22222222-2222-4222-8222-222222222222"),
        )
        .unwrap();
        std::fs::write(dir.join("33333333-3333-4333-8333-333333333333.json"), SWIFT_TEAM).unwrap();
        std::fs::write(dir.join("not-a-uuid.json"), SWIFT_TEAM).unwrap();
        std::fs::write(dir.join("44444444-4444-4444-8444-444444444444.json"), b"{broken").unwrap();
        std::fs::write(dir.join(".55555555-5555-4555-8555-555555555555.json.icloud"), b"").unwrap();

        let scan = scan_library(&root);
        assert_eq!(scan.teams.len(), 1);
        assert_eq!(scan.teams[0].name, "Vålerenga");
        assert_eq!(scan.undownloaded, 1);
        assert!(scan.tombstoned.contains("22222222-2222-4222-8222-222222222222"));
        assert!(!dir.join("11111111-1111-4111-8111-111111111111.deleted").exists());
        assert!(!dir.join("22222222-2222-4222-8222-222222222222.json").exists());
        // Corrupt files are copied aside and left in place, like SwiftUI.
        assert!(dir.join("44444444-4444-4444-8444-444444444444.json").exists());
        assert!(std::fs::read_dir(&dir).unwrap().flatten().any(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with("44444444-4444-4444-8444-444444444444.json.corrupt.")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrates_legacy_rust_teams_json_once() {
        let root = tmp_root("migrate_lib");
        let legacy_dir = tmp_root("migrate_legacy");
        let legacy = r#"{"teams":[{"id":"rbk","name":"Rosenborg","short_code":"RBK",
            "category":"Fotball","kit_color_hex":16711680,
            "members":[{"number":"9","name":"Ole","role":"Forward"},{"number":"","name":"Coach Kari","role":""}]},
            {"id":"norway-mens","name":"Norway National Team","members":[{},{},{},{},{},{}]}],
            "active_team_ids":["rbk"]}"#;
        std::fs::write(legacy_dir.join(LEGACY_FILE_NAME), legacy).unwrap();
        let store = load_team_store_with_legacy(&root, Some(&legacy_dir));
        assert!(legacy_dir.join("teams.json.migrated").exists());
        assert!(!legacy_dir.join(LEGACY_FILE_NAME).exists());
        assert_eq!(store.teams.len(), 1, "untouched demo team is not migrated");
        let t = &store.teams[0];
        assert_eq!(t.id, uuid_for_legacy_id("rbk"));
        assert!(store.team("rbk").is_some(), "legacy ids still resolve");
        assert_eq!(t.sport, Some(TeamSport::Football));
        assert_eq!(t.tagging_key.as_deref(), Some("rbk"));
        assert_eq!(t.primary_color.to_hex(), 0xff0000);
        assert_eq!(t.members.len(), 1);
        assert_eq!(t.members[0].role, "Forward");
        assert_eq!(t.staff.len(), 1);
        assert_eq!(t.staff[0].role, "Coach");
        // The written file decodes as a SwiftUI team (UUID id, Int number, playerName).
        let raw: Value = serde_json::from_slice(&std::fs::read(team_file_path(&root, &t.id)).unwrap()).unwrap();
        assert_eq!(raw["roster"][0]["number"], 9);
        assert_eq!(raw["roster"][0]["playerName"], "Ole");
        assert!(raw["createdAt"].is_f64());
        assert_eq!(raw["sport"], "football");
        let again = load_team_store_with_legacy(&root, Some(&legacy_dir));
        assert_eq!(again.teams, store.teams);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&legacy_dir);
    }

    #[test]
    fn delete_writes_swift_tombstone_and_load_purges_resurrected_record() {
        let root = tmp_root("tomb");
        let mut store = load_team_store_with_legacy(&root, None);
        let id = store.create_team("Vipers".into(), "VIP".into(), "Handball".into(), String::new());
        save_team_store_to(&root, &store).unwrap();
        assert!(team_file_path(&root, &id).exists());
        assert!(store.delete_team(&id));
        save_team_store_to(&root, &store).unwrap();
        assert!(!team_file_path(&root, &id).exists());
        let marker: Value =
            serde_json::from_slice(&std::fs::read(tombstone_path(&root, &id)).unwrap()).unwrap();
        assert_eq!(marker["id"], id.as_str());
        assert!(marker["deletedAt"].is_f64());
        let stale = Team {
            id: id.clone(),
            name: "Vipers".into(),
            ..Default::default()
        };
        std::fs::write(team_file_path(&root, &id), encode_team(&stale).unwrap()).unwrap();
        let reloaded = load_team_store_with_legacy(&root, None);
        assert!(reloaded.teams.is_empty());
        assert!(reloaded.tombstoned_ids.contains(&id));
        assert!(!team_file_path(&root, &id).exists());
        let mut store = reloaded;
        let new_id = store.upsert_team(stale);
        assert_ne!(new_id, id, "saving to a tombstoned id mints a new UUID");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_only_rewrites_changed_teams_so_external_edits_survive() {
        let root = tmp_root("baseline");
        let mut store = load_team_store_with_legacy(&root, None);
        let a = store.create_team("Alpha".into(), String::new(), "Football".into(), String::new());
        let b = store.create_team("Beta".into(), String::new(), "Football".into(), String::new());
        save_team_store_to(&root, &store).unwrap();
        // Another process (SwiftUI, the MCP server) renames Beta on disk.
        let (mut beta, _) = read_team_file(&root, &b).unwrap();
        beta.name = "Beta Renamed".into();
        write_team_file(&root, &beta).unwrap();
        // Emulate a separate process: restore this process's baseline for Beta.
        set_baseline(&root, store.team(&b).unwrap());
        store.team_mut(&a).unwrap().organization = "Org".into();
        save_team_store_to(&root, &store).unwrap();
        assert_eq!(read_team_file(&root, &b).unwrap().0.name, "Beta Renamed");
        assert_eq!(read_team_file(&root, &a).unwrap().0.organization, "Org");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_without_overwrite_refuses_existing_file() {
        let root = tmp_root("nooverwrite");
        let team = Team::new_blank("Gamma");
        assert!(create_team_file_no_overwrite(&root, &team).unwrap());
        let mut changed = team.clone();
        changed.name = "Changed".into();
        assert!(!create_team_file_no_overwrite(&root, &changed).unwrap());
        assert_eq!(read_team_file(&root, &team.id).unwrap().0.name, "Gamma");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn sample_team() -> Team {
        let mut t = Team::new_blank("Brann");
        t.sport = Some(TeamSport::Football);
        t.tagging_key = Some("bra".into());
        t.secondary_color = Some(KitColor::new(1.0, 1.0, 1.0));
        t.members = vec![
            TeamMember {
                known_person_id: Some("0C8B3C64-2D5A-4C59-9E5E-1C6B5E2B1A11".into()),
                ..TeamMember::player("9", "Bard Finne")
            },
            TeamMember::player("1", "Mathias Dyngeland"),
        ];
        t.staff = vec![TeamStaffMember::new("Eirik Horneland", "Head coach")];
        t
    }

    #[test]
    fn bundle_export_matches_swiftui_and_strips_face_links() {
        use chrono::TimeZone;
        let t = sample_team();
        let json =
            export_bundle_json(&[t.clone()], Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap())
                .unwrap();
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["schemaVersion"], 1);
        assert_eq!(v["exportedAt"], "2026-01-02T03:04:05Z");
        let team = &v["teams"][0];
        assert_eq!(team["sport"], "football");
        assert_eq!(team["taggingKey"], "bra");
        assert_eq!(team["roster"][0]["number"], 1);
        assert_eq!(team["roster"][1]["playerName"], "Bard Finne");
        assert!(team["roster"][1].get("knownPersonID").is_none());
        assert_eq!(team["staff"][0]["role"], "Head coach");
        assert!(team.get("goalkeeperColor").is_none());
        assert!(team["createdAt"].is_string());
        let back = decode_bundle_teams(&json).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, t.id);
        assert_eq!(back[0].members.len(), 2);
        assert!(back[0].members.iter().all(|m| m.known_person_id.is_none()));
        assert_eq!(back[0].secondary_color, Some(KitColor::new(1.0, 1.0, 1.0)));
    }

    #[test]
    fn decodes_swift_raw_team_and_rejects_newer_schema() {
        let teams = decode_bundle_teams(SWIFT_TEAM).unwrap();
        assert_eq!(teams[0].sport, Some(TeamSport::Football));
        assert!(teams[0].members[0].known_person_id.is_none());
        assert_eq!(
            teams[0].created_at.unwrap().to_rfc3339_opts(SecondsFormat::Secs, true),
            "2026-07-17T20:58:12Z"
        );
        let newer = r#"{"schemaVersion":2,"exportedAt":"2026-01-01T00:00:00Z","teams":[]}"#;
        let err = decode_bundle_teams(newer).unwrap_err().to_string();
        assert!(err.contains("newer format (version 2)"));
        assert_eq!(decode_bundle_teams("[]").unwrap_err().to_string(), BUNDLE_EMPTY);
        assert_eq!(decode_bundle_teams("42").unwrap_err().to_string(), BUNDLE_INVALID);
    }

    #[test]
    fn decodes_legacy_rust_snake_case_bundle() {
        let legacy = r#"{"schema_version":1,"teams":[{"id":"norway","name":"Norway",
            "short_code":"NOR","category":"Football","members":[{"number":"9","name":"Erling"}]}]}"#;
        let teams = decode_bundle_teams(legacy).unwrap();
        assert_eq!(teams[0].sport, Some(TeamSport::Football));
        assert_eq!(teams[0].tagging_key.as_deref(), Some("nor"));
        assert_eq!(teams[0].id, uuid_for_legacy_id("norway"));
    }

    #[test]
    fn prepare_import_strategies_follow_swiftui() {
        let now = Utc::now();
        let existing = {
            let mut t = sample_team();
            t.organization = "SK Brann".into();
            t
        };
        let mut incoming = sample_team();
        incoming.members = vec![TeamMember::player("9", "Bard Finne"), TeamMember::player("10", "New")];
        incoming.staff.clear();
        incoming.tagging_key = None;

        let skip = prepare_import(&[incoming.clone()], &[existing.clone()], ImportConflictStrategy::SkipExisting, now);
        assert!(skip.is_empty());

        let upd = prepare_import(
            &[incoming.clone()],
            &[existing.clone()],
            ImportConflictStrategy::UpdateExistingPreservingFaces,
            now,
        );
        assert_eq!(upd.len(), 1);
        assert_eq!(upd[0].id, existing.id);
        assert_eq!(upd[0].created_at, existing.created_at);
        assert!(upd[0].members.iter().find(|m| m.number == "9").unwrap().known_person_id.is_some());
        assert_eq!(upd[0].staff.len(), 1, "nil staff keeps the existing staff");
        assert_eq!(upd[0].tagging_key.as_deref(), Some("bra"));
        assert_eq!(upd[0].organization, "SK Brann");

        let copies = prepare_import(
            &[incoming.clone()],
            &[existing.clone()],
            ImportConflictStrategy::ImportAsNewCopies,
            now,
        );
        assert_eq!(copies.len(), 1);
        assert_ne!(copies[0].id, existing.id);
        assert!(copies[0].members.iter().all(|m| m.known_person_id.is_none()));

        let mut other_sport = incoming;
        other_sport.sport = Some(TeamSport::Handball);
        assert!(matching_existing_team(&other_sport, &[existing]).is_none());
    }
    /// SwiftUI `TeamCategoryTests` (PR #189).
    #[test]
    fn legacy_team_decodes_without_category() {
        let legacy = format!(
            r#"{{"id":"{}","name":"Norge (Kvinner)","primaryColor":{{"r":0.8,"g":0.1,"b":0.1}},
             "sport":"handball","roster":[{{"id":"{}","number":7,"playerName":"Ada"}}],
             "createdAt":0,"updatedAt":0}}"#,
            new_uuid(),
            new_uuid()
        );
        let team: Team = serde_json::from_str(&legacy).unwrap();
        assert_eq!(team.category, None);
        // Names are never migrated automatically.
        assert_eq!(team.name, "Norge (Kvinner)");
        assert_eq!(team.effective_sport(), TeamSport::Handball);
        assert!(team.extra.is_empty());
    }

    #[test]
    fn category_round_trips_through_json_and_the_sharing_bundle() {
        use crate::teams::TeamCategory;
        for category in TeamCategory::ALL {
            let mut team = Team::new_blank("Norge");
            team.sport = Some(TeamSport::Handball);
            team.category = Some(category);
            let bytes = encode_team(&team).unwrap();
            let raw: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(raw["category"], category.raw_value());
            let decoded: Team = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(decoded.category, Some(category));
            assert_eq!(sanitized_for_sharing(&team).category, Some(category));
            let bundle = export_bundle_json(&[team], Utc::now()).unwrap();
            assert_eq!(decode_bundle_teams(&bundle).unwrap()[0].category, Some(category));
        }
        let unset = Team::new_blank("Norge");
        let json = String::from_utf8(encode_team(&unset).unwrap()).unwrap();
        assert!(!json.contains("category"));
    }

    #[test]
    fn import_keeps_local_category_and_keeps_womens_and_mens_teams_apart() {
        use crate::teams::TeamCategory;
        let mut local = Team::new_blank("Norge");
        local.sport = Some(TeamSport::Handball);
        local.category = Some(TeamCategory::Women);
        let mut incoming = Team::new_blank("Norge");
        incoming.sport = Some(TeamSport::Handball);
        let merged = prepare_import(
            &[incoming],
            std::slice::from_ref(&local),
            ImportConflictStrategy::UpdateExistingPreservingFaces,
            Utc::now(),
        );
        assert_eq!(merged[0].id, local.id);
        assert_eq!(merged[0].category, Some(TeamCategory::Women));

        let mut men = Team::new_blank("Norge");
        men.sport = Some(TeamSport::Handball);
        men.category = Some(TeamCategory::Men);
        assert!(matching_existing_team(&men, std::slice::from_ref(&local)).is_none());
    }
}

#[cfg(test)]
mod emblem_tests {
    use super::*;
    use crate::team_emblem::{EmblemLayout, TeamEmblem};

    fn norway() -> TeamEmblem {
        TeamEmblem::new(
            EmblemLayout::BorderedNordicCross,
            vec![KitColor::from_hex(0xBA0C2F), KitColor::new(1.0, 1.0, 1.0), KitColor::from_hex(0x00205B)],
        )
    }

    /// SwiftUI ebe7aff1: older team files decode without an emblem, and a team without one
    /// encodes exactly as before, so existing MCP revisions don't change.
    #[test]
    fn team_without_emblem_encodes_byte_identically() {
        let team: Team = serde_json::from_str(super::tests::SWIFT_TEAM).unwrap();
        assert!(team.emblem.is_none());
        let bytes = encode_team(&team).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("emblem"));
        let again: Team = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(revision_for_bytes(&encode_team(&again).unwrap()), revision_for_bytes(&bytes));

        let mut with = team.clone();
        with.emblem = Some(norway());
        let text = String::from_utf8(encode_team(&with).unwrap()).unwrap();
        let back: Team = serde_json::from_str(&text).unwrap();
        assert_eq!(back.emblem, with.emblem);
        assert!(text.contains("\"layout\" : \"borderedNordicCross\""));
    }

    #[test]
    fn bundles_and_imports_carry_the_emblem() {
        let mut t = Team::new_blank("Norge");
        t.sport = Some(TeamSport::Football);
        t.emblem = Some(norway());
        let json = export_bundle_json(&[t.clone()], Utc::now()).unwrap();
        let back = decode_bundle_teams(&json).unwrap();
        assert_eq!(back[0].emblem, t.emblem);

        // Update-existing keeps the library's emblem when the incoming team has none, and
        // takes the incoming one otherwise (SwiftUI `clean.emblem ?? match.emblem`).
        let mut incoming = back[0].clone();
        incoming.emblem = None;
        let kept = prepare_import(&[incoming.clone()], &[t.clone()], ImportConflictStrategy::UpdateExistingPreservingFaces, Utc::now());
        assert_eq!(kept[0].emblem, t.emblem);
        incoming.emblem = Some(TeamEmblem::new(EmblemLayout::Solid, vec![KitColor::new(1.0, 0.0, 0.0)]));
        let replaced = prepare_import(&[incoming.clone()], &[t.clone()], ImportConflictStrategy::UpdateExistingPreservingFaces, Utc::now());
        assert_eq!(replaced[0].emblem, incoming.emblem);
        let copies = prepare_import(&[back[0].clone()], &[t.clone()], ImportConflictStrategy::ImportAsNewCopies, Utc::now());
        assert_eq!(copies[0].emblem, t.emblem);
    }
}

#[cfg(test)]
mod real_data_tests {
    use super::*;

    /// Decoder check against copies of real SwiftUI team files:
    /// `APA_SWIFT_TEAMS_SAMPLE=/tmp/copy cargo test real_swift_team_files -- --ignored`.
    /// Every file must decode and re-encode to the same JSON value.
    #[test]
    #[ignore]
    fn real_swift_team_files_round_trip() {
        let Some(dir) = std::env::var_os("APA_SWIFT_TEAMS_SAMPLE") else { return };
        let (mut checked, mut identical) = (0, 0);
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let team: Team = serde_json::from_slice(&bytes)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let original: Value = serde_json::from_slice(&bytes).unwrap();
            let back: Value = serde_json::from_slice(&encode_team(&team).unwrap()).unwrap();
            assert_eq!(back, original, "{}", path.display());
            if encode_team(&team).unwrap() == bytes {
                identical += 1;
            }
            checked += 1;
        }
        eprintln!("checked {checked} SwiftUI team files, {identical} byte-identical on rewrite");
    }
}
