//! Shirt numbers as hints in the face review queue (SwiftUI PR #184,
//! `FaceRecognitionViewModel.JerseyClaimIndex`, `jerseyHints(subjectFaceIDs:…)` and
//! `FaceReviewItem.JerseyHint`).
//!
//! When a jersey scan has tied numbers to players on the team sheets, each question offers
//! those players as extra answers: numbers under the face itself (for a group, under its faces,
//! most often read first) come before the look-alike runner-ups, the photo's other numbers
//! after them. A number that names the person Yes stands for is noted as agreeing instead.

use crate::face_id::FaceId;
use crate::jersey_data::{FolderJerseyData, NumberClaimState, NumberDetection, VisionRect, file_name_of_url};
use crate::known_people::normalized_name;
use crate::match_roster::TeamSide;
use std::collections::{HashMap, HashSet};

/// Where a shirt number was read, relative to the question (`JerseyHint.Source`); the order
/// is the order hints are offered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JerseyHintSource {
    /// Under the face itself (for a group, under one or more of its faces).
    Subject,
    /// Elsewhere in the photo, under no detected face (a back or a hidden face).
    Photo,
    /// Elsewhere in the photo, under another face.
    OtherFace,
}

/// A shirt number in the photo that a team sheet ties to a player, as a hint to who the face
/// or group may be (`FaceReviewItem.JerseyHint`).
#[derive(Debug, Clone, PartialEq)]
pub struct JerseyHint {
    pub number: u32,
    pub player_name: String,
    pub source: JerseyHintSource,
    /// How many of the subject's faces have the number under them (0 for the photo's other
    /// numbers).
    pub face_count: usize,
    /// The photo the number was read in (its file name): the card's photo when possible.
    pub photo: String,
    /// The number's box, Vision coordinates.
    pub number_box: VisionRect,
}

/// One number reading that names someone (`JerseyClaimIndex.Claim`).
#[derive(Debug, Clone, PartialEq)]
pub struct JerseyClaim {
    pub number: u32,
    /// Usually one player. A number both teams wear, with no side known, names both.
    pub names: Vec<String>,
    pub face_id: Option<FaceId>,
    pub photo: String,
    pub number_box: VisionRect,
}

/// The jersey numbers of a folder that a team sheet ties to a player, by the face they are
/// under and by photo (`JerseyClaimIndex`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JerseyClaimIndex {
    by_face: HashMap<FaceId, Vec<JerseyClaim>>,
    by_photo: HashMap<String, Vec<JerseyClaim>>,
}

/// The players a number stands for: `(number, side, resolved name) → names`.
pub type JerseyNames<'a> = dyn Fn(u32, Option<TeamSide>, Option<&str>) -> Vec<String> + 'a;

impl JerseyClaimIndex {
    pub fn is_empty(&self) -> bool {
        self.by_photo.is_empty()
    }

    /// `names` gives the players a number stands for, from its side and the name it was
    /// resolved to, if any. Numbers the photographer rejected are left out; numbers read under
    /// a face that sports resolution hasn't turned into claims yet count too.
    pub fn new(data: &FolderJerseyData, names: &JerseyNames) -> Self {
        let mut index = Self::default();
        let mut faces_with_claims: HashSet<FaceId> = HashSet::new();
        for detection in &data.number_detections {
            let face_id = detection.associated_face_id.as_deref().and_then(FaceId::parse);
            if let Some(face) = face_id {
                faces_with_claims.insert(face);
            }
            if detection.effective_claim_state() == NumberClaimState::Rejected {
                continue;
            }
            index.add(JerseyClaim {
                number: detection.number,
                names: names(detection.number, detection.team_side, detection.resolved_player_name.as_deref()),
                face_id,
                photo: photo_key_of(detection),
                number_box: detection.bounding_box,
            });
        }
        for face in &data.faces {
            let Some(number) = face.jersey.jersey_number else { continue };
            let Some(id) = FaceId::parse(&face.id) else { continue };
            if faces_with_claims.contains(&id) {
                continue;
            }
            index.add(JerseyClaim {
                number,
                names: names(number, face.jersey.team_side, None),
                face_id: Some(id),
                photo: face.file_name.clone(),
                number_box: face.jersey.jersey_number_box.unwrap_or(face.face_rect),
            });
        }
        index
    }

    fn add(&mut self, claim: JerseyClaim) {
        if claim.names.is_empty() {
            return;
        }
        if let Some(face) = claim.face_id {
            self.by_face.entry(face).or_default().push(claim.clone());
        }
        self.by_photo.entry(claim.photo.clone()).or_default().push(claim);
    }
}

/// The photo key of a detection: its file name (NFC), like the face database's `photo_name`.
fn photo_key_of(detection: &NumberDetection) -> String {
    file_name_of_url(&detection.image_url)
}

/// The players the shirt numbers point to for a face or a group, best first, each once
/// (`jerseyHints(subjectFaceIDs:focusPhotoKey:index:excludingPhotoNames:limit:)`). Numbers
/// under the subject's own faces come first, the most often read first. Then the other numbers
/// in the photo the card shows, left to right: those under no face before those under another
/// face. `excluded` (normalised names) are people already on another face in that photo, so the
/// photo's numbers don't offer them.
pub fn jersey_hints(
    subject_face_ids: &[FaceId],
    focus_photo: Option<&str>,
    index: &JerseyClaimIndex,
    excluded: &HashSet<String>,
    limit: usize,
) -> Vec<JerseyHint> {
    let in_focus = |photo: &str| Some(photo) == focus_photo;
    let mut subject_hints: Vec<JerseyHint> = Vec::new();
    let mut subject_index_by_name: HashMap<String, usize> = HashMap::new();
    for face in subject_face_ids {
        let mut counted_for_face: HashSet<String> = HashSet::new();
        for claim in index.by_face.get(face).into_iter().flatten() {
            for name in &claim.names {
                let name = name.trim();
                let key = normalized_name(name);
                if name.is_empty() || !counted_for_face.insert(key.clone()) {
                    continue;
                }
                if let Some(&i) = subject_index_by_name.get(&key) {
                    let hint = &mut subject_hints[i];
                    hint.face_count += 1;
                    if !in_focus(&hint.photo) && in_focus(&claim.photo) {
                        hint.photo = claim.photo.clone();
                        hint.number_box = claim.number_box;
                    }
                } else {
                    subject_index_by_name.insert(key, subject_hints.len());
                    subject_hints.push(JerseyHint {
                        number: claim.number,
                        player_name: name.to_string(),
                        source: JerseyHintSource::Subject,
                        face_count: 1,
                        photo: claim.photo.clone(),
                        number_box: claim.number_box,
                    });
                }
            }
        }
    }
    // Most faces first; the stable sort keeps the subject's own order (focus face first).
    subject_hints.sort_by(|a, b| b.face_count.cmp(&a.face_count));

    let mut photo_hints: Vec<JerseyHint> = Vec::new();
    if let Some(focus) = focus_photo {
        let subject: HashSet<FaceId> = subject_face_ids.iter().copied().collect();
        let mut offered: HashSet<String> = subject_index_by_name.keys().cloned().collect();
        let mut claims: Vec<&JerseyClaim> = index
            .by_photo
            .get(focus)
            .into_iter()
            .flatten()
            .filter(|c| c.face_id.is_none_or(|f| !subject.contains(&f)))
            .collect();
        claims.sort_by(|a, b| {
            (a.face_id.is_some(), a.number_box.min_x())
                .partial_cmp(&(b.face_id.is_some(), b.number_box.min_x()))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for claim in claims {
            for name in &claim.names {
                let name = name.trim();
                let key = normalized_name(name);
                if name.is_empty() || excluded.contains(&key) || !offered.insert(key) {
                    continue;
                }
                photo_hints.push(JerseyHint {
                    number: claim.number,
                    player_name: name.to_string(),
                    source: if claim.face_id.is_none() { JerseyHintSource::Photo } else { JerseyHintSource::OtherFace },
                    face_count: 0,
                    photo: claim.photo.clone(),
                    number_box: claim.number_box,
                });
            }
        }
    }
    subject_hints.into_iter().chain(photo_hints).take(limit).collect()
}

/// Most hints a question offers.
pub const HINT_LIMIT: usize = 4;

/// The players a shirt number stands for (`jerseyPlayerNames`): the name it was resolved to, or
/// else whoever wears it on the team sheets (on its side, when the side is known). A number both
/// teams wear names both players.
pub fn jersey_player_names(
    number: u32,
    side: Option<TeamSide>,
    resolved_name: Option<&str>,
    roster: Option<&crate::match_roster::MatchRoster>,
    display_name: &dyn Fn(&crate::teams::TeamMember) -> String,
) -> Vec<String> {
    if let Some(name) = resolved_name.map(str::trim).filter(|n| !n.is_empty()) {
        return vec![name.to_string()];
    }
    let Some(roster) = roster else { return Vec::new() };
    crate::jersey_resolve::roster_matches(roster, number, display_name)
        .into_iter()
        .filter(|m| side.is_none() || m.side.is_none() || m.side == side)
        .map(|m| m.player_name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jersey_data::{FaceJersey, JerseyFace};
    use std::path::Path;

    fn face(file: &str) -> JerseyFace {
        JerseyFace {
            id: FaceId::new().to_string(),
            file_name: file.into(),
            face_rect: VisionRect::new(0.4, 0.5, 0.1, 0.1),
            group_id: None,
            jersey: FaceJersey::default(),
            decisions: Default::default(),
        }
    }

    fn number(value: u32, face: &JerseyFace, name: &str) -> NumberDetection {
        let mut d = NumberDetection::new(
            crate::swift_url::file_url_string(&Path::new("/tmp/match").join(&face.file_name), false),
            value,
            1.0,
            VisionRect::new(0.5, 0.2, 0.05, 0.05),
        );
        d.associated_face_id = Some(face.id.clone());
        d.resolved_player_name = Some(name.into());
        d
    }

    // FaceMatchDoubtTests.aGroupRanksPlayersByHowManyOfItsFacesShowTheNumber
    #[test]
    fn a_group_ranks_players_by_how_many_of_its_faces_show_the_number() {
        let faces: Vec<JerseyFace> = (0..3).map(|i| face(&format!("p{i}.jpg"))).collect();
        let mut data = FolderJerseyData::empty(Path::new("/tmp/match"));
        data.number_detections =
            vec![number(9, &faces[0], "Per"), number(7, &faces[1], "Kari"), number(7, &faces[2], "Kari")];
        data.faces = faces.clone();
        let index = JerseyClaimIndex::new(&data, &|_, _, name| name.map(|n| vec![n.to_string()]).unwrap_or_default());
        let ids: Vec<FaceId> = faces.iter().map(|f| FaceId::parse(&f.id).unwrap()).collect();
        let hints = jersey_hints(&ids, Some("p0.jpg"), &index, &HashSet::new(), HINT_LIMIT);
        assert_eq!(hints.iter().map(|h| h.player_name.as_str()).collect::<Vec<_>>(), ["Kari", "Per"]);
        assert_eq!(hints.iter().map(|h| h.face_count).collect::<Vec<_>>(), [2, 1]);
        // Each hint shows the number where it was read, in the card's photo when it can.
        assert_eq!(hints.last().unwrap().photo, "p0.jpg");
    }
}
