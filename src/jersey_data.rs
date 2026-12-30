//! Jersey-number data exactly as SwiftUI stores it inside `<folder>/.face_data/face_data.json`
//! (`Models/NumberDetection.swift`, `Models/FaceData.swift`). There is no separate sidecar:
//! numbers, decisions and corrections live in the folder's face data, so both apps see them.
//!
//! The face database ([`crate::faces::FaceDatabase`], read and written by
//! [`crate::face_data_store`]) keeps the fields it does not model verbatim. This module reads
//! the jersey view from it ([`from_face_database`]) and writes back only the keys it owns
//! ([`apply_number_data`]); the face database's own reserved save writes the file:
//! - top level: `numberDetections` (array of [`NumberDetection`]) and `activeLens`;
//! - each face (matched by `id`): `jerseyNumber`, `numberConfidence`, `jerseyNumberBox`,
//!   `jerseyColorRGB`, `teamSide`;
//! - each group (matched by `id`): `manualNumber`.
//!
//! Boxes use Vision coordinates (normalised, origin bottom-left), serialised as CGRect
//! `[[x, y], [w, h]]`. Rust's [`crate::faces::FaceBox`] is top-left; convert at the boundary.

// Accessors and the review layout keys are for the review UI (S11).
#![allow(dead_code)]

use crate::faces::FaceDatabase;
use crate::match_roster::TeamSide;
use crate::teams::swift_double;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// SwiftUI `FaceLens` raw value for the Sports lens.
pub const SPORTS_LENS: &str = "sports";

// -----------------------------------------------------------------------------
// Value types
// -----------------------------------------------------------------------------

/// A normalised rectangle in Vision coordinates (origin bottom-left), SwiftUI `CGRect`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VisionRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl VisionRect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn min_x(&self) -> f64 {
        self.x
    }
    pub fn min_y(&self) -> f64 {
        self.y
    }
    pub fn max_x(&self) -> f64 {
        self.x + self.w
    }
    pub fn max_y(&self) -> f64 {
        self.y + self.h
    }
    pub fn mid_x(&self) -> f64 {
        self.x + self.w / 2.0
    }
    pub fn mid_y(&self) -> f64 {
        self.y + self.h / 2.0
    }
    pub fn area(&self) -> f64 {
        self.w.max(0.0) * self.h.max(0.0)
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    pub fn contains_point(&self, px: f64, py: f64) -> bool {
        px >= self.min_x() && px <= self.max_x() && py >= self.min_y() && py <= self.max_y()
    }

    /// `CGRect.intersection`, `None` when the rectangles do not overlap.
    pub fn intersection(&self, other: &VisionRect) -> Option<VisionRect> {
        let x0 = self.min_x().max(other.min_x());
        let y0 = self.min_y().max(other.min_y());
        let x1 = self.max_x().min(other.max_x());
        let y1 = self.max_y().min(other.max_y());
        (x1 > x0 && y1 > y0).then(|| VisionRect::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub fn intersects(&self, other: &VisionRect) -> bool {
        self.intersection(other).is_some()
    }

    /// Intersection over union (0 when disjoint).
    pub fn iou(&self, other: &VisionRect) -> f64 {
        let Some(i) = self.intersection(other) else { return 0.0 };
        let union = self.area() + other.area() - i.area();
        if union <= 0.0 { 0.0 } else { i.area() / union }
    }

    /// Clamp to the unit square (`intersection` with `[0,0,1,1]`).
    pub fn clamped_unit(&self) -> Option<VisionRect> {
        self.intersection(&VisionRect::new(0.0, 0.0, 1.0, 1.0))
    }

    /// Convert from a top-left normalised box (Rust `FaceBox`).
    pub fn from_top_left(x: f64, y: f64, w: f64, h: f64) -> Self {
        VisionRect::new(x, 1.0 - y - h, w, h)
    }

    /// `(x, y, w, h)` as a top-left normalised box.
    pub fn to_top_left(&self) -> (f64, f64, f64, f64) {
        (self.x, 1.0 - self.y - self.h, self.w, self.h)
    }
}

impl Serialize for VisionRect {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        struct Pair(f64, f64);
        impl Serialize for Pair {
            fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                let mut seq = s.serialize_seq(Some(2))?;
                seq.serialize_element(&SwiftDouble(self.0))?;
                seq.serialize_element(&SwiftDouble(self.1))?;
                seq.end()
            }
        }
        let mut seq = s.serialize_seq(Some(2))?;
        seq.serialize_element(&Pair(self.x, self.y))?;
        seq.serialize_element(&Pair(self.w, self.h))?;
        seq.end()
    }
}

impl<'de> Deserialize<'de> for VisionRect {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let v: [[f64; 2]; 2] = Deserialize::deserialize(d)?;
        Ok(VisionRect::new(v[0][0], v[0][1], v[1][0], v[1][1]))
    }
}

struct SwiftDouble(f64);
impl Serialize for SwiftDouble {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        swift_double::serialize(&self.0, s)
    }
}

/// A sampled or configured sRGB colour, components 0…1 (SwiftUI `ColorRGB`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorRgb {
    #[serde(serialize_with = "swift_double::serialize")]
    pub r: f64,
    #[serde(serialize_with = "swift_double::serialize")]
    pub g: f64,
    #[serde(serialize_with = "swift_double::serialize")]
    pub b: f64,
}

impl ColorRgb {
    pub const fn new(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b }
    }
}

impl From<crate::teams::KitColor> for ColorRgb {
    fn from(k: crate::teams::KitColor) -> Self {
        ColorRgb::new(k.r, k.g, k.b)
    }
}

/// Whether a number → player claim is accepted for writing (SwiftUI `NumberClaimState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NumberClaimState {
    Suggested,
    Confirmed,
    /// A sticky user decision; never undone by re-resolution.
    Rejected,
}

/// Serialize an `f32` like Foundation does for `Float`: the shortest `Float` digits (so `0.3`,
/// not `0.30000001192092896`, even when the value passes through a `serde_json::Value`), whole
/// numbers bare.
mod swift_float {
    use serde::Serializer;
    pub fn serialize<S: Serializer>(v: &f32, s: S) -> Result<S::Ok, S::Error> {
        if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e7 {
            s.serialize_i64(*v as i64)
        } else {
            let widened = v.to_string().parse::<f64>().unwrap_or(*v as f64);
            s.serialize_f64(widened)
        }
    }
    pub mod option {
        use serde::Serializer;
        pub fn serialize<S: Serializer>(v: &Option<f32>, s: S) -> Result<S::Ok, S::Error> {
            match v {
                Some(f) => super::serialize(f, s),
                None => s.serialize_none(),
            }
        }
    }
}

/// A jersey number found in a photo: a self-contained identity claim (SwiftUI
/// `NumberDetection`). Unknown keys are preserved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberDetection {
    pub id: String,
    /// Foundation file URL of the photo.
    #[serde(rename = "imageURL")]
    pub image_url: String,
    /// The number, 0…99.
    pub number: u32,
    /// Vision OCR confidence (0…1); 1 after a human correction.
    #[serde(serialize_with = "swift_float::serialize")]
    pub number_confidence: f32,
    pub bounding_box: VisionRect,
    #[serde(rename = "jerseyColorRGB", default, skip_serializing_if = "Option::is_none")]
    pub jersey_color_rgb: Option<ColorRgb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_side: Option<TeamSide>,
    /// A side picked by hand; wins over the colour-derived side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_team_side: Option<TeamSide>,
    /// The face this number was attached to: a hint only, never renames a group.
    #[serde(rename = "associatedFaceID", default, skip_serializing_if = "Option::is_none")]
    pub associated_face_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_player_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_state: Option<NumberClaimState>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl NumberDetection {
    pub fn new(image_url: String, number: u32, confidence: f32, bounding_box: VisionRect) -> Self {
        Self {
            id: crate::teams::new_uuid(),
            image_url,
            number,
            number_confidence: confidence,
            bounding_box,
            jersey_color_rgb: None,
            team_side: None,
            manual_team_side: None,
            associated_face_id: None,
            resolved_player_name: None,
            claim_state: None,
            extra: Map::new(),
        }
    }

    /// Vision's coarse confidences (≈0.3/0.5/1.0) make this a two-step answer.
    pub fn is_uncertain_reading(&self) -> bool {
        self.number_confidence < 0.75
    }

    pub fn effective_claim_state(&self) -> NumberClaimState {
        self.claim_state.unwrap_or(NumberClaimState::Suggested)
    }
}

/// The jersey fields SwiftUI denormalises onto a `DetectedFace`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FaceJersey {
    pub jersey_number: Option<u32>,
    pub number_confidence: Option<f32>,
    pub jersey_number_box: Option<VisionRect>,
    pub jersey_color_rgb: Option<ColorRgb>,
    pub team_side: Option<TeamSide>,
}

impl FaceJersey {
    pub fn clear_number(&mut self) {
        self.jersey_number = None;
        self.number_confidence = None;
        self.jersey_number_box = None;
        self.jersey_color_rgb = None;
    }
}

/// A detected face as the jersey engine sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct JerseyFace {
    /// SwiftUI face UUID, uppercase like Foundation writes it.
    pub id: String,
    /// The photo's file name inside the folder (stable across folder moves).
    pub file_name: String,
    /// Face box in Vision coordinates, unpadded.
    pub face_rect: VisionRect,
    pub group_id: Option<String>,
    pub jersey: FaceJersey,
    /// The face's group decisions, so undoing a jersey step can put them back.
    pub decisions: FaceGroupDecisions,
}

/// SwiftUI `confirmedGroupID` / `rejectedGroupIDs` of a face (uppercase UUID strings).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FaceGroupDecisions {
    pub confirmed_group_id: Option<String>,
    pub rejected_group_ids: Vec<String>,
}

/// A face group as the jersey engine sees it (SwiftUI `FaceGroup` subset).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JerseyGroup {
    pub id: String,
    pub name: Option<String>,
    pub face_ids: Vec<String>,
    /// Hand-assigned display number (Sports lens only; never written into names).
    pub manual_number: Option<u32>,
    pub known_person_id: Option<String>,
    pub excluded_from_person_shown: bool,
    pub user_created: bool,
}

impl JerseyGroup {
    pub fn trimmed_name(&self) -> Option<&str> {
        self.name.as_deref().map(str::trim).filter(|n| !n.is_empty())
    }
}

/// Everything the jersey engine needs from one folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderJerseyData {
    pub folder: PathBuf,
    pub faces: Vec<JerseyFace>,
    pub groups: Vec<JerseyGroup>,
    pub number_detections: Vec<NumberDetection>,
    /// SwiftUI `FolderFaceData.activeLens` raw value (`face`, `redCarpet`, `sports`, …).
    pub active_lens: Option<String>,
    /// How many photos the face scan has recorded (SwiftUI `scannedFiles`).
    pub scanned_photo_count: usize,
}

impl FolderJerseyData {
    pub fn empty(folder: &Path) -> Self {
        Self { folder: folder.to_path_buf(), ..Default::default() }
    }

    /// True when any face or standalone detection carries a number (SwiftUI's
    /// "folder has jersey data").
    pub fn has_jersey_data(&self) -> bool {
        !self.number_detections.is_empty()
            || self.faces.iter().any(|f| f.jersey.jersey_number.is_some())
    }

    pub fn face(&self, id: &str) -> Option<&JerseyFace> {
        self.faces.iter().find(|f| f.id.eq_ignore_ascii_case(id))
    }

    pub fn face_mut(&mut self, id: &str) -> Option<&mut JerseyFace> {
        self.faces.iter_mut().find(|f| f.id.eq_ignore_ascii_case(id))
    }

    pub fn group(&self, id: &str) -> Option<&JerseyGroup> {
        self.groups.iter().find(|g| g.id.eq_ignore_ascii_case(id))
    }

    pub fn group_of_face(&self, face_id: &str) -> Option<&JerseyGroup> {
        let face = self.face(face_id)?;
        match &face.group_id {
            Some(gid) => self.group(gid),
            None => self.groups.iter().find(|g| g.face_ids.iter().any(|f| f.eq_ignore_ascii_case(face_id))),
        }
    }

    pub fn detection(&self, id: &str) -> Option<&NumberDetection> {
        self.number_detections.iter().find(|d| d.id.eq_ignore_ascii_case(id))
    }

    pub fn detection_mut(&mut self, id: &str) -> Option<&mut NumberDetection> {
        self.number_detections.iter_mut().find(|d| d.id.eq_ignore_ascii_case(id))
    }

    /// The photo path for a detection's `imageURL` (by file name inside this folder, so a
    /// moved folder still resolves, like SwiftUI's `rebase`).
    pub fn photo_path(&self, image_url: &str) -> PathBuf {
        self.folder.join(file_name_of_url(image_url))
    }

    /// A Foundation file URL for a photo in this folder.
    pub fn image_url_for(&self, file_name: &str) -> String {
        crate::swift_url::file_url_string(&self.folder.join(file_name), false)
    }
}

/// The last path component of a file URL, percent-decoded and NFC-normalised.
pub fn file_name_of_url(url: &str) -> String {
    let name = crate::swift_url::path_from_file_url(url)
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    crate::swift_url::normalize(&name, crate::swift_url::Form::Nfc)
}

/// NFC file name of a path, for matching photos against stored URLs.
pub fn file_name_key(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::swift_url::normalize(&name, crate::swift_url::Form::Nfc)
}

// -----------------------------------------------------------------------------
// Reading
// -----------------------------------------------------------------------------

fn opt_u32(v: Option<&Value>) -> Option<u32> {
    v.and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok())
}

fn opt_rect(v: Option<&Value>) -> Option<VisionRect> {
    v.and_then(|v| serde_json::from_value(v.clone()).ok())
}

fn opt_color(v: Option<&Value>) -> Option<ColorRgb> {
    v.and_then(|v| serde_json::from_value(v.clone()).ok())
}

fn opt_side(v: Option<&Value>) -> Option<TeamSide> {
    v.and_then(|v| serde_json::from_value(v.clone()).ok())
}

fn face_jersey(fields: &Map<String, Value>) -> FaceJersey {
    FaceJersey {
        jersey_number: opt_u32(fields.get(FACE_KEYS[0])),
        number_confidence: fields.get(FACE_KEYS[1]).and_then(Value::as_f64).map(|c| c as f32),
        jersey_number_box: opt_rect(fields.get(FACE_KEYS[2])),
        jersey_color_rgb: opt_color(fields.get(FACE_KEYS[3])),
        team_side: opt_side(fields.get(FACE_KEYS[4])),
    }
}

/// The jersey view of a folder's face database: its faces and groups (ids as Foundation UUID
/// strings, boxes in Vision coordinates) with the number fields SwiftUI stored on them, and
/// its `numberDetections` (duplicate ids dropped, keeping the first, like `deduplicateIDs`).
pub fn from_face_database(folder: &Path, db: &FaceDatabase) -> FolderJerseyData {
    let mut data = FolderJerseyData::empty(folder);
    data.scanned_photo_count = db.scanned_photos.len();
    for det in &db.detections {
        let b = det.bbox;
        data.faces.push(JerseyFace {
            id: det.id.to_string(),
            file_name: crate::swift_url::normalize(&det.photo_name, crate::swift_url::Form::Nfc),
            face_rect: VisionRect::from_top_left(b.x as f64, b.y as f64, b.w as f64, b.h as f64),
            group_id: (!det.cluster_id.is_nil()).then(|| det.cluster_id.to_string()),
            jersey: face_jersey(&det.swift.extra),
            decisions: FaceGroupDecisions {
                confirmed_group_id: det.confirmed_cluster_id.map(|g| g.to_string()),
                rejected_group_ids: det.rejected_cluster_ids.iter().map(|g| g.to_string()).collect(),
            },
        });
    }
    for c in &db.clusters {
        data.groups.push(JerseyGroup {
            id: c.id.to_string(),
            name: c.name.clone(),
            face_ids: c.face_ids.iter().map(|f| f.to_string()).collect(),
            manual_number: opt_u32(c.extra.get("manualNumber")),
            known_person_id: c.known_person_id.map(|p| p.to_string()),
            excluded_from_person_shown: c.ignored,
            user_created: c.user_created,
        });
    }
    let mut seen = std::collections::HashSet::new();
    for d in db.swift.number_detections.iter().flatten() {
        if let Ok(det) = serde_json::from_value::<NumberDetection>(d.clone())
            && seen.insert(det.id.to_ascii_uppercase())
        {
            data.number_detections.push(det);
        }
    }
    data.active_lens = db.swift.active_lens.clone();
    data
}

// -----------------------------------------------------------------------------
// Writing (only the number keys, into the face database's preserved fields)
// -----------------------------------------------------------------------------

/// What a save of jersey numbers did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// The folder has no face data yet; numbers stay in memory.
    NoFaceData,
}

const FACE_KEYS: [&str; 5] =
    ["jerseyNumber", "numberConfidence", "jerseyNumberBox", "jerseyColorRGB", "teamSide"];

/// Set or remove `key`; returns true when the map changed.
fn set_or_remove(obj: &mut Map<String, Value>, key: &str, value: Option<Value>) -> bool {
    match value {
        Some(v) => {
            if obj.get(key) == Some(&v) {
                return false;
            }
            obj.insert(key.to_string(), v);
            true
        }
        None => obj.remove(key).is_some(),
    }
}

fn float_value(f: f32) -> Value {
    serde_json::to_value(FloatOut(f)).unwrap_or(Value::Null)
}

struct FloatOut(f32);
impl Serialize for FloatOut {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        swift_float::serialize(&self.0, s)
    }
}

/// Write the number keys of `data` into the face database (see the module docs). Faces and
/// groups the database no longer has are skipped. Returns true when anything changed, after
/// recording a data change; the caller saves the database.
pub fn apply_number_data(db: &mut FaceDatabase, data: &FolderJerseyData) -> bool {
    let mut changed = false;
    if !data.number_detections.is_empty() || db.swift.number_detections.is_some() {
        let values: Vec<Value> = data
            .number_detections
            .iter()
            .filter_map(|d| serde_json::to_value(d).ok())
            .collect();
        if db.swift.number_detections.as_ref() != Some(&values) {
            db.swift.number_detections = Some(values);
            changed = true;
        }
    }
    if let Some(lens) = &data.active_lens
        && db.swift.active_lens.as_ref() != Some(lens)
    {
        db.swift.active_lens = Some(lens.clone());
        changed = true;
    }
    let by_face: HashMap<String, &JerseyFace> =
        data.faces.iter().map(|f| (f.id.to_ascii_uppercase(), f)).collect();
    for det in &mut db.detections {
        let Some(jf) = by_face.get(&det.id.to_string()) else { continue };
        let j = &jf.jersey;
        let fields = &mut det.swift.extra;
        changed |= set_or_remove(fields, FACE_KEYS[0], j.jersey_number.map(Value::from));
        changed |= set_or_remove(fields, FACE_KEYS[1], j.number_confidence.map(float_value));
        changed |= set_or_remove(fields, FACE_KEYS[2], j.jersey_number_box.and_then(|b| serde_json::to_value(b).ok()));
        changed |= set_or_remove(fields, FACE_KEYS[3], j.jersey_color_rgb.and_then(|c| serde_json::to_value(c).ok()));
        changed |= set_or_remove(fields, FACE_KEYS[4], j.team_side.map(|s| Value::String(s.raw_value().into())));
    }
    let by_group: HashMap<String, &JerseyGroup> =
        data.groups.iter().map(|g| (g.id.to_ascii_uppercase(), g)).collect();
    for c in &mut db.clusters {
        if let Some(g) = by_group.get(&c.id.to_string()) {
            changed |= set_or_remove(&mut c.extra, "manualNumber", g.manual_number.map(Value::from));
        }
    }
    if changed {
        db.note_data_change();
    }
    changed
}

/// Remove every jersey number from the face database (SwiftUI `removingJerseyData`):
/// standalone and face-attached numbers, their claims and team sides, and the Sports lens
/// choice (which marks a folder as jersey-scanned). Faces, groups, names, hand-typed group
/// numbers and the match setup stay. Returns true when anything changed, after recording a
/// user edit; the caller saves.
pub fn remove_jersey_data(db: &mut FaceDatabase) -> bool {
    let mut changed = db.swift.number_detections.take().is_some();
    for det in &mut db.detections {
        for key in FACE_KEYS {
            changed |= det.swift.extra.remove(key).is_some();
        }
    }
    if db.swift.active_lens.as_deref() == Some(SPORTS_LENS) {
        db.swift.active_lens = None;
        changed = true;
    }
    if let Some(Value::Object(states)) = db.swift.lens_states.as_mut() {
        changed |= states.remove(SPORTS_LENS).is_some();
    }
    if changed {
        db.note_user_edit();
    }
    changed
}

/// True when saving `db` would create face data out of nothing (no faces, nothing scanned,
/// and no file yet): jersey numbers alone never create `face_data.json`.
pub fn is_empty_new_face_data(db: &FaceDatabase) -> bool {
    db.detections.is_empty()
        && db.scanned_photos.is_empty()
        && db.disk_baseline == crate::face_data_store::DiskBaseline::Absent
}

// -----------------------------------------------------------------------------
// Sports settings (SwiftUI UserDefaults keys)
// -----------------------------------------------------------------------------

/// SwiftUI's sports preferences, same keys and value shapes.
pub mod settings {
    pub const MODE_ENABLED: &str = "sports.modeEnabled";
    pub const OCR_CONFIDENCE_THRESHOLD: &str = "sports.ocrConfidenceThreshold";
    pub const NUMBER_MIN_HEIGHT_FRACTION: &str = "sports.numberMinHeightFraction";
    pub const COLOR_DISTANCE_THRESHOLD: &str = "sports.colorDistanceThreshold";
    pub const REVIEW_SIDEBAR_WIDTH: &str = "sportsReviewSidebarWidth";
    pub const REVIEW_QUEUE_EXPANDED: &str = "reviewQueueExpanded";
    pub const REVIEW_QUEUE_EXPANDED_WIDTH: &str = "reviewQueueExpandedWidth";

    pub const DEFAULT_OCR_CONFIDENCE_THRESHOLD: f32 = 0.5;
    pub const DEFAULT_NUMBER_MIN_HEIGHT_FRACTION: f64 = 0.02;
    pub const DEFAULT_REVIEW_SIDEBAR_WIDTH: f64 = 340.0;
    pub const DEFAULT_REVIEW_QUEUE_EXPANDED_WIDTH: f64 = 760.0;

    fn defaults() -> &'static crate::swift_defaults::SwiftDefaults {
        crate::swift_defaults::shared()
    }

    /// Minimum Vision OCR confidence to accept a number (default 0.5).
    pub fn ocr_confidence_threshold() -> f32 {
        defaults()
            .float(OCR_CONFIDENCE_THRESHOLD)
            .map(|v| v as f32)
            .unwrap_or(DEFAULT_OCR_CONFIDENCE_THRESHOLD)
    }

    /// Minimum number-box height as a fraction of the image height (default 0.02).
    pub fn number_min_height_fraction() -> f64 {
        defaults().float(NUMBER_MIN_HEIGHT_FRACTION).unwrap_or(DEFAULT_NUMBER_MIN_HEIGHT_FRACTION)
    }

    pub fn review_sidebar_width() -> f64 {
        defaults().float(REVIEW_SIDEBAR_WIDTH).unwrap_or(DEFAULT_REVIEW_SIDEBAR_WIDTH)
    }

    pub fn set_review_sidebar_width(w: f64) {
        let _ = defaults().set_float(REVIEW_SIDEBAR_WIDTH, w);
    }

    pub fn review_queue_expanded() -> bool {
        defaults().bool(REVIEW_QUEUE_EXPANDED).unwrap_or(false)
    }

    pub fn set_review_queue_expanded(v: bool) {
        let _ = defaults().set_bool(REVIEW_QUEUE_EXPANDED, v);
    }

    pub fn review_queue_expanded_width() -> f64 {
        defaults().float(REVIEW_QUEUE_EXPANDED_WIDTH).unwrap_or(DEFAULT_REVIEW_QUEUE_EXPANDED_WIDTH)
    }

    pub fn set_review_queue_expanded_width(w: f64) {
        let _ = defaults().set_float(REVIEW_QUEUE_EXPANDED_WIDTH, w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faces::FaceDataLoad;

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("apa_jersey_data_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join(crate::face_data_store::FACE_DATA_DIR)).unwrap();
        p
    }

    /// Trimmed `face_data.json` in SwiftUI's format, with keys this module does not own.
    const FACE_DATA: &str = r#"{
  "activeLens" : "face",
  "embeddingVersion" : 3,
  "faces" : [
    {
      "blurScore" : 0.6662056,
      "confidence" : 1,
      "faceRect" : [
        [
          0.37008631229400635,
          0.8370429873466492
        ],
        [
          0.03671778738498688,
          0.05506995692849159
        ]
      ],
      "groupID" : "C6EA8FBC-D7C1-4621-9027-5DB8E2B170E9",
      "id" : "781B0E88-B342-4F01-952A-DD1BE23825A1",
      "imageURL" : "file:\/\/\/Users\/x\/Kristin_Ha%CC%8Andball\/Ha%CC%8Andball-1.jpg",
      "jerseyColorRGB" : {
        "b" : 0.5372549019607843,
        "g" : 0.2823529411764706,
        "r" : 0.043137254901960784
      },
      "jerseyNumber" : 25,
      "jerseyNumberBox" : [
        [
          0.3440111758405342,
          0.7660746899569506
        ],
        [
          0.04374091327190399,
          0.041293080617753164
        ]
      ],
      "numberConfidence" : 1,
      "teamSide" : "home"
    },
    {
      "faceRect" : [
        [
          0.5,
          0.5
        ],
        [
          0.1,
          0.1
        ]
      ],
      "id" : "AA01AAB8-BCA0-4B5E-889D-3CB6BD2260E9",
      "imageURL" : "file:\/\/\/Users\/x\/Kristin_Ha%CC%8Andball\/Ha%CC%8Andball-2.jpg"
    }
  ],
  "folderURL" : "file:\/\/\/Users\/x\/Kristin_Ha%CC%8Andball\/",
  "groups" : [
    {
      "faceIDs" : [
        "781B0E88-B342-4F01-952A-DD1BE23825A1"
      ],
      "id" : "C6EA8FBC-D7C1-4621-9027-5DB8E2B170E9",
      "name" : "Henny Ella Reistad",
      "representativeFaceID" : "781B0E88-B342-4F01-952A-DD1BE23825A1"
    }
  ],
  "numberDetections" : [
    {
      "boundingBox" : [
        [
          0.16055368559340447,
          0.38864467750006426
        ],
        [
          0.06633989720512892,
          0.04688646924364699
        ]
      ],
      "claimState" : "rejected",
      "id" : "5F08A7EB-17E6-44DD-ACC6-53A400677ED8",
      "imageURL" : "file:\/\/\/Users\/x\/Kristin_Ha%CC%8Andball\/Ha%CC%8Andball-2.jpg",
      "jerseyColorRGB" : {
        "b" : 0.4117647058823529,
        "g" : 0.34509803921568627,
        "r" : 0.7490196078431373
      },
      "number" : 10,
      "numberConfidence" : 0.5,
      "resolvedPlayerName" : "Elisabet Cesáreo Romero",
      "teamSide" : "away"
    }
  ],
  "scanComplete" : true,
  "scannedFiles" : {
    "\/Users\/x\/Kristin_Håndball\/Håndball-1.jpg" : {
      "fileSize" : 23741625,
      "modificationDate" : 820262164
    }
  }
}"#;

    const FOLDER: &str = "/Users/x/Kristin_H\u{e5}ndball";

    fn decoded() -> FaceDatabase {
        crate::face_data_store::decode(FACE_DATA.as_bytes(), Path::new(FOLDER)).unwrap()
    }

    #[test]
    fn reads_the_jersey_view_from_the_face_database() {
        let data = from_face_database(Path::new(FOLDER), &decoded());
        assert_eq!(data.faces.len(), 2);
        assert_eq!(data.faces[0].id, "781B0E88-B342-4F01-952A-DD1BE23825A1");
        assert_eq!(data.faces[0].jersey.jersey_number, Some(25));
        assert_eq!(data.faces[0].jersey.team_side, Some(TeamSide::Home));
        assert_eq!(data.faces[0].file_name, "H\u{e5}ndball-1.jpg");
        assert!((data.faces[0].face_rect.y - 0.8370429873466492).abs() < 1e-6, "Vision coordinates");
        assert_eq!(data.number_detections[0].claim_state, Some(NumberClaimState::Rejected));
        assert!(data.number_detections[0].is_uncertain_reading());
        assert_eq!(data.groups[0].trimmed_name(), Some("Henny Ella Reistad"));
        assert_eq!(data.group_of_face("781b0e88-b342-4f01-952a-dd1be23825a1").unwrap().id, data.groups[0].id);
        assert!(data.has_jersey_data());
        assert_eq!(data.active_lens.as_deref(), Some("face"));
    }

    #[test]
    fn writes_only_the_number_keys_into_the_face_database() {
        let mut db = decoded();
        db.swift.last_scan_date = 1.0; // the sample has none, so encode would use the clock
        let mut data = from_face_database(Path::new(FOLDER), &db);
        let before = crate::face_data_store::encode(&db, Path::new(FOLDER)).unwrap();
        assert!(!apply_number_data(&mut db, &data), "unchanged data changes nothing");
        assert_eq!(crate::face_data_store::encode(&db, Path::new(FOLDER)).unwrap(), before);

        // Correct the rejected number, number a face, set a manual group number, switch lens.
        let det = data.number_detections[0].clone();
        let d = data.detection_mut(&det.id).unwrap();
        d.number = 11;
        d.number_confidence = 1.0;
        d.claim_state = Some(NumberClaimState::Suggested);
        d.resolved_player_name = None;
        let face = data.face_mut("AA01AAB8-BCA0-4B5E-889D-3CB6BD2260E9").unwrap();
        face.jersey.jersey_number = Some(7);
        face.jersey.number_confidence = Some(0.3);
        face.jersey.jersey_number_box = Some(VisionRect::new(0.5, 0.3, 0.05, 0.04));
        data.faces[0].jersey.clear_number();
        data.groups[0].manual_number = Some(25);
        data.active_lens = Some(SPORTS_LENS.into());
        let extra = NumberDetection::new(data.image_url_for("H\u{e5}ndball-1.jpg"), 4, 1.0, VisionRect::new(0.1, 0.1, 0.02, 0.03));
        data.number_detections.push(extra);
        let revision = db.data_revision;
        assert!(apply_number_data(&mut db, &data));
        assert_ne!(db.data_revision, revision, "a data change is recorded");

        let text = String::from_utf8(crate::face_data_store::encode(&db, Path::new(FOLDER)).unwrap()).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["numberDetections"][0]["number"], 11);
        assert_eq!(v["numberDetections"][0]["numberConfidence"], 1);
        assert!(v["numberDetections"][0].get("resolvedPlayerName").is_none());
        assert_eq!(v["numberDetections"][1]["number"], 4);
        assert_eq!(v["faces"][1]["jerseyNumber"], 7);
        assert_eq!(v["faces"][1]["numberConfidence"].as_f64(), Some(0.3), "Float written with Float digits");
        assert!(v["faces"][0].get("jerseyNumber").is_none());
        assert_eq!(v["faces"][0]["teamSide"], "home", "side stays when only the number is cleared");
        assert_eq!(v["groups"][0]["manualNumber"], 25);
        assert_eq!(v["groups"][0]["representativeFaceID"], "781B0E88-B342-4F01-952A-DD1BE23825A1");
        assert_eq!(v["activeLens"], "sports");
        assert_eq!(v["embeddingVersion"], 3);

        let reread = from_face_database(Path::new(FOLDER), &crate::face_data_store::decode(text.as_bytes(), Path::new(FOLDER)).unwrap());
        assert_eq!(reread.number_detections, data.number_detections);
        assert_eq!(reread.faces[1].jersey, data.faces[1].jersey);
    }

    #[test]
    fn numbers_reach_disk_through_the_face_database_save() {
        let folder = tmp("save");
        std::fs::write(crate::face_data_store::data_file_path(&folder), FACE_DATA).unwrap();
        let FaceDataLoad::Loaded(mut db) = FaceDatabase::load_detailed(&folder) else { panic!("loads") };
        let mut data = from_face_database(&folder, &db);
        data.groups[0].manual_number = Some(9);
        assert!(apply_number_data(&mut db, &data));
        db.save(&folder).unwrap();
        let FaceDataLoad::Loaded(again) = FaceDatabase::load_detailed(&folder) else { panic!("reloads") };
        assert_eq!(from_face_database(&folder, &again).groups[0].manual_number, Some(9));
        let _ = std::fs::remove_dir_all(&folder);
    }

    // SportsTaggingTests.removingJerseyDataKeepsFaces
    #[test]
    fn removing_jersey_data_keeps_faces_groups_and_manual_numbers() {
        let mut db = decoded();
        let mut data = from_face_database(Path::new(FOLDER), &db);
        data.groups[0].manual_number = Some(14);
        data.active_lens = Some(SPORTS_LENS.into());
        apply_number_data(&mut db, &data);
        db.swift.lens_states = Some(serde_json::json!({"sports": {"x": 1}, "face": {"y": 2}}));
        assert!(crate::jersey_scan::was_scanned_for_jerseys(&from_face_database(Path::new(FOLDER), &db)));

        let faces = db.detections.len();
        assert!(remove_jersey_data(&mut db));
        let cleaned = from_face_database(Path::new(FOLDER), &db);
        assert!(db.swift.number_detections.is_none());
        assert_eq!(cleaned.faces.len(), faces);
        assert!(cleaned.faces.iter().all(|f| f.jersey == FaceJersey::default()), "face numbers and sides go");
        assert_eq!(cleaned.groups[0].trimmed_name(), Some("Henny Ella Reistad"));
        assert_eq!(cleaned.groups[0].manual_number, Some(14), "hand-typed group numbers stay");
        assert_eq!(db.swift.active_lens, None);
        assert_eq!(db.swift.lens_states, Some(serde_json::json!({"face": {"y": 2}})));
        assert!(!crate::jersey_scan::was_scanned_for_jerseys(&cleaned));
        assert!(!remove_jersey_data(&mut db), "nothing left to remove");
    }

    #[test]
    fn numbers_alone_never_create_face_data() {
        let db = FaceDatabase::new_for_absent_file();
        assert!(is_empty_new_face_data(&db));
        assert!(!is_empty_new_face_data(&decoded()));
    }

    #[test]
    fn rect_conversions_and_geometry() {
        let r = VisionRect::from_top_left(0.1, 0.2, 0.3, 0.4);
        assert!((r.y - 0.4).abs() < 1e-12);
        let (x, y, w, h) = r.to_top_left();
        assert!((x - 0.1).abs() < 1e-12 && (y - 0.2).abs() < 1e-12 && (w - 0.3).abs() < 1e-12 && (h - 0.4).abs() < 1e-12);
        let a = VisionRect::new(0.0, 0.0, 0.2, 0.2);
        let b = VisionRect::new(0.1, 0.1, 0.2, 0.2);
        assert!((a.iou(&b) - 0.01 / 0.07).abs() < 1e-9);
        assert!(a.intersection(&VisionRect::new(0.5, 0.5, 0.1, 0.1)).is_none());
    }
}

#[cfg(test)]
mod real_data_tests {
    use super::*;

    /// Validates against a COPY of a real SwiftUI `face_data.json`:
    /// `APA_SWIFT_FACE_DATA_SAMPLE=/tmp/copy/face_data.json cargo test real_swift_face_data -- --ignored`.
    /// Reading the jersey view and writing it back unchanged must change nothing: no number key
    /// and no other value. (Byte layout is `face_data_store`'s concern; compared as JSON.)
    #[test]
    #[ignore]
    fn real_swift_face_data_round_trips_unchanged() {
        let Ok(sample) = std::env::var("APA_SWIFT_FACE_DATA_SAMPLE") else { return };
        let original = std::fs::read(&sample).unwrap();
        let folder = Path::new(&sample).parent().and_then(Path::parent).unwrap().to_path_buf();
        let mut db = crate::face_data_store::decode(&original, &folder).unwrap();
        let data = from_face_database(&folder, &db);
        eprintln!(
            "faces {} (numbered {}), groups {}, detections {}",
            data.faces.len(),
            data.faces.iter().filter(|f| f.jersey.jersey_number.is_some()).count(),
            data.groups.len(),
            data.number_detections.len()
        );
        assert!(!apply_number_data(&mut db, &data), "an unchanged view changes nothing");
        let rewritten = crate::face_data_store::encode(&db, &folder).unwrap();
        let a: Value = serde_json::from_slice(&original).unwrap();
        let b: Value = serde_json::from_slice(&rewritten).unwrap();
        fn first_diff(path: &str, a: &Value, b: &Value) -> Option<String> {
            match (a, b) {
                (Value::Object(x), Value::Object(y)) => {
                    for k in x.keys().chain(y.keys()) {
                        let (va, vb) = (x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null));
                        if let Some(d) = first_diff(&format!("{path}.{k}"), va, vb) {
                            return Some(d);
                        }
                    }
                    None
                }
                (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
                    .iter()
                    .zip(y)
                    .enumerate()
                    .find_map(|(i, (va, vb))| first_diff(&format!("{path}[{i}]"), va, vb)),
                // Float fields may come back with Double digits (face_data_store's concern).
                (Value::Number(x), Value::Number(y))
                    if x.as_f64().zip(y.as_f64()).is_some_and(|(p, q)| p as f32 == q as f32) =>
                {
                    None
                }
                _ if a == b => None,
                _ => Some(format!("{path}: swift {a} rust {b}")),
            }
        }
        // The keys this module owns must come back exactly.
        let owned = |v: &Value| -> Value {
            let pick = |o: &Value, keys: &[&str]| -> Value {
                Value::Object(keys.iter().filter_map(|k| o.get(*k).map(|x| (k.to_string(), x.clone()))).collect())
            };
            serde_json::json!({
                "numberDetections": v.get("numberDetections"),
                "activeLens": v.get("activeLens"),
                "faces": v["faces"].as_array().unwrap().iter().map(|f| pick(f, &["id", "jerseyNumber", "numberConfidence", "jerseyNumberBox", "jerseyColorRGB", "teamSide"])).collect::<Vec<_>>(),
                "groups": v["groups"].as_array().unwrap().iter().map(|g| pick(g, &["id", "manualNumber"])).collect::<Vec<_>>(),
            })
        };
        if let Some(d) = first_diff("", &owned(&a), &owned(&b)) {
            panic!("number key changed: {d}");
        }
        // Anything else is face_data_store's; report it.
        if let Some(d) = first_diff("", &a, &b) {
            eprintln!("note: face_data_store rewrote a non-number value, first at {d}");
        }
    }
}
