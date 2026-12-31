//! SwiftUI's import ledger (`<destination root>/.aagedal_import_ledger.jsonl`, D17).
//!
//! An append-only JSON Lines record of what an import copied into a destination library, keyed
//! by the identity of the *source* file: original name, size and sampled checksum
//! ([`quick_hash_file`], SwiftUI `HashStream.quickHashFile`). "Skip previously imported" checks
//! it first, so a card imported by either app is recognised by both, whatever the folder layout,
//! a `-1` rename or metadata embedded into the copy since.
//!
//! Format (SwiftUI `ImportLedger.Entry`, compact `JSONEncoder` with sorted keys and unescaped
//! slashes, one line per entry): `{v, name, size, captureDate?, quickHash, destination,
//! importedAt, destinationSize?, destinationQuickHash?, finished?}`. `destination` is relative
//! to the ledger root. Each append is one `O_APPEND` write that starts on a fresh line when a
//! crash left a torn last line; unreadable lines are skipped.
//!
//! Rust entries leave out the optional `captureDate`: SwiftUI rejects a match when both sides
//! carry a capture date and they differ, so a formatting difference would hide duplicates.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::swift_codable::{SwiftJsonFormat, to_swift_json_from};

pub const LEDGER_FILE: &str = ".aagedal_import_ledger.jsonl";

const SAMPLE: u64 = 64 << 10;

/// One ledger line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerEntry {
    #[serde(default = "version_one")]
    pub v: i64,
    pub name: String,
    pub size: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_date: Option<String>,
    pub quick_hash: String,
    pub destination: String,
    pub imported_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_quick_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<bool>,
}

fn version_one() -> i64 {
    1
}

/// SwiftUI `HashStream.quickHashFile`: SHA-256 over the size (u64 LE), then for each sample its
/// offset (u64 LE) and bytes. Files over 192 KiB are sampled at the start, middle and end in
/// 64 KiB chunks; smaller files are hashed whole.
pub fn quick_hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let offsets = if size <= SAMPLE * 3 {
        vec![0]
    } else {
        vec![0, (size - SAMPLE) / 2, size - SAMPLE]
    };
    let mut hasher = crate::ingest::Sha256::new();
    hasher.update(&size.to_le_bytes());
    let mut buf = Vec::new();
    for &offset in &offsets {
        let len = if offsets.len() == 1 {
            size
        } else {
            SAMPLE.min(size - offset)
        };
        buf.resize(len as usize, 0);
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buf)?;
        hasher.update(&offset.to_le_bytes());
        hasher.update(&buf);
    }
    Ok(hasher.finalize())
}

pub fn quick_hash_hex(path: &Path) -> std::io::Result<String> {
    quick_hash_file(path).map(|d| crate::ingest::sha256_hex(&d))
}

pub fn ledger_path(root: &Path) -> PathBuf {
    root.join(LEDGER_FILE)
}

/// Ledger paths and names compare like the default case-insensitive volumes.
fn fold(text: &str) -> String {
    text.to_lowercase()
}

fn lookup_key(name: &str, size: i64) -> String {
    format!("{}|{size}", fold(name))
}

/// `path` relative to `root` with `/` separators, if it lies below it.
pub fn relative_path(path: &Path, root: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Every readable entry; a missing ledger is empty.
pub fn load(root: &Path) -> Vec<LedgerEntry> {
    let Ok(bytes) = std::fs::read(ledger_path(root)) else {
        return Vec::new();
    };
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect()
}

/// Appends `entries` in one write, creating the ledger if needed.
pub fn append(root: &Path, entries: &[LedgerEntry]) -> std::io::Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let format = SwiftJsonFormat {
        pretty: false,
        sorted_keys: true,
        escape_slashes: false,
    };
    let mut payload = Vec::new();
    for entry in entries {
        payload.extend_from_slice(to_swift_json_from(entry, format)?.as_bytes());
        payload.push(b'\n');
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(ledger_path(root))?;
    let len = file.metadata()?.len();
    if len > 0 {
        let mut last = [0u8; 1];
        file.seek(SeekFrom::Start(len - 1))?;
        if file.read_exact(&mut last).is_ok() && last[0] != b'\n' {
            payload.insert(0, b'\n');
        }
    }
    // O_APPEND: the write lands at the end however the cursor moved.
    file.write_all(&payload)
}

/// SwiftUI `ImportLedger.pathKey`: relative paths compare composed and case-folded.
fn path_key(relative: &str) -> String {
    crate::face_data_store::nfc(relative).to_lowercase()
}

/// The nearest folder at or above `path`'s folder that holds a ledger (SwiftUI
/// `ImportLedger.root(containing:)`).
pub fn root_containing(path: &Path) -> Option<PathBuf> {
    let mut folder = path.parent()?;
    loop {
        if ledger_path(folder).exists() {
            return Some(folder.to_path_buf());
        }
        folder = folder.parent()?;
    }
}

/// After a rename or a move inside a library, makes the ledger follow the files: for each move
/// whose old path is a ledger destination, appends a copy of its latest entry pointing at the
/// new path, one append per ledger (SwiftUI `ImportLedger.recordRelocations`). Without this,
/// re-inserting the card re-imports photos that were only renamed or rejected. Moves outside
/// any ledger, or out of their ledger root, are ignored. Returns the entries appended.
pub fn record_relocations(moves: &[(PathBuf, PathBuf)]) -> usize {
    let mut roots_by_folder: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut by_root: Vec<(PathBuf, Vec<&(PathBuf, PathBuf)>)> = Vec::new();
    for pair in moves {
        let folder = pair.0.parent().map(Path::to_path_buf).unwrap_or_default();
        let root = roots_by_folder.entry(folder).or_insert_with(|| root_containing(&pair.0)).clone();
        let Some(root) = root else { continue };
        match by_root.iter_mut().find(|(r, _)| *r == root) {
            Some((_, list)) => list.push(pair),
            None => by_root.push((root, vec![pair])),
        }
    }
    let mut appended = 0;
    for (root, root_moves) in by_root {
        let mut latest: HashMap<String, LedgerEntry> = HashMap::new();
        for entry in load(&root) {
            latest.insert(path_key(&entry.destination), entry);
        }
        let mut relocated = Vec::new();
        for (from, to) in root_moves {
            let (Some(old), Some(new)) = (relative_path(from, &root), relative_path(to, &root)) else {
                continue;
            };
            if old == new {
                continue;
            }
            let Some(entry) = latest.get(&path_key(&old)) else { continue };
            let moved = LedgerEntry { destination: new.clone(), ..entry.clone() };
            latest.insert(path_key(&new), moved.clone());
            relocated.push(moved);
        }
        match append(&root, &relocated) {
            Ok(()) => appended += relocated.len(),
            Err(e) => eprintln!("Could not record {} relocated import-ledger entries: {e}", relocated.len()),
        }
    }
    appended
}

/// The entry for a file just copied from `source` (hashed before a move removed it) to
/// `destination` under `root`.
pub fn entry_for(
    source_name: &str,
    source_size: u64,
    source_quick_hash: &str,
    destination: &Path,
    root: &Path,
) -> Option<LedgerEntry> {
    let relative = relative_path(destination, root)?;
    let destination_size = std::fs::metadata(destination).ok()?.len() as i64;
    let destination_quick_hash = crate::decoder::is_raw_path(destination)
        .then(|| quick_hash_hex(destination).ok())
        .flatten();
    Some(LedgerEntry {
        v: 1,
        name: source_name.to_string(),
        size: source_size as i64,
        capture_date: None,
        quick_hash: source_quick_hash.to_string(),
        destination: relative,
        imported_at: crate::swift_codable::iso8601_now(),
        destination_size: Some(destination_size),
        destination_quick_hash,
        finished: Some(true),
    })
}

/// A ledger loaded for matching sources against it.
pub struct LedgerIndex {
    root: PathBuf,
    entries: Vec<LedgerEntry>,
    latest_by_path: HashMap<String, usize>,
    by_key: HashMap<String, Vec<usize>>,
}

impl LedgerIndex {
    pub fn load(root: &Path) -> Self {
        let entries = load(root);
        let mut latest_by_path = HashMap::new();
        let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, entry) in entries.iter().enumerate() {
            latest_by_path.insert(fold(&entry.destination), i);
            by_key
                .entry(lookup_key(&entry.name, entry.size))
                .or_default()
                .push(i);
        }
        Self {
            root: root.to_path_buf(),
            entries,
            latest_by_path,
            by_key,
        }
    }

    /// The library copy that proves `source` was imported before (SwiftUI
    /// `PreviousImportDetector`, ledger step): same name, size and quick hash; the entry is the
    /// latest finished record for its destination; and the file there is still that copy.
    pub fn previous_copy(&self, source: &Path, source_quick_hash: Option<&str>) -> Option<PathBuf> {
        let name = source.file_name()?.to_string_lossy();
        let size = std::fs::metadata(source).ok()?.len() as i64;
        let indices = self.by_key.get(&lookup_key(&name, size))?;
        let owned;
        let hash = match source_quick_hash {
            Some(h) => h,
            None => {
                owned = quick_hash_hex(source).ok()?;
                &owned
            }
        };
        for &i in indices.iter().rev() {
            let entry = &self.entries[i];
            if entry.quick_hash != hash
                || self.latest_by_path.get(&fold(&entry.destination)) != Some(&i)
                || entry.finished == Some(false)
            {
                continue;
            }
            let copy = self.root.join(&entry.destination);
            if copy_is_still_this_file(&copy, entry, source) {
                return Some(copy);
            }
        }
        None
    }
}

/// A RAW copy must be byte-identical to what was copied; another image must be unchanged or
/// still carry the source's EXIF capture identity (metadata may have been embedded since).
fn copy_is_still_this_file(copy: &Path, entry: &LedgerEntry, source: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(copy) else {
        return false;
    };
    let recorded_size = entry.destination_size.unwrap_or(entry.size);
    let same_size = meta.len() as i64 == recorded_size;
    if crate::decoder::is_raw_path(copy) {
        let expected = entry
            .destination_quick_hash
            .as_deref()
            .unwrap_or(&entry.quick_hash);
        return same_size && quick_hash_hex(copy).is_ok_and(|h| h == expected);
    }
    if same_size && quick_hash_hex(copy).is_ok_and(|h| h == entry.quick_hash) {
        return true;
    }
    same_exposure(source, copy)
}

/// SwiftUI `ImportImageIdentity.isSameExposure`: equal capture time and sub-second, agreeing
/// body serials, and at least one fine discriminator.
fn same_exposure(source: &Path, copy: &Path) -> bool {
    if crate::decoder::is_raw_path(source) || crate::decoder::is_raw_path(copy) {
        return false;
    }
    let a = crate::metadata::read_metadata(source).technical;
    let b = crate::metadata::read_metadata(copy).technical;
    let text = |v: &Option<String>| {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let (Some(captured_a), Some(captured_b)) = (text(&a.captured), text(&b.captured)) else {
        return false;
    };
    let (sub_a, sub_b) = (text(&a.subsec_time_original), text(&b.subsec_time_original));
    let (serial_a, serial_b) = (text(&a.serial_number), text(&b.serial_number));
    if captured_a != captured_b || sub_a != sub_b {
        return false;
    }
    if let (Some(x), Some(y)) = (&serial_a, &serial_b)
        && x != y
    {
        return false;
    }
    sub_a.is_some() || (serial_a.is_some() && serial_b.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("apa-ledger-{}", crate::swift_codable::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn relocations_follow_renames_and_rejects_inside_the_library() {
        let root = temp_dir();
        let day = root.join("2026/12-31");
        std::fs::create_dir_all(&day).unwrap();
        let entry = |name: &str, destination: &str| LedgerEntry {
            v: 1,
            name: name.to_string(),
            size: 3,
            capture_date: None,
            quick_hash: "aa".repeat(32),
            destination: destination.to_string(),
            imported_at: "2026-12-31T10:00:00Z".to_string(),
            destination_size: Some(3),
            destination_quick_hash: None,
            finished: Some(true),
        };
        append(&root, &[entry("A.JPG", "2026/12-31/A.JPG"), entry("B.JPG", "2026/12-31/B.JPG")]).unwrap();

        let moves = vec![
            // Case differs from the ledger: still the same file on a case-insensitive volume.
            (day.join("a.jpg"), day.join(".Rejected/a.jpg")),
            (day.join("B.JPG"), day.join("Goal B.JPG")),
            // Not in the ledger, and out of the library: both ignored.
            (day.join("C.JPG"), day.join("D.JPG")),
            (day.join("B.JPG"), std::env::temp_dir().join("elsewhere.jpg")),
        ];
        assert_eq!(record_relocations(&moves), 2);
        let entries = load(&root);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[2].destination, "2026/12-31/.Rejected/a.jpg");
        assert_eq!(entries[2].name, "A.JPG");
        assert_eq!(entries[3].destination, "2026/12-31/Goal B.JPG");
        assert_eq!(root_containing(&day.join("x.jpg")), Some(root.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn quick_hash_matches_swift_sampling() {
        let dir = temp_dir();
        // Small file: size + offset 0 + whole contents.
        let small = dir.join("small.bin");
        std::fs::write(&small, b"hello").unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&5u64.to_le_bytes());
        expected.extend_from_slice(&0u64.to_le_bytes());
        expected.extend_from_slice(b"hello");
        assert_eq!(
            quick_hash_file(&small).unwrap(),
            crate::ingest::sha256_bytes(&expected)
        );

        // Large file: three 64 KiB samples.
        let size = 300_000u64;
        let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let large = dir.join("large.bin");
        std::fs::write(&large, &data).unwrap();
        let mut expected = size.to_le_bytes().to_vec();
        for offset in [0, (size - SAMPLE) / 2, size - SAMPLE] {
            expected.extend_from_slice(&offset.to_le_bytes());
            expected.extend_from_slice(&data[offset as usize..(offset + SAMPLE) as usize]);
        }
        assert_eq!(
            quick_hash_file(&large).unwrap(),
            crate::ingest::sha256_bytes(&expected)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn entries_encode_like_swift_and_survive_torn_lines() {
        let dir = temp_dir();
        // A SwiftUI line, then a torn line left by a crash.
        let swift_line = r#"{"captureDate":"2026-12-25T11:15:00Z","destination":"2026-12-25/IMG_1.JPG","destinationSize":9,"finished":true,"importedAt":"2026-12-25T12:00:00Z","name":"IMG_1.JPG","quickHash":"aa","size":9,"v":1}"#;
        std::fs::write(ledger_path(&dir), format!("{swift_line}\n{{\"name\":\"tor")).unwrap();
        let entry = LedgerEntry {
            v: 1,
            name: "DSC_0001.NEF".into(),
            size: 42,
            capture_date: None,
            quick_hash: "bb".into(),
            destination: "2026/DSC_0001.NEF".into(),
            imported_at: "2026-12-30T10:00:00Z".into(),
            destination_size: Some(42),
            destination_quick_hash: Some("bb".into()),
            finished: Some(true),
        };
        append(&dir, std::slice::from_ref(&entry)).unwrap();
        let text = std::fs::read_to_string(ledger_path(&dir)).unwrap();
        let last = text.lines().last().unwrap();
        assert_eq!(
            last,
            r#"{"destination":"2026/DSC_0001.NEF","destinationQuickHash":"bb","destinationSize":42,"finished":true,"importedAt":"2026-12-30T10:00:00Z","name":"DSC_0001.NEF","quickHash":"bb","size":42,"v":1}"#
        );
        let entries = load(&dir);
        assert_eq!(entries.len(), 2, "the torn line is skipped");
        assert_eq!(
            entries[0].capture_date.as_deref(),
            Some("2026-12-25T11:15:00Z")
        );
        assert_eq!(entries[1], entry);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn previous_copies_are_found_only_while_they_still_hold_the_file() {
        let root = temp_dir();
        let card = temp_dir();
        let source = card.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw bytes").unwrap();
        let copy = root.join("2026-12-30").join("IMG_0001-1.CR3");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(&source, &copy).unwrap();
        let hash = quick_hash_hex(&source).unwrap();
        let entry = entry_for("IMG_0001.CR3", 9, &hash, &copy, &root).unwrap();
        assert_eq!(entry.destination, "2026-12-30/IMG_0001-1.CR3");
        assert!(entry.destination_quick_hash.is_some());
        append(&root, &[entry.clone()]).unwrap();

        let index = LedgerIndex::load(&root);
        assert_eq!(index.previous_copy(&source, None), Some(copy.clone()));

        // A RAW copy that changed no longer proves the import.
        std::fs::write(&copy, b"raw bytez").unwrap();
        assert_eq!(LedgerIndex::load(&root).previous_copy(&source, None), None);

        // A later unfinished record for the same path supersedes the finished one.
        std::fs::copy(&source, &copy).unwrap();
        append(
            &root,
            &[LedgerEntry {
                finished: Some(false),
                ..entry
            }],
        )
        .unwrap();
        assert_eq!(LedgerIndex::load(&root).previous_copy(&source, None), None);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&card);
    }
}
