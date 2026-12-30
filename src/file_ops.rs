//! Photo file commands from SwiftUI's File and Edit menus, without UI:
//!
//! - **Duplicate** (`FileSystemService.duplicateImages`): `<name> copy.<ext>`, then
//!   `<name> copy 2.<ext>`…, with the `.xmp` sidecar copied verbatim, the `.photo_metadata`
//!   record copied with its `sourceFile` pointed at the copy, and a same-stem voice memo copied.
//! - **Move Rejected to Folder** (`RejectMoveService`): photos labelled Trash move into the
//!   folder's hidden `.Rejected/` sub-folder as whole bundles (photo, `.xmp`, `.photo_metadata`
//!   record, voice memo), named `<name>-1.<ext>`… on a clash. A RAW+JPEG `<stem>.xmp` is copied
//!   while a partner stays behind, and moved once none does.
//! - **Save As** output names (`ExportOutputReservationOwner.reserveOutput`): `<name>.<ext>`,
//!   then `<name> 2.<ext>`…, never the source itself.
//!
//! Every photo operation holds SwiftUI's cross-process reservation for the photo it touches.

use crate::metadata::{alt_sidecar_xmp_path, sidecar_xmp_path};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// SwiftUI `RejectMoveService.rejectedFolderName`.
pub const REJECTED_FOLDER_NAME: &str = ".Rejected";

const LOCK_WAIT: Duration = Duration::from_secs(2);

/// What a batch file operation did: `(source, result)` pairs and per-photo failures.
#[derive(Debug, Default)]
pub struct BatchOutcome {
    pub completed: Vec<(PathBuf, PathBuf)>,
    pub failures: Vec<(PathBuf, String)>,
}

fn file_name(path: &Path) -> String {
    path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string()
}

fn stem(path: &Path) -> String {
    path.file_stem().and_then(|n| n.to_str()).unwrap_or_default().to_string()
}

fn with_stem(folder: &Path, stem: &str, ext: &str) -> PathBuf {
    if ext.is_empty() { folder.join(stem) } else { folder.join(format!("{stem}.{ext}")) }
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The `.photo_metadata` records this photo owns: the current `<name>.meta.json`, and the
/// legacy `<stem>.meta.json` when its `sourceFile` names the photo.
fn owned_metadata_records(photo: &Path) -> Vec<PathBuf> {
    let mut owned = Vec::new();
    if let Some(current) = crate::metadata_sidecar::sidecar_path(photo)
        && current.is_file()
    {
        owned.push(current);
    }
    if let Some(legacy) = crate::metadata_sidecar::legacy_sidecar_path(photo)
        && legacy.is_file()
        && !owned.contains(&legacy)
        && record_source_file(&legacy).as_deref() == Some(file_name(photo).as_str())
    {
        owned.push(legacy);
    }
    owned
}

fn record_source_file(record: &Path) -> Option<String> {
    let bytes = std::fs::read(record).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    json.get("sourceFile")?.as_str().map(str::to_string)
}

/// The record's bytes with `sourceFile` naming `new_name`; every other key is kept.
fn record_for(record: &Path, new_name: &str) -> std::io::Result<Vec<u8>> {
    let bytes = std::fs::read(record)?;
    match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(serde_json::Value::Object(mut map)) => {
            map.insert("sourceFile".to_string(), serde_json::Value::String(new_name.to_string()));
            Ok(crate::metadata_sidecar::to_swift_json(&serde_json::Value::Object(map)))
        }
        // An unreadable record travels verbatim; SwiftUI quarantines it on its next read.
        _ => Ok(bytes),
    }
}

/// Where a photo's `.photo_metadata` records go when the photo becomes `dest`.
fn metadata_record_destinations(dest: &Path) -> Vec<PathBuf> {
    [crate::metadata_sidecar::sidecar_path(dest), crate::metadata_sidecar::legacy_sidecar_path(dest)]
        .into_iter()
        .flatten()
        .collect()
}

/// A same-stem `.wav` voice memo beside the photo, renamed for `dest`.
fn voice_memo_for(photo: &Path, dest: &Path) -> Option<(PathBuf, PathBuf)> {
    let wav = crate::voice_memo::discover_same_stem_wav(photo)?;
    let ext = wav.extension().and_then(|e| e.to_str()).unwrap_or("wav").to_string();
    let target = with_stem(dest.parent()?, &stem(dest), &ext);
    Some((wav, target))
}

/// Rust's own per-photo records (`<name>.xmp`, `.edits.json`, `.voice_memo.json`), renamed for
/// `dest`.
fn rust_records_for(photo: &Path, dest: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut pairs = vec![
        (alt_sidecar_xmp_path(photo), alt_sidecar_xmp_path(dest)),
        (crate::edits::EditSettings::sidecar_path(photo), crate::edits::EditSettings::sidecar_path(dest)),
    ];
    if let (Some(from), Some(to)) =
        (crate::voice_memo::voice_memo_record_path(photo), crate::voice_memo::voice_memo_record_path(dest))
    {
        pairs.push((from, to));
    }
    pairs.retain(|(from, _)| from.is_file());
    pairs
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let bytes = std::fs::read(from)?;
    write_new(to, &bytes)?;
    if let Ok(meta) = std::fs::metadata(from) {
        let _ = std::fs::set_permissions(to, meta.permissions());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Duplicate
// ---------------------------------------------------------------------------

/// SwiftUI's duplicate names: `<stem> copy`, `<stem> copy 2`, `<stem> copy 3`…
pub fn duplicate_stem(stem: &str, attempt: usize) -> String {
    if attempt <= 1 { format!("{stem} copy") } else { format!("{stem} copy {attempt}") }
}

/// Duplicates each photo beside itself. A RAW+JPEG pair duplicated together shares one copied
/// `.xmp`, so the copies keep a common stem.
pub fn duplicate_photos(sources: &[PathBuf]) -> BatchOutcome {
    let mut outcome = BatchOutcome::default();
    // `.xmp` copies made by this batch: destination → source.
    let mut copied_xmp: HashMap<PathBuf, PathBuf> = HashMap::new();
    for source in sources {
        match duplicate_one(source, &mut copied_xmp) {
            Ok((dest, warnings)) => {
                outcome.completed.push((source.clone(), dest));
                outcome.failures.extend(warnings.into_iter().map(|w| (source.clone(), w)));
            }
            Err(e) => outcome.failures.push((source.clone(), e)),
        }
    }
    outcome
}

fn duplicate_one(
    source: &Path,
    copied_xmp: &mut HashMap<PathBuf, PathBuf>,
) -> Result<(PathBuf, Vec<String>), String> {
    let folder = source.parent().ok_or("The photo has no folder")?;
    if !source.is_file() {
        return Err("The photo is no longer there".to_string());
    }
    let base = stem(source);
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or_default().to_string();
    let xmp_source = sidecar_xmp_path(source);
    let reserved = |path: &Path, copied: &HashMap<PathBuf, PathBuf>| {
        exists(path) && copied.get(path) != Some(&xmp_source)
    };
    let mut dest = PathBuf::new();
    for attempt in 1..10_000 {
        let candidate = with_stem(folder, &duplicate_stem(&base, attempt), &ext);
        let mut bundle = vec![candidate.clone(), sidecar_xmp_path(&candidate)];
        bundle.extend(metadata_record_destinations(&candidate));
        if let Some((_, wav)) = voice_memo_for(source, &candidate) {
            bundle.push(wav);
        }
        if !bundle.iter().any(|p| reserved(p, copied_xmp)) {
            dest = candidate;
            break;
        }
    }
    if dest.as_os_str().is_empty() {
        return Err("Could not find an available name for the copy".to_string());
    }

    let _source_lease =
        crate::reservation_lock::acquire_photo_waiting(source, LOCK_WAIT).map_err(|e| e.to_string())?;
    copy_new(source, &dest).map_err(|e| e.to_string())?;

    let mut warnings = Vec::new();
    // Develop edits and descriptive metadata of a RAW live in the `.xmp`; copy it verbatim.
    let xmp_dest = sidecar_xmp_path(&dest);
    if xmp_source != *source && xmp_source.is_file() && !exists(&xmp_dest) {
        match copy_new(&xmp_source, &xmp_dest) {
            Ok(()) => {
                copied_xmp.insert(xmp_dest, xmp_source.clone());
            }
            Err(e) => warnings.push(format!("The XMP sidecar was not copied: {e}")),
        }
    }
    let new_name = file_name(&dest);
    for record in owned_metadata_records(source) {
        let current = crate::metadata_sidecar::sidecar_path(source).as_deref() == Some(record.as_path());
        let target = if current {
            crate::metadata_sidecar::sidecar_path(&dest)
        } else {
            crate::metadata_sidecar::legacy_sidecar_path(&dest)
        };
        let Some(target) = target else { continue };
        if let Err(e) = record_for(&record, &new_name).and_then(|bytes| write_new(&target, &bytes)) {
            warnings.push(format!("The unsaved metadata record was not copied: {e}"));
        }
    }
    if let Some((wav, target)) = voice_memo_for(source, &dest)
        && let Err(e) = copy_new(&wav, &target)
    {
        warnings.push(format!("The voice memo was not copied: {e}"));
    }
    for (from, to) in rust_records_for(source, &dest) {
        if !exists(&to) {
            let _ = copy_new(&from, &to);
        }
    }
    Ok((dest, warnings))
}

// ---------------------------------------------------------------------------
// Move Rejected to Folder, Add to Subfolder, Move to Folder
// ---------------------------------------------------------------------------

/// SwiftUI's `.Rejected` bundle names: `<stem>`, `<stem>-1`, `<stem>-2`…
pub fn rejected_stem(stem: &str, index: usize) -> String {
    if index == 0 { stem.to_string() } else { format!("{stem}-{index}") }
}

/// Whether another photo with the same stem stays in `folder` once `photo` leaves.
fn has_surviving_stem_sibling(photo: &Path) -> bool {
    let Some(folder) = photo.parent() else { return false };
    let Ok(entries) = std::fs::read_dir(folder) else { return false };
    let photo_stem = stem(photo).to_lowercase();
    entries.flatten().map(|e| e.path()).any(|p| {
        p != photo
            && p.is_file()
            && crate::decoder::is_supported_photo(&p)
            && !file_name(&p).starts_with('.')
            && stem(&p).to_lowercase() == photo_stem
    })
}

/// Moves `sources` (photos labelled Trash) into `<folder>/.Rejected/`, each with its bundle.
/// The folder is created on first use; `completed` pairs each source with where it went.
pub fn move_rejected(sources: &[PathBuf], folder: &Path) -> (PathBuf, BatchOutcome) {
    let rejected = folder.join(REJECTED_FOLDER_NAME);
    let outcome = move_bundles(sources, &rejected);
    (rejected, outcome)
}

/// Moves each photo, with its bundle, into `destination` (Move Rejected, Add to Subfolder,
/// Move to Folder), creating it first. Clashing names get `-1`, `-2`…
pub fn move_bundles(sources: &[PathBuf], destination: &Path) -> BatchOutcome {
    let mut outcome = BatchOutcome::default();
    if sources.is_empty() {
        return outcome;
    }
    if let Err(e) = std::fs::create_dir_all(destination) {
        let name = file_name(destination);
        for source in sources {
            outcome.failures.push((source.clone(), format!("Could not create the {name} folder: {e}")));
        }
        return outcome;
    }
    // `.xmp` sidecars this batch put in the destination: destination path → source.
    let mut transferred: HashMap<PathBuf, PathBuf> = HashMap::new();
    for source in sources {
        if source.parent() == Some(destination) {
            outcome.failures.push((source.clone(), "The photo is already in that folder".to_string()));
            continue;
        }
        match move_one_bundle(source, destination, &mut transferred) {
            Ok(dest) => outcome.completed.push((source.clone(), dest)),
            Err(e) => outcome.failures.push((source.clone(), e)),
        }
    }
    outcome
}

enum XmpStep {
    None,
    Moved,
    Copied,
    ReplacedPartnerCopy,
}

fn move_one_bundle(
    source: &Path,
    rejected: &Path,
    transferred: &mut HashMap<PathBuf, PathBuf>,
) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err("The photo is no longer there".to_string());
    }
    let base = stem(source);
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or_default().to_string();
    let xmp_source = sidecar_xmp_path(source);
    let available = |path: &Path| !exists(path) || transferred.get(path) == Some(&xmp_source);
    let mut dest = None;
    for index in 0..10_000 {
        let candidate = with_stem(rejected, &rejected_stem(&base, index), &ext);
        let mut bundle = vec![candidate.clone(), sidecar_xmp_path(&candidate)];
        bundle.extend(metadata_record_destinations(&candidate));
        if let Some((_, wav)) = voice_memo_for(source, &candidate) {
            bundle.push(wav);
        }
        if bundle.iter().all(|p| available(p)) {
            dest = Some(candidate);
            break;
        }
    }
    let dest = dest.ok_or_else(|| format!("Could not find an available name in {}", file_name(rejected)))?;

    let _lease =
        crate::reservation_lock::acquire_photo_waiting(source, LOCK_WAIT).map_err(|e| e.to_string())?;
    // Decided before anything moves, while a RAW+JPEG pair is still together.
    let shared_stem = has_surviving_stem_sibling(source);
    let owned_records = owned_metadata_records(source);
    let voice_memo = voice_memo_for(source, &dest).filter(|_| !shared_stem);
    let rust_records = rust_records_for(source, &dest);

    std::fs::rename(source, &dest).map_err(|e| e.to_string())?;

    let xmp_dest = sidecar_xmp_path(&dest);
    let mut xmp_step = XmpStep::None;
    if xmp_source != *source && xmp_source.is_file() {
        let already = transferred.get(&xmp_dest) == Some(&xmp_source);
        let result = if already {
            if shared_stem {
                Ok(())
            } else {
                // The partner copied it here; retire the source now that no sibling stays.
                std::fs::rename(&xmp_source, &xmp_dest).map(|_| xmp_step = XmpStep::ReplacedPartnerCopy)
            }
        } else if shared_stem {
            copy_new(&xmp_source, &xmp_dest).map(|_| xmp_step = XmpStep::Copied)
        } else {
            std::fs::rename(&xmp_source, &xmp_dest).map(|_| xmp_step = XmpStep::Moved)
        };
        if let Err(e) = result {
            // Roll the photo back so the bundle never splits.
            let _ = std::fs::rename(&dest, source);
            return Err(format!("Its XMP sidecar could not be moved: {e}"));
        }
        if matches!(xmp_step, XmpStep::Moved | XmpStep::Copied) || already {
            transferred.insert(xmp_dest.clone(), xmp_source.clone());
        }
    }

    let new_name = file_name(&dest);
    let legacy = crate::metadata_sidecar::legacy_sidecar_path(source);
    let mut installed = Vec::new();
    for record in &owned_records {
        let current = crate::metadata_sidecar::sidecar_path(source).as_ref() == Some(record);
        let target = if current {
            crate::metadata_sidecar::sidecar_path(&dest)
        } else {
            crate::metadata_sidecar::legacy_sidecar_path(&dest)
        };
        let Some(target) = target else { continue };
        match record_for(record, &new_name).and_then(|bytes| write_new(&target, &bytes)) {
            Ok(()) => installed.push(target),
            Err(e) => {
                for path in &installed {
                    let _ = std::fs::remove_file(path);
                }
                match xmp_step {
                    XmpStep::Moved => {
                        let _ = std::fs::rename(&xmp_dest, &xmp_source);
                    }
                    XmpStep::Copied => {
                        let _ = std::fs::remove_file(&xmp_dest);
                    }
                    XmpStep::ReplacedPartnerCopy => {
                        let _ = copy_new(&xmp_dest, &xmp_source);
                    }
                    XmpStep::None => {}
                }
                let _ = std::fs::rename(&dest, source);
                return Err(format!("Its unsaved metadata record could not be moved: {e}"));
            }
        }
    }
    // The new records are on disk; now retire the old ones (a legacy record a partner still
    // reads stays).
    for record in &owned_records {
        if shared_stem && legacy.as_ref() == Some(record) {
            continue;
        }
        let _ = std::fs::remove_file(record);
    }
    if let Some((wav, target)) = voice_memo {
        let _ = std::fs::rename(wav, target);
    }
    for (from, to) in rust_records {
        if !exists(&to) {
            let _ = std::fs::rename(from, to);
        }
    }
    Ok(dest)
}

// ---------------------------------------------------------------------------
// Save As output names
// ---------------------------------------------------------------------------

/// The Save As name for attempt `n`: `<stem>.<ext>`, then `<stem> 2.<ext>`…
pub fn save_as_name(stem: &str, ext: &str, attempt: usize) -> String {
    if attempt <= 1 { format!("{stem}.{ext}") } else { format!("{stem} {attempt}.{ext}") }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Reserves a Save As destination for `source` in `folder` by creating it empty (the encoder
/// then replaces it). Never returns the source itself.
pub fn reserve_save_as_output(source: &Path, folder: &Path, ext: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let base = stem(source);
    for attempt in 1..10_000 {
        let candidate = folder.join(save_as_name(&base, ext, attempt));
        if same_file(&candidate, source) {
            continue;
        }
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no available Save As name"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_sidecar::tests::temp_folder;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    fn record(folder: &Path, name: &str, extra: &str) {
        write(
            &folder.join(".photo_metadata").join(format!("{name}.meta.json")),
            &format!(r#"{{"sourceFile":"{name}","unknownKey":"{extra}"}}"#),
        );
    }

    fn source_file(path: &Path) -> String {
        let json: serde_json::Value = serde_json::from_str(&read(path)).unwrap();
        json["sourceFile"].as_str().unwrap().to_string()
    }

    #[test]
    fn names_follow_swiftui() {
        assert_eq!(duplicate_stem("IMG_1", 1), "IMG_1 copy");
        assert_eq!(duplicate_stem("IMG_1", 3), "IMG_1 copy 3");
        assert_eq!(rejected_stem("IMG_1", 0), "IMG_1");
        assert_eq!(rejected_stem("IMG_1", 2), "IMG_1-2");
        assert_eq!(save_as_name("IMG_1", "jpg", 1), "IMG_1.jpg");
        assert_eq!(save_as_name("IMG_1", "png", 2), "IMG_1 2.png");
    }

    #[test]
    fn duplicate_copies_sidecars_and_points_the_record_at_the_copy() {
        let dir = temp_folder("dup");
        let photo = dir.join("A.jpg");
        write(&photo, "jpeg");
        write(&dir.join("A.xmp"), "<xmp/>");
        record(&dir, "A.jpg", "keep me");
        write(&dir.join("A copy.jpg"), "someone else's");

        let outcome = duplicate_photos(std::slice::from_ref(&photo));
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        let dest = &outcome.completed[0].1;
        assert_eq!(file_name(dest), "A copy 2.jpg");
        assert_eq!(read(dest), "jpeg");
        assert_eq!(read(&dir.join("A copy.jpg")), "someone else's");
        assert_eq!(read(&dir.join("A copy 2.xmp")), "<xmp/>");
        let copied = dir.join(".photo_metadata/A copy 2.jpg.meta.json");
        assert_eq!(source_file(&copied), "A copy 2.jpg");
        assert!(read(&copied).contains("keep me"));
        // The original is untouched.
        assert_eq!(source_file(&dir.join(".photo_metadata/A.jpg.meta.json")), "A.jpg");
        assert!(dir.join("A.xmp").is_file());
    }

    #[test]
    fn duplicating_a_raw_jpeg_pair_shares_one_copied_xmp() {
        let dir = temp_folder("dup-pair");
        let raw = dir.join("P.CR3");
        let jpg = dir.join("P.JPG");
        write(&raw, "raw");
        write(&jpg, "jpg");
        write(&dir.join("P.xmp"), "<pair/>");
        let outcome = duplicate_photos(&[raw, jpg]);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        let names: Vec<String> = outcome.completed.iter().map(|(_, d)| file_name(d)).collect();
        assert_eq!(names, ["P copy.CR3", "P copy.JPG"]);
        assert_eq!(read(&dir.join("P copy.xmp")), "<pair/>");
    }

    #[test]
    fn move_rejected_moves_the_bundle_and_renames_on_a_clash() {
        let dir = temp_folder("reject");
        let photo = dir.join("B.jpg");
        write(&photo, "jpeg");
        write(&dir.join("B.xmp"), "<b/>");
        record(&dir, "B.jpg", "opaque");
        write(&dir.join(".Rejected/B.jpg"), "older reject");

        let (rejected, outcome) = move_rejected(std::slice::from_ref(&photo), &dir);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        assert_eq!(rejected, dir.join(".Rejected"));
        let dest = &outcome.completed[0].1;
        assert_eq!(dest, &dir.join(".Rejected/B-1.jpg"));
        assert!(!photo.exists() && !dir.join("B.xmp").exists());
        assert_eq!(read(&dir.join(".Rejected/B-1.xmp")), "<b/>");
        let moved = dir.join(".Rejected/.photo_metadata/B-1.jpg.meta.json");
        assert_eq!(source_file(&moved), "B-1.jpg");
        assert!(read(&moved).contains("opaque"));
        assert!(!dir.join(".photo_metadata/B.jpg.meta.json").exists());
        assert_eq!(read(&dir.join(".Rejected/B.jpg")), "older reject");
    }

    #[test]
    fn rejecting_half_a_pair_copies_the_shared_xmp_and_the_other_half_moves_it() {
        let dir = temp_folder("reject-pair");
        let raw = dir.join("C.NEF");
        let jpg = dir.join("C.jpg");
        write(&raw, "raw");
        write(&jpg, "jpg");
        write(&dir.join("C.xmp"), "<c/>");

        // Only the JPEG is rejected: the RAW keeps its sidecar, the JPEG gets a copy.
        let (_, outcome) = move_rejected(std::slice::from_ref(&jpg), &dir);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        assert_eq!(read(&dir.join("C.xmp")), "<c/>");
        assert_eq!(read(&dir.join(".Rejected/C.xmp")), "<c/>");

        // Both halves together: one shared sidecar ends up in .Rejected, none is left behind.
        let dir = temp_folder("reject-both");
        let raw = dir.join("D.NEF");
        let jpg = dir.join("D.jpg");
        write(&raw, "raw");
        write(&jpg, "jpg");
        write(&dir.join("D.xmp"), "<d/>");
        let (_, outcome) = move_rejected(&[raw, jpg], &dir);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        let names: Vec<String> = outcome.completed.iter().map(|(_, d)| file_name(d)).collect();
        assert_eq!(names, ["D.NEF", "D.jpg"]);
        assert!(!dir.join("D.xmp").exists());
        assert_eq!(read(&dir.join(".Rejected/D.xmp")), "<d/>");
    }

    #[test]
    fn save_as_never_targets_the_source_and_skips_taken_names() {
        let dir = temp_folder("saveas");
        let photo = dir.join("E.jpg");
        write(&photo, "jpeg");
        let first = reserve_save_as_output(&photo, &dir, "jpg").unwrap();
        assert_eq!(file_name(&first), "E 2.jpg");
        let second = reserve_save_as_output(&photo, &dir, "jpg").unwrap();
        assert_eq!(file_name(&second), "E 3.jpg");
        let png = reserve_save_as_output(&photo, &dir.join("Edited_PNG"), "png").unwrap();
        assert_eq!(png, dir.join("Edited_PNG/E.png"));
        assert_eq!(read(&photo), "jpeg");
    }
}
