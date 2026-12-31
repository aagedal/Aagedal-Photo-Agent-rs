use crate::decoder::PhotoEntry;
use crate::edits::EditSettings;
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Where trashed photos go. On macOS that is the system Trash, as in the SwiftUI app; elsewhere
/// it is `<folder>/.apa_trash/`. Either way the move is recorded so `Cmd/Ctrl + Z` can restore it.
pub fn uses_system_trash() -> bool {
    cfg!(target_os = "macos")
}

/// A single photo (plus the sidecars it owns) moved to the Trash, restorable with `Cmd/Ctrl + Z`.
#[derive(Debug, Clone)]
pub struct TrashedPhoto {
    pub entry: PhotoEntry,
    pub trash_path: PathBuf,
    pub sidecars: Vec<(PathBuf, PathBuf)>, // (original_path, trash_path)
    pub metadata: Option<PhotoMetadata>,
    pub technical: Option<TechnicalMeta>,
    pub edits: Option<EditSettings>,
}

/// A batch of photos trashed in one action, undoable together.
#[derive(Debug, Clone)]
pub struct TrashBatch {
    pub items: Vec<TrashedPhoto>,
}

/// Moves files to the Trash for one photo.
enum Mover {
    #[cfg(target_os = "macos")]
    System,
    Folder { trash_dir: PathBuf, stamp: u128 },
}

impl Mover {
    fn new(parent: &Path) -> Self {
        #[cfg(target_os = "macos")]
        {
            let _ = parent;
            Mover::System
        }
        #[cfg(not(target_os = "macos"))]
        {
            Mover::folder(parent)
        }
    }

    #[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
    fn folder(parent: &Path) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        Mover::Folder { trash_dir: parent.join(".apa_trash"), stamp }
    }

    fn trash(&self, path: &Path) -> Result<PathBuf> {
        match self {
            #[cfg(target_os = "macos")]
            Mover::System => macos::trash_item(path),
            Mover::Folder { trash_dir, stamp } => {
                std::fs::create_dir_all(trash_dir)
                    .with_context(|| format!("create trash dir {}", trash_dir.display()))?;
                let dest = unique_trash_dest(trash_dir, path, *stamp);
                std::fs::rename(path, &dest)
                    .with_context(|| format!("move {} to trash {}", path.display(), dest.display()))?;
                Ok(dest)
            }
        }
    }
}

/// Move a photo and the sidecars it owns to the Trash, holding the photo's cross-process
/// reservation so the SwiftUI app or the MCP helper can't write it meanwhile.
pub fn move_photo_to_trash(
    entry: &PhotoEntry,
    metadata: Option<PhotoMetadata>,
    technical: Option<TechnicalMeta>,
    edits: Option<EditSettings>,
) -> Result<TrashedPhoto> {
    let parent = entry
        .path
        .parent()
        .context("photo has no parent directory")?;
    let _lease = crate::reservation_lock::acquire_photo_waiting(
        &entry.path,
        std::time::Duration::from_secs(2),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    move_photo_with(Mover::new(parent), entry, metadata, technical, edits)
}

fn move_photo_with(
    mover: Mover,
    entry: &PhotoEntry,
    metadata: Option<PhotoMetadata>,
    technical: Option<TechnicalMeta>,
    edits: Option<EditSettings>,
) -> Result<TrashedPhoto> {
    // A photo with a linked voice memo goes as one bundle folder with its record and memo
    // (SwiftUI `trashImagePreservingCompanion`).
    if let Some(bundle) = crate::photo_companions::trash_linked_bundle(&entry.path, |p| mover.trash(p))
        .map_err(|e| anyhow::anyhow!(e))?
    {
        return Ok(TrashedPhoto {
            entry: entry.clone(),
            trash_path: bundle.photo,
            sidecars: bundle.moved,
            metadata,
            technical,
            edits,
        });
    }
    // Decided before the photo leaves the folder (SwiftUI's `exclusivelyOwnedSidecars`).
    let owned = crate::sidecar_ownership::exclusively_owned_sidecars(&entry.path);
    let dest = mover.trash(&entry.path)?;
    let mut sidecars = Vec::new();
    for candidate in owned {
        // The photo is already in the Trash; a stranded sidecar doesn't undo that.
        if let Ok(s_dest) = mover.trash(&candidate) {
            sidecars.push((candidate, s_dest));
        }
    }
    Ok(TrashedPhoto {
        entry: entry.clone(),
        trash_path: dest,
        sidecars,
        metadata,
        technical,
        edits,
    })
}

#[cfg(target_os = "macos")]
mod macos {
    use anyhow::{Result, anyhow};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSError, NSString, NSURL};
    use std::path::{Path, PathBuf};

    /// `-[NSFileManager trashItemAtURL:resultingItemURL:error:]`, returning where it went.
    pub fn trash_item(path: &Path) -> Result<PathBuf> {
        let path_str = path.to_str().ok_or_else(|| anyhow!("{} is not a UTF-8 path", path.display()))?;
        autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
            let mut resulting: *mut NSURL = std::ptr::null_mut();
            let mut error: *mut NSError = std::ptr::null_mut();
            // SAFETY: NSFileManager's documented API; the out-pointers are valid for the call and
            // their autoreleased results are read inside this pool.
            unsafe {
                let manager: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
                let ok: Bool = msg_send![
                    manager,
                    trashItemAtURL: &*url,
                    resultingItemURL: &mut resulting,
                    error: &mut error
                ];
                if !ok.as_bool() {
                    let reason = if error.is_null() {
                        tr!("unknown error").to_string()
                    } else {
                        (*error).localizedDescription().to_string()
                    };
                    return Err(anyhow!(tr!("Could not move %1$@ to the Trash: %2$@", path.display(), reason)));
                }
                if resulting.is_null() {
                    return Err(anyhow!(tr!("The Trash did not report where %@ went", path.display())));
                }
                let trashed: *mut NSString = msg_send![resulting, path];
                if trashed.is_null() {
                    return Err(anyhow!(tr!("The Trash did not report where %@ went", path.display())));
                }
                Ok(PathBuf::from((*trashed).to_string()))
            }
        })
    }
}

/// Moves any file or folder to the Trash (the system Trash on macOS, `<parent>/.apa_trash/`
/// elsewhere), returning where it went. Used for the sidebar's folder Move to Trash.
pub fn trash_path(path: &Path) -> Result<PathBuf> {
    let parent = path.parent().context("path has no parent directory")?;
    Mover::new(parent).trash(path)
}

/// Restore a previously trashed photo and its sidecars back to their original paths.
/// Avoids silently overwriting an existing file at the destination.
pub fn restore_trashed_photo(item: &TrashedPhoto) -> Result<()> {
    if !item.trash_path.exists() {
        return Err(anyhow::anyhow!(tr!(
            "Cannot restore %1$@: the trashed file no longer exists at %2$@",
            item.entry.file_name,
            item.trash_path.display()
        )));
    }
    if item.entry.path.exists() {
        return Err(anyhow::anyhow!(tr!(
            "Cannot restore %1$@: a file already exists at %2$@",
            item.entry.file_name,
            item.entry.path.display()
        )));
    }
    let _lease = crate::reservation_lock::acquire_photo_waiting(
        &item.entry.path,
        std::time::Duration::from_secs(2),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    std::fs::rename(&item.trash_path, &item.entry.path).with_context(|| {
        format!(
            "restore {} -> {}",
            item.trash_path.display(),
            item.entry.path.display()
        )
    })?;
    for (orig, trashed) in &item.sidecars {
        if trashed.exists() && !orig.exists() {
            if let Some(dir) = orig.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::rename(trashed, orig);
        }
    }
    // A linked photo's trash bundle is empty now; drop it (only ever removes empty folders).
    if let Some(bundle) = item.trash_path.parent()
        && bundle.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains(" Photo Agent Trash "))
    {
        let _ = std::fs::remove_dir(bundle.join(crate::metadata_sidecar::DIRECTORY_NAME));
        let _ = std::fs::remove_dir(bundle);
    }
    Ok(())
}

fn unique_trash_dest(trash_dir: &Path, original: &Path, stamp: u128) -> PathBuf {
    let name = original
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("photo");
    let mut candidate = trash_dir.join(format!("{stamp}_{name}"));
    let mut n = 1u32;
    while candidate.exists() {
        candidate = trash_dir.join(format!("{stamp}_dup{n}_{name}"));
        n += 1;
    }
    candidate
}

/// Persistent entry discovered on disk inside `<folder>/.apa_trash/`, allowing restore or
/// permanent deletion even after restarting the app or switching folders.
#[derive(Debug, Clone)]
pub struct DiskTrashedItem {
    pub original_name: String,
    pub trash_path: PathBuf,
    pub sidecars: Vec<(String, PathBuf)>, // (original_sidecar_name, trash_sidecar_path)
    pub file_size_bytes: u64,
    pub trashed_at_ms: u128,
}

fn split_trash_prefix(file_name: &str) -> (u128, String) {
    if let Some((head, rest)) = file_name.split_once('_')
        && head.len() >= 12
        && head.chars().all(|c| c.is_ascii_digit())
        && let Ok(stamp) = head.parse::<u128>()
        && !rest.is_empty()
    {
        // Handle unambiguous collision counter `<stamp>_dup<n>_<name>` without mangling
        // legitimate numeric filenames like `001_Oslo.JPG`.
        if let Some(after_dup) = rest.strip_prefix("dup")
            && let Some((digits, tail)) = after_dup.split_once('_')
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
            && !tail.is_empty()
        {
            return (stamp, tail.to_string());
        }
        return (stamp, rest.to_string());
    }
    (0, file_name.to_string())
}

fn is_trash_sidecar_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".xmp") || lower.ends_with(".edits.json") || lower.ends_with(".meta.json")
}

/// Where a sidecar trashed under `sidecar_name` belongs when restored into `folder`.
fn sidecar_restore_path(folder: &Path, sidecar_name: &str) -> PathBuf {
    if sidecar_name.to_ascii_lowercase().ends_with(".meta.json") {
        folder.join(crate::metadata_sidecar::DIRECTORY_NAME).join(sidecar_name)
    } else {
        folder.join(sidecar_name)
    }
}

/// Inspect `<folder>/.apa_trash/` and list all trashed photos paired with their sidecars,
/// newest first.
pub fn list_folder_trash(folder: &Path) -> Vec<DiskTrashedItem> {
    let trash_dir = folder.join(".apa_trash");
    let Ok(rd) = std::fs::read_dir(&trash_dir) else {
        return Vec::new();
    };

    let mut photo_items: Vec<DiskTrashedItem> = Vec::new();
    let mut sidecar_entries: Vec<(u128, String, PathBuf)> = Vec::new();

    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let (stamp, orig_name) = split_trash_prefix(name);
        if is_trash_sidecar_name(&orig_name) {
            sidecar_entries.push((stamp, orig_name, path));
        } else {
            let file_size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            photo_items.push(DiskTrashedItem {
                original_name: orig_name,
                trash_path: path,
                sidecars: Vec::new(),
                file_size_bytes,
                trashed_at_ms: stamp,
            });
        }
    }

    // Attach sidecars to matching trashed photos (by stamp + filename/stem)
    for (sc_stamp, sc_orig, sc_path) in sidecar_entries {
        let sc_lower = sc_orig.to_ascii_lowercase();
        let matched = photo_items.iter_mut().find(|item| {
            let same_stamp = sc_stamp == 0 || item.trashed_at_ms == sc_stamp;
            if !same_stamp {
                return false;
            }
            let photo_lower = item.original_name.to_ascii_lowercase();
            let stem_lower = Path::new(&item.original_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            sc_lower == format!("{photo_lower}.xmp")
                || sc_lower == format!("{photo_lower}.edits.json")
                || sc_lower == format!("{photo_lower}.meta.json")
                || (!stem_lower.is_empty() && sc_lower == format!("{stem_lower}.xmp"))
                || (!stem_lower.is_empty() && sc_lower == format!("{stem_lower}.meta.json"))
        });
        if let Some(item) = matched {
            item.sidecars.push((sc_orig, sc_path));
        }
    }

    photo_items.sort_by(|a, b| {
        b.trashed_at_ms
            .cmp(&a.trashed_at_ms)
            .then_with(|| a.original_name.cmp(&b.original_name))
    });
    photo_items
}

/// Restore a persistent disk-trashed photo and its sidecars back into `folder`.
pub fn restore_disk_trashed_item(folder: &Path, item: &DiskTrashedItem) -> Result<PathBuf> {
    if !item.trash_path.exists() {
        return Err(anyhow::anyhow!(tr!(
            "Cannot restore %1$@: the trashed file no longer exists at %2$@",
            item.original_name,
            item.trash_path.display()
        )));
    }
    let dest = folder.join(&item.original_name);
    if dest.exists() {
        return Err(anyhow::anyhow!(tr!(
            "Cannot restore %1$@: a file already exists at %2$@",
            item.original_name,
            dest.display()
        )));
    }
    std::fs::rename(&item.trash_path, &dest).with_context(|| {
        format!("restore {} -> {}", item.trash_path.display(), dest.display())
    })?;
    for (sc_orig, sc_trash) in &item.sidecars {
        let sc_dest = sidecar_restore_path(folder, sc_orig);
        if sc_trash.exists() && !sc_dest.exists() {
            if let Some(dir) = sc_dest.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::rename(sc_trash, sc_dest);
        }
    }
    cleanup_empty_trash_dir(folder);
    Ok(dest)
}

/// Permanently remove one trashed photo and its paired sidecars from disk.
pub fn delete_disk_trashed_item_permanently(folder: &Path, item: &DiskTrashedItem) -> Result<()> {
    if item.trash_path.exists() {
        std::fs::remove_file(&item.trash_path)
            .with_context(|| format!("delete {}", item.trash_path.display()))?;
    }
    for (_, sc_trash) in &item.sidecars {
        if sc_trash.exists() {
            let _ = std::fs::remove_file(sc_trash);
        }
    }
    cleanup_empty_trash_dir(folder);
    Ok(())
}

/// Permanently delete all files inside `<folder>/.apa_trash/` and remove the directory.
pub fn empty_folder_trash(folder: &Path) -> Result<usize> {
    let trash_dir = folder.join(".apa_trash");
    if !trash_dir.is_dir() {
        return Ok(0);
    }
    let items = list_folder_trash(folder);
    let count = items.len();
    std::fs::remove_dir_all(&trash_dir)
        .with_context(|| format!("empty trash {}", trash_dir.display()))?;
    Ok(count)
}

fn cleanup_empty_trash_dir(folder: &Path) {
    let trash_dir = folder.join(".apa_trash");
    if let Ok(mut rd) = std::fs::read_dir(&trash_dir)
        && rd.next().is_none()
    {
        let _ = std::fs::remove_dir(&trash_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `.apa_trash` path, so tests never put files in the user's real Trash on macOS.
    fn move_photo_to_trash(
        entry: &PhotoEntry,
        metadata: Option<PhotoMetadata>,
        technical: Option<TechnicalMeta>,
        edits: Option<EditSettings>,
    ) -> Result<TrashedPhoto> {
        let parent = entry.path.parent().unwrap();
        move_photo_with(Mover::folder(parent), entry, metadata, technical, edits)
    }

    /// Puts a scratch file in the user's real Trash and takes it straight back out; run by hand
    /// with `cargo test system_trash -- --ignored`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn system_trash_reports_where_the_file_went() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_system_trash_{}.txt",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::write(&tmp, b"scratch").unwrap();
        let trashed = macos::trash_item(&tmp).unwrap();
        assert!(!tmp.exists());
        assert_eq!(std::fs::read(&trashed).unwrap(), b"scratch");
        std::fs::rename(&trashed, &tmp).unwrap();
        std::fs::remove_file(&tmp).unwrap();
    }

    #[test]
    fn a_linked_voice_memo_goes_to_the_trash_with_its_photo_and_comes_back() {
        let dir = crate::test_support::TempDir::new("trash-linked-memo");
        let d = dir.path();
        let photo = d.join("IMG_7.JPG");
        std::fs::write(&photo, b"jpg").unwrap();
        std::fs::write(d.join("memo.m4a"), b"audio").unwrap();
        let record = d.join(".IMG_7.JPG.voice-memo.json");
        std::fs::write(
            &record,
            br#"{"schemaVersion":2,"profileIdentifier":"test","imageFilename":"IMG_7.JPG","memoFilename":"memo.m4a"}"#,
        )
        .unwrap();
        let entry = PhotoEntry {
            path: photo.clone(),
            file_name: "IMG_7.JPG".to_string(),
            extension: "JPG".to_string(),
            is_raw: false,
            file_size_bytes: 3,
            date_added_secs: 0,
        };

        let trashed = move_photo_to_trash(&entry, None, None, None).unwrap();
        assert!(!photo.exists() && !record.exists() && !d.join("memo.m4a").exists());
        let bundle = trashed.trash_path.parent().unwrap();
        // The folder trash prefixes a timestamp; the system Trash keeps the name.
        assert!(bundle.file_name().unwrap().to_str().unwrap().contains("IMG_7.JPG Photo Agent Trash "));
        assert_eq!(std::fs::read(bundle.join("memo.m4a")).unwrap(), b"audio");
        assert!(bundle.join(".IMG_7.JPG.voice-memo.json").is_file());

        restore_trashed_photo(&trashed).unwrap();
        assert!(photo.is_file() && record.is_file() && d.join("memo.m4a").is_file());
        assert!(!bundle.exists());
    }

    #[test]
    fn photo_metadata_records_travel_with_their_photo_and_come_back() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_trash_meta_{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let records = tmp.join(crate::metadata_sidecar::DIRECTORY_NAME);
        std::fs::create_dir_all(&records).unwrap();
        let photo = tmp.join("IMG_1.JPG");
        let other = tmp.join("IMG_2.JPG");
        std::fs::write(&photo, b"jpg").unwrap();
        std::fs::write(&other, b"jpg").unwrap();
        let own = records.join("IMG_1.JPG.meta.json");
        std::fs::write(&own, br#"{"sourceFile":"IMG_1.JPG"}"#).unwrap();
        // A legacy stem record that names a different file stays put.
        let foreign = records.join("IMG_1.meta.json");
        std::fs::write(&foreign, br#"{"sourceFile":"IMG_1.CR3"}"#).unwrap();
        let entry = PhotoEntry {
            path: photo.clone(),
            file_name: "IMG_1.JPG".to_string(),
            extension: "JPG".to_string(),
            is_raw: false,
            file_size_bytes: 3,
            date_added_secs: 0,
        };

        let trashed = move_photo_to_trash(&entry, None, None, None).unwrap();
        assert!(!photo.exists() && !own.exists());
        assert!(foreign.exists() && other.exists());
        assert_eq!(trashed.sidecars.len(), 1);

        let listed = list_folder_trash(&tmp);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].sidecars[0].0, "IMG_1.JPG.meta.json");
        restore_disk_trashed_item(&tmp, &listed[0]).unwrap();
        assert!(photo.exists() && own.exists());

        // The undo record restores it too, recreating `.photo_metadata/` if it went away.
        let trashed = move_photo_to_trash(&entry, None, None, None).unwrap();
        std::fs::remove_file(&foreign).unwrap();
        std::fs::remove_dir(&records).unwrap();
        restore_trashed_photo(&trashed).unwrap();
        assert!(photo.exists() && own.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn move_to_trash_and_restore_preserves_photo_and_xmp_sidecar() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_trash_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let photo = tmp.join("DSC0001.CR3");
        let sidecar = tmp.join("DSC0001.xmp");
        std::fs::write(&photo, b"raw-bytes").unwrap();
        std::fs::write(&sidecar, b"<xmp/>").unwrap();

        let entry = PhotoEntry {
            path: photo.clone(),
            file_name: "DSC0001.CR3".to_string(),
            extension: "CR3".to_string(),
            is_raw: true,
            file_size_bytes: 9,
            date_added_secs: 0,
        };

        let trashed = move_photo_to_trash(&entry, None, None, None).unwrap();
        assert!(!photo.exists());
        assert!(!sidecar.exists());
        assert!(trashed.trash_path.exists());
        assert_eq!(trashed.sidecars.len(), 1);

        // Persistent disk listing should find the photo paired with its XMP sidecar
        let listed = list_folder_trash(&tmp);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].original_name, "DSC0001.CR3");
        assert_eq!(listed[0].sidecars.len(), 1);
        assert_eq!(listed[0].sidecars[0].0, "DSC0001.xmp");

        restore_disk_trashed_item(&tmp, &listed[0]).unwrap();
        assert!(photo.exists());
        assert!(sidecar.exists());
        assert_eq!(std::fs::read(&photo).unwrap(), b"raw-bytes");
        assert!(list_folder_trash(&tmp).is_empty());

        // Trash again and test empty_folder_trash
        let _ = move_photo_to_trash(&entry, None, None, None).unwrap();
        assert_eq!(list_folder_trash(&tmp).len(), 1);
        let emptied = empty_folder_trash(&tmp).unwrap();
        assert_eq!(emptied, 1);
        assert!(!tmp.join(".apa_trash").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn trash_preserves_numeric_prefix_names_and_shared_pair_xmp() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_trash_num_pair_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let raw = tmp.join("001_Oslo.CR3");
        let jpg = tmp.join("001_Oslo.JPG");
        let xmp = tmp.join("001_Oslo.xmp");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&jpg, b"jpg").unwrap();
        std::fs::write(&xmp, b"<xmp/>").unwrap();

        let jpg_entry = PhotoEntry {
            path: jpg.clone(),
            file_name: "001_Oslo.JPG".to_string(),
            extension: "JPG".to_string(),
            is_raw: false,
            file_size_bytes: 3,
            date_added_secs: 0,
        };
        let trashed = move_photo_to_trash(&jpg_entry, None, None, None).unwrap();
        assert!(!jpg.exists());
        // Shared XMP must stay behind for the remaining CR3 sibling!
        assert!(xmp.exists());
        assert!(trashed.sidecars.is_empty());

        let listed = list_folder_trash(&tmp);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].original_name, "001_Oslo.JPG");

        restore_disk_trashed_item(&tmp, &listed[0]).unwrap();
        assert!(jpg.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
