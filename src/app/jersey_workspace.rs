//! The Sports lens of the face workspace (SwiftUI `ExpandedFaceManagementView` sports parts and
//! `FaceRecognitionViewModel` sports actions): the lens picker, the jersey review queue's state
//! and decisions (`SportsReviewSidebar`), number tiles and group numbers on face cards, the
//! jersey menu actions, and saving the jersey session off the UI thread. Drawing lives in
//! `ui_jersey_review`, keys in `jersey_queue_keys`.

use super::face_workspace::{FaceKeyboardArea, FaceMenuAction, ImageLru, ReviewQueueShellState};
use super::*;
use crate::face_data_store::DiskBaseline;
use crate::face_grid::ReviewTarget;
use crate::face_id::{FaceId, GroupId};
use crate::jersey_crops::NumberCropCache;
use crate::jersey_data::{NumberDetection, SPORTS_LENS, VisionRect};
use crate::jersey_review::{JerseyGroupPlan, ReviewItem, ReviewPhotoGroup, ReviewReason, ReviewSession};
use crate::match_roster::TeamSide;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Duration;

mod name_player;
mod remember_player;

pub(crate) use name_player::{MAX_PLAYER_NAME, PlayerNaming, naming_teams};

/// The clean feed owner of the jersey queue's photo.
pub(crate) const JERSEY_REVIEW_OWNER: &str = "jerseyReview";
/// SwiftUI `FaceLens.face.rawValue`.
pub(crate) const FACE_LENS: &str = "face";
const CROP_LIMIT: usize = 400;
/// Inactive rows within this many places of the focus get their crops.
const THUMB_WINDOW: usize = 14;

/// The crops the jersey UI draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CropKind {
    /// The active card's wide crop (`ActiveNumberContextImage`).
    Context,
    /// A small padded crop (`NumberCropThumbnail`).
    Thumb,
    /// A face-card number tile (180 px square).
    Tile,
    /// The shirt number under a face in the face review queue (`JerseyNumberReviewThumbnail`),
    /// keyed by [`shirt_crop_id`].
    Shirt,
    /// The face review card's main face with room around it (`FaceFrameThumbnail`), keyed by
    /// the face id.
    FaceFrame,
}

/// The crop key of a shirt number the face review queue shows.
pub(crate) fn shirt_crop_id(hint: &crate::face_review_jersey::JerseyHint) -> String {
    let b = &hint.number_box;
    format!("{}|{:.4},{:.4},{:.4},{:.4}", hint.photo, b.x, b.y, b.w, b.h)
}

/// One crop to cut: what kind, its key, the photo's file name and the box.
struct CropRequest {
    kind: CropKind,
    id: String,
    file: String,
    rect: crate::jersey_data::VisionRect,
}

impl CropRequest {
    fn number(kind: CropKind, d: &NumberDetection) -> Self {
        Self {
            kind,
            id: d.id.clone(),
            file: crate::jersey_data::file_name_of_url(&d.image_url).to_string(),
            rect: d.bounding_box,
        }
    }
}

/// A decision in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueAction {
    Confirm,
    Reject,
    /// ⇧⌫ on a number nobody on the team sheet wears: every reading of it.
    RejectSameNumber,
    Side(TeamSide),
    SwitchTeam,
}

/// The queue's number field (`NumberCorrectionButton` popover): 0–99.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberField {
    pub detection_id: String,
    pub text: String,
    /// Opened with E/C/⏎: the number is selected, so typing replaces it.
    pub select_all: bool,
}

impl NumberField {
    pub fn parsed(&self) -> Option<u32> {
        parse_number(&self.text)
    }

    pub fn type_char(&mut self, c: char, max_len: usize) {
        if self.select_all {
            self.text.clear();
            self.select_all = false;
        }
        if self.text.chars().count() < max_len {
            self.text.push(c);
        }
    }

    pub fn backspace(&mut self) {
        if self.select_all {
            self.text.clear();
            self.select_all = false;
        } else {
            self.text.pop();
        }
    }
}

/// A 0–99 jersey number, or `None`.
pub(crate) fn parse_number(s: &str) -> Option<u32> {
    s.trim().parse::<u32>().ok().filter(|n| *n <= 99)
}

/// A small dialog over the face workspace (SwiftUI alerts and the team sheet).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JerseyPrompt {
    /// "Assign Jersey Number" (blank clears).
    AssignNumber { group: GroupId, field: NumberField },
    /// "Correct Number" for a number tile.
    CorrectNumber { file_name: String, field: NumberField },
    /// "Name from Team Sheet…": number or name, ↑↓ through the matches.
    TeamSheet { group: GroupId, field: NumberField, index: usize },
}

impl JerseyPrompt {
    pub fn field_mut(&mut self) -> &mut NumberField {
        match self {
            JerseyPrompt::AssignNumber { field, .. }
            | JerseyPrompt::CorrectNumber { field, .. }
            | JerseyPrompt::TeamSheet { field, .. } => field,
        }
    }

    pub fn field(&self) -> &NumberField {
        match self {
            JerseyPrompt::AssignNumber { field, .. }
            | JerseyPrompt::CorrectNumber { field, .. }
            | JerseyPrompt::TeamSheet { field, .. } => field,
        }
    }
}

/// Jersey entries of the face workspace's menus.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JerseyMenuAction {
    /// "Match Setup…" in the face view's ⋯ menu (SwiftUI PR #189).
    OpenMatchSetup,
    ResolveNames,
    DeleteJerseyData,
    MergeByNumbers,
    AssignNumber(GroupId),
    ClearManualNumber(GroupId),
    /// Name the group after the roster player wearing the number on that side.
    NameFromRoster { group: GroupId, number: u32, side: Option<TeamSide> },
    NameFromTeamSheet(GroupId),
    NameAsStaff { group: GroupId, name: String },
    SetExcluded { group: GroupId, excluded: bool },
    PreviewNumber(String),
    CorrectNumber(String),
    MoveNumber { detection: String, group: GroupId },
    RemoveNumber(String),
    /// "Remove player (reject numbers)" on a confirmed player card.
    RemovePlayer(Vec<String>),
    /// "Remember Player for Future Matches".
    RememberPlayer(GroupId),
}

/// The jersey session being written to `face_data.json` on a worker thread.
struct BackgroundSave {
    folder: PathBuf,
    started_baseline: DiskBaseline,
    thumbnails: Vec<FaceId>,
    thumbnail_deletions: Vec<FaceId>,
    session_revision: Option<u64>,
    /// The session's group edits in this snapshot, replayed on the file as it is now when
    /// another app changed it meanwhile.
    group_edits: Vec<crate::jersey_review::GroupEdit>,
    handle: std::thread::JoinHandle<std::io::Result<DiskBaseline>>,
}

/// What the match's order depends on (`MatchSetupKey`): teams, sheets and sides.
type SetupKey = (Option<String>, Option<String>, Option<String>, Option<String>, bool);

/// Sports UI state of the face workspace (`app.sports.ui`).
pub(crate) struct JerseyUi {
    pub queue: ReviewQueueShellState,
    /// The active card's claim id (`focusedID`).
    pub focus: Option<String>,
    /// After the match setup changed, the top card stays active until the user acts.
    pub follows_top: bool,
    setup_key: Option<SetupKey>,
    pub number_field: Option<NumberField>,
    /// The card whose missing player is being named for the team sheet (`namingPlayerForID`).
    pub player_naming: Option<PlayerNaming>,
    pub prompt: Option<JerseyPrompt>,
    /// The queue as shown, and how many items the browser's filters hide.
    pub groups: Rc<Vec<ReviewPhotoGroup>>,
    /// The queue in its live order (`sportsReviewPhotoGroups`).
    live_groups: Rc<Vec<ReviewPhotoGroup>>,
    /// The queue's order when the active card got focus, kept while it stays active
    /// (`heldLayout`): correcting a number or switching its team can sort the card into another
    /// section, and the list moving under the card being worked on is confusing. It re-sorts
    /// once the focus moves on.
    held: Option<(String, Vec<crate::jersey_review::ReviewGroupLayout>)>,
    pub hidden_by_filter: usize,
    queue_key: Option<u64>,
    pub visible: bool,
    pub crops: ImageLru<(CropKind, String), Arc<RenderImage>>,
    /// The number's box inside its context crop, top-left normalised.
    pub highlights: HashMap<String, VisionRect>,
    crop_cache: Option<Arc<NumberCropCache>>,
    crops_in_flight: bool,
    save: Option<BackgroundSave>,
    save_again: bool,
    /// The face database has jersey changes not yet written.
    pub db_dirty: bool,
    /// A finished scan's summary, posted once its last save is done.
    scan_summary: Option<(String, bool)>,
    /// "Scan Jerseys Only" / "Scan Faces + Jerseys": scan jerseys after this folder's face scan.
    pub pending_after_faces: Option<PathBuf>,
    pub synced: Option<(u64, u64)>,
    /// The number the loupe marks (opened from the queue or a tile).
    pub loupe_highlight: Option<String>,
    /// Confirmed numbers shown after each group's faces, by group id (uppercase).
    pub tile_numbers: Rc<HashMap<String, Vec<NumberDetection>>>,
    pub group_numbers: Rc<HashMap<String, u32>>,
    numbers_key: Option<u64>,
    /// Bumped when the number tiles change, for the grid's card cache.
    pub numbers_revision: u64,
    pub selected_number: Option<String>,
    /// Group edits applied to `face_db` in memory and not yet on disk.
    pub unsaved_group_edits: Vec<crate::jersey_review::GroupEdit>,
}

impl Default for JerseyUi {
    fn default() -> Self {
        Self {
            queue: ReviewQueueShellState::load(crate::jersey_data::settings::REVIEW_SIDEBAR_WIDTH, None),
            focus: None,
            follows_top: false,
            setup_key: None,
            number_field: None,
            player_naming: None,
            prompt: None,
            groups: Rc::new(Vec::new()),
            live_groups: Rc::new(Vec::new()),
            held: None,
            hidden_by_filter: 0,
            queue_key: None,
            visible: false,
            crops: ImageLru::new(CROP_LIMIT),
            highlights: HashMap::new(),
            crop_cache: None,
            crops_in_flight: false,
            save: None,
            save_again: false,
            db_dirty: false,
            scan_summary: None,
            pending_after_faces: None,
            synced: None,
            loupe_highlight: None,
            tile_numbers: Rc::new(HashMap::new()),
            group_numbers: Rc::new(HashMap::new()),
            numbers_key: None,
            numbers_revision: 0,
            selected_number: None,
            unsaved_group_edits: Vec::new(),
        }
    }
}

impl JerseyUi {
    pub fn items(&self) -> impl Iterator<Item = &ReviewItem> {
        self.groups.iter().flat_map(|g| g.items.iter())
    }

    pub fn item_ids(&self) -> Vec<String> {
        self.items().map(|i| i.detection.id.clone()).collect()
    }

    pub fn focused_item(&self) -> Option<&ReviewItem> {
        let focus = self.focus.as_deref()?;
        self.items().find(|i| i.detection.id == focus)
    }

    /// The live queue's fingerprint, for caches built from the same numbers.
    pub fn queue_key_value(&self) -> Option<u64> {
        self.queue_key
    }

    pub fn crop(&self, kind: CropKind, id: &str) -> Option<Arc<RenderImage>> {
        self.crops.get(&(kind, id.to_string())).cloned()
    }

    /// The photo-group index holding `id` (the list's row for scrolling).
    fn row_of(&self, id: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.items.iter().any(|i| i.detection.id == id))
    }
}

/// `nextFocus(after:in:)`: the next card, else the previous, else none.
pub(crate) fn next_focus(ids: &[String], decided: &str) -> Option<String> {
    let Some(i) = ids.iter().position(|id| id == decided) else { return ids.first().cloned() };
    ids.get(i + 1).or_else(|| i.checked_sub(1).and_then(|p| ids.get(p))).cloned()
}

/// Where confirming `item` puts it, marked in the grid (SwiftUI `reviewTarget(for:)`).
pub(crate) fn review_target_for(session: &ReviewSession, item: &ReviewItem) -> Option<ReviewTarget> {
    let plan = if item.can_confirm() { session.jersey_group_plan(&item.detection) } else { None };
    let group = |id: &str| FaceId::parse(id);
    match plan {
        Some(JerseyGroupPlan::Existing { group_id }) => Some(ReviewTarget::Group { id: group(&group_id)?, note: None }),
        Some(JerseyGroupPlan::MoveFace { group_id, .. }) => {
            Some(ReviewTarget::Group { id: group(&group_id)?, note: Some(tr!("+ this face").into()) })
        }
        Some(JerseyGroupPlan::NameGroup { group_id, name }) => {
            Some(ReviewTarget::Group { id: group(&group_id)?, note: Some(format!("→ {name}")) })
        }
        Some(JerseyGroupPlan::NewGroup { face_id, name }) => Some(ReviewTarget::NewGroup { name, face: FaceId::parse(&face_id)? }),
        Some(JerseyGroupPlan::NewPlayer { name }) => Some(ReviewTarget::NewPlayer { name }),
        None => {
            let face = item.detection.associated_face_id.as_deref()?;
            let gid = session.data.face(face)?.group_id.clone()?;
            Some(ReviewTarget::Group { id: group(&gid)?, note: None })
        }
    }
}

/// A cheap fingerprint of what the queue is built from.
fn queue_fingerprint(session: &ReviewSession) -> u64 {
    let mut h = DefaultHasher::new();
    for d in &session.data.number_detections {
        d.id.hash(&mut h);
        d.number.hash(&mut h);
        d.claim_state.map(|s| s as u8).hash(&mut h);
        d.resolved_player_name.hash(&mut h);
        d.manual_team_side.map(|s| s.raw_value()).hash(&mut h);
        d.team_side.map(|s| s.raw_value()).hash(&mut h);
        d.associated_face_id.hash(&mut h);
        d.number_confidence.to_bits().hash(&mut h);
    }
    session.ambiguous.hash(&mut h);
    for g in &session.data.groups {
        g.id.hash(&mut h);
        g.name.hash(&mut h);
    }
    match &session.photo_scope {
        Some(scope) => {
            scope.len().hash(&mut h);
            let mut x = 0u64;
            for name in scope {
                let mut e = DefaultHasher::new();
                name.hash(&mut e);
                x ^= e.finish();
            }
            x.hash(&mut h);
        }
        None => usize::MAX.hash(&mut h),
    }
    session.roster.as_ref().is_some_and(|r| r.is_ready()).hash(&mut h);
    session.user_edit_revision.hash(&mut h);
    h.finish()
}

fn setup_key(roster: Option<&crate::match_roster::MatchRoster>) -> SetupKey {
    let updated = |t: Option<&crate::teams::Team>| t.and_then(|t| t.updated_at).map(|d| d.to_rfc3339());
    (
        roster.and_then(|r| r.home_team_id.clone()),
        roster.and_then(|r| r.away_team_id.clone()),
        updated(roster.and_then(|r| r.home_team_snapshot.as_ref())),
        updated(roster.and_then(|r| r.away_team_snapshot.as_ref())),
        roster.is_some_and(|r| r.cluster_flipped),
    )
}

/// RGBA → GPU image.
fn rgba_to_render_image(image: &image::RgbaImage) -> Option<Arc<RenderImage>> {
    let (w, h, bgra) = crate::decoder::dynamic_to_bgra8(&image::DynamicImage::ImageRgba8(image.clone()));
    bgra8_to_render_image(w, h, bgra).map(Arc::new)
}

/// The jersey pass's saver (S8): for the displayed folder the session goes into `face_db` in
/// memory, and `dirty` asks for a background save; another folder gets a reserved
/// read-modify-write here. Numbers alone never create face data.
pub(crate) fn stage_jersey_session(
    session: &mut ReviewSession,
    face_db: &mut crate::faces::FaceDatabase,
    unsaved: &mut Vec<crate::jersey_review::GroupEdit>,
    displayed: Option<&Path>,
    dirty: &mut bool,
) -> anyhow::Result<crate::jersey_data::SaveOutcome> {
    use crate::jersey_data::SaveOutcome;
    if displayed != Some(session.data.folder.as_path()) {
        return Ok(match crate::jersey_review::save_session_to_folder(session)? {
            Some(_) => SaveOutcome::Saved,
            None => SaveOutcome::NoFaceData,
        });
    }
    let changed = apply_session_keeping_edits(session, face_db, unsaved);
    if crate::jersey_data::is_empty_new_face_data(face_db) {
        return Ok(SaveOutcome::NoFaceData);
    }
    crate::jersey_review::note_session_saved(session);
    *dirty |= changed;
    Ok(SaveOutcome::Saved)
}

/// [`stage_jersey_session`]'s in-memory step, keeping the group edits it applies until they
/// are on disk.
pub(crate) fn apply_session_keeping_edits(
    session: &mut ReviewSession,
    face_db: &mut crate::faces::FaceDatabase,
    unsaved: &mut Vec<crate::jersey_review::GroupEdit>,
) -> bool {
    unsaved.extend(session.pending_group_edits.iter().cloned());
    crate::jersey_review::apply_session_to_face_database(session, face_db)
}

impl PhotoApp {
    // ── Lens ────────────────────────────────────────────────────────────────────────────────

    /// Whether the face workspace shows the Sports lens (SwiftUI `activeLens == .sports`).
    pub(crate) fn sports_lens_active(&self) -> bool {
        self.face_db.swift.active_lens.as_deref() == Some(SPORTS_LENS) && self.sports_lens_available()
    }

    /// The open folder has jersey numbers (SwiftUI `folderHasJerseyData`).
    pub(crate) fn folder_has_jersey_data(&self) -> bool {
        self.jersey_review_session().is_some_and(|s| s.data.has_jersey_data())
    }

    /// A jersey pass runs for the open folder.
    pub(crate) fn jersey_scanning_here(&self) -> bool {
        self.sports.jersey_pass.as_ref().is_some_and(|p| Some(&p.session.data.folder) == self.current_dir.as_ref())
    }

    /// The Sports lens is offered once the folder has numbers or is being scanned for them.
    pub(crate) fn sports_lens_available(&self) -> bool {
        self.folder_has_jersey_data() || self.jersey_scanning_here()
    }

    /// Switch lens and remember it in the folder's face data (`lensDidChange`).
    pub(crate) fn set_face_lens(&mut self, lens: &'static str, cx: &mut Context<Self>) {
        if self.face_db.swift.active_lens.as_deref() == Some(lens) {
            return;
        }
        self.face_db.swift.active_lens = Some(lens.to_string());
        if let Some(session) = self.jersey_review_session_mut() {
            session.data.active_lens = Some(lens.to_string());
        }
        self.face_db.note_data_change();
        self.sports.ui.db_dirty = true;
        self.sports.ui.number_field = None;
        self.request_jersey_save(cx);
        cx.notify();
    }

    // ── Tick ────────────────────────────────────────────────────────────────────────────────

    /// Keeps the jersey queue, number tiles and crops current. Called from the face
    /// workspace's tick while the group grid shows.
    pub(super) fn jersey_workspace_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Back from the loupe: the number opened there is no longer marked.
        self.sports.ui.loupe_highlight = None;
        self.sync_jersey_session_if_faces_changed(cx);
        let sports = self.sports_lens_active();
        self.refresh_jersey_numbers(sports);
        self.refresh_jersey_queue();
        let visible = sports && self.jersey_queue_should_show();
        if visible != self.sports.ui.visible {
            self.sports.ui.visible = visible;
            if visible {
                // The queue takes the keyboard when it appears, unless someone is typing.
                if self.sports.ui.items().next().is_some() && self.active_input.is_none() {
                    self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
                }
            } else {
                self.jersey_queue_did_close();
            }
        }
        if visible {
            self.sync_jersey_focus();
            self.sync_jersey_review_target();
            if self.sports.ui.queue.settle_active_row() {
                window.request_animation_frame();
            }
        }
        self.load_jersey_crops(cx);
    }

    /// Faces or groups changed in the face manager: bring the session in step.
    fn sync_jersey_session_if_faces_changed(&mut self, cx: &mut Context<Self>) {
        let key = (self.face_db.data_revision, self.face_db.user_edit_revision);
        if self.sports.ui.synced == Some(key) {
            return;
        }
        if self.sync_jersey_session_with_face_db() {
            self.sports.ui.db_dirty = true;
            self.request_jersey_save(cx);
        }
        self.sports.ui.synced = Some((self.face_db.data_revision, self.face_db.user_edit_revision));
        self.sports.ui.queue_key = None;
    }

    /// SwiftUI shows the sidebar while it has items, a last decision, a match to set up, a
    /// running scan, or numbers hidden by the browser's filters.
    pub(crate) fn jersey_queue_should_show(&self) -> bool {
        let ui = &self.sports.ui;
        ui.items().next().is_some()
            || self.jersey_review_session().is_some_and(|s| s.last_step().is_some())
            || self.jersey_needs_match()
            || self.jersey_scanning_here()
            || ui.hidden_by_filter > 0
    }

    /// Numbers can't be matched to players before the teams are chosen.
    pub(crate) fn jersey_needs_match(&self) -> bool {
        !self.sports.match_roster.as_ref().is_some_and(|r| r.is_ready())
            && (self.folder_has_jersey_data() || self.jersey_scanning_here())
    }

    fn refresh_jersey_queue(&mut self) {
        let Some(session) = self.jersey_review_session() else {
            if !self.sports.ui.groups.is_empty() {
                self.sports.ui.groups = Rc::new(Vec::new());
                self.sports.ui.live_groups = Rc::new(Vec::new());
            }
            self.sports.ui.held = None;
            self.sports.ui.hidden_by_filter = 0;
            self.sports.ui.queue_key = None;
            return;
        };
        let key = queue_fingerprint(session);
        let live_changed = self.sports.ui.queue_key != Some(key);
        if live_changed {
            let groups = session.photo_groups();
            let shown: usize = groups.iter().map(|g| g.items.len()).sum();
            let hidden = if session.photo_scope.is_some() {
                session.all_photo_groups().iter().map(|g| g.items.len()).sum::<usize>().saturating_sub(shown)
            } else {
                0
            };
            self.sports.ui.live_groups = Rc::new(groups);
            self.sports.ui.hidden_by_filter = hidden;
            self.sports.ui.queue_key = Some(key);
        }
        // The order shown: held while the active card stays active, except after a match
        // setup, when the queue follows the re-sort to the top item (`displayedGroups`).
        let ui = &mut self.sports.ui;
        let holds = !ui.follows_top && ui.focus.is_some() && ui.held.as_ref().map(|(f, _)| f) == ui.focus.as_ref();
        if !holds {
            ui.held = ui.focus.clone().map(|f| (f, crate::jersey_review::layout_of(&ui.live_groups)));
            if !Rc::ptr_eq(&ui.groups, &ui.live_groups) {
                ui.groups = ui.live_groups.clone();
            }
        } else if live_changed && let Some((_, layout)) = &ui.held {
            ui.groups = Rc::new(crate::jersey_review::arranged(&ui.live_groups, layout));
        }
    }

    /// `onChange(of: review.map(\.id))` and `onChange(of: matchSetupKey)`.
    fn sync_jersey_focus(&mut self) {
        let key = setup_key(self.sports.match_roster.as_ref());
        let ids = self.sports.ui.item_ids();
        if self.sports.ui.setup_key.as_ref() != Some(&key) {
            let first_time = self.sports.ui.setup_key.is_none();
            self.sports.ui.setup_key = Some(key);
            if !first_time {
                self.sports.ui.follows_top = true;
                self.set_jersey_focus(ids.first().cloned());
                return;
            }
        }
        let focus = self.sports.ui.focus.clone();
        if self.sports.ui.follows_top && self.sports.ui.number_field.is_none() && self.sports.ui.player_naming.is_none() {
            if ids.first() != focus.as_ref() {
                self.set_jersey_focus(ids.first().cloned());
            }
        } else if focus.as_ref().is_none_or(|f| !ids.contains(f)) {
            self.set_jersey_focus(ids.first().cloned());
        }
    }

    /// Moves the active card; the grid follows unless the faces have the keyboard.
    pub(super) fn set_jersey_focus(&mut self, id: Option<String>) {
        if self.sports.ui.focus == id {
            return;
        }
        if self.sports.ui.number_field.as_ref().is_some_and(|f| Some(&f.detection_id) != id.as_ref()) {
            self.sports.ui.number_field = None;
        }
        if self.sports.ui.player_naming.as_ref().is_some_and(|n| Some(&n.detection_id) != id.as_ref()) {
            self.sports.ui.player_naming = None;
        }
        self.sports.ui.focus = id.clone();
        if let Some(row) = id.as_deref().and_then(|i| self.sports.ui.row_of(i)) {
            self.sports.ui.queue.keep_row_in_view(row);
        }
        if self.face_ws.keyboard_area != FaceKeyboardArea::Faces {
            self.reveal_jersey_target();
        }
    }

    /// Scrolls the grid to where confirming the active card puts it (`revealFocusedGroup`).
    pub(super) fn reveal_jersey_target(&mut self) {
        let target = self.jersey_review_target();
        if let Some(ReviewTarget::Group { id, .. }) = target {
            self.reveal_review_group(id);
        }
    }

    fn jersey_review_target(&self) -> Option<ReviewTarget> {
        let session = self.jersey_review_session()?;
        let item = self.sports.ui.focused_item()?;
        review_target_for(session, item)
    }

    /// The grid marks the target; the clean feed shows the active card's photo.
    fn sync_jersey_review_target(&mut self) {
        let collapsed = self.sports.ui.queue.collapsed && self.sports.ui.items().next().is_some();
        let wanted = if collapsed { None } else { self.jersey_review_target() };
        if self.face_ws.review_target != wanted {
            self.face_ws.review_target = wanted;
        }
        let path = self
            .sports
            .ui
            .focused_item()
            .and_then(|i| Some(self.current_dir.as_ref()?.join(crate::jersey_data::file_name_of_url(&i.detection.image_url))));
        match path {
            Some(p) if !collapsed => self.set_review_preview(p, JERSEY_REVIEW_OWNER),
            _ => self.clear_review_preview(JERSEY_REVIEW_OWNER),
        }
    }

    /// The queue went away (`onDisappear`): the keyboard goes back to the faces, nothing is
    /// marked, and the clean feed stops showing its photo.
    fn jersey_queue_did_close(&mut self) {
        self.sports.ui.number_field = None;
        self.sports.ui.player_naming = None;
        if self.face_ws.keyboard_area == FaceKeyboardArea::Queue && !self.sports_lens_active() {
            // The face queue takes over in the Face lens.
        } else if self.face_ws.keyboard_area == FaceKeyboardArea::Queue {
            self.face_ws.keyboard_area = FaceKeyboardArea::Faces;
        }
        if !matches!(self.face_ws.review_target, None) {
            self.face_ws.review_target = None;
        }
        self.clear_review_preview(JERSEY_REVIEW_OWNER);
    }

    /// The face workspace is not showing the grid.
    pub(super) fn jersey_workspace_left(&mut self) {
        if self.sports.ui.visible {
            self.sports.ui.visible = false;
            self.jersey_queue_did_close();
        }
    }

    /// The jersey queue has the keyboard.
    pub(crate) fn jersey_queue_has_keys(&self) -> bool {
        self.mode == ViewMode::Faces
            && self.expanded_face_cluster.is_none()
            && self.sports.ui.visible
            && self.face_ws.keyboard_area == FaceKeyboardArea::Queue
            && (self.sports.ui.items().next().is_some() || self.sports.ui.number_field.is_some())
    }

    /// The photo the jersey queue's expanded card shows, for the face workspace's photo loads.
    pub(super) fn jersey_wanted_photo(&self) -> Option<String> {
        if !self.sports.ui.visible {
            return None;
        }
        self.sports.ui.focused_item().map(|i| crate::jersey_data::file_name_of_url(&i.detection.image_url))
    }

    // ── Decisions ───────────────────────────────────────────────────────────────────────────

    /// Answer the card `id` and move on (`confirm`, `reject`, `rejectSameNumber`, `assign`,
    /// `switchTeam`).
    pub(super) fn jersey_decide(&mut self, id: &str, action: QueueAction, cx: &mut Context<Self>) {
        let items: Vec<ReviewItem> = self.sports.ui.items().cloned().collect();
        let Some(item) = items.iter().find(|i| i.detection.id == id).cloned() else { return };
        let ids: Vec<String> = items.iter().map(|i| i.detection.id.clone()).collect();
        let next = match action {
            QueueAction::SwitchTeam => Some(id.to_string()),
            QueueAction::RejectSameNumber => {
                if item.reason != ReviewReason::NotOnTeamSheet {
                    return;
                }
                let others: Vec<String> = items
                    .iter()
                    .filter(|i| {
                        i.detection.id == id
                            || i.reason != ReviewReason::NotOnTeamSheet
                            || i.detection.number != item.detection.number
                    })
                    .map(|i| i.detection.id.clone())
                    .collect();
                next_focus(&others, id)
            }
            _ => next_focus(&ids, id),
        };
        let Some(session) = self.jersey_review_session_mut() else { return };
        match action {
            QueueAction::Confirm => {
                if !item.can_confirm() {
                    return;
                }
                session.confirm(id);
            }
            QueueAction::Reject => session.reject(id),
            QueueAction::RejectSameNumber => session.reject_unlisted_numbers(item.detection.number),
            QueueAction::Side(side) => {
                if item.reason != ReviewReason::AmbiguousSide {
                    return;
                }
                session.assign_side(side, id);
            }
            QueueAction::SwitchTeam => {
                session.switch_team(id);
            }
        }
        self.sports.ui.follows_top = false;
        // Switching team keeps the card active, so the queue holds its order under it.
        if action != QueueAction::SwitchTeam {
            self.sports.ui.focus = None;
        }
        self.after_jersey_edit(cx);
        self.set_jersey_focus(next);
        self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
        cx.notify();
    }

    /// ⌘Z / Undo: returns to the number that was put back.
    pub(super) fn jersey_undo(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.jersey_review_session_mut() else { return };
        let Some(id) = session.undo() else { return };
        self.after_jersey_edit(cx);
        if self.sports.ui.items().any(|i| i.detection.id == id) {
            self.sports.ui.focus = None;
            self.set_jersey_focus(Some(id));
        }
        self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
        cx.notify();
    }

    pub(crate) fn jersey_can_undo_with_keyboard(&self) -> bool {
        self.sports_lens_active()
            && self.sports.ui.number_field.is_none()
            && self.sports.ui.player_naming.is_none()
            && self.sports.ui.prompt.is_none()
            && self.jersey_review_session().is_some_and(ReviewSession::can_undo_with_keyboard)
    }

    /// Opens the number field on card `id`: with the number selected, or with a typed digit.
    pub(super) fn open_jersey_number_field(&mut self, id: &str, typed: Option<char>) {
        let Some(item) = self.sports.ui.items().find(|i| i.detection.id == id) else { return };
        let mut field = NumberField {
            detection_id: id.to_string(),
            text: item.detection.number.to_string(),
            select_all: true,
        };
        if let Some(c) = typed {
            field.text = c.to_string();
            field.select_all = false;
        }
        self.sports.ui.follows_top = false;
        self.set_jersey_focus(Some(id.to_string()));
        self.sports.ui.number_field = Some(field);
        self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
    }

    /// Set: correct the number (it goes back to the queue with the matching player).
    pub(super) fn commit_jersey_number_field(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.sports.ui.number_field.take() else { return };
        let Some(number) = field.parsed() else { return };
        if let Some(session) = self.jersey_review_session_mut() {
            session.correct_number(&field.detection_id, number);
        }
        self.after_jersey_edit(cx);
        // Keeps the active card in view as the cards above it come and go.
        if let Some(row) = self.sports.ui.row_of(&field.detection_id) {
            self.sports.ui.queue.keep_row_in_view(row);
        }
        cx.notify();
    }

    /// A session edit: the face data follows in memory at once (so the grid shows it) and is
    /// written in the background.
    pub(crate) fn after_jersey_edit(&mut self, cx: &mut Context<Self>) {
        if self.sync_jersey_session_with_face_db() {
            self.sports.ui.db_dirty = true;
        }
        self.sports.ui.synced = Some((self.face_db.data_revision, self.face_db.user_edit_revision));
        self.sports.ui.queue_key = None;
        self.sports.ui.numbers_key = None;
        self.refresh_jersey_queue();
        self.request_jersey_save(cx);
    }

    /// Open the number's photo in the loupe with the number marked (F19).
    pub(super) fn open_number_photo(&mut self, detection_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self
            .jersey_review_session()
            .and_then(|s| s.data.detection(detection_id))
            .map(|d| crate::jersey_data::file_name_of_url(&d.image_url))
        else {
            return;
        };
        self.sports.ui.loupe_highlight = Some(detection_id.to_string());
        self.open_photo_by_filename_in_loupe(&name, window, cx);
    }

    // ── Number tiles and group numbers (S15) ────────────────────────────────────────────────

    fn refresh_jersey_numbers(&mut self, sports: bool) {
        let key = {
            let mut h = DefaultHasher::new();
            sports.hash(&mut h);
            if sports && let Some(s) = self.jersey_review_session() {
                queue_fingerprint(s).hash(&mut h);
                for g in &s.data.groups {
                    g.face_ids.len().hash(&mut h);
                    g.manual_number.hash(&mut h);
                    g.excluded_from_person_shown.hash(&mut h);
                    g.known_person_id.hash(&mut h);
                }
                for f in &s.data.faces {
                    f.jersey.jersey_number.hash(&mut h);
                }
            }
            self.face_min_quality.to_bits().hash(&mut h);
            setup_key(self.sports.match_roster.as_ref()).hash(&mut h);
            h.finish()
        };
        if self.sports.ui.numbers_key == Some(key) {
            return;
        }
        self.sports.ui.numbers_key = Some(key);
        let (tiles, numbers) = match self.jersey_review_session().filter(|_| sports) {
            Some(session) => {
                let review = &self.faces_core.review;
                let db = &self.face_db;
                let visible = |f: &crate::jersey_data::JerseyFace| {
                    FaceId::parse(&f.id).and_then(|id| db.detection(id)).is_some_and(|d| review.is_visible(d))
                };
                let tiles = crate::jersey_faces::confirmed_numbers_by_group(&session.data, &visible);
                let roster = self.sports.match_roster.as_ref();
                let numbers = crate::jersey_faces::group_numbers(&session.data, roster, &|m| session.display_name(m));
                (
                    tiles.into_iter().map(|(k, v)| (k.to_ascii_uppercase(), v)).collect(),
                    numbers.into_iter().map(|(k, v)| (k.to_ascii_uppercase(), v)).collect(),
                )
            }
            None => (HashMap::new(), HashMap::new()),
        };
        if *self.sports.ui.tile_numbers != tiles {
            self.sports.ui.tile_numbers = Rc::new(tiles);
            self.sports.ui.numbers_revision = self.sports.ui.numbers_revision.wrapping_add(1);
        }
        self.sports.ui.group_numbers = Rc::new(numbers);
    }

    /// Confirmed numbers shown after a group's faces.
    pub(crate) fn number_tiles_for(&self, group: GroupId) -> Vec<String> {
        self.sports
            .ui
            .tile_numbers
            .get(&group.to_string().to_ascii_uppercase())
            .map(|v| v.iter().map(|d| d.id.clone()).collect())
            .unwrap_or_default()
    }

    pub(crate) fn tile_number(&self, id: &str) -> Option<NumberDetection> {
        self.sports.ui.tile_numbers.values().flatten().find(|d| d.id == id).cloned()
    }

    /// The group's number badge (Sports lens only).
    pub(crate) fn group_number(&self, group: GroupId) -> Option<u32> {
        if !self.sports_lens_active() {
            return None;
        }
        self.sports.ui.group_numbers.get(&group.to_string().to_ascii_uppercase()).copied()
    }

    /// Roster players wearing `number` (`rosterMatches(forNumber:)`).
    pub(crate) fn roster_matches_for(&self, number: u32) -> Vec<crate::jersey_resolve::RosterNumberMatch> {
        let Some(roster) = self.sports.match_roster.as_ref() else { return Vec::new() };
        let session = self.jersey_review_session();
        crate::jersey_resolve::roster_matches(roster, number, &|m| match session {
            Some(s) => s.display_name(m),
            None => m.name.clone(),
        })
    }

    // ── Menu actions ────────────────────────────────────────────────────────────────────────

    pub(super) fn run_jersey_menu_action(&mut self, action: JerseyMenuAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            JerseyMenuAction::OpenMatchSetup => self.open_match_setup(cx),
            JerseyMenuAction::ResolveNames => {
                self.sync_jersey_session_with_face_db();
                if let Some(s) = self.jersey_review_session_mut() {
                    s.resolve(false);
                }
                self.after_jersey_edit(cx);
            }
            JerseyMenuAction::DeleteJerseyData => self.confirm_delete_jersey_data(window, cx),
            JerseyMenuAction::MergeByNumbers => self.merge_groups_by_numbers(cx),
            JerseyMenuAction::AssignNumber(group) => {
                let current = self
                    .face_db
                    .cluster(group)
                    .and_then(|c| c.extra.get("manualNumber").and_then(|v| v.as_u64()))
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                self.sports.ui.prompt = Some(JerseyPrompt::AssignNumber {
                    group,
                    field: NumberField { detection_id: String::new(), text: current, select_all: true },
                });
            }
            JerseyMenuAction::ClearManualNumber(group) => self.set_group_manual_number(group, None, cx),
            JerseyMenuAction::NameFromRoster { group, number, side } => self.name_group_from_roster(group, number, side, cx),
            JerseyMenuAction::RememberPlayer(group) => {
                self.remember_player(group, cx);
            }
            JerseyMenuAction::NameFromTeamSheet(group) => {
                let text = self.group_number(group).map(|n| n.to_string()).unwrap_or_default();
                self.sports.ui.prompt = Some(JerseyPrompt::TeamSheet {
                    group,
                    field: NumberField { detection_id: String::new(), text, select_all: true },
                    index: 0,
                });
            }
            JerseyMenuAction::NameAsStaff { group, name } => {
                if self.face_db.name_group(group, &name, None) {
                    self.save_face_db_logged();
                }
            }
            JerseyMenuAction::SetExcluded { group, excluded } => self.set_group_excluded(group, excluded, cx),
            JerseyMenuAction::PreviewNumber(id) => self.open_number_photo(&id, window, cx),
            JerseyMenuAction::CorrectNumber(id) => {
                let Some(d) = self.tile_number(&id) else { return };
                self.sports.ui.prompt = Some(JerseyPrompt::CorrectNumber {
                    file_name: crate::jersey_data::file_name_of_url(&d.image_url),
                    field: NumberField { detection_id: id, text: d.number.to_string(), select_all: true },
                });
            }
            JerseyMenuAction::MoveNumber { detection, group } => {
                if let Some(s) = self.jersey_review_session_mut() {
                    s.bind_number_detection(&detection, &group.to_string());
                }
                self.after_jersey_edit(cx);
            }
            JerseyMenuAction::RemoveNumber(id) => {
                if let Some(s) = self.jersey_review_session_mut() {
                    s.reject(&id);
                }
                self.after_jersey_edit(cx);
            }
            JerseyMenuAction::RemovePlayer(ids) => {
                if let Some(s) = self.jersey_review_session_mut() {
                    s.recording_step(crate::jersey_review::ReviewAction::Rejected, &ids, |s| {
                        for id in &ids {
                            s.reject(id);
                        }
                    });
                }
                self.after_jersey_edit(cx);
            }
        }
        cx.notify();
    }

    /// Commit the open dialog.
    pub(super) fn commit_jersey_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.sports.ui.prompt.clone() else { return };
        match prompt {
            JerseyPrompt::AssignNumber { group, field } => {
                let text = field.text.trim();
                let number = if text.is_empty() {
                    None
                } else {
                    match parse_number(text) {
                        Some(n) => Some(n),
                        None => return,
                    }
                };
                self.sports.ui.prompt = None;
                self.set_group_manual_number(group, number, cx);
            }
            JerseyPrompt::CorrectNumber { field, .. } => {
                let Some(number) = field.parsed() else { return };
                self.sports.ui.prompt = None;
                if let Some(s) = self.jersey_review_session_mut() {
                    s.correct_number(&field.detection_id, number);
                }
                self.after_jersey_edit(cx);
            }
            JerseyPrompt::TeamSheet { group, field, index } => {
                let Some(entry) = self.team_sheet_target(&field.text, index) else { return };
                self.sports.ui.prompt = None;
                self.name_group_from_sheet_entry(group, &entry, cx);
            }
        }
        cx.notify();
    }

    /// The team sheet (`teamSheet()`).
    pub(crate) fn jersey_team_sheet(&self) -> Option<crate::match_roster::TeamSheet> {
        self.sports.match_roster.as_ref().map(crate::match_roster::TeamSheet::new)
    }

    /// The entry Return assigns for `text` (`target`).
    pub(crate) fn team_sheet_target(&self, text: &str, index: usize) -> Option<crate::match_roster::TeamSheetEntry> {
        let sheet = self.jersey_team_sheet()?;
        let matches = sheet.matches(text);
        if matches.is_empty() {
            return None;
        }
        Some(matches[index.min(matches.len() - 1)].clone())
    }

    /// Name the group as a team-sheet entry; players link their Known Person.
    pub(super) fn name_group_from_sheet_entry(
        &mut self,
        group: GroupId,
        entry: &crate::match_roster::TeamSheetEntry,
        cx: &mut Context<Self>,
    ) {
        let player = self.sports.match_roster.as_ref().and_then(|r| {
            r.teams()
                .into_iter()
                .flat_map(|t| t.members.iter())
                .find(|m| entry.id.ends_with(&m.id) && entry.number.is_some())
                .cloned()
        });
        match player {
            Some(p) => self.name_group_from_player(group, &p, cx),
            None => {
                if self.face_db.name_group(group, entry.name.trim(), None) {
                    self.save_face_db_logged();
                }
            }
        }
    }

    fn name_group_from_player(&mut self, group: GroupId, player: &crate::teams::TeamMember, cx: &mut Context<Self>) {
        let name = match self.jersey_review_session() {
            Some(s) => s.display_name(player),
            None => player.name.clone(),
        };
        let person = player.known_person_id.as_deref().and_then(FaceId::parse);
        if self.face_db.name_group(group, name.trim(), person) {
            self.save_face_db_logged();
        }
        cx.notify();
    }

    /// `nameGroup(_:fromNumber:side:)`.
    fn name_group_from_roster(&mut self, group: GroupId, number: u32, side: Option<TeamSide>, cx: &mut Context<Self>) {
        let Some(roster) = self.sports.match_roster.clone() else { return };
        let side = if roster.effective_mode() == crate::match_roster::MatchMode::Event { Some(TeamSide::Home) } else { side };
        if let crate::jersey_resolve::Resolution::Resolved(player, _) = crate::jersey_resolve::resolve(number, side, &roster) {
            let player = player.clone();
            self.name_group_from_player(group, &player, cx);
        }
    }

    /// `setManualNumber(_:forGroup:)`: display only, never written to Person Shown.
    fn set_group_manual_number(&mut self, group: GroupId, number: Option<u32>, cx: &mut Context<Self>) {
        let id = group.to_string();
        if let Some(s) = self.jersey_review_session_mut() {
            s.set_manual_number(&id, number);
            self.after_jersey_edit(cx);
        } else if let Some(c) = self.face_db.clusters.iter_mut().find(|c| c.id == group) {
            match number {
                Some(n) => {
                    c.extra.insert("manualNumber".into(), serde_json::Value::from(n));
                }
                None => {
                    c.extra.remove("manualNumber");
                }
            }
            self.face_db.note_user_edit();
            self.save_face_db_logged();
        }
    }

    /// `setExcludedFromPersonShown`: excluding a group rejects the numbers read on its faces.
    fn set_group_excluded(&mut self, group: GroupId, excluded: bool, cx: &mut Context<Self>) {
        self.face_db.set_ignored(group, excluded);
        if excluded && self.filter_face_cluster == Some(group) {
            self.filter_face_cluster = None;
        }
        let faces: HashSet<String> = self
            .face_db
            .cluster(group)
            .map(|c| c.face_ids.iter().map(|f| f.to_string()).collect())
            .unwrap_or_default();
        let mut changed = false;
        if excluded && let Some(session) = self.jersey_review_session_mut() {
            for d in session.data.number_detections.iter_mut() {
                if d.associated_face_id.as_deref().is_some_and(|f| faces.contains(&f.to_ascii_uppercase())) {
                    d.claim_state = Some(crate::jersey_data::NumberClaimState::Rejected);
                    changed = true;
                }
            }
            let ids: HashSet<String> = session
                .data
                .number_detections
                .iter()
                .filter(|d| d.associated_face_id.as_deref().is_some_and(|f| faces.contains(&f.to_ascii_uppercase())))
                .map(|d| d.id.clone())
                .collect();
            session.ambiguous.retain(|a| !ids.contains(a));
            session.note_other_user_edit();
        }
        if changed {
            self.after_jersey_edit(cx);
        }
        self.save_face_db_logged();
    }

    /// "Delete Jersey Data…" (SwiftUI `deleteJerseyDataAlert`).
    fn confirm_delete_jersey_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            tr!("Delete Jersey Data?"),
            Some(tr!(
                "This removes every jersey number found in this folder and your confirm, reject and correct decisions for them. Faces, groups, names and the match setup are kept, and names already written to photos stay. Scan Jerseys Only reads the numbers again."
            )),
            &[gpui::PromptButton::cancel(tr!("Cancel")), gpui::PromptButton::new(tr!("Delete Jersey Data"))],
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
                app.delete_jersey_data(cx);
            });
        })
        .detach();
    }

    /// `deleteJerseyData(for:)`.
    pub(crate) fn delete_jersey_data(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else { return };
        if self.jersey_scanning_here() || (self.is_scanning_faces && self.face_scan_dir == self.current_dir) {
            self.status_message = tr!("Jersey data can't be deleted while the folder is being scanned.").to_string();
            cx.notify();
            return;
        }
        self.settle_background_face_save();
        // Pending group edits reach the faces first; then the numbers go.
        self.sync_jersey_session_with_face_db();
        crate::jersey_data::remove_jersey_data(&mut self.face_db);
        let data = crate::jersey_data::from_face_database(&dir, &self.face_db);
        let session = ReviewSession::new(data, self.sports.match_roster.clone());
        self.sports.review = Some(session);
        self.sports.ui.number_field = None;
        self.sports.ui.player_naming = None;
        self.sports.ui.focus = None;
        self.sports.ui.queue_key = None;
        self.sports.ui.numbers_key = None;
        if self.save_face_db_logged() {
            self.status_message = tr!("Deleted this folder's jersey data").to_string();
        }
        cx.notify();
    }

    /// "Delete Face Data…" / "Delete Face & Jersey Data…" (`deleteFaceData(for:)`, S21):
    /// everything in `.face_data` goes except the match setup and the legacy mission plan,
    /// then the folder shows as never scanned. False (with the error shown) when it failed.
    pub(crate) fn delete_folder_face_data(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(dir) = self.current_dir.clone() else { return false };
        self.settle_background_face_save();
        self.sports.ui.db_dirty = false;
        self.sports.ui.save_again = false;
        self.sports.ui.unsaved_group_edits.clear();
        if let Err(e) = crate::face_data_store::delete_face_data(&dir) {
            self.status_message = tr!("Failed to delete face data: %@", e);
            self.log_activity(self.status_message.clone(), true);
            return false;
        }
        self.face_db = crate::faces::FaceDatabase::new_for_absent_file();
        for (_, image) in self.face_avatars.drain() {
            cx.drop_image(image, None);
        }
        for (_, image) in self.face_detection_avatars.drain() {
            cx.drop_image(image, None);
        }
        self.selected_face_detections.clear();
        self.filter_face_cluster = None;
        let mut session =
            ReviewSession::new(crate::jersey_data::from_face_database(&dir, &self.face_db), self.sports.match_roster.clone());
        session.resolve(true);
        self.sports.review = Some(session);
        self.reset_face_workspace(cx);
        true
    }

    /// "Merge by Numbers" (SwiftUI `jerseyMergePlan`, S25).
    fn merge_groups_by_numbers(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.jersey_review_session() else { return };
        let plan = crate::jersey_faces::jersey_merge_plan(&session.data);
        let mut merged = 0;
        for m in &plan {
            let (Some(source), Some(target)) = (FaceId::parse(&m.source), FaceId::parse(&m.target)) else { continue };
            if self.face_db.cluster(source).is_some() && self.face_db.cluster(target).is_some() {
                self.face_db.merge_clusters(source, target);
                merged += 1;
            }
        }
        self.status_message = match merged {
            0 => tr!("No groups share a jersey number and kit colour").to_string(),
            1 => tr!("Merged 1 group by jersey number").to_string(),
            n => tr!("Merged %lld groups by jersey number", n),
        };
        if merged > 0 {
            self.save_face_db_logged();
        }
        cx.notify();
    }

    // ── Outputs (S16) ───────────────────────────────────────────────────────────────────────

    /// The custom variables for one photo of the open folder: `{number}` / `(number)` set to its
    /// trusted jersey numbers (`SportsCaptionNumberResolver`) when it has any (otherwise the
    /// custom `number` variable, if any, stays the fallback), and the match variables
    /// (`{team1}`, `{team2}`, `{match}`, `{teamCategory…}`) from the folder's match setup, empty
    /// without one (SwiftUI `VariableMetadataResolver`, PR #189).
    pub(crate) fn photo_custom_vars(&self, file_name: &str) -> Option<BTreeMap<String, String>> {
        let mut vars = self.custom_vars.clone();
        crate::sports_match_variables::SportsMatchVariables::from_roster(self.sports.match_roster.as_ref())
            .insert_into(&mut vars);
        let number = self
            .jersey_review_session()
            .map(|session| {
                crate::jersey_faces::caption_number_value(&session.data, file_name, self.sports.match_roster.as_ref())
            })
            .unwrap_or_default();
        if !number.is_empty() {
            vars.retain(|k, _| !k.eq_ignore_ascii_case("number"));
            vars.insert("number".to_string(), number);
        }
        Some(vars)
    }

    // ── Scans (S8) ──────────────────────────────────────────────────────────────────────────

    /// "Scan Jerseys Only" (`addJerseyNumbers`): scan new photos for faces first, then read
    /// numbers once that finishes (not after a cancelled face scan).
    pub(crate) fn add_jersey_numbers(&mut self, force_full_faces: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else { return };
        if force_full_faces {
            self.face_db.scanned_photos.clear();
        }
        // Only new photos get faces first; with none, the numbers are read straight away.
        self.scan_faces_in_folder_with(!force_full_faces, window, cx);
        if self.is_scanning_faces && self.face_scan_dir.as_ref() == Some(&dir) {
            self.sports.ui.pending_after_faces = Some(dir);
        } else {
            self.scan_jerseys_only(window, cx);
        }
    }

    /// The face scan of `dir` ended: start the jersey pass it was waiting for.
    pub(crate) fn face_scan_finished_for_jerseys(&mut self, dir: &Path, cancelled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.sports.ui.pending_after_faces.as_deref() != Some(dir) {
            return;
        }
        self.sports.ui.pending_after_faces = None;
        if !cancelled && self.current_dir.as_deref() == Some(dir) {
            self.scan_jerseys_only(window, cx);
        }
    }

    /// "Scan Jerseys Only" is offered once the folder's faces are scanned
    /// (`canAddJerseyNumbers`).
    pub(crate) fn can_add_jersey_numbers(&self) -> bool {
        let Some(dir) = self.current_dir.as_deref() else { return false };
        let data = crate::jersey_data::from_face_database(dir, &self.face_db);
        crate::jersey_scan::can_add_jersey_numbers(&data)
    }

    // ── Saving off the UI thread (S8) ───────────────────────────────────────────────────────

    /// Save the jersey session soon: during a scan the pass saves on its own schedule.
    pub(crate) fn request_jersey_save(&mut self, cx: &mut Context<Self>) {
        if self.jersey_scanning_here() {
            return;
        }
        self.start_background_face_save(cx);
    }

    /// Write the displayed folder's face data (with the jersey session applied) on a worker
    /// thread. One save at a time; edits made meanwhile are written by a follow-up save.
    pub(crate) fn start_background_face_save(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else { return };
        if self.sports.ui.save.is_some() {
            self.sports.ui.save_again = true;
            return;
        }
        if self.sync_jersey_session_with_face_db() {
            self.sports.ui.db_dirty = true;
        }
        let session_dirty = self.jersey_review_session().is_some_and(|s| s.has_unsaved_changes);
        if !self.sports.ui.db_dirty && !session_dirty {
            return;
        }
        if crate::jersey_data::is_empty_new_face_data(&self.face_db) {
            // Numbers alone never create face data.
            return;
        }
        self.sports.ui.db_dirty = false;
        let mut snapshot = self.face_db.clone();
        let save = BackgroundSave {
            folder: dir.clone(),
            started_baseline: self.face_db.disk_baseline.clone(),
            thumbnails: self.face_db.pending_thumbnails.iter().map(|(id, _)| *id).collect(),
            thumbnail_deletions: self.face_db.pending_thumbnail_deletions.clone(),
            session_revision: self.jersey_review_session().map(|s| s.user_edit_revision),
            group_edits: std::mem::take(&mut self.sports.ui.unsaved_group_edits),
            handle: std::thread::spawn(move || {
                snapshot.save(&dir)?;
                Ok(snapshot.disk_baseline)
            }),
        };
        self.sports.ui.save = Some(save);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(25)).await;
                let Ok(done) = this.update(cx, |app, cx| app.poll_background_face_save(cx)) else { break };
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    /// Finish the background save if it is done; true when none is running any more.
    fn poll_background_face_save(&mut self, cx: &mut Context<Self>) -> bool {
        match &self.sports.ui.save {
            None => return true,
            Some(s) if !s.handle.is_finished() => return false,
            Some(_) => {}
        }
        if let Some(save) = self.sports.ui.save.take() {
            self.finish_background_face_save(save);
        }
        if std::mem::take(&mut self.sports.ui.save_again) {
            self.start_background_face_save(cx);
        }
        self.post_scan_summary_if_saved();
        cx.notify();
        self.sports.ui.save.is_none()
    }

    /// Wait for a running background save (before any other write or reload of the face
    /// data), so saves never race each other's disk baseline.
    pub(crate) fn settle_background_face_save(&mut self) {
        if let Some(save) = self.sports.ui.save.take() {
            self.finish_background_face_save(save);
            self.post_scan_summary_if_saved();
        }
    }

    /// Before the folder changes: wait for a running save and write what is still pending, on
    /// this thread.
    pub(crate) fn flush_background_face_saves(&mut self) {
        self.settle_background_face_save();
        let again = std::mem::take(&mut self.sports.ui.save_again);
        if self.sync_jersey_session_with_face_db() {
            self.sports.ui.db_dirty = true;
        }
        if !(again || self.sports.ui.db_dirty) || crate::jersey_data::is_empty_new_face_data(&self.face_db) {
            return;
        }
        let Some(dir) = self.current_dir.clone() else { return };
        self.sports.ui.db_dirty = false;
        match self.face_db.save(&dir) {
            Ok(()) => {
                self.sports.ui.unsaved_group_edits.clear();
                if let Some(session) = self.jersey_review_session_mut() {
                    crate::jersey_review::note_session_saved(session);
                }
            }
            Err(e) if crate::face_data_store::is_changed_on_disk(&e) => {
                self.save_jersey_session_on_changed_disk(Vec::new());
            }
            Err(e) => {
                self.status_message = tr!("Failed to save face data: %@", e);
                self.log_activity(self.status_message.clone(), true);
            }
        }
        self.post_scan_summary_if_saved();
    }

    fn finish_background_face_save(&mut self, save: BackgroundSave) {
        let result = save.handle.join().unwrap_or_else(|_| Err(std::io::Error::other("the save thread panicked")));
        let displayed = self.current_dir.as_deref() == Some(save.folder.as_path());
        match result {
            Ok(baseline) => {
                if displayed && self.face_db.disk_baseline == save.started_baseline {
                    self.face_db.disk_baseline = baseline;
                    self.face_db.pending_thumbnails.retain(|(id, _)| !save.thumbnails.contains(id));
                    self.face_db.pending_thumbnail_deletions.retain(|id| !save.thumbnail_deletions.contains(id));
                }
                let revision = save.session_revision;
                if displayed
                    && let Some(session) = self.jersey_review_session_mut()
                    && Some(session.user_edit_revision) == revision
                {
                    crate::jersey_review::note_session_saved(session);
                }
            }
            Err(e) if displayed && crate::face_data_store::is_changed_on_disk(&e) => {
                // Another app changed the file: apply the session to it as it is now.
                self.save_jersey_session_on_changed_disk(save.group_edits);
            }
            Err(e) => {
                let mut edits = save.group_edits;
                edits.append(&mut self.sports.ui.unsaved_group_edits);
                self.sports.ui.unsaved_group_edits = edits;
                self.sports.ui.db_dirty = true;
                self.status_message = tr!("Failed to save face data: %@", e);
                self.log_activity(self.status_message.clone(), true);
                if let Some((summary, _)) = self.sports.ui.scan_summary.as_mut() {
                    *summary = tr!("Failed to save jersey numbers: %@", e);
                }
            }
        }
    }

    /// The scan's summary, once its numbers are on disk.
    pub(crate) fn defer_scan_summary(&mut self, summary: String, is_error: bool) {
        self.sports.ui.scan_summary = Some((summary, is_error));
        self.post_scan_summary_if_saved();
    }

    fn post_scan_summary_if_saved(&mut self) {
        if self.sports.ui.save.is_some() {
            return;
        }
        if let Some((summary, is_error)) = self.sports.ui.scan_summary.take() {
            self.status_message = summary.clone();
            self.log_activity(summary, is_error);
        }
    }

    // ── Crops ───────────────────────────────────────────────────────────────────────────────

    fn load_jersey_crops(&mut self, cx: &mut Context<Self>) {
        if self.sports.ui.crops_in_flight {
            return;
        }
        let Some(dir) = self.current_dir.clone() else { return };
        let mut wanted: Vec<CropRequest> = Vec::new();
        if self.sports.ui.visible {
            let items: Vec<&ReviewItem> = self.sports.ui.items().collect();
            let focus = self.sports.ui.focus.as_deref();
            let at = focus.and_then(|f| items.iter().position(|i| i.detection.id == f)).unwrap_or(0);
            if let Some(item) = items.get(at) {
                wanted.push(CropRequest::number(CropKind::Context, &item.detection));
            }
            let lo = at.saturating_sub(THUMB_WINDOW);
            let hi = (at + THUMB_WINDOW + 1).min(items.len());
            for item in &items[lo..hi] {
                wanted.push(CropRequest::number(CropKind::Thumb, &item.detection));
            }
            if let Some(step) = self.jersey_review_session().and_then(|s| s.last_step())
                && let Some(change) = step.changes.first()
            {
                wanted.push(CropRequest::number(CropKind::Thumb, &change.after));
            }
        }
        if self.sports_lens_active() {
            let view = self.face_ws.grid_scroll.bounds();
            let top = -f32::from(self.face_ws.grid_scroll.offset().y) - 400.0;
            let bottom = top + f32::from(view.size.height) + 800.0;
            for (i, card) in self.face_ws.cards.iter().enumerate() {
                if card.numbers.is_empty() {
                    continue;
                }
                let Some(rect) = self.face_ws.layout.rects.get(i) else { continue };
                if !rect.intersects_rows(top, bottom) {
                    continue;
                }
                for id in card.displayed_numbers(&self.face_ws.expanded) {
                    if let Some(d) = self.tile_number(id) {
                        wanted.push(CropRequest::number(CropKind::Tile, &d));
                    }
                }
            }
        }
        wanted.extend(self.face_review_crop_requests());
        let ui = &mut self.sports.ui;
        let missing: Vec<CropRequest> = wanted
            .into_iter()
            .filter(|r| {
                let key = (r.kind, r.id.clone());
                if ui.crops.contains(&key) {
                    ui.crops.touch(&key);
                    return false;
                }
                !ui.crops.failed.contains(&key)
            })
            .take(24)
            .collect();
        if missing.is_empty() {
            return;
        }
        let cache = ui
            .crop_cache
            .get_or_insert_with(|| {
                let decoder = self.decoder.clone();
                Arc::new(NumberCropCache::new(Arc::new(move |path: &Path, max: u32| {
                    Ok(decoder.load_preview_dynamic(path, max)?.to_rgba8())
                })))
            })
            .clone();
        ui.crops_in_flight = true;
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    missing
                        .into_iter()
                        .map(|r| {
                            let path = dir.join(&r.file);
                            let plain = |c: Option<Arc<image::RgbaImage>>| c.and_then(|c| Some((rgba_to_render_image(&c)?, None)));
                            let made = match r.kind {
                                CropKind::Context => cache
                                    .context_crop(&path, r.rect)
                                    .and_then(|c| Some((rgba_to_render_image(&c.image)?, Some(c.highlight)))),
                                CropKind::Thumb | CropKind::Shirt => plain(cache.crop(&path, r.rect)),
                                CropKind::Tile => plain(cache.tile(&path, r.rect)),
                                CropKind::FaceFrame => {
                                    plain(cache.face_frame(&path, r.rect, crate::jersey_crops::FACE_FRAME_SIDE))
                                }
                            };
                            ((r.kind, r.id), made)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let ui = &mut app.sports.ui;
                ui.crops_in_flight = false;
                for (key, made) in made {
                    match made {
                        Some((image, highlight)) => {
                            if let Some(h) = highlight {
                                ui.highlights.insert(key.1.clone(), h);
                            }
                            for old in ui.crops.insert(key, image) {
                                cx.drop_image(old, None);
                            }
                        }
                        None => {
                            ui.crops.failed.insert(key);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The active face review card's shirt number and framed main face.
    fn face_review_crop_requests(&self) -> Vec<CropRequest> {
        let mut wanted = Vec::new();
        let Some(item) = self.face_ws.focused_item() else { return wanted };
        if !self.face_ws.queue_has_content(false) {
            return wanted;
        }
        if let Some(hint) = crate::face_review_text::shown_shirt(item) {
            wanted.push(CropRequest {
                kind: CropKind::Shirt,
                id: shirt_crop_id(hint),
                file: hint.photo.clone(),
                rect: hint.number_box,
            });
        }
        if let Some(face) = self.review_subject_faces(item).first()
            && let Some(d) = self.face_db.detection(*face)
        {
            let b = d.bbox;
            wanted.push(CropRequest {
                kind: CropKind::FaceFrame,
                id: face.to_string(),
                file: d.photo_name.clone(),
                rect: crate::jersey_data::VisionRect::new(
                    f64::from(b.x),
                    f64::from(1.0 - b.y - b.h),
                    f64::from(b.w),
                    f64::from(b.h),
                ),
            });
        }
        wanted
    }

    /// A folder change: drop the crops and the queue state.
    pub(crate) fn reset_jersey_ui(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.sports.ui;
        for image in ui.crops.clear() {
            cx.drop_image(image, None);
        }
        ui.highlights.clear();
        ui.focus = None;
        ui.number_field = None;
        ui.player_naming = None;
        ui.prompt = None;
        ui.queue_key = None;
        ui.numbers_key = None;
        ui.synced = None;
        ui.setup_key = None;
        ui.follows_top = false;
        ui.held = None;
        ui.selected_number = None;
        ui.loupe_highlight = None;
        ui.crop_cache = None;
    }

    /// Wraps a jersey action as a face menu action.
    pub(crate) fn jersey_menu(action: JerseyMenuAction) -> FaceMenuAction {
        FaceMenuAction::Jersey(action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn next_focus_is_the_next_card_else_the_previous() {
        let list = ids(&["a", "b", "c"]);
        assert_eq!(next_focus(&list, "a").as_deref(), Some("b"));
        assert_eq!(next_focus(&list, "c").as_deref(), Some("b"), "the last card goes back one");
        assert_eq!(next_focus(&ids(&["a"]), "a"), None);
        assert_eq!(next_focus(&list, "gone").as_deref(), Some("a"));
    }

    #[test]
    fn number_field_types_over_its_selection_and_caps_two_digits() {
        let mut f = NumberField { detection_id: "x".into(), text: "17".into(), select_all: true };
        f.type_char('4', 2);
        assert_eq!(f.text, "4");
        f.type_char('2', 2);
        f.type_char('9', 2);
        assert_eq!(f.parsed(), Some(42));
        f.backspace();
        assert_eq!(f.text, "4");
        let mut g = NumberField { detection_id: "x".into(), text: "7".into(), select_all: true };
        g.backspace();
        assert_eq!(g.text, "", "backspace clears a selected number");
        assert_eq!(parse_number("100"), None);
        assert_eq!(parse_number(" 0 "), Some(0));
    }

    #[test]
    fn review_targets_follow_the_group_plan() {
        use crate::jersey_data::{FaceJersey, FolderJerseyData, JerseyFace, JerseyGroup, NumberClaimState};
        let gid = "00000000-0000-0000-0000-000000000010";
        let fid = "00000000-0000-0000-0000-000000000001";
        let mut data = FolderJerseyData::empty(Path::new("/synthetic-queue"));
        data.faces.push(JerseyFace {
            id: fid.to_ascii_uppercase(),
            file_name: "a.jpg".into(),
            face_rect: VisionRect::new(0.1, 0.5, 0.2, 0.2),
            group_id: Some(gid.to_ascii_uppercase()),
            jersey: FaceJersey::default(),
            decisions: Default::default(),
        });
        data.groups.push(JerseyGroup {
            id: gid.to_ascii_uppercase(),
            name: None,
            face_ids: vec![fid.to_ascii_uppercase()],
            ..Default::default()
        });
        let mut d = NumberDetection::new(
            crate::swift_url::file_url_string(Path::new("/synthetic-queue/a.jpg"), false),
            9,
            0.9,
            VisionRect::new(0.1, 0.2, 0.1, 0.1),
        );
        d.associated_face_id = Some(fid.to_ascii_uppercase());
        d.claim_state = Some(NumberClaimState::Suggested);
        data.number_detections.push(d.clone());
        let session = ReviewSession::new(data, None);

        // Nothing to confirm (no name): the face's group is marked, without a note.
        let item = ReviewItem { detection: d.clone(), reason: ReviewReason::NotOnTeamSheet };
        assert_eq!(
            review_target_for(&session, &item),
            Some(ReviewTarget::Group { id: FaceId::parse(gid).unwrap(), note: None })
        );
        // A named claim on that unnamed lone group names it.
        let mut named = d.clone();
        named.resolved_player_name = Some("Nora Mørk".into());
        let item = ReviewItem { detection: named, reason: ReviewReason::UnconfirmedFace };
        match review_target_for(&session, &item) {
            Some(ReviewTarget::Group { note: Some(note), .. }) => assert_eq!(note, "→ Nora Mørk"),
            Some(ReviewTarget::NewGroup { name, .. }) => assert_eq!(name, "Nora Mørk"),
            other => panic!("unexpected target {other:?}"),
        }
        // A number without a face for a player without a group: a new player.
        let mut lone = d;
        lone.associated_face_id = None;
        lone.resolved_player_name = Some("Ida".into());
        let item = ReviewItem { detection: lone, reason: ReviewReason::NumberOnly };
        assert_eq!(review_target_for(&session, &item), Some(ReviewTarget::NewPlayer { name: "Ida".into() }));
    }
}
