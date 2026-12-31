//! Numbers → player claims. Ports SwiftUI's `Services/PlayerResolver.swift`,
//! `Services/TeamColorClusterer.swift`, `Services/KitColorCheck.swift` and the resolution core of
//! `FaceRecognitionViewModel` (`runSportsResolution`, `applyResolution`,
//! `reconcileNumberClaims`, `independentFaceNamesByURL`, `rosterMatches`, `otherTeamMatch`).
//!
//! Automatic resolution never names a face group: every number becomes a claim that waits for
//! review, except claims that agree with an independently named face in the same photo.

// The correction-menu helpers (roster matches, Switch Team) are for the review UI (S11).
#![allow(dead_code)]

use crate::jersey_data::{
    ColorRgb, FolderJerseyData, JerseyFace, JerseyGroup, NumberClaimState, NumberDetection, file_name_of_url,
};
use crate::match_roster::{MatchMode, MatchRoster, TeamSide};
use crate::teams::{Team, TeamMember};
use std::collections::{HashMap, HashSet};
use std::path::Path;

// -----------------------------------------------------------------------------
// CIELAB
// -----------------------------------------------------------------------------

/// Minimal CIELAB colour (D65) for perceptual distance.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lab {
    l: f64,
    a: f64,
    b: f64,
}

impl Lab {
    fn from_srgb(c: ColorRgb) -> Self {
        fn lin(c: f64) -> f64 {
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        }
        let (r, g, bl) = (lin(c.r), lin(c.g), lin(c.b));
        let x = (r * 0.4124 + g * 0.3576 + bl * 0.1805) / 0.95047;
        let y = r * 0.2126 + g * 0.7152 + bl * 0.0722;
        let z = (r * 0.0193 + g * 0.1192 + bl * 0.9505) / 1.08883;
        fn f(t: f64) -> f64 {
            if t > 0.008856 { t.powf(1.0 / 3.0) } else { 7.787 * t + 16.0 / 116.0 }
        }
        let (fx, fy, fz) = (f(x), f(y), f(z));
        Lab { l: 116.0 * fy - 16.0, a: 500.0 * (fx - fy), b: 200.0 * (fy - fz) }
    }

    fn srgb(&self) -> ColorRgb {
        let fy = (self.l + 16.0) / 116.0;
        let fx = self.a / 500.0 + fy;
        let fz = fy - self.b / 200.0;
        fn inv(t: f64) -> f64 {
            let t3 = t * t * t;
            if t3 > 0.008856 { t3 } else { (t - 16.0 / 116.0) / 7.787 }
        }
        let x = inv(fx) * 0.95047;
        let y = inv(fy);
        let z = inv(fz) * 1.08883;
        let r = x * 3.2406 + y * -1.5372 + z * -0.4986;
        let g = x * -0.9689 + y * 1.8758 + z * 0.0415;
        let bl = x * 0.0557 + y * -0.2040 + z * 1.0570;
        fn gamma(c: f64) -> f64 {
            let v = if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
            v.clamp(0.0, 1.0)
        }
        ColorRgb::new(gamma(r), gamma(g), gamma(bl))
    }

    fn chroma(&self) -> f64 {
        (self.a * self.a + self.b * self.b).sqrt()
    }

    fn hue(&self) -> f64 {
        self.b.atan2(self.a) * 180.0 / std::f64::consts::PI
    }

    fn delta_e(&self, o: &Lab) -> f64 {
        let (dl, da, db) = (self.l - o.l, self.a - o.a, self.b - o.b);
        (dl * dl + da * da + db * db).sqrt()
    }

    fn mean(points: &[Lab]) -> Option<Lab> {
        if points.is_empty() {
            return None;
        }
        let n = points.len() as f64;
        Some(Lab {
            l: points.iter().map(|p| p.l).sum::<f64>() / n,
            a: points.iter().map(|p| p.a).sum::<f64>() / n,
            b: points.iter().map(|p| p.b).sum::<f64>() / n,
        })
    }

    fn mean_spread(points: &[Lab], center: &Lab) -> f64 {
        if points.is_empty() {
            return 0.0;
        }
        points.iter().map(|p| p.delta_e(center)).sum::<f64>() / points.len() as f64
    }
}

// -----------------------------------------------------------------------------
// TeamColorClusterer
// -----------------------------------------------------------------------------

/// Two shirt-colour clusters mapped to sides (SwiftUI `TeamColorClusterer.ClusterResult`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClusterResult {
    pub home_centroid: ColorRgb,
    pub away_centroid: ColorRgb,
    /// 0…1 separation confidence; low means warn the photographer.
    pub confidence: f32,
    pub home_count: usize,
    pub away_count: usize,
}

/// Deterministic two-way k-means over CIELAB, seeded by the configured kits.
pub mod team_color_clusterer {
    use super::*;

    /// Cluster sampled colours into two teams; `None` with fewer than two colours. Each side
    /// may list several kits (primary, alternate, goalkeeper); a cluster goes to the side with
    /// the nearest kit, so a team in its change strip still lands on its own side.
    pub fn cluster(colors: &[ColorRgb], home_kits: &[ColorRgb], away_kits: &[ColorRgb]) -> Option<ClusterResult> {
        let points: Vec<Lab> = colors.iter().map(|c| Lab::from_srgb(*c)).collect();
        if points.len() < 2 {
            return None;
        }
        let kits_home: Vec<Lab> = if home_kits.is_empty() {
            vec![Lab::from_srgb(ColorRgb::new(0.0, 0.0, 0.0))]
        } else {
            home_kits.iter().map(|c| Lab::from_srgb(*c)).collect()
        };
        let kits_away: Vec<Lab> = if away_kits.is_empty() {
            vec![Lab::from_srgb(ColorRgb::new(1.0, 1.0, 1.0))]
        } else {
            away_kits.iter().map(|c| Lab::from_srgb(*c)).collect()
        };
        let mut centroid_h = kits_home[0];
        let mut centroid_a = kits_away[0];
        if centroid_h.delta_e(&centroid_a) < 1.0 {
            centroid_a = Lab { l: centroid_a.l + 10.0, ..centroid_a };
        }

        let farthest_from = |c: &Lab| -> Option<Lab> {
            points
                .iter()
                .copied()
                .max_by(|x, y| x.delta_e(c).partial_cmp(&y.delta_e(c)).unwrap_or(std::cmp::Ordering::Equal))
        };
        let mut assign_h: Vec<Lab> = Vec::new();
        let mut assign_a: Vec<Lab> = Vec::new();
        for _ in 0..12 {
            assign_h.clear();
            assign_a.clear();
            for p in &points {
                if p.delta_e(&centroid_h) <= p.delta_e(&centroid_a) {
                    assign_h.push(*p);
                } else {
                    assign_a.push(*p);
                }
            }
            if assign_h.is_empty()
                && let Some(far) = farthest_from(&centroid_a)
            {
                assign_h = vec![far];
            }
            if assign_a.is_empty()
                && let Some(far) = farthest_from(&centroid_h)
            {
                assign_a = vec![far];
            }
            let new_h = Lab::mean(&assign_h).unwrap_or(centroid_h);
            let new_a = Lab::mean(&assign_a).unwrap_or(centroid_a);
            let moved = new_h.delta_e(&centroid_h) + new_a.delta_e(&centroid_a);
            centroid_h = new_h;
            centroid_a = new_a;
            if moved < 0.5 {
                break;
            }
        }

        let min_dist = |c: &Lab, kits: &[Lab]| kits.iter().map(|k| c.delta_e(k)).fold(f64::MAX, f64::min);
        let cost_direct = min_dist(&centroid_h, &kits_home) + min_dist(&centroid_a, &kits_away);
        let cost_swapped = min_dist(&centroid_h, &kits_away) + min_dist(&centroid_a, &kits_home);
        let swap = cost_swapped < cost_direct;
        let (final_home, final_away) = if swap { (centroid_a, centroid_h) } else { (centroid_h, centroid_a) };
        let (home_members, away_members) = if swap { (&assign_a, &assign_h) } else { (&assign_h, &assign_a) };

        let separation = final_home.delta_e(&final_away);
        let spread = (Lab::mean_spread(home_members, &final_home) + Lab::mean_spread(away_members, &final_away)) / 2.0;
        let confidence = if separation <= 0.0 { 0.0 } else { (separation / (separation + spread + 1.0)) as f32 };
        Some(ClusterResult {
            home_centroid: final_home.srgb(),
            away_centroid: final_away.srgb(),
            confidence: confidence.clamp(0.0, 1.0),
            home_count: home_members.len(),
            away_count: away_members.len(),
        })
    }

    /// Perceptual (CIELAB ΔE76) distance.
    pub fn distance(lhs: ColorRgb, rhs: ColorRgb) -> f64 {
        Lab::from_srgb(lhs).delta_e(&Lab::from_srgb(rhs))
    }

    /// Whether a shirt seen in a photo could be this kit: light changes brightness and
    /// saturation far more than hue (blue may look navy, never red).
    pub fn could_be_same_shirt(seen: ColorRgb, kit: ColorRgb) -> bool {
        let (a, b) = (Lab::from_srgb(seen), Lab::from_srgb(kit));
        let weaker = a.chroma().min(b.chroma());
        let stronger = a.chroma().max(b.chroma());
        if weaker > 8.0 {
            let difference = (a.hue() - b.hue()).abs();
            if difference.min(360.0 - difference) <= 45.0 {
                return true;
            }
        }
        weaker <= 18.0 && stronger <= 35.0 && (a.l - b.l).abs() <= 40.0
    }

    /// The nearer centroid's side, swapped when `flipped` (Swap Shirt Colours).
    pub fn side_for(color: ColorRgb, result: &ClusterResult, flipped: bool) -> TeamSide {
        let p = Lab::from_srgb(color);
        let d_home = p.delta_e(&Lab::from_srgb(result.home_centroid));
        let d_away = p.delta_e(&Lab::from_srgb(result.away_centroid));
        let nearer = if d_home <= d_away { TeamSide::Home } else { TeamSide::Away };
        if flipped { nearer.opposite() } else { nearer }
    }
}

fn kit_rgbs(colors: Vec<crate::teams::KitColor>) -> Vec<ColorRgb> {
    colors.into_iter().map(ColorRgb::from).collect()
}

/// A team's kit colours (primary, alternate, goalkeeper) as `ColorRgb`.
pub fn team_kit_colors(team: &Team) -> Vec<ColorRgb> {
    kit_rgbs(team.kit_colors())
}

// -----------------------------------------------------------------------------
// KitColorCheck
// -----------------------------------------------------------------------------

/// How well a team's kit colour fits the shirts seen in the photos (Match Setup team card).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KitColorCheck {
    /// Only one team is set, so colour is not used.
    NotUsed,
    /// Both teams are set but no shirt colours have been read yet.
    NotCompared,
    /// The two kits are too alike to tell the players apart.
    KitsLookAlike,
    Matches(ColorRgb),
    DoesNotMatch(ColorRgb),
    /// The scan could not clearly separate two shirt colours.
    PhotosLookAlike(ColorRgb),
}

impl KitColorCheck {
    pub const LOOK_ALIKE_DISTANCE: f64 = 20.0;
    pub const MINIMUM_CONFIDENCE: f32 = 0.5;

    pub fn evaluate(
        side: TeamSide,
        team: &Team,
        opponent: Option<&Team>,
        cluster: Option<&ClusterResult>,
        swapped: bool,
    ) -> KitColorCheck {
        use team_color_clusterer::{could_be_same_shirt, distance};
        let Some(opponent) = opponent else { return KitColorCheck::NotUsed };
        let team_outfield = kit_rgbs(team.outfield_kit_colors());
        let Some(cluster) = cluster else {
            let opponent_outfield = kit_rgbs(opponent.outfield_kit_colors());
            let alike = team_outfield.iter().all(|kit| {
                opponent_outfield.iter().all(|o| distance(*kit, *o) < Self::LOOK_ALIKE_DISTANCE)
            });
            return if alike { KitColorCheck::KitsLookAlike } else { KitColorCheck::NotCompared };
        };
        let seen = if (side == TeamSide::Home) != swapped { cluster.home_centroid } else { cluster.away_centroid };
        let looks_right = team_outfield.iter().any(|k| could_be_same_shirt(seen, *k));
        if swapped {
            return if looks_right { KitColorCheck::Matches(seen) } else { KitColorCheck::DoesNotMatch(seen) };
        }
        if cluster.confidence < Self::MINIMUM_CONFIDENCE {
            return KitColorCheck::PhotosLookAlike(seen);
        }
        let nearest =
            |kits: Vec<ColorRgb>| kits.iter().map(|k| distance(seen, *k)).fold(f64::MAX, f64::min);
        if looks_right && nearest(team_kit_colors(team)) <= nearest(team_kit_colors(opponent)) {
            KitColorCheck::Matches(seen)
        } else {
            KitColorCheck::DoesNotMatch(seen)
        }
    }
}

// -----------------------------------------------------------------------------
// PlayerResolver
// -----------------------------------------------------------------------------

/// How a number resolves against the match (SwiftUI `PlayerResolver.Resolution`).
#[derive(Debug, Clone, PartialEq)]
pub enum Resolution<'a> {
    Resolved(&'a TeamMember, TeamSide),
    /// Both teams have the number and the side is unknown.
    Ambiguous { home: &'a TeamMember, away: &'a TeamMember },
    NotFound,
}

/// Resolve a number: a known side looks in that team only; an unknown side resolves only when
/// exactly one team has the number.
pub fn resolve(number: u32, side: Option<TeamSide>, roster: &MatchRoster) -> Resolution<'_> {
    let home = roster.home_team_snapshot.as_ref().and_then(|t| t.player_for_number(number));
    let away = roster.away_team_snapshot.as_ref().and_then(|t| t.player_for_number(number));
    match side {
        Some(TeamSide::Home) => home.map_or(Resolution::NotFound, |p| Resolution::Resolved(p, TeamSide::Home)),
        Some(TeamSide::Away) => away.map_or(Resolution::NotFound, |p| Resolution::Resolved(p, TeamSide::Away)),
        None => match (home, away) {
            (Some(h), None) => Resolution::Resolved(h, TeamSide::Home),
            (None, Some(a)) => Resolution::Resolved(a, TeamSide::Away),
            (Some(h), Some(a)) => Resolution::Ambiguous { home: h, away: a },
            (None, None) => Resolution::NotFound,
        },
    }
}

/// The roster name used for tagging (SwiftUI `resolvedDisplayName`): a linked Known Person's
/// name when `known_person_name` finds one, otherwise the roster name.
pub fn display_name(player: &TeamMember, known_person_name: &dyn Fn(&str) -> Option<String>) -> String {
    player
        .known_person_id
        .as_deref()
        .and_then(known_person_name)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| player.name.clone())
}

// -----------------------------------------------------------------------------
// reconcileNumberClaims
// -----------------------------------------------------------------------------

/// Per-photo (file name) set of lower-cased names from independently identified faces: groups
/// with a name that are not excluded from Person Shown.
pub fn independent_face_names_by_photo(
    faces: &[JerseyFace],
    groups: &[JerseyGroup],
) -> HashMap<String, HashSet<String>> {
    let mut group_name: HashMap<String, String> = HashMap::new();
    for g in groups {
        if g.excluded_from_person_shown {
            continue;
        }
        if let Some(name) = g.trimmed_name() {
            group_name.entry(g.id.to_ascii_uppercase()).or_insert_with(|| name.to_string());
        }
    }
    let mut out: HashMap<String, HashSet<String>> = HashMap::new();
    for f in faces {
        let Some(gid) = &f.group_id else { continue };
        let Some(name) = group_name.get(&gid.to_ascii_uppercase()) else { continue };
        out.entry(f.file_name.clone()).or_default().insert(name.to_lowercase());
    }
    out
}

/// Result of [`reconcile_number_claims`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reconciled {
    pub numbers: Vec<NumberDetection>,
    pub ambiguous: Vec<NumberDetection>,
}

/// Pure resolution core (SwiftUI `reconcileNumberClaims`), in order:
/// 1. every face-attached number becomes a claim (geometry never names a group);
/// 2. side, resolution and sticky state: `rejected` stays, `confirmed` survives only while the
///    name is unchanged, and a confirmed claim dragged onto a person keeps that person;
/// 3. a suggested claim auto-confirms when the same photo has an independently named face
///    with the same name.
pub fn reconcile_number_claims(
    folder: &Path,
    faces: &[JerseyFace],
    groups: &[JerseyGroup],
    existing: &[NumberDetection],
    roster: &MatchRoster,
    side_for_color: &dyn Fn(ColorRgb) -> Option<TeamSide>,
    display_name: &dyn Fn(&TeamMember) -> String,
) -> Reconciled {
    let mut numbers = existing.to_vec();
    let attached: HashSet<String> = numbers
        .iter()
        .filter_map(|n| n.associated_face_id.as_ref().map(|id| id.to_ascii_uppercase()))
        .collect();
    for face in faces {
        let Some(number) = face.jersey.jersey_number else { continue };
        if attached.contains(&face.id.to_ascii_uppercase()) {
            continue;
        }
        let mut det = NumberDetection::new(
            crate::swift_url::file_url_string(&folder.join(&face.file_name), false),
            number,
            face.jersey.number_confidence.unwrap_or(0.0),
            face.jersey.jersey_number_box.unwrap_or(face.face_rect),
        );
        det.jersey_color_rgb = face.jersey.jersey_color_rgb;
        det.associated_face_id = Some(face.id.clone());
        numbers.push(det);
    }

    let mut group_names: HashMap<String, String> = HashMap::new();
    for g in groups {
        if let Some(name) = &g.name {
            group_names.entry(g.id.to_ascii_uppercase()).or_insert_with(|| name.clone());
        }
    }
    let mut name_by_face: HashMap<String, String> = HashMap::new();
    for f in faces {
        if let Some(name) = f.group_id.as_ref().and_then(|g| group_names.get(&g.to_ascii_uppercase())) {
            name_by_face.entry(f.id.to_ascii_uppercase()).or_insert_with(|| name.clone());
        }
    }

    let team_mode = roster.effective_mode() == MatchMode::Team;
    let mut ambiguous = Vec::new();
    for n in numbers.iter_mut() {
        if let (Some(manual), true) = (n.manual_team_side, team_mode) {
            n.team_side = Some(manual);
        } else if let Some(c) = n.jersey_color_rgb {
            n.team_side = side_for_color(c);
        }
        let previous_name = n.resolved_player_name.clone();
        let previous_state = n.effective_claim_state();

        if previous_state == NumberClaimState::Confirmed
            && let Some(prev) = &previous_name
            && let Some(face_name) =
                n.associated_face_id.as_ref().and_then(|id| name_by_face.get(&id.to_ascii_uppercase()))
            && face_name.trim() == prev
        {
            continue;
        }

        match resolve(n.number, n.team_side, roster) {
            Resolution::Resolved(player, _) => {
                let name = display_name(player);
                let changed = Some(&name) != previous_name.as_ref();
                n.resolved_player_name = Some(name);
                if previous_state == NumberClaimState::Rejected {
                    n.claim_state = Some(NumberClaimState::Rejected);
                } else if changed {
                    n.claim_state = Some(NumberClaimState::Suggested);
                }
            }
            Resolution::Ambiguous { .. } => {
                n.resolved_player_name = None;
                if previous_state != NumberClaimState::Rejected {
                    n.claim_state = Some(NumberClaimState::Suggested);
                }
                ambiguous.push(n.clone());
            }
            Resolution::NotFound => {
                n.resolved_player_name = None;
                if previous_state != NumberClaimState::Rejected {
                    n.claim_state = Some(NumberClaimState::Suggested);
                }
            }
        }
    }

    let names_by_photo = independent_face_names_by_photo(faces, groups);
    for n in numbers.iter_mut() {
        if n.effective_claim_state() != NumberClaimState::Suggested {
            continue;
        }
        let Some(name) = n.resolved_player_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let photo = file_name_of_url(&n.image_url);
        if names_by_photo.get(&photo).is_some_and(|set| set.contains(&name.to_lowercase())) {
            n.claim_state = Some(NumberClaimState::Confirmed);
        }
    }
    let ambiguous_ids: HashSet<String> = ambiguous.iter().map(|a| a.id.clone()).collect();
    let ambiguous = numbers.iter().filter(|n| ambiguous_ids.contains(&n.id)).cloned().collect();
    Reconciled { numbers, ambiguous }
}

// -----------------------------------------------------------------------------
// Whole-folder resolution
// -----------------------------------------------------------------------------

/// The shirt colours seen in a folder, clustered against two teams' kits (SwiftUI
/// `shirtColorCluster`). `None` until at least two shirts have been read.
pub fn shirt_color_cluster(data: &FolderJerseyData, home: &Team, away: &Team) -> Option<ClusterResult> {
    let colors: Vec<ColorRgb> = data
        .faces
        .iter()
        .filter_map(|f| f.jersey.jersey_color_rgb)
        .chain(data.number_detections.iter().filter_map(|n| n.jersey_color_rgb))
        .collect();
    team_color_clusterer::cluster(&colors, &team_kit_colors(home), &team_kit_colors(away))
}

/// Run sports resolution over a folder (SwiftUI `runSportsResolution` + `applyResolution`):
/// sides from shirt colours (only in a team match with both teams), hand-picked sides onto
/// their faces, then [`reconcile_number_claims`]. Returns the ambiguous claims' ids, or `None`
/// when the match setup is not ready.
pub fn run_sports_resolution(
    data: &mut FolderJerseyData,
    roster: &MatchRoster,
    display_name: &dyn Fn(&TeamMember) -> String,
) -> Option<Vec<String>> {
    if !roster.is_ready() {
        return None;
    }
    let cluster = match (roster.effective_mode(), &roster.home_team_snapshot, &roster.away_team_snapshot) {
        (MatchMode::Team, Some(home), Some(away)) => shirt_color_cluster(data, home, away),
        _ => None,
    };
    let flipped = cluster.is_some() && roster.swaps_shirt_colors();

    if let Some(cluster) = &cluster {
        for f in data.faces.iter_mut() {
            if let Some(c) = f.jersey.jersey_color_rgb {
                f.jersey.team_side = Some(team_color_clusterer::side_for(c, cluster, flipped));
            }
        }
    }
    for n in &data.number_detections {
        let (Some(side), Some(face_id)) = (n.manual_team_side, &n.associated_face_id) else { continue };
        if let Some(face) = data.faces.iter_mut().find(|f| f.id.eq_ignore_ascii_case(face_id)) {
            face.jersey.team_side = Some(side);
        }
    }

    let side_for_color = |c: ColorRgb| cluster.as_ref().map(|cl| team_color_clusterer::side_for(c, cl, flipped));
    let result = reconcile_number_claims(
        &data.folder,
        &data.faces,
        &data.groups,
        &data.number_detections,
        roster,
        &side_for_color,
        display_name,
    );
    data.number_detections = result.numbers;
    Some(result.ambiguous.into_iter().map(|a| a.id).collect())
}

// -----------------------------------------------------------------------------
// Roster helpers
// -----------------------------------------------------------------------------

/// A roster player wearing a number (SwiftUI `RosterNumberMatch`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterNumberMatch {
    pub number: u32,
    /// `None` in event mode.
    pub side: Option<TeamSide>,
    pub team_name: String,
    pub player_name: String,
}

impl RosterNumberMatch {
    pub fn id(&self) -> String {
        format!("{}-{}-{}", self.side.map_or("event", TeamSide::raw_value), self.number, self.player_name)
    }
}

/// Every roster player wearing `number`: 0–2 in a team match, 0–1 in an event ("Startlist").
pub fn roster_matches(
    roster: &MatchRoster,
    number: u32,
    display_name: &dyn Fn(&TeamMember) -> String,
) -> Vec<RosterNumberMatch> {
    if roster.effective_mode() == MatchMode::Event {
        let Some(startlist) = roster.event_startlist() else { return Vec::new() };
        let Some(player) = startlist.player_for_number(number) else { return Vec::new() };
        let team = startlist.name.trim();
        return vec![RosterNumberMatch {
            number,
            side: None,
            team_name: if team.is_empty() { tr!("Startlist").into() } else { team.into() },
            player_name: display_name(player),
        }];
    }
    let mut out = Vec::new();
    for side in TeamSide::ALL {
        let Some(team) = roster.team(side) else { continue };
        let Some(player) = team.player_for_number(number) else { continue };
        let name = team.name.trim();
        let fallback = if side == TeamSide::Home { tr!("Home") } else { tr!("Away") };
        out.push(RosterNumberMatch {
            number,
            side: Some(side),
            team_name: if name.is_empty() { fallback.into() } else { name.into() },
            player_name: display_name(player),
        });
    }
    out
}

/// The name a (number, side) resolves to, for "Name from team sheet"; event mode uses the
/// startlist.
pub fn roster_name(
    roster: &MatchRoster,
    number: u32,
    side: Option<TeamSide>,
    display_name: &dyn Fn(&TeamMember) -> String,
) -> Option<String> {
    let side = if roster.effective_mode() == MatchMode::Event { Some(TeamSide::Home) } else { side };
    match resolve(number, side, roster) {
        Resolution::Resolved(player, _) => Some(display_name(player)),
        _ => None,
    }
}

/// The roster player for (number, side), for naming a group from the team sheet.
pub fn roster_player(roster: &MatchRoster, number: u32, side: Option<TeamSide>) -> Option<&TeamMember> {
    let side = if roster.effective_mode() == MatchMode::Event { Some(TeamSide::Home) } else { side };
    match resolve(number, side, roster) {
        Resolution::Resolved(player, _) => Some(player),
        _ => None,
    }
}

/// The claim's side, or the side its number resolves to; `None` in event mode.
pub fn claim_side(roster: &MatchRoster, detection: &NumberDetection) -> Option<TeamSide> {
    if roster.effective_mode() != MatchMode::Team {
        return None;
    }
    if let Some(side) = detection.team_side {
        return Some(side);
    }
    match resolve(detection.number, None, roster) {
        Resolution::Resolved(_, side) => Some(side),
        _ => None,
    }
}

/// The same number on the other team, the alternative when colour matching picked the wrong
/// side ("Switch Team").
pub fn other_team_match(
    roster: &MatchRoster,
    detection: &NumberDetection,
    display_name: &dyn Fn(&TeamMember) -> String,
) -> Option<RosterNumberMatch> {
    let current = claim_side(roster, detection)?;
    roster_matches(roster, detection.number, display_name)
        .into_iter()
        .find(|m| m.side.is_some_and(|s| s != current))
}

/// The claim's team and the opponent, shown on the review card.
pub fn claim_teams<'a>(roster: &'a MatchRoster, detection: &NumberDetection) -> Option<(&'a Team, Option<&'a Team>)> {
    let side = claim_side(roster, detection)?;
    let current = roster.team(side)?;
    Some((current, roster.team(side.opposite())))
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    use super::*;
    use crate::teams::KitColor;

    pub fn team(name: &str, kit: (f64, f64, f64), players: &[(u32, &str)]) -> Team {
        let mut t = Team::new_blank(name);
        t.primary_color = KitColor::new(kit.0, kit.1, kit.2);
        t.sport = Some(crate::teams::TeamSport::Football);
        t.members = players.iter().map(|(n, p)| TeamMember::player(n.to_string(), *p)).collect();
        t
    }

    pub fn two_team_match() -> MatchRoster {
        let home = team("Norway", (0.85, 0.1, 0.1), &[(9, "Erling Haaland")]);
        let away = team("England", (0.95, 0.95, 0.95), &[(9, "Kelly Smith")]);
        let mut m = MatchRoster::new(std::path::Path::new("/tmp"));
        m.home_team_id = Some(home.id.clone());
        m.away_team_id = Some(away.id.clone());
        m.home_team_snapshot = Some(home);
        m.away_team_snapshot = Some(away);
        m
    }
}

#[cfg(test)]
mod tests {
    use super::team_color_clusterer::*;
    use super::test_fixtures::*;
    use super::*;
    use crate::jersey_data::{FaceJersey, VisionRect};

    fn rgb(r: f64, g: f64, b: f64) -> ColorRgb {
        ColorRgb::new(r, g, b)
    }

    fn plain_name(p: &TeamMember) -> String {
        p.name.clone()
    }

    fn standalone(n: u32, file: &str, side: Option<TeamSide>, state: Option<NumberClaimState>) -> NumberDetection {
        let mut d = NumberDetection::new(
            crate::swift_url::file_url_string(&std::path::Path::new("/tmp").join(file), false),
            n,
            0.9,
            VisionRect::new(0.4, 0.4, 0.05, 0.08),
        );
        d.team_side = side;
        d.claim_state = state;
        d
    }

    fn face(id: &str, file: &str, group: Option<&str>) -> JerseyFace {
        JerseyFace {
            id: id.into(),
            file_name: file.into(),
            face_rect: VisionRect::new(0.0, 0.0, 0.2, 0.2),
            group_id: group.map(str::to_string),
            jersey: FaceJersey::default(),
            decisions: Default::default(),
        }
    }

    fn group(id: &str, name: &str, faces: &[&str]) -> JerseyGroup {
        JerseyGroup {
            id: id.into(),
            name: Some(name.into()),
            face_ids: faces.iter().map(|f| f.to_string()).collect(),
            ..Default::default()
        }
    }

    fn reconcile(
        faces: &[JerseyFace],
        groups: &[JerseyGroup],
        existing: &[NumberDetection],
        m: &MatchRoster,
        side: Option<TeamSide>,
    ) -> Reconciled {
        reconcile_number_claims(std::path::Path::new("/tmp"), faces, groups, existing, m, &move |_| side, &plain_name)
    }

    // TeamColorClustererTests.separatesTwoKits
    #[test]
    fn separates_two_kits() {
        let white = rgb(0.95, 0.95, 0.95);
        let red = rgb(0.82, 0.10, 0.12);
        let mut colors = Vec::new();
        let mut d = -0.03;
        while d <= 0.03 + 1e-9 {
            colors.push(rgb(white.r + d, white.g - d, white.b));
            colors.push(rgb(red.r - d, red.g + d, red.b + d));
            d += 0.015;
        }
        let result = cluster(&colors, &[white], &[red]).unwrap();
        assert!(result.home_centroid.r > 0.7 && result.home_centroid.g > 0.7);
        assert!(result.away_centroid.r > 0.5 && result.away_centroid.g < 0.4);
        assert!(result.confidence > 0.5);
        assert_eq!(side_for(white, &result, false), TeamSide::Home);
        assert_eq!(side_for(red, &result, false), TeamSide::Away);
        assert_eq!(side_for(white, &result, true), TeamSide::Away);
        assert_eq!(side_for(red, &result, true), TeamSide::Home);
    }

    // TeamColorClustererTests.alternateKitMapsCorrectly
    #[test]
    fn alternate_kit_maps_correctly() {
        let black = rgb(0.08, 0.08, 0.09);
        let white = rgb(0.95, 0.95, 0.95);
        let mut colors = Vec::new();
        for d in [-0.02, -0.01, 0.0, 0.01, 0.02] {
            colors.push(rgb(black.r + d, black.g + d, black.b + d));
            colors.push(rgb(white.r - d, white.g - d, white.b - d));
        }
        let result = cluster(&colors, &[rgb(0.82, 0.10, 0.12), black], &[white]).unwrap();
        assert_eq!(side_for(black, &result, false), TeamSide::Home);
        assert_eq!(side_for(white, &result, false), TeamSide::Away);
    }

    // TeamColorClustererTests.nilForTooFewColours
    #[test]
    fn nil_for_too_few_colours() {
        assert!(cluster(&[], &[rgb(1.0, 1.0, 1.0)], &[rgb(0.0, 0.0, 0.0)]).is_none());
        assert!(cluster(&[rgb(0.5, 0.5, 0.5)], &[rgb(1.0, 1.0, 1.0)], &[rgb(0.0, 0.0, 0.0)]).is_none());
    }

    fn kit_team(kit: ColorRgb, alternate: Option<ColorRgb>) -> Team {
        let mut t = team("Team", (kit.r, kit.g, kit.b), &[]);
        t.secondary_color = alternate.map(|a| crate::teams::KitColor::new(a.r, a.g, a.b));
        t
    }

    // TeamColorClustererTests.kitColorCheck
    #[test]
    fn kit_color_check() {
        let blue = rgb(0.2, 0.4, 0.9);
        let navy = rgb(0.16, 0.22, 0.37);
        let red = rgb(0.85, 0.2, 0.2);
        let brick = rgb(0.64, 0.26, 0.19);
        let home = kit_team(blue, None);
        let away = kit_team(red, None);
        let check = |side, team: &Team, opponent: Option<&Team>, cluster: Option<&ClusterResult>, swapped| {
            KitColorCheck::evaluate(side, team, opponent, cluster, swapped)
        };
        use KitColorCheck::*;
        use TeamSide::*;
        assert_eq!(check(Home, &home, None, None, false), NotUsed);
        assert_eq!(check(Home, &home, Some(&away), None, false), NotCompared);
        assert_eq!(check(Home, &home, Some(&kit_team(rgb(0.22, 0.4, 0.88), None)), None, false), KitsLookAlike);
        assert_eq!(check(Home, &home, Some(&kit_team(blue, Some(red))), None, false), NotCompared);

        let seen = ClusterResult { home_centroid: navy, away_centroid: brick, confidence: 0.8, home_count: 68, away_count: 19 };
        assert_eq!(check(Home, &home, Some(&away), Some(&seen), false), Matches(navy));
        assert_eq!(check(Away, &away, Some(&home), Some(&seen), false), Matches(brick));
        assert_eq!(check(Home, &home, Some(&away), Some(&seen), true), DoesNotMatch(brick));
        assert_eq!(
            check(Home, &kit_team(brick, None), Some(&kit_team(navy, None)), Some(&seen), true),
            Matches(brick)
        );
        assert_eq!(
            check(Home, &kit_team(rgb(0.72, 0.17, 0.2), Some(rgb(1.0, 1.0, 1.0))), Some(&away), Some(&seen), false),
            DoesNotMatch(navy)
        );
        let both_bluish = ClusterResult { home_centroid: navy, away_centroid: blue, confidence: 0.8, home_count: 5, away_count: 5 };
        assert_eq!(check(Away, &away, Some(&home), Some(&both_bluish), false), DoesNotMatch(blue));
        let unclear = ClusterResult { confidence: 0.3, ..seen };
        assert_eq!(check(Home, &home, Some(&away), Some(&unclear), false), PhotosLookAlike(navy));
    }

    // TeamColorClustererTests.shirtComparison
    #[test]
    fn shirt_comparison() {
        let same = |a: (f64, f64, f64), b: (f64, f64, f64)| could_be_same_shirt(rgb(a.0, a.1, a.2), rgb(b.0, b.1, b.2));
        let white = (1.0, 1.0, 1.0);
        let black = (0.08, 0.08, 0.09);
        let blue = (0.2, 0.4, 0.9);
        let red = (0.8, 0.1, 0.1);
        assert!(same((0.1, 0.12, 0.2), blue));
        assert!(same((0.8, 0.74, 0.65), white));
        assert!(same((0.16, 0.16, 0.18), black));
        assert!(!same((0.16, 0.22, 0.37), red));
        assert!(!same((0.16, 0.22, 0.37), white));
        assert!(!same((0.1, 0.1, 0.1), white));
        assert!(!same((0.9, 0.9, 0.9), red));
    }

    // TeamColorClustererTests.swapNeedsDecision
    #[test]
    fn swap_needs_decision() {
        let mut m = MatchRoster::new(std::path::Path::new("/tmp/match"));
        m.cluster_flipped = true;
        assert!(!m.swaps_shirt_colors());
        m.cluster_flipped = false;
        m.cluster_mapping_confirmed = true;
        assert!(!m.swaps_shirt_colors());
        m.cluster_flipped = true;
        assert!(m.swaps_shirt_colors());
    }

    // SportsTaggingTests "A number with no corroborating face stays suggested — never auto-written"
    #[test]
    fn number_only_stays_suggested() {
        let m = two_team_match();
        let r = reconcile(&[], &[], &[standalone(9, "a.jpg", Some(TeamSide::Home), None)], &m, None);
        assert_eq!(r.numbers[0].resolved_player_name.as_deref(), Some("Erling Haaland"));
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Suggested);
    }

    // "A number auto-confirms when an independently named face in the same photo agrees"
    #[test]
    fn auto_confirm_on_agreement() {
        let m = two_team_match();
        let f = face("F", "a.jpg", Some("G"));
        let g = group("G", "Erling Haaland", &["F"]);
        let r = reconcile(&[f], &[g], &[standalone(9, "a.jpg", Some(TeamSide::Home), None)], &m, None);
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Confirmed);
    }

    // "Excluded non-player groups cannot corroborate a Sports number claim"
    #[test]
    fn excluded_groups_do_not_corroborate() {
        let m = two_team_match();
        let f = face("F", "a.jpg", Some("G"));
        let mut g = group("G", "Erling Haaland", &["F"]);
        g.excluded_from_person_shown = true;
        let r = reconcile(&[f], &[g], &[standalone(9, "a.jpg", Some(TeamSide::Home), None)], &m, None);
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Suggested);
    }

    // "A disagreeing face does not auto-confirm a number — both can be in frame"
    #[test]
    fn disagreeing_face_does_not_confirm() {
        let m = two_team_match();
        let f = face("F", "a.jpg", Some("G"));
        let g = group("G", "Erling Haaland", &["F"]);
        let r = reconcile(&[f], &[g], &[standalone(9, "a.jpg", Some(TeamSide::Away), None)], &m, None);
        assert_eq!(r.numbers[0].resolved_player_name.as_deref(), Some("Kelly Smith"));
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Suggested);
    }

    // "Rejected claims stay rejected across re-resolution"
    #[test]
    fn rejected_is_sticky() {
        let m = two_team_match();
        let det = standalone(9, "a.jpg", Some(TeamSide::Home), Some(NumberClaimState::Rejected));
        let r = reconcile(&[], &[], &[det], &m, None);
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Rejected);
    }

    // "Confirmed claim drops back to suggested when its resolved name changes (side flip)"
    #[test]
    fn confirmed_resets_on_name_change() {
        let m = two_team_match();
        let mut det = standalone(9, "a.jpg", Some(TeamSide::Away), Some(NumberClaimState::Confirmed));
        det.resolved_player_name = Some("Erling Haaland".into());
        let r = reconcile(&[], &[], &[det], &m, None);
        assert_eq!(r.numbers[0].resolved_player_name.as_deref(), Some("Kelly Smith"));
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Suggested);
    }

    // "Face-attached numbers are promoted to first-class claims"
    #[test]
    fn face_attached_numbers_become_claims() {
        let m = two_team_match();
        let mut f = face("F", "a.jpg", None);
        f.jersey.jersey_number = Some(9);
        f.jersey.number_confidence = Some(0.8);
        f.jersey.jersey_color_rgb = Some(rgb(0.5, 0.7, 0.95));
        let r = reconcile(&[f], &[], &[], &m, Some(TeamSide::Home));
        assert_eq!(r.numbers.len(), 1);
        assert_eq!(r.numbers[0].associated_face_id.as_deref(), Some("F"));
        assert_eq!(r.numbers[0].resolved_player_name.as_deref(), Some("Erling Haaland"));
    }

    // "Event mode resolves a bib directly from the single startlist, never ambiguous"
    #[test]
    fn event_mode_resolves_bib() {
        let startlist = team("Oslo Marathon", (0.0, 0.0, 0.0), &[(21, "Jakob Ingebrigtsen")]);
        let mut m = MatchRoster::new(std::path::Path::new("/tmp"));
        m.home_team_id = Some(startlist.id.clone());
        m.home_team_snapshot = Some(startlist);
        m.mode = Some(MatchMode::Event);
        m.cluster_mapping_confirmed = true;
        assert!(m.is_ready());
        let r = reconcile(&[], &[], &[standalone(21, "a.jpg", None, None)], &m, None);
        assert_eq!(r.numbers[0].resolved_player_name.as_deref(), Some("Jakob Ingebrigtsen"));
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Suggested);
        assert!(r.ambiguous.is_empty());
        let matches = roster_matches(&m, 21, &plain_name);
        assert_eq!(matches[0].team_name, "Oslo Marathon");
        assert_eq!(matches[0].side, None);
    }

    // "One team configured (no away) still resolves its own numbers; isReady is true"
    #[test]
    fn single_team_resolves() {
        let home = team("Landslaget", (0.85, 0.84, 0.87), &[(10, "Martin Ødegaard")]);
        let mut m = MatchRoster::new(std::path::Path::new("/tmp"));
        m.home_team_id = Some(home.id.clone());
        m.home_team_snapshot = Some(home);
        assert!(m.is_ready() && !m.has_both_teams());
        let r = reconcile(&[], &[], &[standalone(10, "a.jpg", None, None)], &m, None);
        assert_eq!(r.numbers[0].resolved_player_name.as_deref(), Some("Martin Ødegaard"));
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Suggested);
    }

    // AddJerseyNumbersTests.numberDraggedOntoAPersonKeepsThatName
    #[test]
    fn number_dragged_onto_a_person_keeps_that_name() {
        let mut f = face("F", "a.jpg", Some("G"));
        f.face_rect = VisionRect::new(0.4, 0.6, 0.1, 0.1);
        let g = group("G", "Nora", &["F"]);
        let mut dragged = standalone(1, "a.jpg", None, Some(NumberClaimState::Confirmed));
        dragged.associated_face_id = Some("F".into());
        dragged.resolved_player_name = Some("Nora".into());
        let home = team("Home", (1.0, 0.0, 0.0), &[(11, "Nora")]);
        let mut m = MatchRoster::new(std::path::Path::new("/tmp"));
        m.home_team_snapshot = Some(home);
        let r = reconcile(&[f], &[g], &[dragged], &m, None);
        assert_eq!(r.numbers[0].effective_claim_state(), NumberClaimState::Confirmed);
        assert_eq!(r.numbers[0].resolved_player_name.as_deref(), Some("Nora"));
    }

    #[test]
    fn ambiguous_without_side_and_roster_helpers() {
        let m = two_team_match();
        let r = reconcile(&[], &[], &[standalone(9, "a.jpg", None, None)], &m, None);
        assert_eq!(r.ambiguous.len(), 1);
        assert_eq!(r.numbers[0].resolved_player_name, None);
        let matches = roster_matches(&m, 9, &plain_name);
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[1].id(), "away-9-Kelly Smith");
        let mut det = standalone(9, "a.jpg", Some(TeamSide::Home), None);
        assert_eq!(other_team_match(&m, &det, &plain_name).unwrap().player_name, "Kelly Smith");
        det.team_side = None;
        assert!(other_team_match(&m, &det, &plain_name).is_none(), "side undecided");
        assert_eq!(roster_name(&m, 9, Some(TeamSide::Away), &plain_name).as_deref(), Some("Kelly Smith"));
        assert_eq!(roster_name(&m, 9, None, &plain_name), None);
    }

    #[test]
    fn folder_resolution_clusters_colours_and_promotes_faces() {
        let m = two_team_match(); // home red, away white
        let mut data = FolderJerseyData::empty(std::path::Path::new("/tmp"));
        let mut f = face("F", "a.jpg", None);
        f.jersey.jersey_number = Some(9);
        f.jersey.jersey_color_rgb = Some(rgb(0.95, 0.95, 0.95));
        data.faces.push(f);
        let mut d = standalone(9, "b.jpg", None, None);
        d.jersey_color_rgb = Some(rgb(0.8, 0.12, 0.1));
        data.number_detections.push(d);
        let ambiguous = run_sports_resolution(&mut data, &m, &plain_name).unwrap();
        assert!(ambiguous.is_empty());
        assert_eq!(data.faces[0].jersey.team_side, Some(TeamSide::Away));
        assert_eq!(data.number_detections.len(), 2);
        assert_eq!(data.number_detections[0].resolved_player_name.as_deref(), Some("Erling Haaland"));
        let promoted = &data.number_detections[1];
        assert_eq!(promoted.resolved_player_name.as_deref(), Some("Kelly Smith"));
        assert_eq!(promoted.image_url, "file:///tmp/a.jpg");
        assert_eq!(promoted.associated_face_id.as_deref(), Some("F"));
    }

    #[test]
    fn display_name_prefers_known_person() {
        let mut p = TeamMember::player("7", "Roster Name");
        assert_eq!(display_name(&p, &|_| Some("Known".into())), "Roster Name");
        p.known_person_id = Some("K".into());
        assert_eq!(display_name(&p, &|id| (id == "K").then(|| "Known".into())), "Known");
        assert_eq!(display_name(&p, &|_| Some(String::new())), "Roster Name");
    }
}

#[cfg(test)]
mod real_data_tests {
    use super::*;

    /// Re-runs resolution on COPIES of a real SwiftUI folder's `face_data.json` and
    /// `match_roster.json` (in the same directory) and reports disagreements:
    /// `APA_SWIFT_FACE_DATA_SAMPLE=/tmp/copy/face_data.json cargo test real_swift_resolution -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_swift_resolution_agrees() {
        let Ok(sample) = std::env::var("APA_SWIFT_FACE_DATA_SAMPLE") else { return };
        let dir = std::path::Path::new(&sample).parent().unwrap();
        let bytes = std::fs::read(&sample).unwrap();
        let root: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let roster: MatchRoster =
            serde_json::from_slice(&std::fs::read(dir.join("match_roster.json")).unwrap()).unwrap();
        let folder = crate::swift_url::path_from_file_url(root["folderURL"].as_str().unwrap()).unwrap();
        let db = crate::face_data_store::decode(&bytes, &folder).unwrap();
        let mut data = crate::jersey_data::from_face_database(&folder, &db);
        let before = data.number_detections.clone();
        let ambiguous = run_sports_resolution(&mut data, &roster, &|p| p.name.clone()).unwrap();
        let mut disagreements = 0;
        for (a, b) in before.iter().zip(&data.number_detections) {
            if a.resolved_player_name != b.resolved_player_name || a.claim_state != b.claim_state || a.team_side != b.team_side {
                disagreements += 1;
                eprintln!(
                    "#{} {:?}/{:?}/{:?} -> {:?}/{:?}/{:?}",
                    a.number, a.team_side, a.resolved_player_name, a.claim_state, b.team_side, b.resolved_player_name, b.claim_state
                );
            }
        }
        eprintln!(
            "{} stored claims, {} after, {} ambiguous, {} disagreements",
            before.len(),
            data.number_detections.len(),
            ambiguous.len(),
            disagreements
        );
        assert_eq!(before.len(), data.number_detections.len(), "every face number is already a claim");
        assert_eq!(disagreements, 0);
    }
}
