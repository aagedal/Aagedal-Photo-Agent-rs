//! Port of SwiftUI `KnownPeopleGroupMatcher` (group matching + plan) and
//! `KnownPeopleGalleryCurator` (enrollment selection + gallery outliers).
//!
//! Known People only **labels** groups; it never merges them. When several groups match one
//! person, only the best confident one is named automatically; the rest become review
//! suggestions.

use crate::face_clustering::dot;
use crate::face_id::{FaceId, GroupId, PersonId};
use crate::known_people::KnownPerson;
use std::collections::{BTreeMap, HashMap, HashSet};

pub mod defaults {
    /// Maximum distance to auto-assign a group to a known person.
    pub const MATCH_THRESHOLD: f32 = 0.68;
    /// Minimum confidence (`1 - distance`) to auto-apply a match (`knownPeopleMinConfidence`).
    pub const MIN_CONFIDENCE: f32 = 0.32;
    /// Required confidence gap between best and second-best person.
    pub const MIN_CONFIDENCE_GAP: f32 = 0.04;
    /// Groups up to this distance are offered as review suggestions.
    pub const SUGGESTION_THRESHOLD: f32 = 0.74;
    /// Runner-ups within this distance of the best are offered as other answers.
    pub const ALTERNATIVE_MARGIN: f32 = 0.06;
    /// Most photos one "Add to Known People" adds.
    pub const MAX_NEW_EXAMPLES_PER_ADD: usize = 12;
    /// Gallery photo flagged as possibly someone else from this average distance.
    pub const GALLERY_OUTLIER_DISTANCE: f32 = 0.62;
    /// Faces stored as "not this person" per rejected group.
    #[allow(dead_code)] // review queue ("No" to a suggestion / automatic name)
    pub const NEGATIVES_PER_GROUP_REJECTION: usize = 3;
    /// SwiftUI defaults key holding the minimum confidence (Double).
    pub const MIN_CONFIDENCE_KEY: &str = "knownPeopleMinConfidence";
}

pub const MAX_SAMPLED_FACES: usize = 7;
pub const GALLERY_NEIGHBORS: usize = 3;
pub const MAX_ALTERNATIVES: usize = 2;

/// `KnownPeopleService.MatchPolicy`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchPolicy {
    pub threshold: f32,
    pub min_confidence: f32,
    pub min_confidence_gap: f32,
}

impl Default for MatchPolicy {
    fn default() -> Self {
        Self {
            threshold: defaults::MATCH_THRESHOLD,
            min_confidence: defaults::MIN_CONFIDENCE,
            min_confidence_gap: defaults::MIN_CONFIDENCE_GAP,
        }
    }
}

impl MatchPolicy {
    /// `currentAutoMatchPolicy()`: the min confidence comes from the shared defaults.
    pub fn current() -> Self {
        let min_confidence = crate::swift_defaults::shared()
            .float(defaults::MIN_CONFIDENCE_KEY)
            .map(|v| v as f32)
            .unwrap_or(defaults::MIN_CONFIDENCE);
        Self {
            min_confidence,
            ..Self::default()
        }
    }
}

/// One known person with comparable gallery and negative vectors.
#[derive(Debug, Clone)]
pub struct MatchPerson {
    pub id: PersonId,
    pub name: String,
    pub vectors: Vec<Vec<f32>>,
    pub negative_vectors: Vec<Vec<f32>>,
}

impl MatchPerson {
    pub fn from_known(p: &KnownPerson) -> Self {
        Self {
            id: p.id,
            name: p.name.clone(),
            vectors: p.comparable_vectors(),
            negative_vectors: p.comparable_negative_vectors(),
        }
    }
}

/// One group to match; `face_vectors` should already be its best faces.
#[derive(Debug, Clone)]
pub struct MatchGroup {
    pub id: GroupId,
    pub face_vectors: Vec<Vec<f32>>,
    pub rejected_person_ids: HashSet<PersonId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alternative {
    pub person_id: PersonId,
    pub person_name: String,
    pub distance: f32,
    pub agreeing_face_count: usize,
}

impl Alternative {
    pub fn confidence(&self) -> f32 {
        (1.0 - self.distance).max(0.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupMatch {
    pub group_id: GroupId,
    pub person_id: PersonId,
    pub person_name: String,
    pub distance: f32,
    pub sampled_face_count: usize,
    pub agreeing_face_count: usize,
    pub vetoed_face_count: usize,
    pub is_confident: bool,
    pub alternatives: Vec<Alternative>,
}

impl GroupMatch {
    pub fn confidence(&self) -> f32 {
        (1.0 - self.distance).max(0.0)
    }
}

/// `KnownPersonSuggestion.Alternative`.
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestionAlternative {
    pub person_id: PersonId,
    pub person_name: String,
    pub confidence: f32,
    pub target_group_id: Option<GroupId>,
}

/// `KnownPersonSuggestion`: "Is this <name>?" for a group.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownPersonSuggestion {
    pub group_id: GroupId,
    pub person_id: PersonId,
    pub person_name: String,
    pub confidence: f32,
    pub sampled_face_count: usize,
    pub matched_face_count: usize,
    /// The group that already carries this person (accepting merges into it).
    pub target_group_id: Option<GroupId>,
    pub alternatives: Vec<SuggestionAlternative>,
}

impl KnownPersonSuggestion {
    #[allow(dead_code)] // review queue identity
    pub fn id(&self) -> String {
        format!("{}-{}", self.group_id, self.person_id)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchPlan {
    /// Groups to name now; at most one per person.
    pub auto_names: Vec<GroupMatch>,
    pub suggestions: Vec<KnownPersonSuggestion>,
}

/// Mean distance from `query` to its 3 closest gallery vectors.
pub fn neighbor_distance(query: &[f32], gallery: &[Vec<f32>]) -> Option<f32> {
    let mut closest: Vec<f32> = Vec::with_capacity(GALLERY_NEIGHBORS + 1);
    for v in gallery.iter().filter(|v| v.len() == query.len()) {
        let d = (1.0 - dot(query, v)).clamp(0.0, 2.0);
        if closest.len() < GALLERY_NEIGHBORS {
            closest.push(d);
            closest.sort_by(f32::total_cmp);
        } else if let Some(last) = closest.last()
            && d < *last
        {
            let n = closest.len();
            closest[n - 1] = d;
            closest.sort_by(f32::total_cmp);
        }
    }
    (!closest.is_empty()).then(|| closest.iter().sum::<f32>() / closest.len() as f32)
}

pub fn nearest_distance(query: &[f32], vectors: &[Vec<f32>]) -> Option<f32> {
    vectors
        .iter()
        .filter(|v| v.len() == query.len())
        .map(|v| (1.0 - dot(query, v)).clamp(0.0, 2.0))
        .min_by(f32::total_cmp)
}

pub fn median(values: &[f32]) -> f32 {
    let mut s = values.to_vec();
    s.sort_by(f32::total_cmp);
    let mid = s.len() / 2;
    if s.len() % 2 == 0 {
        (s[mid - 1] + s[mid]) / 2.0
    } else {
        s[mid]
    }
}

/// `KnownPeopleGroupMatcher.bestMatches`.
pub fn best_matches(groups: &[MatchGroup], people: &[MatchPerson], policy: MatchPolicy) -> HashMap<GroupId, GroupMatch> {
    best_matches_with(groups, people, policy, defaults::SUGGESTION_THRESHOLD, defaults::ALTERNATIVE_MARGIN)
}

pub fn best_matches_with(
    groups: &[MatchGroup],
    people: &[MatchPerson],
    policy: MatchPolicy,
    suggestion_threshold: f32,
    alternative_margin: f32,
) -> HashMap<GroupId, GroupMatch> {
    let people: Vec<&MatchPerson> = people.iter().filter(|p| !p.vectors.is_empty()).collect();
    let mut results = HashMap::new();
    if people.is_empty() {
        return results;
    }
    for group in groups {
        let faces: Vec<&Vec<f32>> = group
            .face_vectors
            .iter()
            .filter(|v| !v.is_empty())
            .take(MAX_SAMPLED_FACES)
            .collect();
        if faces.is_empty() {
            continue;
        }
        let mut scored: Vec<(&MatchPerson, f32, usize, usize)> = Vec::new();
        for person in &people {
            if group.rejected_person_ids.contains(&person.id) {
                continue;
            }
            let mut per_face = Vec::new();
            let mut vetoed = 0usize;
            for face in &faces {
                let Some(d) = neighbor_distance(face, &person.vectors) else {
                    continue;
                };
                per_face.push(d);
                if let (Some(neg), Some(gal)) = (
                    nearest_distance(face, &person.negative_vectors),
                    nearest_distance(face, &person.vectors),
                ) && neg <= gal
                {
                    vetoed += 1;
                }
            }
            if per_face.is_empty() || vetoed * 2 > per_face.len() {
                continue;
            }
            let distance = median(&per_face);
            if distance >= suggestion_threshold {
                continue;
            }
            let agreeing = per_face.iter().filter(|d| **d < policy.threshold).count();
            scored.push((person, distance, agreeing, vetoed));
        }
        scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.name.cmp(&b.0.name)));
        let Some(best) = scored.first() else { continue };
        let sampled = faces.len();
        let confidence = (1.0 - best.1).max(0.0);
        let majority = best.2 * 2 > sampled;
        let clear_of_runner_up = scored
            .get(1)
            .is_none_or(|r| (1.0 - best.1) - (1.0 - r.1) >= policy.min_confidence_gap);
        let confident = best.1 < policy.threshold
            && confidence >= policy.min_confidence
            && majority
            && clear_of_runner_up
            && best.3 == 0;
        let alternatives = scored
            .iter()
            .skip(1)
            .take_while(|r| r.1 - best.1 <= alternative_margin)
            .take(MAX_ALTERNATIVES)
            .map(|r| Alternative {
                person_id: r.0.id,
                person_name: r.0.name.clone(),
                distance: r.1,
                agreeing_face_count: r.2,
            })
            .collect();
        results.insert(
            group.id,
            GroupMatch {
                group_id: group.id,
                person_id: best.0.id,
                person_name: best.0.name.clone(),
                distance: best.1,
                sampled_face_count: sampled,
                agreeing_face_count: best.2,
                vetoed_face_count: best.3,
                is_confident: confident,
                alternatives,
            },
        );
    }
    results
}

/// `KnownPeopleGroupMatcher.preferring`: puts the folder's own people (the match's team
/// sheets, the mission's people) ahead of everyone else in Known People. When a group's best
/// match is someone else and one of them is a close runner-up, the group is asked about them
/// first, with the best match kept as the first runner-up. Such a group is never named on its
/// own: the face alone said otherwise.
pub fn preferring(
    matches: &HashMap<GroupId, GroupMatch>,
    is_prioritized: &dyn Fn(PersonId, &str) -> bool,
) -> HashMap<GroupId, GroupMatch> {
    matches
        .iter()
        .map(|(id, m)| {
            let preferred = (!is_prioritized(m.person_id, &m.person_name))
                .then(|| m.alternatives.iter().find(|a| is_prioritized(a.person_id, &a.person_name)))
                .flatten();
            let Some(preferred) = preferred else {
                return (*id, m.clone());
            };
            let demoted = Alternative {
                person_id: m.person_id,
                person_name: m.person_name.clone(),
                distance: m.distance,
                agreeing_face_count: m.agreeing_face_count,
            };
            let mut alternatives = vec![demoted];
            alternatives.extend(m.alternatives.iter().filter(|a| a.person_id != preferred.person_id).cloned());
            let promoted = GroupMatch {
                group_id: m.group_id,
                person_id: preferred.person_id,
                person_name: preferred.person_name.clone(),
                distance: preferred.distance,
                sampled_face_count: m.sampled_face_count,
                agreeing_face_count: preferred.agreeing_face_count,
                vetoed_face_count: m.vetoed_face_count,
                is_confident: false,
                alternatives,
            };
            (*id, promoted)
        })
        .collect()
}

/// `KnownPeopleGroupMatcher.plan`.
#[allow(dead_code)] // SwiftUI's default `isPrioritized`; the tests
pub fn plan(matches: &HashMap<GroupId, GroupMatch>, existing_group_by_person: &HashMap<PersonId, GroupId>) -> MatchPlan {
    plan_prioritizing(matches, existing_group_by_person, &|_, _| false)
}

/// `KnownPeopleGroupMatcher.plan(…, isPrioritized:)`: the folder's own people's questions
/// come first.
pub fn plan_prioritizing(
    matches: &HashMap<GroupId, GroupMatch>,
    existing_group_by_person: &HashMap<PersonId, GroupId>,
    is_prioritized: &dyn Fn(PersonId, &str) -> bool,
) -> MatchPlan {
    let mut by_person: BTreeMap<PersonId, Vec<&GroupMatch>> = BTreeMap::new();
    for m in matches.values() {
        by_person.entry(m.person_id).or_default().push(m);
    }
    for list in by_person.values_mut() {
        list.sort_by(|a, b| a.distance.total_cmp(&b.distance).then_with(|| a.group_id.cmp(&b.group_id)));
    }
    let mut out = MatchPlan::default();
    let mut target_by_person = existing_group_by_person.clone();
    let mut auto_named: HashSet<GroupId> = HashSet::new();
    for (person, list) in &by_person {
        if target_by_person.contains_key(person) {
            continue;
        }
        if let Some(m) = list.iter().find(|m| m.is_confident) {
            out.auto_names.push((*m).clone());
            target_by_person.insert(*person, m.group_id);
            auto_named.insert(m.group_id);
        }
    }
    for (person, list) in &by_person {
        for m in list {
            if auto_named.contains(&m.group_id) {
                continue;
            }
            out.suggestions.push(KnownPersonSuggestion {
                group_id: m.group_id,
                person_id: m.person_id,
                person_name: m.person_name.clone(),
                confidence: m.confidence(),
                sampled_face_count: m.sampled_face_count,
                matched_face_count: m.agreeing_face_count,
                target_group_id: target_by_person.get(person).copied(),
                alternatives: m
                    .alternatives
                    .iter()
                    .map(|a| SuggestionAlternative {
                        person_id: a.person_id,
                        person_name: a.person_name.clone(),
                        confidence: a.confidence(),
                        target_group_id: target_by_person.get(&a.person_id).copied(),
                    })
                    .collect(),
            });
        }
    }
    let prioritized_people: HashSet<PersonId> = out
        .suggestions
        .iter()
        .filter(|s| is_prioritized(s.person_id, &s.person_name))
        .map(|s| s.person_id)
        .collect();
    out.suggestions.sort_by(|a, b| {
        let (a_first, b_first) = (prioritized_people.contains(&a.person_id), prioritized_people.contains(&b.person_id));
        b_first.cmp(&a_first).then(b.confidence.total_cmp(&a.confidence))
    });
    out
}

// ── Gallery curator ─────────────────────────────────────────────────────────────────────────

/// `KnownPeopleGalleryCurator.Candidate`.
#[derive(Debug, Clone)]
pub struct CuratorCandidate {
    pub id: FaceId,
    pub vector: Vec<f32>,
    pub quality: f32,
    pub is_confirmed: bool,
    pub is_doubtful: bool,
}

fn vector_sum(vectors: &[&[f32]]) -> Vec<f32> {
    let Some(first) = vectors.first() else {
        return Vec::new();
    };
    let dim = first.len();
    let mut sum = first.to_vec();
    for v in vectors.iter().skip(1).filter(|v| v.len() == dim) {
        for (s, x) in sum.iter_mut().zip(v.iter()) {
            *s += x;
        }
    }
    sum
}

/// Swift's `max(by:)` keeps the first of equal maxima (Rust's `max_by` keeps the last).
fn first_max_index(items: &[&CuratorCandidate]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, c) in items.iter().enumerate() {
        if best.is_none_or(|b| items[b].quality < c.quality) {
            best = Some(i);
        }
    }
    best
}

fn first_max_by_quality<'a>(items: &[&'a CuratorCandidate]) -> Option<&'a CuratorCandidate> {
    first_max_index(items).map(|i| items[i])
}

/// `selectForEnrollment`: drop doubtful and outlier faces (unless confirmed), then keep at most
/// `max_new`, preferring faces that differ most from the gallery and from each other.
/// Never empty when `candidates` isn't.
pub fn select_for_enrollment(
    candidates: &[CuratorCandidate],
    existing: &[Vec<f32>],
    max_new: usize,
    outlier_distance: f32,
) -> Vec<FaceId> {
    let usable: Vec<&CuratorCandidate> = candidates.iter().filter(|c| !c.vector.is_empty()).collect();
    if usable.is_empty() || max_new == 0 {
        return Vec::new();
    }
    let mut kept: Vec<&CuratorCandidate> = usable.iter().copied().filter(|c| c.is_confirmed || !c.is_doubtful).collect();
    if kept.len() >= 3 {
        let vectors: Vec<&[f32]> = kept.iter().map(|c| c.vector.as_slice()).collect();
        let sum = vector_sum(&vectors);
        let others = (kept.len() - 1) as f32;
        kept.retain(|c| {
            if c.is_confirmed {
                return true;
            }
            let own = dot(&c.vector, &c.vector);
            let avg = 1.0 - (dot(&c.vector, &sum) - own) / others;
            avg < outlier_distance
        });
    }
    if kept.is_empty()
        && let Some(best) = first_max_by_quality(&usable)
    {
        kept = vec![best];
    }
    if kept.len() <= max_new {
        let mut sorted = kept;
        sorted.sort_by(|a, b| b.quality.total_cmp(&a.quality));
        return sorted.iter().map(|c| c.id).collect();
    }
    let mut selected: Vec<Vec<f32>> = existing.to_vec();
    let mut remaining = kept;
    let mut chosen = Vec::new();
    if selected.is_empty()
        && let Some(seed_index) = first_max_index(&remaining)
    {
        let seed = remaining.remove(seed_index);
        chosen.push(seed.id);
        selected.push(seed.vector.clone());
    }
    let mut nearest: Vec<f32> = remaining
        .iter()
        .map(|c| {
            selected
                .iter()
                .map(|s| 1.0 - dot(&c.vector, s))
                .min_by(f32::total_cmp)
                .unwrap_or(2.0)
        })
        .collect();
    while chosen.len() < max_new && !remaining.is_empty() {
        let mut best_index = 0;
        let mut best_score = f32::NEG_INFINITY;
        for (i, c) in remaining.iter().enumerate() {
            let score = nearest[i] * (0.5 + c.quality.clamp(0.0, 1.0));
            if score > best_score {
                best_score = score;
                best_index = i;
            }
        }
        let pick = remaining.remove(best_index);
        nearest.remove(best_index);
        chosen.push(pick.id);
        for (i, c) in remaining.iter().enumerate() {
            nearest[i] = nearest[i].min(1.0 - dot(&c.vector, &pick.vector));
        }
    }
    chosen
}

/// `outlierEmbeddingIDs`: gallery photos whose average distance to the rest of the comparable
/// gallery is at least `threshold` (needs ≥ 4 comparable photos).
pub fn outlier_embedding_ids(person: &KnownPerson, threshold: f32) -> HashSet<FaceId> {
    let examples: Vec<(FaceId, Vec<f32>)> = person
        .embeddings
        .iter()
        .filter(|e| e.is_comparable())
        .filter_map(|e| e.vector().filter(|v| !v.is_empty()).map(|v| (e.id, v)))
        .collect();
    let dimension = examples.first().map_or(0, |e| e.1.len());
    let comparable: Vec<&(FaceId, Vec<f32>)> = examples.iter().filter(|e| e.1.len() == dimension).collect();
    if comparable.len() < 4 {
        return HashSet::new();
    }
    let vectors: Vec<&[f32]> = comparable.iter().map(|e| e.1.as_slice()).collect();
    let sum = vector_sum(&vectors);
    let others = (comparable.len() - 1) as f32;
    comparable
        .iter()
        .filter(|(_, v)| 1.0 - (dot(v, &sum) - dot(v, v)) / others >= threshold)
        .map(|(id, _)| *id)
        .collect()
}

#[cfg(test)]
mod tests {
    //! Port of SwiftUI `KnownPeopleGroupMatcherTests` and `KnownPeopleGalleryCuratorTests`.
    use super::*;
    use crate::known_people::PersonEmbedding;

    fn unit(deg: f32) -> Vec<f32> {
        let r = deg.to_radians();
        vec![r.cos(), r.sin(), 0.0]
    }

    fn person(name: &str, degs: &[f32]) -> MatchPerson {
        MatchPerson {
            id: FaceId::new(),
            name: name.into(),
            vectors: degs.iter().map(|d| unit(*d)).collect(),
            negative_vectors: Vec::new(),
        }
    }

    fn group(degs: &[f32]) -> MatchGroup {
        MatchGroup {
            id: FaceId::new(),
            face_vectors: degs.iter().map(|d| unit(*d)).collect(),
            rejected_person_ids: HashSet::new(),
        }
    }

    #[test]
    fn team_sheet_players_are_asked_about_first() {
        // SwiftUI FaceMatchDoubtTests.teamSheetPlayersAreAskedAboutFirst (PR #183).
        let (martin, nora, silje) = (FaceId::new(), FaceId::new(), FaceId::new());
        let (unsure, other, confident) = (FaceId::new(), FaceId::new(), FaceId::new());
        let m = |group, person, name: &str, distance, agreeing, is_confident, alternatives| GroupMatch {
            group_id: group,
            person_id: person,
            person_name: name.into(),
            distance,
            sampled_face_count: 3,
            agreeing_face_count: agreeing,
            vetoed_face_count: 0,
            is_confident,
            alternatives,
        };
        // Closest to Martin, but Nora (on the team sheet) is a close runner-up.
        let unsure_match = m(unsure, martin, "Martin", 0.40, 3, true, vec![Alternative {
            person_id: nora,
            person_name: "Nora".into(),
            distance: 0.43,
            agreeing_face_count: 2,
        }]);
        let other_match = m(other, martin, "Martin", 0.30, 3, false, vec![]);
        let silje_match = m(confident, silje, "Silje", 0.5, 2, false, vec![]);
        let on_sheet = move |id: PersonId, name: &str| id == silje || name == "Nora";
        let matches: HashMap<GroupId, GroupMatch> =
            [(unsure, unsure_match), (other, other_match.clone()), (confident, silje_match)].into_iter().collect();
        let preferred = preferring(&matches, &on_sheet);
        let promoted = &preferred[&unsure];
        assert_eq!(promoted.person_id, nora);
        assert_eq!(promoted.agreeing_face_count, 2);
        assert!(!promoted.is_confident);
        assert_eq!(promoted.alternatives.iter().map(|a| a.person_name.as_str()).collect::<Vec<_>>(), ["Martin"]);
        assert_eq!(preferred[&other], other_match);

        let plan = plan_prioritizing(&preferred, &HashMap::new(), &on_sheet);
        assert!(plan.auto_names.is_empty());
        // Team-sheet people first, though Martin's other group is the closest match.
        assert_eq!(
            plan.suggestions.iter().map(|s| s.person_name.as_str()).collect::<Vec<_>>(),
            ["Nora", "Silje", "Martin"]
        );
    }

    #[test]
    fn confident_match_needs_majority_gap_and_threshold() {
        let ola = person("Ola", &[0.0, 2.0, 4.0]);
        let g = group(&[1.0, 3.0, 2.0]);
        let m = best_matches(&[g.clone()], &[ola.clone()], MatchPolicy::default());
        let m = &m[&g.id];
        assert!(m.is_confident);
        assert_eq!(m.sampled_face_count, 3);
        assert_eq!(m.agreeing_face_count, 3);

        // A runner-up within the confidence gap blocks auto-naming but is offered as alternative.
        let twin = person("Twin", &[1.0, 3.0, 5.0]);
        let m = best_matches(&[g.clone()], &[ola, twin], MatchPolicy::default());
        let m = &m[&g.id];
        assert!(!m.is_confident);
        assert_eq!(m.alternatives.len(), 1);
    }

    #[test]
    fn rejected_people_and_vetoes_are_respected() {
        let mut ola = person("Ola", &[0.0, 2.0]);
        let mut g = group(&[1.0, 1.5, 2.5]);
        g.rejected_person_ids.insert(ola.id);
        assert!(best_matches(&[g.clone()], &[ola.clone()], MatchPolicy::default()).is_empty());
        g.rejected_person_ids.clear();
        // Negatives closer than the gallery for most faces: person not offered at all.
        ola.negative_vectors = vec![unit(1.2), unit(1.6), unit(2.4)];
        assert!(best_matches(&[g.clone()], &[ola.clone()], MatchPolicy::default()).is_empty());
        // One vetoed face out of three: only a suggestion.
        ola.negative_vectors = vec![unit(0.9)];
        let m = best_matches(&[g.clone()], &[ola], MatchPolicy::default());
        assert_eq!(m[&g.id].vetoed_face_count, 1);
        assert!(!m[&g.id].is_confident);
    }

    #[test]
    fn far_groups_are_not_suggested() {
        let ola = person("Ola", &[0.0]);
        let g = group(&[80.0]); // distance ≈ 0.83 > 0.74
        assert!(best_matches(&[g], &[ola], MatchPolicy::default()).is_empty());
    }

    #[test]
    fn plan_names_only_the_best_group_per_person() {
        let ola = person("Ola", &[0.0, 1.0, 2.0]);
        let g1 = group(&[1.0, 1.5]);
        let g2 = group(&[10.0, 12.0]);
        let matches = best_matches(&[g1.clone(), g2.clone()], &[ola.clone()], MatchPolicy::default());
        assert!(matches[&g1.id].is_confident && matches[&g2.id].is_confident);
        let p = plan(&matches, &HashMap::new());
        assert_eq!(p.auto_names.len(), 1);
        assert_eq!(p.auto_names[0].group_id, g1.id);
        assert_eq!(p.suggestions.len(), 1);
        assert_eq!(p.suggestions[0].group_id, g2.id);
        assert_eq!(p.suggestions[0].target_group_id, Some(g1.id));

        // The folder already has Ola's group: nothing is auto-named, both point at it.
        let existing = FaceId::new();
        let p = plan(&matches, &HashMap::from([(ola.id, existing)]));
        assert!(p.auto_names.is_empty());
        assert_eq!(p.suggestions.len(), 2);
        assert!(p.suggestions.iter().all(|s| s.target_group_id == Some(existing)));
    }

    fn cand(deg: f32, q: f32) -> CuratorCandidate {
        CuratorCandidate {
            id: FaceId::new(),
            vector: unit(deg),
            quality: q,
            is_confirmed: false,
            is_doubtful: false,
        }
    }

    #[test]
    fn curator_drops_doubtful_and_outliers_and_caps_diversely() {
        let mut doubtful = cand(1.0, 0.9);
        doubtful.is_doubtful = true;
        let outlier = cand(90.0, 0.9);
        let mut picks = vec![cand(0.0, 0.5), cand(2.0, 0.6), cand(4.0, 0.7), doubtful.clone(), outlier.clone()];
        let chosen = select_for_enrollment(&picks, &[], 12, 0.60);
        assert!(!chosen.contains(&doubtful.id));
        assert!(!chosen.contains(&outlier.id));
        assert_eq!(chosen.len(), 3);
        // Confirmed faces are kept even when doubtful.
        picks[3].is_confirmed = true;
        assert!(select_for_enrollment(&picks, &[], 12, 0.60).contains(&doubtful.id));

        // Cap: at most `max_new`, spread out.
        let many: Vec<CuratorCandidate> = (0..20).map(|i| cand(i as f32 * 1.5, 0.8)).collect();
        let chosen = select_for_enrollment(&many, &[], 5, 0.60);
        assert_eq!(chosen.len(), 5);
        assert!(chosen.contains(&many[0].id) || chosen.contains(&many[19].id));

        // Everything left out: the best-quality face is kept.
        let mut lone = cand(0.0, 0.3);
        lone.is_doubtful = true;
        let mut better = cand(1.0, 0.9);
        better.is_doubtful = true;
        assert_eq!(select_for_enrollment(&[lone, better.clone()], &[], 12, 0.6), vec![better.id]);
    }

    #[test]
    fn gallery_outliers_need_four_comparable_samples() {
        let mut p = KnownPerson::new("Ola");
        let mk = |deg: f32| PersonEmbedding {
            id: FaceId::new(),
            feature_print_data: crate::swift_codec::fem2_encode(&unit(deg)),
            source_description: None,
            added_at: 0.0,
            recognition_mode: None,
            provenance: None,
            extra: Default::default(),
        };
        p.embeddings = vec![mk(0.0), mk(2.0), mk(90.0)];
        assert!(outlier_embedding_ids(&p, 0.62).is_empty());
        p.embeddings.push(mk(4.0));
        let out = outlier_embedding_ids(&p, 0.62);
        assert_eq!(out.len(), 1);
        assert!(out.contains(&p.embeddings[2].id));
    }
}
