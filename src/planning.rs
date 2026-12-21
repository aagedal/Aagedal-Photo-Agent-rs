use crate::metadata::PhotoMetadata;
use crate::templates::app_config_dir;
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};
use serde::{Deserialize, Serialize};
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
            Self::Blue => "Blue",
            Self::Teal => "Teal",
            Self::Purple => "Purple",
            Self::Orange => "Orange",
            Self::Green => "Green",
            Self::Red => "Red",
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
            Self::FifteenMinutes => "15 min",
            Self::ThirtyMinutes => "30 min",
            Self::SixtyMinutes => "1 hr",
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

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MissionContact {
    pub name: String,
    pub role: String,
    pub email: String,
    pub phone: String,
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
    pub prioritized_people: Vec<String>,
    pub match_team_ids: Vec<String>,
    pub shoot_notes: String,
    pub contact: MissionContact,
    pub linked_folder_paths: Vec<String>,
}

impl Default for PlannedMission {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            id: generate_mission_id(),
            title: "New Mission".to_string(),
            date: today.format("%Y-%m-%d").to_string(),
            start_minute: 12 * 60,
            end_minute: 15 * 60,
            color_hex: MissionColorPreset::Blue.hex().to_string(),
            metadata: PhotoMetadata::default(),
            include_gps: true,
            prioritized_people: Vec::new(),
            match_team_ids: Vec::new(),
            shoot_notes: String::new(),
            contact: MissionContact::default(),
            linked_folder_paths: Vec::new(),
        }
    }
}

impl PlannedMission {
    pub fn parsed_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(&self.date, "%Y-%m-%d").ok()
    }

    pub fn display_title(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() {
            t.to_string()
        } else if !self.metadata.headline.trim().is_empty() {
            self.metadata.headline.trim().to_string()
        } else {
            "Untitled Mission".to_string()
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
        copy
    }

    pub fn shift_days(&mut self, delta_days: i64) {
        if let Some(d) = self.parsed_date() {
            self.date = (d + Duration::days(delta_days))
                .format("%Y-%m-%d")
                .to_string();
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
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("m-{ts:x}-{n}")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MissionPlanStore {
    pub missions: Vec<PlannedMission>,
}

impl MissionPlanStore {
    pub fn mission(&self, id: &str) -> Option<&PlannedMission> {
        self.missions.iter().find(|m| m.id == id)
    }

    pub fn mission_mut(&mut self, id: &str) -> Option<&mut PlannedMission> {
        self.missions.iter_mut().find(|m| m.id == id)
    }

    pub fn upsert(&mut self, mission: PlannedMission) {
        if let Some(existing) = self.missions.iter_mut().find(|m| m.id == mission.id) {
            *existing = mission;
        } else {
            self.missions.push(mission);
        }
        self.sort_missions();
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

    pub fn link_folder(&mut self, mission_id: &str, folder: &Path) {
        let folder_str = folder.to_string_lossy().to_string();
        for m in &mut self.missions {
            m.linked_folder_paths.retain(|p| p != &folder_str);
        }
        if let Some(target) = self.mission_mut(mission_id) {
            target.linked_folder_paths.push(folder_str);
        }
    }

    pub fn mission_for_folder(&self, folder: &Path) -> Option<&PlannedMission> {
        let folder_str = folder.to_string_lossy();
        self.missions
            .iter()
            .find(|m| m.linked_folder_paths.iter().any(|p| p == folder_str.as_ref()))
    }
}

/// Placed clip in a day track with non-overlapping sub-lane index.
#[derive(Debug, Clone)]
pub struct PlacedMissionClip {
    pub mission_id: String,
    pub sub_lane: usize,
    pub start_minute: i32,
    pub end_minute: i32,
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

pub fn month_title(year: i32, month: u32) -> String {
    NaiveDate::from_ymd_opt(year, month, 1)
        .map(|d| d.format("%B %Y").to_string())
        .unwrap_or_else(|| format!("{year}-{month:02}"))
}

pub fn missions_file_path() -> PathBuf {
    app_config_dir().join("missions.json")
}

pub fn load_mission_store() -> MissionPlanStore {
    let path = missions_file_path();
    let Ok(bytes) = std::fs::read(&path) else {
        return MissionPlanStore::default();
    };
    let mut store: MissionPlanStore = serde_json::from_slice(&bytes).unwrap_or_default();
    store.sort_missions();
    store
}

pub fn save_mission_store(store: &MissionPlanStore) {
    let path = missions_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(store) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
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
    fn magnetic_snap_sticks_to_neighbor_edge() {
        let snapped = snap_minute_magnetic(730, 15, &[720], 360, 1440);
        assert_eq!(snapped, 720);
        let regular = snap_minute_magnetic(788, 15, &[720], 360, 1440);
        assert_eq!(regular, 795);
    }

    #[test]
    fn month_cells_and_shift_month_work() {
        let cells = monday_first_month_cells(2026, 12);
        assert!(cells.len() % 7 == 0);
        assert!(cells.iter().flatten().count() == 31);
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
    }

    #[test]
    fn magnetic_clip_move_snaps_start_or_end_to_neighbor_edges() {
        // Clip of 120m dragged near neighbor ending at 720 snaps start to 720
        assert_eq!(snap_clip_move_magnetic(728, 120, &[720, 1080], 15, 0, 1440), 720);
        // Clip of 120m dragged so its end (raw_start + 120 = 1072) is near 1080 snaps flush to 960..1080
        assert_eq!(snap_clip_move_magnetic(952, 120, &[720, 1080], 15, 0, 1440), 960);
    }

    #[test]
    fn apply_template_to_mission_populates_iptc_and_deduplicates_keywords() {
        let mut mission = PlannedMission::default();
        mission.metadata.keywords = vec!["press".into()];

        let mut tpl = crate::templates::MetadataTemplate::default();
        tpl.headline = "Summit Press Brief".into();
        tpl.creators = vec!["Jane Doe".into()];
        tpl.event = "Nordic Summit".into();
        tpl.location_created.city = "Oslo".into();
        tpl.location_created.country = "Norway".into();
        tpl.keywords = vec!["Press".into(), "politics".into()];

        apply_template_to_mission(&mut mission, &tpl);
        assert_eq!(mission.metadata.headline, "Summit Press Brief");
        assert_eq!(mission.metadata.creators, vec!["Jane Doe".to_string()]);
        assert_eq!(mission.metadata.event, "Nordic Summit");
        assert_eq!(mission.metadata.location_created.city, "Oslo");
        assert_eq!(mission.metadata.keywords.len(), 2);
        assert!(mission.metadata.keywords.iter().any(|k| k == "politics"));
    }
}
