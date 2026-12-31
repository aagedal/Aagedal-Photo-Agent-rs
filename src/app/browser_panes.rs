//! The browser's panes: SwiftUI's `BrowserPanesModel` (ViewModels/BrowserPanesModel.swift).
//!
//! Panes are folder tabs arranged in tab groups and nested splits ([`PaneTree`]). Exactly one
//! pane is active; the sidebar, face bar, inspector and every editor follow it. The active
//! pane's folder lives in `PhotoApp`'s browser state (photos, metadata, selection, filters), so
//! every existing browser feature works on it unchanged. The other on-screen panes keep a
//! lightweight listing ([`PaneView`]) drawn as a virtualised grid; hidden tabs keep only their
//! folder until they are shown (SwiftUI's deferred restore). All panes share one thumbnail
//! cache: activating a pane reuses the thumbnails its grid already shows.
//!
//! The layout persists as SwiftUI's `browserPaneSession.v1` through
//! [`crate::browser_pane_session`], so a session saved in either app restores in the other.

use super::*;
use crate::browser_pane_session::{MAX_PANE_COUNT, SessionPane, SessionSnapshot, normalized_folder};
use crate::browser_pane_tree::{DropEdge, PaneId, PaneTree};
use crate::swift_codable::new_uuid;
use gpui::{ScrollStrategy, UniformListScrollHandle};
use std::cell::RefCell;

/// Filters SwiftUI keeps per pane (`BrowserViewModel`); `load_directory` resets them, so the
/// outgoing pane stashes them and gets them back when it is activated again.
#[derive(Clone)]
pub(super) struct PaneFilters {
    colors: HashSet<ColorLabel>,
    min_rating: u8,
    star_mode: StarFilterMode,
    face_cluster: Option<crate::face_id::GroupId>,
    quick: QuickFilter,
    search: String,
}

/// What an inactive pane's card shows besides the thumbnail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PaneCard {
    pub(super) rating: u8,
    pub(super) label: ColorLabel,
    pub(super) rejected: bool,
}

/// A pane's state while another pane is active.
pub(super) struct PaneView {
    /// The folder `photos` was listed from (`None` until listed).
    pub(super) listed_dir: Option<PathBuf>,
    /// Photos in display order (the active pane's sort and filters when it was stashed).
    pub(super) photos: Rc<Vec<PhotoEntry>>,
    pub(super) cards: HashMap<PathBuf, PaneCard>,
    pub(super) selected: HashSet<PathBuf>,
    pub(super) primary: Option<PathBuf>,
    pub(super) filters: Option<PaneFilters>,
    /// The main grid's scroll offset when the pane was last active.
    pub(super) grid_offset: Option<Point<Pixels>>,
    pub(super) list_scroll: UniformListScrollHandle,
    /// Width of the pane's grid, measured while drawing.
    pub(super) width: Rc<Cell<f32>>,
    load_gen: u64,
    /// Every photo the folder had when the pane was stashed, to tell photos its filters hid
    /// from photos added since.
    known: HashSet<PathBuf>,
    /// The folder's per-photo state, put back when the pane is focused again.
    pub(super) folder_cache: Option<super::pane_cache::PaneFolderCache>,
    /// When the pane last lost focus ([`BrowserPanes::focus_seq`]); recent panes keep their
    /// thumbnails first.
    last_active: u64,
    /// The pane was on screen at the last layout change (a hidden pane shown again reloads
    /// the thumbnails it may have lost).
    shown: bool,
}

impl PaneView {
    fn new() -> Self {
        Self {
            listed_dir: None,
            photos: Rc::new(Vec::new()),
            cards: HashMap::new(),
            selected: HashSet::new(),
            primary: None,
            filters: None,
            grid_offset: None,
            list_scroll: UniformListScrollHandle::new(),
            width: Rc::new(Cell::new(0.0)),
            load_gen: 0,
            known: HashSet::new(),
            folder_cache: None,
            last_active: 0,
            shown: false,
        }
    }
}

pub(super) struct PaneRecord {
    pub(super) id: PaneId,
    pub(super) dir: Option<PathBuf>,
    pub(super) view: PaneView,
}

impl PaneRecord {
    fn new(id: PaneId, dir: Option<PathBuf>) -> Self {
        Self { id, dir, view: PaneView::new() }
    }

    pub(super) fn title(&self) -> String {
        self.dir
            .as_ref()
            .and_then(|d| d.file_name())
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| tr!("No Folder").to_string())
    }
}

/// Where a dragged tab will land (SwiftUI `BrowserPaneDragState.Target`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaneDropTarget {
    pub(super) group_id: String,
    pub(super) edge: DropEdge,
    /// Tab-bar drops only: insertion index among the group's tabs.
    pub(super) tab_index: Option<usize>,
    /// Area to highlight, in window coordinates.
    pub(super) highlight: Bounds<Pixels>,
    /// Tab-bar drops only: x of the insertion marker.
    pub(super) insertion_x: Option<Pixels>,
}

/// A split divider being dragged: fractions are recomputed against the values at drag start.
#[derive(Clone, Debug)]
pub(super) struct PaneDividerDrag {
    pub(super) split_id: String,
    pub(super) index: usize,
    pub(super) horizontal: bool,
    pub(super) start: f32,
    pub(super) start_fractions: Vec<f64>,
    pub(super) usable: f32,
}

/// Layout frames reported while drawing, for drop targeting and divider drags.
#[derive(Default)]
pub(super) struct PaneFrames {
    pub(super) container: Option<Bounds<Pixels>>,
    pub(super) tabs: HashMap<PaneId, Bounds<Pixels>>,
    pub(super) tab_bars: HashMap<String, Bounds<Pixels>>,
    pub(super) contents: HashMap<String, Bounds<Pixels>>,
    pub(super) splits: HashMap<String, Bounds<Pixels>>,
}

pub(super) struct BrowserPanes {
    pub(super) tree: PaneTree,
    /// Every open pane; `records[0]` is the primary (SwiftUI `panes[0]`).
    pub(super) records: Vec<PaneRecord>,
    pub(super) active: PaneId,
    pub(super) drop_target: Option<PaneDropTarget>,
    pub(super) divider_drag: Option<PaneDividerDrag>,
    pub(super) context_menu: Option<(PaneId, Point<Pixels>)>,
    pub(super) frames: Rc<RefCell<PaneFrames>>,
    /// False while the saved layout was deliberately not restored (Reopen Last Folder off) and
    /// the user hasn't arranged panes or opened a folder yet, so SwiftUI's session is kept.
    pub(super) persist: bool,
    /// Set while activating a pane, whose folder load must not touch Open Recent.
    pub(super) activating: bool,
    /// The focused pane's cached folder state, for `load_directory` to put back.
    pub(super) restoring: Option<super::pane_cache::PaneFolderCache>,
    /// Counts focus changes, to order panes by how recently they were active.
    focus_seq: u64,
    load_gen: u64,
}

impl BrowserPanes {
    pub(super) fn single() -> Self {
        let id = new_uuid();
        Self::with(PaneTree::single(id.clone()), vec![PaneRecord::new(id.clone(), None)], id)
    }

    fn with(tree: PaneTree, records: Vec<PaneRecord>, active: PaneId) -> Self {
        Self {
            tree,
            records,
            active,
            drop_target: None,
            divider_drag: None,
            context_menu: None,
            frames: Rc::new(RefCell::new(PaneFrames::default())),
            persist: true,
            activating: false,
            restoring: None,
            focus_seq: 0,
            load_gen: 0,
        }
    }

    /// The layout of a sanitized SwiftUI session (SwiftUI `applyRestoredSession`).
    pub(super) fn from_session(snapshot: &SessionSnapshot) -> Option<Self> {
        let snapshot = snapshot.sanitized(MAX_PANE_COUNT)?;
        let tree = PaneTree::from_root(snapshot.root.clone());
        let mut records: Vec<PaneRecord> = tree
            .pane_ids()
            .into_iter()
            .map(|id| {
                let dir = snapshot.pane(&id).and_then(|p| p.folder.clone());
                PaneRecord::new(id, dir)
            })
            .collect();
        if let Some(i) = records.iter().position(|r| r.id == snapshot.primary) {
            let primary = records.remove(i);
            records.insert(0, primary);
        }
        let mut panes = Self::with(tree, records, snapshot.active.clone());
        panes.tree.select(&snapshot.active);
        Some(panes)
    }

    /// One tab group holding `folders` (a legacy Rust `settings.json` without a layout).
    pub(super) fn from_tabs(folders: &[PathBuf], active: usize) -> Self {
        if folders.is_empty() {
            return Self::single();
        }
        let ids: Vec<PaneId> = folders.iter().map(|_| new_uuid()).collect();
        let active_id = ids[active.min(ids.len() - 1)].clone();
        let mut tree = PaneTree::single(ids[0].clone());
        let group = tree.groups()[0].id.clone();
        for id in &ids[1..] {
            tree.add_tab(id.clone(), &group, None);
        }
        tree.select(&active_id);
        let records = ids
            .into_iter()
            .zip(folders)
            .map(|(id, dir)| PaneRecord::new(id, Some(normalized_folder(dir))))
            .collect();
        Self::with(tree, records, active_id)
    }

    /// The layout as SwiftUI's session snapshot (SwiftUI `captureSessionSnapshot`). Bookmarks
    /// are filled in from the stored session when it is written.
    pub(super) fn snapshot(&self) -> SessionSnapshot {
        let panes = self
            .tree
            .pane_ids()
            .into_iter()
            .filter_map(|id| self.record(&id))
            .map(|r| SessionPane { id: r.id.clone(), folder: r.dir.clone(), bookmark: None })
            .collect();
        SessionSnapshot {
            panes,
            primary: self.records[0].id.clone(),
            active: self.active.clone(),
            root: self.tree.root().clone(),
        }
    }

    pub(super) fn record(&self, id: &str) -> Option<&PaneRecord> {
        self.records.iter().find(|r| r.id == id)
    }

    pub(super) fn record_mut(&mut self, id: &str) -> Option<&mut PaneRecord> {
        self.records.iter_mut().find(|r| r.id == id)
    }

    pub(super) fn active_record(&self) -> &PaneRecord {
        self.record(&self.active).unwrap_or(&self.records[0])
    }

    /// More than one pane exists (split and/or tabs).
    pub(super) fn has_multiple(&self) -> bool {
        self.records.len() > 1
    }

    pub(super) fn can_add(&self) -> bool {
        self.records.len() < MAX_PANE_COUNT
    }

    pub(super) fn visible_ids(&self) -> Vec<PaneId> {
        self.tree.visible_pane_ids()
    }

    /// Folders shown by on-screen panes other than the active one (SwiftUI
    /// `otherVisibleFolderURLs`), for the sidebar's markers.
    pub(super) fn other_visible_folders(&self) -> HashSet<PathBuf> {
        self.visible_ids()
            .iter()
            .filter(|id| **id != self.active)
            .filter_map(|id| self.record(id)?.dir.clone())
            .collect()
    }

    /// The flattened tabs (reading order) and active index, for `WorkspaceSettings.open_tabs`.
    pub(super) fn flattened_tabs(&self) -> (Vec<PathBuf>, usize) {
        let mut tabs = Vec::new();
        let mut active = 0;
        for id in self.tree.pane_ids() {
            let Some(dir) = self.record(&id).and_then(|r| r.dir.clone()) else {
                continue;
            };
            if tabs.contains(&dir) {
                continue;
            }
            if id == self.active {
                active = tabs.len();
            }
            tabs.push(dir);
        }
        (tabs, active)
    }

    fn add_record(&mut self, dir: Option<PathBuf>) -> PaneId {
        let id = new_uuid();
        self.records.push(PaneRecord::new(id.clone(), dir));
        id
    }

    /// The pane that takes over when `id` closes: the tab that slides into its place, or the
    /// first visible pane (SwiftUI `removePane`).
    fn replacement_for(&self, id: &str) -> Option<PaneId> {
        let group = self.tree.group_containing(id)?;
        if group.pane_ids.len() > 1 {
            let tab = group.pane_ids.iter().position(|p| p == id)?;
            let mut remaining = group.pane_ids.clone();
            remaining.remove(tab);
            return Some(remaining[tab.min(remaining.len() - 1)].clone());
        }
        None
    }

    /// Paths of photos listed by on-screen panes; their thumbnails stay in the shared cache
    /// when the active folder changes. While a pane is being activated its listing still
    /// counts, so its grid reuses the thumbnails it already showed. Hidden panes keep up to
    /// `hidden_budget` more, most recently active pane first, starting a little before each
    /// pane's primary photo so what it showed comes back first.
    pub(super) fn retained_thumbnail_paths(&self, hidden_budget: usize) -> HashSet<PathBuf> {
        let mut paths = HashSet::new();
        let visible = self.visible_ids();
        for id in &visible {
            if let Some(r) = self.record(id) {
                paths.extend(r.view.photos.iter().map(|p| p.path.clone()));
            }
        }
        let mut hidden: Vec<&PaneRecord> = self
            .records
            .iter()
            .filter(|r| r.id != self.active && !visible.contains(&r.id) && !r.view.photos.is_empty())
            .collect();
        hidden.sort_by_key(|r| std::cmp::Reverse(r.view.last_active));
        let mut left = hidden_budget;
        for r in hidden {
            let photos = &r.view.photos;
            let anchor = r
                .view
                .primary
                .as_ref()
                .and_then(|p| photos.iter().position(|e| &e.path == p))
                .unwrap_or(0)
                .saturating_sub(48);
            for entry in photos[anchor..].iter().chain(&photos[..anchor]) {
                if left == 0 {
                    return paths;
                }
                if paths.insert(entry.path.clone()) {
                    left -= 1;
                }
            }
        }
        paths
    }
}

/// Share of a pane's width/height, from each edge, that counts as a split zone.
const DROP_EDGE_ZONE: f32 = 0.25;

/// Where dropping the dragged tab `pane` at `point` lands, if that changes the layout
/// (SwiftUI `BrowserPaneDragState.resolveTarget`): a tab bar inserts among its tabs; a pane's
/// outer quarter splits on that side; its middle joins it as a tab.
pub(super) fn resolve_drop_target(
    tree: &PaneTree,
    frames: &PaneFrames,
    pane: &str,
    point: Point<Pixels>,
) -> Option<PaneDropTarget> {
    for group in tree.groups() {
        if let Some(bar) = frames.tab_bars.get(&group.id).filter(|b| b.contains(&point)) {
            let tabs: Vec<&Bounds<Pixels>> = group.pane_ids.iter().filter_map(|id| frames.tabs.get(id)).collect();
            let index = tabs.iter().filter(|t| t.center().x < point.x).count();
            let raw_x = match tabs.get(index) {
                Some(tab) => tab.origin.x,
                None => tabs.last().map_or(bar.origin.x, |t| t.right()),
            };
            let candidate = PaneDropTarget {
                group_id: group.id.clone(),
                edge: DropEdge::Center,
                tab_index: Some(index),
                highlight: frames.contents.get(&group.id).copied().unwrap_or(*bar),
                insertion_x: Some(raw_x.max(bar.origin.x).min(bar.right())),
            };
            return is_effective(tree, pane, &candidate).then_some(candidate);
        }
        let Some(frame) = frames.contents.get(&group.id) else {
            continue;
        };
        let (w, h) = (f32::from(frame.size.width), f32::from(frame.size.height));
        if !frame.contains(&point) || w <= 0.0 || h <= 0.0 {
            continue;
        }
        let rx = f32::from(point.x - frame.origin.x) / w;
        let ry = f32::from(point.y - frame.origin.y) / h;
        let (nearest, distance) = [
            (DropEdge::Leading, rx),
            (DropEdge::Trailing, 1.0 - rx),
            (DropEdge::Top, ry),
            (DropEdge::Bottom, 1.0 - ry),
        ]
        .into_iter()
        .fold((DropEdge::Center, f32::INFINITY), |best, c| if c.1 < best.1 { c } else { best });
        let edge = if distance < DROP_EDGE_ZONE { nearest } else { DropEdge::Center };
        // Dropping onto the middle of the pane it came from means "never mind".
        if edge == DropEdge::Center && group.pane_ids.iter().any(|p| p == pane) {
            return None;
        }
        let candidate = PaneDropTarget {
            group_id: group.id.clone(),
            edge,
            tab_index: None,
            highlight: drop_highlight(edge, *frame),
            insertion_x: None,
        };
        return is_effective(tree, pane, &candidate).then_some(candidate);
    }
    None
}

/// Only targets that would actually change the layout count.
fn is_effective(tree: &PaneTree, pane: &str, target: &PaneDropTarget) -> bool {
    let mut trial = tree.clone();
    trial.move_pane(pane, &target.group_id, target.edge, target.tab_index)
}

fn drop_highlight(edge: DropEdge, frame: Bounds<Pixels>) -> Bounds<Pixels> {
    let half_w = frame.size.width / 2.0;
    let half_h = frame.size.height / 2.0;
    match edge {
        DropEdge::Leading => Bounds::new(frame.origin, size(half_w, frame.size.height)),
        DropEdge::Trailing => {
            Bounds::new(point(frame.origin.x + half_w, frame.origin.y), size(half_w, frame.size.height))
        }
        DropEdge::Top => Bounds::new(frame.origin, size(frame.size.width, half_h)),
        DropEdge::Bottom => {
            Bounds::new(point(frame.origin.x, frame.origin.y + half_h), size(frame.size.width, half_h))
        }
        DropEdge::Center => frame,
    }
}

/// Fractions after dragging the divider between children `index` and `index + 1` by `delta`
/// pixels (SwiftUI `BrowserPaneSplitView.divider`): measured against the fractions at drag
/// start, each side kept at least `MIN_PANE_EXTENT` (or an equal share when that's too much).
pub(super) fn dragged_fractions(start: &[f64], index: usize, delta: f32, usable: f32) -> Option<Vec<f64>> {
    if index + 1 >= start.len() || usable <= 0.0 {
        return None;
    }
    let pair = start[index] + start[index + 1];
    let minimum = f64::from(MIN_PANE_EXTENT.min(usable / start.len() as f32) / usable);
    if pair <= 2.0 * minimum {
        return None;
    }
    let first = (start[index] + f64::from(delta / usable)).max(minimum).min(pair - minimum);
    let mut fractions = start.to_vec();
    fractions[index] = first;
    fractions[index + 1] = pair - first;
    Some(fractions)
}

/// Width/height a split divider occupies (and its grab area); the visible line is 1px.
pub(super) const DIVIDER_THICKNESS: f32 = 7.0;
/// Smallest extent a pane can be dragged down to.
const MIN_PANE_EXTENT: f32 = 140.0;

/// The pane id under `id`'s tab in reading order, `offset` tabs away, wrapping around.
fn adjacent_pane(order: &[PaneId], current: &str, offset: isize) -> Option<PaneId> {
    let n = order.len() as isize;
    if n < 2 {
        return None;
    }
    let i = order.iter().position(|p| p == current)? as isize;
    Some(order[(((i + offset) % n) + n) as usize % n as usize].clone())
}

/// A folder listed again for a pane that listed it before: photos it listed keep their order,
/// photos its filters hid (`known` but not listed) stay hidden, gone photos drop out, and
/// photos added since go last in scan order.
fn merge_listing<T>(previous: &[T], known: &HashSet<PathBuf>, scanned: Vec<T>, path: impl Fn(&T) -> &PathBuf) -> Vec<T> {
    let listed: HashSet<&PathBuf> = previous.iter().map(&path).collect();
    let mut still_here: HashMap<PathBuf, T> = HashMap::new();
    let mut added = Vec::new();
    for entry in scanned {
        if listed.contains(path(&entry)) {
            still_here.insert(path(&entry).clone(), entry);
        } else if !known.contains(path(&entry)) {
            added.push(entry);
        }
    }
    let mut out: Vec<T> = previous.iter().filter_map(|p| still_here.remove(path(p))).collect();
    out.extend(added);
    out
}

impl PhotoApp {
    // MARK: Session

    /// The session for `WorkspaceSettings` (`None` keeps SwiftUI's stored layout untouched).
    pub(super) fn browser_pane_session_json(&self) -> Option<serde_json::Value> {
        self.panes.persist.then(|| self.panes.snapshot().to_json())
    }

    /// Records the folder the active pane now shows (called by `load_directory`).
    pub(super) fn note_active_pane_folder(&mut self, dir: &Path) {
        let dir = normalized_folder(dir);
        let active = self.panes.active.clone();
        if let Some(record) = self.panes.record_mut(&active) {
            record.dir = Some(dir);
        }
        self.panes.persist = true;
    }

    /// Paths whose thumbnails survive a change of the active folder: everything on-screen
    /// panes list, and a budget of what hidden panes list.
    pub(super) fn pane_thumbnail_keep_set(&self) -> HashSet<PathBuf> {
        self.panes.retained_thumbnail_paths(super::pane_cache::hidden_thumbnail_budget())
    }

    /// The sidebar's mark on a folder another on-screen pane shows (SwiftUI `FolderTreeRow`
    /// "Shown in another pane").
    pub(super) fn other_pane_marker(&self, dir: &Path) -> Option<impl IntoElement + use<>> {
        if !self.panes.has_multiple()
            || self.current_dir.as_deref().is_some_and(|cur| Self::sidebar_dir_matches(cur, dir))
        {
            return None;
        }
        let shown = self
            .panes
            .other_visible_folders()
            .iter()
            .any(|other| Self::sidebar_dir_matches(other, dir));
        shown.then(|| {
            div()
                .id(ElementId::Name(SharedString::from(format!("other-pane-{}", dir.display()))))
                .flex_shrink_0()
                .tooltip(make_tooltip(tr!("Shown in another pane")))
                .child(icons::icon(icons::SPLIT_RIGHT, 10.0, TEXT_SECONDARY))
        })
    }

    /// Drops shared thumbnails no on-screen pane shows any more.
    fn prune_shared_thumbnails(&mut self) {
        let mut keep = self.pane_thumbnail_keep_set();
        keep.extend(self.photos.iter().map(|p| p.path.clone()));
        // GPUI frees dropped images' atlas tiles itself; `drop_image` per thumbnail is
        // quadratic in the atlas size.
        self.thumbnails.retain(|path, _| keep.contains(path));
        self.fingerprints.retain(|path, _| keep.contains(path));
    }

    // MARK: Focus

    /// Copies the active pane's browser state into its record so it keeps drawing (and gets
    /// its selection, filters and scroll back) while another pane is active.
    fn stash_active_pane(&mut self) {
        let display: Vec<PhotoEntry> = if self.photos.is_empty() {
            Vec::new()
        } else {
            self.visible_indices().into_iter().filter_map(|i| self.photos.get(i).cloned()).collect()
        };
        let cards = display
            .iter()
            .filter_map(|p| {
                let m = self.metadata_map.get(&p.path)?;
                Some((p.path.clone(), PaneCard { rating: m.rating, label: m.color_label, rejected: m.rejected }))
            })
            .collect();
        let selected = self
            .selected_indices
            .iter()
            .filter_map(|&i| self.photos.get(i).map(|p| p.path.clone()))
            .collect();
        let primary = self.primary_index.and_then(|i| self.photos.get(i)).map(|p| p.path.clone());
        let filters = PaneFilters {
            colors: self.filter_colors.clone(),
            min_rating: self.filter_min_rating,
            star_mode: self.star_filter_mode,
            face_cluster: self.filter_face_cluster.clone(),
            quick: self.quick_filter,
            search: self.search_input.value.clone(),
        };
        let grid_offset = self.browser_grid_offset();
        let (_, _, row_h) = self.pane_card_metrics();
        let current_dir = self.current_dir.clone();
        let known = self.photos.iter().map(|p| p.path.clone()).collect();
        let folder_cache = self.take_folder_cache();
        self.panes.focus_seq += 1;
        let focus_seq = self.panes.focus_seq;
        let active = self.panes.active.clone();
        // One cache per folder: another pane's older one would bring back stale state.
        if let Some(dir) = folder_cache.as_ref().map(|c| c.dir().to_path_buf()) {
            for r in &mut self.panes.records {
                if r.view.folder_cache.as_ref().is_some_and(|c| c.dir() == dir) {
                    r.view.folder_cache = None;
                }
            }
        }
        let Some(record) = self.panes.record_mut(&active) else {
            return;
        };
        let view = &mut record.view;
        view.known = known;
        view.folder_cache = folder_cache;
        view.last_active = focus_seq;
        // It was on screen as the active pane: if it stays on screen, its listing is current.
        view.shown = true;
        view.listed_dir = current_dir.map(|d| normalized_folder(&d));
        // The inactive grid opens about where the full grid was.
        let row = (-f32::from(grid_offset.y) / row_h).max(0.0) as usize;
        view.list_scroll.scroll_to_item(row, ScrollStrategy::Top);
        view.photos = Rc::new(display);
        view.cards = cards;
        view.selected = selected;
        view.primary = primary;
        view.filters = Some(filters);
        view.grid_offset = Some(grid_offset);
        view.load_gen = view.load_gen.wrapping_add(1);
    }

    /// Focus a pane and bring it to the front of its tab group (SwiftUI `activate`). Its folder
    /// becomes the browser's folder; the outgoing pane keeps drawing from its stash.
    pub(super) fn activate_pane(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.record(id).is_none() {
            return;
        }
        self.panes.context_menu = None;
        if self.panes.active == id {
            self.panes.tree.select(id);
            cx.notify();
            return;
        }
        if self.form.dirty {
            self.maybe_auto_save_dirty_form(cx);
        }
        self.stash_active_pane();
        self.panes.tree.select(id);
        self.panes.active = id.to_string();
        self.show_active_pane_folder(window, cx);
        self.after_pane_layout_change(window, cx);
    }

    /// Loads the active pane's folder into the browser and restores what the pane stashed.
    fn show_active_pane_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let record = self.panes.active_record();
        let dir = record.dir.clone();
        let stash_selected = record.view.selected.clone();
        let stash_primary = record.view.primary.clone();
        let stash_filters = record.view.filters.clone();
        let stash_offset = record.view.grid_offset;
        match dir {
            Some(dir) if dir.is_dir() => {
                let active = self.panes.active.clone();
                self.panes.restoring = self.panes.record_mut(&active).and_then(|r| r.view.folder_cache.take());
                self.panes.activating = true;
                self.load_directory(dir, window, cx);
                self.panes.activating = false;
                self.panes.restoring = None;
            }
            Some(dir) => {
                self.clear_browser_folder(window, cx);
                self.status_message = tr!("Folder unavailable: %@", dir.display());
                return;
            }
            None => {
                self.clear_browser_folder(window, cx);
                return;
            }
        }
        if let Some(f) = stash_filters {
            self.filter_colors = f.colors;
            self.filter_min_rating = f.min_rating;
            self.star_filter_mode = f.star_mode;
            self.filter_face_cluster = f.face_cluster;
            self.quick_filter = f.quick;
            self.search_input.set_value(f.search);
        }
        if !stash_selected.is_empty() {
            let indices: BTreeSet<usize> = self
                .photos
                .iter()
                .enumerate()
                .filter(|(_, p)| stash_selected.contains(&p.path))
                .map(|(i, _)| i)
                .collect();
            if !indices.is_empty() {
                self.primary_index = stash_primary
                    .and_then(|p| self.photos.iter().position(|e| e.path == p))
                    .filter(|i| indices.contains(i))
                    .or_else(|| indices.iter().next().copied());
                self.selected_indices = indices;
            }
        }
        self.prune_selection_to_visible(window);
        if !self.form.dirty {
            self.sync_form_from_selection();
        }
        if let Some(offset) = stash_offset {
            self.set_browser_grid_offset(offset);
        }
        // The pane's listing now lives in the browser state.
        let active = self.panes.active.clone();
        if let Some(record) = self.panes.record_mut(&active) {
            record.view.photos = Rc::new(Vec::new());
            record.view.cards.clear();
        }
    }

    /// The browser with no folder (an empty tab), like closing SwiftUI's last tab.
    pub(super) fn clear_browser_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.current_dir = None;
        self.thumb_load_gen += 1;
        self.loupe_load_gen += 1;
        self.edit_load_gen += 1;
        self.similarity_gen += 1;
        self.compare_version_gen += 1;
        self.is_developing_raw = false;
        self.photos.clear();
        for (_, (_, _, img)) in self.preview_cache.drain() {
            let _ = window.drop_image(img);
        }
        self.preview_order.clear();
        self.face_avatars.clear();
        for (_, old_img) in self.compare_version_previews.drain() {
            let _ = window.drop_image(old_img);
        }
        if let Some(old) = self.export_preview_ref_img.take() {
            let _ = window.drop_image(old);
        }
        if let Some(old) = self.export_preview_enc_img.take() {
            let _ = window.drop_image(old);
        }
        self.metadata_map.clear();
        self.technical_map.clear();
        self.edits.clear();
        self.browser_undo_stack.clear();
        self.browser_redo_stack.clear();
        self.working = None;
        self.working_proxy_interactive = None;
        self.edit_base_cache = None;
        self.preview_geom_cache = None;
        self.editing_path = None;
        self.selected_indices.clear();
        self.primary_index = None;
        self.subfolders.clear();
        self.folder_trash_items.clear();
        self.failed_thumbnails.clear();
        self.thumb_loaded_count = 0;
        self.face_db = FaceDatabase::new_for_absent_file();
        self.active_folder_mission_context = None;
        self.prune_shared_thumbnails();
        cx.notify();
    }

    /// Focus the next (`offset` 1) or previous (-1) pane in reading order — every tab of every
    /// group, wrapping around (SwiftUI `activateAdjacentPane`).
    pub(super) fn activate_adjacent_pane(&mut self, offset: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = adjacent_pane(&self.panes.tree.pane_ids(), &self.panes.active, offset) {
            self.activate_pane(&next, window, cx);
        }
    }

    // MARK: Creating and closing panes

    /// View › New Tab and the tab bar's +: a new empty tab in `group` (default: the active
    /// pane's group), which becomes active (SwiftUI `addTab`).
    pub(super) fn add_browser_tab(&mut self, group: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panes.can_add() {
            self.status_message = tr!("Maximum of %lld open tabs reached", MAX_PANE_COUNT);
            cx.notify();
            return;
        }
        let Some(group) = group.or_else(|| self.panes.tree.group_containing(&self.panes.active).map(|g| g.id.clone()))
        else {
            return;
        };
        let id = self.panes.add_record(None);
        self.panes.tree.add_tab(id.clone(), &group, None);
        self.activate_pane(&id, window, cx);
    }

    /// View › New Tab (⌥⌘T); Browser workspace only, like SwiftUI's tab commands.
    pub(super) fn open_new_browser_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Browser {
            self.add_browser_tab(None, window, cx);
        }
    }

    /// The tab bar's Split Right / Split Down: a new empty pane beside `group` (SwiftUI
    /// activates the group's front pane, then `splitActive`).
    pub(super) fn split_browser_group(
        &mut self,
        group: &str,
        edge: DropEdge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.panes.can_add() {
            self.status_message = tr!("Maximum of %lld open tabs reached", MAX_PANE_COUNT);
            cx.notify();
            return;
        }
        let Some(front) = self.panes.tree.group_with_id(group).map(|g| g.selected.clone()) else {
            return;
        };
        self.activate_pane(&front, window, cx);
        let id = self.panes.add_record(None);
        self.panes.tree.split(id.clone(), group, edge);
        self.activate_pane(&id, window, cx);
    }

    /// Close any pane, including the primary (SwiftUI `close`). Closing the last pane opens a
    /// fresh empty tab in its place.
    pub(super) fn close_pane(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.panes.context_menu = None;
        if self.panes.record(id).is_none() {
            return;
        }
        if id == self.panes.active && self.form.dirty {
            self.maybe_auto_save_dirty_form(cx);
        }
        if self.panes.records.len() == 1 {
            if let Some(jobs) = self.active_background_jobs_summary() {
                self.status_message =
                    tr!("Background work running (%@) — keep window open or wait for tasks to finish", jobs);
                cx.notify();
                return;
            }
            let fresh = new_uuid();
            self.panes.records = vec![PaneRecord::new(fresh.clone(), None)];
            self.panes.tree = PaneTree::single(fresh.clone());
            self.panes.active = fresh;
            self.panes.persist = true;
            self.clear_browser_folder(window, cx);
            self.status_message = tr!("Closed tab — opened empty workspace").to_string();
            self.save_workspace_settings();
            return;
        }
        let replacement = self.panes.replacement_for(id);
        self.panes.tree.remove(id);
        self.panes.records.retain(|r| r.id != id);
        self.panes.persist = true;
        if self.panes.active == id {
            let next = replacement
                .or_else(|| self.panes.visible_ids().into_iter().next())
                .unwrap_or_else(|| self.panes.records[0].id.clone());
            self.panes.tree.select(&next);
            self.panes.active = next;
            self.show_active_pane_folder(window, cx);
        }
        self.after_pane_layout_change(window, cx);
    }

    /// View › Close Tab and ⌘W with several panes.
    pub(super) fn close_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.panes.active.clone();
        self.close_pane(&id, window, cx);
    }

    /// The tab bar's Merge All Splits into Tabs.
    pub(super) fn merge_all_panes_into_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.panes.tree.clone();
        let active = self.panes.active.clone();
        self.panes.tree.merge_all_into_tabs(Some(&active));
        if self.panes.tree != before {
            self.after_pane_layout_change(window, cx);
        }
    }

    /// Drag and drop: move a tab into a tab bar or onto a pane edge; it becomes active.
    pub(super) fn move_pane(
        &mut self,
        id: &str,
        group: &str,
        edge: DropEdge,
        tab_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved = self.panes.tree.move_pane(id, group, edge, tab_index);
        if self.panes.active == id {
            self.panes.tree.select(id);
            if moved {
                self.after_pane_layout_change(window, cx);
            }
        } else {
            self.activate_pane(id, window, cx);
        }
    }

    pub(super) fn set_pane_fractions(&mut self, split_id: &str, fractions: &[f64], cx: &mut Context<Self>) {
        self.panes.tree.set_fractions(fractions, split_id);
        cx.notify();
    }

    /// After the tree changed: list newly visible panes, drop unused thumbnails, persist.
    fn after_pane_layout_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panes.persist = true;
        self.panes.drop_target = None;
        self.refresh_visible_pane_listings(window, cx);
        self.prune_shared_thumbnails();
        self.save_workspace_settings();
        cx.notify();
    }

    // MARK: Inactive pane listings

    /// Lists the folder of every on-screen inactive pane that isn't listed yet or was hidden.
    /// Hidden tabs keep their listing (in the order their sort and filters gave it) and a
    /// budget of thumbnails; shown again, they list their folder again in that order and load
    /// only what they lost.
    pub(super) fn refresh_visible_pane_listings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.panes.active.clone();
        let visible = self.panes.visible_ids();
        let mut stale: Vec<(PaneId, PathBuf)> = Vec::new();
        for record in &mut self.panes.records {
            let on_screen = record.id != active && visible.contains(&record.id);
            let was_shown = std::mem::replace(&mut record.view.shown, on_screen);
            let Some(dir) = record.dir.clone() else {
                continue;
            };
            if on_screen && (!was_shown || record.view.listed_dir.as_ref() != Some(&dir)) {
                stale.push((record.id.clone(), dir));
            }
        }
        for (id, dir) in stale {
            self.load_pane_listing(&id, dir, window, cx);
        }
    }

    /// Scans `dir` for an inactive pane and loads the thumbnails it lacks into the shared cache
    /// (and rating and label for cards it lacks) in the background. A pane listing the same
    /// folder again keeps its order.
    fn load_pane_listing(&mut self, id: &str, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.panes.load_gen = self.panes.load_gen.wrapping_add(1);
        let load_gen = self.panes.load_gen;
        let scanned = if dir.is_dir() { scan_directory(&dir).unwrap_or_default() } else { Vec::new() };
        let Some(record) = self.panes.record_mut(id) else {
            return;
        };
        let photos = if record.view.listed_dir.as_ref() == Some(&dir) && !record.view.photos.is_empty() {
            merge_listing(&record.view.photos, &record.view.known, scanned, |p| &p.path)
        } else {
            record.view.cards.clear();
            scanned
        };
        let paths: Vec<PathBuf> = photos.iter().map(|p| p.path.clone()).collect();
        let listed: HashSet<&PathBuf> = paths.iter().collect();
        record.view.cards.retain(|p, _| listed.contains(p));
        let need_card: HashSet<PathBuf> =
            paths.iter().filter(|p| !record.view.cards.contains_key(*p)).cloned().collect();
        record.view.listed_dir = Some(dir);
        record.view.photos = Rc::new(photos);
        record.view.load_gen = load_gen;
        let cached: Arc<HashSet<PathBuf>> =
            Arc::new(paths.iter().filter(|p| self.thumbnails.contains_key(*p)).cloned().collect());
        let paths: Vec<PathBuf> =
            paths.into_iter().filter(|p| need_card.contains(p) || !cached.contains(p)).collect();
        if paths.is_empty() {
            return;
        }
        let pane = id.to_string();
        let decoder = self.decoder.clone();
        let need_card = Arc::new(need_card);
        cx.spawn_in(window, async move |this, cx| {
            for chunk in paths.chunks(12) {
                let batch = chunk.to_vec();
                let dec = decoder.clone();
                let cached = cached.clone();
                let need_card = need_card.clone();
                let loaded: Vec<(PathBuf, Option<PaneCard>, Option<(VisualFingerprint, ThumbnailEntry)>)> = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        batch
                            .par_iter()
                            .map(|p| {
                                let card = need_card.contains(p).then(|| {
                                    let m = read_metadata(p).metadata;
                                    PaneCard { rating: m.rating, label: m.color_label, rejected: m.rejected }
                                });
                                let thumb = (!cached.contains(p))
                                    .then(|| dec.load_thumbnail(p, THUMB_MAX_EDGE).ok())
                                    .flatten()
                                    .and_then(|t| {
                                        let fp = VisualFingerprint::from_bgra8(&t.bgra, t.width, t.height);
                                        let image = bgra8_to_render_image(t.width, t.height, t.bgra.clone())?;
                                        Some((fp, ThumbnailEntry { image: Arc::new(image), bgra: t.bgra, width: t.width, height: t.height }))
                                    });
                                (p.clone(), card, thumb)
                            })
                            .collect()
                    })
                    .await;
                let keep_going = this
                    .update_in(cx, |app, _window, cx| {
                        let visible = app.panes.visible_ids().contains(&pane);
                        let Some(record) = app.panes.record_mut(&pane) else {
                            return false;
                        };
                        if record.view.load_gen != load_gen || !visible {
                            return false;
                        }
                        for (path, card, thumb) in loaded {
                            if let Some(card) = card {
                                record.view.cards.insert(path.clone(), card);
                            }
                            if let Some((fp, entry)) = thumb {
                                app.fingerprints.entry(path.clone()).or_insert(fp);
                                app.thumbnails.entry(path).or_insert(entry);
                            }
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    /// Card size, thumbnail height and grid row height (card plus gap) shared by every pane.
    pub(super) fn pane_card_metrics(&self) -> (f32, f32, f32) {
        let card_w = self.thumb_card_width;
        let thumb_h = self.thumb_height();
        let footer = if self.show_filename { 16.0 + 3.0 } else { 0.0 } + 14.0;
        let card_h = 4.0 + thumb_h + 5.0 + footer + 4.0;
        (card_w, thumb_h, card_h + 14.0)
    }

    /// A click in an inactive pane's grid: activate the pane, then select (or open) the photo.
    pub(super) fn click_in_inactive_pane(
        &mut self,
        id: &str,
        path: Option<PathBuf>,
        cmd: bool,
        shift: bool,
        double: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_input = None;
        self.context_menu = None;
        self.toolbar_popover = ToolbarPopover::None;
        self.activate_pane(id, window, cx);
        let Some(path) = path else {
            return;
        };
        let Some(idx) = self.photos.iter().position(|p| p.path == path) else {
            return;
        };
        if double && !cmd && !shift {
            self.open_in_editor(idx, window, cx);
        } else {
            self.select_photo(idx, cmd, shift, window, cx);
        }
    }

    // MARK: Opening folders in panes

    /// Open a folder in the pane that already shows it, else in the active pane when it is
    /// empty, else in a new tab (SwiftUI `openFolderInNewTabOrFocus`).
    pub(super) fn open_folder_in_new_tab_or_focus(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = normalized_folder(&dir);
        let existing = self
            .panes
            .records
            .iter()
            .find(|r| r.dir.as_ref().is_some_and(|d| file_ops_same_folder(d, &target)))
            .map(|r| r.id.clone());
        if let Some(id) = existing {
            if id == self.panes.active {
                // Refresh the folder the active pane shows (or load it at launch).
                self.load_directory(target, window, cx);
            } else {
                self.activate_pane(&id, window, cx);
            }
        } else if self.panes.active_record().dir.is_none() || self.current_dir.is_none() {
            self.load_directory(target, window, cx);
        } else if self.panes.can_add() {
            self.add_browser_tab(None, window, cx);
            self.load_directory(target, window, cx);
        } else {
            self.load_directory(target, window, cx);
        }
        if self.mode != ViewMode::Browser {
            self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
            self.set_main_view_mode(ViewMode::Browser);
        }
        cx.notify();
    }

    /// Open imported shoot folders as tabs (up to the pane limit), activating the first
    /// (SwiftUI `openImportedFoldersAsTabs`).
    pub(super) fn open_imported_folders_as_tabs(
        &mut self,
        folders: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut unique: Vec<PathBuf> = Vec::new();
        for f in folders {
            if !f.is_dir() {
                continue;
            }
            let f = normalized_folder(&f);
            if !unique.iter().any(|u| file_ops_same_folder(u, &f)) {
                unique.push(f);
            }
        }
        if unique.is_empty() {
            return;
        }
        let mut first: Option<PaneId> = None;
        let mut skipped = 0usize;
        for (index, folder) in unique.iter().enumerate() {
            let existing = self
                .panes
                .records
                .iter()
                .find(|r| r.dir.as_ref().is_some_and(|d| file_ops_same_folder(d, folder)))
                .map(|r| r.id.clone());
            if let Some(id) = existing {
                // List it again: the import just added photos.
                if id == self.panes.active {
                    self.load_directory(folder.clone(), window, cx);
                } else if let Some(r) = self.panes.record_mut(&id) {
                    r.view.listed_dir = None;
                }
                first.get_or_insert(id);
            } else if index == 0 && self.panes.active_record().dir.is_none() {
                let active = self.panes.active.clone();
                self.load_directory(folder.clone(), window, cx);
                first.get_or_insert(active);
            } else if let Some(empty) = self.panes.records.iter().find(|r| r.dir.is_none()).map(|r| r.id.clone()) {
                // An empty background tab takes the folder without being loaded yet.
                if let Some(r) = self.panes.record_mut(&empty) {
                    r.dir = Some(folder.clone());
                }
                first.get_or_insert(empty);
            } else if self.panes.can_add() {
                let group = self.panes.tree.group_containing(&self.panes.active).map(|g| g.id.clone());
                let id = self.panes.add_record(Some(folder.clone()));
                if let Some(group) = group {
                    self.panes.tree.add_tab(id.clone(), &group, None);
                    // Adding selects the tab; keep the active pane in front until activation.
                    self.panes.tree.select(&self.panes.active.clone());
                }
                first.get_or_insert(id);
            } else {
                skipped += 1;
            }
        }
        match first {
            Some(id) => {
                self.activate_pane(&id, window, cx);
                self.refresh_visible_pane_listings(window, cx);
            }
            None => {
                // Every tab holds another folder: load the first import into the active tab.
                self.load_directory(unique[0].clone(), window, cx);
                skipped = skipped.saturating_sub(1);
            }
        }
        self.panes.persist = true;
        self.save_workspace_settings();
        if skipped > 0 {
            let opened = unique.len().saturating_sub(skipped);
            self.status_message = tr!("Opened %lld of %lld imported folders in tabs (tab limit reached). Open remaining folders from Activity.", opened, unique.len());
        }
        if self.mode != ViewMode::Browser {
            self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
            self.set_main_view_mode(ViewMode::Browser);
        }
        cx.notify();
    }

    /// Tab menu › Show in Sidebar: reveal the tab's folder in the sidebar.
    pub(super) fn show_pane_in_sidebar(&mut self, id: &str, cx: &mut Context<Self>) {
        self.panes.context_menu = None;
        let Some(dir) = self.panes.record(id).and_then(|r| r.dir.clone()) else {
            return;
        };
        let norm = Self::normalize_dir_key(&dir);
        self.show_sidebar = true;
        self.expand_sidebar_to_dir(&norm);
        self.sidebar_highlighted_dir = Some(norm.clone());
        self.status_message = tr!("Highlighted %@ in sidebar", norm.file_name().and_then(|s| s.to_str()).unwrap_or("folder"));
        cx.notify();
    }

    /// Tab menu › Copy / Move Selected Photos Here (a Rust extra kept from the old second
    /// pane): the active pane's selection, with sidecars, into `id`'s folder.
    pub(super) fn transfer_selection_to_pane(
        &mut self,
        id: &str,
        move_files: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panes.context_menu = None;
        let Some(dst_dir) = self.panes.record(id).and_then(|r| r.dir.clone()) else {
            return;
        };
        let Some(src_dir) = self.current_dir.clone() else {
            return;
        };
        if file_ops_same_folder(&src_dir, &dst_dir) {
            self.status_message = tr!("That tab already shows this folder").to_string();
            cx.notify();
            return;
        }
        if move_files {
            // The same bundle move as Move to Folder, with its ledger and face cleanup.
            self.move_selection_into(dst_dir, window, cx);
            return;
        }
        let idxs: Vec<usize> = self.selected_indices.iter().copied().collect();
        let src_paths: Vec<PathBuf> = self
            .expand_with_paired_siblings(&idxs)
            .into_iter()
            .filter_map(|i| self.photos.get(i).map(|e| e.path.clone()))
            .collect();
        if src_paths.is_empty() {
            self.status_message = tr!("Select photos to copy or move").to_string();
            cx.notify();
            return;
        }
        let dir_name = crate::rename::path_file_name(&dst_dir);
        self.status_message = if src_paths.len() == 1 {
            tr!("Copying 1 photo to “%@”…", dir_name)
        } else {
            tr!("Copying %lld photos to “%@”…", src_paths.len(), dir_name)
        };
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let copy_dest = dst_dir.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move { crate::file_ops::copy_bundles(&src_paths, &copy_dest) })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                let copied = outcome.completed.len();
                let mut message = if copied == 1 {
                    tr!("Copied 1 photo to “%@”", dir_name)
                } else {
                    tr!("Copied %lld photos to “%@”", copied, dir_name)
                };
                if let Some((src, err)) = outcome.failures.first() {
                    let src_name = crate::rename::path_file_name(src);
                    message = if outcome.failures.len() == 1 {
                        tr!("%1$@; 1 issue (%2$@: %3$@)", message, src_name, err)
                    } else {
                        tr!("%1$@; %2$lld issues (%3$@: %4$@)", message, outcome.failures.len(), src_name, err)
                    };
                }
                app.relist_panes_showing(&dst_dir, window, cx);
                app.status_message = message;
                app.log_activity(app.status_message.clone(), !outcome.failures.is_empty());
                cx.notify();
            });
        })
        .detach();
    }

    /// Relists every tab showing `folder` after files were added to or removed from it.
    pub(super) fn relist_panes_showing(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let mut stale = false;
        for record in &mut self.panes.records {
            if record.dir.as_deref().is_some_and(|dir| file_ops_same_folder(dir, folder)) {
                record.view.listed_dir = None;
                stale = true;
            }
        }
        if stale {
            self.refresh_visible_pane_listings(window, cx);
        }
    }

    /// Keeps pane folders pointing at a renamed or moved folder.
    pub(super) fn remap_pane_folders(&mut self, remap: &dyn Fn(&Path) -> Option<PathBuf>) {
        for record in &mut self.panes.records {
            if let Some(dir) = record.dir.as_ref()
                && let Some(new_dir) = remap(dir)
            {
                record.dir = Some(normalized_folder(&new_dir));
                record.view.listed_dir = None;
            }
        }
    }
}

/// Whether two folder paths name the same directory (symlinks resolved when both exist).
fn file_ops_same_folder(a: &Path, b: &Path) -> bool {
    if normalized_folder(a) == normalized_folder(b) {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser_pane_tree::PaneNode;

    #[test]
    fn a_relisted_pane_keeps_its_order_and_filters() {
        let p = |s: &str| PathBuf::from(format!("/f/{s}"));
        // Listed sorted by rating with c hidden by a filter; d was deleted, e is new.
        let previous = vec![p("b"), p("d"), p("a")];
        let known: HashSet<PathBuf> = ["a", "b", "c", "d"].iter().map(|s| p(s)).collect();
        let scanned = vec![p("a"), p("b"), p("c"), p("e")];
        let merged = merge_listing(&previous, &known, scanned, |x| x);
        assert_eq!(merged, vec![p("b"), p("a"), p("e")]);
    }

    #[test]
    fn hidden_panes_keep_thumbnails_within_the_budget_most_recent_first() {
        let entry = |name: &str| PhotoEntry {
            path: PathBuf::from(format!("/f/{name}.jpg")),
            file_name: format!("{name}.jpg"),
            extension: "JPG".to_string(),
            is_raw: false,
            file_size_bytes: 0,
            date_added_secs: 0,
        };
        let mut panes = BrowserPanes::from_tabs(&[PathBuf::from("/f/a"), PathBuf::from("/f/b"), PathBuf::from("/f/c")], 0);
        let ids: Vec<PaneId> = panes.records.iter().map(|r| r.id.clone()).collect();
        // The active tab's listing lives in the browser, not its record.
        for (i, (names, seq)) in [(vec![], 0), (vec!["b0", "b1", "b2"], 1), (vec!["c0", "c1"], 2)].into_iter().enumerate() {
            let view = &mut panes.record_mut(&ids[i]).unwrap().view;
            view.photos = Rc::new(names.iter().map(|n| entry(n)).collect());
            view.last_active = seq;
        }
        // Tab a is active; b and c are hidden tabs and c was active more recently.
        let kept = panes.retained_thumbnail_paths(3);
        let names: HashSet<String> =
            kept.iter().map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["c0", "c1", "b0"].iter().map(|s| s.to_string()).collect());
    }

    fn session() -> SessionSnapshot {
        let json = serde_json::json!({
            "version": 1,
            "panes": [
                {"id": "11111111-1111-4111-8111-111111111111", "folderURL": "file:///Shoots/A/", "bookmarkData": "AQ=="},
                {"id": "22222222-2222-4222-8222-222222222222", "folderURL": "file:///Shoots/B/"},
                {"id": "33333333-3333-4333-8333-333333333333"}
            ],
            "primaryPaneID": "22222222-2222-4222-8222-222222222222",
            "activePaneID": "33333333-3333-4333-8333-333333333333",
            "root": {"split": {"_0": {"id": "AAAAAAAA-0000-4000-8000-000000000001", "axis": "horizontal", "fractions": [0.6, 0.4], "children": [
                {"group": {"_0": {"id": "AAAAAAAA-0000-4000-8000-000000000002", "paneIDs": ["11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222"], "selectedPaneID": "11111111-1111-4111-8111-111111111111"}}},
                {"group": {"_0": {"id": "AAAAAAAA-0000-4000-8000-000000000003", "paneIDs": ["33333333-3333-4333-8333-333333333333"], "selectedPaneID": "33333333-3333-4333-8333-333333333333"}}}
            ]}}}
        });
        SessionSnapshot::from_json(&json).unwrap()
    }

    #[test]
    fn restore_keeps_primary_first_and_round_trips() {
        let snapshot = session();
        let panes = BrowserPanes::from_session(&snapshot).unwrap();
        assert_eq!(panes.records[0].id, "22222222-2222-4222-8222-222222222222", "primary is records[0]");
        assert_eq!(panes.active, "33333333-3333-4333-8333-333333333333");
        assert_eq!(panes.records.len(), 3);
        assert!(panes.record("33333333-3333-4333-8333-333333333333").unwrap().dir.is_none());
        let mut back = panes.snapshot();
        // Bookmarks come back when written over the stored session.
        back = back.with_bookmarks_from(Some(&snapshot));
        assert_eq!(back, snapshot);
    }

    #[test]
    fn closing_picks_the_neighbour_tab() {
        let panes = BrowserPanes::from_session(&session()).unwrap();
        assert_eq!(
            panes.replacement_for("11111111-1111-4111-8111-111111111111").as_deref(),
            Some("22222222-2222-4222-8222-222222222222")
        );
        assert_eq!(panes.replacement_for("33333333-3333-4333-8333-333333333333"), None);
    }

    #[test]
    fn legacy_tabs_become_one_group() {
        let panes = BrowserPanes::from_tabs(&[PathBuf::from("/a/"), PathBuf::from("/b")], 1);
        assert_eq!(panes.tree.group_count(), 1);
        assert_eq!(panes.tree.visible_pane_ids(), vec![panes.active.clone()]);
        assert_eq!(panes.flattened_tabs(), (vec![PathBuf::from("/a"), PathBuf::from("/b")], 1));
        assert!(matches!(panes.snapshot().root, PaneNode::Group(_)));
    }

    fn bounds_of(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn drop_targets_follow_swiftui_zones() {
        let a: PaneId = "a".into();
        let b: PaneId = "b".into();
        let mut tree = PaneTree::single(a.clone());
        let group = tree.groups()[0].id.clone();
        tree.add_tab(b.clone(), &group, None);
        let mut frames = PaneFrames::default();
        frames.tab_bars.insert(group.clone(), bounds_of(0.0, 0.0, 400.0, 28.0));
        frames.tabs.insert(a.clone(), bounds_of(0.0, 0.0, 150.0, 28.0));
        frames.tabs.insert(b.clone(), bounds_of(150.0, 0.0, 150.0, 28.0));
        frames.contents.insert(group.clone(), bounds_of(0.0, 29.0, 400.0, 400.0));

        // The middle of its own group: never mind.
        assert_eq!(resolve_drop_target(&tree, &frames, &b, point(px(200.0), px(200.0))), None);
        // The right quarter splits.
        let right = resolve_drop_target(&tree, &frames, &b, point(px(390.0), px(200.0))).unwrap();
        assert_eq!(right.edge, DropEdge::Trailing);
        assert_eq!(right.highlight, bounds_of(200.0, 29.0, 200.0, 400.0));
        // Before the first tab in the tab bar reorders.
        let bar = resolve_drop_target(&tree, &frames, &b, point(px(20.0), px(10.0))).unwrap();
        assert_eq!((bar.edge, bar.tab_index, bar.insertion_x), (DropEdge::Center, Some(0), Some(px(0.0))));
        // Dropping where it already is changes nothing.
        assert_eq!(resolve_drop_target(&tree, &frames, &b, point(px(320.0), px(10.0))), None);
    }

    #[test]
    fn divider_drag_respects_the_minimum_extent() {
        let start = [0.5, 0.5];
        let f = dragged_fractions(&start, 0, 100.0, 1000.0).unwrap();
        assert!((f[0] - 0.6).abs() < 1e-6 && (f[1] - 0.4).abs() < 1e-6);
        let f = dragged_fractions(&start, 0, -900.0, 1000.0).unwrap();
        assert!((f[0] - 0.14).abs() < 1e-6, "clamped to 140px: {f:?}");
        assert_eq!(dragged_fractions(&start, 1, 10.0, 1000.0), None);
    }

    #[test]
    fn adjacent_wraps_in_reading_order() {
        let order: Vec<PaneId> = vec!["a".into(), "b".into(), "c".into()];
        assert_eq!(adjacent_pane(&order, "c", 1).as_deref(), Some("a"));
        assert_eq!(adjacent_pane(&order, "a", -1).as_deref(), Some("c"));
        assert_eq!(adjacent_pane(&order[..1], "a", 1), None);
    }

    #[test]
    fn other_visible_folders_skip_the_active_pane() {
        let mut panes = BrowserPanes::from_session(&session()).unwrap();
        panes.record_mut("33333333-3333-4333-8333-333333333333").unwrap().dir = Some(PathBuf::from("/Shoots/C"));
        let others = panes.other_visible_folders();
        assert!(others.contains(Path::new("/Shoots/A")));
        assert!(!others.contains(Path::new("/Shoots/C")));
        assert!(!others.contains(Path::new("/Shoots/B")), "hidden tab");
    }
}
