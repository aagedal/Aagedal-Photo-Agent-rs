//! State and actions of the face workspace: the group grid and the face review queue
//! (SwiftUI `ExpandedFaceManagementView`, `FaceSelectionState`, `FaceGroupCollectionController`
//! and `FaceReviewSidebar`). Drawing lives in `ui_face_grid` and `ui_review_queue`, keys in
//! `face_grid_keys`; the grid geometry and wording are UI-free (`crate::face_grid`,
//! `crate::face_review_text`).

use super::*;
use crate::face_grid::{self as grid, GridCard, GridLayout, GroupSortMode, NameSuggestion, ReviewTarget};
use crate::face_id::{FaceId, GroupId};
use crate::face_review::{FaceReviewItem, FaceReviewKind};
use std::time::Duration;

/// Owner of the clean feed's review preview while the face queue shows a photo.
pub(crate) const FACE_REVIEW_OWNER: &str = "faceReview";

/// SwiftUI defaults keys (`@AppStorage` in `FaceReviewSidebar`), shared with the jersey queue
/// where SwiftUI shares them.
pub(crate) const KEY_FACE_QUEUE_WIDTH: &str = "faceReviewSidebarWidth";
pub(crate) const KEY_FACE_QUEUE_COLLAPSED: &str = "faceReviewSidebarCollapsed";
pub(crate) const KEY_QUEUE_EXPANDED: &str = "reviewQueueExpanded";
pub(crate) const KEY_QUEUE_EXPANDED_WIDTH: &str = "reviewQueueExpandedWidth";

/// Hover delay before a face's surroundings show (`FaceGroupCardView` hover preview).
const HOVER_DELAY: Duration = Duration::from_millis(450);
/// A preview that just closed hands over to the next tile at once.
const HOVER_HANDOVER: Duration = Duration::from_millis(250);
/// A reveal asked for just before a data update runs again after it.
const REVEAL_RERUN: Duration = Duration::from_millis(1500);
/// How long the active review card keeps being scrolled into view while it settles.
const ACTIVE_CARD_SETTLE: Duration = Duration::from_millis(700);

const THUMB_LIMIT: usize = 600;
const PHOTO_PREVIEW_LIMIT: usize = 6;
const PHOTO_PREVIEW_EDGE: u32 = 1400;
const THUMB_BATCH: usize = 160;

/// Which side of the face workspace has the keyboard (`FaceSelectionState.KeyboardArea`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FaceKeyboardArea {
    #[default]
    Faces,
    Queue,
}

/// A decoded photo for the hover preview, the review card and the clean feed.
#[derive(Clone)]
pub(crate) struct PhotoPreview {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

/// A small LRU of GPU images that frees evicted ones from the atlas.
pub(crate) struct ImageLru<K: std::hash::Hash + Eq + Clone, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
    limit: usize,
    pub loading: HashSet<K>,
    pub failed: HashSet<K>,
}

impl<K: std::hash::Hash + Eq + Clone, V: Clone> ImageLru<K, V> {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            limit,
            loading: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        self.map.get(key)
    }

    pub fn contains(&self, key: &K) -> bool {
        self.map.contains_key(key)
    }

    pub(crate) fn touch(&mut self, key: &K) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            let k = self.order.remove(pos).expect("position is valid");
            self.order.push_back(k);
        }
    }

    /// Inserts and returns what fell out.
    pub(crate) fn insert(&mut self, key: K, value: V) -> Vec<V> {
        let mut evicted = Vec::new();
        if let Some(old) = self.map.insert(key.clone(), value) {
            evicted.push(old);
            self.order.retain(|k| k != &key);
        }
        self.order.push_back(key);
        while self.map.len() > self.limit {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some(v) = self.map.remove(&oldest) {
                evicted.push(v);
            }
        }
        evicted
    }

    pub(crate) fn clear(&mut self) -> Vec<V> {
        self.order.clear();
        self.loading.clear();
        self.failed.clear();
        self.map.drain().map(|(_, v)| v).collect()
    }
}

/// One entry of a face workspace menu (tile, group header, Sort, More).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FaceMenuAction {
    PreviewPhoto(FaceId),
    ConfirmMatches(Vec<FaceId>),
    RejectFaces(Vec<FaceId>, GroupId),
    SetKeyArt(GroupId, FaceId),
    MoveToNewGroup { faces: Vec<FaceId>, and_name: bool },
    SeparateGroups(Vec<FaceId>),
    Ungroup(Vec<FaceId>),
    DeleteFaces(Vec<FaceId>),
    SplitAllUnmatched,
    Rename(GroupId),
    ResetName(GroupId),
    ApplyName(GroupId),
    AddToKnownPeople(GroupId),
    ToggleExcluded(GroupId),
    UngroupAll(GroupId),
    DeleteGroupFaces(GroupId),
    DeleteGroupAndPhotos(GroupId),
    FilterBrowser(GroupId),
    Inspect(GroupId),
    Sort(GroupSortMode),
    RescanFaces,
    ScanJerseys,
    ScanFacesAndJerseys { force_full: bool },
    DeleteAllFaceData,
    MatchKnownPeople,
    OpenKnownPeople,
    ApplyAllNames,
    OpenTeams,
    OpenBrowser,
    /// Sports lens entries (`jersey_workspace`).
    Jersey(super::jersey_workspace::JerseyMenuAction),
}

#[derive(Clone, Debug)]
pub(crate) enum FaceMenuEntry {
    Item {
        label: String,
        action: FaceMenuAction,
        enabled: bool,
        destructive: bool,
        checked: bool,
        tooltip: Option<String>,
    },
    Separator,
}

impl FaceMenuEntry {
    pub fn item(label: impl Into<String>, action: FaceMenuAction) -> Self {
        FaceMenuEntry::Item {
            label: label.into(),
            action,
            enabled: true,
            destructive: false,
            checked: false,
            tooltip: None,
        }
    }

    pub fn enabled(mut self, on: bool) -> Self {
        if let FaceMenuEntry::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }

    pub fn destructive(mut self) -> Self {
        if let FaceMenuEntry::Item { destructive, .. } = &mut self {
            *destructive = true;
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        if let FaceMenuEntry::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        if let FaceMenuEntry::Item { tooltip, .. } = &mut self {
            *tooltip = Some(text.into());
        }
        self
    }
}

/// An open menu, at a window position.
#[derive(Clone, Debug)]
pub(crate) struct FaceMenu {
    pub position: Point<Pixels>,
    pub entries: Vec<FaceMenuEntry>,
}

/// The face under the pointer and whether its surroundings are showing.
#[derive(Clone, Debug)]
pub(crate) struct FaceHover {
    pub face: FaceId,
    /// Window position of the tile's top-right corner.
    pub anchor: Point<Pixels>,
    pub open: bool,
    generation: u64,
}

/// What resting the pointer on a picture in a face review card shows (`hoverPreview`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueuePreview {
    /// The face with its hair and shirt (`FaceContextHoverPreview`): the group's other faces,
    /// the compared people's faces and a collapsed question's face.
    FaceContext(FaceId),
    /// The whole photo with the shirt numbers boxed: the main face in the narrow queue.
    Photo(FaceId),
    /// A Known People picture, larger.
    KnownPerson(FaceId),
}

impl QueuePreview {
    /// The face whose photo the preview needs.
    pub fn photo_face(self) -> Option<FaceId> {
        match self {
            Self::FaceContext(f) | Self::Photo(f) => Some(f),
            Self::KnownPerson(_) => None,
        }
    }
}

pub(crate) struct QueueHover {
    pub target: QueuePreview,
    pub open: bool,
    generation: u64,
}

/// The review queue's own UI state (`FaceReviewSidebar` `@State` / `@AppStorage`).
pub(crate) struct ReviewQueueShellState {
    pub width: f32,
    pub expanded_width: f32,
    pub expanded: bool,
    pub collapsed: bool,
    /// Resize drag: pointer x and width at its start.
    pub drag: Option<(f32, f32)>,
    pub scroll: ScrollHandle,
    width_key: &'static str,
    collapsed_key: Option<&'static str>,
    /// The active row to keep in view, and until when.
    pub scroll_active: Option<(usize, Instant)>,
}

impl ReviewQueueShellState {
    /// Loads the queue's widths and flags from the SwiftUI defaults keys.
    pub(crate) fn load(width_key: &'static str, collapsed_key: Option<&'static str>) -> Self {
        let d = crate::swift_defaults::shared();
        Self {
            width: d
                .float(width_key)
                .map(|v| v as f32)
                .unwrap_or(340.0)
                .clamp(280.0, 540.0),
            expanded_width: d
                .float(KEY_QUEUE_EXPANDED_WIDTH)
                .map(|v| v as f32)
                .unwrap_or(760.0)
                .clamp(560.0, 1400.0),
            expanded: d.bool(KEY_QUEUE_EXPANDED).unwrap_or(false),
            collapsed: collapsed_key.and_then(|k| d.bool(k)).unwrap_or(false),
            drag: None,
            scroll: ScrollHandle::new(),
            width_key,
            collapsed_key,
            scroll_active: None,
        }
    }

    pub(crate) fn current_width(&self) -> f32 {
        if self.expanded { self.expanded_width } else { self.width }
    }

    pub(crate) fn width_range(&self) -> (f32, f32) {
        if self.expanded { (560.0, 1400.0) } else { (280.0, 540.0) }
    }

    /// Follows a resize drag (the handle is on the left edge, so moving left widens).
    pub(crate) fn drag_to(&mut self, x: f32) {
        let Some((start_x, start_width)) = self.drag else {
            return;
        };
        let (lo, hi) = self.width_range();
        let w = (start_width - (x - start_x)).clamp(lo, hi);
        if self.expanded {
            self.expanded_width = w;
        } else {
            self.width = w;
        }
    }

    /// Ends a resize drag and stores the width.
    pub(crate) fn end_drag(&mut self) {
        if self.drag.take().is_some() {
            let d = crate::swift_defaults::shared();
            let _ = if self.expanded {
                d.set_float(KEY_QUEUE_EXPANDED_WIDTH, self.expanded_width as f64)
            } else {
                d.set_float(self.width_key, self.width as f64)
            };
        }
    }

    pub(crate) fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
        let _ = crate::swift_defaults::shared().set_bool(KEY_QUEUE_EXPANDED, self.expanded);
    }

    pub(crate) fn set_collapsed(&mut self, collapsed: bool) {
        self.collapsed = collapsed;
        if let Some(key) = self.collapsed_key {
            let _ = crate::swift_defaults::shared().set_bool(key, collapsed);
        }
    }

    /// Keep row `index` in view while it settles (centred, or from its top when taller).
    pub(crate) fn keep_row_in_view(&mut self, index: usize) {
        self.scroll_active = Some((index, Instant::now() + ACTIVE_CARD_SETTLE));
    }

    /// Scrolls the active row into view; returns true while it still needs frames.
    pub(crate) fn settle_active_row(&mut self) -> bool {
        let Some((index, until)) = self.scroll_active else {
            return false;
        };
        if Instant::now() > until {
            self.scroll_active = None;
            return false;
        }
        let (Some(item), view) = (self.scroll.bounds_for_item(index), self.scroll.bounds()) else {
            return true;
        };
        let view_h = f32::from(view.size.height);
        if view_h <= 0.0 {
            return true;
        }
        let offset = f32::from(self.scroll.offset().y);
        let top = f32::from(item.origin.y) - f32::from(view.origin.y) - offset;
        let h = f32::from(item.size.height);
        let max = f32::from(self.scroll.max_offset().y.max(px(0.0)));
        let target = if h + 24.0 > view_h {
            top - 8.0
        } else {
            top + h / 2.0 - view_h / 2.0
        };
        let target = target.clamp(0.0, max.max(0.0));
        if (target + offset).abs() > 0.5 {
            self.scroll.set_offset(point(px(0.0), px(-target)));
        }
        true
    }
}

/// The name fields' suggestion list state (shared: only one name field is open at a time).
#[derive(Default, Clone)]
pub(crate) struct NameFieldUi {
    /// A highlight picked with the arrows, for the text it was picked on.
    pub highlight: Option<(String, Option<usize>)>,
    /// Escape hid the list for this text.
    pub dismissed_for: Option<String>,
}

/// Face workspace state on [`PhotoApp`] (`app.face_ws`).
pub(crate) struct FaceWorkspace {
    // Selection and focus (`FaceSelectionState`); the selected faces are
    // `PhotoApp::selected_face_detections`.
    pub focused_face: Option<FaceId>,
    pub anchor_face: Option<FaceId>,
    pub keyboard_area: FaceKeyboardArea,
    /// Where the open review question points, marked in yellow. The jersey queue sets
    /// `NewGroup` / `NewPlayer` targets and notes here too.
    pub review_target: Option<ReviewTarget>,
    reveal: Option<(GroupId, Instant)>,
    reveal_pending: bool,
    scroll_to_group: Option<GroupId>,
    /// Reveal the focused tile after a keyboard move.
    reveal_focused_tile: bool,
    pub pending_name_edit: Option<GroupId>,
    pub expanded: HashSet<GroupId>,
    pub sort_mode: GroupSortMode,
    pub grid_scroll: ScrollHandle,
    last_grid_offset: f32,
    grid_width: f32,
    pub hover: Option<FaceHover>,
    hover_generation: u64,
    hover_closed_at: Option<Instant>,
    /// A face in a review card is hovered: its preview, once the pause is over.
    pub queue_hover: Option<QueueHover>,
    pub menu: Option<FaceMenu>,
    /// `lastQuickNaming`: the group the strip or a 1–9 key just named, for its Undo.
    pub last_quick_naming: Option<(GroupId, String)>,
    pub thumbs: ImageLru<FaceId, Arc<RenderImage>>,
    pub person_thumbs: ImageLru<FaceId, Arc<RenderImage>>,
    pub photos: ImageLru<String, PhotoPreview>,
    thumbs_in_flight: bool,
    folder: Option<PathBuf>,
    // Caches, rebuilt in the tick.
    pub cards: Rc<Vec<GridCard>>,
    cards_key: Option<(u64, u64, u32, GroupSortMode, FaceGroupFilter, String, Option<String>, u64)>,
    pub layout: Rc<GridLayout>,
    layout_key: Option<(usize, u32, u64, u64)>,
    pub items: Rc<Vec<FaceReviewItem>>,
    /// What the review queue's jersey index was built from (`jerseyClaimIndexCache`).
    jersey_index_key: Option<u64>,
    pub all_items_count: usize,
    items_key: Option<(u64, u64, u32, u128, u64)>,
    scope_signature: String,
    scope_generation: u64,
    scope_checked_at: Option<Instant>,
    pub scope_active: bool,
    // Review queue.
    pub queue: ReviewQueueShellState,
    pub queue_focus: Option<String>,
    /// Questions put off with "Decide later" (L), in that order: they wait at the end of the
    /// queue. Only for this session; nothing about them is stored.
    pub deferred_ids: Vec<String>,
    /// The queue's ids as last shown, so a rebuild can keep the focused question's place.
    shown_ids: Vec<String>,
    pub queue_naming: Option<String>,
    pub queue_name_buf: TextFieldBuffer,
    pub name_field: NameFieldUi,
    queue_was_visible: bool,
    /// Clean feed review preview: photo path and owner ("faceReview", "jerseyReview").
    pub(crate) review_preview: Option<(PathBuf, &'static str)>,
    /// The sharpness slider's bounds (from its last paint) and drag state.
    pub slider_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub slider_drag: bool,
}

impl Default for FaceWorkspace {
    fn default() -> Self {
        Self {
            focused_face: None,
            anchor_face: None,
            keyboard_area: FaceKeyboardArea::Faces,
            review_target: None,
            reveal: None,
            reveal_pending: false,
            scroll_to_group: None,
            reveal_focused_tile: false,
            pending_name_edit: None,
            expanded: HashSet::new(),
            sort_mode: GroupSortMode::default(),
            grid_scroll: ScrollHandle::new(),
            last_grid_offset: 0.0,
            grid_width: 0.0,
            hover: None,
            hover_generation: 0,
            hover_closed_at: None,
            queue_hover: None,
            menu: None,
            last_quick_naming: None,
            thumbs: ImageLru::new(THUMB_LIMIT),
            person_thumbs: ImageLru::new(64),
            photos: ImageLru::new(PHOTO_PREVIEW_LIMIT),
            thumbs_in_flight: false,
            folder: None,
            cards: Rc::new(Vec::new()),
            cards_key: None,
            layout: Rc::new(GridLayout::default()),
            layout_key: None,
            items: Rc::new(Vec::new()),
            jersey_index_key: None,
            all_items_count: 0,
            items_key: None,
            scope_signature: String::new(),
            scope_generation: 0,
            scope_checked_at: None,
            scope_active: false,
            queue: ReviewQueueShellState::load(KEY_FACE_QUEUE_WIDTH, Some(KEY_FACE_QUEUE_COLLAPSED)),
            queue_focus: None,
            deferred_ids: Vec::new(),
            shown_ids: Vec::new(),
            queue_naming: None,
            queue_name_buf: TextFieldBuffer::single_line(""),
            name_field: NameFieldUi::default(),
            queue_was_visible: false,
            review_preview: None,
            slider_bounds: Rc::new(std::cell::Cell::new(None)),
            slider_drag: false,
        }
    }
}

/// A cheap fingerprint of the review state the queue items are built from.
fn review_fingerprint(review: &crate::face_review::FaceReviewState) -> u128 {
    let mut h: u128 = (review.doubts.len() as u128) << 96
        | (review.kp_suggestions.len() as u128) << 64
        | (review.merge_suggestions.len() as u128) << 32;
    for (face, doubt) in &review.doubts {
        h ^= face.0.as_u128().rotate_left(doubt.rank() as u32 * 7 + 1);
    }
    for s in &review.kp_suggestions {
        h ^= s.group_id.0.as_u128().rotate_left(3) ^ s.person_id.0.as_u128().rotate_left(11);
        h ^= s.target_group_id.map(|g| g.0.as_u128().rotate_left(17)).unwrap_or(0);
        h = h.wrapping_add(s.alternatives.len() as u128);
    }
    for m in &review.merge_suggestions {
        h ^= m.group1.0.as_u128().rotate_left(5) ^ m.group2.0.as_u128().rotate_left(23);
    }
    h
}

impl FaceWorkspace {
    /// Whether the queue shows at all: questions, a decision to undo, or questions the
    /// browser's filters hide.
    pub(crate) fn queue_has_content(&self, has_last_step: bool) -> bool {
        !self.items.is_empty() || has_last_step || self.hidden_by_filter() > 0
    }

    pub(crate) fn hidden_by_filter(&self) -> usize {
        if self.scope_active {
            self.all_items_count.saturating_sub(self.items.len())
        } else {
            0
        }
    }

    pub(crate) fn focused_item(&self) -> Option<&FaceReviewItem> {
        let id = self.queue_focus.as_deref()?;
        self.items.iter().find(|i| i.id() == id)
    }

    fn item_ids(&self) -> Vec<String> {
        self.items.iter().map(|i| i.id()).collect()
    }
}

impl PhotoApp {
    // ── Tick ────────────────────────────────────────────────────────────────────────────────

    /// Keeps the face workspace's caches, loads and scroll requests up to date. Called from
    /// `render` before drawing.
    pub(super) fn face_workspace_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_grid = self.mode == ViewMode::Faces && self.expanded_face_cluster.is_none();
        if self.face_ws.folder != self.current_dir {
            self.reset_face_workspace(cx);
        }
        if !in_grid {
            if self.face_ws.queue_was_visible {
                self.face_queue_did_close();
            }
            self.jersey_workspace_left();
            self.face_ws.hover = None;
            self.face_ws.queue_hover = None;
            self.face_ws.menu = None;
            return;
        }
        self.refresh_review_scope();
        self.jersey_workspace_tick(window, cx);
        self.refresh_face_cards();
        self.refresh_face_layout(window);
        self.refresh_face_jersey_index();
        self.refresh_face_review_items();
        self.sync_face_queue_focus();

        // Scrolling closes the hover preview.
        let offset = f32::from(self.face_ws.grid_scroll.offset().y);
        if (offset - self.face_ws.last_grid_offset).abs() > 0.5 {
            self.face_ws.last_grid_offset = offset;
            self.face_ws.hover = None;
        }
        self.run_face_grid_scroll_requests(window);
        if self.face_ws.queue.settle_active_row() {
            window.request_animation_frame();
        }
        if let Some(group) = self.face_ws.pending_name_edit
            && grid::card_index_for_group(&self.face_ws.cards, &self.face_db, group).is_some()
        {
            self.face_ws.pending_name_edit = None;
            self.begin_face_group_rename(group);
            self.face_ws.reveal = Some((group, Instant::now()));
            self.face_ws.reveal_pending = true;
            window.request_animation_frame();
        }
        self.load_visible_face_thumbs(cx);
        self.load_face_workspace_photos(cx);
    }

    pub(super) fn reset_face_workspace(&mut self, cx: &mut Context<Self>) {
        self.reset_jersey_ui(cx);
        let ws = &mut self.face_ws;
        let mut dropped = ws.thumbs.clear();
        dropped.extend(ws.person_thumbs.clear());
        let photos: Vec<Arc<RenderImage>> = ws.photos.clear().into_iter().map(|p| p.image).collect();
        dropped.extend(photos);
        ws.folder = self.current_dir.clone();
        ws.focused_face = None;
        ws.anchor_face = None;
        ws.review_target = None;
        ws.reveal = None;
        ws.reveal_pending = false;
        ws.scroll_to_group = None;
        ws.pending_name_edit = None;
        ws.expanded.clear();
        ws.hover = None;
        ws.menu = None;
        ws.last_quick_naming = None;
        ws.queue_focus = None;
        ws.deferred_ids.clear();
        ws.shown_ids.clear();
        ws.queue_naming = None;
        ws.cards_key = None;
        ws.layout_key = None;
        ws.items_key = None;
        ws.scope_signature.clear();
        ws.grid_scroll.set_offset(point(px(0.0), px(0.0)));
        for image in dropped {
            cx.drop_image(image, None);
        }
    }

    /// The queue went away: the keyboard goes back to the grid and nothing is marked
    /// (`queueDidClose`), and the clean feed stops showing its photo.
    fn face_queue_did_close(&mut self) {
        self.face_ws.queue_was_visible = false;
        // Switching to the Sports lens hands the keyboard and the target to the jersey queue.
        if !self.sports.ui.visible {
            self.face_ws.keyboard_area = FaceKeyboardArea::Faces;
            self.face_ws.review_target = None;
        }
        self.face_ws.queue_naming = None;
        self.face_ws.queue_hover = None;
        if self.active_input == Some(InputFieldId::FaceReviewName) {
            self.active_input = None;
        }
        self.clear_review_preview(FACE_REVIEW_OWNER);
    }

    /// Follows the browser's filters (`setReviewPhotoScope`). The face-group filter is this
    /// app's own and is left out, so filtering the browser to a person doesn't empty the queue.
    fn refresh_review_scope(&mut self) {
        let sig = format!(
            "{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}",
            {
                let mut c: Vec<String> = self.filter_colors.iter().map(|c| format!("{c:?}")).collect();
                c.sort();
                c
            },
            self.filter_min_rating,
            self.star_filter_mode,
            self.filter_person_shown,
            self.filter_required_meta,
            {
                let mut m: Vec<String> = self.filter_missing_fields.iter().map(|c| format!("{c:?}")).collect();
                m.sort();
                m
            },
            self.quick_filter,
            self.search_input.value.trim(),
            self.photos.len()
        );
        let stale = self
            .face_ws
            .scope_checked_at
            .is_none_or(|t| t.elapsed() > Duration::from_secs(2));
        if sig == self.face_ws.scope_signature && !stale {
            return;
        }
        self.face_ws.scope_signature = sig;
        self.face_ws.scope_checked_at = Some(Instant::now());
        let face_filter = self.filter_face_cluster.take();
        let active = self.has_active_filters();
        let scope = grid::review_scope(
            active,
            self.visible_indices()
                .into_iter()
                .filter_map(|i| self.photos.get(i).map(|p| p.file_name.clone())),
        );
        self.filter_face_cluster = face_filter;
        self.face_ws.scope_active = scope.is_some();
        if let Some(session) = self.jersey_review_session_mut() {
            session.photo_scope = scope.clone();
        }
        self.faces_core.review.set_review_photo_scope(scope);
        self.face_ws.scope_generation = self.face_ws.scope_generation.wrapping_add(1);
    }

    /// The filter tabs and search of the old overview, kept as Rust extras.
    fn face_group_included(&self, g: &crate::faces::FaceCluster, query: &str) -> bool {
        let tab = match self.expanded_face_filter {
            FaceGroupFilter::All => !g.ignored,
            FaceGroupFilter::Named => !g.ignored && g.name.is_some(),
            FaceGroupFilter::Unnamed => !g.ignored && g.name.is_none(),
            FaceGroupFilter::Singletons => !g.ignored && g.face_ids.len() == 1,
            FaceGroupFilter::Hidden => g.ignored,
        };
        tab && (query.is_empty() || g.name.as_deref().unwrap_or("unnamed").to_lowercase().contains(query))
    }

    fn refresh_face_cards(&mut self) {
        let query = self.expanded_face_search.value.trim().to_lowercase();
        let new_group = self
            .face_ws
            .review_target
            .as_ref()
            .and_then(|t| t.new_group())
            .map(|(n, _)| n.to_string());
        let key = (
            self.face_db.data_revision,
            self.face_db.user_edit_revision,
            self.face_min_quality.to_bits(),
            self.face_ws.sort_mode,
            self.expanded_face_filter,
            query.clone(),
            new_group.clone(),
            self.sports.ui.numbers_revision,
        );
        if self.face_ws.cards_key.as_ref() == Some(&key) {
            return;
        }
        let data_changed = self
            .face_ws
            .cards_key
            .as_ref()
            .is_none_or(|k| k.0 != key.0 || k.1 != key.1);
        let review = &self.faces_core.review;
        let mut cards = grid::build_cards(
            &self.face_db,
            |d| review.is_visible(d),
            self.face_ws.sort_mode,
            |g| self.face_group_included(g, &query),
            new_group.as_deref(),
        );
        for card in &mut cards {
            if let Some(g) = card.id.group() {
                card.numbers = self.number_tiles_for(g);
            }
        }
        self.face_ws.cards = Rc::new(cards);
        self.face_ws.cards_key = Some(key);
        // Selection and focus follow the faces that still exist.
        let db = &self.face_db;
        self.selected_face_detections.retain(|f| db.detection(*f).is_some());
        if self.face_ws.focused_face.is_some_and(|f| db.detection(f).is_none()) {
            self.face_ws.focused_face = None;
        }
        // A reveal asked for just before this update runs again (`lastRevealRequest`).
        if data_changed
            && let Some((_, at)) = self.face_ws.reveal
            && at.elapsed() < REVEAL_RERUN
        {
            self.face_ws.reveal_pending = true;
        }
    }

    fn refresh_face_layout(&mut self, window: &mut Window) {
        let measured = f32::from(self.face_ws.grid_scroll.bounds().size.width);
        let width = if measured > 0.0 {
            measured
        } else {
            // First frame: a guess from the window, then the real width next frame.
            window.request_animation_frame();
            (f32::from(window.viewport_size().width) - self.face_ws.queue.current_width() - 40.0).max(340.0)
        };
        if (width - self.face_ws.grid_width).abs() > 0.5 {
            self.face_ws.grid_width = width;
        }
        let expanded_hash = self
            .face_ws
            .expanded
            .iter()
            .fold(self.face_ws.expanded.len() as u64, |h, g| h ^ (g.0.as_u128() as u64));
        let cards_ptr = Rc::as_ptr(&self.face_ws.cards) as usize;
        let key = (
            cards_ptr,
            self.face_ws.grid_width.to_bits(),
            expanded_hash,
            self.face_ws.expanded.len() as u64,
        );
        if self.face_ws.layout_key == Some(key) {
            return;
        }
        let layout = grid::waterfall(self.face_ws.grid_width, &self.face_ws.cards, &self.face_ws.expanded);
        self.face_ws.layout = Rc::new(layout);
        self.face_ws.layout_key = Some(key);
    }

    /// The folder's shirt numbers by face and photo, for the review queue's player answers
    /// (`jerseyClaimIndex()`): built once per edit and team change rather than once per
    /// question, and only when the folder has jersey data.
    fn refresh_face_jersey_index(&mut self) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.face_db.data_revision.hash(&mut h);
        self.face_db.user_edit_revision.hash(&mut h);
        self.sports.ui.queue_key_value().hash(&mut h);
        if let Some(roster) = self.sports.match_roster.as_ref() {
            roster.effective_mode().hash(&mut h);
            for team in [roster.home_team_snapshot.as_ref(), roster.away_team_snapshot.as_ref()].into_iter().flatten() {
                team.id.hash(&mut h);
                for m in &team.members {
                    (&m.number, &m.name, &m.known_person_id).hash(&mut h);
                }
            }
        }
        let key = h.finish();
        if self.face_ws.jersey_index_key == Some(key) {
            return;
        }
        self.face_ws.jersey_index_key = Some(key);
        self.face_ws.items_key = None;
        let index = self.jersey_review_session().filter(|s| s.data.has_jersey_data()).map(|session| {
            let roster = self.sports.match_roster.as_ref();
            let names = |n: u32, side: Option<crate::match_roster::TeamSide>, name: Option<&str>| {
                crate::face_review_jersey::jersey_player_names(n, side, name, roster, &|m| session.display_name(m))
            };
            crate::face_review_jersey::JerseyClaimIndex::new(&session.data, &names)
        });
        self.faces_core.review.jersey_index = index.filter(|i| !i.is_empty()).map(std::sync::Arc::new);
    }

    fn refresh_face_review_items(&mut self) {
        let review = &self.faces_core.review;
        let key = (
            self.face_db.data_revision,
            self.face_db.user_edit_revision,
            review.display_quality_threshold.to_bits(),
            review_fingerprint(review),
            self.face_ws.scope_generation,
        );
        if self.face_ws.items_key == Some(key) {
            return;
        }
        let all = review.all_items(&self.face_db);
        self.face_ws.all_items_count = all.len();
        let items = if self.face_ws.scope_active {
            review.items(&self.face_db)
        } else {
            all
        };
        let ids: HashSet<String> = items.iter().map(|i| i.id()).collect();
        self.face_ws.deferred_ids.retain(|id| ids.contains(id));
        let items = grid::ordered_with_deferred(items, &self.face_ws.deferred_ids, |i| i.id());
        self.face_ws.items = Rc::new(items);
        self.face_ws.items_key = Some(key);
    }

    /// Keeps the queue focus on an existing question and the grid marking and clean feed in
    /// step with it (`onChange(of: items)`, `onChange(of: targetGroupID)`).
    fn sync_face_queue_focus(&mut self) {
        let ids = self.face_ws.item_ids();
        if self.face_ws.queue_focus.as_ref().is_none_or(|f| !ids.contains(f)) {
            let next = grid::focus_after_rebuild(&self.face_ws.shown_ids, &ids, self.face_ws.queue_focus.as_deref());
            if next != self.face_ws.queue_focus {
                self.set_face_queue_focus(next);
            }
        }
        if self.face_ws.shown_ids != ids {
            self.face_ws.shown_ids = ids;
        }
        let scanning = self.is_scanning_faces && self.face_scan_dir == self.current_dir;
        let has_last = self.faces_core.review.last_step(&self.face_db, scanning).is_some();
        // The Sports lens shows the jersey queue instead.
        let visible = self.face_ws.queue_has_content(has_last) && !self.sports_lens_active();
        if visible {
            self.face_ws.queue_was_visible = true;
        } else if self.face_ws.queue_was_visible {
            self.face_queue_did_close();
        }
        if visible && !(self.face_ws.queue.collapsed && !self.face_ws.items.is_empty()) {
            let wanted = self.face_ws.focused_item().map(|item| ReviewTarget::Group {
                id: item.target_group_id(),
                note: Some(crate::face_review_text::target_note(item)),
            });
            // Targets other than a group come from the jersey queue; leave those alone.
            if matches!(self.face_ws.review_target, None | Some(ReviewTarget::Group { .. }))
                && self.face_ws.review_target != wanted
            {
                self.face_ws.review_target = wanted;
            }
            let path = self.face_ws.focused_item().and_then(|item| {
                let face = self.faces_core.review.focus_face_id(&self.face_db, item)?;
                let d = self.face_db.detection(face)?;
                Some(self.current_dir.as_ref()?.join(&d.photo_name))
            });
            match path {
                Some(p) => self.set_review_preview(p, FACE_REVIEW_OWNER),
                None => self.clear_review_preview(FACE_REVIEW_OWNER),
            }
        } else if !self.sports_lens_active() && matches!(self.face_ws.review_target, Some(ReviewTarget::Group { .. })) {
            self.face_ws.review_target = None;
            self.clear_review_preview(FACE_REVIEW_OWNER);
        } else {
            self.clear_review_preview(FACE_REVIEW_OWNER);
        }
    }

    /// Moves the queue focus (`focusedID`): closes another item's name field and, unless the
    /// grid has the keyboard, scrolls the grid to the group the answer points to.
    pub(super) fn set_face_queue_focus(&mut self, id: Option<String>) {
        if self.face_ws.queue_focus == id {
            return;
        }
        self.face_ws.queue_focus = id.clone();
        if self.face_ws.queue_naming.is_some() && self.face_ws.queue_naming != id {
            self.cancel_face_queue_naming();
        }
        if let Some(index) = id
            .as_ref()
            .and_then(|id| self.face_ws.items.iter().position(|i| &i.id() == id))
        {
            self.face_ws.queue.keep_row_in_view(index);
        }
        if self.face_ws.keyboard_area != FaceKeyboardArea::Faces {
            self.reveal_focused_review_group();
        }
    }

    pub(super) fn reveal_focused_review_group(&mut self) {
        if let Some(target) = self.face_ws.focused_item().map(|i| i.target_group_id()) {
            self.reveal_review_group(target);
        }
    }

    /// Scrolls the grid to `group` unless it is in view (a queue's `revealGroup`).
    pub(super) fn reveal_review_group(&mut self, group: GroupId) {
        self.face_ws.reveal = Some((group, Instant::now()));
        self.face_ws.reveal_pending = true;
    }

    fn run_face_grid_scroll_requests(&mut self, window: &mut Window) {
        let view = self.face_ws.grid_scroll.bounds();
        let view_h = f32::from(view.size.height);
        if view_h <= 0.0 {
            if self.face_ws.reveal_pending || self.face_ws.scroll_to_group.is_some() || self.face_ws.reveal_focused_tile
            {
                window.request_animation_frame();
            }
            return;
        }
        let top = -f32::from(self.face_ws.grid_scroll.offset().y);
        let content_h = self.face_ws.layout.content_height;
        let mut target: Option<f32> = None;
        if self.face_ws.reveal_pending {
            self.face_ws.reveal_pending = false;
            if let Some((group, _)) = self.face_ws.reveal
                && let Some(i) = grid::card_index_for_group(&self.face_ws.cards, &self.face_db, group)
                && let Some(rect) = self.face_ws.layout.rects.get(i)
            {
                target = grid::reveal_scroll_target(*rect, top, view_h, content_h);
            }
        }
        if let Some(group) = self.face_ws.scroll_to_group.take()
            && let Some(i) = grid::card_index_for_group(&self.face_ws.cards, &self.face_db, group)
            && let Some(rect) = self.face_ws.layout.rects.get(i).copied()
        {
            target = Some(grid::center_scroll_target(rect, view_h, content_h));
            if let Some(first) = self.face_ws.cards[i].faces.first().copied() {
                self.select_single_face(first);
            }
        }
        if self.face_ws.reveal_focused_tile {
            self.face_ws.reveal_focused_tile = false;
            if let Some(rect) = self.face_ws.focused_face.and_then(|f| self.face_tile_rect(f)) {
                target = grid::reveal_scroll_target(rect, top, view_h, content_h);
            }
        }
        if let Some(t) = target {
            self.face_ws.grid_scroll.set_offset(point(px(0.0), px(-t)));
            self.face_ws.last_grid_offset = -t;
        }
    }

    /// A tile's frame in grid content coordinates.
    pub(super) fn face_tile_rect(&self, face: FaceId) -> Option<grid::CardRect> {
        let i = grid::card_index_for_face(&self.face_ws.cards, face)?;
        let card = &self.face_ws.cards[i];
        let rect = self.face_ws.layout.rects.get(i)?;
        let index = card
            .displayed_faces(&self.face_ws.expanded)
            .iter()
            .position(|f| *f == face)?;
        let (x, y) = grid::tile_origin(index, rect.w);
        Some(grid::CardRect {
            x: rect.x + x,
            y: rect.y + y,
            w: grid::FACE_TILE,
            h: grid::FACE_TILE,
        })
    }

    // ── Loading ─────────────────────────────────────────────────────────────────────────────

    /// Faces the grid and the queue draw now, for loading their thumbnails.
    fn faces_on_screen(&self) -> Vec<FaceId> {
        let view_h = f32::from(self.face_ws.grid_scroll.bounds().size.height).max(900.0);
        let top = -f32::from(self.face_ws.grid_scroll.offset().y) - 300.0;
        let bottom = top + view_h + 600.0;
        let mut faces: Vec<FaceId> = Vec::new();
        for (card, rect) in self.face_ws.cards.iter().zip(self.face_ws.layout.rects.iter()) {
            if !rect.intersects_rows(top, bottom) {
                continue;
            }
            let shown = card.displayed_faces(&self.face_ws.expanded);
            let cols = grid::tile_columns(rect.w);
            for (i, f) in shown.iter().enumerate() {
                let y = rect.y + grid::CARD_HEADER + (i / cols) as f32 * (grid::FACE_TILE + grid::FACE_SPACING);
                if y + grid::FACE_TILE >= top && y <= bottom {
                    faces.push(*f);
                }
            }
        }
        if let Some(group) = self
            .face_ws
            .review_target
            .as_ref()
            .and_then(|t| t.new_group())
            .map(|(_, f)| f)
        {
            faces.push(group);
        }
        // The queue's crops: the subject and the strips of the first questions.
        for item in self.face_ws.items.iter().take(40) {
            faces.extend(self.review_item_faces(item));
        }
        faces
    }

    fn load_visible_face_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.face_ws.thumbs_in_flight {
            return;
        }
        let Some(dir) = self.current_dir.clone() else { return };
        let wanted: Vec<FaceId> = self
            .faces_on_screen()
            .into_iter()
            .filter(|f| {
                !self.face_ws.thumbs.contains(f)
                    && !self.face_ws.thumbs.failed.contains(f)
                    && !self.face_detection_avatars.contains_key(f)
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .take(THUMB_BATCH)
            .collect();
        for f in self.faces_on_screen() {
            if self.face_ws.thumbs.contains(&f) {
                self.face_ws.thumbs.touch(&f);
            }
        }
        if wanted.is_empty() {
            return;
        }
        let jobs: Vec<(FaceId, String, crate::faces::FaceBox)> = wanted
            .iter()
            .filter_map(|f| self.face_db.detection(*f).map(|d| (*f, d.photo_name.clone(), d.bbox)))
            .collect();
        self.face_ws.thumbs_in_flight = true;
        let decoder = self.decoder.clone();
        let folder = dir.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { decode_face_thumbs(&folder, jobs, decoder.as_ref()) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.face_ws.thumbs_in_flight = false;
                if app.current_dir.as_ref() != Some(&dir) {
                    for (_, image) in loaded.into_iter() {
                        if let Some(image) = image {
                            cx.drop_image(image, None);
                        }
                    }
                    return;
                }
                let mut evicted = Vec::new();
                for (face, image) in loaded {
                    match image {
                        Some(image) => evicted.extend(app.face_ws.thumbs.insert(face, image)),
                        None => {
                            app.face_ws.thumbs.failed.insert(face);
                        }
                    }
                }
                for image in evicted {
                    cx.drop_image(image, None);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The face's thumbnail: the scan's stored crop, else one cut from the photo.
    pub(super) fn face_thumb(&self, face: FaceId) -> Option<Arc<RenderImage>> {
        self.face_ws
            .thumbs
            .get(&face)
            .cloned()
            .or_else(|| self.face_detection_avatars.get(&face).cloned())
    }

    /// Photos the hover preview, the active review card and the clean feed need.
    fn load_face_workspace_photos(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else { return };
        let mut wanted: Vec<String> = Vec::new();
        if let Some(h) = &self.face_ws.hover
            && let Some(d) = self.face_db.detection(h.face)
        {
            wanted.push(d.photo_name.clone());
        }
        if let Some(face) = self.face_ws.queue_hover.as_ref().and_then(|h| h.target.photo_face())
            && let Some(d) = self.face_db.detection(face)
        {
            wanted.push(d.photo_name.clone());
        }
        if let Some(item) = self.face_ws.focused_item()
            && let Some(face) = self.faces_core.review.focus_face_id(&self.face_db, item)
            && let Some(d) = self.face_db.detection(face)
        {
            wanted.push(d.photo_name.clone());
        }
        wanted.extend(self.jersey_wanted_photo());
        // Known People pictures for the focused question.
        let people: Vec<FaceId> = self
            .face_ws
            .focused_item()
            .map(|item| self.review_item_people(item))
            .unwrap_or_default()
            .into_iter()
            .filter(|p| {
                !self.face_ws.person_thumbs.contains(p)
                    && !self.face_ws.person_thumbs.loading.contains(p)
                    && !self.face_ws.person_thumbs.failed.contains(p)
            })
            .collect();
        for person in people {
            let Some(path) = self.known_people.person_thumbnail_path(person) else {
                self.face_ws.person_thumbs.failed.insert(person);
                continue;
            };
            self.face_ws.person_thumbs.loading.insert(person);
            cx.spawn(async move |this, cx| {
                let image = cx
                    .background_executor()
                    .spawn(async move { std::fs::read(&path).ok().and_then(|b| jpeg_to_render_image(&b)) })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.face_ws.person_thumbs.loading.remove(&person);
                    match image {
                        Some(image) => {
                            for old in app.face_ws.person_thumbs.insert(person, image) {
                                cx.drop_image(old, None);
                            }
                        }
                        None => {
                            app.face_ws.person_thumbs.failed.insert(person);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        for name in wanted {
            if self.face_ws.photos.contains(&name) {
                self.face_ws.photos.touch(&name);
                continue;
            }
            if self.face_ws.photos.loading.contains(&name) || self.face_ws.photos.failed.contains(&name) {
                continue;
            }
            self.face_ws.photos.loading.insert(name.clone());
            let decoder = self.decoder.clone();
            let path = dir.join(&name);
            let folder = dir.clone();
            cx.spawn(async move |this, cx| {
                let preview = cx
                    .background_executor()
                    .spawn(async move {
                        let img = decoder.load_preview_dynamic(&path, PHOTO_PREVIEW_EDGE).ok()?;
                        let (w, h, bgra) = crate::decoder::dynamic_to_bgra8(&img);
                        let image = bgra8_to_render_image(w, h, bgra)?;
                        Some(PhotoPreview {
                            image: Arc::new(image),
                            width: w,
                            height: h,
                        })
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.face_ws.photos.loading.remove(&name);
                    if app.current_dir.as_ref() != Some(&folder) {
                        if let Some(p) = preview {
                            cx.drop_image(p.image, None);
                        }
                        return;
                    }
                    match preview {
                        Some(p) => {
                            for old in app.face_ws.photos.insert(name, p) {
                                cx.drop_image(old.image, None);
                            }
                        }
                        None => {
                            app.face_ws.photos.failed.insert(name);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn face_photo_preview(&self, face: FaceId) -> Option<PhotoPreview> {
        let d = self.face_db.detection(face)?;
        self.face_ws.photos.get(&d.photo_name).cloned()
    }

    // ── Clean feed (F17) ────────────────────────────────────────────────────────────────────

    /// Shows a review queue's photo on the clean feed instead of the selection
    /// (`CleanFeedController.setReviewPreview`).
    pub(crate) fn set_review_preview(&mut self, path: PathBuf, owner: &'static str) {
        if self.face_ws.review_preview.as_ref() != Some(&(path.clone(), owner)) {
            self.face_ws.review_preview = Some((path, owner));
        }
    }

    /// Clears the review preview if `owner` set it.
    pub(crate) fn clear_review_preview(&mut self, owner: &'static str) {
        if self.face_ws.review_preview.as_ref().is_some_and(|(_, o)| *o == owner) {
            self.face_ws.review_preview = None;
        }
    }

    /// The review preview's path and the best image this app has for it.
    pub(crate) fn review_preview_image(&self) -> Option<(PathBuf, Option<Arc<RenderImage>>)> {
        let (path, _) = self.face_ws.review_preview.as_ref()?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let image = self
            .preview_cache
            .get(path)
            .map(|(_, _, arc)| arc.clone())
            .or_else(|| self.face_ws.photos.get(&name).map(|p| p.image.clone()))
            .or_else(|| self.thumbnails.get(path).map(|t| t.image.clone()));
        Some((path.clone(), image))
    }

    // ── Hover (F15) ─────────────────────────────────────────────────────────────────────────

    pub(super) fn face_tile_hovered(
        &mut self,
        face: FaceId,
        hovered: bool,
        anchor: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            if let Some(h) = &self.face_ws.hover
                && h.face == face
            {
                if h.open {
                    self.face_ws.hover_closed_at = Some(Instant::now());
                }
                self.face_ws.hover = None;
                cx.notify();
            }
            return;
        }
        if self.active_input.is_some() || self.face_ws.menu.is_some() {
            return;
        }
        let handover = self.face_ws.hover.as_ref().is_some_and(|h| h.open)
            || self
                .face_ws
                .hover_closed_at
                .is_some_and(|t| t.elapsed() < HOVER_HANDOVER);
        self.face_ws.hover_generation += 1;
        let generation = self.face_ws.hover_generation;
        self.face_ws.hover = Some(FaceHover {
            face,
            anchor,
            open: handover,
            generation,
        });
        if handover {
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_DELAY).await;
            let _ = this.update(cx, |app, cx| {
                if let Some(h) = &mut app.face_ws.hover
                    && h.generation == generation
                {
                    h.open = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The pointer entered or left a picture in a review card: its preview opens after a short
    /// pause, or straight away when moving on from another preview (`HoverPreviewController`).
    pub(super) fn queue_preview_hovered(&mut self, target: QueuePreview, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if let Some(h) = &self.face_ws.queue_hover
                && h.target == target
            {
                if h.open {
                    self.face_ws.hover_closed_at = Some(Instant::now());
                }
                self.face_ws.queue_hover = None;
                cx.notify();
            }
            return;
        }
        let handover = self.face_ws.queue_hover.as_ref().is_some_and(|h| h.open)
            || self.face_ws.hover.as_ref().is_some_and(|h| h.open)
            || self
                .face_ws
                .hover_closed_at
                .is_some_and(|t| t.elapsed() < HOVER_HANDOVER);
        self.face_ws.hover_generation += 1;
        let generation = self.face_ws.hover_generation;
        self.face_ws.queue_hover = Some(QueueHover { target, open: handover, generation });
        if handover {
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_DELAY).await;
            let _ = this.update(cx, |app, cx| {
                if let Some(h) = &mut app.face_ws.queue_hover
                    && h.generation == generation
                {
                    h.open = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A click, key or scroll: the preview closes, and the next one waits for the pause again
    /// (`HoverPreviewController.dismiss`). True when one was pending or open.
    pub(super) fn dismiss_queue_preview(&mut self) -> bool {
        self.face_ws.hover_closed_at = None;
        self.face_ws.queue_hover.take().is_some()
    }

    /// The open review card preview, if any.
    pub(super) fn open_queue_preview(&self) -> Option<QueuePreview> {
        self.face_ws.queue_hover.as_ref().filter(|h| h.open).map(|h| h.target)
    }

    // ── Selection ───────────────────────────────────────────────────────────────────────────

    pub(super) fn select_single_face(&mut self, face: FaceId) {
        self.selected_face_detections.clear();
        self.selected_face_detections.insert(face);
        self.face_ws.focused_face = Some(face);
        self.face_ws.anchor_face = Some(face);
    }

    /// Click, ⌘-click (toggle) and ⇧-click (range from the anchor) on a tile.
    pub(super) fn click_face_tile(&mut self, face: FaceId, toggle: bool, extend: bool) {
        self.face_ws.keyboard_area = FaceKeyboardArea::Faces;
        self.face_ws.hover = None;
        if extend {
            let tiles: Vec<FaceId> = grid::all_visible_tiles(&self.face_ws.cards, &self.face_ws.expanded)
                .into_iter()
                .map(|(f, _)| f)
                .collect();
            if let Some(range) = grid::extend_selection(&tiles, self.face_ws.anchor_face, face) {
                self.selected_face_detections = range.into_iter().collect();
                self.face_ws.focused_face = Some(face);
                return;
            }
        }
        if toggle {
            if !self.selected_face_detections.remove(&face) {
                self.selected_face_detections.insert(face);
            }
            self.face_ws.focused_face = Some(face);
            self.face_ws.anchor_face = Some(face);
            return;
        }
        self.select_single_face(face);
    }

    /// Arrow keys over the tile list (`FaceGroupCollectionController.navigate`).
    pub(super) fn navigate_face_grid(&mut self, direction: grid::NavDirection, extend: bool) {
        let tiles: Vec<FaceId> = grid::all_visible_tiles(&self.face_ws.cards, &self.face_ws.expanded)
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        let current = self
            .face_ws
            .focused_face
            .or_else(|| grid::preview_target(&self.selected_face_detections, None));
        let Some(next) = grid::navigate(&tiles, current, direction) else {
            return;
        };
        if extend {
            let anchor = self.face_ws.anchor_face.or(current);
            if let Some(range) = grid::extend_selection(&tiles, anchor, next) {
                self.selected_face_detections = range.into_iter().collect();
                self.face_ws.anchor_face = anchor;
            }
            self.face_ws.focused_face = Some(next);
        } else {
            self.select_single_face(next);
        }
        self.face_ws.reveal_focused_tile = true;
    }

    /// The face the strip and Space act on (`previewTargetFaceID`).
    pub(super) fn face_preview_target(&self) -> Option<FaceId> {
        grid::preview_target(&self.selected_face_detections, self.face_ws.focused_face)
    }

    /// The group a face belongs to, or `None` for one shown in Unmatched.
    pub(super) fn face_card_group(&self, face: FaceId) -> Option<GroupId> {
        let i = grid::card_index_for_face(&self.face_ws.cards, face)?;
        self.face_ws.cards[i].id.group()
    }

    // ── Naming ──────────────────────────────────────────────────────────────────────────────

    /// Opens a group card's name editor (Return, Rename, "…and Name").
    pub(super) fn begin_face_group_rename(&mut self, group: GroupId) {
        let name = self
            .face_db
            .cluster(group)
            .and_then(|c| c.name.clone())
            .unwrap_or_default();
        self.face_rename_buf.set_value(name);
        self.face_rename_buf.select_all();
        self.name_field_reset();
        self.face_ws.hover = None;
        self.active_input = Some(InputFieldId::RenameFaceCluster(group));
    }

    pub(super) fn name_field_reset(&mut self) {
        self.face_ws.name_field = NameFieldUi::default();
    }

    /// The suggestions under a name field (`FaceGroupNameTextField.refreshSuggestions`):
    /// prioritized slots with their codes, then names given to other groups (dimmed), then
    /// Person Shown, Person Names, Known People and the folder's group names.
    pub(super) fn face_name_suggestions(
        &self,
        text: &str,
        excluding: Option<GroupId>,
    ) -> (Vec<NameSuggestion>, Option<usize>) {
        let prioritized: Vec<grid::PrioritizedName> = self
            .prioritized_folder_slots()
            .into_iter()
            .map(|s| grid::PrioritizedName {
                badge: Some(s.slot_badge()),
                codes: s.shortcut_codes.clone(),
                name: s.name,
            })
            .collect();
        let dimmed: HashSet<String> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| Some(c.id) != excluding)
            .filter_map(|c| c.name.as_deref())
            .map(normalize_person_key)
            .collect();
        let mut other: Vec<String> = self.folder_autocomplete_lists().1;
        other.extend(self.structured_person_shown.flatten().into_iter().map(|e| e.name));
        other.extend(self.known_people.people.iter().map(|p| p.name.clone()));
        other.extend(self.face_db.clusters.iter().filter_map(|c| c.name.clone()));
        let (rows, default_highlight) = grid::name_suggestions(text, &prioritized, &other, &dimmed, 14);
        let highlight = match &self.face_ws.name_field.highlight {
            Some((t, h)) if t == text => *h,
            _ => default_highlight,
        };
        (rows, highlight.filter(|h| *h < 14))
    }

    /// Whether the suggestion list shows for this text.
    pub(super) fn name_suggestions_visible(&self, text: &str) -> bool {
        self.face_ws.name_field.dismissed_for.as_deref() != Some(text)
    }

    /// Names a group from its card editor: a picked suggestion or the typed text; empty unnames
    /// it (`nameGroup`). Codes (`#7`) still resolve through the team sheets.
    pub(super) fn commit_face_group_name(
        &mut self,
        group: GroupId,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.name_field_reset();
        self.rename_cluster_with_team_lookup(group, name, window, cx);
        self.face_ws.keyboard_area = FaceKeyboardArea::Faces;
    }

    /// Bare 1–9 in the grid, or a strip click: name the focused unnamed group with slot `n`,
    /// then move on to the next unnamed group (`assignPrioritySlotToFocusedUnnamedGroup`).
    pub(super) fn assign_priority_slot(&mut self, one_based: usize, advance: bool, cx: &mut Context<Self>) -> bool {
        let slots = self.prioritized_folder_slots();
        if one_based == 0 || one_based > slots.len() {
            return false;
        }
        let Some(face) = self.face_preview_target() else {
            return false;
        };
        let Some(group) = self.face_card_group(face) else {
            return false;
        };
        if self
            .face_db
            .cluster(group)
            .and_then(|c| c.name.as_deref())
            .is_some_and(|n| !n.trim().is_empty())
        {
            return false;
        }
        let next = grid::next_unnamed_group(&self.face_ws.cards, group);
        let name = slots[one_based - 1].name.clone();
        self.name_face_group_quick(group, &name, cx);
        if advance && let Some(next) = next {
            self.face_ws.scroll_to_group = Some(next);
        }
        true
    }

    /// Names a group from the priority strip or a 1–9 key, remembering it for the strip's Undo.
    pub(super) fn name_face_group_quick(&mut self, group: GroupId, name: &str, cx: &mut Context<Self>) {
        if self.face_db.name_group(group, name, None) {
            self.save_face_db_logged();
        }
        self.face_ws.last_quick_naming = Some((group, name.to_string()));
        self.status_message = tr!("Named face group '%@'", name);
        cx.notify();
    }

    /// "Reset to Unnamed" and the strip's Undo (`resetGroupName`).
    pub(super) fn reset_face_group_name(&mut self, group: GroupId, cx: &mut Context<Self>) {
        if self.face_db.name_group(group, "", None) {
            self.save_face_db_logged();
        }
        if self
            .face_ws
            .last_quick_naming
            .as_ref()
            .is_some_and(|(g, _)| *g == group)
        {
            self.face_ws.last_quick_naming = None;
        }
        cx.notify();
    }

    // ── Group edits ─────────────────────────────────────────────────────────────────────────

    /// ⌘G / ⇧⌘G / New Group: a new group from the selected faces; optionally open its name
    /// editor (`createNewGroup`, `pendingNameEditGroupID`).
    pub(super) fn new_face_group_from(&mut self, faces: Vec<FaceId>, and_name: bool, cx: &mut Context<Self>) {
        if faces.is_empty() {
            return;
        }
        let Some(group) = self.face_db.create_new_group(&faces) else {
            return;
        };
        self.save_face_db_logged();
        self.selected_face_detections.clear();
        if and_name {
            self.face_ws.pending_name_edit = Some(group);
        }
        cx.notify();
    }

    pub(super) fn run_face_menu_action(&mut self, action: FaceMenuAction, window: &mut Window, cx: &mut Context<Self>) {
        self.face_ws.menu = None;
        match action {
            FaceMenuAction::PreviewPhoto(face) => self.open_face_photo(face, window, cx),
            FaceMenuAction::ConfirmMatches(faces) => self.confirm_face_matches(&faces, cx),
            FaceMenuAction::RejectFaces(faces, group) => {
                self.reject_faces_from_group(&faces, group, cx);
                self.selected_face_detections.retain(|f| !faces.contains(f));
            }
            FaceMenuAction::SetKeyArt(group, face) => {
                if self.face_db.set_representative_face(group, face) {
                    self.save_face_db_logged();
                    self.refresh_cluster_avatar(group, window, cx);
                }
            }
            FaceMenuAction::MoveToNewGroup { faces, and_name } => self.new_face_group_from(faces, and_name, cx),
            FaceMenuAction::SeparateGroups(faces) => {
                if !self.face_db.create_separate_groups(&faces).is_empty() {
                    self.save_face_db_logged();
                }
                self.selected_face_detections.clear();
            }
            FaceMenuAction::Ungroup(faces) => {
                if self.face_db.move_to_unmatched(&faces) {
                    self.save_face_db_logged();
                }
            }
            FaceMenuAction::DeleteFaces(faces) => {
                let n = self.face_db.delete_detections(&faces);
                self.selected_face_detections.retain(|f| !faces.contains(f));
                self.save_face_db_logged();
                self.status_message = tr!("Deleted %lld face detection(s)", n);
            }
            FaceMenuAction::SplitAllUnmatched => {
                if self.face_db.split_all_unmatched_into_groups() {
                    self.save_face_db_logged();
                }
            }
            FaceMenuAction::Rename(group) => self.begin_face_group_rename(group),
            FaceMenuAction::ResetName(group) => self.reset_face_group_name(group, cx),
            FaceMenuAction::ApplyName(group) => self.apply_single_cluster_to_metadata(group, cx),
            FaceMenuAction::AddToKnownPeople(group) => {
                self.save_cluster_to_known_people(group, cx);
            }
            FaceMenuAction::ToggleExcluded(group) => {
                let ignored = self.face_db.cluster(group).is_some_and(|c| c.ignored);
                self.face_db.set_ignored(group, !ignored);
                if !ignored && self.filter_face_cluster == Some(group) {
                    self.filter_face_cluster = None;
                }
                self.save_face_db_logged();
            }
            FaceMenuAction::UngroupAll(group) => {
                if self.face_db.ungroup_multiple(&[group]) {
                    self.save_face_db_logged();
                }
            }
            FaceMenuAction::DeleteGroupFaces(group) => {
                let faces = self
                    .face_db
                    .cluster(group)
                    .map(|c| c.face_ids.clone())
                    .unwrap_or_default();
                self.run_face_menu_action(FaceMenuAction::DeleteFaces(faces), window, cx);
            }
            FaceMenuAction::DeleteGroupAndPhotos(group) => self.confirm_delete_face_group_and_photos(group, window, cx),
            FaceMenuAction::FilterBrowser(group) => {
                self.filter_face_cluster = Some(group);
                self.mode = ViewMode::Browser;
                self.prune_selection_to_visible(window);
            }
            FaceMenuAction::Inspect(group) => self.open_expanded_face_view(Some(group), window, cx),
            FaceMenuAction::Sort(mode) => self.face_ws.sort_mode = mode,
            FaceMenuAction::RescanFaces => {
                self.face_db.scanned_photos.clear();
                self.scan_faces_in_folder(window, cx);
            }
            FaceMenuAction::ScanJerseys => self.add_jersey_numbers(false, window, cx),
            FaceMenuAction::ScanFacesAndJerseys { force_full } => self.add_jersey_numbers(force_full, window, cx),
            FaceMenuAction::DeleteAllFaceData => self.confirm_delete_all_face_data(window, cx),
            FaceMenuAction::MatchKnownPeople => {
                if self.match_folder_against_known_people(cx) == 0 {
                    self.status_message = tr!("No new matches found in Known People library").to_string();
                }
            }
            FaceMenuAction::OpenKnownPeople => self.open_known_people_window(cx),
            FaceMenuAction::ApplyAllNames => self.apply_named_faces_to_metadata(cx),
            FaceMenuAction::OpenTeams => self.toggle_teams_library(cx),
            FaceMenuAction::OpenBrowser => self.set_main_view_mode(ViewMode::Browser),
            FaceMenuAction::Jersey(action) => self.run_jersey_menu_action(action, window, cx),
        }
        cx.notify();
    }

    /// Space, double-click, "Preview Photo": the face's photo in the loupe.
    pub(super) fn open_face_photo(&mut self, face: FaceId, window: &mut Window, cx: &mut Context<Self>) {
        self.face_ws.hover = None;
        if let Some(name) = self.face_db.detection(face).map(|d| d.photo_name.clone()) {
            self.open_photo_by_filename_in_loupe(&name, window, cx);
        }
    }

    /// The toolbar's trash button and ⌫ in the grid: "Delete N Face(s)?".
    pub(super) fn confirm_delete_face_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_face_detections.is_empty() {
            return;
        }
        self.confirm_delete_selected_faces(window, cx);
    }

    /// "Delete Group & Photos": faces only, or the faces and their photos to the Trash.
    fn confirm_delete_face_group_and_photos(&mut self, group: GroupId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cluster) = self.face_db.cluster(group) else {
            return;
        };
        let face_count = cluster.face_ids.len();
        let photos: HashSet<String> = self.face_db.photos_for_cluster(group);
        let detail = tr!(
            "This will delete %lld face(s) across %lld photo(s). Moving photos to Trash cannot be undone from this app.\n\n%@",
            face_count,
            photos.len(),
            tr!("Photos with a linked voice memo move together in a named folder. To recover them, move the entire folder out of Finder’s Trash and open that folder in this app. Keep its contents together.")
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            tr!("Delete Group & Photos"),
            Some(&detail),
            &[
                gpui::PromptButton::new(tr!("Delete Faces Only")),
                gpui::PromptButton::new(tr!("Move Photos to Trash")),
                gpui::PromptButton::cancel(tr!("Cancel")),
            ],
            cx,
        );
        let folder = self.current_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.ok();
            let _ = this.update_in(cx, |app, window, cx| {
                if app.current_dir != folder || !matches!(choice, Some(0) | Some(1)) {
                    return;
                }
                let faces = app
                    .face_db
                    .cluster(group)
                    .map(|c| c.face_ids.clone())
                    .unwrap_or_default();
                app.face_db.delete_detections(&faces);
                app.selected_face_detections.retain(|f| !faces.contains(f));
                app.save_face_db_logged();
                if choice == Some(1) {
                    if app.is_scanning_faces && app.face_scan_dir == app.current_dir {
                        app.status_message = tr!("Photos can't be moved to the Trash while faces are scanned.").to_string();
                    } else {
                        let indices: BTreeSet<usize> = app
                            .photos
                            .iter()
                            .enumerate()
                            .filter(|(_, p)| photos.contains(&p.file_name))
                            .map(|(i, _)| i)
                            .collect();
                        if !indices.is_empty() {
                            let mode = app.mode;
                            app.selected_indices = indices.into_iter().collect();
                            app.primary_index = app.selected_indices.iter().next().copied();
                            app.trash_selection(window, cx);
                            app.mode = mode;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// More › Delete Face Data…: everything this folder's face data holds goes.
    fn confirm_delete_all_face_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_jerseys = self.folder_has_jersey_data();
        let (title, button) = if has_jerseys {
            (tr!("Delete All Face & Jersey Data?"), tr!("Delete Face & Jersey Data"))
        } else {
            (tr!("Delete All Face Data?"), tr!("Delete Face Data"))
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            title,
            Some(tr!(
                "This permanently removes all detected faces, group names, and jersey scans for this folder. The match setup is kept. Photos are not deleted."
            )),
            &[gpui::PromptButton::cancel(tr!("Cancel")), gpui::PromptButton::new(button)],
            cx,
        );
        let folder = self.current_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(1) {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                if app.current_dir != folder {
                    return;
                }
                if (app.is_scanning_faces && app.face_scan_dir == app.current_dir) || app.jersey_scanning_here() {
                    app.status_message = tr!("Face data can't be deleted while the folder is being scanned.").to_string();
                    cx.notify();
                    return;
                }
                if !app.delete_folder_face_data(cx) {
                    cx.notify();
                    return;
                }
                app.status_message = tr!("Deleted this folder's face data").to_string();
                cx.notify();
            });
        })
        .detach();
    }

    // ── Review queue actions ────────────────────────────────────────────────────────────────

    /// Answers a question and moves on to the one now at its place (`decide`).
    pub(super) fn decide_face_review(
        &mut self,
        item: &FaceReviewItem,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut crate::face_review::FaceReview, &FaceReviewItem),
    ) {
        let before = self.face_ws.item_ids();
        let decided = item.id();
        self.with_face_review(cx, |r| action(r, item));
        self.face_ws.items_key = None;
        self.refresh_face_cards();
        self.refresh_face_review_items();
        let after = self.face_ws.item_ids();
        let next = grid::focus_after_decision(&before, &decided, &after);
        self.face_ws.queue_focus = None;
        self.set_face_queue_focus(next);
        self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
        self.reveal_focused_review_group();
        cx.notify();
    }

    /// L: puts the question at the end of the queue and moves on to the one that takes its
    /// place (`decideLater`).
    pub(super) fn decide_face_review_later(&mut self, item: &FaceReviewItem, cx: &mut Context<Self>) {
        let id = item.id();
        let before = self.face_ws.item_ids();
        let Some(index) = before.iter().position(|i| *i == id) else { return };
        if before.len() < 2 {
            return;
        }
        self.face_ws.deferred_ids.retain(|d| *d != id);
        self.face_ws.deferred_ids.push(id);
        self.face_ws.items_key = None;
        self.refresh_face_review_items();
        let after = self.face_ws.item_ids();
        let next = after.get(index.min(after.len().saturating_sub(1))).cloned();
        self.face_ws.shown_ids = after;
        self.face_ws.queue_focus = None;
        self.set_face_queue_focus(next);
        self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
        cx.notify();
    }

    /// ⌫: a face becomes a new person; a group keeps its own way.
    pub(super) fn decline_review_item(&mut self, item: &FaceReviewItem, cx: &mut Context<Self>) {
        if item.is_about_one_face() {
            self.decide_face_review(item, cx, |r, i| r.new_person(i));
        } else {
            self.decide_face_review(item, cx, |r, i| r.reject(i));
        }
    }

    pub(super) fn undo_face_review(&mut self, cx: &mut Context<Self>) {
        self.undo_face_review_step(cx);
        self.face_ws.items_key = None;
        self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
        self.refresh_face_cards();
        self.refresh_face_review_items();
        self.reveal_focused_review_group();
        cx.notify();
    }

    /// E: answer with a typed name.
    pub(super) fn start_face_queue_naming(&mut self, item: &FaceReviewItem) {
        if self.faces_core.review.naming(&self.face_db, item).is_none() {
            return;
        }
        let id = item.id();
        self.set_face_queue_focus(Some(id.clone()));
        self.face_ws.queue_naming = Some(id);
        self.face_ws.queue_name_buf.clear();
        self.name_field_reset();
        self.active_input = Some(InputFieldId::FaceReviewName);
    }

    pub(super) fn cancel_face_queue_naming(&mut self) {
        self.face_ws.queue_naming = None;
        self.name_field_reset();
        if self.active_input == Some(InputFieldId::FaceReviewName) {
            self.active_input = None;
        }
    }

    /// The queue's name field answered: an empty name cancels.
    pub(super) fn commit_face_queue_name(&mut self, name: &str, cx: &mut Context<Self>) {
        let item_id = self.face_ws.queue_naming.clone();
        self.cancel_face_queue_naming();
        let name = name.trim().to_string();
        self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
        if name.is_empty() {
            cx.notify();
            return;
        }
        let Some(item) = item_id.and_then(|id| self.face_ws.items.iter().find(|i| i.id() == id).cloned()) else {
            return;
        };
        self.decide_face_review(&item, cx, |r, i| r.name_item(i, &name));
    }

    /// The faces a question shows (`subjectFaceIDs` and the comparison strips).
    pub(super) fn review_item_faces(&self, item: &FaceReviewItem) -> Vec<FaceId> {
        let mut faces = self.review_subject_faces(item);
        for (_, strip) in self.review_comparisons(item) {
            faces.extend(strip);
        }
        faces
    }

    pub(super) fn review_sample_faces(&self, group: GroupId, excluding: Option<FaceId>, limit: usize) -> Vec<FaceId> {
        let Some(cluster) = self.face_db.cluster(group) else {
            return Vec::new();
        };
        let review = &self.faces_core.review;
        let mut faces: Vec<&crate::faces::FaceDetection> = cluster
            .face_ids
            .iter()
            .filter(|f| Some(**f) != excluding)
            .filter_map(|f| self.face_db.detection(*f))
            .filter(|d| review.is_visible(d))
            .collect();
        faces.sort_by(|a, b| b.quality_score.total_cmp(&a.quality_score));
        faces.into_iter().take(limit).map(|d| d.id).collect()
    }

    /// Faces on the left: the one in question, or a group's best faces starting with the one
    /// the photo shows.
    pub(super) fn review_subject_faces(&self, item: &FaceReviewItem) -> Vec<FaceId> {
        if let FaceReviewKind::UncertainFace { face_id, .. } = &item.kind {
            return vec![*face_id];
        }
        let focus = self.faces_core.review.focus_face_id(&self.face_db, item);
        let mut faces: Vec<FaceId> = focus.into_iter().collect();
        faces.extend(self.review_sample_faces(item.group_id(), focus, 3));
        faces
    }

    /// Who the subject is compared with: label and faces.
    pub(super) fn review_comparisons(&self, item: &FaceReviewItem) -> Vec<(String, Vec<FaceId>)> {
        use crate::face_doubt::FaceMatchDoubt;
        use crate::face_review_text as text;
        let name_of = |g: GroupId| self.face_db.cluster(g).and_then(|c| c.name.clone());
        match &item.kind {
            FaceReviewKind::AutoNamed { .. } => Vec::new(),
            FaceReviewKind::KnownPerson(s) => match s.target_group_id {
                Some(target) => {
                    let label = text::in_this_folder(&name_of(target).unwrap_or_else(|| tr!("this unnamed group").into()));
                    vec![(label, self.review_sample_faces(target, None, 4))]
                }
                None => Vec::new(),
            },
            FaceReviewKind::PossibleMerge { other_group_id, .. } => {
                vec![(
                    text::strip_label(&name_of, *other_group_id),
                    self.review_sample_faces(*other_group_id, None, 4),
                )]
            }
            FaceReviewKind::UncertainFace {
                face_id,
                group_id,
                doubt,
            } => match doubt {
                FaceMatchDoubt::WeakResemblance => {
                    vec![(
                        text::strip_label(&name_of, *group_id),
                        self.review_sample_faces(*group_id, Some(*face_id), 4),
                    )]
                }
                FaceMatchDoubt::CloserTo { name, group_id: other } => vec![
                    (
                        text::strip_label(&name_of, *group_id),
                        self.review_sample_faces(*group_id, Some(*face_id), 4),
                    ),
                    (name.clone(), self.review_sample_faces(*other, None, 4)),
                ],
                FaceMatchDoubt::CouldBe(candidates) => candidates
                    .iter()
                    .map(|c| (c.name.clone(), self.review_sample_faces(c.group_id, None, 4)))
                    .collect(),
            },
        }
    }

    /// Known People pictures for a question: the suggested person, then up to two others.
    pub(super) fn review_item_people(&self, item: &FaceReviewItem) -> Vec<FaceId> {
        match &item.kind {
            FaceReviewKind::AutoNamed { group_id, .. } => self
                .face_db
                .cluster(*group_id)
                .and_then(|c| c.known_person_id)
                .into_iter()
                .collect(),
            FaceReviewKind::KnownPerson(s) => std::iter::once(s.person_id)
                .chain(s.alternatives.iter().take(2).map(|a| a.person_id))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Decodes face thumbnails: the stored 120 px JPEG, else a crop from the photo (one decode per
/// photo).
fn decode_face_thumbs(
    folder: &Path,
    jobs: Vec<(FaceId, String, crate::faces::FaceBox)>,
    decoder: &dyn PhotoDecoder,
) -> Vec<(FaceId, Option<Arc<RenderImage>>)> {
    use rayon::prelude::*;
    let mut out: Vec<(FaceId, Option<Arc<RenderImage>>)> = Vec::new();
    let mut from_photo: HashMap<String, Vec<(FaceId, crate::faces::FaceBox)>> = HashMap::new();
    let stored: Vec<(FaceId, String, crate::faces::FaceBox, Option<Arc<RenderImage>>)> = jobs
        .into_par_iter()
        .map(|(face, photo, bbox)| {
            let image = crate::face_data_store::load_thumbnail(folder, face).and_then(|b| jpeg_to_render_image(&b));
            (face, photo, bbox, image)
        })
        .collect();
    for (face, photo, bbox, image) in stored {
        match image {
            Some(image) => out.push((face, Some(image))),
            None => from_photo.entry(photo).or_default().push((face, bbox)),
        }
    }
    let cropped: Vec<(FaceId, Option<Arc<RenderImage>>)> = from_photo
        .into_par_iter()
        .flat_map(|(photo, faces)| {
            let img = decoder.load_preview_dynamic(&folder.join(&photo), 1280).ok();
            faces
                .into_iter()
                .map(|(face, bbox)| (face, img.as_ref().and_then(|img| crop_face_avatar(img, bbox))))
                .collect::<Vec<_>>()
        })
        .collect();
    out.extend(cropped);
    out
}

fn jpeg_to_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h, bgra) = crate::decoder::dynamic_to_bgra8(&img);
    bgra8_to_render_image(w, h, bgra).map(Arc::new)
}
