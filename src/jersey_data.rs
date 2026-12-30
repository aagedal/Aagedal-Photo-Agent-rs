//! Jersey-number data exactly as SwiftUI stores it inside `<folder>/.face_data/face_data.json`
//! (`Models/NumberDetection.swift`, `Models/FaceData.swift`). There is no separate sidecar:
//! numbers, decisions and corrections live in the folder's face data, so both apps see them.
//!
//! The keys this module owns (and the only ones [`save_number_data`] rewrites):
//! - top level: `numberDetections` (array of [`NumberDetection`]) and `activeLens`;
//! - each face (matched by `id`): `jerseyNumber`, `numberConfidence`, `jerseyNumberBox`,
//!   `jerseyColorRGB`, `teamSide`;
//! - each group (matched by `id`): `manualNumber`.
//!
//! Everything else in the file is preserved byte-for-byte in value (read as
//! `serde_json::Value`, re-encoded in Foundation's format), under SwiftUI's folder reservation,
//! written atomically. A folder without `face_data.json` (a folder only the Rust face scanner
//! has seen) keeps its numbers in memory; this module never creates a partial face data file.
//!
//! Boxes use Vision coordinates (normalised, origin bottom-left), serialised as CGRect
//! `[[x, y], [w, h]]`. Rust's [`crate::faces::FaceBox`] is top-left; convert at the boundary.

use crate::match_roster::{FACE_DATA_DIR_NAME, TeamSide};
use crate::teams::swift_double;
use anyhow::{Result, anyhow};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const FACE_DATA_FILE_NAME: &str = "face_data.json";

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
    /// SwiftUI face UUID (or the Rust face id as a string for Rust-only folders).
    pub id: String,
    /// The photo's file name inside the folder (stable across folder moves).
    pub file_name: String,
    /// Face box in Vision coordinates, unpadded.
    pub face_rect: VisionRect,
    pub group_id: Option<String>,
    pub jersey: FaceJersey,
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

/// Where a folder's faces came from, which decides whether numbers can be persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FaceDataSource {
    /// SwiftUI's `face_data.json`: numbers persist into it.
    SwiftFaceData,
    /// Only the Rust face database: numbers stay in memory.
    RustFaceDatabase,
    #[default]
    None,
}

/// Everything the jersey engine needs from one folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderJerseyData {
    pub folder: PathBuf,
    pub source: FaceDataSource,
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

pub fn face_data_path(folder: &Path) -> PathBuf {
    folder.join(FACE_DATA_DIR_NAME).join(FACE_DATA_FILE_NAME)
}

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

/// Parse the jersey view of a `face_data.json` value.
pub fn parse_face_data(folder: &Path, root: &Value) -> FolderJerseyData {
    let mut data = FolderJerseyData::empty(folder);
    data.source = FaceDataSource::SwiftFaceData;
    for f in root.get("faces").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = f.get("id").and_then(Value::as_str) else { continue };
        let Some(face_rect) = opt_rect(f.get("faceRect")) else { continue };
        let url = f.get("imageURL").and_then(Value::as_str).unwrap_or_default();
        data.faces.push(JerseyFace {
            id: id.to_string(),
            file_name: file_name_of_url(url),
            face_rect,
            group_id: f.get("groupID").and_then(Value::as_str).map(str::to_string),
            jersey: FaceJersey {
                jersey_number: opt_u32(f.get("jerseyNumber")),
                number_confidence: f.get("numberConfidence").and_then(Value::as_f64).map(|c| c as f32),
                jersey_number_box: opt_rect(f.get("jerseyNumberBox")),
                jersey_color_rgb: opt_color(f.get("jerseyColorRGB")),
                team_side: opt_side(f.get("teamSide")),
            },
        });
    }
    for g in root.get("groups").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = g.get("id").and_then(Value::as_str) else { continue };
        data.groups.push(JerseyGroup {
            id: id.to_string(),
            name: g.get("name").and_then(Value::as_str).map(str::to_string),
            face_ids: g
                .get("faceIDs")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
            manual_number: opt_u32(g.get("manualNumber")),
            known_person_id: g.get("knownPersonID").and_then(Value::as_str).map(str::to_string),
            excluded_from_person_shown: g
                .get("excludedFromPersonShown")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            user_created: g.get("userCreated").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    // Duplicate ids are dropped on load, keeping the first (SwiftUI `deduplicateIDs`).
    let mut seen = std::collections::HashSet::new();
    for d in root.get("numberDetections").and_then(Value::as_array).into_iter().flatten() {
        if let Ok(det) = serde_json::from_value::<NumberDetection>(d.clone())
            && seen.insert(det.id.to_ascii_uppercase())
        {
            data.number_detections.push(det);
        }
    }
    data.active_lens = root.get("activeLens").and_then(Value::as_str).map(str::to_string);
    data.scanned_photo_count = root.get("scannedFiles").and_then(Value::as_object).map_or(0, Map::len);
    data
}

/// Load a folder's jersey data from `face_data.json`; `Ok(None)` when the file is absent.
pub fn load_face_data(folder: &Path) -> Result<Option<FolderJerseyData>> {
    let path = face_data_path(folder);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let root: Value = serde_json::from_slice(&bytes)?;
    Ok(Some(parse_face_data(folder, &root)))
}

/// Build the jersey view of a Rust-only folder from its face database. Rust's Apple Vision
/// boxes are padded (12% each side, 20% top, 10% bottom); detections without landmarks are
/// treated as Vision boxes and unpadded so torso estimates match SwiftUI's.
pub fn from_face_database(folder: &Path, db: &crate::faces::FaceDatabase) -> FolderJerseyData {
    let mut data = FolderJerseyData::empty(folder);
    data.source = FaceDataSource::RustFaceDatabase;
    data.scanned_photo_count = db.scanned_photos.len();
    let cluster_of: HashMap<crate::face_id::FaceId, crate::face_id::FaceId> = db
        .clusters
        .iter()
        .flat_map(|c| c.face_ids.iter().map(move |f| (*f, c.id)))
        .collect();
    for det in &db.detections {
        let b = det.bbox;
        let (x, y, w, h) = if det.landmarks.is_none() {
            unpad_vision_box(b.x as f64, b.y as f64, b.w as f64, b.h as f64)
        } else {
            (b.x as f64, b.y as f64, b.w as f64, b.h as f64)
        };
        data.faces.push(JerseyFace {
            id: det.id.to_string(),
            file_name: crate::swift_url::normalize(&det.photo_name, crate::swift_url::Form::Nfc),
            face_rect: VisionRect::from_top_left(x, y, w, h),
            group_id: cluster_of
                .get(&det.id)
                .copied()
                .or((!det.cluster_id.is_nil()).then_some(det.cluster_id))
                .map(|c| c.to_string()),
            jersey: FaceJersey::default(),
        });
    }
    for c in &db.clusters {
        data.groups.push(JerseyGroup {
            id: c.id.to_string(),
            name: c.name.clone(),
            face_ids: c.face_ids.iter().map(|f| f.to_string()).collect(),
            excluded_from_person_shown: c.ignored,
            ..Default::default()
        });
    }
    data
}

/// Undo Rust's Apple Vision face-box padding (`src/faces.rs`: +12% width each side, +20% of
/// the height above, +10% below), in top-left coordinates.
pub fn unpad_vision_box(x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let ow = w / 1.24;
    let oh = h / 1.30;
    (x + 0.12 * ow, y + 0.20 * oh, ow, oh)
}

// -----------------------------------------------------------------------------
// Writing (read-modify-write of the number keys only)
// -----------------------------------------------------------------------------

/// What [`save_number_data`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// The folder has no `face_data.json`; numbers stay in memory.
    NoFaceData,
}

const FACE_KEYS: [&str; 5] =
    ["jerseyNumber", "numberConfidence", "jerseyNumberBox", "jerseyColorRGB", "teamSide"];

fn set_or_remove(obj: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(v) => {
            obj.insert(key.to_string(), v);
        }
        None => {
            obj.remove(key);
        }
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

/// Apply the number keys of `data` onto a parsed `face_data.json` value.
pub fn apply_number_keys(root: &mut Value, data: &FolderJerseyData) -> Result<()> {
    let obj = root.as_object_mut().ok_or_else(|| anyhow!("face_data.json is not an object"))?;
    if !data.number_detections.is_empty() || obj.contains_key("numberDetections") {
        obj.insert("numberDetections".into(), serde_json::to_value(&data.number_detections)?);
    }
    if let Some(lens) = &data.active_lens {
        obj.insert("activeLens".into(), Value::String(lens.clone()));
    }
    let by_face: HashMap<String, &JerseyFace> =
        data.faces.iter().map(|f| (f.id.to_ascii_uppercase(), f)).collect();
    if let Some(faces) = obj.get_mut("faces").and_then(Value::as_array_mut) {
        for face in faces.iter_mut() {
            let Some(fobj) = face.as_object_mut() else { continue };
            let Some(id) = fobj.get("id").and_then(Value::as_str).map(str::to_ascii_uppercase) else {
                continue;
            };
            let Some(jf) = by_face.get(&id) else { continue };
            let j = &jf.jersey;
            set_or_remove(fobj, FACE_KEYS[0], j.jersey_number.map(Value::from));
            set_or_remove(fobj, FACE_KEYS[1], j.number_confidence.map(float_value));
            set_or_remove(fobj, FACE_KEYS[2], j.jersey_number_box.map(|b| serde_json::to_value(b)).transpose()?);
            set_or_remove(fobj, FACE_KEYS[3], j.jersey_color_rgb.map(|c| serde_json::to_value(c)).transpose()?);
            set_or_remove(fobj, FACE_KEYS[4], j.team_side.map(|s| Value::String(s.raw_value().into())));
        }
    }
    let by_group: HashMap<String, &JerseyGroup> =
        data.groups.iter().map(|g| (g.id.to_ascii_uppercase(), g)).collect();
    if let Some(groups) = obj.get_mut("groups").and_then(Value::as_array_mut) {
        for group in groups.iter_mut() {
            let Some(gobj) = group.as_object_mut() else { continue };
            let Some(id) = gobj.get("id").and_then(Value::as_str).map(str::to_ascii_uppercase) else {
                continue;
            };
            if let Some(g) = by_group.get(&id) {
                set_or_remove(gobj, "manualNumber", g.manual_number.map(Value::from));
            }
        }
    }
    Ok(())
}

/// Read-modify-write `face_data.json`: load it as a JSON value, replace only the number keys
/// (see the module docs), and write it back atomically in Foundation's format under SwiftUI's
/// folder reservation. A busy folder is retried for up to two seconds, then reported with
/// SwiftUI's message; the caller keeps the data and retries later.
pub fn save_number_data(data: &FolderJerseyData) -> Result<SaveOutcome> {
    modify_face_data(&data.folder, |root| apply_number_keys(root, data))
}

/// The read-modify-write primitive: `edit` receives the parsed file.
pub fn modify_face_data(
    folder: &Path,
    edit: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<SaveOutcome> {
    let path = face_data_path(folder);
    if !path.exists() {
        return Ok(SaveOutcome::NoFaceData);
    }
    let _reservation = crate::reservation_lock::acquire_folder_waiting(
        folder,
        std::time::Duration::from_secs(2),
    )?;
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SaveOutcome::NoFaceData),
        Err(e) => return Err(e.into()),
    };
    let mut root: Value = serde_json::from_slice(&bytes)?;
    edit(&mut root)?;
    let out = crate::swift_json::to_vec_pretty_sorted(&root);
    if out != bytes {
        crate::team_storage::atomic_write_file(&path, &out)?;
    }
    Ok(SaveOutcome::Saved)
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

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("apa_jersey_data_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join(FACE_DATA_DIR_NAME)).unwrap();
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

    #[test]
    fn parses_swift_face_data_jersey_view() {
        let root: Value = serde_json::from_str(FACE_DATA).unwrap();
        let data = parse_face_data(Path::new("/Users/x/Kristin_H\u{e5}ndball"), &root);
        assert_eq!(data.faces.len(), 2);
        assert_eq!(data.faces[0].jersey.jersey_number, Some(25));
        assert_eq!(data.faces[0].jersey.team_side, Some(TeamSide::Home));
        assert_eq!(data.faces[0].file_name, "H\u{e5}ndball-1.jpg");
        assert_eq!(data.number_detections[0].claim_state, Some(NumberClaimState::Rejected));
        assert!(data.number_detections[0].is_uncertain_reading());
        assert_eq!(data.groups[0].trimmed_name(), Some("Henny Ella Reistad"));
        assert_eq!(data.group_of_face("781b0e88-b342-4f01-952a-dd1be23825a1").unwrap().id, data.groups[0].id);
        assert!(data.has_jersey_data());
        assert_eq!(data.active_lens.as_deref(), Some("face"));
    }

    #[test]
    fn read_modify_write_round_trips_unchanged_bytes_and_touches_only_number_keys() {
        let folder = tmp("rmw");
        std::fs::write(face_data_path(&folder), FACE_DATA).unwrap();
        let mut data = load_face_data(&folder).unwrap().unwrap();
        // Unchanged data writes the identical bytes.
        assert_eq!(save_number_data(&data).unwrap(), SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(face_data_path(&folder)).unwrap(), FACE_DATA);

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
        let mut extra = NumberDetection::new(data.image_url_for("H\u{e5}ndball-1.jpg"), 4, 1.0, VisionRect::new(0.1, 0.1, 0.02, 0.03));
        extra.associated_face_id = None;
        data.number_detections.push(extra);
        save_number_data(&data).unwrap();

        let text = std::fs::read_to_string(face_data_path(&folder)).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["numberDetections"][0]["number"], 11);
        assert_eq!(v["numberDetections"][0]["numberConfidence"], 1);
        assert!(v["numberDetections"][0].get("resolvedPlayerName").is_none());
        assert_eq!(v["numberDetections"][1]["number"], 4);
        assert_eq!(v["faces"][1]["jerseyNumber"], 7);
        assert!(text.contains("\"numberConfidence\" : 0.3\n"), "Float written with Float digits");
        assert!(v["faces"][0].get("jerseyNumber").is_none());
        assert_eq!(v["faces"][0]["teamSide"], "home", "side stays when only the number is cleared");
        assert_eq!(v["faces"][0]["blurScore"], 0.6662056_f64);
        assert_eq!(v["groups"][0]["manualNumber"], 25);
        assert_eq!(v["groups"][0]["representativeFaceID"], "781B0E88-B342-4F01-952A-DD1BE23825A1");
        assert_eq!(v["activeLens"], "sports");
        assert_eq!(v["embeddingVersion"], 3);
        assert!(v["scannedFiles"].as_object().unwrap().len() == 1);
        let reloaded = load_face_data(&folder).unwrap().unwrap();
        assert_eq!(reloaded.number_detections, data.number_detections);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn missing_face_data_is_never_created() {
        let folder = tmp("missing");
        let data = FolderJerseyData::empty(&folder);
        assert_eq!(save_number_data(&data).unwrap(), SaveOutcome::NoFaceData);
        assert!(!face_data_path(&folder).exists());
        assert!(load_face_data(&folder).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&folder);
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
        let (ux, uy, uw, uh) = unpad_vision_box(0.0, 0.0, 1.24, 1.30);
        assert!((ux - 0.12).abs() < 1e-9 && (uy - 0.2).abs() < 1e-9 && (uw - 1.0).abs() < 1e-9 && (uh - 1.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod real_data_tests {
    use super::*;

    /// Validates against a COPY of a real SwiftUI `face_data.json`:
    /// `APA_SWIFT_FACE_DATA_SAMPLE=/tmp/copy/face_data.json cargo test real_swift_face_data -- --ignored`.
    #[test]
    #[ignore]
    fn real_swift_face_data_round_trips_byte_identical() {
        let Ok(sample) = std::env::var("APA_SWIFT_FACE_DATA_SAMPLE") else { return };
        let folder = std::env::temp_dir().join(format!("apa_real_face_data_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(FACE_DATA_DIR_NAME)).unwrap();
        let original = std::fs::read(&sample).unwrap();
        std::fs::write(face_data_path(&folder), &original).unwrap();
        let data = load_face_data(&folder).unwrap().unwrap();
        eprintln!(
            "faces {} (numbered {}), groups {}, detections {}",
            data.faces.len(),
            data.faces.iter().filter(|f| f.jersey.jersey_number.is_some()).count(),
            data.groups.len(),
            data.number_detections.len()
        );
        save_number_data(&data).unwrap();
        let rewritten = std::fs::read(face_data_path(&folder)).unwrap();
        if rewritten != original {
            let a = String::from_utf8_lossy(&original);
            let b = String::from_utf8_lossy(&rewritten);
            for (i, (x, y)) in a.lines().zip(b.lines()).enumerate() {
                if x != y {
                    panic!("first difference at line {}:\n  swift: {x}\n  rust:  {y}", i + 1);
                }
            }
            panic!("length differs: {} vs {}", original.len(), rewritten.len());
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
