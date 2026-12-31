//! Photo file commands from SwiftUI's File and Edit menus, without UI:
//!
//! - **Duplicate** (`FileSystemService.duplicateImages`): `<name> copy.<ext>`, then
//!   `<name> copy 2.<ext>`…, with the `.xmp` sidecar copied verbatim, the `.photo_metadata`
//!   record copied with its `sourceFile` pointed at the copy, and the voice memo copied.
//! - **Move Rejected to Folder** (`RejectMoveService`): photos labelled Trash move into the
//!   folder's hidden `.Rejected/` sub-folder as whole bundles (photo, `.xmp`, `.photo_metadata`
//!   record, voice memo), named `<name>-1.<ext>`… on a clash. A RAW+JPEG `<stem>.xmp` is copied
//!   while a partner stays behind, and moved once none does. A copy that ends up beside only the
//!   JPEG loses the RAW's develop settings once the batch is done.
//!
//! A voice memo linked by SwiftUI's `.<photo>.voice-memo.json` travels with its record, which is
//! rewritten for the new name ([`crate::photo_companions`]); a memo other photos also link is
//! copied. Without a link, a same-stem `.wav` travels as before.
//! - **Save As** output names (`ExportOutputReservationOwner.reserveOutput`): `<name>.<ext>`,
//!   then `<name> 2.<ext>`…, never the source itself.
//!
//! Which sidecars travel with a photo is decided by [`crate::sidecar_ownership`], the rule trash
//! and rename share. Every photo operation holds SwiftUI's cross-process reservation for the
//! photo it touches. Like SwiftUI's `FileSystemService` and `RejectMoveService`, these leave
//! named develop version catalogs (`.photo_versions`, keyed by the photo's bytes) alone.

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

/// The `.photo_metadata` records (current and legacy name) that go with this photo: those whose
/// `sourceFile` names it ([`crate::sidecar_ownership`], shared with trash and rename).
fn owned_metadata_records(photo: &Path) -> Vec<PathBuf> {
    let records: Vec<PathBuf> = metadata_record_destinations(photo);
    crate::sidecar_ownership::exclusively_owned_sidecars(photo)
        .into_iter()
        .filter(|p| records.contains(p))
        .collect()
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
    // `.xmp` copies of a pair that includes a RAW: (source photo, copy).
    let mut split_pair_sidecars: Vec<(PathBuf, PathBuf)> = Vec::new();
    for source in sources {
        let Some(folder) = source.parent() else {
            outcome.failures.push((source.clone(), tr!("The photo has no folder").to_string()));
            continue;
        };
        match copy_one(source, folder, &duplicate_stem, 1, &mut copied_xmp, &mut split_pair_sidecars) {
            Ok((dest, warnings)) => {
                outcome.completed.push((source.clone(), dest));
                outcome.failures.extend(warnings.into_iter().map(|w| (source.clone(), w)));
            }
            Err(e) => outcome.failures.push((source.clone(), e)),
        }
    }
    detach_split_pairs(&split_pair_sidecars, &mut outcome, false);
    outcome
}

/// Copies each photo, with its bundle, into another folder (a tab's Copy Selected Photos Here),
/// carrying what Duplicate carries. Clashing names get `-1`, `-2`… like a move.
pub fn copy_bundles(sources: &[PathBuf], destination: &Path) -> BatchOutcome {
    let mut outcome = BatchOutcome::default();
    if !destination.is_dir() {
        for source in sources {
            outcome.failures.push((source.clone(), tr!("The destination folder is no longer there").to_string()));
        }
        return outcome;
    }
    let mut copied_xmp: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut split_pair_sidecars: Vec<(PathBuf, PathBuf)> = Vec::new();
    for source in sources {
        if source.parent() == Some(destination) {
            outcome.failures.push((source.clone(), tr!("The photo is already in that folder").to_string()));
            continue;
        }
        match copy_one(source, destination, &rejected_stem, 0, &mut copied_xmp, &mut split_pair_sidecars) {
            Ok((dest, warnings)) => {
                outcome.completed.push((source.clone(), dest));
                outcome.failures.extend(warnings.into_iter().map(|w| (source.clone(), w)));
            }
            Err(e) => outcome.failures.push((source.clone(), e)),
        }
    }
    detach_split_pairs(&split_pair_sidecars, &mut outcome, false);
    outcome
}

/// After a batch that split RAW+JPEG pairs: strips the RAW's develop block from each recorded
/// `.xmp` left beside only non-RAW photos, reporting failures per source photo (SwiftUI
/// `appendSplitPairDetachFailures`).
fn detach_split_pairs(sidecars: &[(PathBuf, PathBuf)], outcome: &mut BatchOutcome, rejected_move: bool) {
    let paths: Vec<PathBuf> = sidecars.iter().map(|(_, s)| s.clone()).collect();
    for (sidecar, error) in crate::photo_companions::detach_raw_develop_after_split(&paths) {
        let source = sidecars.iter().find(|(_, s)| *s == sidecar).map_or(sidecar.clone(), |(p, _)| p.clone());
        let name = file_name(&sidecar);
        let message = if rejected_move {
            tr!("Photo moved, but the RAW's develop settings could not be removed from %@, so the JPEG beside it may show them: %@", name, error)
        } else {
            tr!("The RAW's develop settings could not be removed from %@, so the JPEG beside it may show them: %@", name, error)
        };
        outcome.failures.push((source, message));
    }
}

/// Copies `source` and its bundle into `folder` under the first free `stem_for(base, n)` from
/// `first` on.
fn copy_one(
    source: &Path,
    folder: &Path,
    stem_for: &dyn Fn(&str, usize) -> String,
    first: usize,
    copied_xmp: &mut HashMap<PathBuf, PathBuf>,
    split_pair_sidecars: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(PathBuf, Vec<String>), String> {
    if !source.is_file() {
        return Err(tr!("The photo is no longer there").to_string());
    }
    let base = stem(source);
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or_default().to_string();
    let xmp_source = sidecar_xmp_path(source);
    let reserved = |path: &Path, copied: &HashMap<PathBuf, PathBuf>| {
        exists(path) && copied.get(path) != Some(&xmp_source)
    };
    // A linked memo that can't be used stops the copy before anything is written.
    let linked = crate::photo_companions::linked_memo(source)?;
    let mut dest = PathBuf::new();
    for attempt in first..10_000 {
        let candidate = with_stem(folder, &stem_for(&base, attempt), &ext);
        let mut bundle = vec![candidate.clone(), sidecar_xmp_path(&candidate)];
        bundle.extend(metadata_record_destinations(&candidate));
        bundle.extend(crate::sidecar_ownership::voice_memo_record_path(&candidate));
        match &linked {
            Some(linked) => bundle.push(linked.copy_destination(&candidate)),
            None => bundle.extend(voice_memo_for(source, &candidate).map(|(_, wav)| wav)),
        }
        if !bundle.iter().any(|p| reserved(p, copied_xmp)) {
            dest = candidate;
            break;
        }
    }
    if dest.as_os_str().is_empty() {
        return Err(tr!("Could not find an available name for the copy").to_string());
    }

    let _source_lease =
        crate::reservation_lock::acquire_photo_waiting(source, LOCK_WAIT).map_err(|e| e.to_string())?;
    // The photo, its linked memo and a fresh record are one step: all or nothing.
    let memo_copy = match &linked {
        Some(linked) => {
            let memo_dest = linked.copy_destination(&dest);
            let record_dest = crate::sidecar_ownership::voice_memo_record_path(&dest)
                .ok_or(tr!("The photo has no usable name"))?;
            Some((linked.record_for(source, &dest, &memo_dest)?, memo_dest, record_dest))
        }
        None => None,
    };
    copy_new(source, &dest).map_err(|e| e.to_string())?;
    if let (Some(linked), Some((record, memo_dest, record_dest))) = (&linked, &memo_copy) {
        let installed = copy_new(&linked.memo, memo_dest).and_then(|()| {
            write_new(record_dest, record).inspect_err(|_| {
                let _ = std::fs::remove_file(memo_dest);
            })
        });
        if let Err(e) = installed {
            let _ = std::fs::remove_file(&dest);
            return Err(tr!("The photo and voice memo couldn't be copied: %@", e));
        }
    }

    let mut warnings = Vec::new();
    // Develop edits and descriptive metadata of a RAW live in the `.xmp`; copy it verbatim.
    let xmp_dest = sidecar_xmp_path(&dest);
    if xmp_source != *source && xmp_source.is_file() && !exists(&xmp_dest) {
        let belongs_to_raw = crate::photo_companions::stem_group_includes_raw(source);
        match copy_new(&xmp_source, &xmp_dest) {
            Ok(()) => {
                copied_xmp.insert(xmp_dest.clone(), xmp_source.clone());
                if belongs_to_raw {
                    split_pair_sidecars.push((source.to_path_buf(), xmp_dest));
                }
            }
            Err(e) => warnings.push(tr!("The XMP sidecar was not copied: %@", e)),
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
            warnings.push(tr!("The unsaved metadata record was not copied: %@", e));
        }
    }
    if linked.is_none()
        && let Some((wav, target)) = voice_memo_for(source, &dest)
        && let Err(e) = copy_new(&wav, &target)
    {
        warnings.push(tr!("The voice memo was not copied: %@", e));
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

/// Moves `sources` (photos labelled Trash) into `<folder>/.Rejected/`, each with its bundle.
/// The folder is created on first use; `completed` pairs each source with where it went.
pub fn move_rejected(sources: &[PathBuf], folder: &Path) -> (PathBuf, BatchOutcome) {
    let rejected = folder.join(REJECTED_FOLDER_NAME);
    let outcome = move_bundles_into(sources, &rejected, true);
    (rejected, outcome)
}

/// Moves each photo, with its bundle, into `destination` (Add to Subfolder, Move to Folder),
/// creating it first. Clashing names get `-1`, `-2`…
pub fn move_bundles(sources: &[PathBuf], destination: &Path) -> BatchOutcome {
    move_bundles_into(sources, destination, false)
}

fn move_bundles_into(sources: &[PathBuf], destination: &Path, rejected_move: bool) -> BatchOutcome {
    let mut outcome = BatchOutcome::default();
    if sources.is_empty() {
        return outcome;
    }
    if let Err(e) = std::fs::create_dir_all(destination) {
        let name = file_name(destination);
        for source in sources {
            outcome.failures.push((source.clone(), tr!("Could not create the %@ folder: %@", name, e)));
        }
        return outcome;
    }
    // `.xmp` sidecars this batch put in the destination: destination path → source.
    let mut transferred: HashMap<PathBuf, PathBuf> = HashMap::new();
    // Both halves of every RAW+JPEG `.xmp` this batch split: (source photo, sidecar).
    let mut split_pair_sidecars: Vec<(PathBuf, PathBuf)> = Vec::new();
    for source in sources {
        if source.parent() == Some(destination) {
            outcome.failures.push((source.clone(), tr!("The photo is already in that folder").to_string()));
            continue;
        }
        match move_one_bundle(source, destination, &mut transferred, &mut split_pair_sidecars) {
            Ok(dest) => outcome.completed.push((source.clone(), dest)),
            Err(e) => outcome.failures.push((source.clone(), e)),
        }
    }
    detach_split_pairs(&split_pair_sidecars, &mut outcome, rejected_move);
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
    split_pair_sidecars: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err(tr!("The photo is no longer there").to_string());
    }
    let base = stem(source);
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or_default().to_string();
    let xmp_source = sidecar_xmp_path(source);
    let available = |path: &Path| !exists(path) || transferred.get(path) == Some(&xmp_source);
    // A linked memo that can't be used stops the move before anything moves.
    let linked = crate::photo_companions::linked_memo(source)?;
    let mut dest = None;
    for index in 0..10_000 {
        let candidate = with_stem(rejected, &rejected_stem(&base, index), &ext);
        let mut bundle = vec![candidate.clone(), sidecar_xmp_path(&candidate)];
        bundle.extend(metadata_record_destinations(&candidate));
        bundle.extend(crate::sidecar_ownership::voice_memo_record_path(&candidate));
        match &linked {
            Some(linked) => bundle.push(linked.move_destination(&candidate)),
            None => bundle.extend(voice_memo_for(source, &candidate).map(|(_, wav)| wav)),
        }
        if bundle.iter().all(|p| available(p)) {
            dest = Some(candidate);
            break;
        }
    }
    let dest = dest.ok_or_else(|| tr!("Could not find an available name in %@", file_name(rejected)))?;

    let _lease =
        crate::reservation_lock::acquire_photo_waiting(source, LOCK_WAIT).map_err(|e| e.to_string())?;
    // Decided before anything moves, while a RAW+JPEG pair is still together.
    let shared_stem = crate::sidecar_ownership::has_surviving_stem_sibling(source);
    let owned_records = owned_metadata_records(source);
    let voice_memo = voice_memo_for(source, &dest).filter(|_| !shared_stem && linked.is_none());
    let rust_records = rust_records_for(source, &dest);
    let xmp_dest = sidecar_xmp_path(&dest);
    let xmp_belongs_to_raw = transferred.get(&xmp_dest) != Some(&xmp_source)
        && xmp_source.is_file()
        && crate::photo_companions::stem_group_includes_raw(source);
    // The linked memo's new home and record, hashed while the files are still in place.
    let memo_move = match &linked {
        Some(linked) => {
            let memo_dest = linked.move_destination(&dest);
            let record_dest = crate::sidecar_ownership::voice_memo_record_path(&dest)
                .ok_or(tr!("The photo has no usable name"))?;
            Some((linked.record_for(source, &dest, &memo_dest)?, memo_dest, record_dest))
        }
        None => None,
    };

    std::fs::rename(source, &dest).map_err(|e| e.to_string())?;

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
            return Err(tr!("Its XMP sidecar could not be moved: %@", e));
        }
        if matches!(xmp_step, XmpStep::Moved | XmpStep::Copied) || already {
            transferred.insert(xmp_dest.clone(), xmp_source.clone());
        }
    }

    // Puts the photo and its `.xmp` back so the bundle never splits.
    let undo_photo_and_xmp = |xmp_step: &XmpStep| {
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
    };
    let new_name = file_name(&dest);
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
                undo_photo_and_xmp(&xmp_step);
                return Err(tr!("Its unsaved metadata record could not be moved: %@", e));
            }
        }
    }
    // The linked memo moves (or, when shared, is copied) and gets a record for the new name.
    if let (Some(linked), Some((record, memo_dest, record_dest))) = (&linked, &memo_move) {
        let memo_step = if linked.shared {
            copy_new(&linked.memo, memo_dest)
        } else {
            std::fs::rename(&linked.memo, memo_dest)
        };
        let result = memo_step.and_then(|()| {
            write_new(record_dest, record).inspect_err(|_| {
                if linked.shared {
                    let _ = std::fs::remove_file(memo_dest);
                } else {
                    let _ = std::fs::rename(memo_dest, &linked.memo);
                }
            })
        });
        if let Err(e) = result {
            for path in &installed {
                let _ = std::fs::remove_file(path);
            }
            undo_photo_and_xmp(&xmp_step);
            return Err(tr!("Its voice memo could not be moved: %@", e));
        }
        let _ = std::fs::remove_file(&linked.record);
    }
    if matches!(xmp_step, XmpStep::Copied) && xmp_belongs_to_raw {
        split_pair_sidecars.push((source.to_path_buf(), xmp_dest.clone()));
        split_pair_sidecars.push((source.to_path_buf(), xmp_source.clone()));
    }
    // The new records are on disk; now retire the old ones.
    for record in &owned_records {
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

    fn link(folder: &Path, photo: &str, memo: &str) {
        write(
            &folder.join(format!(".{photo}.voice-memo.json")),
            &format!(
                r#"{{"schemaVersion":2,"profileIdentifier":"test","imageFilename":"{photo}","memoFilename":"{memo}"}}"#
            ),
        );
    }

    fn linked_names(record: &Path) -> (String, String) {
        let json: serde_json::Value = serde_json::from_str(&read(record)).unwrap();
        assert_eq!(json["schemaVersion"], 2);
        assert_eq!(json["provenance"], "capturedAssociation");
        assert!(json["imageIdentity"]["sha256"].as_str().is_some_and(|s| s.len() == 64));
        (json["imageFilename"].as_str().unwrap().to_string(), json["memoFilename"].as_str().unwrap().to_string())
    }

    #[test]
    fn a_linked_memo_travels_with_its_photo_under_swiftui_names() {
        let dir = temp_folder("linked-move");
        write(&dir.join("A.jpg"), "a");
        write(&dir.join("A.jpg.m4a"), "audio");
        link(&dir, "A.jpg", "A.jpg.m4a");
        write(&dir.join(".Rejected/A.jpg"), "older reject");

        // An exclusive memo moves and takes the photo's new stem.
        let (_, outcome) = move_rejected(&[dir.join("A.jpg")], &dir);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        assert!(!dir.join("A.jpg.m4a").exists() && !dir.join(".A.jpg.voice-memo.json").exists());
        assert_eq!(read(&dir.join(".Rejected/A-1.m4a")), "audio");
        let names = linked_names(&dir.join(".Rejected/.A-1.jpg.voice-memo.json"));
        assert_eq!(names, ("A-1.jpg".to_string(), "A-1.m4a".to_string()));

        // A memo two photos share is copied under the moving photo's full name and stays.
        let dir = temp_folder("linked-shared");
        for photo in ["S.NEF", "S.jpg"] {
            write(&dir.join(photo), photo);
            link(&dir, photo, "S.wav");
        }
        write(&dir.join("S.wav"), "shared");
        let (_, outcome) = move_rejected(&[dir.join("S.jpg")], &dir);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        assert_eq!(read(&dir.join("S.wav")), "shared");
        assert!(dir.join(".S.NEF.voice-memo.json").exists() && !dir.join(".S.jpg.voice-memo.json").exists());
        assert_eq!(read(&dir.join(".Rejected/S.jpg.wav")), "shared");
        let names = linked_names(&dir.join(".Rejected/.S.jpg.voice-memo.json"));
        assert_eq!(names, ("S.jpg".to_string(), "S.jpg.wav".to_string()));

        // A copy gets its own memo and record; the original keeps both.
        let outcome = duplicate_photos(&[dir.join("S.NEF")]);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        assert_eq!(read(&dir.join("S copy.wav")), "shared");
        let names = linked_names(&dir.join(".S copy.NEF.voice-memo.json"));
        assert_eq!(names, ("S copy.NEF".to_string(), "S copy.wav".to_string()));
        assert!(dir.join(".S.NEF.voice-memo.json").exists() && dir.join("S.wav").exists());
    }

    #[test]
    fn a_missing_linked_memo_stops_the_move() {
        let dir = temp_folder("linked-missing");
        write(&dir.join("M.jpg"), "m");
        link(&dir, "M.jpg", "gone.m4a");
        let (_, outcome) = move_rejected(&[dir.join("M.jpg")], &dir);
        assert!(outcome.completed.is_empty());
        assert_eq!(outcome.failures.len(), 1);
        assert!(dir.join("M.jpg").exists() && dir.join(".M.jpg.voice-memo.json").exists());
    }

    #[test]
    fn splitting_a_pair_strips_raw_develop_from_the_copy_beside_the_jpeg() {
        const XMP: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" crs:Exposure2012="+1.00" crs:HasSettings="True"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Goal</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
        let dir = temp_folder("split-detach");
        write(&dir.join("R.ARW"), "raw");
        write(&dir.join("R.jpg"), "jpg");
        write(&dir.join("R.xmp"), XMP);

        let (_, outcome) = move_rejected(&[dir.join("R.jpg")], &dir);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        let copy = read(&dir.join(".Rejected/R.xmp"));
        assert!(!copy.contains("Exposure2012") && copy.contains("Goal"), "{copy}");
        assert_eq!(read(&dir.join("R.xmp")), XMP);

        // Duplicating only the JPEG half does the same to the copy.
        write(&dir.join("R.jpg"), "jpg");
        let outcome = duplicate_photos(&[dir.join("R.jpg")]);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        let copy = read(&dir.join("R copy.xmp"));
        assert!(!copy.contains("Exposure2012") && copy.contains("Goal"), "{copy}");

        // Duplicating both halves keeps it: the copied RAW sits beside the copied sidecar.
        std::fs::remove_file(dir.join("R copy.jpg")).unwrap();
        std::fs::remove_file(dir.join("R copy.xmp")).unwrap();
        let outcome = duplicate_photos(&[dir.join("R.ARW"), dir.join("R.jpg")]);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        assert!(read(&dir.join("R copy.xmp")).contains("Exposure2012"));
    }

    #[test]
    fn copying_into_another_folder_keeps_the_source_and_renames_on_a_clash() {
        let dir = temp_folder("copy-into");
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        write(&dir.join("IMG_1.CR3"), "raw");
        write(&dir.join("IMG_1.xmp"), "<x/>");
        record(&dir, "IMG_1.CR3", "kept");

        for expected in ["IMG_1.CR3", "IMG_1-1.CR3"] {
            let outcome = copy_bundles(&[dir.join("IMG_1.CR3")], &other);
            assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
            assert_eq!(outcome.completed[0].1, other.join(expected));
        }
        assert_eq!(read(&other.join("IMG_1-1.xmp")), "<x/>");
        assert_eq!(source_file(&other.join(".photo_metadata/IMG_1-1.CR3.meta.json")), "IMG_1-1.CR3");
        assert!(dir.join("IMG_1.CR3").exists() && dir.join("IMG_1.xmp").exists());
        assert_eq!(copy_bundles(&[dir.join("IMG_1.CR3")], &dir).failures.len(), 1);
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
