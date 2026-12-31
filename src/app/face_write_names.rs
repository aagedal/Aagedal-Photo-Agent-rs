//! Write Names and the face names' Person Shown write status (SwiftUI PR #187 and #191,
//! `PersonShownWriteStatusViews.swift`): the orange "waiting" badge or green checkmark on the
//! face bar's button, the expanded face view's Write Names button, and the status line with a
//! compact Write Names under the empty review queue. Also the expanded face view hiding the
//! left sidebar while it is open (SwiftUI 1aab0f54).

use std::cell::RefCell;
use std::hash::{Hash, Hasher};

use super::*;
use gpui::AnyElement;
use crate::person_shown_status::{self, PersonShownWriteStatus};

const BADGE_ORANGE: u32 = 0xff9f0a;
const BADGE_GREEN: u32 = 0x22c55e;

/// State for this module, kept on `FacesCoreState` (`app.faces_core.write_names`).
#[derive(Default)]
pub(crate) struct WriteNamesState {
    /// `personShownWriteStatusCache`: (face-data revision, browser photos key, status).
    status_cache: RefCell<Option<(u64, u64, PersonShownWriteStatus)>>,
    /// The sidebar the expanded face view hid on opening, to show again on closing; cleared
    /// when the user shows the sidebar there (`navigationSplitViewVisibilityBeforeFaceManagement`).
    sidebar_before_face_management: Option<bool>,
    was_in_face_management: bool,
}

/// Where a Write Names button sits (SwiftUI `AppendNamesButton.Style`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteNamesStyle {
    /// The expanded face view's toolbar: icon and title.
    Toolbar,
    /// Under the empty review queue: smaller, title only.
    Compact,
}

impl PhotoApp {
    /// The write status of the browser's photos, memoized per face-data revision and photo
    /// list so every render can read it.
    pub(crate) fn person_shown_write_status(&self) -> PersonShownWriteStatus {
        if self.current_dir.is_none() || self.face_db.clusters.is_empty() {
            return PersonShownWriteStatus::EMPTY;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.photos.len().hash(&mut hasher);
        for photo in &self.photos {
            photo.file_name.hash(&mut hasher);
        }
        let photos_key = hasher.finish();
        let revision = self.face_db.data_revision;
        let cache = &self.faces_core.write_names.status_cache;
        if let Some((rev, key, status)) = *cache.borrow()
            && rev == revision
            && key == photos_key
        {
            return status;
        }
        let available = self.photos.iter().map(|p| person_shown_status::photo_key(&p.file_name)).collect();
        let status = PersonShownWriteStatus::compute(&self.face_db, &available);
        *cache.borrow_mut() = Some((revision, photos_key, status));
        status
    }

    /// Sports confirmed players Write Names writes (`hasConfirmedPlayersToAppend`). Their
    /// writes are not tracked, so they are never counted as written or pending.
    pub(crate) fn has_confirmed_players_to_append(&self) -> bool {
        self.sports_lens_active()
            && self.jersey_review_session().is_some_and(|s| {
                s.data.number_detections.iter().any(|d| {
                    d.effective_claim_state() == crate::jersey_data::NumberClaimState::Confirmed
                        && d.resolved_player_name.as_deref().is_some_and(|n| !n.is_empty())
                })
            })
    }

    /// Whether Write Names has anything to write (`canApplyAllNames`): named face groups, or
    /// confirmed jersey players with the Sports lens.
    pub(crate) fn can_apply_all_names(&self) -> bool {
        self.face_db.clusters.iter().any(|c| c.name.is_some() && !c.face_ids.is_empty())
            || self.has_confirmed_players_to_append()
    }

    pub(crate) fn scanning_faces_here(&self) -> bool {
        self.is_scanning_faces && self.face_scan_dir == self.current_dir
    }

    /// The face bar's Write Names tooltip, from the write status.
    pub(crate) fn face_bar_write_names_help(&self) -> String {
        self.person_shown_write_status()
            .append_help(self.scanning_faces_here(), self.has_confirmed_players_to_append())
    }

    /// Write Names from the expanded face view and the review queue: every browser photo.
    pub(crate) fn write_all_names(&mut self, cx: &mut Context<Self>) {
        if self.scanning_faces_here() {
            return;
        }
        let indices: Vec<usize> = (0..self.photos.len()).collect();
        self.apply_named_faces_to_photos(indices, cx);
    }

    /// Orange count while photos still wait for their names, a green checkmark once every name
    /// is written, nothing while there are no names (`PersonShownWriteBadge`).
    pub(crate) fn person_shown_write_badge(status: PersonShownWriteStatus) -> Option<gpui::Div> {
        if status.pending_photo_count > 0 {
            Some(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(15.0))
                    .h(px(14.0))
                    .px(px(4.0))
                    .rounded_full()
                    .bg(rgb(BADGE_ORANGE))
                    .text_size(px(9.0))
                    .line_height(px(11.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .child(crate::locale_format::format_int(status.pending_photo_count as i64)),
            )
        } else if status.has_names() {
            Some(
                div()
                    .size(px(13.0))
                    .rounded_full()
                    .bg(rgb(BADGE_GREEN))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::icon(icons::CHECK, 8.0, 0xffffff)),
            )
        } else {
            None
        }
    }

    /// Write Names outside the face bar (`AppendNamesButton`): the expanded face view's toolbar
    /// and the empty review queue. Same write path as the face bar's button, but it only offers
    /// itself while something is waiting (or, with the Sports lens, confirmed players whose
    /// writes are not tracked may still be written).
    pub(crate) fn render_write_names_button(&self, style: WriteNamesStyle, cx: &mut Context<Self>) -> AnyElement {
        let status = self.person_shown_write_status();
        let scanning = self.scanning_faces_here();
        let untracked = self.has_confirmed_players_to_append();
        let has_work = status.pending_photo_count > 0 || untracked;
        let enabled = !scanning && self.can_apply_all_names() && has_work;
        let compact = style == WriteNamesStyle::Compact;
        let id = if compact { "face-queue-write-names" } else { "face-write-names" };
        let button = div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(if compact { 7.0 } else { 8.0 }))
            .py(px(if compact { 2.0 } else { 3.0 }))
            .rounded(px(5.0))
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .text_size(px(if compact { 11.0 } else { 12.0 }))
            .text_color(rgb(TEXT_PRIMARY))
            .when(!compact, |b| b.child(icons::icon(icons::PERSON_PLUS, 13.0, TEXT_PRIMARY)))
            .child(tr!("Write Names"))
            .tooltip(make_tooltip(&status.append_help(scanning, untracked)))
            .when(enabled, |b| {
                b.cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .on_click(cx.listener(|app, _, _, cx| app.write_all_names(cx)))
            })
            .when(!enabled, |b| b.opacity(0.45));
        div()
            .flex_none()
            .relative()
            .child(button)
            .children(Self::person_shown_write_badge(status).map(|badge| {
                div().absolute().top(px(-6.0)).right(px(-6.0)).child(badge)
            }))
            .into_any_element()
    }

    /// Under the empty review queue: "12 people named · 140 photos written · 23 waiting" and,
    /// while photos wait, a compact Write Names.
    pub(crate) fn render_face_queue_write_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = self.person_shown_write_status();
        if !status.has_names() {
            return None;
        }
        Some(
            div()
                .flex_none()
                .w_full()
                .px(px(20.0))
                .pb(px(20.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_center()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(status.summary()),
                )
                .when(status.pending_photo_count > 0, |d| {
                    d.child(self.render_write_names_button(WriteNamesStyle::Compact, cx))
                })
                .into_any_element(),
        )
    }

    /// Records the names Write Names wrote to `file_names` as applied (SwiftUI
    /// `appliedNameUpdates`), so the write status and a later rename know what each photo
    /// carries, then saves the face data.
    pub(crate) fn record_written_person_shown_names(&mut self, file_names: &[String]) {
        let mut changed = false;
        for name in file_names {
            changed |= person_shown_status::record_written_names(&mut self.face_db, name);
        }
        if changed {
            self.face_db.note_data_change();
            self.save_face_db_logged();
        }
    }

    /// The expanded face view wants the width: entering it hides the left sidebar, and leaving
    /// it shows the sidebar again only if the view hid it itself and the user did not show it
    /// meanwhile (SwiftUI 1aab0f54). Runs every frame, so every way into and out of the view
    /// counts. Leaving into a focused workspace hands the sidebar to that workspace's own
    /// memory, as SwiftUI restores first and then lets the focused workspace hide it.
    pub(crate) fn sync_face_management_sidebar(&mut self) {
        let in_faces = self.mode == ViewMode::Faces;
        let state = &mut self.faces_core.write_names;
        if in_faces == state.was_in_face_management {
            if in_faces && self.show_sidebar {
                // The user showed the sidebar here: theirs from now on.
                state.sidebar_before_face_management = None;
            }
            return;
        }
        state.was_in_face_management = in_faces;
        if in_faces {
            if self.show_sidebar {
                state.sidebar_before_face_management = Some(true);
                self.show_sidebar = false;
            }
        } else if let Some(restored) = state.sidebar_before_face_management.take() {
            if self.mode.uses_focused_workspace() {
                self.sidebar_before_focused = Some(restored);
            } else {
                self.show_sidebar = restored;
            }
        }
    }
}
