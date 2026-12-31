//! Confirmed people in one photo, left to right (SwiftUI `CaptionConfirmedPersonOrdering`,
//! `Models/CaptionWorkspaceSpeedTools.swift`, and `FaceDisplayOrientation.displayRect`).
//!
//! A person is confirmed when a face belongs to a named group, or a jersey number was
//! confirmed for a roster player. Unnamed groups, unconfirmed numbers and malformed boxes are
//! left out so the caption tools never imply certainty that was not saved. A number placed by
//! a face uses the face's box; a number with no usable face (a player seen from behind) uses
//! its own box. A name already placed by a named face is not added again.
//!
//! Boxes are Vision-normalized (bottom-left origin) in the frame face detection used. The
//! display rotation is applied before ordering, so "left to right" is as the user sees it.
//! These are the people behind `@f1…`, `@lr`, the caption face chips and ⌃⌥1–9.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::jersey_data::{FolderJerseyData, NumberClaimState, VisionRect, file_name_of_url};
use crate::structured_import::canonical_keyword_key;

/// SwiftUI `CaptionConfirmedPerson`.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionConfirmedPerson {
    /// Face id, or the number detection's id when placed by a number.
    pub id: String,
    pub name: String,
    /// Vision-normalized, in the displayed frame of the full photo.
    pub rect: VisionRect,
    /// Placed by a jersey number with no usable face attached.
    pub located_by_number: bool,
}

/// The rotation from the detection frame to the displayed frame (SwiftUI
/// `FaceDisplayOrientation.correction`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DisplayCorrection {
    #[default]
    Up,
    /// 90° clockwise.
    Right,
    Down,
    /// 270° clockwise.
    Left,
}

impl DisplayCorrection {
    /// From clockwise quarter turns (`DevelopEdits::rotation_quarter_turns`).
    #[allow(dead_code)] // For the caption preview once face overlays follow sidecar rotation.
    pub fn from_quarter_turns_cw(turns: u8) -> Self {
        match turns % 4 {
            1 => Self::Right,
            2 => Self::Down,
            3 => Self::Left,
            _ => Self::Up,
        }
    }

    /// SwiftUI `FaceDisplayOrientation.displayRect(forFileRect:)`.
    pub fn display_rect(self, r: VisionRect) -> VisionRect {
        match self {
            Self::Up => r,
            Self::Right => VisionRect { x: r.min_y(), y: 1.0 - r.max_x(), w: r.h, h: r.w },
            Self::Down => VisionRect { x: 1.0 - r.max_x(), y: 1.0 - r.max_y(), w: r.w, h: r.h },
            Self::Left => VisionRect { x: 1.0 - r.max_y(), y: r.min_x(), w: r.h, h: r.w },
        }
    }
}

/// SwiftUI `isUsableNormalizedGeometry`.
fn is_usable(r: &VisionRect) -> bool {
    [r.min_x(), r.min_y(), r.w, r.h, r.max_x(), r.max_y()].iter().all(|v| v.is_finite())
        && r.w > 0.0
        && r.h > 0.0
        && r.min_x() >= 0.0
        && r.min_y() >= 0.0
        && r.max_x() <= 1.0
        && r.max_y() <= 1.0
}

fn same_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// SwiftUI `CaptionConfirmedPersonOrdering.people(for:in:orientation:)`. `file_name` is the
/// photo's NFC file name (see [`crate::jersey_data::file_name_key`]).
pub fn confirmed_people(
    data: &FolderJerseyData,
    file_name: &str,
    correction: DisplayCorrection,
) -> Vec<CaptionConfirmedPerson> {
    let names_by_group: HashMap<String, String> = data
        .groups
        .iter()
        .filter_map(|g| g.trimmed_name().map(|n| (g.id.to_ascii_uppercase(), n.to_string())))
        .collect();
    let faces: Vec<_> = data.faces.iter().filter(|f| f.file_name == file_name).collect();

    let named: Vec<CaptionConfirmedPerson> = faces
        .iter()
        .filter_map(|face| {
            let name = names_by_group.get(&face.group_id.as_deref()?.to_ascii_uppercase())?;
            is_usable(&face.face_rect).then(|| CaptionConfirmedPerson {
                id: face.id.clone(),
                name: name.clone(),
                rect: correction.display_rect(face.face_rect),
                located_by_number: false,
            })
        })
        .collect();

    // Numbered people.
    let excluded_groups: HashSet<String> = data
        .groups
        .iter()
        .filter(|g| g.excluded_from_person_shown)
        .map(|g| g.id.to_ascii_uppercase())
        .collect();
    let mut confirmed: Vec<_> = data
        .number_detections
        .iter()
        .filter(|d| {
            d.effective_claim_state() == NumberClaimState::Confirmed
                && file_name_of_url(&d.image_url) == file_name
        })
        .collect();
    // The clearest reading places a player whose number was found twice (front and shorts).
    confirmed.sort_by(|a, b| b.number_confidence.partial_cmp(&a.number_confidence).unwrap_or(Ordering::Equal));
    let mut seen: HashSet<String> = named.iter().map(|p| canonical_keyword_key(&p.name)).collect();
    let unit = VisionRect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
    let mut numbered = Vec::new();
    for detection in confirmed {
        let name = detection.resolved_player_name.as_deref().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let face = detection
            .associated_face_id
            .as_deref()
            .and_then(|id| faces.iter().find(|f| same_id(&f.id, id)));
        if face
            .and_then(|f| f.group_id.as_deref())
            .is_some_and(|g| excluded_groups.contains(&g.to_ascii_uppercase()))
        {
            continue;
        }
        let face_rect = face.map(|f| f.face_rect).filter(is_usable);
        // A number box may be padded slightly past the photo's edge.
        let Some(rect) = face_rect.or_else(|| detection.bounding_box.intersection(&unit)) else {
            continue;
        };
        if !is_usable(&rect) || !seen.insert(canonical_keyword_key(name)) {
            continue;
        }
        numbered.push(CaptionConfirmedPerson {
            id: detection.id.clone(),
            name: name.to_string(),
            rect: correction.display_rect(rect),
            located_by_number: face_rect.is_none(),
        });
    }

    let mut people: Vec<CaptionConfirmedPerson> = named.into_iter().chain(numbered).collect();
    people.sort_by(|a, b| {
        a.rect
            .mid_x()
            .partial_cmp(&b.rect.mid_x())
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.rect.mid_y().partial_cmp(&a.rect.mid_y()).unwrap_or(Ordering::Equal))
            .then_with(|| crate::jersey_review::finder_compare(&a.name, &b.name))
    });
    people
}

/// Unique names in left-to-right order (SwiftUI `CaptionConfirmedPersonFormatter.uniqueNames`).
pub fn unique_names(people: &[CaptionConfirmedPerson]) -> Vec<String> {
    let names: Vec<&str> = people.iter().map(|p| p.name.as_str()).collect();
    crate::caption_names::unique_left_to_right_names(&names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jersey_data::{JerseyFace, JerseyGroup, NumberDetection};

    fn face(id: &str, file: &str, group: Option<&str>, x: f64, y: f64) -> JerseyFace {
        JerseyFace {
            id: id.into(),
            file_name: file.into(),
            face_rect: VisionRect { x, y, w: 0.1, h: 0.1 },
            group_id: group.map(str::to_string),
            jersey: Default::default(),
            decisions: Default::default(),
        }
    }

    fn group(id: &str, name: Option<&str>, excluded: bool) -> JerseyGroup {
        JerseyGroup {
            id: id.into(),
            name: name.map(str::to_string),
            excluded_from_person_shown: excluded,
            ..Default::default()
        }
    }

    fn number(id: &str, file: &str, name: &str, face: Option<&str>, conf: f32, rect: VisionRect) -> NumberDetection {
        let mut d = NumberDetection::new(format!("file:///shoot/{file}"), 7, conf, rect);
        d.id = id.into();
        d.resolved_player_name = Some(name.into());
        d.associated_face_id = face.map(str::to_string);
        d.claim_state = Some(NumberClaimState::Confirmed);
        d
    }

    fn names(people: &[CaptionConfirmedPerson]) -> Vec<&str> {
        people.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn named_faces_order_left_to_right_then_top_first() {
        let mut data = FolderJerseyData::empty(std::path::Path::new("/shoot"));
        data.groups = vec![group("G1", Some(" Kari "), false), group("G2", Some("Per"), false), group("G3", None, false), group("G4", Some("Ola"), true)];
        data.faces = vec![
            face("F1", "a.jpg", Some("G2"), 0.6, 0.5),
            face("F2", "a.jpg", Some("G1"), 0.2, 0.2),
            face("F3", "a.jpg", Some("G3"), 0.1, 0.5),
            face("F4", "b.jpg", Some("G1"), 0.0, 0.5),
            // Same column, higher up (larger Vision y) comes first; excluded groups still name faces.
            face("F5", "a.jpg", Some("G4"), 0.2, 0.7),
            face("F6", "a.jpg", Some("G1"), 0.95, 0.5), // runs past the right edge
        ];
        let people = confirmed_people(&data, "a.jpg", DisplayCorrection::Up);
        assert_eq!(names(&people), ["Ola", "Kari", "Per"]);
        assert!(people.iter().all(|p| !p.located_by_number));
    }

    #[test]
    fn confirmed_numbers_place_players_without_named_faces() {
        let mut data = FolderJerseyData::empty(std::path::Path::new("/shoot"));
        data.groups = vec![group("G1", Some("Kari"), false), group("GX", None, true)];
        data.faces = vec![
            face("F1", "a.jpg", Some("G1"), 0.5, 0.5),
            face("F2", "a.jpg", None, 0.1, 0.5),
            face("F3", "a.jpg", Some("GX"), 0.3, 0.5),
        ];
        let back = VisionRect { x: 0.8, y: -0.05, w: 0.15, h: 0.2 };
        let mut unconfirmed = number("N9", "a.jpg", "Ignored", None, 0.99, back);
        unconfirmed.claim_state = Some(NumberClaimState::Suggested);
        data.number_detections = vec![
            number("N1", "a.jpg", "Per", Some("f2"), 0.8, back),
            number("N2", "a.jpg", "Ola", None, 0.9, back),
            number("N3", "a.jpg", "Ola", None, 0.5, VisionRect { x: 0.0, y: 0.0, w: 0.1, h: 0.1 }),
            number("N4", "a.jpg", "Kari", None, 0.9, back),
            number("N5", "a.jpg", "Excluded", Some("F3"), 0.9, back),
            number("N6", "b.jpg", "Other", None, 0.9, back),
            unconfirmed,
        ];
        let people = confirmed_people(&data, "a.jpg", DisplayCorrection::Up);
        assert_eq!(names(&people), ["Per", "Kari", "Ola"]);
        assert!(!people[0].located_by_number, "placed by its face");
        assert!(people[2].located_by_number, "placed by the clipped number box");
        assert_eq!(people[2].id, "N2", "the clearest reading wins");
        assert!((people[2].rect.y - 0.0).abs() < 1e-9 && (people[2].rect.h - 0.15).abs() < 1e-9);
    }

    #[test]
    fn display_rotation_applies_before_ordering() {
        let r = VisionRect { x: 0.1, y: 0.2, w: 0.3, h: 0.4 };
        let rt = DisplayCorrection::Right.display_rect(r);
        assert!((rt.x - 0.2).abs() < 1e-9 && (rt.y - 0.6).abs() < 1e-9 && rt.w == 0.4 && rt.h == 0.3);
        let d = DisplayCorrection::Down.display_rect(r);
        assert!((d.x - 0.6).abs() < 1e-9 && (d.y - 0.4).abs() < 1e-9);
        let l = DisplayCorrection::Left.display_rect(r);
        assert!((l.x - 0.4).abs() < 1e-9 && (l.y - 0.1).abs() < 1e-9 && l.w == 0.4 && l.h == 0.3);
        assert_eq!(DisplayCorrection::from_quarter_turns_cw(5), DisplayCorrection::Right);

        // Left of the file frame becomes the top after a clockwise turn, ordered by height.
        let mut data = FolderJerseyData::empty(std::path::Path::new("/shoot"));
        data.groups = vec![group("A", Some("Low"), false), group("B", Some("High"), false)];
        data.faces = vec![face("1", "a.jpg", Some("A"), 0.1, 0.2), face("2", "a.jpg", Some("B"), 0.1, 0.7)];
        assert_eq!(names(&confirmed_people(&data, "a.jpg", DisplayCorrection::Up)), ["High", "Low"]);
        assert_eq!(names(&confirmed_people(&data, "a.jpg", DisplayCorrection::Right)), ["Low", "High"]);
    }

    #[test]
    fn unique_names_keep_first_position() {
        let mut data = FolderJerseyData::empty(std::path::Path::new("/shoot"));
        data.groups = vec![group("A", Some("Kari"), false), group("B", Some("Per"), false)];
        data.faces = vec![
            face("1", "a.jpg", Some("A"), 0.1, 0.5),
            face("2", "a.jpg", Some("B"), 0.4, 0.5),
            face("3", "a.jpg", Some("A"), 0.7, 0.5),
        ];
        let people = confirmed_people(&data, "a.jpg", DisplayCorrection::Up);
        assert_eq!(people.len(), 3);
        assert_eq!(unique_names(&people), ["Kari", "Per"]);
    }

    // M4: the confirmed order drives @f1…, @lr and the face rows ahead of every other source.
    #[test]
    fn confirmed_order_feeds_face_mentions_first() {
        use crate::caption_names::{CaptionLanguage, CaptionNameListStyle};
        use crate::inline_mentions::{ConfirmedMentionPerson, face_mention_candidates};
        let mut data = FolderJerseyData::empty(std::path::Path::new("/shoot"));
        data.groups = vec![group("A", Some("Kari Hansen"), false)];
        data.faces = vec![face("1", "a.jpg", Some("A"), 0.6, 0.5)];
        data.number_detections =
            vec![number("N1", "a.jpg", "Per Olsen", None, 0.9, VisionRect { x: 0.1, y: 0.2, w: 0.1, h: 0.1 })];
        let people: Vec<ConfirmedMentionPerson> = confirmed_people(&data, "a.jpg", DisplayCorrection::Up)
            .into_iter()
            .map(|p| ConfirmedMentionPerson { name: p.name, located_by_number: p.located_by_number })
            .collect();
        let style = CaptionNameListStyle::for_language(CaptionLanguage::English);
        let mut order = 0;
        let rows = face_mention_candidates(&people, &style, &mut order);
        assert_eq!(rows[0].canonical_value, "Per Olsen");
        assert!(rows[0].shortcut_codes.iter().any(|c| c == "f1"));
        assert_eq!(rows[1].canonical_value, "Kari Hansen");
        let lr = rows.iter().find(|r| r.shortcut_codes.iter().any(|c| c == "lr")).expect("@lr row");
        assert_eq!(lr.canonical_value, "From left: Per Olsen and Kari Hansen");
        assert!(rows.iter().all(|r| r.source_priority == 0));
    }
}
