//! Planning storage shared with the SwiftUI app (docs/parity/gap-data-compat.md §2.3, D2, D15).
//!
//! - **Missions** live in SwiftUI's `mission_plans.json` in
//!   [`crate::app_paths::swift_secondary_support_dir`]:
//!   `{schemaVersion: 1, missions: [PlannedMission], quickPresets: [QuickMissionPreset]}`,
//!   encoded `.prettyPrinted, .sortedKeys` with ISO-8601 dates, written atomically under the
//!   `folder:` reservation of its directory (SwiftUI's `MissionPlanPersistenceService` and
//!   MCP helper take the same lock). An unreadable file is copied to
//!   `mission_plans.corrupt-<unix>.json` before it is replaced, as SwiftUI does.
//! - **Folder context** lives in `<folder>/.photo_metadata/mission_context.json`
//!   (SwiftUI `FolderMissionContext`: camelCase, `missionID`, ISO-8601 dates). Legacy Rust files
//!   (snake_case keys, Unix-millisecond dates, non-UUID ids) are still read and are healed on the
//!   next write. Writes take the folder's `folder:` reservation, re-read the file and replace only
//!   the keys this app models, so keys SwiftUI adds later survive.
//!
//! The Rust planning model ([`PlannedMission`]: local `date` + `start_minute`/`end_minute`) is
//! converted at this boundary. To stay lossless, the store keeps the JSON it last read for every
//! mission: a mission the user didn't change in Rust is written back exactly as it is on disk
//! (including SwiftUI edits made meanwhile), a changed mission is overlaid onto the disk JSON key
//! by key, a mission deleted in Rust is removed, and a mission SwiftUI added meanwhile is kept.
//!
//! Rust's legacy `missions.json` is imported once (marker `missions-json-v1`) and kept as
//! `missions.json.pre-swift-compat`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate, TimeZone, Timelike, Utc};
use serde_json::{Map, Value, json};

use crate::match_roster::{MatchMode, TeamSide};
use crate::metadata::{CreatorContactInfo, DigitalSourceType, PhotoMetadata};
use crate::planning::{
    FolderMissionContext, MissionContact, MissionPerson, MissionPlanStore, PlannedMission,
    QuickMissionPreset,
};
use crate::teams::Team;
use crate::swift_codable::{
    SwiftJsonFormat, date_from_value, iso8601, iso8601_from_unix_ms, iso8601_now, new_uuid,
    normalize_uuid, to_swift_json, uuid_from_seed, write_atomic,
};

/// SwiftUI's `mission_plans.json` file name.
pub const MISSION_PLANS_FILE: &str = crate::mission_plans_file::FILE_NAME;
/// Migration marker id for the one-shot `missions.json` import.
pub const MIGRATION_ID: &str = "missions-json-v1";

const LOCK_TIMEOUT: Duration = Duration::from_secs(2);

/// SwiftUI's `QuickMissionPreset.defaults`, used when the file has no `quickPresets`.
const SWIFT_DEFAULT_PRESETS: &[(&str, &str, &str, &[&str], Option<&str>)] = &[
    ("11111111-1111-1111-1111-111111111101", "Sports Match", "#2563EB", &["sports"], Some("team")),
    ("11111111-1111-1111-1111-111111111102", "Press Briefing", "#0D9488", &["news", "press"], None),
    ("11111111-1111-1111-1111-111111111103", "Editorial Portrait", "#9333EA", &["portrait", "editorial"], None),
];

// ---------------------------------------------------------------------------
// Ids and dates
// ---------------------------------------------------------------------------

/// The UUID SwiftUI expects for a Rust id: the id itself when it is already a UUID, otherwise
/// a stable UUID derived from it (so legacy links keep resolving after migration).
pub fn swift_uuid(id: &str) -> String {
    normalize_uuid(id).unwrap_or_else(|| uuid_from_seed(id))
}

fn unix_ms_from_value(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    match value {
        // Legacy Rust files store Unix milliseconds as integers.
        Value::Number(n) if n.is_i64() || n.is_u64() => n.as_i64(),
        _ => date_from_value(value).map(|d| d.timestamp_millis()),
    }
}

fn local_datetime(date: NaiveDate, minute: i32) -> DateTime<Utc> {
    let minute = minute.clamp(0, 24 * 60);
    let naive = date.and_hms_opt(0, 0, 0).unwrap_or_default() + chrono::Duration::minutes(minute as i64);
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt.with_timezone(&Utc),
        chrono::LocalResult::Ambiguous(earliest, _) => earliest.with_timezone(&Utc),
        chrono::LocalResult::None => Utc.from_utc_datetime(&naive),
    }
}

/// The mission's absolute start and end (from its local date and minutes).
pub fn mission_schedule(mission: &PlannedMission) -> (DateTime<Utc>, DateTime<Utc>) {
    let date = mission.parsed_date().unwrap_or_else(|| Local::now().date_naive());
    let start = local_datetime(date, mission.start_minute);
    let end = local_datetime(date, mission.end_minute.max(mission.start_minute + 15));
    (start, end)
}

/// [`mission_schedule`] as Unix milliseconds, for `FolderMissionContext.scheduled_*`.
pub fn mission_schedule_unix_ms(mission: &PlannedMission) -> (i64, i64) {
    let (start, end) = mission_schedule(mission);
    (start.timestamp_millis(), end.timestamp_millis())
}

fn apply_schedule(mission: &mut PlannedMission, start: DateTime<Utc>, end: DateTime<Utc>) {
    let local_start = start.with_timezone(&Local);
    let local_end = end.with_timezone(&Local);
    let day = local_start.date_naive();
    mission.date = day.format("%Y-%m-%d").to_string();
    mission.start_minute = (local_start.hour() * 60 + local_start.minute()) as i32;
    let end_minute = if local_end.date_naive() == day {
        (local_end.hour() * 60 + local_end.minute()) as i32
    } else {
        24 * 60 // the Rust timeline shows one day per mission
    };
    mission.end_minute = end_minute.max(mission.start_minute + 15).min(24 * 60);
    mission.start_minute = mission.start_minute.min(mission.end_minute - 15).max(0);
}

fn string_of(map: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| map.get(*k).and_then(Value::as_str))
        .map(str::to_string)
}

fn opt_text(value: &str) -> Value {
    if value.trim().is_empty() {
        Value::Null
    } else {
        Value::String(value.to_string())
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// People and contacts
// ---------------------------------------------------------------------------

/// SwiftUI `MissionPerson` JSON.
pub fn person_to_json(person: &MissionPerson) -> Value {
    let mut map = Map::new();
    map.insert("id".into(), json!(swift_uuid(&person.id)));
    map.insert("name".into(), json!(person.name));
    if let Some(role) = person.role.as_deref().filter(|r| !r.trim().is_empty()) {
        map.insert("role".into(), json!(role));
    }
    if let Some(category) = person.category.as_deref().filter(|c| !c.trim().is_empty()) {
        map.insert("category".into(), json!(category));
    }
    if let Some(id) = person.swift_known_person_id.as_deref().and_then(normalize_uuid) {
        map.insert("knownPersonID".into(), json!(id));
    }
    if let Some(id) = person.known_person_id {
        // Rust Known People ids are integers; SwiftUI ignores this extension key.
        map.insert("rustKnownPersonID".into(), json!(id));
    }
    Value::Object(map)
}

/// Reads a SwiftUI `MissionPerson`, a legacy Rust snake_case person, or a bare name string.
pub fn person_from_json(value: &Value) -> Option<MissionPerson> {
    let person = match value {
        Value::String(name) => MissionPerson::new(name.trim(), None, None),
        Value::Object(map) => {
            let name = string_of(map, &["name"])?.trim().to_string();
            let mut person = MissionPerson::new(
                name,
                string_of(map, &["role"]),
                string_of(map, &["category"]),
            );
            if let Some(id) = string_of(map, &["id"]).filter(|id| !id.is_empty()) {
                person.id = swift_uuid(&id);
            }
            person.swift_known_person_id = string_of(map, &["knownPersonID"]).and_then(|s| normalize_uuid(&s));
            person.known_person_id = map
                .get("rustKnownPersonID")
                .or_else(|| map.get("known_person_id"))
                .and_then(Value::as_u64);
            person
        }
        _ => return None,
    };
    (!person.name.is_empty()).then_some(person)
}

fn people_from_json(value: Option<&Value>) -> Vec<MissionPerson> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(person_from_json).collect())
        .unwrap_or_default()
}

fn people_to_json(people: &[MissionPerson]) -> Value {
    Value::Array(people.iter().map(person_to_json).collect())
}

/// SwiftUI `MissionContact` JSON (all five keys, like its synthesized encoder).
pub fn contact_to_json(contact: &MissionContact) -> Value {
    json!({
        "id": swift_uuid(&contact.id),
        "name": contact.name,
        "role": contact.role,
        "phone": contact.phone,
        "email": contact.email,
    })
}

/// Reads a `MissionContact` (every key optional, as in SwiftUI's decoder).
pub fn contact_from_json(value: &Value) -> Option<MissionContact> {
    let map = value.as_object()?;
    let mut contact = MissionContact::default();
    if let Some(id) = string_of(map, &["id"]).filter(|id| !id.is_empty()) {
        contact.id = swift_uuid(&id);
    }
    contact.name = string_of(map, &["name"]).unwrap_or_default();
    contact.role = string_of(map, &["role"]).unwrap_or_default();
    contact.phone = string_of(map, &["phone"]).unwrap_or_default();
    contact.email = string_of(map, &["email"]).unwrap_or_default();
    Some(contact)
}

fn contacts_from_json(value: Option<&Value>) -> Option<Vec<MissionContact>> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(contact_from_json).collect())
}

// ---------------------------------------------------------------------------
// FolderMissionContext (D2)
// ---------------------------------------------------------------------------

/// Decodes a folder context in SwiftUI's camelCase schema or Rust's legacy snake_case one.
pub fn context_from_json(value: &Value) -> Option<FolderMissionContext> {
    let map = value.as_object()?;
    let mission_id = string_of(map, &["missionID", "missionId", "mission_id"])?;
    let linked_at = unix_ms_from_value(map.get("linkedAt").or_else(|| map.get("linked_at")))
        .unwrap_or_else(crate::planning::now_unix_ms);
    let updated_at = unix_ms_from_value(map.get("updatedAt").or_else(|| map.get("updated_at")))
        .unwrap_or(linked_at);
    Some(FolderMissionContext {
        schema_version: map
            .get("schemaVersion")
            .or_else(|| map.get("schema_version"))
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or(FolderMissionContext::CURRENT_SCHEMA_VERSION),
        mission_id: swift_uuid(&mission_id),
        mission_title: string_of(map, &["missionTitle", "mission_title"]).unwrap_or_default(),
        scheduled_start: unix_ms_from_value(map.get("scheduledStart").or_else(|| map.get("scheduled_start"))),
        scheduled_end: unix_ms_from_value(map.get("scheduledEnd").or_else(|| map.get("scheduled_end"))),
        prioritized_people: people_from_json(
            map.get("prioritizedPeople").or_else(|| map.get("prioritized_people")),
        ),
        shoot_notes: string_of(map, &["shootNotes", "shoot_notes"]).unwrap_or_default(),
        contact: map.get("contact").and_then(contact_from_json),
        contacts: contacts_from_json(map.get("contacts")),
        linked_at,
        updated_at,
    })
}

/// The keys this app owns in `mission_context.json`. `Null` means "remove".
pub fn context_known_keys(ctx: &FolderMissionContext) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert(
        "schemaVersion".into(),
        json!(ctx.schema_version.max(FolderMissionContext::CURRENT_SCHEMA_VERSION)),
    );
    map.insert("missionID".into(), json!(swift_uuid(&ctx.mission_id)));
    map.insert("missionTitle".into(), json!(ctx.mission_title));
    map.insert(
        "scheduledStart".into(),
        ctx.scheduled_start.map_or(Value::Null, |ms| json!(iso8601_from_unix_ms(ms))),
    );
    map.insert(
        "scheduledEnd".into(),
        ctx.scheduled_end.map_or(Value::Null, |ms| json!(iso8601_from_unix_ms(ms))),
    );
    map.insert("prioritizedPeople".into(), people_to_json(&ctx.prioritized_people));
    map.insert("shootNotes".into(), json!(ctx.shoot_notes));
    map.insert(
        "contact".into(),
        ctx.contact
            .as_ref()
            .filter(|c| !c.is_empty())
            .map_or(Value::Null, contact_to_json),
    );
    map.insert(
        "contacts".into(),
        match &ctx.contacts {
            Some(list) if list.iter().any(|c| !c.is_empty()) => Value::Array(
                list.iter().filter(|c| !c.is_empty()).map(contact_to_json).collect(),
            ),
            _ => Value::Null,
        },
    );
    map.insert("linkedAt".into(), json!(iso8601_from_unix_ms(ctx.linked_at)));
    map.insert("updatedAt".into(), json!(iso8601_from_unix_ms(ctx.updated_at)));
    // Legacy Rust snake_case keys are superseded by the camelCase ones above.
    for legacy in [
        "schema_version", "mission_id", "mission_title", "prioritized_people", "shoot_notes",
        "linked_at", "updated_at", "scheduled_start", "scheduled_end",
    ] {
        map.insert(legacy.into(), Value::Null);
    }
    map
}

/// Reads one `mission_context.json` file.
pub fn load_context_file(path: &Path) -> Option<FolderMissionContext> {
    let bytes = std::fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    context_from_json(&value)
}

/// Writes `ctx` to `<folder>/.photo_metadata/mission_context.json` under the folder reservation,
/// preserving keys this app doesn't model.
pub fn save_context(ctx: &FolderMissionContext, folder: &Path) -> std::io::Result<()> {
    let _lease = crate::reservation_lock::acquire_folder_waiting(folder, LOCK_TIMEOUT)
        .map_err(std::io::Error::other)?;
    let path = crate::planning::folder_mission_context_path(folder);
    let mut base = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    crate::swift_codable::merge_known_keys(&mut base, context_known_keys(ctx));
    let text = to_swift_json(&Value::Object(base), SwiftJsonFormat::PRETTY_SORTED);
    write_atomic(&path, text.as_bytes())
}

// ---------------------------------------------------------------------------
// IPTCMetadata subset used by missions
// ---------------------------------------------------------------------------

fn digital_source_type_raw(kind: DigitalSourceType) -> Option<&'static str> {
    Some(match kind {
        DigitalSourceType::None => return None,
        DigitalSourceType::DigitalCapture => "digitalCapture",
        DigitalSourceType::NegativeFilm => "negativeFilm",
        DigitalSourceType::PositiveFilm => "positiveFilm",
        DigitalSourceType::Print => "print",
        DigitalSourceType::MinorHumanEdits => "minorHumanEdits",
        DigitalSourceType::CompositeCapture => "compositeCapture",
        DigitalSourceType::AlgorithmicMedia => "algorithmicMedia",
        DigitalSourceType::TrainedAlgorithmicMedia => "trainedAlgorithmicMedia",
        DigitalSourceType::CompositeWithTrainedAlgorithmicMedia => "compositeWithTrainedAlgorithmicMedia",
        DigitalSourceType::ScreenCapture => "screenCapture",
        DigitalSourceType::VirtualRecording => "virtualRecording",
    })
}

fn digital_source_type_from_raw(raw: &str) -> DigitalSourceType {
    match raw {
        "digitalCapture" => DigitalSourceType::DigitalCapture,
        "negativeFilm" => DigitalSourceType::NegativeFilm,
        "positiveFilm" => DigitalSourceType::PositiveFilm,
        "print" => DigitalSourceType::Print,
        "minorHumanEdits" => DigitalSourceType::MinorHumanEdits,
        "compositeCapture" => DigitalSourceType::CompositeCapture,
        "algorithmicMedia" => DigitalSourceType::AlgorithmicMedia,
        "trainedAlgorithmicMedia" => DigitalSourceType::TrainedAlgorithmicMedia,
        "compositeWithTrainedAlgorithmicMedia" => DigitalSourceType::CompositeWithTrainedAlgorithmicMedia,
        "screenCapture" => DigitalSourceType::ScreenCapture,
        "virtualRecording" => DigitalSourceType::VirtualRecording,
        _ => DigitalSourceType::None,
    }
}

/// The `IPTCMetadata` keys a mission's metadata maps onto. Keys outside this set (media
/// topics, genres, structured locations, …) are left as they are on disk.
fn iptc_known_keys(meta: &PhotoMetadata) -> Map<String, Value> {
    let mut map = Map::new();
    let text = |map: &mut Map<String, Value>, key: &str, value: &str| {
        map.insert(key.into(), opt_text(value));
    };
    text(&mut map, "title", &meta.headline);
    text(&mut map, "description", &meta.description);
    text(&mut map, "extendedDescription", &meta.extended_description);
    map.insert("keywords".into(), json!(meta.keywords));
    map.insert("personShown".into(), json!(meta.person_shown));
    map.insert("creators".into(), json!(meta.creators));
    map.insert(
        "creator".into(),
        meta.creators.first().map_or(Value::Null, |c| json!(c)),
    );
    text(&mut map, "creatorJobTitle", &meta.creator_job_title);
    text(&mut map, "descriptionWriter", &meta.caption_writer);
    text(&mut map, "credit", &meta.credit);
    text(&mut map, "copyright", &meta.copyright);
    text(&mut map, "rightsUsageTerms", &meta.rights_usage_terms);
    text(&mut map, "webStatementOfRights", &meta.web_statement);
    text(&mut map, "jobId", &meta.job_id);
    text(&mut map, "event", &meta.event);
    text(&mut map, "instructions", &meta.instructions);
    text(&mut map, "source", &meta.source);
    text(&mut map, "city", &meta.location_created.city);
    text(&mut map, "sublocation", &meta.location_created.sublocation);
    text(&mut map, "provinceState", &meta.location_created.state);
    text(&mut map, "country", &meta.location_created.country);
    text(&mut map, "countryCode", &meta.location_created.country_code);
    map.insert("organisationsShownNames".into(), json!(meta.organisation_in_image));
    map.insert("organisationsShownCodes".into(), json!(meta.organisation_in_image_code));
    map.insert("sceneCodes".into(), json!(meta.scene));
    map.insert("subjectCodes".into(), json!(meta.subject_code));
    map.insert(
        "digitalSourceType".into(),
        digital_source_type_raw(meta.digital_source_type).map_or(Value::Null, |raw| json!(raw)),
    );
    map.insert("urgency".into(), meta.urgency.map_or(Value::Null, |u| json!(u)));
    map.insert("latitude".into(), meta.gps_latitude.map_or(Value::Null, |v| json!(v)));
    map.insert("longitude".into(), meta.gps_longitude.map_or(Value::Null, |v| json!(v)));
    let contact = &meta.contact;
    let has_contact = !(contact.address.is_empty()
        && contact.city.is_empty()
        && contact.region.is_empty()
        && contact.postal_code.is_empty()
        && contact.country.is_empty()
        && contact.email.is_empty()
        && contact.phone.is_empty()
        && contact.website.is_empty());
    map.insert(
        "creatorContactInfo".into(),
        if has_contact {
            let list = |v: &str| if v.trim().is_empty() { json!([]) } else { json!([v]) };
            json!({
                "addressLines": list(&contact.address),
                "city": opt_text(&contact.city),
                "region": opt_text(&contact.region),
                "postalCode": opt_text(&contact.postal_code),
                "country": opt_text(&contact.country),
                "emails": list(&contact.email),
                "phoneNumbers": list(&contact.phone),
                "webURLs": list(&contact.website),
            })
        } else {
            Value::Null
        },
    );
    map
}

fn iptc_from_json(value: Option<&Value>) -> PhotoMetadata {
    let mut meta = PhotoMetadata::default();
    let Some(map) = value.and_then(Value::as_object) else {
        return meta;
    };
    let s = |key: &str| string_of(map, &[key]).unwrap_or_default();
    meta.headline = s("title");
    meta.description = s("description");
    meta.extended_description = s("extendedDescription");
    meta.keywords = string_list(map.get("keywords"));
    meta.person_shown = string_list(map.get("personShown"));
    meta.creators = string_list(map.get("creators"));
    if meta.creators.is_empty() {
        let single = s("creator");
        if !single.trim().is_empty() {
            meta.creators = vec![single];
        }
    }
    meta.creator_job_title = s("creatorJobTitle");
    meta.caption_writer = s("descriptionWriter");
    meta.credit = s("credit");
    meta.copyright = s("copyright");
    meta.rights_usage_terms = s("rightsUsageTerms");
    meta.web_statement = s("webStatementOfRights");
    meta.job_id = s("jobId");
    meta.event = s("event");
    meta.instructions = s("instructions");
    meta.source = s("source");
    meta.location_created.city = s("city");
    meta.location_created.sublocation = s("sublocation");
    meta.location_created.state = s("provinceState");
    meta.location_created.country = s("country");
    meta.location_created.country_code = s("countryCode");
    meta.organisation_in_image = string_list(map.get("organisationsShownNames"));
    meta.organisation_in_image_code = string_list(map.get("organisationsShownCodes"));
    meta.scene = string_list(map.get("sceneCodes"));
    meta.subject_code = string_list(map.get("subjectCodes"));
    meta.digital_source_type = digital_source_type_from_raw(&s("digitalSourceType"));
    meta.urgency = map.get("urgency").and_then(Value::as_u64).map(|u| u.min(9) as u8);
    meta.gps_latitude = map.get("latitude").and_then(Value::as_f64);
    meta.gps_longitude = map.get("longitude").and_then(Value::as_f64);
    if let Some(c) = map.get("creatorContactInfo").and_then(Value::as_object) {
        let first = |key: &str| string_list(c.get(key)).into_iter().next().unwrap_or_default();
        meta.contact = CreatorContactInfo {
            address: string_list(c.get("addressLines")).join("\n"),
            city: string_of(c, &["city"]).unwrap_or_default(),
            region: string_of(c, &["region"]).unwrap_or_default(),
            postal_code: string_of(c, &["postalCode"]).unwrap_or_default(),
            country: string_of(c, &["country"]).unwrap_or_default(),
            email: first("emails"),
            phone: first("phoneNumbers"),
            website: first("webURLs"),
        };
    }
    meta
}

// ---------------------------------------------------------------------------
// Match setup (PlannedMission.matchConfiguration)
// ---------------------------------------------------------------------------

/// SwiftUI `MissionMatchConfiguration`: a mission's optional match (two teams) or event
/// (one startlist) setup, which SwiftUI seeds into a linked folder's `match_roster.json`
/// (`makeMatchRoster(for:)`).
///
/// The team snapshots are kept as stored: `mission_plans.json` is encoded with ISO 8601 dates,
/// so a snapshot's `createdAt` / `updatedAt` are strings here, unlike in `Teams/teams/*.json`.
/// Use [`Self::team`] and [`Self::set_team`] for typed access. Unknown keys round-trip in
/// `extra`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionMatchConfiguration {
    #[serde(default)]
    pub mode: MatchMode,
    #[serde(rename = "homeTeamID", default, skip_serializing_if = "Option::is_none")]
    pub home_team_id: Option<String>,
    #[serde(rename = "awayTeamID", default, skip_serializing_if = "Option::is_none")]
    pub away_team_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_team_snapshot: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away_team_snapshot: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl MissionMatchConfiguration {
    /// A setup with no teams chosen yet (`QuickMissionPreset.makeMission`).
    pub fn new(mode: MatchMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    /// The home and away team ids that are set, in that order.
    pub fn team_ids(&self) -> Vec<String> {
        [&self.home_team_id, &self.away_team_id]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }

    /// SwiftUI `isConfigured`: at least one team snapshot.
    pub fn is_configured(&self) -> bool {
        self.home_team_snapshot.is_some() || self.away_team_snapshot.is_some()
    }

    /// The snapshot for `side`, decoded.
    pub fn team(&self, side: TeamSide) -> Option<Team> {
        let snapshot = match side {
            TeamSide::Home => self.home_team_snapshot.as_ref(),
            TeamSide::Away => self.away_team_snapshot.as_ref(),
        }?;
        serde_json::from_value(snapshot.clone()).ok()
    }

    /// Sets `side` to `team` (id and snapshot), or clears it.
    pub fn set_team(&mut self, side: TeamSide, team: Option<&Team>) {
        let id = team.and_then(|t| normalize_uuid(&t.id));
        let snapshot = team.and_then(|t| serde_json::to_value(t).ok()).map(|mut v| {
            // `Team` writes Foundation reference seconds; this file wants ISO 8601.
            if let Some(map) = v.as_object_mut() {
                for key in ["createdAt", "updatedAt"] {
                    if let Some(date) = map.get(key).and_then(date_from_value) {
                        map.insert(key.into(), json!(iso8601(date)));
                    }
                }
            }
            v
        });
        match side {
            TeamSide::Home => {
                self.home_team_id = id;
                self.home_team_snapshot = snapshot;
            }
            TeamSide::Away => {
                self.away_team_id = id;
                self.away_team_snapshot = snapshot;
            }
        }
    }
}

fn match_configuration_of(map: &Map<String, Value>) -> Option<MissionMatchConfiguration> {
    serde_json::from_value(map.get("matchConfiguration")?.clone()).ok()
}

// ---------------------------------------------------------------------------
// PlannedMission (D15)
// ---------------------------------------------------------------------------

/// Decodes a SwiftUI `PlannedMission`. Returns `None` when a required key is missing.
pub fn mission_from_json(value: &Value) -> Option<PlannedMission> {
    let map = value.as_object()?;
    let id = string_of(map, &["id"])?;
    let start = map.get("startDate").and_then(date_from_value)?;
    let end = map.get("endDate").and_then(date_from_value)?;
    let mut mission = PlannedMission {
        id: swift_uuid(&id),
        title: string_of(map, &["title"]).unwrap_or_default(),
        color_hex: string_of(map, &["colorHex"]).unwrap_or_else(|| "#2563EB".to_string()),
        metadata: iptc_from_json(map.get("metadata")),
        include_gps: map.get("includeGPS").and_then(Value::as_bool).unwrap_or(false),
        prioritized_people: people_from_json(map.get("prioritizedPeople")),
        match_team_ids: Vec::new(),
        shoot_notes: string_of(map, &["shootNotes"]).unwrap_or_default(),
        contact: MissionContact::default(),
        contacts: contacts_from_json(map.get("contacts")).unwrap_or_default(),
        linked_folder_paths: string_list(map.get("linkedFolderPaths")),
        updated_at: unix_ms_from_value(map.get("updatedAt"))
            .or_else(|| unix_ms_from_value(map.get("createdAt")))
            .unwrap_or(0),
        ..PlannedMission::default()
    };
    if mission.contacts.is_empty()
        && let Some(legacy) = map.get("contact").and_then(contact_from_json)
        && !legacy.is_empty()
    {
        mission.contacts = vec![legacy];
    }
    mission.match_team_ids = match_team_ids_of(map);
    mission.match_configuration = match_configuration_of(map);
    apply_schedule(&mut mission, start, end);
    mission.normalize_contacts();
    Some(mission)
}

/// Rust's `match_team_ids` for a stored mission: SwiftUI's home/away team ids, or the
/// extension key holding legacy non-UUID Rust team ids.
fn match_team_ids_of(map: &Map<String, Value>) -> Vec<String> {
    if let Some(config) = map.get("matchConfiguration").and_then(Value::as_object) {
        return ["homeTeamID", "awayTeamID"]
            .iter()
            .filter_map(|key| string_of(config, &[key]))
            .collect();
    }
    string_list(map.get("rustMatchTeamIDs"))
}

/// The `PlannedMission` keys this app owns, merged over `base` (the JSON on disk).
fn mission_known_keys(mission: &PlannedMission, base: &Map<String, Value>) -> Map<String, Value> {
    let (start, end) = mission_schedule(mission);
    let mut map = Map::new();
    map.insert("schemaVersion".into(), json!(1));
    map.insert("id".into(), json!(swift_uuid(&mission.id)));
    map.insert("title".into(), json!(mission.title));
    map.insert("startDate".into(), json!(iso8601(start)));
    map.insert("endDate".into(), json!(iso8601(end)));
    map.insert("colorHex".into(), json!(mission.color_hex));
    let mut metadata = base
        .get("metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    crate::swift_codable::merge_known_keys(&mut metadata, iptc_known_keys(&mission.metadata));
    for key in ["locationsCreated", "locationsShown", "mediaTopics", "genres", "imageSuppliers"] {
        metadata.entry(key.to_string()).or_insert_with(|| json!([]));
    }
    map.insert("metadata".into(), Value::Object(metadata));
    map.insert("includeGPS".into(), json!(mission.include_gps));
    map.insert("prioritizedPeople".into(), people_to_json(&mission.prioritized_people));
    map.insert("shootNotes".into(), json!(mission.shoot_notes));
    let contacts: Vec<Value> = mission.contacts.iter().map(contact_to_json).collect();
    map.insert("contacts".into(), Value::Array(contacts));
    let primary = mission
        .non_empty_contacts()
        .into_iter()
        .next()
        .unwrap_or_default();
    map.insert("contact".into(), contact_to_json(&primary));
    map.insert("linkedFolderPaths".into(), json!(mission.linked_folder_paths));
    if base.get("createdAt").is_none() {
        map.insert("createdAt".into(), json!(iso8601_now()));
    }
    map.insert(
        "updatedAt".into(),
        json!(if mission.updated_at > 0 {
            iso8601_from_unix_ms(mission.updated_at)
        } else {
            iso8601_now()
        }),
    );

    // Match setup: SwiftUI keeps team ids plus team snapshots. `match_configuration` is the
    // typed copy the planning editor edits (S18), with `match_team_ids` derived from it. Older
    // code edited only `match_team_ids`: snapshots of team ids that didn't change are kept, and
    // ids that aren't UUIDs (legacy Rust teams) go to an extension key.
    let ids_changed = match_team_ids_of(base) != mission.match_team_ids;
    if !ids_changed && match_configuration_of(base) == mission.match_configuration {
        return map; // unchanged: leave SwiftUI's match setup exactly as it is
    }
    let mut config = mission.match_configuration.clone();
    let ids_follow_config = config.as_ref().map(MissionMatchConfiguration::team_ids).unwrap_or_default()
        == mission.match_team_ids;
    if ids_follow_config {
        map.insert("rustMatchTeamIDs".into(), Value::Null);
    } else if ids_changed {
        let uuid_ids: Vec<String> = mission
            .match_team_ids
            .iter()
            .filter_map(|id| normalize_uuid(id))
            .collect();
        if uuid_ids.len() == mission.match_team_ids.len() {
            map.insert("rustMatchTeamIDs".into(), Value::Null);
            if !(uuid_ids.is_empty() && config.is_none()) {
                let c = config.get_or_insert_with(MissionMatchConfiguration::default);
                for (i, side) in [TeamSide::Home, TeamSide::Away].into_iter().enumerate() {
                    let new_id = uuid_ids.get(i).cloned();
                    let (id, snapshot) = match side {
                        TeamSide::Home => (&mut c.home_team_id, &mut c.home_team_snapshot),
                        TeamSide::Away => (&mut c.away_team_id, &mut c.away_team_snapshot),
                    };
                    if new_id != id.as_deref().and_then(normalize_uuid) {
                        *snapshot = None;
                    }
                    *id = new_id;
                }
            }
        } else {
            map.insert("rustMatchTeamIDs".into(), json!(mission.match_team_ids));
        }
    }
    map.insert(
        "matchConfiguration".into(),
        config
            .and_then(|c| serde_json::to_value(c).ok())
            .unwrap_or(Value::Null),
    );
    map
}

/// SwiftUI `QuickMissionPreset` → Rust preset.
fn preset_from_json(value: &Value) -> Option<QuickMissionPreset> {
    let map = value.as_object()?;
    Some(QuickMissionPreset {
        id: swift_uuid(&string_of(map, &["id"])?),
        title: string_of(map, &["title"]).unwrap_or_else(|| "Untitled Preset".into()),
        duration_minutes: map
            .get("durationMinutes")
            .and_then(Value::as_i64)
            .unwrap_or(120)
            .clamp(15, 24 * 60) as i32,
        color_hex: string_of(map, &["colorHex"]).unwrap_or_else(|| "#2563EB".into()),
        default_event: string_of(map, &["defaultEvent"]).unwrap_or_default(),
        default_keywords: string_list(map.get("keywords")),
        match_mode: map
            .get("matchMode")
            .and_then(|v| serde_json::from_value(v.clone()).ok()),
    })
}

fn preset_known_keys(preset: &QuickMissionPreset, base: &Map<String, Value>) -> Map<String, Value> {
    let mut map = Map::new();
    // SwiftUI's synthesized `QuickMissionPreset` decoder requires `shootNotes`; Rust has no
    // editor for it, so keep the stored notes or write an empty string.
    let notes = base.get("shootNotes").and_then(Value::as_str).unwrap_or_default();
    map.insert("shootNotes".into(), json!(notes));
    map.insert("id".into(), json!(swift_uuid(&preset.id)));
    map.insert("title".into(), json!(preset.title));
    map.insert("colorHex".into(), json!(preset.color_hex));
    map.insert("durationMinutes".into(), json!(preset.duration_minutes.clamp(15, 24 * 60)));
    map.insert("keywords".into(), json!(preset.default_keywords));
    map.insert("defaultEvent".into(), opt_text(&preset.default_event));
    map.insert(
        "matchMode".into(),
        preset
            .match_mode
            .and_then(|m| serde_json::to_value(m).ok())
            .unwrap_or(Value::Null),
    );
    map
}

fn swift_default_presets_json() -> Vec<Value> {
    SWIFT_DEFAULT_PRESETS
        .iter()
        .map(|(id, title, color, keywords, mode)| {
            let mut preset = json!({
                "id": id, "title": title, "colorHex": color, "durationMinutes": 120,
                "keywords": keywords, "shootNotes": "",
            });
            if let Some(mode) = mode {
                preset["matchMode"] = json!(mode);
            }
            preset
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

/// JSON last read from disk plus the Rust value it converted to, per item id.
#[derive(Default)]
struct Baseline {
    missions: HashMap<String, (Value, Value)>,
    presets: HashMap<String, (Value, Value)>,
    seen_missions: HashSet<String>,
    seen_presets: HashSet<String>,
}

/// One store location plus its merge baseline. The app uses [`shared`].
pub struct MissionPlanFile {
    pub path: PathBuf,
    /// Directory holding the migration marker (Rust state dir).
    pub state_dir: PathBuf,
    /// Legacy Rust `missions.json` to import once.
    pub legacy_path: Option<PathBuf>,
    /// Post SwiftUI's distributed change notification after writes.
    pub notify: bool,
    baseline: Mutex<Baseline>,
    /// Hash of the bytes this process last read or wrote (`None` inside: the file was
    /// missing); the outer `None` until the first read. Lets the live reload ignore our own
    /// writes.
    last_seen: Mutex<Option<Option<u64>>>,
}

fn bytes_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The store at SwiftUI's real location (or the [`crate::app_paths::DATA_DIR_ENV`] override).
pub fn shared() -> &'static MissionPlanFile {
    static SHARED: std::sync::OnceLock<MissionPlanFile> = std::sync::OnceLock::new();
    SHARED.get_or_init(|| {
        MissionPlanFile::new(
            crate::app_paths::swift_secondary_support_dir().join(MISSION_PLANS_FILE),
            crate::app_paths::rust_state_dir(),
            Some(crate::planning::missions_file_path()),
        )
    })
}

enum DiskState {
    Missing,
    Loaded(Map<String, Value>),
    Unreadable,
}

impl MissionPlanFile {
    pub fn new(path: PathBuf, state_dir: PathBuf, legacy_path: Option<PathBuf>) -> Self {
        let notify = crate::app_paths::data_dir_override().is_none();
        Self {
            path,
            state_dir,
            legacy_path,
            notify,
            baseline: Mutex::new(Baseline::default()),
            last_seen: Mutex::new(None),
        }
    }

    fn remember_seen(&self, bytes: Option<&[u8]>) {
        *self.last_seen.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes.map(bytes_hash));
    }

    /// True when the file holds something other than what this process last read or wrote:
    /// SwiftUI, its MCP helper or the Rust MCP helper changed it. False before the first load.
    pub fn changed_since_last_seen(&self) -> bool {
        let Some(seen) = *self.last_seen.lock().unwrap_or_else(|e| e.into_inner()) else {
            return false;
        };
        std::fs::read(&self.path).ok().map(|b| bytes_hash(&b)) != seen
    }

    fn dir(&self) -> PathBuf {
        self.path.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    /// The SwiftUI bookmark recorded for `path` in the mission's `linkedFolderBookmarks`, as of
    /// the last load or save. Rust doesn't model bookmarks; the merge keeps them in the raw JSON.
    pub fn linked_folder_bookmark(&self, mission_id: &str, path: &str) -> Option<Vec<u8>> {
        let baseline = self.baseline.lock().unwrap_or_else(|e| e.into_inner());
        let (raw, _) = baseline.missions.get(mission_id)?;
        let text = raw.get("linkedFolderBookmarks")?.get(path)?.as_str()?;
        crate::swift_codec::base64_decode(text)
    }

    fn read_disk(&self) -> DiskState {
        let read = std::fs::read(&self.path);
        self.remember_seen(read.as_deref().ok());
        match read {
            Err(_) => DiskState::Missing,
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(map)) => DiskState::Loaded(map),
                _ => DiskState::Unreadable,
            },
        }
    }

    /// Loads the store, importing Rust's legacy `missions.json` on first use.
    pub fn load(&self) -> MissionPlanStore {
        self.migrate_legacy_once();
        let disk = {
            let _lease = crate::reservation_lock::acquire_folder_waiting(&self.dir(), LOCK_TIMEOUT).ok();
            self.read_disk()
        };
        let doc = match disk {
            DiskState::Loaded(map) => map,
            DiskState::Missing => Map::new(),
            DiskState::Unreadable => {
                eprintln!("[missions] {} is unreadable; it will be backed up before the next save", self.path.display());
                Map::new()
            }
        };
        let mut baseline = Baseline::default();
        let mut store = MissionPlanStore {
            missions: Vec::new(),
            quick_presets: Vec::new(),
        };
        for raw in doc.get("missions").and_then(Value::as_array).into_iter().flatten() {
            if let Some(mission) = mission_from_json(raw) {
                let rust = mission_compare_value(&mission);
                baseline.seen_missions.insert(mission.id.clone());
                baseline.missions.insert(mission.id.clone(), (raw.clone(), rust));
                store.missions.push(mission);
            }
        }
        let presets_raw = match doc.get("quickPresets").and_then(Value::as_array) {
            Some(items) => items.clone(),
            None => swift_default_presets_json(),
        };
        for raw in &presets_raw {
            if let Some(preset) = preset_from_json(raw) {
                let rust = serde_json::to_value(&preset).unwrap_or(Value::Null);
                baseline.seen_presets.insert(preset.id.clone());
                baseline.presets.insert(preset.id.clone(), (raw.clone(), rust));
                store.quick_presets.push(preset);
            }
        }
        store.sort_missions();
        *self.baseline.lock().unwrap_or_else(|e| e.into_inner()) = baseline;
        store
    }

    /// Saves `store`, merging with whatever is on disk now (see module docs).
    pub fn save(&self, store: &MissionPlanStore) -> anyhow::Result<()> {
        let dir = self.dir();
        std::fs::create_dir_all(&dir)?;
        let lease = crate::reservation_lock::acquire_folder_waiting(&dir, LOCK_TIMEOUT)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut doc = match self.read_disk() {
            DiskState::Loaded(map) => map,
            DiskState::Missing => Map::new(),
            DiskState::Unreadable => {
                let stamp = Utc::now().timestamp();
                let backup = dir.join(format!("mission_plans.corrupt-{stamp}.json"));
                let _ = std::fs::copy(&self.path, &backup);
                Map::new()
            }
        };
        let mut guard = self.baseline.lock().unwrap_or_else(|e| e.into_inner());
        let baseline = &mut *guard;

        let disk_missions: Vec<Value> = doc
            .get("missions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let missions = merge_items(
            &disk_missions,
            store.missions.iter().map(|m| (m.id.clone(), m)),
            &mut baseline.missions,
            &mut baseline.seen_missions,
            mission_compare_value,
            |m, base| mission_known_keys(m, base),
        );
        let disk_presets: Vec<Value> = match doc.get("quickPresets").and_then(Value::as_array) {
            Some(items) => items.clone(),
            None => swift_default_presets_json(),
        };
        let presets = merge_items(
            &disk_presets,
            store.quick_presets.iter().map(|p| (p.id.clone(), p)),
            &mut baseline.presets,
            &mut baseline.seen_presets,
            |p| serde_json::to_value(p).unwrap_or(Value::Null),
            |p, base| preset_known_keys(p, base),
        );
        doc.insert("schemaVersion".into(), json!(1));
        doc.insert("missions".into(), Value::Array(missions));
        doc.insert("quickPresets".into(), Value::Array(presets));
        let text = to_swift_json(&Value::Object(doc), SwiftJsonFormat::PRETTY_SORTED);
        // Opening a mission folder saves the store; when nothing changed, leave SwiftUI's file
        // (and its change notification) alone.
        if std::fs::read(&self.path).is_ok_and(|disk| disk == text.as_bytes()) {
            return Ok(());
        }
        write_atomic(&self.path, text.as_bytes())?;
        self.remember_seen(Some(text.as_bytes()));
        drop(guard);
        drop(lease);
        if self.notify {
            post_mission_plans_changed();
        }
        Ok(())
    }

    fn migrate_legacy_once(&self) {
        let Some(legacy) = self.legacy_path.clone() else {
            return;
        };
        crate::compat_migrations::run_once_in(&self.state_dir, MIGRATION_ID, || {
            let Ok(bytes) = std::fs::read(&legacy) else {
                return Ok(0);
            };
            let old: MissionPlanStore = serde_json::from_slice(&bytes)?;
            let imported = self.import_legacy(old)?;
            crate::compat_migrations::retire_legacy_file(&legacy)?;
            Ok(imported)
        });
    }

    /// Adds Rust missions (and custom quick presets) that SwiftUI doesn't have yet.
    fn import_legacy(&self, old: MissionPlanStore) -> anyhow::Result<usize> {
        let dir = self.dir();
        std::fs::create_dir_all(&dir)?;
        let _lease = crate::reservation_lock::acquire_folder_waiting(&dir, LOCK_TIMEOUT)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut doc = match self.read_disk() {
            DiskState::Loaded(map) => map,
            DiskState::Missing => Map::new(),
            DiskState::Unreadable => anyhow::bail!("mission_plans.json is unreadable; not importing over it"),
        };
        let mut missions = doc
            .get("missions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let existing: HashSet<String> = missions
            .iter()
            .filter_map(|m| m.get("id").and_then(Value::as_str).and_then(normalize_uuid))
            .collect();
        let mut imported = 0;
        for mut mission in old.missions {
            mission.normalize_contacts();
            if existing.contains(&swift_uuid(&mission.id)) {
                continue;
            }
            let base = Map::new();
            missions.push(Value::Object(mission_known_keys(&mission, &base)));
            imported += 1;
        }
        let mut presets = match doc.get("quickPresets").and_then(Value::as_array) {
            Some(items) => items.clone(),
            None => swift_default_presets_json(),
        };
        let preset_ids: HashSet<String> = presets
            .iter()
            .filter_map(|p| p.get("id").and_then(Value::as_str).and_then(normalize_uuid))
            .collect();
        for preset in old
            .quick_presets
            .iter()
            .filter(|p| !p.id.starts_with("preset-"))
        {
            if !preset_ids.contains(&swift_uuid(&preset.id)) {
                presets.push(Value::Object(preset_known_keys(preset, &Map::new())));
            }
        }
        doc.insert("schemaVersion".into(), json!(1));
        doc.insert("missions".into(), Value::Array(missions));
        doc.insert("quickPresets".into(), Value::Array(presets));
        let text = to_swift_json(&Value::Object(doc), SwiftJsonFormat::PRETTY_SORTED);
        write_atomic(&self.path, text.as_bytes())?;
        Ok(imported)
    }
}

/// The value used to detect Rust-side edits. Excludes the legacy `contact` mirror, whose
/// placeholder id is regenerated whenever contacts are normalized.
fn mission_compare_value(mission: &PlannedMission) -> Value {
    let mut value = serde_json::to_value(mission).unwrap_or(Value::Null);
    if let Some(map) = value.as_object_mut() {
        map.remove("contact");
    }
    value
}

/// Three-way merge of one item list (see module docs).
fn merge_items<'a, T: 'a>(
    disk: &[Value],
    rust: impl Iterator<Item = (String, &'a T)>,
    baseline: &mut HashMap<String, (Value, Value)>,
    seen: &mut HashSet<String>,
    to_rust_value: impl Fn(&T) -> Value,
    known_keys: impl Fn(&T, &Map<String, Value>) -> Map<String, Value>,
) -> Vec<Value> {
    let disk_by_id: HashMap<String, &Value> = disk
        .iter()
        .filter_map(|v| {
            let id = v.get("id").and_then(Value::as_str)?;
            Some((swift_uuid(id), v))
        })
        .collect();
    let mut out = Vec::new();
    let mut written: HashSet<String> = HashSet::new();
    for (id, item) in rust {
        let id = swift_uuid(&id);
        if !written.insert(id.clone()) {
            continue;
        }
        let rust_value = to_rust_value(item);
        let unchanged = baseline.get(&id).is_some_and(|(_, last)| *last == rust_value);
        if unchanged {
            // Untouched in Rust: keep the disk version (SwiftUI may have edited it), or honour
            // SwiftUI's deletion.
            if let Some(raw) = disk_by_id.get(&id) {
                out.push((*raw).clone());
                if let Some(entry) = baseline.get_mut(&id) {
                    entry.0 = (*raw).clone();
                }
            }
            continue;
        }
        let mut base = disk_by_id
            .get(&id)
            .and_then(|v| v.as_object().cloned())
            .or_else(|| baseline.get(&id).and_then(|(raw, _)| raw.as_object().cloned()))
            .unwrap_or_default();
        let known = known_keys(item, &base);
        crate::swift_codable::merge_known_keys(&mut base, known);
        let raw = Value::Object(base);
        baseline.insert(id.clone(), (raw.clone(), rust_value));
        seen.insert(id);
        out.push(raw);
    }
    // Items on disk this app never saw were added elsewhere meanwhile: keep them. Items it did
    // see but no longer has were deleted here.
    for raw in disk {
        let Some(id) = raw.get("id").and_then(Value::as_str).map(swift_uuid) else {
            out.push(raw.clone());
            continue;
        };
        if !written.contains(&id) && !seen.contains(&id) {
            out.push(raw.clone());
        }
    }
    out
}

/// Tells a running SwiftUI app to reload `mission_plans.json` (macOS only).
pub fn post_mission_plans_changed() {
    crate::mission_plans_file::post_changed();
}

/// A fresh mission id (uppercase UUID, as SwiftUI requires).
pub fn new_mission_id() -> String {
    new_uuid()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa-missions-{}", new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const SWIFT_CONTEXT: &str = r#"{
  "contacts" : [
    {
      "email" : "desk@example.com",
      "id" : "64B8B596-673B-4F68-88F7-9C703887A180",
      "name" : "Desk",
      "phone" : "",
      "role" : "Editor"
    }
  ],
  "futureKey" : {
    "nested" : true
  },
  "linkedAt" : "2026-12-20T14:53:15Z",
  "missionID" : "F81017B7-1F94-4401-8CE4-730B04DA82CC",
  "missionTitle" : "Cup final",
  "prioritizedPeople" : [
    {
      "category" : "Home",
      "id" : "0A0B0C0D-0000-4000-8000-000000000001",
      "knownPersonID" : "0A0B0C0D-0000-4000-8000-0000000000FF",
      "name" : "Kari Nordmann"
    }
  ],
  "scheduledEnd" : "2026-12-20T13:00:00Z",
  "scheduledStart" : "2026-12-20T11:00:00Z",
  "schemaVersion" : 1,
  "shootNotes" : "Gate B",
  "updatedAt" : "2026-12-20T14:53:15Z"
}"#;

    #[test]
    fn folder_context_round_trips_swift_schema_and_keeps_unknown_keys() {
        let folder = temp_dir();
        let path = crate::planning::folder_mission_context_path(&folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, SWIFT_CONTEXT).unwrap();

        let mut ctx = load_context_file(&path).unwrap();
        assert_eq!(ctx.mission_id, "F81017B7-1F94-4401-8CE4-730B04DA82CC");
        assert_eq!(ctx.prioritized_people[0].name, "Kari Nordmann");
        assert_eq!(
            ctx.prioritized_people[0].swift_known_person_id.as_deref(),
            Some("0A0B0C0D-0000-4000-8000-0000000000FF")
        );
        assert_eq!(ctx.scheduled_start.unwrap() / 1000, 1_797_764_400);
        assert_eq!(ctx.effective_contacts()[0].role, "Editor");

        // Writing back unchanged is byte-identical to SwiftUI's encoder output.
        save_context(&ctx, &folder).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), SWIFT_CONTEXT);

        ctx.shoot_notes = "Gate C".into();
        save_context(&ctx, &folder).unwrap();
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["shootNotes"], "Gate C");
        assert_eq!(written["futureKey"]["nested"], true);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn legacy_rust_context_is_read_and_healed() {
        let folder = temp_dir();
        let path = crate::planning::folder_mission_context_path(&folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"schema_version":1,"mission_id":"m-18c2-1","mission_title":"Old",
               "prioritized_people":[{"id":"p-1","name":"Ola","role":null,"category":null,"known_person_id":7}, "Kari"],
               "shoot_notes":"n","contact":null,"contacts":null,"linked_at":1766242395000,"updated_at":1766242395000}"#,
        )
        .unwrap();
        let ctx = load_context_file(&path).unwrap();
        assert_eq!(ctx.mission_id, swift_uuid("m-18c2-1"));
        assert_eq!(ctx.prioritized_people.len(), 2);
        assert_eq!(ctx.prioritized_people[0].known_person_id, Some(7));
        assert_eq!(ctx.linked_at, 1_766_242_395_000);
        save_context(&ctx, &folder).unwrap();
        let healed: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(healed.get("mission_id").is_none());
        assert_eq!(healed["missionID"], swift_uuid("m-18c2-1"));
        assert_eq!(healed["linkedAt"], "2025-12-20T14:53:15Z");
        assert!(normalize_uuid(healed["prioritizedPeople"][0]["id"].as_str().unwrap()).is_some());
        let _ = std::fs::remove_dir_all(&folder);
    }

    fn swift_plans() -> String {
        r##"{
  "missions" : [
    {
      "colorHex" : "#2563EB",
      "contact" : {"email" : "", "id" : "64B8B596-673B-4F68-88F7-9C703887A180", "name" : "", "phone" : "", "role" : ""},
      "contacts" : [],
      "createdAt" : "2026-12-20T14:53:15Z",
      "endDate" : "2026-12-20T13:00:00Z",
      "id" : "F81017B7-1F94-4401-8CE4-730B04DA82CC",
      "includeGPS" : false,
      "linkedFolderPaths" : [],
      "matchConfiguration" : {"awayTeamID" : "7FE3DB33-9A3F-4165-B84C-ACC82FE082BE", "awayTeamSnapshot" : {"name" : "Away"}, "mode" : "team"},
      "metadata" : {"city" : "Oslo", "genres" : [], "keywords" : ["football"], "mediaTopics" : [{"code" : "15054000"}], "personShown" : [], "title" : "Final"},
      "prioritizedPeople" : [],
      "schemaVersion" : 1,
      "shootNotes" : "",
      "startDate" : "2026-12-20T11:00:00Z",
      "title" : "Cup final",
      "updatedAt" : "2026-12-20T14:53:15Z"
    }
  ],
  "quickPresets" : [
    {"colorHex" : "#2563EB", "durationMinutes" : 90, "id" : "11111111-1111-1111-1111-111111111101", "keywords" : ["sports"], "matchMode" : "team", "shootNotes" : "", "title" : "Match"}
  ],
  "schemaVersion" : 1
}"##
        .to_string()
    }

    #[test]
    fn mission_plans_merge_preserves_swift_data() {
        let dir = temp_dir();
        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), None);
        std::fs::write(&file.path, swift_plans()).unwrap();

        let mut store = file.load();
        assert_eq!(store.missions.len(), 1);
        let m = &store.missions[0];
        assert_eq!(m.metadata.headline, "Final");
        assert_eq!(m.metadata.location_created.city, "Oslo");
        assert_eq!(m.match_team_ids, vec!["7FE3DB33-9A3F-4165-B84C-ACC82FE082BE".to_string()]);
        assert_eq!(store.quick_presets[0].duration_minutes, 90);

        // SwiftUI adds a mission after Rust loaded.
        let mut disk: Value = serde_json::from_str(&swift_plans()).unwrap();
        let mut added = disk["missions"][0].clone();
        added["id"] = json!("AAAAAAAA-0000-4000-8000-000000000002");
        added["title"] = json!("Added in SwiftUI");
        disk["missions"].as_array_mut().unwrap().push(added);
        std::fs::write(&file.path, serde_json::to_string(&disk).unwrap()).unwrap();

        // Rust edits its mission and creates a new one.
        store.missions[0].shoot_notes = "Bring 400mm".into();
        let mut fresh = PlannedMission::default();
        fresh.title = "From Rust".into();
        store.missions.push(fresh.clone());
        file.save(&store).unwrap();

        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file.path).unwrap()).unwrap();
        let missions = saved["missions"].as_array().unwrap();
        assert_eq!(missions.len(), 3);
        let edited = &missions[0];
        assert_eq!(edited["shootNotes"], "Bring 400mm");
        assert_eq!(edited["metadata"]["mediaTopics"][0]["code"], "15054000");
        assert_eq!(edited["matchConfiguration"]["awayTeamSnapshot"]["name"], "Away");
        assert_eq!(edited["createdAt"], "2026-12-20T14:53:15Z");
        assert!(missions.iter().any(|m| m["title"] == "Added in SwiftUI"));
        let rust_new = missions.iter().find(|m| m["title"] == "From Rust").unwrap();
        assert!(normalize_uuid(rust_new["id"].as_str().unwrap()).is_some());
        assert!(rust_new["startDate"].as_str().unwrap().ends_with('Z'));
        assert_eq!(saved["quickPresets"][0]["matchMode"], "team");
        assert_eq!(saved["quickPresets"][0]["shootNotes"], "");

        // A preset made in Rust carries the `shootNotes` SwiftUI's decoder requires.
        let mut store = file.load();
        store.quick_presets.push(crate::planning::QuickMissionPreset {
            id: "AAAAAAAA-0000-4000-8000-0000000000F1".into(),
            title: "Rust preset".into(),
            ..Default::default()
        });
        file.save(&store).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file.path).unwrap()).unwrap();
        let rust_preset = saved["quickPresets"].as_array().unwrap().iter().find(|p| p["title"] == "Rust preset").unwrap();
        assert_eq!(rust_preset["shootNotes"], "");

        // Deleting in Rust removes it; untouched missions stay byte-identical.
        let mut store = file.load();
        let before = std::fs::read_to_string(&file.path).unwrap();
        store.missions.retain(|m| m.title != "From Rust");
        file.save(&store).unwrap();
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&file.path).unwrap()).unwrap();
        assert_eq!(after["missions"].as_array().unwrap().len(), 2);
        let before: Value = serde_json::from_str(&before).unwrap();
        let by_id = |doc: &Value, id: &str| {
            doc["missions"].as_array().unwrap().iter().find(|m| m["id"] == id).cloned().unwrap()
        };
        for id in ["F81017B7-1F94-4401-8CE4-730B04DA82CC", "AAAAAAAA-0000-4000-8000-000000000002"] {
            assert_eq!(by_id(&before, id), by_id(&after, id));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn linked_folder_bookmarks_are_read_from_the_raw_mission() {
        let dir = temp_dir();
        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), None);
        let mut disk: Value = serde_json::from_str(&swift_plans()).unwrap();
        disk["missions"][0]["linkedFolderPaths"] = json!(["/Shoots/A", "/Shoots/B"]);
        disk["missions"][0]["linkedFolderBookmarks"] = json!({ "/Shoots/A": "Ym9va21hcms=" });
        std::fs::write(&file.path, serde_json::to_string(&disk).unwrap()).unwrap();
        let store = file.load();
        let id = &store.missions[0].id;
        assert_eq!(file.linked_folder_bookmark(id, "/Shoots/A"), Some(b"bookmark".to_vec()));
        assert_eq!(file.linked_folder_bookmark(id, "/Shoots/B"), None);
        assert_eq!(file.linked_folder_bookmark("no-such-mission", "/Shoots/A"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn editor_match_setups_save_as_edited() {
        let dir = temp_dir();
        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), None);
        std::fs::write(&file.path, swift_plans()).unwrap();
        let mut store = file.load();
        // The S18 editor picks only an away team: it must stay away, with its snapshot.
        let away = Team { id: "2B3C4D5E-2222-4B6C-9D0E-000000000202".into(), name: "Away FC".into(), ..Default::default() };
        let mut config = MissionMatchConfiguration::new(MatchMode::Team);
        config.set_team(TeamSide::Away, Some(&away));
        store.missions[0].match_team_ids = config.team_ids();
        store.missions[0].match_configuration = Some(config);
        file.save(&store).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file.path).unwrap()).unwrap();
        let written = &saved["missions"][0]["matchConfiguration"];
        assert!(written.get("homeTeamID").is_none() && written.get("homeTeamSnapshot").is_none());
        assert_eq!(written["awayTeamID"], "2B3C4D5E-2222-4B6C-9D0E-000000000202");
        assert_eq!(written["awayTeamSnapshot"]["name"], "Away FC");
        assert!(saved["missions"][0].get("rustMatchTeamIDs").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn own_writes_are_not_external_changes() {
        let dir = temp_dir();
        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), None);
        assert!(!file.changed_since_last_seen(), "nothing read yet");
        std::fs::write(&file.path, swift_plans()).unwrap();
        let mut store = file.load();
        assert!(!file.changed_since_last_seen());
        store.missions[0].shoot_notes = "Rust edit".into();
        file.save(&store).unwrap();
        assert!(!file.changed_since_last_seen(), "our own save");
        let mut disk: Value = serde_json::from_str(&std::fs::read_to_string(&file.path).unwrap()).unwrap();
        disk["missions"][0]["shootNotes"] = json!("SwiftUI edit");
        std::fs::write(&file.path, serde_json::to_string(&disk).unwrap()).unwrap();
        assert!(file.changed_since_last_seen());
        assert_eq!(file.load().missions[0].shoot_notes, "SwiftUI edit");
        assert!(!file.changed_since_last_seen());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn match_configuration_and_preset_match_mode_are_typed_and_lossless() {
        let dir = temp_dir();
        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), None);
        let mut disk: Value = serde_json::from_str(&swift_plans()).unwrap();
        disk["missions"][0]["matchConfiguration"]["futureKey"] = json!({"kept": true});
        std::fs::write(&file.path, serde_json::to_string(&disk).unwrap()).unwrap();

        let mut store = file.load();
        let config = store.missions[0].match_configuration.clone().unwrap();
        assert_eq!(config.mode, MatchMode::Team);
        assert_eq!(config.home_team_id, None);
        assert_eq!(config.team_ids(), vec!["7FE3DB33-9A3F-4165-B84C-ACC82FE082BE".to_string()]);
        assert_eq!(config.team(TeamSide::Away).unwrap().name, "Away");
        assert_eq!(config.extra["futureKey"], json!({"kept": true}));
        assert_eq!(store.quick_presets[0].match_mode, Some(MatchMode::Team));

        // Typed edit: switch to an event with a home startlist (ISO dates in this file).
        let mut team = Team {
            id: "1a2b3c4d-1111-4a5b-8c9d-000000000101".into(),
            name: "Startlist".into(),
            ..Team::default()
        };
        team.created_at = Some(Utc.with_ymd_and_hms(2026, 12, 1, 8, 0, 0).unwrap());
        let mut edited = config.clone();
        edited.mode = MatchMode::Event;
        edited.set_team(TeamSide::Home, Some(&team));
        store.missions[0].match_configuration = Some(edited);
        store.quick_presets[0].match_mode = None;
        let mut sports = store.create_from_preset(
            &QuickMissionPreset {
                match_mode: Some(MatchMode::Event),
                ..QuickMissionPreset::default()
            },
            NaiveDate::from_ymd_opt(2026, 12, 24).unwrap(),
            600,
        );
        assert_eq!(
            sports.match_configuration.as_ref().map(|c| c.mode),
            Some(MatchMode::Event)
        );
        sports.title = "Relay".into();
        store.upsert(sports);
        file.save(&store).unwrap();

        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file.path).unwrap()).unwrap();
        let mission = &saved["missions"][0]["matchConfiguration"];
        assert_eq!(mission["mode"], "event");
        assert_eq!(mission["homeTeamID"], "1A2B3C4D-1111-4A5B-8C9D-000000000101");
        assert_eq!(mission["homeTeamSnapshot"]["createdAt"], "2026-12-01T08:00:00Z");
        assert_eq!(mission["awayTeamSnapshot"]["name"], "Away");
        assert_eq!(mission["futureKey"], json!({"kept": true}));
        assert!(saved["quickPresets"][0].get("matchMode").is_none());
        let relay = saved["missions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["title"] == "Relay")
            .unwrap();
        assert_eq!(relay["matchConfiguration"], json!({"mode": "event"}));

        // The planning UI's team-id edits still drop only the snapshot of the changed side.
        let mut store = file.load();
        let m = &mut store.missions[0];
        assert_eq!(m.match_team_ids.len(), 2);
        m.match_team_ids[1] = "2B3C4D5E-2222-4B6C-9D0E-000000000202".into();
        file.save(&store).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file.path).unwrap()).unwrap();
        let config = &saved["missions"][0]["matchConfiguration"];
        assert_eq!(config["homeTeamSnapshot"]["name"], "Startlist");
        assert!(config.get("awayTeamSnapshot").is_none());
        assert_eq!(config["awayTeamID"], "2B3C4D5E-2222-4B6C-9D0E-000000000202");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_missions_json_is_imported_once() {
        let dir = temp_dir();
        let legacy = dir.join("missions.json");
        let mut old = MissionPlanStore::default();
        let mut m = PlannedMission::default();
        m.id = "m-legacy-1".into();
        m.title = "Legacy".into();
        m.date = "2026-03-01".into();
        m.start_minute = 600;
        m.end_minute = 720;
        old.missions.push(m);
        std::fs::write(&legacy, serde_json::to_vec(&old).unwrap()).unwrap();

        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), Some(legacy.clone()));
        let store = file.load();
        assert_eq!(store.missions.len(), 1);
        assert_eq!(store.missions[0].id, swift_uuid("m-legacy-1"));
        assert_eq!(store.missions[0].start_minute, 600);
        assert_eq!(store.missions[0].end_minute, 720);
        assert!(!legacy.exists());
        assert!(dir.join("missions.json.pre-swift-compat").exists());
        // SwiftUI defaults fill in quick presets.
        assert_eq!(store.quick_presets.len(), 3);

        // A restored legacy file is not imported again.
        std::fs::write(&legacy, serde_json::to_vec(&old).unwrap()).unwrap();
        let mut again = file.load();
        assert_eq!(again.missions.len(), 1);
        again.missions.clear();
        file.save(&again).unwrap();
        assert_eq!(file.load().missions.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn saving_an_unchanged_store_leaves_the_file_alone() {
        let dir = temp_dir();
        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), None);
        let mut store = file.load();
        store.missions.push(PlannedMission::default());
        file.save(&store).unwrap();
        let inode = |p: &Path| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap());
        let before = inode(&file.path);
        file.save(&file.load()).unwrap();
        assert_eq!(inode(&file.path), before, "an atomic rewrite would replace the file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Validates the decoder against a real SwiftUI file without touching it:
    /// `APA_REAL_MISSION_PLANS=<path> cargo test real_mission_plans -- --ignored`.
    #[test]
    #[ignore]
    fn real_mission_plans_round_trip_in_a_copy() {
        let Some(src) = std::env::var_os("APA_REAL_MISSION_PLANS") else {
            return;
        };
        let dir = temp_dir();
        let file = MissionPlanFile::new(dir.join(MISSION_PLANS_FILE), dir.join("state"), None);
        std::fs::copy(src, &file.path).unwrap();
        let original_text = std::fs::read_to_string(&file.path).unwrap();
        let original: Value = serde_json::from_str(&original_text).unwrap();
        let store = file.load();
        assert_eq!(store.missions.len(), original["missions"].as_array().unwrap().len());
        for mission in original["missions"].as_array().unwrap() {
            if let Some(config) = mission.get("matchConfiguration").filter(|c| !c.is_null()) {
                let typed = match_configuration_of(mission.as_object().unwrap()).unwrap();
                assert_eq!(&serde_json::to_value(&typed).unwrap(), config, "typed match setup is lossless");
            }
        }
        file.save(&store).unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&file.path).unwrap()).unwrap();
        assert_eq!(original["missions"], saved["missions"], "untouched missions must be unchanged");
        let saved_text = std::fs::read_to_string(&file.path).unwrap();
        if let Some(i) = original_text.bytes().zip(saved_text.bytes()).position(|(a, b)| a != b) {
            let lo = i.saturating_sub(40);
            let clean = |t: &str| t.get(lo..(i + 40).min(t.len())).unwrap_or("").chars()
                .map(|c| if c.is_alphabetic() { 'x' } else { c }).collect::<String>();
            panic!("differs at {i}: {:?} vs {:?}", clean(&original_text), clean(&saved_text));
        }
        assert_eq!(original_text.len(), saved_text.len());
        eprintln!("{} missions, {} presets round-tripped", store.missions.len(), store.quick_presets.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `APA_REAL_MISSION_CONTEXT=<path> cargo test real_mission_context -- --ignored`.
    #[test]
    #[ignore]
    fn real_mission_context_round_trips_in_a_copy() {
        let Some(src) = std::env::var_os("APA_REAL_MISSION_CONTEXT") else {
            return;
        };
        let folder = temp_dir();
        let path = crate::planning::folder_mission_context_path(&folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(src, &path).unwrap();
        let original = std::fs::read_to_string(&path).unwrap();
        let ctx = load_context_file(&path).expect("decodes");
        save_context(&ctx, &folder).unwrap();
        assert_eq!(original, std::fs::read_to_string(&path).unwrap());
        let _ = std::fs::remove_dir_all(&folder);
    }

}
