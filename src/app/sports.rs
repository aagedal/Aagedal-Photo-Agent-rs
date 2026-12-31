//! Sports state for the open folder: its match setup (SwiftUI `MatchRoster`), the jersey review
//! session and the background jersey scan. Kept in one sub-struct so the sports engine touches
//! `PhotoApp` in one place.

use super::*;
use crate::jersey_data::{FolderJerseyData, SaveOutcome};
use crate::jersey_review::ReviewSession;
use crate::jersey_scan::{self, JerseyPass, JerseyScanChoice, ScanEvent};
use crate::match_roster::{self, MatchRoster};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct SportsState {
    /// The open folder's match setup, from its own `.face_data/match_roster.json`, its parent
    /// shoot folder's (RAW/JPEG subfolders), or derived in memory from a linked mission.
    pub(crate) match_roster: Option<MatchRoster>,
    /// The folder whose `match_roster.json` holds [`Self::match_roster`] (where saves go).
    /// `None` while the roster is only derived in memory.
    pub(crate) match_roster_owner: Option<PathBuf>,
    /// The jersey toggle, restored per folder like SwiftUI's `restoreJerseyScanChoice`.
    pub(crate) jersey_choice: JerseyScanChoice,
    /// The open folder's jersey numbers and review queue (outside a scan).
    pub(crate) review: Option<ReviewSession>,
    /// The running jersey pass; its session is the live review queue while it runs.
    pub(crate) jersey_pass: Option<JerseyPass>,
    pub(crate) jersey_scan_cancel: Option<Arc<AtomicBool>>,
    /// The open Match Setup sheet's draft (`None` while the sheet is closed).
    pub(crate) match_setup: Option<crate::match_setup::MatchSetupDraft>,
    /// The Sports lens UI: review queue, number tiles, background saves.
    pub(crate) ui: super::jersey_workspace::JerseyUi,
}

impl PhotoApp {
    /// Load the match setup for `dir` the way SwiftUI resolves it. Snapshots refresh from the
    /// live Teams library in memory; the file is only rewritten when the photographer saves.
    pub(super) fn load_folder_match_roster(&mut self, dir: &Path) {
        self.sports.match_roster = None;
        self.sports.match_roster_owner = None;
        if let Some((mut roster, owner)) = match_roster::load_for_folder(dir, &self.team_store) {
            roster.refresh_snapshots(&self.team_store);
            self.sports.match_roster = Some(roster);
            self.sports.match_roster_owner = Some(owner);
            return;
        }
        // A folder linked to a mission with attached teams resolves names from them until a
        // match setup is saved (SwiftUI seeds match_roster.json when the mission is linked).
        let team_ids = self
            .active_folder_mission_context
            .as_ref()
            .and_then(|c| self.mission_store.mission(&c.mission_id))
            .map(|m| m.match_team_ids.clone())
            .unwrap_or_default();
        self.sports.match_roster = MatchRoster::seeded(dir, &self.team_store, &team_ids);
    }

    /// Persist `roster` as the open folder's match setup (or its owning shoot folder's).
    /// Reports SwiftUI's message when the folder cannot be written.
    pub(super) fn save_folder_match_roster(&mut self, roster: MatchRoster) -> bool {
        let Some(folder) = self
            .sports
            .match_roster_owner
            .clone()
            .or_else(|| self.current_dir.clone())
        else {
            return false;
        };
        match match_roster::save(&folder, &roster) {
            Ok(saved) => {
                self.sports.match_roster = Some(saved);
                self.sports.match_roster_owner = Some(folder);
                self.resolve_jersey_numbers_for_new_roster();
                true
            }
            Err(e) => {
                self.sports.match_roster = Some(roster);
                self.status_message = format!(
                    "The match setup for this folder couldn't be saved, so it will be gone when you reopen the folder. {e}"
                );
                false
            }
        }
    }

    /// Seed `folder`'s match setup from a mission's attached teams, like SwiftUI does when a
    /// mission is linked to a folder or a shoot is ingested into it.
    pub(super) fn seed_match_roster_from_mission(&mut self, folder: &Path, team_ids: &[String]) {
        let Some(roster) = MatchRoster::seeded(folder, &self.team_store, team_ids) else {
            return;
        };
        let is_open_folder = self.current_dir.as_deref() == Some(folder);
        match match_roster::save(folder, &roster) {
            Ok(saved) if is_open_folder => {
                self.sports.match_roster = Some(saved);
                self.sports.match_roster_owner = Some(folder.to_path_buf());
            }
            Ok(_) => {}
            Err(e) => eprintln!("Could not save match setup for {}: {e}", folder.display()),
        }
    }
}

// -----------------------------------------------------------------------------
// Match Setup entry in the Teams drawer: SwiftUI's Sports-lens toolbar button ("Match Setup…"
// before a match is set, the match's name after), opening the sheet in `ui_match_setup`.
// -----------------------------------------------------------------------------

impl PhotoApp {
    pub(super) fn render_match_setup_card(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let has_folder = self.current_dir.is_some();
        let ready = self.sports.match_roster.as_ref().filter(|r| r.is_ready());
        let button = match ready {
            Some(roster) => div()
                .id("ms-open-match-setup")
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(rgb(0x282c38))
                .hover(|s| s.bg(rgb(0x323848)))
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .cursor_pointer()
                .tooltip(make_tooltip("Match setup: teams, sheets and shirt colours"))
                .child(format!("🏟 {}", crate::match_setup::match_label(roster))),
            None => div()
                .id("ms-open-match-setup")
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(rgb(ACCENT_BLUE))
                .hover(|s| s.bg(rgb(0x2563eb)))
                .text_xs()
                .text_color(rgb(0xffffff))
                .cursor_pointer()
                .tooltip(make_tooltip("Assign a team (or create one) to resolve jersey numbers into player names"))
                .child("Match Setup…"),
        }
        .on_click(cx.listener(|app, _, _, cx| app.open_match_setup(cx)));
        div()
            .p_2()
            .rounded_md()
            .bg(rgb(0x1f222a))
            .border_1()
            .border_color(rgb(0x2f3442))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(0x93c5fd))
                    .child("Match Setup"),
            )
            .child(if has_folder {
                button.into_any_element()
            } else {
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("Open a folder to set up its match.")
                    .into_any_element()
            })
            .into_any_element()
    }
}

// -----------------------------------------------------------------------------
// Jersey numbers: folder state, "Scan Jerseys Only", resolution. The API the face manager calls.
// -----------------------------------------------------------------------------

impl PhotoApp {
    /// The live jersey review session for the open folder (the running pass's while it scans).
    pub(crate) fn jersey_review_session(&self) -> Option<&ReviewSession> {
        let dir = self.current_dir.as_deref()?;
        match &self.sports.jersey_pass {
            Some(pass) if pass.session.data.folder == dir => Some(&pass.session),
            _ => self.sports.review.as_ref().filter(|s| s.data.folder == dir),
        }
    }

    pub(crate) fn jersey_review_session_mut(&mut self) -> Option<&mut ReviewSession> {
        let dir = self.current_dir.clone()?;
        if self.sports.jersey_pass.as_ref().is_some_and(|p| p.session.data.folder == dir) {
            return self.sports.jersey_pass.as_mut().map(|p| &mut p.session);
        }
        self.sports.review.as_mut().filter(|s| s.data.folder == dir)
    }

    /// Whether a jersey pass is running, and its progress.
    pub(crate) fn jersey_scan_progress(&self) -> Option<(usize, usize)> {
        self.sports.jersey_pass.as_ref().map(|p| (p.processed, p.total))
    }

    /// Read the open folder's jersey numbers from its face database (loaded just before),
    /// restore the jersey toggle and resolve the numbers against the match setup (not a user
    /// edit, like SwiftUI on open).
    pub(super) fn load_folder_jersey_state(&mut self, dir: PathBuf, _window: &mut Window, cx: &mut Context<Self>) {
        if self.sports.review.as_ref().is_some_and(|s| s.data.folder != dir) {
            self.sports.review = None;
        }
        let data = crate::jersey_data::from_face_database(&dir, &self.face_db);
        self.sports.jersey_choice.folder_loaded(&data);
        let mut session = ReviewSession::new(data, self.sports.match_roster.clone());
        session.resolve(true);
        self.sports.review = Some(session);
        cx.notify();
    }

    /// Bring the displayed folder's face database and its jersey session in step (in memory):
    /// the session's group edits and numbers go into the database, and the database's faces and
    /// groups (including edits made in the face manager) come back into the session.
    pub(super) fn sync_jersey_session_with_face_db(&mut self) -> bool {
        let Some(dir) = self.current_dir.clone() else { return false };
        let face_db = &mut self.face_db;
        let session = match self.sports.jersey_pass.as_mut() {
            Some(pass) if pass.session.data.folder == dir => &mut pass.session,
            _ => match self.sports.review.as_mut().filter(|s| s.data.folder == dir) {
                Some(session) => session,
                None => return false,
            },
        };
        super::jersey_workspace::apply_session_keeping_edits(session, face_db, &mut self.sports.ui.unsaved_group_edits)
    }

    /// A background save found `face_data.json` changed by another app: apply the session
    /// (with the group edits that save carried) to the file as it is now, and adopt it.
    pub(crate) fn save_jersey_session_on_changed_disk(&mut self, mut edits: Vec<crate::jersey_review::GroupEdit>) {
        let Some(dir) = self.current_dir.clone() else { return };
        edits.append(&mut self.sports.ui.unsaved_group_edits);
        let session = match self.sports.jersey_pass.as_mut() {
            Some(pass) if pass.session.data.folder == dir => &mut pass.session,
            _ => match self.sports.review.as_mut().filter(|s| s.data.folder == dir) {
                Some(session) => session,
                None => {
                    self.status_message = "Failed to save face data: it was changed by another app".to_string();
                    self.log_activity(self.status_message.clone(), true);
                    return;
                }
            },
        };
        edits.append(&mut session.pending_group_edits);
        session.pending_group_edits = edits;
        match crate::jersey_review::save_session_to_folder(session) {
            Ok(db) => {
                self.sports.ui.db_dirty = false;
                self.adopt_reloaded_face_db(db);
            }
            Err(e) => {
                self.sports.ui.db_dirty = true;
                self.status_message = format!("Failed to save face data: {e}");
                self.log_activity(self.status_message.clone(), true);
            }
        }
    }

    /// After the match setup changes: hand-picked sides referred to the old teams, so they are
    /// cleared when the teams or mode changed; then resolve and save (Save & Resolve).
    fn resolve_jersey_numbers_for_new_roster(&mut self) {
        let roster = self.sports.match_roster.clone();
        // Resolve against the groups and names the face manager has now.
        self.sync_jersey_session_with_face_db();
        let Some(session) = self.jersey_review_session_mut() else { return };
        // SwiftUI's setEventStartlist always clears them; setMatchTeams when the teams changed.
        let teams_changed = |a: &Option<MatchRoster>, b: &Option<MatchRoster>| {
            let key = |r: &Option<MatchRoster>| {
                r.as_ref().map(|r| (r.home_team_id.clone(), r.away_team_id.clone(), r.effective_mode()))
            };
            key(a) != key(b) || b.as_ref().is_some_and(|r| r.effective_mode() == crate::match_roster::MatchMode::Event)
        };
        if teams_changed(&session.roster, &roster) {
            session.clear_manual_team_sides();
        }
        session.roster = roster;
        session.resolve(false);
        if self.sports.jersey_pass.is_none() {
            self.save_jersey_review_session();
        }
    }

    /// Save the jersey review session (outside a scan) where its folder's faces live: the
    /// displayed folder's face database and its logged, reserved save; another folder through a
    /// reserved read-modify-write of its face data.
    pub(crate) fn save_jersey_review_session(&mut self) {
        self.settle_background_face_save();
        let Some(session) = self.sports.review.as_mut() else { return };
        let mut adopted = None;
        let result =
            persist_jersey_session(session, &mut self.face_db, self.current_dir.as_deref(), &mut adopted);
        self.adopt_reloaded_face_db(adopted);
        if let Err(e) = result {
            self.status_message = format!("Failed to save face data: {e}");
            self.log_activity(self.status_message.clone(), true);
        }
    }

    /// Take over the face database a save reloaded because another app changed the file.
    fn adopt_reloaded_face_db(&mut self, reloaded: Option<crate::faces::FaceDatabase>) {
        if let Some(db) = reloaded {
            self.face_db = db;
            self.log_activity("Face data changed on disk; reloaded it before saving jersey numbers", false);
        }
    }

    /// "Scan Jerseys Only": read jersey numbers in the open folder's photos, keeping face groups,
    /// names and earlier number decisions. Numbers appear in the review queue while it runs.
    pub(crate) fn scan_jerseys_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else { return };
        if self.sports.jersey_pass.is_some() || self.is_scanning_faces {
            self.status_message =
                "Jersey numbers were not scanned because another scan started. Try again when it has finished."
                    .to_string();
            cx.notify();
            return;
        }
        let recognizer = crate::jersey_ocr::default_recognizer();
        if !recognizer.is_available() {
            self.status_message =
                jersey_scan::not_scanned_message(&crate::jersey_ocr::unavailable_message(recognizer.as_ref()));
            self.log_activity(self.status_message.clone(), true);
            cx.notify();
            return;
        }
        // Start from the face data after any pending edit has reached it.
        self.save_jersey_review_session();
        let data: FolderJerseyData = crate::jersey_data::from_face_database(&dir, &self.face_db);
        let photos: Vec<(PathBuf, String)> =
            self.photos.iter().map(|p| (p.path.clone(), p.file_name.clone())).collect();
        let decoder = self.decoder.clone();
        let decode: jersey_scan::Decoder =
            Arc::new(move |path: &Path, max_edge: u32| Ok(decoder.load_preview_dynamic(path, max_edge)?.to_rgba8()));
        let handle = jersey_scan::start_scan(
            jersey_scan::scan_photos(&data, &photos),
            recognizer,
            decode,
            jersey_scan::ScanConfig::from_settings(),
        );
        let total = handle.total;
        let mut pass = JerseyPass::begin(data, self.sports.match_roster.clone(), total, Instant::now());
        if let Some(previous) = self.sports.review.take().filter(|s| s.data.folder == dir) {
            pass.session.known_person_names = previous.known_person_names;
            pass.session.photo_scope = previous.photo_scope;
        }
        self.sports.jersey_pass = Some(pass);
        self.sports.jersey_scan_cancel = Some(handle.cancel_flag());
        self.activity_text = jersey_scan::progress_text(0, total);
        self.status_message = jersey_scan::progress_text(0, total);
        self.log_activity(format!("Scanning jersey numbers in {total} photo(s)"), false);
        cx.notify();

        let events = Arc::new(Mutex::new(handle.events));
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let rx = Arc::clone(&events);
                let batch = cx
                    .background_executor()
                    .spawn(async move {
                        let Ok(rx) = rx.lock() else { return vec![ScanEvent::Finished] };
                        let mut out = Vec::new();
                        if let Ok(first) = rx.recv_timeout(Duration::from_millis(250)) {
                            out.push(first);
                            while let Ok(next) = rx.try_recv() {
                                out.push(next);
                            }
                        }
                        out
                    })
                    .await;
                let mut done = false;
                let alive = this
                    .update_in(cx, |app, _window, cx| {
                        done = app.handle_jersey_scan_events(batch, cx);
                        cx.notify();
                    })
                    .is_ok();
                if done || !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// Stop the running jersey pass; what was read is kept and saved.
    pub(crate) fn cancel_jersey_scan(&mut self) {
        if let Some(cancel) = &self.sports.jersey_scan_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Feed worker events into the pass; returns true once it has finished. The pass's saves
    /// go into the face data in memory and reach the disk on a worker thread (S8).
    fn handle_jersey_scan_events(&mut self, events: Vec<ScanEvent>, cx: &mut Context<Self>) -> bool {
        use super::jersey_workspace::stage_jersey_session;
        let cancelled = self.sports.jersey_scan_cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));
        let displayed = self.current_dir.clone();
        let face_db = &mut self.face_db;
        let unsaved = &mut self.sports.ui.unsaved_group_edits;
        let Some(pass) = self.sports.jersey_pass.as_mut() else { return true };
        let now = Instant::now();
        for event in events {
            pass.handle_event(event, cancelled, now);
        }
        let mut dirty = false;
        if !pass.finished {
            if pass.should_save(now) {
                let _ = pass.save(now, |s| stage_jersey_session(s, face_db, unsaved, displayed.as_deref(), &mut dirty));
            }
            let progress = jersey_scan::progress_text(pass.processed, pass.total);
            self.after_jersey_pass_save(dirty, false, cx);
            if !cancelled {
                self.activity_text = progress;
            }
            return false;
        }
        let completion =
            pass.finish(cancelled, now, |s| stage_jersey_session(s, face_db, unsaved, displayed.as_deref(), &mut dirty));
        let Some(pass) = self.sports.jersey_pass.take() else { return true };
        self.sports.jersey_scan_cancel = None;
        let found = pass.session.jersey_number_count();
        self.sports.review = Some(pass.session);
        self.activity_text = "Idle".to_string();
        let summary = match completion.error_message() {
            Some(message) => message,
            None if completion.outcome == jersey_scan::ScanOutcome::Cancelled => {
                format!("Jersey scan cancelled: {} photo(s) read, {found} number(s) kept", completion.processed)
            }
            None => format!("Jersey scan complete: {found} number(s) in {} photo(s)", completion.processed),
        };
        let is_error = completion.persistence_error.is_some() || completion.failures > 0;
        self.after_jersey_pass_save(dirty, true, cx);
        self.defer_scan_summary(summary, is_error);
        true
    }

    /// A pass save staged the session in `face_db`: write it in the background.
    fn after_jersey_pass_save(&mut self, dirty: bool, finished: bool, cx: &mut Context<Self>) {
        if dirty {
            self.sports.ui.db_dirty = true;
        }
        self.sports.ui.synced = Some((self.face_db.data_revision, self.face_db.user_edit_revision));
        if dirty || finished {
            self.start_background_face_save(cx);
        }
    }
}

/// Save a jersey session where its folder's faces live (SwiftUI persists the review into the
/// folder's `FolderFaceData`). For the displayed folder the session goes into `face_db`, which
/// is saved under its reservation; when another app changed `face_data.json` since it was read,
/// the session is applied to the file as it is now and that database is handed back in
/// `reloaded` for the caller to adopt (faces-core's scan-merge rule). Any other folder gets a
/// reserved read-modify-write. Numbers alone never create face data.
fn persist_jersey_session(
    session: &mut ReviewSession,
    face_db: &mut crate::faces::FaceDatabase,
    displayed: Option<&Path>,
    reloaded: &mut Option<crate::faces::FaceDatabase>,
) -> anyhow::Result<SaveOutcome> {
    use crate::jersey_review::{apply_session_to_face_database, note_session_saved, save_session_to_folder};
    let folder = session.data.folder.clone();
    if displayed != Some(folder.as_path()) {
        return Ok(match save_session_to_folder(session)? {
            Some(_) => SaveOutcome::Saved,
            None => SaveOutcome::NoFaceData,
        });
    }
    let edits = session.pending_group_edits.clone();
    let changed = apply_session_to_face_database(session, face_db);
    if crate::jersey_data::is_empty_new_face_data(face_db) {
        return Ok(SaveOutcome::NoFaceData);
    }
    if !changed {
        note_session_saved(session);
        return Ok(SaveOutcome::Saved);
    }
    match face_db.save(&folder) {
        Ok(()) => {
            note_session_saved(session);
            Ok(SaveOutcome::Saved)
        }
        Err(e) if crate::face_data_store::is_changed_on_disk(&e) => {
            session.pending_group_edits = edits;
            match save_session_to_folder(session)? {
                Some(db) => {
                    *reloaded = Some(db);
                    Ok(SaveOutcome::Saved)
                }
                None => Ok(SaveOutcome::NoFaceData),
            }
        }
        Err(e) => Err(e.into()),
    }
}
