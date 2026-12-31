pub mod cr3;
pub mod develop_xmp;
pub mod exif;
pub mod icc;
pub mod iptc;
pub mod isobmff;
pub mod jpeg;
pub mod jxl;
pub mod makernote;
pub mod model;
pub mod png;
pub mod tiff;
pub mod webp;
pub mod xmp;

#[allow(unused_imports)]
pub use model::{
    ColorLabel, CreatorContactInfo, CvTerm, DigitalSourceType, ImageSupplier, LocalizedText,
    LocationInfo, MetadataBundle, PhotoMetadata, TechnicalMeta, XmpLabelNaming,
    set_xmp_label_naming,
};

use crate::decoder::{is_raw_path, is_view_only_path};
use crate::edits::EditSettings;
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Local};
use rawler::decoders::RawDecodeParams;
use rawler::rawsource::RawSource;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Per-photo I/O lock registry (matching SwiftUI `MetadataIOCoordinator`) so concurrent
/// readers, writers, and exporters never observe a half-written file or race on sidecars.
fn photo_io_locks() -> &'static Mutex<HashMap<PathBuf, Arc<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The UI name of a metadata field, translated: SwiftUI's `IPTCMetadata.localizedFieldName`.
/// Field names stay English everywhere they are stored or compared; translate only where they
/// are shown.
pub fn localized_field_name(english_name: &str) -> &str {
    match english_name {
        "Headline" => tr!("Headline"),
        "Localized Titles" => tr!("Localized Titles"),
        "Description" => tr!("Description"),
        "Extended Description" => tr!("Extended Description"),
        "Keywords" => tr!("Keywords"),
        "Person Shown" => tr!("Person Shown"),
        "Organisation Shown Name" => tr!("Organisation Shown Name"),
        "Organisation Shown Code" => tr!("Organisation Shown Code"),
        "Scene Code" => tr!("Scene Code"),
        "Subject Code" => tr!("Subject Code"),
        "Media Topic" => tr!("Media Topic"),
        "Genre" => tr!("Genre"),
        "Copyright" => tr!("Copyright"),
        "Rights Usage Terms" => tr!("Rights Usage Terms"),
        "Web Statement of Rights" => tr!("Web Statement of Rights"),
        "Digital Image GUID" => tr!("Digital Image GUID"),
        "Image Supplier Image ID" => tr!("Image Supplier Image ID"),
        "Image Supplier" => tr!("Image Supplier"),
        "Job ID" => tr!("Job ID"),
        "Creator" => tr!("Creator"),
        "Creator Job Title" => tr!("Creator Job Title"),
        "Creator Contact Info" => tr!("Creator Contact Info"),
        "Description Writer" => tr!("Description Writer"),
        "Credit" => tr!("Credit"),
        "City" => tr!("City"),
        "Sublocation" => tr!("Sublocation"),
        "State / Province" => tr!("State / Province"),
        "Country" => tr!("Country"),
        "Country Code" => tr!("Country Code"),
        "Location Created" => tr!("Location Created"),
        "Location Shown" => tr!("Location Shown"),
        "Event" => tr!("Event"),
        "Instructions" => tr!("Instructions"),
        "Source" => tr!("Source"),
        "Digital Source Type" => tr!("Digital Source Type"),
        "Urgency" => tr!("Urgency"),
        "Rating" => tr!("Rating"),
        "Label" => tr!("Label"),
        "Orientation" => tr!("Orientation"),
        "GPS Coordinates" => tr!("GPS Coordinates"),
        "Date Created" => tr!("Date Created"),
        "Capture Date" => tr!("Capture Date"),
        other => other,
    }
}


pub fn with_photo_io_lock<T>(path: &Path, f: impl FnOnce() -> T) -> T {
    let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let lock = {
        let mut map = photo_io_locks().lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    };
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// How long a writer waits for SwiftUI (or its MCP helper) to release a photo before failing.
const PHOTO_WRITE_RESERVATION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Takes SwiftUI's cross-process photo reservation (`folder:` shared + `photo:<stem>` exclusive,
/// see [`crate::reservation_lock`]) for a write to `path` or any of its same-stem carriers
/// (`IMG.xmp`, the paired JPEG, the version catalog). Waits while the photo is busy.
///
/// Off unix there is no SwiftUI app to coordinate with, so this is a no-op lease.
pub fn acquire_photo_write_reservation(
    path: &Path,
) -> Result<Option<crate::reservation_lock::ReservationLease>> {
    #[cfg(unix)]
    {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };
        crate::reservation_lock::acquire_photo_waiting(&absolute, PHOTO_WRITE_RESERVATION_TIMEOUT)
            .map(Some)
            .map_err(|err| anyhow!("{err}"))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(None)
    }
}

/// The write-side counterpart of [`with_photo_io_lock`]: the in-process per-photo mutex plus
/// SwiftUI's cross-process photo reservation, held for the whole read-merge-write of `f`.
///
/// Reads deliberately take only the in-process mutex. Every writer (this app and SwiftUI)
/// installs files by atomic rename, so a reader never sees a torn file, and a reader that
/// took the reservation would fail whenever SwiftUI holds a long folder-wide lock (face scan,
/// batch rename).
///
/// `f` gets the reservation so it can update the photo's other files (the `.photo_metadata`
/// sidecar, through `metadata_sidecar::modify_under`) without taking the same lock twice:
/// `flock` is not re-entrant within one process. `None` off unix.
pub fn with_photo_write_lease<T>(
    path: &Path,
    f: impl FnOnce(Option<&crate::reservation_lock::ReservationLease>) -> Result<T>,
) -> Result<T> {
    with_photo_io_lock(path, || {
        let lease = acquire_photo_write_reservation(path)?;
        f(lease.as_ref())
    })
}

/// Standard XMP sidecar path (`photo.CR3` -> `photo.xmp`).
pub fn sidecar_xmp_path(photo_path: &Path) -> PathBuf {
    photo_path.with_extension("xmp")
}

/// Alternate XMP sidecar path (`photo.CR3` -> `photo.CR3.xmp`, used by some Linux/darktable workflows).
pub fn alt_sidecar_xmp_path(photo_path: &Path) -> PathBuf {
    let mut os = photo_path.as_os_str().to_os_string();
    os.push(".xmp");
    PathBuf::from(os)
}

/// Read complete metadata (IPTC/XMP + technical EXIF/MakerNote/ICC/C2PA + non-destructive edits)
/// for any supported photo format.
///
/// Precedence:
/// 1. Embedded EXIF/MakerNote/ICC/C2PA/IPTC/XMP inside JPEG, PNG, TIFF, WebP, JXL, HEIC/HEIF/AVIF, or RAW
/// 2. External `.xmp` sidecar (`photo.xmp` or `photo.ext.xmp`), overriding embedded descriptive metadata
/// 3. Legacy `.edits.json` sidecar if no `apa:`/`crs:` edits were found in XMP
///
/// Edits SwiftUI holds as pending in `.photo_metadata/<file>.meta.json` (Save History Only, or a
/// draft not yet written) replace the file's descriptive metadata, as SwiftUI shows them.
pub fn read_metadata(path: &Path) -> MetadataBundle {
    with_photo_io_lock(path, || {
        let mut bundle = read_metadata_unlocked(path);
        crate::pending_metadata::overlay_pending(path, &mut bundle.metadata);
        bundle
    })
}

fn read_metadata_unlocked(path: &Path) -> MetadataBundle {
    let mut bundle = MetadataBundle::default();

    // File-level metadata (size & mtime)
    if let Ok(fs_meta) = std::fs::metadata(path) {
        bundle.technical.file_size_bytes = fs_meta.len();
        if let Ok(mtime) = fs_meta.modified() {
            let dt: DateTime<Local> = mtime.into();
            bundle.technical.modified = Some(dt.format("%Y-%m-%d %H:%M:%S%z").to_string());
        }
    }
    let fs_size = bundle.technical.file_size_bytes;
    let fs_mod = bundle.technical.modified.clone();

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "jpg" | "jpeg" => {
            if let Ok(parsed) = jpeg::read_jpeg_metadata(path) {
                bundle = parsed;
            }
        }
        "png" => {
            if let Ok(parsed) = png::read_png_metadata(path) {
                bundle = parsed;
            }
        }
        "tif" | "tiff" => {
            if let Ok(parsed) = tiff::read_tiff_metadata(path) {
                bundle = parsed;
            }
        }
        "webp" => {
            if let Ok(parsed) = webp::read_webp_metadata(path) {
                bundle = parsed;
            }
        }
        "jxl" => {
            if let Ok(parsed) = jxl::read_jxl_metadata(path) {
                bundle = parsed;
            }
        }
        "heic" | "heif" | "hif" | "avif" => {
            if let Ok(parsed) = isobmff::read_isobmff_metadata(path) {
                bundle = parsed;
            }
        }
        _ if is_raw_path(path) => {
            if cr3::is_cr3_path(path) {
                if let Some(parsed) = cr3::read_cr3_metadata(path) {
                    bundle = parsed;
                }
                if needs_raw_technical_fallback(&bundle.technical)
                    && let Some(fallback) = read_raw_technical_rawler(path)
                {
                    bundle.technical.merge_missing_from(&fallback);
                }
            } else {
                // Parse RAW container directly (TIFF/SubIFDs/RAF/RW2/ORF/MRW/IIQ) for full EXIF,
                // GPS, MakerNotes, SubIFD full dimensions, and embedded XMP/IPTC/ICC/C2PA.
                let raw_bytes = read_raw_file_bytes(path);
                if let Some(ref bytes) = raw_bytes
                    && let Some(direct) = parse_raw_direct_bytes(bytes)
                {
                    bundle = direct;
                }
                // Supplement any missing fields (e.g., rawler's lens DB name) reusing the already-read buffer
                if needs_raw_technical_fallback(&bundle.technical) {
                    let fallback = raw_bytes
                        .as_deref()
                        .and_then(read_raw_technical_rawler_bytes)
                        .or_else(|| read_raw_technical_rawler(path));
                    if let Some(fallback) = fallback {
                        bundle.technical.merge_missing_from(&fallback);
                    }
                }
                if bundle.technical.color_space.is_none() {
                    bundle.technical.color_space = Some("Linear RAW".to_string());
                }
                if bundle.technical.bit_depth.is_none() {
                    bundle.technical.bit_depth = Some(14);
                }
            }
        }
        _ => {}
    }

    bundle.technical.file_size_bytes = fs_size;
    bundle.technical.modified = fs_mod;
    // The packet the develop settings came from (the photo's own XMP until a sidecar overrides it).
    let mut edits_carrier: Option<PathBuf> = bundle.edits.as_ref().map(|_| path.to_path_buf());

    // Read external `.xmp` sidecar if present
    let sidecar = [sidecar_xmp_path(path), alt_sidecar_xmp_path(path)]
        .into_iter()
        .find(|p| p.exists());
    // SwiftUI's rotation of a photo with a sidecar: the sidecar's orientation, when it has one.
    let mut sidecar_orientation: Option<(u16, PathBuf)> = None;

    if let Some(xmp_path) = sidecar
        && let Ok(xml) = std::fs::read_to_string(&xmp_path)
    {
        let parsed = xmp::parse_xmp(&xml);
        overlay_sidecar_record(&mut bundle.metadata, &parsed.metadata, path, &xmp_path);
        // The stem `.xmp` of a RAW+JPEG pair carries the RAW's develop settings: the JPEG keeps
        // its own (embedded) develop and takes only the shared descriptive record from it.
        let develop_owned_by_raw = xmp_path == sidecar_xmp_path(path)
            && crate::sidecar_ownership::stem_sidecar_develop_belongs_to_raw_sibling(path, false);
        if parsed.edits.is_some() && !develop_owned_by_raw {
            bundle.edits = parsed.edits;
            edits_carrier = Some(xmp_path.clone());
        }
        if !develop_owned_by_raw {
            sidecar_orientation = parsed.orientation.map(|o| (o, xmp_path.clone()));
        }
        bundle.metadata.has_saved_metadata = bundle.metadata.has_descriptive_content();
    }

    // Legacy `.edits.json` fallback (never in XMP, so the next develop save writes every group)
    if bundle.edits.is_none() {
        bundle.edits = EditSettings::load_sidecar(path);
        edits_carrier = None;
    }
    if let Some((orientation, xmp_path)) = sidecar_orientation {
        match bundle.edits.as_mut() {
            Some(edits) if edits_carrier.is_some() => {
                develop_xmp::adopt_sidecar_orientation(edits, orientation, &bundle.technical);
            }
            None => {
                if let Some(edits) =
                    develop_xmp::orientation_only_edits(&bundle.technical, orientation)
                {
                    bundle.edits = Some(edits);
                    edits_carrier = Some(xmp_path);
                }
            }
            Some(_) => {}
        }
    }
    if let (Some(edits), Some(carrier)) = (bundle.edits.as_mut(), edits_carrier.as_deref()) {
        develop_xmp::attach_read_context(edits, path, carrier, &bundle.technical);
    }
    // Named versions from SwiftUI's version catalog (after the merge basis is recorded, so the
    // basis keeps what the packet itself holds).
    crate::photo_versions::attach(path, &mut bundle.edits, &bundle.technical);

    if bundle.metadata.gps_latitude.is_none() && bundle.technical.gps_latitude.is_some() {
        bundle.metadata.gps_latitude = bundle.technical.gps_latitude;
        bundle.metadata.gps_longitude = bundle.technical.gps_longitude;
    }

    bundle
}

/// Applies an `.xmp` sidecar's metadata over the photo's embedded metadata the way SwiftUI does
/// (`EffectiveMetadataResolver.physicalMetadata` + `SidecarReconciliation`):
///
/// - A develop-only sidecar is not a record: it overlays additively, so embedded descriptive
///   values show through.
/// - A sidecar with descriptive content IS the record: its descriptive fields replace the
///   embedded ones wholesale, so clears stick, and a save doesn't copy embedded values (EXIF
///   Artist, an IIM date, …) into the sidecar.
/// - Unless the photo was modified after the sidecar and their descriptive fields differ: an
///   external tool (Adobe Bridge) edited the file, the sidecar is stale, and the embedded
///   metadata wins.
fn overlay_sidecar_record(
    embedded: &mut PhotoMetadata,
    record: &PhotoMetadata,
    photo: &Path,
    sidecar: &Path,
) {
    if !record.is_descriptive_record() {
        embedded.merge_from(record);
        return;
    }
    if embedded.descriptive_fields_differ(record) && file_is_newer(photo, sidecar) {
        return;
    }
    embedded.replace_descriptive_from(record);
}

/// Whether `a` was modified after `b` (false when either time is unknown).
fn file_is_newer(a: &Path, b: &Path) -> bool {
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    matches!((modified(a), modified(b)), (Some(a), Some(b)) if a > b)
}

/// Write IPTC + XMP metadata (and optional non-destructive edits) safely in pure Rust
/// with per-photo locking, staged atomic writes, and authoritative read-back verification.
///
/// - **RAW** (`CR2`, `CR3`, `NEF`, `ARW`, `RAF`, `DNG`, `ORF`, `RW2`, etc.): Strictly writes an
///   adjacent `<stem>.xmp` sidecar file and NEVER mutates proprietary RAW sensor data.
/// - **JPEG**: Losslessly embeds synchronized XMP (APP1) + IPTC-IIM UTF-8 (APP13 8BIM).
/// - **PNG**: Losslessly embeds XMP inside a PNG `iTXt` chunk (`XML:com.adobe.xmp`).
/// - **TIFF**: Losslessly embeds synchronized XMP (`0x02BC`) + Photoshop IRB IPTC-IIM (`0x8649`),
///   falling back to `.xmp` sidecar for BigTIFF/SubIFD files.
/// - **WebP**: Losslessly embeds XMP (`XMP ` RIFF chunk + `VP8X` flags).
/// - **JXL / HEIC / HEIF / AVIF / other**: Verified atomic `<stem>.xmp` sidecar.
///
/// Where descriptive metadata goes follows SwiftUI's write preset (`metadataWritePreset` and the
/// custom per-category modes, see [`crate::metadata_write_policy`]). Under Save History Only it
/// is kept as pending in the photo's `.photo_metadata` sidecar instead.
pub fn write_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<String> {
    with_photo_write_lease(path, |lease| write_with_policy(path, meta, edits, false, lease))
}

/// Explicitly embed metadata directly into a non-RAW image file even if it carries C2PA Content
/// Credentials (matching SwiftUI PR #161 C2PA orange force-embed confirmation action).
/// Still refuses to mutate proprietary RAW files or view-only PSD/PSB files.
pub fn write_metadata_force_embed(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<String> {
    with_photo_write_lease(path, |lease| write_with_policy(path, meta, edits, true, lease))
}

/// Resolves the write target and writes. A file write is followed by
/// [`crate::pending_metadata::acknowledge_written`], so an existing sidecar's pending flag is
/// cleared and its history records the change.
fn write_with_policy(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    force_embed_c2pa: bool,
    lease: Option<&crate::reservation_lock::ReservationLease>,
) -> Result<String> {
    use crate::metadata_write_policy::WriteTarget;
    // Named versions go to the version catalog first; the carriers then drop `apa:VersionsJson`.
    let versioned = edits.filter(|_| !is_view_only_path(path)).map(|e| {
        let mut e = e.clone();
        let in_catalog = crate::photo_versions::sync(path, &e, || {
            develop_xmp::DevelopGeometry::from_technical(&read_metadata_unlocked(path).technical)
        });
        e.xmp_provenance.set_versions_in_catalog(in_catalog);
        e
    });
    let edits = versioned.as_ref().or(edits);
    let has_c2pa = !is_raw_path(path) && !is_view_only_path(path) && file_has_embedded_c2pa(path);
    let mut target = crate::metadata_write_policy::current_target(path, has_c2pa);
    // The C2PA warning's "Write Anyway" embeds even when the preset would use a sidecar.
    if force_embed_c2pa && !target.writes_embedded() && target != WriteTarget::HistoryOnly {
        target = WriteTarget::Embedded;
    }
    let has_sidecar = crate::metadata_sidecar::sidecar_path(path).is_some_and(|p| p.exists())
        || crate::metadata_sidecar::legacy_sidecar_path(path).is_some_and(|p| p.exists());
    // What the photo reads as now: the pending store's baseline, and what tells a sidecar write
    // which fields this save changed (see `sidecar_payload`).
    let writes_sidecar = is_raw_path(path)
        || existing_sidecar_xmp_path(path).is_some()
        || target.writes_sidecar()
        || !target.writes_embedded()
        || !has_embedded_writer(path);
    let on_disk = (has_sidecar || writes_sidecar || target == WriteTarget::HistoryOnly)
        .then(|| read_metadata_unlocked(path));

    if target == WriteTarget::HistoryOnly {
        let on_disk = on_disk.unwrap_or_default();
        crate::pending_metadata::store_pending(lease, path, &on_disk.metadata, meta)?;
        // Develop settings have no pending store: they still go to their carrier, with the
        // file's descriptive metadata left as it is.
        if edits.is_some() && !edits_equivalent(edits, on_disk.edits.as_ref()) {
            let develop_target = if has_c2pa {
                WriteTarget::XmpSidecar
            } else {
                WriteTarget::Embedded
            };
            let read = Some(&on_disk.metadata);
            write_metadata_unlocked(path, &on_disk.metadata, edits, develop_target, read)?;
        }
        return Ok("Saved to history only (Save History Only): not written to the file".into());
    }

    let read = on_disk.as_ref().map(|b| &b.metadata);
    let message = write_metadata_unlocked(path, meta, edits, target, read)?;
    if let Some(on_disk) = on_disk.as_ref().filter(|_| has_sidecar) {
        crate::pending_metadata::acknowledge_written(lease, path, &on_disk.metadata, meta)?;
    }
    Ok(message)
}

/// Normalize a description string for XMP vs IPTC-IIM conflict detection (PR #161):
/// converts `\r\n` and `\r` line endings to `\n` and trims leading/trailing whitespace so
/// Photo Mechanic multi-line captions never trigger false conflict banners while real text or
/// paragraph-count differences are still detected.
pub fn normalize_description_for_conflict(raw: &str) -> String {
    raw.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string()
}

/// Returns `true` when non-empty XMP and IPTC-IIM descriptions genuinely differ after
/// line-ending and outer-whitespace normalization (PR #161).
#[allow(dead_code)]
pub fn descriptions_conflict(xmp_desc: Option<&str>, iptc_desc: Option<&str>) -> bool {
    let x = normalize_description_for_conflict(xmp_desc.unwrap_or(""));
    let i = normalize_description_for_conflict(iptc_desc.unwrap_or(""));
    !x.is_empty() && !i.is_empty() && x != i
}

/// Check whether an embeddable image container (JPEG, PNG, TIFF, WebP) currently carries
/// embedded C2PA Content Credentials whose cryptographic signature would be invalidated by
/// in-place segment rewriting.
pub fn file_has_embedded_c2pa(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => jpeg::read_jpeg_metadata(path)
            .map(|b| b.technical.has_c2pa)
            .unwrap_or(false),
        "png" => png::read_png_metadata(path)
            .map(|b| b.technical.has_c2pa)
            .unwrap_or(false),
        "tif" | "tiff" => tiff::read_tiff_metadata(path)
            .map(|b| b.technical.has_c2pa)
            .unwrap_or(false),
        "webp" => webp::read_webp_metadata(path)
            .map(|b| b.technical.has_c2pa)
            .unwrap_or(false),
        _ => false,
    }
}

/// `read` is the photo's metadata as read before this save, when known: it tells a sidecar write
/// which fields this save changed (see [`sidecar_payload`]).
fn write_metadata_unlocked(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    target: crate::metadata_write_policy::WriteTarget,
    read: Option<&PhotoMetadata>,
) -> Result<String> {
    // Hard safety boundary: view-only PSD/PSB files are never written or mutated
    if is_view_only_path(path) {
        return Err(anyhow!(
            "Read-only format ({}): metadata writes are disabled for PSD/PSB files",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file")
        ));
    }
    // Hard safety boundary: proprietary RAW files are NEVER rewritten directly
    if is_raw_path(path) {
        return write_sidecar_verified(path, meta, edits, read);
    }

    // C2PA Content Credentials: the write preset routes signed files to the sidecar (rewriting
    // embedded segments breaks the manifest hash) unless the user chose to embed anyway.
    if !target.writes_embedded() {
        write_non_raw_sidecar(path, meta, edits, read)?;
        return Ok(if file_has_embedded_c2pa(path) {
            "Wrote XMP sidecar (C2PA signature preserved)".to_string()
        } else {
            "Wrote XMP sidecar".to_string()
        });
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // The version catalog is keyed by the photo's hash: it follows the rewritten bytes.
    let catalog = matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp")
        .then(|| crate::photo_versions::before_rewrite(path))
        .flatten();
    let embedded: Result<&str> = match ext.as_str() {
        "jpg" | "jpeg" => {
            let embedded = carrier_edits(path, path, edits);
            jpeg::write_jpeg_metadata(path, meta, embedded.as_ref())?;
            develop_xmp::note_written(path, embedded.as_ref());
            Ok("Embedded IPTC + XMP in JPEG")
        }
        "png" => {
            let embedded = carrier_edits(path, path, edits);
            png::write_png_metadata(path, meta, embedded.as_ref())?;
            develop_xmp::note_written(path, embedded.as_ref());
            Ok("Embedded XMP in PNG")
        }
        "tif" | "tiff" => {
            let embedded = carrier_edits(path, path, edits);
            match tiff::write_tiff_metadata(path, meta, embedded.as_ref()) {
                Ok(()) => {
                    develop_xmp::note_written(path, embedded.as_ref());
                    Ok("Embedded IPTC + XMP in TIFF")
                }
                // BigTIFF / SubIFD layouts this writer can't rewrite safely.
                Err(_) => Err(anyhow!("this TIFF layout")),
            }
        }
        "webp" => {
            let embedded = carrier_edits(path, path, edits);
            webp::write_webp_metadata(path, meta, embedded.as_ref())?;
            develop_xmp::note_written(path, embedded.as_ref());
            Ok("Embedded XMP in WebP")
        }
        // JPEG XL, HEIC/HEIF, AVIF and others have no embedded writer here yet.
        _ => Err(anyhow!("{} files", ext.to_ascii_uppercase())),
    };
    crate::photo_versions::after_rewrite(path, catalog);
    match embedded {
        Ok(message) => {
            if target.writes_sidecar() {
                write_non_raw_sidecar(path, meta, edits, read)?;
                return Ok(format!("{message}, and wrote XMP sidecar"));
            }
            sync_existing_sidecars(path, meta, edits, read)?;
            Ok(message.to_string())
        }
        Err(unsupported) => {
            write_non_raw_sidecar(path, meta, edits, read)?;
            Ok(format!(
                "Wrote XMP sidecar: this app can't write metadata into {unsupported} yet"
            ))
        }
    }
}

/// Sidecar-only write for a non-RAW photo (C2PA-signed, a format without an embedded writer).
/// When a same-stem RAW owns the stem sidecar's develop block, only descriptive fields go there,
/// and a develop change, which has nowhere else to land, is refused before anything is written
/// (SwiftUI's `StemSidecarDevelopOwnedByRawError`).
fn write_non_raw_sidecar(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    read: Option<&PhotoMetadata>,
) -> Result<String> {
    if let Some(raw) = crate::sidecar_ownership::develop_owning_raw_sibling(path, true) {
        if edits.is_some() && !edits_equivalent(edits, embedded_edits(path).as_ref()) {
            return Err(crate::sidecar_ownership::StemSidecarDevelopOwnedByRaw {
                image: path.to_path_buf(),
                raw,
            }
            .into());
        }
        return write_sidecar_verified(path, meta, None, read);
    }
    write_sidecar_verified(path, meta, edits, read)
}

/// The develop settings to serialize into one carrier (the photo itself, or a sidecar) with the
/// develop write plan attached: only the groups changed since that packet was read or last
/// written are rewritten. `None` when the save touches nothing develop-related there.
fn carrier_edits(photo: &Path, carrier: &Path, edits: Option<&EditSettings>) -> Option<EditSettings> {
    let is_raw = photo
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(crate::sidecar_ownership::is_raw_file_name);
    develop_xmp::edits_for_carrier(photo, carrier, edits, is_raw, || {
        develop_xmp::DevelopGeometry::from_technical(&read_metadata_unlocked(photo).technical)
    })
}

/// The develop settings a non-RAW photo carries itself: its embedded XMP, else the legacy
/// `.edits.json`. Never the stem sidecar.
fn embedded_edits(path: &Path) -> Option<EditSettings> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let embedded = match ext.as_str() {
        "jpg" | "jpeg" => jpeg::read_jpeg_metadata(path).ok(),
        "png" => png::read_png_metadata(path).ok(),
        "tif" | "tiff" => tiff::read_tiff_metadata(path).ok(),
        "webp" => webp::read_webp_metadata(path).ok(),
        "jxl" => jxl::read_jxl_metadata(path).ok(),
        "heic" | "heif" | "hif" | "avif" => isobmff::read_isobmff_metadata(path).ok(),
        _ => None,
    };
    embedded
        .and_then(|bundle| bundle.edits)
        .or_else(|| EditSettings::load_sidecar(path))
}

/// Semantic develop equality where "no settings" and identity settings are the same thing.
fn edits_equivalent(a: Option<&EditSettings>, b: Option<&EditSettings>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        (Some(e), None) | (None, Some(e)) => e.is_identity(),
        (None, None) => true,
    }
}

/// Lightweight on-disk revision fingerprint for detecting external sidecar/source edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileRevision {
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
}

/// Capture the current on-disk revision for a file, or `None` if it does not exist.
pub fn file_revision(path: &Path) -> Option<FileRevision> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileRevision {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

/// Return whichever XMP sidecar file currently exists on disk for `photo_path`, if any.
pub fn existing_sidecar_xmp_path(photo_path: &Path) -> Option<PathBuf> {
    let standard = sidecar_xmp_path(photo_path);
    if standard.is_file() {
        return Some(standard);
    }
    let alt = alt_sidecar_xmp_path(photo_path);
    if alt.is_file() {
        return Some(alt);
    }
    None
}

/// Capture the on-disk revision of the active XMP sidecar for `photo_path`, if one exists.
pub fn sidecar_xmp_revision(photo_path: &Path) -> Option<FileRevision> {
    existing_sidecar_xmp_path(photo_path).and_then(|p| file_revision(&p))
}

/// Returns true if writing an empty/identity edit reset to `photo_path` would needlessly
/// create a brand-new empty `.xmp` sidecar on disk.
pub fn should_skip_empty_new_sidecar(
    photo_path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> bool {
    let uses_sidecar_only = is_raw_path(photo_path)
        || file_has_embedded_c2pa(photo_path)
        || !matches!(
            photo_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp"
        );
    if !uses_sidecar_only {
        return false;
    }
    if existing_sidecar_xmp_path(photo_path).is_some() {
        return false;
    }
    let edits_empty = edits.map(|e| e.is_identity()).unwrap_or(true);
    let meta_empty = !meta.has_descriptive_content()
        && meta.rating == 0
        && meta.color_label == ColorLabel::None
        && !meta.rejected
        && meta.gps_latitude.is_none()
        && meta.gps_longitude.is_none()
        && meta.gps_altitude.is_none();
    edits_empty && meta_empty
}

/// Read an existing XMP sidecar strictly: returns `Ok(None)` only when the file does not exist,
/// and returns `Err` (failing closed) if the file exists but cannot be read as UTF-8, so we never
/// silently overwrite external Lightroom/ACR XMP data on transient I/O or permission errors.
fn read_existing_sidecar_strict(sidecar: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(sidecar) {
        Ok(content) => Ok(Some(content)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(anyhow!(
            "refusing to overwrite unreadable existing XMP sidecar {}: {err}",
            sidecar.display()
        )),
    }
}

fn sync_existing_sidecars(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    read: Option<&PhotoMetadata>,
) -> Result<()> {
    let standard = sidecar_xmp_path(path);
    for sc in [standard.clone(), alt_sidecar_xmp_path(path)] {
        if sc.exists() {
            // The stem sidecar's develop block belongs to a same-stem RAW: mirror only the
            // shared descriptive record into it. `IMG.JPG.xmp` is the JPEG's own.
            let sc_edits = if sc == standard
                && crate::sidecar_ownership::stem_sidecar_develop_belongs_to_raw_sibling(path, true)
            {
                None
            } else {
                edits
            };
            let sc_edits = carrier_edits(path, &sc, sc_edits);
            let existing = read_existing_sidecar_strict(&sc)?;
            let payload = sidecar_payload(meta, read, existing.as_deref());
            let xml =
                xmp::serialize_xmp_preserving(existing.as_deref(), &payload, sc_edits.as_ref());
            let parsed = xmp::parse_xmp(&xml);
            verify_written_metadata(&payload, &parsed.metadata)
                .with_context(|| format!("verify sidecar XMP {}", sc.display()))?;
            jpeg::atomic_write(&sc, xml.as_bytes())?;
            develop_xmp::note_written(&sc, sc_edits.as_ref());
        }
    }
    Ok(())
}

fn write_sidecar_verified(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    read: Option<&PhotoMetadata>,
) -> Result<String> {
    let standard = sidecar_xmp_path(path);
    let alt = alt_sidecar_xmp_path(path);
    let sidecar = if !standard.exists() && alt.exists() {
        alt
    } else {
        standard
    };
    let edits = carrier_edits(path, &sidecar, edits);
    let existing = read_existing_sidecar_strict(&sidecar)?;
    let payload = sidecar_payload(meta, read, existing.as_deref());
    let xml = xmp::serialize_xmp_preserving(existing.as_deref(), &payload, edits.as_ref());
    let parsed = xmp::parse_xmp(&xml);
    verify_written_metadata(&payload, &parsed.metadata)
        .with_context(|| format!("verify XMP sidecar {}", sidecar.display()))?;
    jpeg::atomic_write(&sidecar, xml.as_bytes())
        .with_context(|| format!("write XMP sidecar {}", sidecar.display()))?;
    develop_xmp::note_written(&sidecar, edits.as_ref());
    Ok(format!(
        "Saved XMP sidecar ({})",
        sidecar
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("sidecar.xmp")
    ))
}

/// The record a sidecar write serializes, given what the photo read as before this save (`read`):
///
/// - When a descriptive field changed, the whole record, as SwiftUI's `saveSidecar` writes it.
/// - Otherwise the sidecar's own record, with only the rating, label or GPS this save changed:
///   SwiftUI's rating, label and develop writes patch just their own properties. So a develop
///   save rewrites only the develop block, and the embedded values the photo shows through the
///   sidecar (EXIF Artist, an IIM date, GPS) aren't copied into it.
///
/// Without `read` (not known), the whole record.
fn sidecar_payload<'a>(
    meta: &'a PhotoMetadata,
    read: Option<&PhotoMetadata>,
    existing_xml: Option<&str>,
) -> std::borrow::Cow<'a, PhotoMetadata> {
    use std::borrow::Cow;
    let Some(read) = read else {
        return Cow::Borrowed(meta);
    };
    if !meta.descriptive_fields_equal(read) {
        return Cow::Borrowed(meta);
    }
    let mut own = existing_xml.map(|x| xmp::parse_xmp(x).metadata).unwrap_or_default();
    if (meta.rating, meta.rejected) != (read.rating, read.rejected) {
        own.rating = meta.rating;
        own.rejected = meta.rejected;
    }
    if meta.color_label != read.color_label {
        own.color_label = meta.color_label;
    }
    if (meta.gps_latitude, meta.gps_longitude) != (read.gps_latitude, read.gps_longitude) {
        own.gps_latitude = meta.gps_latitude;
        own.gps_longitude = meta.gps_longitude;
    }
    if meta.gps_altitude != read.gps_altitude {
        own.gps_altitude = meta.gps_altitude;
    }
    own.has_saved_metadata = own.has_descriptive_content();
    Cow::Owned(own)
}

/// Whether this app writes metadata into the photo itself for this format.
fn has_embedded_writer(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp")
}

/// Authoritative semantic read-back verifier (mirroring SwiftUI `IPTCMetadataVerifier` /
/// `docs/metadata-field-support.md`) ensuring every populated field reads back identically
/// before a staged file replaces the original on disk.
pub fn verify_written_metadata(expected: &PhotoMetadata, actual: &PhotoMetadata) -> Result<()> {
    let norm = |s: &str| -> String {
        s.replace("\r\n", "\n")
            .replace('\r', "\n")
            .trim()
            .to_string()
    };

    let check_scalar = |field: &str, exp: &str, act: &str| -> Result<()> {
        let e = norm(exp);
        let a = norm(act);
        if !e.is_empty() && e != a {
            return Err(anyhow!("read-back mismatch on `{field}`: expected `{e}`, got `{a}`"));
        }
        Ok(())
    };

    check_scalar("headline", &expected.headline, &actual.headline)?;
    check_scalar("title", &expected.title, &actual.title)?;
    check_scalar("description", &expected.description, &actual.description)?;
    check_scalar(
        "extended_description",
        &expected.extended_description,
        &actual.extended_description,
    )?;
    check_scalar("copyright", &expected.copyright, &actual.copyright)?;
    check_scalar(
        "rights_usage_terms",
        &expected.rights_usage_terms,
        &actual.rights_usage_terms,
    )?;
    check_scalar("credit", &expected.credit, &actual.credit)?;
    check_scalar("source", &expected.source, &actual.source)?;
    check_scalar("instructions", &expected.instructions, &actual.instructions)?;
    check_scalar("job_id", &expected.job_id, &actual.job_id)?;
    check_scalar(
        "caption_writer",
        &expected.caption_writer,
        &actual.caption_writer,
    )?;
    check_scalar(
        "creator_job_title",
        &expected.creator_job_title,
        &actual.creator_job_title,
    )?;
    check_scalar("event", &expected.event, &actual.event)?;
    check_scalar(
        "digital_image_guid",
        &expected.digital_image_guid,
        &actual.digital_image_guid,
    )?;
    check_scalar(
        "image_supplier_image_id",
        &expected.image_supplier_image_id,
        &actual.image_supplier_image_id,
    )?;
    check_scalar("web_statement", &expected.web_statement, &actual.web_statement)?;
    check_scalar("alt_text", &expected.alt_text, &actual.alt_text)?;
    check_scalar(
        "location_created.city",
        &expected.location_created.city,
        &actual.location_created.city,
    )?;
    check_scalar(
        "location_created.country",
        &expected.location_created.country,
        &actual.location_created.country,
    )?;
    let trimmed_locations = |m: &PhotoMetadata| -> Vec<LocationInfo> {
        m.non_empty_locations_created()
            .into_iter()
            .map(|l| LocationInfo {
                sublocation: norm(&l.sublocation),
                city: norm(&l.city),
                state: norm(&l.state),
                country: norm(&l.country),
                country_code: norm(&l.country_code),
            })
            .collect()
    };
    let exp_locs = trimmed_locations(expected);
    if !exp_locs.is_empty() && exp_locs != trimmed_locations(actual) {
        return Err(anyhow!("read-back mismatch on `locations_created`"));
    }

    // Unique trimmed sets (order ignored) for keywords & person_shown
    let exp_kw: BTreeSet<String> = expected
        .keywords
        .iter()
        .map(|s| norm(s).to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let act_kw: BTreeSet<String> = actual
        .keywords
        .iter()
        .map(|s| norm(s).to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if !exp_kw.is_empty() && !exp_kw.is_subset(&act_kw) {
        return Err(anyhow!("read-back mismatch on `keywords`"));
    }

    let exp_p: BTreeSet<String> = expected
        .person_shown
        .iter()
        .map(|s| norm(s).to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let act_p: BTreeSet<String> = actual
        .person_shown
        .iter()
        .map(|s| norm(s).to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if !exp_p.is_empty() && !exp_p.is_subset(&act_p) {
        return Err(anyhow!("read-back mismatch on `person_shown`"));
    }

    // Ordered sequence for creators
    let exp_cr: Vec<String> = expected
        .creators
        .iter()
        .map(|s| norm(s))
        .filter(|s| !s.is_empty())
        .collect();
    let act_cr: Vec<String> = actual
        .creators
        .iter()
        .map(|s| norm(s))
        .filter(|s| !s.is_empty())
        .collect();
    if !exp_cr.is_empty() && exp_cr != act_cr {
        return Err(anyhow!("read-back mismatch on `creators`"));
    }

    if expected.rejected {
        if !actual.rejected {
            return Err(anyhow!("read-back mismatch on `rejected` flag"));
        }
    } else if expected.rating > 0 && actual.rating != expected.rating.min(5) {
        return Err(anyhow!(
            "read-back mismatch on `rating`: expected {}, got {}",
            expected.rating,
            actual.rating
        ));
    }

    if expected.color_label != ColorLabel::None && actual.color_label != expected.color_label {
        return Err(anyhow!("read-back mismatch on `color_label`"));
    }

    if expected.urgency.is_some() && actual.urgency != expected.urgency {
        return Err(anyhow!("read-back mismatch on `urgency`"));
    }

    if expected.digital_source_type != DigitalSourceType::None
        && actual.digital_source_type != expected.digital_source_type
    {
        return Err(anyhow!("read-back mismatch on `digital_source_type`"));
    }

    if let (Some(elat), Some(elon)) = (expected.gps_latitude, expected.gps_longitude) {
        let (Some(alat), Some(alon)) = (actual.gps_latitude, actual.gps_longitude) else {
            return Err(anyhow!("read-back lost GPS coordinates"));
        };
        // Match IEEE round-half-to-even %.6f XMP formatting (PR #160)
        let lat_eq = format!("{elat:.6}") == format!("{alat:.6}") || (elat - alat).abs() <= 1e-4;
        let lon_eq = format!("{elon:.6}") == format!("{alon:.6}") || (elon - alon).abs() <= 1e-4;
        if !lat_eq || !lon_eq {
            return Err(anyhow!("read-back GPS coordinate drift"));
        }
    }

    Ok(())
}

/// True when direct/CR3 parsing left core technical EXIF fields unpopulated and `rawler` may help.
fn needs_raw_technical_fallback(t: &TechnicalMeta) -> bool {
    t.camera.is_none()
        || t.lens.is_none()
        || t.iso.is_none()
        || t.shutter.is_none()
        || t.aperture.is_none()
        || t.focal_length.is_none()
        || t.captured.is_none()
        || t.width == 0
        || t.height == 0
}

fn read_raw_file_bytes(path: &Path) -> Option<Vec<u8>> {
    // Most RAW headers/IFDs live within the first few MB, but some cameras (DNG/NEF/ARW) place
    // SubIFDs or XMP near the end; read the file safely up to a generous cap.
    let len = std::fs::metadata(path).ok()?.len();
    if len == 0 || len > 256 * 1024 * 1024 {
        return None;
    }
    std::fs::read(path).ok()
}

/// Directly parse TIFF-based or custom-header RAW containers (ARW, NEF, NRW, CR2, DNG, RAF, ORF,
/// RW2, PEF, SRW, IIQ, MRW, 3FR, FFF) without requiring camera-model tables in `rawler`.
fn parse_raw_direct_bytes(bytes: &[u8]) -> Option<MetadataBundle> {
    let tiff_slice = exif::extract_tiff_from_raw_bytes(bytes)?;
    let parsed = exif::parse_tiff_full(tiff_slice)?;
    Some(tiff::bundle_from_parsed_tiff(parsed))
}

fn read_raw_technical_rawler_bytes(bytes: &[u8]) -> Option<TechnicalMeta> {
    let rawsource = RawSource::new_from_slice(bytes);
    read_raw_technical_from_source(&rawsource)
}

fn read_raw_technical_rawler(path: &Path) -> Option<TechnicalMeta> {
    let rawsource = RawSource::new(path).ok()?;
    read_raw_technical_from_source(&rawsource)
}

fn read_raw_technical_from_source(rawsource: &RawSource) -> Option<TechnicalMeta> {
    let decoder = rawler::get_decoder(rawsource).ok()?;
    let params = RawDecodeParams::default();
    let md = decoder.raw_metadata(rawsource, &params).ok()?;

    let make = (!md.make.trim().is_empty()).then(|| md.make.trim().to_string());
    let model = (!md.model.trim().is_empty()).then(|| md.model.trim().to_string());
    let camera = exif::combine_make_model(make.as_deref(), model.as_deref());

    let lens = md
        .lens
        .as_ref()
        .map(|l| l.lens_name.clone())
        .or_else(|| md.exif.lens_model.clone())
        .filter(|s| !s.trim().is_empty());

    let iso = md
        .exif
        .iso_speed_ratings
        .filter(|&v| v > 0 && v < 65535)
        .map(|v| v as u32)
        .or(md.exif.iso_speed)
        .or(md.exif.recommended_exposure_index);

    let exposure_time_secs = md.exif.exposure_time.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        let secs = r.n as f64 / r.d as f64;
        (secs.is_finite() && secs > 0.0).then_some(secs)
    });
    let shutter = exposure_time_secs.map(exif::format_shutter_speed);

    let fnumber = md.exif.fnumber.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        let f = r.n as f64 / r.d as f64;
        (f.is_finite() && f > 0.0).then_some(f)
    });
    let aperture = fnumber.map(exif::format_aperture);

    let focal_length_mm = md.exif.focal_length.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        let fl = r.n as f64 / r.d as f64;
        (fl.is_finite() && fl > 0.0).then_some(fl)
    });
    let focal_length = focal_length_mm.map(exif::format_focal_length);

    let captured = md
        .exif
        .date_time_original
        .clone()
        .or_else(|| md.exif.create_date.clone())
        .map(|raw| {
            let bytes = raw.as_bytes();
            if bytes.len() >= 10 && bytes[4] == b':' && bytes[7] == b':' {
                let mut out = raw.into_bytes();
                out[4] = b'-';
                out[7] = b'-';
                String::from_utf8(out).unwrap_or_default()
            } else {
                raw
            }
        });

    Some(TechnicalMeta {
        make,
        model,
        camera,
        serial_number: md.exif.serial_number.clone(),
        lens,
        captured,
        focal_length,
        aperture,
        shutter,
        iso,
        exposure_time_secs,
        fnumber,
        focal_length_mm,
        orientation: md.exif.orientation.unwrap_or(1),
        ..Default::default()
    })
}

#[cfg(test)]
mod compat_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::EditSettings;

    fn sample_journalist_meta() -> PhotoMetadata {
        PhotoMetadata {
            title: "Press Briefing Oslo".to_string(),
            localized_titles: vec![
                LocalizedText {
                    language: "x-default".to_string(),
                    value: "Press Briefing Oslo".to_string(),
                },
                LocalizedText {
                    language: "nb-NO".to_string(),
                    value: "Pressekonferanse i Oslo".to_string(),
                },
            ],
            headline: "Statsministeren på Stortinget".to_string(),
            description: "2026-06-19 Oslo, Norge: Pressekonferanse med Åse Ødegård & Truls Aagedal."
                .to_string(),
            extended_description: "Prime minister speaking at podium in front of Stortinget."
                .to_string(),
            keywords: vec![
                "politikk".to_string(),
                "Oslo".to_string(),
                "Østlandet".to_string(),
            ],
            person_shown: vec!["Åse Ødegård".to_string(), "Jonathan".to_string()],
            creators: vec!["Truls Aagedal".to_string()],
            copyright: "Truls Aagedal / TV 2".to_string(),
            rights_usage_terms: "Editorial use only".to_string(),
            credit: "TV 2".to_string(),
            source: "Aagedal Photo Agent".to_string(),
            contact: CreatorContactInfo {
                city: "Oslo".to_string(),
                country: "Norway".to_string(),
                email: "photo@tv2.no".to_string(),
                ..Default::default()
            },
            location_created: LocationInfo {
                sublocation: "Stortinget".to_string(),
                city: "Oslo".to_string(),
                state: "Oslo".to_string(),
                country: "Norway".to_string(),
                country_code: "NOR".to_string(),
            },
            location_shown: LocationInfo {
                city: "Ålesund".to_string(),
                country: "Norway".to_string(),
                ..Default::default()
            },
            extra_locations_shown: vec![],
            locations_created: vec![LocationInfo {
                sublocation: "Karl Johans gate".to_string(),
                city: "Oslo".to_string(),
                country: "Norway".to_string(),
                ..Default::default()
            }],
            digital_source_type: DigitalSourceType::DigitalCapture,
            rating: 4,
            rejected: false,
            color_label: ColorLabel::Purple,
            gps_latitude: Some(59.9139),
            gps_longitude: Some(10.7522),
            gps_altitude: Some(28.5),
            date_created: Some("2026-06-19T14:30:00+02:00".to_string()),
            urgency: Some(3),
            instructions: "Embargo until 18:00 CET".to_string(),
            job_id: "OSLO-2026-001".to_string(),
            caption_writer: "Truls Aagedal".to_string(),
            creator_job_title: "Staff Photographer".to_string(),
            event: "Parliament Press Briefing".to_string(),
            intellectual_genre: "Actuality".to_string(),
            scene: vec!["011200".to_string()],
            subject_code: vec!["11000000".to_string()],
            organisation_in_image: vec!["Stortinget".to_string()],
            organisation_in_image_code: vec!["NO-STORTINGET".to_string()],
            digital_image_guid: "urn:uuid:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d".to_string(),
            image_supplier_image_id: "TV2-2026-8841".to_string(),
            image_suppliers: vec![ImageSupplier {
                name: "TV 2 Nyheter".to_string(),
                id: "NO-TV2".to_string(),
            }],
            media_topics: vec![CvTerm {
                cv_id: "http://cv.iptc.org/newscodes/mediatopic/".to_string(),
                cv_term_id: "http://cv.iptc.org/newscodes/mediatopic/11000000".to_string(),
                cv_term_name: "politics".to_string(),
                cv_term_refined_about: String::new(),
            }],
            genres: vec![CvTerm {
                cv_id: "http://cv.iptc.org/newscodes/genre/".to_string(),
                cv_term_id: "http://cv.iptc.org/newscodes/genre/Current".to_string(),
                cv_term_name: "Current".to_string(),
                cv_term_refined_about: String::new(),
            }],
            web_statement: "https://aagedal.me/rights".to_string(),
            alt_text: "Press briefing outside Stortinget in Oslo".to_string(),
            has_saved_metadata: true,
        }
    }

    #[test]
    fn iptc_iim_utf8_roundtrip_preserves_nordic_characters() {
        let meta = sample_journalist_meta();
        let app13 = iptc::build_app13_iptc(&meta, None);
        let decoded = iptc::parse_app13_iptc(&app13).expect("parse app13");

        assert_eq!(decoded.title, "Press Briefing Oslo");
        assert_eq!(decoded.headline, "Statsministeren på Stortinget");
        assert_eq!(decoded.description, meta.description);
        assert_eq!(decoded.keywords, meta.keywords);
        assert_eq!(decoded.creators, meta.creators);
        assert_eq!(decoded.copyright, "Truls Aagedal / TV 2");
        assert_eq!(decoded.urgency, Some(3));
        assert_eq!(decoded.subject_code, vec!["11000000"]);
        assert_eq!(decoded.location_created.city, "Oslo");
        assert_eq!(decoded.location_created.country_code, "NOR");
    }

    #[test]
    fn xmp_roundtrip_preserves_iptc_ext_plus_localized_titles_and_apa_edits() {
        let meta = sample_journalist_meta();
        let edits = EditSettings {
            exposure: -0.85,
            contrast: 21.0,
            highlights: -16.0,
            shadows: 14.0,
            whites: 10.0,
            blacks: -5.0,
            temperature: 12.0,
            tint: 4.0,
            saturation: 22.0,
            vibrance: 8.0,
            density: 5.0,
            sharpness: 15.0,
            clarity: 10.0,
            dehaze: 4.0,
            tone_curve: [0.02, 0.23, 0.52, 0.77, 0.98],
            rotation_quarter_turns: 1,
            crop: crate::edits::CropRect {
                x: 0.1,
                y: 0.05,
                w: 0.8,
                h: 0.9,
            },
            redactions: vec![crate::edits::RedactRegion {
                x: 0.25,
                y: 0.15,
                w: 0.18,
                h: 0.22,
                style: crate::edits::RedactStyle::Blur,
                ..crate::edits::RedactRegion::default()
            }],
            layers: vec![crate::edits::MaskLayer {
                id: crate::layer_id::LayerId::legacy(1),
                name: "Brush 1".to_string(),
                exposure: 0.75,
                anonymizer_enabled: true,
                anon_mosaic: true,
                anon_mosaic_size: 30.0,
                ..Default::default()
            }],
            ..Default::default()
        };

        let xml = xmp::serialize_xmp(&meta, Some(&edits));
        let parsed = xmp::parse_xmp(&xml);
        verify_written_metadata(&meta, &parsed.metadata).expect("semantic verification");

        assert_eq!(parsed.metadata.localized_titles.len(), 2);
        assert_eq!(parsed.metadata.localized_titles[1].language, "nb-NO");
        assert_eq!(
            parsed.metadata.localized_titles[1].value,
            "Pressekonferanse i Oslo"
        );
        assert_eq!(
            parsed.metadata.extended_description,
            meta.extended_description
        );
        assert_eq!(parsed.metadata.urgency, Some(3));
        assert_eq!(
            parsed.metadata.organisation_in_image_code,
            vec!["NO-STORTINGET"]
        );
        assert_eq!(parsed.metadata.digital_image_guid, meta.digital_image_guid);
        assert_eq!(
            parsed.metadata.image_supplier_image_id,
            meta.image_supplier_image_id
        );
        assert_eq!(parsed.metadata.image_suppliers, meta.image_suppliers);
        assert_eq!(parsed.metadata.media_topics.len(), 1);
        assert_eq!(parsed.metadata.genres.len(), 1);
        assert!((parsed.metadata.gps_altitude.unwrap() - 28.5).abs() < 0.05);

        let rt_edits = parsed.edits.expect("apa edits roundtrip");
        assert_eq!(rt_edits.layers.len(), 1);
        assert_eq!(rt_edits.layers[0].name, "Brush 1");
        assert!((rt_edits.exposure - (-0.85)).abs() < 1e-2);
    }

    #[test]
    fn descriptive_xmp_write_preserves_existing_crs_develop_settings_untouched() {
        let existing = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:xap="http://ns.adobe.com/xap/1.0/"
    xap:Rating="2"
    crs:Exposure2012="+1.50"
    crs:Contrast2012="+25"
    crs:Texture="+12">
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 10</rdf:li>
     <rdf:li>255, 250</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

        // Rating change ONLY (`edits = None`): must NOT wipe crs:Exposure2012 or ToneCurvePV2012,
        // and MUST replace legacy `xap:Rating="2"` rather than duplicating it!
        let mut meta = sample_journalist_meta();
        meta.rating = 5;
        let rewritten = xmp::serialize_xmp_preserving(Some(existing), &meta, None);
        assert!(rewritten.contains("crs:Exposure2012=\"+1.50\""));
        assert!(rewritten.contains("crs:Texture=\"+12\""));
        assert!(rewritten.contains("crs:ToneCurvePV2012"));
        assert!(!rewritten.contains("xap:Rating=\"2\""));
        assert!(rewritten.contains("xmp:Rating=\"5\""));

        let reparsed = xmp::parse_xmp(&rewritten);
        assert_eq!(reparsed.metadata.rating, 5);
        assert!((reparsed.edits.unwrap().exposure - 1.50).abs() < 1e-2);
    }

    #[test]
    fn jpeg_lossless_segment_rewrite_roundtrip() {
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([120, 180, 220]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Jpeg)
            .expect("encode jpeg");
        let jpeg_bytes = cursor.into_inner();

        let meta = sample_journalist_meta();
        let rewritten = jpeg::rewrite_jpeg_bytes(&jpeg_bytes, &meta, None).expect("rewrite jpeg");

        let decoded_img = image::load_from_memory(&rewritten).expect("decode rewritten jpeg");
        assert_eq!(decoded_img.width(), 16);
        assert_eq!(decoded_img.height(), 16);

        let bundle = jpeg::parse_jpeg_bytes(&rewritten).expect("parse rewritten jpeg");
        verify_written_metadata(&meta, &bundle.metadata).expect("jpeg verification");
    }

    #[test]
    fn png_lossless_itxt_xmp_and_exif_roundtrip() {
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([40, 80, 120]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png)
            .expect("encode png");
        let png_bytes = cursor.into_inner();

        let meta = sample_journalist_meta();
        let tech = TechnicalMeta {
            make: Some("Canon".to_string()),
            model: Some("Canon EOS R1".to_string()),
            lens: Some("RF28-70mm F2 L USM".to_string()),
            iso: Some(800),
            exposure_time_secs: Some(1.0 / 500.0),
            fnumber: Some(2.0),
            focal_length_mm: Some(50.0),
            ..Default::default()
        };
        let exif_tiff = exif::build_exif_tiff(&tech, Some(&meta), 1);
        let opts = xmp::XmpExportOptions {
            creator_tool: Some("Aagedal Photo Agent Rust"),
            baked_edits: None,
            strip_redaction_regions: false,
            normalize_orientation: true,
        };
        let rewritten = png::rewrite_export_png_bytes(&png_bytes, &meta, Some(&exif_tiff), &opts)
            .expect("rewrite export png");

        let decoded_img = image::load_from_memory(&rewritten).expect("decode rewritten png");
        assert_eq!(decoded_img.width(), 8);
        assert_eq!(decoded_img.height(), 8);

        let bundle = png::parse_png_bytes(&rewritten).expect("parse rewritten png");
        verify_written_metadata(&meta, &bundle.metadata).expect("png verification");
        assert_eq!(bundle.technical.camera.as_deref(), Some("Canon EOS R1"));
        assert_eq!(bundle.technical.lens.as_deref(), Some("RF28-70mm F2 L USM"));
        assert_eq!(bundle.technical.iso, Some(800));
        assert_eq!(bundle.technical.aperture.as_deref(), Some("f/2"));
        assert_eq!(bundle.technical.shutter.as_deref(), Some("1/500 s"));
    }

    #[test]
    fn tiff_lossless_embed_preserves_pixels_and_roundtrips_iptc_xmp_exif() {
        let img = image::RgbImage::from_fn(12, 10, |x, y| {
            image::Rgb([(x * 20) as u8, (y * 24) as u8, 150])
        });
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Tiff)
            .expect("encode tiff");
        let tiff_bytes = cursor.into_inner();

        let meta = sample_journalist_meta();
        let tech = TechnicalMeta {
            make: Some("Sony".to_string()),
            model: Some("ILCE-1".to_string()),
            lens: Some("FE 70-200mm F2.8 GM OSS II".to_string()),
            iso: Some(1600),
            exposure_time_secs: Some(1.0 / 1000.0),
            fnumber: Some(2.8),
            focal_length_mm: Some(135.0),
            ..Default::default()
        };
        let opts = xmp::XmpExportOptions {
            creator_tool: Some("Aagedal Photo Agent Rust"),
            baked_edits: None,
            strip_redaction_regions: false,
            normalize_orientation: true,
        };

        let rewritten =
            tiff::rewrite_export_tiff_bytes_with_icc(&tiff_bytes, &meta, &tech, &opts, None)
                .expect("rewrite tiff");

        // Verify raster pixels survived byte-for-byte
        let decoded = image::load_from_memory(&rewritten)
            .expect("decode rewritten tiff")
            .to_rgb8();
        assert_eq!(decoded.dimensions(), (12, 10));
        assert_eq!(decoded.get_pixel(5, 4).0, [100, 96, 150]);

        let bundle = tiff::parse_tiff_bytes(&rewritten).expect("parse rewritten tiff");
        verify_written_metadata(&meta, &bundle.metadata).expect("tiff verification");
        assert_eq!(bundle.technical.camera.as_deref(), Some("Sony ILCE-1"));
        assert_eq!(bundle.technical.iso, Some(1600));
        assert_eq!(bundle.technical.width, 12);
        assert_eq!(bundle.technical.height, 10);
    }

    #[test]
    fn webp_lossless_xmp_roundtrip() {
        let img = image::RgbImage::from_pixel(10, 8, image::Rgb([90, 140, 200]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::WebP)
            .expect("encode webp");
        let webp_bytes = cursor.into_inner();

        let meta = sample_journalist_meta();
        let rewritten = webp::rewrite_webp_bytes(&webp_bytes, &meta, None).expect("rewrite webp");
        let decoded = image::load_from_memory(&rewritten).expect("decode rewritten webp");
        assert_eq!(decoded.width(), 10);
        assert_eq!(decoded.height(), 8);

        let bundle = webp::parse_webp_bytes(&rewritten).expect("parse rewritten webp");
        verify_written_metadata(&meta, &bundle.metadata).expect("webp verification");
        assert_eq!(bundle.technical.width, 10);
        assert_eq!(bundle.technical.height, 8);
    }

    #[test]
    fn xmp_preserves_unknown_namespaces_and_roundtrips_acr_crs() {
        let foreign_xmp = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:photomechanic="http://ns.camerabits.com/photomechanic/1.0/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    photomechanic:ColorClass="3"
    crs:Exposure2012="+1.25"
    crs:Contrast2012="+18"
    crs:Highlights2012="-40"
    crs:Shadows2012="+32"
    crs:HueAdjustmentRed="+15"
    crs:SaturationAdjustmentBlue="-25"
    crs:HasCrop="True"
    crs:CropTop="0.1"
    crs:CropLeft="0.1"
    crs:CropBottom="0.9"
    crs:CropRight="0.9"
    crs:CropAngle="-2.5">
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>Places|Norway|Oslo</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 12</rdf:li>
     <rdf:li>128, 140</rdf:li>
     <rdf:li>255, 250</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

        let parsed = xmp::parse_xmp(foreign_xmp);
        let crs_edits = parsed.edits.expect("parsed ACR crs: edits");
        assert!((crs_edits.exposure - 1.25).abs() < 1e-2);
        assert_eq!(crs_edits.contrast, 18.0);
        assert_eq!(crs_edits.highlights, -40.0);
        assert_eq!(crs_edits.shadows, 32.0);
        assert_eq!(crs_edits.hsl[0].hue, 15.0);
        assert_eq!(crs_edits.hsl[5].saturation, -25.0);
        assert!((crs_edits.crop.x - 0.1).abs() < 1e-3);
        assert!((crs_edits.crop.w - 0.8).abs() < 1e-3);
        // ACR/SwiftUI positive CropAngle turns content counter-clockwise; Rust straighten is
        // clockwise-positive.
        assert!((crs_edits.straighten_degrees - 2.5).abs() < 1e-2);
        assert!(crs_edits.tone_curve[2] > 0.53);

        let meta = sample_journalist_meta();
        let rewritten = xmp::serialize_xmp_preserving(Some(foreign_xmp), &meta, Some(&crs_edits));
        assert!(rewritten.contains("photomechanic:ColorClass=\"3\""));
        assert!(rewritten.contains("lr:hierarchicalSubject"));
        assert!(rewritten.contains("Places|Norway|Oslo"));
        assert!(rewritten.contains("crs:Exposure2012=\"+1.25\""));
        assert!(rewritten.contains("crs:HueAdjustmentRed=\"+15\""));
        assert!(rewritten.contains("crs:CropAngle=\"-2.500000\""));
        assert!(rewritten.contains("photoshop:Instructions=\"Embargo until 18:00 CET\""));
        assert!(rewritten.contains("Iptc4xmpExt:Event"));

        let reparsed = xmp::parse_xmp(&rewritten);
        assert_eq!(reparsed.metadata.instructions, "Embargo until 18:00 CET");
        assert_eq!(reparsed.metadata.job_id, "OSLO-2026-001");
        assert_eq!(reparsed.metadata.event, "Parliament Press Briefing");
        assert_eq!(reparsed.metadata.organisation_in_image, vec!["Stortinget"]);
    }

    #[test]
    fn xmp_roundtrips_hdr_edit_mode_and_acr_crs() {
        let meta = sample_journalist_meta();
        let edits = EditSettings {
            hdr_enabled: true,
            hdr_headroom_stops: 3.0,
            exposure: 0.5,
            ..Default::default()
        };
        let xml = xmp::serialize_xmp_preserving(None, &meta, Some(&edits));
        assert!(xml.contains("crs:HDREditMode=\"1\""));
        assert!(xml.contains("crs:HDRMaxValue=\"3.00\""));
        // Shared parameters live only in crs:/aaphoto: (no apa: mirror to go stale).
        assert!(!xml.contains("apa:HdrEnabled"));

        let parsed = xmp::parse_xmp(&xml);
        let round = parsed.edits.expect("parsed HDR edits");
        assert!(round.hdr_enabled);
        assert!((round.hdr_headroom_stops - 3.0).abs() < 1e-2);

        let acr_only = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    crs:HDREditMode="1"
    crs:HDRMaxValue="2.50"
    crs:Exposure2012="0.75"/>
 </rdf:RDF>
</x:xmpmeta>"#;
        let acr_parsed = xmp::parse_xmp(acr_only).edits.expect("parsed ACR HDR");
        assert!(acr_parsed.hdr_enabled);
        assert!((acr_parsed.hdr_headroom_stops - 2.5).abs() < 1e-2);
    }

    #[test]
    fn build_exif_tiff_roundtrips_all_technical_fields_and_gps() {
        let tech = TechnicalMeta {
            make: Some("Nikon Corporation".to_string()),
            model: Some("NIKON Z 9".to_string()),
            software: Some("Ver.05.00".to_string()),
            serial_number: Some("6012345".to_string()),
            lens: Some("NIKKOR Z 70-200mm f/2.8 VR S".to_string()),
            captured: Some("2026-06-19 14:30:00".to_string()),
            offset_time_original: Some("+02:00".to_string()),
            iso: Some(12800),
            exposure_time_secs: Some(1.0 / 2000.0),
            fnumber: Some(2.8),
            focal_length_mm: Some(145.5),
            focal_length_35mm: Some("145 mm".to_string()),
            white_balance: Some("Auto".to_string()),
            color_space: Some("sRGB".to_string()),
            gps_latitude: Some(59.9139),
            gps_longitude: Some(10.7522),
            gps_altitude: Some(42.0),
            ..Default::default()
        };
        let tiff = exif::build_exif_tiff(&tech, None, 1);
        let parsed = exif::parse_tiff_full(&tiff).expect("parse built exif tiff");
        assert_eq!(parsed.technical.camera.as_deref(), Some("Nikon Corporation NIKON Z 9"));
        assert_eq!(parsed.technical.software.as_deref(), Some("Ver.05.00"));
        assert_eq!(parsed.technical.serial_number.as_deref(), Some("6012345"));
        assert_eq!(parsed.technical.lens.as_deref(), Some("NIKKOR Z 70-200mm f/2.8 VR S"));
        assert_eq!(parsed.technical.captured.as_deref(), Some("2026-06-19 14:30:00+02:00"));
        assert_eq!(parsed.technical.iso, Some(12800));
        assert_eq!(parsed.technical.shutter.as_deref(), Some("1/2000 s"));
        assert_eq!(parsed.technical.aperture.as_deref(), Some("f/2.8"));
        assert_eq!(parsed.technical.focal_length.as_deref(), Some("145.5 mm"));
        assert_eq!(parsed.technical.focal_length_35mm.as_deref(), Some("145 mm"));
        assert_eq!(parsed.technical.white_balance.as_deref(), Some("Auto"));
        assert_eq!(parsed.technical.orientation, 1);
        assert!((parsed.technical.gps_latitude.unwrap() - 59.9139).abs() < 1e-4);
        assert!((parsed.technical.gps_longitude.unwrap() - 10.7522).abs() < 1e-4);
        assert!((parsed.technical.gps_altitude.unwrap() - 42.0).abs() < 0.1);

        // Verify in-place APP1 orientation patch works without disturbing other tags
        let app1 = exif::build_exif_app1(&tech, None, 6);
        let patched = exif::patch_exif_app1_orientation(&app1, 1).expect("patch orientation");
        let reparsed = exif::parse_exif_app1(&patched).expect("parse patched app1");
        assert_eq!(reparsed.orientation, 1);
        assert_eq!(reparsed.iso, Some(12800));
    }

    #[test]
    fn canon_cmt3_and_nikon_makernotes_parse_lens_shutter_count_and_temp() {
        // Synthetic little-endian Canon CMT3 IFD with:
        // 0x0004 ShotInfo (SHORT[14], index 12 = 128 + 31 = 159 -> 31°C)
        // 0x0093 FileInfo (SHORT[4], index 1 = 4200 shutter count)
        // 0x0095 LensModel (ASCII "RF70-200mm F2.8 L IS USM\0")
        let mut cmt3 = Vec::new();
        cmt3.extend_from_slice(b"II");
        cmt3.extend_from_slice(&42u16.to_le_bytes());
        cmt3.extend_from_slice(&8u32.to_le_bytes());
        let entry_count = 3u16;
        cmt3.extend_from_slice(&entry_count.to_le_bytes());
        let data_start = 8 + 2 + (entry_count as usize) * 12 + 4;
        let shot_info_off = data_start as u32;
        let file_info_off = shot_info_off + 28;
        let lens_str = b"RF70-200mm F2.8 L IS USM\0";
        let lens_off = file_info_off + 8;

        // Entry 1: 0x0004 ShotInfo (14 x u16 = 28 bytes)
        cmt3.extend_from_slice(&0x0004u16.to_le_bytes());
        cmt3.extend_from_slice(&3u16.to_le_bytes());
        cmt3.extend_from_slice(&14u32.to_le_bytes());
        cmt3.extend_from_slice(&shot_info_off.to_le_bytes());
        // Entry 2: 0x0093 FileInfo (4 x u16 = 8 bytes)
        cmt3.extend_from_slice(&0x0093u16.to_le_bytes());
        cmt3.extend_from_slice(&3u16.to_le_bytes());
        cmt3.extend_from_slice(&4u32.to_le_bytes());
        cmt3.extend_from_slice(&file_info_off.to_le_bytes());
        // Entry 3: 0x0095 LensModel
        cmt3.extend_from_slice(&0x0095u16.to_le_bytes());
        cmt3.extend_from_slice(&2u16.to_le_bytes());
        cmt3.extend_from_slice(&(lens_str.len() as u32).to_le_bytes());
        cmt3.extend_from_slice(&lens_off.to_le_bytes());
        // Next IFD = 0
        cmt3.extend_from_slice(&0u32.to_le_bytes());

        let mut shot_info = [0u16; 14];
        shot_info[12] = 128 + 31;
        for w in shot_info {
            cmt3.extend_from_slice(&w.to_le_bytes());
        }
        let file_info = [0u16, 4200, 0, 0];
        for w in file_info {
            cmt3.extend_from_slice(&w.to_le_bytes());
        }
        cmt3.extend_from_slice(lens_str);

        let canon_info = makernote::parse_canon_cmt3(&cmt3);
        assert_eq!(canon_info.lens_model.as_deref(), Some("RF70-200mm F2.8 L IS USM"));
        assert_eq!(canon_info.shutter_count, Some(4200));
        assert_eq!(canon_info.camera_temperature, Some(31));

        // Synthetic Nikon MakerNote with "Nikon\0\x02\x10\0\0" + TIFF header + ShutterCount (0x00A7)
        let mut nikon = Vec::new();
        nikon.extend_from_slice(b"Nikon\0\x02\x10\0\0");
        nikon.extend_from_slice(b"II");
        nikon.extend_from_slice(&42u16.to_le_bytes());
        nikon.extend_from_slice(&8u32.to_le_bytes());
        nikon.extend_from_slice(&1u16.to_le_bytes());
        nikon.extend_from_slice(&0x00A7u16.to_le_bytes()); // ShutterCount
        nikon.extend_from_slice(&4u16.to_le_bytes()); // LONG
        nikon.extend_from_slice(&1u32.to_le_bytes());
        nikon.extend_from_slice(&98765u32.to_le_bytes());
        nikon.extend_from_slice(&0u32.to_le_bytes());

        let nikon_info =
            makernote::parse_maker_note(&nikon, &nikon, 0, Some("NIKON CORPORATION"), true);
        assert_eq!(nikon_info.shutter_count, Some(98765));
    }

    #[test]
    fn icc_v2_v4_cicp_and_c2pa_jumbf_inspection() {
        // ICC v2 profile with 'desc' tag ("Display P3")
        let mut icc_v2 = vec![0u8; 128];
        icc_v2[36..40].copy_from_slice(b"acsp");
        icc_v2.extend_from_slice(&1u32.to_be_bytes()); // tag count
        let tag_off = 128u32 + 4 + 12;
        let desc_str = b"Display P3\0";
        let tag_len = 12u32 + desc_str.len() as u32;
        icc_v2.extend_from_slice(b"desc");
        icc_v2.extend_from_slice(&tag_off.to_be_bytes());
        icc_v2.extend_from_slice(&tag_len.to_be_bytes());
        icc_v2.extend_from_slice(b"desc");
        icc_v2.extend_from_slice(&0u32.to_be_bytes());
        icc_v2.extend_from_slice(&(desc_str.len() as u32).to_be_bytes());
        icc_v2.extend_from_slice(desc_str);
        assert_eq!(
            icc::parse_icc_description(&icc_v2).as_deref(),
            Some("Display P3")
        );

        // CICP Display P3 & Rec. 2020 PQ
        assert_eq!(icc::color_space_from_cicp(12, 13), "Display P3");
        assert_eq!(icc::color_space_from_cicp(9, 16), "Rec. 2020 PQ");

        // C2PA JUMBF presence + claim_generator + parentOf edited inspection
        let mut c2pa_blob = Vec::new();
        c2pa_blob.extend_from_slice(b"jumb\0\0\0\x20c2pa");
        c2pa_blob.extend_from_slice(b"claim_generator");
        // CBOR text string of length 15 ("Leica_M11-P/2.1"): major type 3 (0x60) | 15 = 0x6F
        c2pa_blob.push(0x6F);
        c2pa_blob.extend_from_slice(b"Leica_M11-P/2.1");
        c2pa_blob.extend_from_slice(b"parentOf");
        let c2pa = icc::inspect_c2pa_payload(&c2pa_blob);
        assert!(c2pa.has_c2pa);
        assert_eq!(c2pa.claim_generator.as_deref(), Some("Leica_M11-P/2.1"));
        assert!(c2pa.edited);
    }

    #[test]
    fn jxl_container_with_brotli_exif_and_xmp_parses() {
        let tech_in = TechnicalMeta {
            make: Some("Sony".to_string()),
            model: Some("ILCE-1".to_string()),
            iso: Some(800),
            ..Default::default()
        };
        let tiff = exif::build_exif_tiff(&tech_in, None, 1);
        let mut exif_payload = Vec::new();
        exif_payload.extend_from_slice(&0u32.to_be_bytes()); // JXL Exif offset prefix
        exif_payload.extend_from_slice(&tiff);

        let meta_in = sample_journalist_meta();
        let xmp_xml = xmp::serialize_xmp_preserving(None, &meta_in, None);

        let mut jxl = Vec::new();
        // JXL container signature box: 0000000C 4A584C20 0D0A870A
        jxl.extend_from_slice(&[0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A]);
        // Exif box
        jxl.extend_from_slice(&((8 + exif_payload.len()) as u32).to_be_bytes());
        jxl.extend_from_slice(b"Exif");
        jxl.extend_from_slice(&exif_payload);
        // xml  box
        jxl.extend_from_slice(&((8 + xmp_xml.len()) as u32).to_be_bytes());
        jxl.extend_from_slice(b"xml ");
        jxl.extend_from_slice(xmp_xml.as_bytes());

        let parsed = jxl::parse_jxl_bytes(&jxl).expect("parse jxl container");
        assert_eq!(parsed.technical.camera.as_deref(), Some("Sony ILCE-1"));
        assert_eq!(parsed.technical.iso, Some(800));
        assert_eq!(parsed.metadata.headline, meta_in.headline);
        assert_eq!(parsed.metadata.credit, meta_in.credit);
    }

    #[test]
    fn heif_isobmff_parses_exif_xmp_ispe_and_display_p3_colr() {
        fn mk_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut b = Vec::with_capacity(8 + payload.len());
            b.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            b.extend_from_slice(fourcc);
            b.extend_from_slice(payload);
            b
        }

        let tech_in = TechnicalMeta {
            make: Some("Apple".to_string()),
            model: Some("iPhone 16 Pro".to_string()),
            iso: Some(64),
            ..Default::default()
        };
        let tiff = exif::build_exif_tiff(&tech_in, None, 1);
        let mut exif_item = Vec::new();
        exif_item.extend_from_slice(&6u32.to_be_bytes()); // offset to TIFF header past "Exif\0\0"
        exif_item.extend_from_slice(b"Exif\0\0");
        exif_item.extend_from_slice(&tiff);

        let meta_in = sample_journalist_meta();
        let xmp_item = xmp::serialize_xmp_preserving(None, &meta_in, None).into_bytes();

        // Build iinf (version 0, 2 infe version 2 entries: item 1 = Exif, item 2 = mime XMP)
        let mut infe1 = vec![2, 0, 0, 0]; // version=2, flags=0
        infe1.extend_from_slice(&1u16.to_be_bytes()); // item_id=1
        infe1.extend_from_slice(&0u16.to_be_bytes()); // protection
        infe1.extend_from_slice(b"Exif");
        infe1.push(0);

        let mut infe2 = vec![2, 0, 0, 0];
        infe2.extend_from_slice(&2u16.to_be_bytes());
        infe2.extend_from_slice(&0u16.to_be_bytes());
        infe2.extend_from_slice(b"mime");
        infe2.push(0); // item_name
        infe2.extend_from_slice(b"application/rdf+xml\0");

        let mut iinf_body = vec![0, 0, 0, 0];
        iinf_body.extend_from_slice(&2u16.to_be_bytes());
        iinf_body.extend_from_slice(&mk_box(b"infe", &infe1));
        iinf_body.extend_from_slice(&mk_box(b"infe", &infe2));
        let iinf = mk_box(b"iinf", &iinf_body);

        // Build iprp -> ipco -> ispe (4032x3024) + colr (nclx Display P3: 12, 13)
        let mut ispe_body = vec![0, 0, 0, 0];
        ispe_body.extend_from_slice(&4032u32.to_be_bytes());
        ispe_body.extend_from_slice(&3024u32.to_be_bytes());
        let mut colr_body = b"nclx".to_vec();
        colr_body.extend_from_slice(&12u16.to_be_bytes()); // Display P3 primaries
        colr_body.extend_from_slice(&13u16.to_be_bytes()); // sRGB transfer
        colr_body.extend_from_slice(&1u16.to_be_bytes());
        colr_body.push(0x80);
        let mut ipco_body = Vec::new();
        ipco_body.extend_from_slice(&mk_box(b"ispe", &ispe_body));
        ipco_body.extend_from_slice(&mk_box(b"colr", &colr_body));
        let iprp = mk_box(b"iprp", &mk_box(b"ipco", &ipco_body));

        // Build idat holding exif_item + xmp_item (construction_method = 1!)
        let mut idat_body = Vec::new();
        let exif_off = 0u32;
        idat_body.extend_from_slice(&exif_item);
        let xmp_off = idat_body.len() as u32;
        idat_body.extend_from_slice(&xmp_item);
        let idat = mk_box(b"idat", &idat_body);

        // Build iloc version 1 (construction_method=1 -> idat relative, offset_size=4, length_size=4)
        let mut iloc_body = vec![1, 0, 0, 0]; // version=1
        iloc_body.push(0x44); // offset_size=4, length_size=4
        iloc_body.push(0x00); // base_offset_size=0, index_size=0
        iloc_body.extend_from_slice(&2u16.to_be_bytes()); // item_count=2
        // Item 1 (Exif)
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes()); // construction_method=1 (idat)
        iloc_body.extend_from_slice(&0u16.to_be_bytes()); // data_ref=0
        iloc_body.extend_from_slice(&1u16.to_be_bytes()); // extent_count=1
        iloc_body.extend_from_slice(&exif_off.to_be_bytes());
        iloc_body.extend_from_slice(&(exif_item.len() as u32).to_be_bytes());
        // Item 2 (XMP)
        iloc_body.extend_from_slice(&2u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes());
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&xmp_off.to_be_bytes());
        iloc_body.extend_from_slice(&(xmp_item.len() as u32).to_be_bytes());
        let iloc = mk_box(b"iloc", &iloc_body);

        let mut meta_body = vec![0, 0, 0, 0]; // meta FullBox version/flags
        meta_body.extend_from_slice(&iinf);
        meta_body.extend_from_slice(&iloc);
        meta_body.extend_from_slice(&iprp);
        meta_body.extend_from_slice(&idat);

        let mut heic = Vec::new();
        heic.extend_from_slice(&mk_box(b"ftyp", b"heic\0\0\0\0heicmif1"));
        heic.extend_from_slice(&mk_box(b"meta", &meta_body));

        let parsed = isobmff::parse_isobmff_bytes(&heic).expect("parse synthetic heic");
        assert_eq!(parsed.technical.width, 4032);
        assert_eq!(parsed.technical.height, 3024);
        assert_eq!(parsed.technical.color_space.as_deref(), Some("Display P3"));
        assert_eq!(parsed.technical.camera.as_deref(), Some("Apple iPhone 16 Pro"));
        assert_eq!(parsed.technical.iso, Some(64));
        assert_eq!(parsed.metadata.headline, meta_in.headline);
    }

    #[test]
    fn jpeg_oversized_xmp_refuses_cleanly_without_corruption() {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Jpeg).unwrap();
        let jpeg_bytes = cursor.into_inner();

        let mut huge = PhotoMetadata::default();
        huge.description = "A".repeat(70_000);
        let res = jpeg::rewrite_jpeg_bytes(&jpeg_bytes, &huge, None);
        assert!(res.is_err(), "JPEG APP1 >64KB XMP must return Err, not silently truncate");
    }

    #[test]
    fn raw_sidecar_guard_never_mutates_raw_file() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_raw_guard_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let raw_path = tmp.join("DSC0001.ARW");
        let sentinel = b"RAW-SENTINEL-DO-NOT-TOUCH-BYTES";
        std::fs::write(&raw_path, sentinel).unwrap();

        let meta = sample_journalist_meta();
        write_metadata(&raw_path, &meta, None).expect("write RAW sidecar");

        // RAW file must remain byte-for-byte untouched
        assert_eq!(std::fs::read(&raw_path).unwrap(), sentinel);
        // Sidecar .xmp must exist and read back identically
        let xmp_sidecar = tmp.join("DSC0001.xmp");
        assert!(xmp_sidecar.is_file());
        let bundle = read_metadata(&raw_path);
        verify_written_metadata(&meta, &bundle.metadata).expect("verify RAW sidecar read-back");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn fail_closed_on_unreadable_existing_xmp_sidecar() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_xmp_fail_closed_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let raw_path = tmp.join("IMG_0001.CR3");
        std::fs::write(&raw_path, b"RAW-DUMMY").unwrap();

        // Corrupt/non-UTF-8 existing XMP sidecar must fail closed instead of silently overwriting
        let sidecar = tmp.join("IMG_0001.xmp");
        let corrupt = vec![0xFFu8, 0xFE, 0x00, 0x80, b'X', b'M', b'P'];
        std::fs::write(&sidecar, &corrupt).unwrap();

        let meta = sample_journalist_meta();
        let res = write_metadata(&raw_path, &meta, None);
        assert!(
            res.is_err(),
            "write_metadata must fail closed on unreadable existing .xmp sidecar"
        );
        assert_eq!(
            std::fs::read(&sidecar).unwrap(),
            corrupt,
            "existing unreadable .xmp sidecar must remain untouched"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn should_skip_empty_new_sidecar_only_when_no_sidecar_and_identity() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_empty_sc_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let raw_path = tmp.join("IMG_0002.NEF");
        std::fs::write(&raw_path, b"RAW-DUMMY").unwrap();

        let empty_meta = PhotoMetadata::default();
        let id_edits = EditSettings::default();
        assert!(should_skip_empty_new_sidecar(
            &raw_path,
            &empty_meta,
            Some(&id_edits)
        ));

        // Once a sidecar already exists, reset should still update it
        let sidecar = tmp.join("IMG_0002.xmp");
        std::fs::write(&sidecar, "<x:xmpmeta/>").unwrap();
        assert!(!should_skip_empty_new_sidecar(
            &raw_path,
            &empty_meta,
            Some(&id_edits)
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn c2pa_signed_jpeg_routes_writes_to_xmp_sidecar_preserving_bytes() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_c2pa_protect_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let jpg_path = tmp.join("signed_leica.jpg");

        // Build a valid minimal JPEG and inject an APP11 JUMBF C2PA segment before SOS/EOI
        let mut base = Vec::new();
        {
            let img = image::RgbImage::from_pixel(8, 8, image::Rgb([120, 140, 160]));
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut base, 90);
            enc.encode(img.as_raw(), 8, 8, image::ExtendedColorType::Rgb8)
                .unwrap();
        }
        let mut c2pa_payload = Vec::new();
        c2pa_payload.extend_from_slice(b"jumb\0\0\0\x20c2pa");
        c2pa_payload.extend_from_slice(b"claim_generator");
        c2pa_payload.push(0x6F);
        c2pa_payload.extend_from_slice(b"Leica_M11-P/2.1");

        let mut signed_jpeg = Vec::new();
        signed_jpeg.extend_from_slice(&base[..2]); // SOI
        signed_jpeg.extend_from_slice(&[0xFF, 0xEB]); // APP11
        let seg_len = (c2pa_payload.len() + 2) as u16;
        signed_jpeg.extend_from_slice(&seg_len.to_be_bytes());
        signed_jpeg.extend_from_slice(&c2pa_payload);
        signed_jpeg.extend_from_slice(&base[2..]);
        std::fs::write(&jpg_path, &signed_jpeg).unwrap();

        assert!(file_has_embedded_c2pa(&jpg_path));

        let meta = sample_journalist_meta();
        let msg = write_metadata(&jpg_path, &meta, None).unwrap();
        assert!(
            msg.contains("C2PA"),
            "status message should confirm C2PA protection, got: {msg}"
        );
        // Signed JPEG bytes must be 100% untouched so cryptographic C2PA signature stays valid
        assert_eq!(
            std::fs::read(&jpg_path).unwrap(),
            signed_jpeg,
            "C2PA-signed JPEG bytes must never be mutated in-place"
        );
        assert!(
            sidecar_xmp_path(&jpg_path).is_file(),
            "metadata must be stored in adjacent .xmp sidecar"
        );

        // Reading back merges embedded C2PA telemetry + sidecar IPTC/XMP
        let loaded = read_metadata(&jpg_path);
        assert!(loaded.technical.has_c2pa);
        assert_eq!(
            loaded.technical.c2pa_claim_generator.as_deref(),
            Some("Leica_M11-P/2.1")
        );
        assert_eq!(loaded.metadata.headline, meta.headline);
        assert_eq!(loaded.metadata.rating, meta.rating);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn xmp_gps_coord_parser_handles_canonical_dms_bounds_and_negative_zero() {
        use crate::metadata::xmp::parse_xmp_gps_coord;
        // Canonical XMP DDD,MM.mmk and DDD,MM,SSk
        let lat = parse_xmp_gps_coord("59,54.834N", true).unwrap();
        assert!((lat - 59.9139).abs() < 1e-4);
        let lon = parse_xmp_gps_coord("10,45,7.92W", false).unwrap();
        assert!((lon - (-10.7522)).abs() < 1e-4);
        // Preserves negative zero (-0°30' = -0.5°)
        let neg_zero = parse_xmp_gps_coord("-0,30", true).unwrap();
        assert!((neg_zero - (-0.5)).abs() < 1e-6);
        // Rejects out-of-range and mismatched hemispheres
        assert_eq!(parse_xmp_gps_coord("95.0", true), None);
        assert_eq!(parse_xmp_gps_coord("185.0", false), None);
        assert_eq!(parse_xmp_gps_coord("59,61N", true), None);
        assert_eq!(parse_xmp_gps_coord("10,20E", true), None);
    }

    #[cfg(unix)]
    #[test]
    fn metadata_writes_hold_swiftui_photo_reservation() {
        let tmp = crate::test_support::TempDir::new("write_reservation");
        let photo = tmp.join("IMG_0001.CR3");
        std::fs::write(&photo, b"RAW").unwrap();
        // While the write lock is held, SwiftUI (or its MCP helper) can't reserve the photo,
        // nor take the folder exclusively for a batch rename.
        with_photo_write_lease(&photo, |lease| {
            assert!(lease.is_some_and(|l| l.covers_photo(&photo)));
            assert!(crate::reservation_lock::acquire_photo(&photo).is_err());
            assert!(crate::reservation_lock::acquire_folder(tmp.path()).is_err());
            Ok(())
        })
        .unwrap();
        // Released afterwards.
        assert!(crate::reservation_lock::acquire_photo(&photo).is_ok());
    }

    #[test]
    fn description_conflict_normalizes_crlf_cr_and_outer_whitespace() {
        // Photo Mechanic often writes CR or CRLF line endings while XMP uses LF (PR #161)
        assert!(!descriptions_conflict(
            Some("Line one\n\nLine two"),
            Some("  Line one\r\n\r\nLine two  "),
        ));
        assert!(!descriptions_conflict(
            Some("Line one\nLine two"),
            Some("Line one\rLine two"),
        ));
        // Real text or paragraph-count differences are still flagged
        assert!(descriptions_conflict(
            Some("Line one\nLine two"),
            Some("Line one\n\nLine two"),
        ));
        assert!(descriptions_conflict(
            Some("Caption A"),
            Some("Caption B"),
        ));
    }
}

