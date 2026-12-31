//! Live reload of SwiftUI's `mission_plans.json` (SwiftUI `MissionPlanStore` reloads on the
//! `mission-plans-changed` distributed notification) and pick-up of background linked-folder
//! syncs.
//!
//! Like the list watcher, the file is polled once a second. A changed stamp only reloads when
//! the bytes differ from what this app last read or wrote, so our own saves never reload. While
//! a mission editor field holds uncommitted text the reload waits, so typing isn't lost.

use super::*;
use crate::list_watcher::{FileStamp, LIST_WATCH_INTERVAL};

impl PhotoApp {
    pub(crate) fn start_mission_plans_watcher(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let path = crate::mission_compat::shared().path.clone();
            let mut stamp = FileStamp::of(&path);
            loop {
                cx.background_executor().timer(LIST_WATCH_INTERVAL).await;
                let synced = crate::mission_match_seed::shared().take_synced_folders();
                if !synced.is_empty()
                    && this.update(cx, |app, cx| app.apply_synced_mission_folders(&synced, cx)).is_err()
                {
                    break;
                }
                let (now, changed) = cx
                    .background_executor()
                    .spawn({
                        let path = path.clone();
                        let previous = stamp.clone();
                        async move {
                            let now = FileStamp::of(&path);
                            let changed = now != previous && crate::mission_compat::shared().changed_since_last_seen();
                            (now, changed)
                        }
                    })
                    .await;
                if !changed {
                    stamp = now;
                    continue;
                }
                let Ok(reloaded) = this.update(cx, |app, cx| app.reload_missions_from_disk(cx)) else {
                    break;
                };
                // A deferred reload keeps the old stamp, so the next poll tries again.
                if reloaded {
                    stamp = now;
                }
            }
        })
        .detach();
    }

    /// Whether a mission editor field holds text that is only committed on Enter or blur.
    fn mission_editor_has_uncommitted_input(&self) -> bool {
        use InputFieldId::*;
        matches!(
            self.active_input,
            Some(
                MissionAddKeyword
                    | MissionAddPerson
                    | MissionCity
                    | MissionContactEmail
                    | MissionContactName
                    | MissionContactPhone
                    | MissionContactRole
                    | MissionCopyright
                    | MissionCountry
                    | MissionCountryCode
                    | MissionCreator
                    | MissionCredit
                    | MissionDescription
                    | MissionEvent
                    | MissionGpsCoords
                    | MissionHeadline
                    | MissionImportPeople
                    | MissionImportPeopleCat
                    | MissionInstructions
                    | MissionJobId
                    | MissionMapSearch
                    | MissionNotes
                    | MissionState
                    | MissionTitle
                    | MissionVenue
            )
        )
    }

    /// Replaces the in-memory missions with the file's. Returns false when it has to wait for
    /// the mission editor.
    fn reload_missions_from_disk(&mut self, cx: &mut Context<Self>) -> bool {
        if self.mission_editor_has_uncommitted_input() {
            return false;
        }
        self.mission_store = load_mission_store();
        if self
            .planning_selected_mission_id
            .as_deref()
            .is_some_and(|id| self.mission_store.mission(id).is_none())
        {
            self.planning_selected_mission_id = None;
        }
        self.sync_mission_editor_buffers();
        if let Some(dir) = self.current_dir.clone() {
            self.refresh_active_folder_mission_context(&dir);
            if self.sports.match_roster_owner.is_none() {
                // The roster may have been derived from a mission that just changed.
                self.load_folder_match_roster(&dir);
            }
        }
        cx.notify();
        true
    }

    /// A background linked-folder sync rewrote these folders' mission context and roster.
    fn apply_synced_mission_folders(&mut self, folders: &[PathBuf], cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        for folder in folders {
            self.reload_match_roster_if_open(folder);
        }
        self.refresh_active_folder_mission_context(&dir);
        cx.notify();
    }
}
