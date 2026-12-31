use crate::metadata::PhotoMetadata;
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Pre-defined mission color presets matching SwiftUI 3.0.0-beta.10 `MissionColorPreset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissionColorPreset {
    Blue,
    Teal,
    Purple,
    Orange,
    Green,
    Red,
}

impl MissionColorPreset {
    pub const ALL: [Self; 6] = [
        Self::Blue,
        Self::Teal,
        Self::Purple,
        Self::Orange,
        Self::Green,
        Self::Red,
    ];

    pub fn hex(self) -> &'static str {
        match self {
            Self::Blue => "2563EB",
            Self::Teal => "0D9488",
            Self::Purple => "7C3AED",
            Self::Orange => "EA580C",
            Self::Green => "16A34A",
            Self::Red => "DC2626",
        }
    }

    pub fn rgb(self) -> u32 {
        match self {
            Self::Blue => 0x2563eb,
            Self::Teal => 0x0d9488,
            Self::Purple => 0x7c3aed,
            Self::Orange => 0xea580c,
            Self::Green => 0x16a34a,
            Self::Red => 0xdc2626,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Blue => crate::tr!("Blue"),
            Self::Teal => crate::tr!("Teal"),
            Self::Purple => crate::tr!("Purple"),
            Self::Orange => crate::tr!("Orange"),
            Self::Green => crate::tr!("Green"),
            Self::Red => crate::tr!("Red"),
        }
    }
}

pub fn parse_mission_hex(hex: &str) -> u32 {
    let cleaned: String = hex.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if cleaned.len() == 6 {
        u32::from_str_radix(&cleaned, 16).unwrap_or(0x2563eb)
    } else {
        0x2563eb
    }
}

pub fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlanningSnapInterval {
    #[default]
    FifteenMinutes,
    ThirtyMinutes,
    SixtyMinutes,
}

impl PlanningSnapInterval {
    #[allow(dead_code)]
    pub const ALL: [Self; 3] = [Self::FifteenMinutes, Self::ThirtyMinutes, Self::SixtyMinutes];

    pub fn minutes(self) -> i32 {
        match self {
            Self::FifteenMinutes => 15,
            Self::ThirtyMinutes => 30,
            Self::SixtyMinutes => 60,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::FifteenMinutes => crate::tr!("15 min"),
            Self::ThirtyMinutes => crate::tr!("30 min"),
            Self::SixtyMinutes => crate::tr!("1 hr"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlanningTimelineHoursMode {
    #[default]
    Daytime,
    FullDay,
}

impl PlanningTimelineHoursMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Daytime => "06:00–24:00",
            Self::FullDay => "00:00–24:00",
        }
    }

    pub fn start_minute(self) -> i32 {
        match self {
            Self::Daytime => 6 * 60,
            Self::FullDay => 0,
        }
    }

    pub fn end_minute(self) -> i32 {
        24 * 60
    }

    pub fn total_minutes(self) -> i32 {
        self.end_minute() - self.start_minute()
    }

    pub fn ruler_hours(self) -> &'static [i32] {
        match self {
            Self::Daytime => &[6, 9, 12, 15, 18, 21],
            Self::FullDay => &[0, 3, 6, 9, 12, 15, 18, 21],
        }
    }
}

/// Contact, person and mission ids are uppercase UUIDs, as SwiftUI's `mission_plans.json` and
/// `mission_context.json` require.
fn generate_contact_id() -> String {
    crate::swift_codable::new_uuid()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MissionContact {
    #[serde(default = "generate_contact_id")]
    pub id: String,
    pub name: String,
    pub role: String,
    pub email: String,
    pub phone: String,
}

impl Default for MissionContact {
    fn default() -> Self {
        Self {
            id: generate_contact_id(),
            name: String::new(),
            role: String::new(),
            email: String::new(),
            phone: String::new(),
        }
    }
}

impl MissionContact {
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty()
            && self.role.trim().is_empty()
            && self.email.trim().is_empty()
            && self.phone.trim().is_empty()
    }

    pub fn display_summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.name.trim().is_empty() {
            parts.push(self.name.trim().to_string());
        }
        if !self.role.trim().is_empty() {
            parts.push(self.role.trim().to_string());
        }
        if parts.is_empty() && !self.email.trim().is_empty() {
            parts.push(self.email.trim().to_string());
        }
        if parts.is_empty() && !self.phone.trim().is_empty() {
            parts.push(self.phone.trim().to_string());
        }
        parts.join(" · ")
    }

    /// Compares two contact lists by user-facing fields (ignoring synthetic IDs from legacy JSON).
    pub fn has_same_content(lhs: &[Self], rhs: &[Self]) -> bool {
        lhs.len() == rhs.len()
            && lhs.iter().zip(rhs.iter()).all(|(a, b)| {
                a.name == b.name
                    && a.role == b.role
                    && a.phone == b.phone
                    && a.email == b.email
            })
    }
}

/// A prioritized person attached to a planned mission or shoot folder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct MissionPerson {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub category: Option<String>,
    pub known_person_id: Option<u64>,
    /// SwiftUI Known People UUID (`MissionPerson.knownPersonID`), kept so it round-trips.
    pub swift_known_person_id: Option<String>,
}

impl Default for MissionPerson {
    fn default() -> Self {
        Self {
            id: generate_person_id(),
            name: String::new(),
            role: None,
            category: None,
            known_person_id: None,
            swift_known_person_id: None,
        }
    }
}

impl MissionPerson {
    pub fn new(
        name: impl Into<String>,
        role: Option<String>,
        category: Option<String>,
    ) -> Self {
        let trimmed_name = name.into().trim().to_string();
        let trimmed_role = role
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        let trimmed_cat = category
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        Self {
            id: generate_person_id(),
            name: trimmed_name,
            role: trimmed_role,
            category: trimmed_cat,
            known_person_id: None,
            swift_known_person_id: None,
        }
    }

    #[allow(dead_code)]
    pub fn display_label(&self) -> String {
        if let Some(ref role) = self.role
            && !role.is_empty()
        {
            return format!("{} — {}", self.name, role);
        }
        if let Some(ref cat) = self.category
            && !cat.is_empty()
        {
            return format!("{} ({})", self.name, cat);
        }
        self.name.clone()
    }
}

fn generate_person_id() -> String {
    crate::swift_codable::new_uuid()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MissionPersonCompat {
    Rich(MissionPerson),
    Legacy(String),
}

fn deserialize_prioritized_people<'de, D>(deserializer: D) -> Result<Vec<MissionPerson>, D::Error>
where
    D: Deserializer<'de>,
{
    let items: Vec<MissionPersonCompat> = Vec::deserialize(deserializer)?;
    Ok(items
        .into_iter()
        .filter_map(|item| match item {
            MissionPersonCompat::Rich(mut p) => {
                p.name = p.name.trim().to_string();
                if p.name.is_empty() {
                    None
                } else {
                    if p.id.is_empty() {
                        p.id = generate_person_id();
                    }
                    Some(p)
                }
            }
            MissionPersonCompat::Legacy(s) => {
                let t = s.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(MissionPerson::new(t, None, None))
                }
            }
        })
        .collect())
}

pub fn normalize_person_key(value: &str) -> String {
    value.trim().to_lowercase()
}

/// Parses plain-text or TSV/CSV lists of people (e.g. `Henrik Bjørdal — Vålerenga`)
/// and merges them into an existing `Vec<MissionPerson>` with case-insensitive deduplication.
pub fn parse_mission_people_list(
    text: &str,
    existing: &[MissionPerson],
    category: Option<&str>,
) -> Vec<MissionPerson> {
    let mut result = existing.to_vec();
    let mut seen: HashSet<String> = existing
        .iter()
        .map(|p| normalize_person_key(&p.name))
        .collect();
    let effective_cat = category
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let cleaned = text.trim_start_matches('\u{feff}');
    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let (name, role) = split_person_name_and_role(line);
        if name.is_empty() {
            continue;
        }
        let key = normalize_person_key(&name);
        if seen.contains(&key) {
            if let Some(existing_person) = result
                .iter_mut()
                .find(|p| normalize_person_key(&p.name) == key)
            {
                if let Some(r) = role
                    && existing_person.role.is_none()
                {
                    existing_person.role = Some(r);
                }
                if let Some(ref c) = effective_cat
                    && existing_person.category.is_none()
                {
                    existing_person.category = Some(c.clone());
                }
            }
            continue;
        }
        seen.insert(key);
        result.push(MissionPerson::new(name, role, effective_cat.clone()));
    }
    result
}

/// Merges already-canonical names (such as Structured Person Shown or Quick List entries)
/// without splitting on commas/dashes or skipping `#`-prefixed strings.
pub fn merge_structured_people_names(
    names: &[String],
    existing: &[MissionPerson],
    category: Option<&str>,
) -> Vec<MissionPerson> {
    let mut result = existing.to_vec();
    let mut seen: HashSet<String> = existing
        .iter()
        .map(|p| normalize_person_key(&p.name))
        .collect();
    let effective_cat = category
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    for raw_name in names {
        let name = raw_name.trim();
        if name.is_empty() {
            continue;
        }
        let key = normalize_person_key(name);
        if seen.contains(&key) {
            if let Some(ref cat) = effective_cat
                && let Some(existing_person) = result
                    .iter_mut()
                    .find(|p| normalize_person_key(&p.name) == key)
                && existing_person.category.is_none()
            {
                existing_person.category = Some(cat.clone());
            }
            continue;
        }
        seen.insert(key);
        result.push(MissionPerson::new(name, None, effective_cat.clone()));
    }
    result
}

fn split_person_name_and_role(line: &str) -> (String, Option<String>) {
    for sep in [" — ", " – ", " - ", "\t", ";", ","] {
        if let Some((left, right)) = line.split_once(sep) {
            let name = left.trim().to_string();
            let role = right.trim().to_string();
            return (
                name,
                if role.is_empty() { None } else { Some(role) },
            );
        }
    }
    (line.trim().to_string(), None)
}

/// Category bucket for grouped display of prioritized people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionPeopleCategoryBucket {
    pub key: String,
    pub title: String,
    pub is_uncategorized: bool,
    pub people: Vec<MissionPerson>,
}

/// Group prioritized people by `category` in order of first appearance, with `"Individual"` fallback.
pub fn group_mission_people_by_category(people: &[MissionPerson]) -> Vec<MissionPeopleCategoryBucket> {
    if people.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, (String, Vec<MissionPerson>)> = HashMap::new();
    let mut uncategorized: Vec<MissionPerson> = Vec::new();

    for person in people {
        if let Some(cat) = person.category.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let key = normalize_person_key(cat);
            if let Some((_, list)) = grouped.get_mut(&key) {
                list.push(person.clone());
            } else {
                order.push(key.clone());
                grouped.insert(key, (cat.to_string(), vec![person.clone()]));
            }
        } else {
            uncategorized.push(person.clone());
        }
    }

    let mut result: Vec<MissionPeopleCategoryBucket> = order
        .into_iter()
        .filter_map(|key| {
            let (title, people) = grouped.remove(&key)?;
            Some(MissionPeopleCategoryBucket {
                key: format!("cat:{key}"),
                title,
                is_uncategorized: false,
                people,
            })
        })
        .collect();
    if !uncategorized.is_empty() {
        result.push(MissionPeopleCategoryBucket {
            key: "uncategorized".to_string(),
            title: crate::tr!("Individual").to_string(),
            is_uncategorized: true,
            people: uncategorized,
        });
    }
    result
}

/// Match kind for priority-preserving suggestions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrioritizedMatchKind {
    Prioritized,
    Prefix,
    Substring,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrioritizedSuggestion {
    pub canonical: String,
    pub match_kind: PrioritizedMatchKind,
    pub badge: Option<String>,
    pub is_dimmed: bool,
}

/// Priority-preserving suggestions for folder-linked Mission & Roster people (matching SwiftUI
/// `ApprovedListService.prioritizedSuggestions`):
/// - Empty `prefix` returns ONLY prioritized entries (unused before dimmed) without dumping global lists.
/// - Non-empty `prefix` pins matching prioritized entries ahead of alphabetically sorted matches from `other`.
#[cfg(test)]
pub fn prioritized_suggestions(
    prefix: &str,
    prioritized: &[(String, Option<String>)],
    other: &[String],
    excluding_normalized: &HashSet<String>,
    dimmed_normalized: &HashSet<String>,
    limit: usize,
) -> Vec<PrioritizedSuggestion> {
    let with_codes: Vec<(String, Option<String>, Vec<String>)> =
        prioritized.iter().map(|(name, badge)| (name.clone(), badge.clone(), Vec::new())).collect();
    prioritized_suggestions_with_codes(prefix, &with_codes, other, excluding_normalized, dimmed_normalized, limit)
}

/// [`prioritized_suggestions`] with shortcut codes per prioritized entry (slot numbers such as
/// `"1"`, roster tags such as `"vg7"` / `"h7"`), matching SwiftUI
/// `prioritizedSuggestions(prefix:prioritizedWithCodes:)`: a typed code (optionally `@`-led)
/// pins exact code matches first, then code prefixes, then name prefix and substring matches.
pub fn prioritized_suggestions_with_codes(
    prefix: &str,
    prioritized: &[(String, Option<String>, Vec<String>)],
    other: &[String],
    excluding_normalized: &HashSet<String>,
    dimmed_normalized: &HashSet<String>,
    limit: usize,
) -> Vec<PrioritizedSuggestion> {
    if limit == 0 {
        return Vec::new();
    }
    let p = normalize_person_key(prefix);
    let code_query = prefix.trim().to_lowercase().trim_start_matches('@').to_string();

    let mut seen = HashSet::new();
    let mut unique_prioritized: Vec<(String, String, Option<String>, bool, Vec<String>)> = Vec::new();
    for (name, badge, codes) in prioritized {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_person_key(trimmed);
        if excluding_normalized.contains(&norm) || !seen.insert(norm.clone()) {
            continue;
        }
        let clean_codes: Vec<String> =
            codes.iter().map(|c| c.to_lowercase()).filter(|c| !c.is_empty()).collect();
        unique_prioritized.push((
            trimmed.to_string(),
            norm.clone(),
            badge.clone(),
            dimmed_normalized.contains(&norm),
            clean_codes,
        ));
    }

    if p.is_empty() {
        let mut active: Vec<PrioritizedSuggestion> = Vec::new();
        let mut dimmed: Vec<PrioritizedSuggestion> = Vec::new();
        for (name, _, badge, is_dimmed, _) in unique_prioritized {
            let s = PrioritizedSuggestion {
                canonical: name,
                match_kind: PrioritizedMatchKind::Prioritized,
                badge,
                is_dimmed,
            };
            if is_dimmed {
                dimmed.push(s);
            } else {
                active.push(s);
            }
        }
        active.extend(dimmed);
        active.truncate(limit);
        return active;
    }

    let mut exact_code = Vec::new();
    let mut prefix_code = Vec::new();
    let mut pri_prefix = Vec::new();
    let mut pri_dimmed_prefix = Vec::new();
    let mut pri_sub = Vec::new();
    let mut pri_dimmed_sub = Vec::new();

    for (name, norm, badge, is_dimmed, codes) in unique_prioritized {
        let code_hit = |exact: bool| {
            !code_query.is_empty()
                && codes.iter().any(|c| if exact { *c == code_query } else { c.starts_with(&code_query) })
        };
        if code_hit(true) || code_hit(false) {
            let s = PrioritizedSuggestion {
                canonical: name,
                match_kind: PrioritizedMatchKind::Prioritized,
                badge,
                is_dimmed,
            };
            if code_hit(true) {
                exact_code.push(s);
            } else {
                prefix_code.push(s);
            }
        } else if norm.starts_with(&p) {
            let s = PrioritizedSuggestion {
                canonical: name,
                match_kind: PrioritizedMatchKind::Prefix,
                badge,
                is_dimmed,
            };
            if is_dimmed {
                pri_dimmed_prefix.push(s);
            } else {
                pri_prefix.push(s);
            }
        } else if norm.contains(&p) {
            let s = PrioritizedSuggestion {
                canonical: name,
                match_kind: PrioritizedMatchKind::Substring,
                badge,
                is_dimmed,
            };
            if is_dimmed {
                pri_dimmed_sub.push(s);
            } else {
                pri_sub.push(s);
            }
        }
    }

    let mut results = Vec::new();
    for batch in [exact_code, prefix_code, pri_prefix, pri_dimmed_prefix, pri_sub, pri_dimmed_sub] {
        for item in batch {
            results.push(item);
            if results.len() >= limit {
                return results;
            }
        }
    }

    let remaining = limit - results.len();
    let mut other_prefix = Vec::new();
    let mut other_sub = Vec::new();
    for raw in other {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_person_key(trimmed);
        if excluding_normalized.contains(&norm) || !seen.insert(norm.clone()) {
            continue;
        }
        if norm.starts_with(&p) {
            other_prefix.push(trimmed.to_string());
        } else if norm.contains(&p) {
            other_sub.push(trimmed.to_string());
        }
    }
    other_prefix.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    other_sub.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));

    for name in other_prefix.into_iter().take(remaining) {
        results.push(PrioritizedSuggestion {
            canonical: name,
            match_kind: PrioritizedMatchKind::Prefix,
            badge: None,
            is_dimmed: false,
        });
        if results.len() >= limit {
            return results;
        }
    }
    for name in other_sub {
        if results.len() >= limit {
            break;
        }
        results.push(PrioritizedSuggestion {
            canonical: name,
            match_kind: PrioritizedMatchKind::Substring,
            badge: None,
            is_dimmed: false,
        });
    }
    results
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlannedMission {
    pub id: String,
    pub title: String,
    /// ISO-like local date "YYYY-MM-DD"
    pub date: String,
    /// Start minute from 00:00 (0..1425)
    pub start_minute: i32,
    /// End minute from 00:00 (15..1440)
    pub end_minute: i32,
    pub color_hex: String,
    pub metadata: PhotoMetadata,
    pub include_gps: bool,
    #[serde(deserialize_with = "deserialize_prioritized_people")]
    pub prioritized_people: Vec<MissionPerson>,
    /// Home/away team ids, derived from `match_configuration` (`team_ids()`), or legacy
    /// non-UUID ids of teams from older Rust builds.
    pub match_team_ids: Vec<String>,
    /// SwiftUI `matchConfiguration`: mode, team ids and team snapshots, stored losslessly. The
    /// planning editor edits it, and it seeds linked folders' `.face_data/match_roster.json`
    /// ([`crate::mission_match_seed`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_configuration: Option<crate::mission_compat::MissionMatchConfiguration>,
    pub shoot_notes: String,
    /// Legacy primary contact person (kept synced for backward compatibility with older JSON).
    pub contact: MissionContact,
    /// All contact people attached to this assignment (private — never written to IPTC/XMP).
    pub contacts: Vec<MissionContact>,
    pub linked_folder_paths: Vec<String>,
    pub updated_at: i64,
}

impl Default for PlannedMission {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            id: generate_mission_id(),
            title: "New Mission".to_string(),
            date: today.format("%Y-%m-%d").to_string(),
            // 2-hour default mission duration (PR #149)
            start_minute: 12 * 60,
            end_minute: 14 * 60,
            color_hex: MissionColorPreset::Blue.hex().to_string(),
            metadata: PhotoMetadata::default(),
            include_gps: true,
            prioritized_people: Vec::new(),
            match_team_ids: Vec::new(),
            match_configuration: None,
            shoot_notes: String::new(),
            contact: MissionContact::default(),
            contacts: Vec::new(),
            linked_folder_paths: Vec::new(),
            updated_at: now_unix_ms(),
        }
    }
}

impl PlannedMission {
    /// Ensure `contacts` and legacy `contact` stay mutually synchronized after deserialization or edits.
    pub fn normalize_contacts(&mut self) {
        if self.contacts.is_empty() && !self.contact.is_empty() {
            self.contacts.push(self.contact.clone());
        }
        for c in &mut self.contacts {
            if c.id.trim().is_empty() {
                c.id = generate_contact_id();
            }
        }
        self.contact = self
            .non_empty_contacts()
            .into_iter()
            .next()
            .or_else(|| self.contacts.first().cloned())
            .unwrap_or_default();
    }

    pub fn non_empty_contacts(&self) -> Vec<MissionContact> {
        if !self.contacts.is_empty() {
            self.contacts
                .iter()
                .filter(|c| !c.is_empty())
                .cloned()
                .collect()
        } else if !self.contact.is_empty() {
            vec![self.contact.clone()]
        } else {
            Vec::new()
        }
    }

    pub fn parsed_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(&self.date, "%Y-%m-%d").ok()
    }

    pub fn display_title(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() && t != "New Mission" {
            t.to_string()
        } else if !self.metadata.headline.trim().is_empty() {
            self.metadata.headline.trim().to_string()
        } else if t == "New Mission" {
            // Stored placeholder title (stays English in data), shown in the UI language.
            crate::tr!("New Mission").to_string()
        } else {
            crate::tr!("Untitled Mission").to_string()
        }
    }

    /// Updates `title` and keeps `metadata.headline` synced when Headline was empty or matched `title`.
    pub fn update_title(&mut self, new_value: &str) {
        let prev_title = self.title.trim().to_string();
        let prev_hl = self.metadata.headline.trim().to_string();
        self.title = new_value.to_string();
        if prev_hl.is_empty() || prev_hl == prev_title {
            self.metadata.headline = if new_value.trim().is_empty() {
                String::new()
            } else {
                new_value.to_string()
            };
        }
    }

    /// Updates `metadata.headline` and keeps `title` synced when Title was empty, default, or matched Headline.
    pub fn update_headline(&mut self, new_value: &str) {
        let prev_hl = self.metadata.headline.trim().to_string();
        let prev_title = self.title.trim().to_string();
        self.metadata.headline = new_value.to_string();
        if prev_title.is_empty() || prev_title == "New Mission" || prev_title == prev_hl {
            self.title = new_value.to_string();
        }
    }

    /// Returns the IPTC metadata that should be stamped on ingest or manual apply.
    /// Per-image `person_shown` is ALWAYS stripped (never stamped globally onto an entire shoot),
    /// and GPS is stripped unless `include_gps` is enabled.
    pub fn effective_metadata_for_ingest(&self) -> PhotoMetadata {
        let mut copy = self.metadata.clone();
        copy.person_shown.clear();
        if !self.include_gps {
            copy.gps_latitude = None;
            copy.gps_longitude = None;
            copy.gps_altitude = None;
        }
        copy
    }

    pub fn make_folder_context(&self, linked_at: i64) -> FolderMissionContext {
        let active_contacts = self.non_empty_contacts();
        let (scheduled_start, scheduled_end) = crate::mission_compat::mission_schedule_unix_ms(self);
        FolderMissionContext {
            schema_version: FolderMissionContext::CURRENT_SCHEMA_VERSION,
            mission_id: self.id.clone(),
            mission_title: self.display_title(),
            scheduled_start: Some(scheduled_start),
            scheduled_end: Some(scheduled_end),
            prioritized_people: self.prioritized_people.clone(),
            shoot_notes: self.shoot_notes.clone(),
            contact: active_contacts.first().cloned(),
            contacts: if active_contacts.is_empty() {
                None
            } else {
                Some(active_contacts)
            },
            linked_at,
            updated_at: if self.updated_at > 0 {
                self.updated_at
            } else {
                linked_at
            },
        }
    }

    pub fn is_ingested(&self) -> bool {
        !self.linked_folder_paths.is_empty()
    }

    pub fn time_range_label(&self) -> String {
        format!(
            "{}–{}",
            format_minute_hhmm(self.start_minute),
            format_minute_hhmm(self.end_minute)
        )
    }

    pub fn sidebar_subtitle(&self) -> String {
        let day_str = self
            .parsed_date()
            .map(|d| d.format("%a %e").to_string())
            .unwrap_or_else(|| self.date.clone());
        let mut s = format!("{} · {}", day_str.trim(), self.time_range_label());
        let venue = self.metadata.location_created.sublocation.trim();
        if !venue.is_empty() {
            s.push_str(" · ");
            s.push_str(venue);
        } else {
            let city = self.metadata.location_created.city.trim();
            if !city.is_empty() {
                s.push_str(" · ");
                s.push_str(city);
            }
        }
        s
    }

    pub fn duplicated(&self) -> Self {
        let duration = (self.end_minute - self.start_minute).max(15);
        let base_date = self
            .parsed_date()
            .unwrap_or_else(|| Local::now().date_naive());
        let (new_date, new_start, new_end) = if self.end_minute + duration <= 24 * 60 {
            (base_date, self.end_minute, self.end_minute + duration)
        } else {
            (
                base_date + Duration::days(1),
                self.start_minute,
                (self.start_minute + duration).min(24 * 60),
            )
        };
        let mut copy = self.clone();
        copy.id = generate_mission_id();
        copy.date = new_date.format("%Y-%m-%d").to_string();
        copy.start_minute = new_start;
        copy.end_minute = new_end;
        copy.linked_folder_paths.clear();
        copy.updated_at = now_unix_ms();
        copy
    }

    /// Creates a copy with a fresh ID and no linked folders shifted by whole days, preserving time & duration.
    pub fn copied_by_days(&self, delta_days: i64) -> Self {
        let base_date = self
            .parsed_date()
            .unwrap_or_else(|| Local::now().date_naive());
        self.copied_to_day(base_date + Duration::days(delta_days))
    }

    /// Creates a copy with a fresh ID and no linked folders on `target_day`, preserving time & duration.
    pub fn copied_to_day(&self, target_day: NaiveDate) -> Self {
        let mut copy = self.clone();
        copy.id = generate_mission_id();
        copy.date = target_day.format("%Y-%m-%d").to_string();
        copy.linked_folder_paths.clear();
        copy.updated_at = now_unix_ms();
        copy
    }

    /// Moves this mission onto `target_day` while preserving its ID, time-of-day, and duration.
    pub fn moved_to_day(&self, target_day: NaiveDate) -> Self {
        let mut moved = self.clone();
        moved.date = target_day.format("%Y-%m-%d").to_string();
        moved.updated_at = now_unix_ms();
        moved
    }

    pub fn shift_days(&mut self, delta_days: i64) {
        if let Some(d) = self.parsed_date() {
            self.date = (d + Duration::days(delta_days))
                .format("%Y-%m-%d")
                .to_string();
        }
    }
}

// ---------------------------------------------------------------------------
// Per-Folder Private Mission Context (<folder>/.photo_metadata/mission_context.json)
// ---------------------------------------------------------------------------

/// Private context attached to a shoot folder (prioritized people, notes, contact).
/// Stored as open JSON inside `<folder>/.photo_metadata/mission_context.json` so it travels
/// with the folder across renames/moves, survives `.face_data` deletion, and is NEVER written
/// into IPTC/XMP metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct FolderMissionContext {
    pub schema_version: u32,
    pub mission_id: String,
    pub mission_title: String,
    /// Scheduled mission start/end (Unix ms), SwiftUI `scheduledStart` / `scheduledEnd`.
    pub scheduled_start: Option<i64>,
    pub scheduled_end: Option<i64>,
    #[serde(deserialize_with = "deserialize_prioritized_people")]
    pub prioritized_people: Vec<MissionPerson>,
    pub shoot_notes: String,
    /// Legacy primary contact person (retained for backward compatibility with older sidecars).
    pub contact: Option<MissionContact>,
    /// All contact people attached to this mission.
    pub contacts: Option<Vec<MissionContact>>,
    pub linked_at: i64,
    pub updated_at: i64,
}

impl Default for FolderMissionContext {
    fn default() -> Self {
        let now = now_unix_ms();
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            mission_id: generate_mission_id(),
            mission_title: String::new(),
            scheduled_start: None,
            scheduled_end: None,
            prioritized_people: Vec::new(),
            shoot_notes: String::new(),
            contact: None,
            contacts: None,
            linked_at: now,
            updated_at: now,
        }
    }
}

impl FolderMissionContext {
    pub const CURRENT_SCHEMA_VERSION: u32 = 1;
    pub const DIR_NAME: &'static str = ".photo_metadata";
    pub const FILE_NAME: &'static str = "mission_context.json";

    /// Non-empty contacts for this folder, falling back to legacy single `contact` if `contacts` is absent.
    pub fn effective_contacts(&self) -> Vec<MissionContact> {
        if let Some(ref list) = self.contacts {
            return list.iter().filter(|c| !c.is_empty()).cloned().collect();
        }
        if let Some(ref c) = self.contact
            && !c.is_empty()
        {
            return vec![c.clone()];
        }
        Vec::new()
    }

    #[allow(dead_code)]
    pub fn prioritized_person_names(&self) -> Vec<String> {
        self.prioritized_people
            .iter()
            .map(|p| p.name.clone())
            .collect()
    }
}

pub fn folder_mission_context_path(folder: &Path) -> PathBuf {
    folder
        .join(FolderMissionContext::DIR_NAME)
        .join(FolderMissionContext::FILE_NAME)
}

pub fn legacy_folder_mission_context_path(folder: &Path) -> PathBuf {
    folder
        .join(".face_data")
        .join(FolderMissionContext::FILE_NAME)
}

/// Writes SwiftUI's `FolderMissionContext` schema under the folder reservation, keeping keys
/// this app doesn't model (see `crate::mission_compat`).
pub fn save_folder_mission_context(ctx: &FolderMissionContext, folder: &Path) -> std::io::Result<()> {
    crate::mission_compat::save_context(ctx, folder)
}

/// The existing folder a stored link points to, like SwiftUI `resolveLinkedFolder`: the path
/// itself when it's a directory, otherwise wherever its bookmark resolves, if that's a
/// directory. `None` when neither exists (e.g. the drive isn't mounted).
fn resolve_linked_folder(path: &str, bookmark: impl FnOnce() -> Option<Vec<u8>>) -> Option<PathBuf> {
    let direct = Path::new(path);
    if direct.is_dir() {
        return Some(direct.canonicalize().unwrap_or_else(|_| direct.to_path_buf()));
    }
    let resolved = crate::swift_bookmark::bookmark_path(&bookmark()?)?;
    resolved
        .is_dir()
        .then(|| resolved.canonicalize().unwrap_or(resolved))
}

fn load_folder_mission_context_direct(folder: &Path) -> Option<FolderMissionContext> {
    let primary = folder_mission_context_path(folder);
    if let Some(ctx) = crate::mission_compat::load_context_file(&primary) {
        return Some(ctx);
    }
    // Transparently read and migrate legacy `.face_data/mission_context.json` sidecars.
    let legacy = legacy_folder_mission_context_path(folder);
    if let Some(ctx) = crate::mission_compat::load_context_file(&legacy) {
        let _ = save_folder_mission_context(&ctx, folder);
        return Some(ctx);
    }
    None
}

/// Resolves the shoot folder owning `folder`'s mission context. For `RAW`/`JPEG`/`JPG` subfolders
/// that lack their own sidecar, falls back to the parent shoot folder.
pub fn load_folder_mission_context_with_owner(
    folder: &Path,
) -> Option<(FolderMissionContext, PathBuf)> {
    if let Some(direct) = load_folder_mission_context_direct(folder) {
        return Some((direct, folder.to_path_buf()));
    }
    let name = folder
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(name.as_str(), "raw" | "jpeg" | "jpg")
        && let Some(parent) = folder.parent()
        && parent != folder
        && let Some(inherited) = load_folder_mission_context_direct(parent)
    {
        return Some((inherited, parent.to_path_buf()));
    }
    None
}

pub fn remove_folder_mission_context(folder: &Path) {
    for p in [
        folder_mission_context_path(folder),
        legacy_folder_mission_context_path(folder),
    ] {
        if p.exists() {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub fn format_minute_hhmm(minute: i32) -> String {
    let clamped = minute.clamp(0, 24 * 60);
    let h = clamped / 60;
    let m = clamped % 60;
    format!("{h:02}:{m:02}")
}

pub fn generate_mission_id() -> String {
    crate::mission_compat::new_mission_id()
}

/// User-editable Quick Mission Preset persisted in `MissionPlanStore` (PR #149).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct QuickMissionPreset {
    pub id: String,
    pub title: String,
    pub duration_minutes: i32,
    pub color_hex: String,
    pub default_event: String,
    pub default_keywords: Vec<String>,
    /// SwiftUI `matchMode`: missions made from this preset start with a match setup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_mode: Option<crate::match_roster::MatchMode>,
}

impl Default for QuickMissionPreset {
    fn default() -> Self {
        Self {
            id: format!("qmp-{}", now_unix_ms()),
            title: "Press Assignment".to_string(),
            duration_minutes: 120,
            color_hex: MissionColorPreset::Blue.hex().to_string(),
            default_event: String::new(),
            default_keywords: Vec::new(),
            match_mode: None,
        }
    }
}

pub fn default_quick_mission_presets() -> Vec<QuickMissionPreset> {
    vec![
        QuickMissionPreset {
            id: "preset-press".to_string(),
            title: "Press Conference".to_string(),
            duration_minutes: 120,
            color_hex: MissionColorPreset::Blue.hex().to_string(),
            default_event: "Press Conference".to_string(),
            default_keywords: vec!["press conference".to_string(), "news".to_string()],
            match_mode: None,
        },
        QuickMissionPreset {
            id: "preset-sports".to_string(),
            title: "Sports Match".to_string(),
            duration_minutes: 120,
            color_hex: MissionColorPreset::Green.hex().to_string(),
            default_event: "Match".to_string(),
            default_keywords: vec!["sports".to_string()],
            match_mode: Some(crate::match_roster::MatchMode::Team),
        },
        QuickMissionPreset {
            id: "preset-portrait".to_string(),
            title: "Portrait Session".to_string(),
            duration_minutes: 60,
            color_hex: MissionColorPreset::Purple.hex().to_string(),
            default_event: "Portrait".to_string(),
            default_keywords: vec!["portrait".to_string()],
            match_mode: None,
        },
        QuickMissionPreset {
            id: "preset-breaking".to_string(),
            title: "Breaking News".to_string(),
            duration_minutes: 120,
            color_hex: MissionColorPreset::Red.hex().to_string(),
            default_event: "Breaking News".to_string(),
            default_keywords: vec!["breaking news".to_string()],
            match_mode: None,
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MissionPlanStore {
    pub missions: Vec<PlannedMission>,
    pub quick_presets: Vec<QuickMissionPreset>,
}

impl Default for MissionPlanStore {
    fn default() -> Self {
        Self {
            missions: Vec::new(),
            quick_presets: default_quick_mission_presets(),
        }
    }
}

impl MissionPlanStore {
    pub fn reset_quick_presets(&mut self) {
        self.quick_presets = default_quick_mission_presets();
    }

    /// Instantiate a new `PlannedMission` from a `QuickMissionPreset` on `date` starting at `start_minute`.
    pub fn create_from_preset(
        &mut self,
        preset: &QuickMissionPreset,
        date: NaiveDate,
        start_minute: i32,
    ) -> PlannedMission {
        let dur = preset.duration_minutes.clamp(15, 24 * 60);
        let start = start_minute.clamp(0, 24 * 60 - 15);
        let end = (start + dur).min(24 * 60);
        let mut m = PlannedMission::default();
        m.title = preset.title.clone();
        m.date = date.format("%Y-%m-%d").to_string();
        m.start_minute = start;
        m.end_minute = end;
        m.color_hex = preset.color_hex.clone();
        m.metadata.event = preset.default_event.clone();
        m.metadata.keywords = preset.default_keywords.clone();
        m.match_configuration = preset
            .match_mode
            .map(crate::mission_compat::MissionMatchConfiguration::new);
        self.upsert(m.clone());
        m
    }
    pub fn mission(&self, id: &str) -> Option<&PlannedMission> {
        self.missions.iter().find(|m| m.id == id)
    }

    pub fn mission_mut(&mut self, id: &str) -> Option<&mut PlannedMission> {
        self.missions.iter_mut().find(|m| m.id == id)
    }

    pub fn upsert(&mut self, mut mission: PlannedMission) {
        mission.normalize_contacts();
        mission.updated_at = now_unix_ms().max(mission.updated_at + 1);
        self.upsert_preserving_timestamp(mission);
    }

    /// Upsert without bumping `mission.updated_at` (used for housekeeping, delete-undo,
    /// and folder link updates so newer external folder sidecars are never clobbered).
    pub fn upsert_preserving_timestamp(&mut self, mut mission: PlannedMission) {
        mission.normalize_contacts();
        if let Some(existing) = self.missions.iter_mut().find(|m| m.id == mission.id) {
            *existing = mission;
        } else {
            self.missions.push(mission);
        }
        self.sort_missions();
    }

    pub fn touch_and_sync_mission(&mut self, mission_id: &str) {
        if let Some(m) = self.mission_mut(mission_id) {
            m.normalize_contacts();
            m.updated_at = now_unix_ms().max(m.updated_at + 1);
            let snapshot = m.clone();
            Self::sync_mission_to_linked_folders(&snapshot);
        }
    }

    /// Propagate Planning edits (prioritized people, notes, contacts, title) down to every
    /// existing linked folder's hidden `.photo_metadata/mission_context.json`.
    pub fn sync_mission_to_linked_folders(mission: &PlannedMission) {
        Self::sync_mission_to_linked_folders_excluding(mission, None);
    }

    /// Propagate Planning edits down to linked folders while skipping `exclude_path` (e.g. a
    /// folder whose sidecar was just written by an in-tab quick edit).
    pub fn sync_mission_to_linked_folders_excluding(
        mission: &PlannedMission,
        exclude_path: Option<&Path>,
    ) {
        let excluded_canon = exclude_path.map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        for raw_path in &mission.linked_folder_paths {
            let folder = Path::new(raw_path);
            if !folder.is_dir() {
                continue;
            }
            if let Some(ref excl) = excluded_canon {
                let canon = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
                if canon == *excl {
                    continue;
                }
            }
            let existing = load_folder_mission_context_direct(folder);
            let linked_at = existing
                .map(|c| c.linked_at)
                .unwrap_or_else(now_unix_ms);
            let ctx = mission.make_folder_context(linked_at);
            let _ = save_folder_mission_context(&ctx, folder);
        }
    }

    /// SwiftUI `scheduleLinkedFolderSync` body: rewrites every existing linked folder's
    /// mission context (keeping its `linkedAt`) and match roster (overwrite), skipping
    /// `exclude_path`. Returns the folders written. Run by [`crate::mission_match_seed`]
    /// after edits.
    pub fn sync_linked_folders_with_roster(mission: &PlannedMission, exclude_path: Option<&Path>) -> Vec<PathBuf> {
        let excluded_canon = exclude_path.map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        let mut synced = Vec::new();
        for raw_path in &mission.linked_folder_paths {
            let folder = Path::new(raw_path);
            if !folder.is_dir() {
                continue;
            }
            let canon = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
            if excluded_canon.as_ref() == Some(&canon) {
                continue;
            }
            let linked_at = load_folder_mission_context_direct(folder)
                .map(|c| c.linked_at)
                .unwrap_or_else(now_unix_ms);
            if let Err(e) = save_folder_mission_context(&mission.make_folder_context(linked_at), folder) {
                eprintln!("Failed to sync mission context to linked folder: {e}");
                continue;
            }
            crate::mission_match_seed::seed_folder_logged(
                mission.match_configuration.as_ref(),
                folder,
                crate::mission_match_seed::SeedPolicy::Overwrite,
            );
            synced.push(folder.to_path_buf());
        }
        synced
    }

    pub fn delete(&mut self, id: &str) -> Option<PlannedMission> {
        let idx = self.missions.iter().position(|m| m.id == id)?;
        Some(self.missions.remove(idx))
    }

    pub fn sort_missions(&mut self) {
        self.missions.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then_with(|| a.start_minute.cmp(&b.start_minute))
                .then_with(|| a.title.cmp(&b.title))
        });
    }

    #[allow(dead_code)]
    pub fn has_missions_on_day(&self, day: NaiveDate) -> bool {
        let key = day.format("%Y-%m-%d").to_string();
        self.missions.iter().any(|m| m.date == key)
    }

    pub fn missions_on_day(&self, day: NaiveDate) -> Vec<&PlannedMission> {
        let key = day.format("%Y-%m-%d").to_string();
        self.missions.iter().filter(|m| m.date == key).collect()
    }

    pub fn missions_in_window(&self, start_day: NaiveDate, day_count: usize) -> Vec<&PlannedMission> {
        let end_day = start_day + Duration::days(day_count as i64);
        self.missions
            .iter()
            .filter(|m| {
                m.parsed_date()
                    .map(|d| d >= start_day && d < end_day)
                    .unwrap_or(false)
            })
            .collect()
    }

    /// Links `folder` to `mission_id` and persists `.photo_metadata/mission_context.json`.
    /// Does NOT bump `mission.updated_at` so external folder edits are not clobbered.
    pub fn link_folder(&mut self, mission_id: &str, folder: &Path) -> std::io::Result<()> {
        let canonical = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        let folder_str = canonical.to_string_lossy().to_string();
        let Some(target_snapshot) = self.mission(mission_id).cloned() else {
            return Ok(());
        };
        let ctx = target_snapshot.make_folder_context(now_unix_ms());
        save_folder_mission_context(&ctx, &canonical)?;
        // SwiftUI saves the mission's match setup into a newly linked folder (overwrite).
        crate::mission_match_seed::seed_folder_logged(
            target_snapshot.match_configuration.as_ref(),
            &canonical,
            crate::mission_match_seed::SeedPolicy::Overwrite,
        );

        for m in &mut self.missions {
            m.linked_folder_paths.retain(|p| p != &folder_str);
        }
        if let Some(target) = self.mission_mut(mission_id) {
            target.linked_folder_paths.push(folder_str);
        }
        Ok(())
    }

    /// Records `folder` as ingested for `mission_id` without bumping `mission.updated_at` and
    /// without clobbering any pre-existing folder sidecar on disk (creates one only if absent).
    pub fn record_ingested_folder(
        &mut self,
        mission_id: &str,
        folder: &Path,
    ) -> std::io::Result<()> {
        let canonical = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        let folder_str = canonical.to_string_lossy().to_string();
        if let Some(target_snapshot) = self.mission(mission_id).cloned()
            && load_folder_mission_context_direct(&canonical).is_none()
        {
            let ctx = target_snapshot.make_folder_context(now_unix_ms());
            save_folder_mission_context(&ctx, &canonical)?;
        }
        for m in &mut self.missions {
            if m.id != mission_id {
                m.linked_folder_paths.retain(|p| p != &folder_str);
            }
        }
        if let Some(target) = self.mission_mut(mission_id)
            && !target.linked_folder_paths.iter().any(|p| p == &folder_str)
        {
            target.linked_folder_paths.push(folder_str);
        }
        Ok(())
    }

    pub fn unlink_folder(&mut self, mission_id: &str, path: &str, remove_sidecar: bool) {
        let target_canon = Path::new(path)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(path));
        let target_canon_str = target_canon.to_string_lossy().to_string();
        if let Some(m) = self.mission_mut(mission_id) {
            m.linked_folder_paths.retain(|p| {
                let p_canon = Path::new(p)
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from(p));
                p != path && p != &target_canon_str && p_canon != target_canon
            });
        }
        if remove_sidecar {
            remove_folder_mission_context(&target_canon);
            if Path::new(path) != target_canon.as_path() {
                remove_folder_mission_context(Path::new(path));
            }
        }
    }

    pub fn relocate_linked_folder(
        &mut self,
        mission_id: &str,
        old_path: &str,
        new_folder: &Path,
    ) -> std::io::Result<()> {
        let canonical = new_folder
            .canonicalize()
            .unwrap_or_else(|_| new_folder.to_path_buf());
        let new_str = canonical.to_string_lossy().to_string();
        let Some(snapshot) = self.mission(mission_id).cloned() else {
            return Ok(());
        };
        let ctx = snapshot.make_folder_context(now_unix_ms());
        save_folder_mission_context(&ctx, &canonical)?;
        // SwiftUI `relocateLinkedFolder` re-seeds the moved folder's match setup (overwrite).
        crate::mission_match_seed::seed_folder_logged(
            snapshot.match_configuration.as_ref(),
            &canonical,
            crate::mission_match_seed::SeedPolicy::Overwrite,
        );
        if let Some(m) = self.mission_mut(mission_id) {
            m.linked_folder_paths
                .retain(|p| p != old_path && p != &new_str);
            m.linked_folder_paths.push(new_str);
        }
        Ok(())
    }

    /// Self-heals renamed/moved folder links when a folder with `.photo_metadata/mission_context.json`
    /// is opened, and propagates newer Planning edits (compared at whole-second precision matching
    /// ISO-8601) without bumping `mission.updated_at` or clobbering newer external folder edits.
    ///
    /// Like SwiftUI `reconcileOpenedFolder`, only the old link that resolves to the opened folder
    /// (directly or through its SwiftUI bookmark) is dropped; other missing links stay, e.g.
    /// folders on drives that aren't mounted. SwiftUI prunes and refreshes the bookmarks itself;
    /// Rust keeps them as written.
    pub fn reconcile_opened_folder(
        &mut self,
        folder: &Path,
        loaded_context: FolderMissionContext,
    ) -> FolderMissionContext {
        self.reconcile_opened_folder_with(folder, loaded_context, |mission_id, path| {
            resolve_linked_folder(path, || {
                crate::mission_compat::shared().linked_folder_bookmark(mission_id, path)
            })
        })
    }

    /// [`Self::reconcile_opened_folder`] with the link resolver supplied: `resolve(mission_id,
    /// path)` gives the existing folder a stored link points to, if any.
    fn reconcile_opened_folder_with(
        &mut self,
        folder: &Path,
        loaded_context: FolderMissionContext,
        resolve: impl Fn(&str, &str) -> Option<PathBuf>,
    ) -> FolderMissionContext {
        let canonical = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        let current_path = canonical.to_string_lossy().to_string();
        let Some(mission) = self.mission_mut(&loaded_context.mission_id) else {
            return loaded_context;
        };

        if !mission.linked_folder_paths.iter().any(|p| p == &current_path) {
            let mission_id = mission.id.clone();
            mission.linked_folder_paths.retain(|p| {
                p != &current_path
                    && resolve(&mission_id, p).as_deref() != Some(canonical.as_path())
            });
            mission.linked_folder_paths.push(current_path);
        }

        let (start_ms, end_ms) = crate::mission_compat::mission_schedule_unix_ms(mission);
        let whole_seconds = |ms: i64| ms.div_euclid(1000);
        let schedule_differs = loaded_context.scheduled_start.map(whole_seconds)
            != Some(whole_seconds(start_ms))
            || loaded_context.scheduled_end.map(whole_seconds) != Some(whole_seconds(end_ms));
        let content_differs = mission.prioritized_people != loaded_context.prioritized_people
            || mission.shoot_notes != loaded_context.shoot_notes
            || mission.display_title() != loaded_context.mission_title
            || schedule_differs
            || !MissionContact::has_same_content(
                &mission.non_empty_contacts(),
                &loaded_context.effective_contacts(),
            );

        let planning_is_newer =
            whole_seconds(mission.updated_at) > whole_seconds(loaded_context.updated_at);
        if content_differs && planning_is_newer {
            let refreshed = mission.make_folder_context(loaded_context.linked_at);
            if save_folder_mission_context(&refreshed, &canonical).is_ok() {
                return refreshed;
            }
        }
        loaded_context
    }

    /// Quick-edits a folder's prioritized people from a browser/review tab: writes the folder's
    /// `.photo_metadata/mission_context.json` in a SINGLE disk write AND syncs back to the linked
    /// `PlannedMission` and any other linked folders.
    pub fn update_folder_prioritized_people(
        &mut self,
        folder: &Path,
        existing_context: Option<FolderMissionContext>,
        folder_title_fallback: &str,
        new_people: Vec<MissionPerson>,
    ) -> Option<FolderMissionContext> {
        let now = now_unix_ms();
        let mut ctx = existing_context.unwrap_or_else(|| FolderMissionContext {
            schema_version: FolderMissionContext::CURRENT_SCHEMA_VERSION,
            mission_id: generate_mission_id(),
            mission_title: folder_title_fallback.to_string(),
            scheduled_start: None,
            scheduled_end: None,
            prioritized_people: Vec::new(),
            shoot_notes: String::new(),
            contact: None,
            contacts: None,
            linked_at: now,
            updated_at: now,
        });
        ctx.prioritized_people = new_people;
        let linked_prev_ts = self
            .mission(&ctx.mission_id)
            .map(|m| m.updated_at)
            .unwrap_or(0);
        let write_ts = now.max(ctx.updated_at + 1000).max(linked_prev_ts + 1000);
        ctx.updated_at = write_ts;

        // Single disk write for the active folder
        save_folder_mission_context(&ctx, folder).ok()?;

        if let Some(linked) = self.mission_mut(&ctx.mission_id) {
            linked.prioritized_people = ctx.prioritized_people.clone();
            linked.updated_at = write_ts;
            let snapshot = linked.clone();
            Self::sync_mission_to_linked_folders_excluding(&snapshot, Some(folder));
            crate::mission_match_seed::shared().exclude_from_next_sync(&snapshot.id, folder);
        }
        Some(ctx)
    }

    pub fn mission_for_folder(&self, folder: &Path) -> Option<&PlannedMission> {
        let folder_str = folder.to_string_lossy();
        let canonical = folder.canonicalize().ok();
        let canon_str = canonical.as_ref().map(|p| p.to_string_lossy());
        self.missions.iter().find(|m| {
            m.linked_folder_paths.iter().any(|p| {
                p == folder_str.as_ref()
                    || canon_str.as_deref().is_some_and(|c| c == p.as_str())
            })
        })
    }
}

/// Suggest planned missions matching a set of capture dates (exact time window → same day → nearby ±2d).
pub fn suggest_missions_for_capture_dates<'a>(
    store: &'a MissionPlanStore,
    capture_dates: &[NaiveDateTime],
) -> Vec<(&'a PlannedMission, &'static str)> {
    let mut ranked: Vec<(u8, i64, &'a PlannedMission, &'static str)> = Vec::new();
    let ref_dates: Vec<NaiveDate> = if capture_dates.is_empty() {
        vec![Local::now().date_naive()]
    } else {
        let mut days: Vec<NaiveDate> = capture_dates.iter().map(|dt| dt.date()).collect();
        days.sort();
        days.dedup();
        days
    };

    for m in &store.missions {
        let Some(md) = m.parsed_date() else {
            continue;
        };
        let mut exact_window = false;
        for dt in capture_dates {
            if dt.date() == md {
                let min = (dt.time().hour() * 60 + dt.time().minute()) as i32;
                if min >= m.start_minute - 30 && min <= m.end_minute + 30 {
                    exact_window = true;
                    break;
                }
            }
        }
        if exact_window {
            ranked.push((0, 0, m, "Matches capture time"));
            continue;
        }
        if ref_dates.contains(&md) {
            ranked.push((1, 0, m, "Same capture day"));
            continue;
        }
        let min_day_diff = ref_dates
            .iter()
            .map(|d| (*d - md).num_days().abs())
            .min()
            .unwrap_or(999);
        if min_day_diff <= 2 {
            ranked.push((2, min_day_diff, m, "Nearby day"));
        }
    }
    ranked.sort_by_key(|(tier, diff, m, _)| (*tier, *diff, m.date.clone(), m.start_minute));
    ranked
        .into_iter()
        .map(|(_, _, m, reason)| (m, reason))
        .collect()
}

/// Placed clip in a day track with non-overlapping sub-lane index.
#[derive(Debug, Clone)]
pub struct PlacedMissionClip {
    pub mission_id: String,
    pub sub_lane: usize,
    pub start_minute: i32,
    pub end_minute: i32,
}

/// A shared boundary between two touching (flush) or colliding/overlapping clips on the same day,
/// allowing a single NLE rolling-edit drag to move the left clip's out-point and right clip's
/// in-point simultaneously.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionClipSeam {
    pub left_clip_id: String,
    pub right_clip_id: String,
    pub left_start_minute: i32,
    pub left_end_minute: i32,
    pub right_start_minute: i32,
    pub right_end_minute: i32,
    pub is_overlapping: bool,
}

impl MissionClipSeam {
    /// Anchor minute where the rolling handle sits (exact cut when flush, overlap midpoint when colliding).
    pub fn indicator_minute(&self) -> i32 {
        if self.is_overlapping {
            (self.left_end_minute + self.right_start_minute) / 2
        } else {
            self.left_end_minute
        }
    }

    /// Valid `(min_boundary, max_boundary)` range keeping both clips at least `min_duration` minutes long.
    pub fn rolling_bounds(&self, min_duration: i32) -> Option<(i32, i32)> {
        let min_d = min_duration.max(15);
        let lower = self.left_start_minute + min_d;
        let upper = self.right_end_minute - min_d;
        (lower <= upper).then_some((lower, upper))
    }
}

/// Find flush or colliding adjacent clip pairs on a day so a rolling-edit handle can adjust
/// the left clip's out-point and right clip's in-point together.
pub fn find_day_clip_seams(placed: &[PlacedMissionClip]) -> Vec<MissionClipSeam> {
    if placed.len() < 2 {
        return Vec::new();
    }
    let mut ordered: Vec<&PlacedMissionClip> = placed.iter().collect();
    ordered.sort_by_key(|c| (c.start_minute, c.end_minute));
    let mut seams = Vec::new();
    for pair in ordered.windows(2) {
        let left = pair[0];
        let right = pair[1];
        let is_flush = left.end_minute == right.start_minute;
        let is_colliding = left.end_minute > right.start_minute
            && left.start_minute < right.start_minute
            && left.end_minute < right.end_minute;
        if is_flush || is_colliding {
            let seam = MissionClipSeam {
                left_clip_id: left.mission_id.clone(),
                right_clip_id: right.mission_id.clone(),
                left_start_minute: left.start_minute,
                left_end_minute: left.end_minute,
                right_start_minute: right.start_minute,
                right_end_minute: right.end_minute,
                is_overlapping: is_colliding,
            };
            if seam.rolling_bounds(15).is_some() {
                seams.push(seam);
            }
        }
    }
    seams
}

/// Compute snapped & clamped shared boundary minute during a rolling-edit seam drag.
pub fn compute_rolling_seam_boundary(
    seam: &MissionClipSeam,
    start_x: f32,
    current_x: f32,
    track_width: f32,
    hours_mode: PlanningTimelineHoursMode,
    snap_minutes: i32,
) -> Option<i32> {
    let (lower, upper) = seam.rolling_bounds(15)?;
    let span = hours_mode.total_minutes().max(60) as f32;
    let step = snap_minutes.max(1);
    let raw_delta = ((current_x - start_x) / track_width.max(1.0)) * span;
    let raw_target = seam.indicator_minute() + raw_delta.round() as i32;
    let snapped = ((raw_target as f32 / step as f32).round() as i32) * step;
    Some(snapped.clamp(lower, upper))
}

/// Greedy interval-packing layout for clips within a single day track.
pub fn place_day_clips(missions: &[&PlannedMission]) -> (Vec<PlacedMissionClip>, usize) {
    let mut sorted: Vec<&PlannedMission> = missions.to_vec();
    sorted.sort_by_key(|m| (m.start_minute, m.end_minute));
    let mut lane_ends: Vec<i32> = Vec::new();
    let mut placed = Vec::with_capacity(sorted.len());
    for m in sorted {
        let start = m.start_minute.clamp(0, 24 * 60 - 15);
        let end = m.end_minute.clamp(start + 15, 24 * 60);
        let mut chosen = None;
        for (li, lane_end) in lane_ends.iter_mut().enumerate() {
            if *lane_end <= start {
                *lane_end = end;
                chosen = Some(li);
                break;
            }
        }
        let sub_lane = match chosen {
            Some(li) => li,
            None => {
                lane_ends.push(end);
                lane_ends.len() - 1
            }
        };
        placed.push(PlacedMissionClip {
            mission_id: m.id.clone(),
            sub_lane,
            start_minute: start,
            end_minute: end,
        });
    }
    (placed, lane_ends.len().max(1))
}

/// Exact gap-free natural height for the Planning timeline day tracks (no vertical slack).
pub fn total_tracks_height(
    store: &MissionPlanStore,
    window_start: NaiveDate,
    visible_day_count: usize,
    base_track_height: f32,
) -> f32 {
    if visible_day_count == 0 {
        return base_track_height;
    }
    let mut rows_h = 0.0_f32;
    for day_off in 0..visible_day_count {
        let d = window_start + Duration::days(day_off as i64);
        let day_missions = store.missions_on_day(d);
        let (_, lanes) = place_day_clips(&day_missions);
        rows_h += lanes as f32 * base_track_height;
    }
    rows_h + visible_day_count.saturating_sub(1) as f32
}

/// Month names & year range helper for quick Month/Year dropdown navigation in Planning calendar.
pub const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn calendar_year_options(displayed_year: i32, reference_year: i32) -> Vec<i32> {
    let lower = displayed_year.min(reference_year) - 5;
    let upper = displayed_year.max(reference_year) + 10;
    (lower..=upper).collect()
}

/// Format minutes-from-midnight (`0..=1440`) as `HH:MM`.
pub fn format_minutes_hhmm(minute: i32) -> String {
    let clamped = minute.clamp(0, 24 * 60);
    format!("{:02}:{:02}", clamped / 60, clamped % 60)
}

/// Compute snapped `(start_minute, end_minute)` for drag-to-create on a day timeline track.
/// Returns `None` while horizontal drag distance is under 6 px so single clicks never create clips.
pub fn compute_drag_create_range(
    start_x: f32,
    current_x: f32,
    origin_x: f32,
    track_width: f32,
    hours_mode: PlanningTimelineHoursMode,
    snap_minutes: i32,
    neighbor_edges: &[i32],
) -> Option<(i32, i32)> {
    if track_width <= 20.0 || (current_x - start_x).abs() < 6.0 {
        return None;
    }
    let min_m = hours_mode.start_minute();
    let max_m = hours_mode.end_minute();
    let total_m = (max_m - min_m).max(60) as f32;
    let step = snap_minutes.max(15);

    let frac_start = ((start_x - origin_x) / track_width).clamp(0.0, 1.0);
    let frac_curr = ((current_x - origin_x) / track_width).clamp(0.0, 1.0);
    let raw_anchor = min_m + (frac_start * total_m).round() as i32;
    let raw_curr = min_m + (frac_curr * total_m).round() as i32;

    let mut start_edge = snap_minute_magnetic(raw_anchor, step, neighbor_edges, min_m, max_m);
    let mut end_edge = snap_minute_magnetic(raw_curr, step, neighbor_edges, min_m, max_m);
    if end_edge == start_edge {
        if current_x >= start_x {
            end_edge = (start_edge + step).min(max_m);
            if end_edge == start_edge {
                start_edge = (end_edge - step).max(min_m);
            }
        } else {
            end_edge = (start_edge - step).max(min_m);
            if end_edge == start_edge {
                start_edge = (end_edge + step).min(max_m);
            }
        }
    }

    let s = start_edge.min(end_edge).clamp(min_m, max_m - step);
    let e = start_edge.max(end_edge).clamp(s + step, max_m);
    Some((s, e))
}

/// Snap a raw minute value to the given snap interval, magnetically snapping to nearby neighbor edges.
#[allow(dead_code)]
pub fn snap_minute_magnetic(
    raw_minute: i32,
    snap_minutes: i32,
    neighbor_edges: &[i32],
    min_bound: i32,
    max_bound: i32,
) -> i32 {
    let step = snap_minutes.max(1);
    let quantized = ((raw_minute as f32 / step as f32).round() as i32) * step;
    let base = quantized.clamp(min_bound, max_bound);
    let threshold = step.max(20);
    let mut best = base;
    let mut best_dist = threshold + 1;
    for &edge in neighbor_edges {
        let dist = (raw_minute - edge).abs();
        if dist <= threshold && dist < best_dist && edge >= min_bound && edge <= max_bound {
            best_dist = dist;
            best = edge;
        }
    }
    best
}

/// Monday-first calendar cells for the displayed month (None = leading blank).
pub fn monday_first_month_cells(year: i32, month: u32) -> Vec<Option<NaiveDate>> {
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return Vec::new();
    };
    let leading = match first.weekday() {
        Weekday::Mon => 0,
        Weekday::Tue => 1,
        Weekday::Wed => 2,
        Weekday::Thu => 3,
        Weekday::Fri => 4,
        Weekday::Sat => 5,
        Weekday::Sun => 6,
    };
    let mut cells: Vec<Option<NaiveDate>> = vec![None; leading];
    let mut d = first;
    while d.month() == month {
        cells.push(Some(d));
        d += Duration::days(1);
    }
    while cells.len() % 7 != 0 {
        cells.push(None);
    }
    cells
}

pub fn shift_month(year: i32, month: u32, delta_months: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta_months;
    let ny = total.div_euclid(12);
    let nm = total.rem_euclid(12) as u32 + 1;
    (ny, nm)
}

#[allow(dead_code)]
pub fn month_title(year: i32, month: u32) -> String {
    NaiveDate::from_ymd_opt(year, month, 1)
        .map(|d| d.format("%B %Y").to_string())
        .unwrap_or_else(|| format!("{year}-{month:02}"))
}

/// The legacy Rust `missions.json`, imported once into SwiftUI's `mission_plans.json`.
/// (`rust_state_dir()` is the legacy config dir, or a sandbox under the data-dir override.)
pub fn missions_file_path() -> PathBuf {
    crate::app_paths::rust_state_dir().join("missions.json")
}

/// Loads missions from SwiftUI's shared `mission_plans.json` (importing the legacy Rust
/// `missions.json` once). See `crate::mission_compat`.
pub fn load_mission_store() -> MissionPlanStore {
    let store = crate::mission_compat::shared().load();
    crate::mission_match_seed::shared().reset_baseline(&store.missions);
    store
}

/// Saves missions to SwiftUI's shared `mission_plans.json`, merging with changes SwiftUI made
/// since the last load, then schedules the linked-folder sync for edited missions.
pub fn save_mission_store(store: &MissionPlanStore) {
    if let Err(err) = crate::mission_compat::shared().save(store) {
        eprintln!("[missions] save failed: {err:#}");
    }
    crate::mission_match_seed::shared().note_saved(&store.missions);
}

/// Helper for matching capture timestamp against planned missions (for ingest/auto-suggestion).
#[allow(dead_code)]
pub fn mission_matching_capture<'a>(
    store: &'a MissionPlanStore,
    capture_dt: NaiveDateTime,
) -> Option<&'a PlannedMission> {
    let date_key = capture_dt.date().format("%Y-%m-%d").to_string();
    let minute = (capture_dt.time().hour() * 60 + capture_dt.time().minute()) as i32;
    let _ = NaiveTime::from_hms_opt(0, 0, 0);
    store
        .missions
        .iter()
        .find(|m| m.date == date_key && minute >= m.start_minute - 30 && minute <= m.end_minute + 30)
}

/// Magnetic clip move helper: snaps moving clip start OR end flush to neighbor edges within threshold.
pub fn snap_clip_move_magnetic(
    raw_start: i32,
    duration: i32,
    neighbor_edges: &[i32],
    snap_minutes: i32,
    min_minute: i32,
    max_minute: i32,
) -> i32 {
    let step = snap_minutes.max(1);
    let max_start = (max_minute - duration).max(min_minute);
    let quantized = (((raw_start as f32) / (step as f32)).round() as i32 * step)
        .clamp(min_minute, max_start);
    let threshold = step.max(20);
    let mut best = quantized;
    let mut best_dist = threshold + 1;
    for &edge in neighbor_edges {
        let d_start = (raw_start - edge).abs();
        if d_start <= threshold && d_start < best_dist && edge >= min_minute && edge <= max_start {
            best_dist = d_start;
            best = edge;
        }
        let cand_end_start = edge - duration;
        let d_end = ((raw_start + duration) - edge).abs();
        if d_end <= threshold
            && d_end < best_dist
            && cand_end_start >= min_minute
            && cand_end_start <= max_start
        {
            best_dist = d_end;
            best = cand_end_start;
        }
    }
    best
}

/// Apply fields from a `MetadataTemplate` into a `PlannedMission`'s pre-programmed metadata.
pub fn apply_template_to_mission(
    mission: &mut PlannedMission,
    tpl: &crate::templates::MetadataTemplate,
) {
    if !tpl.headline.trim().is_empty() {
        mission.metadata.headline = tpl.headline.clone();
    }
    if !tpl.description.trim().is_empty() {
        mission.metadata.description = tpl.description.clone();
    }
    if !tpl.creators.is_empty() {
        mission.metadata.creators = tpl.creators.clone();
    }
    if !tpl.copyright.trim().is_empty() {
        mission.metadata.copyright = tpl.copyright.clone();
    }
    if !tpl.credit.trim().is_empty() {
        mission.metadata.credit = tpl.credit.clone();
    }
    if !tpl.source.trim().is_empty() {
        mission.metadata.source = tpl.source.clone();
    }
    if !tpl.instructions.trim().is_empty() {
        mission.metadata.instructions = tpl.instructions.clone();
    }
    if !tpl.event.trim().is_empty() {
        mission.metadata.event = tpl.event.clone();
    }
    if !tpl.location_created.city.trim().is_empty() {
        mission.metadata.location_created.city = tpl.location_created.city.clone();
    }
    if !tpl.location_created.country.trim().is_empty() {
        mission.metadata.location_created.country = tpl.location_created.country.clone();
    }
    if !tpl.location_created.country_code.trim().is_empty() {
        mission.metadata.location_created.country_code = tpl.location_created.country_code.clone();
    }
    if !tpl.location_created.sublocation.trim().is_empty() {
        mission.metadata.location_created.sublocation = tpl.location_created.sublocation.clone();
    }
    for kw in &tpl.keywords {
        if !mission
            .metadata
            .keywords
            .iter()
            .any(|e| e.eq_ignore_ascii_case(kw))
        {
            mission.metadata.keywords.push(kw.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_clip_stacking_assigns_non_overlapping_lanes() {
        let mut a = PlannedMission::default();
        a.id = "a".into();
        a.start_minute = 9 * 60;
        a.end_minute = 12 * 60;

        let mut b = PlannedMission::default();
        b.id = "b".into();
        b.start_minute = 11 * 60;
        b.end_minute = 14 * 60;

        let mut c = PlannedMission::default();
        c.id = "c".into();
        c.start_minute = 12 * 60;
        c.end_minute = 15 * 60;

        let refs = vec![&a, &b, &c];
        let (placed, lanes) = place_day_clips(&refs);
        assert_eq!(lanes, 2);
        assert_eq!(placed.len(), 3);
        assert_eq!(placed[0].sub_lane, 0);
        assert_eq!(placed[1].sub_lane, 1);
        assert_eq!(placed[2].sub_lane, 0);
    }

    #[test]
    fn copy_and_move_mission_to_day_preserves_metadata_and_time() {
        let mut original = PlannedMission::default();
        original.title = "Press Briefing".into();
        original.date = "2026-12-22".into();
        original.start_minute = 13 * 60 + 15;
        original.end_minute = 15 * 60 + 45;
        original.metadata.location_created.city = "Oslo".into();
        original.metadata.gps_latitude = Some(59.9139);
        original.metadata.gps_longitude = Some(10.7522);
        original.include_gps = true;
        original.prioritized_people = vec![MissionPerson::new("Ola Nordmann", None, None)];
        original.shoot_notes = "Entrance B".into();
        original.linked_folder_paths = vec!["/tmp/ingested".into()];

        let next_copy = original.copied_by_days(1);
        assert_ne!(next_copy.id, original.id);
        assert_eq!(next_copy.date, "2026-12-23");
        assert_eq!(next_copy.start_minute, 13 * 60 + 15);
        assert_eq!(next_copy.end_minute, 15 * 60 + 45);
        assert!(next_copy.linked_folder_paths.is_empty());
        assert_eq!(next_copy.metadata.location_created.city, "Oslo");

        let target = NaiveDate::from_ymd_opt(2027, 1, 5).unwrap();
        let copied_to = original.copied_to_day(target);
        assert_ne!(copied_to.id, original.id);
        assert_eq!(copied_to.date, "2027-01-05");
        assert!(copied_to.linked_folder_paths.is_empty());

        let moved_to = original.moved_to_day(target);
        assert_eq!(moved_to.id, original.id);
        assert_eq!(moved_to.date, "2027-01-05");
        assert_eq!(moved_to.linked_folder_paths, vec!["/tmp/ingested".to_string()]);
    }

    #[test]
    fn effective_ingest_metadata_strips_person_shown_and_title_syncs_headline() {
        let mut m = PlannedMission::default();
        m.title = "Morning Briefing".into();
        m.metadata.headline = "Morning Briefing".into();
        m.metadata.person_shown = vec!["Should Never Be Stamped".into()];
        m.metadata.keywords = vec!["news".into()];

        let eff = m.effective_metadata_for_ingest();
        assert!(eff.person_shown.is_empty());
        assert_eq!(eff.keywords, vec!["news".to_string()]);
        assert_eq!(eff.headline, "Morning Briefing");

        m.update_title("Budget Press Conference");
        assert_eq!(m.title, "Budget Press Conference");
        assert_eq!(m.metadata.headline, "Budget Press Conference");
        assert_eq!(m.effective_metadata_for_ingest().headline, "Budget Press Conference");
    }

    #[test]
    fn folder_mission_context_lives_in_photo_metadata_inherits_in_raw_and_reconciles() {
        let root = std::env::temp_dir().join(format!("apa_mission_ctx_test_{}", now_unix_ms()));
        let shoot = root.join("2026-12-22 – Parliament");
        let raw_sub = shoot.join("RAW");
        std::fs::create_dir_all(&raw_sub).unwrap();

        let mut store = MissionPlanStore::default();
        let mut mission = PlannedMission::default();
        mission.title = "Parliament".into();
        mission.prioritized_people = vec![MissionPerson::new(
            "Jonas Gahr Støre",
            None,
            Some("Arbeiderpartiet".into()),
        )];
        let mid = mission.id.clone();
        store.upsert(mission);
        store.link_folder(&mid, &shoot).unwrap();

        // Stored under .photo_metadata/mission_context.json (NOT .face_data)
        assert!(shoot.join(".photo_metadata/mission_context.json").is_file());

        // RAW subfolder inherits parent shoot folder's mission context
        let (inherited, owner) = load_folder_mission_context_with_owner(&raw_sub).unwrap();
        assert_eq!(inherited.mission_title, "Parliament");
        assert_eq!(
            owner.canonicalize().unwrap(),
            shoot.canonicalize().unwrap()
        );

        // Rename folder on disk, edit mission in Planning, then reconcile
        let moved = root.join("Parliament Renamed");
        std::fs::rename(&shoot, &moved).unwrap();

        if let Some(m) = store.mission_mut(&mid) {
            m.prioritized_people
                .push(MissionPerson::new("Tonje Brenna", None, Some("Arbeiderpartiet".into())));
            m.updated_at += 5000;
        }
        let loaded = load_folder_mission_context_with_owner(&moved).unwrap().0;
        let reconciled = store.reconcile_opened_folder(&moved, loaded);
        assert_eq!(
            reconciled.prioritized_person_names(),
            vec!["Jonas Gahr Støre", "Tonje Brenna"]
        );

        // In-tab quick edit updates both folder sidecar and PlannedMission
        let updated = store
            .update_folder_prioritized_people(
                &moved,
                Some(reconciled),
                "Parliament Renamed",
                vec![
                    MissionPerson::new("Jonas Gahr Støre", None, None),
                    MissionPerson::new("Late Arrival", None, None),
                ],
            )
            .unwrap();
        assert_eq!(
            updated.prioritized_person_names(),
            vec!["Jonas Gahr Støre", "Late Arrival"]
        );
        assert_eq!(
            store.mission(&mid).unwrap().prioritized_people.len(),
            2
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prioritized_suggestions_zero_query_and_dimming_work() {
        let prioritized = vec![
            ("Zlatko Tripić".to_string(), Some("Roster".to_string())),
            ("Henrik Bjørdal".to_string(), Some("Mission".to_string())),
        ];
        let others = vec![
            "Aaron Anderson".to_string(),
            "Henrik Aasen".to_string(),
        ];
        let empty = HashSet::new();
        let mut dimmed = HashSet::new();
        dimmed.insert(normalize_person_key("Zlatko Tripić"));

        // Empty query returns only prioritized, unused before dimmed
        let zero = prioritized_suggestions("", &prioritized, &others, &empty, &dimmed, 10);
        let zero_names: Vec<&str> = zero.iter().map(|s| s.canonical.as_str()).collect();
        assert_eq!(zero_names, vec!["Henrik Bjørdal", "Zlatko Tripić"]);
        assert!(!zero[0].is_dimmed);
        assert!(zero[1].is_dimmed);

        // Typed query keeps prioritized pinned ahead of alphabetically earlier global match
        let typed = prioritized_suggestions("Henrik", &prioritized, &others, &empty, &empty, 10);
        let typed_names: Vec<&str> = typed.iter().map(|s| s.canonical.as_str()).collect();
        assert_eq!(typed_names, vec!["Henrik Bjørdal", "Henrik Aasen"]);
        assert_eq!(typed[0].badge.as_deref(), Some("Mission"));
        assert_eq!(typed[1].badge, None);
    }

    #[test]
    fn category_grouping_buckets_prioritized_people_with_individual_fallback() {
        let people = vec![
            MissionPerson::new("Jonas Gahr Støre", None, Some("Arbeiderpartiet".into())),
            MissionPerson::new("Erna Solberg", None, Some("Høyre".into())),
            MissionPerson::new("Jens Stoltenberg", None, Some("Arbeiderpartiet".into())),
            MissionPerson::new("Freelance Fixer", None, None),
        ];
        let buckets = group_mission_people_by_category(&people);
        let titles: Vec<&str> = buckets.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, vec!["Arbeiderpartiet", "Høyre", "Individual"]);
        assert_eq!(buckets[0].people.len(), 2);
        assert!(buckets[2].is_uncategorized);
    }

    #[test]
    fn total_tracks_height_fits_visible_days_tightly() {
        let mut store = MissionPlanStore::default();
        let start = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        assert_eq!(total_tracks_height(&store, start, 7, 56.0), 7.0 * 56.0 + 6.0);
        assert_eq!(total_tracks_height(&store, start, 5, 56.0), 5.0 * 56.0 + 4.0);

        let mut a = PlannedMission::default();
        a.date = "2026-12-22".into();
        a.start_minute = 10 * 60;
        a.end_minute = 14 * 60;
        let mut b = PlannedMission::default();
        b.date = "2026-12-22".into();
        b.start_minute = 12 * 60;
        b.end_minute = 15 * 60;
        store.upsert(a);
        store.upsert(b);
        assert_eq!(total_tracks_height(&store, start, 7, 56.0), 8.0 * 56.0 + 6.0);
    }

    #[test]
    fn calendar_year_options_and_month_helpers_work() {
        let years = calendar_year_options(2028, 2026);
        assert_eq!(years.first(), Some(&2021));
        assert_eq!(years.last(), Some(&2038));
        assert!(years.contains(&2026));
        assert!(years.contains(&2028));
    }

    #[test]
    fn magnetic_snap_sticks_to_neighbor_edge() {
        let snapped = snap_minute_magnetic(730, 15, &[720], 360, 1440);
        assert_eq!(snapped, 720);
        let regular = snap_minute_magnetic(788, 15, &[720], 360, 1440);
        assert_eq!(regular, 795);
    }

    #[test]
    fn magnetic_clip_move_snaps_start_or_end_to_neighbor_edges() {
        assert_eq!(snap_clip_move_magnetic(728, 120, &[720, 1080], 15, 0, 1440), 720);
        assert_eq!(snap_clip_move_magnetic(952, 120, &[720, 1080], 15, 0, 1440), 960);
    }

    #[test]
    fn drag_create_range_handles_threshold_reverse_drag_and_magnetic_snap() {
        // 18-hour daytime range (06:00..24:00 = 1080 min) across 1080 px -> 1 px = 1 min
        let mode = PlanningTimelineHoursMode::Daytime;
        // Below 6px threshold -> None
        assert_eq!(
            compute_drag_create_range(100.0, 105.0, 0.0, 1080.0, mode, 15, &[]),
            None
        );
        // Forward drag from 09:00 (180px) to 11:30 (330px)
        assert_eq!(
            compute_drag_create_range(180.0, 330.0, 0.0, 1080.0, mode, 15, &[]),
            Some((9 * 60, 11 * 60 + 30))
        );
        // Reverse right-to-left drag from 14:00 (480px) back to 12:00 (360px)
        assert_eq!(
            compute_drag_create_range(480.0, 360.0, 0.0, 1080.0, mode, 15, &[]),
            Some((12 * 60, 14 * 60))
        );
        // Tiny drag >= 6px still produces at least one snap step (30 min)
        assert_eq!(
            compute_drag_create_range(180.0, 187.0, 0.0, 1080.0, mode, 30, &[]),
            Some((9 * 60, 9 * 60 + 30))
        );
        // Magnetic snap to neighbor edge at 12:00 (720 min)
        assert_eq!(
            compute_drag_create_range(180.0, 368.0, 0.0, 1080.0, mode, 15, &[720]),
            Some((9 * 60, 12 * 60))
        );
        assert_eq!(format_minutes_hhmm(9 * 60 + 5), "09:05");
    }

    #[test]
    fn rolling_seam_detects_flush_and_colliding_pairs_and_clamps_bounds() {
        let flush = vec![
            PlacedMissionClip {
                mission_id: "a".into(),
                sub_lane: 0,
                start_minute: 10 * 60,
                end_minute: 12 * 60,
            },
            PlacedMissionClip {
                mission_id: "b".into(),
                sub_lane: 0,
                start_minute: 12 * 60,
                end_minute: 14 * 60,
            },
        ];
        let seams = find_day_clip_seams(&flush);
        assert_eq!(seams.len(), 1);
        assert!(!seams[0].is_overlapping);
        assert_eq!(seams[0].indicator_minute(), 12 * 60);
        assert_eq!(seams[0].rolling_bounds(15), Some((10 * 60 + 15, 14 * 60 - 15)));

        // Colliding pair: 10:00..13:00 and 12:00..15:00 -> overlap midpoint 12:30
        let colliding = vec![
            PlacedMissionClip {
                mission_id: "a".into(),
                sub_lane: 0,
                start_minute: 10 * 60,
                end_minute: 13 * 60,
            },
            PlacedMissionClip {
                mission_id: "b".into(),
                sub_lane: 1,
                start_minute: 12 * 60,
                end_minute: 15 * 60,
            },
        ];
        let cseams = find_day_clip_seams(&colliding);
        assert_eq!(cseams.len(), 1);
        assert!(cseams[0].is_overlapping);
        assert_eq!(cseams[0].indicator_minute(), 12 * 60 + 30);

        // Dragging right by +60px on a 1080px daytime track (+60 min) moves seam from 12:30 -> 13:30
        let moved = compute_rolling_seam_boundary(
            &cseams[0],
            400.0,
            460.0,
            1080.0,
            PlanningTimelineHoursMode::Daytime,
            15,
        );
        assert_eq!(moved, Some(13 * 60 + 30));

        // Dragging far past right clip's end clamps to right_end - 15
        let clamped = compute_rolling_seam_boundary(
            &cseams[0],
            400.0,
            900.0,
            1080.0,
            PlanningTimelineHoursMode::Daytime,
            15,
        );
        assert_eq!(clamped, Some(15 * 60 - 15));

        // Nested clip (fully inside left clip) must NOT create a rolling seam
        let nested = vec![
            PlacedMissionClip {
                mission_id: "outer".into(),
                sub_lane: 0,
                start_minute: 9 * 60,
                end_minute: 16 * 60,
            },
            PlacedMissionClip {
                mission_id: "inner".into(),
                sub_lane: 1,
                start_minute: 11 * 60,
                end_minute: 13 * 60,
            },
        ];
        assert!(find_day_clip_seams(&nested).is_empty());
    }

    #[test]
    fn reconcile_preserves_newer_external_edits_offline_drives_and_whole_second_precision() {
        let root = std::env::temp_dir().join(format!("apa_reconcile_guards_{}", now_unix_ms()));
        let orig = root.join("Shoot A");
        std::fs::create_dir_all(&orig).unwrap();

        let offline_drive = "/Volumes/NonExistentOfflineSSD_APA/Shoot B".to_string();
        let old_ts = now_unix_ms() - 300_000;
        let mut store = MissionPlanStore::default();
        let mut mission = PlannedMission::default();
        mission.title = "Summit".into();
        mission.prioritized_people = vec![MissionPerson::new("Old Name", None, None)];
        mission.linked_folder_paths = vec![offline_drive.clone()];
        mission.updated_at = old_ts;
        let mid = mission.id.clone();
        store.upsert_preserving_timestamp(mission);

        store.record_ingested_folder(&mid, &orig).unwrap();
        assert_eq!(store.mission(&mid).unwrap().updated_at, old_ts);

        let moved = root.join("Shoot A Renamed");
        std::fs::rename(&orig, &moved).unwrap();

        // Newer external folder sidecar edit
        let newer_external = FolderMissionContext {
            schema_version: FolderMissionContext::CURRENT_SCHEMA_VERSION,
            mission_id: mid.clone(),
            mission_title: "Summit".into(),
            scheduled_start: None,
            scheduled_end: None,
            prioritized_people: vec![MissionPerson::new("Newer External Name", None, None)],
            shoot_notes: String::new(),
            contact: None,
            contacts: None,
            linked_at: old_ts,
            updated_at: now_unix_ms() - 10_000,
        };
        save_folder_mission_context(&newer_external, &moved).unwrap();

        // First reconcile heals path AND keeps offline drive link without bumping mission.updated_at
        let first = store.reconcile_opened_folder(&moved, newer_external);
        assert_eq!(first.prioritized_person_names(), vec!["Newer External Name"]);
        let paths = &store.mission(&mid).unwrap().linked_folder_paths;
        assert!(paths.contains(&offline_drive));
        assert!(paths.contains(&moved.canonicalize().unwrap().to_string_lossy().to_string()));
        assert_eq!(store.mission(&mid).unwrap().updated_at, old_ts);

        // Second reconcile STILL preserves the newer external edit
        let second_loaded = load_folder_mission_context_with_owner(&moved).unwrap().0;
        let second = store.reconcile_opened_folder(&moved, second_loaded);
        assert_eq!(second.prioritized_person_names(), vec!["Newer External Name"]);

        // Pre-existing sidecar is not clobbered by record_ingested_folder
        store.record_ingested_folder(&mid, &moved).unwrap();
        let after_rec = load_folder_mission_context_with_owner(&moved).unwrap().0;
        assert_eq!(after_rec.prioritized_person_names(), vec!["Newer External Name"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// SwiftUI `reconcileOpenedFolder` drops only the old link that resolves to the opened
    /// folder; every other link stays, missing or not.
    #[test]
    fn reconcile_drops_only_the_link_that_resolves_to_the_opened_folder() {
        let root = std::env::temp_dir().join(format!("apa_reconcile_resolve_{}", now_unix_ms()));
        let opened = root.join("Shoot Renamed");
        let other_existing = root.join("Other Shoot");
        std::fs::create_dir_all(&opened).unwrap();
        std::fs::create_dir_all(&other_existing).unwrap();
        let opened_canonical = opened.canonicalize().unwrap();
        let other_existing = other_existing.canonicalize().unwrap().to_string_lossy().to_string();
        let renamed_away = root.join("Shoot").to_string_lossy().to_string();
        let gone_elsewhere = root.join("Deleted Shoot").to_string_lossy().to_string();
        let offline = "/Volumes/NonExistentOfflineSSD_APA/Shoot C".to_string();

        let mut store = MissionPlanStore::default();
        let mut mission = PlannedMission::default();
        mission.title = "Cup final".into();
        mission.linked_folder_paths = vec![
            renamed_away.clone(),
            gone_elsewhere.clone(),
            offline.clone(),
            other_existing.clone(),
        ];
        let mid = mission.id.clone();
        store.upsert_preserving_timestamp(mission);
        let loaded = store.mission(&mid).unwrap().make_folder_context(now_unix_ms());

        // Only the renamed-away path has a bookmark, and it points at the opened folder.
        store.reconcile_opened_folder_with(&opened, loaded, |id, path| {
            assert_eq!(id, mid);
            if path == renamed_away {
                return Some(opened_canonical.clone());
            }
            let direct = Path::new(path);
            direct.is_dir().then(|| direct.canonicalize().unwrap())
        });
        assert_eq!(
            store.mission(&mid).unwrap().linked_folder_paths,
            vec![
                gone_elsewhere,
                offline,
                other_existing,
                opened_canonical.to_string_lossy().to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_linked_folder_bookmark_follows_the_folder_after_a_rename() {
        use core_foundation::base::TCFType;
        use core_foundation::data::CFData;
        use core_foundation::url::CFURL;
        use core_foundation_sys::url::CFURLCreateBookmarkData;
        let root = std::env::temp_dir().join(format!("apa_reconcile_bookmark_{}", now_unix_ms()));
        let original = root.join("Shoot");
        std::fs::create_dir_all(&original).unwrap();
        let url = CFURL::from_path(&original, true).unwrap();
        // SAFETY: valid URL; the returned data follows the create rule.
        let data = unsafe {
            CFURLCreateBookmarkData(
                std::ptr::null(),
                url.as_concrete_TypeRef(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        assert!(!data.is_null());
        let bookmark = unsafe { CFData::wrap_under_create_rule(data) }.bytes().to_vec();
        let original_path = original.to_string_lossy().to_string();
        let moved = root.join("Shoot Renamed");
        std::fs::rename(&original, &moved).unwrap();
        let moved = moved.canonicalize().unwrap();

        assert_eq!(resolve_linked_folder(&original_path, || Some(bookmark.clone())), Some(moved.clone()));
        assert_eq!(resolve_linked_folder(&original_path, || None), None);
        assert_eq!(resolve_linked_folder(&original_path, || Some(b"junk".to_vec())), None);
        let direct = moved.to_string_lossy().to_string();
        assert_eq!(resolve_linked_folder(&direct, || panic!("not needed")), Some(moved.clone()));

        let mut store = MissionPlanStore::default();
        let mut mission = PlannedMission::default();
        mission.linked_folder_paths = vec![original_path.clone(), "/Volumes/NonExistentOfflineSSD_APA/X".into()];
        let mid = mission.id.clone();
        store.upsert_preserving_timestamp(mission);
        let loaded = store.mission(&mid).unwrap().make_folder_context(now_unix_ms());
        store.reconcile_opened_folder_with(&moved, loaded, |_, path| {
            resolve_linked_folder(path, || (path == original_path).then(|| bookmark.clone()))
        });
        assert_eq!(
            store.mission(&mid).unwrap().linked_folder_paths,
            vec!["/Volumes/NonExistentOfflineSSD_APA/X".to_string(), direct]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A Planning schedule change reaches the folder like SwiftUI's `scheduleDiffers`.
    #[test]
    fn reconcile_propagates_a_newer_schedule_change() {
        let root = std::env::temp_dir().join(format!("apa_reconcile_schedule_{}", now_unix_ms()));
        std::fs::create_dir_all(&root).unwrap();
        let mut store = MissionPlanStore::default();
        let mut mission = PlannedMission::default();
        mission.title = "Concert".into();
        mission.date = "2026-06-01".into();
        mission.start_minute = 18 * 60;
        mission.end_minute = 22 * 60;
        mission.updated_at = now_unix_ms() - 60_000;
        let mid = mission.id.clone();
        store.upsert_preserving_timestamp(mission);
        let loaded = store.mission(&mid).unwrap().make_folder_context(now_unix_ms() - 60_000);
        save_folder_mission_context(&loaded, &root).unwrap();

        // Same content and timestamps: nothing to write.
        let same = store.reconcile_opened_folder_with(&root, loaded.clone(), |_, _| None);
        assert_eq!(same.scheduled_start, loaded.scheduled_start);

        if let Some(m) = store.mission_mut(&mid) {
            m.start_minute = 19 * 60;
            m.updated_at = now_unix_ms();
        }
        let refreshed = store.reconcile_opened_folder_with(&root, loaded.clone(), |_, _| None);
        assert_eq!(refreshed.scheduled_start, loaded.scheduled_start.map(|s| s + 3_600_000));
        let on_disk = load_folder_mission_context_with_owner(&root).unwrap().0;
        assert_eq!(on_disk.scheduled_start, refreshed.scheduled_start);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn merge_structured_people_names_preserves_commas_dashes_and_hash_prefix() {
        let names = vec![
            "Robert Downey, Jr.".to_string(),
            "Anne-Marie - Guest".to_string(),
            "#10 Player".to_string(),
        ];
        let merged = merge_structured_people_names(&names, &[], Some("VIP"));
        let out_names: Vec<&str> = merged.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            out_names,
            vec!["Robert Downey, Jr.", "Anne-Marie - Guest", "#10 Player"]
        );
        assert!(merged.iter().all(|p| p.role.is_none() && p.category.as_deref() == Some("VIP")));
    }

    #[test]
    fn multiple_contacts_round_trip_and_decode_legacy_single_contact_json() {
        let first = MissionContact {
            name: "Kari Desk".into(),
            role: "Picture Desk".into(),
            phone: "+47 900 11 223".into(),
            email: "desk@agency.no".into(),
            ..Default::default()
        };
        let second = MissionContact {
            name: "Ola Press".into(),
            role: "Press Officer".into(),
            phone: "+47 988 77 665".into(),
            email: "press@event.no".into(),
            ..Default::default()
        };
        let mut mission = PlannedMission::default();
        mission.title = "Press Briefing".into();
        mission.contacts = vec![first.clone(), second.clone()];
        mission.normalize_contacts();

        let json = serde_json::to_string(&mission).unwrap();
        let mut decoded: PlannedMission = serde_json::from_str(&json).unwrap();
        decoded.normalize_contacts();
        let names: Vec<String> = decoded
            .non_empty_contacts()
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, vec!["Kari Desk", "Ola Press"]);
        assert_eq!(decoded.contact.name, "Kari Desk");

        // Copy preserves all contacts
        let copied = decoded.copied_by_days(1);
        assert_eq!(copied.non_empty_contacts().len(), 2);

        // FolderMissionContext round-trips all contacts AND populates legacy `contact`
        let ctx = decoded.make_folder_context(now_unix_ms());
        let ctx_json = serde_json::to_string(&ctx).unwrap();
        let decoded_ctx: FolderMissionContext = serde_json::from_str(&ctx_json).unwrap();
        let ctx_emails: Vec<String> = decoded_ctx
            .effective_contacts()
            .into_iter()
            .map(|c| c.email)
            .collect();
        assert_eq!(ctx_emails, vec!["desk@agency.no", "press@event.no"]);
        assert_eq!(
            decoded_ctx.contact.as_ref().map(|c| c.email.as_str()),
            Some("desk@agency.no")
        );

        // Legacy single-contact JSON (no `contacts` array, no `MissionContact.id`) decodes cleanly
        let legacy_mission_json = r#"{
            "id": "m-legacy-1",
            "title": "Legacy Shoot",
            "date": "2026-12-22",
            "start_minute": 600,
            "end_minute": 720,
            "contact": { "name": "Legacy Contact", "role": "Editor", "phone": "12345", "email": "old@agency.no" }
        }"#;
        let mut legacy_m: PlannedMission = serde_json::from_str(legacy_mission_json).unwrap();
        legacy_m.normalize_contacts();
        assert_eq!(legacy_m.non_empty_contacts().len(), 1);
        assert_eq!(legacy_m.non_empty_contacts()[0].name, "Legacy Contact");
        assert_eq!(legacy_m.contact.email, "old@agency.no");

        let legacy_ctx_json = r#"{
            "schema_version": 1,
            "mission_id": "m-legacy-1",
            "mission_title": "Legacy Shoot",
            "contact": { "name": "Legacy Contact", "role": "Editor", "phone": "12345", "email": "old@agency.no" }
        }"#;
        let legacy_ctx: FolderMissionContext = serde_json::from_str(legacy_ctx_json).unwrap();
        assert_eq!(legacy_ctx.effective_contacts().len(), 1);
        assert_eq!(legacy_ctx.effective_contacts()[0].name, "Legacy Contact");
    }

    #[test]
    fn quick_mission_presets_and_two_hour_default_duration() {
        let def = PlannedMission::default();
        assert_eq!(def.end_minute - def.start_minute, 120);

        let mut store = MissionPlanStore::default();
        assert!(!store.quick_presets.is_empty());
        let preset = store.quick_presets[0].clone();
        let day = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let created = store.create_from_preset(&preset, day, 9 * 60);
        assert_eq!(created.title, preset.title);
        assert_eq!(created.start_minute, 9 * 60);
        assert_eq!(created.end_minute, 9 * 60 + preset.duration_minutes);
        assert_eq!(store.missions.len(), 1);

        store.quick_presets.clear();
        store.reset_quick_presets();
        assert!(!store.quick_presets.is_empty());
    }
}
