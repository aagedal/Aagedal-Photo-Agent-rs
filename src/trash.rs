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

    let mut sidecars = Vec::new();
    for candidate in [
        sidecar_xmp_path(&entry.path),
        alt_sidecar_xmp_path(&entry.path),
        EditSettings::sidecar_path(&entry.path),
    ] {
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
    if item.trash_path.exists() {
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
    }
    for (orig, trashed) in &item.sidecars {
        if trashed.exists() && !orig.exists() {
            let _ = std::fs::rename(trashed, orig);
        }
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
        candidate = trash_dir.join(format!("{stamp}_{n}_{name}"));
        n += 1;
    }
    candidate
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

        restore_trashed_photo(&trashed).unwrap();
        assert!(photo.exists());
        assert!(sidecar.exists());
        assert_eq!(std::fs::read(&photo).unwrap(), b"raw-bytes");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
