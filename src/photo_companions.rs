//! What travels with a photo, beyond its own sidecars, when it is copied, moved or trashed:
//!
//! - **SwiftUI's linked voice memo** (`VoiceMemoCompanionRepository`): the relationship record
//!   `.<photo>.voice-memo.json` and the memo it names. A copy or move writes a fresh record for
//!   the new name (schema 2, content identities, provenance `capturedAssociation`) and retires
//!   the old record. A memo that other photos also link is copied; the photo's own memo moves.
//!   A photo with a linked memo goes to the Trash inside one
//!   `<name> Photo Agent Trash <UUID>` folder with its record, memo, `.xmp` and metadata
//!   records. Restoring that folder from the Trash restores everything.
//! - **The RAW's develop settings** in a RAW+JPEG pair's shared `.xmp`: a copy or remainder
//!   left beside only the JPEG loses them (`PhotoSidecarOwnership.detachRawDevelopAfterSplit`),
//!   so the JPEG keeps its own embedded develop.

use crate::sidecar_ownership::{VoiceMemoLink, VoiceMemoReferenceCounts, voice_memo_link, voice_memo_record_path};
use std::path::{Path, PathBuf};

const INVALID_RECORD: &str = "The saved voice memo link is damaged. It was left as it is.";

fn file_name(path: &Path) -> String {
    path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string()
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

// ---------------------------------------------------------------------------------------------
// Linked voice memos
// ---------------------------------------------------------------------------------------------

/// A photo's linked memo, ready to travel with it (SwiftUI `MoveCompanion`).
#[derive(Debug, Clone)]
pub struct LinkedMemo {
    pub link: VoiceMemoLink,
    /// The relationship record beside the photo.
    pub record: PathBuf,
    /// The memo the record names.
    pub memo: PathBuf,
    /// Other photos link the same memo, so it is copied rather than moved.
    pub shared: bool,
}

/// The photo's linked memo, or why the photo can't travel yet (SwiftUI's messages): a missing
/// memo, a memo that isn't a normal file, or a damaged record. `Ok(None)` without a record.
pub fn linked_memo(photo: &Path) -> Result<Option<LinkedMemo>, String> {
    let Some((link, memo)) = voice_memo_link(photo)? else {
        return Ok(None);
    };
    let memo_name = file_name(&memo);
    if !exists(&memo) {
        return Err(crate::tr!(
            "The saved voice memo %@ is missing. Restore it before copying, moving, renaming, or trashing the photo.",
            memo_name
        ));
    }
    if !is_regular_file(&memo) {
        return Err(crate::tr!(
            "The voice memo %@ must be a normal WAV file in the photo's folder, not an alias or link.",
            memo_name
        ));
    }
    let record = voice_memo_record_path(photo).ok_or_else(|| crate::l10n::tr(INVALID_RECORD).to_string())?;
    // Counted afresh for every photo: an earlier photo of the batch may have taken its record.
    let count = VoiceMemoReferenceCounts::default().count(&memo)?;
    if count == 0 {
        return Err(crate::l10n::tr(INVALID_RECORD).to_string());
    }
    Ok(Some(LinkedMemo { link, record, memo, shared: count > 1 }))
}

impl LinkedMemo {
    fn memo_extension(&self) -> String {
        self.memo.extension().and_then(|e| e.to_str()).unwrap_or_default().to_string()
    }

    /// Where the memo goes when the photo moves to `dest`: the photo's own memo takes its new
    /// stem; a shared memo gets an image-specific name, `<dest filename>.<ext>`, so moving both
    /// halves of a RAW+JPEG pair keeps two independent copies.
    pub fn move_destination(&self, dest: &Path) -> PathBuf {
        if self.shared {
            let ext = self.memo_extension();
            let name = file_name(dest);
            let name = if ext.is_empty() { name } else { format!("{name}.{ext}") };
            dest.with_file_name(name)
        } else {
            self.copy_destination(dest)
        }
    }

    /// Where a copy of the memo goes for a copy of the photo at `dest`: `<dest stem>.<ext>`.
    pub fn copy_destination(&self, dest: &Path) -> PathBuf {
        let ext = self.memo_extension();
        if ext.is_empty() { dest.with_extension("") } else { dest.with_extension(ext) }
    }

    /// The record for the photo at `dest_image` with its memo at `dest_memo`, identifying the
    /// bytes of `image` (the photo being copied or moved) and of the memo.
    pub fn record_for(&self, image: &Path, dest_image: &Path, dest_memo: &Path) -> Result<Vec<u8>, String> {
        let identity = |path: &Path| content_identity(path).map_err(|e| format!("{}: {e}", file_name(path)));
        let value = serde_json::json!({
            "schemaVersion": 2,
            "profileIdentifier": self.link.profile_identifier,
            "imageFilename": file_name(dest_image),
            "memoFilename": file_name(dest_memo),
            "imageIdentity": identity(image)?,
            "memoIdentity": identity(&self.memo)?,
            "provenance": "capturedAssociation",
        });
        Ok(crate::swift_codable::to_swift_json(&value, crate::swift_codable::SwiftJsonFormat::PRETTY_SORTED).into_bytes())
    }
}

/// SwiftUI `VoiceMemoCompanionContentIdentity`: byte count and lowercase SHA-256 of the whole
/// file.
fn content_identity(path: &Path) -> std::io::Result<serde_json::Value> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = crate::ingest::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok(serde_json::json!({
        "byteCount": total,
        "sha256": crate::ingest::sha256_hex(&hasher.finalize()),
    }))
}

// ---------------------------------------------------------------------------------------------
// Trash bundle
// ---------------------------------------------------------------------------------------------

/// A file going into the trash bundle: copied when it must also stay (shared), else moved.
struct Carrier {
    source: PathBuf,
    relative: PathBuf,
    shared: bool,
}

fn unsafe_carrier(path: &Path) -> String {
    crate::tr!(
        "Nothing was moved to the Trash because a file that belongs with this photo is damaged or isn't a normal file: %@",
        path.display()
    )
}

/// What [`trash_linked_bundle`] put in the Trash: where the photo went, and each moved file's
/// original and trashed paths (shared files were copied and stayed).
pub struct TrashedBundle {
    pub photo: PathBuf,
    pub moved: Vec<(PathBuf, PathBuf)>,
}

/// Trashes a photo that has a linked memo the way SwiftUI does
/// (`trashImagePreservingCompanion`): photo, record, memo, stem `.xmp` and owned metadata
/// records go into one `<name> Photo Agent Trash <UUID>` folder, which goes to the Trash. A
/// shared memo, or an `.xmp` a same-stem photo still needs, is copied in. `Ok(None)` for a
/// photo without a linked memo (trash it the usual way). On failure everything is put back.
pub fn trash_linked_bundle(
    photo: &Path,
    trash: impl Fn(&Path) -> anyhow::Result<PathBuf>,
) -> Result<Option<TrashedBundle>, String> {
    let Some(linked) = linked_memo(photo)? else {
        return Ok(None);
    };
    if !is_regular_file(&linked.record) {
        return Err(unsafe_carrier(&linked.record));
    }
    let name = file_name(photo);
    let folder = photo.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let prefix: String = name.chars().take(60).collect();
    let bundle = folder.join(format!("{prefix} Photo Agent Trash {}", crate::swift_codable::new_uuid()));
    let has_siblings = crate::sidecar_ownership::StemSiblings::default()
        .of(photo)
        .is_none_or(|siblings| !siblings.is_empty());

    let mut carriers = vec![
        Carrier { source: photo.to_path_buf(), relative: name.clone().into(), shared: false },
        Carrier { source: linked.record.clone(), relative: file_name(&linked.record).into(), shared: false },
        Carrier { source: linked.memo.clone(), relative: file_name(&linked.memo).into(), shared: linked.shared },
    ];
    let xmp = crate::metadata::sidecar_xmp_path(photo);
    if xmp != photo && exists(&xmp) {
        if !is_regular_file(&xmp) {
            return Err(unsafe_carrier(&xmp));
        }
        // Opaque bytes, never rewritten: even unreadable metadata stays with the photo.
        carriers.push(Carrier { source: xmp.clone(), relative: file_name(&xmp).into(), shared: has_siblings });
    }
    let current_record = crate::metadata_sidecar::sidecar_path(photo);
    for record in [current_record.clone(), crate::metadata_sidecar::legacy_sidecar_path(photo)]
        .into_iter()
        .flatten()
    {
        if !exists(&record) {
            continue;
        }
        if !is_regular_file(&record) {
            return Err(unsafe_carrier(&record));
        }
        let owner = std::fs::read(&record)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get("sourceFile").and_then(|s| s.as_str()).map(str::to_string))
            .filter(|o| {
                !o.trim().is_empty() && o != "." && o != ".." && !o.contains('/') && !o.contains('\\')
            });
        let Some(owner) = owner else {
            return Err(unsafe_carrier(&record));
        };
        if owner != name {
            // A stem-named legacy record can belong to the other half of a pair.
            if Some(&record) == current_record.as_ref() {
                return Err(unsafe_carrier(&record));
            }
            continue;
        }
        carriers.push(Carrier {
            source: record.clone(),
            relative: Path::new(crate::metadata_sidecar::DIRECTORY_NAME).join(file_name(&record)),
            shared: false,
        });
    }
    // This app's own per-file carriers always belong to the photo.
    for own in [crate::metadata::alt_sidecar_xmp_path(photo), crate::edits::EditSettings::sidecar_path(photo)] {
        if own != photo && is_regular_file(&own) && !carriers.iter().any(|c| c.source == own) {
            let relative = own.strip_prefix(folder).map(Path::to_path_buf).unwrap_or_else(|_| file_name(&own).into());
            carriers.push(Carrier { source: own, relative, shared: false });
        }
    }
    let mut seen = std::collections::HashSet::new();
    if !carriers.iter().all(|c| seen.insert(c.relative.clone())) {
        return Err(crate::l10n::tr(INVALID_RECORD).to_string());
    }

    std::fs::create_dir(&bundle).map_err(|e| e.to_string())?;
    let mut retired: Vec<(PathBuf, PathBuf)> = Vec::new();
    let roll_back = |retired: &[(PathBuf, PathBuf)]| {
        let mut stranded = Vec::new();
        for (source, dest) in retired.iter().rev() {
            if std::fs::rename(dest, source).is_err() {
                stranded.push(dest.display().to_string());
            }
        }
        if stranded.is_empty() {
            let _ = std::fs::remove_dir_all(&bundle);
        }
        stranded
    };
    let staged = (|| -> Result<(), String> {
        for carrier in &carriers {
            let dest = bundle.join(&carrier.relative);
            if let Some(dir) = dest.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            if carrier.shared {
                std::fs::copy(&carrier.source, &dest).map_err(|e| e.to_string())?;
            }
        }
        for carrier in carriers.iter().filter(|c| !c.shared) {
            let dest = bundle.join(&carrier.relative);
            std::fs::rename(&carrier.source, &dest).map_err(|e| e.to_string())?;
            retired.push((carrier.source.clone(), dest));
        }
        Ok(())
    })();
    if let Err(e) = staged {
        let stranded = roll_back(&retired);
        return Err(if stranded.is_empty() {
            e
        } else {
            crate::tr!(
                "Moving to the Trash failed and some files couldn't be put back. Recover these files before trying again: %@.",
                stranded.join(crate::tr!(", "))
            )
        });
    }
    let trashed = match trash(&bundle) {
        Ok(path) => path,
        Err(e) => {
            if !bundle.exists() {
                return Err(crate::tr!(
                    "Trash reported an error after the recovery bundle disappeared. Check Finder Trash for %@ before retrying; the original files may already be there. Original recovery path: %@",
                    file_name(&bundle),
                    bundle.display()
                ));
            }
            let stranded = roll_back(&retired);
            return Err(if stranded.is_empty() {
                format!("{e:#}")
            } else {
                crate::tr!(
                    "Moving to the Trash failed and some files couldn't be put back. Recover these files before trying again: %@.",
                    stranded.join(crate::tr!(", "))
                )
            });
        }
    };
    let moved = retired
        .into_iter()
        .filter(|(source, _)| source != photo)
        .map(|(source, dest)| {
            let relative = dest.strip_prefix(&bundle).map(Path::to_path_buf).unwrap_or_default();
            (source, trashed.join(relative))
        })
        .collect();
    Ok(Some(TrashedBundle { photo: trashed.join(&name), moved }))
}

// ---------------------------------------------------------------------------------------------
// Splitting a RAW+JPEG pair
// ---------------------------------------------------------------------------------------------

/// True when a RAW named `stem` (case-insensitive) is in `folder` now. A direct listing, never
/// a cached one: callers ask right after moving files (SwiftUI `folderContainsRAW`).
pub fn folder_contains_raw(stem: &str, folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    let wanted = stem.to_lowercase();
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { return false };
        Path::new(name).file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.to_lowercase() == wanted)
            && crate::sidecar_ownership::is_raw_file_name(name)
    })
}

/// True when `image` is a RAW or has a same-stem RAW beside it, so its stem `.xmp`'s develop
/// settings belong to a RAW. Ask before a split moves anything (SwiftUI `stemGroupIncludesRAW`).
pub fn stem_group_includes_raw(image: &Path) -> bool {
    let name = file_name(image);
    if crate::sidecar_ownership::is_raw_file_name(&name) {
        return true;
    }
    let (Some(stem), Some(folder)) = (image.file_stem().and_then(|s| s.to_str()), image.parent()) else {
        return false;
    };
    folder_contains_raw(stem, folder)
}

/// Removes the RAW's develop block from a stem `.xmp` that a split copied, moved or left behind
/// once no RAW with its stem is beside it; descriptive metadata stays. Returns true when the
/// file was rewritten (SwiftUI `detachRawDevelopIfNoRAWBeside`).
pub fn detach_raw_develop_if_no_raw_beside(sidecar: &Path) -> Result<bool, String> {
    let (Some(stem), Some(folder)) = (sidecar.file_stem().and_then(|s| s.to_str()), sidecar.parent()) else {
        return Ok(false);
    };
    if !sidecar.exists() || folder_contains_raw(stem, folder) {
        return Ok(false);
    }
    let bytes = std::fs::read(sidecar).map_err(|e| e.to_string())?;
    let Some(stripped) = std::str::from_utf8(&bytes).ok().and_then(crate::metadata::xmp::xmp_without_develop) else {
        return Ok(false);
    };
    let tmp = sidecar.with_file_name(format!("{}.apa_write", file_name(sidecar)));
    std::fs::write(&tmp, stripped.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, sidecar).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(true)
}

/// [`detach_raw_develop_if_no_raw_beside`] once per sidecar after a batch finished moving files
/// (deciding mid-batch would see a half-moved pair). Returns per-sidecar failures.
pub fn detach_raw_develop_after_split(sidecars: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let mut seen = std::collections::HashSet::new();
    sidecars
        .iter()
        .filter(|s| seen.insert(s.to_string_lossy().to_lowercase()))
        .filter_map(|s| detach_raw_develop_if_no_raw_beside(s).err().map(|e| (s.clone(), e)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    pub(crate) fn link_json(image: &str, memo: &str) -> String {
        format!(
            r#"{{"schemaVersion":2,"profileIdentifier":"sony-dual-card-exact-capture-v1","imageFilename":"{image}","memoFilename":"{memo}"}}"#
        )
    }

    #[test]
    fn memo_destinations_follow_swiftui_naming() {
        let dir = TempDir::new("companion-names");
        let d = dir.path();
        std::fs::write(d.join("DSC1.JPG"), b"jpg").unwrap();
        std::fs::write(d.join("DSC1.WAV"), b"wav").unwrap();
        std::fs::write(d.join(".DSC1.JPG.voice-memo.json"), link_json("DSC1.JPG", "DSC1.WAV")).unwrap();
        let linked = linked_memo(&d.join("DSC1.JPG")).unwrap().unwrap();
        assert!(!linked.shared);
        let dest = d.join(".Rejected/DSC1-1.JPG");
        assert_eq!(linked.move_destination(&dest), d.join(".Rejected/DSC1-1.WAV"));
        assert_eq!(linked.copy_destination(&d.join("DSC1 copy.JPG")), d.join("DSC1 copy.WAV"));

        // A memo two photos link is copied under an image-specific name.
        std::fs::write(d.join("DSC1.ARW"), b"raw").unwrap();
        std::fs::write(d.join(".DSC1.ARW.voice-memo.json"), link_json("DSC1.ARW", "DSC1.WAV")).unwrap();
        let shared = linked_memo(&d.join("DSC1.JPG")).unwrap().unwrap();
        assert!(shared.shared);
        assert_eq!(shared.move_destination(&dest), d.join(".Rejected/DSC1-1.JPG.WAV"));
        assert_eq!(voice_memo_record_path(&dest), Some(d.join(".Rejected/.DSC1-1.JPG.voice-memo.json")));
    }

    #[test]
    fn missing_memo_blocks_the_photo() {
        let dir = TempDir::new("companion-missing");
        let d = dir.path();
        std::fs::write(d.join("DSC1.JPG"), b"jpg").unwrap();
        std::fs::write(d.join(".DSC1.JPG.voice-memo.json"), link_json("DSC1.JPG", "DSC1.WAV")).unwrap();
        let err = linked_memo(&d.join("DSC1.JPG")).unwrap_err();
        assert!(err.contains("DSC1.WAV is missing"), "{err}");
        // Without a record there is nothing to carry.
        std::fs::write(d.join("DSC2.JPG"), b"jpg").unwrap();
        assert!(linked_memo(&d.join("DSC2.JPG")).unwrap().is_none());
    }

    #[test]
    fn new_records_name_the_copy_and_identify_its_bytes() {
        let dir = TempDir::new("companion-record");
        let d = dir.path();
        std::fs::write(d.join("DSC1.JPG"), b"abc").unwrap();
        std::fs::write(d.join("DSC1.WAV"), b"").unwrap();
        std::fs::write(d.join(".DSC1.JPG.voice-memo.json"), link_json("DSC1.JPG", "DSC1.WAV")).unwrap();
        let linked = linked_memo(&d.join("DSC1.JPG")).unwrap().unwrap();
        let bytes = linked
            .record_for(&d.join("DSC1.JPG"), &d.join("DSC1 copy.JPG"), &d.join("DSC1 copy.WAV"))
            .unwrap();
        let link = crate::sidecar_ownership::decode_voice_memo_link(&bytes).unwrap();
        assert_eq!((link.image_filename.as_str(), link.memo_filename.as_str()), ("DSC1 copy.JPG", "DSC1 copy.WAV"));
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["provenance"], "capturedAssociation");
        assert_eq!(value["imageIdentity"]["byteCount"], 3);
        assert_eq!(
            value["imageIdentity"]["sha256"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            value["memoIdentity"]["sha256"],
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert!(std::str::from_utf8(&bytes).unwrap().contains("\"schemaVersion\" : 2"));
    }

    #[test]
    fn linked_photos_go_to_the_trash_as_one_bundle_and_shared_files_stay() {
        let dir = TempDir::new("companion-trash");
        let d = dir.path();
        let bin = d.join("bin");
        std::fs::create_dir(&bin).unwrap();
        for f in ["DSC1.JPG", "DSC1.ARW", "DSC1.WAV", "DSC1.xmp"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        std::fs::write(d.join(".DSC1.JPG.voice-memo.json"), link_json("DSC1.JPG", "DSC1.WAV")).unwrap();
        std::fs::write(d.join(".DSC1.ARW.voice-memo.json"), link_json("DSC1.ARW", "DSC1.WAV")).unwrap();
        let trash = |p: &Path| -> anyhow::Result<PathBuf> {
            let dest = bin.join(p.file_name().unwrap());
            std::fs::rename(p, &dest)?;
            Ok(dest)
        };
        let out = trash_linked_bundle(&d.join("DSC1.JPG"), trash).unwrap().unwrap();
        assert!(out.photo.starts_with(&bin) && out.photo.is_file());
        let bundle = out.photo.parent().unwrap();
        assert!(file_name(bundle).starts_with("DSC1.JPG Photo Agent Trash "));
        // The RAW keeps its record, the shared memo and the shared `.xmp`; copies went along.
        for kept in ["DSC1.ARW", "DSC1.WAV", "DSC1.xmp", ".DSC1.ARW.voice-memo.json"] {
            assert!(d.join(kept).is_file(), "{kept}");
        }
        for went in ["DSC1.WAV", "DSC1.xmp", ".DSC1.JPG.voice-memo.json"] {
            assert!(bundle.join(went).is_file(), "{went}");
        }
        assert!(!d.join(".DSC1.JPG.voice-memo.json").exists());
        assert_eq!(out.moved, vec![(d.join(".DSC1.JPG.voice-memo.json"), bundle.join(".DSC1.JPG.voice-memo.json"))]);
        assert!(trash_linked_bundle(&d.join("DSC9.JPG"), |_| unreachable!()).unwrap().is_none());
    }

    #[test]
    fn a_failed_trash_puts_everything_back() {
        let dir = TempDir::new("companion-trash-fail");
        let d = dir.path();
        std::fs::write(d.join("DSC1.JPG"), b"jpg").unwrap();
        std::fs::write(d.join("DSC1.WAV"), b"wav").unwrap();
        std::fs::write(d.join(".DSC1.JPG.voice-memo.json"), link_json("DSC1.JPG", "DSC1.WAV")).unwrap();
        let err = trash_linked_bundle(&d.join("DSC1.JPG"), |_| Err(anyhow::anyhow!("no trash"))).err().unwrap();
        assert!(err.contains("no trash"));
        for f in ["DSC1.JPG", "DSC1.WAV", ".DSC1.JPG.voice-memo.json"] {
            assert!(d.join(f).is_file(), "{f}");
        }
        let leftovers: Vec<_> = std::fs::read_dir(d).unwrap().flatten().filter(|e| e.path().is_dir()).collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn detaching_strips_develop_only_without_a_raw_beside() {
        let dir = TempDir::new("companion-detach");
        let d = dir.path();
        let xmp = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" crs:Exposure2012="+1.00" crs:HasSettings="True"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Goal</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
        std::fs::write(d.join("DSC1.xmp"), xmp).unwrap();
        std::fs::write(d.join("DSC1.ARW"), b"raw").unwrap();
        assert!(stem_group_includes_raw(&d.join("DSC1.JPG")));
        assert!(!detach_raw_develop_if_no_raw_beside(&d.join("DSC1.xmp")).unwrap());
        std::fs::remove_file(d.join("DSC1.ARW")).unwrap();
        assert!(detach_raw_develop_after_split(&[d.join("DSC1.xmp"), d.join("DSC1.xmp")]).is_empty());
        let after = std::fs::read_to_string(d.join("DSC1.xmp")).unwrap();
        assert!(!after.contains("Exposure2012") && after.contains("Goal"), "{after}");
    }
}
