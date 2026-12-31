//! Folder state a pane keeps while another pane is active.
//!
//! SwiftUI keeps one `BrowserViewModel` per pane, so focusing a pane just shows it. Here the
//! active pane's folder lives in `PhotoApp`, and focusing a pane used to read every photo of
//! its folder again. The outgoing pane now keeps its photos' metadata, technical details,
//! develop edits and XMP baselines; focusing it lists the folder, puts that state back at
//! once, and the folder loader then re-reads each photo in the background to pick up changes
//! made while the pane was away (reusing thumbnails whose file is unchanged).
//!
//! Hidden panes also keep a share of their thumbnails, within a budget scaled to the Mac's
//! memory, most recently used panes first.

use super::*;
use crate::browser_pane_session::normalized_folder;
use crate::metadata::FileRevision;

/// One pane's folder state, moved out of the browser when another pane is focused.
pub(super) struct PaneFolderCache {
    dir: PathBuf,
    metadata: HashMap<PathBuf, PhotoMetadata>,
    technical: HashMap<PathBuf, TechnicalMeta>,
    edits: HashMap<PathBuf, EditSettings>,
    baselines: HashMap<PathBuf, Option<FileRevision>>,
}

impl PaneFolderCache {
    pub(super) fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Photos put back from a pane's cache, each with the XMP baseline it came back with (`None`
/// when it had none yet). The folder loader re-reads them, and replaces a baseline only if no
/// write has moved it since.
pub(super) type RestoredBaselines = Arc<HashMap<PathBuf, Option<Option<FileRevision>>>>;

/// Roughly what one cached thumbnail costs: its BGRA pixels plus the GPU-ready copy.
const THUMBNAIL_BYTES: u64 = (THUMB_MAX_EDGE as u64) * (THUMB_MAX_EDGE as u64 * 2 / 3) * 4 * 2;

/// Thumbnails hidden panes may keep: a sixteenth of physical memory, between 512 MB and 3 GB.
pub(super) fn hidden_thumbnail_budget() -> usize {
    static BUDGET: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        const MIB: u64 = 1024 * 1024;
        let bytes = (physical_memory().unwrap_or(8 * 1024 * MIB) / 16).clamp(512 * MIB, 3 * 1024 * MIB);
        (bytes / THUMBNAIL_BYTES) as usize
    })
}

#[cfg(target_os = "macos")]
fn physical_memory() -> Option<u64> {
    let mut size: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: hw.memsize is a u64; sysctlbyname writes at most `len` bytes into `size`.
    let ok = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut size as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    (ok && size > 0).then_some(size)
}

#[cfg(not(target_os = "macos"))]
fn physical_memory() -> Option<u64> {
    None
}

impl PhotoApp {
    /// Moves the active folder's per-photo state out for its pane. Only for a pane losing
    /// focus: the browser is about to load another folder, which clears this state anyway.
    pub(super) fn take_folder_cache(&mut self) -> Option<PaneFolderCache> {
        let dir = self.current_dir.as_deref().map(normalized_folder)?;
        if self.photos.is_empty() {
            return None;
        }
        let baselines = self
            .xmp_baselines
            .lock()
            .map(|map| {
                self.photos
                    .iter()
                    .filter_map(|p| map.get(&p.path).map(|rev| (p.path.clone(), *rev)))
                    .collect()
            })
            .unwrap_or_default();
        Some(PaneFolderCache {
            dir,
            metadata: std::mem::take(&mut self.metadata_map),
            technical: std::mem::take(&mut self.technical_map),
            edits: std::mem::take(&mut self.edits),
            baselines,
        })
    }

    /// Puts back the state of the pane being focused (`self.panes.restoring`) once
    /// `load_directory` has listed `dir` again, for the photos still there. Returns the
    /// restored photos for the folder loader.
    pub(super) fn restore_pane_folder_cache(&mut self, dir: &Path) -> RestoredBaselines {
        let Some(mut cache) = self.panes.restoring.take() else {
            return Arc::default();
        };
        if cache.dir != normalized_folder(dir) {
            return Arc::default();
        }
        // Whole maps move in (cheaper than moving 2,000 metadata records one by one), less
        // the photos that are gone.
        let current: HashSet<&Path> = self.photos.iter().map(|p| p.path.as_path()).collect();
        let technical = &cache.technical;
        cache.metadata.retain(|p, _| current.contains(p.as_path()) && technical.contains_key(p));
        let metadata = &cache.metadata;
        cache.technical.retain(|p, _| metadata.contains_key(p));
        cache.edits.retain(|p, _| metadata.contains_key(p));
        let restored: HashMap<PathBuf, Option<Option<FileRevision>>> =
            cache.metadata.keys().map(|p| (p.clone(), cache.baselines.get(p).copied())).collect();
        if let Ok(mut map) = self.xmp_baselines.lock() {
            map.extend(restored.iter().filter_map(|(p, rev)| rev.map(|rev| (p.clone(), rev))));
        }
        move_into(&mut self.metadata_map, cache.metadata);
        move_into(&mut self.technical_map, cache.technical);
        move_into(&mut self.edits, cache.edits);
        Arc::new(restored)
    }
}

/// `from` into `to`, which `load_directory` has just emptied.
fn move_into<V>(to: &mut HashMap<PathBuf, V>, from: HashMap<PathBuf, V>) {
    if to.is_empty() {
        *to = from;
    } else {
        to.extend(from);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hidden_budget_keeps_hundreds_to_thousands_of_thumbnails() {
        let budget = super::hidden_thumbnail_budget();
        assert!((500..=5000).contains(&budget), "{budget}");
    }
}
