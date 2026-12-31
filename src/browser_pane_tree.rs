//! Bridge-style browser layout: tab groups arranged in nested splits. A port of SwiftUI's
//! `BrowserPaneTree` (Models/BrowserPaneTree.swift).
//!
//! A value type with pure operations: the app owns the pane state (folder, photos, selection)
//! and this owns only where each pane sits. Every operation keeps the tree normalized: no empty
//! groups, no splits with fewer than two children, and no split directly nested in a split of
//! the same axis.
//!
//! Pane, group and split ids are SwiftUI-style uppercase UUID strings, so the tree maps 1:1
//! onto `browserPaneSession.v1` (see [`crate::browser_pane_session`]).

use crate::swift_codable::new_uuid;

/// Identity of one browser pane (its persisted UUID).
pub type PaneId = String;

/// Direction of a split: `Horizontal` lays children out side by side, `Vertical` stacks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneAxis {
    Horizontal,
    Vertical,
}

impl PaneAxis {
    /// SwiftUI `BrowserPaneAxis` raw value.
    pub fn raw(self) -> &'static str {
        match self {
            PaneAxis::Horizontal => "horizontal",
            PaneAxis::Vertical => "vertical",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw {
            "horizontal" => Some(PaneAxis::Horizontal),
            "vertical" => Some(PaneAxis::Vertical),
            _ => None,
        }
    }
}

/// Where a dragged tab lands relative to a tab group. The four edges split the group;
/// `Center` adds the tab to the group (SwiftUI `BrowserPaneDropEdge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropEdge {
    Leading,
    Trailing,
    Top,
    Bottom,
    Center,
}

impl DropEdge {
    pub fn split_axis(self) -> Option<PaneAxis> {
        match self {
            DropEdge::Leading | DropEdge::Trailing => Some(PaneAxis::Horizontal),
            DropEdge::Top | DropEdge::Bottom => Some(PaneAxis::Vertical),
            DropEdge::Center => None,
        }
    }

    /// The new group goes before the target (left / above) rather than after it.
    pub fn inserts_before(self) -> bool {
        matches!(self, DropEdge::Leading | DropEdge::Top)
    }
}

/// A set of panes shown as tabs in one rectangle; exactly one is visible.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneGroup {
    pub id: String,
    pub pane_ids: Vec<PaneId>,
    pub selected: PaneId,
}

impl PaneGroup {
    /// A group of `pane_ids` (must be non-empty). An unknown `selected` falls back to the
    /// first pane, like SwiftUI's initializer.
    pub fn new(id: String, pane_ids: Vec<PaneId>, selected: Option<PaneId>) -> Self {
        debug_assert!(!pane_ids.is_empty(), "A pane group needs at least one pane");
        let selected = selected
            .filter(|s| pane_ids.contains(s))
            .or_else(|| pane_ids.first().cloned())
            .unwrap_or_default();
        Self { id, pane_ids, selected }
    }
}

/// Children laid out along one axis; `fractions` (same count, summing to 1) size them.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneSplit {
    pub id: String,
    pub axis: PaneAxis,
    pub children: Vec<PaneNode>,
    pub fractions: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PaneNode {
    Group(PaneGroup),
    Split(PaneSplit),
}

impl PaneNode {
    pub fn id(&self) -> &str {
        match self {
            PaneNode::Group(g) => &g.id,
            PaneNode::Split(s) => &s.id,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaneTree {
    root: PaneNode,
}

impl PaneTree {
    pub fn single(pane: PaneId) -> Self {
        Self {
            root: PaneNode::Group(PaneGroup::new(new_uuid(), vec![pane], None)),
        }
    }

    pub fn from_root(root: PaneNode) -> Self {
        Self { root: normalized(root) }
    }

    pub fn root(&self) -> &PaneNode {
        &self.root
    }

    // MARK: Queries

    /// Every group, in reading order (leading/top first).
    pub fn groups(&self) -> Vec<&PaneGroup> {
        fn walk<'a>(node: &'a PaneNode, out: &mut Vec<&'a PaneGroup>) {
            match node {
                PaneNode::Group(g) => out.push(g),
                PaneNode::Split(s) => s.children.iter().for_each(|c| walk(c, out)),
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    /// Every pane, in reading order.
    pub fn pane_ids(&self) -> Vec<PaneId> {
        self.groups().into_iter().flat_map(|g| g.pane_ids.iter().cloned()).collect()
    }

    /// The selected (on-screen) pane of every group.
    pub fn visible_pane_ids(&self) -> Vec<PaneId> {
        self.groups().into_iter().map(|g| g.selected.clone()).collect()
    }

    pub fn pane_count(&self) -> usize {
        self.groups().iter().map(|g| g.pane_ids.len()).sum()
    }

    pub fn group_count(&self) -> usize {
        self.groups().len()
    }

    /// True when the browser is a single group holding a single pane — the classic browser.
    pub fn is_single_pane(&self) -> bool {
        matches!(&self.root, PaneNode::Group(g) if g.pane_ids.len() == 1)
    }

    pub fn group_containing(&self, pane: &str) -> Option<&PaneGroup> {
        self.groups().into_iter().find(|g| g.pane_ids.iter().any(|p| p == pane))
    }

    pub fn group_with_id(&self, id: &str) -> Option<&PaneGroup> {
        self.groups().into_iter().find(|g| g.id == id)
    }

    pub fn contains(&self, pane: &str) -> bool {
        self.group_containing(pane).is_some()
    }

    // MARK: Mutations

    /// Bring `pane` to the front of its group.
    pub fn select(&mut self, pane: &str) {
        let Some(id) = self.group_containing(pane).map(|g| g.id.clone()) else {
            return;
        };
        self.update_group(&id, |g| g.selected = pane.to_string());
    }

    /// Add a pane that isn't in the tree yet as a tab of `group_id` (selected).
    /// `index` = tab position; `None` appends.
    pub fn add_tab(&mut self, pane: PaneId, group_id: &str, index: Option<usize>) {
        if self.contains(&pane) {
            return;
        }
        self.update_group(group_id, |g| {
            let position = index.unwrap_or(g.pane_ids.len()).min(g.pane_ids.len());
            g.pane_ids.insert(position, pane.clone());
            g.selected = pane.clone();
        });
    }

    /// Put a pane that isn't in the tree yet into a new group beside `group_id`.
    pub fn split(&mut self, pane: PaneId, group_id: &str, edge: DropEdge) {
        if self.contains(&pane) {
            return;
        }
        let Some(axis) = edge.split_axis() else {
            self.add_tab(pane, group_id, None);
            return;
        };
        let new_group = PaneNode::Group(PaneGroup::new(new_uuid(), vec![pane], None));
        let root = std::mem::replace(&mut self.root, placeholder());
        self.root = normalized(inserting(new_group, group_id, axis, edge.inserts_before(), root));
    }

    /// Remove a pane. Its group disappears when it was the last tab, and the surrounding split
    /// collapses when only one child is left. The last pane can't be removed.
    pub fn remove(&mut self, pane: &str) {
        if !self.contains(pane) || self.pane_count() <= 1 {
            return;
        }
        let root = std::mem::replace(&mut self.root, placeholder());
        match removing(pane, root.clone()) {
            Some(pruned) => self.root = normalized(pruned),
            None => self.root = root,
        }
    }

    /// Drag and drop: move an existing pane onto `group_id` at `edge`. `Center` makes it a tab
    /// of that group (at `tab_index`, or appended); an edge splits the group. Returns false
    /// when the drop leaves the layout unchanged.
    pub fn move_pane(
        &mut self,
        pane: &str,
        group_id: &str,
        edge: DropEdge,
        tab_index: Option<usize>,
    ) -> bool {
        let (Some(source), Some(target)) = (
            self.group_containing(pane).cloned(),
            self.group_with_id(group_id).cloned(),
        ) else {
            return false;
        };

        if source.id == target.id {
            if edge == DropEdge::Center {
                // Reorder within the tab bar.
                let Some(from) = source.pane_ids.iter().position(|p| p == pane) else {
                    return false;
                };
                let mut to = tab_index.unwrap_or(source.pane_ids.len()).min(source.pane_ids.len());
                if to > from {
                    to -= 1;
                }
                if to == from {
                    self.select(pane);
                    return false;
                }
                let pane = pane.to_string();
                self.update_group(group_id, |g| {
                    g.pane_ids.remove(from);
                    g.pane_ids.insert(to, pane.clone());
                    g.selected = pane.clone();
                });
                return true;
            }
            // Splitting a group by its own only tab would just recreate it.
            if source.pane_ids.len() <= 1 {
                return false;
            }
        }

        let before = self.clone();
        // Removing the pane can't delete the target group: either it's a different group, or
        // (same group) it still holds the other tabs.
        let root = std::mem::replace(&mut self.root, placeholder());
        self.root = match removing(pane, root.clone()) {
            Some(pruned) => normalized(pruned),
            None => root,
        };
        if edge == DropEdge::Center {
            self.add_tab(pane.to_string(), group_id, tab_index);
        } else {
            self.split(pane.to_string(), group_id, edge);
        }
        *self != before
    }

    /// Gather every pane into one tab group, keeping `selected` in front.
    pub fn merge_all_into_tabs(&mut self, selected: Option<&str>) {
        let all = self.pane_ids();
        if all.is_empty() {
            return;
        }
        let keep_id = self.groups().first().map(|g| g.id.clone()).unwrap_or_else(new_uuid);
        self.root = PaneNode::Group(PaneGroup::new(keep_id, all, selected.map(str::to_string)));
    }

    /// Resize the children of split `split_id`. Ignored when the count doesn't match.
    pub fn set_fractions(&mut self, fractions: &[f64], split_id: &str) {
        fn walk(node: &mut PaneNode, fractions: &[f64], split_id: &str) {
            if let PaneNode::Split(s) = node {
                for child in &mut s.children {
                    walk(child, fractions, split_id);
                }
                if s.id == split_id && fractions.len() == s.children.len() {
                    s.fractions = normalized_fractions(fractions);
                }
            }
        }
        walk(&mut self.root, fractions, split_id);
    }

    /// The split with `split_id`, if any.
    pub fn split_with_id(&self, split_id: &str) -> Option<&PaneSplit> {
        fn find<'a>(node: &'a PaneNode, id: &str) -> Option<&'a PaneSplit> {
            match node {
                PaneNode::Group(_) => None,
                PaneNode::Split(s) if s.id == id => Some(s),
                PaneNode::Split(s) => s.children.iter().find_map(|c| find(c, id)),
            }
        }
        find(&self.root, split_id)
    }

    fn update_group(&mut self, id: &str, change: impl Fn(&mut PaneGroup)) {
        fn walk(node: &mut PaneNode, id: &str, change: &dyn Fn(&mut PaneGroup)) {
            match node {
                PaneNode::Group(g) if g.id == id => change(g),
                PaneNode::Group(_) => {}
                PaneNode::Split(s) => s.children.iter_mut().for_each(|c| walk(c, id, change)),
            }
        }
        walk(&mut self.root, id, &change);
    }
}

fn placeholder() -> PaneNode {
    PaneNode::Group(PaneGroup { id: String::new(), pane_ids: Vec::new(), selected: String::new() })
}

/// Insert `new_node` next to the group `group_id`. Joins the parent split when its axis
/// matches (taking half of the target's share), otherwise wraps the target in a new split.
fn inserting(new_node: PaneNode, group_id: &str, axis: PaneAxis, before: bool, node: PaneNode) -> PaneNode {
    match node {
        PaneNode::Group(g) => {
            if g.id != group_id {
                return PaneNode::Group(g);
            }
            let target = PaneNode::Group(g);
            PaneNode::Split(PaneSplit {
                id: new_uuid(),
                axis,
                children: if before { vec![new_node, target] } else { vec![target, new_node] },
                fractions: vec![0.5, 0.5],
            })
        }
        PaneNode::Split(mut s) => {
            if s.axis == axis
                && let Some(index) = s
                    .children
                    .iter()
                    .position(|c| matches!(c, PaneNode::Group(g) if g.id == group_id))
            {
                let half = s.fractions.get(index).copied().unwrap_or(0.5) / 2.0;
                if let Some(f) = s.fractions.get_mut(index) {
                    *f = half;
                }
                let insert_at = if before { index } else { index + 1 };
                s.children.insert(insert_at, new_node);
                s.fractions.insert(insert_at.min(s.fractions.len()), half);
                return PaneNode::Split(s);
            }
            // Only the subtree holding the target can change; others pass through untouched.
            let mut new_node = Some(new_node);
            s.children = s
                .children
                .into_iter()
                .map(|child| {
                    if new_node.is_some() && node_contains_group(&child, group_id) {
                        inserting(new_node.take().unwrap(), group_id, axis, before, child)
                    } else {
                        child
                    }
                })
                .collect();
            PaneNode::Split(s)
        }
    }
}

fn node_contains_group(node: &PaneNode, group_id: &str) -> bool {
    match node {
        PaneNode::Group(g) => g.id == group_id,
        PaneNode::Split(s) => s.children.iter().any(|c| node_contains_group(c, group_id)),
    }
}

/// The node without `pane`, or `None` when nothing is left of it.
fn removing(pane: &str, node: PaneNode) -> Option<PaneNode> {
    match node {
        PaneNode::Group(mut g) => {
            let Some(index) = g.pane_ids.iter().position(|p| p == pane) else {
                return Some(PaneNode::Group(g));
            };
            g.pane_ids.remove(index);
            if g.pane_ids.is_empty() {
                return None;
            }
            if g.selected == pane {
                // Like a browser: show the neighbour that slid into the closed tab's place.
                g.selected = g.pane_ids[index.min(g.pane_ids.len() - 1)].clone();
            }
            Some(PaneNode::Group(g))
        }
        PaneNode::Split(mut s) => {
            let mut children = Vec::new();
            let mut fractions = Vec::new();
            for (child, fraction) in s.children.into_iter().zip(s.fractions.iter().copied()) {
                if let Some(kept) = removing(pane, child) {
                    children.push(kept);
                    fractions.push(fraction);
                }
            }
            if children.is_empty() {
                return None;
            }
            s.children = children;
            s.fractions = fractions;
            Some(PaneNode::Split(s))
        }
    }
}

/// Collapse single-child splits and flatten same-axis nesting.
pub(crate) fn normalized(node: PaneNode) -> PaneNode {
    let PaneNode::Split(mut s) = node else {
        return node;
    };
    let mut children = Vec::new();
    let mut fractions = Vec::new();
    let source_fractions = if s.fractions.len() == s.children.len() {
        s.fractions.clone()
    } else {
        vec![1.0; s.children.len()]
    };
    for (child, fraction) in s.children.into_iter().map(normalized).zip(source_fractions) {
        match child {
            PaneNode::Split(inner) if inner.axis == s.axis => {
                let inner_fractions = normalized_fractions(&inner.fractions);
                children.extend(inner.children);
                fractions.extend(inner_fractions.into_iter().map(|f| f * fraction));
            }
            other => {
                children.push(other);
                fractions.push(fraction);
            }
        }
    }
    if children.len() == 1 {
        return children.pop().unwrap();
    }
    s.children = children;
    s.fractions = normalized_fractions(&fractions);
    PaneNode::Split(s)
}

/// Positive, finite fractions scaled to sum to 1 (SwiftUI `normalizedFractions`).
pub(crate) fn normalized_fractions(fractions: &[f64]) -> Vec<f64> {
    if fractions.is_empty() {
        return Vec::new();
    }
    let positive: Vec<f64> = fractions
        .iter()
        .map(|f| if f.is_finite() { f.max(0.0001) } else { 0.0001 })
        .collect();
    let total: f64 = positive.iter().sum();
    if total <= 0.0 {
        return vec![1.0 / fractions.len() as f64; fractions.len()];
    }
    positive.into_iter().map(|f| f / total).collect()
}

#[cfg(test)]
mod tests {
    //! Ported from SwiftUI's BrowserPaneTreeTests.
    use super::*;

    fn ids() -> Vec<PaneId> {
        (0..6).map(|i| format!("P{i}")).collect()
    }

    fn group_id(tree: &PaneTree, pane: &str) -> String {
        tree.group_containing(pane).unwrap().id.clone()
    }

    fn root_split(tree: &PaneTree) -> Option<&PaneSplit> {
        match tree.root() {
            PaneNode::Split(s) => Some(s),
            _ => None,
        }
    }

    #[test]
    fn starts_as_single_pane() {
        let ids = ids();
        let tree = PaneTree::single(ids[0].clone());
        assert!(tree.is_single_pane());
        assert_eq!(tree.pane_ids(), vec![ids[0].clone()]);
        assert_eq!(tree.visible_pane_ids(), vec![ids[0].clone()]);
    }

    #[test]
    fn add_tab_selects_it_in_same_group() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        let g = group_id(&tree, &ids[0]);
        tree.add_tab(ids[1].clone(), &g, None);
        assert_eq!(tree.group_count(), 1);
        assert_eq!(tree.pane_ids(), vec![ids[0].clone(), ids[1].clone()]);
        assert_eq!(tree.visible_pane_ids(), vec![ids[1].clone()]);
        assert!(!tree.is_single_pane());
    }

    #[test]
    fn split_edges_place_new_group_on_the_right_side() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        let g = group_id(&tree, &ids[0]);
        tree.split(ids[1].clone(), &g, DropEdge::Leading);
        let split = root_split(&tree).unwrap();
        assert_eq!(split.axis, PaneAxis::Horizontal);
        assert_eq!(split.fractions, vec![0.5, 0.5]);
        assert_eq!(tree.visible_pane_ids(), vec![ids[1].clone(), ids[0].clone()]);

        let g = group_id(&tree, &ids[0]);
        tree.split(ids[2].clone(), &g, DropEdge::Bottom);
        assert_eq!(tree.visible_pane_ids(), vec![ids[1].clone(), ids[0].clone(), ids[2].clone()]);
        match &root_split(&tree).unwrap().children[1] {
            PaneNode::Split(inner) => assert_eq!(inner.axis, PaneAxis::Vertical),
            _ => panic!("Expected a nested vertical split"),
        }
    }

    #[test]
    fn same_axis_split_joins_parent_and_halves_target_share() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        tree.split(ids[2].clone(), &group_id(&tree, &ids[1]), DropEdge::Trailing);
        let split = root_split(&tree).unwrap();
        assert_eq!(split.children.len(), 3);
        assert_eq!(split.fractions, vec![0.5, 0.25, 0.25]);
    }

    #[test]
    fn removing_last_pane_of_group_collapses_split() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        tree.remove(&ids[1]);
        assert!(tree.is_single_pane());
        assert_eq!(tree.pane_ids(), vec![ids[0].clone()]);
    }

    #[test]
    fn removing_nested_group_flattens_same_axis_splits() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        tree.split(ids[2].clone(), &group_id(&tree, &ids[1]), DropEdge::Bottom);
        tree.split(ids[3].clone(), &group_id(&tree, &ids[2]), DropEdge::Trailing);
        // [0 | (1 / (2 | 3))] — dropping 1 leaves [0 | 2 | 3], all horizontal.
        tree.remove(&ids[1]);
        let split = root_split(&tree).unwrap();
        assert_eq!(split.axis, PaneAxis::Horizontal);
        assert_eq!(split.children.len(), 3);
        assert_eq!(tree.visible_pane_ids(), vec![ids[0].clone(), ids[2].clone(), ids[3].clone()]);
        let total: f64 = split.fractions.iter().sum();
        assert!((total - 1.0).abs() < 1e-9);
    }

    #[test]
    fn removing_selected_tab_selects_neighbour() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        let g = group_id(&tree, &ids[0]);
        tree.add_tab(ids[1].clone(), &g, None);
        tree.add_tab(ids[2].clone(), &g, None);
        tree.select(&ids[1]);
        tree.remove(&ids[1]);
        assert_eq!(tree.visible_pane_ids(), vec![ids[2].clone()]);
    }

    #[test]
    fn last_pane_cannot_be_removed() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.remove(&ids[0]);
        assert_eq!(tree.pane_ids(), vec![ids[0].clone()]);
    }

    #[test]
    fn dragging_tab_to_edge_of_own_group_splits_it() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        let g = group_id(&tree, &ids[0]);
        tree.add_tab(ids[1].clone(), &g, None);
        assert!(tree.move_pane(&ids[1], &g, DropEdge::Trailing, None));
        assert_eq!(tree.group_count(), 2);
        assert_eq!(tree.visible_pane_ids(), vec![ids[0].clone(), ids[1].clone()]);
    }

    #[test]
    fn dragging_only_tab_onto_its_own_group_is_a_no_op() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        let before = tree.clone();
        let g1 = group_id(&tree, &ids[1]);
        assert!(!tree.move_pane(&ids[1], &g1, DropEdge::Leading, None));
        assert!(!tree.move_pane(&ids[1], &g1, DropEdge::Center, None));
        assert_eq!(tree, before);
    }

    #[test]
    fn dragging_tab_into_another_group_merges_and_collapses() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        let g0 = group_id(&tree, &ids[0]);
        assert!(tree.move_pane(&ids[1], &g0, DropEdge::Center, Some(0)));
        assert_eq!(tree.group_count(), 1);
        assert_eq!(tree.pane_ids(), vec![ids[1].clone(), ids[0].clone()]);
        assert_eq!(tree.visible_pane_ids(), vec![ids[1].clone()]);
    }

    #[test]
    fn dragging_sole_tab_of_one_group_to_edge_of_another() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        let g0 = group_id(&tree, &ids[0]);
        assert!(tree.move_pane(&ids[1], &g0, DropEdge::Bottom, None));
        assert_eq!(root_split(&tree).unwrap().axis, PaneAxis::Vertical);
        assert_eq!(tree.visible_pane_ids(), vec![ids[0].clone(), ids[1].clone()]);
    }

    #[test]
    fn reordering_tabs_within_bar() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        let g = group_id(&tree, &ids[0]);
        tree.add_tab(ids[1].clone(), &g, None);
        tree.add_tab(ids[2].clone(), &g, None);
        assert!(tree.move_pane(&ids[0], &g, DropEdge::Center, Some(3)));
        assert_eq!(tree.pane_ids(), vec![ids[1].clone(), ids[2].clone(), ids[0].clone()]);
        assert!(tree.move_pane(&ids[0], &g, DropEdge::Center, Some(1)));
        assert_eq!(tree.pane_ids(), vec![ids[1].clone(), ids[0].clone(), ids[2].clone()]);
        // Dropping right where it already is changes nothing.
        assert!(!tree.move_pane(&ids[0], &g, DropEdge::Center, Some(2)));
    }

    #[test]
    fn merge_all_into_tabs_keeps_every_pane() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        tree.split(ids[2].clone(), &group_id(&tree, &ids[1]), DropEdge::Bottom);
        tree.merge_all_into_tabs(Some(&ids[2]));
        assert_eq!(tree.group_count(), 1);
        let mut all = tree.pane_ids();
        all.sort();
        assert_eq!(all, ids[0..3].to_vec());
        assert_eq!(tree.visible_pane_ids(), vec![ids[2].clone()]);
    }

    #[test]
    fn set_fractions_normalizes_and_ignores_mismatched_counts() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        let split_id = root_split(&tree).unwrap().id.clone();
        tree.set_fractions(&[3.0, 1.0], &split_id);
        assert_eq!(root_split(&tree).unwrap().fractions, vec![0.75, 0.25]);
        tree.set_fractions(&[1.0, 1.0, 1.0], &split_id);
        assert_eq!(root_split(&tree).unwrap().fractions, vec![0.75, 0.25]);
    }

    #[test]
    fn deep_insert_only_touches_the_target_subtree() {
        let ids = ids();
        let mut tree = PaneTree::single(ids[0].clone());
        tree.split(ids[1].clone(), &group_id(&tree, &ids[0]), DropEdge::Trailing);
        tree.split(ids[2].clone(), &group_id(&tree, &ids[1]), DropEdge::Bottom);
        tree.split(ids[3].clone(), &group_id(&tree, &ids[0]), DropEdge::Bottom);
        // [(0 / 3) | (1 / 2)]
        assert_eq!(tree.group_count(), 4);
        assert_eq!(tree.visible_pane_ids(), vec![ids[0].clone(), ids[3].clone(), ids[1].clone(), ids[2].clone()]);
        let root = root_split(&tree).unwrap();
        assert_eq!(root.fractions, vec![0.5, 0.5]);
        assert!(root.children.iter().all(|c| matches!(c, PaneNode::Split(s) if s.axis == PaneAxis::Vertical)));
    }
}
