//! Sports-lens views over a folder's jersey data, ported from SwiftUI
//! `FaceRecognitionViewModel`: the confirmed numbers a face group shows after its faces
//! (`confirmedNumbersByGroup`), a group's number badge (`groupNumber`), merging groups that
//! wear the same number (`jerseyMergePlan`), the names Apply writes from confirmed claims, and
//! the `{number}` caption value (`SportsCaptionNumberResolver`). Pure functions over
//! [`FolderJerseyData`]; the app decides when the Sports lens is active.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::jersey_data::{ColorRgb, FolderJerseyData, JerseyFace, NumberClaimState, NumberDetection, file_name_of_url};
use crate::jersey_review::finder_compare;
use crate::match_roster::MatchRoster;
use crate::teams::TeamMember;

/// Trimmed, lower-cased name used to compare people (SwiftUI `key(_:)`).
pub fn name_key(name: Option<&str>) -> String {
    name.unwrap_or_default().trim().to_lowercase()
}

/// SwiftUI `namesMatch`: trimmed, case-insensitive.
pub fn names_match(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && name_key(Some(a)) == name_key(Some(b))
}

fn upper(id: &str) -> String {
    id.to_ascii_uppercase()
}

fn faces_by_id(data: &FolderJerseyData) -> HashMap<String, &JerseyFace> {
    data.faces.iter().map(|f| (upper(&f.id), f)).collect()
}

/// Confirmed jersey numbers placed with the face group of the same player, for photos where
/// that player has no visible face — so a group shows every photo the person is tagged in,
/// once. Display only: numbers never become group members.
///
/// A player split over several groups gets the numbers on the largest one; each photo once,
/// the most confident claim winning; each group's list in Finder file-name order.
pub fn confirmed_numbers_by_group(
    data: &FolderJerseyData,
    is_visible_face: &dyn Fn(&JerseyFace) -> bool,
) -> HashMap<String, Vec<NumberDetection>> {
    let confirmed: Vec<&NumberDetection> = data
        .number_detections
        .iter()
        .filter(|d| {
            d.effective_claim_state() == NumberClaimState::Confirmed
                && !name_key(d.resolved_player_name.as_deref()).is_empty()
        })
        .collect();
    if confirmed.is_empty() {
        return HashMap::new();
    }

    let mut target_by_name: HashMap<String, (&str, usize)> = HashMap::new();
    let mut name_by_group: HashMap<String, String> = HashMap::new();
    for group in data.groups.iter().filter(|g| !g.excluded_from_person_shown) {
        let name = name_key(group.name.as_deref());
        if name.is_empty() {
            continue;
        }
        name_by_group.insert(upper(&group.id), name.clone());
        match target_by_name.get(&name) {
            Some((_, size)) if *size >= group.face_ids.len() => {}
            _ => {
                target_by_name.insert(name, (group.id.as_str(), group.face_ids.len()));
            }
        }
    }

    let mut covered: HashMap<String, HashSet<String>> = HashMap::new();
    for face in data.faces.iter().filter(|f| is_visible_face(f)) {
        let Some(name) = face.group_id.as_deref().and_then(|g| name_by_group.get(&upper(g))) else { continue };
        covered.entry(name.clone()).or_default().insert(face.file_name.clone());
    }

    let mut sorted = confirmed;
    sorted.sort_by(|a, b| b.number_confidence.total_cmp(&a.number_confidence));
    let mut result: HashMap<String, Vec<NumberDetection>> = HashMap::new();
    for d in sorted {
        let name = name_key(d.resolved_player_name.as_deref());
        let Some((group_id, _)) = target_by_name.get(&name) else { continue };
        if !covered.entry(name).or_default().insert(file_name_of_url(&d.image_url)) {
            continue;
        }
        result.entry(group_id.to_string()).or_default().push(d.clone());
    }
    for numbers in result.values_mut() {
        numbers.sort_by(|a, b| finder_compare(&file_name_of_url(&a.image_url), &file_name_of_url(&b.image_url)));
    }
    result
}

/// The jersey number of every group that has one (SwiftUI `groupNumber`, Sports lens): a
/// hand-assigned number; else the majority of the numbers read off its faces (ties → the
/// smaller number); else the roster number of its linked Known Person; else of a roster player
/// whose name (or tagging name) matches the group name.
pub fn group_numbers(
    data: &FolderJerseyData,
    roster: Option<&MatchRoster>,
    display_name: &dyn Fn(&TeamMember) -> String,
) -> HashMap<String, u32> {
    let faces = faces_by_id(data);
    let teams: Vec<&crate::teams::Team> = roster
        .map(|r| [r.home_team_snapshot.as_ref(), r.away_team_snapshot.as_ref()].into_iter().flatten().collect())
        .unwrap_or_default();
    let mut out = HashMap::new();
    for group in &data.groups {
        if let Some(manual) = group.manual_number {
            out.insert(group.id.clone(), manual);
            continue;
        }
        let mut votes: BTreeMap<u32, usize> = BTreeMap::new();
        for fid in &group.face_ids {
            if let Some(n) = faces.get(&upper(fid)).and_then(|f| f.jersey.jersey_number) {
                *votes.entry(n).or_default() += 1;
            }
        }
        // BTreeMap iterates ascending, and `max_by_key` keeps the last maximum: reverse so
        // the smallest number wins a tie.
        if let Some((&n, _)) = votes.iter().rev().max_by_key(|(_, c)| **c) {
            out.insert(group.id.clone(), n);
            continue;
        }
        if teams.is_empty() {
            continue;
        }
        let by_person = group.known_person_id.as_deref().and_then(|pid| {
            teams.iter().find_map(|t| {
                t.members.iter().find(|m| m.known_person_id.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(pid)))
            })
        });
        let player = by_person.or_else(|| {
            let name = group.trimmed_name()?;
            teams.iter().find_map(|t| {
                t.members.iter().find(|m| names_match(&m.name, name) || names_match(&display_name(m), name))
            })
        });
        if let Some(n) = player.and_then(TeamMember::number_value) {
            out.insert(group.id.clone(), n);
        }
    }
    out
}

/// One merge from [`jersey_merge_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberMerge {
    pub source: String,
    pub target: String,
}

/// Which groups to merge by jersey number (SwiftUI `jerseyMergePlan`). A group takes part when
/// its numbered faces agree on exactly one number; two groups merge when they share it, are not
/// named as different people, and their average kit colours are close (a missing colour never
/// merges: the same number on the other team must not collapse two players). The target is
/// the named group, else the largest.
pub fn jersey_merge_plan(data: &FolderJerseyData) -> Vec<NumberMerge> {
    struct Entry<'a> {
        group_id: &'a str,
        name: Option<&'a str>,
        size: usize,
        color: Option<ColorRgb>,
    }
    let faces = faces_by_id(data);
    let mut by_number: BTreeMap<u32, Vec<Entry>> = BTreeMap::new();
    for group in &data.groups {
        let members: Vec<&JerseyFace> = group.face_ids.iter().filter_map(|f| faces.get(&upper(f)).copied()).collect();
        let numbers: HashSet<u32> = members.iter().filter_map(|f| f.jersey.jersey_number).collect();
        if numbers.len() != 1 {
            continue;
        }
        let number = *numbers.iter().next().unwrap_or(&0);
        let colors: Vec<ColorRgb> = members.iter().filter_map(|f| f.jersey.jersey_color_rgb).collect();
        let color = (!colors.is_empty()).then(|| {
            let n = colors.len() as f64;
            ColorRgb::new(
                colors.iter().map(|c| c.r).sum::<f64>() / n,
                colors.iter().map(|c| c.g).sum::<f64>() / n,
                colors.iter().map(|c| c.b).sum::<f64>() / n,
            )
        });
        by_number.entry(number).or_default().push(Entry {
            group_id: &group.id,
            name: group.trimmed_name(),
            size: group.face_ids.len(),
            color,
        });
    }
    let agree = |a: Option<ColorRgb>, b: Option<ColorRgb>| match (a, b) {
        (Some(a), Some(b)) => {
            ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt() < 0.25
        }
        _ => false,
    };
    let mut merges = Vec::new();
    for (_, mut candidates) in by_number {
        if candidates.len() < 2 {
            continue;
        }
        candidates.sort_by(|a, b| b.name.is_some().cmp(&a.name.is_some()).then(b.size.cmp(&a.size)));
        let target = &candidates[0];
        for other in &candidates[1..] {
            if let (Some(n1), Some(n2)) = (target.name, other.name)
                && n1 != n2
            {
                continue;
            }
            if !agree(target.color, other.color) {
                continue;
            }
            merges.push(NumberMerge { source: other.group_id.to_string(), target: target.group_id.to_string() });
        }
    }
    merges
}

/// Names Apply writes from confirmed jersey claims, per photo file name (Sports lens only; the
/// caller adds them after the face names, deduplicating case-insensitively). Claims on a face
/// of a group excluded from Person Shown never write.
pub fn confirmed_claim_names_by_photo(data: &FolderJerseyData) -> BTreeMap<String, Vec<String>> {
    let excluded: HashSet<String> = data
        .groups
        .iter()
        .filter(|g| g.excluded_from_person_shown)
        .flat_map(|g| g.face_ids.iter().map(|f| upper(f)))
        .collect();
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in &data.number_detections {
        if d.effective_claim_state() != NumberClaimState::Confirmed {
            continue;
        }
        if d.associated_face_id.as_deref().is_some_and(|f| excluded.contains(&upper(f))) {
            continue;
        }
        let Some(name) = d.resolved_player_name.as_deref().map(str::trim).filter(|n| !n.is_empty()) else {
            continue;
        };
        let names = out.entry(file_name_of_url(&d.image_url)).or_default();
        merge_names(names, [name]);
    }
    out
}

/// Append `extra` names not already in `names` (case-insensitive), keeping order.
pub fn merge_names<'a>(names: &mut Vec<String>, extra: impl IntoIterator<Item = &'a str>) {
    for name in extra {
        if !names.iter().any(|n| n.to_lowercase() == name.to_lowercase()) {
            names.push(name.to_string());
        }
    }
}

/// The trusted value of the Sports `{number}` caption token for one photo (SwiftUI
/// `SportsCaptionNumberResolver`): confirmed claims in the photo, plus for every non-excluded
/// group with a face in it its hand-assigned number, else the roster number of its linked
/// person, else of the one roster player with its name. Raw OCR never counts. Sorted, joined
/// with ", "; empty when nothing qualifies.
pub fn caption_number_value(data: &FolderJerseyData, file_name: &str, roster: Option<&MatchRoster>) -> String {
    let target = crate::swift_url::normalize(file_name, crate::swift_url::Form::Nfc);
    let mut numbers: std::collections::BTreeSet<u32> = data
        .number_detections
        .iter()
        .filter(|d| d.effective_claim_state() == NumberClaimState::Confirmed && file_name_of_url(&d.image_url) == target)
        .map(|d| d.number)
        .collect();
    let groups: HashMap<String, &crate::jersey_data::JerseyGroup> =
        data.groups.iter().map(|g| (upper(&g.id), g)).collect();
    let in_image: HashSet<String> = data
        .faces
        .iter()
        .filter(|f| f.file_name == target)
        .filter_map(|f| f.group_id.as_deref().map(upper))
        .collect();
    let players: Vec<&TeamMember> = roster
        .map(|r| {
            [r.home_team_snapshot.as_ref(), r.away_team_snapshot.as_ref()]
                .into_iter()
                .flatten()
                .flat_map(|t| t.members.iter())
                .collect()
        })
        .unwrap_or_default();
    for gid in in_image {
        let Some(group) = groups.get(&gid).filter(|g| !g.excluded_from_person_shown) else { continue };
        if let Some(manual) = group.manual_number {
            numbers.insert(manual);
            continue;
        }
        if let Some(pid) = group.known_person_id.as_deref()
            && let Some(p) = players
                .iter()
                .find(|m| m.known_person_id.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(pid)))
        {
            if let Some(n) = p.number_value() {
                numbers.insert(n);
            }
            continue;
        }
        let Some(name) = group.trimmed_name() else { continue };
        let matching: Vec<&&TeamMember> = players.iter().filter(|m| names_match(&m.name, name)).collect();
        if let [only] = matching.as_slice()
            && let Some(n) = only.number_value()
        {
            numbers.insert(n);
        }
    }
    numbers.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jersey_data::{FaceJersey, JerseyGroup, VisionRect};
    use std::path::Path;

    const FOLDER: &str = "/synthetic-jersey-faces";

    fn face(id: &str, file: &str, group: &str, number: Option<u32>, color: Option<ColorRgb>) -> JerseyFace {
        JerseyFace {
            id: id.into(),
            file_name: file.into(),
            face_rect: VisionRect::new(0.1, 0.5, 0.2, 0.2),
            group_id: Some(group.into()),
            jersey: FaceJersey { jersey_number: number, jersey_color_rgb: color, ..Default::default() },
            decisions: Default::default(),
        }
    }

    fn group(id: &str, name: Option<&str>, faces: &[&str]) -> JerseyGroup {
        JerseyGroup {
            id: id.into(),
            name: name.map(str::to_string),
            face_ids: faces.iter().map(|f| f.to_string()).collect(),
            ..Default::default()
        }
    }

    fn claim(file: &str, number: u32, confidence: f32, name: Option<&str>, state: NumberClaimState) -> NumberDetection {
        let mut d = NumberDetection::new(
            crate::swift_url::file_url_string(&Path::new(FOLDER).join(file), false),
            number,
            confidence,
            VisionRect::new(0.5, 0.2, 0.1, 0.1),
        );
        d.resolved_player_name = name.map(str::to_string);
        d.claim_state = Some(state);
        d
    }

    fn data(faces: Vec<JerseyFace>, groups: Vec<JerseyGroup>, numbers: Vec<NumberDetection>) -> FolderJerseyData {
        let mut d = FolderJerseyData::empty(Path::new(FOLDER));
        d.faces = faces;
        d.groups = groups;
        d.number_detections = numbers;
        d
    }

    const RED: Option<ColorRgb> = Some(ColorRgb::new(0.9, 0.1, 0.1));
    const BLUE: Option<ColorRgb> = Some(ColorRgb::new(0.1, 0.1, 0.9));

    #[test]
    fn confirmed_numbers_join_the_largest_group_once_per_uncovered_photo() {
        let d = data(
            vec![
                face("A1", "a.jpg", "BIG", None, None),
                face("A2", "b.jpg", "BIG", None, None),
                face("S1", "c.jpg", "SMALL", None, None),
            ],
            vec![group("BIG", Some("Ada Hegerberg"), &["A1", "A2"]), group("SMALL", Some(" ada hegerberg "), &["S1"])],
            vec![
                claim("a.jpg", 14, 0.9, Some("Ada Hegerberg"), NumberClaimState::Confirmed),
                claim("img_10.jpg", 14, 0.6, Some("Ada Hegerberg"), NumberClaimState::Confirmed),
                claim("img_2.jpg", 14, 0.7, Some("ADA HEGERBERG"), NumberClaimState::Confirmed),
                claim("img_2.jpg", 14, 0.95, Some("Ada Hegerberg"), NumberClaimState::Confirmed),
                claim("d.jpg", 14, 0.9, Some("Ada Hegerberg"), NumberClaimState::Suggested),
                claim("e.jpg", 9, 0.9, Some("Nobody Here"), NumberClaimState::Confirmed),
            ],
        );
        let by_group = confirmed_numbers_by_group(&d, &|_| true);
        let big = &by_group["BIG"];
        let files: Vec<String> = big.iter().map(|n| file_name_of_url(&n.image_url)).collect();
        assert_eq!(files, ["img_2.jpg", "img_10.jpg"], "covered a.jpg skipped, Finder order");
        assert_eq!(big[0].number_confidence, 0.95, "the most confident claim per photo wins");
        assert!(!by_group.contains_key("SMALL"));

        // A hidden face doesn't cover its photo.
        let by_group = confirmed_numbers_by_group(&d, &|f| f.id != "A1");
        assert_eq!(by_group["BIG"].len(), 3);
    }

    #[test]
    fn excluded_groups_never_receive_numbers() {
        let mut g = group("REF", Some("Ref"), &["R"]);
        g.excluded_from_person_shown = true;
        let d = data(
            vec![face("R", "a.jpg", "REF", None, None)],
            vec![g],
            vec![claim("b.jpg", 1, 0.9, Some("Ref"), NumberClaimState::Confirmed)],
        );
        assert!(confirmed_numbers_by_group(&d, &|_| true).is_empty());
    }

    #[test]
    fn group_number_prefers_manual_then_majority_then_roster() {
        let mut manual = group("M", None, &["M1"]);
        manual.manual_number = Some(14);
        let mut linked = group("L", Some("Someone"), &[]);
        linked.known_person_id = Some("person-1".into());
        let d = data(
            vec![
                face("M1", "a.jpg", "M", Some(9), None),
                face("V1", "a.jpg", "V", Some(7), None),
                face("V2", "b.jpg", "V", Some(5), None),
                face("V3", "c.jpg", "V", Some(5), None),
                face("T1", "a.jpg", "T", Some(8), None),
                face("T2", "b.jpg", "T", Some(3), None),
            ],
            vec![
                manual,
                group("V", None, &["V1", "V2", "V3"]),
                group("T", None, &["T1", "T2"]),
                linked,
                group("N", Some(" nora MØRK "), &[]),
                group("X", Some("Unknown"), &[]),
            ],
            vec![],
        );
        let mut home = crate::jersey_resolve::test_fixtures::team("Home", (0.9, 0.1, 0.1), &[(10, "Nora Mørk"), (11, "Linked Player")]);
        home.members[1].known_person_id = Some("PERSON-1".into());
        let mut roster = MatchRoster::new(Path::new(FOLDER));
        roster.home_team_snapshot = Some(home);
        let n = group_numbers(&d, Some(&roster), &|m| m.name.clone());
        assert_eq!(n["M"], 14, "manual wins over face numbers");
        assert_eq!(n["V"], 5, "majority vote");
        assert_eq!(n["T"], 3, "a tie goes to the smaller number");
        assert_eq!(n["L"], 11, "roster player linked to the group's person");
        assert_eq!(n["N"], 10, "roster player matched by name");
        assert!(!n.contains_key("X"));
        assert!(!group_numbers(&d, None, &|m| m.name.clone()).contains_key("N"));
    }

    #[test]
    fn number_merge_needs_one_number_agreeing_colours_and_no_name_conflict() {
        let d = data(
            vec![
                face("A1", "a.jpg", "A", Some(9), RED),
                face("A2", "b.jpg", "A", Some(9), RED),
                face("B1", "c.jpg", "B", Some(9), RED),
                face("C1", "d.jpg", "C", Some(9), BLUE),
                face("D1", "e.jpg", "D", Some(9), None),
                face("E1", "f.jpg", "E", Some(9), RED),
                face("F1", "g.jpg", "F", Some(9), RED),
                face("F2", "h.jpg", "F", Some(10), RED),
                face("G1", "i.jpg", "G", Some(9), RED),
            ],
            vec![
                group("A", None, &["A1", "A2"]),
                group("B", Some("Nora"), &["B1"]),
                group("C", None, &["C1"]),
                group("D", None, &["D1"]),
                group("E", Some("Kari"), &["E1"]),
                group("F", None, &["F1", "F2"]),
                group("G", Some("Nora"), &["G1"]),
            ],
            vec![],
        );
        let plan = jersey_merge_plan(&d);
        let pairs: Vec<(&str, &str)> = plan.iter().map(|m| (m.source.as_str(), m.target.as_str())).collect();
        // B is the target (named first; ties by size keep B before G). A joins it, G shares the
        // name; C (blue), D (no colour), E (another name) and F (two numbers) stay apart.
        assert_eq!(pairs, [("G", "B"), ("A", "B")]);
    }

    #[test]
    fn apply_names_come_from_confirmed_claims_outside_excluded_groups() {
        let mut referee = group("REF", Some("Ref"), &["R"]);
        referee.excluded_from_person_shown = true;
        let mut on_ref = claim("a.jpg", 1, 0.9, Some("Ref Player"), NumberClaimState::Confirmed);
        on_ref.associated_face_id = Some("r".into());
        let d = data(
            vec![face("R", "a.jpg", "REF", None, None)],
            vec![referee],
            vec![
                claim("a.jpg", 9, 0.9, Some(" Nora Mørk "), NumberClaimState::Confirmed),
                claim("a.jpg", 9, 0.8, Some("nora mørk"), NumberClaimState::Confirmed),
                claim("a.jpg", 7, 0.9, Some("Kari"), NumberClaimState::Suggested),
                claim("b.jpg", 4, 0.9, Some("   "), NumberClaimState::Confirmed),
                on_ref,
            ],
        );
        let names = confirmed_claim_names_by_photo(&d);
        assert_eq!(names.get("a.jpg").map(Vec::as_slice), Some(&["Nora Mørk".to_string()][..]));
        assert!(!names.contains_key("b.jpg"));

        let mut merged = vec!["Kari".to_string(), "NORA MØRK".to_string()];
        merge_names(&mut merged, ["nora mørk", "Ida"]);
        assert_eq!(merged, ["Kari", "NORA MØRK", "Ida"]);
    }

    #[test]
    fn caption_number_uses_only_trusted_sources() {
        let mut manual = group("M", Some("Manual"), &["M1"]);
        manual.manual_number = Some(21);
        let mut excluded = group("X", None, &["X1"]);
        excluded.manual_number = Some(99);
        excluded.excluded_from_person_shown = true;
        let d = data(
            vec![
                face("M1", "a.jpg", "M", Some(3), None),
                face("X1", "a.jpg", "X", None, None),
                face("N1", "a.jpg", "N", Some(44), None),
                face("D1", "a.jpg", "D", None, None),
                face("O1", "b.jpg", "N", None, None),
            ],
            vec![manual, excluded, group("N", Some("nora mørk"), &["N1", "O1"]), group("D", Some("Twin"), &["D1"])],
            vec![
                claim("a.jpg", 7, 0.9, Some("Kari"), NumberClaimState::Confirmed),
                claim("a.jpg", 8, 0.9, Some("Ida"), NumberClaimState::Suggested),
                claim("b.jpg", 5, 0.9, Some("Ida"), NumberClaimState::Confirmed),
            ],
        );
        let home = crate::jersey_resolve::test_fixtures::team("Home", (0.9, 0.1, 0.1), &[(10, "Nora Mørk"), (12, "Twin")]);
        let away = crate::jersey_resolve::test_fixtures::team("Away", (0.1, 0.1, 0.9), &[(13, "Twin")]);
        let mut roster = MatchRoster::new(Path::new(FOLDER));
        roster.home_team_snapshot = Some(home);
        roster.away_team_snapshot = Some(away);
        assert_eq!(caption_number_value(&d, "a.jpg", Some(&roster)), "7, 10, 21");
        assert_eq!(caption_number_value(&d, "a.jpg", None), "7, 21");
        assert_eq!(caption_number_value(&d, "b.jpg", Some(&roster)), "5, 10");
        assert_eq!(caption_number_value(&d, "c.jpg", Some(&roster)), "");
    }
}
