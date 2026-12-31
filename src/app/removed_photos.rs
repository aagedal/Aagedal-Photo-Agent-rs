//! The displayed folder after photos leave it by Trash: their faces leave its face data too
//! (SwiftUI `onImagesDeleted` → `FaceRecognitionViewModel.deleteFaces(forImageURLs:)`). Moves
//! clean up off the UI thread in [`crate::removed_photo_cleanup::after_photos_moved`] and then
//! reload the folder.

use super::*;
use crate::removed_photo_cleanup::{face_ids_of, forget_faces_on_disk};

impl PhotoApp {
    pub(super) fn forget_faces_of_removed_photos(
        &mut self,
        photos: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = face_ids_of(&self.face_db, photos);
        if ids.is_empty() {
            return;
        }
        // Never race a jersey save's disk baseline.
        self.settle_background_face_save();
        self.face_db.delete_detections(&ids);
        self.selected_face_detections.retain(|f| !ids.contains(f));
        if let Some(cid) = self.expanded_face_cluster {
            if self.face_db.cluster(cid).is_some() {
                self.refresh_cluster_avatar(cid, window, cx);
            } else {
                self.expanded_face_cluster = None;
            }
        }
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        let failure = match self.face_db.save(&dir) {
            Ok(()) => None,
            // Another app wrote the file since it was read: delete from its version instead.
            Err(e) if crate::face_data_store::is_changed_on_disk(&e) => match forget_faces_on_disk(&dir, photos) {
                Ok(_) => {
                    if let crate::faces::FaceDataLoad::Loaded(db) = FaceDatabase::load_detailed(&dir) {
                        self.face_db = db;
                    }
                    None
                }
                Err(e) => Some(e),
            },
            Err(e) => Some(e),
        };
        if let Some(e) = failure {
            self.log_activity(format!("The trashed photos' faces couldn't be removed from the face data: {e}"), true);
        }
    }
}
