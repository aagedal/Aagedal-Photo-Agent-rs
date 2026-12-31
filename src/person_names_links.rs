//! Links Known People and team players to Person Names entries by name, with the category a
//! person was last found in as the tiebreaker (SwiftUI `PersonNamesLinkResolver.swift` @
//! 8fce56c6). Nothing is ever written into the Person Names text file; what a link needs to
//! remember lives in `PersonNamesLinkNote` on the Known Person.
//!
//! Wave-2 adapters feed this module plain values: a Known Person gives its name, optional title
//! and stored note (`resolve_known_person`); a team player or staff member gives its name and
//! the team name (`resolve_team_member`). The resolver is built once per Person Names revision
//! (`StructuredListsState::person_names_revision`).

use crate::structured_import::{StructuredKeywordNode, sanitized_structured_title};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Where a Known Person was found in Person Names last time. Stored in the Known Person's JSON
/// with SwiftUI's key names (`name`, `path`, `nameWasShared`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PersonNamesLinkNote {
    /// The entry name matched last time.
    pub name: String,
    /// Names of the categories above that entry, outermost first.
    pub path: Vec<String>,
    /// Whether another entry had the same name when the link was last confirmed.
    #[serde(rename = "nameWasShared")]
    pub name_was_shared: bool,
}

/// One Person Names entry (a person, never a category) as the resolver sees it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PersonNamesEntry {
    pub name: String,
    pub synonyms: Vec<String>,
    pub title: Option<String>,
    /// Names of the categories above the entry, outermost first.
    pub path: Vec<String>,
    /// Position in tree order, so ties keep the order of the file.
    pub order: usize,
}

impl PersonNamesEntry {
    /// e.g. "Sport › Fotball › Brann".
    pub fn path_label(&self) -> String {
        self.path.join(" › ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonNamesLinkStatus {
    /// Found by name, unambiguously.
    Linked(PersonNamesEntry),
    /// Found only as a `{synonym}` of the entry; the app offers to rename the person.
    LinkedViaSynonym(PersonNamesEntry),
    /// The name now appears in one other place, but it was shared last time. Needs confirming.
    Moved(PersonNamesEntry),
    /// Several entries match and nothing tells them apart. Needs choosing.
    Ambiguous(Vec<PersonNamesEntry>),
    /// Neither the name nor a synonym is in Person Names.
    NotFound,
}

// SwiftUI's `resolvedEntry` / `needsAttention`; like there, only tests call them.
#[allow(dead_code)]
impl PersonNamesLinkStatus {
    /// The entry whose title, keywords and categories apply, when the link is certain.
    pub fn resolved_entry(&self) -> Option<&PersonNamesEntry> {
        match self {
            Self::Linked(entry) | Self::LinkedViaSynonym(entry) => Some(entry),
            Self::Moved(_) | Self::Ambiguous(_) | Self::NotFound => None,
        }
    }

    pub fn needs_attention(&self) -> bool {
        !matches!(self, Self::Linked(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonNamesLinkResolution {
    pub status: PersonNamesLinkStatus,
    /// The note to store when it should change; `None` leaves the stored note alone.
    pub updated_note: Option<PersonNamesLinkNote>,
}

/// Exact-match key: case and Unicode normalization ignored, accents kept, so "Støre" and
/// "Store" stay different people (`PersonNamesLinkResolver.key`).
pub fn name_key(raw: &str) -> String {
    crate::structured_import::canonical_keyword_key(raw)
}

/// `InlineMentionService.normalized`: trimmed, case and diacritics folded, plus ø→o, æ→ae,
/// œ→oe, ß→ss, đ/ð→d, ł→l.
pub fn folded(raw: &str) -> String {
    let mut out = String::new();
    for c in crate::structured_import::canonical_keyword_key(raw).chars() {
        match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => out.push('c'),
            'ď' | 'đ' | 'ð' => out.push('d'),
            'é' | 'è' | 'ë' | 'ê' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
            'ĥ' => out.push('h'),
            'í' | 'ì' | 'ï' | 'î' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
            'ĵ' => out.push('j'),
            'ķ' => out.push('k'),
            'ĺ' | 'ļ' | 'ľ' | 'ł' => out.push('l'),
            'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
            'œ' => out.push_str("oe"),
            'ŕ' | 'ŗ' | 'ř' => out.push('r'),
            'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
            'ß' => out.push_str("ss"),
            'ţ' | 'ť' => out.push('t'),
            'ú' | 'ù' | 'ü' | 'û' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
            'ŵ' => out.push('w'),
            'ý' | 'ÿ' | 'ŷ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            '\u{0300}'..='\u{036f}' => {}
            other => out.push(other),
        }
    }
    out
}

fn same_path(lhs: &[String], rhs: &[String]) -> bool {
    lhs.len() == rhs.len() && lhs.iter().zip(rhs).all(|(a, b)| name_key(a) == name_key(b))
}

/// The Person Names entries in tree order: every non-category node with a name, with the names
/// of the nodes above it (`PersonNamesLinkResolver.init(roots:)`).
pub fn person_names_entries(roots: &[StructuredKeywordNode]) -> Vec<PersonNamesEntry> {
    fn walk(node: &StructuredKeywordNode, path: &mut Vec<String>, out: &mut Vec<PersonNamesEntry>) {
        let name = node.name.trim().to_string();
        if !node.non_exportable && !name.is_empty() {
            out.push(PersonNamesEntry {
                name: name.clone(),
                synonyms: node.synonyms.clone(),
                title: sanitized_structured_title(node.title.as_deref()),
                path: path.clone(),
                order: out.len(),
            });
        }
        path.push(name);
        for child in &node.children {
            walk(child, path, out);
        }
        path.pop();
    }
    let mut out = Vec::new();
    let mut path = Vec::new();
    for root in roots {
        walk(root, &mut path, &mut out);
    }
    out
}

/// Lookup over one Person Names snapshot. Build it once per list revision.
#[derive(Debug, Clone, Default)]
pub struct PersonNamesLinkResolver {
    pub entries: Vec<PersonNamesEntry>,
    by_name: HashMap<String, Vec<usize>>,
    by_synonym: HashMap<String, Vec<usize>>,
}

impl PersonNamesLinkResolver {
    pub fn new(roots: &[StructuredKeywordNode]) -> Self {
        Self::from_entries(person_names_entries(roots))
    }

    pub fn from_entries(entries: Vec<PersonNamesEntry>) -> Self {
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_synonym: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            by_name
                .entry(name_key(&entry.name))
                .or_default()
                .push(index);
            let mut synonyms: Vec<String> = entry.synonyms.iter().map(|s| name_key(s)).collect();
            synonyms.sort();
            synonyms.dedup();
            for synonym in synonyms.into_iter().filter(|s| !s.is_empty()) {
                by_synonym.entry(synonym).or_default().push(index);
            }
        }
        Self {
            entries,
            by_name,
            by_synonym,
        }
    }

    /// Resolves a Known Person: its current name, plus the note from last time.
    pub fn resolve_known_person(
        &self,
        name: &str,
        note: Option<&PersonNamesLinkNote>,
    ) -> PersonNamesLinkResolution {
        self.resolve(name, note, None, true)
    }

    /// Resolves a team player or staff member that isn't linked to a Known Person. An entry
    /// inside a category named like the team wins over the same name elsewhere.
    pub fn resolve_team_member(
        &self,
        name: &str,
        team_name: Option<&str>,
    ) -> PersonNamesLinkStatus {
        self.resolve(name, None, team_name, false).status
    }

    fn resolve(
        &self,
        name: &str,
        note: Option<&PersonNamesLinkNote>,
        preferred_category: Option<&str>,
        remembers: bool,
    ) -> PersonNamesLinkResolution {
        let needle = name_key(name);
        let not_found = PersonNamesLinkResolution {
            status: PersonNamesLinkStatus::NotFound,
            updated_note: None,
        };
        if needle.is_empty() {
            return not_found;
        }
        let collect = |idx: Option<&Vec<usize>>| -> Vec<&PersonNamesEntry> {
            idx.map(|v| v.iter().map(|i| &self.entries[*i]).collect())
                .unwrap_or_default()
        };
        let by_name = collect(self.by_name.get(&needle));
        if !by_name.is_empty() {
            return Self::choose(&by_name, false, note, preferred_category, remembers);
        }
        let by_synonym = collect(self.by_synonym.get(&needle));
        if !by_synonym.is_empty() {
            return Self::choose(&by_synonym, true, note, preferred_category, remembers);
        }
        not_found
    }

    fn choose(
        matches: &[&PersonNamesEntry],
        via_synonym: bool,
        note: Option<&PersonNamesLinkNote>,
        preferred_category: Option<&str>,
        remembers: bool,
    ) -> PersonNamesLinkResolution {
        let shared = matches.len() > 1;
        let linked = |entry: &PersonNamesEntry| {
            let status = if via_synonym {
                PersonNamesLinkStatus::LinkedViaSynonym(entry.clone())
            } else {
                PersonNamesLinkStatus::Linked(entry.clone())
            };
            if !remembers {
                return PersonNamesLinkResolution {
                    status,
                    updated_note: None,
                };
            }
            let fresh = PersonNamesLinkNote {
                name: entry.name.clone(),
                path: entry.path.clone(),
                name_was_shared: shared,
            };
            let updated_note = (Some(&fresh) != note).then_some(fresh);
            PersonNamesLinkResolution {
                status,
                updated_note,
            }
        };

        // Rule 1: same name in the remembered place.
        if let Some(note) = note
            && let Some(remembered) = matches.iter().find(|e| same_path(&e.path, &note.path))
        {
            return linked(remembered);
        }
        // A team's own category settles namesakes for its players.
        if let Some(preferred) = preferred_category {
            let wanted = name_key(preferred);
            let in_team: Vec<_> = matches
                .iter()
                .filter(|e| e.path.iter().any(|p| name_key(p) == wanted))
                .collect();
            if in_team.len() == 1 {
                return linked(in_team[0]);
            }
        }
        if matches.len() == 1 {
            let only = matches[0];
            // Rule 2: found in one place only, not the remembered one. Follow it quietly unless
            // the name was shared last time.
            if note.is_some_and(|n| n.name_was_shared) {
                return PersonNamesLinkResolution {
                    status: PersonNamesLinkStatus::Moved(only.clone()),
                    updated_note: None,
                };
            }
            return linked(only);
        }
        // Rule 3: several places and none of them is the remembered one.
        PersonNamesLinkResolution {
            status: PersonNamesLinkStatus::Ambiguous(
                matches.iter().map(|e| (*e).clone()).collect(),
            ),
            updated_note: None,
        }
    }

    /// The note to store after the user picks `entry` for a person.
    pub fn confirmed_note(&self, entry: &PersonNamesEntry) -> PersonNamesLinkNote {
        let shared = self
            .by_name
            .get(&name_key(&entry.name))
            .is_some_and(|v| v.len() > 1);
        PersonNamesLinkNote {
            name: entry.name.clone(),
            path: entry.path.clone(),
            name_was_shared: shared,
        }
    }

    /// "Did you mean…" for a person whose name isn't found: up to `limit` entries ranked by being
    /// in the remembered category, similar spelling (accents ignored), a shared first name or
    /// surname, and the same title. One pass over every entry: call it for one person at a time.
    pub fn suggestions(
        &self,
        name: &str,
        note: Option<&PersonNamesLinkNote>,
        title: Option<&str>,
        limit: usize,
    ) -> Vec<PersonNamesEntry> {
        let wanted = folded(name);
        if wanted.is_empty() {
            return Vec::new();
        }
        let wanted_tokens = tokens(&wanted);
        let remembered_name = note.map(|n| folded(&n.name));
        let wanted_title = title.map(folded).filter(|t| !t.is_empty());

        let mut scored: Vec<(&PersonNamesEntry, f64)> = Vec::new();
        for entry in &self.entries {
            let entry_name = folded(&entry.name);
            let mut score = 0.0;
            let mut has_name_signal = false;
            if remembered_name.as_deref() == Some(entry_name.as_str()) {
                score += 4.0;
                has_name_signal = true;
            }
            let similarity = entry
                .synonyms
                .iter()
                .map(|s| name_similarity(&wanted, &folded(s)))
                .fold(name_similarity(&wanted, &entry_name), f64::max);
            if similarity >= 0.75 {
                score += 3.0 * similarity;
                has_name_signal = true;
            }
            let entry_tokens = tokens(&entry_name);
            if let Some(first) = wanted_tokens.first()
                && entry_tokens.first() == Some(first)
            {
                score += 1.0;
                has_name_signal = true;
            }
            if wanted_tokens.len() > 1
                && entry_tokens.len() > 1
                && wanted_tokens.last() == entry_tokens.last()
            {
                score += 1.0;
                has_name_signal = true;
            }
            if !has_name_signal {
                continue;
            }
            if let Some(note) = note {
                if same_path(&entry.path, &note.path) {
                    score += 2.0;
                } else if let (Some(parent), Some(entry_parent)) =
                    (note.path.last(), entry.path.last())
                    && name_key(parent) == name_key(entry_parent)
                {
                    score += 1.0;
                }
            }
            if let (Some(wanted_title), Some(entry_title)) = (&wanted_title, &entry.title)
                && folded(entry_title) == *wanted_title
            {
                score += 1.0;
            }
            if score >= 2.0 {
                scored.push((entry, score));
            }
        }
        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.0.order.cmp(&b.0.order))
        });
        scored
            .into_iter()
            .take(limit)
            .map(|(e, _)| e.clone())
            .collect()
    }
}

fn tokens(folded: &str) -> Vec<&str> {
    folded
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|t| !t.is_empty())
        .collect()
}

/// Spelling similarity of two folded names. With the same number of words, every word must be
/// close; otherwise the whole strings are compared.
pub fn name_similarity(lhs: &str, rhs: &str) -> f64 {
    let left = tokens(lhs);
    let right = tokens(rhs);
    if left.len() != right.len() || left.len() <= 1 {
        return similarity(lhs, rhs);
    }
    left.iter()
        .zip(&right)
        .map(|(a, b)| similarity(a, b))
        .fold(f64::INFINITY, f64::min)
}

/// 1 − (edit distance ÷ longer length), over already folded strings (characters, not bytes).
pub fn similarity(lhs: &str, rhs: &str) -> f64 {
    let a: Vec<char> = lhs.chars().collect();
    let b: Vec<char> = rhs.chars().collect();
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            current[j] = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    1.0 - previous[b.len()] as f64 / longest as f64
}

// ---------------------------------------------------------------------------
// Known People window texts (SwiftUI `PersonNamesStatusLine` / `PersonNamesEntryPicker`)
// ---------------------------------------------------------------------------

/// "Sport › Fotball › Brann · Spiss"; "Top level" for an entry outside any category.
pub fn place_label(entry: &PersonNamesEntry) -> String {
    let place = if entry.path.is_empty() {
        tr!("Top level").to_string()
    } else {
        entry.path_label()
    };
    match &entry.title {
        Some(title) => format!("{place} · {title}"),
        None => place,
    }
}

/// How a status line is tinted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Secondary,
    Blue,
    Orange,
}

/// The one line under a person's name in the Known People list, its tint and tooltip.
pub fn status_line(person_name: &str, status: &PersonNamesLinkStatus) -> (String, StatusTone, Option<String>) {
    match status {
        PersonNamesLinkStatus::Linked(entry) => {
            let place = place_label(entry);
            (place.clone(), StatusTone::Secondary, Some(tr!("In Person Names: %@", place)))
        }
        PersonNamesLinkStatus::LinkedViaSynonym(entry) => {
            (tr!("Listed as %@", entry.name), StatusTone::Blue, None)
        }
        PersonNamesLinkStatus::Moved(_) => (tr!("Moved?").into(), StatusTone::Orange, None),
        PersonNamesLinkStatus::Ambiguous(_) => (tr!("Which %@?", person_name), StatusTone::Orange, None),
        PersonNamesLinkStatus::NotFound => (tr!("Not in Person Names").into(), StatusTone::Secondary, None),
    }
}

/// "Choose Entry…": entries whose name or a synonym contains the search first, then those
/// whose path does (accents and case ignored), at most `limit`.
pub fn entry_picker_matches<'a>(
    entries: &'a [PersonNamesEntry],
    query: &str,
    limit: usize,
) -> Vec<&'a PersonNamesEntry> {
    let needle = folded(query.trim());
    if needle.is_empty() {
        return entries.iter().take(limit).collect();
    }
    let mut names = Vec::new();
    let mut others = Vec::new();
    for entry in entries {
        if folded(&entry.name).contains(&needle) || entry.synonyms.iter().any(|s| folded(s).contains(&needle)) {
            names.push(entry);
        } else if folded(&entry.path_label()).contains(&needle) {
            others.push(entry);
        }
        if names.len() >= limit {
            break;
        }
    }
    names.into_iter().chain(others).take(limit).collect()
}

#[cfg(test)]
mod tests {
    //! Port of SwiftUI `PersonNamesLinkResolverTests` (@ 8fce56c6), one test per rule.
    use super::*;
    use crate::swift_lists::parse_swift_structured_text;
    use PersonNamesLinkStatus::*;

    fn resolver(text: &str) -> PersonNamesLinkResolver {
        PersonNamesLinkResolver::new(&parse_swift_structured_text(text))
    }

    fn namesakes() -> PersonNamesLinkResolver {
        resolver(
            "[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tOle Olsen\n[Politikk]\n\t[Høyre]\n\t\tOle Olsen\n\t\t\t@Stortingsrepresentant\n\t[Arbeiderpartiet]\n\t\tKari Nordmann\n\t\t\t@Statsråd\n\n",
        )
    }

    fn note(name: &str, path: &[&str], shared: bool) -> PersonNamesLinkNote {
        PersonNamesLinkNote {
            name: name.to_string(),
            path: path.iter().map(|s| s.to_string()).collect(),
            name_was_shared: shared,
        }
    }

    fn path(entry: Option<&PersonNamesEntry>) -> Option<Vec<&str>> {
        entry.map(|e| e.path.iter().map(String::as_str).collect())
    }

    #[test]
    fn only_people_become_entries_and_paths_list_the_categories_above() {
        let entries = namesakes().entries;
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Ole Olsen", "Ole Olsen", "Kari Nordmann"]);
        assert_eq!(entries[0].path, ["Sport", "Fotball", "Brann"]);
        assert_eq!(entries[1].path_label(), "Politikk › Høyre");
        assert_eq!(entries[1].title.as_deref(), Some("Stortingsrepresentant"));
    }

    #[test]
    fn rule_1_same_name_in_the_remembered_place_links_without_changing_the_note() {
        let r = namesakes();
        let n = note("Ole Olsen", &["Politikk", "Høyre"], true);
        let result = r.resolve_known_person("Ole Olsen", Some(&n));
        assert_eq!(
            path(result.status.resolved_entry()),
            Some(vec!["Politikk", "Høyre"])
        );
        assert_eq!(result.status, Linked(r.entries[1].clone()));
        assert_eq!(result.updated_note, None);
    }

    #[test]
    fn a_first_unique_match_is_remembered() {
        let result = namesakes().resolve_known_person("Kari Nordmann", None);
        assert_eq!(
            result.status.resolved_entry().map(|e| e.name.as_str()),
            Some("Kari Nordmann")
        );
        assert_eq!(
            result.updated_note,
            Some(note(
                "Kari Nordmann",
                &["Politikk", "Arbeiderpartiet"],
                false
            ))
        );
    }

    #[test]
    fn names_match_ignoring_case_and_normalization_but_not_accents() {
        let r = resolver("Martin Ødegaard\nJos\u{00E9} Mourinho\n");
        assert!(
            r.resolve_known_person("martin ødegaard", None)
                .status
                .resolved_entry()
                .is_some()
        );
        assert!(
            r.resolve_known_person("  Martin Ødegaard ", None)
                .status
                .resolved_entry()
                .is_some()
        );
        assert_eq!(
            r.resolve_known_person("Jose\u{0301} Mourinho", None)
                .status
                .resolved_entry()
                .map(|e| e.name.as_str()),
            Some("Jos\u{00E9} Mourinho")
        );
        assert_eq!(
            r.resolve_known_person("Martin Odegaard", None).status,
            NotFound
        );
        assert_eq!(
            r.resolve_known_person("Jose Mourinho", None).status,
            NotFound
        );
    }

    #[test]
    fn rule_2_an_unshared_name_that_moved_is_followed_quietly() {
        let r = resolver("[Tidligere politikere]\n\tKari Nordmann\n\n");
        let n = note("Kari Nordmann", &["Politikk", "Arbeiderpartiet"], false);
        let result = r.resolve_known_person("Kari Nordmann", Some(&n));
        assert_eq!(
            path(result.status.resolved_entry()),
            Some(vec!["Tidligere politikere"])
        );
        let updated = result.updated_note.unwrap();
        assert_eq!(updated.path, ["Tidligere politikere"]);
        assert!(!updated.name_was_shared);
    }

    #[test]
    fn rule_2_a_shared_name_now_in_one_other_place_must_be_confirmed() {
        let r = resolver("[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tOle Olsen\n\n");
        let n = note("Ole Olsen", &["Politikk", "Høyre"], true);
        let result = r.resolve_known_person("Ole Olsen", Some(&n));
        assert_eq!(result.status, Moved(r.entries[0].clone()));
        assert!(result.status.resolved_entry().is_none());
        assert!(result.status.needs_attention());
        assert_eq!(result.updated_note, None);
    }

    #[test]
    fn a_new_namesake_keeps_the_link_but_the_note_learns_the_name_is_shared() {
        let n = note("Ole Olsen", &["Politikk", "Høyre"], false);
        let result = namesakes().resolve_known_person("Ole Olsen", Some(&n));
        assert_eq!(
            path(result.status.resolved_entry()),
            Some(vec!["Politikk", "Høyre"])
        );
        assert_eq!(
            result.updated_note,
            Some(note("Ole Olsen", &["Politikk", "Høyre"], true))
        );
    }

    #[test]
    fn rule_3_several_places_and_nothing_remembered_is_ambiguous() {
        let r = namesakes();
        let first_two = r.entries[..2].to_vec();
        let result = r.resolve_known_person("Ole Olsen", None);
        assert_eq!(result.status, Ambiguous(first_two.clone()));
        assert_eq!(result.updated_note, None);
        let stale = note("Ole Olsen", &["Gone"], false);
        assert_eq!(
            r.resolve_known_person("Ole Olsen", Some(&stale)).status,
            Ambiguous(first_two)
        );
    }

    #[test]
    fn rule_4_a_name_found_only_as_a_synonym_links_to_that_entry() {
        let r = resolver("[Politikk]\n\tKari Hansen\n\t\t{Kari Nordmann}\n\n");
        let result = r.resolve_known_person("Kari Nordmann", None);
        assert_eq!(result.status, LinkedViaSynonym(r.entries[0].clone()));
        assert_eq!(
            result.status.resolved_entry().map(|e| e.name.as_str()),
            Some("Kari Hansen")
        );
        assert!(result.status.needs_attention());
        assert_eq!(
            result.updated_note.map(|n| n.name),
            Some("Kari Hansen".to_string())
        );
    }

    #[test]
    fn rule_5_not_found_stores_nothing() {
        let r = namesakes();
        let result = r.resolve_known_person("Per Hansen", None);
        assert_eq!(result.status, NotFound);
        assert_eq!(result.updated_note, None);
        assert_eq!(r.resolve_known_person("  ", None).status, NotFound);
    }

    #[test]
    fn team_players_prefer_the_entry_inside_the_teams_own_category() {
        let r = resolver(
            "[Sport]\n\t[Fotball]\n\t\t[Viking]\n\t\t\tOle Olsen\n\t\t[Brann]\n\t\t\tOle Olsen\n\n",
        );
        assert_eq!(
            path(
                r.resolve_team_member("Ole Olsen", Some("brann"))
                    .resolved_entry()
            ),
            Some(vec!["Sport", "Fotball", "Brann"])
        );
        assert_eq!(
            r.resolve_team_member("Ole Olsen", None),
            Ambiguous(r.entries.clone())
        );
        assert_eq!(
            r.resolve_team_member("Ole Olsen", Some("Lyn")),
            Ambiguous(r.entries.clone())
        );
    }

    #[test]
    fn a_confirmed_choice_records_whether_the_name_is_shared() {
        let r = namesakes();
        let brann = r.entries[0].clone();
        assert_eq!(
            r.confirmed_note(&brann),
            note("Ole Olsen", &["Sport", "Fotball", "Brann"], true)
        );
        assert!(!r.confirmed_note(&r.entries[2]).name_was_shared);
        let n = r.confirmed_note(&brann);
        assert_eq!(
            r.resolve_known_person("Ole Olsen", Some(&n)).status,
            Linked(brann)
        );
    }

    #[test]
    fn did_you_mean_a_renamed_entry_in_the_remembered_category_comes_first() {
        let r = resolver(
            "[Politikk]\n\t[Arbeiderpartiet]\n\t\tKari Hansen\n\t\t\t@Statsråd\n\t\tPer Nordmann\n[Sport]\n\tKari Hanssen\n[Kultur]\n\tTotally Different\n\n",
        );
        let n = note("Kari Nordmann", &["Politikk", "Arbeiderpartiet"], false);
        let suggestions = r.suggestions("Kari Nordmann", Some(&n), Some("Statsråd"), 3);
        let names: Vec<_> = suggestions.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names.first(), Some(&"Kari Hansen"), "{names:?}");
        assert!(names.len() <= 3);
        assert!(!names.contains(&"Totally Different"));
    }

    #[test]
    fn did_you_mean_spelling_ignores_accents_and_nordic_letters() {
        let r = resolver("Martin Ødegaard\nErling Haaland\n");
        let first = |name: &str| {
            r.suggestions(name, None, None, 3)
                .first()
                .map(|e| e.name.clone())
        };
        assert_eq!(first("Martin Odegaard").as_deref(), Some("Martin Ødegaard"));
        assert_eq!(first("Erling Håland").as_deref(), Some("Erling Haaland"));
        assert!(r.suggestions("Zzz Qqq", None, None, 3).is_empty());
    }

    #[test]
    fn edit_distance_similarity() {
        assert_eq!(similarity("abc", "abc"), 1.0);
        assert_eq!(similarity("", ""), 1.0);
        assert_eq!(similarity("abc", ""), 0.0);
        assert!((similarity("kari hansen", "kari hanssen") - (1.0 - 1.0 / 12.0)).abs() < 0.0001);
        assert!(name_similarity("kari nordmann", "per nordmann") < 0.75);
        assert!(name_similarity("kari hansen", "kari hanssen") > 0.8);
        assert!(name_similarity("ole m. olsen", "ole olsen") >= 0.75);
    }

    #[test]
    fn link_note_uses_swiftui_json_keys_and_folding_matches_inline_mentions() {
        let json = serde_json::to_string(&note("Ole", &["Brann"], true)).unwrap();
        assert_eq!(
            json,
            r#"{"name":"Ole","path":["Brann"],"nameWasShared":true}"#
        );
        let back: PersonNamesLinkNote = serde_json::from_str(&json).unwrap();
        assert_eq!(back, note("Ole", &["Brann"], true));
        assert_eq!(folded(" Jonas Gahr Støre "), "jonas gahr store");
        assert_eq!(
            folded("Łukasz Ðuric Œuvre Straße"),
            "lukasz duric oeuvre strasse"
        );
    }

    #[test]
    fn status_lines_and_entry_picker_follow_swiftui() {
        let roots = crate::swift_lists::parse_swift_structured_text(
            "Solo\n[Sport]\n\t[Brann]\n\t\tOle Olsen\n\t\t\t@Spiss\n\t\t\t{Ole M. Olsen}\n\t[Viking]\n\t\tOle Olsen\n",
        );
        let resolver = PersonNamesLinkResolver::new(&roots);
        let solo = &resolver.entries[0];
        let brann_ole = &resolver.entries[1];
        assert_eq!(place_label(solo), "Top level");
        assert_eq!(place_label(brann_ole), "Sport › Brann · Spiss");
        let (text, tone, help) = status_line("Solo", &PersonNamesLinkStatus::Linked(solo.clone()));
        assert_eq!((text.as_str(), tone, help.as_deref()), ("Top level", StatusTone::Secondary, Some("In Person Names: Top level")));
        assert_eq!(
            status_line("Ole M. Olsen", &PersonNamesLinkStatus::LinkedViaSynonym(brann_ole.clone())).0,
            "Listed as Ole Olsen"
        );
        assert_eq!(status_line("Ole Olsen", &PersonNamesLinkStatus::Ambiguous(vec![])).0, "Which Ole Olsen?");
        assert_eq!(status_line("X", &PersonNamesLinkStatus::NotFound).0, "Not in Person Names");

        let names = |v: Vec<&PersonNamesEntry>| v.iter().map(|e| e.path_label()).collect::<Vec<_>>();
        // Name and synonym matches come before path-only matches.
        assert_eq!(names(entry_picker_matches(&resolver.entries, "viking", 200)), ["Sport › Viking"]);
        assert_eq!(entry_picker_matches(&resolver.entries, "m. olsen", 200).len(), 1);
        assert_eq!(entry_picker_matches(&resolver.entries, "", 2).len(), 2);
        assert_eq!(entry_picker_matches(&resolver.entries, "OLE", 200).len(), 2);
    }
}
