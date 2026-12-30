//! Sports state for the open folder: its match setup (SwiftUI `MatchRoster`), the jersey review
//! session and the background jersey scan. Kept in one sub-struct so the sports engine touches
//! `PhotoApp` in one place.

use super::*;
use crate::jersey_data::{FaceDataSource, FolderJerseyData};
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

    /// Load the open folder's jersey numbers in the background, restore the jersey toggle and
    /// resolve the numbers against the match setup (not a user edit, like SwiftUI on open).
    pub(super) fn load_folder_jersey_state(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.sports.review.as_ref().is_some_and(|s| s.data.folder != dir) {
            self.sports.review = None;
        }
        cx.spawn_in(window, async move |this, cx| {
            let folder = dir.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move { jersey_scan::load_folder_for_pass(&folder) })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                if app.current_dir.as_ref() != Some(&dir) {
                    return;
                }
                let data = match loaded {
                    Ok(data) => data,
                    Err(e) => {
                        eprintln!("Could not read face data for jersey numbers in {}: {e}", dir.display());
                        return;
                    }
                };
                app.sports.jersey_choice.folder_loaded(&data);
                let mut session = ReviewSession::new(data, app.sports.match_roster.clone());
                session.resolve(true);
                app.sports.review = Some(session);
                cx.notify();
            });
        })
        .detach();
    }

    /// After the match setup changes: hand-picked sides referred to the old teams, so they are
    /// cleared when the teams or mode changed; then resolve and save (Save & Resolve).
    fn resolve_jersey_numbers_for_new_roster(&mut self) {
        let roster = self.sports.match_roster.clone();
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

    /// Save the open folder's review session where its faces live. SwiftUI folders get the
    /// numbers (and group changes) in `face_data.json`; Rust-only folders apply group changes
    /// to the face database and keep numbers in memory.
    pub(crate) fn save_jersey_review_session(&mut self) {
        let Some(session) = self.sports.review.as_mut() else { return };
        match session.data.source {
            FaceDataSource::SwiftFaceData => {
                if let Err(e) = crate::jersey_review::save_session_to_face_data(session) {
                    self.status_message = format!("Failed to save face data: {e}");
                }
            }
            _ => {
                let edits = session.take_group_edits();
                if !edits.is_empty() && self.current_dir.as_deref() == Some(session.data.folder.as_path()) {
                    crate::jersey_review::apply_group_edits_to_face_database(&mut self.face_db, &edits);
                    let view = crate::jersey_data::from_face_database(&session.data.folder, &self.face_db);
                    session.replace_faces_and_groups(view.faces, view.groups);
                    let _ = self.face_db.save(&session.data.folder);
                }
            }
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
            self.status_message = jersey_scan::not_scanned_message(&crate::jersey_ocr::OcrError::Unavailable.to_string());
            cx.notify();
            return;
        }
        // Start from what is on disk after any pending edit has reached it.
        self.save_jersey_review_session();
        let data: FolderJerseyData = match jersey_scan::load_folder_for_pass(&dir) {
            Ok(data) if data.source == FaceDataSource::SwiftFaceData => data,
            Ok(_) => crate::jersey_data::from_face_database(&dir, &self.face_db),
            Err(e) => {
                self.status_message = jersey_scan::not_scanned_message(&e.to_string());
                cx.notify();
                return;
            }
        };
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
                        done = app.handle_jersey_scan_events(batch);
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

    /// Feed worker events into the pass; returns true once it has finished.
    fn handle_jersey_scan_events(&mut self, events: Vec<ScanEvent>) -> bool {
        let cancelled = self.sports.jersey_scan_cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));
        let Some(pass) = self.sports.jersey_pass.as_mut() else { return true };
        let now = Instant::now();
        for event in events {
            pass.handle_event(event, cancelled, now);
        }
        if !pass.finished {
            if pass.should_save(now) {
                let _ = pass.save(now);
            }
            if !cancelled {
                self.activity_text = jersey_scan::progress_text(pass.processed, pass.total);
            }
            return false;
        }
        let completion = pass.finish(cancelled, now);
        let Some(pass) = self.sports.jersey_pass.take() else { return true };
        self.sports.jersey_scan_cancel = None;
        let found = pass.session.jersey_number_count();
        let folder = pass.session.data.folder.clone();
        self.sports.review = Some(pass.session);
        // Rust-only folders: group changes made during the scan go to the face database.
        if self.current_dir.as_deref() == Some(folder.as_path()) {
            self.save_jersey_review_session();
        }
        self.activity_text = "Idle".to_string();
        let summary = match completion.error_message() {
            Some(message) => message,
            None if completion.outcome == jersey_scan::ScanOutcome::Cancelled => {
                format!("Jersey scan cancelled: {} photo(s) read, {found} number(s) kept", completion.processed)
            }
            None => format!("Jersey scan complete: {found} number(s) in {} photo(s)", completion.processed),
        };
        let is_error = completion.persistence_error.is_some() || completion.failures > 0;
        self.status_message = summary.clone();
        self.log_activity(summary, is_error);
        true
    }
}
