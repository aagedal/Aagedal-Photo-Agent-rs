//! Tree edits for the structured list editors in Settings (Person Names and keyword lists):
//! rows addressed by index path, Move Up / Move Down / Delete, and SwiftUI's Move to Category…
//! (`EditableStructuredKeyword.moveDestinations` / `move(into:)` and `MoveToCategorySheet`
//! filtering, SwiftUI @ 8fce56c6).

use crate::person_names_links::folded;
use crate::structured_import::StructuredKeywordNode;

/// Index path of a row from the list's roots.
pub type NodePath = Vec<usize>;

pub fn node_at<'a>(
    roots: &'a [StructuredKeywordNode],
    path: &[usize],
) -> Option<&'a StructuredKeywordNode> {
    let (first, rest) = path.split_first()?;
    let mut node = roots.get(*first)?;
    for idx in rest {
        node = node.children.get(*idx)?;
    }
    Some(node)
}

fn children_at_mut<'a>(
    roots: &'a mut Vec<StructuredKeywordNode>,
    parent: &[usize],
) -> Option<&'a mut Vec<StructuredKeywordNode>> {
    let mut level = roots;
    for idx in parent {
        level = &mut level.get_mut(*idx)?.children;
    }
    Some(level)
}

/// Names of the rows above `path`, outermost first.
pub fn ancestor_names(roots: &[StructuredKeywordNode], path: &[usize]) -> Vec<String> {
    (1..path.len())
        .filter_map(|len| node_at(roots, &path[..len]).map(|n| n.name.clone()))
        .collect()
}

fn is_category(node: &StructuredKeywordNode) -> bool {
    node.non_exportable || !node.children.is_empty()
}

/// Finds a row by its name and the names above it (used when an index path went stale after a
/// reload). Case-sensitive like the tree itself; the first match in tree order wins.
pub fn find_path(
    roots: &[StructuredKeywordNode],
    name: &str,
    ancestors: &[String],
) -> Option<NodePath> {
    let mut level = roots;
    let mut path = Vec::new();
    for ancestor in ancestors {
        let idx = level.iter().position(|n| n.name == *ancestor)?;
        path.push(idx);
        level = &level[idx].children;
    }
    path.push(level.iter().position(|n| n.name == name)?);
    Some(path)
}

/// One choice in Move to Category….
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveDestination {
    /// The new parent; `None` is the top level.
    pub parent: Option<NodePath>,
    pub name: String,
    /// Names of the categories above the destination, outermost first.
    pub path: Vec<String>,
    pub is_container: bool,
}

impl MoveDestination {
    pub fn is_top_level(&self) -> bool {
        self.parent.is_none()
    }

    /// The destination itself included; empty for the top level.
    pub fn full_path(&self) -> Vec<String> {
        if self.is_top_level() {
            return Vec::new();
        }
        let mut path = self.path.clone();
        path.push(self.name.clone());
        path
    }
}

/// SwiftUI `canMove(into:)`: not into itself or its own subtree, and not where it already is.
pub fn can_move(node: &[usize], target: Option<&[usize]>) -> bool {
    if node.is_empty() {
        return false;
    }
    let current_parent = &node[..node.len() - 1];
    match target {
        None => !current_parent.is_empty(),
        Some(target) => target != current_parent && !target.starts_with(node),
    }
}

/// Where `node` can go: the top level first (unless it is already there), then every category
/// and every keyword that already has children, in tree order.
pub fn move_destinations(roots: &[StructuredKeywordNode], node: &[usize]) -> Vec<MoveDestination> {
    let mut out = Vec::new();
    if can_move(node, None) {
        out.push(MoveDestination {
            parent: None,
            name: String::new(),
            path: Vec::new(),
            is_container: true,
        });
    }
    fn walk(
        level: &[StructuredKeywordNode],
        prefix: &mut NodePath,
        names: &mut Vec<String>,
        node: &[usize],
        out: &mut Vec<MoveDestination>,
    ) {
        for (idx, child) in level.iter().enumerate() {
            prefix.push(idx);
            // A node's own subtree can never hold a destination for it.
            if prefix.as_slice() != node {
                if is_category(child) && can_move(node, Some(prefix)) {
                    out.push(MoveDestination {
                        parent: Some(prefix.clone()),
                        name: child.name.clone(),
                        path: names.clone(),
                        is_container: child.non_exportable,
                    });
                }
                names.push(child.name.clone());
                walk(&child.children, prefix, names, node, out);
                names.pop();
            }
            prefix.pop();
        }
    }
    walk(roots, &mut Vec::new(), &mut Vec::new(), node, &mut out);
    out
}

/// Moves the row at `from`, with everything under it, to the end of `target`'s children (`None`
/// = top level). Returns the row's new path, or `None` when the move isn't allowed.
pub fn move_node(
    roots: &mut Vec<StructuredKeywordNode>,
    from: &[usize],
    target: Option<&[usize]>,
) -> Option<NodePath> {
    if !can_move(from, target) || node_at(roots, from).is_none() {
        return None;
    }
    if let Some(target) = target {
        node_at(roots, target)?;
    }
    let (from_idx, from_parent) = from.split_last()?;
    let node = children_at_mut(roots, from_parent)?.remove(*from_idx);
    // Removing the row shifts later siblings (and the target, if it is one of them or below
    // one) up by one at that level.
    let mut target_path: NodePath = target.map(<[usize]>::to_vec).unwrap_or_default();
    if target_path.len() > from_parent.len()
        && target_path.starts_with(from_parent)
        && target_path[from_parent.len()] > *from_idx
    {
        target_path[from_parent.len()] -= 1;
    }
    let level = children_at_mut(roots, &target_path)?;
    level.push(node);
    target_path.push(level.len() - 1);
    Some(target_path)
}

/// Creates a new top-level `[category]` and moves the row into it (the sheet's "New top-level
/// category" choice). The name is flattened to one line; a blank name does nothing.
pub fn move_into_new_category(
    roots: &mut Vec<StructuredKeywordNode>,
    from: &[usize],
    raw_name: &str,
) -> Option<NodePath> {
    let name = sanitized_single_line(raw_name);
    if name.is_empty() || node_at(roots, from).is_none() {
        return None;
    }
    roots.push(StructuredKeywordNode {
        name,
        non_exportable: true,
        ..Default::default()
    });
    let category = vec![roots.len() - 1];
    let moved = move_node(roots, from, Some(&category));
    if moved.is_none() {
        roots.pop();
    }
    moved
}

/// SwiftUI `sanitizedSingleLine`: lines trimmed, blank lines dropped, joined with spaces.
pub fn sanitized_single_line(value: &str) -> String {
    value
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Destinations matching the sheet's search: exact names, then prefixes, then substrings, then
/// matches on the path only, each in tree order. Accents and case are ignored.
pub fn filter_destinations<'a>(
    destinations: &'a [MoveDestination],
    query: &str,
) -> Vec<&'a MoveDestination> {
    let needle = folded(&sanitized_single_line(query));
    if needle.is_empty() {
        return destinations.iter().collect();
    }
    let (mut exact, mut prefix, mut contains, mut path_only) = (vec![], vec![], vec![], vec![]);
    for destination in destinations {
        let name = folded(if destination.is_top_level() {
            "Top Level"
        } else {
            &destination.name
        });
        if name == needle {
            exact.push(destination);
        } else if name.starts_with(&needle) {
            prefix.push(destination);
        } else if name.contains(&needle) {
            contains.push(destination);
        } else if destination.path.iter().any(|p| folded(p).contains(&needle)) {
            path_only.push(destination);
        }
    }
    exact
        .into_iter()
        .chain(prefix)
        .chain(contains)
        .chain(path_only)
        .collect()
}

/// The sheet offers "New top-level category “q”" when no `[category]` already has that name.
pub fn new_category_name(destinations: &[MoveDestination], query: &str) -> Option<String> {
    let name = sanitized_single_line(query);
    if name.is_empty() {
        return None;
    }
    let needle = folded(&name);
    let exists = destinations
        .iter()
        .any(|d| !d.is_top_level() && d.is_container && folded(&d.name) == needle);
    (!exists).then_some(name)
}

/// Feedback after a move: "Moved “X” to the top level." / "Moved “X” to “A › B”."
pub fn moved_feedback(name: &str, destination_full_path: &[String]) -> String {
    if destination_full_path.is_empty() {
        format!("Moved “{name}” to the top level.")
    } else {
        format!("Moved “{name}” to “{}”.", destination_full_path.join(" › "))
    }
}

/// Swaps the row with its previous sibling. Returns the new path.
pub fn move_up(roots: &mut Vec<StructuredKeywordNode>, path: &[usize]) -> Option<NodePath> {
    let (idx, parent) = path.split_last()?;
    if *idx == 0 {
        return None;
    }
    let level = children_at_mut(roots, parent)?;
    if *idx >= level.len() {
        return None;
    }
    level.swap(*idx, idx - 1);
    let mut out = path.to_vec();
    *out.last_mut()? -= 1;
    Some(out)
}

/// Swaps the row with its next sibling. Returns the new path.
pub fn move_down(roots: &mut Vec<StructuredKeywordNode>, path: &[usize]) -> Option<NodePath> {
    let (idx, parent) = path.split_last()?;
    let level = children_at_mut(roots, parent)?;
    if idx + 1 >= level.len() {
        return None;
    }
    level.swap(*idx, idx + 1);
    let mut out = path.to_vec();
    *out.last_mut()? += 1;
    Some(out)
}

/// Removes the row and everything under it.
pub fn delete(
    roots: &mut Vec<StructuredKeywordNode>,
    path: &[usize],
) -> Option<StructuredKeywordNode> {
    let (idx, parent) = path.split_last()?;
    let level = children_at_mut(roots, parent)?;
    (*idx < level.len()).then(|| level.remove(*idx))
}

/// Toggles a row between keyword and `[category]`.
pub fn toggle_category(roots: &mut Vec<StructuredKeywordNode>, path: &[usize]) -> Option<bool> {
    let (idx, parent) = path.split_last()?;
    let node = children_at_mut(roots, parent)?.get_mut(*idx)?;
    node.non_exportable = !node.non_exportable;
    Some(node.non_exportable)
}

/// Number of non-category rows (SwiftUI's "N names" / "N keywords" count).
pub fn leaf_count(roots: &[StructuredKeywordNode]) -> usize {
    roots
        .iter()
        .map(|n| usize::from(!n.non_exportable) + leaf_count(&n.children))
        .sum()
}

/// A visible row in the editor's tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleRow {
    pub path: NodePath,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
}

/// Rows to show: with no search, children of expanded rows; with a search, every row whose
/// name, title or synonym matches (accents and case ignored) plus the rows above it.
pub fn visible_rows(
    roots: &[StructuredKeywordNode],
    is_expanded: &dyn Fn(&[usize]) -> bool,
    search: &str,
) -> Vec<VisibleRow> {
    let needle = folded(search);
    let matches = |n: &StructuredKeywordNode| {
        folded(&n.name).contains(&needle)
            || n.title
                .as_deref()
                .is_some_and(|t| folded(t).contains(&needle))
            || n.synonyms.iter().any(|s| folded(s).contains(&needle))
    };
    fn subtree_matches(
        n: &StructuredKeywordNode,
        matches: &dyn Fn(&StructuredKeywordNode) -> bool,
    ) -> bool {
        matches(n) || n.children.iter().any(|c| subtree_matches(c, matches))
    }
    fn walk(
        level: &[StructuredKeywordNode],
        prefix: &mut NodePath,
        searching: bool,
        is_expanded: &dyn Fn(&[usize]) -> bool,
        matches: &dyn Fn(&StructuredKeywordNode) -> bool,
        out: &mut Vec<VisibleRow>,
    ) {
        for (idx, node) in level.iter().enumerate() {
            if searching && !subtree_matches(node, matches) {
                continue;
            }
            prefix.push(idx);
            let expanded = searching || is_expanded(prefix);
            out.push(VisibleRow {
                path: prefix.clone(),
                depth: prefix.len() - 1,
                has_children: !node.children.is_empty(),
                expanded: expanded && !node.children.is_empty(),
            });
            if expanded {
                walk(&node.children, prefix, searching, is_expanded, matches, out);
            }
            prefix.pop();
        }
    }
    let mut out = Vec::new();
    walk(
        roots,
        &mut Vec::new(),
        !needle.is_empty(),
        is_expanded,
        &matches,
        &mut out,
    );
    out
}

/// True when a row's name or a synonym equals the search (the "In list" badge).
pub fn has_exact_match(roots: &[StructuredKeywordNode], query: &str) -> bool {
    let needle = crate::person_names_links::name_key(query);
    if needle.is_empty() {
        return false;
    }
    fn walk(level: &[StructuredKeywordNode], needle: &str) -> bool {
        level.iter().any(|n| {
            crate::person_names_links::name_key(&n.name) == needle
                || n.synonyms
                    .iter()
                    .any(|s| crate::person_names_links::name_key(s) == needle)
                || walk(&n.children, needle)
        })
    }
    walk(roots, &needle)
}

/// Path of the first row whose name or synonym equals `name` (navigation requests).
pub fn find_by_name(roots: &[StructuredKeywordNode], name: &str) -> Option<NodePath> {
    let needle = crate::person_names_links::name_key(name);
    if needle.is_empty() {
        return None;
    }
    fn walk(
        level: &[StructuredKeywordNode],
        needle: &str,
        prefix: &mut NodePath,
    ) -> Option<NodePath> {
        for (idx, n) in level.iter().enumerate() {
            prefix.push(idx);
            if crate::person_names_links::name_key(&n.name) == needle
                || n.synonyms
                    .iter()
                    .any(|s| crate::person_names_links::name_key(s) == needle)
            {
                return Some(prefix.clone());
            }
            if let Some(found) = walk(&n.children, needle, prefix) {
                return Some(found);
            }
            prefix.pop();
        }
        None
    }
    walk(roots, &needle, &mut Vec::new())
}

// ---------------------------------------------------------------------------
// Row menu edits (SwiftUI `StructuredKeywordEditor` addTopLevel / addChild / addSibling /
// indent / outdent / Convert / cancelRename / strip, and the synonym and title popovers,
// @ 8fce56c6). New rows start with an empty name and open an inline rename.
// ---------------------------------------------------------------------------

fn blank_node(is_category: bool) -> StructuredKeywordNode {
    StructuredKeywordNode {
        non_exportable: is_category,
        ..Default::default()
    }
}

fn node_at_mut<'a>(
    roots: &'a mut Vec<StructuredKeywordNode>,
    path: &[usize],
) -> Option<&'a mut StructuredKeywordNode> {
    let (idx, parent) = path.split_last()?;
    children_at_mut(roots, parent)?.get_mut(*idx)
}

/// Appends an empty top-level row ("Add Name" / "Add Category"). Returns its path.
pub fn add_top_level(roots: &mut Vec<StructuredKeywordNode>, is_category: bool) -> NodePath {
    roots.push(blank_node(is_category));
    vec![roots.len() - 1]
}

/// Appends an empty row under `parent` ("Add Child Name" / "Add Child Category").
pub fn add_child(
    roots: &mut Vec<StructuredKeywordNode>,
    parent: &[usize],
    is_category: bool,
) -> Option<NodePath> {
    let node = node_at_mut(roots, parent)?;
    node.children.push(blank_node(is_category));
    let mut out = parent.to_vec();
    out.push(node.children.len() - 1);
    Some(out)
}

/// Inserts an empty row of the same kind right below `path` ("Add Sibling Below", Return).
pub fn add_sibling_below(
    roots: &mut Vec<StructuredKeywordNode>,
    path: &[usize],
) -> Option<NodePath> {
    let (idx, parent) = path.split_last()?;
    let level = children_at_mut(roots, parent)?;
    let is_category = level.get(*idx)?.non_exportable;
    level.insert(idx + 1, blank_node(is_category));
    let mut out = path.to_vec();
    *out.last_mut()? += 1;
    Some(out)
}

/// "Indent (make child of previous sibling)" needs a previous sibling.
pub fn can_indent(path: &[usize]) -> bool {
    path.last().is_some_and(|idx| *idx > 0)
}

/// "Outdent (move out of parent)" needs a parent other than the list itself.
pub fn can_outdent(path: &[usize]) -> bool {
    path.len() >= 2
}

/// Makes the row the last child of its previous sibling. Returns the new path (the previous
/// sibling is `new_path[..len - 1]`, which the editor expands).
pub fn indent(roots: &mut Vec<StructuredKeywordNode>, path: &[usize]) -> Option<NodePath> {
    if !can_indent(path) {
        return None;
    }
    let (idx, parent) = path.split_last()?;
    let level = children_at_mut(roots, parent)?;
    if *idx >= level.len() {
        return None;
    }
    let node = level.remove(*idx);
    let new_parent = &mut level[idx - 1];
    new_parent.children.push(node);
    let mut out = parent.to_vec();
    out.push(idx - 1);
    out.push(new_parent.children.len() - 1);
    Some(out)
}

/// Moves the row out of its parent, right below the parent. Returns the new path.
pub fn outdent(roots: &mut Vec<StructuredKeywordNode>, path: &[usize]) -> Option<NodePath> {
    if !can_outdent(path) {
        return None;
    }
    let (idx, parent) = path.split_last()?;
    let (parent_idx, grand) = parent.split_last()?;
    let parent_children = &mut node_at_mut(roots, parent)?.children;
    if *idx >= parent_children.len() {
        return None;
    }
    let node = parent_children.remove(*idx);
    let level = children_at_mut(roots, grand)?;
    level.insert(parent_idx + 1, node);
    let mut out = grand.to_vec();
    out.push(parent_idx + 1);
    Some(out)
}

/// Sets the row's name (the inline rename field). Line breaks become spaces.
pub fn rename(roots: &mut Vec<StructuredKeywordNode>, path: &[usize], name: &str) -> Option<()> {
    node_at_mut(roots, path)?.name = sanitized_single_line(name);
    Some(())
}

/// Sets or clears a name's title (Set Title… popover). Categories never carry one.
pub fn set_title(
    roots: &mut Vec<StructuredKeywordNode>,
    path: &[usize],
    title: Option<&str>,
) -> Option<()> {
    let node = node_at_mut(roots, path)?;
    if node.non_exportable {
        return None;
    }
    node.title = crate::structured_import::sanitized_structured_title(title);
    Some(())
}

/// Adds a synonym unless it is blank or already listed (case-insensitive). Returns whether the
/// list changed.
pub fn add_synonym(
    roots: &mut Vec<StructuredKeywordNode>,
    path: &[usize],
    synonym: &str,
) -> Option<bool> {
    let node = node_at_mut(roots, path)?;
    let trimmed = synonym.trim();
    if trimmed.is_empty() {
        return Some(false);
    }
    let lower = trimmed.to_lowercase();
    if node.synonyms.iter().any(|s| s.to_lowercase() == lower) {
        return Some(false);
    }
    node.synonyms.push(trimmed.to_string());
    Some(true)
}

/// Removes the synonym at `index`.
pub fn remove_synonym(
    roots: &mut Vec<StructuredKeywordNode>,
    path: &[usize],
    index: usize,
) -> Option<String> {
    let node = node_at_mut(roots, path)?;
    (index < node.synonyms.len()).then(|| node.synonyms.remove(index))
}

/// "Convert to Name" / "Convert to Category". A row that becomes a category loses its title.
/// Returns whether the row is now a category.
pub fn convert_kind(roots: &mut Vec<StructuredKeywordNode>, path: &[usize]) -> Option<bool> {
    let node = node_at_mut(roots, path)?;
    node.non_exportable = !node.non_exportable;
    if node.non_exportable {
        node.title = None;
    }
    Some(node.non_exportable)
}

/// Ending a rename with Esc removes a row that was never named and has nothing under it (the
/// leftover of an aborted add). Returns whether the row was removed.
pub fn remove_if_unnamed_leaf(roots: &mut Vec<StructuredKeywordNode>, path: &[usize]) -> bool {
    let removable = node_at(roots, path)
        .is_some_and(|n| n.name.trim().is_empty() && n.children.is_empty());
    removable && delete(roots, path).is_some()
}

/// The tree as saved: names, synonyms and related keywords made single-line, blank ones dropped
/// (an unnamed row's children move up into its place), titles kept only on names.
pub fn cleaned_for_save(roots: &[StructuredKeywordNode]) -> Vec<StructuredKeywordNode> {
    fn strip(node: &StructuredKeywordNode) -> Vec<StructuredKeywordNode> {
        let name = sanitized_single_line(&node.name);
        let children: Vec<StructuredKeywordNode> = node.children.iter().flat_map(strip).collect();
        if name.is_empty() {
            return children;
        }
        let clean = |values: &[String]| -> Vec<String> {
            values
                .iter()
                .map(|v| sanitized_single_line(v))
                .filter(|v| !v.is_empty())
                .collect()
        };
        vec![StructuredKeywordNode {
            name,
            non_exportable: node.non_exportable,
            title: if node.non_exportable {
                None
            } else {
                crate::structured_import::sanitized_structured_title(node.title.as_deref())
            },
            synonyms: clean(&node.synonyms),
            related_keywords: clean(&node.related_keywords),
            children,
        }]
    }
    roots.iter().flat_map(strip).collect()
}

#[cfg(test)]
mod tests {
    //! Port of SwiftUI `EditableStructuredKeywordMoveTests` (@ 8fce56c6), plus index-path checks.
    use super::*;
    use crate::swift_lists::{parse_swift_structured_text, serialize_swift_structured};

    const SAMPLE: &str = "[Sport]\n\t[Fotball]\n\t\t[Viking]\n\t\t\tOle Olsen\n\t\t\t\t@Spiss\n\t\t\t\t{Ole M. Olsen}\n\t\t\t\t#fotball\n\t\t[Brann]\n[Politikk]\n\tNorway\n\t\tKari Nordmann\n[Empty]\n\n";

    fn tree() -> Vec<StructuredKeywordNode> {
        parse_swift_structured_text(SAMPLE)
    }

    fn path_of(roots: &[StructuredKeywordNode], names: &[&str]) -> NodePath {
        let names: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        let (last, ancestors) = names.split_last().unwrap();
        find_path(roots, last, ancestors).unwrap()
    }

    #[test]
    fn destinations_list_the_top_level_every_category_and_keywords_with_children() {
        let roots = tree();
        let ole = path_of(&roots, &["Sport", "Fotball", "Viking", "Ole Olsen"]);
        let destinations = move_destinations(&roots, &ole);
        let top: Vec<_> = destinations.iter().map(|d| d.is_top_level()).collect();
        assert_eq!(top, [true, false, false, false, false, false, false]);
        let names: Vec<_> = destinations[1..].iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            ["Sport", "Fotball", "Brann", "Politikk", "Norway", "Empty"]
        );
        let brann = destinations.iter().find(|d| d.name == "Brann").unwrap();
        assert_eq!(brann.path, ["Sport", "Fotball"]);
        assert_eq!(brann.full_path(), ["Sport", "Fotball", "Brann"]);
    }

    #[test]
    fn a_category_cant_move_into_itself_its_subcategories_or_where_it_already_is() {
        let mut roots = tree();
        let sport = path_of(&roots, &["Sport"]);
        let fotball = path_of(&roots, &["Sport", "Fotball"]);
        let names: Vec<_> = move_destinations(&roots, &sport)
            .iter()
            .map(|d| d.name.clone())
            .collect();
        assert_eq!(names, ["Politikk", "Norway", "Empty"]);
        assert!(
            !move_destinations(&roots, &sport)
                .iter()
                .any(|d| d.is_top_level())
        );
        assert!(!can_move(&sport, Some(&sport)));
        assert!(!can_move(&sport, Some(&fotball)));
        assert!(!can_move(&sport, None));
        assert!(!can_move(&[], Some(&sport)));
        assert_eq!(move_node(&mut roots, &sport, Some(&fotball)), None);
        assert_eq!(roots, tree());
    }

    #[test]
    fn moving_carries_the_whole_subtree_and_appends_it_to_the_destination() {
        let mut roots = tree();
        let viking = path_of(&roots, &["Sport", "Fotball", "Viking"]);
        let politikk = path_of(&roots, &["Politikk"]);
        let moved = move_node(&mut roots, &viking, Some(&politikk)).unwrap();
        assert_eq!(ancestor_names(&roots, &moved), ["Politikk"]);
        let politikk_children: Vec<_> = roots[1].children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(politikk_children, ["Norway", "Viking"]);
        assert_eq!(
            serialize_swift_structured(&roots),
            "[Sport]\n\t[Fotball]\n\t\t[Brann]\n[Politikk]\n\tNorway\n\t\tKari Nordmann\n\t[Viking]\n\t\tOle Olsen\n\t\t\t@Spiss\n\t\t\t{Ole M. Olsen}\n\t\t\t#fotball\n[Empty]\n"
        );
    }

    #[test]
    fn a_nested_row_can_move_to_the_top_level_and_into_an_empty_category() {
        let mut roots = tree();
        let kari = path_of(&roots, &["Politikk", "Norway", "Kari Nordmann"]);
        let top = move_destinations(&roots, &kari).remove(0);
        assert!(top.is_top_level());
        assert!(top.full_path().is_empty());
        let moved = move_node(&mut roots, &kari, None).unwrap();
        assert_eq!(moved, vec![roots.len() - 1]);
        assert!(ancestor_names(&roots, &moved).is_empty());
        let empty = path_of(&roots, &["Empty"]);
        let moved = move_node(&mut roots, &moved, Some(&empty)).unwrap();
        assert_eq!(ancestor_names(&roots, &moved), ["Empty"]);
        assert_eq!(node_at(&roots, &moved).unwrap().name, "Kari Nordmann");
    }

    #[test]
    fn moving_a_row_into_a_later_sibling_adjusts_the_target_index() {
        let mut roots = tree();
        // Sport (0) into Empty (2): removing Sport shifts Empty to index 1.
        let moved = move_node(&mut roots, &[0], Some(&[2])).unwrap();
        assert_eq!(moved, vec![1, 0]);
        assert_eq!(node_at(&roots, &moved).unwrap().name, "Sport");
        // A nested target below a later sibling shifts too.
        let mut roots = tree();
        let viking = path_of(&roots, &["Sport", "Fotball", "Viking"]);
        let politikk_norway = path_of(&roots, &["Politikk", "Norway"]);
        let moved = move_node(&mut roots, &[0], Some(&politikk_norway)).unwrap();
        assert_eq!(ancestor_names(&roots, &moved), ["Politikk", "Norway"]);
        assert_eq!(viking, vec![0, 0, 0]);
    }

    #[test]
    fn new_top_level_category_and_sheet_filtering() {
        let mut roots = tree();
        let kari = path_of(&roots, &["Politikk", "Norway", "Kari Nordmann"]);
        let destinations = move_destinations(&roots, &kari);
        // Exact, then prefix, then contains, then path-only, accents ignored.
        let hits: Vec<_> = filter_destinations(&destinations, "fot")
            .iter()
            .map(|d| d.name.clone())
            .collect();
        assert_eq!(hits, ["Fotball", "Viking", "Brann"]);
        let top: Vec<_> = filter_destinations(&destinations, "top level")
            .iter()
            .map(|d| d.is_top_level())
            .collect();
        assert_eq!(top, [true]);
        assert_eq!(new_category_name(&destinations, "empty"), None);
        // Norway is a keyword with children, not a [category], so a new one may be made.
        assert_eq!(
            new_category_name(&destinations, " Norway "),
            Some("Norway".to_string())
        );
        assert_eq!(new_category_name(&destinations, "  "), None);
        let moved = move_into_new_category(&mut roots, &kari, "Ny\nkategori").unwrap();
        assert_eq!(ancestor_names(&roots, &moved), ["Ny kategori"]);
        assert!(roots.last().unwrap().non_exportable);
        assert_eq!(
            moved_feedback("Kari", &["Ny kategori".to_string()]),
            "Moved “Kari” to “Ny kategori”."
        );
        assert_eq!(
            moved_feedback("Kari", &[]),
            "Moved “Kari” to the top level."
        );
    }

    #[test]
    fn up_down_delete_rows_and_search() {
        let mut roots = tree();
        assert_eq!(move_down(&mut roots, &[0]), Some(vec![1]));
        assert_eq!(roots[1].name, "Sport");
        assert_eq!(move_up(&mut roots, &[1]), Some(vec![0]));
        assert_eq!(move_up(&mut roots, &[0]), None);
        assert_eq!(move_down(&mut roots, &[2]), None);
        assert_eq!(delete(&mut roots, &[2]).unwrap().name, "Empty");
        assert_eq!(leaf_count(&tree()), 3);
        let rows = visible_rows(&tree(), &|_| false, "");
        assert_eq!(rows.len(), 3);
        let rows = visible_rows(&tree(), &|_| false, "spiss");
        let names: Vec<_> = rows
            .iter()
            .map(|r| node_at(&tree(), &r.path).unwrap().name.clone())
            .collect();
        assert_eq!(names, ["Sport", "Fotball", "Viking", "Ole Olsen"]);
        assert!(has_exact_match(&tree(), "ole m. olsen"));
        assert!(!has_exact_match(&tree(), "Ole"));
        assert_eq!(find_by_name(&tree(), "kari nordmann"), Some(vec![1, 0, 0]));
    }

    // Row menu edits (StructuredKeywordEditor addChild / addSibling / indent / outdent /
    // Convert / cancelRename / strip).

    fn names(level: &[StructuredKeywordNode]) -> Vec<&str> {
        level.iter().map(|n| n.name.as_str()).collect()
    }

    #[test]
    fn adding_rows_inserts_blank_nodes_of_the_right_kind() {
        let mut roots = tree();
        let top = add_top_level(&mut roots, false);
        assert_eq!(top, [3]);
        assert!(roots[3].name.is_empty() && !roots[3].non_exportable);
        let cat = add_top_level(&mut roots, true);
        assert!(roots[cat[0]].non_exportable);

        let viking = path_of(&roots, &["Sport", "Fotball", "Viking"]);
        let child = add_child(&mut roots, &viking, false).unwrap();
        assert_eq!(child, [0, 0, 0, 1]);
        assert!(node_at(&roots, &child).unwrap().name.is_empty());

        // A sibling takes the kind of the row it is added below and lands right after it.
        let brann = path_of(&roots, &["Sport", "Fotball", "Brann"]);
        let sibling = add_sibling_below(&mut roots, &viking).unwrap();
        assert_eq!(sibling, [0, 0, 1]);
        assert!(node_at(&roots, &sibling).unwrap().non_exportable);
        assert_eq!(node_at(&roots, &[0, 0, 2]).unwrap().name, "Brann");
        assert_ne!(brann, [0, 0, 2]);
    }

    #[test]
    fn indent_appends_to_the_previous_sibling_and_outdent_inserts_after_the_parent() {
        let mut roots = tree();
        let brann = path_of(&roots, &["Sport", "Fotball", "Brann"]);
        assert!(can_indent(&brann));
        let moved = indent(&mut roots, &brann).unwrap();
        assert_eq!(moved, [0, 0, 0, 1]);
        assert_eq!(names(&roots[0].children[0].children[0].children), ["Ole Olsen", "Brann"]);

        // The first row of a level has no previous sibling.
        assert!(!can_indent(&[0]));
        assert_eq!(indent(&mut roots, &[0]), None);

        let back = outdent(&mut roots, &moved).unwrap();
        assert_eq!(back, [0, 0, 1]);
        assert_eq!(names(&roots[0].children[0].children), ["Viking", "Brann"]);

        // Top-level rows have nowhere to go.
        assert!(!can_outdent(&[1]));
        assert_eq!(outdent(&mut roots, &[1]), None);

        // Outdenting from the first level of a category lands right below that category.
        let norway = path_of(&roots, &["Politikk", "Norway"]);
        assert_eq!(outdent(&mut roots, &norway).unwrap(), [2]);
        assert_eq!(names(&roots), ["Sport", "Politikk", "Norway", "Empty"]);
    }

    #[test]
    fn titles_synonyms_and_conversion_follow_the_editor_rules() {
        let mut roots = tree();
        let kari = path_of(&roots, &["Politikk", "Norway", "Kari Nordmann"]);
        set_title(&mut roots, &kari, Some("  statsminister\n ")).unwrap();
        assert_eq!(node_at(&roots, &kari).unwrap().title.as_deref(), Some("statsminister"));
        set_title(&mut roots, &kari, Some("   ")).unwrap();
        assert_eq!(node_at(&roots, &kari).unwrap().title, None);
        // Categories never carry a title.
        assert_eq!(set_title(&mut roots, &[0], Some("x")), None);

        assert_eq!(add_synonym(&mut roots, &kari, " K. Nordmann "), Some(true));
        assert_eq!(add_synonym(&mut roots, &kari, "k. nordmann"), Some(false));
        assert_eq!(add_synonym(&mut roots, &kari, "  "), Some(false));
        assert_eq!(node_at(&roots, &kari).unwrap().synonyms, ["K. Nordmann"]);
        assert_eq!(remove_synonym(&mut roots, &kari, 0).as_deref(), Some("K. Nordmann"));

        let ole = path_of(&roots, &["Sport", "Fotball", "Viking", "Ole Olsen"]);
        assert_eq!(convert_kind(&mut roots, &ole), Some(true));
        assert_eq!(node_at(&roots, &ole).unwrap().title, None);
        assert_eq!(convert_kind(&mut roots, &ole), Some(false));

        rename(&mut roots, &ole, "Ole\n  Olsen ").unwrap();
        assert_eq!(node_at(&roots, &ole).unwrap().name, "Ole Olsen");
    }

    #[test]
    fn cancelling_a_rename_removes_only_unnamed_leaves() {
        let mut roots = tree();
        let blank = add_top_level(&mut roots, false);
        assert!(remove_if_unnamed_leaf(&mut roots, &blank));
        assert_eq!(roots.len(), 3);
        // A named row, or an unnamed one with children, stays.
        assert!(!remove_if_unnamed_leaf(&mut roots, &[0]));
        roots[2].name.clear();
        roots[2].children.push(StructuredKeywordNode {
            name: "Kid".into(),
            ..Default::default()
        });
        assert!(!remove_if_unnamed_leaf(&mut roots, &[2]));
    }

    #[test]
    fn saving_drops_unnamed_rows_and_lifts_their_children() {
        let mut roots = tree();
        let viking = path_of(&roots, &["Sport", "Fotball", "Viking"]);
        rename(&mut roots, &viking, "  ").unwrap();
        let blank = add_top_level(&mut roots, false);
        add_synonym(&mut roots, &[0, 0, 0, 0], "x").unwrap();
        roots[blank[0]].title = Some("orphan".into());
        roots[0].title = Some("category title".into());
        let cleaned = cleaned_for_save(&roots);
        assert_eq!(names(&cleaned), ["Sport", "Politikk", "Empty"]);
        assert_eq!(cleaned[0].title, None);
        // Ole Olsen moved up into Viking's place, keeping his title and synonyms.
        assert_eq!(names(&cleaned[0].children[0].children), ["Ole Olsen", "Brann"]);
        let ole = &cleaned[0].children[0].children[0];
        assert_eq!(ole.title.as_deref(), Some("Spiss"));
        assert_eq!(ole.synonyms, ["Ole M. Olsen", "x"]);
        assert_eq!(
            serialize_swift_structured(&cleaned_for_save(&tree())),
            serialize_swift_structured(&tree())
        );
    }
}
