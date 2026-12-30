//! Adding a team's players and staff to Person Names (SwiftUI `PersonNamesTeamImport.swift` @
//! 8fce56c6). Pure functions over a list snapshot, so a preview and the write use exactly the
//! same logic. Nothing here touches the file: the caller writes `ImportResult::roots` with
//! `PhotoApp::update_person_names`, whose baseline check refuses the write if the list changed
//! meanwhile (SwiftUI's `saveTree(expectedText:)`), or if it couldn't be read (b706a388).
//!
//! Wave-2 adapters: build `RosterPlayerInput` / `StaffMemberInput` from the Rust team model
//! (ids are any stable string, e.g. the roster entry's UUID) and pass the sport as its SwiftUI
//! `TeamSport` raw value (`person_names_vocabulary::TEAM_SPORTS`).

// Pure logic for wave 2 (the Add to Person Names sheet); only tests use it so far.
#![allow(dead_code)]

use crate::person_names_links::{PersonNamesEntry, PersonNamesLinkResolver, name_key};
use crate::person_names_vocabulary::{
    CategoryLanguage, is_name_of_sport, is_sports_category_name, is_top_level_name, sport_name,
    top_level_name,
};
use crate::structured_import::{StructuredKeywordNode, sanitized_structured_title};
use std::collections::{HashMap, HashSet};

/// Shown when the team import can't read Person Names (SwiftUI b706a388).
pub const PERSON_NAMES_UNREADABLE_MESSAGE: &str = "Person Names couldn't be read, so nothing was added. Check the list in Settings and try again.";
/// Shown when Person Names changed while the import sheet was open.
pub const PERSON_NAMES_CHANGED_MESSAGE: &str = "Person Names changed while this was open. The preview now shows the current list. Check it and press Add again.";

/// A roster player as the import sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterPlayerInput {
    pub id: String,
    pub number: String,
    pub name: String,
}

/// A staff member as the import sees it. A blank role reads as "Coach" (`displayRole`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffMemberInput {
    pub id: String,
    pub name: String,
    pub role: String,
}

/// SwiftUI `TeamStaffMember.defaultRole`.
pub const DEFAULT_STAFF_ROLE: &str = "Coach";

/// A roster player or staff member. Jersey numbers are never copied into Person Names;
/// `detail` only labels the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub name: String,
    /// Staff get their role as the entry's `@title`; players get none.
    pub title: Option<String>,
    /// "#10" for players, the role for staff.
    pub detail: String,
    pub is_staff: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowState {
    /// Not in Person Names: will be added.
    New,
    /// Already inside the destination category: nothing to do.
    AlreadyHere,
    /// The name (or a synonym) is somewhere else: a transfer, or a namesake.
    Elsewhere(Vec<PersonNamesEntry>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// Leave Person Names as it is for this person.
    Skip,
    /// Add a new entry in the destination (for an elsewhere row: "Add here too").
    Add,
    /// Move the one existing entry, with everything under it, into the destination.
    MoveHere,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub member: Member,
    pub state: RowState,
}

impl Row {
    pub fn id(&self) -> &str {
        &self.member.id
    }

    pub fn available_decisions(&self) -> Vec<Decision> {
        match &self.state {
            RowState::New => vec![Decision::Add, Decision::Skip],
            RowState::AlreadyHere => Vec::new(),
            // Which of several entries to move would be a guess, so only adding is offered.
            RowState::Elsewhere(entries) if entries.len() == 1 => {
                vec![Decision::Skip, Decision::MoveHere, Decision::Add]
            }
            RowState::Elsewhere(_) => vec![Decision::Skip, Decision::Add],
        }
    }

    /// New names are added; a name found elsewhere is left alone until the user decides.
    pub fn default_decision(&self) -> Decision {
        match self.state {
            RowState::New => Decision::Add,
            RowState::AlreadyHere | RowState::Elsewhere(_) => Decision::Skip,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportResult {
    pub roots: Vec<StructuredKeywordNode>,
    pub added: usize,
    pub moved: usize,
}

impl ImportResult {
    pub fn changes_something(&self) -> bool {
        self.added > 0 || self.moved > 0
    }
}

// ---------------------------------------------------------------------------
// Members
// ---------------------------------------------------------------------------

/// Roster players then staff, in editor order, without blank or repeated names.
pub fn members(roster: &[RosterPlayerInput], staff: &[StaffMemberInput]) -> Vec<Member> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut append = |member: Member| {
        let key = name_key(&member.name);
        if !key.is_empty() && seen.insert(key) {
            out.push(member);
        }
    };
    for player in roster {
        append(Member {
            id: player.id.clone(),
            name: player.name.trim().to_string(),
            title: None,
            detail: format!("#{}", player.number),
            is_staff: false,
        });
    }
    for person in staff {
        let role = person.role.trim();
        let role = if role.is_empty() {
            DEFAULT_STAFF_ROLE
        } else {
            role
        };
        append(Member {
            id: person.id.clone(),
            name: person.name.trim().to_string(),
            title: Some(role.to_string()),
            detail: role.to_string(),
            is_staff: true,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Destination
// ---------------------------------------------------------------------------

/// Parses a destination typed as "Sport › Fotball › Brann" (">" and "/" also work).
pub fn parse_path(text: &str) -> Vec<String> {
    text.split(['›', '>', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn format_path(path: &[String]) -> String {
    path.join(" › ")
}

fn is_category(node: &StructuredKeywordNode) -> bool {
    node.non_exportable || !node.children.is_empty()
}

fn names_of(node: &StructuredKeywordNode) -> impl Iterator<Item = &String> {
    std::iter::once(&node.name).chain(node.synonyms.iter())
}

/// Every category (a container, or an entry with entries under it) with its full path.
pub fn category_paths(
    roots: &[StructuredKeywordNode],
) -> Vec<(Vec<String>, &StructuredKeywordNode)> {
    fn walk<'a>(
        node: &'a StructuredKeywordNode,
        parent: &[String],
        out: &mut Vec<(Vec<String>, &'a StructuredKeywordNode)>,
    ) {
        let mut path = parent.to_vec();
        path.push(node.name.clone());
        if is_category(node) {
            out.push((path.clone(), node));
        }
        for child in &node.children {
            walk(child, &path, out);
        }
    }
    let mut out = Vec::new();
    for root in roots {
        walk(root, &[], &mut out);
    }
    out
}

/// Where the team should go:
/// 1. an existing category named like the team (preferring one under this sport),
/// 2. else inside this sport's category (the remembered one, else one named like the sport in
///    any language),
/// 3. else `[top level] › [sport] › [team]`, reusing an existing top level, with new names in
///    `language`.
pub fn proposed_destination(
    team_name: &str,
    sport: &str,
    roots: &[StructuredKeywordNode],
    language: CategoryLanguage,
    remembered_sport_path: Option<&[String]>,
) -> Vec<String> {
    let team_name = team_name.trim();
    let categories = category_paths(roots);
    let team_key = name_key(team_name);
    let parents = |path: &[String]| path[..path.len() - 1].to_vec();

    if !team_key.is_empty() {
        let named: Vec<_> = categories
            .iter()
            .filter(|(_, node)| names_of(node).any(|n| name_key(n) == team_key))
            .collect();
        let under_sport = named
            .iter()
            .find(|(path, _)| parents(path).iter().any(|p| is_name_of_sport(p, sport)));
        let under_sports = named
            .iter()
            .find(|(path, _)| parents(path).iter().any(|p| is_sports_category_name(p)));
        let only = (named.len() == 1).then(|| named[0]);
        if let Some((path, _)) = under_sport.copied().or(under_sports.copied()).or(only) {
            return path.clone();
        }
    }

    let team_level: Vec<String> = if team_name.is_empty() {
        Vec::new()
    } else {
        vec![team_name.to_string()]
    };
    if sport != "other" {
        if let Some(remembered) = remembered_sport_path
            && !remembered.is_empty()
            && existing_depth(remembered, roots) == remembered.len()
        {
            let mut path = resolved_names(remembered, roots);
            path.extend(team_level);
            return path;
        }
        let sport_categories: Vec<_> = categories
            .iter()
            .filter(|(_, node)| names_of(node).any(|n| is_name_of_sport(n, sport)))
            .collect();
        let under_top = sport_categories
            .iter()
            .find(|(path, _)| parents(path).iter().any(|p| is_top_level_name(p)));
        if let Some((path, _)) = under_top.copied().or(sport_categories.first().copied()) {
            let mut path = path.clone();
            path.extend(team_level);
            return path;
        }
    }

    let top = roots
        .iter()
        .find(|root| is_category(root) && names_of(root).any(|n| is_top_level_name(n)))
        .map(|root| root.name.clone())
        .unwrap_or_else(|| top_level_name(language).to_string());
    let mut path = vec![top];
    if let Some(sport_level) = sport_name(sport, language) {
        path.push(sport_level.to_string());
    }
    path.extend(team_level);
    path
}

/// How many leading components of `path` already exist as categories.
pub fn existing_depth(path: &[String], roots: &[StructuredKeywordNode]) -> usize {
    let mut level = roots;
    for (depth, component) in path.iter().enumerate() {
        let Some(index) = category_index(component, level) else {
            return depth;
        };
        level = &level[index].children;
    }
    path.len()
}

/// The path spelled as the existing categories spell it.
fn resolved_names(path: &[String], roots: &[StructuredKeywordNode]) -> Vec<String> {
    let mut level = roots;
    let mut names = Vec::new();
    for component in path {
        let Some(index) = category_index(component, level) else {
            names.extend(path[names.len()..].iter().cloned());
            return names;
        };
        names.push(level[index].name.clone());
        level = &level[index].children;
    }
    names
}

/// The category to descend into for a path component: a `[Container]` first, then an entry
/// that already has entries under it. A plain entry (a person) is never used as a category.
fn category_index(name: &str, level: &[StructuredKeywordNode]) -> Option<usize> {
    let key = name_key(name);
    if key.is_empty() {
        return None;
    }
    level
        .iter()
        .position(|n| n.non_exportable && name_key(&n.name) == key)
        .or_else(|| {
            level
                .iter()
                .position(|n| !n.children.is_empty() && name_key(&n.name) == key)
        })
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

pub fn rows(
    members: &[Member],
    roots: &[StructuredKeywordNode],
    destination: &[String],
) -> Vec<Row> {
    let entries = PersonNamesLinkResolver::new(roots).entries;
    let destination_keys: Vec<String> = destination.iter().map(|d| name_key(d)).collect();
    members
        .iter()
        .map(|member| {
            let key = name_key(&member.name);
            let matches: Vec<PersonNamesEntry> = entries
                .iter()
                .filter(|e| {
                    name_key(&e.name) == key || e.synonyms.iter().any(|s| name_key(s) == key)
                })
                .cloned()
                .collect();
            let here = matches.iter().any(|e| {
                e.path.len() >= destination_keys.len()
                    && e.path
                        .iter()
                        .zip(&destination_keys)
                        .all(|(p, d)| name_key(p) == *d)
            });
            let state = if here {
                RowState::AlreadyHere
            } else if matches.is_empty() {
                RowState::New
            } else {
                RowState::Elsewhere(matches)
            };
            Row {
                member: member.clone(),
                state,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Applying
// ---------------------------------------------------------------------------

fn is_entry(node: &StructuredKeywordNode) -> bool {
    !node.non_exportable && !node.name.trim().is_empty()
}

fn entry_count(nodes: &[StructuredKeywordNode]) -> usize {
    nodes
        .iter()
        .map(|n| usize::from(is_entry(n)) + entry_count(&n.children))
        .sum()
}

/// The list with the chosen rows added or moved into `destination`, creating any missing
/// categories as `[Container]`s. Rows land in member order after what's already there. Players
/// removed from a roster are never deleted from Person Names. `decisions` is keyed by member id;
/// a missing or unavailable decision uses the row's default.
pub fn apply(
    rows: &[Row],
    decisions: &HashMap<String, Decision>,
    roots: &[StructuredKeywordNode],
    destination: &[String],
) -> ImportResult {
    let unchanged = || ImportResult {
        roots: roots.to_vec(),
        added: 0,
        moved: 0,
    };
    if destination.is_empty() {
        return unchanged();
    }
    let decision = |row: &Row| {
        let chosen = decisions
            .get(row.id())
            .copied()
            .unwrap_or_else(|| row.default_decision());
        if row.available_decisions().contains(&chosen) {
            chosen
        } else {
            Decision::Skip
        }
    };

    // Pull out the entries being moved, by their position in tree order (the order the resolver
    // numbers entries in).
    let mut move_orders: HashSet<usize> = HashSet::new();
    for row in rows {
        if decision(row) == Decision::MoveHere
            && let RowState::Elsewhere(entries) = &row.state
            && entries.len() == 1
        {
            move_orders.insert(entries[0].order);
        }
    }
    let mut removed: HashMap<usize, StructuredKeywordNode> = HashMap::new();
    fn prune(
        nodes: &[StructuredKeywordNode],
        counter: &mut usize,
        move_orders: &HashSet<usize>,
        removed: &mut HashMap<usize, StructuredKeywordNode>,
    ) -> Vec<StructuredKeywordNode> {
        let mut out = Vec::new();
        for node in nodes {
            let order = is_entry(node).then_some(*counter);
            if order.is_some() {
                *counter += 1;
            }
            if let Some(order) = order
                && move_orders.contains(&order)
            {
                removed.insert(order, node.clone());
                // Skip the subtree's entries in the numbering, as the resolver counted them.
                *counter += entry_count(&node.children);
                continue;
            }
            let mut kept = node.clone();
            kept.children = prune(&node.children, counter, move_orders, removed);
            out.push(kept);
        }
        out
    }
    let mut tree = if move_orders.is_empty() {
        roots.to_vec()
    } else {
        prune(roots, &mut 0, &move_orders, &mut removed)
    };

    let mut incoming = Vec::new();
    let mut added = 0;
    let mut moved = 0;
    for row in rows {
        match decision(row) {
            Decision::Skip => {}
            Decision::Add => {
                incoming.push(StructuredKeywordNode {
                    name: row.member.name.clone(),
                    title: sanitized_structured_title(row.member.title.as_deref()),
                    ..Default::default()
                });
                added += 1;
            }
            Decision::MoveHere => {
                let RowState::Elsewhere(entries) = &row.state else {
                    continue;
                };
                let Some(mut node) = entries.first().and_then(|e| removed.get(&e.order)).cloned()
                else {
                    continue;
                };
                if node.title.is_none() && row.member.title.is_some() {
                    node.title = sanitized_structured_title(row.member.title.as_deref());
                }
                incoming.push(node);
                moved += 1;
            }
        }
    }
    if incoming.is_empty() {
        return unchanged();
    }
    insert(incoming, destination, &mut tree);
    ImportResult {
        roots: tree,
        added,
        moved,
    }
}

fn insert(
    incoming: Vec<StructuredKeywordNode>,
    path: &[String],
    level: &mut Vec<StructuredKeywordNode>,
) {
    let Some((component, rest)) = path.split_first() else {
        level.extend(incoming);
        return;
    };
    if let Some(index) = category_index(component, level) {
        insert(incoming, rest, &mut level[index].children);
    } else {
        let mut children = Vec::new();
        insert(incoming, rest, &mut children);
        level.push(StructuredKeywordNode {
            name: component.clone(),
            non_exportable: true,
            children,
            ..Default::default()
        });
    }
}

// ---------------------------------------------------------------------------
// The preview sheet (SwiftUI `PersonNamesTeamImportSheet`)
// ---------------------------------------------------------------------------

/// `refreshRows`: keeps every still-valid decision; otherwise a new row is skipped when the
/// sheet was opened from another member's badge, and gets its default decision when not.
pub fn refresh_decisions(
    rows: &[Row],
    decisions: &mut HashMap<String, Decision>,
    preselected_member: Option<&str>,
) {
    for row in rows {
        if decisions
            .get(row.id())
            .is_some_and(|d| row.available_decisions().contains(d))
        {
            continue;
        }
        let decision = match preselected_member {
            Some(id) if id != row.id() && row.state == RowState::New => Decision::Skip,
            _ => row.default_decision(),
        };
        decisions.insert(row.id().to_string(), decision);
    }
}

pub fn decision_for(row: &Row, decisions: &HashMap<String, Decision>) -> Decision {
    decisions
        .get(row.id())
        .copied()
        .unwrap_or_else(|| row.default_decision())
}

/// (names added, names moved) by the current decisions.
pub fn counts(rows: &[Row], decisions: &HashMap<String, Decision>) -> (usize, usize) {
    rows.iter().fold((0, 0), |(added, moved), row| {
        let available = row.available_decisions();
        match decision_for(row, decisions) {
            Decision::Add if available.contains(&Decision::Add) => (added + 1, moved),
            Decision::MoveHere if available.contains(&Decision::MoveHere) => (added, moved + 1),
            _ => (added, moved),
        }
    })
}

/// The footer: "Nothing to add.", "Adds 3 names.", "Moves 1 name.", "Adds 2 and moves 1.".
pub fn summary(added: usize, moved: usize) -> String {
    match (added, moved) {
        (0, 0) => "Nothing to add.".into(),
        (1, 0) => "Adds 1 name.".into(),
        (n, 0) => format!("Adds {n} names."),
        (0, 1) => "Moves 1 name.".into(),
        (0, n) => format!("Moves {n} names."),
        (a, m) => format!("Adds {a} and moves {m}."),
    }
}

/// The line under a row's name: a new staff member's title, and where a namesake is listed.
pub fn caption(row: &Row) -> Option<String> {
    let mut parts = Vec::new();
    if row.member.is_staff
        && let Some(title) = &row.member.title
    {
        parts.push(if row.state == RowState::New {
            format!("{title}, added as its @title")
        } else {
            title.clone()
        });
    }
    if let RowState::Elsewhere(entries) = &row.state {
        let places: Vec<String> = entries
            .iter()
            .map(|e| {
                if e.path.is_empty() {
                    "the top level".to_string()
                } else {
                    e.path_label()
                }
            })
            .collect();
        parts.push(format!("Listed under {}", places.join("; ")));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub fn decision_label(decision: Decision) -> &'static str {
    match decision {
        Decision::Skip => "Skip",
        Decision::MoveHere => "Move here",
        Decision::Add => "Add here too",
    }
}

/// Whether Add would create categories (the language picker shows only then).
pub fn creates_categories(destination: &[String], roots: &[StructuredKeywordNode]) -> bool {
    !destination.is_empty() && existing_depth(destination, roots) < destination.len()
}

/// "Type a category, or choose one." / "Existing category." / "Will create A › B.".
pub fn destination_hint(destination: &[String], roots: &[StructuredKeywordNode]) -> String {
    if destination.is_empty() {
        return "Type a category, or choose one.".into();
    }
    let depth = existing_depth(destination, roots);
    if depth == destination.len() {
        "Existing category.".into()
    } else {
        format!("Will create {}.", format_path(&destination[depth..]))
    }
}

/// A picked category holds the team: the team gets its own category inside it, unless the
/// picked one already is the team's.
pub fn placing_team(category: &[String], team_name: &str) -> Vec<String> {
    let team = team_name.trim();
    let mut path = category.to_vec();
    if team.is_empty() || category.last().is_some_and(|l| name_key(l) == name_key(team)) {
        return path;
    }
    path.push(team.to_string());
    path
}

/// The Choose… list: categories whose path contains the search (accents and case ignored),
/// at most 300.
pub fn filter_category_paths(paths: &[Vec<String>], search: &str) -> Vec<Vec<String>> {
    const LIMIT: usize = 300;
    let needle = crate::person_names_links::folded(search.trim());
    paths
        .iter()
        .filter(|p| needle.is_empty() || crate::person_names_links::folded(&format_path(p)).contains(&needle))
        .take(LIMIT)
        .cloned()
        .collect()
}

pub fn chooser_title(team_name: &str) -> String {
    let team = team_name.trim();
    if team.is_empty() {
        "Put the names inside".into()
    } else {
        format!("Put “{team}” inside")
    }
}

#[cfg(test)]
mod tests {
    //! Port of SwiftUI `PersonNamesTeamImportTests` (@ 8fce56c6); the language tests live in
    //! `person_names_vocabulary`.
    use super::*;
    use crate::swift_lists::{parse_swift_structured_text, serialize_swift_structured};
    use CategoryLanguage::*;

    fn tree(text: &str) -> Vec<StructuredKeywordNode> {
        parse_swift_structured_text(text)
    }

    fn player(number: u32, name: &str) -> RosterPlayerInput {
        RosterPlayerInput {
            id: format!("p{number}-{name}"),
            number: number.to_string(),
            name: name.to_string(),
        }
    }

    fn staff(name: &str, role: &str) -> StaffMemberInput {
        StaffMemberInput {
            id: format!("s-{name}"),
            name: name.to_string(),
            role: role.to_string(),
        }
    }

    fn brann(staff_members: Vec<StaffMemberInput>) -> Vec<Member> {
        members(
            &[player(10, "Kari Nordmann"), player(7, "Ole Olsen")],
            &staff_members,
        )
    }

    fn brann_default() -> Vec<Member> {
        brann(vec![staff("Per Hansen", "Head coach")])
    }

    fn decisions(rows: &[Row], by_name: &[(&str, Decision)]) -> HashMap<String, Decision> {
        rows.iter()
            .filter_map(|row| {
                by_name
                    .iter()
                    .find(|(n, _)| *n == row.member.name)
                    .map(|(_, d)| (row.id().to_string(), *d))
            })
            .collect()
    }

    fn path(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    fn dest(
        name: &str,
        sport: &str,
        roots: &[StructuredKeywordNode],
        language: CategoryLanguage,
    ) -> Vec<String> {
        proposed_destination(name, sport, roots, language, None)
    }

    #[test]
    fn members_are_players_then_staff_without_blanks_or_repeats() {
        let m = members(
            &[
                player(1, " Kari Nordmann "),
                player(2, ""),
                player(3, "kari nordmann"),
            ],
            &[staff("Per Hansen", "Head coach"), staff("Liv Berg", "  ")],
        );
        let names: Vec<_> = m.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Kari Nordmann", "Per Hansen", "Liv Berg"]);
        let titles: Vec<_> = m.iter().map(|m| m.title.as_deref()).collect();
        assert_eq!(titles, [None, Some("Head coach"), Some("Coach")]);
        assert_eq!(m[0].detail, "#1");
        let staff_flags: Vec<_> = m.iter().map(|m| m.is_staff).collect();
        assert_eq!(staff_flags, [false, true, true]);
    }

    #[test]
    fn automatic_language_follows_the_names_already_in_the_list() {
        use crate::person_names_vocabulary::{CategoryLanguageSetting, detect_language};
        let norwegian = tree("[Idrett]\n\t[Fotball]\n\t\tOle Olsen\n\t[Håndball]\n");
        assert_eq!(detect_language(&norwegian, English), Some(Norwegian));
        let swedish = tree("[Sport]\n\t[Fotboll]\n\t\tOle\n");
        assert_eq!(detect_language(&swedish, English), Some(Swedish));
        let shared = tree("[Sport]\n\tOle Olsen\n");
        assert_eq!(detect_language(&shared, English), Some(English));
        assert_eq!(detect_language(&shared, French), Some(French));
        let unrelated = tree("[Politikk]\n\tKari Nordmann\n");
        assert_eq!(detect_language(&unrelated, English), None);
        assert_eq!(
            CategoryLanguageSetting::Automatic.resolved(&unrelated, Korean),
            Korean
        );
        assert_eq!(
            CategoryLanguageSetting::Fixed(Spanish).resolved(&norwegian, English),
            Spanish
        );
    }

    #[test]
    fn the_setting_round_trips_and_unknown_values_mean_automatic() {
        use crate::person_names_vocabulary::CategoryLanguageSetting as S;
        assert_eq!(S::from_storage_value("nb"), S::Fixed(Norwegian));
        assert_eq!(S::from_storage_value("automatic"), S::Automatic);
        assert_eq!(S::from_storage_value("xx"), S::Automatic);
        assert_eq!(S::Fixed(Korean).storage_value(), "ko");
        assert_eq!(
            CategoryLanguage::from_language_identifier("nn-NO"),
            Some(Norwegian)
        );
        assert_eq!(
            CategoryLanguage::from_language_identifier("zh-Hans"),
            Some(Chinese)
        );
        assert_eq!(CategoryLanguage::from_language_identifier("de"), None);
    }

    #[test]
    fn an_empty_list_gets_sport_sport_team_in_the_chosen_language() {
        assert_eq!(
            dest("Brann", "football", &[], Norwegian),
            path(&["Sport", "Fotball", "Brann"])
        );
        assert_eq!(
            dest("Real Madrid", "football", &[], Spanish),
            path(&["Deportes", "Fútbol", "Real Madrid"])
        );
        assert_eq!(
            dest("Team", "iceHockey", &[], Korean),
            path(&["스포츠", "아이스하키", "Team"])
        );
        assert_eq!(
            dest("Mixed", "other", &[], English),
            path(&["Sport", "Mixed"])
        );
    }

    #[test]
    fn existing_sport_and_top_level_categories_are_reused_in_any_language() {
        let norwegian = tree("[Sport]\n\t[Fotball]\n\t\t[Viking]\n\t\t\tOle Olsen\n");
        assert_eq!(
            dest("Brann", "football", &norwegian, English),
            path(&["Sport", "Fotball", "Brann"])
        );
        let synonym_top = tree("[Idrett]\n\t[Politikk]\n");
        assert_eq!(
            dest("Brann", "handball", &synonym_top, Norwegian),
            path(&["Idrett", "Håndball", "Brann"])
        );
        let english = tree("[Sports]\n\t[Soccer]\n");
        assert_eq!(
            dest("Arsenal", "football", &english, Norwegian),
            path(&["Sports", "Soccer", "Arsenal"])
        );
        let unaccented = tree("[Deportes]\n\t[Futbol]\n");
        assert_eq!(
            dest("Betis", "football", &unaccented, Spanish),
            path(&["Deportes", "Futbol", "Betis"])
        );
    }

    #[test]
    fn a_category_named_like_the_team_is_used_preferring_one_under_the_sport() {
        let list =
            tree("[Sport]\n\t[Håndball]\n\t\t[Brann]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tOle Olsen");
        assert_eq!(
            dest("brann", "football", &list, English),
            path(&["Sport", "Fotball", "Brann"])
        );
        let elsewhere = tree("[Klubber]\n\t[SK Brann]\n\t\t{Brann}\n\t\tOle Olsen\n");
        assert_eq!(
            dest("Brann", "football", &elsewhere, English),
            path(&["Klubber", "SK Brann"])
        );
    }

    #[test]
    fn a_remembered_sport_category_is_used_while_it_exists() {
        let list = tree("[Sport]\n\t[Eliteserien]\n\t\t[Viking]\n\t[Fotball]\n");
        assert_eq!(
            proposed_destination(
                "Brann",
                "football",
                &list,
                Norwegian,
                Some(&path(&["sport", "eliteserien"]))
            ),
            path(&["Sport", "Eliteserien", "Brann"])
        );
        assert_eq!(
            proposed_destination(
                "Brann",
                "football",
                &list,
                Norwegian,
                Some(&path(&["Sport", "OBOS-ligaen"]))
            ),
            path(&["Sport", "Fotball", "Brann"])
        );
    }

    #[test]
    fn path_text_accepts_separators_and_existing_depth_ignores_people() {
        assert_eq!(
            parse_path(" Sport › Fotball>Brann / A-lag "),
            path(&["Sport", "Fotball", "Brann", "A-lag"])
        );
        assert_eq!(format_path(&path(&["Sport", "Fotball"])), "Sport › Fotball");
        let list = tree("[Sport]\n\t[Fotball]\n\t\tBrann\n");
        assert_eq!(
            existing_depth(&path(&["Sport", "Fotball", "Brann"]), &list),
            2
        );
        assert_eq!(existing_depth(&path(&["sport", "fotball"]), &list), 2);
        assert_eq!(existing_depth(&path(&["Politikk"]), &list), 0);
    }

    #[test]
    fn rows_are_new_already_here_or_elsewhere() {
        let list = tree(
            "[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tKari Nordmann\n\t\t[Viking]\n\t\t\tOle Olsen\n[Politikk]\n\tP. Hansen\n\t\t{Per Hansen}\n\tPer Hansen",
        );
        let rows = rows(
            &brann_default(),
            &list,
            &path(&["Sport", "Fotball", "Brann"]),
        );
        let names: Vec<_> = rows.iter().map(|r| r.member.name.as_str()).collect();
        assert_eq!(names, ["Kari Nordmann", "Ole Olsen", "Per Hansen"]);
        assert_eq!(rows[0].state, RowState::AlreadyHere);
        assert!(rows[0].available_decisions().is_empty());
        let (RowState::Elsewhere(ole), RowState::Elsewhere(per)) = (&rows[1].state, &rows[2].state)
        else {
            panic!("expected elsewhere rows");
        };
        let ole_paths: Vec<_> = ole.iter().map(|e| e.path_label()).collect();
        assert_eq!(ole_paths, ["Sport › Fotball › Viking"]);
        assert_eq!(
            rows[1].available_decisions(),
            [Decision::Skip, Decision::MoveHere, Decision::Add]
        );
        assert_eq!(rows[1].default_decision(), Decision::Skip);
        let per_names: Vec<_> = per.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(per_names, ["P. Hansen", "Per Hansen"]);
        assert_eq!(
            rows[2].available_decisions(),
            [Decision::Skip, Decision::Add]
        );

        let empty = super::rows(&brann_default(), &[], &path(&["Sport", "Fotball", "Brann"]));
        assert!(
            empty
                .iter()
                .all(|r| r.state == RowState::New && r.default_decision() == Decision::Add)
        );
    }

    #[test]
    fn the_plans_example_adds_new_people_moves_a_transfer_and_keeps_the_old_category() {
        let list = tree("[Sport]\n\t[Fotball]\n\t\t[Viking]\n\t\t\tOle Olsen\n");
        let destination = path(&["Sport", "Fotball", "Brann"]);
        let rows = rows(&brann_default(), &list, &destination);
        let result = apply(
            &rows,
            &decisions(&rows, &[("Ole Olsen", Decision::MoveHere)]),
            &list,
            &destination,
        );
        assert_eq!(result.added, 2);
        assert_eq!(result.moved, 1);
        assert_eq!(
            serialize_swift_structured(&result.roots),
            "[Sport]\n\t[Fotball]\n\t\t[Viking]\n\t\t[Brann]\n\t\t\tKari Nordmann\n\t\t\tOle Olsen\n\t\t\tPer Hansen\n\t\t\t\t@Head coach\n"
        );
    }

    #[test]
    fn everything_is_created_in_an_empty_list_and_skipped_rows_are_left_out() {
        let destination = path(&["Sport", "Fotball", "Brann"]);
        let rows = rows(&brann_default(), &[], &destination);
        let result = apply(
            &rows,
            &decisions(&rows, &[("Ole Olsen", Decision::Skip)]),
            &[],
            &destination,
        );
        assert_eq!(
            serialize_swift_structured(&result.roots),
            "[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tKari Nordmann\n\t\t\tPer Hansen\n\t\t\t\t@Head coach\n"
        );
    }

    #[test]
    fn moving_picks_the_right_entry_after_a_subtree_and_carries_its_details() {
        let list = tree(
            "[Sport]\n\tFamily\n\t\tChild One\n\t\tChild Two\n\t[Viking]\n\t\tOle Olsen\n\t\t\t{Ole M. Olsen}\n\t\t\t#fotball\n\t\t\tOle's Dog\n[Politikk]\n\tKari Nordmann",
        );
        let destination = path(&["Sport", "Brann"]);
        let m = members(&[player(7, "Ole Olsen")], &[]);
        let rows = rows(&m, &list, &destination);
        let result = apply(
            &rows,
            &decisions(&rows, &[("Ole Olsen", Decision::MoveHere)]),
            &list,
            &destination,
        );
        assert_eq!(
            serialize_swift_structured(&result.roots),
            "[Sport]\n\tFamily\n\t\tChild One\n\t\tChild Two\n\t[Viking]\n\t[Brann]\n\t\tOle Olsen\n\t\t\t{Ole M. Olsen}\n\t\t\t#fotball\n\t\t\tOle's Dog\n[Politikk]\n\tKari Nordmann\n"
        );
    }

    #[test]
    fn add_here_too_keeps_the_namesake_and_a_moved_coach_gets_the_role() {
        let list = tree("[Politikk]\n\tOle Olsen\n[Sport]\n\t[Viking]\n\t\tPer Hansen\n");
        let destination = path(&["Sport", "Brann"]);
        let rows = rows(&brann_default(), &list, &destination);
        let result = apply(
            &rows,
            &decisions(
                &rows,
                &[
                    ("Ole Olsen", Decision::Add),
                    ("Per Hansen", Decision::MoveHere),
                    ("Kari Nordmann", Decision::Skip),
                ],
            ),
            &list,
            &destination,
        );
        assert_eq!(
            serialize_swift_structured(&result.roots),
            "[Politikk]\n\tOle Olsen\n[Sport]\n\t[Viking]\n\t[Brann]\n\t\tOle Olsen\n\t\tPer Hansen\n\t\t\t@Head coach\n"
        );
    }

    #[test]
    fn nothing_chosen_changes_nothing_and_missing_people_are_never_removed() {
        let list =
            tree("[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tKari Nordmann\n\t\t\tRetired Player\n");
        let destination = path(&["Sport", "Fotball", "Brann"]);
        let rows = rows(&brann(vec![]), &list, &destination);
        let none = apply(
            &rows,
            &decisions(&rows, &[("Ole Olsen", Decision::Skip)]),
            &list,
            &destination,
        );
        assert!(!none.changes_something());
        assert_eq!(none.roots, list);
        let some = apply(&rows, &HashMap::new(), &list, &destination);
        assert_eq!(some.added, 1);
        assert_eq!(
            serialize_swift_structured(&some.roots),
            "[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tKari Nordmann\n\t\t\tRetired Player\n\t\t\tOle Olsen\n"
        );
    }

    #[test]
    fn a_person_named_like_a_path_level_is_not_turned_into_a_category() {
        let list = tree("[Sport]\n\tBrann\n");
        let destination = path(&["Sport", "Brann"]);
        let m = members(&[player(1, "Kari Nordmann")], &[]);
        let rows = rows(&m, &list, &destination);
        let result = apply(&rows, &HashMap::new(), &list, &destination);
        assert_eq!(
            serialize_swift_structured(&result.roots),
            "[Sport]\n\tBrann\n\t[Brann]\n\t\tKari Nordmann\n"
        );
    }

    // The preview sheet's decisions (PersonNamesTeamImportSheet refreshRows / summary / caption).

    fn sheet_rows() -> (Vec<Row>, Vec<StructuredKeywordNode>) {
        let roots = crate::swift_lists::parse_swift_structured_text(
            "[Sport]\n\t[Fotball]\n\t\t[Brann]\n\t\t\tOla\n\t\t[Viking]\n\t\t\tKari\n\t\t[Lyn]\n\t\t\tPer\n\t\t[Odd]\n\t\t\tPer\n",
        );
        let roster = ["Ola", "Kari", "Per", "Nils", "Siri"]
            .iter()
            .enumerate()
            .map(|(i, n)| RosterPlayerInput {
                id: format!("p{i}"),
                number: (i + 1).to_string(),
                name: n.to_string(),
            })
            .collect::<Vec<_>>();
        let staff = vec![StaffMemberInput {
            id: "s0".into(),
            name: "Trener".into(),
            role: "".into(),
        }];
        let destination = parse_path("Sport › Fotball › Brann");
        let rows = rows(&members(&roster, &staff), &roots, &destination);
        (rows, roots)
    }

    #[test]
    fn sheet_preselection_summary_and_captions() {
        let (rows, roots) = sheet_rows();
        let mut decisions = HashMap::new();
        refresh_decisions(&rows, &mut decisions, None);
        assert_eq!(counts(&rows, &decisions), (3, 0));
        assert_eq!(summary(3, 0), "Adds 3 names.");

        // Opened from Siri's badge: only Siri is ticked.
        let mut from_badge = HashMap::new();
        refresh_decisions(&rows, &mut from_badge, Some("p4"));
        assert_eq!(from_badge["p4"], Decision::Add);
        assert_eq!(from_badge["p3"], Decision::Skip);
        assert_eq!(from_badge["s0"], Decision::Skip);
        assert_eq!(counts(&rows, &from_badge), (1, 0));

        // A still-valid choice survives a refresh; an invalid one falls back.
        decisions.insert("p1".into(), Decision::MoveHere);
        decisions.insert("p2".into(), Decision::MoveHere);
        refresh_decisions(&rows, &mut decisions, None);
        assert_eq!(decisions["p1"], Decision::MoveHere);
        assert_eq!(decisions["p2"], Decision::Skip, "two Pers: moving one would be a guess");
        assert_eq!(counts(&rows, &decisions), (3, 1));
        assert_eq!(summary(3, 1), "Adds 3 and moves 1.");
        assert_eq!(summary(0, 1), "Moves 1 name.");
        assert_eq!(summary(1, 0), "Adds 1 name.");
        assert_eq!(summary(0, 0), "Nothing to add.");

        let caption_of = |id: &str| caption(rows.iter().find(|r| r.id() == id).unwrap());
        assert_eq!(caption_of("p0"), None, "already here");
        assert_eq!(caption_of("p1").as_deref(), Some("Listed under Sport › Fotball › Viking"));
        assert_eq!(
            caption_of("p2").as_deref(),
            Some("Listed under Sport › Fotball › Lyn; Sport › Fotball › Odd")
        );
        assert_eq!(caption_of("s0").as_deref(), Some("Coach, added as its @title"));
        assert_eq!(decision_label(Decision::Add), "Add here too");

        let here = parse_path("Sport › Fotball › Brann");
        assert_eq!(destination_hint(&here, &roots), "Existing category.");
        assert!(!creates_categories(&here, &roots));
        let new = parse_path("Sport > Håndball > Kolstad");
        assert_eq!(destination_hint(&new, &roots), "Will create Håndball › Kolstad.");
        assert!(creates_categories(&new, &roots));
        assert_eq!(destination_hint(&[], &roots), "Type a category, or choose one.");
    }

    #[test]
    fn choosing_a_category_places_the_team_inside_it() {
        let fotball = vec!["Sport".to_string(), "Fotball".to_string()];
        assert_eq!(placing_team(&fotball, "Brann"), ["Sport", "Fotball", "Brann"]);
        let brann = placing_team(&fotball, "Brann");
        assert_eq!(placing_team(&brann, " brann "), brann);
        assert_eq!(placing_team(&[], "Brann"), ["Brann"]);
        assert_eq!(placing_team(&fotball, ""), fotball);
        let paths = vec![fotball.clone(), brann.clone(), vec!["Politikk".to_string()]];
        assert_eq!(filter_category_paths(&paths, "FOTB").len(), 2);
        assert_eq!(filter_category_paths(&paths, "").len(), 3);
        assert_eq!(chooser_title(""), "Put the names inside");
        assert_eq!(chooser_title("Brann"), "Put “Brann” inside");
    }
}
