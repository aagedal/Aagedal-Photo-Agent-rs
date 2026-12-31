//! SwiftUI's `browserPaneSession.v1` (`BrowserPaneSessionSnapshot`,
//! Models/BrowserPaneSession.swift): the browser's tab/split layout and the folder each pane
//! shows, stored as JSON `Data` in the app's defaults.
//!
//! The JSON is what Swift's synthesized `Codable` writes through `JSONEncoder`:
//!
//! ```json
//! {"version":1,
//!  "panes":[{"id":"…","folderURL":"file:///Shoots/A/","bookmarkData":"<base64>"}],
//!  "primaryPaneID":"…","activePaneID":"…",
//!  "root":{"split":{"_0":{"id":"…","axis":"horizontal","fractions":[0.5,0.5],
//!          "children":[{"group":{"_0":{"id":"…","paneIDs":["…"],"selectedPaneID":"…"}}}, …]}}}}
//! ```
//!
//! Reading and writing are lossless: ids, fractions and SwiftUI's security-scoped
//! `bookmarkData` (which Rust can't create) survive a round trip, so a session saved by either
//! app restores in the other. A pane whose folder changed in Rust drops its bookmark; SwiftUI
//! makes a fresh one from `folderURL` on its next save.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::browser_pane_tree::{PaneAxis, PaneGroup, PaneId, PaneNode, PaneSplit, normalized_fractions};
use crate::swift_codable::{file_url_from_path, normalize_uuid, path_from_file_url};

/// SwiftUI `BrowserPaneSessionSnapshot.currentVersion`.
pub const CURRENT_VERSION: i64 = 1;
/// SwiftUI `BrowserPanesModel.maximumPaneCount`.
pub const MAX_PANE_COUNT: usize = 24;

#[derive(Debug, Clone, PartialEq)]
pub struct SessionPane {
    pub id: PaneId,
    pub folder: Option<PathBuf>,
    /// `bookmarkData` exactly as stored (a base64 string).
    pub bookmark: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionSnapshot {
    pub panes: Vec<SessionPane>,
    pub primary: PaneId,
    pub active: PaneId,
    pub root: PaneNode,
}

/// SwiftUI `normalizedFolderURL`: lexical `.` / `..` and trailing slashes removed, so equivalent
/// spellings compare equal.
pub fn normalized_folder(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from("/")
    } else {
        out
    }
}

fn uuid_field(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key)?.as_str().and_then(normalize_uuid)
}

/// The payload of a Swift enum case with one unlabeled associated value: `{"case":{"_0":{…}}}`.
fn enum_payload<'a>(value: &'a Value, case: &str) -> Option<&'a Map<String, Value>> {
    value.get(case)?.get("_0")?.as_object()
}

fn node_from_json(value: &Value) -> Option<PaneNode> {
    if let Some(group) = enum_payload(value, "group") {
        let id = uuid_field(group, "id")?;
        let pane_ids: Vec<PaneId> = group
            .get("paneIDs")?
            .as_array()?
            .iter()
            .filter_map(|p| p.as_str().and_then(normalize_uuid))
            .collect();
        let selected = uuid_field(group, "selectedPaneID").unwrap_or_default();
        // Kept as decoded (even empty); `sanitized` repairs it.
        return Some(PaneNode::Group(PaneGroup { id, pane_ids, selected }));
    }
    let split = enum_payload(value, "split")?;
    let id = uuid_field(split, "id")?;
    let axis = PaneAxis::from_raw(split.get("axis")?.as_str()?)?;
    let children: Vec<PaneNode> = split
        .get("children")?
        .as_array()?
        .iter()
        .filter_map(node_from_json)
        .collect();
    let fractions: Vec<f64> = split
        .get("fractions")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    Some(PaneNode::Split(PaneSplit { id, axis, children, fractions }))
}

fn node_to_json(node: &PaneNode) -> Value {
    match node {
        PaneNode::Group(g) => json!({"group": {"_0": {
            "id": g.id,
            "paneIDs": g.pane_ids,
            "selectedPaneID": g.selected,
        }}}),
        PaneNode::Split(s) => json!({"split": {"_0": {
            "id": s.id,
            "axis": s.axis.raw(),
            "children": s.children.iter().map(node_to_json).collect::<Vec<_>>(),
            "fractions": s.fractions,
        }}}),
    }
}

impl SessionSnapshot {
    /// Decodes SwiftUI's JSON. Malformed parts are skipped rather than failing the whole
    /// snapshot; call [`Self::sanitized`] before using it.
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let panes = object
            .get("panes")?
            .as_array()?
            .iter()
            .filter_map(|p| {
                let p = p.as_object()?;
                Some(SessionPane {
                    id: uuid_field(p, "id")?,
                    folder: p
                        .get("folderURL")
                        .and_then(Value::as_str)
                        .and_then(path_from_file_url)
                        .map(|f| normalized_folder(&f)),
                    bookmark: p.get("bookmarkData").filter(|b| b.is_string()).cloned(),
                })
            })
            .collect();
        Some(Self {
            panes,
            primary: uuid_field(object, "primaryPaneID")?,
            active: uuid_field(object, "activePaneID")?,
            root: node_from_json(object.get("root")?)?,
        })
    }

    /// The JSON SwiftUI's `JSONEncoder` produces (optional fields omitted when nil).
    pub fn to_json(&self) -> Value {
        let panes: Vec<Value> = self
            .panes
            .iter()
            .map(|p| {
                let mut pane = Map::new();
                pane.insert("id".into(), json!(p.id));
                if let Some(folder) = &p.folder {
                    pane.insert("folderURL".into(), json!(file_url_from_path(folder, true)));
                }
                if let Some(bookmark) = &p.bookmark {
                    pane.insert("bookmarkData".into(), bookmark.clone());
                }
                Value::Object(pane)
            })
            .collect();
        json!({
            "version": CURRENT_VERSION,
            "panes": panes,
            "primaryPaneID": self.primary,
            "activePaneID": self.active,
            "root": node_to_json(&self.root),
        })
    }

    /// Directory paths open across the snapshot, deduplicated in reading order.
    #[cfg(test)]
    pub fn folders(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        self.panes
            .iter()
            .filter_map(|p| p.folder.clone())
            .filter(|f| seen.insert(f.clone()))
            .collect()
    }

    pub fn pane(&self, id: &str) -> Option<&SessionPane> {
        self.panes.iter().find(|p| p.id == id)
    }

    /// SwiftUI `sanitized(maxPaneCount:)`: repairs corrupted, oversized or externally edited
    /// snapshots so restoring can never break the tree invariants (empty groups, duplicate pane
    /// ids, single-child splits, nested same-axis splits, invalid fractions, too many panes).
    /// `None` when no valid pane remains.
    pub fn sanitized(&self, max_pane_count: usize) -> Option<Self> {
        if max_pane_count == 0 {
            return None;
        }
        // Declared panes (first occurrence wins).
        let mut panes_by_id: HashMap<&str, &SessionPane> = HashMap::new();
        for pane in &self.panes {
            panes_by_id.entry(pane.id.as_str()).or_insert(pane);
        }
        if panes_by_id.is_empty() {
            return None;
        }

        // Unique valid pane ids referenced by the tree, in reading order.
        fn collect<'a>(node: &'a PaneNode, known: &HashMap<&str, &SessionPane>, seen: &mut HashSet<&'a str>, order: &mut Vec<&'a str>) {
            match node {
                PaneNode::Group(g) => {
                    for id in &g.pane_ids {
                        if known.contains_key(id.as_str()) && seen.insert(id.as_str()) {
                            order.push(id.as_str());
                        }
                    }
                }
                PaneNode::Split(s) => s.children.iter().for_each(|c| collect(c, known, seen, order)),
            }
        }
        let mut seen = HashSet::new();
        let mut order = Vec::new();
        collect(&self.root, &panes_by_id, &mut seen, &mut order);
        if order.is_empty() {
            return None;
        }

        // Cap at the maximum, always keeping the primary pane if the tree references it.
        let mut allowed: HashSet<&str> = order.iter().take(max_pane_count).copied().collect();
        if seen.contains(self.primary.as_str()) && !allowed.contains(self.primary.as_str()) {
            if let Some(last) = order.iter().take(max_pane_count).last() {
                allowed.remove(last);
            }
            allowed.insert(self.primary.as_str());
        }

        // Prune and normalize, keeping each allowed pane at its first occurrence.
        fn prune(node: &PaneNode, allowed: &HashSet<&str>, emitted: &mut HashSet<String>) -> Option<PaneNode> {
            match node {
                PaneNode::Group(g) => {
                    let kept: Vec<PaneId> = g
                        .pane_ids
                        .iter()
                        .filter(|id| allowed.contains(id.as_str()) && emitted.insert((*id).clone()))
                        .cloned()
                        .collect();
                    if kept.is_empty() {
                        return None;
                    }
                    let selected = if kept.contains(&g.selected) { g.selected.clone() } else { kept[0].clone() };
                    Some(PaneNode::Group(PaneGroup { id: g.id.clone(), pane_ids: kept, selected }))
                }
                PaneNode::Split(s) => {
                    let source: Vec<f64> = if s.fractions.len() == s.children.len() {
                        s.fractions.clone()
                    } else {
                        vec![1.0; s.children.len()]
                    };
                    let mut children = Vec::new();
                    let mut fractions = Vec::new();
                    for (child, raw) in s.children.iter().zip(source) {
                        let Some(kept) = prune(child, allowed, emitted) else {
                            continue;
                        };
                        let weight = if raw.is_finite() { raw.max(0.0001) } else { 0.0001 };
                        match kept {
                            PaneNode::Split(inner) if inner.axis == s.axis => {
                                let inner_fractions = normalized_fractions(&inner.fractions);
                                children.extend(inner.children);
                                fractions.extend(inner_fractions.into_iter().map(|f| f * weight));
                            }
                            other => {
                                children.push(other);
                                fractions.push(weight);
                            }
                        }
                    }
                    match children.len() {
                        0 => None,
                        1 => children.pop(),
                        _ => Some(PaneNode::Split(PaneSplit {
                            id: s.id.clone(),
                            axis: s.axis,
                            children,
                            fractions: normalized_fractions(&fractions),
                        })),
                    }
                }
            }
        }
        let mut emitted = HashSet::new();
        let mut root = prune(&self.root, &allowed, &mut emitted)?;

        // Final panes in reading order.
        fn collect_final(node: &PaneNode, first_selected: &mut Option<PaneId>, out: &mut Vec<PaneId>) {
            match node {
                PaneNode::Group(g) => {
                    if first_selected.is_none() {
                        *first_selected = Some(g.selected.clone());
                    }
                    out.extend(g.pane_ids.iter().cloned());
                }
                PaneNode::Split(s) => s.children.iter().for_each(|c| collect_final(c, first_selected, out)),
            }
        }
        let mut first_selected = None;
        let mut final_ids = Vec::new();
        collect_final(&root, &mut first_selected, &mut final_ids);
        let panes: Vec<SessionPane> = final_ids
            .iter()
            .filter_map(|id| panes_by_id.get(id.as_str()).map(|p| (*p).clone()))
            .collect();
        let first = panes.first()?.id.clone();

        let primary = if emitted.contains(&self.primary) { self.primary.clone() } else { first };
        let active = if emitted.contains(&self.active) {
            self.active.clone()
        } else {
            first_selected.unwrap_or_else(|| primary.clone())
        };

        // The active pane is selected in its group.
        fn selecting(node: &mut PaneNode, target: &str) {
            match node {
                PaneNode::Group(g) => {
                    if g.pane_ids.iter().any(|p| p == target) {
                        g.selected = target.to_string();
                    }
                }
                PaneNode::Split(s) => s.children.iter_mut().for_each(|c| selecting(c, target)),
            }
        }
        selecting(&mut root, &active);

        Some(Self { panes, primary, active, root })
    }

    /// Carries SwiftUI's security-scoped bookmarks over from `current` (the stored session)
    /// for panes whose folder didn't change, matching by pane id first and folder second.
    pub fn with_bookmarks_from(mut self, current: Option<&SessionSnapshot>) -> Self {
        let Some(current) = current else {
            return self;
        };
        for pane in &mut self.panes {
            if pane.bookmark.is_some() || pane.folder.is_none() {
                continue;
            }
            let same_id = current.pane(&pane.id).filter(|p| p.folder == pane.folder);
            let same_folder = || current.panes.iter().find(|p| p.folder == pane.folder && p.bookmark.is_some());
            pane.bookmark = same_id.or_else(same_folder).and_then(|p| p.bookmark.clone());
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser_pane_tree::{DropEdge, PaneTree};

    const P0: &str = "11111111-1111-4111-8111-111111111111";
    const P1: &str = "22222222-2222-4222-8222-222222222222";
    const P2: &str = "33333333-3333-4333-8333-333333333333";
    const P3: &str = "44444444-4444-4444-8444-444444444444";
    const UNKNOWN: &str = "99999999-9999-4999-8999-999999999999";

    fn uuid(n: u32) -> String {
        format!("{n:08X}-0000-4000-8000-000000000000")
    }

    fn group(id: String, panes: &[&str], selected: &str) -> PaneNode {
        PaneNode::Group(PaneGroup {
            id,
            pane_ids: panes.iter().map(|p| p.to_string()).collect(),
            selected: selected.to_string(),
        })
    }

    /// A session shaped like SwiftUI's `JSONEncoder` output (nested splits, tabs, bookmarks).
    fn swift_shaped() -> Value {
        json!({
            "version": 1,
            "panes": [
                {"id": P0, "folderURL": "file:///tmp/session-a/", "bookmarkData": "AQ=="},
                {"id": P1, "folderURL": "file:///tmp/session%20b/", "bookmarkData": "Ag=="},
                {"id": P2, "folderURL": "file:///tmp/session-c/"},
                {"id": P3}
            ],
            "primaryPaneID": P0,
            "activePaneID": P2,
            "root": {"split": {"_0": {"id": uuid(1), "axis": "horizontal", "fractions": [0.35, 0.65], "children": [
                {"group": {"_0": {"id": uuid(2), "paneIDs": [P0, P1], "selectedPaneID": P1}}},
                {"split": {"_0": {"id": uuid(3), "axis": "vertical", "fractions": [0.4, 0.6], "children": [
                    {"group": {"_0": {"id": uuid(4), "paneIDs": [P2], "selectedPaneID": P2}}},
                    {"group": {"_0": {"id": uuid(5), "paneIDs": [P3], "selectedPaneID": P3}}}
                ]}}}
            ]}}}
        })
    }

    #[test]
    fn snapshot_round_trip_preserves_nested_splits_tabs_and_bookmarks() {
        let json = swift_shaped();
        let snapshot = SessionSnapshot::from_json(&json).unwrap();
        assert_eq!(snapshot.panes.len(), 4);
        assert_eq!(snapshot.panes[1].folder.as_deref(), Some(Path::new("/tmp/session b")));
        assert_eq!(snapshot.active, P2);
        assert_eq!(snapshot.to_json(), json, "lossless re-encode");
        assert_eq!(snapshot.sanitized(8).as_ref(), Some(&snapshot));
        let tree = PaneTree::from_root(snapshot.root.clone());
        assert_eq!(tree.visible_pane_ids(), vec![P1, P2, P3]);
        assert_eq!(snapshot.folders().len(), 3);
    }

    #[test]
    fn lowercase_ids_are_canonicalized() {
        let mut json = swift_shaped();
        json["primaryPaneID"] = json!(P0.to_lowercase());
        let snapshot = SessionSnapshot::from_json(&json).unwrap();
        assert_eq!(snapshot.primary, P0);
    }

    #[test]
    fn sanitization_repairs_malformed_snapshots() {
        let inner = PaneNode::Split(PaneSplit {
            id: uuid(10),
            axis: PaneAxis::Horizontal,
            children: vec![group(uuid(11), &[P1, P1, UNKNOWN], UNKNOWN), group(uuid(12), &[P2], P2)],
            fractions: vec![1.0, 3.0],
        });
        let root = PaneNode::Split(PaneSplit {
            id: uuid(13),
            axis: PaneAxis::Horizontal,
            children: vec![
                group(uuid(14), &[P0], P0),
                inner,
                group(uuid(15), &[UNKNOWN], UNKNOWN),
                group(uuid(16), &[P3], P3),
            ],
            fractions: vec![0.5, 0.5, 0.1, 0.2],
        });
        let pane = |id: &str, folder: Option<&str>| SessionPane {
            id: id.to_string(),
            folder: folder.map(PathBuf::from),
            bookmark: None,
        };
        let snapshot = SessionSnapshot {
            panes: vec![pane(P0, Some("/tmp/a")), pane(P1, None), pane(P2, None), pane(P3, None)],
            primary: P3.to_string(),
            active: UNKNOWN.to_string(),
            root,
        };
        // Cap to 3 panes while requiring the primary (4th in reading order) to survive.
        let sanitized = snapshot.sanitized(3).unwrap();
        assert_eq!(sanitized.panes.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec![P0, P1, P3]);
        assert_eq!(sanitized.primary, P3);
        let PaneNode::Split(split) = &sanitized.root else {
            panic!("expected a flattened horizontal split");
        };
        assert_eq!(split.axis, PaneAxis::Horizontal);
        assert_eq!(split.children.len(), 3);
        assert!((split.fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(sanitized.panes.iter().any(|p| p.id == sanitized.active));
    }

    #[test]
    fn empty_or_invalid_snapshot_sanitizes_to_none() {
        let snapshot = SessionSnapshot {
            panes: vec![],
            primary: UNKNOWN.into(),
            active: UNKNOWN.into(),
            root: group(uuid(1), &[UNKNOWN], UNKNOWN),
        };
        assert!(snapshot.sanitized(8).is_none());
        assert!(SessionSnapshot::from_json(&json!({"panes": []})).is_none());
    }

    #[test]
    fn folders_are_normalized_lexically() {
        assert_eq!(normalized_folder(Path::new("/tmp/a/../a/./b/")), PathBuf::from("/tmp/a/b"));
        let json = json!({"version": 1, "panes": [{"id": P0, "folderURL": "file:///tmp/a/../a"}],
            "primaryPaneID": P0, "activePaneID": P0,
            "root": {"group": {"_0": {"id": uuid(1), "paneIDs": [P0], "selectedPaneID": P0}}}});
        let snapshot = SessionSnapshot::from_json(&json).unwrap();
        assert_eq!(snapshot.panes[0].folder.as_deref(), Some(Path::new("/tmp/a")));
        assert_eq!(snapshot.to_json()["panes"][0]["folderURL"], "file:///tmp/a/");
    }

    #[test]
    fn bookmarks_follow_unchanged_folders_only() {
        let current = SessionSnapshot::from_json(&swift_shaped()).unwrap();
        let mut edited = current.clone();
        for p in &mut edited.panes {
            p.bookmark = None;
        }
        edited.panes[1].folder = Some(PathBuf::from("/tmp/elsewhere"));
        let merged = edited.with_bookmarks_from(Some(&current));
        assert_eq!(merged.panes[0].bookmark, Some(json!("AQ==")));
        assert_eq!(merged.panes[1].bookmark, None, "a changed folder drops its bookmark");
    }

    #[test]
    fn tree_edits_survive_a_round_trip() {
        let snapshot = SessionSnapshot::from_json(&swift_shaped()).unwrap();
        let mut tree = PaneTree::from_root(snapshot.root.clone());
        let target = tree.group_containing(P3).unwrap().id.clone();
        assert!(tree.move_pane(P0, &target, DropEdge::Trailing, None));
        let edited = SessionSnapshot { root: tree.root().clone(), ..snapshot.clone() };
        let back = SessionSnapshot::from_json(&edited.to_json()).unwrap();
        assert_eq!(back, edited);
        assert_eq!(back.sanitized(MAX_PANE_COUNT).unwrap().root, edited.root);
    }
}
