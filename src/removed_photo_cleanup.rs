//! What follows a photo out of its folder, as in SwiftUI's `finishRejectedMove` and
//! `onImagesDeleted`: the import ledger learns the photo's new path (so re-inserting the card
//! doesn't import it again), and the folder's face data forgets its faces
//! (`FaceRecognitionViewModel.deleteFaces(forImageURLs:)`).

use crate::face_id::FaceId;
use crate::faces::{FaceDataLoad, FaceDatabase};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// The faces `db` holds for `photos` (matched by file name within the folder).
pub fn face_ids_of(db: &FaceDatabase, photos: &[PathBuf]) -> Vec<FaceId> {
    let names: HashSet<&str> = photos.iter().filter_map(|p| p.file_name()?.to_str()).collect();
    db.detections.iter().filter(|d| names.contains(d.photo_name.as_str())).map(|d| d.id).collect()
}

/// Removes the faces of `photos` (all in `folder`) from the folder's face data in one reserved
/// read-modify-write (SwiftUI `FaceDataStorageService.deleteFaces(folderURL:selection:)`).
/// Groups lose those faces, emptied groups go, their thumbnails are deleted. `Ok(None)` when
/// there was nothing to remove, so a folder without face data never gets a file.
pub fn forget_faces_on_disk(folder: &Path, photos: &[PathBuf]) -> std::io::Result<Option<FaceDatabase>> {
    let reservation = crate::face_data_store::FaceDataReservation::acquire(
        folder,
        crate::face_data_store::SAVE_RESERVATION_WAIT,
    )?;
    let FaceDataLoad::Loaded(mut db) = FaceDatabase::load_reserved(&reservation) else {
        return Ok(None);
    };
    let ids = face_ids_of(&db, photos);
    if ids.is_empty() || db.delete_detections(&ids) == 0 {
        return Ok(None);
    }
    db.save_reserved(&reservation)?;
    Ok(Some(db))
}

/// After photos moved out of their folders (Move Rejected, Move to Folder, a tab's Move
/// Selected Photos Here): appends the ledger relocations and forgets the moved photos' faces in
/// each source folder. Runs off the UI thread; returns a face-data failure to report.
pub fn after_photos_moved(completed: &[(PathBuf, PathBuf)]) -> Option<String> {
    if completed.is_empty() {
        return None;
    }
    crate::import_ledger::record_relocations(completed);
    let mut by_folder: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for (from, _) in completed {
        if let Some(folder) = from.parent() {
            by_folder.entry(folder.to_path_buf()).or_default().push(from.clone());
        }
    }
    let mut failure = None;
    for (folder, photos) in by_folder {
        if let Err(e) = forget_faces_on_disk(&folder, &photos) {
            failure.get_or_insert(format!("The moved photos' faces couldn't be removed from the face data: {e}"));
        }
    }
    failure
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn nothing_to_forget_leaves_no_face_data_behind() {
        let dir = TempDir::new("forget-none");
        let photo = dir.path().join("A.jpg");
        std::fs::write(&photo, b"a").unwrap();
        assert!(forget_faces_on_disk(dir.path(), &[photo]).unwrap().is_none());
        assert!(!dir.path().join(".face_data").exists());
        assert_eq!(after_photos_moved(&[]), None);
    }

    #[test]
    fn moved_photos_lose_their_faces_and_others_keep_theirs() {
        let dir = TempDir::new("forget-moved");
        let d = dir.path();
        for name in ["a.jpg", "b.jpg"] {
            std::fs::write(d.join(name), b"photo").unwrap();
        }
        let results: Vec<crate::faces::ScanPhotoResult> = ["a.jpg", "b.jpg"]
            .iter()
            .map(|n| (n.to_string(), Ok((vec![crate::faces::DetectedFaceCandidate::test_candidate()], None))))
            .collect();
        crate::faces::persist_scan_results_on_disk(d, results, 0.8).unwrap();

        std::fs::create_dir(d.join(".Rejected")).unwrap();
        std::fs::rename(d.join("a.jpg"), d.join(".Rejected/a.jpg")).unwrap();
        assert_eq!(after_photos_moved(&[(d.join("a.jpg"), d.join(".Rejected/a.jpg"))]), None);

        let FaceDataLoad::Loaded(db) = FaceDatabase::load_detailed(d) else { panic!("face data") };
        let names: Vec<&str> = db.detections.iter().map(|f| f.photo_name.as_str()).collect();
        assert_eq!(names, ["b.jpg"]);
        assert!(db.clusters.iter().all(|c| c.face_ids.iter().all(|id| db.detection(*id).is_some())));
    }
}
