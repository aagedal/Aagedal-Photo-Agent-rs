use crate::decoder::PhotoEntry;
use crate::edits::EditSettings;
use crate::metadata::{PhotoMetadata, TechnicalMeta, alt_sidecar_xmp_path, sidecar_xmp_path};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A single photo (plus any associated sidecars) moved into `<folder>/.apa_trash/` so it can be
/// cleanly restored with `Cmd/Ctrl + Z`.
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

/// Move a photo and any existing `.xmp` / `.edits.json` sidecars into `<parent>/.apa_trash/`.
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
    let trash_dir = parent.join(".apa_trash");
    std::fs::create_dir_all(&trash_dir)
        .with_context(|| format!("create trash dir {}", trash_dir.display()))?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    let dest = unique_trash_dest(&trash_dir, &entry.path, stamp);
    std::fs::rename(&entry.path, &dest)
        .with_context(|| format!("move {} to trash {}", entry.path.display(), dest.display()))?;

    // Only trash the shared `<stem>.xmp` sidecar if no remaining sibling photo in the folder
    // shares the same stem (e.g. trashing only the JPEG of a RAW+JPEG pair keeps `<stem>.xmp`).
    let shared_xmp = sidecar_xmp_path(&entry.path);
    let has_remaining_stem_sibling = has_other_photo_with_same_stem(parent, &entry.path);
    let mut sidecars = Vec::new();
    for candidate in [
        if has_remaining_stem_sibling {
            None
        } else {
            Some(shared_xmp)
        },
        Some(alt_sidecar_xmp_path(&entry.path)),
        Some(EditSettings::sidecar_path(&entry.path)),
    ]
    .into_iter()
    .flatten()
    {
        if candidate.exists() {
            let s_dest = unique_trash_dest(&trash_dir, &candidate, stamp);
            if std::fs::rename(&candidate, &s_dest).is_ok() {
                sidecars.push((candidate, s_dest));
            }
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

/// Restore a previously trashed photo and its sidecars back to their original paths.
/// Avoids silently overwriting an existing file at the destination.
pub fn restore_trashed_photo(item: &TrashedPhoto) -> Result<()> {
    if !item.trash_path.exists() {
        return Err(anyhow::anyhow!(
            "Cannot restore {}: trashed file no longer exists at {}",
            item.entry.file_name,
            item.trash_path.display()
        ));
    }
    if item.entry.path.exists() {
        return Err(anyhow::anyhow!(
            "Cannot restore {}: a file already exists at {}",
            item.entry.file_name,
            item.entry.path.display()
        ));
    }
    std::fs::rename(&item.trash_path, &item.entry.path).with_context(|| {
        format!(
            "restore {} -> {}",
            item.trash_path.display(),
            item.entry.path.display()
        )
    })?;
    for (orig, trashed) in &item.sidecars {
        if trashed.exists() && !orig.exists() {
            let _ = std::fs::rename(trashed, orig);
        }
    }
    Ok(())
}

fn has_other_photo_with_same_stem(parent: &Path, trashed_photo: &Path) -> bool {
    let Some(stem) = trashed_photo
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
    else {
        return false;
    };
    let Ok(rd) = std::fs::read_dir(parent) else {
        return false;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p == trashed_photo || !p.is_file() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') || is_trash_sidecar_name(name) {
            continue;
        }
        if let Some(other_stem) = p.file_stem().and_then(|s| s.to_str())
            && other_stem.eq_ignore_ascii_case(&stem)
        {
            return true;
        }
    }
    false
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
    lower.ends_with(".xmp") || lower.ends_with(".edits.json")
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
                || (!stem_lower.is_empty() && sc_lower == format!("{stem_lower}.xmp"))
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
        return Err(anyhow::anyhow!(
            "Cannot restore {}: trashed file no longer exists at {}",
            item.original_name,
            item.trash_path.display()
        ));
    }
    let dest = folder.join(&item.original_name);
    if dest.exists() {
        return Err(anyhow::anyhow!(
            "Cannot restore {}: a file already exists at {}",
            item.original_name,
            dest.display()
        ));
    }
    std::fs::rename(&item.trash_path, &dest).with_context(|| {
        format!("restore {} -> {}", item.trash_path.display(), dest.display())
    })?;
    for (sc_orig, sc_trash) in &item.sidecars {
        let sc_dest = folder.join(sc_orig);
        if sc_trash.exists() && !sc_dest.exists() {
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
