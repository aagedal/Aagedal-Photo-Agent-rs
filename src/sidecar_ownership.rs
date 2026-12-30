//! Who owns the develop settings in a shared stem sidecar (port of SwiftUI's
//! `PhotoSidecarOwnership`).
//!
//! A RAW+JPEG pair shares one stem-named `IMG_1.xmp`. Its descriptive fields are the pair's
//! shared record (Photo Mechanic style), but its Camera Raw (`crs`) block belongs to the RAW:
//! ACR/Lightroom and Photo Agent for Mac never apply a stem sidecar's develop settings to the
//! JPEG, which keeps its own develop in its embedded XMP. This is a file-ownership rule and does
//! not depend on any UI pairing toggle.
//!
//! - Read: a non-RAW file with a same-stem RAW sibling ignores the stem sidecar's develop block
//!   (descriptive fields still merge).
//! - Write: such a file syncs only descriptive fields into the stem sidecar, and a develop change
//!   that could only land in that sidecar is refused with [`StemSidecarDevelopOwnedByRaw`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// SwiftUI's `SupportedImageFormats.rawExtensions`.
pub const SWIFT_RAW_EXTENSIONS: [&str; 12] = [
    "raw", "cr2", "cr3", "nef", "nrw", "arw", "raf", "dng", "rw2", "orf", "pef", "srw",
];

/// True for a RAW extension known to either app (SwiftUI's list, plus the extra RAW formats the
/// Rust decoder opens). Erring towards "RAW" protects the RAW's develop block.
pub fn is_raw_file_name(name: &str) -> bool {
    let path = Path::new(name);
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    SWIFT_RAW_EXTENSIONS
        .iter()
        .any(|raw| ext.eq_ignore_ascii_case(raw))
        || crate::decoder::is_raw_path(path)
}

/// The same-stem RAW file that owns `image`'s stem sidecar develop settings, if any. Always
/// `None` for a RAW file (it owns its own sidecar).
///
/// `fresh`: write-path decisions never trust a cached listing that might predate a RAW arriving
/// (missing it would let a JPEG write clobber the RAW's crs). Read paths may reuse a short-lived
/// per-folder listing.
pub fn develop_owning_raw_sibling(image: &Path, fresh: bool) -> Option<PathBuf> {
    let name = image.file_name()?.to_str()?;
    if is_raw_file_name(name) {
        return None;
    }
    let stem = image.file_stem()?.to_str()?;
    let folder = match image.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    raw_index().raw_file(stem, folder, !fresh)
}

/// True when `image` is a non-RAW file whose stem sidecar develop block belongs to a RAW sibling.
pub fn stem_sidecar_develop_belongs_to_raw_sibling(image: &Path, fresh: bool) -> bool {
    develop_owning_raw_sibling(image, fresh).is_some()
}

/// A develop write for the non-RAW half of a RAW+JPEG pair that could only land in the shared
/// stem `.xmp`, where it would overwrite the RAW's Camera Raw settings. Same text as SwiftUI's
/// `StemSidecarDevelopOwnedByRawError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StemSidecarDevelopOwnedByRaw {
    pub image: PathBuf,
    pub raw: PathBuf,
}

impl std::fmt::Display for StemSidecarDevelopOwnedByRaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = file_name(&self.image);
        let stem = self
            .image
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let raw = file_name(&self.raw);
        write!(
            f,
            "{name} shares {stem}.xmp with its RAW file {raw}. \
             Develop settings in that sidecar belong to the RAW, so edits to {name} can't be saved there. \
             Choose a metadata write preset that writes into the image file (Simple or Professional), \
             or edit the RAW file instead."
        )
    }
}

impl std::error::Error for StemSidecarDevelopOwnedByRaw {}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Per-folder index of RAW files by lowercased stem. A listing is reused while the folder's
/// modification time is unchanged and either settled (taken more than two seconds after that
/// time, so coarse network-volume timestamps can't hide a RAW that arrived in the same tick) or,
/// for reads, less than a second old.
struct RawStemIndex {
    entries: Mutex<HashMap<PathBuf, Entry>>,
}

struct Entry {
    modified: SystemTime,
    listed_at: Instant,
    settled: bool,
    raw_by_stem: HashMap<String, PathBuf>,
}

const MAX_FOLDERS: usize = 64;
const FRESH_REUSE: Duration = Duration::from_secs(1);
const SETTLE: Duration = Duration::from_secs(2);

fn raw_index() -> &'static RawStemIndex {
    static INDEX: OnceLock<RawStemIndex> = OnceLock::new();
    INDEX.get_or_init(|| RawStemIndex {
        entries: Mutex::new(HashMap::new()),
    })
}

impl RawStemIndex {
    fn raw_file(&self, stem: &str, folder: &Path, allow_unsettled_reuse: bool) -> Option<PathBuf> {
        let key = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let modified = std::fs::symlink_metadata(&key).ok()?.modified().ok()?;
        let wanted = stem.to_lowercase();
        if let Ok(entries) = self.entries.lock()
            && let Some(cached) = entries.get(&key)
            && cached.modified == modified
            && (cached.settled
                || (allow_unsettled_reuse && cached.listed_at.elapsed() <= FRESH_REUSE))
        {
            return cached.raw_by_stem.get(&wanted).cloned();
        }

        let mut raw_by_stem: HashMap<String, PathBuf> = HashMap::new();
        for entry in std::fs::read_dir(&key).ok()?.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || !is_raw_file_name(name) {
                continue;
            }
            let Some(raw_stem) = Path::new(name).file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let raw_stem = raw_stem.to_lowercase();
            // Deterministic when several RAW formats share a stem: lowest file name wins.
            if let Some(existing) = raw_by_stem.get(&raw_stem)
                && existing.file_name().and_then(|s| s.to_str()).unwrap_or("") < name
            {
                continue;
            }
            raw_by_stem.insert(raw_stem, folder.join(name));
        }
        let settled = SystemTime::now()
            .duration_since(modified)
            .map(|age| age > SETTLE)
            .unwrap_or(false);
        let found = raw_by_stem.get(&wanted).cloned();
        if let Ok(mut entries) = self.entries.lock() {
            if entries.len() >= MAX_FOLDERS && !entries.contains_key(&key) {
                entries.clear();
            }
            entries.insert(
                key,
                Entry {
                    modified,
                    listed_at: Instant::now(),
                    settled,
                    raw_by_stem,
                },
            );
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn non_raw_with_raw_sibling_is_owned_case_insensitively() {
        let tmp = TempDir::new("ownership");
        std::fs::write(tmp.join("IMG_0001.JPG"), b"jpeg").unwrap();
        std::fs::write(tmp.join("img_0001.cr3"), b"raw").unwrap();
        std::fs::write(tmp.join("IMG_0002.JPG"), b"jpeg").unwrap();
        std::fs::write(tmp.join(".IMG_0003.NEF"), b"hidden raw").unwrap();
        std::fs::write(tmp.join("IMG_0003.JPG"), b"jpeg").unwrap();

        let owner = develop_owning_raw_sibling(&tmp.join("IMG_0001.JPG"), true).unwrap();
        assert_eq!(owner.file_name().unwrap(), "img_0001.cr3");
        assert!(develop_owning_raw_sibling(&tmp.join("IMG_0002.JPG"), true).is_none());
        // Hidden files are not siblings.
        assert!(develop_owning_raw_sibling(&tmp.join("IMG_0003.JPG"), true).is_none());
        // A RAW owns its own sidecar.
        assert!(develop_owning_raw_sibling(&tmp.join("img_0001.cr3"), true).is_none());
    }

    #[test]
    fn several_raw_formats_pick_the_lowest_name() {
        let tmp = TempDir::new("ownership_multi");
        std::fs::write(tmp.join("A.HEIC"), b"heic").unwrap();
        std::fs::write(tmp.join("A.NEF"), b"raw").unwrap();
        std::fs::write(tmp.join("A.DNG"), b"raw").unwrap();
        let owner = develop_owning_raw_sibling(&tmp.join("A.HEIC"), true).unwrap();
        assert_eq!(owner.file_name().unwrap(), "A.DNG");
    }

    #[test]
    fn error_text_matches_swiftui() {
        let err = StemSidecarDevelopOwnedByRaw {
            image: PathBuf::from("/p/IMG_1.JPG"),
            raw: PathBuf::from("/p/IMG_1.CR3"),
        };
        assert_eq!(
            err.to_string(),
            "IMG_1.JPG shares IMG_1.xmp with its RAW file IMG_1.CR3. Develop settings in that \
             sidecar belong to the RAW, so edits to IMG_1.JPG can't be saved there. Choose a \
             metadata write preset that writes into the image file (Simple or Professional), or \
             edit the RAW file instead."
        );
    }
}
