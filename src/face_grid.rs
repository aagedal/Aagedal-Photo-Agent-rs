//! UI-free model of the face management grid, ported from SwiftUI's
//! `FaceRecognitionViewModel.sortedGroups`, `FaceGroupCollectionController`,
//! `FaceGroupWaterfallLayout`, `FaceGroupCardView.computeHeight` and `FaceSelectionState`.
//!
//! The grid shows one card per group: named groups by name, then unnamed multi-face and
//! user-made groups, then one "Unmatched Faces" card holding every unnamed single face. Cards
//! sit in a waterfall (each card drops into the shortest column; Unmatched spans the width).
//! Card heights follow from their tile counts alone, so the whole layout is known without
//! rendering: the view draws only the cards in view and can scroll any card into view exactly.

use crate::face_id::{FaceId, GroupId};
use crate::faces::{FaceCluster, FaceDatabase, FaceDetection};
use crate::planning::normalize_person_key;
use std::collections::HashSet;

/// Faces a collapsed card shows before "Show N more" (`maxVisibleFaces`).
pub const MAX_VISIBLE_FACES: usize = 12;
/// Face tile side and gap inside a card.
pub const FACE_TILE: f32 = 90.0;
pub const FACE_SPACING: f32 = 6.0;
/// Card padding at the sides of the tile grid.
pub const CARD_PADDING: f32 = 12.0;
/// Card header (name, count, badges, menu).
pub const CARD_HEADER: f32 = 40.0;
/// The "Show N more" / "Set as Key Art" row under the tiles.
pub const CARD_BUTTON_ROW: f32 = 28.0;
pub const CARD_BOTTOM_PADDING: f32 = 8.0;
/// Waterfall: narrowest card before the column count drops, gaps and outer inset.
pub const MIN_CARD_WIDTH: f32 = 300.0;
pub const CARD_SPACING: f32 = 16.0;
pub const GRID_PADDING: f32 = 16.0;
/// Room kept free over the bottom of the grid for the face/group counts when revealing.
pub const REVEAL_BOTTOM_MARGIN: f32 = 36.0;
/// Rows the plain up/down arrows step through the tile list (`columnsPerGroup`).
pub const ARROW_ROW_STEP: usize = 3;

/// One card in the grid. The new-group placeholder stands where a group the review queue would
/// create will appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardId {
    Group(GroupId),
    /// The synthetic "Unmatched Faces" pool.
    Unmatched,
    /// `FaceSelectionState.newGroupCardID`.
    NewGroup,
}

impl CardId {
    pub fn group(self) -> Option<GroupId> {
        match self {
            CardId::Group(g) => Some(g),
            _ => None,
        }
    }
}

/// `FaceGroupSortMode`: how unnamed multi-face groups are ordered (named groups always sort by
/// name). Not persisted, like SwiftUI's `sortMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupSortMode {
    Manual,
    #[default]
    BySize,
}

impl GroupSortMode {
    pub const ALL: [GroupSortMode; 2] = [GroupSortMode::Manual, GroupSortMode::BySize];

    pub fn label(self) -> &'static str {
        match self {
            GroupSortMode::Manual => tr!("Insertion Order"),
            GroupSortMode::BySize => tr!("Largest First"),
        }
    }
}

/// A card's content.
#[derive(Debug, Clone, PartialEq)]
pub struct GridCard {
    pub id: CardId,
    pub name: Option<String>,
    /// Faces the sharpness filter shows, in the group's order.
    pub faces: Vec<FaceId>,
    pub ignored: bool,
    /// Sports lens: confirmed jersey numbers (claim ids) for photos without a visible face of
    /// this player, listed after the faces (`confirmedNumbers(in:)`).
    pub numbers: Vec<String>,
}

impl GridCard {
    pub fn is_unmatched(&self) -> bool {
        self.id == CardId::Unmatched
    }

    /// Unmatched is always expanded; other cards show twelve faces until expanded.
    pub fn is_expanded(&self, expanded: &HashSet<GroupId>) -> bool {
        match self.id {
            CardId::Unmatched => true,
            CardId::Group(g) => expanded.contains(&g),
            CardId::NewGroup => false,
        }
    }

    /// The faces the card draws as tiles.
    pub fn displayed_faces(&self, expanded: &HashSet<GroupId>) -> &[FaceId] {
        if self.is_expanded(expanded) {
            &self.faces
        } else {
            &self.faces[..self.faces.len().min(MAX_VISIBLE_FACES)]
        }
    }

    /// Number tiles drawn after the faces: what room is left of the twelve until expanded.
    pub fn displayed_numbers(&self, expanded: &HashSet<GroupId>) -> &[String] {
        if self.is_expanded(expanded) {
            &self.numbers
        } else {
            let room = MAX_VISIBLE_FACES.saturating_sub(self.displayed_faces(expanded).len());
            &self.numbers[..self.numbers.len().min(room)]
        }
    }

    /// Faces and numbers together (the count badge).
    pub fn tile_count(&self) -> usize {
        self.faces.len() + self.numbers.len()
    }

    /// Tiles behind "Show N more".
    pub fn hidden_count(&self, expanded: &HashSet<GroupId>) -> usize {
        self.tile_count() - self.displayed_faces(expanded).len() - self.displayed_numbers(expanded).len()
    }

    pub fn height(&self, card_width: f32, expanded: &HashSet<GroupId>) -> f32 {
        match self.id {
            // As tall as a group with one face.
            CardId::NewGroup => card_height(1, card_width, false, MAX_VISIBLE_FACES),
            CardId::Unmatched => card_height(self.faces.len(), card_width, true, usize::MAX),
            CardId::Group(_) => card_height(
                self.tile_count(),
                card_width,
                self.is_expanded(expanded),
                MAX_VISIBLE_FACES,
            ),
        }
    }
}

/// Names compare like `localizedCaseInsensitiveCompare`.
fn name_key(name: &str) -> String {
    name.to_lowercase()
}

/// `sortedGroups`: the grid's cards. `include` applies this app's filter tabs and search; the
/// sharpness filter (`is_visible`) hides faces, and groups without a visible face. A review
/// question that would create a group adds the placeholder among the named groups, where the
/// group will appear once it has its name.
pub fn build_cards(
    db: &FaceDatabase,
    is_visible: impl Fn(&FaceDetection) -> bool,
    sort: GroupSortMode,
    include: impl Fn(&FaceCluster) -> bool,
    new_group_name: Option<&str>,
) -> Vec<GridCard> {
    let visible_faces = |g: &FaceCluster| -> Vec<FaceId> {
        g.face_ids
            .iter()
            .copied()
            .filter(|id| db.detection(*id).is_some_and(&is_visible))
            .collect()
    };
    let mut named: Vec<GridCard> = Vec::new();
    let mut multiface: Vec<(usize, GridCard)> = Vec::new();
    let mut unmatched: Vec<FaceId> = Vec::new();
    for g in &db.clusters {
        if !include(g) {
            continue;
        }
        let faces = visible_faces(g);
        if faces.is_empty() {
            continue;
        }
        let card = GridCard {
            id: CardId::Group(g.id),
            name: g.name.clone(),
            faces,
            ignored: g.ignored,
            numbers: Vec::new(),
        };
        if g.name.is_some() {
            named.push(card);
        } else if g.face_ids.len() > 1 || g.user_created {
            multiface.push((g.face_ids.len(), card));
        } else {
            unmatched.extend(card.faces);
        }
    }
    named.sort_by_cached_key(|c| name_key(c.name.as_deref().unwrap_or("")));
    if sort == GroupSortMode::BySize {
        multiface.sort_by(|a, b| b.0.cmp(&a.0));
    }
    if let Some(new_name) = new_group_name {
        let key = name_key(new_name);
        let at = named
            .iter()
            .position(|c| name_key(c.name.as_deref().unwrap_or("")) > key)
            .unwrap_or(named.len());
        named.insert(
            at,
            GridCard {
                id: CardId::NewGroup,
                name: Some(new_name.to_string()),
                faces: Vec::new(),
                ignored: false,
                numbers: Vec::new(),
            },
        );
    }
    let mut cards = named;
    cards.extend(multiface.into_iter().map(|(_, c)| c));
    if !unmatched.is_empty() {
        cards.push(GridCard {
            id: CardId::Unmatched,
            name: None,
            faces: unmatched,
            ignored: false,
            numbers: Vec::new(),
        });
    }
    cards
}

/// Tile columns in a card of this width.
pub fn tile_columns(card_width: f32) -> usize {
    let grid_width = card_width - CARD_PADDING * 2.0;
    (((grid_width + FACE_SPACING) / (FACE_TILE + FACE_SPACING)).floor() as usize).max(1)
}

/// `FaceGroupCardView.computeHeight`.
pub fn card_height(face_count: usize, card_width: f32, expanded: bool, max_visible: usize) -> f32 {
    let visible = if expanded {
        face_count
    } else {
        face_count.min(max_visible)
    };
    let columns = tile_columns(card_width);
    let rows = visible.div_ceil(columns);
    let grid = if rows > 0 {
        rows as f32 * (FACE_TILE + FACE_SPACING) - FACE_SPACING
    } else {
        0.0
    };
    // A button row when "Show more" is needed or a key face can be picked.
    let button = if face_count > max_visible || face_count > 1 {
        CARD_BUTTON_ROW
    } else {
        0.0
    };
    CARD_HEADER + grid + button + CARD_BOTTOM_PADDING
}

/// A card's frame in grid content coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CardRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl CardRect {
    pub fn max_y(&self) -> f32 {
        self.y + self.h
    }

    pub fn intersects_rows(&self, top: f32, bottom: f32) -> bool {
        self.max_y() >= top && self.y <= bottom
    }
}

/// The laid-out grid.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GridLayout {
    pub rects: Vec<CardRect>,
    pub content_height: f32,
    pub column_width: f32,
}

fn column_count(width: f32) -> usize {
    let available = width - GRID_PADDING * 2.0;
    (((available + CARD_SPACING) / (MIN_CARD_WIDTH + CARD_SPACING)).floor() as usize).max(1)
}

/// `FaceGroupWaterfallLayout.prepare`: every card drops into the shortest column (ties go
/// left); Unmatched spans the width below everything above it.
pub fn waterfall(width: f32, cards: &[GridCard], expanded: &HashSet<GroupId>) -> GridLayout {
    let cols = column_count(width);
    let usable = width - GRID_PADDING * 2.0 - CARD_SPACING * (cols as f32 - 1.0);
    let column_width = MIN_CARD_WIDTH.max(usable / cols as f32);
    let full_width = MIN_CARD_WIDTH.max(width - GRID_PADDING * 2.0);
    let mut heights = vec![GRID_PADDING; cols];
    let mut rects = Vec::with_capacity(cards.len());
    for card in cards {
        if card.is_unmatched() {
            let y = heights.iter().copied().fold(GRID_PADDING, f32::max);
            let h = card.height(full_width, expanded);
            rects.push(CardRect {
                x: GRID_PADDING,
                y,
                w: full_width,
                h,
            });
            let bottom = y + h + CARD_SPACING;
            heights.iter_mut().for_each(|c| *c = bottom);
        } else {
            let mut col = 0;
            for i in 1..cols {
                if heights[i] < heights[col] - 0.5 {
                    col = i;
                }
            }
            let x = GRID_PADDING + col as f32 * (column_width + CARD_SPACING);
            let y = heights[col];
            let h = card.height(column_width, expanded);
            rects.push(CardRect {
                x,
                y,
                w: column_width,
                h,
            });
            heights[col] = y + h + CARD_SPACING;
        }
    }
    let tallest = heights.iter().copied().fold(GRID_PADDING, f32::max);
    GridLayout {
        rects,
        content_height: GRID_PADDING.max(tallest - CARD_SPACING + GRID_PADDING),
        column_width,
    }
}

/// Where tile `index` sits inside its card (card-local coordinates).
pub fn tile_origin(index: usize, card_width: f32) -> (f32, f32) {
    let cols = tile_columns(card_width);
    let (row, col) = (index / cols, index % cols);
    (
        CARD_PADDING + col as f32 * (FACE_TILE + FACE_SPACING),
        CARD_HEADER + row as f32 * (FACE_TILE + FACE_SPACING),
    )
}

/// Every tile in card order (`allVisibleTiles`), with its card's index.
pub fn all_visible_tiles(cards: &[GridCard], expanded: &HashSet<GroupId>) -> Vec<(FaceId, usize)> {
    cards
        .iter()
        .enumerate()
        .flat_map(|(i, c)| c.displayed_faces(expanded).iter().map(move |f| (*f, i)))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavDirection {
    Left,
    Right,
    Up,
    Down,
}

/// `navigateFace`: the arrows walk the tile list in card order; up and down jump three tiles.
/// With nothing focused (or the focus gone) the first tile is chosen.
pub fn navigate(tiles: &[FaceId], current: Option<FaceId>, direction: NavDirection) -> Option<FaceId> {
    let first = *tiles.first()?;
    let Some(index) = current.and_then(|c| tiles.iter().position(|t| *t == c)) else {
        return Some(first);
    };
    let last = tiles.len() - 1;
    let next = match direction {
        NavDirection::Left => index.saturating_sub(1),
        NavDirection::Right => (index + 1).min(last),
        NavDirection::Up => index.saturating_sub(ARROW_ROW_STEP),
        NavDirection::Down => (index + ARROW_ROW_STEP).min(last),
    };
    Some(tiles[next])
}

/// `extendSelection(to:allFaces:)`: the faces from the anchor to `target`, or `None` when the
/// anchor is not among the tiles (then the target alone is selected).
pub fn extend_selection(tiles: &[FaceId], anchor: Option<FaceId>, target: FaceId) -> Option<Vec<FaceId>> {
    let a = tiles.iter().position(|t| Some(*t) == anchor)?;
    let b = tiles.iter().position(|t| *t == target)?;
    let (lo, hi) = (a.min(b), a.max(b));
    Some(tiles[lo..=hi].to_vec())
}

/// `menuTargetFaceIDs(clicked:)`: the whole selection when the clicked face is in it.
pub fn menu_targets(selected: &HashSet<FaceId>, clicked: FaceId) -> Vec<FaceId> {
    if selected.contains(&clicked) {
        let mut v: Vec<FaceId> = selected.iter().copied().collect();
        v.sort();
        v
    } else {
        vec![clicked]
    }
}

/// `previewTargetFaceID`: the focused face while it is selected, else any selected face.
pub fn preview_target(selected: &HashSet<FaceId>, focused: Option<FaceId>) -> Option<FaceId> {
    match focused {
        Some(f) if selected.contains(&f) => Some(f),
        _ => selected.iter().min().copied(),
    }
}

/// `nextUnnamedGroup(after:)`: the unnamed group after `current` in grid order, wrapping to the
/// first; `None` when `current` is the only one.
pub fn next_unnamed_group(cards: &[GridCard], current: GroupId) -> Option<GroupId> {
    let unnamed: Vec<GroupId> = cards
        .iter()
        .filter(|c| c.name.as_deref().is_none_or(|n| n.trim().is_empty()))
        .filter_map(|c| c.id.group())
        .collect();
    match unnamed.iter().position(|g| *g == current) {
        None => unnamed.first().copied(),
        Some(i) if i + 1 < unnamed.len() => Some(unnamed[i + 1]),
        Some(i) if i > 0 => Some(unnamed[0]),
        Some(_) => None,
    }
}

/// The card that shows a group: its own, or Unmatched for a single face that has no card.
pub fn card_index_for_group(cards: &[GridCard], db: &FaceDatabase, group: GroupId) -> Option<usize> {
    if let Some(i) = cards.iter().position(|c| c.id == CardId::Group(group)) {
        return Some(i);
    }
    let first_face = db.cluster(group)?.face_ids.first().copied()?;
    cards.iter().position(|c| c.faces.contains(&first_face))
}

/// The card holding a face.
pub fn card_index_for_face(cards: &[GridCard], face: FaceId) -> Option<usize> {
    cards.iter().position(|c| c.faces.contains(&face))
}

/// `FaceGroupCollectionController.reveal`: how far to scroll so a card is in view, or `None`
/// when it already is. A card taller than the view shows from its top; otherwise the least
/// scrolling that shows all of it, keeping the counts overlay clear.
pub fn reveal_scroll_target(card: CardRect, visible_top: f32, visible_height: f32, content_height: f32) -> Option<f32> {
    let visible_bottom = visible_top + visible_height;
    if card.y >= visible_top && card.max_y() <= visible_bottom - REVEAL_BOTTOM_MARGIN {
        return None;
    }
    let target = if card.h + REVEAL_BOTTOM_MARGIN > visible_height || card.y < visible_top {
        card.y - 8.0
    } else {
        card.max_y() + REVEAL_BOTTOM_MARGIN - visible_height
    };
    let max_scroll = (content_height - visible_height).max(0.0);
    Some(target.clamp(0.0, max_scroll))
}

/// Scroll position that centres a card (`scrollToItems(..., .centeredVertically)`).
pub fn center_scroll_target(card: CardRect, visible_height: f32, content_height: f32) -> f32 {
    let target = card.y + card.h / 2.0 - visible_height / 2.0;
    target.clamp(0.0, (content_height - visible_height).max(0.0))
}

/// Where the open review question points, marked in yellow in the grid
/// (`FaceSelectionState.ReviewTarget`).
///
/// The face queue only points at groups; the new-group and new-player targets are for the
/// jersey queue (SwiftUI `jerseyGroupPlan`), which sets them through `FaceWorkspace::review_target`.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)] // `NewGroup` / `NewPlayer`: set by the jersey queue
pub enum ReviewTarget {
    /// An existing group, with a short note on what a Yes does to it ("+ this face").
    Group { id: GroupId, note: Option<String> },
    /// A new group for the face, shown as a placeholder card where it will appear.
    NewGroup { name: String, face: FaceId },
    /// A new confirmed player without a face group (the sports lens).
    NewPlayer { name: String },
}

impl ReviewTarget {
    #[allow(dead_code)] // for the jersey queue's reveal
    pub fn group(&self) -> Option<GroupId> {
        match self {
            ReviewTarget::Group { id, .. } => Some(*id),
            _ => None,
        }
    }

    pub fn note(&self) -> Option<&str> {
        match self {
            ReviewTarget::Group { note, .. } => note.as_deref(),
            _ => None,
        }
    }

    pub fn new_group(&self) -> Option<(&str, FaceId)> {
        match self {
            ReviewTarget::NewGroup { name, face } => Some((name, *face)),
            _ => None,
        }
    }
}

/// `updateReviewTarget`: the target's own card, Unmatched when it holds the target group's face,
/// or the new-group placeholder.
pub fn card_is_review_target(card: &GridCard, target: Option<&ReviewTarget>, db: &FaceDatabase) -> bool {
    match (target, card.id) {
        (Some(ReviewTarget::NewGroup { .. }), CardId::NewGroup) => true,
        (Some(ReviewTarget::Group { id, .. }), CardId::Group(g)) => g == *id,
        (Some(ReviewTarget::Group { id, .. }), CardId::Unmatched) => db
            .cluster(*id)
            .and_then(|g| g.face_ids.first())
            .is_some_and(|f| card.faces.contains(f)),
        _ => false,
    }
}

/// The photos the review queue looks at: those the browser's filters show, or all of them
/// while no filter is active (`setReviewPhotoScope`).
pub fn review_scope<I: IntoIterator<Item = String>>(
    filters_active: bool,
    visible_photos: I,
) -> Option<HashSet<String>> {
    filters_active.then(|| visible_photos.into_iter().collect())
}

/// One row of a name field's suggestion list.
#[derive(Debug, Clone, PartialEq)]
pub struct NameSuggestion {
    pub canonical: String,
    pub badge: Option<String>,
    pub dimmed: bool,
}

/// A prioritized name for the suggestion list: the person, the slot badge and the shortcut
/// codes (`"3"`, `"vg7"`).
#[derive(Debug, Clone, PartialEq)]
pub struct PrioritizedName {
    pub name: String,
    pub badge: Option<String>,
    pub codes: Vec<String>,
}

/// `ApprovedListService.prioritizedSuggestions(prefix:prioritizedWithCodes:other:...)` plus the
/// name field's row-0 highlight on an exact code hit: typing `3`, `@3` or `vg7` offers that
/// person first, and Return names them.
pub fn name_suggestions(
    prefix: &str,
    prioritized: &[PrioritizedName],
    other: &[String],
    dimmed: &HashSet<String>,
    limit: usize,
) -> (Vec<NameSuggestion>, Option<usize>) {
    if limit == 0 {
        return (Vec::new(), None);
    }
    let p = normalize_person_key(prefix);
    let code_query = prefix.trim().to_lowercase().trim_start_matches('@').to_string();
    let mut seen: HashSet<String> = HashSet::new();
    struct Entry {
        name: String,
        norm: String,
        badge: Option<String>,
        codes: Vec<String>,
        dimmed: bool,
    }
    let mut entries: Vec<Entry> = Vec::new();
    for e in prioritized {
        let trimmed = e.name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_person_key(trimmed);
        if !seen.insert(norm.clone()) {
            continue;
        }
        entries.push(Entry {
            name: trimmed.to_string(),
            dimmed: dimmed.contains(&norm),
            norm,
            badge: e.badge.clone(),
            codes: e
                .codes
                .iter()
                .map(|c| c.to_lowercase())
                .filter(|c| !c.is_empty())
                .collect(),
        });
    }
    let row = |e: &Entry| NameSuggestion {
        canonical: e.name.clone(),
        badge: e.badge.clone(),
        dimmed: e.dimmed,
    };
    let exact_code_hit = !code_query.is_empty() && entries.iter().any(|e| e.codes.contains(&code_query));

    let mut results: Vec<NameSuggestion> = if p.is_empty() && code_query.is_empty() {
        let mut v: Vec<NameSuggestion> = entries.iter().filter(|e| !e.dimmed).map(row).collect();
        v.extend(entries.iter().filter(|e| e.dimmed).map(row));
        v.truncate(limit);
        return (v, None);
    } else {
        let mut buckets: [Vec<NameSuggestion>; 6] = Default::default();
        for e in &entries {
            let bucket = if !code_query.is_empty() && e.codes.contains(&code_query) {
                0
            } else if !code_query.is_empty() && e.codes.iter().any(|c| c.starts_with(&code_query)) {
                1
            } else if !p.is_empty() && e.norm.starts_with(&p) {
                if e.dimmed { 3 } else { 2 }
            } else if !p.is_empty() && e.norm.contains(&p) {
                if e.dimmed { 5 } else { 4 }
            } else {
                continue;
            };
            buckets[bucket].push(row(e));
        }
        buckets.into_iter().flatten().take(limit).collect()
    };

    if results.len() < limit && !p.is_empty() {
        let mut prefix_hits: Vec<String> = Vec::new();
        let mut substring_hits: Vec<String> = Vec::new();
        for raw in other {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let norm = normalize_person_key(trimmed);
            if !seen.insert(norm.clone()) {
                continue;
            }
            if norm.starts_with(&p) {
                prefix_hits.push(trimmed.to_string());
            } else if norm.contains(&p) {
                substring_hits.push(trimmed.to_string());
            }
        }
        prefix_hits.sort_by_key(|a| a.to_lowercase());
        substring_hits.sort_by_key(|a| a.to_lowercase());
        let remaining = limit - results.len();
        results.extend(
            prefix_hits
                .into_iter()
                .chain(substring_hits)
                .take(remaining)
                .map(|n| NameSuggestion {
                    canonical: n,
                    badge: None,
                    dimmed: false,
                }),
        );
    }
    let highlight = (exact_code_hit && !results.is_empty()).then_some(0);
    (results, highlight)
}

/// After an answer the queue moves to the question now at the same place (`decide`), or the
/// last one when the list got shorter.
pub fn focus_after_decision(before: &[String], decided: &str, after: &[String]) -> Option<String> {
    let index = before.iter().position(|id| id == decided);
    match index {
        Some(i) if !after.is_empty() => Some(after[i.min(after.len() - 1)].clone()),
        _ => after.first().cloned(),
    }
}

/// The queue as shown: questions put off with "Decide later" (L) wait at the end, in the order
/// they were put off (`FaceReviewSidebar.ordered`).
pub fn ordered_with_deferred<T>(items: Vec<T>, deferred: &[String], id: impl Fn(&T) -> String) -> Vec<T> {
    if deferred.is_empty() {
        return items;
    }
    let (mut later, mut now): (Vec<(usize, T)>, Vec<T>) = (Vec::new(), Vec::new());
    for item in items {
        match deferred.iter().position(|d| *d == id(&item)) {
            Some(rank) if !later.iter().any(|(r, _)| *r == rank) => later.push((rank, item)),
            _ => now.push(item),
        }
    }
    later.sort_by_key(|(rank, _)| *rank);
    now.extend(later.into_iter().map(|(_, item)| item));
    now
}

/// A decision can rebuild the queue (a merge, a name, a new Known People match) so the focused
/// question is gone too: stay where the user was, on the next question that survived, else the
/// last one, not back at the top (`onChange(of: items)`).
pub fn focus_after_rebuild(old: &[String], new: &[String], focused: Option<&str>) -> Option<String> {
    let Some(focused) = focused else {
        return new.first().cloned();
    };
    if new.iter().any(|id| id == focused) {
        return Some(focused.to_string());
    }
    let start = old.iter().position(|id| id == focused).map_or(0, |i| i + 1);
    old.iter()
        .skip(start)
        .find(|id| new.contains(id))
        .or(new.last())
        .cloned()
}

/// The queue's arrow keys: one item up or down, clamped.
pub fn step_focus(ids: &[String], current: Option<&str>, delta: isize) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let index = current.and_then(|c| ids.iter().position(|i| i == c)).unwrap_or(0) as isize;
    let next = (index + delta).clamp(0, ids.len() as isize - 1) as usize;
    Some(ids[next].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faces::FaceDetection;

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn deferred_questions_wait_at_the_end_in_the_order_they_were_put_off() {
        let items = strings(&["a", "b", "c", "d"]);
        let deferred = strings(&["c", "a", "gone"]);
        let ordered = ordered_with_deferred(items, &deferred, |s| s.clone());
        assert_eq!(ordered, strings(&["b", "d", "c", "a"]));
    }

    #[test]
    fn a_rebuilt_queue_keeps_the_place_of_a_question_that_went_away() {
        let old = strings(&["a", "b", "c", "d"]);
        // b and c went (a merge answered both): the next survivor is d.
        assert_eq!(focus_after_rebuild(&old, &strings(&["a", "d"]), Some("b")).as_deref(), Some("d"));
        // Nothing after it survived: the last question.
        assert_eq!(focus_after_rebuild(&old, &strings(&["a", "b"]), Some("d")).as_deref(), Some("b"));
        // Still there: stays.
        assert_eq!(focus_after_rebuild(&old, &old, Some("c")).as_deref(), Some("c"));
        // No focus yet: the first.
        assert_eq!(focus_after_rebuild(&old, &old, None).as_deref(), Some("a"));
        assert_eq!(focus_after_rebuild(&old, &[], Some("a")), None);
    }

    fn id(n: u128) -> FaceId {
        FaceId(uuid::Uuid::from_u128(n))
    }

    /// Groups: (id, name, face count, user_created).
    fn db_with(groups: &[(u128, Option<&str>, usize, bool)]) -> FaceDatabase {
        let mut db = FaceDatabase::new();
        let mut next = 1000u128;
        for (gid, name, count, user_created) in groups {
            let mut faces = Vec::new();
            for _ in 0..*count {
                next += 1;
                faces.push(id(next));
                db.detections.push(FaceDetection {
                    id: id(next),
                    photo_name: format!("p{next}.jpg"),
                    cluster_id: id(*gid),
                    ..Default::default()
                });
            }
            let mut c = FaceCluster::new(id(*gid), name.map(str::to_string), faces);
            c.user_created = *user_created;
            db.clusters.push(c);
        }
        db
    }

    fn cards(db: &FaceDatabase, sort: GroupSortMode) -> Vec<GridCard> {
        build_cards(db, |_| true, sort, |_| true, None)
    }

    #[test]
    fn cards_follow_sorted_groups() {
        let db = db_with(&[
            (1, None, 2, false),
            (2, Some("Per"), 1, false),
            (3, None, 1, false),
            (4, Some("anna"), 3, false),
            (5, None, 4, false),
            (6, None, 1, true),
            (7, None, 1, false),
        ]);
        let c = cards(&db, GroupSortMode::BySize);
        let ids: Vec<CardId> = c.iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            vec![
                CardId::Group(id(4)),
                CardId::Group(id(2)),
                CardId::Group(id(5)),
                CardId::Group(id(1)),
                CardId::Group(id(6)),
                CardId::Unmatched
            ]
        );
        assert_eq!(
            c.last().unwrap().faces.len(),
            2,
            "singletons 3 and 7 pool into Unmatched"
        );
        let manual: Vec<CardId> = cards(&db, GroupSortMode::Manual).iter().map(|c| c.id).collect();
        assert_eq!(
            &manual[2..5],
            &[CardId::Group(id(1)), CardId::Group(id(5)), CardId::Group(id(6))]
        );
    }

    #[test]
    fn sharpness_filter_hides_faces_and_empty_groups() {
        let db = db_with(&[(1, Some("A"), 2, false), (2, Some("B"), 1, false)]);
        let hidden = db.cluster(id(2)).unwrap().face_ids[0];
        let first_of_a = db.cluster(id(1)).unwrap().face_ids[0];
        let c = build_cards(
            &db,
            |d| d.id != hidden && d.id != first_of_a,
            GroupSortMode::BySize,
            |_| true,
            None,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].faces.len(), 1);
    }

    #[test]
    fn new_group_placeholder_sits_alphabetically_among_named() {
        let db = db_with(&[
            (1, Some("Anna"), 1, false),
            (2, Some("Ola"), 1, false),
            (3, None, 3, false),
        ]);
        let c = build_cards(&db, |_| true, GroupSortMode::BySize, |_| true, Some("Kari"));
        assert_eq!(c[1].id, CardId::NewGroup);
        let c = build_cards(&db, |_| true, GroupSortMode::BySize, |_| true, Some("Zed"));
        assert_eq!(c[2].id, CardId::NewGroup);
        assert_eq!(c[3].id, CardId::Group(id(3)));
    }

    #[test]
    fn card_heights_match_compute_height() {
        // 300 wide: (276 + 6) / 96 = 2 columns.
        assert_eq!(tile_columns(300.0), 2);
        assert_eq!(card_height(1, 300.0, false, 12), 40.0 + 90.0 + 8.0);
        assert_eq!(card_height(3, 300.0, false, 12), 40.0 + (2.0 * 96.0 - 6.0) + 28.0 + 8.0);
        // Twelve visible faces in two columns: six rows, plus the "Show more" row.
        assert_eq!(
            card_height(20, 300.0, false, 12),
            40.0 + (6.0 * 96.0 - 6.0) + 28.0 + 8.0
        );
        assert_eq!(
            card_height(20, 300.0, true, 12),
            40.0 + (10.0 * 96.0 - 6.0) + 28.0 + 8.0
        );
    }

    #[test]
    fn waterfall_fills_the_shortest_column_and_unmatched_spans() {
        let db = db_with(&[
            (1, Some("A"), 5, false),
            (2, Some("B"), 1, false),
            (3, Some("C"), 1, false),
            (4, None, 1, false),
            (5, None, 1, false),
        ]);
        let c = cards(&db, GroupSortMode::BySize);
        let none = HashSet::new();
        // 2 columns: (w - 32 + 16) / 316 → 2 at w = 700.
        let layout = waterfall(700.0, &c, &none);
        assert_eq!(layout.rects[0].x, GRID_PADDING);
        assert!(
            layout.rects[1].x > layout.rects[0].x,
            "B goes to the empty second column"
        );
        assert_eq!(
            layout.rects[2].x, layout.rects[1].x,
            "C stacks under the short B, not the tall A"
        );
        let unmatched = layout.rects[3];
        assert_eq!(unmatched.w, 700.0 - 2.0 * GRID_PADDING);
        assert!(unmatched.y >= layout.rects[0].max_y());
        assert!((layout.content_height - (unmatched.max_y() + GRID_PADDING)).abs() < 0.01);
        // Narrow windows keep one column of at least the minimum width.
        let narrow = waterfall(200.0, &c, &none);
        assert!(
            narrow
                .rects
                .iter()
                .all(|r| r.x == GRID_PADDING && r.w >= MIN_CARD_WIDTH)
        );
    }

    #[test]
    fn arrows_walk_the_tile_list_across_cards() {
        let tiles: Vec<FaceId> = (1..=8).map(id).collect();
        assert_eq!(navigate(&tiles, None, NavDirection::Right), Some(id(1)));
        assert_eq!(navigate(&tiles, Some(id(99)), NavDirection::Down), Some(id(1)));
        assert_eq!(navigate(&tiles, Some(id(1)), NavDirection::Left), Some(id(1)));
        assert_eq!(navigate(&tiles, Some(id(3)), NavDirection::Right), Some(id(4)));
        assert_eq!(navigate(&tiles, Some(id(2)), NavDirection::Down), Some(id(5)));
        assert_eq!(navigate(&tiles, Some(id(7)), NavDirection::Down), Some(id(8)));
        assert_eq!(navigate(&tiles, Some(id(2)), NavDirection::Up), Some(id(1)));
        assert_eq!(navigate(&[], None, NavDirection::Up), None);
        assert_eq!(
            extend_selection(&tiles, Some(id(5)), id(2)),
            Some(vec![id(2), id(3), id(4), id(5)])
        );
        assert_eq!(extend_selection(&tiles, None, id(2)), None);
    }

    #[test]
    fn collapsed_cards_contribute_twelve_tiles() {
        let db = db_with(&[(1, Some("A"), 15, false), (2, None, 2, false)]);
        let c = cards(&db, GroupSortMode::BySize);
        let mut expanded = HashSet::new();
        assert_eq!(all_visible_tiles(&c, &expanded).len(), 14);
        assert_eq!(c[0].hidden_count(&expanded), 3);
        expanded.insert(id(1));
        assert_eq!(all_visible_tiles(&c, &expanded).len(), 17);
    }

    #[test]
    fn number_keys_step_to_the_next_unnamed_group_and_wrap() {
        let db = db_with(&[
            (1, Some("A"), 2, false),
            (2, None, 5, false),
            (3, None, 4, false),
            (4, None, 3, false),
            (9, None, 1, false),
        ]);
        let c = cards(&db, GroupSortMode::BySize);
        assert_eq!(next_unnamed_group(&c, id(2)), Some(id(3)));
        assert_eq!(next_unnamed_group(&c, id(3)), Some(id(4)));
        assert_eq!(next_unnamed_group(&c, id(4)), Some(id(2)), "wraps to the first");
        assert_eq!(
            next_unnamed_group(&c, id(1)),
            Some(id(2)),
            "a named group starts at the first"
        );
        let single = db_with(&[(1, Some("A"), 2, false), (2, None, 2, false)]);
        assert_eq!(next_unnamed_group(&cards(&single, GroupSortMode::BySize), id(2)), None);
    }

    #[test]
    fn reveal_scrolls_only_when_the_card_is_not_fully_visible() {
        let card = CardRect {
            x: 16.0,
            y: 100.0,
            w: 300.0,
            h: 200.0,
        };
        assert_eq!(reveal_scroll_target(card, 0.0, 600.0, 2000.0), None);
        // Bottom under the counts overlay: the least scrolling that shows it.
        assert_eq!(
            reveal_scroll_target(card, 0.0, 320.0, 2000.0),
            Some(300.0 + 36.0 - 320.0)
        );
        // Above the view: its top, with a small gap.
        assert_eq!(reveal_scroll_target(card, 150.0, 600.0, 2000.0), Some(92.0));
        // Taller than the view: from its top.
        let tall = CardRect { h: 900.0, ..card };
        assert_eq!(reveal_scroll_target(tall, 0.0, 600.0, 2000.0), Some(92.0));
        // Never past the end.
        let late = CardRect {
            y: 1800.0,
            h: 150.0,
            ..card
        };
        assert_eq!(reveal_scroll_target(late, 0.0, 600.0, 2000.0), Some(1386.0));
        let last = CardRect {
            y: 1900.0,
            h: 100.0,
            ..card
        };
        assert_eq!(reveal_scroll_target(last, 0.0, 600.0, 2000.0), Some(1400.0));
    }

    #[test]
    fn review_target_marks_unmatched_for_a_single_face() {
        let db = db_with(&[(1, Some("A"), 2, false), (2, None, 1, false)]);
        let c = cards(&db, GroupSortMode::BySize);
        let target = ReviewTarget::Group { id: id(2), note: None };
        assert!(!card_is_review_target(&c[0], Some(&target), &db));
        assert!(card_is_review_target(&c[1], Some(&target), &db));
        assert_eq!(card_index_for_group(&c, &db, id(2)), Some(1));
        assert!(card_is_review_target(
            &c[0],
            Some(&ReviewTarget::Group { id: id(1), note: None }),
            &db
        ));
        assert!(!card_is_review_target(&c[0], None, &db));
    }

    #[test]
    fn scope_follows_active_filters_only() {
        assert_eq!(review_scope(false, vec!["a.jpg".to_string()]), None);
        let s = review_scope(true, vec!["a.jpg".to_string(), "b.jpg".to_string()]).unwrap();
        assert!(s.contains("a.jpg") && s.len() == 2);
        assert_eq!(review_scope(true, Vec::<String>::new()), Some(HashSet::new()));
    }

    #[test]
    fn name_suggestions_put_an_exact_code_first_and_highlight_it() {
        let slots = vec![
            PrioritizedName {
                name: "Kari Nordmann".into(),
                badge: Some("1".into()),
                codes: vec!["1".into()],
            },
            PrioritizedName {
                name: "Per Hansen".into(),
                badge: Some("2 · vg7".into()),
                codes: vec!["2".into(), "vg7".into()],
            },
            PrioritizedName {
                name: "Ola Normann".into(),
                badge: Some("3".into()),
                codes: vec!["3".into()],
            },
        ];
        let other = vec!["Peder Ås".to_string(), "Nora Mørk".to_string()];
        let dimmed: HashSet<String> = [normalize_person_key("Kari Nordmann")].into();

        let (empty, hl) = name_suggestions("", &slots, &other, &dimmed, 14);
        let names: Vec<&str> = empty.iter().map(|s| s.canonical.as_str()).collect();
        assert_eq!(
            names,
            vec!["Per Hansen", "Ola Normann", "Kari Nordmann"],
            "assigned names last"
        );
        assert!(empty[2].dimmed && hl.is_none());

        let (code, hl) = name_suggestions("@vg7", &slots, &other, &dimmed, 14);
        assert_eq!(code[0].canonical, "Per Hansen");
        assert_eq!(hl, Some(0));
        let (digit, hl) = name_suggestions("3", &slots, &other, &dimmed, 14);
        assert_eq!(digit[0].canonical, "Ola Normann");
        assert_eq!(hl, Some(0));

        let (typed, hl) = name_suggestions("no", &slots, &other, &dimmed, 14);
        let names: Vec<&str> = typed.iter().map(|s| s.canonical.as_str()).collect();
        assert_eq!(names, vec!["Ola Normann", "Kari Nordmann", "Nora Mørk"]);
        assert!(hl.is_none());
    }

    #[test]
    fn decisions_move_to_the_item_now_in_the_same_place() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let before = ids(&["a", "b", "c"]);
        assert_eq!(focus_after_decision(&before, "b", &ids(&["a", "c"])), Some("c".into()));
        assert_eq!(focus_after_decision(&before, "c", &ids(&["a", "b"])), Some("b".into()));
        assert_eq!(focus_after_decision(&before, "a", &[]), None);
        assert_eq!(step_focus(&before, Some("a"), -1), Some("a".into()));
        assert_eq!(step_focus(&before, Some("b"), 1), Some("c".into()));
        assert_eq!(step_focus(&before, None, 1), Some("b".into()));
    }

    #[test]
    fn menu_targets_and_preview_target_follow_the_selection() {
        let sel: HashSet<FaceId> = [id(1), id(2)].into();
        assert_eq!(menu_targets(&sel, id(2)).len(), 2);
        assert_eq!(menu_targets(&sel, id(3)), vec![id(3)]);
        assert_eq!(preview_target(&sel, Some(id(2))), Some(id(2)));
        assert_eq!(preview_target(&sel, Some(id(3))), Some(id(1)));
        assert_eq!(preview_target(&HashSet::new(), Some(id(3))), None);
    }
}
