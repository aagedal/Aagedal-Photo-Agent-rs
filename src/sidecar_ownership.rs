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
//!
//! It also decides which sidecars go with a photo that is trashed or renamed, for both
//! [`crate::trash`] and [`crate::rename`]:
//! - the stem `.xmp` is shared by every photo or video with that stem, so it stays while one of
//!   them stays ([`StemSiblings`], SwiftUI's `hasSurvivingStemSibling`);
//! - a `.photo_metadata` record goes only with the photo its `sourceFile` names
//!   ([`record_owner`], [`exclusively_owned_sidecars`]).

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

// ---------------------------------------------------------------------------------------------
// Which sidecars go with a photo that is trashed or renamed
// ---------------------------------------------------------------------------------------------

fn folder_of(photo: &Path) -> &Path {
    match photo.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// A file that shares a stem-named sidecar with same-stem files: a photo or a video (a Live
/// Photo or camera pair). SwiftUI: `SupportedImageFormats.isSupported || isVideo`.
fn is_stem_media(path: &Path) -> bool {
    crate::decoder::is_supported_photo(path) || crate::video_tools::is_video_path(path)
}

/// Photos and videos by folder and lower-cased stem, each folder listed once per operation.
#[derive(Default)]
pub struct StemSiblings {
    folders: HashMap<PathBuf, Option<HashMap<String, Vec<PathBuf>>>>,
}

impl StemSiblings {
    /// The other photos and videos in `photo`'s folder with its stem (case-insensitive; hidden
    /// files and directories excluded). `None` when the folder can't be listed.
    pub fn of(&mut self, photo: &Path) -> Option<Vec<PathBuf>> {
        let folder = folder_of(photo).to_path_buf();
        let stem = photo.file_stem()?.to_str()?.to_lowercase();
        let listing = self
            .folders
            .entry(folder.clone())
            .or_insert_with(|| list_stem_media(&folder));
        let members = listing.as_ref()?.get(&stem).cloned().unwrap_or_default();
        Some(
            members
                .into_iter()
                .filter(|p| p.file_name() != photo.file_name())
                .collect(),
        )
    }
}

fn list_stem_media(folder: &Path) -> Option<HashMap<String, Vec<PathBuf>>> {
    let mut out: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let path = folder.join(name);
        // An unreadable or linked sibling still keeps its shared carrier; a directory doesn't.
        if name.starts_with('.') || !is_stem_media(&path) || entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        out.entry(stem.to_lowercase()).or_default().push(path);
    }
    Some(out)
}

/// True while another photo or video with `photo`'s stem stays in its folder, so the shared
/// stem `.xmp` must stay too (SwiftUI's `hasSurvivingStemSibling`). An unlistable folder counts
/// as having one: when in doubt the carrier stays.
pub fn has_surviving_stem_sibling(photo: &Path) -> bool {
    StemSiblings::default()
        .of(photo)
        .is_none_or(|siblings| !siblings.is_empty())
}

/// The `sourceFile` a `.photo_metadata` record names, when it is a JSON object that has one.
pub fn record_owner(record: &Path) -> Option<String> {
    let bytes = std::fs::read(record).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("sourceFile")?.as_str().map(str::to_string)
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// The sidecars that belong only to `photo`, taken along when it leaves its folder (SwiftUI's
/// `exclusivelyOwnedSidecars`): the stem `.xmp` unless a same-stem photo or video stays, and the
/// `.photo_metadata` records (current and legacy name) whose `sourceFile` is this photo. This
/// app's per-file carriers, `<name>.xmp` and `.edits.json`, always belong to it. Links and
/// anything ambiguous stay in place.
pub fn exclusively_owned_sidecars(photo: &Path) -> Vec<PathBuf> {
    let mut owned = Vec::new();
    let stem_xmp = crate::metadata::sidecar_xmp_path(photo);
    if stem_xmp != photo && is_regular_file(&stem_xmp) && !has_surviving_stem_sibling(photo) {
        owned.push(stem_xmp);
    }
    for own in [
        crate::metadata::alt_sidecar_xmp_path(photo),
        crate::edits::EditSettings::sidecar_path(photo),
    ] {
        if own != photo && is_regular_file(&own) && !owned.contains(&own) {
            owned.push(own);
        }
    }
    let name = photo.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    for record in [
        crate::metadata_sidecar::sidecar_path(photo),
        crate::metadata_sidecar::legacy_sidecar_path(photo),
    ]
    .into_iter()
    .flatten()
    {
        if is_regular_file(&record)
            && !owned.contains(&record)
            && record_owner(&record).as_deref() == Some(name)
        {
            owned.push(record);
        }
    }
    owned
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

// MARK: - Voice memo companions

/// SwiftUI `VoiceMemoCompanionRepository.recordSuffix`.
pub const VOICE_MEMO_RECORD_SUFFIX: &str = ".voice-memo.json";

const VOICE_MEMO_LINK_DAMAGED: &str = "The saved voice memo link is damaged. It was left as it is.";

/// SwiftUI's memo link for a photo: `<folder>/.<filename>.voice-memo.json`.
pub fn voice_memo_record_path(photo: &Path) -> Option<PathBuf> {
    let name = photo.file_name()?.to_str()?;
    Some(folder_of(photo).join(format!(".{name}{VOICE_MEMO_RECORD_SUFFIX}")))
}

/// The fields of SwiftUI's `VoiceMemoCompanionRecord` that rename and transcripts need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceMemoLink {
    pub profile_identifier: String,
    pub image_filename: String,
    pub memo_filename: String,
}

fn unsafe_link_filename(name: &str) -> String {
    format!("The voice memo link names a file that can't be used safely: {name}")
}

/// SwiftUI `VoiceMemoCompanionRepository.validateFilename`.
fn is_safe_link_filename(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\\')
}

/// Port of `VoiceMemoCompanionRecord.init(from:)` plus the repository's `decodedRecord` checks:
/// schema 1 or 2, the three names required and safe, a non-blank profile, and any content
/// identity with a non-negative byte count and a lowercase SHA-256. Errors are SwiftUI's text.
pub fn decode_voice_memo_link(bytes: &[u8]) -> Result<VoiceMemoLink, String> {
    use serde_json::Value;
    let damaged = || VOICE_MEMO_LINK_DAMAGED.to_string();
    let value: Value = serde_json::from_slice(bytes).map_err(|_| damaged())?;
    let object = value.as_object().ok_or_else(damaged)?;
    let version = object.get("schemaVersion").and_then(Value::as_i64).ok_or_else(damaged)?;
    if version != 1 && version != 2 {
        return Err(crate::tr!(
            "This voice memo link was saved by a newer version of Photo Agent (format %lld). Update Photo Agent to use it.",
            version
        ));
    }
    let string = |key: &str| {
        object.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(damaged)
    };
    let link = VoiceMemoLink {
        profile_identifier: string("profileIdentifier")?,
        image_filename: string("imageFilename")?,
        memo_filename: string("memoFilename")?,
    };
    let present = |key: &str| object.get(key).filter(|v| !v.is_null());
    for key in ["imageIdentity", "memoIdentity"] {
        if let Some(identity) = present(key) {
            let byte_count = identity.get("byteCount").and_then(Value::as_i64);
            let sha = identity.get("sha256").and_then(Value::as_str);
            let valid = byte_count.is_some_and(|n| n >= 0)
                && sha.is_some_and(|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            if !valid {
                return Err(damaged());
            }
        }
    }
    if let Some(provenance) = present("provenance") {
        const KNOWN: [&str; 5] = [
            "capturedAssociation",
            "archiveDerivative",
            "exactRecovery",
            "exactReassociation",
            "explicitReplacement",
        ];
        if !provenance.as_str().is_some_and(|p| KNOWN.contains(&p)) {
            return Err(damaged());
        }
    }
    if let Some(hint) = present("imageDiscoveryHint")
        && hint.get("canonicalPath").and_then(Value::as_str).is_none()
    {
        return Err(damaged());
    }
    for name in [&link.image_filename, &link.memo_filename] {
        if !is_safe_link_filename(name) {
            return Err(unsafe_link_filename(name));
        }
    }
    if link.profile_identifier.trim().is_empty() {
        return Err(damaged());
    }
    Ok(link)
}

/// SwiftUI `effectiveMemoFilename`: once the photo has a new name, its memo takes the photo's
/// stem (SwiftUI renames the memo and record but never rewrites the record).
pub fn effective_memo_filename(link: &VoiceMemoLink, current_image_filename: &str) -> String {
    if link.image_filename == current_image_filename {
        return link.memo_filename.clone();
    }
    let stem = Path::new(current_image_filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(current_image_filename);
    match Path::new(&link.memo_filename).extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{stem}.{ext}"),
        _ => stem.to_string(),
    }
}

/// The photo's SwiftUI memo link and the memo it currently names (SwiftUI `lookup`).
/// `Ok(None)` without a record; a damaged record is an error, never ignored.
pub fn voice_memo_link(photo: &Path) -> Result<Option<(VoiceMemoLink, PathBuf)>, String> {
    let (Some(record), Some(name)) = (
        voice_memo_record_path(photo),
        photo.file_name().and_then(|n| n.to_str()),
    ) else {
        return Ok(None);
    };
    if !record.exists() {
        return Ok(None);
    }
    let bytes = std::fs::read(&record).map_err(|_| VOICE_MEMO_LINK_DAMAGED.to_string())?;
    let link = decode_voice_memo_link(&bytes)?;
    let memo = folder_of(photo).join(effective_memo_filename(&link, name));
    Ok(Some((link, memo)))
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// SwiftUI `memoReferenceCounts`: relationship records per memo, each folder read once per
/// operation (per-photo recounting made large selections quadratic).
#[derive(Default)]
pub struct VoiceMemoReferenceCounts {
    folders: HashMap<PathBuf, Result<HashMap<PathBuf, usize>, String>>,
}

impl VoiceMemoReferenceCounts {
    pub fn count(&mut self, memo: &Path) -> Result<usize, String> {
        let folder = folder_of(memo).to_path_buf();
        let counts = self
            .folders
            .entry(folder.clone())
            .or_insert_with(|| memo_reference_counts(&folder));
        Ok(counts.as_ref().map_err(Clone::clone)?.get(&canonical(memo)).copied().unwrap_or(0))
    }
}

fn memo_reference_counts(folder: &Path) -> Result<HashMap<PathBuf, usize>, String> {
    let entries = std::fs::read_dir(folder)
        .map_err(|e| format!("Couldn't read the voice memo links in {}: {e}", folder.display()))?;
    let mut counts: HashMap<PathBuf, usize> = HashMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with('.') || !name.ends_with(VOICE_MEMO_RECORD_SUFFIX) {
            continue;
        }
        let image_filename = name
            .get(1..name.len().saturating_sub(VOICE_MEMO_RECORD_SUFFIX.len()).max(1))
            .unwrap_or_default();
        if !is_safe_link_filename(image_filename) {
            return Err(unsafe_link_filename(image_filename));
        }
        let bytes = std::fs::read(folder.join(name)).map_err(|_| VOICE_MEMO_LINK_DAMAGED.to_string())?;
        let link = decode_voice_memo_link(&bytes)?;
        let memo = folder.join(effective_memo_filename(&link, image_filename));
        *counts.entry(canonical(&memo)).or_default() += 1;
    }
    Ok(counts)
}

/// The files SwiftUI's rename takes along for a photo's linked voice memo (`planningArtifacts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceMemoCompanions {
    /// The relationship record, renamed to `.<new filename>.voice-memo.json`.
    pub record: PathBuf,
    /// The memo, renamed to the photo's new stem with its own extension.
    pub memo: PathBuf,
}

impl VoiceMemoCompanions {
    /// Where the record and memo go when the photo becomes `renamed`.
    pub fn targets(&self, renamed: &Path) -> Option<(PathBuf, PathBuf)> {
        let record = voice_memo_record_path(renamed)?;
        let stem = renamed.file_stem()?.to_str()?;
        let memo_name = match self.memo.extension().and_then(|e| e.to_str()) {
            Some(ext) if !ext.is_empty() => format!("{stem}.{ext}"),
            _ => stem.to_string(),
        };
        Some((record, folder_of(renamed).join(memo_name)))
    }
}

/// What must move with `photo` when it is renamed, or why it can't be renamed yet (SwiftUI's
/// messages): a linked memo that is missing, or shared with another photo, blocks the rename.
pub fn voice_memo_rename_companions(
    photo: &Path,
    counts: &mut VoiceMemoReferenceCounts,
) -> Result<Option<VoiceMemoCompanions>, String> {
    let Some((_, memo)) = voice_memo_link(photo)? else {
        return Ok(None);
    };
    let memo_name = memo.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    if !memo.exists() {
        return Err(format!(
            "The saved voice memo {memo_name} is missing. Restore it before copying, moving, renaming, or trashing the photo."
        ));
    }
    if counts.count(&memo)? != 1 {
        return Err(format!(
            "The voice memo {memo_name} is linked to more than one photo, so these photos can't be renamed yet."
        ));
    }
    let Some(record) = voice_memo_record_path(photo) else {
        return Ok(None);
    };
    Ok(Some(VoiceMemoCompanions { record, memo }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn link_json(image: &str, memo: &str) -> String {
        format!(
            r#"{{"schemaVersion":2,"profileIdentifier":"sony-dual-card-exact-capture-v1","imageFilename":"{image}","memoFilename":"{memo}"}}"#
        )
    }

    #[test]
    fn voice_memo_links_decode_like_swiftui() {
        let ok = decode_voice_memo_link(link_json("DSC1.JPG", "DSC1.WAV").as_bytes()).unwrap();
        assert_eq!(ok.memo_filename, "DSC1.WAV");
        let sha = "0".repeat(64);
        let with_identity = format!(
            r#"{{"schemaVersion":1,"profileIdentifier":"p","imageFilename":"a.jpg","memoFilename":"a.wav","memoIdentity":{{"byteCount":4,"sha256":"{sha}"}},"provenance":"exactRecovery"}}"#
        );
        assert!(decode_voice_memo_link(with_identity.as_bytes()).is_ok());

        let newer = r#"{"schemaVersion":3,"profileIdentifier":"p","imageFilename":"a.jpg","memoFilename":"a.wav"}"#;
        assert!(decode_voice_memo_link(newer.as_bytes()).unwrap_err().contains("format 3"));
        for bad in [
            "not json".to_string(),
            r#"{"profileIdentifier":"p","imageFilename":"a.jpg","memoFilename":"a.wav"}"#.to_string(),
            r#"{"schemaVersion":2,"profileIdentifier":" ","imageFilename":"a.jpg","memoFilename":"a.wav"}"#.to_string(),
            r#"{"schemaVersion":2,"profileIdentifier":"p","imageFilename":"a.jpg"}"#.to_string(),
            r#"{"schemaVersion":2,"profileIdentifier":"p","imageFilename":"a.jpg","memoFilename":"a.wav","provenance":"guess"}"#.to_string(),
            format!(
                r#"{{"schemaVersion":2,"profileIdentifier":"p","imageFilename":"a.jpg","memoFilename":"a.wav","imageIdentity":{{"byteCount":4,"sha256":"{}"}}}}"#,
                "A".repeat(64)
            ),
        ] {
            assert!(decode_voice_memo_link(bad.as_bytes()).is_err(), "{bad}");
        }
        let unsafe_name = r#"{"schemaVersion":2,"profileIdentifier":"p","imageFilename":"a.jpg","memoFilename":"../a.wav"}"#;
        assert!(decode_voice_memo_link(unsafe_name.as_bytes()).unwrap_err().contains("can't be used safely"));
    }

    #[test]
    fn memo_follows_the_photo_stem_after_a_rename() {
        let link = decode_voice_memo_link(link_json("DSC1.JPG", "DSC1.WAV").as_bytes()).unwrap();
        assert_eq!(effective_memo_filename(&link, "DSC1.JPG"), "DSC1.WAV");
        assert_eq!(effective_memo_filename(&link, "Final.1.JPG"), "Final.1.WAV");
        let no_ext = VoiceMemoLink { memo_filename: "memo".into(), ..link };
        assert_eq!(effective_memo_filename(&no_ext, "Final.JPG"), "Final");
    }

    #[test]
    fn rename_companions_need_an_existing_memo_linked_to_one_photo() {
        let tmp = TempDir::new("voice_memo_companions");
        let dir = tmp.path();
        let photo = dir.join("DSC1.JPG");
        std::fs::write(&photo, b"jpg").unwrap();
        let mut counts = VoiceMemoReferenceCounts::default();
        assert_eq!(voice_memo_rename_companions(&photo, &mut counts), Ok(None));

        std::fs::write(dir.join(".DSC1.JPG.voice-memo.json"), link_json("DSC1.JPG", "DSC1.WAV")).unwrap();
        let missing = voice_memo_rename_companions(&photo, &mut VoiceMemoReferenceCounts::default());
        assert!(missing.unwrap_err().starts_with("The saved voice memo DSC1.WAV is missing."));

        std::fs::write(dir.join("DSC1.WAV"), b"RIFF").unwrap();
        let companions = voice_memo_rename_companions(&photo, &mut VoiceMemoReferenceCounts::default())
            .unwrap()
            .unwrap();
        assert_eq!(companions.record, dir.join(".DSC1.JPG.voice-memo.json"));
        assert_eq!(companions.memo, dir.join("DSC1.WAV"));
        assert_eq!(
            companions.targets(&dir.join("Goal.JPG")),
            Some((dir.join(".Goal.JPG.voice-memo.json"), dir.join("Goal.WAV")))
        );

        // The RAW of a dual-card pair linked to the same memo: SwiftUI refuses to rename either.
        std::fs::write(dir.join("DSC1.ARW"), b"raw").unwrap();
        std::fs::write(dir.join(".DSC1.ARW.voice-memo.json"), link_json("DSC1.ARW", "DSC1.WAV")).unwrap();
        let shared = voice_memo_rename_companions(&photo, &mut VoiceMemoReferenceCounts::default());
        assert!(shared.unwrap_err().contains("linked to more than one photo"));
    }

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
    fn a_photo_owns_the_stem_xmp_only_when_no_same_stem_photo_or_video_stays() {
        let tmp = TempDir::new("ownership_sidecars");
        for name in ["IMG_1.JPG", "IMG_1.xmp", "IMG_2.JPG", "IMG_2.xmp", "img_2.mov", "IMG_3.JPG"] {
            std::fs::write(tmp.join(name), b"x").unwrap();
        }
        std::fs::write(tmp.join("IMG_3.xmp.txt"), b"not a photo").unwrap();
        std::fs::write(tmp.join(".IMG_3.HEIC"), b"hidden").unwrap();
        std::fs::write(tmp.join("IMG_3.JPG.xmp"), b"x").unwrap();
        let records = tmp.join(crate::metadata_sidecar::DIRECTORY_NAME);
        std::fs::create_dir_all(&records).unwrap();
        std::fs::write(records.join("IMG_3.JPG.meta.json"), br#"{"sourceFile":"IMG_3.JPG"}"#).unwrap();
        // A legacy stem record naming another photo is not this one's.
        std::fs::write(records.join("IMG_3.meta.json"), br#"{"sourceFile":"IMG_3.CR3"}"#).unwrap();

        assert_eq!(exclusively_owned_sidecars(&tmp.join("IMG_1.JPG")), vec![tmp.join("IMG_1.xmp")]);
        // A same-stem video keeps the shared sidecar (Live Photo / camera pair).
        assert!(exclusively_owned_sidecars(&tmp.join("IMG_2.JPG")).is_empty());
        assert_eq!(
            exclusively_owned_sidecars(&tmp.join("IMG_3.JPG")),
            vec![tmp.join("IMG_3.JPG.xmp"), records.join("IMG_3.JPG.meta.json")]
        );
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
